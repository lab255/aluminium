//! The app writes a field while edits of the user's in it are queued: what the
//! user typed since wins, and the app and the field have the same text in the
//! end (docs/BACKEND_CONTRACT.md, "A queued edit"). In a text field, a text
//! area and the toolbar's search field.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, Prop, WidgetKind};

use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start, SETTLE};
use super::tests_command_bar::{search_id, W};
use super::tests_text_service::may_compose;
use super::text::get_window_text;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::{EM_CANUNDO, EM_GETSEL, EM_SETSEL};
use windows::Win32::UI::Input::Ime::GCS_RESULTSTR;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, PostMessageW, SendMessageW, MSG, PM_REMOVE, WM_CHAR,
    WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION,
};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    Text,
    Area,
    Search,
}

const FIELDS: [Field; 3] = [Field::Text, Field::Area, Field::Search];

/// What the user does while the app is in a callback.
#[derive(Clone, Copy, Debug)]
enum Do {
    Type(&'static str),
    Select(usize, usize),
    /// The input method shows this in place of all there is.
    Compose(&'static str),
    Commit(&'static str),
    /// The field has this again.
    Cancel(&'static str),
    /// Not the user: a write of the app's from a batch of its own.
    Write(&'static str),
}

type Steps = &'static [Do];
/// What the button of the app does.
type Press = Rc<dyn Fn()>;

fn post(hwnd: HWND, message: u32, wparam: usize, lparam: isize) {
    // SAFETY: a live control of this thread, and its loop.
    unsafe {
        PostMessageW(Some(hwnd), message, WPARAM(wparam), LPARAM(lparam)).unwrap();
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}

fn typed(hwnd: HWND, text: &str) {
    text.encode_utf16()
        .for_each(|unit| post(hwnd, WM_CHAR, unit.into(), 1));
}

fn replace(hwnd: HWND, text: &str) {
    post(hwnd, EM_SETSEL, 0, -1);
    match text {
        "" => post(hwnd, WM_CHAR, 8, 1),
        text => typed(hwnd, text),
    }
}

fn selection(hwnd: HWND) -> (usize, usize) {
    let (mut from, mut to) = (0u32, 0u32);
    let at = |place: &mut u32| place as *mut u32 as isize;
    // SAFETY: a live EDIT of this thread, which writes two integers.
    unsafe {
        let (from, to) = (WPARAM(at(&mut from) as usize), LPARAM(at(&mut to)));
        SendMessageW(hwnd, EM_GETSEL, Some(from), Some(to));
    }
    (from as usize, to as usize)
}

struct Run {
    driver: Win32TestDriver,
    text: Signal<String>,
    hwnd: HWND,
    press: Rc<RefCell<Option<Press>>>,
    /// Every text the app heard.
    heard: Rc<RefCell<Vec<String>>>,
    field: Field,
}

/// An app with one field, which has what `rewrite` makes of the text.
fn run(field: Field, rewrite: fn(&str) -> Option<String>) -> Run {
    let text = signal(String::new());
    let press: Rc<RefCell<Option<Press>>> = Rc::default();
    let heard: Rc<RefCell<Vec<String>>> = Rc::default();
    let hears = {
        let heard = heard.clone();
        move |typed: String| {
            // `ToolbarItem::text` only shows the signal: the app keeps what it
            // hears.
            let kept = (field == Field::Search).then(|| typed.clone());
            if let Some(own) = rewrite(&typed).or(kept) {
                text.set(own);
            }
            heard.borrow_mut().push(typed);
        }
    };
    let (does, in_view) = (press.clone(), hears.clone());
    let window = Window::new("One", move || {
        let (does, hears) = (does.clone(), in_view.clone());
        let button = Button::new("Go").on_click(move || {
            let press = does.borrow_mut().take();
            press.expect("something to do")();
        });
        let column = Column::new().child(button);
        match field {
            Field::Text => column.child(TextInput::new().bind(text).on_input(hears)),
            Field::Area => column.child(TextArea::new().bind(text).on_input(hears)),
            Field::Search => column,
        }
        .into()
    });
    let window = match field {
        Field::Search => window.toolbar(move || {
            let search = ToolbarItem::search("Find").text(text);
            Toolbar::new().item(search.on_change(hears.clone()))
        }),
        _ => window,
    };
    let mut driver = start(App::new().window(window));
    let hwnd = match field {
        Field::Search => {
            let search = search_id(&driver);
            driver.focus_search(W, search).unwrap();
            let st = driver.session().shared.state.borrow();
            let bar = st.shell.windows[&W.0].bar.as_ref().unwrap();
            bar.field(search).unwrap().edit
        }
        field => {
            let kind = match field {
                Field::Text => WidgetKind::TextInput,
                _ => WidgetKind::TextArea,
            };
            let id = nth(&driver, kind, 0);
            driver.perform(id, NativeAction::Focus);
            driver.hwnd(id).unwrap()
        }
    };
    driver.pump(SETTLE);
    Run {
        driver,
        text,
        hwnd,
        press,
        heard,
        field,
    }
}

impl Run {
    /// The app is in a callback while the user does `steps`, and then writes
    /// `own`.
    fn during(&mut self, steps: Steps, own: Option<&'static str>) {
        let (hwnd, text, field) = (self.hwnd, self.text, self.field);
        let shared = self.driver.session().shared.clone();
        let search = (field == Field::Search).then(|| search_id(&self.driver));
        let id = match field {
            Field::Text => Some(nth(&self.driver, WidgetKind::TextInput, 0)),
            Field::Area => Some(nth(&self.driver, WidgetKind::TextArea, 0)),
            Field::Search => None,
        };
        let write = move |own: &str| {
            let text = own.to_string();
            let write = match (id, search) {
                (Some(id), _) => Mutation::SetProp {
                    id,
                    prop: Prop::Text(text),
                },
                (_, item) => Mutation::SetToolbarSearchText {
                    window: W,
                    item: item.unwrap(),
                    text,
                },
            };
            super::batch::apply_batch(&shared.shell.shared, vec![write]).expect("apply");
        };
        let done = Rc::new(Cell::new(false));
        let ran = done.clone();
        self.press.replace(Some(Rc::new(move || {
            for step in steps {
                match *step {
                    Do::Type(text) => typed(hwnd, text),
                    Do::Select(from, to) => post(hwnd, EM_SETSEL, from, to as isize),
                    Do::Compose(text) => {
                        post(hwnd, WM_IME_STARTCOMPOSITION, 0, 0);
                        replace(hwnd, text);
                    }
                    Do::Commit(text) => {
                        post(hwnd, WM_IME_COMPOSITION, 0, GCS_RESULTSTR.0 as isize);
                        replace(hwnd, text);
                        post(hwnd, WM_IME_ENDCOMPOSITION, 0, 0);
                    }
                    Do::Cancel(text) => {
                        post(hwnd, WM_IME_COMPOSITION, 0, 0);
                        replace(hwnd, text);
                        post(hwnd, WM_IME_ENDCOMPOSITION, 0, 0);
                    }
                    Do::Write(own) => write(own),
                }
            }
            if let Some(own) = own {
                text.set(own.into());
            }
            ran.set(true);
        })));
        let button = nth(&self.driver, WidgetKind::Button, 0);
        self.driver.perform(button, NativeAction::Click);
        self.driver.pump(SETTLE);
        assert!(done.get());
    }

    /// What the field shows and what the app has.
    fn has(&self) -> (String, String) {
        (get_window_text(self.hwnd), self.text.get())
    }
}

fn both(text: &str) -> (String, String) {
    (text.into(), text.into())
}

#[test]
fn what_was_typed_wins_over_a_write_and_keeps_caret_and_undo() {
    let _serial = serial();
    for field in FIELDS {
        for typed in ["a", "ab", "abc"] {
            let mut run = run(field, |_| None);
            let steps: Steps = match typed {
                "a" => &[Do::Type("a")],
                "ab" => &[Do::Type("ab")],
                _ => &[Do::Type("abc")],
            };
            run.during(steps, Some("own"));
            assert_eq!(run.has(), both(typed), "{field:?}");
            assert_eq!(selection(run.hwnd), (typed.len(), typed.len()), "{field:?}");
            // SAFETY: a query to a live EDIT.
            let undo = unsafe { SendMessageW(run.hwnd, EM_CANUNDO, None, None) };
            assert_ne!(undo.0, 0, "{field:?}: the typing can be undone");
            let last = run.heard.borrow().last().cloned();
            assert_eq!(last.as_deref(), Some(typed), "{field:?}");
            // Nothing is queued: the write is one.
            run.during(&[], Some("own"));
            assert_eq!(run.has(), both("own"), "{field:?}");
        }
    }
}

/// The app answers each edit with capitals. Its answer to "a" clamped the caret
/// to 1, and there it stayed.
#[test]
fn an_app_that_writes_capitals_has_the_last_word_and_leaves_the_caret() {
    let _serial = serial();
    for field in FIELDS {
        let mut run = run(field, |text| Some(text.to_uppercase()));
        run.during(&[Do::Type("abc")], None);
        assert_eq!(run.has(), both("ABC"), "{field:?}");
        assert_eq!(selection(run.hwnd), (3, 3), "{field:?}");
        assert_eq!(*run.heard.borrow(), ["a", "ab", "abc"], "{field:?}");
        // The selection is kept by its numbers; a search field has the caret at
        // the end after every write.
        run.during(&[Do::Type("d"), Do::Select(1, 2)], None);
        assert_eq!(run.has(), both("ABCD"), "{field:?}");
        let kept = if field == Field::Search {
            (4, 4)
        } else {
            (1, 2)
        };
        assert_eq!(selection(run.hwnd), kept, "{field:?}");
    }
}

#[test]
fn a_queued_composition_and_what_was_typed_around_it() {
    let _serial = serial();
    if !may_compose() {
        return;
    }
    // Steps, what the app writes after them, and what both have in the end.
    let cases: &[(Steps, Option<&'static str>, &str)] = &[
        (&[Do::Compose("ka"), Do::Commit("か")], Some("own"), "か"),
        (&[Do::Compose("ka"), Do::Cancel("")], Some("own"), "own"),
        // What was typed is the user's, and there is nothing to restore but it.
        (
            &[Do::Type("a"), Do::Compose("ka"), Do::Cancel("a")],
            Some("own"),
            "a",
        ),
        (
            &[Do::Compose("ka"), Do::Cancel(""), Do::Type("b")],
            Some("own"),
            "b",
        ),
        // The write comes in the middle of the composition.
        (
            &[
                Do::Type("a"),
                Do::Compose("ka"),
                Do::Write("own"),
                Do::Cancel("a"),
            ],
            Some("own"),
            "a",
        ),
        (&[Do::Compose("ka"), Do::Cancel("")], None, ""),
    ];
    for field in FIELDS {
        for (steps, own, last) in cases {
            let mut run = run(field, |_| None);
            run.during(steps, *own);
            assert_eq!(run.has(), both(last), "{field:?}, {steps:?}, {own:?}");
        }
        // The composition goes on after the callback, and is cancelled.
        let mut run = run(field, |_| None);
        run.during(&[Do::Compose("ka")], Some("own"));
        assert_eq!(get_window_text(run.hwnd), "ka", "{field:?}");
        post(run.hwnd, WM_IME_COMPOSITION, 0, 0);
        replace(run.hwnd, "");
        post(run.hwnd, WM_IME_ENDCOMPOSITION, 0, 0);
        run.driver.pump(SETTLE);
        assert_eq!(run.has(), both("own"), "{field:?}");
    }
}
