//! What of the shell's driver the test kit asks this one for, by name.
//!
//! Methods of its own, as `Win32TestDriver` has them: the test kit has a trait
//! that answers where a driver has no such method, and a trait of its comes
//! before what `Deref` leads to. The shell's pointer is not among them. It
//! sends messages, which XAML does not take for the mouse's (`input`).

use std::path::PathBuf;

use aluminium_core::protocol::{
    Appearance, PointerButton, StatusItemId, ToolbarItemId, WindowId, WindowInsets,
};
use aluminium_core::{AluError, UiCore};
use windows::Win32::Foundation::HWND;

use super::WinUiTestDriver;

/// Methods that ask (`&self`) and methods that act (`&mut self`).
macro_rules! lent {
    (
        ask { $($ask:ident($($a:ident: $at:ty),*) $(-> $ar:ty)?;)* }
        act { $($act:ident($($b:ident: $bt:ty),*) $(-> $br:ty)?;)* }
    ) => {
        impl WinUiTestDriver {
            $(
                #[doc = concat!("See `ShellDriver::", stringify!($ask), "`.")]
                pub fn $ask(&self, $($a: $at),*) $(-> $ar)? {
                    self.shell.$ask($($a),*)
                }
            )*
            $(
                #[doc = concat!("See `ShellDriver::", stringify!($act), "`.")]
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
        window_content_limit(window: WindowId) -> Option<(f32, f32)>;
        reported_window_insets(window: WindowId) -> Option<WindowInsets>;
        window_hwnd(window: WindowId) -> Option<HWND>;
        set_cues(hwnd: HWND, shown: bool);
        refusals() -> Vec<String>;
        window_scale(window: WindowId) -> f32;
        alert_titles(window: WindowId) -> Vec<String>;
        held_context_menu(window: WindowId) -> Option<HWND>;
        held_context_menu_items(window: WindowId) -> Option<Vec<String>>;
        last_drawn_menu_items() -> Option<Vec<String>>;
        timers_held() -> bool;
        opened_urls() -> Vec<String>;
    }
    act {
        take_error() -> Option<AluError>;
        respond_to_next_file_dialog(paths: Option<Vec<PathBuf>>) -> Result<(), String>;
        choose_menu_item(window: WindowId, path: &[&str]) -> Result<(), String>;
        respond_to_next_context_menu(path: Option<&[&str]>);
        respond_to_next_alert(button: Option<usize>);
        keep_in_work_area(window: WindowId);
        simulate_scale(window: WindowId, scale: f32) -> Result<(), String>;
        simulate_system_appearance(appearance: Option<Appearance>) -> Result<(), String>;
        hold_next_alert();
        hold_next_context_menu();
        forget_drawn_menu();
        type_in_toolbar_search(window: WindowId, item: ToolbarItemId, text: &str) -> Result<(), String>;
        click_status_item_with(id: StatusItemId, button: PointerButton) -> Result<(), String>;
        hold_timers(held: bool);
        intercept_open_url() -> Result<(), String>;
    }
}
