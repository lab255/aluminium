//! `TextInput` in the real content, for `content_probe`: `text` (keys, the
//! app's answers, the order of what is told) and `text-compose` (an input
//! method of our own, in the app's thread: the ends of a composition), and
//! `text-given-back` (the app gives a field its focus back after a click).

use std::cell::RefCell;

use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_A, VK_BACK, VK_F6, VK_HOME, VK_LEFT, VK_RIGHT, VK_X, VK_Z,
};
use windows::Win32::UI::TextServices::{ITfComposition, ITfContext, ITfRange, TF_IAS_QUERYONLY};
use windows::Win32::UI::TextServices::{
    ITfContextComposition, ITfInsertAtSelection, INSERT_TEXT_AT_SELECTION_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, SetTimer, WM_COMMAND};

use super::*;
use crate::compose_text::{self, Service};

/// What the driver wants of the app, one at a time.
pub(super) static ORDER: Mutex<Option<String>> = Mutex::new(None);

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
                        name.set(match text == "over" {
                            true => "the app's".into(),
                            false => text,
                        });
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
                .on_input(move |text| {
                    say(format!("loud {text}"));
                    if text == "write" {
                        name.set("the app's".into());
                    }
                    loud.set(text.to_uppercase())
                })
                .test_id("loud"),
        )
        .child(button_with(&button))
        .child(super::button("Read").on_click(move || say(format!("read {}", name.get()))))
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

    pub(super) fn shows(&self, what: &str, id: &str, want: &str) {
        let mut now = String::new();
        let good = wait(|| {
            now = self.text(id);
            now == want
        });
        self.settle();
        now = self.text(id);
        check(what, good && now == want, now);
    }

    /// The app says exactly `lines` after `at`, apart from the focus: WinUI
    /// gives it to a button that another program presses.
    pub(super) fn does(&self, what: &str, at: usize, lines: &[&str]) {
        let heard = || {
            let mut said = self.since(at);
            said.retain(|line| !line.starts_with("focus") && !line.starts_with("did"));
            said
        };
        // A key can take longer to the app than the quiet of `settle`.
        wait(|| heard().len() >= lines.len());
        self.settle();
        check(what, heard() == lines, heard());
    }

    /// Give an order and wait until it was taken.
    pub(super) fn order(&self, order: &str) {
        *ORDER.lock().unwrap() = Some(order.into());
        let taken = wait(|| ORDER.lock().unwrap().is_none());
        assert!(taken, "{order} was not taken");
        self.settle();
    }
}

pub fn text() {
    drive(false, |d| {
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
        // The field has one line, and XAML may cut a text that has more.
        let at = d.mark();
        d.order("write one\ntwo");
        println!("CUT {:?}", d.text("name"));
        d.does("what XAML makes of a write is no edit", at, &[]);
        d.order("remove on");
        d.order("write three\nfour");
        d.order("remove off");
        println!("CUT {:?}", d.text("name"));
        d.does("nor of the text it is made with", at, &[]);
        d.click("name");
        d.until("the new one has the focus", || d.focused() == "name");
        d.order("write other");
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

        // The app writes into a field whose edit it has not heard of yet.
        let at = d.mark();
        d.order("turn loud:write|name:w");
        d.does("a write that crosses", at, &["loud write", "name w"]);
        d.shows("the edit stays", "name", "w");

        // More than one edit before the app hears of any.
        for (order, lines) in [
            ("turn name:x|name:", &["name x", "name "] as &[&str]),
            ("turn name:x|name:xy", &["name x", "name xy"]),
            ("turn loud:b|name:a|Read", &["loud b", "name a", "read a"]),
        ] {
            let at = d.mark();
            d.order(order);
            d.does(order, at, lines);
        }
        d.shows("the last one stays", "name", "a");
        d.order("write ");
        d.click("name");
        d.settle();

        // Half an emoji is there when the app writes.
        let [high, low] = [0xd83d, 0xde00];
        let at = d.mark();
        desk::type_unit(high);
        d.order("write app");
        d.does("half a character is not told", at, &[]);
        desk::type_unit(low);
        d.does("the whole one is", at, &["name 😀"]);
        d.shows("and is there", "name", "😀");
        d.order("write next");
        d.shows("the write after it counts", "name", "next");
        d.key_with(VK_A, VK_CONTROL);
        d.key(VK_BACK);
        d.settle();
        let at = d.mark();
        desk::type_unit(high);
        d.order("write app");
        d.key(VK_BACK);
        d.shows("the half goes again: the app's text", "name", "app");
        d.does("and nothing is told", at, &[]);

        // Both ends of what is selected stay when the app writes.
        d.order("write abcdef");
        d.key(VK_HOME);
        d.key(VK_RIGHT);
        for _ in 0..3 {
            d.key_with(VK_RIGHT, VK_SHIFT);
        }
        d.settle();
        d.order("write uvwxyz");
        let at = d.mark();
        desk::type_text("1");
        d.does("typed over what is selected", at, &["name u1yz"]);

        // Another program keeps the field's value, and the field goes.
        d.order("turn keep");
        d.order("remove on");
        let at = d.mark();
        d.order("turn kept");
        d.does("the value of a field that is gone", at, &["kept refused"]);
        d.order("remove off");
        d.click("name");
        d.settle();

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
        let all = format!("B{}", word.to_uppercase());
        d.shows("no letter is lost", "loud", &all);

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
    /// The value of the first field, as another program keeps it.
    static KEPT: RefCell<Option<IUIAutomationValuePattern>> = const { RefCell::new(None) };
    /// What the first field shows.
    pub(super) static NAME: RefCell<Option<Signal<String>>> = const { RefCell::new(None) };
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
}

/// Do the input method's order. From a timer of Windows', so that nothing of
/// the core's is under way.
pub(super) unsafe extern "system" fn method(_: HWND, _: u32, _: usize, _: u32) {
    let order = {
        let mut order = ORDER.lock().unwrap();
        let ours = |o: &mut String| {
            ["draft", "over", "commit", "cancel", "type", "both", "turn"]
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

/// What another program does in one turn: `name:text` puts a text into a field,
/// another name is a button.
fn turn(all: &str) -> windows::core::Result<()> {
    for what in all.split('|') {
        let automation = desk::automation()?;
        // SAFETY: a UI Automation client of a window of this thread.
        unsafe {
            let root = automation.ElementFromHandle(window("Content").expect("the window"))?;
            let value = |id: &str| {
                desk::find(&automation, &root, id)?
                    .GetCurrentPattern(UIA_ValuePatternId)?
                    .cast::<IUIAutomationValuePattern>()
            };
            match what.split_once(':') {
                Some((id, text)) => value(id)?.SetValue(&text.into())?,
                None if what == "undo" => {
                    // The first item of the only menu.
                    let content = window("Content").expect("the window");
                    SendMessageW(content, WM_COMMAND, Some(WPARAM(0x100)), None);
                }
                None if what == "keep" => KEPT.set(Some(value("name")?)),
                None if what == "kept" => {
                    let kept = KEPT.take().expect("it was kept");
                    let done = (kept.SetValue(&"late".into()), kept.CurrentValue());
                    println!("KEPT {done:?}");
                    // UI Automation may have an empty text for one that is gone.
                    let refused = done.0.is_err() && done.1.unwrap_or_default().is_empty();
                    say(if refused {
                        "kept refused"
                    } else {
                        "kept works"
                    });
                }
                None => desk::find(&automation, &root, what)?
                    .GetCurrentPattern(UIA_InvokePatternId)?
                    .cast::<IUIAutomationInvokePattern>()?
                    .Invoke()?,
            }
        }
    }
    Ok(())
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

pub(super) fn compose(order: &str) -> windows::core::Result<()> {
    let (what, with) = order.split_once(' ').unwrap_or((order, ""));
    let text: Vec<u16> = match what {
        "cancel" | "commit" => Vec::new(),
        _ => with.encode_utf16().collect(),
    };
    if what == "turn" {
        return turn(with);
    }
    if what == "both" {
        return both(with);
    }
    if what == "over" {
        // The app's answer to the first is a write that crosses the draft.
        // From the field itself, which so keeps the focus.
        turn("name:over")?;
        return compose(&format!("draft {with}"));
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
    )?;
    // And what comes after it in the same turn.
    match with.is_empty() {
        true => Ok(()),
        false => turn(with),
    }
}

pub fn composed() {
    drive(true, |d| {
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

        // The same with a write that crosses the first draft: the app had not
        // heard of any as it wrote.
        for (end, want) in [("commit", "かover"), ("cancel", "the app's")] {
            start("ab");
            let at = d.mark();
            d.order("over か");
            d.does("it wrote", at, &["name over", "name かover"]);
            check(
                "the draft stays",
                d.text("name") == "かover",
                d.text("name"),
            );
            d.order(end);
            d.shows(&format!("a write that crosses, then {end}"), "name", want);
            println!("CROSSES {end} {:?}", d.since(at));
            d.order("write next");
            d.shows("the next write counts", "name", "next");
        }

        // A button right after the end: the end comes first.
        for (end, want) in [("commit", "read かab"), ("cancel", "read from the app")] {
            start("ab");
            d.order("draft か");
            d.order("write from the app");
            let at = d.mark();
            d.order(&format!("{end} Read"));
            let said = d.since(at);
            let read = said.iter().find(|s| s.starts_with("read"));
            let good = read.is_some_and(|read| read == want);
            check(&format!("a press after the {end}"), good, said);
        }
        // An edit right after it is one of its own.
        start("ab");
        d.order("draft か");
        let at = d.mark();
        d.order("commit name:z");
        d.does("an edit after a commit", at, &["name かab", "name z"]);
        // Also one back to the text from before, which is no cancellation.
        for write in [false, true] {
            start("ab");
            d.order("draft か");
            if write {
                d.order("write from the app");
            }
            let at = d.mark();
            d.order("commit name:ab");
            let what = format!("back after a commit, a write held: {write}");
            d.does(&what, at, &["name かab", "name ab"]);
            d.shows("and the edit stays", "name", "ab");
        }
        // By the Edit menu.
        start("ab");
        d.order("draft か");
        let at = d.mark();
        d.order("commit undo");
        println!("UNDONE {:?} {:?}", d.text("name"), d.since(at));
        d.shows("undo after a commit", "name", "ab");
        d.does("and the commit is told", at, &["name かab", "name ab"]);
        start("ab");
        d.order("draft か");
        let at = d.mark();
        d.order("cancel name:z");
        d.does("an edit after a cancel", at, &["name ab", "name z"]);

        // An input method that empties its draft before the end.
        for (end, lines, want) in [
            ("cancel", &[] as &[&str], "from the app"),
            ("cancel name:z", &["name ab", "name z"], "z"),
        ] {
            start("ab");
            d.order("draft か");
            d.order("draft ");
            if lines.is_empty() {
                d.order("write from the app");
            }
            let at = d.mark();
            d.order(end);
            d.shows(&format!("emptied, then {end}"), "name", want);
            println!("EMPTIED {:?}", d.since(at));
            if !lines.is_empty() {
                d.does("and the edit after it", at, lines);
            }
        }

        // A draft takes the place of what is selected; cancelled, it is gone
        // with it, and the app's text counts.
        start("abc");
        d.key(VK_RIGHT);
        d.key_with(VK_RIGHT, VK_SHIFT);
        d.settle();
        d.order("draft か");
        check("over the b", d.text("name") == "aかc", d.text("name"));
        d.order("write from the app");
        d.order("cancel");
        d.shows("the app's text after it", "name", "from the app");

        // F6 goes to the toolbar, but not in the middle.
        start("ab");
        d.order("draft か");
        for modifier in [None, Some(VK_SHIFT)] {
            let at = d.mark();
            desk::key_with(VK_F6, modifier);
            d.does("F6 in the middle", at, &[]);
            check(
                "the field keeps the focus",
                d.focused() == "name",
                d.focused(),
            );
        }
        let at = d.mark();
        d.order("draft かな");
        d.does("the draft goes on", at, &["name かなab"]);
        d.order("commit");
        let at = d.mark();
        d.key(VK_F6);
        d.ends("F6 after it", at, &["focus name false"]);
        d.key(VK_F6);
        d.until("and back", || d.focused() == "name");

        // A text service puts a letter in, for XAML a short composition, and
        // the app writes in the same turn. The app hears of the letter first,
        // so its write counts.
        start("ab");
        let at = d.mark();
        d.order("type x");
        d.shows("a write after a letter", "name", "the app's");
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
            check("told once", said.iter().filter(names).count() == 1, ());
            check("and before the focus", last.is_some() && last < focus, ());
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

fn drive(menu: bool, cases: fn(&Driver)) {
    let window = Window::new("Content", || {
        // SAFETY: a timer of this thread's.
        unsafe { SetTimer(None, 0, 10, Some(method)) };
        view()
    })
    .toolbar(|| Toolbar::new().item(ToolbarItem::button("Bar").on_action(|| say("bar"))))
    .size(320.0, 420.0);
    let app = App::new().window(window);
    let app = match menu {
        true => app.menu_bar(|| {
            let undo = MenuItem::role(MenuRole::Undo);
            MenuBar::new().menu(Menu::new("Edit").item(undo))
        }),
        false => app,
    };
    let done = run(app, WinUiBackend::new(), cases);
    check("the app ends well", done.is_ok(), done);
}

/// Three fields with the same text, and for each a button that gives it the focus back.
fn given_view() -> View {
    fn told(name: &'static str) -> impl Fn(String) {
        move |text| {
            say(match text.as_str() {
                "a y text" => format!("{name} has it in place"),
                other => format!("{name} has {} letters", other.chars().count()),
            })
        }
    }
    fn focus(name: &'static str) -> impl Fn(bool) {
        move |on| say(format!("focus {name} {on}"))
    }
    let of = || (FocusHandle::new(), signal(String::from("a kept text")));
    let ((line, a), (secret, b), (area, c)) = (of(), of(), of());
    let bold = |name: &'static str, handle: &FocusHandle| {
        let handle = handle.clone();
        Button::new(name)
            .test_id(name)
            .on_click(move || handle.focus())
    };
    let column = Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(
            TextInput::new()
                .text(move || a.get())
                .on_input(move |text| {
                    told("line")(text.clone());
                    a.set(text);
                })
                .on_focus(focus("line"))
                .focus_handle(&line)
                .test_id("line"),
        )
        .child(bold("for line", &line))
        .child(
            SecureInput::new()
                .text(move || b.get())
                .on_input(move |text| {
                    told("secret")(text.clone());
                    b.set(text);
                })
                .on_focus(focus("secret"))
                .focus_handle(&secret)
                .test_id("secret"),
        )
        .child(bold("for secret", &secret))
        .child(
            TextArea::new()
                .text(move || c.get())
                .on_input(move |text| {
                    told("area")(text.clone());
                    c.set(text);
                })
                .on_focus(focus("area"))
                .focus_handle(&area)
                .height(60.0)
                .test_id("area"),
        )
        .child(bold("for area", &area));
    let style = match GIVEN_DRAWN.load(Ordering::SeqCst) {
        true => ControlStyle::Themed,
        false => ControlStyle::Native,
    };
    ThemeScope::control_style(style, column).into()
}

static GIVEN_DRAWN: AtomicBool = AtomicBool::new(false);

/// A word is selected by keys, a button clicked that gives the field the focus
/// back: what is typed then takes the word's place, and no more.
pub fn given_back() {
    for drawn in [false, true] {
        println!("DRAWN {drawn}");
        GIVEN_DRAWN.store(drawn, Ordering::SeqCst);
        let window = Window::new("Content", given_view).size(360.0, 420.0);
        let done = run(
            App::new().window(window),
            WinUiBackend::new().keep_runtime(),
            |d| {
                for name in ["line", "secret", "area"] {
                    d.click(name);
                    d.until("it has the focus", || d.focused() == name);
                    d.key(VK_HOME);
                    (0..2).for_each(|_| d.key(VK_RIGHT));
                    (0..4).for_each(|_| d.key_with(VK_RIGHT, VK_SHIFT));
                    d.settle();
                    let at = d.mark();
                    d.click(&format!("for {name}"));
                    let (went, came) =
                        (format!("focus {name} false"), format!("focus {name} true"));
                    d.ends("the focus went and came back", at, &[&went, &came]);
                    let at = d.mark();
                    desk::type_text("y");
                    let whole = format!("{name} has it in place");
                    d.told("the letter takes the word's place", at, &[&whole]);
                }
            },
        );
        check("the app ends well", done.is_ok(), done);
    }
    let ended = Runtime::end();
    check("WinUI ends", ended.is_ok(), ended);
}
