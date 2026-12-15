//! Accessibility: the protocol's accessibility props on `GtkAccessible`,
//! which GTK exports to AT-SPI.
//!
//! * `AccessibilityLabel` and `AccessibilityHelp` are the accessible
//!   `label` and `description` properties (an empty string resets them, so
//!   GTK's own name, a button's text say, applies again).
//! * `AccessibilityHidden` is the accessible `hidden` state, which removes
//!   the widget and its content from the AT-SPI tree.
//! * `AccessibilityIdentifier` is the widget name.
//! * `AccessibilityRole` (surfaces and images) is the accessible role. GTK
//!   fixes a widget's role when it is constructed, so the role comes from
//!   the `Create` props ([`initial_role`]); a clickable surface without an
//!   explicit role is a button. A later change of role cannot be applied
//!   and is logged in debug builds.
//!
//! The props go on the widget assistive technology sees as the control:
//! the switch or scale inside the backend's centring wrapper, the text view
//! inside a text area's scrolled window ([`node`]).

use super::native::Native;
use super::WidgetEntry;
use aluminium_core::protocol::{AccessibilityRole, Prop, WidgetKind};
use gtk4::prelude::*;

/// The GTK role closest to a protocol role.
pub(crate) fn gtk_role(role: AccessibilityRole) -> gtk4::AccessibleRole {
    use gtk4::AccessibleRole as G;
    match role {
        AccessibilityRole::Group => G::Group,
        AccessibilityRole::Text => G::Label,
        AccessibilityRole::Heading => G::Heading,
        AccessibilityRole::Button => G::Button,
        AccessibilityRole::Link => G::Link,
        AccessibilityRole::Checkbox => G::Checkbox,
        AccessibilityRole::Switch => G::Switch,
        AccessibilityRole::RadioGroup => G::RadioGroup,
        AccessibilityRole::RadioButton => G::Radio,
        AccessibilityRole::Slider => G::Slider,
        AccessibilityRole::ProgressIndicator => G::ProgressBar,
        AccessibilityRole::PopUpButton => G::ComboBox,
        AccessibilityRole::TextField
        | AccessibilityRole::SecureTextField
        | AccessibilityRole::TextArea => G::TextBox,
        AccessibilityRole::SpinButton => G::SpinButton,
        AccessibilityRole::Image => G::Img,
        AccessibilityRole::ScrollArea => G::Generic,
        AccessibilityRole::Separator => G::Separator,
        AccessibilityRole::List => G::List,
        AccessibilityRole::ListItem => G::ListItem,
        AccessibilityRole::Status => G::Status,
        other => {
            aluminium_core::unhandled!("gtk", "AccessibilityRole", &other);
            G::Group
        }
    }
}

/// The role a surface or image is constructed with, from its `Create`
/// props: an explicit `AccessibilityRole`, else a button for a clickable
/// surface. `None` keeps the widget's own role.
pub(super) fn initial_role(kind: WidgetKind, props: &[Prop]) -> Option<gtk4::AccessibleRole> {
    // A shape is an image to assistive technology (when it has a label;
    // `sync_hidden` hides it otherwise).
    if kind == WidgetKind::Shape {
        return Some(gtk4::AccessibleRole::Img);
    }
    if !matches!(kind, WidgetKind::Surface | WidgetKind::Image) {
        return None;
    }
    let explicit = props.iter().rev().find_map(|p| match p {
        Prop::AccessibilityRole(role) => Some(*role),
        _ => None,
    });
    let clickable = props.iter().any(|p| matches!(p, Prop::Clickable(true)));
    match (explicit, kind) {
        (Some(role), _) => Some(gtk_role(role)),
        (None, WidgetKind::Surface) if clickable => Some(gtk4::AccessibleRole::Button),
        _ => None,
    }
}

/// The widget assistive technology sees as the control.
pub(crate) fn node(native: &Native) -> gtk4::Widget {
    match native {
        Native::Switch { switch, .. } => switch.clone().upcast(),
        Native::Scale { scale, .. } => scale.clone().upcast(),
        Native::TextArea { view, .. } => view.clone().upcast(),
        Native::Log(log) => log.view.clone().upcast(),
        other => other.root(),
    }
}

/// Apply the accessibility props. Returns `false` for any other prop.
pub(super) fn apply(entry: &mut WidgetEntry, prop: &Prop) -> bool {
    let node = node(&entry.native);
    match prop {
        Prop::AccessibilityLabel(label) => {
            if label.is_empty() {
                node.reset_property(gtk4::AccessibleProperty::Label);
                entry.state.a11y_label = None;
                if entry.kind == WidgetKind::Surface && !entry.state.control.items.is_empty() {
                    sync_selected(entry);
                }
            } else {
                node.update_property(&[gtk4::accessible::Property::Label(label)]);
                if matches!(entry.native, Native::Select { .. }) {
                    // A drop-down is labelled by its displayed item, and
                    // the relation outranks the label property.
                    node.reset_relation(gtk4::AccessibleRelation::LabelledBy);
                }
                entry.state.a11y_label = Some(label.clone());
            }
            // A shape is exposed only while it has a label.
            if entry.kind == WidgetKind::Shape {
                sync_hidden(entry);
            }
        }
        Prop::AccessibilityHelp(help) => {
            if help.is_empty() {
                node.reset_property(gtk4::AccessibleProperty::Description);
                entry.state.a11y_help = None;
            } else {
                node.update_property(&[gtk4::accessible::Property::Description(help)]);
                entry.state.a11y_help = Some(help.clone());
            }
        }
        Prop::AccessibilityHidden(hidden) => {
            entry.state.a11y_hidden = *hidden;
            sync_hidden(entry);
        }
        Prop::AccessibilityIdentifier(identifier) => {
            node.set_widget_name(identifier);
            entry.state.a11y_identifier = (!identifier.is_empty()).then(|| identifier.clone());
        }
        Prop::AccessibilityRole(role) => {
            if matches!(entry.kind, WidgetKind::Surface | WidgetKind::Image) {
                if node.accessible_role() != gtk_role(*role) {
                    // Fixed at construction; see the module docs.
                    aluminium_core::unhandled!("gtk", "AccessibilityRole change", role);
                }
                entry.state.a11y_role = Some(*role);
            }
        }
        Prop::AccessibilitySelected(selected) => {
            node.update_state(&[gtk4::accessible::State::Selected(Some(*selected))]);
            // Which of a radio group's options is chosen is their checked
            // state, as GTK's own radio buttons have it.
            if node.accessible_role() == gtk4::AccessibleRole::Radio {
                entry.state.control.checked = *selected;
                sync_checked(&node, &entry.state.control);
            }
        }
        Prop::AccessibilityRequired(required) => {
            node.update_property(&[gtk4::accessible::Property::Required(*required)]);
        }
        prop if entry.kind == WidgetKind::Surface => return apply_control_state(entry, prop),
        _ => return false,
    }
    true
}

/// A themed control's state on its surface (`Enabled`, `Checked`,
/// `Indeterminate`, `Value` with `Range`, `Items` with `Selected`), which
/// the core sends so assistive technology sees the control the surface
/// draws: GTK's accessible `disabled`, `checked` and `busy` states and its
/// `value-*` properties, which AT-SPI exports as the states and the Value
/// interface. `Enabled` also goes on to `props` (returns `false`), which
/// makes the surface insensitive: a disabled themed control takes no input
/// natively, as the reference reports it. Returns `false` for any other
/// prop.
fn apply_control_state(entry: &mut WidgetEntry, prop: &Prop) -> bool {
    let node = node(&entry.native);
    let control = &mut entry.state.control;
    match prop {
        Prop::Enabled(enabled) => {
            node.update_state(&[gtk4::accessible::State::Disabled(!*enabled)]);
            // Keyboard dispatch reads it too: a disabled role surface takes
            // no Return or Escape.
            entry.state.disabled = !*enabled;
            return false;
        }
        Prop::Checked(checked) => {
            control.checked = *checked;
            sync_checked(&node, control);
        }
        Prop::Indeterminate(on) => {
            control.indeterminate = *on;
            node.update_state(&[gtk4::accessible::State::Busy(*on)]);
            sync_checked(&node, control);
        }
        Prop::Value(value) => {
            node.update_property(&[gtk4::accessible::Property::ValueNow(*value)]);
        }
        Prop::Range { min, max } => {
            node.update_property(&[
                gtk4::accessible::Property::ValueMin(*min),
                gtk4::accessible::Property::ValueMax(*max),
            ]);
        }
        Prop::Items(items) => {
            control.items = items.clone();
            sync_selected(entry);
        }
        Prop::Selected(selected) => {
            control.selected = *selected;
            sync_selected(entry);
        }
        _ => return false,
    }
    true
}

/// The checked state, mixed while indeterminate.
fn sync_checked(node: &gtk4::Widget, control: &super::ControlState) {
    use gtk4::AccessibleTristate as T;
    let state = match (control.indeterminate, control.checked) {
        (true, _) => T::Mixed,
        (false, true) => T::True,
        (false, false) => T::False,
    };
    node.update_state(&[gtk4::accessible::State::Checked(state)]);
}

/// The selected item's title as the value text (a themed select or radio
/// group is one element whose value is its choice).
///
/// GTK 4.14's AT-SPI Value interface has no text, so while the app gives
/// the control no label the selected item is also its accessible name, as
/// GTK names its own drop-down after the displayed item.
fn sync_selected(entry: &mut WidgetEntry) {
    let node = node(&entry.native);
    let item = entry.state.control.items.get(entry.state.control.selected);
    match item {
        Some(item) => node.update_property(&[gtk4::accessible::Property::ValueText(item)]),
        None => node.reset_property(gtk4::AccessibleProperty::ValueText),
    }
    if entry.state.a11y_label.is_none() {
        match item {
            Some(item) => node.update_property(&[gtk4::accessible::Property::Label(item)]),
            None => node.reset_property(gtk4::AccessibleProperty::Label),
        }
    }
}

/// Whether assistive technology must not see the widget: the app hid it,
/// or it is a shape without a label (decoration, per contract).
pub(crate) fn effectively_hidden(entry: &WidgetEntry) -> bool {
    entry.state.a11y_hidden || (entry.kind == WidgetKind::Shape && entry.state.a11y_label.is_none())
}

/// Put [`effectively_hidden`] on the root's accessible `hidden` state. On
/// the root: the whole widget (a surface's content too). GTK's AT-SPI
/// bridge leaves it out of its parent's children and sends a
/// children-changed removal (an addition when it clears). It can change
/// either way at any time.
pub(super) fn sync_hidden(entry: &mut WidgetEntry) {
    let hidden = effectively_hidden(entry);
    let root = entry.native.root();
    root.update_state(&[gtk4::accessible::State::Hidden(hidden)]);
    if !entry.state.a11y_hidden_watched {
        // Mapping the widget clears the state: set again then.
        entry.state.a11y_hidden_watched = true;
        root.connect_map(|root| {
            // GTK marks a widget not hidden as it maps it, after this
            // handler: set the app's value again once it has.
            let weak = root.downgrade();
            gtk4::glib::idle_add_local_full(gtk4::glib::Priority::HIGH, move || {
                if let Some(root) = weak.upgrade() {
                    // SAFETY: the key only ever holds a `bool`.
                    let hidden = unsafe { root.data::<bool>(HIDDEN_KEY).map(|p| *p.as_ref()) };
                    if hidden == Some(true) && root.is_mapped() {
                        root.update_state(&[gtk4::accessible::State::Hidden(true)]);
                    }
                }
                gtk4::glib::ControlFlow::Break
            });
        });
    }
    // SAFETY: the key only ever holds a `bool`.
    unsafe { root.set_data(HIDDEN_KEY, hidden) };
}

/// Object data holding a widget's effective accessible `hidden` state.
const HIDDEN_KEY: &str = "alu-a11y-hidden";

/// Reading GTK's accessibility tree back from AT-SPI, for the test driver.
pub(crate) mod atspi {
    use super::super::canvas::Canvas;
    use super::super::native::Native;
    use super::super::{Shared, State};
    use aluminium_core::protocol::{AccessibilityRole, WidgetId, WidgetKind, WindowId};
    use gtk4::gio;
    use gtk4::glib;
    use gtk4::prelude::*;
    use std::fmt::Write as _;

    const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
    /// AT-SPI state bits (`AtspiStateType`).
    const CHECKED: u32 = 4;
    const BUSY: u32 = 3;
    const FOCUSABLE: u32 = 11;
    const FOCUSED: u32 = 12;
    const MULTI_LINE: u32 = 17;
    const SENSITIVE: u32 = 24;
    const SELECTED: u32 = 23;
    const REQUIRED: u32 = 33;
    /// `ATSPI_ROLE_PASSWORD_TEXT`.
    const ROLE_PASSWORD_TEXT: u32 = 40;
    const TIMEOUT_MS: i32 = 5000;

    /// An object on the accessibility bus.
    #[derive(Clone, Debug)]
    struct Node {
        bus: String,
        path: String,
    }

    struct Bus {
        conn: gio::DBusConnection,
    }

    impl Bus {
        fn connect() -> Result<Self, String> {
            let context = glib::MainContext::default();
            let session = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
                .map_err(|e| format!("no D-Bus session bus: {e}"))?;
            let reply = context
                .block_on(session.call_future(
                    Some("org.a11y.Bus"),
                    "/org/a11y/bus",
                    "org.a11y.Bus",
                    "GetAddress",
                    None,
                    None,
                    gio::DBusCallFlags::NONE,
                    TIMEOUT_MS,
                ))
                .map_err(|e| format!("no accessibility bus (is at-spi2-core installed?): {e}"))?;
            let address: String = reply.child_value(0).get().unwrap_or_default();
            let conn = context
                .block_on(gio::DBusConnection::for_address_future(
                    &address,
                    gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                        | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
                    None::<&gio::DBusAuthObserver>,
                ))
                .map_err(|e| format!("cannot connect to the accessibility bus: {e}"))?;
            Ok(Bus { conn })
        }

        fn call(
            &self,
            node: &Node,
            iface: &str,
            method: &str,
            args: Option<&glib::Variant>,
        ) -> Result<glib::Variant, String> {
            glib::MainContext::default()
                .block_on(self.conn.call_future(
                    Some(&node.bus),
                    &node.path,
                    iface,
                    method,
                    args,
                    None,
                    gio::DBusCallFlags::NONE,
                    TIMEOUT_MS,
                ))
                .map_err(|e| format!("{iface}.{method} on {}: {e}", node.path))
        }

        fn property(&self, node: &Node, iface: &str, name: &str) -> Option<glib::Variant> {
            self.call(
                node,
                "org.freedesktop.DBus.Properties",
                "Get",
                Some(&(iface, name).to_variant()),
            )
            .ok()?
            .child_value(0)
            .as_variant()
        }

        fn string_property(&self, node: &Node, name: &str) -> String {
            self.property(node, ACCESSIBLE, name)
                .and_then(|v| v.get::<String>())
                .unwrap_or_default()
        }

        fn children(&self, node: &Node) -> Result<Vec<Node>, String> {
            let reply = self.call(node, ACCESSIBLE, "GetChildren", None)?;
            let list = reply.child_value(0);
            Ok((0..list.n_children())
                .map(|i| {
                    let child = list.child_value(i);
                    Node {
                        bus: child.child_value(0).get().unwrap_or_default(),
                        path: child.child_value(1).str().unwrap_or_default().to_owned(),
                    }
                })
                .collect())
        }

        fn role_name(&self, node: &Node) -> String {
            self.call(node, ACCESSIBLE, "GetRoleName", None)
                .ok()
                .and_then(|v| v.child_value(0).get())
                .unwrap_or_default()
        }

        fn role(&self, node: &Node) -> u32 {
            self.call(node, ACCESSIBLE, "GetRole", None)
                .ok()
                .and_then(|v| v.child_value(0).get())
                .unwrap_or_default()
        }

        fn states(&self, node: &Node) -> u64 {
            let Ok(reply) = self.call(node, ACCESSIBLE, "GetState", None) else {
                return 0;
            };
            let words = reply.child_value(0);
            let low: u32 = words.child_value(0).get().unwrap_or(0);
            let high: u32 = if words.n_children() > 1 {
                words.child_value(1).get().unwrap_or(0)
            } else {
                0
            };
            u64::from(low) | (u64::from(high) << 32)
        }

        fn attribute(&self, node: &Node, name: &str) -> Option<String> {
            let reply = self.call(node, ACCESSIBLE, "GetAttributes", None).ok()?;
            let map = reply.child_value(0);
            (0..map.n_children()).find_map(|i| {
                let entry = map.child_value(i);
                let key: String = entry.child_value(0).get()?;
                (key == name).then(|| entry.child_value(1).get())?
            })
        }

        fn text(&self, node: &Node) -> Option<String> {
            self.call(
                node,
                "org.a11y.atspi.Text",
                "GetText",
                Some(&(0i32, -1i32).to_variant()),
            )
            .ok()?
            .child_value(0)
            .get()
        }

        /// The Value interface's text (GTK's `value-text`), when set.
        fn value_text(&self, node: &Node) -> Option<String> {
            self.property(node, "org.a11y.atspi.Value", "Text")?.get()
        }

        fn value(&self, node: &Node) -> Option<f64> {
            self.property(node, "org.a11y.atspi.Value", "CurrentValue")?
                .get()
        }

        /// The first node below `node`, depth first, whose role name is
        /// `role`.
        fn find(&self, node: &Node, role: &str) -> Result<Option<Node>, String> {
            for child in self.children(node)? {
                if self.role_name(&child) == role {
                    return Ok(Some(child));
                }
                if let Some(found) = self.find(&child, role)? {
                    return Ok(Some(found));
                }
            }
            Ok(None)
        }
    }

    fn has(states: u64, bit: u32) -> bool {
        states & (1 << bit) != 0
    }

    /// The accessibility tree of every open window, read from AT-SPI, in
    /// the form of `HeadlessUi::a11y_tree`.
    pub(crate) fn dump(shared: &Shared) -> Result<String, String> {
        let bus = Bus::connect()?;
        let app = find_application(&bus)?;
        let top_levels = bus.children(&app)?;
        // Everything the walk needs from the backend's state, copied out
        // first: the D-Bus calls below run the main loop (GTK answers them
        // from it), and a timer or input handled meanwhile must find the
        // state free.
        let windows: Vec<(WindowId, String, Canvas, Vec<Item>)> = {
            let state = shared.state.borrow();
            let mut windows: Vec<_> = state
                .windows
                .iter()
                .map(|(id, w)| {
                    (
                        *id,
                        w.window.title().map(|t| t.to_string()).unwrap_or_default(),
                        w.root.clone(),
                        items(&state, &w.root),
                    )
                })
                .collect();
            windows.sort_by_key(|(id, ..)| *id);
            windows
        };
        let canvases: Vec<Canvas> = windows.iter().map(|w| w.2.clone()).collect();
        let nodes = window_nodes(&bus, &top_levels, &canvases)?;
        let mut out = String::new();
        for ((id, title, _, items), node) in windows.into_iter().zip(nodes) {
            let (window_node, canvas_node) =
                node.ok_or_else(|| format!("window {id:?} {title:?} is not in the AT-SPI tree"))?;
            let name = bus.string_property(&window_node, "Name");
            let _ = writeln!(out, "window {name:?}");
            walk(&bus, &canvas_node, &items, 1, &mut out)?;
        }
        Ok(out)
    }

    /// Which AT-SPI node under a widget's own is the control.
    #[derive(Clone, Copy)]
    enum Control {
        /// The widget's node itself.
        Own,
        /// Its first child (a switch or slider in its centring wrapper).
        FirstChild,
        /// The text box inside (a text view in its scrolled window).
        TextBox,
        /// The log inside (a log view's text view in its scrolled window).
        Log,
    }

    /// One presented widget, copied out of the backend's state.
    struct Item {
        id: WidgetId,
        kind: WidgetKind,
        control: Control,
        has_label: bool,
        has_help: bool,
        /// Whether the app gave this surface an interactive role (a
        /// themed control): it is focusable as that control is, so the
        /// dump does not say `focusable`.
        control_role: bool,
        /// The kind whose value the widget reports: its own, or for a
        /// surface with a control's role (a themed control) that
        /// control's, as the headless reference reads it.
        value_kind: WidgetKind,
        /// The test identifier, when the native widget carries it.
        identifier: Option<String>,
        /// A scroll's or surface's content.
        content: Option<Vec<Item>>,
    }

    /// The widgets of `canvas` assistive technology should be shown, in
    /// order: visible, and not `AccessibilityHidden`. The walk checks that
    /// GTK lists exactly these.
    fn items(state: &State, canvas: &super::super::canvas::Canvas) -> Vec<Item> {
        canvas
            .children()
            .iter()
            .filter(|child| child.is_visible())
            .filter_map(|child| state.roots.get(child).copied())
            .filter(|id| {
                state
                    .widgets
                    .get(id)
                    .is_some_and(|e| !super::effectively_hidden(e))
            })
            .filter_map(|id| {
                let entry = state.widgets.get(&id)?;
                let control = match &entry.native {
                    Native::Switch { .. } | Native::Scale { .. } => Control::FirstChild,
                    Native::TextArea { .. } => Control::TextBox,
                    Native::Log(_) => Control::Log,
                    _ => Control::Own,
                };
                let widget_name = super::node(&entry.native).widget_name().to_string();
                let identifier = (entry.state.a11y_identifier.as_deref()
                    == Some(widget_name.as_str()))
                .then_some(widget_name);
                let content = match &entry.native {
                    Native::Scroll { content, .. } => Some(items(state, content)),
                    Native::Surface { canvas, .. } => Some(items(state, canvas)),
                    _ => None,
                };
                Some(Item {
                    id,
                    kind: entry.kind,
                    control,
                    has_label: entry.state.a11y_label.is_some(),
                    has_help: entry.state.a11y_help.is_some(),
                    control_role: entry.state.a11y_role.is_some_and(|r| r.is_interactive()),
                    value_kind: value_kind(entry.kind, entry.state.a11y_role),
                    identifier,
                    content,
                })
            })
            .collect()
    }

    /// The headless reference's `value_kind`: a surface with a control's
    /// role reports that control's value.
    fn value_kind(kind: WidgetKind, role: Option<AccessibilityRole>) -> WidgetKind {
        if kind != WidgetKind::Surface {
            return kind;
        }
        match role {
            Some(AccessibilityRole::Checkbox) => WidgetKind::Checkbox,
            Some(AccessibilityRole::Switch) => WidgetKind::Switch,
            Some(AccessibilityRole::Slider) => WidgetKind::Slider,
            Some(AccessibilityRole::SpinButton) => WidgetKind::NumberInput,
            Some(AccessibilityRole::ProgressIndicator) => WidgetKind::ProgressBar,
            Some(AccessibilityRole::PopUpButton) => WidgetKind::Select,
            Some(AccessibilityRole::RadioGroup) => WidgetKind::RadioGroup,
            _ => WidgetKind::Surface,
        }
    }

    /// This process's application object on the accessibility bus.
    fn find_application(bus: &Bus) -> Result<Node, String> {
        let registry = Node {
            bus: "org.a11y.atspi.Registry".into(),
            path: "/org/a11y/atspi/accessible/root".into(),
        };
        let pid = std::process::id();
        let dbus = Node {
            bus: "org.freedesktop.DBus".into(),
            path: "/org/freedesktop/DBus".into(),
        };
        for app in bus.children(&registry)? {
            let owner = bus
                .call(
                    &dbus,
                    "org.freedesktop.DBus",
                    "GetConnectionUnixProcessID",
                    Some(&(app.bus.as_str(),).to_variant()),
                )
                .ok()
                .and_then(|v| v.child_value(0).get::<u32>());
            if owner == Some(pid) {
                return Ok(app);
            }
        }
        Err("this process has no application in the AT-SPI registry".into())
    }

    /// The AT-SPI top-level and root-canvas nodes of each window whose root
    /// canvas is in `canvases`, in that order (`None` for one not found).
    /// Windows are matched by identity, not by title (two windows may share
    /// one): each root canvas carries a unique accessible description while
    /// the top levels are read, removed again afterwards.
    /// How deep below its window a root canvas may be (libadwaita: dialog
    /// host, bin, breakpoint bin, toolbar view, layout box, canvas).
    const MAX_CHROME_DEPTH: usize = 8;

    fn window_nodes(
        bus: &Bus,
        top_levels: &[Node],
        canvases: &[Canvas],
    ) -> Result<Vec<Option<(Node, Node)>>, String> {
        use gtk4::accessible::Property;
        let marker = |i: usize| format!("aluminium-window-{}-{i}", std::process::id());
        for (i, canvas) in canvases.iter().enumerate() {
            canvas.update_property(&[Property::Description(&marker(i))]);
        }
        let found = (|| {
            let mut found: Vec<Option<(Node, Node)>> = vec![None; canvases.len()];
            for top in top_levels {
                // The root canvas is within the window's chrome: below the
                // layout box (which also holds the menu bar), the header
                // bar's toolbar view or overlay. Breadth first, a few
                // levels deep.
                let mut level = vec![top.clone()];
                'search: for _ in 0..MAX_CHROME_DEPTH {
                    let mut next = Vec::new();
                    for node in &level {
                        for child in bus.children(node)? {
                            let description = bus.string_property(&child, "Description");
                            if let Some(i) = (0..canvases.len()).find(|&i| description == marker(i))
                            {
                                found[i] = Some((top.clone(), child));
                                break 'search;
                            }
                            next.push(child);
                        }
                    }
                    level = next;
                }
            }
            Ok(found)
        })();
        for canvas in canvases {
            canvas.reset_property(gtk4::AccessibleProperty::Description);
        }
        found
    }

    /// The AT-SPI node of widget `id` (the node assistive technology sees
    /// as the control), found the way [`dump`] pairs widgets and nodes.
    fn locate(bus: &Bus, shared: &Shared, id: WidgetId) -> Result<Node, String> {
        let app = find_application(bus)?;
        let top_levels = bus.children(&app)?;
        let windows: Vec<(Canvas, Vec<Item>)> = {
            let state = shared.state.borrow();
            state
                .windows
                .values()
                .map(|w| (w.root.clone(), items(&state, &w.root)))
                .collect()
        };
        let canvases: Vec<Canvas> = windows.iter().map(|w| w.0.clone()).collect();
        let nodes = window_nodes(bus, &top_levels, &canvases)?;
        fn search(
            bus: &Bus,
            canvas_node: &Node,
            items: &[Item],
            id: WidgetId,
        ) -> Result<Option<Node>, String> {
            let nodes = bus.children(canvas_node)?;
            for (item, node) in items.iter().zip(nodes) {
                if item.id == id {
                    return Ok(Some(
                        match item.control {
                            Control::FirstChild => bus.children(&node)?.into_iter().next(),
                            Control::TextBox => bus.find(&node, "text box")?,
                            Control::Log => bus.find(&node, "log")?,
                            Control::Own => Some(node),
                        }
                        .ok_or_else(|| format!("{id}: control not in AT-SPI"))?,
                    ));
                }
                let inner = match (&item.content, item.kind) {
                    (Some(content), WidgetKind::Scroll) => match bus.find(&node, "group")? {
                        Some(content_node) => search(bus, &content_node, content, id)?,
                        None => None,
                    },
                    (Some(content), _) => search(bus, &node, content, id)?,
                    (None, _) => None,
                };
                if inner.is_some() {
                    return Ok(inner);
                }
            }
            Ok(None)
        }
        for ((_, items), node) in windows.into_iter().zip(nodes) {
            let Some((_, canvas_node)) = node else {
                continue;
            };
            if let Some(node) = search(bus, &canvas_node, &items, id)? {
                return Ok(node);
            }
        }
        Err(format!("{id} is not in the AT-SPI tree"))
    }

    /// The object path of widget `id`'s node on the accessibility bus.
    pub(crate) fn node_path(shared: &Shared, id: WidgetId) -> Result<String, String> {
        let bus = Bus::connect()?;
        Ok(locate(&bus, shared, id)?.path)
    }

    /// Records the objects GTK announces to assistive technology as added
    /// to or removed from its tree (the AT-SPI cache's `AddAccessible` and
    /// `RemoveAccessible`, and children-changed events), as `("add" |
    /// "remove", object path)`.
    pub(crate) struct Recorder {
        /// Unsubscribes when dropped.
        _subscription: gio::SignalSubscription,
        events: std::rc::Rc<std::cell::RefCell<Vec<(String, String)>>>,
    }

    impl Recorder {
        /// Register for the events with the AT-SPI registry (GTK sends them
        /// only while someone listens) and start recording.
        pub(crate) fn start() -> Result<Self, String> {
            let bus = Bus::connect()?;
            let registry = Node {
                bus: "org.a11y.atspi.Registry".into(),
                path: "/org/a11y/atspi/registry".into(),
            };
            const REGISTRY: &str = "org.a11y.atspi.Registry";
            for event in ["object:children-changed", "object:announcement"] {
                let empty: Vec<String> = Vec::new();
                bus.call(
                    &registry,
                    REGISTRY,
                    "RegisterEvent",
                    Some(&(event, empty, "").to_variant()),
                )
                .or_else(|_| {
                    bus.call(
                        &registry,
                        REGISTRY,
                        "RegisterEvent",
                        Some(&(event,).to_variant()),
                    )
                })?;
            }
            let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let sink = events.clone();
            let subscription = bus.conn.subscribe_to_signal(
                None,
                None,
                None,
                None,
                None,
                gio::DBusSignalFlags::NONE,
                move |signal| {
                    let args = signal.parameters;
                    // An object reference is `(bus name, object path)`.
                    let path_of = |reference: &glib::Variant| {
                        (reference.n_children() >= 2)
                            .then(|| reference.child_value(1).str().map(str::to_owned))
                            .flatten()
                    };
                    let event = match (signal.interface_name, signal.signal_name) {
                        // `(item)`, the item's first field its reference.
                        ("org.a11y.atspi.Cache", "AddAccessible") if args.n_children() == 1 => {
                            let item = args.child_value(0);
                            (item.n_children() > 0)
                                .then(|| path_of(&item.child_value(0)))
                                .flatten()
                                .map(|path| ("add".to_owned(), path))
                        }
                        ("org.a11y.atspi.Cache", "RemoveAccessible") if args.n_children() == 1 => {
                            path_of(&args.child_value(0)).map(|path| ("remove".to_owned(), path))
                        }
                        // `(detail, index, 0, <child reference>, properties)`.
                        ("org.a11y.atspi.Event.Object", "ChildrenChanged")
                            if args.n_children() >= 4 =>
                        {
                            let detail: String = args.child_value(0).get().unwrap_or_default();
                            let child = args.child_value(3);
                            let child = child.as_variant().unwrap_or(child);
                            path_of(&child).map(|path| (detail, path))
                        }
                        // `(detail, politeness, 0, <message>, properties)`:
                        // recorded as `("announcement", message)`.
                        ("org.a11y.atspi.Event.Object", "Announcement")
                            if args.n_children() >= 4 =>
                        {
                            let message = args.child_value(3);
                            let message = message.as_variant().unwrap_or(message);
                            message
                                .str()
                                .map(|m| ("announcement".to_owned(), m.to_owned()))
                        }
                        _ => None,
                    };
                    let Some((detail, path)) = event else {
                        return;
                    };
                    sink.borrow_mut().push((detail, path));
                },
            );
            Ok(Recorder {
                _subscription: subscription,
                events,
            })
        }

        /// The events recorded so far.
        pub(crate) fn events(&self) -> Vec<(String, String)> {
            self.events.borrow().clone()
        }
    }

    /// The names of the actions AT-SPI offers on widget `id`.
    pub(crate) fn actions(shared: &Shared, id: WidgetId) -> Result<Vec<String>, String> {
        const ACTION: &str = "org.a11y.atspi.Action";
        let bus = Bus::connect()?;
        let node = locate(&bus, shared, id)?;
        let count = bus
            .property(&node, ACTION, "NActions")
            .and_then(|v| v.get::<i32>())
            .unwrap_or(0);
        (0..count)
            .map(|i| {
                bus.call(&node, ACTION, "GetName", Some(&(i,).to_variant()))
                    .map(|v| v.child_value(0).get::<String>().unwrap_or_default())
            })
            .collect()
    }

    /// Ask AT-SPI to perform action `index` on widget `id`, as assistive
    /// technology does. AT-SPI's answer: whether it was performed.
    pub(crate) fn do_action(shared: &Shared, id: WidgetId, index: i32) -> Result<bool, String> {
        let bus = Bus::connect()?;
        let node = locate(&bus, shared, id)?;
        let reply = bus.call(
            &node,
            "org.a11y.atspi.Action",
            "DoAction",
            Some(&(index,).to_variant()),
        )?;
        Ok(reply.child_value(0).get::<bool>().unwrap_or(false))
    }

    /// Set the value of widget `id`, as assistive technology does.
    pub(crate) fn set_value(shared: &Shared, id: WidgetId, value: f64) -> Result<(), String> {
        let bus = Bus::connect()?;
        let node = locate(&bus, shared, id)?;
        let args = ("org.a11y.atspi.Value", "CurrentValue", value.to_variant()).to_variant();
        bus.call(&node, "org.freedesktop.DBus.Properties", "Set", Some(&args))?;
        Ok(())
    }

    /// Replace the text of widget `id`, as assistive technology does.
    pub(crate) fn set_text(shared: &Shared, id: WidgetId, text: &str) -> Result<(), String> {
        let bus = Bus::connect()?;
        let node = locate(&bus, shared, id)?;
        let args = (text,).to_variant();
        let iface = "org.a11y.atspi.EditableText";
        bus.call(&node, iface, "SetTextContents", Some(&args))?;
        Ok(())
    }

    /// Perform the first action of the first object named `name` that has
    /// one, in any window of the app: a dialog's button, a toolbar item, a
    /// radio button.
    pub(crate) fn press_named(name: &str) -> Result<(), String> {
        const ACTION: &str = "org.a11y.atspi.Action";
        fn search(bus: &Bus, node: &Node, name: &str) -> Option<Node> {
            let actions = || {
                let count = bus.property(node, ACTION, "NActions");
                count.and_then(|v| v.get::<i32>()).unwrap_or(0)
            };
            if bus.string_property(node, "Name") == name && actions() > 0 {
                return Some(node.clone());
            }
            let children = bus.children(node).unwrap_or_default();
            children.iter().find_map(|child| search(bus, child, name))
        }
        let bus = Bus::connect()?;
        let app = find_application(&bus)?;
        let node = search(&bus, &app, name).ok_or_else(|| format!("no {name:?} with an action"))?;
        bus.call(&node, ACTION, "DoAction", Some(&(0i32,).to_variant()))?;
        Ok(())
    }

    /// Print `items`, pairing each with the AT-SPI child of `canvas_node` at
    /// the same position.
    fn walk(
        bus: &Bus,
        canvas_node: &Node,
        items: &[Item],
        depth: usize,
        out: &mut String,
    ) -> Result<(), String> {
        let nodes = bus.children(canvas_node)?;
        if nodes.len() != items.len() {
            let seen: Vec<String> = nodes
                .iter()
                .map(|n| format!("{} {:?}", bus.role_name(n), bus.string_property(n, "Name")))
                .collect();
            let presented: Vec<WidgetId> = items.iter().map(|item| item.id).collect();
            return Err(format!(
                "AT-SPI has {} children under {} ({seen:?}), but {} widgets are presented: \
                 {presented:?}",
                nodes.len(),
                canvas_node.path,
                items.len()
            ));
        }
        for (item, node) in items.iter().zip(nodes) {
            let id = item.id;
            // The node assistive technology sees as the control.
            let control = match item.control {
                Control::FirstChild => bus
                    .children(&node)?
                    .into_iter()
                    .next()
                    .ok_or_else(|| format!("{id}: wrapper without its control in AT-SPI"))?,
                Control::TextBox => bus
                    .find(&node, "text box")?
                    .ok_or_else(|| format!("{id}: text area without a text box in AT-SPI"))?,
                Control::Log => bus
                    .find(&node, "log")?
                    .ok_or_else(|| format!("{id}: log view without a log in AT-SPI"))?,
                Control::Own => node.clone(),
            };
            let states = bus.states(&control);
            let role_name = bus.role_name(&control);
            let role =
                role_for(item.kind, &role_name, bus.role(&control), states).ok_or_else(|| {
                    format!("{id} {:?}: unexpected AT-SPI role {role_name:?}", item.kind)
                })?;
            let _ = write!(out, "{}{role}", "  ".repeat(depth));
            let mut name = bus.string_property(&control, "Name");
            // Without an app-given label GTK names a drop-down after its
            // displayed item and a button-role surface after the text inside
            // it. The contract computes no such names (headless leaves them
            // unnamed), so they are not part of the comparison.
            // WebKit names a page's document after its title, which the
            // contract leaves to the page's own tree.
            if !item.has_label
                && matches!(
                    item.kind,
                    WidgetKind::Select
                        | WidgetKind::Surface
                        | WidgetKind::WebView
                        | WidgetKind::LogView
                )
            {
                name.clear();
            }
            if !name.is_empty() {
                let _ = write!(out, " {name:?}");
            }
            if let Some(identifier) = &item.identifier {
                let _ = write!(out, " id={identifier:?}");
            }
            let themed = item.kind == WidgetKind::Surface;
            match item.value_kind {
                WidgetKind::Select | WidgetKind::RadioGroup if themed => {
                    // The value text where GTK exports one, else the name
                    // the backend gives an unlabelled control.
                    let item = bus
                        .value_text(&control)
                        .filter(|t| !t.is_empty())
                        .or_else(|| {
                            (!item.has_label).then(|| bus.string_property(&control, "Name"))
                        })
                        .unwrap_or_default();
                    let _ = write!(out, " selected={item:?}");
                }
                WidgetKind::TextInput | WidgetKind::TextArea => {
                    let _ = write!(out, " value={:?}", bus.text(&control).unwrap_or_default());
                }
                WidgetKind::SecureInput => {
                    let shown = bus.text(&control).unwrap_or_default();
                    let _ = write!(out, " value=\"{}\"", "•".repeat(shown.chars().count()));
                }
                WidgetKind::Slider | WidgetKind::NumberInput => {
                    let _ = write!(out, " value={}", bus.value(&control).unwrap_or(f64::NAN));
                }
                WidgetKind::ProgressBar if has(states, BUSY) => {
                    let _ = write!(out, " value=indeterminate");
                }
                WidgetKind::ProgressBar => {
                    let _ = write!(out, " value={}", bus.value(&control).unwrap_or(f64::NAN));
                }
                WidgetKind::Checkbox | WidgetKind::Switch if has(states, CHECKED) => {
                    let _ = write!(out, " checked");
                }
                WidgetKind::Select => {
                    let item = bus
                        .find(&control, "label")?
                        .map(|label| bus.string_property(&label, "Name"))
                        .unwrap_or_default();
                    let _ = write!(out, " selected={item:?}");
                }
                WidgetKind::RadioGroup => {
                    let mut item = String::new();
                    for row in bus.children(&control)? {
                        if has(bus.states(&row), CHECKED) {
                            item = bus.string_property(&row, "Name");
                        }
                    }
                    let _ = write!(out, " selected={item:?}");
                }
                _ => {}
            }
            if matches!(item.kind, WidgetKind::TextInput | WidgetKind::SecureInput) {
                if let Some(placeholder) = bus.attribute(&control, "placeholder-text") {
                    if !placeholder.is_empty() {
                        let _ = write!(out, " placeholder={placeholder:?}");
                    }
                }
            }
            // GTK describes a widget by its tooltip when the app gives no
            // help; the contract's `help` is `AccessibilityHelp` only.
            let help = if item.has_help {
                bus.string_property(&control, "Description")
            } else {
                String::new()
            };
            if !help.is_empty() {
                let _ = write!(out, " help={help:?}");
            }
            if !has(states, SENSITIVE) {
                let _ = write!(out, " disabled");
            }
            if has(states, SELECTED) {
                let _ = write!(out, " selected");
            }
            if has(states, REQUIRED) {
                let _ = write!(out, " required");
            }
            if item.kind == WidgetKind::Surface && !item.control_role && has(states, FOCUSABLE) {
                let _ = write!(out, " focusable");
            }
            if has(states, FOCUSED) {
                let _ = write!(out, " focused");
            }
            out.push('\n');
            match (&item.content, item.kind) {
                (Some(content), WidgetKind::Scroll) => {
                    let content_node = bus
                        .find(&node, "group")?
                        .ok_or_else(|| format!("{id}: scroll content not in AT-SPI"))?;
                    walk(bus, &content_node, content, depth + 1, out)?;
                }
                (Some(content), _) => walk(bus, &node, content, depth + 1, out)?,
                (None, _) => {}
            }
        }
        Ok(())
    }

    /// The protocol role name for a GTK role, as AT-SPI reports it. GTK's
    /// text box covers three protocol roles; the AT-SPI role (password
    /// text) and the multi-line state tell them apart.
    fn role_for(kind: WidgetKind, gtk: &str, atspi_role: u32, states: u64) -> Option<&'static str> {
        Some(match gtk {
            "label" => "text",
            "heading" => "heading",
            "button" | "toggle button" => "button",
            "link" => "link",
            "checkbox" => "checkbox",
            "switch" => "switch",
            "radio group" => "radio-group",
            "radio" | "radio button" => "radio-button",
            "slider" => "slider",
            "progress bar" => "progress",
            "combo box" => "pop-up-button",
            "text box" if atspi_role == ROLE_PASSWORD_TEXT || kind == WidgetKind::SecureInput => {
                "secure-text-field"
            }
            "text box" if has(states, MULTI_LINE) => "text-area",
            "text box" => "text-field",
            "spin button" => "spin-button",
            "image" | "img" => "image",
            "separator" => "separator",
            "group" => "group",
            "generic" if kind == WidgetKind::Scroll => "scroll-area",
            "list" => "list",
            "list item" => "list-item",
            // WS-6E: a web view is built with the document role.
            "document frame" | "document web" if kind == WidgetKind::WebView => "web-area",
            "log" => "log",
            _ => return None,
        })
    }
}
