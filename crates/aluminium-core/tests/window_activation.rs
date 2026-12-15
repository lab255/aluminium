//! Wave 5, phase B2 (Appliance blockers): window frame autosave names,
//! `WindowHandle::focus`, status menus rebuilt while open, and the alert
//! modality rule, against the headless reference.

use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    ActivationPolicy, AlertBehavior, AlertButton, AlertOptions, ButtonRole, Event, NativeMenu,
    NativeMenuEntry, NativeMenuItem, WindowActivation, WindowId,
};
use aluminium_core::runtime::{open_window, WindowHandle};
use aluminium_core::{show_alert, StatusItem};
use std::cell::RefCell;
use std::rc::Rc;

// ---- frame autosave ----------------------------------------------------------

/// A window names its frame with `Window::autosave`; `CreateWindow` carries
/// the name, and a window without one carries none (so a backend never
/// restores a frame over its `size`).
#[test]
fn create_window_carries_the_apps_autosave_name_and_none_by_default() {
    let ui = HeadlessUi::new(
        App::new()
            .window(
                Window::new("Console", || Text::new("log").into())
                    .size(760.0, 460.0)
                    .autosave("console"),
            )
            .window(Window::new("Confirm", || Text::new("sure?").into()).size(380.0, 150.0)),
    );
    assert_eq!(ui.windows[&WindowId(1)].autosave, "console");
    assert_eq!(ui.windows[&WindowId(2)].autosave, "");
    assert_eq!(
        (
            ui.windows[&WindowId(2)].width,
            ui.windows[&WindowId(2)].height
        ),
        (380.0, 150.0)
    );
}

/// A backend that keeps no frames gets no name at all.
#[test]
fn a_backend_without_frame_autosave_gets_no_autosave_name() {
    let mut caps = headless_capabilities();
    caps.window_frame_autosave = false;
    let ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("Console", || Text::new("log").into()).autosave("console")),
        caps,
    );
    assert_eq!(ui.windows[&WindowId(1)].autosave, "");
}

// ---- focus ---------------------------------------------------------------------

fn menu_bar_app(opened: Rc<RefCell<Option<WindowHandle>>>) -> App {
    App::new()
        .activation_policy(ActivationPolicy::Accessory)
        .quit_on_last_window_closed(false)
        .status_item(move || {
            let opened = opened.clone();
            StatusItem::new("App").menu(
                Menu::new("")
                    .item(MenuItem::new("Show Window", move || {
                        let existing = opened.borrow().clone().filter(|w| w.is_open());
                        let window = existing.unwrap_or_else(|| {
                            open_window(Window::new("Machines", || Text::new("list").into()))
                        });
                        window.focus();
                        *opened.borrow_mut() = Some(window);
                    }))
                    .item(MenuItem::role(MenuRole::Quit)),
            )
        })
}

/// A window opened from a status menu, and focused, is asked to the front
/// in the same batch it is created in, after it: a backend shows it, then
/// focuses it. Asking again for an open window focuses it
/// again without opening another.
#[test]
fn focus_asks_the_backend_to_bring_the_window_forward_after_creating_it() {
    let opened = Rc::new(RefCell::new(None));
    let mut ui = HeadlessUi::new(menu_bar_app(opened.clone()));
    let (id, _) = ui.status_item("App").unwrap();
    ui.choose_status_menu_item(id, &["Show Window"]).unwrap();
    let window = opened.borrow().as_ref().unwrap().id();
    assert_eq!(ui.chrome.focus_requests, [window]);
    // (The reference refuses a `FocusWindow` for a window that is not
    // open yet, so it came after the window's `CreateWindow`.)
    assert!(ui.windows[&window].open);

    ui.choose_status_menu_item(id, &["Show Window"]).unwrap();
    assert_eq!(ui.chrome.focus_requests, [window, window]);
    assert_eq!(ui.windows.values().filter(|w| w.open).count(), 1);
}

/// Focusing a closed window, or one closed in the same handler, sends
/// nothing; neither does a backend without `window_focus`.
#[test]
fn focus_does_nothing_for_a_closed_window_or_without_the_capability() {
    let handle: Rc<RefCell<Option<WindowHandle>>> = Rc::default();
    let slot = handle.clone();
    let mut ui = HeadlessUi::new(
        App::new()
            .quit_on_last_window_closed(false)
            .window(Window::new("One", move || {
                *slot.borrow_mut() = WindowHandle::current();
                Button::new("Close and focus")
                    .on_click(|| {
                        let me = WindowHandle::current().unwrap();
                        me.close();
                        me.focus();
                    })
                    .into()
            })),
    );
    ui.click("Close and focus");
    assert!(ui.chrome.focus_requests.is_empty());
    handle.borrow().as_ref().unwrap().focus();
    ui.flush();
    assert!(ui.chrome.focus_requests.is_empty());

    let mut caps = headless_capabilities();
    caps.window_focus = false;
    let mut ui = HeadlessUi::with_capabilities(
        App::new().window(Window::new("One", || {
            Button::new("Focus me")
                .on_click(|| WindowHandle::current().unwrap().focus())
                .into()
        })),
        caps,
    );
    ui.click("Focus me");
    assert!(ui.chrome.focus_requests.is_empty());
}

// ---- status menus rebuilt while open ------------------------------------------

fn find_item<'a>(menu: &'a NativeMenu, title: &str) -> Option<&'a NativeMenuItem> {
    menu.entries.iter().find_map(|e| match e {
        NativeMenuEntry::Item(item) if item.title == title => Some(item),
        NativeMenuEntry::Submenu(sub) => find_item(sub, title),
        _ => None,
    })
}

/// The Appliance repro: a status menu whose items depend on a signal is
/// rebuilt while the user has it open. The backend keeps showing the menu
/// the user opened (the contract asks it to), and reports a choice from it
/// by that menu's item id; the core runs the item the user saw, not
/// whatever took its place, and not nothing.
#[test]
fn a_choice_from_the_menu_the_user_saw_runs_that_item_after_a_rebuild() {
    let running = signal(false);
    let ran: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let log = ran.clone();
    let mut ui = HeadlessUi::new(App::new().quit_on_last_window_closed(false).status_item(
        move || {
            let (start, stop) = (log.clone(), log.clone());
            let menu = if running.get() {
                Menu::new("")
                    .item(MenuItem::new("Stop appliance", move || {
                        stop.borrow_mut().push("stop")
                    }))
                    .separator()
                    .item(MenuItem::new("Copy URL", || {}))
            } else {
                Menu::new("").item(MenuItem::new("Start appliance", move || {
                    start.borrow_mut().push("start")
                }))
            };
            StatusItem::new("Appliance").menu(menu)
        },
    ));
    let (id, item) = ui.status_item("Appliance").unwrap();
    // The user opens the menu: this is what they see.
    let seen = item.menu.clone().unwrap();
    let start = find_item(&seen, "Start appliance").unwrap().id;

    // A poll changes the state while the menu is open.
    running.set(true);
    ui.flush();
    let rebuilt = ui.chrome.status_items[&id].menu.clone().unwrap();
    assert!(find_item(&rebuilt, "Start appliance").is_none());
    let stop = find_item(&rebuilt, "Stop appliance").unwrap().id;
    assert_ne!(stop, start, "a rebuilt menu's items have new ids");

    // The user's click lands on the item they saw.
    ui.deliver(Event::MenuAction {
        item: start,
        window: None,
    });
    assert_eq!(*ran.borrow(), ["start"]);
    // And the rebuilt menu works as usual.
    ui.choose_status_menu_item(id, &["Stop appliance"]).unwrap();
    assert_eq!(*ran.borrow(), ["start", "stop"]);
}

/// Each rebuild of a status item sends its menu once, with ids never sent
/// before (headless asserts that for every menu); the items of earlier
/// menus stay chosen-able for the last `RETAINED` menus, then go.
#[test]
fn earlier_status_menus_keep_their_handlers_for_a_bounded_number_of_rebuilds() {
    const RETAINED: u32 = 32;
    let polls = signal(0u32);
    let ran: Rc<RefCell<Vec<u32>>> = Rc::default();
    let log = ran.clone();
    let mut ui = HeadlessUi::new(App::new().quit_on_last_window_closed(false).status_item(
        move || {
            let n = polls.get();
            let log = log.clone();
            StatusItem::new("Poller").menu(
                Menu::new("").item(MenuItem::new(format!("Poll {n}"), move || {
                    log.borrow_mut().push(n)
                })),
            )
        },
    ));
    let (id, item) = ui.status_item("Poller").unwrap();
    let first = find_item(item.menu.as_ref().unwrap(), "Poll 0").unwrap().id;
    let mut second = None;
    for n in 1..=RETAINED {
        polls.set(n);
        ui.flush();
        if n == 1 {
            let menu = ui.chrome.status_items[&id].menu.clone().unwrap();
            second = Some(find_item(&menu, "Poll 1").unwrap().id);
        }
    }
    // 32 rebuilds later, the first menu is still retained.
    ui.deliver(Event::MenuAction {
        item: first,
        window: None,
    });
    assert_eq!(*ran.borrow(), [0]);
    // One more and it goes; the second is now the oldest kept.
    polls.set(RETAINED + 1);
    ui.flush();
    ui.deliver(Event::MenuAction {
        item: first,
        window: None,
    });
    assert_eq!(*ran.borrow(), [0], "the oldest menu's items are gone");
    ui.deliver(Event::MenuAction {
        item: second.unwrap(),
        window: None,
    });
    assert_eq!(*ran.borrow(), [0, 1]);
}

/// The menu on screen never expires: its items run after any number of
/// rebuilds. Once another menu is shown it goes by age like the rest, so
/// what is kept stays bounded.
#[test]
fn the_menu_on_screen_keeps_its_handlers_however_often_it_is_rebuilt() {
    let polls = signal(0u32);
    let ran: Rc<RefCell<Vec<u32>>> = Rc::default();
    // Dropped with its menu's handlers.
    let kept = Rc::new(());
    let (log, k) = (ran.clone(), kept.clone());
    let mut ui = HeadlessUi::new(App::new().quit_on_last_window_closed(false).status_item(
        move || {
            let n = polls.get();
            let (log, k) = (log.clone(), k.clone());
            StatusItem::new("Poller").menu(Menu::new("").item(MenuItem::new("Poll", move || {
                let _ = &k;
                log.borrow_mut().push(n)
            })))
        },
    ));
    let (id, item) = ui.status_item("Poller").unwrap();
    let poll = |ui: &HeadlessUi| {
        let menu = ui.chrome.status_items[&id].menu.clone().unwrap();
        find_item(&menu, "Poll").unwrap().id
    };
    let choose = |ui: &mut HeadlessUi, item| ui.deliver(Event::MenuAction { item, window: None });
    let seen = find_item(item.menu.as_ref().unwrap(), "Poll").unwrap().id;
    ui.deliver(Event::StatusMenuShown { id, item: seen });
    for n in 1..=100 {
        polls.set(n);
        ui.flush();
    }
    choose(&mut ui, seen);
    assert_eq!(*ran.borrow(), [0], "the command on screen ran");
    let handlers = Rc::strong_count(&kept);
    assert!(
        handlers < 40,
        "only the shown menu is kept beyond the last 32: {handlers}"
    );

    let next = poll(&ui);
    ui.deliver(Event::StatusMenuShown { id, item: next });
    polls.set(101);
    ui.flush();
    choose(&mut ui, seen);
    assert_eq!(*ran.borrow(), [0], "the menu shown before is gone");
    choose(&mut ui, next);
    assert_eq!(*ran.borrow(), [0, 100]);
    assert!(Rc::strong_count(&kept) <= handlers);
}

// ---- alert modality --------------------------------------------------------------

fn two_window_app(options: impl Fn() -> AlertOptions + 'static) -> HeadlessUi {
    let options = Rc::new(options);
    HeadlessUi::new(
        App::new()
            .window(Window::new("Editor", move || {
                let options = options.clone();
                Button::new("Ask")
                    .on_click(move || show_alert(options(), |_| {}))
                    .into()
            }))
            .window(Window::new("Other", || Text::new("other").into())),
    )
}

/// An alert asked for in a window is modal to that window only (a sheet on
/// macOS): the app's other windows and its status menus stay usable.
#[test]
fn an_alert_in_a_window_blocks_only_that_window_by_default() {
    let mut ui = two_window_app(|| AlertOptions::new("Discard changes?"));
    ui.click("Ask");
    let (_, alert) = ui.only_alert();
    assert_eq!(alert.window, Some(WindowId(1)));
    assert_eq!(alert.behavior, AlertBehavior::Block);
    assert!(ui.alert_blocks_window(WindowId(1)));
    assert!(!ui.alert_blocks_window(WindowId(2)));
    assert!(!ui.alert_blocks_status_menus());
}

/// `AlertBehavior::BlockApp` opts into blocking every window, still not
/// the status menus.
#[test]
fn a_block_app_alert_blocks_every_window_but_not_the_status_menus() {
    let mut ui =
        two_window_app(|| AlertOptions::new("Quit now?").behavior(AlertBehavior::BlockApp));
    ui.click("Ask");
    assert_eq!(ui.only_alert().1.window, Some(WindowId(1)));
    assert!(ui.alert_blocks_window(WindowId(1)));
    assert!(ui.alert_blocks_window(WindowId(2)));
    assert!(!ui.alert_blocks_status_menus());
}

/// `AlertBehavior::NonBlocking` leaves every window usable, its own too,
/// and still answers.
#[test]
fn a_non_blocking_alert_blocks_no_window() {
    let mut ui = two_window_app(|| {
        AlertOptions::new("Update available").behavior(AlertBehavior::NonBlocking)
    });
    ui.click("Ask");
    let (id, alert) = ui.only_alert();
    assert_eq!(alert.window, Some(WindowId(1)));
    assert!(!ui.alert_blocks_window(WindowId(1)));
    assert!(!ui.alert_blocks_window(WindowId(2)));
    ui.press_alert_key(id, Key::Enter);
    assert!(ui.alerts.is_empty());
}

/// Each behaviour for an alert with no window: the default and `BlockApp`
/// block every window, `NonBlocking` none.
#[test]
fn a_windowless_alert_takes_each_behavior() {
    for (behavior, blocks) in [
        (None, true),
        (Some(AlertBehavior::Block), true),
        (Some(AlertBehavior::BlockApp), true),
        (Some(AlertBehavior::NonBlocking), false),
    ] {
        let ui = HeadlessUi::new(
            App::new()
                .window(Window::new("Machines", || Text::new("list").into()))
                .on_start(move |_| {
                    let mut options = AlertOptions::new("Stop the appliance?");
                    if let Some(behavior) = behavior {
                        options = options.behavior(behavior);
                    }
                    show_alert(options, |_| {});
                }),
        );
        let (_, alert) = ui.only_alert();
        assert_eq!(alert.window, None, "{behavior:?}");
        assert_eq!(alert.behavior, behavior.unwrap_or_default());
        assert_eq!(ui.alert_blocks_window(WindowId(1)), blocks, "{behavior:?}");
        assert!(!ui.alert_blocks_status_menus());
    }
}

/// A blocking alert does not wait behind a `NonBlocking` one the user left
/// open; a `NonBlocking` one waits for every alert before it.
#[test]
fn a_blocking_alert_does_not_wait_for_a_non_blocking_one() {
    let next = Rc::new(RefCell::new(
        [
            AlertBehavior::NonBlocking,
            AlertBehavior::NonBlocking,
            AlertBehavior::Block,
            AlertBehavior::Block,
        ]
        .into_iter(),
    ));
    let mut ui = two_window_app(move || {
        AlertOptions::new("Note").behavior(next.borrow_mut().next().unwrap())
    });
    for _ in 0..4 {
        ui.click("Ask");
    }
    let on_screen = |ui: &HeadlessUi| -> Vec<u64> {
        let mut ids: Vec<u64> = ui.alerts.keys().copied().collect();
        ids.retain(|id| ui.alert_is_on_screen(*id));
        ids.sort();
        ids
    };
    assert_eq!(on_screen(&ui), [1, 3], "the first notice and the question");
    assert_eq!(
        ui.front_alert(WindowId(1)),
        Some(3),
        "the question is in front"
    );
    ui.dismiss_alert(1);
    assert_eq!(on_screen(&ui), [2, 3]);
    ui.dismiss_alert(3);
    assert_eq!(on_screen(&ui), [2, 4]);
    ui.dismiss_alert(4);
    ui.dismiss_alert(2);
    assert!(ui.alerts.is_empty());
}

/// An app with two windows whose alerts a test asks for by hand: a click on
/// "Ask 1" or "Ask 2" asks in that window, `app` on with none current (from
/// a status item's menu).
struct Asker {
    ui: HeadlessUi,
    next: Rc<std::cell::Cell<AlertBehavior>>,
}

impl Asker {
    fn new() -> Self {
        let next = Rc::new(std::cell::Cell::new(AlertBehavior::Block));
        let window = |n: u32| {
            let next = next.clone();
            Window::new(format!("Window {n}"), move || {
                let next = next.clone();
                Button::new(format!("Ask {n}"))
                    .on_click(move || {
                        show_alert(AlertOptions::new("?").behavior(next.get()), |_| {})
                    })
                    .into()
            })
        };
        let (one, two) = (window(1), window(2));
        let asked = next.clone();
        let app = App::new().window(one).window(two).status_item(move || {
            let next = asked.clone();
            StatusItem::new("Item").menu(Menu::new("").item(MenuItem::new("Ask", move || {
                show_alert(AlertOptions::new("?").behavior(next.get()), |_| {})
            })))
        });
        Asker {
            ui: HeadlessUi::new(app),
            next,
        }
    }

    /// Ask in window `n` (0: in none); the alert's id.
    fn ask(&mut self, n: u32, behavior: AlertBehavior) -> u64 {
        let before: Vec<u64> = self.ui.alerts.keys().copied().collect();
        self.next.set(behavior);
        if n == 0 {
            let (item, _) = self.ui.status_item("Item").unwrap();
            self.ui.choose_status_menu_item(item, &["Ask"]).unwrap();
        } else {
            self.ui.click(&format!("Ask {n}"));
        }
        let mut ids = self.ui.alerts.keys().copied();
        ids.find(|id| !before.contains(id)).expect("asked")
    }

    /// The alerts on screen, those that take input, and the windows blocked.
    fn state(&self) -> (Vec<u64>, Vec<u64>, Vec<u32>) {
        let mut ids: Vec<u64> = self.ui.alerts.keys().copied().collect();
        ids.sort();
        let on = |f: &dyn Fn(u64) -> bool| ids.iter().copied().filter(|id| f(*id)).collect();
        let shown: Vec<u64> = on(&|id| self.ui.alert_is_on_screen(id));
        let usable: Vec<u64> = on(&|id| self.ui.alert_takes_input(id));
        let blocked = |n: &u32| self.ui.alert_blocks_window(WindowId((*n).into()));
        (shown, usable, [1, 2].into_iter().filter(blocked).collect())
    }
}

/// An alert that waits for its turn is not on screen and blocks nothing: a
/// `BlockApp` behind its window's `Block` leaves the other window usable
/// until it shows.
#[test]
fn a_waiting_alert_blocks_nothing() {
    use AlertBehavior::{Block, BlockApp};
    let mut app = Asker::new();
    let sheet = app.ask(1, Block);
    let queued = app.ask(1, BlockApp);
    assert_eq!(app.state(), (vec![sheet], vec![sheet], vec![1]));
    app.ui.dismiss_alert(sheet);
    assert_eq!(app.state(), (vec![queued], vec![queued], vec![1, 2]));
}

/// Nothing new shows under an alert that blocks the whole app, whether it
/// has a window or not: not another like it, not a notice, not another
/// window's alert. They come in order once it ends.
#[test]
fn an_app_wide_alert_holds_every_other_back() {
    use AlertBehavior::{Block, BlockApp, NonBlocking};
    for (first, second) in [
        ((0, Block), (1, BlockApp)),
        ((1, BlockApp), (0, Block)),
        ((1, BlockApp), (2, BlockApp)),
    ] {
        let mut app = Asker::new();
        let name = format!("{first:?} then {second:?}");
        let up = app.ask(first.0, first.1);
        let next = app.ask(second.0, second.1);
        let notice = app.ask(1, NonBlocking);
        let sheet = app.ask(2, Block);
        assert_eq!(app.state(), (vec![up], vec![up], vec![1, 2]), "{name}");
        app.ui.dismiss_alert(up);
        assert_eq!(app.state(), (vec![next], vec![next], vec![1, 2]), "{name}");
        app.ui.dismiss_alert(next);
        let both = vec![notice, sheet];
        assert_eq!(app.state(), (both.clone(), both, vec![2]), "{name}");
    }
}

/// What is on screen already stays there under an alert that blocks the
/// whole app, and takes no input until that one ends.
#[test]
fn an_app_wide_alert_over_others_blocks_them_meanwhile() {
    use AlertBehavior::{Block, NonBlocking};
    let mut app = Asker::new();
    let notice = app.ask(1, NonBlocking);
    let sheet = app.ask(2, Block);
    let up = app.ask(0, Block);
    let all = vec![notice, sheet, up];
    assert_eq!(app.state(), (all, vec![up], vec![1, 2]));
    app.ui.dismiss_alert(up);
    let rest = vec![notice, sheet];
    assert_eq!(app.state(), (rest.clone(), rest, vec![2]));
}

/// A notice asked for under a windowless `Block` is not on screen and
/// cannot be answered.
#[test]
#[should_panic(expected = "only the front alert can be answered")]
fn a_notice_under_a_windowless_block_cannot_be_answered() {
    let mut app = Asker::new();
    let up = app.ask(0, AlertBehavior::Block);
    let notice = app.ask(1, AlertBehavior::NonBlocking);
    assert_eq!(app.ui.front_alert(WindowId(1)), None, "behind {up}");
    app.ui.complete_alert(notice, Some(0));
}

/// An armed answer goes to the alert that takes input, not to an older one
/// it blocks.
#[test]
fn an_armed_answer_goes_to_the_alert_that_takes_input() {
    let mut app = Asker::new();
    let sheet = app.ask(1, AlertBehavior::Block);
    let up = app.ask(0, AlertBehavior::Block);
    use aluminium_core::inspect::{AlertResponse, BackendTestDriver};
    let armed = app.ui.respond_to_next_alert(AlertResponse::Dismiss);
    armed.unwrap();
    app.ui.pump(std::time::Duration::ZERO);
    assert!(!app.ui.alerts.contains_key(&up));
    assert!(app.ui.alerts.contains_key(&sheet));
}

// ---- activation on open ----------------------------------------------------------

/// `Window::activation` reaches the backend with the window, `Auto` by
/// default; a backend that cannot honour it gets `Auto`.
#[test]
fn a_windows_activation_override_reaches_the_backend_that_honours_it() {
    let app = || {
        App::new()
            .window(Window::new("Auto", || Text::new("a").into()))
            .window(
                Window::new("Always", || Text::new("b").into())
                    .activation(WindowActivation::Always),
            )
            .window(
                Window::new("Never", || Text::new("c").into()).activation(WindowActivation::Never),
            )
    };
    let sent = |ui: &HeadlessUi| [1, 2, 3].map(|id| ui.windows[&WindowId(id)].activation);
    assert_eq!(
        sent(&HeadlessUi::new(app())),
        [
            WindowActivation::Auto,
            WindowActivation::Always,
            WindowActivation::Never
        ]
    );
    let mut caps = headless_capabilities();
    caps.window_activation = false;
    assert_eq!(
        sent(&HeadlessUi::with_capabilities(app(), caps)),
        [WindowActivation::Auto; 3]
    );
}

fn windowless_alert_app(answers: Rc<RefCell<Vec<Option<usize>>>>) -> App {
    App::new()
        .quit_on_last_window_closed(false)
        .status_item(move || {
            let answers = answers.clone();
            StatusItem::new("Appliance").menu(
                Menu::new("")
                    .item(MenuItem::new("Stop…", move || {
                        let answers = answers.clone();
                        show_alert(
                            AlertOptions::new("Stop the appliance?")
                                .button(AlertButton::new("Stop").role(ButtonRole::Destructive))
                                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
                            move |choice| answers.borrow_mut().push(choice),
                        );
                    }))
                    .item(MenuItem::new("Copy URL", || {})),
            )
        })
        .window(Window::new("Machines", || Text::new("list").into()))
}

/// An alert asked for with no window current (a status menu's handler) is
/// a `ShowAppAlert`: app-modal, every window blocked, the status menus
/// not. Its answer reaches the callback, with no window current.
#[test]
fn an_alert_from_a_status_menu_belongs_to_no_window_and_leaves_status_menus_usable() {
    let answers: Rc<RefCell<Vec<Option<usize>>>> = Rc::default();
    let mut ui = HeadlessUi::new(windowless_alert_app(answers.clone()));
    let (id, _) = ui.status_item("Appliance").unwrap();
    ui.choose_status_menu_item(id, &["Stop…"]).unwrap();
    let (alert_id, alert) = ui.only_alert();
    assert_eq!(alert.window, None);
    assert_eq!(alert.title, "Stop the appliance?");
    assert!(ui.alert_blocks_window(WindowId(1)), "app-modal");
    assert!(!ui.alert_blocks_status_menus());
    // The status menu still works while the alert is up.
    ui.choose_status_menu_item(id, &["Copy URL"]).unwrap();
    // Escape picks Cancel, as for any alert.
    assert!(ui.press_alert_key(alert_id, Key::Escape));
    assert_eq!(*answers.borrow(), [Some(1)]);
    assert!(ui.alerts.is_empty());
}

/// Without `windowless_alerts`, such an alert completes with no button
/// after the event, as for a backend without alerts; nothing is sent.
#[test]
fn a_windowless_alert_without_the_capability_completes_with_no_button() {
    let answers: Rc<RefCell<Vec<Option<usize>>>> = Rc::default();
    let mut caps = headless_capabilities();
    caps.windowless_alerts = false;
    let mut ui = HeadlessUi::with_capabilities(windowless_alert_app(answers.clone()), caps);
    let (id, _) = ui.status_item("Appliance").unwrap();
    ui.choose_status_menu_item(id, &["Stop…"]).unwrap();
    assert!(ui.alerts.is_empty());
    assert_eq!(*answers.borrow(), [None]);
}

/// Nothing activates a `Prohibited` app, also where the backend cannot be
/// told the policy (GTK): no window asks for the foreground, whatever its
/// own `activation` says, and `focus()` sends nothing.
#[test]
fn a_prohibited_app_never_asks_for_the_foreground() {
    let sent = |policy, knows_policy| {
        let mut caps = headless_capabilities();
        caps.activation_policy = knows_policy;
        let window = |title: &str| {
            Window::new(title, || Text::new("hi").into()).activation(WindowActivation::Always)
        };
        let later = Rc::new(RefCell::new(Some(window("Later"))));
        let first = Window::new("First", move || {
            let later = later.clone();
            Button::new("Open")
                .on_click(move || open_window(later.borrow_mut().take().unwrap()).focus())
                .into()
        })
        .activation(WindowActivation::Always);
        let app = App::new().activation_policy(policy).window(first);
        let mut ui = HeadlessUi::with_capabilities(app, caps);
        ui.click("Open");
        let activations = [1, 2].map(|id| ui.windows[&WindowId(id)].activation);
        (activations, ui.chrome.focus_requests.len())
    };
    use WindowActivation::{Always, Never};
    let policy = ActivationPolicy::Prohibited;
    assert_eq!(sent(policy, false), ([Never, Never], 0));
    // This backend keeps the promise itself.
    assert_eq!(sent(policy, true), ([Always, Always], 1));
    let policy = ActivationPolicy::Regular;
    assert_eq!(sent(policy, false), ([Always, Always], 1));
}
