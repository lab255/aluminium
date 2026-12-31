//! A backend that queues events, around the real core: the app writes a text
//! field while edits of the user's in it are queued. In every order the app
//! and the field have the same text once the queue is empty
//! (docs/BACKEND_CONTRACT.md, "A queued edit").

use aluminium_core::prelude::*;
use aluminium_core::protocol::*;
use aluminium_core::tree::*;
use aluminium_core::{App, UiCore};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

/// The app: what it has, and how it writes a text of its own.
struct TestApp {
    core: UiCore,
    text: Box<dyn Fn() -> String>,
    write: Box<dyn Fn(String)>,
    /// A client of the ops: what it has heard and not answered.
    inbox: Rc<RefCell<VecDeque<AppEvent>>>,
    /// It answers the next of these.
    answer: Box<dyn Fn()>,
    at_once: bool,
}

/// A backend with one text field.
struct Shell {
    app: TestApp,
    id: WidgetId,
    queue: VecDeque<Event>,
    untold: UntoldValues,
    shown: String,
    /// What is composed over: the text before.
    composing: Option<String>,
    /// A write that waits for the end of the composition.
    held: Option<String>,
    /// Writes that the field got.
    writes: Vec<String>,
    /// The app wrote while something was queued.
    wrote: bool,
    /// The last edit was not told, and the app had written none.
    lost: bool,
}

impl Shell {
    fn of(app: TestApp) -> Self {
        let batch = app.core.init();
        let id = batch.iter().find_map(|m| match m {
            Mutation::Create { id, kind, .. } if *kind == WidgetKind::TextInput => Some(*id),
            _ => None,
        });
        Shell {
            app,
            id: id.expect("the field"),
            queue: VecDeque::new(),
            untold: UntoldValues::default(),
            shown: String::new(),
            composing: None,
            held: None,
            writes: Vec::new(),
            wrote: false,
            lost: false,
        }
    }

    fn edited(&mut self, edit: impl Fn(TextEdit) -> TextEdit) {
        let edit = edit(TextEdit::new(self.id, self.shown.clone()));
        let event = Event::TextEdited(edit);
        self.untold.queued(&event);
        self.queue.push_back(event);
        self.lost = false;
    }

    /// The user types `c`.
    fn types(&mut self, c: char) {
        self.shown.push(c);
        self.edited(|edit| edit);
    }

    fn composes(&mut self, c: char) {
        let before = self.composing.get_or_insert_with(|| self.shown.clone());
        self.shown = format!("{before}{c}");
        self.edited(|edit| edit.composing(true));
    }

    fn ends(&mut self, committed: Option<char>) {
        let before = self.composing.take().expect("a composition");
        self.shown = before;
        self.shown.extend(committed);
        let discarded = self.held.take().is_some();
        self.edited(|edit| {
            let edit = edit.discarded_text(discarded);
            edit.cancelled(committed.is_none())
        });
    }

    /// The turn of the next event.
    fn next(&mut self, told: bool) {
        let Some(mut event) = self.queue.pop_front() else {
            return;
        };
        // A draft decides nothing: its end is still to come.
        let last = self.queue.is_empty() && self.composing.is_none();
        let wrote = self.wrote;
        self.wrote &= !last;
        let shows = match told {
            true => self.untold.told(&mut event),
            false => self.untold.dropped(&event),
        };
        if let Some(shows) = shows {
            self.show(shows);
        }
        if !told {
            self.lost = last && !wrote;
            return;
        }
        let batch = self.app.core.handle_event(event);
        self.apply(batch);
        let heard = self.app.core.take_app_events();
        self.app.inbox.borrow_mut().extend(heard);
        if self.app.at_once {
            self.answer_all();
        }
        self.flush();
    }

    /// The client answers one thing it has heard.
    fn answer(&mut self) {
        (self.app.answer)();
        self.flush();
    }

    fn answer_all(&mut self) {
        while !self.app.inbox.borrow().is_empty() {
            self.answer();
        }
    }

    /// The app writes, from a timer.
    fn write(&mut self, text: &str) {
        (self.app.write)(text.into());
        self.flush();
    }

    fn flush(&mut self) {
        let batch = self.app.core.flush();
        self.apply(batch);
    }

    fn apply(&mut self, batch: Vec<Mutation>) {
        for mutation in batch {
            let waits = !self.queue.is_empty() || self.composing.is_some();
            if self.text_in(&mutation).is_some() && waits {
                self.wrote = true;
            }
            if !self.untold.holds_back(&mutation) {
                self.show(mutation);
            }
        }
    }

    fn text_in(&self, mutation: &Mutation) -> Option<String> {
        match mutation {
            Mutation::SetProp {
                id,
                prop: Prop::Text(text),
            } if *id == self.id => Some(text.clone()),
            _ => None,
        }
    }

    fn show(&mut self, mutation: Mutation) {
        let Some(text) = self.text_in(&mutation) else {
            return;
        };
        self.lost = false;
        if self.composing.is_some() {
            self.held = Some(text);
            return;
        }
        self.writes.push(text.clone());
        self.shown = text;
    }

    /// Everything that is under way comes to its end.
    fn settle(&mut self) {
        if self.composing.is_some() {
            self.ends(Some('z'));
        }
        while !self.queue.is_empty() {
            self.next(true);
        }
        self.answer_all();
    }

    fn agree(&self, case: &str) {
        assert_eq!(self.shown, (self.app.text)(), "{case}");
    }
}

/// What the app makes of the user's text; nothing if it leaves it.
type Rewrite = fn(&str) -> Option<String>;

const REWRITES: [(&str, Rewrite); 3] = [
    ("keeps", |_| None),
    ("capitals", |text| Some(text.to_uppercase())),
    // As a mask does.
    ("two at most", |text| Some(text.chars().take(2).collect())),
];

fn signals(rewrite: Rewrite) -> TestApp {
    let text = signal(String::new());
    let core = UiCore::new(App::new().window(Window::new("w", move || {
        let field = TextInput::new().bind(text);
        field
            .on_input(move |typed| {
                if let Some(own) = rewrite(&typed) {
                    text.set(own);
                }
            })
            .into()
    })));
    TestApp {
        core,
        text: Box::new(move || text.get()),
        write: Box::new(move |own| text.set(own)),
        inbox: Rc::default(),
        answer: Box::new(|| {}),
        at_once: true,
    }
}

const NODE: NodeId = NodeId(2);

/// A client of the ops, which gives each write the number of the last edit it
/// has heard (`Op::SetText`). What is being composed is not a text it keeps.
fn ops(rewrite: Rewrite, at_once: bool) -> TestApp {
    let core = UiCore::new(App::new().name("Ops"));
    let root = NodeId(1);
    core.apply_ops(&[
        Op::CreateNode {
            id: root,
            kind: NodeKind::Column,
        },
        Op::CreateNode {
            id: NODE,
            kind: NodeKind::TextInput,
        },
        Op::Listen {
            id: NODE,
            events: EventMask::TEXT,
        },
        Op::InsertChild {
            parent: root,
            child: NODE,
            before: None,
        },
        Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new("o"),
            root,
        },
    ])
    .unwrap();
    let has = Rc::new(RefCell::new(String::new()));
    let seen = Rc::new(Cell::new(0));
    // The last write was made with something still to hear.
    let crossed = Rc::new(Cell::new(false));
    let inbox: Rc<RefCell<VecDeque<AppEvent>>> = Rc::default();
    let write = {
        let (core, has, seen) = (core.clone(), has.clone(), seen.clone());
        let (inbox, crossed) = (inbox.clone(), crossed.clone());
        move |text: String| {
            crossed.set(!inbox.borrow().is_empty());
            has.replace(text.clone());
            let (id, seq) = (NODE, seen.get());
            core.apply_ops(&[Op::SetText { id, text, seq }]).unwrap();
        }
    };
    let answer = {
        let (write, has, inbox) = (write.clone(), has.clone(), inbox.clone());
        let crossed = crossed.clone();
        move || {
            let heard = inbox.borrow_mut().pop_front();
            let Some(AppEvent::Node { seq, kind, .. }) = heard else {
                return;
            };
            seen.set(seq);
            let NodeEventKind::TextChanged { text, composing } = kind else {
                return;
            };
            if composing {
                // The core has dropped a write that crossed this, and a client
                // that wants it writes it again. The end of the composition
                // decides what comes of it.
                if crossed.replace(false) {
                    let own = has.borrow().clone();
                    write(own);
                }
                return;
            }
            crossed.set(false);
            has.replace(text.clone());
            if let Some(own) = rewrite(&text) {
                write(own);
            }
        }
    };
    TestApp {
        core,
        text: Box::new(move || has.borrow().clone()),
        write: Box::new(write),
        inbox,
        answer: Box::new(answer),
        at_once,
    }
}

/// Every app there is.
fn apps() -> Vec<(String, Rc<dyn Fn() -> TestApp>)> {
    let mut all: Vec<(String, Rc<dyn Fn() -> TestApp>)> = Vec::new();
    for (name, rewrite) in REWRITES {
        all.push((
            format!("signals, {name}"),
            Rc::new(move || signals(rewrite)),
        ));
        for (when, at_once) in [("at once", true), ("late", false)] {
            let app = Rc::new(move || ops(rewrite, at_once));
            all.push((format!("ops {when}, {name}"), app));
        }
    }
    all
}

/// The app writes after it has heard the first of `n` edits.
#[test]
fn what_was_typed_since_wins_over_a_write() {
    for (name, app) in apps() {
        for n in 1..=4 {
            let mut shell = Shell::of(app());
            "abcd".chars().take(n).for_each(|c| shell.types(c));
            shell.next(true);
            shell.write("own");
            shell.settle();
            let typed: String = "abcd".chars().take(n).collect();
            let last = match n {
                1 => "own".to_string(),
                _ if name.ends_with("capitals") => typed.to_uppercase(),
                _ if name.ends_with("most") => typed.chars().take(2).collect(),
                _ => typed.clone(),
            };
            // A client that is late sends its answers after its own write.
            if name.contains("late") && n == 1 {
                shell.agree(&name);
                continue;
            }
            assert_eq!(shell.shown, last, "{name}, {n}: the field");
            shell.agree(&format!("{name}, {n}"));
            // Never while something is queued: the caret is the user's.
            assert!(
                n == 1 || shell.writes.len() <= 1,
                "{name}, {n}: {:?}",
                shell.writes
            );
        }
    }
}

/// The app writes while a composition is under way or its end is queued. A
/// cancelled one leaves the app's text, a committed one the user's.
#[test]
fn a_write_during_a_composition_waits_for_how_it_ends() {
    for (name, app) in apps() {
        for committed in [None, Some('K')] {
            for goes_on in [false, true] {
                let mut shell = Shell::of(app());
                shell.composes('k');
                if !goes_on {
                    shell.ends(committed);
                }
                shell.write("w");
                if goes_on {
                    shell.next(true);
                    assert_eq!(shell.shown, "k", "{name}");
                    shell.ends(committed);
                }
                shell.settle();
                let last = match committed {
                    Some(_) => "K",
                    // It answers what is composed as well: its latest text.
                    None if name == "signals, capitals" => "K",
                    None => "w",
                };
                let case = format!("{name}, {committed:?}, {goes_on}");
                assert_eq!(shell.shown, last, "{case}");
                shell.agree(&case);
            }
        }
    }
}

/// A client of the ops answers after the core has heard more: the core drops
/// the answer by its number. One in time meets the queue.
#[test]
fn a_client_that_answers_late_has_only_its_last_answer_shown() {
    let capitals: Rewrite = |text| Some(text.to_uppercase());
    let mut shell = Shell::of(ops(capitals, false));
    "abc".chars().for_each(|c| shell.types(c));
    shell.next(true);
    shell.next(true);
    // To "a", of which the core has heard more; to "ab", with "abc" queued.
    shell.answer();
    assert!(!shell.wrote);
    shell.answer();
    assert!(shell.wrote);
    assert_eq!(shell.shown, "abc");
    shell.next(true);
    assert_eq!(shell.shown, "abc");
    shell.answer();
    assert_eq!(shell.writes, ["ABC"]);
    shell.agree("the last answer");
}

/// A dialog comes over the field: the core hears neither of the draft nor of
/// its end, and the field has the write that was held.
#[test]
fn a_composition_that_is_not_told_leaves_the_write() {
    for (name, app) in apps() {
        for committed in [None, Some('K')] {
            // Before the draft's turn, and after it.
            for early in [true, false] {
                let mut shell = Shell::of(app());
                shell.composes('k');
                if early {
                    shell.write("w");
                }
                shell.next(false);
                if !early {
                    shell.write("w");
                }
                assert_eq!(shell.shown, "k", "{name}");
                shell.ends(committed);
                shell.next(false);
                assert_eq!(shell.shown, "w", "{name}, {committed:?}, {early}");
                shell.settle();
                shell.agree(&name);
            }
        }
    }
}

/// Every order of up to six steps.
#[test]
fn the_app_and_the_field_agree_in_every_order() {
    const STEPS: u32 = 6;
    let mut lost = 0;
    for (name, app) in apps() {
        // What the app makes of a text matters less than how it is told.
        let steps = if name.ends_with("capitals") { STEPS } else { 4 };
        for order in 0..8u32.pow(steps) {
            if let Some(mut shell) = run(&*app, order, steps) {
                shell.settle();
                // Nobody tells the app of it, nor the field: as with no queue.
                if shell.lost {
                    lost += 1;
                    continue;
                }
                shell.agree(&format!("{name}, order {order:o} of {steps}"));
            }
        }
    }
    assert!(lost > 0);
}

/// `None` where a step has nothing to do: another order is the same.
fn run(app: &dyn Fn() -> TestApp, order: u32, steps: u32) -> Option<Shell> {
    let step = |at: u32| order / 8u32.pow(at) % 8;
    let mut composing = false;
    let mut queued = 0;
    for at in 0..steps {
        match step(at) {
            0 if !composing => queued += 1,
            1 => (composing, queued) = (true, queued + 1),
            2 | 3 if composing => (composing, queued) = (false, queued + 1),
            4 | 5 if queued > 0 => queued -= 1,
            6 | 7 => {}
            _ => return None,
        }
    }
    let mut shell = Shell::of(app());
    // The last thing that the core heard is a draft.
    let mut heard = false;
    for at in 0..steps {
        match step(at) {
            0 => shell.types(char::from(b'a' + at as u8)),
            1 => shell.composes(char::from(b'p' + at as u8)),
            2 => shell.ends(Some(char::from(b'A' + at as u8))),
            3 => shell.ends(None),
            4 => {
                let front = shell.queue.front();
                heard = matches!(front, Some(Event::TextEdited(edit)) if edit.composing);
                shell.next(true);
            }
            5 => {
                // Then it has to hear of the end.
                if heard {
                    return None;
                }
                shell.next(false);
            }
            6 => shell.write(&format!("w{at}")),
            _ if shell.app.inbox.borrow().is_empty() => return None,
            _ => shell.answer(),
        }
    }
    Some(shell)
}
