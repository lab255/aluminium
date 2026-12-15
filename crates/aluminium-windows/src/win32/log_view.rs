//! `WidgetKind::LogView`: a read-only, monospaced, scrolling `EDIT` that
//! only grows (contract: "Log views").
//!
//! * **The control.** A multi-line `EDIT` with `ES_READONLY` and a
//!   vertical scroll bar. It word-wraps long lines by default; with
//!   `Wrap(false)` it has no word wrap (`ES_AUTOHSCROLL`) and a horizontal
//!   scroll bar (`WS_HSCROLL`), so a log line is one line on screen and
//!   long lines scroll sideways. An `EDIT` decides wrapping when it is
//!   created, so the `Wrap` in `Create`'s props decides it, and a later
//!   `Wrap` is ignored (contract: "Log views"). Its text limit is lifted
//!   (`EM_SETLIMITTEXT(0)`). The face is Cascadia Mono where installed
//!   (Windows 11), else Consolas. It is a tab stop, so a keyboard user
//!   can reach, scroll and copy it, and it paints the edit background
//!   (`ctl_color`), not the window's.
//! * **Appending.** `AppendText` inserts only the new text at the end
//!   (`EM_SETSEL` there, `EM_REPLACESEL`), with the protocol's LF turned
//!   into the control's CRLF; text already shown is never sent again.
//!   The line cap then removes the oldest lines with one more
//!   `EM_REPLACESEL` over their range. Lines are counted as the core
//!   counts them (`split_inclusive('\n')`: a final partial line is a
//!   line, and the next append completes it), from a per-line length
//!   table kept here, so trimming needs no scan of the control's text.
//!   Redraw is off while the control changes.
//! * **Following the tail.** With `FollowTail(true)` (the default) the
//!   view scrolls to the end after each append, unless the user has
//!   scrolled away from it. Only the user's own scrolling (wheel, scroll
//!   bar, keys, a selection drag) decides that: after each such message
//!   the view follows again if it is back at the end. A log that already
//!   holds text when it is built (`Prop::Text`) starts at its end.
//! * **The reader's place.** When the view is not following, appending
//!   restores the scroll position the insertion moved, and trimming
//!   scrolls up by what it removed, so the line being read stays put.
//!   The selection is kept, shifted by what trimming removed.

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use aluminium_core::protocol::WidgetId;

use super::comctl::comctl32;
use super::procs::{guarded, panicked};
use super::state::Shared;
use super::util::wide;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetSysColor, GetSysColorBrush, InvalidateRect, SetBkColor, SetTextColor,
    COLOR_WINDOW, COLOR_WINDOWTEXT, HBRUSH, HDC, HFONT,
};
use windows::Win32::UI::Controls::{
    EM_GETFIRSTVISIBLELINE, EM_GETSEL, EM_LINEFROMCHAR, EM_LINEINDEX, EM_LINESCROLL, EM_REPLACESEL,
    EM_SETLIMITTEXT, EM_SETSEL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetScrollInfo, SendMessageW, SB_VERT, SCROLLINFO, SIF_PAGE, SIF_POS, SIF_RANGE, WM_CHAR,
    WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_SETFONT, WM_SETREDRAW,
    WM_SETTEXT, WM_VSCROLL,
};

/// Every log view of one session, by widget id.
#[derive(Default)]
pub(super) struct Logs {
    map: HashMap<u64, LogData>,
}

/// What appending has cost a log view, for the test driver: proof that
/// only new text crosses into the control.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct LogStats {
    /// `AppendText` mutations applied.
    pub appends: usize,
    /// UTF-16 units inserted by appends (CRLF counted as two).
    pub inserted_units: usize,
    /// UTF-16 units removed by the line cap.
    pub removed_units: usize,
    /// Times text the log showed was replaced wholesale (`Prop::Text`
    /// over a non-empty log; the text a log opens with is not counted).
    pub replacements: usize,
}

struct LogData {
    hwnd: HWND,
    max_lines: u32,
    follow_tail: bool,
    /// The user has not scrolled away from the end.
    following: bool,
    /// Each line's length in the control's units, CRLF included.
    lines: VecDeque<usize>,
    /// The last line has no line break yet.
    partial: bool,
    /// Sum of `lines`: the control's text length.
    total: usize,
    stats: LogStats,
    /// The monospaced font the control draws with (owned), and the size
    /// and DPI it was made for.
    font: HFONT,
    font_key: (u32, u32),
    /// Its creation's props are still being applied.
    building: bool,
}

impl Drop for LogData {
    fn drop(&mut self) {
        if !self.font.0.is_null() {
            // SAFETY: owned font; the control using it is gone or about to
            // be (it never draws with a deleted font: `destroyed` runs
            // after its WM_NCDESTROY).
            unsafe {
                let _ = DeleteObject(self.font.into());
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Line model
// ---------------------------------------------------------------------------

/// The protocol's text in the control's convention: CR LF line breaks.
/// A CR LF in the input stays one break.
fn to_control(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// Add `text` (control convention) to the line table.
fn push_lines(lines: &mut VecDeque<usize>, partial: &mut bool, text: &str) {
    for segment in text.split_inclusive('\n') {
        let units = segment.encode_utf16().count();
        match lines.back_mut() {
            Some(last) if *partial => *last += units,
            _ => lines.push_back(units),
        }
        *partial = !segment.ends_with('\n');
    }
}

/// How many leading lines, and how many units, the cap removes.
fn excess(lines: &VecDeque<usize>, max: u32) -> (usize, usize) {
    let max = max as usize;
    if max == 0 || lines.len() <= max {
        return (0, 0);
    }
    let drop = lines.len() - max;
    (drop, lines.iter().take(drop).sum())
}

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------

/// Whether a log view created with `props` wraps long lines (the core's
/// default, unless `Wrap(false)` is among them).
pub(super) fn wraps(props: &[aluminium_core::protocol::Prop]) -> bool {
    !props
        .iter()
        .any(|p| matches!(p, aluminium_core::protocol::Prop::Wrap(false)))
}

/// The window style of a log view's `EDIT`: a multi-line `EDIT` without
/// `ES_AUTOHSCROLL` word-wraps, and one with it (and `WS_HSCROLL`)
/// scrolls sideways instead.
pub(super) fn style(wrap: bool) -> windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE {
    use windows::Win32::UI::WindowsAndMessaging::{
        ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, WINDOW_STYLE, WS_BORDER,
        WS_CHILD, WS_HSCROLL, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
    };
    let base = WS_CHILD
        | WS_VISIBLE
        | WS_TABSTOP
        | WS_BORDER
        | WS_VSCROLL
        | WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32);
    if wrap {
        base
    } else {
        base | WS_HSCROLL | WINDOW_STYLE(ES_AUTOHSCROLL as u32)
    }
}

/// A log view's `EDIT` was created: lift its text limit, track the user's
/// scrolling, and start an empty line table.
pub(super) fn created(shared: &Rc<Shared>, id: WidgetId, hwnd: HWND) {
    // SAFETY: hwnd is a live EDIT; 0 lifts the limit (to the maximum).
    unsafe {
        SendMessageW(hwnd, EM_SETLIMITTEXT, Some(WPARAM(0)), Some(LPARAM(0)));
    }
    let raw = Rc::into_raw(shared.clone());
    // SAFETY: the procedure is 'static; `raw` stays valid until the
    // subclass releases it in WM_NCDESTROY.
    let installed = unsafe {
        comctl32().set_window_subclass(hwnd, Some(log_proc), id.0 as usize, raw as usize)
    };
    if !installed {
        // Following still works; the user's scrolling just never stops it.
        // SAFETY: `raw` came from Rc::into_raw above and was not handed
        // to the subclass.
        unsafe { drop(Rc::from_raw(raw)) };
    }
    shared.appliance.logs.borrow_mut().map.insert(
        id.0,
        LogData {
            hwnd,
            max_lines: 0,
            follow_tail: true,
            following: true,
            lines: VecDeque::new(),
            partial: false,
            total: 0,
            stats: LogStats::default(),
            font: HFONT::default(),
            font_key: (0, 0),
            building: true,
        },
    );
}

/// The creation's props are all applied: a log that holds text opens at
/// its end if it follows the tail. (The core sends `Text` before
/// `FollowTail`, so scrolling earlier would ignore `follow_tail(false)`.)
pub(super) fn props_applied(shared: &Shared, id: WidgetId) {
    let mut logs = shared.appliance.logs.borrow_mut();
    if let Some(log) = logs.map.get_mut(&id.0) {
        log.building = false;
        if log.follow_tail && log.following {
            scroll_to_end(log.hwnd);
        }
    }
}

/// The widget was destroyed.
pub(super) fn destroyed(shared: &Shared, id: WidgetId) {
    shared.appliance.logs.borrow_mut().map.remove(&id.0);
}

/// Whether `hwnd` is a log view's control.
pub(super) fn is_log(shared: &Shared, hwnd: HWND) -> bool {
    shared
        .appliance
        .logs
        .try_borrow()
        .is_ok_and(|logs| logs.map.values().any(|l| l.hwnd == hwnd))
}

/// The face a log draws in: Cascadia Mono where installed, else Consolas.
fn mono_face() -> [u16; 32] {
    let cascadia = super::text::face_buffer("Cascadia Mono");
    if super::text::face_installed(&cascadia) {
        cascadia
    } else {
        super::text::face_buffer("Consolas")
    }
}

/// Give log view `id` its monospaced font at `size` points and `dpi`
/// (the widget's `FontSize`, and its window's DPI).
pub(super) fn apply_font(shared: &Shared, id: WidgetId, size: f32, dpi: u32) {
    let mut logs = shared.appliance.logs.borrow_mut();
    let Some(log) = logs.map.get_mut(&id.0) else {
        return;
    };
    let wanted = (size.to_bits(), dpi);
    if log.font.0.is_null() || log.font_key != wanted {
        let font = super::text::create_font(&mono_face(), size, 400, dpi);
        if font.0.is_null() {
            return;
        }
        let old = std::mem::replace(&mut log.font, font);
        log.font_key = wanted;
        // SAFETY: hwnd is live; the new font outlives its use, and the old
        // one is no longer selected once WM_SETFONT returns.
        unsafe {
            SendMessageW(
                log.hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
            if !old.0.is_null() {
                let _ = DeleteObject(old.into());
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Props and appends
// ---------------------------------------------------------------------------

pub(super) fn set_max_lines(shared: &Shared, id: WidgetId, max: u32) {
    let mut logs = shared.appliance.logs.borrow_mut();
    if let Some(log) = logs.map.get_mut(&id.0) {
        log.max_lines = max;
        let (drop, units) = excess(&log.lines, max);
        if drop > 0 {
            edit(log, None, drop, units);
        }
    }
}

/// `Prop::Wrap`: decided by `Create`'s props (see `wraps`). An `EDIT`
/// cannot change its wrapping once it exists, so a later, different value
/// is ignored (contract: "Log views").
pub(super) fn set_wrap(_wrap: bool) {}

pub(super) fn set_follow_tail(shared: &Shared, id: WidgetId, follow: bool) {
    let mut logs = shared.appliance.logs.borrow_mut();
    if let Some(log) = logs.map.get_mut(&id.0) {
        log.follow_tail = follow;
        if follow && log.following && !log.building {
            scroll_to_end(log.hwnd);
        }
    }
}

/// `Prop::Text`: replace everything (the text appended before the view
/// was built, or a reset), then apply the cap.
pub(super) fn set_text(shared: &Shared, id: WidgetId, text: &str) {
    let mut logs = shared.appliance.logs.borrow_mut();
    let Some(log) = logs.map.get_mut(&id.0) else {
        return;
    };
    let mut converted = to_control(text);
    let mut lines = VecDeque::new();
    let mut partial = false;
    push_lines(&mut lines, &mut partial, &converted);
    let (drop, units) = excess(&lines, log.max_lines);
    if drop > 0 {
        lines.drain(..drop);
        // `units` counts UTF-16 units; cut the same span in bytes.
        let cut = utf16_to_byte_offset(&converted, units);
        converted.drain(..cut);
    }
    if log.total > 0 || log.partial {
        log.stats.replacements += 1;
    }
    log.total = lines.iter().sum();
    log.lines = lines;
    log.partial = partial;
    let text_w = wide(&converted);
    // SAFETY: hwnd is live; the buffer outlives the call.
    unsafe {
        SendMessageW(
            log.hwnd,
            WM_SETTEXT,
            None,
            Some(LPARAM(text_w.as_ptr() as isize)),
        );
    }
    // A reset log shows its end if it follows (a prefilled one waits for
    // the rest of its props: `props_applied`).
    if log.follow_tail && log.following && !log.building {
        scroll_to_end(log.hwnd);
    }
}

/// `AppendText`: insert `text` at the end, then apply the cap.
pub(super) fn append(shared: &Shared, id: WidgetId, text: &str) {
    if text.is_empty() {
        return;
    }
    let mut logs = shared.appliance.logs.borrow_mut();
    let Some(log) = logs.map.get_mut(&id.0) else {
        return;
    };
    let converted = to_control(text);
    push_lines(&mut log.lines, &mut log.partial, &converted);
    let (drop, units) = excess(&log.lines, log.max_lines);
    log.stats.appends += 1;
    edit(log, Some(&converted), drop, units);
}

fn utf16_to_byte_offset(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (byte, ch) in text.char_indices() {
        if seen >= units {
            return byte;
        }
        seen += ch.len_utf16();
    }
    text.len()
}

/// Insert `insert` at the end (if any), then remove the first `drop`
/// lines (`units` long), keeping the reader's place and selection.
fn edit(log: &mut LogData, insert: Option<&str>, drop: usize, units: usize) {
    let hwnd = log.hwnd;
    let follow = log.follow_tail && log.following;
    // SAFETY (whole block): plain EDIT messages to a live control on this
    // thread; buffers outlive the calls.
    unsafe {
        let send = |msg: u32, w: usize, l: isize| {
            SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))).0
        };
        let mut sel_start = 0u32;
        let mut sel_end = 0u32;
        SendMessageW(
            hwnd,
            EM_GETSEL,
            Some(WPARAM(&mut sel_start as *mut u32 as usize)),
            Some(LPARAM(&mut sel_end as *mut u32 as isize)),
        );
        let first_line = send(EM_GETFIRSTVISIBLELINE, 0, 0).max(0) as usize;
        // The character at the top of the view, which must stay there.
        let top_char = send(EM_LINEINDEX, first_line, 0).max(0) as usize;
        send(WM_SETREDRAW, 0, 0);
        if let Some(text) = insert {
            let at = log.total;
            let text_w = wide(text);
            send(EM_SETSEL, at, at as isize);
            send(EM_REPLACESEL, 0, text_w.as_ptr() as isize);
            let inserted = text_w.len() - 1;
            log.total += inserted;
            log.stats.inserted_units += inserted;
        }
        if drop > 0 {
            let empty = [0u16];
            send(EM_SETSEL, 0, units as isize);
            send(EM_REPLACESEL, 0, empty.as_ptr() as isize);
            log.lines.drain(..drop);
            log.total -= units;
            log.stats.removed_units += units;
        }
        let shift = |pos: u32| (pos as usize).saturating_sub(units);
        send(EM_SETSEL, shift(sel_start), shift(sel_end) as isize);
        if follow {
            scroll_to_end(hwnd);
        } else {
            // Back to the line that was at the top, less what was removed.
            let target_char = top_char.saturating_sub(units);
            let target = send(EM_LINEFROMCHAR, target_char, 0).max(0);
            let now = send(EM_GETFIRSTVISIBLELINE, 0, 0).max(0);
            if target != now {
                send(EM_LINESCROLL, 0, target - now);
            }
        }
        send(WM_SETREDRAW, 1, 0);
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

/// Scroll the control to its last line, leaving the selection alone.
fn scroll_to_end(hwnd: HWND) {
    // SAFETY: plain EDIT messages to a live control.
    unsafe {
        let count = SendMessageW(
            hwnd,
            windows::Win32::UI::Controls::EM_GETLINECOUNT,
            None,
            None,
        )
        .0;
        SendMessageW(hwnd, EM_LINESCROLL, Some(WPARAM(0)), Some(LPARAM(count)));
    }
}

/// Whether the control shows its last line.
fn at_end(hwnd: HWND) -> bool {
    let mut info = SCROLLINFO {
        cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
        fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
        ..Default::default()
    };
    // SAFETY: info is valid for writes with cbSize set.
    if unsafe { GetScrollInfo(hwnd, SB_VERT, &mut info) }.is_err() {
        return true; // no scroll bar: everything is in view
    }
    let page = info.nPage.max(1) as i32;
    info.nPos + page > info.nMax
}

/// The user scrolled (or may have): follow again exactly when the view
/// is back at the end.
fn user_scrolled(shared: &Shared, id: WidgetId) {
    let Ok(mut logs) = shared.appliance.logs.try_borrow_mut() else {
        return;
    };
    if let Some(log) = logs.map.get_mut(&id.0) {
        log.following = at_end(log.hwnd);
    }
}

/// The log control's `WM_CTLCOLORSTATIC` (a read-only `EDIT` asks for
/// that, not `WM_CTLCOLOREDIT`): the edit background, so a log reads as
/// a text field. Dark windows get the dark control colours.
pub(super) fn ctl_color(hdc: HDC, dark: Option<(HBRUSH, u32, u32)>) -> LRESULT {
    // SAFETY: hdc is the control's paint DC for this message; the brushes
    // are system brushes or the session's own.
    unsafe {
        match dark {
            Some((brush, text, back)) => {
                SetTextColor(hdc, windows::Win32::Foundation::COLORREF(text));
                SetBkColor(hdc, windows::Win32::Foundation::COLORREF(back));
                LRESULT(brush.0 as isize)
            }
            None => {
                SetTextColor(
                    hdc,
                    windows::Win32::Foundation::COLORREF(GetSysColor(COLOR_WINDOWTEXT)),
                );
                SetBkColor(
                    hdc,
                    windows::Win32::Foundation::COLORREF(GetSysColor(COLOR_WINDOW)),
                );
                LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize)
            }
        }
    }
}

/// The log control's subclass: after each message the user scrolls with,
/// decide whether the view still follows the tail.
unsafe extern "system" fn log_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uidsubclass: usize,
    dwrefdata: usize,
) -> LRESULT {
    let comctl = comctl32();
    if msg == WM_NCDESTROY {
        return guarded(None, || {
            // SAFETY: uninstall ourselves and release the Rc taken at
            // install time, then let the chain see WM_NCDESTROY.
            unsafe {
                comctl.remove_window_subclass(hwnd, Some(log_proc), uidsubclass);
                if dwrefdata != 0 {
                    drop(Rc::from_raw(dwrefdata as *const Shared));
                }
                comctl.def_subclass_proc(hwnd, msg, wparam, lparam)
            }
        });
    }
    // SAFETY: dwrefdata came from Rc::into_raw at install time and is
    // released only on WM_NCDESTROY; bump the count for this message.
    let shared = unsafe {
        let ptr = dwrefdata as *const Shared;
        Rc::increment_strong_count(ptr);
        Rc::from_raw(ptr)
    };
    guarded(Some(&shared), || {
        // SAFETY: standard forwarding along the subclass chain.
        let result = unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
        if panicked(&shared) {
            return result;
        }
        let user_scroll = match msg {
            WM_VSCROLL | WM_MOUSEWHEEL | WM_KEYDOWN | WM_CHAR | WM_LBUTTONUP => true,
            // A selection drag past the edge scrolls.
            WM_MOUSEMOVE => wparam.0 & 0x0001 != 0, // MK_LBUTTON
            _ => false,
        };
        if user_scroll {
            user_scrolled(&shared, WidgetId(uidsubclass as u64));
        }
        result
    })
}

// ---------------------------------------------------------------------------
// Test driver readbacks
// ---------------------------------------------------------------------------

/// The control's text, with the protocol's LF line breaks.
pub(super) fn text(shared: &Shared, id: WidgetId) -> Option<String> {
    let hwnd = shared.appliance.logs.borrow().map.get(&id.0)?.hwnd;
    Some(super::widgets::get_window_text(hwnd).replace("\r\n", "\n"))
}

pub(super) fn stats(shared: &Shared, id: WidgetId) -> Option<LogStats> {
    Some(shared.appliance.logs.borrow().map.get(&id.0)?.stats)
}

pub(super) fn hwnd(shared: &Shared, id: WidgetId) -> Option<HWND> {
    Some(shared.appliance.logs.borrow().map.get(&id.0)?.hwnd)
}

/// Whether the control shows its last line, read from its scroll bar.
pub(super) fn shows_end(shared: &Shared, id: WidgetId) -> Option<bool> {
    hwnd(shared, id).map(at_end)
}

/// The text of the line at the top of the view.
pub(super) fn top_line(shared: &Shared, id: WidgetId) -> Option<String> {
    let hwnd = hwnd(shared, id)?;
    // SAFETY: plain EDIT queries on a live control.
    let first = unsafe { SendMessageW(hwnd, EM_GETFIRSTVISIBLELINE, None, None) }
        .0
        .max(0) as usize;
    let text = super::widgets::get_window_text(hwnd);
    text.split("\r\n").nth(first).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(texts: &[&str]) -> (VecDeque<usize>, bool) {
        let mut lines = VecDeque::new();
        let mut partial = false;
        for t in texts {
            push_lines(&mut lines, &mut partial, &to_control(t));
        }
        (lines, partial)
    }

    #[test]
    fn lines_are_counted_as_the_core_counts_them() {
        // "a\nb\n" is two lines; a final partial line is a line.
        assert_eq!(model(&["a\nb\n"]).0.len(), 2);
        assert_eq!(model(&["a\nb"]).0.len(), 2);
        // The next append completes a partial line.
        let (lines, partial) = model(&["a\nb", "c\nd\n"]);
        assert_eq!(lines, VecDeque::from([3, 4, 3]));
        assert!(!partial);
    }

    #[test]
    fn the_cap_removes_whole_leading_lines() {
        let (lines, _) = model(&["one\ntwo\nthree\n"]);
        // CRLF counts two units: "one\r\n" is 5.
        assert_eq!(excess(&lines, 2), (1, 5));
        assert_eq!(excess(&lines, 3), (0, 0));
        assert_eq!(excess(&lines, 0), (0, 0));
    }

    #[test]
    fn crlf_input_stays_one_break() {
        assert_eq!(to_control("a\r\nb\n"), "a\r\nb\r\n");
    }

    #[test]
    fn utf16_offsets_map_to_byte_offsets() {
        let text = "é\r\n😀\r\n";
        // é is 1 unit, 😀 is 2.
        assert_eq!(utf16_to_byte_offset(text, 3), "é\r\n".len());
        assert_eq!(utf16_to_byte_offset(text, 7), text.len());
    }
}
