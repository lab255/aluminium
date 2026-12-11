//! Event dispatch: [`UiCore::handle_event`].

use super::context::{CurrentCoreGuard, CurrentWindowGuard};
use super::mount::unmount_children;
use super::UiCore;
use crate::protocol::{
    Event, FileDialogResult, Mutation, PointerEvent, Prop, Size, TextEdit, WidgetId, WindowId,
};
use crate::reactive::{batch, dispose_scope};
use crate::view::presentation;

impl UiCore {
    /// Process one backend event and return the resulting mutation batch.
    pub fn handle_event(&self, event: Event) -> Vec<Mutation> {
        if self.inner.borrow().quitting {
            return Vec::new();
        }
        let _dispatch = self.inner.borrow_mut().presentation.enter_dispatch();
        // The legacy text event is a committed edit.
        // The legacy file-dialog event is a result with at most one path.
        let event = match event {
            Event::TextChanged { id, text } => Event::TextEdited(TextEdit::new(id, text)),
            Event::FileDialogCompleted { id, path } => {
                Event::FileDialogFinished(FileDialogResult::new(id, path.into_iter().collect()))
            }
            other => other,
        };
        let _current_core = CurrentCoreGuard::enter(&self.inner);
        let event_window = match &event {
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
            | Event::Pointer(PointerEvent { id, .. }) => {
                let inner = self.inner.borrow();
                inner
                    .widget_lookup
                    .get(id)
                    .map(|key| inner.nodes[*key].window)
            }
            Event::WindowAppearanceChanged { window, .. }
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
            Event::AppearanceChanged(_) | Event::Tick { .. } | Event::EnvironmentChanged(_) => None,
        };
        let _current_window = CurrentWindowGuard::enter(event_window);
        match event {
            Event::Clicked { id } => {
                let handler = self
                    .inner
                    .borrow()
                    .handlers
                    .get(&id)
                    .and_then(|h| h.on_click.clone());
                if let Some(h) = handler {
                    batch(|| h());
                }
            }
            Event::HoverChanged { id, hovered } => {
                let handler = self
                    .inner
                    .borrow()
                    .handlers
                    .get(&id)
                    .and_then(|h| h.on_hover.clone());
                if let Some(h) = handler {
                    batch(|| h(hovered));
                }
            }
            Event::AppearanceChanged(value) => {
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
            }
            Event::WindowAppearanceChanged { window, appearance } => {
                let signal = self
                    .inner
                    .borrow()
                    .windows
                    .iter()
                    // A window's scope is disposed when it closes, so a report
                    // that arrives afterwards (for example, after an
                    // `on_cleanup` reset the override) must be ignored.
                    .find(|w| w.id == window && w.open)
                    .map(|w| w.appearance_signal);
                if let Some(signal) = signal {
                    batch(|| signal.set(appearance));
                }
            }
            Event::Tick { id } if self.inner.borrow().smoke_timer == Some(id) => {
                self.smoke_close_all_windows(id);
            }
            Event::Tick { id } => {
                let cb = self.inner.borrow().timers.get(&id).cloned();
                if let Some(cb) = cb {
                    batch(|| (cb.borrow_mut())());
                }
            }
            // Composing or not, an edit updates the native text the core
            // knows and reaches the handlers: `on_input` and `bind` see
            // provisional IME text too. While composing, programmatic text
            // for the input is held back (props.rs), so a transforming
            // handler cannot break the composition. The edit that ends the
            // composition is answered with the text the app still wants
            // when a write was held back on either side: by the core, or by
            // the backend (`discarded_text`) for a write the core sent
            // before it learnt the input was composing.
            Event::TextEdited(TextEdit {
                id,
                text,
                composing,
                discarded_text,
                ..
            }) => {
                let (live, held_by_core) = {
                    // Record only for live widgets — events for destroyed
                    // ids must not grow the map.
                    let mut inner = self.inner.borrow_mut();
                    let live = inner.widget_lookup.contains_key(&id);
                    let mut held_by_core = false;
                    if live {
                        inner.native_text.insert(id, text.clone());
                        if composing {
                            inner.composition.entry(id).or_default();
                        } else if let Some(composition) = inner.composition.remove(&id) {
                            held_by_core = composition.held;
                        }
                    }
                    (live, held_by_core)
                };
                // `finish` borrows the core, so the borrow above must end
                // before returning through it.
                if !live {
                    return self.finish();
                }
                let (writeback, handler) = {
                    let inner = self.inner.borrow();
                    let h = inner.handlers.get(&id);
                    (
                        h.and_then(|h| h.input_writeback.clone()),
                        h.and_then(|h| h.on_input.clone()),
                    )
                };
                batch(|| {
                    if let Some(w) = writeback {
                        w(text.clone());
                    }
                    if let Some(h) = handler {
                        h(text);
                    }
                });
                if !composing && (held_by_core || discarded_text) {
                    self.resend_wanted_text(id);
                }
            }
            Event::Submitted { id } => {
                let handler = self
                    .inner
                    .borrow()
                    .handlers
                    .get(&id)
                    .and_then(|h| h.on_submit.clone());
                if let Some(h) = handler {
                    batch(|| h());
                }
            }
            Event::Toggled { id, value } => {
                let (writeback, handler) = {
                    let inner = self.inner.borrow();
                    let h = inner.handlers.get(&id);
                    (
                        h.and_then(|h| h.toggle_writeback.clone()),
                        h.and_then(|h| h.on_toggle.clone()),
                    )
                };
                batch(|| {
                    if let Some(w) = writeback {
                        w(value);
                    }
                    if let Some(h) = handler {
                        h(value);
                    }
                });
            }
            Event::ValueChanged { id, value } => {
                let (writeback, handler) = {
                    let inner = self.inner.borrow();
                    let h = inner.handlers.get(&id);
                    (
                        h.and_then(|h| h.change_writeback.clone()),
                        h.and_then(|h| h.on_change.clone()),
                    )
                };
                batch(|| {
                    if let Some(w) = writeback {
                        w(value);
                    }
                    if let Some(h) = handler {
                        h(value);
                    }
                });
            }
            Event::SelectionChanged { id, index } => {
                let (writeback, handler) = {
                    let inner = self.inner.borrow();
                    let h = inner.handlers.get(&id);
                    (
                        h.and_then(|h| h.select_writeback.clone()),
                        h.and_then(|h| h.on_select.clone()),
                    )
                };
                batch(|| {
                    if let Some(w) = writeback {
                        w(index);
                    }
                    if let Some(h) = handler {
                        h(index);
                    }
                });
            }
            Event::WindowResized {
                window,
                width,
                height,
            } => {
                let signal = {
                    let mut inner = self.inner.borrow_mut();
                    // `open` filter: a resize for an already-closed window
                    // must not touch its disposed size signal.
                    let Some(w) = inner.windows.iter_mut().find(|w| w.id == window && w.open)
                    else {
                        return Vec::new();
                    };
                    if w.size == (width, height) {
                        return Vec::new();
                    }
                    w.size = (width, height);
                    inner.layout_dirty = true;
                    inner
                        .windows
                        .iter()
                        .find(|w| w.id == window)
                        .map(|w| w.size_signal)
                };
                if let Some(signal) = signal {
                    // Rebuilds of breakpoint-dependent views happen here.
                    batch(|| signal.set(Size::new(width, height)));
                }
            }
            Event::WindowCloseRequested { window } => {
                if !self.close_window(window) {
                    return Vec::new();
                }
            }
            Event::FocusChanged { id, focused } => {
                let handler = {
                    let mut inner = self.inner.borrow_mut();
                    if !inner.widget_lookup.contains_key(&id) {
                        drop(inner);
                        return self.finish();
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
            }
            Event::KeyDown { id, key, modifiers } => {
                let handler = self
                    .inner
                    .borrow()
                    .handlers
                    .get(&id)
                    .and_then(|h| h.on_key_down.clone());
                if let Some(h) = handler {
                    batch(|| h(key, modifiers));
                }
            }
            Event::WindowScaleChanged { window, scale } => {
                if !(scale.is_finite() && scale > 0.0) {
                    return Vec::new();
                }
                let mut inner = self.inner.borrow_mut();
                let Some(w) = inner.windows.iter_mut().find(|w| w.id == window && w.open) else {
                    return Vec::new();
                };
                if w.scale == scale {
                    return Vec::new();
                }
                w.scale = scale;
                inner.layout_dirty = true;
            }
            // Normalized to `TextEdited` and `FileDialogFinished` above.
            Event::TextChanged { .. } | Event::FileDialogCompleted { .. } => {}
            Event::FileDialogFinished(FileDialogResult { id, paths, .. }) => {
                let callback = self
                    .inner
                    .borrow_mut()
                    .file_dialogs
                    .remove(&id)
                    .map(|dialog| dialog.callback);
                if let Some(callback) = callback {
                    batch(|| callback(paths));
                }
            }
            // Menus, alerts, pointer and environment (WS-1 Phase C): the
            // logic is in `view::presentation`.
            Event::MenuAction { item, .. } => {
                presentation::menu_action(&super::context::host_handle(&self.inner), item);
            }
            Event::ContextMenuRequested { id, x, y } => {
                let source = self
                    .inner
                    .borrow()
                    .handlers
                    .get(&id)
                    .and_then(|h| h.context_menu.clone());
                if let Some(source) = source {
                    let handle = super::context::host_handle(&self.inner);
                    batch(|| presentation::context_menu_requested(&handle, id, source, x, y));
                }
            }
            Event::ContextMenuClosed { id, opening } => {
                let handle = super::context::host_handle(&self.inner);
                presentation::context_menu_closed(&handle, id, opening);
            }
            Event::AlertCompleted { id, button } => {
                let done = presentation::take_alert(&mut *self.inner.borrow_mut(), id, button);
                if let Some((callback, button)) = done {
                    batch(|| callback(button));
                }
            }
            Event::Pointer(pointer) => {
                let handler = self
                    .inner
                    .borrow()
                    .handlers
                    .get(&pointer.id)
                    .and_then(|h| h.on_pointer.clone());
                if let Some(h) = handler {
                    batch(|| h(pointer));
                }
            }
            Event::EnvironmentChanged(environment) => {
                let signal = presentation::environment_signal(&mut *self.inner.borrow_mut());
                if let Some(signal) = signal {
                    if signal.get_untracked() != environment {
                        batch(|| signal.set(environment));
                    }
                }
            }
        }
        self.finish()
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
        // Callbacks are dropped once the core is released (their captures'
        // `Drop` may touch the UI).
        let dialogs: Vec<_> = inner
            .file_dialogs
            .extract_if(|_, dialog| dialog.window == window)
            .collect();
        inner.presentation.park(dialogs);
        let stale = presentation::window_closed(&mut *inner, window);
        inner.mutations.push(Mutation::CloseWindow { window });
        // The last window: the app quits, and its presentation state goes
        // (torn down below, with the core released).
        let mut shutdown = None;
        if inner.windows.iter().all(|w| !w.open) {
            inner.quitting = true;
            shutdown = Some(inner.presentation.take_for_shutdown());
        }
        drop(inner);
        // Drop what was parked before running any cleanup, so a panicking
        // cleanup cannot strand it.
        super::context::release_parked(&self.inner);
        for scope in stale {
            dispose_scope(scope);
        }
        if let Some(mut state) = shutdown {
            presentation::shutdown(&mut state);
        }
        super::context::release_parked(&self.inner);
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
