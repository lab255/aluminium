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
use aluminium_core::protocol::{Event, TextEdit, WidgetId, WidgetKind, WindowId};

use super::driver::Win32TestDriver;
use super::tests::{nth, serial, window, SETTLE};
use super::tests_drawn_menus::until;
use super::tests_text_service::{machine, may_compose, TextService};

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    GetDlgCtrlID, GetParent, PostMessageW, SendMessageW, EN_KILLFOCUS, WM_CHAR, WM_COMMAND,
    WM_IME_STARTCOMPOSITION,
};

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

/// The window in front (the Text Services Framework serves the thread that
/// has it), and an input method in it. `None`, with a message, where there can
/// be none.
pub(super) fn with_input_method(app: App) -> Option<(TextService, Win32TestDriver)> {
    if !may_compose() {
        return None;
    }
    let mut driver = Win32TestDriver::new(app).expect("start the backend");
    super::driver_front::bring_to_front(driver.window_hwnd(WindowId(1)).unwrap());
    driver.pump(SETTLE);
    let service = TextService::start()?;
    let end = Instant::now() + Duration::from_millis(1000);
    while Instant::now() < end {
        driver.pump(Duration::from_millis(1));
    }
    driver.take_events();
    Some((service, driver))
}

fn has_focus(driver: &Win32TestDriver, id: WidgetId) -> bool {
    // SAFETY: a plain query.
    driver.hwnd(id) == Some(unsafe { GetFocus() })
}

pub(super) fn composing(driver: &Win32TestDriver, id: WidgetId) -> bool {
    let st = driver.session().shared.state.borrow();
    st.content.widgets.get(&id.0).is_some_and(|w| w.composing)
}

struct Stage {
    /// Ends before the windows do.
    service: TextService,
    driver: Win32TestDriver,
    script: Script,
    fields: [WidgetId; 2],
    /// What the backend told of the first field since it was cleared.
    told: Vec<Event>,
}

impl Stage {
    fn new(table: bool) -> Option<Self> {
        let script = Script::default();
        let (service, driver) = with_input_method(app(&script, table))?;
        let mut stage = Stage {
            fields: [0, 1].map(|n| nth(&driver, WidgetKind::TextInput, n)),
            service,
            driver,
            script,
            told: Vec::new(),
        };
        stage.pump();
        Some(stage)
    }

    fn pump(&mut self) {
        self.driver.pump(Duration::from_millis(1));
        let first = self.fields[0];
        self.told
            .extend(self.driver.take_events().into_iter().filter(|e| match e {
                Event::TextEdited(edit) => edit.id == first,
                Event::TextChanged { id, .. } | Event::FocusChanged { id, .. } => *id == first,
                _ => false,
            }));
    }

    fn run_for(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            self.pump();
        }
    }

    /// Whether `done` within five seconds.
    fn comes(&mut self, done: impl Fn(&Self) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while !done(self) {
            if Instant::now() > end {
                return false;
            }
            self.pump();
        }
        true
    }

    fn order(&mut self, order: Order) {
        self.script.orders.borrow_mut().push(order);
    }

    /// The app does `order`, and its focus change, if any, has been reported.
    fn carried_out(&mut self, order: Order) {
        self.order(order);
        let done = self.comes(|s| {
            s.script.orders.borrow().is_empty()
                && match order {
                    Order::Focus(n) => has_focus(&s.driver, s.fields[n]),
                    Order::FocusButton => !s.fields.iter().any(|f| has_focus(&s.driver, *f)),
                    Order::Write => true,
                }
                && s.driver.focused() == s.driver.session().shared.reported_focus.get()
        });
        assert!(done, "waited in vain: {order:?}");
    }

    fn shown(&self) -> [String; 2] {
        let text = |id| self.driver.snapshot(id).and_then(|s| s.text);
        self.fields.map(|id| text(id).unwrap_or_default())
    }

    /// Both fields empty, the focus on the button, nothing told.
    fn clear(&mut self) {
        self.carried_out(Order::FocusButton);
        for id in self.fields {
            let empty = NativeAction::SetText(String::new());
            self.driver.perform(id, empty);
        }
        let empty = self.comes(|s| s.script.known.borrow().iter().all(String::is_empty));
        assert!(empty, "the fields are not empty");
        self.run_for(20);
        self.script.at_blur.take();
        self.told.clear();
    }

    /// What was told after the marked text: the texts that are not marked,
    /// and the focus going (`None`), in order.
    fn after_marked(&self) -> Vec<Option<TextEdit>> {
        let told = self.told.iter().filter_map(|e| match e {
            Event::TextEdited(edit) if !edit.composing => Some(Some(edit.clone())),
            Event::TextChanged { id, text } => Some(Some(TextEdit::new(*id, text.clone()))),
            Event::FocusChanged { focused: false, .. } => Some(None),
            _ => None,
        });
        told.collect()
    }

    /// One round: compose in the first field, `around` in the middle of it;
    /// what is wrong with its end.
    fn round(&mut self, gap: u64, around: &[Order], steps: usize) -> Result<(), String> {
        let kana: Vec<char> = "かなの文字をながく".chars().collect();
        let text = |n: usize| kana[..n].iter().collect::<String>();
        let leaves = around.iter().any(|o| *o != Order::Write);
        let written = around.contains(&Order::Write);
        self.clear();
        self.order(Order::Focus(0));
        self.run_for(gap);
        // Refused until something that composes has the focus.
        let end = Instant::now() + Duration::from_secs(5);
        while let Err(error) = self.service.begin(&text(1)) {
            if Instant::now() > end {
                return Err(format!("nothing takes a composition: {error}"));
            }
            self.pump();
        }
        // Windows posts the news of it.
        if !self.comes(|s| composing(&s.driver, s.fields[0])) {
            let _ = self.service.commit();
            return Err("the field does not compose".into());
        }
        let mut shown = text(1);
        for step in 2..=steps {
            if step == steps / 2 + 1 {
                if !composing(&self.driver, self.fields[0]) {
                    let _ = self.service.commit();
                    return Err("the field composes no more".into());
                }
                for order in around {
                    self.carried_out(*order);
                }
                if leaves {
                    break;
                }
            }
            self.service
                .show(&text(step))
                .map_err(|e| format!("the composition does not go on: {e}"))?;
            shown = text(step);
            self.run_for(3);
        }
        if self.service.ended() != leaves {
            return Err(format!("ended by the field: {}", self.service.ended()));
        }
        if !leaves {
            self.service.commit().map_err(|e| e.to_string())?;
        }
        // One text, and the focus going only after it.
        let edit = TextEdit::new(self.fields[0], shown.clone()).discarded_text(written);
        let mut expected = vec![Some(edit)];
        if leaves {
            expected.push(None);
        }
        self.comes(|s| s.after_marked().len() >= expected.len());
        // Whatever else is under way, to be found out.
        self.run_for(30);
        let told = self.after_marked();
        if told != expected {
            return Err(format!("composed {shown:?}, told {told:?}"));
        }
        let (fields, known) = (self.shown(), self.script.known.borrow().clone());
        if fields != known || fields != [shown.clone(), String::new()] {
            return Err(format!(
                "composed {shown:?}, the fields have {fields:?}, the app {known:?}"
            ));
        }
        if composing(&self.driver, self.fields[0]) {
            return Err("the field still composes".into());
        }
        Ok(())
    }
}

/// The app hears a composition's end with the text it committed, and a
/// focus that is gone after it: what it does then, it does with the text.
#[test]
fn the_text_is_there_when_the_app_hears_the_focus_is_gone() {
    let _serial = serial();
    let Some(mut stage) = Stage::new(false) else {
        return;
    };
    stage.round(50, &[Order::FocusButton], 5).unwrap();
    assert_eq!(stage.script.at_blur.borrow()[0], "かな");
}

/// The input method of the tests is gone with them, though they fail: this
/// may be somebody's own machine.
#[test]
fn a_test_that_fails_leaves_the_machine_as_it_was() {
    let _serial = serial();
    let before = machine();
    let Some(mut stage) = Stage::new(false) else {
        return;
    };
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        stage.round(0, &[Order::FocusButton], 3).unwrap();
        // As a failed assertion, without its message in the log.
        std::panic::resume_unwind(Box::new("on purpose"));
    }));
    let why = failed.expect_err("it fails");
    let why = why.downcast_ref::<&str>();
    assert_eq!(why, Some(&"on purpose"), "it failed before");
    assert_eq!(machine(), before);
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
fn rounds(stage: Option<Stage>, count: usize) {
    let Some(mut stage) = stage else { return };
    let mut wrong = Vec::new();
    for round in 0..count {
        let around = AROUND[round % 6];
        let gap = [0, 0, 5, 10, 20, 30, 50][round % 7];
        let steps = [2, 3, 5, 9][round / 6 % 4];
        if let Err(what) = stage.round(gap, around, steps) {
            wrong.push(format!("round {round}, {gap} ms, {around:?}: {what}"));
        }
        // Enough to see what is wrong, and each may have waited for long.
        if wrong.len() == 12 {
            println!("the rest is left out");
            break;
        }
    }
    println!("{count} rounds, {} wrong", wrong.len());
    assert!(
        wrong.is_empty(),
        "{} of {count} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(stage.driver.take_error().is_none());
}

fn how_many() -> usize {
    let asked = std::env::var("ALUMINIUM_IME_ROUNDS").ok();
    asked.map_or(42, |n| n.parse().expect("a number of rounds"))
}

#[test]
fn composed_text_stays_whenever_the_app_moves_the_focus() {
    let _serial = serial();
    rounds(Stage::new(false), how_many());
}

#[test]
fn composed_text_stays_in_a_table_s_cell() {
    let _serial = serial();
    rounds(Stage::new(true), how_many() / 2);
}

/// Some input methods (Microsoft's for Chinese) tell the end of a composition
/// to the window that has the focus afterwards. The field's is over all the
/// same: it is told once, and what the app wrote meanwhile does not wait for
/// good. Here no input method answers at all.
#[test]
fn a_composition_is_over_with_the_focus_though_nobody_says_so() {
    let _serial = serial();
    if !may_compose() {
        return;
    }
    let script = Script::default();
    let mut driver = Win32TestDriver::new(app(&script, false)).expect("start the backend");
    driver.pump(SETTLE);
    let field = nth(&driver, WidgetKind::TextInput, 0);
    let run = |driver: &mut Win32TestDriver, order: Order| {
        script.orders.borrow_mut().push(order);
        until(driver, "the app's order", |driver| {
            script.orders.borrow().is_empty()
                && driver.focused() == driver.session().shared.reported_focus.get()
        });
    };
    run(&mut driver, Order::Focus(0));
    driver.compose_text(field, "か").unwrap();
    run(&mut driver, Order::Write);
    assert!(composing(&driver, field));
    driver.take_events();
    run(&mut driver, Order::FocusButton);
    assert!(!composing(&driver, field));
    let events = driver.take_events();
    let ends = events
        .iter()
        .filter(|e| matches!(e, Event::TextEdited(edit) if edit.id == field && !edit.composing));
    assert_eq!(ends.count(), 1, "{events:?}");
    let shown = driver.snapshot(field).unwrap().text;
    assert_eq!(shown.as_deref(), Some("from the app"));
    assert_eq!(script.known.borrow()[0], "from the app");
}

/// What the app does when it hears the number.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reply {
    Nothing,
    Write,
    FocusField,
    Remove,
}

struct Numbers {
    service: TextService,
    driver: Win32TestDriver,
    field: WidgetId,
    leave: Rc<std::cell::Cell<bool>>,
    heard: Rc<RefCell<Vec<f64>>>,
}

impl Numbers {
    fn new(reply: Reply) -> Option<Self> {
        let (heard, leave) = (Rc::new(RefCell::default()), Rc::default());
        let (log, left): (Rc<RefCell<Vec<f64>>>, Rc<std::cell::Cell<bool>>) =
            (Rc::clone(&heard), Rc::clone(&leave));
        let (service, mut driver) = with_input_method(window(move || {
            let (value, shown) = (signal(0.0), signal(true));
            let (field, button) = (FocusHandle::new(), FocusHandle::new());
            let (left, away) = (left.clone(), button.clone());
            interval(10, move || {
                if left.take() {
                    away.focus();
                }
            })
            .detach();
            let log = log.clone();
            Column::new()
                .child(Dyn::new(move || {
                    if !shown.get() {
                        return Text::new("removed").into();
                    }
                    let (log, back) = (log.clone(), field.clone());
                    NumberInput::new(0.0, 999.0)
                        .bind(value)
                        .focus_handle(&field)
                        .on_change(move |v| {
                            log.borrow_mut().push(v);
                            match reply {
                                Reply::Nothing => {}
                                Reply::Write => value.set(7.0),
                                Reply::FocusField => back.focus(),
                                Reply::Remove => shown.set(false),
                            }
                        })
                        .into()
                }))
                .child(Button::new("away").focus_handle(&button))
                .into()
        }))?;
        let field = nth(&driver, WidgetKind::NumberInput, 0);
        driver.perform(field, NativeAction::Focus);
        driver.pump(SETTLE);
        // The number that is there is replaced.
        // SAFETY: a message to a live control of this thread.
        unsafe {
            let all = LPARAM(-1);
            SendMessageW(driver.hwnd(field).unwrap(), EM_SETSEL, None, Some(all));
        }
        Some(Numbers {
            service,
            driver,
            field,
            leave,
            heard,
        })
    }

    /// Type `digit` on the keyboard, no input method in it.
    fn digit(&mut self, digit: char) {
        let hwnd = self.driver.hwnd(self.field).unwrap();
        // SAFETY: posting to a live control of this thread.
        unsafe { PostMessageW(Some(hwnd), WM_CHAR, WPARAM(digit as usize), LPARAM(1)) }.unwrap();
        until(&mut self.driver, "the digit", |_| {
            super::text::get_window_text(hwnd) == digit.to_string()
        });
    }

    /// Handle what is there, and what comes of it.
    fn run(&mut self) {
        self.driver.pump(SETTLE);
    }

    /// The field has heard of the composition, and has had the time to tell
    /// more.
    fn composes(&mut self) {
        let field = self.field;
        until(&mut self.driver, "a composition", |driver| {
            composing(driver, field)
        });
        self.run();
    }

    /// The app moves the focus away, from its timer, and has heard what comes
    /// of that.
    fn leave(&mut self) {
        self.leave.set(true);
        let leave = self.leave.clone();
        until(&mut self.driver, "the focus moves", |driver| {
            let shared = &driver.session().shared;
            !leave.get()
                && shared.pending.borrow().is_empty()
                && driver.focused() == shared.reported_focus.get()
        });
        self.run();
    }

    /// The values the backend told.
    fn told(&mut self) -> Vec<f64> {
        let events = self.driver.take_events().into_iter();
        let values = events.filter_map(|e| match e {
            Event::ValueChanged { value, .. } => Some(value),
            _ => None,
        });
        values.collect()
    }

    fn shows(&self) -> Option<String> {
        self.driver
            .hwnd(self.field)
            .map(super::text::get_window_text)
    }
}

/// A number field commits when the focus leaves, once, and with what the
/// input method commits then, whether or not a digit was typed before it. What
/// the app does when it hears the number stands.
#[test]
fn a_composed_number_is_committed_once_when_the_focus_leaves() {
    let _serial = serial();
    for reply in [
        Reply::Nothing,
        Reply::Write,
        Reply::FocusField,
        Reply::Remove,
    ] {
        for typed in [false, true] {
            let Some(mut n) = Numbers::new(reply) else {
                return;
            };
            if typed {
                n.digit('5');
            }
            n.service.begin("1").unwrap();
            n.service.show("12").unwrap();
            n.composes();
            assert_eq!(
                n.told(),
                [0.0; 0],
                "{reply:?}, typed {typed}: before its end"
            );
            n.leave();
            let number = if typed { 512.0 } else { 12.0 };
            let what = format!("{reply:?}, typed {typed}, the field shows {:?}", n.shows());
            assert_eq!(*n.heard.borrow(), [number], "{what}");
            assert_eq!(n.told(), [number], "{what}");
            let shown = match reply {
                Reply::Nothing | Reply::FocusField => Some(number.to_string()),
                Reply::Write => Some("7".into()),
                Reply::Remove => None,
            };
            assert_eq!(n.shows(), shown, "{what}");
            let back = reply == Reply::FocusField;
            assert_eq!(has_focus(&n.driver, n.field), back, "{what}");
            // Left again with nothing typed, it has nothing to say.
            n.leave();
            assert_eq!(n.told(), [0.0; 0], "{what}: once more");
            assert!(n.driver.take_error().is_none());
        }
    }
}

/// While the field composes, the focus leaving commits nothing: the end of the
/// composition does, with the whole number. The field is told of the focus
/// here before its composition is over; an `EDIT` of today ends it first.
#[test]
fn a_number_that_is_being_composed_is_not_committed() {
    let _serial = serial();
    let Some(mut n) = Numbers::new(Reply::Nothing) else {
        return;
    };
    n.digit('5');
    n.service.begin("1").unwrap();
    n.composes();
    let field = n.driver.hwnd(n.field).unwrap();
    // SAFETY: the control's own notification, to its parent.
    unsafe {
        let id = GetDlgCtrlID(field) as usize & 0xFFFF;
        let what = WPARAM((EN_KILLFOCUS as usize) << 16 | id);
        let from = LPARAM(field.0 as isize);
        SendMessageW(
            GetParent(field).unwrap(),
            WM_COMMAND,
            Some(what),
            Some(from),
        );
    }
    assert_eq!(n.told(), [0.0; 0]);
    n.leave();
    assert_eq!(n.told(), [51.0]);
}

/// No input method tells the number field that the composition is over: it is
/// with the focus, and the number is committed.
#[test]
fn a_composed_number_is_committed_though_nobody_says_so() {
    let _serial = serial();
    let Some(mut n) = Numbers::new(Reply::Nothing) else {
        return;
    };
    n.digit('5');
    let field = n.driver.hwnd(n.field);
    // SAFETY: posting to a live control of this thread.
    unsafe { PostMessageW(field, WM_IME_STARTCOMPOSITION, WPARAM(0), LPARAM(0)) }.unwrap();
    n.composes();
    n.leave();
    assert!(!composing(&n.driver, n.field));
    assert_eq!(n.told(), [5.0]);
}

/// Cancelled, the composition leaves the digit typed before it, which is
/// committed when the focus leaves.
#[test]
fn a_number_typed_before_a_cancelled_composition_is_committed() {
    let _serial = serial();
    let Some(mut n) = Numbers::new(Reply::Nothing) else {
        return;
    };
    n.digit('5');
    n.service.begin("1").unwrap();
    n.composes();
    n.service.show("").unwrap();
    n.service.commit().unwrap();
    n.run();
    assert!(!composing(&n.driver, n.field));
    assert_eq!(n.told(), [0.0; 0]);
    n.leave();
    assert_eq!(n.told(), [5.0]);
    assert_eq!(n.shows().as_deref(), Some("5"));
}
