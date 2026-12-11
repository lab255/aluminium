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
use super::layout_pass::invalidate_measurements;
use super::mount::unmount_children;
use super::UiCore;
use crate::protocol::{
    Appearance, Event, Key, Modifiers, Mutation, Prop, Size, TextEdit, WidgetId, WindowId,
};
use crate::reactive::{batch, dispose_scope};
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
            return Vec::new();
        }
        // The legacy text event is a committed edit.
        let event = match event {
            Event::TextChanged { id, text } => Event::TextEdited(TextEdit::new(id, text)),
            other => other,
        };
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
            Event::AppearanceChanged(_) | Event::Tick { .. } => None,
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
        inner
            .widget_lookup
            .get(&id)
            .map(|key| inner.nodes[*key].window)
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
            if !inner.widget_lookup.contains_key(&id) {
                return Flow::Finish;
            }
            if focused {
                inner.focused = Some(id);
            } else if inner.focused == Some(id) {
                inner.focused = None;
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
    // (props.rs), so a transforming handler cannot break the composition.
    // The edit that ends the composition is answered with the text the app
    // still wants when a write was held back on either side: by the core,
    // or by the backend (`discarded_text`) for a write the core sent before
    // it learnt the input was composing.
    fn text_edited(&self, edit: TextEdit) -> Flow {
        let TextEdit {
            id,
            text,
            composing,
            discarded_text,
            ..
        } = edit;
        let held_by_core = {
            // Record only for live widgets — events for destroyed ids must
            // not grow the map.
            let mut inner = self.inner.borrow_mut();
            if !inner.widget_lookup.contains_key(&id) {
                return Flow::Finish;
            }
            inner.native_text.insert(id, text.clone());
            if composing {
                inner.composition.entry(id).or_default();
                false
            } else {
                inner
                    .composition
                    .remove(&id)
                    .is_some_and(|composition| composition.held)
            }
        };
        let _ = self.call_bound(
            id,
            |h| (h.input_writeback.clone(), h.on_input.clone()),
            text,
        );
        if !composing && (held_by_core || discarded_text) {
            self.resend_wanted_text(id);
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
            // `open` filter: a resize for an already-closed window must not
            // touch its disposed size signal.
            let Some(w) = inner.windows.iter_mut().find(|w| w.id == window && w.open) else {
                return Flow::Skip;
            };
            if w.size == (width, height) {
                return Flow::Skip;
            }
            w.size = (width, height);
            let signal = w.size_signal;
            inner.layout_dirty = true;
            signal
        };
        // Rebuilds of breakpoint-dependent views happen here.
        batch(|| signal.set(Size::new(width, height)));
        Flow::Finish
    }

    fn window_scale_changed(&self, window: WindowId, scale: f32) -> Flow {
        if !(scale.is_finite() && scale > 0.0) {
            return Flow::Skip;
        }
        let mut inner = self.inner.borrow_mut();
        let Some(w) = inner.windows.iter_mut().find(|w| w.id == window && w.open) else {
            return Flow::Skip;
        };
        if w.scale == scale {
            return Flow::Skip;
        }
        w.scale = scale;
        // Text measures differently at another scale (hinting, a font
        // chosen for the new DPI), so the window's intrinsic sizes are
        // measured again even though its logical size has not changed.
        let root = w.root;
        invalidate_measurements(&mut inner, root);
        Flow::Finish
    }

    fn window_close_requested(&self, window: WindowId) -> Flow {
        if self.close_window(window) {
            Flow::Finish
        } else {
            Flow::Skip
        }
    }

    fn tick(&self, id: u64) -> Flow {
        if self.inner.borrow().smoke_timer == Some(id) {
            self.smoke_close_all_windows(id);
            return Flow::Finish;
        }
        let cb = self.inner.borrow().timers.get(&id).cloned();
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

impl UiCore {
    /// After a composition ends with a write held back (by the core or the
    /// backend): send the text the app wants the input to show, unless the
    /// input already shows it. A write made by the commit's own handlers
    /// has already updated both sides, so it is never repeated.
    fn resend_wanted_text(&self, id: WidgetId) {
        let mut inner = self.inner.borrow_mut();
        let Some(wanted) = inner.wanted_text.get(&id).cloned() else {
            return;
        };
        if inner.native_text.get(&id) == Some(&wanted) {
            return;
        }
        inner.native_text.insert(id, wanted.clone());
        inner.mutations.push(Mutation::SetProp {
            id,
            prop: Prop::Text(wanted),
        });
    }

    /// Close an open window: tear down its widgets and reactive state, emit
    /// `CloseWindow`, and start quitting when it was the last open window.
    /// Returns `false` (and does nothing) when the window is unknown or
    /// already closed.
    fn close_window(&self, window: WindowId) -> bool {
        let (scope, root) = {
            let mut inner = self.inner.borrow_mut();
            let Some(w) = inner.windows.iter_mut().find(|w| w.id == window && w.open) else {
                return false;
            };
            w.open = false;
            (w.scope, w.root)
        };
        // Tear down the window's reactive state and widgets.
        unmount_children(&self.inner, root);
        dispose_scope(scope);
        let mut inner = self.inner.borrow_mut();
        inner
            .file_dialogs
            .retain(|_, dialog| dialog.window != window);
        inner.mutations.push(Mutation::CloseWindow { window });
        if inner.windows.iter().all(|w| !w.open) {
            inner.quitting = true;
        }
        true
    }

    /// The `ALUMINIUM_SMOKE_MS` tick: stop the smoke timer and close every
    /// open window, exactly as if the user had closed each one, which ends
    /// in a clean `Quit`.
    fn smoke_close_all_windows(&self, timer: u64) {
        let open: Vec<WindowId> = {
            let mut inner = self.inner.borrow_mut();
            inner.smoke_timer = None;
            if let Some(armed) = inner.smoke_armed_at.take() {
                eprintln!("{}={}", super::SMOKE_ELAPSED, armed.elapsed().as_millis());
            }
            inner.mutations.push(Mutation::StopTimer { id: timer });
            inner
                .windows
                .iter()
                .filter(|w| w.open)
                .map(|w| w.id)
                .collect()
        };
        for window in open {
            // Tick carries no window, so cleanups that call window-scoped
            // setters (set_window_appearance, ...) need the window entered.
            let _current = CurrentWindowGuard::enter(Some(window));
            self.close_window(window);
        }
    }
}
