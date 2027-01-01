//! The menus the shell draws over the content, for `content_probe`:
//! `menu-outside` (what ends one: a press beside it, by the mouse and by a
//! finger, and another window; and a press while the keyboard is in the bar)
//! and `menu-outside-plain` (the same with the controls of Windows, whose
//! answers count).

use aluminium_windows::WindowsBackend;
use windows::core::{w, PCWSTR};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_F10};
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
fn shown(parent: Option<HWND>, class: PCWSTR) -> Option<HWND> {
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

fn is_open() -> bool {
    shown(None, w!("AluminiumMenu")).is_some()
}

/// A place in the strip of `class`: `x` from its left, or from its right if
/// that is less than nothing.
fn in_strip(d: &Driver, class: PCWSTR, x: i32) -> POINT {
    let strip = shown(Some(d.hwnd), class).expect("the strip");
    let mut r = RECT::default();
    // SAFETY: a plain query.
    unsafe { GetWindowRect(strip, &mut r) }.unwrap();
    POINT {
        x: if x < 0 { r.right + x } else { r.left + x },
        y: (r.top + r.bottom) / 2,
    }
}

fn finger(at: POINT) {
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
