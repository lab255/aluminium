//! The generic runner over a native backend's [`BackendTestDriver`].
//!
//! A driver can read back and act on a widget by id, but cannot list its
//! widgets. [`DriverTarget`] therefore runs a headless *shadow* of the same
//! app in lockstep. The shadow supplies the structure (which ids exist,
//! their native parents and order) and resolves locators. The driver
//! supplies every widget's and window's state. Because the core allocates
//! ids deterministically, the same app has the same ids on both. Comparing
//! the two per step is the native conformance check (WS-7 Phase B).
//!
//! What the shadow cannot vouch for, the runner checks against the driver:
//!
//! * **Disposal.** Every id the shadow has destroyed is *retired*, and the
//!   driver must stop reporting a native widget for it. A retired widget
//!   the backend still has is a [problem](Tree::problems) that fails the
//!   scenario, even if no step looks at it again.
//! * **Windows.** Window state comes from [`TestDriverExt::window`], not
//!   from the shadow. A window the app closed but the backend still shows
//!   is a problem. A driver that cannot read a window back says so with
//!   [`WindowReadback::Unverifiable`], and any snapshot that would include
//!   that window fails instead of passing on the shadow's word.
//!
//! ## Comparison
//!
//! With [`DriverTarget::compare`] on (the default), every tree the runner
//! reads is also compared, widget by widget, with the shadow's: kind,
//! frame, enabled, effective visibility, and the kind's own state (text,
//! checked, value, selection), plus each verified window's title and size.
//! Every difference is a problem, so the scenario fails at the first step
//! after which the backend and the reference disagree. Focus is not
//! compared here (platforms differ about the first responder of a new
//! window); scenarios assert it with [`Expect::Focused`](crate::Expect).
//! [`Step::A11y`](crate::Step::A11y) compares the accessibility trees.
//!
//! ## Time
//!
//! Scenario time passes only in [`Step::Wait`](crate::Step::Wait), and it
//! passes equally on both sides: the shadow's virtual clock advances by the
//! same amount as [`TestDriverExt::advance`] lets pass on the backend.
//! Actions do not move the clock. After each action the runner pumps the
//! native loop until it is idle, for at most [`DriverTarget::settle`]. A
//! virtual-time driver ([`HeadlessDriver`]) is idle at once, so its clock
//! stays put. A real backend spends wall-clock time settling, so a timer
//! in a conformance scenario should be longer than `settle`.

use crate::a11y::{A11yCompare, A11yNode, A11yTree};
use crate::headless::{snapshot_in, HeadlessTarget};
use crate::scenario::{Field, Input, Motion, PointerPress, ScenarioTarget, WindowAction};
use crate::tree::{frame, Tree, WindowInfo};
use aluminium_core::headless::{FakeWidget, HeadlessUi};
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{App, NativeParent, PointerButton, Rect, WidgetId, WidgetKind, WindowId};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// A window as the native toolkit reports it.
#[derive(Clone, PartialEq, Debug)]
pub enum WindowReadback {
    /// Read back from the native window. A closed or destroyed window is
    /// `open: false`.
    Native {
        title: String,
        width: f32,
        height: f32,
        open: bool,
    },
    /// The driver cannot read this window back. Snapshots that include it
    /// fail rather than trust the shadow.
    Unverifiable,
}

/// A core's widgets by native parent, siblings in document order
/// (`UiCore::document_order`).
pub type CoreOrder = Vec<(NativeParent, Vec<WidgetId>)>;

/// What the generic runner needs from a driver beyond
/// [`BackendTestDriver`].
///
/// [`BackendTestDriver`] covers widget actions and widget readback only
/// (see the note on [`NativeAction`]). This is the test kit's local
/// extension until the core trait gains window actions, window readback and
/// a way to let time pass. The methods then move there.
pub trait TestDriverExt: BackendTestDriver {
    /// Resize a window's content area or request its close, through the
    /// native window, so the resulting events take the real path.
    fn perform_window(&mut self, window: WindowId, action: &WindowAction);

    /// Read a window's state back from the native toolkit.
    fn window(&self, window: WindowId) -> WindowReadback;

    /// The platform's opening limit in content points, allowing for the
    /// window frame and bars. This is the monitor work area on AppKit and
    /// GTK, and the maximum tracking size on Windows. Without a known
    /// limit the reference keeps the size the app requested.
    fn window_content_limit(&self, _window: WindowId) -> Option<(f32, f32)> {
        None
    }

    /// Let `ms` milliseconds of scenario time pass, running the native loop
    /// meanwhile. The default pumps until that much wall-clock time has
    /// elapsed. A driver with a virtual clock advances the clock instead.
    fn advance(&mut self, ms: u64) {
        let deadline = Instant::now() + Duration::from_millis(ms);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            self.pump(left);
        }
    }

    /// Perform an [`Input`] through the platform's real event delivery,
    /// then return; the runner pumps afterwards. The default refuses, so a
    /// scenario that needs an input the driver lacks fails (and is listed
    /// as an expected failure for that platform) instead of passing
    /// without it.
    fn input(&mut self, input: &Input) -> Result<(), String> {
        Err(format!("this driver does not support {}", input.describe()))
    }

    /// The scale the backend has reported to the core for `window` (with
    /// `WindowScaleChanged`), which the core lays the window out at. The
    /// default, 1.0, is right for a backend that never reports one.
    /// [`DriverTarget`] lays its shadow out at the same scale.
    fn window_scale(&self, window: WindowId) -> f32 {
        let _ = window;
        1.0
    }

    /// The insets `window`'s title bar (and toolbar) cover on the
    /// platform, read from the native window: what the backend reports
    /// with `WindowInsetsChanged`. [`DriverTarget`] gives its shadow the
    /// same insets after every step, so content padded by them is laid
    /// out alike (a platform's title bar is not the headless reference's
    /// fixed one). `None` (the default): the shadow keeps its own.
    fn window_insets(&self, window: WindowId) -> Option<aluminium_core::WindowInsets> {
        let _ = window;
        None
    }

    /// Where `id` shows in its window's content coordinates (those of the
    /// top-level frames, where a pointer press lands), converted by the
    /// platform from the widget's native geometry: scroll offsets and
    /// split panes counted as the platform places them. `None` (the
    /// default): [`DriverTarget`] adds up the native frames of the widget
    /// and its ancestors instead.
    fn window_frame(&self, id: WidgetId) -> Option<Result<aluminium_core::Rect, String>> {
        let _ = id;
        None
    }

    /// The metrics the driver's core runs on (`UiCore::metrics`). A backend
    /// in production mode installs its own there; a test driver in heuristic
    /// mode keeps the core's defaults, which report macOS.
    ///
    /// [`DriverTarget`] starts its shadow on this same value, whole: the
    /// idiom follows the platform (a Windows sidebar ends in a Settings
    /// button, a GNOME app presents its settings as a dialog), and a builder
    /// may read the body font, the spacing or a colour from `use_theme()`
    /// and build other widgets for it, with other ids. `None` (the default):
    /// the driver does not say, and the shadow keeps the core's defaults.
    /// After launch only the scroll metrics follow a replacement, as
    /// when AppKit switches between overlay and legacy scrollers.
    fn installed_metrics(&self) -> Option<std::rc::Rc<dyn aluminium_core::PlatformMetrics>> {
        None
    }

    /// Turn the mouse wheel `notches` (positive: up, towards the start) with
    /// the pointer at `(x, y)` in `window`'s content. The default refuses as
    /// a missing hook.
    fn wheel(&mut self, window: WindowId, at: (f32, f32), notches: i32) -> Result<(), String> {
        let _ = (window, at, notches);
        Err(aluminium_core::inspect::missing_hook("wheel"))
    }

    /// Forget the context menus opened so far: [`opened_context_menu`]
    /// reports one opened from now on. The default refuses as a missing
    /// readback.
    ///
    /// [`opened_context_menu`]: Self::opened_context_menu
    fn watch_context_menus(&mut self) -> Result<(), String> {
        Err(crate::native::hooks::missing_readback_named(
            "opened_context_menu",
        ))
    }

    /// The top-level items of the context menu the platform opened since
    /// [`watch_context_menus`](Self::watch_context_menus), read from the
    /// platform's own menu in its order (a submenu's title followed by ` ▸`,
    /// separators left out), also once it is closed again. `None`: none
    /// opened. The default refuses as a missing readback.
    fn opened_context_menu(&mut self) -> Result<Option<Vec<String>>, String> {
        Err(crate::native::hooks::missing_readback_named(
            "opened_context_menu",
        ))
    }

    /// The titles of the alerts `window` shows, front first, read from
    /// the platform. `None` (the default): the driver cannot tell.
    fn alert_titles(&self, window: WindowId) -> Option<Vec<String>> {
        let _ = window;
        None
    }

    /// The items of the context menu `window` shows (`Some(None)`: none
    /// is open), read from the platform. `None` (the default): the driver
    /// cannot tell.
    fn context_menu_items(&self, window: WindowId) -> Option<Option<Vec<String>>> {
        let _ = window;
        None
    }

    /// Whether the platform shows `id` within its scroll view (scrolled
    /// into view). `None` (the default): the driver cannot tell.
    fn scrolled_into_view(&self, id: WidgetId) -> Option<bool> {
        let _ = id;
        None
    }

    /// The messages web view `id`'s page received from the app, read from
    /// the page. `None` (the default): the driver cannot read them.
    fn web_messages(&self, id: WidgetId) -> Option<Vec<String>> {
        let _ = id;
        None
    }

    /// How many load failures web view `id` has reported, pumping until
    /// there are `at_least` or `timeout` passes. `None` (the default): the
    /// driver cannot tell.
    fn web_failures(&mut self, id: WidgetId, at_least: u32, timeout: Duration) -> Option<u32> {
        let _ = (id, at_least, timeout);
        None
    }

    /// Read `field` of `id` back from the native widget: `Ok(None)` when it
    /// does not apply to the widget's kind. The default refuses as a
    /// missing readback.
    fn read_field(&self, id: WidgetId, field: Field) -> Result<Option<String>, String> {
        let _ = id;
        Err(crate::native::hooks::missing_readback(field))
    }

    /// The platform accessibility tree of every open window, read back
    /// from the platform (AX, UI Automation, AT-SPI) in the normalized
    /// format of [`crate::a11y`].
    fn accessibility_dump(&self) -> Result<String, String> {
        Err("this driver does not dump the platform accessibility tree".to_string())
    }

    /// What assistive technology is told of widget `id`: its line of
    /// [`accessibility_dump`](Self::accessibility_dump), with the name the
    /// platform gives it, also where that is the text in it. `Ok(None)` (the
    /// default): this driver does not read one element.
    fn accessibility_element(&self, id: WidgetId) -> Result<Option<String>, String> {
        let _ = id;
        Ok(None)
    }

    /// The widgets mounted in `windows` as the native toolkit holds them:
    /// each id with its native parent (the window, or the scroll or surface
    /// whose native view contains it), siblings in native order. `None` for
    /// a parent means the widget is mounted but the driver cannot tell
    /// where, so the reference's parent stands. [`DriverTarget`] builds
    /// its tree from this list, so a widget the backend added, dropped or
    /// moved shows in the rendering (and in layout snapshots) even when the
    /// reference has no such change. The default, `None`: the driver cannot
    /// enumerate its widgets, and the reference's structure stands.
    fn native_tree(&self, windows: &[WindowId]) -> Option<Vec<(WidgetId, Option<NativeParent>)>> {
        let _ = windows;
        None
    }

    /// The widgets the driver's own core holds, by native parent
    /// (`UiCore::document_order`). Locators resolve in the shadow and act
    /// on the driver by id, so the two cores must number and nest their
    /// widgets alike. Where the driver is not compared with the reference
    /// widget by widget ([`DriverTarget::compare`] off: production
    /// metrics), [`DriverTarget`] checks this list against the shadow's
    /// after every step instead. The default, `None`: the driver cannot
    /// tell, and the reference's ids stand.
    fn core_order(&self) -> Option<CoreOrder> {
        None
    }

    /// The capabilities the backend declared to its core. [`DriverTarget`]
    /// gives its shadow the same ones, so both cores take the same paths:
    /// the tier `ControlStyle::Auto` resolves to, the composed fallbacks for
    /// chrome the backend lacks, which props are sent at all. The default,
    /// `None`: the shadow keeps the headless capabilities.
    fn capabilities(&self) -> Option<aluminium_core::Capabilities> {
        None
    }

    /// [`BackendTestDriver::perform`], for a driver that refuses an
    /// action the widget does not take (or a widget it does not have)
    /// with an error instead of panicking. The default performs it.
    fn try_perform(&mut self, id: WidgetId, action: NativeAction) -> Result<(), String> {
        self.perform(id, action);
        Ok(())
    }

    /// Whether the platform's own controls animate in a capture although the
    /// app's environment holds reduced motion (AppKit's switch slides for
    /// 0.8 s; GTK's and Win32's animations are off). A capture then waits
    /// for the window to come to rest; elsewhere it would only take time,
    /// in which a toast dismisses itself.
    fn controls_animate(&self) -> bool {
        false
    }

    /// The environment the driver holds its app in, where the harness
    /// pinned one (`native::launch_for_capture`: reduced motion). The
    /// shadow is given the same, since a view may build other widgets
    /// under it. `None` (the default): nothing is pinned.
    fn held_environment(&self) -> Option<aluminium_core::Environment> {
        None
    }

    /// The app the shadow runs, from the one the scenario builds: the
    /// same adjustments the driver made to the app it launched (a pinned
    /// control tier), so both resolve the same tier with the same
    /// capabilities. The default: unchanged.
    fn shadow_app(&self, app: App) -> App {
        app
    }

    /// The URLs the app opened since the driver began intercepting them
    /// ([`Input::InterceptOpenUrl`]). The default refuses as a missing hook.
    fn opened_urls(&self) -> Result<Vec<String>, String> {
        Err(aluminium_core::inspect::missing_hook("opened_urls"))
    }

    /// Render `window`'s content area in process, for a visual snapshot
    /// ([`crate::visual`]). The default: this driver cannot.
    fn capture(&mut self, window: WindowId) -> Result<crate::visual::Image, String> {
        let _ = window;
        Err("this driver cannot capture a window".to_string())
    }
}

/// The time between two frames compared to see whether a window is at rest.
const REST_FRAME: Duration = Duration::from_millis(25);
/// How many frames in a row must equal the one before: a tenth of a second.
const REST_FRAMES: usize = 4;
/// How many frames to wait for that: three seconds and the captures' time.
const REST_LIMIT: usize = 120;
/// How long a pressed drop-down's menu may take to open.
const MENU_LIMIT: Duration = Duration::from_secs(2);
/// How long [`Step::ExpectWebFailures`](crate::Step::ExpectWebFailures)
/// waits for a native load to give up: a name that never resolves can take
/// the resolver's whole timeout.
const WEB_FAILURE_WAIT: Duration = Duration::from_secs(20);
/// [`DriverTarget::page_wait`]'s default.
const WEB_PAGE_WAIT: Duration = Duration::from_secs(10);
/// A wait longer than this is printed: slow delivery stays visible.
const SLOW_WEB_PAGE: Duration = Duration::from_secs(1);
/// How long it then looks for a message too many.
const WEB_MESSAGE_EXTRA: Duration = Duration::from_millis(200);
/// How many wheel notches may bring a widget into view.
const WHEEL_LIMIT: usize = 200;

/// Runs scenarios against a native backend through its test driver.
pub struct DriverTarget<D> {
    pub driver: D,
    /// The headless reference, kept in lockstep.
    pub shadow: HeadlessTarget,
    /// The most the native loop is pumped after each action while it
    /// settles. This is a wall-clock budget, not scenario time (see the
    /// module docs).
    pub settle: Duration,
    /// How long a step waits for a web page: for the messages it should
    /// have, and for what it reports to show in a compared tree. The page
    /// is a process of its own, and the native loop is idle meanwhile.
    pub page_wait: Duration,
    /// The step under way, for a line about a long wait.
    step: String,
    /// Compare every tree read with the shadow's (see the module docs).
    pub compare: bool,
    /// Without [`compare`](Self::compare), still require the driver's core
    /// to hold the same widgets under the same ids as the shadow's
    /// ([`TestDriverExt::core_order`]): a difference is a problem that
    /// fails the step, because every locator and every read-back after it
    /// would pair the wrong widgets. On by default.
    pub check_ids: bool,
    /// Ids the shadow has right now.
    live: BTreeSet<WidgetId>,
    /// Ids the driver's own core has right now, where it reports them
    /// ([`TestDriverExt::core_order`]).
    core_live: Option<BTreeSet<WidgetId>>,
    /// Ids the app has destroyed. The driver must not report them.
    retired: BTreeSet<WidgetId>,
    /// Windows already checked for their opening size and scale.
    opened: BTreeSet<WindowId>,
}

/// The line about a wait for a page that took long: the step, the time, and
/// the first difference as it was when the wait began.
fn slow_line(step: &str, waited: Duration, first: &str) -> String {
    let (seconds, first) = (waited.as_secs_f32(), first.replace('\n', " "));
    format!("testkit: {step} waited {seconds:.1} s for a page; before: {first}")
}

/// How [`DriverTarget`] prefixes an error from a driver hook that exists
/// but refused to act ([`FailureKind::Refused`](crate::FailureKind)).
pub(crate) const REFUSED: &str = "the driver refused: ";

/// How [`DriverTarget`] begins an accessibility-tree difference
/// ([`FailureKind::A11yMismatch`](crate::FailureKind)).
pub(crate) const A11Y_DIFFERS: &str = "the platform accessibility tree differs";

/// The line that ends an accessibility-tree difference's list of
/// differences (the platform's rendering follows).
pub(crate) const A11Y_PLATFORM: &str = "platform:";

/// What a comparison problem from [`DriverTarget`] is about, as
/// `<subject>.<field>`: the subject is a widget (`#4`) or a window
/// (`window1`), the field a snapshot field (`text`, `frame`, ...), a
/// [`Field`], `title` or `size` of a window, `widget` (missing natively),
/// `retired` (destroyed by the app, still present natively), `extra` (only
/// native) or `open`.
/// `None` if `problem` is not a comparison problem; the tests pin each
/// shape.
pub(crate) fn problem_subject(problem: &str) -> Option<String> {
    let subject = if let Some(rest) = problem.strip_prefix("window ") {
        let number: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if number.is_empty() {
            return None;
        }
        format!("window{number}")
    } else {
        let id = problem.split([' ', ':']).next()?;
        if !(id.starts_with('#') && id.len() > 1 && id[1..].chars().all(|c| c.is_ascii_digit())) {
            return None;
        }
        id.to_string()
    };
    let field = if problem.contains(" was destroyed by the app, but the backend still has it") {
        "retired"
    } else if problem.ends_with(": a native widget the reference does not have") {
        "extra"
    } else if problem.ends_with(": no native widget") || problem.ends_with(" is missing natively") {
        "widget"
    } else if subject.starts_with("window") && problem.contains(" natively, but the app ") {
        "open"
    } else {
        // "<subject>: <field> is <have> natively, <want> in the reference"
        let (_, rest) = problem.split_once(": ")?;
        let (field, rest) = rest.split_once(" is ")?;
        if !rest.contains(" natively, ") || !rest.ends_with(" in the reference") {
            return None;
        }
        match field {
            "content size" => "size",
            field => field,
        }
    };
    Some(format!("{subject}.{field}"))
}

impl<D: TestDriverExt> DriverTarget<D> {
    /// `driver` must be running an app built by the same constructor as
    /// `shadow_app` (normally `scenario.app()` twice).
    ///
    /// The shadow declares the backend's capabilities when the driver
    /// reports them ([`TestDriverExt::capabilities`]), so it resolves the
    /// same control tier and composes the same fallbacks as the backend's
    /// core does. It also runs on the metrics of the driver's core
    /// ([`TestDriverExt::installed_metrics`]) and in
    /// the environment the driver is held in
    /// ([`TestDriverExt::held_environment`]): with the app's own
    /// adjustments ([`TestDriverExt::shadow_app`]), everything a view may
    /// build other widgets for.
    pub fn new(driver: D, shadow_app: App) -> Self {
        Self::start(driver, shadow_app, true)
    }

    fn start(driver: D, shadow_app: App, compare: bool) -> Self {
        let shadow_app = driver.shadow_app(shadow_app);
        let capabilities = driver
            .capabilities()
            .unwrap_or_else(aluminium_core::headless::headless_capabilities);
        let mut shadow = match driver.installed_metrics() {
            Some(metrics) => HeadlessTarget::with_metrics(shadow_app, capabilities, metrics),
            None => HeadlessTarget::with_capabilities(shadow_app, capabilities),
        };
        if let Some(environment) = driver.held_environment() {
            shadow.ui.set_environment(environment);
        }
        let live = shadow.ui.widgets.keys().copied().collect();
        let core_live = core_ids(&driver);
        let mut target = DriverTarget {
            driver,
            shadow,
            settle: Duration::from_millis(50),
            page_wait: WEB_PAGE_WAIT,
            step: String::new(),
            compare,
            check_ids: true,
            live,
            core_live,
            retired: BTreeSet::new(),
            opened: BTreeSet::new(),
        };
        target.retire();
        target
    }

    /// As [`new`](Self::new), for a driver that is not compared with the
    /// reference ([`compare`](Self::compare) is off; the ids still have to
    /// agree). The platform may have opened a window smaller than the app
    /// asks for, on a screen that is too small for it. Its core built the
    /// app at the size asked for and was told the real one then, so the
    /// reference goes the same way: a view that depends on the width builds
    /// the same widgets under the same ids. Compared runs do this only
    /// where the window demonstrably filled the available space.
    pub fn uncompared(driver: D, shadow_app: App) -> Self {
        let mut target = Self::start(driver, shadow_app, false);
        target.driver.pump(target.settle);
        let windows: Vec<WindowId> = target.shadow.ui.windows.keys().copied().collect();
        for window in windows {
            target.follow_platform_size(window, None);
        }
        target.retire();
        target
    }

    /// `input` with the ids the shadow gave the toolbar or status item it
    /// names, which the driver needs (`None` when the shadow has no native
    /// item of that title: the backend lacks the capability, and the
    /// driver refuses).
    fn with_reference_ids(&self, input: &Input) -> Input {
        let mut input = input.clone();
        match &mut input {
            Input::ClickToolbarItem {
                window,
                title,
                item,
            } => *item = self.shadow.toolbar_item(*window, title).ok(),
            Input::TypeInToolbarSearch {
                window,
                title,
                item,
                ..
            } => *item = self.shadow.toolbar_search(*window, title).ok(),
            Input::ClickStatusItem { title, item, .. } => {
                *item = self.shadow.status_item(title).ok();
            }
            _ => {}
        }
        input
    }

    /// Lay each window the shadow has not seen before out at the scale the
    /// driver reports for it, so frames snap to the same device-pixel grid
    /// on both sides. Only new windows: a later [`Step::Scale`] must reach
    /// the driver itself, not be copied from it.
    ///
    /// [`Step::Scale`]: crate::Step::Scale
    fn sync_openings(&mut self) {
        let windows: Vec<WindowId> = self.shadow.ui.windows.keys().copied().collect();
        for window in windows {
            if self.opened.insert(window) {
                let scale = self.driver.window_scale(window);
                if scale != 1.0 && scale.is_finite() && scale > 0.0 {
                    self.shadow.ui.set_scale(window, scale);
                }
                if self.compare {
                    if let Some(limit) = self.driver.window_content_limit(window) {
                        self.follow_platform_size(window, Some(limit));
                    }
                }
            }
        }
    }

    /// The native content size when both windows are open and disagree.
    fn different_size(&self, window: WindowId) -> Option<(f32, f32)> {
        let w = self.shadow.ui.windows.get(&window)?;
        let WindowReadback::Native {
            width,
            height,
            open: true,
            ..
        } = self.driver.window(window)
        else {
            return None;
        };
        (w.open && (w.width, w.height) != (width, height)).then_some((width, height))
    }

    /// Replay a platform resize after building at the requested size. A
    /// responsive view may allocate different ids even if the very first
    /// step then resizes both windows to the same size. Uncompared captures
    /// and scale changes take the platform size unconditionally.
    fn follow_platform_size(&mut self, window: WindowId, limit: Option<(f32, f32)>) {
        let Some((width, height)) = self.different_size(window) else {
            return;
        };
        let w = &self.shadow.ui.windows[&window];
        // Drivers already account for the frame. A reduced side must
        // reach the limit and may round up by at most half a point.
        let opening = |asked: f32, actual: f32, room: f32| {
            if room > 0.0 && room <= actual && actual <= room + 0.5 && actual < asked {
                actual
            } else {
                asked
            }
        };
        let (width, height) = match limit {
            Some((x, y)) => (opening(w.width, width, x), opening(w.height, height, y)),
            None => (width, height),
        };
        if width > 0.0 && height > 0.0 && (w.width, w.height) != (width, height) {
            self.shadow.ui.resize(window, width, height);
        }
    }

    /// Print a wait for a page, begun at `start`, that took long. `first` is
    /// what was missing when it began.
    fn say_if_slow(&self, start: Instant, first: impl FnOnce() -> String) {
        let waited = start.elapsed();
        if waited > SLOW_WEB_PAGE {
            eprintln!("{}", slow_line(&self.step, waited, &first()));
        }
    }

    /// A native event can replace the metrics object after the shadow
    /// has started. Follow the platform's scroll style, never a measured
    /// widget width: an incorrect native gutter must still fail.
    fn sync_scroll_metrics(&mut self) {
        if let Some(metrics) = self.driver.installed_metrics() {
            self.shadow.set_scroll_metrics(metrics.scroll_metrics());
        }
    }

    /// Whether the driver is asked for the scroll bars of `id`. A
    /// presentation that the backend does not honour shows as `Auto`, and is
    /// not read back; the other one is. A backend that honours neither draws
    /// only the platform's bars, and has nothing to read.
    fn reads_back_bars(&self, id: WidgetId) -> bool {
        let Some(c) = self.driver.capabilities() else {
            return true;
        };
        let asked = self.shadow.ui.widgets.get(&id);
        let asked = asked.is_none_or(|w| c.honours_scroll_bars(w.chrome.scroll_bars));
        asked && (c.overlay_scroll_bars || c.classic_scroll_bars)
    }

    /// Give the shadow the insets the platform's windows report, where
    /// the driver reads them (`TestDriverExt::window_insets`). The shadow
    /// ignores them unless the backend declares `window_insets`, as the
    /// core does.
    fn sync_insets(&mut self) {
        let windows: Vec<WindowId> = self.shadow.ui.windows.keys().copied().collect();
        for window in windows {
            if let Some(insets) = self.driver.window_insets(window) {
                if insets.is_valid() {
                    self.shadow.ui.set_window_insets(window, insets);
                }
            }
        }
    }

    /// Ids retired so far: every widget the app has destroyed.
    pub fn retired(&self) -> &BTreeSet<WidgetId> {
        &self.retired
    }

    /// Move ids no longer live to the retired set: the shadow's, or, when
    /// the driver is not compared with it, the driver's own core's
    /// ([`TestDriverExt::core_order`]). The two agree unless the caller
    /// turned [`check_ids`](Self::check_ids) off.
    fn retire(&mut self) {
        self.sync_scroll_metrics();
        self.sync_openings();
        self.sync_insets();
        let shadow_now: BTreeSet<WidgetId> = self.shadow.ui.widgets.keys().copied().collect();
        let core_now = core_ids(&self.driver);
        let (before, now) = match (&self.core_live, &core_now) {
            (Some(before), Some(now)) if !self.compare => (before, now),
            _ => (&self.live, &shadow_now),
        };
        let gone: Vec<WidgetId> = before.difference(now).copied().collect();
        let now = now.clone();
        self.retired.extend(gone);
        self.retired.retain(|id| !now.contains(id));
        self.live = shadow_now;
        self.core_live = core_now;
    }

    /// Choose item `index` of the themed drop-down `id` as a user does:
    /// press the pointer at its centre, in window coordinates, then choose
    /// from the menu the platform opens.
    ///
    /// The shadow opens its menu first, to learn the items. The platform
    /// must then show a menu that opened on this press, with the same items
    /// in the same order ([`TestDriverExt::opened_context_menu`]), so the
    /// item at `index` there is the one asked for; drivers answer by title,
    /// which names one item only (`drop_down_item`). Without that evidence a
    /// press that did nothing would pass whenever the item asked for is the
    /// one already shown. Afterwards the drop-down must show on the platform
    /// what it shows in the shadow.
    fn select_in_drop_down(&mut self, id: WidgetId, index: usize) -> Result<(), String> {
        let (path, items) = self.shadow.open_drop_down(id, index)?;
        if let Err(why) = self.press_drop_down(id, &path, &items) {
            self.shadow.ui.dismiss_context_menu();
            return Err(why);
        }
        self.shadow.choose_in_drop_down(&path)?;
        self.retire();
        for label in self
            .shadow
            .ui
            .native_children(NativeParent::SurfaceContent(id))
        {
            let shown = |w: Option<WidgetSnapshot>| {
                w.filter(|w| w.kind == WidgetKind::Label)
                    .and_then(|w| w.text)
            };
            let want = shown(snapshot_in(&self.shadow.ui, label));
            let have = shown(self.driver.snapshot(label));
            if want.is_some() && have != want {
                return Err(format!(
                    "expected the drop-down {id} to show {want:?} once {path:?} was chosen \
                     from its menu, but the platform shows {have:?}"
                ));
            }
        }
        Ok(())
    }

    /// The window of `id` and the point at its centre, once every scroll
    /// view around it shows that point: a pointer cannot press what is
    /// scrolled out of view, so the wheel is turned over the scroll view
    /// first, a notch at a time, as a user would.
    fn scroll_to(&mut self, id: WidgetId) -> Result<(WindowId, (f32, f32)), String> {
        let centre = |r: Rect| (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let tree = self.driver_tree();
        let mut scrolls = Vec::new();
        let mut parent = tree.node(id).map(|n| n.parent);
        while let Some(up) = parent {
            if let NativeParent::ScrollContent(scroll) = up {
                scrolls.push(scroll);
            }
            parent = crate::tree::container_of(up)
                .and_then(|c| tree.node(c))
                .map(|n| n.parent);
        }
        let mut before = None;
        for _ in 0..WHEEL_LIMIT {
            let (window, frame) = ScenarioTarget::window_frame(self, id).map_err(refused)?;
            let at = centre(frame);
            // The outermost scroll view that hides it.
            let mut hidden_by = None;
            for scroll in scrolls.iter().rev() {
                let (_, view) = ScenarioTarget::window_frame(self, *scroll).map_err(refused)?;
                if at.1 < view.y || at.1 >= view.y + view.height {
                    hidden_by = Some((*scroll, view));
                    break;
                }
            }
            let Some((scroll, view)) = hidden_by else {
                return Ok((window, at));
            };
            if before == Some(at) {
                return Err(format!(
                    "{id} is out of view in {scroll}, and the wheel does not bring it in"
                ));
            }
            before = Some(at);
            let notches = if at.1 < view.y { 1 } else { -1 };
            self.driver
                .wheel(window, centre(view), notches)
                .map_err(refused)?;
            self.driver.pump(self.settle);
        }
        Err(format!(
            "{id} is still out of view after {WHEEL_LIMIT} notches of the wheel"
        ))
    }

    /// Scroll the shadow's scroll views around `id` as far as the platform's are, so
    /// that a press at a point of the window is on the same widget in both.
    fn scroll_reference_with(&mut self, id: WidgetId) -> Result<(), String> {
        let tree = self.driver_tree();
        let mut inside = id;
        while let Some(parent) = tree.node(inside).map(|n| n.parent) {
            let Some(around) = crate::tree::container_of(parent) else {
                break;
            };
            if let NativeParent::ScrollContent(scroll) = parent {
                let (_, view) = ScenarioTarget::window_frame(self, scroll)?;
                let (_, at) = ScenarioTarget::window_frame(self, inside)?;
                let content = self.shadow.ui.widgets[&inside].frame;
                let (x, y) = (view.x + content.x - at.x, view.y + content.y - at.y);
                self.shadow.ui.scroll_to(scroll, x, y);
            }
            inside = around;
        }
        Ok(())
    }

    /// The platform's half of [`select_in_drop_down`](Self::select_in_drop_down):
    /// press `id` with its menu's answer `path` armed, and require the menu
    /// it opens to list `items`.
    fn press_drop_down(
        &mut self,
        id: WidgetId,
        path: &[String],
        items: &[String],
    ) -> Result<(), String> {
        let (window, (x, y)) = self.scroll_to(id)?;
        self.driver.watch_context_menus()?;
        let press = PointerPress::new(PointerButton::Primary);
        for input in [
            Input::RespondToNextContextMenu(Some(path.to_vec())),
            Input::PointerDown {
                window,
                x,
                y,
                press,
            },
            Input::PointerUp {
                window,
                x,
                y,
                press,
            },
        ] {
            self.driver.input(&input).map_err(refused)?;
        }
        self.driver.pump(self.settle);
        let started = Instant::now();
        let opened = loop {
            if let Some(opened) = self.driver.opened_context_menu()? {
                break opened;
            }
            if started.elapsed() > MENU_LIMIT {
                return Err(format!(
                    "a press at the centre of the drop-down {id} ({x}, {y}) opened no menu on \
                     the platform"
                ));
            }
            self.driver.pump(self.settle);
        };
        if opened != items {
            return Err(format!(
                "the menu of the drop-down {id} lists {opened:?} on the platform, {items:?} in \
                 the reference"
            ));
        }
        Ok(())
    }

    /// The shadow's structure with every widget's and window's state read
    /// back from the driver, plus whatever the driver still has that the
    /// app destroyed.
    fn driver_tree(&self) -> Tree {
        let mut tree = self.shadow.tree();
        for node in &mut tree.nodes {
            node.state = self.driver.snapshot(node.id);
        }
        let windows: Vec<WindowId> = tree.windows.iter().map(|w| w.id).collect();
        if let Some(native) = self.driver.native_tree(&windows) {
            tree.adopt_native_structure(&native, |id| {
                (!self.retired.contains(&id)).then(|| self.driver.snapshot(id))?
            });
        }
        for window in &mut tree.windows {
            let expected_open = window.open;
            match self.driver.window(window.id) {
                WindowReadback::Native {
                    title,
                    width,
                    height,
                    open,
                } => {
                    if open != expected_open {
                        tree.problems.push(format!(
                            "window {} is {} natively, but the app {} it",
                            window.id.0,
                            if open { "open" } else { "closed" },
                            if expected_open {
                                "keeps it open"
                            } else {
                                "closed"
                            },
                        ));
                    }
                    *window = WindowInfo {
                        id: window.id,
                        title,
                        width,
                        height,
                        open,
                        verified: true,
                    };
                }
                WindowReadback::Unverifiable => window.verified = false,
            }
        }
        for &id in &self.retired {
            if let Some(state) = self.driver.snapshot(id) {
                tree.problems.push(format!(
                    "{id} was destroyed by the app, but the backend still has it: {:?} {:?}",
                    state.kind, state.text
                ));
            }
        }
        if self.compare {
            // While a progress bar is indeterminate the contract lets the
            // platform ignore its value, so the value is not compared then
            // (`Field::Indeterminate` checks the state itself).
            let mut native = tree.clone();
            for node in &mut native.nodes {
                let indeterminate = self
                    .shadow
                    .ui
                    .widgets
                    .get(&node.id)
                    .is_some_and(|w| w.kind == WidgetKind::ProgressBar && w.indeterminate);
                if let (true, Some(state)) = (indeterminate, node.state.as_mut()) {
                    state.value = self.shadow.ui.widgets[&node.id].value.into();
                }
            }
            let differences = compare_with_limits(&native, &self.shadow.tree(), |id| {
                self.driver.window_content_limit(id)
            });
            tree.problems.extend(differences);
        } else if self.check_ids {
            if let Some(native) = self.driver.core_order() {
                let reference = self.shadow.ui.core().document_order();
                let describe = |id: WidgetId| {
                    self.driver.snapshot(id).map(|w| match w.text {
                        Some(text) => format!("{:?} {text:?}", w.kind),
                        None => format!("{:?}", w.kind),
                    })
                };
                tree.problems
                    .extend(id_differences(&native, &reference, describe));
            }
        }
        tree
    }
}

/// The ids of every widget the driver's own core holds, where it reports
/// them.
fn core_ids(driver: &impl TestDriverExt) -> Option<BTreeSet<WidgetId>> {
    let order = driver.core_order()?;
    Some(order.into_iter().flat_map(|(_, ids)| ids).collect())
}

/// Where the driver's core and the shadow's hold different widgets: one
/// problem naming the first native parent (in the reference's order) whose
/// children differ, or none. The ids after the first difference are shifted
/// too, so listing every parent would only repeat it. The widgets only the
/// backend has are named by what `describe` says of them natively.
fn id_differences(
    native: &CoreOrder,
    reference: &CoreOrder,
    describe: impl Fn(WidgetId) -> Option<String>,
) -> Option<String> {
    let children = |order: &CoreOrder, parent: NativeParent| -> Vec<WidgetId> {
        order
            .iter()
            .find(|(p, _)| *p == parent)
            .map(|(_, ids)| ids.clone())
            .unwrap_or_default()
    };
    reference
        .iter()
        .chain(native)
        .map(|(parent, _)| *parent)
        .find_map(|parent| {
            let (have, want) = (children(native, parent), children(reference, parent));
            (have != want).then(|| {
                let list = |ids: &[WidgetId]| {
                    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
                    format!("[{}]", ids.join(", "))
                };
                let only: Vec<String> = have
                    .iter()
                    .filter(|id| !want.contains(id))
                    .map(|id| match describe(*id) {
                        Some(what) => format!("{id} is {what}"),
                        None => format!("{id} has no native widget"),
                    })
                    .collect();
                let only = if only.is_empty() {
                    String::new()
                } else {
                    format!(" (only the backend's: {})", only.join(", "))
                };
                format!(
                    "the reference does not build what the backend's core builds: under \
                     {parent:?} the backend has {}, the reference {}, so their ids name \
                     different widgets{only}",
                    list(&have),
                    list(&want)
                )
            })
        })
}

/// Every difference between a native tree and the reference tree with the
/// same structure, as problems. See the module docs for what is compared.
pub fn compare_trees(native: &Tree, reference: &Tree) -> Vec<String> {
    compare_with_limits(native, reference, |_| None)
}

fn compare_with_limits(
    native: &Tree,
    reference: &Tree,
    limit: impl Fn(WindowId) -> Option<(f32, f32)>,
) -> Vec<String> {
    let mut out = Vec::new();
    for want in &reference.windows {
        let Some(have) = native.windows.iter().find(|w| w.id == want.id) else {
            out.push(format!("window {} is missing natively", want.id.0));
            continue;
        };
        if !have.verified || !have.open || !want.open {
            continue;
        }
        if have.title != want.title {
            out.push(format!(
                "window {}: title is {:?} natively, {:?} in the reference",
                want.id.0, have.title, want.title
            ));
        }
        if have.width != want.width || have.height != want.height {
            let reported = limit(have.id)
                .map(|(w, h)| format!(" (reported limit {w}x{h})"))
                .unwrap_or_default();
            out.push(format!(
                "window {}: content size is {}x{}{reported} natively, {}x{} in the reference",
                want.id.0, have.width, have.height, want.width, want.height
            ));
        }
    }
    for have in native.in_order() {
        if let (Some(state), None) = (&have.state, reference.node(have.id)) {
            out.push(format!(
                "{} {:?}: a native widget the reference does not have",
                have.id, state.kind
            ));
        }
    }
    for want in reference.in_order() {
        let id = want.id;
        let Some(expected) = &want.state else {
            continue;
        };
        let Some(actual) = native.node(id).and_then(|n| n.state.as_ref()) else {
            out.push(format!("{id} {:?}: no native widget", expected.kind));
            continue;
        };
        let mut differ = |field: &str, have: String, want: String| {
            out.push(format!(
                "{id} {:?}: {field} is {have} natively, {want} in the reference",
                expected.kind
            ));
        };
        if actual.kind != expected.kind {
            differ(
                "kind",
                format!("{:?}", actual.kind),
                format!("{:?}", expected.kind),
            );
            continue;
        }
        let (hidden, want_hidden) = (
            native.effectively_hidden(id),
            reference.effectively_hidden(id),
        );
        // The core does not lay hidden nodes out again, so a widget hidden on
        // both sides keeps whatever frame it last had: a platform's from when
        // it was shown, the reference's 0x0. Neither is drawn.
        if actual.frame != expected.frame && !(hidden && want_hidden) {
            differ("frame", frame(actual.frame), frame(expected.frame));
        }
        if actual.enabled != expected.enabled {
            differ(
                "enabled",
                actual.enabled.to_string(),
                expected.enabled.to_string(),
            );
        }
        if hidden != want_hidden {
            differ("hidden", hidden.to_string(), want_hidden.to_string());
        }
        let kind = expected.kind;
        if has_text(kind) && actual.text != expected.text {
            differ(
                "text",
                format!("{:?}", actual.text),
                format!("{:?}", expected.text),
            );
        }
        if matches!(kind, WidgetKind::Checkbox | WidgetKind::Switch)
            && actual.checked != expected.checked
        {
            differ(
                "checked",
                format!("{:?}", actual.checked),
                format!("{:?}", expected.checked),
            );
        }
        if matches!(
            kind,
            WidgetKind::Slider | WidgetKind::ProgressBar | WidgetKind::NumberInput
        ) {
            let close = match (actual.value, expected.value) {
                (Some(a), Some(b)) => (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0),
                (a, b) => a == b,
            };
            if !close {
                differ(
                    "value",
                    format!("{:?}", actual.value),
                    format!("{:?}", expected.value),
                );
            }
        }
        // A select with no items has no selection in the reference;
        // platforms disagree about what an empty control reports.
        if matches!(kind, WidgetKind::Select | WidgetKind::RadioGroup)
            && expected.selected.is_some()
            && actual.selected != expected.selected
        {
            differ(
                "selected",
                format!("{:?}", actual.selected),
                format!("{:?}", expected.selected),
            );
        }
    }
    out
}

/// Kinds whose snapshot `text` the reference reports.
fn has_text(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::Label
            | WidgetKind::Button
            | WidgetKind::Checkbox
            | WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::TextArea
    )
}

impl<D: TestDriverExt> ScenarioTarget for DriverTarget<D> {
    fn begin_step(&mut self, index: usize, description: &str) {
        self.step = format!("step {index} ({description})");
        self.sync_scroll_metrics();
    }

    fn tree(&self) -> Tree {
        self.driver_tree()
    }

    fn perform(&mut self, id: WidgetId, action: &NativeAction) -> Result<(), String> {
        if let NativeAction::Select(index) = action {
            if self.shadow.is_drop_down(id) {
                return self.select_in_drop_down(id, *index);
            }
        }
        self.shadow.perform(id, action)?;
        self.driver
            .try_perform(id, action.clone())
            .map_err(|refused| format!("{REFUSED}{refused}"))?;
        self.driver.pump(self.settle);
        self.retire();
        Ok(())
    }

    fn window_action(&mut self, window: WindowId, action: &WindowAction) -> Result<(), String> {
        // A resize at step zero would erase any remaining opening size
        // fault before the first comparison. Leave it for that comparison.
        if self.compare
            && matches!(action, WindowAction::Resize { .. })
            && self.different_size(window).is_some()
        {
            return Err(format!(
                "window {} already differs in size before resize",
                window.0
            ));
        }
        self.shadow.window_action(window, action)?;
        self.driver.perform_window(window, action);
        self.driver.pump(self.settle);
        self.retire();
        Ok(())
    }

    fn wait(&mut self, ms: u64) {
        self.shadow.wait(ms);
        self.driver.advance(ms);
        self.retire();
    }

    /// The driver first: when it cannot deliver the input (a missing hook,
    /// a refusal), the shadow does not get it either, so the comparison
    /// after the step still holds both at the state before it, and a
    /// difference there is not the missing hook's doing.
    fn input(&mut self, input: &Input) -> Result<(), String> {
        let input = &self.with_reference_ids(input);
        self.driver.input(input).map_err(refused)?;
        self.shadow.input(input)?;
        self.driver.pump(self.settle);
        if let Input::Scale { window, .. } = input {
            self.follow_platform_size(*window, None);
        }
        self.retire();
        Ok(())
    }

    /// The driver's clipboard, if it equals the shadow's.
    /// Placed by the shadow: frames match the backend's after every step
    /// (they are compared), so the point is where the platform shows it.
    /// Placed natively: converted by the platform
    /// ([`TestDriverExt::window_frame`]), which counts scroll offsets.
    /// Without that, the widget's frame as the driver reads it back, plus
    /// each native ancestor's (the frames a production capture may let
    /// differ from the shadow's). A split pane starts where the split
    /// view's dividers put it, from the panes the backend was given and the
    /// split view's native width.
    fn window_frame(&self, id: WidgetId) -> Result<(WindowId, aluminium_core::Rect), String> {
        let tree = self.driver_tree();
        if let Some(placed) = self.driver.window_frame(id) {
            let mut parent = tree.node(id).map(|n| n.parent);
            while let Some(up) = parent {
                match up {
                    NativeParent::Window(window) => return Ok((window, placed?)),
                    other => {
                        parent = crate::tree::container_of(other)
                            .and_then(|c| tree.node(c))
                            .map(|n| n.parent);
                    }
                }
            }
            return Err(format!("{id} has no window in the native tree"));
        }
        let native = |id: WidgetId| -> Result<(aluminium_core::Rect, NativeParent), String> {
            let node = tree
                .node(id)
                .ok_or_else(|| format!("{id} is not in the native tree"))?;
            let state = node
                .state
                .as_ref()
                .ok_or_else(|| format!("{id} has no native widget"))?;
            Ok((state.frame, node.parent))
        };
        let (mut frame, mut parent) = native(id)?;
        loop {
            let container = match parent {
                NativeParent::Window(window) => return Ok((window, frame)),
                other => {
                    crate::tree::container_of(other).ok_or_else(|| format!("{id} has no window"))?
                }
            };
            let (outer, up) = native(container)?;
            if let NativeParent::SplitPane { split, pane } = parent {
                let panes = self
                    .shadow
                    .ui
                    .widgets
                    .get(&split)
                    .map(|w| w.chrome.split_panes.clone())
                    .unwrap_or_default();
                let offsets = aluminium_core::protocol::split_pane_offsets_in(&panes, outer.width);
                frame.x += offsets.get(pane as usize).copied().unwrap_or(0.0);
            }
            frame.x += outer.x;
            frame.y += outer.y;
            parent = up;
        }
    }

    /// The alerts the platform shows ([`TestDriverExt::alert_titles`]).
    fn alert_titles(&self, window: WindowId) -> Result<Vec<String>, String> {
        self.driver
            .alert_titles(window)
            .ok_or_else(|| crate::native::hooks::missing_readback_named("alert_titles"))
    }

    /// The context menu the platform shows
    /// ([`TestDriverExt::context_menu_items`]).
    fn context_menu_items(&self, window: WindowId) -> Result<Option<Vec<String>>, String> {
        self.driver
            .context_menu_items(window)
            .ok_or_else(|| crate::native::hooks::missing_readback_named("context_menu_items"))
    }

    /// The insets the platform reports, read back through the driver
    /// ([`TestDriverExt::window_insets`]).
    fn window_insets(&self, window: WindowId) -> Result<aluminium_core::WindowInsets, String> {
        self.driver
            .window_insets(window)
            .ok_or_else(|| crate::native::hooks::missing_readback_named("window_insets"))
    }

    /// The native rows, which must equal the reference's.
    fn table_rows(
        &self,
        id: WidgetId,
    ) -> Result<Vec<aluminium_core::inspect::TableRowSnapshot>, String> {
        let have = BackendTestDriver::table_rows(&self.driver, id).map_err(refused)?;
        let want = self.shadow.table_rows(id)?;
        if have == want {
            Ok(have)
        } else {
            Err(format!(
                "table {id} holds {have:?} natively, {want:?} in the reference"
            ))
        }
    }

    /// The native selection, which must equal the reference's.
    fn table_selection(
        &self,
        id: WidgetId,
    ) -> Result<aluminium_core::inspect::TableSelectionSnapshot, String> {
        let have = BackendTestDriver::table_selection(&self.driver, id).map_err(refused)?;
        let want = self.shadow.table_selection(id)?;
        if have == want {
            Ok(have)
        } else {
            Err(format!(
                "table {id} has selected {have:?} natively, {want:?} in the reference"
            ))
        }
    }

    /// The native frame, without the header that every backend draws.
    fn table_room(&self, id: WidgetId) -> Result<f32, String> {
        let header = self.shadow.table_header(id)?;
        Ok(self.window_frame(id)?.1.height - header)
    }

    fn return_key(&self) -> aluminium_core::theme::ReturnKey {
        self.shadow.return_key()
    }

    /// The native rows in view, which must equal the reference's.
    fn table_rows_in_view(&self, id: WidgetId) -> Result<Vec<u32>, String> {
        let have = BackendTestDriver::table_rows_in_view(&self.driver, id).map_err(refused)?;
        let want = self.shadow.table_rows_in_view(id)?;
        if have == want {
            Ok(have)
        } else {
            Err(format!(
                "table {id} shows rows {have:?} natively, {want:?} in the reference"
            ))
        }
    }

    fn press_table_row(&mut self, id: WidgetId, index: u32) -> Result<(), String> {
        self.shadow.press_table_row(id, index)?;
        BackendTestDriver::press_table_row(&mut self.driver, id, index).map_err(refused)?;
        self.driver.pump(self.settle);
        self.retire();
        Ok(())
    }

    fn click_table_row(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: aluminium_core::Modifiers,
    ) -> Result<(), String> {
        self.shadow.click_table_row(id, index, modifiers)?;
        BackendTestDriver::click_table_row(&mut self.driver, id, index, modifiers)
            .map_err(refused)?;
        self.driver.pump(self.settle);
        self.retire();
        Ok(())
    }

    fn scroll_table(&mut self, id: WidgetId, top: u32) -> Result<(), String> {
        self.shadow.scroll_table(id, top)?;
        BackendTestDriver::scroll_table(&mut self.driver, id, top).map_err(refused)?;
        self.driver.pump(self.settle);
        self.retire();
        Ok(())
    }

    /// The native frames. The reference's are taken too, so a later read
    /// of either starts at the same point.
    fn presented(
        &mut self,
        id: WidgetId,
    ) -> Result<Vec<aluminium_core::inspect::PresentedFrame>, String> {
        let _ = self.shadow.presented(id);
        BackendTestDriver::presented(&mut self.driver, id).map_err(refused)
    }

    fn frame_times(&mut self) -> Result<Vec<aluminium_core::inspect::FrameTime>, String> {
        let _ = self.shadow.frame_times();
        BackendTestDriver::frame_times(&mut self.driver).map_err(refused)
    }

    /// The native grid, which must equal the reference's, but for its
    /// revision: how many patches it took to get there depends on how many
    /// frames the platform drew between the steps (`WAVE6.md` §6.2: the
    /// core merges frames nobody saw), which the reference cannot know.
    fn cells(&self, id: WidgetId) -> Result<aluminium_core::inspect::CellsSnapshot, String> {
        let have = BackendTestDriver::cells(&self.driver, id).map_err(refused)?;
        let want = self.shadow.cells(id)?;
        let mut same = have.clone();
        same.revision = want.revision;
        if same == want {
            Ok(have)
        } else {
            Err(format!(
                "cell grid {id} shows {have:?} natively, {want:?} in the reference"
            ))
        }
    }

    /// The native accessible text, which must equal the reference's.
    fn cell_text(&self, id: WidgetId) -> Result<String, String> {
        let have = BackendTestDriver::cell_text(&self.driver, id).map_err(refused)?;
        let want = self.shadow.cell_text(id)?;
        if have == want {
            Ok(have)
        } else {
            Err(format!(
                "cell grid {id} reads {have:?} natively, {want:?} in the reference"
            ))
        }
    }

    /// The reference's flag, once the platform's accessibility tree agrees
    /// with the reference's ([`ScenarioTarget::a11y`]), which compares
    /// `selected`.
    fn a11y_selected(&self, id: WidgetId) -> Result<bool, String> {
        self.a11y()?;
        self.shadow.a11y_selected(id)
    }

    fn clipboard(&self) -> Result<Option<String>, String> {
        let want = self.shadow.clipboard()?;
        // WS-1D's `BackendTestDriver::clipboard_text`.
        let have = BackendTestDriver::clipboard_text(&self.driver)?;
        if have == want {
            Ok(have)
        } else {
            Err(format!(
                "the clipboard holds {have:?} natively, {want:?} in the reference"
            ))
        }
    }

    /// Read back natively ([`TestDriverExt::scrolled_into_view`]).
    fn scrolled_into_view(&self, id: WidgetId) -> Result<bool, String> {
        self.driver
            .scrolled_into_view(id)
            .ok_or_else(|| crate::native::hooks::missing_readback_named("scrolled_into_view"))
    }

    /// Read from the page natively ([`TestDriverExt::web_messages`]).
    fn web_messages(&self, id: WidgetId) -> Result<Vec<String>, String> {
        self.driver
            .web_messages(id)
            .ok_or_else(|| crate::native::hooks::missing_readback_named("web_messages"))
    }

    /// The loop is idle while a message is on its way through the page's
    /// process, so [`settle`](Self::settle) alone does not wait for it.
    fn wait_for_web_messages(
        &mut self,
        id: WidgetId,
        at_least: usize,
    ) -> Result<Vec<String>, String> {
        let start = Instant::now();
        let first = self.web_messages(id)?;
        while self.web_messages(id)?.len() < at_least && start.elapsed() < self.page_wait {
            self.driver.pump(Duration::from_millis(20));
        }
        self.say_if_slow(start, || {
            format!("{id}'s page had {first:?}, not yet {at_least} message(s)")
        });
        // A message more than asked for arrives too. `pump` returns as soon
        // as the loop is idle, so once is not long enough.
        let start = Instant::now();
        while start.elapsed() < WEB_MESSAGE_EXTRA {
            self.driver.pump(Duration::from_millis(20));
        }
        self.sync_scroll_metrics();
        self.web_messages(id)
    }

    /// A page's message, title or navigation can come after the script that
    /// caused it has answered: a message waits in the page until the page is
    /// bound, for one. A tree that differs for longer than that is wrong.
    fn wait_for_pages(&mut self) {
        let widgets = &self.shadow.ui.widgets;
        if !self.compare || !widgets.values().any(|w| w.kind == WidgetKind::WebView) {
            return;
        }
        let start = Instant::now();
        let first = self.tree().problems.into_iter().next();
        let mut settled = first.is_none();
        while !settled && start.elapsed() < self.page_wait {
            self.driver.pump(Duration::from_millis(20));
            self.retire();
            settled = self.tree().problems.is_empty();
        }
        self.say_if_slow(start, || first.unwrap_or_default());
    }

    /// Natively ([`TestDriverExt::web_failures`]), waiting for a load to
    /// give up; the shadow's count must be the same.
    fn web_failures(&mut self, id: WidgetId, at_least: u32) -> Result<u32, String> {
        let have = self
            .driver
            .web_failures(id, at_least, WEB_FAILURE_WAIT)
            .ok_or_else(|| crate::native::hooks::missing_readback_named("web_failures"))?;
        self.sync_scroll_metrics();
        let reference = self.shadow.web_failures(id, at_least)?;
        if have == reference {
            Ok(have)
        } else {
            Err(format!(
                "{id} reported {have} load failures natively, {reference} in the reference"
            ))
        }
    }

    /// The URLs the driver intercepted, if they equal the shadow's.
    fn opened_urls(&self) -> Result<Vec<String>, String> {
        let want = self.shadow.opened_urls()?;
        let have = self.driver.opened_urls()?;
        if have == want {
            Ok(have)
        } else {
            Err(format!(
                "opened URLs are {have:?} natively, {want:?} in the reference"
            ))
        }
    }

    /// What the platform tells of it, not what the shadow has.
    fn element(&self, id: WidgetId) -> Result<Option<A11yNode>, String> {
        let line = self.driver.accessibility_element(id)?;
        line.map(|line| A11yNode::parse(&line)).transpose()
    }

    fn scroll_into_reach(&mut self, id: WidgetId) -> Result<(), String> {
        self.scroll_to(id)?;
        self.scroll_reference_with(id)
    }

    fn reference(&self, id: WidgetId) -> Option<&FakeWidget> {
        self.shadow.reference(id)
    }

    /// The driver's value, if it equals the shadow's.
    fn read_field(&self, id: WidgetId, field: Field) -> Result<Option<String>, String> {
        let want = self.shadow.read_field(id, field)?;
        if field == Field::ScrollBars && !self.reads_back_bars(id) {
            return Ok(want);
        }
        let have = self.driver.read_field(id, field)?;
        if have == want {
            Ok(have)
        } else {
            let kind = self
                .shadow
                .ui
                .widgets
                .get(&id)
                .map(|w| format!(" {:?}", w.kind))
                .unwrap_or_default();
            Err(format!(
                "{id}{kind}: {field} is {have:?} natively, {want:?} in the reference"
            ))
        }
    }

    /// The driver's rendering of the window after the settle time, and where
    /// [`TestDriverExt::controls_animate`], once it is at rest: when four
    /// frames in a row look the same as the one before. A platform control
    /// can animate longer than any settle time and say nothing about it (an
    /// `NSSwitch` is drawn by AppKit itself, with no layer animation to ask
    /// about), so what is waited for is the picture itself. A window that
    /// still changes after 120 frames is an error: whichever frame came last
    /// shows nothing a baseline can be held to. Only a scenario that
    /// declares [`Motion::Continuous`] (a spinner) is taken as it is then,
    /// and its `source`, which the report shows, says so.
    fn capture(
        &mut self,
        window: WindowId,
        motion: Motion,
    ) -> Result<crate::visual::Image, String> {
        self.driver.pump(self.settle);
        self.sync_scroll_metrics();
        let mut image = TestDriverExt::capture(&mut self.driver, window)?;
        if !self.driver.controls_animate() {
            return Ok(image);
        }
        let mut same = 0;
        for _ in 0..REST_LIMIT {
            self.driver.pump(REST_FRAME);
            self.sync_scroll_metrics();
            let next = TestDriverExt::capture(&mut self.driver, window)?;
            let still = (next.width, next.height) == (image.width, image.height)
                && next.pixels == image.pixels;
            same = if still { same + 1 } else { 0 };
            image = next;
            if same == REST_FRAMES {
                return Ok(image);
            }
        }
        if motion == Motion::ComesToRest {
            return Err(format!(
                "the window never came to rest: it was still changing after {REST_LIMIT} frames. \
                 A scene that is meant to keep moving says `continuous-motion` in its scene file"
            ));
        }
        let source = image.source.take().unwrap_or_default();
        image.source = Some(
            format!("{source} (still changing)")
                .trim_start()
                .to_string(),
        );
        Ok(image)
    }

    /// The driver's dump, if it equals the shadow's; otherwise every
    /// difference.
    fn a11y(&self) -> Result<String, String> {
        let native = self.driver.accessibility_dump().map_err(refused)?;
        let native = A11yTree::parse(&native)
            .map_err(|e| format!("the driver's accessibility dump is malformed: {e}"))?;
        let reference = A11yTree::parse(&self.shadow.a11y()?)
            .map_err(|e| format!("the headless accessibility dump is malformed: {e}"))?;
        let differences = native.diff(&reference, A11yCompare::default());
        if differences.is_empty() {
            Ok(native.render())
        } else {
            Err(format!(
                "{A11Y_DIFFERS} from the reference:\n{}\n{A11Y_PLATFORM}\n{}reference:\n{}",
                differences.join("\n"),
                native.render(),
                reference.render()
            ))
        }
    }
}

/// A driver error, marked as a refusal unless it is a missing hook or
/// readback (which [`FailureKind`](crate::FailureKind) classifies itself).
fn refused(error: String) -> String {
    use crate::native::hooks::{missing_hook_name, missing_readback_field};
    if missing_hook_name(&error).is_some() || missing_readback_field(&error).is_some() {
        error
    } else {
        format!("{REFUSED}{error}")
    }
}

/// A [`BackendTestDriver`] over [`HeadlessUi`]: the loopback driver. It
/// lets the generic runner be tested without a display, and shows a
/// backend author the minimum a driver must do.
pub struct HeadlessDriver {
    target: HeadlessTarget,
}

impl HeadlessDriver {
    pub fn new(app: App) -> Self {
        HeadlessDriver {
            target: HeadlessTarget::new(app),
        }
    }

    /// The loopback driver with its core on `platform`'s metrics table, as
    /// a backend in production mode runs (`native::launch_production`).
    pub fn on_platform(
        app: App,
        capabilities: aluminium_core::Capabilities,
        platform: aluminium_core::Platform,
    ) -> Self {
        let metrics = std::rc::Rc::new(crate::headless::PlatformDefaults(platform));
        Self::with_metrics(app, capabilities, metrics)
    }

    /// The loopback driver with its core on `metrics`, as a backend that
    /// measures its own controls and fonts installs them.
    pub fn with_metrics(
        app: App,
        capabilities: aluminium_core::Capabilities,
        metrics: std::rc::Rc<dyn aluminium_core::PlatformMetrics>,
    ) -> Self {
        HeadlessDriver {
            target: HeadlessTarget::with_metrics(app, capabilities, metrics),
        }
    }

    /// The loopback driver declaring `capabilities`, as a backend that
    /// lacks some declares its own.
    pub fn with_capabilities(app: App, capabilities: aluminium_core::Capabilities) -> Self {
        HeadlessDriver {
            target: HeadlessTarget::with_capabilities(app, capabilities),
        }
    }

    /// The loopback driver for `scenario`, declaring its
    /// [`reference_capabilities`](crate::Scenario::reference_capabilities)
    /// as a backend declares its own.
    pub fn for_scenario(scenario: &crate::Scenario) -> Self {
        HeadlessDriver {
            target: HeadlessTarget::for_scenario(scenario),
        }
    }

    /// A loopback driver whose windows are laid out at `scale`, as a
    /// backend on a high-density display reports.
    pub fn with_scale(app: App, scale: f32) -> Self {
        let mut driver = HeadlessDriver::new(app);
        let windows: Vec<WindowId> = driver.target.ui.windows.keys().copied().collect();
        for window in windows {
            driver.target.ui.set_scale(window, scale);
        }
        driver
    }

    /// A loopback driver whose windows report a title bar `top` points
    /// tall, as a platform's does (AppKit 32, GTK 45 or 46), when it
    /// declares `window_insets`.
    pub fn with_title_bar(mut self, top: f32) -> Self {
        let windows: Vec<WindowId> = self.target.ui.windows.keys().copied().collect();
        for window in windows {
            let mut insets = self.target.ui.windows[&window].insets;
            insets.top = top;
            self.target.ui.set_window_insets(window, insets);
        }
        self
    }

    pub fn ui(&self) -> &HeadlessUi {
        &self.target.ui
    }
}

impl BackendTestDriver for HeadlessDriver {
    /// Events are delivered synchronously, so the loop is always idle and
    /// pumping does nothing. In particular it does not move the clock; only
    /// [`TestDriverExt::advance`] does.
    fn pump(&mut self, _max: Duration) {}

    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        snapshot_in(&self.target.ui, id)
    }

    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        if let Err(message) = self.target.perform(id, &action) {
            panic!("HeadlessDriver: {message}");
        }
    }

    fn clipboard_text(&self) -> Result<Option<String>, String> {
        self.target.clipboard()
    }

    fn table_rows(
        &self,
        id: WidgetId,
    ) -> Result<Vec<aluminium_core::inspect::TableRowSnapshot>, String> {
        self.target.table_rows(id)
    }

    fn table_selection(
        &self,
        id: WidgetId,
    ) -> Result<aluminium_core::inspect::TableSelectionSnapshot, String> {
        self.target.table_selection(id)
    }

    fn scroll_table(&mut self, id: WidgetId, top: u32) -> Result<(), String> {
        self.target.scroll_table(id, top)
    }

    fn table_rows_in_view(&self, id: WidgetId) -> Result<Vec<u32>, String> {
        self.target.table_rows_in_view(id)
    }

    fn press_table_row(&mut self, id: WidgetId, index: u32) -> Result<(), String> {
        self.target.press_table_row(id, index)
    }

    fn click_table_row(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: aluminium_core::Modifiers,
    ) -> Result<(), String> {
        self.target.click_table_row(id, index, modifiers)
    }

    fn cells(&self, id: WidgetId) -> Result<aluminium_core::inspect::CellsSnapshot, String> {
        self.target.cells(id)
    }

    fn cell_text(&self, id: WidgetId) -> Result<String, String> {
        self.target.cell_text(id)
    }

    fn presented(
        &mut self,
        id: WidgetId,
    ) -> Result<Vec<aluminium_core::inspect::PresentedFrame>, String> {
        self.target.presented(id)
    }

    fn frame_times(&mut self) -> Result<Vec<aluminium_core::inspect::FrameTime>, String> {
        self.target.frame_times()
    }
}

impl TestDriverExt for HeadlessDriver {
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        if let Err(message) = self.target.window_action(window, action) {
            panic!("HeadlessDriver: {message}");
        }
    }

    fn window(&self, window: WindowId) -> WindowReadback {
        match self.target.ui.windows.get(&window) {
            Some(w) => WindowReadback::Native {
                title: w.title.clone(),
                width: w.width,
                height: w.height,
                open: w.open,
            },
            None => WindowReadback::Native {
                title: String::new(),
                width: 0.0,
                height: 0.0,
                open: false,
            },
        }
    }

    /// Advances the virtual timer clock, exactly as the shadow's does.
    fn advance(&mut self, ms: u64) {
        self.target.wait(ms);
    }

    fn input(&mut self, input: &Input) -> Result<(), String> {
        self.target.input(input)
    }

    /// Scrolls the innermost scroll view at the pointer, 48 points a notch.
    fn wheel(&mut self, window: WindowId, at: (f32, f32), notches: i32) -> Result<(), String> {
        let tree = self.target.tree();
        let scrolls = |n: &&crate::tree::NodeInfo| {
            let kind = n.state.as_ref().map(|state| state.kind);
            let place = self.target.window_frame(n.id);
            kind == Some(WidgetKind::Scroll)
                && place.is_ok_and(|(of, r)| {
                    let inside = (r.x..r.x + r.width).contains(&at.0);
                    of == window && inside && (r.y..r.y + r.height).contains(&at.1)
                })
        };
        if let Some(scroll) = tree.in_order().into_iter().rfind(scrolls).map(|n| n.id) {
            let (x, y) = self.target.ui.scroll_offset(scroll);
            let to = y - 48.0 * notches as f32;
            self.target.ui.scroll_to(scroll, x, to);
        }
        Ok(())
    }

    fn accessibility_dump(&self) -> Result<String, String> {
        Ok(self.target.ui.a11y_tree())
    }

    fn accessibility_element(&self, id: WidgetId) -> Result<Option<String>, String> {
        Ok(self.target.element(id)?.map(|element| element.line()))
    }

    fn capabilities(&self) -> Option<aluminium_core::Capabilities> {
        Some(self.target.ui.capabilities())
    }

    fn window_insets(&self, window: WindowId) -> Option<aluminium_core::WindowInsets> {
        self.target.window_insets(window).ok()
    }

    fn alert_titles(&self, window: WindowId) -> Option<Vec<String>> {
        self.target.alert_titles(window).ok()
    }

    fn installed_metrics(&self) -> Option<std::rc::Rc<dyn aluminium_core::PlatformMetrics>> {
        Some(self.target.ui.core().metrics())
    }

    fn watch_context_menus(&mut self) -> Result<(), String> {
        self.target.opened_menu = None;
        Ok(())
    }

    fn opened_context_menu(&mut self) -> Result<Option<Vec<String>>, String> {
        Ok(self.target.opened_menu.clone())
    }

    fn window_frame(&self, id: WidgetId) -> Option<Result<aluminium_core::Rect, String>> {
        Some(self.target.window_frame(id).map(|(_, frame)| frame))
    }

    fn context_menu_items(&self, window: WindowId) -> Option<Option<Vec<String>>> {
        self.target.context_menu_items(window).ok()
    }

    fn scrolled_into_view(&self, id: WidgetId) -> Option<bool> {
        self.target.scrolled_into_view(id).ok()
    }

    fn web_messages(&self, id: WidgetId) -> Option<Vec<String>> {
        self.target.web_messages(id).ok()
    }

    fn web_failures(&mut self, id: WidgetId, at_least: u32, _: Duration) -> Option<u32> {
        self.target.web_failures(id, at_least).ok()
    }

    fn opened_urls(&self) -> Result<Vec<String>, String> {
        self.target.opened_urls()
    }

    fn window_scale(&self, window: WindowId) -> f32 {
        self.target.ui.windows.get(&window).map_or(1.0, |w| w.scale)
    }

    fn read_field(&self, id: WidgetId, field: Field) -> Result<Option<String>, String> {
        self.target.read_field(id, field)
    }

    fn core_order(&self) -> Option<CoreOrder> {
        Some(self.target.ui.core().document_order())
    }

    fn native_tree(&self, windows: &[WindowId]) -> Option<Vec<(WidgetId, Option<NativeParent>)>> {
        let tree = self.target.tree();
        let reachable = tree.reachable_from(windows);
        Some(
            tree.in_order()
                .into_iter()
                .filter(|n| reachable.contains(&n.id))
                .map(|n| (n.id, Some(n.parent)))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_long_wait_names_the_step_the_time_and_the_difference() {
        let waited = std::time::Duration::from_millis(1540);
        assert_eq!(
            super::slow_line(
                "step 3 (click \"Post\")",
                waited,
                "#1 Label: text is \"a\nb\""
            ),
            "testkit: step 3 (click \"Post\") waited 1.5 s for a page; \
             before: #1 Label: text is \"a b\""
        );
    }

    use super::*;
    use aluminium_core::prelude::*;

    /// Of the two presentations of scroll bars only the one that a backend
    /// does not honour goes unread.
    #[test]
    fn scroll_bars_are_read_back_for_each_presentation_by_itself() {
        use aluminium_core::protocol::ScrollBars::{self, Auto, Classic, Overlay};
        let app = |bars: ScrollBars| {
            App::new().window(Window::new("Bars", move || {
                Scroll::new(Text::new("row")).scroll_bars(bars).into()
            }))
        };
        // The platform shows `Auto`, whatever the app asked for.
        let passes = |overlay, classic, asked| {
            let mut c = aluminium_core::headless::headless_capabilities();
            (c.overlay_scroll_bars, c.classic_scroll_bars) = (overlay, classic);
            let target =
                DriverTarget::new(HeadlessDriver::with_capabilities(app(Auto), c), app(asked));
            let mut widgets = target.shadow.ui.widgets.iter();
            let id = *widgets
                .find(|(_, w)| w.kind == WidgetKind::Scroll)
                .unwrap()
                .0;
            target
                .read_field(id, crate::scenario::Field::ScrollBars)
                .is_ok()
        };
        for (overlay, classic, asked, want) in [
            (true, true, Overlay, false),
            (true, true, Classic, false),
            (true, false, Overlay, false),
            (true, false, Classic, true),
            (false, true, Overlay, true),
            (false, true, Classic, false),
            (false, false, Overlay, true),
            (false, false, Classic, true),
        ] {
            let has = passes(overlay, classic, asked);
            assert_eq!(has, want, "overlay {overlay}, classic {classic}: {asked:?}");
        }
    }

    /// A widget only one side has is a listable difference, whichever side.
    #[test]
    fn a_widget_only_one_side_has_can_be_listed() {
        let tree = |rows: usize| {
            let app = App::new().window(Window::new("Rows", move || {
                (0..rows)
                    .fold(Column::new(), |column, _| column.child(Text::new("row")))
                    .into()
            }));
            HeadlessTarget::new(app).tree()
        };
        let (one, two) = (tree(1), tree(2));
        let id = two.in_order().last().unwrap().id;
        let subjects = |native, reference| -> Vec<_> {
            compare_trees(native, reference)
                .iter()
                .map(|problem| problem_subject(problem))
                .collect()
        };
        assert!(subjects(&two, &one).contains(&Some(format!("{id}.extra"))));
        assert!(subjects(&one, &two).contains(&Some(format!("{id}.widget"))));
    }
}
