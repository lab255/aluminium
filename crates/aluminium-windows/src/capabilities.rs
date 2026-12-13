//! The Win32 backend's capabilities, as data: available on every host so
//! the headless reference can resolve what a Windows run would do (WS-7D).

use aluminium_core::Capabilities;

/// What the Win32 backend supports beyond the base protocol. `alerts` and
/// `surface_opacity` depend on the executable: task dialogs need comctl32
/// 6.0 and layered child windows a Windows 8 manifest.
pub(crate) fn declared(alerts: bool, surface_opacity: bool) -> Capabilities {
    let mut c = Capabilities::default();
    c.sibling_order = true;
    c.hidden = true;
    c.accessibility = true;
    c.focus = true;
    c.key_events = true;
    c.key_equivalents = true;
    c.button_roles = true;
    c.tooltips = true;
    c.text_truncation = true;
    c.ime_composition = true;
    c.window_scale = true;
    c.surface_pointer = true;
    c.window_appearance_reports = true;
    c.window_appearance_override = true;
    c.system_colors = true;
    c.file_dialogs = true;
    c.timers = true;
    c.menu_bar = true;
    c.context_menus = true;
    // Task dialogs need comctl32 6.0, which the session activates first.
    c.alerts = alerts;
    // Alerts and file dialogs are owned by their window (a sheet, in the
    // contract's terms); `Modal` alerts also disable the app's other
    // windows.
    c.sheets = true;
    c.pointer_events = true;
    c.cursors = true;
    c.environment = true;
    c.file_dialog_multiple = true;
    c.file_dialog_directories = true;
    c.surface_corner_radii = true;
    c.surface_shadow = true;
    c.shapes = true;
    c.transactions = true;
    // Layered child windows need the executable to declare Windows 8.
    c.surface_opacity = surface_opacity;
    // WS-5 Phase D: a custom title band for `FullSizeContent` windows,
    // reporting its insets (`chrome.rs`).
    c.window_styles = true;
    c.window_insets = true;
    // Numeric weights on the UI face (Segoe UI Variable's named instances)
    // and line height, painted by `label_paint` (`text.rs` measures the
    // same lines).
    c.font_weights = true;
    c.line_height = true;
    // Return and Escape reach a role surface before any button
    // (`keyboard.rs`), skipping a disabled one.
    c.surface_button_roles = true;
    c.modal_surfaces = true;
    // Off, so the core composes them: Win32 has no native toolbar or
    // navigation pane worth using (DESIGN_REVIEW WS-5 Phase D), and the
    // Appliance kinds (web view, log view, status items, clipboard, URLs)
    // come in wave 4b (WS-5E).
    c.toolbars = false;
    c.web_view = false;
    c.log_view = false;
    c.status_items = false;
    c.clipboard_write = false;
    c.open_url = false;
    c
}
