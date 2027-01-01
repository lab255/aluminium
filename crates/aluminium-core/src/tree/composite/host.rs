//! The composite host inside the runtime: composite ops, expansion,
//! adoption of slotted client nodes, op themes, and composite events.

use super::build::{Composite, CompositeState, Listened};
use super::record::{
    before_write, counted, hear, is_gated, passes_over, set_record, Stale, Touched,
};
use super::{CompositeKind, ThemeTarget, Value};
use crate::protocol::{Appearance, Size, WidgetId, WindowId};
use crate::protocol::{ColorValue, Prop};
use crate::reactive::{
    batch, create_scope, effect, memo, run_in_scope, scope_is_alive, signal, untrack,
    without_scope, Scope, Signal,
};
use crate::runtime::context::CURRENT_CORE;
use crate::runtime::mount::{set_host, spawn_rebuild_effect, wake};
use crate::runtime::reconcile::reconcile_children;
use crate::runtime::tree::store::{outer_field, LKey, Removed};
use crate::runtime::tree::{
    AppEvent, CallbackId, EventMask, NodeEventKind, NodeId, NodeKind, Op, OpError,
};
use crate::runtime::{CoreInner, FocusHandle, HostRole};
use crate::style::Style;
use crate::theme::{Theme, ThemeScope, ThemeSource};
use crate::view::{
    is_native_control, AdoptDefault, AdoptView, GivenWidth, Handlers, ScopedControl, ScopedView,
    View, ViewNode,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::mem::{discriminant, Discriminant};
use std::rc::{Rc, Weak};

/// The composite host's part of the core's state.
#[derive(Default)]
pub(crate) struct HostState {
    /// Every live composite node.
    pub composites: HashMap<NodeId, Rc<CompositeState>>,
    /// Those that may show another record than the client has.
    pub(super) stale: HashMap<NodeId, Stale>,
    /// The controls in them that the user changed.
    pub(super) touched: HashMap<NodeId, Touched>,
    /// Owns everything the host creates outside a window's builders: the
    /// app theme is provided here, so expansions find it.
    client_scope: Option<Scope>,
    themes: Themes,
    /// Size and appearance of each ops-client window, for what its
    /// composites build (as a builder window's are).
    pub client_windows: HashMap<WindowId, (Signal<Size>, Signal<Appearance>)>,
    /// The scope owning each client window's signals, disposed when it
    /// closes.
    window_scopes: HashMap<WindowId, Scope>,
    /// Per-widget state of detached nodes, until they are attached again.
    parked: HashMap<NodeId, Parked>,
    /// The effect resolving a client node's token style, by node.
    style_scopes: HashMap<NodeId, Scope>,
    /// The props a composite's components gave adopted client nodes (see
    /// [`AdoptView`]), by kind: the client's own `SetProp` takes the kind
    /// back.
    defaulted: HashMap<NodeId, HashSet<Discriminant<Prop>>>,
    /// The defaults each adopted root's latest placement gave (see
    /// [`adopt_defaults`]), re-applied when its subtree changes.
    adopted: HashMap<NodeId, Adopted>,
    /// The client's texts drawn in a disabled section's colour now, each
    /// with the client's own `TextColor` to go back to (see [`redim`]).
    dimmed: HashMap<NodeId, Prop>,
    /// The composite each mounted node is the root of, for composites
    /// rendered as part of the one whose slot holds them (see
    /// [`View::inline`]).
    pub inlined: HashMap<NodeId, NodeId>,
    /// The composite each mounted control is the control of (see
    /// `Interaction::client`).
    controls: Links,
    /// The composites each mounted node is the root of (see
    /// [`View::root_of`]).
    roots: Links,
    /// Scopes to dispose once the core is not borrowed.
    dispose: Vec<Scope>,
    /// Scopes owning signals that live composites may still read (a
    /// removed theme, a closed window's size): disposed once the
    /// composites have re-resolved, after `dispose`.
    retire: Vec<Scope>,
    /// An op theme was added or removed while the core was borrowed.
    epoch_dirty: bool,
    selections: HeldSelections,
    /// The backend has declared its capabilities (or the core started):
    /// until then composites wait, unexpanded, so their controls pick the
    /// backend's tiers rather than the defaults'.
    ready: bool,
}

/// Which composites each mounted node belongs to, and back.
#[derive(Default)]
struct Links {
    of: HashMap<NodeId, Vec<NodeId>>,
    nodes: HashMap<NodeId, Vec<NodeId>>,
}

impl Links {
    /// Link `node` to `ids` alone. Returns whether it was, or is now, linked
    /// to any.
    fn set(&mut self, node: NodeId, ids: &[NodeId]) -> bool {
        let old = match self.of.is_empty() {
            true => None, // an app without an ops client pays nothing
            false => self.of.remove(&node),
        };
        for id in old.iter().flatten() {
            if let Some(nodes) = self.nodes.get_mut(id) {
                nodes.retain(|n| *n != node);
                if nodes.is_empty() {
                    self.nodes.remove(id);
                }
            }
        }
        if !ids.is_empty() {
            self.of.insert(node, ids.to_vec());
            for id in ids {
                self.nodes.entry(*id).or_default().push(node);
            }
        }
        old.is_some() || !ids.is_empty()
    }

    fn of(&self, node: NodeId) -> &[NodeId] {
        self.of.get(&node).map_or(&[], Vec::as_slice)
    }

    fn nodes(&self, id: NodeId) -> Vec<NodeId> {
        self.nodes.get(&id).cloned().unwrap_or_default()
    }
}

#[derive(Default)]
struct Themes {
    app: Option<Signal<Theme>>,
    windows: HashMap<WindowId, Signal<Theme>>,
    nodes: HashMap<NodeId, Signal<Theme>>,
    /// The scope owning each op theme's signal.
    scopes: HashMap<ThemeTarget, Scope>,
    /// Bumped when an op theme is added or removed: composites re-resolve
    /// which theme is theirs.
    epoch: Option<Signal<u64>>,
    /// Bumped when client nodes are attached: token styles re-resolve
    /// which theme is theirs (a node's parents decide it).
    placed: Option<Signal<u64>>,
    /// `Theme::system` for the backend's metrics, for an app without a
    /// theme of its own (as a builder window holds it): new metrics
    /// re-theme what the client built.
    system: Option<Signal<Theme>>,
    /// The targets whose op theme is `ThemeSpec::System`: new metrics
    /// re-theme them too.
    system_targets: HashSet<ThemeTarget>,
}

struct Parked {
    handlers: Option<Handlers>,
    focus: Option<FocusHandle>,
}

// ---------------------------------------------------------------------------
// Scopes and cleanup

/// The host's root scope, created on first use with the app theme in it.
fn client_scope(rc: &Rc<RefCell<CoreInner>>) -> Scope {
    if let Some(scope) = rc.borrow().composite.client_scope {
        if scope_is_alive(scope) {
            return scope;
        }
    }
    let (app, system) = {
        let inner = rc.borrow();
        let app = inner.app.upgrade();
        let themed = app.as_ref().is_some_and(|app| app.theme.is_some());
        let system = (!themed).then(|| crate::runtime::system_theme(&*inner.tree.metrics));
        (app, system)
    };
    let (scope, system) = without_scope(|| {
        create_scope(|| {
            if let Some(app) = &app {
                crate::theme::provide_app_theme(app);
            }
            system.map(|theme| {
                let theme = signal(theme);
                crate::runtime::provide_system_theme(theme);
                theme
            })
        })
    });
    let mut inner = rc.borrow_mut();
    inner.composite.client_scope = Some(scope);
    inner.composite.themes.epoch = None;
    inner.composite.themes.placed = None;
    inner.composite.themes.system = system;
    scope
}

/// The theme epoch signal, created on first use.
fn epoch(rc: &Rc<RefCell<CoreInner>>) -> Signal<u64> {
    if let Some(epoch) = rc.borrow().composite.themes.epoch {
        return epoch;
    }
    let scope = client_scope(rc);
    let epoch = run_in_scope(scope, || signal(0u64));
    rc.borrow_mut().composite.themes.epoch = Some(epoch);
    epoch
}

impl HostState {
    /// Remember that the mounted `node` is the root of the composite `id`,
    /// rendered inline.
    pub fn note_inline(&mut self, node: NodeId, id: NodeId) {
        self.inlined.insert(node, id);
    }

    /// The mounted controls of the composite `id`.
    #[cfg(test)]
    pub fn controls_of(&self, id: NodeId) -> Vec<NodeId> {
        self.controls.nodes(id)
    }

    /// Whether the mounted `node` is the root of the composite `id`.
    pub fn is_root_of(&self, node: NodeId, id: NodeId) -> bool {
        self.roots.of(node).contains(&id)
    }

    /// The reactive scope of a window the ops client opened (W6-A2's
    /// shell ops run in it).
    pub(crate) fn window_scope(&self, window: WindowId) -> Option<Scope> {
        self.window_scopes.get(&window).copied()
    }

    /// The size of a window the ops client opened.
    pub(crate) fn client_window_size(&self, window: WindowId) -> Option<Signal<Size>> {
        self.client_windows.get(&window).map(|(size, _)| *size)
    }

    /// `node` is removed: the callbacks that are to be retired with it, as they
    /// never reached it.
    pub(crate) fn forget_stale(&mut self, node: NodeId) -> impl Iterator<Item = CallbackId> {
        let stale = self.stale.remove(&node);
        stale.into_iter().flat_map(Stale::into_callbacks)
    }

    /// Forget a node the tree removed. Returns slot children to remove with
    /// it (a composite's slots belong to it).
    pub(crate) fn forget_node(&mut self, node: NodeId) -> Vec<NodeId> {
        self.parked.remove(&node);
        self.touched.remove(&node);
        self.defaulted.remove(&node);
        self.adopted.remove(&node);
        self.dimmed.remove(&node);
        self.inlined.remove(&node);
        self.controls.set(node, &[]);
        self.roots.set(node, &[]);
        self.themes.system_targets.remove(&ThemeTarget::Node(node));
        if let Some(scope) = self.style_scopes.remove(&node) {
            self.dispose.push(scope);
        }
        if self.themes.nodes.remove(&node).is_some() {
            self.epoch_dirty = true;
        }
        self.retire_theme(ThemeTarget::Node(node));
        match self.composites.remove(&node) {
            Some(state) => {
                self.dispose.push(state.scope);
                state.slot_children()
            }
            None => Vec::new(),
        }
    }

    /// Keep the per-widget state of a node whose widget was destroyed by a
    /// detach, until it is attached again.
    pub(crate) fn park(
        &mut self,
        node: NodeId,
        handlers: Option<Handlers>,
        focus: Option<FocusHandle>,
    ) {
        if handlers.is_some() || focus.is_some() {
            self.parked.insert(node, Parked { handlers, focus });
        }
    }

    /// A window closed: drop what the host kept for it.
    pub(crate) fn forget_window(&mut self, window: WindowId) {
        self.client_windows.remove(&window);
        if let Some(scope) = self.window_scopes.remove(&window) {
            self.retire.push(scope);
        }
        if self.themes.windows.remove(&window).is_some() {
            self.epoch_dirty = true;
        }
        self.themes
            .system_targets
            .remove(&ThemeTarget::Window(window));
        self.retire_theme(ThemeTarget::Window(window));
    }

    /// Dispose the scope of `target`'s op theme once nothing reads it.
    fn retire_theme(&mut self, target: ThemeTarget) {
        if let Some(scope) = self.themes.scopes.remove(&target) {
            self.retire.push(scope);
        }
    }

    /// The theme signals that follow the platform's metrics: the client's
    /// system theme (if the app has no theme) and every op theme set to
    /// `ThemeSpec::System`.
    pub(crate) fn system_themes(&self) -> Vec<Signal<Theme>> {
        let themes = &self.themes;
        let targets = themes
            .system_targets
            .iter()
            .filter_map(|target| match target {
                ThemeTarget::App => themes.app,
                ThemeTarget::Window(w) => themes.windows.get(w).copied(),
                ThemeTarget::Node(id) => themes.nodes.get(id).copied(),
            });
        themes.system.into_iter().chain(targets).collect()
    }

    /// Everything the host owns, for teardown.
    pub(crate) fn take_scopes(&mut self) -> Vec<Scope> {
        let mut scopes = std::mem::take(&mut self.dispose);
        scopes.append(&mut self.retire);
        scopes.extend(self.client_scope.take());
        scopes
    }
}

/// Dispose what removals left for later and publish op-theme changes; call
/// with the core not borrowed (`release_parked` does).
pub(crate) fn settle(rc: &Rc<RefCell<CoreInner>>) {
    loop {
        let (scopes, bump, retired) = match rc.try_borrow_mut() {
            Ok(mut inner) => {
                let host = &mut inner.composite;
                let bump = std::mem::take(&mut host.epoch_dirty);
                (
                    std::mem::take(&mut host.dispose),
                    bump,
                    std::mem::take(&mut host.retire),
                )
            }
            Err(_) => return,
        };
        if scopes.is_empty() && !bump && retired.is_empty() {
            return;
        }
        for scope in scopes {
            crate::reactive::dispose_scope(scope);
        }
        if bump {
            bump_epoch(rc);
        }
        // The composites that read these have re-resolved.
        for scope in retired {
            crate::reactive::dispose_scope(scope);
        }
    }
}

/// The placement signal, created on first use.
fn placed(rc: &Rc<RefCell<CoreInner>>) -> Signal<u64> {
    if let Some(placed) = rc.borrow().composite.themes.placed {
        return placed;
    }
    let scope = client_scope(rc);
    let placed = run_in_scope(scope, || signal(0u64));
    rc.borrow_mut().composite.themes.placed = Some(placed);
    placed
}

/// Client nodes were attached: token styles re-resolve their theme.
fn bump_placed(rc: &Rc<RefCell<CoreInner>>) {
    if rc.borrow().composite.style_scopes.is_empty() {
        return;
    }
    let placed = placed(rc);
    batch(|| placed.update(|p| *p += 1));
}

fn bump_epoch(rc: &Rc<RefCell<CoreInner>>) {
    let epoch = epoch(rc);
    epoch.update(|e| *e += 1);
}

// ---------------------------------------------------------------------------
// Ops

/// Whether the runtime handles `op` here rather than handing it to the
/// tree as it is.
fn is_host_op(inner: &CoreInner, op: &Op) -> bool {
    let composite = |id: &NodeId| inner.composite.composites.contains_key(id);
    match op {
        Op::CreateNode {
            kind: NodeKind::Composite(_),
            ..
        }
        | Op::SetCompositeProp { .. }
        | Op::InsertSlotChild { .. }
        | Op::SetTheme { .. }
        | Op::RemoveNode { .. }
        | Op::RemoveChildren { .. }
        | Op::CloseWindow { .. }
        | Op::OpenWindow { .. } => true,
        Op::InsertChild { .. } => true,
        // A points-only style still replaces a token style's effect.
        Op::SetStyle { id, style } => {
            composite(id) || style.has_tokens() || inner.composite.style_scopes.contains_key(id)
        }
        Op::Focus { id } | Op::SetText { id, .. } => composite(id),
        // A surface that takes clicks or keys draws its own state, and a
        // composite may be something else for a listener.
        Op::Listen { id, .. } => composite(id) || may_redim(inner, *id),
        Op::SetProp { id, prop } => {
            composite(id)
                || (is_unset(prop) && !inner.composite.adopted.is_empty())
                || inner.composite.defaulted.contains_key(id)
                || inner.composite.dimmed.contains_key(id)
        }
        _ => false,
    }
}

/// Whether the client's `prop` is a name or a description of no text: none
/// of its own.
fn is_unset(prop: &Prop) -> bool {
    matches!(prop,
        Prop::AccessibilityLabel(text) | Prop::AccessibilityHelp(text) if text.is_empty())
}

/// The `selected` writes of one op batch that come before the rows they are
/// of. Each op runs its effects at once, so a selection written before the
/// rows would be refused for rows that are not there yet. It waits for the
/// batch's last write of the same node's rows: the client's selection is
/// the last word, whichever of the two it wrote first.
#[derive(Default)]
pub(crate) struct Selections {
    /// The last write of each node's rows, where the batch has both.
    last_rows: HashMap<NodeId, usize>,
    /// The writes that wait, by the op they wait for.
    waiting: Vec<(usize, Op)>,
}

/// The props that say which rows a list, a table or a sidebar has.
const ROWS: [&str; 3] = ["items", "rows", "footer"];

impl Selections {
    pub(crate) fn of(ops: &[Op]) -> Self {
        let writes = |op: &Op, names: &[&str]| match op {
            Op::SetCompositeProp { id, name, .. } if names.contains(&name.as_str()) => Some(*id),
            Op::Unreadable {
                node,
                prop: Some(name),
                ..
            } if names.contains(&name.as_str()) => *node,
            _ => None,
        };
        // Most batches write no selection.
        if !ops.iter().any(|op| writes(op, &["selected"]).is_some()) {
            return Self::default();
        }
        let rows = |(at, op)| Some((writes(op, &ROWS)?, at));
        Self {
            last_rows: ops.iter().enumerate().filter_map(rows).collect(),
            waiting: Vec::new(),
        }
    }

    /// Whether op `at` is a selection that waits. One the core refuses does
    /// not: it fails in its place.
    pub(crate) fn waits(&mut self, rc: &Rc<RefCell<CoreInner>>, at: usize, op: &Op) -> bool {
        let Op::SetCompositeProp { id, name, value } = op else {
            return false;
        };
        let Some(rows) = self.last_rows.get(id).filter(|rows| **rows > at) else {
            return false;
        };
        let waits = name == "selected"
            && composite_of(&rc.borrow(), *id).is_ok_and(|state| {
                let prop = state.spec.prop(name);
                state.spec.rows.is_some() && prop.is_some_and(|p| p.ty.accepts(value))
            });
        if waits {
            self.waiting.push((*rows, op.clone()));
        }
        waits
    }

    /// `op` is next. A whole record settles the widget's selection: one that the
    /// client wrote before it is written before it.
    pub(crate) fn before(&mut self, rc: &Rc<RefCell<CoreInner>>, op: &Op) {
        let Op::SetRecord { id: widget, .. } = op else {
            return;
        };
        for (rows, op) in &mut self.waiting {
            if matches!(op, Op::SetCompositeProp { id, .. } if id == widget) {
                *rows = usize::MAX;
            }
        }
        self.write(rc, |rows| rows == usize::MAX);
    }

    /// Op `at` is through, carried out or not: write what waited for it.
    pub(crate) fn after(&mut self, rc: &Rc<RefCell<CoreInner>>, at: usize) {
        self.write(rc, |rows| rows == at);
    }

    /// The batch ends before its rows arrive: write all that waits.
    pub(crate) fn end(&mut self, rc: &Rc<RefCell<CoreInner>>) {
        self.write(rc, |_| true);
    }

    fn write(&mut self, rc: &Rc<RefCell<CoreInner>>, now: impl Fn(usize) -> bool) {
        let ready = |(rows, _): &(usize, Op)| now(*rows);
        while let Some(i) = self.waiting.iter().position(ready) {
            let (_, op) = self.waiting.remove(i);
            // It would have been accepted in its place: only a node that is
            // gone since refuses it.
            if !passes_over(rc, &op) {
                let _ = apply_op(rc, op);
            }
        }
    }
}

/// The lists whose selection a batch may have changed. What a list says of
/// its selection within the batch is of a state the client never sees, so
/// nothing is reported until the batch is through ([`hold_selections`]).
#[derive(Default)]
pub(crate) struct HeldSelections {
    held: bool,
    /// Each list, and whether its selection may name rows it does not have.
    touched: Vec<(NodeId, bool)>,
}

/// Run `batch`, then tell the client of each list whose selection is not
/// the one it asked for, once, with what the list has.
pub(crate) fn hold_selections<R>(rc: &Rc<RefCell<CoreInner>>, batch: impl FnOnce() -> R) -> R {
    // The batch that runs already ends with it.
    if std::mem::replace(&mut rc.borrow_mut().composite.selections.held, true) {
        return batch();
    }
    /// Reports go on also after a panic in the app's code.
    struct Release<'a>(&'a Rc<RefCell<CoreInner>>);
    impl Drop for Release<'_> {
        fn drop(&mut self) {
            if let Ok(mut inner) = self.0.try_borrow_mut() {
                let selections = &mut inner.composite.selections;
                selections.held = false;
                selections.touched.clear();
            }
        }
    }
    let release = Release(rc);
    let out = batch();
    let touched = std::mem::take(&mut rc.borrow_mut().composite.selections.touched);
    for (id, unsure) in touched {
        let state = rc.borrow().composite.composites.get(&id).cloned();
        if let Some(state) = state {
            settle_selection(rc, &state, unsure);
        }
    }
    drop(release);
    out
}

/// The selection of the list `id` may be another now. `unsure`: it may name
/// rows the list does not have.
pub(crate) fn selection_touched(core: &Weak<RefCell<CoreInner>>, id: NodeId, unsure: bool) {
    let Some(rc) = core.upgrade() else {
        return;
    };
    let state = {
        let mut inner = rc.borrow_mut();
        let selections = &mut inner.composite.selections;
        if selections.held {
            match selections.touched.iter_mut().find(|(of, _)| *of == id) {
                Some((_, was)) => *was |= unsure,
                None => selections.touched.push((id, unsure)),
            }
            return;
        }
        inner.composite.composites.get(&id).cloned()
    };
    if let Some(state) = state {
        settle_selection(&rc, &state, unsure);
    }
}

/// The list `id` is built, perhaps for the first time since its selection was
/// written. Outside a batch it is only built again, for a theme say.
pub(crate) fn selection_built(core: &Weak<RefCell<CoreInner>>, id: NodeId) {
    let held = |rc: Rc<RefCell<CoreInner>>| rc.borrow().composite.selections.held;
    if core.upgrade().is_some_and(held) {
        selection_touched(core, id, false);
    }
}

/// Compare what the list has selected with what the client last asked for or
/// was told, as sets: a list keeps its keys in the order of its rows. A key it
/// asked for is looked up once (`unchecked`), unless the list had it already,
/// or where the rows are others (`unsure`).
fn settle_selection(rc: &Rc<RefCell<CoreInner>>, state: &CompositeState, unsure: bool) {
    // A whole record settles it, and what the client hears then.
    if is_gated(&rc.borrow(), state.id) {
        return;
    }
    // Not built, or one that does not select: there is nothing to compare.
    let Some(rows) = state.selects.borrow().clone() else {
        return;
    };
    let source = state.bound["selected"];
    let mut has = untrack(|| source.with(selected_keys));
    let mut had = state.had.take();
    if state.spec.rows.is_none() && !had.is_empty() && rows(&had).is_empty() {
        // The user went to a destination that the client was taking away. It
        // has not left the one it chose, which a filter may hide as well.
        had.extend(state.granted.borrow().iter().cloned());
    }
    let asked = state.unchecked.take();
    let asked_anew = asked && !has.iter().all(|key| had.contains(key));
    if (unsure || asked_anew) && !has.is_empty() {
        let kept = rows(&has);
        if kept != has {
            // A key without a row must not select the row that comes later.
            let value = match untrack(|| source.with(|v| matches!(v, Value::List(_)))) {
                true => Value::List(kept.iter().cloned().map(Value::Text).collect()),
                false => kept.first().cloned().map_or(Value::Null, Value::Text),
            };
            batch(|| source.set(value));
            has = kept;
        }
    }
    let same = {
        let asked = state.asked.borrow();
        *asked == has || {
            let set = |keys: &[String]| keys.iter().cloned().collect::<HashSet<_>>();
            set(&asked) == set(&has)
        }
    };
    if asked {
        *state.granted.borrow_mut() = has.clone();
    }
    if !same {
        *state.asked.borrow_mut() = has.clone();
        emit(&Rc::downgrade(rc), state.id, NodeEventKind::Selected(has));
    }
}

/// The keys in the value of a `selected` prop: a list of them, or one.
fn selected_keys(value: &Value) -> Vec<String> {
    let text = |value: &Value| match value {
        Value::Text(key) => Some(key.clone()),
        _ => None,
    };
    match value {
        Value::List(keys) => keys.iter().filter_map(text).collect(),
        one => text(one).into_iter().collect(),
    }
}

/// Apply one client op in the runtime: composite and theme ops here, the
/// rest in the tree, then expand what got attached.
pub(crate) fn apply_op(rc: &Rc<RefCell<CoreInner>>, op: Op) -> Result<(), OpError> {
    before_write(rc, &op);
    let op = match op {
        Op::SetRecord { .. } => return set_record(rc, op),
        Op::Unreadable { error, .. } => return Err(OpError::Unreadable(error)),
        op => op,
    };
    // The app shell and the cell ops (W6-A2).
    if crate::runtime::shell_ops::handles(&op) {
        return crate::runtime::shell_ops::apply(rc, op);
    }
    // A cell grid node is the `CellGrid` composite (W6-D).
    if let Op::CreateNode {
        id,
        kind: NodeKind::CellGrid,
    } = op
    {
        create(rc, id, CompositeKind::named("CellGrid"))?;
        // Its screen exists from now on, so frames written before it is
        // attached show when it is.
        let state = composite_of(&rc.borrow(), id)?;
        super::kinds::cells::prepare(rc, &state);
        return Ok(());
    }
    if !is_host_op(&rc.borrow(), &op) {
        return rc.borrow_mut().tree.apply_client_op(op);
    }
    match op {
        Op::CreateNode {
            id,
            kind: NodeKind::Composite(kind),
        } => create(rc, id, kind),
        Op::SetCompositeProp { id, name, value } => set_prop(rc, id, &name, value),
        Op::InsertSlotChild {
            parent,
            slot,
            child,
            before,
        } => {
            insert_slot_child(rc, parent, &slot, child, before)?;
            bump_placed(rc);
            Ok(())
        }
        Op::InsertChild {
            parent,
            child,
            before,
        } => {
            let first_slot = {
                let inner = rc.borrow();
                owned(&inner, parent)?;
                inner
                    .composite
                    .composites
                    .get(&parent)
                    .map(|s| s.spec.slots.first().map(|slot| slot.name))
            };
            let result = match first_slot {
                Some(Some(slot)) => insert_slot_child(rc, parent, slot, child, before),
                Some(None) => Err(OpError::UnknownSlot {
                    id: parent,
                    slot: String::new(),
                }),
                None => {
                    rc.borrow_mut().tree.apply_client_op(Op::InsertChild {
                        parent,
                        child,
                        before,
                    })?;
                    expand_attached(rc);
                    // Into an adopted subtree: the defaults around it reach
                    // the new nodes (and may move to a new first control).
                    let mut inner = rc.borrow_mut();
                    readopt_around(&mut inner, child);
                    redim(&mut inner, child);
                    Ok(())
                }
            };
            if result.is_ok() {
                bump_placed(rc);
            }
            result
        }
        Op::OpenWindow {
            window,
            options,
            root,
        } => {
            rc.borrow_mut().tree.apply_client_op(Op::OpenWindow {
                window,
                options: options.clone(),
                root,
            })?;
            let parent = client_scope(rc);
            let (scope, signals) = run_in_scope(parent, || {
                create_scope(|| {
                    (
                        signal(Size {
                            width: options.width,
                            height: options.height,
                        }),
                        signal(Appearance::Light),
                    )
                })
            });
            let mut inner = rc.borrow_mut();
            inner.composite.client_windows.insert(window, signals);
            inner.composite.window_scopes.insert(window, scope);
            drop(inner);
            // W6-A2: an overlay layer after the client's content, so dialogs
            // and toasts the client shows have somewhere to go.
            crate::runtime::overlay::create_client_layer(rc, window, root);
            crate::runtime::shell_ops::name_app(rc, &options.title);
            expand_attached(rc);
            bump_placed(rc);
            Ok(())
        }
        Op::RemoveNode { id } => {
            let removed = {
                let mut inner = rc.borrow_mut();
                let key = owned(&inner, id)?;
                if inner.tree.nodes[key].is_root {
                    return Err(OpError::IsWindowRoot(id));
                }
                // A slotted node leaves its slot (and its owner re-renders).
                let owner = inner.tree.nodes[key].slot_owner.take();
                if let Some(owner) = owner {
                    if let Some(state) = inner.composite.composites.get(&owner).cloned() {
                        for (_, children) in state.slots.borrow_mut().iter_mut() {
                            children.retain(|c| *c != id);
                        }
                        drop(inner);
                        bump(rc, owner);
                        inner = rc.borrow_mut();
                    }
                }
                // The owner's re-render may already have removed it (it is
                // no longer slotted, so its expansion did not rescue it).
                match inner.tree.key(id) {
                    Ok(key) => inner.tree.remove(key),
                    Err(_) => Removed::default(),
                }
            };
            rc.borrow_mut().forget(removed);
            crate::runtime::context::release_parked(rc);
            Ok(())
        }
        Op::RemoveChildren { id, also } => {
            let within = {
                let inner = rc.borrow();
                let key = owned(&inner, id)?;
                match inner.composite.composites.get(&id) {
                    Some(state) => state.slot_children(),
                    None => {
                        let children = inner.tree.nodes[key].children.iter();
                        children.map(|key| inner.tree.nodes[*key].id).collect()
                    }
                }
            };
            for node in within.into_iter().chain(also) {
                let goes = {
                    let inner = rc.borrow();
                    // The core's own (a window's layer for dialogs) stay, and
                    // so does what `id` is in.
                    owned(&inner, node).is_ok_and(|key| {
                        let itself = inner.tree.key(id);
                        !inner.tree.nodes[key].is_root
                            && !itself.is_ok_and(|id| inner.tree.is_within(id, key))
                    })
                };
                if goes {
                    apply_op(rc, Op::RemoveNode { id: node })?;
                }
            }
            Ok(())
        }
        Op::CloseWindow { window } => {
            let stale = {
                let mut inner = rc.borrow_mut();
                match inner.tree.window(window) {
                    None => return Err(OpError::UnknownWindow(window)),
                    Some(w) if !w.client => return Err(OpError::WindowNotOwned(window)),
                    Some(_) => {}
                }
                inner.composite.forget_window(window);
                crate::runtime::overlay::forget_window(&mut inner.presentation, window);
                let removed = inner.tree.close_window(window);
                inner.forget(removed);
                // Its alerts, file dialogs and context menu, as for a
                // window of the builder layer (`UiCore::close_window`): a
                // completion that still comes is for nobody.
                inner.park_file_dialogs(window);
                crate::view::presentation::window_closed(&mut *inner, window)
            };
            crate::runtime::shell_ops::forget_window(rc, window);
            crate::runtime::context::release_parked(rc);
            for scope in stale {
                crate::reactive::dispose_scope(scope);
            }
            crate::runtime::context::release_parked(rc);
            Ok(())
        }
        Op::SetStyle { id, style } => set_style(rc, id, style),
        Op::SetProp { id, prop } if rc.borrow().composite.composites.contains_key(&id) => {
            set_client_prop(rc, id, prop)
        }
        Op::SetProp { id, prop } => {
            // The client's own value: no longer a default.
            let mut inner = rc.borrow_mut();
            if let Some(kinds) = inner.composite.defaulted.get_mut(&id) {
                kinds.remove(&discriminant(&prop));
            }
            let color = matches!(prop, Prop::TextColor(_));
            let unset = is_unset(&prop).then(|| discriminant(&prop));
            inner.tree.apply_client_op(Op::SetProp { id, prop })?;
            if let Some(kind) = unset {
                // What a component around it gives comes back.
                if let Ok(key) = inner.tree.key(id) {
                    let applied = &mut inner.tree.nodes[key].applied_props;
                    applied.retain(|p| discriminant(p) != kind);
                }
                readopt_around(&mut inner, id);
            }
            // A new colour of the client's own, for when its section is
            // enabled again.
            if color && inner.composite.dimmed.remove(&id).is_some() {
                redim(&mut inner, id);
            }
            Ok(())
        }
        Op::Listen { id, events } => {
            let mut inner = rc.borrow_mut();
            inner.tree.apply_client_op(Op::Listen { id, events })?;
            redim(&mut inner, id);
            if events.contains(EventMask::DOWNLOADS)
                && inner
                    .composite
                    .composites
                    .get(&id)
                    .is_some_and(|s| s.spec.name == "WebView")
            {
                let supported = inner.capabilities.web_downloads;
                crate::view::chrome::require(
                    &mut *inner,
                    supported,
                    "web_downloads",
                    "web downloads",
                );
            }
            let batch = inner.presentation.chrome.batches;
            let Some(state) = inner.composite.composites.get(&id) else {
                return Ok(());
            };
            state.listening.set(events);
            let heard = state.activation_heard(events);
            match state.listened(events, batch) {
                Listened::Same => drop(inner),
                Listened::Rebuild => {
                    drop(inner);
                    bump(rc, id);
                }
                Listened::TooLate(instead) => {
                    #[cfg(test)]
                    LATE_LISTENERS.with(|n| n.set(n.get() + 1));
                    if cfg!(debug_assertions) {
                        eprintln!(
                            "aluminium: node {} ({}) got its listener after it was shown, \
                             which does nothing: {instead}",
                            id.0, state.spec.name
                        );
                    }
                    drop(inner);
                }
            }
            if let Some((signal, now)) = heard {
                signal.set(now);
            }
            Ok(())
        }
        Op::Focus { id } => focus(rc, id),
        Op::SetText { id, text, seq } => set_text(rc, id, text, seq),
        Op::SetTheme { target, theme } => set_theme(rc, target, theme),
        other => rc.borrow_mut().tree.apply_client_op(other),
    }
}

/// Focus a composite: the control its kind bound its focus handle to
/// (wherever it rendered, inlined in an owner too), else the first
/// focusable widget of its expansion. A control not mounted yet takes
/// focus when it is.
fn focus(rc: &Rc<RefCell<CoreInner>>, id: NodeId) -> Result<(), OpError> {
    let state = composite_of(&rc.borrow(), id)?;
    let mut inner = rc.borrow_mut();
    match focus_target(&inner, &state) {
        Some(widget) => {
            let target = crate::tree::store::FocusTarget::Widget(widget);
            inner.tree.ask_focus(target);
        }
        // A control not mounted yet takes focus when it is.
        None => {
            drop(inner);
            state.focus.focus();
        }
    }
    Ok(())
}

/// The widget `Focus` on a composite reaches: the control its kind bound,
/// else the first focusable widget of its expansion, else (a composite
/// its owner reads as data, a `Field` in a `Form`) the first its slots'
/// nodes reach, in order.
fn focus_target(inner: &CoreInner, state: &CompositeState) -> Option<crate::protocol::WidgetId> {
    if let Some(widget) = state.focus.widget() {
        return Some(widget);
    }
    if let Ok(key) = inner.tree.key(state.id) {
        if let Some(widget) = first_focusable(inner, key) {
            return Some(widget);
        }
    }
    state
        .slots
        .borrow()
        .iter()
        .flat_map(|(_, c)| c.clone())
        .find_map(|child| match inner.composite.composites.get(&child) {
            Some(child) => focus_target(inner, child),
            None => inner
                .tree
                .key(child)
                .ok()
                .and_then(|key| first_focusable(inner, key)),
        })
}

/// The editor a text composite renders, with its node, if mounted.
fn editor(inner: &CoreInner, state: &CompositeState) -> Option<(WidgetId, LKey)> {
    let widget = state.focus.widget()?;
    let key = *inner.tree.widget_lookup.get(&widget)?;
    Some((widget, key))
}

/// `Op::SetText` on a text composite: the client's answer to the edit
/// `seq`. Written to the bound `text` unless the user has edited the
/// editor since (the client is answering stale text), as for a primitive.
fn set_text(
    rc: &Rc<RefCell<CoreInner>>,
    id: NodeId,
    text: String,
    seq: u64,
) -> Result<(), OpError> {
    let state = composite_of(&rc.borrow(), id)?;
    let Some(signal) = state.bound.get("text").copied() else {
        return Err(OpError::UnknownProp {
            id,
            name: "text".to_string(),
        });
    };
    let current = public_seq(&rc.borrow(), &state);
    if seq < current.unwrap_or(0) {
        return Ok(());
    }
    let value = Value::Text(text);
    if untrack(|| signal.with(|v| *v != value)) {
        batch(|| signal.set(value));
    }
    Ok(())
}

/// A text kind's public edit count, following its editor across
/// replacements (see [`EditCount`]); `None` with no editor mounted.
fn public_seq(inner: &CoreInner, state: &CompositeState) -> Option<u64> {
    let (widget, key) = editor(inner, state)?;
    let own = inner.tree.nodes[key].text_seq;
    let mut count = state.edits.get();
    if count.widget != Some(widget) {
        // A new editor's own count started at 0 when it was mounted;
        // this may be its first edit seen.
        count = super::build::EditCount {
            widget: Some(widget),
            at_bind: 0,
            base: count.last,
            last: count.last,
        };
    }
    count.last = count.base + own.saturating_sub(count.at_bind);
    state.edits.set(count);
    Some(count.last)
}

/// The client has heard of `seq` edits of a text kind, and no more: the next one
/// is counted from there.
pub(super) fn recount(inner: &CoreInner, state: &CompositeState, seq: u64) {
    let editor = editor(inner, state);
    state.edits.set(super::build::EditCount {
        widget: editor.map(|(widget, _)| widget),
        at_bind: editor.map_or(0, |(_, key)| inner.tree.nodes[key].text_seq),
        base: seq,
        last: seq,
    });
}

/// The key of a node the client owns.
fn owned(inner: &CoreInner, id: NodeId) -> Result<LKey, OpError> {
    if id.0 >= NodeId::RESERVED {
        return Err(OpError::ReservedId(id));
    }
    inner.tree.key(id)
}

pub(super) fn composite_of(inner: &CoreInner, id: NodeId) -> Result<Rc<CompositeState>, OpError> {
    owned(inner, id)?;
    inner
        .composite
        .composites
        .get(&id)
        .cloned()
        .ok_or(OpError::NotAComposite(id))
}

fn create(rc: &Rc<RefCell<CoreInner>>, id: NodeId, kind: CompositeKind) -> Result<(), OpError> {
    let spec = kind.spec().ok_or(OpError::UnknownComposite(kind))?;
    {
        let mut inner = rc.borrow_mut();
        if id.0 >= NodeId::RESERVED {
            return Err(OpError::ReservedId(id));
        }
        if inner.tree.retired.contains(&id) {
            return Err(OpError::DuplicateNode(id));
        }
        let key = inner.tree.create(
            id,
            crate::view::ElementKind::Column,
            &Style::default(),
            Vec::new(),
            false,
            0,
        )?;
        inner.tree.nodes[key].composite = true;
        inner.tree.set_layout_transparent(key, true);
    }
    let parent = client_scope(rc);
    let (scope, (bound, version, style)) = run_in_scope(parent, || {
        create_scope(|| {
            let bound: HashMap<&'static str, Signal<Value>> = spec
                .props
                .iter()
                .filter(|p| p.bound || p.live)
                .map(|p| (p.name, signal(Value::Null)))
                .collect();
            let versions = (signal(0u64), signal(0u64));
            (bound, versions, signal(Style::default()))
        })
    });
    let (version, streamed) = version;
    let state = Rc::new(CompositeState {
        id,
        spec,
        props: RefCell::new(HashMap::new()),
        bound,
        version,
        slots: RefCell::new(spec.slots.iter().map(|s| (s.name, Vec::new())).collect()),
        owner: Cell::new(None),
        scope,
        style,
        outer: RefCell::new(None),
        client_props: RefCell::new(Vec::new()),
        listening: Rc::new(Cell::new(EventMask::NONE)),
        focus: FocusHandle::new(),
        data: Cell::new(false),
        edits: Cell::new(Default::default()),
        queue: RefCell::new(Vec::new()),
        streamed,
        kept: RefCell::new(HashMap::new()),
        on_another: RefCell::new(None),
        asked: RefCell::default(),
        unchecked: Cell::new(false),
        had: RefCell::default(),
        granted: RefCell::default(),
        selects: RefCell::new(None),
        subjects: Rc::default(),
        unavailable: Cell::new(false),
    });
    rc.borrow_mut().composite.composites.insert(id, state);
    Ok(())
}

/// The prop with which a client says that a node of a kind without a record
/// (a cell grid, say) stands for something else from now on, though it stays:
/// a number of the client's, which its events name from then on
/// (`AppEvent::Node`). A kind with a record has it in [`Op::SetRecord`].
pub(super) const SUBJECT: &str = "subject";

/// [`SUBJECT`] of a client that cannot tell whether it is something else.
pub(super) const MAYBE_SUBJECT: &str = "maybeSubject";

/// The composite `id` of the core that is current.
fn current_composite(id: NodeId) -> Option<Rc<CompositeState>> {
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone());
    let core = core.and_then(|core| core.upgrade())?;
    let state = core.borrow().composite.composites.get(&id).cloned();
    state
}

/// Run `f` when the client says that its node `id` stands for something else.
pub(crate) fn on_another_subject(id: NodeId, f: Rc<dyn Fn()>) {
    if let Some(state) = current_composite(id) {
        let before = state.on_another.replace(Some(f));
        drop(before);
    }
}

/// How often the client has said that its node `id` stands for something
/// else, as that goes on.
pub(crate) fn subjects_of(id: NodeId) -> Option<Rc<Cell<u64>>> {
    current_composite(id).map(|state| state.subjects.clone())
}

/// The composite `state` stands for something else: what the user opened on it
/// acts on what it stood for, so that closes, with nothing chosen. `maybe`: the
/// client cannot tell, so the views in rows stay, with what the user is typing
/// there ([`Op::SetRecord`]).
pub(super) fn another_subject(rc: &Rc<RefCell<CoreInner>>, state: &CompositeState, maybe: bool) {
    state.subjects.set(state.subjects.get() + 1);
    let menu = {
        let inner = rc.borrow();
        let widget = inner.presentation.menu_widget();
        widget.filter(|widget| is_part_of(&inner, *widget, state.id))
    };
    if let Some(widget) = menu {
        let handle = crate::runtime::context::host_handle(rc);
        crate::view::presentation::close_menu_of(&handle, widget);
    }
    if maybe && state.spec.rows.is_some() {
        return;
    }
    let close = state.on_another.borrow().clone();
    if let Some(close) = close {
        batch(|| close());
    }
}

/// Whether `widget` is in what the composite `id` renders.
fn is_part_of(inner: &CoreInner, widget: WidgetId, id: NodeId) -> bool {
    let tree = &inner.tree;
    let node = tree.node_of(widget).and_then(|node| tree.key(node).ok());
    let mut nodes = std::iter::successors(node, |node| tree.nodes[*node].parent);
    nodes.any(|node| {
        let node = tree.nodes[node].id;
        node == id || inner.composite.is_root_of(node, id)
    })
}

pub(super) fn set_prop(
    rc: &Rc<RefCell<CoreInner>>,
    id: NodeId,
    name: &str,
    value: Value,
) -> Result<(), OpError> {
    let state = composite_of(&rc.borrow(), id)?;
    if name == SUBJECT || name == MAYBE_SUBJECT {
        if !state.spec.record.is_empty() {
            let why = format!("{}: {name} comes with the record", state.spec.name);
            return Err(OpError::BadRecord(why));
        }
        let Value::Int(number @ 0..) = value else {
            return Err(OpError::BadPropValue {
                id,
                name: name.to_string(),
            });
        };
        rc.borrow_mut()
            .shell_ops
            .set_subject(id, number.unsigned_abs());
        another_subject(rc, &state, name == MAYBE_SUBJECT);
        return Ok(());
    }
    let Some(spec) = state.spec.prop(name) else {
        return Err(OpError::UnknownProp {
            id,
            name: name.to_string(),
        });
    };
    if !spec.ty.accepts(&value) {
        return Err(OpError::BadPropValue {
            id,
            name: name.to_string(),
        });
    }
    let selected = name == "selected";
    if selected || ROWS.contains(&name) {
        if selected {
            if !state.unchecked.replace(true) {
                let source = state.bound["selected"];
                *state.had.borrow_mut() = untrack(|| source.with(selected_keys));
            }
            *state.asked.borrow_mut() = selected_keys(&value);
        }
        // A list that builds the visible rows drops a selected row that goes
        // by itself: an edit of a long one need not look at every row. A
        // sidebar whose items are filtered stays at its destination, and
        // shows it when it is among them again.
        let unsure = !selected
            && state.spec.rows.is_some()
            && state.value("buildRows") != Value::Text("Visible".into());
        selection_touched(&Rc::downgrade(rc), id, unsure);
    }
    // Rows are made as they are written, not when the node is shown: what
    // they name is the core's to retire from now on.
    if let Some(rows) = state.spec.rows {
        let edits = spec.edits.is_some();
        let edited = |p: &super::PropSpec| p.edits == Some(spec.name);
        if edits || state.spec.props.iter().any(edited) {
            let write = match edits {
                true => super::build::RowsWrite::Edits(value),
                false => super::build::RowsWrite::Items(value),
            };
            let composite = Composite {
                state,
                core: Rc::downgrade(rc),
            };
            return match rows(&composite, write) {
                true => Ok(()),
                false => Err(OpError::BadPropValue {
                    id,
                    name: name.to_string(),
                }),
            };
        }
    }
    if spec.stream {
        state.queue.borrow_mut().push((spec.name, value));
        batch(|| state.streamed.update(|n| *n += 1));
        return Ok(());
    }
    match state.bound.get(spec.name) {
        Some(signal) => {
            let old = untrack(|| signal.get());
            if old != value {
                // An unset colour is no prop at all, so setting or clearing
                // one changes what the kind builds; a new colour does not.
                let rebuild = spec.ty == super::PropType::Color
                    && (old == Value::Null) != (value == Value::Null);
                batch(|| {
                    signal.set(value);
                    if rebuild {
                        bump(rc, id);
                    }
                });
            }
        }
        None => {
            let changed = state.props.borrow().get(spec.name) != Some(&value);
            if changed {
                state.props.borrow_mut().insert(spec.name, value);
                bump(rc, id);
            }
        }
    }
    Ok(())
}

/// `Op::SetProp` on a composite: a widget prop for the control its kind
/// builds, over the kind's own. A prop the kind does not take is an error.
fn set_client_prop(rc: &Rc<RefCell<CoreInner>>, id: NodeId, prop: Prop) -> Result<(), OpError> {
    let state = composite_of(&rc.borrow(), id)?;
    let known = super::build::client_prop_name(&prop);
    if known.is_none_or(|name| !state.spec.client_props.contains(&name)) {
        // The variant's name, which `Debug` starts with.
        let debug = format!("{prop:?}");
        let name = debug
            .split(|c: char| !c.is_alphanumeric())
            .next()
            .unwrap_or_default();
        return Err(OpError::UnknownProp {
            id,
            name: name.to_string(),
        });
    }
    let kind = discriminant(&prop);
    let hides = matches!(prop, Prop::Hidden(_));
    {
        let mut props = state.client_props.borrow_mut();
        match props.iter_mut().find(|p| discriminant(*p) == kind) {
            Some(p) if *p == prop => return Ok(()),
            Some(p) => *p = prop,
            None => props.push(prop),
        }
    }
    // Straight to what is mounted. One that is not yet gets them when it is.
    let mut inner = rc.borrow_mut();
    if hides {
        for node in inner.composite.roots.nodes(id) {
            inner.sync_veil(node);
        }
    } else {
        for node in inner.composite.controls.nodes(id) {
            inner.sync_client_props(node);
        }
    }
    Ok(())
}

/// Re-render the composite `id`: bump its version and its owners', up to
/// the composite that renders them all.
pub(crate) fn bump(rc: &Rc<RefCell<CoreInner>>, id: NodeId) {
    let mut chain = Vec::new();
    {
        let inner = rc.borrow();
        let mut cursor = Some(id);
        while let Some(node) = cursor {
            let Some(state) = inner.composite.composites.get(&node) else {
                break;
            };
            chain.push(state.version);
            cursor = state.owner.get();
        }
    }
    batch(|| {
        for version in chain {
            version.update(|v| *v += 1);
        }
    });
}

fn insert_slot_child(
    rc: &Rc<RefCell<CoreInner>>,
    parent: NodeId,
    slot: &str,
    child: NodeId,
    before: Option<NodeId>,
) -> Result<(), OpError> {
    let state = composite_of(&rc.borrow(), parent)?;
    let Some(slot_spec) = state.spec.slot(slot) else {
        return Err(OpError::UnknownSlot {
            id: parent,
            slot: slot.to_string(),
        });
    };
    {
        let mut inner = rc.borrow_mut();
        let child_key = owned(&inner, child)?;
        let parent_key = inner.tree.key(parent)?;
        let cannot = OpError::CannotInsert { parent, child };
        let node = &inner.tree.nodes[child_key];
        let in_this_slot =
            node.slot_owner == Some(parent) && state.slot(slot_spec.name).contains(&child);
        if node.is_root || (!in_this_slot && (node.parent.is_some() || node.slot_owner.is_some())) {
            return Err(cannot);
        }
        if inner.tree.is_within(parent_key, child_key) {
            return Err(cannot);
        }
        let mut slots = state.slots.borrow_mut();
        let children = &mut slots
            .iter_mut()
            .find(|(n, _)| *n == slot_spec.name)
            .expect("declared slot")
            .1;
        if let Some(b) = before {
            if b != child && !children.contains(&b) {
                return Err(OpError::NotAChild { parent, child: b });
            }
        }
        // Before itself: where it is, as for a primitive `InsertChild`.
        if in_this_slot && before == Some(child) {
            return Ok(());
        }
        let old = children.clone();
        children.retain(|c| *c != child);
        let at = match before {
            Some(b) if b != child => children.iter().position(|c| *c == b).expect("checked"),
            _ => children.len(),
        };
        children.insert(at, child);
        if in_this_slot && *children == old {
            return Ok(()); // already there
        }
        drop(slots);
        inner.tree.nodes[child_key].slot_owner = Some(parent);
        if let Some(child_state) = inner.composite.composites.get(&child) {
            child_state.owner.set(Some(parent));
        }
    }
    bump(rc, parent);
    Ok(())
}

fn set_style(rc: &Rc<RefCell<CoreInner>>, id: NodeId, style: Style) -> Result<(), OpError> {
    let composite = {
        let inner = rc.borrow();
        owned(&inner, id)?;
        inner.composite.composites.get(&id).cloned()
    };
    if let Some(state) = &composite {
        if !state.spec.outer_layout {
            return match outer_field(&style) {
                Some(name) => Err(OpError::UnknownProp {
                    id,
                    name: name.to_string(),
                }),
                None => Ok(()),
            };
        }
        if state.style.with_untracked(|s| *s == style) {
            return Ok(());
        }
        rc.borrow_mut().unstack_around_client(id);
        // Its effects lay it over what is mounted (`lay_client_style`).
        state.style.set(style);
        return Ok(());
    }
    // A token-valued style: resolved against the node's theme, and again
    // when that theme changes.
    let old = rc.borrow_mut().composite.style_scopes.remove(&id);
    if let Some(scope) = old {
        crate::reactive::dispose_scope(scope);
    }
    if !style.has_tokens() {
        // Points only: nothing to resolve or follow.
        return rc
            .borrow_mut()
            .tree
            .apply_client_op(Op::SetStyle { id, style });
    }
    let parent = client_scope(rc);
    let epoch = epoch(rc);
    let placed = placed(rc);
    let weak = Rc::downgrade(rc);
    let around = run_in_scope(parent, crate::theme::use_theme);
    let (scope, ()) = run_in_scope(parent, || {
        create_scope(|| {
            effect(move || {
                epoch.get();
                placed.get();
                let Some(rc) = weak.upgrade() else { return };
                let theme = resolve_theme(&rc, id, &around);
                let resolved = style.resolved(&theme);
                let borrowed = rc.try_borrow_mut();
                if let Ok(mut inner) = borrowed {
                    if let Ok(key) = inner.tree.key(id) {
                        let kind = inner.tree.nodes[key].kind;
                        let style = crate::runtime::tree::apply::client_style(kind, resolved);
                        inner.tree.set_style(key, kind, &style);
                    }
                }
            });
        })
    });
    rc.borrow_mut().composite.style_scopes.insert(id, scope);
    Ok(())
}

fn set_theme(
    rc: &Rc<RefCell<CoreInner>>,
    target: ThemeTarget,
    spec: super::ThemeSpec,
) -> Result<(), OpError> {
    // Validate the target first.
    {
        let inner = rc.borrow();
        match target {
            ThemeTarget::App => {}
            ThemeTarget::Window(window) => match inner.tree.window(window) {
                None => return Err(OpError::UnknownWindow(window)),
                Some(w) if !w.client => return Err(OpError::WindowNotOwned(window)),
                Some(_) => {}
            },
            ThemeTarget::Node(id) => {
                owned(&inner, id)?;
            }
        }
    }
    let theme = {
        let _core = crate::runtime::context::CurrentCoreGuard::enter(rc);
        spec.build()
    };
    {
        let targets = &mut rc.borrow_mut().composite.themes.system_targets;
        match spec {
            super::ThemeSpec::System => targets.insert(target),
            _ => targets.remove(&target),
        };
    }
    let existing = {
        let inner = rc.borrow();
        let themes = &inner.composite.themes;
        match target {
            ThemeTarget::App => themes.app,
            ThemeTarget::Window(w) => themes.windows.get(&w).copied(),
            ThemeTarget::Node(id) => themes.nodes.get(&id).copied(),
        }
    };
    let structural = match (existing, theme) {
        // Same target, new theme: the signal carries it.
        (Some(signal), Some(theme)) => {
            batch(|| signal.set(theme));
            false
        }
        (None, None) => false,
        (Some(_), None) => {
            let mut inner = rc.borrow_mut();
            inner.composite.retire_theme(target);
            let themes = &mut inner.composite.themes;
            match target {
                ThemeTarget::App => themes.app = None,
                ThemeTarget::Window(w) => {
                    themes.windows.remove(&w);
                }
                ThemeTarget::Node(id) => {
                    themes.nodes.remove(&id);
                }
            }
            true
        }
        (None, Some(theme)) => {
            let parent = client_scope(rc);
            let (scope, signal) = run_in_scope(parent, || create_scope(|| signal(theme)));
            let mut inner = rc.borrow_mut();
            inner.composite.themes.scopes.insert(target, scope);
            let themes = &mut inner.composite.themes;
            match target {
                ThemeTarget::App => themes.app = Some(signal),
                ThemeTarget::Window(w) => {
                    themes.windows.insert(w, signal);
                }
                ThemeTarget::Node(id) => {
                    themes.nodes.insert(id, signal);
                }
            }
            true
        }
    };
    if structural {
        // A composite rendered inside another wraps itself in its own
        // theme only while it has one: re-render it.
        if let ThemeTarget::Node(id) = target {
            if rc.borrow().composite.composites.contains_key(&id) {
                bump(rc, id);
            }
        }
        batch(|| bump_epoch(rc));
        settle(rc);
    }
    Ok(())
}

/// The theme for node `id`: the nearest op theme on it or above it (its
/// parents, and the composites whose slots hold them), else its window's,
/// else the app's op theme, else `around` (the app's own theme).
fn resolve_theme(
    rc: &Rc<RefCell<CoreInner>>,
    id: NodeId,
    around: &crate::theme::ThemeHandle,
) -> Theme {
    let found = rc
        .try_borrow()
        .ok()
        .and_then(|inner| op_theme_of_node(&inner, id));
    match found {
        Some(signal) => signal.get(),
        None => around.with(Theme::clone),
    }
}

/// The op theme in effect at node `id` (see [`resolve_theme`]).
pub(crate) fn op_theme_of_node(inner: &CoreInner, id: NodeId) -> Option<Signal<Theme>> {
    let themes = &inner.composite.themes;
    let tree = &inner.tree;
    let mut cursor = tree.key(id).ok();
    while let Some(key) = cursor {
        let node = &tree.nodes[key];
        if let Some(signal) = themes.nodes.get(&node.id) {
            return Some(*signal);
        }
        // The composite whose slot holds it comes before the node it is
        // mounted in: a composite drawn inside another has no node of its
        // own there, so the way up through parents would miss its theme.
        let owner = node.slot_owner.and_then(|o| tree.ids.get(&o).copied());
        cursor = owner.or(node.parent);
    }
    op_theme_of_window(inner, tree.window_of(id))
}

/// The op theme of `window`, else the op theme of the app.
pub(crate) fn op_theme_of_window(
    inner: &CoreInner,
    window: Option<WindowId>,
) -> Option<Signal<Theme>> {
    let themes = &inner.composite.themes;
    window
        .and_then(|w| themes.windows.get(&w).copied())
        .or(themes.app)
}

// ---------------------------------------------------------------------------
// Expansion

/// Expand every composite the tree attached since the last call that is
/// not expanded yet, and rebuild every host that was to be rebuilt while it
/// was in no window.
pub(crate) fn expand_attached(rc: &Rc<RefCell<CoreInner>>) {
    if !rc.borrow().composite.ready {
        return; // `ready` expands what attached meanwhile
    }
    loop {
        let (attached, woken) = {
            let tree = &mut rc.borrow_mut().tree;
            (
                std::mem::take(&mut tree.attached_composites),
                std::mem::take(&mut tree.woken),
            )
        };
        if attached.is_empty() && woken.is_empty() {
            return;
        }
        if !woken.is_empty() {
            wake(rc, woken);
        }
        for id in attached {
            let state = {
                let inner = rc.borrow();
                if inner.hosts.contains_key(&id) {
                    continue; // already expanded (re-attached after a move)
                }
                inner.composite.composites.get(&id).cloned()
            };
            if let Some(state) = state {
                expand(rc, state);
            }
        }
    }
}

/// Install the effect that renders a composite in its host node.
fn expand(rc: &Rc<RefCell<CoreInner>>, state: Rc<CompositeState>) {
    let id = state.id;
    set_host(rc, id, HostRole::Composite);
    let epoch = epoch(rc);
    let weak = Rc::downgrade(rc);
    run_in_scope(state.scope, || {
        spawn_rebuild_effect(rc, id, move |rc, host| {
            state.version.get();
            let is_root = rc
                .borrow()
                .tree
                .key(host)
                .is_ok_and(|k| rc.borrow().tree.nodes[k].is_root);
            let around = crate::theme::use_theme();
            let weak = weak.clone();
            let theme = memo(move || {
                epoch.get();
                match weak.upgrade() {
                    Some(rc) => resolve_theme(&rc, id, &around),
                    None => around.with(Theme::clone),
                }
            });
            let composite = Composite {
                state: state.clone(),
                core: Rc::downgrade(rc),
            };
            let view: View = ThemeScope::new_with(ThemeSource::from(theme), move || {
                let view = render(&composite);
                if is_root {
                    crate::layout::fill_window(view)
                } else {
                    view
                }
            })
            .into();
            reconcile_children(rc, host, vec![view]);
            expand_attached(rc);
        });
    });
}

impl CoreInner {
    /// `node` is now the control of the composite `client`, or of none, and
    /// has the client's widget props over its own.
    pub(crate) fn note_client(&mut self, node: NodeId, client: Option<NodeId>) {
        if self.composite.controls.set(node, client.as_slice()) {
            self.sync_client_props(node);
        }
    }

    fn sync_client_props(&mut self, node: NodeId) {
        let of = self.composite.controls.of(node).first();
        let state = of.and_then(|id| self.composite.composites.get(id));
        let props = state.map_or_else(Vec::new, |state| state.widget_props());
        if let Ok(key) = self.tree.key(node) {
            self.tree.set_client_props(key, props);
        }
    }

    /// `node` is now the root of the composites `ids`: hidden with any of
    /// them, and laid out as the client asked of them.
    pub(crate) fn note_roots(&mut self, node: NodeId, ids: &[NodeId]) {
        if self.composite.roots.set(node, ids) {
            self.sync_veil(node);
            self.sync_client_outer(node);
        }
    }

    /// The client's `style` for the composite `id`, its tokens resolved: it
    /// goes straight to what is mounted, and waits for what is not.
    fn set_client_outer(&mut self, id: NodeId, style: Style) {
        if let Some(state) = self.composite.composites.get(&id) {
            let same = match &*state.outer.borrow() {
                Some(outer) => *outer == style,
                None => style == Style::default(),
            };
            if same {
                return;
            }
            *state.outer.borrow_mut() = Some(style);
        }
        for node in self.composite.roots.nodes(id) {
            self.sync_client_outer(node);
        }
    }

    /// The composite `id` is about to get another style: see
    /// [`Tree::unstack_around`](crate::runtime::tree::store::Tree::unstack_around).
    fn unstack_around_client(&mut self, id: NodeId) {
        for node in self.composite.roots.nodes(id) {
            if let Ok(key) = self.tree.key(node) {
                self.tree.unstack_around(key);
            }
        }
    }

    /// `node` is laid out as the client asked of the composite it is the root
    /// of. (Others around it, `ControlSizeScope`s, take no layout.)
    fn sync_client_outer(&mut self, node: NodeId) {
        let state = self.laid_out_as(self.composite.roots.of(node));
        let client = state.and_then(|state| state.outer.borrow().clone());
        if let Ok(key) = self.tree.key(node) {
            self.tree.set_client_outer(key, client);
        }
    }

    /// The one of the composites `ids`, of one root, that takes a layout.
    fn laid_out_as(&self, ids: &[NodeId]) -> Option<&Rc<CompositeState>> {
        let mut states = ids
            .iter()
            .filter_map(|id| self.composite.composites.get(id));
        states.find(|state| state.spec.outer_layout)
    }

    fn sync_veil(&mut self, node: NodeId) {
        let composites = &self.composite.composites;
        let hidden = |id| composites.get(id).is_some_and(|state| state.is_hidden());
        let veiled = self.composite.roots.of(node).iter().any(hidden);
        if let Ok(key) = self.tree.key(node) {
            self.tree.veil(key, veiled);
        }
    }
}

/// Lay the client's style of the composite with the root `ids`, which is being
/// mounted or patched in the current reactive scope, over that root: tokens
/// resolve in the theme there, as a Rust builder's do, and follow it.
pub(crate) fn lay_client_style(rc: &Rc<RefCell<CoreInner>>, ids: &[NodeId]) {
    let Some(state) = rc.borrow().laid_out_as(ids).cloned() else {
        return;
    };
    let theme = crate::theme::use_theme();
    let (weak, id, style) = (Rc::downgrade(rc), state.id, state.style);
    effect(move || {
        let resolved = style.with(|style| match style.has_tokens() {
            true => theme.with(|t| style.resolved(t)),
            false => style.clone(),
        });
        if let Some(rc) = weak.upgrade() {
            rc.borrow_mut().set_client_outer(id, resolved);
        }
    });
}

/// A composite's view: its kind's build. The client's outer layout lies over
/// what it mounts ([`CoreInner::set_client_outer`]).
fn render(composite: &Composite) -> View {
    let view = untrack(|| (composite.state.spec.build)(composite));
    let state = &composite.state;
    let view = view.with_client_width(state.style);
    let id = composite.state.id;
    let view = match super::build::names_its_root(composite.state.spec) {
        true => view.control_of(id),
        false => view,
    };
    view.root_of(id)
}

/// A composite rendered as part of the one whose slot holds it.
pub(crate) fn inline_view(core: &Weak<RefCell<CoreInner>>, state: Rc<CompositeState>) -> View {
    let theme = node_theme(core, state.id);
    let composite = Composite {
        state,
        core: core.clone(),
    };
    match theme {
        Some(theme) => themed(theme, move || render(&composite)),
        None => render(&composite),
    }
}

/// What `build` returns in `theme`, built now rather than at mount: whoever
/// lays it out sees the same control with a theme around it as without (a
/// form gives a text entry a line of its own), so the control keeps its
/// place, and its widget, when the theme comes or goes.
pub(crate) fn themed(theme: Signal<Theme>, build: impl FnOnce() -> View + 'static) -> View {
    let view = View::from(ThemeScope::new_with(theme, build));
    let ViewNode::Scoped(sv) = view.node else {
        return view;
    };
    let (scope, mut child) =
        crate::runtime::mount::in_view_scope(sv, crate::runtime::mount::resolved);
    let control = match &child.node {
        ViewNode::Element(el) => Some((
            ScopedControl::Kind(el.kind),
            GivenWidth::App(el.style.width),
        )),
        ViewNode::Scoped(sv) => sv.control,
        _ => None,
    };
    View {
        place: crate::view::Place::of_scope(view.place, child.place.take()),
        node: ViewNode::Scoped(ScopedView {
            shape: child.shape(),
            told: child.told(),
            inline: child.stands_for(),
            build: Box::new(move || child),
            scope: Some(scope),
            control,
        }),
    }
}

/// The op theme set on node `id` itself, if any.
pub(crate) fn node_theme(core: &Weak<RefCell<CoreInner>>, id: NodeId) -> Option<Signal<Theme>> {
    core.upgrade()
        .and_then(|rc| rc.borrow().composite.themes.nodes.get(&id).copied())
}

/// The op theme for what a composite read as data renders: its own, else
/// that of the nearest owner up a chain of data reads. An owner that
/// renders itself applies its own theme.
pub(crate) fn data_theme(
    core: &Weak<RefCell<CoreInner>>,
    state: &CompositeState,
) -> Option<Signal<Theme>> {
    let rc = core.upgrade()?;
    let inner = rc.borrow();
    let mut cursor = inner.composite.composites.get(&state.id)?.clone();
    loop {
        if let Some(theme) = inner.composite.themes.nodes.get(&cursor.id) {
            return Some(*theme);
        }
        if !cursor.data.get() {
            return None;
        }
        let owner = inner.composite.composites.get(&cursor.owner.get()?)?;
        if !owner.data.get() {
            return None;
        }
        cursor = owner.clone();
    }
}

/// Place the client node `id` under `parent` at `at` (adopted by a
/// composite's expansion). A node still attached elsewhere is detached
/// first.
pub(crate) fn adopt(
    rc: &Rc<RefCell<CoreInner>>,
    adopt: AdoptView,
    parent: NodeId,
    at: Option<usize>,
) {
    let id = adopt.id;
    let detached = {
        let mut inner = rc.borrow_mut();
        let Ok(key) = inner.tree.key(id) else {
            return; // removed meanwhile
        };
        inner.tree.detach(key)
    };
    rc.borrow_mut().forget(detached);
    let focus = {
        let mut inner = rc.borrow_mut();
        let (Ok(key), Ok(parent_key)) = (inner.tree.key(id), inner.tree.key(parent)) else {
            return;
        };
        inner.tree.insert(parent_key, key, at);
        restore_parked(&mut inner, key)
    };
    for (widget, handle) in focus {
        crate::runtime::focus::bind(rc, widget, Some(handle));
    }
    adopt_defaults(rc, &adopt);
    redim(&mut rc.borrow_mut(), id);
    crate::runtime::context::release_parked(rc);
    expand_attached(rc);
}

/// What an adopted root's latest placement gave its subtree.
pub(crate) struct Adopted {
    defaults: Vec<AdoptDefault>,
    /// The description's latest text, kept by its effect.
    help: Rc<RefCell<Option<String>>>,
    /// The latest [`AdoptDefault::Dim`] colour, kept by the same effect;
    /// `None` without that default.
    dim: Option<Rc<Cell<Option<ColorValue>>>>,
}

/// Give an adopted node's subtree the defaults of the components around
/// it (see [`AdoptView`]), where the client has not set its own. Runs at
/// each placement and re-render; a default no longer given is cleared, and
/// a client `InsertChild` into the subtree re-applies them. A reactive
/// default's effect belongs to the render placing it.
pub(crate) fn adopt_defaults(rc: &Rc<RefCell<CoreInner>>, adopt: &AdoptView) {
    let root = adopt.id;
    let help = Rc::new(RefCell::new(None));
    let dim = adopt.defaults.iter().find_map(|d| match d {
        AdoptDefault::Dim(color) => Some((color.clone(), Rc::new(Cell::new(None)))),
        _ => None,
    });
    {
        let mut inner = rc.borrow_mut();
        if adopt.defaults.is_empty() && !inner.composite.adopted.contains_key(&root) {
            return;
        }
        inner.composite.adopted.insert(
            root,
            Adopted {
                defaults: adopt.defaults.clone(),
                help: help.clone(),
                dim: dim.as_ref().map(|(_, latest)| latest.clone()),
            },
        );
    }
    let description = adopt.defaults.iter().find_map(|d| match d {
        AdoptDefault::Description(text) => Some(text.clone()),
        _ => None,
    });
    if description.is_none() && dim.is_none() {
        let mut inner = rc.borrow_mut();
        reapply_defaults(&mut inner, root);
        redim(&mut inner, root);
        if adopt.defaults.is_empty() {
            inner.composite.adopted.remove(&root);
        }
        return;
    }
    let weak = Rc::downgrade(rc);
    effect(move || {
        *help.borrow_mut() = description.as_ref().map(|text| text());
        if let Some((color, latest)) = &dim {
            latest.set(color());
        }
        let Some(rc) = weak.upgrade() else { return };
        let Ok(mut inner) = rc.try_borrow_mut() else {
            return;
        };
        reapply_defaults(&mut inner, root);
        redim(&mut inner, root);
    });
}

/// Draw the client's own texts in `id`'s subtree in the colour of the
/// disabled section around each, and give the others their own colour
/// back.
fn redim(inner: &mut CoreInner, id: NodeId) {
    if !may_redim(inner, id) {
        return; // a section further in has seen to its own
    }
    let Ok(key) = inner.tree.key(id) else {
        return;
    };
    let mut stack = vec![key];
    while let Some(key) = stack.pop() {
        let node = &inner.tree.nodes[key];
        stack.extend(node.children.iter().copied());
        // What a composite rendered follows its own component.
        if node.kind != crate::view::ElementKind::Label || node.id.0 >= NodeId::RESERVED {
            continue;
        }
        let id = node.id;
        match dim_around(inner, id) {
            Some(color) => {
                let node = &inner.tree.nodes[key];
                let own = node
                    .applied_props
                    .iter()
                    .find(|p| matches!(p, Prop::TextColor(_)))
                    .cloned()
                    .unwrap_or(Prop::TextColor(None));
                inner.composite.dimmed.entry(id).or_insert(own);
                inner.tree.set_prop(key, Prop::TextColor(Some(color)));
            }
            None => {
                if let Some(own) = inner.composite.dimmed.remove(&id) {
                    inner.tree.set_prop(key, own);
                }
            }
        }
    }
}

/// Whether [`redim`] of `id` can change anything.
fn may_redim(inner: &CoreInner, id: NodeId) -> bool {
    !inner.composite.dimmed.is_empty() || section_dim(inner, id).is_some()
}

/// The colour client text `id` is drawn in now, over its own: its disabled
/// section's, unless it is in something the user operates, which draws its
/// own state.
fn dim_around(inner: &CoreInner, id: NodeId) -> Option<ColorValue> {
    let (root, color) = section_dim(inner, id)?;
    let mut key = inner.tree.key(id).ok()?;
    loop {
        let node = &inner.tree.nodes[key];
        if is_operated_node(inner, node) {
            return None;
        }
        if node.id == root {
            return Some(color);
        }
        key = node.parent?;
    }
}

/// [`is_operated`](crate::view::is_operated) for a mounted node: a client's
/// surface takes input by what the client listens to, a component's by its
/// handlers.
fn is_operated_node(inner: &CoreInner, node: &crate::runtime::tree::store::Node) -> bool {
    let takes_input = node.listen.0 & (EventMask::CLICKED.0 | EventMask::KEY_DOWN.0) != 0
        || node
            .widget
            .and_then(|w| inner.handlers.get(&w))
            .is_some_and(|h| h.on_click.is_some() || h.on_key_down.is_some());
    crate::view::is_operated(node.kind, takes_input)
}

/// The row that adopted what holds client node `id`, and the colour its
/// section draws text in while it is disabled: up through its parents and the composites whose slots hold
/// them, to the row that adopted it. A form (or a part of one) on the way
/// ends the search: its text is its own.
fn section_dim(inner: &CoreInner, id: NodeId) -> Option<(NodeId, ColorValue)> {
    let mut key = inner.tree.key(id).ok()?;
    loop {
        let node = &inner.tree.nodes[key];
        if let Some(dim) = inner
            .composite
            .adopted
            .get(&node.id)
            .and_then(|a| a.dim.as_ref())
        {
            return dim.get().map(|color| (node.id, color));
        }
        let form_part = inner.composite.composites.get(&node.id).is_some_and(|c| {
            matches!(
                c.spec.name,
                "Form" | "Section" | "Field" | "LabeledContent" | "NavigableRow"
            )
        });
        if form_part {
            return None;
        }
        key = match node.slot_owner {
            Some(owner) => inner.tree.key(owner).ok()?,
            None => node.parent?,
        };
    }
}

/// Re-apply the defaults of every adopted root around `id` (outermost
/// first, so an inner one's wins).
fn readopt_around(inner: &mut CoreInner, id: NodeId) {
    let Ok(mut cursor) = inner.tree.key(id) else {
        return;
    };
    let mut roots = Vec::new();
    loop {
        let node = inner.tree.nodes[cursor].id;
        if inner.composite.adopted.contains_key(&node) {
            roots.push(node);
        }
        match inner.tree.nodes[cursor].parent {
            Some(parent) => cursor = parent,
            None => break,
        }
    }
    for root in roots.into_iter().rev() {
        reapply_defaults(inner, root);
    }
}

/// Apply adopted root `root`'s defaults to its subtree as it is now, and
/// clear those it set earlier that it no longer gives (a cleared `help`,
/// `required` turned off, a control no longer first).
fn reapply_defaults(inner: &mut CoreInner, root: NodeId) {
    let Some(entry) = inner.composite.adopted.get(&root) else {
        return;
    };
    let defaults = entry.defaults.clone();
    let help = entry.help.borrow().clone();
    let Ok(key) = inner.tree.key(root) else {
        return;
    };
    let control = first_control(inner, key);
    let mut wanted: Vec<(LKey, Prop)> = Vec::new();
    for default in &defaults {
        match default {
            AdoptDefault::Control(prop) => {
                wanted.extend(control.map(|control| (control, prop.clone())));
            }
            AdoptDefault::Description(_) => {
                if let (Some(control), Some(text)) = (control, &help) {
                    wanted.push((control, Prop::AccessibilityHelp(text.clone())));
                }
            }
            // The texts, not the control: see `redim`.
            AdoptDefault::Dim(_) => {}
            AdoptDefault::ControlSize(size) => {
                for sized in sized_controls(inner, key) {
                    wanted.push((sized, Prop::ControlSize(*size)));
                }
            }
        }
    }
    // What this root set and no longer gives goes back to unset. A nested
    // adopted root's subtree keeps its own.
    let mut stack = vec![key];
    while let Some(node) = stack.pop() {
        let id = inner.tree.nodes[node].id;
        if node != key && inner.composite.adopted.contains_key(&id) {
            continue;
        }
        stack.extend(inner.tree.nodes[node].children.iter().copied());
        let Some(kinds) = inner.composite.defaulted.get(&id) else {
            continue;
        };
        let stale: Vec<Discriminant<Prop>> = kinds
            .iter()
            .filter(|kind| {
                !wanted
                    .iter()
                    .any(|(n, prop)| *n == node && discriminant(prop) == **kind)
            })
            .copied()
            .collect();
        for kind in stale {
            let applied = &inner.tree.nodes[node].applied_props;
            let set = applied.iter().find(|p| discriminant(*p) == kind);
            if let Some(unset) = set.and_then(crate::runtime::tree::store::prop_default) {
                inner.tree.set_prop(node, unset);
            }
            if let Some(kinds) = inner.composite.defaulted.get_mut(&id) {
                kinds.remove(&kind);
            }
        }
    }
    for (node, prop) in wanted {
        set_default(inner, node, prop);
    }
}

/// Set `prop` on `key` unless the client set a prop of its kind.
fn set_default(inner: &mut CoreInner, key: LKey, prop: Prop) {
    let id = inner.tree.nodes[key].id;
    let kind = discriminant(&prop);
    let ours = inner
        .composite
        .defaulted
        .get(&id)
        .is_some_and(|kinds| kinds.contains(&kind));
    let set = inner.tree.nodes[key]
        .applied_props
        .iter()
        .any(|p| discriminant(p) == kind);
    if set && !ours {
        return; // the client's
    }
    inner
        .composite
        .defaulted
        .entry(id)
        .or_default()
        .insert(kind);
    inner.tree.set_prop(key, prop);
}

/// The first control in `key`'s subtree, in document order.
fn first_control(inner: &CoreInner, key: LKey) -> Option<LKey> {
    let node = &inner.tree.nodes[key];
    if is_native_control(node.kind) {
        return Some(key);
    }
    node.children
        .iter()
        .find_map(|child| first_control(inner, *child))
}

/// Every control in `key`'s subtree that takes a control size.
fn sized_controls(inner: &CoreInner, key: LKey) -> Vec<LKey> {
    use crate::view::ElementKind as K;
    let mut out = Vec::new();
    let mut stack = vec![key];
    while let Some(key) = stack.pop() {
        let node = &inner.tree.nodes[key];
        if is_native_control(node.kind) && !matches!(node.kind, K::TextArea) {
            out.push(key);
        }
        stack.extend(node.children.iter().copied());
    }
    out
}

/// Give re-attached nodes their parked per-widget state back. Returns the
/// focus handles to bind once the core is released.
fn restore_parked(
    inner: &mut CoreInner,
    key: LKey,
) -> Vec<(crate::protocol::WidgetId, FocusHandle)> {
    let mut focus = Vec::new();
    if inner.composite.parked.is_empty() {
        return focus;
    }
    let mut stack = vec![key];
    while let Some(key) = stack.pop() {
        let node = &inner.tree.nodes[key];
        stack.extend(node.children.iter().copied());
        let (id, widget) = (node.id, node.widget);
        if let (Some(widget), Some(parked)) = (widget, inner.composite.parked.remove(&id)) {
            if let Some(handlers) = parked.handlers {
                inner.handlers.insert(widget, handlers);
            }
            if let Some(handle) = parked.focus {
                focus.push((widget, handle));
            }
        }
    }
    focus
}

/// The first widget in `key`'s subtree that takes keyboard focus.
fn first_focusable(inner: &CoreInner, key: LKey) -> Option<crate::protocol::WidgetId> {
    use crate::view::ElementKind as K;
    let node = &inner.tree.nodes[key];
    let focusable = matches!(
        node.kind,
        K::Button
            | K::TextInput
            | K::SecureInput
            | K::TextArea
            | K::Checkbox
            | K::Switch
            | K::Slider
            | K::Select
            | K::RadioGroup
            | K::NumberInput
            | K::DatePicker
            | K::ColorWell
    ) || node
        .applied_props
        .contains(&crate::protocol::Prop::Focusable(true));
    if focusable {
        if let Some(widget) = node.widget {
            return Some(widget);
        }
    }
    node.children
        .iter()
        .find_map(|child| first_focusable(inner, *child))
}

// ---------------------------------------------------------------------------
// Events

/// The listener bit an event needs.
fn mask_of(kind: &NodeEventKind) -> EventMask {
    match kind {
        NodeEventKind::Clicked => EventMask::CLICKED,
        NodeEventKind::TextChanged { .. } => EventMask::TEXT,
        NodeEventKind::Submitted => EventMask::SUBMITTED,
        NodeEventKind::Toggled(_) => EventMask::TOGGLED,
        NodeEventKind::ValueChanged(_) => EventMask::VALUE,
        NodeEventKind::SelectionChanged(_) | NodeEventKind::Selected(_) => EventMask::SELECTION,
        NodeEventKind::HoverChanged(_) => EventMask::HOVER,
        NodeEventKind::FocusChanged(_) => EventMask::FOCUS,
        NodeEventKind::KeyDown { .. } => EventMask::KEY_DOWN,
        NodeEventKind::Invoked => EventMask::INVOKED,
        NodeEventKind::Activated(_) => EventMask::ACTIVATED,
        NodeEventKind::Dismissed => EventMask::DISMISSED,
        NodeEventKind::SplitChanged(_)
        | NodeEventKind::Navigated(_)
        | NodeEventKind::TitleChanged(_)
        | NodeEventKind::Message(_)
        | NodeEventKind::LoadFailed { .. } => EventMask::CONTENT,
        // Wave 6 (protocol version 16).
        NodeEventKind::Pointer(_) => EventMask::POINTER,
        NodeEventKind::DateChanged(_) | NodeEventKind::ColorChanged { .. } => EventMask::VALUE,
        NodeEventKind::SortRequested { .. } | NodeEventKind::ColumnsChanged(_) => EventMask::ROWS,
        // Always reported: every wanted cell is released exactly once.
        NodeEventKind::CellsWanted(_) | NodeEventKind::CellsReleased(_) => EventMask::NONE,
        NodeEventKind::CellInput(_)
        | NodeEventKind::CellsResized { .. }
        | NodeEventKind::CellsCleared => EventMask::CELLS,
        NodeEventKind::AccessibilityAdjusted(_) => EventMask::VALUE,
        // The client asked for it by giving the node a menu.
        NodeEventKind::DownloadRequested(..) | NodeEventKind::DownloadChanged { .. } => {
            EventMask::DOWNLOADS
        }
        NodeEventKind::DownloadsMissed(..) => EventMask::DOWNLOADS_MISSED,
        NodeEventKind::RowMenuShown(_) => EventMask::NONE,
    }
}

#[cfg(test)]
thread_local! {
    /// How often a client was told that its listener came too late.
    pub(crate) static LATE_LISTENERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether the client listens to `id` for anything in `mask`.
pub(crate) fn listens(core: &Weak<RefCell<CoreInner>>, id: NodeId, mask: EventMask) -> bool {
    let Some(rc) = core.upgrade() else {
        return false;
    };
    let Ok(inner) = rc.try_borrow() else {
        return false;
    };
    inner
        .tree
        .key(id)
        .is_ok_and(|k| inner.tree.nodes[k].listen.0 & mask.0 != 0)
}

#[cfg(test)]
thread_local! {
    /// How often a control's focus was looked at for a client.
    pub(crate) static FOCUS_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Report `kind` for composite `id`, if the client listens for it.
pub(crate) fn emit(core: &Weak<RefCell<CoreInner>>, id: NodeId, kind: NodeEventKind) {
    #[cfg(test)]
    if matches!(kind, NodeEventKind::FocusChanged(_)) {
        FOCUS_LOOKUPS.with(|n| n.set(n.get() + 1));
    }
    let Some(rc) = core.upgrade() else {
        return;
    };
    let Ok(mut inner) = rc.try_borrow_mut() else {
        debug_assert!(
            false,
            "a composite event was reported with the core borrowed"
        );
        return;
    };
    let Ok(key) = inner.tree.key(id) else {
        return;
    };
    // A text kind's events carry its public edit count (what the
    // client's `SetText` answers) and its editor's composition state.
    // Counted whether or not the client listens, so the count follows
    // every edit of an editor about to be replaced.
    let state = inner.composite.composites.get(&id).cloned();
    let seq = state.as_ref().and_then(|state| public_seq(&inner, state));
    if let (NodeEventKind::TextChanged { .. }, Some(seq)) = (&kind, seq) {
        counted(&mut inner, id, seq);
    }
    if !inner.tree.nodes[key].listen.contains(mask_of(&kind)) {
        return;
    }
    let editor = state.as_ref().and_then(|state| editor(&inner, state));
    let kind = match (kind, editor) {
        (NodeEventKind::TextChanged { text, .. }, Some((widget, _))) => {
            NodeEventKind::TextChanged {
                text,
                composing: inner.tree.composition.contains_key(&widget),
            }
        }
        (kind, _) => kind,
    };
    let seq = seq.unwrap_or(inner.tree.nodes[key].text_seq);
    let subject = inner.shell_ops.subject_of(id);
    let event = AppEvent::Node {
        id,
        seq,
        subject,
        kind,
    };
    hear(&mut inner, event);
}

/// Keep a client window's size and appearance for its composites. Call
/// with the core not borrowed.
pub(crate) fn window_event(rc: &Rc<RefCell<CoreInner>>, event: &crate::protocol::Event) {
    use crate::protocol::Event;
    let windows = |w: &WindowId| rc.borrow().composite.client_windows.get(w).copied();
    match event {
        Event::WindowResized {
            window,
            width,
            height,
        } => {
            if let Some((size, _)) = windows(window) {
                let new = Size {
                    width: *width,
                    height: *height,
                };
                if size.get_untracked() != new {
                    batch(|| size.set(new));
                }
            }
        }
        Event::WindowAppearanceChanged { window, appearance } => {
            if let Some((_, signal)) = windows(window) {
                if signal.get_untracked() != *appearance {
                    batch(|| signal.set(*appearance));
                }
            }
        }
        _ => {}
    }
}

/// Removed nodes the tree handed back: for [`CoreInner::forget`], which
/// removes for good what lost its owner.
pub(crate) fn orphans_without_owner(inner: &CoreInner, removed: &Removed) -> Vec<NodeId> {
    removed
        .orphans
        .iter()
        .copied()
        .filter(|id| {
            inner.tree.key(*id).is_ok_and(|k| {
                inner.tree.nodes[k]
                    .slot_owner
                    .is_none_or(|owner| !inner.composite.composites.contains_key(&owner))
            })
        })
        .collect()
}

/// The backend declared its capabilities, or the core started: expand the
/// composites that attached before, and re-render the expanded ones if the
/// capabilities changed (a control's tier, a native view or its fallback).
pub(crate) fn ready(rc: &Rc<RefCell<CoreInner>>, capabilities_changed: bool) {
    let _core = crate::runtime::context::CurrentCoreGuard::enter(rc);
    let expanded: Vec<NodeId> = {
        let mut inner = rc.borrow_mut();
        inner.composite.ready = true;
        crate::view::presentation::init_signals(&mut *inner);
        if capabilities_changed {
            let inner = &*inner;
            inner
                .composite
                .composites
                .keys()
                .copied()
                .filter(|id| inner.hosts.contains_key(id))
                .collect()
        } else {
            Vec::new()
        }
    };
    hold_selections(rc, || {
        batch(|| {
            for id in expanded {
                bump(rc, id);
            }
        });
        expand_attached(rc);
    });
}
