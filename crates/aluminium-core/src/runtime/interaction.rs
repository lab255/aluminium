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
use crate::view::{Interaction, Reactive, Restyle};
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
        // Taken by `attach_style_tokens`.
        restyle: _,
        shown_width,
        // The mount's and the reconciler's.
        client: _,
    } = interaction;
    {
        // A reused node may have published to its previous element's.
        let mut inner = rc.borrow_mut();
        crate::steps::count(inner.shown_widths.len());
        inner.shown_widths.retain(|(node, _)| *node != key);
        inner.shown_widths.extend(shown_width.map(|w| (key, w)));
        if shown_width.is_some() {
            inner.widths_settled_at = None;
        }
    }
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
/// style and so moves frames without touching widgets. A `restyle` (see
/// [`Interaction::restyle`]) runs in the same effect, after the tokens. A
/// style without tokens or restyle costs nothing.
pub(super) fn attach_style_tokens(
    rc: &Rc<RefCell<CoreInner>>,
    node: NodeId,
    kind: ElementKind,
    style: &Style,
    restyle: Option<Restyle>,
) {
    if !style.has_tokens() && restyle.is_none() {
        return;
    }
    let theme = style.has_tokens().then(crate::theme::use_theme);
    let base = style.clone();
    let rc = rc.clone();
    effect(move || {
        let mut resolved = match &theme {
            Some(theme) => theme.with(|t| base.resolved(t)),
            None => base.clone(),
        };
        if let Some(restyle) = &restyle {
            restyle(&mut resolved);
        }
        let mut inner = rc.borrow_mut();
        let Ok(key) = inner.tree.key(node) else {
            return; // unmounted; the effect is about to be disposed
        };
        inner.tree.set_style(key, kind, &resolved);
    });
}
