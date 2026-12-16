//! [`Win32TestDriver`] and the command bar (`command_bar.rs`): the
//! conformance hooks, which act through real input, and readbacks from
//! the bar as it is laid out and painted.

use aluminium_core::inspect::{BackendTestDriver, DriverResult};
use aluminium_core::protocol::{Key, Modifiers, ToolbarItemId, ToolbarItemKind, WindowId};

use super::command_bar::{self, CommandBar};
use super::driver::{Win32TestDriver, HOOK_SETTLE};
use crate::command_bar_logic::Slot;
use crate::logic::to_pt;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE};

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
        let w = st.windows.get(&window.0)?;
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
        if command_bar::search_has_focus(shared, window) {
            return self.with_bar(window, |bar, _| {
                bar.search_index()
                    .map(|i| ToolbarFocus::SearchField(bar.items[i].id))
            })?;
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

    /// The search field's text in window `window`'s command bar, read
    /// from the field.
    pub fn toolbar_search_text(&self, window: WindowId) -> Option<String> {
        let edit = self.with_bar(window, |bar, _| bar.search)?;
        (!edit.0.is_null()).then(|| super::widgets::get_window_text(edit))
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
        let dpi = st.windows.get(&window.0).map_or(96, |w| w.dpi);
        to_pt(command_bar::content_top_px(&st, window), dpi)
    }

    /// Arm the next overflow menu of a command bar to choose the item
    /// titled `title` (`None` dismisses it), through the menu's own
    /// keyboard handling.
    pub fn respond_to_next_toolbar_overflow(&mut self, title: Option<&str>) {
        self.session()
            .shared
            .bar_menu_responses
            .borrow_mut()
            .get_or_insert_with(Default::default)
            .push_back(title.map(str::to_owned));
    }

    /// Click the centre of slot `slot` of window `window`'s bar with the
    /// mouse: move there, press, release.
    fn click_slot(&mut self, window: WindowId, slot: Slot) -> Result<(), String> {
        let shared = self.session().shared.clone();
        let point = command_bar::slot_screen_centre(&shared, window, slot)
            .ok_or_else(|| format!("{slot:?} is not on the command bar of {window:?}"))?;
        let root = self
            .window_hwnd(window)
            .ok_or_else(|| format!("no window {window:?}"))?;
        for msg in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
            self.mouse_at(root, point, msg, Modifiers::NONE)
                .map_err(|()| format!("{slot:?} of {window:?}'s command bar is covered"))?;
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
                    index,
                    it.enabled,
                    it.title.clone(),
                    matches!(it.kind, ToolbarItemKind::Search { .. }),
                    bar.layout.slot_of(index),
                    bar.layout.in_overflow(index),
                ))
            })
            .flatten();
        let Some((_, enabled, title, search, slot, in_overflow)) = found else {
            return Err(format!("{window:?} has no toolbar item {item:?}"));
        };
        if !enabled {
            return Ok(()); // disabled controls ignore driver actions
        }
        if search {
            return self.submit_search(window);
        }
        match (slot, in_overflow) {
            (Some(slot), _) => self.click_slot(window, slot),
            (None, true) => {
                self.respond_to_next_toolbar_overflow(Some(&title));
                self.click_slot(window, Slot::Overflow)?;
                self.pump(HOOK_SETTLE);
                Ok(())
            }
            (None, false) => Err(format!("toolbar item {item:?} is not shown")),
        }
    }

    /// Focus the search field (opened first if it is collapsed), as a
    /// click on it would.
    fn focus_search(&mut self, window: WindowId) -> Result<HWND, String> {
        let shared = self.session().shared.clone();
        let (edit, item, collapsed) = self
            .with_bar(window, |bar, _| {
                let index = bar.search_index()?;
                let collapsed = bar.layout.slot_of(index)
                    == Some(Slot::Search {
                        index,
                        collapsed: true,
                    });
                Some((bar.search, bar.items[index].id, collapsed))
            })
            .flatten()
            .ok_or_else(|| format!("{window:?}'s toolbar has no search field"))?;
        if collapsed {
            self.click_slot(
                window,
                Slot::Search {
                    index: self
                        .with_bar(window, |bar, _| bar.index_of(item))
                        .flatten()
                        .unwrap_or_default(),
                    collapsed: true,
                },
            )?;
        } else if !command_bar::search_has_focus(&shared, window) {
            if let Some(root) = self.window_hwnd(window) {
                super::driver::activate_root(root);
            }
            // SAFETY: a live EDIT of this thread.
            unsafe {
                let _ = SetFocus(Some(edit));
            }
            self.pump(HOOK_SETTLE);
        }
        Ok(edit)
    }

    fn submit_search(&mut self, window: WindowId) -> DriverResult {
        self.focus_search(window)?;
        self.key_press(window, Key::Enter, Modifiers::NONE)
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
        let edit = self.focus_search(window)?;
        self.type_into(edit, text);
        self.pump(HOOK_SETTLE);
        Ok(())
    }
}
