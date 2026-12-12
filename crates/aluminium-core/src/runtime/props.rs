//! Prop application for the builder layer: a reactive prop's new value goes
//! to the tree, which applies the unchanged-value cutoff, echo suppression
//! and IME holding (see `Tree::set_prop`).

use super::tree::NodeId;
use super::CoreInner;
use crate::protocol::Prop;
use std::cell::RefCell;
use std::rc::Rc;

/// Apply a (possibly reactive) prop change to a builder node.
pub(super) fn set_prop(rc: &Rc<RefCell<CoreInner>>, node: NodeId, prop: Prop) {
    let mut inner = rc.borrow_mut();
    let Ok(key) = inner.tree.key(node) else {
        return; // node unmounted; the effect will be disposed shortly
    };
    inner.tree.set_prop(key, prop);
}
