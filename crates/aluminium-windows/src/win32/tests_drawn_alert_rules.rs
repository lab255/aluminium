//! Native tests for what a drawn alert (`drawn_alert.rs`) keeps from
//! reaching around it, and what it tells others (review round 1 on PR
//! #97): behind a blocking alert neither the window's bar, its overflow
//! nor its content runs anything UI Automation invokes; an app-wide alert
//! blocks a notice up on its own window; screen readers hear it open; and
//! a batch that changes nothing does not print the window again.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AlertBehavior, AlertOptions, AlertSuppression, WidgetKind, WindowAppearance,
};
use aluminium_core::{show_alert, show_alert_with_answer};

use super::drawn_alert::{parts_of, PRINTS};
use super::driver::Win32TestDriver;
use super::tests::{nth, screen_rect, serial, start, SETTLE};
use super::tests_drawn_alerts::{
    alive, ask, client_on_screen, drawn, enabled, key, launch, save, wait, Answers, NEXT, W,
};

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Controls::TDM_CLICK_BUTTON;
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, BM_CLICK};

type Log = Rc<RefCell<Vec<String>>>;

/// The Ask button (the alert in `NEXT`) and Press in the content; Add and
/// More (secondary, so "See more" shows) in the bar.
fn bar_app(answers: Answers, log: Log) -> App {
    let content_log = log.clone();
    App::new().window(
        Window::new("Bar", move || {
            let answers = answers.clone();
            let press = content_log.clone();
            Column::new()
                .padding(12.0)
                .child(Button::new("Ask").on_click(move || {
                    let answers = answers.clone();
                    let options = NEXT.with(|n| n.borrow_mut().take()).expect("an alert");
                    show_alert_with_answer(options, move |a| answers.borrow_mut().push(a));
                }))
                .child(
                    Button::new("Press").on_click(move || press.borrow_mut().push("press".into())),
                )
                .into()
        })
        .style(WindowStyle::Unified)
        .size(560.0, 360.0)
        .toolbar(move || {
            let (add, more) = (log.clone(), log.clone());
            Toolbar::new()
                .item(
                    ToolbarItem::button("Add")
                        .icon(Icon::Add)
                        .on_action(move || add.borrow_mut().push("add".into())),
                )
                .item(
                    ToolbarItem::button("More")
                        .placement(ToolbarPlacement::Secondary)
                        .on_action(move || more.borrow_mut().push("more".into())),
                )
        }),
    )
}

/// A key held down is one press, which answers one alert: its repeats do not answer
/// the alert that this answer opened, nor does its release. The next press does.
#[test]
fn a_held_key_answers_one_alert() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, VK_ESCAPE, VK_RETURN, VK_SPACE};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN, WM_KEYUP};
    let _serial = serial();
    let post = |driver: &mut Win32TestDriver, message, vk: u16, state: u32| {
        // SAFETY: a query, and a post to a live window of this thread.
        unsafe {
            let focus = GetFocus();
            assert!(!focus.0.is_null(), "something has the focus");
            let (w, l) = (WPARAM(vk.into()), LPARAM(state as isize));
            let _ = PostMessageW(Some(focus), message, w, l);
        }
        driver.pump(SETTLE);
    };
    for (vk, answer) in [(VK_RETURN, 0), (VK_ESCAPE, 1), (VK_SPACE, 0)] {
        let answers = Rc::new(RefCell::new(Vec::new()));
        let app = {
            let answers = answers.clone();
            let options = || {
                AlertOptions::new("Sure?")
                    .button(AlertButton::new("OK").role(ButtonRole::Default))
                    .button(AlertButton::new("Cancel").role(ButtonRole::Cancel))
            };
            App::new().window(
                Window::new("Twice", move || {
                    let answers = answers.clone();
                    Button::new("Ask")
                        .on_click(move || {
                            let answers = answers.clone();
                            show_alert(options(), move |first| {
                                answers.borrow_mut().push(first);
                                let answers = answers.clone();
                                show_alert(options(), move |a| answers.borrow_mut().push(a));
                            });
                        })
                        .into()
                })
                .size(400.0, 300.0),
            )
        };
        let mut driver = start(app);
        driver.leave_unarmed_dialogs_open();
        driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
        driver.pump(SETTLE * 2);
        let first = drawn(&driver).expect("the first alert");
        // Space answers as it is let go; the others as they go down.
        post(&mut driver, WM_KEYDOWN, vk.0, 1);
        if vk == VK_SPACE {
            post(&mut driver, WM_KEYUP, vk.0, 0xC000_0001);
        }
        driver.pump(SETTLE * 2);
        let second = drawn(&driver).expect("the second alert");
        assert!(second != first, "{vk:?}: another alert");
        for _ in 0..3 {
            post(&mut driver, WM_KEYDOWN, vk.0, 0x4000_0001);
        }
        post(&mut driver, WM_KEYUP, vk.0, 0xC000_0001);
        driver.pump(SETTLE * 2);
        assert_eq!(*answers.borrow(), [Some(answer)], "{vk:?}: held");
        assert!(alive(second), "{vk:?}: the second alert is there");
        key(&mut driver, vk.0);
        driver.pump(SETTLE * 2);
        assert_eq!(*answers.borrow(), [Some(answer); 2], "{vk:?}: again");
    }
}

/// Review round 1: behind a blocking alert UI Automation runs nothing in
/// its window. Patterns a screen reader took before the alert opened (the
/// bar's Add, its "See more" and the content's Press) are refused while it
/// is up, and no overflow menu opens; once it is answered, Add runs.
#[test]
fn behind_a_drawn_alert_automation_invokes_nothing_in_its_window() {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationExpandCollapsePattern,
        IUIAutomationInvokePattern, UIA_ExpandCollapsePatternId, UIA_InvokePatternId,
    };
    let _serial = serial();
    let (answers, log) = (Answers::default(), Log::default());
    let mut driver = start(bar_app(answers.clone(), log.clone()));
    let bar = driver.toolbar_hwnd(W).unwrap();
    let press = driver
        .hwnd(nth(&driver, WidgetKind::Button, 1))
        .expect("Press is a window");
    // The patterns, retained as a screen reader keeps them.
    // SAFETY: COM on this thread (the driver initialized it); calls on
    // live objects.
    let (add, see_more, press) = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let root = automation.ElementFromHandle(bar).unwrap();
        let walker = automation.RawViewWalker().unwrap();
        let (mut add, mut see_more) = (None, None);
        let mut child = walker.GetFirstChildElement(&root).ok();
        while let Some(e) = child {
            match e.CurrentName().unwrap().to_string().as_str() {
                "Add" => {
                    add = Some(
                        e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                            .unwrap(),
                    )
                }
                "See more" => {
                    see_more = Some(
                        e.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                            UIA_ExpandCollapsePatternId,
                        )
                        .unwrap(),
                    )
                }
                _ => {}
            }
            child = walker.GetNextSiblingElement(&e).ok();
        }
        let press: IUIAutomationInvokePattern = automation
            .ElementFromHandle(press)
            .unwrap()
            .GetCurrentPatternAs(UIA_InvokePatternId)
            .unwrap();
        (add.expect("Add"), see_more.expect("See more"), press)
    };
    let popup = ask(&mut driver, save()).expect("drawn");
    driver.take_events();
    // SAFETY: calls on live patterns of this thread's windows.
    let results = unsafe { [add.Invoke(), see_more.Expand(), press.Invoke()] };
    driver.pump(SETTLE);
    assert!(
        results[..2].iter().all(|r| r.is_err()),
        "the bar refuses: {results:?}"
    );
    assert!(
        super::driver_menus::popup_menus().is_empty(),
        "no overflow menu opened"
    );
    assert!(log.borrow().is_empty(), "nothing ran: {:?}", log.borrow());
    assert!(alive(popup) && answers.borrow().is_empty());
    // Answered: the bar works again.
    driver.respond_to_next_alert(Some(2));
    wait(&mut driver, &answers, 1);
    // SAFETY: as above.
    unsafe { add.Invoke() }.expect("Add takes Invoke again");
    driver.pump(SETTLE);
    assert_eq!(*log.borrow(), ["add"]);
    assert!(driver.take_error().is_none());
}

/// Review round 1: an app-wide alert over a window that already shows a
/// notice blocks the notice too. Only the new alert's dialog stays
/// enabled; the notice takes neither a click on its button nor the task
/// dialog's `TDM_CLICK_BUTTON` until the alert is answered.
#[test]
fn an_app_wide_alert_blocks_a_notice_on_its_own_window() {
    let _serial = serial();
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    // Both left up unanswered: an answer armed for the second would go to
    // the notice already up (`hold_next_alert`), and the second would be
    // dismissed as it opens.
    driver.leave_unarmed_dialogs_open();
    let open = |driver: &mut Win32TestDriver, options: AlertOptions, n: usize| {
        NEXT.with(|next| *next.borrow_mut() = Some(options));
        driver.perform(nth(driver, WidgetKind::Button, 0), NativeAction::Click);
        let deadline = Instant::now() + Duration::from_secs(10);
        let count = |driver: &Win32TestDriver| driver.session().shared.alerts.borrow().drawn.len();
        while count(driver) < n {
            assert!(
                Instant::now() < deadline,
                "alert {n} did not open: {} drawn",
                count(driver)
            );
            driver.pump(Duration::from_millis(20));
        }
        driver.pump(SETTLE);
        super::tests_drawn_alerts::drawn(driver).unwrap()
    };
    let notice = open(&mut driver, save().behavior(AlertBehavior::NonBlocking), 1);
    let alert = open(&mut driver, save().behavior(AlertBehavior::BlockApp), 2);
    assert_ne!(notice, alert);
    assert!(enabled(alert), "the alert works");
    assert!(!enabled(notice), "the notice is behind it");
    let (_, parts) = parts_of(&driver.session().shared, notice).unwrap();
    // SAFETY: messages to live windows of this thread.
    unsafe {
        SendMessageW(parts[3], BM_CLICK, None, None);
        SendMessageW(
            notice,
            TDM_CLICK_BUTTON.0 as u32,
            Some(WPARAM(super::alerts::FIRST_BUTTON as usize)),
            Some(LPARAM(0)),
        );
    }
    driver.pump(SETTLE);
    assert!(
        answers.borrow().is_empty(),
        "the notice answered behind the alert: {:?}",
        answers.borrow()
    );
    // The alert answered, the notice works.
    // SAFETY: as above.
    unsafe {
        SendMessageW(
            alert,
            TDM_CLICK_BUTTON.0 as u32,
            Some(WPARAM(super::alerts::FIRST_BUTTON as usize + 2)),
            Some(LPARAM(0)),
        );
    }
    wait(&mut driver, &answers, 1);
    assert!(enabled(notice), "the notice works again");
    // SAFETY: as above.
    unsafe {
        SendMessageW(
            notice,
            TDM_CLICK_BUTTON.0 as u32,
            Some(WPARAM(super::alerts::FIRST_BUTTON as usize)),
            Some(LPARAM(0)),
        );
    }
    wait(&mut driver, &answers, 2);
    let got: Vec<_> = answers.borrow().iter().map(|a| a.button).collect();
    assert_eq!(got, [Some(2), Some(0)], "the alert's Cancel, then Save");
    assert!(driver.take_error().is_none());
}

#[windows::core::implement(windows::Win32::UI::Accessibility::IUIAutomationEventHandler)]
struct Opened(Arc<Mutex<Vec<String>>>);

impl windows::Win32::UI::Accessibility::IUIAutomationEventHandler_Impl for Opened_Impl {
    fn HandleAutomationEvent(
        &self,
        sender: windows::core::Ref<windows::Win32::UI::Accessibility::IUIAutomationElement>,
        _event: windows::Win32::UI::Accessibility::UIA_EVENT_ID,
    ) -> windows::core::Result<()> {
        if let Ok(sender) = sender.ok() {
            // SAFETY: a call on the live element UI Automation passed.
            if let Ok(name) = unsafe { sender.CachedName() } {
                self.0.lock().unwrap().push(name.to_string());
            }
        }
        Ok(())
    }
}

/// Review round 1: a screen reader hears the alert open (UI Automation's
/// WindowOpened, with its title), as it hears a task dialog open. The
/// listener is another thread, as a screen reader is another process,
/// subscribed before the alert opens.
#[test]
fn ui_automation_hears_a_drawn_alert_open() {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationEventHandler, TreeScope_Subtree,
        UIA_NamePropertyId, UIA_Window_WindowOpenedEventId,
    };
    let _serial = serial();
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    let heard = Arc::new(Mutex::new(Vec::<String>::new()));
    let (ready_tx, ready) = mpsc::channel();
    let (stop, stop_rx) = mpsc::channel::<()>();
    let listener = {
        let heard = heard.clone();
        std::thread::spawn(move || {
            // SAFETY: COM on this thread, which has no windows; in-process
            // activation and calls on live objects, all released before
            // the end.
            unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
                {
                    let automation: IUIAutomation =
                        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
                    let root = automation.GetRootElement().unwrap();
                    let cache = automation.CreateCacheRequest().unwrap();
                    cache.AddProperty(UIA_NamePropertyId).unwrap();
                    let handler: IUIAutomationEventHandler = Opened(heard).into();
                    automation
                        .AddAutomationEventHandler(
                            UIA_Window_WindowOpenedEventId,
                            &root,
                            TreeScope_Subtree,
                            &cache,
                            &handler,
                        )
                        .unwrap();
                    ready_tx.send(()).unwrap();
                    let _ = stop_rx.recv();
                    let _ = automation.RemoveAllEventHandlers();
                }
                CoUninitialize();
            }
        })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while ready.try_recv().is_err() {
        assert!(Instant::now() < deadline, "the listener subscribed");
        driver.pump(Duration::from_millis(20));
    }
    let popup = ask(&mut driver, save()).expect("drawn");
    let heard_it =
        |heard: &Mutex<Vec<String>>| heard.lock().unwrap().iter().any(|n| n == "Save changes?");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !heard_it(&heard) && Instant::now() < deadline {
        driver.pump(Duration::from_millis(20));
    }
    let _ = stop.send(());
    while !listener.is_finished() {
        driver.pump(Duration::from_millis(20));
    }
    listener.join().unwrap();
    assert!(
        heard_it(&heard),
        "WindowOpened with the title; heard {:?}",
        heard.lock().unwrap()
    );
    assert!(alive(popup));
    driver.respond_to_next_alert(Some(2));
    wait(&mut driver, &answers, 1);
}

/// An Ask button and a timer that ticks and changes nothing.
fn idle_app(answers: Answers) -> App {
    App::new().window(
        Window::new("Idle", move || {
            interval(20, || {}).detach();
            let answers = answers.clone();
            Column::new()
                .padding(12.0)
                .child(Button::new("Ask").on_click(move || {
                    let answers = answers.clone();
                    let options = NEXT.with(|n| n.borrow_mut().take()).expect("an alert");
                    show_alert_with_answer(options, move |a| answers.borrow_mut().push(a));
                }))
                .child(Text::new("Nothing changes here."))
                .into()
        })
        .size(480.0, 360.0),
    )
}

/// Review round 1: a batch that changes nothing in the window (a timer
/// that ticks and sets nothing) does not print the window again under its
/// blocking alert: a print is the whole window. (What the app does change
/// shows: `the_window_under_a_drawn_alert_shows_what_the_app_changes`.)
#[test]
fn a_batch_that_changes_nothing_prints_nothing() {
    let _serial = serial();
    let answers = Answers::default();
    let mut driver = start(idle_app(answers.clone()));
    let popup = ask(&mut driver, save()).expect("drawn");
    driver.pump(SETTLE);
    let before = PRINTS.with(|p| p.get());
    let until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until {
        driver.pump(Duration::from_millis(20));
    }
    let after = PRINTS.with(|p| p.get());
    assert_eq!(
        after - before,
        0,
        "the window was printed again with nothing changed"
    );
    assert!(alive(popup));
    driver.respond_to_next_alert(Some(2));
    wait(&mut driver, &answers, 1);
}

/// Review round 1: in a window too short for the card (320 x 180, a long
/// message and the checkbox) the buttons stay in the window, at its
/// bottom, and the rest scrolls: Page Down and End, the mouse wheel, and
/// the focus moving to the checkbox (Tab) bring it into view; Home goes
/// back to the top. What is scrolled out does not show over the buttons.
#[test]
fn in_a_short_window_the_buttons_show_and_the_rest_scrolls() {
    use windows::Win32::Graphics::Gdi::GetWindowRgnBox;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, VK_HOME, VK_NEXT, VK_TAB};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_MOUSEWHEEL};
    let _serial = serial();
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    driver.resize_window(W, 320.0, 180.0).unwrap();
    driver.pump(SETTLE);
    let owner = driver.window_hwnd(W).unwrap();
    let long = save()
        .message(
            "Your changes will be lost if you don't save them. Everything you typed \
             since you last saved goes with them, and it cannot be brought back.",
        )
        .suppression(AlertSuppression::new("Don't ask again"));
    let popup = ask(&mut driver, long).expect("drawn");
    let shared = driver.session().shared.clone();
    let client = client_on_screen(owner);
    let (layout, parts) = parts_of(&shared, popup).unwrap();
    for &button in &parts[3..] {
        let r = screen_rect(button);
        assert!(
            r.left >= client.left
                && r.right <= client.right
                && r.top >= client.top
                && r.bottom <= client.bottom,
            "a button at {r:?} outside the window's {client:?}"
        );
    }
    assert!(layout.overflow > 0, "the content does not fit: {layout:?}");
    let check_shows = || {
        let (layout, parts) = parts_of(&shared, popup).unwrap();
        let check = layout.check.unwrap();
        // The check box's window is where the layout shows it.
        let r = screen_rect(parts[2]);
        assert_eq!(r.top - client.top, check.y, "the check box moved with it");
        layout.shows(check)
    };
    assert!(!check_shows(), "the checkbox starts below the fold");
    // The message, cut off at the command area.
    let mut cut = windows::Win32::Foundation::RECT::default();
    // SAFETY: plain query on a live control into a local.
    unsafe {
        let _ = GetWindowRgnBox(parts[1], &mut cut);
    }
    let message_top = screen_rect(parts[1]).top - client.top;
    assert!(
        message_top + cut.bottom <= layout.viewport.bottom(),
        "the message shows over the buttons: {cut:?} from {message_top}"
    );

    // The keyboard.
    for _ in 0..4 {
        key(&mut driver, VK_NEXT.0);
    }
    driver.pump(SETTLE);
    assert!(check_shows(), "Page Down reaches it");
    key(&mut driver, VK_HOME.0);
    driver.pump(SETTLE);
    assert!(!check_shows(), "Home goes back");
    let (top, _) = parts_of(&shared, popup).unwrap();
    assert_eq!(top.title, layout.title, "to the top");

    // The wheel, three notches down over the card.
    let centre = (client.left + client.right) / 2 + (((client.top + client.bottom) / 2) << 16);
    // SAFETY: a post to a live window of this thread.
    unsafe {
        let _ = PostMessageW(
            Some(GetFocus()),
            WM_MOUSEWHEEL,
            WPARAM((-360i16 as u16 as usize) << 16),
            LPARAM(centre as isize),
        );
    }
    driver.pump(SETTLE);
    assert!(check_shows(), "the wheel reaches it");
    key(&mut driver, VK_HOME.0);
    driver.pump(SETTLE);
    assert!(!check_shows());

    // Tab to the check box: it scrolls into view.
    for _ in 0..4 {
        // SAFETY: plain query.
        if unsafe { GetFocus() } == parts[2] {
            break;
        }
        key(&mut driver, VK_TAB.0);
    }
    // SAFETY: plain query.
    assert_eq!(unsafe { GetFocus() }, parts[2], "Tab reaches the check box");
    driver.pump(SETTLE);
    assert!(check_shows(), "the focus brings it into view");
    assert!(alive(popup));
    driver.respond_to_next_alert(Some(2));
    wait(&mut driver, &answers, 1);
    assert!(driver.take_error().is_none());
}

/// Review round 1 (the black band in captures): a drawn alert partly off
/// the screen renders whole for the test driver's captures, by its own
/// painting; where it is on the screen the render is what the screen
/// shows.
#[test]
fn a_drawn_alert_off_the_screen_renders_whole() {
    use super::drawn_alert::colors;
    use super::palette::Palette;
    use super::tests_primitives::capture;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SetWindowPos, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    };
    let _serial = serial();
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    let owner = driver.window_hwnd(W).unwrap();
    // SAFETY: a plain query, and a move of a live window of this thread.
    let screen_h = unsafe {
        let h = GetSystemMetrics(SM_CYSCREEN);
        let _ = SetWindowPos(
            owner,
            None,
            40,
            h - 220,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        h
    };
    driver.pump(SETTLE);
    let popup = ask(&mut driver, save()).expect("drawn");
    driver.pump(SETTLE);
    let client = client_on_screen(popup);
    let on_screen = screen_h - client.top;
    let (layout, _) = parts_of(&driver.session().shared, popup).unwrap();
    assert!(
        layout.card.bottom() > on_screen,
        "the card reaches past the screen: {:?}, {on_screen} rows show",
        layout.card
    );
    let drawn = driver.drawn_alert_image(popup).expect("rendered");
    let (w, h) = (drawn.width as i32, drawn.height as i32);
    let at = |x: i32, y: i32| {
        let i = ((y * w + x) * 4) as usize;
        Rgba::rgb(drawn.rgba[i], drawn.rgba[i + 1], drawn.rgba[i + 2])
    };
    // The command area's corner, off the screen: the card's colour.
    let base = colors(Palette::Light).base;
    let corner = at(layout.card.x + 6, layout.card.bottom() - 6);
    assert!(
        super::tests_drawn_alerts::near(corner, base, 6),
        "{corner:?} for {base:?}"
    );
    // The buttons, off the screen, drawn: not one colour.
    let save_button = layout.buttons[0];
    let row = save_button.y + save_button.h / 2;
    assert!(row >= on_screen, "the buttons are off the screen");
    let colours: std::collections::HashSet<_> = (save_button.x..save_button.right())
        .map(|x| {
            let c = at(x, row);
            (c.r, c.g, c.b)
        })
        .collect();
    assert!(colours.len() > 2, "the Save button is drawn: {colours:?}");
    // On the screen, as the screen shows it.
    let (sw, _, shown) = capture(popup);
    assert_eq!(sw, w);
    let (mut total, mut wrong) = (0, 0);
    for y in 0..on_screen.min(h) {
        for x in 0..w {
            total += 1;
            let c = super::tests_drawn_alerts::rgb(shown[(y * w + x) as usize]);
            if !super::tests_drawn_alerts::near(at(x, y), c, 8) {
                wrong += 1;
            }
        }
    }
    assert!(
        total > 0 && wrong * 100 < total,
        "{wrong} of {total} pixels differ from the screen"
    );
    driver.respond_to_next_alert(Some(2));
    wait(&mut driver, &answers, 1);
}
