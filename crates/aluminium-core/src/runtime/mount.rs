//! Mounting and unmounting: views become tree nodes through the tree's
//! primitives (create a node, insert it, set its props), plus the reactive
//! effects that keep them up to date.

use super::context::BuildContextGuard;
use super::interaction;
use super::props::set_prop;
use super::reconcile::reconcile_children;
use super::tree::NodeId;
use super::{CoreInner, Host, HostRole};
use crate::protocol::Prop;
use crate::reactive::{batch, create_scope, dispose_scope, effect, run_in_scope, signal, Scope};
use crate::style::Style;
use crate::view::presentation::Collection;
use crate::view::{
    Element, ElementKind, KeyedDriver, Place, ScopedView, StandsFor, View, ViewNode, ViewShape,
};
use std::cell::RefCell;
use std::rc::Rc;

/// Mount a view under `parent`, creating tree nodes, native widgets and
/// reactive effects. Borrows `rc.inner` only in short scopes so effects
/// (which run immediately) can re-borrow.
pub(super) fn mount_view(rc: &Rc<RefCell<CoreInner>>, view: View, parent: NodeId) {
    mount_view_at(rc, view, parent, None);
}

/// [`mount_view`] at child position `at` of `parent` (appended when
/// `None`). Native widgets are created before their next document-order
/// sibling, so the position decides their native order too. Returns the
/// mounted child, `None` for a client node removed meanwhile.
pub(super) fn mount_view_at(
    rc: &Rc<RefCell<CoreInner>>,
    view: View,
    parent: NodeId,
    at: Option<usize>,
) -> Option<NodeId> {
    let view = resolved(view);
    let stands_for = view.stands_for();
    let roots = view.roots();
    let shape = view.shape();
    let place = view.place;
    let node = match view.node {
        ViewNode::Element(el) => mount_element(rc, *el, parent, at),
        ViewNode::Dyn(dv) => {
            // Host container: a virtual column with the Dyn's style.
            let host = insert_node(rc, ElementKind::Column, &dv.style, Vec::new(), parent, at);
            set_host(rc, host, HostRole::Dyn);
            set_transparent(rc, host, dv.transparent);
            spawn_dyn_effect(rc, host, dv.builder);
            host
        }
        ViewNode::Keyed(kv) => {
            let host = insert_node(
                rc,
                ElementKind::Column,
                &Style::default(),
                Vec::new(),
                parent,
                at,
            );
            set_host(rc, host, HostRole::Keyed);
            spawn_keyed_effect(rc, host, kv.driver);
            host
        }
        ViewNode::Scoped(sv) => {
            let told = sv.told.clone();
            let node = in_view_scope(sv, |child| mount_view_at(rc, child, parent, at)).1?;
            if let ViewShape::Control(kind) = shape {
                rc.borrow_mut().controls.insert(node, kind);
            }
            note_inline(rc, node, stands_for);
            tell_place(told, place.as_deref());
            note_place(rc, node, place);
            return Some(node);
        }
        ViewNode::Adopt(adopt) => {
            let id = adopt.id;
            super::tree::composite::host::adopt(rc, adopt, parent, at);
            rc.borrow().tree.key(id).ok()?;
            id
        }
    };
    note_inline(rc, node, stands_for);
    note_place(rc, node, place);
    super::tree::composite::host::lay_client_style(rc, roots.ids());
    rc.borrow_mut().note_roots(node, roots.ids());
    Some(node)
}

/// `view` with the scopes around it built, once and each inside its reactive
/// scope, so that it says what it is before it is matched: its place, with
/// the path of all the keys in them, and the client's node it stands for. A
/// control resolved at mount is the end of it: the app's view is the control.
pub(crate) fn resolved(view: View) -> View {
    let ViewNode::Scoped(sv) = view.node else {
        return view;
    };
    if sv.control.is_some() || sv.scope.is_some() {
        let node = ViewNode::Scoped(sv);
        return View { node, ..view };
    }
    let (known, told) = (sv.inline, sv.told.clone());
    let (scope, mut child) = in_view_scope(sv, resolved);
    let inline = match child.stands_for() {
        found @ Some(StandsFor::Adopted(_)) => found,
        found => known.or(found),
    };
    View {
        place: Place::of_scope(view.place, child.place.take()),
        node: ViewNode::Scoped(ScopedView {
            shape: child.shape(),
            told: told.or(child.told()),
            build: Box::new(move || child),
            scope: Some(scope),
            control: None,
            inline,
        }),
    }
}

/// Tell a list the key the app gave it, if any: the outermost scope around
/// it, which is told last, knows the whole of it.
pub(super) fn tell_place(told: Option<Collection>, place: Option<&Place>) {
    if let Some(told) = told {
        told.is_at(place);
    }
}

/// Remember, for the next reconciliation, where the view mounted as `node`
/// said it is among its siblings. A view in another's place (a scope's
/// child) is told apart by the outer one.
pub(super) fn note_place(rc: &Rc<RefCell<CoreInner>>, node: NodeId, place: Option<Rc<Place>>) {
    let mut inner = rc.borrow_mut();
    match place {
        Some(place) => {
            inner.places.insert(node, place);
        }
        None if inner.places.is_empty() => {}
        None => {
            inner.places.remove(&node);
        }
    }
}

/// Remember, for the next reconciliation, the outermost composite the view
/// mounted as `node` renders. An adopted node stands for itself.
pub(super) fn note_inline(
    rc: &Rc<RefCell<CoreInner>>,
    node: NodeId,
    stands_for: Option<StandsFor>,
) {
    if let Some(StandsFor::Inline(id)) = stands_for {
        rc.borrow_mut().composite.note_inline(node, id);
    }
}

/// Make a host lay out as if absent, or stop (`DynView::transparent`,
/// `Element::transparent`).
pub(super) fn set_transparent(rc: &Rc<RefCell<CoreInner>>, host: NodeId, transparent: bool) {
    let mut inner = rc.borrow_mut();
    if let Ok(key) = inner.tree.key(host) {
        inner.tree.set_layout_transparent(key, transparent);
    }
}

pub(super) fn set_host(rc: &Rc<RefCell<CoreInner>>, node: NodeId, role: HostRole) {
    let host = Host {
        role,
        scope: None,
        wake: None,
    };
    rc.borrow_mut().hosts.insert(node, host);
}

/// The host role of a builder node (`None` for a plain element).
pub(super) fn host_role(inner: &CoreInner, node: NodeId) -> HostRole {
    inner.hosts.get(&node).map_or(HostRole::None, |h| h.role)
}

/// Run `f` on a [`ScopedView`]'s child inside the view's reactive scope:
/// the one an earlier attempt created, else a new child of the current
/// scope. The child is built inside the scope. Returns the scope.
pub(super) fn in_view_scope<R>(sv: ScopedView, f: impl FnOnce(View) -> R) -> (Scope, R) {
    let ScopedView { build, scope, .. } = sv;
    match scope.filter(|s| crate::reactive::scope_is_alive(*s)) {
        Some(scope) => (scope, run_in_scope(scope, || f(build()))),
        None => create_scope(|| f(build())),
    }
}

pub(super) fn spawn_dyn_effect(
    rc: &Rc<RefCell<CoreInner>>,
    host: NodeId,
    builder: Rc<dyn Fn() -> View>,
) {
    spawn_rebuild_effect(rc, host, move |rc, host| {
        let view = builder();
        reconcile_children(rc, host, vec![view]);
    });
}

pub(super) fn spawn_keyed_effect(
    rc: &Rc<RefCell<CoreInner>>,
    host: NodeId,
    driver: Rc<RefCell<dyn KeyedDriver>>,
) {
    // After an ancestor rebuilt the host this is another driver, which goes
    // on from the keys of the one before. Keys of another type match none of
    // its own.
    let before = rc.borrow().list_keys.get(&host).cloned();
    if let Some(keys) = before {
        driver.borrow_mut().go_on_from(keys);
    }
    spawn_rebuild_effect(rc, host, move |rc, host| {
        let rows = driver.borrow_mut().plan();
        let keys = driver.borrow().keys();
        // The app's keys are dropped with the core released.
        let before = rc.borrow_mut().list_keys.insert(host, keys);
        drop(before);
        let boundaries = driver.borrow().rows_are_boundaries();
        reconcile_children(rc, host, rows);
        if boundaries {
            // Rebuild boundaries lay out as if absent; reused rows already
            // are, fresh ones become so here.
            let mut inner = rc.borrow_mut();
            let tree = &mut inner.tree;
            for row in tree.children(host) {
                if let Ok(row) = tree.key(row) {
                    tree.set_layout_transparent(row, true);
                }
            }
        }
    });
}

/// Install the reactive effect that (re)builds a `Dyn`/keyed host's subtree.
/// On every run the previous subtree's reactive scope is disposed first —
/// its dyn-prop effects, nested rebuild effects, and signals die and its
/// cleanups run, exactly as a full unmount — while the native widgets stay
/// alive for the reconciler, which then patches them against the freshly
/// built views instead of tearing the subtree down.
///
/// A host in no window (a client's node its composite does not show now)
/// has nothing to build in: a run there ends the old subtree's scope and
/// sleeps. It has read nothing the app wrote, so only [`wake`] runs it
/// again, once the host is in a window.
pub(super) fn spawn_rebuild_effect(
    rc: &Rc<RefCell<CoreInner>>,
    host: NodeId,
    body: impl Fn(&Rc<RefCell<CoreInner>>, NodeId) + 'static,
) {
    let rc = rc.clone();
    // The scope that owns this host (and its effect). Rebuilds run during a
    // reactive flush, where no scope is current — the fresh subtree scope
    // must still be parented HERE so that disposing an ancestor (outer Dyn
    // rebuild, window close) reaches it.
    let owner = crate::reactive::current_scope();
    effect(move || {
        let old_scope = {
            let mut inner = rc.borrow_mut();
            let Some(h) = inner.hosts.get_mut(&host) else {
                return; // host was unmounted; effect will be disposed
            };
            h.scope.take()
        };
        // Dispose the old subtree's reactive state before building the new
        // one (a reused host's scope may already be dead from an ancestor's
        // rebuild; disposing again is a no-op).
        if let Some(scope) = old_scope {
            dispose_scope(scope);
        }
        // Rebuild inside a fresh scope. Reads inside the builder body track
        // as dependencies of *this* effect; reads inside child effects
        // don't (they switch the observer).
        let found = {
            let inner = rc.borrow();
            inner.tree.window_of(host).map(|win| {
                let state = inner.windows.iter().find(|w| w.id == win);
                // An ops client's window keeps its signals in the
                // composite host.
                let client = inner.composite.client_windows.get(&win);
                (
                    state.map(|w| w.size_signal).or(client.map(|c| c.0)),
                    state.map(|w| w.appearance_signal).or(client.map(|c| c.1)),
                    win,
                )
            })
        };
        let Some((window_signal, appearance, window)) = found else {
            sleep(&rc, host, owner);
            return;
        };
        let context = BuildContextGuard::enter(&rc, window, window_signal, appearance);
        let build = || create_scope(|| body(&rc, host));
        let (scope, ()) = match owner {
            Some(o) if crate::reactive::scope_is_alive(o) => run_in_scope(o, build),
            _ => build(),
        };
        drop(context);
        if let Some(h) = rc.borrow_mut().hosts.get_mut(&host) {
            h.scope = Some(scope);
        }
        // Note: no unconditional relayout. Structural changes and real prop
        // or style changes each mark `layout_dirty` themselves, so a rebuild
        // that reconciles to an identical tree costs nothing further.
    });
}

/// The running rebuild effect of `host`, which is in no window, waits for
/// [`wake`]. `owner` is the scope the effect belongs to: what it waits on
/// goes with it.
fn sleep(rc: &Rc<RefCell<CoreInner>>, host: NodeId, owner: Option<Scope>) {
    if !rc.borrow_mut().tree.sleep_until_attached(host) {
        return; // unmounted; the effect is about to be disposed
    }
    let known = rc.borrow().hosts.get(&host).and_then(|h| h.wake);
    // Reading it is the subscription. An earlier effect's may be gone with
    // its scope.
    if known.is_some_and(|wake| wake.try_with(|_| ()).is_ok()) {
        return;
    }
    let wake = match owner {
        Some(owner) if crate::reactive::scope_is_alive(owner) => {
            run_in_scope(owner, || signal(0u64))
        }
        _ => signal(0u64),
    };
    wake.get();
    if let Some(h) = rc.borrow_mut().hosts.get_mut(&host) {
        h.wake = Some(wake);
    }
}

/// `hosts`, asleep until now, are in a window again: each is built from what
/// is so now, and follows it from then on. In one batch, where a host builds
/// before those inside it, whose effects may be gone with its old subtree.
pub(crate) fn wake(rc: &Rc<RefCell<CoreInner>>, hosts: Vec<NodeId>) {
    batch(|| {
        for host in hosts {
            let wake = rc.borrow().hosts.get(&host).and_then(|h| h.wake);
            if let Some(wake) = wake {
                let _ = wake.try_update(|n| *n += 1);
            }
        }
    });
}

/// The props a `Surface` gets from its handlers: a clickable surface is a
/// button to assistive technology, and a key handler needs focus, so the
/// keyboard must reach either: focusable unless the app opted out with
/// `.focusable(false)`, wherever that appears in the chain. Returns whether
/// `Focusable` was added implicitly.
pub(super) fn surface_props(el: &mut Element) -> bool {
    if el.kind != ElementKind::Surface {
        return false;
    }
    // A role is checked against the backend here, at mount, not when the
    // surface was built: one built before the app started (or outside any
    // core) would otherwise skip the check.
    if el.props.iter().any(|p| matches!(p, Prop::ButtonRole(_)))
        && !crate::view::chrome::supports(
            |c| c.surface_button_roles,
            "surface_button_roles",
            "a default or cancel role on a surface",
        )
    {
        el.props.retain(|p| !matches!(p, Prop::ButtonRole(_)));
    }
    if el.props.iter().any(|p| matches!(p, Prop::KeyEquivalent(_)))
        && !crate::view::chrome::supports(
            |c| c.surface_key_equivalents,
            "surface_key_equivalents",
            "a keyboard shortcut on a surface",
        )
    {
        el.props.retain(|p| !matches!(p, Prop::KeyEquivalent(_)));
    }
    let h = &el.handlers;
    let (click, key, hover) = (
        h.on_click.is_some(),
        h.on_key_down.is_some(),
        h.on_hover.is_some(),
    );
    if click {
        el.props.push(Prop::Clickable(true));
    }
    let mut implicit = false;
    if (click || key) && !el.props.iter().any(|p| matches!(p, Prop::Focusable(_))) {
        el.props.push(Prop::Focusable(true));
        implicit = true;
    }
    if hover {
        el.props.push(Prop::Hoverable(true));
    }
    implicit
}

/// Remember where a widget with a context menu is mounted, so that the
/// menu's theme can be found (`UiCore::theme_at`).
pub(super) fn note_menu_scope(handlers: &mut crate::view::Handlers) {
    if let Some(menu) = &mut handlers.context_menu {
        menu.mounted = crate::reactive::current_scope();
    }
}

fn mount_element(
    rc: &Rc<RefCell<CoreInner>>,
    mut el: Element,
    parent: NodeId,
    at: Option<usize>,
) -> NodeId {
    surface_props(&mut el);
    let Element {
        kind,
        style,
        props,
        dyn_props,
        mut handlers,
        children,
        reserve_bold,
        min_lines,
        mut interaction,
        transparent,
        inline: _,
        roots: _,
    } = el;

    let node = {
        let mut inner = rc.borrow_mut();
        let node = inner.alloc_node();
        inner
            .tree
            .create(node, kind, &style, props, reserve_bold, min_lines)
            .expect("fresh builder node id");
        inner.note_client(node, interaction.client);
        node
    };
    insert_existing(rc, node, parent, at);
    set_transparent(rc, node, transparent);
    interaction::attach_style_tokens(rc, node, kind, &style, interaction.restyle.take());
    let widget = rc.borrow().tree.widget(node);
    if let Some(id) = widget {
        note_menu_scope(&mut handlers);
        rc.borrow_mut().handlers.insert(id, handlers);
        // One effect per dynamic prop: tracks its closure's reads and patches
        // the native widget (merging into a pending Create when possible).
        for dyn_prop in dyn_props {
            let rc = rc.clone();
            effect(move || {
                let prop = dyn_prop.eval();
                set_prop(&rc, node, prop);
            });
        }
    } else {
        // Virtual node: children only; dynamic props/handlers don't apply.
        debug_assert!(dyn_props.is_empty());
    }
    interaction::attach(rc, node, widget, interaction, true);

    for child in children {
        mount_view(rc, child, node);
    }
    node
}

/// Create a node and insert it under `parent` at child position `at`.
pub(super) fn insert_node(
    rc: &Rc<RefCell<CoreInner>>,
    kind: ElementKind,
    style: &Style,
    props: Vec<Prop>,
    parent: NodeId,
    at: Option<usize>,
) -> NodeId {
    let node = {
        let mut inner = rc.borrow_mut();
        let node = inner.alloc_node();
        inner
            .tree
            .create(node, kind, style, props, false, 0)
            .expect("fresh builder node id");
        node
    };
    insert_existing(rc, node, parent, at);
    node
}

/// Insert the detached node `node` under `parent` at child position `at`.
fn insert_existing(rc: &Rc<RefCell<CoreInner>>, node: NodeId, parent: NodeId, at: Option<usize>) {
    let mut inner = rc.borrow_mut();
    let tree = &mut inner.tree;
    let (parent_key, child_key) = (
        tree.key(parent).expect("mounting under a live node"),
        tree.key(node).expect("node just created"),
    );
    tree.insert(parent_key, child_key, at);
}

/// Remove all children of `host`, destroying their widgets. `host` itself
/// survives.
pub(super) fn unmount_children(rc: &Rc<RefCell<CoreInner>>, host: NodeId) {
    unmount_tail(rc, host, 0);
}

/// Remove the children of `host` from index `start` on (see
/// [`unmount_children`]). No-op when `start` is past the last child.
pub(super) fn unmount_tail(rc: &Rc<RefCell<CoreInner>>, host: NodeId, start: usize) {
    let mut inner = rc.borrow_mut();
    let Ok(key) = inner.tree.key(host) else {
        return;
    };
    let removed = inner.tree.remove_children_from(key, start);
    inner.forget(removed);
    drop(inner);
    super::context::release_parked(rc);
}

/// Remove `node` and its subtree.
pub(super) fn remove_node(inner: &mut CoreInner, node: NodeId) {
    let Ok(key) = inner.tree.key(node) else {
        return;
    };
    let removed = inner.tree.remove(key);
    inner.forget(removed);
}

/// A table cell's content mounted as a cell root (W6-C, by exception):
/// its own reactive scope, under the table's, and a root laid out at the
/// cell's content box. Dropping it disposes the scope and removes the
/// root and its widgets, unless the table went first and took them.
pub(crate) struct CellRoot {
    core: std::rc::Weak<RefCell<CoreInner>>,
    cell: crate::protocol::CellKey,
    root: NodeId,
    scope: Option<Scope>,
}

impl CellRoot {
    /// End what the content follows. Its widgets stay for
    /// [`CellRoot::build`], and go if the root does.
    pub(crate) fn end(mut self) -> Self {
        if let Some(scope) = self.scope.take() {
            dispose_scope(scope);
        }
        self
    }

    /// Show `content`, in a scope under `parent`: what it has of what the
    /// cell shows keeps its widgets.
    pub(crate) fn build(mut self, parent: Option<Scope>, content: Rc<dyn Fn() -> View>) -> Self {
        let core = self.core.upgrade();
        let window = core
            .as_ref()
            .and_then(|core| core.try_borrow().ok()?.tree.window_of(self.root));
        let (Some(core), Some(window)) = (core, window) else {
            return self;
        };
        let build = || {
            create_scope(|| {
                let _context = BuildContextGuard::enter(&core, window, None, None);
                let views = vec![crate::reactive::untrack(|| content())];
                super::reconcile::reconcile_children(&core, self.root, views);
            })
            .0
        };
        self.scope = Some(match parent {
            Some(parent) => run_in_scope(parent, build),
            None => build(),
        });
        super::context::release_parked(&core);
        self
    }

    /// The content's natural size; given `width`, its size at that width.
    pub(crate) fn measure(&self, width: Option<f32>) -> (f32, f32) {
        let Some(core) = self.core.upgrade() else {
            return (0.0, 0.0);
        };
        let Ok(mut inner) = core.try_borrow_mut() else {
            return (0.0, 0.0);
        };
        inner.tree.measure_cell(self.cell, width)
    }

    /// The cell is at `origin` in its table's content.
    pub(crate) fn place(&self, origin: (f32, f32)) {
        if let Some(core) = self.core.upgrade() {
            if let Ok(mut inner) = core.try_borrow_mut() {
                inner.tree.place_cell(self.cell, origin);
            }
        }
    }

    /// Lay the content out at `size` (the cell's content box).
    pub(crate) fn resize(&self, size: (f32, f32)) {
        if let Some(core) = self.core.upgrade() {
            if let Ok(mut inner) = core.try_borrow_mut() {
                inner.tree.resize_cell(self.cell, size);
            }
        }
    }

    /// The table went with the core borrowed: its node took the content's
    /// widgets; only the scope is left to dispose.
    pub(crate) fn abandon(mut self) {
        if let Some(scope) = self.scope.take() {
            crate::reactive::dispose_scope(scope);
        }
        self.core = std::rc::Weak::new();
    }
}

impl Drop for CellRoot {
    fn drop(&mut self) {
        // A thread that ends with its window open drops the runtime, and
        // with it the list that holds this cell: the scope is going anyway,
        // and a panic in a thread-local's destructor aborts the process.
        if let Some(scope) = self.scope.take() {
            if crate::reactive::runtime_available() {
                dispose_scope(scope);
            }
        }
        let Some(core) = self.core.upgrade() else {
            return;
        };
        {
            let Ok(mut inner) = core.try_borrow_mut() else {
                return;
            };
            let removed = inner.tree.close_cell(self.cell);
            inner.forget(removed);
        }
        super::context::release_parked(&core);
    }
}

/// Mount `content` in table cell `cell` of `core`, in a scope under
/// `parent`. `None` when the table is not in a window.
pub(crate) fn mount_cell(
    core: &Rc<RefCell<CoreInner>>,
    cell: crate::protocol::CellKey,
    parent: Option<Scope>,
    content: Rc<dyn Fn() -> View>,
) -> Option<CellRoot> {
    let window = core.try_borrow().ok()?.window_of_widget(cell.table)?;
    let root = {
        let mut inner = core.borrow_mut();
        let root = inner.alloc_node();
        let key = inner
            .tree
            .create(
                root,
                ElementKind::Column,
                &Style::default(),
                Vec::new(),
                false,
                0,
            )
            .expect("fresh builder node id");
        inner.tree.open_cell(cell, key, window, (0.0, 0.0));
        root
    };
    let root = CellRoot {
        core: Rc::downgrade(core),
        cell,
        root,
        scope: None,
    };
    Some(root.build(parent, content))
}
