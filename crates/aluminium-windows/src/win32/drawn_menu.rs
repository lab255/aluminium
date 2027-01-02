//! Menus drawn by the backend (`MenuPresentation::Drawn`, the default on
//! Windows): WinUI's `MenuFlyout`, in the theme of the place it opens from,
//! for context menus, status items' menus and the command bar's overflow.
//! The native menus (`menus.rs`, `tray.rs`, `command_bar.rs`) stay for
//! `MenuPresentation::Native`, and report exactly the same.
//!
//! * **What it is.** A layered popup window per level, owned by the window
//!   it opens from and never activated: the owner stays the active window
//!   and the focus stays on the control that had it, so `Copy` still copies
//!   from it. One menu is open at a time on a thread.
//! * **No loop of its own.** The app's loop runs it: [`filter`] sees every
//!   message before it is dispatched and takes the pointer's and the
//!   keyboard's while a menu is open. Inside somebody else's modal loop (a
//!   task dialog over another window) a `WH_GETMESSAGE` hook asks the same
//!   question, for as long as the menu is open.
//! * **A snapshot.** It keeps the menu it was opened with: a choice reports
//!   the item it showed, whatever the app did to it since. Its colours are
//!   not one: [`refresh`] paints it again when the theme or the contrast
//!   theme changes under it.
//! * **How it ends.** Chosen from, dismissed (Escape, Alt, F10 or the Menu
//!   key, a press outside it, its owner deactivated, moved, resized,
//!   disabled by an alert or closed), or taken down unreported by the core.
//!   Every way goes through [`close`], which takes the menu out of the
//!   session first, then gives the focus back, then reports: what the app
//!   does in its handler never meets a menu half gone.
//! * **A press outside** also does what it does without a menu, as with a
//!   native one, except on the "…" button the menu hangs from.
//! * **Web views.** A page's keys go to the browser's process, so while a
//!   menu is open the window has the focus in its place, and the page gets
//!   it back ([`Borrowed`]).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use aluminium_core::inspect::WindowCapture;
use aluminium_core::protocol::{
    ColorValue, Icon, MenuItemStyle, NativeMenu, NativeMenuEntry, NativeMenuItem, Rgba,
    StatusItemId, ToolbarItemId, WidgetId, WindowId,
};
use aluminium_core::theme::{MenuItemLook, MenuLook, ThemePlace};

use super::appearance;
use super::draw::{paint_marks, Mark};
use super::driver_menus::MenuPick;
use super::fonts::{make_font, Font};
use super::line::Lent;
use super::palette::{self, composite, Palette};
use super::state::Shared;
use super::util::{colorref, key, signed_x, signed_y, wheel_delta, wide};
use crate::alert_layout::Area;
use crate::drawn_menu_logic::{
    self as logic, item_of, submenu_of, Anchor, Canvas, Layout, Move, RowKind, Shadow, Spot, View,
};
use crate::logic::to_px;
use crate::menu_logic::shortcut_text;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, DrawTextW,
    GdiFlush, GetMonitorInfoW, IntersectClipRect, MonitorFromPoint, MonitorFromWindow,
    SelectClipRgn, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DT_CALCRECT,
    DT_END_ELLIPSIS, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HBITMAP, HDC, HGDIOBJ,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, TRANSPARENT,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::Ime::ImmGetVirtualKey;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetCapture, GetFocus, GetKeyState, GetKeyboardLayout, GetKeyboardState,
    IsWindowEnabled, ReleaseCapture, SetCapture, SetFocus, ToUnicodeEx, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VIRTUAL_KEY, VK_APPS, VK_DOWN, VK_END, VK_ESCAPE, VK_F10, VK_HOME, VK_LBUTTON,
    VK_LEFT, VK_MENU, VK_NEXT, VK_PACKET, VK_PRIOR, VK_PROCESSKEY, VK_RETURN, VK_RIGHT, VK_SPACE,
    VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DestroyWindow, EndMenu, GetCursorPos, IsWindowVisible,
    KillTimer, LoadCursorW, PostMessageW, RegisterWindowMessageW, SetCursor, SetForegroundWindow,
    SetTimer, SetWindowsHookExW, ShowWindow, SystemParametersInfoW, TranslateMessage,
    UnhookWindowsHookEx, UpdateLayeredWindow, CWPSTRUCT, HHOOK, HTCLIENT, HTTRANSPARENT, IDC_ARROW,
    MA_NOACTIVATE, MSG, PM_REMOVE, SPI_GETMENUSHOWDELAY, SW_SHOWNOACTIVATE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, ULW_ALPHA, WH_CALLWNDPROC, WH_GETMESSAGE,
    WM_CAPTURECHANGED, WM_CHAR, WM_DESTROY, WM_GESTURE, WM_GESTURENOTIFY, WM_GETOBJECT, WM_KEYDOWN,
    WM_KEYFIRST, WM_KEYLAST, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEFIRST, WM_MOUSEHWHEEL, WM_MOUSELAST, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCHITTEST, WM_NCMOUSEMOVE, WM_NCXBUTTONDBLCLK, WM_NULL, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SETCURSOR, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

/// The popups' class.
pub(super) const MENU_CLASS: PCWSTR = w!("AluminiumMenu");
/// The timer that opens the submenu under the pointer, or closes the one it
/// left.
const HOVER_TIMER: usize = 1;
/// The timer that scrolls while the pointer is on a strip.
const SCROLL_TIMER: usize = 2;
const SCROLL_EVERY_MS: u32 = 40;
/// Bit 30 of a key message's `lParam`: the key was down already.
const REPEATED: isize = 1 << 30;

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// The drawn menus of one session.
#[derive(Default)]
pub(super) struct DrawnMenus {
    open: Option<Open>,
    /// The keys whose press a menu took: their repeats and their release
    /// are not the app's either, though the menu is gone by then.
    taken: Vec<u16>,
    /// Numbers the popups, for UI Automation.
    next_level: u32,
    /// Test driver sessions only: whether a helper is choosing from a menu
    /// ([`answer`]); its request belongs to the opening ([`Open::answering`]).
    helper: Option<Arc<AtomicBool>>,
    /// The titles of the context menu opened last, for a test driver.
    last: Option<Vec<String>>,
}

/// What a menu opens for: who hears how it ends.
pub(super) enum Purpose {
    Context {
        id: WidgetId,
        window: WindowId,
        opening: u64,
    },
    Status(StatusItemId),
    /// The items as the menu lists them: item `n` of the menu has the id
    /// `n` + 1.
    Overflow {
        window: WindowId,
        items: Vec<ToolbarItemId>,
        /// The "…" button on the screen.
        button: Area,
    },
    /// A menu of the drawn menu bar (`drawn_menu_bar.rs`), under its title
    /// in the window's strip: "…" for the titles that did not fit.
    Bar {
        window: WindowId,
        slot: crate::menu_bar_logic::Slot,
    },
}

pub(super) struct Request {
    pub(super) purpose: Purpose,
    pub(super) menu: NativeMenu,
    /// The window the menu belongs to: a top-level window of the session,
    /// or the tray's.
    pub(super) owner: HWND,
    pub(super) anchor: Anchor,
    /// Opened with the keyboard: its first item is highlighted.
    pub(super) keyboard: bool,
    /// How a test driver answers it; `None` leaves it to the user.
    pub(super) answer: Option<Option<Vec<MenuPick>>>,
}

/// How a menu ends.
pub(super) enum End {
    Chosen(NativeMenuItem),
    Dismissed,
    /// Taken down by the core, which does not hear of it.
    Silent,
}

struct Open {
    purpose: Purpose,
    owner: HWND,
    look: Look,
    work: Area,
    dpi: u32,
    font: Font,
    /// The menu, then each submenu open from the one before.
    levels: Vec<Level>,
    /// The level the keyboard is in.
    active: usize,
    /// A button went down in the menu.
    pressed: bool,
    /// Where the pointer was last, on the screen.
    pointer: POINT,
    /// What the pointer rests on, waiting for [`HOVER_TIMER`]: a level and
    /// a row of it, if any can be highlighted there.
    resting: Option<(usize, Option<usize>)>,
    borrowed: Option<Lent>,
    /// How it is about to end, decided where it could not be closed
    /// ([`end_soon`]).
    ending: Option<End>,
    /// The key presses it took, for the test driver's helper.
    keys: usize,
    /// The test driver's helper choosing from this opening, if any: it
    /// ends with the opening.
    answering: Option<Arc<Answering>>,
    _hook: Hook,
}

struct Level {
    popup: Popup,
    number: u32,
    menu: NativeMenu,
    layout: Layout,
    /// The menu on the screen, without its shadow.
    area: Area,
    scroll: i32,
    highlighted: Option<usize>,
    /// The row of the level before it that it opened from.
    from: Option<usize>,
    to_left: bool,
    /// The shadow at its size (`logic::shadow_mask`).
    shadow: Vec<u8>,
    /// The picture its window was last given (`UpdateLayeredWindow`), and
    /// where: what is on the screen, which a test driver's capture reads
    /// (Windows has no call that reads a layered window's picture back).
    shown: Option<(Picture, (i32, i32))>,
}

impl Level {
    fn view(&self) -> View {
        self.layout.view(self.area.h, self.scroll)
    }

    fn row_area(&self, row: usize) -> Area {
        self.layout
            .row_area(row, &self.view())
            .offset(self.area.x, self.area.y)
    }
}

/// How the menu looks, and what the system's colours are there.
#[derive(Clone, PartialEq, Debug)]
struct Look {
    menu: MenuLook,
    palette: Palette,
    colors: Colors,
}

/// Every colour as it is painted. Kept with the look so that a change of a
/// contrast theme's own colours, which leaves the look as it was, shows.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Colors {
    background: Rgba,
    border: Rgba,
    separator: Rgba,
    rest: ItemColors,
    highlighted: ItemColors,
    pressed: ItemColors,
    disabled: ItemColors,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct ItemColors {
    fill: Option<Rgba>,
    text: Rgba,
    secondary: Rgba,
    destructive: Rgba,
}

/// A popup window, destroyed with its level.
struct Popup(HWND);

impl Drop for Popup {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            // SAFETY: a window of this thread that the level owned.
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Inside another modal loop
// ---------------------------------------------------------------------------

thread_local! {
    /// How many messages `process_message` is delivering: more than none
    /// while a loop runs that is not the app's own.
    static DELIVERING: Cell<u32> = const { Cell::new(0) };
    /// The session whose menu is open on this thread.
    static SESSION: RefCell<Weak<Shared>> = const { RefCell::new(Weak::new()) };
}

/// Held while `process_message` delivers a message.
pub(super) struct Delivering;

impl Delivering {
    pub(super) fn enter() -> Self {
        DELIVERING.set(DELIVERING.get() + 1);
        Delivering
    }
}

impl Drop for Delivering {
    fn drop(&mut self) {
        DELIVERING.set(DELIVERING.get() - 1);
    }
}

/// The hooks of an open menu: the messages of loops other than the app's,
/// and the focus leaving a window of the thread, whichever it is.
struct Hook([HHOOK; 2]);

#[cfg(test)]
thread_local! {
    /// The menus' hooks installed and not removed, for the leak tests.
    static LIVE_HOOKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The menus' timers set and not killed, by window, for the leak tests.
    static LIVE_TIMERS: RefCell<Vec<(isize, usize)>> = const { RefCell::new(Vec::new()) };
}

/// The hooks the menus hold, and the timers they have running on windows
/// that are still there (a window's timers die with it).
#[cfg(test)]
pub(super) fn hooks_and_timers() -> (usize, usize) {
    use windows::Win32::UI::WindowsAndMessaging::IsWindow;
    let timers = LIVE_TIMERS.with(|t| {
        let mut t = t.borrow_mut();
        // SAFETY: a plain query.
        t.retain(|(hwnd, _)| unsafe { IsWindow(Some(HWND(*hwnd as *mut _))) }.as_bool());
        t.len()
    });
    (LIVE_HOOKS.with(std::cell::Cell::get), timers)
}

/// Set or kill timer `id` of `popup`, counted for the leak tests.
fn set_timer(popup: HWND, id: usize, ms: Option<u32>) {
    // SAFETY: a timer of our own window, which goes with it; killing an
    // absent one is harmless.
    unsafe {
        match ms {
            Some(ms) => {
                SetTimer(Some(popup), id, ms, None);
            }
            None => {
                let _ = KillTimer(Some(popup), id);
            }
        }
    }
    #[cfg(test)]
    LIVE_TIMERS.with(|t| {
        let mut t = t.borrow_mut();
        let key = (popup.0 as isize, id);
        t.retain(|k| *k != key);
        if ms.is_some() {
            t.push(key);
        }
    });
}

impl Hook {
    fn install(shared: &Rc<Shared>) -> Hook {
        SESSION.with(|s| *s.borrow_mut() = Rc::downgrade(shared));
        let install = |kind, procedure| {
            // SAFETY: a hook of this thread alone, whose procedure is in
            // this module.
            let hook = unsafe {
                SetWindowsHookExW(
                    kind,
                    Some(procedure),
                    None,
                    windows::Win32::System::Threading::GetCurrentThreadId(),
                )
            };
            let hook = hook.unwrap_or_default();
            #[cfg(test)]
            if !hook.0.is_null() {
                LIVE_HOOKS.with(|n| n.set(n.get() + 1));
            }
            hook
        };
        Hook([
            install(WH_GETMESSAGE, message_hook),
            install(WH_CALLWNDPROC, sent_hook),
        ])
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        SESSION.with(|s| *s.borrow_mut() = Weak::new());
        for hook in self.0.into_iter().filter(|hook| !hook.0.is_null()) {
            // SAFETY: our own hook, removed once.
            let _removed = unsafe { UnhookWindowsHookEx(hook) }.is_ok();
            #[cfg(test)]
            if _removed {
                LIVE_HOOKS.with(|n| n.set(n.get() - 1));
            }
        }
    }
}

unsafe extern "system" fn sent_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for this hook, lparam is the message being sent.
        let sent = unsafe { &*(lparam.0 as *const CWPSTRUCT) };
        if sent.message == WM_KILLFOCUS {
            if let Some(shared) = SESSION.with(|s| s.borrow().upgrade()) {
                focus_left(&shared);
            }
        }
    }
    // SAFETY: passes the hook's own arguments on.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn message_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // A message taken off the queue by a loop inside `process_message`:
    // the app's own loop asks `filter` itself.
    if code >= 0 && wparam.0 as u32 == PM_REMOVE.0 && DELIVERING.get() > 0 {
        let shared = SESSION.with(|s| s.borrow().upgrade());
        if let Some(shared) = shared {
            super::procs::guarded(Some(&shared), || {
                // SAFETY: for this hook, lparam is the message retrieved,
                // which the hook may change.
                let msg = unsafe { &mut *(lparam.0 as *mut MSG) };
                if filter(&shared, msg) {
                    msg.message = WM_NULL;
                    msg.wParam = WPARAM(0);
                    msg.lParam = LPARAM(0);
                }
                LRESULT(0)
            });
        }
    }
    // SAFETY: passes the hook's own arguments on.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

// ---------------------------------------------------------------------------
// Opening
// ---------------------------------------------------------------------------

/// Open `request`'s menu. One that cannot be shown is reported dismissed.
pub(super) fn open(shared: &Rc<Shared>, request: Request) {
    // One menu at a time, whichever session's or kind it is.
    let other = SESSION.with(|s| s.borrow().upgrade());
    if let Some(other) = other {
        close(&other, End::Dismissed);
    }
    if super::menus::bar_is_open(shared) {
        // SAFETY: ends this thread's native menu loop.
        unsafe {
            let _ = EndMenu();
        }
    }
    let Request {
        purpose,
        menu,
        owner,
        anchor,
        keyboard,
        answer: answered,
    } = request;
    // The owner is made the foreground window, as for a native menu: being
    // deactivated is what tells it the user went elsewhere.
    // SAFETY: a live window of this thread.
    unsafe {
        let _ = SetForegroundWindow(owner);
    }
    // An alert's window takes no menu, however it is asked for.
    // SAFETY: a plain query.
    let usable = unsafe { IsWindowEnabled(owner) }.as_bool();
    let look = usable.then(|| look_of(shared, &purpose)).flatten();
    let Some(look) = look else {
        return report(shared, purpose, End::Dismissed);
    };
    if keyboard {
        super::cues::show(owner);
    }
    let (work, dpi) = room(shared, &purpose, owner, anchor);
    let font = make_font(&shared.kit, &look.menu.font, dpi);
    let mut pointer = POINT::default();
    // SAFETY: valid for writes.
    let _ = unsafe { GetCursorPos(&mut pointer) };
    let borrowed = page_focus(shared, owner);
    shared.drawn_menus.borrow_mut().open = Some(Open {
        purpose,
        owner,
        look,
        work,
        dpi,
        font,
        levels: Vec::new(),
        active: 0,
        pressed: false,
        pointer,
        resting: None,
        borrowed,
        ending: None,
        answering: None,
        keys: 0,
        _hook: Hook::install(shared),
    });
    if borrowed.is_some() {
        // SAFETY: the live window the web view is in.
        unsafe {
            let _ = SetFocus(Some(owner));
        }
    }
    if !add_level(shared, menu, Place::At(anchor), keyboard) {
        return close(shared, End::Dismissed);
    }
    // A test driver's session: what opened, for its readback.
    if shared.context_responses.borrow().is_some() && context_widget(shared).is_some() {
        let titles = popup_at(shared, 0).and_then(|popup| titles(shared, popup));
        shared.drawn_menus.borrow_mut().last = titles;
    }
    if let Some(path) = answered {
        answer(shared, path);
    }
}

/// The web page in `owner` that has the keyboard focus.
fn page_focus(shared: &Shared, owner: HWND) -> Option<Lent> {
    let page = shared.lend()?;
    let mut st = shared.try_state_mut().ok()?;
    // If the window is left with the menu open, the page has the focus when
    // it is active again.
    let window = st.window_ids.get(&key(owner)).copied()?;
    st.windows.get_mut(&window.0)?.last_focus = page.hwnd;
    Some(page)
}

/// The work area the menu has, and the DPI it is drawn at: the monitor's
/// its anchor is on, or on its own window's monitor the window's.
fn room(shared: &Shared, purpose: &Purpose, owner: HWND, anchor: Anchor) -> (Area, u32) {
    let at = match anchor {
        Anchor::Point(x, y) => POINT { x, y },
        Anchor::UnderRight(b) => POINT {
            x: b.x + b.w / 2,
            y: b.y + b.h / 2,
        },
    };
    let window = match purpose {
        Purpose::Context { window, .. }
        | Purpose::Overflow { window, .. }
        | Purpose::Bar { window, .. } => Some(*window),
        Purpose::Status(_) => None,
    };
    let of_window = window.and_then(|w| Some(shared.state.borrow().windows.get(&w.0)?.dpi));
    // SAFETY: plain queries; every out pointer is a local of the right
    // size.
    unsafe {
        let monitor = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let r = info.rcWork;
        let work = Area {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        };
        let same = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST) == monitor;
        let dpi = of_window.filter(|_| same).unwrap_or_else(|| {
            let (mut x, mut y) = (96, 96);
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
            x
        });
        (work, dpi.max(1))
    }
}

/// How `purpose`'s menu looks now; `None` when its place in the app is
/// gone, or the core is busy.
fn look_of(shared: &Shared, purpose: &Purpose) -> Option<Look> {
    let palette_of = |window| {
        let st = shared.try_state().ok()?;
        Some(Palette::of(&st, window))
    };
    let (menu, palette) = match purpose {
        Purpose::Context { id, window, .. } => {
            let theme = shared.core.theme_at(ThemePlace::Widget(*id))?;
            (theme.menu(), palette_of(*window)?)
        }
        Purpose::Overflow { window, .. } | Purpose::Bar { window, .. } => {
            let theme = shared.core.theme_at(ThemePlace::Window(*window))?;
            (theme.menu(), palette_of(*window)?)
        }
        Purpose::Status(_) => {
            let appearance = appearance::system_appearance(shared);
            let theme = shared.core.theme_at(ThemePlace::App)?;
            (
                theme.in_appearance(appearance).menu(),
                palette::palette_for(appearance),
            )
        }
    };
    let colors = colors(&menu, palette);
    Some(Look {
        menu,
        palette,
        colors,
    })
}

fn colors(look: &MenuLook, palette: Palette) -> Colors {
    let over = |color: ColorValue, under: Rgba| {
        let color = match color {
            ColorValue::Rgba(rgba) => rgba,
            ColorValue::System(system) => palette::system_rgba(system, palette),
            other => palette::resolve(other, palette),
        };
        composite(color, under)
    };
    let background = over(look.background, palette.face());
    let item = |item: MenuItemLook| {
        let fill = item.background.map(|c| over(c, background));
        let under = fill.unwrap_or(background);
        ItemColors {
            fill,
            text: over(item.text, under),
            secondary: over(item.secondary, under),
            destructive: over(item.destructive, under),
        }
    };
    Colors {
        background,
        border: over(look.border, background),
        separator: over(look.separator, background),
        rest: item(look.rest),
        highlighted: item(look.highlighted),
        pressed: item(look.pressed),
        disabled: item(look.disabled),
    }
}

enum Place {
    At(Anchor),
    /// Beside this row of the deepest level.
    Beside(usize),
}

/// Lay `menu` out for `open`, at the DPI and in the font it has.
fn lay_out(open: &Open, menu: &NativeMenu) -> Layout {
    let dc = MemoryDc::new();
    // SAFETY: a font of `open`'s, selected while it is measured with.
    let old = unsafe { SelectObject(dc.0, open.font.font.into()) };
    let layout = logic::layout(menu, &open.look.menu, open.dpi, |text| {
        let mut units: Vec<u16> = text.encode_utf16().collect();
        let mut r = RECT::default();
        if !units.is_empty() {
            // SAFETY: a live DC and valid buffers.
            unsafe {
                DrawTextW(
                    dc.0,
                    &mut units,
                    &mut r,
                    DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
        }
        r.right
    });
    // SAFETY: as above.
    unsafe { SelectObject(dc.0, old) };
    layout
}

fn shadow_of(open: &Open) -> Option<Shadow> {
    let shadow = open.look.menu.shadow.as_ref()?;
    let color = match shadow.color {
        ColorValue::Rgba(c) => c,
        other => palette::resolve(other, open.look.palette),
    };
    Some(Shadow {
        dx: to_px(shadow.offset_x, open.dpi),
        dy: to_px(shadow.offset_y, open.dpi),
        blur: to_px(shadow.blur, open.dpi).max(0),
        color: [color.r, color.g, color.b],
        alpha: color.a,
    })
}

fn radius_of(open: &Open) -> f32 {
    open.look.menu.radius * open.dpi as f32 / 96.0
}

/// Show `menu` as the deepest level, its first item highlighted if
/// `highlight`. False when there is no window for it.
fn add_level(shared: &Rc<Shared>, menu: NativeMenu, place: Place, highlight: bool) -> bool {
    let (owner, number) = {
        let mut menus = shared.drawn_menus.borrow_mut();
        menus.next_level += 1;
        let number = menus.next_level;
        let Some(open) = menus.open.as_ref() else {
            return false;
        };
        (open.owner, number)
    };
    // Not borrowed: creating a window sends messages to others.
    let Some(popup) = create_popup(shared, owner, &menu.title) else {
        return false;
    };
    let hwnd = popup.0;
    let level = {
        let mut menus = shared.drawn_menus.borrow_mut();
        let Some(open) = menus.open.as_mut() else {
            return false;
        };
        let layout = lay_out(open, &menu);
        let size = (layout.width, layout.height);
        let (area, from, to_left) = match place {
            Place::At(anchor) => (logic::place(anchor, size, open.work), None, false),
            Place::Beside(row) => {
                let Some(parent) = open.levels.last() else {
                    return false;
                };
                let (area, to_left) = logic::place_submenu(
                    parent.area,
                    parent.row_area(row),
                    size,
                    layout.inset_y,
                    parent.to_left,
                    open.work,
                    open.dpi,
                );
                (area, Some(row), to_left)
            }
        };
        let shadow = shadow_of(open)
            .map(|s| logic::shadow_mask((area.w, area.h), radius_of(open), s))
            .unwrap_or_default();
        let highlighted = highlight
            .then(|| logic::step(&layout.rows, None, Move::First))
            .flatten();
        open.levels.push(Level {
            popup,
            number,
            menu,
            layout,
            area,
            scroll: 0,
            highlighted,
            from,
            to_left,
            shadow,
            shown: None,
        });
        let level = open.levels.len() - 1;
        if highlight || level == 0 {
            open.active = level;
        }
        level
    };
    redraw(shared, level);
    // SAFETY: a live window of this thread.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    super::drawn_menu_uia::opened(shared, hwnd);
    if highlight {
        super::drawn_menu_uia::highlighted(shared, hwnd);
    }
    true
}

fn create_popup(shared: &Rc<Shared>, owner: HWND, title: &str) -> Option<Popup> {
    let raw = Rc::into_raw(shared.clone());
    let title = wide(title);
    // SAFETY: a registered class and an owner of this thread; `raw` is
    // released by the window's WM_NCDESTROY (`procs::handle_lifecycle`), or
    // below if creation fails.
    let created = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            MENU_CLASS,
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            Some(owner),
            None,
            Some(shared.kit.hinstance),
            Some(raw as *const std::ffi::c_void),
        )
    };
    match created {
        Ok(hwnd) => Some(Popup(hwnd)),
        Err(_) => {
            // SAFETY: the window that would own it was never created.
            unsafe { drop(Rc::from_raw(raw)) };
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Closing
// ---------------------------------------------------------------------------

/// End the menu that is open, if one is: its popups go, the focus is given
/// back, and `end` is reported.
pub(super) fn close(shared: &Rc<Shared>, end: End) {
    let Some(open) = shared.drawn_menus.borrow_mut().open.take() else {
        return;
    };
    let Open {
        purpose,
        owner,
        levels,
        borrowed,
        ending,
        _hook,
        ..
    } = open;
    for level in levels.iter().rev() {
        super::drawn_menu_uia::closed(shared, level.popup.0);
    }
    drop(levels);
    drop(_hook);
    super::cues::closed();
    if let Some(borrowed) = borrowed {
        give_back(shared, owner, borrowed);
    }
    // A bar's menu that goes back to its title, or on to another title's,
    // leaves the keyboard in the bar: the strip announces that, not the
    // control the focus will go back to later.
    let in_bar = match purpose {
        Purpose::Bar { window, .. } => Some(super::drawn_menu_bar::stays_in_bar(shared, window)),
        _ => None,
    };
    if in_bar != Some(true) {
        super::drawn_menu_uia::focus_returned();
        if in_bar.is_some() {
            super::drawn_menu_bar_uia::content_focused();
        }
    }
    // What was decided first stands.
    report(shared, purpose, ending.unwrap_or(end));
}

/// Give a page its focus back, if it is still there, nothing else took it
/// and its window is still the active one. (Otherwise the window does when it
/// is active again: `last_focus`.)
fn give_back(shared: &Shared, owner: HWND, borrowed: Lent) {
    let state = shared.try_state();
    let there = state.is_ok_and(|st| st.window_ids.contains_key(&key(owner)))
        && shared.content().still_lent(&borrowed);
    // SAFETY: plain queries, and a focus change on a live window of this
    // thread, which hands the focus on to its page (`web_view.rs`).
    unsafe {
        let kept = GetActiveWindow() == owner && GetFocus() == owner;
        if there && kept && IsWindowVisible(borrowed.hwnd).as_bool() {
            let _ = SetFocus(Some(borrowed.hwnd));
        }
    }
}

fn report(shared: &Rc<Shared>, purpose: Purpose, end: End) {
    match purpose {
        Purpose::Context {
            id,
            window,
            opening,
        } => super::menus::context_ended(shared, id, window, opening, end),
        Purpose::Status(id) => super::tray::menu_ended(shared, id, end),
        Purpose::Overflow { .. } if matches!(end, End::Silent) => {}
        Purpose::Overflow { window, items, .. } => {
            let item = match end {
                End::Chosen(item) => usize::try_from(item.id.0)
                    .ok()
                    .and_then(|n| items.get(n.checked_sub(1)?).copied()),
                _ => None,
            };
            super::command_bar::overflow_ended(shared, window, item);
        }
        Purpose::Bar { window, .. } => super::drawn_menu_bar::menu_ended(shared, window, end),
    }
}

/// End the menu as soon as the core is idle: for a batch being applied,
/// which must finish first.
fn end_soon(shared: &Shared, end: End) {
    let popup = {
        let Ok(mut menus) = shared.drawn_menus.try_borrow_mut() else {
            return;
        };
        let Some(open) = menus.open.as_mut() else {
            return;
        };
        open.ending.get_or_insert(end);
        open.levels.first().map(|l| l.popup.0)
    };
    if let Some(popup) = popup {
        // SAFETY: posting to our own window.
        unsafe {
            let _ = PostMessageW(Some(popup), end_message(), WPARAM(0), LPARAM(0));
        }
    }
}

fn end_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    private_message(&ID, w!("Aluminium.MenuEnd"))
}

fn private_message(id: &OnceLock<u32>, name: PCWSTR) -> u32 {
    *id.get_or_init(|| {
        // SAFETY: registers (or looks up) a message name; no other effect.
        match unsafe { RegisterWindowMessageW(name) } {
            0 => WM_NULL,
            id => id,
        }
    })
}

/// Dismiss the menu, whoever it belongs to.
pub(super) fn dismiss(shared: &Rc<Shared>) {
    if shared.dispatching.get() {
        end_soon(shared, End::Dismissed);
    } else {
        close(shared, End::Dismissed);
    }
}

/// `owner` was deactivated, moved, resized or disabled, or is about to be
/// destroyed: its menu goes.
pub(super) fn owner_changed(shared: &Rc<Shared>, owner: HWND) {
    let its = shared
        .drawn_menus
        .try_borrow()
        .is_ok_and(|m| m.open.as_ref().is_some_and(|o| o.owner == owner));
    if its {
        dismiss(shared);
    }
}

/// `owner` is about to be destroyed by the core, which drops what belongs
/// to it: its popups would go with it, so the menu ends now, mid-batch or
/// not, and nothing is reported.
pub(super) fn owner_closing(shared: &Rc<Shared>, owner: HWND) {
    let its = match shared.drawn_menus.borrow_mut().open.as_mut() {
        Some(open) if open.owner == owner => {
            open.ending = Some(End::Silent);
            true
        }
        _ => false,
    };
    if its {
        close(shared, End::Silent);
    }
}

/// The context menu `which` accepts (its widget and opening) goes, with
/// `end`.
pub(super) fn end_context(shared: &Shared, which: impl Fn(WidgetId, u64) -> bool, end: End) {
    let its = shared.drawn_menus.try_borrow().is_ok_and(|m| {
        matches!(
            m.open.as_ref().map(|o| &o.purpose),
            Some(Purpose::Context { id, opening, .. }) if which(*id, *opening)
        )
    });
    if its {
        end_soon(shared, end);
    }
}

/// The widget whose context menu is open.
pub(super) fn context_widget(shared: &Shared) -> Option<WidgetId> {
    match &shared.drawn_menus.try_borrow().ok()?.open.as_ref()?.purpose {
        Purpose::Context { id, .. } => Some(*id),
        _ => None,
    }
}

/// Status item `id` was removed: its menu goes with it.
pub(super) fn end_status(shared: &Shared, id: StatusItemId) {
    let its = shared
        .drawn_menus
        .borrow()
        .open
        .as_ref()
        .is_some_and(|o| matches!(&o.purpose, Purpose::Status(of) if *of == id));
    if its {
        end_soon(shared, End::Silent);
    }
}

pub(super) fn is_open(shared: &Shared) -> bool {
    shared
        .drawn_menus
        .try_borrow()
        .is_ok_and(|m| m.open.is_some())
}

/// A page's focus is borrowed: the core is not told that it moved. (Unless
/// the app moved it on since.)
pub(super) fn borrows_focus(shared: &Shared) -> bool {
    let menus = shared.drawn_menus.try_borrow();
    menus.is_ok_and(|m| {
        let borrower = m.open.as_ref().filter(|o| o.borrowed.is_some());
        // SAFETY: a plain query.
        borrower.is_some_and(|o| o.owner == unsafe { GetFocus() })
    })
}

/// A window of this thread lost the focus. A page may have been pressed
/// (WebView2 does not always say so itself): looked at once the focus is
/// where it goes.
fn focus_left(shared: &Shared) {
    let popup = popup_at(shared, 0);
    if let Some(popup) = popup {
        // SAFETY: posting to our own window.
        unsafe {
            let _ = PostMessageW(Some(popup), focus_message(), WPARAM(0), LPARAM(0));
        }
    }
}

fn focus_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    private_message(&ID, w!("Aluminium.MenuFocus"))
}

/// A page got the focus. If it was pressed, whose press only its own
/// process sees, that was a press outside the menu.
pub(super) fn page_focused(shared: &Rc<Shared>) {
    if !is_open(shared) {
        return;
    }
    // Not a report that comes late, of the focus the menu borrowed. The caller
    // may be in the middle of a handler: the app hears of it after that.
    if shared.lend().is_some() {
        end_soon(shared, End::Dismissed);
    }
}

/// A press that came by no message of this thread's, and was not on the menu.
pub(super) fn pressed_outside(shared: &Shared) {
    end_soon(shared, End::Dismissed);
}

/// The window that `hwnd`, a popup of the open menu, belongs to, or `hwnd`.
pub(super) fn owner_or(shared: &Shared, hwnd: HWND) -> HWND {
    let menus = shared.drawn_menus.try_borrow();
    let owner = menus.ok().and_then(|menus| {
        let open = menus.open.as_ref()?;
        let its = open.levels.iter().any(|l| l.popup.0 == hwnd);
        its.then_some(open.owner)
    });
    owner.unwrap_or(hwnd)
}

/// Whether `hwnd` is a popup of an open menu.
pub(super) fn is_popup(shared: &Shared, hwnd: HWND) -> bool {
    level_of(shared, hwnd).is_some()
}

fn level_of(shared: &Shared, hwnd: HWND) -> Option<usize> {
    let menus = shared.drawn_menus.try_borrow().ok()?;
    let open = menus.open.as_ref()?;
    open.levels.iter().position(|l| l.popup.0 == hwnd)
}

/// After a batch, or a change of the system's colours: a menu decided to
/// end ends, and one that would look different now is painted again.
pub(super) fn refresh(shared: &Rc<Shared>) {
    let look = {
        let menus = shared.drawn_menus.borrow();
        let Some(open) = menus.open.as_ref() else {
            return;
        };
        if open.ending.is_some() {
            drop(menus);
            return close(shared, End::Silent);
        }
        match look_of(shared, &open.purpose) {
            Some(look) if look != open.look => look,
            // Its place in the app is gone: as it was.
            _ => return,
        }
    };
    let font = {
        let dpi = shared.drawn_menus.borrow().open.as_ref().map(|o| o.dpi);
        make_font(&shared.kit, &look.menu.font, dpi.unwrap_or(96))
    };
    let levels = {
        let mut menus = shared.drawn_menus.borrow_mut();
        let Some(open) = menus.open.as_mut() else {
            return;
        };
        open.look = look;
        open.font = font;
        let shadow = shadow_of(open);
        for i in 0..open.levels.len() {
            let layout = lay_out(open, &open.levels[i].menu);
            let radius = radius_of(open);
            let work = open.work;
            let level = &mut open.levels[i];
            // It stays where it is, as far as the screen allows.
            let (w, h) = (layout.width.min(work.w), layout.height.min(work.h));
            level.area = Area {
                x: level.area.x.min(work.right() - w).max(work.x),
                y: level.area.y.min(work.bottom() - h).max(work.y),
                w,
                h,
            };
            level.scroll = layout.view(h, level.scroll).scroll;
            level.layout = layout;
            level.shadow = shadow
                .map(|s| logic::shadow_mask((w, h), radius, s))
                .unwrap_or_default();
        }
        open.levels.len()
    };
    for level in 0..levels {
        redraw(shared, level);
    }
}

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------

/// Whether an open menu took `msg`, which is about to be delivered: the
/// keyboard's and the pointer's messages of the whole thread are its own
/// while it is open.
pub(super) fn filter(shared: &Rc<Shared>, msg: &MSG) -> bool {
    let of_keyboard = (WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message);
    if of_keyboard && taken_before(shared, msg) {
        return true;
    }
    let ending = match shared.drawn_menus.borrow().open.as_ref() {
        Some(open) => open.ending.is_some(),
        None => return false,
    };
    let of_pointer = (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg.message)
        || (WM_NCMOUSEMOVE..=WM_NCXBUTTONDBLCLK).contains(&msg.message);
    if !of_keyboard && !of_pointer {
        return false;
    }
    if ending {
        close(shared, End::Silent);
        return false;
    }
    // A bar's menu under a modal surface that came while it was open (its
    // window stays enabled) takes nothing: it goes, and the input is the
    // modal surface's (`drawn_menu_bar::cover` closes it from the loop too).
    if let Some((window, _)) = bar_of(shared) {
        if super::command_bar::blocked(shared, window) {
            close(shared, End::Dismissed);
            return false;
        }
    }
    if of_keyboard {
        keyboard(shared, msg)
    } else {
        pointer(shared, msg)
    }
}

/// Whether `msg` is the rest of a key press a menu took: its release, or,
/// with the menu gone, its repeats.
fn taken_before(shared: &Shared, msg: &MSG) -> bool {
    let vk = msg.wParam.0 as u16;
    let mut menus = shared.drawn_menus.borrow_mut();
    let Some(at) = menus.taken.iter().position(|k| *k == vk) else {
        return false;
    };
    match msg.message {
        WM_KEYUP | WM_SYSKEYUP => {
            menus.taken.swap_remove(at);
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if msg.lParam.0 & REPEATED == 0 => {
            // Pressed anew: its release went elsewhere.
            menus.taken.swap_remove(at);
            false
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => menus.open.is_none(),
        _ => false,
    }
}

fn keyboard(shared: &Rc<Shared>, msg: &MSG) -> bool {
    match msg.message {
        WM_KEYDOWN | WM_SYSKEYDOWN => {}
        // Of a key pressed before the menu opened: the app's. But for the
        // two whose release puts the window in menu mode, a modal loop: F10
        // is still down when Shift+F10 opens a menu.
        WM_KEYUP | WM_SYSKEYUP => {
            return matches!(VIRTUAL_KEY(msg.wParam.0 as u16), VK_MENU | VK_F10)
        }
        // The character of a packet (below). Another one is the end of a
        // key press from before the menu opened.
        WM_CHAR => {
            let packet = VK_PACKET.0;
            if shared.drawn_menus.borrow().taken.contains(&packet) {
                let c = char::from_u32(msg.wParam.0 as u32);
                if let Some(c) = c.filter(|c| !c.is_control()) {
                    typed(shared, c);
                }
            }
            return true;
        }
        _ => return true,
    }
    {
        let mut menus = shared.drawn_menus.borrow_mut();
        let vk = msg.wParam.0 as u16;
        if !menus.taken.contains(&vk) {
            menus.taken.push(vk);
        }
        if let Some(open) = menus.open.as_mut() {
            open.keys += 1;
        }
    }
    // The keyboard takes over: where the pointer came to rest no longer
    // counts, until it moves again.
    cancel_hover(shared);
    let mut vk = VIRTUAL_KEY(msg.wParam.0 as u16);
    if vk == VK_PROCESSKEY {
        // An input method would have it: the menu wants the key itself.
        // SAFETY: the window the key was sent to.
        vk = VIRTUAL_KEY(unsafe { ImmGetVirtualKey(msg.hwnd) } as u16);
    }
    if vk == VK_PACKET {
        // Text sent as a key: its character follows.
        // SAFETY: the message being delivered.
        unsafe {
            let _ = TranslateMessage(msg);
        }
        return true;
    }
    let repeated = msg.lParam.0 & REPEATED != 0;
    if !repeated && press_shortcut(shared, vk, msg) {
        return true;
    }
    match vk {
        VK_DOWN => move_highlight(shared, Move::Next),
        VK_UP => move_highlight(shared, Move::Previous),
        VK_HOME | VK_PRIOR => move_highlight(shared, Move::First),
        VK_END | VK_NEXT => move_highlight(shared, Move::Last),
        // A key held down since before the menu opened, or that opened a
        // submenu, does not go on to choose from it.
        _ if repeated => {}
        VK_RETURN => press_highlighted(shared, true),
        VK_SPACE => press_highlighted(shared, false),
        VK_RIGHT => {
            let row = active(shared).and_then(|(level, row)| Some((level, row?)));
            match row {
                Some((level, row)) if on_submenu(shared, level, row) => {
                    open_submenu(shared, level, row, true)
                }
                // A bar's menu, on an item: the next title's, as a native
                // bar's.
                _ => bar_neighbour(shared, 1),
            }
        }
        VK_LEFT => {
            let level = shared.drawn_menus.borrow().open.as_ref().map(|o| o.active);
            match level {
                Some(level @ 1..) => truncate(shared, level),
                _ => bar_neighbour(shared, -1),
            }
        }
        VK_ESCAPE => {
            let levels = levels(shared);
            if levels > 1 {
                truncate(shared, levels - 1);
            } else {
                // A bar's menu goes back to its title.
                if let Some((window, _)) = bar_of(shared) {
                    super::drawn_menu_bar::back_to_title(shared, window);
                }
                close(shared, End::Dismissed);
            }
        }
        VK_MENU | VK_F10 | VK_APPS => close(shared, End::Dismissed),
        _ => {
            if let Some(c) = character(msg) {
                typed(shared, c);
            }
        }
    }
    true
}

/// The window and title of the bar's menu that is open, if one is.
fn bar_of(shared: &Shared) -> Option<(WindowId, crate::menu_bar_logic::Slot)> {
    match shared.drawn_menus.try_borrow().ok()?.open.as_ref()?.purpose {
        Purpose::Bar { window, slot } => Some((window, slot)),
        _ => None,
    }
}

/// From a bar's menu to the `by`th title along, round the ends.
fn bar_neighbour(shared: &Rc<Shared>, by: isize) {
    let Some((window, slot)) = bar_of(shared) else {
        return;
    };
    if let Some(to) = super::drawn_menu_bar::neighbour(shared, window, slot, by) {
        if to != slot {
            super::drawn_menu_bar::switch(shared, window, to, true, false);
        }
    }
}

/// Whether `row` of `level` opens a submenu.
fn on_submenu(shared: &Shared, level: usize, row: usize) -> bool {
    let menus = shared.drawn_menus.borrow();
    let level = menus.open.as_ref().and_then(|o| o.levels.get(level));
    level.is_some_and(|l| {
        l.layout
            .rows
            .get(row)
            .is_some_and(|r| submenu_of(&l.menu, r).is_some())
    })
}

/// A button went down on the bar's title that opened the menu: its release
/// over an item chooses it, as a press in the menu's.
pub(super) fn mark_pressed(shared: &Shared) {
    if let Some(open) = shared.drawn_menus.borrow_mut().open.as_mut() {
        open.pressed = true;
    }
}

/// Go into the submenu of entry `entry` of the menu just opened, its first
/// item highlighted: Alt and the letter of a title in the bar's "…" (by
/// its place, as two menus may share a title).
pub(super) fn enter_submenu(shared: &Rc<Shared>, entry: usize) {
    let row = {
        let menus = shared.drawn_menus.borrow();
        let level = menus.open.as_ref().and_then(|o| o.levels.first());
        level.and_then(|l| {
            l.layout
                .rows
                .iter()
                .position(|r| r.entry == entry && submenu_of(&l.menu, r).is_some())
        })
    };
    if let Some(row) = row {
        highlight(shared, 0, Some(row), true);
        open_submenu(shared, 0, row, true);
    }
}

fn levels(shared: &Shared) -> usize {
    let menus = shared.drawn_menus.borrow();
    menus.open.as_ref().map_or(0, |o| o.levels.len())
}

/// The level the keyboard is in, and its highlighted row.
fn active(shared: &Shared) -> Option<(usize, Option<usize>)> {
    let menus = shared.drawn_menus.borrow();
    let open = menus.open.as_ref()?;
    Some((open.active, open.levels.get(open.active)?.highlighted))
}

/// The character `msg`'s key types, which stays untyped: the keyboard's
/// dead keys and the like are left as they were.
pub(super) fn character(msg: &MSG) -> Option<char> {
    let mut keys = [0u8; 256];
    let mut typed = [0u16; 8];
    /// Do not change the keyboard's state (Windows 10 1607).
    const LEAVE_STATE: u32 = 1 << 2;
    // SAFETY: buffers of the sizes passed, and plain queries.
    let n = unsafe {
        GetKeyboardState(&mut keys).ok()?;
        ToUnicodeEx(
            msg.wParam.0 as u32,
            ((msg.lParam.0 >> 16) & 0xFF) as u32,
            &keys,
            &mut typed,
            LEAVE_STATE,
            Some(GetKeyboardLayout(0)),
        )
    };
    let typed = typed.get(..usize::try_from(n).ok()?)?;
    let c = char::decode_utf16(typed.iter().copied()).next()?.ok()?;
    (!c.is_control()).then_some(c)
}

/// The key an item of the open menu carries (Delete, Ctrl+C) chooses it, at
/// any depth, as in a menu of macOS; a disabled one's does nothing. Whether
/// there is such an item. Without Ctrl, the keys that walk a menu do that.
fn press_shortcut(shared: &Rc<Shared>, vk: VIRTUAL_KEY, msg: &MSG) -> bool {
    use aluminium_core::protocol::Modifiers;
    let Some(shortcut) = super::keyboard::message_shortcut(msg) else {
        return false;
    };
    let walks = [
        VK_DOWN, VK_UP, VK_HOME, VK_PRIOR, VK_END, VK_NEXT, VK_RETURN, VK_SPACE, VK_RIGHT, VK_LEFT,
        VK_ESCAPE, VK_F10,
    ];
    if walks.contains(&vk) && !shortcut.modifiers.contains(Modifiers::CONTROL) {
        return false;
    }
    let item = {
        let menus = shared.drawn_menus.borrow();
        let root = menus.open.as_ref().and_then(|o| o.levels.first());
        let Some(root) = root else { return false };
        let menu = std::slice::from_ref(&root.menu);
        let chosen = crate::menu_logic::find_shortcut(menu, shortcut).cloned();
        if chosen.is_none()
            && !root
                .menu
                .items()
                .iter()
                .any(|i| i.shortcut == Some(shortcut))
        {
            return false;
        }
        chosen
    };
    if let Some(item) = item {
        close(shared, End::Chosen(item));
    }
    true
}

fn typed(shared: &Rc<Shared>, c: char) {
    let found = {
        let menus = shared.drawn_menus.borrow();
        let Some(open) = menus.open.as_ref() else {
            return;
        };
        let Some(level) = open.levels.get(open.active) else {
            return;
        };
        logic::typed(&level.menu, &level.layout.rows, level.highlighted, c)
            .map(|(row, only)| (open.active, row, only))
    };
    if let Some((level, row, only)) = found {
        truncate(shared, level + 1);
        highlight(shared, level, Some(row), true);
        if only {
            press_highlighted(shared, false);
        } else if let Some(popup) = popup_at(shared, 0) {
            // It moved, as by an arrow (`cues.rs`).
            super::cues::show(owner_or(shared, popup));
        }
    }
}

fn move_highlight(shared: &Rc<Shared>, by: Move) {
    let Some((level, from)) = active(shared) else {
        return;
    };
    truncate(shared, level + 1);
    let to = {
        let menus = shared.drawn_menus.borrow();
        let open = menus.open.as_ref();
        open.and_then(|o| logic::step(&o.levels.get(level)?.layout.rows, from, by))
    };
    if to.is_some() {
        highlight(shared, level, to, true);
    }
}

/// Return or Space: choose the highlighted item, or go into its submenu.
/// With none highlighted, Return dismisses the menu, as a native one.
fn press_highlighted(shared: &Rc<Shared>, dismisses: bool) {
    match active(shared) {
        Some((level, Some(row))) => press_row(shared, level, row, true),
        Some(_) if dismisses => close(shared, End::Dismissed),
        _ => {}
    }
}

/// Choose the item at `row` of `level`, or open its submenu (`into`: with
/// its first item highlighted).
fn press_row(shared: &Rc<Shared>, level: usize, row: usize, into: bool) {
    let item = {
        let menus = shared.drawn_menus.borrow();
        let level = menus.open.as_ref().and_then(|o| o.levels.get(level));
        let Some(level) = level else { return };
        let Some(r) = level.layout.rows.get(row) else {
            return;
        };
        match r.kind {
            RowKind::Item { enabled: true } => item_of(&level.menu, r).cloned(),
            RowKind::Submenu => None,
            _ => return,
        }
    };
    match item {
        Some(item) => close(shared, End::Chosen(item)),
        None => open_submenu(shared, level, row, into),
    }
}

/// Open the submenu at `row` of `level`, if it is one. `into`: the
/// keyboard goes into it, to its first item.
fn open_submenu(shared: &Rc<Shared>, level: usize, row: usize, into: bool) {
    let (sub, already) = {
        let menus = shared.drawn_menus.borrow();
        let Some(open) = menus.open.as_ref() else {
            return;
        };
        let Some(l) = open.levels.get(level) else {
            return;
        };
        let sub = l
            .layout
            .rows
            .get(row)
            .and_then(|r| submenu_of(&l.menu, r).map(|sub| (r.entry, sub.clone())));
        let already = open
            .levels
            .get(level + 1)
            .is_some_and(|c| c.from == Some(row));
        (sub, already)
    };
    let Some((entry, sub)) = sub else { return };
    // In a bar's "…", a hidden menu that asks for `Native` is native there
    // too: it opens in place of "…" (`drawn_menu_bar::native_in_more`).
    if let Some((window, crate::menu_bar_logic::Slot::More)) = bar_of(shared) {
        if level == 0 && super::drawn_menu_bar::is_native_in_more(shared, window, entry) {
            // Not under a held button (a press, or a rest with the button
            // down): Windows' menu loop would start as a drag, waiting for
            // a release it may never see, and ignore the keyboard. The
            // release on the row opens it (`released`).
            if !left_button_down() {
                super::drawn_menu_bar::native_in_more(shared, window, entry, into);
            }
            return;
        }
    }
    if already {
        if into {
            truncate(shared, level + 2);
            let first = {
                let mut menus = shared.drawn_menus.borrow_mut();
                let Some(open) = menus.open.as_mut() else {
                    return;
                };
                open.active = level + 1;
                logic::step(&open.levels[level + 1].layout.rows, None, Move::First)
            };
            highlight(shared, level + 1, first, true);
        }
        return;
    }
    truncate(shared, level + 1);
    highlight(shared, level, Some(row), false);
    add_level(shared, sub, Place::Beside(row), into);
}

/// Close the submenus from level `keep` on.
fn truncate(shared: &Rc<Shared>, keep: usize) {
    let (gone, parent) = {
        let mut menus = shared.drawn_menus.borrow_mut();
        let Some(open) = menus.open.as_mut() else {
            return;
        };
        if keep == 0 || open.levels.len() <= keep {
            return;
        }
        let gone = open.levels.split_off(keep);
        let was_in = open.active >= keep;
        open.active = open.active.min(keep - 1);
        open.resting = open.resting.filter(|(level, _)| *level < keep);
        (gone, was_in.then(|| open.levels[keep - 1].popup.0))
    };
    for level in gone.iter().rev() {
        super::drawn_menu_uia::closed(shared, level.popup.0);
    }
    // Destroying a window sends messages: nothing is borrowed.
    drop(gone);
    redraw(shared, keep - 1);
    if let Some(parent) = parent {
        super::drawn_menu_uia::highlighted(shared, parent);
    }
}

/// Highlight `row` of `level`. `keys`: moved by the keyboard, so it is
/// scrolled into view.
fn highlight(shared: &Rc<Shared>, level: usize, row: Option<usize>, keys: bool) {
    let popup = {
        let mut menus = shared.drawn_menus.borrow_mut();
        let Some(open) = menus.open.as_mut() else {
            return;
        };
        if open.levels.len() <= level {
            return;
        }
        open.active = level;
        let l = &mut open.levels[level];
        let scroll = match row {
            Some(row) if keys => l.layout.reveal(row, &l.view()),
            _ => l.scroll,
        };
        if l.highlighted == row && l.scroll == scroll {
            return;
        }
        l.highlighted = row;
        l.scroll = scroll;
        l.popup.0
    };
    redraw(shared, level);
    if row.is_some() {
        super::drawn_menu_uia::highlighted(shared, popup);
    }
}

/// Where `msg`'s pointer is on the screen.
fn on_screen(msg: &MSG) -> POINT {
    let mut at = POINT {
        x: signed_x(msg.lParam),
        y: signed_y(msg.lParam),
    };
    let screen = matches!(msg.message, WM_MOUSEWHEEL | WM_MOUSEHWHEEL)
        || (WM_NCMOUSEMOVE..=WM_NCXBUTTONDBLCLK).contains(&msg.message);
    if !screen {
        // SAFETY: a plain conversion; a window gone since leaves the point.
        unsafe {
            let _ = ClientToScreen(msg.hwnd, &mut at);
        }
    }
    at
}

/// The level at `at`, the deepest first, and what is there.
fn spot_at(open: &Open, at: POINT) -> Option<(usize, Spot)> {
    let hit = |l: &Level| {
        let (x, y) = (at.x - l.area.x, at.y - l.area.y);
        let inside = x >= 0 && y >= 0 && x < l.area.w && y < l.area.h;
        inside.then(|| l.layout.spot(&l.view(), x, y))
    };
    let mut levels = open.levels.iter().enumerate().rev();
    levels.find_map(|(i, l)| Some((i, hit(l)?)))
}

fn pointer(shared: &Rc<Shared>, msg: &MSG) -> bool {
    let at = on_screen(msg);
    let (hit, moved, on_button, right_too, bar, held) = {
        let menus = shared.drawn_menus.borrow();
        let Some(open) = menus.open.as_ref() else {
            return false;
        };
        let on_button = match &open.purpose {
            Purpose::Overflow { button: b, .. } => {
                at.x >= b.x && at.x < b.right() && at.y >= b.y && at.y < b.bottom()
            }
            _ => false,
        };
        let moved = (at.x, at.y) != (open.pointer.x, open.pointer.y);
        let right_too = !matches!(open.purpose, Purpose::Overflow { .. });
        let bar = match open.purpose {
            Purpose::Bar { window, slot } => Some((window, slot)),
            _ => None,
        };
        (
            spot_at(open, at),
            moved,
            on_button,
            right_too,
            bar,
            open.pressed,
        )
    };
    // A bar's menu: the pointer on another title opens that one, and a
    // press on its own title closes it.
    if let Some((window, slot)) = bar.filter(|_| hit.is_none()) {
        let over = super::drawn_menu_bar::slot_at_screen(shared, window, at);
        match (over, msg.message) {
            (Some(to), WM_MOUSEMOVE | WM_NCMOUSEMOVE) if to != slot && moved => {
                // A press dragged across titles goes along: its release on
                // an item of the new menu chooses it.
                super::drawn_menu_bar::switch(shared, window, to, false, held);
                return true;
            }
            (Some(to), m) if super::window::is_pointer_press(m) => {
                if to == slot {
                    close(shared, End::Dismissed);
                } else {
                    super::drawn_menu_bar::switch(shared, window, to, false, m == WM_LBUTTONDOWN);
                }
                return true;
            }
            _ => {}
        }
    }
    match msg.message {
        WM_MOUSEMOVE | WM_NCMOUSEMOVE => {
            // Windows sends one when a window comes under a pointer that
            // rests: it moves no highlight.
            if moved {
                pointer_moved(shared, at, hit);
            }
            arrow();
            true
        }
        WM_MOUSEWHEEL => {
            if let Some((level, _)) = hit {
                scroll_by(shared, level, -wheel_delta(msg.wParam) as f32 / 120.0 * 3.0);
            }
            true
        }
        WM_MOUSEHWHEEL => true,
        m if super::window::is_pointer_press(m) => {
            let Some((level, spot)) = hit else {
                close(shared, End::Dismissed);
                // The press goes on to what is there, but for the button
                // the menu hangs from: that press closes it.
                return on_button;
            };
            if m == WM_LBUTTONDOWN || (m == WM_RBUTTONDOWN && right_too) {
                pressed(shared, level, spot);
            }
            true
        }
        m if m == WM_LBUTTONUP || (m == WM_RBUTTONUP && right_too) => {
            released(shared, hit);
            true
        }
        _ => true,
    }
}

/// The menu's pointer is the arrow, over whatever window it is.
pub(super) fn arrow() {
    // SAFETY: a stock cursor.
    unsafe {
        if let Ok(cursor) = LoadCursorW(None, IDC_ARROW) {
            SetCursor(Some(cursor));
        }
    }
}

fn pressed(shared: &Rc<Shared>, level: usize, spot: Spot) {
    let popup = {
        let mut menus = shared.drawn_menus.borrow_mut();
        let Some(open) = menus.open.as_mut() else {
            return;
        };
        open.pressed = true;
        open.levels[level].popup.0
    };
    // Until the button is up: a release anywhere is the menu's.
    // SAFETY: capture for this thread's window.
    unsafe {
        SetCapture(popup);
    }
    match spot {
        Spot::Row(row) if selectable(shared, level, row) => {
            highlight(shared, level, Some(row), false);
            redraw(shared, level);
            // A submenu opens on the press, so that the pointer can go on
            // to choose from it in one stroke.
            open_submenu(shared, level, row, false);
        }
        Spot::Strip(up) => {
            scroll_by(shared, level, if up { -1.0 } else { 1.0 });
        }
        _ => {}
    }
}

/// Whether the left button is down, as this thread's messages so far say.
fn left_button_down() -> bool {
    // SAFETY: a plain query.
    (unsafe { GetKeyState(VK_LBUTTON.0 as i32) }) < 0
}

fn selectable(shared: &Shared, level: usize, row: usize) -> bool {
    let menus = shared.drawn_menus.borrow();
    let level = menus.open.as_ref().and_then(|o| o.levels.get(level));
    level.is_some_and(|l| l.layout.rows.get(row).is_some_and(|r| r.selectable()))
}

fn released(shared: &Rc<Shared>, hit: Option<(usize, Spot)>) {
    let was_pressed = {
        let mut menus = shared.drawn_menus.borrow_mut();
        let open = menus.open.as_mut();
        open.is_some_and(|o| std::mem::take(&mut o.pressed))
    };
    // The end of a press from before the menu opened chooses nothing.
    if !was_pressed {
        return;
    }
    // SAFETY: plain capture calls on this thread.
    unsafe {
        if is_popup(shared, GetCapture()) {
            let _ = ReleaseCapture();
        }
    }
    let row = hit.and_then(|(level, spot)| match spot {
        Spot::Row(row) => Some((level, row)),
        _ => None,
    });
    match row {
        Some((level, row)) if selectable(shared, level, row) => {
            press_row(shared, level, row, false)
        }
        _ => {}
    }
    for level in 0..levels(shared) {
        redraw(shared, level);
    }
}

fn pointer_moved(shared: &Rc<Shared>, at: POINT, hit: Option<(usize, Spot)>) {
    let (before, submenu) = {
        let mut menus = shared.drawn_menus.borrow_mut();
        let Some(open) = menus.open.as_mut() else {
            return;
        };
        let before = std::mem::replace(&mut open.pointer, at);
        let submenu = hit.and_then(|(level, _)| open.levels.get(level + 1));
        (before, submenu.map(|s| (s.area, s.from)))
    };
    let Some((level, spot)) = hit else {
        return pointer_left(shared);
    };
    track_leave(shared, level);
    let row = match spot {
        Spot::Row(row) if selectable(shared, level, row) => Some(row),
        _ => None,
    };
    if let Spot::Strip(_) = spot {
        start_timer(shared, level, SCROLL_TIMER, SCROLL_EVERY_MS);
    }
    match submenu {
        // On its way to the submenu beside it: nothing changes, unless it
        // stops on the way.
        Some((area, from))
            if row != from && logic::heads_for((before.x, before.y), (at.x, at.y), area) =>
        {
            rest_on(shared, level, row);
        }
        Some((_, from)) if row == from => {
            rest_on(shared, level, None);
            stop_resting(shared);
            highlight(shared, level, row, false);
        }
        Some(_) => {
            highlight(shared, level, row, false);
            rest_on(shared, level, row);
        }
        None => {
            // Back on its parent's row, wherever the pointer went between.
            keep_parents_highlighted(shared, level);
            highlight(shared, level, row, false);
            match row {
                Some(_) => rest_on(shared, level, row),
                None => stop_resting(shared),
            }
        }
    }
}

/// The rows the submenus down to `level` opened from are highlighted.
fn keep_parents_highlighted(shared: &Rc<Shared>, level: usize) {
    let rows: Vec<Option<usize>> = {
        let menus = shared.drawn_menus.borrow();
        let open = menus.open.as_ref();
        open.map(|o| o.levels[1..=level].iter().map(|l| l.from).collect())
            .unwrap_or_default()
    };
    for (parent, row) in rows.into_iter().enumerate() {
        highlight(shared, parent, row, false);
    }
}

/// The pointer is on no level: the deepest has no highlight.
fn pointer_left(shared: &Rc<Shared>) {
    stop_resting(shared);
    if let Some(deepest) = levels(shared).checked_sub(1) {
        let in_it = active(shared).is_some_and(|(level, _)| level == deepest);
        if in_it {
            highlight(shared, deepest, None, false);
        }
    }
}

fn track_leave(shared: &Shared, level: usize) {
    if let Some(popup) = popup_at(shared, level) {
        let mut track = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: popup,
            dwHoverTime: 0,
        };
        // SAFETY: track is a valid, sized TRACKMOUSEEVENT.
        unsafe {
            let _ = TrackMouseEvent(&mut track);
        }
    }
}

fn popup_at(shared: &Shared, level: usize) -> Option<HWND> {
    let menus = shared.drawn_menus.try_borrow().ok()?;
    let open = menus.open.as_ref()?;
    open.levels.get(level).map(|l| l.popup.0)
}

/// The pointer came to rest on `row` of `level`: after the system's menu
/// delay its submenu opens, and another one closes.
fn rest_on(shared: &Shared, level: usize, row: Option<usize>) {
    if let Some(open) = shared.drawn_menus.borrow_mut().open.as_mut() {
        open.resting = Some((level, row));
    }
    let mut delay = 400u32;
    // SAFETY: delay is valid for writes.
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETMENUSHOWDELAY,
            0,
            Some(&mut delay as *mut u32 as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    start_timer(shared, 0, HOVER_TIMER, delay.max(1));
}

/// Forget where the pointer came to rest, and its timer.
fn cancel_hover(shared: &Shared) {
    stop_resting(shared);
    if let Some(popup) = popup_at(shared, 0) {
        set_timer(popup, HOVER_TIMER, None);
    }
}

fn stop_resting(shared: &Shared) {
    if let Some(open) = shared.drawn_menus.borrow_mut().open.as_mut() {
        open.resting = None;
    }
}

fn start_timer(shared: &Shared, level: usize, timer: usize, ms: u32) {
    if let Some(popup) = popup_at(shared, level) {
        set_timer(popup, timer, Some(ms));
    }
}

/// [`HOVER_TIMER`]: the pointer is still where it came to rest.
fn rested(shared: &Rc<Shared>) {
    let resting = {
        let mut menus = shared.drawn_menus.borrow_mut();
        let Some(open) = menus.open.as_mut() else {
            return;
        };
        let resting = open.resting.take();
        let on = spot_at(open, open.pointer);
        resting.filter(|(level, row)| match on {
            Some((l, Spot::Row(r))) => l == *level && row.is_none_or(|row| row == r),
            Some((l, _)) => l == *level && row.is_none(),
            None => false,
        })
    };
    let Some((level, row)) = resting else {
        return;
    };
    let open_already = {
        let menus = shared.drawn_menus.borrow();
        let open = menus.open.as_ref();
        open.and_then(|o| o.levels.get(level + 1))
            .is_some_and(|c| c.from == row)
    };
    if !open_already {
        truncate(shared, level + 1);
    }
    highlight(shared, level, row, false);
    if let Some(row) = row {
        open_submenu(shared, level, row, false);
    }
}

/// Scroll `level` by `rows` rows.
fn scroll_by(shared: &Rc<Shared>, level: usize, rows: f32) -> bool {
    let row = {
        let menus = shared.drawn_menus.borrow();
        let open = menus.open.as_ref();
        open.map(|open| to_px(open.look.menu.item_height, open.dpi))
    };
    row.is_some_and(|row| scroll_pixels(shared, level, (rows * row as f32).round() as i32))
}

fn scroll_pixels(shared: &Rc<Shared>, level: usize, by: i32) -> bool {
    let scrolled = {
        let mut menus = shared.drawn_menus.borrow_mut();
        let Some(open) = menus.open.as_mut() else {
            return false;
        };
        let Some(l) = open.levels.get_mut(level) else {
            return false;
        };
        let to = l.layout.view(l.area.h, l.scroll + by).scroll;
        std::mem::replace(&mut l.scroll, to) != to
    };
    if scrolled {
        truncate(shared, level + 1);
        redraw(shared, level);
    }
    scrolled
}

/// [`SCROLL_TIMER`] of `popup`: on while the pointer is on a strip.
fn scroll_on(shared: &Rc<Shared>, popup: HWND) {
    let on = {
        let menus = shared.drawn_menus.borrow();
        let open = menus.open.as_ref();
        open.and_then(|o| match spot_at(o, o.pointer)? {
            (level, Spot::Strip(up)) if o.levels[level].popup.0 == popup => Some((level, up)),
            _ => None,
        })
    };
    let more = on.is_some_and(|(level, up)| scroll_by(shared, level, if up { -0.5 } else { 0.5 }));
    if !more {
        set_timer(popup, SCROLL_TIMER, None);
    }
}

// ---------------------------------------------------------------------------
// The popups' window procedure
// ---------------------------------------------------------------------------

/// The class procedure of the popups.
pub(super) unsafe extern "system" fn menu_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the menu class.
    unsafe { super::procs::class_proc(hwnd, msg, wparam, lparam, menu_message) }
}

fn menu_message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        // An accessibility object's work, from another thread.
        m if m == super::ui_thread::run_message() => {
            Some(super::ui_thread::run(hwnd, wparam, lparam))
        }
        m if m == end_message() && m != WM_NULL => {
            let ending = matches!(&shared.drawn_menus.borrow().open, Some(o) if o.ending.is_some());
            if ending {
                close(shared, End::Silent);
            }
            Some(LRESULT(0))
        }
        m if m == focus_message() && m != WM_NULL => {
            page_focused(shared);
            Some(LRESULT(0))
        }
        m if m == super::drawn_menu_uia::act_message() && m != WM_NULL => {
            act(shared, hwnd, wparam.0);
            Some(LRESULT(0))
        }
        m if m == query_message() && m != WM_NULL => Some(next_key(shared, hwnd, wparam, lparam)),
        WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
        WM_GESTURENOTIFY | WM_GESTURE => {
            let (level, more) = {
                let menus = shared.drawn_menus.borrow();
                let levels = &menus.open.as_ref()?.levels;
                let level = levels.iter().position(|l| l.popup.0 == hwnd)?;
                let l = &levels[level];
                (level, l.view().max_scroll > 0)
            };
            let under = |_| super::pan::Under {
                more,
                scrolls: true,
            };
            let scroll = |by| Some(scroll_pixels(shared, level, by));
            super::pan::in_popup(hwnd, msg, lparam, under, scroll)?;
            Some(LRESULT(0))
        }
        // The shadow is not the menu: what is under it takes the pointer.
        WM_NCHITTEST => {
            let (x, y) = (signed_x(lparam), signed_y(lparam));
            let inside = with_level(shared, hwnd, |_, l| {
                let a = l.area;
                x >= a.x && x < a.right() && y >= a.y && y < a.bottom()
            });
            Some(LRESULT(match inside {
                Some(true) => HTCLIENT as isize,
                _ => HTTRANSPARENT as isize,
            }))
        }
        WM_SETCURSOR => {
            arrow();
            Some(LRESULT(1))
        }
        WM_GETOBJECT => super::drawn_menu_uia::get_object(shared, hwnd, wparam, lparam),
        WM_TIMER if wparam.0 == HOVER_TIMER => {
            set_timer(hwnd, HOVER_TIMER, None);
            rested(shared);
            Some(LRESULT(0))
        }
        WM_TIMER if wparam.0 == SCROLL_TIMER => {
            scroll_on(shared, hwnd);
            Some(LRESULT(0))
        }
        WM_MOUSELEAVE => {
            // Onto another thread's window, which sends no move here.
            let mut at = POINT::default();
            // SAFETY: at is valid for writes.
            let _ = unsafe { GetCursorPos(&mut at) };
            let outside = {
                let menus = shared.drawn_menus.borrow();
                let open = menus.open.as_ref();
                open.is_some_and(|o| spot_at(o, at).is_none())
            };
            if outside {
                pointer_left(shared);
            }
            Some(LRESULT(0))
        }
        WM_CAPTURECHANGED => {
            // Taken away with the button still down: nothing is chosen.
            let was_pressed = {
                let menus = shared.drawn_menus.try_borrow_mut();
                menus.is_ok_and(|mut m| {
                    m.open
                        .as_mut()
                        .is_some_and(|o| std::mem::take(&mut o.pressed))
                })
            };
            if was_pressed {
                for level in 0..levels(shared) {
                    redraw(shared, level);
                }
            }
            Some(LRESULT(0))
        }
        // Destroyed from outside (its owner was, by the host): `close` takes
        // the levels out before it destroys them.
        WM_DESTROY => {
            if is_popup(shared, hwnd) {
                if let Some(open) = shared.drawn_menus.borrow_mut().open.as_mut() {
                    for level in &mut open.levels {
                        if level.popup.0 == hwnd {
                            level.popup.0 = HWND::default();
                        }
                    }
                }
                dismiss(shared);
            }
            None
        }
        _ => None,
    }
}

/// `work` with the menu and the level whose popup is `hwnd`.
fn with_level<T>(shared: &Shared, hwnd: HWND, work: impl FnOnce(&Open, &Level) -> T) -> Option<T> {
    let menus = shared.drawn_menus.try_borrow().ok()?;
    let open = menus.open.as_ref()?;
    let level = open.levels.iter().find(|l| l.popup.0 == hwnd)?;
    Some(work(open, level))
}

// ---------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------

struct MemoryDc(HDC);

impl MemoryDc {
    fn new() -> MemoryDc {
        // SAFETY: a memory DC, released on drop.
        MemoryDc(unsafe { CreateCompatibleDC(None) })
    }
}

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: our own DC, with its first objects selected again.
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}

/// A 32-bit picture GDI, Direct2D and we can all paint.
struct Picture {
    dc: MemoryDc,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl Picture {
    fn new(width: i32, height: i32) -> Option<Picture> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: top-down rows.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = MemoryDc::new();
        let mut bits = std::ptr::null_mut();
        // SAFETY: a DIB section selected into our own DC until drop.
        unsafe {
            let bitmap =
                CreateDIBSection(Some(dc.0), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let old = SelectObject(dc.0, bitmap.into());
            Some(Picture {
                dc,
                bitmap,
                old,
                bits: bits as *mut u8,
                width,
                height,
            })
        }
    }

    fn pixels(&mut self) -> &mut [u8] {
        // SAFETY: the section has width × height × 4 bytes while the bitmap
        // lives; GDI's batched drawing into it is flushed first.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.width * self.height * 4) as usize)
        }
    }

    fn canvas(&mut self) -> Canvas<'_> {
        let (width, height) = (self.width, self.height);
        Canvas {
            pixels: self.pixels(),
            width,
            height,
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: our own bitmap, out of the DC before it is deleted.
        unsafe {
            SelectObject(self.dc.0, self.old);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

/// Paint level `index` as it is now, shadow included: premultiplied, the
/// size of its window.
fn paint(shared: &Shared, open: &Open, index: usize) -> Option<Picture> {
    let level = open.levels.get(index)?;
    let (w, h) = (level.area.w, level.area.h);
    let (layout, view, c) = (&level.layout, level.view(), &open.look.colors);
    let scale = open.dpi as f32 / 96.0;
    let rgb = |c: Rgba| [c.r, c.g, c.b];
    let whole = Area { x: 0, y: 0, w, h };
    let mut body = Picture::new(w, h)?;
    let shown = view.top..view.top + view.height;
    let rows: Vec<(usize, Area)> = (0..layout.rows.len())
        .map(|i| (i, layout.row_area(i, &view)))
        .filter(|(_, a)| a.bottom() > shown.start && a.y < shown.end)
        .collect();
    let colors_of = |i: usize| match layout.rows[i].kind {
        RowKind::Item { enabled: false } => &c.disabled,
        _ if level.highlighted == Some(i) => {
            // Not the row whose submenu the pointer went on into.
            let left = open
                .levels
                .get(index + 1)
                .is_some_and(|c| c.from == Some(i));
            if open.pressed && !left {
                &c.pressed
            } else {
                &c.highlighted
            }
        }
        _ => &c.rest,
    };
    {
        let mut canvas = body.canvas();
        canvas.fill(whole, 0.0, rgb(c.background), (0, h));
        for (i, area) in &rows {
            match layout.rows[*i].kind {
                RowKind::Separator => {
                    let line = to_px(open.look.menu.separator_width, open.dpi).max(1);
                    let y = area.y + (area.h - line) / 2;
                    let edge = layout.border;
                    let area = Area {
                        x: edge,
                        y,
                        w: w - 2 * edge,
                        h: line,
                    };
                    canvas.fill(area, 0.0, rgb(c.separator), (0, h));
                }
                _ => {
                    if let Some(fill) = colors_of(*i).fill {
                        // The gap to its neighbours is the menu's padding.
                        let gap = layout.inset_y - layout.border;
                        let area = Area {
                            y: area.y + gap,
                            h: (area.h - 2 * gap).max(1),
                            ..*area
                        };
                        let radius = open.look.menu.item_radius * scale;
                        canvas.fill(area, radius, rgb(fill), (0, h));
                    }
                }
            }
        }
    }
    let mut marks = Vec::new();
    let mut mark = |icon: Icon, x: i32, size: i32, row: &Area, color: Rgba| {
        let y = row.y + (row.h - size) / 2;
        marks.push(Mark::Icon {
            rect: D2D_RECT_F {
                left: x as f32,
                top: y as f32,
                right: (x + size) as f32,
                bottom: (y + size) as f32,
            },
            path: aluminium_core::view::fallback_path(icon),
            color,
            // The contract's fallback stroke: 2/24 of the icon's size.
            width: 2.0 * size as f32 / 24.0,
        });
    };
    let mut texts: Vec<(&str, RECT, DRAW_TEXT_FORMAT, Rgba)> = Vec::new();
    let shortcuts: Vec<Option<String>> = rows
        .iter()
        .map(|(i, _)| {
            let item = item_of(&level.menu, &layout.rows[*i])?;
            item.shortcut.and_then(shortcut_text)
        })
        .collect();
    for ((i, area), shortcut) in rows.iter().zip(&shortcuts) {
        let row = &layout.rows[*i];
        let color = colors_of(*i);
        let mut title_color = color.text;
        let title = match &level.menu.entries[row.entry] {
            NativeMenuEntry::Item(item) => {
                if item.style.known() == MenuItemStyle::Destructive {
                    title_color = color.destructive;
                }
                if let (Some(x), Some(true)) = (layout.mark_x, item.checked) {
                    mark(Icon::Check, x, layout.icon, area, title_color);
                }
                if let (Some(x), Some(icon)) = (layout.icon_x, logic::icon_of(item)) {
                    mark(icon, x, layout.icon, area, title_color);
                }
                &item.title
            }
            NativeMenuEntry::Submenu(sub) => {
                let x = layout.tail_right - layout.chevron;
                mark(Icon::ChevronRight, x, layout.chevron, area, color.secondary);
                &sub.title
            }
            _ => continue,
        };
        let line = |left, right| RECT {
            left,
            top: area.y,
            right,
            bottom: area.bottom(),
        };
        let format = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
        texts.push((
            title,
            line(layout.text_x, layout.text_right),
            format | DT_END_ELLIPSIS,
            title_color,
        ));
        if let Some(shortcut) = shortcut {
            texts.push((
                shortcut,
                line(layout.text_right, layout.tail_right),
                format | DT_RIGHT,
                color.secondary,
            ));
        }
    }
    let client = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    paint_marks(shared, body.dc.0, &client, &marks);
    // SAFETY: drawing into our own DC, whose font and clip are put back.
    unsafe {
        let dc = body.dc.0;
        let old = SelectObject(dc, open.font.font.into());
        SetBkMode(dc, TRANSPARENT);
        IntersectClipRect(dc, 0, shown.start, w, shown.end);
        for (text, mut rect, format, color) in texts {
            SetTextColor(dc, colorref(color));
            let mut units: Vec<u16> = text.encode_utf16().collect();
            if !units.is_empty() {
                DrawTextW(dc, &mut units, &mut rect, format);
            }
        }
        SelectClipRgn(dc, None);
        SelectObject(dc, old);
    }
    if view.max_scroll > 0 {
        // The strips, over what the rows left of them.
        let strip = |y: i32, h: i32| Area { x: 0, y, w, h };
        let mut canvas = body.canvas();
        canvas.fill(strip(0, shown.start), 0.0, rgb(c.background), (0, h));
        canvas.fill(
            strip(shown.end, h - shown.end),
            0.0,
            rgb(c.background),
            (0, h),
        );
        let mut marks = Vec::new();
        let size = layout.chevron;
        for (icon, middle, more) in [
            (
                Icon::ChevronUp,
                shown.start - layout.strip / 2,
                view.scroll > 0,
            ),
            (
                Icon::ChevronDown,
                shown.end + layout.strip / 2,
                view.scroll < view.max_scroll,
            ),
        ] {
            let color = if more { c.rest.text } else { c.disabled.text };
            let (x, y) = ((w - size) / 2, middle - size / 2);
            marks.push(Mark::Icon {
                rect: D2D_RECT_F {
                    left: x as f32,
                    top: y as f32,
                    right: (x + size) as f32,
                    bottom: (y + size) as f32,
                },
                path: aluminium_core::view::fallback_path(icon),
                color,
                width: 2.0 * size as f32 / 24.0,
            });
        }
        paint_marks(shared, body.dc.0, &client, &marks);
    }
    let radius = radius_of(open);
    if layout.border > 0 {
        body.canvas()
            .outline(whole, radius, layout.border, rgb(c.border));
    }
    let shadow = shadow_of(open);
    let [l, t, r, b] = logic::margins(shadow);
    let mut window = Picture::new(w + l + r, h + t + b)?;
    logic::compose(
        body.pixels(),
        (w, h),
        radius,
        shadow.map(|s| (s, level.shadow.as_slice())),
        window.pixels(),
    );
    Some(window)
}

/// Paint `level` and put it on the screen where it belongs.
fn redraw(shared: &Shared, level: usize) {
    let painted = {
        let menus = shared.drawn_menus.borrow();
        let Some(open) = menus.open.as_ref() else {
            return;
        };
        let Some(l) = open.levels.get(level) else {
            return;
        };
        let [left, top, ..] = logic::margins(shadow_of(open));
        paint(shared, open, level).map(|p| (p, l.popup.0, (l.area.x - left, l.area.y - top)))
    };
    let Some((mut picture, hwnd, (x, y))) = painted else {
        return;
    };
    let _ = picture.pixels();
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    // Not borrowed: a window that moves hears of it.
    // SAFETY: a live layered window of this thread, and a picture that
    // outlives the call.
    let updated = unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&POINT { x, y }),
            Some(&SIZE {
                cx: picture.width,
                cy: picture.height,
            }),
            Some(picture.dc.0),
            Some(&POINT::default()),
            windows::Win32::Foundation::COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
        .is_ok()
    };
    if updated {
        let mut menus = shared.drawn_menus.borrow_mut();
        let l = menus.open.as_mut().and_then(|o| o.levels.get_mut(level));
        if let Some(l) = l.filter(|l| l.popup.0 == hwnd) {
            l.shown = Some((picture, (x, y)));
        }
    }
}

// ---------------------------------------------------------------------------
// UI Automation's side
// ---------------------------------------------------------------------------

/// One row as UI Automation has it.
pub(super) struct Element {
    pub(super) name: String,
    pub(super) shortcut: Option<String>,
    pub(super) kind: RowKind,
    pub(super) checked: Option<bool>,
    /// The row's submenu is open.
    pub(super) expanded: bool,
    /// On the screen, pixels.
    pub(super) area: Area,
    /// Scrolled out of the menu.
    pub(super) hidden: bool,
}

/// One popup as UI Automation has it.
pub(super) struct Reading {
    pub(super) number: u32,
    pub(super) name: String,
    pub(super) elements: Vec<Element>,
    /// The row with the keyboard focus: the highlighted one of the level
    /// the keyboard is in, and on any other level none (a level a submenu
    /// opened from keeps that row highlighted, without the focus).
    pub(super) focused: Option<usize>,
}

pub(super) fn read(shared: &Shared, hwnd: HWND) -> Option<Reading> {
    with_level(shared, hwnd, |open, level| {
        let at = open.levels.iter().position(|l| l.number == level.number);
        let child = at.and_then(|at| open.levels.get(at + 1)).map(|c| c.from);
        let view = level.view();
        let shown = level.area.y + view.top..level.area.y + view.top + view.height;
        let elements = level
            .layout
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let item = item_of(&level.menu, row);
                let area = level.row_area(i);
                Element {
                    name: logic::title(&level.menu.entries[row.entry]).to_owned(),
                    shortcut: item.and_then(|i| i.shortcut).and_then(shortcut_text),
                    kind: row.kind,
                    checked: item.and_then(|i| i.checked),
                    expanded: child == Some(Some(i)),
                    area,
                    hidden: area.bottom() <= shown.start || area.y >= shown.end,
                }
            })
            .collect();
        Reading {
            number: level.number,
            name: level.menu.title.clone(),
            elements,
            focused: level.highlighted.filter(|_| at == Some(open.active)),
        }
    })
}

/// What a client asks of a row; posted to its popup, so that what it leads
/// to runs from the app's loop and not inside the client's call.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    Press,
    Expand,
    Collapse,
    Highlight,
}

impl Act {
    pub(super) fn packed(self, row: usize) -> usize {
        row << 2 | self as usize
    }
}

fn act(shared: &Rc<Shared>, hwnd: HWND, packed: usize) {
    let Some(level) = level_of(shared, hwnd) else {
        return;
    };
    let row = packed >> 2;
    if !selectable(shared, level, row) {
        return;
    }
    match packed & 3 {
        a if a == Act::Press as usize => press_row(shared, level, row, true),
        a if a == Act::Expand as usize => open_submenu(shared, level, row, true),
        // Only the row whose submenu is open has one to collapse.
        a if a == Act::Collapse as usize => {
            let open_from_row = {
                let menus = shared.drawn_menus.borrow();
                let open = menus.open.as_ref();
                open.and_then(|o| o.levels.get(level + 1))
                    .is_some_and(|child| child.from == Some(row))
            };
            if open_from_row {
                truncate(shared, level + 1);
            }
        }
        _ => {
            truncate(shared, level + 1);
            highlight(shared, level, Some(row), true);
        }
    }
}

// ---------------------------------------------------------------------------
// Test driver access
// ---------------------------------------------------------------------------

/// Whether a helper is choosing from a menu: the pump goes on until it is
/// done, as it did while a native menu's loop ran.
pub(super) fn answering(shared: &Shared) -> bool {
    let menus = shared.drawn_menus.try_borrow();
    menus.is_ok_and(|m| {
        m.helper
            .as_ref()
            .is_some_and(|busy| busy.load(Ordering::Acquire))
    })
}

/// The open context menu of `window` that nobody is answering.
pub(super) fn held(shared: &Shared, window: WindowId) -> Option<HWND> {
    if answering(shared) {
        return None;
    }
    let menus = shared.drawn_menus.borrow();
    let open = menus.open.as_ref()?;
    match open.purpose {
        Purpose::Context { window: of, .. } if of == window => {
            open.levels.first().map(|l| l.popup.0)
        }
        _ => None,
    }
}

/// The titles popup `hwnd` shows, a submenu's followed by ` ▸`.
pub(super) fn titles(shared: &Shared, hwnd: HWND) -> Option<Vec<String>> {
    with_level(shared, hwnd, |_, l| {
        let rows = l.layout.rows.iter();
        rows.filter(|r| r.kind != RowKind::Separator)
            .map(|r| {
                let title = logic::title(&l.menu.entries[r.entry]);
                let submenu = r.kind == RowKind::Submenu;
                format!("{title}{}", if submenu { " ▸" } else { "" })
            })
            .collect()
    })
}

pub(super) fn last_titles(shared: &Shared) -> Option<Vec<String>> {
    shared.drawn_menus.borrow().last.clone()
}

pub(super) fn forget_titles(shared: &Shared) {
    shared.drawn_menus.borrow_mut().last = None;
}

/// Every open level as it is on the screen, the first below: the picture
/// its window was last given, with its shadow (straight alpha), and where
/// that is on the screen. A level whose window was never given one is left
/// out: it shows nothing.
pub(super) fn pictures(shared: &Shared) -> Vec<(WindowCapture, (i32, i32))> {
    let mut menus = shared.drawn_menus.borrow_mut();
    let Some(open) = menus.open.as_mut() else {
        return Vec::new();
    };
    open.levels
        .iter_mut()
        .filter_map(|l| {
            let (picture, at) = l.shown.as_mut()?;
            let mut rgba = Vec::with_capacity(picture.pixels().len());
            for p in picture.pixels().as_chunks::<4>().0 {
                let a = u32::from(p[3]);
                let straight = |c: u8| {
                    ((u32::from(c) * 255 + a / 2).checked_div(a))
                        .unwrap_or(0)
                        .min(255)
                };
                rgba.extend_from_slice(&[
                    straight(p[2]) as u8,
                    straight(p[1]) as u8,
                    straight(p[0]) as u8,
                    p[3],
                ]);
            }
            let image = WindowCapture::new(picture.width as u32, picture.height as u32, rgba);
            Some((image, *at))
        })
        .collect()
}

/// Give the open menu a test driver's answer: choose what `path` names, or
/// dismiss it. A helper thread presses the keys a user would, each once the
/// one before was handled, sent where the keyboard's go.
pub(super) fn answer(shared: &Shared, path: Option<Vec<MenuPick>>) {
    let Some(popup) = popup_at(shared, 0) else {
        return;
    };
    // SAFETY: a plain query.
    let thread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
    let answering = Arc::new(Answering {
        number: super::ui_thread::fresh_number(),
        popup: popup.0 as isize,
        receiver: thread,
        sender: AtomicU32::new(0),
        path: path.unwrap_or_default(),
        reply: Mutex::new(None),
    });
    let busy = Arc::new(AtomicBool::new(true));
    {
        let mut menus = shared.drawn_menus.borrow_mut();
        menus.helper = Some(busy.clone());
        if let Some(open) = menus.open.as_mut() {
            open.answering = Some(answering.clone());
        }
    }
    #[cfg(test)]
    LIVE_REQUESTS.fetch_add(1, Ordering::SeqCst);
    super::driver_menus::on_answering_thread(move || {
        let done = Done(busy);
        press_keys(thread, &answering);
        // Gone before the helper counts as done.
        drop(answering);
        drop(done);
    });
}

/// A test driver's helper choosing from one opening of a menu ([`answer`]).
/// The opening and the helper share it, and nothing else: the message the
/// helper asks with ([`query_message`]) carries only its number and the
/// helper's thread, which must match.
pub(super) struct Answering {
    /// Names this request; see [`super::ui_thread::fresh_number`].
    number: u64,
    /// The opening's first popup, which the questions go to.
    popup: isize,
    /// The menu's thread.
    receiver: u32,
    /// The helper's thread, once it runs.
    sender: AtomicU32,
    /// What to choose; empty: dismiss.
    path: Vec<MenuPick>,
    /// The menu's last answer: the next key on the way, and how many keys
    /// the menu has had.
    reply: Mutex<Option<(u16, usize)>>,
}

impl Answering {
    fn ticket(&self) -> super::ui_thread::Ticket {
        super::ui_thread::Ticket {
            number: self.number,
            window: self.popup,
            receiver: self.receiver,
            sender: self.sender.load(Ordering::Acquire),
        }
    }
}

#[cfg(test)]
impl Drop for Answering {
    fn drop(&mut self) {
        LIVE_REQUESTS.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
/// Tests: how many helper requests ([`Answering`]) are alive.
pub(super) static LIVE_REQUESTS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Clears the flag of a helper however it ends.
struct Done(Arc<AtomicBool>);

impl Drop for Done {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[cfg(test)]
type BeforeQuery = Box<dyn FnOnce(u64, HWND) + Send>;

#[cfg(test)]
/// Tests: run on the helper's thread before its first question, with the
/// request's number and the popup it asks.
pub(super) static BEFORE_FIRST_QUERY: Mutex<Option<BeforeQuery>> = Mutex::new(None);

#[cfg(test)]
/// Tests: whether the open menu has a helper's request.
pub(super) fn has_helper_request(shared: &Shared) -> bool {
    let menus = shared.drawn_menus.borrow();
    menus.open.as_ref().is_some_and(|o| o.answering.is_some())
}

pub(super) fn query_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    private_message(&ID, w!("Aluminium.MenuQuery"))
}

fn press_keys(thread: u32, answering: &Answering) {
    use std::time::{Duration, Instant};
    use windows::Win32::UI::WindowsAndMessaging::{GetGUIThreadInfo, SendMessageW, GUITHREADINFO};
    // SAFETY: a plain query.
    let me = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
    answering.sender.store(me, Ordering::Release);
    let popup = HWND(answering.popup as *mut _);
    #[cfg(test)]
    if let Some(before) = BEFORE_FIRST_QUERY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        before(answering.number, popup);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    let ask = || {
        let (number, sender) = (WPARAM(answering.number as usize), LPARAM(me as isize));
        // SAFETY: plain data in, a number out: 1 when the menu answered
        // (into `answering.reply`), 0 from a window or menu that is gone.
        let there =
            unsafe { SendMessageW(popup, query_message(), Some(number), Some(sender)).0 == 1 };
        let reply = answering.reply.lock().unwrap_or_else(|e| e.into_inner());
        there.then_some(*reply).flatten()
    };
    while let Some((vk, keys)) = ask() {
        if Instant::now() > deadline {
            return;
        }
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: info is valid for writes and sized.
        let _ = unsafe { GetGUIThreadInfo(thread, &mut info) };
        let to = if info.hwndFocus.0.is_null() {
            popup
        } else {
            info.hwndFocus
        };
        super::driver_shell::post_key(to, VIRTUAL_KEY(vk));
        // Until it was handled: pressed twice, Return would reach the app.
        while ask().is_some_and(|(_, now)| now == keys) {
            if Instant::now() > deadline {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// [`query_message`] at `hwnd` from a test driver's helper: answer into
/// its [`Answering`]. Only a delivery the open menu's request accepts
/// ([`super::ui_thread::accepts`]: its number, sent by the helper's thread
/// of this process, to the opening's first popup, on this thread) gets an
/// answer; any other gets 0 and changes nothing. A request ends with its
/// opening, so a number from an earlier one is no longer anybody's.
fn next_key(shared: &Shared, hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    use super::ui_thread::{accepts, own_process, turned_away, Delivery};
    let delivery = Delivery::current(hwnd, wparam, lparam);
    let menus = shared.drawn_menus.borrow();
    let Some((open, answering)) = menus.open.as_ref().and_then(|open| {
        let answering = open.answering.as_ref()?;
        accepts(&answering.ticket(), &delivery, own_process()).then_some((open, answering))
    }) else {
        turned_away();
        return LRESULT(0);
    };
    let key = key_towards(open, &answering.path).0;
    *answering.reply.lock().unwrap_or_else(|e| e.into_inner()) = Some((key, open.keys));
    LRESULT(1)
}

/// The key that comes next on the way to `path`: Escape where it leads
/// nowhere (an empty path, or an item that is disabled or not there).
fn key_towards(open: &Open, path: &[MenuPick]) -> VIRTUAL_KEY {
    for (i, pick) in path.iter().enumerate() {
        let Some(level) = open.levels.get(i) else {
            return VK_ESCAPE;
        };
        let row = level.layout.rows.iter().position(|r| {
            let entry = &level.menu.entries[r.entry];
            r.kind != RowKind::Separator
                && match pick {
                    MenuPick::Title(title) => logic::title(entry) == title,
                    MenuPick::Command(command) => {
                        item_of(&level.menu, r).is_some_and(|i| i.id.0 == u64::from(*command))
                    }
                }
        });
        let last = i + 1 == path.len();
        let Some(row) = row.filter(|&r| {
            let r = &level.layout.rows[r];
            r.selectable() && last == (r.kind != RowKind::Submenu)
        }) else {
            return VK_ESCAPE;
        };
        let into = open.levels.get(i + 1).is_some_and(|l| l.from == Some(row));
        if !last && into && open.active > i {
            continue;
        }
        return match level.highlighted == Some(row) && open.active == i {
            true if last => VK_RETURN,
            true => VK_RIGHT,
            false if open.active > i => VK_LEFT,
            false => VK_DOWN,
        };
    }
    VK_ESCAPE
}

/// The rows of the deepest open level: title, checked, disabled.
#[cfg(test)]
pub(super) fn rows(shared: &Shared) -> Vec<(String, bool, bool)> {
    let menus = shared.drawn_menus.borrow();
    let Some(level) = menus.open.as_ref().and_then(|o| o.levels.last()) else {
        return Vec::new();
    };
    let items = level.layout.rows.iter();
    items
        .filter(|r| r.kind != RowKind::Separator)
        .map(|r| {
            let item = item_of(&level.menu, r);
            (
                logic::title(&level.menu.entries[r.entry]).to_owned(),
                item.is_some_and(|i| i.checked == Some(true)),
                !r.selectable(),
            )
        })
        .collect()
}

/// For this crate's tests: what is open, level by level.
#[cfg(test)]
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Shown {
    pub(super) popup: isize,
    pub(super) area: Area,
    pub(super) highlighted: Option<String>,
    /// Each row's title and its highlight on the screen.
    pub(super) rows: Vec<(String, Area)>,
    pub(super) scroll: i32,
    pub(super) max_scroll: i32,
    pub(super) background: Rgba,
    pub(super) dpi: u32,
}

#[cfg(test)]
pub(super) fn shown(shared: &Shared) -> Vec<Shown> {
    let menus = shared.drawn_menus.borrow();
    let Some(open) = menus.open.as_ref() else {
        return Vec::new();
    };
    let levels = open.levels.iter();
    levels
        .map(|l| {
            let title = |i: usize| logic::title(&l.menu.entries[l.layout.rows[i].entry]).to_owned();
            Shown {
                popup: l.popup.0 .0 as isize,
                area: l.area,
                highlighted: l.highlighted.map(title),
                rows: (0..l.layout.rows.len())
                    .map(|i| (title(i), l.row_area(i)))
                    .collect(),
                scroll: l.scroll,
                max_scroll: l.view().max_scroll,
                background: open.look.colors.background,
                dpi: open.dpi,
            }
        })
        .collect()
}
