//! Element behaviour the runtime manages itself: visibility (`.hidden`),
//! autofocus and focus handles, and the label text policies that change
//! measurement (`LineLimit`, `Truncation`).

use super::focus;
use super::{CoreInner, LKey, TextPolicy};
use crate::protocol::{Prop, WidgetId};
use crate::reactive::effect;
use crate::view::{Interaction, Reactive};
use std::cell::RefCell;
use std::rc::Rc;

/// Wire an element's [`Interaction`] to its node. `fresh` is true for a new
/// mount and false when the reconciler reuses the node, which keeps it from
/// re-requesting autofocus.
pub(super) fn attach(
    rc: &Rc<RefCell<CoreInner>>,
    key: LKey,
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

/// Show or hide a node. A hidden node gets `display: none`, so it and its
/// subtree take no layout space; the layout pass emits `Prop::Hidden` for
/// the native widgets this hides and stops sending them frames.
fn set_hidden(rc: &Rc<RefCell<CoreInner>>, key: LKey, hidden: bool) {
    let mut inner = rc.borrow_mut();
    let CoreInner {
        nodes,
        taffy,
        layout_dirty,
        ..
    } = &mut *inner;
    let Some(node) = nodes.get_mut(key) else {
        return; // unmounted; the effect is about to be disposed
    };
    if node.hidden == hidden {
        return;
    }
    node.hidden = hidden;
    let mut style = taffy.style(node.taffy).expect("taffy style").clone();
    style.display = display_for(hidden);
    taffy.set_style(node.taffy, style).expect("taffy set_style");
    *layout_dirty = true;
}

/// The taffy display mode of a node (every element is a flex container).
pub(super) fn display_for(hidden: bool) -> taffy::Display {
    if hidden {
        taffy::Display::None
    } else {
        taffy::Display::Flex
    }
}

/// Record a `LineLimit` or `Truncation` for the measure pass. Returns
/// whether the label's measurement changed.
pub(super) fn update_text_policy(inner: &mut CoreInner, key: LKey, prop: &Prop) -> bool {
    let taffy_node = inner.nodes[key].taffy;
    let mut policy = inner
        .text_policies
        .get(&taffy_node)
        .copied()
        .unwrap_or_default();
    match prop {
        Prop::LineLimit(lines) => policy.line_limit = *lines,
        Prop::Truncation(truncation) => policy.truncation = *truncation,
        _ => return false,
    }
    let previous = if policy == TextPolicy::default() {
        inner.text_policies.remove(&taffy_node)
    } else {
        inner.text_policies.insert(taffy_node, policy)
    };
    previous.unwrap_or_default() != policy
}
