//! `ControlSizeScope`: an inherited control size.

use crate::protocol::{ControlSize, Prop};
use crate::reactive::{provide_context, use_context};
use crate::view::{ElementKind, KeyedDriver, KeyedView, ScopedView, View, ViewNode};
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
/// with [`use_control_size`].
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
    /// The `content` slot.
    pub content: View,
}

impl ControlSizeScope {
    /// Give the controls in `content` the size `size`.
    pub fn new(size: ControlSize, content: impl Into<View>) -> Self {
        Self {
            size,
            content: content.into(),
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
        let content = inherit(content, size);
        View {
            node: ViewNode::Scoped(ScopedView {
                build: Box::new(move || {
                    provide_context(InheritedControlSize(size));
                    content
                }),
                scope: None,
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
        ViewNode::Keyed(kv) => ViewNode::Keyed(KeyedView {
            driver: Rc::new(RefCell::new(Inheriting {
                inner: kv.driver,
                size,
            })),
        }),
    };
    View { node }
}

/// A keyed list whose rows inherit a control size.
struct Inheriting {
    inner: Rc<RefCell<dyn KeyedDriver>>,
    size: ControlSize,
}

impl KeyedDriver for Inheriting {
    fn plan(&mut self) -> Vec<(Option<usize>, View)> {
        let size = self.size;
        self.inner
            .borrow_mut()
            .plan()
            .into_iter()
            .map(|(from, view)| (from, inherit(view, size)))
            .collect()
    }
}
