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
    ui.flush();
    let log = ui.only(WidgetKind::LogView);
    ui.widgets[&log].text.clone()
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

#[test]
fn a_kept_handle_holds_sent_text_for_its_next_view() {
    let handle = LogHandle::new();
    let show = signal(true);
    let h = handle.clone();
    let mut ui = app(move || {
        let h = h.clone();
        Dyn::new(move || {
            if show.get() {
                LogView::new(&h).max_lines(2).into()
            } else {
                Text::new("hidden").into()
            }
        })
        .into()
    });
    let sender = handle.sender_for(&ui.core().handle());
    show.set(false);
    ui.flush();
    assert!(!ui.widgets.values().any(|w| w.kind == WidgetKind::LogView));
    assert!(sender.is_alive(), "the kept handle keeps the log");
    // Sent and drained while there is no view: kept, up to the cap.
    sender.append_many(["one", "two", "three"]);
    ui.flush();
    show.set(true);
    ui.flush();
    let log = ui.only(WidgetKind::LogView);
    assert_eq!(ui.widgets[&log].text, "two\nthree\n");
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
    let sender = handle.sender_for(&ui.core().handle());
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
    let sender = handle.sender_for(&ui.core().handle());
    std::thread::spawn(move || sender.append_many(["from a worker"]))
        .join()
        .unwrap();
    ui.flush();
    let label = ui.only(WidgetKind::Label);
    assert_eq!(ui.widgets[&label].text, "from a worker\n");
}

#[test]
fn sender_without_a_current_core_is_none() {
    assert!(LogHandle::new().try_sender().is_none());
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
