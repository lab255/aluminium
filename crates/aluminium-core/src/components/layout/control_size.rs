//! `ControlSizeScope`: an inherited control size.

use crate::protocol::{ControlSize, Prop};
use crate::reactive::{provide_context, use_context};
use crate::view::{
    ElementKind, KeyedDriver, KeyedView, Place, ScopedView, View, ViewKey, ViewNode, ViewShape,
};
use std::cell::RefCell;
use std::mem::discriminant;
use std::rc::Rc;

/// Every control inside `content` that does not set its own
/// `.control_size(..)` gets `size`: it is measured with the platform's
/// metrics for that size and drawn at it. The nearest scope wins, and a
/// control's own setting beats any scope. Content built later (a `Dyn`
/// rebuild, a keyed list's new rows) inherits it too.
///
/// A sidebar or a status bar uses [`ControlSize::Small`] on macOS
/// (`DESIGN_SYSTEM.md` §6.6). Components built inside can read the size
/// with [`use_control_size`] while building: in a `Dyn`, or in the
/// `build` function of [`ControlSizeScope::new_with`]. Content passed to
/// [`ControlSizeScope::new`] was built before the scope existed, so a
/// component that reads the size eagerly there sees the enclosing one; the
/// controls it made still inherit the scope's size.
///
/// To change the size of what is on screen, change `size` and keep the
/// scope: around the control of a form row, one that comes or goes makes
/// another control (`REACTIVITY.md`, "What is still mounted again").
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::layout::ControlSizeScope;
/// let sidebar: View = ControlSizeScope::new(
///     ControlSize::Small,
///     VStack::new().child(Button::new("New")).child(TextInput::new()),
/// )
/// .into();
/// ```
pub struct ControlSizeScope {
    /// The size the content's controls inherit.
    pub size: ControlSize,
    content: Content,
}

/// A scope's content: built already, or built inside the scope.
enum Content {
    Built(View),
    Build(Box<dyn FnOnce() -> View>),
}

impl ControlSizeScope {
    /// Give the controls in `content` the size `size`.
    pub fn new(size: ControlSize, content: impl Into<View>) -> Self {
        Self {
            size,
            content: Content::Built(content.into()),
        }
    }

    /// Like [`ControlSizeScope::new`], but `build` runs inside the scope,
    /// so a component built there reads `size` with [`use_control_size`].
    ///
    /// ```
    /// use aluminium_core::prelude::*;
    /// use aluminium_core::components::layout::{use_control_size, ControlSizeScope};
    /// let status_bar: View = ControlSizeScope::new_with(ControlSize::Small, || {
    ///     Text::new(format!("{:?}", use_control_size())) // "Small"
    /// })
    /// .into();
    /// ```
    pub fn new_with<V: Into<View>>(size: ControlSize, build: impl FnOnce() -> V + 'static) -> Self {
        Self {
            size,
            content: Content::Build(Box::new(move || build().into())),
        }
    }
}

/// The context value a [`ControlSizeScope`] provides.
#[derive(Clone, Copy)]
struct InheritedControlSize(ControlSize);

/// The control size of the nearest enclosing [`ControlSizeScope`], or
/// [`ControlSize::Regular`] outside any. Call it while building (a `Dyn`
/// builder, a component's build function).
pub fn use_control_size() -> ControlSize {
    use_context::<InheritedControlSize>().map_or(ControlSize::Regular, |s| s.0)
}

impl From<ControlSizeScope> for View {
    fn from(scope: ControlSizeScope) -> View {
        let ControlSizeScope { size, content } = scope;
        let mut content = match content {
            Content::Built(view) => Content::Built(inherit(view, size)),
            build => build,
        };
        // It mounts in its content's place, and takes that over: a key goes
        // around the content's own.
        let (inline, place, shape) = match &mut content {
            Content::Built(view) => {
                let place = Place::of_scope(None, view.place.take());
                (view.stands_for(), place, view.shape())
            }
            Content::Build(_) => (None, None, ViewShape::Unknown),
        };
        View {
            place,
            node: ViewNode::Scoped(ScopedView {
                shape,
                build: Box::new(move || {
                    provide_context(InheritedControlSize(size));
                    match content {
                        Content::Built(view) => view,
                        Content::Build(build) => inherit(build(), size),
                    }
                }),
                scope: None,
                control: None,
                inline,
            }),
        }
    }
}

/// Whether `kind` is a native control with a size class.
fn is_sized(kind: ElementKind) -> bool {
    matches!(
        kind,
        ElementKind::Button
            | ElementKind::TextInput
            | ElementKind::SecureInput
            | ElementKind::Checkbox
            | ElementKind::Slider
            | ElementKind::Select
            | ElementKind::Switch
            | ElementKind::RadioGroup
            | ElementKind::NumberInput
    )
}

/// Give every sized control in `view` that has no size of its own `size`,
/// now for the content that exists and at build time for the rest.
pub(crate) fn inherit(view: View, size: ControlSize) -> View {
    let place = view.place;
    let node = match view.node {
        ViewNode::Element(mut el) => {
            let own = discriminant(&Prop::ControlSize(size));
            let explicit = el.props.iter().any(|p| discriminant(p) == own)
                || el.dyn_props.iter().any(|d| d.kind() == own);
            if is_sized(el.kind) && !explicit {
                // What `.control_size(..)` does.
                el.style.control_size = size;
                el.push_static_prop(Prop::ControlSize(size));
            }
            el.children = std::mem::take(&mut el.children)
                .into_iter()
                .map(|child| inherit(child, size))
                .collect();
            ViewNode::Element(el)
        }
        ViewNode::Dyn(mut dv) => {
            let build = dv.builder;
            dv.builder = Rc::new(move || inherit(build(), size));
            ViewNode::Dyn(dv)
        }
        ViewNode::Scoped(mut sv) => {
            let build = sv.build;
            sv.build = Box::new(move || inherit(build(), size));
            ViewNode::Scoped(sv)
        }
        // A client node a composite adopts: the core sizes its controls
        // when placing it, unless the client sized them (or an inner scope
        // did).
        ViewNode::Adopt(mut adopt) => {
            use crate::view::AdoptDefault;
            let sized = adopt
                .defaults
                .iter()
                .any(|d| matches!(d, AdoptDefault::ControlSize(_)));
            if !sized {
                adopt.defaults.push(AdoptDefault::ControlSize(size));
            }
            ViewNode::Adopt(adopt)
        }
        ViewNode::Keyed(kv) => ViewNode::Keyed(KeyedView {
            driver: Rc::new(RefCell::new(Inheriting {
                inner: kv.driver,
                size,
            })),
        }),
    };
    View { node, place }
}

/// A keyed list whose rows inherit a control size.
struct Inheriting {
    inner: Rc<RefCell<dyn KeyedDriver>>,
    size: ControlSize,
}

impl KeyedDriver for Inheriting {
    fn plan(&mut self) -> Vec<(ViewKey, View)> {
        let size = self.size;
        self.inner
            .borrow_mut()
            .plan()
            .into_iter()
            .map(|(key, view)| (key, inherit(view, size)))
            .collect()
    }

    // Every method of the wrapped driver is forwarded, defaulted ones too:
    // a `list_keyed_with` list's rows stay layout-transparent boundaries.
    fn rows_are_boundaries(&self) -> bool {
        self.inner.borrow().rows_are_boundaries()
    }

    fn keys(&self) -> Rc<dyn std::any::Any> {
        self.inner.borrow().keys()
    }

    fn go_on_from(&mut self, keys: Rc<dyn std::any::Any>) {
        self.inner.borrow_mut().go_on_from(keys);
    }
}
