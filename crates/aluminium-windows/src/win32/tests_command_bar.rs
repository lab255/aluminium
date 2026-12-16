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

type Log = Rc<RefCell<Vec<String>>>;

const W: WindowId = WindowId(1);

/// A window with a toolbar: Add, Delete (enabled by `can_delete`), Share
/// (no icon: a label), a separator, Bold (checked by `bold`), More
/// (secondary: always in "…"), and a search field.
fn bar_app(log: Log, can_delete: Signal<bool>, bold: Signal<bool>, width: f32) -> App {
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

fn items(driver: &Win32TestDriver) -> Vec<ToolbarItemReadback> {
    driver.toolbar_items(W)
}

fn item(driver: &Win32TestDriver, title: &str) -> ToolbarItemReadback {
    items(driver)
        .into_iter()
        .find(|i| i.title == title)
        .unwrap_or_else(|| panic!("no toolbar item {title:?}"))
}

fn search_id(driver: &Win32TestDriver) -> ToolbarItemId {
    items(driver)
        .into_iter()
        .find(|i| i.search)
        .map(|i| i.id)
        .expect("a search item")
}

fn actions(driver: &mut Win32TestDriver) -> Vec<ToolbarItemId> {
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
    if !super::appearance::high_contrast() {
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
    assert_eq!(driver.toolbar_search_text(W).as_deref(), Some("abc"));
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
    assert_eq!(driver.toolbar_search_text(W).as_deref(), Some("hello"));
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
    let search = items(&driver)[0].id;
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
    driver.respond_to_next_toolbar_overflow(Some("More"));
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

#[test]
fn removing_the_toolbar_takes_the_bar_away_and_the_content_keeps_its_size() {
    let _serial = serial();
    let shown = signal(true);
    let mut driver = start(
        App::new().window(
            Window::new("Toggle", || Column::new().child(Text::new("x")).into())
                .size(400.0, 200.0)
                .toolbar(move || {
                    if shown.get() {
                        Toolbar::new().item(ToolbarItem::button("Go").icon(Icon::Add))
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
    driver.core().handle().setter(&shown).set(false);
    driver.pump(SETTLE);
    if driver.toolbar_hwnd(W).is_none() {
        assert_eq!(client(&driver), (200.0 * scale).round() as i32);
        assert_eq!(driver.content_top(W), 0.0);
    } else {
        // An empty toolbar still has its (empty) bar.
        assert!(items(&driver).is_empty());
    }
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
