//! Wave 5 Phase B1: appending to a log view from any thread
//! (`LogHandle::sender`), and the no-wrap option (`LogView::wrap`),
//! through the headless reference backend.

mod common;
use aluminium_core::headless::headless_capabilities;
use aluminium_core::runtime::PanicPolicy;
use aluminium_core::view::{LogHandle, LogSender, LogView};
use common::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Barrier};

/// A sender crosses threads and is shared between them.
const _: () = {
    const fn check<T: Send + Sync + Clone + 'static>() {}
    check::<LogSender>();
};

type Slot = Rc<RefCell<Option<LogSender>>>;

/// A window whose log view is built from a handle made in the build
/// closure (the app keeps no handle), and whose sender lands in `slot`.
fn log_app(slot: Slot, max_lines: u32) -> HeadlessUi {
    HeadlessUi::new(
        App::new()
            .quit_on_last_window_closed(false)
            .window(Window::new("Log", move || {
                let log = LogHandle::new();
                *slot.borrow_mut() = Some(log.sender());
                LogView::new(&log).max_lines(max_lines).into()
            })),
    )
}

/// What each `AppendText` carried in `batch`, and whether anything else
/// touched the log.
fn appends(batch: &[Mutation]) -> Vec<String> {
    batch
        .iter()
        .filter_map(|m| match m {
            Mutation::AppendText { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// Run 4 workers × 2,500 lines through cloned senders while the UI thread
/// drains as they go, then drain the rest. Returns the log's text.
fn four_workers(ui: &mut HeadlessUi, sender: &LogSender) -> String {
    const THREADS: usize = 4;
    const LINES: usize = 2_500;
    let start = Arc::new(Barrier::new(THREADS));
    let workers: Vec<_> = (0..THREADS)
        .map(|t| {
            let (sender, start) = (sender.clone(), start.clone());
            std::thread::spawn(move || {
                start.wait();
                for i in 0..LINES {
                    sender.append_line(format!("t{t} {i}"));
                }
            })
        })
        .collect();
    // Drain while the workers write, as a backend's waker would.
    while workers.iter().any(|w| !w.is_finished()) {
        ui.flush();
    }
    for w in workers {
        w.join().unwrap();
    }
    drain_all(ui);
    log_text(ui).to_owned()
}

/// Each worker's line numbers, in the order the log shows them.
fn per_thread(text: &str) -> Vec<Vec<usize>> {
    let mut seen = vec![Vec::new(); 4];
    for line in text.lines() {
        let (t, i) = line.split_once(' ').expect("`t<k> <i>`");
        let t: usize = t.trim_start_matches('t').parse().unwrap();
        seen[t].push(i.parse().unwrap());
    }
    seen
}

#[test]
fn four_threads_of_2500_lines_all_arrive_in_order() {
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 0);
    let sender = slot.borrow().clone().unwrap();
    let text = four_workers(&mut ui, &sender);
    assert_eq!(text.lines().count(), 10_000, "every line arrived");
    for (t, seen) in per_thread(&text).iter().enumerate() {
        assert_eq!(*seen, (0..2_500).collect::<Vec<_>>(), "thread {t} in order");
    }
    let log = ui.only(WidgetKind::LogView);
    assert!(ui.widgets[&log].chrome.follow_tail);
}

#[test]
fn senders_respect_the_line_cap_and_keep_the_newest_lines() {
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 1_000);
    let sender = slot.borrow().clone().unwrap();
    let text = four_workers(&mut ui, &sender);
    assert_eq!(text.lines().count(), 1_000, "capped");
    // What is left is the newest of each thread's lines, still in order
    // and without gaps, and ends with some thread's last line.
    for (t, seen) in per_thread(&text).iter().enumerate() {
        if let Some(&first) = seen.first() {
            assert_eq!(
                *seen,
                (first..2_500).collect::<Vec<_>>(),
                "thread {t} kept a tail"
            );
        }
    }
    assert!(text.ends_with(" 2499\n"), "follows to the newest line");
    let log = ui.only(WidgetKind::LogView);
    assert!(ui.widgets[&log].chrome.follow_tail);
}

#[test]
fn a_flood_crosses_the_protocol_as_at_most_the_capped_lines() {
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 100);
    let sender = slot.borrow().clone().unwrap();
    std::thread::spawn(move || {
        for i in 0..100_000 {
            sender.append_line(format!("line {i}"));
        }
    })
    .join()
    .unwrap();
    let batch = ui.core().flush();
    let sent = appends(&batch);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].lines().count(), 100, "trimmed before sending");
    assert!(sent[0].starts_with("line 99900\n"));
    ui.apply_mutations(batch);
}

#[test]
fn lines_sent_between_drains_cross_the_protocol_in_one_append() {
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 0);
    let sender = slot.borrow().clone().unwrap();
    let workers: Vec<_> = (0..4)
        .map(|t| {
            let sender = sender.clone();
            std::thread::spawn(move || {
                for i in 0..250 {
                    sender.append_line(format!("t{t} {i}"));
                }
            })
        })
        .collect();
    for w in workers {
        w.join().unwrap();
    }
    let batch = ui.core().flush();
    let sent = appends(&batch);
    assert_eq!(sent.len(), 1, "one drain, one AppendText");
    assert_eq!(sent[0].lines().count(), 1_000);
    ui.apply_mutations(batch);
}

#[test]
fn a_sender_outliving_its_view_is_a_no_op() {
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 0);
    let sender = slot.borrow_mut().take().unwrap();
    sender.append_line("while open");
    ui.flush();
    let log = ui.only(WidgetKind::LogView);
    assert_eq!(ui.widgets[&log].text, "while open\n");
    assert!(sender.is_alive());

    ui.request_close(WindowId(1));
    assert!(!ui.windows[&WindowId(1)].open);
    assert!(ui.core().handle().is_open(), "the app runs on");
    assert!(!sender.is_alive(), "the log went with its view");
    // From the UI thread and from a worker: nothing is queued, nothing
    // panics, and the next drain is empty.
    sender.append_line("after close");
    let s = sender.clone();
    std::thread::spawn(move || {
        s.append_many(["a", "b"]);
        s.clear();
    })
    .join()
    .unwrap();
    assert!(ui.core().flush().is_empty());
}

#[test]
fn a_sender_whose_log_goes_before_its_drain_runs_drops_the_text() {
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 0);
    let sender = slot.borrow_mut().take().unwrap();
    // Queued, then the view goes before the UI drains it.
    sender.append_line("queued");
    ui.request_close(WindowId(1));
    assert!(appends(&ui.core().flush()).is_empty());
    assert!(!sender.is_alive());
}

#[test]
fn raw_chunks_are_appended_without_added_line_breaks() {
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 0);
    let sender = slot.borrow().clone().unwrap();
    sender.append("chunk without a newline");
    sender.append(" continued\n");
    ui.flush();
    let log = ui.only(WidgetKind::LogView);
    assert_eq!(ui.widgets[&log].text, "chunk without a newline continued\n");
}

/// An app that keeps `handle` and shows its log while `show` is set.
fn toggled(handle: &LogHandle, show: Signal<bool>) -> HeadlessUi {
    let h = handle.clone();
    app(move || {
        let h = h.clone();
        Dyn::new(move || {
            if show.get() {
                LogView::new(&h).into()
            } else {
                Text::new("hidden").into()
            }
        })
        .into()
    })
}

fn log_text(ui: &HeadlessUi) -> &str {
    &ui.widgets[&ui.only(WidgetKind::LogView)].text
}

/// Run posted work and log timers until there are none.
fn drain_all(ui: &mut HeadlessUi) {
    ui.run_until_idle(std::time::Duration::from_secs(60))
        .unwrap();
}

/// Many batches' worth of numbered lines, and one batch's most bytes.
fn backlog() -> String {
    (0..100_000).map(|i| format!("line {i:06} é\n")).collect()
}
const BATCH: usize = 256 * 1024;

// ---- mounting and unmounting (coordinator ruling on #80) --------------------

#[test]
fn text_sent_while_a_kept_handles_view_is_gone_is_never_shown() {
    let handle = LogHandle::new();
    let show = signal(true);
    let mut ui = toggled(&handle, show);
    let sender = handle.sender();
    assert!(sender.is_alive());
    // Queued to the first view, which goes before the drain.
    sender.append_line("queued");
    show.set(false);
    drain_all(&mut ui);
    assert!(!sender.is_alive(), "dead though the handle is kept");
    for _ in 0..128 {
        sender.append("x".repeat(64 * 1024));
    }
    assert!(!ui.core().has_posted_work(), "nothing is queued");
    // Text appended on the UI thread is kept, as ever.
    handle.append("direct\n");

    // The same handle in a new view: its existing senders deliver again.
    show.set(true);
    drain_all(&mut ui);
    assert!(sender.is_alive());
    assert_eq!(log_text(&ui), "direct\n", "nothing is replayed");
    sender.append_line("again");
    drain_all(&mut ui);
    assert_eq!(log_text(&ui), "direct\nagain\n");
}

#[test]
fn closing_the_window_silences_senders_of_a_kept_handle() {
    let handle = LogHandle::new();
    let h = handle.clone();
    let mut ui = HeadlessUi::new(
        App::new()
            .quit_on_last_window_closed(false)
            .window(Window::new("Log", move || LogView::new(&h).into())),
    );
    let sender = handle.sender();
    assert!(sender.is_alive());
    ui.request_close(WindowId(1));
    assert!(!sender.is_alive());
    sender.append_line("late");
    assert!(!ui.core().has_posted_work());
}

#[test]
fn text_sent_before_the_first_mount_shows_its_newest_lines() {
    const HELD: usize = 1024 * 1024;
    let handle = LogHandle::new();
    let sender = handle.sender();
    assert!(sender.is_alive(), "held for the view to come");
    for i in 0..300_000 {
        sender.append_line(format!("line {i:06}")); // 12 bytes each
    }
    let mut ui = toggled(&handle, signal(true));
    drain_all(&mut ui);
    let text = log_text(&ui);
    assert!(
        (HELD / 2 - 12..=HELD).contains(&text.len()),
        "{}",
        text.len()
    );
    assert!(text.starts_with("line "), "from the start of a line");
    assert!(text.ends_with("line 299999\n"), "the newest");
}

#[test]
fn a_log_dropped_unmounted_ends_its_senders() {
    let handle = LogHandle::new();
    let sender = handle.sender();
    drop(handle);
    assert!(!sender.is_alive());
}

#[test]
fn a_view_converted_outside_any_scope_keeps_its_sender_once_mounted() {
    let log = LogHandle::new();
    let sender = log.sender();
    // Converted with no scope current; only the view holds the log.
    let view: View = LogView::new(&log).into();
    drop(log);
    let view = RefCell::new(Some(view));
    let mut ui = app(move || view.borrow_mut().take().expect("built once"));
    assert!(sender.is_alive());
    sender.append_line("delivered");
    ui.flush();
    assert_eq!(log_text(&ui), "delivered\n");
}

// ---- trimming ---------------------------------------------------------------

/// Text whose front was trimmed must not continue the log's last line.
fn trimmed_text_starts_its_own_line(lines_after: usize) {
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 1);
    let sender = slot.borrow().clone().unwrap();
    sender.append("old");
    drain_all(&mut ui);
    sender.append(" completion\n");
    for i in 0..lines_after {
        sender.append_line(format!("fresh {i}"));
    }
    drain_all(&mut ui);
    assert_eq!(log_text(&ui), format!("fresh {}\n", lines_after - 1));
}

#[test]
fn a_trim_in_the_drain_does_not_splice_lines() {
    // Two lines: under the producer's trim threshold of twice the cap.
    trimmed_text_starts_its_own_line(1);
}

#[test]
fn a_trim_while_sending_does_not_splice_lines() {
    trimmed_text_starts_its_own_line(50);
}

#[test]
fn held_text_cut_to_size_does_not_splice_into_direct_text() {
    let handle = LogHandle::new();
    handle.append("partial");
    let sender = handle.sender();
    sender.append(" rest\n".to_string() + &"0123456\n".repeat(200_000));
    let mut ui = toggled(&handle, signal(true));
    drain_all(&mut ui);
    assert!(log_text(&ui).starts_with("partial\n0123456\n"));
}

// ---- shutdown ---------------------------------------------------------------

/// After the first core ends as `end` does, a sender on a new one works.
fn a_new_core_gets_text_after(end: impl FnOnce(HeadlessUi, &LogSender)) {
    let handle = LogHandle::new();
    let sender = handle.sender();
    let first = toggled(&handle, signal(true));
    assert!(sender.is_alive());
    end(first, &sender);
    assert!(!sender.is_alive());
    sender.append_line("lost");

    let mut second = toggled(&handle, signal(true));
    assert!(sender.is_alive());
    drain_all(&mut second);
    assert_eq!(log_text(&second), "", "nothing from the first core");
    sender.append_line("old sender");
    handle.sender().append_line("new sender");
    drain_all(&mut second);
    assert_eq!(log_text(&second), "old sender\nnew sender\n");
}

#[test]
fn a_drain_abandoned_by_its_core_does_not_disable_later_senders() {
    a_new_core_gets_text_after(|ui, sender| {
        sender.append_line("queued, never drained");
        drop(ui);
    });
}

#[test]
fn a_drain_refused_by_its_core_does_not_disable_later_senders() {
    a_new_core_gets_text_after(|ui, sender| {
        drop(ui);
        sender.append_line("refused");
    });
}

// ---- cost per turn ----------------------------------------------------------

#[test]
fn many_sends_before_a_drain_cause_one_wake() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 0);
    let sender = slot.borrow().clone().unwrap();
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    ui.core().set_waker(move || {
        w.fetch_add(1, Ordering::SeqCst);
    });
    for round in 1..=2 {
        let s = sender.clone();
        std::thread::spawn(move || (0..1_000).for_each(|i| s.append_line(i.to_string())))
            .join()
            .unwrap();
        assert_eq!(wakes.load(Ordering::SeqCst), round, "one wake per drain");
        ui.flush();
    }
}

#[test]
fn a_backlog_is_appended_one_batch_per_frame_on_one_timer() {
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 0);
    let sender = slot.borrow().clone().unwrap();
    let text = backlog();
    sender.append(text.as_str());
    ui.flush();
    let (mut shown, mut frames) = (log_text(&ui).len(), 0);
    assert!(0 < shown && shown <= BATCH && log_text(&ui).ends_with('\n'));
    // Sent meanwhile: after the backlog, and without more batches.
    sender.append_line("last");
    while ui.has_timers() {
        assert_eq!(ui.next_timer_due(), Some(16), "one batch per frame");
        ui.flush();
        assert_eq!(log_text(&ui).len(), shown, "only the timer appends");
        ui.advance_timers(16);
        assert!(log_text(&ui).len() - shown <= BATCH);
        (shown, frames) = (log_text(&ui).len(), frames + 1);
    }
    assert_eq!(frames, text.len() / BATCH, "every frame had a batch");
    assert_eq!(log_text(&ui), text + "last\n");
    // Drained: later sends are posted again, with no timer.
    sender.append_line("later");
    ui.flush();
    assert!(log_text(&ui).ends_with("last\nlater\n") && !ui.has_timers());
}

#[test]
fn a_backlog_without_line_breaks_is_split_between_characters() {
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 0);
    let sender = slot.borrow().clone().unwrap();
    let text = "€".repeat(300_000);
    sender.append(text.as_str());
    ui.flush();
    assert!(log_text(&ui).len() <= BATCH);
    drain_all(&mut ui);
    assert_eq!(log_text(&ui), text);
}

#[test]
fn a_backend_without_timers_takes_a_backlog_at_once() {
    let handle = LogHandle::new();
    let h = handle.clone();
    let mut caps = headless_capabilities();
    caps.timers = false;
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("Log", move || LogView::new(&h).into())),
        caps,
    );
    handle.sender().append(backlog());
    ui.flush();
    assert_eq!(log_text(&ui), backlog());
    assert!(!ui.has_timers());
}

#[test]
fn destroying_the_view_mid_backlog_stops_its_timer() {
    let handle = LogHandle::new();
    let show = signal(true);
    let mut ui = toggled(&handle, show);
    let sender = handle.sender();
    sender.append(backlog());
    ui.flush();
    assert!(ui.has_timers());
    show.set(false);
    ui.flush();
    assert!(!ui.has_timers(), "stopped with the widget");
    show.set(true);
    ui.flush();
    assert_eq!(log_text(&ui), "", "the rest is not replayed");
    sender.append_line("again");
    drain_all(&mut ui);
    assert_eq!(log_text(&ui), "again\n");
}

#[test]
fn another_handle_on_the_widget_mid_backlog_stops_its_timer() {
    let first = LogHandle::new();
    let second = LogHandle::new();
    let use_second = signal(false);
    let (a, b) = (first.clone(), second.clone());
    let mut ui = app(move || {
        let (a, b) = (a.clone(), b.clone());
        Dyn::new(move || LogView::new(if use_second.get() { &b } else { &a }).into()).into()
    });
    let log = ui.only(WidgetKind::LogView);
    first.sender().append(backlog());
    ui.flush();
    assert!(ui.has_timers());
    use_second.set(true);
    ui.flush();
    assert_eq!(ui.only(WidgetKind::LogView), log, "the widget was reused");
    assert!(!ui.has_timers());
    assert!(!first.sender().is_alive() && second.sender().is_alive());
}

// ---- panics between batches --------------------------------------------------

/// A core with a log mid-backlog, where a closure posted behind the first
/// batch panicked.
fn panic_behind_a_batch(policy: PanicPolicy) -> (UiCore, LogHandle, Vec<Mutation>) {
    let handle = LogHandle::new();
    let h = handle.clone();
    let core = UiCore::new(App::new().window(Window::new("Log", move || LogView::new(&h).into())));
    core.set_capabilities(headless_capabilities());
    core.set_panic_policy(policy);
    core.init();
    handle.sender().append(backlog());
    core.handle()
        .run_on_ui(|| panic!("between batches"))
        .unwrap();
    let batch = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| core.flush()));
    let batch = match policy {
        PanicPolicy::Unwind => {
            assert!(batch.is_err());
            assert!(core.has_posted_work(), "asks for the turn it lost");
            core.wake()
        }
        _ => batch.expect("contained"),
    };
    (core, handle, batch)
}

#[test]
fn a_panic_between_batches_under_unwind_strands_nothing() {
    let (core, handle, mut batch) = panic_behind_a_batch(PanicPolicy::Unwind);
    handle.sender().append_line("sent later");
    let mut shown = String::new();
    let mut timer = None;
    for _ in 0..100 {
        for m in &batch {
            match m {
                Mutation::AppendText { text, .. } => shown.push_str(text),
                Mutation::StartTimer { id, .. } => {
                    assert!(timer.replace(*id).is_none(), "one timer");
                }
                Mutation::StopTimer { id } => assert_eq!(timer.take(), Some(*id)),
                _ => {}
            }
        }
        let Some(id) = timer else { break };
        batch = core.handle_event(Event::Tick { id });
    }
    assert_eq!(timer, None, "the timer stopped");
    assert_eq!(shown, backlog() + "sent later\n");
}

#[test]
fn a_panic_between_batches_under_quit_ends_the_senders() {
    let (core, handle, batch) = panic_behind_a_batch(PanicPolicy::Quit);
    assert_eq!(batch, [Mutation::Quit]);
    assert!(core.take_panic().is_some());
    let sender = handle.sender();
    assert!(!sender.is_alive());
    sender.append_line("late");
    assert!(!core.has_posted_work());
    assert!(core.flush().is_empty());
}

// ---- several cores, reused widgets --------------------------------------------

#[test]
fn closing_an_older_cores_window_leaves_a_newer_mount_alone() {
    let handle = LogHandle::new();
    let mut first = toggled(&handle, signal(true));
    let sender = handle.sender();
    sender.append(backlog());
    first.flush();
    assert!(first.has_timers());
    let mut second = toggled(&handle, signal(true));
    assert_eq!(
        first.only(WidgetKind::LogView),
        second.only(WidgetKind::LogView),
        "the same id in both cores"
    );
    first.flush();
    assert!(!first.has_timers(), "the first mount's timer stopped");
    first.request_close(WindowId(1));
    assert!(sender.is_alive());
    sender.append_line("still here");
    drain_all(&mut second);
    assert_eq!(log_text(&second), "still here\n");
}

/// A widget showing `shown`, rebound to a new handle holding trimmed text:
/// where that text starts.
fn rebound(shown: &str) -> String {
    let first = LogHandle::new();
    let second = LogHandle::new();
    let held = second.sender();
    held.append("cut\n".to_string() + &"x\n".repeat(600_000));
    let use_second = signal(false);
    let (a, b) = (first.clone(), second.clone());
    let mut ui = app(move || {
        let (a, b) = (a.clone(), b.clone());
        Dyn::new(move || LogView::new(if use_second.get() { &b } else { &a }).into()).into()
    });
    first.append(shown);
    ui.flush();
    use_second.set(true);
    drain_all(&mut ui);
    log_text(&ui)[..shown.len() + 3].to_owned()
}

#[test]
fn a_reused_widget_gets_a_line_break_only_after_an_unfinished_line() {
    assert_eq!(rebound("complete\n"), "complete\nx\nx");
    assert_eq!(rebound("partial"), "partial\nx\n");
}

#[test]
fn clear_empties_the_log_and_drops_earlier_queued_text() {
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 0);
    let sender = slot.borrow().clone().unwrap();
    sender.append_many(["one", "two"]);
    ui.flush();
    let log = ui.only(WidgetKind::LogView);
    assert_eq!(ui.widgets[&log].text, "one\ntwo\n");
    sender.append_line("dropped");
    sender.clear();
    sender.append_line("three");
    ui.flush();
    assert_eq!(ui.widgets[&log].text, "three\n");
}

#[test]
fn a_handle_clear_also_drops_text_its_senders_queued() {
    let handle = LogHandle::new();
    let h = handle.clone();
    let mut ui = app(move || LogView::new(&h).into());
    let sender = handle.sender();
    handle.append("shown\n");
    sender.append_line("queued");
    handle.clear();
    ui.flush();
    let log = ui.only(WidgetKind::LogView);
    assert_eq!(ui.widgets[&log].text, "");
    sender.append_line("after");
    ui.flush();
    assert_eq!(ui.widgets[&log].text, "after\n");
}

#[test]
fn senders_feed_the_composed_fallback_too() {
    let handle = LogHandle::new();
    let h = handle.clone();
    let mut caps = headless_capabilities();
    caps.log_view = false;
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("Log", move || LogView::new(&h).into())),
        caps,
    );
    let sender = handle.sender();
    std::thread::spawn(move || sender.append_many(["from a worker"]))
        .join()
        .unwrap();
    ui.flush();
    let label = ui.only(WidgetKind::Label);
    assert_eq!(ui.widgets[&label].text, "from a worker\n");
}

// ---- wrap -------------------------------------------------------------------

#[test]
fn a_log_view_wraps_unless_told_not_to() {
    let ui = app(|| LogView::new(&LogHandle::new()).into());
    let log = ui.only(WidgetKind::LogView);
    assert!(ui.widgets[&log].wrap, "wraps by default");

    let ui = app(|| LogView::new(&LogHandle::new()).wrap(false).into());
    let log = ui.only(WidgetKind::LogView);
    assert!(!ui.widgets[&log].wrap);
}

#[test]
fn a_composed_log_without_wrap_does_not_wrap_its_label() {
    let mut caps = headless_capabilities();
    caps.log_view = false;
    let ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("Log", || {
            LogView::new(&LogHandle::new()).wrap(false).into()
        })),
        caps,
    );
    let label = ui.only(WidgetKind::Label);
    assert!(!ui.widgets[&label].wrap);
}
