//! Native tests for log views (`log_view.rs`): a read-only monospaced
//! `EDIT` that takes `AppendText` as an insertion at its end, drops its
//! oldest lines past the cap, and follows the tail until the user scrolls
//! up.
//!
//! Text is appended from a button's click handler (`BM_CLICK` through the
//! driver), so it travels as the core sends it in an event batch.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Mutation, Prop, WidgetId, WidgetKind};

use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{GetObjectW, HGDIOBJ, LOGFONTW};
use windows::Win32::UI::Controls::{
    EM_GETFIRSTVISIBLELINE, EM_GETSEL, EM_LINEINDEX, EM_POSFROMCHAR, EM_SETSEL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    GetScrollInfo, GetWindowLongW, IsWindow, SendMessageW, ES_AUTOHSCROLL, ES_MULTILINE,
    ES_READONLY, GWL_STYLE, SB_HORZ, SB_LINERIGHT, SCROLLINFO, SIF_POS, WM_GETFONT, WM_HSCROLL,
    WS_HSCROLL,
};

type Action = Rc<RefCell<Option<Box<dyn FnMut()>>>>;

/// A window with a "Run" button, which runs the action the test sets, and
/// the log view `log` builds.
fn log_app(action: &Action, log: impl Fn() -> LogView + 'static) -> App {
    let action = action.clone();
    App::new().window(
        Window::new("Log", move || {
            let action = action.clone();
            Column::new()
                .child(Button::new("Run").on_click(move || {
                    if let Some(f) = action.borrow_mut().as_mut() {
                        f();
                    }
                }))
                .child(log())
                .into()
        })
        .size(360.0, 220.0),
    )
}

/// Run `f` from the button's click handler, in an event batch.
fn run(driver: &mut Win32TestDriver, action: &Action, f: impl FnMut() + 'static) {
    *action.borrow_mut() = Some(Box::new(f));
    let button = nth(driver, WidgetKind::Button, 0);
    driver.perform(button, NativeAction::Click);
    driver.pump(Duration::from_millis(60));
}

fn append(driver: &mut Win32TestDriver, action: &Action, log: &LogHandle, text: String) {
    let log = log.clone();
    let mut text = Some(text);
    run(driver, action, move || {
        if let Some(text) = text.take() {
            log.append(text);
        }
    });
}

fn numbered(from: usize, to: usize) -> String {
    (from..to).map(|n| format!("line {n}\n")).collect()
}

fn setup(
    log: impl Fn(&LogHandle) -> LogView + 'static,
) -> (Win32TestDriver, Action, LogHandle, WidgetId) {
    let action: Action = Rc::default();
    let handle = LogHandle::new();
    let h = handle.clone();
    let driver = start(log_app(&action, move || log(&h)));
    let id = nth(&driver, WidgetKind::LogView, 0);
    (driver, action, handle, id)
}

fn face(driver: &Win32TestDriver, id: WidgetId) -> String {
    let hwnd = driver.hwnd(id).expect("the log's control");
    // SAFETY: plain queries on a live control and its font.
    unsafe {
        let font = SendMessageW(hwnd, WM_GETFONT, None, None).0;
        let mut logfont = LOGFONTW::default();
        let read = GetObjectW(
            HGDIOBJ(font as *mut std::ffi::c_void),
            std::mem::size_of::<LOGFONTW>() as i32,
            Some(&mut logfont as *mut LOGFONTW as *mut std::ffi::c_void),
        );
        assert!(read > 0, "the log has a font of its own");
        let end = logfont
            .lfFaceName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(32);
        String::from_utf16_lossy(&logfont.lfFaceName[..end])
    }
}

#[test]
fn appended_text_is_inserted_at_the_end_in_a_monospaced_read_only_view() {
    let _serial = serial();
    let (mut driver, action, log, id) = setup(LogView::new);
    let hwnd = driver.hwnd(id).unwrap();
    // SAFETY: plain query on a live control.
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    assert_ne!(style & ES_READONLY as u32, 0, "read-only");
    assert_ne!(style & ES_MULTILINE as u32, 0, "multi-line");
    let face = face(&driver, id);
    assert!(
        face == "Cascadia Mono" || face == "Consolas",
        "a monospaced face, not {face:?}"
    );
    append(&mut driver, &action, &log, "first\n".into());
    append(&mut driver, &action, &log, "second\n".into());
    assert_eq!(driver.log_text(id).as_deref(), Some("first\nsecond\n"));
    let stats = driver.log_stats(id).unwrap();
    assert_eq!(stats.appends, 2);
    assert_eq!(stats.replacements, 0, "nothing resent");
    // "first\r\n" + "second\r\n", in the control's units.
    assert_eq!(stats.inserted_units, 7 + 8);
    // The snapshot reads the control's text back.
    assert_eq!(
        driver.snapshot(id).and_then(|s| s.text).as_deref(),
        Some("first\nsecond\n")
    );
    // Typing does nothing: it is read-only.
    // SAFETY: a live control of this thread.
    unsafe { SendMessageW(hwnd, 0x0102, Some(WPARAM('x' as usize)), Some(LPARAM(0))) }; // WM_CHAR
    assert_eq!(driver.log_text(id).as_deref(), Some("first\nsecond\n"));
}

#[test]
fn text_appended_before_the_view_is_built_is_shown() {
    let _serial = serial();
    let action: Action = Rc::default();
    let handle = LogHandle::new();
    handle.append("early\n");
    let h = handle.clone();
    let driver = start(log_app(&action, move || LogView::new(&h)));
    let id = nth(&driver, WidgetKind::LogView, 0);
    assert_eq!(driver.log_text(id).as_deref(), Some("early\n"));
}

#[test]
fn the_line_cap_drops_the_oldest_lines() {
    let _serial = serial();
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).max_lines(3));
    append(&mut driver, &action, &log, numbered(0, 5));
    assert_eq!(
        driver.log_text(id).as_deref(),
        Some("line 2\nline 3\nline 4\n")
    );
    append(&mut driver, &action, &log, numbered(5, 6));
    assert_eq!(
        driver.log_text(id).as_deref(),
        Some("line 3\nline 4\nline 5\n")
    );
}

#[test]
fn a_partial_line_is_completed_by_the_next_append() {
    let _serial = serial();
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).max_lines(2));
    append(&mut driver, &action, &log, "a\nb".into());
    append(&mut driver, &action, &log, "c\nd\n".into());
    // "bc" is one line: the cap keeps it and "d".
    assert_eq!(driver.log_text(id).as_deref(), Some("bc\nd\n"));
}

#[test]
fn following_stops_when_the_user_scrolls_up_and_resumes_at_the_bottom() {
    let _serial = serial();
    let (mut driver, action, log, id) = setup(LogView::new);
    append(&mut driver, &action, &log, numbered(0, 200));
    assert_eq!(driver.log_at_end(id), Some(true), "follows the tail");
    // The user scrolls up: appending no longer moves the view.
    driver.log_scroll_wheel(id, 5).unwrap();
    assert_eq!(driver.log_at_end(id), Some(false));
    let top = driver.log_top_line(id);
    append(&mut driver, &action, &log, numbered(200, 210));
    assert_eq!(
        driver.log_at_end(id),
        Some(false),
        "stays where the user is"
    );
    assert_eq!(driver.log_top_line(id), top);
    // Back at the bottom, it follows again.
    driver.log_scroll_wheel(id, -1000).unwrap();
    assert_eq!(driver.log_at_end(id), Some(true));
    append(&mut driver, &action, &log, numbered(210, 220));
    assert_eq!(driver.log_at_end(id), Some(true), "follows once more");
}

#[test]
fn without_follow_tail_the_view_stays_at_the_top() {
    let _serial = serial();
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).follow_tail(false));
    append(&mut driver, &action, &log, numbered(0, 200));
    assert_eq!(driver.log_top_line(id).as_deref(), Some("line 0"));
    assert_eq!(driver.log_at_end(id), Some(false));
}

#[test]
fn trimming_keeps_the_line_the_user_is_reading_in_view() {
    let _serial = serial();
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).max_lines(300));
    append(&mut driver, &action, &log, numbered(0, 300));
    driver.log_scroll_wheel(id, 1000).unwrap(); // to the top
    driver.log_scroll_wheel(id, -40).unwrap(); // and down a little
    let reading = driver.log_top_line(id).expect("a line at the top");
    assert_ne!(reading, "line 0");
    // Ten lines dropped from the start: the line being read stays on top.
    append(&mut driver, &action, &log, numbered(300, 310));
    assert_eq!(driver.log_top_line(id).as_deref(), Some(reading.as_str()));
}

#[test]
fn a_log_opened_on_text_it_holds_starts_at_the_end_and_follows() {
    let _serial = serial();
    let action: Action = Rc::default();
    let handle = LogHandle::new();
    handle.append(numbered(0, 200));
    let h = handle.clone();
    let mut driver = start(log_app(&action, move || LogView::new(&h)));
    let id = nth(&driver, WidgetKind::LogView, 0);
    assert_eq!(driver.log_at_end(id), Some(true), "opens at its end");
    append(&mut driver, &action, &handle, "one more\n".into());
    assert_eq!(driver.log_at_end(id), Some(true), "and keeps following");
}

#[test]
fn ten_thousand_lines_cost_only_what_is_appended() {
    let _serial = serial();
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).max_lines(10_000));
    // 12,000 lines in 120 appends of 100: the last 2,000 each trim.
    let started = Instant::now();
    let mut inserted = 0;
    for chunk in 0..120 {
        let text = numbered(chunk * 100, chunk * 100 + 100);
        inserted += text.encode_utf16().count() + 100; // CRLF: one more each
        append(&mut driver, &action, &log, text);
    }
    let elapsed = started.elapsed();
    let text = driver.log_text(id).unwrap();
    assert_eq!(text.lines().count(), 10_000);
    assert!(text.starts_with("line 2000\n"), "the oldest lines went");
    assert!(text.ends_with("line 11999\n"));
    let stats = driver.log_stats(id).unwrap();
    assert_eq!(stats.replacements, 0, "the text was never resent");
    assert_eq!(stats.inserted_units, inserted, "only new text went in");
    assert_eq!(stats.appends, 120);
    // Generous: each append is one insertion and one removal at the ends,
    // plus the pump's own wait after each click.
    assert!(
        elapsed < Duration::from_secs(60),
        "12,000 lines took {elapsed:?}"
    );
    eprintln!("10,000-line log: 120 appends in {elapsed:?}");
}

#[test]
fn a_focused_log_keeps_focus_for_selecting_and_copying() {
    let _serial = serial();
    let (mut driver, action, log, id) = setup(LogView::new);
    append(&mut driver, &action, &log, "select me\n".into());
    let hwnd = driver.hwnd(id).unwrap();
    // SAFETY: a live control of this thread.
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd));
    }
    driver.pump(Duration::from_millis(100));
    assert_eq!(driver.focused(), Some(id), "the log holds focus");
    assert!(
        driver
            .take_events()
            .iter()
            .any(|e| matches!(e, Event::FocusChanged { id: f, focused: true } if *f == id)),
        "and reports it"
    );
}

#[test]
fn a_log_view_is_a_log_to_accessibility() {
    let _serial = serial();
    let (driver, _action, _log, _id) = setup(LogView::new);
    let tree = driver.a11y_tree().expect("the UI Automation dump");
    assert!(
        tree.lines().any(|l| l.trim_start().starts_with("log")),
        "a log element in:\n{tree}"
    );
}

/// A log built on text it holds, with `follow_tail(false)`, opens at its
/// top: the core sends `Text` before `FollowTail`, and the scroll to the
/// end waits until every prop is applied.
#[test]
fn a_prefilled_log_that_does_not_follow_opens_at_the_top() {
    let _serial = serial();
    let action: Action = Rc::default();
    let handle = LogHandle::new();
    handle.append(numbered(0, 200));
    let h = handle.clone();
    let driver = start(log_app(&action, move || {
        LogView::new(&h).follow_tail(false)
    }));
    let id = nth(&driver, WidgetKind::LogView, 0);
    assert_eq!(driver.log_top_line(id).as_deref(), Some("line 0"));
    assert_eq!(driver.log_at_end(id), Some(false));
}

/// A line far wider than the 360-pixel window.
fn long_line() -> String {
    let mut line: String = (0..60).map(|n| format!("word{n:02} ")).collect();
    line.push('\n');
    line
}

/// The control's style, and how many lines it lays its text out on.
fn layout(driver: &Win32TestDriver, id: WidgetId) -> (u32, isize) {
    let hwnd = driver.hwnd(id).unwrap();
    // SAFETY: plain queries on a live control of this thread.
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let lines = SendMessageW(
            hwnd,
            windows::Win32::UI::Controls::EM_GETLINECOUNT,
            None,
            None,
        )
        .0;
        (style, lines)
    }
}

#[test]
fn without_wrap_a_long_line_stays_one_line_and_scrolls_sideways() {
    let _serial = serial();
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).wrap(false));
    append(&mut driver, &action, &log, long_line());
    let (style, lines) = layout(&driver, id);
    assert_ne!(style & WS_HSCROLL.0, 0, "a horizontal scroll bar");
    assert_ne!(style & ES_AUTOHSCROLL as u32, 0, "no word wrap");
    // The line, and the empty line after its line break.
    assert_eq!(lines, 2, "the long line is laid out on one line");
}

#[test]
fn by_default_a_long_line_wraps_at_the_views_width() {
    let _serial = serial();
    let (mut driver, action, log, id) = setup(LogView::new);
    append(&mut driver, &action, &log, long_line());
    let (style, lines) = layout(&driver, id);
    assert_eq!(style & WS_HSCROLL.0, 0, "no horizontal scroll bar");
    assert_eq!(style & ES_AUTOHSCROLL as u32, 0, "word wrap");
    assert!(lines > 2, "the long line wraps onto {lines} lines");
}

/// Wrapping can change once the log exists: its text, selection, place,
/// focus, font and accessible name stay, appending goes on, and nothing of
/// the old control is left.
#[test]
fn wrapping_can_change_after_creation() {
    let _serial = serial();
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).max_lines(100));
    append(&mut driver, &action, &log, numbered(0, 60) + &long_line());
    let set = |driver: &Win32TestDriver, prop: Prop| {
        super::batch::apply_batch(
            &driver.session().shared.shell.shared,
            vec![Mutation::SetProp { id, prop }],
        )
        .expect("apply");
    };
    set(&driver, Prop::AccessibilityLabel("Build log".into()));
    let select = |hwnd: HWND, start: usize, end: isize| {
        // SAFETY: a plain EDIT message to a live control.
        unsafe { SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(start)), Some(LPARAM(end))) };
    };
    // SAFETY: a plain EDIT query: the selection in two words.
    let selected = |hwnd: HWND| unsafe { SendMessageW(hwnd, EM_GETSEL, None, None) }.0;
    let (text, font) = (driver.log_text(id).unwrap(), face(&driver, id));
    let old = driver.hwnd(id).unwrap();
    driver.perform(id, NativeAction::Focus);
    driver.pump(Duration::from_millis(60));
    select(old, 2, 9);
    let selection = selected(old);
    driver.take_events();

    set(&driver, Prop::Wrap(false));
    driver.pump(Duration::from_millis(60));
    let new = driver.hwnd(id).unwrap();
    let (style, lines) = layout(&driver, id);
    assert_ne!(style & WS_HSCROLL.0, 0, "a horizontal scroll bar");
    assert_ne!(style & ES_AUTOHSCROLL as u32, 0, "no word wrap");
    assert_eq!(lines, 62, "one line each");
    assert_eq!(driver.log_text(id).unwrap(), text);
    assert_eq!(face(&driver, id), font);
    assert_eq!(selected(new), selection, "the selection");
    assert_eq!(driver.log_at_end(id), Some(true), "still at the end");
    // SAFETY: plain queries; any handle is accepted.
    unsafe {
        assert!(!IsWindow(Some(old)).as_bool(), "the old control is left");
        assert_eq!(GetFocus(), new, "the focus");
    }
    let events = driver.take_events();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::FocusChanged { .. })),
        "{events:?}"
    );
    let tree = driver.a11y_tree().expect("UI Automation dump");
    assert!(tree.contains("log \"Build log\""), "{tree}");

    // Where the user reads stays, and is not pulled to the end.
    driver.log_scroll_wheel(id, 10).unwrap();
    let top = driver.log_top_line(id);
    assert_eq!(driver.log_at_end(id), Some(false));
    set(&driver, Prop::Wrap(true));
    driver.pump(Duration::from_millis(60));
    let (style, lines) = layout(&driver, id);
    assert_eq!(style & ES_AUTOHSCROLL as u32, 0, "word wrap");
    assert!(lines > 62, "the long line wraps");
    assert_eq!(driver.log_top_line(id), top, "the reader's place");
    append(&mut driver, &action, &log, numbered(100, 103));
    assert_eq!(driver.log_text(id).unwrap(), text + &numbered(100, 103));
    assert_eq!(driver.log_at_end(id), Some(false), "not pulled down");
    // The same value again changes nothing.
    let same = driver.hwnd(id).unwrap();
    set(&driver, Prop::Wrap(true));
    assert_eq!(driver.hwnd(id), Some(same));
    assert!(driver.take_error().is_none());
}

/// Where the log is scrolled sideways: its scroll bar's position, and the
/// x the control draws its top line's first character at (the bar alone
/// could be stale: the backend edits with redraw off).
fn column(driver: &Win32TestDriver, id: WidgetId) -> (i32, i16) {
    let hwnd = driver.hwnd(id).unwrap();
    let mut info = SCROLLINFO {
        cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
        fMask: SIF_POS,
        ..Default::default()
    };
    // SAFETY: plain queries on a live control; info is valid for writes
    // with cbSize set.
    unsafe {
        GetScrollInfo(hwnd, SB_HORZ, &mut info).expect("scroll info");
        let send = |msg, w: isize| SendMessageW(hwnd, msg, Some(WPARAM(w as usize)), None).0;
        let start = send(EM_LINEINDEX, send(EM_GETFIRSTVISIBLELINE, 0));
        (info.nPos, send(EM_POSFROMCHAR, start) as i16)
    }
}

/// Following the tail moves the view down only, and appending or trimming
/// while the user reads further up keeps their column too.
#[test]
fn following_and_trimming_keep_the_horizontal_offset_the_user_chose() {
    let _serial = serial();
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).wrap(false).max_lines(100));
    append(&mut driver, &action, &log, long_line().repeat(100));
    let hwnd = driver.hwnd(id).unwrap();
    for _ in 0..20 {
        // SAFETY: what the scroll bar's right arrow sends its control.
        unsafe {
            SendMessageW(
                hwnd,
                WM_HSCROLL,
                Some(WPARAM(SB_LINERIGHT.0 as usize)),
                Some(LPARAM(0)),
            )
        };
    }
    let chosen = column(&driver, id);
    assert!(
        chosen.0 > 0 && chosen.1 < 0,
        "scrolled sideways: {chosen:?}"
    );
    for n in 0..3 {
        append(&mut driver, &action, &log, long_line());
        assert_eq!(column(&driver, id), chosen, "append {n} kept the column");
        assert_eq!(driver.log_at_end(id), Some(true), "append {n} followed");
    }
    driver.log_scroll_wheel(id, 5).unwrap();
    assert_eq!(driver.log_at_end(id), Some(false));
    append(&mut driver, &action, &log, long_line());
    assert_eq!(driver.log_at_end(id), Some(false), "not pulled back down");
    assert_eq!(column(&driver, id), chosen, "the trim kept the column");
}

/// Text sent before the view is mounted, then the view mounted in a
/// window that is already open: it opens at the end and follows.
#[test]
fn a_log_mounted_in_an_open_window_follows_its_held_text() {
    let _serial = serial();
    for wrap in [true, false] {
        let action: Action = Rc::default();
        let handle = LogHandle::new();
        let sender = handle.sender();
        let show: Rc<std::cell::Cell<Option<Signal<bool>>>> = Rc::default();
        let (a, s) = (action.clone(), show.clone());
        let app = App::new().window(
            Window::new("Log", move || {
                let visible = signal(false);
                s.set(Some(visible));
                let (a, h) = (a.clone(), handle.clone());
                Column::new()
                    .child(Button::new("Run").on_click(move || {
                        if let Some(f) = a.borrow_mut().as_mut() {
                            f();
                        }
                    }))
                    .child(Dyn::new(move || {
                        if visible.get() {
                            LogView::new(&h).wrap(wrap).into()
                        } else {
                            Text::new("hidden").into()
                        }
                    }))
                    .into()
            })
            .size(360.0, 220.0),
        );
        let mut driver = start(app);
        sender.append(numbered(0, 100));
        let visible = show.get().expect("built");
        run(&mut driver, &action, move || visible.set(true));
        driver.pump(Duration::from_millis(100));
        let id = nth(&driver, WidgetKind::LogView, 0);
        let shown = |driver: &Win32TestDriver| {
            let text = driver.log_text(id).expect("a log");
            (
                text.lines().count(),
                driver.log_at_end(id),
                driver.log_top_line(id),
            )
        };
        let (lines, at_end, top) = shown(&driver);
        assert_eq!(lines, 100);
        assert_eq!(
            at_end,
            Some(true),
            "opened at the end (wrap {wrap}): {top:?}"
        );
        // A view full of lines, not only the last one at its top.
        let top: usize = top
            .unwrap()
            .trim_start_matches("line ")
            .parse()
            .unwrap_or(100);
        assert!(
            (80..98).contains(&top),
            "line {top} at the top (wrap {wrap})"
        );
        sender.append(numbered(100, 120));
        driver.pump(Duration::from_millis(100));
        let (lines, at_end, top) = shown(&driver);
        assert_eq!(lines, 120);
        assert_eq!(at_end, Some(true), "and follows (wrap {wrap}): {top:?}");
    }
}

/// A reader part way through a long wrapped line keeps their place when
/// wrapping goes off: the character at the top left of the view is still
/// there, scrolled sideways to the left edge, and back the other way.
#[test]
fn changing_wrapping_keeps_the_reader_part_way_through_a_long_line() {
    use windows::Win32::UI::Controls::{EM_LINEFROMCHAR, EM_LINESCROLL};
    let _serial = serial();
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).max_lines(200));
    let before = numbered(0, 40);
    append(
        &mut driver,
        &action,
        &log,
        before.clone() + &long_line() + &numbered(40, 100),
    );
    let set = |driver: &Win32TestDriver, prop: Prop| {
        super::batch::apply_batch(
            &driver.session().shared.shell.shared,
            vec![Mutation::SetProp { id, prop }],
        )
        .expect("apply");
    };
    let send = |hwnd: HWND, msg: u32, w: usize, l: isize| {
        // SAFETY: plain EDIT messages to a live control.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))) }.0
    };
    // Paused, with the third row of the long line at the top.
    driver.log_scroll_wheel(id, 10).unwrap();
    assert_eq!(driver.log_at_end(id), Some(false));
    let hwnd = driver.hwnd(id).unwrap();
    // Each short line is one row (the control ends lines with CR LF).
    let long_start = send(hwnd, EM_LINEINDEX, 40, 0) as usize;
    assert!(long_start > before.len(), "{long_start}");
    let row = send(hwnd, EM_LINEFROMCHAR, long_start, 0) + 2;
    let first = send(hwnd, EM_GETFIRSTVISIBLELINE, 0, 0);
    send(hwnd, EM_LINESCROLL, 0, row - first);
    assert_eq!(send(hwnd, EM_GETFIRSTVISIBLELINE, 0, 0), row);
    let top = send(hwnd, EM_LINEINDEX, row as usize, 0) as usize;
    assert!(top > long_start + 20, "part way through the line: {top}");

    set(&driver, Prop::Wrap(false));
    driver.pump(Duration::from_millis(60));
    let new = driver.hwnd(id).unwrap();
    assert_ne!(new, hwnd, "a new control");
    assert_eq!(send(new, EM_GETFIRSTVISIBLELINE, 0, 0), 40, "the long line");
    let x = send(new, EM_POSFROMCHAR, top, 0) as i16;
    assert!(
        (0..24).contains(&x),
        "the character the reader was at is at the left: x = {x}"
    );

    set(&driver, Prop::Wrap(true));
    driver.pump(Duration::from_millis(60));
    let back = driver.hwnd(id).unwrap();
    let row = send(back, EM_LINEFROMCHAR, top, 0);
    assert_eq!(
        send(back, EM_GETFIRSTVISIBLELINE, 0, 0),
        row,
        "the row holding that character is at the top again"
    );
    assert!(driver.take_error().is_none());
}
