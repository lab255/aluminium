//! A backend-neutral view of a native widget tree, and its text rendering.
//!
//! Every scenario target (headless, recorder, native driver) describes what
//! it sees as a [`Tree`]: the windows, and per widget its id, native parent,
//! document position and a [`WidgetSnapshot`] of its state. Locators resolve
//! against it, expectations read it, and [`Tree::render`] turns it into the
//! text used by snapshot files, so two targets that agree produce identical
//! text.

use aluminium_core::inspect::WidgetSnapshot;
use aluminium_core::{AccessibilityRole, NativeParent, Rect, WidgetId, WidgetKind, WindowId};
use std::collections::HashMap;
use std::fmt::Write as _;

/// A window as a target sees it.
#[derive(Clone, PartialEq, Debug)]
pub struct WindowInfo {
    pub id: WindowId,
    pub title: String,
    pub width: f32,
    pub height: f32,
    pub open: bool,
    /// Whether this state was read back from the window itself. A native
    /// driver that cannot read a window back leaves it `false`; the
    /// rendering then says so, and a snapshot that includes it fails.
    pub verified: bool,
}

/// A native widget as a target sees it.
#[derive(Clone, PartialEq, Debug)]
pub struct NodeInfo {
    pub id: WidgetId,
    pub parent: NativeParent,
    /// Position in the native tree: a pre-order walk of each window in id
    /// order, with siblings in native order (which the contract requires to
    /// be document order). The rendering and locators use it. See
    /// [`document_positions`].
    pub order: u64,
    /// Placeholder text, used only to locate inputs.
    pub placeholder: String,
    /// The test identifier (`AccessibilityIdentifier`), used only to
    /// locate widgets.
    pub test_id: Option<String>,
    /// `Prop::Clickable` (a surface that takes clicks, such as a themed
    /// button), as the reference applied it. A click located on a static
    /// widget inside one goes to it (see [`Locator::resolve_click`]).
    ///
    /// [`Locator::resolve_click`]: crate::Locator::resolve_click
    pub clickable: bool,
    /// `Prop::ContextMenu`, as the reference applied it. A secondary click
    /// located on a widget without one goes to the nearest container that
    /// has one (see [`Locator::resolve_context_menu`]): a list row, by its
    /// title.
    ///
    /// [`Locator::resolve_context_menu`]: crate::Locator::resolve_context_menu
    pub context_menu: bool,
    /// `Prop::ButtonRole`, as the reference applied it, to locate a
    /// dialog's default or cancel button ([`Locator::Role`]).
    ///
    /// [`Locator::Role`]: crate::Locator::Role
    pub button_role: aluminium_core::ButtonRole,
    /// What it is to assistive technology, as the reference has it
    /// ([`role_of`]), to locate a control that is drawn on a surface by what
    /// it is ([`Locator::Nth`]).
    ///
    /// [`Locator::Nth`]: crate::Locator::Nth
    pub role: AccessibilityRole,
    /// Whether it is a surface that assistive technology passes over, as the
    /// reference has it: the box a field is drawn in
    /// ([`FakeWidget::is_presentational`](aluminium_core::headless::FakeWidget::is_presentational)).
    pub presentational: bool,
    /// The accessible name the app gave it (`Prop::AccessibilityLabel`),
    /// as the reference applied it, to locate a widget that shows no text
    /// of its own ([`Locator::Label`]).
    ///
    /// [`Locator::Label`]: crate::Locator::Label
    pub a11y_label: Option<String>,
    /// The widget's state; `None` when a native driver has no widget for an
    /// id the reference tree contains.
    pub state: Option<WidgetSnapshot>,
}

/// Windows and widgets as one target sees them.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Tree {
    pub windows: Vec<WindowInfo>,
    pub nodes: Vec<NodeInfo>,
    /// Inconsistencies the target found that no locator would reveal, such
    /// as a widget the app destroyed that the backend still has. The runner
    /// fails the scenario at the first step after which any exist.
    pub problems: Vec<String>,
}

/// The role of a widget of `kind`: the one it was `given`
/// (`Prop::AccessibilityRole`, of a surface or an image), else its kind's. A
/// surface that takes clicks is a button.
pub fn role_of(
    kind: WidgetKind,
    given: Option<AccessibilityRole>,
    clickable: bool,
) -> AccessibilityRole {
    match given {
        Some(role) if matches!(kind, WidgetKind::Surface | WidgetKind::Image) => role,
        _ if kind == WidgetKind::Surface && clickable => AccessibilityRole::Button,
        _ => kind.accessibility_role(),
    }
}

/// The kind of control that a surface with this role is drawn as, if it is
/// one: a themed control, which a user meets as they meet the platform's own.
pub fn drawn_kind(role: AccessibilityRole) -> Option<WidgetKind> {
    use AccessibilityRole as R;
    Some(match role {
        R::Button => WidgetKind::Button,
        R::Checkbox => WidgetKind::Checkbox,
        R::Switch => WidgetKind::Switch,
        R::Slider => WidgetKind::Slider,
        R::SpinButton => WidgetKind::NumberInput,
        R::ProgressIndicator => WidgetKind::ProgressBar,
        R::PopUpButton => WidgetKind::Select,
        R::RadioGroup => WidgetKind::RadioGroup,
        _ => return None,
    })
}

impl NodeInfo {
    /// The control that this surface is drawn as; `None` for another widget.
    pub fn drawn(&self) -> Option<WidgetKind> {
        let surface = self.state.as_ref()?.kind == WidgetKind::Surface;
        surface.then(|| drawn_kind(self.role)).flatten()
    }

    /// The kind it is found as: the control it is drawn as, else its own. A
    /// drawn button is found by its title; surfaces that only take a click are
    /// buttons too. `None` for a surface that is no widget to a user.
    pub fn shown_kind(&self) -> Option<WidgetKind> {
        if self.presentational {
            return None;
        }
        let drawn = self.drawn().filter(|kind| *kind != WidgetKind::Button);
        Some(drawn.unwrap_or(self.state.as_ref()?.kind))
    }
}

impl Tree {
    /// The node with this id.
    pub fn node(&self, id: WidgetId) -> Option<&NodeInfo> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// The control that widget `id` is drawn as ([`NodeInfo::drawn`]).
    pub fn drawn(&self, id: WidgetId) -> Option<WidgetKind> {
        self.node(id)?.drawn()
    }

    /// The `index`-th option of the radio group drawn on surface `group`.
    /// To assistive technology the group is one element and its options are none, so
    /// they are found by what takes a click there.
    pub fn radio_button(&self, group: WidgetId, index: usize) -> Result<WidgetId, String> {
        let within = |node: &NodeInfo| {
            let mut parent = container_of(node.parent);
            while let Some(id) = parent {
                if id == group {
                    return true;
                }
                parent = self.node(id).and_then(|n| container_of(n.parent));
            }
            false
        };
        let options = self.in_order().into_iter();
        let mut options = options.filter(|n| n.clickable && within(n));
        let option = options.nth(index).map(|n| n.id);
        option.ok_or_else(|| format!("{group} has no option {index}"))
    }

    /// Whether `id` is hidden: its own state says so, or a native ancestor
    /// (the scroll or surface it is parented to, transitively) is hidden.
    /// Drivers may report either a widget's own `Hidden` or its effective
    /// visibility; this gives both the same meaning.
    pub fn effectively_hidden(&self, id: WidgetId) -> bool {
        let mut current = Some(id);
        while let Some(id) = current {
            let Some(node) = self.node(id) else {
                return false;
            };
            if node.state.as_ref().is_some_and(|s| s.hidden) {
                return true;
            }
            current = container_of(node.parent);
        }
        false
    }

    /// The widgets showing exactly `text`.
    pub fn showing(&self, text: &str) -> Vec<WidgetId> {
        self.nodes
            .iter()
            .filter(|n| n.state.as_ref().and_then(|s| s.text.as_deref()) == Some(text))
            .map(|n| n.id)
            .collect()
    }

    /// The window `id` is in.
    pub fn window_of(&self, id: WidgetId) -> Option<WindowId> {
        let mut parent = self.node(id)?.parent;
        loop {
            if let NativeParent::Window(window) = parent {
                return Some(window);
            }
            parent = self.node(container_of(parent)?)?.parent;
        }
    }

    /// Nodes in document order.
    pub fn in_order(&self) -> Vec<&NodeInfo> {
        let mut nodes: Vec<&NodeInfo> = self.nodes.iter().collect();
        nodes.sort_by_key(|n| n.order);
        nodes
    }

    /// Render as indented text: each window, then its widgets nested under
    /// their native parents in document order. The format is stable and
    /// meant for snapshot files and failure messages.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let mut windows = self.windows.clone();
        windows.sort_by_key(|w| w.id);
        let nodes = self.in_order();
        for w in &windows {
            if !w.verified {
                let _ = writeln!(out, "window {} <state not read back>", w.id.0);
                self.render_children(&mut out, &nodes, NativeParent::Window(w.id), 1);
                continue;
            }
            let _ = writeln!(
                out,
                "window {} {:?} {}x{}{}",
                w.id.0,
                w.title,
                num(w.width),
                num(w.height),
                if w.open { "" } else { " closed" }
            );
            self.render_children(&mut out, &nodes, NativeParent::Window(w.id), 1);
        }
        // Widgets whose parent chain does not reach a known window would be
        // a contract violation; show them rather than hide them.
        let reachable = self.reachable(&windows);
        for n in nodes.iter().filter(|n| !reachable.contains(&n.id)) {
            let _ = writeln!(out, "orphan {}", line(n));
        }
        for problem in &self.problems {
            let _ = writeln!(out, "problem: {problem}");
        }
        out
    }

    /// [`Tree::render`] for one window: its header line and its widgets,
    /// which is what a visual snapshot's layout check compares.
    pub fn render_window(&self, window: WindowId) -> String {
        let mut single = self.clone();
        single.windows.retain(|w| w.id == window);
        single.problems.clear();
        let reachable = single.reachable(&single.windows.clone());
        single.nodes.retain(|n| reachable.contains(&n.id));
        single.render()
    }

    /// Take the native structure a driver reported (see
    /// [`crate::TestDriverExt::native_tree`]) over the reference's: each
    /// listed widget moves to its native parent, a listed widget the tree
    /// lacks is added with the state `snapshot` gives (skipped when it
    /// gives none), and a widget the list lacks is not mounted natively, so
    /// it loses its state (rendered as a missing native widget). Document
    /// positions are then recomputed: siblings keep the reference's order,
    /// with widgets only the native side has after them in native order.
    pub fn adopt_native_structure(
        &mut self,
        native: &[(WidgetId, Option<NativeParent>)],
        snapshot: impl Fn(WidgetId) -> Option<WidgetSnapshot>,
    ) {
        let index: HashMap<WidgetId, usize> = native
            .iter()
            .enumerate()
            .map(|(i, (id, _))| (*id, i))
            .collect();
        for node in &mut self.nodes {
            match index.get(&node.id) {
                Some(&i) => {
                    if let Some(parent) = native[i].1 {
                        node.parent = parent;
                    }
                }
                None => node.state = None,
            }
        }
        let first_window = self.windows.iter().map(|w| w.id).min();
        for &(id, parent) in native {
            if self.node(id).is_some() {
                continue;
            }
            let (Some(state), Some(parent)) = (
                snapshot(id),
                parent.or(first_window.map(NativeParent::Window)),
            ) else {
                continue;
            };
            self.nodes.push(NodeInfo {
                id,
                parent,
                order: u64::MAX,
                placeholder: String::new(),
                test_id: None,
                clickable: false,
                context_menu: false,
                button_role: aluminium_core::ButtonRole::Normal,
                role: state.kind.accessibility_role(),
                presentational: false,
                a11y_label: None,
                state: Some(state),
            });
        }
        let key: HashMap<WidgetId, (u64, usize)> = self
            .nodes
            .iter()
            .map(|n| (n.id, (n.order, index.get(&n.id).copied().unwrap_or(0))))
            .collect();
        let positions = document_positions(self.windows.iter().map(|w| w.id), |parent| {
            let mut ids: Vec<WidgetId> = self
                .nodes
                .iter()
                .filter(|n| n.parent == parent)
                .map(|n| n.id)
                .collect();
            ids.sort_by_key(|id| key[id]);
            ids
        });
        for node in &mut self.nodes {
            node.order = positions.get(&node.id).copied().unwrap_or(u64::MAX);
        }
    }

    fn render_children(
        &self,
        out: &mut String,
        nodes: &[&NodeInfo],
        parent: NativeParent,
        depth: usize,
    ) {
        for n in nodes.iter().filter(|n| n.parent == parent) {
            let _ = writeln!(out, "{}{}", "  ".repeat(depth), line(n));
            for child_parent in content_parents(n.id) {
                self.render_children(out, nodes, child_parent, depth + 1);
            }
        }
    }

    fn reachable(&self, windows: &[WindowInfo]) -> Vec<WidgetId> {
        let ids: Vec<WindowId> = windows.iter().map(|w| w.id).collect();
        self.reachable_from(&ids)
    }

    /// The widgets under `windows`, through native parents.
    pub(crate) fn reachable_from(&self, windows: &[WindowId]) -> Vec<WidgetId> {
        let mut found = Vec::new();
        let mut frontier: Vec<NativeParent> =
            windows.iter().map(|&w| NativeParent::Window(w)).collect();
        while let Some(parent) = frontier.pop() {
            for n in self.nodes.iter().filter(|n| n.parent == parent) {
                found.push(n.id);
                frontier.extend(content_parents(n.id));
                // A table's hosted cells, which no id names in advance.
                for m in &self.nodes {
                    if let NativeParent::TableCell(cell) = m.parent {
                        if cell.table == n.id && !frontier.contains(&m.parent) {
                            frontier.push(m.parent);
                        }
                    }
                }
            }
        }
        found
    }
}

/// One widget's line: kind, id, quoted text, frame, then kind-specific
/// state.
fn line(n: &NodeInfo) -> String {
    let Some(s) = &n.state else {
        return format!("<missing native widget> {}", n.id);
    };
    let mut out = format!("{:?} {}", s.kind, n.id);
    if let Some(text) = &s.text {
        let _ = write!(out, " {text:?}");
    }
    let _ = write!(out, " {}", frame(s.frame));
    if !s.enabled {
        out.push_str(" disabled");
    }
    if let Some(checked) = s.checked {
        out.push_str(if checked { " checked" } else { " unchecked" });
    }
    if let Some(value) = s.value {
        let _ = write!(out, " value={}", num64(value));
    }
    if let Some(selected) = s.selected {
        let _ = write!(out, " selected={selected}");
    }
    if s.hidden {
        out.push_str(" hidden");
    }
    if s.focused {
        out.push_str(" focused");
    }
    out
}

/// `[x,y wxh]` with integral values printed without a fraction.
pub fn frame(r: Rect) -> String {
    format!(
        "[{},{} {}x{}]",
        num(r.x),
        num(r.y),
        num(r.width),
        num(r.height)
    )
}

fn num(v: f32) -> String {
    if v.fract() == 0.0 && v.abs() < 1e7 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn num64(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// The widget state a native driver would report, built from the fields a
/// headless model tracks. Only the fields that apply to `kind` are set, the
/// same rule [`WidgetSnapshot`] documents for drivers.
#[allow(clippy::too_many_arguments)]
pub(crate) fn state_snapshot(
    kind: WidgetKind,
    frame: Rect,
    text: &str,
    enabled: bool,
    checked: bool,
    value: f64,
    selected: usize,
    item_count: usize,
) -> WidgetSnapshot {
    let mut s = WidgetSnapshot::new(kind, frame);
    s.enabled = enabled;
    match kind {
        WidgetKind::Label
        | WidgetKind::Button
        | WidgetKind::Checkbox
        | WidgetKind::TextInput
        | WidgetKind::SecureInput
        | WidgetKind::TextArea
        | WidgetKind::LogView => s.text = Some(text.to_string()),
        _ => {}
    }
    if matches!(kind, WidgetKind::Checkbox | WidgetKind::Switch) {
        s.checked = Some(checked);
    }
    if matches!(
        kind,
        WidgetKind::Slider | WidgetKind::ProgressBar | WidgetKind::NumberInput
    ) {
        s.value = Some(value);
    }
    if matches!(kind, WidgetKind::Select | WidgetKind::RadioGroup) && item_count > 0 {
        s.selected = Some(selected);
    }
    s
}

/// Each widget's [`NodeInfo::order`]: its index in a pre-order walk of the
/// native tree, visiting `windows` in id order and each parent's
/// `children` in native order. A scroll's or surface's content follows the
/// widget itself. Widgets the walk never reaches get `u64::MAX`; that is a
/// contract violation, and [`Tree::render`] lists them as orphans.
pub fn document_positions(
    windows: impl IntoIterator<Item = WindowId>,
    children: impl Fn(NativeParent) -> Vec<WidgetId>,
) -> HashMap<WidgetId, u64> {
    fn walk(
        parent: NativeParent,
        children: &dyn Fn(NativeParent) -> Vec<WidgetId>,
        out: &mut HashMap<WidgetId, u64>,
    ) {
        for id in children(parent) {
            let next = out.len() as u64;
            out.insert(id, next);
            for parent in content_parents(id) {
                walk(parent, children, out);
            }
        }
    }
    let mut windows: Vec<WindowId> = windows.into_iter().collect();
    windows.sort();
    let mut out = HashMap::new();
    for window in windows {
        walk(NativeParent::Window(window), &children, &mut out);
    }
    out
}

/// The most panes a split view's content is looked for in.
pub(crate) const MAX_SPLIT_PANES: u32 = 16;

/// The native parents a widget's content can live in, in document order: a
/// scroll view's or surface's content, then each pane of a split view.
pub(crate) fn content_parents(id: WidgetId) -> impl Iterator<Item = NativeParent> {
    [
        NativeParent::ScrollContent(id),
        NativeParent::SurfaceContent(id),
    ]
    .into_iter()
    .chain((0..MAX_SPLIT_PANES).map(move |pane| NativeParent::SplitPane { split: id, pane }))
}

/// The widget whose content `parent` is (`None` for a window).
pub(crate) fn container_of(parent: NativeParent) -> Option<WidgetId> {
    match parent {
        NativeParent::ScrollContent(p) | NativeParent::SurfaceContent(p) => Some(p),
        NativeParent::SplitPane { split, .. } => Some(split),
        _ => None,
    }
}

/// Where widget `id` shows in its window, for a target that lays scroll
/// content out unscrolled (the core keeps no scroll offset): each scroll
/// view enclosing it is taken as scrolled the least that shows the last
/// widget inside it in `revealed` (the `ScrollToVisible`s it was sent, in
/// order), as a platform scrolls: content past the view's far edge moves
/// just inside. `parent_of` gives a widget's native parent, `absolute` its
/// unscrolled frame in window coordinates.
pub(crate) fn revealed_frame(
    id: WidgetId,
    parent_of: impl Fn(WidgetId) -> Option<NativeParent>,
    absolute: impl Fn(WidgetId) -> aluminium_core::Rect,
    revealed: &[WidgetId],
) -> aluminium_core::Rect {
    let inside = |mut w: WidgetId, scroll: WidgetId| loop {
        match parent_of(w) {
            Some(NativeParent::ScrollContent(s)) if s == scroll => break true,
            Some(up) => match container_of(up) {
                Some(p) => w = p,
                None => break false,
            },
            None => break false,
        }
    };
    let past = |near: f32, extent: f32, view_near: f32, view_extent: f32| {
        (near + extent - (view_near + view_extent)).max(0.0)
    };
    let mut frame = absolute(id);
    let mut parent = parent_of(id);
    while let Some(up) = parent {
        let Some(container) = container_of(up) else {
            break;
        };
        if let NativeParent::ScrollContent(scroll) = up {
            if let Some(&shown) = revealed.iter().rev().find(|&&w| inside(w, scroll)) {
                let (view, target) = (absolute(scroll), absolute(shown));
                frame.x -= past(target.x, target.width, view.x, view.width);
                frame.y -= past(target.y, target.height, view.y, view.height);
            }
        }
        parent = parent_of(container);
    }
    frame
}
