//! Reconciliation: patch live subtrees against freshly built views.

use super::interaction;
use super::mount::{
    host_role, in_view_scope, mount_view, mount_view_at, remove_node, spawn_dyn_effect,
    spawn_keyed_effect, surface_props, unmount_tail,
};
use super::props::set_prop;
use super::tree::store::is_editable;
use super::tree::NodeId;
use super::{CoreInner, HostRole};
use crate::protocol::Prop;
use crate::reactive::effect;
use crate::style::Style;
use crate::view::{Element, ElementKind, ScopedView, View, ViewNode};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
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
/// matched by identity instead: see [`move_adopted_into_place`].
pub(super) fn reconcile_children(rc: &Rc<RefCell<CoreInner>>, host: NodeId, views: Vec<View>) {
    let Some(views) = move_adopted_into_place(rc, host, views) else {
        return;
    };
    let old: Vec<NodeId> = rc.borrow().tree.children(host);
    let new_len = views.len();
    let mut fell_back = false;
    for (idx, view) in views.into_iter().enumerate() {
        if !fell_back && idx < old.len() {
            match try_patch(rc, old[idx], view) {
                Ok(()) => continue,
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
fn try_patch(rc: &Rc<RefCell<CoreInner>>, key: NodeId, view: View) -> Result<(), Box<View>> {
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

/// The ops client's node a view stands for, as far as it shows without
/// being built: one a composite adopted, or a composite rendered inline. An
/// app's own views have none.
fn identity(view: &View) -> Option<NodeId> {
    match &view.node {
        ViewNode::Adopt(adopt) => Some(adopt.id),
        _ => view.inline(),
    }
}

/// [`identity`] of what `view` mounts. A scope around it (a theme, a
/// control size) may come and go, so it is no part of the identity: a
/// scoped view is built here, inside its scope, and handed back built. An
/// adopted node is itself, whatever composites and scopes are around it;
/// of nested inline composites the outermost counts. A node records the
/// same when it is mounted (`mount_view_at`).
fn resolve(view: View, around: Option<NodeId>) -> (View, Option<NodeId>) {
    match view.node {
        ViewNode::Scoped(sv) => {
            let (inline, control) = (sv.inline, sv.control);
            let (scope, (child, id)) = in_view_scope(sv, |child| resolve(child, around.or(inline)));
            let node = ViewNode::Scoped(ScopedView {
                build: Box::new(move || child),
                scope: Some(scope),
                control,
                inline,
            });
            (View { node }, id)
        }
        ViewNode::Adopt(adopt) => {
            let id = adopt.id;
            let node = ViewNode::Adopt(adopt);
            (View { node }, Some(id))
        }
        node => {
            let view = View { node };
            let id = around.or(view.inline());
            (view, id)
        }
    }
}

/// Keep the client's nodes that `host` already shows, wherever their views
/// are now: a slot change then moves widgets natively (keeping their state
/// and focus) instead of remounting them. Returns the views the positional
/// pass still has to reconcile: all of them when neither side has such a
/// node (nor a scope that may hold one), `None` when the list is done.
///
/// The panes of a split view are fixed for its widget, so there adopted
/// nodes only trade places and the positional pass does the rest.
fn move_adopted_into_place(
    rc: &Rc<RefCell<CoreInner>>,
    host: NodeId,
    views: Vec<View>,
) -> Option<Vec<View>> {
    let mut inner = rc.borrow_mut();
    let inlined = &inner.composite.inlined;
    let clients = views.iter().any(|view| identity(view).is_some());
    if !clients && inlined.is_empty() && inner.composite.composites.is_empty() {
        return Some(views); // an app without an ops client
    }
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
        // What a scope builds shows only once it is built.
        let scoped = |view: &View| matches!(view.node, ViewNode::Scoped(_));
        if !clients && !shows_clients() && !views.iter().any(scoped) {
            return Some(views);
        }
        drop(inner);
        reconcile_by_identity(rc, host, views);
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
        if from != to && to < children.len() {
            inner.tree.move_child(host_key, from, to);
        }
    }
    Some(views)
}

/// The old children of a list being reconciled by identity: each can be
/// claimed once, by its identity if it has one and only in order if not.
struct OldChildren {
    /// `None` once claimed.
    nodes: Vec<Option<NodeId>>,
    /// The unclaimed indices of each identity, last first (a composite may
    /// show a child twice).
    by_identity: HashMap<NodeId, Vec<usize>>,
    /// The indices without identity, in order.
    others: VecDeque<usize>,
}

impl OldChildren {
    fn new(inner: &CoreInner, children: Vec<NodeId>) -> Self {
        let mut by_identity: HashMap<NodeId, Vec<usize>> = HashMap::new();
        let mut others = VecDeque::new();
        for (index, id) in children.iter().enumerate().rev() {
            match inner.shown_identity(*id) {
                Some(identity) => by_identity.entry(identity).or_default().push(index),
                None => others.push_front(index),
            }
        }
        Self {
            nodes: children.into_iter().map(Some).collect(),
            by_identity,
            others,
        }
    }

    /// Claim the next child for a view of this identity.
    fn claim(&mut self, identity: Option<NodeId>) -> Option<(usize, NodeId)> {
        let index = match identity {
            Some(id) => self.by_identity.get_mut(&id)?.pop()?,
            None => self.others.pop_front()?,
        };
        Some((index, self.nodes[index].take()?))
    }
}

impl CoreInner {
    /// The client's node a mounted child stands for (see [`resolve`]).
    fn shown_identity(&self, node: NodeId) -> Option<NodeId> {
        match node.0 < NodeId::RESERVED {
            true => Some(node),
            false => self.composite.inlined.get(&node).copied(),
        }
    }
}

/// Reconcile a list in which some views or children are the client's (see
/// [`resolve`]). Those are reused for the same identity only, and one that
/// cannot be patched is mounted again by itself. The others (a composite's
/// own header or divider) are matched among themselves in order, up to the
/// first mismatch, as the positional pass would; from there on they are
/// mounted fresh. Everything fresh is mounted at its own index, so nothing
/// else in the list is touched.
///
/// Linear in the list, but for the `Vec` shifts of the children that come
/// and go.
fn reconcile_by_identity(rc: &Rc<RefCell<CoreInner>>, host: NodeId, views: Vec<View>) {
    let mut old = {
        let inner = rc.borrow();
        OldChildren::new(&inner, inner.tree.children(host))
    };

    // Patch in document order; what cannot be reused waits for its place.
    let mut kept: Vec<(usize, NodeId)> = Vec::with_capacity(views.len());
    let mut dropped: Vec<NodeId> = Vec::new();
    let mut fresh: Vec<(usize, View)> = Vec::new();
    let mut fell_back = false;
    for (index, view) in views.into_iter().enumerate() {
        let (view, identity) = resolve(view, None);
        let claimed = match identity.is_none() && fell_back {
            true => None,
            false => old.claim(identity),
        };
        let Some((from, node)) = claimed else {
            fresh.push((index, view));
            continue;
        };
        match try_patch(rc, node, view) {
            Ok(()) => kept.push((from, node)),
            Err(view) => {
                fell_back |= identity.is_none();
                dropped.push(node);
                fresh.push((index, *view));
            }
        }
    }
    dropped.extend(old.nodes.into_iter().flatten());

    // Drop the children no view reuses, then put the others in order.
    {
        let mut inner = rc.borrow_mut();
        let Ok(host_key) = inner.tree.key(host) else {
            return;
        };
        for id in dropped {
            let Ok(key) = inner.tree.key(id) else {
                continue;
            };
            let node = &inner.tree.nodes[key];
            if node.parent != Some(host_key) {
                continue; // a patched element took it meanwhile
            }
            // As in `unmount_tail`: a slotted node outlives its place, for
            // as long as its owner does.
            let removed = if node.slot_owner.is_some() {
                let mut detached = inner.tree.detach(key);
                detached.orphans.push(id);
                detached
            } else {
                inner.tree.remove(key)
            };
            inner.forget(removed);
        }
        let tree = &mut inner.tree;
        let (order, from): (Vec<_>, Vec<_>) = kept
            .into_iter()
            .filter_map(|(from, node)| Some((tree.key(node).ok()?, from)))
            .filter(|(key, _)| tree.nodes[*key].parent == Some(host_key))
            .unzip();
        tree.reorder_children(host_key, order, &from);
    }
    super::context::release_parked(rc);

    // Everything before a fresh view is in place by the time it is mounted.
    // A client node removed meanwhile mounts nothing, and leaves no gap.
    let mut missing = 0;
    for (index, view) in fresh {
        if mount_view_at(rc, view, host, Some(index - missing)).is_none() {
            missing += 1;
        }
    }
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
        let seen: Vec<std::mem::Discriminant<Prop>> = el
            .props
            .iter()
            .map(std::mem::discriminant)
            .chain(el.dyn_props.iter().map(|d| d.kind()))
            .collect();
        // What an ops client may set on a composite it may also unset. Such
        // a prop goes back to its default instead of replacing the widget.
        let unset: Vec<Prop> = {
            let inner = rc.borrow();
            let clients = !inner.composite.composites.is_empty();
            let applied = inner.tree.applied_props(key).iter().filter(|_| clients);
            applied
                .filter(|p| !seen.contains(&std::mem::discriminant(*p)))
                .filter_map(super::tree::composite::unset_prop)
                .collect()
        };
        let stale = {
            let inner = rc.borrow();
            let missing = inner.tree.applied_props(key).iter().any(|p| {
                let kind = std::mem::discriminant(p);
                !seen.contains(&kind) && !unset.iter().any(|u| std::mem::discriminant(u) == kind)
            });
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
            missing
                || panes_changed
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
        for prop in unset {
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
