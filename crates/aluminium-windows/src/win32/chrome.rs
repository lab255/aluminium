//! Window chrome: the custom title bar of `WindowStyle::FullSizeContent`
//! windows, and the window insets they report.
//!
//! A `FullSizeContent` window's content runs to the window's top edge,
//! under a title band, as WinUI's `ExtendsContentIntoTitleBar` does:
//!
//! * **Frame.** `WM_NCCALCSIZE` keeps the default frame on the left, right
//!   and bottom (the resize borders) but gives the caption to the client
//!   area: the client's top is the window's top. A maximised window hangs
//!   its frame off the monitor, so its client starts that far down.
//! * **Caption buttons.** The window draws Fluent's minimise, maximise
//!   (restore) and close buttons itself: 46 × 32 epx at the trailing edge,
//!   Segoe Fluent Icons glyphs (Segoe MDL2 Assets before Windows 11), a
//!   subtle fill on hover and press, and the close button's red. They are
//!   hit-tested as `HTMINBUTTON`, `HTMAXBUTTON` and `HTCLOSE`, so Windows
//!   11's snap-layout flyout opens over the maximise button, and act on
//!   release with the matching `WM_SYSCOMMAND`. They live in a caption
//!   window, a child kept above the content (re-raised after every
//!   batch), so content the app places in the band never covers them.
//!   The frame is *not*
//!   extended over the band for the DWM to draw its buttons: GDI paints
//!   with alpha 0, which the compositor would add to its frame, washing
//!   out (in light mode, whiting out) whatever the app places in the band
//!   and the title itself. The band is the window's background, with the
//!   title drawn at its leading edge.
//! * **Hit testing.** Over the band, `WM_NCHITTEST` answers `HTCAPTION`
//!   (drag, double-click to maximise, the system menu on a right click)
//!   and, along the top edge of a restored window, the top resize borders.
//!   Widgets placed in the band get the hit first, as child windows do;
//!   a widget that passes hits through (`HTTRANSPARENT`: a label, an inert
//!   surface) leaves the band draggable beneath it. That is how the title
//!   bar hosts content.
//! * **Insets.** The band's height (`top`) and the caption buttons' width
//!   (`trailing`) are reported with `WindowInsetsChanged` after creation
//!   and whenever they change (maximise and restore, a DPI change), never
//!   while unchanged. `leading` is zero: the title is drawn behind the
//!   content, as AppKit's transparent title bar draws it.
//!
//! The subtitle (`SetWindowSubtitle`) is drawn after the title in a custom
//! band. A standard title bar shows the title only: its text is the
//! window's text, which stays the app's title.
//!
//! A window with a menu bar keeps the standard title bar (the menu bar
//! lives in the non-client area under the caption), as `Plain` does, and
//! reports no insets. `Unified` is the platform's default title bar.

use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::protocol::{Event, WindowId, WindowInsets, WindowStyle};

use super::dispatch::dispatch_event;
use super::state::{Shared, State};
use super::util::{colorref, key, wide};

use aluminium_core::protocol::Rgba;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontIndirectW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    InvalidateRect, SelectObject, SetBkMode, SetTextColor, SetWindowOrgEx, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HDC, PAINTSTRUCT,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetSystemMetricsForDpi, SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, TrackMouseEvent, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetMenu, GetParent, GetWindowRect, IsZoomed, SendMessageW,
    SetWindowPos, ShowWindow, HTCAPTION, HTCLIENT, HTCLOSE, HTMAXBUTTON, HTMINBUTTON, HTTOP,
    HTTOPLEFT, HTTOPRIGHT, HWND_TOP, NCCALCSIZE_PARAMS, NONCLIENTMETRICSW, SC_CLOSE, SC_MAXIMIZE,
    SC_MINIMIZE, SC_RESTORE, SM_CXPADDEDBORDER, SM_CYCAPTION, SM_CYSIZEFRAME,
    SPI_GETNONCLIENTMETRICS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
    WINDOW_EX_STYLE as EX_STYLE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_ERASEBKGND,
    WM_NCCALCSIZE, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP,
    WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_PAINT, WM_PRINTCLIENT, WM_SYSCOMMAND, WS_CHILD,
    WS_CLIPSIBLINGS,
};

/// The title's leading padding in the band, in logical points (WinUI's
/// title bar puts its title 16 epx from the leading edge when it shows no
/// icon).
const TITLE_PADDING_PT: f32 = 16.0;

/// A caption button's width and the band's least height, in logical
/// points (WinUI's title bar: 46 × 32 epx buttons).
const BUTTON_WIDTH_PT: f32 = 46.0;
const BAND_MIN_PT: f32 = 32.0;

/// The caption buttons' glyph size, in logical points.
const GLYPH_PT: f32 = 10.0;

/// The caption buttons, leading to trailing, as their hit-test codes.
const BUTTONS: [u32; 3] = [HTMINBUTTON, HTMAXBUTTON, HTCLOSE];

/// The caption buttons window `hwnd` shows, in order, from its style as
/// Windows reads it for its own caption: with neither a minimise nor a
/// maximise box only Close, else all three.
fn shown_buttons(hwnd: HWND) -> &'static [u32] {
    // SAFETY: plain query on a live window.
    let style = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWL_STYLE,
        )
    } as u32;
    let boxes = windows::Win32::UI::WindowsAndMessaging::WS_MINIMIZEBOX.0
        | windows::Win32::UI::WindowsAndMessaging::WS_MAXIMIZEBOX.0;
    if style & boxes == 0 {
        &BUTTONS[2..]
    } else {
        &BUTTONS
    }
}

/// Whether caption button `hit` of window `hwnd` acts (`CreateWindow`'s
/// `controls`): a shown button that is off is drawn disabled and inert,
/// as Windows draws its own.
fn button_enabled(hwnd: HWND, hit: u32) -> bool {
    use windows::Win32::UI::WindowsAndMessaging as wm;
    // SAFETY: plain queries on a live window and its own system menu.
    unsafe {
        let style = wm::GetWindowLongPtrW(hwnd, wm::GWL_STYLE) as u32;
        match hit {
            HTMINBUTTON => style & wm::WS_MINIMIZEBOX.0 != 0,
            HTMAXBUTTON => style & wm::WS_MAXIMIZEBOX.0 != 0,
            _ => {
                let menu = wm::GetSystemMenu(hwnd, false);
                let state = wm::GetMenuState(menu, SC_CLOSE, wm::MF_BYCOMMAND);
                state == u32::MAX || state & wm::MF_GRAYED.0 == 0
            }
        }
    }
}

/// Whether the window `hwnd` (style `style`) draws its own title band:
/// `FullSizeContent` without a menu bar, native or drawn.
fn custom(style: WindowStyle, hwnd: HWND) -> bool {
    style == WindowStyle::FullSizeContent && !has_menu_bar(hwnd)
}

/// Whether top-level `hwnd` has a menu bar: an `HMENU`, or a drawn one's
/// strip (`drawn_menu_bar.rs`).
pub(super) fn has_menu_bar(hwnd: HWND) -> bool {
    // SAFETY: plain query on a live window.
    !unsafe { GetMenu(hwnd) }.0.is_null() || super::drawn_menu_bar::has_strip(hwnd)
}

/// The style of the window `hwnd`, if it is one of this session's.
fn style_of(st: &State, hwnd: HWND) -> Option<(WindowId, WindowStyle, u32)> {
    let id = *st.shell.window_ids.get(&key(hwnd))?;
    let w = st.shell.windows.get(&id.0)?;
    Some((id, w.style, w.dpi))
}

/// Whether `hwnd` is a window of this session with a custom title band.
pub(super) fn has_custom_title_bar(st: &State, hwnd: HWND) -> bool {
    style_of(st, hwnd).is_some_and(|(_, style, _)| custom(style, hwnd))
}

/// `AdjustWindowRectExForDpi` for a top-level window of `style`: the outer
/// rectangle for a content rectangle. A custom title band is part of the
/// content, so such a window adds no caption or top frame.
pub(super) fn adjust_window_rect(
    rect: &mut RECT,
    style: WindowStyle,
    has_menu: bool,
    window_style: WINDOW_STYLE,
    ex_style: WINDOW_EX_STYLE,
    dpi: u32,
) {
    let top = rect.top;
    // SAFETY: rect is valid for reads and writes.
    unsafe {
        let _ = AdjustWindowRectExForDpi(rect, window_style, has_menu, ex_style, dpi);
    }
    if style == WindowStyle::FullSizeContent && !has_menu {
        rect.top = top;
    }
}

/// The resize frame a window's edge has at `dpi`, in pixels (the sizing
/// border plus the padded border Windows adds since Vista).
fn frame_px(dpi: u32) -> i32 {
    // SAFETY: plain metric queries.
    unsafe {
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

/// The title band's height in client pixels: a standard caption, plus the
/// top frame on a restored window (whose client starts at the window's
/// top edge, so the band covers where the top border and the caption
/// were). A maximised window's client already starts below its frame.
pub(super) fn band_height_px(hwnd: HWND, dpi: u32) -> i32 {
    band_px(hwnd, dpi)
}

fn band_px(hwnd: HWND, dpi: u32) -> i32 {
    // SAFETY: plain metric query.
    let caption = unsafe { GetSystemMetricsForDpi(SM_CYCAPTION, dpi) };
    // SAFETY: plain query on a live window.
    let maximised = unsafe { IsZoomed(hwnd) }.as_bool();
    let band = if maximised {
        caption
    } else {
        caption + frame_px(dpi)
    };
    band.max((BAND_MIN_PT * dpi.max(1) as f32 / 96.0).round() as i32)
}

/// The caption buttons' rectangle in client pixels: three buttons at the
/// trailing edge, as tall as the band.
fn buttons(hwnd: HWND, dpi: u32) -> RECT {
    let mut client = RECT::default();
    // SAFETY: plain query on a live window.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client);
    }
    let width = button_width(dpi);
    RECT {
        left: client.right - shown_buttons(hwnd).len() as i32 * width,
        top: 0,
        right: client.right,
        bottom: band_px(hwnd, dpi),
    }
}

fn button_width(dpi: u32) -> i32 {
    (BUTTON_WIDTH_PT * dpi.max(1) as f32 / 96.0).round() as i32
}

/// The rectangle of caption button `hit` (`HTMINBUTTON`, `HTMAXBUTTON`,
/// `HTCLOSE`) in client pixels.
pub(super) fn button_rect(hwnd: HWND, dpi: u32, hit: u32) -> RECT {
    let all = buttons(hwnd, dpi);
    let Some(i) = shown_buttons(hwnd).iter().position(|&b| b == hit) else {
        return RECT::default();
    };
    let i = i as i32;
    let width = button_width(dpi);
    RECT {
        left: all.left + i * width,
        right: all.left + (i + 1) * width,
        ..all
    }
}

/// The caption button at client point `(x, y)`, if any.
fn button_at(hwnd: HWND, dpi: u32, x: i32, y: i32) -> Option<u32> {
    shown_buttons(hwnd).iter().copied().find(|&hit| {
        let r = button_rect(hwnd, dpi, hit);
        x >= r.left && x < r.right && y >= r.top && y < r.bottom
    })
}

/// The insets of window `window` as last reported (zero for a window
/// without a custom title band).
pub(super) fn insets(shared: &Shared, window: WindowId) -> WindowInsets {
    shared
        .state
        .borrow()
        .shell
        .windows
        .get(&window.0)
        .and_then(|w| w.insets)
        .unwrap_or(WindowInsets::ZERO)
}

/// The insets window `hwnd` has now, in logical points.
fn measure(hwnd: HWND, style: WindowStyle, dpi: u32) -> WindowInsets {
    if !custom(style, hwnd) {
        return WindowInsets::ZERO;
    }
    let scale = dpi.max(1) as f32 / 96.0;
    let mut client = RECT::default();
    // SAFETY: plain query on a live window.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client);
    }
    let buttons = buttons(hwnd, dpi);
    WindowInsets::new(
        band_px(hwnd, dpi) as f32 / scale,
        0.0,
        (client.right - buttons.left).max(0) as f32 / scale,
    )
}

/// Keep the frame unextended (see the module docs on the caption buttons),
/// and report the window's insets if they changed. Called after creation,
/// on activation, on a resize and on a DPI change.
/// Log a refused request once, and keep it for the test driver.
pub(super) fn note(shared: &Shared, reason: &str) {
    let mut st = shared.state.borrow_mut();
    if !st.shell.notes.iter().any(|n| n == reason) {
        eprintln!("aluminium: {reason}");
        st.shell.notes.push(reason.to_owned());
    }
}

pub(super) fn refresh(shared: &Rc<Shared>, hwnd: HWND) {
    let Some((id, style, dpi)) = style_of(&shared.state.borrow(), hwnd) else {
        return;
    };
    if style != WindowStyle::FullSizeContent {
        return;
    }
    if has_menu_bar(hwnd) {
        note(
            shared,
            "win32: FullSizeContent is refused for a window with a menu bar (the bar lives \
             under the standard caption); it keeps the standard title bar and reports no insets",
        );
    }
    place_caption(shared, id, hwnd, dpi, custom(style, hwnd));
    let margins = MARGINS::default();
    // SAFETY: plain DWM call on a live top-level window.
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
    let mut insets = measure(hwnd, style, dpi);
    if custom(style, hwnd) {
        // A command bar lies under the band, over the content.
        insets.top += super::command_bar::inset_pt(&shared.state.borrow(), id);
    }
    let changed = {
        let mut st = shared.state.borrow_mut();
        st.shell
            .windows
            .get_mut(&id.0)
            .is_some_and(|w| w.insets.replace(insets) != Some(insets))
    };
    if changed {
        // The band and the caption buttons move with the insets.
        // SAFETY: plain invalidation of a live window.
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, true);
        }
        dispatch_event(shared, Event::WindowInsetsChanged { window: id, insets });
    }
}

/// The window procedure's chrome messages for a custom title band; `None`
/// for anything it leaves to the rest of the procedure.
pub(super) fn handle(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let dpi = {
        let st = shared.state.borrow();
        let (_, style, dpi) = style_of(&st, hwnd)?;
        if !custom(style, hwnd) {
            return None;
        }
        dpi
    };
    match msg {
        WM_NCMOUSEMOVE | WM_NCMOUSELEAVE | WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK
        | WM_NCLBUTTONUP => button_message(shared, hwnd, hwnd, dpi, msg, wparam, lparam),
        WM_NCCALCSIZE if wparam.0 != 0 => {
            // SAFETY: for WM_NCCALCSIZE with wParam TRUE, lParam points at
            // a mutable NCCALCSIZE_PARAMS; the default procedure fills in
            // the standard client rectangle, whose top is then restored.
            unsafe {
                let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
                let top = (*params).rgrc[0].top;
                DefWindowProcW(hwnd, msg, wparam, lparam);
                (*params).rgrc[0].top = if IsZoomed(hwnd).as_bool() {
                    top + frame_px(dpi)
                } else {
                    top
                };
            }
            Some(LRESULT(0))
        }
        WM_NCHITTEST => {
            // SAFETY: the default hit test: side and bottom borders,
            // and HTCLIENT over the whole client, band included.
            let hit = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            if hit.0 as u32 != HTCLIENT {
                return Some(hit);
            }
            Some(LRESULT(hit_test(hwnd, dpi, lparam) as isize))
        }
        WM_ACTIVATE => {
            refresh(shared, hwnd);
            // The title and the caption glyphs dim when the window is
            // inactive.
            invalidate_band(hwnd, dpi);
            let caption = shared
                .state
                .borrow()
                .shell
                .window_ids
                .get(&key(hwnd))
                .and_then(|id| {
                    shared
                        .state
                        .borrow()
                        .shell
                        .windows
                        .get(&id.0)
                        .map(|w| w.caption)
                })
                .unwrap_or_default();
            if !caption.0.is_null() {
                // SAFETY: plain invalidation of a live child window.
                unsafe {
                    let _ = InvalidateRect(Some(caption), None, false);
                }
            }
            None
        }
        _ => None,
    }
}

/// The caption buttons' mouse messages, for top-level window `top`,
/// arriving at `tracked` (the caption window, or `top` itself): hover,
/// press, and the system command on release. The default procedure would
/// draw classic buttons over them.
fn button_message(
    shared: &Shared,
    top: HWND,
    tracked: HWND,
    dpi: u32,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let on_button = BUTTONS.contains(&(wparam.0 as u32));
    match msg {
        WM_NCMOUSEMOVE => {
            let hover = on_button.then_some(wparam.0 as u32);
            set_button_state(shared, top, dpi, |b| b.hover = hover);
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE | TME_NONCLIENT,
                hwndTrack: tracked,
                dwHoverTime: 0,
            };
            // SAFETY: track is a valid, sized TRACKMOUSEEVENT.
            unsafe {
                let _ = TrackMouseEvent(&mut track);
            }
            on_button.then_some(LRESULT(0))
        }
        WM_NCMOUSELEAVE => {
            set_button_state(shared, top, dpi, |b| *b = CaptionButtons::default());
            None
        }
        WM_NCLBUTTONDOWN if on_button => {
            set_button_state(shared, top, dpi, |b| b.pressed = Some(wparam.0 as u32));
            Some(LRESULT(0))
        }
        WM_NCLBUTTONDBLCLK if on_button => Some(LRESULT(0)),
        WM_NCLBUTTONUP if on_button => {
            let hit = wparam.0 as u32;
            let pressed = button_state(shared, top).pressed;
            set_button_state(shared, top, dpi, |b| b.pressed = None);
            if pressed == Some(hit) && button_enabled(top, hit) {
                // SAFETY: plain query on a live window.
                let maximised = unsafe { IsZoomed(top) }.as_bool();
                let command = match hit {
                    HTMINBUTTON => SC_MINIMIZE,
                    HTMAXBUTTON if maximised => SC_RESTORE,
                    HTMAXBUTTON => SC_MAXIMIZE,
                    _ => SC_CLOSE,
                };
                // SAFETY: a system command to a live window of this thread.
                unsafe {
                    SendMessageW(
                        top,
                        WM_SYSCOMMAND,
                        Some(WPARAM(command as usize)),
                        Some(lparam),
                    );
                }
            }
            Some(LRESULT(0))
        }
        _ => None,
    }
}

/// The caption window's class: a child at the band's trailing edge, kept
/// above the content, that shows the caption buttons. Content the app
/// places in the band would otherwise cover buttons the window paints
/// itself. It answers `WM_NCHITTEST` with the buttons' codes (so Windows
/// 11's snap flyout opens over maximise, as for Windows Terminal's drag
/// bar) and handles their mouse messages for its top-level window.
pub(super) const CAPTION_CLASS: PCWSTR = w!("AluminiumCaption");

/// Window procedure for the caption window.
pub(super) unsafe extern "system" fn caption_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the caption class.
    unsafe { super::procs::class_proc(hwnd, msg, wparam, lparam, caption_message) }
}

fn caption_message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    // SAFETY: plain query on a live child window.
    let top = unsafe { GetParent(hwnd) }.ok()?;
    let (dpi, palette, state) = {
        let st = shared.state.borrow();
        let (id, _, dpi) = style_of(&st, top)?;
        let w = st.shell.windows.get(&id.0)?;
        (dpi, w.palette, w.caption_buttons)
    };
    match msg {
        WM_NCHITTEST => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut origin = windows::Win32::Foundation::POINT::default();
            // SAFETY: plain coordinate query.
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::ClientToScreen(top, &mut origin);
            }
            let hit = button_at(top, dpi, x - origin.x, y - origin.y).unwrap_or(HTCAPTION);
            Some(LRESULT(hit as isize))
        }
        WM_NCMOUSEMOVE | WM_NCMOUSELEAVE | WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK
        | WM_NCLBUTTONUP => button_message(shared, top, hwnd, dpi, msg, wparam, lparam),
        WM_ERASEBKGND => Some(LRESULT(1)),
        // A print (PrintWindow, a capture) draws what WM_PAINT draws.
        WM_PRINTCLIENT => {
            // SAFETY: plain query.
            let active = unsafe { GetActiveWindow() } == top;
            let glyph = super::palette::title_text_color(palette, active);
            let all = caption_rect(top, dpi);
            let hdc = HDC(wparam.0 as *mut c_void);
            // SAFETY: the caller's DC for this message; its origin is
            // restored before returning.
            unsafe {
                let mut old = windows::Win32::Foundation::POINT::default();
                let _ = SetWindowOrgEx(hdc, all.left, all.top, Some(&mut old));
                paint_buttons(top, hdc, dpi, palette, state, glyph);
                let _ = SetWindowOrgEx(hdc, old.x, old.y, None);
            }
            Some(LRESULT(0))
        }
        WM_PAINT => {
            // SAFETY: plain query.
            let active = unsafe { GetActiveWindow() } == top;
            let glyph = super::palette::title_text_color(palette, active);
            let all = caption_rect(top, dpi);
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: this is the window's WM_PAINT; the DC is released by
            // EndPaint. The origin shift maps the top-level's client
            // coordinates the buttons are laid out in onto this window.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                let _ = SetWindowOrgEx(hdc, all.left, all.top, None);
                paint_buttons(top, hdc, dpi, palette, state, glyph);
                let _ = EndPaint(hwnd, &ps);
            }
            Some(LRESULT(0))
        }
        _ => None,
    }
}

/// The caption window's rectangle in client pixels: the buttons, less
/// the top resize strip of a restored window, which stays the top-level
/// window's (`HTTOP`), so a press there resizes rather than closes.
fn caption_rect(hwnd: HWND, dpi: u32) -> RECT {
    let mut r = buttons(hwnd, dpi);
    // SAFETY: plain query on a live window.
    if !unsafe { IsZoomed(hwnd) }.as_bool() {
        r.top += frame_px(dpi);
    }
    r
}

/// Create, place or hide window `hwnd`'s caption window to match its band.
fn place_caption(shared: &Rc<Shared>, id: WindowId, hwnd: HWND, dpi: u32, custom: bool) {
    let existing = shared
        .state
        .borrow()
        .shell
        .windows
        .get(&id.0)
        .map_or(HWND::default(), |w| w.caption);
    if !custom {
        if !existing.0.is_null() {
            // SAFETY: a live child window of this thread.
            unsafe {
                let _ = ShowWindow(existing, SW_HIDE);
            }
        }
        return;
    }
    let r = caption_rect(hwnd, dpi);
    let caption = if existing.0.is_null() {
        let raw = Rc::into_raw(shared.clone());
        // SAFETY: a child of a live window; `raw` is released by the
        // window's WM_NCDESTROY (`procs::handle_lifecycle`), or below if
        // creation fails.
        let created = unsafe {
            let module = GetModuleHandleW(None).unwrap_or_default();
            CreateWindowExW(
                EX_STYLE(0),
                CAPTION_CLASS,
                PCWSTR::null(),
                WS_CHILD | WS_CLIPSIBLINGS,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                Some(hwnd),
                None,
                Some(module.into()),
                Some(raw as *const c_void),
            )
        };
        match created {
            Ok(caption) => {
                if let Some(w) = shared.state.borrow_mut().shell.windows.get_mut(&id.0) {
                    w.caption = caption;
                }
                caption
            }
            Err(_) => {
                // SAFETY: the window that would own it was never created.
                unsafe { drop(Rc::from_raw(raw)) };
                return;
            }
        }
    } else {
        existing
    };
    // SAFETY: a live child window of this thread.
    unsafe {
        let _ = SetWindowPos(
            caption,
            Some(HWND_TOP),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(Some(caption), None, false);
    }
}

/// Keep every caption window above its window's content, after a batch
/// placed widgets.
pub(super) fn raise_captions(shared: &Shared) {
    let captions: Vec<HWND> = shared
        .state
        .borrow()
        .shell
        .windows
        .values()
        .map(|w| w.caption)
        .filter(|c| !c.0.is_null())
        .collect();
    for caption in captions {
        // SAFETY: live child windows of this thread.
        unsafe {
            let _ = SetWindowPos(
                caption,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

/// The hit test of a client point (screen coordinates in `lparam`) of a
/// window with a custom band: the top resize border along a restored
/// window's top edge, the caption over the band, else the client.
fn hit_test(hwnd: HWND, dpi: u32, lparam: LPARAM) -> u32 {
    let x = (lparam.0 & 0xFFFF) as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    let mut window = RECT::default();
    // SAFETY: plain queries on a live window.
    let maximised = unsafe {
        let _ = GetWindowRect(hwnd, &mut window);
        IsZoomed(hwnd).as_bool()
    };
    let mut origin = windows::Win32::Foundation::POINT::default();
    // SAFETY: plain coordinate query.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut origin);
    }
    let local_y = y - origin.y;
    let frame = frame_px(dpi);
    // SAFETY: plain query on a live window.
    let sizable = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWL_STYLE,
        )
    } as u32
        & windows::Win32::UI::WindowsAndMessaging::WS_THICKFRAME.0
        != 0;
    // A window of fixed size has no top border to drag: it is the band.
    if !maximised && sizable && local_y < frame {
        // Corners as wide as the side borders are thick.
        if x < window.left + 2 * frame {
            return HTTOPLEFT;
        }
        if x >= window.right - 2 * frame {
            return HTTOPRIGHT;
        }
        return HTTOP;
    }
    if let Some(hit) = button_at(hwnd, dpi, x - origin.x, local_y) {
        return hit;
    }
    if local_y < band_px(hwnd, dpi) {
        return HTCAPTION;
    }
    HTCLIENT
}

fn invalidate_band(hwnd: HWND, dpi: u32) {
    let mut client = RECT::default();
    // SAFETY: plain calls on a live window.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client);
        client.bottom = client.top + band_px(hwnd, dpi);
        let _ = InvalidateRect(Some(hwnd), Some(&client), true);
    }
}

/// The caption buttons' hover and press, per window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct CaptionButtons {
    pub(super) hover: Option<u32>,
    pub(super) pressed: Option<u32>,
}

fn button_state(shared: &Shared, hwnd: HWND) -> CaptionButtons {
    let st = shared.state.borrow();
    st.shell
        .window_ids
        .get(&key(hwnd))
        .and_then(|id| st.shell.windows.get(&id.0))
        .map(|w| w.caption_buttons)
        .unwrap_or_default()
}

/// Change the caption buttons' state, repainting them if it changed.
fn set_button_state(
    shared: &Shared,
    hwnd: HWND,
    dpi: u32,
    change: impl FnOnce(&mut CaptionButtons),
) {
    let changed = {
        let mut st = shared.state.borrow_mut();
        let id = st.shell.window_ids.get(&key(hwnd)).copied();
        id.and_then(|id| st.shell.windows.get_mut(&id.0))
            .is_some_and(|w| {
                let before = w.caption_buttons;
                change(&mut w.caption_buttons);
                w.caption_buttons != before
            })
    };
    if changed {
        let rect = buttons(hwnd, dpi);
        let caption = {
            let st = shared.state.borrow();
            st.shell
                .window_ids
                .get(&key(hwnd))
                .and_then(|id| st.shell.windows.get(&id.0))
                .map_or(HWND::default(), |w| w.caption)
        };
        // SAFETY: plain invalidation of live windows.
        unsafe {
            let _ = InvalidateRect(Some(hwnd), Some(&rect), true);
            if !caption.0.is_null() {
                let _ = InvalidateRect(Some(caption), None, false);
            }
        }
    }
}

/// A caption button's fill and glyph colour in `palette`, over `face`.
fn button_colors(
    palette: super::palette::Palette,
    face: Rgba,
    hit: u32,
    state: CaptionButtons,
    glyph: Rgba,
) -> (Rgba, Rgba) {
    use super::palette::composite;
    let pressed = state.pressed == Some(hit) && state.hover == Some(hit);
    let hover = state.hover == Some(hit);
    if hit == HTCLOSE && (pressed || hover) {
        // WinUI's close button: #C42B1C, 90% while pressed, white glyph.
        let red = Rgba::rgb(196, 43, 28);
        let fill = if pressed {
            composite(Rgba::new(196, 43, 28, 230), face)
        } else {
            red
        };
        return (fill, Rgba::rgb(255, 255, 255));
    }
    // WinUI's subtle fills: secondary on hover, tertiary while pressed.
    let tint = |a: u8| {
        if palette.is_dark() {
            Rgba::new(255, 255, 255, a)
        } else {
            Rgba::new(0, 0, 0, a)
        }
    };
    let fill = match (pressed, hover) {
        (true, _) => composite(tint(if palette.is_dark() { 10 } else { 6 }), face),
        (false, true) => composite(tint(if palette.is_dark() { 15 } else { 9 }), face),
        _ => face,
    };
    (fill, glyph)
}

/// The icon font for the caption glyphs: Segoe Fluent Icons, else Segoe
/// MDL2 Assets.
fn glyph_face() -> [u16; 32] {
    let fluent = super::text::face_buffer("Segoe Fluent Icons");
    if super::text::face_installed(&fluent) {
        fluent
    } else {
        super::text::face_buffer("Segoe MDL2 Assets")
    }
}

/// Paint the three caption buttons.
fn paint_buttons(
    hwnd: HWND,
    hdc: HDC,
    dpi: u32,
    palette: super::palette::Palette,
    state: CaptionButtons,
    glyph: Rgba,
) {
    let face = palette.face();
    // SAFETY: plain query on a live window.
    let maximised = unsafe { IsZoomed(hwnd) }.as_bool();
    let font = super::text::create_font(&glyph_face(), GLYPH_PT, 400, dpi);
    // SAFETY: GDI calls on the caller's DC; every object created here is
    // deleted before returning, the font after it is deselected.
    unsafe {
        let old = (!font.0.is_null()).then(|| SelectObject(hdc, font.into()));
        SetBkMode(hdc, TRANSPARENT);
        for &hit in shown_buttons(hwnd) {
            let mut rect = button_rect(hwnd, dpi, hit);
            let (fill, color) = if button_enabled(hwnd, hit) {
                button_colors(palette, face, hit, state, glyph)
            } else {
                // Disabled: no hover or press, the glyph at WinUI's
                // disabled opacity.
                let faded = Rgba::new(glyph.r, glyph.g, glyph.b, 92);
                (face, super::palette::composite(faded, face))
            };
            let brush = CreateSolidBrush(colorref(fill));
            FillRect(hdc, &rect, brush);
            let _ = DeleteObject(brush.into());
            let symbol: u16 = match hit {
                HTMINBUTTON => 0xE921,
                HTMAXBUTTON if maximised => 0xE923,
                HTMAXBUTTON => 0xE922,
                _ => 0xE8BB,
            };
            SetTextColor(hdc, colorref(color));
            let mut text = [symbol];
            DrawTextW(
                hdc,
                &mut text,
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
        if let Some(old) = old {
            SelectObject(hdc, old);
        }
        if !font.0.is_null() {
            let _ = DeleteObject(font.into());
        }
    }
}

/// After the window's background is erased: the caption buttons and the
/// title at the band's leading edge. Nothing for a window without a
/// custom band.
pub(super) fn paint_band(shared: &Shared, hwnd: HWND, hdc: HDC, active: bool) {
    let (title_color, dpi, palette, state) = {
        let st = shared.state.borrow();
        if !has_custom_title_bar(&st, hwnd) {
            return;
        }
        let Some((id, _, dpi)) = style_of(&st, hwnd) else {
            return;
        };
        let palette = st
            .shell
            .windows
            .get(&id.0)
            .map(|w| w.palette)
            .unwrap_or(super::palette::Palette::Light);
        let state = st
            .shell
            .windows
            .get(&id.0)
            .map(|w| w.caption_buttons)
            .unwrap_or_default();
        (
            super::palette::title_text_color(palette, active),
            dpi,
            palette,
            state,
        )
    };
    let band = band_px(hwnd, dpi);
    let buttons = buttons(hwnd, dpi);
    let subtitle = {
        let st = shared.state.borrow();
        style_of(&st, hwnd)
            .and_then(|(id, _, _)| st.shell.windows.get(&id.0).map(|w| w.subtitle.clone()))
            .unwrap_or_default()
    };
    // The subtitle follows the title, as Windows titles put a document
    // and its app ("Report - Editor").
    let title = match (super::text::get_window_text(hwnd), subtitle) {
        (title, subtitle) if subtitle.is_empty() => title,
        (title, subtitle) if title.is_empty() => subtitle,
        (title, subtitle) => format!("{title} - {subtitle}"),
    };
    let scale = dpi.max(1) as f32 / 96.0;
    // SAFETY: GDI calls on the DC the caller's WM_ERASEBKGND handed over;
    // every object created here is deleted before returning.
    unsafe {
        paint_buttons(hwnd, hdc, dpi, palette, state, title_color);
        if title.is_empty() {
            return;
        }
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        let font = SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            metrics.cbSize,
            Some(&mut metrics as *mut _ as *mut _),
            0,
            dpi,
        )
        .ok()
        .map(|_| CreateFontIndirectW(&metrics.lfCaptionFont));
        let old = font.map(|f| SelectObject(hdc, f.into()));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, colorref(title_color));
        let mut text = wide(&title);
        text.pop(); // the NUL
        let mut rect = RECT {
            left: (TITLE_PADDING_PT * scale).round() as i32,
            top: 0,
            right: buttons.left,
            bottom: band,
        };
        DrawTextW(
            hdc,
            &mut text,
            &mut rect,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if let (Some(old), Some(font)) = (old, font) {
            SelectObject(hdc, old);
            let _ = DeleteObject(font.into());
        }
    }
}

/// The window's title changed: repaint the band that draws it.
pub(super) fn title_changed(shared: &Shared, hwnd: HWND) {
    let dpi = {
        let st = shared.state.borrow();
        if !has_custom_title_bar(&st, hwnd) {
            return;
        }
        style_of(&st, hwnd).map_or(96, |(_, _, dpi)| dpi)
    };
    invalidate_band(hwnd, dpi);
}
