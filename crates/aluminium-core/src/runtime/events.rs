//! Event dispatch: [`UiCore::handle_event`].
//!
//! Dispatch has three steps, each its own function so new events slot in
//! with one arm apiece:
//!
//! 1. [`UiCore::event_window`] names the window an event belongs to, which
//!    becomes the current window while it is handled (window-scoped APIs
//!    such as `set_window_appearance` and file dialogs need it).
//! 2. [`UiCore::route`] matches the event to a handler method. Each arm is a
//!    single call returning a [`Flow`].
//! 3. Work posted through [`UiHandle`](super::UiHandle)s runs (every event
//!    drains the queue, not only `Wake`), then [`UiCore::finish`] relays
//!    out and drains the batch, unless the handler returned [`Flow::Skip`]
//!    and nothing was posted (the event changed nothing).

use super::assist::Asked;
use super::context::{CurrentCoreGuard, CurrentWindowGuard};
use super::tree::{NodeId, TextOutcome};
use super::{CoreInner, UiCore};
use crate::protocol::{
    Appearance, Environment, Event, FileDialogResult, Key, Modifiers, Mutation, NativeParent,
    NavigationRequest, PointerEvent, Size, SplitChange, TextEdit, WebViewFailure, WidgetId,
    WindowId, WindowInsets,
};
use crate::reactive::batch;
use crate::view::{chrome, presentation};
use crate::view::{Assistive, Handlers, PickerChanged};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

/// What [`UiCore::handle_event`] does after an event's handler returns.
#[must_use]
pub(super) enum Flow {
    /// Relayout and return the pending mutations.
    Finish,
    /// Return an empty batch: the event was ignored and changed nothing.
    Skip,
}

impl UiCore {
    /// Run the row step's dispatcher, at the backend's point for it
    /// (`rows/step.rs`): after layout and before the first paint. A call
    /// while it runs is recorded and returns `false` without running again.
    pub fn run_row_step(&self) -> bool {
        self.row_step.run()
    }

    /// The row step's dispatcher, to read how it ran.
    pub fn row_step(&self) -> &crate::rows::RowStep {
        &self.row_step
    }
}

impl UiCore {
    /// Process one backend event and return the resulting mutation batch.
    ///
    /// Under [`PanicPolicy::Quit`](super::PanicPolicy::Quit), a panic while
    /// handling the event is caught and the batch is `[Quit]`; see
    /// [`UiCore::set_panic_policy`].
    pub fn handle_event(&self, event: Event) -> Vec<Mutation> {
        self.contain(|| self.dispatch(event))
    }

    /// The menus of the menu bar have closed, and what the user chose, if
    /// anything, was reported (`Event::MenuAction`): nothing can be chosen
    /// any more from a bar replaced while it was open. The core drops that
    /// bar, and an ops client's callbacks only it still held are retired in
    /// this batch.
    ///
    /// A backend calls this once per `Event::MenuBarShown`, at its real
    /// close signal: AppKit once the loop that tracked the menu has
    /// returned, GTK once the popover closed and its action ran, Win32
    /// behind the `WM_COMMAND` that follows `WM_EXITMENULOOP`. It is no
    /// event of the protocol: nothing about it leaves the process.
    pub fn menu_bar_closed(&self) -> Vec<Mutation> {
        self.contain(|| {
            if !self.inner.borrow().running() {
                return self.quit_batch();
            }
            let prune = self.inner.borrow_mut().presentation.menu_bar_closed();
            let Some(prune) = prune else {
                return Vec::new();
            };
            let _dispatch = self.inner.borrow_mut().presentation.enter_dispatch();
            {
                let _current_core = CurrentCoreGuard::enter(&self.inner);
                prune();
            }
            self.drain_queue();
            self.finish()
        })
    }

    fn dispatch(&self, event: Event) -> Vec<Mutation> {
        // Every key starts unconsumed: only a handler that claims it (below)
        // consumes it, so a stale claim never outlives its key.
        if matches!(event, Event::KeyDown { .. }) {
            self.inner.borrow_mut().key_consumed = false;
        }
        if !self.inner.borrow().running() {
            return self.quit_batch();
        }
        let _dispatch = self.inner.borrow_mut().presentation.enter_dispatch();
        self.run_abandoned_effects();
        if let Event::Pointer(event) = &event {
            self.note_held(event);
        }
        // What a press waits for (`assist.rs`), for when it was handled.
        let turn = match event {
            Event::FocusChanged { .. } | Event::Tick { .. } => Some(event.clone()),
            _ => None,
        };
        // The legacy text event is a committed edit.
        // The legacy file-dialog event is a result with at most one path.
        let event = match event {
            Event::TextChanged { id, text } => Event::TextEdited(TextEdit::new(id, text)),
            Event::FileDialogCompleted { id, path } => {
                Event::FileDialogFinished(FileDialogResult::new(id, path.into_iter().collect()))
            }
            // Any assistive client may ask for any value.
            Event::AccessibilityAdjusted { id, value } => {
                let value = self.inner.borrow().tree.adjusted(id, value);
                let Some(value) = value else {
                    return Vec::new();
                };
                Event::AccessibilityAdjusted { id, value }
            }
            other => other,
        };
        // Events of an ops client's nodes, windows and timers go to it, as
        // app events; a global appearance change reaches both kinds of
        // window.
        // The component that owns the widget, if one does ([`WidgetOwner`]).
        let owned = target_widget(&event).filter(|id| self.has_widget_owner(*id));
        // A widget a table cell hosts, the app's or the client's: the
        // table's rows core hears its focus, marked text and pointer too,
        // to keep its row built (W6-C).
        let hosted = match &event {
            Event::FocusChanged { id, .. }
            | Event::TextEdited(TextEdit { id, .. })
            | Event::Pointer(PointerEvent { id, .. }) => self
                .inner
                .borrow()
                .tree
                .cells_of_widget(*id)
                .into_iter()
                .map(|cell| (cell.table, event.clone()))
                .collect(),
            _ => Vec::new(),
        };
        if self.is_client_event(&event) {
            let window = self.event_window(&event);
            let for_owner = owned.map(|id| (id, event.clone()));
            self.client_event(event);
            for (id, event) in hosted.into_iter().chain(for_owner) {
                let _current_core = CurrentCoreGuard::enter(&self.inner);
                let _current_window = CurrentWindowGuard::enter(window);
                let _ = self.route_to_owner(id, event);
            }
            if let Some(event) = turn {
                let _current_core = CurrentCoreGuard::enter(&self.inner);
                self.press_goes_on(&event);
            }
            self.drain_queue();
            return self.finish();
        }
        if let Event::AppearanceChanged(_) = event {
            self.client_event(event.clone());
        }
        // The control now shows the user's value: a handler that writes the
        // old one back must be heard (and an echo of the user's own value is
        // not sent).
        self.inner.borrow_mut().tree.record_user_value(&event);
        let _current_core = CurrentCoreGuard::enter(&self.inner);
        let _current_window = CurrentWindowGuard::enter(self.event_window(&event));
        for (table, event) in hosted {
            let _ = self.route_to_owner(table, event);
        }
        let flow = match owned {
            // A widget its owner created outside the tree has no handlers
            // and no bookkeeping there: its owner hears everything.
            Some(id) if self.owned_outside_tree(id) => {
                if let Event::FocusChanged { focused, .. } = event {
                    self.inner.borrow_mut().tree.record_focus(id, focused);
                }
                self.route_to_owner(id, event)
            }
            // A widget in the tree: the tree's own bookkeeping and the
            // app's handlers first, as for any other, then the owner,
            // unless a handler consumed the key or destroyed the widget.
            Some(id) if owner_event(&event).is_none() => {
                let key = matches!(event, Event::KeyDown { .. });
                let flow = self.route(event.clone());
                let gone = self.inner.borrow().tree.node_of(id).is_none();
                if (key && self.key_consumed()) || gone {
                    flow
                } else {
                    self.route_to_owner(id, event)
                }
            }
            _ => self.route(event),
        };
        if let Some(event) = turn {
            self.press_goes_on(&event);
        }
        // Work posted through `UiHandle`s runs after every event, not only
        // after `Wake`: a backend whose waker fires late (or not at all)
        // must not strand posts while timers and input keep it busy. Same
        // budget as a wake; the rest gets a rewake. Only at the outermost
        // dispatch, with no current window (see `drain_queue`).
        let drained = self.drain_queue();
        match flow {
            Flow::Skip if !drained => Vec::new(),
            Flow::Finish | Flow::Skip => self.finish(),
        }
    }

    /// The window an event belongs to, if any.
    fn event_window(&self, event: &Event) -> Option<WindowId> {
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
            | Event::ContextMenuRequested { id, .. }
            | Event::ContextMenuClosed { id, .. }
            | Event::Pointer(PointerEvent { id, .. }) => self.window_of_widget(*id),
            Event::WebDownloadRequested(request) => self.window_of_widget(request.id),
            Event::SplitChanged(SplitChange { id, .. })
            | Event::WebDownloadChanged(crate::protocol::WebDownloadChange { id, .. })
            | Event::WebDownloadsMissed { id, .. }
            | Event::NavigationRequested(NavigationRequest { id, .. })
            | Event::WebViewNavigated { id, .. }
            | Event::WebViewTitleChanged { id, .. }
            | Event::WebViewMessage { id, .. }
            | Event::WebViewLoadFailed(WebViewFailure { id, .. })
            // Wave 6's widget events (protocol version 16).
            | Event::RowsVisible { id, .. }
            | Event::RowWanted { id, .. }
            | Event::RowSelectionChanged { id, .. }
            | Event::RowSelectIntent { id, .. }
            | Event::RowsActivated { id, .. }
            | Event::LocateRow { id, .. }
            | Event::RowMenuRequested { id, .. }
            | Event::RowHeld { id, .. }
            | Event::TableTypeSelect { id, .. }
            | Event::ColumnResized { id, .. }
            | Event::ColumnMoved { id, .. }
            | Event::SortRequested { id, .. }
            | Event::DateChanged { id, .. }
            | Event::ColorChanged { id, .. }
            | Event::AccessibilityAdjusted { id, .. }
            | Event::AccessibilityAction { id, .. }
            | Event::RowPressed { id, .. }
            | Event::CellText { id, .. }
            | Event::CellComposition { id, .. }
            | Event::CellPaste { id, .. }
            | Event::CellScrolled { id, .. }
            | Event::CellSnapshotRequested { id, .. }
            | Event::CellSelectRequested { id, .. } => self.window_of_widget(*id),
            Event::WindowInsetsChanged { window, .. }
            | Event::ToolbarAction { window, .. }
            | Event::ToolbarOverflowShown { window, .. }
            | Event::ToolbarSearchChanged { window, .. }
            | Event::WindowAppearanceChanged { window, .. }
            | Event::WindowResized { window, .. }
            | Event::WindowScaleChanged { window, .. }
            | Event::WindowCloseRequested { window } => Some(*window),
            Event::FileDialogCompleted { id, .. }
            | Event::FileDialogFinished(FileDialogResult { id, .. }) => self
                .inner
                .borrow()
                .file_dialogs
                .get(id)
                .map(|dialog| dialog.window),
            Event::MenuAction { item, window } => {
                presentation::menu_action_window(&mut *self.inner.borrow_mut(), *item, *window)
            }
            Event::AlertCompleted { id, .. } => {
                presentation::alert_window(&mut *self.inner.borrow_mut(), *id)
            }
            Event::EnvironmentChanged(_)
            | Event::Wake
            | Event::StatusItemClicked { .. }
            | Event::StatusMenuShown { .. }
            | Event::MenuBarShown { .. }
            | Event::Reopen { .. }
            | Event::QuitRequested => None,
            // A timer ticks in the window that was current when it was
            // registered (M8).
            Event::Tick { id } => self.inner.borrow().timers.get(id).and_then(|t| t.window),
            Event::AppearanceChanged(_) => None,
        }
    }

    /// Match an event to its handler.
    fn route(&self, event: Event) -> Flow {
        match event {
            Event::Clicked { id } => self.call(id, |h| h.on_click.clone(), |f| f()),
            Event::HoverChanged { id, hovered } => {
                self.call(id, |h| h.on_hover.clone(), |f| f(hovered))
            }
            Event::Submitted { id } => self.call(id, |h| h.on_submit.clone(), |f| f()),
            Event::Toggled { id, value } => self.call_bound(
                id,
                |h| (h.toggle_writeback.clone(), h.on_toggle.clone()),
                value,
            ),
            Event::ValueChanged { id, value } => {
                let value = self.inner.borrow_mut().tree.stepped(id, value);
                self.call_bound(
                    id,
                    |h| (h.change_writeback.clone(), h.on_change.clone()),
                    value,
                )
            }
            Event::SelectionChanged { id, index } => self.call_bound(
                id,
                |h| (h.select_writeback.clone(), h.on_select.clone()),
                index,
            ),
            Event::KeyDown { id, key, modifiers } => self.key_down(id, key, modifiers),
            Event::FocusChanged { id, focused } => self.focus_changed(id, focused),
            Event::TextEdited(edit) => self.text_edited(edit),
            // Normalized to `TextEdited` in `dispatch`.
            Event::TextChanged { .. } => Flow::Finish,
            Event::AppearanceChanged(value) => self.appearance_changed(value),
            Event::WindowAppearanceChanged { window, appearance } => {
                self.window_appearance_changed(window, appearance)
            }
            Event::WindowResized {
                window,
                width,
                height,
            } => self.window_resized(window, width, height),
            Event::WindowScaleChanged { window, scale } => self.window_scale_changed(window, scale),
            Event::WindowCloseRequested { window } => self.window_close_requested(window),
            Event::Tick { id } => self.tick(id),
            // Normalized to `FileDialogFinished` in `dispatch`.
            Event::FileDialogCompleted { .. } => Flow::Finish,
            Event::FileDialogFinished(FileDialogResult { id, paths, .. }) => {
                self.file_dialog_finished(id, paths)
            }
            // Menus, alerts, pointer and environment (WS-1 Phase C): the
            // logic is in `view::presentation`.
            Event::MenuAction { item, .. } => self.menu_action(item),
            Event::ContextMenuRequested { id, x, y } => self.context_menu_requested(id, x, y),
            Event::ContextMenuClosed { id, opening } => self.context_menu_closed(id, opening),
            Event::AlertCompleted {
                id,
                button,
                suppressed,
            } => self.alert_completed(id, button, suppressed),
            Event::Pointer(pointer) => self.pointer(pointer),
            Event::EnvironmentChanged(environment) => self.environment_changed(environment),
            // The same as `UiCore::wake`: `dispatch` drains the queue after
            // every event.
            Event::Wake => Flow::Finish,
            // Chrome, split views, web views, status items and quitting
            // (WS-1 Phase D): the logic is in `view::chrome`.
            Event::WindowInsetsChanged { window, insets } => {
                self.window_insets_changed(window, insets)
            }
            Event::ToolbarAction { item, .. } => {
                chrome::toolbar_action(&super::context::host_handle(&self.inner), item);
                Flow::Finish
            }
            Event::ToolbarOverflowShown { window, open } => {
                chrome::toolbar_overflow_shown(
                    &super::context::host_handle(&self.inner),
                    window,
                    open,
                );
                Flow::Finish
            }
            // A drawn control's surface takes its own; any other is its
            // owner's, as below.
            Event::AccessibilityAdjusted { id, value } => {
                if self.handles(id, |h| h.on_assistive.is_some()) {
                    self.call(
                        id,
                        |h| h.on_assistive.clone(),
                        |f| f(Assistive::Adjust(value)),
                    )
                } else {
                    self.route_to_owner(id, event)
                }
            }
            Event::AccessibilityAction { id, action } => self.assistive(Asked::Of(id, action)),
            Event::RowPressed { id, revision, row } => {
                self.assistive(Asked::Row { id, revision, row })
            }
            // A picker the core built has a handler, as a drawn control has;
            // any other is its owner's.
            Event::DateChanged { id, value } if self.handles(id, |h| h.picker().is_some()) => {
                let date = |h: &Handlers| match &h.picker()?.changed {
                    PickerChanged::Date(f) => Some(f.clone()),
                    PickerChanged::Color(_) => None,
                };
                self.call(id, date, |f| f(value))
            }
            Event::ColorChanged {
                id,
                color,
                committed,
            } if self.handles(id, |h| h.picker().is_some()) => {
                let changed = |h: &Handlers| match &h.picker()?.changed {
                    PickerChanged::Color(f) => Some(f.clone()),
                    PickerChanged::Date(_) => None,
                };
                self.call(id, changed, |f| f(color, committed))
            }
            // Wave 6's widget events (protocol version 16) go to the
            // component that owns the widget ([`WidgetOwner`]); with none,
            // nothing handles them.
            Event::RowsVisible { id, .. }
            | Event::RowWanted { id, .. }
            | Event::RowSelectionChanged { id, .. }
            | Event::RowSelectIntent { id, .. }
            | Event::RowsActivated { id, .. }
            | Event::LocateRow { id, .. }
            | Event::RowHeld { id, .. }
            | Event::TableTypeSelect { id, .. }
            | Event::ColumnResized { id, .. }
            | Event::ColumnMoved { id, .. }
            | Event::SortRequested { id, .. }
            | Event::DateChanged { id, .. }
            | Event::ColorChanged { id, .. }
            | Event::CellText { id, .. }
            | Event::CellComposition { id, .. }
            | Event::CellPaste { id, .. }
            | Event::CellScrolled { id, .. }
            | Event::CellSnapshotRequested { id, .. }
            | Event::CellSelectRequested { id, .. } => self.route_to_owner(id, event),
            // W6-C: the rows core selects the row first, then the table's
            // context menu (if it has one) is shown for the selection.
            Event::RowMenuRequested { id, x, y, .. } => {
                let _ = self.route_to_owner(id, event);
                self.context_menu_requested(id, x, y)
            }
            Event::ToolbarSearchChanged { window, item, text } => {
                let handle = super::context::host_handle(&self.inner);
                chrome::toolbar_search(&handle, window, item, text);
                Flow::Finish
            }
            Event::SplitChanged(change) => self.call_bound(
                change.id,
                |h| (h.split_writeback.clone(), h.on_split.clone()),
                change,
            ),
            Event::WebDownloadRequested(req) => {
                super::downloads::request(&self.inner, *req);
                Flow::Finish
            }
            Event::WebDownloadChanged(change) => {
                super::downloads::change(&self.inner, change);
                Flow::Finish
            }
            Event::WebDownloadsMissed { id, missed } => {
                super::downloads::missed(&self.inner, id, *missed);
                Flow::Finish
            }
            Event::NavigationRequested(request) => self.navigation_requested(request),
            Event::WebViewNavigated { id, url } => {
                self.call(id, |h| h.on_navigated.clone(), |f| f(url))
            }
            Event::WebViewTitleChanged { id, title } => {
                self.call(id, |h| h.on_title_changed.clone(), |f| f(title))
            }
            Event::WebViewMessage { id, message } => {
                self.call(id, |h| h.on_message.clone(), |f| f(message))
            }
            Event::WebViewLoadFailed(failure) => {
                self.call(failure.id, |h| h.on_load_failed.clone(), |f| f(failure))
            }
            Event::StatusItemClicked { id, button } => {
                chrome::status_item_clicked(&super::context::host_handle(&self.inner), id, button);
                Flow::Finish
            }
            Event::StatusMenuShown { id, item } => {
                self.inner
                    .borrow_mut()
                    .presentation
                    .chrome
                    .status_menu_shown(id, item);
                Flow::Finish
            }
            Event::MenuBarShown { item } => {
                let prune = self.inner.borrow_mut().presentation.menu_bar_shown(item);
                if let Some(prune) = prune {
                    prune();
                }
                Flow::Finish
            }
            Event::Reopen {
                has_visible_windows,
            } => {
                chrome::reopen(
                    &super::context::host_handle(&self.inner),
                    has_visible_windows,
                );
                Flow::Finish
            }
            Event::QuitRequested => {
                self.quit_requested();
                Flow::Finish
            }
        }
    }

    /// The window that owns a live widget, of the tree or of a component.
    fn window_of_widget(&self, id: WidgetId) -> Option<WindowId> {
        self.inner.borrow().window_of_widget(id)
    }

    /// Whether widget `id` has handlers `has` holds for.
    fn handles(&self, id: WidgetId, has: impl FnOnce(&Handlers) -> bool) -> bool {
        self.inner.borrow().handlers.get(&id).is_some_and(has)
    }

    /// Call one of a widget's handlers, picked by `pick`, inside a batch.
    pub(super) fn call<H: ?Sized>(
        &self,
        id: WidgetId,
        pick: impl FnOnce(&Handlers) -> Option<Rc<H>>,
        invoke: impl FnOnce(&H),
    ) -> Flow {
        let handler = self.inner.borrow().handlers.get(&id).and_then(pick);
        if let Some(h) = handler {
            batch(|| invoke(&h));
        }
        Flow::Finish
    }

    /// Call a widget's two-way binding write-back, then its user handler,
    /// in one batch (see `Handlers`).
    #[allow(clippy::type_complexity)]
    fn call_bound<A: Clone>(
        &self,
        id: WidgetId,
        pick: impl FnOnce(&Handlers) -> (Option<Rc<dyn Fn(A)>>, Option<Rc<dyn Fn(A)>>),
        value: A,
    ) -> Flow {
        let (writeback, handler) = self
            .inner
            .borrow()
            .handlers
            .get(&id)
            .map(pick)
            .unwrap_or((None, None));
        batch(|| {
            if let Some(w) = writeback {
                w(value.clone());
            }
            if let Some(h) = handler {
                h(value);
            }
        });
        Flow::Finish
    }

    fn key_down(&self, id: WidgetId, key: Key, modifiers: Modifiers) -> Flow {
        let consumed = std::cell::Cell::new(false);
        let flow = self.call(
            id,
            |h| h.on_key_down.clone(),
            |f| consumed.set(f(key, modifiers)),
        );
        self.inner.borrow_mut().key_consumed = consumed.get();
        flow
    }

    fn focus_changed(&self, id: WidgetId, focused: bool) -> Flow {
        let handler = {
            let mut inner = self.inner.borrow_mut();
            if !inner.tree.focus_changed(id, focused) {
                return Flow::Finish;
            }
            inner.handlers.get(&id).and_then(|h| h.on_focus.clone())
        };
        if let Some(h) = handler {
            batch(|| h(focused));
        }
        Flow::Finish
    }

    // Composing or not, an edit updates the native text the core knows and
    // reaches the handlers: `on_input` and `bind` see provisional IME text
    // too. While composing, programmatic text for the input is held back
    // (`Tree::set_prop`), so a transforming handler cannot break the
    // composition. The edit that ends the composition is answered with the
    // text the app still wants when a write was held back on either side:
    // by the core, or by the backend (`discarded_text`) for a write the core
    // sent before it learnt the input was composing.
    fn text_edited(&self, edit: TextEdit) -> Flow {
        // Recorded only for live widgets — events for destroyed ids must
        // not grow the maps.
        let Some(outcome) = self.inner.borrow_mut().tree.text_edited(&edit) else {
            return Flow::Finish;
        };
        let id = edit.id;
        if outcome == TextOutcome::CancelledOverHeld {
            // Not a user edit: handlers hear nothing. A binding gets the
            // wanted text back (the composition's provisional edits wrote
            // into its model), and the input gets it too.
            let wanted = self.inner.borrow().tree.wanted_text.get(&id).cloned();
            if let Some(wanted) = wanted {
                let _ = self.call_bound(id, |h| (h.input_writeback.clone(), None), wanted);
            }
            self.inner.borrow_mut().tree.resend_wanted_text(id);
            return Flow::Finish;
        }
        self.call_bound(
            id,
            |h| (h.input_writeback.clone(), h.on_input.clone()),
            edit.text,
        )
    }

    fn appearance_changed(&self, value: Appearance) -> Flow {
        let signals: Vec<_> = self
            .inner
            .borrow()
            .windows
            .iter()
            // Closed windows' scopes (and signals) are disposed.
            .filter(|w| w.open)
            .map(|w| w.appearance_signal)
            .collect();
        batch(|| signals.into_iter().for_each(|signal| signal.set(value)));
        Flow::Finish
    }

    fn window_appearance_changed(&self, window: WindowId, appearance: Appearance) -> Flow {
        let signal = self
            .inner
            .borrow()
            .windows
            .iter()
            // A window's scope is disposed when it closes, so a report that
            // arrives afterwards (for example, after an `on_cleanup` reset
            // the override) must be ignored.
            .find(|w| w.id == window && w.open)
            .map(|w| w.appearance_signal);
        if let Some(signal) = signal {
            batch(|| signal.set(appearance));
        }
        Flow::Finish
    }

    fn window_resized(&self, window: WindowId, width: f32, height: f32) -> Flow {
        let signal = {
            let mut inner = self.inner.borrow_mut();
            // `open` filter: a resize for a closing window must not touch
            // its disposed size signal.
            let Some(signal) = inner
                .windows
                .iter()
                .find(|w| w.id == window && w.open)
                .map(|w| w.size_signal)
            else {
                return Flow::Skip;
            };
            if !inner.tree.resize_window(window, width, height) {
                return Flow::Skip;
            }
            signal
        };
        // Rebuilds of breakpoint-dependent views happen here.
        batch(|| signal.set(Size::new(width, height)));
        Flow::Finish
    }

    fn window_scale_changed(&self, window: WindowId, scale: f32) -> Flow {
        let mut inner = self.inner.borrow_mut();
        if !inner.windows.iter().any(|w| w.id == window && w.open) {
            return Flow::Skip;
        }
        if inner.tree.set_window_scale(window, scale) {
            Flow::Finish
        } else {
            Flow::Skip
        }
    }

    /// The batch is finished either way: a handler that vetoes the close
    /// may still have done something (opened a save dialog, say).
    fn window_close_requested(&self, window: WindowId) -> Flow {
        // The user may not close it, however the request came about: a
        // backend without `window_controls` still has its close button.
        // Quitting does not pass here (`quit_requested`).
        if self.inner.borrow().tree.user_may_close(window) {
            self.request_close(window);
        }
        Flow::Finish
    }

    fn tick(&self, id: u64) -> Flow {
        if self.inner.borrow().smoke_timer == Some(id) {
            self.smoke_close_all_windows(id);
            return Flow::Finish;
        }
        let cb = self
            .inner
            .borrow()
            .timers
            .get(&id)
            .map(|timer| timer.callback.clone());
        if let Some(cb) = cb {
            batch(|| (cb.borrow_mut())());
        }
        Flow::Finish
    }

    fn file_dialog_finished(&self, id: u64, paths: Vec<PathBuf>) -> Flow {
        let callback = self
            .inner
            .borrow_mut()
            .file_dialogs
            .remove(&id)
            .map(|dialog| dialog.callback);
        if let Some(callback) = callback {
            batch(|| callback(paths));
        }
        Flow::Finish
    }

    fn menu_action(&self, item: crate::protocol::MenuItemId) -> Flow {
        presentation::menu_action(&super::context::host_handle(&self.inner), item);
        Flow::Finish
    }

    fn context_menu_requested(&self, id: WidgetId, x: f32, y: f32) -> Flow {
        let kind = presentation::MenuKind::Context;
        let source = presentation::PresentationHost::menu_source(&*self.inner.borrow(), id, kind);
        let source = source
            // A node the ops client gave a menu (`Op::SetContextMenu`).
            .or_else(|| super::shell_ops::context_menu_source(&self.inner, id));
        if let Some(source) = source {
            let handle = super::context::host_handle(&self.inner);
            batch(|| presentation::context_menu_requested(&handle, id, kind, source, x, y));
        }
        Flow::Finish
    }

    fn context_menu_closed(&self, id: WidgetId, opening: u64) -> Flow {
        let handle = super::context::host_handle(&self.inner);
        presentation::context_menu_closed(&handle, id, opening);
        Flow::Finish
    }

    fn alert_completed(&self, id: u64, button: Option<usize>, suppressed: bool) -> Flow {
        let done = presentation::take_alert(&mut *self.inner.borrow_mut(), id, button, suppressed);
        super::context::release_parked(&self.inner);
        if let Some((callback, answer)) = done {
            batch(|| callback(answer));
        }
        Flow::Finish
    }

    fn window_insets_changed(&self, window: WindowId, insets: WindowInsets) -> Flow {
        // Without the capability the content starts below the title bar,
        // so the insets an app pads by stay zero.
        if !self.inner.borrow().capabilities.window_insets {
            return Flow::Skip;
        }
        if !insets.is_valid() {
            debug_assert!(false, "WindowInsetsChanged with invalid insets {insets:?}");
            return Flow::Skip;
        }
        let open = self
            .inner
            .borrow()
            .windows
            .iter()
            .any(|w| w.id == window && w.open);
        let signal = chrome::insets_signal(&mut *self.inner.borrow_mut());
        let (true, Some(signal)) = (open, signal) else {
            return Flow::Skip;
        };
        let unchanged = signal
            .with_untracked(|map| map.get(&window).copied().unwrap_or(WindowInsets::ZERO))
            == insets;
        if unchanged {
            return Flow::Skip;
        }
        batch(|| {
            signal.update(|map| {
                map.insert(window, insets);
            })
        });
        Flow::Finish
    }

    /// Answer a web view's navigation request in the same batch: the
    /// widget's policy decides, else navigation in place is allowed and a
    /// new window is denied. A request for a destroyed widget is dropped
    /// (the backend cancels navigation of a web view it destroys).
    fn navigation_requested(&self, request: NavigationRequest) -> Flow {
        if self.window_of_widget(request.id).is_none() {
            return Flow::Skip;
        }
        let policy = self
            .inner
            .borrow()
            .handlers
            .get(&request.id)
            .and_then(|h| h.web.as_ref()?.navigation.clone());
        let allow = match policy {
            Some(policy) => batch(|| policy(&request)),
            None => (!request.new_window).into(),
        };
        let download = allow == crate::NavigationAnswer::Download
            && crate::view::chrome::supports(
                |c| c.web_navigation_downloads,
                "web_navigation_downloads",
                "downloading a navigation",
            );
        let allow = allow == crate::NavigationAnswer::Allow;
        // The policy may have removed the web view; a destroyed widget gets
        // no answer (its backend dropped the navigation with it).
        if self.window_of_widget(request.id).is_none() {
            return Flow::Finish;
        }
        self.inner.borrow_mut().tree.mutations.push(if download {
            Mutation::DownloadNavigation {
                id: request.id,
                navigation: request.navigation,
            }
        } else {
            Mutation::DecideNavigation {
                id: request.id,
                navigation: request.navigation,
                allow,
            }
        });
        Flow::Finish
    }

    /// The platform asks the app to quit (the Dock's Quit, logout, the
    /// Quit menu role without a handler): every open window is asked to
    /// close, in id order, as for `WindowCloseRequested`. If none refuses,
    /// the batch ends with `Quit` whatever the last-window policy; a batch
    /// without `Quit` means the app refused.
    ///
    /// The builder layer's windows answer at once. Then each open window
    /// of the ops client gets `CloseRequested`, as for a user's close, and
    /// the quit waits for its answers: it happens in the batch where the
    /// last of them closes, and is refused if one is still open once the
    /// client's answers to those events have been applied (the next drain:
    /// a client answers from its sink, or before the next event).
    pub(super) fn quit_requested(&self) {
        if self.inner.borrow().client_quit.is_some() {
            return; // already asked; waiting for the client
        }
        let open: Vec<WindowId> = {
            let inner = self.inner.borrow();
            let mut open: Vec<WindowId> = inner
                .windows
                .iter()
                .filter(|w| w.open)
                .map(|w| w.id)
                .collect();
            open.sort();
            open
        };
        for window in open {
            let _current = CurrentWindowGuard::enter(Some(window));
            if !self.request_close(window) {
                return;
            }
        }
        let mut inner = self.inner.borrow_mut();
        let mut clients: Vec<WindowId> = inner
            .tree
            .windows
            .iter()
            .filter(|w| w.client)
            .map(|w| w.id)
            .collect();
        clients.sort();
        if clients.is_empty() {
            inner.request_quit();
            return;
        }
        for &window in &clients {
            inner.app_events.push(crate::tree::AppEvent::Window {
                window,
                kind: crate::tree::WindowEventKind::CloseRequested,
            });
        }
        inner.client_quit = Some(super::ClientQuit {
            waiting: clients,
            delivered: false,
        });
    }

    fn environment_changed(&self, environment: Environment) -> Flow {
        let signal = presentation::environment_signal(&mut *self.inner.borrow_mut());
        if let Some(signal) = signal {
            if signal.get_untracked() != environment {
                batch(|| signal.set(environment));
            }
        }
        // The same report tells of a new region or language.
        presentation::refresh_calendar_locale();
        Flow::Finish
    }
}

// ---------------------------------------------------------------------------
// Wave 6: the components that own native widgets (W6-A2)

/// The component that owns a native widget and hears its events: a list or
/// table's rows core (W6-C), a cell grid (W6-D), a picker (W6-K).
///
/// The core routes every wave 6 widget event (`RowsVisible`,
/// `RowSelectionChanged`, `CellScrolled`, `DateChanged`, ...) of widget
/// `id` to the owner registered for it with [`UiCore::set_widget_owner`].
/// The owner also hears every other event of the widget (keys, focus,
/// the pointer): alone, for a widget it created itself outside the tree;
/// after the app's own handlers, for a widget of the tree, and not a key
/// one of them consumed. The owner runs inside a batch with the core
/// current and nothing borrowed, so it may write signals and run the
/// app's callbacks. The mutations it returns join the batch the event
/// answers, after whatever its signal writes caused.
///
/// The owner's reply is the "reply" of the row step (`WAVE6.md` §2.1): it
/// may edit, put and release rows, and also destroy the table; the
/// backend's dispatcher looks the table up again after applying it.
pub trait WidgetOwner {
    /// Handle `event`, which names one of the owner's widgets.
    fn event(&self, event: Event) -> OwnerReply;

    /// A cell grid's published text ([`UiCore::cell_text`]); `None` for
    /// any other widget.
    fn cell_text(&self) -> Option<std::sync::Arc<crate::cells::CellText>> {
        None
    }

    /// A popover opened anchored on `widget`, which is hosted in one of the
    /// owner's widgets (a table's cell): keep the widget built while
    /// `open` says the popover is. Nothing by default.
    fn anchor_held(&self, widget: WidgetId, open: Rc<dyn Fn() -> bool>) {
        let _ = (widget, open);
    }

    /// The content of these cells of the owner's changed since it was last
    /// measured (a view that came later than its cell, a longer text, a
    /// child added deep inside, another text size): it may need another
    /// size. Called before the layout that shows it. Nothing by default.
    fn hosted_changed(&self, cells: &[crate::protocol::CellKey]) {
        let _ = cells;
    }
}

/// What a [`WidgetOwner`] answers an event with. A plain `Vec<Mutation>`
/// converts into one that consumed nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OwnerReply {
    /// Joins the batch the event answers.
    pub mutations: Vec<Mutation>,
    /// For `Event::KeyDown`: the owner took the key, so the backend does
    /// nothing more with it ([`UiCore::key_consumed`]). A cell grid says so
    /// of Return, Escape and Tab, which belong to its program. Ignored for
    /// other events.
    pub consumed: bool,
}

impl OwnerReply {
    /// A reply that consumed the key.
    pub fn consumed(mutations: Vec<Mutation>) -> Self {
        OwnerReply {
            mutations,
            consumed: true,
        }
    }
}

impl From<Vec<Mutation>> for OwnerReply {
    fn from(mutations: Vec<Mutation>) -> Self {
        OwnerReply {
            mutations,
            consumed: false,
        }
    }
}

/// Who owns which widget ([`WidgetOwner`]).
#[derive(Default)]
pub(crate) struct WidgetOwners {
    owners: HashMap<WidgetId, Rc<dyn WidgetOwner>>,
    /// Where each widget outside the tree goes, from
    /// [`UiCore::reserve_widget_id`] until its owner is removed.
    places: HashMap<WidgetId, NativeParent>,
}

impl WidgetOwners {
    /// The owner of widget `id`, if it has one.
    pub(crate) fn owner(&self, id: WidgetId) -> Option<Rc<dyn WidgetOwner>> {
        self.owners.get(&id).cloned()
    }

    /// Every widget that has one.
    #[cfg(test)]
    pub(crate) fn owned(&self) -> impl Iterator<Item = WidgetId> + '_ {
        self.owners.keys().copied()
    }

    /// Register (or, with `None`, remove) the owner of a widget of the
    /// tree, for a component that owns the widget it built (W6-C's rows
    /// core). Returns the owner replaced, to drop with the core released.
    pub(crate) fn own(
        &mut self,
        id: WidgetId,
        owner: Option<Rc<dyn WidgetOwner>>,
    ) -> Option<Rc<dyn WidgetOwner>> {
        match owner {
            Some(owner) => self.owners.insert(id, owner),
            None => self.owners.remove(&id),
        }
    }
}

/// What a widget is in, as far as the tree knows it.
enum Place {
    /// A widget of the tree: itself, or what holds it.
    Widget(WidgetId),
    /// A window, straight in its content area.
    Window(WindowId),
}

impl CoreInner {
    /// The window widget `id` is in: its node's, or, for a widget a
    /// component created outside the tree, that of the place its id was
    /// reserved for. Everything that asks which window a widget belongs to
    /// asks here. `None` once the widget, what it is in or the window is
    /// gone.
    pub(crate) fn window_of_widget(&self, id: WidgetId) -> Option<WindowId> {
        match self.place_in_tree(id)? {
            Place::Window(window) => self.tree.window(window).map(|w| w.id),
            Place::Widget(w) => self.tree.window_of(self.tree.node_of(w)?),
        }
    }

    /// Whether widget `id` is the content of node `ancestor`, directly or
    /// through widgets outside the tree (an editor in a cell of a table of
    /// a dialog, say).
    pub(crate) fn widget_within(&self, id: WidgetId, ancestor: NodeId) -> bool {
        match self.place_in_tree(id) {
            Some(Place::Widget(w)) => self.tree.widget_within(w, ancestor),
            _ => false,
        }
    }

    /// Whether what widget `id` is in is shown, also for one a component
    /// made outside the tree.
    pub(crate) fn shows_widget(&self, id: WidgetId) -> bool {
        match self.place_in_tree(id) {
            Some(Place::Widget(w)) => self.tree.shows(w),
            place => place.is_some(),
        }
    }

    /// The nearest place to widget `id` that the tree knows.
    fn place_in_tree(&self, mut id: WidgetId) -> Option<Place> {
        while self.tree.node_of(id).is_none() {
            match *self.owners.places.get(&id)? {
                NativeParent::Window(window) => return Some(Place::Window(window)),
                // A container's id is reserved before that of what goes in
                // it, so it is the smaller one: this ends.
                parent => id = parent.container().filter(|c| c.0 < id.0)?,
            }
        }
        Some(Place::Widget(id))
    }
}

impl UiCore {
    /// Make `owner` the receiver of widget `id`'s events (see
    /// [`WidgetOwner`]); `None` removes the owner. Registering replaces the
    /// owner before. Remove the owner of a widget outside the tree in the
    /// batch that destroys the widget: its id is done with then, and what
    /// the core knew of it (its window, whether it has the focus) goes.
    pub fn set_widget_owner(&self, id: WidgetId, owner: Option<Rc<dyn WidgetOwner>>) {
        let replaced = {
            let mut inner = self.inner.borrow_mut();
            match owner {
                Some(owner) => inner.owners.owners.insert(id, owner),
                None => {
                    if inner.owners.places.remove(&id).is_some() {
                        inner.tree.record_focus(id, false);
                        inner.tree.focus_left = false; // it is gone
                    }
                    inner.owners.owners.remove(&id)
                }
            }
        };
        // An owner's captures are dropped with the core released.
        drop(replaced);
    }

    /// Cell grid `id`'s text as assistive technology reads it: the latest
    /// snapshot the grid published (`WAVE6.md` §6.8). Never waits for a
    /// writer: it does not take the grid's screen lock. `None` if `id` is
    /// not a mounted cell grid.
    pub fn cell_text(&self, id: WidgetId) -> Option<std::sync::Arc<crate::cells::CellText>> {
        let owner = self.inner.borrow().owners.owners.get(&id).cloned()?;
        owner.cell_text()
    }

    /// Whether widget `id` has an owner.
    pub fn has_widget_owner(&self, id: WidgetId) -> bool {
        self.inner.borrow().owners.owners.contains_key(&id)
    }

    /// A widget id that no node of the tree will ever get, for a component
    /// that creates its own native widgets (and for tests that stand in
    /// for one). Ids are never reused.
    ///
    /// `parent` is where the widget goes, as its `Create` will say. It gives
    /// the widget its window: the owner's callbacks run with that window
    /// current, so [`WindowHandle::current`](super::WindowHandle::current),
    /// a file dialog or a timer started in one of them belongs to it, as in
    /// a handler of the app's.
    pub fn reserve_widget_id(&self, parent: NativeParent) -> WidgetId {
        let mut inner = self.inner.borrow_mut();
        let id = WidgetId(inner.tree.next_widget);
        inner.tree.next_widget += 1;
        inner.owners.places.insert(id, parent);
        id
    }

    /// Whether `id` is owned by a component and unknown to the tree.
    pub(crate) fn owned_outside_tree(&self, id: WidgetId) -> bool {
        let inner = self.inner.borrow();
        inner.owners.owners.contains_key(&id) && inner.tree.node_of(id).is_none()
    }

    /// Hand `event` to widget `id`'s owner, in a batch, and add its reply
    /// to the batch. With no owner the event changes nothing.
    pub(super) fn route_to_owner(&self, id: WidgetId, event: Event) -> Flow {
        let owner = self.inner.borrow().owners.owners.get(&id).cloned();
        let Some(owner) = owner else {
            return Flow::Skip;
        };
        let key = matches!(event, Event::KeyDown { .. });
        let reply = batch(|| owner.event(event));
        let mut inner = self.inner.borrow_mut();
        inner.key_consumed |= key && reply.consumed;
        inner.tree.mutations.extend(reply.mutations);
        Flow::Finish
    }
}

/// The widget an event targets, if it targets one.
fn target_widget(event: &Event) -> Option<WidgetId> {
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
        | Event::ContextMenuRequested { id, .. }
        | Event::ContextMenuClosed { id, .. }
        | Event::Pointer(PointerEvent { id, .. }) => Some(*id),
        event => owner_event(event),
    }
}

/// The widget of a wave 6 widget event, which only its owner handles.
fn owner_event(event: &Event) -> Option<WidgetId> {
    match event {
        Event::RowsVisible { id, .. }
        | Event::RowWanted { id, .. }
        | Event::RowSelectionChanged { id, .. }
        | Event::RowSelectIntent { id, .. }
        | Event::RowsActivated { id, .. }
        | Event::LocateRow { id, .. }
        | Event::RowMenuRequested { id, .. }
        | Event::RowHeld { id, .. }
        | Event::TableTypeSelect { id, .. }
        | Event::ColumnResized { id, .. }
        | Event::ColumnMoved { id, .. }
        | Event::SortRequested { id, .. }
        | Event::DateChanged { id, .. }
        | Event::ColorChanged { id, .. }
        | Event::AccessibilityAdjusted { id, .. }
        | Event::AccessibilityAction { id, .. }
        | Event::RowPressed { id, .. }
        | Event::CellText { id, .. }
        | Event::CellComposition { id, .. }
        | Event::CellPaste { id, .. }
        | Event::CellScrolled { id, .. }
        | Event::CellSnapshotRequested { id, .. }
        | Event::CellSelectRequested { id, .. } => Some(*id),
        _ => None,
    }
}
