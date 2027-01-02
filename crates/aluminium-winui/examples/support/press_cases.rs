//! Whose a press on a surface is, and what is told of it, for `content_probe`:
//! `surface-up` (what the app does as it hears of the release), `surface-clip`
//! (a child under its parent's border), `surface-touch` (two fingers) and
//! `surface-late` (events that waited while a dialog came).

use std::sync::atomic::AtomicBool;

use aluminium::protocol::{AccessibilityRange, AccessibilityRole, PointerMask};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::Input::Pointer::{
    InitializeTouchInjection, InjectTouchInput, POINTER_FLAGS, POINTER_FLAG_DOWN,
    POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE,
    POINTER_TOUCH_INFO, TOUCH_FEEDBACK_NONE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, SetWindowPos, TranslateMessage, MSG, PM_REMOVE, PT_TOUCH,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
};

use super::surface_cases::{beat, clicked, press, told, RED, WHITE};
use super::*;

/// What the app does when it hears of an event: see each case.
static THEN: AtomicU32 = AtomicU32::new(0);

const STAYS: u32 = 0;
const MOVES: u32 = 1;
const HIDES: u32 = 2;
const ENDS: u32 = 3;
const AROUND_HIDES: u32 = 4;
const WINDOW_MOVES: u32 = 5;
const GROWS: u32 = 6;
const SHRINKS: u32 = 7;
const RESET: u32 = 9;

/// Our window `by` to the right.
fn move_window(by: i32) {
    let hwnd = window("Content").unwrap();
    let mut rect = RECT::default();
    // SAFETY: plain calls on a window of ours.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut rect);
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, None, rect.left + by, rect.top, 0, 0, flags);
    }
}

fn changes_on_the_up() -> View {
    let up = signal(STAYS);
    interval(20, move || {
        if THEN.load(Ordering::SeqCst) == RESET && up.get_untracked() != STAYS {
            up.set(STAYS);
            say("again");
        }
    })
    .detach();
    let pad = move || {
        Surface::new()
            .width(60.0)
            .background(RED)
            .on_pointer_events(PointerMask::PRESS, move |e| {
                told("pad")(e);
                if format!("{:?}", e.phase) == "Up" {
                    let then = THEN.load(Ordering::SeqCst);
                    if then == WINDOW_MOVES {
                        move_window(100);
                    }
                    up.set(then);
                }
            })
            .on_click(clicked("pad"))
            // As high as what is in it: 60, or 160, or 20.
            .child(
                Column::new()
                    .child(Surface::new().height(20.0))
                    .child(
                        Surface::new()
                            .height(40.0)
                            .hidden(move || up.get() == SHRINKS),
                    )
                    .child(
                        Surface::new()
                            .height(100.0)
                            .hidden(move || up.get() != GROWS),
                    ),
            )
            .hidden(move || up.get() == HIDES)
            .test_id("pad")
            .into()
    };
    Column::new()
        .padding(20.0)
        .child(
            Surface::new()
                .width(20.0)
                .height(100.0)
                .hidden(move || up.get() != MOVES),
        )
        .child(
            Surface::new()
                .hidden(move || up.get() == AROUND_HIDES)
                .child(show(move || up.get() != ENDS, pad)),
        )
        .into()
}

pub fn up() {
    let window = Window::new("Content", changes_on_the_up).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        // Where the button goes up, and whether that is a click.
        for (what, then, to, clicks) in [
            ("it stays", STAYS, 30, true),
            ("it moves away", MOVES, 30, false),
            ("it is hidden", HIDES, 30, false),
            ("it is taken away", ENDS, 30, false),
            ("what it is in is hidden", AROUND_HIDES, 30, false),
            ("the window moves away", WINDOW_MOVES, 30, false),
            ("it stays, and the pointer has left it", STAYS, 130, false),
            ("it comes under the pointer", MOVES, 130, true),
            // Told before XAML has laid it out again.
            ("it grows to under the pointer", GROWS, 130, true),
            ("it shrinks away from it", SHRINKS, 30, false),
        ] {
            THEN.store(then, Ordering::SeqCst);
            // Not a double click.
            std::thread::sleep(Duration::from_millis(700));
            let at = d.mark();
            press(d.at("pad", 30.0, 30.0));
            if to != 30 {
                desk::move_to(d.at("pad", 30.0, 80.0));
                beat();
                desk::move_to(d.at("pad", 30.0, to.into()));
                beat();
            }
            desk::release();
            let ended = format!("pad Up 30,{to} Primary x1");
            let mut lines = vec!["pad Down 30,30 Primary x1", &ended];
            if clicks {
                lines.push("clicked pad");
            }
            d.told(what, at, &lines);
            if then != STAYS {
                let at = d.mark();
                THEN.store(RESET, Ordering::SeqCst);
                d.told("and back", at, &["again"]);
            }
            if then == WINDOW_MOVES {
                move_window(-100);
                d.settle();
            }
        }
    });
    check("the app ends well", done.is_ok(), done);
}

fn clipped() -> View {
    let child = |name: &'static str| {
        Surface::new()
            .width(40.0)
            .height(40.0)
            .background(RED)
            .on_click(clicked(name))
            .test_id(name)
    };
    let around = |name: &'static str| {
        Surface::new()
            .width(100.0)
            .height(80.0)
            .background(WHITE)
            .border_color(Rgba::rgb(0, 0, 220))
            .border_width(10.0)
            .on_click(clicked(name))
            .test_id(name)
    };
    Column::new()
        .gap(20.0)
        .padding(20.0)
        .child(around("square").child(child("a")))
        .child(around("round").corner_radius(30.0).child(child("b")))
        .into()
}

pub fn clip() {
    let window = Window::new("Content", clipped).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        for (what, id, at, line) in [
            ("on the border", "square", (2.0, 20.0), "clicked square"),
            ("on its last point", "square", (9.0, 20.0), "clicked square"),
            ("inside it", "square", (12.0, 20.0), "clicked a"),
            (
                "on the round border",
                "round",
                (12.0, 12.0),
                "clicked round",
            ),
            ("inside that", "round", (20.0, 20.0), "clicked b"),
        ] {
            let mark = d.mark();
            press(d.at(id, at.0, at.1));
            desk::release();
            beat();
            d.told(what, mark, &[line]);
        }
    });
    check("the app ends well", done.is_ok(), done);
}

fn two() -> View {
    let pad = |name: &'static str| {
        Surface::new()
            .width(100.0)
            .height(60.0)
            .background(RED)
            .on_pointer_events(PointerMask::PRESS, told(name))
            .on_click(clicked(name))
            .test_id(name)
    };
    Row::new()
        .gap(20.0)
        .padding(20.0)
        .child(pad("a"))
        .child(pad("b"))
        .into()
}

/// Fingers on the screen, each at its place and with what it does now.
pub(super) fn fingers(all: &[(u32, POINT, POINTER_FLAGS)]) -> windows::core::Result<()> {
    let contacts: Vec<_> = all
        .iter()
        .map(|(id, at, flags)| {
            let mut contact = POINTER_TOUCH_INFO::default();
            contact.pointerInfo.pointerType = PT_TOUCH;
            contact.pointerInfo.pointerId = *id;
            contact.pointerInfo.ptPixelLocation = *at;
            contact.pointerInfo.pointerFlags = *flags;
            contact
        })
        .collect();
    // SAFETY: a list of ours, for the length of the call.
    unsafe { InjectTouchInput(&contacts) }?;
    std::thread::sleep(Duration::from_millis(40));
    Ok(())
}

pub fn touch() {
    let window = Window::new("Content", two).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        // SAFETY: input on a test machine.
        let ready = unsafe { InitializeTouchInjection(2, TOUCH_FEEDBACK_NONE) };
        check("two fingers", ready.is_ok(), ready);
        let down = POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        let stay = POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        let (a, b) = (d.at("a", 50.0, 30.0), d.at("b", 50.0, 30.0));
        let steps = |what: &str, steps: &[&[(u32, POINT, POINTER_FLAGS)]], lines: &[&str]| {
            std::thread::sleep(Duration::from_millis(700));
            let at = d.mark();
            for step in steps {
                let done = fingers(step);
                if done.is_err() {
                    check("a finger", false, done);
                }
            }
            // A finger's place is not exact to the pixel.
            d.settle();
            let said: Vec<_> = (d.since(at).into_iter())
                .map(|line| {
                    let near = [49, 50, 51].map(|x| [29, 30, 31].map(|y| format!(" {x},{y} ")));
                    let place = near.iter().flatten().find(|at| line.contains(*at));
                    place.map_or(line.clone(), |at| line.replace(at, " 50,30 "))
                })
                .collect();
            check(what, said == lines, said);
        };
        let one = [
            "b Down 50,30 Primary x1",
            "b Up 50,30 Primary x1",
            "clicked b",
        ];
        steps(
            "one finger",
            &[&[(0, b, down)], &[(0, b, stay)], &[(0, b, POINTER_FLAG_UP)]],
            &one,
        );
        steps(
            "a second one while the first is down",
            &[
                &[(0, a, down)],
                &[(0, a, stay), (1, b, down)],
                &[(0, a, stay), (1, b, stay)],
                &[(0, a, stay), (1, b, POINTER_FLAG_UP)],
                &[(0, a, POINTER_FLAG_UP)],
            ],
            &[
                "a Down 50,30 Primary x1",
                "a Up 50,30 Primary x1",
                "clicked a",
            ],
        );
        steps(
            "and the second alone after it",
            &[&[(1, b, down)], &[(1, b, stay)], &[(1, b, POINTER_FLAG_UP)]],
            &one,
        );
    });
    check("the app ends well", done.is_ok(), done);
}

/// Surfaces that cannot have the focus, and one that has it.
fn one_can() -> View {
    let pad = |name: &'static str| {
        Surface::new()
            .width(100.0)
            .height(40.0)
            .background(RED)
            .focusable(false)
            .test_id(name)
    };
    let small = |name: &'static str| pad(name).width(50.0);
    let has = |on: bool| say(format!("focus {on}"));
    Column::new()
        .gap(10.0)
        .padding(20.0)
        .child(pad("keys").focusable(true).on_focus(has))
        .child(pad("clicks").on_click(clicked("clicks")))
        .child(pad("presses").on_pointer_events(PointerMask::PRESS, |_| ()))
        .child(
            pad("around")
                .on_click(clicked("around"))
                .child(small("inside").on_hover(|_| ())),
        )
        .child(
            pad("two")
                .on_click(clicked("two"))
                .child(small("clicks too").on_click(clicked("clicks too"))),
        )
        .child(
            pad("words")
                .on_click(clicked("words"))
                .child(Text::new("Some words").test_id("text")),
        )
        .child(pad("nothing"))
        .into()
}

/// A press on what cannot have the focus leaves it where it is.
pub fn stays() {
    let window = Window::new("Content", one_can).size(420.0, 480.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        let at = d.mark();
        d.click("keys");
        d.told("it has the focus", at, &["focus true"]);
        for id in [
            "clicks",
            "presses",
            "inside",
            "clicks too",
            "text",
            "nothing",
            "around",
        ] {
            std::thread::sleep(Duration::from_millis(700));
            let at = d.mark();
            press(d.at(id, 10.0, 10.0));
            beat();
            desk::release();
            d.settle();
            let said = d.since(at);
            check(id, !said.iter().any(|line| line == "focus false"), said);
            if d.since(at).iter().any(|line| line == "focus false") {
                d.click("keys");
            }
        }
    });
    check("the app ends well", done.is_ok(), done);
}

/// Two drawn sliders, and a surface beside them. The second is set between two
/// of its steps.
fn slides() -> View {
    let (at, coarse) = (signal(2.0), signal(45.0));
    Column::new()
        .gap(20.0)
        .padding(20.0)
        .child(
            Surface::new()
                .width(100.0)
                .height(60.0)
                .background(RED)
                .on_pointer_events(PointerMask::PRESS, told("card"))
                .test_id("card"),
        )
        .child(
            Slider::new(0.0, 10.0)
                .control_style(ControlStyle::Themed)
                .step(1.0)
                .value(move || at.get())
                .on_change(move |to| {
                    say(format!("slider {to}"));
                    at.set(to);
                })
                .width(200.0)
                .test_id("slider"),
        )
        .child(
            Slider::new(0.0, 100.0)
                .control_style(ControlStyle::Themed)
                .step(30.0)
                .value(move || coarse.get())
                .on_change(move |to| {
                    say(format!("coarse {to}"));
                    coarse.set(to);
                })
                .width(200.0)
                .test_id("coarse"),
        )
        .into()
}

/// Another program sets a drawn slider and steps it, and the app hears what it
/// hears of a key: also while the user holds a press, which goes on.
pub fn value() {
    let window = Window::new("Content", slides).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        // SAFETY: a UI Automation client.
        let set = |to: f64| unsafe { d.range("slider").SetValue(to) };
        // Of the slider itself: at its value, and another.
        let middle = |d: &Driver| {
            let rect = d.rect("slider");
            POINT {
                x: (rect.left + rect.right) / 2,
                y: (rect.top + rect.bottom) / 2,
            }
        };
        for (what, place, begins, to, ends) in [
            (
                "a press beside it",
                d.at("card", 30.0, 30.0),
                &["card Down 30,30 Primary x1"][..],
                8.0,
                &["card Up 30,30 Primary x1"][..],
            ),
            ("a press on it", middle(d), &["slider 5"], 3.0, &[]),
        ] {
            std::thread::sleep(Duration::from_millis(700));
            let at = d.mark();
            press(place);
            d.told(what, at, begins);
            let at = d.mark();
            let done = set(to);
            check("another program sets it then", done.is_ok(), done);
            d.told("the app hears it once", at, &[&format!("slider {to}")]);
            let at = d.mark();
            desk::release();
            d.told("and the press ends as it would", at, ends);
        }
        let at = d.mark();
        let done = set(3.0);
        check("where it is it can be set", done.is_ok(), done);
        d.told("and the app hears of none", at, &[]);

        // SAFETY: a UI Automation client.
        let small = unsafe { d.range("coarse").CurrentSmallChange() };
        check("its step", small == Ok(30.0), &small);
        let by = small.unwrap_or(f64::NAN);
        for (way, to) in [(1.0, 60), (1.0, 90), (1.0, 100), (-1.0, 90), (-1.0, 60)] {
            let at = d.mark();
            // Within the limits, as a screen reader asks for it.
            let asked = (d.value("coarse") + way * by).clamp(0.0, 100.0);
            // SAFETY: a UI Automation client.
            let done = unsafe { d.range("coarse").SetValue(asked) };
            check(&format!("step to {asked}"), done.is_ok(), done);
            d.told("the app hears", at, &[&format!("coarse {to}")]);
        }
    });
    check("the app ends well", done.is_ok(), done);
}

/// The app may go on.
static GO: AtomicBool = AtomicBool::new(false);

/// As a file dialog of the system's does inside a handler: the window hears of
/// the user meanwhile, and all of that waits in the queue.
fn work_on() {
    say("works");
    let end = Instant::now() + Duration::from_secs(10);
    while !GO.swap(false, Ordering::SeqCst) && Instant::now() < end {
        let mut msg = MSG::default();
        // SAFETY: messages of this thread's windows.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    say("done");
    let options =
        AlertOptions::new("Sure?").button(AlertButton::new("Yes").role(ButtonRole::Default));
    show_alert(options, |_| say("answered"));
}

fn waits() -> View {
    Column::new()
        .gap(20.0)
        .padding(20.0)
        .child(
            Button::new("ask")
                .control_style(ControlStyle::Native)
                .on_click(work_on)
                .test_id("ask"),
        )
        .child(
            Surface::new()
                .width(200.0)
                .height(80.0)
                .background(RED)
                .on_pointer_events(PointerMask::PRESS | PointerMask::DRAG, |e| {
                    told("card")(e);
                    let down = format!("{:?}", e.phase) == "Down";
                    if down && THEN.swap(0, Ordering::SeqCst) == 1 {
                        work_on();
                    }
                })
                .on_click(clicked("card"))
                .test_id("card"),
        )
        .child(
            Surface::new()
                .width(200.0)
                .height(24.0)
                .a11y_role(AccessibilityRole::SpinButton)
                .a11y_range(
                    || AccessibilityRange::new(3.0, 1.0, 12.0, 1.0),
                    |to| say(format!("card to {to}")),
                )
                .test_id("month"),
        )
        .into()
}

pub fn late() {
    let window = Window::new("Content", waits).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        // SAFETY: a plain query.
        let blocked = || !unsafe { IsWindowEnabled(d.hwnd) }.as_bool();
        let says = |at: usize, line: &str| {
            let heard = wait(|| d.since(at).iter().any(|said| said == line));
            check(line, heard, ());
        };
        // `there`: what the user does while the app is at work, and `after`:
        // once the dialog is up.
        let case =
            |what: &str, starts: &dyn Fn(), there: &dyn Fn(), after: &dyn Fn(), want: &[&str]| {
                std::thread::sleep(Duration::from_millis(700));
                let at = d.mark();
                starts();
                says(at, "works");
                there();
                std::thread::sleep(Duration::from_millis(200));
                GO.store(true, Ordering::SeqCst);
                d.until("the dialog blocks the window", blocked);
                d.settle();
                after();
                d.settle();
                d.answer_in("Sure?", "Yes");
                says(at, "answered");
                d.until("nothing blocks it", || !blocked());
                d.settle();
                let said: Vec<_> = (d.since(at).into_iter())
                    .filter(|line| line.contains("card"))
                    .collect();
                check(what, said == want, said);
            };
        let place = d.at("card", 40.0, 40.0);
        let nothing = || {};
        let asks = || d.invoke("ask");
        let on_card = || {
            THEN.store(1, Ordering::SeqCst);
            press(place);
        };
        let (down, up) = (|| press(place), desk::release);
        let both = || {
            down();
            up();
        };
        case(
            "a click that waited is not told",
            &asks,
            &both,
            &nothing,
            &[],
        );
        case("nor a press that is still held", &asks, &down, &up, &[]);
        let adjusts = || {
            // SAFETY: a UI Automation client.
            let done = unsafe { d.range("month").SetValue(5.0) };
            check("another program sets it", done.is_ok(), done);
        };
        case(
            "nor a value from another program",
            &asks,
            &adjusts,
            &nothing,
            &[],
        );
        let at = d.mark();
        adjusts();
        d.told("which is told without a dialog", at, &["card to 5"]);
        case("nor one that outlasts it", &asks, &down, &nothing, &[]);
        let at = d.mark();
        up();
        d.told("its release after that neither", at, &[]);
        let ended = ["card Down 40,40 Primary x1", "card Cancel 40,40 Primary"];
        case(
            "a release that waited ends the press",
            &on_card,
            &up,
            &nothing,
            &ended,
        );
        // It ends where the pointer was last.
        let dragged = [ended[0], "card Cancel 80,40 Primary"];
        let drags = || {
            desk::move_to(d.at("card", 60.0, 40.0));
            beat();
            desk::move_to(d.at("card", 80.0, 40.0));
            beat();
        };
        case(
            "moves that waited are not told",
            &on_card,
            &drags,
            &up,
            &dragged,
        );
        std::thread::sleep(Duration::from_millis(700));
        let at = d.mark();
        both();
        d.told(
            "and it can be clicked again",
            at,
            &[
                "card Down 40,40 Primary x1",
                "card Up 40,40 Primary x1",
                "clicked card",
            ],
        );
    });
    check("the app ends well", done.is_ok(), done);
}

impl Driver {
    /// Press `button` in the dialog called `title`.
    pub(super) fn answer_in(&self, title: &str, button: &str) {
        use windows::Win32::System::Variant::VARIANT;
        use windows::Win32::UI::Accessibility::{TreeScope_Descendants, UIA_NamePropertyId};
        let Some(dialog) = window(title) else {
            return check("a dialog to answer", false, title);
        };
        // SAFETY: a UI Automation client.
        let done = unsafe {
            let dialog = self.automation.ElementFromHandle(dialog);
            dialog
                .and_then(|dialog| {
                    let named = self
                        .automation
                        .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(button))?;
                    dialog.FindFirst(TreeScope_Descendants, &named)
                })
                .and_then(|found| found.GetCurrentPattern(UIA_InvokePatternId))
                .and_then(|p| p.cast::<IUIAutomationInvokePattern>()?.Invoke())
        };
        check("the answer", done.is_ok(), done);
    }
}
