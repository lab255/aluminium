//! The menus the shell draws over the content, for `content_probe`:
//! `menu-outside` (what ends one: a press beside it, by the mouse and by a
//! finger, and another window; and a press while the keyboard is in the bar)
//! and `menu-asked` (whose context menu opens, by the mouse, the keyboard and a
//! finger, and where). `menu-outside-plain` and `menu-asked-plain` are the
//! same with the controls of Windows, whose answers count. `menu-keys` and
//! `menu-keys-plain`: Alt, F10 and Alt with a letter reach the menu bar,
//! and Alt+F4 and Alt+Space the window, once each.

use std::sync::atomic::AtomicBool;

use aluminium_windows::WindowsBackend;
use windows::core::{w, PCWSTR};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_APPS, VK_DOWN, VK_F, VK_F10, VK_F4, VK_MENU, VK_SHIFT, VK_SPACE, VK_X,
};
use windows::Win32::UI::Input::Pointer::{
    InitializeTouchInjection, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE,
    POINTER_FLAG_UP, POINTER_FLAG_UPDATE, TOUCH_FEEDBACK_NONE,
};
use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;

use super::press_cases::fingers;
use super::surface_cases::{beat, RED};
use super::*;

/// The controls are below the menus.
fn view() -> View {
    Column::new()
        .padding(20.0)
        .gap(10.0)
        .child(Surface::new().height(300.0))
        .child(plain("one"))
        .child(
            Surface::new()
                .width(200.0)
                .height(50.0)
                .background(RED)
                .on_hover(|on| say(format!("hover {on}")))
                .on_click(|| say("clicked pad"))
                .test_id("pad"),
        )
        .into()
}

fn menus() -> App {
    let bar = || {
        let items = Menu::new("File").item(MenuItem::new("New", || say("menu New")));
        MenuBar::new().menu(items.item(MenuItem::new("Open", || say("menu Open"))))
    };
    let window = Window::new("Content", view).size(420.0, 520.0);
    // More than fit: the last ones are in the "…" menu.
    let tools = || {
        let names = ["First tool", "Second tool", "Third tool", "Fourth tool"];
        let more = ["Fifth tool", "Sixth tool"];
        names
            .into_iter()
            .chain(more)
            .fold(Toolbar::new(), |bar, name| {
                bar.item(ToolbarItem::button(name).on_action(move || say(name)))
            })
    };
    App::new().menu_bar(bar).window(window.toolbar(tools))
}

/// The shown window of `class` in `parent`, or on the screen, of this process.
pub(super) fn shown(parent: Option<HWND>, class: PCWSTR) -> Option<HWND> {
    let mut after = None;
    loop {
        // SAFETY: plain queries.
        unsafe {
            let next = FindWindowExW(parent, after, class, None).ok()?;
            let mut pid = 0;
            GetWindowThreadProcessId(next, Some(&mut pid));
            if pid == std::process::id() && IsWindowVisible(next).as_bool() {
                return Some(next);
            }
            after = Some(next);
        }
    }
}

pub(super) fn is_open() -> bool {
    shown(None, w!("AluminiumMenu")).is_some()
}

/// A place in the strip of `class`: `x` from its left, or from its right if
/// that is less than nothing.
pub(super) fn in_strip(d: &Driver, class: PCWSTR, x: i32) -> POINT {
    let strip = shown(Some(d.hwnd), class).expect("the strip");
    let mut r = RECT::default();
    // SAFETY: a plain query.
    unsafe { GetWindowRect(strip, &mut r) }.unwrap();
    POINT {
        x: if x < 0 { r.right + x } else { r.left + x },
        y: (r.top + r.bottom) / 2,
    }
}

pub(super) fn finger(at: POINT) {
    let on = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
    for does in [
        POINTER_FLAG_DOWN | on,
        POINTER_FLAG_UPDATE | on,
        POINTER_FLAG_UP,
    ] {
        let done = fingers(&[(0, at, does)]);
        if done.is_err() {
            check("a finger", false, done);
        }
    }
}

fn cases(d: &Driver) {
    // SAFETY: input on a test machine.
    let ready = unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) };
    check("a finger to press with", ready.is_ok(), ready);
    let bar = in_strip(d, w!("AluminiumMenuBar"), 20);
    let more = in_strip(d, w!("AluminiumCommandBar"), -24);
    let _ = desk::capture_screen("menus.bmp");
    for (menu, title) in [("the bar's", bar), ("the more", more)] {
        let open = || {
            // Away from it first: a press on its title would close it.
            desk::move_to(d.at("one", 5.0, 16.0));
            d.settle();
            desk::click(title);
            check(&format!("{menu} menu is open"), wait(is_open), ());
            d.settle();
        };
        let ended = |what: &str, at: usize, lines: &[&str]| {
            let gone = wait(|| !is_open());
            d.settle();
            let mut said = d.since(at);
            said.retain(|line| !line.starts_with("focus") && !line.starts_with("hover"));
            check(&format!("{menu} menu, {what}: it goes"), gone, ());
            check(&format!("{menu} menu, {what}: told"), said == lines, said);
            if !gone {
                desk::key_with(VK_ESCAPE, None);
                check("Escape then", wait(|| !is_open()), ());
            }
            beat();
        };

        open();
        let _ = desk::capture_screen(&format!("open-{}.bmp", menu.replace(['\'', ' '], "")));
        let at = d.mark();
        desk::move_to(d.at("pad", 100.0, 25.0));
        beat();
        d.told(
            &format!("{menu} menu: nothing under it is hovered"),
            at,
            &[],
        );
        // The press does what it does without a menu, too.
        let at = d.mark();
        d.click("one");
        ended("a press on a button", at, &["clicked one"]);

        open();
        let at = d.mark();
        desk::press(d.at("pad", 100.0, 25.0));
        check(
            &format!("{menu} menu goes with the press, not the release"),
            wait(|| !is_open()),
            (),
        );
        desk::release();
        ended("a press on a surface", at, &["clicked pad"]);

        open();
        let at = d.mark();
        desk::move_to(d.at("pad", 100.0, 25.0));
        beat();
        desk::right(true);
        beat();
        desk::right(false);
        ended("the right button", at, &[]);

        open();
        let at = d.mark();
        finger(d.at("one", 20.0, 16.0));
        ended("a finger on a button", at, &["clicked one"]);

        for (by, press) in [
            ("the mouse", desk::click as fn(POINT)),
            ("a finger", finger),
        ] {
            open();
            let at = d.mark();
            press(title);
            ended(&format!("{by} on what it hangs from"), at, &[]);
        }

        open();
        let at = d.mark();
        d.leave();
        ended("another window", at, &[]);
        d.come_back();
    }

    // The keyboard is in the bar, and no menu is open.
    d.click("pad");
    d.settle();
    d.key(VK_F10);
    d.settle();
    let at = d.mark();
    d.click("one");
    d.ends(
        "a press ends the keyboard's turn in the bar",
        at,
        &["clicked one"],
    );
    d.key(VK_DOWN);
    beat();
    check("the next key opens no menu", !is_open(), ());
    d.click("pad");
    d.settle();
    d.key(VK_F10);
    d.settle();
    d.key(VK_DOWN);
    check("it does in the bar", wait(is_open), ());
    d.key(VK_ESCAPE);
    d.key(VK_ESCAPE);
    check("Escape then", wait(|| !is_open()), ());
}

pub fn outside() {
    let done = run(menus(), WinUiBackend::new(), cases);
    check("the app ends well", done.is_ok(), done);
}

pub fn outside_plain() {
    let done = run_by(menus(), WindowsBackend::new(), cases);
    check("the app ends well", done.is_ok(), done);
}

/// What each of them opens says whose it is.
fn menu_of(name: &'static str) -> impl Fn() -> Menu {
    move || {
        say(format!("asked {name}"));
        Menu::new("")
            .item(MenuItem::new("Do", move || say(format!("did {name}"))))
            .item(MenuItem::new("Else", || {}))
    }
}

/// The app is to open an alert by itself.
static ALERT: AtomicU32 = AtomicU32::new(0);

fn with_menus() -> View {
    interval(20, || {
        if ALERT.swap(0, Ordering::SeqCst) != 0 {
            show_alert(AlertOptions::new("Sure?"), |_| say("answered"));
        }
    })
    .detach();
    let native = ControlStyle::Native;
    let lines = LogHandle::new();
    lines.append("one\ntwo");
    let pad = Surface::new()
        .background(RED)
        .padding(10.0)
        .height(90.0)
        .on_click(|| say("clicked pad"))
        .context_menu(menu_of("pad"))
        .child(
            Column::new()
                .gap(6.0)
                .child(Text::new("inside").test_id("inside"))
                .child(plain("deep")),
        );
    Column::new()
        .padding(20.0)
        .gap(8.0)
        .child(plain("one").context_menu(menu_of("one")))
        .child(plain("none"))
        .child(plain("off").enabled(false).context_menu(menu_of("off")))
        .child(pad.test_id("pad"))
        .child(
            Checkbox::new("check")
                .control_style(native)
                .on_toggle(|on| say(format!("check {on}")))
                .context_menu(menu_of("check"))
                .test_id("check"),
        )
        .child(
            Switch::new()
                .control_style(native)
                .on_toggle(|on| say(format!("switch {on}")))
                .context_menu(menu_of("switch"))
                .test_id("switch"),
        )
        .child(
            Text::new("words to select")
                .selectable(true)
                .context_menu(menu_of("words"))
                .test_id("words"),
        )
        .child(
            NumberInput::new(0.0, 10.0)
                .control_style(native)
                .context_menu(menu_of("number"))
                .test_id("number"),
        )
        .child(
            Surface::new()
                .height(56.0)
                .context_menu(menu_of("around the log"))
                .child(LogView::new(&lines).height(56.0))
                .test_id("log"),
        )
        .child(
            TextInput::new()
                .control_style(native)
                .context_menu(menu_of("field"))
                .test_id("field"),
        )
        .into()
}

/// The left top of the menu that is open.
pub(super) fn menu_at() -> (i32, i32) {
    let mut r = RECT::default();
    if let Some(menu) = shown(None, w!("AluminiumMenu")) {
        // SAFETY: a plain query.
        let _ = unsafe { GetWindowRect(menu, &mut r) };
    }
    (r.left, r.top)
}

fn asked(d: &Driver) {
    // SAFETY: input on a test machine.
    let ready = unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) };
    check("a finger to press with", ready.is_ok(), ready);
    let _ = desk::capture_screen("asked.bmp");
    let heard = |at: usize| {
        let mut said = d.since(at);
        said.retain(|line| !line.starts_with("focus"));
        said
    };
    let right = |at: POINT| {
        desk::move_to(at);
        beat();
        desk::right(true);
        beat();
        desk::right(false);
    };
    // Open by now, near `from`, and its first item is that of `whose`.
    let opened = |what: &str, at: usize, whose: &str, from: POINT, by_key: bool| {
        check(&format!("{what}: a menu"), wait(is_open), ());
        d.settle();
        let (x, y) = menu_at();
        let near = (x - from.x).abs() < 40 && (y - from.y).abs() < 40;
        check(&format!("{what}: where"), near, (x - from.x, y - from.y));
        if !by_key {
            d.key(VK_DOWN);
        }
        d.key(VK_RETURN);
        check(&format!("{what}: it goes"), wait(|| !is_open()), ());
        d.settle();
        let (said, want) = (
            heard(at),
            [format!("asked {whose}"), format!("did {whose}")],
        );
        check(&format!("{what}: told"), said == want, said);
    };

    for (on, whose) in [
        ("one", "one"),
        ("off", "off"),
        ("inside", "pad"),
        ("deep", "pad"),
        ("pad", "pad"),
        ("words", "words"),
        ("number", "number"),
    ] {
        let at = d.mark();
        let from = d.at(on, 12.0, 8.0);
        right(from);
        opened(&format!("a right click on {on}"), at, whose, from, false);
    }
    for (on, what) in [
        ("none", "without a menu"),
        ("field", "a field, which has its own"),
        ("log", "a log, which has its own"),
    ] {
        let at = d.mark();
        right(d.at(on, 12.0, 8.0));
        beat();
        d.settle();
        let said = heard(at);
        check(what, said.is_empty() && !is_open(), said);
        d.key(VK_ESCAPE);
        d.settle();
    }

    for (on, whose) in [("one", "one"), ("deep", "pad"), ("number", "number")] {
        for (key, with, name) in [
            (VK_F10, Some(VK_SHIFT), "Shift+F10"),
            (VK_APPS, None, "the key"),
        ] {
            d.focus(on);
            d.settle();
            let at = d.mark();
            let id = if whose == "pad" { "pad" } else { on };
            let r = d.rect(id);
            desk::key_with(key, with);
            let middle = POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            };
            opened(&format!("{name} on {on}"), at, whose, middle, true);
        }
    }

    // A long press, and the finger goes up with the menu open.
    for (on, whose) in [
        ("one", "one"),
        ("deep", "pad"),
        ("pad", "pad"),
        ("check", "check"),
        ("switch", "switch"),
    ] {
        let (at, from) = (d.mark(), d.at(on, 12.0, 8.0));
        let held = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        let mut done = fingers(&[(0, from, POINTER_FLAG_DOWN | held)]);
        let from_now = std::time::Instant::now();
        while done.is_ok() && from_now.elapsed() < Duration::from_millis(1500) {
            done = fingers(&[(0, from, POINTER_FLAG_UPDATE | held)]);
        }
        println!("HELD {done:?}: open {}", is_open());
        let up = fingers(&[(0, from, POINTER_FLAG_UP)]);
        check("a finger", up.is_ok(), up);
        opened(&format!("a long press on {on}"), at, whose, from, false);
    }

    // What ends it.
    let open = || {
        right(d.at("one", 12.0, 8.0));
        check("open", wait(is_open), ());
        d.settle();
    };
    open();
    let at = d.mark();
    d.click("none");
    check("a press beside it", wait(|| !is_open()), ());
    d.ends("the press does its work", at, &["clicked none"]);
    open();
    let at = d.mark();
    right(d.at("words", 12.0, 8.0));
    d.until("another is asked for", || heard(at) == ["asked words"]);
    check("it is open", wait(is_open), ());
    d.key(VK_ESCAPE);
    check("Escape", wait(|| !is_open()), ());
    open();
    d.leave();
    check("another window", wait(|| !is_open()), ());
    d.come_back();

    // A dialog comes over it, and it can be asked for again after that.
    open();
    ALERT.store(1, Ordering::SeqCst);
    d.until("the alert", || window("Sure?").is_some());
    check("the alert ends it", wait(|| !is_open()), ());
    let at = d.mark();
    right(d.at("one", 12.0, 8.0));
    beat();
    d.settle();
    check(
        "none behind the alert",
        heard(at).is_empty() && !is_open(),
        heard(at),
    );
    d.key(VK_ESCAPE);
    d.until("the answer", || heard(at) == ["answered"]);
    d.settle();
    let at = d.mark();
    let from = d.at("one", 12.0, 8.0);
    right(from);
    opened("after the alert", at, "one", from, false);
}

fn asks() -> App {
    App::new().window(Window::new("Content", with_menus).size(420.0, 600.0))
}

pub fn asked_in_content() {
    let done = run(asks(), WinUiBackend::new(), asked);
    check("the app ends well", done.is_ok(), done);
}

pub fn asked_plain() {
    let done = run_by(asks(), WindowsBackend::new(), asked);
    check("the app ends well", done.is_ok(), done);
}

/// The window stays open when it is asked to close.
static KEEP: AtomicBool = AtomicBool::new(false);

/// A native button and text field, and a surface, in a window with a menu bar.
fn typed_from() -> View {
    on_close_requested(|| {
        say("asked to close");
        match KEEP.load(Ordering::SeqCst) {
            true => CloseDecision::Cancel,
            false => CloseDecision::Close,
        }
    });
    Column::new()
        .padding(20.0)
        .gap(10.0)
        .child(Surface::new().height(200.0))
        .child(plain("one"))
        .child(
            TextInput::new()
                .control_style(ControlStyle::Native)
                .on_input(|text| say(format!("typed {text}")))
                .test_id("field"),
        )
        .child(
            Surface::new()
                .width(200.0)
                .height(50.0)
                .background(RED)
                .on_click(|| say("clicked pad"))
                .test_id("pad"),
        )
        .into()
}

/// What Alt and a key ask of the window itself: once for each press.
fn commands(d: &Driver) {
    // A driver that gives up must not leave the app standing.
    struct Kept;
    impl Drop for Kept {
        fn drop(&mut self) {
            KEEP.store(false, Ordering::SeqCst);
        }
    }
    KEEP.store(true, Ordering::SeqCst);
    let _kept = Kept;
    let system = || shown(None, w!("#32768")).is_some();
    for on in ["one", "field", "pad"] {
        d.click(on);
        d.until("the click gives the focus", || d.focused() == on);
        d.settle();
        for press in ["Alt+F4", "Alt+F4 again"] {
            let at = d.mark();
            d.key_with(VK_F4, VK_MENU);
            d.until("the window is asked", || !d.since(at).is_empty());
            // A second one would come behind it.
            beat();
            d.settle();
            let said = d.since(at);
            let once = said == ["asked to close"];
            check(&format!("{on}: {press} asks once"), once, said);
        }
        let at = d.mark();
        d.key_with(VK_SPACE, VK_MENU);
        check(
            &format!("{on}: Alt+Space, the window's menu"),
            wait(system),
            (),
        );
        d.key(VK_ESCAPE);
        check("Escape", wait(|| !system()), ());
        beat();
        d.settle();
        check(&format!("{on}: it came once"), !system() && !is_open(), ());
        let said = d.since(at);
        let quiet = said.iter().all(|line| line.starts_with("focus"));
        check(&format!("{on}: the app hears nothing"), quiet, said);
        d.key(VK_ESCAPE);
        d.settle();
    }
}

fn bar_keys(d: &Driver) {
    for on in ["one", "field", "pad"] {
        d.click(on);
        d.until("the click gives the focus", || d.focused() == on);
        d.settle();
        let start = d.mark();
        // In the bar, the arrow opens the menu the keyboard is on.
        let in_bar = |what: &str, is: bool| {
            d.settle();
            d.key(VK_DOWN);
            let open = match is {
                true => wait(is_open),
                false => {
                    beat();
                    is_open()
                }
            };
            check(&format!("{on}: {what}"), open == is, open);
            if open {
                d.key(VK_ESCAPE);
                check("Escape", wait(|| !is_open()), ());
                d.key(VK_ESCAPE);
            }
            d.settle();
        };
        in_bar("no key yet", false);
        d.click(on);
        d.key(VK_MENU);
        d.settle();
        d.key(VK_MENU);
        in_bar("Alt again", false);
        d.click(on);
        d.key_with(VK_X, VK_MENU);
        in_bar("Alt, and a key no menu has", false);
        // With the controls of Windows the arrow has moved the focus.
        d.click(on);
        d.until("it has the focus", || d.focused() == on);
        d.key(VK_F10);
        in_bar("F10", true);
        d.key(VK_MENU);
        in_bar("Alt", true);
        d.key_with(VK_F, VK_MENU);
        check(&format!("{on}: Alt+F"), wait(is_open), ());
        d.key(VK_ESCAPE);
        check("Escape", wait(|| !is_open()), ());
        d.key(VK_ESCAPE);
        d.settle();
        let said = d.since(start);
        let has = d.focused();
        check(&format!("{on}: it keeps the focus"), has == on, has);
        let typed = said.iter().any(|line| line.starts_with("typed"));
        check(&format!("{on}: nothing is typed"), !typed, said);
    }
    commands(d);
    // A press while Alt is down.
    d.click("one");
    d.settle();
    desk::key_half(VK_MENU, false);
    beat();
    d.click("one");
    d.settle();
    desk::key_half(VK_MENU, true);
    d.settle();
    d.key(VK_DOWN);
    beat();
    check("Alt, and a press with it", !is_open(), ());
    // Alt goes down here and up elsewhere.
    desk::key_half(VK_MENU, false);
    beat();
    d.leave();
    desk::key_half(VK_MENU, true);
    d.come_back();
    desk::key_half(VK_MENU, true);
    d.settle();
    d.key(VK_DOWN);
    beat();
    check("Alt, and another window", !is_open(), ());
}

fn with_bar() -> App {
    let bar = || {
        let items = Menu::new("File").item(MenuItem::new("New", || say("menu New")));
        MenuBar::new().menu(items)
    };
    let window = Window::new("Content", typed_from).size(420.0, 460.0);
    App::new().menu_bar(bar).window(window)
}

pub fn keys() {
    let done = run(with_bar(), WinUiBackend::new(), bar_keys);
    check("the app ends well", done.is_ok(), done);
}

pub fn keys_plain() {
    let done = run_by(with_bar(), WindowsBackend::new(), bar_keys);
    check("the app ends well", done.is_ok(), done);
}

/// An Edit menu that is all of the bar: what of it is where, for [`choose`].
pub(super) fn edit_bar() -> MenuBar {
    let roles = [
        MenuRole::Undo,
        MenuRole::Cut,
        MenuRole::Copy,
        MenuRole::Paste,
        MenuRole::Delete,
        MenuRole::SelectAll,
    ];
    let all = roles.into_iter().map(MenuItem::role);
    MenuBar::new().menu(all.fold(Menu::new("Edit"), Menu::item))
}

/// Its item `nth`, from 1, as the user picks it: the mouse opens the menu.
pub(super) fn choose(d: &Driver, nth: usize) {
    desk::click(in_strip(d, w!("AluminiumMenuBar"), 20));
    d.until("the Edit menu", is_open);
    for _ in 0..nth {
        d.key(VK_DOWN);
    }
    d.key(VK_RETURN);
    d.until("it goes", || !is_open());
    d.settle();
}
