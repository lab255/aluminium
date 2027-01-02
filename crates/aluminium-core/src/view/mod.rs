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

/// A description of a piece of UI. Obtained from builders like [`Column`],
/// [`Text`], [`Button`] via `.into()` (or implicitly by `child(...)`).
pub struct View {
    pub(crate) node: ViewNode,
    /// Where it is among the views beside it, if anything says.
    pub(crate) place: Option<std::rc::Rc<Place>>,
}

impl View {
    /// Tell this view from the ones beside it by `key`. When the list around
    /// it is built again (a [`Dyn`] re-ran, a record came or went), the view
    /// of a key takes over the widget the key had, wherever it is now: its
    /// text, focus, undo and scroll position stay with it. It never takes
    /// over the widget of another key, or of a view without one.
    ///
    /// Without a key, views are matched in order by their kind, which keeps
    /// what is around a change; in a run of like views (four text fields)
    /// only a key tells which of them came or went.
    ///
    /// * A key belongs to its list of siblings: the children of one
    ///   container. It never matches in another container, so it need not be
    ///   unique in the app.
    /// * Of two views with the same keys, the first takes the first one's widget
    ///   and the second the second's. A debug build says so once.
    /// * On an only child, and on the view a [`Dyn`] builds, another key is
    ///   another view: change it to start over with a new widget.
    /// * On one view the last call wins. A [`ThemeScope`] or a
    ///   [`ControlSizeScope`] passes its content through: the view is told
    ///   apart by all the keys around it and its own, in order, and if any
    ///   of them changes, comes or goes it is another view. Which of them
    ///   has a key does not matter. One in a `Dyn` or a container counts
    ///   among what that builds.
    /// * A row of a [`list_keyed`] goes by the list's own key and then by
    ///   the keys of its view. The nodes of an ops client go by their ids; a
    ///   key adds nothing there.
    ///
    /// ```
    /// use aluminium_core::prelude::*;
    /// let names = signal(vec![(1, "Ada"), (2, "Grace")]);
    /// let fields = Dyn::new(move || {
    ///     let fields = names.get().into_iter().map(|(id, name)| {
    ///         TextInput::new().placeholder(name).key(id)
    ///     });
    ///     Column::new().children(fields).into()
    /// });
    /// ```
    ///
    /// [`ThemeScope`]: crate::theme::ThemeScope
    /// [`ControlSizeScope`]: crate::components::layout::ControlSizeScope
    pub fn key(self, key: impl Into<ViewKey>) -> View {
        let inner = self.place.as_ref().and_then(|place| place.inner.clone());
        let place = Place {
            above: None,
            key: Some(key.into().around(inner.as_ref())),
            inner,
            name: None,
            kind: None,
        };
        View {
            place: Some(place.into()),
            node: self.node,
        }
    }

    /// This view at `place` among its siblings. A key the app gave it still
    /// counts, inside the one of the place.
    pub(crate) fn at(mut self, place: std::rc::Rc<Place>) -> View {
        self.put_at(place);
        self
    }

    /// [`View::at`] of a view that stays where it is in memory: it is large.
    pub(crate) fn put_at(&mut self, place: std::rc::Rc<Place>) {
        let keyed = |own: &std::rc::Rc<Place>| own.app_key().is_some();
        self.place = match self.place.take().filter(keyed) {
            None => Some(place),
            own => Place::of_scope(Some(place), own),
        };
    }

    /// The part `name` of a component's own list: it keeps its widget
    /// whichever of the other parts there are.
    pub(crate) fn part(self, name: &'static str) -> View {
        self.at(Place::new(None, Some(ViewKey::part(name)), None))
    }

    /// The place of a view that is only `self` with something around it.
    /// What stands for a client's node goes by that.
    pub(crate) fn place_of_wrapper(&self) -> Option<std::rc::Rc<Place>> {
        match self.stands_for() {
            Some(found) => Some(Place::new(None, Some(ViewKey::client(found.id())), None)),
            None => Place::of_scope(None, self.place.clone()),
        }
    }

    /// The view that has this one's layout: itself, or the one in a
    /// container that is not there for the layout ([`Element`]'s
    /// `transparent`).
    pub(crate) fn laid_out(&mut self) -> &mut View {
        let holds_one = matches!(&self.node,
            ViewNode::Element(el) if el.transparent && el.children.len() == 1);
        if !holds_one {
            return self;
        }
        let ViewNode::Element(el) = &mut self.node else {
            unreachable!("it holds one");
        };
        el.children[0].laid_out()
    }

    /// What this view is, as far as it is known before it is built.
    pub(crate) fn shape(&self) -> ViewShape {
        match &self.node {
            ViewNode::Element(el) => ViewShape::Element(el.kind),
            ViewNode::Dyn(_) => ViewShape::Dyn,
            ViewNode::Keyed(_) => ViewShape::Keyed,
            ViewNode::Scoped(sv) => match sv.control {
                Some((ScopedControl::Kind(kind), _)) => ViewShape::Control(kind),
                _ => sv.shape,
            },
            ViewNode::Adopt(_) => ViewShape::Unknown,
        }
    }

    /// The ops client's node this view stands for: one a composite adopted,
    /// or a composite rendered as part of the one whose slot holds it.
    /// Reconciliation matches such a view by this identity rather than by
    /// position; an app's own views have none. A scope around the view (a
    /// theme, a control size) is no part of it; one that has yet to build
    /// its content does not know.
    pub(crate) fn stands_for(&self) -> Option<StandsFor> {
        match &self.node {
            ViewNode::Element(el) => el.inline.map(StandsFor::Inline),
            ViewNode::Dyn(dv) => dv.inline.map(StandsFor::Inline),
            ViewNode::Scoped(sv) => sv.inline,
            ViewNode::Adopt(adopt) => Some(StandsFor::Adopted(adopt.id)),
            ViewNode::Keyed(_) => None,
        }
    }

    /// See [`ScopedView::told`].
    pub(crate) fn told(&self) -> Option<presentation::Collection> {
        match &self.node {
            ViewNode::Scoped(sv) => sv.told.clone(),
            _ => None,
        }
    }

    /// Make this view stand for the composite `id`. An adopted node stands
    /// for itself, whatever is around it, and a keyed list keeps its place.
    pub(crate) fn inlined(mut self, id: crate::runtime::tree::NodeId) -> View {
        match &mut self.node {
            ViewNode::Element(el) => el.inline = Some(id),
            ViewNode::Dyn(dv) => dv.inline = Some(id),
            ViewNode::Scoped(sv) if !matches!(sv.inline, Some(StandsFor::Adopted(_))) => {
                sv.inline = Some(StandsFor::Inline(id));
            }
            ViewNode::Scoped(_) => {}
            ViewNode::Keyed(_) | ViewNode::Adopt(_) => {}
        }
        self
    }

    /// Mark this view as the root of the composite `id`, whose `Hidden`
    /// then hides it, over its own (`Tree::veil`). A view can be the root
    /// of several, one inside the other.
    pub(crate) fn root_of(mut self, id: crate::runtime::tree::NodeId) -> View {
        match &mut self.node {
            ViewNode::Element(el) => el.roots.push(id),
            ViewNode::Dyn(dv) => dv.roots.push(id),
            ViewNode::Adopt(adopt) => adopt.roots.push(id),
            ViewNode::Scoped(sv) => {
                let build = std::mem::replace(&mut sv.build, Box::new(|| unreachable!()));
                sv.build = Box::new(move || build().root_of(id));
            }
            // No kind's root is a list.
            ViewNode::Keyed(_) => debug_assert!(false, "a list as the root of {id:?}"),
        }
        self
    }

    /// Mark this view as the control of the composite `id`, unless it holds
    /// one that is marked (`Interaction::client`): for a kind whose builder
    /// is not an element's.
    pub(crate) fn control_of(mut self, id: crate::runtime::tree::NodeId) -> View {
        match &mut self.node {
            ViewNode::Element(el) => {
                el.interaction.client.get_or_insert(id);
            }
            ViewNode::Scoped(sv) => {
                let build = std::mem::replace(&mut sv.build, Box::new(|| unreachable!()));
                sv.build = Box::new(move || build().control_of(id));
            }
            ViewNode::Dyn(dv) => {
                let build = dv.builder.clone();
                dv.builder = std::rc::Rc::new(move || build().control_of(id));
            }
            ViewNode::Keyed(_) | ViewNode::Adopt(_) => {}
        }
        self
    }

    /// Tell the container around this view that the width in the client's
    /// `style` is this control's: the layout lays the style over it.
    pub(crate) fn with_client_width(
        mut self,
        style: crate::reactive::Signal<crate::style::Style>,
    ) -> View {
        match &mut self.node {
            ViewNode::Scoped(sv) => {
                if let Some((_, given)) = &mut sv.control {
                    *given = GivenWidth::Client(style);
                }
                self
            }
            // A control with a tier of its own says what it is as one whose
            // tier is resolved at mount does.
            ViewNode::Element(el)
                if matches!(
                    el.kind,
                    ElementKind::TextInput | ElementKind::SecureInput | ElementKind::TextArea
                ) =>
            {
                View {
                    place: self.place.take(),
                    node: ViewNode::Scoped(ScopedView {
                        told: None,
                        shape: ViewShape::Unknown,
                        control: Some((ScopedControl::Kind(el.kind), GivenWidth::Client(style))),
                        inline: self.stands_for(),
                        scope: None,
                        build: Box::new(move || self),
                    }),
                }
            }
            _ => self,
        }
    }

    /// The composites [`View::root_of`] marked this view with; a scope's are
    /// those of what it builds.
    pub(crate) fn roots(&self) -> element::Roots {
        match &self.node {
            ViewNode::Element(el) => el.roots.clone(),
            ViewNode::Dyn(dv) => dv.roots.clone(),
            ViewNode::Adopt(adopt) => adopt.roots.clone(),
            ViewNode::Scoped(_) | ViewNode::Keyed(_) => element::Roots::default(),
        }
    }
}

pub(crate) enum ViewNode {
    // Boxed: an Element is ~360 bytes of style + prop vectors, and Views
    // travel by value through `children` vectors while being assembled.
    Element(Box<Element>),
    Dyn(DynView),
    Keyed(KeyedView),
    Scoped(ScopedView),
    /// An existing node of the ops client, placed here by a composite that
    /// renders it in one of its slots (`tree::composite`, WS-3 Phase B).
    /// The node keeps its widgets while it stays in place; transforms that
    /// restyle a view's root pass it through unchanged.
    Adopt(AdoptView),
}

/// An ops client's node placed by a composite (see [`ViewNode::Adopt`]),
/// with what the components around it give a control they build: a
/// field's accessible name, an inherited control size. The core applies
/// these to the node's subtree unless the client set its own.
#[derive(Clone)]
pub(crate) struct AdoptView {
    pub id: crate::runtime::tree::NodeId,
    pub defaults: Vec<AdoptDefault>,
    /// See [`View::root_of`].
    pub roots: element::Roots,
}

impl AdoptView {
    pub(crate) fn new(id: crate::runtime::tree::NodeId) -> Self {
        Self {
            id,
            defaults: Vec::new(),
            roots: element::Roots::default(),
        }
    }
}

/// A default for an adopted node's subtree (see [`AdoptView`]).
#[derive(Clone)]
pub(crate) enum AdoptDefault {
    /// A prop for the first control, in document order.
    Control(crate::protocol::Prop),
    /// The first control's accessible description, reactively.
    Description(std::rc::Rc<dyn Fn() -> String>),
    /// The control size of every sized control.
    ControlSize(crate::protocol::ControlSize),
    /// The colour of every text outside a control while it is some (a
    /// disabled section's), reactively, over the client's own colour.
    Dim(DimColor),
}

/// Whether an element of `kind` is a native control.
pub(crate) fn is_native_control(kind: ElementKind) -> bool {
    use ElementKind as K;
    matches!(
        kind,
        K::Button
            | K::TextInput
            | K::SecureInput
            | K::TextArea
            | K::Checkbox
            | K::Switch
            | K::Slider
            | K::Select
            | K::RadioGroup
            | K::NumberInput
            | K::DatePicker
            | K::ColorWell
    )
}

/// Whether the user operates an element: a native control, or a surface
/// that acts as one (it `takes_input`: clicks or keys). Such an element
/// draws its own disabled state, so a disabled section leaves its text
/// alone, whether a builder made it (`gate_enabled`) or an ops client did
/// (the composite host's `redim`).
pub(crate) fn is_operated(kind: ElementKind, takes_input: bool) -> bool {
    is_native_control(kind) || (kind == ElementKind::Surface && takes_input)
}

/// The colour a disabled section draws its text in, while it is disabled.
pub(crate) type DimColor = std::rc::Rc<dyn Fn() -> Option<crate::protocol::ColorValue>>;

/// Implements [`ElementBuilder`] for a builder struct with an `el: Box<Element>`
/// field.
macro_rules! element_builder {
    ($ty:ident) => {
        impl $crate::view::ElementBuilder for $ty {
            fn el_mut(&mut self) -> &mut $crate::view::Element {
                &mut self.el
            }
        }
    };
}

/// Generates the shared layout-style builder methods.
macro_rules! style_methods {
    ($ty:ident) => {
        impl $ty {
            /// Fixed width in logical points. A `NumberInput` is never
            /// narrower than the platform needs for its value and both its
            /// buttons; `min_width` is the way to go below that.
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
            /// Height as a percentage (0–100) of the parent.
            pub fn height_percent(mut self, p: f32) -> Self {
                self.el_mut().style.height = Dim::Percent(p);
                self
            }
            /// The least width in logical points, instead of the least one
            /// the platform reports for a control (0 for none at all).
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
                self.el_mut().style.say_grow(Some(1.0));
                self
            }
            /// The share of the space left along the parent's main axis that the
            /// view takes. 0 is none, also for a view that fills it by default.
            pub fn flex_grow(mut self, g: f32) -> Self {
                self.el_mut().style.say_grow(Some(g));
                self
            }
            pub fn flex_shrink(mut self, s: f32) -> Self {
                self.el_mut().style.flex_shrink = s;
                self
            }
            /// Padding: points, a theme token ([`Space`](crate::theme::Space),
            /// [`MetricToken`](crate::theme::MetricToken)), a
            /// `(horizontal, vertical)` pair of either, [`Edges`]($crate::style::Edges) or
            /// [`Insets`](crate::theme::Insets). A token is resolved against
            /// the theme in scope and follows it when it changes.
            pub fn padding(mut self, e: impl Into<$crate::theme::Insets>) -> Self {
                self.el_mut().style.set_padding(e.into());
                self
            }
            /// Margin: accepts what [`padding`](Self::padding) accepts.
            pub fn margin(mut self, e: impl Into<$crate::theme::Insets>) -> Self {
                self.el_mut().style.set_margin(e.into());
                self
            }
            /// Cross-axis self-alignment, overriding the parent's `align_items`.
            pub fn align_self(mut self, a: Align) -> Self {
                self.el_mut().style.align_self = Some(a);
                self
            }
            /// Replace the whole style at once.
            pub fn style(mut self, style: Style) -> Self {
                // The size class is set with `.control_size(..)` and is
                // not part of the layout style it replaces.
                let control_size = self.el_mut().style.control_size;
                self.el_mut().style = style;
                self.el_mut().style.control_size = control_size;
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
            /// Append many child views: anything that converts into a
            /// [`View`], such as builders or strings.
            pub fn children(mut self, children: impl IntoIterator<Item = impl Into<View>>) -> Self {
                self.el
                    .children
                    .extend(children.into_iter().map(Into::into));
                self
            }
            /// Gap between children: logical points or a theme token
            /// (`.gap(Space::Control)`), which is resolved against the theme
            /// in scope and follows it when it changes.
            pub fn gap(mut self, gap: impl Into<$crate::theme::Length>) -> Self {
                self.el.style.set_gap(gap.into());
                self
            }
            /// Another name for [`gap`](Self::gap): the last call of either
            /// wins.
            pub fn spacing(self, spacing: impl Into<$crate::theme::Length>) -> Self {
                self.gap(spacing)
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
                    place: None,
                    node: ViewNode::Element(b.el),
                }
            }
        }
    };
}

/// `From<X> for View` with tier dispatch, and `.control_style(..)`, for a
/// control builder with `el` and `tier` fields: the control mounts as its
/// native widget or as the themed composite, as `crate::controls`
/// resolves it.
macro_rules! control_view {
    ($ty:ident, $kind:ident) => {
        impl $ty {
            /// Which tier draws this control: the platform's own widget
            /// ([`ControlStyle::Native`](crate::theme::ControlStyle::Native)),
            /// the themed composition
            /// ([`ControlStyle::Themed`](crate::theme::ControlStyle::Themed)),
            /// or whatever the theme in scope picks (`Auto`, the default).
            /// Overrides the theme and any enclosing
            /// [`ThemeScope`](crate::theme::ThemeScope). The tier is
            /// resolved when the control is mounted; see
            /// [`controls`](crate::controls).
            pub fn control_style(mut self, style: $crate::theme::ControlStyle) -> Self {
                self.tier = Some(style);
                self
            }
        }
        impl From<$ty> for View {
            fn from(b: $ty) -> View {
                $crate::controls::dispatch(b.el, b.tier, $crate::controls::ControlKind::$kind)
            }
        }
    };
}

pub(crate) mod cells;
mod choice;
pub(crate) mod chrome;
mod containers;
pub(crate) use containers::role_fill;
mod dynamic;
mod element;
pub(crate) mod icons;
mod inputs;
mod interaction;
mod key;
mod media;
pub(crate) mod menu;
pub(crate) mod overlay;
pub(crate) mod presentation;
mod primitives;
pub(crate) mod split;
mod split_handle;
mod text;
mod value;
pub(crate) mod web;

pub use crate::protocol::{FocusRingVisibility, ModalToolbar};
pub use crate::runtime::FocusHandle;
pub use cells::CellGrid;
pub use choice::{Checkbox, RadioGroup, Select, Switch};
pub use chrome::{
    announce, announce_with, open_url, set_clipboard_text, use_window_insets, SafeArea, StatusItem,
    Toolbar, ToolbarItem,
};
pub use containers::{Column, Row, Scroll, ScrollClearance, Spacer, Surface};
pub use dynamic::{list, list_keyed, list_keyed_with, show, Dyn};
pub(crate) use element::Assistive;
pub(crate) use element::{
    DynProp, DynView, Element, ElementBuilder, ElementKind, GivenWidth, Handlers, Interaction,
    KeyedDriver, KeyedView, Restyle, ScopedControl, ScopedView, StandsFor,
};
pub(crate) use element::{
    NavigationPolicy, PartHandlers, PickerChanged, PickerHandlers, PressArea,
};
pub use icons::{fallback_path, icon, IconView};
pub use inputs::{Button, NumberInput, SecureInput, Slider, TextArea, TextInput};
pub(crate) use key::Place;
pub(crate) use key::Shape as ViewShape;
pub use key::{ViewKey, WithKey};
pub use media::{Divider, Image, ProgressBar};
pub use menu::{Menu, MenuBar, MenuItem};
pub(crate) use overlay::key_surface;
pub use overlay::{
    show_modal_overlay, show_overlay, AnchorLost, Dismissal, Edge, FocusOnClose, ModalOverlay,
    OverlayHandle, OverlayPlacement, Popover, POPOVER_GAP,
};
pub use presentation::Animation;
pub(crate) use primitives::{can_adjust, push_a11y_range, push_adjustable};
pub use primitives::{PathBuilder, Shape};
pub use split::{Pane, SplitDividers, SplitStrings, SplitView};
pub use text::Text;
pub use value::{IntoReactive, Reactive};
pub use web::{LogHandle, LogSender, LogView, WebView, WebViewHandle};
