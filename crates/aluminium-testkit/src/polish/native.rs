//! A [`Layout`] read back from a backend's test driver, so the polish
//! assertions run on what the platform actually shows
//! (`tests/polish_native.rs`).
//!
//! A driver reads a widget back by id but cannot list its widgets or say
//! what they are for, so [`mount_on`] mounts a headless shadow of the same
//! app first ([`mount_with`](super::mount_with)): it supplies each widget's kind, text, font,
//! tags (test identifiers and `.polish_tag`), roles and colours. The
//! driver supplies everything geometric: each widget's frame (composed
//! from the native frames up its native parents), whether it or a native
//! ancestor is hidden, whether it is enabled, the window's size and
//! backing scale, the native tree (a widget the backend dropped is an
//! error), the frames after the window is resized natively (for
//! [`Layout::follows_the_window`]), and, where the backend reports them,
//! first baselines and alignment rects.
//!
//! The core allocates ids deterministically, so the shadow's ids are the
//! driver's. Mount with the control metrics the driver lays out with
//! ([`Controls::CoreDefault`] for a driver in heuristic mode,
//! `native::launch`), so text boxes and baselines are modelled with the
//! metrics the frames came from.

use super::model::RESIZES;
use super::{mount_app, Controls, Layout, MountOptions};
use crate::driver::{TestDriverExt, WindowReadback};
use crate::scenario::WindowAction;
use aluminium_core::{App, NativeParent, Rect, View, WidgetId, WindowId};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// How long the native loop is pumped after launching and after each
/// resize, at most (the driver returns earlier when idle).
pub const SETTLE: Duration = Duration::from_millis(300);

/// Mount `content` as `options` say on the driver `launch` starts (given
/// the app, [`MountOptions::app`]), and read the layout back from it. See
/// the module docs. `options.controls` should be the driver's metrics;
/// `options.scale` and `options.text_scale` are the shadow's only (the
/// native window keeps the display's scale, read back).
pub fn mount_on<D: TestDriverExt>(
    options: MountOptions,
    content: impl Fn() -> View + Clone + 'static,
    launch: impl FnOnce(App) -> Result<D, String>,
) -> Result<Layout, String> {
    let mut driver = launch(options.app(content.clone()))?;
    mount_native(&mut driver, options, content)
}

/// [`mount_on`] for a driver the caller has already started, on
/// `options.app(content)` (a backend's own test, say, that launches its
/// driver its own way). Mounts the headless shadow, then reads the
/// geometry back from `driver` as [`mount_on`] does, resizing each window
/// natively and leaving it at the last of the resize sizes.
///
/// `options.controls` names the control metrics the driver lays out with.
/// A driver laying out with a backend's measured `PlatformMetrics`
/// (production mode) cannot be described yet: the core has no getter for
/// a backend's metrics (a WS-1 request), so the shadow's text boxes and
/// fallback baselines would come from other metrics than its frames.
pub fn mount_native<D: TestDriverExt>(
    driver: &mut D,
    options: MountOptions,
    content: impl Fn() -> View + Clone + 'static,
) -> Result<Layout, String> {
    // The shadow composes what the backend composes: told the driver's
    // capabilities, it gives each widget the backend's id. It runs the app
    // as the driver does (`shadow_app`): with Win32's capabilities `Auto`
    // resolves themed, so a driver that pinned the native tier must have
    // its shadow pinned too, or the two lay out different widgets.
    let options = match driver.capabilities() {
        Some(capabilities) => options.capabilities(capabilities),
        None => options,
    };
    let app = driver.shadow_app(options.app(content));
    let mut layout = mount_app(options, app);
    layout.installed = driver
        .installed_metrics()
        .map(|m| (m.platform(), m.layout_metrics()));
    // The widgets the shadow has after each resize (resized in lockstep,
    // as below): what the backend must show at that size. A widget the app
    // removes at a size (a responsive layout) is not expected there.
    let expected: Vec<HashSet<WidgetId>> = layout
        .resized
        .iter()
        .map(|frames| frames.keys().copied().collect())
        .collect();
    layout.resized.clear();
    driver.pump(SETTLE);
    read_back(driver, &mut layout)?;
    // The same window at the other sizes, natively, so flexible space is
    // told from fixed gaps by what the backend shows.
    for window in layout.windows.clone() {
        for (i, (dw, dh)) in RESIZES.into_iter().enumerate() {
            driver.perform_window(
                window.id,
                &WindowAction::Resize {
                    width: (window.width + dw).max(1.0),
                    height: (window.height + dh).max(1.0),
                },
            );
            driver.pump(SETTLE);
            let frames = frames(driver, &layout, &[window.id], expected.get(i))?;
            layout
                .resized
                .push(frames.into_iter().map(|(id, f)| (id, f.0)).collect());
        }
    }
    Ok(layout)
}

/// [`mount_on`] with [`Controls::CoreDefault`]: for a driver that lays out
/// with the core's default metrics and the heuristic measurer (every
/// backend's `native::launch`, and the [`HeadlessDriver`](crate::HeadlessDriver)).
pub fn mount_on_heuristic<D: TestDriverExt>(
    options: MountOptions,
    content: impl Fn() -> View + Clone + 'static,
    launch: impl FnOnce(App) -> Result<D, String>,
) -> Result<Layout, String> {
    mount_on(options.controls(Controls::CoreDefault), content, launch)
}

/// Replace the layout's geometry with the driver's.
fn read_back<D: TestDriverExt>(driver: &mut D, layout: &mut Layout) -> Result<(), String> {
    let ids: Vec<WindowId> = layout.windows.iter().map(|w| w.id).collect();
    for window in &mut layout.windows {
        match driver.window(window.id) {
            WindowReadback::Native {
                width,
                height,
                open: true,
                ..
            } => {
                window.width = width;
                window.height = height;
            }
            WindowReadback::Native { open: false, .. } => {
                return Err(format!("window {} is not open natively", window.id.0));
            }
            WindowReadback::Unverifiable => {}
        }
        window.scale = driver.window_scale(window.id);
    }
    let frames = frames(driver, layout, &ids, None)?;
    for node in &mut layout.nodes {
        let Some((frame, hidden, origin)) = frames.get(&node.id).copied() else {
            continue;
        };
        let snapshot = driver
            .snapshot(node.id)
            .ok_or_else(|| format!("{:?} {} is gone natively", node.kind, node.id))?;
        node.frame = frame;
        node.visible = !hidden;
        node.enabled = snapshot.enabled;
        node.native_first_baseline = snapshot.first_baseline.map(|b| origin.1 + b);
        node.native_alignment_rect = snapshot
            .alignment_rect
            .map(|r| Rect::new(origin.0 + r.x, origin.1 + r.y, r.width, r.height));
    }
    Ok(())
}

/// Each widget's frame in window coordinates as the driver reads it back,
/// whether it or a native ancestor is hidden, and the window-relative
/// origin of its native parent's space (where its frame, baseline and
/// alignment rect are measured from). With `expected` (the shadow's tree
/// at this size), exactly the widgets in it must be there: those of the
/// initial layout it still has, and those the app adds at this size.
#[allow(clippy::type_complexity)]
fn frames<D: TestDriverExt>(
    driver: &D,
    layout: &Layout,
    windows: &[WindowId],
    expected: Option<&HashSet<WidgetId>>,
) -> Result<HashMap<WidgetId, (Rect, bool, (f32, f32))>, String> {
    let wanted = |id: WidgetId| expected.is_none_or(|e| e.contains(&id));
    let shadow_parent: HashMap<WidgetId, NativeParent> =
        layout.nodes.iter().map(|n| (n.id, n.parent)).collect();
    let mut parent = shadow_parent.clone();
    // Widgets the shadow has at this size that the initial layout does not
    // (a responsive layout adding them when wider, say).
    let mut added: Vec<WidgetId> = expected
        .map(|e| {
            e.iter()
                .copied()
                .filter(|id| !shadow_parent.contains_key(id))
                .collect()
        })
        .unwrap_or_default();
    added.sort();
    if let Some(tree) = driver.native_tree(windows) {
        let listed: std::collections::HashSet<WidgetId> = tree.iter().map(|(id, _)| *id).collect();
        for node in &layout.nodes {
            if windows.contains(&node.window) && wanted(node.id) && !listed.contains(&node.id) {
                return Err(format!(
                    "{:?} {} is not in the native tree",
                    node.kind, node.id
                ));
            }
        }
        if let Some(id) = added.iter().find(|id| !listed.contains(id)) {
            return Err(format!(
                "{id}, which the layout adds at this size, is not in the native tree"
            ));
        }
        for (id, native) in tree {
            if let Some(native) = native {
                parent.insert(id, native);
            }
        }
    }
    let mut local: HashMap<WidgetId, (Rect, bool)> = HashMap::new();
    for node in layout
        .nodes
        .iter()
        .filter(|n| windows.contains(&n.window) && wanted(n.id))
    {
        let snapshot = driver
            .snapshot(node.id)
            .ok_or_else(|| format!("{:?} {} has no native widget", node.kind, node.id))?;
        local.insert(node.id, (snapshot.frame, snapshot.hidden));
    }
    for &id in &added {
        let snapshot = driver.snapshot(id).ok_or_else(|| {
            format!("{id}, which the layout adds at this size, has no native widget")
        })?;
        local.insert(id, (snapshot.frame, snapshot.hidden));
    }
    let mut out = HashMap::new();
    for id in local.keys() {
        let (mut frame, mut hidden) = local[id];
        let mut origin = (0.0, 0.0);
        let mut up = parent.get(id).copied();
        while let Some(p) = up.and_then(super::model::container) {
            let Some((pf, ph)) = local.get(&p).copied() else {
                break;
            };
            if let Some(NativeParent::SplitPane { pane, .. }) = up {
                // Pane offsets from the core's panes, at the split view's
                // native width (the backend places panes from them).
                let panes = layout.by_id(p).map(|n| n.split_panes.as_slice());
                let (offset, collapsed) =
                    super::model::pane_origin(panes.unwrap_or(&[]), pf.width, pane);
                origin.0 += offset;
                hidden |= collapsed;
            }
            origin.0 += pf.x;
            origin.1 += pf.y;
            hidden |= ph;
            up = parent.get(&p).copied();
        }
        frame.x += origin.0;
        frame.y += origin.1;
        out.insert(*id, (frame, hidden, origin));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::HeadlessDriver;
    use crate::polish::{scenes, Preset};
    use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
    use aluminium_core::{Capabilities, ControlStyle};

    /// Capabilities under which `ControlStyle::Auto` resolves to the
    /// themed tier, as Win32's do: the themed primitives, and native
    /// controls short of the bar (no button styles or control sizes).
    fn themed_by_auto() -> Capabilities {
        let mut caps = aluminium_core::headless::headless_capabilities();
        caps.shapes = true;
        caps.surface_corner_radii = true;
        caps
    }

    fn pin_native(app: App) -> App {
        app.map_theme(|t| {
            if t.control_style == ControlStyle::Auto {
                t.with_control_style(ControlStyle::Native)
            } else {
                t
            }
        })
    }

    /// The loopback driver as Win32's `native::launch` runs: `Auto` pinned
    /// to the native tier on a backend where it would resolve themed, with
    /// the same pin for its shadow.
    struct Pinned(HeadlessDriver);

    impl BackendTestDriver for Pinned {
        fn pump(&mut self, max: Duration) {
            self.0.pump(max)
        }
        fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
            self.0.snapshot(id)
        }
        fn perform(&mut self, id: WidgetId, action: NativeAction) {
            self.0.perform(id, action)
        }
    }

    impl TestDriverExt for Pinned {
        fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
            self.0.perform_window(window, action)
        }
        fn window(&self, window: WindowId) -> WindowReadback {
            self.0.window(window)
        }
        fn capabilities(&self) -> Option<Capabilities> {
            self.0.capabilities()
        }
        fn installed_metrics(&self) -> Option<std::rc::Rc<dyn aluminium_core::PlatformMetrics>> {
            self.0.installed_metrics()
        }
        fn shadow_app(&self, app: App) -> App {
            pin_native(app)
        }
    }

    /// The shadow runs the app as the driver does (`shadow_app`): with the
    /// driver's capabilities alone it resolves `Auto` themed while the
    /// driver shows native controls, and the readback finds widgets the
    /// backend does not have ("TextInput #11 is not in the native tree").
    #[test]
    fn the_shadow_takes_the_drivers_pinned_control_tier() {
        let caps = themed_by_auto();
        assert_eq!(
            aluminium_core::controls::resolve_auto(
                aluminium_core::controls::ControlKind::Button,
                &caps,
                true
            ),
            aluminium_core::controls::Tier::Themed,
            "Auto resolves themed under these capabilities"
        );
        let options = MountOptions::new(Preset::Windows, scenes::SIZE);
        let layout = mount_on_heuristic(options, scenes::settings(scenes::Fault::None), |app| {
            Ok::<_, String>(Pinned(HeadlessDriver::with_capabilities(
                pin_native(app),
                caps,
            )))
        })
        .unwrap_or_else(|e| panic!("the readback matches the shadow: {e}"));
        assert!(layout
            .nodes
            .iter()
            .any(|n| n.kind == aluminium_core::WidgetKind::TextInput));
    }
}
