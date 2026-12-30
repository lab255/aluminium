//! What a screen reader is told about the state of the controls we draw, and
//! above all which one has the keyboard: read by another process, as a
//! screen reader is, at every stop of the Tab key.

use std::io::{BufRead, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use aluminium_core::controls::Segmented;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{WidgetId, WidgetKind, WindowId};
use aluminium_core::{ColorPicker, ColorPickerStyle};

use super::driver::Win32TestDriver;
use super::tests::{nth, start, SETTLE};
use super::tests_announcements::{copy, in_a_child, PART};
use super::tests_interaction::button_named;

use windows::core::Interface;
use windows::Win32::Foundation::{HWND, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::UIA_ButtonControlTypeId;
use windows::Win32::UI::Accessibility::{
    AccessibleObjectFromWindow, CUIAutomation, IAccessible, IUIAutomation, IUIAutomationElement,
    IUIAutomationLegacyIAccessiblePattern, IUIAutomationSelectionItemPattern,
    IUIAutomationTogglePattern, IUIAutomationTreeWalker, UIA_LegacyIAccessiblePatternId,
    UIA_SelectionItemPatternId, UIA_TogglePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, CB_SHOWDROPDOWN, OBJID_CLIENT};

/// What the reader prints before each element, and at the end of a reading.
const ELEMENT: &str = "@element";
const END: &str = "@end";
const W: WindowId = WindowId(1);

/// One element of a window, as another process reads it.
#[derive(Clone, Debug, PartialEq)]
struct Element {
    /// Its window, or that of the control it is a part of.
    hwnd: isize,
    name: String,
    /// Its control type, a number: the type has a name in the user's language.
    control: i32,
    focused: bool,
    focusable: bool,
    enabled: bool,
    /// Of the Toggle pattern: on, off, or no such pattern.
    toggled: Option<bool>,
    /// Of the SelectionItem pattern.
    selected: Option<bool>,
    /// Of the LegacyIAccessible pattern: the MSAA state.
    state: i32,
}

impl Element {
    /// Everything but the focus.
    fn unfocused(&self) -> Self {
        Self {
            focused: false,
            state: 0,
            ..self.clone()
        }
    }
}

/// A process that reads this one's windows through UI Automation.
struct Reader {
    process: Child,
    ask: ChildStdin,
    lines: mpsc::Receiver<String>,
}

impl Reader {
    fn start() -> Self {
        let mut process = copy("win32::tests_focus_state::reader", "read")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the reader runs");
        let output = std::io::BufReader::new(process.stdout.take().unwrap());
        let (tell, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in output.lines().map_while(std::result::Result::ok) {
                if line.starts_with(ELEMENT) || line.starts_with(END) {
                    let _ = tell.send(line);
                }
            }
        });
        Self {
            ask: process.stdin.take().unwrap(),
            process,
            lines,
        }
    }

    /// The elements of `window`, and the window of the element UI Automation
    /// says has the focus in the whole session.
    fn read(&mut self, driver: &mut Win32TestDriver, window: HWND) -> (Vec<Element>, isize) {
        writeln!(self.ask, "{}", window.0 as isize).expect("the reader listens");
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut elements = Vec::new();
        loop {
            assert!(Instant::now() < deadline, "the reader answers");
            driver.pump(Duration::from_millis(5));
            while let Ok(line) = self.lines.try_recv() {
                let f: Vec<&str> = line.split('\t').collect();
                if f[0] == END {
                    return (elements, f[1].parse().unwrap());
                }
                let maybe = |s: &str| (s != "-").then_some(s == "1");
                elements.push(Element {
                    hwnd: f[1].parse().unwrap(),
                    name: f[2].to_string(),
                    control: f[3].parse().unwrap(),
                    focused: f[4] == "1",
                    focusable: f[5] == "1",
                    enabled: f[6] == "1",
                    toggled: maybe(f[7]),
                    selected: maybe(f[8]),
                    state: f[9].parse().unwrap(),
                });
            }
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// The reader process: for each window handle it is given, prints the
/// window's elements. Without one, as in a run of all tests, there is
/// nothing to do.
#[test]
fn reader() {
    if std::env::var(PART).as_deref() != Ok("read") {
        return;
    }
    // SAFETY: COM on this thread, which has no windows; in-process
    // activation and calls on live objects, released before the end.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
        {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
            let walker = automation.ControlViewWalker().unwrap();
            for line in std::io::stdin().lock().lines() {
                let hwnd: isize = line.unwrap().trim().parse().unwrap();
                let window = automation.ElementFromHandle(HWND(hwnd as *mut _)).unwrap();
                print_tree(&walker, &window, hwnd);
                let focus = automation.GetFocusedElement();
                let mut at = focus.ok();
                let mut handle = 0;
                while let Some(e) = at.filter(|_| handle == 0) {
                    handle = e.CurrentNativeWindowHandle().map_or(0, |h| h.0 as isize);
                    at = walker.GetParentElement(&e).ok();
                }
                println!("\n{END}\t{handle}");
            }
        }
        CoUninitialize();
    }
}

/// Print `element`, in or part of window `hwnd`, and everything under it.
fn print_tree(walker: &IUIAutomationTreeWalker, element: &IUIAutomationElement, hwnd: isize) {
    let bit = |b: bool| if b { "1" } else { "0" };
    // SAFETY: calls on live objects of this thread.
    unsafe {
        let own = element
            .CurrentNativeWindowHandle()
            .map_or(0, |h| h.0 as isize);
        let hwnd = if own == 0 { hwnd } else { own };
        let toggled = element
            .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            .and_then(|p| p.CurrentToggleState())
            .map_or("-", |s| bit(s.0 == 1));
        let selected = element
            .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            .and_then(|p| p.CurrentIsSelected())
            .map_or("-", |s| bit(s.as_bool()));
        let state = element
            .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                UIA_LegacyIAccessiblePatternId,
            )
            .and_then(|p| p.CurrentState())
            .unwrap_or(0);
        let flag =
            |b: windows::core::Result<windows::core::BOOL>| bit(b.is_ok_and(|b| b.as_bool()));
        println!(
            "\n{ELEMENT}\t{hwnd}\t{}\t{}\t{}\t{}\t{}\t{toggled}\t{selected}\t{state}",
            element.CurrentName().unwrap_or_default(),
            element.CurrentControlType().map_or(0, |t| t.0),
            flag(element.CurrentHasKeyboardFocus()),
            flag(element.CurrentIsKeyboardFocusable()),
            flag(element.CurrentIsEnabled()),
        );
        let mut child = walker.GetFirstChildElement(element).ok();
        while let Some(e) = child {
            print_tree(walker, &e, hwnd);
            child = walker.GetNextSiblingElement(&e).ok();
        }
    }
}

/// Every control we draw, a few native ones the app calls selected, and a
/// second window with a field. Two of the buttons are enabled while `on`.
fn app(on: Signal<bool>) -> App {
    let surface = |name: &'static str| {
        Surface::new()
            .width(80.0)
            .height(20.0)
            .focusable(true)
            .a11y_label(name)
    };
    let left = move || {
        Column::new()
            .gap(4.0)
            .child(Button::new("Save").enabled(move || on.get()))
            .child(Button::new("No saving").enabled(|| false))
            .child(Checkbox::new("Agree").checked(|| true))
            .child(Checkbox::new("Opt out"))
            .child(
                Checkbox::new("No choice")
                    .checked(|| true)
                    .enabled(|| false),
            )
            .child(Switch::new().checked(|| true).a11y_label("Wi-Fi"))
            .child(Slider::new(0.0, 10.0).value(|| 2.5).a11y_label("Volume"))
            .child(NumberInput::new(0.0, 9.0).a11y_label("Copies"))
            .child(
                Select::new(["Small", "Medium"])
                    .selected(|| 1)
                    .a11y_label("Size"),
            )
            .child(RadioGroup::new(["Left", "Right"]).a11y_label("Side"))
            .child(Segmented::new(["Day", "Week"]).a11y_label("View"))
            .child(TextInput::new().a11y_label("Field"))
            .child(TextArea::new().a11y_label("Notes"))
    };
    let right = move || {
        Column::new()
            .gap(4.0)
            .child(surface("Card").on_click(|| ()))
            .child(surface("Row").a11y_selected(true).on_click(|| ()))
            .child(surface("Plain row").a11y_selected(true))
            .child(
                surface("Link")
                    .a11y_role(AccessibilityRole::Link)
                    .on_click(|| ()),
            )
            .child(surface("Part").a11y_role(AccessibilityRole::Heading))
            .child(surface("Bare"))
            .child(ColorPicker::new(signal(Rgba::rgb(0, 0, 255))).a11y_label("Tint"))
            .child(
                ColorPicker::new(signal(Rgba::rgb(0, 0, 255)))
                    .style(ColorPickerStyle::Swatches)
                    .palette(vec![Rgba::rgb(0, 0, 255), Rgba::rgb(128, 128, 128)]),
            )
            .child(DatePicker::new(signal(Date::new(2026, 3, 5).unwrap())))
            .child(
                DatePicker::new(signal(Date::new(2026, 3, 5).unwrap()))
                    .style(DatePickerStyle::Calendar),
            )
    };
    App::new()
        .window(
            Window::new("Controls", move || {
                Row::new()
                    .padding(8.0)
                    .gap(16.0)
                    .child(ThemeScope::control_style(ControlStyle::Themed, left()))
                    .child(ThemeScope::control_style(ControlStyle::Themed, right()))
                    .child(
                        Column::new()
                            .child(
                                Button::new("Native")
                                    .enabled(move || on.get())
                                    .a11y_selected(true),
                            )
                            .child(Checkbox::new("Ticked").checked(|| true).a11y_selected(true)),
                    )
                    .into()
            })
            .size(860.0, 640.0),
        )
        .window(
            Window::new("Other", || {
                Column::new()
                    .child(TextInput::new().a11y_label("Elsewhere"))
                    .into()
            })
            .size(200.0, 100.0),
        )
}

/// The state MSAA gives of `hwnd`, as its clients ask for it.
fn msaa_state(hwnd: HWND) -> i32 {
    let mut raw = std::ptr::null_mut();
    // SAFETY: `raw` receives a reference that is taken over at once.
    unsafe {
        AccessibleObjectFromWindow(hwnd, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut raw)
            .unwrap();
        let state = IAccessible::from_raw(raw).get_accState(&VARIANT::from(0));
        i32::try_from(&state.unwrap()).unwrap()
    }
}

/// A native control the app calls selected has every other state live: a
/// combo box says when its list is open, which no message to it need say.
#[test]
fn a_selected_combo_box_says_whether_its_list_is_open() {
    let name = "win32::tests_focus_state::a_selected_combo_box_says_whether_its_list_is_open";
    const SELECTED: i32 = 0x2;
    const EXPANDED: i32 = 0x200;
    const COLLAPSED: i32 = 0x400;
    in_a_child(name, || {
        let selected = signal(true);
        let mut driver = start(super::tests::window(move || {
            Select::new(["Small", "Medium"])
                .a11y_label("Size")
                .a11y_selected(move || selected.get())
                .into()
        }));
        let hwnd = driver.hwnd(nth(&driver, WidgetKind::Select, 0)).unwrap();
        let main = driver.window_hwnd(W).unwrap();
        let mut reader = Reader::start();
        let of = SELECTED | EXPANDED | COLLAPSED;
        for (on, bit) in [(true, SELECTED), (false, 0), (true, SELECTED)] {
            driver.core().handle().setter(&selected).set(on);
            driver.pump(SETTLE);
            for (open, state) in [(true, EXPANDED), (false, COLLAPSED)] {
                // SAFETY: a plain message to a live window of this thread.
                unsafe {
                    SendMessageW(hwnd, CB_SHOWDROPDOWN, Some(WPARAM(open.into())), None);
                }
                driver.pump(SETTLE);
                let now = msaa_state(hwnd);
                assert_eq!(now & of, bit | state, "{now:#x}, open: {open}");
                // And to another process.
                let (elements, _) = reader.read(&mut driver, main);
                let hwnd = hwnd.0 as isize;
                let combo = elements.iter().find(|e| e.hwnd == hwnd).unwrap();
                assert_eq!(combo.state & of, bit | state, "{combo:?}, open: {open}");
            }
        }
    });
}

/// The arrows go through a calendar's unavailable days, so the one they are
/// on has the focus and can have it; the other unavailable ones cannot.
#[test]
fn an_unavailable_day_with_the_focus_is_focusable() {
    let name = "win32::tests_focus_state::an_unavailable_day_with_the_focus_is_focusable";
    in_a_child(name, || {
        for name in [None, Some("en-GB"), Some("en-US"), Some("de-DE")] {
            super::locale::simulate(name);
            arrows_past_the_last_day();
        }
    });
}

fn arrows_past_the_last_day() {
    let day = |d| Date::new(2026, 3, d).unwrap();
    let mut driver = start(super::tests::window(move || {
        Column::new()
            .child(TextInput::new().a11y_label("Field"))
            .child(
                DatePicker::new(signal(day(5)))
                    .range(day(1)..=day(6))
                    .style(DatePickerStyle::Calendar),
            )
            .into()
    }));
    let main = driver.window_hwnd(W).unwrap();
    let mut reader = Reader::start();
    driver.perform(nth(&driver, WidgetKind::TextInput, 0), NativeAction::Focus);
    driver.pump(SETTLE);
    // Back from the first stop, past the calendar's two buttons.
    for _ in 0..3 {
        driver.key_press(W, Key::Tab, Modifiers::SHIFT).unwrap();
        driver.pump(SETTLE);
    }
    for (date, enabled) in [(5, true), (6, true), (7, false), (8, false)] {
        let (now, session) = reader.read(&mut driver, main);
        let named = name_of(day(date));
        let e = now.iter().find(|e| e.name == named).unwrap();
        assert_eq!((e.focused, session), (true, e.hwnd), "{}", list(&now));
        assert_eq!((e.enabled, e.focusable), (enabled, true), "{e:?}");
        driver
            .key_press(W, Key::ArrowRight, Modifiers::NONE)
            .unwrap();
        driver.pump(SETTLE);
    }
}

/// What a calendar calls `day`, in the user's language or the simulated one.
fn name_of(day: Date) -> String {
    super::locale::current().long_date(day)
}

/// The window that has the keyboard's focus.
fn focus() -> isize {
    // SAFETY: a plain query.
    unsafe { GetFocus() }.0 as isize
}

/// Exactly the control with the focus says so, at every stop of Tab and in
/// a calendar the arrows move in; no other state changes with it, and in an
/// inactive window nothing has the focus.
#[test]
fn another_process_is_told_which_drawn_control_has_the_focus() {
    let name =
        "win32::tests_focus_state::another_process_is_told_which_drawn_control_has_the_focus";
    in_a_child(name, || {
        // The runner's, where a date is written another way than in Britain.
        super::locale::simulate(Some("en-US"));
        let on = signal(true);
        let mut driver = start(app(on));
        let fifth = name_of(Date::new(2026, 3, 5).unwrap());
        let fifth = fifth.as_str();
        let other = nth(&driver, WidgetKind::TextInput, 1);
        let main = driver.window_hwnd(W).unwrap();
        let mut reader = Reader::start();
        let first = button_named(&driver, "Native");
        driver.perform(first, NativeAction::Focus);
        driver.pump(SETTLE);
        let (at_first, _) = reader.read(&mut driver, main);
        let still: Vec<Element> = at_first.iter().map(Element::unfocused).collect();
        println!("{}", list(&at_first));
        let one = |elements: &[Element], name: &str| {
            let found = elements.iter().find(|e| e.name == name);
            found.unwrap_or_else(|| panic!("no {name}")).clone()
        };
        for (name, enabled, focusable, toggled, selected) in [
            ("Save", true, true, None, None),
            ("No saving", false, false, None, None),
            ("Agree", true, true, Some(true), None),
            ("Opt out", true, true, Some(false), None),
            ("No choice", false, false, Some(true), None),
            ("Wi-Fi", true, true, Some(true), None),
            ("Volume", true, true, None, None),
            ("Copies", true, true, None, None),
            ("Left", true, true, None, Some(true)),
            ("Right", true, true, None, Some(false)),
            ("Card", true, true, None, None),
            (fifth, true, true, None, None),
            ("Native", true, true, None, None),
            ("Ticked", true, true, Some(true), None),
        ] {
            let e = one(&at_first, name);
            let states = (e.enabled, e.focusable, e.toggled, e.selected);
            assert_eq!(states, (enabled, focusable, toggled, selected), "{name}");
        }

        let mut wrong = Vec::new();
        let mut stops = Vec::new();
        let mut look = |driver: &mut Win32TestDriver, stops: &mut Vec<isize>| {
            let (now, session) = reader.read(driver, main);
            let at = focus();
            stops.push(at);
            let says: Vec<&Element> = now.iter().filter(|e| e.focused).collect();
            let what = |hwnd| now.iter().find(|e| e.hwnd == hwnd);
            if says.is_empty() || says.iter().any(|e| e.hwnd != at) || session != at {
                wrong.push(format!("at {:?}: {says:?}, session {session}", what(at)));
            }
            for (now, then) in now.iter().zip(&still) {
                // A calendar has one stop, which moves.
                let (mut now, mut then) = (now.unfocused(), then.clone());
                if now.control == UIA_ButtonControlTypeId.0 {
                    (now.focusable, then.focusable) = (true, true);
                }
                if now != then {
                    wrong.push(format!("{then:?} is now {now:?}"));
                }
            }
        };
        look(&mut driver, &mut stops);
        for _ in 0..60 {
            driver.key_press(W, Key::Tab, Modifiers::NONE).unwrap();
            driver.pump(SETTLE);
            if focus() == stops[0] {
                break;
            }
            look(&mut driver, &mut stops);
        }
        let tabs = stops.len();
        println!("{tabs} stops of Tab");
        assert!((18..60).contains(&tabs), "{stops:?}");
        // Back from the first, past the calendar's two buttons, is its day.
        for _ in 0..3 {
            driver.key_press(W, Key::Tab, Modifiers::SHIFT).unwrap();
            driver.pump(SETTLE);
        }
        let day = one(&at_first, fifth).hwnd;
        assert_eq!(focus(), day);
        for key in [Key::ArrowRight, Key::ArrowDown] {
            driver.key_press(W, key, Modifiers::NONE).unwrap();
            driver.pump(SETTLE);
            look(&mut driver, &mut stops);
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));

        // The other window has it, then this one again.
        driver.perform(other, NativeAction::Focus);
        driver.pump(SETTLE);
        let (inactive, _) = reader.read(&mut driver, main);
        assert!(inactive.iter().all(|e| !e.focused), "{}", list(&inactive));
        for id in [
            button_named(&driver, "Native"),
            nth(&driver, WidgetKind::TextInput, 0),
        ] {
            driver.perform(id, NativeAction::Focus);
            driver.pump(SETTLE);
            let (now, session) = reader.read(&mut driver, main);
            assert_eq!(session, focus());
            assert!(now.iter().any(|e| e.focused && e.hwnd == focus()));
        }

        // Disabled while it has the focus, and enabled again.
        for name in ["Save", "Native"] {
            let hwnd = one(&at_first, name).hwnd;
            let is = |id: &WidgetId| driver.hwnd(*id).is_some_and(|h| h.0 as isize == hwnd);
            let id = driver.widgets().into_iter().find(is).expect("its widget");
            driver.perform(id, NativeAction::Focus);
            driver.pump(SETTLE);
            assert_eq!(focus(), hwnd, "{name}");
            for now_on in [false, true] {
                driver.core().handle().setter(&on).set(now_on);
                driver.pump(SETTLE);
                let (now, _) = reader.read(&mut driver, main);
                let e = one(&now, name);
                assert_eq!((e.enabled, e.focusable), (now_on, now_on), "{name}");
                assert_eq!(e.focused, e.hwnd == focus(), "{name}: {}", list(&now));
            }
        }
        // A press of a native one the app calls selected.
        let ticked = nth(&driver, WidgetKind::Checkbox, 0);
        for toggled in [false, true] {
            driver.perform(ticked, NativeAction::Click);
            driver.pump(SETTLE);
            let (now, _) = reader.read(&mut driver, main);
            assert_eq!(one(&now, "Ticked").toggled, Some(toggled));
        }
    });
}

fn list(elements: &[Element]) -> String {
    elements.iter().map(|e| format!("{e:?}\n")).collect()
}
