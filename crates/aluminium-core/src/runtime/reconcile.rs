//! Reconciliation: patch live subtrees against freshly built views.

use super::interaction;
use super::matching::{self, Item};
use super::mount::{
    host_role, in_view_scope, key_of, mount_view, mount_view_at, note_inline, note_place,
    remove_node, spawn_dyn_effect, spawn_keyed_effect, surface_props, unmount_tail,
};
use super::props::set_prop;
use super::tree::store::{is_editable, prop_default};
use super::tree::NodeId;
use super::{CoreInner, HostRole};
use crate::protocol::Prop;
use crate::reactive::effect;
use crate::style::Style;
use crate::view::{
    Element, ElementKind, ScopedView, StandsFor, View, ViewKey, ViewNode, ViewShape as Shape,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

thread_local! {
    /// The text a reused editor shows, while its new reactive props are
    /// first evaluated.
    static REUSED_TEXT: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// While a rebuild that reuses a text editor first evaluates the new
/// element's reactive props: the text the editor shows. A control that
/// keeps its own text state (a search field with no app binding) seeds it
/// from this, so the query lives as long as the editor rather than the
/// build. `None` anywhere else, and for a fresh mount.
pub(crate) fn reused_editor_text() -> Option<String> {
    REUSED_TEXT.with(|slot| slot.borrow().clone())
}

/// Makes a reused editor's text current (see [`reused_editor_text`]) and
/// puts the previous value back when dropped, on return and on unwind.
struct ReusedText(Option<String>);

impl ReusedText {
    fn enter(text: Option<String>) -> Self {
        ReusedText(REUSED_TEXT.with(|slot| slot.replace(text)))
    }
}

impl Drop for ReusedText {
    fn drop(&mut self) {
        let previous = self.0.take();
        let _ = REUSED_TEXT.try_with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = previous;
            }
        });
    }
}

/// Reconcile the children of `host` against freshly built views. A view
/// that takes over a child (see [`matching`]) patches it in place: same
/// taffy node, same native widget, style, props and handlers updated, its
/// children reconciled in turn. One that finds none, or whose child cannot
/// be patched, is mounted fresh, by itself, and a child no view takes is
/// unmounted.
///
/// Each view is patched or mounted, and what it holds is built, after all
/// the views before it. So the matching goes by what a view says of itself;
/// one whose scope has yet to build its content may tell only then which of
/// the client's nodes it stands for, and claims its child then.
pub(super) fn reconcile_children(rc: &Rc<RefCell<CoreInner>>, host: NodeId, views: Vec<View>) {
    if rc.borrow().tree.kind(host) == Some(ElementKind::SplitView) {
        return reconcile_panes(rc, host, views);
    }
    let children = as_they_are(&rc.borrow(), host, &views);
    if let Some(children) = children {
        return patch_in_place(rc, host, &children, views);
    }
    let mut old = OldChildren::new(&rc.borrow(), host);
    let mut claims = old.claims(views.iter());
    if old.told {
        // Before anything is patched. A view may tell only when it is built
        // which child is its own, or an element that is patched meanwhile
        // take a client's node: then it is at the end.
        let mut stay = vec![false; old.children.len()];
        claims
            .iter()
            .flatten()
            .for_each(|claim| stay[*claim] = true);
        old.unmount_except(rc, host, &stay, true);
    }
    // The children that stay, in their new order: moved once, together,
    // before anything is mounted among them.
    arrange(rc, host, &old.children, &claims);

    // Everything before a view is in its place when its turn comes. A client
    // node removed meanwhile mounts nothing, and leaves no gap.
    let mut placed = Placed { last: None };
    // Whether the children may be in another order than `arrange` expected.
    let mut moved = false;
    // Whether a view took another child than it was to have, so that the
    // claims of those behind it may not be the best, or not free.
    let mut stale = false;
    let mut views = VecDeque::from(views);
    let mut turn = 0;
    while let Some(view) = views.pop_front() {
        let mut expected = claims[turn];
        let known = view.stands_for().is_some();
        let built_now = !known && !old.told && tells_late(&view);
        let (view, late, within) = match built_now {
            true => built(view),
            false => (view, None, Vec::new()),
        };
        let mut claim = match late {
            Some(found) if !known => old.claim_client(found.id()),
            _ if view.place.is_none() && !within.is_empty() => old.claim_within(&within),
            _ => {
                // A child with a key in its scopes is only for a view that
                // has it too.
                let keyed = |claim: Option<usize>| {
                    let has_key = |index: usize| !old.items[index].within.is_empty();
                    built_now && within.is_empty() && claim.is_some_and(has_key)
                };
                let free = expected.is_some_and(|index| !old.taken[index]);
                if keyed(expected) || (stale && !free) {
                    let left = std::iter::once(&view).chain(&views);
                    claims.splice(turn.., old.claims(left));
                    stale = false;
                    expected = claims[turn];
                }
                match keyed(expected) {
                    true => None,
                    false => expected,
                }
            }
        };
        turn += 1;
        let mut unplaced = None;
        if let Some(index) = claim {
            old.taken[index] = true;
            let node = old.children[index];
            match try_patch(rc, node, view) {
                Ok(()) => placed.keep(rc, host, node, moved || claim != expected),
                Err(view) => {
                    if !known && late.is_none() && view.stands_for().is_some() {
                        // It told only now, and has no child here.
                        old.taken[index] = false;
                        claim = None;
                    } else {
                        drop_child(rc, host, node);
                        super::context::release_parked(rc);
                    }
                    unplaced = Some(*view);
                }
            }
        } else {
            unplaced = Some(view);
        }
        if claim != expected {
            // The child it was to have is free for the views after it, and
            // the one it took is not.
            (stale, moved) = (true, true);
        }
        if let Some(view) = unplaced {
            let at = placed.end(&rc.borrow(), host);
            if let Some(node) = mount_view_at(rc, view, host, Some(at)) {
                placed.last = Some((node, at));
            }
        }
    }
    let none = vec![false; old.children.len()];
    old.unmount_except(rc, host, &none, false);
}

/// The children of `host` if `views` plainly take them over one by one: the
/// matching would find the same, only slower. It is what most rebuilds of
/// most elements are.
fn as_they_are(inner: &CoreInner, host: NodeId, views: &[View]) -> Option<Vec<NodeId>> {
    let host = inner.tree.key(host).ok()?;
    let children = &inner.tree.nodes[host].children;
    if children.len() != views.len() {
        return None;
    }
    let plain = |view: &View| {
        let whole = matches!(
            view.node,
            ViewNode::Element(_) | ViewNode::Dyn(_) | ViewNode::Keyed(_)
        );
        whole && view.place.is_none() && view.stands_for().is_none()
    };
    let children = children.iter().zip(views).map(|(child, view)| {
        let item = inner.item(inner.tree.nodes[*child].id);
        let known = item.place.is_some() || item.client.is_some() || !item.within.is_empty();
        let same = !known && view.shape().fits(item.shape);
        (plain(view) && same).then(|| inner.tree.nodes[*child].id)
    });
    children.collect()
}

/// Patch each of `children` with its view, or mount the view in its place.
fn patch_in_place(
    rc: &Rc<RefCell<CoreInner>>,
    host: NodeId,
    children: &[NodeId],
    views: Vec<View>,
) {
    let mut placed = Placed { last: None };
    for (index, (node, view)) in children.iter().zip(views).enumerate() {
        let same = {
            let inner = rc.borrow();
            key_of(&view).as_ref() == inner.places.get(node).and_then(|place| place.app_key())
        };
        let patched = match same {
            true => try_patch(rc, *node, view),
            false => Err(Box::new(view)),
        };
        let Err(view) = patched else {
            placed.last = Some((*node, index));
            continue;
        };
        drop_child(rc, host, *node);
        super::context::release_parked(rc);
        let at = placed.end(&rc.borrow(), host);
        if let Some(node) = mount_view_at(rc, *view, host, Some(at)) {
            placed.last = Some((node, at));
        }
    }
}

/// Reconcile the panes of a split view. They are fixed for its widget, so
/// position is all there is, and a pane with another key is another one.
/// The client's nodes only trade places: at the first mismatch with those
/// the rest are mounted fresh.
fn reconcile_panes(rc: &Rc<RefCell<CoreInner>>, host: NodeId, views: Vec<View>) {
    move_adopted_into_place(rc, host, &views);
    let old: Vec<NodeId> = rc.borrow().tree.children(host);
    if old.len() == views.len() && views.iter().all(|view| view.stands_for().is_none()) {
        return patch_in_place(rc, host, &old, views);
    }
    let new_len = views.len();
    let mut fell_back = false;
    for (idx, view) in views.into_iter().enumerate() {
        if fell_back || idx >= old.len() {
            mount_view(rc, view, host);
        } else if let Err(view) = try_patch(rc, old[idx], view) {
            unmount_tail(rc, host, idx);
            fell_back = true;
            mount_view(rc, *view, host);
        }
    }
    if !fell_back {
        unmount_tail(rc, host, new_len);
    }
}

/// Attempt to reuse the existing node `key` for `view`. Returns the view
/// back on a structural mismatch so the caller can mount it fresh.
///
/// A view that stands for one of an ops client's nodes takes over only what
/// stood for the same one. The lists match those by identity; a scope may
/// tell only here, once it has built its content.
///
/// Nor does a view with a key in its scopes, or without, take over what had
/// another there.
fn try_patch(rc: &Rc<RefCell<CoreInner>>, key: NodeId, view: View) -> Result<(), Box<View>> {
    try_patch_within(rc, key, view, 0)
}

/// [`try_patch`] in the scopes of a view, of whose keys the first `seen` are
/// those of the mounted child.
fn try_patch_within(
    rc: &Rc<RefCell<CoreInner>>,
    key: NodeId,
    mut view: View,
    seen: usize,
) -> Result<(), Box<View>> {
    let stands_for = view.stands_for();
    if let Some(found) = stands_for {
        // Of composites one in the other, each with this view as its root,
        // a scope between them may show an inner one here.
        let same = match found {
            StandsFor::Adopted(id) => id == key,
            StandsFor::Inline(id) => {
                let inner = rc.borrow();
                inner.shown_identity(key) == Some(id) || inner.composite.is_root_of(key, id)
            }
        };
        if !same {
            return Err(Box::new(view));
        }
    }
    let scope = matches!(view.node, ViewNode::Scoped(_));
    if !scope && rc.borrow().within.get(&key).map_or(0, Vec::len) != seen {
        return Err(Box::new(view));
    }
    let roots = view.roots();
    let place = view.place.take();
    if let Err(mut view) = patch(rc, key, view, seen) {
        view.place = place;
        return Err(view);
    }
    // As a mount does (`mount_view_at`).
    note_inline(rc, key, stands_for);
    note_place(rc, key, place);
    if !scope {
        super::tree::composite::host::lay_client_style(rc, roots.ids());
        rc.borrow_mut().note_roots(key, roots.ids());
    }
    Ok(())
}

fn patch(
    rc: &Rc<RefCell<CoreInner>>,
    key: NodeId,
    view: View,
    seen: usize,
) -> Result<(), Box<View>> {
    let (kind, role) = {
        let inner = rc.borrow();
        (inner.tree.kind(key), host_role(&inner, key))
    };
    let Some(kind) = kind else {
        return Err(Box::new(view));
    };
    match view.node {
        ViewNode::Element(el) if role == HostRole::None && el.kind == kind => {
            patch_element(rc, key, *el).map_err(|el| {
                Box::new(View {
                    place: None,
                    node: ViewNode::Element(el),
                })
            })
        }
        ViewNode::Dyn(dv) if role == HostRole::Dyn => {
            // Reuse the host container. The new builder's effect disposes
            // whatever remains of the old subtree scope and reconciles the
            // host's existing children on its first run, so reuse cascades
            // through nested Dyns.
            patch_style(rc, key, ElementKind::Column, &dv.style);
            super::mount::set_transparent(rc, key, dv.transparent);
            spawn_dyn_effect(rc, key, dv.builder);
            Ok(())
        }
        ViewNode::Scoped(sv) => {
            let inline = sv.inline;
            // Patch the child in place, inside the view's scope. If it
            // cannot be reused, hand it back still bound to that scope so
            // the fresh mount happens inside it too.
            let (scope, result) = in_view_scope(sv, |child| {
                let Some(own) = key_of(&child) else {
                    return try_patch_within(rc, key, child, seen);
                };
                let inner = rc.borrow();
                let same = inner.within.get(&key).and_then(|keys| keys.get(seen)) == Some(&own);
                drop(inner);
                match same {
                    true => try_patch_within(rc, key, child, seen + 1),
                    false => Err(Box::new(child)),
                }
            });
            result.map_err(|child| {
                // Whose it is, now that it is built (as in `built`).
                let inline = match child.stands_for() {
                    found @ Some(StandsFor::Adopted(_)) => found,
                    found => inline.or(found),
                };
                Box::new(View {
                    place: None,
                    node: ViewNode::Scoped(ScopedView {
                        shape: child.shape(),
                        build: Box::new(move || *child),
                        scope: Some(scope),
                        control: None,
                        inline,
                    }),
                })
            })
        }
        ViewNode::Keyed(kv) if role == HostRole::Keyed => {
            spawn_keyed_effect(rc, key, kv.driver);
            Ok(())
        }
        // A client node a composite adopted, still in its place.
        ViewNode::Adopt(adopt) if adopt.id == key => {
            super::tree::composite::host::adopt_defaults(rc, &adopt);
            Ok(())
        }
        node => Err(Box::new(View { place: None, node })),
    }
}

/// A scoped view built, inside its scope, with the client's node it turned
/// out to stand for and the keys in its scopes (`CoreInner::within`). The
/// others already say (`View::stands_for`).
fn built(view: View) -> (View, Option<StandsFor>, Vec<ViewKey>) {
    let known = view.stands_for();
    let View { node, place } = view;
    let ViewNode::Scoped(sv) = node else {
        return (View { node, place }, known, Vec::new());
    };
    let (control, known) = (sv.control, sv.inline);
    let (scope, (child, found, within)) = in_view_scope(sv, |child| {
        let key = key_of(&child);
        let (child, found, mut within) = built(child);
        within.splice(..0, key);
        (child, found, within)
    });
    let inline = match found {
        Some(StandsFor::Adopted(_)) => found,
        _ => known.or(found),
    };
    let node = ViewNode::Scoped(ScopedView {
        shape: child.shape(),
        build: Box::new(move || child),
        scope: Some(scope),
        control,
        inline,
    });
    (View { node, place }, inline, within)
}

/// Move the client's nodes that the split view `host` already shows to the
/// panes their views are in now.
fn move_adopted_into_place(rc: &Rc<RefCell<CoreInner>>, host: NodeId, views: &[View]) {
    let mut inner = rc.borrow_mut();
    let Ok(host_key) = inner.tree.key(host) else {
        return;
    };
    for (to, view) in views.iter().enumerate() {
        let ViewNode::Adopt(adopt) = &view.node else {
            continue;
        };
        let Ok(key) = inner.tree.key(adopt.id) else {
            continue;
        };
        let children = &inner.tree.nodes[host_key].children;
        let Some(from) = children.iter().position(|c| *c == key) else {
            continue;
        };
        if from != to && to < inner.tree.content_len(host_key) {
            inner.tree.move_child(host_key, from, to);
        }
    }
}

/// The children of a list being reconciled, as they were before.
struct OldChildren {
    children: Vec<NodeId>,
    items: Vec<Item>,
    /// Those a view has taken, and those that are gone.
    taken: Vec<bool>,
    /// Whether every view tells before it is built which of them is its own:
    /// none stands for a client's node or has a key inside a scope.
    told: bool,
    /// The others, by the client's node they stand for and by the keys in
    /// their scopes.
    clients: HashMap<NodeId, VecDeque<usize>>,
    within: HashMap<Vec<ViewKey>, VecDeque<usize>>,
}

impl OldChildren {
    fn new(inner: &CoreInner, host: NodeId) -> Self {
        let children = inner.tree.children(host);
        let items: Vec<Item> = children.iter().map(|id| inner.item(*id)).collect();
        let mut clients: HashMap<_, VecDeque<_>> = HashMap::new();
        let mut within: HashMap<_, VecDeque<_>> = HashMap::new();
        for (index, item) in items.iter().enumerate() {
            if let Some(id) = item.client {
                clients.entry(id).or_default().push_back(index);
            }
            if !item.within.is_empty() {
                let keys = item.within.clone();
                within.entry(keys).or_default().push_back(index);
            }
        }
        Self {
            taken: vec![false; children.len()],
            told: clients.is_empty() && within.is_empty(),
            children,
            items,
            clients,
            within,
        }
    }

    /// The child each of `views` is to take over, of those that are left.
    fn claims<'a>(&self, views: impl Iterator<Item = &'a View>) -> Vec<Option<usize>> {
        let left = (0..self.items.len()).filter(|index| !self.taken[*index]);
        let (indices, items): (Vec<usize>, Vec<&Item>) =
            left.map(|index| (index, &self.items[index])).unzip();
        let views: Vec<Item> = views.map(item_of).collect();
        let views: Vec<&Item> = views.iter().collect();
        let claims = matching::claims(&items, &views);
        let child = |claim: Option<usize>| claim.map(|index| indices[index]);
        claims.into_iter().map(child).collect()
    }

    /// The first child left that stands for the client's node `identity`.
    fn claim_client(&mut self, identity: NodeId) -> Option<usize> {
        first_left(self.clients.get_mut(&identity)?, &self.taken)
    }

    /// The first child left with the keys `within` its scopes, and no key of
    /// its own.
    fn claim_within(&mut self, within: &[ViewKey]) -> Option<usize> {
        first_left(self.within.get_mut(within)?, &self.taken)
    }

    /// Unmount the children that are left, but for those that `stay`. The
    /// list is `untouched` while it has these children only.
    fn unmount_except(
        &mut self,
        rc: &Rc<RefCell<CoreInner>>,
        host: NodeId,
        stay: &[bool],
        untouched: bool,
    ) {
        let gone = |old: &Self, index: usize| !old.taken[index] && !stay[index];
        let count = self.children.len();
        let Some(first) = (0..count).find(|index| gone(self, *index)) else {
            return;
        };
        if untouched && !stay[first..].contains(&true) {
            // The end of the list, at once.
            self.taken[first..].fill(true);
            return unmount_tail(rc, host, first);
        }
        for index in first..count {
            if gone(self, index) {
                self.taken[index] = true;
                drop_child(rc, host, self.children[index]);
            }
        }
        super::context::release_parked(rc);
    }
}

/// The first of `indices` that is not `taken`; those before it are dropped.
fn first_left(indices: &mut VecDeque<usize>, taken: &[bool]) -> Option<usize> {
    while indices.front().is_some_and(|index| taken[*index]) {
        indices.pop_front();
    }
    indices.front().copied()
}

/// What tells `view` from its siblings.
fn item_of(view: &View) -> Item {
    Item {
        place: view.place.clone(),
        client: view.stands_for().map(StandsFor::id),
        shape: view.shape(),
        within: Vec::new(),
    }
}

impl CoreInner {
    /// The client's node a mounted child stands for (see `View::stands_for`).
    fn shown_identity(&self, node: NodeId) -> Option<NodeId> {
        match node.0 < NodeId::RESERVED {
            true => Some(node),
            false => self.composite.inlined.get(&node).copied(),
        }
    }

    /// What tells the mounted child `node` from its siblings.
    fn item(&self, node: NodeId) -> Item {
        Item {
            place: self.places.get(&node).cloned(),
            client: self.shown_identity(node),
            shape: match (self.controls.get(&node), host_role(self, node)) {
                (Some(kind), _) => Shape::Control(*kind),
                (None, HostRole::Dyn) => Shape::Dyn,
                (None, HostRole::Keyed) => Shape::Keyed,
                (None, _) => match self.tree.kind(node) {
                    Some(kind) => Shape::Element(kind),
                    None => Shape::Unknown,
                },
            },
            within: self.within.get(&node).cloned().unwrap_or_default(),
        }
    }
}

/// Whether only building `view` tells which of the client's nodes it stands
/// for, or which key the view in it has, if any.
fn tells_late(view: &View) -> bool {
    matches!(&view.node, ViewNode::Scoped(sv) if sv.inline.is_none() && sv.control.is_none())
}

/// Put the old `children` of `host` that are still there in the order of the
/// views that take them. A child no view has claimed yet stays behind the
/// one it followed.
fn arrange(
    rc: &Rc<RefCell<CoreInner>>,
    host: NodeId,
    children: &[NodeId],
    claims: &[Option<usize>],
) {
    let placed = claims.iter().flatten().copied();
    if placed.clone().is_sorted() {
        return;
    }
    let placed: Vec<NodeId> = placed.map(|index| children[index]).collect();
    // What no view has claimed, by the child it follows.
    let staying: HashSet<NodeId> = placed.iter().copied().collect();
    let mut behind: HashMap<Option<NodeId>, Vec<NodeId>> = HashMap::new();
    let mut before = None;
    for &id in children {
        match staying.contains(&id) {
            true => before = Some(id),
            false => behind.entry(before).or_default().push(id),
        }
    }
    let mut order = behind.remove(&None).unwrap_or_default();
    for id in placed {
        order.push(id);
        order.extend(behind.remove(&Some(id)).unwrap_or_default());
    }
    let mut inner = rc.borrow_mut();
    let tree = &mut inner.tree;
    let Ok(host_key) = tree.key(host) else {
        return;
    };
    // Where each was among those that are still there.
    let is_there = |id: &NodeId| {
        let key = tree.key(*id).ok()?;
        (tree.nodes[key].parent == Some(host_key)).then_some(key)
    };
    let there = children.iter().filter(|id| is_there(id).is_some());
    let index: HashMap<NodeId, usize> = there.copied().zip(0..).collect();
    let (keys, from): (Vec<_>, Vec<_>) = order
        .into_iter()
        .filter_map(|id| Some((is_there(&id)?, index[&id])))
        .unzip();
    tree.reorder_children(host_key, keys, &from);
}

/// The children of a list that are in their place already, in order.
struct Placed {
    /// The last of them, and its index when it was placed: children before
    /// it may have gone since.
    last: Option<(NodeId, usize)>,
}

impl Placed {
    /// The index after the last of them.
    fn end(&self, inner: &CoreInner, host: NodeId) -> usize {
        let tree = &inner.tree;
        let (Some((last, at)), Ok(host)) = (self.last, tree.key(host)) else {
            return 0;
        };
        let children = &tree.nodes[host].children;
        let before = &children[..children.len().min(at + 1)];
        let last = before.iter().rposition(|c| tree.nodes[*c].id == last);
        last.map_or(at.min(before.len()), |at| at + 1)
    }

    /// Add `node`, a reused child. It is next, or behind children no view
    /// claims; one that was not expected there (`late`, or another view was
    /// to have it) is moved.
    fn keep(&mut self, rc: &Rc<RefCell<CoreInner>>, host: NodeId, node: NodeId, late: bool) {
        let mut inner = rc.borrow_mut();
        let end = self.end(&inner, host);
        let tree = &mut inner.tree;
        let (Ok(host), Ok(key)) = (tree.key(host), tree.key(node)) else {
            return; // removed while it was patched
        };
        let children = &tree.nodes[host].children;
        let ahead = children.iter().skip(end).position(|c| *c == key);
        if let Some(ahead) = ahead.filter(|ahead| *ahead == 0 || !late) {
            self.last = Some((node, end + ahead));
        } else if let Some(from) = children.iter().position(|c| *c == key) {
            // `end` counts a child that leaves its place before it.
            let to = end - usize::from(from < end);
            tree.move_child(host, from, to);
            self.last = Some((node, to));
        }
    }
}

/// Drop a child of `host` that no view reuses. As in `unmount_tail`, a
/// slotted node outlives its place, for as long as its owner does.
fn drop_child(rc: &Rc<RefCell<CoreInner>>, host: NodeId, id: NodeId) {
    let mut inner = rc.borrow_mut();
    let (Ok(host), Ok(key)) = (inner.tree.key(host), inner.tree.key(id)) else {
        return;
    };
    let node = &inner.tree.nodes[key];
    if node.parent != Some(host) {
        return; // a patched element took it meanwhile
    }
    let removed = if node.slot_owner.is_some() {
        let mut detached = inner.tree.detach(key);
        detached.orphans.push(id);
        detached
    } else {
        inner.tree.remove(key)
    };
    inner.forget(removed);
}

/// Patch an existing same-kind node from a freshly built element: style,
/// props (routed through the equality cutoff, so unchanged values are
/// free), event handlers, and children. Returns the element back if its
/// prop shape doesn't cover everything the node already has applied —
/// reuse would then freeze a prop the new element never sets (e.g. a
/// conditional `.bold()` that is gone this time), so the caller remounts.
fn patch_element(
    rc: &Rc<RefCell<CoreInner>>,
    key: NodeId,
    mut el: Element,
) -> Result<(), Box<Element>> {
    patch_style(rc, key, el.kind, &el.style);
    super::mount::set_transparent(rc, key, el.transparent);
    patch_measure_policy(rc, key, el.reserve_bold, el.min_lines);
    let widget = rc.borrow().tree.widget(key);
    if let Some(id) = widget {
        let implicit_focusable = surface_props(&mut el);
        // Decide reuse before touching the widget: the prop kinds this build
        // supplies, static and reactive (each reactive prop declares its
        // kind), must cover everything the node already has applied.
        // Nothing is bound or sent to a widget that is about to be replaced.
        let mut seen: Vec<std::mem::Discriminant<Prop>> = el
            .props
            .iter()
            .map(std::mem::discriminant)
            .chain(el.dyn_props.iter().map(|d| d.kind()))
            .collect();
        // A prop this build leaves unset is set to its default, if it has
        // one, so that a label or a tooltip can come and go.
        let defaults: Vec<Prop> = {
            let inner = rc.borrow();
            let missing = inner
                .tree
                .own_props(key)
                .filter(|p| !seen.contains(&std::mem::discriminant(*p)));
            // But an editor of an app that loses its name is another one: what
            // the user typed into the one before is not in it.
            let renamed = |p: &&Prop| {
                matches!(p, Prop::AccessibilityLabel(name) if !name.is_empty())
                    && is_editable(el.kind)
                    && el.interaction.client.is_none()
            };
            let missing = missing.filter(|p| !renamed(p));
            missing.filter_map(prop_default).collect()
        };
        seen.extend(defaults.iter().map(std::mem::discriminant));
        let stale = {
            let inner = rc.borrow();
            let missing = inner
                .tree
                .own_props(key)
                .any(|p| !seen.contains(&std::mem::discriminant(p)));
            // A split view's pane count is fixed for its widget (each child
            // is a native pane), so a different count mounts a new one.
            let panes_changed = el.kind == ElementKind::SplitView
                && inner.tree.children(key).len() != el.children.len();
            // Editable text is tracked apart from `applied_props`: text a
            // build set and this build no longer sets is stale, but text
            // only the user typed is the input's own state (like its focus)
            // and survives the reuse.
            let text_set_by_build = inner
                .tree
                .key(key)
                .is_ok_and(|k| inner.tree.nodes[k].text_from_build);
            let edited = inner
                .tree
                .widget(key)
                .and_then(|id| inner.handlers.get(&id));
            let model_changed = edited.and_then(|h| h.picker_model()) != el.handlers.picker_model();
            missing
                || panes_changed
                || model_changed
                || (is_editable(el.kind)
                    && text_set_by_build
                    && !seen.contains(&std::mem::discriminant(&Prop::Text(String::new()))))
        };
        if stale {
            // Give the element back, untouched, for a fresh mount.
            el.props
                .retain(|p| !matches!(p, Prop::Clickable(_) | Prop::Hoverable(_)));
            if implicit_focusable {
                el.props.retain(|p| !matches!(p, Prop::Focusable(_)));
            }
            return Err(Box::new(el));
        }
        let Element {
            kind,
            style,
            props,
            dyn_props,
            mut handlers,
            children,
            mut interaction,
            ..
        } = el;
        super::mount::note_menu_scope(&mut handlers);
        // Rebind events to the new closures, then patch the props.
        {
            let mut inner = rc.borrow_mut();
            let replaced = inner.handlers.insert(id, handlers);
            inner.presentation.park(replaced);
        }
        super::context::release_parked(rc);
        for prop in defaults {
            set_prop(rc, key, prop);
        }
        for prop in &props {
            match prop {
                // A log's text is what its handle held before the view was
                // built, and the widget has the rest: a reused log keeps
                // its lines and appends that.
                Prop::Text(text) if kind == ElementKind::LogView => {
                    if !text.is_empty() {
                        rc.borrow_mut().tree.mutations.push(
                            crate::protocol::Mutation::AppendText {
                                id,
                                text: text.clone(),
                            },
                        );
                    }
                }
                _ => set_prop(rc, key, prop.clone()),
            }
        }
        // A reused editor's current text, for the first evaluation of its
        // reactive props (see [`reused_editor_text`]).
        let text = is_editable(kind)
            .then(|| rc.borrow().tree.native_text.get(&id).cloned())
            .flatten();
        {
            // Restored on unwind too: a prop that panics must not leave the
            // old editor's text for the next fresh mount to seed from (H10).
            let _reused = ReusedText::enter(text);
            for dyn_prop in &dyn_props {
                let rc = rc.clone();
                let dyn_prop = dyn_prop.clone();
                effect(move || set_prop(&rc, key, dyn_prop.eval()));
            }
        }
        rc.borrow_mut().note_client(key, interaction.client);
        interaction::attach_style_tokens(rc, key, kind, &style, interaction.restyle.take());
        interaction::attach(rc, key, widget, interaction, false);
        reconcile_children(rc, key, children);
    } else {
        // Virtual node: children only; dynamic props/handlers don't apply.
        debug_assert!(el.dyn_props.is_empty());
        let mut el = el;
        let restyle = el.interaction.restyle.take();
        interaction::attach_style_tokens(rc, key, el.kind, &el.style, restyle);
        interaction::attach(rc, key, widget, el.interaction, false);
        reconcile_children(rc, key, el.children);
    }
    Ok(())
}

/// Update the layout style of an existing node (a no-op for taffy when it
/// is unchanged).
/// Patch a reused node's style. Token spacing is resolved against the theme
/// in scope first, so the node receives the style it ends up with once, and
/// the token effect attached afterwards re-sets an identical style (no
/// relayout). Patching the raw style would set the tokens' zero
/// placeholders and then the resolved values: two changes, a full relayout
/// for an identical rebuild. Read untracked: the effect, not the enclosing
/// rebuild, follows theme changes.
fn patch_style(rc: &Rc<RefCell<CoreInner>>, key: NodeId, kind: ElementKind, style: &Style) {
    let resolved;
    let style = if style.has_tokens() {
        let theme = crate::theme::use_theme();
        resolved = crate::reactive::untrack(|| theme.with(|t| style.resolved(t)));
        &resolved
    } else {
        style
    };
    let mut inner = rc.borrow_mut();
    if let Ok(k) = inner.tree.key(key) {
        inner.tree.set_style(k, kind, style);
    }
}

/// Reconcile a keyed host: `plan` pairs each new slot with the old child
/// index that carried the same key (if any). Reused subtrees are patched in
/// place and moved, logically (taffy child order) and natively (`Reorder`
/// for the widgets that change position), so native sibling order follows
/// document order without recreating anything. New slots are mounted
/// directly at their position, so their `Create`s carry the right `before`.
pub(super) fn keyed_reconcile(
    rc: &Rc<RefCell<CoreInner>>,
    host: NodeId,
    plan: Vec<(Option<usize>, View)>,
) {
    let old: Vec<NodeId> = rc.borrow().tree.children(host);
    enum Slot {
        Reused(usize),
        Fresh(Box<View>),
    }
    let mut used = vec![false; old.len()];
    let mut slots: Vec<Slot> = Vec::with_capacity(plan.len());
    for (from, view) in plan {
        let reusable = from.filter(|&i| i < old.len() && !used[i]);
        let slot = match reusable {
            Some(i) => match try_patch(rc, old[i], view) {
                Ok(()) => {
                    used[i] = true;
                    Slot::Reused(i)
                }
                Err(view) => Slot::Fresh(view),
            },
            None => Slot::Fresh(Box::new(view)),
        };
        slots.push(slot);
    }
    {
        let mut inner = rc.borrow_mut();
        for (i, &child) in old.iter().enumerate() {
            if !used[i] {
                remove_node(&mut inner, child);
            }
        }
        // Install the surviving children in their new order, then move
        // their native widgets to match.
        let old_index: Vec<usize> = slots
            .iter()
            .filter_map(|slot| match slot {
                Slot::Reused(i) => Some(*i),
                Slot::Fresh(_) => None,
            })
            .collect();
        let tree = &mut inner.tree;
        let reused = old_index
            .iter()
            .map(|&i| tree.key(old[i]).expect("reused node is live"))
            .collect();
        let host_key = tree.key(host).expect("keyed host is live");
        tree.reorder_children(host_key, reused, &old_index);
    }
    super::context::release_parked(rc);
    // Fresh views go straight to their slot; everything before it is
    // already in place.
    for (index, slot) in slots.into_iter().enumerate() {
        if let Slot::Fresh(view) = slot {
            mount_view_at(rc, *view, host, Some(index));
        }
    }
}

/// Keep measurement-only text policies in sync when a reconciled label is
/// reused. These flags never reach a backend; they affect only intrinsic size.
fn patch_measure_policy(
    rc: &Rc<RefCell<CoreInner>>,
    key: NodeId,
    reserve_bold: bool,
    min_lines: usize,
) {
    let mut inner = rc.borrow_mut();
    if let Ok(k) = inner.tree.key(key) {
        inner.tree.set_measure_policy(k, reserve_bold, min_lines);
    }
}
