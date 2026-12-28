//! Document order of native widgets: where a new widget goes among its
//! native siblings (`Create`'s `before`), and the `Reorder` mutations that
//! keep native sibling order equal to document order after a keyed reorder.

use super::store::{LKey, Node, Tree};
use crate::protocol::{Mutation, WidgetId};
use slotmap::SlotMap;

/// The first native widget, in document order, of the subtree at `key`
/// (the node itself if it is native). Native widgets' own content lives in
/// another native parent, so the search never descends into it.
pub(crate) fn first_widget(nodes: &SlotMap<LKey, Node>, key: LKey) -> Option<WidgetId> {
    crate::steps::count(1);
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
pub(crate) fn widgets_in(nodes: &SlotMap<LKey, Node>, key: LKey, out: &mut Vec<WidgetId>) {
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

/// The index of the child `key` of `parent`: mostly where it was last seen.
fn index_of(nodes: &SlotMap<LKey, Node>, parent: LKey, key: LKey) -> usize {
    let children = &nodes[parent].children;
    let seen = nodes[key].index_seen;
    if children.get(seen) == Some(&key) {
        return seen;
    }
    let index = children.iter().rposition(|&c| c == key);
    let index = index.expect("node is listed among its parent's children");
    crate::steps::count(children.len() - index);
    index
}

/// The native widget that follows the subtree at `key` in document order
/// within the same native parent, or `None` when the subtree is last there.
pub(crate) fn next_widget_after(nodes: &SlotMap<LKey, Node>, key: LKey) -> Option<WidgetId> {
    let parent = nodes[key].parent?;
    let index = index_of(nodes, parent, key);
    first_widget_from(nodes, parent, index + 1)
}

/// The first native widget at or behind child `index` of `parent` among the
/// widgets that share the native parent of `parent`'s children, or `None`
/// at the end of that. Every `before` a backend gets comes from here: a
/// widget anywhere else is none it can place another before.
fn first_widget_from(nodes: &SlotMap<LKey, Node>, parent: LKey, index: usize) -> Option<WidgetId> {
    let node = &nodes[parent];
    let is_native = node.widget.is_some();
    // Each child of a split view is a pane of its own: no siblings.
    if is_native && node.kind == crate::view::ElementKind::SplitView {
        return None;
    }
    let behind = node.children[index..]
        .iter()
        .find_map(|&child| first_widget(nodes, child));
    // A native parent (Scroll, Surface) bounds its content's sibling space;
    // a virtual one is transparent, and so is what is behind it.
    if behind.is_some() || is_native {
        return behind;
    }
    next_widget_after(nodes, parent)
}

/// Emit the `Reorder`s that move the native widgets of `host`'s children
/// from their old document order to the current one.
///
/// `old_index[i]` is the position that `host`'s child `i` had before the
/// reorder. Children on a longest increasing run of old positions stay put;
/// the others move, back to front, before the first widget of the child
/// that now follows them, so every anchor is already in its final place.
pub(crate) fn emit_reorders(inner: &mut Tree, host: LKey, old_index: &[usize]) {
    let keep = longest_increasing(old_index);
    let nodes = &inner.nodes;
    let children = &nodes[host].children;
    debug_assert_eq!(children.len(), old_index.len());
    // Behind the last child, which for a native host is the end of its
    // content and not what is behind the host.
    let mut anchor = first_widget_from(nodes, host, children.len());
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
