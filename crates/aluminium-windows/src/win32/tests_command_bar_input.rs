//! Native tests for the command bar's input (`command_bar.rs`, phase 5b-6,
//! review round 1): the search fields take clicks and show their
//! placeholders, a modal surface keeps the bar from every kind of input,
//! a press dragged off a command does nothing, the keyboard follows the
//! app's changes, search fields follow their items, and an input method's
//! composition owns its keys. Input goes through the message queue as a
//! user's does.

use std::cell::RefCell;
use std::rc::Rc;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Icon, Key, Modifiers, Mutation, NativeToolbar, NativeToolbarItem, ToolbarItemId,
    ToolbarItemKind, ToolbarPlacement, WidgetKind, WindowId,
};
use aluminium_core::runtime::FocusHandle;
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
use aluminium_core::MenuPresentation;

use super::content::Half;
use super::driver::Win32TestDriver;
use super::driver_toolbar::ToolbarFocus;
use super::tests::{nth, serial, start, SETTLE};
use super::tests_command_bar::{actions, bar_app, item, items, search_id, Log, W};
use super::tests_drawn_menus::{key_event, mouse_event, until};
use crate::command_bar_logic::Slot;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Input::Ime::GCS_RESULTSTR;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetFocus, SetActiveWindow, SetFocus, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    VK_Q,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongW, GetWindowRect, IsWindowVisible, SendMessageW, SetCursorPos, SetWindowPos,
    ShowWindow, WindowFromPoint, GWL_STYLE, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SW_HIDE, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_SETTEXT, WS_TABSTOP,
};

/// Search item `item`'s `EDIT`.
fn field_hwnd(
    driver: &Win32TestDriver,
    item: aluminium_core::protocol::ToolbarItemId,
) -> windows::Win32::Foundation::HWND {
    let st = driver.session().shared.shell_state();
    st.windows[&W.0]
        .bar
        .as_ref()
        .and_then(|b| b.field(item))
        .map(|f| f.edit)
        .expect("a search field")
}

/// The search the user opened over the bar.
fn covering(driver: &Win32TestDriver) -> Option<ToolbarItemId> {
    let st = driver.session().shared.shell_state();
    st.windows[&W.0].bar.as_ref().unwrap().expanded
}

/// The slot item `item` is shown in.
fn slot_of(driver: &Win32TestDriver, item: aluminium_core::protocol::ToolbarItemId) -> Slot {
    let st = driver.session().shared.shell_state();
    let bar = st.windows[&W.0].bar.as_ref().unwrap();
    bar.layout.slot_of(bar.index_of(item).unwrap()).unwrap()
}

/// Review round 1, major 1: the search field is above the bar where it
/// shows (the bar's region has a hole for it). A real click at its centre
/// focuses it, and its placeholder is painted.
#[test]
fn the_search_field_takes_clicks_and_shows_its_placeholder() {
    let _serial = serial();
    let mut driver = start(bar_app(Log::default(), signal(false), signal(false), 640.0));
    let search = search_id(&driver);
    let edit = field_hwnd(&driver, search);
    // The placeholder's glyphs, across the middle of the empty field.
    let scale = driver.window_scale(W);
    let r = items(&driver)
        .into_iter()
        .find(|i| i.id == search)
        .and_then(|i| i.rect)
        .unwrap();
    let capture = driver.capture(W).expect("capture");
    let y = ((r.1 + r.3 / 2.0) * scale).round() as u32;
    let pixel = |x: f32| {
        let i = ((y * capture.width + (x * scale).round() as u32) * 4) as usize;
        [capture.rgba[i], capture.rgba[i + 1], capture.rgba[i + 2]]
    };
    let fill = pixel(r.0 + 4.0);
    let mut x = r.0 + 12.0;
    let mut ink = 0;
    while x < r.0 + r.2 - 34.0 {
        let p = pixel(x);
        if (0..3).any(|c| (p[c] as i32 - fill[c] as i32).abs() > 40) {
            ink += 1;
        }
        x += 1.0 / scale;
    }
    assert!(
        ink >= 3,
        "the placeholder is painted ({ink} pixels differ from the fill {fill:?})"
    );
    // A real click at the field's centre focuses it.
    driver
        .focus_search(W, search)
        .expect("a click focuses the field");
    assert_eq!(
        driver.toolbar_focus(W),
        Some(ToolbarFocus::SearchField(search))
    );
    let centre = super::command_bar::slot_screen_centre(
        &driver.session().shared,
        W,
        slot_of(&driver, search),
    )
    .unwrap();
    // SAFETY: plain hit test.
    assert_eq!(
        unsafe { WindowFromPoint(centre) },
        edit,
        "on top where it shows"
    );
}

/// A window whose content opens a modal dialog with a field and a Close
/// button; its toolbar has Add and a search field.
fn modal_app(log: Log) -> App {
    let l = log.clone();
    App::new().window(
        Window::new("Modal", move || {
            Column::new()
                .padding(12.0)
                .child(TextInput::new().a11y_label("Name"))
                .child(Button::new("Open dialog").on_click(|| {
                    let handle: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
                    let slot = handle.clone();
                    let shown = show_modal_overlay(OverlayPlacement::Center, move || {
                        let s = slot.clone();
                        Column::new()
                            .padding(16.0)
                            .child(TextInput::new().a11y_label("Dialog field"))
                            .child(Button::new("Close").on_click(move || {
                                if let Some(d) = s.borrow().as_ref() {
                                    d.close();
                                }
                            }))
                            .into()
                    });
                    *handle.borrow_mut() = Some(shown);
                }))
                .into()
        })
        .size(560.0, 320.0)
        .toolbar(move || {
            let l = l.clone();
            Toolbar::new()
                .item(
                    ToolbarItem::button("Add")
                        .icon(Icon::Add)
                        .on_action(move || l.borrow_mut().push("add".into())),
                )
                .item(ToolbarItem::search("Search"))
        }),
    )
}

/// Review round 1, major 2: behind an in-window modal surface the bar is
/// as the content there. Keys in it go nowhere and F6 does not reach it;
/// clicks on its commands and its search field do nothing; UI Automation
/// can neither invoke nor focus its commands. Once the modal closes, it
/// works again.
#[test]
fn behind_a_modal_the_bar_takes_no_keys_clicks_or_automation() {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationInvokePattern, UIA_InvokePatternId,
    };
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(modal_app(log.clone()));
    let (add, search) = (item(&driver, "Add").id, search_id(&driver));
    // The keyboard in the bar, on Add; then the dialog opens.
    let name = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(name, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.key_press(W, Key::F(6), Modifiers::NONE).unwrap();
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Item(add)));
    let open = nth(&driver, WidgetKind::Button, 0);
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    driver.take_events();
    // Keys on the bar behind it go nowhere.
    for key in [Key::Space, Key::Enter, Key::ArrowRight] {
        driver.key_press(W, key, Modifiers::NONE).unwrap();
    }
    driver.pump(SETTLE);
    assert!(log.borrow().is_empty(), "keys: {:?}", log.borrow());
    // From the dialog's field, F6 does not go to the bar, and Space types.
    let field = nth(&driver, WidgetKind::TextInput, 1);
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.key_press(W, Key::F(6), Modifiers::NONE).unwrap();
    assert_eq!(driver.toolbar_focus(W), None, "F6 stays in the dialog");
    driver.key_press(W, Key::Space, Modifiers::NONE).unwrap();
    driver.pump(SETTLE);
    assert!(log.borrow().is_empty());
    // Clicks.
    driver.click_toolbar_item(W, add).unwrap();
    let slot = slot_of(&driver, search);
    driver.click_slot(W, slot).expect("the click is delivered");
    driver.pump(SETTLE);
    assert!(log.borrow().is_empty(), "clicks: {:?}", log.borrow());
    assert_eq!(
        driver.toolbar_focus(W),
        None,
        "the search field takes no click"
    );
    assert!(actions(&mut driver).is_empty());
    // UI Automation.
    let bar = driver.toolbar_hwnd(W).unwrap();
    // SAFETY: COM on this thread (the driver initialized it); calls on
    // live objects.
    let (invoked, focused) = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let root = automation.ElementFromHandle(bar).unwrap();
        let first = automation
            .RawViewWalker()
            .unwrap()
            .GetFirstChildElement(&root)
            .unwrap();
        assert_eq!(first.CurrentName().unwrap().to_string(), "Add");
        let invoke: IUIAutomationInvokePattern =
            first.GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
        (invoke.Invoke(), first.SetFocus())
    };
    driver.pump(SETTLE);
    assert!(
        invoked.is_err() && focused.is_err(),
        "{invoked:?} {focused:?}"
    );
    assert!(log.borrow().is_empty(), "automation: {:?}", log.borrow());
    assert_eq!(driver.toolbar_focus(W), None);
    // The dialog closes: the bar works again.
    let close = nth(&driver, WidgetKind::Button, 1);
    driver.perform(close, NativeAction::Click);
    driver.pump(SETTLE);
    driver.click_toolbar_item(W, add).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["add"]);
    assert!(driver.take_error().is_none());
}

/// A dialog may leave the bar's commands alive (`ModalToolbar::Active`): a
/// click and UI Automation run them. The keyboard stays in the dialog, so
/// the search field takes no click, and a second dialog that says nothing
/// covers the bar as any does.
#[test]
fn a_dialog_may_leave_the_commands_alive() {
    use aluminium_core::view::{ModalOverlay, ModalToolbar};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationInvokePattern, UIA_InvokePatternId,
    };
    let _serial = serial();
    let log = Log::default();
    let l = log.clone();
    let app = App::new().window(
        Window::new("Alive", || {
            let open = Button::new("Open dialog").on_click(|| {
                ModalOverlay::new(OverlayPlacement::Center, || {
                    let more = Button::new("Another").on_click(|| {
                        let handle: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
                        let slot = handle.clone();
                        let shown = show_modal_overlay(OverlayPlacement::Center, move || {
                            let slot = slot.clone();
                            let close = move || slot.borrow().as_ref().unwrap().close();
                            Button::new("Close").on_click(close).into()
                        });
                        *handle.borrow_mut() = Some(shown);
                    });
                    Column::new().padding(16.0).child(more).into()
                })
                .toolbar(ModalToolbar::Active)
                .show();
            });
            Column::new().padding(12.0).child(open).into()
        })
        .size(560.0, 320.0)
        .toolbar(move || {
            let l = l.clone();
            let add = ToolbarItem::button("Add").icon(Icon::Add);
            Toolbar::new()
                .item(add.on_action(move || l.borrow_mut().push("add".into())))
                .item(ToolbarItem::search("Search"))
        }),
    );
    let mut driver = start(app);
    let (add, search) = (item(&driver, "Add").id, search_id(&driver));
    let shared = driver.session().shared.clone();
    let dimmed = || {
        let st = shared.shell_state();
        let bar = st.windows[&W.0].bar.as_ref().expect("a command bar");
        (bar.dimmed, bar.fields_dimmed)
    };
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(dimmed(), (false, true));
    driver.click_toolbar_item(W, add).unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["add"], "a click");
    let slot = slot_of(&driver, search);
    driver.click_slot(W, slot).expect("the click is delivered");
    driver.key_press(W, Key::F(6), Modifiers::NONE).unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.toolbar_focus(W), None, "the keyboard stays");
    // SAFETY: an in-process UI Automation client, as an assistive app is one.
    let invoked = unsafe {
        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let bar = shared.shell_state().windows[&W.0]
            .bar
            .as_ref()
            .unwrap()
            .hwnd;
        let bar = uia.ElementFromHandle(bar).unwrap();
        let first = uia.ControlViewWalker().unwrap();
        let first = first.GetFirstChildElement(&bar).unwrap();
        let invoke: IUIAutomationInvokePattern =
            first.GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
        invoke.Invoke()
    };
    driver.pump(SETTLE);
    assert!(invoked.is_ok(), "{invoked:?}");
    assert_eq!(*log.borrow(), ["add"; 2], "automation");
    driver.perform(nth(&driver, WidgetKind::Button, 1), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(dimmed(), (true, true));
    driver.click_toolbar_item(W, add).unwrap();
    driver.pump(SETTLE);
    assert_eq!(log.borrow().len(), 2, "under a second dialog");
    // Its own button closes it. (`close` called from here would reach the
    // window only with the next event: no handler runs, so nothing flushes.)
    driver.perform(nth(&driver, WidgetKind::Button, 2), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(dimmed(), (false, true));
    driver.click_toolbar_item(W, add).unwrap();
    driver.pump(SETTLE);
    assert_eq!(log.borrow().len(), 3, "the second dialog is gone");
    assert!(driver.take_error().is_none());
}

/// Review round 1, major 5: a press dragged off its command (below the
/// bar) and released there does nothing; dragged back on, it runs.
#[test]
fn a_press_dragged_off_a_command_does_nothing() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(bar_app(log.clone(), signal(false), signal(false), 640.0));
    let root = driver.window_hwnd(W).unwrap();
    let shared = driver.session().shared.clone();
    let centre = super::command_bar::slot_screen_centre(&shared, W, Slot::Item(0)).unwrap();
    let below = POINT {
        x: centre.x,
        y: centre.y + (60.0 * driver.window_scale(W)).round() as i32,
    };
    let at = |driver: &mut Win32TestDriver, p: POINT, msg: u32| {
        driver
            .mouse_at(root, p, msg, Modifiers::NONE)
            .expect("delivered");
    };
    driver.take_events();
    at(&mut driver, centre, WM_MOUSEMOVE);
    at(&mut driver, centre, WM_LBUTTONDOWN);
    at(&mut driver, below, WM_MOUSEMOVE);
    at(&mut driver, below, WM_LBUTTONUP);
    driver.pump(SETTLE);
    assert!(
        log.borrow().is_empty(),
        "released off Add: {:?}",
        log.borrow()
    );
    assert!(actions(&mut driver).is_empty());
    at(&mut driver, centre, WM_LBUTTONDOWN);
    at(&mut driver, below, WM_MOUSEMOVE);
    at(&mut driver, centre, WM_MOUSEMOVE);
    at(&mut driver, centre, WM_LBUTTONUP);
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["add"], "dragged back on, it runs");
}

/// Review round 1, major 6: the bar becomes a tab stop when the app
/// enables its only command.
#[test]
fn enabling_the_only_command_makes_the_bar_a_tab_stop() {
    let _serial = serial();
    let on = signal(false);
    let mut driver = start(
        App::new().window(
            Window::new("One", || {
                Column::new()
                    .child(TextInput::new().a11y_label("Name"))
                    .into()
            })
            .size(400.0, 200.0)
            .toolbar(move || {
                Toolbar::new().item(ToolbarItem::button("Go").icon(Icon::Add).enabled(on))
            }),
        ),
    );
    let bar = driver.toolbar_hwnd(W).unwrap();
    // SAFETY: plain query on a live window.
    let stop = || unsafe { GetWindowLongW(bar, GWL_STYLE) } as u32 & WS_TABSTOP.0 != 0;
    assert!(!stop(), "nothing to reach: not a tab stop");
    driver.core().handle().setter(&on).set(true);
    driver.pump(SETTLE);
    assert!(stop(), "enabled: a tab stop");
    // Shift+Tab from the content reaches it.
    let name = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(name, NativeAction::Focus);
    driver.pump(SETTLE);
    driver.key_press(W, Key::Tab, Modifiers::SHIFT).unwrap();
    assert_eq!(
        driver.toolbar_focus(W),
        Some(ToolbarFocus::Item(items(&driver)[0].id))
    );
}

/// Review round 1, major 6: a focused search field is the last to collapse
/// as the window narrows, the commands go first; where 96 points beside "…"
/// are too many it does, and the focus goes to its search button.
#[test]
fn a_focused_search_field_that_collapses_hands_the_focus_to_its_button() {
    let _serial = serial();
    let mut driver = start(bar_app(Log::default(), signal(false), signal(false), 640.0));
    let search = search_id(&driver);
    driver.focus_search(W, search).unwrap();
    driver.resize_window(W, 300.0, 260.0).unwrap();
    driver.pump(SETTLE);
    let slot = slot_of(&driver, search);
    let open = matches!(
        slot,
        Slot::Search {
            collapsed: false,
            ..
        }
    );
    assert!(open, "{slot:?}");
    let focus = driver.toolbar_focus(W);
    assert_eq!(focus, Some(ToolbarFocus::SearchField(search)));
    driver.resize_window(W, 150.0, 260.0).unwrap();
    driver.pump(SETTLE);
    assert!(
        matches!(
            slot_of(&driver, search),
            Slot::Search {
                collapsed: true,
                ..
            }
        ),
        "collapsed"
    );
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::Item(search)));
}

/// Review round 1, major 7: a replacement toolbar's search item gets its
/// own, empty field; the old one's query is gone with it.
#[test]
fn a_replaced_search_item_gets_a_new_empty_field() {
    let _serial = serial();
    let generation = signal(0u32);
    let mut driver = start(
        App::new().window(
            Window::new("Replace", || Text::new("x").into())
                .size(500.0, 200.0)
                .toolbar(move || {
                    let _ = generation.get();
                    Toolbar::new().item(ToolbarItem::search("Find"))
                }),
        ),
    );
    let old = search_id(&driver);
    driver.type_in_toolbar_search(W, old, "abc").unwrap();
    assert_eq!(driver.toolbar_search_text(W, old).as_deref(), Some("abc"));
    driver.core().handle().setter(&generation).set(1);
    driver.pump(SETTLE);
    let new = search_id(&driver);
    assert_ne!(new, old, "a new item");
    assert_eq!(driver.toolbar_search_text(W, new).as_deref(), Some(""));
    assert_eq!(driver.toolbar_search_text(W, old), None);
}

/// The app focuses a search item while another one the user opened covers
/// the bar: that one closes, with its text, and the field asked for shows
/// and has the keyboard, in the bar where it has room and over the bar where
/// it is a button. The same in an inactive window, once it is active again.
/// A disabled search item, and the id of a plain button behind the opened
/// search, change nothing.
#[test]
fn focusing_a_search_item_ends_the_opened_one_over_the_bar() {
    let _serial = serial();
    const NARROW: f32 = 250.0;
    const ROOMY: f32 = 700.0;
    let mut driver = start(
        App::new()
            .window(
                Window::new("Two", || Text::new("x").into())
                    .size(ROOMY, 200.0)
                    .toolbar(|| {
                        Toolbar::new()
                            .item(ToolbarItem::button("Add").icon(Icon::Add))
                            .item(ToolbarItem::search("Names"))
                            .item(ToolbarItem::search("Places"))
                    }),
            )
            .window(Window::new("Other", || Text::new("x").into()).size(300.0, 200.0)),
    );
    let ids: Vec<_> = items(&driver).iter().map(|i| i.id).collect();
    let (add, a, b) = (ids[0], ids[1], ids[2]);
    let focus = |driver: &mut Win32TestDriver, item| {
        let batch = vec![Mutation::FocusToolbarItem { window: W, item }];
        super::batch::apply_batch(&driver.session().shared.shell.shared, batch).expect("apply");
        driver.pump(SETTLE);
    };
    let activate = |driver: &mut Win32TestDriver, window| {
        let hwnd = driver.window_hwnd(window).expect("a window");
        // SAFETY: a live window of this thread.
        unsafe { SetActiveWindow(hwnd) }.unwrap();
        driver.pump(SETTLE);
    };
    let enable = |driver: &mut Win32TestDriver, item, enabled| {
        let batch = vec![Mutation::SetToolbarItemState {
            window: W,
            item,
            enabled,
            checked: None,
        }];
        super::batch::apply_batch(&driver.session().shared.shell.shared, batch).expect("apply");
        driver.pump(SETTLE);
    };
    // SAFETY: a plain query.
    let shows = |hwnd| unsafe { IsWindowVisible(hwnd) }.as_bool();
    for (inactive, width) in [
        (false, NARROW),
        (false, ROOMY),
        (true, NARROW),
        (true, ROOMY),
    ] {
        let what = format!("inactive: {inactive}, {width}");
        // The user opens Names from its button and types.
        let input = driver.window_hwnd(W).expect("a window");
        // SAFETY: a live window of this thread.
        unsafe { SetFocus(Some(input)) }.unwrap();
        driver.resize_window(W, NARROW, 200.0).unwrap();
        driver.type_in_toolbar_search(W, a, "ada").unwrap();
        assert_eq!(covering(&driver), Some(a), "{what}");
        driver.resize_window(W, width, 200.0).unwrap();
        assert_eq!(covering(&driver), Some(a), "{what}: it still covers");
        // Behind it, and disabled.
        enable(&mut driver, b, false);
        for other in [add, b] {
            if inactive {
                activate(&mut driver, WindowId(2));
            }
            focus(&mut driver, other);
            if inactive {
                activate(&mut driver, W);
            }
            assert_eq!(covering(&driver), Some(a), "{what}");
            let has = driver.toolbar_focus(W);
            assert_eq!(has, Some(ToolbarFocus::SearchField(a)), "{what}");
        }
        enable(&mut driver, b, true);

        if inactive {
            activate(&mut driver, WindowId(2));
        }
        focus(&mut driver, b);
        if inactive {
            assert_eq!(driver.toolbar_focus(W), None, "{what}: not activated");
            activate(&mut driver, W);
        }
        let has = driver.toolbar_focus(W);
        assert_eq!(has, Some(ToolbarFocus::SearchField(b)), "{what}");
        let roomy = width == ROOMY;
        assert_eq!(covering(&driver), (!roomy).then_some(b), "{what}");
        assert!(shows(field_hwnd(&driver, b)), "{what}");
        assert_eq!(shows(field_hwnd(&driver, a)), roomy, "{what}");
        let text = driver.toolbar_search_text(W, a);
        assert_eq!(text.as_deref(), Some("ada"), "{what}");
        // Close it, for the next round.
        driver.key_press(W, Key::Escape, Modifiers::NONE).unwrap();
        assert_eq!(covering(&driver), None, "{what}");
        assert!(driver.take_error().is_none(), "{what}");
    }
}

/// The search that covers the bar, with the keyboard in it, is disabled or
/// removed: the bar shows again, and the keyboard goes to the nearest place
/// that can have it, else to the window. The same in an inactive window,
/// once it is active again.
#[test]
fn an_opened_search_that_is_disabled_or_removed_gives_the_bar_back() {
    let _serial = serial();
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Change {
        State,
        Toolbar,
        Removed,
        NoToolbar,
    }
    let button = |id, title: &str| NativeToolbarItem::new(ToolbarItemId(id), title);
    let search = |id, prompt: &str| {
        let mut item = button(id, "");
        item.kind = ToolbarItemKind::Search {
            placeholder: prompt.into(),
        };
        item.placement = ToolbarPlacement::Search;
        item
    };
    let set = |driver: &mut Win32TestDriver, items: Option<Vec<NativeToolbarItem>>| {
        let toolbar = items.map(|items| {
            let mut toolbar = NativeToolbar::new(items);
            toolbar.overflow = MenuPresentation::Native;
            toolbar
        });
        let batch = vec![Mutation::SetToolbar { window: W, toolbar }];
        super::batch::apply_batch(&driver.session().shared.shell.shared, batch).expect("apply");
        driver.pump(SETTLE);
    };
    let activate = |driver: &mut Win32TestDriver, window| {
        let hwnd = driver.window_hwnd(window).expect("a window");
        // SAFETY: a live window of this thread.
        unsafe { SetActiveWindow(hwnd) }.unwrap();
        driver.pump(SETTLE);
    };
    let mut id = 900;
    for change in [
        Change::State,
        Change::Toolbar,
        Change::Removed,
        Change::NoToolbar,
    ] {
        for inactive in [false, true] {
            for usable in [true, false] {
                let what = format!("{change:?}, inactive: {inactive}, usable: {usable}");
                let x = |title| Window::new(title, || Text::new("x").into());
                let app = App::new()
                    .window(x("One").size(250.0, 200.0))
                    .window(x("Two").size(300.0, 200.0));
                let mut driver = start(app);
                let ids = [id, id + 1, id + 2].map(ToolbarItemId);
                id += 3;
                let mut items = vec![
                    button(ids[0].0, "Add"),
                    search(ids[1].0, "Names"),
                    search(ids[2].0, "Places"),
                ];
                items[0].enabled = usable;
                items[1].enabled = false;
                set(&mut driver, Some(items.clone()));
                driver.type_in_toolbar_search(W, ids[2], "ada").unwrap();
                assert_eq!(covering(&driver), Some(ids[2]), "{what}");
                if inactive {
                    activate(&mut driver, WindowId(2));
                }
                items[2].enabled = false;
                match change {
                    Change::State => {
                        let batch = vec![Mutation::SetToolbarItemState {
                            window: W,
                            item: ids[2],
                            enabled: false,
                            checked: None,
                        }];
                        let shared = &driver.session().shared;
                        super::batch::apply_batch(&shared.shell.shared, batch).expect("apply");
                        driver.pump(SETTLE);
                    }
                    Change::Toolbar => set(&mut driver, Some(items)),
                    Change::Removed => {
                        items.pop();
                        set(&mut driver, Some(items));
                    }
                    Change::NoToolbar => set(&mut driver, None),
                }
                if inactive {
                    activate(&mut driver, W);
                }
                // SAFETY: a plain query.
                let native = unsafe { GetFocus() };
                let root = driver.window_hwnd(W).expect("a window");
                if change == Change::NoToolbar {
                    assert_eq!(native, root, "{what}");
                } else {
                    assert_eq!(covering(&driver), None, "{what}");
                    let shown = slot_of(&driver, ids[0]);
                    assert_eq!(shown, Slot::Item(0), "{what}: the bar is back");
                    let has = driver.toolbar_focus(W);
                    let add = Some(ToolbarFocus::Item(ids[0]));
                    assert_eq!(has, add.filter(|_| usable), "{what}");
                    assert_eq!(native == root, !usable, "{what}");
                }
                assert!(driver.take_error().is_none(), "{what}");
            }
        }
    }
}

/// A control hidden while its window is inactive does not get the keyboard
/// back with the window: the user would type where nobody sees it.
#[test]
fn a_hidden_control_gets_no_focus_back_with_the_window() {
    let _serial = serial();
    let one = Window::new("One", || TextInput::new().a11y_label("Name").into());
    let two = Window::new("Two", || Text::new("x").into());
    let mut driver = start(
        App::new()
            .window(one.size(300.0, 200.0))
            .window(two.size(300.0, 200.0)),
    );
    let input = nth(&driver, WidgetKind::TextInput, 0);
    let edit = driver.hwnd(input).expect("an EDIT");
    // SAFETY: a plain query.
    let focused = || unsafe { GetFocus() } == edit;
    for hide in [false, true] {
        driver.perform(input, NativeAction::Focus);
        driver.pump(SETTLE);
        assert!(focused());
        for window in [WindowId(2), W] {
            let hwnd = driver.window_hwnd(window).expect("a window");
            // SAFETY: live windows of this thread.
            unsafe {
                SetActiveWindow(hwnd).unwrap();
                if hide {
                    let _ = ShowWindow(edit, SW_HIDE);
                }
            }
            driver.pump(SETTLE);
        }
        assert_eq!(focused(), !hide, "hidden: {hide}");
    }
}

/// Review round 1, major 7: two search items each have their own field:
/// typing, the app's writes and focus requests reach the right one, and
/// Tab goes from one to the next.
#[test]
fn each_search_item_has_its_own_field() {
    let _serial = serial();
    let (names, places) = (signal(String::new()), signal(String::new()));
    let handle = FocusHandle::new();
    let log = Log::default();
    let (la, lb) = (log.clone(), log.clone());
    let (h, button_handle) = (handle.clone(), handle.clone());
    let mut driver = start(
        App::new().window(
            Window::new("Two", move || {
                let h = button_handle.clone();
                Column::new()
                    .child(TextInput::new().a11y_label("Name"))
                    .child(Button::new("Find places").on_click(move || h.focus()))
                    .into()
            })
            .size(640.0, 200.0)
            .toolbar(move || {
                let (la, lb) = (la.clone(), lb.clone());
                Toolbar::new()
                    .item(
                        ToolbarItem::search("Names")
                            .text(names)
                            .on_change(move |t| la.borrow_mut().push(format!("names {t}"))),
                    )
                    .item(
                        ToolbarItem::search("Places")
                            .text(places)
                            .focus_handle(&h)
                            .on_change(move |t| lb.borrow_mut().push(format!("places {t}"))),
                    )
            }),
        ),
    );
    let ids: Vec<_> = items(&driver).iter().map(|i| i.id).collect();
    let (a, b) = (ids[0], ids[1]);
    assert_ne!(field_hwnd(&driver, a), field_hwnd(&driver, b));
    driver.type_in_toolbar_search(W, b, "x").unwrap();
    assert_eq!(*log.borrow(), ["places x"]);
    assert_eq!(driver.toolbar_search_text(W, a).as_deref(), Some(""));
    driver.core().handle().setter(&names).set("hello".into());
    driver.pump(SETTLE);
    assert_eq!(driver.toolbar_search_text(W, a).as_deref(), Some("hello"));
    assert_eq!(driver.toolbar_search_text(W, b).as_deref(), Some("x"));
    // The app focuses the second.
    let name = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(name, NativeAction::Focus);
    driver.pump(SETTLE);
    let find = nth(&driver, WidgetKind::Button, 0);
    driver.perform(find, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::SearchField(b)));
    // Tab order: the first field, then the second.
    driver.key_press(W, Key::Tab, Modifiers::SHIFT).unwrap();
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::SearchField(a)));
    driver.key_press(W, Key::Tab, Modifiers::NONE).unwrap();
    assert_eq!(driver.toolbar_focus(W), Some(ToolbarFocus::SearchField(b)));
    // Return submits the one that has the focus.
    driver.take_events();
    driver.key_press(W, Key::Enter, Modifiers::NONE).unwrap();
    assert_eq!(actions(&mut driver), [b]);
}

/// Review round 1, major 4: while the input method composes in a search
/// field, Return and Escape are its own (no submit, the opened field stays
/// open), nothing provisional is reported, and the app's write waits: a
/// cancelled composition shows it, a committed one reports the user's
/// text once.
#[test]
fn a_composition_in_the_search_field_owns_its_keys_and_holds_app_writes() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    let query = signal(String::new());
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Ime", || Text::new("x").into())
                .size(400.0, 200.0)
                .toolbar(move || {
                    let l = l.clone();
                    Toolbar::new()
                        // Narrow enough that the search collapses: once
                        // opened, Escape would close it.
                        .item(ToolbarItem::button("Alpha"))
                        .item(ToolbarItem::button("Bravo"))
                        .item(ToolbarItem::button("Charlie"))
                        .item(ToolbarItem::button("Delta"))
                        .item(
                            ToolbarItem::search("Find")
                                .text(query)
                                .on_change(move |t| l.borrow_mut().push(t)),
                        )
                }),
        ),
    );
    let search = search_id(&driver);
    // Open the collapsed field if the bar is too narrow for it.
    driver.focus_search(W, search).unwrap();
    let opened = {
        let st = driver.session().shared.shell_state();
        st.windows[&W.0].bar.as_ref().unwrap().expanded == Some(search)
    };
    assert!(opened, "the collapsed search opened over the bar");
    driver.take_events();
    driver.compose_in_toolbar_search(W, search, "ni").unwrap();
    assert!(log.borrow().is_empty(), "provisional text is not reported");
    driver.key_press(W, Key::Enter, Modifiers::NONE).unwrap();
    driver.key_press(W, Key::Escape, Modifiers::NONE).unwrap();
    driver.pump(SETTLE);
    assert!(
        actions(&mut driver).is_empty(),
        "Return is the input method's"
    );
    assert_eq!(
        driver.toolbar_focus(W),
        Some(ToolbarFocus::SearchField(search)),
        "Escape is the input method's"
    );
    // The app writes while composing: held.
    driver.core().handle().setter(&query).set("x".into());
    driver.pump(SETTLE);
    assert_eq!(driver.toolbar_search_text(W, search).as_deref(), Some("ni"));
    // Cancelled: the app's text shows, not reported back.
    driver.end_toolbar_composition(W, search, None, "").unwrap();
    assert_eq!(driver.toolbar_search_text(W, search).as_deref(), Some("x"));
    assert!(log.borrow().is_empty(), "{:?}", log.borrow());
    // Committed: the user's text, reported once.
    driver.compose_in_toolbar_search(W, search, "ka").unwrap();
    driver
        .end_toolbar_composition(W, search, Some("か"), "x")
        .unwrap();
    assert_eq!(driver.toolbar_search_text(W, search).as_deref(), Some("か"));
    assert_eq!(*log.borrow(), ["か"]);
    // Return submits again once the composition is over.
    driver.key_press(W, Key::Enter, Modifiers::NONE).unwrap();
    assert_eq!(actions(&mut driver), [search]);
}

/// The composition in a search field is over when the focus leaves it, though
/// the input method does not say so: the text is reported once, and what the
/// app writes afterwards does not wait.
#[test]
fn a_composition_in_the_search_field_is_over_with_the_focus() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    let query = signal(String::new());
    let log = Log::default();
    let l = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Ime", || Button::new("away").into())
                .size(640.0, 200.0)
                .toolbar(move || {
                    let l = l.clone();
                    Toolbar::new().item(
                        ToolbarItem::search("Find")
                            .text(query)
                            .on_change(move |t| l.borrow_mut().push(t)),
                    )
                }),
        ),
    );
    let search = search_id(&driver);
    driver.compose_in_toolbar_search(W, search, "ka").unwrap();
    assert!(log.borrow().is_empty(), "provisional text is not reported");
    let away = nth(&driver, WidgetKind::Button, 0);
    driver.perform(away, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(away));
    assert_eq!(*log.borrow(), ["ka"]);
    driver.core().handle().setter(&query).set("x".into());
    driver.pump(SETTLE);
    assert_eq!(driver.toolbar_search_text(W, search).as_deref(), Some("x"));
    assert_eq!(*log.borrow(), ["ka"]);
}

/// The modal check fails closed: re-entered while the backend has its
/// state borrowed (a message sent to the bar while the state changes),
/// the bar cannot see whether a modal covers the window, so it takes
/// nothing. Before, it reported "not blocked" and went on to run the
/// command. Once the borrow ends, the same activation runs.
#[test]
fn the_bar_takes_nothing_when_it_cannot_check_for_a_modal() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(bar_app(log.clone(), signal(false), signal(false), 640.0));
    let shared = driver.session().shared.clone();
    driver.take_events();
    let refused = || {
        assert!(
            super::command_bar::blocked(&shared, W),
            "an unreadable state counts as blocked"
        );
        // Re-entrant activation, as from a message sent during a change.
        super::command_bar::activate(&shared.shell.shared, W, Slot::Item(0), false);
    };
    for half in Half::BOTH {
        half.changing(&shared, refused);
    }
    driver.pump(SETTLE);
    assert!(log.borrow().is_empty(), "ran: {:?}", log.borrow());
    assert!(actions(&mut driver).is_empty());
    assert!(!super::command_bar::blocked(&shared, W));
    super::command_bar::activate(&shared.shell.shared, W, Slot::Item(0), false);
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["add"]);
}

/// Search item `item`'s field ends its composition as it loses the focus,
/// as an input method does: with `result` committed or, for `None`, the
/// result it had delivered before.
fn commits_on_leaving(driver: &Win32TestDriver, item: ToolbarItemId, result: Option<&str>) {
    unsafe extern "system" fn proc_(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        id: usize,
        data: usize,
    ) -> LRESULT {
        let comctl = super::comctl::comctl32();
        // SAFETY: messages to the live control this proc is installed on, and
        // `data` is the text leaked below.
        unsafe {
            if msg == WM_KILLFOCUS {
                comctl.remove_window_subclass(hwnd, Some(proc_), id);
                if data != 0 {
                    let text = &*(data as *const Vec<u16>);
                    let flags = LPARAM(GCS_RESULTSTR.0 as isize);
                    SendMessageW(hwnd, WM_IME_COMPOSITION, Some(WPARAM(0)), Some(flags));
                    let text = LPARAM(text.as_ptr() as isize);
                    SendMessageW(hwnd, WM_SETTEXT, Some(WPARAM(0)), Some(text));
                }
                SendMessageW(
                    hwnd,
                    WM_IME_ENDCOMPOSITION,
                    Some(WPARAM(0)),
                    Some(LPARAM(0)),
                );
            }
            comctl.def_subclass_proc(hwnd, msg, wparam, lparam)
        }
    }
    let data = result.map_or(0, |text| {
        let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
        Box::into_raw(Box::new(text)) as usize
    });
    let edit = field_hwnd(driver, item);
    // SAFETY: a live control of this thread; the proc removes itself.
    let set = unsafe { super::comctl::comctl32().set_window_subclass(edit, Some(proc_), 77, data) };
    assert!(set);
}

/// The window narrows while the user composes in A of four searches. A
/// commits as the layout takes the focus from it, and the app answers by
/// focusing B, inside that layout: B shows and has the keyboard, and does so
/// however often it is asked for again.
#[test]
fn a_search_the_app_focuses_during_a_layout_is_not_hidden_by_it() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    let handle = FocusHandle::new();
    let log = Log::default();
    let (l, h) = (log.clone(), handle.clone());
    let mut driver = start(
        App::new().window(
            Window::new("Four", || Text::new("x").into())
                .size(1200.0, 200.0)
                .toolbar(move || {
                    let (l, h2) = (l.clone(), h.clone());
                    let a = ToolbarItem::search("A").on_change(move |t| {
                        l.borrow_mut().push(t);
                        h2.focus();
                    });
                    Toolbar::new()
                        .item(a)
                        .item(ToolbarItem::search("B").focus_handle(&h))
                        .item(ToolbarItem::search("C"))
                        .item(ToolbarItem::search("D"))
                }),
        ),
    );
    let ids: Vec<_> = items(&driver).iter().map(|i| i.id).collect();
    driver.compose_in_toolbar_search(W, ids[0], "ka").unwrap();
    commits_on_leaving(&driver, ids[0], Some("か"));
    driver.resize_window(W, 220.0, 200.0).unwrap();
    assert_eq!(*log.borrow(), ["か"]);
    let b = Some(ToolbarFocus::SearchField(ids[1]));
    for again in [false, true] {
        if again {
            let batch = vec![Mutation::FocusToolbarItem {
                window: W,
                item: ids[1],
            }];
            super::batch::apply_batch(&driver.session().shared.shell.shared, batch).expect("apply");
            driver.pump(SETTLE);
        }
        assert_eq!(driver.toolbar_focus(W), b, "again: {again}");
        // SAFETY: a plain query.
        let shows = |item| unsafe { IsWindowVisible(field_hwnd(&driver, item)) }.as_bool();
        assert!(shows(ids[1]), "again: {again}");
        assert!(![0, 2, 3].iter().any(|i| shows(ids[*i])), "again: {again}");
        assert!(driver.take_error().is_none(), "again: {again}");
    }
}

/// The user composes in A and clicks the button of B. A commits as it loses
/// the keyboard, and the app answers by focusing a text input of the content:
/// there it stays, and with every other field however the bar was asked to
/// take it.
#[test]
fn the_keyboard_stays_where_the_app_put_it_while_a_search_opens() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    for by_app in [false, true] {
        let content = FocusHandle::new();
        let log = Log::default();
        let (l, h, c) = (log.clone(), content.clone(), content.clone());
        let mut driver = start(
            App::new().window(
                Window::new("Two", move || TextInput::new().focus_handle(&c).into())
                    .size(700.0, 200.0)
                    .toolbar(move || {
                        let (l, h) = (l.clone(), h.clone());
                        let a = ToolbarItem::search("A").on_change(move |t| {
                            l.borrow_mut().push(t);
                            h.focus();
                        });
                        Toolbar::new().item(a).item(ToolbarItem::search("B"))
                    }),
            ),
        );
        let ids: Vec<_> = items(&driver).iter().map(|i| i.id).collect();
        driver.compose_in_toolbar_search(W, ids[0], "ka").unwrap();
        commits_on_leaving(&driver, ids[0], Some("か"));
        // A stays open, with the keyboard in it.
        driver.resize_window(W, 260.0, 200.0).unwrap();
        let b = slot_of(&driver, ids[1]);
        let collapsed = matches!(
            b,
            Slot::Search {
                collapsed: true,
                ..
            }
        );
        assert!(collapsed, "B is a button: {b:?}");
        let shared = driver.session().shared.clone();
        if by_app {
            let batch = vec![Mutation::FocusToolbarItem {
                window: W,
                item: ids[1],
            }];
            super::batch::apply_batch(&shared.shell.shared, batch).expect("apply");
        } else {
            driver.click_slot(W, b).unwrap();
        }
        driver.pump(SETTLE);
        assert_eq!(*log.borrow(), ["か"], "by_app: {by_app}");
        assert_eq!(driver.toolbar_focus(W), None, "by_app: {by_app}");
        let input = driver.hwnd(nth(&driver, WidgetKind::TextInput, 0)).unwrap();
        // SAFETY: a plain query.
        assert_eq!(unsafe { GetFocus() }, input, "by_app: {by_app}");
        assert!(driver.take_error().is_none(), "by_app: {by_app}");
    }
}

/// The window is inactive, with the keyboard last in an editor of its content.
/// The user clicks a collapsed search and types at once: the first character
/// is in the search already. Real input, sent before any of it is handled.
#[test]
fn a_search_clicked_in_an_inactive_window_gets_the_first_character() {
    let _serial = serial();
    let mut driver = start(
        App::new()
            .window(
                Window::new("One", || TextArea::new().height(80.0).into())
                    .size(260.0, 200.0)
                    .toolbar(|| {
                        Toolbar::new()
                            .item(ToolbarItem::search("A"))
                            .item(ToolbarItem::search("B"))
                    }),
            )
            .window(Window::new("Other", || Text::new("x").into()).size(300.0, 200.0)),
    );
    let ids: Vec<_> = items(&driver).iter().map(|i| i.id).collect();
    let area = nth(&driver, WidgetKind::TextArea, 0);
    driver.perform(area, NativeAction::Focus);
    driver.pump(SETTLE);
    let (one, other) = (
        driver.window_hwnd(W).unwrap(),
        driver.window_hwnd(WindowId(2)).unwrap(),
    );
    let mut rect = RECT::default();
    // SAFETY: live windows of this thread. Side by side, above what else is
    // on the screen.
    unsafe {
        GetWindowRect(one, &mut rect).unwrap();
        let keep = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
        SetWindowPos(one, Some(HWND_TOPMOST), 0, 0, 0, 0, keep).unwrap();
        let beside = SWP_NOACTIVATE | SWP_NOSIZE;
        let x = rect.right + 20;
        SetWindowPos(other, Some(HWND_TOPMOST), x, rect.top, 0, 0, beside).unwrap();
    }
    super::driver_front::bring_to_front(other);
    driver.pump(SETTLE);
    // SAFETY: a plain query.
    assert_eq!(unsafe { GetActiveWindow() }, other);
    let b = slot_of(&driver, ids[1]);
    let collapsed = matches!(
        b,
        Slot::Search {
            collapsed: true,
            ..
        }
    );
    assert!(collapsed, "B is a button: {b:?}");
    let at = super::command_bar::slot_screen_centre(&driver.session().shared, W, b).unwrap();
    // SAFETY: a plain cursor call.
    unsafe { SetCursorPos(at.x, at.y) }.unwrap();
    mouse_event(MOUSEEVENTF_LEFTDOWN, 0);
    mouse_event(MOUSEEVENTF_LEFTUP, 0);
    for up in [false, true] {
        key_event(VK_Q, up);
    }
    until(&mut driver, "a character in a field", |driver| {
        let text = |item| driver.toolbar_search_text(W, item).unwrap_or_default();
        let content = driver
            .snapshot(area)
            .expect("the editor")
            .text
            .unwrap_or_default();
        !(text(ids[0]) + &text(ids[1]) + &content).is_empty()
    });
    let text = driver.toolbar_search_text(W, ids[1]).unwrap_or_default();
    assert_eq!(text.to_lowercase(), "q");
    let has = driver.toolbar_focus(W);
    assert_eq!(has, Some(ToolbarFocus::SearchField(ids[1])));
    assert!(driver.take_error().is_none());
}

/// What the input method committed is reported once, though the app disabled
/// the item before the composition ended. An item that is gone reports
/// nothing.
#[test]
fn text_committed_before_a_search_was_disabled_is_reported_once() {
    let _serial = serial();
    if !super::tests_text_service::may_compose() {
        return;
    }
    for removed in [false, true] {
        let (enabled, there) = (signal(true), signal(true));
        let log = Log::default();
        let l = log.clone();
        let mut driver = start(
            App::new().window(
                Window::new("Ime", || Text::new("x").into())
                    .size(600.0, 200.0)
                    .toolbar(move || {
                        let l = l.clone();
                        let find = ToolbarItem::search("Find")
                            .enabled(enabled)
                            .on_change(move |t| l.borrow_mut().push(t));
                        let bar = Toolbar::new().item(ToolbarItem::button("Add"));
                        if there.get() {
                            bar.item(find)
                        } else {
                            bar
                        }
                    }),
            ),
        );
        let find = search_id(&driver);
        driver.compose_in_toolbar_search(W, find, "か").unwrap();
        let edit = field_hwnd(&driver, find);
        // SAFETY: a message to a live control of this thread.
        unsafe {
            let flags = LPARAM(GCS_RESULTSTR.0 as isize);
            SendMessageW(edit, WM_IME_COMPOSITION, Some(WPARAM(0)), Some(flags));
        }
        assert!(log.borrow().is_empty(), "not before the composition ends");
        commits_on_leaving(&driver, find, None);
        let core = driver.core().handle();
        if removed {
            core.setter(&there).set(false);
        } else {
            core.setter(&enabled).set(false);
        }
        driver.pump(SETTLE);
        if removed {
            assert!(log.borrow().is_empty(), "{:?}", log.borrow());
        } else {
            assert_eq!(*log.borrow(), ["か"]);
            assert_eq!(driver.toolbar_search_text(W, find).as_deref(), Some("か"));
        }
        assert!(driver.take_error().is_none(), "removed: {removed}");
    }
}
