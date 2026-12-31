//! The menu bar drawn in the app's theme (W6-M1 part 2), as WinUI's
//! `MenuBar`: a strip of titles at the top of the client area, above the
//! command bar, whose menus are drawn menus (`drawn_menu.rs`).
//!
//! * **The bar decides.** A bar whose own presentation is `Drawn`
//!   (`Mutation::SetMenuBar`'s `presentation`) gets the strip and no
//!   `HMENU`; a native bar keeps every menu native (`menus.rs`). In the
//!   strip, a menu that asks for `Native` opens as a native popup under its
//!   drawn title; Left, Right and the pointer go on from it to a neighbour
//!   as from a drawn one ([`Tracking`]).
//! * **One row.** The strip is one row high and never wraps: the titles
//!   that do not fit go into a "…" menu at its end, each as a submenu
//!   (`menu_bar_logic.rs`). It never raises the window's minimum width.
//! * **The content keeps its size**: the window grows or shrinks by the
//!   strip's height as it comes and goes (`command_bar::content_moved`), as
//!   for a native bar.
//! * **Bar mode.** Alt or F10 alone (`WM_SYSCOMMAND` `SC_KEYMENU`, as
//!   Windows sends for a native bar) puts the keyboard on the first title;
//!   the keyboard focus stays where it is, and the strip takes the keys
//!   ([`filter`]) until Alt, F10, Escape or a press elsewhere leaves. A
//!   web page's keys go to the browser's process, so while in bar mode the
//!   window holds the focus in its place and gives it back after.
//! * **The pointer.** A press on a title opens its menu and a press on the
//!   open title closes it; with a menu open, moving over another title
//!   opens that one instead.
//! * **Changes wait** behind the open menu as for a native bar:
//!   `menus::bar_opened` and `bar_closed` hold them, across switches from
//!   one title to the next.
//! * **Alerts.** A blocked window's strip takes no press, key or UI
//!   Automation action (`command_bar::blocked`).

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::OnceLock;

use aluminium_core::protocol::{
    CornerRadii, MenuPresentation, NativeMenu, NativeMenuEntry, Rgba, WidgetKind, WindowId,
};
use aluminium_core::theme::{ThemePlace, TypeStyle};

use super::draw::Mark;
use super::drawn_menu::{self, End, Purpose, Request};
use super::palette::{sys_color, Palette};
use super::state::{Shared, State};
use super::util::{colorref, key, signed_x, signed_y};
use crate::alert_layout::Area;
use crate::drawn_menu_logic::Anchor;
use crate::logic::to_px;
use crate::menu_bar_logic::{
    self as logic, Placed, Slot, MORE, STRIP_HEIGHT, STRIP_INSET, TITLE_PADDING,
};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateCompatibleDC, CreateSolidBrush, DeleteDC, DeleteObject,
    DrawTextW, EndPaint, FillRect, GetTextExtentPoint32W, InvalidateRect, SelectObject, SetBkMode,
    SetTextColor, COLOR_HIGHLIGHTTEXT, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HDC,
    HFONT, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VIRTUAL_KEY, VK_CONTROL,
    VK_DOWN, VK_ESCAPE, VK_F10, VK_LEFT, VK_LWIN, VK_MENU, VK_RETURN, VK_RIGHT, VK_RWIN, VK_SHIFT,
    VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DestroyMenu, DestroyWindow, EndMenu, FindWindowExW,
    GetClientRect, IsChild, PostMessageW, RegisterWindowMessageW, SetForegroundWindow,
    SetWindowPos, SetWindowsHookExW, TrackPopupMenuEx, UnhookWindowsHookEx, HMENU, HWND_TOP,
    MF_POPUP, MSG, MSGF_MENU, SWP_NOACTIVATE, SWP_SHOWWINDOW, TPMPARAMS, TPM_LEFTALIGN,
    TPM_RETURNCMD, TPM_RIGHTALIGN, TPM_TOPALIGN, TPM_VERTICAL, WH_MSGFILTER, WINDOW_EX_STYLE,
    WM_ERASEBKGND, WM_GETOBJECT, WM_KEYDOWN, WM_KEYFIRST, WM_KEYLAST, WM_KEYUP, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCLBUTTONDOWN, WM_NULL, WM_PAINT, WM_PRINTCLIENT,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WS_CHILD, WS_CLIPSIBLINGS, WS_VISIBLE,
};

#[cfg(test)]
thread_local! {
    /// How many `SC_KEYMENU` commands windows of this thread were sent.
    static KEY_MENUS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// For the tests: how many `SC_KEYMENU` commands windows of this thread
/// were sent so far (`key_menu` sees each).
#[cfg(test)]
pub(super) fn key_menus_seen() -> usize {
    KEY_MENUS.with(|n| n.get())
}

/// The strip's class.
pub(super) const STRIP_CLASS: PCWSTR = w!("AluminiumMenuBar");
/// Bit 30 of a key message's `lParam`: the key was down already.
const REPEATED: isize = 1 << 30;

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// A window's strip.
pub(super) struct Strip {
    pub(super) hwnd: HWND,
    /// The bar's titles, in order, as last laid out.
    titles: Vec<String>,
    /// Where each title shown is, and "…" if any went into it.
    placed: Vec<Placed>,
    /// The titles' font: the window theme's menu text, as the strip's
    /// menus have, and the DPI and style it was made for.
    font: Option<drawn_menu::Font>,
    font_key: Option<FontKey>,
    /// The title under the pointer.
    hover: Option<Slot>,
    /// The title the keyboard is on: in bar mode, or with its menu open.
    keyed: Option<Slot>,
    /// The title whose menu is open, or about to open.
    open: Option<Slot>,
    /// Bar mode: the keyboard is the strip's, the focus where it was.
    mode: bool,
    /// How the open menu's end goes on.
    after: After,
    /// Alt went down in bar mode with no key since: its release leaves.
    alt_down: bool,
    /// A web page's focus, held by the window while in bar mode.
    borrowed: Option<HWND>,
    /// Bumped whenever the titles or their places change (UI Automation).
    pub(super) generation: u32,
    size_px: (i32, i32),
    /// Smoked over while a modal surface covers the window.
    dimmed: bool,
    /// The bar index of the open "…"'s first row: its rows are the hidden
    /// menus from there on, as they were when it opened (the bar holds its
    /// changes while it is open).
    more_from: usize,
}

/// How the end of a menu of the strip goes on.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum After {
    /// Bar mode ends.
    #[default]
    Leave,
    /// Back to its title, in bar mode (Escape).
    Title,
    /// On to another title, whose menu opens next.
    Switch,
}

thread_local! {
    /// The keys whose press bar mode took: their releases are its too.
    static TAKEN: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
    /// The native popup of a drawn bar being tracked.
    static TRACKING: RefCell<Option<Tracking>> = const { RefCell::new(None) };
    /// Tracking's hook, for the leak tests.
    static NATIVE_HOOK: Cell<isize> = const { Cell::new(0) };
}

fn strip_px(dpi: u32) -> i32 {
    to_px(STRIP_HEIGHT, dpi)
}

/// Window `window`'s strip height in pixels; zero without one.
pub(super) fn height_px(st: &State, window: WindowId) -> i32 {
    st.shell
        .windows
        .get(&window.0)
        .filter(|w| w.strip.is_some())
        .map_or(0, |w| strip_px(w.dpi))
}

/// Whether top-level `hwnd` shows a drawn menu bar (`chrome.rs` asks, as it
/// asks `GetMenu` for a native one).
pub(super) fn has_strip(hwnd: HWND) -> bool {
    // SAFETY: a plain query.
    unsafe { FindWindowExW(Some(hwnd), None, STRIP_CLASS, PCWSTR::null()) }
        .is_ok_and(|strip| !strip.is_invalid())
}

/// Window `window`'s strip window.
pub(super) fn strip(shared: &Shared, window: WindowId) -> Option<HWND> {
    let st = shared.state.try_borrow().ok()?;
    st.shell
        .windows
        .get(&window.0)?
        .strip
        .as_ref()
        .map(|s| s.hwnd)
}

fn window_of_strip(st: &State, strip: HWND) -> Option<(WindowId, HWND)> {
    st.shell
        .windows
        .iter()
        .find(|(_, w)| w.strip.as_ref().is_some_and(|s| s.hwnd == strip))
        .map(|(id, w)| (WindowId(*id), w.hwnd))
}

fn with_strip<T>(
    shared: &Shared,
    window: WindowId,
    work: impl FnOnce(&mut Strip) -> T,
) -> Option<T> {
    let mut st = shared.state.try_borrow_mut().ok()?;
    st.shell
        .windows
        .get_mut(&window.0)?
        .strip
        .as_mut()
        .map(work)
}

fn read_strip<T>(
    shared: &Shared,
    window: WindowId,
    work: impl FnOnce(&Strip, u32) -> T,
) -> Option<T> {
    let st = shared.state.try_borrow().ok()?;
    let w = st.shell.windows.get(&window.0)?;
    w.strip.as_ref().map(|s| work(s, w.dpi))
}

fn invalidate(hwnd: HWND) {
    // SAFETY: plain invalidation of a window of this thread (or none).
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

/// The title of slot `slot` of `strip`.
fn title_of(strip: &Strip, slot: Slot) -> String {
    match slot {
        Slot::Title(i) => strip.titles.get(i).cloned().unwrap_or_default(),
        Slot::More => MORE.to_owned(),
    }
}

/// Where slot `p` is on the screen.
fn screen_area(strip: &Strip, p: &Placed) -> Area {
    let mut origin = POINT::default();
    // SAFETY: plain coordinate conversion on a live window.
    unsafe {
        let _ = ClientToScreen(strip.hwnd, &mut origin);
    }
    Area {
        x: origin.x + p.x,
        y: origin.y,
        w: p.w,
        h: strip.size_px.1,
    }
}

/// The titles window `window`'s strip shows, "…" included, each with its
/// area on the screen.
pub(super) fn titles(shared: &Shared, window: WindowId) -> Vec<(String, Area)> {
    read_strip(shared, window, |s, _| {
        s.placed
            .iter()
            .map(|p| (title_of(s, p.slot), screen_area(s, p)))
            .collect()
    })
    .unwrap_or_default()
}

/// The title the keyboard is on, in bar mode or with its menu open.
#[cfg(test)]
pub(super) fn highlighted(shared: &Shared, window: WindowId) -> Option<String> {
    read_strip(shared, window, |s, _| s.keyed.map(|k| title_of(s, k))).flatten()
}

/// The slot of window `window`'s strip at screen point `at`.
pub(super) fn slot_at_screen(shared: &Shared, window: WindowId, at: POINT) -> Option<Slot> {
    read_strip(shared, window, |s, _| {
        s.placed.iter().find_map(|p| {
            let a = screen_area(s, p);
            let inside = at.x >= a.x && at.x < a.right() && at.y >= a.y && at.y < a.bottom();
            inside.then_some(p.slot)
        })
    })
    .flatten()
}

/// The slots window `window`'s strip shows, in order.
pub(super) fn slots(shared: &Shared, window: WindowId) -> Vec<Slot> {
    read_strip(shared, window, |s, _| {
        s.placed.iter().map(|p| p.slot).collect()
    })
    .unwrap_or_default()
}

/// For UI Automation: the strip's layout generation, the title the
/// keyboard is on in bar mode, and the title whose menu is open.
pub(super) fn uia_state(
    shared: &Shared,
    window: WindowId,
) -> Option<(u32, Option<Slot>, Option<Slot>)> {
    read_strip(shared, window, |s, _| {
        (s.generation, s.keyed.filter(|_| s.mode), s.open)
    })
}

/// UI Automation expanded a title: its menu opens from the loop, as from
/// the keyboard. With another title's menu open, it is the same switch as
/// the pointer's and the keyboard's.
pub(super) fn expand(shared: &Rc<Shared>, window: WindowId, slot: Slot) {
    match read_strip(shared, window, |s, _| s.open).flatten() {
        Some(open) if open == slot => {}
        Some(_) if tracking_native() => switch_native(slot, OPENED_BY_KEYBOARD),
        Some(_) => switch(shared, window, slot, true, false),
        None => post_open(shared, window, slot, OPENED_BY_KEYBOARD, None),
    }
}

/// From the open native popup to `to`'s menu: the popup ends and `to`'s
/// opens from the loop (`how` as [`open_message`]'s).
fn switch_native(to: Slot, how: isize) {
    let strip = TRACKING.with(|t| {
        t.borrow_mut().as_mut().map(|t| {
            t.switched = true;
            t.strip
        })
    });
    if let Some(strip) = strip {
        // SAFETY: a post to a live window of this thread; ends this
        // thread's menu loop.
        unsafe {
            let _ = PostMessageW(Some(strip), open_message(), WPARAM(code(to)), LPARAM(how));
            let _ = EndMenu();
        }
    }
}

/// The slot `by` places from `from` in window `window`'s strip, round the
/// ends.
pub(super) fn neighbour(shared: &Shared, window: WindowId, from: Slot, by: isize) -> Option<Slot> {
    read_strip(shared, window, |s, _| logic::neighbour(&s.placed, from, by)).flatten()
}

// ---------------------------------------------------------------------------
// Coming and going
// ---------------------------------------------------------------------------

/// Give window `window` the strip (`drawn`) or take it away: the window
/// grows or shrinks by its height so the content keeps its size. Then it
/// shows the bar's titles as they are now.
pub(super) fn show(shared: &Rc<Shared>, window: WindowId, drawn: bool) {
    let Some((hwnd, dpi, had)) = shared
        .state
        .borrow()
        .shell
        .windows
        .get(&window.0)
        .map(|w| (w.hwnd, w.dpi, w.strip.is_some()))
    else {
        return;
    };
    match (drawn, had) {
        (true, false) => {
            if !create(shared, window, hwnd) {
                return;
            }
            super::command_bar::content_moved(shared, window, hwnd, dpi, strip_px(dpi));
        }
        (false, true) => {
            leave(shared, window);
            let strip = shared
                .state
                .borrow_mut()
                .shell
                .windows
                .get_mut(&window.0)
                .and_then(|w| w.strip.take());
            if let Some(strip) = strip {
                // SAFETY: the strip window is ours.
                unsafe {
                    let _ = DestroyWindow(strip.hwnd);
                }
            }
            super::command_bar::content_moved(shared, window, hwnd, dpi, -strip_px(dpi));
            super::command_bar::relayout(shared, window);
            return;
        }
        _ => {}
    }
    relayout(shared, window);
    super::command_bar::relayout(shared, window);
}

fn create(shared: &Rc<Shared>, window: WindowId, hwnd: HWND) -> bool {
    let raw = Rc::into_raw(shared.clone());
    // SAFETY: a child of a live window; `raw` is released by the window's
    // WM_NCDESTROY (`procs::handle_lifecycle`), or below if creation fails.
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            STRIP_CLASS,
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            Some(hwnd),
            None,
            Some(shared.hinstance),
            Some(raw as *const c_void),
        )
    };
    let strip = match created {
        Ok(strip) => strip,
        Err(_) => {
            // SAFETY: the window that would own it was never created.
            unsafe { drop(Rc::from_raw(raw)) };
            return false;
        }
    };
    super::input_method::keep_out(strip);
    if let Some(w) = shared.state.borrow_mut().shell.windows.get_mut(&window.0) {
        w.strip = Some(Strip {
            hwnd: strip,
            titles: Vec::new(),
            placed: Vec::new(),
            font: None,
            font_key: None,
            hover: None,
            keyed: None,
            open: None,
            mode: false,
            after: After::Leave,
            alt_down: false,
            borrowed: None,
            generation: 0,
            size_px: (0, 0),
            dimmed: false,
            more_from: 0,
        });
    }
    true
}

/// Lay window `window`'s strip out again: the bar's titles at its width
/// and DPI.
pub(super) fn relayout(shared: &Rc<Shared>, window: WindowId) {
    let Some((root, dpi, hwnd)) = ({
        let st = shared.state.borrow();
        st.shell
            .windows
            .get(&window.0)
            .and_then(|w| w.strip.as_ref().map(|s| (w.hwnd, w.dpi, s.hwnd)))
    }) else {
        return;
    };
    let titles = super::menus::bar_titles(shared);
    let mut client = RECT::default();
    // SAFETY: plain query on a live window.
    let _ = unsafe { GetClientRect(root, &mut client) };
    let width = client.right - client.left;
    let height = strip_px(dpi);
    let font = ensure_font(shared, window, dpi);
    let pad = 2 * to_px(TITLE_PADDING, dpi);
    let widths: Vec<i32> = titles.iter().map(|t| text_px(font, t) + pad).collect();
    let more = text_px(font, MORE) + pad;
    let placed = logic::fit(&widths, more, width, to_px(STRIP_INSET, dpi));
    let changed = with_strip(shared, window, |s| {
        let changed = s.placed != placed || s.titles != titles;
        let shown = |slot: Option<Slot>| slot.filter(|k| placed.iter().any(|p| p.slot == *k));
        s.hover = shown(s.hover);
        if s.mode && shown(s.keyed).is_none() {
            s.keyed = placed.first().map(|p| p.slot);
        }
        s.titles = titles;
        s.placed = placed;
        if changed || s.size_px != (width, height) {
            s.generation = s.generation.wrapping_add(1);
        }
        s.size_px = (width, height);
        changed
    })
    .unwrap_or(false);
    // SAFETY: a live child window of this thread.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            0,
            0,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    invalidate(hwnd);
    if changed {
        super::drawn_menu_bar_uia::structure_changed(shared, window);
    }
}

/// The bar changed (`menus::set_menu_bar`): every strip shows it.
pub(super) fn bar_changed(shared: &Rc<Shared>) {
    let windows: Vec<WindowId> = shared
        .state
        .borrow()
        .shell
        .windows
        .iter()
        .filter(|(_, w)| w.strip.is_some())
        .map(|(id, _)| WindowId(*id))
        .collect();
    for window in windows {
        relayout(shared, window);
    }
}

/// The DPI and style a strip's font was made for.
type FontKey = (u32, TypeStyle);

/// The style of window `window`'s titles: its theme's menu text, as its
/// menus have (`drawn_menu::look_of`).
fn title_style(shared: &Shared, window: WindowId) -> Option<TypeStyle> {
    let theme = shared.core.theme_at(ThemePlace::Window(window))?;
    Some(theme.menu().font)
}

/// The strip font at `dpi`, in the window theme's menu text (an app font
/// it names included); made again when either changes.
fn ensure_font(shared: &Shared, window: WindowId, dpi: u32) -> HFONT {
    let style = title_style(shared, window);
    let stale = read_strip(shared, window, |s, _| {
        s.font.is_none() || style.is_some_and(|style| s.font_key != Some((dpi, style)))
    }) == Some(true);
    if stale {
        let font = match style {
            Some(style) => drawn_menu::make_font(shared, &style, dpi),
            None => drawn_menu::Font {
                font: super::text::create_font(
                    &shared.state.borrow().face,
                    shared.body_size,
                    400,
                    dpi,
                ),
                _face: None,
            },
        };
        with_strip(shared, window, |s| {
            s.font = Some(font);
            s.font_key = style.map(|style| (dpi, style));
        });
    }
    read_strip(shared, window, |s, _| s.font.as_ref().map(|f| f.font))
        .flatten()
        .unwrap_or_default()
}

/// After a batch: a strip whose window theme's menu text changed (the
/// app's font or text size, say) is measured and painted again, and its
/// "…" cut-off follows.
pub(super) fn refresh_fonts(shared: &Rc<Shared>) {
    let strips: Vec<(WindowId, u32, Option<FontKey>)> = {
        let Ok(st) = shared.state.try_borrow() else {
            return;
        };
        st.shell
            .windows
            .iter()
            .filter_map(|(id, w)| w.strip.as_ref().map(|s| (WindowId(*id), w.dpi, s.font_key)))
            .collect()
    };
    for (window, dpi, key) in strips {
        let now = title_style(shared, window).map(|style| (dpi, style));
        if now.is_some() && now != key {
            relayout(shared, window);
            if let Some(hwnd) = strip(shared, window) {
                invalidate(hwnd);
            }
        }
    }
}

/// `text`'s width in pixels in `font`.
fn text_px(font: HFONT, text: &str) -> i32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.is_empty() {
        return 0;
    }
    let mut size = SIZE::default();
    // SAFETY: a memory DC owned here; the font is live.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, font.into());
        let _ = GetTextExtentPoint32W(dc, &units, &mut size);
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
    }
    size.cx + 1
}

/// A modal surface came or went: strips smoke over or clear.
pub(super) fn sync_scrims(shared: &Shared) {
    let (changed, covered): (Vec<HWND>, Vec<HWND>) = {
        let Ok(mut st) = shared.state.try_borrow_mut() else {
            return;
        };
        let covered: Vec<(u32, bool)> = st
            .shell
            .windows
            .keys()
            .map(|id| {
                let modal = super::keyboard::topmost_modal(&st, WindowId(*id)).is_some();
                (*id, modal)
            })
            .collect();
        let mut now_covered = Vec::new();
        let changed = covered
            .into_iter()
            .filter_map(|(id, covered)| {
                let s = st.shell.windows.get_mut(&id)?.strip.as_mut()?;
                (s.dimmed != covered).then(|| {
                    s.dimmed = covered;
                    if covered && (s.mode || s.open.is_some()) {
                        now_covered.push(s.hwnd);
                    }
                    s.hwnd
                })
            })
            .collect();
        (changed, now_covered)
    };
    for hwnd in changed {
        invalidate(hwnd);
    }
    // Its menu and bar mode end, from the loop: this runs inside a batch.
    for hwnd in covered {
        // SAFETY: a post to a live window of this thread.
        unsafe {
            let _ = PostMessageW(Some(hwnd), cover_message(), WPARAM(0), LPARAM(0));
        }
    }
}

// ---------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------

struct StripPaint {
    size: (i32, i32),
    dpi: u32,
    palette: Palette,
    face: Rgba,
    font: HFONT,
    fills: Vec<(RECT, Rgba)>,
    labels: Vec<(RECT, String, Rgba)>,
    focus: Option<RECT>,
    scrim: Option<Rgba>,
}

fn read_paint(shared: &Shared, hwnd: HWND) -> Option<StripPaint> {
    let st = shared.state.borrow();
    let (window, _) = window_of_strip(&st, hwnd)?;
    let w = st.shell.windows.get(&window.0)?;
    let s = w.strip.as_ref()?;
    let dpi = w.dpi;
    let palette = w.palette;
    let c = super::command_bar::strip_colors(palette);
    let inset = to_px(STRIP_INSET, dpi);
    let mut fills = Vec::new();
    let mut labels = Vec::new();
    let mut focus = None;
    for p in &s.placed {
        let r = RECT {
            left: p.x,
            top: inset,
            right: p.x + p.w,
            bottom: s.size_px.1 - inset,
        };
        let open = s.open == Some(p.slot);
        let keyed = s.keyed == Some(p.slot) && s.mode && s.open.is_none();
        let fill = if open {
            Some(c.pressed)
        } else if keyed || s.hover == Some(p.slot) {
            Some(c.hover)
        } else {
            None
        };
        let text = match (fill, palette) {
            (Some(_), Palette::HighContrast) => sys_color(COLOR_HIGHLIGHTTEXT),
            _ => c.text,
        };
        if let Some(fill) = fill {
            fills.push((r, fill));
        }
        if keyed {
            focus = Some(r);
        }
        labels.push((r, title_of(s, p.slot), text));
    }
    Some(StripPaint {
        size: s.size_px,
        dpi,
        palette,
        face: c.face,
        font: s.font.as_ref().map_or(HFONT::default(), |f| f.font),
        fills,
        labels,
        focus,
        scrim: s.dimmed.then(|| super::drawn_alert::colors(palette).smoke),
    })
}

fn rect_f(r: RECT) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left as f32,
        top: r.top as f32,
        right: r.right as f32,
        bottom: r.bottom as f32,
    }
}

fn paint(shared: &Shared, hwnd: HWND, hdc: HDC, print: bool) {
    let Some(p) = read_paint(shared, hwnd) else {
        return;
    };
    let all = RECT {
        left: 0,
        top: 0,
        right: p.size.0,
        bottom: p.size.1,
    };
    let painted = super::buffer::buffered(hdc, &all, |dc| {
        paint_into(shared, dc, &all, &p);
        true
    });
    // Straight onto the window, then. A print's DC may start elsewhere,
    // which Direct2D ignores (`buffer::buffered`).
    if !painted && !print {
        paint_into(shared, hdc, &all, &p);
    }
}

fn paint_into(shared: &Shared, dc: HDC, all: &RECT, p: &StripPaint) {
    let radius = crate::command_bar_logic::CORNER_RADIUS * p.dpi as f32 / 96.0;
    // SAFETY: GDI on the caller's DC.
    unsafe {
        let brush = CreateSolidBrush(colorref(p.face));
        FillRect(dc, all, brush);
        let _ = DeleteObject(brush.into());
    }
    let marks: Vec<Mark> = p
        .fills
        .iter()
        .map(|(r, color)| Mark::Fill {
            rect: rect_f(*r),
            radius,
            color: *color,
        })
        .collect();
    super::draw::paint_marks(shared, dc, all, &marks);
    // SAFETY: GDI text on the caller's DC; the font is the strip's own.
    unsafe {
        let old = (!p.font.0.is_null()).then(|| SelectObject(dc, p.font.into()));
        SetBkMode(dc, TRANSPARENT);
        for (r, text, color) in &p.labels {
            SetTextColor(dc, colorref(*color));
            let mut buf: Vec<u16> = text.encode_utf16().collect();
            let mut r = *r;
            DrawTextW(
                dc,
                &mut buf,
                &mut r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
        if let Some(old) = old {
            SelectObject(dc, old);
        }
    }
    if let Some(smoke) = p.scrim {
        super::draw::paint_marks(
            shared,
            dc,
            all,
            &[Mark::Fill {
                rect: rect_f(*all),
                radius: 0.0,
                color: smoke,
            }],
        );
    }
    if let Some(r) = p.focus {
        super::draw::paint_marks(
            shared,
            dc,
            all,
            &[Mark::Focus {
                rect: rect_f(r),
                radii: CornerRadii::all(radius),
                ring: super::draw::Ring::fluent(p.palette, p.dpi),
            }],
        );
    }
}

// ---------------------------------------------------------------------------
// The strip's window
// ---------------------------------------------------------------------------

/// Window procedure for strips.
pub(super) unsafe extern "system" fn strip_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the strip class.
    unsafe { super::procs::class_proc(hwnd, msg, wparam, lparam, strip_message) }
}

/// The message that opens a title's menu from the loop: `wparam` is the
/// slot ([`code`]) and the title to go into in "…" (its index + 1, shifted
/// by 16); `lparam` says how ([`OPENED_BY_KEYBOARD`], [`OPENED_BY_PRESS`]).
pub(super) fn open_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: registers (or looks up) a message name; no other effect.
        match unsafe { RegisterWindowMessageW(w!("Aluminium.MenuBarOpen")) } {
            0 => WM_NULL,
            id => id,
        }
    })
}

/// Posted to a strip when a modal surface comes over its window
/// ([`cover`]).
fn cover_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: registers (or looks up) a message name; no other effect.
        match unsafe { RegisterWindowMessageW(w!("Aluminium.MenuBarCovered")) } {
            0 => WM_NULL,
            id => id,
        }
    })
}

const OPENED_BY_KEYBOARD: isize = 1;
const OPENED_BY_PRESS: isize = 2;

fn code(slot: Slot) -> usize {
    match slot {
        Slot::More => 0,
        Slot::Title(i) => i + 1,
    }
}

fn slot_of_code(code: usize) -> Slot {
    match code {
        0 => Slot::More,
        n => Slot::Title(n - 1),
    }
}

fn strip_message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let (window, _) = window_of_strip(&shared.state.borrow(), hwnd)?;
    match msg {
        WM_ERASEBKGND => Some(LRESULT(1)),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: this window's WM_PAINT; the DC is released by EndPaint.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                paint(shared, hwnd, hdc, false);
                let _ = EndPaint(hwnd, &ps);
            }
            Some(LRESULT(0))
        }
        WM_PRINTCLIENT => {
            paint(shared, hwnd, HDC(wparam.0 as *mut c_void), true);
            Some(LRESULT(0))
        }
        WM_GETOBJECT => super::drawn_menu_bar_uia::get_object(shared, hwnd, wparam, lparam),
        m if m == cover_message() => {
            cover(shared, window);
            Some(LRESULT(0))
        }
        WM_MOUSEMOVE => {
            let slot = slot_at(shared, window, lparam).filter(|_| !blocked(shared, window));
            let changed = with_strip(shared, window, |s| {
                let changed = s.hover != slot;
                s.hover = slot;
                changed
            });
            if changed == Some(true) {
                invalidate(hwnd);
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: a valid, sized TRACKMOUSEEVENT.
                unsafe {
                    let _ = TrackMouseEvent(&mut track);
                }
            }
            Some(LRESULT(0))
        }
        WM_MOUSELEAVE => {
            if with_strip(shared, window, |s| s.hover.take().is_some()) == Some(true) {
                invalidate(hwnd);
            }
            Some(LRESULT(0))
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // Behind a modal surface the strip takes no press.
            if !blocked(shared, window) {
                if let Some(slot) = slot_at(shared, window, lparam) {
                    open(shared, window, slot, false, true, None);
                }
            }
            Some(LRESULT(0))
        }
        m if m == open_message() => {
            let slot = slot_of_code(wparam.0 & 0xFFFF);
            let into = (wparam.0 >> 16).checked_sub(1);
            let keyboard = lparam.0 & OPENED_BY_KEYBOARD != 0;
            let pressed = lparam.0 & OPENED_BY_PRESS != 0;
            // A switch that comes to nothing (the bar changed, or a modal
            // surface came) ends the menu it was to replace.
            let placed = read_strip(shared, window, |s, _| {
                s.placed.iter().any(|p| p.slot == slot)
            });
            if placed == Some(true) && !blocked(shared, window) {
                open(shared, window, slot, keyboard, pressed, into);
            } else {
                finish(shared, window, End::Dismissed);
            }
            Some(LRESULT(0))
        }
        _ => None,
    }
}

fn slot_at(shared: &Shared, window: WindowId, lparam: LPARAM) -> Option<Slot> {
    let (x, y) = (signed_x(lparam), signed_y(lparam));
    read_strip(shared, window, |s, _| {
        (y >= 0 && y < s.size_px.1)
            .then(|| logic::slot_at(&s.placed, x))
            .flatten()
    })
    .flatten()
}

fn blocked(shared: &Shared, window: WindowId) -> bool {
    super::command_bar::blocked(shared, window)
}

// ---------------------------------------------------------------------------
// Opening and closing
// ---------------------------------------------------------------------------

fn post_open(shared: &Shared, window: WindowId, slot: Slot, how: isize, into: Option<usize>) {
    let Some(hwnd) = strip(shared, window) else {
        return;
    };
    let wparam = code(slot) | (into.map_or(0, |i| i + 1) << 16);
    // SAFETY: a post to a live window of this thread.
    unsafe {
        let _ = PostMessageW(Some(hwnd), open_message(), WPARAM(wparam), LPARAM(how));
    }
}

/// Open the menu of `slot` in window `window`'s strip. `keyboard`: its first
/// item highlighted; `pressed`: a button is down, whose release on an item
/// chooses it; `into`: in "…", go into that title's submenu.
pub(super) fn open(
    shared: &Rc<Shared>,
    window: WindowId,
    slot: Slot,
    keyboard: bool,
    pressed: bool,
    into: Option<usize>,
) {
    let how =
        if keyboard { OPENED_BY_KEYBOARD } else { 0 } | if pressed { OPENED_BY_PRESS } else { 0 };
    // Not in the middle of the core's work: from the loop.
    if shared.dispatching.get() {
        return post_open(shared, window, slot, how, into);
    }
    if blocked(shared, window) {
        return;
    }
    let Some(menus) = super::menus::bar_menus(shared) else {
        return;
    };
    let found = {
        let st = shared.state.borrow();
        st.shell.windows.get(&window.0).and_then(|w| {
            let s = w.strip.as_ref()?;
            let p = s.placed.iter().find(|p| p.slot == slot)?;
            let hidden = logic::in_more(&s.placed, menus.len());
            Some((w.hwnd, screen_area(s, p), hidden))
        })
    };
    let Some((root, area, hidden)) = found else {
        return;
    };
    let first = with_strip(shared, window, |s| {
        let first = s.open.is_none() && !s.mode;
        s.open = Some(slot);
        s.keyed = Some(slot);
        s.hover = None;
        s.mode = true;
        s.after = After::Leave;
        s.alt_down = false;
        if slot == Slot::More {
            s.more_from = hidden.start;
        }
        first
    })
    .unwrap_or(false);
    if first {
        borrow_page(shared, window, root);
        super::drawn_menu_bar_uia::menu_mode(shared, window, true);
    }
    if let Some(hwnd) = strip(shared, window) {
        invalidate(hwnd);
    }
    // The bar holds its changes while one of its menus is open, as for a
    // native one: from the first opening to the last close.
    if !super::menus::bar_is_open(shared) {
        super::menus::bar_opened(shared, root);
    }
    // A hidden menu that asks for `Native`, from "…": natively, as on the
    // strip (decision 2 holds at every width).
    if let (Slot::More, Some(i)) = (slot, into) {
        if menus
            .get(i)
            .is_some_and(|m| m.presentation == MenuPresentation::Native)
        {
            return open_native(shared, window, root, i, area, slot);
        }
    }
    let menu = match slot {
        Slot::Title(i) => match menus.get(i) {
            Some(menu) if menu.presentation == MenuPresentation::Native => {
                return open_native(shared, window, root, i, area, slot);
            }
            Some(menu) => menu.clone(),
            None => return finish(shared, window, End::Dismissed),
        },
        Slot::More => {
            let mut more = NativeMenu::new(MORE);
            more.presentation = MenuPresentation::Drawn;
            more.entries = menus[hidden.clone()]
                .iter()
                .cloned()
                .map(NativeMenuEntry::Submenu)
                .collect();
            more
        }
    };
    let anchor = match slot {
        Slot::Title(_) => Anchor::Point(area.x, area.bottom()),
        Slot::More => Anchor::UnderRight(area),
    };
    drawn_menu::open(
        shared,
        Request {
            purpose: Purpose::Bar { window, slot },
            menu,
            owner: root,
            anchor,
            keyboard,
            answer: None,
        },
    );
    if !drawn_menu::is_open(shared) {
        return;
    }
    if pressed {
        drawn_menu::mark_pressed(shared);
    }
    // The row of that menu itself, not the first of its title.
    if let Some(entry) = into.and_then(|i| i.checked_sub(hidden.start)) {
        drawn_menu::enter_submenu(shared, entry);
    }
}

/// From an open menu of the strip, to `to`'s: the open one ends unreported
/// and `to`'s opens from the loop.
pub(super) fn switch(
    shared: &Rc<Shared>,
    window: WindowId,
    to: Slot,
    keyboard: bool,
    pressed: bool,
) {
    let hwnd = with_strip(shared, window, |s| {
        s.after = After::Switch;
        s.open = Some(to);
        s.keyed = Some(to);
        s.hwnd
    });
    let Some(hwnd) = hwnd else {
        return;
    };
    invalidate(hwnd);
    drawn_menu::close(shared, End::Silent);
    let how =
        if keyboard { OPENED_BY_KEYBOARD } else { 0 } | if pressed { OPENED_BY_PRESS } else { 0 };
    post_open(shared, window, to, how, None);
}

/// The drawn "…" menu of window `window` is to open its submenu `title`:
/// whether that is a hidden menu that asks for `Native`, which then opens
/// as a native popup in place of "…" (from the loop), `keyboard` with its
/// first item highlighted.
pub(super) fn native_in_more(
    shared: &Rc<Shared>,
    window: WindowId,
    entry: usize,
    keyboard: bool,
) -> bool {
    let Some(index) = native_index_in_more(shared, window, entry) else {
        return false;
    };
    with_strip(shared, window, |s| {
        s.after = After::Switch;
        s.open = Some(Slot::More);
        s.keyed = Some(Slot::More);
    });
    drawn_menu::close(shared, End::Silent);
    let how = if keyboard { OPENED_BY_KEYBOARD } else { 0 };
    post_open(shared, window, Slot::More, how, Some(index));
    true
}

/// Whether row `entry` of window `window`'s open "…" is a menu that asks
/// for `Native`.
pub(super) fn is_native_in_more(shared: &Shared, window: WindowId, entry: usize) -> bool {
    native_index_in_more(shared, window, entry).is_some()
}

/// The bar index of row `entry` of the open "…", if its menu asks for
/// `Native`: by its place in "…", never by its title, which another menu
/// may share.
fn native_index_in_more(shared: &Shared, window: WindowId, entry: usize) -> Option<usize> {
    let menus = super::menus::bar_menus(shared)?;
    let index = read_strip(shared, window, |s, _| s.more_from + entry)?;
    menus
        .get(index)
        .is_some_and(|m| m.presentation == MenuPresentation::Native)
        .then_some(index)
}

/// Whether the keyboard stays in window `window`'s bar as its open menu
/// ends: back to its title (Escape), or on to another title's menu.
pub(super) fn stays_in_bar(shared: &Shared, window: WindowId) -> bool {
    read_strip(shared, window, |s, _| {
        matches!(s.after, After::Title | After::Switch)
    }) == Some(true)
}

/// Escape in a menu of the strip: it ends, and the keyboard is back on its
/// title.
pub(super) fn back_to_title(shared: &Shared, window: WindowId) {
    with_strip(shared, window, |s| s.after = After::Title);
}

/// A drawn menu of the strip ended (`drawn_menu::report`).
pub(super) fn menu_ended(shared: &Rc<Shared>, window: WindowId, end: End) {
    // A switch's end is the next opening's business; any other end is
    // finished, by what `after` says (Escape: back to the title).
    let switching = with_strip(shared, window, |s| {
        let switching = s.after == After::Switch;
        if switching {
            s.after = After::Leave;
        }
        switching
    });
    if switching == Some(true) {
        return; // the next one opens from the loop
    }
    finish(shared, window, end);
}

/// The strip's menus are done: the strip goes back to its title (Escape)
/// or out of bar mode, the bar may change again, and the choice is made.
fn finish(shared: &Rc<Shared>, window: WindowId, end: End) {
    let state = with_strip(shared, window, |s| {
        let back = std::mem::take(&mut s.after) == After::Title;
        s.open = None;
        if !back {
            s.mode = false;
            s.keyed = None;
        }
        (s.hwnd, back)
    });
    let root = shared
        .state
        .borrow()
        .shell
        .windows
        .get(&window.0)
        .map(|w| w.hwnd);
    if let Some((hwnd, back)) = state {
        invalidate(hwnd);
        if back {
            // The keyboard is on the title again: assistive technology
            // hears so.
            super::drawn_menu_bar_uia::focus_changed(shared, window);
        } else {
            if let Some(root) = root {
                give_page_back(shared, window, root);
            }
            super::drawn_menu_bar_uia::menu_mode(shared, window, false);
        }
    }
    if let Some(root) = root {
        super::menus::bar_closed(shared, root);
    }
    // Nothing is chosen behind a modal surface, whatever got through.
    if let End::Chosen(item) = end {
        if !blocked(shared, window) {
            super::menus::choose(shared, &item, Some(window));
        }
    }
}

/// A modal surface came over window `window` while its strip was in use:
/// the open menu ends, choosing nothing, and bar mode with it. (Its window
/// stays enabled, so nothing else stops the strip's keys and menus.)
fn cover(shared: &Rc<Shared>, window: WindowId) {
    if !blocked(shared, window) {
        return;
    }
    with_strip(shared, window, |s| {
        if s.after == After::Title {
            s.after = After::Leave;
        }
    });
    let open = read_strip(shared, window, |s, _| s.open.is_some()) == Some(true);
    if open {
        if TRACKING.with(|t| t.borrow().is_some()) {
            // SAFETY: ends this thread's menu loop.
            unsafe {
                let _ = EndMenu();
            }
        } else {
            drawn_menu::close(shared, End::Dismissed);
        }
    }
    leave(shared, window);
}

/// UI Automation collapsed title `slot`: its menu goes, if it is the
/// open one (another title's stays).
pub(super) fn collapse(shared: &Rc<Shared>, window: WindowId, slot: Slot) {
    let open = read_strip(shared, window, |s, _| s.open == Some(slot)) == Some(true);
    if !open {
        return;
    }
    if TRACKING.with(|t| t.borrow().is_some()) {
        // SAFETY: ends this thread's menu loop.
        unsafe {
            let _ = EndMenu();
        }
    } else {
        drawn_menu::dismiss(shared);
    }
}

// ---------------------------------------------------------------------------
// A native menu in a drawn bar
// ---------------------------------------------------------------------------

/// A native popup of a drawn bar, tracked by Windows' menu loop.
struct Tracking {
    window: WindowId,
    strip: HWND,
    slot: Slot,
    /// The strip's slots on the screen, in order.
    placed: Vec<(Slot, Area)>,
    /// The popup.
    top: HMENU,
    /// The menu of the item highlighted last (`WM_MENUSELECT`), and whether
    /// that item opens a submenu.
    current: HMENU,
    on_submenu: bool,
    /// It ends to open another title's menu.
    switched: bool,
    /// Escape in the popup itself: back to its title.
    escaped: bool,
    /// The popup's window, once its loop went idle (`WM_ENTERIDLE`).
    idle: Option<HWND>,
}

/// What the native popup's input does to the strip.
enum Go {
    To(Slot, isize),
    By(isize),
    Close,
}

/// Open the bar's menu `index` as a native popup under its title at
/// `area` (the screen), with the bar's command ids, until it ends; Left,
/// Right and the pointer go on to a neighbour as in a drawn menu.
///
/// From "…" (`slot` is [`Slot::More`]) a hidden menu that asks for `Native`
/// opens so, under "…" in place of its drawn menu, at every width.
fn open_native(
    shared: &Rc<Shared>,
    window: WindowId,
    root: HWND,
    index: usize,
    area: Area,
    slot: Slot,
) {
    let Some((bar, popup)) = super::menus::bar_popup(shared, index) else {
        return finish(shared, window, End::Dismissed);
    };
    let placed = read_strip(shared, window, |s, _| {
        s.placed
            .iter()
            .map(|p| (p.slot, screen_area(s, p)))
            .collect::<Vec<_>>()
    })
    .unwrap_or_default();
    let strip_hwnd = strip(shared, window).unwrap_or_default();
    TRACKING.with(|t| {
        *t.borrow_mut() = Some(Tracking {
            window,
            strip: strip_hwnd,
            slot,
            placed,
            top: popup,
            current: HMENU::default(),
            on_submenu: false,
            switched: false,
            escaped: false,
            idle: None,
        })
    });
    // SAFETY: a hook of this thread alone, whose procedure is here.
    let hook = unsafe {
        SetWindowsHookExW(
            WH_MSGFILTER,
            Some(native_filter),
            None,
            windows::Win32::System::Threading::GetCurrentThreadId(),
        )
    }
    .unwrap_or_default();
    NATIVE_HOOK.set(hook.0 as isize);
    let exclude = RECT {
        left: area.x,
        top: area.y,
        right: area.right(),
        bottom: area.bottom(),
    };
    let params = TPMPARAMS {
        cbSize: std::mem::size_of::<TPMPARAMS>() as u32,
        rcExclude: exclude,
    };
    // SAFETY: the menu loop runs on this thread; `root` owns the popup,
    // which must be in the foreground for a click elsewhere to close it;
    // the posted WM_NULL lets the next click be seen.
    let command = unsafe {
        let _ = SetForegroundWindow(root);
        // Under "…", at the window's right, its right edge to the slot's.
        let (align, x) = if slot == Slot::More {
            (TPM_RIGHTALIGN, area.right())
        } else {
            (TPM_LEFTALIGN, area.x)
        };
        let command = TrackPopupMenuEx(
            popup,
            (TPM_RETURNCMD | align | TPM_TOPALIGN | TPM_VERTICAL).0,
            x,
            area.bottom(),
            root,
            Some(&params),
        );
        let _ = PostMessageW(Some(root), WM_NULL, WPARAM(0), LPARAM(0));
        command.0
    };
    if !hook.is_invalid() {
        // SAFETY: our own hook, removed once.
        unsafe {
            let _ = UnhookWindowsHookEx(hook);
        }
    }
    NATIVE_HOOK.set(0);
    let (switched, escaped) = TRACKING
        .with(|t| t.borrow_mut().take())
        .map_or((false, false), |t| (t.switched, t.escaped));
    // SAFETY: the bar and its popups are ours and no longer shown.
    unsafe {
        let _ = DestroyMenu(bar);
    }
    if switched {
        return; // the next one opens from the loop
    }
    if escaped && command == 0 {
        back_to_title(shared, window);
    }
    let item = u16::try_from(command)
        .ok()
        .filter(|c| *c != 0)
        .and_then(|c| super::menus::bar_item(shared, c));
    match item {
        Some(item) => finish(shared, window, End::Chosen(item)),
        None => finish(shared, window, End::Dismissed),
    }
}

/// `WM_MENUSELECT` to a top-level window: where the native popup's
/// highlight is.
pub(super) fn menu_selected(wparam: WPARAM, lparam: LPARAM) {
    let flags = (wparam.0 >> 16) as u32 & 0xFFFF;
    if flags == 0xFFFF {
        return; // the menu closes
    }
    TRACKING.with(|t| {
        if let Some(t) = t.borrow_mut().as_mut() {
            t.current = HMENU(lparam.0 as *mut c_void);
            t.on_submenu = flags & MF_POPUP.0 != 0;
        }
    });
}

/// Whether a native popup of a drawn bar is up.
pub(super) fn tracking_native() -> bool {
    TRACKING.with(|t| t.borrow().is_some())
}

/// The native popup's loop went idle in `popup` (`menus::hold_idle`).
pub(super) fn native_idle(popup: HWND) {
    TRACKING.with(|t| {
        if let Some(t) = t.borrow_mut().as_mut() {
            t.idle.get_or_insert(popup);
        }
    });
}

/// The native popup's window, when its loop has gone idle: the test driver
/// wakes it to go on (`menus::resume_held`).
pub(super) fn native_idle_popup() -> Option<HWND> {
    TRACKING.with(|t| t.borrow().as_ref().and_then(|t| t.idle))
}

/// For the leak tests: whether the native popup's hook is still installed.
#[cfg(test)]
pub(super) fn native_hook_installed() -> bool {
    NATIVE_HOOK.get() != 0
}

unsafe extern "system" fn native_filter(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == MSGF_MENU as i32 {
        // SAFETY: for this hook, lparam is the message about to be handled.
        let msg = unsafe { &*(lparam.0 as *const MSG) };
        if native_input(msg) {
            return LRESULT(1);
        }
    }
    // SAFETY: passes the hook's own arguments on.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Whether the native popup's `msg` goes to the strip: then the popup ends,
/// and a neighbour's menu opens from the loop.
fn native_input(msg: &MSG) -> bool {
    let decided = TRACKING.with(|t| {
        let t = t.borrow();
        let t = t.as_ref()?;
        let over = |at: POINT| {
            t.placed.iter().find_map(|(slot, a)| {
                let inside = at.x >= a.x && at.x < a.right() && at.y >= a.y && at.y < a.bottom();
                inside.then_some(*slot)
            })
        };
        let in_top = t.current.is_invalid() || t.current == t.top;
        let go = match msg.message {
            WM_KEYDOWN | WM_SYSKEYDOWN => match VIRTUAL_KEY(msg.wParam.0 as u16) {
                VK_ESCAPE if in_top => return Some(None),
                VK_LEFT if in_top => Go::By(-1),
                VK_RIGHT if !t.on_submenu => Go::By(1),
                _ => return None,
            },
            // A drag from the native menu's title carries its press on.
            WM_MOUSEMOVE => match over(msg.pt) {
                Some(slot) if slot != t.slot => Go::To(
                    slot,
                    if msg.wParam.0 & 0x0001 /* MK_LBUTTON */ != 0 {
                        OPENED_BY_PRESS
                    } else {
                        0
                    },
                ),
                _ => return None,
            },
            WM_LBUTTONDOWN | WM_NCLBUTTONDOWN => match over(msg.pt) {
                Some(slot) if slot == t.slot => Go::Close,
                Some(slot) => Go::To(slot, OPENED_BY_PRESS),
                None => return None,
            },
            _ => return None,
        };
        let placed: Vec<Placed> = t
            .placed
            .iter()
            .map(|(slot, a)| Placed {
                slot: *slot,
                x: a.x,
                w: a.w,
            })
            .collect();
        let to = match go {
            Go::To(slot, how) => Some((slot, how)),
            Go::By(by) => logic::neighbour(&placed, t.slot, by).map(|s| (s, OPENED_BY_KEYBOARD)),
            Go::Close => None,
        };
        Some(Some((t.window, t.strip, to)))
    });
    let decided = match decided {
        // Escape: the popup closes itself, back to its title.
        Some(None) => {
            TRACKING.with(|t| {
                if let Some(t) = t.borrow_mut().as_mut() {
                    t.escaped = true;
                }
            });
            return false;
        }
        Some(Some(decided)) => decided,
        None => return false,
    };
    let (window, strip, to) = decided;
    if let Some((slot, how)) = to {
        TRACKING.with(|t| {
            if let Some(t) = t.borrow_mut().as_mut() {
                t.switched = true;
            }
        });
        let _ = window;
        // SAFETY: a post to a live window of this thread.
        unsafe {
            let _ = PostMessageW(Some(strip), open_message(), WPARAM(code(slot)), LPARAM(how));
        }
    }
    // SAFETY: ends this thread's menu loop.
    unsafe {
        let _ = EndMenu();
    }
    true
}

/// For the test driver: whether to pump on a fiber, as a drawn bar with a
/// native menu may open one, whose loop goes back to the test when idle
/// (`menus::hold_idle`).
pub(super) fn may_hold(shared: &Shared) -> bool {
    let drawn = shared
        .state
        .borrow()
        .shell
        .windows
        .values()
        .any(|w| w.strip.is_some());
    drawn
        && super::menus::bar_menus(shared)
            .is_some_and(|m| m.iter().any(|m| m.presentation == MenuPresentation::Native))
}

// ---------------------------------------------------------------------------
// Bar mode
// ---------------------------------------------------------------------------

/// `WM_SYSCOMMAND` `SC_KEYMENU` to top-level `root` (`lparam`: the
/// character typed with Alt, or 0 for Alt or F10 alone): whether the strip
/// took it. Alt+Space is the system menu's.
pub(super) fn key_menu(shared: &Rc<Shared>, root: HWND, lparam: LPARAM) -> bool {
    #[cfg(test)]
    KEY_MENUS.with(|n| n.set(n.get() + 1));
    let window = {
        let st = shared.state.borrow();
        let Some(id) = st.shell.window_ids.get(&key(root)).copied() else {
            return false;
        };
        if st
            .shell
            .windows
            .get(&id.0)
            .is_none_or(|w| w.strip.is_none())
        {
            return false;
        }
        id
    };
    let c = char::from_u32(lparam.0 as u32).unwrap_or('\0');
    if c == ' ' {
        leave(shared, window);
        return false;
    }
    if blocked(shared, window) {
        return true;
    }
    if c == '\0' {
        let in_mode = read_strip(shared, window, |s, _| s.mode) == Some(true);
        if in_mode {
            leave(shared, window);
        } else {
            enter(shared, window, root, None);
        }
    } else {
        typed(shared, window, root, c);
    }
    true
}

/// Bar mode starts, the keyboard on `at` (else the first title).
fn enter(shared: &Rc<Shared>, window: WindowId, root: HWND, at: Option<Slot>) {
    let entered = with_strip(shared, window, |s| {
        if s.mode || s.placed.is_empty() {
            return None;
        }
        s.mode = true;
        s.keyed = at.or_else(|| s.placed.first().map(|p| p.slot));
        s.alt_down = false;
        s.after = After::Leave;
        Some(s.hwnd)
    })
    .flatten();
    if let Some(hwnd) = entered {
        borrow_page(shared, window, root);
        invalidate(hwnd);
        super::drawn_menu_bar_uia::menu_mode(shared, window, true);
    }
}

/// Bar mode ends, if window `window`'s strip is in it with no menu open:
/// the keyboard is the content's again.
pub(super) fn leave(shared: &Rc<Shared>, window: WindowId) {
    let left = with_strip(shared, window, |s| {
        if !s.mode || s.open.is_some() {
            return None;
        }
        s.mode = false;
        s.keyed = None;
        s.alt_down = false;
        Some(s.hwnd)
    })
    .flatten();
    if let Some(hwnd) = left {
        invalidate(hwnd);
        let root = shared
            .state
            .borrow()
            .shell
            .windows
            .get(&window.0)
            .map(|w| w.hwnd);
        if let Some(root) = root {
            give_page_back(shared, window, root);
        }
        super::drawn_menu_bar_uia::menu_mode(shared, window, false);
        // What had the focus all along has it again for a screen reader,
        // if the window still has the keyboard (not when it was left).
        if root.is_some_and(has_focus_within) {
            super::drawn_menu_uia::focus_returned();
            super::drawn_menu_bar_uia::content_focused();
        }
    }
}

/// Whether the focus is in top-level `root`.
fn has_focus_within(root: HWND) -> bool {
    // SAFETY: plain queries.
    unsafe {
        let focus = GetFocus();
        !focus.is_invalid() && (focus == root || IsChild(root, focus).as_bool())
    }
}

/// Top-level `root` was deactivated or disabled: its bar mode ends.
pub(super) fn window_left(shared: &Rc<Shared>, root: HWND) {
    let window = shared
        .state
        .borrow()
        .shell
        .window_ids
        .get(&key(root))
        .copied();
    if let Some(window) = window {
        leave(shared, window);
    }
}

/// A web page has the focus: while in bar mode the window holds it in the
/// page's place, so that the keys come to this thread.
fn borrow_page(shared: &Shared, window: WindowId, root: HWND) {
    let page = shared.state.try_borrow().ok().and_then(|st| {
        // SAFETY: a plain query.
        let focus = unsafe { GetFocus() };
        let id = super::focus::focus_owner(&st, focus)?;
        let w = st.content.widgets.get(&id.0)?;
        (w.kind == WidgetKind::WebView).then_some(w.hwnd)
    });
    let Some(page) = page else {
        return;
    };
    with_strip(shared, window, |s| s.borrowed = Some(page));
    if let Some(w) = shared.state.borrow_mut().shell.windows.get_mut(&window.0) {
        w.last_focus = page;
    }
    // SAFETY: a live window of this thread.
    unsafe {
        let _ = SetFocus(Some(root));
    }
}

fn give_page_back(shared: &Shared, window: WindowId, root: HWND) {
    let Some(page) = with_strip(shared, window, |s| s.borrowed.take()).flatten() else {
        return;
    };
    // SAFETY: plain queries, and a focus change on a live window of this
    // thread, which hands the focus on to its page (`web_view.rs`).
    unsafe {
        if GetFocus() == root
            && windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(page)).as_bool()
        {
            let _ = SetFocus(Some(page));
        }
    }
}

/// While a page's focus is held for bar mode, the core is not told that
/// it moved (`focus.rs`).
pub(super) fn borrows_focus(shared: &Shared) -> bool {
    shared.state.try_borrow().is_ok_and(|st| {
        st.shell
            .windows
            .values()
            .any(|w| w.strip.as_ref().is_some_and(|s| s.borrowed.is_some()))
    })
}

/// A letter typed with Alt, or in bar mode: the title it names opens, or
/// is highlighted when another title has the same letter.
fn typed(shared: &Rc<Shared>, window: WindowId, root: HWND, c: char) {
    let found = read_strip(shared, window, |s, _| {
        let from = match s.keyed {
            Some(Slot::Title(i)) => Some(i),
            _ => None,
        };
        let (title, only) = logic::mnemonic(&s.titles, from, c)?;
        let shown = s.placed.iter().any(|p| p.slot == Slot::Title(title));
        Some((title, only, shown))
    })
    .flatten();
    let Some((title, only, shown)) = found else {
        return;
    };
    let slot = if shown {
        Slot::Title(title)
    } else {
        Slot::More
    };
    if only {
        let into = (!shown).then_some(title);
        open(shared, window, slot, true, false, into);
    } else if read_strip(shared, window, |s, _| s.mode) == Some(true) {
        // Along to the next title with that letter: its focus is heard.
        let hwnd = with_strip(shared, window, |s| {
            s.keyed = Some(slot);
            s.hwnd
        });
        if let Some(hwnd) = hwnd {
            invalidate(hwnd);
        }
        super::drawn_menu_bar_uia::focus_changed(shared, window);
    } else {
        enter(shared, window, root, Some(slot));
    }
}

/// The window whose strip is in bar mode with no menu open.
fn in_mode(shared: &Shared) -> Option<(WindowId, HWND, HWND)> {
    let st = shared.state.try_borrow().ok()?;
    st.shell.windows.iter().find_map(|(id, w)| {
        let s = w.strip.as_ref()?;
        (s.mode && s.open.is_none()).then_some((WindowId(*id), w.hwnd, s.hwnd))
    })
}

/// Whether a strip is in bar mode, a menu of it open or not.
fn any_in_mode(shared: &Shared) -> bool {
    shared.state.try_borrow().is_ok_and(|st| {
        st.shell
            .windows
            .values()
            .any(|w| w.strip.as_ref().is_some_and(|s| s.mode))
    })
}

/// Whether bar mode took `msg`, about to be delivered: the keyboard's
/// messages while a strip is in bar mode, and the releases of the keys it
/// took. A press outside the strip ends bar mode and goes on.
pub(super) fn filter(shared: &Rc<Shared>, msg: &MSG) -> bool {
    let of_keyboard = (WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message);
    if of_keyboard && matches!(msg.message, WM_KEYUP | WM_SYSKEYUP) {
        let vk = msg.wParam.0 as u16;
        let taken = TAKEN.with(|t| {
            let mut t = t.borrow_mut();
            let at = t.iter().position(|k| *k == vk);
            at.map(|at| t.swap_remove(at)).is_some()
        });
        if taken {
            return true;
        }
    }
    // The repeats of a key the strip took, held on after its press ended
    // bar mode (Escape, say), are its too: not the window's Cancel
    // button's. While the bar is still in its mode, they go on to it (a
    // held arrow keeps moving).
    if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN)
        && msg.lParam.0 & REPEATED != 0
        && !any_in_mode(shared)
    {
        let vk = msg.wParam.0 as u16;
        if TAKEN.with(|t| t.borrow().contains(&vk)) {
            return true;
        }
    }
    let press = super::focus::is_pointer_press(msg.message);
    if !of_keyboard && !press {
        return false;
    }
    let Some((window, root, strip)) = in_mode(shared) else {
        return false;
    };
    // Bar mode under a modal surface ends: the keys are the surface's.
    if blocked(shared, window) {
        leave(shared, window);
        return false;
    }
    if press {
        if msg.hwnd != strip {
            leave(shared, window);
        }
        return false;
    }
    keys(shared, window, root, msg)
}

fn take(vk: VIRTUAL_KEY) {
    TAKEN.with(|t| {
        let mut t = t.borrow_mut();
        if !t.contains(&vk.0) {
            t.push(vk.0);
        }
    });
}

/// Bar mode's keys: whether the strip took `msg`.
fn keys(shared: &Rc<Shared>, window: WindowId, root: HWND, msg: &MSG) -> bool {
    let vk = VIRTUAL_KEY(msg.wParam.0 as u16);
    let repeated = msg.lParam.0 & REPEATED != 0;
    match msg.message {
        WM_KEYDOWN | WM_SYSKEYDOWN => {}
        WM_KEYUP | WM_SYSKEYUP => {
            // Alt pressed and released alone leaves, as it entered.
            if vk == VK_MENU
                && with_strip(shared, window, |s| std::mem::take(&mut s.alt_down)) == Some(true)
            {
                leave(shared, window);
            }
            return true;
        }
        // Characters and the rest are the strip's, typed or not.
        _ => return true,
    }
    if vk == VK_MENU {
        if !repeated {
            with_strip(shared, window, |s| s.alt_down = true);
        }
        return true;
    }
    with_strip(shared, window, |s| s.alt_down = false);
    // Alt+Space is the window's system menu, in bar mode too: bar mode
    // ends and the key goes on to the window (`key_menu`).
    if vk == VK_SPACE && msg.message == WM_SYSKEYDOWN {
        leave(shared, window);
        return false;
    }
    if matches!(vk, VK_SHIFT | VK_CONTROL | VK_LWIN | VK_RWIN) {
        return true;
    }
    take(vk);
    let keyed = read_strip(shared, window, |s, _| s.keyed).flatten();
    match vk {
        // Tab and Shift+Tab leave as Escape does: the focus is the
        // content's again, where it was.
        VK_F10 | VK_ESCAPE | VK_TAB if !repeated => leave(shared, window),
        VK_LEFT | VK_RIGHT => {
            let by = if vk == VK_LEFT { -1 } else { 1 };
            let to = keyed.and_then(|k| neighbour(shared, window, k, by));
            let hwnd = with_strip(shared, window, |s| {
                s.keyed = to.or(s.keyed);
                s.hwnd
            });
            if let Some(hwnd) = hwnd {
                invalidate(hwnd);
            }
            super::drawn_menu_bar_uia::focus_changed(shared, window);
        }
        VK_DOWN | VK_UP | VK_RETURN | VK_SPACE if !repeated => {
            if let Some(slot) = keyed {
                open(shared, window, slot, true, false, None);
            }
        }
        _ if repeated => {}
        _ => {
            if let Some(c) = drawn_menu::character(msg) {
                typed(shared, window, root, c);
            }
        }
    }
    true
}
