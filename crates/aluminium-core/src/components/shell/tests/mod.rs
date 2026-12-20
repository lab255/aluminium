#![allow(dead_code)] // helpers used as the tests land
//! Shell component tests, per idiom (macOS, Windows, GNOME) and, where a
//! fallback composition exists, for three synthetic capability sets: the
//! full headless set, no toolbars, and no toolbars or split views.

mod alert;
mod commands;
mod menus;
mod navigation;
mod settings;
mod status;
mod toast;

use crate::headless::{headless_capabilities, HeadlessUi};
use crate::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics};
use crate::protocol::{
    Appearance, Capabilities, ControlSize, Rgba, SystemColor, TextStyle, WidgetKind,
};
use crate::theme::{Idiom, LayoutMetrics, Platform, Theme};
use crate::App;

/// The headless default metrics, reporting `platform` and its layout
/// table, so the core's platform-derived conventions (Return, the menu
/// bar's shape) follow it.
pub(super) struct On(pub Platform);

impl PlatformMetrics for On {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> TextStyle {
        DefaultMetrics.body_font()
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> Platform {
        self.0
    }
    fn layout_metrics(&self) -> LayoutMetrics {
        LayoutMetrics::for_platform(self.0)
    }
}

/// The three platforms with their names.
pub(super) const PLATFORMS: [(&str, Platform); 3] = [
    ("macos", Platform::MacOS),
    ("windows", Platform::Windows),
    ("gnome", Platform::Linux),
];

/// A theme for `platform`: the headless default tokens with that
/// platform's layout table and idiom.
pub(super) fn theme(platform: Platform) -> Theme {
    Theme::macos()
        .with_layout(LayoutMetrics::for_platform(platform))
        .with_idiom(Idiom::for_platform(platform))
}

/// A synthetic capability set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Caps {
    /// Everything headless supports.
    Full,
    /// No native toolbar: the core composes it.
    NoToolbars,
    /// No native toolbar nor split view.
    NoToolbarsOrSplits,
    /// No modal surfaces nor button roles on surfaces, as the native
    /// backends today: a dialog's panel claims Return and Escape itself.
    NoModalSurfaces,
    /// No alerts drawn inside their window: every alert is native.
    NoInWindowAlerts,
    /// Everything headless supports, and menus drawn by the backend.
    DrawnMenus,
    /// No checkbox on the platform's alerts: an alert with one is drawn.
    NoSuppression,
    /// No checkbox on the platform's alerts, and no modal surfaces nor
    /// button roles on surfaces.
    NoSuppressionNorModalSurfaces,
}

pub(super) const CAPS: [Caps; 4] = [
    Caps::Full,
    Caps::NoToolbars,
    Caps::NoToolbarsOrSplits,
    Caps::NoModalSurfaces,
];

impl Caps {
    pub(super) fn capabilities(self) -> Capabilities {
        let mut c = headless_capabilities();
        if matches!(self, Caps::NoToolbars | Caps::NoToolbarsOrSplits) {
            c.toolbars = false;
        }
        if matches!(
            self,
            Caps::NoSuppression | Caps::NoSuppressionNorModalSurfaces
        ) {
            c.alert_suppression = false;
        }
        if matches!(
            self,
            Caps::NoModalSurfaces | Caps::NoSuppressionNorModalSurfaces
        ) {
            c.modal_surfaces = false;
            c.surface_button_roles = false;
        }
        if self == Caps::NoInWindowAlerts {
            c.in_window_alerts = false;
        }
        if self == Caps::DrawnMenus {
            c.drawn_menus = true;
        }
        if self == Caps::NoToolbarsOrSplits {
            c.split_views = false;
        }
        c
    }
}

/// Mount `app` on `platform` (metrics and theme) with `caps`.
pub(super) fn mount(app: App, platform: Platform, caps: Caps) -> HeadlessUi {
    mount_themed(app.theme(theme(platform)), platform, caps)
}

/// [`mount`] with the theme `app` has.
pub(super) fn mount_themed(app: App, platform: Platform, caps: Caps) -> HeadlessUi {
    let core = crate::runtime::UiCore::new(app);
    core.set_metrics(On(platform));
    let mut ui = HeadlessUi::from_core(core, caps.capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui
}

/// The texts of the visible widgets tagged `tag`, in document order.
pub(super) fn tagged_texts(ui: &HeadlessUi, tag: &str) -> Vec<String> {
    tagged(ui, tag)
        .into_iter()
        .map(|id| ui.widgets[&id].text.clone())
        .collect()
}

/// The visible widgets tagged `tag`, in creation order.
pub(super) fn tagged(ui: &HeadlessUi, tag: &str) -> Vec<crate::protocol::WidgetId> {
    let mut hits: Vec<(u64, crate::protocol::WidgetId)> = ui
        .widgets
        .iter()
        .filter(|(id, _)| ui.core().polish_tag(**id) == Some(tag) && !ui.is_hidden(**id))
        .map(|(id, w)| (w.order, *id))
        .collect();
    hits.sort();
    hits.into_iter().map(|(_, id)| id).collect()
}
