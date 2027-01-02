//! Controls that go while another program listens, for `content_probe`: it is told of
//! each, on XAML's next frame. `going-buttons`; `going-page` is a page with all kinds,
//! `going-hidden` one that is hidden first, `going-scrolled` the same in a scroll view
//! that stays. The other program is there until after the window has closed. A calendar
//! it scrolls too, and then has it show the year at times.

use std::sync::atomic::AtomicBool;

use aluminium::protocol::Date;
use aluminium_core::components::content::{BuildRows, Cell, Table, TableColumn};
use aluminium_core::{DatePicker, DatePickerStyle};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;

use super::state_cases::listener;
use super::*;

const NATIVE: ControlStyle = ControlStyle::Native;

/// How often something comes or goes.
const TIMES: u32 = 30;

/// The app takes the next step.
static STEPS: AtomicU32 = AtomicU32::new(0);

/// There is a calendar in what comes and goes.
static HAS_CALENDAR: AtomicBool = AtomicBool::new(false);

/// `view` of the step that the app is at.
fn going(view: fn(Signal<u32>) -> View, has_calendar: bool) {
    HAS_CALENDAR.store(has_calendar, Ordering::SeqCst);
    let view = move || -> View {
        let step = signal(0);
        interval(5, move || {
            if STEPS.swap(0, Ordering::SeqCst) > 0 {
                step.update(|step| *step += 1);
                say(format!("step {}", step.get()));
            }
        })
        .detach();
        Column::new()
            .padding(10.0)
            .child(plain("before"))
            .child(view(step))
            .child(plain("after"))
            .into()
    };
    let app = App::new().window(Window::new("Content", view).size(600.0, 560.0));
    let done = run(app, WinUiBackend::new(), |d| {
        d.settle();
        // It ends with this process.
        std::mem::forget(listener(d.hwnd));
        let automation = desk::automation().unwrap();
        let (mut scrolled, mut years) = (0, 0);
        for step in 1..=TIMES {
            let at = d.mark();
            STEPS.store(1, Ordering::SeqCst);
            d.ends("they come or go", at, &[&format!("step {step}")]);
            // Some go before anything asked for them.
            if step % 4 < 2 {
                // SAFETY: a UI Automation client.
                unsafe {
                    let root = automation.ElementFromHandle(d.hwnd).unwrap();
                    let all = automation.CreateTrueCondition().unwrap();
                    let _ = root.FindAll(TreeScope_Subtree, &all);
                    if scrolls_calendar(&automation, &root, f64::from(step)).is_ok() {
                        scrolled += 1;
                        if scrolled % 2 == 0 {
                            shows_year(&automation, &root).expect("the year of a calendar");
                            years += 1;
                        }
                    }
                }
            }
            // XAML tells on a frame.
            std::thread::sleep(Duration::from_millis(60));
        }
        println!("CALENDAR scrolled {scrolled}, years {years}");
        if HAS_CALENDAR.load(Ordering::SeqCst) {
            check("a calendar scrolls", scrolled > 0 && years > 0, scrolled);
        }
    });
    check("the app ends well", done.is_ok(), done);
}

/// Another program scrolls the calendar under `root`, if there is one, and asks what is
/// in it then.
fn scrolls_calendar(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    to: f64,
) -> windows::core::Result<()> {
    // SAFETY: a UI Automation client.
    unsafe {
        let id = VARIANT::from("MonthViewScrollViewer");
        let month = automation.CreatePropertyCondition(UIA_AutomationIdPropertyId, &id)?;
        let month = root.FindFirst(TreeScope_Descendants, &month)?;
        let scrolls = month.GetCurrentPattern(UIA_ScrollPatternId)?;
        let scrolls: IUIAutomationScrollPattern = scrolls.cast()?;
        scrolls.SetScrollPercent(UIA_ScrollPatternNoScroll, to)?;
        month.FindAll(TreeScope_Subtree, &automation.CreateTrueCondition()?)?;
        Ok(())
    }
}

/// The same by the button with the month's name: the months of a year.
fn shows_year(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
) -> windows::core::Result<()> {
    // SAFETY: a UI Automation client.
    unsafe {
        let id = VARIANT::from("HeaderButton");
        let head = automation.CreatePropertyCondition(UIA_AutomationIdPropertyId, &id)?;
        let head = root.FindFirst(TreeScope_Descendants, &head)?;
        let opens = head.GetCurrentPattern(UIA_InvokePatternId)?;
        opens.cast::<IUIAutomationInvokePattern>()?.Invoke()?;
        std::thread::sleep(Duration::from_millis(60));
        root.FindAll(TreeScope_Subtree, &automation.CreateTrueCondition()?)?;
        Ok(())
    }
}

/// `inside` is there, and is not, and so on.
fn comes(step: Signal<u32>, inside: fn() -> View) -> View {
    Dyn::new(move || match step.get() % 2 {
        0 => inside(),
        _ => Text::new("gone").into(),
    })
    .into()
}

fn buttons() -> View {
    Column::new()
        .child(plain("one"))
        .child(plain("two").enabled(false))
        .into()
}

fn choices() -> View {
    Column::new()
        .child(Checkbox::new("Check").control_style(NATIVE))
        .child(Switch::new().a11y_label("Switch").control_style(NATIVE))
        .child(RadioGroup::new(["Red", "Green"]).control_style(NATIVE))
        .into()
}

fn lists() -> View {
    Select::new(["One", "Two"]).control_style(NATIVE).into()
}

fn numbers() -> View {
    NumberInput::new(0.0, 10.0).control_style(NATIVE).into()
}

fn dates() -> View {
    let date = signal(Date::new(2026, 8, 12).unwrap());
    DatePicker::new(date)
        .control_style(NATIVE)
        .style(DatePickerStyle::Calendar)
        .into()
}

fn fields() -> View {
    Column::new()
        .child(
            TextInput::new()
                .control_style(NATIVE)
                .text(|| "text".to_string()),
        )
        .child(
            SecureInput::new()
                .control_style(NATIVE)
                .text(|| "secret".to_string()),
        )
        .into()
}

fn others() -> View {
    Column::new()
        .child(Slider::new(0.0, 10.0).control_style(NATIVE))
        .child(ProgressBar::new().control_style(NATIVE).value(|| 0.5))
        .child(Scroll::new(Text::new("text")).height(60.0))
        .into()
}

fn all() -> View {
    Column::new()
        .child(buttons())
        .child(choices())
        .child(lists())
        .child(numbers())
        .child(fields())
        .child(others())
        .child(dates())
        .into()
}

pub fn of_buttons() {
    going(|step| comes(step, buttons), false);
}

pub fn of_page() {
    going(|step| comes(step, all), true);
}

/// A page shows, then is hidden, then goes.
fn hides(step: Signal<u32>) -> View {
    // One page for both steps.
    let there = memo(move || step.get() % 3 != 2);
    Dyn::new(move || match there.get() {
        false => Text::new("gone").into(),
        true => Column::new()
            .hidden(move || step.get() % 3 == 1)
            .child(all())
            .into(),
    })
    .into()
}

pub fn of_hidden() {
    going(hides, true);
}

/// Rows with controls: others come, the table stays; then it goes too.
fn rows(step: Signal<u32>) -> View {
    let there = memo(move || step.get() % 4 != 3);
    Dyn::new(move || match there.get() {
        false => Text::new("gone").into(),
        true => Column::new()
            .height(300.0)
            .child(
                Table::new(
                    move || {
                        let first = step.get() % 4 * 5;
                        (first..first + 100).collect()
                    },
                    |n: &u32| *n,
                )
                .label("Rows")
                .build_rows(BuildRows::Visible)
                .column(TableColumn::new("name", "Name", |n: &u32| {
                    Cell::text(format!("Row {n}"))
                }))
                .column(TableColumn::new("act", "Act", |_: &u32| {
                    Cell::view(|| Button::new("Act").control_style(NATIVE))
                }))
                .column(TableColumn::new("pick", "Pick", |_: &u32| {
                    Cell::view(|| Checkbox::new("Pick").control_style(NATIVE))
                })),
            )
            .into(),
    })
    .into()
}

pub fn of_table() {
    going(rows, false);
}

/// What is around it stays, and a text beside it.
pub fn of_scrolled() {
    going(
        |step| {
            let inside = Column::new().child(Text::new("beside")).child(hides(step));
            Scroll::new(inside).height(440.0).into()
        },
        true,
    );
}
