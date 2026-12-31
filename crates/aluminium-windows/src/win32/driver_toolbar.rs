//! [`Win32TestDriver`] and the command bar (`command_bar.rs`): the
//! conformance hooks, which act through real input, and readbacks from
//! the bar as it is laid out and painted.

use aluminium_core::inspect::{BackendTestDriver, DriverResult};
use aluminium_core::protocol::{Key, Modifiers, ToolbarItemId, ToolbarItemKind, WindowId};

use super::command_bar::{self, CommandBar};
use super::driver::{Win32TestDriver, HOOK_SETTLE};
use crate::command_bar_logic::Slot;
use crate::logic::to_pt;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::Ime::GCS_RESULTSTR;
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SendMessageW, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
};

/// One toolbar item as window `window`'s command bar shows it
/// ([`Win32TestDriver::toolbar_items`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ToolbarItemReadback {
    pub id: ToolbarItemId,
    pub title: String,
    /// On the bar itself (a search field collapsed to its button counts).
    pub on_bar: bool,
    /// In the "…" overflow menu instead.
    pub in_overflow: bool,
    /// Where it is on the bar, in points from the bar's top-left corner:
    /// x, y, width, height. `None` when it is not on the bar.
    pub rect: Option<(f32, f32, f32, f32)>,
    /// A search field.
    pub search: bool,
    /// Shown with its label (else icon only).
    pub labelled: bool,
    pub enabled: bool,
    pub checked: Option<bool>,
}

/// What has the keyboard focus in window `window`'s command bar
/// ([`Win32TestDriver::toolbar_focus`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarFocus {
    /// A button, or a search field collapsed to its button.
    Item(ToolbarItemId),
    /// The "…" overflow button.
    Overflow,
    /// The search field's text.
    SearchField(ToolbarItemId),
}

impl Win32TestDriver {
    fn with_bar<R>(&self, window: WindowId, f: impl FnOnce(&CommandBar, u32) -> R) -> Option<R> {
        let st = self.session().shared.state.borrow();
        let w = st.shell.windows.get(&window.0)?;
        w.bar.as_ref().map(|bar| f(bar, w.dpi))
    }

    /// The items of window `window`'s command bar, in toolbar order, as the
    /// bar lays them out now; empty without a toolbar.
    pub fn toolbar_items(&self, window: WindowId) -> Vec<ToolbarItemReadback> {
        self.with_bar(window, |bar, dpi| {
            bar.items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let slot = bar.layout.slot_of(i);
                    let rect = slot.and_then(|s| bar.slot_rect(s, dpi)).map(|r| {
                        (
                            to_pt(r.left, dpi),
                            to_pt(r.top, dpi),
                            to_pt(r.right - r.left, dpi),
                            to_pt(r.bottom - r.top, dpi),
                        )
                    });
                    let labelled = matches!(slot, Some(Slot::Item(_)))
                        && item.kind == ToolbarItemKind::Button
                        && crate::command_bar_logic::look(item)
                            != crate::command_bar_logic::Look::IconOnly;
                    ToolbarItemReadback {
                        id: item.id,
                        title: item.title.clone(),
                        on_bar: slot.is_some(),
                        in_overflow: bar.layout.in_overflow(i),
                        rect,
                        search: matches!(item.kind, ToolbarItemKind::Search { .. }),
                        labelled,
                        enabled: item.enabled,
                        checked: item.checked,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
    }

    /// Whether window `window`'s command bar shows its "…" button.
    pub fn toolbar_overflow_shown(&self, window: WindowId) -> bool {
        self.with_bar(window, |bar, _| bar.layout.find(Slot::Overflow).is_some())
            .unwrap_or(false)
    }

    /// What has the keyboard focus in window `window`'s command bar, if
    /// anything there has it.
    pub fn toolbar_focus(&self, window: WindowId) -> Option<ToolbarFocus> {
        let shared = &self.session().shared;
        if let Some(item) = command_bar::focused_field(shared, window) {
            return Some(ToolbarFocus::SearchField(item));
        }
        if !command_bar::bar_has_focus(shared, window) {
            return None;
        }
        self.with_bar(window, |bar, _| match bar.focus? {
            Slot::Overflow => Some(ToolbarFocus::Overflow),
            slot => slot
                .item()
                .and_then(|i| bar.items.get(i))
                .map(|item| ToolbarFocus::Item(item.id)),
        })?
    }

    /// Search item `item`'s text in window `window`'s command bar, read
    /// from its field.
    pub fn toolbar_search_text(&self, window: WindowId, item: ToolbarItemId) -> Option<String> {
        let edit = self
            .with_bar(window, |bar, _| bar.field(item).map(|f| f.edit))
            .flatten()?;
        Some(super::text::get_window_text(edit))
    }

    /// The tooltip window `window`'s command bar shows over item `item`
    /// (`None` for "…"), read back from its tooltip control; `None` when
    /// it has none or is not on the bar.
    pub fn toolbar_tooltip(&self, window: WindowId, item: Option<ToolbarItemId>) -> Option<String> {
        let slot = match item {
            None => Slot::Overflow,
            Some(item) => self
                .with_bar(window, |bar, _| bar.layout.slot_of(bar.index_of(item)?))
                .flatten()?,
        };
        command_bar::tool_text(&self.session().shared, window, slot)
    }

    /// Window `window`'s command bar window.
    pub fn toolbar_hwnd(&self, window: WindowId) -> Option<HWND> {
        self.with_bar(window, |bar, _| bar.hwnd)
    }

    /// How far window `window`'s content starts below its client area's
    /// top, in points: the command bar's height under a standard title
    /// bar, else zero.
    pub fn content_top(&self, window: WindowId) -> f32 {
        let st = self.session().shared.state.borrow();
        let dpi = st.shell.windows.get(&window.0).map_or(96, |w| w.dpi);
        to_pt(command_bar::content_top_px(&st, window), dpi)
    }

    /// Arm the next overflow menu of a command bar to choose item `item`
    /// (`None` dismisses it), through the menu's own keyboard handling.
    /// The row is found by the item's command, so items with the same
    /// title are told apart.
    pub fn respond_to_next_toolbar_overflow(&mut self, item: Option<ToolbarItemId>) {
        self.session()
            .shared
            .bar_menu_responses
            .borrow_mut()
            .get_or_insert_with(Default::default)
            .push_back(item);
    }

    /// Click the centre of slot `slot` of window `window`'s bar with the
    /// mouse: move there, press, release.
    pub(super) fn click_slot(&mut self, window: WindowId, slot: Slot) -> Result<(), String> {
        let shared = self.session().shared.clone();
        let point = command_bar::slot_screen_centre(&shared, window, slot)
            .ok_or_else(|| format!("{slot:?} is not on the command bar of {window:?}"))?;
        let root = self
            .window_hwnd(window)
            .ok_or_else(|| format!("no window {window:?}"))?;
        for msg in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
            self.mouse_at(root, point, msg, Modifiers::NONE)
                .map_err(|why| format!("{slot:?} of {window:?}'s command bar is covered: {why}"))?;
        }
        Ok(())
    }

    /// `click_toolbar_item`: a click on the item on the bar; for an item in
    /// the overflow, a click on "…" and the item chosen from its menu; for
    /// a search field, Return in it. A disabled item ignores it.
    pub(super) fn click_toolbar(&mut self, window: WindowId, item: ToolbarItemId) -> DriverResult {
        let found = self
            .with_bar(window, |bar, _| {
                let index = bar.index_of(item)?;
                let it = &bar.items[index];
                Some((
                    it.enabled,
                    matches!(it.kind, ToolbarItemKind::Search { .. }),
                    bar.layout.slot_of(index),
                    bar.layout.in_overflow(index),
                ))
            })
            .flatten();
        let Some((enabled, search, slot, in_overflow)) = found else {
            return Err(format!("{window:?} has no toolbar item {item:?}"));
        };
        if !enabled {
            return Ok(()); // disabled controls ignore driver actions
        }
        if search {
            return self.submit_search(window, item);
        }
        match (slot, in_overflow) {
            (Some(slot), _) => self.click_slot(window, slot),
            (None, true) => {
                self.respond_to_next_toolbar_overflow(Some(item));
                self.click_slot(window, Slot::Overflow)?;
                self.pump(HOOK_SETTLE);
                Ok(())
            }
            (None, false) => Err(format!("toolbar item {item:?} is not shown")),
        }
    }

    /// Focus search item `item`'s field with a click on it (on its
    /// search button first, if it is collapsed), as the user would.
    pub(super) fn focus_search(
        &mut self,
        window: WindowId,
        item: ToolbarItemId,
    ) -> Result<HWND, String> {
        let shared = self.session().shared.clone();
        let (edit, index, collapsed) = self
            .with_bar(window, |bar, _| {
                let index = bar.index_of(item)?;
                let collapsed = bar.layout.slot_of(index)
                    == Some(Slot::Search {
                        index,
                        collapsed: true,
                    });
                Some((bar.field(item)?.edit, index, collapsed))
            })
            .flatten()
            .ok_or_else(|| format!("{item:?} is not a search item of {window:?}'s toolbar"))?;
        if command_bar::focused_field(&shared, window) == Some(item) {
            return Ok(edit);
        }
        self.click_slot(window, Slot::Search { index, collapsed })?;
        self.pump(HOOK_SETTLE);
        if command_bar::focused_field(&shared, window) != Some(item) {
            return Err(format!(
                "a click on search item {item:?} of {window:?} did not focus its field"
            ));
        }
        Ok(edit)
    }

    fn submit_search(&mut self, window: WindowId, item: ToolbarItemId) -> DriverResult {
        self.focus_search(window, item)?;
        self.key_press(window, Key::Enter, Modifiers::NONE)
    }

    /// The input method starts composing in search item `item`'s field
    /// (focused first) and its provisional text becomes `text`.
    pub fn compose_in_toolbar_search(
        &mut self,
        window: WindowId,
        item: ToolbarItemId,
        text: &str,
    ) -> Result<(), String> {
        let edit = self.focus_search(window, item)?;
        let composing = self
            .with_bar(window, |bar, _| {
                bar.field(item).is_some_and(|f| f.composing)
            })
            .unwrap_or(false);
        if !composing {
            // SAFETY: posting to a live control of this thread.
            unsafe {
                let _ = PostMessageW(Some(edit), WM_IME_STARTCOMPOSITION, WPARAM(0), LPARAM(0));
            }
            self.pump(HOOK_SETTLE);
        }
        self.type_into(edit, text);
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    /// The composition in search item `item`'s field ends: committed as
    /// `text`, or (`None`) cancelled, which takes the provisional text
    /// out again (`before` is what the field had before).
    pub fn end_toolbar_composition(
        &mut self,
        window: WindowId,
        item: ToolbarItemId,
        committed: Option<&str>,
        before: &str,
    ) -> Result<(), String> {
        let edit = self
            .with_bar(window, |bar, _| bar.field(item).map(|f| f.edit))
            .flatten()
            .ok_or_else(|| format!("{item:?} is not a search item of {window:?}'s toolbar"))?;
        let flags = if committed.is_some() {
            GCS_RESULTSTR.0 as isize
        } else {
            0
        };
        // SAFETY: a message to a live control of this thread.
        unsafe {
            SendMessageW(
                edit,
                WM_IME_COMPOSITION,
                Some(WPARAM(0)),
                Some(LPARAM(flags)),
            );
        }
        let text = committed.unwrap_or(before);
        if super::text::get_window_text(edit) != text {
            self.type_into(edit, text);
        }
        // SAFETY: posting to a live control of this thread.
        unsafe {
            let _ = PostMessageW(Some(edit), WM_IME_ENDCOMPOSITION, WPARAM(0), LPARAM(0));
        }
        self.pump(HOOK_SETTLE);
        Ok(())
    }

    /// `type_in_toolbar_search`: type `text` into search item `item` of
    /// `window`, replacing what is there, as the user would: the field
    /// takes the focus, everything is selected and the typing replaces it
    /// (one `ToolbarSearchChanged`).
    pub fn type_in_toolbar_search(
        &mut self,
        window: WindowId,
        item: ToolbarItemId,
        text: &str,
    ) -> Result<(), String> {
        let enabled = self
            .with_bar(window, |bar, _| {
                let index = bar.index_of(item)?;
                matches!(bar.items[index].kind, ToolbarItemKind::Search { .. })
                    .then_some(bar.items[index].enabled)
            })
            .flatten()
            .ok_or_else(|| format!("{item:?} is not a search item of {window:?}'s toolbar"))?;
        if !enabled {
            return Ok(()); // disabled controls ignore driver actions
        }
        let edit = self.focus_search(window, item)?;
        self.type_into(edit, text);
        self.pump(HOOK_SETTLE);
        Ok(())
    }
}
