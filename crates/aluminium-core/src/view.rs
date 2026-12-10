//! The declarative view API: builders that produce a [`View`] tree.
//!
//! Views are cheap descriptions, not live widgets. The runtime instantiates
//! them into native widgets via the backend protocol. Dynamic content comes
//! in two flavors:
//!
//! * **Dynamic props** — closures like `Text::dynamic(move || …)` re-run
//!   reactively and patch the single native widget in place.
//! * **[`Dyn`] views** — a builder closure re-runs reactively and its whole
//!   subtree is torn down and rebuilt. Use for structural changes (lists,
//!   conditionals).

use crate::protocol::{FontFamily, ImageFit, Material, Prop, Rgba, TextAlign};
use crate::reactive::Signal;
use crate::style::{Align, Dim, Edges, Justify, Style};
use std::rc::Rc;

/// A description of a piece of UI. Obtained from builders like [`Column`],
/// [`Text`], [`Button`] via `.into()` (or implicitly by `child(...)`).
pub struct View {
    pub(crate) node: ViewNode,
}

pub(crate) enum ViewNode {
    // Boxed: an Element is ~360 bytes of style + prop vectors, and Views
    // travel by value through `children` vectors while being assembled.
    Element(Box<Element>),
    Dyn(DynView),
    Keyed(KeyedView),
}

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
}

impl Element {
    fn new(kind: ElementKind) -> Self {
        Self {
            kind,
            style: Style::default(),
            props: Vec::new(),
            dyn_props: Vec::new(),
            handlers: Handlers::default(),
            children: Vec::new(),
            reserve_bold: false,
            min_lines: 0,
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

/// Generates the shared layout-style builder methods.
macro_rules! style_methods {
    ($ty:ident) => {
        impl $ty {
            /// Fixed width in logical points.
            pub fn width(mut self, w: f32) -> Self {
                self.el_mut().style.width = Dim::Px(w);
                self
            }
            /// Fixed height in logical points.
            pub fn height(mut self, h: f32) -> Self {
                self.el_mut().style.height = Dim::Px(h);
                self
            }
            /// Width as a percentage (0–100) of the parent.
            pub fn width_percent(mut self, p: f32) -> Self {
                self.el_mut().style.width = Dim::Percent(p);
                self
            }
            pub fn min_width(mut self, w: f32) -> Self {
                self.el_mut().style.min_width = Dim::Px(w);
                self
            }
            pub fn min_height(mut self, h: f32) -> Self {
                self.el_mut().style.min_height = Dim::Px(h);
                self
            }
            pub fn max_width(mut self, w: f32) -> Self {
                self.el_mut().style.max_width = Dim::Px(w);
                self
            }
            pub fn max_height(mut self, h: f32) -> Self {
                self.el_mut().style.max_height = Dim::Px(h);
                self
            }
            /// Grow to fill available space along the parent's main axis.
            pub fn grow(mut self) -> Self {
                self.el_mut().style.flex_grow = 1.0;
                self
            }
            pub fn flex_grow(mut self, g: f32) -> Self {
                self.el_mut().style.flex_grow = g;
                self
            }
            pub fn flex_shrink(mut self, s: f32) -> Self {
                self.el_mut().style.flex_shrink = s;
                self
            }
            /// Padding on all edges; accepts `f32` or `(horizontal, vertical)`.
            pub fn padding(mut self, e: impl Into<Edges>) -> Self {
                self.el_mut().style.padding = e.into();
                self
            }
            /// Margin on all edges; accepts `f32` or `(horizontal, vertical)`.
            pub fn margin(mut self, e: impl Into<Edges>) -> Self {
                self.el_mut().style.margin = e.into();
                self
            }
            /// Cross-axis self-alignment, overriding the parent's `align_items`.
            pub fn align_self(mut self, a: Align) -> Self {
                self.el_mut().style.align_self = Some(a);
                self
            }
            /// Replace the whole style at once.
            pub fn style(mut self, style: Style) -> Self {
                self.el_mut().style = style;
                self
            }
        }
    };
}

/// Generates container-only builder methods.
macro_rules! container_methods {
    ($ty:ident) => {
        impl $ty {
            /// Append a child view.
            pub fn child(mut self, child: impl Into<View>) -> Self {
                self.el.children.push(child.into());
                self
            }
            /// Append many child views.
            pub fn children(mut self, children: impl IntoIterator<Item = View>) -> Self {
                self.el.children.extend(children);
                self
            }
            /// Gap between children in logical points.
            pub fn gap(mut self, gap: f32) -> Self {
                self.el.style.gap = gap;
                self
            }
            /// Cross-axis alignment of children.
            pub fn align(mut self, a: Align) -> Self {
                self.el.style.align_items = Some(a);
                self
            }
            /// Main-axis distribution of children.
            pub fn justify(mut self, j: Justify) -> Self {
                self.el.style.justify_content = Some(j);
                self
            }
        }
    };
}

macro_rules! into_view {
    ($ty:ident) => {
        impl From<$ty> for View {
            fn from(b: $ty) -> View {
                View {
                    node: ViewNode::Element(Box::new(b.el)),
                }
            }
        }
    };
}

// ---------------------------------------------------------------------------
// Containers

/// Vertical stack container.
pub struct Column {
    el: Element,
}

impl Column {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::Column),
        }
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(Column);
container_methods!(Column);
into_view!(Column);

/// Horizontal stack container.
pub struct Row {
    el: Element,
}

impl Row {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::Row),
        }
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(Row);
container_methods!(Row);
into_view!(Row);

/// A renderable native container whose children are clipped to its bounds.
pub struct Surface {
    el: Element,
}
impl Surface {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::Surface),
        }
    }
    pub fn background(mut self, v: Rgba) -> Self {
        self.el.props.push(Prop::Background(v));
        self
    }
    pub fn background_dynamic(mut self, f: impl Fn() -> Rgba + 'static) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Background(f())));
        self
    }
    pub fn border_color(mut self, v: Rgba) -> Self {
        self.el.props.push(Prop::BorderColor(v));
        self
    }
    pub fn border_width(mut self, v: f32) -> Self {
        self.el.props.push(Prop::BorderWidth(v));
        self
    }
    pub fn corner_radius(mut self, v: f32) -> Self {
        self.el.props.push(Prop::CornerRadius(v));
        self
    }
    pub fn material(mut self, v: Option<Material>) -> Self {
        self.el.props.push(Prop::Material(v));
        self
    }
    pub fn on_click(mut self, f: impl Fn() + 'static) -> Self {
        self.el.handlers.on_click = Some(Rc::new(f));
        self
    }
    pub fn on_hover(mut self, f: impl Fn(bool) + 'static) -> Self {
        self.el.handlers.on_hover = Some(Rc::new(f));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(Surface);
container_methods!(Surface);
into_view!(Surface);

/// Flexible or fixed empty space.
pub struct Spacer {
    el: Element,
}

impl Spacer {
    /// A spacer that expands to fill available space.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let mut el = Element::new(ElementKind::Spacer);
        el.style.flex_grow = 1.0;
        Self { el }
    }
    /// A fixed-size spacer (both axes; only the main axis matters in stacks).
    pub fn fixed(size: f32) -> Self {
        let mut el = Element::new(ElementKind::Spacer);
        el.style.width = Dim::Px(size);
        el.style.height = Dim::Px(size);
        el.style.flex_shrink = 0.0;
        Self { el }
    }
}
into_view!(Spacer);

/// Vertical scrolling viewport around a single content view.
pub struct Scroll {
    el: Element,
}

impl Scroll {
    pub fn new(content: impl Into<View>) -> Self {
        let mut el = Element::new(ElementKind::Scroll);
        el.style.flex_grow = 1.0;
        el.style.align_self = Some(Align::Stretch);
        el.children.push(content.into());
        Self { el }
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(Scroll);
into_view!(Scroll);

// ---------------------------------------------------------------------------
// Leaf widgets

/// Static or reactive text.
pub struct Text {
    el: Element,
}

impl Text {
    pub fn new(text: impl Into<String>) -> Self {
        let mut el = Element::new(ElementKind::Label);
        el.props.push(Prop::Text(text.into()));
        Self { el }
    }

    /// Text that re-renders when the signals read inside `f` change.
    pub fn dynamic(f: impl Fn() -> String + 'static) -> Self {
        let mut el = Element::new(ElementKind::Label);
        el.dyn_props.push(Rc::new(move || Prop::Text(f())));
        Self { el }
    }

    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.props.push(Prop::FontSize(size));
        self
    }
    pub fn bold(mut self) -> Self {
        self.el.style.bold = true;
        self.el.props.push(Prop::Bold(true));
        self
    }
    /// Reserve the bold text footprint while leaving rendered weight reactive.
    pub fn reserve_bold(mut self) -> Self {
        self.el.reserve_bold = true;
        self
    }
    /// Reserve at least `lines` line boxes in the measured height.
    pub fn min_lines(mut self, lines: usize) -> Self {
        self.el.min_lines = lines;
        self
    }
    pub fn color(mut self, color: Rgba) -> Self {
        self.el.style.text_color = Some(color);
        self.el.props.push(Prop::TextColor(Some(color)));
        self
    }
    pub fn dynamic_color(mut self, f: impl Fn() -> Rgba + 'static) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::TextColor(Some(f()))));
        self
    }
    pub fn dynamic_font_size(mut self, f: impl Fn() -> f32 + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::FontSize(f())));
        self
    }
    pub fn dynamic_bold(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Bold(f())));
        self
    }
    pub fn font_family(mut self, v: FontFamily) -> Self {
        self.el.style.font_family = v;
        self.el.props.push(Prop::FontFamily(v));
        self
    }
    /// Allow wrapping onto multiple lines within the available width.
    pub fn wrap(mut self) -> Self {
        self.el.style.wrap = true;
        self.el.props.push(Prop::Wrap(true));
        self
    }
    pub fn align_text(mut self, align: TextAlign) -> Self {
        self.el.style.text_align = align;
        self.el.props.push(Prop::Align(align));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(Text);
into_view!(Text);

impl From<&str> for View {
    fn from(s: &str) -> View {
        Text::new(s).into()
    }
}
impl From<String> for View {
    fn from(s: String) -> View {
        Text::new(s).into()
    }
}

/// Push button.
pub struct Button {
    el: Element,
}

impl Button {
    pub fn new(label: impl Into<String>) -> Self {
        let mut el = Element::new(ElementKind::Button);
        el.props.push(Prop::Text(label.into()));
        Self { el }
    }

    /// A button whose label re-renders reactively.
    pub fn dynamic(f: impl Fn() -> String + 'static) -> Self {
        let mut el = Element::new(ElementKind::Button);
        el.dyn_props.push(Rc::new(move || Prop::Text(f())));
        Self { el }
    }

    pub fn on_click(mut self, f: impl Fn() + 'static) -> Self {
        self.el.handlers.on_click = Some(Rc::new(f));
        self
    }
    /// Reactively enable/disable.
    pub fn enabled(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f())));
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.props.push(Prop::FontSize(size));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(Button);
into_view!(Button);

/// Single-line text input.
pub struct TextInput {
    el: Element,
}

impl TextInput {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::TextInput),
        }
    }

    /// Two-way bind to a string signal: the input shows the signal's value
    /// and edits write back to it. Composes with `on_input` in either call
    /// order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<String>) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Text(s.get())));
        // Normal set: other subscribers (labels, memos) must update. The
        // echo back into this widget is suppressed by the core's
        // controlled-input rule, so the caret is safe.
        self.el.handlers.input_writeback = Some(Rc::new(move |text: String| s.set(text)));
        self
    }

    /// Reactive value (one-way; pair with `on_input` for custom handling).
    pub fn text(mut self, f: impl Fn() -> String + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Text(f())));
        self
    }
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.el.props.push(Prop::Placeholder(text.into()));
        self
    }
    /// Called after every user edit with the full new value.
    pub fn on_input(mut self, f: impl Fn(String) + 'static) -> Self {
        self.el.handlers.on_input = Some(Rc::new(f));
        self
    }
    /// Called when Enter is pressed.
    pub fn on_submit(mut self, f: impl Fn() + 'static) -> Self {
        self.el.handlers.on_submit = Some(Rc::new(f));
        self
    }
    pub fn enabled(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f())));
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.props.push(Prop::FontSize(size));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(TextInput);
into_view!(TextInput);

/// Password entry with the same controlled-input API as [`TextInput`].
pub struct SecureInput {
    el: Element,
}
impl SecureInput {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::SecureInput),
        }
    }
    pub fn bind(mut self, s: Signal<String>) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Text(s.get())));
        self.el.handlers.input_writeback = Some(Rc::new(move |v| s.set(v)));
        self
    }
    pub fn text(mut self, f: impl Fn() -> String + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Text(f())));
        self
    }
    pub fn placeholder(mut self, v: impl Into<String>) -> Self {
        self.el.props.push(Prop::Placeholder(v.into()));
        self
    }
    pub fn on_input(mut self, f: impl Fn(String) + 'static) -> Self {
        self.el.handlers.on_input = Some(Rc::new(f));
        self
    }
    pub fn on_submit(mut self, f: impl Fn() + 'static) -> Self {
        self.el.handlers.on_submit = Some(Rc::new(f));
        self
    }
    pub fn enabled(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f())));
        self
    }
    pub fn font_size(mut self, v: f32) -> Self {
        self.el.style.font_size = Some(v);
        self.el.props.push(Prop::FontSize(v));
        self
    }
    pub fn font_family(mut self, v: FontFamily) -> Self {
        self.el.style.font_family = v;
        self.el.props.push(Prop::FontFamily(v));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(SecureInput);
into_view!(SecureInput);

/// Checkbox with a built-in label.
pub struct Checkbox {
    el: Element,
}

impl Checkbox {
    pub fn new(label: impl Into<String>) -> Self {
        let mut el = Element::new(ElementKind::Checkbox);
        el.props.push(Prop::Text(label.into()));
        Self { el }
    }

    /// Two-way bind to a bool signal. Composes with `on_toggle` in either
    /// call order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<bool>) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Checked(s.get())));
        self.el.handlers.toggle_writeback = Some(Rc::new(move |v: bool| s.set(v)));
        self
    }

    pub fn checked(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Checked(f())));
        self
    }
    pub fn on_toggle(mut self, f: impl Fn(bool) + 'static) -> Self {
        self.el.handlers.on_toggle = Some(Rc::new(f));
        self
    }
    /// Reactively enable/disable.
    pub fn enabled(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f())));
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.props.push(Prop::FontSize(size));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(Checkbox);
into_view!(Checkbox);

/// Horizontal slider over a continuous range.
pub struct Slider {
    el: Element,
}

impl Slider {
    pub fn new(min: f64, max: f64) -> Self {
        let mut el = Element::new(ElementKind::Slider);
        el.props.push(Prop::Range { min, max });
        Self { el }
    }

    /// Two-way bind to an f64 signal. Composes with `on_change` in either
    /// call order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<f64>) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Value(s.get())));
        self.el.handlers.change_writeback = Some(Rc::new(move |v: f64| s.set(v)));
        self
    }

    pub fn value(mut self, f: impl Fn() -> f64 + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Value(f())));
        self
    }
    pub fn on_change(mut self, f: impl Fn(f64) + 'static) -> Self {
        self.el.handlers.on_change = Some(Rc::new(f));
        self
    }
    /// Reactively enable/disable.
    pub fn enabled(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f())));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(Slider);
into_view!(Slider);

/// Multi-line editable text.
pub struct TextArea {
    el: Element,
}

impl TextArea {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::TextArea),
        }
    }

    /// Two-way bind to a string signal: the area shows the signal's value
    /// and edits write back to it. Composes with `on_input` in either call
    /// order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<String>) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Text(s.get())));
        // The echo back into this widget is suppressed by the core's
        // controlled-input rule, so the caret is safe.
        self.el.handlers.input_writeback = Some(Rc::new(move |text: String| s.set(text)));
        self
    }

    /// Reactive value (one-way; pair with `on_input` for custom handling).
    pub fn text(mut self, f: impl Fn() -> String + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Text(f())));
        self
    }
    /// Called after every user edit with the full new value.
    pub fn on_input(mut self, f: impl Fn(String) + 'static) -> Self {
        self.el.handlers.on_input = Some(Rc::new(f));
        self
    }
    pub fn enabled(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f())));
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.props.push(Prop::FontSize(size));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(TextArea);
into_view!(TextArea);

/// Image loaded from a file path or requested from the platform's symbol
/// library. Images have no intrinsic size in layout — give them an explicit
/// `width`/`height` (the default is 100×100).
pub struct Image {
    el: Element,
}

impl Image {
    pub fn new(source: impl Into<String>) -> Self {
        let mut el = Element::new(ElementKind::Image);
        el.props.push(Prop::Source(source.into()));
        Self { el }
    }

    /// An image whose source path re-renders reactively.
    pub fn dynamic(f: impl Fn() -> String + 'static) -> Self {
        let mut el = Element::new(ElementKind::Image);
        el.dyn_props.push(Rc::new(move || Prop::Source(f())));
        Self { el }
    }

    /// An SF Symbol image on Apple platforms. Unsupported backends render an
    /// empty image while preserving its layout frame.
    pub fn symbol(name: impl Into<String>) -> Self {
        let mut el = Element::new(ElementKind::Image);
        el.props.push(Prop::Symbol(name.into()));
        Self { el }
    }

    /// Tint an SF Symbol. Path-backed images ignore this property.
    pub fn tint(mut self, color: Rgba) -> Self {
        self.el.props.push(Prop::ImageTint(color));
        self
    }

    /// How the image scales into its frame (default: `Contain`).
    pub fn fit(mut self, fit: ImageFit) -> Self {
        self.el.props.push(Prop::Fit(fit));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(Image);
into_view!(Image);

/// Horizontal progress bar. Determinate by default over the range 0..=1.
pub struct ProgressBar {
    el: Element,
}

impl ProgressBar {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let mut el = Element::new(ElementKind::ProgressBar);
        el.props.push(Prop::Range { min: 0.0, max: 1.0 });
        Self { el }
    }

    /// Change the value range (static; the default is 0..=1).
    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.el.props.retain(|p| !matches!(p, Prop::Range { .. }));
        self.el.props.push(Prop::Range { min, max });
        self
    }
    /// Reactive progress value, in the bar's range.
    pub fn value(mut self, f: impl Fn() -> f64 + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Value(f())));
        self
    }
    /// Reactively switch the platform's indeterminate animation on or off.
    /// While indeterminate, the value is ignored.
    pub fn indeterminate(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Indeterminate(f())));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(ProgressBar);
into_view!(ProgressBar);

/// Drop-down list of exclusive options. Always has a selection; the initial
/// one is index 0 unless `selected`/`bind` says otherwise.
pub struct Select {
    el: Element,
}

impl Select {
    pub fn new(items: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let mut el = Element::new(ElementKind::Select);
        el.props
            .push(Prop::Items(items.into_iter().map(Into::into).collect()));
        Self { el }
    }

    /// A select whose option list re-renders reactively. The backend keeps
    /// the current selection when its index is still in range, otherwise
    /// clamps.
    pub fn dynamic(f: impl Fn() -> Vec<String> + 'static) -> Self {
        let mut el = Element::new(ElementKind::Select);
        el.dyn_props.push(Rc::new(move || Prop::Items(f())));
        Self { el }
    }

    /// Two-way bind the selected index to a signal. Composes with
    /// `on_select` in either call order — the write-back runs first, then
    /// the user handler.
    pub fn bind(mut self, s: Signal<usize>) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Selected(s.get())));
        self.el.handlers.select_writeback = Some(Rc::new(move |i: usize| s.set(i)));
        self
    }

    /// Reactive selected index (one-way; pair with `on_select`).
    pub fn selected(mut self, f: impl Fn() -> usize + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Selected(f())));
        self
    }
    /// Called when the user picks an option, with its index.
    pub fn on_select(mut self, f: impl Fn(usize) + 'static) -> Self {
        self.el.handlers.on_select = Some(Rc::new(f));
        self
    }
    /// Reactively enable/disable.
    pub fn enabled(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f())));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(Select);
into_view!(Select);

/// Bare on/off toggle switch, with no built-in label.
pub struct Switch {
    el: Element,
}

impl Switch {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::Switch),
        }
    }

    /// Two-way bind to a bool signal. Composes with `on_toggle` in either
    /// call order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<bool>) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Checked(s.get())));
        self.el.handlers.toggle_writeback = Some(Rc::new(move |v: bool| s.set(v)));
        self
    }

    /// Reactive checked state (one-way; pair with `on_toggle`).
    pub fn checked(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Checked(f())));
        self
    }
    /// Called when the user flips the switch, with the new state.
    pub fn on_toggle(mut self, f: impl Fn(bool) + 'static) -> Self {
        self.el.handlers.on_toggle = Some(Rc::new(f));
        self
    }
    /// Reactively enable/disable.
    pub fn enabled(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f())));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(Switch);
into_view!(Switch);

/// Vertical stack of mutually exclusive radio buttons — one logical widget.
/// Always has a selection; the initial one is index 0 unless
/// `selected`/`bind` says otherwise.
pub struct RadioGroup {
    el: Element,
}

impl RadioGroup {
    pub fn new(items: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let mut el = Element::new(ElementKind::RadioGroup);
        el.props
            .push(Prop::Items(items.into_iter().map(Into::into).collect()));
        Self { el }
    }

    /// A group whose item list re-renders reactively. The backend keeps the
    /// current selection when its index is still in range, otherwise
    /// clamps.
    pub fn dynamic(f: impl Fn() -> Vec<String> + 'static) -> Self {
        let mut el = Element::new(ElementKind::RadioGroup);
        el.dyn_props.push(Rc::new(move || Prop::Items(f())));
        Self { el }
    }

    /// Two-way bind the selected index to a signal. Composes with
    /// `on_select` in either call order — the write-back runs first, then
    /// the user handler.
    pub fn bind(mut self, s: Signal<usize>) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Selected(s.get())));
        self.el.handlers.select_writeback = Some(Rc::new(move |i: usize| s.set(i)));
        self
    }

    /// Reactive selected index (one-way; pair with `on_select`).
    pub fn selected(mut self, f: impl Fn() -> usize + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Selected(f())));
        self
    }
    /// Called when the user picks a radio button, with its index.
    pub fn on_select(mut self, f: impl Fn(usize) + 'static) -> Self {
        self.el.handlers.on_select = Some(Rc::new(f));
        self
    }
    /// Reactively enable/disable the whole group.
    pub fn enabled(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f())));
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.props.push(Prop::FontSize(size));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(RadioGroup);
into_view!(RadioGroup);

/// Editable numeric field with increment/decrement arrows (a spin box).
/// Arrow clicks step the value within the range; typed edits commit on
/// Enter or focus loss (unparseable input reverts silently).
pub struct NumberInput {
    el: Element,
}

impl NumberInput {
    pub fn new(min: f64, max: f64) -> Self {
        let mut el = Element::new(ElementKind::NumberInput);
        el.props.push(Prop::Range { min, max });
        el.props.push(Prop::Step(1.0));
        Self { el }
    }

    /// Change the arrow-click increment (static; the default is 1).
    pub fn step(mut self, step: f64) -> Self {
        self.el.props.retain(|p| !matches!(p, Prop::Step(_)));
        self.el.props.push(Prop::Step(step));
        self
    }

    /// Two-way bind to an f64 signal. Composes with `on_change` in either
    /// call order — the write-back runs first, then the user handler.
    pub fn bind(mut self, s: Signal<f64>) -> Self {
        self.el
            .dyn_props
            .push(Rc::new(move || Prop::Value(s.get())));
        self.el.handlers.change_writeback = Some(Rc::new(move |v: f64| s.set(v)));
        self
    }

    /// Reactive value (one-way; pair with `on_change`).
    pub fn value(mut self, f: impl Fn() -> f64 + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Value(f())));
        self
    }
    /// Called when the user commits a new value (arrow click, or a typed
    /// edit committed by Enter/focus loss), already clamped to the range.
    pub fn on_change(mut self, f: impl Fn(f64) + 'static) -> Self {
        self.el.handlers.on_change = Some(Rc::new(f));
        self
    }
    /// Reactively enable/disable.
    pub fn enabled(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Enabled(f())));
        self
    }
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.props.push(Prop::FontSize(size));
        self
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(NumberInput);
into_view!(NumberInput);

/// Thin separator line: 1pt thick along the parent stack's main axis and
/// stretched across the cross axis (full width in a `Column`, full height
/// in a `Row`).
pub struct Divider {
    el: Element,
}

impl Divider {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::Divider),
        }
    }
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}
style_methods!(Divider);
into_view!(Divider);

// ---------------------------------------------------------------------------
// Dynamic structure

/// A reactive subtree: `builder` re-runs when signals it reads change, and
/// the previous subtree (widgets, effects, nested state) is torn down and
/// replaced.
pub struct Dyn {
    view: DynView,
}

impl Dyn {
    pub fn new(builder: impl Fn() -> View + 'static) -> Self {
        Self {
            view: DynView {
                builder: Rc::new(builder),
                style: Style::default(),
            },
        }
    }
    /// Style of the container hosting the rebuilt subtree.
    pub fn container_style(mut self, style: Style) -> Self {
        self.view.style = style;
        self
    }
    /// Let the dynamic container grow to fill available space.
    pub fn grow(mut self) -> Self {
        self.view.style.flex_grow = 1.0;
        self.view.style.align_self = Some(Align::Stretch);
        self
    }
}

impl From<Dyn> for View {
    fn from(d: Dyn) -> View {
        View {
            node: ViewNode::Dyn(d.view),
        }
    }
}

/// Conditionally show a view. Sugar over [`Dyn`]: when `cond()` flips, the
/// subtree is built or torn down.
pub fn show(cond: impl Fn() -> bool + 'static, then: impl Fn() -> View + 'static) -> View {
    Dyn::new(move || {
        if cond() {
            then()
        } else {
            Column::new().into() // empty placeholder
        }
    })
    .into()
}

/// Build one view per item of a reactive list. Sugar over [`Dyn`] with a
/// column container: the builder re-runs when `items()` changes and the
/// runtime reconciles the new rows against the old ones *positionally* —
/// row `i` keeps its native widgets when its element kinds still match.
/// Rows are not tracked by identity; for reorder-heavy lists or rows with
/// native-local state (inputs, focus), use [`list_keyed`].
pub fn list<T: Clone + 'static>(
    items: impl Fn() -> Vec<T> + 'static,
    render: impl Fn(usize, &T) -> View + 'static,
) -> View {
    Dyn::new(move || {
        let mut col = Column::new();
        for (i, item) in items().iter().enumerate() {
            col = col.child(render(i, item));
        }
        col.into()
    })
    .into()
}

/// One view per item of a reactive list, **keyed**: across re-runs, a row
/// whose key is unchanged keeps its subtree — native widgets, focus, input
/// state — through filters, insertions, removals, and reorders. Reordering
/// is expressed purely through layout (rows receive new frames); no native
/// re-parenting happens.
///
/// `key` must produce a value that is unique per item and stable across
/// runs. Duplicate keys are tolerated (they pair up in order; surplus rows
/// mount fresh) but defeat identity tracking — don't rely on them.
pub fn list_keyed<T, K>(
    items: impl Fn() -> Vec<T> + 'static,
    key: impl Fn(&T) -> K + 'static,
    render: impl Fn(usize, &T) -> View + 'static,
) -> View
where
    T: 'static,
    K: Eq + std::hash::Hash + Clone + 'static,
{
    View {
        node: ViewNode::Keyed(KeyedView {
            driver: Rc::new(std::cell::RefCell::new(ListDriver {
                items,
                key,
                render,
                prev: Vec::new(),
            })),
        }),
    }
}

/// The [`KeyedDriver`] behind [`list_keyed`]: remembers the previous run's
/// keys and maps each new item to the old position holding the same key.
struct ListDriver<K, I, KF, R> {
    items: I,
    key: KF,
    render: R,
    prev: Vec<K>,
}

impl<T, K, I, KF, R> KeyedDriver for ListDriver<K, I, KF, R>
where
    K: Eq + std::hash::Hash + Clone,
    I: Fn() -> Vec<T>,
    KF: Fn(&T) -> K,
    R: Fn(usize, &T) -> View,
{
    fn plan(&mut self) -> Vec<(Option<usize>, View)> {
        let items = (self.items)(); // tracked read: re-fires the host effect
        let keys: Vec<K> = items.iter().map(|item| (self.key)(item)).collect();
        let plan = {
            // First unclaimed previous position per key; duplicates pair up
            // in order and any surplus mounts fresh.
            let mut pool: std::collections::HashMap<&K, std::collections::VecDeque<usize>> =
                std::collections::HashMap::new();
            for (i, k) in self.prev.iter().enumerate() {
                pool.entry(k).or_default().push_back(i);
            }
            items
                .iter()
                .zip(&keys)
                .enumerate()
                .map(|(i, (item, k))| {
                    let from = pool.get_mut(k).and_then(|q| q.pop_front());
                    (from, (self.render)(i, item))
                })
                .collect()
        };
        self.prev = keys;
        plan
    }
}
