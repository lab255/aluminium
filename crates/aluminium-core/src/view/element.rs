//! The untyped element model the builders fill in and the runtime mounts.

use super::{FocusHandle, IntoReactive, Reactive, View};
use crate::protocol::{
    DateTime, Key, Modifiers, NavigationRequest, PointerEvent, Prop, Rgba, SplitChange,
};
use crate::style::Style;
use std::mem::{discriminant, Discriminant};
use std::rc::Rc;

/// Layout-only or native element kinds. `Column`, `Row`, and `Spacer` are
/// *virtual*: they participate in layout but create no native widget.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ElementKind {
    Column,
    Row,
    Spacer,
    Label,
    Button,
    TextInput,
    Checkbox,
    Slider,
    Scroll,
    TextArea,
    Image,
    ProgressBar,
    Select,
    Switch,
    RadioGroup,
    NumberInput,
    Divider,
    Surface,
    SecureInput,
    Shape,
    /// WS-1 Phase D: each child is a pane (see `NativeParent::SplitPane`).
    SplitView,
    WebView,
    LogView,
    /// W6-D: a terminal's cell grid (`WidgetKind::CellGrid`).
    CellGrid,
    /// W6-C: a list or table the rows core drives (`components::content::table`).
    Table,
    /// W6-K3: a native date picker (`controls::date`).
    DatePicker,
    /// W6-K3: a native colour well (`controls::color`).
    ColorWell,
}

// `Rc`, not `Box`: the runtime's reconciler clones each closure into its
// reactive effect while keeping the original, so a node whose prop shape
// turns out not to match can still be remounted from the same `Element`.
pub(crate) type PropFn = Rc<dyn Fn() -> Prop>;

/// A reactive prop: the runtime wraps `f` in an effect at mount. `kind` is
/// the prop it produces, recorded when the builder adds it, so a later
/// setter of the same prop can replace it without ever running it.
#[derive(Clone)]
pub(crate) struct DynProp {
    kind: Discriminant<Prop>,
    f: PropFn,
}

impl DynProp {
    /// The prop this closure was declared to produce.
    pub(crate) fn kind(&self) -> Discriminant<Prop> {
        self.kind
    }

    /// Compute the prop's current value (tracked by the calling effect).
    pub(crate) fn eval(&self) -> Prop {
        let prop = (self.f)();
        debug_assert!(
            discriminant(&prop) == self.kind,
            "a reactive prop must produce the prop it was declared with"
        );
        prop
    }
}

#[derive(Default)]
pub(crate) struct Handlers {
    pub on_click: Option<Rc<dyn Fn()>>,
    pub on_input: Option<Rc<dyn Fn(String)>>,
    pub on_submit: Option<Rc<dyn Fn()>>,
    pub on_toggle: Option<Rc<dyn Fn(bool)>>,
    pub on_change: Option<Rc<dyn Fn(f64)>>,
    pub on_select: Option<Rc<dyn Fn(usize)>>,
    pub on_hover: Option<Rc<dyn Fn(bool)>>,
    pub on_focus: Option<Rc<dyn Fn(bool)>>,
    /// Returns whether the key was consumed (see `UiCore::key_consumed`).
    pub on_key_down: Option<Rc<dyn Fn(Key, Modifiers) -> bool>>,
    pub on_pointer: Option<Rc<dyn Fn(PointerEvent)>>,
    /// Builds the widget's context menu when the user asks for one.
    pub context_menu: Option<super::presentation::ContextMenuSource>,
    // Two-way `bind()` write-backs live in their own slots so that a user
    // handler installed in EITHER order relative to bind() never replaces
    // the binding. The runtime invokes the write-back first, then the user
    // handler.
    pub input_writeback: Option<Rc<dyn Fn(String)>>,
    pub toggle_writeback: Option<Rc<dyn Fn(bool)>>,
    pub change_writeback: Option<Rc<dyn Fn(f64)>>,
    pub select_writeback: Option<Rc<dyn Fn(usize)>>,
    /// A split view's divider moved or a pane collapsed (WS-1 Phase D):
    /// the split's own state is written back first, then the user handler.
    pub split_writeback: Option<Rc<dyn Fn(SplitChange)>>,
    pub on_split: Option<Rc<dyn Fn(SplitChange)>>,
    /// Web policies share one allocation, absent for other controls.
    pub web: Option<Rc<crate::runtime::downloads::Settings>>,
    pub on_load_failed: Option<Rc<dyn Fn(crate::protocol::WebViewFailure)>>,
    pub on_navigated: Option<Rc<dyn Fn(String)>>,
    pub on_title_changed: Option<Rc<dyn Fn(String)>>,
    /// What assistive technology asks of a surface
    /// ([`Handlers::hear_assistive`]).
    pub on_assistive: Option<Rc<dyn Fn(Assistive)>>,
    pub on_message: Option<Rc<dyn Fn(String)>>,
    /// What only a picker, a select, a part of a press area or a row's own
    /// text has.
    pub part: Option<Rc<PartHandlers>>,
    /// Core-only polish metadata (`.polish_tag`), kept with the handlers so
    /// it lives exactly as long as the widget. Never sent to a backend.
    pub polish_tag: Option<&'static str>,
}

/// What assistive technology asks of a surface that takes it.
#[derive(Clone, Copy)]
pub(crate) enum Assistive {
    /// Set the value of its `AccessibilityRange`.
    Adjust(f64),
    /// Do one of its `AccessibilityActions`. The surface itself, for a press
    /// that waits for the focus (`runtime::press_after_focus`).
    Act(
        crate::protocol::AccessibilityAction,
        crate::protocol::WidgetId,
    ),
    /// That press, now that the focus is there.
    Press,
}

impl Handlers {
    /// Have `f` hear what assistive technology asks for. What `f` leaves
    /// (`false`) goes to whoever heard it before.
    pub(crate) fn hear_assistive(&mut self, f: impl Fn(Assistive) -> bool + 'static) {
        let before = self.on_assistive.take();
        self.on_assistive = Some(Rc::new(move |asked| {
            if let (false, Some(before)) = (f(asked), &before) {
                before(asked);
            }
        }));
    }
}

/// What few elements have, behind the one pointer the others pay for it.
/// None is two of them.
pub(crate) enum PartHandlers {
    Picker(PickerHandlers),
    /// What a select was bound to.
    Chooses(crate::controls::Model),
    /// The menu a drawn select opens itself.
    Menu(super::presentation::ContextMenuSource),
    /// The press area this is the surface or a target of.
    Press(Rc<PressArea>),
    /// The label is drawn as one of its row's own texts
    /// ([`UiCore::row_text`](crate::UiCore::row_text)).
    RowText(crate::rows::RowText),
}

/// One press target made of a surface and what is drawn in it or before it
/// (`runtime/press.rs`). The surface and the targets hold the same one, and
/// the core gives a press on the surface to the target it is nearest to.
/// The surface reports presses and has no click of its own.
#[derive(Default)]
pub(crate) struct PressArea {
    pub surface: FocusHandle,
    targets: std::cell::RefCell<Vec<FocusHandle>>,
}

impl PressArea {
    pub fn new(surface: FocusHandle, targets: Vec<FocusHandle>) -> Rc<Self> {
        Rc::new(PressArea {
            surface,
            targets: std::cell::RefCell::new(targets),
        })
    }

    pub fn set_targets(&self, targets: Vec<FocusHandle>) {
        *self.targets.borrow_mut() = targets;
    }

    /// The targets that are mounted.
    pub fn targets(&self) -> Vec<crate::protocol::WidgetId> {
        let targets = self.targets.borrow();
        targets.iter().filter_map(FocusHandle::widget).collect()
    }
}

pub(crate) struct Element {
    pub kind: ElementKind,
    pub style: Style,
    /// Static props, applied at creation.
    pub props: Vec<Prop>,
    /// Reactive props: each closure is wrapped in an effect at mount. Add
    /// them through the `push_*` methods so the override rule holds.
    pub dyn_props: Vec<DynProp>,
    pub handlers: Handlers,
    pub children: Vec<View>,
    /// Measure with bold metrics even when the rendered weight is regular.
    pub reserve_bold: bool,
    /// Minimum number of text lines reserved by measurement.
    pub min_lines: usize,
    /// Visibility and focus behaviour the runtime manages itself rather
    /// than as plain props.
    pub interaction: Interaction,
    /// A virtual container that lays out as if absent while it has one
    /// child (`Tree::set_layout_transparent`): what a component keeps around
    /// its content for a part it may get later.
    pub transparent: bool,
    /// See [`View::stands_for`].
    pub inline: Option<crate::runtime::tree::NodeId>,
    /// See [`View::root_of`].
    pub roots: Roots,
}

/// The ops client's composites a view is the root of (see
/// [`View::root_of`]), innermost first. One word, empty for an app's own.
#[derive(Clone, Default)]
#[allow(clippy::box_collection)] // a `View` travels by value
pub(crate) struct Roots(Option<Box<Vec<crate::runtime::tree::NodeId>>>);

impl Roots {
    pub fn push(&mut self, id: crate::runtime::tree::NodeId) {
        self.0.get_or_insert_default().push(id);
    }

    pub fn ids(&self) -> &[crate::runtime::tree::NodeId] {
        self.0.as_ref().map_or(&[], |ids| ids.as_slice())
    }
}

/// Element state handled by the runtime rather than sent as props.
#[derive(Default)]
pub(crate) struct Interaction {
    /// `.hidden(..)`: the runtime removes the node from layout and emits
    /// `Prop::Hidden` for the native widgets it hides. Applies to virtual
    /// containers as well as native widgets.
    pub hidden: Option<Reactive<bool>>,
    /// `.autofocus()`: request focus once the widget is created.
    pub autofocus: bool,
    /// `.focus_handle(..)`: bound to the widget while it is mounted.
    pub focus_handle: Option<FocusHandle>,
    /// Adjust the node's layout style from signals: run in an effect after
    /// theme tokens are resolved, so the node moves (keeping its widgets)
    /// when what it reads changes. Used by `SafeArea` and split panes.
    pub restyle: Option<Restyle>,
    /// Set to the width layout gave the node, before the batch that
    /// changed it is sent (`UiCore::settle_widths`); 0 while it is hidden.
    /// Used by `NavigationSplit`'s panes.
    pub shown_width: Option<crate::reactive::Signal<f32>>,
    /// The ops client's composite whose control this is, `None` for an
    /// app's own. The widget props the client sets on the composite go to
    /// the widget mounted from this element, over the element's own
    /// (`Tree::set_client_props`), and a prop its kind can set goes back to
    /// its default when a build no longer sets it. Here because it goes
    /// where the control goes: a themed composition hands it to the part
    /// assistive technology reads as the control.
    pub client: Option<crate::runtime::tree::NodeId>,
}

/// What a native picker edits, and what hears of the user's changes.
pub(crate) struct PickerHandlers {
    /// Its calendar or panel can be open, and a drag going on in it, when a
    /// rebuild puts a picker of something else in its place: that one gets a
    /// widget of its own, and what the user goes on with in the old one's
    /// panel is not written to it.
    pub model: crate::controls::Model,
    pub changed: PickerChanged,
}

pub(crate) enum PickerChanged {
    /// The user changed a date picker's value.
    Date(Rc<dyn Fn(DateTime)>),
    /// The user chose a colour in a well's panel; `true` once it is final.
    Color(Rc<dyn Fn(Rgba, bool)>),
}

impl Handlers {
    /// What the native picker with these handlers edits.
    pub(crate) fn picker_model(&self) -> Option<crate::controls::Model> {
        self.picker().map(|picker| picker.model)
    }

    pub(crate) fn picker(&self) -> Option<&PickerHandlers> {
        match self.part.as_deref()? {
            PartHandlers::Picker(picker) => Some(picker),
            _ => None,
        }
    }

    pub(crate) fn press_area(&self) -> Option<&Rc<PressArea>> {
        match self.part.as_deref()? {
            PartHandlers::Press(area) => Some(area),
            _ => None,
        }
    }

    /// What the select with these handlers edits, where that is known.
    pub(crate) fn chooses(&self) -> Option<crate::controls::Model> {
        match self.part.as_deref()? {
            PartHandlers::Chooses(model) => Some(*model),
            _ => None,
        }
    }

    pub(crate) fn own_menu(&self) -> Option<&super::presentation::ContextMenuSource> {
        match self.part.as_deref()? {
            PartHandlers::Menu(source) => Some(source),
            _ => None,
        }
    }

    pub fn row_text(&self) -> Option<crate::rows::RowText> {
        match self.part.as_deref()? {
            PartHandlers::RowText(text) => Some(*text),
            _ => None,
        }
    }

    /// The label is drawn as its row's `text`.
    pub fn set_row_text(&mut self, text: crate::rows::RowText) {
        self.part = Some(Rc::new(PartHandlers::RowText(text)));
    }

    pub(crate) fn set_press_area(&mut self, area: &Rc<PressArea>) {
        self.part = Some(Rc::new(PartHandlers::Press(area.clone())));
    }
}

pub(crate) type NavigationPolicy = Rc<dyn Fn(&NavigationRequest) -> crate::NavigationAnswer>;

/// See [`Interaction::restyle`].
pub(crate) type Restyle = Rc<dyn Fn(&mut Style)>;

impl Element {
    pub(crate) fn new(kind: ElementKind) -> Self {
        Self {
            kind,
            style: Style::default(),
            props: Vec::new(),
            dyn_props: Vec::new(),
            handlers: Handlers::default(),
            children: Vec::new(),
            reserve_bold: false,
            min_lines: 0,
            interaction: Interaction::default(),
            inline: None,
            transparent: false,
            roots: Roots::default(),
        }
    }

    // ---- the builder override rule ----------------------------------------
    //
    // Every builder setter that sets a prop goes through these methods, so
    // one rule holds for all of them: **the last call wins**, whether each
    // call is static or reactive. `.enabled(signal).enabled(false)` is
    // disabled; `.enabled(false).enabled(signal)` follows the signal.
    //
    // Any setter replaces every earlier setter of the same prop, static or
    // reactive, so the element holds at most one source per prop: a `Create`
    // carries one value, an unchanged rebuild patches nothing, and replaced
    // reactive props are dropped before mount and never run.
    //
    // One exception: static `FontFamily` values form a fallback list. They
    // stay in call order and the backend shows the last family it supports
    // (measurement matches; see `mount_element`).

    /// Set a static prop, overriding earlier setters of the same prop.
    pub(crate) fn push_static_prop(&mut self, prop: Prop) {
        let kind = discriminant(&prop);
        if !matches!(prop, Prop::FontFamily(_)) {
            self.props.retain(|p| discriminant(p) != kind);
        }
        self.dyn_props.retain(|d| d.kind != kind);
        self.props.push(prop);
    }

    /// Drop every setter of the prop `kind` (only its variant is used), for
    /// setters that override a related prop (`weight` and `bold`).
    pub(crate) fn clear_prop(&mut self, kind: Prop) {
        let kind = discriminant(&kind);
        self.props.retain(|p| discriminant(p) != kind);
        self.dyn_props.retain(|d| d.kind != kind);
    }

    /// Set a reactive prop, overriding earlier setters of the same prop.
    /// `kind` is any value of the prop `f` produces (only its variant is
    /// used); `f` must always produce that variant.
    pub(crate) fn push_dyn_prop(&mut self, kind: Prop, f: PropFn) {
        let kind = discriminant(&kind);
        self.props.retain(|p| discriminant(p) != kind);
        self.dyn_props.retain(|d| d.kind != kind);
        self.dyn_props.push(DynProp { kind, f });
    }

    /// Set a reactive prop from a closure, `make` naming the prop:
    /// `el.push_dynamic(Prop::Value, move || level.get())`.
    pub(crate) fn push_dynamic<T: Default + 'static>(
        &mut self,
        make: fn(T) -> Prop,
        f: impl Fn() -> T + 'static,
    ) {
        self.push_dyn_prop(make(T::default()), Rc::new(move || make(f())));
    }

    /// Set a prop from a static-or-reactive argument (see [`IntoReactive`]):
    /// `el.push_reactive(enabled, Prop::Enabled)`.
    pub(crate) fn push_reactive<T: Default + 'static>(
        &mut self,
        value: impl IntoReactive<T>,
        make: fn(T) -> Prop,
    ) {
        match value.into_reactive() {
            Reactive::Static(value) => self.push_static_prop(make(value)),
            Reactive::Dynamic(f) => self.push_dynamic(make, move || f()),
        }
    }
}

pub(crate) struct DynView {
    pub builder: Rc<dyn Fn() -> View>,
    /// Style of the virtual container that hosts the rebuilt subtree.
    /// Boxed, as an [`Element`] is: a [`View`] travels by value.
    pub style: Box<Style>,
    /// The host lays out as if absent (`Tree::set_layout_transparent`): it
    /// takes its one child's outer layout, and `style` is unused. For a
    /// rebuild boundary around one view, such as a control that swaps its
    /// tier on a theme change (`controls::dispatch`).
    pub transparent: bool,
    /// See [`View::stands_for`].
    pub inline: Option<crate::runtime::tree::NodeId>,
    /// See [`View::root_of`].
    pub roots: Roots,
}

/// A view built at mount inside a reactive scope of its own: `build` runs
/// with that scope current (so it can provide context) and returns the
/// child, which is mounted inside it too. The scope is a child of the scope
/// doing the mounting, so it is disposed with that part of the tree.
///
/// It is not a node: no logical node, taffy node or widget. The child takes
/// its place in its parent, so layout is as if the scope were not there.
pub(crate) struct ScopedView {
    pub build: Box<dyn FnOnce() -> View>,
    /// The scope an earlier mount attempt already built `build` in (the
    /// reconciler hands the child back for a fresh mount when it cannot
    /// reuse a node); `None` creates one.
    pub scope: Option<crate::reactive::Scope>,
    /// The control this view builds, when it is a control resolved at
    /// mount (a themed or native control: `controls::dispatch`): what it is
    /// and the width the app gave it, so a container can lay it out by kind
    /// before it is built (a stacked form stretches a text entry).
    pub control: Option<(ScopedControl, GivenWidth)>,
    /// The client's node this view stands for, as far as it is known before
    /// `build` runs.
    pub inline: Option<StandsFor>,
    /// What it builds, as far as that is known before `build` runs.
    pub shape: super::ViewShape,
    /// A list, a table or a sidebar with a row menu, which goes by the key
    /// the app gives it: told as it is mounted.
    pub told: Option<super::presentation::Collection>,
}

/// The ops client's node a view stands for (see [`View::stands_for`]).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum StandsFor {
    /// The node itself, adopted in its place.
    Adopted(crate::runtime::tree::NodeId),
    /// A composite rendered as part of the one whose slot holds it.
    Inline(crate::runtime::tree::NodeId),
}

impl StandsFor {
    pub fn id(self) -> crate::runtime::tree::NodeId {
        match self {
            StandsFor::Adopted(id) | StandsFor::Inline(id) => id,
        }
    }
}

/// The width a control was given, for the container that lays it out.
#[derive(Clone, Copy)]
pub(crate) enum GivenWidth {
    /// By the app, when it built the control.
    App(crate::style::Dim),
    /// By an ops client, in the style it gives the control: it can change
    /// while the control is mounted, and the container follows it.
    Client(crate::reactive::Signal<Style>),
}

impl GivenWidth {
    /// Whether there is one now. Tracked, for a client's.
    pub fn is_set(self) -> bool {
        use crate::style::Dim;
        match self {
            GivenWidth::App(width) => width != Dim::Auto,
            GivenWidth::Client(style) => style.try_with(|s| s.width != Dim::Auto).unwrap_or(false),
        }
    }
}

/// What a [`ScopedView`] says it builds.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum ScopedControl {
    /// A control of this kind.
    Kind(ElementKind),
    /// A date or time picker's field: a text entry to a form, whose parts
    /// keep their width.
    DateField,
}

pub(crate) struct KeyedView {
    pub driver: Rc<std::cell::RefCell<dyn KeyedDriver>>,
}

/// Runtime-facing face of a keyed list ([`list_keyed`]). Each call re-reads
/// the item source (tracking it for the hosting effect) and returns the
/// rows, freshly rendered. Each is at the place its key gives it, so they are
/// matched and mounted as any siblings are, by the path that begins with the
/// row's key. The app's own keys the runtime sees only as what one driver of
/// a host hands on to the next.
pub(crate) trait KeyedDriver {
    fn plan(&mut self) -> Vec<View>;

    /// The keys of the last plan, for the driver that takes this one's place
    /// when what the list is in is built again.
    fn keys(&self) -> Rc<dyn std::any::Any>;

    /// Go on from the keys of the driver before. Those of another type are
    /// another list's: none of its rows is one of these.
    fn go_on_from(&mut self, keys: Rc<dyn std::any::Any>);

    /// Each planned row is a rebuild boundary only, to be laid out as if
    /// absent (`list_keyed_with`).
    fn rows_are_boundaries(&self) -> bool {
        false
    }
}

/// Access to the [`Element`] behind a builder. Every element-backed builder
/// implements it (through the `element_builder!` macro), so core modules
/// outside `view` can add builder methods without reaching into private
/// fields: `impl Button { pub fn x(mut self) -> Self { self.el_mut()...; self } }`
/// with this trait in scope.
pub(crate) trait ElementBuilder {
    fn el_mut(&mut self) -> &mut Element;
}

#[cfg(test)]
mod tests {
    /// Each element pays for these, so a control few apps have keeps what it
    /// needs behind one pointer ([`super::PickerHandlers`]).
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_picker_costs_the_other_elements_one_pointer() {
        assert!(std::mem::size_of::<super::Handlers>() <= 408);
        assert!(std::mem::size_of::<super::Interaction>() <= 80);
    }
}
