//! Element behaviour the builder layer manages itself: visibility
//! (`.hidden`), autofocus, focus handles, and spacing set with theme
//! tokens.

use super::focus;
use super::tree::NodeId;
use super::CoreInner;
use crate::protocol::WidgetId;
use crate::reactive::effect;
use crate::style::Style;
use crate::view::ElementKind;
use crate::view::{Interaction, Reactive};
use std::cell::RefCell;
use std::rc::Rc;

/// Wire an element's [`Interaction`] to its node. `fresh` is true for a new
/// mount and false when the reconciler reuses the node, which keeps it from
/// re-requesting autofocus.
pub(super) fn attach(
    rc: &Rc<RefCell<CoreInner>>,
    key: NodeId,
    widget: Option<WidgetId>,
    interaction: Interaction,
    fresh: bool,
) {
    let Interaction {
        hidden,
        autofocus,
        focus_handle,
    } = interaction;
    match hidden {
        // A reused node may have been hidden by its previous element.
        None => set_hidden(rc, key, false),
        Some(Reactive::Static(value)) => set_hidden(rc, key, value),
        Some(Reactive::Dynamic(f)) => {
            let rc = rc.clone();
            effect(move || {
                let value = f();
                set_hidden(&rc, key, value);
            });
        }
    }
    if let Some(id) = widget {
        focus::bind(rc, id, focus_handle);
        if autofocus && fresh {
            focus::request_focus(rc, id);
        }
    }
}

/// Show or hide a node (see `Tree::set_hidden`).
fn set_hidden(rc: &Rc<RefCell<CoreInner>>, node: NodeId, hidden: bool) {
    let mut inner = rc.borrow_mut();
    let Ok(key) = inner.tree.key(node) else {
        return; // unmounted; the effect is about to be disposed
    };
    inner.tree.set_hidden(key, hidden);
}

/// Resolve the theme-token spacing in `style` (`.gap(Space::Control)`)
/// for the node just created or reused with it. The nearest theme is looked
/// up here, at mount, so a `ThemeScope` around the node applies; an effect
/// re-resolves when that theme changes, which patches the node's layout
/// style and so moves frames without touching widgets. A style without
/// tokens costs nothing.
pub(super) fn attach_style_tokens(
    rc: &Rc<RefCell<CoreInner>>,
    node: NodeId,
    kind: ElementKind,
    style: &Style,
) {
    if !style.has_tokens() {
        return;
    }
    let theme = crate::theme::use_theme();
    let base = style.clone();
    let rc = rc.clone();
    effect(move || {
        let resolved = theme.with(|t| base.resolved(t));
        let mut inner = rc.borrow_mut();
        let Ok(key) = inner.tree.key(node) else {
            return; // unmounted; the effect is about to be disposed
        };
        inner.tree.set_style(key, kind, &resolved);
    });
}
