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
//! 3. [`UiCore::finish`] relays out and drains the batch, unless the handler
//!    returned [`Flow::Skip`] (the event changed nothing).

use super::context::{CurrentCoreGuard, CurrentWindowGuard};
use super::UiCore;
use crate::protocol::{
    Appearance, Event, Key, Modifiers, Mutation, Size, TextEdit, WidgetId, WindowId,
};
use crate::reactive::batch;
use crate::view::Handlers;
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
    /// Process one backend event and return the resulting mutation batch.
    ///
    /// Under [`PanicPolicy::Quit`](super::PanicPolicy::Quit), a panic while
    /// handling the event is caught and the batch is `[Quit]`; see
    /// [`UiCore::set_panic_policy`].
    pub fn handle_event(&self, event: Event) -> Vec<Mutation> {
        self.contain(|| self.dispatch(event))
    }

    fn dispatch(&self, event: Event) -> Vec<Mutation> {
        if self.inner.borrow().quitting {
            return self.quit_batch();
        }
        // The legacy text event is a committed edit.
        let event = match event {
            Event::TextChanged { id, text } => Event::TextEdited(TextEdit::new(id, text)),
            other => other,
        };
        // Events of an ops client's nodes, windows and timers go to it, as
        // app events; a global appearance change reaches both kinds of
        // window.
        if self.is_client_event(&event) {
            self.client_event(event);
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
        match self.route(event) {
            Flow::Finish => self.finish(),
            Flow::Skip => Vec::new(),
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
            | Event::KeyDown { id, .. } => self.window_of_widget(*id),
            Event::WindowAppearanceChanged { window, .. }
            | Event::WindowResized { window, .. }
            | Event::WindowScaleChanged { window, .. }
            | Event::WindowCloseRequested { window } => Some(*window),
            Event::FileDialogCompleted { id, .. } => self
                .inner
                .borrow()
                .file_dialogs
                .get(id)
                .map(|dialog| dialog.window),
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
            Event::ValueChanged { id, value } => self.call_bound(
                id,
                |h| (h.change_writeback.clone(), h.on_change.clone()),
                value,
            ),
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
            Event::FileDialogCompleted { id, path } => self.file_dialog_completed(id, path),
        }
    }

    /// The window that owns a live widget.
    fn window_of_widget(&self, id: WidgetId) -> Option<WindowId> {
        let inner = self.inner.borrow();
        let node = inner.tree.node_of(id)?;
        inner.tree.window_of(node)
    }

    /// Call one of a widget's handlers, picked by `pick`, inside a batch.
    fn call<H: ?Sized>(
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
        self.call(id, |h| h.on_key_down.clone(), |f| f(key, modifiers))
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
        let Some(held_by_core) = self.inner.borrow_mut().tree.text_edited(&edit) else {
            return Flow::Finish;
        };
        let TextEdit {
            id,
            text,
            composing,
            discarded_text,
            cancelled,
            ..
        } = edit;
        let held = held_by_core || discarded_text;
        // A cancel over a held write is not a user edit: the restored text
        // must not reach bindings (it would overwrite the app's write); the
        // input gets the write instead.
        if !composing && cancelled && held {
            self.inner.borrow_mut().tree.resend_wanted_text(id);
            return Flow::Finish;
        }
        let _ = self.call_bound(
            id,
            |h| (h.input_writeback.clone(), h.on_input.clone()),
            text,
        );
        if !composing && held {
            self.inner.borrow_mut().tree.resend_wanted_text(id);
        }
        Flow::Finish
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
        self.request_close(window);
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

    fn file_dialog_completed(&self, id: u64, path: Option<PathBuf>) -> Flow {
        let callback = self
            .inner
            .borrow_mut()
            .file_dialogs
            .remove(&id)
            .map(|dialog| dialog.callback);
        if let Some(callback) = callback {
            batch(|| callback(path));
        }
        Flow::Finish
    }
}
