//! For `content_probe`: `modal`. Behind a dialog that the core draws in the
//! window nothing has the keyboard or changes, and it all comes back after.

use aluminium::view::{ModalOverlay, OverlayHandle, OverlayPlacement};
use aluminium_core::inspect::{BackendTestDriver, NativeAction as A, PointerPress};
use aluminium_core::protocol::{Key, PointerButton, PointerMask, WidgetId};
use aluminium_core::protocol::{WidgetKind as K, WindowId};
use aluminium_winui::WinUiTestDriver;
use std::cell::RefCell;
use std::rc::Rc;

use super::driver_cases::settle;
use super::surface_cases::RED;
use super::*;

const WINDOW: WindowId = WindowId(1);

/// What the app does next, whatever the user can do.
static WAY: Mutex<Option<&str>> = Mutex::new(None);

fn menu(name: &'static str) -> impl Fn() -> Menu {
    move || Menu::new("").item(MenuItem::new("Do", move || say(format!("did {name}"))))
}

fn dialog() -> View {
    let native = ControlStyle::Native;
    Column::new()
        .padding(20.0)
        .gap(8.0)
        .child(
            Button::new("First")
                .control_style(native)
                .on_click(|| say("first")),
        )
        .child(TextInput::new().control_style(native))
        .child(
            Button::new("Last")
                .control_style(native)
                .role(ButtonRole::Default)
                .on_click(|| say("last"))
                .context_menu(menu("last")),
        )
        .into()
}

fn view() -> View {
    let native = ControlStyle::Native;
    let note = signal(String::from("one two"));
    let open: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    interval(10, move || match WAY.lock().unwrap().take() {
        Some("open") => {
            let shown = ModalOverlay::new(OverlayPlacement::Center, dialog).show();
            open.borrow_mut().replace(shown);
        }
        Some("note") => note.set("one two".into()),
        Some(_) => {
            if let Some(shown) = open.borrow_mut().take() {
                shown.close();
            }
        }
        None => {}
    })
    .detach();
    Column::new()
        .padding(20.0)
        .gap(8.0)
        .child(
            TextInput::new()
                .control_style(native)
                .text(move || note.get())
                .on_input(move |text| {
                    say(format!("note {text}"));
                    note.set(text);
                }),
        )
        .child(
            Button::new("Window")
                .control_style(native)
                .role(ButtonRole::Default)
                .on_click(|| say("window")),
        )
        .child(
            Button::new("Find")
                .control_style(native)
                .shortcut(Shortcut::primary('f'))
                .on_click(|| say("find")),
        )
        .child(
            Checkbox::new("Check")
                .control_style(native)
                .on_toggle(|on| say(format!("check {on}"))),
        )
        .child(
            Surface::new()
                .width(80.0)
                .height(40.0)
                .background(RED)
                .on_pointer_events(PointerMask::PRESS, |e| say(format!("{:?}", e.phase)))
                .context_menu(menu("card")),
        )
        .into()
}

fn said() -> Vec<String> {
    std::mem::take(&mut *SAID.lock().unwrap())
}

/// The app does `way`, and all that comes of it is done.
fn go(d: &mut WinUiTestDriver, way: &'static str) {
    *WAY.lock().unwrap() = Some(way);
    let until = Instant::now() + Duration::from_secs(5);
    while WAY.lock().unwrap().is_some() && Instant::now() < until {
        d.pump(Duration::from_millis(20));
    }
    settle(d);
}

fn of(d: &WinUiTestDriver, kind: K) -> Vec<WidgetId> {
    let all = d.widgets().into_iter();
    all.filter(|id| d.snapshot(*id).is_some_and(|s| s.kind == kind))
        .collect()
}

pub fn modal() {
    let window = Window::new("Content", view).size(420.0, 420.0);
    let app = App::new().window(window);
    let mut d = WinUiTestDriver::new(app).expect("a driver");
    settle(&mut d);
    let note = of(&d, K::TextInput)[0];
    let button = of(&d, K::Button)[0];
    let check_box = of(&d, K::Checkbox)[0];
    let card = *of(&d, K::Surface).last().expect("the card");
    let behind = [
        (note, A::SetText("other".into())),
        (note, A::Focus),
        (button, A::Click),
        (check_box, A::Toggle),
    ];
    let key = |d: &mut WinUiTestDriver, key, with| {
        let done = d.send_key(WINDOW, key, with);
        check(&format!("{key:?} is pressed"), done.is_ok(), done);
        settle(d);
    };

    // The last word is selected, and the field has the focus.
    let _ = d.try_perform(note, A::Focus);
    key(&mut d, Key::End, Modifiers::NONE);
    for _ in 0..3 {
        key(&mut d, Key::ArrowLeft, Modifiers::SHIFT);
    }
    said();
    go(&mut d, "open");
    let inside: Vec<_> = {
        let (buttons, fields) = (of(&d, K::Button), of(&d, K::TextInput));
        vec![buttons[2], fields[1], buttons[3]]
    };
    check(
        "the first has the focus",
        d.focused() == Some(inside[0]),
        d.focused(),
    );
    // Return is the focused button's on Windows, else the dialog's own default's.
    for (at, what) in [(0, "first"), (1, "last")] {
        let _ = d.try_perform(inside[at], A::Focus);
        settle(&mut d);
        said();
        key(&mut d, Key::Enter, Modifiers::NONE);
        let heard = said();
        check(&format!("Return is for {what}"), heard == [what], heard);
        key(&mut d, Key::Character('f'), Modifiers::PRIMARY);
        let heard = said();
        check("Ctrl+F is for nothing", heard.is_empty(), heard);
    }
    let _ = d.try_perform(inside[0], A::Focus);
    settle(&mut d);
    for (back, order) in [(false, [1, 2, 0, 1]), (true, [0, 2, 1, 0])] {
        let with = match back {
            true => Modifiers::SHIFT,
            false => Modifiers::NONE,
        };
        for next in order {
            key(&mut d, Key::Tab, with);
            let now = d.focused();
            let what = format!("Tab goes round in it, back {back}, {next}");
            check(&what, now == Some(inside[next]), now);
        }
    }
    for (id, action) in &behind {
        let done = d.try_perform(*id, action.clone());
        check(
            &format!("{action:?} behind it is refused"),
            done.is_err(),
            done,
        );
    }
    check("nothing behind it does anything", said().is_empty(), ());
    for (id, name, runs) in [(inside[2], "last", true), (card, "card", false)] {
        d.respond_to_next_context_menu(Some(&["Do"]));
        let at = d.snapshot(id).expect("it").frame;
        let done = d.secondary_click(id, at.width / 2.0, at.height / 2.0);
        settle(&mut d);
        let heard = said();
        let what = format!("the menu of {name}: {runs}");
        let ran = heard.iter().any(|line| *line == format!("did {name}"));
        check(&what, ran == runs, (done, heard));
    }
    d.respond_to_next_context_menu(None);

    // All of it comes back.
    go(&mut d, "close");
    check(
        "the field has the focus again",
        d.focused() == Some(note),
        d.focused(),
    );
    said();
    key(&mut d, Key::Delete, Modifiers::NONE);
    let heard = said();
    check("and its selection", heard == ["note one "], heard);
    for (pressed, with, what) in [
        (Key::Enter, Modifiers::NONE, "window"),
        (Key::Character('f'), Modifiers::PRIMARY, "find"),
    ] {
        key(&mut d, pressed, with);
        let heard = said();
        check(
            &format!("{pressed:?} is for {what}"),
            heard == [what],
            heard,
        );
    }
    for (id, action) in &behind {
        let done = d.try_perform(*id, action.clone());
        settle(&mut d);
        check(&format!("{action:?} can be done again"), done.is_ok(), done);
    }
    let heard = said();
    check(
        "and does it",
        heard == ["note other", "window", "check true"],
        heard,
    );

    // A press that is held ends, and its release is nothing.
    let at = d.window_frame(card).expect("a place");
    let (x, y) = (at.x + 20.0, at.y + 20.0);
    let press = PointerPress::new(PointerButton::Primary);
    let done = d.pointer_down(WINDOW, x, y, press);
    settle(&mut d);
    check("it is pressed", said() == ["Down"], done);
    go(&mut d, "open");
    let heard = said();
    check("the press ends", heard == ["Cancel"], heard);
    let done = d.pointer_up(WINDOW, x, y, press);
    settle(&mut d);
    check("the release is nothing", said().is_empty(), done);
    go(&mut d, "close");

    // What is being composed is cancelled.
    go(&mut d, "note");
    let _ = d.try_perform(note, A::Focus);
    settle(&mut d);
    said();
    let done = d.ime_compose(note, "ka");
    settle(&mut d);
    let heard = said();
    check("it is composed", heard.len() == 1, (done, &heard));
    go(&mut d, "open");
    let heard = said();
    let text = d.snapshot(note).and_then(|s| s.text);
    check(
        "the draft is gone",
        text.as_deref() == Some("one two"),
        &text,
    );
    check(
        "the app hears so",
        heard.last().is_some_and(|l| l == "note one two"),
        heard,
    );
    check(
        "the dialog has the focus",
        d.focused() == Some(of(&d, K::Button)[2]),
        d.focused(),
    );
    go(&mut d, "close");
    let heard = said();
    check("nothing more comes of it", heard.is_empty(), heard);
    let text = d.snapshot(note).and_then(|s| s.text);
    check("the text stays", text.as_deref() == Some("one two"), text);
}
