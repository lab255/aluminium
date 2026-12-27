//! What a scope asks of a handle while it is built, before the views in front
//! of it are mounted (W6-Q): it is held, and done at the scope's turn.

mod common;
use aluminium_core::cells::CellGridHandle;
use aluminium_core::components::content::{BuildRows, List, ListRow, RowsHandle};
use aluminium_core::components::layout::ControlSizeScope;
use aluminium_core::protocol::RowAlign;
use aluminium_core::protocol::WidgetId;
use aluminium_core::runtime::PanicPolicy;
use aluminium_core::view::{WebView, WebViewHandle};
use aluminium_core::{effect, on_cleanup};
use common::*;
use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

/// A window that shows what `build` gives for a number, and the number.
fn rebuilt(build: impl Fn(u32) -> View + 'static) -> (HeadlessUi, Signal<u32>) {
    let turn = Rc::new(Cell::new(None));
    let out = turn.clone();
    let build = Rc::new(build);
    let ui = app(move || {
        let turn = signal(0);
        out.set(Some(turn));
        let build = build.clone();
        Dyn::new(move || build(turn.get())).into()
    });
    (ui, turn.get().unwrap())
}

thread_local! {
    static SHARED: Cell<Option<Signal<u32>>> = const { Cell::new(None) };
}

/// A signal of the test's that outlives its builds.
fn use_shared() -> Signal<u32> {
    SHARED.with(|shared| shared.get()).expect("set by the test")
}

fn page(handle: &WebViewHandle) -> WebView {
    WebView::new("https://example.com/").handle(handle)
}

/// A scope that is built late, and runs `ask` as it is.
fn asks(ask: impl Fn() + 'static) -> View {
    let build = move || {
        ask();
        View::from(Text::new("asks"))
    };
    ThemeScope::new_with(Theme::system(), build).into()
}

/// The messages to web views in `batch`, with whom they are for.
fn messages(batch: &[Mutation]) -> Vec<(WidgetId, String)> {
    let message = |m: &Mutation| match m {
        Mutation::PostWebMessage { id, message } => Some((*id, message.clone())),
        _ => None,
    };
    batch.iter().filter_map(message).collect()
}

fn texts(batch: &[Mutation]) -> Vec<String> {
    messages(batch).into_iter().map(|(_, text)| text).collect()
}

/// Change `turn`; the batch that makes, applied.
fn turn_to(ui: &mut HeadlessUi, turn: Signal<u32>, to: u32) -> Vec<Mutation> {
    turn.set(to);
    let batch = ui.core().flush();
    ui.apply_mutations(batch.clone());
    batch
}

/// Every handle that acts on a widget, one kept by the app and bound to the
/// widget before: what the scope asks reaches the one mounted in the same
/// rebuild, and nothing the one that goes.
#[test]
fn a_command_reaches_the_new_widget_and_not_the_one_that_goes() {
    let (web, field) = (WebViewHandle::new(), FocusHandle::new());
    let (log, rows, grid) = (
        LogHandle::new(),
        RowsHandle::<u32>::new(),
        CellGridHandle::new(),
    );
    let taken: Rc<RefCell<Vec<bool>>> = Rc::default();
    let (mut ui, turn) = {
        let taken = taken.clone();
        rebuilt(move |turn| {
            let list = List::new(
                || (0..500u32).collect(),
                |i| *i,
                |i| ListRow::new(i.to_string()),
            )
            .build_rows(BuildRows::Visible)
            .handle(&rows);
            let column = Column::new()
                .child(View::from(page(&web)).key(format!("page {turn}")))
                .child(
                    View::from(TextInput::new().focus_handle(&field)).key(format!("field {turn}")),
                )
                .child(View::from(LogView::new(&log)).key(format!("log {turn}")))
                .child(View::from(list).key(format!("list {turn}")))
                .child(View::from(CellGrid::new(&grid)).key(format!("grid {turn}")));
            if turn == 0 {
                return column.into();
            }
            let (web, field, log, rows, grid, taken) = (
                web.clone(),
                field.clone(),
                log.clone(),
                rows.clone(),
                grid.clone(),
                taken.clone(),
            );
            let ask = move || {
                let mut taken = taken.borrow_mut();
                taken.push(web.post_message("hello"));
                taken.push(web.reload());
                field.focus();
                field.scroll_to_visible();
                log.append("line\n");
                taken.push(rows.scroll_to(&400, RowAlign::Start));
                grid.focus();
            };
            column.child(asks(ask)).into()
        })
    };
    let kinds = [
        WidgetKind::WebView,
        WidgetKind::TextInput,
        WidgetKind::LogView,
        WidgetKind::Table,
        WidgetKind::CellGrid,
    ];
    let before = kinds.map(|kind| ui.only(kind));
    let batch = turn_to(&mut ui, turn, 1);
    let after = kinds.map(|kind| ui.only(kind));
    for (before, after) in before.iter().zip(&after) {
        assert_ne!(before, after);
    }
    assert_eq!(*taken.borrow(), [true, true, true]);
    assert_eq!(messages(&batch), [(after[0], "hello".to_string())]);
    let to = |id: WidgetId, what: fn(&Mutation) -> Option<WidgetId>| {
        let ids: Vec<_> = batch.iter().filter_map(what).collect();
        assert_eq!(ids, [id], "{batch:#?}");
    };
    to(after[0], |m| match m {
        Mutation::ReloadWebView { id } => Some(*id),
        _ => None,
    });
    to(after[1], |m| match m {
        Mutation::ScrollToVisible { id } => Some(*id),
        _ => None,
    });
    to(after[2], |m| match m {
        Mutation::AppendText { id, .. } => Some(*id),
        _ => None,
    });
    // The last that asked for the focus has it.
    assert_eq!(ui.focused(), Some(after[4]));
}

/// In the order they were given, whoever's handle it is: a scope's own, then
/// those of the scope in it, then the next scope's.
#[test]
fn commands_keep_their_order_through_nested_scopes() {
    let web = WebViewHandle::new();
    let (mut ui, turn) = rebuilt(move |turn| {
        if turn == 0 {
            return Column::new().into();
        }
        let ask = |text: &'static str| {
            let web = web.clone();
            move || assert!(web.post_message(text))
        };
        let (first, second, inner) = (ask("1"), ask("2"), ask("3"));
        let nested = move || {
            first();
            let scope = asks(inner);
            second();
            scope
        };
        Column::new()
            .child(page(&web))
            .child(ThemeScope::new_with(Theme::system(), nested))
            .child(asks(ask("4")))
            .into()
    });
    let batch = turn_to(&mut ui, turn, 1);
    assert_eq!(texts(&batch), ["1", "2", "3", "4"]);
}

/// A scope only reaches what is in front of it. What it asks of a widget
/// that is not there at its turn is dropped, and does not come later.
#[test]
fn a_command_whose_widget_is_gone_is_dropped() {
    let web = WebViewHandle::new();
    let handle = web.clone();
    let (mut ui, turn) = rebuilt(move |turn| {
        let ask = web.clone();
        match turn {
            0 => Column::new().child(page(&web)).into(),
            1 => Column::new()
                .child(asks(move || assert!(ask.post_message("lost"))))
                .into(),
            _ => Column::new().child(page(&web)).into(),
        }
    });
    assert!(messages(&turn_to(&mut ui, turn, 1)).is_empty());
    assert!(!handle.post_message("not mounted"));
    assert!(messages(&turn_to(&mut ui, turn, 2)).is_empty());
    assert!(handle.post_message("sent"));
    assert_eq!(texts(&ui.core().flush()), ["sent"]);
}

/// A builder that panics takes what it asked for with it, and what comes
/// after is sent at once again.
#[test]
fn a_builder_that_panics_leaves_nothing_held() {
    let web = WebViewHandle::new();
    let handle = web.clone();
    let (ui, turn) = rebuilt(move |turn| {
        let (before, panics) = (web.clone(), web.clone());
        let column = Column::new().child(page(&web));
        if turn != 1 {
            return column.into();
        }
        let ask = move || {
            panics.post_message("of the one that panics");
            panic!("the builder");
        };
        column
            .child(asks(move || _ = before.post_message("of the one before")))
            .child(asks(ask))
            .into()
    });
    ui.core().set_panic_policy(PanicPolicy::Unwind);
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        turn.set(1);
        ui.core().flush()
    }));
    assert!(panicked.is_err());
    assert!(messages(&ui.core().flush()).is_empty());
    // Sent at once: nothing is left that holds it.
    let sent = handle.post_message("after");
    let batch = ui.core().flush();
    assert_eq!(texts(&batch).len(), sent as usize);
    turn.set(2);
    ui.core().flush();
    assert!(handle.post_message("mounted"));
    assert_eq!(texts(&ui.core().flush()), ["mounted"]);
}

/// Only what a builder asks while it runs is held: an effect it made asks
/// at once when it runs again, as a handler does.
#[test]
fn what_runs_after_the_mount_is_sent_at_once() {
    let web = WebViewHandle::new();
    let handle = web.clone();
    let said: Rc<RefCell<Vec<bool>>> = Rc::default();
    let told = said.clone();
    let again = Rc::new(Cell::new(None));
    let out = again.clone();
    let (mut ui, turn) = rebuilt(move |turn| {
        let column = Column::new().child(page(&web));
        let (web, told, out) = (web.clone(), told.clone(), out.clone());
        let ask = move || {
            let count = signal(0);
            out.set(Some(count));
            let (web, told) = (web.clone(), told.clone());
            effect(move || {
                let text = format!("effect {}", count.get());
                told.borrow_mut().push(web.post_message(text));
            });
        };
        match turn {
            0 => column.into(),
            1 => column.child(asks(ask)).into(),
            _ => Text::new("empty").into(),
        }
    });
    assert_eq!(texts(&turn_to(&mut ui, turn, 1)), ["effect 0"]);
    again.get().unwrap().set(1);
    let batch = ui.core().flush();
    assert_eq!(texts(&batch), ["effect 1"]);
    assert_eq!(*said.borrow(), [true, true]);
    turn_to(&mut ui, turn, 2);
    assert!(!handle.post_message("nobody"));
}

/// What a builder reads through a handle is from before the rebuild.
#[test]
fn a_builder_reads_the_state_before_the_rebuild() {
    let field = FocusHandle::new();
    type Read = Vec<(bool, Option<WidgetId>)>;
    let read: Rc<RefCell<Read>> = Rc::default();
    let reads = read.clone();
    let (mut ui, turn) = rebuilt(move |turn| {
        let input = View::from(TextInput::new().focus_handle(&field)).key(turn);
        let (field, reads) = (field.clone(), reads.clone());
        let ask = move || {
            reads
                .borrow_mut()
                .push((field.is_focused(), field.widget()))
        };
        Column::new().child(input).child(asks(ask)).into()
    });
    let old = ui.only(WidgetKind::TextInput);
    ui.focus(old);
    read.borrow_mut().clear();
    turn_to(&mut ui, turn, 1);
    assert_ne!(ui.only(WidgetKind::TextInput), old);
    assert_eq!(*read.borrow(), [(true, Some(old))]);
}

/// The order of a rebuild: the cleanups of the last build run, all lazy scopes
/// are built, the widgets that go are taken down, and the new are mounted.
#[test]
fn a_rebuild_cleans_up_then_builds_scopes_then_takes_down_then_mounts() {
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = log.clone();
    let fields = [FocusHandle::new(), FocusHandle::new()];
    let (mut ui, turn) = rebuilt(move |turn| {
        let part = |at: usize| {
            let (log, fields) = (log.clone(), fields.clone());
            let build = move || {
                let bound = fields.iter().filter(|f| f.widget().is_some()).count();
                log.borrow_mut()
                    .push(format!("build {turn}.{at}, {bound} mounted"));
                let ends = log.clone();
                on_cleanup(move || ends.borrow_mut().push(format!("clean up {turn}.{at}")));
                let mounts = (log.clone(), fields.clone());
                let text = move || {
                    let (log, fields) = &mounts;
                    let first = fields[0].widget().is_some();
                    log.borrow_mut()
                        .push(format!("mount {turn}.{at}, first there: {first}"));
                    String::new()
                };
                let field = TextInput::new().focus_handle(&fields[at]).placeholder("");
                let part = Column::new().child(Text::dynamic(text)).child(field);
                View::from(part).key(format!("{turn}.{at}"))
            };
            ThemeScope::new_with(Theme::system(), build)
        };
        Column::new().child(part(0)).child(part(1)).into()
    });
    seen.borrow_mut().clear();
    turn_to(&mut ui, turn, 1);
    let order = [
        "clean up 0.0",
        "clean up 0.1",
        "build 1.0, 2 mounted",
        "build 1.1, 2 mounted",
        "mount 1.0, first there: false",
        "mount 1.1, first there: true",
    ];
    assert_eq!(*seen.borrow(), order);
}

/// An overlay closed by a builder closes at once; the focus goes back to its
/// anchor, the one that is mounted then.
#[test]
fn an_overlay_closed_by_a_builder_gives_the_focus_to_the_new_anchor() {
    let anchor = FocusHandle::new();
    let open: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let shown = open.clone();
    let at = anchor.clone();
    let (mut ui, turn) = rebuilt(move |turn| {
        let show = {
            let (at, open) = (at.clone(), open.clone());
            move || {
                let popover = Popover::new(|| TextInput::new().into()).anchor(&at);
                *open.borrow_mut() = Some(popover.show());
            }
        };
        let button = Button::new("Open").focus_handle(&at).on_click(show);
        let column = Column::new().child(View::from(button).key(turn));
        let open = open.clone();
        let close = move || {
            let handle = open.borrow_mut().take().unwrap();
            handle.close();
            assert!(!handle.is_open());
        };
        match turn {
            0 => column.into(),
            _ => column.child(asks(close)).into(),
        }
    });
    let old = ui.only(WidgetKind::Button);
    ui.click("Open");
    ui.flush();
    let inside = ui.only(WidgetKind::TextInput);
    ui.focus(inside);
    assert!(shown.borrow().is_some());
    turn_to(&mut ui, turn, 1);
    let new = ui.only(WidgetKind::Button);
    assert_ne!(old, new);
    assert_eq!(ui.focused(), Some(new));
}

/// Text for a log goes to the view of it built in the same scope, once, and
/// `clear` counts in its place among the appends.
#[test]
fn a_scopes_text_is_in_the_log_it_builds() {
    let log = LogHandle::new();
    let kept = log.clone();
    let (mut ui, turn) = rebuilt(move |turn| {
        let log = log.clone();
        let build = move || {
            log.append("lost\n");
            log.clear();
            log.append(format!("one {turn}\n"));
            log.append("two\n");
            let view = View::from(LogView::new(&log)).key(turn / 2);
            log.append("three\n");
            view
        };
        match turn {
            0 => Column::new().into(),
            _ => Column::new()
                .child(ThemeScope::new_with(Theme::system(), build))
                .into(),
        }
    });
    let shown = |ui: &HeadlessUi| ui.widget(ui.only(WidgetKind::LogView)).text.clone();
    turn_to(&mut ui, turn, 2);
    let first = ui.only(WidgetKind::LogView);
    assert_eq!(shown(&ui), "one 2\ntwo\nthree\n");
    // The widget stays, and is emptied first.
    turn_to(&mut ui, turn, 3);
    assert_eq!(ui.only(WidgetKind::LogView), first);
    assert_eq!(shown(&ui), "one 3\ntwo\nthree\n");
    kept.append("later\n");
    ui.flush();
    assert_eq!(shown(&ui), "one 3\ntwo\nthree\nlater\n");
}

/// The text of a scope that is never mounted is in no later view.
#[test]
fn the_text_of_a_scope_that_panics_is_dropped() {
    let log = LogHandle::new();
    let (mut ui, turn) = rebuilt(move |turn| {
        let ask = log.clone();
        let panics = move || {
            ask.append("lost\n");
            panic!("the builder");
        };
        match turn {
            0 => Column::new().into(),
            1 => Column::new().child(asks(panics)).into(),
            _ => Column::new().child(LogView::new(&log)).into(),
        }
    });
    ui.core().set_panic_policy(PanicPolicy::Unwind);
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        turn.set(1);
        ui.core().flush()
    }));
    assert!(panicked.is_err());
    turn_to(&mut ui, turn, 2);
    assert_eq!(ui.widget(ui.only(WidgetKind::LogView)).text, "");
}

/// A row that is a web view, or one that is a scope whose builder asks of it.
fn row(web: &WebViewHandle, key: u32) -> View {
    let ask = web.clone();
    match key % 2 {
        0 => page(web).into(),
        _ => asks(move || assert!(ask.post_message(format!("of {key}")))),
    }
}

/// Every way to make a list goes by the same order and the same queue as
/// views that are written out: a row that stays asks the widget of the new
/// row in front of it, not that of the one that goes.
#[test]
fn a_row_that_stays_asks_the_widget_of_the_new_row_in_front() {
    use aluminium_core::list_keyed_with;
    type Show = fn(&WebViewHandle, Vec<u32>) -> View;
    let ways: [(&str, Show); 5] = [
        ("siblings", |web, keys| {
            let rows = keys.into_iter().map(|key| row(web, key).key(key));
            Column::new().children(rows).into()
        }),
        ("list", |web, keys| {
            let web = web.clone();
            list(
                move || keys.clone(),
                move |_, key| row(&web, *key).key(*key),
            )
        }),
        ("list_keyed", |web, keys| {
            let web = web.clone();
            list_keyed(
                move || keys.clone(),
                |key| *key,
                move |_, key| row(&web, *key),
            )
        }),
        ("list_keyed_with", |web, keys| {
            let web = web.clone();
            let show = move |key: Memo<u32>| row(&web, key.get());
            list_keyed_with(move || keys.clone(), |key| *key, show)
        }),
        ("a list_keyed in a control size", |web, keys| {
            let web = web.clone();
            let rows = list_keyed(
                move || keys.clone(),
                |key| *key,
                move |_, key| row(&web, *key),
            );
            ControlSizeScope::new(ControlSize::Small, rows).into()
        }),
    ];
    for (way, show) in ways {
        let web = WebViewHandle::new();
        let (mut ui, turn) = rebuilt(move |turn| show(&web, vec![[0, 2][turn as usize], 1]));
        let old = ui.only(WidgetKind::WebView);
        let batch = turn_to(&mut ui, turn, 1);
        let new = ui.only(WidgetKind::WebView);
        assert_ne!(old, new, "{way}");
        assert_eq!(messages(&batch), [(new, "of 1".to_string())], "{way}");
    }
}

/// The same where the list itself follows its items, and is not built again.
#[test]
fn a_list_that_follows_its_items_asks_the_widget_of_the_new_row() {
    use aluminium_core::list_keyed_with;
    for with in [false, true] {
        let web = WebViewHandle::new();
        let items = Rc::new(Cell::new(None));
        let out = items.clone();
        let mut ui = app(move || {
            let keys = signal(vec![0, 1]);
            out.set(Some(keys));
            let web = web.clone();
            match with {
                true => list_keyed_with(
                    move || keys.get(),
                    |key| *key,
                    move |key| row(&web, key.get()),
                ),
                false => list_keyed(
                    move || keys.get(),
                    |key| *key,
                    move |_, key| row(&web, *key),
                ),
            }
        });
        items.get().unwrap().set(vec![2, 1]);
        let batch = ui.core().flush();
        ui.apply_mutations(batch.clone());
        let new = ui.only(WidgetKind::WebView);
        assert_eq!(messages(&batch), [(new, "of 1".to_string())], "{with}");
    }
}

/// The rows a native list builds as they come on screen: what goes is taken
/// down before the new are mounted, in order, each when its turn comes. The
/// table asks for them while the batch is applied, so the log tells.
#[test]
fn a_row_on_screen_asks_the_widget_of_the_new_row_in_front() {
    for after in [vec![2, 3], vec![2, 1], vec![2, 4, 3]] {
        let log = LogHandle::new();
        let items = Rc::new(Cell::new(None));
        let out = items.clone();
        let mut ui = app(move || {
            let keys = signal(vec![0u32, 1]);
            out.set(Some(keys));
            let log = log.clone();
            let show = move |key: &u32| {
                let (ask, key) = (log.clone(), *key);
                let view: View = match key {
                    0 | 2 => LogView::new(&log).into(),
                    _ => asks(move || ask.append(format!("of {key}\n"))),
                };
                ListRow::new(key.to_string()).accessory(view)
            };
            List::new(move || keys.get(), |key| *key, show)
                .build_rows(BuildRows::Visible)
                .into()
        });
        ui.flush();
        ui.only(WidgetKind::Table);
        let old = ui.only(WidgetKind::LogView);
        assert_eq!(ui.widget(old).text, "of 1\n");
        items.get().unwrap().set(after.clone());
        ui.flush();
        let new = ui.only(WidgetKind::LogView);
        assert_ne!(old, new);
        // One that stays is built again too, as what it holds may be new.
        let text: String = after[1..].iter().map(|key| format!("of {key}\n")).collect();
        assert_eq!(ui.widget(new).text, text);
    }
}

/// A window opened by a builder is mounted by itself: its scopes have their
/// turns in it, whatever becomes of the builder.
#[test]
fn a_window_opened_by_a_builder_sends_its_own_commands() {
    use aluminium_core::runtime::open_window;
    for panics in [false, true] {
        let web = WebViewHandle::new();
        let handle = web.clone();
        let (ui, turn) = rebuilt(move |turn| {
            if turn == 0 {
                return Text::new("ready").into();
            }
            let web = web.clone();
            let open = move || {
                let web = web.clone();
                open_window(Window::new("second", move || {
                    let (asked, mounted) = (web.clone(), web.clone());
                    let effect = move || {
                        effect({
                            let web = mounted.clone();
                            move || assert!(web.post_message("mounted"))
                        })
                    };
                    Column::new()
                        .child(page(&web))
                        .child(asks(move || assert!(asked.post_message("asked"))))
                        .child(Dyn::new(move || {
                            effect();
                            Text::new("").into()
                        }))
                        .into()
                }));
                assert!(!panics, "the builder");
            };
            Column::new().child(asks(open)).into()
        });
        ui.core().set_panic_policy(PanicPolicy::Unwind);
        let built = catch_unwind(AssertUnwindSafe(|| turn.set(1)));
        assert_eq!(built.is_err(), panics);
        assert!(handle.post_message("after"));
        let batch = ui.core().flush();
        assert_eq!(texts(&batch), ["asked", "mounted", "after"], "{panics}");
    }
}

/// Two windows that follow one signal: each asks its own page.
#[test]
fn two_windows_rebuilt_together_keep_their_commands_apart() {
    let turn = Rc::new(Cell::new(None));
    let out = turn.clone();
    let shown = [WebViewHandle::new(), WebViewHandle::new()];
    let turns = move || match turn.get() {
        Some(turn) => turn,
        None => {
            let made = signal(0);
            turn.set(Some(made));
            made
        }
    };
    let window = move |at: usize| {
        let (web, turns) = (shown[at].clone(), turns.clone());
        Window::new(format!("window {at}"), move || {
            let (web, turn) = (web.clone(), turns());
            Dyn::new(move || {
                let (now, ask) = (turn.get(), web.clone());
                let asks = asks(move || _ = ask.post_message(format!("{at}.{now}")));
                Column::new()
                    .child(View::from(page(&web)).key(now))
                    .child(asks)
                    .into()
            })
            .into()
        })
    };
    let mut ui = HeadlessUi::new(App::new().window(window(0)).window(window(1)));
    ui.flush();
    out.get().unwrap().set(1);
    let batch = ui.core().flush();
    ui.apply_mutations(batch.clone());
    let mut sent = messages(&batch);
    sent.sort_by(|a, b| a.1.cmp(&b.1));
    let ids = [sent[0].0, sent[1].0];
    let windows = ids.map(|id| ui.window_of(id));
    assert_ne!(windows[0], windows[1]);
    let expected = [(ids[0], "0.1".to_string()), (ids[1], "1.1".to_string())];
    assert_eq!(sent, expected);
    assert!(ids
        .iter()
        .all(|id| ui.widget(*id).kind == WidgetKind::WebView));
}

/// A builder that writes what the list around it reads: the list is built
/// again when this build is done, and only the last one's commands count for
/// what is there then.
#[test]
fn a_scope_that_writes_what_its_list_reads_starts_the_rebuild_after_its_own() {
    let web = WebViewHandle::new();
    let items = Rc::new(Cell::new(None));
    let out = items.clone();
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = log.clone();
    let mut ui = app(move || {
        let keys = signal(vec![0u32, 1]);
        out.set(Some(keys));
        let (web, log) = (web.clone(), log.clone());
        list_keyed(
            move || keys.get(),
            |key| *key,
            move |_, key| {
                if key % 2 == 0 {
                    return page(&web).into();
                }
                let (web, log) = (web.clone(), log.clone());
                asks(move || {
                    let now = keys.get_untracked();
                    log.borrow_mut().push(format!("build {now:?}"));
                    let end = (log.clone(), now.clone());
                    on_cleanup(move || end.0.borrow_mut().push(format!("clean up {:?}", end.1)));
                    let of = (log.clone(), now.clone());
                    effect(move || {
                        let read = keys.get();
                        of.0.borrow_mut()
                            .push(format!("effect of {:?} reads {read:?}", of.1));
                    });
                    web.post_message(format!("{now:?}"));
                    if now == [2, 1] {
                        keys.set(vec![4, 1]);
                    }
                })
            },
        )
    });
    seen.borrow_mut().clear();
    items.get().unwrap().set(vec![2, 1]);
    let batch = ui.core().flush();
    ui.apply_mutations(batch.clone());
    let new = ui.only(WidgetKind::WebView);
    let sent = messages(&batch);
    assert_eq!(sent.last(), Some(&(new, "[4, 1]".to_string())), "{sent:?}");
    assert_eq!(sent.len(), 2);
    // One build is over before the next begins, and no effect of a build runs
    // once that is cleaned up.
    let log = seen.borrow();
    for now in ["[0, 1]", "[2, 1]"] {
        let over = log
            .iter()
            .position(|line| *line == format!("clean up {now}"));
        let over = over.unwrap_or_else(|| panic!("{now} is not cleaned up: {log:?}"));
        let late = log[over..]
            .iter()
            .filter(|line| line.contains(&format!("effect of {now}")));
        assert_eq!(late.count(), 0, "{log:?}");
        assert!(!log[over..].contains(&format!("build {now}")), "{log:?}");
    }
    assert!(log.contains(&"build [4, 1]".to_string()), "{log:?}");
}

/// While a builder runs, the views of the build before are still mounted:
/// their effects are over and their handlers are not called.
#[test]
fn nothing_of_a_view_that_goes_runs_after_its_cleanup() {
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = log.clone();
    let field = FocusHandle::new();
    SHARED.with(|shared| shared.set(Some(signal(0))));
    let (mut ui, turn) = rebuilt(move |turn| {
        let shared = use_shared();
        let say = {
            let log = log.clone();
            move |what: &str| log.borrow_mut().push(format!("{what} {turn}"))
        };
        let (cleanup, reads, focus, build) = (say.clone(), say.clone(), say.clone(), say);
        on_cleanup(move || cleanup("clean up"));
        let input = TextInput::new()
            .focus_handle(&field)
            .on_focus(move |_| focus("focus"))
            .placeholder("");
        let old = Column::new().child(input).child(Text::dynamic(move || {
            reads("effect");
            shared.get().to_string()
        }));
        let ask = field.clone();
        let late = asks(move || {
            build("build");
            // What the effect of the one that goes reads, and what its
            // handler would hear.
            shared.set(turn);
            ask.focus();
        });
        Column::new()
            .child(View::from(old).key(turn))
            .child(late)
            .into()
    });
    ui.flush();
    let old = ui.only(WidgetKind::TextInput);
    ui.focus(old);
    seen.borrow_mut().clear();
    turn_to(&mut ui, turn, 1);
    let log = seen.borrow();
    let over = log.iter().position(|line| line == "clean up 0").unwrap();
    let late: Vec<_> = log[over + 1..]
        .iter()
        .filter(|line| line.ends_with(" 0"))
        .collect();
    assert!(late.is_empty(), "{log:?}");
    assert!(log.contains(&"effect 1".to_string()));
}

/// Something with a root of its own that a scope of a row that stays opens:
/// a page, a scope that asks it to start, and a `Dyn` with one that asks it
/// to render.
fn starts_up(web: &WebViewHandle) -> View {
    let (first, then) = (web.clone(), web.clone());
    let render = Dyn::new(move || {
        let web = then.clone();
        asks(move || assert!(web.post_message("render")))
    });
    Column::new()
        .child(page(web))
        .child(asks(move || assert!(first.post_message("initialize"))))
        .child(render)
        .into()
}

/// Each kind of root of its own: what is asked in there goes out in order and
/// at once, and stays if the builder that opened it panics; and the opener
/// has its own queue back. (A table's cell: `runtime/tests/cells.rs`.)
#[test]
fn what_has_a_root_of_its_own_has_its_own_turns() {
    use aluminium_core::runtime::open_window;
    use aluminium_core::view::{show_modal_overlay, show_overlay, OverlayPlacement, Popover};
    type Open = fn(WebViewHandle);
    let kinds: [(&str, Open); 4] = [
        ("a window", |web| {
            open_window(Window::new("second", move || starts_up(&web)));
        }),
        ("an overlay", |web| {
            show_overlay(OverlayPlacement::Center, move || starts_up(&web));
        }),
        ("a modal overlay", |web| {
            show_modal_overlay(OverlayPlacement::Center, move || starts_up(&web));
        }),
        ("a popover", |web| {
            Popover::new(move || starts_up(&web)).show();
        }),
    ];
    for (what, open) in kinds {
        for panics in [false, true] {
            let (own, web) = (WebViewHandle::new(), WebViewHandle::new());
            let (inner, after) = (web.clone(), own.clone());
            let turn = Rc::new(Cell::new(None));
            let out = turn.clone();
            let ui = app(move || {
                let turn = signal(false);
                out.set(Some(turn));
                let (web, own, first) = (inner.clone(), own.clone(), own.clone());
                let row = move |_: usize, opens: &bool| {
                    let (web, own, opens) = (web.clone(), own.clone(), *opens);
                    asks(move || {
                        if opens {
                            own.post_message("before");
                            open(web.clone());
                            own.post_message("after");
                            assert!(!panics, "the builder");
                        }
                    })
                };
                Column::new()
                    .child(page(&first))
                    .child(list_keyed(move || vec![turn.get()], |_| "preview", row))
                    .into()
            });
            ui.core().set_panic_policy(PanicPolicy::Unwind);
            let turn: Signal<bool> = turn.get().unwrap();
            let built = catch_unwind(AssertUnwindSafe(|| turn.set(true)));
            assert_eq!(built.is_err(), panics, "{what}");
            let mut expected = vec!["initialize", "render"];
            if !panics {
                expected.extend(["before", "after"]);
            }
            let sent = texts(&ui.core().flush());
            assert_eq!(sent, expected, "{what}, {panics}");
            assert!(after.post_message("later"));
            assert_eq!(texts(&ui.core().flush()), ["later"], "{what}, {panics}");
        }
    }
}
