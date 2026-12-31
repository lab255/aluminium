//! The app shell for an ops client (`WAVE6.md` §2.5, W6-A2): alerts, file
//! panels, dialogs, toasts, commands and menus, toolbars, context menus
//! and focus, carried out on the Rust components that exist, plus the
//! cell ops' checks and routing.
//!
//! Every op lands on the same code a Rust app uses: an alert is
//! `presentation::request_alert`, the menu bar is the shell's
//! `command::menu_bar` over a [`Commands`] built from the client's specs,
//! a toolbar is `chrome::install_toolbar`. What the user does comes back as
//! [`AppEvent`]s.
//!
//! **Callbacks.** A [`CallbackId`] names one registration of a client
//! callback. Each closure the shell keeps for one (a command's handler, a
//! toast's action) holds a [`Registration`]: the shell drops the closure
//! when nothing can invoke it any more (the command was replaced and no
//! open menu shows it, the toast went), and the registration's drop
//! retires the id. So "an open menu is a snapshot" holds in the bindings
//! for free: a menu on screen keeps the commands it was built from, and
//! their ids retire when it goes. Retirements and the events the shell
//! answers with go through one [`Outbox`], in order, so a retirement never
//! comes before an event that invokes the callback.
//!
//! **Hosted cells.** [`HostedCells`] is the ledger of `CellsWanted`
//! requests: each requested cell gets exactly one `CellsReleased`, whether
//! its content was attached, came too late or never came, and a factory
//! retires once after its last cell is released and no row names it. A
//! `List`'s or `Table`'s row asks for its cells as they are mounted
//! ([`want_cell`]) and shows what `Op::AttachCell` brings.

use super::tree::composite::record::is_gated;
use super::tree::{
    AppEvent, CallbackId, CellRequest, CommandGroupSpec, CommandSpec, MenuEntrySpec, NodeEventKind,
    NodeId, Op, OpError, RowMenuChoice, StandardCommandsSpec, ToolbarItemRoleSpec, ToolbarItemSpec,
};
use super::CoreInner;
use crate::components::shell::{
    sidebar_toggle_item, Alert, AlertAction, Command, CommandGroup, Commands, StandardCommands,
    WindowShell,
};
use crate::protocol::{
    AlertAnswer, AlertOptions, ButtonRole, CellFrame, CellKey, Mutation, Prop, WindowId,
};
use crate::reactive::{signal, Scope, Signal};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

// ---------------------------------------------------------------------------
// The outbox and the callback ledger

/// What the shell owes the client, in order.
enum Outgoing {
    Event(AppEvent),
    Retire(CallbackId),
}

/// Events and retirements the shell's closures produce, which may run (or
/// drop) while the core is borrowed. Moved to the core's app events, in
/// order, before they are delivered ([`take_outgoing`]).
#[derive(Clone, Default)]
pub(crate) struct Outbox(Rc<RefCell<Vec<Outgoing>>>);

impl Outbox {
    fn event(&self, event: AppEvent) {
        self.0.borrow_mut().push(Outgoing::Event(event));
    }
}

/// How many live registrations each callback id has, and which ids were
/// retired.
#[derive(Default)]
struct LedgerState {
    live: HashMap<CallbackId, usize>,
    retired: HashSet<CallbackId>,
}

/// Counts the registrations of each [`CallbackId`] and retires an id when
/// its last one drops.
#[derive(Default)]
pub(crate) struct Ledger {
    state: RefCell<LedgerState>,
    outbox: Outbox,
}

/// One registration of a client callback, held by every closure that may
/// invoke it. Its drop retires the id when no other registration of it is
/// live.
pub(crate) struct Registration {
    id: CallbackId,
    ledger: Weak<Ledger>,
}

impl Ledger {
    /// A new registration of `id`. A retired id is never revived: a
    /// client that reuses one gets no second retirement.
    fn register(self: &Rc<Self>, id: CallbackId) -> Rc<Registration> {
        let mut state = self.state.borrow_mut();
        if !state.retired.contains(&id) {
            *state.live.entry(id).or_default() += 1;
        }
        Rc::new(Registration {
            id,
            ledger: Rc::downgrade(self),
        })
    }

    /// Retire every id still live: nothing invokes a callback any more. The
    /// registrations left drop later and retire nothing again.
    fn retire_all(&self) {
        let mut state = self.state.borrow_mut();
        let mut ids: Vec<CallbackId> = state.live.drain().map(|(id, _)| id).collect();
        ids.sort_unstable();
        state.retired.extend(&ids);
        let mut outbox = self.outbox.0.borrow_mut();
        outbox.extend(ids.into_iter().map(Outgoing::Retire));
    }

    fn release(&self, id: CallbackId) {
        let mut state = self.state.borrow_mut();
        let Some(count) = state.live.get_mut(&id) else {
            return;
        };
        *count -= 1;
        if *count == 0 {
            state.live.remove(&id);
            state.retired.insert(id);
            self.outbox.0.borrow_mut().push(Outgoing::Retire(id));
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(ledger) = self.ledger.upgrade() {
            ledger.release(self.id);
        }
    }
}

/// Move what the shell owes the client into `inner`'s app events, in
/// order, with consecutive retirements in one `CallbacksRetired`. Called
/// before app events are taken or delivered.
pub(crate) fn take_outgoing(inner: &mut CoreInner) {
    settle_toasts(&mut inner.shell_ops);
    let outgoing = std::mem::take(&mut *inner.shell_ops.ledger.outbox.0.borrow_mut());
    for out in outgoing {
        match out {
            Outgoing::Event(event) => inner.app_events.push(event),
            Outgoing::Retire(id) => match inner.app_events.last_mut() {
                Some(AppEvent::CallbacksRetired { callbacks }) => callbacks.push(id),
                _ => inner.app_events.push(AppEvent::CallbacksRetired {
                    callbacks: vec![id],
                }),
            },
        }
    }
}

/// Let go of what the toasts that left their queue held: a queue holds as
/// many toasts as wait plus the one showing.
fn settle_toasts(ops: &mut ShellOps) {
    for (window, holds) in &mut ops.toast_holds {
        let live = ops
            .toasts
            .get(window)
            .map_or(0, |t| t.waiting() + usize::from(t.is_showing()));
        while holds.len() > live {
            holds.pop_front();
        }
    }
    ops.toast_holds.retain(|_, holds| !holds.is_empty());
}

/// A client window closed: its dialogs answer with no action, its toasts
/// let go of their callbacks, and its toolbar items are forgotten.
pub(crate) fn forget_window(rc: &Rc<RefCell<CoreInner>>, window: WindowId) {
    let dropped = {
        let mut inner = rc.borrow_mut();
        let ops = &mut inner.shell_ops;
        let ids: Vec<u64> = ops
            .dialogs
            .iter()
            .filter(|(_, d)| d.window == window)
            .map(|(id, _)| *id)
            .collect();
        let dialogs: Vec<OpenDialog> = ids
            .into_iter()
            .filter_map(|id| ops.dialogs.remove(&id))
            .collect();
        (
            dialogs,
            ops.toast_holds.remove(&window),
            ops.toasts.remove(&window),
            ops.toolbars.remove(&window),
            ops.window_shells.remove(&window),
        )
    };
    for dialog in &dropped.0 {
        let once = dialog.answer.borrow_mut().take();
        drop(once);
    }
    drop(dropped);
}

/// Answers exactly once: with the closure's answer, or with `fallback` if
/// it is dropped unanswered (its window closed under it, say).
struct Once {
    outbox: Outbox,
    fallback: Option<AppEvent>,
}

impl Once {
    fn answer(mut self, event: AppEvent) {
        self.fallback = None;
        self.outbox.event(event);
    }
}

impl Drop for Once {
    fn drop(&mut self) {
        if let Some(event) = self.fallback.take() {
            self.outbox.event(event);
        }
    }
}

// ---------------------------------------------------------------------------
// State

/// One registered command's enabled and checked state. Every closure built
/// from the command holds it, so the signals go with the last of them: a
/// replaced command in an open menu still reads its own.
struct CommandState {
    enabled: Signal<bool>,
    checked: Signal<Option<bool>>,
    scope: Scope,
}

impl CommandState {
    fn new(enabled: bool, checked: Option<bool>) -> Rc<Self> {
        let (scope, (enabled, checked)) = crate::reactive::without_scope(|| {
            crate::reactive::create_scope(|| (signal(enabled), signal(checked)))
        });
        Rc::new(CommandState {
            enabled,
            checked,
            scope,
        })
    }
}

impl Drop for CommandState {
    fn drop(&mut self) {
        if crate::reactive::runtime_available() {
            crate::reactive::dispose_scope(self.scope);
        }
    }
}

/// The signal each `SetCommands` bumps, which goes with the core's shell
/// state.
struct Revision {
    signal: Signal<u64>,
    scope: Scope,
}

impl Revision {
    fn new() -> Self {
        let (scope, signal) =
            crate::reactive::without_scope(|| crate::reactive::create_scope(|| signal(0u64)));
        Revision { signal, scope }
    }
}

impl Drop for Revision {
    fn drop(&mut self) {
        if crate::reactive::runtime_available() {
            crate::reactive::dispose_scope(self.scope);
        }
    }
}

/// A command as registered: the shell command, its state and what the
/// client declared.
#[derive(Clone)]
struct Registered {
    command: Command,
    state: Rc<CommandState>,
    spec: Rc<CommandSpec>,
    /// Reports it, as chosen in a menu of rows or elsewhere.
    run: Rc<dyn Fn(Option<RowMenuChoice>)>,
}

impl Registered {
    /// Whether `spec` declares this very command again: the same callback
    /// and the same look. What [`Op::SetCommandState`] sets may differ, but
    /// not whether it is a toggle: its items are built as one or the other.
    fn is(&self, spec: &CommandSpec) -> bool {
        let state = CommandSpec {
            enabled: self.spec.enabled,
            checked: self.spec.checked,
            ..spec.clone()
        };
        *self.spec == state
            && self.state.checked.get_untracked().is_some() == spec.checked.is_some()
    }
}

/// The ops client's commands: the shell they are lowered into, and the
/// current registration of each.
struct OpsCommands {
    shell: Rc<crate::components::shell::OpsShell>,
    /// Whether the menu bar was installed (at `init`, for commands set
    /// before it).
    installed: bool,
    /// The current command of each id, with its state signals.
    by_id: HashMap<String, Registered>,
    /// What the menu bar was built from, beside the commands.
    groups: Vec<(CommandGroupSpec, Vec<MenuEntrySpec>)>,
    standard: StandardCommandsSpec,
}

impl OpsCommands {
    /// Every command the menu bar shows.
    fn in_menu_bar(&self) -> HashSet<&str> {
        fn add<'a>(entries: &'a [MenuEntrySpec], out: &mut HashSet<&'a str>) {
            for entry in entries {
                match entry {
                    MenuEntrySpec::Command(id) => {
                        out.insert(id);
                    }
                    MenuEntrySpec::Submenu { entries, .. } => add(entries, out),
                    MenuEntrySpec::Separator => {}
                }
            }
        }
        let mut out = HashSet::new();
        for (_, entries) in &self.groups {
            add(entries, &mut out);
        }
        out
    }
}

/// The ops client's shell state, kept in the core.
#[derive(Default)]
pub(crate) struct ShellOps {
    /// The last `subject` of each node that was given one.
    subjects: HashMap<NodeId, u64>,
    /// Alert, file panel and dialog ids used so far: an id is used once.
    requests: HashSet<u64>,
    ledger: Rc<Ledger>,
    commands: Option<OpsCommands>,
    /// The title of the first window the client opened: the app's name, as
    /// [`App::name`](crate::App::name) defaults to, when the app has none.
    name: Option<String>,
    /// Bumped by each `SetCommands`: the menu bar and toolbars rebuild.
    /// Made by whichever is installed first, so a toolbar set before any
    /// command follows them too.
    revision: Option<Revision>,
    /// Ops that need what the backend can do, applied before `init` said
    /// so: carried out there, in order.
    before_init: Vec<BeforeInit>,
    /// Each client window's toolbar items, read by its toolbar's builder.
    toolbars: HashMap<WindowId, Signal<Vec<ToolbarItemSpec>>>,
    /// What each client window keeps for the shell components, made when it
    /// is first asked for: a Rust window provides its own as a context.
    window_shells: HashMap<WindowId, Rc<WindowShell>>,
    /// Each node's context menu.
    context_menus: HashMap<NodeId, Vec<MenuEntrySpec>>,
    /// Each client window's toast queue.
    toasts: HashMap<WindowId, crate::components::shell::Toasts>,
    /// What each toast of a window's queue holds, in queue order: its
    /// action's registration. A closed toast's closures live on until its
    /// overlay is swept, so the registration lives here instead, and goes
    /// when the toast leaves the queue ([`settle_toasts`]).
    toast_holds: HashMap<WindowId, VecDeque<Option<Rc<Registration>>>>,
    /// Open dialogs, by request id: the window, the handle and the answer
    /// owed, which `CloseDialog` or the window closing gives at once.
    dialogs: HashMap<u64, OpenDialog>,
    /// Where `UpdateCells` goes, by node (W6-D registers each grid).
    pub(crate) cell_grids: HashMap<NodeId, Rc<dyn CellGridOps>>,
    /// The hosted cells' requests and factories.
    pub(crate) cells: HostedCells,
}

/// The part of an op that waits for `init`.
type BeforeInit = Box<dyn FnOnce(&Rc<RefCell<CoreInner>>)>;

struct OpenDialog {
    window: WindowId,
    handle: crate::components::shell::DialogHandle,
    answer: Rc<RefCell<Option<Once>>>,
}

impl ShellOps {
    /// The outbox events and retirements go through.
    pub(crate) fn outbox(&self) -> Outbox {
        self.ledger.outbox.clone()
    }

    /// Node `id` was removed from the tree: its context menu goes, and if
    /// it was a table, so does every live hosted cell of it. Returns the
    /// content attached to those, which is removed with it.
    pub(crate) fn forget_node(&mut self, id: NodeId) -> Vec<NodeId> {
        self.context_menus.remove(&id);
        // A cell grid's writer goes with it (W6-D). Its composite keeps the
        // screen, and dropping either touches no core.
        self.cell_grids.remove(&id);
        for cell in self.cells.live.values_mut() {
            if cell.content == Some(id) {
                cell.content = None;
            }
        }
        let cells = self.cells.of_table(id);
        let contents = match cells.is_empty() {
            true => Vec::new(),
            false => self.release(cells),
        };
        self.subjects.remove(&id);
        contents
    }

    /// A registration of `callback` for as long as the caller has it.
    pub(crate) fn registration(&self, callback: CallbackId) -> Rc<Registration> {
        self.ledger.register(callback)
    }

    /// The client gave the composite `id` this `subject`.
    pub(crate) fn set_subject(&mut self, id: NodeId, subject: u64) {
        self.subjects.insert(id, subject);
    }

    /// The last `subject` of node `id`, for an event it has now.
    pub(crate) fn subject_of(&self, id: NodeId) -> u64 {
        self.subjects.get(&id).copied().unwrap_or(0)
    }

    /// End `cells`: one `CellsReleased` per table names those that were
    /// live, each once; then each factory nothing holds any more retires.
    /// Returns the content the client had attached, for the caller to
    /// remove.
    fn release(&mut self, cells: Vec<CellKey>) -> Vec<NodeId> {
        let mut by_table: Vec<(NodeId, Vec<CellKey>)> = Vec::new();
        let (mut contents, mut factories) = (Vec::new(), Vec::new());
        for key in cells {
            let Some(live) = self.cells.live.remove(&key) else {
                continue;
            };
            contents.extend(live.content);
            factories.push(live.factory);
            match by_table.iter_mut().find(|(t, _)| *t == live.table) {
                Some((_, keys)) => keys.push(key),
                None => by_table.push((live.table, vec![key])),
            }
        }
        let outbox = self.outbox();
        for (table, keys) in by_table {
            let now = self.subject_of(table);
            if let Some(Outgoing::Event(AppEvent::Node {
                id,
                subject,
                kind: NodeEventKind::CellsReleased(released),
                ..
            })) = outbox.0.borrow_mut().last_mut()
            {
                if (*id, *subject) == (table, now) {
                    released.extend(keys);
                    continue;
                }
            }
            outbox.event(AppEvent::Node {
                id: table,
                seq: 0,
                subject: now,
                kind: NodeEventKind::CellsReleased(keys),
            });
        }
        factories.sort();
        factories.dedup();
        for factory in factories {
            drop(settle_factory(self, factory));
        }
        contents
    }
}

/// `init` ran: the backend's capabilities are known and the app's scope
/// exists, so what waited for them happens now, in the order it was asked
/// for, as it would have after `init`.
pub(crate) fn init(rc: &Rc<RefCell<CoreInner>>) {
    install_commands(rc);
    let waiting = std::mem::take(&mut rc.borrow_mut().shell_ops.before_init);
    for op in waiting {
        op(rc);
    }
    super::context::release_parked(rc);
}

/// Run `op` now, or at `init` if that has not run yet.
fn once_initialized(
    rc: &Rc<RefCell<CoreInner>>,
    op: impl FnOnce(&Rc<RefCell<CoreInner>>) + 'static,
) {
    let ready = crate::view::presentation::app_scope(&mut *rc.borrow_mut()).is_some();
    if ready {
        op(rc);
    } else {
        rc.borrow_mut().shell_ops.before_init.push(Box::new(op));
    }
}

/// The app has quit: every request still open gets its one answer, every
/// live hosted cell its release, and then every callback still registered
/// its retirement, which the final batch delivers. Alerts answer as
/// `presentation` drops their callbacks.
pub(crate) fn shutdown(rc: &Rc<RefCell<CoreInner>>) {
    let dropped = {
        let Ok(mut inner) = rc.try_borrow_mut() else {
            return;
        };
        let files = std::mem::take(&mut inner.file_dialogs);
        let ops = &mut inner.shell_ops;
        let cells: Vec<CellKey> = ops.cells.live.keys().copied().collect();
        // The tree stays as the backend last saw it: nothing is removed.
        ops.release(cells);
        (
            files,
            std::mem::take(&mut ops.before_init),
            std::mem::take(&mut ops.dialogs),
        )
    };
    for dialog in dropped.2.values() {
        let once = dialog.answer.borrow_mut().take();
        drop(once);
    }
    drop(dropped);
    // Only now, after the answers and the releases: whoever else still
    // holds a closure (a toolbar whose scope goes later) runs it no more.
    let state = {
        let Ok(mut inner) = rc.try_borrow_mut() else {
            return;
        };
        let ops = &mut inner.shell_ops;
        ops.ledger.retire_all();
        (
            ops.commands.take(),
            ops.revision.take(),
            std::mem::take(&mut ops.toolbars),
            std::mem::take(&mut ops.window_shells),
            std::mem::take(&mut ops.context_menus),
            std::mem::take(&mut ops.toasts),
            std::mem::take(&mut ops.toast_holds),
            std::mem::take(&mut ops.cell_grids),
            std::mem::take(&mut ops.cells),
        )
    };
    drop(state);
}

/// Make `grid` what `Op::UpdateCells` for node `id` writes to, in the core
/// current on this thread (W6-D: a `CellGrid` composite, as it builds).
pub(crate) fn register_cell_grid(id: NodeId, grid: Rc<dyn CellGridOps>) {
    let Some(core) = super::context::CURRENT_CORE
        .with(|slot| slot.borrow().clone())
        .and_then(|core| core.upgrade())
    else {
        return;
    };
    let replaced = match core.try_borrow_mut() {
        Ok(mut inner) => inner.shell_ops.cell_grids.insert(id, grid),
        Err(_) => return,
    };
    // Its captures are dropped with the core released.
    drop(replaced);
}

/// A cell grid's side of `Op::UpdateCells`: W6-D implements it for each
/// `NodeKind::CellGrid` it creates and registers it in
/// [`ShellOps::cell_grids`].
pub(crate) trait CellGridOps {
    /// Apply a frame of ordered edits to the grid's screen.
    fn update(&self, frame: CellFrame) -> Result<(), OpError>;
}

// ---------------------------------------------------------------------------
// Dispatch

/// Whether the shell carries out `op` (not the tree on its own).
pub(crate) fn handles(op: &Op) -> bool {
    matches!(
        op,
        Op::ShowAlert { .. }
            | Op::ShowFileDialog { .. }
            | Op::ShowDialog { .. }
            | Op::CloseDialog { .. }
            | Op::ShowToast { .. }
            | Op::SetCommands { .. }
            | Op::SetCommandState { .. }
            | Op::SetToolbar { .. }
            | Op::SetContextMenu { .. }
            | Op::FocusWindow { .. }
            | Op::Announce { .. }
            | Op::UpdateCells { .. }
            | Op::AttachCell { .. }
    )
}

/// Carry out one shell op.
pub(crate) fn apply(rc: &Rc<RefCell<CoreInner>>, op: Op) -> Result<(), OpError> {
    match op {
        Op::ShowAlert {
            id,
            window,
            options,
        } => show_alert(rc, id, window, options),
        Op::ShowFileDialog {
            id,
            window,
            kind,
            options,
        } => show_file_dialog(rc, id, window, kind, options),
        Op::ShowDialog {
            id,
            window,
            dialog,
            content,
        } => show_dialog(rc, id, window, dialog, content),
        Op::CloseDialog { id } => {
            let open = rc.borrow_mut().shell_ops.dialogs.remove(&id);
            if let Some(open) = open {
                open.handle.close();
                // Unanswered: no action.
                let once = open.answer.borrow_mut().take();
                drop(once);
            }
            Ok(())
        }
        Op::ShowToast { window, toast } => show_toast(rc, window, toast),
        Op::SetCommands {
            commands,
            groups,
            standard,
        } => set_commands(rc, commands, groups, standard),
        Op::SetCommandState {
            command,
            enabled,
            checked,
        } => {
            let inner = rc.borrow();
            let state = inner
                .shell_ops
                .commands
                .as_ref()
                .and_then(|c| c.by_id.get(&command))
                .map(|c| c.state.clone());
            let revision = inner.shell_ops.revision.as_ref().map(|r| r.signal);
            drop(inner);
            let Some(state) = state else {
                return Err(OpError::UnknownCommand(command));
            };
            let _core = super::context::CurrentCoreGuard::enter(rc);
            crate::reactive::batch(|| {
                if state.enabled.get_untracked() != enabled {
                    state.enabled.set(enabled);
                }
                let before = state.checked.get_untracked();
                if before != checked {
                    state.checked.set(checked);
                }
                // It became a toggle, or stopped being one: the items are
                // built anew, since an item is one or the other.
                if before.is_some() != checked.is_some() {
                    if let Some(revision) = revision {
                        revision.update(|r| *r += 1);
                    }
                }
            });
            super::context::release_parked(rc);
            Ok(())
        }
        Op::SetToolbar { window, items } => set_toolbar(rc, window, items),
        Op::SetContextMenu { id, entries } => set_context_menu(rc, id, entries),
        Op::FocusWindow { window } => {
            rc.borrow().tree.client_window(window)?;
            once_initialized(rc, move |rc| {
                let mut inner = rc.borrow_mut();
                let supported = inner.capabilities.window_focus;
                if crate::view::chrome::require(
                    &mut *inner,
                    supported,
                    "window_focus",
                    "focusing a window",
                ) {
                    // Closed before `init`: nothing to focus.
                    let _ = inner.tree.apply_client_op(Op::FocusWindow { window });
                }
            });
            Ok(())
        }
        Op::Announce {
            window,
            message,
            priority,
        } => {
            if let Some(window) = window {
                rc.borrow().tree.client_window(window)?;
            }
            if message.is_empty() {
                return Ok(());
            }
            once_initialized(rc, move |rc| {
                let mut inner = rc.borrow_mut();
                let supported = inner.capabilities.announcements;
                if crate::view::chrome::require(
                    &mut *inner,
                    supported,
                    "announcements",
                    "an announcement",
                ) {
                    // Its window closed before `init`: nothing to read.
                    let _ = inner.tree.apply_client_op(Op::Announce {
                        window,
                        message,
                        priority,
                    });
                }
            });
            Ok(())
        }
        Op::UpdateCells { id, frame } => {
            let grid = {
                let inner = rc.borrow();
                inner.tree.owned(id)?;
                inner.shell_ops.cell_grids.get(&id).cloned()
            };
            match grid {
                Some(grid) => grid.update(frame),
                None => Err(OpError::WrongKind {
                    id,
                    expected: super::tree::NodeKind::CellGrid,
                }),
            }
        }
        Op::AttachCell { cell, content } => attach_cell(rc, cell, content),
        // `handles` names every op above.
        op => rc.borrow_mut().tree.apply_client_op(op),
    }
}

/// A new request id, or the error for a used one.
fn claim_request(inner: &mut CoreInner, id: u64) -> Result<(), OpError> {
    if !inner.shell_ops.requests.insert(id) {
        return Err(OpError::DuplicateRequest(id));
    }
    Ok(())
}

/// Run `f` with `window` current and the core current, in the window's
/// reactive scope, as a window's event handler would run.
fn in_window<R>(rc: &Rc<RefCell<CoreInner>>, window: WindowId, f: impl FnOnce() -> R) -> R {
    let _core = super::context::CurrentCoreGuard::enter(rc);
    let _window = super::context::CurrentWindowGuard::enter(Some(window));
    let scope = rc.borrow().composite.window_scope(window);
    match scope {
        Some(scope) => crate::reactive::run_in_scope(scope, f),
        None => f(),
    }
}

// ---------------------------------------------------------------------------
// Alerts, file panels, dialogs and toasts

fn show_alert(
    rc: &Rc<RefCell<CoreInner>>,
    id: u64,
    window: Option<WindowId>,
    options: AlertOptions,
) -> Result<(), OpError> {
    let once = {
        let mut inner = rc.borrow_mut();
        if let Some(window) = window {
            inner.tree.client_window(window)?;
        }
        claim_request(&mut inner, id)?;
        Once {
            outbox: inner.shell_ops.outbox(),
            // Its window closed, or the app quit: as if the user had
            // cancelled it.
            fallback: Some(AppEvent::Alert {
                id,
                button: options
                    .buttons
                    .iter()
                    .position(|b| b.role == ButtonRole::Cancel),
                suppressed: false,
            }),
        }
    };
    once_initialized(rc, move |rc| {
        let mut inner = rc.borrow_mut();
        if window.is_some_and(|w| inner.tree.client_window(w).is_err()) {
            return;
        }
        crate::view::presentation::request_alert(
            &mut *inner,
            window,
            options,
            Box::new(move |answer: AlertAnswer| {
                once.answer(AppEvent::Alert {
                    id,
                    button: answer.button,
                    suppressed: answer.suppressed,
                })
            }),
        );
    });
    Ok(())
}

fn show_file_dialog(
    rc: &Rc<RefCell<CoreInner>>,
    id: u64,
    window: WindowId,
    kind: crate::protocol::FileDialogKind,
    options: crate::protocol::FileDialogOptions,
) -> Result<(), OpError> {
    let once = {
        let mut inner = rc.borrow_mut();
        inner.tree.client_window(window)?;
        claim_request(&mut inner, id)?;
        Once {
            outbox: inner.shell_ops.outbox(),
            fallback: Some(AppEvent::FileDialog {
                id,
                paths: Vec::new(),
            }),
        }
    };
    let callback = move |paths: Vec<PathBuf>| once.answer(AppEvent::FileDialog { id, paths });
    once_initialized(rc, move |rc| {
        let mut inner = rc.borrow_mut();
        if inner.tree.client_window(window).is_err() {
            return;
        }
        if !inner.capabilities.file_dialogs {
            // No backend panel will answer: cancelled, once the outermost
            // dispatch finishes.
            inner
                .presentation
                .defer(window, Box::new(move || callback(Vec::new())));
            return;
        }
        let proto = inner.next_file_dialog;
        inner.next_file_dialog += 1;
        inner.file_dialogs.insert(
            proto,
            super::PendingFileDialog {
                window,
                callback: Box::new(callback),
            },
        );
        inner.tree.mutations.push(Mutation::ShowFileDialog {
            id: proto,
            window,
            kind,
            options,
        });
    });
    Ok(())
}

/// The action role a dialog or confirmation button's protocol role
/// stands for.
fn action_role(role: ButtonRole) -> crate::components::shell::ActionRole {
    use crate::components::shell::ActionRole;
    match role {
        ButtonRole::Default => ActionRole::Default,
        ButtonRole::Cancel => ActionRole::Cancel,
        ButtonRole::Destructive => ActionRole::Destructive,
        ButtonRole::Normal => ActionRole::Alternate,
    }
}

fn show_dialog(
    rc: &Rc<RefCell<CoreInner>>,
    id: u64,
    window: WindowId,
    dialog: super::tree::DialogSpec,
    content: NodeId,
) -> Result<(), OpError> {
    {
        let mut inner = rc.borrow_mut();
        inner.tree.client_window(window)?;
        inner.tree.attachable(content)?;
        if !inner
            .presentation
            .chrome
            .overlay_layers
            .contains_key(&window)
        {
            return Err(OpError::Unsupported(
                "Op::ShowDialog in a window without an overlay layer".into(),
            ));
        }
        claim_request(&mut inner, id)?;
    }
    let outbox = rc.borrow().shell_ops.outbox();
    let once = Rc::new(RefCell::new(Some(Once {
        outbox,
        fallback: Some(AppEvent::Dialog { id, action: None }),
    })));
    let answer = once.clone();
    let mut built =
        crate::components::shell::Dialog::new(dialog.title.clone(), move || crate::view::View {
            place: None,
            node: crate::view::ViewNode::Adopt(crate::view::AdoptView::new(content)),
        })
        .dismissal(dialog.dismissal.into())
        .toolbar(dialog.toolbar);
    for button in &dialog.actions {
        built = built.action(AlertAction::new(
            button.title.clone(),
            action_role(button.role),
        ));
    }
    let weak = Rc::downgrade(rc);
    built = built.on_action(move |action| {
        if let Some(once) = once.borrow_mut().take() {
            once.answer(AppEvent::Dialog { id, action });
        }
        if let Some(rc) = weak.upgrade() {
            if let Ok(mut inner) = rc.try_borrow_mut() {
                inner.shell_ops.dialogs.remove(&id);
            }
        }
    });
    let handle = in_window(rc, window, || built.show());
    // Dismissed while it was shown (an action that answers at once).
    if answer.borrow().is_some() {
        rc.borrow_mut().shell_ops.dialogs.insert(
            id,
            OpenDialog {
                window,
                handle,
                answer,
            },
        );
    }
    Ok(())
}

fn show_toast(
    rc: &Rc<RefCell<CoreInner>>,
    window: WindowId,
    toast: super::tree::ToastSpec,
) -> Result<(), OpError> {
    let (outbox, ledger) = {
        let inner = rc.borrow();
        inner.tree.client_window(window)?;
        if !inner
            .presentation
            .chrome
            .overlay_layers
            .contains_key(&window)
        {
            return Err(OpError::Unsupported(
                "Op::ShowToast in a window without an overlay layer".into(),
            ));
        }
        (inner.shell_ops.outbox(), inner.shell_ops.ledger.clone())
    };
    let mut built = crate::components::shell::Toast::new(toast.message).timeout(toast.timeout_ms);
    let mut hold = None;
    if let Some(action) = toast.action {
        hold = Some(ledger.register(action.callback));
        let (name, callback) = (toast.id.clone(), action.callback);
        built = built.action(action.title, move || {
            outbox.event(AppEvent::ToastAction {
                window,
                id: name.clone(),
                callback,
            });
        });
    }
    let toasts = rc
        .borrow_mut()
        .shell_ops
        .toasts
        .entry(window)
        .or_insert_with(crate::components::shell::Toasts::detached)
        .clone();
    rc.borrow_mut()
        .shell_ops
        .toast_holds
        .entry(window)
        .or_default()
        .push_back(hold);
    in_window(rc, window, || toasts.show(built));
    super::context::release_parked(rc);
    Ok(())
}

// ---------------------------------------------------------------------------
// Commands and menus

/// The shell command for `spec`, whose handler reports
/// `AppEvent::Command` with the spec's callback, and its state.
fn command(spec: &CommandSpec, ledger: &Rc<Ledger>, outbox: &Outbox) -> Registered {
    let state = CommandState::new(spec.enabled, spec.checked);
    let (e, k) = (state.clone(), state.clone());
    let mut c = Command::new(spec.id.clone(), spec.title.clone())
        .role(spec.role.into())
        .enabled_with(move || e.enabled.get())
        .checked_state_with(move || k.checked.get());
    if let Some(icon) = spec.icon {
        c = c.icon(icon);
    }
    if let Some(shortcut) = spec.shortcut {
        c = c.shortcut(shortcut);
    }
    if !spec.help.is_empty() {
        c = c.help(spec.help.clone());
    }
    if let Some(options) = &spec.confirm {
        c = c.confirm(confirmation(options));
    }
    let registration = ledger.register(spec.callback);
    let (id, callback, outbox) = (spec.id.clone(), spec.callback, outbox.clone());
    let run: Rc<dyn Fn(Option<RowMenuChoice>)> = Rc::new(move |row_menu| {
        let _held = &registration;
        let window = super::WindowHandle::current().map(|w| w.id());
        outbox.event(AppEvent::Command {
            id: id.clone(),
            callback,
            window,
            row_menu,
        });
    });
    let anywhere = run.clone();
    Registered {
        command: c.on_invoke(move || anywhere(None)),
        run,
        state,
        spec: Rc::new(spec.clone()),
    }
}

/// A command's confirmation, from the alert the client described.
fn confirmation(options: &AlertOptions) -> Alert {
    let mut alert = Alert::new(options.title.clone())
        .style(options.style)
        .behavior(options.behavior)
        .presentation(options.presentation);
    if !options.message.is_empty() {
        alert = alert.message(options.message.clone());
    }
    for button in &options.buttons {
        alert = alert.action(AlertAction::new(
            button.title.clone(),
            action_role(button.role),
        ));
    }
    alert
}

/// Check the entries of a menu against the commands: every id is known.
fn check_entries(
    entries: &[MenuEntrySpec],
    known: &dyn Fn(&str) -> bool,
    separators: bool,
) -> Result<(), OpError> {
    for entry in entries {
        match entry {
            MenuEntrySpec::Command(id) if !known(id) => {
                return Err(OpError::UnknownCommand(id.clone()))
            }
            MenuEntrySpec::Command(_) => {}
            MenuEntrySpec::Separator if !separators => {
                return Err(OpError::Unsupported(
                    "MenuEntrySpec::Separator in a command group (context menus only)".into(),
                ))
            }
            MenuEntrySpec::Separator => {}
            MenuEntrySpec::Submenu { entries, .. } => check_entries(entries, known, separators)?,
        }
    }
    Ok(())
}

/// The commands of a group's entries, a submenu as a submenu entry.
fn group_commands(
    group: &CommandGroup,
    entries: &[MenuEntrySpec],
    by_id: &HashMap<String, Registered>,
) -> Vec<Command> {
    let mut out = Vec::new();
    for entry in entries {
        match entry {
            MenuEntrySpec::Command(id) => {
                if let Some(c) = by_id.get(id) {
                    out.push(c.command.clone());
                }
            }
            MenuEntrySpec::Separator => {}
            MenuEntrySpec::Submenu { title, entries } => {
                let children = group_commands(group, entries, by_id);
                let mut entry =
                    Command::new(format!("submenu:{}/{title}", group.title()), title.clone());
                entry.submenu = Some(Rc::new(children));
                out.push(entry);
            }
        }
    }
    out
}

fn set_commands(
    rc: &Rc<RefCell<CoreInner>>,
    specs: Vec<CommandSpec>,
    groups: Vec<(CommandGroupSpec, Vec<MenuEntrySpec>)>,
    standard: StandardCommandsSpec,
) -> Result<(), OpError> {
    let mut ids = HashSet::new();
    for spec in &specs {
        if !ids.insert(spec.id.as_str()) {
            return Err(OpError::Unsupported(format!(
                "command {:?} declared twice in Op::SetCommands",
                spec.id
            )));
        }
    }
    for (_, entries) in &groups {
        check_entries(entries, &|id| ids.contains(id), false)?;
    }
    let (ledger, outbox) = {
        let inner = rc.borrow();
        (inner.shell_ops.ledger.clone(), inner.shell_ops.outbox())
    };
    // A command declared again as it was stays registered, so what shows
    // it need not be built again.
    let kept: HashMap<String, Registered> = {
        let inner = rc.borrow();
        let old = inner.shell_ops.commands.as_ref();
        specs
            .iter()
            .filter_map(|spec| {
                let known = old?.by_id.get(&spec.id)?;
                known.is(spec).then(|| (spec.id.clone(), known.clone()))
            })
            .collect()
    };
    let by_id: HashMap<String, Registered> = specs
        .iter()
        .map(|spec| {
            let registered = kept.get(&spec.id).cloned();
            let new = || command(spec, &ledger, &outbox);
            (spec.id.clone(), registered.unwrap_or_else(new))
        })
        .collect();
    let mut commands = Commands::new();
    commands.standard = StandardCommands {
        edit: standard.edit,
        window: standard.window,
        quit: standard.quit,
    };
    for (group, entries) in &groups {
        let group: CommandGroup = group.clone().into();
        let list = group_commands(&group, entries, &by_id);
        commands = commands.group(group, list);
    }
    let first = rc.borrow().shell_ops.commands.is_none();
    if first {
        let name = rc
            .borrow()
            .app
            .upgrade()
            .and_then(|app| {
                let named = app.shell.0.as_ref().map(|s| s.name());
                named
                    .filter(|n| !n.is_empty())
                    .or_else(|| app.windows.first().map(|w| w.title.clone()))
            })
            .or_else(|| rc.borrow().shell_ops.name.clone());
        let shell = Rc::new(crate::components::shell::OpsShell::new(name));
        shell.replace_commands(commands);
        rc.borrow_mut().shell_ops.commands = Some(OpsCommands {
            shell,
            installed: false,
            by_id,
            groups,
            standard,
        });
        install_commands(rc);
    } else {
        // Commands that only context menus show come and go with the views
        // that have them, often while the user types: the menu bar and the
        // toolbars, with the search field in one, are left alone then.
        let shown_changed = {
            let inner = rc.borrow();
            let old = inner.shell_ops.commands.as_ref().expect("just checked");
            let mut shown: HashSet<String> =
                old.in_menu_bar().into_iter().map(String::from).collect();
            for items in inner.shell_ops.toolbars.values() {
                shown.extend(items.with_untracked(|items| {
                    items
                        .iter()
                        .filter_map(|item| match &item.role {
                            ToolbarItemRoleSpec::Command(id) => Some(id.clone()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                }));
            }
            old.groups != groups
                || old.standard != standard
                || shown.iter().any(|id| !kept.contains_key(id))
        };
        let (shell, old) = {
            let mut inner = rc.borrow_mut();
            let ops = inner.shell_ops.commands.as_mut().expect("just checked");
            let old = std::mem::replace(&mut ops.by_id, by_id);
            ops.groups = groups;
            ops.standard = standard;
            (ops.shell.clone(), old)
        };
        let revision = commands_revision(rc);
        let _core = super::context::CurrentCoreGuard::enter(rc);
        if shown_changed {
            // The menu bar and the toolbars rebuild from the new commands;
            // an open menu keeps the old ones until it goes.
            shell.replace_commands(commands);
            revision.update(|r| *r += 1);
        }
        crate::reactive::batch(|| {
            for spec in specs.iter().filter(|s| kept.contains_key(&s.id)) {
                let state = &kept[&spec.id].state;
                if state.enabled.get_untracked() != spec.enabled {
                    state.enabled.set(spec.enabled);
                }
                if state.checked.get_untracked() != spec.checked {
                    state.checked.set(spec.checked);
                }
            }
        });
        drop(old);
    }
    super::context::release_parked(rc);
    Ok(())
}

/// The client opened a window called `title`: its first names the app (its
/// menu, About and Quit), unless the app has a name.
pub(crate) fn name_app(rc: &Rc<RefCell<CoreInner>>, title: &str) {
    let named = {
        let mut inner = rc.borrow_mut();
        if inner.shell_ops.name.is_some() {
            return;
        }
        inner.shell_ops.name = Some(title.into());
        let commands = inner.shell_ops.commands.as_ref();
        commands.is_some_and(|c| c.shell.name_if_none(title))
    };
    // A menu bar that is up shows the name.
    if named {
        let revision = commands_revision(rc);
        let _core = super::context::CurrentCoreGuard::enter(rc);
        revision.update(|r| *r += 1);
    }
}

/// The signal each `SetCommands` bumps.
fn commands_revision(rc: &Rc<RefCell<CoreInner>>) -> Signal<u64> {
    if let Some(revision) = &rc.borrow().shell_ops.revision {
        return revision.signal;
    }
    let revision = Revision::new();
    let signal = revision.signal;
    rc.borrow_mut().shell_ops.revision = Some(revision);
    signal
}

/// Install the menu bar of the client's commands, once, as soon as the app
/// can have one: at `init`, or with the first `SetCommands` after it.
fn install_commands(rc: &Rc<RefCell<CoreInner>>) {
    let shell = {
        let mut inner = rc.borrow_mut();
        let ready = crate::view::presentation::app_scope(&mut *inner).is_some();
        match inner.shell_ops.commands.as_mut() {
            Some(commands) if ready && !commands.installed => {
                commands.installed = true;
                commands.shell.clone()
            }
            _ => return,
        }
    };
    let revision = commands_revision(rc);
    let _core = super::context::CurrentCoreGuard::enter(rc);
    crate::view::presentation::install_menu_bar(
        super::context::host_handle(rc),
        Rc::new(move || {
            revision.get();
            shell.menu_bar()
        }),
    );
}

/// The ops client's current command `id`.
fn registered(rc: &Rc<RefCell<CoreInner>>, id: &str) -> Option<Registered> {
    let inner = rc.borrow();
    inner.shell_ops.commands.as_ref()?.by_id.get(id).cloned()
}

fn current_command(rc: &Rc<RefCell<CoreInner>>, id: &str) -> Option<Command> {
    registered(rc, id).map(|c| c.command)
}

fn is_known(inner: &CoreInner, id: &str) -> bool {
    inner
        .shell_ops
        .commands
        .as_ref()
        .is_some_and(|c| c.by_id.contains_key(id))
}

// ---------------------------------------------------------------------------
// Toolbars

fn set_toolbar(
    rc: &Rc<RefCell<CoreInner>>,
    window: WindowId,
    items: Vec<ToolbarItemSpec>,
) -> Result<(), OpError> {
    {
        let inner = rc.borrow();
        inner.tree.client_window(window)?;
        for item in &items {
            if let ToolbarItemRoleSpec::Command(id) = &item.role {
                if !is_known(&inner, id) {
                    return Err(OpError::UnknownCommand(id.clone()));
                }
            }
        }
    }
    once_initialized(rc, move |rc| install_toolbar(rc, window, items));
    Ok(())
}

/// What the shell components of the client window being built share.
/// `None` in a Rust window, and outside any.
pub(crate) fn client_window_shell() -> Option<Rc<WindowShell>> {
    let (window, rc) = super::context::current_window_in_core().ok()?;
    window_shell(&rc, window)
}

/// `window`'s, if the client opened it and it is still open.
pub(crate) fn window_shell(
    rc: &Rc<RefCell<CoreInner>>,
    window: WindowId,
) -> Option<Rc<WindowShell>> {
    let scope = {
        let inner = rc.try_borrow().ok()?;
        if let Some(shell) = inner.shell_ops.window_shells.get(&window) {
            return Some(shell.clone());
        }
        inner.tree.client_window(window).ok()?;
        inner.composite.window_scope(window)?
    };
    let shell = Rc::new(crate::reactive::run_in_scope(scope, WindowShell::new));
    let shells = &mut rc.borrow_mut().shell_ops.window_shells;
    Some(shells.entry(window).or_insert(shell).clone())
}

/// Show `items` in `window`'s toolbar, unless the window has closed.
fn install_toolbar(rc: &Rc<RefCell<CoreInner>>, window: WindowId, items: Vec<ToolbarItemSpec>) {
    if rc.borrow().tree.client_window(window).is_err() {
        return;
    }
    let Some(shell) = window_shell(rc, window) else {
        return;
    };
    // Without items, or on a backend without toolbars, there is none for the
    // sidebar's toggle to be in.
    let shown = !items.is_empty() && rc.borrow().capabilities.toolbars;
    let existing = rc.borrow().shell_ops.toolbars.get(&window).copied();
    if let Some(signal) = existing {
        let _core = super::context::CurrentCoreGuard::enter(rc);
        crate::reactive::batch(|| {
            signal.set(items);
            shell.shell_toolbar.set(shown);
        });
        super::context::release_parked(rc);
        return;
    }
    let weak = Rc::downgrade(rc);
    let outbox = rc.borrow().shell_ops.outbox();
    let revision = commands_revision(rc);
    let handle = super::context::host_handle(rc);
    in_window(rc, window, || {
        let items = signal(items);
        shell.shell_toolbar.set(shown);
        let builder = Rc::new(move || {
            revision.get();
            let mut toolbar = crate::view::Toolbar::new();
            let Some(rc) = weak.upgrade() else {
                return toolbar;
            };
            let items = items.get();
            if !items.is_empty() {
                let shell = shell.clone();
                toolbar = toolbar.leading(move || sidebar_toggle_item(&shell));
            }
            for spec in items {
                for item in toolbar_items(&rc, window, spec, &outbox) {
                    toolbar = toolbar.item(item);
                }
            }
            toolbar
        });
        crate::view::chrome::install_toolbar(handle, window, builder);
        rc.borrow_mut().shell_ops.toolbars.insert(window, items);
    });
    super::context::release_parked(rc);
}

/// The native toolbar items for a client's spec: one, or one button per
/// option of a choice, as the shell lowers a choice.
fn toolbar_items(
    rc: &Rc<RefCell<CoreInner>>,
    window: WindowId,
    spec: ToolbarItemSpec,
    outbox: &Outbox,
) -> Vec<crate::view::ToolbarItem> {
    use crate::view::ToolbarItem;
    let items = match spec.role {
        ToolbarItemRoleSpec::Command(id) => {
            let Some(command) = current_command(rc, &id) else {
                return Vec::new();
            };
            let mut item = ToolbarItem::button(command.props.title.clone());
            if let Some(icon) = command.props.icon {
                item = item.icon(icon);
            }
            if let Some(help) = command.props.help.clone() {
                item = item.tooltip(help);
            }
            let (e, c, run) = (command.clone(), command.clone(), command);
            item = item.enabled(move || e.is_enabled());
            if crate::reactive::untrack(|| c.is_checked()).is_some() {
                item = item.checked(move || c.is_checked().unwrap_or(false));
            }
            vec![item.on_action(move || {
                crate::components::shell::OpsShell::invoke(&run);
            })]
        }
        ToolbarItemRoleSpec::Search {
            id,
            placeholder,
            text,
        } => {
            let outbox = outbox.clone();
            vec![ToolbarItem::search(placeholder)
                .text(text)
                .on_change(move |text: String| {
                    outbox.event(AppEvent::ToolbarSearch {
                        window,
                        item: id.clone(),
                        text,
                    })
                })]
        }
        ToolbarItemRoleSpec::FlexibleSpace => vec![ToolbarItem::flexible_space()],
        ToolbarItemRoleSpec::Separator => vec![ToolbarItem::separator()],
        ToolbarItemRoleSpec::Choice {
            id,
            options,
            selected,
        } => options
            .into_iter()
            .enumerate()
            .map(|(i, (title, icon))| {
                let outbox = outbox.clone();
                let id = id.clone();
                let mut button = ToolbarItem::button(title)
                    .placement(crate::protocol::ToolbarPlacement::Principal)
                    .checked(i as u32 == selected)
                    .on_action(move || {
                        outbox.event(AppEvent::ToolbarChoice {
                            window,
                            item: id.clone(),
                            selected: i,
                        })
                    });
                if let Some(icon) = icon {
                    button = button.icon(icon);
                }
                button
            })
            .collect(),
    };
    match spec.placement {
        Some(placement) => items.into_iter().map(|i| i.placement(placement)).collect(),
        None => items,
    }
}

// ---------------------------------------------------------------------------
// Context menus

pub(crate) fn set_context_menu(
    rc: &Rc<RefCell<CoreInner>>,
    id: NodeId,
    entries: Vec<MenuEntrySpec>,
) -> Result<(), OpError> {
    check_menu(&rc.borrow(), id, &entries)?;
    let has = !entries.is_empty();
    {
        let mut inner = rc.borrow_mut();
        let had = if has {
            inner.shell_ops.context_menus.insert(id, entries).is_some()
        } else {
            inner.shell_ops.context_menus.remove(&id).is_some()
        };
        if inner.composite.composites.contains_key(&id) {
            drop(inner);
            // The entries are read when the menu opens; whether there is
            // one is part of what the kind builds.
            if had != has {
                super::tree::composite::host::bump(rc, id);
            }
            return Ok(());
        }
        inner.tree.apply_client_op(Op::SetProp {
            id,
            prop: Prop::ContextMenu(has),
        })?;
    }
    Ok(())
}

/// Whether the node `id` can have the menu `entries`.
pub(crate) fn check_menu(
    inner: &CoreInner,
    id: NodeId,
    entries: &[MenuEntrySpec],
) -> Result<(), OpError> {
    inner.tree.owned(id)?;
    let composite = inner.composite.composites.get(&id);
    if composite.is_some_and(|c| !c.spec.context_menu) && !entries.is_empty() {
        return Err(OpError::UnknownProp {
            id,
            name: "ContextMenu".into(),
        });
    }
    check_entries(entries, &|c| is_known(inner, c), true)
}

/// The context menu the ops client gave the composite `id`, if any: built
/// anew from its entries each time it opens.
pub(crate) fn client_menu(
    rc: &Rc<RefCell<CoreInner>>,
    id: NodeId,
    rows: Option<RowMenuChoice>,
) -> Option<Rc<dyn Fn() -> crate::view::Menu>> {
    rc.borrow().shell_ops.context_menus.get(&id)?;
    let weak = Rc::downgrade(rc);
    Some(Rc::new(move || {
        let menu = crate::view::Menu::new("");
        let Some(rc) = weak.upgrade() else {
            return menu;
        };
        if is_gated(&rc.borrow(), id) {
            return menu;
        }
        let entries = rc.borrow().shell_ops.context_menus.get(&id).cloned();
        context_entries(&rc, menu, &entries.unwrap_or_default(), id, rows.as_ref())
    }))
}

/// The row menu of composite `id`, which opens for the rows `keys`. The client
/// hears of it before the commands it may invoke, and each of those says whose
/// menu it was chosen in, as that is now.
pub(crate) fn row_menu(
    rc: &Rc<RefCell<CoreInner>>,
    id: NodeId,
    keys: Vec<String>,
) -> crate::view::Menu {
    let subject = rc.borrow().shell_ops.subject_of(id);
    let rows = RowMenuChoice::new(id, subject, keys.clone());
    let menu = match client_menu(rc, id, Some(rows)) {
        Some(menu) => menu(),
        None => crate::view::Menu::new(""),
    };
    if !menu.is_empty() {
        let outbox = rc.borrow().shell_ops.outbox();
        outbox.event(AppEvent::Node {
            id,
            seq: 0,
            subject,
            kind: NodeEventKind::RowMenuShown(keys),
        });
    }
    menu
}

/// The context menu the ops client gave the node of `widget`, as the
/// builder layer's menu source.
pub(crate) fn context_menu_source(
    rc: &Rc<RefCell<CoreInner>>,
    widget: crate::protocol::WidgetId,
) -> Option<crate::view::presentation::ContextMenuSource> {
    let (node, entries) = {
        let inner = rc.borrow();
        let node = inner.tree.node_of(widget)?;
        (node, inner.shell_ops.context_menus.get(&node)?.clone())
    };
    let weak = Rc::downgrade(rc);
    Some(crate::view::presentation::ContextMenuSource {
        build: crate::view::presentation::menu_of_widget(move || {
            let mut menu = crate::view::Menu::new("");
            if let Some(rc) = weak.upgrade() {
                if !is_gated(&rc.borrow(), node) {
                    menu = context_entries(&rc, menu, &entries, node, None);
                }
            }
            menu
        }),
        owner: None,
        mounted: None,
    })
}

fn context_entries(
    rc: &Rc<RefCell<CoreInner>>,
    mut menu: crate::view::Menu,
    entries: &[MenuEntrySpec],
    node: NodeId,
    rows: Option<&RowMenuChoice>,
) -> crate::view::Menu {
    let shell = rc
        .borrow()
        .shell_ops
        .commands
        .as_ref()
        .map(|c| c.shell.clone());
    for entry in entries {
        match entry {
            MenuEntrySpec::Command(id) => {
                if let (Some(found), Some(shell)) = (registered(rc, id), &shell) {
                    let mut command = found.command;
                    let (weak, rows) = (Rc::downgrade(rc), rows.cloned());
                    command = command.on_invoke(move || {
                        // Its widget may be stale since it opened.
                        let gated = |rc: Rc<RefCell<CoreInner>>| is_gated(&rc.borrow(), node);
                        if !weak.upgrade().is_some_and(gated) {
                            (found.run)(rows.clone());
                        }
                    });
                    menu = menu.item(shell.menu_item(&command));
                }
            }
            MenuEntrySpec::Separator => menu = menu.separator(),
            MenuEntrySpec::Submenu { title, entries } => {
                let sub = crate::view::Menu::new(title.clone());
                let sub = context_entries(rc, sub, entries, node, rows);
                menu = menu.submenu(sub);
            }
        }
    }
    menu
}

// ---------------------------------------------------------------------------
// Hosted cells

/// One requested cell, until its `CellsReleased`.
#[derive(Clone, Copy)]
struct LiveCell {
    table: NodeId,
    factory: CallbackId,
    /// The content the client attached. A cell with a `shown` mounts it
    /// from there; without one it stays detached (`UiCore::want_cells`).
    content: Option<NodeId>,
    /// Told of the content when it is attached.
    shown: Option<Signal<Option<NodeId>>>,
}

/// The ledger of hosted cells (`WAVE6.md` §2.5, "Hosted cells").
#[derive(Default)]
pub(crate) struct HostedCells {
    live: HashMap<CellKey, LiveCell>,
    /// How many row records name each factory, by table.
    named: HashMap<CallbackId, usize>,
    /// Factories with a live registration in the ledger.
    registrations: HashMap<CallbackId, Rc<Registration>>,
    /// How many cells were mounted, which tells two of them apart.
    mounts: u32,
}

impl HostedCells {
    /// Whether `cell` was requested and not released.
    pub(crate) fn is_live(&self, cell: &CellKey) -> bool {
        self.live.contains_key(cell)
    }

    /// Whether `content` is attached to a live cell.
    pub(super) fn holds(&self, content: NodeId) -> bool {
        self.live.values().any(|c| c.content == Some(content))
    }

    /// The live cells of `table`.
    fn of_table(&self, table: NodeId) -> Vec<CellKey> {
        self.live
            .iter()
            .filter(|(_, c)| c.table == table)
            .map(|(k, _)| *k)
            .collect()
    }
}

/// The rows core names `factory` in one more (`true`) or one fewer row
/// record of its table. A factory no record names and no live cell uses is
/// retired, after the `CellsReleased` of its last cell.
pub(crate) fn name_factory(rc: &Rc<RefCell<CoreInner>>, factory: CallbackId, named: bool) {
    let mut inner = rc.borrow_mut();
    let ops = &mut inner.shell_ops;
    if named {
        *ops.cells.named.entry(factory).or_default() += 1;
        if !ops.cells.registrations.contains_key(&factory) {
            let registration = ops.ledger.register(factory);
            ops.cells.registrations.insert(factory, registration);
        }
    } else if let Some(count) = ops.cells.named.get_mut(&factory) {
        *count -= 1;
        if *count == 0 {
            ops.cells.named.remove(&factory);
        }
    }
    let retire = settle_factory(ops, factory);
    drop(inner);
    drop(retire);
}

/// The factory's registration, if nothing holds it any more (dropping it
/// retires the id).
fn settle_factory(ops: &mut ShellOps, factory: CallbackId) -> Option<Rc<Registration>> {
    let named = ops.cells.named.contains_key(&factory);
    let used = ops.cells.live.values().any(|c| c.factory == factory);
    if named || used {
        return None;
    }
    ops.cells.registrations.remove(&factory)
}

/// The rows core wants `requests` built for its table `table`: one
/// `CellsWanted` names each cell and the factory to run. A request for a
/// cell already live is a bug in the rows core and is skipped.
pub(crate) fn want_cells(rc: &Rc<RefCell<CoreInner>>, table: NodeId, requests: Vec<CellRequest>) {
    want(rc, table, requests, None);
}

/// A registration of `factory`, held by a row that names it.
pub(crate) fn keep_factory(rc: &Rc<RefCell<CoreInner>>, factory: CallbackId) -> Rc<Registration> {
    rc.borrow().shell_ops.ledger.register(factory)
}

/// Ask the client for one cell of composite `table`, whose content `shown`
/// is told of. The key is new; it means nothing to the client but which
/// cell it answers for.
pub(crate) fn want_cell(
    rc: &Rc<RefCell<CoreInner>>,
    table: NodeId,
    factory: CallbackId,
    column: crate::protocol::ColumnId,
    shown: Signal<Option<NodeId>>,
) -> CellKey {
    let mount = {
        let mounts = &mut rc.borrow_mut().shell_ops.cells.mounts;
        *mounts = mounts.wrapping_add(1);
        *mounts
    };
    let (widget, row) = (crate::protocol::WidgetId(0), crate::protocol::RowId(0));
    let cell = CellKey::new(widget, row, column, mount);
    want(
        rc,
        table,
        vec![CellRequest::new(cell, factory)],
        Some(shown),
    );
    cell
}

fn want(
    rc: &Rc<RefCell<CoreInner>>,
    table: NodeId,
    requests: Vec<CellRequest>,
    shown: Option<Signal<Option<NodeId>>>,
) {
    let mut inner = rc.borrow_mut();
    let mut sent = Vec::new();
    for request in requests {
        if inner.shell_ops.cells.live.contains_key(&request.cell) {
            debug_assert!(false, "cell {:?} requested twice", request.cell);
            continue;
        }
        inner.shell_ops.cells.live.insert(
            request.cell,
            LiveCell {
                table,
                factory: request.factory,
                content: None,
                shown,
            },
        );
        if !inner
            .shell_ops
            .cells
            .registrations
            .contains_key(&request.factory)
        {
            let registration = inner.shell_ops.ledger.register(request.factory);
            inner
                .shell_ops
                .cells
                .registrations
                .insert(request.factory, registration);
        }
        sent.push(request);
    }
    if sent.is_empty() {
        return;
    }
    // Rows built together ask together, unless the table is of something
    // else by now.
    let outbox = inner.shell_ops.outbox();
    let now = inner.shell_ops.subject_of(table);
    if let Some(Outgoing::Event(AppEvent::Node {
        id,
        subject,
        kind: NodeEventKind::CellsWanted(wanted),
        ..
    })) = outbox.0.borrow_mut().last_mut()
    {
        if (*id, *subject) == (table, now) {
            wanted.extend(sent);
            return;
        }
    }
    outbox.event(AppEvent::Node {
        id: table,
        seq: 0,
        subject: now,
        kind: NodeEventKind::CellsWanted(sent),
    });
}

/// The rows core ends these cells (their row was removed or released, or
/// their content is built anew, or the table went): one `CellsReleased`
/// per table names those that were live, each once, and any content the
/// client attached is disposed. Then each factory nothing holds any more
/// retires.
pub(crate) fn release_cells(rc: &Rc<RefCell<CoreInner>>, cells: Vec<CellKey>) {
    let contents = rc.borrow_mut().shell_ops.release(cells);
    for content in contents {
        dispose(rc, content);
    }
}

/// Every live cell of `table`, for a table that is destroyed.
pub(crate) fn cells_of(rc: &Rc<RefCell<CoreInner>>, table: NodeId) -> Vec<CellKey> {
    rc.borrow().shell_ops.cells.of_table(table)
}

/// Remove a client node for good.
fn dispose(rc: &Rc<RefCell<CoreInner>>, content: NodeId) {
    let removed = {
        let mut inner = rc.borrow_mut();
        let Ok(key) = inner.tree.key(content) else {
            return;
        };
        inner.tree.remove(key)
    };
    rc.borrow_mut().forget(removed);
    super::context::release_parked(rc);
}

fn attach_cell(rc: &Rc<RefCell<CoreInner>>, cell: CellKey, content: NodeId) -> Result<(), OpError> {
    let live = {
        let mut inner = rc.borrow_mut();
        // The same attach again changes nothing, wherever the content is
        // by now.
        let attached = inner.shell_ops.cells.live.get(&cell);
        if attached.and_then(|c| c.content) == Some(content) {
            return Ok(());
        }
        // Content already in another live cell stays there.
        if inner.shell_ops.cells.holds(content) {
            return Err(OpError::RootNotDetached(content));
        }
        inner.tree.attachable(content)?;
        match inner.shell_ops.cells.live.get_mut(&cell) {
            Some(live) if live.content.is_none() => {
                live.content = Some(content);
                let (shown, table) = (live.shown, live.table);
                if shown.is_some() {
                    // Kept, as a slot's child is, when the row that shows
                    // it is built anew.
                    let key = inner.tree.key(content)?;
                    inner.tree.nodes[key].slot_owner = Some(table);
                }
                Some(shown)
            }
            // A second attach for the same request replaces nothing: the
            // late content is disposed like one for a dead key.
            _ => None,
        }
    };
    match live {
        Some(Some(shown)) => {
            let _core = super::context::CurrentCoreGuard::enter(rc);
            let _ = shown.try_set(Some(content));
        }
        Some(None) => {}
        None => dispose(rc, content),
    }
    Ok(())
}

impl super::UiCore {
    /// Ask the ops client to build hosted cells of table `table` (a node of
    /// the client's): one `NodeEventKind::CellsWanted` names each cell and
    /// the factory its row's record registered. For the rows core (W6-C).
    pub fn want_cells(&self, table: NodeId, requests: Vec<CellRequest>) {
        want_cells(&self.inner, table, requests);
    }

    /// End hosted cells: each one that was requested and not yet released
    /// gets its one `NodeEventKind::CellsReleased`, and the content the
    /// client attached for it is disposed. A factory that no row names
    /// and no live cell uses any more is retired afterwards. For the rows
    /// core (W6-C), when a row is removed or released, a cell's content is
    /// built anew, or the table goes.
    pub fn release_cells(&self, cells: Vec<CellKey>) {
        release_cells(&self.inner, cells);
    }

    /// End every live hosted cell of table `table`, as
    /// [`release_cells`](super::UiCore::release_cells) does, for a table that is destroyed.
    pub fn release_table_cells(&self, table: NodeId) {
        let cells = cells_of(&self.inner, table);
        release_cells(&self.inner, cells);
    }

    /// One more (`named`) or one fewer row record names `factory`. A
    /// factory nothing names and no live cell uses is retired.
    pub fn name_cell_factory(&self, factory: CallbackId, named: bool) {
        name_factory(&self.inner, factory, named);
    }

    /// Whether hosted cell `cell` was requested and not yet released.
    pub fn cell_is_live(&self, cell: CellKey) -> bool {
        self.inner.borrow().shell_ops.cells.is_live(&cell)
    }

    /// The content the client attached for live cell `cell`, which the
    /// stub keeps detached until the rows core mounts it (W6-C).
    pub fn attached_cell(&self, cell: CellKey) -> Option<NodeId> {
        self.inner
            .borrow()
            .shell_ops
            .cells
            .live
            .get(&cell)
            .and_then(|c| c.content)
    }
}
