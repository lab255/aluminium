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
//! * **Caption buttons.** `DwmExtendFrameIntoClientArea` extends the frame
//!   down over the title band, so the desktop window manager keeps drawing
//!   the minimise, maximise and close buttons, and `DwmDefWindowProc`
//!   hit-tests and animates them. Because the maximise button is the
//!   system's (`HTMAXBUTTON`), Windows 11's snap-layout flyout opens over
//!   it. The window paints the buttons' rectangle black (transparent to
//!   the compositor) so they show; the rest of the band is the window's
//!   background, with the title drawn at its leading edge.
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

use std::rc::Rc;

use aluminium_core::protocol::{Event, WindowId, WindowInsets, WindowStyle};

use super::dispatch::dispatch_event;
use super::state::{Shared, State};
use super::util::{colorref, key, wide};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmDefWindowProc, DwmExtendFrameIntoClientArea, DwmGetWindowAttribute,
    DWMWA_CAPTION_BUTTON_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteObject, DrawTextW, FillRect, GetStockObject, InvalidateRect,
    SelectObject, SetBkMode, SetTextColor, BLACK_BRUSH, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, TRANSPARENT,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetSystemMetricsForDpi, SystemParametersInfoForDpi,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetMenu, GetWindowRect, IsZoomed, HTCAPTION, HTCLIENT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, NCCALCSIZE_PARAMS, NONCLIENTMETRICSW, SM_CXPADDEDBORDER, SM_CXSIZE, SM_CYCAPTION,
    SM_CYSIZEFRAME, SPI_GETNONCLIENTMETRICS, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE,
    WM_NCCALCSIZE, WM_NCHITTEST,
};

/// The title's leading padding in the band, in logical points (WinUI's
/// title bar puts its title 16 epx from the leading edge when it shows no
/// icon).
const TITLE_PADDING_PT: f32 = 16.0;

/// Whether the window `hwnd` (style `style`) draws its own title band:
/// `FullSizeContent` without a menu bar.
fn custom(style: WindowStyle, hwnd: HWND) -> bool {
    // SAFETY: plain query on a live window.
    style == WindowStyle::FullSizeContent && unsafe { GetMenu(hwnd) }.0.is_null()
}

/// The style of the window `hwnd`, if it is one of this session's.
fn style_of(st: &State, hwnd: HWND) -> Option<(WindowId, WindowStyle, u32)> {
    let id = *st.window_ids.get(&key(hwnd))?;
    let w = st.windows.get(&id.0)?;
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
    // The caption buttons must fit: DWM sizes them from its own metrics.
    band.max(buttons(hwnd, dpi).bottom)
}

/// The caption buttons' rectangle in client pixels (`left` is where they
/// start, `bottom` where they end), as the DWM reports it; three standard
/// caption buttons at the trailing edge when it does not.
fn buttons(hwnd: HWND, dpi: u32) -> RECT {
    let mut bounds = RECT::default();
    // SAFETY: bounds is valid for writes, of the size passed.
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_BUTTON_BOUNDS,
            &mut bounds as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .is_ok();
    let mut client = RECT::default();
    // SAFETY: plain query on a live window.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client);
    }
    if ok && bounds.right > bounds.left {
        // Relative to the window's rectangle; the client's top and right
        // match the window's for a custom band, but not the left frame.
        let mut window = RECT::default();
        let mut origin = windows::Win32::Foundation::POINT::default();
        // SAFETY: plain coordinate queries on a live window.
        unsafe {
            let _ = GetWindowRect(hwnd, &mut window);
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut origin);
        }
        let dx = window.left - origin.x;
        let dy = window.top - origin.y;
        return RECT {
            left: bounds.left + dx,
            top: bounds.top + dy,
            right: bounds.right + dx,
            bottom: bounds.bottom + dy,
        };
    }
    // SAFETY: plain metric queries.
    let (w, h) = unsafe {
        (
            GetSystemMetricsForDpi(SM_CXSIZE, dpi),
            GetSystemMetricsForDpi(SM_CYCAPTION, dpi),
        )
    };
    RECT {
        left: client.right - 3 * w,
        top: 0,
        right: client.right,
        bottom: h,
    }
}

/// The insets of window `window` as last reported (zero for a window
/// without a custom title band).
pub(super) fn insets(shared: &Shared, window: WindowId) -> WindowInsets {
    shared
        .state
        .borrow()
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

/// Extend the frame over the band (so the DWM draws the caption buttons),
/// and report the window's insets if they changed. Called after creation,
/// on activation, on a resize and on a DPI change.
pub(super) fn refresh(shared: &Rc<Shared>, hwnd: HWND) {
    let Some((id, style, dpi)) = style_of(&shared.state.borrow(), hwnd) else {
        return;
    };
    if style != WindowStyle::FullSizeContent {
        return;
    }
    let custom = custom(style, hwnd);
    let margins = MARGINS {
        cyTopHeight: if custom { band_px(hwnd, dpi) } else { 0 },
        ..Default::default()
    };
    // SAFETY: plain DWM call on a live top-level window.
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
    let insets = measure(hwnd, style, dpi);
    let changed = {
        let mut st = shared.state.borrow_mut();
        st.windows
            .get_mut(&id.0)
            .is_some_and(|w| w.insets.replace(insets) != Some(insets))
    };
    if changed {
        // The band and the buttons' black rectangle move with the insets.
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
    // The caption buttons: hover, press and their hit tests.
    let mut result = LRESULT(0);
    // SAFETY: forwards this message to the DWM for a live window.
    if unsafe { DwmDefWindowProc(hwnd, msg, wparam, lparam, &mut result) }.as_bool() {
        return Some(result);
    }
    match msg {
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
            // The title dims when the window is inactive.
            invalidate_band(hwnd, dpi);
            None
        }
        _ => None,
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
    if !maximised && local_y < frame {
        // Corners as wide as the side borders are thick.
        if x < window.left + 2 * frame {
            return HTTOPLEFT;
        }
        if x >= window.right - 2 * frame {
            return HTTOPRIGHT;
        }
        return HTTOP;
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

/// After the window's background is erased: the caption buttons'
/// rectangle in black (transparent to the compositor, so the DWM's
/// buttons show) and the title at the band's leading edge. Nothing for a
/// window without a custom band.
pub(super) fn paint_band(shared: &Shared, hwnd: HWND, hdc: HDC, active: bool) {
    let (title_color, dpi) = {
        let st = shared.state.borrow();
        if !has_custom_title_bar(&st, hwnd) {
            return;
        }
        let Some((id, _, dpi)) = style_of(&st, hwnd) else {
            return;
        };
        let palette = st
            .windows
            .get(&id.0)
            .map(|w| w.palette)
            .unwrap_or(super::appearance::Palette::Light);
        (super::appearance::title_text_color(palette, active), dpi)
    };
    let band = band_px(hwnd, dpi);
    let buttons = buttons(hwnd, dpi);
    let subtitle = {
        let st = shared.state.borrow();
        style_of(&st, hwnd)
            .and_then(|(id, _, _)| st.windows.get(&id.0).map(|w| w.subtitle.clone()))
            .unwrap_or_default()
    };
    // The subtitle follows the title, as Windows titles put a document
    // and its app ("Report - Editor").
    let title = match (super::widgets::get_window_text(hwnd), subtitle) {
        (title, subtitle) if subtitle.is_empty() => title,
        (title, subtitle) if title.is_empty() => subtitle,
        (title, subtitle) => format!("{title} - {subtitle}"),
    };
    let scale = dpi.max(1) as f32 / 96.0;
    // SAFETY: GDI calls on the DC the caller's WM_ERASEBKGND handed over;
    // every object created here is deleted before returning.
    unsafe {
        let black = HBRUSH(GetStockObject(BLACK_BRUSH).0);
        FillRect(hdc, &buttons, black);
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
