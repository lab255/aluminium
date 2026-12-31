//! `TextInput` in the real content, for `content_probe`: `text` (keys, the
//! app's answers, the order of what is told) and `text-compose` (an input
//! method of our own, in the app's thread: the ends of a composition).

use std::cell::RefCell;

use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_BACK, VK_HOME, VK_LEFT, VK_X, VK_Z};
use windows::Win32::UI::TextServices::{ITfComposition, ITfContext, ITfRange, TF_IAS_QUERYONLY};
use windows::Win32::UI::TextServices::{
    ITfContextComposition, ITfInsertAtSelection, INSERT_TEXT_AT_SELECTION_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::SetTimer;

use super::*;
use crate::compose_text::{self, Service};

/// What the driver wants of the app, one at a time.
static ORDER: Mutex<Option<String>> = Mutex::new(None);

fn view() -> View {
    let name = signal(String::new());
    NAME.set(Some(name));
    let loud = signal(String::new());
    let gone = signal(false);
    let off = signal(false);
    let there = signal(true);
    let field = FocusHandle::new();
    let button = FocusHandle::new();
    let (to_field, to_button) = (field.clone(), button.clone());
    interval(10, move || {
        let Some(order) = ORDER.lock().unwrap().take() else {
            return;
        };
        let (what, with) = order.split_once(' ').unwrap_or((&order, ""));
        match what {
            "write" => name.set(with.into()),
            "hide" => gone.set(with == "on"),
            "disable" => off.set(with == "on"),
            "remove" => there.set(with != "on"),
            "to" if with == "field" => to_field.focus(),
            "to" => to_button.focus(),
            // The input method's, in a turn of its own.
            _ => {
                *ORDER.lock().unwrap() = Some(order);
                return;
            }
        }
        say(format!("did {order}"));
    })
    .detach();
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(list_keyed(
            move || match there.get() {
                true => vec![()],
                false => vec![],
            },
            |_| 0,
            move |_, _| {
                TextInput::new()
                    .control_style(ControlStyle::Native)
                    .placeholder("Your name")
                    .text(move || name.get())
                    .on_input(move |text| {
                        say(format!("name {text}"));
                        name.set(text);
                    })
                    .on_submit(|| say("submitted"))
                    .on_focus(|on| say(format!("focus name {on}")))
                    .hidden(move || gone.get())
                    .enabled(move || !off.get())
                    .focus_handle(&field)
                    .test_id("name")
                    .into()
            },
        ))
        // The app has it in capitals.
        .child(
            TextInput::new()
                .control_style(ControlStyle::Native)
                .text(move || loud.get())
                .on_input(move |text| loud.set(text.to_uppercase()))
                .test_id("loud"),
        )
        .child(button_with(&button))
        .child(plain("OK").role(ButtonRole::Default))
        .child(plain("Cancel").role(ButtonRole::Cancel))
        .into()
}

fn button_with(handle: &FocusHandle) -> Button {
    plain("Save")
        .shortcut(Shortcut::primary('k'))
        .focus_handle(handle)
}

impl Driver {
    pub(super) fn text(&self, id: &str) -> String {
        use windows::Win32::UI::Accessibility::{IUIAutomationValuePattern, UIA_ValuePatternId};
        // SAFETY: a UI Automation client.
        unsafe {
            let value: IUIAutomationValuePattern = self
                .element(id)
                .GetCurrentPattern(UIA_ValuePatternId)
                .and_then(|p| p.cast())
                .unwrap();
            value.CurrentValue().unwrap_or_default().to_string()
        }
    }

    fn shows(&self, what: &str, id: &str, want: &str) {
        let mut now = String::new();
        let good = wait(|| {
            now = self.text(id);
            now == want
        });
        self.settle();
        now = self.text(id);
        check(what, good && now == want, now);
    }

    /// Give an order and wait until it was taken.
    fn order(&self, order: &str) {
        *ORDER.lock().unwrap() = Some(order.into());
        let taken = wait(|| ORDER.lock().unwrap().is_none());
        assert!(taken, "{order} was not taken");
        self.settle();
    }
}

pub fn text() {
    drive(|d| {
        let _ = desk::capture_screen("text.bmp");
        d.click("name");
        d.until("a click gives it the focus", || d.focused() == "name");
        d.settle();
        let at = d.mark();
        for letter in ["a", "b", "c"] {
            desk::type_text(letter);
            d.settle();
        }
        d.told("each letter", at, &["name a", "name ab", "name abc"]);
        d.shows("it shows them", "name", "abc");

        // The app's answer is the text itself: the caret stays.
        let at = d.mark();
        d.key(VK_LEFT);
        desk::type_text("x");
        d.settle();
        desk::type_text("y");
        d.settle();
        d.told("in the middle", at, &["name abxc", "name abxyc"]);
        d.key(VK_BACK);
        d.shows("and there it goes on", "name", "abxc");

        // What is told late is told before what comes after it.
        let at = d.mark();
        desk::type_text("1");
        d.key(VK_RETURN);
        let lines = ["name abx1c", "submitted", "clicked OK"];
        d.told("a letter and Return", at, &lines);
        let at = d.mark();
        desk::type_text("2");
        d.key_with(VK_K, VK_CONTROL);
        d.told(
            "a letter and a shortcut",
            at,
            &["name abx12c", "clicked Save"],
        );
        let at = d.mark();
        d.key_with(VK_RETURN, VK_SHIFT);
        d.told("Shift+Return is no submit", at, &[]);
        let at = d.mark();
        desk::type_text("3");
        d.key(VK_TAB);
        let lines = ["name abx123c", "focus name false"];
        d.told("a letter and Tab", at, &lines);
        d.key_with(VK_TAB, VK_SHIFT);
        d.until("back", || d.focused() == "name");
        let at = d.mark();
        d.key(VK_ESCAPE);
        d.told("Escape is the cancel button's", at, &["clicked Cancel"]);

        // The app writes.
        let at = d.mark();
        d.order("write other");
        d.told("a write is not told back", at, &["did write other"]);
        d.shows("and shows", "name", "other");
        d.key_with(VK_A, VK_CONTROL);
        let at = d.mark();
        desk::type_text("😀");
        d.told("an emoji over all of it, once", at, &["name 😀"]);
        d.key_with(VK_Z, VK_CONTROL);
        d.settle();
        println!("UNDO {:?} {:?}", d.text("name"), d.since(at));
        d.order("write cut me");
        d.key(VK_HOME);
        d.key_with(VK_A, VK_CONTROL);
        let at = d.mark();
        d.key_with(VK_X, VK_CONTROL);
        d.told("cut", at, &["name "]);
        d.key_with(VIRTUAL_KEY(u16::from(b'V')), VK_CONTROL);
        d.shows("and pasted", "name", "cut me");
        let at = d.mark();
        desk::type_text(" ");
        d.told("Space is a letter", at, &["name cut me "]);

        let at = d.mark();
        d.order("both one");
        d.told(
            "a text and a click in one turn",
            at,
            &[
                "did both one",
                "name one",
                "clicked Save",
                "focus name false",
                "focus Save true",
            ],
        );

        // An app that changes each letter, and a hand that does not wait.
        d.click("loud");
        d.until("the other field", || d.focused() == "loud");
        d.settle();
        let word = "thequickbrownfoxjumpsoverthelazydog";
        desk::type_text(word);
        d.shows("no letter is lost", "loud", &word.to_uppercase());

        d.click("name");
        d.settle();
        let at = d.mark();
        d.order("disable on");
        d.told("disabled", at, &["did disable on", "focus name false"]);
        desk::type_text("q");
        d.shows("takes nothing", "name", "one");
        d.print();
    });
}

/// A composition under way, in the app's thread.
struct Live {
    service: Service,
    context: ITfContext,
    composition: ITfComposition,
    range: ITfRange,
}

thread_local! {
    /// What the first field shows.
    static NAME: RefCell<Option<Signal<String>>> = const { RefCell::new(None) };
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
}

/// Do the input method's order. From a timer of Windows', so that nothing of
/// the core's is under way.
unsafe extern "system" fn method(_: HWND, _: u32, _: usize, _: u32) {
    let order = {
        let mut order = ORDER.lock().unwrap();
        let ours = |o: &mut String| {
            ["draft", "commit", "cancel", "type", "both"]
                .iter()
                .any(|w| o.starts_with(w))
        };
        order.take_if(ours)
    };
    let Some(order) = order else { return };
    let done = compose(&order);
    say(format!(
        "did {order}{}",
        if done.is_ok() { "" } else { " not" }
    ));
    if let Err(error) = done {
        println!("APP {error}");
    }
}

/// Another program puts `text` into the field and presses "Save". From this
/// thread both happen before XAML tells of the first.
fn both(text: &str) -> windows::core::Result<()> {
    use windows::Win32::UI::Accessibility::*;
    let automation = desk::automation()?;
    // SAFETY: a UI Automation client of a window of this thread.
    unsafe {
        let root = automation.ElementFromHandle(window("Content").expect("the window"))?;
        let find = |id: &str| desk::find(&automation, &root, id);
        let field: IUIAutomationValuePattern = find("name")?
            .GetCurrentPattern(UIA_ValuePatternId)?
            .cast()?;
        let save: IUIAutomationInvokePattern = find("Save")?
            .GetCurrentPattern(UIA_InvokePatternId)?
            .cast()?;
        field.SetValue(&text.into())?;
        save.Invoke()
    }
}

fn compose(order: &str) -> windows::core::Result<()> {
    let (what, with) = order.split_once(' ').unwrap_or((order, ""));
    let text: Vec<u16> = with.encode_utf16().collect();
    if what == "both" {
        return both(with);
    }
    if what == "type" {
        // And the app writes before it hears of it.
        let service = Service::start()?;
        let context = service.context()?;
        let inside = context.clone();
        service.edit_in(
            &context,
            true,
            Box::new(move |cookie| {
                // SAFETY: inside an edit session with leave to write.
                unsafe {
                    let insert: ITfInsertAtSelection = inside.cast()?;
                    insert.InsertTextAtSelection(
                        cookie,
                        INSERT_TEXT_AT_SELECTION_FLAGS(0),
                        &text,
                    )?;
                }
                Ok(())
            }),
        )?;
        NAME.with_borrow(|name| name.expect("the view is there").set("the app's".into()));
        return Ok(());
    }
    if what == "draft" {
        let live = LIVE.with_borrow(|live| {
            live.as_ref()
                .map(|l| (l.context.clone(), l.range.clone(), l.service.client))
        });
        if let Some((context, range, _)) = live {
            let service = Service::start()?;
            return service.edit_in(
                &context,
                true,
                // SAFETY: inside an edit session with leave to write.
                Box::new(move |cookie| unsafe { range.SetText(cookie, 0, &text) }),
            );
        }
        let service = Service::start()?;
        let context = service.context()?;
        let begun = std::rc::Rc::new(RefCell::new(None));
        let (out, inside) = (begun.clone(), context.clone());
        service.edit_in(
            &context,
            true,
            Box::new(move |cookie| {
                // SAFETY: inside an edit session with leave to write.
                unsafe {
                    let insert: ITfInsertAtSelection = inside.cast()?;
                    let range = insert.InsertTextAtSelection(cookie, TF_IAS_QUERYONLY, &[])?;
                    let compositions: ITfContextComposition = inside.cast()?;
                    let sink = compose_text::ended_sink();
                    let composition = compositions.StartComposition(cookie, &range, &sink)?;
                    range.SetText(cookie, 0, &text)?;
                    *out.borrow_mut() = Some((composition, range));
                }
                Ok(())
            }),
        )?;
        let (composition, range) = begun.borrow_mut().take().expect("the session ran");
        LIVE.set(Some(Live {
            service,
            context,
            composition,
            range,
        }));
        return Ok(());
    }
    let Some(live) = LIVE.take() else {
        return Ok(());
    };
    let (context, commit) = (live.context.clone(), what == "commit");
    let (composition, range) = (live.composition, live.range);
    live.service.edit_in(
        &context,
        true,
        Box::new(move |cookie| {
            // SAFETY: as above.
            unsafe {
                if !commit {
                    range.SetText(cookie, 0, &text)?;
                }
                composition.EndComposition(cookie)
            }
        }),
    )
}

pub fn composed() {
    drive(|d| {
        d.click("name");
        d.until("it has the focus", || d.focused() == "name");
        d.settle();
        let start = |text: &str| {
            d.order(&format!("write {text}"));
            d.order("to field");
            d.until("the field has it", || d.focused() == "name");
            // The draft comes before the text.
            d.key(VK_HOME);
            d.settle();
        };

        start("ab");
        let at = d.mark();
        for order in ["draft か", "draft かな", "commit"] {
            d.order(order);
        }
        println!("COMMIT {:?}", d.since(at));
        d.shows("committed", "name", "かなab");
        d.ends("the app has it", at, &["name かなab"]);

        start("ab");
        let at = d.mark();
        for order in ["draft か", "draft かな", "cancel"] {
            d.order(order);
        }
        println!("CANCEL {:?}", d.since(at));
        d.shows("cancelled", "name", "ab");
        d.ends("and the app has the old one", at, &["name ab"]);

        // The app writes over a draft: held. A commit wins, a cancel does not.
        for (end, want) in [("commit", "かab"), ("cancel", "from the app")] {
            start("ab");
            let at = d.mark();
            d.order("draft か");
            d.order("write from the app");
            check("the draft stays", d.text("name") == "かab", d.text("name"));
            d.order(end);
            d.shows(&format!("a write, then {end}"), "name", want);
            println!("WRITE {end} {:?}", d.since(at));
            d.order("write next");
            d.shows("the next write counts", "name", "next");
        }

        // A text service puts a letter in and the app writes in the same turn.
        // For XAML that is a short composition. `kinds_probe text` has the same
        // without one.
        start("ab");
        let at = d.mark();
        d.order("type x");
        d.shows("a write that crosses a letter", "name", "xab");
        d.ends("the letter is told", at, &["name xab"]);
        d.order("write next");
        d.shows("the write after it counts", "name", "next");

        // Keys in the middle of it are not the window's.
        start("ab");
        d.order("draft か");
        let at = d.mark();
        d.key(VK_RETURN);
        d.settle();
        let said = d.since(at);
        let none = !said
            .iter()
            .any(|s| s.starts_with("clicked") || s == "submitted");
        check("Return is the input method's", none, said);
        d.order("commit");

        // Left in the middle: the end is told, once, and before the focus.
        for (order, undo) in [
            ("to button", ""),
            ("hide on", "hide off"),
            ("disable on", "disable off"),
        ] {
            start("ab");
            d.order("draft か");
            let at = d.mark();
            d.order(order);
            d.until("the focus is told", || {
                d.since(at).contains(&"focus name false".into())
            });
            d.settle();
            let said = d.since(at);
            println!("LEFT by {order}: {said:?}");
            let names = |s: &&String| s.starts_with("name");
            let focus = said.iter().position(|s| s == "focus name false");
            let last = said.iter().rposition(|s| s.starts_with("name"));
            check(
                "told at most once",
                said.iter().filter(names).count() <= 1,
                (),
            );
            check("and before the focus", last < focus, ());
            if !undo.is_empty() {
                d.order(undo);
            }
            let shown = d.text("name");
            d.order("commit");
            check(
                "the late end changes nothing",
                d.text("name") == shown,
                &shown,
            );
            d.order("write after");
            d.shows("the app writes again", "name", "after");
        }

        start("ab");
        d.order("draft か");
        d.order("remove on");
        d.order("cancel");
        let at = d.mark();
        d.key(VK_RETURN);
        d.told(
            "removed in the middle: the window goes on",
            at,
            &["clicked OK"],
        );
    });
}

fn drive(cases: fn(&Driver)) {
    let window = Window::new("Content", || {
        // SAFETY: a timer of this thread's.
        unsafe { SetTimer(None, 0, 10, Some(method)) };
        view()
    })
    .size(320.0, 320.0);
    let done = run(App::new().window(window), WinUiBackend::new(), cases);
    check("the app ends well", done.is_ok(), done);
}
