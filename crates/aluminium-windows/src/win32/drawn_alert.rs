//! Alerts drawn inside their window (`AlertPresentation::InWindow`, the
//! default on Windows; owner decision D2): WinUI's `ContentDialog`, in the
//! window's light or dark palette, in place of the task dialog.
//!
//! * **What it is.** A dialog (`#32770`, made from an in-memory template)
//!   owned by the alert's window and laid over its client area, so UI
//!   Automation and screen readers meet it as they meet the task dialog: a
//!   dialog named by the alert's title, with the title and the message as
//!   text, the "Don't ask again" box as a check box and the buttons as
//!   buttons. These are the system's own `STATIC` and `BUTTON` controls;
//!   the buttons and the check box are drawn here (`NM_CUSTOMDRAW`) in
//!   Fluent's look. It runs without a modal loop of its own: the app's loop
//!   delivers its messages, and its keys go through the dialog manager
//!   ([`route_key`]).
//! * **Block and BlockApp.** It covers the whole client area: a snapshot of
//!   the window (printed again after every batch, so what the app changes
//!   underneath shows), dimmed by Fluent's smoke, with the card centred on
//!   it. The window is disabled, as a task dialog disables its owner, so
//!   its pointer, keyboard, menus, close button and UI Automation are
//!   refused on the same paths as under a native alert; `BlockApp` disables
//!   the other windows too (`alerts::begin_app_block`).
//! * **NonBlocking.** Just the card, centred over its window, which stays
//!   usable. It takes the keyboard only from its own window.
//! * **Keys.** Escape (and Alt+F4) choose the `Cancel` button, or close
//!   with no button. Return presses the focused button (Windows' idiom,
//!   `ReturnKey::FocusedControl`), else the `Default` button; with no
//!   `Default` button it presses nothing, wherever the focus is. Space
//!   presses the focused button or toggles the check box; Tab and the arrow
//!   keys move between them. The focus starts on the `Default` button, else
//!   the `Cancel` button, else the first.
//! * **Order and ids.** The buttons are in Windows order (`Cancel` last)
//!   and have the task dialog's ids (`alerts::FIRST_BUTTON` + the index as
//!   sent), and the dialog takes the task dialog's `TDM_CLICK_BUTTON` and
//!   `TDM_CLICK_VERIFICATION`, so the test driver answers either the same
//!   way.
//! * **Look.** The window's palette (`Palette`): light, dark or high
//!   contrast. The `Default` button is filled with the user's accent, its
//!   label black or white, whichever reads (`logic::text_on`). The colours
//!   are Fluent's; the app's own theme does not reach the backend (the
//!   wire has no theme colours).

use std::cell::Cell;
use std::ffi::c_void;
use std::rc::Rc;

use aluminium_core::inspect::WindowCapture;
use aluminium_core::protocol::{
    AlertBehavior, AlertButton, AlertStyle, AlertSuppression, ButtonRole, CornerRadii, Icon, Rgba,
    WindowId,
};

use super::alerts::{self, Answering, PendingAlert, FIRST_BUTTON};
use super::draw::{paint_marks, Mark};
use super::palette::{composite, sys_color, Palette};
use super::state::Shared;
use super::text::draw_label;
use super::util::wide;
use crate::alert_layout::{
    card_layout, Area, CardLayout, Text, CHECK_BOX, CHECK_LABEL_GAP, CORNER,
};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, GetDC, InvalidateRect,
    ReleaseDC, SelectObject, SetBkColor, SetTextColor, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS,
    DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, HBITMAP, HBRUSH, HDC, HFONT,
    HGDIOBJ, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS, PW_CLIENTONLY};
use windows::Win32::UI::Controls::{
    CDDS_PREPAINT, CDIS_FOCUS, CDIS_HOT, CDIS_SELECTED, CDRF_SKIPDEFAULT, NMCUSTOMDRAW, NMHDR,
    NM_CUSTOMDRAW, TDM_CLICK_BUTTON, TDM_CLICK_VERIFICATION,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, IsWindowEnabled, SetFocus, VIRTUAL_KEY, VK_ESCAPE, VK_RETURN, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateDialogIndirectParamW, CreateWindowExW, DestroyWindow, GetClientRect, GetDlgCtrlID,
    GetForegroundWindow, IsDialogMessageW, IsWindow, KillTimer, PostMessageW, SendMessageW,
    SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, BM_GETCHECK,
    BM_SETCHECK, BN_CLICKED, BN_SETFOCUS, BS_AUTOCHECKBOX, BS_NOTIFY, BS_PUSHBUTTON, DC_HASDEFID,
    DLGTEMPLATE, DM_GETDEFID, GWLP_USERDATA, HMENU, IDCANCEL, MSG, SWP_NOACTIVATE, SWP_NOZORDER,
    SW_SHOW, SW_SHOWNOACTIVATE, UISF_HIDEFOCUS, WA_INACTIVE, WINDOW_EX_STYLE,
    WINDOW_LONG_PTR_INDEX, WINDOW_STYLE, WM_ACTIVATE, WM_CHANGEUISTATE, WM_CHAR, WM_COMMAND,
    WM_CTLCOLORBTN, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GESTURE,
    WM_GESTURENOTIFY, WM_GETOBJECT, WM_INITDIALOG, WM_KEYDOWN, WM_KEYUP, WM_MOUSEWHEEL,
    WM_NCDESTROY, WM_NOTIFY, WM_PAINT, WM_PRINTCLIENT, WM_QUERYUISTATE, WM_SETFONT, WM_TIMER,
    WS_CHILD, WS_CLIPCHILDREN, WS_GROUP, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
};

/// In a key message's `lParam`: the key was down before it.
const REPEATED: isize = 1 << 30;
/// The control ids of the parts that are not buttons (a button's id is
/// the task dialog's, `FIRST_BUTTON` + its index as sent).
const TITLE_ID: i32 = 10;
const MESSAGE_ID: i32 = 11;
const CHECK_ID: i32 = 12;
/// The timer through which a test driver's answers arrive.
const ANSWER_TIMER: usize = 1;
/// `SS_NOPREFIX`: an `&` in the text is shown, not a mnemonic.
const SS_NOPREFIX: u32 = 0x80;
/// `DWLP_MSGRESULT`: where a dialog procedure puts a message's result.
const DWLP_MSGRESULT: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(0);

/// One drawn alert, from its opening to its answer.
pub(super) struct Drawn {
    pub(super) id: u64,
    pub(super) window: WindowId,
    /// The alert's window, which owns the dialog.
    pub(super) owner: HWND,
    pub(super) popup: HWND,
    /// `Block` or `BlockApp`: over the whole client area, its window
    /// disabled. `NonBlocking`: the card alone.
    pub(super) blocking: bool,
    blocks_app: bool,
    owner_was_enabled: bool,
    pub(super) title: String,
    message: String,
    buttons: Vec<AlertButton>,
    /// Display order, as indexes into `buttons`.
    order: Vec<usize>,
    suppression: Option<AlertSuppression>,
    style: AlertStyle,
    /// The `Default` button, as an index into `buttons`.
    default: Option<usize>,
    answering: Answering,
    controls: Controls,
    gdi: Gdi,
    /// In the dialog's client coordinates, unscrolled.
    layout: CardLayout,
    /// How far the upper part is scrolled, in a window too short for the
    /// card (`CardLayout::overflow`).
    scroll: i32,
    palette: Palette,
    /// The control the focus starts on: the `Default` button, else the
    /// `Cancel` button, else the first.
    initial: Option<HWND>,
    /// The focus went to `initial` at its first activation.
    focused: Cell<bool>,
    /// The user has moved the focus with the keyboard: Return is for the
    /// button it is on, without a default too.
    moved: Cell<bool>,
}

#[derive(Default)]
struct Controls {
    title: HWND,
    message: HWND,
    check: HWND,
    /// In display order.
    buttons: Vec<HWND>,
}

/// What a drawn alert holds of GDI's, released with it.
#[derive(Default)]
struct Gdi {
    title_font: HFONT,
    body_font: HFONT,
    /// At this DPI.
    dpi: u32,
    /// The window's client area as it was last printed (`Block`,
    /// `BlockApp`), and its size.
    snapshot: HBITMAP,
    snapshot_size: (i32, i32),
    /// The card's upper part, behind the title and the message.
    text_brush: HBRUSH,
    text_brush_color: Option<Rgba>,
}

impl Drop for Gdi {
    fn drop(&mut self) {
        let objects = [
            HGDIOBJ(self.title_font.0),
            HGDIOBJ(self.body_font.0),
            HGDIOBJ(self.snapshot.0),
            HGDIOBJ(self.text_brush.0),
        ];
        for object in objects.into_iter().filter(|o| !o.0.is_null()) {
            // SAFETY: objects created for this alert and selected nowhere.
            unsafe {
                let _ = DeleteObject(object);
            }
        }
    }
}

/// Fluent's `ContentDialog` colours for a palette.
pub(super) struct Colors {
    pub(super) smoke: Rgba,
    /// The card's upper part (`LayerFillColorAlt`) and its command area
    /// (`SolidBackgroundFillColorBase`).
    pub(super) top: Rgba,
    pub(super) base: Rgba,
    /// The card's outline and the line above the command area.
    pub(super) stroke: Rgba,
    pub(super) text: Rgba,
    pub(super) button: Rgba,
    pub(super) button_hover: Rgba,
    pub(super) button_pressed: Rgba,
    pub(super) button_stroke: Rgba,
    pub(super) accent: Rgba,
    pub(super) accent_hover: Rgba,
    pub(super) accent_pressed: Rgba,
    pub(super) check_fill: Rgba,
    pub(super) check_stroke: Rgba,
    /// The style icons' colours: `SystemFillColorCaution` and
    /// `SystemFillColorCritical` (an informational alert's is the accent).
    pub(super) caution: Rgba,
    pub(super) critical: Rgba,
    /// The labels of a plain button at rest and hot (hovered or pressed),
    /// and of the Default button: `None` is black or white, whichever reads
    /// on the accent fill. High contrast pairs each fill with its system
    /// foreground: `ButtonText` on `ButtonFace`, `HighlightText` on
    /// `Highlight`.
    pub(super) button_text: Rgba,
    pub(super) button_hot_text: Rgba,
    pub(super) accent_text: Option<Rgba>,
    /// The Default button's outline: none in Fluent's look; the text
    /// colour while the environment asks for more contrast
    /// ([`colors_in`]).
    pub(super) accent_stroke: Option<Rgba>,
    /// A destructive button's label: the critical colour in Fluent's
    /// look; `None` in a contrast theme, where every button keeps its
    /// system foreground (review r1 #3: white on Aquatic's hot fill was
    /// 1.44:1).
    pub(super) destructive_text: Option<Rgba>,
}

/// The system colours a high-contrast theme sets, which a drawn alert
/// draws with.
#[derive(Clone, Copy, Debug)]
pub(super) struct SystemColors {
    pub(super) window: Rgba,
    pub(super) window_text: Rgba,
    pub(super) highlight: Rgba,
    pub(super) highlight_text: Rgba,
    pub(super) button_face: Rgba,
    pub(super) button_text: Rgba,
}

impl SystemColors {
    fn current() -> Self {
        use windows::Win32::Graphics::Gdi::{
            COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW,
            COLOR_WINDOWTEXT,
        };
        SystemColors {
            window: sys_color(COLOR_WINDOW),
            window_text: sys_color(COLOR_WINDOWTEXT),
            highlight: sys_color(COLOR_HIGHLIGHT),
            highlight_text: sys_color(COLOR_HIGHLIGHTTEXT),
            button_face: sys_color(COLOR_BTNFACE),
            button_text: sys_color(COLOR_BTNTEXT),
        }
    }
}

/// A drawn alert's colours in a high-contrast theme of these system
/// colours: every fill with the foreground the theme pairs with it.
pub(super) fn high_contrast_colors(sys: SystemColors) -> Colors {
    let SystemColors {
        window,
        window_text: text,
        highlight,
        highlight_text,
        button_face,
        button_text,
    } = sys;
    Colors {
        smoke: Rgba::new(0, 0, 0, 77),
        top: window,
        base: window,
        stroke: text,
        text,
        button: button_face,
        button_hover: highlight,
        button_pressed: highlight,
        button_stroke: button_text,
        accent: highlight,
        accent_hover: highlight,
        accent_pressed: highlight,
        check_fill: window,
        check_stroke: text,
        caution: text,
        critical: text,
        button_text,
        button_hot_text: highlight_text,
        accent_text: Some(highlight_text),
        accent_stroke: None,
        destructive_text: None,
    }
}

pub(super) fn colors(palette: Palette) -> Colors {
    let user_accent = Palette::Light.accent();
    let over = |c: Rgba, a: u8, on: Rgba| composite(Rgba::new(c.r, c.g, c.b, a), on);
    let (black, white) = (Rgba::rgb(0, 0, 0), Rgba::rgb(255, 255, 255));
    let smoke = Rgba::new(0, 0, 0, 77);
    match palette {
        Palette::HighContrast => high_contrast_colors(SystemColors::current()),
        Palette::Dark => {
            let base = Rgba::rgb(32, 32, 32);
            let top = over(white, 13, base);
            // AccentFillColorDefault in dark: the accent's light shade,
            // as every other accent fill in a dark window.
            let accent = palette.accent();
            Colors {
                smoke,
                top,
                base,
                stroke: over(Rgba::rgb(117, 117, 117), 102, top),
                text: white,
                button: over(white, 15, base),
                button_hover: over(white, 21, base),
                button_pressed: over(white, 8, base),
                button_stroke: over(white, 24, base),
                accent,
                accent_hover: over(accent, 230, base),
                accent_pressed: over(accent, 204, base),
                check_fill: over(black, 25, top),
                check_stroke: over(white, 139, top),
                caution: Rgba::rgb(0xFC, 0xE1, 0x00),
                critical: Rgba::rgb(0xFF, 0x99, 0xA4),
                button_text: white,
                button_hot_text: white,
                accent_text: None,
                accent_stroke: None,
                destructive_text: Some(Rgba::rgb(0xFF, 0x99, 0xA4)),
            }
        }
        Palette::Light => {
            let base = Rgba::rgb(243, 243, 243);
            let top = white;
            Colors {
                smoke,
                top,
                base,
                stroke: over(Rgba::rgb(117, 117, 117), 102, top),
                text: over(black, 228, top),
                button: over(white, 179, base),
                button_hover: over(Rgba::rgb(249, 249, 249), 128, base),
                button_pressed: over(Rgba::rgb(249, 249, 249), 77, base),
                button_stroke: over(black, 41, base),
                accent: user_accent,
                accent_hover: over(user_accent, 230, base),
                accent_pressed: over(user_accent, 204, base),
                check_fill: over(black, 6, top),
                check_stroke: over(black, 156, top),
                caution: Rgba::rgb(0x9D, 0x5D, 0x00),
                critical: Rgba::rgb(0xC4, 0x2B, 0x1C),
                button_text: over(black, 228, top),
                button_hot_text: over(black, 228, top),
                accent_text: None,
                accent_stroke: None,
                destructive_text: Some(Rgba::rgb(0xC4, 0x2B, 0x1C)),
            }
        }
    }
}

/// [`colors`] for an alert in `shared`'s windows. While the environment
/// asks for more contrast and no contrast theme supplies the colours (an
/// app's or a test driver's setting; `Palette::HighContrast` draws with the
/// theme's own colours), every outline is drawn in the text colour, the
/// Default button's too, so the card, its command area and each button
/// keep an edge, as the core's surfaces do at high contrast (R5-W10).
pub(super) fn colors_in(shared: &Shared, palette: Palette) -> Colors {
    more_contrast(
        colors(palette),
        palette,
        shared.environment.get().increase_contrast,
    )
}

/// `c` with every outline in the text colour when `more` asks for more
/// contrast outside a contrast theme.
pub(super) fn more_contrast(mut c: Colors, palette: Palette, more: bool) -> Colors {
    if more && palette != Palette::HighContrast {
        c.stroke = c.text;
        c.button_stroke = c.text;
        c.check_stroke = c.text;
        c.accent_stroke = Some(c.text);
    }
    c
}

/// The label colour of a button with `role` that is not the Default
/// button: a destructive action's is the critical colour, as the core's
/// destructive buttons are (`SystemFillColorCritical`); a contrast theme
/// keeps the system foreground of each fill. The others take `label`.
pub(super) fn role_label(c: &Colors, role: ButtonRole, label: Rgba) -> Rgba {
    match role {
        ButtonRole::Destructive => c.destructive_text.unwrap_or(label),
        _ => label,
    }
}

/// The fill and label a button paints with: its kind's pair
/// ([`button_colors`]), with `role`'s label on a button that is not the
/// Default one.
pub(super) fn button_paint(
    c: &Colors,
    default: bool,
    role: ButtonRole,
    hot: bool,
    pressed: bool,
) -> (Rgba, Rgba) {
    let (fill, label) = button_colors(c, default, hot, pressed);
    if default {
        (fill, label)
    } else {
        (fill, role_label(c, role, label))
    }
}

/// The bundled icon (D8) an alert of `style` shows before its title, as
/// the task dialog shows its main icon, and its colour. An informational
/// alert's is the accent, or the text colour where the accent would not
/// read on the card (3:1, for a graphic).
pub(super) fn style_icon(c: &Colors, style: AlertStyle) -> (Icon, Rgba) {
    match style {
        AlertStyle::Warning => (Icon::Warning, c.caution),
        AlertStyle::Critical => (Icon::Error, c.critical),
        _ => {
            let readable = crate::logic::contrast_ratio(c.accent, c.top) >= 3.0;
            (Icon::Info, if readable { c.accent } else { c.text })
        }
    }
}

/// The colour a button of this kind fills with, and its label's.
pub(super) fn button_colors(c: &Colors, default: bool, hot: bool, pressed: bool) -> (Rgba, Rgba) {
    let fill = match (default, pressed, hot) {
        (true, true, _) => c.accent_pressed,
        (true, false, true) => c.accent_hover,
        (true, false, false) => c.accent,
        (false, true, _) => c.button_pressed,
        (false, false, true) => c.button_hover,
        (false, false, false) => c.button,
    };
    let label = match (default, hot || pressed) {
        (true, _) => c.accent_text.unwrap_or_else(|| crate::logic::text_on(fill)),
        (false, true) => c.button_hot_text,
        (false, false) => c.button_text,
    };
    (fill, label)
}

thread_local! {
    /// The dialog being created took its `Rc<Shared>` (`WM_INITDIALOG`).
    static ADOPTED: Cell<bool> = const { Cell::new(false) };
}

/// Draw `alert` inside `owner`, its window. Gives the alert back if the
/// dialog cannot be made, for the task dialog to show instead.
pub(super) fn open(
    shared: &Rc<Shared>,
    alert: PendingAlert,
    owner: HWND,
) -> Result<(), Box<PendingAlert>> {
    let Some(window) = alert.window else {
        return Err(Box::new(alert));
    };
    let blocking = alert.behavior != AlertBehavior::NonBlocking;
    let palette = Palette::of(&shared.state.borrow(), window);
    let popup = match create_dialog(shared, owner) {
        Some(popup) => popup,
        None => return Err(Box::new(alert)),
    };
    let order = alerts::display_order(&alert.buttons);
    let roles: Vec<_> = alert.buttons.iter().map(|b| b.role).collect();
    let default = crate::logic::alert_default(&roles);
    let controls = create_controls(shared, popup, &alert, &order);
    let initial = default
        .or_else(|| {
            alert
                .buttons
                .iter()
                .position(|b| b.role == aluminium_core::protocol::ButtonRole::Cancel)
        })
        .and_then(|i| order.iter().position(|&o| o == i))
        .or((!order.is_empty()).then_some(0))
        .and_then(|n| controls.buttons.get(n).copied());
    // SAFETY: a plain query on a live window.
    let owner_was_enabled = unsafe { IsWindowEnabled(owner) }.as_bool();
    let drawn = Drawn {
        id: alert.id,
        window,
        owner,
        popup,
        blocking,
        blocks_app: alert.behavior == AlertBehavior::BlockApp,
        owner_was_enabled,
        answering: Answering::armed(shared, &alert.buttons, false),
        title: alert.title,
        message: alert.message,
        buttons: alert.buttons,
        order,
        suppression: alert.suppression,
        style: alert.style,
        default,
        controls,
        gdi: Gdi::default(),
        layout: CardLayout::default(),
        scroll: 0,
        palette,
        initial,
        focused: Cell::new(false),
        moved: Cell::new(false),
    };
    let (title, checked, check, timer) = (
        wide(&drawn.title),
        drawn.suppression.as_ref().is_some_and(|s| s.checked),
        drawn.controls.check,
        drawn.answering.has_standing(),
    );
    {
        let mut state = shared.alerts.borrow_mut();
        if blocking {
            state.dialog = Some(popup);
        }
        state.drawn.push(drawn);
    }
    // SAFETY: plain calls on the live dialog and its controls.
    unsafe {
        let _ = SetWindowTextW(popup, PCWSTR(title.as_ptr()));
        if !check.0.is_null() && checked {
            SendMessageW(check, BM_SETCHECK, Some(WPARAM(1)), Some(LPARAM(0)));
        }
    }
    super::cues::hand_on(owner, popup);
    place(shared, popup, true);
    if blocking {
        if alert.behavior == AlertBehavior::BlockApp {
            alerts::begin_app_block(shared, Some(owner), Some(popup));
        }
        alerts::end_press(owner);
        // SAFETY: the alert's live window, enabled again when it closes.
        unsafe {
            let _ = EnableWindow(owner, false);
        }
    }
    // It takes the keyboard when it blocks, or from its own window when
    // that is in front; a background app never takes the foreground.
    let prohibited = shared.appliance.services.borrow().policy
        == aluminium_core::protocol::ActivationPolicy::Prohibited;
    // SAFETY: plain query.
    let front = unsafe { GetForegroundWindow() };
    let activate = !prohibited && (blocking || front == owner);
    // SAFETY: plain calls on the live dialog.
    unsafe {
        let _ = ShowWindow(popup, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
    }
    // A screen reader announces the dialog as it opens, then the button it
    // focuses.
    if let Some(name) = with_drawn(shared, popup, |d| d.title.clone()) {
        super::drawn_alert_uia::raise_opened(popup, &name);
    }
    // SAFETY: plain calls on the live dialog.
    unsafe {
        if activate {
            if let Some(initial) = initial {
                let _ = SetFocus(Some(initial));
            }
        }
    }
    with_drawn(shared, popup, |d| {
        if activate {
            d.focused.set(true);
        }
    });
    if timer {
        // SAFETY: a timer on the live dialog, killed when it closes.
        unsafe {
            SetTimer(Some(popup), ANSWER_TIMER, 200, None);
        }
    }
    // A test driver's answer armed beforehand (posted).
    with_drawn(shared, popup, |d| d.answering.created(popup));
    if timer {
        answer_soon(popup);
    }
    Ok(())
}

/// A test driver's answer to drawn alert `popup`, typed from the loop now
/// rather than at the next timer tick: the driver's `pump` returns once
/// the queue is idle, which a 200 ms timer outlasts. (A task dialog's
/// modal loop keeps the pump inside it.)
fn answer_soon(popup: HWND) {
    // SAFETY: a post to the live dialog of this thread.
    unsafe {
        let _ = PostMessageW(Some(popup), WM_TIMER, WPARAM(ANSWER_TIMER), LPARAM(0));
    }
}

/// The driver armed answers: the drawn alerts waiting for one take it now.
pub(super) fn answer_now(shared: &Shared) {
    let popups: Vec<HWND> = match shared.alerts.try_borrow() {
        Ok(alerts) => alerts
            .drawn
            .iter()
            .filter(|d| d.answering.has_standing())
            .map(|d| d.popup)
            .collect(),
        Err(_) => return,
    };
    popups.into_iter().for_each(answer_soon);
}

/// Run `work` on the drawn alert whose dialog is `popup`, if it is one.
fn with_drawn<T>(shared: &Shared, popup: HWND, work: impl FnOnce(&Drawn) -> T) -> Option<T> {
    let alerts = shared.alerts.try_borrow().ok()?;
    alerts.drawn.iter().find(|d| d.popup == popup).map(work)
}

/// The dialog, empty and hidden, owned by `owner`.
fn create_dialog(shared: &Rc<Shared>, owner: HWND) -> Option<HWND> {
    // DLGTEMPLATE, then no menu, the default class (`#32770`) and no
    // title; DWORD-aligned.
    let mut template = [0u32; 8];
    // SAFETY: the buffer is larger than a DLGTEMPLATE and 4-byte aligned;
    // the struct is written whole, unaligned as it is packed.
    unsafe {
        std::ptr::write_unaligned(
            template.as_mut_ptr() as *mut DLGTEMPLATE,
            DLGTEMPLATE {
                style: (WS_POPUP | WS_CLIPCHILDREN).0,
                dwExtendedStyle: 0,
                cdit: 0,
                x: 0,
                y: 0,
                cx: 0,
                cy: 0,
            },
        );
    }
    let raw = Rc::into_raw(shared.clone());
    ADOPTED.set(false);
    // SAFETY: the template outlives the call; `raw` is taken by
    // WM_INITDIALOG and released by WM_NCDESTROY, or below.
    let popup = unsafe {
        CreateDialogIndirectParamW(
            Some(shared.kit.hinstance),
            template.as_ptr() as *const DLGTEMPLATE,
            Some(owner),
            Some(dialog_proc),
            LPARAM(raw as isize),
        )
    };
    match popup {
        Ok(popup) if !popup.0.is_null() => {
            super::input_method::keep_out(popup);
            Some(popup)
        }
        _ => {
            if !ADOPTED.get() {
                // SAFETY: not taken by any window.
                unsafe { drop(Rc::from_raw(raw)) };
            }
            None
        }
    }
}

/// The title, the message, the check box and the buttons, in Tab and UI
/// Automation order.
fn create_controls(
    shared: &Shared,
    popup: HWND,
    alert: &PendingAlert,
    order: &[usize],
) -> Controls {
    let make = |class: PCWSTR, text: &str, style: u32, id: i32| {
        let text = wide(text);
        // SAFETY: a child of the live dialog; the text outlives the call.
        let control = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                PCWSTR(text.as_ptr()),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                0,
                0,
                0,
                0,
                Some(popup),
                Some(HMENU(id as isize as *mut c_void)),
                Some(shared.kit.hinstance),
                None,
            )
        }
        .unwrap_or_default();
        super::input_method::keep_out(control);
        control
    };
    let stat = windows::core::w!("STATIC");
    let button = windows::core::w!("BUTTON");
    let mut controls = Controls {
        title: make(stat, &alert.title, SS_NOPREFIX, TITLE_ID),
        ..Controls::default()
    };
    if !alert.message.is_empty() {
        controls.message = make(stat, &alert.message, SS_NOPREFIX, MESSAGE_ID);
    }
    if let Some(suppression) = &alert.suppression {
        controls.check = make(
            button,
            &suppression.title,
            // BS_NOTIFY: its focus (BN_SETFOCUS) scrolls it into view.
            BS_AUTOCHECKBOX as u32 | BS_NOTIFY as u32 | (WS_TABSTOP | WS_GROUP).0,
            CHECK_ID,
        );
    }
    controls.buttons = order
        .iter()
        .enumerate()
        .map(|(n, &i)| {
            let group = if n == 0 { WS_GROUP.0 } else { 0 };
            make(
                button,
                &alert.buttons[i].title,
                BS_PUSHBUTTON as u32 | WS_TABSTOP.0 | group,
                FIRST_BUTTON + i as i32,
            )
        })
        .collect();
    controls
}

/// Lay the alert out for its window as it is now (its size, place, DPI
/// and palette), and move the dialog and its controls there. `reprint`:
/// print the window again for the backdrop.
fn place(shared: &Rc<Shared>, popup: HWND, reprint: bool) {
    let Some((owner, window, blocking, dpi_was)) = with_drawn(shared, popup, |d| {
        (d.owner, d.window, d.blocking, d.gdi.dpi)
    }) else {
        return;
    };
    // SAFETY: plain queries on a live window.
    let (client, origin) = unsafe {
        let mut client = RECT::default();
        let _ = GetClientRect(owner, &mut client);
        let mut origin = POINT::default();
        let _ = ClientToScreen(owner, &mut origin);
        (client, origin)
    };
    // The window's DPI as the backend lays it out (what `WM_DPICHANGED`
    // last told it), which its content is drawn at; the system's for the
    // window otherwise.
    let dpi = shared
        .state
        .borrow()
        .windows
        .get(&window.0)
        .map(|w| w.dpi)
        // SAFETY: a plain query on a live window.
        .unwrap_or_else(|| unsafe { GetDpiForWindow(owner) })
        .max(96);
    let palette = Palette::of(&shared.state.borrow(), window);
    // Fonts for the DPI.
    if dpi != dpi_was {
        let face = shared.kit.face;
        let body_size = shared.kit.body_size.get();
        let title_face = display_face(&face);
        let fonts = (
            super::text::create_font(&title_face, 20.0, 600, dpi),
            super::text::create_font(&face, body_size, 400, dpi),
        );
        let (old, controls) = {
            let mut alerts = shared.alerts.borrow_mut();
            let Some(d) = alerts.drawn.iter_mut().find(|d| d.popup == popup) else {
                return;
            };
            let old = (d.gdi.title_font, d.gdi.body_font);
            (d.gdi.title_font, d.gdi.body_font) = fonts;
            d.gdi.dpi = dpi;
            let c = &d.controls;
            let mut body = vec![c.message, c.check];
            body.extend(c.buttons.iter().copied());
            (old, (c.title, body))
        };
        // Outside the borrow: the controls answer by asking the dialog.
        // SAFETY: live controls; the fonts outlive them (released with
        // the alert).
        unsafe {
            SendMessageW(
                controls.0,
                WM_SETFONT,
                Some(WPARAM(fonts.0 .0 as usize)),
                Some(LPARAM(1)),
            );
            for c in controls.1.into_iter().filter(|c| !c.0.is_null()) {
                SendMessageW(
                    c,
                    WM_SETFONT,
                    Some(WPARAM(fonts.1 .0 as usize)),
                    Some(LPARAM(1)),
                );
            }
            for old in [old.0, old.1].into_iter().filter(|f| !f.0.is_null()) {
                let _ = DeleteObject(HGDIOBJ(old.0));
            }
        }
    }
    let space = (client.right - client.left, client.bottom - client.top);
    let layout = {
        let alerts = shared.alerts.borrow();
        let Some(d) = alerts.drawn.iter().find(|d| d.popup == popup) else {
            return;
        };
        measure_layout(d, space, dpi)
    };
    // The dialog's own coordinates: the client area, or the card alone.
    let (frame, layout) = if blocking {
        (
            Area {
                x: origin.x,
                y: origin.y,
                w: space.0,
                h: space.1,
            },
            layout,
        )
    } else {
        let card = layout.card;
        (
            card.offset(origin.x, origin.y),
            layout.offset(-card.x, -card.y),
        )
    };
    let (moves, shown) = {
        let mut alerts = shared.alerts.borrow_mut();
        let Some(d) = alerts.drawn.iter_mut().find(|d| d.popup == popup) else {
            return;
        };
        d.scroll = d.scroll.clamp(0, layout.overflow);
        d.layout = layout.clone();
        d.palette = palette;
        let layout = layout.scrolled(d.scroll);
        let c = &d.controls;
        let mut moves = vec![(c.title, layout.title)];
        if let Some(message) = layout.message {
            moves.push((c.message, message));
        }
        if let Some(check) = layout.check {
            moves.push((c.check, check));
        }
        moves.extend(
            c.buttons
                .iter()
                .copied()
                .zip(layout.buttons.iter().copied()),
        );
        (moves, layout)
    };
    // SAFETY: plain moves of the live dialog and its controls.
    unsafe {
        let _ = SetWindowPos(
            popup,
            None,
            frame.x,
            frame.y,
            frame.w,
            frame.h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let buttons = shown.buttons.len();
        let parts = moves.len() - buttons;
        for (n, (hwnd, at)) in moves.into_iter().enumerate() {
            if hwnd.0.is_null() {
                continue;
            }
            let _ = SetWindowPos(
                hwnd,
                None,
                at.x,
                at.y,
                at.w,
                at.h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            if n < parts {
                clip_to(hwnd, at, shown.viewport);
            }
        }
    }
    if !blocking {
        round_corners(popup);
    }
    if blocking && reprint {
        let printed = print_client(owner, space);
        let mut alerts = shared.alerts.borrow_mut();
        if let Some(d) = alerts.drawn.iter_mut().find(|d| d.popup == popup) {
            let old = std::mem::replace(&mut d.gdi.snapshot, printed);
            d.gdi.snapshot_size = space;
            if !old.0.is_null() {
                // SAFETY: the previous snapshot, selected nowhere.
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(old.0));
                }
            }
        }
    }
    // SAFETY: plain invalidation of the live dialog and its children.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
            Some(popup),
            None,
            None,
            windows::Win32::Graphics::Gdi::RDW_INVALIDATE
                | windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN,
        );
    }
}

/// Clip a part of the upper part, at `at`, to `viewport`: what is
/// scrolled out of it does not show over the card's edge or the command
/// area.
fn clip_to(hwnd: HWND, at: Area, viewport: Area) {
    use windows::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
    let top = (viewport.y - at.y).clamp(0, at.h);
    let bottom = (viewport.bottom() - at.y).clamp(top, at.h);
    // SAFETY: the region passes to the live control, which owns it after.
    unsafe {
        if top == 0 && bottom == at.h {
            let _ = SetWindowRgn(hwnd, None, true);
        } else {
            let region = CreateRectRgn(0, top, at.w, bottom);
            let _ = SetWindowRgn(hwnd, Some(region), true);
        }
    }
}

/// Scroll drawn alert `popup`'s upper part to `to` (clamped), its parts
/// moved there.
fn scroll_to(shared: &Rc<Shared>, popup: HWND, to: i32) -> bool {
    let changed = {
        let Ok(mut alerts) = shared.alerts.try_borrow_mut() else {
            return false;
        };
        let Some(d) = alerts.drawn.iter_mut().find(|d| d.popup == popup) else {
            return false;
        };
        let to = to.clamp(0, d.layout.overflow);
        std::mem::replace(&mut d.scroll, to) != to
    };
    if changed {
        place(shared, popup, false);
    }
    changed
}

/// Scroll so that the check box shows whole, if it does not.
fn reveal_check(shared: &Rc<Shared>, popup: HWND) {
    let Some(to) = with_drawn(shared, popup, |d| {
        let check = d.layout.check?;
        let view = d.layout.viewport;
        let shown = check.offset(0, -d.scroll);
        if shown.y < view.y {
            Some(check.y - view.y)
        } else if shown.bottom() > view.bottom() {
            Some(check.bottom() - view.bottom())
        } else {
            None
        }
    })
    .flatten() else {
        return;
    };
    scroll_to(shared, popup, to);
}

/// Windows 11's rounded corners for the card standing alone.
fn round_corners(popup: HWND) {
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    let preference = DWMWCP_ROUND;
    // SAFETY: the attribute is a DWM_WINDOW_CORNER_PREFERENCE, as passed.
    unsafe {
        let _ = DwmSetWindowAttribute(
            popup,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &preference as *const _ as *const c_void,
            std::mem::size_of_val(&preference) as u32,
        );
    }
}

/// Segoe UI Variable Display for the title, where the body is in Segoe UI
/// Variable Text (WinUI's type ramp); otherwise the body's face.
fn display_face(face: &[u16; 32]) -> [u16; 32] {
    let len = face.iter().position(|&u| u == 0).unwrap_or(face.len());
    if String::from_utf16_lossy(&face[..len]) == "Segoe UI Variable Text" {
        let display = super::text::face_buffer("Segoe UI Variable Display");
        if super::text::face_installed(&display) {
            return display;
        }
    }
    *face
}

/// The alert's layout in a client area of `space` pixels at `dpi`,
/// measured with its fonts.
fn measure_layout(d: &Drawn, space: (i32, i32), dpi: u32) -> CardLayout {
    let check_title = d.suppression.as_ref().map(|s| s.title.clone());
    let labels: Vec<String> = d
        .order
        .iter()
        .map(|&i| d.buttons[i].title.clone())
        .collect();
    // SAFETY: a memory DC of this thread, released below; the fonts are
    // the alert's and stay alive.
    let dc = unsafe { CreateCompatibleDC(None) };
    let measure = |text: Text, width: i32| {
        let (font, s) = match text {
            Text::Title => (d.gdi.title_font, d.title.as_str()),
            Text::Message => (d.gdi.body_font, d.message.as_str()),
            Text::Check => (d.gdi.body_font, check_title.as_deref().unwrap_or("")),
            Text::Button(i) => (
                d.gdi.body_font,
                labels.get(i).map(String::as_str).unwrap_or(""),
            ),
        };
        measure_text(dc, font, s, width)
    };
    let layout = card_layout(
        space,
        dpi as f32 / 96.0,
        !d.message.is_empty(),
        d.suppression.is_some(),
        d.buttons.len(),
        measure,
    );
    // SAFETY: the DC created above.
    unsafe {
        let _ = DeleteDC(dc);
    }
    layout
}

/// `text`'s size in `font`, wrapped at `width` pixels (`i32::MAX`: as it
/// breaks itself).
fn measure_text(dc: HDC, font: HFONT, text: &str, width: i32) -> (i32, i32) {
    if text.is_empty() {
        return (0, 0);
    }
    let mut buffer: Vec<u16> = text.encode_utf16().collect();
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: width.min(1 << 20),
        bottom: 0,
    };
    // SAFETY: the caller's memory DC; the font is selected back out.
    unsafe {
        let old = SelectObject(dc, HGDIOBJ(font.0));
        DrawTextW(
            dc,
            &mut buffer,
            &mut rect,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_LEFT,
        );
        SelectObject(dc, old);
    }
    (rect.right - rect.left + 1, rect.bottom - rect.top)
}

/// `owner`'s client area of `size` pixels, printed into a bitmap.
fn print_client(owner: HWND, size: (i32, i32)) -> HBITMAP {
    use windows::Win32::UI::WindowsAndMessaging::PW_RENDERFULLCONTENT;
    if size.0 <= 0 || size.1 <= 0 {
        return HBITMAP::default();
    }
    #[cfg(test)]
    PRINTS.set(PRINTS.get() + 1);
    // SAFETY: a screen-compatible bitmap and memory DC, released here but
    // for the bitmap, which the alert keeps.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, size.0, size.1);
        let old = SelectObject(dc, HGDIOBJ(bitmap.0));
        let flags = PRINT_WINDOW_FLAGS(PW_CLIENTONLY.0 | PW_RENDERFULLCONTENT);
        let _ = PrintWindow(owner, dc, flags);
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        bitmap
    }
}

fn rect_f(a: Area) -> D2D_RECT_F {
    D2D_RECT_F {
        left: a.x as f32,
        top: a.y as f32,
        right: a.right() as f32,
        bottom: a.bottom() as f32,
    }
}

/// Drawn alert `popup` as it shows, rendered into memory by its own
/// painting: the dialog's, then each control's (`WM_PRINT`), clipped as on
/// screen. Nothing is read back from the screen: a dialog partly off it
/// has parts Windows never asks it to paint, which `PrintWindow` returns
/// black. For the test driver's captures.
pub(super) fn render(shared: &Shared, popup: HWND) -> Option<WindowCapture> {
    use windows::Win32::UI::WindowsAndMessaging::{
        PRF_CLIENT, PRF_ERASEBKGND, PRF_NONCLIENT, WM_PRINT,
    };
    let (layout, parts) = with_drawn(shared, popup, |d| {
        let layout = d.layout.clone().scrolled(d.scroll);
        let c = &d.controls;
        let mut parts = vec![(c.title, Some(layout.title), true)];
        parts.push((c.message, layout.message, true));
        parts.push((c.check, layout.check, true));
        parts.extend(
            c.buttons
                .iter()
                .zip(&layout.buttons)
                .map(|(&b, &at)| (b, Some(at), false)),
        );
        (layout, parts)
    })?;
    let mut client = RECT::default();
    // SAFETY: plain query on the live dialog.
    unsafe { GetClientRect(popup, &mut client) }.ok()?;
    super::capture::draw_into(client.right, client.bottom, |dc| {
        paint(shared, popup, dc);
        for (hwnd, at, upper) in parts {
            let Some(at) = at.filter(|_| !hwnd.0.is_null()) else {
                continue;
            };
            let (top, bottom) = if upper {
                let view = layout.viewport;
                let top = (view.y - at.y).clamp(0, at.h);
                (top, (view.bottom() - at.y).clamp(top, at.h))
            } else {
                (0, at.h)
            };
            if bottom <= top || at.w <= 0 {
                continue;
            }
            // SAFETY: a memory DC and bitmap for the control, released
            // here; the control prints into it, over the card behind it.
            unsafe {
                let part = CreateCompatibleDC(Some(dc));
                let bitmap = CreateCompatibleBitmap(dc, at.w, at.h);
                let old = SelectObject(part, HGDIOBJ(bitmap.0));
                let _ = BitBlt(part, 0, 0, at.w, at.h, Some(dc), at.x, at.y, SRCCOPY);
                SendMessageW(
                    hwnd,
                    WM_PRINT,
                    Some(WPARAM(part.0 as usize)),
                    Some(LPARAM(
                        (PRF_CLIENT | PRF_ERASEBKGND | PRF_NONCLIENT) as isize,
                    )),
                );
                let _ = BitBlt(
                    dc,
                    at.x,
                    at.y + top,
                    at.w,
                    bottom - top,
                    Some(part),
                    0,
                    top,
                    SRCCOPY,
                );
                SelectObject(part, old);
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(part);
            }
        }
    })
}

/// Paint the dialog: the dimmed window and the card (`Block`, `BlockApp`),
/// or the card alone; the controls paint themselves.
fn paint(shared: &Shared, popup: HWND, hdc: HDC) {
    let Some((layout, palette, snapshot, size, blocking, dpi, style)) =
        with_drawn(shared, popup, |d| {
            (
                d.layout.clone().scrolled(d.scroll),
                d.palette,
                d.gdi.snapshot,
                d.gdi.snapshot_size,
                d.blocking,
                d.gdi.dpi,
                d.style,
            )
        })
    else {
        return;
    };
    let c = colors_in(shared, palette);
    let s = dpi as f32 / 96.0;
    let mut client = RECT::default();
    // SAFETY: plain query on the live dialog.
    unsafe {
        let _ = GetClientRect(popup, &mut client);
    }
    let (w, h) = (client.right, client.bottom);
    if w <= 0 || h <= 0 {
        return;
    }
    // SAFETY: an off-screen bitmap and DC for this paint, released below.
    unsafe {
        let dc = CreateCompatibleDC(Some(hdc));
        let bitmap = CreateCompatibleBitmap(hdc, w, h);
        let old = SelectObject(dc, HGDIOBJ(bitmap.0));
        if blocking && !snapshot.0.is_null() {
            let from = CreateCompatibleDC(Some(hdc));
            let was = SelectObject(from, HGDIOBJ(snapshot.0));
            let _ = BitBlt(
                dc,
                0,
                0,
                size.0.min(w),
                size.1.min(h),
                Some(from),
                0,
                0,
                SRCCOPY,
            );
            SelectObject(from, was);
            let _ = DeleteDC(from);
        }
        let card = layout.card;
        let radius = (CORNER * s).round();
        let mut marks = Vec::new();
        if blocking {
            marks.push(Mark::Fill {
                rect: rect_f(Area { x: 0, y: 0, w, h }),
                radius: 0.0,
                color: if snapshot.0.is_null() {
                    composite(c.smoke, palette.face())
                } else {
                    c.smoke
                },
            });
            // A soft shadow: rings fading out from the card.
            for i in 1..=8 {
                let grow = (i as f32 * s).round() as i32;
                marks.push(Mark::Fill {
                    rect: rect_f(Area {
                        x: card.x - grow,
                        y: card.y - grow + (2.0 * s) as i32,
                        w: card.w + 2 * grow,
                        h: card.h + 2 * grow,
                    }),
                    radius: radius + grow as f32,
                    color: Rgba::new(0, 0, 0, 6),
                });
            }
        }
        // The card: the upper part, then the command area squared off at
        // its top, then the line between them and the outline.
        marks.push(Mark::Fill {
            rect: rect_f(card),
            radius,
            color: c.top,
        });
        marks.push(Mark::Fill {
            rect: rect_f(Area {
                h: card.bottom() - layout.command.y,
                y: layout.command.y,
                ..card
            }),
            radius,
            color: c.base,
        });
        marks.push(Mark::Fill {
            rect: rect_f(Area {
                y: layout.command.y,
                h: (radius as i32).min(layout.command.h),
                ..card
            }),
            radius: 0.0,
            color: c.base,
        });
        let line = layout.command.y as f32 + 0.5;
        marks.push(Mark::Line {
            from: (card.x as f32, line),
            to: (card.right() as f32, line),
            color: c.stroke,
            width: 1.0,
        });
        marks.push(Mark::Outline {
            rect: rect_f(card),
            radius,
            color: c.stroke,
            width: 1.0,
        });
        // The style's icon before the title, stroked as the bundled set is
        // (2 at 24 points), while it is scrolled into view.
        if layout.shows(layout.icon) {
            let (icon, color) = style_icon(&c, style);
            marks.push(Mark::Icon {
                rect: rect_f(layout.icon),
                path: aluminium_core::view::fallback_path(icon),
                color,
                width: (2.0 * s).max(1.0),
            });
        }
        // Scrolling, a thin thumb along the upper part's right edge shows
        // where.
        if layout.overflow > 0 && layout.viewport.h > 0 {
            let view = layout.viewport;
            let inset = (4.0 * s).round() as i32;
            let track = view.h - 2 * inset;
            let thumb = (track * view.h / (view.h + layout.overflow)).max((16.0 * s) as i32);
            let scroll = with_drawn(shared, popup, |d| d.scroll).unwrap_or(0);
            let at = (track - thumb) * scroll / layout.overflow;
            let width = (3.0 * s).round().max(2.0);
            marks.push(Mark::Fill {
                rect: rect_f(Area {
                    x: view.right() - inset - width as i32,
                    y: view.y + inset + at,
                    w: width as i32,
                    h: thumb,
                }),
                radius: width / 2.0,
                color: c.check_stroke,
            });
        }
        let _ = paint_marks(shared, dc, &client, &marks);
        let _ = BitBlt(hdc, 0, 0, w, h, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(dc);
    }
}

/// Draw a button or the check box (`NM_CUSTOMDRAW`, before it paints).
fn paint_control(shared: &Shared, popup: HWND, draw: &NMCUSTOMDRAW) {
    let Some((palette, dpi, default, check, font, label, role)) = with_drawn(shared, popup, |d| {
        let id = draw.hdr.idFrom as i32;
        let default = d.default.is_some_and(|i| FIRST_BUTTON + i as i32 == id);
        let check = id == CHECK_ID;
        let button = usize::try_from(id - FIRST_BUTTON)
            .ok()
            .and_then(|i| d.buttons.get(i));
        let label = if check {
            d.suppression.as_ref().map(|s| s.title.clone())
        } else {
            button.map(|b| b.title.clone())
        };
        let role = button.map_or(ButtonRole::Normal, |b| b.role);
        (
            d.palette,
            d.gdi.dpi,
            default,
            check,
            d.gdi.body_font,
            label,
            role,
        )
    }) else {
        return;
    };
    let label = label.unwrap_or_default();
    let c = colors_in(shared, palette);
    let s = dpi as f32 / 96.0;
    let state = draw.uItemState;
    let (hot, pressed) = (state.0 & CDIS_HOT.0 != 0, state.0 & CDIS_SELECTED.0 != 0);
    // The focus visual only where the keyboard put the focus.
    // SAFETY: a plain query of a live control.
    let cues = unsafe { SendMessageW(draw.hdr.hwndFrom, WM_QUERYUISTATE, None, None) }.0 as u32;
    let focused = state.0 & CDIS_FOCUS.0 != 0 && cues & UISF_HIDEFOCUS == 0;
    let rc = draw.rc;
    let whole = Area {
        x: 0,
        y: 0,
        w: rc.right - rc.left,
        h: rc.bottom - rc.top,
    };
    let mut marks = Vec::new();
    let (text_rect, text_color, format) = if check {
        let checked =
            // SAFETY: a plain query of the live check box.
            unsafe { SendMessageW(draw.hdr.hwndFrom, BM_GETCHECK, None, None) }.0 == 1;
        marks.push(Mark::Fill {
            rect: rect_f(whole),
            radius: 0.0,
            color: c.top,
        });
        let side = (CHECK_BOX * s).round() as i32;
        let b = Area {
            x: 0,
            y: (whole.h - side) / 2,
            w: side,
            h: side,
        };
        let radius = (4.0 * s).round();
        if checked {
            let fill = if pressed || hot {
                c.accent_hover
            } else {
                c.accent
            };
            marks.push(Mark::Fill {
                rect: rect_f(b),
                radius,
                color: fill,
            });
            let ink = crate::logic::text_on(fill);
            let (x, y, u) = (b.x as f32, b.y as f32, side as f32 / 20.0);
            let width = (1.5 * s).max(1.0);
            marks.push(Mark::Line {
                from: (x + 5.0 * u, y + 10.5 * u),
                to: (x + 8.5 * u, y + 14.0 * u),
                color: ink,
                width,
            });
            marks.push(Mark::Line {
                from: (x + 8.5 * u, y + 14.0 * u),
                to: (x + 15.0 * u, y + 6.5 * u),
                color: ink,
                width,
            });
        } else {
            marks.push(Mark::Fill {
                rect: rect_f(b),
                radius,
                color: if hot {
                    composite(c.check_fill, c.check_fill)
                } else {
                    c.check_fill
                },
            });
            marks.push(Mark::Outline {
                rect: rect_f(b),
                radius,
                color: c.check_stroke,
                width: 1.0,
            });
        }
        let lead = side + (CHECK_LABEL_GAP * s).round() as i32;
        (
            RECT {
                left: lead,
                top: 0,
                right: whole.w,
                bottom: whole.h,
            },
            c.text,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        )
    } else {
        marks.push(Mark::Fill {
            rect: rect_f(whole),
            radius: 0.0,
            color: c.base,
        });
        let (fill, label_color) = button_paint(&c, default, role, hot, pressed);
        let radius = (4.0 * s).round();
        marks.push(Mark::Fill {
            rect: rect_f(whole),
            radius,
            color: fill,
        });
        let outline = if default {
            c.accent_stroke
        } else {
            Some(c.button_stroke)
        };
        if let Some(color) = outline {
            marks.push(Mark::Outline {
                rect: rect_f(whole),
                radius,
                color,
                width: 1.0,
            });
        }
        (
            RECT {
                left: 0,
                top: 0,
                right: whole.w,
                bottom: whole.h,
            },
            label_color,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        )
    };
    if focused {
        marks.push(Mark::Focus {
            rect: rect_f(whole),
            radii: CornerRadii::all((4.0 * s).round()),
            ring: super::draw::Ring::fluent(palette, dpi),
        });
    }
    let client = RECT {
        left: 0,
        top: 0,
        right: whole.w,
        bottom: whole.h,
    };
    let _ = paint_marks(shared, draw.hdc, &client, &marks);
    draw_label(draw.hdc, font, &label, text_rect, text_color, format);
}

/// The text colours and background of the title and the message.
fn static_colors(shared: &Shared, popup: HWND, hdc: HDC) -> Option<LRESULT> {
    let (top, text) = with_drawn(shared, popup, |d| {
        let c = colors(d.palette);
        (c.top, c.text)
    })?;
    let brush = {
        let mut alerts = shared.alerts.try_borrow_mut().ok()?;
        let d = alerts.drawn.iter_mut().find(|d| d.popup == popup)?;
        if d.gdi.text_brush_color != Some(top) {
            if !d.gdi.text_brush.0.is_null() {
                // SAFETY: the alert's previous brush, selected nowhere.
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(d.gdi.text_brush.0));
                }
            }
            // SAFETY: a plain brush, released with the alert.
            d.gdi.text_brush = unsafe { CreateSolidBrush(super::util::colorref(top)) };
            d.gdi.text_brush_color = Some(top);
        }
        d.gdi.text_brush
    };
    // SAFETY: the control's DC for this paint.
    unsafe {
        SetTextColor(hdc, super::util::colorref(text));
        SetBkColor(hdc, super::util::colorref(top));
    }
    Some(LRESULT(brush.0 as isize))
}

/// Whether `hwnd` is a drawn alert's dialog.
pub(super) fn is_popup(shared: &Shared, hwnd: HWND) -> bool {
    with_drawn(shared, hwnd, |_| ()).is_some()
}

/// The drawn alert's dialog a message is for, if it is for one.
pub(super) fn popup_of(shared: &Shared, msg: &MSG) -> Option<HWND> {
    if msg.hwnd.0.is_null() {
        return None;
    }
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};
    // SAFETY: plain query.
    let root = unsafe { GetAncestor(msg.hwnd, GA_ROOT) };
    is_popup(shared, root).then_some(root)
}

/// A key for drawn alert `popup`, from the app's loop. Return is dropped on
/// a `Destructive` button, which only Space or a click presses, and in an
/// alert with no `Default` one, unless the user has moved the focus to a
/// button with the keyboard: nothing is chosen at first. Otherwise the dialog
/// manager takes the key (Tab, the arrows, Space, Return, Escape). Whether it
/// was dealt with, so the loop does not dispatch it.
///
/// The repeats of a held key answer nothing: its press was for what was there
/// before, a button that opened the alert or another alert.
pub(super) fn route_key(shared: &Rc<Shared>, popup: HWND, msg: &MSG) -> bool {
    if msg.message != WM_KEYUP && msg.lParam.0 & REPEATED != 0 {
        // A `WM_CHAR` of them has the same number.
        let key = VIRTUAL_KEY(msg.wParam.0 as u16);
        if matches!(key, VK_RETURN | VK_ESCAPE | VK_SPACE) {
            return true;
        }
    }
    if msg.message == WM_KEYDOWN && scroll_key(shared, popup, msg.wParam.0 as u16) {
        return true;
    }
    let enter = match msg.message {
        WM_KEYDOWN => msg.wParam.0 == usize::from(VK_RETURN.0),
        WM_CHAR => msg.wParam.0 == 0x0D,
        _ => false,
    };
    // SAFETY: a plain query of the control the key is for.
    let on = unsafe { GetDlgCtrlID(msg.hwnd) };
    let nothing = with_drawn(shared, popup, |d| {
        let on = usize::try_from(on - FIRST_BUTTON).ok();
        let on = on.and_then(|i| d.buttons.get(i)).map(|b| b.role);
        let chosen = on.is_some() && d.moved.get();
        on == Some(ButtonRole::Destructive) || (d.default.is_none() && !chosen)
    });
    if enter && nothing.unwrap_or(true) {
        return true;
    }
    // SAFETY: msg came from this thread's queue; popup is a live dialog; the
    // rest are plain queries.
    unsafe {
        let focus = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
        let was = focus();
        let taken = IsDialogMessageW(popup, msg).as_bool();
        if msg.message == WM_KEYDOWN && focus() != was {
            with_drawn(shared, popup, |d| d.moved.set(true));
        }
        taken
    }
}

/// Page Up, Page Down, Home and End scroll an alert too tall for its
/// window (none of its controls takes them); `false` for other keys, or
/// when nothing scrolls.
fn scroll_key(shared: &Rc<Shared>, popup: HWND, vk: u16) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_END, VK_HOME, VK_NEXT, VK_PRIOR};
    let Some((scroll, overflow, page)) = with_drawn(shared, popup, |d| {
        let line = (20 * d.gdi.dpi.max(96) / 96) as i32;
        (
            d.scroll,
            d.layout.overflow,
            (d.layout.viewport.h - line).max(line),
        )
    }) else {
        return false;
    };
    if overflow == 0 {
        return false;
    }
    let to = match VIRTUAL_KEY(vk) {
        VK_NEXT => scroll + page,
        VK_PRIOR => scroll - page,
        VK_HOME => 0,
        VK_END => overflow,
        _ => return false,
    };
    scroll_to(shared, popup, to);
    true
}

/// The mouse wheel over an alert too tall for its window scrolls it:
/// three lines a notch, as Windows sets by default.
fn wheel(shared: &Rc<Shared>, popup: HWND, wparam: WPARAM) {
    let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
    let Some((scroll, line)) = with_drawn(shared, popup, |d| {
        (d.scroll, (20 * d.gdi.dpi.max(96) / 96) as i32)
    }) else {
        return;
    };
    scroll_to(shared, popup, scroll - delta * 3 * line / 120);
}

/// Window `owner` moved, was resized or changed its DPI or palette: its
/// alerts follow.
pub(super) fn owner_changed(shared: &Rc<Shared>, owner: HWND) {
    let popups: Vec<HWND> = match shared.alerts.try_borrow() {
        Ok(alerts) => alerts
            .drawn
            .iter()
            .filter(|d| d.owner == owner)
            .map(|d| d.popup)
            .collect(),
        Err(_) => return,
    };
    for popup in popups {
        place(shared, popup, true);
    }
}

/// After a batch that changed the content of the windows in `touched`:
/// what the app changed under a blocking alert over one of them shows in
/// its backdrop, and a changed palette in the alert. An alert over another
/// window, or after a batch that changed nothing, prints nothing: a print
/// is the whole window.
pub(super) fn refresh(shared: &Rc<Shared>, touched: &[WindowId]) {
    let popups: Vec<(HWND, HWND, bool)> = match shared.alerts.try_borrow() {
        Ok(alerts) => alerts
            .drawn
            .iter()
            .filter(|d| touched.contains(&d.window))
            .map(|d| (d.popup, d.owner, d.blocking))
            .collect(),
        Err(_) => return,
    };
    for (popup, owner, blocking) in popups {
        if blocking {
            let mut client = RECT::default();
            // SAFETY: plain query on a live window.
            unsafe {
                let _ = GetClientRect(owner, &mut client);
            }
            let size = (client.right, client.bottom);
            let printed = print_client(owner, size);
            if let Ok(mut alerts) = shared.alerts.try_borrow_mut() {
                if let Some(d) = alerts.drawn.iter_mut().find(|d| d.popup == popup) {
                    let old = std::mem::replace(&mut d.gdi.snapshot, printed);
                    d.gdi.snapshot_size = size;
                    if !old.0.is_null() {
                        // SAFETY: the previous snapshot, selected nowhere.
                        unsafe {
                            let _ = DeleteObject(HGDIOBJ(old.0));
                        }
                    }
                }
            }
        }
        place(shared, popup, false);
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: how many times a drawn alert has printed its window.
    pub(super) static PRINTS: Cell<usize> = const { Cell::new(0) };
}

/// Whether an alert the core sent with `presentation` is drawn here.
pub(super) fn draws(presentation: aluminium_core::protocol::AlertPresentation) -> bool {
    #[cfg(test)]
    if TASK_DIALOGS.get() {
        return false;
    }
    presentation == aluminium_core::protocol::AlertPresentation::InWindow
}

#[cfg(test)]
thread_local! {
    /// Tests: every alert is the task dialog, as when the core sends
    /// `Native` ([`TaskDialogs`]).
    static TASK_DIALOGS: Cell<bool> = const { Cell::new(false) };
}

/// Tests: while alive, this thread's alerts are task dialogs, as if the
/// core had sent `AlertPresentation::Native` for each, so the alert tests
/// run against both presentations.
#[cfg(test)]
pub(super) struct TaskDialogs;

#[cfg(test)]
impl TaskDialogs {
    pub(super) fn on() -> TaskDialogs {
        TASK_DIALOGS.set(true);
        TaskDialogs
    }
}

#[cfg(test)]
impl Drop for TaskDialogs {
    fn drop(&mut self) {
        TASK_DIALOGS.set(false);
    }
}

/// Tests: drawn alert `popup`'s layout, in its client coordinates, and
/// its controls: the title, the message, the check box and the buttons in
/// display order.
#[cfg(test)]
pub(super) fn parts_of(shared: &Shared, popup: HWND) -> Option<(CardLayout, Vec<HWND>)> {
    with_drawn(shared, popup, |d| {
        let c = &d.controls;
        let mut parts = vec![c.title, c.message, c.check];
        parts.extend(c.buttons.iter().copied());
        (d.layout.clone().scrolled(d.scroll), parts)
    })
}

/// The title of drawn alert `popup`.
pub(super) fn title_of(shared: &Shared, popup: HWND) -> Option<String> {
    with_drawn(shared, popup, |d| d.title.clone())
}

/// The non-blocking drawn alerts' dialogs.
pub(super) fn notice_popups(shared: &Shared) -> Vec<HWND> {
    let alerts = shared.alerts.borrow();
    alerts
        .drawn
        .iter()
        .filter(|d| !d.blocking)
        .map(|d| d.popup)
        .collect()
}

/// The app quits: every drawn alert goes, unreported.
pub(super) fn take_all_down(shared: &Rc<Shared>) {
    let popups: Vec<HWND> = shared
        .alerts
        .borrow()
        .drawn
        .iter()
        .map(|d| d.popup)
        .collect();
    for popup in popups {
        close(shared, popup, None);
    }
}

/// The button `pressed` (a button's id, or `IDCANCEL`) answers drawn alert
/// `popup`, unless something blocks it (an app-wide alert disabled it).
fn answer(shared: &Rc<Shared>, popup: HWND, pressed: i32) {
    // SAFETY: plain query on the live dialog.
    if !unsafe { IsWindowEnabled(popup) }.as_bool() {
        return;
    }
    let Some((button, check, shown)) = with_drawn(shared, popup, |d| {
        (
            alerts::reported_button(&d.buttons, pressed),
            d.controls.check,
            d.suppression.is_some(),
        )
    }) else {
        return;
    };
    let suppressed = shown
        && !check.0.is_null()
        // SAFETY: a plain query of the live check box.
        && unsafe { SendMessageW(check, BM_GETCHECK, None, None) }.0 == 1;
    close(shared, popup, Some((button, suppressed)));
}

/// End drawn alert `popup`: its window works again, the dialog goes, and
/// `answer`, if any, is reported (not when its window closed first).
fn close(shared: &Rc<Shared>, popup: HWND, answer: Option<(Option<usize>, bool)>) {
    let drawn = {
        let Ok(mut alerts) = shared.alerts.try_borrow_mut() else {
            return;
        };
        let Some(index) = alerts.drawn.iter().position(|d| d.popup == popup) else {
            return;
        };
        let drawn = alerts.drawn.remove(index);
        if alerts.dialog == Some(popup) {
            alerts.dialog = None;
        }
        drawn
    };
    // SAFETY: the alert's window (enabled before the dialog goes, so the
    // activation returns to it) and its dialog, if they still exist.
    unsafe {
        let _ = KillTimer(Some(popup), ANSWER_TIMER);
        if drawn.blocking && IsWindow(Some(drawn.owner)).as_bool() {
            let _ = EnableWindow(drawn.owner, drawn.owner_was_enabled);
        }
        if IsWindow(Some(popup)).as_bool() {
            if IsWindow(Some(drawn.owner)).as_bool() {
                super::cues::hand_on(popup, drawn.owner);
            }
            super::cues::closed();
            let _ = DestroyWindow(popup);
        }
    }
    if drawn.blocks_app {
        alerts::end_app_block(shared);
    }
    let (id, window, blocking) = (drawn.id, drawn.window, drawn.blocking);
    drop(drawn);
    alerts::drawn_closed(shared, id, window, blocking, answer);
}

unsafe extern "system" fn dialog_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    if msg == WM_INITDIALOG {
        // SAFETY: lparam is the raw Rc<Shared> `create_dialog` passed.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, lparam.0);
        }
        ADOPTED.set(true);
        return 0; // the focus is set when it shows
    }
    if msg == WM_NCDESTROY {
        return super::procs::guarded(None, || {
            // SAFETY: releases the reference taken at WM_INITDIALOG.
            unsafe { super::procs::handle_lifecycle::<Shared>(hwnd, msg, lparam) };
            LRESULT(0)
        })
        .0;
    }
    // SAFETY: the slot holds null or a live Rc<Shared> (WM_INITDIALOG).
    let Some(shared) = (unsafe { super::procs::shared_from::<Shared>(hwnd) }) else {
        return 0;
    };
    super::procs::guarded(Some(&shared), || {
        LRESULT(message(&shared, hwnd, msg, wparam, lparam).unwrap_or(0))
    })
    .0
}

/// Set a dialog message's result, for those whose result is not the
/// procedure's return value.
fn result(hwnd: HWND, value: isize) -> Option<isize> {
    // SAFETY: the dialog's own result slot.
    unsafe {
        SetWindowLongPtrW(hwnd, DWLP_MSGRESULT, value);
    }
    Some(1)
}

fn message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<isize> {
    match msg {
        WM_CHANGEUISTATE => {
            let refused = super::cues::refuse(hwnd, wparam, lparam)?;
            result(hwnd, refused.0)
        }
        WM_GETOBJECT => {
            let title = with_drawn(shared, hwnd, |d| d.title.clone())?;
            let value = super::drawn_alert_uia::get_object(hwnd, &title, wparam, lparam)?;
            result(hwnd, value.0)
        }
        WM_ERASEBKGND => Some(1),
        WM_GESTURENOTIFY | WM_GESTURE => {
            let now = with_drawn(shared, hwnd, |d| {
                (d.scroll, d.layout.overflow > 0, d.layout.viewport)
            });
            let (scroll, more, view) = now?;
            // Not the buttons below it, which stay where they are.
            let under = |at: POINT| super::pan::Under {
                more,
                scrolls: (view.x..view.right()).contains(&at.x)
                    && (view.y..view.bottom()).contains(&at.y),
            };
            let scroll = |by| Some(scroll_to(shared, hwnd, scroll + by));
            super::pan::in_popup(hwnd, msg, lparam, under, scroll)?;
            result(hwnd, 0)
        }
        WM_MOUSEWHEEL => {
            wheel(shared, hwnd, wparam);
            result(hwnd, 0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: this dialog's WM_PAINT; the DC is released by EndPaint.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                paint(shared, hwnd, hdc);
                let _ = EndPaint(hwnd, &ps);
            }
            Some(1)
        }
        WM_PRINTCLIENT => {
            paint(shared, hwnd, HDC(wparam.0 as *mut c_void));
            Some(1)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            static_colors(shared, hwnd, HDC(wparam.0 as *mut c_void)).map(|r| r.0)
        }
        WM_NOTIFY => {
            // SAFETY: for WM_NOTIFY, lparam points at an NMHDR.
            let header = unsafe { &*(lparam.0 as *const NMHDR) };
            if header.code != NM_CUSTOMDRAW {
                return None;
            }
            // SAFETY: NM_CUSTOMDRAW from a button carries an NMCUSTOMDRAW.
            let draw = unsafe { &*(lparam.0 as *const NMCUSTOMDRAW) };
            if draw.dwDrawStage != CDDS_PREPAINT {
                return result(hwnd, 0);
            }
            paint_control(shared, hwnd, draw);
            result(hwnd, CDRF_SKIPDEFAULT as isize)
        }
        WM_COMMAND => {
            let (id, code) = (
                (wparam.0 & 0xFFFF) as i32,
                ((wparam.0 >> 16) & 0xFFFF) as u32,
            );
            if id == CHECK_ID && code == BN_SETFOCUS {
                reveal_check(shared, hwnd);
                return Some(1);
            }
            if code != BN_CLICKED {
                return Some(1);
            }
            if id == CHECK_ID {
                // SAFETY: plain invalidation of the live check box.
                unsafe {
                    let _ = InvalidateRect(Some(HWND(lparam.0 as *mut c_void)), None, false);
                }
            } else if id == IDCANCEL.0 || id >= FIRST_BUTTON {
                answer(shared, hwnd, id);
            }
            // IDOK, the dialog manager's Return with no default: nothing.
            Some(1)
        }
        m if m == TDM_CLICK_BUTTON.0 as u32 => {
            answer(shared, hwnd, wparam.0 as i32);
            Some(1)
        }
        m if m == TDM_CLICK_VERIFICATION.0 as u32 => {
            let check = with_drawn(shared, hwnd, |d| d.controls.check)?;
            // SAFETY: plain calls on the live check box.
            unsafe {
                SendMessageW(
                    check,
                    BM_SETCHECK,
                    Some(WPARAM(wparam.0 & 1)),
                    Some(LPARAM(0)),
                );
                if lparam.0 != 0 {
                    let _ = SetFocus(Some(check));
                }
                let _ = InvalidateRect(Some(check), None, false);
            }
            Some(1)
        }
        DM_GETDEFID => {
            let default = with_drawn(shared, hwnd, |d| d.default).flatten();
            let value = default.map_or(0, |i| {
                ((DC_HASDEFID as isize) << 16) | (FIRST_BUTTON as isize + i as isize)
            });
            result(hwnd, value)
        }
        WM_TIMER if wparam.0 == ANSWER_TIMER => {
            // Posts only: the answer runs from the loop.
            with_drawn(shared, hwnd, |d| d.answering.tick(hwnd))?;
            Some(1)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 != WA_INACTIVE {
                let first = with_drawn(shared, hwnd, |d| {
                    (!d.focused.replace(true)).then_some(d.initial)
                })?;
                if let Some(Some(initial)) = first {
                    // SAFETY: a control of the live dialog.
                    unsafe {
                        let _ = SetFocus(Some(initial));
                    }
                    return Some(1);
                }
            }
            None
        }
        // It follows its window's DPI (`owner_changed`).
        WM_DPICHANGED => Some(1),
        WM_DESTROY => {
            // Taken down with its window, or by the session: unreported.
            close(shared, hwnd, None);
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod wave5_look_tests {
    use super::*;

    #[test]
    fn more_contrast_outlines_every_part_in_the_text_colour() {
        for palette in [Palette::Light, Palette::Dark] {
            let plain = colors(palette);
            assert_eq!(plain.accent_stroke, None, "{palette:?}");
            assert_ne!(plain.stroke, plain.text, "{palette:?}");
            let c = more_contrast(colors(palette), palette, true);
            assert_eq!(c.stroke, c.text, "{palette:?}");
            assert_eq!(c.button_stroke, c.text, "{palette:?}");
            assert_eq!(c.check_stroke, c.text, "{palette:?}");
            assert_eq!(c.accent_stroke, Some(c.text), "{palette:?}");
            // Without the setting nothing changes.
            let same = more_contrast(colors(palette), palette, false);
            assert_eq!(same.stroke, plain.stroke, "{palette:?}");
        }
    }

    #[test]
    fn a_destructive_button_is_labelled_in_the_critical_colour() {
        for palette in [Palette::Light, Palette::Dark] {
            let c = colors(palette);
            let (_, label) = button_colors(&c, false, false, false);
            assert_eq!(role_label(&c, ButtonRole::Destructive, label), c.critical);
            assert_eq!(role_label(&c, ButtonRole::Cancel, label), label);
            assert_eq!(role_label(&c, ButtonRole::Normal, label), label);
        }
    }

    /// The pair the painter gets for a destructive button keeps each
    /// fill's system foreground in Windows 11's four contrast themes, at
    /// rest, hot and pressed (review r1 #3), and reads at 4.5:1 in Fluent's
    /// look as well.
    #[test]
    fn a_destructive_button_keeps_the_contrast_themes_foreground() {
        let hex = |v: u32| Rgba::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        // Aquatic, Desert, Dusk and Night sky: window, text, highlight,
        // highlight text, button face, button text.
        let themes = [
            (
                "Aquatic",
                [0x202020, 0xFFFFFF, 0x8EE3F0, 0x263B50, 0x202020, 0xFFFFFF],
            ),
            (
                "Desert",
                [0xFFFAEF, 0x3D3D3D, 0x903909, 0xFFF5E3, 0xFFFAEF, 0x3D3D3D],
            ),
            (
                "Dusk",
                [0x2D3236, 0xB6F6F0, 0xA1BFDE, 0x212D3B, 0x2D3236, 0xB6F6F0],
            ),
            (
                "Night sky",
                [0x000000, 0xFFFFFF, 0xD6B4FD, 0x2B2B2B, 0x000000, 0xFFEE32],
            ),
        ];
        let states = [(false, false), (true, false), (true, true)];
        for (name, [window, window_text, highlight, highlight_text, face, text]) in themes {
            let c = high_contrast_colors(SystemColors {
                window: hex(window),
                window_text: hex(window_text),
                highlight: hex(highlight),
                highlight_text: hex(highlight_text),
                button_face: hex(face),
                button_text: hex(text),
            });
            for (hot, pressed) in states {
                let (fill, label) = button_paint(&c, false, ButtonRole::Destructive, hot, pressed);
                let system = if hot || pressed {
                    hex(highlight_text)
                } else {
                    hex(text)
                };
                assert_eq!(label, system, "{name} hot {hot} pressed {pressed}");
                let ratio = crate::logic::contrast_ratio(label, fill);
                assert!(
                    ratio >= 4.5,
                    "{name} hot {hot}: {label:?} on {fill:?} is {ratio:.2}"
                );
            }
        }
        for palette in [Palette::Light, Palette::Dark] {
            let c = colors(palette);
            for (hot, pressed) in states {
                let (fill, label) = button_paint(&c, false, ButtonRole::Destructive, hot, pressed);
                assert_eq!(label, c.critical, "{palette:?}");
                let ratio = crate::logic::contrast_ratio(label, fill);
                assert!(ratio >= 4.5, "{palette:?} hot {hot}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn dark_accent_fills_match_the_alerts_default_button() {
        use super::super::palette::{system_rgba, ACCENT_OVERRIDE};
        use aluminium_core::protocol::SystemColor;
        // A fixed seed, Windows' default blue, not the machine's accent
        // (review r1 minor: the result followed the runner's setting).
        ACCENT_OVERRIDE.with(|a| a.set(Some(Rgba::rgb(0, 120, 212))));
        let dark = system_rgba(SystemColor::Accent, Palette::Dark);
        assert_eq!(colors(Palette::Dark).accent, dark);
        assert_eq!(dark, Rgba::rgb(0x66, 0xAE, 0xE5), "40% white over the seed");
        assert_eq!(
            system_rgba(SystemColor::TextOnAccent, Palette::Dark),
            Rgba::rgb(0, 0, 0),
            "the light accent shade takes black text"
        );
        ACCENT_OVERRIDE.with(|a| a.set(None));
    }

    /// Whatever the user's accent, the dark appearance's accent fill and
    /// the text on it read (4.5:1), and the alert's Default button uses
    /// that fill.
    #[test]
    fn text_on_the_dark_accent_fill_reads_whatever_the_accent() {
        use super::super::palette::{system_rgba, ACCENT_OVERRIDE};
        use aluminium_core::protocol::SystemColor;
        for seed in [
            Rgba::rgb(0, 120, 212),
            Rgba::rgb(255, 215, 0),
            Rgba::rgb(0, 0, 0),
            Rgba::rgb(255, 255, 255),
            Rgba::rgb(136, 23, 152),
            Rgba::rgb(0, 204, 106),
            Rgba::rgb(128, 128, 128),
            Rgba::rgb(232, 17, 35),
        ] {
            ACCENT_OVERRIDE.with(|a| a.set(Some(seed)));
            let fill = system_rgba(SystemColor::Accent, Palette::Dark);
            assert_eq!(colors(Palette::Dark).accent, fill, "{seed:?}");
            let text = system_rgba(SystemColor::TextOnAccent, Palette::Dark);
            let ratio = crate::logic::contrast_ratio(text, fill);
            assert!(ratio >= 4.5, "{seed:?}: {text:?} on {fill:?} is {ratio:.2}");
        }
        ACCENT_OVERRIDE.with(|a| a.set(None));
    }
}
