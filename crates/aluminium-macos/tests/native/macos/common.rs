//! Helpers shared by the native tests.

use std::cell::Cell;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::headless::{FakeWidget, HeadlessUi};
use aluminium_core::inspect::{BackendTestDriver, WidgetSnapshot};
use aluminium_core::{App, WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Method, Sel};
use objc2::{sel, MainThreadMarker};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSApplication, NSBitmapImageRep, NSColor,
    NSColorSpace, NSEvent, NSEventModifierFlags, NSEventType, NSGraphicsContext, NSView, NSWindow,
};
use objc2_foundation::{
    NSDate, NSDefaultRunLoopMode, NSPoint, NSProcessInfo, NSRunLoop, NSRunLoopCommonModes,
    NSString, NSTimer,
};

/// How long a test lets the loop settle after an action.
pub const SETTLE: Duration = Duration::from_millis(200);

/// How long a test watches for something that must not happen:
/// `run_for(QUIET)`, then check. `pump(SETTLE)` proves nothing there, as it
/// returns at the first moment with nothing to do.
pub const QUIET: Duration = Duration::from_millis(200);

/// Run the loop until `done` holds, and fail, saying `what` never came,
/// after ten seconds. For anything that takes AppKit time, such as a sheet
/// going away: `pump(max)` is no wait for `max`, it returns at the first
/// moment with nothing to do, which an animation has many of. To see that
/// something does *not* happen, use `run_for`, which runs its full time.
pub fn wait_for(
    driver: &mut MacosTestDriver,
    what: &str,
    done: impl FnMut(&MacosTestDriver) -> bool,
) {
    assert!(
        driver.pump_until(Duration::from_secs(10), done),
        "never came: {what}"
    );
}

/// The running system's major version. macOS 15 and 26 draw some controls at
/// different sizes.
pub fn macos_major() -> isize {
    objc2_foundation::NSProcessInfo::processInfo()
        .operatingSystemVersion()
        .majorVersion
}

/// Build a driver for `app` with the AppKit measurer and settle the loop.
pub fn driver(app: App) -> MacosTestDriver {
    let mut driver = MacosTestDriver::new(app).expect("driver");
    driver.pump(SETTLE);
    if macos_major() < 26 {
        wait_for_status_items(&mut driver);
    }
    driver
}

/// Wait until the system has put the app's status items in the menu bar, at
/// most a second: some never are. macOS 15 does so about 0.1 s after they
/// came. One that goes before that leaves its window behind for good, out of
/// sight but `isVisible`, also if it is ordered out, and a later test would
/// find it. (Apps are spared that: the core removes no item before the end.)
fn wait_for_status_items(driver: &mut MacosTestDriver) {
    let mtm = MainThreadMarker::new().expect("main thread");
    driver.pump_until(Duration::from_secs(1), |driver| {
        driver.status_item_ids().into_iter().all(|id| {
            let item = driver.status_item(id);
            let button = item.and_then(|item| item.button(mtm));
            let window = button.and_then(|button| button.window());
            // Until then it is below the display's edge.
            window.is_none_or(|window| window.frame().origin.y >= 0.0)
        })
    });
}

/// This app's visible windows. Status items are windows too ("Item-0", an
/// `NSStatusBarWindow`).
fn shown_windows() -> Vec<Retained<NSWindow>> {
    let mtm = MainThreadMarker::new().expect("main thread");
    NSApplication::sharedApplication(mtm)
        .windows()
        .iter()
        .filter(|w| w.isVisible())
        .collect()
}

fn describe(window: &NSWindow) -> String {
    let class = window.class().name().to_string_lossy();
    format!("{} ({class})", window.title())
}

/// The titles and classes of this app's visible windows.
pub fn visible_windows() -> Vec<String> {
    shown_windows().iter().map(|w| describe(w)).collect()
}

/// The windows tests left on screen, each reported once.
#[derive(Default)]
pub struct Leftovers {
    /// Kept alive, so that no later window has the address of one of them.
    known: Vec<Retained<NSWindow>>,
}

impl Leftovers {
    /// The visible windows that were not there at the last call: what the
    /// test that just ended left behind.
    pub fn new_ones(&mut self) -> Vec<String> {
        let mut new = Vec::new();
        for window in shown_windows() {
            if !self.known.iter().any(|w| std::ptr::eq(&**w, &*window)) {
                new.push(describe(&window));
                self.known.push(window);
            }
        }
        new
    }
}

/// Wait until AppKit has taken down the windows it fades others out with, at
/// most `limit`. macOS 15 shows a picture of an ordered-out panel in one of
/// its own (`_NSOrderOutAnimationProxyWindow`) for a moment longer than the
/// test that closed the panel takes. One still there after `limit` stays for
/// good, and is a leftover like any other window.
pub fn wait_for_closing_animations(limit: Duration) {
    let start = Instant::now();
    let fading = || {
        shown_windows().iter().any(|w| {
            let class = w.class().name().to_string_lossy();
            class.contains("OrderOutAnimationProxyWindow")
        })
    };
    while fading() && start.elapsed() < limit {
        // The pool lets go of each turn's windows, `fading`'s list too.
        objc2::rc::autoreleasepool(|_| {
            let turn = NSDate::dateWithTimeIntervalSinceNow(0.01);
            // SAFETY: the mode is an immutable constant of Foundation's.
            unsafe { NSRunLoop::currentRunLoop().runMode_beforeDate(NSDefaultRunLoopMode, &turn) };
        });
    }
}

thread_local! {
    /// What `+[NSEvent pressedMouseButtons]` answers during `hold_button`.
    static HELD_BUTTONS: Cell<usize> = const { Cell::new(0) };
}

type PressedButtons = unsafe extern "C-unwind" fn(&AnyClass, Sel) -> usize;

unsafe extern "C-unwind" fn held_buttons(_: &AnyClass, _: Sel) -> usize {
    HELD_BUTTONS.get()
}

/// Until this drops, the system says that the primary button is down.
pub struct HeldButton(&'static Method, Imp);

impl Drop for HeldButton {
    fn drop(&mut self) {
        HELD_BUTTONS.set(0);
        // SAFETY: the implementation the method had.
        unsafe { self.0.set_implementation(self.1) };
    }
}

/// Have `+[NSEvent pressedMouseButtons]` answer that the primary button is
/// down, as macOS 15's `NSSlider` asks while it tracks: with events the test
/// makes up it would end the drag at once. The system's own answer is back
/// when the result drops, after a panic too.
pub fn hold_button() -> HeldButton {
    let class = AnyClass::get(c"NSEvent").expect("NSEvent");
    let method = class
        .class_method(sel!(pressedMouseButtons))
        .expect("pressedMouseButtons");
    HELD_BUTTONS.set(1);
    // SAFETY: the replacement has the method's signature.
    let original = unsafe {
        method.set_implementation(std::mem::transmute::<PressedButtons, Imp>(held_buttons))
    };
    HeldButton(method, original)
}

/// Press the primary button at the first of `points` (in `view`), drag
/// through the others and release at the last, for a control that follows the
/// mouse itself: in a loop inside the press, or, as macOS 26's slider, from the
/// app's own loop after it.
///
/// macOS 15's `NSSlider` asks the system whether the button is still down,
/// and ends the drag at once if it is not. So the events come one after the
/// other while it tracks, with time stamps, and the button counts as held
/// to the end. A drag of the real mouse moves the slider to the same
/// value on macOS 15 and 26; this one leaves the user's pointer alone.
pub fn drag_tracked(driver: &mut MacosTestDriver, view: &NSView, points: &[NSPoint]) {
    const STEP: f64 = 0.03;
    let window = view.window().expect("the view is in a window");
    let began = NSProcessInfo::processInfo().systemUptime();
    let event = |kind, at: NSPoint, step: usize| {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            view.convertPoint_toView(at, None),
            NSEventModifierFlags::empty(),
            began + STEP * step as f64,
            window.windowNumber(),
            None,
            0,
            1,
            1.0,
        )
        .expect("a mouse event")
    };
    let last = points.len() - 1;
    let mut later: Vec<_> = (1..=last)
        .map(|i| event(NSEventType::LeftMouseDragged, points[i], i))
        .collect();
    later.push(event(NSEventType::LeftMouseUp, points[last], last + 1));

    let _held = hold_button();

    let left = Rc::new(Cell::new(later.len()));
    for (i, event) in later.into_iter().enumerate() {
        let left = left.clone();
        let block = block2::RcBlock::new(move |_: NonNull<NSTimer>| {
            left.set(left.get() - 1);
            let mtm = MainThreadMarker::new().expect("timers fire on the main thread");
            NSApplication::sharedApplication(mtm).postEvent_atStart(&event, false);
        });
        let delay = STEP * (i + 1) as f64;
        // SAFETY: the block takes the timer, as the API requires.
        let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(delay, false, &block) };
        // SAFETY: the mode is an immutable constant of Foundation's.
        unsafe { NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    }
    let mtm = MainThreadMarker::new().expect("main thread");
    let press = event(NSEventType::LeftMouseDown, points[0], 0);
    NSApplication::sharedApplication(mtm).sendEvent(&press);
    let start = Instant::now();
    while left.get() > 0 && start.elapsed() < Duration::from_secs(5) {
        driver.run_for(Duration::from_millis(10));
    }
    assert_eq!(left.get(), 0, "all events were sent");
    driver.run_for(SETTLE);
}

/// Activate the app and make `window` key, as a user clicking it would.
/// Key equivalents and nil-targeted menu actions go to the key window, which
/// only an active app has.
pub fn make_key(driver: &mut MacosTestDriver, window: WindowId) -> Retained<NSWindow> {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    let native = driver.window(window).expect("window");
    // Another app on the machine may take the focus just then: try again.
    for _ in 0..5 {
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        native.makeKeyAndOrderFront(None);
        driver.pump(SETTLE);
        if native.isKeyWindow() {
            return native;
        }
    }
    panic!("window {window:?} did not become key");
}

/// The widget whose native snapshot has this text.
pub fn find_text(driver: &MacosTestDriver, text: &str) -> WidgetId {
    driver
        .widget_ids()
        .into_iter()
        .find(|&id| driver.snapshot(id).and_then(|s| s.text).as_deref() == Some(text))
        .unwrap_or_else(|| panic!("no native widget with text {text:?}"))
}

/// The only native widget of `kind`.
pub fn only(driver: &MacosTestDriver, kind: WidgetKind) -> WidgetId {
    let ids: Vec<WidgetId> = driver
        .widget_ids()
        .into_iter()
        .filter(|&id| driver.snapshot(id).is_some_and(|s| s.kind == kind))
        .collect();
    assert_eq!(ids.len(), 1, "expected exactly one native {kind:?}");
    ids[0]
}

/// The headless counterpart of a native snapshot: the same fields, read
/// from the headless backend's fake widget with the meaning the AppKit
/// driver gives them per kind.
pub fn headless_snapshot(widget: &FakeWidget) -> WidgetSnapshot {
    let mut snapshot = WidgetSnapshot::new(widget.kind, widget.frame);
    snapshot.enabled = widget.enabled;
    match widget.kind {
        WidgetKind::Label
        | WidgetKind::Button
        | WidgetKind::TextInput
        | WidgetKind::SecureInput
        | WidgetKind::TextArea
        | WidgetKind::LogView => snapshot.text = Some(widget.text.clone()),
        WidgetKind::Checkbox => {
            snapshot.text = Some(widget.text.clone());
            snapshot.checked = Some(widget.checked);
        }
        WidgetKind::Switch => snapshot.checked = Some(widget.checked),
        WidgetKind::Slider | WidgetKind::ProgressBar | WidgetKind::NumberInput => {
            snapshot.value = Some(widget.value)
        }
        WidgetKind::Select | WidgetKind::RadioGroup => snapshot.selected = Some(widget.selected),
        _ => {}
    }
    snapshot
}

/// Assert that every widget's native snapshot matches the headless one:
/// frames within 0.5pt, and text, checked, value, selection and enabled
/// state equal. `step` names the scripted step for failure messages.
///
/// A `Switch` is the one exception to frame equality: AppKit keeps an
/// `NSSwitch` at its natural size, centred in the core's frame (see the
/// contract's widget table), so its native frame must be the switch's
/// fitting size, inside the headless frame and centred in it.
pub fn assert_matches_headless(driver: &MacosTestDriver, headless: &HeadlessUi, step: &str) {
    let mut native_ids = driver.widget_ids();
    let mut headless_ids: Vec<WidgetId> = headless.widgets.keys().copied().collect();
    native_ids.sort();
    headless_ids.sort();
    assert_eq!(native_ids, headless_ids, "{step}: widget ids differ");
    for id in native_ids {
        let native = driver.snapshot(id).expect("native snapshot");
        let expected = headless_snapshot(headless.widget(id));
        assert_eq!(native.kind, expected.kind, "{step}: kind of {id}");
        let (n, e) = (native.frame, expected.frame);
        if native.kind == WidgetKind::Switch {
            let fitting = driver.view(id).expect("switch view").fittingSize();
            assert!(
                (f64::from(n.width) - fitting.width).abs() <= 0.5
                    && (f64::from(n.height) - fitting.height).abs() <= 0.5,
                "{step}: switch {id} native frame {n:?} is not its fitting size {fitting:?}"
            );
            assert!(
                n.width <= e.width + 0.5 && n.height <= e.height + 0.5,
                "{step}: switch {id} native frame {n:?} overflows {e:?}"
            );
            let centre = |x: f32, w: f32| x + w / 2.0;
            assert!(
                (centre(n.x, n.width) - centre(e.x, e.width)).abs() <= 0.5
                    && (centre(n.y, n.height) - centre(e.y, e.height)).abs() <= 0.5,
                "{step}: switch {id} native frame {n:?} not centred in {e:?}"
            );
        } else {
            let close = |a: f32, b: f32| (a - b).abs() <= 0.5;
            assert!(
                close(n.x, e.x)
                    && close(n.y, e.y)
                    && close(n.width, e.width)
                    && close(n.height, e.height),
                "{step}: frame of {:?} {id}: native {n:?}, headless {e:?}",
                native.kind
            );
        }
        assert_eq!(
            native.text, expected.text,
            "{step}: text of {:?} {id}",
            native.kind
        );
        assert_eq!(native.checked, expected.checked, "{step}: checked of {id}");
        assert_eq!(
            native.value, expected.value,
            "{step}: value of {:?} {id}",
            native.kind
        );
        assert_eq!(
            native.selected, expected.selected,
            "{step}: selection of {id}"
        );
        assert_eq!(
            native.enabled, expected.enabled,
            "{step}: enabled of {:?} {id}",
            native.kind
        );
    }
}

/// Render `view`'s layer tree the way Core Animation does, into a bitmap
/// the size of the view. Unlike `cacheDisplayInRect:`, which redraws the
/// view, this shows what the layers actually hold.
pub fn render_layer(view: &NSView) -> Retained<NSBitmapImageRep> {
    let rep = view
        .bitmapImageRepForCachingDisplayInRect(view.bounds())
        .expect("a bitmap for the view");
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep).expect("a context");
    let layer: Retained<AnyObject> =
        // SAFETY: `layer` returns the backing CALayer of a layer-backed view.
        unsafe { msg_send![view, layer] };
    let cg = context.CGContext();
    // SAFETY: `renderInContext:` takes a CGContextRef.
    let _: () = unsafe { msg_send![&*layer, renderInContext: &*cg] };
    context.flushGraphics();
    rep
}

/// The most opaque pixel of a rendering, in sRGB.
pub fn densest_pixel(rep: &NSBitmapImageRep) -> Retained<NSColor> {
    let mut best: Option<Retained<NSColor>> = None;
    for y in 0..rep.pixelsHigh() {
        for x in 0..rep.pixelsWide() {
            let Some(color) = rep.colorAtX_y(x, y) else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|b| color.alphaComponent() > b.alphaComponent())
            {
                best = Some(color);
            }
        }
    }
    let best = best.expect("a non-empty rendering");
    best.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
        .expect("an sRGB colour")
}

/// Average of the red, green and blue components, 0 to 1.
pub fn brightness(color: &NSColor) -> f64 {
    (color.redComponent() + color.greenComponent() + color.blueComponent()) / 3.0
}

/// Force a window's appearance by name, as the user's setting would.
pub fn force_appearance(window: &NSWindow, name: &str) {
    let appearance = NSAppearance::appearanceNamed(&NSString::from_str(name));
    assert!(appearance.is_some(), "no appearance named {name}");
    window.setAppearance(appearance.as_deref());
}

/// Click `control` with the pointer, at its middle, through the event
/// queue: for native controls that are no widget of ours (an alert's).
pub fn click_native(driver: &mut MacosTestDriver, control: &objc2_app_kit::NSView) {
    click_native_at(driver, control, 0.5);
}

/// [`click_native`] at `down` of `control`'s height from its top.
pub fn click_native_at(driver: &mut MacosTestDriver, control: &objc2_app_kit::NSView, down: f64) {
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
    let window = control.window().expect("its window");
    let bounds = control.bounds();
    let down = if control.isFlipped() {
        down
    } else {
        1.0 - down
    };
    let point = objc2_foundation::NSPoint::new(
        bounds.origin.x + bounds.size.width / 2.0,
        bounds.origin.y + bounds.size.height * down,
    );
    let at = control.convertPoint_toView(point, None);
    let mtm = objc2::MainThreadMarker::new().expect("the main thread");
    let app = NSApplication::sharedApplication(mtm);
    for (kind, pressure) in [
        (NSEventType::LeftMouseDown, 1.0),
        (NSEventType::LeftMouseUp, 0.0),
    ] {
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            at,
            NSEventModifierFlags::empty(),
            objc2_foundation::NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(),
            None,
            0,
            1,
            pressure,
        )
        .expect("a mouse event");
        app.postEvent_atStart(&event, false);
    }
    driver.run_for(SETTLE);
}

/// This process's physical footprint, in bytes: what Activity Monitor
/// shows as its memory, compressed pages included, so memory pressure on
/// the machine does not make it look smaller.
pub fn footprint() -> u64 {
    #[repr(C)]
    struct RusageInfoV0 {
        uuid: [u8; 16],
        user_time: u64,
        system_time: u64,
        pkg_idle_wkups: u64,
        interrupt_wkups: u64,
        pageins: u64,
        wired_size: u64,
        resident_size: u64,
        phys_footprint: u64,
        proc_start_abstime: u64,
        proc_exit_abstime: u64,
    }
    extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut RusageInfoV0) -> i32;
    }
    let mut info = std::mem::MaybeUninit::<RusageInfoV0>::zeroed();
    // SAFETY: RUSAGE_INFO_V0 (0) fills a `rusage_info_v0`, which this
    // struct lays out.
    let ok = unsafe { proc_pid_rusage(std::process::id() as i32, 0, info.as_mut_ptr()) };
    assert_eq!(ok, 0, "proc_pid_rusage");
    // SAFETY: filled above.
    unsafe { info.assume_init() }.phys_footprint
}
