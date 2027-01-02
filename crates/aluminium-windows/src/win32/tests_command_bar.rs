//! Native tests for the command bar (`command_bar.rs`, phase 5b-6): the
//! toolbar drawn as a Fluent command bar over the content, its items and
//! their states, the overflow menu, the search field, the keyboard and UI
//! Automation. Input goes through the message queue as a user's does.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Key, Modifiers, ToolbarItemId, WidgetKind, WindowId};
use aluminium_core::runtime::FocusHandle;

use super::driver::Win32TestDriver;
use super::driver_toolbar::{ToolbarFocus, ToolbarItemReadback};
use super::tests::{nth, screen_rect, serial, start, SETTLE};

use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, IsWindowVisible};

pub(super) type Log = Rc<RefCell<Vec<String>>>;

pub(super) const W: WindowId = WindowId(1);

/// A window with a toolbar: Add, Delete (enabled by `can_delete`), Share
/// (no icon: a label), a separator, Bold (checked by `bold`), More
/// (secondary: always in "…"), and a search field.
pub(super) fn bar_app(log: Log, can_delete: Signal<bool>, bold: Signal<bool>, width: f32) -> App {
    App::new().window(
        Window::new("Bar", move || {
            Column::new()
                .padding(12.0)
                .child(Text::new("content"))
                .child(TextInput::new().a11y_label("Name"))
                .into()
        })
        .style(WindowStyle::Unified)
        .size(width, 260.0)
        .min_size(100.0, 100.0)
        .toolbar(move || {
            let l = log.clone();
            let (add, delete, share, b, more, find) = (
                l.clone(),
                l.clone(),
                l.clone(),
                l.clone(),
                l.clone(),
                l.clone(),
            );
            Toolbar::new()
                .item(
                    ToolbarItem::button("Add")
                        .icon(Icon::Add)
                        .tooltip("Add an item")
                        .on_action(move || add.borrow_mut().push("add".into())),
                )
                .item(
                    ToolbarItem::button("Delete")
                        .icon(Icon::Delete)
                        .enabled(can_delete)
                        .on_action(move || delete.borrow_mut().push("delete".into())),
                )
                .item(
                    ToolbarItem::button("Share")
                        .on_action(move || share.borrow_mut().push("share".into())),
                )
                .item(ToolbarItem::separator())
                .item(
                    ToolbarItem::button("Bold")
                        .icon(Icon::Star)
                        .checked(bold)
                        .on_action(move || {
                            b.borrow_mut().push("bold".into());
                            bold.update(|on| *on = !*on);
                        }),
                )
                .item(
                    ToolbarItem::button("More")
                        .placement(ToolbarPlacement::Secondary)
                        .on_action(move || more.borrow_mut().push("more".into())),
                )
                .item(ToolbarItem::flexible_space())
                .item(
                    ToolbarItem::search("Search")
                        .on_change(move |t| find.borrow_mut().push(format!("search {t}"))),
                )
        }),
    )
}

pub(super) fn items(driver: &Win32TestDriver) -> Vec<ToolbarItemReadback> {
    driver.toolbar_items(W)
}

pub(super) fn item(driver: &Win32TestDriver, title: &str) -> ToolbarItemReadback {
    items(driver)
        .into_iter()
        .find(|i| i.title == title)
        .unwrap_or_else(|| panic!("no toolbar item {title:?}"))
}

pub(super) fn search_id(driver: &Win32TestDriver) -> ToolbarItemId {
    items(driver)
        .into_iter()
        .find(|i| i.search)
        .map(|i| i.id)
        .expect("a search item")
}

pub(super) fn actions(driver: &mut Win32TestDriver) -> Vec<ToolbarItemId> {
    driver
        .take_events()
        .into_iter()
        .filter_map(|e| match e {
            Event::ToolbarAction { item, .. } => Some(item),
            _ => None,
        })
        .collect()
}

#[test]
fn the_toolbar_is_a_command_bar_above_the_content_which_keeps_its_size() {
    let _serial = serial();
    let driver = start(bar_app(Log::default(), signal(false), signal(false), 640.0));
    let bar = driver.toolbar_hwnd(W).expect("a command bar window");
    // SAFETY: plain query.
    assert!(unsafe { IsWindowVisible(bar) }.as_bool());
    assert_eq!(driver.content_top(W), 48.0, "the bar is 48 points tall");
    // The content keeps the size asked for; the window grew by the bar.
    let hwnd = driver.window_hwnd(W).unwrap();
    let mut client = RECT::default();
    // SAFETY: rect is valid for writes.
    unsafe { GetClientRect(hwnd, &mut client) }.unwrap();
    let scale = driver.window_scale(W);
    assert_eq!(
        (client.right, client.bottom),
        (
            (640.0 * scale).round() as i32,
            ((260.0 + 48.0) * scale).round() as i32
        )
    );
    // The content starts under the bar, where the core placed it.
    let label = nth(&driver, WidgetKind::Label, 0);
    let bar_rect = screen_rect(bar);
    let label_rect = screen_rect(driver.hwnd(label).unwrap());
    assert!(
        label_rect.top >= bar_rect.bottom,
        "content {label_rect:?} is below the bar {bar_rect:?}"
    );
    let frame = driver.window_frame(label).unwrap();
    assert!(
        (frame.y - 12.0).abs() < 1.0,
        "window space is the content's: {frame:?}"
    );
}

#[test]
fn items_are_placed_with_icons_labels_and_their_states() {
    let _serial = serial();
    let driver = start(bar_app(Log::default(), signal(false), signal(true), 640.0));
    let all = items(&driver);
    let on_bar: Vec<_> = all
        .iter()
        .filter(|i| i.on_bar)
        .map(|i| i.title.as_str())
        .collect();
    // Primary commands lead in toolbar order; More is secondary.
    assert_eq!(&on_bar[..3], ["Add", "Delete", "Share"]);
    assert!(
        item(&driver, "More").in_overflow,
        "a secondary command is in the overflow"
    );
    assert!(driver.toolbar_overflow_shown(W));
    // An icon with a title shows both; a title alone is a label.
    assert!(item(&driver, "Add").labelled);
    assert!(item(&driver, "Share").labelled);
    // State.
    assert!(!item(&driver, "Delete").enabled);
    assert_eq!(item(&driver, "Bold").checked, Some(true));
    // Left to right, the search field last, at the trailing edge.
    let x = |t: &str| item(&driver, t).rect.unwrap().0;
    assert!(x("Add") < x("Delete") && x("Delete") < x("Share") && x("Share") < x("Bold"));
    let search = items(&driver)
        .into_iter()
        .find(|i| i.id == search_id(&driver))
        .unwrap();
    let r = search.rect.unwrap();
    // The search field trails, before "…" (which is always last).
    assert!(r.0 + r.2 > 560.0, "the search field trails: {r:?}");
}

#[test]
fn clicking_an_item_reports_its_action_and_a_disabled_one_does_nothing() {
    let _serial = serial();
    let log = Log::default();
    let can_delete = signal(false);
    let mut driver = start(bar_app(log.clone(), can_delete, signal(false), 640.0));
    driver.take_events();
    let delete = item(&driver, "Delete").id;
    driver.click_toolbar_item(W, delete).unwrap();
    driver.pump(SETTLE);
    assert!(log.borrow().is_empty(), "disabled: nothing runs");
    assert!(
        actions(&mut driver).is_empty(),
        "disabled: nothing is reported"
    );

    let add = item(&driver, "Add").id;
    driver.click_toolbar_item(W, add).unwrap();
    driver.pump(SETTLE);
    assert_eq!(actions(&mut driver), [add]);
    assert_eq!(*log.borrow(), ["add"]);

    driver.core().handle().setter(&can_delete).set(true);
    driver.pump(SETTLE);
    assert!(
        item(&driver, "Delete").enabled,
        "SetToolbarItemState enables it"
    );
    driver.click_toolbar_item(W, delete).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["add", "delete"]);
    assert!(driver.take_error().is_none());
}

#[test]
fn a_checked_item_is_drawn_with_the_accent_and_follows_its_state() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(bar_app(log.clone(), signal(false), signal(false), 640.0));
    let scale = driver.window_scale(W);
    // A pixel inside the Bold button, clear of its icon.
    let sample = |driver: &Win32TestDriver| {
        let r = item(driver, "Bold").rect.unwrap();
        let capture = driver.capture(W).expect("capture");
        let (x, y) = (
            ((r.0 + 3.0) * scale).round() as u32,
            ((r.1 + r.3 / 2.0) * scale).round() as u32,
        );
        let i = ((y * capture.width + x) * 4) as usize;
        [capture.rgba[i], capture.rgba[i + 1], capture.rgba[i + 2]]
    };
    let face = {
        let capture = driver.capture(W).unwrap();
        let i = ((2 * capture.width + 2) * 4) as usize;
        [capture.rgba[i], capture.rgba[i + 1], capture.rgba[i + 2]]
    };
    // Move the pointer off the bar so no hover fill shows.
    driver.pump(SETTLE);
    assert_eq!(item(&driver, "Bold").checked, Some(false));
    let off = sample(&driver);
    let bold = item(&driver, "Bold").id;
    driver.click_toolbar_item(W, bold).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["bold"]);
    assert_eq!(
        item(&driver, "Bold").checked,
        Some(true),
        "the state follows the app"
    );
    driver
        .pointer_move(W, (20.0, 200.0), Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    let on = sample(&driver);
    if !super::palette::high_contrast() {
        assert_eq!(off, face, "an unchecked button has no fill at rest");
    }
    assert_ne!(on, off, "a checked button is filled");
}

#[test]
fn items_that_do_not_fit_move_to_the_overflow_menu_and_run_from_it() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(bar_app(log.clone(), signal(true), signal(false), 300.0));
    let moved: Vec<_> = items(&driver)
        .into_iter()
        .filter(|i| i.in_overflow && i.title != "More")
        .map(|i| i.title)
        .collect();
    assert!(
        !moved.is_empty(),
        "a narrow bar moves commands to the overflow"
    );
    assert!(driver.toolbar_overflow_shown(W));
    // Each item is either on the bar or in the overflow.
    for i in items(&driver).iter().filter(|i| !i.title.is_empty()) {
        assert!(i.on_bar != i.in_overflow, "{i:?}");
    }
    driver.take_events();
    let more = item(&driver, "More").id;
    driver.click_toolbar_item(W, more).unwrap();
    driver.pump(SETTLE);
    assert_eq!(actions(&mut driver), [more]);
    assert_eq!(*log.borrow(), ["more"]);
    // Widening the window brings them back.
    driver.resize_window(W, 700.0, 260.0).unwrap();
    driver.pump(SETTLE);
    assert!(items(&driver)
        .iter()
        .filter(|i| i.title != "More" && !i.title.is_empty())
        .all(|i| i.on_bar));
    assert!(driver.take_error().is_none());
}

#[test]
fn the_search_field_reports_typing_and_return() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(bar_app(log.clone(), signal(false), signal(false), 640.0));
    let search = search_id(&driver);
    driver.take_events();
    driver.type_in_toolbar_search(W, search, "abc").unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["search abc"]);
    assert_eq!(
        driver.toolbar_search_text(W, search).as_deref(),
        Some("abc")
    );
    assert_eq!(
        driver.toolbar_focus(W),
        Some(ToolbarFocus::SearchField(search))
    );
    driver.take_events();
    driver.key_press(W, Key::Enter, Modifiers::NONE).unwrap();
    assert_eq!(actions(&mut driver), [search], "Return submits the search");
}

#[test]
fn the_app_writes_and_focuses_the_search_field() {
    let _serial = serial();
    let query = signal(String::new());
    let handle = FocusHandle::new();
    let changes = Log::default();
    let c = changes.clone();
    let h = handle.clone();
    let button_handle = handle.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Search", move || {
                let h = button_handle.clone();
                Column::new()
                    .child(TextInput::new())
                    .child(Button::new("Find").on_click(move || h.focus()))
                    .into()
            })
            .size(520.0, 200.0)
            .toolbar(move || {
                let c = c.clone();
                Toolbar::new().item(
                    ToolbarItem::search("Find")
                        .text(query)
                        .focus_handle(&h)
                        .on_change(move |t| c.borrow_mut().push(t)),
                )
            }),
        ),
    );
    driver.core().handle().setter(&query).set("hello".into());
    driver.pump(SETTLE);
    let search = items(&driver)[0].id;
    assert_eq!(
        driver.toolbar_search_text(W, search).as_deref(),
        Some("hello")
    );
    assert!(
        changes.borrow().is_empty(),
        "the app's own text is not reported back"
    );
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    // The app focuses the field (a button's handler calls the handle).
    let find = nth(&driver, WidgetKind::Button, 0);
    driver.perform(find, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(
        driver.toolbar_focus(W),
        Some(ToolbarFocus::SearchField(search))
    );
}

#[test]
fn arrows_move_within_the_bar_tab_leaves_it_and_f6_returns_to_the_content() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(bar_app(log.clone(), signal(false), signal(false), 640.0));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    let key = |driver: &mut Win32TestDriver, key: Key, m: Modifiers| {
        driver.key_press(W, key, m).unwrap();
    };
    let (add, share, bold) = (
        item(&driver, "Add").id,
        item(&driver, "Share").id,
        item(&driver, "Bold").id,
    );
    // F6: into the bar, on its first item.
    key(&mut driver, Key::F(6), Modifiers::NONE);
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Item(add)));
    // Right skips the disabled Delete and the separator.
    key(&mut driver, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Item(share)));
    key(&mut driver, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Item(bold)));
    key(&mut driver, Key::End, Modifiers::NONE);
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Overflow));
    key(&mut driver, Key::Home, Modifiers::NONE);
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Item(add)));
    // No wrapping.
    key(&mut driver, Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Item(add)));
    // Space presses the focused item.
    key(&mut driver, Key::Space, Modifiers::NONE);
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["add"]);
    // Tab: to the search field, then out to the content.
    let search = search_id(&driver);
    key(&mut driver, Key::Tab, Modifiers::NONE);
    assert_eq!(
        driver.toolbar_focus(W),
        Some(ToolbarFocus::SearchField(search))
    );
    key(&mut driver, Key::Tab, Modifiers::NONE);
    assert_eq!(driver.toolbar_focus(W), None);
    assert_eq!(
        driver.focused(),
        Some(input),
        "Tab leaves the bar for the content"
    );
    // Shift+Tab comes back into the search field, then the buttons.
    key(&mut driver, Key::Tab, Modifiers::SHIFT);
    assert_eq!(
        driver.toolbar_focus(W),
        Some(ToolbarFocus::SearchField(search))
    );
    key(&mut driver, Key::Tab, Modifiers::SHIFT);
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Overflow));
    // F6 goes back to the control the content had.
    key(&mut driver, Key::F(6), Modifiers::NONE);
    assert_eq!(driver.toolbar_focus(W), None);
    assert_eq!(driver.focused(), Some(input));
    assert!(driver.take_error().is_none());
}

/// Out of the toolbar, Tab goes to the header of a table first, and F6 to its rows.
#[test]
fn tab_leaves_the_bar_for_a_header_and_f6_for_the_rows() {
    let _serial = serial();
    let mut driver = start(
        App::new().window(
            Window::new("Files", || {
                super::tests_interaction::sorting_table("table").into()
            })
            .size(520.0, 300.0)
            .toolbar(|| Toolbar::new().item(ToolbarItem::button("Add"))),
        ),
    );
    let table = nth(&driver, WidgetKind::Table, 0);
    let now = |d: &Win32TestDriver| (d.focused(), super::table::tests::title(d, table));
    let press = |d: &mut Win32TestDriver, key: Key| {
        d.key_press(W, key, Modifiers::NONE).unwrap();
        d.pump(SETTLE);
    };
    // The window opens with the keyboard in no control: F6 takes it to the bar, and from
    // there to the first control.
    press(&mut driver, Key::F(6));
    assert!(driver.toolbar_focus(W).is_some());
    press(&mut driver, Key::F(6));
    assert_eq!(now(&driver), (Some(table), None));
    press(&mut driver, Key::ArrowDown);
    assert_eq!(driver.table_selection(table).unwrap().lead, Some(0));

    press(&mut driver, Key::F(6));
    press(&mut driver, Key::Tab);
    assert_eq!(now(&driver), (Some(table), Some(0)));
    // Back to the table that had it, which is a focus that comes back.
    press(&mut driver, Key::F(6));
    press(&mut driver, Key::F(6));
    assert_eq!(now(&driver), (Some(table), None));
    assert!(driver.take_error().is_none());
}

#[test]
fn focus_comes_back_to_the_overflow_button_after_its_menu_closes() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(bar_app(log.clone(), signal(false), signal(false), 640.0));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.key_press(W, Key::F(6), Modifiers::NONE).unwrap();
    driver.key_press(W, Key::End, Modifiers::NONE).unwrap();
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Overflow));
    // Down opens the menu; choosing from it runs the item, and the
    // keyboard is back on "…".
    driver.respond_to_next_toolbar_overflow(Some(item(&driver, "More").id));
    driver
        .key_press(W, Key::ArrowDown, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["more"]);
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Overflow));
    // Dismissed, likewise.
    driver.respond_to_next_toolbar_overflow(None);
    driver.key_press(W, Key::Space, Modifiers::NONE).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["more"]);
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Overflow));
}

#[test]
fn a_collapsed_search_opens_over_the_bar_and_escape_returns_to_its_button() {
    let _serial = serial();
    let mut driver = start(bar_app(Log::default(), signal(false), signal(false), 300.0));
    let search = search_id(&driver);
    let collapsed = items(&driver).into_iter().find(|i| i.id == search).unwrap();
    let r = collapsed.rect.expect("the search button is on the bar");
    assert!(
        r.2 <= 40.0,
        "a narrow bar collapses the search to a button: {r:?}"
    );
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.key_press(W, Key::F(6), Modifiers::NONE).unwrap();
    // To the search button: the last item before "…".
    driver.key_press(W, Key::End, Modifiers::NONE).unwrap();
    driver
        .key_press(W, Key::ArrowLeft, Modifiers::NONE)
        .unwrap();
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Item(search)));
    driver.key_press(W, Key::Space, Modifiers::NONE).unwrap();
    assert_eq!(
        driver.toolbar_focus(W),
        Some(ToolbarFocus::SearchField(search))
    );
    let open = items(&driver).into_iter().find(|i| i.id == search).unwrap();
    assert!(open.rect.unwrap().2 > 100.0, "the field opens over the bar");
    driver.key_press(W, Key::Escape, Modifiers::NONE).unwrap();
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Item(search)));
    assert!(
        items(&driver)
            .into_iter()
            .find(|i| i.id == search)
            .unwrap()
            .rect
            .unwrap()
            .2
            <= 40.0
    );
}

/// An emptied toolbar keeps an empty bar; `SetToolbar(None)` takes the
/// bar, its search field and its tooltips away, and the window shrinks so
/// the content keeps its size.
#[test]
fn removing_the_toolbar_takes_the_bar_away_and_the_content_keeps_its_size() {
    use aluminium_core::protocol::Mutation;
    use windows::Win32::UI::WindowsAndMessaging::IsWindow;
    let _serial = serial();
    let shown = signal(true);
    let mut driver = start(
        App::new().window(
            Window::new("Toggle", || Column::new().child(Text::new("x")).into())
                .size(400.0, 200.0)
                .toolbar(move || {
                    if shown.get() {
                        Toolbar::new()
                            .item(ToolbarItem::button("Go").icon(Icon::Add))
                            .item(ToolbarItem::search("Find"))
                    } else {
                        Toolbar::new()
                    }
                }),
        ),
    );
    let scale = driver.window_scale(W);
    let client = |driver: &Win32TestDriver| {
        let mut r = RECT::default();
        // SAFETY: rect is valid for writes.
        unsafe { GetClientRect(driver.window_hwnd(W).unwrap(), &mut r) }.unwrap();
        r.bottom
    };
    assert_eq!(client(&driver), ((200.0 + 48.0) * scale).round() as i32);
    // Emptied by the app: the core sends an empty toolbar.
    driver.core().handle().setter(&shown).set(false);
    driver.pump(SETTLE);
    assert!(items(&driver).is_empty());
    assert!(driver.toolbar_hwnd(W).is_some(), "an empty bar stays");
    driver.core().handle().setter(&shown).set(true);
    driver.pump(SETTLE);
    let search = search_id(&driver);
    let bar = driver.toolbar_hwnd(W).unwrap();
    let edit = driver.focus_search(W, search).expect("the search field");
    // Taken away.
    super::batch::apply_batch(
        &driver.session().shared.shell.shared,
        vec![Mutation::SetToolbar {
            window: W,
            toolbar: None,
        }],
    )
    .expect("apply");
    driver.pump(SETTLE);
    assert!(driver.toolbar_hwnd(W).is_none(), "no bar");
    // SAFETY: plain queries.
    unsafe {
        assert!(!IsWindow(Some(bar)).as_bool(), "the bar window is gone");
        assert!(!IsWindow(Some(edit)).as_bool(), "its search field is gone");
    }
    assert_eq!(client(&driver), (200.0 * scale).round() as i32);
    assert_eq!(driver.content_top(W), 0.0);
    let snapshot = driver.window_snapshot(W).unwrap();
    assert_eq!((snapshot.width, snapshot.height), (400.0, 200.0));
    assert!(driver.take_error().is_none());
}

/// The driver sizes and reads back the content, below the bar.
#[test]
fn the_driver_sizes_and_reads_back_the_content_below_the_bar() {
    let _serial = serial();
    let mut driver = start(bar_app(Log::default(), signal(false), signal(false), 640.0));
    let s = driver.window_snapshot(W).unwrap();
    assert_eq!((s.width, s.height), (640.0, 260.0));
    driver.resize_window(W, 500.0, 300.0).unwrap();
    driver.pump(SETTLE);
    let s = driver.window_snapshot(W).unwrap();
    assert_eq!((s.width, s.height), (500.0, 300.0));
    let mut client = RECT::default();
    // SAFETY: rect is valid for writes.
    unsafe { GetClientRect(driver.window_hwnd(W).unwrap(), &mut client) }.unwrap();
    let scale = driver.window_scale(W);
    assert_eq!(client.bottom, ((300.0 + 48.0) * scale).round() as i32);
}

/// The overflow menu shows checked and disabled items as such: read from
/// the real menu while it is open.
#[test]
fn the_overflow_menu_shows_checked_and_disabled_items() {
    use std::sync::{Arc, Mutex};
    let _serial = serial();
    // Secondary commands: always in the overflow.
    let mut driver = start(
        App::new().window(
            Window::new("Menu", || Text::new("x").into())
                .size(400.0, 200.0)
                .toolbar(|| {
                    let secondary = |title: &str| {
                        ToolbarItem::button(title).placement(ToolbarPlacement::Secondary)
                    };
                    Toolbar::new()
                        .item(secondary("Bold").checked(signal(true)))
                        .item(secondary("Delete").enabled(signal(false)))
                        .item(secondary("More"))
                }),
        ),
    );
    let (bold, delete) = (item(&driver, "Bold"), item(&driver, "Delete"));
    assert!(
        bold.in_overflow && delete.in_overflow,
        "{bold:?} {delete:?}"
    );
    let rows = Arc::new(Mutex::new(Vec::new()));
    let seen = rows.clone();
    let probe = super::tests::UiProbe::new(&driver);
    super::driver_menus::before_next_menu_answer(move || {
        let drawn = probe
            .ask(|s| super::drawn_menu::rows(s))
            .unwrap_or_default();
        let rows = if drawn.is_empty() {
            open_menu_rows()
        } else {
            drawn
        };
        seen.lock().unwrap().extend(rows);
    });
    driver.respond_to_next_toolbar_overflow(None);
    driver
        .click_slot(W, crate::command_bar_logic::Slot::Overflow)
        .unwrap();
    driver.pump(SETTLE * 4);
    let rows = rows.lock().unwrap().clone();
    let row = |t: &str| {
        rows.iter()
            .find(|r| r.0 == t)
            .unwrap_or_else(|| panic!("no row {t:?} in {rows:?}"))
            .clone()
    };
    assert_eq!(row("Bold"), ("Bold".to_string(), true, false), "checked");
    assert_eq!(
        row("Delete"),
        ("Delete".to_string(), false, true),
        "disabled"
    );
    assert_eq!(row("More"), ("More".to_string(), false, false), "neither");
}

/// The rows of the native popup menu on screen: title, checked, greyed.
fn open_menu_rows() -> Vec<(String, bool, bool)> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenuItemCount, GetMenuState, GetMenuStringW, HMENU, MF_BYPOSITION, MF_CHECKED,
        MF_GRAYED, MF_SEPARATOR, MN_GETHMENU,
    };
    let Some(popup) = super::driver_menus::popup_menus().first().copied() else {
        return Vec::new();
    };
    // SAFETY: queries on a live menu of this process (the menu loop
    // answers MN_GETHMENU); the buffer is valid for writes.
    unsafe {
        let menu = HMENU(
            windows::Win32::UI::WindowsAndMessaging::SendMessageW(popup, MN_GETHMENU, None, None).0
                as *mut _,
        );
        let mut rows = Vec::new();
        for i in 0..GetMenuItemCount(Some(menu)).max(0) as u32 {
            let state = GetMenuState(menu, i, MF_BYPOSITION);
            if state & MF_SEPARATOR.0 != 0 {
                continue;
            }
            let mut buf = [0u16; 256];
            let len = GetMenuStringW(menu, i, Some(&mut buf), MF_BYPOSITION).max(0) as usize;
            rows.push((
                String::from_utf16_lossy(&buf[..len]),
                state & MF_CHECKED.0 != 0,
                state & MF_GRAYED.0 != 0,
            ));
        }
        rows
    }
}

/// Automation picks an overflow row by its item, not its title: of two
/// "Open" commands, the second runs.
#[test]
fn automation_chooses_overflow_items_by_id_not_title() {
    let _serial = serial();
    let log = Log::default();
    let (a, b) = (log.clone(), log.clone());
    let mut driver = start(
        App::new().window(
            Window::new("Twins", || Text::new("x").into())
                .size(400.0, 200.0)
                .toolbar(move || {
                    let (a, b) = (a.clone(), b.clone());
                    Toolbar::new()
                        .item(
                            ToolbarItem::button("Open")
                                .placement(ToolbarPlacement::Secondary)
                                .on_action(move || a.borrow_mut().push("first".into())),
                        )
                        .item(
                            ToolbarItem::button("Open")
                                .placement(ToolbarPlacement::Secondary)
                                .on_action(move || b.borrow_mut().push("second".into())),
                        )
                }),
        ),
    );
    let second = items(&driver)[1].id;
    driver.click_toolbar_item(W, second).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["second"]);
}

/// An open overflow menu is a snapshot (#84): the item chosen is the one
/// the menu showed, reported by the backend even after the app replaced
/// the toolbar while the menu was open.
#[test]
fn the_overflow_reports_the_item_it_showed_after_the_toolbar_is_replaced() {
    let _serial = serial();
    let (generation, log) = (signal(0u32), Log::default());
    let l = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Snap", || Text::new("x").into())
                .size(400.0, 200.0)
                .toolbar(move || {
                    let n = generation.get();
                    let l = l.clone();
                    Toolbar::new().item(
                        ToolbarItem::button(format!("Run {n}"))
                            .placement(ToolbarPlacement::Secondary)
                            .on_action(move || l.borrow_mut().push(format!("run {n}"))),
                    )
                }),
        ),
    );
    let shown = items(&driver)[0].id;
    let (set, probe) = (
        driver.core().handle().setter(&generation),
        super::tests::UiProbe::new(&driver),
    );
    super::driver_menus::before_next_menu_answer(move || {
        set.set(1);
        // Answered once the new toolbar is in.
        probe.ask(|_| ());
    });
    driver.take_events();
    driver.respond_to_next_toolbar_overflow(Some(shown));
    driver
        .click_slot(W, crate::command_bar_logic::Slot::Overflow)
        .unwrap();
    driver.pump(SETTLE * 4);
    assert_ne!(items(&driver)[0].id, shown, "the toolbar was replaced");
    // The core hears the menu open, the choice, then the closing.
    let events: Vec<Event> = driver
        .take_events()
        .into_iter()
        .filter(|e| {
            matches!(
                e,
                Event::ToolbarAction { .. } | Event::ToolbarOverflowShown { .. }
            )
        })
        .collect();
    assert_eq!(
        events,
        [
            Event::ToolbarOverflowShown {
                window: W,
                open: true
            },
            Event::ToolbarAction {
                window: W,
                item: shown
            },
            Event::ToolbarOverflowShown {
                window: W,
                open: false
            },
        ],
        "the item the menu showed, inside its opening and closing"
    );
}

/// The core's side of the snapshot: the handler of the item the menu
/// showed runs, though the app disabled the item while the menu was open.
#[test]
fn an_overflow_item_disabled_while_its_menu_is_open_still_runs() {
    let _serial = serial();
    let (on, log) = (signal(true), Log::default());
    let l = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Snap", || Text::new("x").into())
                .size(400.0, 200.0)
                .toolbar(move || {
                    let l = l.clone();
                    Toolbar::new().item(
                        ToolbarItem::button("Run")
                            .placement(ToolbarPlacement::Secondary)
                            .enabled(on)
                            .on_action(move || l.borrow_mut().push("run".into())),
                    )
                }),
        ),
    );
    let run = items(&driver)[0].id;
    let (set, probe) = (
        driver.core().handle().setter(&on),
        super::tests::UiProbe::new(&driver),
    );
    super::driver_menus::before_next_menu_answer(move || {
        set.set(false);
        probe.ask(|_| ());
    });
    driver.respond_to_next_toolbar_overflow(Some(run));
    driver
        .click_slot(W, crate::command_bar_logic::Slot::Overflow)
        .unwrap();
    driver.pump(SETTLE * 4);
    assert_eq!(*log.borrow(), ["run"]);
}

/// The core's side of the snapshot: the handler of the item the menu
/// showed runs, though the app replaced the toolbar while it was open, 40
/// times, and it reads state its toolbar's builder made (kept until the
/// menu closes: `ToolbarOverflowShown`).
#[test]
fn an_overflow_item_replaced_while_its_menu_is_open_still_runs() {
    let _serial = serial();
    let (generation, log) = (signal(0u32), Log::default());
    let l = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Snap", || Text::new("x").into())
                .size(400.0, 200.0)
                .toolbar(move || {
                    let n = generation.get();
                    let mine = signal(n * 10);
                    let l = l.clone();
                    Toolbar::new().item(
                        ToolbarItem::button("Run")
                            .placement(ToolbarPlacement::Secondary)
                            .on_action(move || {
                                l.borrow_mut().push(format!("run {n} {}", mine.get()))
                            }),
                    )
                }),
        ),
    );
    let shown = items(&driver)[0].id;
    let (set, probe) = (
        driver.core().handle().setter(&generation),
        super::tests::UiProbe::new(&driver),
    );
    super::driver_menus::before_next_menu_answer(move || {
        for n in 1..=40 {
            set.set(n);
            probe.ask(|_| ());
        }
    });
    driver.respond_to_next_toolbar_overflow(Some(shown));
    driver
        .click_slot(W, crate::command_bar_logic::Slot::Overflow)
        .unwrap();
    driver.pump(SETTLE * 4);
    assert_eq!(*log.borrow(), ["run 0 0"]);
}

/// Icon-only commands, "…" and a collapsed search show their names as
/// tooltips; an item's own tooltip wins; a labelled command without one
/// has none.
#[test]
fn icon_only_commands_and_overflow_have_tooltips() {
    let _serial = serial();
    let driver = start(
        App::new().window(
            Window::new("Tips", || Text::new("x").into())
                // Too narrow for the search field: it collapses.
                .size(360.0, 200.0)
                .toolbar(|| {
                    Toolbar::new()
                        .item(
                            ToolbarItem::button("Back")
                                .icon(Icon::Add)
                                .placement(ToolbarPlacement::Navigation),
                        )
                        .item(
                            ToolbarItem::button("Add")
                                .icon(Icon::Add)
                                .tooltip("Add an item"),
                        )
                        .item(ToolbarItem::button("Share"))
                        .item(ToolbarItem::button("More").placement(ToolbarPlacement::Secondary))
                        .item(ToolbarItem::search("Find"))
                }),
        ),
    );
    let id = |t: &str| item(&driver, t).id;
    assert_eq!(
        driver.toolbar_tooltip(W, Some(id("Back"))).as_deref(),
        Some("Back"),
        "an icon-only command's tooltip is its name"
    );
    assert_eq!(
        driver.toolbar_tooltip(W, Some(id("Add"))).as_deref(),
        Some("Add an item")
    );
    assert_eq!(driver.toolbar_tooltip(W, Some(id("Share"))), None);
    assert_eq!(driver.toolbar_tooltip(W, None).as_deref(), Some("See more"));
    let find = search_id(&driver);
    assert!(
        items(&driver)
            .iter()
            .find(|i| i.id == find)
            .and_then(|i| i.rect)
            .is_some_and(|r| r.2 <= 40.0),
        "the search is collapsed to its button"
    );
    assert_eq!(
        driver.toolbar_tooltip(W, Some(find)).as_deref(),
        Some("Find")
    );
}

/// UI Automation, as a screen reader reads it: the bar is a ToolBar whose
/// children are its commands, with their states.
#[test]
fn ui_automation_sees_a_toolbar_with_its_items_and_their_states() {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, ExpandCollapseState_Collapsed, IUIAutomation,
        IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern, IUIAutomationTogglePattern,
        ToggleState_On, UIA_ButtonControlTypeId, UIA_EditControlTypeId,
        UIA_ExpandCollapsePatternId, UIA_InvokePatternId, UIA_SeparatorControlTypeId,
        UIA_TogglePatternId, UIA_ToolBarControlTypeId,
    };
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(bar_app(log.clone(), signal(false), signal(true), 640.0));
    driver.a11y_tree().expect("UI Automation dump");
    let bar = driver.toolbar_hwnd(W).unwrap();
    // SAFETY: COM on this thread (the driver initialized it); calls on
    // live objects.
    let (kinds, names, enabled, toggled, collapsed, after) = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let root = automation.ElementFromHandle(bar).unwrap();
        assert_eq!(root.CurrentControlType().unwrap(), UIA_ToolBarControlTypeId);
        let walker = automation.RawViewWalker().unwrap();
        let mut kinds = Vec::new();
        let mut names = Vec::new();
        let mut enabled = Vec::new();
        let mut toggled = None;
        let mut collapsed = None;
        let mut child = walker.GetFirstChildElement(&root).ok();
        while let Some(e) = child {
            let name = e.CurrentName().unwrap().to_string();
            kinds.push(e.CurrentControlType().unwrap());
            enabled.push(e.CurrentIsEnabled().unwrap().as_bool());
            if name == "Bold" {
                let t: IUIAutomationTogglePattern =
                    e.GetCurrentPatternAs(UIA_TogglePatternId).unwrap();
                toggled = Some(t.CurrentToggleState().unwrap() == ToggleState_On);
            }
            if name == "See more" {
                let x: IUIAutomationExpandCollapsePattern =
                    e.GetCurrentPatternAs(UIA_ExpandCollapsePatternId).unwrap();
                collapsed =
                    Some(x.CurrentExpandCollapseState().unwrap() == ExpandCollapseState_Collapsed);
            }
            if name == "Add" {
                let i: IUIAutomationInvokePattern =
                    e.GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
                i.Invoke().unwrap();
            }
            names.push(name);
            child = walker.GetNextSiblingElement(&e).ok();
        }
        // The open search field comes right after the toolbar.
        let after = walker.GetNextSiblingElement(&root).ok().map(|e| {
            (
                e.CurrentName().unwrap().to_string(),
                e.CurrentControlType().unwrap(),
            )
        });
        (kinds, names, enabled, toggled, collapsed, after)
    };
    assert_eq!(
        names,
        ["Add", "Delete", "Share", "", "Bold", "See more"],
        "the commands in bar order"
    );
    assert_eq!(kinds[0], UIA_ButtonControlTypeId);
    assert_eq!(kinds[3], UIA_SeparatorControlTypeId);
    assert_eq!(&enabled[..2], [true, false], "Delete is disabled");
    assert_eq!(toggled, Some(true), "Bold is a toggle, on");
    assert_eq!(
        collapsed,
        Some(true),
        "\"…\" is an expandable button, collapsed"
    );
    assert_eq!(
        after,
        Some(("Search".to_string(), UIA_EditControlTypeId)),
        "the search field follows the toolbar"
    );
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["add"], "Invoke runs the command");
}

/// UI Automation hears each change, and only what changed: enabling,
/// checking (no IsEnabled with it), "…" expanding and collapsing, and the
/// keyboard moving off an item the app disabled.
#[test]
fn ui_automation_hears_state_expand_and_focus_changes() {
    use super::command_bar_uia::take_raised;
    let _serial = serial();
    let (can_delete, bold) = (signal(false), signal(false));
    let mut driver = start(bar_app(Log::default(), can_delete, bold, 640.0));
    let h = driver.core().handle();
    let of_kind = |raised: &[(String, &'static str)], what: &str| -> Vec<String> {
        raised
            .iter()
            .filter(|r| r.1 == what)
            .map(|r| r.0.clone())
            .collect()
    };
    take_raised();
    h.setter(&can_delete).set(true);
    driver.pump(SETTLE);
    assert_eq!(take_raised(), [("Delete".to_string(), "IsEnabled")]);
    h.setter(&bold).set(true);
    driver.pump(SETTLE);
    assert_eq!(
        take_raised(),
        [("Bold".to_string(), "ToggleState")],
        "a checked-only change raises no IsEnabled"
    );
    // "…" opens and closes.
    driver.respond_to_next_toolbar_overflow(None);
    driver
        .click_slot(W, crate::command_bar_logic::Slot::Overflow)
        .unwrap();
    driver.pump(SETTLE * 4);
    assert_eq!(
        of_kind(&take_raised(), "ExpandCollapseState"),
        ["See more", "See more"]
    );
    // The keyboard on Delete; the app disables it: the focus moves on to
    // Share, and says so.
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.key_press(W, Key::F(6), Modifiers::NONE).unwrap();
    driver
        .key_press(W, Key::ArrowRight, Modifiers::NONE)
        .unwrap();
    assert_eq!(
        driver.toolbar_focus(W),
        Some(ToolbarFocus::Item(item(&driver, "Delete").id))
    );
    assert_eq!(of_kind(&take_raised(), "Focus"), ["Add", "Delete"]);
    h.setter(&can_delete).set(false);
    driver.pump(SETTLE);
    assert_eq!(
        driver.toolbar_focus(W),
        Some(ToolbarFocus::Item(item(&driver, "Share").id))
    );
    let raised = take_raised();
    assert_eq!(of_kind(&raised, "IsEnabled"), ["Delete"]);
    assert_eq!(of_kind(&raised, "Focus"), ["Share"], "{raised:?}");
}

/// UI Automation's SetFocus: a disabled item and a separator refuse it;
/// an item takes it, and moving it within a focused bar is drawn and
/// announced.
#[test]
fn ui_automation_focus_refuses_what_the_keyboard_cannot_reach() {
    use super::command_bar_uia::take_raised;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationElement};
    let _serial = serial();
    let mut driver = start(bar_app(Log::default(), signal(false), signal(false), 640.0));
    driver.a11y_tree().expect("UI Automation dump");
    let bar = driver.toolbar_hwnd(W).unwrap();
    // SAFETY: COM on this thread (the driver initialized it).
    let children: Vec<IUIAutomationElement> = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let root = automation.ElementFromHandle(bar).unwrap();
        let walker = automation.RawViewWalker().unwrap();
        let mut out = Vec::new();
        let mut child = walker.GetFirstChildElement(&root).ok();
        while let Some(e) = child {
            child = walker.GetNextSiblingElement(&e).ok();
            out.push(e);
        }
        out
    };
    // Add, Delete (disabled), Share, separator, Bold, See more.
    assert_eq!(children.len(), 6);
    // SAFETY: calls on live elements.
    unsafe {
        assert!(children[1].SetFocus().is_err(), "disabled Delete");
        assert!(children[3].SetFocus().is_err(), "the separator");
    }
    driver.pump(SETTLE);
    // UI Automation focuses the bar's window itself; the bar's own focus
    // is never on what refused it.
    let delete = item(&driver, "Delete").id;
    assert_ne!(driver.toolbar_focus(W), Some(ToolbarFocus::Item(delete)));
    {
        let st = driver.session().shared.shell_state();
        let bar = st.windows[&W.0].bar.as_ref().unwrap();
        assert!(
            bar.focus
                .is_none_or(|f| crate::command_bar_logic::focusable(f, &bar.items)),
            "{:?}",
            bar.focus
        );
    }
    // SAFETY: as above.
    unsafe { children[2].SetFocus() }.expect("Share takes the focus");
    driver.pump(SETTLE);
    assert_eq!(
        driver.toolbar_focus(W),
        Some(ToolbarFocus::Item(item(&driver, "Share").id))
    );
    take_raised();
    // SAFETY: as above.
    unsafe { children[4].SetFocus() }.expect("Bold takes the focus");
    driver.pump(SETTLE);
    assert_eq!(
        driver.toolbar_focus(W),
        Some(ToolbarFocus::Item(item(&driver, "Bold").id))
    );
    assert_eq!(take_raised(), [("Bold".to_string(), "Focus")]);
}

/// A placed window with a toolbar is placed at its final size: the bar
/// adds its height below the title bar before the window is shown, and a
/// centred window stays centred and one placed against the bottom of the
/// work area stays inside it, the bar's height included.
#[test]
fn a_placed_window_is_placed_with_its_command_bar() {
    use super::tests_window_controls::{primary_work_area, visible_frame};
    let _guard = serial();
    let open = |placement: WindowPlacement| {
        let app = App::new().window(
            Window::new("Placed", || Text::new("content").into())
                .size(400.0, 300.0)
                .placement(placement)
                .toolbar(|| Toolbar::new().item(ToolbarItem::button("Add").icon(Icon::Add))),
        );
        let mut driver = start(app);
        driver.pump(SETTLE);
        let hwnd = driver.window_hwnd(W).unwrap();
        // The window grew by the bar: its client area is the content and
        // the bar.
        let scale = driver.window_scale(W);
        let mut client = RECT::default();
        // SAFETY: plain query on a live window.
        unsafe { GetClientRect(hwnd, &mut client) }.unwrap();
        let bar = (driver.content_top(W) * scale).round() as i32;
        assert!(bar > 0, "the window has a command bar");
        assert!(
            (client.bottom - (300.0 * scale).round() as i32 - bar).abs() <= 1,
            "content 300 below a {bar} px bar: {client:?}"
        );
        (driver, visible_frame(hwnd))
    };
    let work = primary_work_area();

    let (driver, frame) = open(WindowPlacement::Centered);
    let centre = |a: i32, b: i32| (a + b) / 2;
    assert!(
        (centre(frame.left, frame.right) - centre(work.left, work.right)).abs() <= 2
            && (centre(frame.top, frame.bottom) - centre(work.top, work.bottom)).abs() <= 2,
        "centred with its bar: {frame:?} in {work:?}"
    );
    drop(driver);

    let (driver, frame) = open(WindowPlacement::At { x: 40.0, y: 1e4 });
    assert_eq!(
        frame.bottom, work.bottom,
        "against the bottom with its bar: {frame:?} in {work:?}"
    );
    assert!(frame.top >= work.top, "{frame:?} in {work:?}");
    drop(driver);
}

super::tests::with_native_menus_too! {
    items_that_do_not_fit_move_to_the_overflow_menu_and_run_from_it,
    focus_comes_back_to_the_overflow_button_after_its_menu_closes,
    the_overflow_menu_shows_checked_and_disabled_items,
    automation_chooses_overflow_items_by_id_not_title,
    the_overflow_reports_the_item_it_showed_after_the_toolbar_is_replaced,
    an_overflow_item_disabled_while_its_menu_is_open_still_runs,
    an_overflow_item_replaced_while_its_menu_is_open_still_runs,
}
