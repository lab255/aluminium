//! Native tests for the rest of the Appliance kinds on Win32 (WS-5 Phase
//! E): status items in the notification area (`tray.rs`), quit requests
//! and close vetoes, the accessory activation policy, the clipboard and
//! `OpenUrl` (`services.rs`), and the core's in-window popover over
//! surface button roles.
//!
//! A status item click is the shell's callback message posted to the tray
//! window, and a status menu is answered by the driver from a helper
//! thread, as for context menus.

use std::cell::{Cell, RefCell};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Mutation, Prop, WidgetId, WidgetKind, WindowId};
use aluminium_core::UiCore;

use super::driver::Win32TestDriver;
use super::tests::{nth, screen_rect, serial, start, UiProbe, SETTLE};

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};

const WINDOW: WindowId = WindowId(1);

/// An app with one window, so the driver has something in front, and a
/// status item built by `item`.
fn app_with(item: impl Fn() -> StatusItem + 'static) -> App {
    App::new()
        .status_item(item)
        .window(Window::new("Host", || Text::new("host").into()).size(240.0, 80.0))
}

fn only_item(driver: &Win32TestDriver) -> aluminium_core::protocol::StatusItemId {
    let ids = driver.status_items();
    assert_eq!(ids.len(), 1, "expected one status item, got {ids:?}");
    ids[0]
}

fn button_named(driver: &Win32TestDriver, title: &str) -> WidgetId {
    driver
        .widgets()
        .into_iter()
        .find(|id| {
            driver
                .snapshot(*id)
                .is_some_and(|s| s.kind == WidgetKind::Button && s.text.as_deref() == Some(title))
        })
        .unwrap_or_else(|| panic!("no button {title:?}"))
}

fn click(driver: &mut Win32TestDriver, title: &str) {
    let button = button_named(driver, title);
    driver.perform(button, NativeAction::Click);
    driver.pump(SETTLE);
}

// ---------------------------------------------------------------------------
// Status items
// ---------------------------------------------------------------------------

#[test]
fn a_status_item_shows_its_icon_and_is_named_by_its_title_and_tooltip() {
    let _serial = serial();
    let driver = start(app_with(|| {
        StatusItem::new("Appliance")
            .icon(Icon::Cloud)
            .tooltip("Local VMs")
    }));
    let item = driver.status_item(only_item(&driver)).expect("readback");
    assert_eq!(item.tooltip, "Appliance\nLocal VMs");
    assert!(item.has_icon, "drawn from its Icon, not the stock icon");
    assert!(item.registered, "the notification area has it");
}

#[test]
fn an_icon_only_status_item_is_named_by_its_tooltip() {
    let _serial = serial();
    let driver = start(app_with(|| {
        StatusItem::new("").icon(Icon::Power).tooltip("Power")
    }));
    let item = driver.status_item(only_item(&driver)).expect("readback");
    assert_eq!(item.tooltip, "Power");
    assert!(item.has_icon);
}

#[test]
fn a_status_item_without_an_icon_shows_the_stock_one() {
    let _serial = serial();
    let driver = start(app_with(|| StatusItem::new("Plain")));
    let item = driver.status_item(only_item(&driver)).expect("readback");
    assert_eq!(item.tooltip, "Plain");
    assert!(!item.has_icon);
    assert!(item.registered);
}

#[test]
fn a_status_item_without_a_menu_reports_each_button() {
    let _serial = serial();
    let clicks: Rc<RefCell<Vec<PointerButton>>> = Rc::default();
    let seen = clicks.clone();
    let mut driver = start(app_with(move || {
        let seen = seen.clone();
        StatusItem::new("Click me").on_click(move |b| seen.borrow_mut().push(b))
    }));
    let id = only_item(&driver);
    for button in [
        PointerButton::Primary,
        PointerButton::Secondary,
        PointerButton::Middle,
    ] {
        driver.click_status_item(id, button).expect("click");
        driver.pump(SETTLE);
    }
    assert_eq!(
        *clicks.borrow(),
        [
            PointerButton::Primary,
            PointerButton::Secondary,
            PointerButton::Middle
        ]
    );
    assert_eq!(driver.status_menus_opened(), 0);
}

fn status_menu(pinged: Rc<Cell<u32>>, enabled: Signal<bool>) -> Menu {
    Menu::new("")
        .item(MenuItem::new("Ping", move || pinged.set(pinged.get() + 1)).enabled(enabled))
        .separator()
        .item(MenuItem::role(MenuRole::Quit))
}

#[test]
fn a_status_item_menu_opens_on_click_and_reports_its_choice() {
    let _serial = serial();
    let pinged = Rc::new(Cell::new(0));
    let clicked = Rc::new(Cell::new(false));
    let (p, c) = (pinged.clone(), clicked.clone());
    let mut driver = start(app_with(move || {
        let c = c.clone();
        StatusItem::new("Menu")
            .menu(status_menu(p.clone(), signal(true)))
            .on_click(move |_| c.set(true))
    }));
    let id = only_item(&driver);
    driver.respond_to_next_status_menu(Some(&["Ping"]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.status_menus_opened(), 1);
    assert_eq!(pinged.get(), 1, "the chosen item ran its handler");
    assert!(!clicked.get(), "an item with a menu reports no click");

    // The right button opens it too, as the shell's context menu.
    driver.respond_to_next_status_menu(Some(&["Ping"]));
    driver
        .click_status_item(id, PointerButton::Secondary)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(pinged.get(), 2);

    // Dismissed: nothing runs.
    driver.respond_to_next_status_menu(None);
    driver
        .click_status_item(id, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.status_menus_opened(), 3);
    assert_eq!(pinged.get(), 2);
    assert!(!driver.is_stopped());
}

#[test]
fn a_disabled_status_menu_item_cannot_be_chosen_until_enabled() {
    let _serial = serial();
    let pinged = Rc::new(Cell::new(0));
    let p = pinged.clone();
    let on = signal(false);
    let app = App::new()
        .status_item(move || StatusItem::new("Menu").menu(status_menu(p.clone(), on)))
        .window(Window::new("Host", move || {
            Button::new("Enable").on_click(move || on.set(true)).into()
        }));
    let mut driver = start(app);
    let id = only_item(&driver);
    driver.respond_to_next_status_menu(Some(&["Ping"]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(pinged.get(), 0, "a disabled item is not chosen");
    // `SetMenuItemState` reaches the status menu's stored item.
    click(&mut driver, "Enable");
    driver.respond_to_next_status_menu(Some(&["Ping"]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(pinged.get(), 1, "enabled through SetMenuItemState");
}

#[test]
fn a_rebuilt_status_item_updates_the_same_icon() {
    let _serial = serial();
    let n = signal(0u32);
    let app = App::new()
        .status_item(move || StatusItem::new(format!("{} running", n.get())).icon(Icon::Play))
        .window(Window::new("Host", move || {
            Button::new("Start three").on_click(move || n.set(3)).into()
        }));
    let mut driver = start(app);
    let id = only_item(&driver);
    let target = |d: &Win32TestDriver| super::tray::callback_target(&d.session().shared, id);
    let before = target(&driver).expect("an icon");
    assert_eq!(driver.status_item(id).unwrap().tooltip, "0 running");
    click(&mut driver, "Start three");
    assert_eq!(only_item(&driver), id);
    assert_eq!(
        target(&driver),
        Some(before),
        "an update keeps the shell's icon (its place in the notification area)"
    );
    let item = driver.status_item(id).unwrap();
    assert_eq!(item.tooltip, "3 running");
    assert!(item.registered);
}

#[test]
fn dropping_the_driver_removes_its_status_items() {
    let _serial = serial();
    let (owner, icon) = {
        let driver = start(app_with(|| StatusItem::new("Gone soon")));
        let id = only_item(&driver);
        let (owner, icon, _) =
            super::tray::callback_target(&driver.session().shared, id).expect("an icon");
        (owner, icon)
    };
    assert!(
        !super::tray::shell_has_icon(owner, icon),
        "the icon outlived its driver"
    );
}

// ---------------------------------------------------------------------------
// The activation policy
// ---------------------------------------------------------------------------

#[test]
fn an_accessory_app_has_no_taskbar_button() {
    let _serial = serial();
    let driver = start(
        App::new()
            .activation_policy(ActivationPolicy::Accessory)
            .status_item(|| StatusItem::new("Tray first"))
            .window(Window::new("Companion", || Text::new("here").into())),
    );
    assert_eq!(driver.has_taskbar_presence(WINDOW), Some(false));
    // The window keeps its caption buttons.
    let hwnd = driver.window_hwnd(WINDOW).unwrap();
    // SAFETY: plain query on a live window.
    let style = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWL_STYLE,
        )
    } as u32;
    assert_ne!(
        style & windows::Win32::UI::WindowsAndMessaging::WS_SYSMENU.0,
        0
    );
}

#[test]
fn a_regular_app_has_a_taskbar_button() {
    let _serial = serial();
    let driver = start(App::new().window(Window::new("Plain", || Text::new("here").into())));
    assert_eq!(driver.has_taskbar_presence(WINDOW), Some(true));
}

// ---------------------------------------------------------------------------
// Activation and WindowHandle::focus
// ---------------------------------------------------------------------------

/// The window in the foreground of the desktop.
pub(super) fn foreground() -> HWND {
    // SAFETY: a plain query.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
}

fn choose(driver: &mut Win32TestDriver, title: &str) {
    let id = only_item(driver);
    driver.respond_to_next_status_menu(Some(&[title]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
}

/// A tray app's windows come to the front: one it opens from its status
/// menu, and an earlier one, minimised, that `WindowHandle::focus` asks
/// for.
#[test]
fn an_accessory_apps_windows_come_to_the_front_when_opened_or_focused() {
    let _serial = serial();
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, ShowWindow, SW_MINIMIZE};
    let handles: Rc<RefCell<Vec<aluminium_core::runtime::WindowHandle>>> = Rc::default();
    let mut driver = start(
        App::new()
            .activation_policy(ActivationPolicy::Accessory)
            .quit_on_last_window_closed(false)
            .status_item(move || {
                let (open, focus) = (handles.clone(), handles.clone());
                StatusItem::new("App").menu(
                    Menu::new("")
                        .item(MenuItem::new("New Window", move || {
                            let n = open.borrow().len() + 1;
                            let window = aluminium_core::runtime::open_window(Window::new(
                                format!("Window {n}"),
                                || Text::new("hi").into(),
                            ));
                            open.borrow_mut().push(window);
                        }))
                        .item(MenuItem::new("Show First", move || {
                            focus.borrow()[0].focus()
                        })),
                )
            }),
    );
    choose(&mut driver, "New Window");
    let first = driver.window_hwnd(WindowId(1)).expect("window 1");
    assert_eq!(foreground(), first, "the opened window is in front");
    choose(&mut driver, "New Window");
    let second = driver.window_hwnd(WindowId(2)).expect("window 2");
    assert_eq!(foreground(), second);

    // SAFETY: plain calls on a live window of this thread.
    unsafe {
        let _ = ShowWindow(first, SW_MINIMIZE);
        assert!(IsIconic(first).as_bool());
    }
    choose(&mut driver, "Show First");
    // SAFETY: a plain query.
    assert!(!unsafe { IsIconic(first) }.as_bool(), "restored");
    assert_eq!(
        foreground(),
        first,
        "WindowHandle::focus brings it to front"
    );
}

/// A window that holds the foreground from a thread of its own, as another
/// part of the process would, until dropped.
pub(super) struct Holder {
    pub(super) hwnd: HWND,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Holder {
    pub(super) fn start() -> Holder {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, SetForegroundWindow,
            MSG, WM_APP, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        };
        let (up, created) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            // SAFETY: a plain window of a system class, used and destroyed
            // on this thread.
            unsafe {
                let hwnd = CreateWindowExW(
                    Default::default(),
                    windows::core::w!("STATIC"),
                    windows::core::w!("Holder"),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    40,
                    40,
                    200,
                    120,
                    None,
                    None,
                    None,
                    None,
                )
                .expect("the holder window");
                let _ = SetForegroundWindow(hwnd);
                up.send(hwnd.0 as isize).unwrap();
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() && msg.message != WM_APP {
                    DispatchMessageW(&msg);
                }
                let _ = DestroyWindow(hwnd);
            }
        });
        Holder {
            hwnd: HWND(created.recv().expect("the holder window") as *mut _),
            thread: Some(thread),
        }
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
        // SAFETY: a post; any handle is accepted.
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_APP, WPARAM(0), LPARAM(0));
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A tray app opens a window from posted work while a window of another
/// thread has the foreground: showing it is not enough, the app asks for
/// the foreground.
#[test]
fn an_accessory_apps_new_window_takes_the_foreground_from_another_thread() {
    let _serial = serial();
    let mut driver = start(
        App::new()
            .activation_policy(ActivationPolicy::Accessory)
            .quit_on_last_window_closed(false)
            .status_item(|| StatusItem::new("App")),
    );
    let holder = Holder::start();
    driver.pump(SETTLE);
    assert_eq!(foreground(), holder.hwnd, "the other thread is in front");
    let handle = driver.session().shared.core.handle();
    handle
        .run_on_ui(|| {
            aluminium_core::runtime::open_window(Window::new("Later", || Text::new("hi").into()));
        })
        .unwrap();
    driver.pump(SETTLE);
    let opened = driver.window_hwnd(WINDOW).expect("the window");
    assert_eq!(foreground(), opened, "the opened window is in front");
}

/// A background app never takes the foreground: not by opening a window,
/// not by focusing it. The window is shown.
#[test]
fn a_prohibited_app_never_takes_the_foreground() {
    let _serial = serial();
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    let before = start(App::new().window(Window::new("Front", || Text::new("front").into())));
    let front = before.window_hwnd(WINDOW).unwrap();
    // SAFETY: a plain call on a live window of this thread.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(front);
    }
    assert_eq!(foreground(), front);
    let mut driver = start(
        App::new()
            .activation_policy(ActivationPolicy::Prohibited)
            .quit_on_last_window_closed(false)
            .on_start(|_| {
                aluminium_core::runtime::open_window(Window::new("Background", || {
                    Text::new("hi").into()
                }))
                .focus();
            }),
    );
    driver.pump(SETTLE);
    let background = driver.window_hwnd(WINDOW).expect("the window");
    // SAFETY: a plain query.
    assert!(unsafe { IsWindowVisible(background) }.as_bool());
    assert_eq!(
        foreground(),
        front,
        "the background app took the foreground"
    );
    assert_eq!(driver.has_taskbar_presence(WINDOW), Some(false));
}

// ---------------------------------------------------------------------------
// The status menu while it is open, and while an alert is up
// ---------------------------------------------------------------------------

/// The open menu is a snapshot: an item disabled meanwhile still reads
/// enabled, so choosing it runs it. The next opening shows it disabled.
#[test]
fn a_status_menu_item_disabled_while_the_menu_is_open_still_runs() {
    let _serial = serial();
    let pinged = Rc::new(Cell::new(0));
    let (p, on) = (pinged.clone(), signal(true));
    let mut driver = start(app_with(move || {
        StatusItem::new("Menu").menu(status_menu(p.clone(), on))
    }));
    let set = driver.core().handle().setter(&on);
    let applied = Arc::new(AtomicBool::new(false));
    let (seen, probe, id) = (applied.clone(), UiProbe::new(&driver), only_item(&driver));
    super::driver_menus::before_next_menu_answer(move || {
        set.set(false);
        let off = probe.wait(move |s| super::tray::menu_item_enabled(s, id, "Ping") == Some(false));
        seen.store(off, SeqCst);
    });
    choose(&mut driver, "Ping");
    assert!(applied.load(SeqCst), "disabled before the answer");
    assert_eq!(pinged.get(), 1);
    choose(&mut driver, "Ping");
    assert_eq!(pinged.get(), 1, "disabled the next time the menu opens");
}

/// The status menu's signal changes while the menu is open: the open menu
/// is the snapshot the user sees, and the item they choose runs its own
/// handler. The next opening shows the new menu.
#[test]
fn a_status_menu_changed_while_open_runs_the_item_the_user_saw() {
    let _serial = serial();
    let running = signal(false);
    let ran: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let log = ran.clone();
    let mut driver = start(app_with(move || {
        let titles: &[&'static str] = if running.get() {
            &["Stop", "Copy URL"]
        } else {
            &["Start"]
        };
        let mut menu = Menu::new("");
        for &title in titles {
            let log = log.clone();
            menu = menu.item(MenuItem::new(title, move || log.borrow_mut().push(title)));
        }
        StatusItem::new("Appliance").menu(menu)
    }));
    let set = driver.session().shared.core.handle().setter(&running);
    // The change arrives from another thread once the menu is on screen;
    // the menu's own loop delivers it, and the menu is answered only once
    // the tray holds the new one.
    let applied = Arc::new(AtomicBool::new(false));
    let (seen, probe, id) = (applied.clone(), UiProbe::new(&driver), only_item(&driver));
    super::driver_menus::before_next_menu_answer(move || {
        set.set(true);
        let new = probe.wait(move |s| super::tray::menu_titles(s, id) == ["Stop", "Copy URL"]);
        seen.store(new, SeqCst);
    });
    choose(&mut driver, "Start");
    assert!(
        applied.load(SeqCst),
        "the new menu arrived before the answer"
    );
    assert_eq!(*ran.borrow(), ["Start"], "the item the user saw ran");
    choose(&mut driver, "Copy URL");
    assert_eq!(*ran.borrow(), ["Start", "Copy URL"]);
}

/// A status menu held open while its signal changes more often than the core
/// keeps earlier menus: the item the user sees still runs its own handler.
#[test]
fn a_status_menu_held_open_through_many_rebuilds_runs_the_item_seen() {
    let _serial = serial();
    const REBUILDS: u32 = 40;
    let jobs = signal(0u32);
    let ran: Rc<RefCell<Vec<u32>>> = Rc::default();
    let log = ran.clone();
    let mut driver = start(app_with(move || {
        let (n, log) = (jobs.get(), log.clone());
        StatusItem::new("Appliance").menu(
            Menu::new("").item(MenuItem::new(format!("Stop job {n}"), move || {
                log.borrow_mut().push(n)
            })),
        )
    }));
    let set = driver.session().shared.core.handle().setter(&jobs);
    let applied = Arc::new(AtomicBool::new(false));
    let (seen, probe, id) = (applied.clone(), UiProbe::new(&driver), only_item(&driver));
    super::driver_menus::before_next_menu_answer(move || {
        // One batch each: the next is sent once this one is in the tray.
        let all = (1..=REBUILDS).all(|n| {
            set.set(n);
            probe.wait(move |s| super::tray::menu_titles(s, id) == [format!("Stop job {n}")])
        });
        seen.store(all, SeqCst);
    });
    choose(&mut driver, "Stop job 0");
    assert!(applied.load(SeqCst), "every rebuild arrived");
    assert_eq!(*ran.borrow(), [0], "the item the user saw ran");
    choose(&mut driver, &format!("Stop job {REBUILDS}"));
    assert_eq!(*ran.borrow(), [0, REBUILDS]);
}

/// A status item removed while its menu is open takes the menu and its
/// commands with it.
#[test]
fn a_choice_from_a_removed_status_items_menu_runs_nothing() {
    let _serial = serial();
    let ran = Rc::new(Cell::new(0));
    let count = ran.clone();
    let mut driver = start(app_with(move || {
        let count = count.clone();
        StatusItem::new("Appliance")
            .menu(Menu::new("").item(MenuItem::new("Stop", move || count.set(count.get() + 1))))
    }));
    choose(&mut driver, "Stop");
    assert_eq!(ran.get(), 1, "the choice runs while the item is there");
    let removed = Arc::new(AtomicBool::new(false));
    let (seen, probe, id) = (removed.clone(), UiProbe::new(&driver), only_item(&driver));
    super::driver_menus::before_next_menu_answer(move || {
        // As `SetStatusItem` with no item does when its batch applies.
        let _ = probe.ask(move |s| super::tray::set_status_item(&s.shell.shared, id, None));
        let gone = probe.wait(|s| super::tray::ids(s).is_empty());
        let closed = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            super::driver_menus::popup_menus().is_empty()
        });
        seen.store(gone && closed, SeqCst);
    });
    choose(&mut driver, "Stop");
    assert!(removed.load(SeqCst), "the item's menu stayed open");
    assert_eq!(ran.get(), 1, "the removed item's command ran");
}

/// An alert with no window (asked for from the status menu) is app-modal:
/// the app's window is disabled while it is up. The status menu is not: it
/// opens over the alert and its choice runs.
#[test]
fn the_status_menu_works_while_an_alert_with_no_window_is_up() {
    let _serial = serial();
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    let copied = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let answers: Rc<RefCell<Vec<Option<usize>>>> = Rc::default();
    let (c, a) = (copied.clone(), answers.clone());
    let mut driver = start(app_with(move || {
        let (c, a) = (c.clone(), a.clone());
        StatusItem::new("Appliance").menu(
            Menu::new("")
                .item(MenuItem::new("Stop…", move || {
                    let a = a.clone();
                    aluminium_core::show_alert(
                        AlertOptions::new("Stop the appliance?")
                            .button(AlertButton::new("Stop").role(ButtonRole::Destructive))
                            .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                        move |button| a.borrow_mut().push(button),
                    );
                }))
                .item(MenuItem::new("Copy URL", move || {
                    c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                })),
        )
    }));
    let host = driver.window_hwnd(WINDOW).unwrap();
    let id = only_item(&driver);
    let (owner, icon, message) =
        super::tray::callback_target(&driver.session().shared, id).expect("an icon");
    driver.leave_unarmed_dialogs_open();
    driver.respond_to_next_status_menu(Some(&["Stop…"]));
    driver.respond_to_next_status_menu(Some(&["Copy URL"]));
    let (host_raw, owner_raw) = (host.0 as isize, owner.0 as isize);
    let count = copied.clone();
    let helper = std::thread::spawn(move || {
        let (host, owner) = (HWND(host_raw as *mut _), HWND(owner_raw as *mut _));
        let wait = |done: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline && !done() {
                std::thread::sleep(Duration::from_millis(50));
            }
            done()
        };
        let alert = || super::dialogs::find_dialog(0, "Stop the appliance?");
        let up = wait(&|| alert().is_some());
        std::thread::sleep(Duration::from_millis(300));
        // SAFETY: plain queries and posts, which accept any handle.
        unsafe {
            let enabled = IsWindowEnabled(host).as_bool();
            // The shell's click (NIN_SELECT) on the icon.
            let _ = PostMessageW(
                Some(owner),
                message,
                WPARAM(0),
                LPARAM(((icon << 16) | 0x0400) as isize),
            );
            let chosen = wait(&|| count.load(std::sync::atomic::Ordering::SeqCst) == 1);
            let still_up = alert().is_some();
            if let Some(alert) = alert() {
                let _ = PostMessageW(Some(alert), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            (up, enabled, chosen, still_up)
        }
    });
    driver
        .click_status_item(id, PointerButton::Primary)
        .unwrap();
    let (up, enabled, chosen, still_up) = super::tests::pump_until_joined(&mut driver, helper);
    assert!(up, "the alert opened");
    assert!(!enabled, "the app's window is blocked");
    assert!(chosen, "the status menu's choice ran with the alert up");
    assert!(still_up, "the alert stayed up meanwhile");
    assert_eq!(*answers.borrow(), [Some(1)], "closing answers Cancel");
    // SAFETY: a plain query.
    assert!(unsafe { IsWindowEnabled(host) }.as_bool(), "enabled again");
}

// ---------------------------------------------------------------------------
// Quitting
// ---------------------------------------------------------------------------

#[test]
fn a_quit_request_honours_a_window_veto() {
    let _serial = serial();
    let allow = Rc::new(Cell::new(false));
    let a = allow.clone();
    let mut driver = start(App::new().window(Window::new("Unsaved", move || {
        let a = a.clone();
        on_close_requested(move || {
            if a.get() {
                CloseDecision::Close
            } else {
                CloseDecision::Cancel
            }
        });
        Text::new("draft").into()
    })));
    assert!(!driver.simulate_quit_request().expect("quit request"));
    assert!(!driver.is_stopped());
    assert_eq!(driver.windows(), [WINDOW], "the vetoing window stays");
    allow.set(true);
    assert!(driver.simulate_quit_request().expect("quit request"));
    assert!(driver.is_stopped());
    assert!(driver.windows().is_empty());
}

/// The core is told `QuitRequested` once, not a close request per window.
#[test]
fn a_quit_request_reaches_the_core_as_quit_requested() {
    let _serial = serial();
    let mut driver = start(
        App::new()
            .window(Window::new("One", || Text::new("1").into()))
            .window(Window::new("Two", || Text::new("2").into())),
    );
    assert!(driver.simulate_quit_request().unwrap());
    let events = driver.take_events();
    let quits = events
        .iter()
        .filter(|e| matches!(e, Event::QuitRequested))
        .count();
    assert_eq!(quits, 1, "{events:?}");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::WindowCloseRequested { .. })),
        "never both: {events:?}"
    );
}

/// With `quit_on_last_window_closed(false)` and no windows, a platform quit
/// still quits: the core ends `QuitRequested`'s batch with `Quit`.
#[test]
fn a_quit_request_quits_an_app_that_runs_without_windows() {
    let _serial = serial();
    let mut driver = start(
        App::new()
            .status_item(|| StatusItem::new("Windowless"))
            .window(Window::new("Last", || {
                quit_on_last_window_closed(false);
                Text::new("closing").into()
            })),
    );
    driver.request_window_close(WINDOW).expect("close");
    driver.pump(SETTLE);
    assert!(driver.windows().is_empty());
    assert!(!driver.is_stopped(), "the app runs on without windows");
    assert_eq!(driver.status_items().len(), 1, "with its status item");
    assert!(driver.simulate_quit_request().expect("quit request"));
    assert!(driver.is_stopped());
}

#[test]
fn the_status_menu_quit_item_quits_through_the_core() {
    let _serial = serial();
    let closed = Rc::new(Cell::new(false));
    let c = closed.clone();
    let mut driver = start(
        App::new()
            .status_item(|| {
                StatusItem::new("Menu").menu(Menu::new("").item(MenuItem::role(MenuRole::Quit)))
            })
            .window(Window::new("Doc", move || {
                let c = c.clone();
                on_close_requested(move || {
                    c.set(true);
                    CloseDecision::Close
                });
                Text::new("doc").into()
            })),
    );
    let id = only_item(&driver);
    driver.respond_to_next_status_menu(Some(&["Quit"]));
    driver
        .click_status_item(id, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    assert!(closed.get(), "the window was asked to close");
    assert!(driver.is_stopped(), "the core quit");
}

const SCENARIO: &str = "ALUMINIUM_WIN32_SCENARIO";

/// An app with a status item and no window, run by the real message loop
/// (`win32::run`, what `App::run_with` calls) in a child process: it
/// stays running with no window, and `request_quit` from a worker thread
/// (`UiHandle::request_quit`) ends it with `run` returning `Ok`.
#[test]
fn a_windowless_tray_only_app_runs_until_request_quit() {
    if std::env::var(SCENARIO).as_deref() == Ok("windowless-tray") {
        std::process::exit(windowless_tray());
    }
    let _serial = serial();
    let name = concat!(
        module_path!(),
        "::a_windowless_tray_only_app_runs_until_request_quit"
    );
    let name = name.split_once("::").map_or(name, |(_, rest)| rest);
    let started = Instant::now();
    let mut child = Command::new(std::env::current_exe().expect("the test binary"))
        .args([name, "--exact", "--nocapture", "--test-threads=1"])
        .env(SCENARIO, "windowless-tray")
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("start the scenario");
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        if started.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            panic!("the windowless app was still running 30 s after it started");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "the scenario exited with {status}");
    assert!(
        started.elapsed() >= Duration::from_millis(1500),
        "it ran until asked to quit"
    );
}

/// The child's side: 0 when the app ran windowless until `request_quit`.
fn windowless_tray() -> i32 {
    let core = UiCore::new(
        App::new()
            .activation_policy(ActivationPolicy::Accessory)
            .status_item(|| StatusItem::new("Tray only").icon(Icon::Cloud)),
    );
    let handle = core.handle();
    let worker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        if !handle.is_open() {
            eprintln!("the windowless app had stopped before it was asked to quit");
            return false;
        }
        handle.request_quit().is_ok()
    });
    let result = super::run(core);
    let asked = worker.join().unwrap_or(false);
    match (result, asked) {
        (Ok(()), true) => 0,
        (Ok(()), false) => 3,
        (Err(e), _) => {
            eprintln!("run failed: {e:?}");
            4
        }
    }
}

// ---------------------------------------------------------------------------
// The clipboard and URLs
// ---------------------------------------------------------------------------

#[test]
fn clipboard_text_goes_to_the_drivers_own_clipboard() {
    let _serial = serial();
    let mut driver = start(App::new().window(Window::new("Copy", || {
        Button::new("Copy")
            .on_click(|| {
                assert!(set_clipboard_text("vm-42 ✓"));
            })
            .into()
    })));
    assert_eq!(driver.clipboard_text().expect("readback"), None);
    click(&mut driver, "Copy");
    assert_eq!(
        driver.clipboard_text().expect("readback").as_deref(),
        Some("vm-42 ✓")
    );
}

/// `on_start` runs in the initial batch: its clipboard write and URL go to
/// the driver's stubs too, never the user's clipboard or browser.
#[test]
fn clipboard_and_urls_from_on_start_are_stubbed() {
    let _serial = serial();
    let driver = start(
        App::new()
            .on_start(|_| {
                assert!(set_clipboard_text("from on_start"));
                assert!(open_url("https://example.invalid/from-on-start"));
            })
            .window(Window::new("Start", || Text::new("started").into())),
    );
    assert_eq!(
        driver.clipboard_text().expect("readback").as_deref(),
        Some("from on_start"),
        "the initial batch's write went to the stub"
    );
    assert_eq!(
        driver.opened_urls(),
        ["https://example.invalid/from-on-start"],
        "the initial batch's URL was recorded, not opened"
    );
}

/// The real clipboard (CF_UNICODETEXT), only with
/// `ALUMINIUM_TEST_SYSTEM_CLIPBOARD=1`: it replaces what the clipboard
/// holds, so it runs only where that is wanted (a disposable runner).
#[test]
fn clipboard_text_reaches_the_system_clipboard() {
    if std::env::var("ALUMINIUM_TEST_SYSTEM_CLIPBOARD").as_deref() != Ok("1") {
        eprintln!("skipped: set ALUMINIUM_TEST_SYSTEM_CLIPBOARD=1 to write the real clipboard");
        return;
    }
    let _serial = serial();
    let text = format!("aluminium clipboard {}", std::process::id());
    let t = text.clone();
    let mut driver = start(App::new().window(Window::new("Copy", move || {
        let t = t.clone();
        Button::new("Copy")
            .on_click(move || {
                assert!(set_clipboard_text(t.clone()));
            })
            .into()
    })));
    driver.use_system_clipboard();
    click(&mut driver, "Copy");
    assert_eq!(
        driver.read_clipboard().expect("CF_UNICODETEXT").as_deref(),
        Some(text.as_str())
    );
}

#[test]
fn open_url_is_recorded_not_opened_and_resolves_a_handler() {
    let _serial = serial();
    let mut driver = start(App::new().window(Window::new("Open", || {
        Button::new("Docs")
            .on_click(|| {
                assert!(open_url("https://example.com/docs?q=a%20b"));
            })
            .into()
    })));
    click(&mut driver, "Docs");
    assert_eq!(driver.opened_urls(), ["https://example.com/docs?q=a%20b"]);
    // The real path hands the same string to `ShellExecuteW`; the shell's
    // association for its scheme names the program, opening nothing.
    assert!(Win32TestDriver::url_handler("https://example.com/").is_some());
    assert!(Win32TestDriver::url_handler("aluminium-no-such-scheme-5e://x").is_none());
}

// ---------------------------------------------------------------------------
// Popovers (the core's overlay, over surface button roles)
// ---------------------------------------------------------------------------

/// `id`'s frame in logical points from its window's client origin.
fn frame(driver: &Win32TestDriver, id: WidgetId) -> (f32, f32, f32, f32) {
    let hwnd = driver.hwnd(id).expect("a native window");
    let rect = screen_rect(hwnd);
    // SAFETY: plain queries on live windows; origin is valid for writes.
    let (origin, scale) = unsafe {
        let root: HWND = GetAncestor(hwnd, GA_ROOT);
        let mut origin = POINT::default();
        let _ = ClientToScreen(root, &mut origin);
        (origin, GetDpiForWindow(root) as f32 / 96.0)
    };
    (
        (rect.left - origin.x) as f32 / scale,
        (rect.top - origin.y) as f32 / scale,
        (rect.right - rect.left) as f32 / scale,
        (rect.bottom - rect.top) as f32 / scale,
    )
}

fn click_at(driver: &mut Win32TestDriver, x: f32, y: f32) {
    driver
        .pointer_down(WINDOW, (x, y), PointerButton::Primary, Modifiers::NONE)
        .expect("press");
    driver
        .pointer_up(WINDOW, (x, y), PointerButton::Primary, Modifiers::NONE)
        .expect("release");
    driver.pump(SETTLE);
}

fn press(driver: &mut Win32TestDriver, key: Key) {
    driver.key_press(WINDOW, key, Modifiers::NONE).expect("key");
    driver.pump(SETTLE);
}

fn popover_app(edge: Edge, dismissed: Rc<Cell<u32>>, at_bottom: bool) -> App {
    App::new().window(
        Window::new("Popover", move || {
            let anchor = FocusHandle::new();
            let a = anchor.clone();
            let dismissed = dismissed.clone();
            let button = Button::new("Info").focus_handle(&anchor).on_click(move || {
                let dismissed = dismissed.clone();
                Popover::new(|| Text::new("Details").into())
                    .anchor(&a)
                    .edge(edge)
                    .on_dismiss(move || dismissed.set(dismissed.get() + 1))
                    .show();
            });
            let column = Column::new().padding(20.0);
            if at_bottom {
                column.child(Spacer::new()).child(button).into()
            } else {
                column.child(button).child(Spacer::new()).into()
            }
        })
        .size(400.0, 300.0),
    )
}

fn details(driver: &Win32TestDriver) -> Option<WidgetId> {
    driver.widgets().into_iter().find(|&id| {
        driver
            .snapshot(id)
            .is_some_and(|s| s.kind == WidgetKind::Label && s.text.as_deref() == Some("Details"))
    })
}

#[test]
fn a_popover_shows_on_its_preferred_edge_and_a_click_outside_dismisses_it() {
    let _serial = serial();
    let dismissed = Rc::new(Cell::new(0));
    let mut driver = start(popover_app(Edge::Bottom, dismissed.clone(), false));
    click(&mut driver, "Info");
    let info = button_named(&driver, "Info");
    let a = frame(&driver, info);
    let d = frame(&driver, details(&driver).expect("popover shown"));
    assert!(d.1 >= a.1 + a.3, "{d:?} below the anchor {a:?}");
    // The panel is above the window's content: a click elsewhere lands on
    // the scrim, and dismisses.
    click_at(&mut driver, 300.0, 240.0);
    assert!(details(&driver).is_none(), "dismissed by the click outside");
    assert_eq!(dismissed.get(), 1);
    // The scrim went with it: the anchor takes clicks again.
    click_at(&mut driver, a.0 + 4.0, a.1 + 4.0);
    assert!(details(&driver).is_some(), "the anchor opened it again");
    press(&mut driver, Key::Escape);
    assert!(details(&driver).is_none());
    assert_eq!(dismissed.get(), 2, "Escape dismissed it once");
}

/// A press on the label or the panel's padding is the panel's: it is not one
/// on the scrim beneath.
#[test]
fn a_press_in_a_popover_beside_its_controls_leaves_it_open() {
    let _serial = serial();
    let dismissed = Rc::new(Cell::new(0));
    let mut driver = start(popover_app(Edge::Bottom, dismissed.clone(), false));
    click(&mut driver, "Info");
    let d = frame(&driver, details(&driver).expect("popover shown"));
    for (x, y) in [(d.0 + 5.0, d.1 + 5.0), (d.0 - 4.0, d.1 - 4.0)] {
        click_at(&mut driver, x, y);
        assert!(details(&driver).is_some(), "pressed at {x},{y}");
    }
    assert_eq!(dismissed.get(), 0);
    click_at(&mut driver, 300.0, 240.0);
    assert_eq!(dismissed.get(), 1);
}

#[test]
fn a_popover_without_room_below_flips_above_its_anchor() {
    let _serial = serial();
    let mut driver = start(popover_app(Edge::Bottom, Rc::default(), true));
    click(&mut driver, "Info");
    let a = frame(&driver, button_named(&driver, "Info"));
    let d = frame(&driver, details(&driver).expect("popover shown"));
    assert!(d.1 + d.3 <= a.1, "{d:?} above the anchor {a:?}");
}

#[test]
fn escape_from_a_text_field_in_a_popover_dismisses_it_once_and_nothing_else() {
    let _serial = serial();
    let (dismissed, cancelled) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (d, c) = (dismissed.clone(), cancelled.clone());
    let app = App::new().window(
        Window::new("Popover", move || {
            let anchor = FocusHandle::new();
            let a = anchor.clone();
            let (dismissed, cancelled) = (d.clone(), c.clone());
            Column::new()
                .padding(20.0)
                .child(Button::new("Edit").focus_handle(&anchor).on_click(move || {
                    let dismissed = dismissed.clone();
                    Popover::new(|| TextInput::new().into())
                        .anchor(&a)
                        .on_dismiss(move || dismissed.set(dismissed.get() + 1))
                        .show();
                }))
                .child(
                    Button::new("Cancel")
                        .role(ButtonRole::Cancel)
                        .on_click(move || cancelled.set(cancelled.get() + 1)),
                )
                .into()
        })
        .size(400.0, 300.0),
    );
    let mut driver = start(app);
    click(&mut driver, "Edit");
    let field = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    press(&mut driver, Key::Escape);
    assert!(
        driver
            .widgets()
            .into_iter()
            .all(|id| driver.snapshot(id).map(|s| s.kind) != Some(WidgetKind::TextInput)),
        "dismissed"
    );
    assert_eq!((dismissed.get(), cancelled.get()), (1, 0));
    // With the popover gone, Escape is the window's again.
    press(&mut driver, Key::Escape);
    assert_eq!((dismissed.get(), cancelled.get()), (1, 1));
}

/// Return goes to the first with the Default role, a surface or a button, and
/// skips one that is hidden or disabled.
#[test]
fn return_skips_a_hidden_or_disabled_default_role_surface() {
    let _serial = serial();
    let (surface, button) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (s, b) = (surface.clone(), button.clone());
    // The last of them: it never has Return.
    let later = Rc::new(Cell::new(0));
    let l = later.clone();
    let app = App::new().window(
        Window::new("Roles", move || {
            let (s, b, l) = (s.clone(), b.clone(), l.clone());
            Column::new()
                .padding(20.0)
                .child(
                    Surface::new()
                        .width(80.0)
                        .height(30.0)
                        .on_click(move || s.set(s.get() + 1)),
                )
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(move || b.set(b.get() + 1)),
                )
                .child(
                    Surface::new()
                        .width(70.0)
                        .height(30.0)
                        .on_click(move || l.set(l.get() + 1))
                        .button_role(ButtonRole::Default),
                )
                .into()
        })
        .size(300.0, 200.0),
    );
    let mut driver = start(app);
    let target = driver
        .widgets()
        .into_iter()
        .find(|&id| {
            driver.snapshot(id).is_some_and(|s| {
                s.kind == WidgetKind::Surface && s.frame.width == 80.0 && s.frame.height == 30.0
            })
        })
        .expect("the clickable surface");
    // Only the popover's scrim takes a role through the public API
    // (Cancel); the Default role is sent here as the core would send it.
    driver
        .apply_mutations(vec![Mutation::SetProp {
            id: target,
            prop: Prop::ButtonRole(ButtonRole::Default),
        }])
        .unwrap();
    press(&mut driver, Key::Enter);
    assert_eq!((surface.get(), button.get()), (1, 0), "the surface first");
    // Hidden as the core hides it (clicking a push button would leave it
    // focused, and a focused push button takes Return itself).
    driver
        .apply_mutations(vec![Mutation::SetProp {
            id: target,
            prop: Prop::Hidden(true),
        }])
        .unwrap();
    driver.pump(SETTLE);
    press(&mut driver, Key::Enter);
    assert_eq!(
        (surface.get(), button.get()),
        (1, 1),
        "a hidden surface is skipped"
    );
    driver
        .apply_mutations(vec![
            Mutation::SetProp {
                id: target,
                prop: Prop::Hidden(false),
            },
            Mutation::SetProp {
                id: target,
                prop: Prop::Enabled(false),
            },
        ])
        .unwrap();
    driver.pump(SETTLE);
    press(&mut driver, Key::Enter);
    assert_eq!(
        (surface.get(), button.get()),
        (1, 2),
        "a disabled surface is skipped"
    );
    assert_eq!(later.get(), 0, "the last one");
}

#[test]
fn an_open_popover_follows_its_anchor_when_the_window_resizes() {
    let _serial = serial();
    let app = App::new().window(
        Window::new("Resize", || {
            let anchor = FocusHandle::new();
            let a = anchor.clone();
            Row::new()
                .child(Spacer::new())
                .child(Button::new("More").focus_handle(&anchor).on_click(move || {
                    Popover::new(|| Text::new("Details").into())
                        .anchor(&a)
                        .show();
                }))
                .into()
        })
        .size(400.0, 300.0),
    );
    let mut driver = start(app);
    click(&mut driver, "More");
    let more = button_named(&driver, "More");
    let offset = |driver: &Win32TestDriver| {
        let (a, p) = (
            frame(driver, more),
            frame(driver, details(driver).expect("open")),
        );
        (p.0 + p.2) - (a.0 + a.2)
    };
    let before = offset(&driver);
    let anchor_before = frame(&driver, more).0;
    driver.resize_window(WINDOW, 600.0, 300.0).expect("resize");
    driver.pump(SETTLE);
    assert!(
        frame(&driver, more).0 > anchor_before + 150.0,
        "the anchor moved right"
    );
    assert!(
        (offset(&driver) - before).abs() <= 1.0,
        "the popover kept its place next to the anchor: {} vs {before}",
        offset(&driver)
    );
}

/// A status item's handler has no window: `Popover::show()` there opens
/// the item's popover as a small window of its own (phase 5b-7), and the
/// app runs on.
#[test]
fn a_popover_shown_from_a_status_item_click_opens_its_own_window() {
    let _serial = serial();
    let shown = Rc::new(Cell::new(None::<bool>));
    let s = shown.clone();
    let mut driver = start(app_with(move || {
        let s = s.clone();
        StatusItem::new("Pop").on_click(move |_| {
            let handle = Popover::new(|| Text::new("Details").into()).show();
            s.set(Some(handle.is_open()));
        })
    }));
    driver
        .click_status_item(only_item(&driver), PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    assert_eq!(shown.get(), Some(true), "an open handle");
    assert!(details(&driver).is_some(), "its content is shown");
    assert!(!driver.is_stopped());
    assert!(
        driver.take_error().is_none(),
        "no panic reached the backend"
    );
}

/// The popover window of status item `id`'s click, once shown, and its
/// visible frame in screen pixels.
fn status_popover_window(driver: &Win32TestDriver) -> Option<(WindowId, HWND)> {
    let id = driver.windows().into_iter().find(|w| *w != WINDOW)?;
    Some((id, driver.window_hwnd(id)?))
}

fn visible_frame(hwnd: HWND) -> windows::Win32::Foundation::RECT {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    let mut rect = windows::Win32::Foundation::RECT::default();
    // SAFETY: a live window of this thread; a local of the right size.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut _ as *mut std::ffi::c_void,
            std::mem::size_of_val(&rect) as u32,
        )
        .expect("the window's visible frame");
    }
    rect
}

/// The popover window hangs from the tray icon: its left edge at the
/// icon's, on the taskbar's side of it, inside the work area. Where the
/// shell does not say where the icon is (a runner without a notification
/// area), it is centred in the work area.
#[test]
fn a_status_items_popover_window_hangs_from_its_tray_icon() {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromRect, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::UI::Shell::{Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER};
    let _serial = serial();
    let mut driver = start(app_with(|| {
        StatusItem::new("Pop").on_click(|_| {
            Popover::new(|| Text::new("Details").into()).show();
        })
    }));
    let item = only_item(&driver);
    let icon = {
        let shared = &driver.session().shared;
        let (owner, uid, _) = super::tray::callback_target(shared, item).expect("the icon");
        let identifier = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: owner,
            uID: uid,
            ..Default::default()
        };
        // SAFETY: a local identifier of the right size, for our own icon.
        unsafe { Shell_NotifyIconGetRect(&identifier) }
            .ok()
            .filter(|r| r.right > r.left)
    };
    driver
        .click_status_item(item, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    let (_, hwnd) = status_popover_window(&driver).expect("the popover's window");
    let frame = visible_frame(hwnd);
    let monitor_info = |monitor| {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: a monitor handle and a local of the right size.
        assert!(unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool());
        info
    };
    match icon {
        Some(icon) => {
            // SAFETY: plain query.
            let info = monitor_info(unsafe { MonitorFromRect(&icon, MONITOR_DEFAULTTONEAREST) });
            let rect = |r: windows::Win32::Foundation::RECT| (r.left, r.top, r.right, r.bottom);
            let want = crate::logic::status_popover_origin(
                rect(icon),
                (frame.right - frame.left, frame.bottom - frame.top),
                rect(info.rcMonitor),
                rect(info.rcWork),
            );
            eprintln!("icon {icon:?}, work {:?}, frame {frame:?}", info.rcWork);
            assert_eq!((frame.left, frame.top), want, "at the icon");
            let work = info.rcWork;
            assert!(
                frame.left >= work.left
                    && frame.top >= work.top
                    && frame.right <= work.right
                    && frame.bottom <= work.bottom,
                "inside the work area {work:?}: {frame:?}"
            );
            assert!(
                frame.bottom <= icon.top || frame.top >= icon.bottom || {
                    frame.right <= icon.left || frame.left >= icon.right
                },
                "beside the icon, not over it: {frame:?} {icon:?}"
            );
        }
        None => {
            eprintln!("the shell gives no icon rectangle here: centred");
            // SAFETY: plain query.
            let work =
                monitor_info(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) }).rcWork;
            let centre = |a: i32, b: i32| (a + b) / 2;
            assert!((centre(frame.left, frame.right) - centre(work.left, work.right)).abs() <= 1);
            assert!((centre(frame.top, frame.bottom) - centre(work.top, work.bottom)).abs() <= 1);
        }
    }
}

/// The popover window closes when it loses activation (the default
/// dismissal); one the app dismisses itself (`Dismissal::Explicit`) stays.
/// The app runs on either way.
#[test]
fn a_status_items_popover_window_closes_when_it_loses_activation() {
    for explicit in [false, true] {
        let _serial = serial();
        let dismissed = Rc::new(Cell::new(0));
        let d = dismissed.clone();
        let mut driver = start(app_with(move || {
            let d = d.clone();
            StatusItem::new("Pop").on_click(move |_| {
                let d = d.clone();
                let mut popover = Popover::new(|| Text::new("Details").into())
                    .on_dismiss(move || d.set(d.get() + 1));
                if explicit {
                    popover = popover.dismissal(Dismissal::Explicit);
                }
                popover.show();
            })
        }));
        driver
            .click_status_item(only_item(&driver), PointerButton::Primary)
            .unwrap();
        driver.pump(SETTLE);
        let (_, popover) = status_popover_window(&driver).expect("the popover's window");
        super::driver_shell::activate_root(popover);
        driver.pump(SETTLE);
        assert!(
            status_popover_window(&driver).is_some(),
            "open while active"
        );
        // The app's other window takes the keyboard.
        super::driver_shell::activate_root(driver.window_hwnd(WINDOW).unwrap());
        driver.pump(SETTLE);
        if explicit {
            assert!(status_popover_window(&driver).is_some(), "explicit: stays");
            assert_eq!(dismissed.get(), 0);
        } else {
            assert!(status_popover_window(&driver).is_none(), "closed");
            assert_eq!(dismissed.get(), 1, "on_dismiss once");
        }
        assert!(!driver.is_stopped(), "the app runs on");
        assert!(driver.take_error().is_none());
    }
}

/// The highest signal slot 200 fresh signals reach (they are disposed at
/// once): with no leak, the same before and after any amount of work; each
/// signal leaked in between raises it by one. (The runtime keeps no public
/// count; a key prints as `SignalKey(<index>v<version>)`.)
fn signal_high_water() -> usize {
    use aluminium_core::reactive::{create_scope, dispose_scope};
    let (scope, keys) = create_scope(|| {
        (0..200)
            .map(|_| format!("{:?}", signal(0u8)))
            .collect::<Vec<_>>()
    });
    dispose_scope(scope);
    keys.iter()
        .filter_map(|k| {
            let digits: String = k
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            digits.parse().ok()
        })
        .max()
        .expect("signal keys")
}

/// 100 `Popover::show()` calls from a status item's handler, each closed
/// at once, leave no signal behind: each window's scope goes with it.
#[test]
fn a_hundred_windowless_popovers_leave_no_live_signal() {
    let _serial = serial();
    let mut driver = start(app_with(|| {
        StatusItem::new("Pop").on_click(|_| {
            let handle = Popover::new(|| Text::new("Details").into()).show();
            handle.close();
        })
    }));
    let id = only_item(&driver);
    // One round first, so whatever a click allocates for good is counted
    // before the baseline.
    driver
        .click_status_item(id, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    let before = signal_high_water();
    for _ in 0..100 {
        driver
            .click_status_item(id, PointerButton::Primary)
            .unwrap();
    }
    driver.pump(SETTLE);
    let after = signal_high_water();
    assert!(
        after < before + 20,
        "100 windowless popovers raised the signal high-water mark from {before} to {after}"
    );
    assert!(details(&driver).is_none());
}

super::tests::with_native_menus_too! {
    a_status_item_menu_opens_on_click_and_reports_its_choice,
    a_disabled_status_menu_item_cannot_be_chosen_until_enabled,
    an_accessory_apps_windows_come_to_the_front_when_opened_or_focused,
    a_status_menu_item_disabled_while_the_menu_is_open_still_runs,
    a_status_menu_changed_while_open_runs_the_item_the_user_saw,
    a_status_menu_held_open_through_many_rebuilds_runs_the_item_seen,
    a_choice_from_a_removed_status_items_menu_runs_nothing,
    the_status_menu_works_while_an_alert_with_no_window_is_up,
    the_status_menu_quit_item_quits_through_the_core,
}
