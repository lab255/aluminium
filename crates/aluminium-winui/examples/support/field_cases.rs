//! `SecureInput` and `NumberInput` in the real content, for `content_probe`:
//! `secure`, `secure-refused`, `number`, `number-drafts`, `number-dialog`,
//! `number-steps`, `fields-asked`, `fields-kept` and `fields-windows`.
//! Assistive technology does not read a password, so what the field has shows in
//! what the next letter tells: WinUI has the caret at the start after a write.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium::view::{ModalOverlay, OverlayHandle, OverlayPlacement};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_A, VK_BACK, VK_DOWN, VK_END, VK_NEXT, VK_PRIOR, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SetTimer, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
};

use super::*;
use crate::compose_text::{Draft, Service};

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
/// The field is disabled then, or hidden.
const STOPS: u32 = 4;
const HIDES: u32 = 5;
/// 20 for what is more than 30.
const FAR: u32 = 6;

thread_local! {
    static WATCHED: RefCell<Option<Signal<f64>>> = const { RefCell::new(None) };
    static SECRET: RefCell<Option<Signal<String>>> = const { RefCell::new(None) };
    static NUMBER: RefCell<Option<Signal<f64>>> = const { RefCell::new(None) };
    /// What looks at the text focus, as long as the app runs.
    pub(super) static SERVICE: RefCell<Option<Service>> = const { RefCell::new(None) };
    /// A composition that goes on over several turns of the app.
    static DRAFT: RefCell<Option<Draft>> = const { RefCell::new(None) };
}

/// What the app has said of passwords, and what the log says for it.
static SECRETS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// `said` for the log: of a password only whose it is, and how long.
fn shown_as(said: &str) -> String {
    let secrets = SECRETS.lock().unwrap();
    let secret = secrets.iter().find(|(secret, _)| secret == said);
    secret.map_or(said, |(_, log)| log).into()
}

/// An order for the log: nothing of what is set.
fn named(order: &str) -> String {
    match order.split_once(':') {
        Some((of, what)) => format!("{of}:<{}>", what.encode_utf16().count()),
        None => order.into(),
    }
}

/// What an app hears of the password of `field`: for the driver to compare, and
/// not for the log.
pub(super) fn say_secret(field: &str, text: &str) {
    let log = format!("{field} <{}>", text.encode_utf16().count());
    let said = format!("{field} {text}");
    println!("APP {log}");
    SECRETS.lock().unwrap().push((said.clone(), log));
    SAID.lock().unwrap().push(said);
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
    let (stopped, away) = (signal(false), signal(false));
    SECRET.set(Some(secret));
    NUMBER.set(Some(number));
    let watched = signal(5.0);
    WATCHED.set(Some(watched));
    let dialog: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    // What the app does itself: in a turn of the core's.
    interval(10, move || {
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
            println!("DID {}: {:?}", named(other), act(other));
        }
        let (id, to) = own.split_once(':').expect("a value");
        match id {
            "number" => NUMBER.with_borrow(|n| n.unwrap().set(to.parse().unwrap())),
            "open" => {
                let on_top = || Column::new().padding(40.0).child(plain("Top")).into();
                let shown = ModalOverlay::new(OverlayPlacement::Center, on_top).show();
                dialog.borrow_mut().replace(shown);
            }
            "close" => {
                if let Some(shown) = dialog.borrow_mut().take() {
                    shown.close();
                }
            }
            "watched" => WATCHED.with_borrow(|n| n.unwrap().set(to.parse().unwrap())),
            "back" => {
                stopped.set(false);
                away.set(false);
            }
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
                    say_secret("secret", &text);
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
                    say_secret("loud", &text);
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
                        FAR if to > 30.0 => watched.set(20.0),
                        REFUSES if to > 20.0 => watched.set(was),
                        ASKS => {
                            watched.set(to);
                            ANSWER.store(TAKES, Ordering::SeqCst);
                            ask();
                        }
                        answer @ (STOPS | HIDES) => {
                            watched.set(to);
                            ANSWER.store(TAKES, Ordering::SeqCst);
                            match answer {
                                STOPS => stopped.set(true),
                                _ => away.set(true),
                            }
                        }
                        _ => watched.set(to),
                    }
                })
                .width(240.0)
                .enabled(move || !stopped.get())
                .hidden(move || gone.get() || away.get())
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
            SERVICE.with_borrow(|service| service.as_ref().unwrap().push_now())?;
            say("opened");
            return Ok(());
        }
        // One whose text is in the window itself, and not in the island there.
        Some(("host", _)) => {
            let host = window("Content").expect("the window");
            SERVICE.with_borrow(|service| service.as_ref().unwrap().push_of(host))?;
            say("opened");
            return Ok(());
        }
        Some(("push", _)) => {
            return SERVICE.with_borrow(|service| service.as_ref().unwrap().push_again());
        }
        // `begin 7`, and in a later turn `end now` or `cancel now`.
        Some(("begin", text)) => {
            let draft = SERVICE.with_borrow(|service| {
                let service = service.as_ref().unwrap();
                let draft = service.begin()?;
                service.draft(&draft, text).map(|()| draft)
            })?;
            DRAFT.set(Some(draft));
            return Ok(());
        }
        Some((how @ ("end" | "cancel"), _)) => {
            let draft = DRAFT.take().expect("a composition");
            let end = |service: &Service| service.end(draft, how == "end");
            return SERVICE.with_borrow(|service| end(service.as_ref().unwrap()));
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
                    println!("DURING {}: {:?}", named(then), act(then));
                }
                true
            });
            // The field may have ended it by itself.
            println!("COMPOSED {done:?}");
            return after.map_or(Ok(()), act);
        }
        _ => {}
    }
    let (id, to) = what.split_once(':').unwrap_or((what, ""));
    change(&pattern_of(id)?, to)
}

/// What another program works `id` with, for the thread it is asked from.
/// `id-up` and `id-down` are the arrows of a number field, `id-text` its text
/// part.
fn pattern_of(id: &str) -> windows::core::Result<windows::core::IUnknown> {
    let automation = desk::automation()?;
    // SAFETY: a UI Automation client of a window of this thread.
    unsafe {
        let root = automation.ElementFromHandle(window("Content").expect("the window"))?;
        for (arrow, n) in [("-up", 0), ("-down", 1)] {
            if let Some(id) = id.strip_suffix(arrow) {
                return desk::find(&automation, &root, id)?
                    .FindAll(TreeScope_Descendants, &buttons(&automation)?)?
                    .GetElement(n)?
                    .GetCurrentPattern(UIA_InvokePatternId);
            }
        }
        if let Some(id) = id.strip_suffix("-text") {
            let kind = windows::Win32::System::Variant::VARIANT::from(UIA_EditControlTypeId.0);
            let edits = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &kind)?;
            return desk::find(&automation, &root, id)?
                .FindFirst(TreeScope_Descendants, &edits)?
                .GetCurrentPattern(UIA_ValuePatternId);
        }
        let pattern = match id {
            "secret" | "loud" => UIA_ValuePatternId,
            "number" | "small" | "watched" => UIA_RangeValuePatternId,
            _ => UIA_InvokePatternId,
        };
        desk::find(&automation, &root, id)?.GetCurrentPattern(pattern)
    }
}

/// Another program sets `to`, or presses.
fn change(pattern: &windows::core::IUnknown, to: &str) -> windows::core::Result<()> {
    // SAFETY: a UI Automation client.
    unsafe {
        if let Ok(value) = pattern.cast::<IUIAutomationValuePattern>() {
            return value.SetValue(&to.into());
        }
        if let Ok(range) = pattern.cast::<IUIAutomationRangeValuePattern>() {
            return range.SetValue(to.parse().unwrap());
        }
        pattern.cast::<IUIAutomationInvokePattern>()?.Invoke()
    }
}

/// The arrow up of a number field.
fn arrow_in(
    automation: &IUIAutomation,
    field: &IUIAutomationElement,
) -> windows::core::Result<IUIAutomationElement> {
    // SAFETY: a UI Automation client.
    unsafe { field.FindFirst(TreeScope_Descendants, &buttons(automation)?) }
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
        println!("DID {}: {done:?}", named(what));
    }
}

impl Driver {
    fn acts(&self, all: &str) {
        *ORDER.lock().unwrap() = Some(all.into());
        let taken = wait(|| ORDER.lock().unwrap().is_none());
        assert!(taken, "{} was not taken", named(all));
        self.settle();
    }

    /// The app hears exactly `lines` after `at`, but for the focus.
    fn hears(&self, what: &str, at: usize, lines: &[&str]) {
        self.settle();
        let mut said = self.since(at);
        said.retain(|line| !line.starts_with("focus"));
        let saw: Vec<_> = said.iter().map(|line| shown_as(line)).collect();
        check(what, said == lines, saw);
    }

    /// The same with the focus's own lines, in their order.
    fn hears_all(&self, what: &str, at: usize, lines: &[&str]) {
        self.settle();
        let said = self.since(at);
        let saw: Vec<_> = said.iter().map(|line| shown_as(line)).collect();
        check(what, said == lines, saw);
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
        let arrow = arrow_in(&automation, &self.element(id));
        // SAFETY: a UI Automation client.
        let r = unsafe { arrow.and_then(|arrow| arrow.CurrentBoundingRectangle()) };
        let r = r.expect("the arrow up");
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
    shown(view, drive);
}

/// Access violations in this process; there must be none.
static FAULTS: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn fault(what: *mut *mut u32) -> i32 {
    // SAFETY: `EXCEPTION_POINTERS`, whose first is the record, which begins
    // with the code.
    if unsafe { **what } == 0xc000_0005 {
        FAULTS.fetch_add(1, Ordering::SeqCst);
    }
    0
}

#[link(name = "kernel32")]
extern "system" {
    fn AddVectoredExceptionHandler(
        first: u32,
        handler: unsafe extern "system" fn(*mut *mut u32) -> i32,
    ) -> *mut std::ffi::c_void;
}

fn shown(view: fn() -> View, drive: fn(&Driver)) {
    // SAFETY: the handler lives as long as the program, and only counts.
    unsafe { AddVectoredExceptionHandler(1, fault) };
    let app = move || {
        SERVICE.set(Some(Service::start().expect("the thread's text services")));
        // SAFETY: a timer of this thread's.
        unsafe { SetTimer(None, 0, 10, Some(turn)) };
        view()
    };
    let window_of = Window::new("Content", app).size(320.0, 620.0);
    let done = run(App::new().window(window_of), WinUiBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
    let faults = FAULTS.load(Ordering::SeqCst);
    check("no access violations", faults == 0, faults);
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
            d.hears(&named(all), at, lines);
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
        let length = read.map(|text| text.encode_utf16().count());
        check("nobody reads the password", hidden, length);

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

        // The other half does not come: the app's text shows with Return, or
        // as the focus goes.
        for (way, lines) in [
            ("Return", &["submitted", "clicked OK"] as &[&str]),
            ("the focus goes", &[]),
        ] {
            d.go_to("secret");
            d.acts("app secret:old");
            d.key_with(VK_A, VK_CONTROL);
            d.settle();
            desk::type_unit(high);
            d.acts("app secret:app");
            let at = d.mark();
            match way {
                "Return" => d.key(VK_RETURN),
                _ => d.go_to("plain"),
            }
            d.hears(&format!("half a character, and {way}"), at, lines);
            d.go_to("secret");
            d.key(VK_END);
            let at = d.mark();
            d.types("!");
            let what = format!("the app's text shows after it, {way}");
            d.hears(&what, at, &["secret app!"]);
        }

        // A context that comes later goes at once, before anything is typed.
        let at = d.mark();
        d.acts("open now");
        d.acts("context now");
        d.hears("a context more", at, &["opened", "context none"]);
        d.key_with(VK_A, VK_CONTROL);
        let at = d.mark();
        d.types("n");
        d.acts("context now");
        let lines = ["secret n", "context none"];
        d.hears("what is typed after it", at, &lines);
        // Its document has the text focus again only with the field's.
        d.go_to("plain");
        d.go_to("secret");
        d.key_with(VK_A, VK_CONTROL);
        let at = d.mark();
        d.acts("open now");
        desk::type_unit(high);
        d.acts("context now");
        d.hears("half a character after it", at, &["opened", "context none"]);
        let at = d.mark();
        desk::type_unit(low);
        d.hears("and the other half", at, &["secret 😀"]);

        // One that names the window around the field is the field's too.
        d.go_to("plain");
        d.go_to("secret");
        let at = d.mark();
        d.acts("host now");
        d.acts("context now");
        let what = "a context of the window's own";
        d.hears(what, at, &["opened", "context none"]);

        // The log has nothing of a password, whatever that looks like.
        let odd = "a|loud b";
        d.acts(&format!("app secret:{odd}"));
        d.key(VK_END);
        let at = d.mark();
        d.types("!");
        d.hears("an odd password", at, &[&format!("secret {odd}!")]);
        let log = [
            shown_as(&format!("secret {odd}!")),
            named(&format!("app secret:{odd}")),
        ];
        let good = log == ["secret <9>", "app secret:<8>"];
        check("the log has its length", good, log);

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
        // The app writes while an input method composes. If that changes
        // nothing, what the app wrote shows, and the user has given nothing.
        for (keys, how, lines, want) in [
            (VK_END, "cancel now", &[] as &[&str], 9.0),
            (VK_A, "cancel now", &[], 9.0),
            (VK_A, "end now", &["number 7"], 7.0),
        ] {
            let what = match keys {
                VK_A => format!("over all of it, {how}"),
                _ => format!("beside it, {how}"),
            };
            d.acts("app number:5");
            d.go_to("number");
            match keys {
                VK_A => d.key_with(VK_A, VK_CONTROL),
                keys => d.key(keys),
            }
            d.settle();
            let at = d.mark();
            d.acts("begin 7");
            d.acts("app number:9");
            d.hears(&format!("{what}: the app writes"), at, &[]);
            d.acts(how);
            d.key(VK_TAB);
            d.hears(&what, at, lines);
            d.shows_number(&what, want);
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

/// Two writes while an input method composes in the number field.
pub fn number_drafts() {
    fields(|d| {
        // The app and another program write during one composition, in both
        // orders: what comes last is the value. The user has 5 before it, and
        // the control still has that as the other program sets it.
        for (orders, lines, want) in [
            (["app number:9", "number:5"], &["number 5"] as &[&str], 5.0),
            (["app number:9", "number-text:5"], &["number 5"], 5.0),
            (["app number:9", "number:4"], &["number 4"], 4.0),
            (["app number:9", "number-text:4"], &["number 4"], 4.0),
            // The value the app has: nothing new.
            (["app number:9", "number:9"], &[], 9.0),
            (["app number:9", "number-text:9"], &[], 9.0),
            (["number:5", "app number:9"], &[], 9.0),
            (["number-text:5", "app number:9"], &[], 9.0),
            (["number:4", "app number:9"], &["number 4"], 9.0),
            (["number-text:4", "app number:9"], &["number 4"], 9.0),
        ] {
            for text in ["7", "5"] {
                let what = format!("draft {text}, {}, {}", orders[0], orders[1]);
                d.acts("app number:5");
                d.go_to("number");
                d.key_with(VK_A, VK_CONTROL);
                d.settle();
                let at = d.mark();
                d.acts(&format!("begin {text}"));
                for order in orders {
                    d.acts(order);
                }
                d.hears(&what, at, lines);
                d.shows_number(&what, want);
                // The control may have ended it by itself.
                d.acts("end now");
                d.key(VK_TAB);
                d.hears(&format!("{what}: nothing is left"), at, lines);
                d.shows_number(&format!("{what}: it stays"), want);
            }
        }
        d.print();
    });
}

/// A dialog comes over the number field in the same window. What an input method
/// has in there is cancelled, and what was typed before that is taken.
pub fn number_dialog() {
    fields(|d| {
        for (what, typed, drafted, written, lines, want) in [
            ("typed", "7", "", "", &["number 7"] as &[&str], 7.0),
            ("a draft", "", "7", "", &[], 5.0),
            ("a draft after a digit", "1", "0", "", &["number 1"], 1.0),
            ("a draft, and the app writes", "", "7", "9", &[], 9.0),
        ] {
            d.acts("app number:5");
            d.go_to("number");
            d.key_with(VK_A, VK_CONTROL);
            desk::type_text(typed);
            d.settle();
            let at = d.mark();
            if !drafted.is_empty() {
                d.acts(&format!("begin {drafted}"));
            }
            if !written.is_empty() {
                d.acts(&format!("app number:{written}"));
            }
            d.acts("app open:now");
            d.hears(&format!("{what}: as the dialog comes"), at, lines);
            d.shows_number(&format!("{what}: behind it"), want);
            if !drafted.is_empty() {
                d.acts("end now");
            }
            d.acts("app close:now");
            d.hears(&format!("{what}: nothing more comes"), at, lines);
            d.shows_number(&format!("{what}: it stays"), want);
            // The field has the focus again, and its value to go on from.
            let at = d.mark();
            d.key(VK_UP);
            let next = format!("number {}", want + 1.0);
            d.hears(&format!("{what}: a step"), at, &[&next]);
        }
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
                ("disables it", STOPS, &["watched 50"], 50.0),
                ("hides it", HIDES, &["watched 50"], 50.0),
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
                if matches!(answer, STOPS | HIDES) {
                    d.acts("app back:0");
                }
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
        // The app's answer to it was held back for the later value.
        ANSWER.store(CLAMPS, Ordering::SeqCst);
        let at = d.mark();
        d.acts("watched:40|watched-up:|watched:7");
        let lines = ["watched 40", "watched 21", "watched 7"];
        d.hears("a clamp, a step and a value", at, &lines);
        let now = d.value("watched");
        check("a clamp, a step and a value: shown", now == 7.0, now);
        // And that of the app's which took the first step.
        ANSWER.store(FAR, Ordering::SeqCst);
        let at = d.mark();
        d.acts("watched:40|watched-up:|watched-up:|watched:7");
        let lines = ["watched 40", "watched 21", "watched 22", "watched 7"];
        d.hears("two steps after a clamp", at, &lines);
        ANSWER.store(TAKES, Ordering::SeqCst);
        // The app writes a value that is out of the range.
        d.acts("app watched:150");
        let at = d.mark();
        d.acts("watched-down:");
        d.hears("a step after too much", at, &["watched 99"]);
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
            d.hears(&format!("{}, behind the alert", named(what)), at, &[]);
        }
        let now = d.value("watched");
        check("the number stays", now == 5.0, now);
        answer();
        has("the password stays", "mine");

        for what in ["secret:x", "watched:7", "watched-text:8", "watched-up:"] {
            let at = d.mark();
            d.acts(&format!("Ask|{what}"));
            d.until("the alert is there", || window("Sure?").is_some());
            let what = named(what);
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

/// Two fields that can be hidden, disabled and taken away, and hidden with what
/// they are in: `app way:hide` and so on.
fn kept_view() -> View {
    let (secret, number) = (signal("mine".to_owned()), signal(5.0));
    let way = signal(String::new());
    interval(10, move || {
        let ours = |o: &mut String| o.starts_with("app ");
        if let Some(order) = ORDER.lock().unwrap().take_if(ours) {
            way.set(order["app ".len()..].into());
        }
    })
    .detach();
    let is = move |what: &str| way.with(|way| way == what);
    let both = move || {
        Column::new()
            .spacing(10.0)
            .child(
                SecureInput::new()
                    .control_style(ControlStyle::Native)
                    .text(move || secret.get())
                    .on_input(move |text| {
                        say_secret("secret", &text);
                        secret.set(text);
                    })
                    .hidden(move || is("hidden"))
                    .enabled(move || !is("disabled"))
                    .test_id("secret"),
            )
            .child(
                NumberInput::new(0.0, 100.0)
                    .control_style(ControlStyle::Native)
                    .value(move || number.get())
                    .on_change(move |to| {
                        say(format!("watched {to}"));
                        number.set(to);
                    })
                    .hidden(move || is("hidden"))
                    .enabled(move || !is("disabled"))
                    .width(240.0)
                    .test_id("watched"),
            )
            .into()
    };
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(
            Surface::new()
                .hidden(move || is("hidden around"))
                .child(show(move || !is("gone"), both)),
        )
        .child(plain("Save"))
        .into()
}

/// Another program has the actions from before the fields were hidden, disabled
/// or gone, and does them now.
pub fn kept() {
    shown(kept_view, |d| {
        let all = [
            ("secret", "x"),
            ("watched", "7"),
            ("watched-text", "8"),
            ("watched-up", ""),
        ];
        // From this thread, as from another program: not from the app's own.
        let keep = || all.map(|(id, _)| pattern_of(id).expect("an action"));
        let tries = |kept: &[windows::core::IUnknown; 4], what: &str, lines: [&[&str]; 4]| {
            for (((id, to), action), lines) in all.iter().zip(kept).zip(lines) {
                let at = d.mark();
                println!("DID {id}: {:?}", change(action, to));
                d.hears(&format!("{id}, {what}"), at, lines);
            }
        };
        for way in ["hidden", "disabled", "hidden around", "gone"] {
            let kept = keep();
            let fields = ["secret", "watched"].map(|id| d.element(id));
            let around = arrow_in(&d.automation, &fields[1]).expect("an arrow");
            d.acts(&format!("app {way}"));
            tries(&kept, way, [&[]; 4]);
            // It may ask where they are, too: what is gone is nowhere.
            // SAFETY: a UI Automation client.
            let above = unsafe {
                let walker = d.automation.ControlViewWalker().expect("a walker");
                let all = [&fields[0], &fields[1], &around];
                let ask = |_| all.map(|field| walker.GetParentElement(field).is_ok());
                (0..20).map(ask).collect::<Vec<_>>()
            };
            // Of what is hidden XAML says one thing or the other.
            let good = match way {
                "gone" => above.iter().all(|got| *got == [false; 3]),
                "disabled" => above.iter().all(|got| *got == [true; 3]),
                _ => true,
            };
            check(&format!("{way}: what they are in"), good, above[0]);
            d.acts("app back");
            let now = d.value("watched");
            check(&format!("{way}: the number stays"), now == 5.0, now);
            d.go_to("secret");
            d.key(VK_END);
            let at = d.mark();
            d.types("!");
            d.hears(&format!("{way}: the password stays"), at, &["secret mine!"]);
            d.key(VK_BACK);
        }
        let lines: [&[&str]; 4] = [
            &["secret x"],
            &["watched 7"],
            &["watched 8"],
            &["watched 9"],
        ];
        tries(&keep(), "as nothing is in the way", lines);
        d.print();
    });
}

/// `name-plain` and `name-secret`.
fn pair(name: &'static str) -> View {
    let (text, secret) = (signal(String::new()), signal(String::new()));
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(
            TextInput::new()
                .control_style(ControlStyle::Native)
                .bind(text)
                .test_id(format!("{name}-plain")),
        )
        .child(
            SecureInput::new()
                .control_style(ControlStyle::Native)
                .text(move || secret.get())
                .on_input(move |text| {
                    say_secret(&format!("{name}-secret"), &text);
                    secret.set(text);
                })
                .test_id(format!("{name}-secret")),
        )
        .into()
}

/// Two windows of one thread: a password field has no input method, and one
/// that has the focus in its window leaves the other window's text alone.
pub fn windows() {
    let first = || {
        SERVICE.set(Some(Service::start().expect("the thread's text services")));
        // SAFETY: a timer of this thread's.
        unsafe { SetTimer(None, 0, 10, Some(turn)) };
        pair("a")
    };
    let app = App::new()
        .window(Window::new("Content", first).size(320.0, 240.0))
        .window(Window::new("Other", || pair("b")).size(320.0, 240.0));
    let done = run(app, WinUiBackend::new(), |a| {
        let b = Driver::find("Other");
        for (driver, x) in [(a, 40), (&b, 500)] {
            // SAFETY: a plain call about a window of this process.
            let _ = unsafe {
                let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
                SetWindowPos(driver.hwnd, None, x, 60, 0, 0, flags)
            };
        }
        let go = |id: &str| {
            let driver = if id.starts_with('a') { a } else { &b };
            desk::keys_to(driver.hwnd);
            driver.go_to(id);
            driver.key(VK_END);
        };
        let context = |id: &str, want: &str| {
            let at = a.mark();
            a.acts("context now");
            a.hears(&format!("the input context of {id}"), at, &[want]);
        };
        let types = |id: &str, letter: &str, want: &str| {
            go(id);
            context(id, "context none");
            let at = a.mark();
            a.types(letter);
            a.hears(&format!("what {id} has"), at, &[&format!("{id} {want}")]);
        };
        types("a-secret", "1", "1");
        // The first window goes on having its focus in the password field.
        go("b-plain");
        context("b-plain", "context there");
        a.acts("begin x");
        a.acts("context now");
        a.acts("end now");
        a.types("y");
        let now = b.text("b-plain");
        check("the other window composes", now == "xy", now);
        types("a-secret", "2", "12");
        types("b-secret", "3", "3");
        types("a-secret", "4", "124");
        types("b-secret", "5", "35");
        go("a-plain");
        context("a-plain", "context there");
        // A context more in the one window, while the focus is in the other.
        go("b-plain");
        a.acts("open now");
        context("b-plain, with one more", "context there");
        // SAFETY: a plain message.
        let _ = unsafe { PostMessageW(Some(b.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        desk::keys_to(a.hwnd);
        a.until("the other window goes", || window("Other").is_none());
        types("a-secret", "6", "1246");
    });
    check("the app ends well", done.is_ok(), done);
}
