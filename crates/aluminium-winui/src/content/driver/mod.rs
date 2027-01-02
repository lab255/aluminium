//! [`WinUiTestDriver`]: a session of this content, driven for tests, in the
//! way `Win32TestDriver` drives the common controls.
//!
//! The shell's half is [`ShellDriver`], lent (`lent`). Here is what is inside
//! the windows: XAML is asked what it shows (`read`, `a11y`), and its controls
//! are worked as a user or assistive technology does:
//!
//! * `act`: the actions on a widget. Most go through its automation peer, the
//!   same that other programs get, so they are refused where the user could
//!   not do them either: a widget that is disabled, hidden or behind a dialog.
//! * `table`: what a table holds, and its rows by the pointer.
//! * `input`: the pointer and the wheel are the system's own input. XAML takes
//!   no messages that only look like the mouse's.
//! * The pages of web views (`web_navigate` and the like) are asked and worked
//!   by script, by the same methods as the other driver's.
//! * `text`: an input method in this process, by the Text Services Framework.
//!
//! Keys are messages to the window with the focus, as in the other driver.

mod a11y;
mod act;
mod input;
mod lent;
mod read;
mod table;
mod text;

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{
    AlertResponse, BackendTestDriver, CellsSnapshot, DriverResult, NativeAction, PointerPress,
    PresentedFrame, TableRowSnapshot, TableSelectionSnapshot, WidgetSnapshot, WindowCapture,
    WindowSnapshot,
};
use aluminium_core::protocol::{
    AccessibilityAction, Appearance, Environment, Event, Key, Modifiers, PointerButton, Rect,
    StatusItemId, TextMeasurer, ToolbarItemId, WidgetId, WindowId,
};
use aluminium_core::{AluError, App, UiCore};
use aluminium_windows::line::{Content, Measuring, ShellDriver};
use aluminium_windows::web_view;
use windows_core::Interface;

use super::widgets::{self, Widget};
use super::WinUiContent;
use crate::bindings::{ITextProvider, IUIElement, PatternInterface};
use crate::xaml::text::Metrics;
use crate::WinUiBackend;

/// How long an input pumps at most to be delivered. It ends when the queue is
/// empty.
const SETTLE: Duration = Duration::from_millis(100);

/// How long a pump goes on at most, past its time, for what waits to be told.
const TELLS: Duration = Duration::from_secs(2);

/// Drives the WinUI content for tests. Like the backend it stays on its thread.
pub struct WinUiTestDriver {
    // In the order they end: what an input method holds, the content, the
    // session, and WinUI after all of them.
    drafts: HashMap<WidgetId, text::Composing>,
    method: Option<text::Method>,
    content: Rc<WinUiContent>,
    pointer: input::Pointer,
    shell: ShellDriver,
    _backend: WinUiBackend,
}

aluminium_windows::drives_pages!(WinUiTestDriver, pages);

impl WinUiTestDriver {
    fn pages(&self) -> &Rc<WinUiContent> {
        &self.content
    }

    /// Start `app` and show its windows, measuring text as an app's own run
    /// does.
    pub fn new(app: App) -> Result<Self, AluError> {
        Self::start(UiCore::new(app), Measuring::Platform)
    }

    /// The same, but measure text with `measurer`, as the core of a headless
    /// reference does. The controls' sizes stay WinUI's: none of them gets
    /// smaller than its style allows.
    pub fn with_measurer(
        app: App,
        measurer: impl TextMeasurer + 'static,
    ) -> Result<Self, AluError> {
        let core = UiCore::new(app);
        core.set_measurer(measurer);
        core.set_metrics(Metrics);
        Self::start(core, Measuring::Given)
    }

    fn start(core: UiCore, measuring: Measuring) -> Result<Self, AluError> {
        let backend = WinUiBackend::prepare()?;
        let mut content = None;
        let make = |shell, measuring| -> Result<Rc<dyn Content>, AluError> {
            let made = WinUiContent::make(shell, measuring)?;
            content = Some(made.clone());
            Ok(made)
        };
        let shell = ShellDriver::start(core, make, measuring)?;
        let content = content.expect("the session made its content");
        // None has its page yet: that takes the message loop.
        web_view::log_received(&content);
        let mut driver = WinUiTestDriver {
            drafts: HashMap::new(),
            method: None,
            content,
            pointer: input::Pointer::default(),
            shell,
            _backend: backend,
        };
        // A pointer that a run before left over the window hovers in it.
        driver.park_pointer().map_err(AluError::Backend)?;
        Ok(driver)
    }

    /// What the core was told since the last call, oldest first.
    pub fn take_events(&mut self) -> Vec<Event> {
        self.shell.take_events()
    }

    /// The widgets there are, in the order of their numbers.
    pub fn widgets(&self) -> Vec<WidgetId> {
        let widgets = self.content.widgets.borrow();
        let mut ids: Vec<_> = widgets.keys().map(|id| WidgetId(*id)).collect();
        ids.sort();
        ids
    }

    /// The window widget `id` is in.
    pub fn window_of(&self, id: WidgetId) -> Option<WindowId> {
        self.content.widget(id).map(|widget| widget.window)
    }

    /// The surface that shows its focus ring.
    pub fn focus_ring(&self) -> Option<WidgetId> {
        self.content.ring.borrow().shows()
    }

    /// Where widget `id` is in the content of its window.
    pub fn in_window(&self, id: WidgetId) -> Option<Rect> {
        let widget = self.content.widget(id)?;
        Some(widgets::in_window(&self.content, &widget))
    }

    fn widget(&self, id: WidgetId) -> Result<Rc<Widget>, String> {
        let widget = self.content.widget(id);
        widget.ok_or_else(|| format!("no widget {id}"))
    }

    /// Press `key` with `modifiers` held: for what has the focus if `window`
    /// has it, else for the window.
    pub fn key_press(
        &mut self,
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let focused = self.focused().and_then(|id| self.content.widget(id));
        let composing = focused.is_some_and(|widget| widget.control.is_composing());
        self.shell.key_press(window, key, modifiers, composing)
    }

    fn lay_out(&self) {
        for window in self.shell.windows() {
            let window = self.content.window(window);
            let all = window.and_then(|window| window.list().ok()?.cast::<IUIElement>().ok());
            // One that is being taken down has nothing to tell.
            let _ = all.map(|all| all.UpdateLayout());
        }
    }

    fn settle(&mut self) {
        self.shell.pump(SETTLE);
    }
}

fn not_a_grid(id: WidgetId) -> String {
    format!("{id} is not a cell grid of WinUI's")
}

/// An error of XAML's in the words of a driver's.
fn said(error: windows_core::Error) -> String {
    error.to_string()
}

impl BackendTestDriver for WinUiTestDriver {
    fn pump(&mut self, max: Duration) {
        self.shell.pump(max);
        // XAML tells of some changes with its next layout only, which reading a
        // frame would be.
        let end = Instant::now() + TELLS;
        loop {
            self.lay_out();
            if !self.shell.has_untold() || Instant::now() >= end {
                break;
            }
            self.shell.pump(Duration::from_millis(10));
        }
    }

    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        self.read(id)
    }

    /// As [`try_perform`](Self::try_perform), which says why not. Here a line
    /// on stderr does, as nobody is told otherwise.
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        if let Err(why) = self.try_perform(id, action) {
            eprintln!("testkit: {why}");
        }
    }

    fn window_snapshot(&self, window: WindowId) -> Option<WindowSnapshot> {
        self.shell.window_snapshot(window)
    }

    fn resize_window(&mut self, window: WindowId, width: f32, height: f32) -> DriverResult {
        self.shell.resize_window(window, width, height)
    }

    fn request_window_close(&mut self, window: WindowId) -> DriverResult {
        self.shell.request_window_close(window)
    }

    fn capture(&self, window: WindowId) -> Option<WindowCapture> {
        self.shell.capture(window)
    }

    fn send_key(&mut self, window: WindowId, key: Key, modifiers: Modifiers) -> DriverResult {
        self.key_press(window, key, modifiers)
    }

    fn perform_accessibility(&mut self, id: WidgetId, action: AccessibilityAction) -> DriverResult {
        self.ask(id, action)?;
        self.settle();
        Ok(())
    }

    fn ime_compose(&mut self, id: WidgetId, text: &str) -> DriverResult {
        self.compose_text(id, text)
    }

    fn ime_commit(&mut self, id: WidgetId, text: &str) -> DriverResult {
        self.commit_composition(id, text)
    }

    fn ime_cancel(&mut self, id: WidgetId) -> DriverResult {
        self.cancel_composition(id)
    }

    /// Windows counts the clicks, as for the other driver.
    fn pointer_down(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    ) -> DriverResult {
        self.press_pointer(window, (x, y), press.button, press.modifiers)
    }

    fn pointer_move(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    ) -> DriverResult {
        self.move_pointer(window, (x, y), modifiers)
    }

    fn pointer_up(
        &mut self,
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    ) -> DriverResult {
        self.release_pointer(window, (x, y), press.button, press.modifiers)
    }

    fn pointer_cancel(&mut self, window: WindowId) -> DriverResult {
        self.take_pointer(window)
    }

    fn secondary_click(&mut self, id: WidgetId, x: f32, y: f32) -> DriverResult {
        let (window, at) = self.in_its_window(id, (x, y))?;
        let button = PointerButton::Secondary;
        self.press_pointer(window, at, button, Modifiers::NONE)?;
        self.release_pointer(window, at, button, Modifiers::NONE)
    }

    fn choose_menu_item(&mut self, window: WindowId, path: &[&str]) -> DriverResult {
        self.shell.choose_menu_item(window, path)
    }

    fn respond_to_next_context_menu(&mut self, path: Option<Vec<String>>) -> DriverResult {
        let path = path.as_ref();
        let path: Option<Vec<&str>> = path.map(|p| p.iter().map(String::as_str).collect());
        self.shell.respond_to_next_context_menu(path.as_deref());
        Ok(())
    }

    fn respond_to_next_alert(&mut self, response: AlertResponse) -> DriverResult {
        self.shell.answer_next_alert(response)
    }

    fn respond_to_next_file_panel(
        &mut self,
        paths: Option<Vec<std::path::PathBuf>>,
    ) -> DriverResult {
        self.shell.respond_to_next_file_dialog(paths)
    }

    fn simulate_backing_scale(&mut self, window: WindowId, scale: f32) -> DriverResult {
        self.shell.simulate_scale(window, scale)
    }

    fn simulate_appearance(&mut self, appearance: Option<Appearance>) -> DriverResult {
        self.shell.simulate_system_appearance(appearance)
    }

    fn simulate_environment(&mut self, environment: Option<Environment>) -> DriverResult {
        self.shell.simulate_environment(environment);
        Ok(())
    }

    fn click_status_item(&mut self, id: StatusItemId, button: PointerButton) -> DriverResult {
        self.shell.click_status_item_with(id, button)
    }

    fn click_toolbar_item(&mut self, window: WindowId, item: ToolbarItemId) -> DriverResult {
        self.shell.click_toolbar_item(window, item)
    }

    fn simulate_quit_request(&mut self) -> DriverResult<bool> {
        Ok(self.shell.quit_request())
    }

    fn clipboard_text(&self) -> DriverResult<Option<String>> {
        self.shell.read_clipboard()
    }

    fn accessibility_tree(&self) -> DriverResult<String> {
        self.a11y_tree()
    }

    fn cells(&self, id: WidgetId) -> DriverResult<CellsSnapshot> {
        let widget = self.widget(id)?;
        let grid = widget.control.as_cells();
        Ok(grid.ok_or_else(|| not_a_grid(id))?.snapshot())
    }

    /// What another program is told that shows.
    fn cell_text(&self, id: WidgetId) -> DriverResult<String> {
        let widget = self.widget(id)?;
        widget.control.as_cells().ok_or_else(|| not_a_grid(id))?;
        let read = || {
            let peer = act::peer(&widget.element)?;
            let Some(text) = act::pattern::<ITextProvider>(&peer, PatternInterface::Text) else {
                return Ok(None);
            };
            let mut all = String::new();
            for range in text.GetVisibleRanges()?.iter().flatten() {
                all += &range.GetText(-1)?;
            }
            Ok(Some(all.trim_end_matches('\n').to_string()))
        };
        read()
            .map_err(said)?
            .ok_or_else(|| "its peer has no text".into())
    }

    fn table_rows(&self, id: WidgetId) -> DriverResult<Vec<TableRowSnapshot>> {
        self.rows_of(id)
    }

    fn table_selection(&self, id: WidgetId) -> DriverResult<TableSelectionSnapshot> {
        self.selection_of(id)
    }

    fn table_rows_in_view(&self, id: WidgetId) -> DriverResult<Vec<u32>> {
        self.in_view_of(id)
    }

    fn scroll_table(&mut self, id: WidgetId, top: u32) -> DriverResult {
        self.scroll_to_row(id, top)
    }

    fn click_table_row(&mut self, id: WidgetId, index: u32, modifiers: Modifiers) -> DriverResult {
        self.click_row(id, index, modifiers)
    }

    fn press_table_row(&mut self, id: WidgetId, index: u32) -> DriverResult {
        self.press_row(id, index)
    }

    /// Of a table. A cell grid counts no frames.
    fn presented(&mut self, id: WidgetId) -> DriverResult<Vec<PresentedFrame>> {
        self.frames_of(id)
    }

    fn adjust_accessibility(&mut self, id: WidgetId, value: f64) -> DriverResult {
        self.set_range(id, value)?;
        self.settle();
        Ok(())
    }
}
