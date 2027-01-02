//! Native tests for the WS-1 Phase B vocabulary: sibling order, Hidden,
//! focus, keyboard dispatch, tooltips, truncation, IME composition,
//! WindowScaleChanged, surface pointer interaction and the UI Automation
//! tree. Input goes through the thread's message queue (posted key and
//! mouse messages, `IsDialogMessageW`), as a user's would.

use std::time::Duration;

use aluminium_core::components::content::{Cell, Table, TableColumn};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Event, NativeParent, TextEdit, TextTabKey, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::runtime::UiCore;
use aluminium_core::view::{show_modal_overlay, OverlayPlacement};

use super::driver::Win32TestDriver;
use super::order::native_children;
use super::tests::{native, nth, screen_rect, serial, start, window, SETTLE};
use windows::Win32::System::SystemServices::{SS_ENDELLIPSIS, SS_PATHELLIPSIS};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardState, SetKeyboardState, VK_CONTROL, VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongW, IsWindowVisible, PostMessageW, SendMessageW, GWL_STYLE, WM_DPICHANGED,
    WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP,
};

/// The widgets directly under window 1, in native z-order (top first).
fn window_children(driver: &Win32TestDriver) -> Vec<WidgetId> {
    let st = driver.session().shared.state.borrow();
    native_children(&st, NativeParent::Window(WindowId(1)))
}

/// The visible text of each widget in `ids`.
fn texts(driver: &Win32TestDriver, ids: &[WidgetId]) -> Vec<String> {
    ids.iter()
        .map(|id| {
            driver
                .snapshot(*id)
                .and_then(|s| s.text)
                .unwrap_or_default()
        })
        .collect()
}

fn focus_events(events: &[Event]) -> Vec<(WidgetId, bool)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::FocusChanged { id, focused } => Some((*id, *focused)),
            _ => None,
        })
        .collect()
}

pub(super) fn button_named(driver: &Win32TestDriver, name: &str) -> WidgetId {
    driver
        .widgets()
        .into_iter()
        .find(|id| {
            driver
                .snapshot(*id)
                .is_some_and(|s| s.kind == WidgetKind::Button && s.text.as_deref() == Some(name))
        })
        .unwrap_or_else(|| panic!("no button {name:?}"))
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

// ---- sibling order ---------------------------------------------------------

#[test]
fn keyed_reorders_and_inserts_keep_native_order_in_document_order() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let items = signal(strings(&["a", "b", "c", "d"]));
        Column::new()
            .child(
                Button::new("shuffle").on_click(move || items.set(strings(&["d", "b", "a", "c"]))),
            )
            .child(
                Button::new("insert")
                    .on_click(move || items.update(|v| v.insert(2, "x".to_string()))),
            )
            .child(list_keyed(
                move || items.get(),
                |s: &String| s.clone(),
                |_, s| Text::new(s.clone()).into(),
            ))
            .into()
    }));
    let before = window_children(&driver);
    assert_eq!(
        texts(&driver, &before),
        strings(&["shuffle", "insert", "a", "b", "c", "d"])
    );
    let id_of = |driver: &Win32TestDriver, text: &str| {
        let ids = window_children(driver);
        ids.into_iter()
            .find(|id| driver.snapshot(*id).and_then(|s| s.text).as_deref() == Some(text))
            .unwrap()
    };
    let a = id_of(&driver, "a");

    driver.perform(button_named(&driver, "shuffle"), NativeAction::Click);
    driver.pump(SETTLE);
    let after = window_children(&driver);
    assert_eq!(
        texts(&driver, &after),
        strings(&["shuffle", "insert", "d", "b", "a", "c"]),
        "native z-order does not follow the keyed reorder"
    );
    assert_eq!(id_of(&driver, "a"), a, "a reordered row was recreated");

    driver.perform(button_named(&driver, "insert"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        texts(&driver, &window_children(&driver)),
        strings(&["shuffle", "insert", "d", "b", "x", "a", "c"]),
        "a mid-list insert landed out of document order"
    );
    assert!(driver.take_error().is_none());
}

#[test]
fn tab_visits_reordered_rows_in_document_order() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let items = signal(strings(&["one", "two", "three"]));
        Column::new()
            .child(list_keyed(
                move || items.get(),
                |s: &String| s.clone(),
                move |_, s| {
                    Button::new(s.clone())
                        .on_click(move || items.update(|v| v.reverse()))
                        .into()
                },
            ))
            .into()
    }));
    // Reverse the rows (a click does not move focus).
    driver.perform(button_named(&driver, "one"), NativeAction::Click);
    driver.pump(SETTLE);
    let first = button_named(&driver, "three");
    driver.perform(first, NativeAction::Focus);
    driver.pump(SETTLE);
    let mut visited = vec![driver.snapshot(first).unwrap().text.unwrap()];
    for _ in 0..2 {
        let focused = driver.focused().expect("a focused row");
        driver.press_key(focused, VK_TAB.0);
        driver.pump(SETTLE);
        let now = driver.focused().expect("a focused row");
        visited.push(driver.snapshot(now).unwrap().text.unwrap());
    }
    assert_eq!(visited, strings(&["three", "two", "one"]));
    assert!(driver.take_error().is_none());
}

// ---- Hidden ----------------------------------------------------------------

#[test]
fn hidden_hides_the_control_keeps_its_state_and_reports_lost_focus() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let hidden = signal(false);
        let text = signal(String::new());
        Column::new()
            .child(TextInput::new().bind(text).hidden(move || hidden.get()))
            .child(
                Button::new("toggle")
                    .shortcut(Shortcut::new(Key::Character('h'), Modifiers::CONTROL))
                    .on_click(move || hidden.update(|h| *h = !*h)),
            )
            .into()
    }));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::SetText("kept".into()));
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(focus_events(&driver.take_events()), vec![(input, true)]);

    // The button's key equivalent toggles, so no click moves focus to the
    // button (clicking a Win32 push button focuses it, as the mouse does).
    press_with_control(&mut driver, input, b'H');
    let hwnd = driver.hwnd(input).unwrap();
    // SAFETY: plain query.
    assert!(!unsafe { IsWindowVisible(hwnd) }.as_bool(), "still visible");
    assert!(driver.snapshot(input).unwrap().hidden);
    assert_eq!(
        focus_events(&driver.take_events()),
        vec![(input, false)],
        "hiding the focused input did not report the loss"
    );
    assert_eq!(
        driver.focused(),
        None,
        "native focus stayed on the hidden input"
    );

    let top = driver.session().shared.shell_state().windows[&1].hwnd;
    // Focus is on the window itself now: the shortcut still works there.
    press_with_control_on(&mut driver, top, b'H');
    let snap = driver.snapshot(input).unwrap();
    assert!(!snap.hidden);
    assert_eq!(
        snap.text.as_deref(),
        Some("kept"),
        "state lost while hidden"
    );
    assert!(!snap.focused);
    assert!(driver.take_error().is_none());
}

// ---- focus -----------------------------------------------------------------

#[test]
fn a_focus_request_focuses_the_control_and_reports_it_once() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let handle = FocusHandle::new();
        let target = handle.clone();
        Column::new()
            .child(TextInput::new())
            .child(TextInput::new().focus_handle(&handle))
            .child(Button::new("focus").on_click(move || target.focus()))
            .into()
    }));
    let second = nth(&driver, WidgetKind::TextInput, 1);
    assert_eq!(driver.focused(), None, "a control was focused at startup");
    driver.perform(button_named(&driver, "focus"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(second));
    assert_eq!(focus_events(&driver.take_events()), vec![(second, true)]);
    assert!(driver.take_error().is_none());
}

#[test]
fn a_focus_request_for_a_disabled_control_is_ignored() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let handle = FocusHandle::new();
        let target = handle.clone();
        Column::new()
            .child(TextInput::new().enabled(false).focus_handle(&handle))
            .child(Button::new("focus").on_click(move || target.focus()))
            .into()
    }));
    let button = button_named(&driver, "focus");
    // The click focuses the button (Win32 push buttons take focus when
    // clicked); the request for the disabled input changes nothing.
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(button));
    assert_eq!(focus_events(&driver.take_events()), vec![(button, true)]);
    assert!(driver.take_error().is_none());
}

#[test]
fn autofocus_focuses_at_startup_and_tells_the_app() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let focused = signal(false);
        Column::new()
            .child(TextInput::new())
            .child(
                TextInput::new()
                    .autofocus()
                    .on_focus(move |f| focused.set(f)),
            )
            .child(Text::dynamic(move || format!("focused {}", focused.get())))
            .into()
    }));
    let second = nth(&driver, WidgetKind::TextInput, 1);
    assert_eq!(driver.focused(), Some(second));
    let label = nth(&driver, WidgetKind::Label, 0);
    assert_eq!(
        driver.snapshot(label).unwrap().text.as_deref(),
        Some("focused true")
    );
    assert!(driver.take_error().is_none());
}

#[test]
fn a_reply_that_moves_focus_decides_what_is_reported_next() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let handle = FocusHandle::new();
        let target = handle.clone();
        Column::new()
            .child(TextInput::new().on_focus(move |f| {
                if f {
                    target.focus();
                }
            }))
            .child(TextInput::new().focus_handle(&handle))
            .into()
    }));
    let first = nth(&driver, WidgetKind::TextInput, 0);
    let second = nth(&driver, WidgetKind::TextInput, 1);
    driver.perform(first, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(second));
    assert_eq!(
        focus_events(&driver.take_events()),
        vec![(first, true), (first, false), (second, true)]
    );
    assert!(driver.take_error().is_none());
}

#[test]
fn tab_from_the_window_itself_enters_the_first_control() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .child(TextInput::new())
            .child(TextInput::new())
            .into()
    }));
    let first = nth(&driver, WidgetKind::TextInput, 0);
    assert_eq!(driver.focused(), None);
    let top = {
        let st = driver.session().shared.shell_state();
        st.windows[&1].hwnd
    };
    // SAFETY: posting to this thread's live window.
    unsafe {
        let _ = PostMessageW(
            Some(top),
            windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN,
            WPARAM(VK_TAB.0 as usize),
            LPARAM(1),
        );
    }
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(first));
    assert_eq!(focus_events(&driver.take_events()), vec![(first, true)]);
}

/// Tab and Shift+Tab leave a text area and a log view, in a window with a
/// focusable surface (`keyboard::tab`) and in one without (the dialog
/// manager), and none of Tab's combinations types a tab. An EDIT with several
/// lines wants every key, and hands Tab to a dialog that is not there.
#[test]
fn tab_leaves_a_control_with_several_lines() {
    let _serial = serial();
    for surface in [false, true] {
        let mut driver = start(window(move || {
            let log = LogHandle::new();
            log.append("a line\n");
            Column::new()
                .child(TextInput::new())
                .child(TextArea::new().bind(signal("kept".to_string())))
                .child(LogView::new(&log))
                .child(TextInput::new())
                .child(Surface::new().focusable(surface))
                .into()
        }));
        let stops = [
            nth(&driver, WidgetKind::TextInput, 0),
            nth(&driver, WidgetKind::TextArea, 0),
            nth(&driver, WidgetKind::LogView, 0),
            nth(&driver, WidgetKind::TextInput, 1),
        ];
        let area = stops[1];
        driver.perform(stops[0], NativeAction::Focus);
        driver.pump(SETTLE);
        let mut press = |key, modifiers| {
            driver.key_press(WindowId(1), key, modifiers).unwrap();
            driver.pump(SETTLE);
            let text = driver.snapshot(area).unwrap().text.unwrap();
            (driver.focused().unwrap(), text)
        };
        for (n, held) in [
            (1, Modifiers::NONE),
            (2, Modifiers::NONE),
            (3, Modifiers::NONE),
            (2, Modifiers::SHIFT),
            (1, Modifiers::SHIFT),
            (2, Modifiers::CONTROL),
            (1, Modifiers::CONTROL | Modifiers::SHIFT),
        ] {
            let (now, text) = press(Key::Tab, held);
            assert_eq!(now, stops[n], "with {held:?}, surface: {surface}");
            assert_eq!(text, "kept");
        }
        // Its text is not selected on the way in: the next key would
        // replace it.
        let (_, text) = press(Key::Character('x'), Modifiers::NONE);
        assert!(
            text.contains('x') && text.replace('x', "") == "kept",
            "{text:?}"
        );
        assert!(driver.take_error().is_none());
    }
}

/// With `TextTabKey::InsertsTab`: Tab types a tab the app hears of and Undo
/// takes back, Shift+Tab changes nothing, and Ctrl+Tab and Ctrl+Shift+Tab
/// leave, before the window's shortcut.
#[test]
fn an_editor_types_tabs_and_ctrl_tab_leaves_it() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    let both = Modifiers::CONTROL | Modifiers::SHIFT;
    for surface in [false, true] {
        let mut driver = start(window(move || {
            let text = signal("kept".to_string());
            let hits = signal(0);
            Column::new()
                .child(TextInput::new())
                .child(TextArea::new().bind(text).tab_key(TextTabKey::InsertsTab))
                .child(TextInput::new())
                .child(Surface::new().focusable(surface))
                .child(
                    Button::new("Next page")
                        .shortcut(Shortcut::new(Key::Tab, Modifiers::CONTROL))
                        .on_click(move || hits.update(|n| *n += 1)),
                )
                .child(Text::dynamic(move || {
                    format!("{:?} {}", text.get(), hits.get())
                }))
                .into()
        }));
        let (before, after) = (
            nth(&driver, WidgetKind::TextInput, 0),
            nth(&driver, WidgetKind::TextInput, 1),
        );
        let area = nth(&driver, WidgetKind::TextArea, 0);
        let label = nth(&driver, WidgetKind::Label, 0);
        let mut press = |from: WidgetId, key, modifiers| {
            driver.perform(from, NativeAction::Focus);
            driver.pump(SETTLE);
            driver.key_press(WindowId(1), key, modifiers).unwrap();
            driver.pump(SETTLE);
            let app = driver.snapshot(label).unwrap().text.unwrap();
            (driver.focused().unwrap(), app)
        };
        let (now, typed) = press(area, Key::Tab, Modifiers::NONE);
        assert_eq!(now, area, "surface: {surface}");
        assert!(
            typed.contains("\\t") && typed.replace("\\t", "") == "\"kept\" 0",
            "{typed}"
        );
        let same = |now| (now, typed.clone());
        assert_eq!(press(area, Key::Tab, Modifiers::SHIFT), same(area));
        assert_eq!(press(area, Key::Tab, Modifiers::CONTROL), same(after));
        assert_eq!(press(area, Key::Tab, both), same(before));
        let undone = press(area, Key::Character('z'), Modifiers::CONTROL);
        assert_eq!(undone, (area, "\"kept\" 0".to_string()));
        // A composition has the key first.
        driver.compose_text(area, "か").unwrap();
        for held in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::CONTROL, both] {
            driver.key_press(WindowId(1), Key::Tab, held).unwrap();
            driver.pump(SETTLE);
            assert_eq!(driver.focused(), Some(area), "{held:?}");
        }
        assert!(driver.take_error().is_none());
    }
}

/// A dialog with two fields and a text area of `tab`, over a field.
fn editor_in_a_modal(tab: Option<TextTabKey>) -> App {
    App::new().window(
        Window::new("Modal", move || {
            show_modal_overlay(OverlayPlacement::Center, move || {
                Column::new()
                    .child(TextInput::new().a11y_label("first"))
                    .child(TextInput::new().a11y_label("second"))
                    .child(editor("editor".to_string(), tab))
                    .into()
            });
            TextInput::new().a11y_label("behind").into()
        })
        .size(400.0, 300.0),
    )
}

/// A table of three rows, each a field, a text area of `tab` and a field,
/// between two fields.
fn editors_in_a_table(tab: Option<TextTabKey>) -> App {
    let input = |name: &'static str| {
        move |i: &u32| {
            let label = format!("{name} {i}");
            Cell::view(move || TextInput::new().a11y_label(label.clone()))
        }
    };
    let area = move |i: &u32| {
        let label = format!("editor {i}");
        Cell::view(move || editor(label.clone(), tab))
    };
    App::new().window(
        Window::new("Cells", move || {
            Column::new()
                .child(TextInput::new().a11y_label("before"))
                .child(
                    Table::new(|| vec![0u32, 1, 2], |i: &u32| *i)
                        .label("table")
                        .column(TableColumn::new("a", "A", input("first")))
                        .column(TableColumn::new("b", "B", area))
                        .column(TableColumn::new("c", "C", input("last"))),
                )
                .child(TextInput::new().a11y_label("after"))
                .into()
        })
        .size(600.0, 400.0),
    )
}

fn editor(label: String, tab: Option<TextTabKey>) -> TextArea {
    let area = TextArea::new().a11y_label(label);
    match tab {
        Some(tab) => area.tab_key(tab),
        None => area,
    }
}

/// Each of the keys that leave the text area `area` goes to `after`, or
/// back to `before`.
fn check_ways_out(
    driver: &mut Win32TestDriver,
    tab: Option<TextTabKey>,
    area: &str,
    [before, after]: [&str; 2],
) {
    let both = Modifiers::CONTROL | Modifiers::SHIFT;
    let mut ways = vec![(Modifiers::CONTROL, after), (both, before)];
    if tab.is_none() {
        ways.extend([(Modifiers::NONE, after), (Modifiers::SHIFT, before)]);
    }
    for (held, to) in ways {
        let now = tab_from(driver, area, held);
        assert_eq!(now.as_deref(), Some(to), "{tab:?} {area} {held:?}");
        let area = labelled(driver, area);
        assert_eq!(driver.snapshot(area).unwrap().text.as_deref(), Some(""));
    }
}

/// The widget labelled `label`.
fn labelled(driver: &Win32TestDriver, label: &str) -> WidgetId {
    let ids = driver.widgets().into_iter();
    let named = |id: &WidgetId| name_of(driver, *id).as_deref() == Some(label);
    ids.into_iter()
        .find(named)
        .unwrap_or_else(|| panic!("no {label}"))
}

fn name_of(driver: &Win32TestDriver, id: WidgetId) -> Option<String> {
    let st = driver.session().shared.state.borrow();
    Some(st.widgets.get(&id.0)?.a11y.label.clone())
}

/// Press Tab with `held` in the widget labelled `from`: the label of the
/// widget that has the focus then.
fn tab_from(driver: &mut Win32TestDriver, from: &str, held: Modifiers) -> Option<String> {
    let from = labelled(driver, from);
    driver.perform(from, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(from));
    driver.key_press(WindowId(1), Key::Tab, held).unwrap();
    driver.pump(SETTLE);
    name_of(driver, driver.focused()?)
}

/// From the last control of a dialog, an editor, Tab goes round to the first
/// one: never to what is behind the dialog.
#[test]
fn tab_from_an_editor_stays_in_the_modal_surface() {
    let _serial = serial();
    for tab in [None, Some(TextTabKey::InsertsTab)] {
        let mut driver = start(editor_in_a_modal(tab));
        check_ways_out(&mut driver, tab, "editor", ["second", "first"]);
    }
}

/// Tab leaves an editor in a table's cell for where it goes from any other
/// control there: the next one of the row, and from the last one what is
/// after the table.
#[test]
fn tab_leaves_an_editor_in_a_cell_of_a_table() {
    let _serial = serial();
    for tab in [None, Some(TextTabKey::InsertsTab)] {
        let mut driver = start(editors_in_a_table(tab));
        for row in 0..3 {
            let [first, area, last] = ["first", "editor", "last"].map(|n| format!("{n} {row}"));
            check_ways_out(&mut driver, tab, &area, [&first, &last]);
        }
        let out = tab_from(&mut driver, "last 2", Modifiers::NONE);
        assert_eq!(out.as_deref(), Some("after"));
    }
}

/// A table of `count` rows with two fields each, of which those at `disabled` are, and
/// which can be selected if `selects`, between two fields.
fn fields_in_a_table(count: u32, selects: bool, disabled: &'static [u32]) -> App {
    let input = |name: &'static str| {
        move |i: &u32| {
            let label = format!("{name} {i}");
            Cell::view(move || TextInput::new().a11y_label(label.clone()))
        }
    };
    App::new().window(
        Window::new("Cells", move || {
            let table = Table::new(move || (0..count).collect(), |i: &u32| *i)
                .label("table")
                .column(TableColumn::new("a", "A", input("first")))
                .column(TableColumn::new("b", "B", input("last")))
                .disabled(|i: &u32| disabled.contains(i));
            let table = match selects {
                true => table.selection(signal(None::<u32>)),
                false => table,
            };
            Column::new()
                .child(TextInput::new().a11y_label("before"))
                .child(table)
                .child(TextInput::new().a11y_label("after"))
                .into()
        })
        .size(600.0, 400.0),
    )
}

/// Tab goes from `way`'s first widget through the others, and Shift+Tab back.
fn check_way(driver: &mut Win32TestDriver, way: &[&str]) {
    let first = labelled(driver, way[0]);
    driver.perform(first, NativeAction::Focus);
    driver.pump(SETTLE);
    let back = way.iter().rev().skip(1);
    let steps = way[1..].iter().map(|to| (Modifiers::NONE, to));
    for (held, to) in steps.chain(back.map(|to| (Modifiers::SHIFT, to))) {
        driver.key_press(WindowId(1), Key::Tab, held).unwrap();
        driver.pump(SETTLE);
        let now = driver.focused().and_then(|id| name_of(driver, id));
        assert_eq!(now.as_deref(), Some(*to), "{held:?} of {way:?}");
    }
}

fn presses_down(driver: &mut Win32TestDriver, times: usize) {
    let table = labelled(driver, "table");
    driver.perform(table, NativeAction::Focus);
    for _ in 0..times {
        driver
            .key_press(WindowId(1), Key::ArrowDown, Modifiers::NONE)
            .unwrap();
        driver.pump(SETTLE);
    }
}

/// From a table Tab goes through the controls of the row that has the arrow keys, and
/// then on from the table: also where no row can be selected.
#[test]
fn tab_goes_through_the_controls_of_the_row_with_the_arrow_keys() {
    let _serial = serial();
    for selects in [true, false] {
        let mut driver = start(fields_in_a_table(100, selects, &[]));
        presses_down(&mut driver, 3);
        check_way(
            &mut driver,
            &["before", "table", "first 2", "last 2", "after"],
        );
        presses_down(&mut driver, 1);
        check_way(&mut driver, &["table", "first 3", "last 3", "after"]);
        // From a control of another row through those of that one; from outside to the
        // row with the arrow keys again.
        for (from, held, to) in [
            ("first 1", Modifiers::NONE, "last 1"),
            ("last 1", Modifiers::NONE, "after"),
            ("last 1", Modifiers::SHIFT, "first 1"),
            ("first 1", Modifiers::SHIFT, "table"),
            ("after", Modifiers::SHIFT, "last 3"),
        ] {
            let now = tab_from(&mut driver, from, held);
            assert_eq!(now.as_deref(), Some(to), "{held:?} from {from}");
        }
        assert!(driver.take_error().is_none());
    }
}

/// Without such a row it goes through the controls of all rows in view, row by row, also
/// when the upper ones were built last.
#[test]
fn tab_goes_through_the_rows_in_view_in_their_order() {
    let _serial = serial();
    let mut driver = start(fields_in_a_table(100, true, &[]));
    check_way(
        &mut driver,
        &["table", "first 0", "last 0", "first 1", "last 1"],
    );
    let table = labelled(&driver, "table");
    driver.scroll_table(table, 60).unwrap();
    driver.pump(SETTLE);
    driver.scroll_table(table, 40).unwrap();
    driver.pump(SETTLE);
    let first = driver.table_rows_in_view(table).unwrap()[0];
    assert!((36..=41).contains(&first), "{first}");
    let names: Vec<String> = (first..first + 3)
        .flat_map(|row| [format!("first {row}"), format!("last {row}")])
        .collect();
    let mut way = vec!["table"];
    way.extend(names.iter().map(String::as_str));
    check_way(&mut driver, &way);
}

/// The arrow keys pass a disabled row by: its controls come with those of the row before
/// it. Where all rows are disabled, those of each are there.
#[test]
fn tab_reaches_the_controls_of_disabled_rows() {
    let _serial = serial();
    let mut driver = start(fields_in_a_table(6, true, &[0, 2, 3]));
    presses_down(&mut driver, 1);
    let with_1 = [
        "table", "first 0", "last 0", "first 1", "last 1", "first 2", "last 2", "first 3",
        "last 3", "after",
    ];
    check_way(&mut driver, &with_1);
    presses_down(&mut driver, 1);
    check_way(&mut driver, &["table", "first 4", "last 4", "after"]);
    drop(driver);
    let mut driver = start(fields_in_a_table(2, true, &[0, 1]));
    presses_down(&mut driver, 1);
    let all = ["table", "first 0", "last 0", "first 1", "last 1", "after"];
    check_way(&mut driver, &all);
}

/// A table with a header that sorts is two stops: its header, where Left and Right go
/// from title to title and Space or Return ask for the order, and then its rows.
#[test]
fn tab_goes_to_the_header_of_a_table_before_its_rows() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let text = |i: &u32| Cell::text(format!("Machine {i}"));
        let table = Table::new(|| (0..5).collect(), |i: &u32| *i)
            .label("table")
            .column(TableColumn::new("a", "A", text).sort_by(u32::cmp))
            .column(TableColumn::new("b", "B", text))
            .column(TableColumn::new("c", "C", text).sort_by(u32::cmp))
            .selection(signal(None::<u32>));
        Column::new()
            .child(TextInput::new().a11y_label("before"))
            .child(table)
            .child(TextInput::new().a11y_label("after"))
            .into()
    }));
    let table = labelled(&driver, "table");
    let title = |d: &Win32TestDriver| super::table::tests::title(d, table);
    let lead = |d: &Win32TestDriver| d.table_selection(table).unwrap().lead;
    let sorts = |d: &mut Win32TestDriver| {
        let events = d.take_events().into_iter();
        events
            .filter(|e| matches!(e, Event::SortRequested { id, .. } if *id == table))
            .count()
    };
    let press = |d: &mut Win32TestDriver, key: Key, held: Modifiers| {
        d.key_press(WindowId(1), key, held).unwrap();
        d.pump(SETTLE);
    };
    const NONE: Modifiers = Modifiers::NONE;

    assert_eq!(
        tab_from(&mut driver, "before", NONE).as_deref(),
        Some("table")
    );
    assert_eq!(title(&driver), Some(0));
    driver.take_events();
    press(&mut driver, Key::ArrowDown, NONE);
    assert_eq!(lead(&driver), None, "the keys are the header's");
    press(&mut driver, Key::ArrowLeft, NONE);
    assert_eq!(title(&driver), Some(0));
    press(&mut driver, Key::ArrowRight, NONE);
    assert_eq!(title(&driver), Some(1));
    press(&mut driver, Key::Space, NONE);
    assert_eq!(sorts(&mut driver), 0, "a column that does not sort");
    press(&mut driver, Key::ArrowRight, NONE);
    press(&mut driver, Key::ArrowRight, NONE);
    assert_eq!(title(&driver), Some(2));
    press(&mut driver, Key::Space, NONE);
    press(&mut driver, Key::Enter, NONE);
    assert_eq!(sorts(&mut driver), 2);
    assert_eq!(title(&driver), Some(2));

    press(&mut driver, Key::Tab, NONE);
    assert_eq!((driver.focused(), title(&driver)), (Some(table), None));
    press(&mut driver, Key::ArrowDown, NONE);
    assert_eq!(lead(&driver), Some(0));
    press(&mut driver, Key::Tab, Modifiers::SHIFT);
    // The sorted one.
    assert_eq!((driver.focused(), title(&driver)), (Some(table), Some(2)));
    press(&mut driver, Key::Tab, Modifiers::SHIFT);
    assert_eq!(driver.focused(), Some(labelled(&driver, "before")));

    // Back from what is after it: to the rows first.
    let back = tab_from(&mut driver, "after", Modifiers::SHIFT);
    assert_eq!((back.as_deref(), title(&driver)), (Some("table"), None));
    press(&mut driver, Key::Tab, Modifiers::SHIFT);
    assert_eq!(title(&driver), Some(2));
    driver.click_table_row(table, 1, NONE).unwrap();
    assert_eq!((lead(&driver), title(&driver)), (Some(1), None), "a click");
    assert!(driver.take_error().is_none());
}

/// A table whose header is a stop of Tab, labelled `label`.
pub(super) fn sorting_table(label: &'static str) -> Table<u32, u32> {
    let text = |i: &u32| Cell::text(format!("Machine {i}"));
    Table::new(|| (0..5).collect(), |i: &u32| *i)
        .label(label)
        .column(TableColumn::new("a", "A", text).sort_by(u32::cmp))
        .column(TableColumn::new("b", "B", text))
        .selection(signal(None::<u32>))
}

/// Only Tab goes to the header first: a window opens with the keyboard on no title, and
/// any other focus, also one that comes back with the window, has the keys at the rows.
#[test]
fn only_tab_goes_to_the_header_first() {
    use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows::Win32::UI::WindowsAndMessaging::{WA_ACTIVE, WA_INACTIVE, WM_ACTIVATE};
    let _serial = serial();
    let mut driver = start(window(|| {
        let open = || {
            show_modal_overlay(OverlayPlacement::Center, || sorting_table("dialog").into());
        };
        Column::new()
            .child(sorting_table("table"))
            .child(Button::new("Open").a11y_label("open").on_click(open))
            .into()
    }));
    let table = labelled(&driver, "table");
    let title = |d: &Win32TestDriver, id| super::table::tests::title(d, id);
    let lead = |d: &Win32TestDriver, id| d.table_selection(id).unwrap().lead;
    let press = |d: &mut Win32TestDriver, key: Key| {
        d.key_press(WindowId(1), key, Modifiers::NONE).unwrap();
        d.pump(SETTLE);
    };
    let top = {
        let st = driver.session().shared.shell_state();
        st.windows[&1].hwnd
    };

    // No control has the keyboard as the window opens, and no title.
    assert_eq!((driver.focused(), title(&driver, table)), (None, None));
    driver.perform(table, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(
        (driver.focused(), title(&driver, table)),
        (Some(table), None)
    );
    press(&mut driver, Key::ArrowDown);
    assert_eq!(lead(&driver, table), Some(0), "the first row");

    // From the window itself, Tab is the user's.
    // SAFETY: this thread's own live window.
    let _ = unsafe { SetFocus(Some(top)) };
    driver.pump(SETTLE);
    press(&mut driver, Key::Tab);
    assert_eq!(
        (driver.focused(), title(&driver, table)),
        (Some(table), Some(0))
    );

    // The window is left, and comes back.
    // SAFETY: messages to this thread's own live window.
    unsafe {
        SendMessageW(top, WM_ACTIVATE, Some(WPARAM(WA_INACTIVE as usize)), None);
        let _ = SetFocus(None);
        SendMessageW(top, WM_ACTIVATE, Some(WPARAM(WA_ACTIVE as usize)), None);
    }
    driver.pump(SETTLE);
    assert_eq!(
        (driver.focused(), title(&driver, table)),
        (Some(table), None)
    );
    press(&mut driver, Key::ArrowDown);
    assert_eq!(lead(&driver, table), Some(1), "the next row");

    // A dialog, whose first control is a table.
    let open = labelled(&driver, "open");
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    let dialog = labelled(&driver, "dialog");
    assert_eq!(title(&driver, dialog), None);
    driver.perform(dialog, NativeAction::Focus);
    driver.pump(SETTLE);
    press(&mut driver, Key::ArrowDown);
    assert_eq!(
        lead(&driver, dialog),
        Some(0),
        "the first row of the dialog"
    );
    assert!(driver.take_error().is_none());
}

// ---- tooltips --------------------------------------------------------------

#[test]
fn tooltip_text_reads_back_and_follows_the_prop() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let tip = signal("Saves the file".to_string());
        Column::new()
            .child(Button::new("Save").tooltip(move || tip.get()))
            .child(Button::new("next").on_click(move || {
                tip.update(|t| {
                    *t = if t.starts_with("Saves") {
                        "Writes to disk".into()
                    } else {
                        String::new()
                    }
                })
            }))
            .into()
    }));
    let save = button_named(&driver, "Save");
    let next = button_named(&driver, "next");
    assert_eq!(driver.tooltip(save).as_deref(), Some("Saves the file"));
    assert_eq!(driver.tooltip(next), None);
    driver.perform(next, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.tooltip(save).as_deref(), Some("Writes to disk"));
    driver.perform(next, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.tooltip(save), None, "an empty tooltip was kept");
    assert!(driver.take_error().is_none());
}

// ---- keyboard dispatch -----------------------------------------------------

pub(super) fn keyboard_form() -> App {
    window(|| {
        let log = signal(Vec::<String>::new());
        let push = move |s: &'static str| move || log.update(|l| l.push(s.to_string()));
        Column::new()
            .child(TextInput::new().on_submit(push("submit")))
            .child(
                Button::new("OK")
                    .role(ButtonRole::Default)
                    .on_click(push("ok")),
            )
            .child(
                Button::new("Cancel")
                    .role(ButtonRole::Cancel)
                    .on_click(push("cancel")),
            )
            .child(
                Button::new("Save")
                    .shortcut(Shortcut::new(Key::Character('s'), Modifiers::CONTROL))
                    .on_click(push("save")),
            )
            .child(Button::new("Other").on_click(push("other")))
            .child(Text::dynamic(move || log.get().join(",")))
            .into()
    })
}

/// Press Control+`key` on `id`'s control: Control is held in this
/// thread's key state, as the keyboard leaves it while the key goes down.
fn press_with_control(driver: &mut Win32TestDriver, id: WidgetId, key: u8) {
    let hwnd = driver.hwnd(id).expect("a native control");
    press_with_control_on(driver, hwnd, key);
}

/// [`press_with_control`] for any window of the session.
fn press_with_control_on(driver: &mut Win32TestDriver, hwnd: HWND, key: u8) {
    let mut keys = [0u8; 256];
    // SAFETY: the buffer is the documented 256 bytes; posting to a live
    // window of this thread.
    unsafe {
        GetKeyboardState(&mut keys).expect("GetKeyboardState");
        let saved = keys;
        keys[VK_CONTROL.0 as usize] = 0x80;
        SetKeyboardState(&keys).expect("SetKeyboardState");
        let _ = PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(usize::from(key)), LPARAM(1));
        let _ = PostMessageW(
            Some(hwnd),
            WM_KEYUP,
            WPARAM(usize::from(key)),
            LPARAM(0xC000_0001u32 as isize),
        );
        driver.pump(SETTLE);
        let _ = SetKeyboardState(&saved);
    }
}

pub(super) fn log_text(driver: &Win32TestDriver) -> String {
    let label = nth(driver, WidgetKind::Label, 0);
    driver.snapshot(label).unwrap().text.unwrap_or_default()
}

#[test]
fn return_submits_a_text_input_then_clicks_the_default_button() {
    let _serial = serial();
    let mut driver = start(keyboard_form());
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.press_key(input, VK_RETURN.0);
    driver.pump(SETTLE);
    assert_eq!(log_text(&driver), "submit,ok");
    let ok = button_named(&driver, "OK");
    let events = driver.take_events();
    let submitted = events
        .iter()
        .position(|e| *e == Event::Submitted { id: input });
    let clicked = events.iter().position(|e| *e == Event::Clicked { id: ok });
    assert!(
        submitted.is_some() && clicked.is_some() && submitted < clicked,
        "{events:?}"
    );
    assert!(driver.take_error().is_none());
}

#[test]
fn escape_clicks_the_cancel_button() {
    let _serial = serial();
    let mut driver = start(keyboard_form());
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.press_key(input, VK_ESCAPE.0);
    driver.pump(SETTLE);
    assert_eq!(log_text(&driver), "cancel");
}

/// Whether `id`'s push button carries the default emphasis.
fn emphasised(driver: &Win32TestDriver, id: WidgetId) -> bool {
    let hwnd = driver.hwnd(id).unwrap();
    // SAFETY: plain query.
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32 & 0xF;
    style == windows::Win32::UI::WindowsAndMessaging::BS_DEFPUSHBUTTON as u32
}

/// "Who owns Return" on Windows (`ReturnKey::FocusedControl`): the
/// focused push button takes plain Return and clicks; the default button
/// does not fire. (Until wave 4 the default button fired here.)
#[test]
fn return_on_a_focused_push_button_clicks_it_not_the_default_button() {
    let _serial = serial();
    let mut driver = start(keyboard_form());
    let other = button_named(&driver, "Other");
    driver.perform(other, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.press_key(other, VK_RETURN.0);
    driver.pump(SETTLE);
    assert_eq!(log_text(&driver), "other");
    let ok = button_named(&driver, "OK");
    let clicks: Vec<_> = driver
        .take_events()
        .into_iter()
        .filter(|e| matches!(e, Event::Clicked { .. }))
        .collect();
    assert_eq!(clicks, vec![Event::Clicked { id: other }], "one owner");
    assert!(!clicks.contains(&Event::Clicked { id: ok }));
}

/// The default emphasis (`BS_DEFPUSHBUTTON`) moves to a focused push
/// button and back to the `Default` button when focus leaves buttons.
#[test]
fn the_default_emphasis_follows_a_focused_push_button() {
    let _serial = serial();
    let mut driver = start(keyboard_form());
    let ok = button_named(&driver, "OK");
    let other = button_named(&driver, "Other");
    assert!(emphasised(&driver, ok) && !emphasised(&driver, other));
    driver.perform(other, NativeAction::Focus);
    driver.pump(SETTLE);
    assert!(
        emphasised(&driver, other) && !emphasised(&driver, ok),
        "the focused button did not take the emphasis"
    );
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    assert!(
        emphasised(&driver, ok) && !emphasised(&driver, other),
        "the emphasis did not return to the default button"
    );
}

/// A focused clickable surface takes plain Return on Windows too (after
/// reporting `KeyDown`), and the default button does not fire.
#[test]
fn return_on_a_focused_clickable_surface_clicks_it_not_the_default_button() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let log = signal(Vec::<String>::new());
        let push = move |s: &'static str| move || log.update(|l| l.push(s.to_string()));
        Column::new()
            .child(
                Surface::new()
                    .width(80.0)
                    .height(30.0)
                    .focusable(true)
                    .on_click(push("surface")),
            )
            .child(
                Button::new("OK")
                    .role(ButtonRole::Default)
                    .on_click(push("ok")),
            )
            .child(Text::dynamic(move || log.get().join(",")))
            .into()
    }));
    let surface = nth(&driver, WidgetKind::Surface, 0);
    driver.perform(surface, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.press_key(surface, VK_RETURN.0);
    driver.pump(SETTLE);
    assert_eq!(log_text(&driver), "surface");
}

/// A surface disabled through the core (`Prop::Enabled(false)`, which on a
/// surface reaches only its themed state) does not press on Return while
/// it keeps focus.
#[test]
fn a_disabled_focused_surface_does_not_press_on_return() {
    use aluminium_core::protocol::{Mutation, Prop};
    let _serial = serial();
    let mut driver = start(window(|| {
        let log = signal(Vec::<String>::new());
        Column::new()
            .child(
                Surface::new()
                    .width(80.0)
                    .height(30.0)
                    .focusable(true)
                    .a11y_role(AccessibilityRole::Button)
                    .on_click(move || log.update(|l| l.push("surface".to_string()))),
            )
            .child(Text::dynamic(move || log.get().join(",")))
            .into()
    }));
    let surface = nth(&driver, WidgetKind::Surface, 0);
    driver.perform(surface, NativeAction::Focus);
    driver.pump(SETTLE);
    super::batch::apply_batch(
        &driver.session().shared.shell.shared,
        vec![Mutation::SetProp {
            id: surface,
            prop: Prop::Enabled(false),
        }],
    )
    .expect("apply");
    driver.press_key(surface, VK_RETURN.0);
    driver.pump(SETTLE);
    driver.press_key(surface, VK_SPACE.0);
    driver.pump(SETTLE);
    assert_eq!(log_text(&driver), "");
}

#[test]
fn a_key_equivalent_clicks_its_button() {
    let _serial = serial();
    let mut driver = start(keyboard_form());
    let other = button_named(&driver, "Other");
    driver.perform(other, NativeAction::Focus);
    press_with_control(&mut driver, other, b'S');
    assert_eq!(log_text(&driver), "save");
}

// ---- truncation ------------------------------------------------------------

#[test]
fn truncating_labels_get_the_static_ellipsis_styles() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .width(120.0)
            .child(Text::new("A label far too long to fit in its box").truncation(Truncation::End))
            .child(
                Text::new("C:\\a\\rather\\long\\path\\to\\a\\file.txt")
                    .truncation(Truncation::Middle),
            )
            .child(Text::new("Not truncated"))
            .into()
    }));
    let style = |n: usize| {
        let hwnd = driver.hwnd(nth(&driver, WidgetKind::Label, n)).unwrap();
        // SAFETY: plain query.
        (unsafe { GetWindowLongW(hwnd, GWL_STYLE) }) as u32
    };
    assert_ne!(style(0) & SS_ENDELLIPSIS.0, 0);
    assert_ne!(style(1) & SS_PATHELLIPSIS.0, 0);
    assert_eq!(style(2) & (SS_ENDELLIPSIS.0 | SS_PATHELLIPSIS.0), 0);
}

// ---- WindowScaleChanged ----------------------------------------------------

#[test]
fn a_dpi_change_reports_the_new_window_scale() {
    let _serial = serial();
    let mut driver = start(window(|| Column::new().child(Text::new("scale")).into()));
    let top = {
        let st = driver.session().shared.shell_state();
        st.windows[&1].hwnd
    };
    let rect: RECT = screen_rect(top);
    // SAFETY: WM_DPICHANGED's lParam points at the suggested rectangle,
    // which outlives the synchronous send (the system sends it too).
    unsafe {
        SendMessageW(
            top,
            WM_DPICHANGED,
            Some(WPARAM(144 << 16 | 144)),
            Some(LPARAM(&rect as *const RECT as isize)),
        );
    }
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(
        events.contains(&Event::WindowScaleChanged {
            window: WindowId(1),
            scale: 1.5
        }),
        "no WindowScaleChanged in {events:?}"
    );
    assert!(driver.take_error().is_none());
}

// ---- IME composition -------------------------------------------------------

#[test]
fn a_text_write_during_composition_is_held_then_discarded_and_the_commit_stands() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    let text = signal(String::new());
    let mut driver = start(window(move || TextInput::new().bind(text).into()));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    let hwnd = driver.hwnd(input).unwrap();
    driver.perform(input, NativeAction::Focus);
    // SAFETY (posts below): posting to a live control of this thread.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_IME_STARTCOMPOSITION, WPARAM(0), LPARAM(0));
    }
    driver.pump(SETTLE);
    // The core does not know about the composition yet: its write reaches
    // the backend, which must hold it. No press writes it: that would end the
    // composition.
    let write = driver.core().handle().setter(&text);
    write.set("from the app".into());
    driver.pump(SETTLE);
    assert_eq!(
        driver.snapshot(input).unwrap().text.as_deref(),
        Some(""),
        "a Text was applied while composing"
    );
    driver.take_events();
    driver.perform(input, NativeAction::SetText("か".into()));
    driver.pump(SETTLE);
    assert!(
        driver.take_events().contains(&Event::TextEdited(
            TextEdit::new(input, "か").composing(true)
        )),
        "a provisional edit was not reported as composing"
    );
    // The input method commits: its result string, then the end.
    unsafe {
        let _ = PostMessageW(
            Some(hwnd),
            WM_IME_COMPOSITION,
            WPARAM(0),
            LPARAM(windows::Win32::UI::Input::Ime::GCS_RESULTSTR.0 as isize),
        );
        let _ = PostMessageW(Some(hwnd), WM_IME_ENDCOMPOSITION, WPARAM(0), LPARAM(0));
    }
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(
        events.contains(&Event::TextEdited(
            TextEdit::new(input, "か").discarded_text(true)
        )),
        "the end of the composition was not reported with the discard: {events:?}"
    );
    // A bound input keeps the committed text (the user's commit wins).
    assert_eq!(driver.snapshot(input).unwrap().text.as_deref(), Some("か"));
    assert!(driver.take_error().is_none());
}

#[test]
fn a_text_write_outside_composition_applies_at_once() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let text = signal(String::new());
        Column::new()
            .child(TextInput::new().bind(text))
            .child(Button::new("write").on_click(move || text.set("from the app".into())))
            .into()
    }));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(button_named(&driver, "write"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        driver.snapshot(input).unwrap().text.as_deref(),
        Some("from the app")
    );
}

// ---- surfaces --------------------------------------------------------------

/// Whether `id` was hovered at the end of `events`, if they say.
fn last_hover(events: &[Event], id: WidgetId) -> Option<bool> {
    events.iter().rev().find_map(|e| match e {
        Event::HoverChanged { id: of, hovered } if *of == id => Some(*hovered),
        _ => None,
    })
}

/// Point at the surface `id`, which is hovered then. A window of another
/// program that lies over the spot for a moment ends the hover. For a user it
/// comes back when that window goes, as Windows sends a move then, but the
/// driver drops the moves it did not make: so point at it again.
fn hover(driver: &mut Win32TestDriver, id: WidgetId) {
    let mut seen = Vec::new();
    for _ in 0..5 {
        driver.perform(id, NativeAction::Hover(true));
        driver.pump(SETTLE);
        seen.extend(driver.take_events());
        if last_hover(&seen, id) == Some(true) {
            return;
        }
    }
    panic!("the surface does not stay hovered: {seen:?}");
}

#[test]
fn a_clickable_surface_reports_clicks_hover_and_space() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let clicks = signal(0u32);
        let hovered = signal(false);
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .padding(20.0)
                    .on_click(move || clicks.update(|n| *n += 1))
                    .on_hover(move |h| hovered.set(h))
                    .child(Text::dynamic(move || {
                        format!("clicks {} hovered {}", clicks.get(), hovered.get())
                    })),
            )
            .into()
    }));
    let surface = nth(&driver, WidgetKind::Surface, 0);
    driver.perform(surface, NativeAction::Click);
    driver.pump(SETTLE);
    assert!(driver
        .take_events()
        .contains(&Event::Clicked { id: surface }));

    // Start from outside: the real cursor may rest where the surface
    // appeared, and Windows then reports a real move over it during the
    // click, so the surface could already be hovered.
    driver.perform(surface, NativeAction::Hover(false));
    driver.pump(SETTLE);
    driver.take_events();
    hover(&mut driver, surface);
    driver.perform(surface, NativeAction::Hover(false));
    driver.pump(SETTLE);
    let left = driver.take_events();
    assert_eq!(last_hover(&left, surface), Some(false), "{left:?}");

    // A clickable surface is focusable: Space clicks it.
    driver.perform(surface, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.press_key(surface, VK_SPACE.0);
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(events.contains(&Event::KeyDown {
        id: surface,
        key: Key::Space,
        modifiers: Modifiers::NONE
    }));
    assert!(
        events.contains(&Event::Clicked { id: surface }),
        "{events:?}"
    );
    let label = nth(&driver, WidgetKind::Label, 0);
    assert_eq!(
        driver.snapshot(label).unwrap().text.as_deref(),
        Some("clicks 2 hovered false")
    );
    assert!(driver.take_error().is_none());
}

/// A hovered surface that another widget comes to cover where the pointer
/// is (an overlay with a clickable panel, raised over it) is no longer
/// hovered, though the pointer is still inside its rectangle: the widget
/// on top has the pointer.
#[test]
fn a_surface_covered_under_the_pointer_is_no_longer_hovered() {
    use windows::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .padding(20.0)
            .gap(12.0)
            .child(Button::new("Cover").on_click(|| {
                show_overlay(OverlayPlacement::Fill, || {
                    Surface::new()
                        .width(400.0)
                        .height(340.0)
                        .on_click(|| {})
                        .background(Rgba::rgb(40, 40, 160))
                        .child(Text::new("On top"))
                        .into()
                });
            }))
            .child(
                Surface::new()
                    .width(200.0)
                    .height(120.0)
                    .on_hover(|_| {})
                    .child(Text::new("Under")),
            )
            .into()
    }));
    let under = nth(&driver, WidgetKind::Surface, 0);
    driver.perform(under, NativeAction::Hover(false));
    driver.pump(SETTLE);
    hover(&mut driver, under);
    let button = nth(&driver, WidgetKind::Button, 0);
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
    // What Windows sends the surface once the pointer is over the panel
    // (posted too, in case the desktop delivers no input).
    let hwnd = driver.hwnd(under).unwrap();
    // SAFETY: posting to a live window of this thread.
    unsafe { PostMessageW(Some(hwnd), WM_MOUSELEAVE, WPARAM(0), LPARAM(0)) }.unwrap();
    // Longer than the hover poll's few ticks.
    driver.run_for(Duration::from_secs(1));
    let seen = driver.take_events();
    let hovered = last_hover(&seen, under);
    let mut point = windows::Win32::Foundation::POINT::default();
    // SAFETY: plain queries, for the failure's message.
    let (under, root) = unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point);
        let under = windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(point);
        (
            under,
            windows::Win32::UI::WindowsAndMessaging::GetAncestor(
                under,
                windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
            ),
        )
    };
    let layout = {
        let st = driver.session().shared.state.borrow();
        let mut ids: Vec<_> = st.widgets.keys().copied().collect();
        ids.sort_unstable();
        ids.iter()
            .map(|id| {
                let w = &st.widgets[id];
                format!(
                    "#{id} {:?} {:?} parent {:?} at {:?} lifted {}",
                    w.kind,
                    w.hwnd,
                    // SAFETY: plain queries on windows of this thread.
                    unsafe { windows::Win32::UI::WindowsAndMessaging::GetParent(w.hwnd) },
                    screen_rect(w.hwnd),
                    st.lifted.contains(id),
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(
        hovered == Some(false),
        "the covered surface is still hovered: {seen:?}; the cursor at {point:?}, \
         the surface {:?} at {:?}, under the cursor {under:?} (root {root:?}, ours {:?})\n{layout}",
        hwnd,
        screen_rect(hwnd),
        driver.window_hwnd(WindowId(1)),
    );
    assert!(driver.take_error().is_none());
}

// ---- accessibility ---------------------------------------------------------

#[test]
fn accessibility_props_reach_ui_automation() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let shown = signal(true);
        Column::new()
            .child(
                TextInput::new()
                    .a11y_label("Email address")
                    .a11y_help("Where we send receipts")
                    .test_id("email"),
            )
            .child(Text::new("decoration").a11y_hidden(true))
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Image)
                    .a11y_label("Avatar")
                    .child(Text::new("AB")),
            )
            .child(Switch::new().a11y_label("Dark mode"))
            .child(Button::new("Toggle").on_click(move || shown.update(|s| *s = !*s)))
            .child(Text::new("Sometimes").hidden(move || !shown.get()))
            .into()
    }));
    let tree = driver.a11y_tree().expect("UI Automation dump");
    println!("{tree}");
    assert!(
        tree.contains(
            "text-field \"Email address\" id=\"email\" value=\"\" help=\"Where we send receipts\""
        ),
        "{tree}"
    );
    assert!(
        !tree.contains("decoration"),
        "an a11y-hidden label is exposed:\n{tree}"
    );
    assert!(tree.contains("image \"Avatar\""), "{tree}");
    assert!(tree.contains("switch \"Dark mode\""), "{tree}");
    assert!(tree.contains("text \"Sometimes\""), "{tree}");
    driver.perform(button_named(&driver, "Toggle"), NativeAction::Click);
    driver.pump(SETTLE);
    let tree = driver.a11y_tree().expect("UI Automation dump");
    assert!(
        !tree.contains("Sometimes"),
        "a hidden label is exposed:\n{tree}"
    );
}

/// The gallery example (built on the `aluminium` facade, a dev-dependency),
/// as its own accessibility snapshot test builds it.
#[allow(dead_code, unused_imports)]
#[path = "../../../../examples/gallery-rs/src/main.rs"]
mod gallery;

/// `tree` without the two states UI Automation as Win32 exposes it does
/// not report yet: a selected list row and a required field (the
/// conformance expected-fail entry `accessibility-states`). Bare flags
/// only: `selected=` is a selection's text.
// TODO(WS-5): drop this once Win32 exposes AccessibilitySelected and
// AccessibilityRequired.
fn without_unexposed_states(tree: &str) -> String {
    tree.lines()
        .map(|line| {
            let words: Vec<&str> = line
                .split(' ')
                .filter(|w| *w != "selected" && *w != "required")
                .collect();
            words.join(" ") + "\n"
        })
        .collect()
}

/// `tree` (normalized on both sides) without a Win32 exposure gap: a
/// `radio-group` (a segmented control) reads as a `group` without its
/// `selected=` choice, which is how Win32 exposes it.
// TODO(WS-5): drop this once Win32 gives a segmented control the
// RadioButton group role and its selection (a UIA fragment provider).
fn without_win32_gaps(tree: &str) -> String {
    let mut out = String::new();
    for line in tree.lines() {
        let body = line.trim_start_matches(' ');
        let indent = &line[..line.len() - body.len()];
        let body = match body.strip_prefix("radio-group ") {
            Some(rest) => {
                let words: Vec<&str> = rest
                    .split(' ')
                    .filter(|w| !w.starts_with("selected="))
                    .collect();
                format!("group {}", words.join(" "))
            }
            None => body.to_string(),
        };
        out.push_str(indent);
        out.push_str(&body);
        out.push('\n');
    }
    out
}

#[test]
fn without_win32_gaps_reads_radio_groups_as_groups() {
    let tree = "window \"w\"\n  group\n    text-field \"F\"\n  radio-group \"S\" selected=\"A\" disabled\n  group \"Named\"\n    button \"B\"\n";
    assert_eq!(
        without_win32_gaps(tree),
        "window \"w\"\n  group\n    text-field \"F\"\n  group \"S\" disabled\n  group \"Named\"\n    button \"B\"\n"
    );
}

#[test]
fn the_gallery_ui_automation_tree_equals_the_headless_a11y_tree() {
    let _serial = serial();
    let app = || native(gallery::app());
    let mut driver = Win32TestDriver::new(app()).expect("start the backend");
    driver.pump(SETTLE);
    // The reference declares the backend's capabilities, so the core
    // composes the same toolbar and split view for both.
    let capabilities = driver.core().capabilities();
    // And its metrics: the sidebar is as wide, which its divider tells.
    let core = UiCore::new(app());
    let metrics = {
        let kit = &driver.session().shared.kit;
        let dpi = kit.measure_dpi.get();
        super::metrics::Win32Metrics::measure(kit.hinstance, &kit.face, dpi)
    };
    core.set_metrics(metrics);
    let mut headless = HeadlessUi::from_core(core, capabilities);
    let batch = headless.core().init();
    headless.apply_mutations(batch);
    let native = driver.a11y_tree().expect("UI Automation dump");
    println!("{native}");
    assert_eq!(
        without_win32_gaps(&without_unexposed_states(&native)),
        without_win32_gaps(&without_unexposed_states(&headless.a11y_tree())),
        "the gallery's UI Automation tree differs from the headless one"
    );
    assert!(driver.take_error().is_none());
}

// ---- file dialogs ----------------------------------------------------------

/// An app with buttons that open and save files, showing each result.
pub(super) fn dialog_app() -> App {
    window(|| {
        let result = signal(String::from("none"));
        Column::new()
            .child(Button::new("Open").on_click(move || {
                open_file_dialog(
                    FileDialogOptions::new("Aluminium test: open").allowed_extensions(["txt"]),
                    move |path| result.set(format!("{path:?}")),
                )
            }))
            .child(Button::new("Save").on_click(move || {
                save_file_dialog(
                    FileDialogOptions::new("Aluminium test: save")
                        .allowed_extensions(["txt"])
                        .default_filename("untitled.txt"),
                    move |path| result.set(format!("{path:?}")),
                )
            }))
            .child(Text::dynamic(move || result.get()))
            .into()
    })
}

pub(super) fn completed_paths(events: &[Event]) -> Vec<Option<std::path::PathBuf>> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::FileDialogCompleted { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect()
}

/// `path` in long, canonical form: the runner's temp directory can be an
/// 8.3 short path (`RUNNER~1`), while a dialog returns long names. A file
/// that does not exist yet is resolved through its directory.
fn long_path(path: &std::path::Path) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        let dir = std::fs::canonicalize(path.parent().unwrap()).unwrap();
        dir.join(path.file_name().unwrap())
    })
}

/// Every completed dialog's path, in long canonical form.
fn long_paths(events: &[Event]) -> Vec<Option<std::path::PathBuf>> {
    completed_paths(events)
        .into_iter()
        .map(|p| p.map(|p| long_path(&p)))
        .collect()
}

/// Pump until a `FileDialogCompleted` arrives (the dialog runs modally
/// inside the pump while the driver's helper answers it), and return the
/// events delivered meanwhile.
pub(super) fn pump_until_dialog_completes(driver: &mut Win32TestDriver) -> Vec<Event> {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let mut events = Vec::new();
    while std::time::Instant::now() < deadline {
        driver.pump(SETTLE);
        events.extend(driver.take_events());
        if !completed_paths(&events).is_empty() {
            break;
        }
    }
    events
}

#[test]
fn a_dropped_session_leaves_com_uninitialized() {
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    let _serial = serial();
    {
        let mut driver = start(window(|| {
            Column::new()
                .child(Text::new("Annotated").a11y_help("annotations use COM"))
                .child(Button::new("Open").on_click(|| {
                    open_file_dialog(FileDialogOptions::new("Aluminium test: com"), |_| {})
                }))
                .into()
        }));
        // A file dialog, a UI Automation dump and accessibility
        // annotations each initialize COM on this thread.
        driver.perform(button_named(&driver, "Open"), NativeAction::Click);
        assert_eq!(
            completed_paths(&pump_until_dialog_completes(&mut driver)),
            vec![None]
        );
        assert!(driver
            .a11y_tree()
            .expect("UI Automation dump")
            .contains("Annotated"));
    }
    // Every initialization was balanced: COM is uninitialized again, so
    // this is the first initialization (S_OK, not S_FALSE).
    // SAFETY: initialization of this thread's apartment, balanced below.
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if hr.is_ok() {
        // SAFETY: balances the successful call above.
        unsafe { CoUninitialize() };
    }
    assert_eq!(hr, S_OK, "COM left initialized after the session");
}

#[test]
fn a_session_on_a_multithreaded_apartment_thread_leaves_it_joined() {
    use windows::Win32::System::Com::{
        CoGetApartmentType, CoInitializeEx, CoUninitialize, APTTYPE, APTTYPEQUALIFIER,
        APTTYPEQUALIFIER_NONE, APTTYPE_MTA, COINIT_MULTITHREADED,
    };
    let _serial = serial();
    // A host thread that joined the multithreaded apartment itself: the
    // backend's single-threaded initializations fail there
    // (RPC_E_CHANGED_MODE) and must not be "balanced".
    let apartment = std::thread::spawn(|| {
        // SAFETY: initialization of this fresh thread's apartment,
        // balanced at the end.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        assert!(hr.is_ok(), "joining the MTA: {hr:?}");
        {
            let driver = start(window(|| {
                Column::new()
                    .child(Text::new("Annotated").a11y_help("annotations use COM"))
                    .into()
            }));
            assert!(driver
                .a11y_tree()
                .expect("UI Automation dump")
                .contains("Annotated"));
        }
        let (mut kind, mut qualifier) = (APTTYPE::default(), APTTYPEQUALIFIER::default());
        // SAFETY: both outputs are valid for writes.
        let joined = unsafe { CoGetApartmentType(&mut kind, &mut qualifier) };
        // SAFETY: balances the successful call above.
        unsafe { CoUninitialize() };
        joined.map(|()| (kind, qualifier))
    })
    .join()
    .expect("the apartment thread");
    // Explicitly in the MTA still (not the implicit MTA other threads of
    // the process may keep alive, and not uninitialized).
    assert_eq!(
        apartment.map_err(|e| e.code()),
        Ok((APTTYPE_MTA, APTTYPEQUALIFIER_NONE)),
        "the session left the thread's apartment"
    );
}

/// A 1x1 24-bit BMP.
const ONE_PIXEL_BMP: [u8; 58] = [
    b'B', b'M', 58, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, // file header
    40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 24, 0, 0, 0, 0, 0, 4, 0, 0, 0, // info
    0x13, 0x0B, 0, 0, 0x13, 0x0B, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // header
    0, 0, 255, 0, // one red pixel, padded to 4 bytes
];

#[test]
fn decoded_images_are_released_before_com_when_a_session_ends() {
    let _serial = serial();
    let dir = std::env::temp_dir().join(format!("alu-wic-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("pixel.bmp");
    std::fs::write(&file, ONE_PIXEL_BMP).unwrap();
    let source = file.to_string_lossy().into_owned();
    let mut driver = start(window(move || {
        // The close is vetoed, so the core never destroys the image and
        // its decoded bitmap stays cached until the session ends.
        on_close_requested(|| CloseDecision::Cancel);
        Column::new().child(Image::new(source.clone())).into()
    }));
    driver.pump(SETTLE);
    let shared = driver.session().shared.clone();
    assert!(
        !shared.images.borrow().is_empty(),
        "the image was not decoded"
    );
    drop(driver);
    // Released with the session's other COM objects, before COM itself.
    assert!(
        shared.images.borrow().is_empty(),
        "a decoded image outlived COM"
    );
    assert!(shared.wic.borrow().is_none());
    assert!(shared.kit.com.borrow().is_none());
    drop(shared);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_open_dialog_returns_the_file_the_user_picks() {
    let _serial = serial();
    let dir = std::env::temp_dir().join(format!("alu-dialog-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("picked.txt");
    std::fs::write(&file, "hello").unwrap();

    let mut driver = start(dialog_app());
    driver
        .respond_to_next_file_dialog(Some(vec![file.clone()]))
        .unwrap();
    driver.perform(button_named(&driver, "Open"), NativeAction::Click);
    let paths = long_paths(&pump_until_dialog_completes(&mut driver));
    assert_eq!(paths, vec![Some(long_path(&file))]);
    driver.pump(SETTLE);
    // The app received the same file (in whichever spelling the dialog
    // returns).
    let label = nth(&driver, WidgetKind::Label, 0);
    let shown = driver.snapshot(label).unwrap().text.unwrap_or_default();
    assert!(
        shown.starts_with("Some(") && shown.contains("picked.txt"),
        "{shown}"
    );
    assert!(driver.take_error().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_save_dialog_returns_the_path_typed_and_cancel_returns_none() {
    let _serial = serial();
    let dir = std::env::temp_dir().join(format!("alu-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("report.txt");

    let mut driver = start(dialog_app());
    // Two answers armed at once are used in order.
    driver
        .respond_to_next_file_dialog(Some(vec![target.clone()]))
        .unwrap();
    driver.respond_to_next_file_dialog(None).unwrap();
    driver.perform(button_named(&driver, "Save"), NativeAction::Click);
    assert_eq!(
        long_paths(&pump_until_dialog_completes(&mut driver)),
        vec![Some(long_path(&target))]
    );
    driver.perform(button_named(&driver, "Open"), NativeAction::Click);
    assert_eq!(
        completed_paths(&pump_until_dialog_completes(&mut driver)),
        vec![None]
    );
    assert!(driver.take_error().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// Platform metrics
// ---------------------------------------------------------------------------

/// `BCM_GETIDEALSIZE` of a live button-class control, in pixels.
fn ideal_size(hwnd: HWND) -> (i32, i32) {
    let mut size = windows::Win32::Foundation::SIZE::default();
    // SAFETY: size is valid for writes; hwnd is a live button.
    let ok = unsafe {
        SendMessageW(
            hwnd,
            windows::Win32::UI::Controls::BCM_GETIDEALSIZE,
            None,
            Some(LPARAM(&mut size as *mut _ as isize)),
        )
    };
    assert_ne!(ok.0, 0, "BCM_GETIDEALSIZE failed");
    (size.cx, size.cy)
}

/// The closed height, in pixels, of a fresh drop-down list in `font`,
/// created beside the control under test: the combo box sizes its
/// selection field to the font itself, whatever height it is given.
fn fresh_drop_down_height(parent: HWND, font: WPARAM) -> i32 {
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, CBS_DROPDOWNLIST, WINDOW_EX_STYLE, WINDOW_STYLE,
        WM_SETFONT, WS_CHILD,
    };
    // SAFETY: a child control of a live window on this thread, destroyed
    // before returning.
    unsafe {
        let combo = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            windows::core::w!("COMBOBOX"),
            None,
            WS_CHILD | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            0,
            0,
            200,
            300,
            Some(parent),
            None,
            None,
            None,
        )
        .expect("a drop-down list");
        SendMessageW(combo, WM_SETFONT, Some(font), Some(LPARAM(0)));
        let rect = screen_rect(combo);
        let _ = DestroyWindow(combo);
        rect.bottom - rect.top
    }
}

#[test]
fn controls_get_the_size_windows_measures_for_them() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .child(Row::new().child(Checkbox::new("Remember this choice")))
            .child(Row::new().child(Select::new(["Small", "Medium", "Largest option"])))
            .into()
    }));
    let checkbox = nth(&driver, WidgetKind::Checkbox, 0);
    let hwnd = driver.hwnd(checkbox).unwrap();
    // SAFETY: plain query on a live window.
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) };
    let px = |pt: f32| (pt * dpi as f32 / 96.0).round() as i32;

    // The frame is the control's own ideal size (a pixel of rounding each
    // way), not the core's AppKit-derived default chrome. (A push button
    // is drawn, so its size is WinUI's: `tests_buttons.rs`.)
    let (w, h) = ideal_size(hwnd);
    let frame = driver.snapshot(checkbox).unwrap().frame;
    assert!(
        (px(frame.width) - w).abs() <= 1 && (px(frame.height) - h).abs() <= 1,
        "checkbox frame {frame:?} at {dpi} DPI, ideal {w}x{h}px"
    );

    // A drop-down list fixes its own closed height from its font; the
    // core's frame matches what a fresh one in the same font measures, so
    // the backend never has to stretch the selection field. (The Select
    // itself is sized to the frame, so it cannot be the reference.)
    let select = nth(&driver, WidgetKind::Select, 0);
    let hwnd = driver.hwnd(select).unwrap();
    // SAFETY: plain queries on a live window.
    let (font, parent) = unsafe {
        (
            SendMessageW(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::WM_GETFONT,
                None,
                None,
            ),
            windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd).unwrap(),
        )
    };
    // At least Fluent's 32 points (R5-W3, phase 5d-1), and the backend
    // fits the closed field to the frame (`fit_select_field`).
    let native = fresh_drop_down_height(parent, WPARAM(font.0 as usize))
        .max(px(super::metrics::FLUENT_CONTROL_HEIGHT));
    let frame = driver.snapshot(select).unwrap().frame;
    assert!(
        (px(frame.height) - native).abs() <= 1,
        "select frame {frame:?} at {dpi} DPI, want {native}px"
    );
    let shown = screen_rect(hwnd);
    assert!(
        (shown.bottom - shown.top - px(frame.height)).abs() <= 1,
        "the drop-down list {shown:?} is not fitted to its frame {frame:?}"
    );
}

#[test]
fn the_body_font_is_fluents_14_scaled_by_the_message_font_in_the_ui_face() {
    let _serial = serial();
    let driver = start(window(|| Column::new().child(Button::new("Body")).into()));
    let hwnd = driver.hwnd(nth(&driver, WidgetKind::Button, 0)).unwrap();
    // SAFETY: plain queries on a live window; the LOGFONT is valid for
    // writes of its own size.
    let (dpi, font_height) = unsafe {
        let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd);
        let font = SendMessageW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::WM_GETFONT,
            None,
            None,
        );
        let mut lf = windows::Win32::Graphics::Gdi::LOGFONTW::default();
        let n = windows::Win32::Graphics::Gdi::GetObjectW(
            windows::Win32::Graphics::Gdi::HGDIOBJ(font.0 as *mut _),
            std::mem::size_of_val(&lf) as i32,
            Some(&mut lf as *mut _ as *mut std::ffi::c_void),
        );
        assert!(n > 0, "the button has no font");
        let len = lf.lfFaceName.iter().position(|&u| u == 0).unwrap_or(32);
        let face = super::text::ui_font_face();
        let ui_len = face.iter().position(|&u| u == 0).unwrap_or(32);
        println!(
            "body face {:?}",
            String::from_utf16_lossy(&lf.lfFaceName[..len])
        );
        assert_eq!(
            lf.lfFaceName[..len],
            face[..ui_len],
            "controls use the UI face"
        );
        (dpi, lf.lfHeight.abs())
    };
    let mut ncm = windows::Win32::UI::WindowsAndMessaging::NONCLIENTMETRICSW {
        cbSize: std::mem::size_of::<windows::Win32::UI::WindowsAndMessaging::NONCLIENTMETRICSW>()
            as u32,
        ..Default::default()
    };
    // SAFETY: ncm.cbSize is set; ncm is valid for writes.
    unsafe {
        windows::Win32::UI::HiDpi::SystemParametersInfoForDpi(
            windows::Win32::UI::WindowsAndMessaging::SPI_GETNONCLIENTMETRICS.0,
            ncm.cbSize,
            Some(&mut ncm as *mut _ as *mut std::ffi::c_void),
            0,
            dpi,
        )
    }
    .expect("SPI_GETNONCLIENTMETRICS");
    // Fluent's 14 at the stock 9pt message font, scaled with it.
    let message_em = crate::logic::to_pt(ncm.lfMessageFont.lfHeight.abs(), dpi);
    let body = crate::logic::fluent_body(message_em);
    assert_eq!(
        font_height,
        crate::logic::font_height_px(body, dpi).abs(),
        "controls draw at Fluent's {body}pt body ({message_em}pt message font) at {dpi} DPI"
    );
}

/// #11's `accessibility-props` view: a Surface with the Heading role is a
/// heading in UI Automation, and the whole tree equals headless (focus
/// aside, which platforms legitimately differ on at startup).
#[test]
fn a_heading_surface_is_a_heading_in_ui_automation() {
    let _serial = serial();
    let view = || {
        let label = signal("Volume".to_string());
        Column::new()
            .padding(16.0)
            .gap(8.0)
            .child(Text::new("Settings"))
            .child(
                Slider::new(0.0, 1.0)
                    .a11y_label(move || label.get())
                    .a11y_help("How loud alerts are")
                    .test_id("volume"),
            )
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Heading)
                    .a11y_label("Section")
                    .child(Text::new("Section")),
            )
            .child(Text::new("Decoration").a11y_hidden(true))
            .child(
                Button::new("Rename")
                    .test_id("rename")
                    .on_click(move || label.set("Loudness".to_string())),
            )
            .into()
    };
    let app = move || App::new().window(Window::new("Accessibility", view).size(420.0, 360.0));
    let headless = HeadlessUi::new(native(app()));
    let driver = start(app());
    let unfocused = |tree: &str| tree.replace(" focused", "");
    let native = driver.a11y_tree().expect("UI Automation dump");
    assert!(native.contains("heading \"Section\""), "{native}");
    assert_eq!(unfocused(&native), unfocused(&headless.a11y_tree()));
}

#[test]
fn only_the_focused_widget_is_marked_focused_in_the_dump() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .child(
                Surface::new()
                    .a11y_label("Card")
                    .child(TextInput::new().a11y_label("Inside")),
            )
            .into()
    }));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(input));
    let native = driver.a11y_tree().expect("UI Automation dump");
    // The surface holds the focused input's window but is not focused.
    assert_eq!(native.matches(" focused").count(), 1, "{native}");
    assert!(line_of(&native, "Card").is_some(), "{native}");
    assert!(
        line_of(&native, "Inside").is_some_and(|l| l.ends_with(" focused")),
        "{native}"
    );
}

/// UI Automation's `HeadingLevel` for a widget's window.
fn uia_heading_level(hwnd: HWND) -> i32 {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, UIA_HeadingLevelPropertyId,
    };
    let _com = super::util::ComGuard::init();
    // SAFETY: COM on this thread; standard in-process activation and
    // calls on live objects.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        let element = automation.ElementFromHandle(hwnd).expect("element");
        let value = element
            .GetCurrentPropertyValue(UIA_HeadingLevelPropertyId)
            .expect("HeadingLevel");
        i32::try_from(&value).expect("an integer HeadingLevel")
    }
}

#[test]
fn headings_report_a_heading_level_to_ui_automation() {
    use windows::Win32::UI::Accessibility::{HeadingLevel1, HeadingLevel_None};
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Heading)
                    .a11y_label("Section")
                    .child(Text::new("Section")),
            )
            .child(Surface::new().a11y_label("Plain").child(Text::new("Plain")))
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Heading)
                    .a11y_label("Pressable")
                    .on_click(|| {})
                    .child(Text::new("Pressable")),
            )
            .into()
    }));
    let surface = nth(&driver, WidgetKind::Surface, 0);
    let plain = nth(&driver, WidgetKind::Surface, 1);
    let pressable = nth(&driver, WidgetKind::Surface, 2);
    let level = |id| uia_heading_level(driver.hwnd(id).unwrap());
    assert_eq!(level(surface), HeadingLevel1.0, "heading");
    assert_eq!(level(plain), HeadingLevel_None.0, "plain");
    assert_eq!(level(pressable), HeadingLevel1.0, "pressable heading");
    // The heading's own provider keeps a clickable surface pressable.
    driver.take_events();
    uia_invoke(driver.hwnd(pressable).unwrap()).expect("Invoke on a clickable heading");
    driver.pump(SETTLE);
    let clicks = driver
        .take_events()
        .iter()
        .filter(|e| matches!(e, Event::Clicked { id } if *id == pressable))
        .count();
    assert_eq!(clicks, 1);
}

/// A `Status` is a group that says it is a status, a polite live region, as
/// browsers expose ARIA's `status`; another surface is neither.
#[test]
fn a_status_is_a_polite_live_region_to_ui_automation() {
    use windows::core::Interface;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement2, Off, Polite, UIA_GroupControlTypeId,
    };
    let _serial = serial();
    let view = || {
        Column::new()
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Status)
                    .a11y_label("3 results")
                    .child(Text::new("3 results")),
            )
            .child(Surface::new().a11y_label("Plain").child(Text::new("Plain")))
            .into()
    };
    let driver = start(window(view));
    let read = |id: WidgetId| {
        let _com = super::util::ComGuard::init();
        // SAFETY: COM on this thread; standard in-process activation and
        // calls on live objects.
        unsafe {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
            let element = automation
                .ElementFromHandle(driver.hwnd(id).unwrap())
                .expect("element");
            let live: IUIAutomationElement2 = element.cast().expect("Windows 8");
            (
                element.CurrentControlType().expect("control type"),
                element.CurrentName().expect("name").to_string(),
                element
                    .CurrentLocalizedControlType()
                    .expect("localized control type")
                    .to_string(),
                live.CurrentLiveSetting().expect("LiveSetting"),
            )
        }
    };
    let (kind, name, localized, live) = read(nth(&driver, WidgetKind::Surface, 0));
    assert_eq!(kind, UIA_GroupControlTypeId);
    assert_eq!((name.as_str(), localized.as_str()), ("3 results", "status"));
    assert_eq!(live, Polite);
    let (_, _, localized, live) = read(nth(&driver, WidgetKind::Surface, 1));
    assert_ne!(localized, "status");
    assert_eq!(live, Off);
    let native_tree = driver.a11y_tree().expect("UI Automation dump");
    let headless = HeadlessUi::new(native(window(view)));
    assert_eq!(
        native_tree.replace(" focused", ""),
        headless.a11y_tree().replace(" focused", "")
    );
}

/// Invoke a widget's control through UI Automation's Invoke pattern, as a
/// screen reader does. `Err` when the element offers no Invoke pattern.
fn uia_invoke(hwnd: HWND) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationInvokePattern, UIA_InvokePatternId,
    };
    // SAFETY: COM on this thread (the driver initialized it); standard
    // in-process activation and calls on live objects.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let element = automation.ElementFromHandle(hwnd)?;
        let pattern: IUIAutomationInvokePattern =
            element.GetCurrentPatternAs(UIA_InvokePatternId)?;
        pattern.Invoke()
    }
}

#[test]
fn a_clickable_surface_is_pressed_through_ui_automation_invoke() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let clicks = signal(0u32);
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .padding(20.0)
                    .on_click(move || clicks.update(|n| *n += 1))
                    .child(Text::dynamic(move || format!("clicks {}", clicks.get()))),
            )
            .child(Surface::new().padding(20.0).child(Text::new("inert")))
            .into()
    }));
    // Make sure UI Automation has a tree to talk to (COM is initialized).
    driver.a11y_tree().expect("UI Automation dump");
    let surface = nth(&driver, WidgetKind::Surface, 0);
    driver.take_events();
    uia_invoke(driver.hwnd(surface).unwrap()).expect("Invoke");
    driver.pump(SETTLE);
    let clicks: Vec<_> = driver
        .take_events()
        .into_iter()
        .filter(|e| matches!(e, Event::Clicked { .. }))
        .collect();
    assert_eq!(
        clicks,
        vec![Event::Clicked { id: surface }],
        "exactly one Clicked"
    );
    let label = nth(&driver, WidgetKind::Label, 0);
    assert_eq!(
        driver.snapshot(label).unwrap().text.as_deref(),
        Some("clicks 1")
    );
    // A surface that is not clickable offers nothing to invoke.
    let inert = nth(&driver, WidgetKind::Surface, 1);
    assert!(uia_invoke(driver.hwnd(inert).unwrap()).is_err());
    driver.pump(SETTLE);
    assert!(!driver
        .take_events()
        .iter()
        .any(|e| matches!(e, Event::Clicked { .. })));
}

// ---- accessibility props that change back --------------------------------

/// The line of `tree` for the widget named `name`, if it is exposed.
fn line_of<'a>(tree: &'a str, name: &str) -> Option<&'a str> {
    let quoted = format!("{name:?}");
    tree.lines().find(|l| l.contains(&quoted))
}

#[test]
fn accessibility_props_set_and_cleared_reach_ui_automation_both_ways() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let on = signal(true);
        Column::new()
            .child(Text::new("Shy").a11y_hidden(move || on.get()))
            .child(Text::new("Helped").a11y_help(move || {
                if on.get() {
                    "Some help".to_string()
                } else {
                    String::new()
                }
            }))
            .child(Button::new("Flip").on_click(move || on.update(|v| *v = !*v)))
            .into()
    }));
    let flip = button_named(&driver, "Flip");
    let tree = driver.a11y_tree().expect("dump");
    assert!(
        line_of(&tree, "Shy").is_none(),
        "hidden label exposed:\n{tree}"
    );
    assert!(
        line_of(&tree, "Helped").is_some_and(|l| l.contains("help=\"Some help\"")),
        "{tree}"
    );
    // Back to the defaults: un-hidden, no help.
    driver.perform(flip, NativeAction::Click);
    driver.pump(SETTLE);
    let tree = driver.a11y_tree().expect("dump");
    assert!(
        line_of(&tree, "Shy").is_some(),
        "un-hidden label still hidden:\n{tree}"
    );
    assert!(
        line_of(&tree, "Helped").is_some_and(|l| !l.contains("help=")),
        "cleared help still annotated:\n{tree}"
    );
    // And set again.
    driver.perform(flip, NativeAction::Click);
    driver.pump(SETTLE);
    let tree = driver.a11y_tree().expect("dump");
    assert!(line_of(&tree, "Shy").is_none(), "{tree}");
    assert!(
        line_of(&tree, "Helped").is_some_and(|l| l.contains("help=\"Some help\"")),
        "{tree}"
    );
}

#[test]
fn a_cleared_test_identifier_leaves_ui_automation() {
    use aluminium_core::protocol::{Mutation, Prop};
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .child(Text::new("Tagged").test_id("tag"))
            .into()
    }));
    let label = nth(&driver, WidgetKind::Label, 0);
    let tree = driver.a11y_tree().expect("dump");
    assert!(
        line_of(&tree, "Tagged").is_some_and(|l| l.contains("id=\"tag\"")),
        "{tree}"
    );
    // The view API sets identifiers once; clear it the way a core update
    // would, through the backend's batch.
    let shared = &driver.session().shared;
    let clear = |value: &str| {
        super::batch::apply_batch(
            &shared.shell.shared,
            vec![Mutation::SetProp {
                id: label,
                prop: Prop::AccessibilityIdentifier(value.into()),
            }],
        )
        .expect("apply");
    };
    clear("");
    let tree = driver.a11y_tree().expect("dump");
    assert!(
        line_of(&tree, "Tagged").is_some_and(|l| !l.contains("id=")),
        "cleared identifier still annotated:\n{tree}"
    );
    clear("again");
    let tree = driver.a11y_tree().expect("dump");
    assert!(
        line_of(&tree, "Tagged").is_some_and(|l| l.contains("id=\"again\"")),
        "{tree}"
    );
}

/// Whether UI Automation's control view of `window` holds an element
/// named `name` (any depth, any element: widget or inner part).
fn in_control_view(window: HWND, name: &str) -> bool {
    use windows::core::BSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_NamePropertyId,
    };
    let _com = super::util::ComGuard::init();
    // SAFETY: COM on this thread; standard in-process activation and
    // calls on live objects.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        let root = automation
            .ElementFromHandle(window)
            .expect("window element");
        let named = automation
            .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(name)))
            .expect("name condition");
        let condition = automation
            .CreateAndCondition(
                &automation.ControlViewCondition().expect("control view"),
                &named,
            )
            .expect("and condition");
        root.FindFirst(TreeScope_Descendants, &condition).is_ok()
    }
}

#[test]
fn new_radio_rows_in_a_hidden_subtree_stay_hidden() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let more = signal(false);
        let items = move || {
            let mut items = vec!["Uno".to_string()];
            if more.get() {
                items.push("Nuevo".to_string());
            }
            items
        };
        let shown = move || {
            let mut items = vec!["Shown".to_string()];
            if more.get() {
                items.push("Shown new".to_string());
            }
            items
        };
        Column::new()
            .child(
                Surface::new()
                    .a11y_hidden(true)
                    .child(RadioGroup::dynamic(items)),
            )
            .child(RadioGroup::dynamic(shown))
            .child(Button::new("More").on_click(move || more.set(true)))
            .into()
    }));
    let window = driver.window_hwnd(WindowId(1)).unwrap();
    assert!(!in_control_view(window, "Uno"));
    driver.perform(button_named(&driver, "More"), NativeAction::Click);
    driver.pump(SETTLE);
    // The visible group's new row is found, so the lookup works.
    assert!(
        in_control_view(window, "Shown new"),
        "the visible group's new row is missing"
    );
    assert!(
        !in_control_view(window, "Uno"),
        "a replacement row of a hidden group is exposed"
    );
    assert!(
        !in_control_view(window, "Nuevo"),
        "a new row of a hidden group is exposed"
    );
}

#[test]
fn hiding_a_surface_hides_its_subtree_from_ui_automation() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let hidden = signal(true);
        Column::new()
            .child(
                Surface::new()
                    .a11y_hidden(move || hidden.get())
                    .child(Button::new("Inside"))
                    .child(RadioGroup::new(["Uno", "Dos"])),
            )
            .child(Button::new("Toggle").on_click(move || hidden.update(|h| *h = !*h)))
            .into()
    }));
    let toggle = button_named(&driver, "Toggle");
    // The radio group is one line (its rows are its inner parts).
    let group = |tree: &str| {
        tree.lines()
            .any(|l| l.trim_start().starts_with("radio-group"))
    };
    let tree = driver.a11y_tree().expect("dump");
    assert!(
        line_of(&tree, "Inside").is_none(),
        "button exposed:\n{tree}"
    );
    assert!(!group(&tree), "radio group exposed:\n{tree}");
    driver.perform(toggle, NativeAction::Click);
    driver.pump(SETTLE);
    let tree = driver.a11y_tree().expect("dump");
    assert!(
        line_of(&tree, "Inside").is_some(),
        "button still hidden:\n{tree}"
    );
    assert!(group(&tree), "radio group still hidden:\n{tree}");
    driver.perform(toggle, NativeAction::Click);
    driver.pump(SETTLE);
    let tree = driver.a11y_tree().expect("dump");
    assert!(
        line_of(&tree, "Inside").is_none(),
        "button exposed again:\n{tree}"
    );
    assert!(!group(&tree), "radio group exposed again:\n{tree}");
}

// ---- backdrops -------------------------------------------------------------

/// A grouped form section's background is a backdrop (`Prop::Backdrop`):
/// it lies behind the section's rows, so on Win32, where the first sibling
/// is topmost for Tab and UI Automation order, it is kept at the bottom of
/// the z-order. The rows' labels and inputs are above it (the topmost child
/// at each of their centres), and Tab still visits the inputs in document
/// order.
#[test]
fn a_backdrop_stays_below_the_rows_it_lies_behind() {
    use aluminium_core::components::content::{Field, Form, Section};
    use aluminium_core::theme::FormStyle;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::WindowsAndMessaging::{
        ChildWindowFromPointEx, GetParent, CWP_SKIPINVISIBLE,
    };
    let _serial = serial();
    let mut driver = start(window(|| {
        Form::new()
            .style(FormStyle::Grouped)
            .section(
                Section::new("Account")
                    .field(Field::new("Name", TextInput::new))
                    .field(Field::new("Email", TextInput::new)),
            )
            .into()
    }));
    let children = window_children(&driver);
    let backdrops: Vec<WidgetId> = {
        let st = driver.session().shared.state.borrow();
        children
            .iter()
            .copied()
            .filter(|id| st.widgets.get(&id.0).is_some_and(|w| w.backdrop))
            .collect()
    };
    // The section's background (hidden while rows are cards) and, on
    // Windows where grouped rows are separate cards, each row's card: all
    // below every row.
    assert_eq!(
        backdrops.len(),
        3,
        "one section background and a card for each of the two rows"
    );
    // Not their order among themselves: the background and cards never show together.
    let rows = children.len() - backdrops.len();
    assert!(
        children[rows..].iter().all(|id| backdrops.contains(id)),
        "the backdrops are at the bottom of the z-order"
    );
    // ...and does not paint over the rows above it: it clips its siblings.
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowLongPtrW, GWL_STYLE, WS_CLIPSIBLINGS,
        };
        let hwnd = driver.hwnd(backdrops[0]).unwrap();
        // SAFETY: plain query on a live window.
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
        assert_ne!(
            style & WS_CLIPSIBLINGS.0 as isize,
            0,
            "the backdrop clips its siblings, so it never paints over the rows"
        );
    }
    // The labels on it paint the fill of the visible backdrop below them
    // (on Windows, their row's card), not the window's: the backdrop is
    // their sibling, so their parent's background is the wrong answer to
    // WM_CTLCOLORSTATIC. A hidden backdrop (the section background while
    // rows are cards) paints nothing, so it is never the answer.
    {
        use windows::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, SendMessageW, ShowWindow, SW_HIDE, SW_SHOWNA, WM_CTLCOLORSTATIC,
        };
        let brushes: Vec<isize> = {
            let st = driver.session().shared.state.borrow();
            backdrops
                .iter()
                .map(|id| st.widgets[&id.0].surface_brush.0 as isize)
                .collect()
        };
        let rect = |hwnd: HWND| {
            let mut r = RECT::default();
            // SAFETY: a plain query on a live window.
            unsafe { GetWindowRect(hwnd, &mut r) }.unwrap();
            r
        };
        let labels: Vec<WidgetId> = driver
            .widgets()
            .into_iter()
            .filter(|id| {
                driver.snapshot(*id).is_some_and(|s| {
                    s.kind == WidgetKind::Label && !s.hidden && s.text.as_deref() == Some("Name")
                })
            })
            .collect();
        assert!(!labels.is_empty(), "the Name label");
        let ask = |hwnd: HWND| {
            // SAFETY: the DC is released below; the label and its parent
            // are live windows of this thread; the brush is compared, not
            // kept.
            unsafe {
                let parent = GetParent(hwnd).expect("a parent");
                let hdc = GetDC(Some(hwnd));
                let answer = SendMessageW(
                    parent,
                    WM_CTLCOLORSTATIC,
                    Some(WPARAM(hdc.0 as usize)),
                    Some(LPARAM(hwnd.0 as isize)),
                );
                ReleaseDC(Some(hwnd), hdc);
                answer.0
            }
        };
        for id in &labels {
            let hwnd = driver.hwnd(*id).unwrap();
            let mine = rect(hwnd);
            // The visible backdrop covering the label.
            let below = backdrops
                .iter()
                .position(|b| {
                    let shown = driver.snapshot(*b).is_some_and(|s| !s.hidden);
                    let r = rect(driver.hwnd(*b).unwrap());
                    shown
                        && r.left <= mine.left
                        && r.top <= mine.top
                        && r.right >= mine.right
                        && r.bottom >= mine.bottom
                })
                .expect("a visible backdrop below the label");
            assert_ne!(brushes[below], 0, "the backdrop is painted");
            assert_eq!(
                ask(hwnd),
                brushes[below],
                "{id}: the label paints the visible backdrop's fill, not a hidden one's"
            );
            // Hide that backdrop too: no backdrop is shown below the label,
            // so it paints its parent's background, no backdrop's fill.
            let card = driver.hwnd(backdrops[below]).unwrap();
            // SAFETY: a live window of this thread; shown again below.
            let _ = unsafe { ShowWindow(card, SW_HIDE) };
            let answer = ask(hwnd);
            // SAFETY: as above.
            let _ = unsafe { ShowWindow(card, SW_SHOWNA) };
            assert!(
                !brushes.contains(&answer),
                "{id}: a hidden backdrop's fill is painted behind the label"
            );
        }
    }
    let visible = |driver: &Win32TestDriver, kind: WidgetKind, text: Option<&str>| {
        driver
            .widgets()
            .into_iter()
            .filter(|id| {
                driver.snapshot(*id).is_some_and(|s| {
                    s.kind == kind && !s.hidden && (text.is_none() || s.text.as_deref() == text)
                })
            })
            .filter(|id| {
                // SAFETY: plain query.
                unsafe { IsWindowVisible(driver.hwnd(*id).unwrap()) }.as_bool()
            })
            .collect::<Vec<_>>()
    };
    let inputs = visible(&driver, WidgetKind::TextInput, None);
    assert_eq!(inputs.len(), 2);
    let mut targets = inputs.clone();
    targets.extend(visible(&driver, WidgetKind::Label, Some("Name")));
    targets.extend(visible(&driver, WidgetKind::Label, Some("Email")));
    assert_eq!(targets.len(), 4, "two inputs and their two labels");
    for id in &targets {
        let hwnd = driver.hwnd(*id).unwrap();
        let r = screen_rect(hwnd);
        // SAFETY: plain window-manager queries on live windows.
        let (parent, top) = unsafe {
            let parent = GetParent(hwnd).expect("a parent");
            let mut at = POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            };
            let _ = ScreenToClient(parent, &mut at);
            (
                parent,
                ChildWindowFromPointEx(parent, at, CWP_SKIPINVISIBLE),
            )
        };
        assert_ne!(top, parent, "{id}: a child is under its centre");
        assert_eq!(
            top,
            hwnd,
            "{id} ({:?}) is not the topmost child at its centre",
            driver.snapshot(*id).and_then(|s| s.text)
        );
    }
    // Tab order is unchanged: from the first input to the second.
    driver.perform(inputs[0], NativeAction::Focus);
    driver.pump(SETTLE);
    driver.press_key(inputs[0], VK_TAB.0);
    driver.pump(SETTLE);
    assert_eq!(
        driver.focused(),
        Some(inputs[1]),
        "Tab follows document order"
    );
    assert!(driver.take_error().is_none());
}

/// `surface_button_roles`: Escape reaches a popover's scrim (its Cancel
/// role surface) before the window's Cancel button, so it dismisses the
/// popover from anywhere; once the popover is gone, Escape is the
/// button's again.
#[test]
fn escape_dismisses_a_popover_through_its_scrim_before_the_cancel_button() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    let _serial = serial();
    let cancelled = Rc::new(Cell::new(0));
    let handle: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let (c, h) = (cancelled.clone(), handle.clone());
    let mut driver = start(window(move || {
        let c = c.clone();
        if h.borrow().is_none() {
            *h.borrow_mut() = Some(Popover::new(|| Text::new("Details").into()).show());
        }
        Column::new()
            .padding(12.0)
            .child(
                Button::new("Cancel")
                    .role(ButtonRole::Cancel)
                    .on_click(move || c.set(c.get() + 1)),
            )
            .into()
    }));
    let popover = handle.borrow().clone().expect("the popover was shown");
    assert!(popover.is_open());
    BackendTestDriver::send_key(&mut driver, WindowId(1), Key::Escape, Modifiers::default())
        .unwrap();
    driver.pump(SETTLE);
    assert!(!popover.is_open(), "Escape dismissed the popover");
    assert_eq!(cancelled.get(), 0, "the Cancel button kept out of it");
    BackendTestDriver::send_key(&mut driver, WindowId(1), Key::Escape, Modifiers::default())
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(cancelled.get(), 1, "with the popover gone, Escape cancels");
}

/// A popover opened from a dialog lies above it: Escape closes the popover
/// first and the dialog second, whatever has the focus, and a button in the
/// popover takes the key that it is for.
#[test]
fn escape_closes_a_popover_over_a_dialog_before_the_dialog() {
    use aluminium_core::components::shell::{Dialog, DialogHandle};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    let _serial = serial();
    let dialog: Rc<RefCell<Option<DialogHandle>>> = Rc::default();
    let popover: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let said = Rc::new(Cell::new(0));
    let (d, p, yes) = (dialog.clone(), popover.clone(), said.clone());
    let mut driver = start(window(move || {
        let yes = yes.clone();
        if d.borrow().is_none() {
            let shown = Dialog::new("Sure?", TextInput::new).show();
            *d.borrow_mut() = Some(shown);
            let shown = Popover::new(move || {
                let yes = yes.clone();
                Button::new("Yes")
                    .role(ButtonRole::Default)
                    .on_click(move || yes.set(yes.get() + 1))
                    .into()
            });
            *p.borrow_mut() = Some(shown.show());
        }
        Text::new("Behind both").into()
    }));
    let dialog = || dialog.borrow().as_ref().unwrap().is_open();
    let popover = || popover.borrow().as_ref().unwrap().is_open();
    let press = |driver: &mut Win32TestDriver, key| {
        let plain = Modifiers::default();
        BackendTestDriver::send_key(driver, WindowId(1), key, plain).unwrap();
        driver.pump(SETTLE);
    };
    driver.pump(SETTLE);
    assert!(dialog() && popover());
    press(&mut driver, Key::Enter);
    assert_eq!(said.get(), 1, "the popover's default button");
    assert!(dialog() && popover(), "nothing closed");
    press(&mut driver, Key::Escape);
    assert!(!popover(), "the first Escape");
    assert!(dialog(), "leaves the dialog");
    press(&mut driver, Key::Escape);
    assert!(!dialog(), "the second");
}

/// Review finding 1: a popover's panel and scrim lie above the content.
/// A click on the panel's button reaches it, not the button behind; a
/// click beside the panel lands on the scrim (which dismisses), not on the
/// content beneath.
#[test]
fn a_popover_takes_the_clicks_over_the_content_behind_it() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    let _serial = serial();
    let (behind, acted) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let handle: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let (b, a, h) = (behind.clone(), acted.clone(), handle.clone());
    let mut driver = start(
        App::new().window(
            Window::new("Overlay", move || {
                let b = b.clone();
                if h.borrow().is_none() {
                    let a = a.clone();
                    *h.borrow_mut() = Some(
                        Popover::new(move || {
                            let a = a.clone();
                            Button::new("Act")
                                .on_click(move || a.set(a.get() + 1))
                                .into()
                        })
                        .show(),
                    );
                }
                Column::new()
                    .child(
                        Button::new("Behind")
                            .on_click(move || b.set(b.get() + 1))
                            .width(320.0)
                            .height(200.0),
                    )
                    .into()
            })
            .size(320.0, 200.0),
        ),
    );
    let window = WindowId(1);
    let scale = driver.window_scale(window);
    let top = driver.window_hwnd(window).unwrap();
    let act = driver
        .hwnd(
            (0..2)
                .map(|n| nth(&driver, WidgetKind::Button, n))
                .find(|id| driver.snapshot(*id).and_then(|s| s.text).as_deref() == Some("Act"))
                .expect("the popover's button"),
        )
        .unwrap();
    let r = screen_rect(act);
    let mut origin = windows::Win32::Foundation::POINT::default();
    // SAFETY: plain coordinate query on a live window.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(top, &mut origin);
    }
    let centre = (
        ((r.left + r.right) / 2 - origin.x) as f32 / scale,
        ((r.top + r.bottom) / 2 - origin.y) as f32 / scale,
    );
    let click = |driver: &mut Win32TestDriver, at: (f32, f32)| {
        driver
            .pointer_down(window, at, PointerButton::Primary, Modifiers::default())
            .unwrap();
        driver
            .pointer_up(window, at, PointerButton::Primary, Modifiers::default())
            .unwrap();
        driver.pump(SETTLE);
    };
    click(&mut driver, centre);
    assert_eq!(
        (acted.get(), behind.get()),
        (1, 0),
        "the panel's button took the click"
    );
    let popover = handle.borrow().clone().unwrap();
    assert!(popover.is_open());
    click(&mut driver, (6.0, 6.0));
    assert!(!popover.is_open(), "a click beside the panel dismissed it");
    assert_eq!(behind.get(), 0, "the content behind never saw either click");
}

/// `modal_surfaces`: while a modal overlay is shown, Return from a field
/// inside it fires the dialog's default (not the document's), Escape its
/// Cancel, and a key equivalent behind it does nothing.
#[test]
fn return_in_a_modal_dialog_field_fires_the_dialogs_default_only() {
    use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
    use std::cell::RefCell;
    use std::rc::Rc;
    let _serial = serial();
    let hits = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let h = hits.clone();
    let mut driver = start(window(move || {
        let h = h.clone();
        let (h1, h2) = (h.clone(), h.clone());
        Column::new()
            .child(
                Button::new("Window OK")
                    .role(ButtonRole::Default)
                    .on_click(move || h1.borrow_mut().push("window ok")),
            )
            .child(
                Button::new("Find")
                    .shortcut(Shortcut::primary('f'))
                    .on_click(move || h2.borrow_mut().push("find")),
            )
            .child(Button::new("Open dialog").on_click(move || {
                let h = h.clone();
                let handle: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
                let slot = handle.clone();
                *handle.borrow_mut() =
                    Some(show_modal_overlay(OverlayPlacement::Center, move || {
                        let (h1, h2) = (h.clone(), h.clone());
                        let s1 = slot.clone();
                        Column::new()
                            .child(TextInput::new().a11y_label("Name"))
                            .child(Button::new("Dialog OK").role(ButtonRole::Default).on_click(
                                move || {
                                    h1.borrow_mut().push("dialog ok");
                                    if let Some(d) = s1.borrow().as_ref() {
                                        d.close();
                                    }
                                },
                            ))
                            .child(
                                Button::new("Dialog Cancel")
                                    .role(ButtonRole::Cancel)
                                    .on_click(move || h2.borrow_mut().push("dialog cancel")),
                            )
                            .into()
                    }));
            }))
            .into()
    }));
    let open = button_named(&driver, "Open dialog");
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    let field = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    // A key equivalent behind the modal does nothing; Escape is the
    // dialog's Cancel.
    press_with_control(&mut driver, field, b'F');
    driver.press_key(field, VK_ESCAPE.0);
    driver.pump(SETTLE);
    assert_eq!(*hits.borrow(), vec!["dialog cancel"]);
    hits.borrow_mut().clear();
    driver.press_key(field, VK_RETURN.0);
    driver.pump(SETTLE);
    assert_eq!(*hits.borrow(), vec!["dialog ok"]);
}

/// Return on a focused native `Destructive` button in a dialog does nothing,
/// and does not reach the dialog's default; Space presses it. In the page it
/// is a button like any other.
#[test]
fn return_on_a_focused_destructive_button_in_a_dialog_does_nothing() {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    use std::cell::RefCell;
    use std::rc::Rc;
    let _serial = serial();
    let hits = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let h = hits.clone();
    let mut driver = start(window(move || {
        let button = |name: &'static str, role| {
            let h = h.clone();
            Button::new(name)
                .role(role)
                .on_click(move || h.borrow_mut().push(name))
        };
        let (delete, ok) = (
            button("Delete", ButtonRole::Destructive),
            button("OK", ButtonRole::Default),
        );
        let dialog = Rc::new(RefCell::new(Some((delete, ok))));
        Column::new()
            .child(button("Erase", ButtonRole::Destructive))
            .child(Button::new("Open").on_click(move || {
                let dialog = dialog.clone();
                std::mem::forget(show_modal_overlay(OverlayPlacement::Center, move || {
                    let (delete, ok) = dialog.borrow_mut().take().expect("shown once");
                    Column::new().child(delete).child(ok).into()
                }));
            }))
            .into()
    }));
    let press = |driver: &mut Win32TestDriver, name: &str, key: u16| {
        let id = button_named(driver, name);
        driver.perform(id, NativeAction::Focus);
        driver.pump(SETTLE);
        assert_eq!(driver.focused(), Some(id), "{name}");
        driver.press_key(id, key);
        driver.pump(SETTLE);
        std::mem::take(&mut *hits.borrow_mut())
    };
    assert_eq!(press(&mut driver, "Erase", VK_RETURN.0), ["Erase"]);
    let open = button_named(&driver, "Open");
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    assert!(press(&mut driver, "Delete", VK_RETURN.0).is_empty());
    assert_eq!(press(&mut driver, "OK", VK_RETURN.0), ["OK"]);
    assert_eq!(press(&mut driver, "Delete", VK_SPACE.0), ["Delete"]);
}

/// The text of a widget's window.
fn window_text(driver: &Win32TestDriver, id: WidgetId) -> String {
    super::text::get_window_text(driver.hwnd(id).expect("window"))
}

/// Click (press and release through the window under the point) the
/// centre of the button labelled `name`.
fn pointer_click_named(driver: &mut Win32TestDriver, name: &str) {
    let window = WindowId(1);
    let scale = driver.window_scale(window);
    let top = driver.window_hwnd(window).unwrap();
    let r = screen_rect(driver.hwnd(button_named(driver, name)).unwrap());
    let mut origin = windows::Win32::Foundation::POINT::default();
    // SAFETY: plain coordinate query on a live window.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(top, &mut origin);
    }
    let at = (
        ((r.left + r.right) / 2 - origin.x) as f32 / scale,
        ((r.top + r.bottom) / 2 - origin.y) as f32 / scale,
    );
    driver
        .pointer_down(window, at, PointerButton::Primary, Modifiers::default())
        .unwrap();
    driver
        .pointer_up(window, at, PointerButton::Primary, Modifiers::default())
        .unwrap();
    driver.pump(SETTLE);
}

type Hits = std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>;

/// A modal dialog with a default button that records `name` and closes it.
fn confirm_dialog(hits: Hits, name: &'static str, extra: Option<View>) -> OverlayHandle {
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    use std::cell::RefCell;
    use std::rc::Rc;
    let handle: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let slot = handle.clone();
    let extra = Rc::new(RefCell::new(extra));
    let shown = show_modal_overlay(OverlayPlacement::Center, move || {
        let (h, s) = (hits.clone(), slot.clone());
        let mut column = Column::new().padding(16.0).child(
            Button::new(name)
                .role(ButtonRole::Default)
                .width(160.0)
                .height(60.0)
                .on_click(move || {
                    h.borrow_mut().push(name);
                    if let Some(d) = s.borrow().as_ref() {
                        d.close();
                    }
                }),
        );
        if let Some(view) = extra.borrow_mut().take() {
            column = column.child(view);
        }
        column.into()
    });
    *handle.borrow_mut() = Some(shown.clone());
    shown
}

/// Review round 2, major 1 and 3: Return in a field whose submit handler
/// opens a confirmation does not also confirm it (the handler owns the
/// key), and typed keys do not reach the field behind the modal, which cannot
/// keep the focus.
#[test]
fn a_return_that_opens_a_modal_does_not_confirm_it_and_the_field_behind_gets_no_keys() {
    use aluminium_core::protocol::Key;
    let _serial = serial();
    let hits: Hits = Default::default();
    let h = hits.clone();
    let mut driver = start(window(move || {
        let h = h.clone();
        Column::new()
            .child(TextInput::new().a11y_label("Doc").on_submit(move || {
                confirm_dialog(h.clone(), "Confirm", None);
            }))
            .into()
    }));
    let field = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    driver
        .key_press(WindowId(1), Key::Enter, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    assert!(
        hits.borrow().is_empty(),
        "the Return that opened the dialog confirmed it: {:?}",
        hits.borrow()
    );
    assert!(button_named_opt(&driver, "Confirm"), "the dialog is open");
    // The dialog has the focus, and takes it back from the field behind it.
    let in_dialog = |driver: &Win32TestDriver| {
        let on = driver.focused().expect("something has the focus");
        let st = driver.session().shared.state.borrow();
        assert!(super::widget_keys::topmost_modal(&st, WindowId(1)).is_some());
        assert_eq!(st.widgets[&on.0].kind, WidgetKind::Button, "the focused");
        !super::widget_keys::behind_modal(&st, on)
    };
    assert!(in_dialog(&driver), "the dialog has the focus");
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    assert!(in_dialog(&driver), "the focus stays in it");
    driver
        .key_press(WindowId(1), Key::Character('x'), Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        window_text(&driver, field),
        "",
        "a key typed into the field behind the modal"
    );
    // The next Return is the dialog's.
    driver
        .key_press(WindowId(1), Key::Enter, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*hits.borrow(), vec!["Confirm"]);
}

/// Review round 2, major 2: a modal opened from a modal lies above it:
/// a click on the second dialog reaches it, and Return is its default's.
#[test]
fn a_second_modal_opened_from_the_first_takes_clicks_and_return() {
    use aluminium_core::protocol::Key;
    let _serial = serial();
    let hits: Hits = Default::default();
    let h = hits.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Modals", move || {
                let h = h.clone();
                Column::new()
                    .child(Button::new("Open first").on_click(move || {
                        let h2 = h.clone();
                        let opener = Button::new("Open second")
                            .width(160.0)
                            .height(60.0)
                            .on_click(move || {
                                confirm_dialog(h2.clone(), "Second OK", None);
                            })
                            .into();
                        confirm_dialog(h.clone(), "First OK", Some(opener));
                    }))
                    .into()
            })
            .size(480.0, 360.0),
        ),
    );
    let open = button_named(&driver, "Open first");
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    // Clicks: open the second through a real click, then click its button.
    pointer_click_named(&mut driver, "Open second");
    assert!(
        button_named_opt(&driver, "Second OK"),
        "the second dialog opened"
    );
    pointer_click_named(&mut driver, "Second OK");
    assert_eq!(
        *hits.borrow(),
        vec!["Second OK"],
        "the click reached the second dialog"
    );
    // Return: open the second again. Focus is on "Open second", in the
    // first dialog, behind the second: Return is the second's default,
    // not the focused button's (which would open a third) nor the first
    // dialog's default.
    pointer_click_named(&mut driver, "Open second");
    driver
        .key_press(WindowId(1), Key::Enter, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*hits.borrow(), vec!["Second OK", "Second OK"]);
    assert!(
        !button_named_opt(&driver, "Second OK"),
        "the second dialog closed"
    );
}

fn button_named_opt(driver: &Win32TestDriver, name: &str) -> bool {
    driver
        .widgets()
        .into_iter()
        .any(|id| driver.snapshot(id).and_then(|s| s.text).as_deref() == Some(name))
}

/// Review round 2, minor: overlaps are recomputed only for a window whose
/// top level changed, not after every batch.
#[test]
fn overlaps_are_restacked_only_when_the_top_level_changes() {
    use aluminium_core::protocol::{Mutation, Prop};
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .child(
                Surface::new()
                    .width(80.0)
                    .height(30.0)
                    .child(Text::new("Inside")),
            )
            .into()
    }));
    let shared = &driver.session().shared;
    let passes = || shared.state.borrow().stack_passes;
    let label = nth(&driver, WidgetKind::Label, 0);
    let before = passes();
    // A batch that changes nothing at the top level.
    super::batch::apply_batch(
        &shared.shell.shared,
        vec![Mutation::SetProp {
            id: label,
            prop: Prop::Text("Changed".into()),
        }],
    )
    .expect("apply");
    super::batch::apply_batch(&shared.shell.shared, vec![]).expect("apply");
    assert_eq!(passes(), before, "an unrelated batch restacked");
    // Moving a top-level widget does.
    let surface = nth(&driver, WidgetKind::Surface, 0);
    let frame = driver.snapshot(surface).unwrap().frame;
    super::batch::apply_batch(
        &shared.shell.shared,
        vec![Mutation::SetFrame {
            id: surface,
            frame: aluminium_core::protocol::Rect {
                x: frame.x + 4.0,
                ..frame
            },
        }],
    )
    .expect("apply");
    assert_eq!(passes(), before + 1, "a moved top-level widget");
}

/// WS-2C item 1: a clickable surface (a themed button) takes a key
/// equivalent (step 3, `surface_key_equivalents`) and a button role (step
/// 4) while focus is in a text field; a disabled one takes neither.
#[test]
fn a_themed_button_surface_takes_its_shortcut_and_role_from_a_text_field() {
    use aluminium_core::protocol::{Key, Mutation, Prop, Shortcut};
    let _serial = serial();
    let hits: Hits = Default::default();
    let h = hits.clone();
    let mut driver = start(window(move || {
        let (h1, h2) = (h.clone(), h.clone());
        Column::new()
            .child(TextInput::new().a11y_label("Field"))
            .child(
                Surface::new()
                    .width(80.0)
                    .height(30.0)
                    .a11y_role(AccessibilityRole::Button)
                    .a11y_label("Save")
                    .on_click(move || h1.borrow_mut().push("save")),
            )
            .child(
                Surface::new()
                    .width(80.0)
                    .height(30.0)
                    .a11y_role(AccessibilityRole::Button)
                    .a11y_label("OK")
                    .on_click(move || h2.borrow_mut().push("ok")),
            )
            .into()
    }));
    let save = nth(&driver, WidgetKind::Surface, 0);
    let ok = nth(&driver, WidgetKind::Surface, 1);
    let shared = driver.session().shared.clone();
    let apply =
        |mutations| super::batch::apply_batch(&shared.shell.shared, mutations).expect("apply");
    // The core sends a themed button's shortcut and role so.
    apply(vec![
        Mutation::SetProp {
            id: save,
            prop: Prop::KeyEquivalent(Shortcut::primary('s')),
        },
        Mutation::SetProp {
            id: ok,
            prop: Prop::ButtonRole(ButtonRole::Default),
        },
    ]);
    let field = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    driver
        .key_press(WindowId(1), Key::Character('s'), Modifiers::CONTROL)
        .unwrap();
    driver
        .key_press(WindowId(1), Key::Enter, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*hits.borrow(), vec!["save", "ok"]);
    // Disabled, the shortcut does nothing.
    apply(vec![Mutation::SetProp {
        id: save,
        prop: Prop::Enabled(false),
    }]);
    hits.borrow_mut().clear();
    driver
        .key_press(WindowId(1), Key::Character('s'), Modifiers::CONTROL)
        .unwrap();
    driver.pump(SETTLE);
    assert!(hits.borrow().is_empty(), "{:?}", hits.borrow());
    assert_eq!(
        window_text(&driver, field),
        "",
        "the shortcut typed into the field"
    );
}

/// WS-2C item 3: an editor in a text field's themed chrome draws no frame
/// (no `WS_BORDER`); a native one keeps it, at the top level and inside a
/// plain surface (a dialog panel).
#[test]
fn an_editor_in_themed_field_chrome_has_no_frame() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .gap(8.0)
            .child(TextInput::new().a11y_label("Native"))
            .child(
                Surface::new()
                    .background(Rgba::rgb(255, 255, 255))
                    .padding(8.0)
                    .child(TextInput::new().a11y_label("Panel")),
            )
            .child(ThemeScope::control_style(
                ControlStyle::Themed,
                TextInput::new().a11y_label("Themed"),
            ))
            .into()
    }));
    // An EDIT created with WS_BORDER drops the style and draws the border
    // inside its client area, so neither its styles nor its window and
    // client rectangles show it; its formatting rectangle (EM_GETRECT) is
    // inset by the border, so a framed field's text starts further in.
    let text_left = |n: usize| {
        use windows::Win32::UI::Controls::EM_GETRECT;
        use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
        let hwnd = driver.hwnd(nth(&driver, WidgetKind::TextInput, n)).unwrap();
        let mut rect = RECT::default();
        // SAFETY: EM_GETRECT writes a RECT to a live EDIT of this thread.
        unsafe {
            SendMessageW(
                hwnd,
                EM_GETRECT,
                None,
                Some(LPARAM(&mut rect as *mut RECT as isize)),
            );
        }
        rect.left
    };
    let lefts = [text_left(0), text_left(1), text_left(2)];
    assert_eq!(
        lefts[0], lefts[1],
        "a field in a plain surface keeps its frame: {lefts:?}"
    );
    assert!(
        lefts[2] < lefts[0],
        "a field in themed chrome draws none: {lefts:?}"
    );
}

/// WS-2C2: a borderless editor (`Prop::Borderless`) is created without
/// `WS_BORDER`, native or in themed chrome, text field and text area alike;
/// one without the prop keeps its frame.
#[test]
fn a_borderless_editor_has_no_frame() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .gap(8.0)
            .child(
                TextInput::new()
                    .a11y_label("Framed")
                    .control_style(ControlStyle::Native),
            )
            .child(
                TextInput::new()
                    .borderless()
                    .a11y_label("Plain")
                    .control_style(ControlStyle::Native),
            )
            .child(TextArea::new().a11y_label("Framed area").height(60.0))
            .child(
                TextArea::new()
                    .borderless()
                    .a11y_label("Plain area")
                    .height(60.0),
            )
            .into()
    }));
    // As above: a framed EDIT insets its formatting rectangle by the
    // border it draws inside its client area.
    let text_left = |kind: WidgetKind, n: usize| {
        use windows::Win32::UI::Controls::EM_GETRECT;
        use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
        let hwnd = driver.hwnd(nth(&driver, kind, n)).unwrap();
        let mut rect = RECT::default();
        // SAFETY: EM_GETRECT writes a RECT to a live EDIT of this thread.
        unsafe {
            SendMessageW(
                hwnd,
                EM_GETRECT,
                None,
                Some(LPARAM(&mut rect as *mut RECT as isize)),
            );
        }
        rect.left
    };
    for kind in [WidgetKind::TextInput, WidgetKind::TextArea] {
        let (framed, plain) = (text_left(kind, 0), text_left(kind, 1));
        assert!(
            plain < framed,
            "{kind:?}: a borderless editor draws no frame: {plain} vs {framed}"
        );
    }
}

#[test]
fn themed_field_chrome_is_no_element_of_its_own() {
    let _serial = serial();
    let driver = start(window(|| {
        ThemeScope::control_style(ControlStyle::Themed, TextInput::new().a11y_label("Search"))
            .into()
    }));
    // The chrome is an unnamed Group surface; the headless reference lists
    // its content in its place, so the field sits right under the window.
    let tree = driver.accessibility_tree().unwrap();
    assert!(
        tree.lines()
            .any(|l| l.starts_with("  text-field \"Search\"")),
        "the field is a direct child of the window:\n{tree}"
    );
    assert!(
        !tree.lines().any(|l| l.trim() == "group"),
        "no unnamed group:\n{tree}"
    );
}

/// The chrome's parent surface (the presentational group) of the only
/// text input.
fn field_chrome(driver: &Win32TestDriver) -> WidgetId {
    let field = nth(driver, WidgetKind::TextInput, 0);
    let st = driver.session().shared.state.borrow();
    match st.widgets[&field.0].parent {
        NativeParent::SurfaceContent(s) => s,
        other => panic!("the field is not in a surface: {other:?}"),
    }
}

/// A presentational group stops being one when it becomes focusable or
/// gains pointer handlers, and is one again when it loses them: UI
/// Automation's control view follows both ways.
#[test]
fn field_chrome_that_gains_behaviour_becomes_an_element() {
    use aluminium_core::protocol::{Mutation, PointerMask, Prop};
    let _serial = serial();
    let driver = start(window(|| {
        ThemeScope::control_style(ControlStyle::Themed, TextInput::new().a11y_label("Search"))
            .into()
    }));
    let chrome = field_chrome(&driver);
    let set = |prop: Prop| {
        super::batch::apply_batch(
            &driver.session().shared.shell.shared,
            vec![Mutation::SetProp { id: chrome, prop }],
        )
        .expect("apply");
    };
    let grouped = || {
        let tree = driver.accessibility_tree().unwrap();
        let group = tree.lines().any(|l| l.trim_start().starts_with("group"));
        let nested = tree
            .lines()
            .any(|l| l.starts_with("    text-field \"Search\""));
        assert_eq!(
            group, nested,
            "the field is under the group iff it shows:\n{tree}"
        );
        group
    };
    assert!(!grouped(), "presentational at first");
    set(Prop::Focusable(true));
    assert!(grouped(), "a focusable group is an element");
    set(Prop::Focusable(false));
    assert!(!grouped(), "presentational again");
    set(Prop::PointerEvents(PointerMask::PRESS));
    assert!(grouped(), "a group with pointer handlers is an element");
    set(Prop::PointerEvents(PointerMask::NONE));
    assert!(!grouped(), "presentational again");
}

/// A theme may leave a text field's chrome transparent and borderless at
/// rest and paint a border only on focus: the editor inside is still
/// created frameless, since the chrome is known by its shape, not paint.
#[test]
fn an_editor_in_transparent_resting_chrome_has_no_frame() {
    let _serial = serial();
    let driver = start(window(|| {
        let mut theme = Theme::fluent();
        theme.components.text_field = Default::default();
        Column::new()
            .gap(8.0)
            .child(TextInput::new().a11y_label("Native"))
            .child(ThemeScope::new(
                theme,
                ThemeScope::control_style(
                    ControlStyle::Themed,
                    TextInput::new().a11y_label("Bare"),
                ),
            ))
            .into()
    }));
    let chrome = {
        let field = nth(&driver, WidgetKind::TextInput, 1);
        let st = driver.session().shared.state.borrow();
        match st.widgets[&field.0].parent {
            NativeParent::SurfaceContent(s) => s,
            other => panic!("the field is not in a surface: {other:?}"),
        }
    };
    {
        let st = driver.session().shared.state.borrow();
        let w = &st.widgets[&chrome.0];
        assert!(
            w.background.is_none_or(|c| c.a == 0)
                && (w.border_width == 0.0 || w.border_color.is_none_or(|c| c.a == 0)),
            "the resting chrome paints nothing"
        );
    }
    let text_left = |n: usize| {
        use windows::Win32::UI::Controls::EM_GETRECT;
        let hwnd = driver.hwnd(nth(&driver, WidgetKind::TextInput, n)).unwrap();
        let mut rect = RECT::default();
        // SAFETY: EM_GETRECT writes a RECT to a live EDIT of this thread.
        unsafe {
            SendMessageW(
                hwnd,
                EM_GETRECT,
                None,
                Some(LPARAM(&mut rect as *mut RECT as isize)),
            );
        }
        rect.left
    };
    let lefts = [text_left(0), text_left(1)];
    assert!(
        lefts[1] < lefts[0],
        "the bare field draws no frame: {lefts:?}"
    );
}

/// Windows hands a disabled child window's presses to its parent: a press
/// on a disabled themed control inside a clickable surface clicks neither.
#[test]
fn a_press_on_a_disabled_surface_does_not_click_the_surface_around_it() {
    use aluminium_core::protocol::{Mutation, Prop};
    let _serial = serial();
    let hits: Hits = Default::default();
    let h = hits.clone();
    let mut driver = start(window(move || {
        let (outer, inner) = (h.clone(), h.clone());
        Surface::new()
            .padding(20.0)
            .a11y_role(AccessibilityRole::Button)
            .a11y_label("Card")
            .on_click(move || outer.borrow_mut().push("card"))
            .child(
                Surface::new()
                    .width(80.0)
                    .height(30.0)
                    .a11y_role(AccessibilityRole::Button)
                    .a11y_label("Inner")
                    .on_click(move || inner.borrow_mut().push("inner")),
            )
            .into()
    }));
    let inner = {
        let st = driver.session().shared.state.borrow();
        let found = st
            .widgets
            .iter()
            .find(|(_, w)| w.a11y.label == "Inner")
            .map(|(id, _)| WidgetId(*id));
        found.expect("the inner surface")
    };
    let click = |driver: &mut Win32TestDriver| {
        let window = WindowId(1);
        let scale = driver.window_scale(window);
        let top = driver.window_hwnd(window).unwrap();
        let r = screen_rect(driver.hwnd(inner).unwrap());
        let mut origin = windows::Win32::Foundation::POINT::default();
        // SAFETY: plain coordinate query on a live window.
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(top, &mut origin);
        }
        let at = (
            ((r.left + r.right) / 2 - origin.x) as f32 / scale,
            ((r.top + r.bottom) / 2 - origin.y) as f32 / scale,
        );
        driver
            .pointer_down(window, at, PointerButton::Primary, Modifiers::default())
            .unwrap();
        driver
            .pointer_up(window, at, PointerButton::Primary, Modifiers::default())
            .unwrap();
        driver.pump(SETTLE);
    };
    click(&mut driver);
    assert_eq!(*hits.borrow(), ["inner"], "an enabled inner surface");
    hits.borrow_mut().clear();
    super::batch::apply_batch(
        &driver.session().shared.shell.shared,
        vec![Mutation::SetProp {
            id: inner,
            prop: Prop::Enabled(false),
        }],
    )
    .expect("apply");
    click(&mut driver);
    assert!(hits.borrow().is_empty(), "clicked: {:?}", hits.borrow());
}

/// Review round 1, finding 7: siblings that overlap keep the document's
/// order for Tab and UI Automation (on Win32 both follow the z-order), and
/// the later one still takes the pointer where it lies over the earlier
/// one: the earlier one's window leaves that part out (its region).
#[test]
fn overlapping_siblings_keep_document_order_and_the_later_takes_the_click() {
    use aluminium_core::protocol::{Mutation, Rect};
    use windows::core::BSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ButtonControlTypeId,
        UIA_ControlTypePropertyId,
    };
    let _serial = serial();
    let hits: Hits = Default::default();
    let h = hits.clone();
    let mut driver = start(window(move || {
        let mut column = Column::new();
        for name in ["A", "B", "C"] {
            let h = h.clone();
            column = column.child(
                Button::new(name)
                    .width(120.0)
                    .height(40.0)
                    .on_click(move || h.borrow_mut().push(name)),
            );
        }
        column.into()
    }));
    let (a, b, c) = (
        button_named(&driver, "A"),
        button_named(&driver, "B"),
        button_named(&driver, "C"),
    );
    // C moves over the right half of A, and only A.
    let fa = driver.snapshot(a).unwrap().frame;
    let fc = driver.snapshot(c).unwrap().frame;
    super::batch::apply_batch(
        &driver.session().shared.shell.shared,
        vec![Mutation::SetFrame {
            id: c,
            frame: Rect {
                x: fa.x + 60.0,
                y: fa.y,
                ..fc
            },
        }],
    )
    .expect("apply");
    driver.pump(SETTLE);
    assert_eq!(
        texts(&driver, &window_children(&driver)),
        strings(&["A", "B", "C"]),
        "the native order is the document's"
    );
    // Tab.
    driver.perform(a, NativeAction::Focus);
    driver.pump(SETTLE);
    let mut visited = vec![];
    for _ in 0..2 {
        let focused = driver.focused().expect("a focused button");
        driver.press_key(focused, VK_TAB.0);
        driver.pump(SETTLE);
        visited.push(driver.focused().expect("a focused button"));
    }
    assert_eq!(visited, vec![b, c], "Tab follows the document");
    // UI Automation.
    let top = driver.window_hwnd(WindowId(1)).unwrap();
    let _com = super::util::ComGuard::init();
    // SAFETY: COM on this thread; standard in-process activation and calls
    // on live objects.
    let names: Vec<String> = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).expect("UIA");
        let buttons = automation
            .CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_ButtonControlTypeId.0),
            )
            .expect("condition");
        let found = automation
            .ElementFromHandle(top)
            .expect("window element")
            .FindAll(TreeScope_Descendants, &buttons)
            .expect("buttons");
        (0..found.Length().unwrap())
            .map(|i| found.GetElement(i).unwrap().CurrentName().unwrap())
            .map(|name: BSTR| name.to_string())
            .collect()
    };
    let names: Vec<String> = names
        .into_iter()
        .filter(|n| ["A", "B", "C"].contains(&n.as_str()))
        .collect();
    assert_eq!(names, strings(&["A", "B", "C"]), "UIA follows the document");
    // The pointer: on the shared part C, beside it A.
    let scale = driver.window_scale(WindowId(1));
    let mut origin = windows::Win32::Foundation::POINT::default();
    // SAFETY: plain coordinate query on a live window.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(top, &mut origin);
    }
    let ra = screen_rect(driver.hwnd(a).unwrap());
    let rc = screen_rect(driver.hwnd(c).unwrap());
    let y = ((ra.top + ra.bottom) / 2 - origin.y) as f32 / scale;
    let shared_x = ((rc.left + ra.right) / 2 - origin.x) as f32 / scale;
    let a_only_x = ((ra.left + rc.left) / 2 - origin.x) as f32 / scale;
    for x in [shared_x, a_only_x] {
        driver
            .pointer_down(
                WindowId(1),
                (x, y),
                PointerButton::Primary,
                Modifiers::default(),
            )
            .unwrap();
        driver
            .pointer_up(
                WindowId(1),
                (x, y),
                PointerButton::Primary,
                Modifiers::default(),
            )
            .unwrap();
        driver.pump(SETTLE);
    }
    assert_eq!(*hits.borrow(), vec!["C", "A"], "who took the clicks");
    assert!(driver.take_error().is_none());
}

/// Review round 1, finding 7: a later sibling animating *through* an
/// earlier one, from beside it to its other side, lies over it on the
/// way: it is lifted for the whole path, and takes the pointer where it is
/// over the earlier one at that moment.
#[test]
fn a_sibling_animating_through_another_lies_over_it_on_the_way() {
    use aluminium_core::protocol::{AnimationCurve, Mutation, Rect};
    use windows::Win32::UI::WindowsAndMessaging::WindowFromPoint;
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .child(Button::new("A").width(60.0).height(40.0))
            .child(Button::new("C").width(60.0).height(40.0))
            .into()
    }));
    driver.simulate_environment(Some(aluminium_core::protocol::Environment::default()));
    driver.take_events();
    let (a, c) = (button_named(&driver, "A"), button_named(&driver, "C"));
    let fa = driver.snapshot(a).unwrap().frame;
    let at = |x: f32| Rect {
        x,
        y: fa.y,
        width: 60.0,
        height: 40.0,
    };
    let shared = driver.session().shared.clone();
    // A in the middle, C at its left, neither overlapping.
    super::batch::apply_batch(
        &shared.shell.shared,
        vec![
            Mutation::SetFrame {
                id: a,
                frame: at(100.0),
            },
            Mutation::SetFrame {
                id: c,
                frame: at(0.0),
            },
        ],
    )
    .expect("apply");
    driver.pump(SETTLE);
    // C travels to A's right over four seconds, through A.
    super::batch::apply_batch(
        &shared.shell.shared,
        vec![
            Mutation::Transaction {
                duration_ms: 4000,
                curve: AnimationCurve::Linear,
            },
            Mutation::SetFrame {
                id: c,
                frame: at(200.0),
            },
        ],
    )
    .expect("apply");
    let (ha, hc) = (driver.hwnd(a).unwrap(), driver.hwnd(c).unwrap());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    let mut checked = 0;
    while std::time::Instant::now() < deadline {
        driver.pump(std::time::Duration::from_millis(20));
        let (ra, rc) = (screen_rect(ha), screen_rect(hc));
        let (left, right) = (ra.left.max(rc.left), ra.right.min(rc.right));
        if right - left >= 8 {
            let point = windows::Win32::Foundation::POINT {
                x: (left + right) / 2,
                y: (ra.top + ra.bottom) / 2,
            };
            // SAFETY: a plain query.
            let hit = unsafe { WindowFromPoint(point) };
            assert_eq!(
                hit, hc,
                "where C lies over A ({point:?}, A {ra:?}, C {rc:?}), A takes the pointer"
            );
            checked += 1;
        }
    }
    assert!(checked > 3, "C was over A in only {checked} steps");
    assert!(driver.take_error().is_none());
}

/// A field in a table's cell, in a modal surface or a dialog, gets the keys
/// typed after a click on it: nothing behind the topmost modal surface gets
/// any, and a cell's views count as in the table.
#[test]
fn a_field_in_a_cell_of_a_modal_table_gets_the_keys_after_a_click() {
    use aluminium_core::components::content::{Cell as TableCell, Table, TableColumn};
    use aluminium_core::components::shell::{Dialog, DialogHandle};
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    use std::cell::RefCell;
    use std::rc::Rc;
    let _serial = serial();
    let table = || -> View {
        let rows = Table::new(|| (0..3u32).collect(), |i: &u32| *i)
            .label("Notes")
            .column(TableColumn::new("note", "Note", |_: &u32| {
                TableCell::view(TextInput::new)
            }));
        Surface::new().width(260.0).height(160.0).child(rows).into()
    };
    for in_dialog in [true, false] {
        let what = if in_dialog {
            "a dialog"
        } else {
            "a modal surface"
        };
        let shown: Rc<RefCell<(Option<DialogHandle>, Option<OverlayHandle>)>> = Rc::default();
        let keep = shown.clone();
        let mut driver = start(window(move || {
            let mut keep = keep.borrow_mut();
            match in_dialog {
                _ if keep.0.is_some() || keep.1.is_some() => {}
                true => keep.0 = Some(Dialog::new("Notes", table).show()),
                false => keep.1 = Some(show_modal_overlay(OverlayPlacement::Center, table)),
            }
            TextInput::new().into()
        }));
        driver.pump(SETTLE);
        let hosted: Vec<WidgetId> = {
            let st = driver.session().shared.state.borrow();
            let in_cell =
                |id: &WidgetId| matches!(st.widgets[&id.0].parent, NativeParent::TableCell(_));
            driver.widgets().into_iter().filter(in_cell).collect()
        };
        let top = |id: &WidgetId| screen_rect(driver.hwnd(*id).unwrap()).top;
        let field = *hosted
            .iter()
            .max_by_key(|id| top(id))
            .expect("a cell's field");
        super::tests_buttons::click_on(&mut driver, field);
        assert_eq!(driver.focused(), Some(field), "{what}: the click");
        for c in ['h', 'i'] {
            driver
                .key_press(WindowId(1), Key::Character(c), Modifiers::NONE)
                .unwrap();
        }
        let text = driver.snapshot(field).unwrap().text;
        assert_eq!(text.as_deref(), Some("hi"), "{what}");
    }
}
