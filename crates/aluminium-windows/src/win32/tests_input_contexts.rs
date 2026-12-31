//! Which windows an input method composes in (`input_method.rs`): every
//! window of the backend's there is, in a window with one of everything. A
//! window nobody thought of fails, for Windows gives it an input context.

use std::cell::Cell as Flag;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use aluminium_core::components::content::{Cell, List, ListRow, Table, TableColumn};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AlertButton, AlertOptions, AlertSuppression, ButtonRole, Mutation, Prop, WidgetKind,
};
use aluminium_core::show_alert;

use super::driver::Win32TestDriver;
use super::tests::{native, nth, serial, SETTLE};

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::Ime::{ImmGetContext, ImmReleaseContext};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, EnumThreadWindows, GetClassNameW};

fn has_context(hwnd: HWND) -> bool {
    // SAFETY: a live window of this thread; the context goes back.
    unsafe {
        let context = ImmGetContext(hwnd);
        let _ = ImmReleaseContext(hwnd, context);
        !context.is_invalid()
    }
}

/// Every window of this thread's, those inside another included.
fn windows() -> Vec<HWND> {
    unsafe extern "system" fn visit(hwnd: HWND, all: LPARAM) -> BOOL {
        // SAFETY: the vector below, which outlives the enumeration.
        unsafe { (*(all.0 as *mut Vec<HWND>)).push(hwnd) };
        true.into()
    }
    let mut roots: Vec<HWND> = Vec::new();
    // SAFETY: the vectors outlive the calls that fill them.
    unsafe {
        let into = LPARAM(&mut roots as *mut Vec<HWND> as isize);
        let _ = EnumThreadWindows(GetCurrentThreadId(), Some(visit), into);
        let mut all = roots.clone();
        for root in roots {
            let into = LPARAM(&mut all as *mut Vec<HWND> as isize);
            let _ = EnumChildWindows(Some(root), Some(visit), into);
        }
        all
    }
}

fn class(hwnd: HWND) -> String {
    let mut name = [0u16; 256];
    // SAFETY: a plain query; the buffer is valid for writes.
    let n = unsafe { GetClassNameW(hwnd, &mut name) }.max(0) as usize;
    String::from_utf16_lossy(&name[..n])
}

/// Windows that never have the focus: Windows' own for its input methods,
/// tooltips, and parts of ours that are only drawn or only clicked.
const NEVER_FOCUSED: [&str; 9] = [
    "IME",
    "MSCTFIME UI",
    "tooltips_class32",
    "msctls_updown32",
    // The list of a native `Select`: the focus stays in the combo box.
    "ComboLBox",
    "AluminiumFocusRing",
    "AluminiumScrollIndicator",
    "AluminiumCaption",
    "AluminiumTableBody",
];

/// The hidden window that hears Windows' broadcasts is of the class of the
/// app's windows, and never active.
fn hears_broadcasts(driver: &Win32TestDriver, hwnd: HWND) -> bool {
    driver.session().shared.shell_state().broadcast_hwnd == hwnd
}

/// What `hwnd` is, and whether an input method has business there.
fn expected(driver: &Win32TestDriver, hwnd: HWND) -> (String, bool) {
    let shell = driver.session().shared.shell_state();
    let st = driver.session().shared.state.borrow();
    let widget = st.widgets.iter().find(|(_, w)| w.hwnd == hwnd);
    if let Some((_, w)) = widget {
        let composes = matches!(
            w.kind,
            WidgetKind::TextInput
                | WidgetKind::TextArea
                | WidgetKind::NumberInput
                // The native one alone is a `Select` here.
                | WidgetKind::Select
                | WidgetKind::CellGrid
        );
        return (format!("{:?}", w.kind), composes);
    }
    let searches = shell.windows.values().filter_map(|w| w.bar.as_ref());
    if searches
        .flat_map(|bar| &bar.searches)
        .any(|f| f.edit == hwnd)
    {
        return ("search field".into(), true);
    }
    (class(hwnd), false)
}

/// Check every window; what was checked.
fn walk(driver: &Win32TestDriver) -> BTreeSet<String> {
    let (mut seen, mut wrong) = (BTreeSet::new(), Vec::new());
    for hwnd in windows() {
        if NEVER_FOCUSED.contains(&class(hwnd).as_str()) || hears_broadcasts(driver, hwnd) {
            continue;
        }
        let (what, composes) = expected(driver, hwnd);
        if has_context(hwnd) != composes {
            wrong.push(format!("{what} ({}): {}", class(hwnd), !composes));
        }
        seen.insert(what);
    }
    assert!(wrong.is_empty(), "input contexts: {wrong:#?}");
    seen
}

/// A window with one of everything that can have the focus, but for a web
/// view, whose browser has windows of its own.
fn app() -> App {
    App::new()
        .status_item(|| StatusItem::new("Status").icon(Icon::Cloud))
        .menu_bar(|| MenuBar::new().menu(Menu::new("File").item(MenuItem::new("New", || {}))))
        .window(
            Window::new("Everything", || {
                interval(20, || {
                    if ASK.take() {
                        ask();
                    }
                })
                .detach();
                let grid = CellGridHandle::new();
                let day = signal(Date::new(2026, 12, 31).unwrap());
                let colour = signal(Rgba::rgb(30, 90, 200));
                let log = LogHandle::new();
                Scroll::new(
                    Column::new()
                        .child(Button::new("Button"))
                        .child(Checkbox::new("Check"))
                        .child(Switch::new())
                        .child(RadioGroup::new(["One", "Two"]))
                        .child(Select::new(["One", "Two"]))
                        .child(Slider::new(0.0, 1.0))
                        .child(Surface::new().on_click(|| {}).child(Text::new("Click")))
                        .child(TextInput::new())
                        .child(SecureInput::new())
                        .child(TextArea::new().height(40.0))
                        .child(NumberInput::new(0.0, 9.0))
                        .child(DatePicker::new(day))
                        .child(ColorPicker::new(colour))
                        .child(LogView::new(&log).height(40.0))
                        .child(Surface::new().height(60.0).child(List::new(
                            || vec![1usize, 2],
                            |n| *n,
                            |n| ListRow::new(format!("Row {n}")),
                        )))
                        .child(
                            Surface::new().height(80.0).child(
                                Table::new(|| vec![1usize, 2], |n: &usize| *n)
                                    .label("Table")
                                    .column(TableColumn::new("a", "A", |n: &usize| {
                                        Cell::text(n.to_string())
                                    })),
                            ),
                        )
                        .child(
                            CellGrid::new(&grid)
                                .label("console")
                                .size(GridSize::Fixed {
                                    columns: 10,
                                    rows: 2,
                                })
                                .on_input(|_| {}),
                        ),
                )
                .into()
            })
            .style(WindowStyle::Unified)
            .toolbar(|| {
                Toolbar::new()
                    .item(ToolbarItem::button("Add").icon(Icon::Add))
                    .item(ToolbarItem::search("Search"))
            })
            .size(640.0, 480.0),
        )
}

thread_local! {
    /// The app shows its alert next.
    static ASK: Flag<bool> = const { Flag::new(false) };
}

fn ask() {
    let options = AlertOptions::new("Remove it?")
        .suppression(AlertSuppression::new("Don't ask again"))
        .button(AlertButton::new("Remove").role(ButtonRole::Default))
        .button(AlertButton::new("Cancel").role(ButtonRole::Cancel));
    show_alert(options, |_| {});
}

/// Every window, an alert's and a log's made again included.
fn check(app: App, more: &[&str]) {
    let mut driver = Win32TestDriver::new(app).expect("start the backend");
    driver.pump(SETTLE);
    let mut seen = walk(&driver);

    // Another wrapping makes the log's control again, and gives it the focus
    // of the one it replaces.
    let log = nth(&driver, WidgetKind::LogView, 0);
    driver.perform(log, NativeAction::Focus);
    let old = driver.hwnd(log);
    let set = Mutation::SetProp {
        id: log,
        prop: Prop::Wrap(false),
    };
    super::batch::apply_batch(&driver.session().shared.shell.shared, vec![set]).expect("apply");
    let new = driver.hwnd(log);
    assert_ne!(new, old, "the log's control is the old one");
    // SAFETY: a plain query.
    assert_eq!(Some(unsafe { GetFocus() }), new);
    walk(&driver);

    driver.hold_next_alert();
    ASK.set(true);
    driver.pump(SETTLE);
    let end = Instant::now() + Duration::from_secs(5);
    while super::tests_drawn_alerts::drawn(&driver).is_none() {
        assert!(Instant::now() < end, "no alert drawn in its window");
        driver.pump(Duration::from_millis(20));
    }
    seen.extend(walk(&driver));

    let everything = [
        "AluminiumWindow",
        "AluminiumTray",
        "AluminiumCommandBar",
        "AluminiumMenuBar",
        "search field",
        // The alert and its buttons and check box.
        "#32770",
        "Button",
        "TextInput",
        "SecureInput",
        "TextArea",
        "NumberInput",
        "LogView",
        "Table",
        "CellGrid",
        "Surface",
        "Scroll",
    ];
    for what in everything.iter().chain(more) {
        assert!(seen.contains(*what), "no {what} among {seen:?}");
    }
    assert!(driver.take_error().is_none());
}

#[test]
fn only_what_takes_text_has_an_input_context() {
    let _serial = serial();
    check(app(), &[]);
}

/// The native radio buttons are windows of their own.
#[test]
fn only_what_takes_text_has_an_input_context_natively() {
    let _serial = serial();
    check(
        native(app()),
        &["Checkbox", "Switch", "Select", "Slider", "RadioGroup"],
    );
}
