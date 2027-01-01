//! `content_probe calendar…`: the date picker in the page, which is WinUI's.
//! `calendar` chooses days by all ways there are, `calendar-limits` has days that
//! are ruled out, `calendar-dialog` is behind a dialog, disabled and hidden,
//! `calendar-writes` has the app write meanwhile, `calendar-told` is what another
//! process hears, `calendar-point` is what another program finds at a place,
//! `calendar-ends` shows the first and the last days there are,
//! `calendar-more` has an empty one, one with a time and one that tells at its
//! end, and `calendar-looks` takes pictures.

use aluminium::protocol::{Date, DateTime, Time};
use aluminium_core::{DateCommit, DatePicker, DatePickerStyle, DateTimePicker};
use aluminium_windows::line::calendar_locale;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_NEXT, VK_RIGHT,
};
use windows::Win32::UI::WindowsAndMessaging::SetTimer;

use super::state_cases::{heard, listener};
use super::*;

/// What the app is to do, by the driver: see [`app_does`].
static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// What another program does, all in one turn.
static TURN_OF: Mutex<Option<String>> = Mutex::new(None);
/// The app's answer to the next day it hears of.
static ANSWER: Mutex<Option<String>> = Mutex::new(None);

fn date(text: &str) -> Date {
    let mut parts = text.split('-').map(|part| part.parse().unwrap());
    let mut next = || parts.next().unwrap();
    Date::new(next(), next() as u8, next() as u8).unwrap()
}

/// The fifteenth and its month, unless another one is given.
fn day(of: u8) -> Date {
    Date::new(2027, 1, of).unwrap()
}

#[derive(Clone, Copy)]
struct State {
    value: Signal<Date>,
    range: Signal<(Date, Date)>,
    off: Signal<bool>,
    hidden: Signal<bool>,
}

fn ask() {
    let options = AlertOptions::new("Sure?")
        .button(AlertButton::new("No").role(ButtonRole::Cancel))
        .button(AlertButton::new("Yes").role(ButtonRole::Default));
    show_alert(options, |which| say(format!("answered {which:?}")));
}

fn app_does(state: State, what: &str) {
    let (what, with) = what.split_once(' ').unwrap_or((what, ""));
    match what {
        "value" => state.value.set(date(with)),
        "range" => {
            let (from, until) = with.split_once(' ').unwrap();
            state.range.set((date(from), date(until)));
        }
        "off" => state.off.set(with == "true"),
        "hide" => state.hidden.set(with == "true"),
        "ask" => ask(),
        _ => panic!("the app cannot {what}"),
    }
}

/// One thing that another program does.
fn act(what: &str) -> windows::core::Result<()> {
    let automation = desk::automation()?;
    // SAFETY: a UI Automation client of a window of this thread.
    unsafe {
        let root = automation.ElementFromHandle(window("Content").expect("the window"))?;
        if let Some(text) = what.strip_prefix("day ") {
            return (find_day(&automation, &root, date(text))?)
                .GetCurrentPattern(UIA_SelectionItemPatternId)?
                .cast::<IUIAutomationSelectionItemPattern>()?
                .Select();
        }
        desk::find(&automation, &root, what)?
            .GetCurrentPattern(UIA_InvokePatternId)?
            .cast::<IUIAutomationInvokePattern>()?
            .Invoke()
    }
}

/// The element of `date`, by its whole name in the user's language.
fn find_day(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    date: Date,
) -> windows::core::Result<IUIAutomationElement> {
    let name = calendar_locale().long_date(date);
    // SAFETY: a UI Automation client.
    unsafe {
        let named =
            automation.CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(&*name))?;
        let patterned = automation.CreatePropertyCondition(
            UIA_IsSelectionItemPatternAvailablePropertyId,
            &VARIANT::from(true),
        )?;
        let both = automation.CreateAndCondition(&named, &patterned)?;
        root.FindFirst(TreeScope_Descendants, &both)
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

fn state() -> State {
    let state = State {
        value: signal(day(15)),
        range: signal((date("2000-01-01"), date("2099-12-31"))),
        off: signal(false),
        hidden: signal(false),
    };
    // SAFETY: a timer of this thread's.
    unsafe { SetTimer(None, 0, 10, Some(turn)) };
    interval(10, move || {
        let all = std::mem::take(&mut *ASKED.lock().unwrap());
        for what in all {
            app_does(state, &what);
            say(format!("did {what}"));
        }
    })
    .detach();
    state
}

fn picker(state: State) -> DatePicker {
    DatePicker::new(state.value)
        .style(DatePickerStyle::Calendar)
        .from(move || state.range.get().0)
        .until(move || state.range.get().1)
        .enabled(move || !state.off.get())
        .hidden(move || state.hidden.get())
        .a11y_label("Due")
        .on_change(move |to| {
            say(format!("cal {}", to.unwrap()));
            let answer = ANSWER.lock().unwrap().take();
            if let Some(answer) = answer {
                app_does(state, &answer);
            }
        })
        .test_id("cal")
}

fn view() -> View {
    let state = state();
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .align(Align::Start)
        .child(plain("before"))
        .child(picker(state))
        .child(button("write").on_click(move || {
            say("clicked write");
            state.value.set(day(10));
        }))
        .child(button("asks").on_click(|| {
            say("clicked asks");
            ask();
        }))
        .child(plain("OK").role(ButtonRole::Default))
        .into()
}

fn with(ui: fn() -> View, size: (f32, f32), drive: fn(&Driver)) {
    let window = Window::new("Content", ui).size(size.0, size.1);
    let done = run(App::new().window(window), WinUiBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
}

const ROOM: (f32, f32) = (360.0, 580.0);

impl Driver {
    fn day_element(&self, date: Date) -> Option<IUIAutomationElement> {
        find_day(&self.automation, &self.element("cal"), date).ok()
    }

    /// The day, which has to come into view.
    fn day(&self, date: Date) -> IUIAutomationElement {
        let there = wait(|| self.day_element(date).is_some());
        assert!(there, "{date} is not there");
        self.day_element(date).unwrap()
    }

    fn click_day(&self, date: Date) {
        desk::click(middle(&self.day(date)));
    }

    /// The days that are chosen, of those in view.
    fn chosen_days(&self) -> Vec<String> {
        // SAFETY: a UI Automation client.
        unsafe {
            let on = self
                .automation
                .CreatePropertyCondition(
                    UIA_SelectionItemIsSelectedPropertyId,
                    &VARIANT::from(true),
                )
                .unwrap();
            let all = self
                .element("cal")
                .FindAll(TreeScope_Descendants, &on)
                .unwrap();
            (0..all.Length().unwrap())
                .map(|i| all.GetElement(i).unwrap().CurrentName().unwrap())
                .map(|name| name.to_string())
                .collect()
        }
    }

    /// It shows `date` as the one that is chosen, and says so.
    fn has_chosen(&self, what: &str, date: Date) {
        self.settle();
        let name = calendar_locale().long_date(date);
        let one = wait(|| self.chosen_days() == [&*name]);
        let (days, words) = (self.chosen_days(), self.words("cal"));
        check(what, one && words == name, (days, words));
    }

    fn select(&self, date: Date) -> windows::core::Result<()> {
        // SAFETY: a UI Automation client.
        unsafe { Driver::item_of(&self.day(date)).Select() }
    }

    fn app(&self, what: &str) {
        let at = self.mark();
        ASKED.lock().unwrap().push(what.into());
        let done = wait(|| self.since(at).contains(&format!("did {what}")));
        assert!(done, "the app did not: {what}");
        self.settle();
    }

    fn turn_of(&self, all: &str) {
        *TURN_OF.lock().unwrap() = Some(all.into());
        let taken = wait(|| TURN_OF.lock().unwrap().is_none());
        assert!(taken, "{all} was not taken");
        self.settle();
    }

    fn day_with_focus(&self) -> String {
        // SAFETY: plain reads.
        let name = unsafe { (self.automation.GetFocusedElement()).and_then(|it| it.CurrentName()) };
        name.unwrap_or_default().to_string()
    }

    fn until_focus(&self, what: &str, date: Date) {
        let name = calendar_locale().long_date(date);
        let there = wait(|| self.day_with_focus() == name);
        check(what, there, self.day_with_focus());
    }

    /// What another program finds at `at`: its name.
    fn name_at(&self, at: POINT) -> String {
        // SAFETY: a UI Automation client.
        let name =
            unsafe { (self.automation.ElementFromPoint(at)).and_then(|it| it.CurrentName()) };
        name.map_or_else(|error| error.to_string(), |name| name.to_string())
    }

    /// At the place of each of `dates` is that day.
    fn finds(&self, what: &str, dates: &[Date]) {
        for date in dates {
            let name = calendar_locale().long_date(*date);
            let there = wait(|| self.name_at(middle(&self.day(*date))) == name);
            let found = self.name_at(middle(&self.day(*date)));
            check(&format!("{what}: {date}"), there, found);
        }
    }

    /// The part of the calendar that scrolls `date`, and its pattern.
    fn scroll_of(&self, date: Date) -> (IUIAutomationElement, IUIAutomationScrollPattern) {
        // SAFETY: a UI Automation client.
        unsafe {
            let walker = self.automation.RawViewWalker().unwrap();
            let above = walker.GetParentElement(&self.day(date)).unwrap();
            let scrolls = above.GetCurrentPattern(UIA_ScrollPatternId).unwrap();
            (above, scrolls.cast().unwrap())
        }
    }

    /// What the calendar has in it when it shows a year, and what of that shows.
    fn months(&self) -> (usize, Vec<IUIAutomationElement>) {
        // SAFETY: a UI Automation client.
        unsafe {
            let of = |class: &str| {
                let class = VARIANT::from(class);
                (self.automation)
                    .CreatePropertyCondition(UIA_ClassNamePropertyId, &class)
                    .unwrap()
            };
            let all = self
                .element("cal")
                .FindAll(TreeScope_Descendants, &of("CalendarViewItem"))
                .unwrap();
            let all: Vec<_> = (0..all.Length().unwrap())
                .map(|i| all.GetElement(i).unwrap())
                .collect();
            let count = all.len();
            let walker = self.automation.RawViewWalker().unwrap();
            let room = all.first().and_then(|one| {
                let around = walker.GetParentElement(one).ok()?;
                around.CurrentBoundingRectangle().ok()
            });
            let room = room.unwrap_or_default();
            let shows = |part: &IUIAutomationElement| {
                let at = middle(part);
                let across = room.left < at.x && at.x < room.right;
                across && room.top < at.y && at.y < room.bottom
            };
            (count, all.into_iter().filter(shows).collect())
        }
    }

    /// Whether another program finds `part` at its place.
    fn is_found(&self, part: &IUIAutomationElement) -> bool {
        // SAFETY: a UI Automation client.
        let same = unsafe {
            (self.automation.ElementFromPoint(middle(part)))
                .and_then(|at| self.automation.CompareElements(&at, part))
        };
        same.is_ok_and(|same| same.as_bool())
    }

    /// The names of the buttons above the days: the month, and two arrows.
    fn heads(&self) -> Vec<IUIAutomationElement> {
        // SAFETY: a UI Automation client.
        unsafe {
            let buttons = VARIANT::from(UIA_ButtonControlTypeId.0);
            let buttons = self
                .automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &buttons)
                .unwrap();
            let all = self
                .element("cal")
                .FindAll(TreeScope_Descendants, &buttons)
                .unwrap();
            (0..all.Length().unwrap())
                .map(|i| all.GetElement(i).unwrap())
                .collect()
        }
    }

    /// What the app says after `at`, but for the focus: another program that
    /// works a control gives it that.
    fn heard_since(&self, at: usize) -> Vec<String> {
        let mut said = self.since(at);
        said.retain(|line| !line.starts_with("focus"));
        said
    }

    /// Exactly `lines`.
    fn heard_lines(&self, what: &str, at: usize, lines: &[&str]) {
        wait(|| self.heard_since(at).len() >= lines.len());
        self.settle();
        let said = self.heard_since(at);
        check(what, said == lines, said);
    }

    /// Answer the dialog, wherever the keyboard is.
    fn says_no(&self) {
        let at = self.mark();
        let dialog = window("Sure?").expect("the dialog");
        // SAFETY: a UI Automation client.
        let done = unsafe {
            (self.automation.ElementFromHandle(dialog))
                .and_then(|dialog| {
                    let no = VARIANT::from("No");
                    let named = self
                        .automation
                        .CreatePropertyCondition(UIA_NamePropertyId, &no)?;
                    dialog.FindFirst(TreeScope_Descendants, &named)
                })
                .and_then(|no| press(&no))
        };
        check("no", done.is_ok(), done);
        self.heard_lines("the answer", at, &["answered Some(0)"]);
    }
}

fn middle(of: &IUIAutomationElement) -> POINT {
    // SAFETY: a plain read.
    let r = unsafe { of.CurrentBoundingRectangle() }.unwrap_or_default();
    POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn is_enabled(of: &IUIAutomationElement) -> bool {
    // SAFETY: a plain read.
    unsafe { of.CurrentIsEnabled() }.is_ok_and(|on| on.as_bool())
}

fn press(of: &IUIAutomationElement) -> windows::core::Result<()> {
    // SAFETY: a UI Automation client.
    unsafe {
        of.GetCurrentPattern(UIA_InvokePatternId)?
            .cast::<IUIAutomationInvokePattern>()?
            .Invoke()
    }
}

pub fn choose() {
    with(view, ROOM, |d| {
        d.look("calendar");
        // SAFETY: a plain query.
        let scale = f64::from(unsafe { GetDpiForWindow(d.hwnd) }) / 96.0;
        let r = d.rect("cal");
        let size = (r.right - r.left, r.bottom - r.top);
        let want = [300.0, 352.0].map(|side| (side * scale).round() as i32);
        check("its size", [size.0, size.1] == want, (size, scale));
        d.has_chosen("the 15th", day(15));
        check("it has a name", d.name("cal") == "Due", d.name("cal"));
        let read = desk::read_tree(d.hwnd.0 as isize).unwrap_or_default();
        let locale = calendar_locale();
        let is_there = |of: &u8| {
            let name = locale.long_date(day(*of));
            read.iter().any(|line| line.1 == name)
        };
        let all = (1..=31).filter(is_there).count();
        check("each day of the month is there", all == 31, all);
        let name = calendar_locale().long_date(day(15));
        let whole = name.contains("15") && name.contains("2027");
        check("by its whole date", whole, name);

        // The pointer, twice on one day.
        let at = d.mark();
        d.click_day(day(20));
        d.heard_lines("a click", at, &["cal 2027-01-20"]);
        d.has_chosen("the 20th", day(20));
        d.until_focus("it has the focus", day(20));
        let at = d.mark();
        d.click_day(day(20));
        std::thread::sleep(Duration::from_millis(700));
        d.click_day(day(20));
        d.heard_lines("and again", at, &[]);
        d.has_chosen("it stays", day(20));
        d.click("before");
        d.until("a button has the focus", || d.focused() == "before");
        d.click_day(day(20));
        d.until_focus("a press on it takes the focus", day(20));

        desk::press(middle(&d.day(day(21))));
        d.until_focus("so does the press alone on another", day(21));
        // Let go beside it: nothing is chosen.
        desk::move_to(middle(&d.element("before")));
        desk::release();
        d.click_day(day(20));
        d.has_chosen("the 20th still", day(20));

        // The keyboard. Return goes on to the default button.
        for (what, keys, lines, shows) in [
            ("Return on it", &[VK_RETURN][..], &["clicked OK"][..], 20),
            ("Space on it", &[VK_SPACE], &[], 20),
            ("the arrows alone", &[VK_RIGHT, VK_DOWN, VK_LEFT], &[], 20),
            (
                "Return there",
                &[VK_RETURN],
                &["cal 2027-01-27", "clicked OK"],
                27,
            ),
            (
                "Space beside it",
                &[VK_LEFT, VK_SPACE],
                &["cal 2027-01-26"],
                26,
            ),
            ("Return again", &[VK_RETURN], &["clicked OK"], 26),
            ("and again", &[VK_RETURN], &["clicked OK"], 26),
        ] {
            let at = d.mark();
            for key in keys {
                d.key(*key);
                d.settle();
            }
            d.heard_lines(what, at, lines);
            d.has_chosen("the day then", day(shows));
        }
        for (key, name) in [(VK_HOME, "Home"), (VK_END, "End"), (VK_NEXT, "Page down")] {
            let at = d.mark();
            d.key(key);
            d.heard_lines(name, at, &[]);
            println!("FOCUS {}", d.day_with_focus());
        }

        // Another program, and what it can do with one that is chosen.
        d.app("value 2027-01-15");
        d.has_chosen("the app writes", day(15));
        let at = d.mark();
        let done = d.select(day(12));
        check("another program chooses", done.is_ok(), done);
        d.heard_lines("it is told", at, &["cal 2027-01-12"]);
        d.has_chosen("the 12th", day(12));
        let at = d.mark();
        let done = d.select(day(12));
        check("the same again", done.is_ok(), done);
        let item = Driver::item_of(&d.day(day(12)));
        // SAFETY: a UI Automation client.
        let done = unsafe { item.RemoveFromSelection() };
        check("it cannot be taken away", done.is_err(), done);
        d.heard_lines("nothing of that is told", at, &[]);
        d.has_chosen("it stays so", day(12));

        // Other months: looked at, which tells nothing, and a day of one chosen.
        let heads = d.heads();
        check("three buttons", heads.len() == 3, heads.len());
        let at = d.mark();
        let next = &heads[2];
        desk::click(middle(next));
        d.until("the next month", || {
            d.day_element(date("2027-03-05")).is_some()
        });
        d.heard_lines("nothing is told", at, &[]);
        check(
            "the value stays",
            !d.words("cal").is_empty(),
            d.words("cal"),
        );
        std::thread::sleep(Duration::from_millis(600));
        let at = d.mark();
        d.click_day(date("2027-02-17"));
        d.heard_lines("a day there", at, &["cal 2027-02-17"]);
        d.has_chosen("the 17th of February", date("2027-02-17"));
        d.look("calendar-february");
        let at = d.mark();
        d.app("value 2030-06-03");
        d.has_chosen("the app writes another year", date("2030-06-03"));
        d.app("value 2030-06-03");
        d.heard_lines(
            "its writes are not told",
            at,
            &["did value 2030-06-03", "did value 2030-06-03"],
        );
        d.print();
    });
}

pub fn limits() {
    with(view, ROOM, |d| {
        d.app("range 2027-01-10 2027-01-20");
        d.has_chosen("the 15th", day(15));
        let can = |of| is_enabled(&d.day(day(of)));
        let saw = [9, 10, 15, 20, 21].map(can);
        check("the days", saw == [false, true, true, true, false], saw);
        d.look("calendar-limits");
        let at = d.mark();
        for of in [9, 21, 31] {
            d.click_day(day(of));
            d.settle();
            let done = d.select(day(of));
            check("one that is ruled out", done.is_err(), done);
        }
        d.heard_lines("is not chosen", at, &[]);
        d.has_chosen("the 15th stays", day(15));
        let at = d.mark();
        d.click_day(day(20));
        d.heard_lines("the last one is", at, &["cal 2027-01-20"]);
        let at = d.mark();
        d.key(VK_RIGHT);
        d.settle();
        d.key(VK_SPACE);
        d.heard_lines("not the one after it, by the keyboard", at, &[]);
        println!("FOCUS {}", d.day_with_focus());
        d.has_chosen("the 20th stays", day(20));

        // The limits leave the chosen day out, and come back.
        d.app("range 2027-01-22 2027-01-26");
        d.has_chosen("outside by now", day(20));
        let saw = [19, 20, 21, 22, 26, 27].map(can);
        let want = [false, false, false, true, true, false];
        check("the days of the new limits", saw == want, saw);
        d.look("calendar-outside");
        let at = d.mark();
        d.click_day(day(20));
        let done = d.select(day(20));
        d.heard_lines("a click on it", at, &[]);
        d.has_chosen("it stays chosen", day(20));
        println!("SELECT IT {done:?}");
        let at = d.mark();
        d.click_day(day(24));
        d.heard_lines("one inside", at, &["cal 2027-01-24"]);
        d.has_chosen("is chosen", day(24));
        check("the old one is ruled out", !can(20), ());
        d.click_day(day(20));
        d.has_chosen("and not chosen again", day(24));

        // The app's value may lie outside.
        d.app("value 2027-01-05");
        d.has_chosen("a value outside", day(5));
        d.app("range 2000-01-01 2099-12-31");
        d.has_chosen("the limits go", day(5));
        check("the others can be chosen", can(9) && can(31), ());
        let at = d.mark();
        d.click_day(day(9));
        d.heard_lines("one of them", at, &["cal 2027-01-09"]);
        d.has_chosen("the 9th", day(9));
    });
}

pub fn dialog() {
    with(view, ROOM, |d| {
        let refused = |what: &str| {
            let at = d.mark();
            let done = d.select(day(20));
            check(&format!("{what}: choose"), done.is_err(), done);
            let enabled = is_enabled(&d.day(day(20)));
            check(&format!("{what}: a day"), !enabled, enabled);
            let heads = d.heads();
            check(&format!("{what}: three buttons"), heads.len() == 3, ());
            for head in &heads {
                let done = press(head);
                check(&format!("{what}: a button"), done.is_err(), done);
            }
            d.heard_lines(&format!("{what}: nothing is told"), at, &[]);
            d.has_chosen(&format!("{what}: the 15th"), day(15));
        };
        let before = Driver::item_of(&d.day(day(21)));
        d.app("ask");
        d.until("the dialog", || window("Sure?").is_some());
        refused("behind a dialog");
        // SAFETY: a UI Automation client.
        let done = unsafe { before.Select() };
        check("nor with what it had before", done.is_err(), done);
        d.says_no();
        d.app("off true");
        refused("disabled");
        let at = d.mark();
        d.click_day(day(20));
        d.settle();
        d.heard_lines("a click while it is disabled", at, &[]);
        d.look("calendar-off");
        d.app("off false");
        d.app("hide true");
        // SAFETY: a UI Automation client.
        let done = unsafe { before.Select() };
        check("hidden", done.is_err(), done);
        d.app("hide false");
        d.has_chosen("it shows again", day(15));
        d.app("ask");
        d.until("another dialog", || window("Sure?").is_some());
        refused("behind a dialog, after it was hidden");
        d.says_no();
        let at = d.mark();
        let done = d.select(day(21));
        check("and then", done.is_ok(), done);
        d.heard_lines("it is chosen", at, &["cal 2027-01-21"]);

        // The app's answer to what came before is a dialog: no choice any more.
        let at = d.mark();
        d.turn_of("asks, day 2027-01-25");
        d.until("the answer is a dialog", || window("Sure?").is_some());
        let mut said = d.since(at);
        said.retain(|line| !line.starts_with("focus"));
        check(
            "the day after it is not told",
            said == ["clicked asks"],
            said,
        );
        d.has_chosen("and is put back", day(21));
        d.says_no();
        d.has_chosen("also afterwards", day(21));
    });
}

pub fn writes() {
    with(view, ROOM, |d| {
        let heard = |at| d.heard_since(at);
        // The app writes while a day waits to be told: the user's is later.
        let at = d.mark();
        d.turn_of("write, day 2027-01-20");
        let said = heard(at);
        let want = ["clicked write", "cal 2027-01-20"];
        check("a write, then a day", said == want, said);
        d.has_chosen("the day", day(20));
        let at = d.mark();
        d.turn_of("day 2027-01-22, write");
        let said = heard(at);
        let want = ["cal 2027-01-22", "clicked write"];
        check("a day, then a write", said == want, said);
        d.has_chosen("what was written", day(10));
        // Two days in one turn.
        let at = d.mark();
        d.turn_of("day 2027-01-22, day 2027-01-23");
        let said = heard(at);
        check("two days", said.last().unwrap() == "cal 2027-01-23", said);
        d.has_chosen("the last", day(23));
        // The app answers a day with another one, or with the one before.
        for (answer, shows) in [(21, day(21)), (21, day(21)), (19, day(19))] {
            *ANSWER.lock().unwrap() = Some(format!("value {}", day(answer)));
            let at = d.mark();
            d.click_day(day(13));
            d.heard_lines("a click", at, &["cal 2027-01-13"]);
            d.has_chosen("the app's answer", shows);
        }
        // Limits that leave out the day that was just chosen.
        *ANSWER.lock().unwrap() = Some("range 2027-01-01 2027-01-10".into());
        let at = d.mark();
        d.click_day(day(14));
        d.heard_lines("another", at, &["cal 2027-01-14"]);
        d.has_chosen("outside the new limits", day(14));
        d.app("range 2000-01-01 2099-12-31");
        // The app writes the day that is being pressed.
        let at = d.mark();
        let on = middle(&d.day(day(6)));
        desk::press(on);
        d.settle();
        d.app("value 2027-01-06");
        desk::release();
        d.heard_lines("a press on what is written", at, &["did value 2027-01-06"]);
        d.has_chosen("it stays chosen", day(6));
        d.click_day(day(7));
        d.has_chosen("the next one", day(7));
    });
}

/// What another process hears of the days: one that is chosen never goes off.
pub fn told() {
    with(view, ROOM, |d| {
        let mut client = listener(d.hwnd);
        let name = |of| calendar_locale().long_date(day(of));
        let events = [
            UIA_SelectionItem_ElementSelectedEventId,
            UIA_SelectionItem_ElementAddedToSelectionEventId,
            UIA_SelectionItem_ElementRemovedFromSelectionEventId,
        ];
        let count = |of: u8| {
            let property = heard(&format!(
                "{} {}",
                name(of),
                UIA_SelectionItemIsSelectedPropertyId.0
            ));
            let events = events.map(|event| heard(&format!("{} event {}", name(of), event.0)));
            (property, events)
        };
        d.click_day(day(20));
        let heard = wait(|| count(20) != (0, [0; 3]));
        check("a click is heard of", heard, count(20));
        d.settle();
        std::thread::sleep(Duration::from_millis(300));
        let before = count(20);
        println!("HEARD OF THE 15TH {:?}", count(15));
        std::thread::sleep(Duration::from_millis(700));
        d.click_day(day(20));
        d.settle();
        d.key(VK_RETURN);
        d.settle();
        d.key(VK_SPACE);
        d.settle();
        let done = d.select(day(20));
        check("another program chooses it", done.is_ok(), done);
        std::thread::sleep(Duration::from_millis(300));
        check("nothing more", count(20) == before, (before, count(20)));
        drop(client.stdin.take());
        let done = client.wait();
        check("the listener ends", done.is_ok(), done);
    });
}

pub fn ends() {
    with(view, ROOM, |d| {
        d.app("range 0001-01-01 9999-12-31");
        for text in [
            "0001-01-01",
            "1582-10-10",
            "1600-02-29",
            "1900-03-01",
            "9999-12-31",
            "2027-01-31",
        ] {
            d.app(&format!("value {text}"));
            d.has_chosen(text, date(text));
        }
        for (from, to) in [
            ("0001-01-01", "0001-01-02"),
            ("9999-12-31", "9999-12-30"),
            ("1582-10-04", "1582-10-05"),
        ] {
            d.app(&format!("value {from}"));
            let at = d.mark();
            d.click_day(date(to));
            d.heard_lines(to, at, &[&format!("cal {}", date(to))]);
            d.has_chosen("its neighbour", date(to));
        }
        d.look("calendar-ends");
    });
}

fn more() -> View {
    let (maybe, late) = (signal(None::<Date>), signal(day(15)));
    let at = DateTime::new(day(15), Time::new(9, 30, 0).unwrap());
    let starts = signal(at);
    Row::new()
        .padding(20.0)
        .spacing(20.0)
        .align(Align::Start)
        .child(
            DatePicker::optional(maybe)
                .style(DatePickerStyle::Calendar)
                .on_change(|to| say(format!("maybe {to:?}")))
                .test_id("maybe"),
        )
        .child(
            DateTimePicker::new(starts)
                .style(DatePickerStyle::Calendar)
                .on_change(|to| say(format!("starts {to}")))
                .test_id("starts"),
        )
        .child(
            DatePicker::new(late)
                .style(DatePickerStyle::Calendar)
                .commit(DateCommit::OnEnd)
                .on_change(|to| say(format!("late {}", to.unwrap())))
                .test_id("cal"),
        )
        .child(plain("OK").role(ButtonRole::Default))
        .into()
}

pub fn others() {
    with(more, (1120.0, 480.0), |d| {
        d.look("calendar-more");
        // The one with a time keeps it.
        let twentieth = || find_day(&d.automation, &d.element("starts"), day(20));
        d.until("the one with a time", || twentieth().is_ok());
        let at = d.mark();
        desk::click(middle(&twentieth().unwrap()));
        d.ends("it keeps its time", at, &["starts 2027-01-20T09:30:00"]);
        // The one that tells at its end: Return ends it, and so does leaving.
        let at = d.mark();
        d.click_day(day(20));
        d.settle();
        d.click_day(day(21));
        d.heard_lines("nothing before its end", at, &[]);
        d.key(VK_RETURN);
        d.heard_lines("Return", at, &["late 2027-01-21", "clicked OK"]);
        let at = d.mark();
        d.click_day(day(22));
        d.settle();
        d.click("OK");
        let lines = ["late 2027-01-22", "clicked OK"];
        d.heard_lines("leaving it", at, &lines);
        d.print();
    });
}

/// One in a window that is smaller than it is, and asked to be narrower.
fn cut() -> View {
    let state = state();
    Column::new()
        .padding(20.0)
        .align(Align::Start)
        .child(picker(state).width(200.0))
        .into()
}

pub fn looks() {
    let ground = |look| {
        let window = Window::new("Content", view).size(ROOM.0, ROOM.1);
        App::new().window(window.appearance(look))
    };
    let (light, dark) = (WindowAppearance::Light, WindowAppearance::Dark);
    let drive = |name: &'static str| -> fn(&Driver) {
        match name {
            "light" => |d| seen(d, "light"),
            "dark" => |d| seen(d, "dark"),
            _ => |d| seen(d, "contrast"),
        }
    };
    for (look, name) in [(light, "light"), (dark, "dark")] {
        let backend = WinUiBackend::new().keep_runtime();
        let done = run(ground(look), backend, drive(name));
        check("the app ends well", done.is_ok(), done);
    }
    let window = Window::new("Content", cut).size(260.0, 300.0);
    let backend = WinUiBackend::new().keep_runtime();
    let done = run(App::new().window(window), backend, |d| {
        d.look("calendar-cut");
        // SAFETY: a plain query.
        let scale = f64::from(unsafe { GetDpiForWindow(d.hwnd) }) / 96.0;
        // What another program is told is only what shows, so by a day's place.
        let r = d.rect("cal");
        println!("CUT {:?}", (scale, r));
    });
    check("the app ends well", done.is_ok(), done);
    let on = desk::high_contrast(true);
    println!("CONTRAST {on:?}");
    std::thread::sleep(Duration::from_millis(1500));
    let backend = WinUiBackend::new().keep_runtime();
    let done = run(ground(light), backend, drive("contrast"));
    println!("CONTRAST {:?}", desk::high_contrast(false));
    check("the app ends well", done.is_ok(), done);
    let ended = Runtime::end();
    check("WinUI ends", ended.is_ok(), ended);
}

/// Limits, the focus on a day, and the years.
fn seen(d: &Driver, name: &str) {
    d.app("range 2027-01-10 2027-01-27");
    d.click_day(day(20));
    d.settle();
    d.key(VK_RIGHT);
    d.until_focus("the arrow goes on from the click", day(21));
    std::thread::sleep(Duration::from_millis(400));
    d.look(&format!("calendar-{name}"));
    d.app("value 2027-01-05");
    d.click("before");
    d.settle();
    std::thread::sleep(Duration::from_millis(400));
    d.look(&format!("calendar-{name}-outside"));
    d.app("off true");
    std::thread::sleep(Duration::from_millis(400));
    d.look(&format!("calendar-{name}-off"));
    d.app("off false");
    let _ = press(&d.heads()[0]);
    std::thread::sleep(Duration::from_millis(900));
    d.look(&format!("calendar-{name}-year"));
}

/// What another program finds at a place, and around it.
pub fn point() {
    with(view, ROOM, |d| {
        let days = [1, 15, 20, 31].map(day);
        d.finds("the month", &days);
        // SAFETY: a UI Automation client.
        let same = unsafe {
            let at = d.automation.ElementFromPoint(middle(&d.day(day(20))));
            at.and_then(|at| d.automation.CompareElements(&at, &d.day(day(20))))
        };
        let is_same = same.as_ref().is_ok_and(|same| same.as_bool());
        check("it is the day that a search finds", is_same, same);
        // SAFETY: a UI Automation client.
        let (before, after, above) = unsafe {
            let walker = d.automation.RawViewWalker().unwrap();
            let twentieth = d.day(day(20));
            let name = |of: windows::core::Result<IUIAutomationElement>| {
                of.and_then(|it| it.CurrentName()).map(|it| it.to_string())
            };
            let (scrolls, _) = d.scroll_of(day(20));
            (
                name(walker.GetPreviousSiblingElement(&twentieth)),
                name(walker.GetNextSiblingElement(&twentieth)),
                walker
                    .GetParentElement(&scrolls)
                    .and_then(|it| it.CurrentName())
                    .map(|it| it.to_string()),
            )
        };
        let long = |of| Ok(calendar_locale().long_date(day(of)));
        check("the day before it", before == long(19), before);
        check("the day after it", after == long(21), after);
        check("the calendar above", above == Ok("Due".into()), above);
        let heads = d.heads();
        for head in &heads {
            // SAFETY: a plain read.
            let name = unsafe { head.CurrentName() }.unwrap_or_default();
            let found = d.name_at(middle(head));
            check("a button above", name == *found, found);
        }

        d.app("range 2027-01-10 2027-01-20");
        d.finds("ruled out", &[day(9), day(21)]);
        d.app("range 2000-01-01 2099-12-31");
        d.app("off true");
        d.finds("disabled", &days);
        d.app("off false");
        d.app("hide true");
        d.app("hide false");
        d.finds("after it was hidden", &days);
        d.app("value 2027-06-10");
        d.finds("another month", &[date("2027-06-01"), date("2027-06-30")]);

        // The months of the year, and back.
        let year = press(&d.heads()[0]);
        check("the year", year.is_ok(), year);
        let gone = wait(|| d.day_element(date("2027-06-10")).is_none());
        check("no days in it", gone, ());
        // They grow into their places. The control has a row more on each side.
        let are_there = || {
            let (all, shown) = d.months();
            (16..=24).contains(&all) && shown.len() == 16 && shown.iter().all(|it| d.is_found(it))
        };
        let there = wait(are_there);
        let (all, shown) = d.months();
        let is_so = there && all <= 24;
        check("the months are at their places", is_so, (all, shown.len()));
        // SAFETY: a UI Automation client.
        let sixth = unsafe { d.automation.ElementFromPoint(middle(&shown[5])) };
        let opens = sixth.and_then(|sixth| press(&sixth));
        check("one opens", opens.is_ok(), opens);
        let opened = || {
            let mut all = (1..=12).map(|m| Date::new(2027, m, 15).unwrap());
            all.find(|date| d.day_element(*date).is_some())
        };
        wait(|| opened().is_some());
        let opened = opened().expect("a month of the year");
        d.finds("back from the year", &[opened]);

        // What scrolls is no more there for other programs than the days.
        d.app("value 2027-01-15");
        d.has_chosen("January again", day(15));
        let (_, scrolls) = d.scroll_of(day(15));
        // SAFETY: a UI Automation client.
        let (to, at) = unsafe {
            let down = || scrolls.SetScrollPercent(UIA_ScrollPatternNoScroll, 50.0);
            let at = || scrolls.CurrentVerticalScrollPercent().unwrap();
            let before = at();
            d.app("ask");
            d.until("the dialog", || window("Sure?").is_some());
            let refused = down();
            d.settle();
            let after = at();
            d.says_no();
            (refused, (before, after))
        };
        check("no scrolling behind a dialog", to.is_err(), to);
        check("it stays where it was", at.0 == at.1, at);
    });
}
