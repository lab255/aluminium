//! A field that loses the focus tells the app of its last text afterwards
//! (`dispatch.rs`, `Leaving`): Windows is in the middle of the change, and a
//! handler that ran then, and moved the focus itself, would be overruled.
//! What the app writes before it has heard waits, as in a composition.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Modifiers, WidgetId, WidgetKind, WindowId};

use super::driver::Win32TestDriver;
use super::procs::wake_message;
use super::tests::{nth, screen_rect, serial, start, window, SETTLE};
use super::tests_command_bar::{search_id, W};
use super::tests_composition::with_input_method;
use super::tests_drawn_menus::until;
use super::tests_text_service::may_compose;
use super::text::get_window_text;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Input::Ime::GCS_RESULTSTR;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    GetParent, PeekMessageW, PostMessageW, SendMessageW, SetWindowPos, HWND_TOPMOST, MSG,
    PM_NOREMOVE, SWP_NOACTIVATE, SWP_NOSIZE, WM_CHAR, WM_IME_COMPOSITION, WM_IME_STARTCOMPOSITION,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NCDESTROY,
};

thread_local! {
    /// [`watch`]ed windows in the middle of losing the focus.
    static INSIDE: Cell<u32> = const { Cell::new(0) };
}

/// Count `hwnd`'s handling of the focus leaving it.
fn watch(hwnd: HWND) {
    unsafe extern "system" fn proc_(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        let comctl = super::comctl::comctl32();
        let counts = msg == WM_KILLFOCUS;
        INSIDE.set(INSIDE.get() + u32::from(counts));
        // SAFETY: a live window this is installed on, until it goes.
        let result = unsafe {
            if msg == WM_NCDESTROY {
                comctl.remove_window_subclass(hwnd, Some(proc_), id);
            }
            comctl.def_subclass_proc(hwnd, msg, wparam, lparam)
        };
        INSIDE.set(INSIDE.get() - u32::from(counts));
        result
    }
    // SAFETY: a live window of this thread; removed with it.
    let set = unsafe { super::comctl::comctl32().set_window_subclass(hwnd, Some(proc_), 78, 0) };
    assert!(set);
}

/// What the app heard, and whether a watched window was losing the focus then.
type Heard = Rc<RefCell<Vec<(String, bool)>>>;

fn hear(heard: &Heard, what: String) {
    heard.borrow_mut().push((what, INSIDE.get() > 0));
}

/// A press in the middle of `hwnd`, in window `window`, under the pointer
/// there, and its release, which `hwnd` gets wherever the focus is by then.
fn press(driver: &mut Win32TestDriver, window: WindowId, hwnd: HWND) {
    let r = screen_rect(hwnd);
    let at = POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    };
    let root = driver.window_hwnd(window).unwrap();
    driver
        .mouse_at(root, at, WM_LBUTTONDOWN, Modifiers::NONE)
        .unwrap();
    let (x, y) = ((r.right - r.left) / 2, (r.bottom - r.top) / 2);
    let at = LPARAM(((y << 16) | x) as isize);
    // SAFETY: posting to a live window of this thread.
    unsafe { PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), at) }.unwrap();
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Text,
    Number,
    Search,
}

/// The app answers the last word of a field by focusing one in another window.
/// The user has pressed a third field: the app's answer stands, and none of
/// its handlers ran before Windows was done.
#[test]
fn the_app_moves_the_focus_when_it_hears_of_the_composed_text() {
    let _serial = serial();
    for kind in [Kind::Text, Kind::Number, Kind::Search] {
        let heard = Heard::default();
        let armed = Rc::new(Cell::new(false));
        let there = FocusHandle::new();
        let last_word = {
            let (heard, armed, there) = (heard.clone(), armed.clone(), there.clone());
            move |text: String| {
                hear(&heard, format!("first: {text}"));
                if armed.take() {
                    there.focus();
                }
            }
        };
        let focus_of = |name: &'static str| {
            let heard = heard.clone();
            move |on: bool| hear(&heard, format!("{name}: {on}"))
        };
        let (first, second, third) = (focus_of("first"), focus_of("second"), focus_of("third"));
        let word = last_word.clone();
        let mut one = Window::new("One", move || {
            let (word, first) = (word.clone(), first.clone());
            let column = Column::new().padding(20.0).gap(10.0);
            let column = match kind {
                Kind::Text => column.child(TextInput::new().on_input(word).on_focus(first)),
                Kind::Number => column.child(
                    NumberInput::new(0.0, 999.0)
                        .on_change(move |n| word(n.to_string()))
                        .on_focus(first),
                ),
                Kind::Search => column,
            };
            column
                .child(TextInput::new().on_focus(second.clone()))
                .into()
        })
        .size(400.0, 240.0);
        if kind == Kind::Search {
            one = one.toolbar(move || {
                Toolbar::new().item(ToolbarItem::search("Find").on_change(last_word.clone()))
            });
        }
        let two = Window::new("Two", move || {
            TextInput::new()
                .focus_handle(&there)
                .on_focus(third.clone())
                .into()
        });
        let app = App::new().window(one).window(two.size(300.0, 200.0));
        let Some((service, mut driver)) = with_input_method(app) else {
            return;
        };
        let (one, two) = (WindowId(1), WindowId(2));
        let beside = screen_rect(driver.window_hwnd(one).unwrap());
        // SAFETY: a live window of this thread, moved off the other.
        unsafe {
            SetWindowPos(
                driver.window_hwnd(two).unwrap(),
                Some(HWND_TOPMOST),
                beside.right + 10,
                beside.top,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE,
            )
            .unwrap();
        }
        let texts = |n| nth(&driver, WidgetKind::TextInput, n);
        let (pressed, wanted, field) = match kind {
            Kind::Text => (texts(1), texts(2), Some(texts(0))),
            Kind::Number => {
                let number = nth(&driver, WidgetKind::NumberInput, 0);
                (texts(0), texts(1), Some(number))
            }
            Kind::Search => (texts(0), texts(1), None),
        };
        let edit = match field {
            Some(field) => driver.hwnd(field).unwrap(),
            None => {
                let search = search_id(&driver);
                driver.focus_search(one, search).unwrap()
            }
        };
        // SAFETY: a live field of this thread; its text is replaced.
        unsafe {
            let _ = SetFocus(Some(edit));
            SendMessageW(edit, EM_SETSEL, None, Some(LPARAM(-1)));
        }
        driver.pump(SETTLE);
        let (begun, text) = match kind {
            Kind::Number => ("1", "12"),
            _ => ("か", "かな"),
        };
        service.begin(begun).unwrap();
        service.show(text).unwrap();
        until(&mut driver, "the marked text", |driver| {
            composes(driver, field)
        });
        driver.pump(SETTLE);
        watch(edit);
        heard.take();
        armed.set(true);
        let target = driver.hwnd(pressed).unwrap();
        press(&mut driver, one, target);
        until(&mut driver, "the app's focus", |driver| {
            driver.focused() == Some(wanted)
                && driver.session().shared.reported_focus.get() == Some(wanted)
        });
        // Whatever else is under way, to be found out.
        driver.pump(SETTLE);
        let mut expected = vec![format!("first: {text}")];
        if field.is_some() {
            expected.push("first: false".into());
        }
        expected.push("third: true".into());
        let expected: Vec<_> = expected.into_iter().map(|what| (what, false)).collect();
        assert_eq!(*heard.borrow(), expected, "{kind:?}: (what, too early)");
        // SAFETY: a plain query.
        assert_eq!(driver.hwnd(wanted), Some(unsafe { GetFocus() }), "{kind:?}");
        assert!(driver.take_error().is_none(), "{kind:?}");
        // Before the windows go.
        drop(service);
    }
}

/// Whether text field `field`, or the toolbar's search field, composes.
fn composes(driver: &Win32TestDriver, field: Option<WidgetId>) -> bool {
    let st = driver.session().shared.state.borrow();
    match field {
        Some(id) => st.content.widgets[&id.0].composing,
        None => {
            let bar = st.shell.windows[&W.0].bar.as_ref().unwrap();
            bar.searches.iter().any(|f| f.composing)
        }
    }
}

/// A user composes and presses a button that writes to the field: the text is
/// committed and heard first, then the press, and what the app writes then is
/// what the field shows.
#[test]
fn a_press_during_a_composition_comes_after_its_text() {
    let _serial = serial();
    let heard = Heard::default();
    let text = signal(String::new());
    let log = heard.clone();
    let app = window(move || {
        let (typed, pressed) = (log.clone(), log.clone());
        Column::new()
            .child(
                TextInput::new()
                    .bind(text)
                    .on_input(move |t| hear(&typed, t)),
            )
            .child(Button::new("Reset").on_click(move || {
                hear(&pressed, "pressed".into());
                text.set("reset".into());
            }))
            .into()
    });
    let Some((service, mut driver)) = with_input_method(app) else {
        return;
    };
    let field = nth(&driver, WidgetKind::TextInput, 0);
    // The backend draws the button: it is the surface its title is in.
    let title = driver
        .hwnd(nth(&driver, WidgetKind::Label, 0))
        .expect("the button's title");
    // SAFETY: a plain query of a live window.
    let button = unsafe { GetParent(title) }.expect("the button");
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    service.begin("か").unwrap();
    service.show("かな").unwrap();
    until(&mut driver, "the marked text", |driver| {
        composes(driver, Some(field))
    });
    driver.pump(SETTLE);
    watch(driver.hwnd(field).unwrap());
    heard.take();
    driver.take_events();
    press(&mut driver, W, button);
    until(&mut driver, "the press", |_| {
        heard.borrow().iter().any(|(what, _)| what == "pressed")
    });
    driver.pump(SETTLE);
    let expected = ["かな", "pressed"].map(|what| (what.to_string(), false));
    assert_eq!(*heard.borrow(), expected, "(what, too early)");
    let events = driver.take_events();
    let ends = events
        .iter()
        .filter(|e| matches!(e, Event::TextEdited(edit) if edit.id == field))
        .count();
    assert_eq!(ends, 1, "{events:?}");
    let shown = driver.snapshot(field).unwrap().text;
    assert_eq!(shown.as_deref(), Some("reset"));
    assert_eq!(text.get(), "reset");
    assert!(service.ended(), "the field ended the composition");
    assert!(driver.take_error().is_none());
    drop(service);
}

/// The keyboard is taken from a field by a message from outside, of which the
/// loop hears nothing: the loop is woken for what the field had to say.
/// Something the app does first, in the same turn, writes to the field: what
/// the user committed stays, in the field and for the app, and what the app
/// wrote shows if the user committed nothing.
#[test]
fn a_write_before_the_app_has_heard_does_not_replace_the_users_text() {
    let _serial = serial();
    if !may_compose() {
        return;
    }
    // `provisional`: the core has heard of the composition, and holds the
    // write itself.
    for (kind, committed, provisional) in [
        (Kind::Text, true, true),
        (Kind::Text, true, false),
        (Kind::Text, false, true),
        (Kind::Text, false, false),
        (Kind::Number, true, false),
        (Kind::Search, true, false),
        (Kind::Search, false, false),
    ] {
        let case = format!("{kind:?}, committed {committed}, provisional {provisional}");
        let (text, number) = (signal(String::from("mine")), signal(0.0));
        let heard = Heard::default();
        let log = heard.clone();
        let mut one = Window::new("One", move || {
            let column = Column::new();
            let column = match kind {
                Kind::Text => column.child(TextInput::new().bind(text)),
                Kind::Number => column.child(NumberInput::new(0.0, 999.0).bind(number)),
                Kind::Search => column,
            };
            column
                .child(Button::new("write").on_click(move || {
                    text.set("app".into());
                    number.set(7.0);
                }))
                .into()
        })
        .size(640.0, 200.0);
        if kind == Kind::Search {
            one = one.toolbar(move || {
                let log = log.clone();
                Toolbar::new().item(
                    ToolbarItem::search("Find")
                        .text(text)
                        .on_change(move |t| hear(&log, t)),
                )
            });
        }
        let mut driver = start(App::new().window(one));
        let write = nth(&driver, WidgetKind::Button, 0);
        let edit = match kind {
            Kind::Search => {
                let search = search_id(&driver);
                driver
                    .compose_in_toolbar_search(W, search, "mine")
                    .expect("a composition");
                driver.focus_search(W, search).unwrap()
            }
            Kind::Text => {
                let field = nth(&driver, WidgetKind::TextInput, 0);
                driver.perform(field, NativeAction::Focus);
                driver.pump(SETTLE);
                let edit = driver.hwnd(field).unwrap();
                if provisional {
                    driver.compose_text(field, "か").unwrap();
                } else {
                    // SAFETY: posting to a live control of this thread.
                    unsafe {
                        let start = WM_IME_STARTCOMPOSITION;
                        PostMessageW(Some(edit), start, WPARAM(0), LPARAM(0)).unwrap();
                    }
                    driver.pump(SETTLE);
                }
                assert!(composes(&driver, Some(field)), "{case}");
                edit
            }
            Kind::Number => {
                let field = nth(&driver, WidgetKind::NumberInput, 0);
                driver.perform(field, NativeAction::Focus);
                driver.pump(SETTLE);
                let edit = driver.hwnd(field).unwrap();
                // SAFETY: messages to a live control of this thread.
                unsafe {
                    SendMessageW(edit, EM_SETSEL, None, Some(LPARAM(-1)));
                    PostMessageW(Some(edit), WM_CHAR, WPARAM('5' as usize), LPARAM(1)).unwrap();
                }
                until(&mut driver, "the digit", |_| get_window_text(edit) == "5");
                edit
            }
        };
        let users = get_window_text(edit);
        if committed && kind != Kind::Number {
            let flags = LPARAM(GCS_RESULTSTR.0 as isize);
            // SAFETY: a message to a live control of this thread.
            unsafe { SendMessageW(edit, WM_IME_COMPOSITION, Some(WPARAM(0)), Some(flags)) };
        }
        driver.pump(SETTLE);
        driver.take_events();
        let shared = driver.session().shared.clone();
        // Told in the same turn, before the field loses the keyboard.
        shared
            .pending
            .borrow_mut()
            .push_back(Event::Clicked { id: write });
        // SAFETY: a live button of this thread.
        unsafe { SetFocus(driver.hwnd(write)) }.expect("the focus moves");
        assert!(driver.take_events().is_empty(), "{case}: too early");
        let wake = wake_message();
        let to = shared.state.borrow().shell.timer_hwnd;
        let mut msg = MSG::default();
        // SAFETY: looks into this thread's queue.
        let woken = unsafe { PeekMessageW(&mut msg, Some(to), wake, wake, PM_NOREMOVE) };
        assert!(woken.as_bool(), "{case}: nothing wakes the loop");
        driver.pump(SETTLE);
        let shown = get_window_text(edit);
        match kind {
            Kind::Number => {
                assert_eq!(shown, "5", "{case}");
                assert_eq!(number.get(), 5.0, "{case}");
            }
            Kind::Text => {
                let wanted = if committed { users.as_str() } else { "app" };
                assert_eq!(shown, wanted, "{case}");
                assert_eq!(text.get(), wanted, "{case}");
            }
            Kind::Search => {
                let told: Vec<_> = heard.borrow().iter().map(|(t, _)| t.clone()).collect();
                if committed {
                    assert_eq!((shown.as_str(), told), ("mine", vec![users]), "{case}");
                } else {
                    assert_eq!((shown.as_str(), told), ("app", vec![]), "{case}");
                }
            }
        }
        // What the app writes from now on does not wait.
        let core = driver.core().handle();
        core.setter(&text).set("later".into());
        core.setter(&number).set(8.0);
        driver.pump(SETTLE);
        let later = if kind == Kind::Number { "8" } else { "later" };
        assert_eq!(get_window_text(edit), later, "{case}");
        assert!(driver.take_error().is_none(), "{case}");
    }
}
