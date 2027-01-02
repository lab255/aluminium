//! The methods of [`ShellDriver`] that are [`Win32TestDriver`]'s too.
//!
//! Each is a method of its own, not reached through `Deref`: the test kit asks
//! for a method by its name and has a trait that answers where a driver has
//! none, and such a trait comes before what `Deref` leads to.

use std::path::PathBuf;

use aluminium_core::inspect::WindowCapture;
use aluminium_core::protocol::{
    Appearance, Environment, Event, Modifiers, Mutation, PointerButton, StatusItemId, SystemColor,
    ToolbarItemId, WindowId, WindowInsets,
};
use aluminium_core::{AluError, Rgba, UiCore};

use super::driver::Win32TestDriver;
use super::driver_session::StatusItemReadback;
use super::driver_shell::ShellDriver;
use super::driver_toolbar::{ToolbarFocus, ToolbarItemReadback};

use windows::Win32::Foundation::HWND;

/// Methods that ask (`&self`) and methods that act (`&mut self`).
macro_rules! lent {
    (
        ask { $($ask:ident($($a:ident: $at:ty),*) $(-> $ar:ty)?;)* }
        act { $($act:ident($($b:ident: $bt:ty),*) $(-> $br:ty)?;)* }
    ) => {
        impl Win32TestDriver {
            $(
                #[doc = concat!("See [`ShellDriver::", stringify!($ask), "`].")]
                pub fn $ask(&self, $($a: $at),*) $(-> $ar)? {
                    self.shell.$ask($($a),*)
                }
            )*
            $(
                #[doc = concat!("See [`ShellDriver::", stringify!($act), "`].")]
                pub fn $act(&mut self, $($b: $bt),*) $(-> $br)? {
                    self.shell.$act($($b),*)
                }
            )*
        }
    };
}

lent! {
    ask {
        windows() -> Vec<WindowId>;
        core() -> &UiCore;
        is_stopped() -> bool;
        alert_dialog() -> Option<HWND>;
        window_content_limit(window: WindowId) -> Option<(f32, f32)>;
        reported_window_insets(window: WindowId) -> Option<WindowInsets>;
        window_hwnd(window: WindowId) -> Option<HWND>;
        set_cues(hwnd: HWND, shown: bool);
        refusals() -> Vec<String>;
        window_scale(window: WindowId) -> f32;
        resolved_system_color(window: WindowId, color: SystemColor) -> Option<Rgba>;
        alert_titles(window: WindowId) -> Vec<String>;
        alert_dialogs(window: WindowId) -> Vec<HWND>;
        drawn_alert_image(dialog: HWND) -> Option<WindowCapture>;
        held_context_menu(window: WindowId) -> Option<HWND>;
        held_context_menu_items(window: WindowId) -> Option<Vec<String>>;
        drawn_menu_images() -> Vec<(WindowCapture, (i32, i32))>;
        last_drawn_menu_items() -> Option<Vec<String>>;
        toolbar_items(window: WindowId) -> Vec<ToolbarItemReadback>;
        toolbar_overflow_shown(window: WindowId) -> bool;
        toolbar_focus(window: WindowId) -> Option<ToolbarFocus>;
        toolbar_search_text(window: WindowId, item: ToolbarItemId) -> Option<String>;
        toolbar_tooltip(window: WindowId, item: Option<ToolbarItemId>) -> Option<String>;
        toolbar_hwnd(window: WindowId) -> Option<HWND>;
        content_top(window: WindowId) -> f32;
        status_items() -> Vec<StatusItemId>;
        status_item(id: StatusItemId) -> Option<StatusItemReadback>;
        status_menus_opened() -> usize;
        timers_held() -> bool;
        has_taskbar_presence(window: WindowId) -> Option<bool>;
        read_clipboard() -> Result<Option<String>, String>;
        opened_urls() -> Vec<String>;
    }
    act {
        take_events() -> Vec<Event>;
        take_error() -> Option<AluError>;
        set_system_appearance(appearance: Option<Appearance>);
        respond_to_next_file_dialog(paths: Option<Vec<PathBuf>>) -> Result<(), String>;
        choose_menu_item(window: WindowId, path: &[&str]) -> Result<(), String>;
        respond_to_next_context_menu(path: Option<&[&str]>);
        respond_to_next_alert(button: Option<usize>);
        keep_in_work_area(window: WindowId);
        simulate_environment(environment: Option<Environment>);
        pointer_down(window: WindowId, at: (f32, f32), button: PointerButton, modifiers: Modifiers) -> Result<(), String>;
        pointer_up(window: WindowId, at: (f32, f32), button: PointerButton, modifiers: Modifiers) -> Result<(), String>;
        pointer_move(window: WindowId, at: (f32, f32), modifiers: Modifiers) -> Result<(), String>;
        cancel_pointer();
        simulate_scale(window: WindowId, scale: f32) -> Result<(), String>;
        simulate_system_appearance(appearance: Option<Appearance>) -> Result<(), String>;
        cancel_file_dialogs() -> Result<(), String>;
        hold_next_alert();
        hold_next_context_menu();
        forget_drawn_menu();
        respond_to_next_toolbar_overflow(item: Option<ToolbarItemId>);
        compose_in_toolbar_search(window: WindowId, item: ToolbarItemId, text: &str) -> Result<(), String>;
        end_toolbar_composition(window: WindowId, item: ToolbarItemId, committed: Option<&str>, before: &str) -> Result<(), String>;
        type_in_toolbar_search(window: WindowId, item: ToolbarItemId, text: &str) -> Result<(), String>;
        respond_to_next_status_menu(path: Option<&[&str]>);
        click_status_item_with(id: StatusItemId, button: PointerButton) -> Result<(), String>;
        hold_timers(held: bool);
        quit_request() -> bool;
        use_system_clipboard();
        intercept_open_url() -> Result<(), String>;
        apply_mutations(batch: Vec<Mutation>) -> Result<(), String>;
    }
}

impl Win32TestDriver {
    /// See [`ShellDriver::url_handler`].
    pub fn url_handler(url: &str) -> Option<String> {
        ShellDriver::url_handler(url)
    }
}

/// For this crate's tests.
#[cfg(test)]
impl Win32TestDriver {
    pub(super) fn leave_unarmed_dialogs_open(&mut self) {
        self.shell.leave_unarmed_dialogs_open();
    }

    pub(super) fn mouse_at(
        &mut self,
        root: HWND,
        screen: windows::Win32::Foundation::POINT,
        msg: u32,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        self.shell.mouse_at(root, screen, msg, modifiers)
    }

    pub(super) fn click_slot(
        &mut self,
        window: WindowId,
        slot: crate::command_bar_logic::Slot,
    ) -> Result<(), String> {
        self.shell.click_slot(window, slot)
    }

    pub(super) fn focus_search(
        &mut self,
        window: WindowId,
        item: ToolbarItemId,
    ) -> Result<HWND, String> {
        self.shell.focus_search(window, item)
    }
}
