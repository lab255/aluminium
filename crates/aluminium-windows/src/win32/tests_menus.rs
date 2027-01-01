//! Native tests for menus (`menus.rs`): the menu bar `HMENU`, its commands
//! and shortcuts, item state, roles, and context menus shown with
//! `TrackPopupMenuEx`.
//!
//! Their bars ask to be native: on Windows a bar is drawn unless it does
//! (`tests_drawn_menu_bar.rs` has the drawn one's).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Key, MenuPresentation, Modifiers, WidgetKind, WindowId};

use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start, UiProbe, SETTLE};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetMenu, GetMenuItemCount, GetMenuItemID, GetMenuState, GetMenuStringW,
    GetSubMenu, IsWindowVisible, PostMessageW, SendMessageW, MF_BYPOSITION, MF_CHECKED, MF_GRAYED,
    SC_KEYMENU, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU, WM_ENTERMENULOOP, WM_SYSCOMMAND,
};

type Log = Rc<RefCell<Vec<String>>>;

/// A bar that is an `HMENU` in its windows.
fn native_bar() -> MenuBar {
    MenuBar::new().presentation(MenuPresentation::Native)
}

fn menu_app(log: Log, enabled: Signal<bool>, checked: Signal<bool>) -> App {
    let save = log.clone();
    let export = log.clone();
    let toggle = log.clone();
    App::new()
        .window(
            Window::new("Menus", || {
                Column::new().padding(12.0).child(Text::new("menus")).into()
            })
            .size(360.0, 220.0),
        )
        .menu_bar(move || {
            let (save, export, toggle) = (save.clone(), export.clone(), toggle.clone());
            native_bar()
                .menu(
                    Menu::new("File")
                        .item(
                            MenuItem::new("Save", move || save.borrow_mut().push("save".into()))
                                .shortcut(Shortcut::new(Key::Character('s'), Modifiers::CONTROL)),
                        )
                        .item(
                            MenuItem::new("Export", move || {
                                export.borrow_mut().push("export".into())
                            })
                            .enabled(move || enabled.get()),
                        )
                        .separator()
                        .item(MenuItem::role(MenuRole::Hide))
                        .item(MenuItem::role(MenuRole::Quit)),
                )
                .menu(
                    Menu::new("View").item(
                        MenuItem::new("Sidebar", move || {
                            toggle.borrow_mut().push("sidebar".into())
                        })
                        .checked(move || checked.get()),
                    ),
                )
        })
}

fn menu_titles(menu: windows::Win32::UI::WindowsAndMessaging::HMENU) -> Vec<String> {
    // SAFETY: menu queries on a live menu of this thread.
    let count = unsafe { GetMenuItemCount(Some(menu)) }.max(0) as u32;
    (0..count)
        .map(|i| {
            let mut buf = [0u16; 128];
            let len = unsafe { GetMenuStringW(menu, i, Some(&mut buf), MF_BYPOSITION) }.max(0);
            String::from_utf16_lossy(&buf[..len as usize])
        })
        .collect()
}

#[test]
fn the_menu_bar_is_a_native_hmenu_in_its_windows_form() {
    let _serial = serial();
    let driver = start(menu_app(Log::default(), signal(false), signal(true)));
    let hwnd = driver.window_hwnd(WindowId(1)).unwrap();
    // SAFETY: plain query.
    let bar = unsafe { GetMenu(hwnd) };
    assert!(!bar.0.is_null(), "the window has a menu bar");
    assert_eq!(menu_titles(bar), ["File", "View"]);
    // SAFETY: as above.
    let file = unsafe { GetSubMenu(bar, 0) };
    // Hide (macOS-only) is omitted; the separator before Quit stays.
    assert_eq!(menu_titles(file), ["Save\tCtrl+S", "Export", "", "Quit"]);
    // SAFETY: as above.
    let state = |menu, i| unsafe { GetMenuState(menu, i, MF_BYPOSITION) };
    assert_ne!(state(file, 1) & MF_GRAYED.0, 0, "Export starts disabled");
    // SAFETY: as above.
    let view = unsafe { GetSubMenu(bar, 1) };
    assert_ne!(state(view, 0) & MF_CHECKED.0, 0, "Sidebar starts checked");
    // The content area keeps its size under the bar.
    let mut client = RECT::default();
    // SAFETY: rect is valid for writes.
    unsafe { GetClientRect(hwnd, &mut client) }.unwrap();
    let scale = driver.window_scale(WindowId(1));
    assert_eq!(
        (client.right, client.bottom),
        (
            (360.0 * scale).round() as i32,
            (220.0 * scale).round() as i32
        )
    );
}

#[test]
fn choosing_a_bar_item_runs_its_handler_and_a_disabled_one_does_nothing() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(menu_app(log.clone(), signal(false), signal(false)));
    driver
        .choose_menu_item(WindowId(1), &["File", "Save"])
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["save"]);
    assert!(driver.take_events().iter().any(|e| matches!(
        e,
        Event::MenuAction {
            window: Some(WindowId(1)),
            ..
        }
    )));

    assert!(driver
        .choose_menu_item(WindowId(1), &["File", "Export"])
        .is_err());
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["save"], "a disabled item reports nothing");

    assert!(driver.take_error().is_none());
}

/// A bar whose one item is "Stop", or "Start" when not `running`.
fn server_app(log: &Log, running: Signal<bool>) -> App {
    let l = log.clone();
    App::new()
        .window(Window::new("Menus", || Text::new("menus").into()).size(360.0, 220.0))
        .menu_bar(move || {
            let title = if running.get() { "Stop" } else { "Start" };
            let l = l.clone();
            let run = move || l.borrow_mut().push(title.to_string());
            native_bar().menu(Menu::new("Server").item(MenuItem::new(title, run)))
        })
}

/// The titles of the first menu of window `window`'s bar.
fn first_menu(driver: &Win32TestDriver, window: WindowId) -> Vec<String> {
    let hwnd = driver.window_hwnd(window).unwrap();
    // SAFETY: plain queries on live menus.
    menu_titles(unsafe { GetSubMenu(GetMenu(hwnd), 0) })
}

/// A bar choice is posted, so the bar can be rebuilt on its way. The
/// rebuild waits for it: it runs the item the user saw.
#[test]
fn a_bar_choice_on_its_way_runs_the_item_chosen() {
    let _serial = serial();
    let log = Log::default();
    let running = signal(true);
    let mut driver = start(server_app(&log, running));
    let set = driver.core().handle().setter(&running);
    // Both wait in the thread's queue, the rebuild first.
    set.set(false);
    driver
        .choose_menu_item(WindowId(1), &["Server", "Stop"])
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["Stop"]);
    driver
        .choose_menu_item(WindowId(1), &["Server", "Start"])
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["Stop", "Start"]);
    assert!(driver.take_error().is_none());
}

/// A command posted with no menu open, as a script does, must not run the
/// item that took its place either.
#[test]
fn a_command_of_an_old_bar_never_runs_an_item_of_the_new_one() {
    let _serial = serial();
    let log = Log::default();
    let running = signal(true);
    let mut driver = start(server_app(&log, running));
    let set = driver.core().handle().setter(&running);
    let hwnd = driver.window_hwnd(WindowId(1)).unwrap();
    set.set(false);
    // SAFETY: posting to a live window of this thread.
    unsafe {
        PostMessageW(
            Some(hwnd),
            WM_COMMAND,
            WPARAM(usize::from(super::menus::FIRST_BAR_COMMAND)),
            LPARAM(0),
        )
    }
    .unwrap();
    driver.pump(SETTLE);
    assert!(!log.borrow().contains(&"Start".into()), "{:?}", log);
    assert_eq!(first_menu(&driver, WindowId(1)), ["Start"]);
    assert!(driver.take_error().is_none());
}

/// The same wherever the command stands to the messages of a release that
/// was on its way already, for another change: it runs the item it was
/// posted for or nothing.
#[test]
fn a_command_among_release_messages_never_runs_an_item_of_the_next_bar() {
    use aluminium_core::protocol::{
        MenuItemId, Mutation, NativeMenu, NativeMenuEntry, NativeMenuItem,
    };
    let _serial = serial();
    for handled in 0..6 {
        let log = Log::default();
        let mut driver = start(server_app(&log, signal(true)));
        let shared = driver.session().shared.clone();
        let hwnd = driver.window_hwnd(WindowId(1)).unwrap();
        let bar = |id, title: &str| {
            let mut menu = NativeMenu::new("Server");
            let item = NativeMenuItem::new(MenuItemId(id), title);
            menu.entries.push(NativeMenuEntry::Item(item));
            let menus = Some(vec![menu]);
            Mutation::SetMenuBar {
                menus,
                presentation: aluminium_core::protocol::MenuPresentation::Native,
            }
        };
        let command = || {
            // SAFETY: plain queries on live menus.
            unsafe { GetMenuItemID(GetSubMenu(GetMenu(hwnd), 0), 0) }
        };
        let (stop, start) = (9001, 9002);
        super::menus::update_bar(&shared.shell.shared, bar(stop, "Stop"));
        driver.pump(SETTLE);
        assert_eq!(first_menu(&driver, WindowId(1)), ["Stop"]);
        driver.take_events();
        // A release is on its way, for a check mark.
        super::menus::update_bar(
            &shared.shell.shared,
            Mutation::SetMenuItemState {
                item: MenuItemId(stop),
                enabled: true,
                checked: Some(true),
            },
        );
        for _ in 0..handled {
            driver.pump(std::time::Duration::ZERO); // one message
        }
        let posted = command();
        // SAFETY: posting to a live window of this thread.
        unsafe { PostMessageW(Some(hwnd), WM_COMMAND, WPARAM(posted as usize), LPARAM(0)) }
            .unwrap();
        super::menus::update_bar(&shared.shell.shared, bar(start, "Start"));
        driver.pump(SETTLE);
        let ran: Vec<u64> = driver
            .take_events()
            .iter()
            .filter_map(|event| match event {
                Event::MenuAction { item, .. } => Some(item.0),
                _ => None,
            })
            .collect();
        assert!(!ran.contains(&start), "{handled} messages on: ran {ran:?}");
        assert_eq!(first_menu(&driver, WindowId(1)), ["Start"]);
        assert_ne!(command(), posted, "the next bar has other ids");
    }
}

/// A control's posted notification is a `WM_COMMAND` too. One ahead of the
/// choice in the queue does not let the new bar in before it.
#[test]
fn a_control_notification_ahead_of_a_bar_choice_changes_nothing() {
    let _serial = serial();
    let log = Log::default();
    let running = signal(true);
    let mut driver = start(server_app(&log, running));
    let set = driver.core().handle().setter(&running);
    let hwnd = driver.window_hwnd(WindowId(1)).unwrap();
    let label = driver.hwnd(nth(&driver, WidgetKind::Label, 0)).unwrap();
    set.set(false);
    for _ in 0..3 {
        let from = LPARAM(label.0 as isize);
        // SAFETY: posting to a live window of this thread.
        unsafe { PostMessageW(Some(hwnd), WM_COMMAND, WPARAM(0), from) }.unwrap();
    }
    driver
        .choose_menu_item(WindowId(1), &["Server", "Stop"])
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["Stop"]);
    assert_eq!(first_menu(&driver, WindowId(1)), ["Start"]);
}

/// An app that changes its bar at every turn of the loop does not put the
/// change off for as long as it keeps going.
#[test]
fn a_bar_that_changes_at_every_turn_still_changes() {
    let _serial = serial();
    let n = signal(0u32);
    let mut driver = start(
        App::new()
            .window(Window::new("Menus", || Text::new("menus").into()).size(360.0, 220.0))
            .menu_bar(move || {
                let item = MenuItem::new(format!("Run {}", n.get()), || {});
                native_bar().menu(Menu::new("Server").item(item))
            }),
    );
    let set = driver.core().handle().setter(&n);
    let mut bars = first_menu(&driver, WindowId(1));
    for i in 1..=100 {
        set.set(i);
        // One message.
        driver.pump(std::time::Duration::ZERO);
        bars.extend(first_menu(&driver, WindowId(1)));
    }
    bars.dedup();
    // Every change adds messages faster than this loop takes them, so each
    // release waits behind more than the one before.
    assert!(bars.len() > 3, "the bars on screen: {bars:?}");
    driver.pump(SETTLE);
    assert_eq!(first_menu(&driver, WindowId(1)), ["Run 100"]);
    assert!(driver.take_error().is_none());
}

/// Open the first menu of window 1's bar for real, run `meanwhile` on
/// another thread once it is on screen, then choose its item `title` with
/// the keyboard.
fn choose_in_the_open_bar(
    driver: &mut Win32TestDriver,
    title: &str,
    meanwhile: impl FnOnce() + Send + 'static,
) {
    let hwnd = driver.window_hwnd(WindowId(1)).unwrap();
    super::driver_menus::before_next_menu_answer(meanwhile);
    super::driver_menus::answer_context_menu(Some(vec![title.into()]));
    let (command, mnemonic) = (WPARAM(SC_KEYMENU as usize), LPARAM('s' as isize));
    // SAFETY: posting to a live window of this thread: Alt+S.
    unsafe { PostMessageW(Some(hwnd), WM_SYSCOMMAND, command, mnemonic) }.unwrap();
    driver.pump(SETTLE * 4);
}

/// The bar is rebuilt twice while its menu is open: what the user sees
/// stays, and the choice runs it. Closed, the bar is the newest, and the
/// handlers of the one that was open are gone, with no other menu opened.
#[test]
fn an_open_bar_menu_is_a_snapshot() {
    let _serial = serial();
    let log = Log::default();
    let (n, on) = (signal(0u32), signal(true));
    let l = log.clone();
    // One token per bar, which its item's handler holds.
    let bars: Rc<RefCell<Vec<std::sync::Weak<()>>>> = Rc::default();
    let built = bars.clone();
    let app = App::new()
        .window(Window::new("Menus", || Text::new("menus").into()).size(360.0, 220.0))
        .menu_bar(move || {
            let title = format!("Run {}", n.get());
            let (l, t) = (l.clone(), title.clone());
            let token = Arc::new(());
            built.borrow_mut().push(Arc::downgrade(&token));
            let run = move || {
                let _held = &token;
                l.borrow_mut().push(t.clone());
            };
            native_bar().menu(Menu::new("Server").item(MenuItem::new(title, run).enabled(on)))
        });
    let mut driver = start(app);
    let core = driver.core().handle();
    let (set_n, set_on) = (core.setter(&n), core.setter(&on));
    let (probe, seen) = (UiProbe::new(&driver), Arc::new(Mutex::new(Vec::new())));
    let titles = seen.clone();
    let first = bars.borrow()[0].clone();
    let kept = Arc::new(Mutex::new(false));
    let open = kept.clone();
    let hwnd = driver.window_hwnd(WindowId(1)).unwrap().0 as isize;
    choose_in_the_open_bar(&mut driver, "Run 0", move || {
        for i in 1..=3 {
            set_n.set(i);
        }
        set_on.set(false);
        // Answered after the changes: the queue is first in, first out.
        let shown = probe.ask(move |_| {
            let hwnd = HWND(hwnd as *mut std::ffi::c_void);
            // SAFETY: plain queries on live menus.
            menu_titles(unsafe { GetSubMenu(GetMenu(hwnd), 0) })
        });
        titles.lock().unwrap().extend(shown);
        *open.lock().unwrap() = first.upgrade().is_some();
    });
    assert_eq!(*seen.lock().unwrap(), [["Run 0"]], "while it was open");
    assert!(*kept.lock().unwrap(), "the open bar lost its handlers");
    assert_eq!(*log.borrow(), ["Run 0"]);
    let live = bars
        .borrow()
        .iter()
        .filter(|b| b.strong_count() > 0)
        .count();
    assert_eq!(live, 1, "of {} bars", bars.borrow().len());
    assert_eq!(first_menu(&driver, WindowId(1)), ["Run 3"]);
    assert!(
        driver
            .choose_menu_item(WindowId(1), &["Server", "Run 3"])
            .is_err(),
        "disabled, once the menu had closed"
    );
    assert!(driver.take_error().is_none());
}

/// A window that goes while its bar's menu is open never says that the
/// menu closed: the other windows' bars must not wait for it.
#[test]
fn a_window_closed_with_its_bar_open_holds_nothing_back() {
    let _serial = serial();
    let log = Log::default();
    let running = signal(true);
    let app = server_app(&log, running)
        .window(Window::new("Two", || Text::new("two").into()).size(200.0, 100.0));
    let mut driver = start(app);
    let two = driver.window_hwnd(WindowId(2)).unwrap();
    // SAFETY: what Windows sends to a live window of this thread.
    unsafe { SendMessageW(two, WM_ENTERMENULOOP, None, None) };
    driver.core().handle().setter(&running).set(false);
    driver.pump(SETTLE);
    assert_eq!(first_menu(&driver, WindowId(1)), ["Stop"], "held");
    // SAFETY: posting to a live window of this thread.
    unsafe { PostMessageW(Some(two), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.windows(), vec![WindowId(1)]);
    assert_eq!(first_menu(&driver, WindowId(1)), ["Start"]);
}

/// An item disabled while its context menu is open keeps the state the
/// menu opened with, and runs.
#[test]
fn a_context_menu_item_disabled_while_the_menu_is_open_still_runs() {
    let _serial = serial();
    let log = Log::default();
    let on = signal(true);
    let l = log.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Row", move || {
                let l = l.clone();
                let row = Surface::new().padding(8.0).child(Text::new("row"));
                row.context_menu(move || {
                    let l = l.clone();
                    let run = move || l.borrow_mut().push("open".into());
                    Menu::new("").item(MenuItem::new("Open", run).enabled(on))
                })
                .into()
            })
            .size(200.0, 100.0),
        ),
    );
    let (set, probe) = (driver.core().handle().setter(&on), UiProbe::new(&driver));
    super::driver_menus::before_next_menu_answer(move || {
        set.set(false);
        // Answered once the change was applied.
        probe.ask(|_| ());
    });
    driver.respond_to_next_context_menu(Some(&["Open"]));
    let row = nth(&driver, WidgetKind::Surface, 0);
    right_click(&driver, row);
    driver.pump(SETTLE * 4);
    assert_eq!(*log.borrow(), ["open"]);
}

/// An item disabled between the click and its command was enabled when the
/// user chose it: it runs.
#[test]
fn a_bar_item_disabled_after_the_choice_still_runs() {
    let _serial = serial();
    let log = Log::default();
    let enabled = signal(true);
    let mut driver = start(menu_app(log.clone(), enabled, signal(false)));
    let set = driver.core().handle().setter(&enabled);
    set.set(false);
    driver
        .choose_menu_item(WindowId(1), &["File", "Export"])
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["export"]);
    assert!(driver
        .choose_menu_item(WindowId(1), &["File", "Export"])
        .is_err());
}

#[test]
fn a_menu_shortcut_pressed_in_the_window_chooses_its_item() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(menu_app(log.clone(), signal(false), signal(false)));
    driver
        .key_press(WindowId(1), Key::Character('s'), Modifiers::CONTROL)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["save"]);
    // Ctrl+Shift+S matches nothing (modifiers match exactly).
    driver
        .key_press(
            WindowId(1),
            Key::Character('s'),
            Modifiers::CONTROL | Modifiers::SHIFT,
        )
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["save"]);
}

#[test]
fn item_state_changes_reach_the_native_items() {
    let _serial = serial();
    let log = Log::default();
    let enabled = signal(false);
    let checked = signal(true);
    let app = {
        let log = log.clone();
        menu_app(log, enabled, checked)
    };
    // A button flips both, so the change comes from a native event.
    let app = app.window(
        Window::new("Toggles", move || {
            Button::new("Flip")
                .on_click(move || {
                    enabled.set(true);
                    checked.set(false);
                })
                .into()
        })
        .size(200.0, 100.0),
    );
    let mut driver = start(app);
    let flip = nth(&driver, WidgetKind::Button, 0);
    driver.perform(flip, aluminium_core::inspect::NativeAction::Click);
    driver.pump(SETTLE);
    for window in [WindowId(1), WindowId(2)] {
        let hwnd = driver.window_hwnd(window).unwrap();
        // SAFETY: plain queries on live menus.
        unsafe {
            let bar = GetMenu(hwnd);
            let file = GetSubMenu(bar, 0);
            let view = GetSubMenu(bar, 1);
            assert_eq!(
                GetMenuState(file, 1, MF_BYPOSITION) & MF_GRAYED.0,
                0,
                "Export is enabled in window {}",
                window.0
            );
            assert_eq!(
                GetMenuState(view, 0, MF_BYPOSITION) & MF_CHECKED.0,
                0,
                "Sidebar is unchecked in window {}",
                window.0
            );
        }
    }
    driver
        .choose_menu_item(WindowId(2), &["File", "Export"])
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["export"]);
}

#[test]
fn without_an_app_bar_ctrl_w_closes_the_key_window_and_there_is_no_bar() {
    let _serial = serial();
    let app = App::new()
        .window(Window::new("One", || Text::new("one").into()).size(200.0, 100.0))
        .window(Window::new("Two", || Text::new("two").into()).size(200.0, 100.0));
    let mut driver = start(app);
    let hwnd = driver.window_hwnd(WindowId(2)).unwrap();
    // SAFETY: plain query.
    assert!(
        unsafe { GetMenu(hwnd) }.0.is_null(),
        "the standard bar is none"
    );
    driver
        .key_press(WindowId(2), Key::Character('w'), Modifiers::CONTROL)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.windows(), vec![WindowId(1)]);
    driver
        .key_press(WindowId(1), Key::Character('q'), Modifiers::CONTROL)
        .unwrap();
    driver.pump(SETTLE);
    assert!(driver.is_stopped(), "Ctrl-Q quits through the core");
}

fn context_app(log: Log, rows: usize) -> App {
    App::new().window(
        Window::new("Rows", move || {
            let mut column = Column::new().padding(12.0).gap(6.0);
            for row in 0..rows {
                let open = log.clone();
                let delete = log.clone();
                column = column.child(
                    Surface::new()
                        .padding(8.0)
                        .background(Rgba::rgb(230, 230, 240))
                        .child(Text::new(format!("row {row}")))
                        .context_menu(move || {
                            let (open, delete) = (open.clone(), delete.clone());
                            Menu::new("")
                                .item(MenuItem::new("Open", move || {
                                    open.borrow_mut().push(format!("open {row}"))
                                }))
                                .separator()
                                .submenu(
                                    Menu::new("More").item(MenuItem::new("Delete", move || {
                                        delete.borrow_mut().push(format!("delete {row}"))
                                    })),
                                )
                                .item(MenuItem::new("Disabled", || {}).enabled(false))
                        }),
                );
            }
            column.into()
        })
        .size(320.0, 240.0),
    )
}

/// Ask for a context menu on `id` as a secondary click does: the
/// `WM_CONTEXTMENU` Windows sends after the button comes up, with the
/// screen point, to the window under the pointer.
fn right_click(driver: &Win32TestDriver, id: aluminium_core::protocol::WidgetId) {
    let hwnd = driver.hwnd(id).unwrap();
    let rect = super::tests::screen_rect(hwnd);
    let at = POINT {
        x: rect.left + 5,
        y: rect.top + 5,
    };
    let lparam = LPARAM(((at.y as u16 as isize) << 16) | at.x as u16 as isize);
    // SAFETY: posting to a live window of this thread.
    unsafe { PostMessageW(Some(hwnd), WM_CONTEXTMENU, WPARAM(hwnd.0 as usize), lparam) }.unwrap();
}

#[test]
fn a_context_menu_item_runs_its_handler_for_the_row_it_was_opened_on() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(context_app(log.clone(), 3));
    let row = nth(&driver, WidgetKind::Surface, 1);
    driver.respond_to_next_context_menu(Some(&["Open"]));
    right_click(&driver, row);
    driver.pump(SETTLE * 4);
    assert_eq!(*log.borrow(), ["open 1"]);
    let events = driver.take_events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ContextMenuRequested { id, .. } if *id == row)),
        "{events:?}"
    );
    assert!(events.iter().any(|e| matches!(
        e,
        Event::MenuAction {
            window: Some(WindowId(1)),
            ..
        }
    )));
    assert!(driver.take_error().is_none());
}

#[test]
fn a_context_menu_submenu_item_is_reached_and_chosen() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(context_app(log.clone(), 2));
    let row = nth(&driver, WidgetKind::Surface, 0);
    driver.respond_to_next_context_menu(Some(&["More", "Delete"]));
    right_click(&driver, row);
    driver.pump(SETTLE * 4);
    assert_eq!(*log.borrow(), ["delete 0"]);
}

#[test]
fn a_dismissed_context_menu_reports_closed_once_and_runs_nothing() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(context_app(log.clone(), 1));
    let row = nth(&driver, WidgetKind::Surface, 0);
    driver.respond_to_next_context_menu(None);
    right_click(&driver, row);
    driver.pump(SETTLE * 4);
    assert!(log.borrow().is_empty());
    let closed = driver
        .take_events()
        .into_iter()
        .filter(|e| matches!(e, Event::ContextMenuClosed { id, .. } if *id == row))
        .count();
    assert_eq!(closed, 1);
}

#[test]
fn a_right_click_on_the_label_inside_a_row_opens_the_row_menu() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(context_app(log.clone(), 1));
    let row = nth(&driver, WidgetKind::Surface, 0);
    let label = nth(&driver, WidgetKind::Label, 0);
    driver.respond_to_next_context_menu(None);
    right_click(&driver, label);
    driver.pump(SETTLE * 4);
    assert!(driver
        .take_events()
        .iter()
        .any(|e| matches!(e, Event::ContextMenuRequested { id, .. } if *id == row)));
}

#[test]
fn a_widget_without_a_context_menu_reports_nothing() {
    let _serial = serial();
    let mut driver = start(
        App::new().window(
            Window::new("Plain", || {
                Column::new()
                    .padding(12.0)
                    .child(Surface::new().padding(8.0).child(Text::new("plain")))
                    .into()
            })
            .size(200.0, 100.0),
        ),
    );
    let surface = nth(&driver, WidgetKind::Surface, 0);
    right_click(&driver, surface);
    driver.pump(SETTLE);
    assert!(!driver
        .take_events()
        .iter()
        .any(|e| matches!(e, Event::ContextMenuRequested { .. })));
}

#[test]
fn a_disabled_context_menu_item_cannot_be_chosen() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(context_app(log.clone(), 1));
    let row = nth(&driver, WidgetKind::Surface, 0);
    driver.respond_to_next_context_menu(Some(&["Disabled"]));
    right_click(&driver, row);
    driver.pump(SETTLE * 4);
    let events = driver.take_events();
    assert!(
        !events.iter().any(|e| matches!(e, Event::MenuAction { .. })),
        "{events:?}"
    );
    let closed = events
        .iter()
        .filter(|e| matches!(e, Event::ContextMenuClosed { id, .. } if *id == row))
        .count();
    assert_eq!(closed, 1, "{events:?}");
}

/// A held context menu is on screen when `pump` returns: its items can be
/// read, and the next answer armed goes to it.
#[test]
fn a_held_context_menu_can_be_read_until_it_is_answered() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(context_app(log.clone(), 2));
    let one = WindowId(1);
    let row = nth(&driver, WidgetKind::Surface, 1);
    let closed = |driver: &mut Win32TestDriver| {
        driver
            .take_events()
            .into_iter()
            .filter(|e| matches!(e, Event::ContextMenuClosed { .. }))
            .count()
    };
    assert_eq!(driver.held_context_menu_items(one), None);
    // An empty path names no item: it dismisses the menu, as `None` does.
    for answer in [
        Some(&["Open"][..]),
        Some(&["More", "Delete"][..]),
        Some(&[][..]),
        None,
    ] {
        log.borrow_mut().clear();
        driver.hold_next_context_menu();
        right_click(&driver, row);
        driver.pump(SETTLE);
        for _ in 0..2 {
            assert_eq!(
                driver.held_context_menu_items(one).as_deref(),
                Some(&["Open".to_string(), "More ▸".into(), "Disabled".into()][..]),
                "{answer:?}"
            );
            driver.run_for(SETTLE);
        }
        let menu = driver.held_context_menu(one).expect("up");
        // SAFETY: a plain query.
        assert!(unsafe { IsWindowVisible(menu) }.as_bool(), "{answer:?}");
        assert!(log.borrow().is_empty() && closed(&mut driver) == 0);
        driver.respond_to_next_context_menu(answer);
        driver.run_for(SETTLE * 4);
        assert_eq!(driver.held_context_menu(one), None, "{answer:?}");
        let expected: &[&str] = match answer {
            Some(["Open"]) => &["open 1"],
            Some([]) | None => &[],
            Some(_) => &["delete 1"],
        };
        assert_eq!(*log.borrow(), expected, "{answer:?}");
        // A choice reports its action instead.
        let dismissed = usize::from(answer.is_none_or(|path| path.is_empty()));
        assert_eq!(closed(&mut driver), dismissed, "{answer:?}");
    }
    assert!(driver.take_error().is_none());
}

/// A held context menu nobody answers ends with the driver, unreported, and
/// the next driver's menus work.
#[test]
fn a_held_context_menu_ends_with_the_driver() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(context_app(log.clone(), 1));
    driver.hold_next_context_menu();
    right_click(&driver, nth(&driver, WidgetKind::Surface, 0));
    driver.pump(SETTLE);
    let menu = driver.held_context_menu(WindowId(1)).expect("up");
    drop(driver);
    // SAFETY: a plain query; any handle is accepted.
    assert!(!unsafe { IsWindowVisible(menu) }.as_bool(), "left up");
    assert!(log.borrow().is_empty());

    let mut driver = start(context_app(log.clone(), 1));
    driver.respond_to_next_context_menu(Some(&["Open"]));
    right_click(&driver, nth(&driver, WidgetKind::Surface, 0));
    driver.pump(SETTLE * 4);
    assert_eq!(*log.borrow(), ["open 0"]);
}

/// An Escape (or a shifted Return) that nothing in the window takes goes on
/// to the dialog manager, which sends `IDCANCEL` (`IDOK`) as a command:
/// that is no bar item's (the second item used to be command 2, so Escape
/// ran it).
#[test]
fn an_escape_nothing_takes_runs_no_menu_item() {
    let _serial = serial();
    let log = Log::default();
    let mut driver = start(menu_app(log.clone(), signal(true), signal(false)));
    driver
        .key_press(WindowId(1), Key::Escape, Modifiers::NONE)
        .unwrap();
    driver
        .key_press(WindowId(1), Key::Enter, Modifiers::SHIFT)
        .unwrap();
    driver.pump(SETTLE);
    assert!(log.borrow().is_empty(), "no item ran: {:?}", log.borrow());
    let events = driver.take_events();
    assert!(
        !events.iter().any(|e| matches!(e, Event::MenuAction { .. })),
        "no menu action: {events:?}"
    );
    assert!(driver.take_error().is_none());
}

super::tests::with_native_menus_too! {
    a_context_menu_item_disabled_while_the_menu_is_open_still_runs,
    a_context_menu_item_runs_its_handler_for_the_row_it_was_opened_on,
    a_context_menu_submenu_item_is_reached_and_chosen,
    a_dismissed_context_menu_reports_closed_once_and_runs_nothing,
    a_right_click_on_the_label_inside_a_row_opens_the_row_menu,
    a_disabled_context_menu_item_cannot_be_chosen,
    a_held_context_menu_can_be_read_until_it_is_answered,
    a_held_context_menu_ends_with_the_driver,
}

/// A dialog with nothing that takes the focus leaves it in the field behind,
/// but the menu's Select All and Delete do nothing there until it closes.
#[test]
fn the_menu_edits_nothing_behind_a_dialog() {
    use aluminium_core::inspect::NativeAction;
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    let _serial = serial();
    let shown: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let (open, close) = (shown.clone(), shown.clone());
    let app = App::new()
        .window(Window::new("Menu", move || {
            let open = open.clone();
            let show = move || {
                let notice = || Text::new("Notice").into();
                let notice = show_modal_overlay(OverlayPlacement::Center, notice);
                *open.borrow_mut() = Some(notice);
            };
            let open = Button::new("Open").shortcut(Shortcut::new(Key::F(5), Modifiers::NONE));
            let field = TextInput::new();
            Column::new().child(field).child(open.on_click(show)).into()
        }))
        .menu_bar(move || {
            let close = close.clone();
            let close = MenuItem::new("Close", move || {
                let notice = close.borrow_mut().take();
                notice.unwrap().close();
            });
            let edit = Menu::new("Edit").item(close);
            let edit = edit.item(MenuItem::role(MenuRole::SelectAll));
            native_bar().menu(edit.item(MenuItem::role(MenuRole::Delete)))
        });
    let mut driver = start(app);
    let main = WindowId(1);
    let field = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(field, NativeAction::Focus);
    let press = |driver: &mut Win32TestDriver, key| {
        driver.key_press(main, key, Modifiers::NONE).unwrap();
        driver.pump(SETTLE);
    };
    let text = |driver: &Win32TestDriver| driver.snapshot(field).unwrap().text;
    press(&mut driver, Key::Character('a'));
    let edit = |driver: &mut Win32TestDriver| {
        for item in ["Select All", "Delete"] {
            driver.choose_menu_item(main, &["Edit", item]).unwrap();
            driver.pump(SETTLE);
        }
    };
    press(&mut driver, Key::F(5));
    assert!(shown.borrow().is_some(), "no dialog");
    assert_eq!(driver.focused(), Some(field));
    edit(&mut driver);
    assert_eq!(text(&driver).as_deref(), Some("a"), "behind the dialog");
    let close = driver.choose_menu_item(main, &["Edit", "Close"]);
    close.unwrap();
    driver.pump(SETTLE);
    assert!(shown.borrow().is_none(), "the dialog stays");
    edit(&mut driver);
    assert_eq!(text(&driver).as_deref(), Some(""));
}
