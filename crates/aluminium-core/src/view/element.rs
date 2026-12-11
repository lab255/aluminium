//! The untyped element model the builders fill in and the runtime mounts.

use super::{FocusHandle, Reactive, View};
use crate::protocol::{Key, Modifiers, Prop};
use crate::style::Style;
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
}

// `Rc`, not `Box`: the runtime's reconciler clones each closure into its
// reactive effect while keeping the original, so a node whose prop shape
// turns out not to match can still be remounted from the same `Element`.
type PropFn = Rc<dyn Fn() -> Prop>;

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
    pub on_key_down: Option<Rc<dyn Fn(Key, Modifiers)>>,
    // Two-way `bind()` write-backs live in their own slots so that a user
    // handler installed in EITHER order relative to bind() never replaces
    // the binding. The runtime invokes the write-back first, then the user
    // handler.
    pub input_writeback: Option<Rc<dyn Fn(String)>>,
    pub toggle_writeback: Option<Rc<dyn Fn(bool)>>,
    pub change_writeback: Option<Rc<dyn Fn(f64)>>,
    pub select_writeback: Option<Rc<dyn Fn(usize)>>,
}

pub(crate) struct Element {
    pub kind: ElementKind,
    pub style: Style,
    /// Static props, applied at creation.
    pub props: Vec<Prop>,
    /// Reactive props: each closure is wrapped in an effect at mount.
    pub dyn_props: Vec<PropFn>,
    pub handlers: Handlers,
    pub children: Vec<View>,
    /// Measure with bold metrics even when the rendered weight is regular.
    pub reserve_bold: bool,
    /// Minimum number of text lines reserved by measurement.
    pub min_lines: usize,
    /// Visibility and focus behaviour the runtime manages itself rather
    /// than as plain props.
    pub interaction: Interaction,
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
}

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
        }
    }
}

pub(crate) struct DynView {
    pub builder: Rc<dyn Fn() -> View>,
    /// Style of the virtual container that hosts the rebuilt subtree.
    pub style: Style,
}

pub(crate) struct KeyedView {
    pub driver: Rc<std::cell::RefCell<dyn KeyedDriver>>,
}

/// Runtime-facing face of a keyed list ([`list_keyed`]). Each call re-reads
/// the item source (tracking it for the hosting effect) and returns, per new
/// slot, the previous run's child index that carried the same key (if any)
/// alongside the freshly rendered view. The driver owns the key memory, so
/// key types never cross into the untyped runtime.
pub(crate) trait KeyedDriver {
    fn plan(&mut self) -> Vec<(Option<usize>, View)>;
}

/// Access to the [`Element`] behind a builder. Every element-backed builder
/// implements it (through the `element_builder!` macro), so core modules
/// outside `view` can add builder methods without reaching into private
/// fields: `impl Button { pub fn x(mut self) -> Self { self.el_mut()...; self } }`
/// with this trait in scope.
pub(crate) trait ElementBuilder {
    fn el_mut(&mut self) -> &mut Element;
}
