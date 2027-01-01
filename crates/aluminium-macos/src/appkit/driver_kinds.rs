//! The test driver's side of WS-4 Phase E: status items, quitting and
//! reopening, the clipboard and URLs, web views and log views.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::DriverResult;
use aluminium_core::protocol::{Icon, PointerButton, StatusItemId, WidgetId, WindowId};
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSMenu, NSStatusItem, NSView,
};
use objc2_core_graphics::{CGEvent, CGScrollEventUnit};
use objc2_foundation::{NSPoint, NSRunLoop, NSRunLoopCommonModes, NSTimer};

use super::driver::MacosTestDriver;
use super::log_view::LogStats;
use super::widget::NativeWidget;

/// An armed answer to a status item menu: what to do while it is open (if
/// anything), then the item to choose (`None` dismisses it).
pub(super) struct StatusMenuAnswer {
    during: Option<Box<dyn FnOnce()>>,
    path: Option<Vec<String>>,
    /// The test answers the menu itself.
    act: Option<Box<dyn FnMut() -> bool>>,
}

/// How long AppKit may take to finish a wheel's scroll.
const WHEEL_REST: Duration = Duration::from_millis(250);

impl MacosTestDriver {
    /// The colours the colour well `id` reported since the last call, and
    /// whether each was final.
    pub fn take_color_reports(&self, id: WidgetId) -> Vec<(aluminium_core::Rgba, bool)> {
        let well = match self
            .shared
            .state
            .borrow()
            .widgets
            .get(&id)
            .map(|e| &e.widget)
        {
            Some(super::widget::NativeWidget::ColorWell(well)) => well.clone(),
            _ => panic!("{id} is no colour well"),
        };
        well.take_told()
    }

    // ---- status items, quitting, reopening -------------------------------

    /// The native status item the core shows as `id`.
    pub fn status_item(&self, id: StatusItemId) -> Option<Retained<NSStatusItem>> {
        self.shared.status_item(id)
    }

    /// Ids of the status items on screen, ascending.
    pub fn status_item_ids(&self) -> Vec<StatusItemId> {
        let mut ids: Vec<StatusItemId> = self
            .shared
            .services
            .borrow()
            .status_items
            .items
            .keys()
            .copied()
            .collect();
        ids.sort();
        ids
    }

    /// Arm the answer to the next status item menu that opens: the titles
    /// of the item to choose (submenus, then the item), or `None` to
    /// dismiss it. A menu opened with nothing armed is dismissed.
    pub fn respond_to_next_status_menu(&mut self, path: Option<Vec<String>>) {
        self.status_menu_answers.push_back(StatusMenuAnswer {
            during: None,
            path,
            act: None,
        });
    }

    /// Arm the answer to the next status item menu that opens, as
    /// [`respond_to_next_status_menu`](Self::respond_to_next_status_menu),
    /// but first run `during` inside the menu's tracking loop and let what
    /// it posts (a `UiHandle` setter, say) run there: the user still has
    /// the menu open as the app changes what it shows.
    pub fn respond_to_next_status_menu_after(
        &mut self,
        path: Option<Vec<String>>,
        during: impl FnOnce() + 'static,
    ) {
        self.status_menu_answers.push_back(StatusMenuAnswer {
            during: Some(Box::new(during)),
            path,
            act: None,
        });
    }

    /// Arm the answer to the next status item menu that opens: `act` gives
    /// it itself, as the user would, through events or accessibility. It
    /// runs in the menu's tracking loop, every 50 ms, until it returns
    /// `true`; the menu then stays open until what `act` did closes it.
    pub fn act_on_next_status_menu(&mut self, act: impl FnMut() -> bool + 'static) {
        self.status_menu_answers.push_back(StatusMenuAnswer {
            during: None,
            path: None,
            act: Some(Box::new(act)),
        });
    }

    /// The native menu of status item `id`.
    pub fn status_item_menu(&self, id: StatusItemId) -> Option<Retained<NSMenu>> {
        self.status_item(id)?.menu(self.mtm)
    }

    /// The window and title of the alert on screen that blocks the whole
    /// app (one with no window, or a `BlockApp` one), if one is.
    pub fn app_alert(&self) -> Option<(Retained<objc2_app_kit::NSWindow>, String)> {
        self.shared.app_alert()
    }

    /// Press the button titled `title` of the app alert on screen, as a
    /// click does.
    pub fn press_app_alert_button(&mut self, title: &str) -> DriverResult {
        let (window, _) = self.app_alert().ok_or("no app alert is on screen")?;
        self.press_panel_button(&window, title)
    }

    /// The `NonBlocking` alerts on screen: each one's window (`None` with
    /// none), its panel and its title.
    pub fn notices(&self) -> Vec<(Option<WindowId>, Retained<objc2_app_kit::NSWindow>, String)> {
        self.shared.notices()
    }

    /// Press the button titled `title` of the alert in `window` (see
    /// [`notices`](Self::notices)), as a click does.
    pub fn press_panel_button(
        &mut self,
        window: &objc2_app_kit::NSWindow,
        title: &str,
    ) -> DriverResult {
        let content = window.contentView().ok_or("the alert has no content")?;
        let button = find_button(&content, title)
            .ok_or_else(|| format!("no button {title:?} in the alert"))?;
        // SAFETY: a button's own click, on the main thread.
        unsafe { button.performClick(None) };
        self.pump_slice(Duration::from_millis(50));
        Ok(())
    }

    /// Click status item `id` with a mouse press and release on its
    /// button, delivered to the status bar window as AppKit delivers a
    /// user's. An item with a menu must open it (answered as armed with
    /// [`respond_to_next_status_menu`](Self::respond_to_next_status_menu));
    /// one without must reach its action.
    pub(super) fn click_status_item_natively(
        &mut self,
        id: StatusItemId,
        button: PointerButton,
    ) -> DriverResult {
        let item = self
            .status_item(id)
            .ok_or_else(|| format!("no status item {id:?}"))?;
        let control = item
            .button(self.mtm)
            .ok_or("the status item has no button")?;
        let window = control.window().ok_or("the status item is not on screen")?;
        let (down, up) = match button {
            PointerButton::Secondary => (NSEventType::RightMouseDown, NSEventType::RightMouseUp),
            PointerButton::Middle => (NSEventType::OtherMouseDown, NSEventType::OtherMouseUp),
            _ => (NSEventType::LeftMouseDown, NSEventType::LeftMouseUp),
        };
        let centre = control.convertPoint_toView(
            NSPoint::new(
                control.bounds().size.width / 2.0,
                control.bounds().size.height / 2.0,
            ),
            None,
        );
        let event = |kind| {
            NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,
                centre,
                NSEventModifierFlags::empty(),
                0.0,
                window.windowNumber(),
                None,
                0,
                1,
                1.0,
            )
            .ok_or_else(|| "no mouse event".to_string())
        };
        let (down, up) = (event(down)?, event(up)?);
        // An item with a menu opens it in a tracking loop inside the press:
        // a timer in the loop's mode answers it. One without a menu tracks
        // the press until the release, which is posted for that loop.
        let menu = item.menu(self.mtm);
        let opened = Rc::new(Cell::new(false));
        let timer = menu.as_ref().map(|menu| {
            let answer = self
                .status_menu_answers
                .pop_front()
                .unwrap_or(StatusMenuAnswer {
                    during: None,
                    path: None,
                    act: None,
                });
            answer_menu(menu.clone(), answer, opened.clone())
        });
        let before = self.shared.state.borrow().dispatches;
        let app = NSApplication::sharedApplication(self.mtm);
        // The system places a status item's window in the menu bar; it may
        // not (a hidden or full menu bar, or an unbundled process the user
        // has not allowed in it), leaving it zero-sized off screen, where
        // no mouse event can reach the button.
        let placed = window.frame().size.height > 0.0 && window.isVisible();
        if placed {
            if menu.is_none() {
                app.postEvent_atStart(&up, false);
            }
            window.sendEvent(&down);
        } else {
            // Fall back to the button's own `performClick:`, which opens
            // the menu or sends the action as a click does, with the
            // release dequeued first so it is the app's current event, as
            // it is for a real click.
            app.postEvent_atStart(&up, true);
            let _ = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                mask_for(up.r#type()),
                None,
                // SAFETY: an immutable NSString constant from Foundation.
                unsafe { objc2_foundation::NSDefaultRunLoopMode },
                true,
            );
            // SAFETY: the button's own click, on the main thread.
            unsafe { control.performClick(None) };
        }
        if let Some(timer) = timer {
            timer.invalidate();
        }
        self.pump_slice(Duration::from_millis(50));
        let reported = self.shared.state.borrow().dispatches != before;
        match &menu {
            Some(_) if !opened.get() => Err("the status item's menu did not open".into()),
            None if !reported && button == PointerButton::Primary => {
                Err("the status item's click reached no action".into())
            }
            _ => Ok(()),
        }
    }

    /// Ask the app to quit as `applicationShouldTerminate:` does (calling
    /// `terminate:` itself would end the test process). Returns whether
    /// it quit.
    pub(super) fn simulate_quit_natively(&mut self) -> bool {
        let app = NSApplication::sharedApplication(self.mtm);
        // SAFETY: `delegate` returns the application delegate or nil.
        let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![&*app, delegate] };
        let Some(delegate) = delegate else {
            return false;
        };
        // SAFETY: the backend's delegate implements
        // `applicationShouldTerminate:`.
        let reply: objc2_app_kit::NSApplicationTerminateReply =
            unsafe { msg_send![&*delegate, applicationShouldTerminate: &*app] };
        reply == objc2_app_kit::NSApplicationTerminateReply::TerminateNow
    }

    /// Ask the app to reopen as a click on its Dock icon does: AppKit
    /// calls the delegate's `applicationShouldHandleReopen:…` with
    /// whether any window is visible.
    pub(super) fn simulate_reopen_natively(&mut self) {
        let app = NSApplication::sharedApplication(self.mtm);
        let visible = app.windows().iter().any(|w| w.isVisible());
        // SAFETY: `delegate` returns the application delegate or nil.
        let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![&*app, delegate] };
        if let Some(delegate) = delegate {
            // SAFETY: the backend's delegate implements the method.
            let _: bool = unsafe {
                msg_send![&*delegate, applicationShouldHandleReopen: &*app, hasVisibleWindows: visible]
            };
        }
    }

    // ---- clipboard and URLs ------------------------------------------------

    /// The text on the pasteboard the backend writes: the driver's private
    /// one (see `services.rs`).
    pub(super) fn pasteboard_text(&self) -> Option<String> {
        self.shared.services.borrow().clipboard_text()
    }

    /// URLs `OpenUrl` asked to open, in order (recorded, never opened).
    pub fn opened_urls(&self) -> Vec<String> {
        self.shared.services.borrow().opened_urls()
    }

    /// Whether the running system can draw `icon` as an SF Symbol.
    pub fn has_sf_symbol(icon: Icon) -> bool {
        super::icons::sf_symbol(icon)
            .and_then(|name| super::icons::symbol_image(name, None, None))
            .is_some()
    }

    /// The SF Symbol name this backend maps `icon` to.
    pub fn sf_symbol_name(icon: Icon) -> Option<&'static str> {
        super::icons::sf_symbol(icon)
    }

    /// Whether LaunchServices has an app to open `url` with, resolved for
    /// exactly the `NSURL` that `OpenUrl` would pass to
    /// `-[NSWorkspace openURL:]` (nothing is opened).
    pub fn url_has_handler(url: &str) -> bool {
        super::services::ns_url(url).is_some_and(|ns| {
            objc2_app_kit::NSWorkspace::sharedWorkspace()
                .URLForApplicationToOpenURL(&ns)
                .is_some()
        })
    }

    // ---- web views -----------------------------------------------------------

    /// Run `script` in web view `id`'s page and return its result as a
    /// string (`String(result)`), pumping the loop until WebKit answers or
    /// `timeout` passes.
    pub fn evaluate_js(
        &mut self,
        id: WidgetId,
        script: &str,
        timeout: Duration,
    ) -> Result<String, String> {
        let view = self
            .with_web_view(id)
            .ok_or_else(|| format!("{id} is not a web view"))?;
        let result: Rc<std::cell::RefCell<Option<Result<String, String>>>> = Rc::default();
        let slot = result.clone();
        aluminium_apple_web::script_result(&view, script, move |answer| {
            *slot.borrow_mut() = Some(answer);
        });
        let deadline = Instant::now() + timeout;
        while result.borrow().is_none() && Instant::now() < deadline {
            self.pump_slice(Duration::from_millis(10));
        }
        let answer = result.borrow_mut().take();
        answer.unwrap_or_else(|| Err("the script did not finish in time".into()))
    }

    /// Pump until `done` holds or `timeout` passes; returns whether it held.
    pub fn pump_until(&mut self, timeout: Duration, mut done: impl FnMut(&Self) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if done(self) {
                return true;
            }
            self.pump_slice(Duration::from_millis(10));
        }
        done(self)
    }

    /// The URL web view `id` shows, as WebKit reports it.
    pub fn web_view_url(&self, id: WidgetId) -> Option<String> {
        let view = self.with_web_view(id)?;
        // SAFETY: a plain property read on the main thread.
        unsafe { view.URL() }
            .and_then(|u| u.absoluteString())
            .map(|s| aluminium_apple_web::page_text(&s))
    }

    /// Whether web view `id` is loading a page, as WebKit reports it.
    pub fn web_view_loading(&self, id: WidgetId) -> Option<bool> {
        let view = self.with_web_view(id)?;
        // SAFETY: a plain property read on the main thread.
        Some(unsafe { view.isLoading() })
    }

    /// How many load failures web view `id` has reported.
    pub fn web_view_failures_reported(&self, id: WidgetId) -> Option<u32> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::WebView(web)) => Some(web.failures_reported()),
            _ => None,
        }
    }

    /// Stand `calm` in for the minute a page must have been up, loaded,
    /// before the next end of its process begins a new row of restarts
    /// (`None`: the minute again). For tests that cannot wait a minute.
    pub fn set_web_view_calm(&mut self, calm: Option<Duration>) {
        super::web_view::set_calm(calm);
    }

    /// Last directory used for staging, including after the transfer ended.
    pub fn last_download_stage(&self) -> Option<std::path::PathBuf> {
        self.shared.state.borrow().last_download_stage.clone()
    }

    /// Transfers WebKit began, even if refused at the destination question.
    pub fn web_view_downloads_started(&self, id: WidgetId) -> Option<u64> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::WebView(web)) => Some(web.downloads_started()),
            _ => None,
        }
    }

    /// Live transfers plus outstanding download policies.
    pub fn web_view_download_slots_used(&self, id: WidgetId) -> Option<usize> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::WebView(web)) => Some(web.download_slots_used()),
            _ => None,
        }
    }

    /// Number of live transfers, including any waiting for response headers.
    pub fn web_view_downloads_live(&self, id: WidgetId) -> Option<usize> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::WebView(web)) => Some(web.downloads_live()),
            _ => None,
        }
    }

    /// A download can end a navigation without a page load or a refusal.
    pub fn web_view_downloads_ended(&self, id: WidgetId) -> Option<u64> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::WebView(web)) => Some(web.downloads_ended()),
            _ => None,
        }
    }

    /// Nor does a file that the download limits refuse load a page.
    pub fn web_view_missed_downloads_reported(&self, id: WidgetId) -> Option<u64> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::WebView(web)) => Some(web.missed_downloads_reported()),
            _ => None,
        }
    }

    /// How many navigations of web view `id`'s page the core refused.
    pub fn web_view_navigations_refused(&self, id: WidgetId) -> Option<u32> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::WebView(web)) => Some(web.navigations_refused()),
            _ => None,
        }
    }

    /// The outermost view of web view `id` (the `WKWebView`).
    fn with_web_view(&self, id: WidgetId) -> Option<Retained<objc2_web_kit::WKWebView>> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::WebView(web)) => Some(web.view.clone()),
            _ => None,
        }
    }

    // ---- log views -----------------------------------------------------------

    /// Log view `id`'s text, read from its text storage.
    pub fn log_text(&self, id: WidgetId) -> Option<String> {
        self.with_log(id, |log| log.string())
    }

    /// Log view `id`'s line count, as the core counts lines.
    pub fn log_line_count(&self, id: WidgetId) -> Option<usize> {
        self.with_log(id, |log| log.line_count())
    }

    /// The text storage operations log view `id` has seen.
    pub fn log_stats(&self, id: WidgetId) -> Option<LogStats> {
        self.with_log(id, |log| log.stats)
    }

    /// Whether log view `id` shows the end of its text.
    pub fn log_at_end(&self, id: WidgetId) -> Option<bool> {
        self.with_log(id, |log| log.at_end())
    }

    /// The vertical scroll offset of log view `id`.
    pub fn log_scroll_offset(&self, id: WidgetId) -> Option<f64> {
        self.with_log(id, |log| log.scroll.documentVisibleRect().origin.y)
    }

    /// The character at the top of log view `id`'s visible rect.
    pub fn log_top_line(&self, id: WidgetId) -> Option<String> {
        self.with_log(id, |log| {
            let visible = log.scroll.documentVisibleRect();
            let index = log
                .text
                .characterIndexForInsertionAtPoint(NSPoint::new(4.0, visible.origin.y + 6.0));
            let text = log.string();
            let units: Vec<u16> = text.encode_utf16().collect();
            let start = units[..index.min(units.len())]
                .iter()
                .rposition(|&u| u == u16::from(b'\n'))
                .map_or(0, |p| p + 1);
            let end = units[start..]
                .iter()
                .position(|&u| u == u16::from(b'\n'))
                .map_or(units.len(), |p| start + p);
            String::from_utf16_lossy(&units[start..end])
        })
    }

    /// Scroll log view `id` by `pixels` (positive: up, towards the start;
    /// negative: down) through the scroll view's own `scrollWheel:`, with
    /// the precise-delta wheel event a trackpad sends.
    pub fn log_scroll_wheel(&mut self, id: WidgetId, pixels: i32) -> Result<(), String> {
        let scroll: Retained<NSView> = self
            .with_log(id, |log| log.scroll.clone().into_super())
            .ok_or_else(|| format!("{id} is not a log view"))?;
        // Positive wheel deltas scroll towards the start.
        let cg = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 1, pixels, 0, 0)
            .ok_or("no scroll event")?;
        let event = NSEvent::eventWithCGEvent(&cg).ok_or("no NSEvent for the scroll")?;
        scroll.scrollWheel(&event);
        self.pump_slice(Duration::from_millis(20));
        Ok(())
    }

    /// Turn the mouse wheel `notches` (positive: up, towards the start)
    /// with the pointer at `(x, y)` in `window`'s content (top-left
    /// origin): wheel events with line deltas, as a mouse sends them,
    /// delivered through the window's `sendEvent:` to the view its own hit
    /// test finds there. Returns once the view is at rest (AppKit can
    /// animate a wheel's scroll).
    pub fn wheel(
        &mut self,
        window: aluminium_core::WindowId,
        (x, y): (f32, f32),
        notches: i32,
    ) -> Result<(), String> {
        let native = self
            .window(window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        // The core's coordinates are the root's (see `mouse_event`).
        let root: Retained<NSView> = match self.shared.state.borrow().windows.get(&window) {
            Some(entry) => entry.root.clone().into_super(),
            None => native.contentView().ok_or("no content view")?,
        };
        let at = root.convertPoint_toView(super::context_menu::view_point(&root, x, y), None);
        // CoreGraphics counts from the top of the screen with the menu bar.
        let top = objc2_app_kit::NSScreen::screens(self.mtm)
            .firstObject()
            .ok_or("no screen")?
            .frame()
            .size
            .height;
        for _ in 0..notches.unsigned_abs() {
            let lines = 3 * notches.signum();
            let event =
                CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Line, 1, lines, 0, 0)
                    .ok_or("no scroll event")?;
            // An `NSEvent` made from a `CGEvent` has no window, so its
            // location is the one on the screen, and the window's hit test
            // takes that for its own.
            CGEvent::set_location(Some(&event), NSPoint::new(at.x, top - at.y));
            let event = NSEvent::eventWithCGEvent(&event).ok_or("no NSEvent for the scroll")?;
            native.sendEvent(&event);
        }
        self.run_for(WHEEL_REST);
        Ok(())
    }

    fn with_log<T>(
        &self,
        id: WidgetId,
        f: impl FnOnce(&super::log_view::LogView) -> T,
    ) -> Option<T> {
        let st = self.shared.state.borrow();
        match st.widgets.get(&id).map(|e| &e.widget) {
            Some(NativeWidget::LogView(log)) => Some(f(log)),
            _ => None,
        }
    }
}

/// The event mask matching one event type.
fn mask_for(kind: NSEventType) -> objc2_app_kit::NSEventMask {
    objc2_app_kit::NSEventMask(1 << kind.0)
}

/// A timer that answers the status item menu on screen from inside its
/// tracking loop, as `context_menu.rs` answers context menus, and records
/// in `opened` that the menu was tracking. With something to do while the
/// menu is open, that runs first, and the choice a few ticks later, so
/// what it posted runs in the tracking loop.
fn answer_menu(
    menu: Retained<NSMenu>,
    answer: StatusMenuAnswer,
    opened: Rc<Cell<bool>>,
) -> Retained<NSTimer> {
    let StatusMenuAnswer { during, path, act } = answer;
    let act = std::cell::RefCell::new(act);
    // Ticks to wait after `during` ran, for what it posted to run.
    let wait = Cell::new(if during.is_some() { 4u32 } else { 0 });
    let during = Cell::new(during);
    let answer = RcBlock::new(move |timer: NonNull<NSTimer>| {
        opened.set(true);
        // Run with it taken: it may run the loop, and so this, again.
        let taken = act.borrow_mut().take();
        if let Some(mut taken) = taken {
            if taken() {
                // SAFETY: the timer is alive while its block runs.
                unsafe { timer.as_ref() }.invalidate();
            } else {
                act.replace(Some(taken));
            }
            return;
        }
        if let Some(during) = during.take() {
            during();
            return;
        }
        if wait.get() > 0 {
            wait.set(wait.get() - 1);
            return;
        }
        // SAFETY: the timer is alive while its block runs.
        unsafe { timer.as_ref() }.invalidate();
        let target = path
            .as_deref()
            .and_then(|path| super::context_menu::find_item(&menu, path));
        menu.cancelTrackingWithoutAnimation();
        if let Some((owner, index)) = target {
            owner.performActionForItemAtIndex(index);
        }
    });
    // SAFETY: the block takes the timer, as the API requires.
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(0.05, true, &answer) };
    // SAFETY: the mode is an immutable NSString constant exported by
    // Foundation; the common modes include menu tracking.
    unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    timer
}

/// The button titled `title` in `view`, depth first.
fn find_button(
    view: &objc2_app_kit::NSView,
    title: &str,
) -> Option<Retained<objc2_app_kit::NSButton>> {
    for sub in view.subviews().iter() {
        if let Some(button) = sub.downcast_ref::<objc2_app_kit::NSButton>() {
            if button.title().to_string() == title {
                return Some(objc2::Message::retain(button));
            }
        }
        if let Some(found) = find_button(&sub, title) {
            return Some(found);
        }
    }
    None
}
