//! Scenario runner over the core's [`HeadlessUi`], the protocol's reference
//! backend. Every batch it applies is checked against the contract (frames
//! after creates, leaf-first destroys, no unknown ids).

use crate::scenario::{refuse_if_disabled, Input, ScenarioTarget, WindowAction};
use crate::tree::{document_positions, state_snapshot, NodeInfo, Tree, WindowInfo};
use aluminium_core::headless::{FakeWidget, HeadlessUi};
use aluminium_core::inspect::{NativeAction, WidgetSnapshot};
use aluminium_core::{App, Key, Modifiers, WidgetId, WidgetKind, WindowId};

/// Runs scenarios against [`HeadlessUi`].
pub struct HeadlessTarget {
    pub ui: HeadlessUi,
}

impl HeadlessTarget {
    pub fn new(app: App) -> Self {
        HeadlessTarget {
            ui: HeadlessUi::new(app),
        }
    }

    fn widget(&self, id: WidgetId) -> Result<&FakeWidget, String> {
        self.ui
            .widgets
            .get(&id)
            .ok_or_else(|| format!("no widget {id}"))
    }
}

/// Widget `id`'s state in driver terms, including whether it has keyboard
/// focus.
pub fn snapshot_in(ui: &HeadlessUi, id: WidgetId) -> Option<WidgetSnapshot> {
    let mut snapshot = snapshot_of(ui.widgets.get(&id)?);
    snapshot.focused = ui.focused() == Some(id);
    Some(snapshot)
}

/// A [`FakeWidget`]'s state in driver terms, without focus (which is the
/// window's, not the widget's; see [`snapshot_in`]). `hidden` is the
/// widget's own `Hidden`; [`Tree::effectively_hidden`] adds its ancestors'.
pub fn snapshot_of(w: &FakeWidget) -> WidgetSnapshot {
    let mut snapshot = state_snapshot(
        w.kind,
        w.frame,
        &w.text,
        w.enabled,
        w.checked,
        w.value,
        w.selected,
        w.items.len(),
    );
    snapshot.hidden = w.hidden;
    snapshot
}

/// The headless tree in backend-neutral terms.
pub fn tree_of(ui: &HeadlessUi) -> Tree {
    let positions = document_positions(ui.windows.keys().copied(), |parent| {
        ui.native_children(parent)
    });
    Tree {
        windows: ui
            .windows
            .iter()
            .map(|(id, w)| WindowInfo {
                id: *id,
                title: w.title.clone(),
                width: w.width,
                height: w.height,
                open: w.open,
                verified: true,
            })
            .collect(),
        nodes: ui
            .widgets
            .iter()
            .map(|(id, w)| NodeInfo {
                id: *id,
                parent: w.parent,
                order: positions.get(id).copied().unwrap_or(u64::MAX),
                placeholder: w.placeholder.clone(),
                test_id: w.a11y_identifier.clone(),
                state: snapshot_in(ui, *id),
            })
            .collect(),
        problems: Vec::new(),
    }
}

fn expect_kind(w: &FakeWidget, kinds: &[WidgetKind], action: &NativeAction) -> Result<(), String> {
    if kinds.contains(&w.kind) {
        Ok(())
    } else {
        Err(format!("{action:?} does not apply to a {:?}", w.kind))
    }
}

impl ScenarioTarget for HeadlessTarget {
    fn tree(&self) -> Tree {
        tree_of(&self.ui)
    }

    fn perform(&mut self, id: WidgetId, action: &NativeAction) -> Result<(), String> {
        use WidgetKind as K;
        let w = self.widget(id)?;
        refuse_if_disabled(id, w.enabled, action)?;
        match action {
            NativeAction::Click => self.ui.click_id(id),
            NativeAction::SetText(text) => {
                expect_kind(w, &[K::TextInput, K::SecureInput, K::TextArea], action)?;
                self.ui.type_text(id, text);
            }
            NativeAction::Submit => {
                expect_kind(w, &[K::TextInput, K::SecureInput], action)?;
                self.ui.submit(id);
            }
            NativeAction::Toggle => match w.kind {
                K::Switch => self.ui.flip(id),
                // HeadlessUi toggles checkboxes by label only, so the label
                // must lead back to this checkbox.
                K::Checkbox => {
                    let label = w.text.clone();
                    if self.ui.find_by_text(&label) != Some(id) {
                        return Err(format!(
                            "cannot toggle {id}: an earlier widget shares its label {label:?}"
                        ));
                    }
                    self.ui.toggle(&label);
                }
                _ => return expect_kind(w, &[K::Checkbox, K::Switch], action),
            },
            NativeAction::SetValue(value) => match w.kind {
                K::Slider => self.ui.set_slider(id, *value),
                K::NumberInput => self.ui.commit_number(id, *value),
                _ => return expect_kind(w, &[K::Slider, K::NumberInput], action),
            },
            NativeAction::Step(up) => {
                expect_kind(w, &[K::NumberInput], action)?;
                self.ui.spin(id, *up);
            }
            NativeAction::Select(index) => {
                expect_kind(w, &[K::Select, K::RadioGroup], action)?;
                if *index >= w.items.len() {
                    return Err(format!(
                        "index {index} out of range ({} items)",
                        w.items.len()
                    ));
                }
                self.ui.select(id, *index);
            }
            NativeAction::Hover(inside) => self.ui.hover(id, *inside),
            NativeAction::Focus => self.ui.focus(id),
            other => return Err(format!("headless target does not support {other:?}")),
        }
        Ok(())
    }

    fn window_action(&mut self, window: WindowId, action: &WindowAction) -> Result<(), String> {
        if !self.ui.windows.contains_key(&window) {
            return Err(format!("no window {}", window.0));
        }
        match action {
            WindowAction::Resize { width, height } => self.ui.resize(window, *width, *height),
            WindowAction::RequestClose => self.ui.request_close(window),
        }
        Ok(())
    }

    fn wait(&mut self, ms: u64) {
        self.ui.advance_timers(ms);
    }

    fn input(&mut self, input: &Input) -> Result<(), String> {
        match input {
            Input::Key {
                window,
                key,
                modifiers,
            } => {
                if !self.ui.windows.contains_key(window) {
                    return Err(format!("no window {}", window.0));
                }
                match tab_direction(*key, *modifiers) {
                    Some(forward) => self.ui.tab(*window, forward),
                    None => {
                        self.ui.press_key(*window, *key, *modifiers);
                    }
                }
            }
            Input::Compose { id, text } => {
                self.text_input(*id)?;
                self.ui.compose_text(*id, text);
            }
            Input::CommitComposition { id, text } => {
                self.composing(*id)?;
                self.ui.commit_text(*id, text);
            }
            Input::CancelComposition { id } => {
                self.composing(*id)?;
                self.ui.cancel_composition(*id);
            }
            Input::Scale { window, scale } => {
                if !self.ui.windows.contains_key(window) {
                    return Err(format!("no window {}", window.0));
                }
                self.ui.set_scale(*window, *scale);
            }
            Input::SystemAppearance(appearance) => self.ui.set_appearance(*appearance),
            Input::CancelFileDialogs => {
                let mut pending: Vec<u64> = self.ui.file_dialogs.keys().copied().collect();
                pending.sort_unstable();
                for id in pending {
                    self.ui.complete_file_dialog(id, None);
                }
            }
        }
        Ok(())
    }

    fn a11y(&self) -> Result<String, String> {
        Ok(self.ui.a11y_tree())
    }
}

impl HeadlessTarget {
    fn text_input(&self, id: WidgetId) -> Result<&FakeWidget, String> {
        let w = self.widget(id)?;
        refuse_if_disabled(id, w.enabled, &NativeAction::Focus)?;
        match w.kind {
            WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea => Ok(w),
            kind => Err(format!("IME composition does not apply to a {kind:?}")),
        }
    }

    fn composing(&self, id: WidgetId) -> Result<(), String> {
        if self.text_input(id)?.composing {
            Ok(())
        } else {
            Err(format!("no composition in progress on {id}"))
        }
    }
}

/// `Some(forward)` when `key` moves focus through the key-view loop: plain
/// Tab forward, Shift-Tab backward.
pub(crate) fn tab_direction(key: Key, modifiers: Modifiers) -> Option<bool> {
    match key {
        Key::Tab if modifiers.is_empty() => Some(true),
        Key::Tab if modifiers == Modifiers::SHIFT => Some(false),
        _ => None,
    }
}
