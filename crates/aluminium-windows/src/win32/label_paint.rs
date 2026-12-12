//! Labels that wrap to a line limit with an ellipsis on the last line.
//!
//! A STATIC control's ellipsis styles force a single line, so a wrapping
//! label with `LineLimit(n > 1)` and `Truncation::End` is painted here: the
//! text is broken into lines at spaces (inside a word only when the word
//! does not fit a line), explicit line breaks are kept, and when text is
//! left over after line `n`, that line ends with `…` in place of the rest.
//! Colours come from the parent's `WM_CTLCOLORSTATIC` answer, as for any
//! STATIC, and the font is the control's. The window text stays the whole
//! string (it is the accessible name). Every other label is drawn by the
//! STATIC itself.
//!
//! The lines last painted are kept on the widget (`WidgetData::rendered`)
//! for the test driver's readbacks.

use std::rc::Rc;

use aluminium_core::protocol::{TextAlign, Truncation, WidgetId};

use super::comctl::comctl32;
use super::procs::{guarded, panicked};
use super::state::{Shared, WidgetData};
use super::widgets::get_window_text;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, DrawTextW, EndPaint, FillRect, GetSysColorBrush, GetTextExtentPoint32W,
    GetTextMetricsW, SelectObject, SetBkMode, COLOR_BTNFACE, DRAW_TEXT_FORMAT, DT_CENTER, DT_LEFT,
    DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, HBRUSH, HDC, HFONT, HGDIOBJ, PAINTSTRUCT, TEXTMETRICW,
    TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetParent, SendMessageW, WM_CTLCOLORSTATIC, WM_GETFONT, WM_NCDESTROY, WM_PAINT,
};

/// What a label in the ellipsizing mode last painted.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RenderedLabel {
    /// The lines drawn, top to bottom (the last ends with `…` when text
    /// was left over).
    pub(super) lines: Vec<String>,
    /// The line limit the lines were laid out to.
    pub(super) limit: u32,
}

/// Whether a label with these props is painted here (see the module docs).
pub(super) fn paints_itself(w: &WidgetData) -> bool {
    w.wrap && w.line_limit > 1 && w.truncation == Truncation::End
}

/// Break `text` into at most `limit` lines that each satisfy `fits`,
/// ending the last with `…` when text is left over (see the module docs).
pub(super) fn wrap_lines(text: &str, limit: usize, fits: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest = text;
    while lines.len() < limit.max(1) {
        let (line, tail) = take_line(rest, fits);
        if lines.len() + 1 == limit.max(1) && !tail.is_empty() {
            lines.push(ellipsize(rest, fits));
            break;
        }
        lines.push(line);
        if tail.is_empty() {
            break;
        }
        rest = tail;
    }
    lines
}

/// The first line of `rest` and what follows it.
fn take_line<'a>(rest: &'a str, fits: &dyn Fn(&str) -> bool) -> (String, &'a str) {
    let (candidate, after_break) = match rest.find('\n') {
        Some(i) => (&rest[..i], &rest[i + 1..]),
        None => (rest, ""),
    };
    let candidate_trimmed = candidate.trim_end_matches('\r');
    if fits(candidate_trimmed) {
        return (candidate_trimmed.to_string(), after_break);
    }
    // The longest prefix ending before a space that fits.
    let best = candidate
        .char_indices()
        .filter(|&(_, c)| c == ' ' || c == '\t')
        .map(|(i, _)| i)
        .filter(|&i| {
            let prefix = candidate[..i].trim_end();
            !prefix.is_empty() && fits(prefix)
        })
        .last();
    let end = best.unwrap_or_else(|| {
        // One word wider than the line: break inside it, keeping at least
        // one character so the text always advances.
        let mut end = candidate.chars().next().map_or(0, char::len_utf8);
        for (i, c) in candidate.char_indices().skip(1) {
            if fits(&candidate[..i + c.len_utf8()]) {
                end = i + c.len_utf8();
            } else {
                break;
            }
        }
        end
    });
    let line = candidate[..end].trim_end().to_string();
    let tail = rest[end..].trim_start_matches([' ', '\t']);
    (line, tail)
}

/// The first paragraph of `rest` (up to a line break), cut so that it
/// ends with `…` and fits: text follows it either way.
fn ellipsize(rest: &str, fits: &dyn Fn(&str) -> bool) -> String {
    let flat = rest.split('\n').next().unwrap_or("").trim_end_matches('\r');
    let mut best = String::from("…");
    for (i, c) in flat.char_indices() {
        let candidate = format!("{}…", flat[..i + c.len_utf8()].trim_end());
        if fits(&candidate) {
            best = candidate;
        } else {
            break;
        }
    }
    best
}

/// Install the label subclass on a Label's STATIC. `dwrefdata` holds a raw
/// `Rc<Shared>`, released on `WM_NCDESTROY`.
pub(super) fn install(shared: &Rc<Shared>, hwnd: HWND, id: WidgetId) {
    let raw = Rc::into_raw(shared.clone());
    // SAFETY: the procedure is 'static; `raw` stays valid until the
    // subclass releases it in WM_NCDESTROY.
    let installed = unsafe {
        comctl32().set_window_subclass(hwnd, Some(label_proc), id.0 as usize, raw as usize)
    };
    if !installed {
        // The STATIC draws the label itself (no final ellipsis).
        // SAFETY: `raw` came from Rc::into_raw above and was not handed to
        // the subclass.
        unsafe { drop(Rc::from_raw(raw)) };
    }
}

unsafe extern "system" fn label_proc(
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
                comctl.remove_window_subclass(hwnd, Some(label_proc), uidsubclass);
                drop(Rc::from_raw(dwrefdata as *const Shared));
                comctl.def_subclass_proc(hwnd, msg, wparam, lparam)
            }
        });
    }
    if msg != WM_PAINT {
        // SAFETY: standard forwarding along the subclass chain.
        return unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
    }
    let ptr = dwrefdata as *const Shared;
    // SAFETY: dwrefdata came from Rc::into_raw at install time and is
    // released only on WM_NCDESTROY; bump the count so the Rc outlives
    // this message.
    let shared = unsafe {
        Rc::increment_strong_count(ptr);
        Rc::from_raw(ptr)
    };
    guarded(Some(&shared), || {
        let id = WidgetId(uidsubclass as u64);
        let mode = {
            let mut st = shared.state.borrow_mut();
            st.widgets.get_mut(&id.0).and_then(|w| {
                if paints_itself(w) {
                    Some((w.line_limit, w.align))
                } else {
                    w.rendered = None;
                    None
                }
            })
        };
        match mode {
            Some((limit, align)) if !panicked(&shared) => {
                let lines = paint(hwnd, limit, align);
                if let Some(w) = shared.state.borrow_mut().widgets.get_mut(&id.0) {
                    w.rendered = Some(RenderedLabel { lines, limit });
                }
                LRESULT(0)
            }
            // SAFETY: standard forwarding along the subclass chain.
            _ => unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) },
        }
    })
}

/// Paint the label (this is its `WM_PAINT`) and return the lines drawn.
fn paint(hwnd: HWND, limit: u32, align: TextAlign) -> Vec<String> {
    let text = get_window_text(hwnd);
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: hwnd is live and this is its WM_PAINT; the DC is released by
    // EndPaint, the font is deselected before it, and the parent's brush
    // is only used, not kept.
    unsafe {
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        // Colours as a STATIC asks for them: the parent sets the text
        // colour on the DC and returns the background brush.
        let parent = GetParent(hwnd).unwrap_or_default();
        let answer = SendMessageW(
            parent,
            WM_CTLCOLORSTATIC,
            Some(WPARAM(hdc.0 as usize)),
            Some(LPARAM(hwnd.0 as isize)),
        );
        let brush = if answer.0 != 0 {
            HBRUSH(answer.0 as *mut _)
        } else {
            GetSysColorBrush(COLOR_BTNFACE)
        };
        FillRect(hdc, &client, brush);
        let font = HFONT(SendMessageW(hwnd, WM_GETFONT, None, None).0 as *mut _);
        let old = (!font.0.is_null()).then(|| SelectObject(hdc, HGDIOBJ(font.0)));
        SetBkMode(hdc, TRANSPARENT);
        let mut tm = TEXTMETRICW::default();
        let _ = GetTextMetricsW(hdc, &mut tm);
        let width = client.right - client.left;
        let fits = |s: &str| text_width(hdc, s) <= width;
        let lines = wrap_lines(&text, limit as usize, &fits);
        let align_flag: DRAW_TEXT_FORMAT = match align {
            TextAlign::Center => DT_CENTER,
            TextAlign::End => DT_RIGHT,
            _ => DT_LEFT,
        };
        for (i, line) in lines.iter().enumerate() {
            let top = client.top + i as i32 * tm.tmHeight;
            let mut rect = RECT {
                left: client.left,
                top,
                right: client.right,
                bottom: top + tm.tmHeight,
            };
            let mut buf: Vec<u16> = line.encode_utf16().collect();
            DrawTextW(
                hdc,
                &mut buf,
                &mut rect,
                DT_SINGLELINE | DT_NOPREFIX | align_flag,
            );
        }
        if let Some(old) = old {
            SelectObject(hdc, old);
        }
        let _ = EndPaint(hwnd, &ps);
        lines
    }
}

/// The width of `s` in `hdc`'s font, in pixels.
fn text_width(hdc: HDC, s: &str) -> i32 {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut size = SIZE::default();
    // SAFETY: the buffer and size are valid for the call.
    let _ = unsafe { GetTextExtentPoint32W(hdc, &units, &mut size) };
    size.cx
}

#[cfg(test)]
mod tests {
    use super::wrap_lines;

    /// One character per unit of width.
    fn fits(width: usize) -> impl Fn(&str) -> bool {
        move |s: &str| s.chars().count() <= width
    }

    #[test]
    fn text_that_fits_the_limit_has_no_ellipsis() {
        assert_eq!(
            wrap_lines("one two three", 2, &fits(8)),
            vec!["one two", "three"]
        );
        assert_eq!(wrap_lines("short", 3, &fits(8)), vec!["short"]);
    }

    #[test]
    fn text_left_over_ends_the_last_line_with_an_ellipsis() {
        assert_eq!(
            wrap_lines("one two three four five", 2, &fits(9)),
            vec!["one two", "three fo…"]
        );
    }

    #[test]
    fn line_breaks_are_kept_and_long_words_break() {
        assert_eq!(wrap_lines("a\nbb\ncc", 3, &fits(5)), vec!["a", "bb", "cc"]);
        assert_eq!(
            wrap_lines("abcdefghij", 3, &fits(4)),
            vec!["abcd", "efgh", "ij"]
        );
        // Text after the last line's paragraph is left over too.
        assert_eq!(wrap_lines("a\nb\nc", 2, &fits(5)), vec!["a", "b…"]);
    }
}
