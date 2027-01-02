//! The WinUI content: [`WinUiTestDriver`] as a scenario driver. The window is
//! the same shell's as Win32's ([`super::windows`]); what is in it is XAML's.

use super::hooks::{hooked_methods, refuse_unified, DriverHooks};
use super::windows::{page_input, page_readbacks, print, MenuWatch};
use crate::driver::{TestDriverExt, WindowReadback};
use crate::scenario::{AlertResponse, Input, WindowAction};
use aluminium_core::inspect::{AlertResponse as Answer, BackendTestDriver, NativeAction};
use aluminium_core::inspect::{PointerPress, WidgetSnapshot};
use aluminium_core::inspect::{PresentedFrame, TableRowSnapshot, TableSelectionSnapshot};
use aluminium_core::{
    App, HeuristicMeasurer, Modifiers, NativeParent, Platform, WidgetId, WindowId,
};
use aluminium_winui::WinUiTestDriver;
use std::time::{Duration, Instant};

impl DriverHooks for WinUiTestDriver {
    fn unified_input(&mut self, input: &Input) -> Result<(), String> {
        // By the trait: the driver's own methods have some of these names.
        let driver: &mut dyn BackendTestDriver = self;
        let one_click = |press: &crate::scenario::PointerPress| match press.click_count {
            0 | 1 => Ok(PointerPress::new(press.button).modifiers(press.modifiers)),
            _ => Err("Windows counts the clicks itself: press again".to_string()),
        };
        match input {
            Input::ChooseMenuItem { window, path } => {
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                driver.choose_menu_item(*window, &path)
            }
            Input::RespondToNextContextMenu(response) => {
                driver.respond_to_next_context_menu(response.clone())
            }
            Input::HoldNextContextMenu => {
                self.hold_next_context_menu();
                Ok(())
            }
            Input::RespondToNextAlert(response) => driver.respond_to_next_alert(match response {
                AlertResponse::Hold => {
                    self.hold_next_alert();
                    return Ok(());
                }
                AlertResponse::Button(index) => Answer::Button(*index),
                AlertResponse::Key(key) => Answer::Key(*key),
                AlertResponse::Dismiss => Answer::Dismiss,
            }),
            Input::PointerDown {
                window,
                x,
                y,
                press,
            } => driver.pointer_down(*window, *x, *y, one_click(press)?),
            Input::PointerMove {
                window,
                x,
                y,
                modifiers,
            } => driver.pointer_move(*window, *x, *y, *modifiers),
            Input::PointerUp {
                window,
                x,
                y,
                press,
            } => driver.pointer_up(*window, *x, *y, one_click(press)?),
            Input::PointerCancel { window } => driver.pointer_cancel(*window),
            Input::SimulateEnvironment(environment) => {
                driver.simulate_environment(Some(*environment))
            }
            Input::SecondaryClick { id, x, y } => driver.secondary_click(*id, *x, *y),
            Input::WebNavigate { id, .. }
            | Input::WebSetPageTitle { id, .. }
            | Input::WebPostFromPage { id, .. } => page_input!(self, input, *id),
            other => super::hooks::by_name!(self, other)
                .or_else(|| super::hooks::forward_phase_d(self, other))
                .unwrap_or_else(|| refuse_unified(other)),
        }
    }
}

pub struct NativeDriver {
    pub driver: WinUiTestDriver,
    menu_watch: Option<MenuWatch>,
}

/// Start `app` with the headless text measurer, so that its frames are the
/// reference's. `ControlStyle::Auto` is what an app gets: WinUI's own controls
/// wherever there is one.
///
/// # Errors
///
/// The message of the backend, which refuses an app that asks for what it has
/// not got yet.
pub fn launch(app: App) -> Result<NativeDriver, String> {
    // As the reference has it for this platform.
    let measurer = HeuristicMeasurer::for_platform(Platform::current());
    let started = WinUiTestDriver::with_measurer(app, measurer);
    let mut driver = started.map_err(|e| e.to_string())?;
    super::start_light!(driver);
    let mut native = NativeDriver {
        driver,
        menu_watch: None,
    };
    native.pump(super::STARTUP);
    Ok(native)
}

impl NativeDriver {
    /// The windows are where the pointer can reach all of them.
    fn keep_on_screen(&mut self) {
        for window in self.driver.windows() {
            self.driver.keep_in_work_area(window);
        }
    }
}

impl BackendTestDriver for NativeDriver {
    fn pump(&mut self, max: Duration) {
        self.driver.pump(max);
        self.keep_on_screen();
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        self.driver.snapshot(id)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        self.driver.perform(id, action);
        self.keep_on_screen();
    }
    fn clipboard_text(&self) -> Result<Option<String>, String> {
        self.driver.clipboard_text()
    }
    fn cells(&self, id: WidgetId) -> Result<aluminium_core::inspect::CellsSnapshot, String> {
        self.driver.cells(id)
    }
    fn cell_text(&self, id: WidgetId) -> Result<String, String> {
        self.driver.cell_text(id)
    }
    fn table_rows(&self, id: WidgetId) -> Result<Vec<TableRowSnapshot>, String> {
        self.driver.table_rows(id)
    }
    fn table_selection(&self, id: WidgetId) -> Result<TableSelectionSnapshot, String> {
        self.driver.table_selection(id)
    }
    fn table_rows_in_view(&self, id: WidgetId) -> Result<Vec<u32>, String> {
        self.driver.table_rows_in_view(id)
    }
    fn scroll_table(&mut self, id: WidgetId, top: u32) -> Result<(), String> {
        self.driver.scroll_table(id, top)
    }
    fn click_table_row(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        self.driver.click_table_row(id, index, modifiers)
    }
    fn press_table_row(&mut self, id: WidgetId, index: u32) -> Result<(), String> {
        self.driver.press_table_row(id, index)
    }
    fn presented(&mut self, id: WidgetId) -> Result<Vec<PresentedFrame>, String> {
        self.driver.presented(id)
    }
}

impl TestDriverExt for NativeDriver {
    fn try_perform(&mut self, id: WidgetId, action: NativeAction) -> Result<(), String> {
        let done = self.driver.try_perform(id, action);
        self.keep_on_screen();
        done
    }

    fn wheel(&mut self, window: WindowId, at: (f32, f32), notches: i32) -> Result<(), String> {
        self.driver.wheel(window, at, notches)
    }

    fn alert_titles(&self, window: WindowId) -> Option<Vec<String>> {
        Some(self.driver.alert_titles(window))
    }

    fn context_menu_items(&self, window: WindowId) -> Option<Option<Vec<String>>> {
        Some(self.driver.held_context_menu_items(window))
    }

    fn watch_context_menus(&mut self) -> Result<(), String> {
        self.driver.forget_drawn_menu();
        self.menu_watch = Some(MenuWatch::start());
        Ok(())
    }

    fn opened_context_menu(&mut self) -> Result<Option<Vec<String>>, String> {
        Ok(self.menu_watch.as_ref().and_then(|watch| {
            let native = watch.read();
            native.or_else(|| self.driver.last_drawn_menu_items())
        }))
    }

    fn installed_metrics(&self) -> Option<std::rc::Rc<dyn aluminium_core::PlatformMetrics>> {
        Some(self.driver.core().metrics())
    }

    fn scrolled_into_view(&self, id: WidgetId) -> Option<bool> {
        self.driver.scrolled_into_view(id)
    }

    /// As XAML places it (`TransformToVisual`), scrolled and all.
    fn window_frame(&self, id: WidgetId) -> Option<Result<aluminium_core::Rect, String>> {
        let frame = self.driver.window_frame(id);
        Some(frame.ok_or_else(|| format!("{id} is not in XAML's tree")))
    }

    page_readbacks!();

    fn window_insets(&self, window: WindowId) -> Option<aluminium_core::WindowInsets> {
        self.driver.reported_window_insets(window)
    }

    fn opened_urls(&self) -> Result<Vec<String>, String> {
        Ok(self.driver.opened_urls())
    }

    fn capabilities(&self) -> Option<aluminium_core::Capabilities> {
        Some(self.driver.core().capabilities())
    }

    fn core_order(&self) -> Option<crate::driver::CoreOrder> {
        Some(self.driver.core().document_order())
    }

    /// Every widget where XAML has it.
    fn native_tree(&self, windows: &[WindowId]) -> Option<Vec<(WidgetId, Option<NativeParent>)>> {
        let all = windows.iter().flat_map(|window| self.driver.tree(*window));
        Some(all.map(|(id, parent)| (id, Some(parent))).collect())
    }

    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        let done = match action {
            WindowAction::Resize { width, height } => {
                self.driver.resize_window(window, *width, *height)
            }
            WindowAction::RequestClose => self.driver.request_window_close(window),
        };
        if let Err(why) = done {
            eprintln!("testkit: {action:?} of window {}: {why}", window.0);
        }
    }

    fn window_content_limit(&self, window: WindowId) -> Option<(f32, f32)> {
        self.driver.window_content_limit(window)
    }

    fn window(&self, window: WindowId) -> WindowReadback {
        let shown = self.driver.window_snapshot(window);
        let (title, width, height, open) = shown.map_or((String::new(), 0.0, 0.0, false), |s| {
            (s.title, s.width, s.height, s.open)
        });
        WindowReadback::Native {
            title,
            width,
            height,
            open,
        }
    }

    fn advance(&mut self, ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms);
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            self.driver.pump(left);
        }
    }

    fn capture(&mut self, window: WindowId) -> Result<crate::visual::Image, String> {
        let hwnd = self.driver.window_hwnd(window);
        let hwnd = hwnd.ok_or_else(|| format!("no window {}", window.0))?;
        let scale = self.driver.window_scale(window);
        let print = || print(hwnd, scale);
        crate::visual::capture::driver_first(&self.driver, window, scale, "PrintWindow", print)
    }

    hooked_methods!(driver);
}
