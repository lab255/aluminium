//! The Win32 backend's capabilities, as data: available on every host so
//! the headless reference can resolve what a Windows run would do (WS-7D).

use aluminium_core::Capabilities;

/// What the Win32 backend supports beyond the base protocol: the shell's and
/// the widgets'. `alerts` and `surface_opacity` depend on the executable: task
/// dialogs need comctl32 6.0 and layered child windows a Windows 8 manifest.
/// `web_view` depends on the system: the Evergreen WebView2 runtime must be
/// installed (it is part of Windows 11; nothing is bundled).
pub(crate) fn declared(alerts: bool, surface_opacity: bool, web_view: bool) -> Capabilities {
    with_widgets(of_the_shell(alerts), surface_opacity, web_view)
}

/// What the windows and what is around their content can do.
pub(crate) fn of_the_shell(alerts: bool) -> Capabilities {
    let mut c = Capabilities::default();
    c.window_scale = true;
    c.window_appearance_reports = true;
    c.window_appearance_override = true;
    c.file_dialogs = true;
    c.timers = true;
    c.menu_bar = true;
    c.context_menus = true;
    c.drawn_menus = true;
    // Task dialogs need comctl32 6.0, which the session activates first.
    c.alerts = alerts;
    // Alerts and file dialogs are owned by their window (a sheet, in the
    // contract's terms); `Modal` alerts also disable the app's other
    // windows.
    c.sheets = true;
    c.environment = true;
    c.file_dialog_multiple = true;
    c.file_dialog_directories = true;
    // WS-5 Phase D: a custom title band for `FullSizeContent` windows,
    // reporting its insets (`chrome.rs`).
    c.window_styles = true;
    c.window_insets = true;
    // The toolbar is drawn as a Fluent command bar (`command_bar.rs`,
    // phase 5b-6), with a two-way search field.
    c.toolbars = true;
    c.toolbar_search_control = true;
    // The Appliance services (WS-5 Phase E): tray icons (`tray.rs`), the
    // clipboard, `ShellExecuteW` and an owned window for the accessory policy
    // (`services.rs`), and the platform's quit requests as `QuitRequested`
    // (`lifecycle.rs`).
    c.status_items = true;
    c.clipboard_write = true;
    c.open_url = true;
    c.activation_policy = true;
    c.quit_requests = true;
    // `SetForegroundWindow`, within what Windows allows the app.
    c.window_focus = true;
    // An alert with no owner, over every window of the app.
    c.windowless_alerts = alerts;
    // `CreateWindow`'s activation, within what Windows allows the app.
    c.window_activation = true;
    // Off: windows open at their `size`, placed by Windows; no frame is
    // saved (the contract's "Window frames").
    c.window_frame_autosave = false;
    // Off: Windows has no Dock icon to click, and a second launch is a
    // second process the backend does not hand over to the first.
    c.reopen = false;
    // Phase 5b-5: `CreateWindow`'s controls (style bits, the system menu's
    // Close and the `WM_SYSCOMMAND`s refused; `dispatch.rs`, `procs.rs`,
    // `chrome.rs`) and placement (`dispatch::place_window`).
    c.window_controls = true;
    c.window_placement = true;
    // The task dialog's verification checkbox (`alerts.rs`).
    c.alert_suppression = alerts;
    // Phase 5b-6: an alert with a window is drawn inside it, the default
    // on Windows (`drawn_alert.rs`); the task dialog stays for `Native`.
    c.in_window_alerts = alerts;
    // `SetStandardMenuBar` (`menus::set_standard`): Ctrl-Q and Ctrl-W.
    c.standard_menu_bar = true;
    c
}

/// `c`, and what the widgets can do.
pub(crate) fn with_widgets(
    mut c: Capabilities,
    surface_opacity: bool,
    web_view: bool,
) -> Capabilities {
    c.sibling_order = true;
    c.hidden = true;
    c.accessibility = true;
    c.accessibility_range = true;
    c.accessibility_actions = true;
    c.focus = true;
    c.key_events = true;
    c.key_equivalents = true;
    c.button_roles = true;
    // A real `BUTTON` drawn in each `ButtonStyle` (`win32/button.rs`).
    // `control_sizes` stays off, so `ControlStyle::Auto` keeps its themed
    // controls.
    c.button_styles = true;
    c.tooltips = true;
    c.text_truncation = true;
    c.ime_composition = true;
    c.surface_pointer = true;
    c.system_colors = true;
    c.pointer_events = true;
    c.cursors = true;
    c.surface_corner_radii = true;
    c.surface_shadow = true;
    c.shapes = true;
    c.shape_gradients = true;
    c.transactions = true;
    // Layered child windows need the executable to declare Windows 8.
    c.surface_opacity = surface_opacity;
    // Numeric weights on the UI face (Segoe UI Variable's named instances)
    // and line height, painted by `label_paint` (`text.rs` measures the
    // same lines).
    c.font_weights = true;
    c.line_height = true;
    // Return and Escape reach a role surface before any button
    // (`keyboard.rs`), skipping a disabled one.
    c.surface_button_roles = true;
    // A clickable surface's shortcut clicks it in keyboard dispatch step 3
    // (`keyboard.rs`), and a themed control's state (enabled, checked,
    // value and range, items and selection) reaches UI Automation as its
    // native twin's does (`a11y.rs`, `uia_provider.rs`).
    c.surface_key_equivalents = true;
    c.surface_accessibility_state = true;
    c.modal_surfaces = true;
    // `Prop::Borderless`: an EDIT created without `WS_BORDER` (`widgets.rs`).
    c.borderless_text = true;
    // The Appliance kinds (WS-5 Phase E): WebView2 when the runtime is
    // there (`web_view.rs`), a read-only EDIT log (`log_view.rs`).
    c.web_view = web_view;
    c.log_view = true;
    // `WebViewLoadFailed`, `MaxRestarts` and `ReloadWebView` (`web_view.rs`).
    c.web_view_failures = web_view;
    c.web_view_keys = web_view;
    // `Prop::Step` on a trackbar (`procs::stepped_slider`).
    c.slider_step = true;
    // Phase 5d-1: SF Symbol names drawn from the core's icon paths
    // (`images::symbol_icon`); an unmapped name draws nothing, as on
    // macOS.
    c.symbol_images = true;
    // Phase 5d-1: the drawn overlay bar (`overlay_scroll.rs`) and the
    // classic WS_VSCROLL bar in its gutter. A text area's is fixed when it
    // is created: an EDIT reads WS_VSCROLL once.
    c.overlay_scroll_bars = true;
    c.classic_scroll_bars = true;
    c.text_area_scroll_bars_after_creation = false;
    // W6-F: the drawn table (`win32/table/`).
    c.tables = true;
    // W6-J: the drawn cell grid (`win32/cell_grid/`), and the core's
    // announcements as UI Automation notifications (`cell_grid/uia.rs`).
    c.cell_grid = true;
    c.announcements = true;
    c
}

#[cfg(test)]
mod tests {
    use super::declared;
    use aluminium_core::protocol::ScrollBars;

    /// Phase 5d-1: Win32 draws symbols, honours both scroll bar
    /// presentations, and says a text area's is fixed at creation.
    #[test]
    fn win32_declares_symbols_and_scroll_bar_presentations() {
        let c = declared(true, true, true);
        assert!(c.symbol_images);
        assert!(c.overlay_scroll_bars && c.classic_scroll_bars);
        assert!(!c.text_area_scroll_bars_after_creation);
        for bars in [ScrollBars::Auto, ScrollBars::Overlay, ScrollBars::Classic] {
            assert!(c.honours_scroll_bars(bars), "{bars:?}");
        }
    }

    /// The drawn button has every `ButtonStyle`. Declaring them must not
    /// turn `ControlStyle::Auto` to native controls, which takes sizes too.
    #[test]
    fn win32_declares_button_styles_but_not_sizes() {
        let c = declared(true, true, true);
        assert!(c.button_styles && !c.control_sizes);
    }

    /// W6-F: Win32 shows `WidgetKind::Table` itself, so the core sends it
    /// tables and lists to draw rather than composing them from widgets.
    #[test]
    fn win32_declares_native_tables() {
        assert!(declared(true, true, true).tables);
    }

    /// W6-J: Win32 shows `WidgetKind::CellGrid` itself (not the core's
    /// read-only fallback) and reads announcements out through UI
    /// Automation.
    #[test]
    fn win32_declares_cell_grids_and_announcements() {
        let c = declared(true, true, true);
        assert!(c.cell_grid);
        assert!(c.announcements);
    }
}
