//! Background data (WS-3 Phase A2): posted work drains on every event,
//! signal setters for worker threads, and keyed lists with reactive rows.

use crate::headless::HeadlessUi;
use crate::prelude::*;
use crate::protocol::{Event, Mutation, Prop, WidgetId, WidgetKind};
use crate::reactive::{create_scope, dispose_scope};
use crate::runtime::tree::Op;
use crate::runtime::{SetterError, UiCore};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

/// A setter crosses threads whenever its value type can.
#[allow(dead_code)]
fn setter_is_send_sync_clone() {
    fn check<T: Send + Sync + Clone + 'static>() {}
    check::<SignalSetter<i32>>();
    check::<SignalSetter<Vec<String>>>();
}

/// The id of the first timer a batch starts.
fn started_timer(batch: &[Mutation]) -> u64 {
    batch
        .iter()
        .find_map(|m| match m {
            Mutation::StartTimer { id, .. } => Some(*id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no timer started: {batch:?}"))
}

/// The widget showing `text` in a batch.
fn created_with_text(batch: &[Mutation], text: &str) -> WidgetId {
    batch
        .iter()
        .find_map(|m| match m {
            Mutation::Create { id, props, .. }
                if props.iter().any(|p| *p == Prop::Text(text.into())) =>
            {
                Some(*id)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no widget shows {text:?}: {batch:?}"))
}

/// The last text a batch sets on `id`.
fn text_set(batch: &[Mutation], id: WidgetId) -> Option<String> {
    batch.iter().rev().find_map(|m| match m {
        Mutation::SetProp {
            id: target,
            prop: Prop::Text(text),
        } if *target == id => Some(text.clone()),
        _ => None,
    })
}

/// A window with a label bound to `text` and a 1-second interval (which
/// does nothing itself), handing out a setter for `text` from its build.
fn ticking_app(text: Signal<String>, slot: Rc<RefCell<Option<SignalSetter<String>>>>) -> App {
    App::new().window(Window::new("main", move || {
        *slot.borrow_mut() = Some(text.setter());
        interval(1000, || {}).detach();
        Text::dynamic(move || text.get()).into()
    }))
}

// ---------------------------------------------------------------------------
// Task 1: drain on every dispatch

/// With no waker installed (a backend whose waker lands late), a post is
/// still applied by the next event: here a timer tick.
#[test]
fn posts_apply_after_a_tick_with_no_waker() {
    let text = signal(String::from("idle"));
    let slot = Rc::default();
    let core = UiCore::new(ticking_app(text, Rc::clone(&slot)));
    let init = core.init();
    let timer = started_timer(&init);
    let label = created_with_text(&init, "idle");
    let setter = slot.borrow().clone().unwrap();
    std::thread::spawn(move || setter.set("from worker".into()))
        .join()
        .unwrap();
    assert!(core.has_posted_work());
    let batch = core.handle_event(Event::Tick { id: timer });
    assert_eq!(
        text_set(&batch, label).as_deref(),
        Some("from worker"),
        "the tick's batch carries the post: {batch:?}"
    );
    assert!(!core.has_posted_work());
}

/// Input events drain too, after the handler: the handler's write and the
/// post land in the same batch, the post last.
#[test]
fn posts_apply_after_an_input_event() {
    let text = signal(String::from("idle"));
    let core = UiCore::new(App::new().window(Window::new("main", move || {
        Column::new()
            .child(Text::dynamic(move || text.get()))
            .child(Button::new("go").on_click(move || text.set("clicked".into())))
            .into()
    })));
    let init = core.init();
    let label = created_with_text(&init, "idle");
    let button = created_with_text(&init, "go");
    let setter = core.handle().setter(&text);
    std::thread::spawn(move || setter.set("posted".into()))
        .join()
        .unwrap();
    let batch = core.handle_event(Event::Clicked { id: button });
    assert_eq!(text_set(&batch, label).as_deref(), Some("posted"));
    assert_eq!(text.get_untracked(), "posted");
}

/// An event the core ignores (a resize to the current size) still returns
/// the mutations of the posts it drained.
#[test]
fn an_ignored_event_still_returns_drained_posts() {
    let text = signal(String::from("idle"));
    let core = UiCore::new(App::new().window(Window::new("main", move || {
        Text::dynamic(move || text.get()).into()
    })));
    let init = core.init();
    let label = created_with_text(&init, "idle");
    let (window, width, height) = init
        .iter()
        .find_map(|m| match m {
            Mutation::CreateWindow {
                window,
                width,
                height,
                ..
            } => Some((*window, *width, *height)),
            _ => None,
        })
        .unwrap();
    let resize = Event::WindowResized {
        window,
        width,
        height,
    };
    assert!(
        core.handle_event(resize.clone()).is_empty(),
        "a no-op resize"
    );
    core.handle().setter(&text).set("posted".into());
    let batch = core.handle_event(resize);
    assert_eq!(text_set(&batch, label).as_deref(), Some("posted"));
}

/// One event runs at most the drain budget; the rest asks for a rewake and
/// runs on the next event.
#[test]
fn an_event_drains_within_the_budget_and_rewakes_for_the_rest() {
    let text = signal(String::new());
    let slot = Rc::default();
    let core = UiCore::new(ticking_app(text, Rc::clone(&slot)));
    let timer = started_timer(&core.init());
    let ran = Arc::new(AtomicUsize::new(0));
    let handle = core.handle();
    for _ in 0..100 {
        let ran = ran.clone();
        handle
            .run_on_ui(move || {
                ran.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap();
    }
    let wakes = Arc::new(AtomicUsize::new(0));
    {
        let wakes = wakes.clone();
        core.set_waker(move || {
            wakes.fetch_add(1, Ordering::SeqCst);
        });
    }
    assert_eq!(wakes.swap(0, Ordering::SeqCst), 1, "work was waiting");
    let _ = core.handle_event(Event::Tick { id: timer });
    assert_eq!(ran.load(Ordering::SeqCst), 64);
    assert_eq!(wakes.load(Ordering::SeqCst), 1, "a rewake for the rest");
    let _ = core.handle_event(Event::Tick { id: timer });
    assert_eq!(ran.load(Ordering::SeqCst), 100);
    assert!(!core.has_posted_work());
}

// ---------------------------------------------------------------------------
// Task 2: signal setters

/// A worker updates a label through a setter made with `Signal::setter`
/// while the window was built.
#[test]
fn a_worker_updates_a_label_through_a_setter() {
    let text = signal(String::from("loading"));
    let slot: Rc<RefCell<Option<SignalSetter<String>>>> = Rc::default();
    let mut ui = HeadlessUi::new(ticking_app(text, Rc::clone(&slot)));
    let setter = slot.borrow().clone().unwrap();
    std::thread::spawn(move || {
        for n in 1..=3 {
            setter.set(format!("page {n}"));
        }
    })
    .join()
    .unwrap();
    assert!(ui.has_text("loading"), "nothing applies before a drain");
    ui.advance_timers(1000);
    assert!(ui.has_text("page 3"), "texts: {:?}", ui.texts());
}

/// Each worker's writes apply in its own order, whatever the interleaving.
#[test]
fn many_workers_keep_their_order_per_thread() {
    const WORKERS: usize = 4;
    const WRITES: usize = 200;
    let core = UiCore::new(App::new());
    core.init();
    let log = signal(Vec::<(usize, usize)>::new());
    let setter = core.handle().setter(&log);
    let workers: Vec<_> = (0..WORKERS)
        .map(|w| {
            let setter = setter.clone();
            std::thread::spawn(move || {
                for n in 0..WRITES {
                    setter.update(move |log| log.push((w, n)));
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    // No waker: each flush drains one budget's worth.
    while core.has_posted_work() {
        core.flush();
    }
    let log = log.get_untracked();
    assert_eq!(log.len(), WORKERS * WRITES);
    for w in 0..WORKERS {
        let seen: Vec<usize> = log.iter().filter(|(t, _)| *t == w).map(|e| e.1).collect();
        assert_eq!(seen, (0..WRITES).collect::<Vec<_>>(), "worker {w}");
    }
}

/// A setter never keeps its signal alive: once the signal's scope is
/// disposed, `try_set` reports it and a write already posted does nothing.
#[test]
fn a_disposed_signal_is_ignored() {
    let core = UiCore::new(App::new());
    core.init();
    let (scope, value) = create_scope(|| signal(0));
    let setter = core.handle().setter(&value);
    assert!(setter.is_alive());
    // Posted while alive, disposed before the drain.
    setter.set(1);
    dispose_scope(scope);
    assert!(!setter.is_alive());
    assert_eq!(setter.try_set(2), Err(SetterError::Disposed));
    let worker = setter.clone();
    let result = std::thread::spawn(move || worker.try_update(|v| *v += 1))
        .join()
        .unwrap();
    assert_eq!(result, Err(SetterError::Disposed));
    // The racing write is dropped on the UI thread, without a panic, and
    // does not touch whatever reuses the slot.
    let reused = signal(10);
    let batch = core.flush();
    assert!(
        !batch.iter().any(|m| matches!(m, Mutation::Quit)),
        "the stale write must not quit the app: {batch:?}"
    );
    assert_eq!(core.take_panic(), None);
    assert!(core.handle().is_open());
    assert_eq!(reused.get_untracked(), 10);
    assert!(!core.has_posted_work());
    // The core is still serving: a later valid post runs.
    core.handle().setter(&reused).set(11);
    core.flush();
    assert_eq!(reused.get_untracked(), 11);
    // A setter made for an already-disposed signal is inert.
    let late = core.handle().setter(&value);
    assert_eq!(late.try_set(3), Err(SetterError::Disposed));
}

/// After the core is gone, writes report `Closed`.
#[test]
fn a_setter_outliving_its_core_reports_closed() {
    let value = signal(0);
    let setter = {
        let core = UiCore::new(App::new());
        core.init();
        core.handle().setter(&value)
    };
    assert!(!setter.is_alive());
    assert_eq!(setter.try_set(1), Err(SetterError::Closed));
    setter.set(2); // ignored
    assert_eq!(value.get_untracked(), 0);
}

/// `Signal::setter` needs a current core; `try_setter` says when there is
/// none.
#[test]
fn signal_setter_sugar_needs_a_current_core() {
    let value = signal(0);
    assert!(value.try_setter().is_none());
    let made = Rc::new(Cell::new(false));
    let core = UiCore::new(App::new().window(Window::new("main", {
        let made = made.clone();
        move || {
            made.set(value.try_setter().is_some());
            Column::new().into()
        }
    })));
    core.init();
    assert!(made.get());
}

// ---------------------------------------------------------------------------
// Task 3: keyed lists with reactive rows

#[derive(Clone, PartialEq, Debug)]
struct Job {
    id: u32,
    name: String,
}

fn job(id: u32, name: &str) -> Job {
    Job {
        id,
        name: name.into(),
    }
}

fn jobs_list(jobs: Signal<Vec<Job>>, renders: Rc<Cell<usize>>) -> View {
    list_keyed_with(
        move || jobs.get(),
        |job: &Job| job.id,
        move |row: Memo<Job>| {
            renders.set(renders.get() + 1);
            Text::dynamic(move || row.with(|j| j.name.clone())).into()
        },
    )
}

fn count(batch: &[Mutation], pick: impl Fn(&Mutation) -> bool) -> usize {
    batch.iter().filter(|m| pick(m)).count()
}

/// A field change on an item whose key is stable updates only that row's
/// label: no row is rendered again, nothing created or destroyed.
#[test]
fn a_stable_rows_field_change_updates_only_its_label() {
    let jobs = signal(vec![job(1, "a"), job(2, "b"), job(3, "c")]);
    let renders = Rc::new(Cell::new(0));
    let core = UiCore::new(App::new().window(Window::new("main", {
        let renders = renders.clone();
        move || jobs_list(jobs, renders.clone())
    })));
    let init = core.init();
    let b = created_with_text(&init, "b");
    assert_eq!(renders.get(), 3);
    jobs.update(|v| v[1].name = "b2".into());
    let batch = core.flush();
    assert_eq!(text_set(&batch, b).as_deref(), Some("b2"), "{batch:?}");
    assert_eq!(
        count(&batch, |m| matches!(
            m,
            Mutation::Create { .. } | Mutation::Destroy { .. }
        )),
        0,
        "{batch:?}"
    );
    assert_eq!(
        count(&batch, |m| matches!(m, Mutation::SetProp { .. })),
        1,
        "only b's label: {batch:?}"
    );
    assert_eq!(renders.get(), 3, "no row rendered again");
}

/// 500 rows, one item changes: one `SetProp`, no structural mutation and no
/// re-render. (`list_keyed` would re-render all 500 rows to find it.)
#[test]
fn one_change_in_500_rows_costs_one_set_prop() {
    let jobs = signal(
        (0..500)
            .map(|i| job(i, &format!("job {i}")))
            .collect::<Vec<_>>(),
    );
    let renders = Rc::new(Cell::new(0));
    let core = UiCore::new(App::new().window(Window::new("main", {
        let renders = renders.clone();
        move || jobs_list(jobs, renders.clone())
    })));
    let init = core.init();
    assert_eq!(renders.get(), 500);
    let target = created_with_text(&init, "job 250");
    jobs.update(|v| v[250].name = "job 25X".into()); // same width
    let batch = core.flush();
    assert_eq!(text_set(&batch, target).as_deref(), Some("job 25X"));
    assert_eq!(batch.len(), 1, "exactly one mutation: {batch:?}");
    assert_eq!(renders.get(), 500);
}

/// Structure still follows the keys: an insert mounts one row, a removal
/// destroys one, a reorder keeps widgets, and every row shows its own item
/// afterwards (each memo stays bound to its key).
#[test]
fn reactive_rows_follow_inserts_removals_and_reorders() {
    let jobs = signal(vec![job(1, "a"), job(2, "b"), job(3, "c")]);
    let renders = Rc::new(Cell::new(0));
    let mut ui = HeadlessUi::new(App::new().window(Window::new("main", {
        let renders = renders.clone();
        move || jobs_list(jobs, renders.clone())
    })));
    let (a, c) = (ui.find_by_text("a").unwrap(), ui.find_by_text("c").unwrap());
    jobs.update(|v| {
        v.reverse();
        v.retain(|j| j.id != 2);
        v.insert(1, job(4, "d"));
    });
    ui.flush();
    assert_eq!(ui.find_by_text("a"), Some(a), "kept identity");
    assert_eq!(ui.find_by_text("c"), Some(c), "kept identity");
    assert!(ui.find_by_text("b").is_none());
    assert!(ui.has_text("d"));
    assert!(ui.widget(c).frame.y < ui.widget(a).frame.y);
    // The surviving rows' memos still track their own items.
    jobs.update(|v| v.iter_mut().for_each(|j| j.name.push('!')));
    ui.flush();
    for name in ["c!", "d!", "a!"] {
        assert!(ui.has_text(name), "texts: {:?}", ui.texts());
    }
    assert_eq!(ui.find_by_text("a!"), Some(a));
}

/// A removed row's memo is disposed before anything can read it, even when
/// the row also depends on a signal written in the same batch.
#[test]
fn removing_a_row_while_its_other_dependency_changes_is_safe() {
    let jobs = signal(vec![job(1, "a"), job(2, "b")]);
    let suffix = signal(String::new());
    let mut ui = HeadlessUi::new(App::new().window(Window::new("main", move || {
        list_keyed_with(
            move || jobs.get(),
            |job: &Job| job.id,
            move |row: Memo<Job>| {
                Text::dynamic(move || format!("{}{}", row.with(|j| j.name.clone()), suffix.get()))
                    .into()
            },
        )
    })));
    batch(|| {
        jobs.update(|v| v.retain(|j| j.id != 1));
        suffix.set("?".into());
    });
    ui.flush();
    assert_eq!(ui.texts(), vec!["b?".to_string()]);
}

/// Duplicate keys pair up in order, and each duplicate's memo tracks its own
/// item.
#[test]
fn duplicate_keys_pair_up_in_order() {
    let jobs = signal(vec![job(1, "x"), job(1, "y")]);
    let renders = Rc::new(Cell::new(0));
    let mut ui = HeadlessUi::new(App::new().window(Window::new("main", {
        let renders = renders.clone();
        move || jobs_list(jobs, renders.clone())
    })));
    let y = ui.find_by_text("y").unwrap();
    jobs.update(|v| v[1].name = "y2".into());
    ui.flush();
    assert_eq!(ui.find_by_text("y2"), Some(y));
    assert!(ui.has_text("x"));
    assert_eq!(renders.get(), 2);
}

// ---------------------------------------------------------------------------
// Review reproductions (Astra review of 23714d8)

/// The button labelled "go" in a batch.
fn go_button(batch: &[Mutation]) -> WidgetId {
    created_with_text(batch, "go")
}

/// Finding 1: a row's cleanup may read its memo when the row is removed.
#[test]
fn a_removed_rows_cleanup_can_read_its_memo() {
    let ids = signal(vec![1, 2]);
    let core = UiCore::new(App::new().window(Window::new("main", move || {
        Column::new()
            .child(list_keyed_with(
                move || ids.get(),
                |id: &i32| *id,
                |row: Memo<i32>| {
                    on_cleanup(move || {
                        let _ = row.get();
                    });
                    Text::dynamic(move || row.get().to_string()).into()
                },
            ))
            .child(Button::new("go").on_click(move || ids.set(vec![2])))
            .into()
    })));
    let id = go_button(&core.init());
    let batch = core.handle_event(Event::Clicked { id });
    assert_eq!(core.take_panic(), None, "the click returned {batch:?}");
    assert!(!batch.iter().any(|m| matches!(m, Mutation::Quit)));
}

/// Finding 2: when every key is replaced, the new key gets a new widget.
#[test]
fn replacing_every_key_mounts_fresh_widgets() {
    let ids = signal(vec![1]);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("main", move || {
        list_keyed_with(
            move || ids.get(),
            |id: &i32| *id,
            |_| TextInput::new().into(),
        )
    })));
    let first = ui.only(WidgetKind::TextInput);
    ui.focus(first);
    ids.set(vec![2]);
    ui.flush();
    let second = ui.only(WidgetKind::TextInput);
    assert_ne!(first, second, "the new key reused the old key's widget");
}

/// Finding 2, through IME: a composition started in key 1's input cannot
/// commit into key 2's record.
#[test]
fn a_commit_from_a_replaced_key_does_not_write_the_new_record() {
    let ids = signal(vec![1]);
    let commits = signal(Vec::<(i32, String)>::new());
    let mut ui = HeadlessUi::new(App::new().window(Window::new("main", move || {
        list_keyed_with(
            move || ids.get(),
            |id: &i32| *id,
            move |row: Memo<i32>| {
                TextInput::new()
                    .text(move || format!("initial {}", row.get()))
                    .on_input(move |text| commits.update(|v| v.push((row.get_untracked(), text))))
                    .into()
            },
        )
    })));
    let first = ui.only(WidgetKind::TextInput);
    ui.focus(first);
    ui.compose_text(first, "marked");
    ids.set(vec![2]);
    ui.flush();
    let second = ui.only(WidgetKind::TextInput);
    if ui.widget(second).composing {
        ui.commit_text(second, "committed");
    }
    assert!(
        !commits.get().contains(&(2, "committed".to_string())),
        "commits = {:?}",
        commits.get()
    );
}

/// `list_keyed` shares the reconciler: once it has key memory, a full
/// replacement destroys the old rows rather than reusing them by position.
#[test]
fn list_keyed_replacing_every_key_mounts_fresh_widgets() {
    let ids = signal(vec![1]);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("main", move || {
        list_keyed(
            move || ids.get(),
            |id: &i32| *id,
            |_, _| TextInput::new().into(),
        )
    })));
    let first = ui.only(WidgetKind::TextInput);
    ids.set(vec![2]);
    ui.flush();
    assert_ne!(ui.only(WidgetKind::TextInput), first);
}

/// Finding 3: a row that reads its memo while it builds rebuilds alone.
#[test]
fn an_eager_memo_read_rebuilds_only_its_row() {
    let items = signal(vec![(1, "a"), (2, "b"), (3, "c")]);
    let renders = Rc::new(Cell::new(0));
    let mut ui = HeadlessUi::new(App::new().window(Window::new("main", {
        let renders = renders.clone();
        move || {
            let renders = renders.clone();
            list_keyed_with(
                move || items.get(),
                |item: &(i32, &str)| item.0,
                move |row: Memo<(i32, &str)>| {
                    renders.set(renders.get() + 1);
                    Text::new(row.get().1).into()
                },
            )
        }
    })));
    assert_eq!(renders.get(), 3);
    items.update(|v| v[1].1 = "B");
    ui.flush();
    assert!(ui.has_text("B"), "texts: {:?}", ui.texts());
    assert_eq!(renders.get(), 4, "only the changed row renders again");
}

/// Finding 3, with state: changing row 2's label keeps row 1's draft.
#[test]
fn an_eager_label_change_in_one_row_keeps_another_rows_draft() {
    let items = signal(vec![(1, "a"), (2, "b")]);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("main", move || {
        list_keyed_with(
            move || items.get(),
            |item: &(i32, &str)| item.0,
            move |row: Memo<(i32, &str)>| {
                let (id, name) = row.get();
                let draft = signal(String::new());
                Column::new()
                    .child(Text::new(name))
                    .child(TextInput::new().test_id(id.to_string()).bind(draft))
                    .into()
            },
        )
    })));
    let first = ui.find_by_test_id("1").unwrap();
    ui.type_text(first, "keep this draft");
    items.update(|v| v[1].1 = "B");
    ui.flush();
    assert_eq!(ui.widget(first).text, "keep this draft");
    assert!(ui.has_text("B"));
}

/// Finding 3: the 500-row count with rows that read their memo eagerly.
#[test]
fn one_change_in_500_eager_rows_costs_one_set_prop() {
    let jobs = signal(
        (0..500)
            .map(|i| job(i, &format!("job {i}")))
            .collect::<Vec<_>>(),
    );
    let renders = Rc::new(Cell::new(0));
    let core = UiCore::new(App::new().window(Window::new("main", {
        let renders = renders.clone();
        move || {
            let renders = renders.clone();
            list_keyed_with(
                move || jobs.get(),
                |job: &Job| job.id,
                move |row: Memo<Job>| {
                    renders.set(renders.get() + 1);
                    Text::new(row.get().name).into()
                },
            )
        }
    })));
    let init = core.init();
    assert_eq!(renders.get(), 500);
    let target = created_with_text(&init, "job 250");
    jobs.update(|v| v[250].name = "job 25X".into()); // same width
    let batch = core.flush();
    assert_eq!(text_set(&batch, target).as_deref(), Some("job 25X"));
    assert_eq!(batch.len(), 1, "exactly one mutation: {batch:?}");
    assert_eq!(renders.get(), 501, "one row rendered again");
}

/// A window whose "go" button runs `on_click` with the live core at hand,
/// for handlers that dispatch a nested event.
fn nesting_app(live: Rc<RefCell<Option<UiCore>>>, on_click: impl Fn(&UiCore) + 'static) -> App {
    let on_click = Rc::new(on_click);
    App::new().window(Window::new("main", move || {
        let (live, on_click) = (live.clone(), on_click.clone());
        Button::new("go")
            .on_click(move || {
                let core = live.borrow().clone().expect("the live core");
                on_click(&core);
            })
            .into()
    }))
}

/// Finding 4: a nested dispatch does not drain, so an accepted setter
/// write is not lost while the outer handler borrows the signal.
#[test]
fn a_nested_dispatch_preserves_an_accepted_setter_write() {
    let s = signal(0);
    let live: Rc<RefCell<Option<UiCore>>> = Rc::default();
    let core = UiCore::new(nesting_app(live.clone(), move |core| {
        s.update(|v| {
            *v = 1;
            let _ = core.handle_event(Event::Tick { id: 999 });
        });
    }));
    let id = go_button(&core.init());
    *live.borrow_mut() = Some(core.clone());
    core.handle().setter(&s).try_set(2).unwrap();
    let _ = core.handle_event(Event::Clicked { id });
    live.borrow_mut().take();
    assert_eq!(s.get_untracked(), 2);
    assert_eq!(core.take_panic(), None);
}

/// Finding 4: posted work run after a nested ops-client event has no
/// window, not the outer click's.
#[test]
fn a_nested_client_dispatch_does_not_lend_posts_the_outer_window() {
    let live: Rc<RefCell<Option<UiCore>>> = Rc::default();
    let timer = Rc::new(Cell::new(0u64));
    let saw_window = Arc::new(AtomicBool::new(false));
    let core = UiCore::new(nesting_app(live.clone(), {
        let (timer, saw) = (timer.clone(), saw_window.clone());
        move |core| {
            let saw = saw.clone();
            core.handle()
                .run_on_ui(move || {
                    saw.store(
                        try_set_window_appearance(WindowAppearance::Dark).is_ok(),
                        Ordering::SeqCst,
                    );
                })
                .unwrap();
            let _ = core.handle_event(Event::Tick { id: timer.get() });
        }
    }));
    let id = go_button(&core.init());
    *live.borrow_mut() = Some(core.clone());
    core.apply_ops(&[Op::StartTimer {
        id: 123,
        ms: 100,
        repeat: true,
    }])
    .unwrap();
    timer.set(started_timer(&core.flush()));
    let _ = core.handle_event(Event::Clicked { id });
    live.borrow_mut().take();
    assert!(!saw_window.load(Ordering::SeqCst));
}

/// A post that panics during a click's drain quits, and the work behind it
/// is dropped.
#[test]
fn a_posted_panic_on_click_quits_and_drops_the_remaining_work() {
    let core = UiCore::new(App::new().window(Window::new("main", || Button::new("go").into())));
    let id = go_button(&core.init());
    let ran = Arc::new(AtomicUsize::new(0));
    core.handle()
        .run_on_ui(|| panic!("posted failure"))
        .unwrap();
    {
        let ran = ran.clone();
        core.handle()
            .run_on_ui(move || {
                ran.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap();
    }
    let batch = core.handle_event(Event::Clicked { id });
    assert!(matches!(batch.as_slice(), [Mutation::Quit]), "{batch:?}");
    assert_eq!(core.take_panic().as_deref(), Some("posted failure"));
    assert!(!core.handle().is_open());
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

/// Finding 4: a nested event does not spend a second budget in one backend
/// turn.
#[test]
fn a_nested_tick_does_not_spend_a_second_budget() {
    let live: Rc<RefCell<Option<UiCore>>> = Rc::default();
    let core = UiCore::new(nesting_app(live.clone(), |core| {
        let _ = core.handle_event(Event::Tick { id: 999 });
    }));
    let id = go_button(&core.init());
    *live.borrow_mut() = Some(core.clone());
    let ran = Arc::new(AtomicUsize::new(0));
    for _ in 0..150 {
        let ran = ran.clone();
        core.handle()
            .run_on_ui(move || {
                ran.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap();
    }
    let _ = core.handle_event(Event::Clicked { id });
    live.borrow_mut().take();
    assert_eq!(ran.load(Ordering::SeqCst), 64);
}

/// Finding 4: a panicking post reaches the backend-facing caller as
/// `[Quit]`, not a nested caller that discards it.
#[test]
fn a_nested_tick_cannot_hide_a_panicking_post_from_the_backend() {
    let live: Rc<RefCell<Option<UiCore>>> = Rc::default();
    let core = UiCore::new(nesting_app(live.clone(), |core| {
        let _ = core.handle_event(Event::Tick { id: 999 });
    }));
    let id = go_button(&core.init());
    *live.borrow_mut() = Some(core.clone());
    core.handle().run_on_ui(|| panic!("queued panic")).unwrap();
    let batch = core.handle_event(Event::Clicked { id });
    live.borrow_mut().take();
    assert_eq!(core.take_panic().as_deref(), Some("queued panic"));
    assert!(
        batch.iter().any(|m| matches!(m, Mutation::Quit)),
        "outer batch: {batch:?}"
    );
}

/// Finding 5: a setter cannot be made off the UI thread.
#[test]
fn a_setter_made_off_the_ui_thread_panics_at_construction() {
    let core = UiCore::new(App::new());
    core.init();
    let handle = core.handle();
    let result = std::thread::spawn(move || {
        let local = signal(7);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle.setter(&local)))
            .map(|_| ())
            .map_err(|payload| crate::runtime::panic::message(&*payload))
    })
    .join()
    .unwrap();
    let message = result.expect_err("a setter for another thread's signal");
    assert!(message.contains("UI thread"), "{message}");
}

/// Writes racing the last core's drop either land before it or report
/// `Closed`; none reaches the signal after the core is gone.
#[test]
fn writes_racing_the_last_cores_drop_report_closed() {
    use std::sync::Barrier;
    for _ in 0..40 {
        let core = UiCore::new(App::new());
        core.init();
        let s = signal(0);
        let setter = core.handle().setter(&s);
        let barrier = Arc::new(Barrier::new(2));
        let worker = {
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                let _ = setter.try_set(1);
                barrier.wait();
                setter.try_set(2)
            })
        };
        barrier.wait();
        drop(core);
        barrier.wait();
        assert_eq!(worker.join().unwrap(), Err(SetterError::Closed));
        assert_eq!(s.get_untracked(), 0);
    }
}

// ---------------------------------------------------------------------------
// Review reproductions, round 2 (Astra review of 9ead62f)

/// Holds a row's memo and reads it when dropped, as a handler's captured
/// resource might.
struct RowResource {
    row: Memo<u32>,
    released: Rc<Cell<Option<u32>>>,
}

impl Drop for RowResource {
    fn drop(&mut self) {
        self.released.set(Some(self.row.get_untracked()));
    }
}

/// A removed row's handlers are dropped while its memo is still alive.
#[test]
fn removing_a_row_drops_its_handlers_while_its_memo_is_alive() {
    let rows = signal(vec![1u32]);
    let released = Rc::new(Cell::new(None));
    let core = UiCore::new(App::new().window(Window::new("main", {
        let released = released.clone();
        move || {
            let released = released.clone();
            Column::new()
                .child(list_keyed_with(
                    move || rows.get(),
                    |key: &u32| *key,
                    move |row: Memo<u32>| {
                        let resource = RowResource {
                            row,
                            released: released.clone(),
                        };
                        Button::new("edit")
                            .on_click(move || {
                                std::hint::black_box(&resource);
                            })
                            .into()
                    },
                ))
                .child(Button::new("go").on_click(move || rows.set(Vec::new())))
                .into()
        }
    })));
    let id = go_button(&core.init());
    let batch = core.handle_event(Event::Clicked { id });
    assert_eq!(core.take_panic(), None, "the removal returned {batch:?}");
    assert_eq!(released.get(), Some(1));
}

/// The frames of two button rows styled by `mode`, under `list_keyed_with`
/// (`reactive`) or `list_keyed`, in a `w`×`h` window.
fn row_frames(reactive: bool, mode: u32, w: f32, h: f32) -> Vec<crate::protocol::Rect> {
    use crate::style::{Align, Dim, Style};
    let ui = HeadlessUi::new(
        App::new().window(
            Window::new("main", move || {
                let row = move |i: usize| -> View {
                    let mut s = Style::default();
                    match mode {
                        0 => s.height = Dim::Percent(50.0),
                        1 => {
                            s.height = Dim::Px(65.0);
                            s.flex_shrink = if i == 0 { 0.0 } else { 1.0 };
                            s.min_height = Dim::Px(0.0);
                        }
                        2 => {
                            s.flex_grow = (i + 1) as f32;
                            s.min_height = Dim::Px(0.0);
                        }
                        3 => {
                            s.width = Dim::Percent(75.0);
                            s.align_self = Some(Align::End);
                        }
                        4 => {
                            s.height = Dim::Px(100.0);
                            s.max_height = Dim::Percent(50.0);
                        }
                        _ => {}
                    }
                    Button::new(format!("row {i}")).style(s).into()
                };
                let items = || vec![0usize, 1];
                let list = if reactive {
                    list_keyed_with(items, |v: &usize| *v, move |r: Memo<usize>| row(r.get()))
                } else {
                    list_keyed(items, |v: &usize| *v, move |_, r| row(*r))
                };
                Column::new().child(list).into()
            })
            .size(w, h),
        ),
    );
    (0..2)
        .map(|i| {
            ui.widget(ui.find_by_text(&format!("row {i}")).unwrap())
                .frame
        })
        .collect()
}

/// The per-row boundary is layout-transparent: two half-height buttons get
/// the frames they get under `list_keyed`.
#[test]
fn half_height_rows_lay_out_as_under_list_keyed() {
    assert_eq!(
        row_frames(true, 0, 400.0, 400.0),
        row_frames(false, 0, 400.0, 400.0)
    );
}

/// The same for percentage widths, flex grow and shrink, and percentage
/// maximums, at three window sizes.
#[test]
fn reactive_rows_lay_out_as_under_list_keyed() {
    for (w, h) in [(400.0, 400.0), (128.0, 100.0), (210.0, 50.0)] {
        for mode in 0..5 {
            assert_eq!(
                row_frames(true, mode, w, h),
                row_frames(false, mode, w, h),
                "mode {mode} in {w}x{h}"
            );
        }
    }
}

/// Transparency survives a row rebuilding itself (its child is replaced)
/// and a reorder, and a row whose root is a `Dyn` (a real container) lays
/// out as under `list_keyed`.
#[test]
fn reactive_rows_keep_their_layout_through_rebuilds_and_reorders() {
    use crate::style::{Dim, Style};
    fn half(label: String) -> View {
        let s = Style {
            height: Dim::Percent(50.0),
            ..Style::default()
        };
        Button::new(label).style(s).into()
    }
    let frames = |ui: &HeadlessUi, labels: &[&str]| -> Vec<crate::protocol::Rect> {
        labels
            .iter()
            .map(|l| ui.widget(ui.find_by_text(l).unwrap()).frame)
            .collect()
    };
    let items = signal(vec![(0, "a"), (1, "b")]);
    let mut reactive = HeadlessUi::new(
        App::new().window(
            Window::new("main", move || {
                Column::new()
                    .child(list_keyed_with(
                        move || items.get(),
                        |i: &(i32, &str)| i.0,
                        // An eager read: a value change rebuilds the row.
                        |row: Memo<(i32, &str)>| half(row.get().1.to_string()),
                    ))
                    .into()
            })
            .size(400.0, 400.0),
        ),
    );
    let expected = row_frames(false, 0, 400.0, 400.0);
    assert_eq!(frames(&reactive, &["a", "b"]), expected);
    items.update(|v| v[0].1 = "a2");
    reactive.flush();
    assert_eq!(frames(&reactive, &["a2", "b"]), expected, "after a rebuild");
    items.update(|v| v.reverse());
    reactive.flush();
    assert_eq!(frames(&reactive, &["b", "a2"]), expected, "after a reorder");

    let nested = |reactive: bool| {
        let ui = HeadlessUi::new(
            App::new().window(
                Window::new("main", move || {
                    let row =
                        |i: usize| -> View { Dyn::new(move || half(format!("row {i}"))).into() };
                    let items = || vec![0usize, 1];
                    let list = if reactive {
                        list_keyed_with(items, |v: &usize| *v, move |r: Memo<usize>| row(r.get()))
                    } else {
                        list_keyed(items, |v: &usize| *v, move |_, r| row(*r))
                    };
                    Column::new().child(list).into()
                })
                .size(400.0, 400.0),
            ),
        );
        frames(&ui, &["row 0", "row 1"])
    };
    assert_eq!(nested(true), nested(false), "a Dyn row root");
}
