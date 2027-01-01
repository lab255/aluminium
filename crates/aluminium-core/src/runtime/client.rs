//! The core as a host for ops clients and for work from other threads:
//! the [`UiHandle`] queue, app-event delivery, and local tasks.

use super::batches::{name, outdated, Refusal, Refusals};
use super::context::{CurrentCoreGuard, CurrentWindowGuard};
use super::handle::{Message, Shared, TaskSlot, UiHandle};
use super::tree::composite::host::{hold_selections, Selections};
use super::tree::{AppEvent, BatchId, NodeId, Op, OpError};
use super::UiCore;
use crate::protocol::{Event, Mutation, PointerEvent, TextEdit};
use crate::reactive::batch;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// How many queued messages one [`UiCore::wake`] (or any event) runs at
/// most.
pub(super) const DRAIN_BUDGET: usize = 64;

/// Owned by every `UiCore` clone: when the last one drops, the handle
/// queue closes and the local tasks are dropped, whatever else (effects,
/// say) keeps the core's state alive.
pub(super) struct QueueOwner {
    pub(super) shared: Arc<Shared>,
    pub(super) inner: std::rc::Weak<RefCell<super::CoreInner>>,
}

impl Drop for QueueOwner {
    fn drop(&mut self) {
        // The last clone of the core: tear it down (a no-op after quit).
        // Panics inside are contained and recorded; a drop never unwinds.
        if let Some(inner) = self.inner.upgrade() {
            if let Some(payload) = super::teardown(&inner) {
                if let Ok(mut core) = inner.try_borrow_mut() {
                    core.panic.get_or_insert(super::panic::message(&*payload));
                }
            }
        }
        // Normally already closed by the teardown.
        for message in self.shared.close() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(message)));
        }
        if cfg!(debug_assertions) {
            crate::headless::detached::forget_midnights();
        }
    }
}

impl UiCore {
    /// A handle other threads use to post work to this core.
    pub fn handle(&self) -> UiHandle {
        UiHandle {
            shared: self.inner.borrow().shared.clone(),
        }
    }

    /// Install the function a [`UiHandle`] calls, from any thread, after
    /// posting work. It must arrange for [`UiCore::wake`] to run on the UI
    /// thread soon (post a no-op event to the platform's loop, say), and
    /// must not call into the core itself.
    ///
    /// If work is already waiting (posted before the waker was installed,
    /// or left over from a drain that spent its budget), the new waker is
    /// called at once.
    pub fn set_waker(&self, waker: impl Fn() + Send + Sync + 'static) {
        let shared = self.inner.borrow().shared.clone();
        shared.set_waker(Some(Arc::new(waker)));
        if shared.has_pending() {
            shared.rewake();
        }
    }

    /// Whether work posted through a [`UiHandle`] is waiting for
    /// [`UiCore::wake`].
    pub fn has_posted_work(&self) -> bool {
        self.inner.borrow().shared.has_pending()
    }

    /// Run the work posted through [`UiHandle`]s, in order, and return the
    /// resulting mutation batch. Backends call this on the UI thread after
    /// their waker fires. Same as [`UiCore::flush`].
    pub fn wake(&self) -> Vec<Mutation> {
        self.flush()
    }

    /// Apply ops from a client on the UI thread. Mutations come out of the
    /// next [`UiCore::flush`] (or event). On error, the failing op and
    /// those after it are not applied. In a batch that starts with an
    /// [`Op::Batch`] a refused op is no error of this call: the client hears
    /// an [`AppEvent::Rejected`], and the others are applied.
    ///
    /// # Errors
    ///
    /// The first op's error, or one for the whole batch:
    /// [`OpError::Quitting`] once the app is quitting or has quit, and
    /// [`OpError::BadBatch`]. Of a batch with a name the client hears that as
    /// an event too.
    pub fn apply_ops(&self, ops: &[Op]) -> Result<(), OpError> {
        self.apply_or_refuse(ops).map_err(|refusal| {
            let error = refusal.error.clone();
            if refusal.batch.is_some() {
                self.tell_refusal(*refusal);
            }
            error
        })
    }

    fn tell_refusal(&self, refusal: Refusal) {
        self.inner.borrow_mut().app_events.push(refusal.event());
    }

    fn apply_or_refuse(&self, ops: &[Op]) -> Result<(), Box<Refusal>> {
        let id = name(ops);
        if !self.inner.borrow().running() {
            return Err(Box::new(Refusal::whole(id, OpError::Quitting)));
        }
        if let Some(id) = id {
            let begun = self.inner.borrow_mut().batches.begin(id);
            begun.map_err(|error| Box::new(Refusal::whole(Some(id), error)))?;
        }
        // Composites build views: the core is current while they do.
        let _current_core = CurrentCoreGuard::enter(&self.inner);
        match id {
            Some(id) => {
                let refusals = hold_selections(&self.inner, || self.apply_named(id, ops));
                refusals.tell(&self.inner, id);
            }
            None => hold_selections(&self.inner, || self.apply_batch(ops))?,
        }
        // A close may be the answer to a pending quit.
        self.inner.borrow_mut().settle_client_quit(false);
        Ok(())
    }

    /// Apply `ops` in order, up to the first that is refused.
    fn apply_batch(&self, ops: &[Op]) -> Result<(), Box<Refusal>> {
        let mut selections = Selections::of(ops);
        for (at, op) in ops.iter().enumerate() {
            selections.before(&self.inner, op);
            if selections.waits(&self.inner, at, op) {
                continue;
            }
            let applied = self.apply_one(op);
            match applied {
                Ok(()) => selections.after(&self.inner, at),
                Err(error) => {
                    selections.end(&self.inner);
                    return Err(Box::new(Refusal::of(op, at, error)));
                }
            }
        }
        Ok(())
    }

    /// Apply the ops of the batch `id` in order, all but those that are
    /// refused.
    fn apply_named(&self, id: BatchId, ops: &[Op]) -> Refusals {
        let old = id.generation < self.inner.borrow().shared.generation();
        let mut selections = Selections::of(ops);
        let mut refusals = Refusals::default();
        for (at, op) in ops.iter().enumerate().skip(1) {
            selections.before(&self.inner, op);
            if selections.waits(&self.inner, at, op) {
                continue;
            }
            let barred = refusals.bars(op);
            let applied = match barred {
                Some(error) => Err(error),
                None if old => {
                    let left = outdated(&self.inner.borrow(), op);
                    left.map_or(Ok(()), |op| self.apply_one(&op))
                }
                None => self.apply_one(op),
            };
            match applied {
                Ok(()) => refusals.done(&self.inner, op),
                Err(error) => refusals.refuse(&self.inner, ops, at, error),
            }
            selections.after(&self.inner, at);
        }
        refusals
    }

    fn apply_one(&self, op: &Op) -> Result<(), OpError> {
        if let Op::Batch { .. } = op {
            return Err(OpError::BadBatch("it is not the first op".into()));
        }
        // A status item's popover closing is not the app's last
        // window closing.
        let closes = match &op {
            Op::CloseWindow { window } => !self
                .inner
                .borrow()
                .tree
                .windows
                .iter()
                .any(|w| w.id == *window && w.transient),
            _ => false,
        };
        if super::downloads::op(&self.inner, op)
            || super::tree::composite::record::passes_over(&self.inner, op)
        {
            return Ok(());
        }
        let barred = super::tree::composite::record::bars(&self.inner.borrow(), op);
        barred.map_or(Ok(()), Err)?;
        super::tree::composite::host::apply_op(&self.inner, op.clone())?;
        super::tree::composite::record::settle(&self.inner);
        if let Op::Listen { id, events } = op {
            if !events.contains(super::tree::EventMask::DOWNLOADS) {
                super::downloads::unlisten(&self.inner, *id);
            }
        }
        // Each close that leaves no window open ends the app (under the
        // policy), wherever it falls in the batch.
        let mut inner = self.inner.borrow_mut();
        if closes && inner.tree.no_lasting_windows() && inner.quit_on_last_window_closed {
            inner.request_quit();
        }
        Ok(())
    }

    /// Send each finished batch's [`AppEvent`]s to `sink`, on the UI
    /// thread, after the batch's mutations are computed. The sink must not
    /// call into the core; it may post to a [`UiHandle`].
    pub fn set_app_event_sink(&self, sink: impl FnMut(Vec<AppEvent>) + 'static) {
        self.inner.borrow_mut().app_event_sink = Some(Rc::new(RefCell::new(sink)));
    }

    /// The app events of finished batches, when no sink is installed.
    pub fn take_app_events(&self) -> Vec<AppEvent> {
        let mut inner = self.inner.borrow_mut();
        super::shell_ops::take_outgoing(&mut inner);
        std::mem::take(&mut inner.app_events)
    }

    /// Hand held app events to the sink, if there is one.
    pub(super) fn deliver_app_events(&self) {
        let (sink, events) = {
            let mut inner = self.inner.borrow_mut();
            let Some(sink) = inner.app_event_sink.clone() else {
                return;
            };
            // What the shell ops owe the client (W6-A2), in order.
            super::shell_ops::take_outgoing(&mut inner);
            if inner.app_events.is_empty() {
                return;
            }
            (sink, std::mem::take(&mut inner.app_events))
        };
        (sink.borrow_mut())(events);
    }

    /// Run queued work, in order, until the queue is empty or this turn's
    /// budget ([`DRAIN_BUDGET`] messages) is spent. Work queued meanwhile (a
    /// closure posting ops, a task waking itself) runs in the same drain if
    /// the budget allows; otherwise the waker asks the backend for another
    /// turn, so a self-waking task cannot keep the event loop from running.
    ///
    /// Runs after every event as well as on a wake, but only at the
    /// outermost entry point: a handler that calls back into the core
    /// (a nested `handle_event` or `flush`) must not see posted work run
    /// while it is still running, holding borrows of the signals that work
    /// may write. The outermost call drains once, with one budget, and is
    /// the one whose batch carries the result (or `[Quit]` if posted work
    /// panics). Posted work belongs to no window, so none is current while
    /// it runs. Returns whether any message ran.
    pub(super) fn drain_queue(&self) -> bool {
        if !self.inner.borrow().presentation.is_outermost_dispatch() {
            return false;
        }
        let ran = self.drain_messages();
        // The client answered a quit's close requests from its sink, which
        // posts: once those posts have run, a window still open refused.
        let mut inner = self.inner.borrow_mut();
        if inner.running() && !inner.shared.has_pending() {
            inner.settle_client_quit(true);
        }
        ran
    }

    fn drain_messages(&self) -> bool {
        let _current_core = CurrentCoreGuard::enter(&self.inner);
        let _no_window = CurrentWindowGuard::enter(None);
        let mut ran = false;
        for _ in 0..DRAIN_BUDGET {
            if !self.inner.borrow().running() {
                return ran;
            }
            let Some(message) = self.inner.borrow().shared.pop() else {
                return ran;
            };
            ran = true;
            match message {
                Message::Ops(ops) => {
                    if let Err(refusal) = self.apply_or_refuse(&ops) {
                        self.tell_refusal(*refusal);
                    }
                }
                Message::Run(f) => batch(f),
                Message::Poll(id) => self.poll_task(id),
            }
        }
        let shared = self.inner.borrow().shared.clone();
        if shared.has_pending() {
            shared.rewake();
        }
        ran
    }

    fn poll_task(&self, id: u64) {
        // Out of the map while it runs: the task may spawn others.
        let Some(mut task) = self.inner.borrow_mut().tasks.remove(&id) else {
            return;
        };
        if !batch(|| task.poll()) {
            self.inner.borrow_mut().tasks.insert(id, task);
        }
    }

    /// Whether `event` belongs to the ops client: it targets a client
    /// node's widget, a window the client opened, or a client timer.
    pub(super) fn is_client_event(&self, event: &Event) -> bool {
        let inner = self.inner.borrow();
        let tree = &inner.tree;
        let client_widget = |id| tree.node_of(id).is_some_and(|n| n.0 < NodeId::RESERVED);
        let client_window = |w| tree.window(w).is_some_and(|w| w.client);
        match event {
            Event::Clicked { id }
            | Event::HoverChanged { id, .. }
            | Event::TextChanged { id, .. }
            | Event::Submitted { id }
            | Event::Toggled { id, .. }
            | Event::ValueChanged { id, .. }
            | Event::SelectionChanged { id, .. }
            | Event::TextEdited(TextEdit { id, .. })
            | Event::FocusChanged { id, .. }
            | Event::KeyDown { id, .. }
            | Event::AccessibilityAdjusted { id, .. }
            | Event::Pointer(PointerEvent { id, .. }) => client_widget(*id),
            Event::WindowAppearanceChanged { window, .. }
            | Event::WindowResized { window, .. }
            | Event::WindowScaleChanged { window, .. }
            | Event::WindowCloseRequested { window } => client_window(*window),
            Event::Tick { id } => tree.client_timers.contains_key(id),
            // Menus, alerts, dialogs and environment belong to the builder
            // layer (WS-1 Phase C).
            Event::AppearanceChanged(_)
            | Event::FileDialogCompleted { .. }
            | Event::FileDialogFinished(_)
            | Event::MenuAction { .. }
            | Event::ContextMenuRequested { .. }
            | Event::ContextMenuClosed { .. }
            | Event::AlertCompleted { .. }
            | Event::EnvironmentChanged(_)
            | Event::Wake => false,
            // Window chrome, split views, web views, status items and app
            // lifecycle belong to the builder layer (WS-1 Phase D); the
            // ops vocabulary gains them with WS-3 Phase B.
            Event::WindowInsetsChanged { .. }
            | Event::ToolbarAction { .. }
            | Event::ToolbarOverflowShown { .. }
            | Event::ToolbarSearchChanged { .. }
            | Event::SplitChanged(_)
            | Event::WebDownloadChanged(_)
            | Event::WebDownloadRequested(_)
            | Event::WebDownloadsMissed { .. }
            | Event::NavigationRequested(_)
            | Event::WebViewNavigated { .. }
            | Event::WebViewTitleChanged { .. }
            | Event::WebViewMessage { .. }
            | Event::WebViewLoadFailed(_)
            | Event::StatusItemClicked { .. }
            | Event::StatusMenuShown { .. }
            | Event::MenuBarShown { .. }
            | Event::Reopen { .. }
            | Event::QuitRequested => false,
            // A composed list's row: the list handles it.
            Event::AccessibilityAction { .. } | Event::RowPressed { .. } => false,
            // Wave 6's widget events (protocol version 16) are routed by
            // W6-A2; the ops vocabulary carries them as node events.
            Event::RowsVisible { .. }
            | Event::RowWanted { .. }
            | Event::RowSelectionChanged { .. }
            | Event::RowSelectIntent { .. }
            | Event::RowsActivated { .. }
            | Event::LocateRow { .. }
            | Event::RowMenuRequested { .. }
            | Event::RowHeld { .. }
            | Event::TableTypeSelect { .. }
            | Event::ColumnResized { .. }
            | Event::ColumnMoved { .. }
            | Event::SortRequested { .. }
            | Event::DateChanged { .. }
            | Event::ColorChanged { .. }
            | Event::CellText { .. }
            | Event::CellComposition { .. }
            | Event::CellPaste { .. }
            | Event::CellScrolled { .. }
            | Event::CellSnapshotRequested { .. }
            | Event::CellSelectRequested { .. } => false,
        }
    }

    /// Let the tree handle an event for the ops client.
    pub(super) fn client_event(&self, event: Event) {
        super::tree::composite::host::window_event(&self.inner, &event);
        let mut inner = self.inner.borrow_mut();
        let inner = &mut *inner;
        super::tree::composite::record::user_changes(inner, &event);
        let before = inner.app_events.len();
        inner.tree.client_event(event, &mut inner.app_events);
        // The tree keeps up with a widget nobody listens to for now.
        for event in inner.app_events.split_off(before) {
            super::tree::composite::record::hear(inner, event);
        }
    }
}

/// Register a local task with the current core and queue its first poll.
/// Refused (the future is dropped, by the caller) once the core is no
/// longer running.
pub(super) fn spawn_task(
    core: &Rc<RefCell<super::CoreInner>>,
    future: super::handle::LocalTask,
) -> Result<(), super::handle::LocalTask> {
    let Ok(mut inner) = core.try_borrow_mut() else {
        return Err(future);
    };
    if !inner.running() {
        return Err(future);
    }
    let id = inner.next_task;
    inner.next_task += 1;
    let slot = TaskSlot::new(id, future, &inner.shared);
    let first_poll = slot.waker();
    inner.tasks.insert(id, slot);
    drop(inner);
    // Outside the borrow: this calls the backend's waker.
    first_poll.wake();
    Ok(())
}
