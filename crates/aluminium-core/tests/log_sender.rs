//! Wave 5 Phase B1: appending to a log view from any thread
//! (`LogHandle::sender`), and the no-wrap option (`LogView::wrap`),
//! through the headless reference backend.

mod common;
use aluminium_core::headless::headless_capabilities;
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

/// Flush until nothing is waiting; returns what each turn appended.
fn drain_all(ui: &mut HeadlessUi) -> Vec<String> {
    let mut sent = Vec::new();
    loop {
        let batch = ui.core().flush();
        sent.extend(appends(&batch));
        ui.apply_mutations(batch);
        if !ui.core().has_posted_work() {
            return sent;
        }
    }
}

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
fn text_sent_before_the_first_mount_is_held_to_its_newest_mebibyte() {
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
        text.len() <= HELD && text.len() > HELD - 12,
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
fn a_flood_is_spread_over_turns_and_other_work_runs_between() {
    const TURN: usize = 256 * 1024;
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 0);
    let sender = slot.borrow().clone().unwrap();
    let text: String = (0..100_000).map(|i| format!("line {i:06} é\n")).collect();
    sender.append(text.as_str());
    let other = signal(0);
    let set_other = ui.core().handle().setter(&other);
    set_other.set(1);

    let first = ui.core().flush();
    let sent = appends(&first);
    assert_eq!(sent.len(), 1, "one append per turn");
    assert!(sent[0].len() <= TURN && sent[0].ends_with('\n'));
    assert_eq!(other.get(), 1, "other posted work ran in the same turn");
    assert!(ui.core().has_posted_work(), "the rest asked for a turn");
    ui.apply_mutations(first);
    // Sent meanwhile: after the backlog.
    sender.append_line("last");
    let rest = drain_all(&mut ui);
    assert!(rest.len() >= text.len() / TURN);
    assert!(rest.iter().all(|t| t.len() <= TURN));
    assert_eq!(log_text(&ui), text + "last\n");
}

#[test]
fn a_flood_without_line_breaks_is_split_between_characters() {
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 0);
    let sender = slot.borrow().clone().unwrap();
    let text = "€".repeat(300_000);
    sender.append(text.as_str());
    assert!(drain_all(&mut ui).len() > 1);
    assert_eq!(log_text(&ui), text);
}

#[test]
fn a_log_takes_one_batch_per_turn_however_it_is_sent() {
    // Posted work that sends again runs in the same drain of the queue; its
    // text waits for the next turn.
    let slot = Slot::default();
    let mut ui = log_app(slot.clone(), 0);
    let sender = slot.borrow().clone().unwrap();
    sender.append_line("one");
    let s = sender.clone();
    ui.core()
        .handle()
        .run_on_ui(move || s.append_line("two"))
        .unwrap();
    let first = ui.core().flush();
    assert_eq!(appends(&first), ["one\n"]);
    ui.apply_mutations(first);
    drain_all(&mut ui);
    assert_eq!(log_text(&ui), "one\ntwo\n");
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
