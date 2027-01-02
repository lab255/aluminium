//! What assistive technology has of a drawn control's state, for
//! `content_probe`: `surface-states` (the patterns, and what they do),
//! `surface-told` (what it is told as the state changes), `surface-pickers`
//! (the drawn calendar, date field and colour panel) and `surface-scroll` (rows
//! in a scroll view: whose a press is, and where the ring is). `surface-split` is
//! a split view. `kinds-says` is what XAML's own controls say beside their own.

use aluminium::protocol::{AccessibilityRange, AccessibilityRole, Date, PointerMask, PointerPhase};
use aluminium_core::{DatePicker, DatePickerStyle};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_RIGHT};

use super::*;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The app gives the month other limits and another step (1), or the group
/// that has no names some (2), and none again (3).
static CHANGE: AtomicU32 = AtomicU32::new(0);

/// The controls that are drawn, each a surface in its role.
fn drawn() -> View {
    let wide = signal(false);
    let named = signal(false);
    interval(20, move || match CHANGE.swap(0, Ordering::SeqCst) {
        0 => {}
        1 => wide.set(true),
        what => {
            named.set(what == 2);
            say(format!("named {}", what == 2));
        }
    })
    .detach();
    let checked = signal(false);
    let on = signal(true);
    let level = signal(4.0);
    let picked = signal(false);
    let month = signal(3.0);
    let radio = signal(0usize);
    let themed = ControlStyle::Themed;
    Column::new()
        .gap(6.0)
        .padding(10.0)
        .child(
            Checkbox::new("Check")
                .control_style(themed)
                .bind(checked)
                .on_toggle(|on| say(format!("check {on}")))
                .test_id("check"),
        )
        .child(
            Switch::new()
                .control_style(themed)
                .bind(on)
                .test_id("switch"),
        )
        .child(
            RadioGroup::new(["Red", "Green", "Blue"])
                .control_style(themed)
                .bind(radio)
                .on_select(|at| say(format!("radio {at}")))
                .test_id("radio"),
        )
        .child(
            RadioGroup::new(["Never", "Always"])
                .control_style(themed)
                .on_select(|at| say(format!("off {at}")))
                .enabled(false)
                .test_id("off"),
        )
        .child(
            RadioGroup::dynamic(move || match named.get() {
                true => vec!["Here".into(), "There".into()],
                false => Vec::new(),
            })
            .control_style(themed)
            .test_id("empty"),
        )
        .child(
            Slider::new(0.0, 10.0)
                .control_style(themed)
                .step(1.0)
                .bind(level)
                .on_change(|v| say(format!("slider {v}")))
                .width(200.0)
                .test_id("slider"),
        )
        .child(
            ProgressBar::new()
                .control_style(themed)
                .value(|| 0.25)
                .width(200.0)
                .test_id("bar"),
        )
        .child(
            Select::new(["One", "Two"])
                .control_style(themed)
                .selected(|| 1)
                .test_id("drop"),
        )
        .child(
            Surface::new()
                .width(200.0)
                .height(24.0)
                .a11y_role(AccessibilityRole::SpinButton)
                .a11y_range(
                    move || {
                        let at = month.get();
                        let (min, max, step) = match wide.get() {
                            true => (2.0, 24.0, 2.0),
                            false => (1.0, 12.0, 1.0),
                        };
                        AccessibilityRange::new(at, min, max, step).text(MONTHS[at as usize - 1])
                    },
                    move |to| {
                        say(format!("month {to}"));
                        month.set(to);
                    },
                )
                .test_id("month"),
        )
        .child(
            Surface::new()
                .width(200.0)
                .height(24.0)
                .a11y_role(AccessibilityRole::ListItem)
                .a11y_selected(move || picked.get())
                .on_click(move || {
                    say("picked");
                    picked.set(true);
                })
                .test_id("row")
                .child(Text::new("A row")),
        )
        .into()
}

impl Driver {
    fn has(&self, id: &str, pattern: UIA_PATTERN_ID) -> bool {
        // SAFETY: a UI Automation client.
        unsafe { self.element(id).GetCurrentPattern(pattern) }
            .is_ok_and(|p| p.cast::<windows::core::IUnknown>().is_ok())
    }

    pub(super) fn range(&self, id: &str) -> IUIAutomationRangeValuePattern {
        self.pattern(id, UIA_RangeValuePatternId)
    }

    pub(super) fn words(&self, id: &str) -> String {
        let value: IUIAutomationValuePattern = self.pattern(id, UIA_ValuePatternId);
        // SAFETY: a plain read.
        unsafe { value.CurrentValue() }
            .map(|text| text.to_string())
            .unwrap_or_default()
    }

    /// The options in the group `id`, as elements.
    fn options(&self, id: &str) -> Vec<IUIAutomationElement> {
        // SAFETY: a UI Automation client.
        unsafe {
            let all = self
                .automation
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_RadioButtonControlTypeId.0),
                )
                .and_then(|only| self.element(id).FindAll(TreeScope_Children, &only));
            let Ok(all) = all else { return Vec::new() };
            let count = all.Length().unwrap_or(0);
            (0..count).filter_map(|i| all.GetElement(i).ok()).collect()
        }
    }

    pub(super) fn item_of(of: &IUIAutomationElement) -> IUIAutomationSelectionItemPattern {
        // SAFETY: a UI Automation client.
        unsafe { of.GetCurrentPattern(UIA_SelectionItemPatternId) }
            .and_then(|p| p.cast())
            .unwrap()
    }
}

fn is_selected(item: &IUIAutomationSelectionItemPattern) -> bool {
    // SAFETY: a plain read.
    unsafe { item.CurrentIsSelected() }.is_ok_and(|on| on.as_bool())
}

fn drawn_with(drive: fn(&Driver)) {
    let window = Window::new("Content", drawn).size(420.0, 520.0);
    let done = run(App::new().window(window), WinUiBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
}

pub fn states() {
    drawn_with(|d| {
        d.print();
        let toggle =
            |id: &str| -> IUIAutomationTogglePattern { d.pattern(id, UIA_TogglePatternId) };
        check("the switch is on", d.is_on("switch"), ());
        check("the box is not", !d.is_on("check"), ());
        check("nor pressed", !d.has("check", UIA_InvokePatternId), ());
        let at = d.mark();
        // SAFETY: a UI Automation client.
        let done = unsafe { toggle("check").Toggle() };
        check("check it", done.is_ok(), done);
        d.told("the app hears it", at, &["check true"]);
        check("it is on", d.is_on("check"), ());

        let options = d.options("radio");
        // SAFETY: plain reads.
        let names: Vec<String> = options
            .iter()
            .map(|o| unsafe { o.CurrentName() }.unwrap_or_default().to_string())
            .collect();
        check("the options", names == ["Red", "Green", "Blue"], &names);
        check(
            "one is chosen",
            d.chosen("radio") == "Red",
            d.chosen("radio"),
        );
        if let [red, _, blue] = &options[..] {
            let (red, last) = (Driver::item_of(red), Driver::item_of(blue));
            let at = d.mark();
            // SAFETY: a UI Automation client.
            let done = unsafe { last.Select() };
            check("choose the last", done.is_ok(), done);
            d.told("the app hears of it", at, &["radio 2"]);
            check("it is chosen", is_selected(&last) && !is_selected(&red), ());
            check("of the group too", d.chosen("radio") == "Blue", ());
            // SAFETY: plain reads.
            let group =
                unsafe { (last.CurrentSelectionContainer()).and_then(|g| g.CurrentAutomationId()) };
            let right = group.as_ref().is_ok_and(|id| *id == "radio");
            check("it knows its group", right, group);
            // SAFETY: plain reads.
            let (place, own) = unsafe {
                let r = blue.CurrentBoundingRectangle().unwrap_or_default();
                (r, d.rect("radio"))
            };
            let inside = place.top > own.top && place.bottom <= own.bottom + 1;
            check("it has a place in it", inside, (place, own));
            d.focus("radio");
            // SAFETY: plain reads.
            let with = unsafe { (d.automation.GetFocusedElement()).and_then(|e| e.CurrentName()) };
            let right = with.as_ref().is_ok_and(|name| *name == "Blue");
            check("the chosen one has the focus", right, with);
        }
        let at = d.mark();
        let off = d.options("off");
        check("those of a disabled one", off.len() == 2, off.len());
        for option in off.iter().skip(1) {
            // SAFETY: a UI Automation client.
            let (done, on) =
                unsafe { (Driver::item_of(option).Select(), option.CurrentIsEnabled()) };
            let refused = done.is_err() && on.is_ok_and(|on| !on.as_bool());
            check("cannot be chosen", refused, done);
        }
        d.told("and the app hears nothing", at, &[]);

        // SAFETY: a UI Automation client.
        let limits = |id: &str| unsafe {
            let range = d.range(id);
            (
                range.CurrentMinimum().unwrap_or(f64::NAN),
                range.CurrentValue().unwrap_or(f64::NAN),
                range.CurrentMaximum().unwrap_or(f64::NAN),
                range.CurrentIsReadOnly().is_ok_and(|on| on.as_bool()),
            )
        };
        let saw = limits("slider");
        check("the slider", saw == (0.0, 4.0, 10.0, false), saw);
        let saw = limits("bar");
        check("the progress bar", saw == (0.0, 0.25, 1.0, true), saw);
        let at = d.mark();
        // SAFETY: a UI Automation client.
        let done = unsafe { d.range("slider").SetValue(7.0) };
        check("set the slider", done.is_ok(), done);
        d.told("the app hears of that", at, &["slider 7"]);
        check("it is there", d.value("slider") == 7.0, d.value("slider"));
        let at = d.mark();
        // SAFETY: a UI Automation client.
        let done = unsafe {
            (
                d.range("slider").SetValue(11.0),
                d.range("bar").SetValue(0.5),
            )
        };
        check(
            "not past its end, nor the bar",
            done.0.is_err() && done.1.is_err(),
            done,
        );
        d.told("and nothing is heard", at, &[]);

        check("the drop-down", d.words("drop") == "Two", d.words("drop"));

        let saw = limits("month");
        check("the month", saw == (1.0, 3.0, 12.0, false), saw);
        check("in words", d.words("month") == "March", d.words("month"));
        let at = d.mark();
        // SAFETY: a UI Automation client.
        let done = unsafe {
            (
                d.range("month").SetValue(5.0),
                d.range("month").SetValue(13.0),
            )
        };
        check("set it", done.0.is_ok() && done.1.is_err(), done);
        d.told("once", at, &["month 5"]);
        check(
            "the words follow",
            d.words("month") == "May",
            d.words("month"),
        );

        let row = Driver::item_of(&d.element("row"));
        check("a row that is not selected", !is_selected(&row), ());
        let at = d.mark();
        // SAFETY: a UI Automation client.
        let done = unsafe { row.Select() };
        check("select it", done.is_ok(), done);
        d.told("a click", at, &["picked"]);
        check("it is selected", is_selected(&row), ());
    });
}

/// What a client hears: from any thread.
static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The client's side of an event is a COM object. By hand, as the macro that
/// writes one is for the bindings' version of `windows-core`.
#[repr(C)]
struct Listener(&'static IUIAutomationPropertyChangedEventHandler_Vtbl);

static LISTENER: Listener = Listener(&IUIAutomationPropertyChangedEventHandler_Vtbl {
    base__: windows::core::IUnknown_Vtbl {
        QueryInterface: query::<IUIAutomationPropertyChangedEventHandler>,
        AddRef: count,
        Release: count,
    },
    HandlePropertyChangedEvent: changed,
});

/// It is an `Own`, and nothing else.
unsafe extern "system" fn query<Own: windows::core::Interface>(
    this: *mut c_void,
    id: *const windows::core::GUID,
    out: *mut *mut c_void,
) -> windows::core::HRESULT {
    // SAFETY: the caller's pointers, by COM's rules.
    unsafe {
        let ours = [windows::core::IUnknown::IID, Own::IID];
        let known = ours.contains(&*id);
        *out = if known { this } else { std::ptr::null_mut() };
        match known {
            true => windows::Win32::Foundation::S_OK,
            false => windows::Win32::Foundation::E_NOINTERFACE,
        }
    }
}

/// It is never freed.
unsafe extern "system" fn count(_this: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn changed(
    _this: *mut c_void,
    sender: *mut c_void,
    property: UIA_PROPERTY_ID,
    value: VARIANT,
) -> windows::core::HRESULT {
    // The caller's, who frees it.
    std::mem::forget(value);
    // SAFETY: the element is the caller's for the length of the call.
    let (id, name) = unsafe {
        let Some(sender) = IUIAutomationElement::from_raw_borrowed(&sender) else {
            return windows::Win32::Foundation::S_OK;
        };
        (
            sender.CurrentAutomationId().unwrap_or_default().to_string(),
            sender.CurrentName().unwrap_or_default().to_string(),
        )
    };
    let of = if id.is_empty() { name } else { id };
    let line = format!("{of} {} ", property.0);
    println!("HEARD {line}");
    windows::Win32::Foundation::S_OK
}

#[repr(C)]
struct Choice(&'static IUIAutomationEventHandler_Vtbl);

static CHOICE: Choice = Choice(&IUIAutomationEventHandler_Vtbl {
    base__: windows::core::IUnknown_Vtbl {
        QueryInterface: query::<IUIAutomationEventHandler>,
        AddRef: count,
        Release: count,
    },
    HandleAutomationEvent: happened,
});

unsafe extern "system" fn happened(
    _this: *mut c_void,
    sender: *mut c_void,
    event: UIA_EVENT_ID,
) -> windows::core::HRESULT {
    // SAFETY: the element is the caller's for the length of the call.
    let name = unsafe { IUIAutomationElement::from_raw_borrowed(&sender) }
        .and_then(|sender| unsafe { sender.CurrentName() }.ok());
    let line = format!("{} event {}", name.unwrap_or_default(), event.0);
    println!("HEARD {line}");
    windows::Win32::Foundation::S_OK
}

#[repr(C)]
struct Structure(&'static IUIAutomationStructureChangedEventHandler_Vtbl);

static STRUCTURE: Structure = Structure(&IUIAutomationStructureChangedEventHandler_Vtbl {
    base__: windows::core::IUnknown_Vtbl {
        QueryInterface: query::<IUIAutomationStructureChangedEventHandler>,
        AddRef: count,
        Release: count,
    },
    HandleStructureChangedEvent: restructured,
});

unsafe extern "system" fn restructured(
    _this: *mut c_void,
    sender: *mut c_void,
    change: StructureChangeType,
    _runtime_id: *const windows::Win32::System::Com::SAFEARRAY,
) -> windows::core::HRESULT {
    // SAFETY: the element is the caller's for the length of the call.
    let of = unsafe { IUIAutomationElement::from_raw_borrowed(&sender) }.and_then(|sender| {
        let id = unsafe { sender.CurrentAutomationId() }.ok();
        let id = id.filter(|id| !id.is_empty());
        id.or_else(|| unsafe { sender.CurrentName() }.ok())
    });
    let line = format!("{} structure {}", of.unwrap_or_default(), change.0);
    println!("HEARD {line}");
    windows::Win32::Foundation::S_OK
}

#[repr(C)]
struct Focus(&'static IUIAutomationFocusChangedEventHandler_Vtbl);

static FOCUS: Focus = Focus(&IUIAutomationFocusChangedEventHandler_Vtbl {
    base__: windows::core::IUnknown_Vtbl {
        QueryInterface: query::<IUIAutomationFocusChangedEventHandler>,
        AddRef: count,
        Release: count,
    },
    HandleFocusChangedEvent: focused,
});

/// What has the focus now, and what it is in, from the inside.
unsafe extern "system" fn focused(
    _this: *mut c_void,
    sender: *mut c_void,
) -> windows::core::HRESULT {
    let mut ids = Vec::new();
    // SAFETY: the element is the caller's for the length of the call.
    unsafe {
        let walker = desk::automation().and_then(|a| a.ControlViewWalker());
        let mut next = IUIAutomationElement::from_raw_borrowed(&sender).cloned();
        while let Some(element) = next.filter(|_| ids.len() < 40) {
            ids.push(
                element
                    .CurrentAutomationId()
                    .unwrap_or_default()
                    .to_string(),
            );
            if element
                .CurrentClassName()
                .is_ok_and(|name| name == "AluminiumWindow")
            {
                ids.push("the window".into());
                break;
            }
            next = (walker.as_ref().ok()).and_then(|w| w.GetParentElement(&element).ok());
        }
    }
    ids.retain(|id| !id.is_empty());
    println!("HEARD focus {}", ids.join(" in "));
    windows::Win32::Foundation::S_OK
}

pub(super) fn heard(line: &str) -> usize {
    let all = HEARD.lock().unwrap();
    all.iter().filter(|heard| heard.trim_end() == line).count()
}

/// A line that starts and ends so.
pub(super) fn is_heard(start: &str, end: &str) -> bool {
    let all = HEARD.lock().unwrap();
    all.iter()
        .any(|heard| heard.starts_with(start) && heard.trim_end().ends_with(end))
}

/// A client hears `line`, once.
pub(super) fn once(what: &str, line: &str) {
    let told = wait(|| heard(line) > 0);
    // A second one would be there by then.
    std::thread::sleep(Duration::from_millis(100));
    check(what, told && heard(line) == 1, heard(line));
}

/// `content_probe listen <window>`: say what a client hears of a window of
/// another process, until its input ends. In the app's own process each event
/// comes twice.
pub fn listen() {
    let hwnd = std::env::args().nth(2).and_then(|at| at.parse().ok());
    let hwnd = HWND(hwnd.unwrap_or(0_isize) as *mut c_void);
    let automation = desk::automation().unwrap();
    // SAFETY: a UI Automation client; the listeners are there for good, and
    // count no references.
    unsafe {
        let root = automation.ElementFromHandle(hwnd).unwrap();
        // As a screen reader has them all before anything changes.
        let all = automation.CreateTrueCondition().unwrap();
        let known = root.FindAll(TreeScope_Subtree, &all).unwrap();
        let object: *const Listener = &LISTENER;
        let listener = IUIAutomationPropertyChangedEventHandler::from_raw(object as *mut c_void);
        automation
            .AddPropertyChangedEventHandlerNativeArray(
                &root,
                TreeScope_Subtree,
                None,
                &listener,
                &[TOGGLE, NUMBER, WORDS, SELECTED, LEAST, MOST, SMALL, LARGE],
            )
            .unwrap();
        let object: *const Structure = &STRUCTURE;
        let structure = IUIAutomationStructureChangedEventHandler::from_raw(object as *mut c_void);
        automation
            .AddStructureChangedEventHandler(&root, TreeScope_Subtree, None, &structure)
            .unwrap();
        let object: *const Choice = &CHOICE;
        let choice = IUIAutomationEventHandler::from_raw(object as *mut c_void);
        for event in [
            UIA_SelectionItem_ElementSelectedEventId,
            UIA_SelectionItem_ElementAddedToSelectionEventId,
            UIA_SelectionItem_ElementRemovedFromSelectionEventId,
            UIA_Selection_InvalidatedEventId,
        ] {
            automation
                .AddAutomationEventHandler(event, &root, TreeScope_Subtree, None, &choice)
                .unwrap();
        }
        let object: *const Focus = &FOCUS;
        let focus = IUIAutomationFocusChangedEventHandler::from_raw(object as *mut c_void);
        automation
            .AddFocusChangedEventHandler(None, &focus)
            .unwrap();
        println!("LISTENS to {}", known.Length().unwrap_or_default());
    }
    let _ = std::io::stdin().read_line(&mut String::new());
    std::process::exit(0);
}

const TOGGLE: UIA_PROPERTY_ID = UIA_ToggleToggleStatePropertyId;
const NUMBER: UIA_PROPERTY_ID = UIA_RangeValueValuePropertyId;
const WORDS: UIA_PROPERTY_ID = UIA_ValueValuePropertyId;
const SELECTED: UIA_PROPERTY_ID = UIA_SelectionItemIsSelectedPropertyId;
const LEAST: UIA_PROPERTY_ID = UIA_RangeValueMinimumPropertyId;
const MOST: UIA_PROPERTY_ID = UIA_RangeValueMaximumPropertyId;
const SMALL: UIA_PROPERTY_ID = UIA_RangeValueSmallChangePropertyId;
const LARGE: UIA_PROPERTY_ID = UIA_RangeValueLargeChangePropertyId;

/// Start one for `window`, and keep what it says in [`HEARD`].
pub(super) fn listener(window: HWND) -> std::process::Child {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["listen", &(window.0 as isize).to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    // It can hear of the focus before.
    let first = (lines.by_ref().map_while(Result::ok)).find(|line| line.starts_with("LISTENS"));
    check("another process listens", first.is_some(), first);
    std::thread::spawn(move || {
        for line in lines.map_while(Result::ok) {
            println!("{line}");
            if let Some(line) = line.strip_prefix("HEARD ") {
                HEARD.lock().unwrap().push(line.into());
            }
        }
    });
    child
}

pub fn told() {
    drawn_with(|d| {
        d.settle();
        let mut client = listener(d.hwnd);
        // SAFETY: a UI Automation client.
        unsafe {
            let check_it: IUIAutomationTogglePattern = d.pattern("check", UIA_TogglePatternId);
            let _ = check_it.Toggle();
            let _ = d.range("slider").SetValue(7.0);
            let _ = d.range("month").SetValue(5.0);
            if let Some(last) = d.options("radio").last() {
                let _ = Driver::item_of(last).Select();
            }
            let _ = Driver::item_of(&d.element("row")).Select();
        }
        for (what, id, property) in [
            ("the box", "check", TOGGLE),
            ("the slider", "slider", NUMBER),
            ("the month", "month", NUMBER),
            ("its words", "month", WORDS),
            ("the option", "Blue", SELECTED),
            ("the one before it", "Red", SELECTED),
            ("the row", "row", SELECTED),
        ] {
            once(what, &format!("{id} {}", property.0));
        }
        CHANGE.store(1, Ordering::SeqCst);
        for (what, property) in [
            ("its lower limit", LEAST),
            ("its upper limit", MOST),
            ("its step", SMALL),
            ("its large step", LARGE),
        ] {
            once(what, &format!("month {}", property.0));
        }
        let more = heard(&format!("month {}", NUMBER.0));
        check("and nothing else of it", more == 1, more);

        let line = format!(
            "empty structure {}",
            StructureChangeType_ChildrenInvalidated.0
        );
        for (what, change, count) in [("a group gets names", 2, 2), ("and loses them", 3, 0)] {
            let was = heard(&line);
            let at = d.mark();
            CHANGE.store(change, Ordering::SeqCst);
            d.ends(what, at, &[&format!("named {}", change == 2)]);
            let told = wait(|| heard(&line) > was);
            d.until("and finds them", || d.options("empty").len() == count);
            // A second one would be there by then.
            std::thread::sleep(Duration::from_millis(200));
            let more = heard(&line) - was;
            check("a client hears it, once", told && more == 1, more);
        }
        drop(client.stdin.take());
        let done = client.wait();
        check("the listener ends", done.is_ok(), done);
    });
}

fn pickers() -> View {
    let day = |d| Date::new(2024, 10, d).unwrap();
    let (cal, due) = (signal(day(16)), signal(day(16)));
    let color = signal(Rgba::rgb(0x33, 0x66, 0x99));
    let hex = |c: Rgba| format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b);
    Row::new()
        .gap(16.0)
        .padding(12.0)
        .child(
            Column::new()
                .gap(12.0)
                .child(
                    DatePicker::new(cal)
                        .control_style(ControlStyle::Themed)
                        .style(DatePickerStyle::Calendar)
                        .until(day(18))
                        .on_change(|d| say(format!("cal {}", d.unwrap())))
                        .test_id("cal"),
                )
                .child(
                    DatePicker::new(due)
                        .control_style(ControlStyle::Themed)
                        .on_change(|d| say(format!("due {}", d.unwrap())))
                        .test_id("due"),
                ),
        )
        .child(
            Column::new()
                .gap(12.0)
                .child(
                    ColorPicker::new(color)
                        .style(ColorPickerStyle::Inline)
                        .hex_field(false)
                        .test_id("accent"),
                )
                .child(Text::dynamic(move || hex(color.get())).test_id("color"))
                .child(listed()),
        )
        .into()
}

/// A list of two rows that has the keyboard itself, the first row chosen.
fn listed() -> Surface {
    let chosen = signal(0usize);
    let row = move |i: usize, id: &str| {
        Surface::new()
            .width(160.0)
            .height(24.0)
            .a11y_role(AccessibilityRole::ListItem)
            .a11y_selected(move || chosen.get() == i)
            .test_id(id)
    };
    Surface::new()
        .a11y_role(AccessibilityRole::List)
        .on_key_press(move |key, _| {
            if key == Key::ArrowDown {
                chosen.set(1);
            }
            key == Key::ArrowDown
        })
        .test_id("list")
        .child(
            Column::new()
                .gap(12.0)
                .padding(12.0)
                .child(row(0, "row one"))
                .child(row(1, "row two")),
        )
}

/// What is on the screen around the edge of an element.
struct Edge {
    at: RECT,
    data: Vec<u8>,
}

impl Edge {
    /// How far outside and inside the edge a ring is looked for.
    const BAND: i32 = 4;

    fn of(d: &Driver, id: &str) -> Self {
        let r = d.rect(id);
        let by = Self::BAND;
        let at = RECT {
            left: r.left - by,
            top: r.top - by,
            right: r.right + by,
            bottom: r.bottom + by,
        };
        let from = POINT {
            x: at.left,
            y: at.top,
        };
        let data = desk::read_screen(from, at.right - at.left, at.bottom - at.top).unwrap();
        Self { at, data }
    }

    /// On how many of the four sides a line has come since, along most of it.
    fn new_lines(&self, now: &Self) -> usize {
        let (w, h) = (self.at.right - self.at.left, self.at.bottom - self.at.top);
        if (now.at.right - now.at.left, now.at.bottom - now.at.top) != (w, h) {
            return 0;
        }
        let differs = |x: i32, y: i32| {
            let i = ((y * w + x) * 4) as usize;
            (i..i + 3).any(|i| self.data[i].abs_diff(now.data[i]) > 60)
        };
        let across = |y: i32| (0..w).filter(|x| differs(*x, y)).count() as i32 > w / 2;
        let down = |x: i32| (0..h).filter(|y| differs(x, *y)).count() as i32 > h / 2;
        let deep = 2 * Self::BAND;
        [
            (0..deep).any(across),
            (h - deep..h).any(across),
            (0..deep).any(down),
            (w - deep..w).any(down),
        ]
        .into_iter()
        .filter(|has| *has)
        .count()
    }
}

pub fn picking() {
    let window = Window::new("Content", pickers).size(700.0, 460.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        d.look("pickers");
        let day = |day: u32| d.element(&format!("cal.2024-10-{day}"));
        let chosen = |of: u32| is_selected(&Driver::item_of(&day(of)));
        check("the 16th is chosen", chosen(16) && !chosen(17), ());
        // SAFETY: plain reads.
        let enabled = |of: u32| unsafe { day(of).CurrentIsEnabled() }.is_ok_and(|on| on.as_bool());
        check("the 19th cannot be", enabled(18) && !enabled(19), ());
        let at = d.mark();
        d.click("cal.2024-10-17");
        d.told("a click on the 17th", at, &["cal 2024-10-17"]);
        check("it is chosen", chosen(17) && !chosen(16), ());
        d.away();
        d.settle();
        std::thread::sleep(Duration::from_millis(200));
        let days = ["cal.2024-10-18", "cal.2024-10-19"];
        let before = days.map(|id| Edge::of(d, id));
        // The sides of each that have a line now. Days touch: the ring of one
        // is a line on one side of the next, too.
        let lines = |of: [&str; 2], before: &[Edge; 2]| {
            [0, 1].map(|i| before[i].new_lines(&Edge::of(d, of[i])))
        };
        d.key(VK_RIGHT);
        let on = wait(|| matches!(lines(days, &before), [4, 0..=1]));
        check("the ring is on the 18th", on, lines(days, &before));
        d.key(VK_RIGHT);
        d.until("the arrows reach the 19th", || {
            d.focused() == "cal.2024-10-19"
        });
        let on = wait(|| matches!(lines(days, &before), [0..=1, 4]));
        check("and the ring", on, lines(days, &before));
        d.look("the ring on the 19th");
        let at = d.mark();
        d.key(VK_RETURN);
        d.told("which cannot be chosen", at, &[]);

        check(
            "the month",
            d.words("due.month") == "October",
            d.words("due.month"),
        );
        let at = d.mark();
        // SAFETY: a UI Automation client.
        let done = unsafe { d.range("due.month").SetValue(3.0) };
        check("set it", done.is_ok(), done);
        d.told("the date follows", at, &["due 2024-03-16"]);

        let before = d.name("color");
        // SAFETY: a UI Automation client.
        let done = unsafe { d.range("accent.hue").SetValue(0.0) };
        check("set the hue", done.is_ok(), done);
        let red = wait(|| d.name("color") == "993333");
        check("the colour is red now", red, (before, d.name("color")));
        d.click("accent.hue");
        // To a pixel.
        let cyan = |name: String| ["339998", "339999", "339899"].contains(&&*name);
        let other = wait(|| cyan(d.name("color")));
        check("a press in the middle of the hues", other, d.name("color"));
        d.look("the panel");

        d.click("row one");
        d.until("the list has the keyboard", || d.focused() == "list");
        d.away();
        d.settle();
        std::thread::sleep(Duration::from_millis(200));
        let rows = ["row one", "row two"];
        let (before, around) = (rows.map(|id| Edge::of(d, id)), Edge::of(d, "list"));
        d.key(VK_DOWN);
        let on = wait(|| lines(rows, &before) == [0, 4]);
        check(
            "the ring is on the row that is chosen now",
            on,
            lines(rows, &before),
        );
        let list = around.new_lines(&Edge::of(d, "list"));
        check("and not around the list", list == 0, list);
        d.look("the ring on a row");
    });
    check("the app ends well", done.is_ok(), done);
}

// --- in a scroll view ----------------------------------------------------------

/// A list of 240 x 200 that scrolls: twenty rows of 40, 47 apart, each with a
/// label over its left half that lets a press through. The row that was pressed
/// is the chosen one; the list has the keyboard, not a row.
fn scrolled() -> View {
    let chosen = signal(None::<usize>);
    let mut rows = Column::new().gap(7.0);
    for i in 0..20 {
        let name = format!("row {i}");
        let (click, over) = (name.clone(), name.clone());
        rows = rows.child(
            Column::new()
                .child(
                    Surface::new()
                        .width(200.0)
                        .height(40.0)
                        .a11y_role(AccessibilityRole::ListItem)
                        .a11y_selected(move || chosen.get() == Some(i))
                        .on_hover(move |on| say(format!("over {over} {on}")))
                        .on_pointer_events(PointerMask::PRESS, move |event| {
                            if event.phase == PointerPhase::Down {
                                say(format!("pressed {click}"));
                                chosen.set(Some(i));
                            }
                        })
                        .test_id(name),
                )
                .child(
                    Text::new(format!("Label {i}"))
                        .width(100.0)
                        .height(40.0)
                        .margin(Edges {
                            top: -40.0,
                            ..Edges::default()
                        })
                        .test_id(format!("label {i}")),
                ),
        );
    }
    Column::new()
        .padding(Edges {
            top: 100.0,
            left: 20.0,
            ..Edges::default()
        })
        .child(
            Surface::new()
                .width(240.0)
                .height(200.0)
                .a11y_role(AccessibilityRole::List)
                .on_key_press(|key, _| key == Key::ArrowDown)
                .test_id("list")
                .child(Scroll::new(rows).test_id("view")),
        )
        .into()
}

pub fn in_scroll() {
    let window = Window::new("Content", scrolled).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        let top = |id: &str| f64::from(d.rect(id).top - d.rect("view").top) / d.scale();
        d.key(VK_TAB);
        d.until("the list has the keyboard", || d.focused() == "list");
        let start = top("row 4");
        d.wheel("view", 60.0, 1);
        d.until("the wheel scrolls over surfaces", || {
            top("row 4") < start - 20.0
        });
        d.is_still("row 4");
        d.away();
        // By where it stands now, not by where it was laid out.
        let at = d.mark();
        d.click("label 4");
        d.settle();
        d.away();
        d.told(
            "a press through a label, scrolled",
            at,
            &["over row 4 true", "pressed row 4", "over row 4 false"],
        );
        d.look("scrolled");
        // From the label to the row beside it and back: over the row all along.
        let at = d.mark();
        let r = d.rect("row 4");
        let y = (r.top + r.bottom) / 2;
        for x in [r.left + 30, r.right - 30, r.left + 30] {
            desk::move_to(POINT { x, y });
            d.settle();
        }
        d.told("the hover behind a label", at, &["over row 4 true"]);
        d.away();
        d.settle();
        d.told("and its end", at, &["over row 4 true", "over row 4 false"]);

        d.settle();
        let wait_a_frame = || std::thread::sleep(Duration::from_millis(200));
        wait_a_frame();
        let (row, list) = (Edge::of(d, "row 4"), Edge::of(d, "list"));
        let lines = |id: &str, before: &Edge| before.new_lines(&Edge::of(d, id));
        d.key(VK_DOWN);
        let on = wait(|| lines("row 4", &row) == 4);
        check("the ring is on the chosen row", on, lines("row 4", &row));
        let around = lines("list", &list);
        // The row is close to its edge.
        check("not around the list", around < 2, around);
        d.look("the ring in a scroll view");
        // Cut by the view, though not by the window: the list has it, so that
        // the focus still shows.
        d.wheel("view", 60.0, 6);
        d.away();
        let on = wait(|| lines("list", &list) == 4);
        check(
            "the ring is around the list once the row is cut",
            on,
            lines("list", &list),
        );
        d.look("the ring of the list");
    });
    check("the app ends well", done.is_ok(), done);
}

// --- a split view --------------------------------------------------------------

/// Two panes, 150 and the rest, as the core lays them out: the shell shows no
/// divider to drag.
pub fn split() {
    let pane = |id: &'static str| {
        Surface::new()
            .grow()
            .on_click(move || say(format!("clicked {id}")))
            .test_id(id)
            .child(Text::new(id))
    };
    let view = move || {
        SplitView::new()
            .pane(Pane::new(pane("left")).size(150.0).limits(100.0, 200.0))
            .pane(Pane::new(pane("right")))
            .into()
    };
    let window = Window::new("Content", view)
        .size(420.0, 420.0)
        .appearance(WindowAppearance::Light);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        d.print();
        let (left, right) = (d.rect("left"), d.rect("right"));
        let wide = f64::from(left.right - left.left) / d.scale();
        check(
            "the first pane is 150 wide",
            (wide - 150.0).abs() < 1.01,
            wide,
        );
        let gap = f64::from(right.left - left.right) / d.scale();
        check("a line's width between them", gap > 0.4 && gap < 2.01, gap);
        d.away();
        d.settle();
        std::thread::sleep(Duration::from_millis(200));
        // From within the first pane into the second, in its middle.
        let from = POINT {
            x: left.right - 6,
            y: (left.top + left.bottom) / 2,
        };
        let line = desk::read_screen(from, 12 + right.left - left.right, 1).unwrap();
        let shades: Vec<u8> = line.chunks(4).map(|pixel| pixel[1]).collect();
        let darker = shades.iter().filter(|s| **s + 8 < shades[0]).count();
        let seen = darker as i32 == right.left - left.right;
        check("the line shows, and only there", seen, &shades);
        // SAFETY: a UI Automation client.
        let lines = unsafe {
            d.automation
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_SeparatorControlTypeId.0),
                )
                .and_then(|only| d.root.FindAll(TreeScope_Descendants, &only))
                .and_then(|all| all.Length())
        };
        check("a separator for others", lines == Ok(1), &lines);
        for id in ["left", "right"] {
            let at = d.mark();
            d.click(id);
            d.told("a click", at, &[&format!("clicked {id}")]);
        }
        d.look("split");
    });
    check("the app ends well", done.is_ok(), done);
}

/// Two buttons as tabs, the first one chosen, and a bar that only runs.
fn tabs() -> View {
    let native = ControlStyle::Native;
    let chosen = signal(0usize);
    let tab = move |i: usize, id: &'static str| {
        Button::new(id)
            .control_style(native)
            .a11y_selected(move || chosen.get() == i)
            .on_click(move || {
                say(format!("tab {i}"));
                chosen.set(i);
            })
            .test_id(id)
    };
    let field = TextInput::new()
        .control_style(native)
        .a11y_label("Chosen")
        .a11y_selected(|| true);
    Column::new()
        .padding(10.0)
        .gap(6.0)
        .child(tab(0, "first"))
        .child(tab(1, "second"))
        .child(tab(2, "off").enabled(false))
        .child(Button::new("none").control_style(native).test_id("none"))
        .child(field.test_id("field"))
        .child(
            ProgressBar::new()
                .control_style(native)
                .indeterminate(|| true)
                .a11y_label("Copying")
                .width(200.0)
                .test_id("busy"),
        )
        .into()
}

pub fn of_kinds() {
    let app = App::new().window(Window::new("Content", tabs).size(420.0, 420.0));
    let done = run(app, WinUiBackend::new(), |d| {
        d.settle();
        let item = |id: &str| Driver::item_of(&d.element(id));
        check("the first is selected", is_selected(&item("first")), ());
        check("the second is not", !is_selected(&item("second")), ());
        check("a field can be", is_selected(&item("field")), ());
        let is = d.has("none", UIA_SelectionItemPatternId);
        check("a button that is no tab", !is, ());
        // SAFETY: a plain read.
        let name = unsafe { d.element("busy").CurrentName() };
        let good = name.as_ref().is_ok_and(|name| *name == "Copying");
        check("the bar has the app's name", good, name);
        let has = d.has("busy", UIA_RangeValuePatternId);
        check("that it has no value says it is busy", !has, ());

        let mut client = listener(d.hwnd);
        let at = d.mark();
        // SAFETY: a UI Automation client.
        let done = unsafe { item("second").Select() };
        check("select the second", done.is_ok(), done);
        d.told("a click", at, &["tab 1"]);
        check("it is selected", is_selected(&item("second")), ());
        check("the first no more", !is_selected(&item("first")), ());
        for id in ["first", "second"] {
            once(&format!("{id} says so"), &format!("{id} {}", SELECTED.0));
        }
        let at = d.mark();
        // SAFETY: a UI Automation client.
        let done = unsafe {
            [
                item("off").Select(),
                item("field").Select(),
                item("first").AddToSelection(),
                item("second").RemoveFromSelection(),
            ]
        };
        check("what it cannot do", done.iter().all(Result::is_err), done);
        d.told("and nothing is heard", at, &[]);
        drop(client.stdin.take());
        let done = client.wait();
        check("the listener ends", done.is_ok(), done);
    });
    check("the app ends well", done.is_ok(), done);
}
