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
//! A label with a line height other than the font's natural one
//! (`Prop::LineHeight`) is painted here too, since a STATIC has no line
//! spacing: each line sits in a box `factor × tmHeight` tall, centred in
//! it (CSS's half-leading). Its text is what the STATIC would show: its
//! hard lines, wrapped when it wraps ([`spaced_lines`]), cut to its line
//! limit, and ellipsized only with `Truncation::End`. The measurer breaks
//! lines the same way, so the frame the core lays out holds exactly the
//! lines drawn.
//!
//! A label that an outline crosses (a corner or border of what it lies in)
//! is painted here as well: a STATIC would fill it with one colour.
//!
//! The lines last painted are kept on the widget (`WidgetData::rendered`)
//! for the test driver's readbacks.

use std::rc::Rc;

use aluminium_core::protocol::{TextAlign, Truncation, WidgetId};

use super::comctl::comctl32;
use super::procs::{guarded, panicked};
use super::state::WidgetData;
use super::text::get_window_text;
use super::Win32Content;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, DrawTextW, EndPaint, FillRect, GetSysColorBrush, GetTextExtentPoint32W,
    GetTextMetricsW, SelectObject, SetBkMode, COLOR_BTNFACE, DRAW_TEXT_FORMAT, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, HBRUSH, HDC, HFONT, HGDIOBJ,
    PAINTSTRUCT, TEXTMETRICW, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetParent, SendMessageW, WM_CTLCOLORSTATIC, WM_GETFONT, WM_NCDESTROY, WM_PAINT,
    WM_PRINTCLIENT,
};

/// What a label in the ellipsizing mode last painted.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RenderedLabel {
    /// The lines drawn, top to bottom (the last ends with `…` when text
    /// was left over).
    pub(super) lines: Vec<String>,
    /// The line limit the lines were laid out to.
    pub(super) limit: u32,
    /// Each line's painted top, in client pixels.
    pub(super) tops: Vec<i32>,
}

/// Whether a label with these props is painted here (see the module docs).
pub(super) fn paints_itself(w: &WidgetData) -> bool {
    (w.wrap && w.line_limit > 1 && w.truncation == Truncation::End)
        || spacing(w.line_height).is_some()
}

/// A line-height factor that changes anything (not `None` or 1).
pub(super) fn spacing(line_height: Option<f32>) -> Option<f32> {
    line_height.filter(|f| f.is_finite() && *f > 0.0 && (f - 1.0).abs() > 1e-4)
}

/// The pixel height of one line box: `factor × tm_height`, at least 1.
pub(super) fn line_step(tm_height: i32, factor: f32) -> i32 {
    ((tm_height as f32 * factor).round() as i32).max(1)
}

/// How a self-painted label lays out its lines.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Layout {
    /// The line-limit ellipsis mode (wraps, limit over one, `End`).
    ellipsis_mode: bool,
    wrap: bool,
    /// The line limit; 0 for none.
    limit: u32,
    /// `Truncation::End`: a line that does not fit ends with `…`.
    end_ellipsis: bool,
    align: TextAlign,
    factor: f32,
}

impl Layout {
    fn of(w: &WidgetData) -> Self {
        Layout {
            ellipsis_mode: w.wrap && w.line_limit > 1 && w.truncation == Truncation::End,
            wrap: w.wrap,
            limit: w.line_limit,
            end_ellipsis: w.truncation == Truncation::End,
            align: w.align,
            factor: spacing(w.line_height).unwrap_or(1.0),
        }
    }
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

/// The largest `k` for which `at(k)` exists and passes `fits`, given that
/// `fits` holds for a prefix of the indices only (wider text never fits
/// where narrower did not). Probes 0, 1, 3, 7, ... until one fails or the
/// indices run out, then searches between the last pass and the first
/// failure, so the work is proportional to what fits, not to how many
/// indices there are.
fn largest_fitting(
    mut at: impl FnMut(usize) -> Option<usize>,
    fits: impl Fn(usize) -> bool,
) -> Option<usize> {
    let mut passed: Option<usize> = None;
    let mut probe = 0usize;
    // The first index known to fail or not to exist.
    let failed = loop {
        match at(probe) {
            Some(v) if fits(v) => {
                passed = Some(probe);
                probe = probe * 2 + 1;
            }
            _ => break probe,
        }
    };
    let mut lo = passed?;
    let mut hi = failed;
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        match at(mid) {
            Some(v) if fits(v) => lo = mid,
            _ => hi = mid,
        }
    }
    Some(lo)
}

/// Byte offsets in `s` found on demand by `is_end`, scanning no further
/// than the largest index asked for.
struct Ends<'a> {
    s: &'a str,
    chars: std::str::CharIndices<'a>,
    found: Vec<usize>,
    /// Whether the end of `s` has been added as the last offset.
    done: bool,
    is_end: fn(char) -> bool,
}

impl<'a> Ends<'a> {
    fn new(s: &'a str, is_end: fn(char) -> bool) -> Self {
        Ends {
            s,
            chars: s.char_indices(),
            found: Vec::new(),
            done: false,
            is_end,
        }
    }

    /// The `k`th offset: where a character `is_end` accepts begins (after
    /// the first character), and finally the end of the string.
    fn get(&mut self, k: usize) -> Option<usize> {
        while self.found.len() <= k && !self.done {
            match self.chars.next() {
                Some((0, _)) => {}
                Some((i, c)) if (self.is_end)(c) => self.found.push(i),
                Some(_) => {}
                None => {
                    self.found.push(self.s.len());
                    self.done = true;
                }
            }
        }
        self.found.get(k).copied()
    }
}

/// The first line of `rest` and what follows it.
fn take_line<'a>(rest: &'a str, fits: &dyn Fn(&str) -> bool) -> (String, &'a str) {
    let (candidate, after_break) = match rest.find('\n') {
        Some(i) => (&rest[..i], &rest[i + 1..]),
        None => (rest, ""),
    };
    break_line(rest, candidate, after_break, fits)
}

/// The lines of a label laid out with a line height but no line-limit
/// ellipsis: its hard lines, each broken to `fits` when the label wraps
/// (`fits` is `Some`), else whole. Each paragraph is broken on its own, so
/// the work is linear in the text, not in lines × text.
pub(super) fn spaced_lines(text: &str, fits: Option<&dyn Fn(&str) -> bool>) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let paragraph = paragraph.trim_end_matches('\r');
        let Some(fits) = fits else {
            lines.push(paragraph.to_string());
            continue;
        };
        let mut rest = paragraph;
        loop {
            let (line, tail) = break_line(rest, rest, "", fits);
            lines.push(line);
            if tail.is_empty() {
                break;
            }
            rest = tail;
        }
    }
    lines
}

/// Break `candidate` (the first paragraph of `rest`, ending before
/// `after_break`) to what fits; the line and what follows it in `rest`.
fn break_line<'a>(
    rest: &'a str,
    candidate: &'a str,
    after_break: &'a str,
    fits: &dyn Fn(&str) -> bool,
) -> (String, &'a str) {
    let candidate = candidate.trim_end_matches('\r');
    // How much of the paragraph fits, found by measuring prefixes about as
    // long as the line (never the rest of a long paragraph).
    let mut chars = Ends::new(candidate, |_| true);
    let fit = largest_fitting(|k| chars.get(k), |end| fits(&candidate[..end]))
        .and_then(|k| chars.get(k))
        .unwrap_or(0);
    if fit == candidate.len() {
        return (candidate.to_string(), after_break);
    }
    // Break at the last space within what fits (a shorter prefix fits
    // too), or inside the word when it alone is wider than the line,
    // keeping at least one character so the text always advances.
    let is_space = |c: char| c == ' ' || c == '\t';
    let starts_line = |i: usize| !candidate[..i].trim_end().is_empty();
    // A space right after what fits ends a line that fits too.
    let space = Some(fit)
        .filter(|&i| candidate[i..].starts_with(is_space) && starts_line(i))
        .or_else(|| {
            candidate[..fit]
                .char_indices()
                .rev()
                .filter(|&(_, c)| is_space(c))
                .map(|(i, _)| i)
                .find(|&i| starts_line(i))
        });
    let end = space.unwrap_or_else(|| fit.max(candidate.chars().next().map_or(0, char::len_utf8)));
    let line = candidate[..end].trim_end().to_string();
    let tail = rest[end..].trim_start_matches([' ', '\t']);
    (line, tail)
}

/// The first paragraph of `rest` (up to a line break), cut so that it
/// ends with `…` and fits: text follows it either way.
fn ellipsize(rest: &str, fits: &dyn Fn(&str) -> bool) -> String {
    let flat = rest.split('\n').next().unwrap_or("").trim_end_matches('\r');
    let with_ellipsis = |end: usize| format!("{}…", flat[..end].trim_end());
    let mut chars = Ends::new(flat, |_| true);
    largest_fitting(|k| chars.get(k), |end| fits(&with_ellipsis(end)))
        .and_then(|k| chars.get(k))
        .map_or_else(|| String::from("…"), with_ellipsis)
}

/// Install the label subclass on a Label's STATIC. `dwrefdata` holds a raw
/// `Rc<Win32Content>`, released on `WM_NCDESTROY`.
pub(super) fn install(shared: &Rc<Win32Content>, hwnd: HWND, id: WidgetId) {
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
                drop(Rc::from_raw(dwrefdata as *const Win32Content));
                comctl.def_subclass_proc(hwnd, msg, wparam, lparam)
            }
        });
    }
    if msg != WM_PAINT && msg != WM_PRINTCLIENT {
        // SAFETY: standard forwarding along the subclass chain.
        return unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) };
    }
    let ptr = dwrefdata as *const Win32Content;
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
            // Asks the shell: not in the middle of the change below.
            let crossed = super::behind::behind(&shared.state.borrow(), id).crossed();
            let mut st = shared.state.borrow_mut();
            st.widgets.get_mut(&id.0).and_then(|w| {
                let own = paints_itself(w);
                if !own {
                    w.rendered = None;
                }
                (own || crossed).then(|| (Layout::of(w), own))
            })
        };
        match mode {
            Some((layout, own)) if !panicked(&shared) => {
                let given = (msg == WM_PRINTCLIENT).then_some(HDC(wparam.0 as *mut _));
                // What lies behind, when it is not one colour (the edge of
                // a card, a corner, a snapshot): painted as it is.
                let behind = {
                    let st = shared.state.borrow();
                    let behind = super::behind::behind(&st, id);
                    behind.flat().is_none().then_some(behind)
                };
                let (lines, tops) = paint(&shared, hwnd, layout, given, behind.as_ref());
                let mut st = shared.state.borrow_mut();
                if let Some(w) = st.widgets.get_mut(&id.0).filter(|_| own) {
                    w.rendered = Some(RenderedLabel {
                        lines,
                        limit: layout.limit,
                        tops,
                    });
                }
                LRESULT(0)
            }
            // SAFETY: standard forwarding along the subclass chain.
            _ => unsafe { comctl.def_subclass_proc(hwnd, msg, wparam, lparam) },
        }
    })
}

/// Paint the label, into `given` (its `WM_PRINTCLIENT`) or as its
/// `WM_PAINT`, over `behind` (`None`: the one colour of the parent's
/// brush), and return the lines drawn.
fn paint(
    shared: &Win32Content,
    hwnd: HWND,
    layout: Layout,
    given: Option<HDC>,
    behind: Option<&super::behind::Behind>,
) -> (Vec<String>, Vec<i32>) {
    let Layout { align, factor, .. } = layout;
    let text = get_window_text(hwnd);
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: hwnd is live and this is its WM_PAINT; the DC is released by
    // EndPaint, the font is deselected before it, and the parent's brush
    // is only used, not kept.
    unsafe {
        let hdc = given.unwrap_or_else(|| BeginPaint(hwnd, &mut ps));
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
        let layered = behind.is_some_and(|behind| {
            super::buffer::buffered(hdc, &client, |dc| {
                let all = RECT {
                    left: 0,
                    top: 0,
                    right: client.right - client.left,
                    bottom: client.bottom - client.top,
                };
                super::draw::paint_layers(shared, dc, &all, behind)
            })
        });
        if !layered {
            FillRect(hdc, &client, brush);
        }
        let font = HFONT(SendMessageW(hwnd, WM_GETFONT, None, None).0 as *mut _);
        let old = (!font.0.is_null()).then(|| SelectObject(hdc, HGDIOBJ(font.0)));
        SetBkMode(hdc, TRANSPARENT);
        let mut tm = TEXTMETRICW::default();
        let _ = GetTextMetricsW(hdc, &mut tm);
        let width = client.right - client.left;
        let fits = |s: &str| text_width(hdc, s) <= width;
        let lines = if layout.ellipsis_mode {
            wrap_lines(&text, layout.limit as usize, &fits)
        } else {
            let mut lines =
                spaced_lines(&text, layout.wrap.then_some(&fits as &dyn Fn(&str) -> bool));
            if layout.limit > 0 {
                lines.truncate(layout.limit as usize);
            }
            lines
        };
        // A line that does not fit is ellipsized only under `End`.
        let ellipsis = if layout.end_ellipsis && !layout.ellipsis_mode {
            DT_END_ELLIPSIS
        } else {
            DRAW_TEXT_FORMAT(0)
        };
        let mut tops = Vec::with_capacity(lines.len());
        let align_flag: DRAW_TEXT_FORMAT = match align {
            TextAlign::Center => DT_CENTER,
            TextAlign::End => DT_RIGHT,
            _ => DT_LEFT,
        };
        let step = line_step(tm.tmHeight, factor);
        let half_leading = (step - tm.tmHeight) / 2;
        for (i, line) in lines.iter().enumerate() {
            let top = client.top + i as i32 * step + half_leading;
            tops.push(top);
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
                DT_SINGLELINE | DT_NOPREFIX | align_flag | ellipsis,
            );
        }
        if let Some(old) = old {
            SelectObject(hdc, old);
        }
        if given.is_none() {
            let _ = EndPaint(hwnd, &ps);
        }
        (lines, tops)
    }
}

/// The width of `s` in `hdc`'s font, in pixels.
pub(super) fn text_width(hdc: HDC, s: &str) -> i32 {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut size = SIZE::default();
    // SAFETY: the buffer and size are valid for the call.
    let _ = unsafe { GetTextExtentPoint32W(hdc, &units, &mut size) };
    size.cx
}

#[cfg(test)]
mod tests {
    use super::{spaced_lines, wrap_lines};

    #[test]
    fn spaced_lines_keep_hard_breaks_and_wrap_each_paragraph() {
        let width = |n: usize| move |s: &str| s.chars().count() <= n;
        assert_eq!(spaced_lines("One\nTwo", None), ["One", "Two"]);
        let fits = width(9);
        assert_eq!(
            spaced_lines("alpha beta gamma\ndelta", Some(&fits)),
            ["alpha", "beta", "gamma", "delta"]
        );
        // Linear in the text: a long paragraph never rescans what follows.
        let long = "word ".repeat(40_000);
        let fits = width(40);
        let start = std::time::Instant::now();
        let lines = spaced_lines(&long, Some(&fits));
        assert_eq!(lines.len(), 5_000);
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }

    /// One character per unit of width.
    fn fits(width: usize) -> impl Fn(&str) -> bool {
        move |s: &str| s.chars().count() <= width
    }

    #[test]
    fn a_long_paragraph_is_measured_in_proportion_to_what_shows() {
        use std::cell::Cell;
        let calls = Cell::new(0usize);
        let measured = Cell::new(0usize);
        let counting = |s: &str| {
            calls.set(calls.get() + 1);
            measured.set(measured.get() + s.len());
            s.chars().count() <= 40
        };
        let words = "lorem ipsum ".repeat(50_000 / 12);
        let lines = wrap_lines(&words, 2, &counting);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'), "{lines:?}");
        // Two 40-column lines: a few dozen measurements of a few dozen
        // characters each, not one per word of the paragraph.
        assert!(calls.get() <= 60, "{} width calls", calls.get());
        assert!(
            measured.get() <= 4_000,
            "{} characters measured",
            measured.get()
        );

        // One 50,000-character word.
        calls.set(0);
        measured.set(0);
        let word = "x".repeat(50_000);
        let lines = wrap_lines(&word, 2, &counting);
        assert_eq!(lines[0].len(), 40);
        assert!(lines[1].ends_with('…'));
        assert!(calls.get() <= 60, "{} width calls", calls.get());
        assert!(
            measured.get() <= 4_000,
            "{} characters measured",
            measured.get()
        );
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
