//! What a pointer that rests hovers while something else changes, for
//! `content_probe`: `hover-still` (the view under it goes, comes, moves, is
//! disabled), `hover-covers` (a sibling, an overlay, a dialog, an alert, a menu
//! and an open list come over it and go), `hover-scroll`, `hover-press` (a press
//! that holds the pointer, a finger), `hover-window` (another window over it, a
//! window that moves, two windows), `hover-tip` (its own tooltip) and `hover-modal` (behind a
//! modal surface that is beside it). The rule is the contract's "A hoverable surface is
//! hovered while ...".

use std::rc::Rc;

use aluminium_core::components::shell::{AlertAction, Dialog};
use windows::core::w;
use windows::Win32::UI::Input::Pointer::{
    InitializeTouchInjection, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE,
    POINTER_FLAG_UP, POINTER_FLAG_UPDATE, TOUCH_FEEDBACK_NONE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, SetWindowPos, HWND_TOP, MSG,
    PM_REMOVE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use super::menu_cases::shown;
use super::press_cases::fingers;
use super::surface_cases::{beat, RED};
use super::*;
use aluminium_core::runtime::UiHandle;
use aluminium_core::tree::{AppEvent, EventMask, NodeEventKind, WindowEventKind};

/// What the app is to do, in an event of its own, with the pointer still.
static DO: Mutex<Option<&'static str>> = Mutex::new(None);

type Close = Rc<dyn Fn()>;

fn over(name: impl std::fmt::Display + 'static) -> impl Fn(bool) {
    move |on| say(format!("{name} {on}"))
}

/// The outer card, the inner in it, and in that two buttons and a list. What
/// comes over them is hidden at first.
fn cards() -> View {
    let [hidden, gone, lower, disabled, lid, glass] = [(); 6].map(|()| signal(false));
    let close = signal(None::<Close>);
    interval(20, move || {
        let Some(what) = DO.lock().unwrap().take() else {
            return;
        };
        match what {
            "hide" => hidden.set(true),
            "show" => hidden.set(false),
            "remove" => gone.set(true),
            "add" => gone.set(false),
            "move off" => lower.set(true),
            "move back" => lower.set(false),
            "disable" => disabled.set(true),
            "enable" => disabled.set(false),
            "raise a lid" => lid.set(true),
            "drop the lid" => lid.set(false),
            "raise glass" => glass.set(true),
            "drop the glass" => glass.set(false),
            "open an overlay" => {
                let panel = || Surface::new().width(400.0).height(400.0).on_click(|| {});
                let panel = move || panel().child(Text::new("Over it")).into();
                let overlay = show_overlay(OverlayPlacement::Fill, panel);
                close.set(Some(Rc::new(move || overlay.close())));
            }
            "open a dialog" => {
                let dialog = Dialog::new("Sure", || Text::new("Really?"));
                let dialog = dialog.action(AlertAction::cancel()).show();
                close.set(Some(Rc::new(move || dialog.close())));
            }
            "close it" => close.get().expect("something open")(),
            "ask" => {
                let no = AlertButton::new("No").role(ButtonRole::Cancel);
                show_alert(AlertOptions::new("Sure?").button(no), |_| {});
            }
            _ => unreachable!(),
        }
        say("done");
    })
    .detach();
    let card = |name: &'static str, width: f32, height: f32| {
        Surface::new()
            .padding(24.0)
            .width(width)
            .height(height)
            .on_hover(over(name))
            .test_id(name)
    };
    let outer = move || {
        let controls = Column::new()
            .gap(16.0)
            .child(
                plain("inside")
                    .height(32.0)
                    .enabled(move || !disabled.get()),
            )
            .child(plain("off").height(32.0).enabled(false))
            .child(
                Select::new(["First", "Second", "Third", "Fourth"])
                    .control_style(ControlStyle::Native)
                    .height(32.0)
                    .test_id("list"),
            );
        let menu = || Menu::new("").item(MenuItem::new("Nothing", || {}));
        card("outer", 248.0, 224.0)
            .background(RED)
            .hidden(move || hidden.get())
            .context_menu(menu)
            .child(card("inner", 200.0, 176.0).child(controls))
            .into()
    };
    let cover = |shown: Signal<bool>| {
        let up = Edges {
            top: -224.0,
            ..Edges::default()
        };
        let cover = Surface::new().width(248.0).height(224.0).margin(up);
        cover.hidden(move || !shown.get())
    };
    Column::new()
        .align(Align::Start)
        .padding(20.0)
        .child(Surface::new().height(230.0).hidden(move || !lower.get()))
        .child(show(move || !gone.get(), outer))
        .child(cover(lid).on_click(|| {}))
        .child(cover(glass).child(Text::new("Glass")))
        .into()
}

fn run_cards(drive: fn(&Driver)) {
    *DO.lock().unwrap() = None;
    let window = Window::new("Content", cards).size(420.0, 520.0);
    let done = run(App::new().window(window), WinUiBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
}

const ON: [&str; 2] = ["outer true", "inner true"];
const OFF: [&str; 2] = ["inner false", "outer false"];

impl Driver {
    /// What is told of hovers after `at`, when nothing more comes. Those that
    /// end together in one order.
    fn hovers(&self, at: usize) -> Vec<String> {
        // What XAML makes of a change it tells with a frame.
        std::thread::sleep(Duration::from_millis(250));
        self.settle();
        let mut said = self.since(at);
        said.retain(|line| {
            !line.starts_with("focus") && (line.ends_with(" true") || line.ends_with(" false"))
        });
        if said.iter().all(|line| line.ends_with(" false")) {
            said.sort();
        }
        said
    }

    /// The pointer goes away, and then to `(x, y)` of `id`.
    fn rest(&self, id: &str, x: f64, y: f64) {
        self.away();
        self.hovers(0);
        let at = self.mark();
        desk::move_to(self.at(id, x, y));
        let said = self.hovers(at);
        check(&format!("onto {id}"), said == ON, said);
    }

    /// `act` with the pointer still tells `still`, and a move after it `moved`.
    fn while_still(&self, what: &str, act: impl FnOnce(), still: &[&str], moved: &[&str]) {
        let at = self.mark();
        act();
        let first = self.hovers(at);
        let at = self.mark();
        desk::nudge();
        let then = self.hovers(at);
        check(what, first == still && then == moved, (first, then));
    }

    fn app_does(&self, what: &'static str, still: &[&str]) {
        let act = || {
            let at = self.mark();
            *DO.lock().unwrap() = Some(what);
            check(
                what,
                wait(|| self.since(at).iter().any(|l| l == "done")),
                (),
            );
        };
        self.while_still(what, act, still, &[]);
    }
}

fn still(d: &Driver) {
    for id in ["inside", "off"] {
        d.rest(id, 20.0, 10.0);
        d.app_does("hide", &OFF);
        d.app_does("show", &ON);
        // Nobody is there any more to be told.
        d.app_does("remove", &[]);
        d.app_does("add", &ON);
        d.app_does("move off", &OFF);
        d.app_does("move back", &ON);
        d.app_does("disable", &[]);
        d.app_does("enable", &[]);
    }
    d.away();
    d.hovers(0);
    // Under a pointer that never was over them.
    d.app_does("hide", &[]);
    let at = d.mark();
    d.app_does("show", &[]);
    check("nothing far from it", d.hovers(at).is_empty(), d.since(at));
}

pub fn at_rest() {
    run_cards(still);
}

fn covers(d: &Driver) {
    for id in ["inside", "outer"] {
        let at = if id == "outer" { 4.0 } else { 20.0 };
        d.rest("inside", 20.0, 10.0);
        if id == "outer" {
            desk::move_to(d.at("outer", at, at));
            d.hovers(0);
            desk::move_to(d.at("inner", at, at));
            d.hovers(0);
        }
        d.app_does("raise a lid", &OFF);
        d.app_does("drop the lid", &ON);
        d.app_does("raise glass", &[]);
        d.app_does("drop the glass", &[]);
        for opens in ["open an overlay", "open a dialog"] {
            d.app_does(opens, &OFF);
            d.app_does("close it", &ON);
        }
    }
    let _ = desk::capture_screen("hover-covers.bmp");
    // An alert blocks the window wherever it is. What was over it is not the
    // content's: as that goes, the next move brings the hover.
    d.rest("inside", 20.0, 10.0);
    d.app_does("ask", &OFF);
    d.while_still("the alert goes", || d.key(VK_ESCAPE), &[], &ON);
    d.rest("inner", 4.0, 60.0);
    let at = d.mark();
    desk::right_click(d.at("inner", 4.0, 60.0));
    d.settle();
    desk::move_to(d.at("inner", 24.0, 76.0));
    let said = d.hovers(at);
    check("the pointer on its menu", said == OFF, said);
    d.while_still("its menu goes", || d.key(VK_ESCAPE), &[], &ON);
    d.rest("list", 20.0, 10.0);
    let open = || {
        desk::press_here();
        desk::release();
    };
    d.while_still("the list opens", open, &OFF, &[]);
    d.while_still("the list goes", || d.key(VK_ESCAPE), &[], &ON);
}

pub fn covered() {
    run_cards(covers);
}

const ROWS: usize = 20;

fn rows() -> View {
    let rows = Column::new();
    let rows = (0..ROWS).fold(rows, |rows, i| {
        let row = Surface::new()
            .width(200.0)
            .height(40.0)
            .on_hover(over(format!("row {i}")));
        rows.child(
            row.test_id(format!("row {i}"))
                .child(Text::new(format!("Row {i}"))),
        )
    });
    let last = FocusHandle::new();
    let end = last.clone();
    interval(20, move || {
        if DO.lock().unwrap().take().is_some() {
            last.scroll_to_visible();
            say("done");
        }
    })
    .detach();
    let rows = rows.child(plain("end").focus_handle(&end));
    let view = Surface::new()
        .width(240.0)
        .height(220.0)
        .child(Scroll::new(rows));
    Column::new()
        .padding(20.0)
        .child(view.test_id("view"))
        .into()
}

fn scrolls(d: &Driver) {
    d.away();
    let at = d.mark();
    let place = d.at("view", 50.0, 95.0);
    desk::move_to(place);
    let said = d.hovers(at);
    check("onto a row", said == ["row 2 true"], said);
    // The one that the last line says, and its number of ends.
    let under = || {
        let at = |i: &usize| {
            let r = d.rect(&format!("row {i}"));
            place.y >= r.top && place.y < r.bottom
        };
        (0..ROWS).find(at).map(|i| format!("row {i}"))
    };
    let moved = |what: &str, was: Option<String>, at: usize| {
        let said = d.hovers(at);
        let now = under();
        let mut open: Vec<String> = was.iter().cloned().collect();
        let mut good = now != was;
        for line in &said {
            let (row, on) = line.rsplit_once(' ').unwrap();
            good &= (on == "true") != open.iter().any(|open| open == row);
            open.retain(|open| open != row);
            if on == "true" {
                open.push(row.into());
            }
        }
        good &= open == now.iter().cloned().collect::<Vec<_>>();
        check(what, good, (&was, &now, &said));
        let at = d.mark();
        desk::nudge();
        let then = d.hovers(at);
        check(&format!("{what}, a move"), then.is_empty(), then);
        now
    };
    let mut row = Some("row 2".to_string());
    for notches in [1, 1, -1] {
        let at = d.mark();
        desk::wheel(place, notches);
        row = moved("the wheel", row, at);
    }
    let at = d.mark();
    *DO.lock().unwrap() = Some("scroll");
    wait(|| d.since(at).iter().any(|line| line == "done"));
    moved("the app scrolls", row, at);
}

pub fn scrolled() {
    let window = Window::new("Content", rows).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), scrolls);
    check("the app ends well", done.is_ok(), done);
}

fn presses(d: &Driver) {
    let go = |id: &str, x: f64, y: f64| {
        desk::move_to(d.at(id, x, y));
        beat();
    };
    let said = |what: &str, at: usize, want: &[&str]| {
        let said = d.hovers(at);
        check(what, said == want, said);
    };
    for id in ["inside", "off", "inner"] {
        let (x, y) = if id == "inner" {
            (6.0, 6.0)
        } else {
            (20.0, 10.0)
        };
        d.rest("inside", 20.0, 10.0);
        go(id, x, y);
        let at = d.mark();
        desk::press_here();
        said(&format!("{id}: pressed"), at, &[]);
        let at = d.mark();
        go("outer", 300.0, 100.0);
        said(&format!("{id}: dragged out"), at, &OFF);
        let at = d.mark();
        go("inner", 10.0, 10.0);
        said(&format!("{id}: and back"), at, &ON);
        let at = d.mark();
        go("outer", 300.0, 100.0);
        desk::release();
        said(&format!("{id}: let go outside"), at, &OFF);
        let at = d.mark();
        go("outer", 300.0, 110.0);
        said(&format!("{id}: a move there"), at, &[]);
        // What changes while it is held.
        d.rest("inside", 20.0, 10.0);
        go(id, x, y);
        desk::press_here();
        d.app_does("hide", &OFF);
        d.app_does("show", &ON);
        desk::release();
        let at = d.mark();
        d.away();
        said(&format!("{id}: away"), at, &OFF);
    }
    // A press that comes from outside.
    let at = d.mark();
    desk::press_here();
    go("inner", 10.0, 10.0);
    said("held over it from outside", at, &ON);
    let at = d.mark();
    desk::release();
    said("let go over it", at, &[]);
    d.away();
    d.hovers(0);
    // A finger, which is not where the cursor is.
    // SAFETY: input on a test machine.
    let ready = unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) };
    check("a finger", ready.is_ok(), ready);
    let place = d.at("inner", 6.0, 6.0);
    let on = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
    let finger = |does| {
        let done = fingers(&[(0, place, does)]);
        check("it is told", done.is_ok(), done);
    };
    let at = d.mark();
    finger(POINTER_FLAG_DOWN | on);
    for _ in 0..12 {
        finger(POINTER_FLAG_UPDATE | on);
    }
    // At once: a finger that Windows hears nothing of for a while is gone.
    let held = d.since(at);
    finger(POINTER_FLAG_UP);
    check("a finger that stays", held == ON, held);
    said("and goes", at, &[ON, OFF].concat());
}

pub fn pressed() {
    run_cards(presses);
}

/// A window of another thread over `at`, until `gone` is called.
fn lid(at: POINT) -> impl FnOnce() {
    let (end, ends) = std::sync::mpsc::channel::<()>();
    let (up, is_up) = std::sync::mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        // SAFETY: a window of this thread, of a system class.
        unsafe {
            let style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let (x, y) = (at.x - 30, at.y - 30);
            let (class, name) = (w!("BUTTON"), w!("Over it"));
            let shown = WS_POPUP | WS_VISIBLE;
            let hwnd = CreateWindowExW(
                style, class, name, shown, x, y, 60, 60, None, None, None, None,
            );
            let (hwnd, mut msg) = (hwnd.unwrap(), MSG::default());
            up.send(()).unwrap();
            while ends.try_recv().is_err() {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            DestroyWindow(hwnd).unwrap();
        }
    });
    is_up.recv().unwrap();
    move || {
        end.send(()).unwrap();
        thread.join().unwrap();
    }
}

fn windows(d: &Driver) {
    // One beside the other.
    let other = window("Other").expect("the other window");
    let flags = SWP_NOACTIVATE | SWP_NOSIZE;
    // SAFETY: windows of this process.
    unsafe {
        SetWindowPos(d.hwnd, None, 10, 10, 0, 0, flags).unwrap();
        SetWindowPos(other, None, 450, 10, 0, 0, flags).unwrap();
    }
    d.settle();
    let place = |x: f64, y: f64| {
        let at = d.at("inside", x, y);
        desk::move_to(at);
        at
    };
    d.rest("inside", 20.0, 10.0);
    let at = place(20.0, 10.0);
    let mut gone = None;
    d.while_still("a window comes over it", || gone = Some(lid(at)), &OFF, &[]);
    // What changes there makes XAML repeat where the pointer was.
    for change in ["move off", "move back", "hide", "show"] {
        d.app_does(change, &[]);
    }
    d.while_still("it goes", gone.unwrap(), &[], &ON);
    d.rest("inside", 20.0, 10.0);
    let mut r = RECT::default();
    // SAFETY: a plain query.
    unsafe { GetWindowRect(d.hwnd, &mut r) }.unwrap();
    let to = |x: i32| {
        let flags = SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER;
        // SAFETY: a window of this process.
        unsafe { SetWindowPos(d.hwnd, None, x, r.top, 0, 0, flags) }.unwrap();
    };
    d.while_still("its window moves off", || to(r.left + 440), &OFF, &[]);
    d.while_still("and back", || to(r.left), &[], &ON);
    // Out of the window in one step.
    let at = d.mark();
    desk::move_to(POINT {
        x: r.right + 200,
        y: r.bottom - 20,
    });
    let said = d.hovers(at);
    check("out in one step", said == OFF, said);
    // And from one window to the other.
    d.rest("inside", 20.0, 10.0);
    let there = desk::to_screen(other, 60, 60);
    for _ in 0..2 {
        let at = d.mark();
        desk::move_to(there);
        let mut said = d.hovers(at);
        said.sort();
        let all = ["inner false", "outer false", "there true"];
        check("to the other window", said == all, said);
        let at = d.mark();
        desk::move_to(d.at("inside", 20.0, 10.0));
        let mut said = d.hovers(at);
        said.sort();
        let all = ["inner true", "outer true", "there false"];
        check("and back to this one", said == all, said);
    }
    // The other one over it: what changes behind is no news for what it hovers.
    let (at, mut r) = (d.at("inside", 20.0, 10.0), RECT::default());
    // SAFETY: a plain query.
    unsafe { GetWindowRect(other, &mut r) }.unwrap();
    let to = |x: i32, y: i32| {
        let flags = SWP_NOACTIVATE | SWP_NOSIZE;
        // SAFETY: a window of this process.
        unsafe { SetWindowPos(other, Some(HWND_TOP), x, y, 0, 0, flags) }.unwrap();
    };
    let over = || to(r.left + at.x - there.x, r.top + at.y - there.y);
    let all = ["inner false", "outer false", "there true"];
    d.while_still("the other window comes over it", over, &all, &[]);
    for change in ["move off", "move back", "hide", "show"] {
        d.app_does(change, &[]);
    }
    let all = ["there false", "outer true", "inner true"];
    d.while_still("and goes aside", || to(r.left, r.top), &all, &[]);
    // The driver closes its own; the app ends with the last one.
    // SAFETY: a plain message.
    unsafe { PostMessageW(Some(other), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
}

pub fn in_windows() {
    *DO.lock().unwrap() = None;
    let there = || {
        let card = Surface::new()
            .width(200.0)
            .height(200.0)
            .on_hover(over("there"));
        Column::new().child(card).into()
    };
    let app = App::new()
        .window(Window::new("Content", cards).size(420.0, 520.0))
        .window(Window::new("Other", there).size(300.0, 300.0));
    let done = run(app, WinUiBackend::new(), windows);
    check("the app ends well", done.is_ok(), done);
}

/// A tooltip is a window of its own, by the pointer: the surface it is for
/// stays hovered.
pub fn with_tip() {
    let tipped = || {
        let card = Surface::new()
            .width(200.0)
            .height(200.0)
            .on_hover(over("card"));
        let card = card.tooltip("What it is").test_id("card");
        Column::new().padding(20.0).child(card).into()
    };
    let window = Window::new("Content", tipped).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        d.away();
        let at = d.mark();
        for x in [90.0, 92.0, 94.0] {
            desk::move_to(d.at("card", x, 100.0));
            beat();
        }
        let class = w!("Microsoft.UI.Content.PopupWindowSiteBridge");
        d.until("the tooltip", || shown(None, class).is_some());
        std::thread::sleep(Duration::from_millis(500));
        let said = d.hovers(at);
        check("under its tooltip", said == ["card true"], said);
        let at = d.mark();
        d.away();
        let said = d.hovers(at);
        check("away from it", said == ["card false"], said);
    });
    check("the app ends well", done.is_ok(), done);
}

/// An app that sends its tree itself: a card, a smaller one in it, and a surface
/// beside them that can be modal. What an app draws with `Dialog` covers all of
/// the window.
struct Beside(WinUiBackend);

const INNER: NodeId = NodeId(3);
const ASIDE: NodeId = NodeId(4);
static TO_APP: Mutex<Option<UiHandle>> = Mutex::new(None);

impl Backend for Beside {
    fn run(self, core: UiCore) -> Result<(), AluError> {
        let [root, outer] = [1, 2].map(NodeId);
        let sized = |id: NodeId, width: f32, height: f32, name: &str| {
            let mut style = Style::default();
            style.width = Dim::Px(width);
            style.height = Dim::Px(height);
            let kind = NodeKind::Surface;
            let prop = Prop::AccessibilityIdentifier(name.into());
            [
                Op::CreateNode { id, kind },
                Op::SetStyle { id, style },
                Op::SetProp { id, prop },
            ]
        };
        let insert = |parent, child| Op::InsertChild {
            parent,
            child,
            before: None,
        };
        let kind = NodeKind::Column;
        let mut ops = vec![Op::CreateNode { id: root, kind }];
        ops.extend(sized(outer, 200.0, 160.0, "outer"));
        ops.extend(sized(INNER, 120.0, 100.0, "inner"));
        ops.extend(sized(ASIDE, 60.0, 30.0, "aside"));
        for id in [outer, INNER] {
            let events = EventMask::HOVER;
            ops.push(Op::Listen { id, events });
        }
        ops.extend([
            insert(root, outer),
            insert(outer, INNER),
            insert(root, ASIDE),
        ]);
        ops.push(Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new("Content"),
            root,
        });
        let asked = core.apply_ops(&ops);
        check("its tree", asked.is_ok(), asked);
        let app = core.handle();
        core.set_app_event_sink(move |events| {
            for event in events {
                match event {
                    AppEvent::Node {
                        id,
                        kind: NodeEventKind::HoverChanged(on),
                        ..
                    } => {
                        let name = if id == INNER { "inner" } else { "outer" };
                        say(format!("{name} {on}"));
                    }
                    // Its window stays until it says so, and the app with it.
                    AppEvent::Window {
                        window,
                        kind: WindowEventKind::CloseRequested,
                    } => {
                        let _ = app.post_ops(vec![Op::CloseWindow { window }]);
                    }
                    _ => {}
                }
            }
        });
        *TO_APP.lock().unwrap() = Some(core.handle());
        self.0.run(core)
    }
}

/// Behind a modal surface nothing is hovered, wherever the pointer is, and it is
/// again as that goes.
pub fn behind_modal() {
    let backend = Beside(WinUiBackend::new().in_shell());
    let done = run_by(App::new(), backend, |d| {
        let modal = |what: &str, on: bool, still: &[&str]| {
            let act = || {
                let (id, prop) = (ASIDE, Prop::Modal(on));
                let app = TO_APP.lock().unwrap();
                let posted = app
                    .as_ref()
                    .unwrap()
                    .post_ops(vec![Op::SetProp { id, prop }]);
                check("posted", posted.is_ok(), posted);
            };
            d.while_still(what, act, still, &[]);
        };
        d.rest("inner", 20.0, 10.0);
        modal("it is modal", true, &OFF);
        modal("and not any more", false, &ON);
        d.away();
        d.hovers(0);
        modal("modal, far from the pointer", true, &[]);
        let at = d.mark();
        desk::move_to(d.at("inner", 20.0, 10.0));
        let said = d.hovers(at);
        check("onto what is behind it", said.is_empty(), said);
        modal("and it goes", false, &ON);
    });
    check("the app ends well", done.is_ok(), done);
}
