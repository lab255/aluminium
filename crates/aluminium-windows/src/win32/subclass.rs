//! Subclasses on `EDIT` controls: Enter handling and IME composition.
//!
//! `TextInput` and `SecureInput` report plain Enter as `Submitted`; a
//! `NumberInput`'s EDIT commits its typed value on Enter. A `TextArea`'s
//! subclass leaves Enter alone, so it inserts a newline.
//!
//! **IME composition** (text inputs, secure inputs and text areas). While
//! the input method has marked text (between `WM_IME_STARTCOMPOSITION` and
//! `WM_IME_ENDCOMPOSITION`), every edit is reported with
//! `TextEdit::composing` set, and a programmatic `Text` is held instead of
//! applied (`widgets::apply_prop`). When the composition ends, committed or
//! cancelled, the held write is discarded and one `TextEdited` with
//! `composing: false` reports the text after the end, with
//! `discarded_text` set if a write was held; the core then decides what the
//! input shows (contract, "Text input and IME composition").
//!
//! The message loop runs every message through `IsDialogMessageW`, which
//! would otherwise turn Enter into a default-button command for the window
//! and never deliver it to the EDIT. Answering `WM_GETDLGCODE` with
//! `DLGC_WANTMESSAGE` for Enter keeps it; Tab and the other navigation keys
//! still go to the dialog manager. From a `TextArea` too, whose EDIT would
//! keep Tab ([`multiline_code`]).

use std::rc::Rc;

use aluminium_core::protocol::{Event, TextEdit, WidgetId, WidgetKind};

use super::comctl::comctl32;
use super::procs::{guarded, panicked};
use super::set_aside::in_reach;
use super::text::get_window_text;
use super::util::key;
use super::widgets::commit_number_edit;
use super::window::{moves_view, usable, writes};
use super::Win32Content;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, FillRect, GetDC, GetSysColorBrush, GetTextMetricsW, GetWindowDC, ReleaseDC,
    SelectObject, COLOR_WINDOW, HBRUSH, HGDIOBJ, TEXTMETRICW,
};
use windows::Win32::UI::Controls::{EM_LINESCROLL, EM_REPLACESEL, EM_SCROLL, EM_SETSEL, EM_UNDO};
use windows::Win32::UI::Input::Ime::{GCS_COMPSTR, GCS_RESULTSTR};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, IsWindowEnabled, VK_CONTROL, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT,
    VK_TAB,
};
use windows::Win32::UI::Shell::SUBCLASSPROC;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetParent, GetWindowLongPtrW, GetWindowRect, SendMessageW, SetWindowPos,
    DLGC_HASSETSEL, DLGC_WANTALLKEYS, DLGC_WANTMESSAGE, DLGC_WANTTAB, ES_MULTILINE, GWL_STYLE,
    HTBORDER, HTCLIENT, HTNOWHERE, MSG, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, WM_CHAR, WM_CLEAR, WM_CONTEXTMENU, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_CUT,
    WM_ENABLE, WM_GETDLGCODE, WM_GETFONT, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION,
    WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST, WM_NCPAINT, WM_PAINT, WM_PASTE,
    WM_PRINTCLIENT, WM_SETFOCUS, WM_SETFONT, WM_SETTEXT, WM_SIZE, WM_UNDO, WM_VSCROLL,
};

/// Whether text field `hwnd` does nothing at `msg`, which is not the backend's
/// own: it takes no edit now, or a dialog is over it, and what the user has
/// selected and sees there stays.
fn refuses(shared: &Win32Content, hwnd: HWND, msg: u32) -> bool {
    writes(msg) && refuses_edit(shared, hwnd) || moves_view(msg) && refuses_view(shared, hwnd)
}

/// Whether the text control `hwnd` keeps its selection and what it shows: a
/// dialog is over it, and the message is not the backend's own.
fn refuses_view(shared: &Win32Content, hwnd: HWND) -> bool {
    shared.kit.suppress.get() == 0 && !in_reach(shared, hwnd)
}

/// Whether text field `hwnd` takes no edit now that is not the backend's own
/// (those come under `suppress`): the user may not change it. What an input
/// method commits in a window an alert disabled is from before the alert; a
/// dialog has cancelled that (`set_aside.rs`).
pub(super) fn refuses_edit(shared: &Win32Content, hwnd: HWND) -> bool {
    shared.kit.suppress.get() == 0
        && (!in_reach(shared, hwnd) || !usable(hwnd) && !composes(shared, hwnd))
}

fn composes(shared: &Win32Content, hwnd: HWND) -> bool {
    shared.try_state().is_ok_and(|st| {
        let id = st.widget_ids.get(&key(hwnd));
        id.and_then(|id| st.widgets.get(&id.0))
            .is_some_and(|w| w.composing)
    })
}

/// Whether widget `id`'s input method has marked text.
fn is_composing(shared: &Win32Content, id: WidgetId) -> bool {
    shared
        .state
        .borrow()
        .widgets
        .get(&id.0)
        .is_some_and(|w| w.composing)
}

/// Whether a `WM_GETDLGCODE` query is about the Enter key: `lparam` points
/// at the message being considered (null for a plain capability query).
fn queries_enter(lparam: LPARAM) -> bool {
    let msg = lparam.0 as *const MSG;
    if msg.is_null() {
        return false;
    }
    // SAFETY: for WM_GETDLGCODE, a non-null lParam points at a live MSG.
    let msg = unsafe { &*msg };
    (msg.message == WM_KEYDOWN && msg.wParam.0 as u16 == VK_RETURN.0)
        || (msg.message == WM_CHAR && msg.wParam.0 == '\r' as usize)
}

/// What a multi-line EDIT answers to `WM_GETDLGCODE`, given its own `code`.
///
/// It wants every key (`DLGC_WANTALLKEYS`) and hands Tab back to its dialog
/// (`WM_NEXTDLGCTL`), which our windows are not, so the focus never left it.
/// It does not want Tab, then, which moves the focus as from any control (a
/// text area that types tabs takes the key before this is asked,
/// `keyboard.rs`). Nor is its text selected when Tab comes to it
/// (`DLGC_HASSETSEL`): the next key typed would replace all of it.
pub(super) fn multiline_code(code: LRESULT, lparam: LPARAM) -> LRESULT {
    let msg = lparam.0 as *const MSG;
    // SAFETY: for WM_GETDLGCODE, a non-null lParam points at a live MSG.
    let is_tab = !msg.is_null() && unsafe { (*msg).wParam.0 as u16 == VK_TAB.0 };
    let keys = if is_tab {
        DLGC_WANTTAB | DLGC_WANTALLKEYS
    } else {
        0
    };
    LRESULT(code.0 & !((keys | DLGC_HASSETSEL) as isize))
}

/// Whether any modifier key is held with the key being processed.
fn modifier_held() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .iter()
        // SAFETY: plain query of this thread's key state.
        .any(|vk| unsafe { GetKeyState(i32::from(vk.0)) } < 0)
}

/// What Enter does in an EDIT subclass.
#[derive(Clone, Copy)]
enum OnEnter {
    /// Keep the stock behaviour (a text area inserts a newline).
    Stock,
    /// Run this for plain Enter and swallow the key (with any modifier,
    /// swallow it without running anything).
    Run(fn(&Rc<Win32Content>, WidgetId)),
}

/// Win32Content body of the EDIT subclasses: `on_enter` decides Enter, and IME
/// composition is tracked for every one. Runs inside [`guarded`]; a panic
/// is charged to the control's session.
///
/// # Safety
/// Must be called from a comctl32 subclass procedure installed with
/// `dwrefdata` = a raw `Rc<Win32Content>` (released here on `WM_NCDESTROY`).
#[allow(clippy::too_many_arguments)]
unsafe fn edit_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    this: SUBCLASSPROC,
    uidsubclass: usize,
    dwrefdata: usize,
    on_enter: OnEnter,
) -> LRESULT {
    let comctl = comctl32();
    if msg == WM_NCDESTROY {
        // No session to charge a panic to: this releases our reference.
        return guarded(None, || {
            // SAFETY: uninstall ourselves and release the Rc taken at
            // install time, then let the chain see WM_NCDESTROY.
            unsafe {
                comctl.remove_window_subclass(hwnd, this, uidsubclass);
                if dwrefdata != 0 {
                    drop(Rc::from_raw(dwrefdata as *const Win32Content));
                }
                comctl.def_subclass_proc(hwnd, msg, wparam, lparam)
            }
        });
    }
    let shared = (dwrefdata != 0).then(|| {
        let ptr = dwrefdata as *const Win32Content;
        // SAFETY: dwrefdata came from Rc::into_raw at subclass install time
        // and is released only on WM_NCDESTROY above; bump the count so the
        // Rc survives anything this message does (the window may be
        // destroyed meanwhile).
        unsafe {
            Rc::increment_strong_count(ptr);
            Rc::from_raw(ptr)
        }
    });
    guarded(shared.as_deref().map(AsRef::as_ref), || {
        if shared.as_deref().is_some_and(|shared| panicked(shared)) {
            // SAFETY: standard forwarding along the subclass chain.
            return unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
        }
        let id = WidgetId(uidsubclass as u64);
        let enter = match on_enter {
            OnEnter::Run(f) => Some(f),
            OnEnter::Stock => None,
        };
        // Nothing of the app's runs until this message is done with. In the
        // middle of a change of the content's the shell is not asked for that:
        // [`left`] posts the message again and sees to it after the change. No
        // sequence is known that takes the focus from a field there and has
        // the app hear of something before that.
        let leaves = |shared: &&Rc<Win32Content>| {
            msg == WM_KILLFOCUS && super::state::held(&shared.state) != super::line::Held::Written
        };
        let _leaving = (shared.as_ref().filter(leaves)).map(|shared| shared.shell.hold());
        let result = match msg {
            // An assistive app's edit (or one still queued) in a window an
            // alert disabled, or behind a dialog.
            _ if shared.as_deref().is_some_and(|s| refuses(s, hwnd, msg)) => LRESULT(0),
            // The focus went while the state was borrowed ([`left`]).
            _ if msg == super::window::later_message() => {
                if let Some(shared) = shared.as_ref() {
                    if super::window::still_so(hwnd, wparam.0 as u32) {
                        left(shared, id, hwnd);
                    }
                }
                LRESULT(0)
            }
            // A number field with a menu of the app's shows that one, not the
            // EDIT's. Text fields keep theirs.
            WM_CONTEXTMENU
                if (shared.as_ref()).is_some_and(|s| super::context_request::in_number(s, id)) =>
            {
                let shared = shared.as_ref();
                shared
                    .and_then(|s| super::context_request::on_context_request(s, wparam, lparam))
                    .unwrap_or(LRESULT(0))
            }
            // Another program's text, or assistive technology's.
            WM_SETTEXT if shared.as_deref().is_some_and(|s| s.kit.suppress.get() == 0) => {
                if let Some(shared) = &shared {
                    // SAFETY: the message's own parameter.
                    unsafe { text_from_outside(shared, id, hwnd, lparam) };
                }
                LRESULT(1)
            }
            // An editor without a frame is as tall as its field: its one line
            // of text goes in the middle, which an EDIT cannot do, so the
            // client area is that line and the rest is painted as a margin.
            // An editor whose Fluent frame the backend draws
            // (`field_frame.rs`): the frame is its non-client area, a single
            // line is centred, and the text is padded as WinUI pads it.
            WM_NCCALCSIZE | WM_NCPAINT | WM_NCHITTEST | WM_SETFONT | WM_SIZE | WM_SETFOCUS
            | WM_KILLFOCUS | WM_ENABLE
                if super::field_frame::drawn_frame(hwnd) =>
            {
                // SAFETY: standard forwarding along the subclass chain.
                let result = unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
                match msg {
                    WM_NCCALCSIZE => {
                        // SAFETY: the message's own parameter.
                        unsafe { super::field_frame::nc_calcsize(hwnd, lparam, line_height(hwnd)) };
                        result
                    }
                    WM_NCPAINT => {
                        if let Some(shared) = &shared {
                            super::field_frame::nc_paint(shared, hwnd);
                        }
                        result
                    }
                    WM_NCHITTEST
                        if result.0 == HTNOWHERE as isize || result.0 == HTBORDER as isize =>
                    {
                        LRESULT(HTCLIENT as isize)
                    }
                    WM_SETFONT => {
                        // SAFETY: the message's own parameters.
                        let result = unsafe { centre_line(hwnd, msg, lparam, result) };
                        super::field_frame::apply_padding(hwnd);
                        result
                    }
                    WM_SIZE => {
                        super::field_frame::apply_padding(hwnd);
                        result
                    }
                    WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE => {
                        super::field_frame::redraw(hwnd);
                        result
                    }
                    _ => result,
                }
            }
            WM_NCCALCSIZE | WM_NCPAINT | WM_NCHITTEST | WM_SETFONT if centres_its_line(hwnd) => {
                // SAFETY: standard forwarding along the subclass chain.
                let result = unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
                // SAFETY: these messages' own parameters.
                unsafe { centre_line(hwnd, msg, lparam, result) }
            }
            // An empty field's placeholder in the palette's placeholder
            // colour, which the cue banner cannot take (R5-W19,
            // `placeholder.rs`).
            WM_PAINT | WM_PRINTCLIENT => {
                let color = shared.as_deref().and_then(|s| {
                    let st = s.try_state().ok()?;
                    let w = st.widgets.get(&id.0)?;
                    let palette = st.shell.palette(w.window);
                    // SAFETY: a plain query on a live window.
                    let enabled = unsafe {
                        windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(hwnd)
                    }
                    .as_bool();
                    Some(super::placeholder::color_for(palette, enabled))
                });
                color
                    .and_then(|c| super::placeholder::paint(hwnd, msg, wparam, c))
                    // SAFETY: standard forwarding along the subclass chain.
                    .unwrap_or_else(|| unsafe {
                        comctl.def_subclass_proc(hwnd, msg, wparam, lparam)
                    })
            }
            // Without WS_VSCROLL an EDIT's own wheel handling is not to be
            // relied on: scroll it by the user's lines per notch (a screen
            // for "one screen at a time"), keeping the remainder of small
            // (touchpad) deltas. Classic bars scroll the same way.
            WM_MOUSEWHEEL if is_multiline(hwnd) => {
                wheel_lines(hwnd, wparam);
                LRESULT(0)
            }
            WM_GETDLGCODE if is_multiline(hwnd) => {
                // SAFETY: standard forwarding along the subclass chain.
                let code = unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
                multiline_code(code, lparam)
            }
            WM_GETDLGCODE if enter.is_some() => {
                // SAFETY: standard forwarding along the subclass chain.
                let code = unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
                if queries_enter(lparam) {
                    LRESULT(code.0 | DLGC_WANTMESSAGE as isize)
                } else {
                    code
                }
            }
            WM_KEYDOWN
                if wparam.0 as u16 == VK_RETURN.0
                    && shared.as_deref().is_some_and(|s| is_composing(s, id)) =>
            {
                // The input method has every key while text is marked
                // (Return accepts a candidate there): no submit.
                // SAFETY: standard forwarding along the subclass chain.
                unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) }
            }
            WM_KEYDOWN if wparam.0 as u16 == VK_RETURN.0 && enter.is_some() => {
                if let (Some(shared), Some(f)) = (&shared, enter) {
                    if !modifier_held() {
                        f(shared, id);
                    }
                }
                LRESULT(0)
            }
            // Swallow the matching WM_CHAR so the edit doesn't beep on Enter.
            WM_CHAR if wparam.0 == '\r' as usize && enter.is_some() => LRESULT(0),
            WM_IME_STARTCOMPOSITION => {
                if let Some(shared) = &shared {
                    set_composing(shared, id, true);
                }
                // SAFETY: standard forwarding along the subclass chain.
                unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) }
            }
            WM_IME_COMPOSITION => {
                let flags = lparam.0 as u32;
                let result = flags & GCS_RESULTSTR.0 != 0;
                let cleared = !result && flags & GCS_COMPSTR.0 == 0;
                if let Some(shared) = &shared {
                    if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                        w.ime_result |= result;
                        w.ime_ending |= result || cleared;
                    }
                }
                // SAFETY: standard forwarding along the subclass chain.
                unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) }
            }
            WM_IME_ENDCOMPOSITION => {
                // The EDIT finishes the composition first (a commit's
                // result string is in the control afterwards).
                // SAFETY: standard forwarding along the subclass chain.
                let result = unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
                if let Some(shared) = &shared {
                    end_composition(shared, id, hwnd);
                }
                result
            }
            // SAFETY: standard forwarding along the subclass chain.
            _ => unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) },
        };
        if let (WM_KILLFOCUS, Some(shared)) = (msg, &shared) {
            left(shared, id, hwnd);
        }
        if let Some(shared) = &shared {
            text_area_moved(shared, id, hwnd, msg, wparam);
        }
        result
    })
}

/// A multi-line editor has no `WS_VSCROLL` (its scroll bar is the drawn
/// overlay one, `overlay_scroll.rs`): after anything that can change its
/// text, size or first visible line, the indicator follows.
fn text_area_moved(shared: &Rc<Win32Content>, id: WidgetId, edit: HWND, msg: u32, wparam: WPARAM) {
    use windows::Win32::UI::Controls::EM_SCROLLCARET;
    let moves = matches!(
        msg,
        WM_KEYDOWN
            | WM_CHAR
            | WM_SETTEXT
            | EM_REPLACESEL
            | WM_PASTE
            | WM_CUT
            | WM_CLEAR
            | WM_UNDO
            | EM_UNDO
            | WM_SIZE
            | WM_SETFONT
            | WM_MOUSEWHEEL
            | WM_VSCROLL
            | EM_LINESCROLL
            | EM_SCROLL
            | EM_SCROLLCARET
            | EM_SETSEL
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
    ) || (msg == WM_MOUSEMOVE && wparam.0 & 0x0001 != 0/* MK_LBUTTON */);
    // With the state borrowed the message was refused, or the backend's own.
    if moves && is_multiline(edit) && shared.try_state().is_ok() {
        super::overlay_scroll::update(shared, id);
    }
}

/// Whether `edit` is a multi-line editor (a text area).
fn is_multiline(edit: HWND) -> bool {
    // SAFETY: a plain query on a live window.
    unsafe { GetWindowLongPtrW(edit, GWL_STYLE) & ES_MULTILINE as isize != 0 }
}

/// The wheel delta not yet scrolled, as a window property of the editor.
const WHEEL_REST: windows::core::PCWSTR = windows::core::w!("AluminiumWheelRest");

/// Scroll multi-line `edit` for a `WM_MOUSEWHEEL` with `wparam`.
fn wheel_lines(edit: HWND, wparam: WPARAM) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::UI::WindowsAndMessaging::{GetPropW, SetPropW, WHEEL_DELTA};
    let delta = (wparam.0 >> 16) as u16 as i16 as i32;
    let mut client = RECT::default();
    // SAFETY: a plain query; client is valid for writes.
    let _ = unsafe { GetClientRect(edit, &mut client) };
    let visible = (client.bottom - client.top) / line_height(edit).unwrap_or(16).max(1);
    let per_notch = lines_per_notch(super::widget_procs::wheel_scroll_lines(), visible);
    // SAFETY: plain properties of a live window, removed with it by the
    // system; plain messages.
    unsafe {
        let total = GetPropW(edit, WHEEL_REST).0 as isize as i32 + delta * per_notch;
        let lines = total / WHEEL_DELTA as i32;
        let rest = total - lines * WHEEL_DELTA as i32;
        let _ = SetPropW(edit, WHEEL_REST, Some(HANDLE(rest as isize as *mut _)));
        if lines != 0 {
            SendMessageW(
                edit,
                EM_LINESCROLL,
                Some(WPARAM(0)),
                Some(LPARAM(-lines as isize)),
            );
        }
    }
}

/// Lines a text area scrolls per wheel notch: the user's setting, or for
/// "one screen at a time" (`u32::MAX`) the lines in view less one, so a
/// line of context stays, as a page key does.
fn lines_per_notch(setting: u32, visible: i32) -> i32 {
    match setting {
        u32::MAX => (visible - 1).max(1),
        n => n.min(100) as i32,
    }
}

/// Whether `edit` is a single-line editor without a frame.
fn centres_its_line(edit: HWND) -> bool {
    // SAFETY: a plain query on a live window.
    let style = unsafe { GetWindowLongPtrW(edit, GWL_STYLE) };
    style & ES_MULTILINE as isize == 0 && super::widget_procs::frameless(edit)
}

/// The height of a line of `edit`'s text, pixels.
pub(super) fn line_height(edit: HWND) -> Option<i32> {
    // SAFETY: the DC is released and its font restored; tm is valid for
    // writes.
    unsafe {
        let font = SendMessageW(edit, WM_GETFONT, None, None).0;
        let hdc = GetDC(Some(edit));
        let old = (font != 0).then(|| SelectObject(hdc, HGDIOBJ(font as *mut _)));
        let mut tm = TEXTMETRICW::default();
        let ok = GetTextMetricsW(hdc, &mut tm).as_bool();
        if let Some(old) = old {
            SelectObject(hdc, old);
        }
        ReleaseDC(Some(edit), hdc);
        ok.then_some(tm.tmHeight)
    }
}

/// What `msg` does for an editor that centres its line, after the EDIT
/// handled it with `result`.
///
/// # Safety
/// `lparam` must be `msg`'s own.
unsafe fn centre_line(hwnd: HWND, msg: u32, lparam: LPARAM, result: LRESULT) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => {
            // Either form of the message starts with the proposed client
            // rectangle.
            // SAFETY: lparam points at it for the duration of the message.
            let rect = unsafe { &mut *(lparam.0 as *mut RECT) };
            let height = rect.bottom - rect.top;
            if let Some(line) = line_height(hwnd).filter(|line| *line < height) {
                rect.top += (height - line) / 2;
                rect.bottom = rect.top + line;
            }
            result
        }
        WM_NCPAINT => {
            // SAFETY: the DC is released; the brush is the parent's (or the
            // system's), used only here.
            unsafe {
                let (mut window, mut client) = (RECT::default(), RECT::default());
                let _ = GetWindowRect(hwnd, &mut window);
                let _ = GetClientRect(hwnd, &mut client);
                let mut top = POINT::default();
                let _ = ClientToScreen(hwnd, &mut top);
                let hdc = GetWindowDC(Some(hwnd));
                let ask = if IsWindowEnabled(hwnd).as_bool() {
                    WM_CTLCOLOREDIT
                } else {
                    WM_CTLCOLORSTATIC
                };
                let answer = SendMessageW(
                    GetParent(hwnd).unwrap_or_default(),
                    ask,
                    Some(WPARAM(hdc.0 as usize)),
                    Some(LPARAM(hwnd.0 as isize)),
                );
                let brush = if answer.0 != 0 {
                    HBRUSH(answer.0 as *mut _)
                } else {
                    GetSysColorBrush(COLOR_WINDOW)
                };
                let (width, height) = (window.right - window.left, window.bottom - window.top);
                let above = top.y - window.top;
                for (from, to) in [(0, above), (above + client.bottom, height)] {
                    let band = RECT {
                        left: 0,
                        top: from,
                        right: width,
                        bottom: to,
                    };
                    FillRect(hdc, &band, brush);
                }
                ReleaseDC(Some(hwnd), hdc);
            }
            result
        }
        // The margins are the editor too: a click there places the caret.
        WM_NCHITTEST if result.0 == HTNOWHERE as isize || result.0 == HTBORDER as isize => {
            LRESULT(HTCLIENT as isize)
        }
        WM_SETFONT => {
            // SAFETY: a live window; only its client area is worked out
            // again.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            result
        }
        _ => result,
    }
}

/// Record that widget `id`'s input method started (or stopped) composing.
fn set_composing(shared: &Win32Content, id: WidgetId, composing: bool) {
    if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
        w.composing = composing;
        w.ime_result = false;
        w.ime_ending = false;
    }
}

/// The composition ended: discard any held `Text` and report the text
/// after the end, with `discarded_text` if a write was held, and
/// `cancelled` if the input method delivered no result string (the core
/// then applies the held write; after a commit the user's text wins).
fn end_composition(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND) {
    let (held, kind, committed) = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.widgets.get_mut(&id.0) else {
            return;
        };
        let was = std::mem::replace(&mut w.composing, false);
        let committed = std::mem::replace(&mut w.ime_result, false);
        if !was {
            return;
        }
        (w.held_text.take(), w.kind, committed)
    };
    let mut text = get_window_text(hwnd);
    if kind == WidgetKind::TextArea {
        text = text.replace("\r\n", "\n");
    }
    // An input method may be in the middle of a call of its own.
    shared.shell.emit(Event::TextEdited(
        TextEdit::new(id, text)
            .discarded_text(held.is_some())
            .cancelled(!committed),
    ));
}

/// A text for widget `id`'s field that is not the backend's own (`outside_text.rs`).
///
/// # Safety
/// `lparam` must be the `WM_SETTEXT`'s own.
unsafe fn text_from_outside(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND, lparam: LPARAM) {
    let composing = is_composing(shared, id);
    let set = |on: bool| {
        if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
            (w.composing, w.ime_result) = (on, on);
        }
    };
    if composing {
        // Its own end reports nothing: the text is not the last one yet.
        set(false);
    }
    // SAFETY: the caller's word.
    unsafe { super::outside_text::write(&shared.kit, hwnd, lparam, is_multiline(hwnd), composing) };
    if composing {
        // It ended with this text, which the user chose.
        set(true);
        end_composition(shared, id, hwnd);
    }
    commit_number_edit(shared, id);
}

/// The field lost the focus, and Windows has told everyone. A composition is
/// over with that, whether or not the input method told this field (it may
/// tell the window that has the focus now), or the app's writes would wait for
/// its end for good. A number field that was composing commits now, when it has
/// the whole text (`EN_KILLFOCUS` waited, `procs.rs`); one that has committed
/// has no edit left. The app hears of both after the message.
fn left(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND) {
    if shared.try_state_mut().is_err() {
        super::window::later(hwnd, WM_KILLFOCUS);
        return;
    }
    end_composition(shared, id, hwnd);
    commit_number_edit(shared, id);
}

fn submit(shared: &Rc<Win32Content>, id: WidgetId) {
    shared.shell.deliver_now(Event::Submitted { id });
}

/// Subclass on `TextInput` and `SecureInput` EDITs: Enter emits
/// `Submitted`. `uidsubclass` is the widget id; `dwrefdata` is a raw
/// `Rc<Win32Content>` released on WM_NCDESTROY.
pub(super) unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    // SAFETY: installed by create_widget with the documented refdata.
    unsafe {
        edit_subclass(
            hwnd,
            msg,
            wparam,
            lparam,
            Some(edit_proc),
            uidsubclass,
            dwrefdata,
            OnEnter::Run(submit),
        )
    }
}

/// Subclass on a NumberInput's EDIT half: Enter commits the typed value
/// (focus loss commits via EN_KILLFOCUS in `control_message`, or [`left`]
/// while the input method composes). Same
/// `uidsubclass`/`dwrefdata` protocol as [`edit_proc`].
pub(super) unsafe extern "system" fn number_edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    // SAFETY: installed by create_widget with the documented refdata.
    unsafe {
        edit_subclass(
            hwnd,
            msg,
            wparam,
            lparam,
            Some(number_edit_proc),
            uidsubclass,
            dwrefdata,
            OnEnter::Run(commit_number_edit),
        )
    }
}

/// Subclass on a `TextArea`'s EDIT: IME composition only (Enter keeps the
/// stock behaviour and inserts a newline). Same `uidsubclass`/`dwrefdata`
/// protocol as [`edit_proc`].
pub(super) unsafe extern "system" fn text_area_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    // SAFETY: installed by create_widget with the documented refdata.
    unsafe {
        edit_subclass(
            hwnd,
            msg,
            wparam,
            lparam,
            Some(text_area_proc),
            uidsubclass,
            dwrefdata,
            OnEnter::Stock,
        )
    }
}

#[cfg(test)]
mod wheel_tests {
    use super::lines_per_notch;

    /// "One screen at a time" scrolls a screen, not three lines.
    #[test]
    fn a_page_setting_scrolls_a_screen_of_lines() {
        assert_eq!(lines_per_notch(u32::MAX, 12), 11);
        assert_eq!(lines_per_notch(u32::MAX, 1), 1);
        assert_eq!(lines_per_notch(3, 12), 3);
        assert_eq!(lines_per_notch(500, 12), 100);
    }
}
