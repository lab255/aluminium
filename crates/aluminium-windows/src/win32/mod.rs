//! The real Win32 implementation. Windows-only (`windows` crate is
//! target-gated in Cargo.toml).
//!
//! Modules:
//!
//! * this module — [`run`]: DPI awareness, common controls, window classes,
//!   text measurer, initial batch, show, message loop.
//! * `state` — the controller state. One `Rc<Shared>` is owned by `run`;
//!   every top-level window and every `Scroll`, `RadioGroup` or `Surface`
//!   container holds another strong reference in its `GWLP_USERDATA`
//!   (stashed during `WM_NCCREATE` from `CREATESTRUCTW.lpCreateParams`,
//!   released in `WM_NCDESTROY`), and every single-line `EDIT` subclass
//!   holds one in its `dwRefData`.
//! * `dispatch` — event dispatch (`dispatch_event`/`pump`) serializes
//!   [`UiCore::handle_event`] calls: events raised re-entrantly while a
//!   batch is being applied are queued and delivered afterwards, so the
//!   core is never re-entered. Batch application (`apply_batch`)
//!   translates `Mutation`s to Win32 calls.
//! * `widgets` — widget creation, props and destruction.
//! * `frames` — frames and scrolling.
//! * `behind` — what lies behind a child window, so it can paint it.
//! * `images` — WIC decoding for `Image`.
//! * `buffer` — painting into a bitmap first.
//! * `text` — fonts and the text measurer.
//! * `procs` and `subclass` — window procedures and `EDIT` subclasses.
//! * `order` — native sibling order (z-order = document order).
//! * `focus` and `keyboard` — focus requests and reports, and keyboard
//!   dispatch (focused widget, key equivalents, button roles).
//! * `set_aside` — what is behind a modal surface: its focus, and what may
//!   change it.
//! * `pointer` — click, hover and focus on surfaces, pointer events with
//!   capture, pass-through hit testing and cursors.
//! * `dialogs` — open and save dialogs; `alerts` — task-dialog alerts.
//! * `menus` — the menu bar, menu shortcuts and context menus.
//! * `lifecycle` — the waker, logoff and shutdown, the broadcast window.
//! * `environment` — motion, contrast, accent and text-size settings.
//! * `appearance` — light/dark and high contrast of a window, Mica;
//!   `palette` — the colours of each.
//! * `tooltip` and `a11y` — tooltips and accessibility annotations;
//!   `uia` dumps the UI Automation tree for the test driver.
//! * `util` — unit and string conversions.
//! * WS-5 Phase E, the Appliance kinds (state in `appliance`):
//!   `web_view` (WebView2), `log_view` (a read-only `EDIT`), `tray`
//!   (notification-area icons for status items) and `services` (the
//!   clipboard, opening URLs, the accessory activation policy);
//!   `driver_kinds` adds their test driver methods.
//!
//! All protocol geometry is logical points; conversion to pixels happens
//! here, at the owning top-level window's current DPI (`dpi / 96`).

mod a11y;
mod alerts;
mod appearance;
mod appliance;
mod behind;
mod buffer;
mod button;
mod capture;
mod cell_grid;
mod chrome;
mod clipping;
mod comctl;
mod command_bar;
mod command_bar_uia;
mod cues;
mod dialogs;
mod dispatch;
mod divider;
mod draw;
mod drawn_alert;
mod drawn_alert_uia;
mod drawn_menu;
mod drawn_menu_bar;
mod drawn_menu_bar_uia;
mod drawn_menu_uia;
pub(crate) mod driver;
mod driver_alerts;
mod driver_fiber;
mod driver_front;
pub(crate) mod driver_kinds;
pub(crate) mod driver_toolbar;
mod environment;
mod field_frame;
mod focus;
mod fonts;
mod frames;
mod images;
mod input_method;
mod keyboard;
mod label_paint;
mod lifecycle;
mod list_focus;
mod locale;
pub(crate) mod log_view;
mod menus;
mod metrics;
mod notices;
mod order;
mod overlay_scroll;
mod palette;
mod placeholder;
mod pointer;
mod procs;
mod radio_paint;
mod ring_window;
mod selected_state;
mod services;
mod set_aside;
mod spin;
mod state;
mod subclass;
mod surface_acc;
mod switch;
mod table;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_alert_behavior;
#[cfg(test)]
mod tests_alert_suppression;
#[cfg(test)]
mod tests_alerts;
#[cfg(test)]
mod tests_announcements;
#[cfg(test)]
mod tests_appearance;
#[cfg(test)]
mod tests_buttons;
#[cfg(test)]
mod tests_chrome;
#[cfg(test)]
mod tests_clipping;
#[cfg(test)]
mod tests_colours;
#[cfg(test)]
mod tests_command_bar;
#[cfg(test)]
mod tests_command_bar_input;
#[cfg(test)]
mod tests_command_bar_stays;
#[cfg(test)]
mod tests_composition;
#[cfg(test)]
mod tests_dates;
#[cfg(test)]
mod tests_drawing;
#[cfg(test)]
mod tests_drawn_alert_rules;
#[cfg(test)]
mod tests_drawn_alerts;
#[cfg(test)]
mod tests_drawn_menu_bar;
#[cfg(test)]
mod tests_drawn_menus;
#[cfg(test)]
mod tests_focus_state;
#[cfg(test)]
mod tests_fonts;
#[cfg(test)]
mod tests_hooks;
#[cfg(test)]
mod tests_input_contexts;
#[cfg(test)]
mod tests_interaction;
#[cfg(test)]
mod tests_leaving;
#[cfg(test)]
mod tests_lifecycle;
#[cfg(test)]
mod tests_list_focus;
#[cfg(test)]
mod tests_log_view;
#[cfg(test)]
mod tests_menus;
#[cfg(test)]
mod tests_midway;
#[cfg(test)]
mod tests_pointer_cover;
#[cfg(test)]
mod tests_polish;
#[cfg(test)]
mod tests_primitives;
#[cfg(test)]
mod tests_refused_changes;
#[cfg(test)]
mod tests_ring;
#[cfg(test)]
mod tests_set_aside;
#[cfg(test)]
mod tests_standard_and_steps;
#[cfg(test)]
mod tests_states;
#[cfg(test)]
mod tests_text_service;
#[cfg(test)]
mod tests_tray;
#[cfg(test)]
mod tests_type;
#[cfg(test)]
mod tests_web_view;
#[cfg(test)]
mod tests_web_view_failures;
#[cfg(test)]
mod tests_web_view_focus;
#[cfg(test)]
mod tests_window_controls;
mod text;
mod tooltip;
mod transactions;
mod tray;
mod ui_thread;
mod uia;
mod uia_choice;
mod uia_provider;
mod uia_scroll;
mod util;
mod web_view;
mod widgets;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

use aluminium_core::protocol::{Capabilities, Event, WindowId};
use aluminium_core::{AluError, DefaultMetrics, PlatformMetrics, UiCore};
use metrics::Win32Metrics;

use crate::skipped::SkippedWidgets;
use comctl::VisualStyles;
use dispatch::{apply_batch, pump, Dispatching};
use procs::{group_proc, scroll_proc, surface_proc, take_panic, window_proc};
use state::{Shared, State};
use text::{ui_font_face, Win32Measurer};
use util::colorref;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, COLOR_BTNFACE, HBRUSH, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetAncestor, GetMessageW, IsDialogMessageW,
    LoadCursorW, PostQuitMessage, RegisterClassW, TranslateMessage, GA_ROOT, HWND_MESSAGE,
    IDC_ARROW, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_SYSCHAR, WM_USER, WNDCLASSW,
};

/// Class name for top-level Aluminium windows.
pub(super) const ALU_WINDOW_CLASS: PCWSTR = w!("AluminiumWindow");
/// Class name for `Scroll` container child windows.
pub(super) const ALU_SCROLL_CLASS: PCWSTR = w!("AluminiumScroll");
/// Class name for `RadioGroup` container child windows.
pub(super) const ALU_GROUP_CLASS: PCWSTR = w!("AluminiumGroup");
pub(super) const ALU_SURFACE_CLASS: PCWSTR = w!("AluminiumSurface");
pub(super) const ALU_ES_PASSWORD: u32 = 0x0020;

/// `TBM_GETPOS` is absent from the Win32 metadata (its value collides with
/// `WM_USER`); per CommCtrl.h it is `WM_USER + 0`.
pub(super) const TBM_GETPOS: u32 = WM_USER;

/// Slider `f64` values are mapped linearly onto this many trackbar ticks.
pub(super) const SLIDER_TICKS: f64 = 1000.0;

/// ProgressBar `f64` values are mapped linearly onto this integer range.
pub(super) const PROGRESS_TICKS: f64 = 10_000.0;

/// Extra height (logical points) added to a combobox's window for its
/// dropped-down list. The closed field is sized separately
/// (`widgets::fit_select_field`), so the surplus only reserves room for the
/// list to open into (comctl32 v6 sizes the list to its items regardless).
pub(super) const COMBO_LIST_PT: f32 = 200.0;

/// A NumberInput up-down's internal 32-bit position range. The position is
/// parked mid-range and never moves (UDN_DELTAPOS is vetoed — the value
/// lives in `WidgetData.value`); the explicitly ascending range only fixes
/// the arrow orientation (up = positive `iDelta`, never the control's
/// inverted 100..0 default).
pub(super) const UPDOWN_RANGE: isize = 1000;

/// One "line" of arrow/wheel scrolling, in logical points.
pub(super) const SCROLL_LINE_PT: f32 = 20.0;

/// Wheel lines per notch when the system setting cannot be read.
pub(super) const DEFAULT_WHEEL_LINES: u32 = 3;

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Drive `core` with the Win32 event loop until the core sends `Quit`.
pub fn run(core: UiCore) -> Result<(), AluError> {
    Session::start(core, true, false, false)?.run_loop()
}

/// What this backend supports beyond the base protocol, on this system:
/// the declared set ([`crate::capabilities::declared`]) with the two that
/// depend on the executable's manifest probed, and whether the system has
/// the WebView2 runtime.
fn capabilities() -> Capabilities {
    crate::capabilities::declared(
        alerts::supported(),
        draw::layered_children_supported(),
        web_view::runtime_available(),
    )
}

/// A started backend on the current thread: visual styles active, classes
/// registered, the initial batch applied and its windows shown. [`run`]
/// drives it to completion; the test driver pumps it in slices.
struct Session {
    pub(super) shared: Rc<Shared>,
    /// This session's use of the thread's comctl32 v6 activation. Dropped
    /// after `Drop::drop` has destroyed every window, so no control
    /// outlives the activation it was created under.
    styles: VisualStyles,
}

impl Session {
    /// Set up the backend for `core` and apply its initial batch.
    /// `platform_measurer` installs the GDI text measurer; the test driver
    /// passes `false` after installing its own.
    /// `log_events` records every event delivered to the core in
    /// `Shared::event_log`, from the first one on.
    fn start(
        core: UiCore,
        platform_measurer: bool,
        log_events: bool,
        test_boundaries: bool,
    ) -> Result<Self, AluError> {
        // Per-monitor DPI awareness must be set before any window is
        // created. It fails when awareness was already set (by a manifest,
        // or an earlier session in this process) — fine.
        // SAFETY: process-level flag, no pointers involved.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }

        // Common Controls 6.0 for every control this thread creates.
        let styles = VisualStyles::activate().map_err(AluError::Backend)?;

        // SAFETY: NULL module name = handle of the current executable.
        let module = unsafe { GetModuleHandleW(None) }
            .map_err(|e| AluError::Backend(format!("GetModuleHandleW failed: {e}")))?;
        let hinstance = HINSTANCE::from(module);
        register_classes(hinstance)?;

        let face = ui_font_face();
        // SAFETY: plain query.
        let measure_dpi = Rc::new(Cell::new(unsafe { GetDpiForSystem() }.max(1)));
        // The body font the core measures unsized text with; widgets start
        // with it so measured and drawn text agree. With the platform
        // measurer the metrics come from the system font and real controls;
        // a driver with its own measurer keeps the core's defaults so its
        // frames match `HeadlessUi`.
        let body_size = if platform_measurer {
            core.set_measurer(Win32Measurer::new(face, measure_dpi.clone())?);
            let metrics = Win32Metrics::measure(hinstance, &face, measure_dpi.get());
            let body = metrics.body_font().size;
            core.set_metrics(metrics);
            body
        } else {
            DefaultMetrics.body_font().size
        };
        core.set_capabilities(capabilities());

        let shared = Rc::new(Shared {
            core: core.clone(),
            hinstance,
            state: RefCell::new(State {
                shell: state::ShellState {
                    windows: HashMap::new(),
                    window_ids: HashMap::new(),
                    timers: HashMap::new(),
                    timer_hwnd: HWND::default(),
                    broadcast_hwnd: HWND::default(),
                    notes: Vec::new(),
                    closed_windows: Default::default(),
                },
                content: state::ContentState {
                    widgets: HashMap::new(),
                    widget_ids: HashMap::new(),
                    modals: Default::default(),
                    skipped: SkippedWidgets::default(),
                    pending_frames: Vec::new(),
                    backdrops: HashMap::new(),
                    reveal: Vec::new(),
                    lifted: Default::default(),
                    cuts: Default::default(),
                    top_order: Default::default(),
                    restack: Default::default(),
                    stack_passes: 0,
                    brushes: Default::default(),
                    shadowed: HashMap::new(),
                    snapshots: Default::default(),
                    cell_fills: HashMap::new(),
                },
                fonts: fonts::FontCache::default(),
                face,
                // SAFETY: plain GDI object creation; owned by the state.
                light_face_brush: unsafe { CreateSolidBrush(colorref(palette::LIGHT_FACE)) },
                // SAFETY: as above.
                dark_face_brush: unsafe { CreateSolidBrush(colorref(palette::DARK_FACE)) },
                dark_control_brush: unsafe { CreateSolidBrush(colorref(palette::DARK_CONTROL)) },
            }),
            suppress: Cell::new(0),
            cut: Default::default(),
            printing: Cell::new(false),
            dispatching: Cell::new(false),
            leaving: Cell::new(0),
            pending: RefCell::new(VecDeque::new()),
            pending_show: RefCell::new(Vec::new()),
            quit: Cell::new(false),
            timers_held: Cell::new(false),
            panic: RefCell::new(None),
            error: RefCell::new(None),
            wic: RefCell::new(None),
            images: RefCell::new(HashMap::new()),
            d2d: RefCell::new(None),
            transactions: RefCell::new(Default::default()),
            measure_dpi,
            event_log: RefCell::new(log_events.then(Vec::new)),
            focus_request: Cell::new(None),
            window_focus_requests: RefCell::new(Vec::new()),
            reported_focus: Cell::new(None),
            set_aside: Default::default(),
            unheard_press: Cell::new(None),
            focus_seen: Cell::new(None),
            ring_window: RefCell::new(None),
            list_focus: Cell::new(None),
            host_strips: Default::default(),
            curves: Default::default(),
            last_ring: Cell::new(None),
            pointer_press: Cell::new(false),
            body_size,
            acc_props: RefCell::new(None),
            com: RefCell::new(None),
            system_override: Cell::new(None),
            pending_dialogs: RefCell::new(VecDeque::new()),
            showing_dialog: Cell::new(false),
            dialog_responses: RefCell::new(None),
            menus: RefCell::new(Default::default()),
            drawn_menus: RefCell::new(Default::default()),
            context_responses: RefCell::new(None),
            bar_menu_responses: RefCell::new(None),
            alerts: RefCell::new(Default::default()),
            alert_responses: RefCell::new(None),
            environment: Cell::new(Default::default()),
            environment_override: Cell::new(None),
            appliance: Default::default(),
            tables: Default::default(),
            cell_grids: Default::default(),
        });
        // Where a scroll view shows its content, for the core's popover
        // and scroll-to-visible placement (`frames::Win32Geometry`).
        core.set_native_geometry(frames::Win32Geometry(Rc::downgrade(&shared)));
        let session = Session { shared, styles };

        // A message-only owner lets timers exist before window creation and
        // survive closing window 1 (or every visible window).
        // SAFETY: the class is registered; the Rc handed over is released
        // in WM_NCDESTROY.
        let timer_hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                ALU_WINDOW_CLASS,
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinstance),
                Some(Rc::into_raw(session.shared.clone()) as *const c_void),
            )
        }
        .map_err(|e| AluError::Backend(format!("timer window creation failed: {e}")))?;
        session.shared.state.borrow_mut().shell.timer_hwnd = timer_hwnd;
        // UiHandle posts from other threads wake the loop through it.
        lifecycle::install_waker(&session.shared, timer_hwnd);
        // Logoff and shutdown requests, even with no app window open.
        if let Some(hwnd) = lifecycle::create_broadcast_window(&session.shared) {
            session.shared.state.borrow_mut().shell.broadcast_hwnd = hwnd;
        }

        // A test driver's session stubs the clipboard and URLs (and answers
        // status menus) from the start: the initial batch can already
        // carry `SetClipboardText` or `OpenUrl` (from `App::on_start`).
        if test_boundaries {
            driver_kinds::arm(&session.shared);
        }

        // Initial batch; `pump` reveals the windows only after the whole
        // batch (including the first layout) has been applied.
        let shared = &session.shared;
        {
            let _dispatching = Dispatching::enter(shared);
            apply_batch(shared, shared.core.init())?;
        }
        pump(shared);
        environment::report_initial(shared);
        // Deliver what the batch queued meanwhile (a window created at
        // another monitor's DPI is rescaled while it applies).
        pump(shared);
        absorb_panic(shared);
        if let Some(err) = shared.error.borrow_mut().take() {
            return Err(err);
        }
        Ok(session)
    }

    /// Run the message loop until the core quits or something fails.
    fn run_loop(self) -> Result<(), AluError> {
        let mut msg = MSG::default();
        while !self.shared.quit.get() {
            if let Some(err) = self.shared.error.borrow_mut().take() {
                return Err(err);
            }
            // SAFETY: msg is valid for writes; None = messages for any
            // window on this thread.
            let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            match got.0 {
                0 => {
                    // WM_QUIT is always the host's (the backend never posts
                    // it): end the loop and hand it back untouched, exit
                    // code included, for the host's own loop.
                    // SAFETY: re-posts the host's quit request.
                    unsafe { PostQuitMessage(msg.wParam.0 as i32) };
                    break;
                }
                -1 => {
                    return Err(AluError::Backend(format!(
                        "GetMessageW failed: {}",
                        windows::core::Error::from_thread()
                    )))
                }
                _ => process_message(&self.shared, &msg),
            }
        }
        absorb_panic(&self.shared);
        match self.shared.error.borrow_mut().take() {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let shared = &self.shared;
        // Collect a panic nobody took (this session's, or one no session
        // owns, which would otherwise wait for the next session).
        absorb_panic(shared);
        // No more wake-ups for a window that is about to go.
        lifecycle::remove_waker(shared);
        close_open_windows(shared);
        release_leftovers(shared);
        let _ = &self.styles;
    }
}

/// Close every window the core still has open (a test driver dropped while
/// its app runs, or an error exit) through the core's own close path, as if
/// the user had closed each one: the window's reactive scope is disposed,
/// so its cleanups run and its effects stop, and the resulting batch
/// destroys its widgets through `destroy_widget`, which frees what they own
/// (Surface brushes, image bitmaps), then closes the window.
fn close_open_windows(shared: &Rc<Shared>) {
    if shared.dispatching.get() {
        return; // the core is mid-event; it must not be re-entered
    }
    let mut windows: Vec<WindowId> = shared
        .state
        .borrow()
        .shell
        .windows
        .keys()
        .map(|id| WindowId(*id))
        .collect();
    windows.sort();
    if windows.is_empty() {
        return;
    }
    // Native events raised while the batches apply are not delivered (the
    // session is ending), and nothing is shown.
    shared.quit.set(true);
    let _dispatching = Dispatching::enter(shared);
    // Each window on its own: an app cleanup that panics while one window
    // closes must neither unwind out of a destructor nor keep the other
    // windows' scopes (and their effects) alive.
    for window in windows {
        let closed = catch_unwind(AssertUnwindSafe(|| {
            let batch = shared
                .core
                .handle_event(Event::WindowCloseRequested { window });
            apply_batch(shared, batch)
        }));
        if matches!(closed, Ok(Err(_))) {
            break; // the native side is broken; release_leftovers cleans up
        }
    }
    let _ = shared.panic.take(); // anything caught in a procedure meanwhile
}

/// Release whatever the core's close path did not (the core had already
/// quit, a batch failed, or a cleanup panicked): GDI objects owned by
/// widgets, then every remaining top-level window, which takes its child
/// controls and their `Rc<Shared>` references with it.
fn release_leftovers(shared: &Rc<Shared>) {
    shared.quit.set(true);
    drawn_menu::close(shared, drawn_menu::End::Silent);
    notices::take_all_down(shared);
    // The Appliance kinds' native resources: web view controllers and the
    // WebView2 environment (COM, released before COM goes below), and the
    // tray icons, which would otherwise outlive the process in the
    // notification area until the pointer passes over them.
    web_view::release_all(shared);
    behind::release_all(shared);
    tray::remove_all(shared);
    // The session's COM interfaces (decoded images the core never
    // destroyed included: a vetoed close, a panicking cleanup), then the
    // COM initialization they were created under.
    shared.images.borrow_mut().clear();
    shared.acc_props.borrow_mut().take();
    shared.wic.borrow_mut().take();
    shared.com.borrow_mut().take();
    let (owned, hwnds) = {
        let mut st = shared.state.borrow_mut();
        let owned: Vec<HGDIOBJ> = st
            .content
            .widgets
            .values_mut()
            .flat_map(|w| {
                let brush = std::mem::take(&mut w.surface_brush);
                let bitmap = w
                    .image
                    .as_mut()
                    .map(|img| std::mem::take(&mut img.hbitmap))
                    .unwrap_or_default();
                [HGDIOBJ(brush.0), HGDIOBJ(bitmap.0)]
            })
            .filter(|h| !h.0.is_null())
            .collect();
        let hwnds: Vec<HWND> = st
            .shell
            .windows
            .values()
            .map(|w| w.hwnd)
            .chain([st.shell.timer_hwnd, st.shell.broadcast_hwnd])
            .filter(|h| !h.0.is_null())
            .collect();
        (owned, hwnds)
    };
    for hwnd in hwnds {
        // SAFETY: top-level (or message-only) windows owned by this
        // session, on this thread; destroying one destroys its children.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
    for object in owned {
        // SAFETY: GDI objects the widgets owned; the controls that used
        // them were destroyed above.
        unsafe {
            let _ = DeleteObject(object);
        }
    }
}

/// Deliver one queued message. Key messages first go through the
/// contract's keyboard dispatch (`keyboard.rs`: focused widget, key
/// equivalents, button roles). Keyboard navigation (Tab, Shift+Tab, arrow
/// keys within groups, mnemonics, Space on buttons) goes through
/// `IsDialogMessageW` for the top-level window that owns the target, so
/// containers behave like dialogs; everything else is translated and
/// dispatched as usual. Focus changes are reported afterwards. A panic caught in any window procedure becomes the
/// session's error and stops the loop.
fn process_message(shared: &Rc<Shared>, msg: &MSG) {
    // What a message from outside left behind (the focus going to another
    // app) came before this one.
    if !shared.pending.borrow().is_empty() {
        pump(shared);
        absorb_panic(shared);
    }
    let _delivering = drawn_menu::Delivering::enter();
    // R5-W1: the focus a pointer press moves is not revealed; any other
    // (a key, UI Automation) is, when it is reported (`focus.rs`).
    let _press = focus::PointerPress::enter(shared, focus::is_pointer_press(msg.message));
    // An open menu that the backend draws has the keyboard and the pointer.
    // Then a drawn menu bar in bar mode has the keyboard.
    if drawn_menu::filter(shared, msg) || drawn_menu_bar::filter(shared, msg) {
        pump(shared);
        absorb_panic(shared);
        return;
    }
    // The focus visual follows what was used last. Input a menu took above
    // was the menu's, and leaves the content's as it was.
    cues::follow(msg);
    let _key = cues::KeyPress::enter(msg);
    // An alert drawn inside its window is a dialog of its own, with no
    // modal loop: its keys go through the dialog manager here.
    if let Some(popup) = drawn_alert::popup_of(shared, msg) {
        use windows::Win32::UI::WindowsAndMessaging::{WM_KEYFIRST, WM_KEYLAST};
        if !((WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message)
            && drawn_alert::route_key(shared, popup, msg))
        {
            // SAFETY: msg came from GetMessageW/PeekMessageW on this thread.
            unsafe {
                let _ = TranslateMessage(msg);
                DispatchMessageW(msg);
            }
        }
        pump(shared);
        absorb_panic(shared);
        return;
    }
    let dialog = (!msg.hwnd.0.is_null())
        .then(|| {
            // SAFETY: plain window-manager query.
            let root = unsafe { GetAncestor(msg.hwnd, GA_ROOT) };
            let ours = shared
                .state
                .try_borrow()
                .is_ok_and(|st| st.shell.window_ids.contains_key(&util::key(root)));
            ours.then_some(root)
        })
        .flatten();
    let route = match dialog {
        Some(root) => keyboard::before_dispatch(shared, root, msg),
        None => keyboard::KeyRoute::Normal,
    };
    if route == keyboard::KeyRoute::ToInputMethod {
        // SAFETY: msg came from GetMessageW/PeekMessageW on this thread.
        unsafe {
            let _ = TranslateMessage(msg);
            DispatchMessageW(msg);
        }
    } else if route != keyboard::KeyRoute::Consumed
        && !dialog.is_some_and(|root| keyboard::tab(shared, root, msg))
    {
        // SAFETY: msg came from GetMessageW/PeekMessageW on this thread;
        // root is a live top-level window of this session.
        // Alt and a letter on a window with a menu bar, itself focused
        // (nothing inside it has the focus), is the bar's, not the dialog
        // manager's: it would swallow it, and the window would never see
        // the bar's key (`SC_KEYMENU`). A window with no bar keeps the
        // dialog manager's handling.
        let own_menu_key = dialog.is_some_and(|root| {
            msg.hwnd == root && msg.message == WM_SYSCHAR && chrome::has_menu_bar(root)
        });
        let handled = !own_menu_key
            && dialog.is_some_and(|root| unsafe { IsDialogMessageW(root, msg) }.as_bool());
        if !handled {
            // SAFETY: as above.
            unsafe {
                let _ = TranslateMessage(msg);
                DispatchMessageW(msg);
            }
        }
        if let (Some(root), keyboard::KeyRoute::ThenButtons(key, modifiers, modal)) =
            (dialog, route)
        {
            keyboard::after_dispatch(shared, root, key, modifiers, modal);
        }
    }
    // The core is idle again: report what the message changed (focus).
    pump(shared);
    absorb_panic(shared);
}

/// Turn a panic caught in a window procedure into the session's error and
/// stop the loop.
fn absorb_panic(shared: &Rc<Shared>) {
    if let Some(panic) = take_panic(shared) {
        let mut error = shared.error.borrow_mut();
        if error.is_none() {
            *error = Some(AluError::Backend(format!(
                "panic in a window procedure: {panic}"
            )));
        }
        shared.quit.set(true);
    }
}

/// Register the window classes. Idempotent within a process. None of them
/// redraws on resize (no `CS_HREDRAW`/`CS_VREDRAW`): children are moved
/// explicitly and repaint themselves, so a full-window invalidation on every
/// live-resize tick would only add flicker.
fn register_classes(hinstance: HINSTANCE) -> Result<(), AluError> {
    // SAFETY: IDC_ARROW is a stock cursor resource id.
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }
        .map_err(|e| AluError::Backend(format!("LoadCursorW failed: {e}")))?;
    // The `COLOR_* + 1` convention selects a system-color class background.
    let button_face = HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut c_void);
    let register = |name: PCWSTR,
                    wndproc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
                    background: HBRUSH|
     -> Result<(), AluError> {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            hCursor: cursor,
            hbrBackground: background,
            lpszClassName: name,
            ..Default::default()
        };
        // SAFETY: wc is fully initialized and outlives the call.
        if unsafe { RegisterClassW(&wc) } == 0 {
            // SAFETY: reads the calling thread's last-error slot.
            if unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
                return Err(AluError::Backend(format!(
                    "RegisterClassW failed: {}",
                    windows::core::Error::from_thread()
                )));
            }
        }
        Ok(())
    };
    register(ALU_WINDOW_CLASS, window_proc, button_face)?;
    register(ALU_SCROLL_CLASS, scroll_proc, button_face)?;
    register(ALU_GROUP_CLASS, group_proc, button_face)?;
    // Surfaces paint their whole client area in WM_PAINT and skip erasing.
    register(ALU_SURFACE_CLASS, surface_proc, HBRUSH::default())?;
    register(
        chrome::CAPTION_CLASS,
        chrome::caption_proc,
        HBRUSH::default(),
    )?;
    register(
        overlay_scroll::INDICATOR_CLASS,
        overlay_scroll::indicator_proc,
        HBRUSH::default(),
    )?;
    register(
        ring_window::RING_CLASS,
        ring_window::ring_proc,
        HBRUSH::default(),
    )?;
    // The bar paints its whole client area in WM_PAINT and skips erasing.
    register(
        command_bar::BAR_CLASS,
        command_bar::bar_proc,
        HBRUSH::default(),
    )?;
    // Layered: its content is given to it, never painted.
    register(
        drawn_menu::MENU_CLASS,
        drawn_menu::menu_proc,
        HBRUSH::default(),
    )?;
    // Paints its whole client area in WM_PAINT and skips erasing.
    register(
        drawn_menu_bar::STRIP_CLASS,
        drawn_menu_bar::strip_proc,
        HBRUSH::default(),
    )?;
    // The table and its body paint everything from a back buffer.
    for (name, proc) in table::classes() {
        register(name, proc, HBRUSH::default())?;
    }
    // The cell grid paints everything from its buffers (`cell_grid/`).
    let (name, proc) = cell_grid::class();
    register(name, proc, HBRUSH::default())?;
    Ok(())
}
