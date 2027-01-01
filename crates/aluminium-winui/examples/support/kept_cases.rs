//! For `content_probe`: `kept-actions` (another program has the actions of every
//! kind from before the widget was hidden, disabled or gone) and `kept-clear`
//! (the button that clears a field, behind a dialog).

use windows::Win32::UI::Accessibility::*;

use super::ends_cases::{shown, Worker};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_END};

use super::*;

/// What the app does next.
static WAY: Mutex<Option<&str>> = Mutex::new(None);

fn names(of: &[&str]) -> Vec<String> {
    of.iter().map(|name| (*name).into()).collect()
}

/// One of each kind that another program can work, called as [`Worker`] wants
/// them, and a drawn one.
fn view() -> View {
    let (check, switch) = (signal(false), signal(false));
    let (radio, select) = (signal(0), signal(0));
    let (slider, drawn) = (signal(5.0), signal(5.0));
    let text = signal(String::from("one"));
    let way = signal("back");
    interval(10, move || {
        if let Some(to) = WAY.lock().unwrap().take() {
            way.set(to);
            say(format!("is {to}"));
        }
    })
    .detach();
    let is = move |what: &str| way.with(|way| *way == what);
    let (off, away) = (move || !is("disabled"), move || is("hidden"));
    let items = move |all: [&str; 3], others: [&str; 3]| match () {
        _ if is("fewer") => names(&all[..1]),
        _ if is("others") => names(&others),
        _ if is("turned") => names(&[all[2], all[0], all[1]]),
        _ => names(&all),
    };
    let all = move || {
        let (check, switch, radio) = (check.get(), switch.get(), radio.get());
        let (slider, select, text) = (slider.get(), select.get(), text.get());
        let drawn = drawn.get();
        format!("{check} {switch} {radio} {slider} {select} [{text}] {drawn}")
    };
    let native = ControlStyle::Native;
    let each = move || {
        let mut rows = Column::new();
        for i in 0..9 {
            rows = rows.child(Text::new(format!("Row {i}")));
        }
        Column::new()
            .spacing(10.0)
            .child(
                Checkbox::new("Check")
                    .control_style(native)
                    .checked(move || check.get())
                    .on_toggle(move |on| {
                        say(format!("check {on}"));
                        check.set(on);
                    })
                    .enabled(off)
                    .hidden(away)
                    .test_id("check"),
            )
            .child(
                Switch::new()
                    .control_style(native)
                    .checked(move || switch.get())
                    .on_toggle(move |on| {
                        say(format!("switch {on}"));
                        switch.set(on);
                    })
                    .enabled(off)
                    .hidden(away)
                    .test_id("switch"),
            )
            .child(
                RadioGroup::dynamic(move || items(["One", "Two", "Three"], ["Uno", "Dos", "Tres"]))
                    .control_style(native)
                    .selected(move || radio.get())
                    .on_select(move |i| {
                        say(format!("radio {i}"));
                        radio.set(i);
                    })
                    .enabled(off)
                    .hidden(away)
                    .test_id("radio"),
            )
            .child(
                Slider::new(0.0, 10.0)
                    .control_style(native)
                    .value(move || slider.get())
                    .on_change(move |to| {
                        say(format!("slider {to}"));
                        slider.set(to);
                    })
                    .enabled(off)
                    .hidden(away)
                    .test_id("slider"),
            )
            .child(
                Select::dynamic(move || items(["A", "B", "C"], ["X", "Y", "Z"]))
                    .control_style(native)
                    .selected(move || select.get())
                    .on_select(move |i| {
                        say(format!("select {i}"));
                        select.set(i);
                    })
                    .enabled(off)
                    .hidden(away)
                    .test_id("select"),
            )
            .child(
                TextInput::new()
                    .control_style(native)
                    .text(move || text.get())
                    .on_input(move |typed| {
                        say(format!("field {typed}"));
                        text.set(typed);
                    })
                    .enabled(off)
                    .hidden(away)
                    .test_id("field"),
            )
            .child(
                Column::new()
                    .height(40.0)
                    .child(Scroll::new(rows).hidden(away).test_id("view")),
            )
            .child(
                Button::new("press")
                    .control_style(native)
                    .on_click(|| say("clicked press"))
                    .enabled(off)
                    .hidden(away)
                    .test_id("press"),
            )
            .child(
                Surface::new()
                    .on_click(|| say("clicked card"))
                    .width(80.0)
                    .height(24.0)
                    .hidden(away)
                    .test_id("card"),
            )
            .child(
                Slider::new(0.0, 10.0)
                    .control_style(ControlStyle::Themed)
                    .step(1.0)
                    .value(move || drawn.get())
                    .on_change(move |to| {
                        say(format!("drawn {to}"));
                        drawn.set(to);
                    })
                    .enabled(off)
                    .hidden(away)
                    .width(200.0)
                    .test_id("drawn"),
            )
            .into()
    };
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(Text::dynamic(all).test_id("all"))
        .child(
            Surface::new()
                .hidden(move || is("hidden around"))
                .child(show(move || !is("gone"), each)),
        )
        .into()
}

/// The app does `way`.
fn go(d: &Driver, way: &'static str) {
    let at = d.mark();
    *WAY.lock().unwrap() = Some(way);
    d.told("the app does it", at, &[&format!("is {way}")]);
}

pub fn actions() {
    let window = Window::new("Content", view).size(420.0, 720.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        let before = shown(d);
        for way in ["hidden", "disabled", "hidden around", "gone"] {
            let worker = Worker::new(d);
            let drawn = d.range("drawn");
            go(d, way);
            let refused = |what: &str, done: windows::core::Result<()>, at: usize| {
                d.settle();
                check(&format!("{way}, {what}: refused"), done.is_err(), done);
                d.told(&format!("{way}, {what}: the app hears nothing"), at, &[]);
            };
            let mut at = d.mark();
            worker.work(|what, done| {
                // The app cannot disable these two.
                match way == "disabled" && ["view", "card"].contains(&what) {
                    true => check(&format!("{way}, {what}: done"), done.is_ok(), done),
                    false => refused(what, done, at),
                }
                at = d.mark();
            });
            // SAFETY: a UI Automation client.
            refused("drawn", unsafe { drawn.SetValue(8.0) }, at);
            go(d, "back");
            if way == "disabled" {
                let view: IUIAutomationScrollPattern = d.pattern("view", UIA_ScrollPatternId);
                // SAFETY: a UI Automation client.
                let up = unsafe { view.SetScrollPercent(UIA_ScrollPatternNoScroll, 0.0) };
                check("the view goes up again", up.is_ok(), up);
                d.settle();
            }
            let now = shown(d);
            check(&format!("{way}: all as before"), now == before, now);
        }

        // The rows from before the app changed them. A radio button is a place,
        // with the name it has now. A row of a list may only choose what was
        // read there, also once the new rows have been on the screen.
        for (way, radio, first) in [
            ("fewer", false, "A"),
            ("others", true, "X"),
            ("turned", true, "C"),
        ] {
            for opened in [false, true] {
                let worker = Worker::new(d);
                go(d, way);
                if opened {
                    open(d, true);
                    open(d, false);
                }
                let way = format!("{way}, opened {opened}");
                let at = d.mark();
                let [(_, place), (_, row)] = worker.choose();
                d.settle();
                check(&format!("{way}, radio"), place.is_ok() == radio, place);
                let (lines, chosen) = (d.since(at), d.chosen("select"));
                let radio = lines.iter().any(|line| line == "radio 1") == radio;
                check(&format!("{way}: the radio button's place"), radio, &lines);
                let same = !lines.iter().any(|line| line.starts_with("select"));
                let good = match row.is_ok() {
                    true => chosen == "B",
                    false => same && chosen == first,
                };
                check(&format!("{way}, select"), good, (row, chosen, lines));
                go(d, "back");
                choose_first(d);
                let now = shown(d);
                check(&format!("{way}: all as before"), now == before, now);
            }
        }

        let at = d.mark();
        Worker::new(d).work(|what, done| {
            check(&format!("{what}: done"), done.is_ok(), done);
            d.settle();
        });
        // SAFETY: a UI Automation client.
        let done = unsafe { d.range("drawn").SetValue(8.0) };
        check("drawn: done", done.is_ok(), done);
        let lines = [
            "check true",
            "switch true",
            "radio 1",
            "slider 8",
            "select 1",
            "clicked press",
            "field typed",
            "clicked card",
            "drawn 8",
        ];
        let missing = || {
            let said = d.since(at);
            let is_missing = |line: &&&str| !said.iter().any(|said| said == **line);
            lines.iter().filter(is_missing).count()
        };
        wait(|| missing() == 0);
        check("nothing in the way: all of it", missing() == 0, d.since(at));
    });
    check("the app ends well", done.is_ok(), done);
}

/// The list of rows opens, or closes.
fn open(d: &Driver, to: bool) {
    let list: IUIAutomationExpandCollapsePattern = d.pattern("select", UIA_ExpandCollapsePatternId);
    // SAFETY: a UI Automation client.
    let _ = unsafe {
        match to {
            true => list.Expand(),
            false => list.Collapse(),
        }
    };
    d.until("the list opens or closes", || d.is_open("select") == to);
    d.settle();
}

/// The first rows again, as the app had it at first.
fn choose_first(d: &Driver) {
    open(d, true);
    for (of, first) in [("select", "A"), ("radio", "One")] {
        // SAFETY: a UI Automation client.
        let done = unsafe { d.item(of, first).Select() };
        check(&format!("{of}: the first again"), done.is_ok(), done);
    }
    open(d, false);
}

/// Two fields that have a button of XAML's to clear them, with the focus.
fn typed_view() -> View {
    let (text, number) = (signal(String::from("one")), signal(4.0));
    interval(10, move || {
        if WAY.lock().unwrap().take().is_some() {
            let no = AlertButton::new("No").role(ButtonRole::Cancel);
            show_alert(AlertOptions::new("Sure?").button(no), |_| say("answered"));
            say("asked");
        }
    })
    .detach();
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(
            TextInput::new()
                .control_style(ControlStyle::Native)
                .text(move || text.get())
                .on_input(move |typed| {
                    say(format!("field {typed}"));
                    text.set(typed);
                })
                .test_id("field"),
        )
        .child(
            NumberInput::new(0.0, 10.0)
                .control_style(ControlStyle::Native)
                .value(move || number.get())
                .on_change(move |to| {
                    say(format!("number {to}"));
                    number.set(to);
                })
                .width(240.0)
                .test_id("number"),
        )
        .into()
}

impl Driver {
    /// The button of `id` that clears it. It is no control of its own for
    /// assistive technology, but a program that looks finds it.
    fn clearing(&self, id: &str) -> Option<IUIAutomationInvokePattern> {
        // SAFETY: a UI Automation client.
        unsafe {
            let walker = self.automation.RawViewWalker().ok()?;
            let mut all = vec![self.element(id)];
            while let Some(element) = all.pop() {
                if element.CurrentAutomationId().ok()? == "DeleteButton" {
                    let invoke = element.GetCurrentPattern(UIA_InvokePatternId).ok()?;
                    return invoke.cast().ok();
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

    /// What the field of `id` shows.
    fn typed(&self, id: &str) -> String {
        match id {
            "number" => {
                let whole = self.element(id);
                let kind = windows::Win32::System::Variant::VARIANT::from(UIA_EditControlTypeId.0);
                // SAFETY: a UI Automation client.
                let text = unsafe {
                    (self.automation)
                        .CreatePropertyCondition(UIA_ControlTypePropertyId, &kind)
                        .and_then(|edits| whole.FindFirst(TreeScope_Descendants, &edits))
                        .and_then(|edit| edit.GetCurrentPattern(UIA_ValuePatternId))
                        .and_then(|value| value.cast::<IUIAutomationValuePattern>()?.CurrentValue())
                };
                text.map(|text| text.to_string()).unwrap_or_default()
            }
            _ => self.text(id),
        }
    }
}

pub fn clear() {
    let app = App::new().window(Window::new("Content", typed_view).size(420.0, 240.0));
    let done = run(app, WinUiBackend::new(), |d| {
        for (id, own) in [("field", "one"), ("number", "4")] {
            d.click(id);
            d.until("the focus comes", || !d.focused().is_empty());
            d.settle();
            // It is there once the user has typed.
            d.key(VK_END);
            desk::type_text("0");
            d.until("a digit comes", || d.typed(id) == format!("{own}0"));
            d.key(VK_BACK);
            d.until("and goes", || d.typed(id) == own);
            let mut button = None;
            let there = wait(|| {
                button = d.clearing(id);
                button.is_some()
            });
            check(&format!("{id}: the button is there"), there, ());
            let Some(button) = button else {
                continue;
            };
            // SAFETY: a UI Automation client.
            let press = || unsafe { button.Invoke() };
            let at = d.mark();
            *WAY.lock().unwrap() = Some("asked");
            d.until("the dialog comes", || window("Sure?").is_some());
            d.settle();
            let done = press();
            check(&format!("{id}, a dialog: refused"), done.is_err(), done);
            d.told(&format!("{id}: the app hears nothing"), at, &["asked"]);
            let now = d.typed(id);
            check(&format!("{id}: it is as it was"), now == own, now);
            if let Some(dialog) = window("Sure?") {
                desk::post(dialog, WM_CLOSE);
            }
            d.told("the dialog goes", at, &["asked", "answered"]);
            d.until("it has the focus again", || !d.focused().is_empty());
            d.settle();
            // XAML may have put the button away and shown it again.
            let done = d.clearing(id).map(|button| {
                // SAFETY: a UI Automation client.
                unsafe { button.Invoke() }
            });
            d.settle();
            let now = d.typed(id);
            let cleared = matches!(done, Some(Ok(()))) && now.is_empty();
            check(&format!("{id}: now it clears"), cleared, (done, now));
        }
    });
    check("the app ends well", done.is_ok(), done);
}
