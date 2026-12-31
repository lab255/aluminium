//! `SecureInput` and `NumberInput` in the real content, for `content_probe`:
//! `secure`, `secure-refused`, `number`, `number-steps` and `fields-asked`.
//! Assistive technology does not read a password, so what the field has shows in
//! what the next letter tells: WinUI has the caret at the start after a write.

use std::cell::RefCell;

use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_A, VK_BACK, VK_DOWN, VK_END, VK_NEXT, VK_PRIOR, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::SetTimer;

use super::*;
use crate::compose_text::Service;

/// What the driver wants of the app, one at a time.
static ORDER: Mutex<Option<String>> = Mutex::new(None);

/// What the app does with a number typed into the field that it watches.
static ANSWER: AtomicU32 = AtomicU32::new(TAKES);
const TAKES: u32 = 0;
/// No more than 20.
const CLAMPS: u32 = 1;
/// It stays as it was, if it is more than 20.
const REFUSES: u32 = 2;
/// The first is answered with an alert.
const ASKS: u32 = 3;

thread_local! {
    static WATCHED: RefCell<Option<Signal<f64>>> = const { RefCell::new(None) };
    static SECRET: RefCell<Option<Signal<String>>> = const { RefCell::new(None) };
    static NUMBER: RefCell<Option<Signal<f64>>> = const { RefCell::new(None) };
    /// What looks at the text focus, as long as the app runs.
    static SERVICE: RefCell<Option<Service>> = const { RefCell::new(None) };
}

fn ask() {
    let no = AlertButton::new("No").role(ButtonRole::Cancel);
    let options = AlertOptions::new("Sure?").button(no);
    show_alert(options, |_| say("answered"));
}

fn view() -> View {
    let (secret, loud) = (signal(String::new()), signal(String::new()));
    let (plain_text, number, small) = (signal(String::new()), signal(5.0), signal(0.0));
    let (off, gone) = (signal(false), signal(false));
    SECRET.set(Some(secret));
    NUMBER.set(Some(number));
    let watched = signal(5.0);
    WATCHED.set(Some(watched));
    // What the app does itself: in a turn of the core's.
    interval(10, || {
        let ours = |o: &mut String| o.starts_with("app ") || o.starts_with("cross ");
        let Some(order) = ORDER.lock().unwrap().take_if(ours) else {
            return;
        };
        let (what, with) = order.split_once(' ').expect("an order");
        let (other, own) = match what {
            "cross" => with.split_once('|').expect("two"),
            _ => ("", with),
        };
        if !other.is_empty() {
            println!("DID {other}: {:?}", act(other));
        }
        let (id, to) = own.split_once(':').expect("a value");
        match id {
            "number" => NUMBER.with_borrow(|n| n.unwrap().set(to.parse().unwrap())),
            "watched" => WATCHED.with_borrow(|n| n.unwrap().set(to.parse().unwrap())),
            _ => SECRET.with_borrow(|s| s.unwrap().set(to.into())),
        }
    })
    .detach();
    let native = ControlStyle::Native;
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(
            SecureInput::new()
                .control_style(native)
                .placeholder("Password")
                .text(move || secret.get())
                .on_input(move |text| {
                    say(format!("secret {text}"));
                    secret.set(text);
                })
                .on_submit(|| say("submitted"))
                .on_focus(|on| say(format!("focus secret {on}")))
                .hidden(move || gone.get())
                .test_id("secret"),
        )
        // The app has it in capitals.
        .child(
            SecureInput::new()
                .control_style(native)
                .text(move || loud.get())
                .on_input(move |text| {
                    say(format!("loud {text}"));
                    loud.set(text.to_uppercase());
                })
                .test_id("loud"),
        )
        .child(
            TextInput::new()
                .control_style(native)
                .bind(plain_text)
                .test_id("plain"),
        )
        .child(
            NumberInput::new(0.0, 10.0)
                .control_style(native)
                .value(move || number.get())
                .on_change(move |to| {
                    say(format!("number {to}"));
                    number.set(to);
                })
                .on_focus(|on| say(format!("focus number {on}")))
                .enabled(move || !off.get())
                .width(240.0)
                .test_id("number"),
        )
        .child(
            NumberInput::new(-1.0, 1.0)
                .control_style(native)
                .step(0.1)
                .value(move || small.get())
                .on_change(move |to| {
                    say(format!("small {to}"));
                    small.set(to);
                })
                .width(240.0)
                .test_id("small"),
        )
        .child(
            NumberInput::new(0.0, 100.0)
                .control_style(native)
                .value(move || watched.get())
                .on_change(move |to| {
                    say(format!("watched {to}"));
                    let was = watched.get();
                    match ANSWER.load(Ordering::SeqCst) {
                        CLAMPS => watched.set(to.min(20.0)),
                        REFUSES if to > 20.0 => watched.set(was),
                        ASKS => {
                            watched.set(to);
                            ANSWER.store(TAKES, Ordering::SeqCst);
                            ask();
                        }
                        _ => watched.set(to),
                    }
                })
                .width(240.0)
                .hidden(move || gone.get())
                .test_id("watched"),
        )
        .child(plain("Save"))
        .child(plain("OK").role(ButtonRole::Default))
        .child(button("Ask").on_click(ask))
        .child(button("Gone").on_click(move || gone.set(!gone.get())))
        .child(button("Off").on_click(move || off.set(!off.get())))
        .into()
}

/// One thing that is done in the app's thread: `secret:text`, `number:7` by
/// another program, a button's name. `app secret:text` is the app's own, and
/// `cross secret:text|secret:text` both in one turn of the app.
fn act(what: &str) -> windows::core::Result<()> {
    match what.split_once(' ') {
        Some(("context", _)) => {
            let open = SERVICE.with_borrow(|service| service.as_ref().unwrap().is_open());
            say(format!("context {}", if open { "there" } else { "none" }));
            return Ok(());
        }
        Some(("open", _)) => {
            return SERVICE.with_borrow(|service| service.as_ref().unwrap().push_now());
        }
        Some(("push", _)) => {
            return SERVICE.with_borrow(|service| service.as_ref().unwrap().push_again());
        }
        // `draft 7>number:4`: the second while an input method has the first in
        // the field with the focus; with `>>`, after it has committed that.
        Some(("draft", with)) => {
            let (text, then) = with.split_once('>').expect("what comes then");
            let (text, then) = (vec![text.to_owned()], then.to_owned());
            let (during, after) = match then.strip_prefix('>') {
                Some(then) => (None, Some(then)),
                None => (Some(then.as_str()), None),
            };
            let service = Service::start()?;
            let done = service.compose_steps(&text, true, &|_| {
                if let Some(then) = during {
                    println!("DURING {then}: {:?}", act(then));
                }
                true
            });
            // The field may have ended it by itself.
            println!("COMPOSED {done:?}");
            return after.map_or(Ok(()), act);
        }
        _ => {}
    }
    let automation = desk::automation()?;
    let (id, to) = what.split_once(':').unwrap_or((what, ""));
    // SAFETY: a UI Automation client of a window of this thread.
    unsafe {
        let root = automation.ElementFromHandle(window("Content").expect("the window"))?;
        // The arrow up of a number field.
        if let Some(id) = id.strip_suffix("-up") {
            return desk::find(&automation, &root, id)?
                .FindFirst(TreeScope_Descendants, &buttons(&automation)?)?
                .GetCurrentPattern(UIA_InvokePatternId)?
                .cast::<IUIAutomationInvokePattern>()?
                .Invoke();
        }
        // The text part of a number field, which takes a text.
        if let Some(id) = id.strip_suffix("-text") {
            let kind = windows::Win32::System::Variant::VARIANT::from(UIA_EditControlTypeId.0);
            let edits = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &kind)?;
            return desk::find(&automation, &root, id)?
                .FindFirst(TreeScope_Descendants, &edits)?
                .GetCurrentPattern(UIA_ValuePatternId)?
                .cast::<IUIAutomationValuePattern>()?
                .SetValue(&to.into());
        }
        let it = desk::find(&automation, &root, id)?;
        match id {
            "secret" | "loud" => it
                .GetCurrentPattern(UIA_ValuePatternId)?
                .cast::<IUIAutomationValuePattern>()?
                .SetValue(&to.into()),
            "number" | "small" | "watched" => it
                .GetCurrentPattern(UIA_RangeValuePatternId)?
                .cast::<IUIAutomationRangeValuePattern>()?
                .SetValue(to.parse().unwrap()),
            _ => it
                .GetCurrentPattern(UIA_InvokePatternId)?
                .cast::<IUIAutomationInvokePattern>()?
                .Invoke(),
        }
    }
}

fn buttons(automation: &IUIAutomation) -> windows::core::Result<IUIAutomationCondition> {
    let kind = windows::Win32::System::Variant::VARIANT::from(UIA_ButtonControlTypeId.0);
    // SAFETY: a plain call on a live object.
    unsafe { automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &kind) }
}

/// From a timer of Windows', so that nothing of the core's is under way.
unsafe extern "system" fn turn(_: HWND, _: u32, _: usize, _: u32) {
    let ours = |o: &mut String| !o.starts_with("app ") && !o.starts_with("cross ");
    let Some(all) = ORDER.lock().unwrap().take_if(ours) else {
        return;
    };
    for what in all.split('|') {
        let done = act(what);
        println!("DID {what}: {done:?}");
    }
}

impl Driver {
    fn acts(&self, all: &str) {
        *ORDER.lock().unwrap() = Some(all.into());
        let taken = wait(|| ORDER.lock().unwrap().is_none());
        assert!(taken, "{all} was not taken");
        self.settle();
    }

    /// The app hears exactly `lines` after `at`, but for the focus.
    fn hears(&self, what: &str, at: usize, lines: &[&str]) {
        self.settle();
        let mut said = self.since(at);
        said.retain(|line| !line.starts_with("focus"));
        check(what, said == lines, said);
    }

    /// The same with the focus's own lines, in their order.
    fn hears_all(&self, what: &str, at: usize, lines: &[&str]) {
        self.settle();
        let said = self.since(at);
        check(what, said == lines, said);
    }

    fn types(&self, text: &str) {
        for letter in text.chars() {
            desk::type_text(&letter.to_string());
            self.settle();
        }
    }

    /// The middle of the arrow up of `id`, on the screen.
    fn arrow_up(&self, id: &str) -> POINT {
        let automation = desk::automation().unwrap();
        let first = buttons(&automation).and_then(|buttons| {
            // SAFETY: a UI Automation client.
            unsafe {
                self.element(id)
                    .FindFirst(TreeScope_Descendants, &buttons)?
                    .CurrentBoundingRectangle()
            }
        });
        let r = first.expect("the arrow up");
        POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        }
    }

    fn shows_number(&self, what: &str, want: f64) {
        let now = self.value("number");
        check(&format!("{what}: shown"), now == want, now);
    }

    fn go_to(&self, id: &str) {
        self.click(id);
        self.settle();
    }
}

fn fields(drive: fn(&Driver)) {
    let app = || {
        SERVICE.set(Some(Service::start().expect("the thread's text services")));
        // SAFETY: a timer of this thread's.
        unsafe { SetTimer(None, 0, 10, Some(turn)) };
        view()
    };
    let window_of = Window::new("Content", app).size(320.0, 620.0);
    let done = run(App::new().window(window_of), WinUiBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
}

pub fn secure() {
    fields(|d| {
        // What an input method finds: something in a text field, and nothing in
        // a password field, each time it gets the focus.
        for (id, want) in [
            ("plain", "context there"),
            ("secret", "context none"),
            ("loud", "context none"),
            ("plain", "context there"),
            ("secret", "context none"),
        ] {
            d.go_to(id);
            let at = d.mark();
            d.acts("context now");
            d.hears(&format!("the input context of {id}"), at, &[want]);
        }

        let at = d.mark();
        d.types("abc");
        d.hears("each letter", at, &["secret a", "secret ab", "secret abc"]);
        let at = d.mark();
        d.key(VK_BACK);
        d.key(VK_RETURN);
        let lines = ["secret ab", "submitted", "clicked OK"];
        d.hears("a letter goes, and Return", at, &lines);
        let at = d.mark();
        desk::type_text("1");
        d.key(VK_TAB);
        d.hears_all(
            "a letter and Tab",
            at,
            &["secret ab1", "focus secret false"],
        );

        // The app writes.
        let at = d.mark();
        d.acts("app secret:new");
        d.hears("a write is not told back", at, &[]);
        d.go_to("secret");
        d.key_with(VK_A, VK_CONTROL);
        let at = d.mark();
        desk::type_text("😀");
        d.hears("an emoji over all of it, once", at, &["secret 😀"]);

        // More than one edit before the app hears of any, and what comes after.
        for (all, lines) in [
            ("secret:x|secret:", &["secret x", "secret "] as &[&str]),
            ("secret:y|Save", &["secret y", "clicked Save"]),
        ] {
            let at = d.mark();
            d.acts(all);
            d.hears(all, at, lines);
        }
        // A write that crosses an edit waits for it: the edit counts.
        d.acts("cross secret:mine|secret:theirs");
        d.go_to("secret");
        d.key(VK_END);
        let at = d.mark();
        desk::type_text("!");
        d.hears("the edit counts", at, &["secret mine!"]);

        // Assistive technology may set a password, and not read it.
        let read = {
            let value: IUIAutomationValuePattern = d.pattern("secret", UIA_ValuePatternId);
            // SAFETY: a UI Automation client.
            unsafe { value.CurrentValue() }.map(|text| text.to_string())
        };
        let hidden = !read.as_ref().is_ok_and(|text| !text.is_empty());
        check("nobody reads the password", hidden, read);

        // Half an emoji is there when the app writes.
        let [high, low] = [0xd83d, 0xde00];
        d.key_with(VK_A, VK_CONTROL);
        d.key(VK_BACK);
        d.settle();
        let at = d.mark();
        desk::type_unit(high);
        d.acts("app secret:app");
        d.hears("half a character is not told", at, &[]);
        desk::type_unit(low);
        d.hears("the whole one is", at, &["secret 😀"]);

        // A context that comes later: what is typed then may be an input
        // method's. It is not taken, and the context goes again.
        let at = d.mark();
        d.acts("open now|context now");
        d.hears("there is a context", at, &["context there"]);
        let at = d.mark();
        d.types("n");
        d.acts("context now");
        d.hears("what is typed into it", at, &["context none"]);
        d.key_with(VK_A, VK_CONTROL);
        let at = d.mark();
        d.types("p");
        d.hears("and after it", at, &["secret p"]);

        // An app that changes each letter.
        d.go_to("loud");
        let at = d.mark();
        desk::type_text("q");
        d.hears("the app's own way of it", at, &["loud q"]);
        d.key(VK_END);
        let at = d.mark();
        desk::type_text("r");
        d.hears("stays in the field", at, &["loud Qr"]);
        d.print();
    });
}

/// A program in the app puts a text context back each time one is taken away.
pub fn refused() {
    fields(|d| {
        d.go_to("plain");
        d.acts("push again");
        d.click("secret");
        d.settle();
        let at = d.mark();
        d.types("abc");
        d.hears("no typed text", at, &[]);
        let at = d.mark();
        d.acts("secret:set");
        d.hears("another program's text", at, &["secret set"]);
        // It may have got the focus with that.
        let at = d.mark();
        d.types("d");
        d.hears("and still no typed text", at, &[]);
        d.go_to("plain");
        d.types("x");
        let now = d.text("plain");
        check("the other field goes on", now == "x", now);
        d.print();
    });
}

pub fn number() {
    fields(|d| {
        let value = |id: &str| d.value(id);
        d.go_to("number");
        let at = d.mark();
        d.key(VK_UP);
        d.key(VK_UP);
        d.key(VK_DOWN);
        d.hears("the arrow keys", at, &["number 6", "number 7", "number 6"]);

        d.key_with(VK_A, VK_CONTROL);
        let at = d.mark();
        d.types("8");
        d.hears("what is typed is no value yet", at, &[]);
        d.key(VK_RETURN);
        let lines = ["number 8", "clicked OK"];
        d.hears("Return makes it one", at, &lines);

        d.key_with(VK_A, VK_CONTROL);
        d.types("3");
        let at = d.mark();
        d.key(VK_TAB);
        let lines = ["number 3", "focus number false"];
        d.hears_all("the value, then the focus", at, &lines);

        // Out of the range, and no number.
        for (typed, lines, want) in [
            ("99", &["number 10", "clicked OK"] as &[&str], 10.0),
            ("two", &["clicked OK"], 10.0),
            ("2.5", &["number 2.5", "clicked OK"], 2.5),
        ] {
            d.go_to("number");
            d.key_with(VK_A, VK_CONTROL);
            d.types(typed);
            let at = d.mark();
            d.key(VK_RETURN);
            d.hears(&format!("{typed:?} is typed"), at, lines);
            let now = value("number");
            check(&format!("{typed:?} is shown"), now == want, now);
        }

        // An arrow confirms what is typed, and goes on from there.
        d.key_with(VK_A, VK_CONTROL);
        d.types("4");
        let at = d.mark();
        d.key(VK_UP);
        d.hears("typed, and an arrow key", at, &["number 4", "number 5"]);

        // Steps add up without noise.
        d.go_to("small");
        let at = d.mark();
        for _ in 0..3 {
            d.key(VK_UP);
        }
        d.hears("tenths", at, &["small 0.1", "small 0.2", "small 0.3"]);

        // Another program, and the app.
        let at = d.mark();
        d.acts("number:4|Save");
        d.hears("another program's value", at, &["number 4", "clicked Save"]);
        let at = d.mark();
        d.acts("app number:6");
        d.hears("a write is not told back", at, &[]);
        check("and shows", value("number") == 6.0, value("number"));

        let at = d.mark();
        d.acts("cross number:3|number:9");
        d.hears("a write that crosses a value", at, &["number 3"]);
        d.shows_number("the user's value", 3.0);
        d.acts("number-text:7");
        d.shows_number("another program's text is the value", 7.0);

        // An input method composes in the field: a value of another program's
        // counts, during the draft and after its end, once and at once.
        for (order, lines, want) in [
            ("draft 1>number:4", &["number 4"] as &[&str], 4.0),
            ("draft 2>number-text:5", &["number 5"], 5.0),
            ("draft 3>>number:6", &["number 6"], 6.0),
            ("draft 1>>number-text:8", &["number 8"], 8.0),
            // The value it has already.
            ("draft 2>number:8", &[], 8.0),
            ("draft 3>>number-text:8", &[], 8.0),
        ] {
            d.go_to("number");
            d.key_with(VK_A, VK_CONTROL);
            d.settle();
            let at = d.mark();
            d.acts(order);
            d.hears(order, at, lines);
            d.shows_number(order, want);
            let at = d.mark();
            d.key(VK_TAB);
            d.hears(&format!("{order}: nothing is left"), at, &[]);
            d.shows_number(&format!("{order}: it stays"), want);
        }
        d.acts("app number:6");

        d.invoke("Off");
        d.settle();
        let _ = desk::capture_screen("fields.bmp");
        let at = d.mark();
        d.acts("number:1");
        d.hears("disabled, it takes nothing", at, &[]);
        check("and stays", value("number") == 6.0, value("number"));
        d.print();
    });
}

/// A step comes after what was typed, and goes on from the app's answer to it:
/// by a key, an arrow, the wheel, and another program that presses the arrow.
pub fn steps() {
    fields(|d| {
        for way in ["key", "arrow", "wheel", "program"] {
            let step = || match way {
                "key" => d.key(VK_UP),
                "arrow" => desk::click(d.arrow_up("watched")),
                "wheel" => {
                    let r = d.rect("watched");
                    let at = POINT {
                        x: r.left + 20,
                        y: (r.top + r.bottom) / 2,
                    };
                    // Away from the user.
                    desk::wheel(at, -1);
                }
                _ => d.acts("watched-up:"),
            };
            for (name, answer, lines, want) in [
                (
                    "takes it",
                    TAKES,
                    &["watched 50", "watched 51"] as &[&str],
                    51.0,
                ),
                ("clamps it", CLAMPS, &["watched 50", "watched 21"], 20.0),
                ("refuses it", REFUSES, &["watched 50", "watched 6"], 6.0),
                ("asks", ASKS, &["watched 50"], 50.0),
            ] {
                let what = format!("{way}, the app {name}");
                ANSWER.store(TAKES, Ordering::SeqCst);
                d.acts("app watched:5");
                d.go_to("watched");
                d.key_with(VK_A, VK_CONTROL);
                d.types("50");
                ANSWER.store(answer, Ordering::SeqCst);
                let at = d.mark();
                step();
                if answer == ASKS {
                    d.until("the alert is there", || window("Sure?").is_some());
                }
                d.hears(&what, at, lines);
                let now = d.value("watched");
                check(&format!("{what}: shown"), now == want, now);
                if answer == ASKS {
                    d.key(VK_ESCAPE);
                    d.until("it is answered", || {
                        d.since(at).contains(&"answered".into())
                    });
                    d.settle();
                    let now = d.value("watched");
                    check(&format!("{what}: shown after it"), now == want, now);
                }
            }
        }
        // What a screen reader is told of the steps is the app's step.
        for (id, want) in [("watched", (1.0, 10.0)), ("small", (0.1, 1.0))] {
            let range: IUIAutomationRangeValuePattern = d.pattern(id, UIA_RangeValuePatternId);
            // SAFETY: a UI Automation client.
            let steps = unsafe { (range.CurrentSmallChange(), range.CurrentLargeChange()) };
            let good = steps == (Ok(want.0), Ok(want.1));
            check(&format!("the steps of {id}"), good, steps);
        }
        // Nothing typed: one step each, and none past the end.
        ANSWER.store(TAKES, Ordering::SeqCst);
        d.acts("app watched:98");
        let at = d.mark();
        d.acts("watched-up:|watched-up:|watched-up:");
        d.hears("three in one turn", at, &["watched 99", "watched 100"]);
        // A step goes on from what the app has at its turn, and not from what
        // the user has given the field since.
        let at = d.mark();
        d.acts("watched:40|watched-up:|watched:7|watched-up:");
        let lines = ["watched 40", "watched 41", "watched 7", "watched 8"];
        d.hears("a value after the step", at, &lines);
        let now = d.value("watched");
        check("a value after the step: shown", now == 8.0, now);
        d.acts("app watched:100");
        d.go_to("watched");
        let at = d.mark();
        d.key(VK_PRIOR);
        d.key(VK_NEXT);
        d.key(VK_DOWN);
        d.hears("pages", at, &["watched 90", "watched 89"]);
        d.print();
    });
}

/// A dialog over the window: another program changes nothing in either field,
/// and what waited in the queue as it came is not told.
pub fn asked() {
    fields(|d| {
        // XAML forgets the peers of what is hidden, and makes others.
        for _ in 0..2 {
            d.invoke("Gone");
            d.settle();
        }
        d.acts("app secret:mine");
        let answer = || {
            let at = d.mark();
            d.key(VK_ESCAPE);
            d.until("the answer", || d.since(at).contains(&"answered".into()));
            d.settle();
        };
        // What the password field has: the caret is at the start after a write.
        let has = |what: &str, want: &str| {
            d.go_to("secret");
            d.key_with(VK_A, VK_CONTROL);
            d.key(VK_END);
            let at = d.mark();
            d.types("!");
            d.hears(what, at, &[&format!("secret {want}!")]);
            d.key(VK_BACK);
            d.settle();
        };
        d.acts("Ask");
        d.until("the alert is there", || window("Sure?").is_some());
        d.settle();
        let at = d.mark();
        for what in ["secret:x", "watched:7", "watched-text:8", "watched-up:"] {
            d.acts(what);
            d.hears(&format!("{what}, behind the alert"), at, &[]);
        }
        let now = d.value("watched");
        check("the number stays", now == 5.0, now);
        answer();
        has("the password stays", "mine");

        for what in ["secret:x", "watched:7", "watched-text:8", "watched-up:"] {
            let at = d.mark();
            d.acts(&format!("Ask|{what}"));
            d.until("the alert is there", || window("Sure?").is_some());
            d.hears(&format!("{what}, late"), at, &[]);
            let now = d.value("watched");
            check(&format!("{what}, late: the number"), now == 5.0, now);
            answer();
            has(&format!("{what}, late: the password"), "mine");
        }
        // And both still work.
        let at = d.mark();
        d.acts("secret:y|watched:7|watched-up:");
        let lines = ["secret y", "watched 7", "watched 8"];
        d.hears("without a dialog", at, &lines);
        d.print();
    });
}
