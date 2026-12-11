//! Document order of native widgets: where a new widget goes among its
//! native siblings (`Create`'s `before`), and the `Reorder` mutations that
//! keep native sibling order equal to document order after a keyed reorder.

use super::{CoreInner, LKey, LNode, UiCore};
use crate::protocol::{Mutation, NativeParent, WidgetId};
use slotmap::SlotMap;
use std::collections::HashMap;

/// The first native widget, in document order, of the subtree at `key`
/// (the node itself if it is native). Native widgets' own content lives in
/// another native parent, so the search never descends into it.
pub(super) fn first_widget(nodes: &SlotMap<LKey, LNode>, key: LKey) -> Option<WidgetId> {
    let node = &nodes[key];
    if node.widget.is_some() {
        return node.widget;
    }
    node.children
        .iter()
        .find_map(|&child| first_widget(nodes, child))
}

/// The top-level native widgets of the subtree at `key`, in document order:
/// the widgets that share the subtree's native parent.
fn widgets_in(nodes: &SlotMap<LKey, LNode>, key: LKey, out: &mut Vec<WidgetId>) {
    let node = &nodes[key];
    match node.widget {
        Some(id) => out.push(id),
        None => {
            for &child in &node.children {
                widgets_in(nodes, child, out);
            }
        }
    }
}

/// The native widget that follows the subtree at `key` in document order
/// within the same native parent, or `None` when the subtree is last there.
pub(super) fn next_widget_after(nodes: &SlotMap<LKey, LNode>, key: LKey) -> Option<WidgetId> {
    let mut current = key;
    loop {
        let parent = nodes[current].parent?;
        let siblings = &nodes[parent].children;
        // Fresh nodes are appended, so search from the end.
        let index = siblings
            .iter()
            .rposition(|&c| c == current)
            .expect("node is listed among its parent's children");
        if let Some(id) = siblings[index + 1..]
            .iter()
            .find_map(|&sibling| first_widget(nodes, sibling))
        {
            return Some(id);
        }
        // A native parent (Scroll, Surface) bounds its content's sibling
        // space; a virtual one is transparent.
        if nodes[parent].widget.is_some() {
            return None;
        }
        current = parent;
    }
}

/// Emit the `Reorder`s that move the native widgets of `host`'s children
/// from their old document order to the current one.
///
/// `old_index[i]` is the position that `host`'s child `i` had before the
/// reorder. Children on a longest increasing run of old positions stay put;
/// the others move, back to front, before the first widget of the child
/// that now follows them, so every anchor is already in its final place.
pub(super) fn emit_reorders(inner: &mut CoreInner, host: LKey, old_index: &[usize]) {
    let keep = longest_increasing(old_index);
    let nodes = &inner.nodes;
    let children = &nodes[host].children;
    debug_assert_eq!(children.len(), old_index.len());
    let mut anchor = next_widget_after(nodes, host);
    let mut moves = Vec::new();
    let mut widgets = Vec::new();
    for (i, &child) in children.iter().enumerate().rev() {
        widgets.clear();
        widgets_in(nodes, child, &mut widgets);
        if !keep[i] {
            for &id in &widgets {
                moves.push(Mutation::Reorder { id, before: anchor });
            }
        }
        if let Some(&first) = widgets.first() {
            anchor = Some(first);
        }
    }
    inner.mutations.extend(moves);
}

/// Marks the members of one longest strictly increasing subsequence.
fn longest_increasing(seq: &[usize]) -> Vec<bool> {
    // Patience sorting: `tails[k]` is the index in `seq` of the smallest
    // tail of an increasing run of length k + 1.
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; seq.len()];
    for (i, &value) in seq.iter().enumerate() {
        let k = tails.partition_point(|&t| seq[t] < value);
        prev[i] = k.checked_sub(1).map(|j| tails[j]);
        if k == tails.len() {
            tails.push(i);
        } else {
            tails[k] = i;
        }
    }
    let mut keep = vec![false; seq.len()];
    let mut cursor = tails.last().copied();
    while let Some(i) = cursor {
        keep[i] = true;
        cursor = prev[i];
    }
    keep
}

impl UiCore {
    /// The native widgets of every open window in document order, grouped
    /// by native parent (parents with no native children are left out).
    ///
    /// The contract requires native sibling order to equal this order after
    /// every batch; the headless backend asserts it, and native test drivers
    /// can compare their own trees against it.
    pub fn document_order(&self) -> Vec<(NativeParent, Vec<WidgetId>)> {
        fn walk(
            nodes: &SlotMap<LKey, LNode>,
            key: LKey,
            index: &mut HashMap<NativeParent, usize>,
            out: &mut Vec<(NativeParent, Vec<WidgetId>)>,
        ) {
            let node = &nodes[key];
            if let Some(id) = node.widget {
                let slot = *index.entry(node.native_parent).or_insert_with(|| {
                    out.push((node.native_parent, Vec::new()));
                    out.len() - 1
                });
                out[slot].1.push(id);
            }
            for &child in &node.children {
                walk(nodes, child, index, out);
            }
        }
        let inner = self.inner.borrow();
        let mut out = Vec::new();
        let mut index = HashMap::new();
        for window in inner.windows.iter().filter(|w| w.open) {
            walk(&inner.nodes, window.root, &mut index, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::longest_increasing;

    #[test]
    fn longest_increasing_marks_one_maximal_run() {
        assert_eq!(longest_increasing(&[]), Vec::<bool>::new());
        assert_eq!(longest_increasing(&[0, 1, 2]), vec![true; 3]);
        // Reversal keeps exactly one element.
        let keep = longest_increasing(&[2, 1, 0]);
        assert_eq!(keep.iter().filter(|k| **k).count(), 1);
        // Moving the last item to the front keeps the other two.
        assert_eq!(longest_increasing(&[2, 0, 1]), vec![false, true, true]);
        let seq = [3, 0, 4, 1, 5, 2];
        let keep = longest_increasing(&seq);
        let kept: Vec<usize> = seq
            .iter()
            .zip(&keep)
            .filter(|(_, k)| **k)
            .map(|(v, _)| *v)
            .collect();
        assert_eq!(kept.len(), 3);
        assert!(kept.windows(2).all(|w| w[0] < w[1]));
    }
}
