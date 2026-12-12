//! Regression tests for the WS-3A re-review (Astra, on 6680352). Each
//! failed there; the item number is the re-review's.

use crate::headless::HeadlessUi;
use crate::prelude::*;
use crate::protocol::{Event, Mutation, Prop, TextEdit, WidgetId, WidgetKind, WindowId};
use crate::runtime::tree::{EventMask, NodeId, NodeKind, Op, OpError, Ui, WindowOptions};
use crate::runtime::{
    self, OpenWindowError, PanicPolicy, TimerError, UiCore, UiHandle, WindowHandle,
};
use crate::{interval, IntervalHandle};
use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// The first widget a batch creates.
fn first_created(batch: Vec<Mutation>) -> WidgetId {
    batch
        .into_iter()
        .find_map(|m| match m {
            Mutation::Create { id, .. } => Some(id),
            _ => None,
        })
        .expect("a Create")
}

/// The `Text` values a batch writes.
fn text_writes(batch: &[Mutation]) -> Vec<String> {
    batch
        .iter()
        .filter_map(|m| match m {
            Mutation::SetProp {
                prop: Prop::Text(t),
                ..
            } => Some(t.clone()),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------
// Item 1: in the builders, a user commit beats any held write.
// ---------------------------------------------------------------------

/// Astra's reproduction: a reactive `.text(..)` and an `on_input`; the app
/// writes "late" while the user composes, then the user commits "か".
#[test]
fn a_builder_commit_beats_a_write_held_during_the_composition() {
    let model = signal(String::from("base"));
    let heard = Rc::new(RefCell::new(Vec::new()));
    let core = UiCore::new(App::new().window(Window::new("doc", {
        let heard = heard.clone();
        move || {
            let heard = heard.clone();
            TextInput::new()
                .text(move || model.get())
                .on_input(move |s| heard.borrow_mut().push(s))
                .into()
        }
    })));
    let input = first_created(core.init());
    core.handle_event(Event::TextEdited(TextEdit::new(input, "k").composing(true)));
    model.set("late".into());
    assert!(
        text_writes(&core.flush()).is_empty(),
        "held while composing"
    );
    let batch = core.handle_event(Event::TextEdited(TextEdit::new(input, "か")));
    assert_eq!(*heard.borrow(), ["k", "か"]);
    assert_eq!(text_writes(&batch), Vec::<String>::new(), "{batch:?}");
}

/// Every way a composition can end, for a one-way builder input, against
/// the rule the ops client follows: only a cancel over a held write sends
/// the app's text, and only then do the handlers hear nothing.
#[test]
fn the_builder_ime_matrix_matches_the_ops_client() {
    let mut wrong = Vec::new();
    for core_held in [false, true] {
        for discarded in [false, true] {
            for cancelled in [false, true] {
                let model = signal(String::from("base"));
                let heard = Rc::new(RefCell::new(Vec::new()));
                let core = UiCore::new(App::new().window(Window::new("doc", {
                    let heard = heard.clone();
                    move || {
                        let heard = heard.clone();
                        TextInput::new()
                            .text(move || model.get())
                            .on_input(move |s| heard.borrow_mut().push(s))
                            .into()
                    }
                })));
                let input = first_created(core.init());
                if discarded {
                    // Sent, then held and discarded by the backend.
                    model.set("early".into());
                    core.flush();
                }
                core.handle_event(Event::TextEdited(TextEdit::new(input, "k").composing(true)));
                if core_held {
                    model.set("late".into());
                    core.flush();
                }
                heard.borrow_mut().clear();
                let end = TextEdit::new(input, if cancelled { "base" } else { "か" })
                    .discarded_text(discarded)
                    .cancelled(cancelled);
                let batch = core.handle_event(Event::TextEdited(end));
                let held = core_held || discarded;
                let want: Vec<String> = match (cancelled && held, core_held) {
                    (true, true) => vec!["late".into()],
                    (true, false) => vec!["early".into()],
                    (false, _) => vec![],
                };
                let writes = text_writes(&batch);
                let heard_any = !heard.borrow().is_empty();
                if writes != want || heard_any == (cancelled && held) {
                    wrong.push((core_held, discarded, cancelled, writes, heard_any));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "(core held, discarded, cancelled, writes, heard): {wrong:?}"
    );
}

/// The ops client's side of the same matrix (it passed on 6680352; kept
/// so the two paths stay in step).
#[test]
fn the_ops_ime_matrix() {
    for core_held in [false, true] {
        for discarded in [false, true] {
            for cancelled in [false, true] {
                let id = NodeId(1);
                let mut ui = Ui::new();
                ui.apply(&[
                    Op::CreateNode {
                        id,
                        kind: NodeKind::TextInput,
                    },
                    Op::Listen {
                        id,
                        events: EventMask::TEXT,
                    },
                    Op::OpenWindow {
                        window: WindowId(1),
                        options: WindowOptions::new("doc"),
                        root: id,
                    },
                ])
                .unwrap();
                ui.take_mutations();
                let w = ui.widget(id).unwrap();
                if discarded {
                    ui.apply(&[Op::SetText {
                        id,
                        seq: 0,
                        text: "wanted".into(),
                    }])
                    .unwrap();
                    ui.take_mutations();
                }
                ui.handle_event(Event::TextEdited(TextEdit::new(w, "k").composing(true)));
                if core_held {
                    ui.apply(&[Op::SetText {
                        id,
                        seq: 1,
                        text: "wanted".into(),
                    }])
                    .unwrap();
                    ui.take_mutations();
                }
                let events = ui.handle_event(Event::TextEdited(
                    TextEdit::new(w, if cancelled { "" } else { "か" })
                        .discarded_text(discarded)
                        .cancelled(cancelled),
                ));
                let applied = cancelled && (core_held || discarded);
                assert_eq!(events.is_empty(), applied);
                assert_eq!(
                    text_writes(&ui.take_mutations()),
                    if applied {
                        vec!["wanted".to_string()]
                    } else {
                        vec![]
                    }
                );
            }
        }
    }
}

/// After a commit beats a held "late", the app writing "late" again is
/// heard, in the builders and for an ops client. (The emission itself is
/// decided against the native text; the wanted-text upkeep this guards is
/// pinned in `tree::tests::a_commit_over_a_held_write_makes_it_the_wanted_text`.)
#[test]
fn after_a_commit_beats_a_held_write_the_same_write_again_is_sent() {
    // Builder: the model leaves "late" and comes back to it.
    let model = signal(String::from("base"));
    let core = UiCore::new(App::new().window(Window::new("doc", move || {
        TextInput::new().text(move || model.get()).into()
    })));
    let input = first_created(core.init());
    core.handle_event(Event::TextEdited(TextEdit::new(input, "k").composing(true)));
    model.set("late".into());
    core.flush();
    assert!(
        text_writes(&core.handle_event(Event::TextEdited(TextEdit::new(input, "か")))).is_empty()
    );
    model.set("other".into());
    core.flush();
    model.set("late".into());
    assert_eq!(text_writes(&core.flush()), ["late"]);

    // Ops client: the same write, answered to the commit's seq.
    let id = NodeId(1);
    let mut ui = Ui::new();
    ui.apply(&[
        Op::CreateNode {
            id,
            kind: NodeKind::TextInput,
        },
        Op::Listen {
            id,
            events: EventMask::TEXT,
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new(""),
            root: id,
        },
    ])
    .unwrap();
    ui.take_mutations();
    let w = ui.widget(id).unwrap();
    ui.handle_event(Event::TextEdited(TextEdit::new(w, "k").composing(true)));
    ui.apply(&[Op::SetText {
        id,
        text: "late".into(),
        seq: 1,
    }])
    .unwrap();
    ui.handle_event(Event::TextEdited(TextEdit::new(w, "か")));
    assert!(text_writes(&ui.take_mutations()).is_empty());
    ui.apply(&[Op::SetText {
        id,
        text: "late".into(),
        seq: 2,
    }])
    .unwrap();
    assert_eq!(text_writes(&ui.take_mutations()), ["late"]);
}

// ---------------------------------------------------------------------
// Item 2: a provisional echo never replaces the value a cancel restores.
// ---------------------------------------------------------------------

fn bound_input() -> (HeadlessUi, WidgetId, Signal<String>) {
    let model = signal(String::from("base"));
    let ui = HeadlessUi::new(App::new().window(Window::new("doc", move || {
        TextInput::new().bind(model).into()
    })));
    let input = ui.only(WidgetKind::TextInput);
    (ui, input, model)
}

/// Astra's ordering: the app writes between two provisional edits.
#[test]
fn a_provisional_edit_after_a_held_write_does_not_replace_it() {
    let (mut ui, input, model) = bound_input();
    ui.compose_text(input, "k");
    model.set("app".into());
    ui.flush();
    ui.compose_text(input, "ka");
    ui.cancel_composition(input);
    assert_eq!(model.get(), "app");
    assert_eq!(ui.widget(input).text, "app");
}

/// The reverse: both provisional edits, then the app's write.
#[test]
fn a_held_write_after_the_provisional_edits_survives_a_cancel() {
    let (mut ui, input, model) = bound_input();
    ui.compose_text(input, "k");
    ui.compose_text(input, "ka");
    model.set("app".into());
    ui.flush();
    ui.cancel_composition(input);
    assert_eq!(model.get(), "app");
    assert_eq!(ui.widget(input).text, "app");
}

/// And a commit after the same ordering keeps the user's text.
#[test]
fn a_commit_after_a_held_write_and_provisional_edits_keeps_the_commit() {
    let (mut ui, input, model) = bound_input();
    ui.compose_text(input, "k");
    model.set("app".into());
    ui.flush();
    ui.compose_text(input, "ka");
    ui.commit_text(input, "か");
    assert_eq!(model.get(), "か");
    assert_eq!(ui.widget(input).text, "か");
}

// ---------------------------------------------------------------------
// Item 3: one terminal state; every way to add work is refused in it.
// ---------------------------------------------------------------------

fn op_refused(result: Result<(), OpError>) -> bool {
    result == Err(OpError::Quitting)
}

fn timer_refused(result: Result<IntervalHandle, TimerError>) -> bool {
    matches!(result, Err(TimerError::Quitting))
}

fn open_refused(result: Result<WindowHandle, OpenWindowError>) -> bool {
    matches!(result, Err(OpenWindowError::Quitting))
}

type Results = Rc<RefCell<Vec<(&'static str, bool)>>>;

/// Try every way to add work, recording whether each was refused (or,
/// for the panicking forms, did nothing).
fn try_everything(
    results: &Results,
    window: &WindowHandle,
    handle: &UiHandle,
    core: Option<&UiCore>,
) {
    let late = || Window::new("late", || Text::new("late").into());
    let mut r = results.borrow_mut();
    r.push((
        "try_open_window",
        open_refused(runtime::try_open_window(late())),
    ));
    r.push(("open_window", !runtime::open_window(late()).is_open()));
    r.push(("spawn_local", runtime::spawn_local(async {}).is_err()));
    r.push((
        "try_interval",
        timer_refused(runtime::try_interval(10, || {})),
    ));
    // Timer ids start at 1: 0 is the inert handle.
    r.push(("interval", interval(10, || {}).id() == 0));
    r.push(("run_on_ui", handle.run_on_ui(|| {}).is_err()));
    r.push(("post_ops", handle.post_ops(Vec::new()).is_err()));
    r.push(("UiHandle::is_open", !handle.is_open()));
    r.push(("WindowHandle::is_open", !window.is_open()));
    if let Some(core) = core {
        r.push((
            "apply_ops",
            op_refused(core.apply_ops(&[Op::CreateNode {
                id: NodeId(42),
                kind: NodeKind::Label,
            }])),
        ));
        r.push((
            "UiCore::open_window",
            open_refused(core.open_window(late())),
        ));
    }
}

/// Where the probes run.
#[derive(Clone, Copy, Debug)]
enum From {
    Cleanup,
    TaskDestructor,
}

/// Run [`try_everything`] from a window cleanup or a task's destructor,
/// at an explicit quit or at the last drop, and return what it saw.
fn terminal_probe(from: From, by_quit: bool) -> Vec<(&'static str, bool)> {
    struct OnDrop(Option<Box<dyn FnOnce()>>);
    impl Drop for OnDrop {
        fn drop(&mut self) {
            if let Some(f) = self.0.take() {
                f();
            }
        }
    }
    let results: Results = Rc::new(RefCell::new(Vec::new()));
    // Only on the quit path: a clone held outside, for `apply_ops`.
    let holder: Rc<RefCell<Option<UiCore>>> = Rc::new(RefCell::new(None));
    let core = UiCore::new(App::new().window(Window::new("doc", {
        let results = results.clone();
        let holder = holder.clone();
        move || {
            let window = WindowHandle::current().unwrap();
            let handle = runtime::ui_handle().unwrap();
            let results = results.clone();
            let holder = holder.clone();
            let probe = move || {
                let core = holder.borrow().clone();
                try_everything(&results, &window, &handle, core.as_ref());
            };
            match from {
                From::Cleanup => on_cleanup(probe),
                From::TaskDestructor => {
                    let token = OnDrop(Some(Box::new(probe)));
                    runtime::spawn_local(async move {
                        let _token = token;
                        std::future::pending::<()>().await;
                    })
                    .unwrap();
                }
            }
            Button::new("quit").on_click(runtime::quit).into()
        }
    })));
    if by_quit {
        *holder.borrow_mut() = Some(core.clone());
    }
    let button = first_created(core.init());
    core.wake();
    if by_quit {
        let batch = core.handle_event(Event::Clicked { id: button });
        assert_eq!(batch.last(), Some(&Mutation::Quit));
        assert_eq!(core.take_panic(), None);
        holder.borrow_mut().take();
    }
    drop(core);
    let seen = results.borrow().clone();
    assert!(!seen.is_empty(), "{from:?}: the probe never ran");
    seen
}

#[test]
fn nothing_new_is_accepted_from_a_cleanup_at_quit() {
    let seen = terminal_probe(From::Cleanup, true);
    let accepted: Vec<_> = seen.iter().filter(|(_, ok)| !ok).collect();
    assert!(accepted.is_empty(), "accepted: {accepted:?}");
    assert_eq!(seen.len(), 11);
}

#[test]
fn nothing_new_is_accepted_from_a_task_destructor_at_quit() {
    let seen = terminal_probe(From::TaskDestructor, true);
    let accepted: Vec<_> = seen.iter().filter(|(_, ok)| !ok).collect();
    assert!(accepted.is_empty(), "accepted: {accepted:?}");
    assert_eq!(seen.len(), 11);
}

/// At the last drop no `UiCore` is left to call `apply_ops` on.
#[test]
fn nothing_new_is_accepted_from_a_cleanup_at_the_last_drop() {
    let seen = terminal_probe(From::Cleanup, false);
    let accepted: Vec<_> = seen.iter().filter(|(_, ok)| !ok).collect();
    assert!(accepted.is_empty(), "accepted: {accepted:?}");
    assert_eq!(seen.len(), 9);
}

#[test]
fn nothing_new_is_accepted_from_a_task_destructor_at_the_last_drop() {
    let seen = terminal_probe(From::TaskDestructor, false);
    let accepted: Vec<_> = seen.iter().filter(|(_, ok)| !ok).collect();
    assert!(accepted.is_empty(), "accepted: {accepted:?}");
    assert_eq!(seen.len(), 9);
}

/// After `Quit`, with a clone of the core still alive: handles report
/// closed and direct ops are refused.
#[test]
fn after_quit_handles_report_closed_and_ops_are_refused() {
    let core = UiCore::new(App::new());
    core.init();
    let window = core
        .open_window(Window::new("doc", || {
            Button::new("quit").on_click(runtime::quit).into()
        }))
        .unwrap();
    let button = first_created(core.flush());
    let clone = core.clone();
    assert_eq!(
        core.handle_event(Event::Clicked { id: button }).last(),
        Some(&Mutation::Quit)
    );
    assert!(!window.is_open());
    assert!(op_refused(clone.apply_ops(&[Op::CreateNode {
        id: NodeId(42),
        kind: NodeKind::Label,
    }])));
    assert!(!core.handle().is_open());
    assert!(core.flush().is_empty());
}

/// A task's destructor cannot start another task that outlives `Quit`.
#[test]
fn a_task_destructor_cannot_strand_another_task_at_quit() {
    struct Flag(Rc<Cell<bool>>);
    impl Drop for Flag {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    struct SpawnOnDrop(Rc<Cell<bool>>, Rc<Cell<bool>>);
    impl Drop for SpawnOnDrop {
        fn drop(&mut self) {
            let token = Flag(self.0.clone());
            self.1.set(
                runtime::spawn_local(async move {
                    let _token = token;
                    std::future::pending::<()>().await;
                })
                .is_ok(),
            );
        }
    }
    let dropped = Rc::new(Cell::new(false));
    let accepted = Rc::new(Cell::new(false));
    let core = UiCore::new(App::new().window(Window::new("doc", {
        let dropped = dropped.clone();
        let accepted = accepted.clone();
        move || {
            let on_drop = SpawnOnDrop(dropped.clone(), accepted.clone());
            runtime::spawn_local(async move {
                let _token = on_drop;
                std::future::pending::<()>().await;
            })
            .unwrap();
            Button::new("quit").on_click(runtime::quit).into()
        }
    })));
    let button = first_created(core.init());
    core.wake();
    assert_eq!(
        core.handle_event(Event::Clicked { id: button }).last(),
        Some(&Mutation::Quit)
    );
    assert!(!accepted.get(), "a task spawned during teardown");
    assert!(dropped.get(), "the refused future was not dropped");
}

// ---------------------------------------------------------------------
// Item 4: a contained panic still tears down, completely.
// ---------------------------------------------------------------------

fn counter() -> Rc<Cell<u32>> {
    Rc::new(Cell::new(0))
}

/// A panicking click handler: `[Quit]`, and the window's cleanups ran.
#[test]
fn a_contained_handler_panic_runs_the_window_cleanups() {
    let cleaned = counter();
    let core = UiCore::new(App::new().window(Window::new("doc", {
        let cleaned = cleaned.clone();
        move || {
            let cleaned = cleaned.clone();
            on_cleanup(move || cleaned.set(cleaned.get() + 1));
            Button::new("panic").on_click(|| panic!("handler")).into()
        }
    })));
    let button = first_created(core.init());
    assert_eq!(
        core.handle_event(Event::Clicked { id: button }),
        [Mutation::Quit]
    );
    assert_eq!(cleaned.get(), 1, "Quit returned with the scope still live");
    assert_eq!(core.take_panic().as_deref(), Some("handler"));
    drop(core);
    assert_eq!(cleaned.get(), 1, "cleanups run once");
}

/// Two windows; the first's cleanup panics, the second's must still run.
fn two_windows(cleaned: &Rc<Cell<u32>>) -> UiCore {
    UiCore::new(
        App::new()
            .window(Window::new("one", || {
                on_cleanup(|| panic!("cleanup one"));
                Button::new("quit").on_click(runtime::quit).into()
            }))
            .window(Window::new("two", {
                let cleaned = cleaned.clone();
                move || {
                    let cleaned = cleaned.clone();
                    on_cleanup(move || cleaned.set(cleaned.get() + 1));
                    Text::new("two").into()
                }
            })),
    )
}

#[test]
fn a_panicking_cleanup_at_quit_does_not_skip_another_windows() {
    let cleaned = counter();
    let core = two_windows(&cleaned);
    let button = first_created(core.init());
    assert_eq!(
        core.handle_event(Event::Clicked { id: button }).last(),
        Some(&Mutation::Quit)
    );
    assert_eq!(cleaned.get(), 1);
    assert_eq!(core.take_panic().as_deref(), Some("cleanup one"));
    drop(core);
    assert_eq!(cleaned.get(), 1);
}

#[test]
fn a_panicking_cleanup_at_the_last_drop_does_not_skip_another_windows() {
    let cleaned = counter();
    let core = two_windows(&cleaned);
    core.init();
    let dropped = catch_unwind(AssertUnwindSafe(|| drop(core)));
    assert!(dropped.is_ok(), "the last drop unwound");
    assert_eq!(cleaned.get(), 1);
}

/// Under `Unwind`, a cleanup's panic at quit reaches the caller, but only
/// after the whole teardown ran.
#[test]
fn under_unwind_a_cleanup_panic_at_quit_propagates_after_the_teardown() {
    let cleaned = counter();
    let core = two_windows(&cleaned);
    core.set_panic_policy(PanicPolicy::Unwind);
    let button = first_created(core.init());
    let result = catch_unwind(AssertUnwindSafe(|| {
        core.handle_event(Event::Clicked { id: button })
    }));
    assert!(result.is_err());
    assert_eq!(cleaned.get(), 1);
}

/// A queued closure whose destructor panics, then a handler panic: the
/// second panic happens inside the containment's own teardown, and
/// nothing escapes `handle_event`.
#[test]
fn a_panicking_queued_closure_destructor_stays_inside_handle_event() {
    struct PanicsOnDrop;
    impl Drop for PanicsOnDrop {
        fn drop(&mut self) {
            panic!("closure destructor");
        }
    }
    let core = UiCore::new(App::new().window(Window::new("doc", || {
        Button::new("panic")
            .on_click(|| {
                let token = PanicsOnDrop;
                runtime::ui_handle()
                    .unwrap()
                    .run_on_ui(move || drop(token))
                    .unwrap();
                panic!("handler");
            })
            .into()
    })));
    let button = first_created(core.init());
    let result = catch_unwind(AssertUnwindSafe(|| {
        core.handle_event(Event::Clicked { id: button })
    }));
    assert_eq!(result.ok(), Some(vec![Mutation::Quit]));
    assert_eq!(core.take_panic().as_deref(), Some("handler"));
}

/// The same destructor at an ordinary quit is contained and reported.
#[test]
fn a_panicking_queued_closure_destructor_at_quit_is_reported() {
    struct PanicsOnDrop;
    impl Drop for PanicsOnDrop {
        fn drop(&mut self) {
            panic!("closure destructor");
        }
    }
    let core = UiCore::new(App::new().window(Window::new("doc", || {
        Button::new("quit")
            .on_click(|| {
                let token = PanicsOnDrop;
                runtime::ui_handle()
                    .unwrap()
                    .run_on_ui(move || drop(token))
                    .unwrap();
                runtime::quit();
            })
            .into()
    })));
    let button = first_created(core.init());
    let result = catch_unwind(AssertUnwindSafe(|| {
        core.handle_event(Event::Clicked { id: button })
    }));
    assert_eq!(
        result.ok().and_then(|b| b.last().cloned()),
        Some(Mutation::Quit)
    );
    assert_eq!(core.take_panic().as_deref(), Some("closure destructor"));
}

/// A queued closure's destructor may consult the core (here
/// `WindowHandle::is_open`) during an ordinary quit: it runs outside every
/// borrow of the core.
#[test]
fn a_queued_closure_destructor_can_ask_whether_its_window_is_open_at_quit() {
    /// 0: never asked; 1: closed; 2: open.
    static SEEN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    struct Consult;
    impl Drop for Consult {
        fn drop(&mut self) {
            let window = WindowHandle::current().expect("the click's window is current");
            SEEN.store(if window.is_open() { 2 } else { 1 }, Ordering::SeqCst);
        }
    }
    let core = UiCore::new(App::new().window(Window::new("doc", || {
        Button::new("quit")
            .on_click(|| {
                let token = Consult;
                runtime::ui_handle()
                    .unwrap()
                    .run_on_ui(move || drop(token))
                    .unwrap();
                runtime::quit();
            })
            .into()
    })));
    let button = first_created(core.init());
    assert_eq!(
        core.handle_event(Event::Clicked { id: button }).last(),
        Some(&Mutation::Quit)
    );
    assert_eq!(core.take_panic(), None);
    assert_eq!(SEEN.load(Ordering::SeqCst), 1);
}

/// A task whose destructor panics, at the last drop: contained, and the
/// other task is still dropped.
#[test]
fn a_panicking_task_destructor_does_not_skip_the_other_tasks() {
    struct PanicsOnDrop;
    impl Drop for PanicsOnDrop {
        fn drop(&mut self) {
            panic!("task destructor");
        }
    }
    struct Flag(Rc<Cell<bool>>);
    impl Drop for Flag {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    let dropped = Rc::new(Cell::new(false));
    let core = UiCore::new(App::new().window(Window::new("doc", {
        let dropped = dropped.clone();
        move || {
            let a = PanicsOnDrop;
            let b = Flag(dropped.clone());
            runtime::spawn_local(async move {
                let _a = a;
                std::future::pending::<()>().await;
            })
            .unwrap();
            runtime::spawn_local(async move {
                let _b = b;
                std::future::pending::<()>().await;
            })
            .unwrap();
            Text::new("doc").into()
        }
    })));
    core.init();
    let result = catch_unwind(AssertUnwindSafe(|| drop(core)));
    assert!(result.is_ok(), "the last drop unwound");
    assert!(dropped.get());
}

// ---------------------------------------------------------------------
// Item 7: the wake budget, with ordinary closures.
// ---------------------------------------------------------------------

#[test]
fn a_wake_runs_a_budget_of_closures_and_asks_for_another_turn() {
    let core = UiCore::new(App::new());
    let handle = core.handle();
    let ran = Arc::new(AtomicUsize::new(0));
    for _ in 0..130 {
        let ran = ran.clone();
        handle
            .run_on_ui(move || {
                ran.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap();
    }
    core.wake();
    assert_eq!(ran.load(Ordering::SeqCst), 64);
    assert!(core.has_posted_work());

    // Installing a waker while work waits notifies it at once.
    let wakes = Arc::new(AtomicUsize::new(0));
    core.set_waker({
        let wakes = wakes.clone();
        move || {
            wakes.fetch_add(1, Ordering::SeqCst);
        }
    });
    assert_eq!(wakes.load(Ordering::SeqCst), 1, "not notified on install");

    // A drain that leaves work asks for another turn.
    core.wake();
    assert_eq!(ran.load(Ordering::SeqCst), 128);
    assert_eq!(wakes.load(Ordering::SeqCst), 2, "no rewake for the rest");

    // The last drain leaves nothing and asks for nothing.
    core.wake();
    assert_eq!(ran.load(Ordering::SeqCst), 130);
    assert!(!core.has_posted_work());
    assert_eq!(wakes.load(Ordering::SeqCst), 2);
}
