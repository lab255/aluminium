//! Work from other threads (`UiHandle`), ops clients hosted by a `UiCore`,
//! and local tasks.

use crate::headless::HeadlessUi;
use crate::prelude::*;
use crate::protocol::{Event, Mutation, Prop, WidgetId, WidgetKind, WindowId};
use crate::runtime::tree::{
    AppEvent, EventMask, NodeEventKind, NodeId, NodeKind, Op, OpError, WindowOptions,
};
use crate::runtime::{spawn_local, ui_handle, SpawnError, UiClosed, UiCore, UiHandle};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

/// `UiHandle` is the one `Send` type: it crosses threads, the core cannot.
#[allow(dead_code)]
fn handle_is_send_sync_clone() {
    fn check<T: Send + Sync + Clone + 'static>() {}
    check::<UiHandle>();
}

/// The counter as ops, under client window 10 (builder windows count up
/// from 1).
fn counter_ops() -> Vec<Op> {
    let n = NodeId;
    vec![
        Op::CreateNode {
            id: n(1),
            kind: NodeKind::Column,
        },
        Op::CreateNode {
            id: n(2),
            kind: NodeKind::Label,
        },
        Op::SetProp {
            id: n(2),
            prop: Prop::Text("count 0".into()),
        },
        Op::CreateNode {
            id: n(3),
            kind: NodeKind::Button,
        },
        Op::SetProp {
            id: n(3),
            prop: Prop::Text("+1".into()),
        },
        Op::Listen {
            id: n(3),
            events: EventMask::CLICKED,
        },
        Op::InsertChild {
            parent: n(1),
            child: n(2),
            before: None,
        },
        Op::InsertChild {
            parent: n(1),
            child: n(3),
            before: None,
        },
        Op::OpenWindow {
            window: WindowId(10),
            options: WindowOptions::new("ops"),
            root: n(1),
        },
    ]
}

/// A builder app whose first window hands out a `UiHandle`.
fn app_with_handle(slot: Rc<RefCell<Option<UiHandle>>>, text: Signal<String>) -> App {
    App::new().window(Window::new("main", move || {
        *slot.borrow_mut() = ui_handle();
        Text::dynamic(move || text.get()).into()
    }))
}

#[test]
fn ops_posted_from_another_thread_apply_after_a_wake() {
    let slot = Rc::default();
    let text = signal(String::from("builder"));
    let mut ui = HeadlessUi::new(app_with_handle(Rc::clone(&slot), text));
    let handle = slot.borrow().clone().expect("a handle while building");
    let worker = std::thread::spawn(move || handle.post_ops(counter_ops()));
    worker.join().unwrap().unwrap();
    assert!(!ui.has_text("count 0"), "nothing applies before the drain");
    ui.flush();
    assert!(ui.has_text("count 0"), "texts: {:?}", ui.texts());
    assert!(ui.has_text("+1") && ui.has_text("builder"));
    assert!(ui.windows[&WindowId(10)].open);
}

/// A signal is `!Send`, so a worker sends a closure that writes it on the
/// UI thread.
#[test]
fn closures_posted_from_another_thread_run_on_the_ui_thread() {
    thread_local! {
        static TEXT: Cell<Option<Signal<String>>> = const { Cell::new(None) };
    }
    let slot = Rc::default();
    let text = signal(String::from("before"));
    TEXT.with(|t| t.set(Some(text)));
    let mut ui = HeadlessUi::new(app_with_handle(Rc::clone(&slot), text));
    let handle = slot.borrow().clone().unwrap();
    let ui_thread = std::thread::current().id();
    let ran_on = Arc::new(Mutex::new(None));
    {
        let ran_on = ran_on.clone();
        std::thread::spawn(move || {
            handle.run_on_ui(move || {
                *ran_on.lock().unwrap() = Some(std::thread::current().id());
                TEXT.with(|t| t.get()).unwrap().set("after".into());
            })
        })
        .join()
        .unwrap()
        .unwrap();
    }
    ui.flush();
    assert_eq!(*ran_on.lock().unwrap(), Some(ui_thread));
    assert!(ui.has_text("after"), "texts: {:?}", ui.texts());
}

#[test]
fn a_waker_is_called_for_each_post_from_any_thread() {
    let core = UiCore::new(App::new());
    core.init();
    let wakes = Arc::new(AtomicUsize::new(0));
    {
        let wakes = wakes.clone();
        core.set_waker(move || {
            wakes.fetch_add(1, Ordering::SeqCst);
        });
    }
    let handle = core.handle();
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let handle = handle.clone();
            std::thread::spawn(move || handle.run_on_ui(|| {}).unwrap())
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(wakes.load(Ordering::SeqCst), 4);
    assert!(core.has_posted_work());
    assert!(core.wake().is_empty());
    assert!(!core.has_posted_work());
}

fn widget_with(batch: &[Mutation], kind: WidgetKind) -> WidgetId {
    batch
        .iter()
        .find_map(|m| match m {
            Mutation::Create { id, kind: k, .. } if *k == kind => Some(*id),
            _ => None,
        })
        .unwrap()
}

/// The acceptance flow for a binding on its own thread: ops in through the
/// handle, `AppEvent`s out through the sink, `SetProp` back in.
#[test]
fn an_ops_client_on_another_thread_runs_the_counter() {
    let core = UiCore::new(App::new());
    core.init();
    let (to_client, from_ui) = std::sync::mpsc::channel::<Vec<AppEvent>>();
    core.set_app_event_sink(move |events| to_client.send(events).unwrap());
    let handle = core.handle();
    let client = std::thread::spawn(move || {
        handle.post_ops(counter_ops()).unwrap();
        let mut count = 0;
        while count < 2 {
            for event in from_ui.recv().unwrap() {
                if let AppEvent::Node {
                    id: NodeId(3),
                    kind: NodeEventKind::Clicked,
                    ..
                } = event
                {
                    count += 1;
                    handle
                        .post_ops(vec![Op::SetProp {
                            id: NodeId(2),
                            prop: Prop::Text(format!("count {count}")),
                        }])
                        .unwrap();
                }
            }
        }
    });
    let mut batch = core.wake();
    while batch.is_empty() {
        std::thread::yield_now();
        batch = core.wake();
    }
    let label = widget_with(&batch, WidgetKind::Label);
    let button = widget_with(&batch, WidgetKind::Button);
    for expected in ["count 1", "count 2"] {
        assert!(core.handle_event(Event::Clicked { id: button }).is_empty());
        let mut batch = core.wake();
        while batch.is_empty() {
            std::thread::yield_now();
            batch = core.wake();
        }
        assert_eq!(
            batch,
            [Mutation::SetProp {
                id: label,
                prop: Prop::Text(expected.into())
            }]
        );
    }
    client.join().unwrap();
}

#[test]
fn a_failing_batch_is_reported_and_the_rest_of_it_skipped() {
    let core = UiCore::new(App::new());
    core.init();
    let handle = core.handle();
    handle
        .post_ops(vec![
            Op::CreateNode {
                id: NodeId(1),
                kind: NodeKind::Label,
            },
            Op::RemoveNode { id: NodeId(9) },
            Op::CreateNode {
                id: NodeId(2),
                kind: NodeKind::Label,
            },
        ])
        .unwrap();
    // A later batch still runs.
    handle
        .post_ops(vec![Op::RemoveNode { id: NodeId(1) }])
        .unwrap();
    core.wake();
    assert_eq!(
        core.take_app_events(),
        [AppEvent::Rejected {
            error: OpError::UnknownNode(NodeId(9)),
            batch: None,
            op: 1,
            node: Some(NodeId(9)),
            request: None,
            lost: 0,
            stale: Vec::new(),
            name: "RemoveNode".into(),
        }]
    );
    assert_eq!(
        core.apply_ops(&[Op::RemoveNode { id: NodeId(2) }]),
        Err(OpError::UnknownNode(NodeId(2))),
        "ops after the failure were not applied"
    );
}

#[test]
fn closing_the_ops_clients_last_window_quits_under_the_policy() {
    let core = UiCore::new(App::new());
    core.init();
    core.apply_ops(&counter_ops()).unwrap();
    core.flush();
    // The client hears the close request and decides.
    core.handle_event(Event::WindowCloseRequested {
        window: WindowId(10),
    });
    assert_eq!(
        core.take_app_events(),
        [AppEvent::Window {
            window: WindowId(10),
            kind: crate::runtime::tree::WindowEventKind::CloseRequested
        }]
    );
    core.apply_ops(&[Op::CloseWindow {
        window: WindowId(10),
    }])
    .unwrap();
    let batch = core.flush();
    assert_eq!(batch.last(), Some(&Mutation::Quit));
    assert_eq!(core.handle().post_ops(vec![]), Err(UiClosed));
}

#[test]
fn a_handle_outliving_its_core_is_refused() {
    let core = UiCore::new(App::new());
    let handle = core.handle();
    assert!(handle.is_open());
    drop(core);
    assert!(!handle.is_open());
    assert_eq!(handle.run_on_ui(|| {}), Err(UiClosed));
}

/// A one-shot channel whose receiver is a future, completed from another
/// thread.
#[derive(Default)]
struct Oneshot {
    value: Option<String>,
    waker: Option<Waker>,
}

struct Recv(Arc<Mutex<Oneshot>>);

impl Future for Recv {
    type Output = String;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<String> {
        let mut slot = self.0.lock().unwrap();
        match slot.value.take() {
            Some(value) => Poll::Ready(value),
            None => {
                slot.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

#[test]
fn spawn_local_runs_a_future_woken_from_another_thread() {
    let channel = Arc::new(Mutex::new(Oneshot::default()));
    let text = signal(String::from("waiting"));
    let app = {
        let channel = channel.clone();
        App::new().window(Window::new("main", move || {
            let channel = channel.clone();
            spawn_local(async move {
                let value = Recv(channel).await;
                text.set(value);
            })
            .unwrap();
            Text::dynamic(move || text.get()).into()
        }))
    };
    let mut ui = HeadlessUi::new(app);
    ui.flush();
    assert!(ui.has_text("waiting"), "pending until woken");
    std::thread::spawn(move || {
        let mut slot = channel.lock().unwrap();
        slot.value = Some("done".into());
        slot.waker.take().expect("polled once").wake();
    })
    .join()
    .unwrap();
    ui.flush();
    assert!(ui.has_text("done"), "texts: {:?}", ui.texts());
    assert_eq!(spawn_local(async {}), Err(SpawnError), "no core current");
}
