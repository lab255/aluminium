//! Log views on AppKit: a read-only monospaced `NSTextView` that takes
//! `AppendText` as an append to its text storage, drops its oldest lines
//! past the cap, and follows the tail until the user scrolls up.
//!
//! Text is appended from a button's click handler, so it travels as the
//! core sends it in an event batch.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{WidgetId, WidgetKind};
use aluminium_macos::{LogStats, MacosTestDriver};
use objc2::rc::Retained;
use objc2_app_kit::{NSControl, NSScrollView, NSTextView};

use super::common::{driver, find_text, only, wait_for, QUIET, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "log_view::appended_text_is_inserted_at_the_end_in_a_monospaced_read_only_view",
        appended_text_is_inserted_at_the_end_in_a_monospaced_read_only_view,
    ),
    (
        "log_view::text_appended_before_the_view_is_built_is_shown",
        text_appended_before_the_view_is_built_is_shown,
    ),
    (
        "log_view::the_line_cap_drops_the_oldest_lines",
        the_line_cap_drops_the_oldest_lines,
    ),
    (
        "log_view::a_partial_line_is_completed_by_the_next_append",
        a_partial_line_is_completed_by_the_next_append,
    ),
    (
        "log_view::following_stops_when_the_user_scrolls_up_and_resumes_at_the_bottom",
        following_stops_when_the_user_scrolls_up_and_resumes_at_the_bottom,
    ),
    (
        "log_view::without_follow_tail_the_view_stays_at_the_top",
        without_follow_tail_the_view_stays_at_the_top,
    ),
    (
        "log_view::trimming_keeps_the_line_the_user_is_reading_in_view",
        trimming_keeps_the_line_the_user_is_reading_in_view,
    ),
    (
        "log_view::ten_thousand_lines_cost_only_what_is_appended",
        ten_thousand_lines_cost_only_what_is_appended,
    ),
    (
        "log_view::the_cost_check_forgives_a_stall_and_catches_a_slowdown",
        the_cost_check_forgives_a_stall_and_catches_a_slowdown,
    ),
    (
        "log_view::a_log_opened_on_text_it_holds_starts_at_the_end_and_follows",
        a_log_opened_on_text_it_holds_starts_at_the_end_and_follows,
    ),
    (
        "log_view::a_clicked_log_keeps_first_responder_for_selecting_and_copying",
        a_clicked_log_keeps_first_responder_for_selecting_and_copying,
    ),
    (
        "log_view::the_snapshot_reports_the_logs_text",
        the_snapshot_reports_the_logs_text,
    ),
    (
        "log_view::a_log_view_is_an_application_log_to_accessibility",
        a_log_view_is_an_application_log_to_accessibility,
    ),
    (
        "log_view::without_wrap_a_long_line_is_wider_than_the_view_and_scrolls_sideways",
        without_wrap_a_long_line_is_wider_than_the_view_and_scrolls_sideways,
    ),
    (
        "log_view::by_default_a_long_line_wraps_at_the_views_width",
        by_default_a_long_line_wraps_at_the_views_width,
    ),
    (
        "log_view::a_sender_on_worker_threads_appends_through_the_waker",
        a_sender_on_worker_threads_appends_through_the_waker,
    ),
    (
        "log_view::a_flood_from_a_sender_arrives_over_several_batches",
        a_flood_from_a_sender_arrives_over_several_batches,
    ),
    (
        "log_view::following_keeps_the_horizontal_offset_the_user_chose",
        following_keeps_the_horizontal_offset_the_user_chose,
    ),
    (
        "log_view::a_log_mounted_in_an_open_window_follows_its_held_text",
        a_log_mounted_in_an_open_window_follows_its_held_text,
    ),
];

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
fn run(driver: &mut MacosTestDriver, action: &Action, f: impl FnMut() + 'static) {
    *action.borrow_mut() = Some(Box::new(f));
    let button = find_text(driver, "Run");
    driver.perform(button, NativeAction::Click);
    driver.run_for(Duration::from_millis(60));
}

fn append(driver: &mut MacosTestDriver, action: &Action, log: &LogHandle, text: String) {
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
) -> (MacosTestDriver, Action, LogHandle, WidgetId) {
    let action: Action = Rc::default();
    let handle = LogHandle::new();
    let h = handle.clone();
    let driver = driver(log_app(&action, move || log(&h)));
    let id = only(&driver, WidgetKind::LogView);
    (driver, action, handle, id)
}

fn appended_text_is_inserted_at_the_end_in_a_monospaced_read_only_view() {
    let (mut driver, action, log, id) = setup(LogView::new);
    let before = driver.log_stats(id).expect("log view");
    append(&mut driver, &action, &log, "first\nsecond\n".into());
    append(&mut driver, &action, &log, "third\n".into());
    assert_eq!(
        driver.log_text(id).as_deref(),
        Some("first\nsecond\nthird\n")
    );
    assert_eq!(driver.log_line_count(id), Some(3));
    let after = driver.log_stats(id).expect("log view");
    assert_eq!(
        after.inserted_units - before.inserted_units,
        "first\nsecond\nthird\n".len() as u64,
        "only the appended text crossed into the storage"
    );
    assert_eq!(after.deleted_units, before.deleted_units);
    assert_eq!(after.edits - before.edits, 2, "one storage edit per append");

    let scroll = driver.view(id).expect("view");
    let text = scroll
        .subviews()
        .iter()
        .find_map(|clip| {
            clip.subviews()
                .iter()
                .find_map(|v| v.downcast::<NSTextView>().ok())
        })
        .expect("the scroll view holds a text view");
    assert!(!text.isEditable(), "a log is read-only");
    assert!(
        text.isSelectable(),
        "a log's text can be selected and copied"
    );
    let font = text.font().expect("font");
    assert!(font.isFixedPitch(), "{font:?} is monospaced");
    // The appended text has the same font: it is not reset per append.
    let storage = unsafe { text.textStorage() }.expect("storage");
    let attrs = unsafe {
        storage.attributesAtIndex_effectiveRange(storage.length() - 2, std::ptr::null_mut())
    };
    let font = attrs
        .objectForKey(unsafe { objc2_app_kit::NSFontAttributeName })
        .and_then(|f| f.downcast::<objc2_app_kit::NSFont>().ok())
        .expect("appended text has a font");
    assert!(font.isFixedPitch());
}

fn text_appended_before_the_view_is_built_is_shown() {
    let action: Action = Rc::default();
    let handle = LogHandle::new();
    handle.append("early\n");
    let h = handle.clone();
    let driver = driver(log_app(&action, move || LogView::new(&h)));
    let id = only(&driver, WidgetKind::LogView);
    assert_eq!(driver.log_text(id).as_deref(), Some("early\n"));
}

fn the_line_cap_drops_the_oldest_lines() {
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).max_lines(3));
    append(&mut driver, &action, &log, "1\n2\n".into());
    assert_eq!(driver.log_text(id).as_deref(), Some("1\n2\n"));
    append(&mut driver, &action, &log, "3\n4\n5\n".into());
    assert_eq!(driver.log_text(id).as_deref(), Some("3\n4\n5\n"));
    assert_eq!(driver.log_line_count(id), Some(3));
    let stats = driver.log_stats(id).expect("log view");
    assert_eq!(stats.deleted_units, 4, "only \"1\\n2\\n\" was deleted");
}

fn a_partial_line_is_completed_by_the_next_append() {
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).max_lines(2));
    append(&mut driver, &action, &log, "a\nhal".into());
    append(&mut driver, &action, &log, "f\nb\n".into());
    // "hal" + "f\n" is one line, so the cap of two keeps it.
    assert_eq!(driver.log_text(id).as_deref(), Some("half\nb\n"));
    assert_eq!(driver.log_line_count(id), Some(2));
}

fn following_stops_when_the_user_scrolls_up_and_resumes_at_the_bottom() {
    let (mut driver, action, log, id) = setup(LogView::new);
    append(&mut driver, &action, &log, numbered(0, 200));
    assert_eq!(driver.log_at_end(id), Some(true), "follows the tail");
    let bottom = driver.log_scroll_offset(id).expect("offset");
    assert!(bottom > 0.0, "200 lines overflow the view");

    // The user scrolls up: new text no longer moves the view.
    driver.log_scroll_wheel(id, 400).expect("scroll up");
    let reading = driver.log_scroll_offset(id).expect("offset");
    assert!(
        reading < bottom - 100.0,
        "scrolled up: {reading} vs {bottom}"
    );
    assert_eq!(driver.log_at_end(id), Some(false));
    let top = driver.log_top_line(id).expect("top line");
    append(&mut driver, &action, &log, numbered(200, 260));
    assert_eq!(driver.log_scroll_offset(id), Some(reading), "stays put");
    assert_eq!(driver.log_top_line(id), Some(top));
    assert_eq!(driver.log_at_end(id), Some(false));

    // Back at the bottom, following resumes.
    for _ in 0..20 {
        if driver.log_at_end(id) == Some(true) {
            break;
        }
        driver.log_scroll_wheel(id, -500).expect("scroll down");
    }
    assert_eq!(
        driver.log_at_end(id),
        Some(true),
        "scrolled back to the end"
    );
    append(&mut driver, &action, &log, numbered(260, 300));
    assert_eq!(driver.log_at_end(id), Some(true), "follows again");
    assert!(driver.log_scroll_offset(id).expect("offset") > bottom);
}

fn without_follow_tail_the_view_stays_at_the_top() {
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).follow_tail(false));
    append(&mut driver, &action, &log, numbered(0, 200));
    assert_eq!(driver.log_scroll_offset(id), Some(0.0));
    assert_eq!(driver.log_top_line(id).as_deref(), Some("line 0"));
    assert_eq!(driver.log_at_end(id), Some(false));
}

fn trimming_keeps_the_line_the_user_is_reading_in_view() {
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).max_lines(150));
    append(&mut driver, &action, &log, numbered(0, 150));
    // Scroll up to somewhere past the lines the next append drops.
    driver.log_scroll_wheel(id, 600).expect("scroll up");
    let top = driver.log_top_line(id).expect("top line");
    let n: usize = top
        .trim_start_matches("line ")
        .parse()
        .expect("numbered line");
    assert!(n > 40, "reading line {n}, which the next append keeps");
    append(&mut driver, &action, &log, numbered(150, 190));
    assert!(driver.log_text(id).expect("text").starts_with("line 40\n"));
    assert_eq!(
        driver.log_top_line(id).as_deref(),
        Some(top.as_str()),
        "the text deleted above did not move what the user reads"
    );
}

fn ten_thousand_lines_cost_only_what_is_appended() {
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).max_lines(10_000));
    let run = find_text(&driver, "Run");
    let run = driver.view(run).expect("the button");
    let run = run.downcast_ref::<NSControl>().expect("a control");
    let mut appended = 0u64;
    let mut batches = 0u64;
    // The time each batch takes to dispatch and apply (not the loop
    // pumping between batches, which depends on the machine's load). The
    // button's action is sent as a click sends it, but without the click:
    // `performClick:` shows the button pressed for 0.2 s, which hid the cost.
    let mut costs = Vec::new();
    for chunk in 0..120 {
        let text = numbered(chunk * 100, chunk * 100 + 100);
        appended += text.len() as u64;
        batches += 1;
        let (log, mut text) = (log.clone(), Some(text));
        *action.borrow_mut() = Some(Box::new(move || {
            if let Some(text) = text.take() {
                log.append(text);
            }
        }));
        let start = Instant::now();
        // SAFETY: sending a control's own action to its own target is what a
        // click does.
        assert!(unsafe { run.sendAction_to(run.action(), run.target().as_deref()) });
        costs.push(start.elapsed());
        driver.pump(Duration::from_millis(5));
    }
    assert_eq!(driver.log_line_count(id), Some(10_000));
    let text = driver.log_text(id).expect("text");
    assert!(text.starts_with("line 2000\n") && text.ends_with("line 11999\n"));
    let LogStats {
        inserted_units,
        deleted_units,
        edits,
    } = driver.log_stats(id).expect("log view");
    assert_eq!(
        inserted_units, appended,
        "each line crossed into the storage exactly once"
    );
    assert_eq!(deleted_units, appended - text.len() as u64);
    // The initial (empty) text, one append per batch, and one trim per
    // batch once the cap is reached: never a rewrite of the whole text.
    assert!(edits <= 1 + 2 * batches, "{edits} storage edits");
    if let Err(slow) = responsive(&costs) {
        panic!("{slow}");
    }
    driver.pump(SETTLE);
}

/// Whether 120 batches' costs are those of a log that stays responsive at
/// 10,000 lines: a batch at the cap (trimming as well as appending) costs
/// about what one did on an almost empty log, and nine batches in ten are
/// quick. Medians and a percentile, not a mean or the worst batch: a shared
/// CI machine can stall for seconds in any one of them (2.016 s once, where
/// the worst is some 10 ms otherwise), while a log that rewrites or lays out
/// all its text slows every batch.
fn responsive(costs: &[Duration]) -> Result<(), String> {
    let at = |costs: &[Duration], percent: usize| {
        let mut sorted = costs.to_vec();
        sorted.sort();
        sorted[(sorted.len() - 1) * percent / 100]
    };
    let (early, late) = (at(&costs[5..25], 50), at(&costs[100..120], 50));
    if late >= early * 5 + Duration::from_millis(50) {
        return Err(format!(
            "batches slowed from {early:?} to {late:?} (medians) as the log grew"
        ));
    }
    let slow = at(costs, 90);
    if slow >= Duration::from_secs(1) {
        return Err(format!("one batch in ten took {slow:?} or more"));
    }
    Ok(())
}

fn the_cost_check_forgives_a_stall_and_catches_a_slowdown() {
    let ms = Duration::from_millis;
    let steady = vec![ms(10); 120];
    assert_eq!(responsive(&steady), Ok(()));
    // One stalled batch, wherever it falls (an early or late one included).
    for at in [0, 10, 60, 110] {
        let mut stalled = steady.clone();
        stalled[at] = ms(5_000);
        assert_eq!(responsive(&stalled), Ok(()), "a stall in batch {at}");
    }
    // The cost grows with the log, as when all its text is laid out again.
    let growing: Vec<Duration> = (0..120).map(|n| ms(2 + 2 * n)).collect();
    assert!(responsive(&growing).unwrap_err().contains("slowed"));
    // Only batches at the cap are slow (the trim).
    let trimming: Vec<Duration> = (0..120)
        .map(|n| ms(if n < 100 { 10 } else { 150 }))
        .collect();
    assert!(responsive(&trimming).unwrap_err().contains("slowed"));
    // Every batch is slow from the start, or a regular share of them.
    assert!(responsive(&vec![ms(1_500); 120]).is_err());
    let every_fifth: Vec<Duration> = (0..120)
        .map(|n| ms(if n % 5 == 0 { 2_500 } else { 10 }))
        .collect();
    assert!(responsive(&every_fifth).unwrap_err().contains("in ten"));
}

fn a_log_view_is_an_application_log_to_accessibility() {
    let (mut driver, action, log, _) = setup(LogView::new);
    append(&mut driver, &action, &log, "hello\n".into());
    let tree = driver.a11y_tree();
    assert!(
        tree.lines().any(|l| l.trim_start().starts_with("log")),
        "no log role in\n{tree}"
    );
}

/// A log opened on text appended before it was built (a log window
/// opened on demand) shows the end, and keeps following: its scroll
/// position at the top is not the user scrolling up.
fn a_log_opened_on_text_it_holds_starts_at_the_end_and_follows() {
    let action: Action = Rc::default();
    let handle = LogHandle::new();
    handle.append(numbered(0, 200));
    let h = handle.clone();
    let mut driver = driver(log_app(&action, move || LogView::new(&h)));
    let id = only(&driver, WidgetKind::LogView);
    driver.pump(SETTLE);
    assert_eq!(driver.log_line_count(id), Some(200));
    assert_eq!(driver.log_at_end(id), Some(true), "opened at the end");
    append(&mut driver, &action, &handle, numbered(200, 201));
    assert_eq!(driver.log_at_end(id), Some(true), "and follows");
}

/// The driver's snapshot of a log view carries its text, as the
/// conformance reference reports it.
fn the_snapshot_reports_the_logs_text() {
    let (mut driver, action, log, id) = setup(LogView::new);
    append(&mut driver, &action, &log, "one\n".into());
    append(&mut driver, &action, &log, "two\n".into());
    assert_eq!(
        driver.snapshot(id).and_then(|s| s.text).as_deref(),
        Some("one\ntwo\n")
    );
}

/// A click in the log makes its text view first responder (to select and
/// copy, ⌘C), and the backend leaves it there although the core does not
/// focus log views.
fn a_clicked_log_keeps_first_responder_for_selecting_and_copying() {
    let (mut driver, action, log, id) = setup(LogView::new);
    append(&mut driver, &action, &log, numbered(0, 5));
    let window = aluminium_core::WindowId(1);
    let mtm = objc2::MainThreadMarker::new().expect("main thread");
    #[allow(deprecated)]
    objc2_app_kit::NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    let native = driver.window(window).expect("window");
    native.makeKeyAndOrderFront(None);
    driver.pump(SETTLE);
    let frame = driver.snapshot(id).expect("snapshot").frame;
    let (x, y) = (frame.x + 40.0, frame.y + 10.0);
    driver
        .pointer_down(window, x, y, PointerButton::Primary)
        .expect("press");
    driver
        .pointer_up(window, x, y, PointerButton::Primary)
        .expect("release");
    driver.run_for(QUIET);
    let responder = native.firstResponder().expect("a first responder");
    assert!(
        responder.downcast_ref::<NSTextView>().is_some(),
        "the log's text view keeps first responder, not {:?}",
        responder.class().name()
    );
}

/// The log's scroll view and text view, and the text view's frame size.
fn log_views(
    driver: &MacosTestDriver,
    id: WidgetId,
) -> (Retained<NSScrollView>, Retained<NSTextView>) {
    let scroll = driver
        .view(id)
        .expect("view")
        .downcast::<NSScrollView>()
        .expect("a log view is a scroll view");
    let text = scroll
        .documentView()
        .and_then(|v| v.downcast::<NSTextView>().ok())
        .expect("the scroll view holds a text view");
    (scroll, text)
}

fn long_line() -> String {
    let mut line: String = (0..60).map(|n| format!("word{n:02} ")).collect();
    line.push('\n');
    line
}

fn without_wrap_a_long_line_is_wider_than_the_view_and_scrolls_sideways() {
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).wrap(false));
    append(&mut driver, &action, &log, long_line());
    driver.pump(SETTLE);
    let (scroll, text) = log_views(&driver, id);
    let viewport = scroll.contentSize().width;
    let width = text.frame().size.width;
    assert!(scroll.hasHorizontalScroller(), "a horizontal scroller");
    assert!(
        width > viewport * 2.0,
        "the line is laid out on one line ({width} wide in a {viewport} viewport)"
    );
    // One line high: nothing wrapped.
    let one_line = text.font().expect("font").boundingRectForFont().size.height;
    let inset = text.textContainerInset().height * 2.0;
    assert!(
        text.frame().size.height < (one_line * 2.0 + inset).max(viewport),
        "one line high"
    );
    // The user can scroll it sideways.
    let clip = scroll.contentView();
    clip.scrollToPoint(objc2_foundation::NSPoint::new(100.0, 0.0));
    scroll.reflectScrolledClipView(&clip);
    assert!(
        scroll.documentVisibleRect().origin.x > 0.0,
        "scrolled sideways"
    );
}

fn by_default_a_long_line_wraps_at_the_views_width() {
    let (mut driver, action, log, id) = setup(LogView::new);
    append(&mut driver, &action, &log, long_line());
    driver.pump(SETTLE);
    let (scroll, text) = log_views(&driver, id);
    let viewport = scroll.contentSize().width;
    assert!(!scroll.hasHorizontalScroller());
    assert!(
        text.frame().size.width <= viewport + 1.0,
        "{} wide in a {viewport} viewport",
        text.frame().size.width
    );
}

fn a_sender_on_worker_threads_appends_through_the_waker() {
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).max_lines(500));
    let slot: Rc<RefCell<Option<aluminium_core::view::LogSender>>> = Rc::default();
    let (s, h) = (slot.clone(), log.clone());
    // Made in an event handler, as an app would.
    run(&mut driver, &action, move || {
        *s.borrow_mut() = Some(h.sender())
    });
    let sender = slot.borrow_mut().take().expect("a sender");
    let workers: Vec<_> = (0..4)
        .map(|t| {
            let sender = sender.clone();
            std::thread::spawn(move || {
                for i in 0..2_500 {
                    sender.append_line(format!("t{t} {i}"));
                }
            })
        })
        .collect();
    for w in workers {
        w.join().unwrap();
    }
    // Only the waker gets the text onto the UI thread: pump until it has.
    wait_for(&mut driver, "the lines, capped", |d| {
        d.log_line_count(id) == Some(500) && d.log_text(id).is_some_and(|t| t.ends_with(" 2499\n"))
    });
    let text = driver.log_text(id).expect("text");
    assert!(text.ends_with(" 2499\n"), "{}", &text[text.len() - 40..]);
    driver.pump(SETTLE);
    assert_eq!(driver.log_at_end(id), Some(true), "followed the tail");
}

/// More than one batch: the log's timer brings the rest, with no other
/// event to carry it.
fn a_flood_from_a_sender_arrives_over_several_batches() {
    let (mut driver, _action, log, id) = setup(LogView::new);
    let before = driver.log_stats(id).expect("log view");
    let sender = log.sender();
    let text = numbered(0, 100_000); // over 1 MiB
    let sent = text.clone();
    std::thread::spawn(move || sender.append(sent))
        .join()
        .unwrap();
    wait_for(&mut driver, "every line", |d| {
        d.log_line_count(id) == Some(100_000)
    });
    assert_eq!(driver.log_text(id).as_deref(), Some(text.as_str()));
    let edits = driver.log_stats(id).expect("log view").edits - before.edits;
    assert!(edits >= 4, "one edit per batch, not {edits}");
}

/// Scroll the log to `x`, keeping its vertical position.
fn scroll_sideways(scroll: &NSScrollView, x: f64) {
    let clip = scroll.contentView();
    clip.scrollToPoint(objc2_foundation::NSPoint::new(x, clip.bounds().origin.y));
    scroll.reflectScrolledClipView(&clip);
}

/// Following the tail moves the view down only: the column the user
/// scrolled to stays, for each append.
fn following_keeps_the_horizontal_offset_the_user_chose() {
    let (mut driver, action, log, id) = setup(|h| LogView::new(h).wrap(false));
    let lines = (0..50).map(|n| format!("{n} {}", long_line())).collect();
    append(&mut driver, &action, &log, lines);
    driver.pump(SETTLE);
    let (scroll, _) = log_views(&driver, id);
    assert_eq!(driver.log_at_end(id), Some(true), "follows the tail");
    scroll_sideways(&scroll, 150.0);
    for n in 0..3 {
        append(&mut driver, &action, &log, long_line());
        driver.pump(SETTLE);
        let after = scroll.documentVisibleRect().origin;
        assert_eq!(after.x, 150.0, "append {n} kept the column");
        assert_eq!(driver.log_at_end(id), Some(true), "append {n} followed");
    }
    // Scrolled up, the user is not pulled back, in either direction.
    // (Settled first: AppKit corrects its estimate of the height, and so
    // the offset, as it lays out the lines scrolled to.)
    driver.log_scroll_wheel(id, 400).expect("scroll up");
    driver.pump(SETTLE);
    let reading = driver.log_top_line(id);
    append(&mut driver, &action, &log, long_line());
    driver.run_for(QUIET);
    assert_eq!(driver.log_top_line(id), reading, "not pulled back");
    assert_eq!(driver.log_at_end(id), Some(false));
    assert_eq!(scroll.documentVisibleRect().origin.x, 150.0);
}

/// Text sent before the view is mounted, then the view mounted in a
/// window that is already open: it opens at the end and follows.
fn a_log_mounted_in_an_open_window_follows_its_held_text() {
    for wrap in [true, false] {
        let action: Action = Rc::default();
        let handle = LogHandle::new();
        let sender = handle.sender();
        let show: Rc<std::cell::Cell<Option<Signal<bool>>>> = Rc::default();
        let (a, h, s) = (action.clone(), handle.clone(), show.clone());
        let app = App::new().window(
            Window::new("Log", move || {
                let visible = signal(false);
                s.set(Some(visible));
                let (a, h) = (a.clone(), h.clone());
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
        let mut driver = driver(app);
        driver.pump(SETTLE);
        sender.append(numbered(0, 100));
        let visible = show.get().expect("built");
        run(&mut driver, &action, move || visible.set(true));
        let id = only(&driver, WidgetKind::LogView);
        driver.pump(SETTLE);
        assert_eq!(driver.log_line_count(id), Some(100));
        assert_eq!(
            driver.log_at_end(id),
            Some(true),
            "opened at the end (wrap {wrap})"
        );
        sender.append(numbered(100, 120));
        driver.pump(SETTLE);
        assert_eq!(driver.log_line_count(id), Some(120));
        assert_eq!(
            driver.log_at_end(id),
            Some(true),
            "and follows (wrap {wrap})"
        );
        // Still the user's to scroll.
        driver.log_scroll_wheel(id, 400).expect("scroll up");
        driver.pump(SETTLE);
        let reading = driver.log_top_line(id);
        sender.append(numbered(120, 140));
        driver.run_for(QUIET);
        assert_eq!(driver.log_top_line(id), reading, "not pulled back");
        assert_eq!(driver.log_at_end(id), Some(false));
    }
}
