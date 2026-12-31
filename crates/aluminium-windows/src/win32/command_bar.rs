//! The window toolbar (`SetToolbar`) as a Fluent command bar, drawn by the
//! backend: WinUI 3's `CommandBar` over Win32 (owner decision D2).
//!
//! * **Where it is.** A child window across the top of the client area,
//!   48 points tall, kept first among the window's children (so it is
//!   first in Tab order and to UI Automation) and above them. In a window
//!   with a standard title bar the content starts below it: the backend
//!   moves the window's widgets down by its height
//!   ([`content_top_px`]), reports the content area without it in
//!   `WindowResized`, and grows or shrinks the window when the bar comes or
//!   goes so the content keeps its size, as `NSToolbar` does. In a
//!   `FullSizeContent` window it sits under the custom title band, over
//!   the content, and the window's insets include it.
//! * **What it shows.** `command_bar_logic` places the items: navigation
//!   and primary commands lead, principal ones are centred, the search
//!   field and the "…" overflow button trail. Icons are the bundled
//!   drawings the rest of the Windows UI uses (Segoe Fluent Icons is not
//!   used for them yet); labels are Segoe UI Variable at the body size.
//!   A button has no fill at rest, the subtle fill under the pointer and
//!   while pressed, and a checked one the accent fill. A disabled item is
//!   dimmed and does nothing.
//! * **Overflow.** Secondary commands, and commands that do not fit, are
//!   in the menu the "…" button opens: a native popup menu (menus stay
//!   `HMENU` until wave 6), with checked and disabled items. Choosing an
//!   item reports `ToolbarAction`. Like a context menu it opens from the
//!   loop once the core is idle, and an open menu is a snapshot (#84): the
//!   item reported is the one it showed, whatever the app did meanwhile.
//! * **Search.** Each search item has its own field: a borderless `EDIT`
//!   over a drawn Fluent text box with a search glyph, a sibling of the
//!   bar just after it in z-order (so after it in Tab and UI Automation
//!   order), shown through a hole in the bar's window region. A field
//!   belongs to its item: a replacement toolbar's search item gets a new,
//!   empty one. Edits report `ToolbarSearchChanged`; Return reports
//!   `ToolbarAction`. `SetToolbarSearchText` and `FocusToolbarItem` write
//!   and focus it (`toolbar_search_control`). While an input method
//!   composes in it, its keys (Return and Escape too) are the input
//!   method's, nothing provisional is reported, and a write from the app
//!   waits for the end (a cancel shows it, a commit keeps the user's
//!   text). When the bar is too narrow the fields collapse to search
//!   buttons; one opens over the bar, and closes again when it loses focus
//!   empty, or on Escape. A focused field that collapses hands the focus
//!   to its button.
//! * **Keyboard.** The bar is one tab stop (while it has something to
//!   reach) and each open search field another, in that order, before the
//!   content. Left, Right, Home and End move among the enabled buttons,
//!   with no wrapping; Space presses the focused one, and so does Return
//!   where the focused control owns it (`ReturnKey::FocusedControl`,
//!   Windows' default); Down on "…" opens the overflow. F6 moves between
//!   the bar and the content, returning to the control that had focus.
//!   Clicking an item does not take focus from the content. Focus stays on
//!   "…" after its menu closes, goes back to the search button after an
//!   opened search closes on Escape, and moves on from an item the app
//!   disables.
//! * **Pointer.** An item lights up under the pointer and runs when a
//!   press on it is released on it (anywhere outside its rectangle, it
//!   does nothing). Icon-only commands, "…" and a collapsed search show
//!   their names as tooltips; an item's own tooltip wins.
//! * **Behind a modal surface** (`Content::modal`) the bar is as
//!   the content there: no keys, no F6 into it, no clicks, no UI
//!   Automation actions ([`blocked`], asked by every way in).
//! * **Accessibility.** `command_bar_uia.rs`: a ToolBar with its items as
//!   buttons (Invoke, or Toggle for a checked item), separators, a
//!   collapsed search field's button, and "…" as a button with
//!   ExpandCollapse. The open search fields follow the ToolBar.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::OnceLock;

use aluminium_core::protocol::{
    CornerRadii, Event, Icon, Key, MenuItemId, MenuPresentation, ModalToolbar, Modifiers,
    NativeMenu, NativeMenuEntry, NativeMenuItem, NativeToolbar, NativeToolbarItem, Rgba,
    ToolbarItemId, ToolbarItemKind, WindowId,
};
use aluminium_core::theme::ReturnKey;

use super::dispatch::{dispatch_event, queue_event};
use super::draw::Mark;
use super::line::{Enter, Hold, Modal, Offered};
use super::palette::{composite, sys_color, Palette};
use super::state::{Shared, State};
use super::util::{colorref, hiword_w, loword_w, signed_x, signed_y, wide};
use crate::alert_layout::Area;
use crate::command_bar_logic::{
    self as logic, BarLayout, Look, MenuEntry, Move, Reveal, Slot, BAR_HEIGHT, BUTTON_HEIGHT,
    CORNER_RADIUS, ICON_LABEL_GAP, ICON_SIZE, SEARCH_HEIGHT, SEPARATOR_HEIGHT,
};
use crate::drawn_menu_logic::Anchor;
use crate::logic::{to_pt, to_px};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CombineRgn, CreateCompatibleDC, CreateRectRgn, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetTextExtentPoint32W, InvalidateRect,
    SelectObject, SetBkColor, SetBkMode, SetTextColor, SetWindowRgn, COLOR_BTNFACE, COLOR_BTNTEXT,
    COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, DT_LEFT,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, PAINTSTRUCT, RGN_DIFF, TRANSPARENT,
};
use windows::Win32::UI::Controls::{
    SetWindowTheme, EM_SETCUEBANNER, TOOLTIPS_CLASSW, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_DELTOOLW,
    TTM_GETTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW, WM_MOUSELEAVE,
};
use windows::Win32::UI::Input::Ime::GCS_RESULTSTR;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetActiveWindow, GetCapture, GetFocus, IsWindowEnabled, ReleaseCapture,
    SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DestroyMenu, DestroyWindow, GetAncestor,
    GetClientRect, GetWindowLongW, GetWindowRect, IsWindowVisible, IsZoomed, PostMessageW,
    RegisterWindowMessageW, SendMessageW, SetForegroundWindow, SetWindowLongW, SetWindowPos,
    ShowWindow, TrackPopupMenuEx, CW_USEDEFAULT, ES_AUTOHSCROLL, GA_ROOT, GWL_STYLE, HMENU,
    HWND_TOP, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNA, TPM_RETURNCMD, TPM_RIGHTALIGN,
    TPM_TOPALIGN, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CAPTURECHANGED, WM_COMMAND, WM_ERASEBKGND,
    WM_GETDLGCODE, WM_GETOBJECT, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION,
    WM_IME_STARTCOMPOSITION, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_NCDESTROY, WM_NULL, WM_PAINT, WM_PRINTCLIENT,
    WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_SETFOCUS, WM_SETFONT, WM_SETTEXT, WM_UPDATEUISTATE,
    WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_TOPMOST, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
};

/// The bar's window class.
pub(super) const BAR_CLASS: PCWSTR = w!("AluminiumCommandBar");

/// The accessible name and tooltip of the "…" button (WinUI's).
pub(super) const OVERFLOW_NAME: &str = "See more";

/// `WM_CTLCOLOREDIT`.
const WM_CTLCOLOREDIT: u32 = 0x0133;
/// `EDIT` notifications (WinUser.h).
const EN_SETFOCUS: u32 = 0x0100;
const EN_KILLFOCUS: u32 = 0x0200;
const EN_CHANGE: u32 = 0x0300;
/// `WM_GETDLGCODE` answers (WinUser.h).
const DLGC_WANTARROWS: isize = 0x0001;
/// The `EDIT`'s control id, so its notifications can be told apart.
const SEARCH_ID: usize = 1;
/// The space either side of the search field's text, and the room its
/// glyph takes at the trailing edge.
const SEARCH_INSET: f32 = 10.0;
const SEARCH_GLYPH_ROOM: f32 = 32.0;

/// One window's command bar.
pub(super) struct CommandBar {
    pub(super) hwnd: HWND,
    pub(super) items: Vec<NativeToolbarItem>,
    pub(super) layout: BarLayout,
    /// The slot that has the bar's keyboard focus (drawn while the bar
    /// window has the focus).
    pub(super) focus: Option<Slot>,
    /// The pointer is over this slot, and pressed it.
    pub(super) hover: Option<Slot>,
    pub(super) pressed: Option<Slot>,
    /// The search items' fields, in toolbar order: each keeps its `EDIT`
    /// (and its text, focus and caret) for as long as its item is in the
    /// toolbar.
    pub(super) searches: Vec<SearchField>,
    /// A collapsed search field the user opened over the bar.
    pub(super) expanded: Option<ToolbarItemId>,
    /// The bar's tooltip control (one tool per slot), and how many tools
    /// it has.
    tooltip: HWND,
    tools: usize,
    /// The overflow menu is on screen.
    pub(super) overflow_open: bool,
    /// How it is drawn.
    overflow_presentation: MenuPresentation,
    /// The content's focus before the bar took it, for F6.
    pub(super) back_to: HWND,
    /// Counts the toolbars and layouts the bar has had: a UI Automation
    /// element of an earlier one is no longer available.
    pub(super) generation: u32,
    /// Counts the search fields that were asked to take the focus, by the app
    /// or the user: the latest one gets it.
    asked: u32,
    /// Where the keyboard is as far as the bar knows: where it was when an
    /// operation that calls out began, or where the bar has put it since. If
    /// it is elsewhere after, the app or the user moved it, and it stays
    /// there (`logic::may_take_focus`).
    expects: HWND,
    /// The label font, for painting and the `EDIT`, at `font_dpi`.
    font: HFONT,
    font_dpi: u32,
    /// The search fields' background brushes, owned, by colour.
    edit_brushes: Vec<(Rgba, HBRUSH)>,
    /// The bar's size in pixels as last placed.
    pub(super) size_px: (i32, i32),
    /// A modal surface covers the bar (`Content::modal`, a core
    /// dialog): it is dimmed by the smoke the drawn alert dims the window
    /// with (R5-W17).
    pub(super) dimmed: bool,
    /// Its search fields are, which any modal surface covers.
    pub(super) fields_dimmed: bool,
}

/// One search item's field: a borderless `EDIT`, a sibling of the bar.
pub(super) struct SearchField {
    pub(super) item: ToolbarItemId,
    pub(super) edit: HWND,
    /// The input method has marked text in it (between
    /// `WM_IME_STARTCOMPOSITION` and its end).
    pub(super) composing: bool,
    /// The input method delivered a result string in this composition.
    ime_result: bool,
    /// What the app wrote while it was composing, written when the
    /// composition is cancelled (a commit's text wins).
    pending: Option<String>,
    /// What the user did in it that is in `Shared::pending`, in order, each
    /// with whether it is a cancelled composition: until the core has heard
    /// it all, what the app writes waits as well.
    untold: VecDeque<bool>,
}

impl CommandBar {
    /// The field of search item `item`.
    pub(super) fn field(&self, item: ToolbarItemId) -> Option<&SearchField> {
        self.searches.iter().find(|f| f.item == item)
    }

    fn field_mut(&mut self, item: ToolbarItemId) -> Option<&mut SearchField> {
        self.searches.iter_mut().find(|f| f.item == item)
    }

    /// The field whose `EDIT` is `edit`.
    pub(super) fn field_of_edit(&self, edit: HWND) -> Option<&SearchField> {
        if edit.0.is_null() {
            return None;
        }
        self.searches.iter().find(|f| f.edit == edit)
    }

    /// Whether `hwnd` is the bar or one of its fields.
    pub(super) fn contains(&self, hwnd: HWND) -> bool {
        !hwnd.0.is_null() && (hwnd == self.hwnd || self.field_of_edit(hwnd).is_some())
    }

    /// The search fields the keyboard can type into, leading to trailing:
    /// shown open in the bar and enabled. Each is a tab stop after the
    /// bar's buttons.
    pub(super) fn open_fields(&self) -> Vec<HWND> {
        self.layout
            .search_fields()
            .filter_map(|p| p.slot.item())
            .filter_map(|i| self.items.get(i))
            .filter(|it| it.enabled)
            .filter_map(|it| self.field(it.id))
            .map(|f| f.edit)
            .collect()
    }

    /// The toolbar index of the opened search item, if one is open.
    fn expanded_index(&self) -> Option<usize> {
        self.expanded.and_then(|id| self.index_of(id))
    }

    pub(super) fn index_of(&self, item: ToolbarItemId) -> Option<usize> {
        self.items.iter().position(|i| i.id == item)
    }

    /// The slot's rectangle in the bar's client pixels.
    pub(super) fn slot_rect(&self, slot: Slot, dpi: u32) -> Option<RECT> {
        let placed = self.layout.find(slot)?;
        Some(self.rect_px(placed.x, placed.width, BUTTON_HEIGHT, dpi))
    }

    fn rect_px(&self, x: f32, width: f32, height: f32, dpi: u32) -> RECT {
        let h = to_px(height, dpi);
        let top = (self.size_px.1 - h) / 2;
        RECT {
            left: to_px(x, dpi),
            top,
            right: to_px(x + width, dpi),
            bottom: top + h,
        }
    }

    /// Free the bar's GDI objects (again on drop, which finds them gone).
    fn release(&mut self) {
        // SAFETY: GDI objects owned by the bar; the windows using them are
        // destroyed with it.
        unsafe {
            if !self.font.0.is_null() {
                let _ = DeleteObject(self.font.into());
            }
            for (_, brush) in self.edit_brushes.drain(..) {
                let _ = DeleteObject(brush.into());
            }
        }
        self.font = HFONT::default();
    }
}

impl Drop for CommandBar {
    fn drop(&mut self) {
        self.release();
    }
}

/// The message that opens the overflow menu from the loop.
fn overflow_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        let id = unsafe { RegisterWindowMessageW(w!("Aluminium.CommandBarOverflow")) };
        if id == 0 {
            WM_NULL
        } else {
            id
        }
    })
}

// ---------------------------------------------------------------------------
// Where the bar and the content are

/// The bar's height in pixels at `dpi`.
fn bar_px(dpi: u32) -> i32 {
    to_px(BAR_HEIGHT, dpi)
}

/// Where window `window`'s bar starts, pixels from the client top: under a
/// custom title band, else under a drawn menu bar's strip, if any.
fn bar_top_px(st: &State, window: WindowId) -> i32 {
    let Some(w) = st.shell.windows.get(&window.0) else {
        return 0;
    };
    if super::chrome::has_custom_title_bar(st, w.hwnd) {
        super::chrome::band_height_px(w.hwnd, w.dpi)
    } else {
        super::drawn_menu_bar::height_px(st, window)
    }
}

/// How far window `window`'s content is below the client area's top, in
/// pixels: a drawn menu bar's strip and the bar's height in a window with
/// a standard title bar, zero under a custom title band (where the bar
/// lies over the content and the insets say so; a window with a menu bar
/// has none).
pub(super) fn content_top_px(st: &State, window: WindowId) -> i32 {
    let Some(w) = st.shell.windows.get(&window.0) else {
        return 0;
    };
    if super::chrome::has_custom_title_bar(st, w.hwnd) {
        return 0;
    }
    let bar = if w.bar.is_some() { bar_px(w.dpi) } else { 0 };
    super::drawn_menu_bar::height_px(st, window) + bar
}

/// The bar's height in logical points when it lies over a custom title
/// band's content (for the window's insets), else zero.
pub(super) fn inset_pt(st: &State, window: WindowId) -> f32 {
    st.shell
        .windows
        .get(&window.0)
        .filter(|w| w.bar.is_some())
        .map_or(0.0, |_| BAR_HEIGHT)
}

/// The content size of window `window` whose client area is `width` x
/// `height` pixels, in logical points.
pub(super) fn content_size(st: &State, window: WindowId, width: i32, height: i32) -> (f32, f32) {
    let dpi = st.shell.windows.get(&window.0).map_or(96, |w| w.dpi);
    let top = content_top_px(st, window);
    (to_pt(width, dpi), to_pt((height - top).max(0), dpi))
}

// ---------------------------------------------------------------------------
// The protocol

/// `SetToolbar`: show `toolbar` as window `window`'s command bar, or take
/// the bar away.
pub(super) fn set_toolbar(shared: &Rc<Shared>, window: WindowId, toolbar: Option<NativeToolbar>) {
    let Some((hwnd, dpi, had)) = shared
        .state
        .borrow()
        .shell
        .windows
        .get(&window.0)
        .map(|w| (w.hwnd, w.dpi, w.bar.is_some()))
    else {
        return;
    };
    match toolbar {
        None => {
            if !had {
                return;
            }
            let bar = shared
                .state
                .borrow_mut()
                .shell
                .windows
                .get_mut(&window.0)
                .and_then(|w| w.bar.take());
            if let Some(mut bar) = bar {
                // The keyboard is not lost with what had it.
                if bar.contains(focus_in(shared, window, hwnd)) {
                    give_focus(shared, window, hwnd, hwnd);
                }
                bar.release();
                // SAFETY: the bar window, its search fields and its tooltip
                // control are ours.
                unsafe {
                    for field in &bar.searches {
                        let _ = DestroyWindow(field.edit);
                    }
                    if !bar.tooltip.0.is_null() {
                        let _ = DestroyWindow(bar.tooltip);
                    }
                    let _ = DestroyWindow(bar.hwnd);
                }
            }
            content_moved(shared, window, hwnd, dpi, -bar_px(dpi));
        }
        Some(toolbar) => {
            if !had && !create(shared, window, hwnd) {
                return;
            }
            let before;
            {
                let mut st = shared.state.borrow_mut();
                let Some(bar) = st
                    .shell
                    .windows
                    .get_mut(&window.0)
                    .and_then(|w| w.bar.as_mut())
                else {
                    return;
                };
                // The keyboard stays on its item, wherever that is now.
                let focused = bar.focus.and_then(|slot| {
                    let item = bar.items.get(slot.item()?)?;
                    Some((slot, item.id))
                });
                before = std::mem::replace(&mut bar.items, toolbar.items);
                if let Some((slot, item)) = focused {
                    if let Some(index) = bar.index_of(item) {
                        bar.focus = Some(slot.at(index));
                    }
                }
                bar.overflow_presentation = toolbar.overflow;
                bar.generation = bar.generation.wrapping_add(1);
                bar.hover = None;
                bar.pressed = None;
                // An opened search stays open while its item is there and
                // enabled.
                let usable = |id| bar.index_of(id).is_some_and(|i| bar.items[i].enabled);
                if !bar.expanded.is_some_and(usable) {
                    bar.expanded = None;
                }
            }
            let gone = Gone {
                fields: sync_search(shared, window),
                before,
            };
            if !had {
                content_moved(shared, window, hwnd, dpi, bar_px(dpi));
            }
            relayout(shared, window);
            let back_to = bar_of(&shared.state.borrow(), window).map(|bar| bar.back_to);
            settle_focus(shared, window, Some(&gone));
            let disabled: Vec<HWND> = {
                let mut st = shared.state.borrow_mut();
                let Some(bar) = bar_mut(&mut st, window) else {
                    return;
                };
                // Not into a field that is about to go.
                if gone.item_of(bar.back_to).is_some() {
                    bar.back_to = back_to.unwrap_or_default();
                }
                let items = bar.items.iter().filter(|i| !i.enabled);
                items.filter_map(|i| Some(bar.field(i.id)?.edit)).collect()
            };
            for edit in disabled {
                // SAFETY: a live EDIT of this thread.
                unsafe {
                    let _ = EnableWindow(edit, false);
                }
            }
            for (_, edit) in gone.fields {
                // SAFETY: our child window, no longer in the bar.
                unsafe {
                    let _ = DestroyWindow(edit);
                }
            }
            super::command_bar_uia::structure_changed(shared, window);
        }
    }
}

/// The bar (or a drawn menu bar's strip) came (`delta` > 0) or went: the window grows or shrinks so the
/// content keeps its size (a standard title bar; not while maximised),
/// its widgets move, and its insets change.
pub(super) fn content_moved(
    shared: &Rc<Shared>,
    window: WindowId,
    hwnd: HWND,
    dpi: u32,
    delta: i32,
) {
    let custom = super::chrome::has_custom_title_bar(&shared.state.borrow(), hwnd);
    // SAFETY: plain query on a live window.
    let maximised = unsafe { IsZoomed(hwnd) }.as_bool();
    if !custom && !maximised {
        let mut rect = RECT::default();
        // SAFETY: plain calls on a live top-level window; the nested
        // WM_SIZE reports the content size, which this keeps.
        unsafe {
            let _ = GetWindowRect(hwnd, &mut rect);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                rect.right - rect.left,
                rect.bottom - rect.top + delta,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    let _ = dpi;
    // A window not shown yet was placed (`CreateWindow`'s `placement`) at
    // its size without the bar: place it again at its final size, so a
    // centred window stays centred and the work area still holds it.
    // SAFETY: plain query on a live window.
    if !custom && !maximised && !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        let placed = shared
            .state
            .borrow()
            .shell
            .windows
            .get(&window.0)
            .map(|w| w.placement);
        if let Some((placement, anchor)) = placed {
            super::dispatch::place_window(hwnd, placement, anchor);
        }
    }
    // The widgets at the window's top level move by the bar's height.
    super::dispatch::place_content(shared, window);
    shared.content().refit(window);
    report_size(shared, window, hwnd);
    super::chrome::refresh(shared, hwnd);
    // SAFETY: plain invalidation of a live window.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

/// Report window `window`'s content size (the core diffs it).
fn report_size(shared: &Rc<Shared>, window: WindowId, hwnd: HWND) {
    let mut client = RECT::default();
    // SAFETY: plain query on a live window.
    if unsafe { GetClientRect(hwnd, &mut client) }.is_err() {
        return;
    }
    let (width, height) = content_size(
        &shared.state.borrow(),
        window,
        client.right - client.left,
        client.bottom - client.top,
    );
    dispatch_event(
        shared,
        Event::WindowResized {
            window,
            width,
            height,
        },
    );
}

/// Create window `window`'s bar window.
fn create(shared: &Rc<Shared>, window: WindowId, hwnd: HWND) -> bool {
    let raw = Rc::into_raw(shared.clone());
    // SAFETY: a child of a live window; `raw` is released by the window's
    // WM_NCDESTROY (`procs::handle_lifecycle`), or below if creation fails.
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            BAR_CLASS,
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
            0,
            0,
            0,
            0,
            Some(hwnd),
            None,
            Some(shared.kit.hinstance),
            Some(raw as *const c_void),
        )
    };
    let bar = match created {
        Ok(bar) => bar,
        Err(_) => {
            // SAFETY: the window that would own it was never created.
            unsafe { drop(Rc::from_raw(raw)) };
            return false;
        }
    };
    super::input_method::keep_out(bar);
    // Made before the state is borrowed: creating it sends the window
    // messages (`WM_NOTIFYFORMAT`) its procedure reads the state for.
    let tooltip = create_tooltip(shared, hwnd);
    if let Some(w) = shared.state.borrow_mut().shell.windows.get_mut(&window.0) {
        w.bar = Some(CommandBar {
            hwnd: bar,
            items: Vec::new(),
            layout: BarLayout::default(),
            focus: None,
            hover: None,
            pressed: None,
            searches: Vec::new(),
            expanded: None,
            tooltip,
            tools: 0,
            overflow_open: false,
            overflow_presentation: MenuPresentation::Native,
            back_to: HWND::default(),
            generation: 0,
            asked: 0,
            expects: HWND::default(),
            font: HFONT::default(),
            font_dpi: 0,
            edit_brushes: Vec::new(),
            dimmed: false,
            fields_dimmed: false,
            size_px: (0, 0),
        });
    }
    true
}

/// What a new toolbar leaves out: the fields of its search items, still to
/// be destroyed, and the items the bar had, to tell where theirs were.
struct Gone {
    fields: Vec<(ToolbarItemId, HWND)>,
    before: Vec<NativeToolbarItem>,
}

impl Gone {
    /// The item whose field `edit` was.
    fn item_of(&self, edit: HWND) -> Option<ToolbarItemId> {
        let mut fields = self.fields.iter();
        fields.find(|f| f.1 == edit).map(|f| f.0)
    }
}

/// Create or destroy the search fields' `EDIT`s to match the toolbar: a
/// search item keeps its field (its text, focus and caret) for as long as
/// it is in the toolbar, and a new item (a replacement's included) gets a
/// new, empty one. The fields left over are returned, for the caller to
/// destroy once the keyboard is out of them.
#[must_use]
fn sync_search(shared: &Rc<Shared>, window: WindowId) -> Vec<(ToolbarItemId, HWND)> {
    // The fields are siblings of the bar, just after it in z-order (so in
    // Tab and UI Automation order), not its children: UI Automation lists
    // a window's child windows before its virtual children.
    let (root, wanted, gone) = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.shell.windows.get_mut(&window.0) else {
            return Vec::new();
        };
        let root = w.hwnd;
        let Some(bar) = w.bar.as_mut() else {
            return Vec::new();
        };
        let wanted: Vec<NativeToolbarItem> = bar
            .items
            .iter()
            .filter(|i| matches!(i.kind, ToolbarItemKind::Search { .. }))
            .cloned()
            .collect();
        let (kept, gone): (Vec<SearchField>, Vec<SearchField>) = std::mem::take(&mut bar.searches)
            .into_iter()
            .partition(|f| wanted.iter().any(|i| i.id == f.item));
        bar.searches = kept;
        (root, wanted, gone)
    };
    for item in &wanted {
        let existing = bar_of(&shared.state.borrow(), window)
            .and_then(|bar| bar.field(item.id))
            .map(|f| f.edit);
        let edit = match existing {
            Some(edit) => edit,
            None => {
                let Some(edit) = create_field(shared, root) else {
                    continue;
                };
                let font = bar_of(&shared.state.borrow(), window).map(|bar| bar.font);
                if let Some(font) = font.filter(|f| !f.0.is_null()) {
                    // SAFETY: a live EDIT; the font outlives it.
                    unsafe {
                        SendMessageW(
                            edit,
                            WM_SETFONT,
                            Some(WPARAM(font.0 as usize)),
                            Some(LPARAM(0)),
                        );
                    }
                }
                if let Some(bar) = bar_mut(&mut shared.state.borrow_mut(), window) {
                    bar.searches.push(SearchField {
                        item: item.id,
                        edit,
                        composing: false,
                        ime_result: false,
                        pending: None,
                        untold: VecDeque::new(),
                    });
                }
                edit
            }
        };
        if let ToolbarItemKind::Search { placeholder } = &item.kind {
            let cue = wide(placeholder);
            // SAFETY: a live EDIT; the text outlives the call. TRUE: the
            // placeholder shows while the field is focused and empty, as
            // WinUI's does.
            unsafe {
                SendMessageW(
                    edit,
                    EM_SETCUEBANNER,
                    Some(WPARAM(1)),
                    Some(LPARAM(cue.as_ptr() as isize)),
                );
            }
        }
        let name = if item.title.is_empty() {
            match &item.kind {
                ToolbarItemKind::Search { placeholder } => placeholder.clone(),
                _ => String::new(),
            }
        } else {
            item.title.clone()
        };
        super::annotate::name_window(&shared.kit, edit, &name);
        // One that is disabled now is so once the keyboard is out of it.
        if item.enabled {
            // SAFETY: a live EDIT of this thread.
            unsafe {
                let _ = EnableWindow(edit, true);
            }
        }
    }
    // Toolbar order.
    if let Some(bar) = bar_mut(&mut shared.state.borrow_mut(), window) {
        let order: Vec<ToolbarItemId> = wanted.iter().map(|i| i.id).collect();
        bar.searches
            .sort_by_key(|f| order.iter().position(|id| *id == f.item));
    }
    gone.into_iter().map(|f| (f.item, f.edit)).collect()
}

/// A search field's `EDIT`, hidden, as a child of window `root`, with the
/// subclass that tracks its input method and keeps the pointer from it
/// behind a modal surface.
fn create_field(shared: &Rc<Shared>, root: HWND) -> Option<HWND> {
    // SAFETY: a stock EDIT as a child of the live window.
    let edit = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR::null(),
            WS_CHILD | WS_CLIPSIBLINGS | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            0,
            0,
            0,
            0,
            Some(root),
            Some(HMENU(SEARCH_ID as *mut c_void)),
            Some(shared.kit.hinstance),
            None,
        )
    }
    .ok()?;
    super::input_method::settle_in_field(edit);
    let raw = Rc::into_raw(shared.clone());
    // SAFETY: the subclass releases `raw` on WM_NCDESTROY; if installing
    // it fails, it is released here.
    unsafe {
        if !super::comctl::comctl32().set_window_subclass(edit, Some(field_proc), 0, raw as usize) {
            drop(Rc::from_raw(raw));
        }
    }
    Some(edit)
}

fn bar_mut(st: &mut State, window: WindowId) -> Option<&mut CommandBar> {
    st.shell
        .windows
        .get_mut(&window.0)
        .and_then(|w| w.bar.as_mut())
}

fn bar_of(st: &State, window: WindowId) -> Option<&CommandBar> {
    st.shell.windows.get(&window.0).and_then(|w| w.bar.as_ref())
}

/// `SetToolbarItemState`: item `item`'s enabled and checked state.
pub(super) fn set_item_state(
    shared: &Rc<Shared>,
    window: WindowId,
    item: ToolbarItemId,
    enabled: bool,
    checked: Option<bool>,
) {
    let (bar_hwnd, edit, changed, moved, uncovered) = {
        let mut st = shared.state.borrow_mut();
        let Some(bar) = bar_mut(&mut st, window) else {
            return;
        };
        let Some(index) = bar.index_of(item) else {
            return; // a toolbar replaced since
        };
        let it = &mut bar.items[index];
        let changed = (it.enabled != enabled, it.checked != checked);
        it.enabled = enabled;
        it.checked = checked;
        let edit = bar.field(item).map(|f| f.edit);
        // The keyboard cannot stay on a disabled item: it moves to the
        // next one along (else the one before).
        let order = bar.layout.focus_order(&bar.items);
        let before = bar.focus;
        if let Some(f) = bar.focus.filter(|f| !order.contains(f)) {
            let at = bar.layout.placed.iter().position(|p| p.slot == f);
            bar.focus = at
                .and_then(|at| {
                    bar.layout.placed[at..]
                        .iter()
                        .chain(bar.layout.placed[..at].iter().rev())
                        .map(|p| p.slot)
                        .find(|s| order.contains(s))
                })
                .or_else(|| logic::step(&order, None, Move::First));
        }
        // Nor can a disabled search cover the bar: nothing could close it.
        let uncovered = !enabled && bar.expanded == Some(item);
        if uncovered {
            bar.expanded = None;
        }
        (bar.hwnd, edit, changed, bar.focus != before, uncovered)
    };
    if let Some(edit) = edit {
        // The keyboard goes out of the field first: a disabled window may
        // keep it or lose it.
        if uncovered {
            relayout(shared, window);
        } else {
            settle_focus(shared, window, None);
        }
        // As the item is now: an event that reached the app meanwhile may
        // have changed it again.
        let now = bar_of(&shared.state.borrow(), window)
            .and_then(|bar| Some(bar.items[bar.index_of(item)?].enabled));
        if let Some(now) = now {
            // SAFETY: a live EDIT of this thread.
            unsafe {
                let _ = EnableWindow(edit, now);
            }
        }
    }
    // SAFETY: plain invalidation of a live window.
    unsafe {
        let _ = InvalidateRect(Some(bar_hwnd), None, false);
    }
    // Whether the bar is a tab stop follows what the keyboard can reach.
    update_tab_stop(shared, window);
    super::command_bar_uia::state_changed(shared, window, item, changed.0, changed.1);
    if moved {
        super::command_bar_uia::focus_changed(shared, window);
    }
}

/// `SetToolbarSearchText`: search item `item`'s field shows `text`, not
/// reported back, the caret at its end. While the input method is
/// composing in it the write waits: a cancelled composition then shows
/// it, a committed one keeps the user's text (as a text input does).
pub(super) fn set_search_text(
    shared: &Rc<Shared>,
    window: WindowId,
    item: ToolbarItemId,
    text: &str,
) {
    let edit = {
        let mut st = shared.state.borrow_mut();
        let Some(field) = bar_mut(&mut st, window).and_then(|bar| bar.field_mut(item)) else {
            return;
        };
        if field.composing || !field.untold.is_empty() {
            field.pending = Some(text.to_owned());
            return;
        }
        field.edit
    };
    write_field(shared, edit, text);
}

/// Write `text` into a search field without reporting it, the caret at
/// its end.
fn write_field(shared: &Rc<Shared>, edit: HWND, text: &str) {
    shared.kit.set_text(edit, text);
    let len = text.encode_utf16().count();
    shared.kit.select_text(edit, len, len);
}

/// `FocusToolbarItem`: search item `item`'s field takes the keyboard
/// focus, opened first if it is collapsed. Another search the user had
/// opened over the bar closes, with its text. The window is not activated: an
/// inactive window gets the focus when it is next activated. A disabled
/// item, or one that is no search, changes nothing.
pub(super) fn focus_item(shared: &Rc<Shared>, window: WindowId, item: ToolbarItemId) {
    let (root, dpi, index) = {
        let st = shared.state.borrow();
        let Some(w) = st.shell.windows.get(&window.0) else {
            return;
        };
        let Some(index) = w.bar.as_ref().and_then(|bar| bar.index_of(item)) else {
            return;
        };
        (w.hwnd, w.dpi, index)
    };
    let uncovered = planned(shared, window, dpi, None, None);
    let (reveal, asked) = {
        let mut st = shared.state.borrow_mut();
        let Some(bar) = bar_mut(&mut st, window) else {
            return;
        };
        let reveal = logic::covering_to_focus(&bar.items, index, &bar.layout, &uncovered);
        if let Reveal::Covered(next) = reveal {
            bar.expanded = next.map(|i| bar.items[i].id);
        }
        if reveal != Reveal::Refused {
            bar.asked = bar.asked.wrapping_add(1);
        }
        (reveal, bar.asked)
    };
    expect_focus(shared, window, root);
    match reveal {
        Reveal::Refused => return,
        Reveal::Open => {}
        // The field that has the focus now is about to lose it.
        Reveal::Covered(_) => lay_out(shared, window, false),
    }
    if let Some(edit) = field_to_focus(shared, window, root, item, asked) {
        give_focus(shared, window, root, edit);
    }
}

/// An operation that may call out, and then give the keyboard to the bar,
/// begins: whoever moves the keyboard from here on, keeps it.
fn expect_focus(shared: &Shared, window: WindowId, root: HWND) {
    let focus = focus_in(shared, window, root);
    if let Some(bar) = bar_mut(&mut shared.state.borrow_mut(), window) {
        bar.expects = focus;
    }
}

/// Whether the keyboard is where the bar knows it to be, since
/// [`expect_focus`].
fn focus_as_expected(shared: &Shared, window: WindowId, root: HWND) -> bool {
    let focus = focus_in(shared, window, root);
    bar_of(&shared.state.borrow(), window).is_some_and(|bar| bar.expects == focus)
}

/// Search item `item`'s field, to give it the focus after a layout, as the
/// bar is now: none if an event that reached the app during the layout took
/// the field out of the bar's place for it, asked for another one (`asked`
/// is then not the latest, `CommandBar::asked`), or moved the keyboard, in the
/// bar or out of it ([`expect_focus`]).
fn field_to_focus(
    shared: &Shared,
    window: WindowId,
    root: HWND,
    item: ToolbarItemId,
    asked: u32,
) -> Option<HWND> {
    let focus = focus_in(shared, window, root);
    let st = shared.state.borrow();
    let bar = bar_of(&st, window)?;
    let index = bar.index_of(item)?;
    let field = Slot::Search {
        index,
        collapsed: false,
    };
    let shows =
        logic::open_field_usable(field, &bar.items) && !logic::field_hides(&bar.layout, index);
    let takes = logic::may_take_focus(bar.asked == asked, bar.expects, focus);
    (takes && shows).then(|| bar.field(item).map(|f| f.edit))?
}

/// Give the keyboard focus to `target`, a control of window `root` that
/// shows (or `root` itself, for none), or, while the window is inactive,
/// have it get the focus with the window.
fn give_focus(shared: &Shared, window: WindowId, root: HWND, target: HWND) {
    debug_assert!(
        super::window::is_shown_in(root, target),
        "the keyboard would go to a hidden control"
    );
    // Before the call: what the app does inside it is not the bar's doing.
    if let Some(bar) = bar_mut(&mut shared.state.borrow_mut(), window) {
        bar.expects = target;
    }
    // SAFETY: a plain query.
    if unsafe { GetActiveWindow() } == root {
        // SAFETY: a focus change on a live window of this thread.
        unsafe {
            let _ = SetFocus(Some(target));
        }
    } else if let Some(w) = shared.state.borrow_mut().shell.windows.get_mut(&window.0) {
        w.last_focus = if target == root {
            HWND::default()
        } else {
            target
        };
    }
}

/// The keyboard leaves a search field that cannot have it: one that is
/// collapsed or disabled, or one of `gone`, which are out of the bar. It goes
/// to the nearest place in the bar that can (`logic::focus_after`), else to
/// the window, as from a disabled control (`focus.rs`). Whether it moved.
///
/// The field it leaves may report what the user typed, and the app may change
/// the bar at once: what a caller knew of the bar before is stale after.
fn settle_focus(shared: &Rc<Shared>, window: WindowId, gone: Option<&Gone>) -> bool {
    let Some(root) = shared
        .state
        .borrow()
        .shell
        .windows
        .get(&window.0)
        .map(|w| w.hwnd)
    else {
        return false;
    };
    let focus = focus_in(shared, window, root);
    let target = {
        let mut st = shared.state.borrow_mut();
        let Some(bar) = bar_mut(&mut st, window) else {
            return false;
        };
        let gone = gone.and_then(|gone| Some((gone.item_of(focus)?, gone)));
        let index = bar.field_of_edit(focus).map(|f| bar.index_of(f.item));
        let from = match (index, gone) {
            (Some(Some(index)), _) => logic::From::Item(index),
            (_, Some((item, gone))) => logic::From::Place(logic::place_of_gone(
                &gone.before,
                item,
                &bar.items,
                &bar.layout,
            )),
            _ => return false,
        };
        let shown = match from {
            logic::From::Item(index) => bar.layout.slot_of(index),
            logic::From::Place(_) => None,
        };
        if shown.is_some_and(|slot| logic::open_field_usable(slot, &bar.items)) {
            return false;
        }
        let next = logic::focus_after(&bar.layout, &bar.items, from);
        let field = next
            .filter(|slot| logic::open_field_usable(*slot, &bar.items))
            .and_then(|slot| bar.field(bar.items[slot.item()?].id))
            .map(|field| field.edit);
        match (field, next) {
            (Some(edit), _) => edit,
            (None, Some(_)) => {
                bar.focus = next;
                bar.hwnd
            }
            (None, None) => root,
        }
    };
    give_focus(shared, window, root, target);
    true
}

// ---------------------------------------------------------------------------
// Layout

/// Lay window `window`'s bar out again at its current width and DPI, and
/// place the bar, its search field and its tooltips. The search field with
/// the keyboard focus is the last to collapse.
pub(super) fn relayout(shared: &Rc<Shared>, window: WindowId) {
    lay_out(shared, window, true);
}

/// The control of window `root` that has the keyboard focus or, while the
/// window is inactive, gets it back (`procs.rs`, `on_activate`).
fn focus_in(shared: &Shared, window: WindowId, root: HWND) -> HWND {
    // SAFETY: plain queries.
    let (focus, active) = unsafe { (GetFocus(), GetActiveWindow()) };
    if active == root {
        return focus;
    }
    let st = shared.state.borrow();
    st.shell
        .windows
        .get(&window.0)
        .map_or(HWND::default(), |w| w.last_focus)
}

/// Window `window`'s bar laid out at its current width, with search
/// `expanded` over it and search `focused` the last to collapse.
fn planned(
    shared: &Rc<Shared>,
    window: WindowId,
    dpi: u32,
    expanded: Option<usize>,
    focused: Option<usize>,
) -> BarLayout {
    ensure_font(shared, window, dpi);
    let (root, items, font) = {
        let st = shared.state.borrow();
        let Some((w, bar)) = st
            .shell
            .windows
            .get(&window.0)
            .and_then(|w| Some((w, w.bar.as_ref()?)))
        else {
            return BarLayout::default();
        };
        (w.hwnd, bar.items.clone(), bar.font)
    };
    let mut client = RECT::default();
    // SAFETY: plain query on a live window.
    let _ = unsafe { GetClientRect(root, &mut client) };
    let width = to_pt(client.right - client.left, dpi);
    let measure = label_measurer(font, dpi);
    logic::layout(&items, width, &measure, expanded, focused)
}

/// How often a layout moves the keyboard out of fields that cannot have it,
/// as the app may lay the bar out again each time.
const SETTLE_ROUNDS: usize = 4;

/// [`relayout`]; without `keep_focused` the field with the focus collapses
/// as any other (a search the user closes).
///
/// Moving the keyboard and hiding a field call out: the field that loses the
/// focus commits its composition, and its text reaches the app, which may
/// change the toolbar, the window or the focus and so lay the bar out again,
/// inside this layout. So from the first of these on, this one goes by the bar
/// as it is.
fn lay_out(shared: &Rc<Shared>, window: WindowId, keep_focused: bool) {
    let Some((root, dpi, top)) = ({
        let st = shared.state.borrow();
        st.shell
            .windows
            .get(&window.0)
            .filter(|w| w.bar.is_some())
            .map(|w| (w.hwnd, w.dpi, bar_top_px(&st, window)))
    }) else {
        return;
    };
    let mut client = RECT::default();
    // SAFETY: plain query on a live window.
    let _ = unsafe { GetClientRect(root, &mut client) };
    let width_px = client.right - client.left;
    let height_px = bar_px(dpi);
    let focus = focus_in(shared, window, root);
    let (bar_hwnd, expanded, focused) = {
        let st = shared.state.borrow();
        let Some(bar) = bar_of(&st, window) else {
            return;
        };
        let focused = bar
            .field_of_edit(focus)
            .filter(|_| keep_focused)
            .and_then(|f| bar.index_of(f.item))
            .filter(|i| bar.items[*i].enabled);
        (bar.hwnd, bar.expanded_index(), focused)
    };
    let layout = planned(shared, window, dpi, expanded, focused);
    let (changed, font) = {
        let mut st = shared.state.borrow_mut();
        let Some(bar) = bar_mut(&mut st, window) else {
            return;
        };
        let changed = bar.layout != layout || bar.size_px != (width_px, height_px);
        bar.layout = layout;
        bar.size_px = (width_px, height_px);
        if changed {
            bar.generation = bar.generation.wrapping_add(1);
        }
        let order = bar.layout.focus_order(&bar.items);
        if bar.focus.is_some_and(|f| !order.contains(&f)) {
            // A collapsed search's button and its field are one item.
            bar.focus = match bar.focus {
                Some(Slot::Search { index, .. }) => order
                    .iter()
                    .copied()
                    .find(|s| s.item() == Some(index))
                    .or_else(|| logic::step(&order, None, Move::Last)),
                _ => logic::step(&order, None, Move::Last),
            };
        }
        (changed, bar.font)
    };
    // SAFETY: live windows of this thread.
    unsafe {
        let _ = SetWindowPos(
            bar_hwnd,
            Some(HWND_TOP),
            0,
            top,
            width_px,
            height_px,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(Some(bar_hwnd), None, false);
    }
    // What takes the keyboard shows before it does, and a field that has it
    // hands it on before it is hidden: hiding it would leave the keyboard
    // nowhere.
    let hidden = place_fields(shared, window, font, dpi, top);
    let settled = (0..SETTLE_ROUNDS).any(|_| !settle_focus(shared, window, None));
    if !settled {
        leave_hidden_field(shared, window);
    }
    for edit in hidden {
        let hides = bar_of(&shared.state.borrow(), window).is_some_and(|bar| {
            let field = bar.field_of_edit(edit);
            let index = field.and_then(|f| bar.index_of(f.item));
            index.is_some_and(|index| logic::field_hides(&bar.layout, index))
        });
        if hides {
            // SAFETY: a live EDIT of this thread.
            unsafe {
                let _ = ShowWindow(edit, SW_HIDE);
            }
        }
    }
    raise_bars(shared);
    update_tab_stop(shared, window);
    update_tools(shared, window);
    if changed {
        super::command_bar_uia::structure_changed(shared, window);
    }
}

/// The app put the keyboard back into fields that cannot have it, as often as
/// the bar took it out: from one that is about to be hidden it goes to the bar
/// itself, else to the window, where no field can lose it again.
fn leave_hidden_field(shared: &Rc<Shared>, window: WindowId) {
    let Some(root) = shared
        .state
        .borrow()
        .shell
        .windows
        .get(&window.0)
        .map(|w| w.hwnd)
    else {
        return;
    };
    let focus = focus_in(shared, window, root);
    let target = {
        let mut st = shared.state.borrow_mut();
        let Some(bar) = bar_mut(&mut st, window) else {
            return;
        };
        let field = bar.field_of_edit(focus);
        let Some(index) = field.and_then(|f| bar.index_of(f.item)) else {
            return;
        };
        if !logic::field_hides(&bar.layout, index) {
            return;
        }
        match logic::refuge(&bar.layout, &bar.items, bar.focus) {
            Some(slot) => {
                bar.focus = Some(slot);
                bar.hwnd
            }
            None => root,
        }
    };
    give_focus(shared, window, root, target);
}

/// The bar font at `dpi`, made when the DPI changes.
fn ensure_font(shared: &Rc<Shared>, window: WindowId, dpi: u32) {
    let (face, size) = (shared.kit.face, shared.kit.body_size.get());
    let (old, font, edits) = {
        let mut st = shared.state.borrow_mut();
        let Some(bar) = bar_mut(&mut st, window) else {
            return;
        };
        if bar.font_dpi == dpi && !bar.font.0.is_null() {
            return;
        }
        let old = bar.font;
        bar.font = super::text::create_font(&face, size, 400, dpi);
        bar.font_dpi = dpi;
        let edits: Vec<HWND> = bar.searches.iter().map(|f| f.edit).collect();
        (old, bar.font, edits)
    };
    // Outside the borrow: the fields' subclass reads the state.
    for edit in edits {
        // SAFETY: a live EDIT; the font outlives it (released with the bar).
        unsafe {
            SendMessageW(
                edit,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }
    if !old.0.is_null() {
        // SAFETY: the old font is ours and no longer selected anywhere.
        unsafe {
            let _ = DeleteObject(old.into());
        }
    }
}

/// A label's width in points, measured with `font` at `dpi`.
fn label_measurer(font: HFONT, dpi: u32) -> impl Fn(&str) -> f32 {
    move |label: &str| {
        let text: Vec<u16> = label.encode_utf16().collect();
        if text.is_empty() {
            return 0.0;
        }
        let mut size = SIZE::default();
        // SAFETY: a memory DC owned here; the font is live.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, font.into());
            let _ = GetTextExtentPoint32W(dc, &text, &mut size);
            SelectObject(dc, old);
            let _ = DeleteDC(dc);
        }
        // Rounded up to whole pixels, so the label always fits.
        to_pt(size.cx + 1, dpi)
    }
}

/// Place each search field's `EDIT` in its box and show it, return the ones
/// to hide, whose fields are collapsed or behind an opened search, and cut the bar's window region
/// round the shown ones: the bar is above them in z-order (first in Tab
/// and UI Automation order), so without the holes it would cover them and
/// take their clicks.
fn place_fields(
    shared: &Rc<Shared>,
    window: WindowId,
    font: HFONT,
    dpi: u32,
    top: i32,
) -> Vec<HWND> {
    let (bar_hwnd, size, fields) = {
        let st = shared.state.borrow();
        let Some(bar) = bar_of(&st, window) else {
            return Vec::new();
        };
        let fields: Vec<(HWND, Option<RECT>)> = bar
            .searches
            .iter()
            .map(|f| {
                let rect = bar.index_of(f.item).and_then(|index| {
                    let slot = Slot::Search {
                        index,
                        collapsed: false,
                    };
                    let p = bar.layout.find(slot)?;
                    Some(bar.rect_px(p.x, p.width, SEARCH_HEIGHT, dpi))
                });
                (f.edit, rect)
            })
            .collect();
        (bar.hwnd, bar.size_px, fields)
    };
    let line = line_height_px(font).max(1);
    let mut holes: Vec<RECT> = Vec::new();
    let mut hidden: Vec<HWND> = Vec::new();
    for (edit, field) in fields {
        let Some(field) = field else {
            hidden.push(edit);
            continue;
        };
        let left = field.left + to_px(SEARCH_INSET, dpi);
        let right = (field.right - to_px(SEARCH_GLYPH_ROOM, dpi)).max(left);
        let y = field.top + (field.bottom - field.top - line) / 2;
        holes.push(RECT {
            left,
            top: y,
            right,
            bottom: y + line,
        });
        // In the window's client area: the bar is `top` pixels down.
        // SAFETY: a live EDIT of this thread.
        unsafe {
            let _ = SetWindowPos(
                edit,
                None,
                left,
                top + y,
                right - left,
                line,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = ShowWindow(edit, SW_SHOWNA);
        }
    }
    set_bar_region(bar_hwnd, size, &holes);
    hidden
}

/// The bar's window region: all of it but `holes` (bar pixels); no region
/// without holes.
fn set_bar_region(bar: HWND, size: (i32, i32), holes: &[RECT]) {
    // SAFETY: GDI regions owned here until SetWindowRgn takes the result
    // (the system then owns it); the bar is a live window of this thread.
    unsafe {
        if holes.is_empty() {
            let _ = SetWindowRgn(bar, None, true);
            return;
        }
        let region = CreateRectRgn(0, 0, size.0, size.1);
        for h in holes {
            let hole = CreateRectRgn(h.left, h.top, h.right, h.bottom);
            CombineRgn(Some(region), Some(region), Some(hole), RGN_DIFF);
            let _ = DeleteObject(hole.into());
        }
        if SetWindowRgn(bar, Some(region), true) == 0 {
            let _ = DeleteObject(region.into());
        }
    }
}

fn line_height_px(font: HFONT) -> i32 {
    // SAFETY: a memory DC owned here; the font is live.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let height = super::text::text_metrics(dc, font).map_or(20, |tm| tm.tmHeight);
        let _ = DeleteDC(dc);
        height
    }
}

/// The bar is a tab stop while the keyboard has something to reach in it
/// (a button, or the search field it hands the focus on to).
fn update_tab_stop(shared: &Rc<Shared>, window: WindowId) {
    let (hwnd, stop) = {
        let st = shared.state.borrow();
        let Some(bar) = bar_of(&st, window) else {
            return;
        };
        (
            bar.hwnd,
            !bar.layout.focus_order(&bar.items).is_empty() || !bar.open_fields().is_empty(),
        )
    };
    // SAFETY: plain style change on a live child window.
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let new = if stop {
            style | WS_TABSTOP.0
        } else {
            style & !WS_TABSTOP.0
        };
        if new != style {
            SetWindowLongW(hwnd, GWL_STYLE, new as i32);
        }
    }
}

/// Keep every bar first among its window's children, after a batch
/// placed widgets.
pub(super) fn raise_bars(shared: &Shared) {
    sync_scrims(shared);
    let bars: Vec<(HWND, Vec<HWND>)> = shared
        .state
        .borrow()
        .shell
        .windows
        .values()
        .filter_map(|w| {
            w.bar
                .as_ref()
                .map(|b| (b.hwnd, b.searches.iter().map(|f| f.edit).collect()))
        })
        .collect();
    for (bar, fields) in bars {
        // SAFETY: live child windows of this thread.
        unsafe {
            let _ = SetWindowPos(
                bar,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            // The search fields right after the bar, in toolbar order:
            // next in Tab and UI Automation order. The bar's region has a
            // hole where each is shown, so they are seen and clicked.
            let mut after = bar;
            for field in fields {
                let _ = SetWindowPos(
                    field,
                    Some(after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                after = field;
            }
        }
    }
}

/// The modal surfaces of every window; `None` when they cannot be told now.
pub(super) fn modals(shared: &Shared) -> Option<Vec<(WindowId, Modal)>> {
    let windows: Vec<u32> = {
        let st = shared.state.try_borrow().ok()?;
        st.shell.windows.keys().copied().collect()
    };
    let content = shared.content();
    let modal = |id| Some((WindowId(id), content.modal(WindowId(id)).ok()?));
    windows.into_iter().map(modal).collect()
}

/// Dim or undim each bar as a modal surface comes and goes in its window,
/// repainting the bar and its search fields when that changes.
fn sync_scrims(shared: &Shared) {
    super::drawn_menu_bar::sync_scrims(shared);
    let Some(over) = modals(shared) else {
        return;
    };
    let changed: Vec<HWND> = {
        let Ok(mut st) = shared.state.try_borrow_mut() else {
            return;
        };
        let mut changed = Vec::new();
        for (WindowId(id), modal) in over {
            let over = modal.toolbar;
            let covered = !ModalToolbar::lets_through(over, false);
            let fields = !ModalToolbar::lets_through(over, true);
            let Some(bar) = st.shell.windows.get_mut(&id).and_then(|w| w.bar.as_mut()) else {
                continue;
            };
            if bar.dimmed != covered {
                bar.dimmed = covered;
                changed.push(bar.hwnd);
            }
            if bar.fields_dimmed != fields {
                bar.fields_dimmed = fields;
                changed.extend(bar.searches.iter().map(|f| f.edit));
            }
        }
        changed
    };
    for hwnd in changed {
        // SAFETY: live child windows of this thread.
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, true);
        }
    }
}

/// The window procedure's messages from a command bar's search field,
/// which is a child of the window: its notifications and colours go to
/// the bar. `None` for any other message.
pub(super) fn search_message(
    shared: &Shared,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if msg != WM_COMMAND && msg != WM_CTLCOLOREDIT {
        return None;
    }
    let from = HWND(lparam.0 as *mut c_void);
    if from.0.is_null() {
        return None;
    }
    let bar = {
        let st = shared.state.try_borrow().ok()?;
        st.shell.windows.values().find_map(|w| {
            w.bar
                .as_ref()
                .filter(|b| b.field_of_edit(from).is_some())
                .map(|b| b.hwnd)
        })?
    };
    // SAFETY: a message to a live window of this thread.
    Some(unsafe { SendMessageW(bar, msg, Some(wparam), Some(lparam)) })
}

// ---------------------------------------------------------------------------
// Tooltips

/// The bar's tooltip control, owned by window `root` (destroyed with it,
/// or with the bar).
fn create_tooltip(shared: &Shared, root: HWND) -> HWND {
    // SAFETY: the stock comctl32 class, owned by a live window.
    unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            PCWSTR::null(),
            WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            Some(root),
            None,
            Some(shared.kit.hinstance),
            None,
        )
    }
    .unwrap_or_default()
}

/// What slot `slot`'s tooltip says: the item's tooltip, else for a
/// command shown as its icon alone its title (WinUI's `AppBarButton`
/// shows its label as the tooltip when the label is hidden). A labelled
/// command without a tooltip has none.
pub(super) fn tip_text(bar: &CommandBar, slot: Slot) -> Option<String> {
    let item = match slot {
        Slot::Overflow => return Some(OVERFLOW_NAME.to_owned()),
        Slot::Search {
            collapsed: false, ..
        } => return None,
        s => bar.items.get(s.item()?)?,
    };
    if !item.tooltip.is_empty() {
        return Some(item.tooltip.clone());
    }
    let icon_only = match slot {
        Slot::Search { .. } => true,
        _ => item.kind == ToolbarItemKind::Button && logic::look(item) == Look::IconOnly,
    };
    let title = match &item.kind {
        ToolbarItemKind::Search { placeholder } if item.title.is_empty() => placeholder.clone(),
        _ => item.title.clone(),
    };
    (icon_only && !title.is_empty()).then_some(title)
}

fn tool_info(bar: HWND, id: usize, rect: RECT, text: &mut [u16]) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_SUBCLASS,
        hwnd: bar,
        uId: id,
        rect,
        lpszText: PWSTR(text.as_mut_ptr()),
        ..Default::default()
    }
}

/// One tool per placed slot with something to say, its id the slot's
/// place plus one; the old layout's tools go.
fn update_tools(shared: &Shared, window: WindowId) {
    let (tip, bar_hwnd, old, tools) = {
        let st = shared.state.borrow();
        let Some(w) = st.shell.windows.get(&window.0) else {
            return;
        };
        let Some(bar) = w.bar.as_ref() else {
            return;
        };
        let tools: Vec<(usize, RECT, String)> = bar
            .layout
            .placed
            .iter()
            .enumerate()
            .filter_map(|(k, p)| {
                let text = tip_text(bar, p.slot)?;
                Some((k + 1, bar.slot_rect(p.slot, w.dpi)?, text))
            })
            .collect();
        (bar.tooltip, bar.hwnd, bar.tools, tools)
    };
    if tip.0.is_null() {
        return;
    }
    // SAFETY: a live tooltip control; each `info` and its text outlive the
    // call (the control copies the text).
    unsafe {
        for id in 1..=old {
            let mut none = [0u16; 1];
            let mut info = tool_info(bar_hwnd, id, RECT::default(), &mut none);
            SendMessageW(
                tip,
                TTM_DELTOOLW,
                None,
                Some(LPARAM(&mut info as *mut _ as isize)),
            );
        }
        for (id, rect, text) in &tools {
            let mut buf = wide(text);
            let mut info = tool_info(bar_hwnd, *id, *rect, &mut buf);
            SendMessageW(
                tip,
                TTM_ADDTOOLW,
                None,
                Some(LPARAM(&mut info as *mut _ as isize)),
            );
        }
    }
    let count = tools.last().map_or(0, |t| t.0);
    if let Some(bar) = bar_mut(&mut shared.state.borrow_mut(), window) {
        bar.tools = count;
    }
}

/// The text window `window`'s tooltip control holds for bar slot `slot`,
/// read back from the control (`TTM_GETTEXTW`); `None` without a tool.
pub(super) fn tool_text(shared: &Shared, window: WindowId, slot: Slot) -> Option<String> {
    let (tip, bar_hwnd, id) = {
        let st = shared.state.borrow();
        let bar = bar_of(&st, window)?;
        let k = bar.layout.placed.iter().position(|p| p.slot == slot)?;
        (bar.tooltip, bar.hwnd, k + 1)
    };
    let mut buf = vec![0u16; 1024];
    let mut info = tool_info(bar_hwnd, id, RECT::default(), &mut buf);
    // SAFETY: a live tooltip control; `info` points at a buffer of the
    // size passed in wParam, which outlives the call.
    unsafe {
        SendMessageW(
            tip,
            TTM_GETTEXTW,
            Some(WPARAM(1024)),
            Some(LPARAM(&mut info as *mut _ as isize)),
        );
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    (len > 0).then(|| String::from_utf16_lossy(&buf[..len]))
}

/// The window was resized, rescaled or restyled: its bar follows.
pub(super) fn window_changed(shared: &Rc<Shared>, window: WindowId) {
    super::drawn_menu_bar::relayout(shared, window);
    relayout(shared, window);
}

// ---------------------------------------------------------------------------
// Painting

/// The colours the bar paints with in `palette`.
#[derive(Clone, Copy)]
struct Colors {
    face: Rgba,
    text: Rgba,
    disabled: Rgba,
    hover: Rgba,
    pressed: Rgba,
    /// A checked button's fill and content, and its pressed and hovered
    /// fills.
    checked: Rgba,
    checked_hover: Rgba,
    checked_pressed: Rgba,
    on_checked: Rgba,
    checked_disabled: Rgba,
    separator: Rgba,
    field: Rgba,
    field_hover: Rgba,
    field_focused: Rgba,
    field_border: Rgba,
    field_bottom: Rgba,
    accent: Rgba,
}

/// The colours a drawn menu bar's strip shares with the bar.
pub(super) struct StripColors {
    pub(super) face: Rgba,
    pub(super) text: Rgba,
    pub(super) hover: Rgba,
    pub(super) pressed: Rgba,
}

pub(super) fn strip_colors(palette: Palette) -> StripColors {
    let c = colors(palette);
    StripColors {
        face: c.face,
        text: c.text,
        hover: c.hover,
        pressed: c.pressed,
    }
}

fn colors(palette: Palette) -> Colors {
    let face = palette.face();
    let accent = palette.accent();
    match palette {
        Palette::HighContrast => {
            let text = sys_color(COLOR_BTNTEXT);
            let highlight = sys_color(COLOR_HIGHLIGHT);
            Colors {
                face: sys_color(COLOR_BTNFACE),
                text,
                disabled: sys_color(COLOR_GRAYTEXT),
                hover: highlight,
                pressed: highlight,
                checked: highlight,
                checked_hover: highlight,
                checked_pressed: highlight,
                on_checked: sys_color(COLOR_HIGHLIGHTTEXT),
                checked_disabled: sys_color(COLOR_GRAYTEXT),
                separator: text,
                field: sys_color(COLOR_WINDOW),
                field_hover: sys_color(COLOR_WINDOW),
                field_focused: sys_color(COLOR_WINDOW),
                field_border: sys_color(COLOR_WINDOWTEXT),
                field_bottom: sys_color(COLOR_WINDOWTEXT),
                accent: highlight,
            }
        }
        Palette::Dark => {
            let white = |a: u8| composite(Rgba::new(255, 255, 255, a), face);
            // AccentFillColorDefault in dark: the palette's accent is
            // already the light shade (`Palette::accent`).
            let checked = accent;
            Colors {
                face,
                text: Rgba::rgb(255, 255, 255),
                // TextFillColorDisabled.
                disabled: white(93),
                // SubtleFillColorSecondary and Tertiary.
                hover: white(15),
                pressed: white(10),
                checked,
                checked_hover: composite(Rgba::new(checked.r, checked.g, checked.b, 230), face),
                checked_pressed: composite(Rgba::new(checked.r, checked.g, checked.b, 204), face),
                // TextOnAccentFillColorPrimary.
                on_checked: Rgba::rgb(0, 0, 0),
                checked_disabled: white(40),
                // DividerStrokeColorDefault.
                separator: white(21),
                // ControlFillColorDefault, Secondary and InputActive.
                field: white(15),
                field_hover: white(21),
                field_focused: Rgba::rgb(30, 30, 30),
                // ControlStrokeColorDefault and ControlStrongStrokeColorDefault.
                field_border: white(18),
                field_bottom: white(139),
                accent: checked,
            }
        }
        Palette::Light => {
            let black = |a: u8| composite(Rgba::new(0, 0, 0, a), face);
            let white = |a: u8| composite(Rgba::new(255, 255, 255, a), face);
            Colors {
                face,
                // TextFillColorPrimary.
                text: black(228),
                disabled: black(92),
                hover: black(9),
                pressed: black(6),
                checked: accent,
                checked_hover: composite(Rgba::new(accent.r, accent.g, accent.b, 230), face),
                checked_pressed: composite(Rgba::new(accent.r, accent.g, accent.b, 204), face),
                on_checked: Rgba::rgb(255, 255, 255),
                checked_disabled: black(55),
                separator: black(20),
                field: white(179),
                field_hover: composite(Rgba::new(249, 249, 249, 128), face),
                field_focused: Rgba::rgb(255, 255, 255),
                field_border: black(15),
                field_bottom: black(114),
                accent,
            }
        }
    }
}

/// What a slot shows, resolved for painting.
struct SlotPaint {
    rect: RECT,
    fill: Option<Rgba>,
    content: Rgba,
    icon: Option<Icon>,
    label: Option<String>,
    look: Look,
}

/// The search field's box as painted.
struct Field {
    rect: RECT,
    focused: bool,
    hovered: bool,
    enabled: bool,
}

/// Everything one paint of the bar needs, read from the state.
struct BarPaint {
    size: (i32, i32),
    dpi: u32,
    palette: Palette,
    colors: Colors,
    font: HFONT,
    slots: Vec<SlotPaint>,
    separators: Vec<RECT>,
    fields: Vec<Field>,
    focus: Option<RECT>,
    /// The smoke over the whole bar while a modal dialog covers the window.
    scrim: Option<Rgba>,
}

fn read_paint(shared: &Shared, bar_hwnd: HWND) -> Option<BarPaint> {
    let cues = super::window::focus_cues_shown(bar_hwnd);
    let st = shared.state.borrow();
    let (window, _) = window_of_bar(&st, bar_hwnd)?;
    let w = st.shell.windows.get(&window.0)?;
    let bar = w.bar.as_ref()?;
    let dpi = w.dpi;
    let palette = w.palette;
    let c = colors(palette);
    // SAFETY: plain queries.
    let focus_now = unsafe { GetFocus() };
    // The focus visual is the keyboard's, as on the content's controls.
    let ringed = focus_now == bar_hwnd && cues;
    let mut slots = Vec::new();
    let mut separators = Vec::new();
    let mut fields = Vec::new();
    for placed in &bar.layout.placed {
        match placed.slot {
            Slot::Item(i) => {
                let item = &bar.items[i];
                match item.kind {
                    ToolbarItemKind::Separator => {
                        let r = bar.rect_px(placed.x, placed.width, SEPARATOR_HEIGHT, dpi);
                        separators.push(r);
                    }
                    ToolbarItemKind::Button => {
                        let look = logic::look(item);
                        slots.push(slot_paint(
                            bar,
                            placed.slot,
                            &c,
                            item.enabled,
                            item.checked == Some(true),
                            item.icon,
                            (look != Look::IconOnly).then(|| item.title.clone()),
                            look,
                            dpi,
                        ));
                    }
                    _ => {}
                }
            }
            Slot::Search {
                index,
                collapsed: true,
            } => {
                let item = &bar.items[index];
                slots.push(slot_paint(
                    bar,
                    placed.slot,
                    &c,
                    item.enabled,
                    false,
                    Some(Icon::Search),
                    None,
                    Look::IconOnly,
                    dpi,
                ));
            }
            Slot::Search {
                index,
                collapsed: false,
            } => {
                let r = bar.rect_px(placed.x, placed.width, SEARCH_HEIGHT, dpi);
                let item = &bar.items[index];
                fields.push(Field {
                    rect: r,
                    focused: bar.field(item.id).is_some_and(|f| f.edit == focus_now),
                    hovered: bar.hover == Some(placed.slot),
                    enabled: item.enabled,
                });
            }
            Slot::Overflow => {
                slots.push(slot_paint(
                    bar,
                    placed.slot,
                    &c,
                    true,
                    bar.overflow_open,
                    Some(Icon::More),
                    None,
                    Look::IconOnly,
                    dpi,
                ));
            }
        }
    }
    let focus = bar
        .focus
        .filter(|_| ringed)
        .and_then(|s| bar.slot_rect(s, dpi));
    Some(BarPaint {
        size: bar.size_px,
        dpi,
        palette,
        colors: c,
        font: bar.font,
        slots,
        separators,
        fields,
        focus,
        scrim: bar
            .dimmed
            .then(|| super::drawn_alert::colors(palette).smoke),
    })
}

#[allow(clippy::too_many_arguments)]
fn slot_paint(
    bar: &CommandBar,
    slot: Slot,
    c: &Colors,
    enabled: bool,
    checked: bool,
    icon: Option<Icon>,
    label: Option<String>,
    look: Look,
    dpi: u32,
) -> SlotPaint {
    let hovered = enabled && bar.hover == Some(slot);
    let pressed = hovered && bar.pressed == Some(slot);
    let (fill, content) = match (enabled, checked) {
        (false, true) => (Some(c.checked_disabled), c.face),
        (false, false) => (None, c.disabled),
        (true, true) => (
            Some(if pressed {
                c.checked_pressed
            } else if hovered {
                c.checked_hover
            } else {
                c.checked
            }),
            c.on_checked,
        ),
        (true, false) => (
            if pressed {
                Some(c.pressed)
            } else if hovered {
                Some(c.hover)
            } else {
                None
            },
            if hovered && c.hover == c.checked {
                // High contrast: highlight text on the highlight.
                c.on_checked
            } else {
                c.text
            },
        ),
    };
    SlotPaint {
        rect: bar.slot_rect(slot, dpi).unwrap_or_default(),
        fill,
        content,
        icon,
        label,
        look,
    }
}

fn rect_f(r: RECT) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left as f32,
        top: r.top as f32,
        right: r.right as f32,
        bottom: r.bottom as f32,
    }
}

/// Paint the bar into `hdc`.
fn paint(shared: &Shared, bar_hwnd: HWND, hdc: HDC, print: bool) {
    let Some(p) = read_paint(shared, bar_hwnd) else {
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

fn paint_into(shared: &Shared, dc: HDC, all: &RECT, p: &BarPaint) {
    let s = p.dpi as f32 / 96.0;
    let radius = CORNER_RADIUS * s;
    let icon_px = ICON_SIZE * s;
    // The bundled drawings: 2 points wide at 24, so 4/3 at 16.
    let stroke = 2.0 * ICON_SIZE / 24.0 * s;
    // SAFETY: GDI on the caller's DC.
    unsafe {
        let brush = CreateSolidBrush(colorref(p.colors.face));
        FillRect(dc, all, brush);
        let _ = DeleteObject(brush.into());
    }
    let mut marks: Vec<Mark> = Vec::new();
    for r in &p.separators {
        let x = ((r.left + r.right) / 2) as f32 + 0.5;
        marks.push(Mark::Line {
            from: (x, r.top as f32),
            to: (x, r.bottom as f32),
            color: p.colors.separator,
            width: s.round().max(1.0),
        });
    }
    let mut labels: Vec<(RECT, String, Rgba)> = Vec::new();
    for slot in &p.slots {
        if let Some(fill) = slot.fill {
            marks.push(Mark::Fill {
                rect: rect_f(slot.rect),
                radius,
                color: fill,
            });
        }
        let r = slot.rect;
        let mid_y = (r.top + r.bottom) as f32 / 2.0;
        let pad = logic::BUTTON_PADDING * s;
        let icon_left = match slot.look {
            Look::IconOnly => (r.left + r.right) as f32 / 2.0 - icon_px / 2.0,
            _ => r.left as f32 + pad,
        };
        if let Some(icon) = slot.icon {
            marks.push(Mark::Icon {
                rect: D2D_RECT_F {
                    left: icon_left.round(),
                    top: (mid_y - icon_px / 2.0).round(),
                    right: icon_left.round() + icon_px,
                    bottom: (mid_y - icon_px / 2.0).round() + icon_px,
                },
                path: aluminium_core::view::fallback_path(icon),
                color: slot.content,
                width: stroke,
            });
        }
        if let Some(label) = &slot.label {
            let left = match (slot.look, slot.icon.is_some()) {
                (Look::IconAndLabel, true) => icon_left + icon_px + ICON_LABEL_GAP * s,
                _ => r.left as f32 + pad,
            };
            labels.push((
                RECT {
                    left: left.round() as i32,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                },
                label.clone(),
                slot.content,
            ));
        }
    }
    for &Field {
        rect: r,
        focused,
        hovered,
        enabled,
    } in &p.fields
    {
        let c = &p.colors;
        let fill = if !enabled {
            c.face
        } else if focused {
            c.field_focused
        } else if hovered {
            c.field_hover
        } else {
            c.field
        };
        marks.push(Mark::Fill {
            rect: rect_f(r),
            radius,
            color: fill,
        });
        marks.push(Mark::Outline {
            rect: rect_f(r),
            radius,
            color: c.field_border,
            width: s.round().max(1.0),
        });
        // The bottom edge: the strong stroke, or the accent 2 points thick
        // while focused.
        let (bottom, thick) = if focused && enabled {
            (c.accent, (2.0 * s).round())
        } else {
            (c.field_bottom, s.round().max(1.0))
        };
        marks.push(Mark::Line {
            from: (r.left as f32 + radius, r.bottom as f32 - thick / 2.0),
            to: (r.right as f32 - radius, r.bottom as f32 - thick / 2.0),
            color: bottom,
            width: thick,
        });
        let glyph_x = r.right as f32 - SEARCH_GLYPH_ROOM * s / 2.0 - icon_px / 2.0;
        let mid_y = (r.top + r.bottom) as f32 / 2.0;
        marks.push(Mark::Icon {
            rect: D2D_RECT_F {
                left: glyph_x.round(),
                top: (mid_y - icon_px / 2.0).round(),
                right: glyph_x.round() + icon_px,
                bottom: (mid_y - icon_px / 2.0).round() + icon_px,
            },
            path: aluminium_core::view::fallback_path(Icon::Search),
            color: if enabled { c.text } else { c.disabled },
            width: stroke,
        });
    }
    super::draw::paint_marks(shared, dc, all, &marks);
    // SAFETY: GDI text on the caller's DC; the font is the bar's own.
    unsafe {
        let old = (!p.font.0.is_null()).then(|| SelectObject(dc, p.font.into()));
        SetBkMode(dc, TRANSPARENT);
        for (mut r, text, color) in labels {
            SetTextColor(dc, colorref(color));
            let mut buf: Vec<u16> = text.encode_utf16().collect();
            DrawTextW(
                dc,
                &mut buf,
                &mut r,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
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
// The bar's window

/// The window and its bar that bar window `bar` belongs to.
pub(super) fn window_of_bar(st: &State, bar: HWND) -> Option<(WindowId, HWND)> {
    st.shell
        .windows
        .iter()
        .find(|(_, w)| w.bar.as_ref().is_some_and(|b| b.hwnd == bar))
        .map(|(id, w)| (WindowId(*id), w.hwnd))
}

/// Window procedure for bar windows.
pub(super) unsafe extern "system" fn bar_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: this proc is only registered for the bar class.
    unsafe { super::procs::class_proc(hwnd, msg, wparam, lparam, bar_message) }
}

fn bar_message(
    shared: &Rc<Shared>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let (window, _) = window_of_bar(&shared.state.borrow(), hwnd)?;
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
        // A print (PrintWindow, a capture) draws what WM_PAINT draws.
        WM_PRINTCLIENT => {
            paint(shared, hwnd, HDC(wparam.0 as *mut c_void), true);
            Some(LRESULT(0))
        }
        WM_GETDLGCODE => Some(LRESULT(DLGC_WANTARROWS)),
        WM_GETOBJECT => super::command_bar_uia::get_object(shared, hwnd, wparam, lparam),
        WM_MOUSEMOVE => {
            // Behind a modal surface nothing in the bar lights up.
            let slot =
                slot_at(shared, window, lparam).filter(|s| !slot_blocked(shared, window, *s));
            let changed = set_pointer(shared, window, |bar| {
                let before = bar.hover;
                bar.hover = slot;
                before != slot
            });
            if changed {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: track is a valid, sized TRACKMOUSEEVENT.
                unsafe {
                    let _ = TrackMouseEvent(&mut track);
                }
            }
            Some(LRESULT(0))
        }
        WM_MOUSELEAVE => {
            set_pointer(shared, window, |bar| {
                let changed = bar.hover.is_some();
                bar.hover = None;
                changed
            });
            Some(LRESULT(0))
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // Behind a modal surface the bar takes no clicks, as the
            // content behind it does not.
            let slot =
                slot_at(shared, window, lparam).filter(|s| !slot_blocked(shared, window, *s));
            if let Some(slot) = slot.filter(|s| slot_enabled(shared, window, *s)) {
                set_pointer(shared, window, |bar| {
                    bar.hover = Some(slot);
                    bar.pressed = Some(slot);
                    true
                });
                // SAFETY: capture for this thread's window.
                unsafe {
                    SetCapture(hwnd);
                }
            }
            Some(LRESULT(0))
        }
        WM_LBUTTONUP => {
            let pressed = shared
                .state
                .borrow()
                .shell
                .windows
                .get(&window.0)
                .and_then(|w| w.bar.as_ref())
                .and_then(|b| b.pressed);
            // Released off the pressed command (anywhere outside its
            // rectangle, above or below the bar too), it does nothing.
            let slot = slot_at(shared, window, lparam);
            set_pointer(shared, window, |bar| {
                bar.pressed = None;
                bar.hover = slot;
                true
            });
            // SAFETY: plain capture calls on this thread.
            unsafe {
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
            if let Some(slot) = pressed.filter(|p| Some(*p) == slot) {
                activate(shared, window, slot, false);
            }
            Some(LRESULT(0))
        }
        WM_CAPTURECHANGED => {
            set_pointer(shared, window, |bar| bar.pressed.take().is_some());
            Some(LRESULT(0))
        }
        WM_SETFOCUS => {
            let previous = HWND(wparam.0 as *mut c_void);
            if blocked(shared, window) {
                refuse_focus(shared, window, hwnd, previous);
            } else {
                on_focus(shared, window, previous);
            }
            Some(LRESULT(0))
        }
        WM_KILLFOCUS => {
            // SAFETY: plain invalidation of a live window.
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            Some(LRESULT(0))
        }
        // The default procedure records the state.
        WM_UPDATEUISTATE => {
            // SAFETY: plain invalidation of a live window.
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            None
        }
        WM_COMMAND if loword_w(wparam) as usize == SEARCH_ID => {
            let edit = HWND(lparam.0 as *mut c_void);
            match hiword_w(wparam) {
                EN_CHANGE => search_changed(shared, window, edit),
                EN_SETFOCUS => {
                    // SAFETY: plain invalidation of a live window.
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                EN_KILLFOCUS => search_left(shared, window, edit),
                _ => {}
            }
            Some(LRESULT(0))
        }
        WM_CTLCOLOREDIT => Some(edit_colors(
            shared,
            window,
            HDC(wparam.0 as *mut c_void),
            HWND(lparam.0 as *mut c_void),
        )),
        m if m == overflow_message() => {
            open_overflow(shared, window, wparam.0 != 0);
            Some(LRESULT(0))
        }
        // UI Automation invoked an element of this layout (`wparam` is its
        // index among the placed slots, `lparam` the layout's generation).
        m if m == super::command_bar_uia::invoke_message() => {
            let slot = bar_of(&shared.state.borrow(), window)
                .filter(|bar| bar.generation == lparam.0 as u32)
                .and_then(|bar| bar.layout.placed.get(wparam.0).map(|p| p.slot));
            if let Some(slot) = slot {
                activate(shared, window, slot, false);
            }
            Some(LRESULT(0))
        }
        _ => None,
    }
}

/// The slot under the bar point in a mouse message's `lparam` (pixels,
/// signed: a captured pointer may be outside the bar), if any: one whose
/// whole rectangle holds the point, across and up and down.
fn slot_at(shared: &Shared, window: WindowId, lparam: LPARAM) -> Option<Slot> {
    let (x, y) = (signed_x(lparam), signed_y(lparam));
    let st = shared.state.borrow();
    let w = st.shell.windows.get(&window.0)?;
    let bar = w.bar.as_ref()?;
    let slot = bar.layout.slot_at(to_pt(x, w.dpi), &bar.items)?;
    let r = bar.slot_rect(slot, w.dpi)?;
    (x >= r.left && x < r.right && y >= r.top && y < r.bottom).then_some(slot)
}

/// Whether the bar of window `window` takes no input: a modal surface
/// covers the window ([`Content::modal`](super::line::Content::modal), as for the
/// content behind it), or the window is disabled (an alert drawn in it, a task dialog, a
/// file dialog: what keeps the content from input, `window::usable`).
/// Keyboard, pointer and UI Automation activation, of the bar's items and
/// its overflow, all ask it.
pub(super) fn blocked(shared: &Shared, window: WindowId) -> bool {
    // Fails closed: with the state already borrowed mutably (a message
    // sent while the backend changes it) the modal cannot be checked, so
    // the bar takes nothing rather than run a command behind one.
    let disabled = shared.state.try_borrow().map_or(true, |st| {
        st.shell.windows.get(&window.0).is_none_or(|w| {
            // SAFETY: a plain query on the window's handle.
            !unsafe { IsWindowEnabled(w.hwnd) }.as_bool()
        })
    });
    let modal = shared.content().modal(window);
    disabled || modal.map_or(true, |modal| modal.topmost.is_some())
}

/// Whether a press of `slot` in window `window`'s bar, by a click or by UI
/// Automation, does nothing: the bar is [`blocked`], and not only by modal
/// surfaces that leave its commands alive (`Prop::ModalToolbar`). The
/// keyboard, and with it the search fields, asks `blocked` itself.
pub(super) fn slot_blocked(shared: &Shared, window: WindowId, slot: Slot) -> bool {
    if !blocked(shared, window) {
        return false;
    }
    let search = matches!(slot, Slot::Search { .. });
    let enabled = shared.state.try_borrow().is_ok_and(|st| {
        st.shell.windows.get(&window.0).is_some_and(|w| {
            // SAFETY: a plain query on the window's handle.
            unsafe { IsWindowEnabled(w.hwnd) }.as_bool()
        })
    });
    let modal = shared.content().modal(window);
    let alive = enabled && modal.is_ok_and(|m| ModalToolbar::lets_through(m.toolbar, search));
    !alive
}

fn slot_enabled(shared: &Shared, window: WindowId, slot: Slot) -> bool {
    let st = shared.state.borrow();
    let Some(bar) = bar_of(&st, window) else {
        return false;
    };
    match slot.item() {
        Some(i) => bar.items.get(i).is_some_and(|it| it.enabled),
        None => true,
    }
}

/// Change the bar's pointer state with `change`; repaint if it says so.
fn set_pointer(
    shared: &Shared,
    window: WindowId,
    change: impl FnOnce(&mut CommandBar) -> bool,
) -> bool {
    let hwnd = {
        let mut st = shared.state.borrow_mut();
        let Some(bar) = bar_mut(&mut st, window) else {
            return false;
        };
        if !change(bar) {
            return false;
        }
        bar.hwnd
    };
    // SAFETY: plain invalidation of a live window.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    true
}

/// The bar or its field `hwnd` got the focus behind a modal surface (UI
/// Automation, which focuses an element's window itself, or a stray
/// `SetFocus`): it goes back to where it came from, or to the window when
/// that was the bar too.
fn refuse_focus(shared: &Shared, window: WindowId, hwnd: HWND, previous: HWND) {
    // `blocked` fails closed with the state borrowed: do not borrow it here.
    let in_bar = shared
        .state
        .try_borrow()
        .is_ok_and(|st| bar_of(&st, window).is_some_and(|b| b.contains(previous)));
    // SAFETY: plain queries and a focus change on live windows of this
    // thread.
    unsafe {
        let back = if previous.0.is_null() || in_bar {
            GetAncestor(hwnd, GA_ROOT)
        } else {
            previous
        };
        let _ = SetFocus(Some(back));
    }
}

/// The bar took the keyboard focus from `previous`: remember where in the
/// content it came from, and give it to the right part of the bar.
fn on_focus(shared: &Rc<Shared>, window: WindowId, previous: HWND) {
    // SAFETY: plain query.
    let shift = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0 };
    let (bar_hwnd, from_bar, has_items, last_field) = {
        let mut st = shared.state.borrow_mut();
        let Some(bar) = bar_mut(&mut st, window) else {
            return;
        };
        let from_bar = bar.contains(previous);
        // SAFETY: plain query.
        let root = unsafe { GetAncestor(bar.hwnd, GA_ROOT) };
        // The window itself is no place to go back to: it has the focus while
        // a dialog is over the bar (`set_aside.rs`).
        if !previous.0.is_null() && !from_bar && previous != root {
            bar.back_to = previous;
        }
        let order = bar.layout.focus_order(&bar.items);
        if bar.focus.is_none_or(|f| !order.contains(&f)) {
            // Into the bar from before it, the first item; from after it
            // (Shift+Tab), the last.
            bar.focus = logic::step(&order, None, if shift { Move::Last } else { Move::First });
        }
        (
            bar.hwnd,
            from_bar,
            !order.is_empty(),
            bar.open_fields().last().copied(),
        )
    };
    // The search fields are the bar's last stops: Shift+Tab from the
    // content lands in the last, and a bar with nothing else hands the
    // focus straight on.
    let backwards_in = shift && !previous.0.is_null() && !from_bar;
    if let Some(field) = last_field.filter(|_| !has_items || backwards_in) {
        // SAFETY: a live EDIT of this thread.
        unsafe {
            let _ = SetFocus(Some(field));
        }
        return;
    }
    // SAFETY: plain invalidation of a live window.
    unsafe {
        let _ = InvalidateRect(Some(bar_hwnd), None, false);
    }
    super::command_bar_uia::focus_changed(shared, window);
}

/// A search field's text changed: report it, unless the app wrote it or
/// the input method is composing in it (the text is reported once the
/// composition ends).
fn search_changed(shared: &Rc<Shared>, window: WindowId, edit: HWND) {
    if let Some(event) = search_report(shared, window, edit, false) {
        set_field_ime(shared, window, edit, |f| f.untold.push_back(false));
        dispatch_event(shared, event);
    }
}

/// What [`search_changed`] reports. A disabled item takes no new input; what
/// the field had `taken` before is reported all the same.
fn search_report(shared: &Shared, window: WindowId, edit: HWND, taken: bool) -> Option<Event> {
    if shared.kit.suppress.get() > 0 {
        return None;
    }
    let item = {
        let st = shared.state.borrow();
        let bar = bar_of(&st, window)?;
        let field = bar.field_of_edit(edit).filter(|f| !f.composing)?;
        let enabled = bar
            .index_of(field.item)
            .is_some_and(|i| bar.items[i].enabled);
        if !enabled && !taken {
            return None;
        }
        field.item
    };
    let text = super::text::get_window_text(edit);
    Some(Event::ToolbarSearchChanged { window, item, text })
}

/// A search field lost the focus: an opened search closes when it is
/// empty.
fn search_left(shared: &Rc<Shared>, window: WindowId, edit: HWND) {
    let (bar_hwnd, opened) = {
        let st = shared.state.borrow();
        let Some(bar) = bar_of(&st, window) else {
            return;
        };
        let opened = bar
            .field_of_edit(edit)
            .is_some_and(|f| bar.expanded == Some(f.item));
        (bar.hwnd, opened)
    };
    if opened && super::text::get_window_text(edit).is_empty() {
        close_search(shared, window, false);
    }
    // SAFETY: plain invalidation of a live window.
    unsafe {
        let _ = InvalidateRect(Some(bar_hwnd), None, false);
    }
}

/// Close an opened search; `refocus` gives the focus to its button.
fn close_search(shared: &Rc<Shared>, window: WindowId, refocus: bool) {
    let Some(root) = shared
        .state
        .borrow()
        .shell
        .windows
        .get(&window.0)
        .map(|w| w.hwnd)
    else {
        return;
    };
    let index = {
        let mut st = shared.state.borrow_mut();
        let Some(bar) = bar_mut(&mut st, window) else {
            return;
        };
        let Some(index) = bar.expanded_index() else {
            return;
        };
        bar.expanded = None;
        index
    };
    if refocus {
        // Before the layout hides the field, so its focus goes to the
        // button, not to wherever the hiding would leave it.
        if let Some(bar) = bar_mut(&mut shared.state.borrow_mut(), window) {
            bar.focus = Some(Slot::Search {
                index,
                collapsed: true,
            });
        }
    }
    if refocus {
        expect_focus(shared, window, root);
    }
    lay_out(shared, window, false);
    if refocus && focus_as_expected(shared, window, root) {
        let bar_hwnd = bar_of(&shared.state.borrow(), window).map(|b| b.hwnd);
        if let Some(bar_hwnd) = bar_hwnd {
            // SAFETY: a live child window of this thread.
            unsafe {
                let _ = SetFocus(Some(bar_hwnd));
            }
        }
    }
}

/// A search field's fill, text and placeholder colours in `palette`
/// (`dimmed`: under a modal dialog's smoke, as the bar around it is). The
/// placeholder is the palette's (R5-W19), over the fill, dimmer when the
/// field is disabled.
pub(super) fn field_colors(
    palette: Palette,
    dimmed: bool,
    focused: bool,
    enabled: bool,
) -> [Rgba; 3] {
    let c = colors(palette);
    let fill = if !enabled {
        c.face
    } else if focused {
        c.field_focused
    } else {
        c.field
    };
    let text = if enabled { c.text } else { c.disabled };
    let placeholder = composite(super::placeholder::color_for(palette, enabled), fill);
    let mut all = [fill, text, placeholder];
    if dimmed {
        let smoke = super::drawn_alert::colors(palette).smoke;
        all = all.map(|color| composite(smoke, color));
    }
    all
}

/// A search field's placeholder colour (`edit` of window `window`).
fn placeholder_color(shared: &Shared, window: WindowId, edit: HWND) -> Option<Rgba> {
    let st = shared.state.try_borrow().ok()?;
    let w = st.shell.windows.get(&window.0)?;
    let dimmed = w.bar.as_ref()?.fields_dimmed;
    // SAFETY: plain queries on a live EDIT.
    let (focused, enabled) = unsafe { (GetFocus() == edit, IsWindowEnabled(edit).as_bool()) };
    Some(field_colors(w.palette, dimmed, focused, enabled)[2])
}

/// A search field's colours (`WM_CTLCOLOREDIT` from `edit`): its text on
/// its fill.
fn edit_colors(shared: &Shared, window: WindowId, hdc: HDC, edit: HWND) -> LRESULT {
    let mut st = shared.state.borrow_mut();
    let Some(w) = st.shell.windows.get_mut(&window.0) else {
        return LRESULT(0);
    };
    let palette = w.palette;
    let Some(bar) = w.bar.as_mut() else {
        return LRESULT(0);
    };
    // SAFETY: plain queries on a live EDIT.
    let (focused, enabled) = unsafe { (GetFocus() == edit, IsWindowEnabled(edit).as_bool()) };
    let [fill, text, _] = field_colors(palette, bar.fields_dimmed, focused, enabled);
    let brush = match bar.edit_brushes.iter().find(|(color, _)| *color == fill) {
        Some((_, brush)) => *brush,
        None => {
            // SAFETY: a brush owned by the bar until it is released.
            let brush = unsafe { CreateSolidBrush(colorref(fill)) };
            bar.edit_brushes.push((fill, brush));
            brush
        }
    };
    // SAFETY: the DC this message hands over.
    unsafe {
        SetTextColor(hdc, colorref(text));
        SetBkColor(hdc, COLORREF(colorref(fill).0));
    }
    LRESULT(brush.0 as isize)
}

// ---------------------------------------------------------------------------
// Activation and the overflow

/// Activate `slot` of window `window`'s bar, from a click or from the
/// keyboard (`keyboard`: the overflow menu then opens with its first item
/// selected, as a menu opened from the keyboard does).
pub(super) fn activate(shared: &Rc<Shared>, window: WindowId, slot: Slot, keyboard: bool) {
    // One test for every way in (pointer, keyboard, UI Automation): not
    // behind a modal surface that covers it.
    if slot_blocked(shared, window, slot) {
        return;
    }
    let item = {
        let st = shared.state.borrow();
        let Some(bar) = bar_of(&st, window) else {
            return;
        };
        if bar.layout.find(slot).is_none() {
            return;
        }
        slot.item().and_then(|i| bar.items.get(i)).cloned()
    };
    match slot {
        Slot::Overflow => {
            post_overflow(shared, window, keyboard);
        }
        Slot::Search {
            collapsed: true, ..
        } => {
            if let Some(item) = item.filter(|i| i.enabled) {
                open_search(shared, window, item.id);
            }
        }
        Slot::Search { .. } => {}
        Slot::Item(_) => {
            if let Some(item) = item.filter(|i| i.enabled && i.kind == ToolbarItemKind::Button) {
                dispatch_event(
                    shared,
                    Event::ToolbarAction {
                        window,
                        item: item.id,
                    },
                );
            }
        }
    }
}

/// Open collapsed search item `item` over the bar and focus its field.
fn open_search(shared: &Rc<Shared>, window: WindowId, item: ToolbarItemId) {
    let Some(root) = shared
        .state
        .borrow()
        .shell
        .windows
        .get(&window.0)
        .map(|w| w.hwnd)
    else {
        return;
    };
    let asked = {
        let mut st = shared.state.borrow_mut();
        let Some(bar) = bar_mut(&mut st, window) else {
            return;
        };
        if bar.field(item).is_none() {
            return;
        }
        bar.expanded = Some(item);
        bar.asked = bar.asked.wrapping_add(1);
        bar.asked
    };
    expect_focus(shared, window, root);
    // SAFETY: a plain query.
    let active = unsafe { GetActiveWindow() } == root;
    relayout(shared, window);
    if let Some(edit) = field_to_focus(shared, window, root, item, asked) {
        if active {
            // Not over another window that the app has activated since.
            give_focus(shared, window, root, edit);
        } else {
            // SAFETY: a live EDIT of this thread.
            unsafe {
                let _ = SetFocus(Some(edit));
            }
        }
    }
}

/// Open the overflow menu from the loop, once the core is idle.
fn post_overflow(shared: &Shared, window: WindowId, keyboard: bool) {
    if let Some(bar) = bar_of(&shared.state.borrow(), window) {
        // SAFETY: a post to a live window of this thread.
        unsafe {
            let _ = PostMessageW(
                Some(bar.hwnd),
                overflow_message(),
                WPARAM(keyboard.into()),
                LPARAM(0),
            );
        }
    }
}

/// The test driver's answer for the next overflow menu: the item to
/// choose, or `None` to dismiss it.
pub(super) type ArmedOverflow = Option<ToolbarItemId>;

/// Show the overflow menu under the "…" button, and report the item chosen
/// from it: drawn (`drawn_menu.rs`), or native (`TrackPopupMenuEx`, modal).
fn open_overflow(shared: &Rc<Shared>, window: WindowId, keyboard: bool) {
    if shared.dispatching.get() {
        post_overflow(shared, window, keyboard);
        return;
    }
    // Opened from the loop: a modal surface may have come since.
    if slot_blocked(shared, window, Slot::Overflow) {
        return;
    }
    let found = {
        let st = shared.state.borrow();
        let w = st.shell.windows.get(&window.0);
        w.and_then(|w| {
            let bar = w.bar.as_ref()?;
            if bar.overflow_open || bar.layout.overflow.is_empty() {
                return None;
            }
            let anchor = bar.slot_rect(Slot::Overflow, w.dpi)?;
            Some((
                w.hwnd,
                bar.hwnd,
                anchor,
                bar.layout.overflow.clone(),
                bar.items.clone(),
                bar.overflow_presentation,
            ))
        })
    };
    let Some((root, bar_hwnd, anchor, entries, items, presentation)) = found else {
        return;
    };
    if presentation == MenuPresentation::Drawn {
        return draw_overflow(
            shared, window, root, bar_hwnd, anchor, &entries, &items, keyboard,
        );
    }
    // SAFETY: plain menu creation; destroyed below.
    let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    for entry in &entries {
        // SAFETY: a live menu; the text outlives the call.
        unsafe {
            match entry {
                MenuEntry::Separator => {
                    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                MenuEntry::Item(i) => {
                    let item = &items[*i];
                    let mut flags = MF_STRING;
                    if !item.enabled {
                        flags |= MF_GRAYED;
                    }
                    if item.checked == Some(true) {
                        flags |= MF_CHECKED;
                    }
                    // `&` would underline the next letter.
                    let title = wide(&item.title.replace('&', "&&"));
                    let _ = AppendMenuW(hmenu, flags, i + 1, PCWSTR(title.as_ptr()));
                }
            }
        }
    }
    let mut at = POINT {
        x: anchor.right,
        y: anchor.bottom,
    };
    // SAFETY: plain coordinate conversion on a live window.
    unsafe {
        let _ = ClientToScreen(bar_hwnd, &mut at);
    }
    let armed = shared
        .bar_menu_responses
        .borrow_mut()
        .as_mut()
        .map(|armed| armed.pop_front().flatten());
    if let Some(answer) = armed {
        // By the item's command, so items with the same title are told
        // apart; an item not in this menu dismisses it.
        let command = answer.map(|id| {
            let command = items.iter().position(|i| i.id == id).map_or(0, |i| i + 1);
            vec![super::driver::MenuPick::Command(command as u32)]
        });
        super::driver::answer_popup(command);
    }
    set_overflow_open(shared, window, true);
    // The core keeps the toolbar this menu shows until it hears it closed.
    dispatch_event(shared, Event::ToolbarOverflowShown { window, open: true });
    // SAFETY: the menu loop runs on this thread; `root` owns the popup.
    // The owner must be in the foreground for the menu to close when the
    // user clicks elsewhere (TrackPopupMenu's documented requirement), and
    // the posted WM_NULL afterwards lets the next click be seen.
    let command = unsafe {
        let _ = SetForegroundWindow(root);
        let command = TrackPopupMenuEx(
            hmenu,
            (TPM_RETURNCMD | TPM_RIGHTALIGN | TPM_TOPALIGN).0,
            at.x,
            at.y,
            root,
            None,
        );
        let _ = PostMessageW(Some(root), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(hmenu);
        command.0
    };
    set_overflow_open(shared, window, false);
    // An open menu is a snapshot (#84): the item chosen is the one the
    // menu showed, enabled when it opened, whatever the app has done to
    // the toolbar since. The core runs its handler, of a toolbar since
    // replaced too, if told before the menu's closing.
    let chosen = usize::try_from(command)
        .ok()
        .filter(|c| *c > 0)
        .and_then(|c| items.get(c - 1))
        .filter(|item| item.enabled);
    if let Some(item) = chosen {
        dispatch_event(
            shared,
            Event::ToolbarAction {
                window,
                item: item.id,
            },
        );
    }
    dispatch_event(
        shared,
        Event::ToolbarOverflowShown {
            window,
            open: false,
        },
    );
}

/// Open the overflow menu the backend draws, with the same items.
#[allow(clippy::too_many_arguments)]
fn draw_overflow(
    shared: &Rc<Shared>,
    window: WindowId,
    root: HWND,
    bar: HWND,
    button: RECT,
    entries: &[MenuEntry],
    items: &[NativeToolbarItem],
    keyboard: bool,
) {
    let mut menu = NativeMenu::new("");
    menu.entries = entries
        .iter()
        .map(|entry| match entry {
            MenuEntry::Separator => NativeMenuEntry::Separator,
            // Named by its place: two items may have one title.
            MenuEntry::Item(i) => {
                let of = &items[*i];
                let mut item = NativeMenuItem::new(MenuItemId(*i as u64 + 1), of.title.clone());
                item.enabled = of.enabled;
                item.checked = of.checked;
                item.icon = of.icon;
                NativeMenuEntry::Item(item)
            }
        })
        .collect();
    let mut at = POINT {
        x: button.left,
        y: button.top,
    };
    // SAFETY: plain coordinate conversion on a live window.
    unsafe {
        let _ = ClientToScreen(bar, &mut at);
    }
    let button = Area {
        x: at.x,
        y: at.y,
        w: button.right - button.left,
        h: button.bottom - button.top,
    };
    let armed = shared
        .bar_menu_responses
        .borrow_mut()
        .as_mut()
        .map(|armed| armed.pop_front().flatten());
    // An item not in this menu dismisses it.
    let answer = armed.map(|id| {
        id.map(|id| {
            let n = items.iter().position(|i| i.id == id).map_or(0, |i| i + 1);
            vec![super::driver::MenuPick::Command(n as u32)]
        })
    });
    set_overflow_open(shared, window, true);
    // The core keeps the toolbar this menu shows until it hears it closed.
    dispatch_event(shared, Event::ToolbarOverflowShown { window, open: true });
    super::drawn_menu::open(
        shared,
        super::drawn_menu::Request {
            purpose: super::drawn_menu::Purpose::Overflow {
                window,
                items: items.iter().map(|i| i.id).collect(),
                button,
            },
            menu,
            owner: root,
            anchor: Anchor::UnderRight(button),
            keyboard,
            answer,
        },
    );
}

/// The overflow menu the backend drew ended, with `item` chosen from it.
/// As with the native one, the core hears the choice before the closing.
pub(super) fn overflow_ended(shared: &Rc<Shared>, window: WindowId, item: Option<ToolbarItemId>) {
    set_overflow_open(shared, window, false);
    if let Some(item) = item {
        dispatch_event(shared, Event::ToolbarAction { window, item });
    }
    dispatch_event(
        shared,
        Event::ToolbarOverflowShown {
            window,
            open: false,
        },
    );
}

fn set_overflow_open(shared: &Rc<Shared>, window: WindowId, open: bool) {
    set_pointer(shared, window, |bar| {
        bar.overflow_open = open;
        if open {
            bar.pressed = None;
        }
        true
    });
    super::command_bar_uia::overflow_changed(shared, window, open);
}

// ---------------------------------------------------------------------------
// The keyboard

/// What keyboard dispatch does with a key while the bar, a search field
/// or (for F6) anything in window `root` has the focus; `None` leaves the
/// key to the rest of dispatch. `focus_text` is how a key in a search
/// field continues, as a focused text input's would. Behind a modal
/// surface the bar is as the content there: its keys go nowhere (Tab
/// still moves the focus) and F6 does not reach it.
pub(super) fn route_key(
    shared: &Rc<Shared>,
    root: HWND,
    key: Key,
    modifiers: Modifiers,
    focus_text: impl FnOnce() -> Offered,
) -> Option<Offered> {
    let (window, bar_hwnd, in_field) = {
        let st = shared.state.try_borrow().ok()?;
        let window = *st.shell.window_ids.get(&super::util::key(root))?;
        let bar = bar_of(&st, window)?;
        // SAFETY: plain query.
        let focus = unsafe { GetFocus() };
        (window, bar.hwnd, bar.field_of_edit(focus).map(|f| f.edit))
    };
    // SAFETY: plain query.
    let focus = unsafe { GetFocus() };
    let in_bar = focus == bar_hwnd || in_field.is_some();
    if blocked(shared, window) {
        return in_bar.then_some(if key == Key::Tab {
            Offered::Pass { walk: true }
        } else {
            Offered::Used
        });
    }
    let plain = modifiers.is_empty();
    if key == Key::F(6) && (plain || modifiers == Modifiers::SHIFT) {
        f6(shared, window, root, focus);
        return Some(Offered::Used);
    }
    if focus == bar_hwnd {
        return bar_key(shared, window, key, modifiers);
    }
    if let Some(edit) = in_field {
        return Some(search_key(shared, window, edit, key, modifiers, focus_text));
    }
    None
}

/// Whether `hwnd` is a search field whose input method is composing: its
/// keys then belong to the input method (Return and Escape included).
pub(super) fn composing_field(shared: &Shared, hwnd: HWND) -> bool {
    shared.state.try_borrow().is_ok_and(|st| {
        st.shell.windows.values().any(|w| {
            w.bar
                .as_ref()
                .and_then(|b| b.field_of_edit(hwnd))
                .is_some_and(|f| f.composing)
        })
    })
}

/// The window whose bar `hwnd` is, or is in.
pub(super) fn window_of(shared: &Shared, hwnd: HWND) -> Option<WindowId> {
    let st = shared.state.try_borrow().ok()?;
    let mut windows = st.shell.windows.iter();
    let bar = windows.find(|(_, w)| w.bar.as_ref().is_some_and(|b| b.contains(hwnd)));
    bar.map(|(id, _)| WindowId(*id))
}

/// Give the search fields of `window` the theme of a dark or light window, as
/// the content gives it to its own fields.
pub(super) fn theme_fields(shared: &Shared, window: WindowId, dark: bool) {
    let edits: Vec<HWND> = {
        let st = shared.state.borrow();
        let bar = st.shell.windows.get(&window.0).and_then(|w| w.bar.as_ref());
        bar.map_or(Vec::new(), |bar| {
            bar.searches.iter().map(|f| f.edit).collect()
        })
    };
    let theme = match dark {
        true => w!("DarkMode_CFD"),
        false => PCWSTR::null(),
    };
    for edit in edits {
        // SAFETY: a live field; null is the default theme.
        unsafe {
            let _ = SetWindowTheme(edit, theme, PCWSTR::null());
        }
    }
}

/// Whether search field `hwnd` does nothing at `msg`, which is not the
/// backend's own: a dialog is over it, and what the user has selected and sees
/// there stays, or it takes no edit now. What an input method commits in a
/// window an alert disabled is from before the alert.
fn field_refuses(shared: &Shared, hwnd: HWND, msg: u32) -> bool {
    let (writes, moves_view) = (super::window::writes(msg), super::window::moves_view(msg));
    if shared.kit.suppress.get() != 0 || !(writes || moves_view) {
        return false;
    }
    // What cannot be told is not in reach.
    let in_reach = window_of(shared, hwnd).is_some_and(|window| {
        let modal = shared.content().modal(window);
        modal.is_ok_and(|modal| modal.topmost.is_none())
    });
    !in_reach || writes && !super::window::usable(hwnd) && !composing_field(shared, hwnd)
}

/// A key while the bar's buttons have the focus.
fn bar_key(
    shared: &Rc<Shared>,
    window: WindowId,
    key: Key,
    modifiers: Modifiers,
) -> Option<Offered> {
    let plain = modifiers.is_empty();
    let step = match key {
        Key::ArrowLeft if plain => Some(Move::Previous),
        Key::ArrowRight if plain => Some(Move::Next),
        Key::Home if plain => Some(Move::First),
        Key::End if plain => Some(Move::Last),
        _ => None,
    };
    if let Some(step) = step {
        move_focus(shared, window, step);
        return Some(Offered::Used);
    }
    let focused = bar_of(&shared.state.borrow(), window).and_then(|b| b.focus);
    let presses = plain
        && (key == Key::Space
            || (key == Key::Enter && shared.core.return_key() == ReturnKey::FocusedControl)
            || (key == Key::ArrowDown && focused == Some(Slot::Overflow)));
    if presses {
        if let Some(slot) = focused {
            activate(shared, window, slot, true);
            return Some(Offered::Used);
        }
    }
    match key {
        // Into the first search field, the bar's next stop.
        Key::Tab if plain => {
            let first = bar_of(&shared.state.borrow(), window)
                .and_then(|bar| bar.open_fields().first().copied());
            match first {
                Some(edit) => {
                    // SAFETY: a live EDIT of this thread.
                    unsafe {
                        let _ = SetFocus(Some(edit));
                    }
                    Some(Offered::Used)
                }
                None => Some(tab_out(shared, window, false)),
            }
        }
        Key::Tab if modifiers == Modifiers::SHIFT => Some(tab_out(shared, window, true)),
        // Arrows that do not move stay in the bar; so does a Return the
        // bar does not take where the focused control owns it.
        Key::ArrowUp | Key::ArrowDown if plain => Some(Offered::Used),
        _ => None,
    }
}

/// A key while search field `edit` has the focus.
fn search_key(
    shared: &Rc<Shared>,
    window: WindowId,
    edit: HWND,
    key: Key,
    modifiers: Modifiers,
    focus_text: impl FnOnce() -> Offered,
) -> Offered {
    let plain = modifiers.is_empty();
    let (item, opened, fields, has_items, bar_hwnd) = {
        let st = shared.state.borrow();
        let Some(bar) = bar_of(&st, window) else {
            return Offered::Used;
        };
        let Some(field) = bar.field_of_edit(edit) else {
            return Offered::Used;
        };
        let enabled = bar
            .index_of(field.item)
            .is_some_and(|i| bar.items[i].enabled);
        (
            enabled.then_some(field.item),
            bar.expanded == Some(field.item),
            bar.open_fields(),
            !bar.layout.focus_order(&bar.items).is_empty(),
            bar.hwnd,
        )
    };
    let at = fields.iter().position(|f| *f == edit);
    match key {
        // Return submits the search, whoever owns Return otherwise.
        Key::Enter if plain => {
            if let Some(item) = item {
                dispatch_event(shared, Event::ToolbarAction { window, item });
            }
            Offered::Used
        }
        Key::Escape if plain && opened => {
            close_search(shared, window, true);
            Offered::Used
        }
        // On to the next field, else out of the bar.
        Key::Tab if plain => match at.and_then(|at| fields.get(at + 1)) {
            Some(next) => {
                // SAFETY: a live EDIT of this thread.
                unsafe {
                    let _ = SetFocus(Some(*next));
                }
                Offered::Used
            }
            None => tab_out(shared, window, false),
        },
        // Back to the field before, else to the bar's buttons, else out.
        Key::Tab if modifiers == Modifiers::SHIFT => {
            if let Some(previous) = at.filter(|at| *at > 0).map(|at| fields[at - 1]) {
                // SAFETY: a live EDIT of this thread.
                unsafe {
                    let _ = SetFocus(Some(previous));
                }
                Offered::Used
            } else if has_items {
                if let Some(bar) = bar_mut(&mut shared.state.borrow_mut(), window) {
                    let order = bar.layout.focus_order(&bar.items);
                    bar.focus = logic::step(&order, None, Move::Last);
                }
                // SAFETY: a live child window of this thread.
                unsafe {
                    let _ = SetFocus(Some(bar_hwnd));
                }
                Offered::Used
            } else {
                tab_out(shared, window, true)
            }
        }
        _ => focus_text(),
    }
}

/// Tab out of the bar, forwards to the content's first stop or backwards
/// to its last (wrapping round as the dialog manager does).
fn tab_out(shared: &Rc<Shared>, window: WindowId, backwards: bool) -> Offered {
    let Some(bar_hwnd) = bar_of(&shared.state.borrow(), window).map(|b| b.hwnd) else {
        return Offered::Used;
    };
    let at = match backwards {
        true => Enter::Last,
        false => Enter::First,
    };
    shared.content().enter(window, at, bar_hwnd);
    Offered::Used
}

/// Move the bar's focus by `step`.
fn move_focus(shared: &Rc<Shared>, window: WindowId, step: Move) {
    let changed = set_pointer(shared, window, |bar| {
        let order = bar.layout.focus_order(&bar.items);
        let to = logic::step(&order, bar.focus, step);
        let changed = to != bar.focus;
        bar.focus = to;
        changed
    });
    if changed {
        super::command_bar_uia::focus_changed(shared, window);
    }
}

/// F6: from the content to the bar, from the bar back to the content.
fn f6(shared: &Rc<Shared>, window: WindowId, root: HWND, focus: HWND) {
    let (bar_hwnd, in_bar, back_to, has_items, first_field) = {
        let st = shared.state.borrow();
        let Some(bar) = bar_of(&st, window) else {
            return;
        };
        (
            bar.hwnd,
            bar.contains(focus),
            bar.back_to,
            !bar.layout.focus_order(&bar.items).is_empty(),
            bar.open_fields().first().copied(),
        )
    };
    // SAFETY: plain queries and focus changes on live windows of this
    // thread.
    unsafe {
        if in_bar {
            let usable = !back_to.0.is_null()
                && GetAncestor(back_to, GA_ROOT) == root
                && IsWindowVisible(back_to).as_bool()
                && IsWindowEnabled(back_to).as_bool();
            if usable {
                let _ = SetFocus(Some(back_to));
            } else if !shared.content().enter(window, Enter::First, bar_hwnd) {
                // Nothing in the content takes focus: the window keeps it.
                let _ = SetFocus(Some(root));
            }
        } else if has_items {
            let _ = SetFocus(Some(bar_hwnd));
        } else if let Some(field) = first_field {
            if let Some(bar) = bar_mut(&mut shared.state.borrow_mut(), window) {
                if focus != root && !focus.0.is_null() {
                    bar.back_to = focus;
                }
            }
            let _ = SetFocus(Some(field));
        }
    }
}

// ---------------------------------------------------------------------------
// The search fields' subclass

/// Subclass on a search field's `EDIT` (`dwrefdata`: a raw `Rc<Shared>`,
/// released on `WM_NCDESTROY`): tracks the input method's composition and
/// keeps the pointer from the field while a modal surface blocks the bar.
unsafe extern "system" fn field_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    dwrefdata: usize,
) -> LRESULT {
    let comctl = super::comctl::comctl32();
    if msg == WM_NCDESTROY {
        return super::procs::guarded(None, || {
            // SAFETY: uninstall ourselves and release the Rc taken at
            // install time, then let the chain see WM_NCDESTROY.
            unsafe {
                comctl.remove_window_subclass(hwnd, Some(field_proc), 0);
                if dwrefdata != 0 {
                    drop(Rc::from_raw(dwrefdata as *const Shared));
                }
                comctl.def_subclass_proc(hwnd, msg, wparam, lparam)
            }
        });
    }
    let shared = (dwrefdata != 0).then(|| {
        let ptr = dwrefdata as *const Shared;
        // SAFETY: from Rc::into_raw at install time, released only on
        // WM_NCDESTROY above; the count is bumped so the Rc outlives
        // anything this message does.
        unsafe {
            Rc::increment_strong_count(ptr);
            Rc::from_raw(ptr)
        }
    });
    super::procs::guarded(shared.as_deref(), || {
        // SAFETY: standard forwarding along the subclass chain.
        let forward = || unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
        let Some(shared) = shared.as_ref().filter(|s| !super::procs::panicked(s)) else {
            return forward();
        };
        // `try_borrow`: a message sent while the backend holds the state
        // (a font or text write) is the stock control's alone. What is not
        // the backend's own is refused then: it cannot be told whether the
        // field is behind a dialog.
        let window = match shared.state.try_borrow() {
            Ok(st) => st
                .shell
                .windows
                .iter()
                .find(|(_, w)| {
                    w.bar
                        .as_ref()
                        .is_some_and(|b| b.field_of_edit(hwnd).is_some())
                })
                .map(|(id, _)| WindowId(*id)),
            Err(_) if field_refuses(shared, hwnd, msg) => return LRESULT(0),
            Err(_) => None,
        };
        let Some(window) = window else {
            return forward();
        };
        match msg {
            // What another program writes, or assistive technology.
            _ if field_refuses(shared, hwnd, msg) => LRESULT(0),
            // The same, let through (`outside_text.rs`).
            WM_SETTEXT if shared.kit.suppress.get() == 0 => {
                let mut composing = false;
                set_field_ime(shared, window, hwnd, |f| {
                    composing = std::mem::replace(&mut f.composing, false);
                });
                // SAFETY: the message's own parameter.
                unsafe { super::outside_text::write(&shared.kit, hwnd, lparam, false, composing) };
                if composing {
                    // It ended with this text, which the user chose.
                    set_field_ime(shared, window, hwnd, |f| {
                        (f.composing, f.ime_result) = (true, true);
                    });
                    end_field_composition(shared, window, hwnd);
                }
                LRESULT(1)
            }
            // Behind a modal surface a click does not reach the field.
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK
            | WM_MBUTTONDOWN
                if blocked(shared, window) =>
            {
                LRESULT(0)
            }
            // Nor does the focus (UI Automation focuses a window itself).
            WM_SETFOCUS if blocked(shared, window) => {
                let result = forward();
                refuse_focus(shared, window, hwnd, HWND(wparam.0 as *mut c_void));
                result
            }
            // The placeholder in the palette's colour (R5-W19,
            // `placeholder.rs`).
            WM_PAINT | WM_PRINTCLIENT => placeholder_color(shared, window, hwnd)
                .and_then(|color| super::placeholder::paint(hwnd, msg, wparam, color))
                .unwrap_or_else(forward),
            WM_IME_STARTCOMPOSITION => {
                set_field_ime(shared, window, hwnd, |f| {
                    f.composing = true;
                    f.ime_result = false;
                });
                forward()
            }
            WM_IME_COMPOSITION => {
                if lparam.0 as u32 & GCS_RESULTSTR.0 != 0 {
                    set_field_ime(shared, window, hwnd, |f| f.ime_result = true);
                }
                forward()
            }
            WM_IME_ENDCOMPOSITION => {
                // The EDIT finishes the composition first (a commit's
                // result string is in it afterwards).
                let result = forward();
                end_field_composition(shared, window, hwnd);
                result
            }
            // A composition is over with the focus, whether or not the input
            // method told this field (`subclass.rs`).
            WM_KILLFOCUS => {
                // Nothing of the app's runs until this message is done with.
                let _leaving = Hold::enter(shared);
                let result = forward();
                end_field_composition(shared, window, hwnd);
                result
            }
            _ => forward(),
        }
    })
}

fn set_field_ime(
    shared: &Shared,
    window: WindowId,
    edit: HWND,
    change: impl FnOnce(&mut SearchField),
) {
    let Ok(mut st) = shared.state.try_borrow_mut() else {
        return;
    };
    if let Some(field) =
        bar_mut(&mut st, window).and_then(|bar| bar.searches.iter_mut().find(|f| f.edit == edit))
    {
        change(field);
    }
}

/// A search field's composition ended. Cancelled with a write from the
/// app waiting, the field shows that write; otherwise (committed, or no
/// write) the text the field now has is reported, once. What was committed is
/// reported though the item is disabled by now: the field took it before, or
/// as the keyboard left it.
fn end_field_composition(shared: &Rc<Shared>, window: WindowId, edit: HWND) {
    let mut ended = None;
    set_field_ime(shared, window, edit, |f| {
        if std::mem::replace(&mut f.composing, false) {
            let committed = std::mem::replace(&mut f.ime_result, false);
            if !committed && f.pending.is_some() && !f.untold.is_empty() {
                // The field shows again what the core has yet to hear, after
                // which it is decided what comes of the write.
                return;
            }
            ended = Some((f.pending.take(), committed));
        }
    });
    match ended {
        None => {}
        Some((Some(text), false)) => write_field(shared, edit, &text),
        Some((_, committed)) => {
            if let Some(event) = search_report(shared, window, edit, committed) {
                set_field_ime(shared, window, edit, |f| f.untold.push_back(!committed));
                // The input method may be in the middle of a call of its own.
                queue_event(shared, event);
            }
        }
    }
}

/// The core is about to hear of search item `item`'s text. Whether it is to.
/// What the app wrote before it is older than what the user did, and goes. But
/// a cancelled composition is nothing the user did: what the app wrote before
/// its end was told shows instead, as if written during it, unless more of the
/// user's is queued, which wins over both.
pub(super) fn search_told(shared: &Rc<Shared>, window: WindowId, item: ToolbarItemId) -> bool {
    let waited = {
        let mut st = shared.state.borrow_mut();
        let field = bar_mut(&mut st, window).and_then(|bar| bar.field_mut(item));
        field.and_then(|f| {
            let cancelled = f.untold.pop_front()?;
            if !cancelled {
                f.pending = None;
                return None;
            }
            // What is held now is the next composition's, or gives way to the
            // edit behind this one.
            f.pending.as_ref()?;
            let last = !f.composing && f.untold.is_empty();
            Some((f.edit, f.pending.take_if(|_| last)))
        })
    };
    if let Some((edit, Some(text))) = &waited {
        write_field(shared, *edit, text);
    }
    waited.is_none()
}

// ---------------------------------------------------------------------------
// The test driver's view

/// The test driver's answers for the next overflow menus.
pub(super) type OverflowAnswers = VecDeque<ArmedOverflow>;

/// Where bar slot `slot` of window `window` is on the screen: its centre.
pub(super) fn slot_screen_centre(shared: &Shared, window: WindowId, slot: Slot) -> Option<POINT> {
    let st = shared.state.borrow();
    let w = st.shell.windows.get(&window.0)?;
    let bar = w.bar.as_ref()?;
    let r = bar.slot_rect(slot, w.dpi)?;
    let mut p = POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    };
    // SAFETY: plain coordinate conversion on a live window.
    unsafe {
        let _ = ClientToScreen(bar.hwnd, &mut p);
    }
    Some(p)
}

/// The keyboard is in the bar's buttons (not a search field).
pub(super) fn bar_has_focus(shared: &Shared, window: WindowId) -> bool {
    // SAFETY: plain query.
    let focus = unsafe { GetFocus() };
    bar_of(&shared.state.borrow(), window).is_some_and(|b| b.hwnd == focus)
}

/// The search item whose field has the focus in window `window`'s bar.
pub(super) fn focused_field(shared: &Shared, window: WindowId) -> Option<ToolbarItemId> {
    // SAFETY: plain query.
    let focus = unsafe { GetFocus() };
    bar_of(&shared.state.borrow(), window)
        .and_then(|b| b.field_of_edit(focus))
        .map(|f| f.item)
}
