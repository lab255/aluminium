//! Native tests for the user's locale (`locale.rs`) and the drawn date
//! picker that follows it. Clicks and keys on the picker are the `date-*`
//! conformance scenarios'.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::metrics::{DateOrder, HourCycle, Weekday};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Date, WidgetId, WidgetKind, WindowId};
use aluminium_core::{DatePicker, DatePickerStyle};

use std::time::Duration;

use super::driver::Win32TestDriver;
use super::locale;
use super::tests::{serial, start, window, SETTLE};

use windows::core::w;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_SETTINGCHANGE};

/// Puts the user's own locale back, whatever the test does.
struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        locale::simulate(None);
    }
}

fn day(text: &str) -> Date {
    text.parse().unwrap()
}

#[test]
fn a_locale_is_what_windows_says() {
    let _restore = Restore;
    let mut wrong = Vec::new();
    for (name, first, order, separator, cycle, long, month) in [
        (
            "de-DE",
            Weekday::Monday,
            DateOrder::DayMonthYear,
            '.',
            HourCycle::H24,
            "5. Dezember 2026",
            "Dezember 2026",
        ),
        (
            "en-US",
            Weekday::Sunday,
            DateOrder::MonthDayYear,
            '/',
            HourCycle::H12,
            "December 5, 2026",
            "December 2026",
        ),
        (
            "ar-EG",
            Weekday::Saturday,
            DateOrder::DayMonthYear,
            '/',
            HourCycle::H12,
            "05 ديسمبر, 2026",
            "ديسمبر, 2026",
        ),
        // The month beside a day and on its own are two words.
        (
            "ru-RU",
            Weekday::Monday,
            DateOrder::DayMonthYear,
            '.',
            HourCycle::H24,
            "5 декабря 2026 г.",
            "Декабрь 2026",
        ),
    ] {
        locale::simulate(Some(name));
        let l = locale::current();
        assert_eq!(l.language, name);
        assert_eq!(l.first_weekday, first, "{name}");
        assert_eq!(l.date_order, order, "{name}");
        assert_eq!(l.date_separator, separator, "{name}");
        assert_eq!(l.hour_cycle, cycle, "{name}");
        // Spaces and commas differ between versions of Windows, and case
        // between a month's two names.
        let plain = |s: String| {
            s.replace(['\u{202f}', '\u{a0}'], " ")
                .replace(['،', ','], "")
                .to_lowercase()
        };
        let date = day("2026-12-05");
        for (got, expected) in [(l.long_date(date), long), (l.month_and_year(date), month)] {
            if plain(got.clone()) != plain(expected.into()) {
                wrong.push(format!("{name}: {got:?}, not {expected:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_time_is_the_users() {
    // SAFETY: a plain query.
    let system = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let now = locale::now().expect("a time");
    let minutes = |d: u16, h: u16, m: u16| (i32::from(d) * 24 + i32::from(h)) * 60 + i32::from(m);
    let ours = minutes(
        now.date.day.into(),
        now.time.hour.into(),
        now.time.minute.into(),
    );
    let theirs = minutes(system.wDay, system.wHour, system.wMinute);
    assert!((0..=1).contains(&(ours - theirs)), "{now}");
}

/// Every label's text and its left edge on the screen.
fn labels(driver: &Win32TestDriver) -> Vec<(i32, String)> {
    let shared = driver.session().shared.clone();
    let hwnds: Vec<_> = {
        let st = shared.state.borrow();
        st.widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Label)
            .map(|(id, w)| (*id, w.hwnd))
            .collect()
    };
    let mut found: Vec<(i32, String)> = hwnds
        .into_iter()
        .filter_map(|(id, hwnd)| {
            let mut rect = windows::Win32::Foundation::RECT::default();
            // SAFETY: a live window of this thread, and a valid rectangle.
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rect).ok()?;
            }
            let text = driver.snapshot(WidgetId(id))?.text?;
            Some((rect.left, text))
        })
        .collect();
    found.sort();
    found
}

/// What Windows sends each top-level window when Region settings change.
fn region_changed(driver: &mut Win32TestDriver) {
    let hwnd = driver.session().shared.shell_state().broadcast_hwnd;
    let area = w!("intl");
    // SAFETY: a live window of this thread; the area is a static string.
    unsafe {
        SendMessageW(
            hwnd,
            WM_SETTINGCHANGE,
            Some(WPARAM(0)),
            Some(LPARAM(area.as_ptr() as isize)),
        );
    }
    driver.pump(SETTLE);
}

#[test]
fn the_calendar_follows_a_changed_locale() {
    let _serial = serial();
    let _restore = Restore;
    locale::simulate(Some("en-US"));
    let mut driver = start(window(|| {
        let date = signal(day("2026-03-05"));
        Column::new()
            .padding(12.0)
            .gap(8.0)
            .child(DatePicker::new(date))
            .child(DatePicker::new(date).style(DatePickerStyle::Calendar))
            .into()
    }));
    let has = |driver: &Win32TestDriver, text: &str| labels(driver).iter().any(|(_, t)| t == text);
    let left = |driver: &Win32TestDriver, text: &str| {
        labels(driver)
            .into_iter()
            .find(|(_, t)| t == text)
            .unwrap_or_else(|| panic!("no {text:?}"))
            .0
    };
    assert!(has(&driver, "March 2026"));
    assert!(left(&driver, "03") < left(&driver, "05"), "month first");

    locale::simulate(Some("de-DE"));
    region_changed(&mut driver);
    assert!(has(&driver, "März 2026"));
    assert!(left(&driver, "05") < left(&driver, "03"), "day first");
    let german = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
    let headings: Vec<String> = labels(&driver)
        .into_iter()
        .map(|(_, t)| t)
        .filter(|t| german.contains(&t.as_str()))
        .collect();
    assert_eq!(headings, german);

    locale::simulate(Some("ar-EG"));
    region_changed(&mut driver);
    let l = locale::current();
    assert!(has(&driver, &l.month_and_year(day("2026-03-05"))));

    // The same settings again change nothing on screen.
    let before = labels(&driver);
    region_changed(&mut driver);
    assert_eq!(labels(&driver), before);
}

/// An app with no date picker never reads the locale, at its start or
/// when the Region settings change; one with a picker reads it again then.
#[test]
fn the_locale_is_read_only_for_a_picker() {
    let _serial = serial();
    let _restore = Restore;
    locale::simulate(Some("en-US"));
    let shown = signal(false);
    let reads = locale::reads();
    let mut driver = start(window(move || {
        let date = signal(day("2026-03-05"));
        Column::new()
            .padding(12.0)
            .child(Text::new("No picker"))
            .child(aluminium_core::view::show(
                move || shown.get(),
                move || DatePicker::new(date).into(),
            ))
            .into()
    }));
    region_changed(&mut driver);
    assert_eq!(locale::reads(), reads, "read without a picker");
    shown.set(true);
    driver.pump(SETTLE);
    let with_picker = locale::reads();
    assert!(with_picker > reads, "the picker reads it");
    region_changed(&mut driver);
    assert!(locale::reads() > with_picker, "and again when it changes");
}

/// A typed day past the last one stays while the focus is in the field and
/// is put back when it leaves, in the order this platform reports a move of
/// the focus.
#[test]
fn a_typed_day_is_clamped_when_the_focus_leaves() {
    let _serial = serial();
    let mut driver = start(window(move || {
        let due = signal(day("2024-10-16"));
        let handle = FocusHandle::new();
        let to = handle.clone();
        let german = CalendarLocale::default().with_short_date("dd.MM.yyyy");
        Column::new()
            .padding(20.0)
            .gap(8.0)
            .child(Button::new("Date").on_click(move || to.focus()))
            .child(
                DatePicker::new(due)
                    .range(day("2024-10-07")..=day("2024-10-25"))
                    .locale(german)
                    .focus_handle(&handle),
            )
            .child(TextInput::new().placeholder("Elsewhere"))
            .child(Text::dynamic(move || format!("due {}", due.get())))
            .into()
    }));
    let find = |driver: &Win32TestDriver, kind: WidgetKind| {
        ids(driver)
            .into_iter()
            .find(|id| driver.snapshot(*id).is_some_and(|s| s.kind == kind))
            .unwrap()
    };
    let window = WindowId(1);
    let has = |driver: &Win32TestDriver, text: &str| labels(driver).iter().any(|(_, t)| t == text);
    // The button puts the focus in the date's first segment, the day.
    let button = find(&driver, WidgetKind::Button);
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    for digit in ['3', '0'] {
        driver
            .send_key(window, Key::Character(digit), Modifiers::NONE)
            .unwrap();
    }
    driver.run_for(Duration::from_millis(100));
    // The day is full, so the focus is on the month now, still in the field.
    assert!(has(&driver, "30"));
    assert!(has(&driver, "due 2024-10-16"), "not while in the field");
    let input = find(&driver, WidgetKind::TextInput);
    driver.perform(input, NativeAction::Focus);
    driver.run_for(Duration::from_millis(100));
    assert!(has(&driver, "due 2024-10-25"));
}

fn ids(driver: &Win32TestDriver) -> Vec<WidgetId> {
    let shared = driver.session().shared.clone();
    let ids = shared
        .state
        .borrow()
        .widgets
        .keys()
        .copied()
        .collect::<Vec<_>>();
    ids.into_iter().map(WidgetId).collect()
}

/// A day that cannot be chosen is unavailable to UI Automation and still
/// reached with the arrows; the field's group has the date as its value.
#[test]
fn an_unavailable_day_is_disabled_and_reachable() {
    let _serial = serial();
    let mut driver = start(window(move || {
        let due = signal(day("2026-03-05"));
        Column::new()
            .padding(12.0)
            .gap(8.0)
            .child(
                DatePicker::new(due)
                    .until(day("2026-03-06"))
                    .locale(CalendarLocale::default()),
            )
            .child(
                DatePicker::new(due)
                    .until(day("2026-03-06"))
                    .locale(CalendarLocale::default())
                    .style(DatePickerStyle::Calendar),
            )
            .into()
    }));
    let tree = driver.a11y_tree().unwrap();
    let line = |name: &str| {
        tree.lines()
            .find(|l| l.contains(&format!("{name:?}")))
            .unwrap_or_else(|| panic!("no {name:?} in\n{tree}"))
            .to_owned()
    };
    assert!(line("7 March 2026").contains(" disabled"), "{tree}");
    assert!(!line("6 March 2026").contains(" disabled"), "{tree}");
    assert!(
        tree.lines()
            .any(|l| l.trim_start().starts_with("group") && l.contains("value=\"5 March 2026\"")),
        "{tree}"
    );
    let day_named = |driver: &Win32TestDriver, name: &str| {
        let st = driver.session().shared.state.borrow();
        let found = st
            .widgets
            .iter()
            .find(|(_, w)| w.a11y.label == name)
            .map(|(id, _)| WidgetId(*id));
        found.unwrap_or_else(|| panic!("no {name:?}"))
    };
    // The chosen day is the calendar's Tab stop: from it to the 6th, the
    // last that can be chosen, and on to the 7th.
    let five = day_named(&driver, "5 March 2026");
    driver.perform(five, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(five), "the 5th has the focus");
    for (to, name) in [(6, "6 March 2026"), (7, "7 March 2026")] {
        driver
            .send_key(WindowId(1), Key::ArrowRight, Modifiers::NONE)
            .unwrap();
        driver.pump(SETTLE);
        let want = day_named(&driver, name);
        assert_eq!(driver.focused(), Some(want), "the arrow reaches the {to}th");
    }
}

// ---- Ranges an assistive client adjusts ----------------------------------------

#[path = "../../../../tests/native/adjustable.rs"]
mod adjustable;
#[path = "../../../../tests/native/own_name.rs"]
mod own_name;
#[path = "../../../../tests/native/pressable.rs"]
mod pressable;

#[path = "../../../../tests/native/color_picker.rs"]
mod color_picker;

/// A UI Automation client.
struct Client {
    driver: Win32TestDriver,
    automation: windows::Win32::UI::Accessibility::IUIAutomation,
}

impl Client {
    /// A client of `app`, run as a background app: its windows never
    /// activate or take the foreground.
    fn start(app: App) -> Self {
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
        use windows::Win32::UI::Accessibility::CUIAutomation;
        let driver = start(app.activation_policy(ActivationPolicy::Prohibited));
        // SAFETY: standard in-process activation.
        let automation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.expect("UIA");
        Self { driver, automation }
    }

    fn pattern<T: windows::core::Interface>(
        &self,
        id: WidgetId,
        pattern: windows::Win32::UI::Accessibility::UIA_PATTERN_ID,
    ) -> Option<T> {
        let hwnd = self.driver.hwnd(id)?;
        // SAFETY: COM calls on live objects of this thread.
        unsafe {
            let element = self.automation.ElementFromHandle(hwnd).ok()?;
            element.GetCurrentPatternAs(pattern).ok()
        }
    }

    fn range(
        &self,
        id: WidgetId,
    ) -> Option<windows::Win32::UI::Accessibility::IUIAutomationRangeValuePattern> {
        self.pattern(
            id,
            windows::Win32::UI::Accessibility::UIA_RangeValuePatternId,
        )
    }
}

impl adjustable::Assistive for Client {
    fn find(&self, test_id: &str) -> Option<WidgetId> {
        let st = self.driver.session().shared.state.borrow();
        let mut widgets = st.widgets.iter();
        let found = widgets.find(|(_, w)| w.a11y.identifier == test_id)?;
        Some(WidgetId(*found.0))
    }

    fn read(&self, id: WidgetId) -> adjustable::Reading {
        use windows::Win32::UI::Accessibility::{IUIAutomationValuePattern, UIA_ValuePatternId};
        let range = self.range(id).expect("RangeValue");
        let value: Option<IUIAutomationValuePattern> = self.pattern(id, UIA_ValuePatternId);
        // SAFETY: COM calls on live objects of this thread.
        unsafe {
            adjustable::Reading {
                value: range.CurrentValue().expect("Value"),
                min: range.CurrentMinimum().expect("Minimum"),
                max: range.CurrentMaximum().expect("Maximum"),
                words: value.map(|v| v.CurrentValue().expect("the words").to_string()),
            }
        }
    }

    fn set(&mut self, id: WidgetId, value: f64) -> bool {
        // SAFETY: as above.
        let set = self
            .range(id)
            .is_some_and(|range| unsafe { range.SetValue(value) }.is_ok());
        self.driver.pump(SETTLE);
        set
    }

    /// A client steps by `SmallChange`, within the limits it reads: UIA
    /// refuses a value outside them.
    fn step(&mut self, id: WidgetId, up: bool, by: f64) -> bool {
        let Some(range) = self.range(id) else {
            return false;
        };
        // SAFETY: as above.
        let small = unsafe { range.CurrentSmallChange() }.expect("SmallChange");
        assert_eq!(small, by, "the step");
        let now = adjustable::Assistive::read(self, id);
        let to = now.value + if up { small } else { -small };
        self.set(id, to.clamp(now.min, now.max))
    }

    fn settable(&self, id: WidgetId) -> Option<bool> {
        let range = self.range(id);
        // SAFETY: as above.
        Some(range.is_some_and(|r| !unsafe { r.CurrentIsReadOnly() }.expect("it says").as_bool()))
    }

    fn shows(&mut self, text: &str) -> bool {
        self.driver.pump(SETTLE);
        let ids = self.driver.widgets();
        ids.into_iter()
            .any(|id| self.driver.snapshot(id).and_then(|s| s.text).as_deref() == Some(text))
    }
}

impl own_name::Named for Client {
    fn find(&self, test_id: &str) -> Option<WidgetId> {
        adjustable::Assistive::find(self, test_id)
    }

    fn name(&self, id: WidgetId, _: &str) -> String {
        let hwnd = self.driver.hwnd(id).expect("a window");
        // SAFETY: COM calls on live objects of this thread.
        unsafe {
            let element = self.automation.ElementFromHandle(hwnd).expect("an element");
            element.CurrentName().expect("Name").to_string()
        }
    }

    fn apply(&mut self, mutations: Vec<aluminium_core::protocol::Mutation>) {
        let applied = self.driver.apply_mutations(mutations);
        applied.expect("the backend takes them");
        self.driver.pump(SETTLE);
    }
}

/// An `AccessibilityLabel` cleared in place leaves the name UI Automation
/// has for the control.
#[test]
fn a_control_has_its_own_name_back_when_the_app_stops_naming_it() {
    let _serial = serial();
    let _com = super::util::ComGuard::init();
    own_name::run(&mut Client::start(own_name::app()));
}

/// An ops client's `Surface` that can be pressed is called by the text it
/// shows, whatever kind of text that is, and follows it.
#[test]
fn an_ops_clients_pressable_surface_is_named_by_the_text_it_shows() {
    let _serial = serial();
    let _com = super::util::ComGuard::init();
    pressable::run(&mut Client::start(pressable::app()), |client, ops| {
        client.driver.core().apply_ops(&ops).expect("the ops");
        let batch = client.driver.core().flush();
        own_name::Named::apply(client, batch);
    });
}

/// A clickable surface the app has not named is called by the text it
/// shows now, without what is hidden; one with no text has no name, not
/// that of the label beside it, and neither has a group that takes clicks
/// for its parts. The dump leaves the made-up name out, as
/// the reference has none.
#[test]
fn an_unnamed_clickable_surface_is_called_by_the_text_inside_it() {
    use own_name::Named;
    let _serial = serial();
    let _com = super::util::ComGuard::init();
    let (what, secret) = (signal("Report"), signal(true));
    let mut client = Client::start(window(move || {
        let card = Column::new()
            .child(Text::dynamic(move || what.get().to_string()))
            .child(Text::new("secret").a11y_hidden(true))
            .child(Text::new("gone").hidden(move || !secret.get()))
            .child(Row::new().child(Text::new("Ready & waiting")));
        Column::new()
            .child(Surface::new().on_click(|| {}).test_id("card").child(card))
            .child(Text::new("Beside"))
            .child(
                Surface::new()
                    .on_click(|| {})
                    .width(20.0)
                    .height(20.0)
                    .test_id("bare"),
            )
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Group)
                    .on_click(|| {})
                    .test_id("group")
                    .child(Text::new("Not a button")),
            )
            .into()
    }));
    let id = |client: &Client, at: &str| Named::find(client, at).expect(at);
    let (card, bare, group) = (
        id(&client, "card"),
        id(&client, "bare"),
        id(&client, "group"),
    );
    assert_eq!(client.name(card, ""), "Report gone Ready & waiting");
    assert_eq!(client.name(bare, ""), "");
    assert_eq!(client.name(group, ""), "");
    let ui = client.driver.core().handle();
    ui.setter(&what).set("Plan");
    ui.setter(&secret).set(false);
    client.driver.pump(SETTLE);
    assert_eq!(client.name(card, ""), "Plan Ready & waiting");
    let tree = client.driver.a11y_tree().expect("the dump");
    assert!(tree.contains("button id=\"card\""), "{tree}");
}

/// A client that listens to an unnamed clickable surface hears its name
/// change when the text inside changes, or a label is hidden, shown, added
/// or taken away; not when the name stays what it was. Through UI Automation
/// and through MSAA (a WinEvent of the surface's own window).
#[test]
fn a_listening_client_hears_a_surfaces_name_change_with_its_text() {
    use own_name::Named;
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};
    use windows::core::{implement, Ref};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        IUIAutomationElement, IUIAutomationPropertyChangedEventHandler,
        IUIAutomationPropertyChangedEventHandler_Impl, SetWinEventHook, TreeScope_Element,
        UIA_NamePropertyId, UnhookWinEvent, HWINEVENTHOOK, UIA_PROPERTY_ID,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EVENT_OBJECT_NAMECHANGE, OBJID_CLIENT, WINEVENT_OUTOFCONTEXT,
    };

    #[implement(IUIAutomationPropertyChangedEventHandler)]
    struct Names(Arc<Mutex<Vec<String>>>);
    impl IUIAutomationPropertyChangedEventHandler_Impl for Names_Impl {
        fn HandlePropertyChangedEvent(
            &self,
            _sender: Ref<IUIAutomationElement>,
            property: UIA_PROPERTY_ID,
            new: &VARIANT,
        ) -> windows::core::Result<()> {
            assert_eq!(property, UIA_NamePropertyId);
            // SAFETY: a name is a string.
            let name = unsafe { new.Anonymous.Anonymous.Anonymous.bstrVal.to_string() };
            self.0.lock().unwrap().push(name);
            Ok(())
        }
    }
    thread_local! {
        /// The windows whose client object got another name.
        static RENAMED: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    }
    unsafe extern "system" fn renamed(
        _: HWINEVENTHOOK,
        _: u32,
        hwnd: HWND,
        object: i32,
        _: i32,
        _: u32,
        _: u32,
    ) {
        if object == OBJID_CLIENT.0 {
            RENAMED.with(|r| r.borrow_mut().push(hwnd.0 as isize));
        }
    }

    let _serial = serial();
    let _com = super::util::ComGuard::init();
    let (what, more, extra, quiet) = (signal("Report"), signal(true), signal(false), signal("a"));
    let mut client = Client::start(window(move || {
        let card = Column::new()
            .child(Text::dynamic(move || what.get().to_string()))
            .child(Column::new().child(Text::new("more").hidden(move || !more.get())))
            .child(aluminium_core::view::show(
                move || extra.get(),
                || Text::new("extra").into(),
            ))
            .child(Text::dynamic(move || quiet.get().to_string()).a11y_hidden(true));
        Surface::new()
            .on_click(|| {})
            .test_id("card")
            .child(card)
            .into()
    }));
    let card = Named::find(&client, "card").expect("the card");
    let hwnd = client.driver.hwnd(card).expect("a window");
    let heard = Arc::new(Mutex::new(Vec::new()));
    let handler: IUIAutomationPropertyChangedEventHandler = Names(heard.clone()).into();
    // SAFETY: COM calls on live objects of this thread; a hook on this
    // thread, called while it pumps, and removed below.
    let hook = unsafe {
        let element = client.automation.ElementFromHandle(hwnd).expect("element");
        client
            .automation
            .AddPropertyChangedEventHandlerNativeArray(
                &element,
                TreeScope_Element,
                None,
                &handler,
                &[UIA_NamePropertyId],
            )
            .expect("listen");
        SetWinEventHook(
            EVENT_OBJECT_NAMECHANGE,
            EVENT_OBJECT_NAMECHANGE,
            None,
            Some(renamed),
            std::process::id(),
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    assert!(!hook.is_invalid());
    let ui = client.driver.core().handle();
    /// What it is, the change, and the name heard.
    type Step<'a> = (&'a str, Box<dyn Fn() + 'a>, Option<&'a str>);
    let steps: [Step; 7] = [
        (
            "text",
            Box::new(|| ui.setter(&what).set("Plan")),
            Some("Plan more"),
        ),
        (
            "hide",
            Box::new(|| ui.setter(&more).set(false)),
            Some("Plan"),
        ),
        ("silent text", Box::new(|| ui.setter(&quiet).set("b")), None),
        (
            "add",
            Box::new(|| ui.setter(&extra).set(true)),
            Some("Plan extra"),
        ),
        (
            "take away",
            Box::new(|| ui.setter(&extra).set(false)),
            Some("Plan"),
        ),
        (
            "show",
            Box::new(|| ui.setter(&more).set(true)),
            Some("Plan more"),
        ),
        (
            "another silent text",
            Box::new(|| ui.setter(&quiet).set("c")),
            None,
        ),
    ];
    for (step, change, name) in steps {
        heard.lock().unwrap().clear();
        RENAMED.with(|r| r.borrow_mut().clear());
        change();
        client.driver.run_for(Duration::from_millis(300));
        let names = std::mem::take(&mut *heard.lock().unwrap());
        let windows = RENAMED.with(|r| r.take());
        let own = windows.iter().filter(|w| **w == hwnd.0 as isize).count();
        assert_eq!(own, usize::from(name.is_some()), "{step}: MSAA");
        let expected: Vec<String> = name.iter().map(|n| n.to_string()).collect();
        assert_eq!(names, expected, "{step}: UI Automation");
        if let Some(name) = name {
            assert_eq!(client.name(card, ""), name, "{step}");
        }
    }
    // SAFETY: as above.
    unsafe {
        let _ = UnhookWinEvent(hook);
        let _ = client.automation.RemoveAllEventHandlers();
    }
}

/// A client that listens hears each part of a range that changes, and nothing of
/// the others: its limits, its steps and its value.
#[test]
fn a_listening_client_hears_a_ranges_limits_and_steps() {
    use adjustable::Assistive as _;
    use std::sync::{Arc, Mutex};
    use windows::core::{implement, Ref};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        IUIAutomationElement, IUIAutomationPropertyChangedEventHandler,
        IUIAutomationPropertyChangedEventHandler_Impl, TreeScope_Element,
        UIA_RangeValueLargeChangePropertyId, UIA_RangeValueMaximumPropertyId,
        UIA_RangeValueMinimumPropertyId, UIA_RangeValueSmallChangePropertyId,
        UIA_RangeValueValuePropertyId, UIA_PROPERTY_ID,
    };

    const PARTS: [(UIA_PROPERTY_ID, &str); 5] = [
        (UIA_RangeValueMinimumPropertyId, "min"),
        (UIA_RangeValueMaximumPropertyId, "max"),
        (UIA_RangeValueSmallChangePropertyId, "step"),
        (UIA_RangeValueLargeChangePropertyId, "large"),
        (UIA_RangeValueValuePropertyId, "value"),
    ];
    #[implement(IUIAutomationPropertyChangedEventHandler)]
    struct Parts(Arc<Mutex<Vec<String>>>);
    impl IUIAutomationPropertyChangedEventHandler_Impl for Parts_Impl {
        fn HandlePropertyChangedEvent(
            &self,
            _sender: Ref<IUIAutomationElement>,
            property: UIA_PROPERTY_ID,
            new: &VARIANT,
        ) -> windows::core::Result<()> {
            let part = PARTS.iter().find(|(id, _)| *id == property);
            let line = format!("{} {}", part.expect("asked for").1, f64::try_from(new)?);
            self.0.lock().unwrap().push(line);
            Ok(())
        }
    }

    let _serial = serial();
    let _com = super::util::ComGuard::init();
    // Value, least, greatest, step.
    let range = signal((5.0, 0.0, 10.0, 1.0));
    let mut client = Client::start(window(move || {
        Surface::new()
            .a11y_role(AccessibilityRole::Slider)
            .a11y_range(
                move || {
                    let (value, min, max, step) = range.get();
                    aluminium_core::protocol::AccessibilityRange::new(value, min, max, step)
                },
                |_| {},
            )
            .width(100.0)
            .height(20.0)
            .test_id("range")
            .into()
    }));
    let id = client.find("range").expect("the surface");
    let hwnd = client.driver.hwnd(id).expect("a window");
    let heard = Arc::new(Mutex::new(Vec::new()));
    let handler: IUIAutomationPropertyChangedEventHandler = Parts(heard.clone()).into();
    // SAFETY: COM calls on live objects of this thread.
    unsafe {
        let element = client.automation.ElementFromHandle(hwnd).expect("element");
        client
            .automation
            .AddPropertyChangedEventHandlerNativeArray(
                &element,
                TreeScope_Element,
                None,
                &handler,
                &PARTS.map(|(id, _)| id),
            )
            .expect("listen");
    }
    let ui = client.driver.core().handle();
    let steps: [(_, &[&str]); 5] = [
        ((6.0, 0.0, 10.0, 1.0), &["value 6"]),
        ((6.0, 0.0, 30.0, 1.0), &["max 30", "large 3"]),
        ((6.0, 0.0, 30.0, 5.0), &["step 5"]),
        ((6.0, 0.0, 30.0, 5.0), &[]),
        (
            (9.0, 8.0, 18.0, 2.0),
            &["min 8", "max 18", "step 2", "large 1", "value 9"],
        ),
    ];
    for (to, parts) in steps {
        heard.lock().unwrap().clear();
        ui.setter(&range).set(to);
        client.driver.run_for(Duration::from_millis(300));
        let told = std::mem::take(&mut *heard.lock().unwrap());
        assert_eq!(told, parts, "{to:?}");
    }
    // SAFETY: as above.
    let _ = unsafe { client.automation.RemoveAllEventHandlers() };
}

/// `AccessibilityRange` through UI Automation: `RangeValue` reads, limits,
/// steps and sets the value, and `Value` reads its words.
#[test]
fn an_assistive_client_adjusts_a_surface_and_a_dates_segments() {
    let _serial = serial();
    let _com = super::util::ComGuard::init();
    adjustable::run(&mut Client::start(adjustable::app()));
}

/// The drawn colour picker's numbers through `RangeValue`, and its well's
/// value.
#[test]
fn an_assistive_client_sets_a_colour() {
    let _serial = serial();
    let _com = super::util::ComGuard::init();
    color_picker::run(&mut Client::start(color_picker::app()), |client| {
        client.driver.a11y_tree().expect("the tree")
    });
}

/// Behind a blocking alert a surface and a date's segments refuse, say so
/// to the client, and work again once it is answered.
#[test]
fn behind_an_alert_a_range_refuses_an_assistive_client() {
    use adjustable::Assistive;
    use aluminium_core::protocol::{AccessibilityRange, Event};
    let _serial = serial();
    let _com = super::util::ComGuard::init();
    let mut client = Client::start(window(|| {
        let (level, due) = (signal(0.5f64), signal(day("2024-10-16")));
        let slider = Surface::new()
            .width(120.0)
            .height(20.0)
            .a11y_role(AccessibilityRole::Slider)
            .a11y_label("Level")
            .test_id("level")
            .a11y_range(
                move || AccessibilityRange::new(level.get(), 0.0, 1.0, 0.25),
                move |value| level.set(value),
            );
        Column::new()
            .child(slider)
            .child(DatePicker::new(due).test_id("due"))
            .child(Button::new("Ask").on_click(|| {
                // Drawn in the window: a task dialog would take the foreground.
                let alert = AlertOptions::new("Sure?").button(AlertButton::new("OK"));
                show_alert(alert.presentation(AlertPresentation::InWindow), |_| {});
            }))
            .child(Text::dynamic(move || {
                format!("level {} due {}", level.get(), due.get())
            }))
            .into()
    }));
    let level = client.find("level").expect("the slider");
    let month = client.find("due.month").expect("the month");
    assert!(client.set(level, 0.25));
    assert!(client.shows("level 0.25 due 2024-10-16"), "it works before");

    client.driver.leave_unarmed_dialogs_open();
    // Reported, not clicked: a click would activate the window.
    let id = super::tests::nth(&client.driver, WidgetKind::Button, 0);
    let shared = client.driver.session().shared.clone();
    super::dispatch::dispatch_event(&shared.shell.shared, Event::Clicked { id });
    client.driver.pump(SETTLE);
    let popup = super::tests_drawn_alerts::drawn(&client.driver).expect("the alert");
    assert!(!client.set(level, 0.75), "the slider refuses");
    assert!(!client.set(month, 3.0), "the month refuses");
    assert!(client.shows("level 0.25 due 2024-10-16"), "nothing heard");

    // SAFETY: a message to the live dialog of this thread: its button.
    unsafe {
        SendMessageW(
            popup,
            windows::Win32::UI::Controls::TDM_CLICK_BUTTON.0 as u32,
            Some(WPARAM(super::alerts::FIRST_BUTTON as usize)),
            Some(LPARAM(0)),
        );
    }
    client.driver.pump(SETTLE);
    assert!(super::tests_drawn_alerts::drawn(&client.driver).is_none());
    assert!(client.set(level, 0.75) && client.set(month, 3.0));
    assert!(client.shows("level 0.75 due 2024-03-16"), "it works again");
}
