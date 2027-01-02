//! Win32: [`Win32TestDriver`] as a scenario driver. Window actions and
//! readbacks go through each window's top-level `HWND`, from
//! [`Win32TestDriver::window_hwnd`].

use super::hooks::{hooked_methods, refuse_unified, DriverHooks};
use crate::driver::{TestDriverExt, WindowReadback};
use crate::scenario::{AlertResponse, Input, WindowAction};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{App, HeuristicMeasurer, NativeParent, WidgetId, WindowId};
use aluminium_windows::Win32TestDriver;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsWindow, IsWindowVisible, PostMessageW, SendMessageW, SC_CLOSE,
    WM_CHANGEUISTATE, WM_QUERYUISTATE, WM_SYSCOMMAND,
};

/// The adapters from the test kit's inputs to the methods
/// `Win32TestDriver` has under other parameters (see [`super::hooks`]).
impl DriverHooks for Win32TestDriver {
    fn unified_input(&mut self, input: &Input) -> Result<(), String> {
        match input {
            Input::ChooseMenuItem { window, path } => {
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                self.choose_menu_item(*window, &path)
            }
            Input::RespondToNextContextMenu(response) => {
                let path: Option<Vec<&str>> = response
                    .as_ref()
                    .map(|p| p.iter().map(String::as_str).collect());
                self.respond_to_next_context_menu(path.as_deref());
                Ok(())
            }
            Input::HoldNextContextMenu => {
                self.hold_next_context_menu();
                Ok(())
            }
            Input::RespondToNextAlert(response) => {
                // Win32TestDriver answers Return and Escape typed into the
                // task dialog (WS-5D).
                use aluminium_core::inspect::AlertResponse as Core;
                if *response == AlertResponse::Hold {
                    self.hold_next_alert();
                    return Ok(());
                }
                BackendTestDriver::respond_to_next_alert(
                    self,
                    match response {
                        AlertResponse::Button(index) => Core::Button(*index),
                        AlertResponse::Key(key) => Core::Key(*key),
                        AlertResponse::Dismiss | AlertResponse::Hold => Core::Dismiss,
                    },
                )
            }
            Input::PointerDown {
                window,
                x,
                y,
                press,
            } => {
                if press.click_count > 1 {
                    return Err("Win32TestDriver::pointer_down has no click count".into());
                }
                self.pointer_down(*window, (*x, *y), press.button, press.modifiers)
            }
            Input::PointerMove {
                window,
                x,
                y,
                modifiers,
            } => self.pointer_move(*window, (*x, *y), *modifiers),
            Input::PointerUp {
                window,
                x,
                y,
                press,
            } => self.pointer_up(*window, (*x, *y), press.button, press.modifiers),
            // WS-5D: the window's own capture only (a drag in another
            // window goes on).
            Input::PointerCancel { window } => BackendTestDriver::pointer_cancel(self, *window),
            Input::SimulateEnvironment(environment) => {
                self.simulate_environment(Some(*environment));
                Ok(())
            }
            // WS-5D: Win32TestDriver implements WS-1D's unified method.
            Input::SecondaryClick { id, x, y } => {
                BackendTestDriver::secondary_click(self, *id, *x, *y)
            }
            Input::WebNavigate { id, .. }
            | Input::WebSetPageTitle { id, .. }
            | Input::WebPostFromPage { id, .. } => page_input!(self, input, *id),
            other => super::hooks::by_name!(self, other)
                .or_else(|| super::hooks::forward_phase_d(self, other))
                .unwrap_or_else(|| refuse_unified(other)),
        }
    }
}

/// A page event for web view `$id` of `$driver`, which has the methods of
/// `drives_pages!`.
///
/// Such an event runs script in the page, and WebView2 builds the page
/// asynchronously after the widget is created: wait for it to load (as the
/// backend's own web view tests do) before handing the event to the driver,
/// which refuses a web view with no page yet, and say so if it does not. That
/// takes at most the rules' own worst case, every start missing its deadlines,
/// then the load. It ends as soon as the page has loaded, or the view has given
/// up and said why. The `web-view` scenario usually takes 2 to 4 s on CI, all
/// told; the first WebView2 start on a fresh runner took 21 s once in eighteen.
///
/// A navigation then waits for its load to end at the new address or fail: a
/// name that never resolves can take the resolver's whole timeout. One that the
/// app refused ends it too: nothing loads.
macro_rules! page_input {
    ($driver:expr, $input:expr, $id:expr) => {{
        let (driver, input, id) = ($driver, $input, $id);
        let no_browser = driver.web_view_unavailable();
        if !no_browser {
            driver.wait_for_web_page(id, $crate::native::windows::WEB_PAGE_WAIT)?;
        }
        let failures = driver.web_view_failures_reported(id);
        let refused = driver.web_view_navigations_refused(id);
        $crate::native::hooks::by_name!(driver, input)
            .unwrap_or_else(|| $crate::native::hooks::refuse_unified(input))?;
        if let (Input::WebNavigate { url, .. }, false) = (input, no_browser) {
            let wait = $crate::native::windows::WEB_LOAD_WAIT;
            let ended = driver.pump_until(wait, |driver| {
                driver.web_view_failures_reported(id) != failures
                    || driver.web_view_navigations_refused(id) != refused
                    || (driver.web_view_url(id).as_deref() == Some(url.as_str())
                        && driver.web_view_idle(id))
            });
            if !ended {
                return Err(format!(
                    "the page in {id} neither loaded {url:?}, failed nor was refused in {} s",
                    wait.as_secs()
                ));
            }
        }
        Ok(())
    }};
}
pub(super) use page_input;

/// The methods of a `TestDriverExt` that read pages from `self.driver`.
macro_rules! page_readbacks {
    () => {
        /// The messages the page received.
        fn web_messages(&self, id: WidgetId) -> Option<Vec<String>> {
            self.driver.page_messages(id)
        }

        /// The failures the backend reported, waiting for a load to give up.
        fn web_failures(&mut self, id: WidgetId, at_least: u32, wait: Duration) -> Option<u32> {
            let driver = &mut self.driver;
            driver.pump_until(wait, |d| d.web_view_failures_reported(id) >= at_least);
            // A failure more than asked for arrives too.
            driver.pump(Duration::from_millis(200));
            Some(driver.web_view_failures_reported(id))
        }
    };
}
#[cfg(feature = "winui")]
pub(super) use page_readbacks;

/// How long a page event waits for its web view's first page.
pub(super) const WEB_PAGE_WAIT: Duration = Win32TestDriver::WEB_PAGE_WAIT;

/// How long a page navigation waits for its load to end or fail.
pub(super) const WEB_LOAD_WAIT: Duration = Duration::from_secs(20);

/// The Win32 driver, with window actions through the top-level `HWND`.
pub struct NativeDriver {
    pub driver: Win32TestDriver,
    /// Whether the app runs with `Auto` pinned to `Native` ([`pin_native`]),
    /// which the shadow then gets too; [`launch_production`] keeps `Auto`.
    pinned: bool,
    /// The environment [`steady_for_capture`] holds the app in, for the
    /// shadow.
    held: Option<aluminium_core::Environment>,
    /// The windows whose keyboard cues were given their first state
    /// ([`NativeDriver::pin_cues`]); the input decides from then on.
    pinned_cues: HashSet<isize>,
    /// Reads the next context menu off the screen
    /// ([`TestDriverExt::watch_context_menus`]).
    menu_watch: Option<MenuWatch>,
}

/// A thread that waits for a popup menu of this process and reads its
/// items. The menu runs a modal loop on the UI thread and is gone when that
/// returns, so only another thread can see it. It reads the open menu
/// itself (`MN_GETHMENU`), while the driver's own helper walks it with the
/// arrow keys.
pub(super) struct MenuWatch {
    items: Arc<Mutex<Option<Vec<String>>>>,
    stop: Arc<AtomicBool>,
}

impl MenuWatch {
    pub(super) fn start() -> Self {
        let watch = MenuWatch {
            items: Arc::default(),
            stop: Arc::default(),
        };
        let (items, stop) = (watch.items.clone(), watch.stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if let Some(read) = open_menu_items() {
                    *items.lock().unwrap() = Some(read);
                    return;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        watch
    }

    /// The items of the menu that has opened since.
    pub(super) fn read(&self) -> Option<Vec<String>> {
        self.items.lock().unwrap().clone()
    }
}

impl Drop for MenuWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// `MN_GETHMENU` (WinUser.h): a popup menu window's `HMENU`.
const MN_GETHMENU: u32 = 0x01E1;

/// The items of the popup menu this process shows (window class `#32768`):
/// separators left out, a submenu's title followed by ` ▸`. `None`: none is
/// open, or it closed while it was read.
fn open_menu_items() -> Option<Vec<String>> {
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetMenuItemCount, GetMenuState, GetMenuStringW, GetSubMenu,
        GetWindowThreadProcessId, IsMenu, SendMessageW, HMENU, MF_BYPOSITION, MF_SEPARATOR,
    };
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        // SAFETY: data is the Option passed below, alive for the call; the
        // rest are plain queries with valid buffers.
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == std::process::id() && IsWindowVisible(hwnd).as_bool() {
                let mut buf = [0u16; 16];
                let len = GetClassNameW(hwnd, &mut buf).max(0) as usize;
                if String::from_utf16_lossy(&buf[..len]) == "#32768" {
                    *(data.0 as *mut Option<HWND>) = Some(hwnd);
                    return false.into();
                }
            }
        }
        true.into()
    }
    let mut found: Option<HWND> = None;
    // SAFETY: the callback only reads window state; `found` outlives it.
    // Stopping at the menu makes EnumWindows report an error.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut found as *mut _ as isize)) };
    // SAFETY: a cross-thread query the menu loop answers (0 once the window
    // is gone), then menu queries, which fail on a menu destroyed meanwhile;
    // the last one tells.
    unsafe {
        let menu = HMENU(SendMessageW(found?, MN_GETHMENU, None, None).0 as *mut _);
        let count = GetMenuItemCount(Some(menu));
        if count <= 0 {
            return None;
        }
        let mut items = Vec::new();
        for i in 0..count as u32 {
            let submenu = !GetSubMenu(menu, i as i32).0.is_null();
            // A submenu's state has its item count in the high bytes.
            if !submenu && GetMenuState(menu, i, MF_BYPOSITION) & MF_SEPARATOR.0 != 0 {
                continue;
            }
            let mut buf = [0u16; 256];
            let len = GetMenuStringW(menu, i, Some(&mut buf), MF_BYPOSITION).max(0) as usize;
            let label = String::from_utf16_lossy(&buf[..len]);
            // The label is the title, with `&` doubled, then the shortcut
            // after a tab.
            let title = label.split('\t').next().unwrap_or("").replace("&&", "&");
            items.push(format!("{title}{}", if submenu { " ▸" } else { "" }));
        }
        IsMenu(menu).as_bool().then_some(items)
    }
}

/// Which controls [`launch_with_metrics`] gives an app that does not say
/// (`ControlStyle::Auto`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Controls {
    /// What an app gets on Windows: drawn ones
    /// (`controls::AUTO_RESOLVES_THEMED`).
    Auto,
    /// The common controls.
    Native,
}

/// Start `app` on Win32 as an app runs there, with the platform's metrics, and
/// with the headless text measurer, so that a headless reference on the same
/// metrics has the same frames: what the conformance scenarios run on, once for
/// each of `controls`.
pub fn launch_with_metrics(app: App, controls: Controls) -> Result<NativeDriver, String> {
    let pinned = controls == Controls::Native;
    let app = if pinned { pin_native(app) } else { app };
    let measurer = HeuristicMeasurer::for_platform(aluminium_core::Platform::Windows);
    let driver =
        Win32TestDriver::with_platform_metrics(app, measurer).map_err(|e| e.to_string())?;
    started(driver, pinned)
}

/// Start `app` on Win32 with the headless text measurer and the core's own
/// metrics, which are a Mac's, with the native control tier pinned: for a check
/// that models the layout with those (`polish`).
///
/// A target over this driver is compared against a headless reference,
/// which resolves `ControlStyle::Auto` with the headless backend's
/// capabilities (native). The pin wraps the app's own
/// theme (`App::map_theme`), so an app that sets a theme keeps it, and a
/// theme that names a style (a design kit's `Themed`) is drawn in it on
/// both sides. [`launch_production`] (visual captures) keeps `Auto`, so
/// the Windows gallery capture shows the themed tier a user gets.
pub fn launch(app: App) -> Result<NativeDriver, String> {
    let app = pin_native(app);
    let driver =
        Win32TestDriver::with_measurer(app, HeuristicMeasurer).map_err(|e| e.to_string())?;
    started(driver, true)
}

fn started(mut driver: Win32TestDriver, pinned: bool) -> Result<NativeDriver, String> {
    super::start_light!(driver);
    driver.pump(super::STARTUP);
    let mut native = NativeDriver {
        driver,
        pinned,
        held: None,
        pinned_cues: HashSet::new(),
        menu_watch: None,
    };
    native.keep_on_screen();
    Ok(native)
}

/// `app` with `ControlStyle::Auto` pinned to `Native` over its own theme
/// (see [`launch`]). The shadow reference gets the same pin
/// ([`TestDriverExt::shadow_app`]): it declares Win32's capabilities, so
/// without it `Auto` would resolve themed there and native here.
fn pin_native(app: App) -> App {
    app.map_theme(|t| {
        if t.control_style == aluminium_core::ControlStyle::Auto {
            t.with_control_style(aluminium_core::ControlStyle::Native)
        } else {
            t
        }
    })
}

/// [`launch`] with production metrics: DirectWrite/GDI text measurement
/// and the backend's measured control metrics, as the app runs for a user.
/// Its frames differ from the headless reference's, so a target over it
/// does not compare against a shadow (visual snapshots).
pub fn launch_production(app: App) -> Result<NativeDriver, String> {
    start_production(app, false)
}

/// [`launch_production`], made steady for a visual capture
/// (`steady_for_capture`), with the lines recorded with each capture. The
/// core's timers are held from before the app first runs, so none has
/// ticked when the scene starts.
pub fn launch_for_capture(app: App) -> Result<(NativeDriver, String), String> {
    let mut native = start_production(app, true)?;
    let lines = steady_for_capture(&mut native);
    Ok((native, lines))
}

fn start_production(app: App, hold_timers: bool) -> Result<NativeDriver, String> {
    let mut driver = Win32TestDriver::new(app).map_err(|e| e.to_string())?;
    driver.hold_timers(hold_timers);
    super::start_light!(driver);
    driver.pump(super::STARTUP);
    let mut native = NativeDriver {
        driver,
        pinned: false,
        held: None,
        pinned_cues: HashSet::new(),
        menu_watch: None,
    };
    native.keep_on_screen();
    Ok(native)
}

/// Make a visual capture deterministic (DESIGN_SYSTEM.md §9.2): hold the
/// environment at reduced motion with no accent override and normal
/// contrast. Returns the line recorded with each capture: the accent the
/// backend actually paints with, `SystemColor::Accent` resolved through
/// the first window's Win32 palette (the user's accent from the registry,
/// else Windows' default; the highlight colour under a contrast theme),
/// so a runner with another accent shows up as a layout difference.
///
/// The real cursor is parked outside every window first: a runner's cursor
/// left over a themed control would show its hover state, and whether the
/// new window hears of it (a `WM_MOUSEMOVE` on showing) varies from run to
/// run, so the same scene captured twice differed (a hovered text field's
/// border, after `Auto` turned themed on Win32 in #47). Parked, a hover
/// already shown ends and none starts: every surface is told the pointer
/// left (the driver's `Hover(false)`, a posted `WM_MOUSELEAVE`, which does
/// not depend on the desktop delivering input), and from then on the
/// driver drops the moves Windows generates itself.
///
/// Each window starts with its keyboard cues hidden
/// ([`NativeDriver::pin_cues`]).
fn steady_for_capture(native: &mut NativeDriver) -> String {
    native.park_cursor();
    let environment = super::steady_environment();
    native.driver.simulate_environment(Some(environment));
    native.held = Some(environment);
    native.pin_cues();
    native.driver.pump(super::STARTUP);
    let accent = native.driver.windows().first().and_then(|&window| {
        native
            .driver
            .resolved_system_color(window, aluminium_core::protocol::SystemColor::Accent)
    });
    super::accent_line(accent)
}

/// Show or hide the keyboard cues (focus visuals and underlined letters) of
/// the top-level window `hwnd` and everything in it, as after a key or a
/// click.
fn set_cues(hwnd: HWND, shown: bool) {
    const UIS_SET: usize = 1;
    const UIS_CLEAR: usize = 2;
    const UISF_HIDEFOCUS_AND_ACCEL: usize = 0x1 | 0x2;
    let action = if shown { UIS_CLEAR } else { UIS_SET };
    // SAFETY: a plain message to a live window of this thread; the default
    // procedure tells the windows inside.
    unsafe {
        SendMessageW(
            hwnd,
            WM_CHANGEUISTATE,
            Some(WPARAM(action | (UISF_HIDEFOCUS_AND_ACCEL << 16))),
            None,
        );
    }
}

/// Whether the top-level window `hwnd` shows its focus visuals.
fn cues_shown(hwnd: HWND) -> bool {
    const UISF_HIDEFOCUS: isize = 0x1;
    // SAFETY: a plain query on a live window of this thread.
    unsafe { SendMessageW(hwnd, WM_QUERYUISTATE, None, None) }.0 & UISF_HIDEFOCUS == 0
}

impl NativeDriver {
    /// Move every window that lies partly outside the work area back into
    /// it. Windows opens each window a little lower than the one before, so
    /// on a small screen a scenario's window reached under the taskbar or
    /// not depending on what had run before, and a click there went to the
    /// taskbar.
    fn keep_on_screen(&mut self) {
        for window in self.driver.windows() {
            self.driver.keep_in_work_area(window);
        }
    }

    /// Give each window that has come since the last call its first keyboard
    /// cues, for a steadied capture. Windows takes them from the last input the
    /// *desktop* had, so whether an alert's button was ringed depended on what
    /// ran before. They start hidden, and an alert's as those of the window it
    /// is in, whose input opened it. After that the input decides, in each
    /// window for itself.
    fn pin_cues(&mut self) {
        if self.held.is_none() {
            return;
        }
        let mut there = HashSet::new();
        for window in self.driver.windows() {
            let Some(owner) = self.hwnd(window) else {
                continue;
            };
            there.insert(owner.0 as isize);
            if self.pinned_cues.insert(owner.0 as isize) {
                set_cues(owner, false);
            }
            for alert in self.driver.alert_dialogs(window) {
                there.insert(alert.0 as isize);
                if self.pinned_cues.insert(alert.0 as isize) {
                    set_cues(alert, cues_shown(owner));
                }
            }
        }
        // A handle may be another window's one day.
        self.pinned_cues.retain(|hwnd| there.contains(hwnd));
    }

    /// End every surface's hover (the driver's `Hover(false)` on each),
    /// then move the real cursor to a corner of the virtual screen that no
    /// window of the app covers (left where it is if every corner is
    /// covered), so none starts again.
    fn park_cursor(&mut self) {
        let surfaces: Vec<WidgetId> = self
            .driver
            .widgets()
            .into_iter()
            .filter(|&id| {
                self.driver
                    .snapshot(id)
                    .is_some_and(|s| s.kind == aluminium_core::WidgetKind::Surface)
            })
            .collect();
        for id in surfaces {
            self.driver.perform(id, NativeAction::Hover(false));
        }
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SetCursorPos, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
            SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
        };
        let rects: Vec<RECT> = self
            .driver
            .windows()
            .into_iter()
            .filter_map(|w| self.hwnd(w))
            .filter_map(|hwnd| {
                let mut rect = RECT::default();
                // SAFETY: plain query of a live window into a local.
                unsafe { GetWindowRect(hwnd, &mut rect) }.ok().map(|_| rect)
            })
            .collect();
        // SAFETY: plain metric queries.
        let (x, y, w, h) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        let corners = [
            POINT {
                x: x + w - 1,
                y: y + h - 1,
            },
            POINT { x, y: y + h - 1 },
            POINT { x: x + w - 1, y },
            POINT { x, y },
        ];
        let covered = |p: &POINT| {
            rects
                .iter()
                .any(|r| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom)
        };
        if let Some(p) = corners.iter().find(|p| !covered(p)) {
            // SAFETY: a plain cursor call.
            let _ = unsafe { SetCursorPos(p.x, p.y) };
            self.driver.pump(Duration::from_millis(200));
        }
    }

    fn hwnd(&self, window: WindowId) -> Option<HWND> {
        let hwnd = self.driver.window_hwnd(window)?;
        // SAFETY: plain query; a destroyed handle reports false.
        unsafe { IsWindow(Some(hwnd)) }.as_bool().then_some(hwnd)
    }
}

impl BackendTestDriver for NativeDriver {
    fn pump(&mut self, max: Duration) {
        self.driver.pump(max);
        self.keep_on_screen();
        self.pin_cues();
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        self.driver.snapshot(id)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        // The driver puts the focus, or presses, without the input that would.
        let shown = match action {
            NativeAction::Focus => Some(true),
            NativeAction::Click => Some(false),
            _ => None,
        };
        let window = self.driver.window_of(id).and_then(|w| self.hwnd(w));
        if let (Some(shown), Some(window), true) = (shown, window, self.held.is_some()) {
            set_cues(window, shown);
        }
        self.driver.perform(id, action);
        self.keep_on_screen();
        self.pin_cues();
    }
    fn clipboard_text(&self) -> Result<Option<String>, String> {
        BackendTestDriver::clipboard_text(&self.driver)
    }

    // The drawn table (W6-F).
    fn table_rows(
        &self,
        id: WidgetId,
    ) -> Result<Vec<aluminium_core::inspect::TableRowSnapshot>, String> {
        BackendTestDriver::table_rows(&self.driver, id)
    }
    fn table_selection(
        &self,
        id: WidgetId,
    ) -> Result<aluminium_core::inspect::TableSelectionSnapshot, String> {
        BackendTestDriver::table_selection(&self.driver, id)
    }
    fn press_table_row(&mut self, id: WidgetId, index: u32) -> Result<(), String> {
        BackendTestDriver::press_table_row(&mut self.driver, id, index)
    }

    fn scroll_table(&mut self, id: WidgetId, top: u32) -> Result<(), String> {
        BackendTestDriver::scroll_table(&mut self.driver, id, top)
    }
    fn table_rows_in_view(&self, id: WidgetId) -> Result<Vec<u32>, String> {
        BackendTestDriver::table_rows_in_view(&self.driver, id)
    }
    fn click_table_row(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: aluminium_core::Modifiers,
    ) -> Result<(), String> {
        BackendTestDriver::click_table_row(&mut self.driver, id, index, modifiers)
    }
    fn presented(
        &mut self,
        id: WidgetId,
    ) -> Result<Vec<aluminium_core::inspect::PresentedFrame>, String> {
        BackendTestDriver::presented(&mut self.driver, id)
    }
    fn frame_times(&mut self) -> Result<Vec<aluminium_core::inspect::FrameTime>, String> {
        BackendTestDriver::frame_times(&mut self.driver)
    }
    // The cell grid's readbacks (W6-J).
    fn cells(&self, id: WidgetId) -> Result<aluminium_core::inspect::CellsSnapshot, String> {
        BackendTestDriver::cells(&self.driver, id)
    }
    fn cell_text(&self, id: WidgetId) -> Result<String, String> {
        BackendTestDriver::cell_text(&self.driver, id)
    }
}

impl TestDriverExt for NativeDriver {
    /// `WM_MOUSEWHEEL` to the top-level window with the point in screen
    /// coordinates, as Windows delivers it to the active window; the
    /// backend routes it to what is under that point.
    fn wheel(&mut self, window: WindowId, at: (f32, f32), notches: i32) -> Result<(), String> {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::ClientToScreen;
        use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_MOUSEWHEEL};
        let hwnd = self.hwnd(window).ok_or("no such window")?;
        let scale = self.window_scale(window);
        let mut point = POINT {
            x: (at.0 * scale).round() as i32,
            y: (at.1 * scale).round() as i32,
        };
        let delta = (notches.clamp(-200, 200) * 120) as i16 as u16 as usize;
        // SAFETY: a live window of this thread; point is valid for writes.
        unsafe {
            if !ClientToScreen(hwnd, &mut point).as_bool() {
                return Err("ClientToScreen failed".into());
            }
            let packed = (point.y as i16 as u16 as isize) << 16 | (point.x as i16 as u16 as isize);
            SendMessageW(
                hwnd,
                WM_MOUSEWHEEL,
                Some(WPARAM(delta << 16)),
                Some(LPARAM(packed)),
            );
        }
        Ok(())
    }

    fn alert_titles(&self, window: WindowId) -> Option<Vec<String>> {
        Some(self.driver.alert_titles(window))
    }

    /// The held menu's, off the menu on screen.
    fn context_menu_items(&self, window: WindowId) -> Option<Option<Vec<String>>> {
        Some(self.driver.held_context_menu_items(window))
    }

    fn watch_context_menus(&mut self) -> Result<(), String> {
        self.driver.forget_drawn_menu();
        self.menu_watch = Some(MenuWatch::start());
        Ok(())
    }

    fn opened_context_menu(&mut self) -> Result<Option<Vec<String>>, String> {
        // A menu the backend draws is no `HMENU`: the backend tells.
        Ok(self.menu_watch.as_ref().and_then(|watch| {
            let native = watch.read();
            native.or_else(|| self.driver.last_drawn_menu_items())
        }))
    }

    /// The metrics the backend's core lays out with (`UiCore::metrics`).
    fn installed_metrics(&self) -> Option<std::rc::Rc<dyn aluminium_core::PlatformMetrics>> {
        Some(self.driver.core().metrics())
    }

    /// Whether any of the widget shows through every scroll view around
    /// it (the driver's `scrolled_into_view`).
    fn scrolled_into_view(&self, id: WidgetId) -> Option<bool> {
        self.driver.scrolled_into_view(id)
    }

    /// Win32 maps the widget's rectangle into its window's client area
    /// (`MapWindowPoints`, the driver's `window_frame`), which counts a
    /// scroll view's offset and where a split view put its panes.
    fn window_frame(&self, id: WidgetId) -> Option<Result<aluminium_core::Rect, String>> {
        Some(
            self.driver
                .window_frame(id)
                .ok_or_else(|| format!("{id} has no native window on Win32")),
        )
    }

    page_readbacks!();

    /// The insets Win32 reported to its core (its Fluent caption's), from
    /// the driver's `reported_window_insets(&self, WindowId) ->
    /// Option<WindowInsets>` by name: none until WS-5 adds it.
    fn window_insets(&self, window: WindowId) -> Option<aluminium_core::WindowInsets> {
        self.driver.reported_window_insets(window)
    }

    /// The URLs `OpenUrl` asked to open, from the driver's `opened_urls`
    /// by name (a missing hook until it has one).
    fn opened_urls(&self) -> Result<Vec<String>, String> {
        super::hooks::opened_urls_by_name!(self.driver)
    }

    /// What the backend declared to its core, for the shadow.
    fn capabilities(&self) -> Option<aluminium_core::Capabilities> {
        Some(self.driver.core().capabilities())
    }

    fn held_environment(&self) -> Option<aluminium_core::Environment> {
        self.held
    }

    /// The widgets the driver's core holds, in its own numbering.
    fn core_order(&self) -> Option<crate::driver::CoreOrder> {
        Some(self.driver.core().document_order())
    }

    /// The shadow runs the app as the driver does: with the pin [`launch`]
    /// gave it, and unpinned under [`launch_production`] (whose shadow
    /// still stands in for the widget tree, so a click on a themed
    /// button's label finds the button).
    fn shadow_app(&self, app: App) -> App {
        if self.pinned {
            pin_native(app)
        } else {
            app
        }
    }

    /// Every widget the backend holds. `Win32TestDriver` gives no widget's
    /// `HWND`, so the parents are not read back: the reference's stand,
    /// and a widget only the backend has is placed in the first window.
    fn native_tree(&self, windows: &[WindowId]) -> Option<Vec<(WidgetId, Option<NativeParent>)>> {
        let _ = windows;
        Some(
            self.driver
                .widgets()
                .into_iter()
                .map(|id| (id, None))
                .collect(),
        )
    }

    /// Resize the window through the backend (`SetWindowPos`, which sends
    /// `WM_SIZE` as a user's drag does) so the content gets the requested
    /// size, and close with the system menu's Close command (`WM_SYSCOMMAND` /
    /// `SC_CLOSE`), which is what the close button sends.
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        let Some(hwnd) = self.hwnd(window) else {
            return;
        };
        match action {
            WindowAction::Resize { width, height } => {
                // The backend sizes the content (a command bar comes on
                // top) at the scale it works at, a simulated one included.
                let _ = self.driver.resize_window(window, *width, *height);
            }
            WindowAction::RequestClose => {
                // SAFETY: posting to a live window of this thread.
                unsafe {
                    let _ = PostMessageW(
                        Some(hwnd),
                        WM_SYSCOMMAND,
                        WPARAM(SC_CLOSE as usize),
                        LPARAM(0),
                    );
                }
            }
        }
    }

    fn window_content_limit(&self, window: WindowId) -> Option<(f32, f32)> {
        self.driver.window_content_limit(window)
    }

    fn window(&self, window: WindowId) -> WindowReadback {
        if self.hwnd(window).is_none() {
            return WindowReadback::Native {
                title: String::new(),
                width: 0.0,
                height: 0.0,
                open: false,
            };
        }
        // The backend's readback: the content's size (without a command
        // bar above it).
        match self.driver.window_snapshot(window) {
            Some(snapshot) => WindowReadback::Native {
                title: snapshot.title,
                width: snapshot.width,
                height: snapshot.height,
                open: snapshot.open,
            },
            None => WindowReadback::Native {
                title: String::new(),
                width: 0.0,
                height: 0.0,
                open: false,
            },
        }
    }

    /// Timers run during it, also in a capture (`steady_for_capture`).
    fn advance(&mut self, ms: u64) {
        let held = self.driver.timers_held();
        self.driver.hold_timers(false);
        let deadline = std::time::Instant::now() + Duration::from_millis(ms);
        while std::time::Instant::now() < deadline {
            self.driver.pump(deadline - std::time::Instant::now());
        }
        self.driver.hold_timers(held);
    }

    /// The backend driver's capture (`BackendTestDriver::capture`), or,
    /// while it has none, the client area rendered with
    /// `PrintWindow(PW_CLIENTONLY | PW_RENDERFULLCONTENT)` into a 32-bit
    /// DIB section: the window draws itself into memory (DWM-composed
    /// content included), so nothing is read back from the screen and an
    /// occluded window still captures.
    /// The capture changes no state: focus stays where it is, and the
    /// caret, which blinks, is hidden for the capture only. One made steady
    /// (`steady_for_capture`) also sets the keyboard cues.
    /// A held alert or context menu is a window of its own over this one: it
    /// is printed the same way, frame included, and drawn where it is on
    /// screen.
    fn capture(&mut self, window: WindowId) -> Result<crate::visual::Image, String> {
        use windows::Win32::UI::WindowsAndMessaging::{HideCaret, ShowCaret};
        let hwnd = self
            .hwnd(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let scale = self.driver.window_scale(window);
        self.pin_cues();
        // This thread's caret, wherever it is; HideCaret and ShowCaret
        // nest, so the pair leaves it as it was.
        // SAFETY: hiding this thread's caret; an error if it has none.
        let hidden = unsafe { HideCaret(None) }.is_ok();
        // The backend's own capture first; PrintWindow only when it has
        // none (`visual::capture`).
        let image = crate::visual::capture::driver_first(
            &self.driver,
            window,
            scale,
            "PrintWindow",
            || print(hwnd, scale),
        );
        if hidden {
            // SAFETY: undoes the HideCaret above.
            let _ = unsafe { ShowCaret(None) };
        }
        let mut image = image?;
        // Front first, so drawn last. An alert the backend draws inside the
        // window is rendered by the backend, whole: printed, a part of it
        // off the screen would come back black, never painted.
        for dialog in self.driver.alert_dialogs(window).into_iter().rev() {
            match self.driver.drawn_alert_image(dialog) {
                Some(drawn) => draw_drawn_alert(&mut image, hwnd, dialog, drawn)?,
                None => draw_dialog(&mut image, hwnd, dialog)?,
            }
        }
        if let Some(menu) = self.driver.held_context_menu(window) {
            let drawn = self.driver.drawn_menu_images();
            if drawn.is_empty() {
                draw_dialog(&mut image, hwnd, menu)?;
            }
            // One the backend draws: each level with its shadow.
            for (level, at) in drawn {
                draw_at(&mut image, hwnd, level, at)?;
            }
        }
        Ok(image)
    }

    hooked_methods!(driver);
}

/// Draw `drawn`, whose top left corner is at `at` on the screen, over
/// `image`, the capture of `window`'s client area.
fn draw_at(
    image: &mut crate::visual::Image,
    window: windows::Win32::Foundation::HWND,
    drawn: aluminium_core::inspect::WindowCapture,
    (x, y): (i32, i32),
) -> Result<(), String> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    let mut origin = POINT::default();
    // SAFETY: a plain query on a live window into a valid out-pointer.
    if !unsafe { ClientToScreen(window, &mut origin) }.as_bool() {
        return Err("the window has no place on screen".into());
    }
    let drawn = crate::visual::capture::from_driver(drawn, image.scale);
    image.draw_over(&drawn, (x - origin.x).into(), (y - origin.y).into());
    Ok(())
}

/// Draw `drawn`, the backend's render of the client area of `dialog`, an
/// alert drawn inside `window`, over `image`, the capture of `window`'s
/// client area, where it is on screen.
fn draw_drawn_alert(
    image: &mut crate::visual::Image,
    window: windows::Win32::Foundation::HWND,
    dialog: windows::Win32::Foundation::HWND,
    drawn: aluminium_core::inspect::WindowCapture,
) -> Result<(), String> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    let (mut at, mut origin) = (POINT::default(), POINT::default());
    // SAFETY: plain queries on live windows into valid out-pointers.
    unsafe {
        if !ClientToScreen(dialog, &mut at).as_bool()
            || !ClientToScreen(window, &mut origin).as_bool()
        {
            return Err("the alert has no place on screen".into());
        }
    }
    let drawn = crate::visual::capture::from_driver(drawn, image.scale);
    image.draw_over(&drawn, (at.x - origin.x).into(), (at.y - origin.y).into());
    Ok(())
}

/// Draw `dialog` over `image`, the capture of `window`'s client area, where
/// it is on screen. Its window reaches past the frame a user sees by the
/// invisible resize border, which is left out, as is its shadow.
fn draw_dialog(
    image: &mut crate::visual::Image,
    window: windows::Win32::Foundation::HWND,
    dialog: windows::Win32::Foundation::HWND,
) -> Result<(), String> {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let (mut outer, mut seen, mut origin) = (RECT::default(), RECT::default(), POINT::default());
    // SAFETY: plain queries on live windows into valid out-pointers.
    unsafe {
        GetWindowRect(dialog, &mut outer).map_err(|e| e.to_string())?;
        DwmGetWindowAttribute(
            dialog,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut seen).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .map_err(|e| e.to_string())?;
        if !ClientToScreen(window, &mut origin).as_bool() {
            return Err("the window has no place on screen".into());
        }
    }
    let whole = print_window(dialog, image.scale, true)?;
    let top = whole.crop(
        (seen.left - outer.left).max(0) as u32,
        (seen.top - outer.top).max(0) as u32,
        (seen.right - seen.left) as u32,
        (seen.bottom - seen.top) as u32,
    );
    image.draw_over(
        &top,
        (seen.left - origin.x).into(),
        (seen.top - origin.y).into(),
    );
    Ok(())
}

/// The client area of `hwnd` printed into memory (see `capture`).
pub(super) fn print(
    hwnd: windows::Win32::Foundation::HWND,
    scale: f32,
) -> Result<crate::visual::Image, String> {
    print_window(hwnd, scale, false)
}

/// The client area of `hwnd`, or all of it with its frame.
fn print_window(
    hwnd: windows::Win32::Foundation::HWND,
    scale: f32,
    frame: bool,
) -> Result<crate::visual::Image, String> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS, PW_CLIENTONLY};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetWindowRect, PW_RENDERFULLCONTENT,
    };
    let mut client = RECT::default();
    // SAFETY: plain query on a live window.
    unsafe {
        if frame {
            GetWindowRect(hwnd, &mut client)
        } else {
            GetClientRect(hwnd, &mut client)
        }
    }
    .map_err(|e| e.to_string())?;
    let (w, h) = (client.right - client.left, client.bottom - client.top);
    if w <= 0 || h <= 0 {
        return Err(format!("there is nothing to print: {w}x{h}"));
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // Negative: top-down rows.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: a memory DC and a DIB section owned here, selected for
    // the one PrintWindow call and released before returning; `bits`
    // points at `w * h * 4` bytes while the bitmap lives.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bitmap) => bitmap,
            Err(e) => {
                let _ = DeleteDC(dc);
                return Err(e.to_string());
            }
        };
        let old = SelectObject(dc, bitmap.into());
        let part = if frame { 0 } else { PW_CLIENTONLY.0 };
        let flags = PRINT_WINDOW_FLAGS(part | PW_RENDERFULLCONTENT);
        let printed = PrintWindow(hwnd, dc, flags).as_bool();
        let data = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
        // B, G, R, x: GDI leaves the fourth byte undefined, and the
        // client area is opaque.
        let mut pixels = Vec::with_capacity(data.len());
        for px in data.as_chunks::<4>().0 {
            pixels.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        if !printed {
            return Err("PrintWindow failed".into());
        }
        Ok(crate::visual::Image {
            width: w as u32,
            height: h as u32,
            scale,
            pixels,
            source: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::PointerPress;
    use aluminium_core::prelude::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;

    /// The real cursor, mouse capture and foreground window are the
    /// desktop's, shared by every test thread: a test that moves the
    /// cursor, posts pointer messages or checks capture holds this for its
    /// whole run, so another such test (on another thread of this binary)
    /// cannot move the cursor or take the capture under it. One test
    /// parking the cursor once ended another's press capture.
    static DESKTOP_POINTER: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Hold [`DESKTOP_POINTER`] (a failed test's poison is no reason to
    /// fail the next).
    fn desktop_pointer() -> std::sync::MutexGuard<'static, ()> {
        DESKTOP_POINTER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A capture never shows hover left by the runner's cursor: with the
    /// real cursor over a surface around a themed text field (hovered, as
    /// the field's chrome is), steadying the capture parks the cursor and
    /// the hover ends.
    #[test]
    fn steadying_a_capture_ends_a_hover_left_by_the_cursor() {
        let _desktop = desktop_pointer();
        use aluminium_core::theme::{ControlStyle, ThemeScope};
        let hovered = std::rc::Rc::new(std::cell::Cell::new(false));
        let h = hovered.clone();
        let app = App::new().window(
            Window::new("Hover", move || {
                let h = h.clone();
                Column::new()
                    .padding(20.0)
                    .child(
                        // Hover as the themed chrome has it: a surface's.
                        Surface::new()
                            .width(200.0)
                            .height(40.0)
                            .on_hover(move |inside| h.set(inside))
                            .child(ThemeScope::control_style(
                                ControlStyle::Themed,
                                TextInput::new().a11y_label("Name"),
                            )),
                    )
                    .into()
            })
            .size(300.0, 120.0),
        );
        let mut native = launch_production(app).expect("start the Win32 backend");
        // The pointer over the surface as the driver puts it there (the
        // real cursor moved, and the move posted, so it holds on a desktop
        // that delivers no input, as the check job's): the surface around
        // the field is the first surface built.
        let wrapper = native
            .driver
            .widgets()
            .into_iter()
            .filter(|&id| {
                native
                    .driver
                    .snapshot(id)
                    .is_some_and(|s| s.kind == aluminium_core::WidgetKind::Surface)
            })
            .min()
            .expect("the surface");
        native.perform(wrapper, NativeAction::Hover(true));
        native.pump(Duration::from_millis(300));
        assert!(hovered.get(), "the pointer over the surface hovers it");
        steady_for_capture(&mut native);
        assert!(!hovered.get(), "a steadied capture shows no hover");
    }

    /// A steadied capture does not depend on the input the desktop had last: an
    /// alert that a click opened has no ring round its default button, which has
    /// the focus, until a key rings it.
    #[test]
    fn a_steadied_capture_does_not_depend_on_the_last_input() {
        let _desktop = desktop_pointer();
        use aluminium_core::protocol::{AlertButton, AlertOptions, ButtonRole};
        use aluminium_core::theme::{ControlStyle, ThemeScope};
        let app = App::new().window(
            Window::new("Cues", || {
                let ask = Button::new("Ask").on_click(|| {
                    let delete = AlertButton::new("Delete").role(ButtonRole::Default);
                    let keep = AlertButton::new("Keep").role(ButtonRole::Cancel);
                    let options = AlertOptions::new("Delete?").button(delete).button(keep);
                    aluminium_core::show_alert(options, |_| {});
                });
                Column::new()
                    .child(ThemeScope::control_style(ControlStyle::Native, ask))
                    .into()
            })
            .size(480.0, 320.0),
        );
        let (mut native, _) = launch_for_capture(app).expect("start the Win32 backend");
        let window = native.driver.windows()[0];
        let button = native.driver.widgets().into_iter().find(|&id| {
            let kind = native.driver.snapshot(id).map(|s| s.kind);
            kind == Some(aluminium_core::WidgetKind::Button)
        });
        native.driver.hold_next_alert();
        native.perform(button.expect("the button"), NativeAction::Click);
        native.pump(Duration::from_millis(400));
        let alert = native.driver.alert_dialogs(window)[0];
        let mut take = || {
            let image = TestDriverExt::capture(&mut native, window).expect("a capture");
            image.pixels
        };
        // A click opened it, whatever input the desktop had last.
        let first = take();
        set_cues(alert, false);
        assert!(take() == first, "no ring");
        // The input in it decides from then on, and stays.
        set_cues(alert, true);
        let ringed = take();
        assert!(ringed != first, "a key rings it");
        assert!(take() == ringed, "still");
    }

    /// A capture leaves the cues as the input left them: a real Tab shows
    /// them, though a click came first, and a `focus` step shows them in its
    /// own window only.
    #[test]
    fn a_capture_keeps_the_cues_of_the_last_input_in_each_window() {
        let _desktop = desktop_pointer();
        use aluminium_core::protocol::{Key, Modifiers};
        use aluminium_core::theme::{ControlStyle, ThemeScope};
        let window = |title: &'static str| {
            Window::new(title, || {
                let two = Column::new()
                    .child(Button::new("One"))
                    .child(Button::new("Two"));
                ThemeScope::control_style(ControlStyle::Native, two).into()
            })
            .size(300.0, 200.0)
        };
        let app = App::new().window(window("A")).window(window("B"));
        let (mut native, _) = launch_for_capture(app).expect("start the Win32 backend");
        let windows = native.driver.windows();
        let first_in = |native: &NativeDriver, window| {
            let ids = native.driver.widgets().into_iter();
            ids.filter(|id| {
                let kind = native.driver.snapshot(*id).map(|s| s.kind);
                kind == Some(aluminium_core::WidgetKind::Button)
            })
            .find(|id| native.driver.window_of(*id) == Some(window))
            .expect("a button")
        };
        // Whether a window's cues show once it was captured.
        let shown = |native: &mut NativeDriver, window| {
            TestDriverExt::capture(native, window).expect("a capture");
            let hwnd = native.hwnd(window).unwrap();
            cues_shown(hwnd)
        };
        let (a, b) = (windows[0], windows[1]);
        assert!(
            !shown(&mut native, a) && !shown(&mut native, b),
            "before any"
        );
        let (in_a, in_b) = (first_in(&native, a), first_in(&native, b));
        native.perform(in_a, NativeAction::Focus);
        native.pump(Duration::from_millis(50));
        assert!(shown(&mut native, a), "a focus step");
        assert!(!shown(&mut native, b), "in the other window");
        native.perform(in_b, NativeAction::Click);
        native.pump(Duration::from_millis(50));
        assert!(!shown(&mut native, b), "a click");
        assert!(shown(&mut native, a), "in the other window still");
        native.perform(in_b, NativeAction::Focus);
        native.perform(in_b, NativeAction::Click);
        native
            .driver
            .key_press(b, Key::Tab, Modifiers::NONE)
            .unwrap();
        native.pump(Duration::from_millis(50));
        assert!(shown(&mut native, b), "a real Tab after a click");
    }

    /// A window that Windows opened partly under the taskbar, or one that a
    /// scenario makes larger, is in the work area before the next input, so
    /// a click near its bottom edge reaches it.
    #[test]
    fn a_scenarios_window_is_kept_clear_of_the_taskbar() {
        use windows::Win32::UI::WindowsAndMessaging::{
            SetWindowPos, SystemParametersInfoW, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOSIZE,
            SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        };
        let _desktop = desktop_pointer();
        let pressed = std::rc::Rc::new(std::cell::Cell::new(0));
        let p = pressed.clone();
        let app = App::new().window(
            Window::new("Low", move || {
                let p = p.clone();
                Surface::new()
                    .width(300.0)
                    .height(200.0)
                    .on_pointer_events(PointerMask::PRESS, move |_| p.set(p.get() + 1))
                    .into()
            })
            .size(300.0, 200.0),
        );
        let mut native = launch_production(app).expect("start the Win32 backend");
        let window = WindowId(1);
        let hwnd = native.hwnd(window).expect("a window");
        let mut work = RECT::default();
        // SAFETY: `work` is valid for the write.
        unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut work as *mut RECT as *mut _),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .unwrap();
        let rect = |hwnd| {
            let mut rect = RECT::default();
            // SAFETY: a plain query on a live window.
            unsafe { GetWindowRect(hwnd, &mut rect) }.unwrap();
            rect
        };
        // Its lower half below the work area, as the cascade can put it.
        // SAFETY: a move of a live window of this thread.
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                work.left + 40,
                work.bottom - 100,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
        .unwrap();
        assert!(rect(hwnd).bottom > work.bottom);
        native.pump(Duration::from_millis(50));
        // The invisible resize border may reach past the edge.
        let border = 16;
        let now = rect(hwnd);
        assert!(
            now.bottom <= work.bottom + border && now.top >= work.top,
            "the window {now:?} is not in the work area {work:?}"
        );
        assert_eq!(now.left, work.left + 40, "moved up only");
        native
            .driver
            .unified_input(&Input::PointerDown {
                window,
                x: 150.0,
                y: 190.0,
                press: PointerPress::new(PointerButton::Primary),
            })
            .expect("the point is the window's own");
        native.pump(Duration::from_millis(100));
        assert_eq!(pressed.get(), 1);
        // One that is where it should be stays there.
        let before = rect(hwnd);
        native.pump(Duration::from_millis(50));
        assert_eq!(rect(hwnd), before);
    }

    /// The scenario adapter forwards `PointerCancel`'s window: cancelling
    /// another window leaves a drag in the first one going.
    #[test]
    fn a_scenario_pointer_cancel_in_another_window_leaves_the_drag() {
        let _desktop = desktop_pointer();
        let app = App::new()
            .window(
                Window::new("Main", || {
                    Column::new()
                        .padding(20.0)
                        .child(
                            Surface::new()
                                .width(100.0)
                                .height(100.0)
                                .on_pointer_events(PointerMask::PRESS | PointerMask::DRAG, |_| {}),
                        )
                        .into()
                })
                .size(200.0, 200.0),
            )
            .window(Window::new("Other", || Text::new("other").into()).size(200.0, 100.0));
        let mut driver = Win32TestDriver::new(app).expect("start the Win32 backend");
        driver.pump(Duration::from_millis(200));
        driver
            .unified_input(&Input::PointerDown {
                window: WindowId(1),
                x: 40.0,
                y: 40.0,
                press: PointerPress::new(PointerButton::Primary),
            })
            .unwrap();
        // SAFETY: plain capture query.
        assert!(
            !unsafe { GetCapture() }.0.is_null(),
            "the press did not capture"
        );
        driver
            .unified_input(&Input::PointerCancel {
                window: WindowId(2),
            })
            .unwrap();
        driver.pump(Duration::from_millis(200));
        // SAFETY: as above.
        assert!(
            !unsafe { GetCapture() }.0.is_null(),
            "another window's cancel ended the drag"
        );
        driver
            .unified_input(&Input::PointerCancel {
                window: WindowId(1),
            })
            .unwrap();
        driver.pump(Duration::from_millis(200));
        // SAFETY: as above.
        assert!(
            unsafe { GetCapture() }.0.is_null(),
            "its own cancel left the capture"
        );
    }
}
