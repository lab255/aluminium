//! Composed text and the focus: what a user composes in a field stays there,
//! whenever the app moves the focus, and the app hears it. The input method
//! is a small one of the tests' own (`tests_text_service.rs`), so Windows
//! sends the messages, as with an installed one.
//!
//! `ALUMINIUM_IME_ROUNDS=500` runs that many rounds of the long test.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::components::content::{Cell, Table, TableColumn};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{WidgetId, WidgetKind, WindowId};

use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start, window, SETTLE};
use super::tests_text_service::TextService;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::Ime::{ImmGetContext, ImmReleaseContext};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;

/// What the app does when told, and what it heard.
#[derive(Clone, Default)]
struct Script {
    orders: Rc<RefCell<Vec<Order>>>,
    /// Each field's text as the app has it, and at its last blur.
    known: Rc<RefCell<[String; 2]>>,
    at_blur: Rc<RefCell<[String; 2]>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Order {
    Focus(usize),
    FocusButton,
    Write,
}

/// Two fields and a button in the default theme, whose button the backend's
/// own window draws; in the rows of a table with `table`.
fn app(script: &Script, table: bool) -> App {
    let script = script.clone();
    window(move || {
        let texts = [signal(String::new()), signal(String::new())];
        let fields = [FocusHandle::new(), FocusHandle::new()];
        let button = FocusHandle::new();
        let (orders, f, b) = (script.orders.clone(), fields.clone(), button.clone());
        interval(10, move || {
            for order in orders.take() {
                match order {
                    Order::Focus(n) => f[n].focus(),
                    Order::FocusButton => b.focus(),
                    Order::Write => texts[0].set("from the app".into()),
                }
            }
        })
        .detach();
        let (known, at_blur) = (script.known.clone(), script.at_blur.clone());
        let field = Rc::new(move |n: usize| -> View {
            let at_blur = at_blur.clone();
            TextInput::new()
                .bind(texts[n])
                .focus_handle(&fields[n])
                .on_focus(move |on| {
                    if !on {
                        at_blur.borrow_mut()[n] = texts[n].get();
                    }
                })
                .into()
        });
        let content = Column::new()
            .child(Text::dynamic(move || {
                *known.borrow_mut() = [texts[0].get(), texts[1].get()];
                String::new()
            }))
            .child(Button::new("away").focus_handle(&button));
        if table {
            content
                .child(
                    Table::new(|| vec![0usize, 1], |n: &usize| *n)
                        .label("Notes")
                        .column(TableColumn::new("note", "Note", move |n: &usize| {
                            let (field, n) = (field.clone(), *n);
                            Cell::view(move || field(n))
                        })),
                )
                .into()
        } else {
            content.child(field(0)).child(field(1)).into()
        }
    })
}

struct Stage {
    /// Ends before the windows do.
    service: TextService,
    driver: Win32TestDriver,
    script: Script,
    fields: [WidgetId; 2],
}

impl Stage {
    fn new(table: bool) -> Self {
        let script = Script::default();
        let mut driver = Win32TestDriver::new(app(&script, table)).expect("start the backend");
        // The Text Services Framework serves the thread in front.
        super::driver_front::bring_to_front(driver.window_hwnd(WindowId(1)).unwrap());
        driver.pump(SETTLE);
        let mut fields: Vec<WidgetId> = {
            let st = driver.session().shared.state.borrow();
            let inputs = st.widgets.iter();
            inputs
                .filter(|(_, w)| w.kind == WidgetKind::TextInput)
                .map(|(id, _)| WidgetId(*id))
                .collect()
        };
        fields.sort_by_key(|id| id.0);
        let service = TextService::start().expect("the Text Services Framework");
        service.use_japanese().expect("a Japanese input method");
        let mut stage = Stage {
            driver,
            script,
            fields: [fields[0], fields[1]],
            service,
        };
        stage.run_for(1000);
        stage
            .service
            .use_japanese()
            .expect("a Japanese input method");
        stage
    }

    fn run_for(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            self.driver.pump(Duration::from_millis(1));
        }
    }

    fn wait_until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !done(self) {
            assert!(Instant::now() < end, "waited in vain: {what}");
            self.driver.pump(Duration::from_millis(1));
        }
    }

    fn order(&mut self, order: Order) {
        self.script.orders.borrow_mut().push(order);
    }

    fn carried_out(&mut self, order: Order) {
        self.order(order);
        self.wait_until("an order", |s| s.script.orders.borrow().is_empty());
        self.driver.pump(Duration::from_millis(20));
    }

    fn has_focus(&self, n: usize) -> bool {
        // SAFETY: a plain query.
        self.driver.hwnd(self.fields[n]) == Some(unsafe { GetFocus() })
    }

    fn shown(&self) -> [String; 2] {
        let text = |id| self.driver.snapshot(id).and_then(|s| s.text);
        self.fields.map(|id| text(id).unwrap_or_default())
    }

    /// Both fields empty, the focus on the button.
    fn clear(&mut self) {
        self.carried_out(Order::FocusButton);
        for id in self.fields {
            let empty = NativeAction::SetText(String::new());
            self.driver.perform(id, empty);
        }
        self.wait_until("empty fields", |s| {
            s.script.known.borrow().iter().all(String::is_empty)
        });
        self.script.at_blur.take();
    }
}

fn has_context(hwnd: HWND) -> bool {
    // SAFETY: a live window of this thread; the context goes back.
    unsafe {
        let context = ImmGetContext(hwnd);
        let _ = ImmReleaseContext(hwnd, context);
        !context.is_invalid()
    }
}

/// Windows gives each window of ours an input context: only text fields keep
/// it, or an input method composes in a button.
#[test]
fn only_a_text_field_has_an_input_context() {
    let _serial = serial();
    let content = || {
        Column::new()
            .child(Button::new("button"))
            .child(Checkbox::new("box"))
            .child(Slider::new(0.0, 1.0))
            .child(TextInput::new())
            .child(TextArea::new())
            .child(NumberInput::new(0.0, 9.0))
            .into()
    };
    let mut themed = Win32TestDriver::new(window(content)).expect("start the backend");
    themed.pump(SETTLE);
    let check = |driver: &Win32TestDriver| {
        let root = driver.window_hwnd(WindowId(1)).unwrap();
        assert!(!has_context(root), "the window");
        let mut fields = 0;
        for id in driver.widgets() {
            let kind = driver.snapshot(id).unwrap().kind;
            let field = matches!(
                kind,
                WidgetKind::TextInput | WidgetKind::TextArea | WidgetKind::NumberInput
            );
            fields += usize::from(field);
            assert_eq!(has_context(driver.hwnd(id).unwrap()), field, "{kind:?}");
        }
        assert!(fields >= 2, "{fields} fields");
    };
    check(&themed);
    drop(themed);
    check(&start(window(content)));
}

/// The app hears a composition's end with the text it committed, and a
/// focus that is gone after it: what it does then, it does with the text.
#[test]
fn the_text_is_there_when_the_app_hears_the_focus_is_gone() {
    let _serial = serial();
    let mut stage = Stage::new(false);
    stage.clear();
    stage.carried_out(Order::Focus(0));
    stage.wait_until("the focus", |s| s.has_focus(0));
    stage.service.begin("か").unwrap();
    stage.service.show("かな").unwrap();
    stage.carried_out(Order::FocusButton);
    assert_eq!(stage.script.at_blur.borrow()[0], "かな");
    assert_eq!(stage.script.known.borrow()[0], "かな");
    assert_eq!(stage.shown()[0], "かな");
}

const AROUND: [&[Order]; 6] = [
    &[],
    &[Order::FocusButton],
    &[Order::FocusButton, Order::Focus(0)],
    &[Order::Focus(1)],
    &[Order::Write, Order::FocusButton],
    &[Order::Write, Order::Focus(1)],
];

/// The input method begins as soon as anything takes a composition, or some
/// time after, and the app writes and moves the focus in the middle of it.
fn rounds(stage: &mut Stage, count: usize) {
    let mut lost = Vec::new();
    for round in 0..count {
        let around = AROUND[round % 6];
        let gap = [0, 0, 5, 10, 20, 30, 50][round % 7];
        let steps = [2, 3, 5, 9][round / 6 % 4];
        stage.clear();
        stage.order(Order::Focus(0));
        stage.run_for(gap);
        let kana: Vec<char> = "かなの文字をながく".chars().collect();
        let text = |n: usize| kana[..n].iter().collect::<String>();
        let end = Instant::now() + Duration::from_secs(5);
        // Refused until a text field has the focus.
        while let Err(error) = stage.service.begin(&text(1)) {
            assert!(
                Instant::now() < end,
                "round {round}: nothing takes it: {error}"
            );
            stage.driver.pump(Duration::from_millis(1));
        }
        let mut shown = text(1);
        for step in 2..=steps {
            if step == steps / 2 + 1 {
                for order in around {
                    stage.carried_out(*order);
                }
            }
            if stage.service.ended() || stage.service.show(&text(step)).is_err() {
                break;
            }
            shown = text(step);
            stage.driver.pump(Duration::from_millis(3));
        }
        if !stage.service.ended() {
            stage.service.commit().unwrap();
        }
        // Nothing else comes: the queue is empty after this.
        stage.driver.pump(Duration::from_millis(50));
        let (fields, known) = (stage.shown(), stage.script.known.borrow().clone());
        if fields != known || fields != [shown.clone(), String::new()] {
            lost.push(format!(
                "round {round}, {gap} ms, {around:?}: composed {shown:?}, the fields have \
                 {fields:?}, the app {known:?}"
            ));
        }
    }
    assert!(
        lost.is_empty(),
        "{} of {count} lost text:\n{}",
        lost.len(),
        lost.join("\n")
    );
    assert!(stage.driver.take_error().is_none());
    println!("{count} rounds");
}

fn how_many() -> usize {
    let asked = std::env::var("ALUMINIUM_IME_ROUNDS").ok();
    asked.map_or(42, |n| n.parse().expect("a number of rounds"))
}

#[test]
fn composed_text_stays_whenever_the_app_moves_the_focus() {
    let _serial = serial();
    rounds(&mut Stage::new(false), how_many());
}

#[test]
fn composed_text_stays_in_a_table_s_cell() {
    let _serial = serial();
    rounds(&mut Stage::new(true), how_many() / 2);
}

/// A number field commits when the focus leaves, which is before it has what
/// the input method commits then: the app hears that number all the same.
#[test]
fn a_composed_number_is_committed_when_the_focus_leaves() {
    let _serial = serial();
    let heard = Rc::new(RefCell::new(Vec::new()));
    let (log, leave) = (heard.clone(), Rc::new(std::cell::Cell::new(false)));
    let left = leave.clone();
    let mut driver = Win32TestDriver::new(window(move || {
        let (button, log, left) = (FocusHandle::new(), log.clone(), left.clone());
        let away = button.clone();
        interval(10, move || {
            if left.take() {
                away.focus();
            }
        })
        .detach();
        Column::new()
            .child(NumberInput::new(0.0, 999.0).on_change(move |v| log.borrow_mut().push(v)))
            .child(Button::new("away").focus_handle(&button))
            .into()
    }))
    .expect("start the backend");
    super::driver_front::bring_to_front(driver.window_hwnd(WindowId(1)).unwrap());
    driver.pump(SETTLE);
    let number = nth(&driver, WidgetKind::NumberInput, 0);
    let service = TextService::start().expect("the Text Services Framework");
    for _ in 0..2 {
        service.use_japanese().expect("a Japanese input method");
        let end = Instant::now() + Duration::from_millis(1000);
        while Instant::now() < end {
            driver.pump(Duration::from_millis(1));
        }
    }
    driver.perform(number, NativeAction::Focus);
    // In front of the 0 that is there.
    service.begin("1").unwrap();
    service.show("12").unwrap();
    leave.set(true);
    let end = Instant::now() + Duration::from_secs(5);
    while heard.borrow().is_empty() && Instant::now() < end {
        driver.pump(Duration::from_millis(1));
    }
    let shows = super::widgets::get_window_text(driver.hwnd(number).unwrap());
    assert!(shows.contains("12"), "the field shows {shows:?}");
    assert_eq!(*heard.borrow(), [shows.parse::<f64>().unwrap()]);
}
