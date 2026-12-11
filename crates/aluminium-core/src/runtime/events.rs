//! Event dispatch: [`UiCore::handle_event`].

use super::context::{CurrentCoreGuard, CurrentWindowGuard};
use super::mount::unmount_children;
use super::UiCore;
use crate::protocol::{Event, Mutation, Size, WindowId};
use crate::reactive::{batch, dispose_scope};

impl UiCore {
    /// Process one backend event and return the resulting mutation batch.
    pub fn handle_event(&self, event: Event) -> Vec<Mutation> {
        if self.inner.borrow().quitting {
            return Vec::new();
        }
        let _current_core = CurrentCoreGuard::enter(&self.inner);
        let event_window = match &event {
            Event::Clicked { id }
            | Event::HoverChanged { id, .. }
            | Event::TextChanged { id, .. }
            | Event::Submitted { id }
            | Event::Toggled { id, .. }
            | Event::ValueChanged { id, .. }
            | Event::SelectionChanged { id, .. } => {
                let inner = self.inner.borrow();
                inner
                    .widget_lookup
                    .get(id)
                    .map(|key| inner.nodes[*key].window)
            }
            Event::WindowAppearanceChanged { window, .. }
            | Event::WindowResized { window, .. }
            | Event::WindowCloseRequested { window } => Some(*window),
            Event::FileDialogCompleted { id, .. } => self
                .inner
                .borrow()
                .file_dialogs
                .get(id)
                .map(|dialog| dialog.window),
            Event::AppearanceChanged(_) | Event::Tick { .. } => None,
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
            Event::TextChanged { id, text } => {
                {
                    // Record only for live widgets — events for destroyed
                    // ids must not grow the map.
                    let mut inner = self.inner.borrow_mut();
                    if !inner.widget_lookup.contains_key(&id) {
                        return self.finish();
                    }
                    inner.native_text.insert(id, text.clone());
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
            Event::FileDialogCompleted { id, path } => {
                let callback = self
                    .inner
                    .borrow_mut()
                    .file_dialogs
                    .remove(&id)
                    .map(|dialog| dialog.callback);
                if let Some(callback) = callback {
                    batch(|| callback(path));
                }
            }
        }
        self.finish()
    }
}

impl UiCore {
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
