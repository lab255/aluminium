//! UI Automation for the command bar (`command_bar.rs`): a ToolBar whose
//! items are its virtual children.

use std::rc::Rc;

use aluminium_core::protocol::{ToolbarItemId, WindowId};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};

use super::state::Shared;

/// `WM_GETOBJECT` for the bar window `hwnd`.
pub(super) fn get_object(
    _shared: &Rc<Shared>,
    _hwnd: HWND,
    _wparam: WPARAM,
    _lparam: LPARAM,
) -> Option<LRESULT> {
    None
}

/// The bar's items or layout changed.
pub(super) fn structure_changed(_shared: &Rc<Shared>, _window: WindowId) {}

/// Item `item`'s enabled or checked state changed.
pub(super) fn state_changed(_shared: &Rc<Shared>, _window: WindowId, _item: ToolbarItemId) {}

/// The bar's focused item changed.
pub(super) fn focus_changed(_shared: &Rc<Shared>, _window: WindowId) {}

/// The overflow menu opened or closed.
pub(super) fn overflow_changed(_shared: &Rc<Shared>, _window: WindowId, _open: bool) {}
