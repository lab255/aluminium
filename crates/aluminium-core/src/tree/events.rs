//! Events on the tree side: the state the tree keeps from backend events
//! (native text, composition, focus, window size and scale), and their
//! translation into [`AppEvent`]s for the ops client.

use super::layout_pass::invalidate_measurements;
use super::store::{TextOutcome, Tree};
use super::{AppEvent, EventMask, NodeEventKind, WindowEventKind};
use crate::protocol::{Event, Mutation, Prop, TextEdit, WidgetId, WindowId};

/// Finding an ops client's timer by its own id.
pub(crate) trait ClientTimerExt {
    /// The protocol id of the client's timer `client_id`, if running.
    fn client_timer(&self, client_id: u64) -> Option<u64>;
}

impl ClientTimerExt for Tree {
    fn client_timer(&self, client_id: u64) -> Option<u64> {
        self.client_timers
            .iter()
            .find(|(_, t)| t.client_id == client_id)
            .map(|(proto, _)| *proto)
    }
}

impl Tree {
    /// Record a user's text edit: the native text, the composition state
    /// and the node's edit count. Returns `None` for a widget that is gone,
    /// otherwise what the edit means for the app (see [`TextOutcome`]).
    ///
    /// The rule, the same for builders and ops clients: a provisional
    /// (composing) edit and an edit that ends a composition with nothing
    /// held are ordinary user edits. When a write was held (by the core,
    /// or by the backend as `discarded_text` reports), a commit beats it:
    /// the committed text becomes the wanted text and the held write is
    /// dropped. A cancel applies it instead, and is no user edit.
    pub(crate) fn text_edited(&mut self, edit: &TextEdit) -> Option<TextOutcome> {
        let key = *self.widget_lookup.get(&edit.id)?;
        self.nodes[key].text_seq += 1;
        let id = edit.id;
        self.native_text.insert(id, edit.text.clone());
        if edit.composing {
            self.composition.entry(id).or_default();
            return Some(TextOutcome::Edit);
        }
        let held_by_core = self
            .composition
            .remove(&id)
            .is_some_and(|composition| composition.held);
        if !(held_by_core || edit.discarded_text) {
            return Some(TextOutcome::Edit);
        }
        if edit.cancelled {
            // Not a user edit: take back its count.
            self.uncount_text_edit(id);
            return Some(TextOutcome::CancelledOverHeld);
        }
        self.wanted_text.insert(id, edit.text.clone());
        Some(TextOutcome::Edit)
    }

    /// Take back the count [`Tree::text_edited`] gave an edit the client
    /// never hears.
    fn uncount_text_edit(&mut self, widget: WidgetId) {
        if let Some(key) = self.widget_lookup.get(&widget) {
            let seq = &mut self.nodes[*key].text_seq;
            *seq = seq.saturating_sub(1);
        }
    }

    /// After a composition ends with a write held back (by the core or the
    /// backend): send the text the app wants the input to show, unless the
    /// input already shows it. A write made by the commit's own handlers
    /// has already updated both sides, so it is never repeated.
    pub(crate) fn resend_wanted_text(&mut self, id: WidgetId) {
        let Some(wanted) = self.wanted_text.get(&id).cloned() else {
            return;
        };
        if self.native_text.get(&id) == Some(&wanted) {
            return;
        }
        self.native_text.insert(id, wanted.clone());
        self.mutations.push(Mutation::SetProp {
            id,
            prop: Prop::Text(wanted),
        });
    }

    /// Note what a control shows after the user changed it (see
    /// [`Tree::user_changed`]).
    pub(crate) fn record_user_value(&mut self, event: &Event) {
        match *event {
            Event::Toggled { id, value } => self.user_changed(id, Prop::Checked(value)),
            Event::ValueChanged { id, value } => self.user_changed(id, Prop::Value(value)),
            Event::SelectionChanged { id, index } => self.user_changed(id, Prop::Selected(index)),
            Event::DateChanged { id, value } => self.user_changed(id, Prop::DateValue(value)),
            Event::ColorChanged { id, color, .. } => {
                self.user_changed(id, Prop::WellColor(color));
            }
            _ => {}
        }
    }

    /// Record a focus change. Returns `false` for a widget that is gone.
    pub(crate) fn focus_changed(&mut self, id: WidgetId, focused: bool) -> bool {
        if !self.widget_lookup.contains_key(&id) {
            return false;
        }
        self.record_focus(id, focused);
        true
    }

    /// Record that widget `id`, of the tree or of a component that created
    /// it outside the tree, gained or lost the focus.
    pub(crate) fn record_focus(&mut self, id: WidgetId, focused: bool) {
        if focused {
            self.focused = Some(id);
            self.focus_left = false;
        } else if self.focused == Some(id) {
            self.focused = None;
            self.focus_left = self.can_hold_focus(id);
        }
    }

    /// Record a window's new content size. Returns whether it changed.
    pub(crate) fn resize_window(&mut self, window: WindowId, width: f32, height: f32) -> bool {
        let Some(w) = self.window_mut(window) else {
            return false;
        };
        if w.size == (width, height) {
            return false;
        }
        w.size = (width, height);
        self.layout_dirty = true;
        true
    }

    /// Record a window's new backing scale. Text measures differently at
    /// another scale (hinting, a font chosen for the new DPI), so the
    /// window's intrinsic sizes are measured again even though its logical
    /// size has not changed. Returns whether anything changed.
    pub(crate) fn set_window_scale(&mut self, window: WindowId, scale: f32) -> bool {
        if !(scale.is_finite() && scale > 0.0) {
            return false;
        }
        let Some(w) = self.window_mut(window) else {
            return false;
        };
        if w.scale == scale {
            return false;
        }
        w.scale = scale;
        let mut roots = vec![w.root];
        // And of what its tables' cells hold.
        let cells = self.cells.iter().filter(|c| c.window == window);
        roots.extend(cells.map(|c| c.root));
        for root in roots {
            invalidate_measurements(self, root);
        }
        true
    }

    /// The client's view of a widget event, if its node listens for it.
    /// Call after the tree's own bookkeeping (so `seq` counts this edit).
    pub(crate) fn node_event(&self, event: &Event) -> Option<AppEvent> {
        let (widget, mask, kind) = match event {
            Event::Clicked { id } => (*id, EventMask::CLICKED, NodeEventKind::Clicked),
            Event::Submitted { id } => (*id, EventMask::SUBMITTED, NodeEventKind::Submitted),
            Event::Toggled { id, value } => {
                (*id, EventMask::TOGGLED, NodeEventKind::Toggled(*value))
            }
            Event::ValueChanged { id, value } => {
                (*id, EventMask::VALUE, NodeEventKind::ValueChanged(*value))
            }
            Event::SelectionChanged { id, index } => (
                *id,
                EventMask::SELECTION,
                NodeEventKind::SelectionChanged(*index),
            ),
            Event::HoverChanged { id, hovered } => {
                (*id, EventMask::HOVER, NodeEventKind::HoverChanged(*hovered))
            }
            Event::FocusChanged { id, focused } => {
                (*id, EventMask::FOCUS, NodeEventKind::FocusChanged(*focused))
            }
            Event::KeyDown { id, key, modifiers } => (
                *id,
                EventMask::KEY_DOWN,
                NodeEventKind::KeyDown {
                    key: *key,
                    modifiers: *modifiers,
                },
            ),
            Event::Pointer(pointer) => (
                pointer.id,
                EventMask::POINTER,
                NodeEventKind::Pointer(*pointer),
            ),
            Event::AccessibilityAdjusted { id, value } => (
                *id,
                EventMask::VALUE,
                NodeEventKind::AccessibilityAdjusted(*value),
            ),
            Event::TextEdited(edit) => (
                edit.id,
                EventMask::TEXT,
                NodeEventKind::TextChanged {
                    text: edit.text.clone(),
                    composing: edit.composing,
                },
            ),
            Event::TextChanged { id, text } => (
                *id,
                EventMask::TEXT,
                NodeEventKind::TextChanged {
                    text: text.clone(),
                    composing: false,
                },
            ),
            _ => return None,
        };
        let node = &self.nodes[*self.widget_lookup.get(&widget)?];
        node.listen.contains(mask).then_some(AppEvent::Node {
            id: node.id,
            seq: node.text_seq,
            // Only a composite has one, and `composite::host::emit` its events.
            subject: 0,
            kind,
        })
    }

    /// A client timer fired: its event, after stopping a one-shot timer.
    pub(crate) fn client_tick(&mut self, proto: u64) -> Option<AppEvent> {
        let timer = self.client_timers.get(&proto)?;
        let event = AppEvent::Timer {
            id: timer.client_id,
        };
        if !timer.repeat {
            self.client_timers.remove(&proto);
            self.mutations.push(Mutation::StopTimer { id: proto });
        }
        Some(event)
    }

    /// Process a backend event for client windows and nodes: the tree's
    /// bookkeeping, then the app events the client should hear. Windows the
    /// client did not open are left to their owner (only their geometry is
    /// recorded by the caller).
    pub(crate) fn client_event(&mut self, event: Event, out: &mut Vec<AppEvent>) {
        let event = match event {
            Event::TextChanged { id, text } => Event::TextEdited(TextEdit::new(id, text)),
            other => other,
        };
        let client_window =
            |tree: &Tree, window: WindowId| tree.window(window).is_some_and(|w| w.client);
        match &event {
            Event::TextEdited(edit) => match self.text_edited(edit) {
                None => {}
                // The client does not hear the restored text; the input
                // gets the client's write instead.
                Some(TextOutcome::CancelledOverHeld) => self.resend_wanted_text(edit.id),
                Some(TextOutcome::Edit) => out.extend(self.node_event(&event)),
            },
            Event::FocusChanged { id, focused } => {
                if self.focus_changed(*id, *focused) {
                    out.extend(self.node_event(&event));
                }
            }
            Event::WindowResized {
                window,
                width,
                height,
            } if client_window(self, *window) => {
                if self.resize_window(*window, *width, *height) {
                    out.push(AppEvent::Window {
                        window: *window,
                        kind: WindowEventKind::Resized {
                            width: *width,
                            height: *height,
                        },
                    });
                }
            }
            Event::WindowScaleChanged { window, scale } if client_window(self, *window) => {
                if self.set_window_scale(*window, *scale) {
                    out.push(AppEvent::Window {
                        window: *window,
                        kind: WindowEventKind::ScaleChanged(*scale),
                    });
                }
            }
            Event::WindowCloseRequested { window }
                if client_window(self, *window) && self.user_may_close(*window) =>
            {
                out.push(AppEvent::Window {
                    window: *window,
                    kind: WindowEventKind::CloseRequested,
                });
            }
            Event::WindowAppearanceChanged { window, appearance }
                if client_window(self, *window) =>
            {
                out.push(AppEvent::Window {
                    window: *window,
                    kind: WindowEventKind::AppearanceChanged(*appearance),
                });
            }
            Event::AppearanceChanged(appearance) => {
                for w in self.windows.iter().filter(|w| w.client) {
                    out.push(AppEvent::Window {
                        window: w.id,
                        kind: WindowEventKind::AppearanceChanged(*appearance),
                    });
                }
            }
            Event::Tick { id } => out.extend(self.client_tick(*id)),
            _ => {
                self.record_user_value(&event);
                out.extend(self.node_event(&event));
            }
        }
    }
}
