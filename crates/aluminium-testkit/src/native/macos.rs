//! AppKit: [`MacosTestDriver`] as a scenario driver.

use super::hooks::{hooked_methods, refuse_unified, DriverHooks};
use crate::driver::{TestDriverExt, WindowReadback};
use crate::scenario::{AlertResponse, Input, WindowAction};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{
    App, HeuristicMeasurer, Modifiers, NativeParent, WidgetId, WidgetKind, WindowId,
};
use aluminium_macos::MacosTestDriver;
use objc2::rc::Retained;
use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSApplication, NSView, NSWindow};
use objc2_foundation::{MainThreadMarker, NSSize};
use std::time::Duration;

/// The adapters from the test kit's inputs and fields to the methods
/// `MacosTestDriver` has under other names or parameters (see
/// [`super::hooks`]).
impl DriverHooks for MacosTestDriver {
    /// The surface's `NSView` `alphaValue`, which AppKit composites it with.
    fn opacity(&self, id: WidgetId) -> Result<Option<f32>, String> {
        Ok(self.view(id).map(|view| view.alphaValue() as f32))
    }

    fn unified_input(&mut self, input: &Input) -> Result<(), String> {
        match input {
            // The menu bar is the application's: one for every window.
            Input::ChooseMenuItem { path, .. } => {
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                self.choose_menu_item(&path)
            }
            Input::RespondToNextContextMenu(response) => {
                self.respond_to_next_context_menu(response.clone());
                Ok(())
            }
            // AppKit tracks a menu in its own loop: the driver keeps what
            // it showed, then dismisses it (`hold_next_context_menu`).
            Input::HoldNextContextMenu => {
                self.hold_next_context_menu();
                Ok(())
            }
            Input::SecondaryClick { id, x, y } => self.context_click(*id, *x, *y, false),
            Input::RespondToNextAlert(response) => {
                match response {
                    AlertResponse::Button(index) => self.respond_to_next_alert(Some(*index)),
                    AlertResponse::Key(key) => self.respond_to_next_alert_with_key(*key),
                    // Dismissing is Escape: NSAlert answers it with the
                    // Cancel-role button (contract "Alerts").
                    AlertResponse::Dismiss => {
                        self.respond_to_next_alert_with_key(aluminium_core::Key::Escape)
                    }
                    // Left up as a sheet (the shell's alerts on macOS) for
                    // `expect-alert` and the capture.
                    AlertResponse::Hold => self.hold_next_alert(),
                }
                Ok(())
            }
            Input::PointerDown {
                window,
                x,
                y,
                press,
            } => self.pointer_down_with(
                *window,
                *x,
                *y,
                press.button,
                press.modifiers,
                press.click_count,
            ),
            Input::PointerMove {
                window,
                x,
                y,
                modifiers,
            } => {
                if *modifiers != Modifiers::NONE {
                    return Err("MacosTestDriver::pointer_move moves with no modifiers held".into());
                }
                self.pointer_move(*window, *x, *y)
            }
            Input::PointerUp {
                window,
                x,
                y,
                press,
                ..
            } => self.pointer_up(*window, *x, *y, press.button),
            Input::SimulateEnvironment(environment) => {
                self.simulate_environment(Some(*environment));
                Ok(())
            }
            // Another window takes key for a moment: AppKit cancels the
            // capture on resigning key (WS-4D).
            Input::PointerCancel { window } => self.take_pointer(*window),
            // The page's own events, raised in the page through WebKit:
            // a navigation goes through the backend's navigation delegate
            // (and the core's decision), a title through WebKit's title
            // observation, a message through the bridge's
            // `window.aluminium.postMessage`.
            Input::WebNavigate { id, url } => {
                // Counted before the script, whose answer is pumped for.
                let failed = self.web_view_failures_reported(*id);
                let refused = self.web_view_navigations_refused(*id);
                self.run_in_page(*id, &format!("location.href = {}", js_string(url)))?;
                let target = url.clone();
                let id = *id;
                // Until the page has loaded, or its load has failed: WebKit
                // shows the new URL as soon as the load starts, and a host
                // that never resolves can take the resolver seconds to
                // give up on (CI's does).
                // A navigation the app refused ends it too: nothing loads.
                let ended = self.pump_until(WEB_LOAD_WAIT, |d| {
                    (d.web_view_url(id).as_deref() == Some(&target)
                        && d.web_view_loading(id) == Some(false))
                        || d.web_view_failures_reported(id) != failed
                        || d.web_view_navigations_refused(id) != refused
                });
                web_load_ended(ended, id, &target)
            }
            Input::WebSetPageTitle { id, title } => {
                self.run_in_page(*id, &format!("document.title = {}", js_string(title)))?;
                self.pump(WEB_SETTLE);
                Ok(())
            }
            Input::WebPostFromPage { id, message } => {
                self.run_in_page(
                    *id,
                    &format!("window.aluminium.postMessage({})", js_string(message)),
                )?;
                self.pump(WEB_SETTLE);
                Ok(())
            }
            // AppKit's test driver records every OpenUrl and never opens
            // it (`MacosTestDriver::opened_urls`), so interception is on
            // from the start.
            Input::InterceptOpenUrl => Ok(()),
            // WS-4D's native toolbar and split view (#40): the core's
            // BackendTestDriver methods; toolbar search by name.
            other => super::hooks::by_name!(self, other)
                .or_else(|| super::hooks::forward_phase_d(self, other))
                .unwrap_or_else(|| refuse_unified(other)),
        }
    }
}

/// How long a page event may take to reach the core.
const WEB_SETTLE: Duration = Duration::from_millis(2000);

/// How long a navigation may take to arrive or fail.
const WEB_LOAD_WAIT: Duration = Duration::from_secs(20);

/// The outcome of a navigation's wait: a load that neither ended, failed
/// nor was refused in time is a failure of its own.
fn web_load_ended(ended: bool, id: WidgetId, url: &str) -> Result<(), String> {
    if ended {
        Ok(())
    } else {
        Err(format!(
            "the page in {id} neither loaded {url:?}, failed nor was refused in {} s",
            WEB_LOAD_WAIT.as_secs()
        ))
    }
}

/// `text` as a JavaScript string literal (JSON's escaping is valid
/// JavaScript).
fn js_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

trait RunInPage {
    fn run_in_page(&mut self, id: WidgetId, script: &str) -> Result<(), String>;
}

impl RunInPage for MacosTestDriver {
    /// Run `script` in web view `id`'s page, returning once WebKit has.
    fn run_in_page(&mut self, id: WidgetId, script: &str) -> Result<(), String> {
        // The first page's process can take seconds to start.
        self.evaluate_js(id, &format!("({script}, \"\")"), WEB_LOAD_WAIT)
            .map(drop)
    }
}

/// The AppKit driver, with window actions through the `NSWindow`.
pub struct NativeDriver {
    pub driver: MacosTestDriver,
    /// The environment [`steady_for_capture`] holds the app in, for the
    /// shadow.
    held: Option<aluminium_core::Environment>,
    /// The context menu AppKit had tracked last when
    /// [`TestDriverExt::watch_context_menus`] was called.
    menu_before: Option<Retained<objc2_app_kit::NSMenu>>,
}

/// Start `app` on AppKit with the headless text measurer. Must run on the
/// process main thread.
///
/// Both sides of a comparison start Light, whatever the desktop uses: the
/// application's appearance is set to Aqua before the backend starts (the
/// backend reads each view's effective appearance, which inherits it), and
/// the driver's `simulate_system_appearance` hook, where it has one, is
/// told Light. The headless shadow starts Light.
pub fn launch(app: App) -> Result<NativeDriver, String> {
    let mtm = MainThreadMarker::new().ok_or("AppKit must run on the main thread")?;
    // SAFETY: a constant of AppKit's.
    let aqua = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua });
    NSApplication::sharedApplication(mtm).setAppearance(aqua.as_deref());
    let mut driver =
        MacosTestDriver::with_measurer(app, HeuristicMeasurer).map_err(|e| e.to_string())?;
    super::start_light!(driver);
    driver.pump(super::STARTUP);
    Ok(NativeDriver {
        driver,
        held: None,
        menu_before: None,
    })
}

/// [`launch`] with production metrics: AppKit's text measurer and the
/// control metrics measured from AppKit controls, as the app runs for a
/// user. Its frames differ from the headless reference's, so a target over
/// it does not compare against a shadow (visual snapshots).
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
    let mtm = MainThreadMarker::new().ok_or("AppKit must run on the main thread")?;
    // SAFETY: a constant of AppKit's.
    let aqua = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua });
    NSApplication::sharedApplication(mtm).setAppearance(aqua.as_deref());
    let mut driver = MacosTestDriver::new(app).map_err(|e| e.to_string())?;
    driver.hold_timers(hold_timers);
    super::start_light!(driver);
    driver.pump(super::STARTUP);
    Ok(NativeDriver {
        driver,
        held: None,
        menu_before: None,
    })
}

/// Make a visual capture deterministic (DESIGN_SYSTEM.md §9.2): hold the
/// environment at reduced motion with no accent override and normal
/// contrast, so no transition is caught mid-way and themed controls take
/// the theme's own accent. Returns the line recorded with each capture:
/// the platform's accent, which native controls still draw with, so a
/// runner with another accent shows up as a layout difference.
fn steady_for_capture(native: &mut NativeDriver) -> String {
    let accent = native.driver.platform_environment().accent;
    let environment = super::steady_environment();
    native.driver.simulate_environment(Some(environment));
    native.held = Some(environment);
    native.driver.pump(super::STARTUP);
    super::accent_line(accent)
}

impl BackendTestDriver for NativeDriver {
    fn pump(&mut self, max: Duration) {
        self.driver.pump(max);
    }
    /// The driver's snapshot; a log view's text, which the snapshot
    /// leaves out, from its text storage (`MacosTestDriver::log_text`).
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let mut snapshot = self.driver.snapshot(id)?;
        if snapshot.kind == WidgetKind::LogView && snapshot.text.is_none() {
            snapshot.text = self.driver.log_text(id);
        }
        Some(snapshot)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        self.driver.perform(id, action);
    }
    fn clipboard_text(&self) -> aluminium_core::inspect::DriverResult<Option<String>> {
        BackendTestDriver::clipboard_text(&self.driver)
    }
    // The cell grid's readbacks (W6-E).
    fn cells(
        &self,
        id: WidgetId,
    ) -> aluminium_core::inspect::DriverResult<aluminium_core::inspect::CellsSnapshot> {
        BackendTestDriver::cells(&self.driver, id)
    }
    fn cell_text(&self, id: WidgetId) -> aluminium_core::inspect::DriverResult<String> {
        BackendTestDriver::cell_text(&self.driver, id)
    }
    fn presented(
        &mut self,
        id: WidgetId,
    ) -> aluminium_core::inspect::DriverResult<Vec<aluminium_core::inspect::PresentedFrame>> {
        BackendTestDriver::presented(&mut self.driver, id)
    }
    fn frame_times(
        &mut self,
    ) -> aluminium_core::inspect::DriverResult<Vec<aluminium_core::inspect::FrameTime>> {
        BackendTestDriver::frame_times(&mut self.driver)
    }
    // The native table (W6-G).
    fn table_rows(
        &self,
        id: WidgetId,
    ) -> aluminium_core::inspect::DriverResult<Vec<aluminium_core::inspect::TableRowSnapshot>> {
        BackendTestDriver::table_rows(&self.driver, id)
    }
    fn table_selection(
        &self,
        id: WidgetId,
    ) -> aluminium_core::inspect::DriverResult<aluminium_core::inspect::TableSelectionSnapshot>
    {
        BackendTestDriver::table_selection(&self.driver, id)
    }
    fn scroll_table(&mut self, id: WidgetId, top: u32) -> aluminium_core::inspect::DriverResult {
        BackendTestDriver::scroll_table(&mut self.driver, id, top)
    }
    fn table_rows_in_view(&self, id: WidgetId) -> aluminium_core::inspect::DriverResult<Vec<u32>> {
        BackendTestDriver::table_rows_in_view(&self.driver, id)
    }
    fn click_table_row(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: aluminium_core::Modifiers,
    ) -> aluminium_core::inspect::DriverResult {
        BackendTestDriver::click_table_row(&mut self.driver, id, index, modifiers)
    }
}

impl TestDriverExt for NativeDriver {
    /// The alerts on screen for `window`: its sheet's and the app-modal
    /// one's (`MacosTestDriver::alert_titles`).
    fn alert_titles(&self, window: WindowId) -> Option<Vec<String>> {
        Some(self.driver.alert_titles(window))
    }

    /// The context menu held over `window`, as it was on screen
    /// (`MacosTestDriver::held_context_menu_items`): AppKit cannot leave a
    /// menu open while a test goes on.
    fn context_menu_items(&self, window: WindowId) -> Option<Option<Vec<String>>> {
        Some(self.driver.held_context_menu_items(window))
    }

    fn wheel(&mut self, window: WindowId, at: (f32, f32), notches: i32) -> Result<(), String> {
        self.driver.wheel(window, at, notches)
    }

    fn watch_context_menus(&mut self) -> Result<(), String> {
        self.menu_before = self.driver.last_context_menu();
        Ok(())
    }

    /// The last menu AppKit tracked (`MacosTestDriver::last_context_menu`),
    /// if it is not the one from before: that one is kept alive here, so a
    /// new menu cannot have its address.
    fn opened_context_menu(&mut self) -> Result<Option<Vec<String>>, String> {
        let menu = self.driver.last_context_menu().filter(|menu| {
            let before = self.menu_before.as_ref();
            !before.is_some_and(|before| std::ptr::eq(&**before, &**menu))
        });
        Ok(menu.map(|menu| {
            menu.itemArray()
                .iter()
                .filter(|item| !item.isSeparatorItem())
                .map(|item| {
                    let submenu = if item.hasSubmenu() { " ▸" } else { "" };
                    format!("{}{submenu}", item.title())
                })
                .collect()
        }))
    }

    /// The metrics the backend's core lays out with (`UiCore::metrics`).
    fn installed_metrics(&self) -> Option<std::rc::Rc<dyn aluminium_core::PlatformMetrics>> {
        Some(self.driver.core().metrics())
    }

    /// AppKit converts the widget's bounds (`convertRect:toView:`) into
    /// the coordinate space of the top-level frames: that of the superview
    /// of the outermost widget view above it. The conversion counts each
    /// clip view's scroll offset and where a split view placed its panes.
    fn window_frame(&self, id: WidgetId) -> Option<Result<aluminium_core::Rect, String>> {
        let view = self.driver.view(id)?;
        let widgets: Vec<Retained<NSView>> = self
            .driver
            .widget_ids()
            .into_iter()
            .filter_map(|w| self.driver.view(w))
            .collect();
        let is_widget = |v: &NSView| widgets.iter().any(|w| std::ptr::eq(&**w, v));
        let mut outermost = view.clone();
        // SAFETY: `superview` is a weak property; every view here is
        // retained, and nothing runs that could change the hierarchy.
        let mut up = unsafe { view.superview() };
        while let Some(ancestor) = up {
            if is_widget(&ancestor) {
                outermost = ancestor.clone();
            }
            // SAFETY: as above.
            up = unsafe { ancestor.superview() };
        }
        // SAFETY: as above.
        let Some(base) = (unsafe { outermost.superview() }) else {
            return Some(Err(format!("{id}'s view is not in a window")));
        };
        let r = view.convertRect_toView(view.bounds(), Some(&base));
        let y = if base.isFlipped() {
            r.origin.y
        } else {
            base.bounds().size.height - r.origin.y - r.size.height
        };
        Some(Ok(aluminium_core::Rect::new(
            r.origin.x as f32,
            y as f32,
            r.size.width as f32,
            r.size.height as f32,
        )))
    }

    /// The messages the page received, from the driver's
    /// `page_messages(&self, WidgetId) -> Option<Vec<String>>` by name: not
    /// read back until the backend's bridge logs them.
    fn web_messages(&self, id: WidgetId) -> Option<Vec<String>> {
        #[allow(unused_imports)]
        use super::hooks::DriverHooks as _;
        self.driver.page_messages(id)
    }

    /// The failures the backend reported, waiting for a load to give up.
    fn web_failures(
        &mut self,
        id: WidgetId,
        at_least: u32,
        timeout: std::time::Duration,
    ) -> Option<u32> {
        let driver = &mut self.driver;
        driver.pump_until(timeout, |d| {
            d.web_view_failures_reported(id).unwrap_or(0) >= at_least
        });
        // A failure more than asked for arrives too.
        driver.pump(std::time::Duration::from_millis(200));
        driver.web_view_failures_reported(id)
    }

    /// The URLs `OpenUrl` asked to open, as the driver recorded them
    /// (never opened).
    fn opened_urls(&self) -> Result<Vec<String>, String> {
        super::hooks::opened_urls_by_name!(self.driver)
    }

    /// The content view's bounds less `contentLayoutRect` (what AppKit
    /// says content can use unobscured), in whole half-points: the insets
    /// the backend reports for a full-size-content window.
    fn window_insets(&self, window: WindowId) -> Option<aluminium_core::WindowInsets> {
        let native = self.driver.window(window)?;
        let content = native.contentView()?;
        let bounds = content.frame();
        let layout = native.contentLayoutRect();
        let top = bounds.size.height - (layout.origin.y + layout.size.height);
        let leading = layout.origin.x - bounds.origin.x;
        let trailing = bounds.size.width - (layout.origin.x + layout.size.width);
        let clean = |v: f64| (v.max(0.0) * 2.0).round() as f32 / 2.0;
        Some(aluminium_core::WindowInsets::new(
            clean(top),
            clean(leading),
            clean(trailing),
        ))
    }

    /// Whether AppKit shows the widget's view within its clip views:
    /// its `visibleRect` is not empty.
    fn scrolled_into_view(&self, id: WidgetId) -> Option<bool> {
        let view = self.driver.view(id)?;
        let Some(scroll) = view.enclosingScrollView() else {
            // Not in a scroll view: nothing scrolls it out of view.
            return Some(true);
        };
        let document = scroll.documentView()?;
        let shown = scroll.documentVisibleRect();
        let frame = view.convertRect_toView(view.bounds(), Some(&document));
        let overlap = |a0: f64, a1: f64, b0: f64, b1: f64| a0 < b1 && b0 < a1;
        Some(
            overlap(
                frame.origin.x,
                frame.origin.x + frame.size.width,
                shown.origin.x,
                shown.origin.x + shown.size.width,
            ) && overlap(
                frame.origin.y,
                frame.origin.y + frame.size.height,
                shown.origin.y,
                shown.origin.y + shown.size.height,
            ),
        )
    }

    /// What the backend declared to its core, for the shadow.
    fn capabilities(&self) -> Option<aluminium_core::Capabilities> {
        Some(self.driver.core().capabilities())
    }

    fn controls_animate(&self) -> bool {
        true
    }
    fn held_environment(&self) -> Option<aluminium_core::Environment> {
        self.held
    }

    /// The widgets the driver's core holds, in its own numbering.
    fn core_order(&self) -> Option<crate::driver::CoreOrder> {
        Some(self.driver.core().document_order())
    }

    /// Resize with `setContentSize:` (AppKit then sends `windowDidResize:`
    /// to the backend's delegate) and close with `performClose:`, the
    /// close button's action (the delegate's `windowShouldClose:` asks the
    /// core).
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        let Some(native) = self.driver.window(window) else {
            return;
        };
        match action {
            WindowAction::Resize { width, height } => {
                native.setContentSize(NSSize::new(f64::from(*width), f64::from(*height)));
            }
            WindowAction::RequestClose => native.performClose(None),
        }
    }

    fn window_content_limit(&self, window: WindowId) -> Option<(f32, f32)> {
        let native = self.driver.window(window)?;
        let area = native.screen()?.visibleFrame();
        let size = native.contentRectForFrameRect(area).size;
        Some((size.width as f32, size.height as f32))
    }

    fn window(&self, window: WindowId) -> WindowReadback {
        match self.driver.window(window) {
            Some(native) => {
                let content = native.contentRectForFrameRect(native.frame());
                WindowReadback::Native {
                    title: native.title().to_string(),
                    width: content.size.width as f32,
                    height: content.size.height as f32,
                    open: native.isVisible(),
                }
            }
            None => WindowReadback::Native {
                title: String::new(),
                width: 0.0,
                height: 0.0,
                open: false,
            },
        }
    }

    /// Run the real event loop for that long, so timers fire on their own:
    /// the one time they do in a capture (`steady_for_capture`).
    fn advance(&mut self, ms: u64) {
        let held = self.driver.timers_held();
        self.driver.hold_timers(false);
        self.driver.run_for(Duration::from_millis(ms));
        self.driver.hold_timers(held);
    }

    /// Every widget whose `NSView` is in one of `windows`, parented to the
    /// nearest ancestor view that is another widget's (a scroll's content
    /// when that widget is a scroll), or to the window when there is none.
    fn native_tree(&self, windows: &[WindowId]) -> Option<Vec<(WidgetId, Option<NativeParent>)>> {
        let views: Vec<(WidgetId, Retained<NSView>)> = self
            .driver
            .widget_ids()
            .into_iter()
            .filter_map(|id| Some((id, self.driver.view(id)?)))
            .collect();
        let owner = |view: &NSView| {
            views
                .iter()
                .find(|(_, v)| std::ptr::eq(&**v, view))
                .map(|(id, _)| *id)
        };
        let natives: Vec<(WindowId, Retained<NSWindow>)> = windows
            .iter()
            .filter_map(|&w| Some((w, self.driver.window(w)?)))
            .collect();
        let mut out = Vec::new();
        for (id, view) in &views {
            // SAFETY: `superview` is a weak property; every view here is
            // retained, and nothing runs that could change the hierarchy.
            let mut up = unsafe { view.superview() };
            // The view the walk came up through, below `up`.
            let mut below: Retained<NSView> = view.clone();
            let parent = loop {
                let Some(ancestor) = up else {
                    let window = view.window();
                    break natives
                        .iter()
                        .find(|(_, n)| window.as_deref().is_some_and(|w| std::ptr::eq(w, &**n)))
                        .map(|(w, _)| NativeParent::Window(*w));
                };
                if let Some(parent) = owner(&ancestor) {
                    // Only a widget inside one of the windows counts.
                    let in_windows = view
                        .window()
                        .is_some_and(|w| natives.iter().any(|(_, n)| std::ptr::eq(&*w, &**n)));
                    let kind = self.driver.snapshot(parent).map(|s| s.kind);
                    break in_windows.then_some(match kind {
                        Some(WidgetKind::Scroll) => NativeParent::ScrollContent(parent),
                        // A split view's panes are its subviews, in order:
                        // the pane is the one the walk came up through.
                        Some(WidgetKind::SplitView) => {
                            let panes = ancestor.subviews();
                            match panes.iter().position(|p| std::ptr::eq(&*p, &*below)) {
                                Some(pane) => NativeParent::SplitPane {
                                    split: parent,
                                    pane: pane as u32,
                                },
                                None => NativeParent::SurfaceContent(parent),
                            }
                        }
                        _ => NativeParent::SurfaceContent(parent),
                    });
                }
                below = ancestor.clone();
                // SAFETY: as above.
                up = unsafe { ancestor.superview() };
            };
            if let Some(parent) = parent {
                out.push((*id, Some(parent)));
            }
        }
        Some(out)
    }

    /// The backend driver's capture, or, while it has none, the content
    /// view rendered in process with `cacheDisplayInRect:toBitmapImageRep:`
    /// at the window's backing scale (`visual::capture::driver_first`).
    /// The capture changes no state: focus stays where it is (no
    /// first-responder change, no blur), and a focused text view's caret,
    /// which blinks, is drawn transparent for the capture only.
    fn capture(&mut self, window: WindowId) -> Result<crate::visual::Image, String> {
        let native = self
            .driver
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let responder = native.firstResponder();
        let text = responder
            .as_deref()
            .and_then(|r| r.downcast_ref::<objc2_app_kit::NSTextView>());
        let caret = text.map(|text| {
            let colour = text.insertionPointColor();
            text.setInsertionPointColor(Some(&objc2_app_kit::NSColor::clearColor()));
            text.setNeedsDisplay(true);
            colour
        });
        let view = native
            .contentView()
            .ok_or("the window has no content view")?;
        // macOS 26's scroll edge effect (`NSScrollPocket`, under a
        // full-size content view's title bar) is a live backdrop with
        // portal layers; while it is active, the scroll view's content
        // caches as nothing. Hide it for the capture only, then restore it.
        let mut pockets = Vec::new();
        scroll_pockets(&view, &mut pockets);
        for pocket in &pockets {
            pocket.setHidden(true);
        }
        view.displayIfNeeded();
        // The backend's own capture first; the test kit's rendering only
        // when it has none (`visual::capture`). Both inside the caret and
        // pocket hiding above.
        let scale = native.backingScaleFactor() as f32;
        let image = crate::visual::capture::driver_first(
            &self.driver,
            window,
            scale,
            "cacheDisplayInRect",
            || {
                let bounds = view.bounds();
                let cached = cache_display(&view, bounds);
                // If the content view's cache drew nothing, render the
                // window's frame view (which holds the content view and
                // the title bar's views) and crop it to the content.
                match cached {
                    Ok(image) if !image.is_blank() => Ok(image),
                    // SAFETY: `superview` is a weak property; the content
                    // view is in the window for the whole capture.
                    first => match unsafe { view.superview() } {
                        Some(frame) => {
                            let rect = view.convertRect_toView(bounds, Some(&frame));
                            cache_display(&frame, rect).or(first)
                        }
                        None => first,
                    },
                }
            },
        );
        for pocket in &pockets {
            pocket.setHidden(false);
        }
        if let (Some(text), Some(colour)) = (text, caret) {
            text.setInsertionPointColor(Some(&colour));
            text.setNeedsDisplay(true);
        }
        let mut image = image?;
        if image.is_blank() {
            // Nothing drew: an error, not an image, with what is there.
            let mut tree = String::new();
            describe_views(&view, 0, &mut tree);
            return Err(format!(
                "AppKit drew nothing into the capture ({:.2}% one colour); the content view:\n{tree}",
                image.dominant_share() * 100.0
            ));
        }
        // No view draws the window's backdrop (the window server does), so
        // the cached bitmap is transparent wherever the views leave it
        // showing: a light window hides that, a dark one does not.
        // Composite over the window's background colour, resolved in the
        // window's effective appearance, as it appears on screen.
        image.flatten_over(background_of(&native));
        // A sheet (a held alert) is a window of its own over this one: draw
        // it where it is on screen, as a user sees the window.
        if let Some(sheet) = native.attachedSheet() {
            draw_sheet(&mut image, &native, &view, &sheet)?;
        }
        // A held context menu, where it was on screen.
        if let Some((menu, at)) = self.driver.held_context_menu_image(window) {
            let top = crate::visual::Image {
                width: menu.width,
                height: menu.height,
                scale: image.scale,
                pixels: menu.rgba,
                source: None,
            };
            let (x, y) = screen_to_capture(&native, &view, at);
            image.draw_over(&top, x, y);
        }
        Ok(image)
    }

    hooked_methods!(driver, before_input = make_key_before_key_press);
}

/// The visible views of macOS 26's scroll edge effect under `view`: each
/// scroll view's `NSScrollPocket` and its backdrop (AppKit's private
/// classes, matched by name; none before macOS 26).
fn scroll_pockets(
    view: &objc2_app_kit::NSView,
    out: &mut Vec<objc2::rc::Retained<objc2_app_kit::NSView>>,
) {
    for sub in view.subviews().iter() {
        let name = sub.class().name().to_string_lossy().into_owned();
        if name.contains("NSScrollPocket") {
            if !sub.isHidden() {
                out.push(sub.clone());
            }
        } else {
            scroll_pockets(&sub, out);
        }
    }
}

/// Draw `sheet`, rendered from its frame view, over `image` (the capture
/// of `window`'s content view `content`) where it sits on screen.
fn draw_sheet(
    image: &mut crate::visual::Image,
    window: &objc2_app_kit::NSWindow,
    content: &objc2_app_kit::NSView,
    sheet: &objc2_app_kit::NSWindow,
) -> Result<(), String> {
    let sheet_content = sheet.contentView().ok_or("the sheet has no content view")?;
    // SAFETY: `superview` is a weak property; the sheet is on screen.
    let frame_view = unsafe { sheet_content.superview() }.unwrap_or(sheet_content);
    let mut top = aluminium_macos::MacosTestDriver::without_glass(&frame_view, || {
        cache_display(&frame_view, frame_view.bounds())
    })?;
    // An alert's window is clear behind its material; the material's
    // opaque fallback is the window background, as under its parent.
    top.flatten_over(background_of(window));
    let (x, y) = screen_to_capture(window, content, sheet.frame());
    image.draw_over(&top, x, y);
    Ok(())
}

/// Where the top-left corner of `at` (a frame on screen, AppKit's
/// bottom-left origin) falls in a capture of `window`'s content view
/// `content`, in device pixels.
fn screen_to_capture(
    window: &objc2_app_kit::NSWindow,
    content: &objc2_app_kit::NSView,
    at: objc2_foundation::NSRect,
) -> (i64, i64) {
    let on_screen = window.convertRectToScreen(content.convertRect_toView(content.bounds(), None));
    let scale = window.backingScaleFactor();
    let x = (at.origin.x - on_screen.origin.x) * scale;
    let y = ((on_screen.origin.y + on_screen.size.height) - (at.origin.y + at.size.height)) * scale;
    (x.round() as i64, y.round() as i64)
}

/// `rect` of `view` rendered with `cacheDisplayInRect:toBitmapImageRep:`.
fn cache_display(
    view: &objc2_app_kit::NSView,
    rect: objc2_foundation::NSRect,
) -> Result<crate::visual::Image, String> {
    let rep = view
        .bitmapImageRepForCachingDisplayInRect(rect)
        .ok_or("AppKit gave no bitmap for the view")?;
    view.cacheDisplayInRect_toBitmapImageRep(rect, &rep);
    image_of(&rep, rect.size.width as f32)
}

/// `view` and its subviews, four levels deep, one per line: class, frame,
/// and whether hidden, its alpha and whether it has a layer.
fn describe_views(view: &objc2_app_kit::NSView, depth: usize, out: &mut String) {
    use std::fmt::Write as _;
    let f = view.frame();
    let _ = writeln!(
        out,
        "{:indent$}{} [{:.0},{:.0} {:.0}x{:.0}] hidden={} alpha={:.2} layer={}",
        "",
        view.class().name().to_string_lossy(),
        f.origin.x,
        f.origin.y,
        f.size.width,
        f.size.height,
        view.isHidden(),
        view.alphaValue(),
        view.wantsLayer(),
        indent = depth * 2
    );
    if depth >= 4 {
        return;
    }
    for sub in view.subviews().iter() {
        describe_views(&sub, depth + 1, out);
    }
}

/// The window's background colour in sRGB, resolved in its effective
/// appearance (a dynamic system colour has no components until then).
fn background_of(window: &objc2_app_kit::NSWindow) -> [u8; 3] {
    use objc2_app_kit::{NSAppearanceCustomization, NSColorSpace};
    let appearance = window.effectiveAppearance();
    // SAFETY: AppKit's current-appearance global, set and restored on the
    // main thread around one colour conversion. The deprecated setter is
    // the block-free form of `performAsCurrentDrawingAppearance:`.
    #[allow(deprecated)]
    let previous = unsafe {
        let previous = NSAppearance::currentAppearance();
        NSAppearance::setCurrentAppearance(Some(&appearance));
        previous
    };
    let rgb = window
        .backgroundColor()
        .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
        .map(|c| {
            let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            [
                byte(c.redComponent()),
                byte(c.greenComponent()),
                byte(c.blueComponent()),
            ]
        })
        .unwrap_or([255, 255, 255]);
    #[allow(deprecated)]
    unsafe {
        NSAppearance::setCurrentAppearance(previous.as_deref());
    }
    rgb
}

/// Copy an 8-bit RGBA bitmap out of `rep` (whose width is `points` wide),
/// un-premultiplying it.
fn image_of(
    rep: &objc2_app_kit::NSBitmapImageRep,
    points: f32,
) -> Result<crate::visual::Image, String> {
    use objc2_app_kit::NSBitmapFormat;
    let (w, h) = (rep.pixelsWide() as usize, rep.pixelsHigh() as usize);
    let (spp, bpp, stride) = (
        rep.samplesPerPixel() as usize,
        rep.bitsPerPixel() as usize,
        rep.bytesPerRow() as usize,
    );
    let format = rep.bitmapFormat();
    if bpp != 32 || !(spp == 4 || spp == 3) {
        return Err(format!(
            "unsupported bitmap: {bpp} bits, {spp} samples per pixel"
        ));
    }
    // SAFETY: the rep owns `stride * h` bytes of planar-free pixel data.
    let data = unsafe { std::slice::from_raw_parts(rep.bitmapData(), stride * h) };
    let alpha_first = format.contains(NSBitmapFormat::AlphaFirst);
    let premultiplied = !format.contains(NSBitmapFormat::AlphaNonpremultiplied);
    let mut pixels = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let p = &data[y * stride + x * 4..y * stride + x * 4 + 4];
            let (r, g, b, a) = match (alpha_first, spp) {
                (_, 3) => (p[0], p[1], p[2], 255),
                (true, _) => (p[1], p[2], p[3], p[0]),
                (false, _) => (p[0], p[1], p[2], p[3]),
            };
            let un = |c: u8| {
                if premultiplied && a > 0 && a < 255 {
                    ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8
                } else {
                    c
                }
            };
            pixels.extend_from_slice(&[un(r), un(g), un(b), a]);
        }
    }
    Ok(crate::visual::Image {
        width: w as u32,
        height: h as u32,
        scale: if points > 0.0 { w as f32 / points } else { 1.0 },
        pixels,
        source: None,
    })
}

/// How long each activation attempt waits for the window to become key,
/// in order. AppKit activates asynchronously, and a machine in interactive
/// use (or a busy CI runner) can take well over the driver's own 300 ms.
const KEY_WINDOW_WAITS: [Duration; 4] = [
    Duration::from_millis(300),
    Duration::from_millis(600),
    Duration::from_millis(1200),
    Duration::from_millis(2400),
];

impl NativeDriver {
    /// Before a key press, make its window key, retrying the activation
    /// with longer waits ([`KEY_WINDOW_WAITS`]). The driver's `key_press`
    /// tries once for 300 ms and fails with "could not become key"; that
    /// flaked on CI's macOS runner and on a Mac in use. Never handles the
    /// input itself: the press still goes through `key_press`, which then
    /// finds the window key (or fails as before, after about 4.5 s).
    fn make_key_before_key_press(&mut self, input: &crate::Input) -> Option<Result<(), String>> {
        if let crate::Input::Key { window, .. } = input {
            make_key(&mut self.driver, *window, &KEY_WINDOW_WAITS);
        }
        None
    }
}

/// Activate the app and order `window` front as key, retrying after each
/// wait in `waits` until it is key. Returns whether it became key.
fn make_key(driver: &mut MacosTestDriver, window: WindowId, waits: &[Duration]) -> bool {
    let Some(native) = driver.window(window) else {
        return false;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    for wait in waits {
        if native.isKeyWindow() {
            return true;
        }
        // Not the cooperative `activate` (macOS 14): it declines while
        // another app is frontmost, which a test run usually has.
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        native.makeKeyAndOrderFront(None);
        driver.pump(*wait);
    }
    native.isKeyWindow()
}
