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
use aluminium_core::protocol::{AccessibilityRole, Event, Prop, WidgetId, WidgetKind};
use gtk4::prelude::*;

/// The GTK role closest to a protocol role.
pub(crate) fn gtk_role(role: AccessibilityRole) -> gtk4::AccessibleRole {
    use gtk4::AccessibleRole as G;
    match role {
        AccessibilityRole::Group => G::Group,
        AccessibilityRole::Text => G::Label,
        AccessibilityRole::Heading => G::Heading,
        // A drawn calendar and its days: GTK's grid cells need rows around
        // them, and a day is pressed as a button is.
        AccessibilityRole::Calendar => G::Group,
        // GTK has no role for a colour well: its own is a button too, with
        // the colour as its value.
        AccessibilityRole::Button | AccessibilityRole::Cell | AccessibilityRole::ColorWell => {
            G::Button
        }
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
        Native::CellGrid(grid) => grid.view.clone().upcast(),
        Native::Table(table) => super::table::view_widget(table),
        other => other.root(),
    }
}

fn is_picker(kind: WidgetKind) -> bool {
    matches!(kind, WidgetKind::DatePicker | WidgetKind::ColorWell)
}

/// Label a drop-down by its displayed item, as GTK's own template does
/// (`labelled-by`, to the item shown in its button).
fn label_by_item(drop_down: &gtk4::DropDown) {
    fn find(widget: &gtk4::Widget) -> Option<gtk4::Widget> {
        if widget.type_().name() == "GtkListItemWidget" {
            return Some(widget.clone());
        }
        let mut children = std::iter::successors(widget.first_child(), gtk4::Widget::next_sibling);
        children.find_map(|child| find(&child))
    }
    // The first child is the button; the popup has items of its own.
    let item = drop_down.first_child().and_then(|button| find(&button));
    if let Some(item) = item {
        let by = gtk4::accessible::Relation::LabelledBy(&[item.upcast_ref()]);
        drop_down.update_relation(&[by]);
    }
}

/// Apply the accessibility props. Returns `false` for any other prop.
pub(super) fn apply(entry: &mut WidgetEntry, prop: &Prop) -> bool {
    let node = node(&entry.native);
    match prop {
        Prop::AccessibilityLabel(label) => {
            if label.is_empty() {
                match &entry.native {
                    // A label keeps its text in the same property.
                    Native::Label(text) => {
                        let text = text.text();
                        node.update_property(&[gtk4::accessible::Property::Label(&text)]);
                    }
                    _ => node.reset_property(gtk4::AccessibleProperty::Label),
                }
                if let Native::Select { drop_down, .. } = &entry.native {
                    label_by_item(drop_down);
                }
                entry.state.a11y_label = None;
            } else {
                node.update_property(&[gtk4::accessible::Property::Label(label)]);
                if matches!(entry.native, Native::Select { .. }) {
                    // A drop-down is labelled by its displayed item, and
                    // the relation outranks the label property.
                    node.reset_relation(gtk4::AccessibleRelation::LabelledBy);
                }
                entry.state.a11y_label = Some(label.clone());
            }
            resync_selected(entry);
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
            resync_selected(entry);
        }
        Prop::AccessibilityHidden(hidden) => {
            entry.state.a11y_hidden = *hidden;
            sync_hidden(entry);
        }
        Prop::AccessibilityIdentifier(identifier) => {
            match identifier.is_empty() {
                // No name, as on a new widget: its type's name given to it
                // would be a CSS id.
                true => node.set_property("name", None::<&str>),
                false => node.set_widget_name(identifier),
            }
            entry.state.a11y_identifier = (!identifier.is_empty()).then(|| identifier.clone());
        }
        Prop::AccessibilityRole(role) => {
            if matches!(entry.kind, WidgetKind::Surface | WidgetKind::Image) {
                if node.accessible_role() != gtk_role(*role) {
                    // Fixed at construction; see the module docs.
                    aluminium_core::unhandled!("gtk", "AccessibilityRole change", role);
                }
                entry.state.a11y_role = Some(*role);
                super::props::resync_surface_enabled(entry);
            }
        }
        Prop::AccessibilitySelected(selected) => {
            entry.state.a11y_selected = *selected;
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
        // The value in words of a native picker, as of a drawn one.
        Prop::Text(text) if is_picker(entry.kind) => {
            entry.state.control.text.clone_from(text);
            sync_selected(entry);
        }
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
            control.value = *value;
            sync_range(&node, control);
        }
        Prop::Range { min, max } => {
            control.range = Some((*min, *max));
            sync_range(&node, control);
        }
        Prop::AccessibilityRange(range) => {
            control.adjustable.clone_from(range);
            sync_range(&node, control);
        }
        Prop::Items(items) => {
            control.items = items.clone();
            sync_selected(entry);
        }
        Prop::Selected(selected) => {
            control.selected = *selected;
            sync_selected(entry);
        }
        Prop::Text(text) => {
            control.text.clone_from(text);
            sync_selected(entry);
        }
        _ => return false,
    }
    true
}

/// The accessible disabled state of `widget` and of every control inside
/// it. GTK updates that state only on the widget `set_sensitive` is called
/// on, so a switch in its centring wrapper, a radio group's rows or a
/// control in a disabled surface would read as enabled though they take no
/// input.
pub(super) fn sync_disabled(widget: &gtk4::Widget) {
    use gtk4::AccessibleRole as R;
    if matches!(
        widget.accessible_role(),
        R::Button
            | R::ToggleButton
            | R::Link
            | R::Checkbox
            | R::Switch
            | R::Radio
            | R::RadioGroup
            | R::Slider
            | R::ComboBox
            | R::TextBox
            | R::SearchBox
            | R::SpinButton
    ) {
        // A disabled text area stays sensitive, to scroll (see
        // `props::apply_enabled`), but takes no focus.
        let read_only = widget.is::<gtk4::TextView>() && !widget.can_focus();
        let marked = widget
            .downcast_ref::<super::canvas::Canvas>()
            .is_some_and(super::canvas::Canvas::is_disabled);
        let disabled = read_only || marked || !widget.is_sensitive();
        widget.update_state(&[gtk4::accessible::State::Disabled(disabled)]);
    }
    // Only containers hold other controls; a native control's own parts are
    // not elements.
    if widget.is::<super::canvas::Canvas>()
        || widget.is::<gtk4::ScrolledWindow>()
        || widget.is::<gtk4::Viewport>()
    {
        let mut child = widget.first_child();
        while let Some(widget) = child {
            sync_disabled(&widget);
            child = widget.next_sibling();
        }
    }
}

/// The value and its limits, and its words: an `AccessibilityRange`'s, or
/// those `Value` and `Range` gave.
fn sync_range(node: &gtk4::Widget, control: &super::ControlState) {
    use gtk4::accessible::Property as P;
    let (value, limits, words) = match &control.adjustable {
        Some(range) => (range.value, Some((range.min, range.max)), range.words()),
        None => (control.value, control.range, None),
    };
    node.update_property(&[P::ValueNow(value)]);
    if let Some((min, max)) = limits {
        node.update_property(&[P::ValueMin(min), P::ValueMax(max)]);
    }
    match words {
        Some(words) => node.update_property(&[P::ValueText(words)]),
        None => node.reset_property(gtk4::AccessibleProperty::ValueText),
    }
}

/// Assistive technology asks for `value` on surface `id`: the core hears of
/// it, unless the surface has no `AccessibilityRange`, is disabled, or is
/// under an alert (`refuse`).
pub(super) fn adjust(shared: &std::rc::Rc<super::Shared>, id: WidgetId, value: f64) {
    let adjustable = {
        let state = shared.state.borrow();
        let entry = state.widgets.get(&id);
        entry.is_some_and(|entry| entry.state.control.adjustable.is_some())
    };
    if adjustable {
        super::dispatch(shared, Event::AccessibilityAdjusted { id, value });
    }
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

/// [`sync_selected`] for a themed control with items, after its label or
/// help changed.
fn resync_selected(entry: &mut WidgetEntry) {
    let control = &entry.state.control;
    let of_kind = entry.kind == WidgetKind::Surface || is_picker(entry.kind);
    if of_kind && !(control.items.is_empty() && control.text.is_empty()) {
        sync_selected(entry);
    }
}

/// The selected item's title as the value text (a themed select or radio
/// group is one element whose value is its choice), or the text of a
/// group (a date picker's date) or a colour well (its colour in words).
///
/// GTK (4.22) exports no value for these roles, so the choice is also said
/// with what it does export: the accessible name while the app gives the
/// control no label (as GTK names its own drop-down after the displayed
/// item), else the description, before the app's help ([`described`]).
fn sync_selected(entry: &mut WidgetEntry) {
    use gtk4::accessible::Property;
    use gtk4::AccessibleProperty as P;
    let node = node(&entry.native);
    let control = &entry.state.control;
    let text = Some(&control.text).filter(|t| !t.is_empty());
    let item = control.items.get(control.selected).or(text);
    match item {
        Some(item) => node.update_property(&[Property::ValueText(item)]),
        None => node.reset_property(P::ValueText),
    }
    let labelled = entry.state.a11y_label.is_some();
    if !labelled {
        match item {
            Some(item) => node.update_property(&[Property::Label(item)]),
            None => node.reset_property(P::Label),
        }
    }
    let choice = item.filter(|_| labelled);
    let help = entry.state.a11y_help.as_deref();
    match (choice, help) {
        (Some(item), help) => {
            node.update_property(&[Property::Description(&described(item, help))]);
        }
        (None, Some(help)) => node.update_property(&[Property::Description(help)]),
        // Only what was set here: GTK's own (a tooltip) stays.
        (None, None) if entry.state.control.described => node.reset_property(P::Description),
        (None, None) => {}
    }
    entry.state.control.described = choice.is_some();
}

/// The description of a labelled themed control whose choice is `item`:
/// the choice, then the app's help.
fn described(item: &str, help: Option<&str>) -> String {
    match help {
        Some(help) => format!("{item}, {help}"),
        None => item.to_string(),
    }
}

/// Whether assistive technology must not see the widget: the app hid it,
/// or it is a shape without a label (decoration, per contract).
pub(crate) fn effectively_hidden(entry: &WidgetEntry) -> bool {
    entry.state.a11y_hidden || (entry.kind == WidgetKind::Shape && entry.state.a11y_label.is_none())
}

/// Whether the widget is a presentational surface: an explicit `Group` role,
/// no name, help or test identifier, and nothing the user can do with it
/// (themed chrome around a native editor). The rule is the headless
/// reference's `FakeWidget::is_presentational`, which reads its own widgets;
/// `tests/native/themed_d.rs` checks that the two agree.
fn is_presentational(entry: &WidgetEntry) -> bool {
    let state = &entry.state;
    let offers = matches!(&entry.native, Native::Surface { canvas, .. } if canvas.offers_actions());
    entry.kind == WidgetKind::Surface
        && state.a11y_role == Some(AccessibilityRole::Group)
        && state.a11y_label.is_none()
        && state.a11y_help.is_none()
        && state.a11y_identifier.is_none()
        && !state.clickable
        && !state.focusable
        && state.pointer_mask.is_empty()
        && !offers
        && state.control.text.is_empty()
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
        /// W6-H: the terminal inside (a cell grid's view in its overlay).
        Terminal,
    }

    /// One presented widget, copied out of the backend's state.
    struct Item {
        id: WidgetId,
        kind: WidgetKind,
        control: Control,
        has_label: bool,
        /// The app's accessibility help.
        help: Option<String>,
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
        /// See [`super::is_presentational`].
        presentational: bool,
        /// A surface with a value in words (`Prop::Text`).
        group_value: bool,
        content: Content,
    }

    /// What a widget holds.
    enum Content {
        None,
        /// A scroll's or surface's widgets.
        Canvas(Vec<Item>),
        /// A split view's widgets, by shown pane, and how many dividers
        /// are shown. GTK lists the panes, then the dividers.
        Split {
            panes: Vec<Vec<Item>>,
            dividers: usize,
        },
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
                    Native::Switch { .. } | Native::Scale { .. } | Native::ColorWell(_) => {
                        Control::FirstChild
                    }
                    Native::TextArea { .. } => Control::TextBox,
                    Native::Log(_) => Control::Log,
                    Native::CellGrid(_) => Control::Terminal,
                    _ => Control::Own,
                };
                let widget_name = super::node(&entry.native).widget_name().to_string();
                let identifier = (entry.state.a11y_identifier.as_deref()
                    == Some(widget_name.as_str()))
                .then_some(widget_name);
                let content = match &entry.native {
                    Native::Scroll { content, .. } => Content::Canvas(items(state, content)),
                    Native::Surface { canvas, .. } => Content::Canvas(items(state, canvas)),
                    Native::Split(split) => {
                        let (panes, dividers) = split.shown();
                        Content::Split {
                            panes: panes.iter().map(|pane| items(state, pane)).collect(),
                            dividers,
                        }
                    }
                    _ => Content::None,
                };
                Some(Item {
                    id,
                    kind: entry.kind,
                    control,
                    has_label: entry.state.a11y_label.is_some(),
                    help: entry.state.a11y_help.clone(),
                    control_role: entry.state.a11y_role.is_some_and(|r| r.is_interactive()),
                    value_kind: value_kind(entry.kind, entry.state.a11y_role),
                    identifier,
                    presentational: super::is_presentational(entry),
                    group_value: (entry.kind == WidgetKind::Surface
                        || super::is_picker(entry.kind))
                        && !entry.state.control.text.is_empty(),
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
        locate_node(bus, shared, id, false)
    }

    /// [`locate`], or with `raw` the node of the widget's root (a wrapper
    /// around its control, where it has one that the walk looks into).
    fn locate_node(bus: &Bus, shared: &Shared, id: WidgetId, raw: bool) -> Result<Node, String> {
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
            raw: bool,
        ) -> Result<Option<Node>, String> {
            let nodes = bus.children(canvas_node)?;
            for (item, node) in items.iter().zip(nodes) {
                if item.id == id {
                    return Ok(Some(
                        match item.control {
                            Control::FirstChild => bus.children(&node)?.into_iter().next(),
                            Control::TextBox => bus.find(&node, "text box")?,
                            Control::Log => bus.find(&node, "log")?,
                            Control::Terminal if raw => Some(node),
                            Control::Terminal => bus.find(&node, "terminal")?,
                            Control::Own => Some(node),
                        }
                        .ok_or_else(|| format!("{id}: control not in AT-SPI"))?,
                    ));
                }
                for (parent, content) in contents(bus, &node, item)? {
                    if let Some(found) = search(bus, &parent, content, id, raw)? {
                        return Ok(Some(found));
                    }
                }
            }
            Ok(None)
        }
        for ((_, items), node) in windows.into_iter().zip(nodes) {
            let Some((_, canvas_node)) = node else {
                continue;
            };
            if let Some(node) = search(bus, &canvas_node, &items, id, raw)? {
                return Ok(node);
            }
        }
        Err(format!("{id} is not in the AT-SPI tree"))
    }

    /// W6-H: call `method` of AT-SPI interface `iface` on widget `id`'s
    /// control, as assistive technology does; the reply's arguments.
    pub(crate) fn call(
        shared: &Shared,
        id: WidgetId,
        iface: &str,
        method: &str,
        args: Option<&glib::Variant>,
    ) -> Result<glib::Variant, String> {
        client(shared, id)?.call(iface, method, args)
    }

    /// W6-H: an assistive client of widget `id`'s control, as a screen
    /// reader holds one: its own connection to the accessibility bus and
    /// the control's object, found once. Its queries are one round trip.
    pub(crate) struct Client {
        bus: Bus,
        node: Node,
    }

    /// W6-H: connect a [`Client`] to widget `id`'s control.
    pub(crate) fn client(shared: &Shared, id: WidgetId) -> Result<Client, String> {
        let bus = Bus::connect()?;
        let node = locate(&bus, shared, id)?;
        Ok(Client { bus, node })
    }

    impl Client {
        /// Method `method` of interface `iface`.
        pub(crate) fn call(
            &self,
            iface: &str,
            method: &str,
            args: Option<&glib::Variant>,
        ) -> Result<glib::Variant, String> {
            self.bus.call(&self.node, iface, method, args)
        }

        /// Property `name` of interface `iface`.
        pub(crate) fn property(&self, iface: &str, name: &str) -> Result<glib::Variant, String> {
            self.bus
                .property(&self.node, iface, name)
                .ok_or_else(|| format!("no {iface}.{name} on {}", self.node.path))
        }
    }

    /// W6-H: property `name` of AT-SPI interface `iface` on widget `id`'s
    /// control.
    pub(crate) fn property(
        shared: &Shared,
        id: WidgetId,
        iface: &str,
        name: &str,
    ) -> Result<glib::Variant, String> {
        client(shared, id)?.property(iface, name)
    }

    /// W6-H: set the value of the scroll bar inside widget `id` (a cell
    /// grid's overlay bar), as assistive technology does.
    pub(crate) fn set_scroll_bar_value(
        shared: &Shared,
        id: WidgetId,
        value: f64,
    ) -> Result<(), String> {
        let bus = Bus::connect()?;
        let root = locate_node(&bus, shared, id, true)?;
        let bar = bus
            .find(&root, "scroll bar")?
            .ok_or_else(|| format!("{id}: no scroll bar in AT-SPI"))?;
        let args = ("org.a11y.atspi.Value", "CurrentValue", value.to_variant()).to_variant();
        bus.call(&bar, "org.freedesktop.DBus.Properties", "Set", Some(&args))?;
        Ok(())
    }

    /// W6-I: one object below a widget's control on the accessibility bus,
    /// as a screen reader reads it.
    #[derive(Clone, Debug, Default)]
    pub struct NodeInfo {
        /// How deep below the control (the control is 0).
        pub depth: usize,
        pub role: String,
        pub name: String,
        pub description: String,
        /// `AtspiStateType` bits.
        pub states: u64,
        pub attributes: Vec<(String, String)>,
        pub interfaces: Vec<String>,
        /// The index in its parent (`GetIndexInParent`).
        pub index_in_parent: i32,
        /// The names of its actions, in order.
        pub actions: Vec<String>,
    }

    impl NodeInfo {
        /// Whether state bit `bit` (`AtspiStateType`) is set.
        pub fn has_state(&self, bit: u32) -> bool {
            has(self.states, bit)
        }

        /// Attribute `name`, if set.
        pub fn attribute(&self, name: &str) -> Option<&str> {
            self.attributes
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        }
    }

    /// W6-I: the objects below widget `id`'s control, depth first, to
    /// `depth` levels, that `keep` keeps (by role name); a branch `keep`
    /// drops is still walked. Read over a connection of its own, as a
    /// screen reader would.
    pub(crate) fn subtree(
        shared: &Shared,
        id: WidgetId,
        depth: usize,
        keep: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<NodeInfo>, String> {
        fn info(bus: &Bus, node: &Node, depth: usize) -> NodeInfo {
            let attributes = bus
                .call(node, ACCESSIBLE, "GetAttributes", None)
                .ok()
                .map(|reply| {
                    let map = reply.child_value(0);
                    (0..map.n_children())
                        .filter_map(|i| {
                            let entry = map.child_value(i);
                            Some((entry.child_value(0).get()?, entry.child_value(1).get()?))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let interfaces = bus
                .call(node, ACCESSIBLE, "GetInterfaces", None)
                .ok()
                .and_then(|v| v.child_value(0).get::<Vec<String>>())
                .unwrap_or_default();
            let index_in_parent = bus
                .call(node, ACCESSIBLE, "GetIndexInParent", None)
                .ok()
                .and_then(|v| v.child_value(0).get())
                .unwrap_or(-1);
            NodeInfo {
                depth,
                role: bus.role_name(node),
                name: bus.string_property(node, "Name"),
                description: bus.string_property(node, "Description"),
                states: bus.states(node),
                attributes,
                interfaces,
                index_in_parent,
                actions: action_names(bus, node).unwrap_or_default(),
            }
        }
        fn walk(
            bus: &Bus,
            node: &Node,
            depth: usize,
            max: usize,
            keep: &dyn Fn(&str) -> bool,
            out: &mut Vec<NodeInfo>,
        ) -> Result<(), String> {
            if depth > max {
                return Ok(());
            }
            let me = info(bus, node, depth);
            if keep(&me.role) {
                out.push(me);
            }
            for child in bus.children(node)? {
                walk(bus, &child, depth + 1, max, keep, out)?;
            }
            Ok(())
        }
        let bus = Bus::connect()?;
        let root = locate(&bus, shared, id)?;
        let mut out = Vec::new();
        walk(&bus, &root, 0, depth, keep, &mut out)?;
        Ok(out)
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
                        // recorded as `("announcement", message)`, or
                        // `"assertive announcement"` (`ATSPI_LIVE_ASSERTIVE`).
                        ("org.a11y.atspi.Event.Object", "Announcement")
                            if args.n_children() >= 4 =>
                        {
                            let message = args.child_value(3);
                            let message = message.as_variant().unwrap_or(message);
                            let what = match args.child_value(1).get::<i32>() {
                                Some(2) => "assertive announcement",
                                _ => "announcement",
                            };
                            message.str().map(|m| (what.to_owned(), m.to_owned()))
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
        let bus = Bus::connect()?;
        let node = locate(&bus, shared, id)?;
        action_names(&bus, &node)
    }

    fn action_names(bus: &Bus, node: &Node) -> Result<Vec<String>, String> {
        const ACTION: &str = "org.a11y.atspi.Action";
        let count = bus
            .property(node, ACTION, "NActions")
            .and_then(|v| v.get::<i32>())
            .unwrap_or(0);
        (0..count)
            .map(|i| {
                bus.call(node, ACTION, "GetName", Some(&(i,).to_variant()))
                    .map(|v| v.child_value(0).get::<String>().unwrap_or_default())
            })
            .collect()
    }

    /// Perform `action` on the node of role `role` named `name` below widget
    /// `id`'s control, at most `depth` levels down.
    pub(crate) fn perform_below(
        shared: &Shared,
        id: WidgetId,
        depth: usize,
        (role, name): (&str, &str),
        action: &str,
    ) -> Result<bool, String> {
        fn find(bus: &Bus, node: Node, depth: usize, is: &dyn Fn(&Node) -> bool) -> Option<Node> {
            if is(&node) {
                return Some(node);
            }
            let children = (depth > 0).then(|| bus.children(&node).ok()).flatten();
            let mut children = children.unwrap_or_default().into_iter();
            children.find_map(|child| find(bus, child, depth - 1, is))
        }
        let bus = Bus::connect()?;
        let top = locate(&bus, shared, id)?;
        let is =
            |node: &Node| bus.role_name(node) == role && bus.string_property(node, "Name") == name;
        let node = find(&bus, top, depth, &is).ok_or(format!("no {role} {name:?}"))?;
        let index = action_names(&bus, &node)?.iter().position(|a| a == action);
        let index = index.ok_or(format!("{role} {name:?} has no {action:?}"))? as i32;
        let args = (index,).to_variant();
        let reply = bus.call(&node, "org.a11y.atspi.Action", "DoAction", Some(&args))?;
        Ok(reply.child_value(0).get::<bool>().unwrap_or(false))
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

    /// Set the value of widget `id` to each of `values`, as assistive
    /// technology does: all are sent before the first is answered.
    pub(crate) fn set_values(shared: &Shared, id: WidgetId, values: &[f64]) -> Result<(), String> {
        const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
        let bus = Bus::connect()?;
        let node = locate(&bus, shared, id)?;
        let args =
            |value: f64| ("org.a11y.atspi.Value", "CurrentValue", value.to_variant()).to_variant();
        let Some((last, others)) = values.split_last() else {
            return Ok(());
        };
        for value in others {
            bus.conn.call(
                Some(&node.bus),
                &node.path,
                PROPERTIES,
                "Set",
                Some(&args(*value)),
                None,
                gio::DBusCallFlags::NONE,
                TIMEOUT_MS,
                gio::Cancellable::NONE,
                |_| {},
            );
        }
        bus.call(&node, PROPERTIES, "Set", Some(&args(*last)))?;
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

    /// The widgets `item` holds, with the AT-SPI node each list is under.
    /// A split view's panes are the backend's own containers: the contract
    /// lists their widgets under the split view itself.
    fn contents<'a>(
        bus: &Bus,
        node: &Node,
        item: &'a Item,
    ) -> Result<Vec<(Node, &'a [Item])>, String> {
        let id = item.id;
        Ok(match &item.content {
            Content::None => Vec::new(),
            Content::Canvas(content) if item.kind == WidgetKind::Scroll => {
                let inner = bus
                    .find(node, "group")?
                    .ok_or_else(|| format!("{id}: scroll content not in AT-SPI"))?;
                vec![(inner, content)]
            }
            Content::Canvas(content) => vec![(node.clone(), content)],
            Content::Split { panes, dividers } => {
                let nodes = bus.children(node)?;
                if nodes.len() != panes.len() + dividers {
                    return Err(format!(
                        "{id}: AT-SPI has {} children under the split view, which shows {} panes \
                         and {dividers} dividers",
                        nodes.len(),
                        panes.len()
                    ));
                }
                nodes
                    .into_iter()
                    .zip(panes.iter().map(Vec::as_slice))
                    .collect()
            }
        })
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
                Control::Terminal => bus
                    .find(&node, "terminal")?
                    .ok_or_else(|| format!("{id}: cell grid without a terminal in AT-SPI"))?,
                Control::Own => node.clone(),
            };
            let states = bus.states(&control);
            let role_name = bus.role_name(&control);
            // The contract does not count a presentational surface as an
            // element and lists its content in its place. GTK does list it,
            // as a group with nothing to say, and that changes nothing
            // here but how the tree is read. Probed on GTK 4.22.4: the
            // `none` and `presentation` roles drop the content with the
            // frame; `generic` keeps it, but GTK refuses to change a role
            // while the widget is in a window, so a surface the app names
            // later could only become a group by leaving the window, which
            // takes the focus and input method from the field inside.
            // Anything but that silent group prints as it is, and so does a
            // group the keyboard can reach: whatever the app asked for, a
            // focus stop is an element.
            if item.presentational
                && role_name == "group"
                && !has(states, FOCUSABLE)
                && !has(states, FOCUSED)
                && bus.string_property(&control, "Name").is_empty()
                && bus.string_property(&control, "Description").is_empty()
            {
                for (parent, content) in contents(bus, &node, item)? {
                    walk(bus, &parent, content, depth, out)?;
                }
                continue;
            }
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
            // GTK describes a widget by its tooltip when the app gives no
            // help; the contract's `help` is `AccessibilityHelp` only.
            let mut help = match &item.help {
                Some(_) => bus.string_property(&control, "Description"),
                None => String::new(),
            };
            // The value text where GTK exports one, else where
            // `sync_selected` says the choice: the name of an unlabelled
            // control, the description of a labelled one.
            let choice = |help: &mut String| -> String {
                match (bus.value_text(&control), item.has_label, &item.help) {
                    (Some(text), ..) if !text.is_empty() => text,
                    (_, false, _) => bus.string_property(&control, "Name"),
                    (_, true, None) => bus.string_property(&control, "Description"),
                    // Before the app's own help text. Without a choice
                    // there, none is read.
                    (_, true, Some(app_help)) => {
                        let choice = help
                            .strip_suffix(app_help.as_str())
                            .and_then(|rest| rest.strip_suffix(", "))
                            .map(str::to_string);
                        if choice.is_some() {
                            help.clone_from(app_help);
                        }
                        choice.unwrap_or_default()
                    }
                }
            };
            match item.value_kind {
                WidgetKind::Select | WidgetKind::RadioGroup if themed => {
                    let item = choice(&mut help);
                    let _ = write!(out, " selected={item:?}");
                }
                // The value in words of a date picker or a colour well.
                _ if item.group_value => {
                    let value = choice(&mut help);
                    if !value.is_empty() {
                        let _ = write!(out, " value={value:?}");
                    }
                }
                WidgetKind::TextInput | WidgetKind::TextArea => {
                    let _ = write!(out, " value={:?}", bus.text(&control).unwrap_or_default());
                }
                WidgetKind::SecureInput => {
                    let shown = bus.text(&control).unwrap_or_default();
                    let _ = write!(out, " value=\"{}\"", "•".repeat(shown.chars().count()));
                }
                WidgetKind::Slider | WidgetKind::NumberInput => {
                    let value = bus.value(&control).unwrap_or(f64::NAN).to_string();
                    let _ = write!(out, " value={value}");
                    let words = bus.value_text(&control).filter(|_| themed);
                    if let Some(words) = words.filter(|w| !w.is_empty() && *w != value) {
                        let _ = write!(out, " value-text={words:?}");
                    }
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
            for (parent, content) in contents(bus, &node, item)? {
                walk(bus, &parent, content, depth + 1, out)?;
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
            // GTK (4.22) has no split-pane role to give a split view, so
            // assistive technology hears a plain group. This names that
            // group as the contract does, for the comparison only; any
            // other role prints as it is.
            "group" if kind == WidgetKind::SplitView => "split-group",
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

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_a_group_reads_as_a_split_view() {
            let split = |gtk| role_for(WidgetKind::SplitView, gtk, 0, 0);
            assert_eq!(split("group"), Some("split-group"));
            assert_eq!(split("list"), Some("list"));
            assert_eq!(split("generic"), None);
            assert_eq!(split("region"), None);
            assert_eq!(role_for(WidgetKind::Surface, "group", 0, 0), Some("group"));
        }
    }
}
