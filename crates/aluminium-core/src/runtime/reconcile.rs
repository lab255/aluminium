//! Reconciliation: patch live subtrees against freshly built views.

use super::interaction;
use super::mount::{
    host_role, in_view_scope, mount_view, mount_view_at, note_inline, remove_node,
    spawn_dyn_effect, spawn_keyed_effect, surface_props, unmount_tail,
};
use super::props::set_prop;
use super::tree::store::is_editable;
use super::tree::NodeId;
use super::{CoreInner, HostRole};
use crate::protocol::Prop;
use crate::reactive::effect;
use crate::style::Style;
use crate::view::{Element, ElementKind, ScopedView, StandsFor, View, ViewNode};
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

/// Positionally reconcile the children of `host` against freshly built
/// views. A child whose shape matches the view at the same index is patched
/// in place — same taffy node, same native widget, style/props/handlers
/// updated, children reconciled recursively. At the first mismatch the
/// remaining old children are unmounted and the remaining views mounted
/// fresh (positional prefix semantics). The nodes of an ops client are
/// matched by identity instead: see [`move_adopted_into_place`]. So is the
/// rest of a list from a view that tells only here that it is one.
pub(super) fn reconcile_children(rc: &Rc<RefCell<CoreInner>>, host: NodeId, views: Vec<View>) {
    let Some(views) = move_adopted_into_place(rc, host, views) else {
        return;
    };
    let old: Vec<NodeId> = rc.borrow().tree.children(host);
    let new_len = views.len();
    // A split view's panes are fixed for its widget: position is all there is.
    let panes = rc.borrow().tree.kind(host) == Some(ElementKind::SplitView);
    let mut fell_back = false;
    let mut views = views.into_iter().enumerate();
    while let Some((idx, view)) = views.next() {
        if !fell_back && idx < old.len() {
            let known = view.stands_for().is_some();
            match try_patch(rc, old[idx], view) {
                Ok(()) => continue,
                Err(view) if !panes && !known && view.stands_for().is_some() => {
                    let rest = views.map(|(_, view)| view);
                    let rest = std::iter::once(*view).chain(rest).collect();
                    reconcile_by_identity(rc, host, rest, idx);
                    return;
                }
                Err(view) => {
                    unmount_tail(rc, host, idx);
                    fell_back = true;
                    mount_view(rc, *view, host);
                }
            }
        } else {
            mount_view(rc, view, host);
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
fn try_patch(rc: &Rc<RefCell<CoreInner>>, key: NodeId, view: View) -> Result<(), Box<View>> {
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
    let roots = view.roots();
    patch(rc, key, view)?;
    // As a mount does (`mount_view_at`).
    note_inline(rc, key, stands_for);
    if !scope {
        super::tree::composite::host::lay_client_style(rc, roots.ids());
        rc.borrow_mut().note_roots(key, roots.ids());
    }
    Ok(())
}

fn patch(rc: &Rc<RefCell<CoreInner>>, key: NodeId, view: View) -> Result<(), Box<View>> {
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
            let (scope, result) = in_view_scope(sv, |child| try_patch(rc, key, child));
            result.map_err(|child| {
                // Whose it is, now that it is built (as in `built`).
                let inline = match child.stands_for() {
                    found @ Some(StandsFor::Adopted(_)) => found,
                    found => inline.or(found),
                };
                Box::new(View {
                    node: ViewNode::Scoped(ScopedView {
                        build: Box::new(move || *child),
                        scope: Some(scope),
                        control: None,
                        inline,
                    }),
                })
            })
        }
        ViewNode::Keyed(kv) if role == HostRole::Keyed => {
            // A fresh driver has no key memory; its first plan degrades to
            // the positional pass — the soundest reuse available when the
            // keyed host itself was rebuilt by an ancestor.
            spawn_keyed_effect(rc, key, kv.driver);
            Ok(())
        }
        // A client node a composite adopted, still in its place.
        ViewNode::Adopt(adopt) if adopt.id == key => {
            super::tree::composite::host::adopt_defaults(rc, &adopt);
            Ok(())
        }
        node => Err(Box::new(View { node })),
    }
}

/// A scoped view built, inside its scope, with the client's node it turned
/// out to stand for. The others already say (`View::stands_for`).
fn built(view: View) -> (View, Option<StandsFor>) {
    let ViewNode::Scoped(sv) = view.node else {
        let stands_for = view.stands_for();
        return (view, stands_for);
    };
    let (control, known) = (sv.control, sv.inline);
    let (scope, (child, found)) = in_view_scope(sv, built);
    let inline = match found {
        Some(StandsFor::Adopted(_)) => found,
        _ => known.or(found),
    };
    let node = ViewNode::Scoped(ScopedView {
        build: Box::new(move || child),
        scope: Some(scope),
        control,
        inline,
    });
    (View { node }, inline)
}

/// Keep the client's nodes that `host` already shows, wherever their views
/// are now: a slot change then moves widgets natively (keeping their state
/// and focus) instead of remounting them. Returns the views the positional
/// pass still has to reconcile: all of them when neither side has such a
/// node, `None` when the list is done. An app's own list has none, whether
/// or not there is an ops client too, so it goes the positional way.
///
/// The panes of a split view are fixed for its widget, so there adopted
/// nodes only trade places and the positional pass does the rest.
fn move_adopted_into_place(
    rc: &Rc<RefCell<CoreInner>>,
    host: NodeId,
    views: Vec<View>,
) -> Option<Vec<View>> {
    let mut inner = rc.borrow_mut();
    let clients = views.iter().any(|view| view.stands_for().is_some());
    let Ok(host_key) = inner.tree.key(host) else {
        return Some(views);
    };
    let node = &inner.tree.nodes[host_key];
    if node.kind != ElementKind::SplitView {
        let shows_clients = || {
            node.children.iter().any(|key| {
                let id = inner.tree.nodes[*key].id;
                inner.shown_identity(id).is_some()
            })
        };
        if !clients && !shows_clients() {
            return Some(views);
        }
        drop(inner);
        reconcile_by_identity(rc, host, views, 0);
        return None;
    }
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
    Some(views)
}

/// The old children of a list being reconciled by identity: each can be
/// claimed once, by its identity if it has one and only in order if not.
struct OldChildren {
    /// The unclaimed children of each identity, last first (a composite may
    /// show a child twice).
    by_identity: HashMap<NodeId, Vec<NodeId>>,
    /// The ones without, in order.
    others: VecDeque<NodeId>,
}

impl OldChildren {
    fn new(inner: &CoreInner, children: &[NodeId]) -> Self {
        let mut by_identity: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        let mut others = VecDeque::new();
        for child in children.iter().rev() {
            match inner.shown_identity(*child) {
                Some(identity) => by_identity.entry(identity).or_default().push(*child),
                None => others.push_front(*child),
            }
        }
        Self {
            by_identity,
            others,
        }
    }

    fn claim(&mut self, identity: NodeId) -> Option<NodeId> {
        self.by_identity.get_mut(&identity)?.pop()
    }

    /// Everything not claimed.
    fn rest(&self) -> HashSet<NodeId> {
        let named = self.by_identity.values().flatten();
        named.chain(&self.others).copied().collect()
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
}

/// Reconcile a list in which some views or children are the client's (see
/// `View::stands_for`). Those are reused for the same identity only, and
/// one that cannot be patched is mounted again by itself. The others (a
/// composite's own header or divider) are matched among themselves in
/// order, up to the first mismatch, as the positional pass would; from
/// there on they are mounted fresh.
///
/// As in the positional pass each view is patched or mounted, and what it
/// holds is built, after all the views before it. So the matching goes by
/// what a view says it stands for; one whose scope has yet to build its
/// content is built when its turn comes, and claims its child then.
///
/// The first `done` children have had their views already.
fn reconcile_by_identity(rc: &Rc<RefCell<CoreInner>>, host: NodeId, views: Vec<View>, done: usize) {
    let mut children = rc.borrow().tree.children(host);
    let mut before = Vec::new();
    if done > 0 {
        let rest = children.split_off(done.min(children.len()));
        before = std::mem::replace(&mut children, rest);
    }
    let mut old = OldChildren::new(&rc.borrow(), &children);
    let claims: Vec<Option<NodeId>> = views
        .iter()
        .map(|view| old.claim(view.stands_for()?.id()))
        .collect();

    // The children that stay, in their new order: moved once, together,
    // before anything is mounted among them.
    arrange(rc, host, &before, &children, &views, &claims, &old);

    // Everything before a view is in its place when its turn comes. A child
    // no view claims is there until the end: an element patched meanwhile
    // may take it. A client node removed meanwhile mounts nothing, and
    // leaves no gap.
    let mut placed = Placed {
        last: before.last().map(|node| (*node, before.len() - 1)),
    };
    for (view, claim) in views.into_iter().zip(claims) {
        let known = view.stands_for().is_some();
        let (view, late) = match !known && may_stand_for_another(&view) {
            true => built(view),
            false => (view, None),
        };
        let claim = match (known, late) {
            (true, _) => claim,
            (false, Some(found)) => old.claim(found.id()),
            (false, None) => old.others.pop_front(),
        };
        let view = match claim {
            None => view,
            Some(node) => match try_patch(rc, node, view) {
                Ok(()) => {
                    placed.keep(rc, host, node, late.is_some());
                    continue;
                }
                Err(view) => {
                    drop_child(rc, host, node);
                    if !known && late.is_none() {
                        for id in std::mem::take(&mut old.others) {
                            drop_child(rc, host, id);
                        }
                    }
                    super::context::release_parked(rc);
                    *view
                }
            },
        };
        let at = placed.end(&rc.borrow(), host);
        if let Some(node) = mount_view_at(rc, view, host, Some(at)) {
            placed.last = Some((node, at));
        }
    }
    let rest = old.rest();
    for id in children.into_iter().filter(|id| rest.contains(id)) {
        drop_child(rc, host, id);
    }
    super::context::release_parked(rc);
}

/// Whether only building `view` tells which of the client's nodes it stands
/// for, if any.
fn may_stand_for_another(view: &View) -> bool {
    matches!(&view.node, ViewNode::Scoped(sv) if sv.inline.is_none() && sv.control.is_none())
}

/// Put the old `children` of `host` that are still there, after those
/// `done`, in the order of `views`: the claimed ones, and those without identity as the views
/// without one come. A child no view has claimed yet stays behind the one it
/// followed.
fn arrange(
    rc: &Rc<RefCell<CoreInner>>,
    host: NodeId,
    done: &[NodeId],
    children: &[NodeId],
    views: &[View],
    claims: &[Option<NodeId>],
    old: &OldChildren,
) {
    let mut others = old.others.iter().copied();
    let placed: Vec<NodeId> = views
        .iter()
        .zip(claims)
        .filter_map(|(view, claim)| match view.stands_for() {
            Some(_) => *claim,
            None => others.next(),
        })
        .collect();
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
    let mut order = done.to_vec();
    order.extend(behind.remove(&None).unwrap_or_default());
    for id in placed {
        order.push(id);
        order.extend(behind.remove(&Some(id)).unwrap_or_default());
    }
    let all = done.iter().chain(children).copied();
    let index: HashMap<NodeId, usize> = all.zip(0..).collect();
    let mut inner = rc.borrow_mut();
    let tree = &mut inner.tree;
    let Ok(host_key) = tree.key(host) else {
        return;
    };
    let (keys, from): (Vec<_>, Vec<_>) = order
        .into_iter()
        .filter_map(|id| Some((tree.key(id).ok()?, *index.get(&id)?)))
        .filter(|(key, _)| tree.nodes[*key].parent == Some(host_key))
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
        // A prop the kind of an ops client's composite can set, and this
        // build of its control leaves unset, is set to its default.
        let defaults: Vec<Prop> = {
            let inner = rc.borrow();
            let missing = inner
                .tree
                .own_props(key)
                .filter(|p| !seen.contains(&std::mem::discriminant(*p)));
            let client = el.interaction.client;
            client.map_or_else(Vec::new, |id| inner.kind_defaults(id, missing))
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
///
/// `first_plan` is true for a driver's first plan, the only one that can
/// lack key memory.
pub(super) fn keyed_reconcile(
    rc: &Rc<RefCell<CoreInner>>,
    host: NodeId,
    plan: Vec<(Option<usize>, View)>,
    first_plan: bool,
) {
    let old: Vec<NodeId> = rc.borrow().tree.children(host);
    // No key memory at all (a fresh driver after an ancestor rebuilt this
    // host): the positional pass is the soundest reuse. A driver that has
    // planned before and matched nothing saw every old key leave, so its
    // new items mount fresh (below) and the old rows are destroyed.
    if first_plan && !old.is_empty() && plan.iter().all(|(from, _)| from.is_none()) {
        let views = plan.into_iter().map(|(_, view)| view).collect();
        return reconcile_children(rc, host, views);
    }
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
