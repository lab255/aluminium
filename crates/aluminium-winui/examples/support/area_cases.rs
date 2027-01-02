//! `TextArea` in the real content, for `content_probe`: `area-text` (typing,
//! the ends of lines, pasting, the caret), `area-keys`, `area-tab`,
//! `area-tab-dialog`, `-sheet`, `-popover` and `-above` (Tab in what is over the
//! window), `area-writes` (an input method, writes of the app, a long text),
//! `area-dialog`, `area-kept`, `area-scroll` and `area-looks`.

use aluminium::protocol::{ScrollBars, TextTabKey};
use aluminium_core::components::shell::{AlertAction, Dialog};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_A, VK_DOWN, VK_END, VK_HOME, VK_MENU, VK_RIGHT, VK_V, VK_Z,
};
use windows::Win32::UI::WindowsAndMessaging::SetTimer;

use super::text_cases::{method, NAME, ORDER};
use super::*;

/// Where Tab is to come, and where with Shift: the driver has a thread of its own.
static WAYS: Mutex<[&[&str]; 2]> = Mutex::new([&[], &[]]);

/// `text` for the log: with its ends of lines, and a long one by its length.
fn logged(text: &str) -> String {
    let units = text.encode_utf16().count();
    match units > 200 {
        true => format!("<{units}>"),
        false => format!("{text:?}"),
    }
}

/// Lines of a hundred units each, with their ends.
fn long(units: usize) -> String {
    let line = format!("{}\n", "word ".repeat(20).trim_end());
    line.repeat(units / line.len())
}

fn ask() {
    let no = AlertButton::new("No").role(ButtonRole::Cancel);
    show_alert(AlertOptions::new("Sure?").button(no), |_| say("answered"));
    say("asked");
}

fn view() -> View {
    let note = signal(String::new());
    NAME.set(Some(note));
    let (gone, off, there) = (signal(false), signal(false), signal(true));
    let (types, shortcuts) = (signal(false), signal(true));
    let bars = signal(ScrollBars::Auto);
    let field = FocusHandle::new();
    let to_field = field.clone();
    interval(10, move || {
        let Some(order) = ORDER.lock().unwrap().take() else {
            return;
        };
        let (what, with) = order.split_once(' ').unwrap_or((&order, ""));
        let on = with == "on";
        match what {
            "write" => note.set(with.into()),
            "long" => note.set(long(with.parse().unwrap())),
            "hide" => gone.set(on),
            "disable" => off.set(on),
            "remove" => there.set(!on),
            "tabs" => types.set(on),
            "shortcuts" => shortcuts.set(on),
            "bars" => bars.set(match with {
                "classic" => ScrollBars::Classic,
                "overlay" => ScrollBars::Overlay,
                _ => ScrollBars::Auto,
            }),
            "to" => to_field.focus(),
            "ask" => ask(),
            _ => {
                *ORDER.lock().unwrap() = Some(order);
                return;
            }
        }
        say(format!("did {}", logged(&order)));
    })
    .detach();
    let area = move || {
        TextArea::new()
            .text(move || note.get())
            .on_input(move |text| {
                say(format!("note {}", logged(&text)));
                note.set(text);
            })
            .on_focus(|on| say(format!("focus note {on}")))
            .hidden(move || gone.get())
            .enabled(move || !off.get())
            .tab_key(move || match types.get() {
                true => TextTabKey::InsertsTab,
                false => TextTabKey::MovesFocus,
            })
            .scroll_bars(move || bars.get())
            .focus_handle(&field)
            .width(240.0)
            .height(96.0)
            .test_id("note")
    };
    let shortcut = move |name: &'static str, key| {
        plain(name)
            .shortcut(Shortcut::new(key, Modifiers::CONTROL))
            .enabled(move || shortcuts.get())
    };
    let rows = Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(
            TextInput::new()
                .control_style(ControlStyle::Native)
                .on_focus(|on| say(format!("focus before {on}")))
                .test_id("before"),
        )
        .child(list_keyed(
            move || match there.get() {
                true => vec![()],
                false => vec![],
            },
            |_| 0,
            move |_, _| area().into(),
        ))
        .child(plain("Save"))
        .child(shortcut("Send", Key::Enter))
        .child(shortcut("Next", Key::Tab))
        .child(super::button("Ask").on_click(ask))
        .child(plain("OK").role(ButtonRole::Default))
        .child(plain("Cancel").role(ButtonRole::Cancel))
        .child(Text::new("The end").height(300.0));
    Scroll::new(rows).grow().test_id("around").into()
}

fn drive(cases: fn(&Driver)) {
    let window = Window::new("Content", || {
        // SAFETY: a timer of this thread's.
        unsafe { SetTimer(None, 0, 10, Some(method)) };
        view()
    })
    .size(320.0, 480.0);
    let done = run(App::new().window(window), WinUiBackend::new(), cases);
    check("the app ends well", done.is_ok(), done);
}

fn begin(d: &Driver) {
    d.click("note");
    d.until("a click gives it the focus", || d.focused() == "note");
    d.settle();
}

/// The key with Control and Shift.
fn with_both(key: VIRTUAL_KEY) {
    desk::key_half(VK_SHIFT, false);
    desk::key_with(key, Some(VK_CONTROL));
    desk::key_half(VK_SHIFT, true);
}

/// `text` as the app should have it: U+2029 ends a line, as Return does, and
/// U+2028 is itself.
fn as_app(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace(['\r', '\u{2029}'], "\n")
        .replace('\u{b}', "\u{2028}")
}

impl Driver {
    /// What the area shows, with the ends of lines that the app has.
    fn note(&self) -> String {
        as_app(&self.text("note"))
    }

    fn reads(&self, what: &str, want: &str) {
        let good = wait(|| self.note() == want);
        self.settle();
        let now = self.note();
        check(what, good && now == want, logged(&now));
    }

    /// The app hears of exactly these texts after `at`, and of nothing else but
    /// the focus.
    fn is_told(&self, what: &str, at: usize, texts: &[&str]) {
        let lines: Vec<String> = texts
            .iter()
            .map(|t| format!("note {}", logged(t)))
            .collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        self.does(what, at, &lines);
    }

    /// The text before the caret, or before what is selected, and what is.
    fn caret(&self) -> (String, String) {
        // SAFETY: a UI Automation client.
        unsafe {
            let text: IUIAutomationTextPattern = self
                .element("note")
                .GetCurrentPattern(UIA_TextPatternId)
                .and_then(|p| p.cast())
                .unwrap();
            let chosen = text
                .GetSelection()
                .and_then(|all| all.GetElement(0))
                .unwrap();
            let before = text.DocumentRange().unwrap();
            let (start, end) = (TextPatternRangeEndpoint_Start, TextPatternRangeEndpoint_End);
            before.MoveEndpointByRange(end, &chosen, start).unwrap();
            let read = |range: &IUIAutomationTextRange| {
                as_app(&range.GetText(-1).unwrap_or_default().to_string())
            };
            (read(&before), read(&chosen))
        }
    }

    /// How another program scrolls the area, or what is around it.
    fn scrolling(&self, id: &str) -> Option<IUIAutomationScrollPattern> {
        // SAFETY: a UI Automation client.
        unsafe {
            let walker = self.automation.RawViewWalker().ok()?;
            let mut all = vec![self.element(id)];
            while let Some(element) = all.pop() {
                let found = element
                    .GetCurrentPattern(UIA_ScrollPatternId)
                    .and_then(|p| p.cast());
                if let Ok(found) = found {
                    return Some(found);
                }
                let mut next = walker.GetFirstChildElement(&element);
                while let Ok(child) = next {
                    next = walker.GetNextSiblingElement(&child);
                    all.push(child);
                }
            }
        }
        None
    }

    /// How far down it is, in hundredths.
    fn down(&self, id: &str) -> f64 {
        let view = self.scrolling(id);
        // SAFETY: a plain read.
        let at = view.map(|view| unsafe { view.CurrentVerticalScrollPercent() });
        at.and_then(Result::ok).unwrap_or(f64::NAN)
    }

    /// The area and all that is in it, for the log.
    fn raw(&self) {
        // SAFETY: a UI Automation client.
        unsafe {
            let walker = self.automation.RawViewWalker().unwrap();
            let mut all = vec![(self.element("note"), 0)];
            while let Some((element, depth)) = all.pop() {
                let scrolls = element.GetCurrentPattern(UIA_ScrollPatternId).is_ok();
                let line = desk::line_of(&element);
                println!("RAW {}{line} scrolls={scrolls}", "  ".repeat(depth));
                let mut next = walker.GetFirstChildElement(&element);
                while let Ok(child) = next {
                    next = walker.GetNextSiblingElement(&child);
                    all.push((child, depth + 1));
                }
            }
        }
    }
}

pub fn text() {
    drive(|d| {
        begin(d);
        let at = d.mark();
        desk::type_text("a");
        d.key(VK_RETURN);
        desk::type_text("b");
        d.is_told("two lines", at, &["a", "a\n", "a\nb"]);
        println!("FIELD {:?}", d.text("note"));
        d.reads("it shows them", "a\nb");
        // The app's answer is the text itself: the caret stays.
        let at = d.mark();
        d.key(VK_HOME);
        desk::type_text("x");
        d.settle();
        desk::type_text("y");
        d.is_told("at the start of a line", at, &["a\nxb", "a\nxyb"]);

        let at = d.mark();
        d.order("write one\ntwo\n");
        d.reads("a write", "one\ntwo\n");
        d.does("is not told back", at, &[]);
        d.order("write w1\r\nw2\rw3");
        d.reads("each end of a line is one", "w1\nw2\nw3");
        d.key_with(VK_END, VK_CONTROL);
        let at = d.mark();
        desk::type_text("!");
        d.is_told("and so it is told", at, &["w1\nw2\nw3!"]);

        // The caret counts in what the app has, also after an emoji, which is
        // two units.
        d.order("write 😀\nabc");
        d.key_with(VK_HOME, VK_CONTROL);
        d.key(VK_DOWN);
        d.key(VK_RIGHT);
        d.settle();
        wait(|| d.caret().0 == "😀\na");
        check("the caret", d.caret().0 == "😀\na", d.caret());
        d.order("write 😁\nxyz\n1");
        check("it stays", d.caret().0 == "😁\nx", d.caret());
        d.key_with(VK_RIGHT, VK_SHIFT);
        d.key_with(VK_RIGHT, VK_SHIFT);
        d.key_with(VK_RIGHT, VK_SHIFT);
        d.settle();
        wait(|| d.caret().1 == "yz\n");
        let chosen = d.caret();
        check("the end of a line is one unit", chosen.1 == "yz\n", &chosen);
        d.order("write 😂\nuvw\n2");
        let chosen = d.caret();
        let good = (&*chosen.0, &*chosen.1) == ("😂\nu", "vw\n");
        check("what is selected stays", good, &chosen);
        let at = d.mark();
        desk::type_text("-");
        d.is_told(
            "a letter takes its place, but for the line's end",
            at,
            &["😂\nu-\n2"],
        );

        for (what, from) in [
            ("each end", "1\r\n2\r3\n4"),
            ("other ends", "5\u{2028}6\u{2029}7"),
        ] {
            desk::set_clipboard(from).expect("the clipboard");
            d.key_with(VK_A, VK_CONTROL);
            let at = d.mark();
            d.key_with(VK_V, VK_CONTROL);
            d.settle();
            let want = as_app(from);
            println!("PASTED {:?} {:?}", d.text("note"), d.since(at));
            d.is_told(&format!("pasted, {what}"), at, &[&want]);
            check("the caret is after it", d.caret().0 == want, d.caret());
            let at = d.mark();
            desk::type_text("8");
            d.is_told("a letter after it", at, &[&format!("{want}8")]);
        }
        let at = d.mark();
        d.order("turn note:p\r\nq\nr");
        d.is_told("from another program", at, &["p\nq\nr"]);
        let has = d.text("note");
        check("with one unit for each end", has == "p\rq\rr", has);

        // What XAML has with other characters is no edit.
        let at = d.mark();
        d.order("write 5\u{2028}6\u{2029}7");
        d.reads("written, other ends", "5\u{2028}6\n7");
        d.order("write a\u{b}b\u{85}c\u{c}d\te");
        println!("FIELD {:?}", d.text("note"));
        d.does("neither is told back", at, &[]);
        d.key_with(VK_END, VK_CONTROL);
        let at = d.mark();
        desk::type_text("f");
        d.settle();
        println!("FIELD {:?}", d.since(at));

        d.order("write ");
        let at = d.mark();
        desk::type_text("a");
        d.key(VK_RETURN);
        d.settle();
        d.key_with(VK_Z, VK_CONTROL);
        d.settle();
        d.is_told("undone, and told", at, &["a", "a\n", ""]);
    });
}

pub fn keys() {
    drive(|d| {
        begin(d);
        let at = d.mark();
        d.key(VK_RETURN);
        d.is_told("Return is a line, no button", at, &["\n"]);
        let at = d.mark();
        d.key_with(VK_RETURN, VK_SHIFT);
        d.is_told("Shift+Return too", at, &["\n\n"]);
        let at = d.mark();
        desk::type_text("a");
        d.key_with(VK_RETURN, VK_CONTROL);
        let lines = ["note \"\\n\\na\"", "clicked Send"];
        d.does("Control+Return is the shortcut's", at, &lines);
        d.reads("and types nothing", "\n\na");
        let at = d.mark();
        d.key(VK_ESCAPE);
        d.does("Escape is the cancel button's", at, &["clicked Cancel"]);
        d.order("write 1\n2\n3");
        d.key_with(VK_HOME, VK_CONTROL);
        d.key(VK_DOWN);
        d.key(VK_DOWN);
        d.settle();
        wait(|| d.caret().0 == "1\n2\n");
        check("the arrows go by lines", d.caret().0 == "1\n2\n", d.caret());

        d.order("shortcuts off");
        let at = d.mark();
        d.key_with(VK_RETURN, VK_CONTROL);
        d.is_told("with no shortcut it is a line", at, &["1\n2\n\n3"]);
        let at = d.mark();
        d.key_with(VK_RETURN, VK_MENU);
        d.is_told("Alt+Return too", at, &["1\n2\n\n\n3"]);
        let at = d.mark();
        with_both(VK_RETURN);
        d.is_told("Control+Shift+Return too", at, &["1\n2\n\n\n\n3"]);
    });
}

pub fn tab() {
    drive(|d| {
        begin(d);
        let is = |what: &str, id: &str| {
            d.until(what, || d.focused() == id);
            d.settle();
        };
        let at = d.mark();
        desk::type_text("a");
        d.key(VK_TAB);
        let lines = ["note \"a\"", "focus note false", "focus Save true"];
        d.told("Tab leaves", at, &lines);
        is("on to the next", "Save");
        d.key_with(VK_TAB, VK_SHIFT);
        is("Shift+Tab comes back", "note");
        d.key_with(VK_TAB, VK_SHIFT);
        is("and leaves to the one before", "before");
        d.key(VK_TAB);
        is("Tab comes", "note");
        let at = d.mark();
        d.key_with(VK_TAB, VK_CONTROL);
        d.told("a shortcut has Control+Tab first", at, &["clicked Next"]);
        d.order("shortcuts off");
        let at = d.mark();
        d.key_with(VK_TAB, VK_CONTROL);
        is("else it leaves", "Save");
        d.does("and nothing is pressed", at, &[]);
        d.key_with(VK_TAB, VK_SHIFT);
        is("back", "note");
        with_both(VK_TAB);
        is("Control+Shift+Tab leaves too", "before");
        d.key(VK_TAB);
        is("back again", "note");
        d.reads("nothing of it was typed", "a");

        // It changes while the area shows, and has the focus.
        d.order("shortcuts on");
        d.order("tabs on");
        d.key(VK_END);
        let at = d.mark();
        d.key(VK_TAB);
        desk::type_text("b");
        d.is_told("Tab is a letter", at, &["a\t", "a\tb"]);
        is("and it stays", "note");
        d.key_with(VK_Z, VK_CONTROL);
        d.settle();
        wait(|| d.note() == "a\t");
        check("the letter can be undone", d.note() == "a\t", d.note());
        d.key_with(VK_Z, VK_CONTROL);
        d.settle();
        wait(|| d.note() == "a");
        check("and the tab", d.note() == "a", d.note());
        d.order("write xyz");
        d.key_with(VK_A, VK_CONTROL);
        let at = d.mark();
        d.key(VK_TAB);
        d.is_told("over what is selected", at, &["\t"]);
        check("the caret is after it", d.caret().0 == "\t", d.caret());
        let at = d.mark();
        d.key_with(VK_Z, VK_CONTROL);
        d.is_told("which can be undone", at, &["xyz"]);
        let at = d.mark();
        d.key_with(VK_TAB, VK_SHIFT);
        d.does("Shift+Tab changes nothing", at, &[]);
        is("and stays", "note");
        let at = d.mark();
        d.key_with(VK_TAB, VK_CONTROL);
        is("Control+Tab leaves", "Save");
        d.does("before any shortcut", at, &[]);
        d.key_with(VK_TAB, VK_SHIFT);
        is("back", "note");
        with_both(VK_TAB);
        is("Control+Shift+Tab leaves", "before");

        // An input method has it first.
        d.key(VK_TAB);
        is("in again", "note");
        d.order("write ab");
        d.order("draft か");
        let at = d.mark();
        d.key(VK_TAB);
        d.settle();
        println!("TAB IN A DRAFT {:?} {:?}", d.since(at), d.note());
        let said = d.since(at);
        let none = !said
            .iter()
            .any(|s| s.starts_with("clicked") || s.contains("\\t"));
        check("no tab is typed, and no shortcut has it", none, &said);
        let first = said.first().is_some_and(|s| s.starts_with("note"));
        let then = said.get(1).is_some_and(|s| s == "focus note false");
        check("the draft ends before the focus goes", first && then, &said);
        d.order("commit");

        begin(d);
        d.order("disable on");
        d.click("before");
        is("the field before a disabled one", "before");
        d.key(VK_TAB);
        is("Tab passes it", "Save");
        d.key_with(VK_TAB, VK_SHIFT);
        is("and backwards", "before");
    });
}

pub fn writes() {
    drive(|d| {
        begin(d);
        let start = |text: &str| {
            d.order(&format!("write {text}"));
            d.order("to");
            d.until("it has the focus", || d.focused() == "note");
            d.key_with(VK_HOME, VK_CONTROL);
            d.settle();
        };
        start("a\nb");
        let at = d.mark();
        for order in ["draft か", "draft かな", "commit"] {
            d.order(order);
        }
        d.reads("committed", "かなa\nb");
        println!("COMMIT {:?}", d.since(at));
        d.ends("the app has it", at, &["note \"かなa\\nb\""]);
        start("a\nb");
        let at = d.mark();
        for order in ["draft か", "cancel"] {
            d.order(order);
        }
        d.reads("cancelled", "a\nb");
        d.ends("the app has the old one", at, &["note \"a\\nb\""]);
        // On the second line, over what is selected and an end of a line.
        start("a\nb\nc");
        d.key(VK_DOWN);
        d.key_with(VK_RIGHT, VK_SHIFT);
        d.key_with(VK_RIGHT, VK_SHIFT);
        d.settle();
        d.order("draft か");
        d.reads("in the place of a line, but for its end", "a\nか\nc");
        d.order("write from\nthe app");
        d.reads("the draft stays", "a\nか\nc");
        d.order("cancel");
        d.reads("the app's text after it", "from\nthe app");

        // Writes over a draft are held: a commit wins, a cancel does not.
        for (end, want) in [("commit", "かa\nb"), ("cancel", "second\n2")] {
            start("a\nb");
            d.order("draft か");
            d.order("write first\n1");
            d.order("write second\n2");
            d.reads("the draft stays", "かa\nb");
            d.order(end);
            d.reads(&format!("two writes, then {end}"), want);
            d.order("write next\n");
            d.reads("the next write counts", "next\n");
        }
        // The input method has Return.
        for modifier in [None, Some(VK_CONTROL)] {
            start("a");
            d.order("draft か");
            let at = d.mark();
            desk::key_with(VK_RETURN, modifier);
            d.settle();
            let said = d.since(at);
            let none = !said.iter().any(|s| s.starts_with("clicked"));
            check("Return in a draft is no button's", none, said);
            d.order("commit");
        }
        // A write that crosses an edit of another program.
        let at = d.mark();
        d.order("turn note:x\r\n1|note:y\n2");
        d.is_told("two edits in one turn", at, &["x\n1", "y\n2"]);

        // A long one, with no limit of ours: only measured.
        let all = long(200_000);
        let from = Instant::now();
        d.order("long 200000");
        println!(
            "MEASURED {} units, written and settled: {:?}",
            all.len(),
            from.elapsed()
        );
        d.reads("a long text", &all);
        d.key_with(VK_END, VK_CONTROL);
        d.settle();
        check(
            "the caret is at its end",
            d.caret().0 == all,
            logged(&d.caret().0),
        );
        let at = d.mark();
        let from = Instant::now();
        desk::type_text("0123456789");
        d.reads("ten letters more", &format!("{all}0123456789"));
        println!("MEASURED ten letters, 15 ms apart: {:?}", from.elapsed());
        d.settle();
        println!("SAID {:?}", d.since(at));
        d.key_with(VK_HOME, VK_CONTROL);
        let from = Instant::now();
        desk::type_text("x");
        d.reads("and one at the start", &format!("x{all}0123456789"));
        println!("MEASURED one letter: {:?}", from.elapsed());
        d.settle();
        wait(|| d.caret().0 == "x");
        check("the caret", d.caret().0 == "x", logged(&d.caret().0));
    });
}

/// A text area, and a surface that takes the focus.
fn two_stops() -> Column {
    let text = signal(String::new());
    let pad = Surface::new().width(80.0).height(30.0).focusable(true);
    let pad = pad.on_click(|| say("pressed"));
    Column::new()
        .width(300.0)
        .child(TextArea::new().bind(text).height(80.0).test_id("note"))
        .child(pad.test_id("pad"))
}

/// With what `over` shows over it.
fn behind(over: impl FnOnce()) -> View {
    over();
    Column::new()
        .child(plain("behind"))
        .child(plain("other"))
        .into()
}

/// Tab, pressed in "note", comes to each of `on`, and with Shift to each of
/// `back`. What has no identifier of ours is "".
fn goes(window: fn() -> View, on: &'static [&str], back: &'static [&str]) {
    *WAYS.lock().unwrap() = [on, back];
    let window = Window::new("Content", window).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        d.settle();
        d.click("note");
        d.until("the area has the focus", || d.focused() == "note");
        let [on, back] = *WAYS.lock().unwrap();
        for to in on {
            d.key(VK_TAB);
            d.until(&format!("Tab to {to:?}"), || d.focused() == *to);
        }
        for to in back {
            d.key_with(VK_TAB, VK_SHIFT);
            d.until(&format!("back to {to:?}"), || d.focused() == *to);
        }
        let pressed = d.since(0).iter().any(|line| !line.starts_with("focus "));
        check("none is pressed", !pressed, d.since(0));
    });
    check("the app ends well", done.is_ok(), done);
}

/// Tab from an area and from a surface goes round in the dialog they are in.
pub fn tab_in_dialog() {
    let window = || {
        behind(|| {
            let inside = || Column::new().child(plain("first")).child(two_stops());
            show_modal_overlay(OverlayPlacement::Center, move || inside().into());
        })
    };
    let back = &["pad", "note", "first", "pad"];
    goes(window, &["pad", "first", "note", "pad", "first"], back);
}

/// So it does in a dialog with a title and buttons.
pub fn tab_in_sheet() {
    let window = || {
        behind(|| {
            let sheet = Dialog::new("Sheet", two_stops);
            sheet.action(AlertAction::cancel()).show();
        })
    };
    goes(
        window,
        &["pad", "", "note", "pad", ""],
        &["pad", "note", ""],
    );
}

/// A popover covers nothing: from its last one Tab goes on to the window.
pub fn tab_in_popover() {
    let window = || {
        behind(|| {
            Popover::new(|| two_stops().into()).show();
        })
    };
    goes(window, &["pad", "behind", "other"], &["behind"]);
}

/// One over a dialog: on to the dialog, and never behind that.
pub fn tab_in_popover_of_dialog() {
    let window = || {
        behind(|| {
            show_modal_overlay(OverlayPlacement::Top, || plain("first").into());
            Popover::new(|| two_stops().into()).show();
        })
    };
    goes(window, &["pad", "first", "first"], &["first"]);
}

pub fn dialog() {
    drive(|d| {
        begin(d);
        d.order("long 2000");
        let text = long(2000);
        let close = || {
            let dialog = window("Sure?").expect("the dialog");
            desk::post(dialog, WM_CLOSE);
            d.until("it goes", || window("Sure?").is_none());
            d.settle();
        };
        d.key_with(VK_HOME, VK_CONTROL);
        d.settle();
        let top = d.down("note");
        // SAFETY: a UI Automation client, here and below.
        let words = unsafe {
            let words = d.element("note").GetCurrentPattern(UIA_TextPatternId);
            words
                .and_then(|p| p.cast::<IUIAutomationTextPattern>())
                .unwrap()
        };
        d.order("ask");
        d.until("the dialog comes", || window("Sure?").is_some());
        d.settle();
        let at = d.mark();
        d.order("turn note:typed");
        let r = d.rect("note");
        let middle = POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        desk::wheel(middle, 3);
        d.settle();
        let _ = unsafe { words.DocumentRange().and_then(|all| all.Select()) };
        d.reads("behind it the text stays", &text);
        check(
            "nothing scrolls",
            d.down("note") == top,
            (top, d.down("note")),
        );
        check(
            "nothing is selected",
            d.caret().1.is_empty(),
            logged(&d.caret().1),
        );
        d.does("the app hears nothing", at, &[]);
        close();
        d.does("nor after it", at, &["answered"]);

        // The dialog comes after an edit was made, and before its turn.
        d.order("write a\nb");
        let at = d.mark();
        d.order("turn Ask|note:late\n");
        d.until("a dialog comes", || window("Sure?").is_some());
        d.settle();
        close();
        d.reads("an edit that it overtook goes", "a\nb");
        d.does("and is not told", at, &["asked", "answered"]);
        // In the middle of a draft that the app has heard of.
        d.order("to");
        d.until("it has the focus", || d.focused() == "note");
        d.key_with(VK_HOME, VK_CONTROL);
        d.settle();
        d.order("draft か");
        let at = d.mark();
        d.order("ask");
        d.until("a dialog comes over a draft", || window("Sure?").is_some());
        d.settle();
        d.order("commit");
        close();
        let said = d.since(at);
        println!("DRAFT {said:?} {:?}", d.note());
        let heard = said.iter().rfind(|s| s.starts_with("note"));
        let same = heard.is_none_or(|heard| *heard == format!("note {:?}", d.note()));
        check("the app has what the field shows", same, heard);
    });
}

pub fn kept() {
    drive(|d| {
        begin(d);
        let text = long(2000);
        d.order("long 2000");
        d.raw();
        // SAFETY: a UI Automation client, here and below.
        let value = || unsafe {
            let value = d.element("note").GetCurrentPattern(UIA_ValuePatternId);
            let value = value.and_then(|p| p.cast::<IUIAutomationValuePattern>());
            value.unwrap()
        };
        let same = UIA_ScrollPatternNoScroll;
        for (way, back) in [
            ("hide on", "hide off"),
            ("disable on", "disable off"),
            ("ask", ""),
        ] {
            // From before, and made anew once it shows again.
            let value = value();
            let view = d.scrolling("note").expect("its scrolling");
            d.order(way);
            if way == "ask" {
                d.until("the dialog comes", || window("Sure?").is_some());
                d.settle();
            }
            let at = d.mark();
            let done = unsafe { value.SetValue(&"typed".into()) };
            check(&format!("{way}: the value is refused"), done.is_err(), done);
            // XAML answers for the scrolling itself: that may move the text, and
            // nothing else.
            let done = unsafe { view.SetScrollPercent(same, 100.0) };
            println!("SCROLLED {way} {done:?}");
            d.does(&format!("{way}: the app hears nothing"), at, &[]);
            match window("Sure?") {
                Some(dialog) => {
                    desk::post(dialog, WM_CLOSE);
                    d.until("the dialog goes", || window("Sure?").is_none());
                    d.settle();
                }
                None => d.order(back),
            }
            d.reads(&format!("{way}: the text is as it was"), &text);
        }
        let value = value();
        let view = d.scrolling("note").expect("its scrolling");
        let done = unsafe { view.SetScrollPercent(same, 100.0) };
        d.settle();
        let down = d.down("note");
        check("now it scrolls", down == 100.0, (done, down));
        let at = d.mark();
        let done = unsafe { value.SetValue(&"typed\r\n1".into()) };
        check("and takes a value", done.is_ok(), done);
        d.is_told("which is told", at, &["typed\n1"]);
        d.order("remove on");
        let at = d.mark();
        let late = unsafe { value.SetValue(&"late".into()) };
        let up = unsafe { view.SetScrollPercent(same, 0.0) };
        check("gone: refused", late.is_err() && up.is_err(), (late, up));
        d.does("and the app hears nothing", at, &[]);
    });
}

pub fn scroll() {
    drive(|d| {
        begin(d);
        for line in 0..12 {
            desk::type_text(&format!("{line}"));
            d.key(VK_RETURN);
        }
        d.settle();
        let near = |a: f64, b: f64| (a - b).abs() < 1.0;
        let ends = d.down("note");
        check("the caret is in view at the end", near(ends, 100.0), ends);
        d.key_with(VK_HOME, VK_CONTROL);
        d.settle();
        check(
            "and at the start",
            near(d.down("note"), 0.0),
            d.down("note"),
        );
        // Bars change nothing of the text, nor of where it is.
        let _ = desk::capture_screen("scroll-auto.bmp");
        for bars in ["overlay", "classic", "auto"] {
            d.order(&format!("bars {bars}"));
            check(bars, near(d.down("note"), 0.0), d.down("note"));
        }

        let r = d.rect("note");
        let middle = POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        let turn = |notches| {
            desk::wheel(middle, notches);
            std::thread::sleep(Duration::from_millis(600));
            d.settle();
            (d.down("note"), d.down("around"))
        };
        let first = turn(1);
        check(
            "the wheel is the area's",
            first.0 > 0.0 && first.1 == 0.0,
            first,
        );
        let _ = desk::capture_screen("scroll-wheel.bmp");
        let mut all = vec![first];
        for _ in 0..8 {
            all.push(turn(1));
        }
        println!("WHEEL {all:?}");
        let last = *all.last().unwrap();
        check(
            "at its end the view around it goes",
            last.0 == 100.0 && last.1 > 0.0,
            last,
        );
        let to_top = turn(-20);
        println!("WHEEL back {to_top:?}");

        // Another text of the app's does not move it.
        let _ = d.scrolling("around").map(|view| unsafe {
            // SAFETY: a UI Automation client.
            view.SetScrollPercent(UIA_ScrollPatternNoScroll, 0.0)
        });
        d.order("long 2000");
        d.order("to");
        d.key_with(VK_HOME, VK_CONTROL);
        d.settle();
        let before = turn(2).0;
        let mut other = long(2000);
        other.replace_range(..4, "Word");
        d.order(&format!("write {other}"));
        std::thread::sleep(Duration::from_millis(300));
        let after = d.down("note");
        check(
            "a write goes back to the caret",
            before > 1.0 && after < 1.0,
            (before, after),
        );
        d.print();
    });
}

pub fn looks() {
    fn view() -> View {
        let text = "One line, and another one that is too long for the area\nTwo";
        let mut rows = Column::new().padding(20.0).spacing(10.0);
        let make = |name: &'static str, text: String| {
            TextArea::new()
                .text(move || text.clone())
                .width(240.0)
                .test_id(name)
        };
        rows = rows
            .child(make("plain", text.into()).height(72.0))
            .child(make("none", text.into()).height(72.0).borderless())
            .child(make("off", text.into()).height(72.0).enabled(false))
            .child(make("large", text.into()).height(72.0).font_size(20.0))
            .child(make("more", long(1000)))
            .child(plain("last"));
        rows.into()
    }
    for dark in [false, true] {
        let look = match dark {
            true => WindowAppearance::Dark,
            false => WindowAppearance::Light,
        };
        let window = Window::new("Content", view)
            .size(320.0, 560.0)
            .appearance(look);
        fn see(d: &Driver, name: &str) {
            // SAFETY: a plain query.
            let scale = f64::from(unsafe { GetDpiForWindow(d.hwnd) }) / 96.0;
            let r = d.rect("more");
            let size = (r.right - r.left, r.bottom - r.top);
            let want = [240.0, 96.0].map(|side: f64| (side * scale).round() as i32);
            check("its own size", size == (want[0], want[1]), size);
            let _ = desk::capture_screen(&format!("{name}.bmp"));
            d.click("none");
            d.until("the one without a box", || d.focused() == "none");
            d.settle();
            let _ = desk::capture_screen(&format!("{name}-plain-focus.bmp"));
            d.click("more");
            d.until("the long one", || d.focused() == "more");
            std::thread::sleep(Duration::from_millis(500));
            let _ = desk::capture_screen(&format!("{name}-focus.bmp"));
        }
        let backend = WinUiBackend::new().keep_runtime();
        let done = run(
            App::new().window(window),
            backend,
            match dark {
                true => |d: &Driver| see(d, "area-dark"),
                false => |d: &Driver| see(d, "area-light"),
            },
        );
        check("the app ends well", done.is_ok(), done);
    }
    let ended = Runtime::end();
    check("WinUI ends", ended.is_ok(), ended);
}
