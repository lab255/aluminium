//! `content_probe late`: one input does two things, and the app's answer to
//! the first is a dialog. The second is not told then, and the control shows
//! what the app knows. The two come from UI Automation in the app's own
//! thread, so that both are in the queue before the app hears of the first.

use std::cell::RefCell;

use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_HOME;
use windows::Win32::UI::WindowsAndMessaging::SetTimer;

use super::*;

/// What to do in one turn: `name value, name value`.
static TURN_OF: Mutex<Option<String>> = Mutex::new(None);
/// The answer to the first thing the app hears is an alert.
static ALERT: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// The rows of the drop-down, which are found only while it is open.
    static ROWS: RefCell<Vec<IUIAutomationSelectionItemPattern>> = const { RefCell::new(Vec::new()) };
}

/// Say `line`, and open an alert if the driver wants one.
fn hear(line: String) {
    say(line);
    if ALERT.swap(0, Ordering::SeqCst) == 0 {
        return;
    }
    let options = AlertOptions::new("Sure?")
        .button(AlertButton::new("No").role(ButtonRole::Cancel))
        .button(AlertButton::new("Yes").role(ButtonRole::Default));
    show_alert(options, |which| say(format!("answered {which:?}")));
}

fn view() -> View {
    let (check, switch) = (signal(false), signal(false));
    let (row, item) = (signal(0), signal(0));
    let value = signal(5.0);
    let text = signal(String::from("old"));
    let other = signal(String::new());
    let native = ControlStyle::Native;
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(button("press").on_click(|| hear("clicked press".into())))
        .child(
            button("save")
                .on_click(|| hear("clicked save".into()))
                .context_menu(|| {
                    say("asked save");
                    Menu::new("").item(MenuItem::new("Do", || {}))
                }),
        )
        .child(
            Checkbox::new("Check")
                .control_style(native)
                .checked(move || check.get())
                .on_toggle(move |on| {
                    check.set(on);
                    hear(format!("check {on}"));
                })
                .test_id("check"),
        )
        .child(
            Switch::new()
                .control_style(native)
                .checked(move || switch.get())
                .on_toggle(move |on| {
                    switch.set(on);
                    hear(format!("switch {on}"));
                })
                .test_id("switch"),
        )
        .child(
            RadioGroup::new(["One", "Two", "Three"])
                .control_style(native)
                .selected(move || row.get())
                .on_select(move |i| {
                    row.set(i);
                    hear(format!("radio {i}"));
                })
                .test_id("radio"),
        )
        .child(
            Slider::new(0.0, 10.0)
                .control_style(native)
                .step(1.0)
                .value(move || value.get())
                .on_change(move |to| {
                    value.set(to);
                    hear(format!("slider {to}"));
                })
                .width(200.0)
                .test_id("slider"),
        )
        .child(
            Select::new(["A", "B", "C"])
                .control_style(native)
                .selected(move || item.get())
                .on_select(move |i| {
                    item.set(i);
                    hear(format!("select {i}"));
                })
                .test_id("select"),
        )
        .child(
            TextInput::new()
                .control_style(native)
                .text(move || text.get())
                .on_input(move |to| {
                    text.set(to.clone());
                    hear(format!("field {to}"));
                })
                .on_submit(|| hear("submitted".into()))
                .test_id("field"),
        )
        // What another program writes into it leaves the focus where it is.
        .child(
            TextInput::new()
                .control_style(native)
                .text(move || other.get())
                .on_input(move |to| {
                    other.set(to.clone());
                    hear(format!("other {to}"));
                })
                .test_id("other"),
        )
        .child(plain("OK").role(ButtonRole::Default))
        .into()
}

/// One thing that another program does.
fn act(what: &str) -> windows::core::Result<()> {
    let (id, with) = what.split_once(' ').unwrap_or((what, ""));
    if ["draft", "commit"].contains(&id) {
        return text_cases::compose(what);
    }
    let automation = desk::automation()?;
    // SAFETY: a UI Automation client of a window of this thread.
    unsafe {
        let root = automation.ElementFromHandle(window("Content").expect("the window"))?;
        let it = desk::find(&automation, &root, if id == "rows" { "select" } else { id })?;
        let named = |name: &str| {
            let name = windows::Win32::System::Variant::VARIANT::from(name);
            let named = automation.CreatePropertyCondition(UIA_NamePropertyId, &name)?;
            it.FindFirst(TreeScope_Descendants, &named)?
                .GetCurrentPattern(UIA_SelectionItemPatternId)?
                .cast::<IUIAutomationSelectionItemPattern>()
        };
        match id {
            // The menu of the button.
            "save" if with == "menu" => it.cast::<IUIAutomationElement3>()?.ShowContextMenu(),
            "rows" => {
                let rows: Result<Vec<_>, _> = ["A", "B", "C"].into_iter().map(named).collect();
                ROWS.set(rows?);
                Ok(())
            }
            "check" | "switch" => it
                .GetCurrentPattern(UIA_TogglePatternId)?
                .cast::<IUIAutomationTogglePattern>()?
                .Toggle(),
            "radio" => named(with)?.Select(),
            "select" => {
                let row = ["A", "B", "C"].iter().position(|row| *row == with);
                ROWS.with_borrow(|rows| rows[row.expect("a row")].clone())
                    .Select()
            }
            "slider" => it
                .GetCurrentPattern(UIA_RangeValuePatternId)?
                .cast::<IUIAutomationRangeValuePattern>()?
                .SetValue(with.parse().unwrap()),
            "field" | "other" => it
                .GetCurrentPattern(UIA_ValuePatternId)?
                .cast::<IUIAutomationValuePattern>()?
                .SetValue(&with.into()),
            _ => it
                .GetCurrentPattern(UIA_InvokePatternId)?
                .cast::<IUIAutomationInvokePattern>()?
                .Invoke(),
        }
    }
}

/// From a timer of Windows', so that nothing of the core's is under way.
unsafe extern "system" fn turn(_: HWND, _: u32, _: usize, _: u32) {
    let Some(all) = TURN_OF.lock().unwrap().take() else {
        return;
    };
    for what in all.split(", ") {
        let done = act(what);
        // Not `say`: the app has not heard of anything yet.
        println!("DID {what}: {done:?}");
    }
}

/// What the app heard, but for the focus: WinUI gives it to a control that
/// another program works.
fn heard(d: &Driver, at: usize) -> Vec<String> {
    let mut said = d.since(at);
    said.retain(|line| !line.starts_with("focus"));
    said
}

impl Driver {
    /// All that `id` shows, in a word.
    fn state(&self, id: &str) -> String {
        match id {
            "check" | "switch" => self.is_on(id).to_string(),
            "radio" => self.chosen_row(),
            "select" => self.chosen(id),
            "slider" => self.value(id).to_string(),
            "field" => self.text(id),
            _ => String::new(),
        }
    }

    fn chosen_row(&self) -> String {
        let is_on = |row: &&str| {
            // SAFETY: a plain read.
            unsafe { self.item("radio", row).CurrentIsSelected() }.is_ok_and(|on| on.as_bool())
        };
        let row = ["One", "Two", "Three"].into_iter().find(is_on);
        row.unwrap_or("none").into()
    }

    fn turn(&self, all: &str) {
        *TURN_OF.lock().unwrap() = Some(all.into());
        let taken = wait(|| TURN_OF.lock().unwrap().is_none());
        assert!(taken, "{all} was not taken");
    }

    /// `all` in one turn, whose first is answered with an alert: the app hears
    /// `lines` and no more, and `id` shows `want`, under the alert and after.
    fn late(&self, all: &str, lines: &[&str], (id, want): (&str, &str)) {
        let at = self.mark();
        ALERT.store(1, Ordering::SeqCst);
        self.turn(all);
        self.until("the alert is there", || window("Sure?").is_some());
        self.settle();
        let said = heard(self, at);
        check(&format!("{all}: told"), said == lines, said);
        let now = self.state(id);
        check(&format!("{all}: shown"), now == want, now);
        self.answer();
        let now = self.state(id);
        check(&format!("{all}: shown after it"), now == want, now);
    }

    fn answer(&self) {
        let at = self.mark();
        self.key(VK_ESCAPE);
        self.until("the answer", || heard(self, at) == ["answered Some(0)"]);
        self.settle();
    }
}

pub fn late() {
    let app = || {
        // SAFETY: a timer of this thread's.
        unsafe { SetTimer(None, 0, 10, Some(turn)) };
        view()
    };
    let window_of = Window::new("Content", app).size(320.0, 610.0);
    let done = run(App::new().window(window_of), WinUiBackend::new(), |d| {
        // The list has made its rows once it was open.
        let list: IUIAutomationExpandCollapsePattern =
            d.pattern("select", UIA_ExpandCollapsePatternId);
        // SAFETY: a UI Automation client.
        let opened = unsafe { list.Expand() };
        check("the list opens", opened.is_ok(), opened);
        d.until("it is open", || d.is_open("select"));
        d.settle();
        d.turn("rows");
        d.key(VK_ESCAPE);
        d.until("it is closed", || !d.is_open("select"));

        // One of each kind behind a button that asks, and then alone.
        for (what, was, then, line) in [
            ("save", "", "", "clicked save"),
            ("check", "false", "true", "check true"),
            ("switch", "false", "true", "switch true"),
            ("radio Two", "One", "Two", "radio 1"),
            ("slider 8", "5", "8", "slider 8"),
            ("select B", "A", "B", "select 1"),
            // The click has the text told before it.
            ("field new, save", "old", "new", "field new, clicked save"),
        ] {
            let id = what.split(' ').next().unwrap();
            d.late(&format!("press, {what}"), &["clicked press"], (id, was));
            let at = d.mark();
            d.turn(what);
            d.settle();
            let said = heard(d, at).join(", ");
            check(&format!("{what}: alone"), said == line, said);
            let now = d.state(id);
            check(&format!("{what}: it counts"), now == then, now);
        }
        // Two of one control's: the first is told, and stays.
        for (all, line, shows) in [
            ("check, check", "check false", ("check", "false")),
            ("switch, switch", "switch false", ("switch", "false")),
            ("radio Three, radio One", "radio 2", ("radio", "Three")),
            ("slider 2, slider 3", "slider 2", ("slider", "2")),
            ("select C, select A", "select 2", ("select", "C")),
            ("field one, save", "field one", ("field", "one")),
        ] {
            d.late(all, &[line], shows);
        }
        // More than one that is not told.
        let shows = ("slider", "2");
        d.late("press, slider 7, slider 9", &["clicked press"], shows);

        // The request for a menu is late like all else.
        d.late("press, save menu", &["clicked press"], ("slider", "2"));
        let at = d.mark();
        d.turn("save menu");
        d.told("a menu is asked for alone", at, &["asked save"]);
        d.key(VK_ESCAPE);
        d.settle();

        // A key does two things as well: the field's, then the button's.
        d.click("field");
        d.until("the field has it", || d.focused() == "field");
        let at = d.mark();
        d.key(VK_RETURN);
        d.told("Return", at, &["submitted", "clicked OK"]);
        let at = d.mark();
        ALERT.store(1, Ordering::SeqCst);
        d.key(VK_RETURN);
        d.until("the alert is there", || window("Sure?").is_some());
        d.told("Return, answered with an alert", at, &["submitted"]);
        d.answer();

        // An input method composes in the field meanwhile. Its draft waits in
        // the queue, and so does the end: the app hears of neither.
        let start = || {
            d.click("field");
            d.until("the field has it", || d.focused() == "field");
            d.turn("field old");
            d.key(VK_HOME);
            d.settle();
        };
        start();
        let all = "other 1, draft か, commit";
        d.late(all, &["other 1"], ("field", "old"));
        // It goes on when the dialog comes: the end is not told either.
        start();
        let at = d.mark();
        ALERT.store(1, Ordering::SeqCst);
        d.turn("other 2, draft か");
        d.until("the alert is there", || window("Sure?").is_some());
        d.settle();
        println!("UNDER THE ALERT {:?}", d.text("field"));
        d.answer();
        d.turn("commit");
        d.settle();
        let said = heard(d, at);
        let lines = ["other 2", "answered Some(0)"];
        check("a draft that goes on: told", said == lines, said);
        let now = d.text("field");
        check("a draft that goes on: shown", now == "old", now);
        // The next one is told as always.
        start();
        let at = d.mark();
        d.turn("draft か");
        d.settle();
        d.turn("commit");
        d.settle();
        let said = heard(d, at);
        check("the next one", said == ["field かold", "field かold"], said);
        // The app has heard of the draft: it hears of the end, once.
        start();
        let at = d.mark();
        d.turn("draft か");
        d.told("a draft before it", at, &["field かold"]);
        let lines = ["other 3", "field かold"];
        d.late("other 3, commit", &lines, ("field", "かold"));

        // The pointer still holds a button when the alert comes, and a thumb.
        let r = d.rect("save");
        desk::press(POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        });
        d.settle();
        let from = d.mark();
        ALERT.store(1, Ordering::SeqCst);
        d.turn("press");
        d.until("the alert is there", || window("Sure?").is_some());
        d.settle();
        desk::release();
        d.settle();
        let said = heard(d, from);
        check(
            "a press ends with the alert",
            said == ["clicked press"],
            said,
        );
        d.answer();
        let r = d.rect("slider");
        let at = |part: i32| POINT {
            x: r.left + (r.right - r.left) * part / 100,
            y: (r.top + r.bottom) / 2,
        };
        desk::press(at(25));
        d.settle();
        let from = d.mark();
        ALERT.store(1, Ordering::SeqCst);
        desk::move_to(at(50));
        d.until("the alert is there", || window("Sure?").is_some());
        d.settle();
        for part in [60, 70, 80] {
            desk::move_to(at(part));
            d.settle();
        }
        desk::release();
        d.settle();
        let said = heard(d, from);
        check("a drag ends with the alert", said.len() == 1, &said);
        let now = format!("slider {}", d.state("slider"));
        check("it shows what was told", said.first() == Some(&now), now);
        d.answer();
        d.print();
    });
    check("the app ends well", done.is_ok(), done);
}
