//! `content_probe table-press`, `table-busy`, `table-keys`, `table-menu` and
//! `table-touch`: what the user does with the rows of a native table, and what the app
//! hears of it. The first four are there with `-plain` too, the same with the controls of Windows, whose
//! answers count. `table-rings` takes pictures of where the focus is.

use aluminium_core::components::content::Activation;
use aluminium_core::theme::Theme;
use aluminium_windows::WindowsBackend;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_A, VK_APPS, VK_DOWN, VK_END, VK_F10, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_UP,
};
use windows::Win32::UI::Input::Pointer::*;

use super::menu_cases::{finger, is_open, menu_at};
use super::press_cases::fingers;
use super::table_cases::{around, table, State};
use super::*;

/// Longer than two clicks may be apart to be one double click.
pub(super) const APART: Duration = Duration::from_millis(700);

/// The app says what is chosen, what was activated, and whose menu was asked for.
fn view() -> View {
    let state = State::new(1000);
    let chosen = state.chosen;
    effect(move || {
        let now = chosen.get();
        if !now.is_empty() {
            say(format!("chosen {}", short(&now)));
        }
    });
    let table = table(&state, false)
        .activation(Activation::DoubleClick)
        .on_activate(|rows| say(format!("activated {rows:?}")))
        .context_menu(|rows| {
            let does = MenuItem::new("Do it", move || say(format!("did {rows:?}")));
            Menu::new("Rows").item(does)
        });
    Column::new()
        .child(around(table))
        .child(plain("OK").role(ButtonRole::Default))
        .into()
}

/// The first ones, and how many.
fn short(rows: &[u32]) -> String {
    match rows.len() {
        0..=4 => format!("{rows:?}"),
        many => format!("{many}"),
    }
}

fn app() -> App {
    app_in(WindowAppearance::System)
}

fn app_in(look: WindowAppearance) -> App {
    let window = Window::new("Content", view).size(420.0, 480.0);
    App::new().window(window.appearance(look))
}

fn with_winui(drive: fn(&Driver)) {
    let done = run(app(), WinUiBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
}

fn with_windows(drive: fn(&Driver)) {
    let done = run_by(app(), WindowsBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
}

impl Driver {
    /// Where row `n` is, or its first cell. One backend draws it, with its texts in the
    /// raw view, and the other tells another program of its rows.
    fn row_rect(&self, n: u32) -> Option<RECT> {
        self.text_rect(&format!("Row {n}"))
    }

    /// The same of what begins with `name`.
    pub(super) fn text_rect(&self, name: &str) -> Option<RECT> {
        let is_it = |element: &IUIAutomationElement| {
            // SAFETY: a plain read.
            let said = unsafe { element.CurrentName() }.unwrap_or_default();
            let said = said.to_string();
            (said.strip_prefix(name)).is_some_and(|rest| !rest.starts_with(char::is_numeric))
        };
        fn walk(
            d: &Driver,
            from: &IUIAutomationElement,
            is_it: &dyn Fn(&IUIAutomationElement) -> bool,
            deep: u32,
        ) -> Option<IUIAutomationElement> {
            let inside = d.inside(from);
            if let Some(found) = inside.iter().find(|element| is_it(element)) {
                return Some(found.clone());
            }
            let mut inside = inside.iter().filter(|_| deep > 0);
            inside.find_map(|element| walk(d, element, is_it, deep - 1))
        }
        let found = walk(self, &self.root, &is_it, 8)?;
        // SAFETY: a plain read.
        let at = unsafe { found.CurrentBoundingRectangle() }.ok()?;
        (at.bottom > at.top).then_some(at)
    }

    /// A place on row `n`.
    fn on_row(&self, n: u32) -> POINT {
        let found = wait(|| self.row_rect(n).is_some());
        assert!(found, "no row {n}");
        let r = self.row_rect(n).unwrap();
        POINT {
            x: r.left + 8,
            y: (r.top + r.bottom) / 2,
        }
    }

    fn click_with(&self, n: u32, key: VIRTUAL_KEY) {
        let at = self.on_row(n);
        desk::key_half(key, false);
        desk::click(at);
        desk::key_half(key, true);
    }

    /// What the app says of the rows after `at`, and no more than that.
    pub(super) fn rows_told(&self, what: &str, at: usize, lines: &[&str]) {
        let rows = || {
            let mut said = self.since(at);
            said.retain(|line| !line.starts_with("focus"));
            said
        };
        wait(|| rows().len() >= lines.len());
        self.settle();
        check(what, rows() == lines, rows());
    }
}

fn presses(d: &Driver) {
    let said = |what: &str, act: &dyn Fn(), lines: &[&str]| {
        std::thread::sleep(APART);
        let at = d.mark();
        act();
        d.rows_told(what, at, lines);
    };
    said("a click", &|| desk::click(d.on_row(2)), &["chosen [2]"]);
    said("one that is chosen", &|| desk::click(d.on_row(2)), &[]);
    let from = d.on_row(3);
    said("nothing at the press", &|| desk::press(from), &[]);
    said(
        "nor let go over another",
        &|| {
            desk::move_to(d.on_row(5));
            desk::release();
        },
        &[],
    );
    let back = || {
        desk::press(from);
        desk::move_to(d.on_row(5));
        desk::move_to(from);
        desk::release();
    };
    said("back on the same", &back, &["chosen [3]"]);
    let more = || d.click_with(5, VK_SHIFT);
    said("with Shift up to it", &more, &["chosen [3, 4, 5]"]);
    let less = || d.click_with(4, VK_CONTROL);
    said("with Ctrl without it", &less, &["chosen [3, 5]"]);
    said("with Ctrl with it", &less, &["chosen [3, 4, 5]"]);
    let twice = |n| {
        let at = d.on_row(n);
        desk::click(at);
        desk::click(at);
    };
    said("two clicks", &|| twice(6), &["chosen [6]", "activated [6]"]);
    let other = || {
        desk::click(d.on_row(1));
        desk::click(d.on_row(2));
    };
    said("of two rows", &other, &["chosen [1]", "chosen [2]"]);

    // The app is faster.
    let first = d.on_row(0);
    said("nothing yet", &|| desk::press(first), &[]);
    let gone = || {
        d.table_app("remove 1");
        desk::release();
    };
    said("a row that went under the press", &gone, &["did remove 1"]);
    let from = d.on_row(4);
    said("nothing once more", &|| desk::press(from), &[]);
    let at = d.mark();
    d.table_app("ask");
    d.until("it asks", || window("Sure?").is_some());
    desk::release();
    d.settle();
    d.answer_in("Sure?", "No");
    d.rows_told("a dialog ends a press", at, &["did ask", "answered"]);
    said(
        "and after it",
        &|| desk::click(d.on_row(4)),
        &["chosen [4]"],
    );
}

/// The app is in the middle of something while the user clicks: each click is of its
/// own row, with its own keys, whatever came after it.
fn while_busy(d: &Driver) {
    let on = [1, 2, 3, 4].map(|n| d.on_row(n));
    let [one, two, three, four] = on;
    let said = |what: &str, act: &dyn Fn(), lines: &[&str]| {
        std::thread::sleep(APART);
        let at = d.mark();
        d.while_busy(act);
        let all: Vec<_> = ["did busy"].iter().chain(lines).copied().collect();
        d.rows_told(what, at, &all);
    };
    let with_control = |at: &[POINT]| {
        desk::key_half(VK_CONTROL, false);
        at.iter().for_each(|at| desk::click(*at));
        desk::key_half(VK_CONTROL, true);
    };
    said(
        "two with Ctrl",
        &|| with_control(&[two, three]),
        &["chosen [2]", "chosen [2, 3]"],
    );
    let down = || {
        desk::click(one);
        desk::press(four);
    };
    said("one, and a press that stays", &down, &["chosen [1]"]);
    let at = d.mark();
    desk::release();
    d.rows_told("until it is let go", at, &["chosen [4]"]);
    let twice = || {
        desk::click(two);
        desk::click(two);
    };
    let lines = ["chosen [2]", "activated [2]"];
    said("two on one row", &twice, &lines);
    let dragged = || {
        desk::click(one);
        desk::press(three);
        desk::move_to(four);
        desk::release();
    };
    said("one, and one that is none", &dragged, &["chosen [1]"]);
    let mixed = || {
        desk::click(two);
        with_control(&[four]);
    };
    said(
        "without Ctrl and with it",
        &mixed,
        &["chosen [2]", "chosen [2, 4]"],
    );
    // The keys and the clicks come by two ways, and not always in the same order.
    let others = || {
        with_control(&[two]);
        desk::click(four);
    };
    for (what, act, lines) in [
        (
            "the second with Ctrl",
            &mixed as &dyn Fn(),
            ["chosen [2]", "chosen [2, 4]"],
        ),
        (
            "the first with Ctrl",
            &others,
            ["chosen [1, 2]", "chosen [4]"],
        ),
    ] {
        let heard = (0..12).map(|_| {
            desk::click(one);
            d.settle();
            let at = d.mark();
            d.while_busy(act);
            wait(|| d.since(at).iter().any(|line| line == lines[1]));
            d.settle();
            let mut said = d.since(at);
            said.retain(|line| line.starts_with("chosen"));
            said
        });
        let others: Vec<_> = heard.filter(|said| said[..] != lines[..]).collect();
        check(&format!("{what}, 12 times"), others.is_empty(), others);
    }
}

pub fn busy() {
    with_winui(while_busy);
}

pub fn busy_plain() {
    with_windows(while_busy);
}

pub fn press() {
    with_winui(presses);
}

pub fn press_plain() {
    with_windows(presses);
}

fn by_keys(d: &Driver) {
    d.focus("top");
    let keys = |what: &str, act: &dyn Fn(), lines: &[&str]| {
        let at = d.mark();
        act();
        d.rows_told(what, at, lines);
    };
    let key = |key| move || desk::key_with(key, None);
    let with = |key, held| move || desk::key_with(key, Some(held));
    keys("Tab only brings the focus", &key(VK_TAB), &[]);
    keys(
        "Return is the default button's",
        &key(VK_RETURN),
        &["clicked OK"],
    );
    keys("down", &key(VK_DOWN), &["chosen [0]"]);
    keys("down again", &key(VK_DOWN), &["chosen [1]"]);
    keys("more", &with(VK_DOWN, VK_SHIFT), &["chosen [1, 2]"]);
    keys("and up", &key(VK_UP), &["chosen [1]"]);
    keys("Return", &key(VK_RETURN), &["activated [1]"]);
    keys("to the end", &key(VK_END), &["chosen [999]"]);
    d.until("which shows", || d.row_rect(999).is_some());
    let at = d.mark();
    d.key(VK_PRIOR);
    d.settle();
    let said = d.since(at);
    let good = said.len() == 1 && said[0] != "chosen [998]" && said[0].starts_with("chosen [99");
    check("a page up", good, said);
    keys("and back", &key(VK_NEXT), &["chosen [999]"]);
    keys("to the start", &key(VK_HOME), &["chosen [0]"]);
    d.until("which shows too", || d.row_rect(0).is_some());
    keys("the lead off", &with(VK_SPACE, VK_CONTROL), &[]);
    keys("and on", &with(VK_SPACE, VK_CONTROL), &["chosen [0]"]);
    keys("no room at the side", &key(VK_LEFT), &[]);
    keys("all", &with(VK_A, VK_CONTROL), &["chosen 1000"]);
    let typed = || {
        for key in "ROW 42".bytes() {
            desk::key_with(VIRTUAL_KEY(key.into()), None);
        }
    };
    let at = d.mark();
    typed();
    d.ends("typed", at, &["chosen [42]"]);
    d.until("the row shows", || d.row_rect(42).is_some());
    // The wheel does not take it out again.
    let over = d.on_row(42);
    desk::wheel(over, 60);
    std::thread::sleep(Duration::from_millis(60));
    let at = d.mark();
    desk::key_with(VK_DOWN, None);
    d.ends("a key while the wheel turns", at, &["chosen [43]"]);
    std::thread::sleep(Duration::from_secs(1));
    check("it stays in view", d.row_rect(43).is_some(), ());
    let at = d.mark();
    d.key(VK_TAB);
    d.until("Tab goes on", || d.focused() == "last");
    d.key_with(VK_TAB, VK_SHIFT);
    d.settle();
    d.key(VK_DOWN);
    d.rows_told("and back", at, &["chosen [44]"]);

    // Behind a dialog it has none.
    d.table_app("ask");
    d.until("it asks", || window("Sure?").is_some());
    let at = d.mark();
    d.key(VK_DOWN);
    d.key(VK_RETURN);
    d.rows_told("the keys are the dialog's", at, &["answered"]);
    let at = d.mark();
    d.key(VK_DOWN);
    d.rows_told("and the table's again", at, &["chosen [45]"]);
}

pub fn keys() {
    with_winui(by_keys);
}

pub fn keys_plain() {
    with_windows(by_keys);
}

fn menus(d: &Driver) {
    let right = |at: POINT| {
        desk::move_to(at);
        std::thread::sleep(Duration::from_millis(50));
        desk::right_click(at);
    };
    let opened = |what: &str, act: &dyn Fn(), from: Option<POINT>, lines: &[&str]| {
        std::thread::sleep(APART);
        let at = d.mark();
        act();
        check(&format!("{what}: a menu"), wait(is_open), ());
        d.settle();
        let (x, y) = menu_at();
        if let Some(from) = from {
            let far = (40.0 * d.scale()) as i32;
            let near = (x - from.x).abs() < far && (y - from.y).abs() < far;
            check(&format!("{what}: where"), near, (x - from.x, y - from.y));
        }
        // The first item, or the one that the keyboard already has.
        d.key(VK_HOME);
        d.key(VK_RETURN);
        check(&format!("{what}: it goes"), wait(|| !is_open()), ());
        d.rows_told(what, at, lines);
    };
    let on = d.on_row(3);
    let click = || right(on);
    opened(
        "a right click",
        &click,
        Some(on),
        &["chosen [3]", "did [3]"],
    );
    d.click_with(5, VK_SHIFT);
    d.settle();
    let on = d.on_row(4);
    let click = || right(on);
    opened("on what is chosen", &click, Some(on), &["did [3, 4, 5]"]);
    let lead = d.on_row(5);
    let keys = || desk::key_with(VK_F10, Some(VK_SHIFT));
    opened("Shift+F10", &keys, Some(lead), &["did [3, 4, 5]"]);
    let key = || desk::key_with(VK_APPS, None);
    opened("the menu key", &key, Some(lead), &["did [3, 4, 5]"]);
}

pub fn menu() {
    with_winui(menus);
}

pub fn menu_plain() {
    with_windows(menus);
}

pub fn touch() {
    with_winui(|d| {
        // SAFETY: input on a test machine.
        let ready = unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) };
        check("a finger", ready.is_ok(), ready);
        let said = |what: &str, act: &dyn Fn(), lines: &[&str]| {
            std::thread::sleep(APART);
            let at = d.mark();
            act();
            d.rows_told(what, at, lines);
        };
        said("a tap", &|| finger(d.on_row(2)), &["chosen [2]"]);
        let at = d.on_row(4);
        let twice = || {
            finger(at);
            finger(at);
        };
        said("two taps", &twice, &["chosen [4]", "activated [4]"]);
        // The keys that were down then, not those of when the app comes to it.
        let two = d.on_row(2);
        let with_control = || {
            d.while_busy(|| {
                desk::key_half(VK_CONTROL, false);
                std::thread::sleep(Duration::from_millis(40));
                finger(two);
                std::thread::sleep(Duration::from_millis(40));
                desk::key_half(VK_CONTROL, true);
            });
        };
        let lines = ["did busy", "chosen [2, 4]"];
        said("a tap with Ctrl", &with_control, &lines);
        said("and one without it", &|| finger(at), &["chosen [4]"]);
        let before = d.row_rect(1);
        let pulls = || {
            let down = POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
            let stay = POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
            let from = d.on_row(5);
            let place = |step: i32| POINT {
                x: from.x,
                y: from.y - step * 20,
            };
            let _ = fingers(&[(0, place(0), down)]);
            for step in 1..=5 {
                let _ = fingers(&[(0, place(step), stay)]);
            }
            let _ = fingers(&[(0, place(5), POINTER_FLAG_UP)]);
        };
        said("one that scrolls", &pulls, &[]);
        check("it did", d.row_rect(1) != before, ());
        // It asks for a menu, which is for what it holds.
        let at = d.mark();
        let on = d.on_row(8);
        let flags = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        let _ = fingers(&[(0, on, POINTER_FLAG_DOWN | flags)]);
        for _ in 0..60 {
            let _ = fingers(&[(0, on, POINTER_FLAG_UPDATE | flags)]);
        }
        let _ = fingers(&[(0, on, POINTER_FLAG_UP)]);
        check("a long press: a menu", wait(is_open), ());
        d.key(VK_ESCAPE);
        check("it goes", wait(|| !is_open()), ());
        d.rows_told("of its row", at, &["chosen [8]"]);
    });
}

/// The focus on a row, on the table, and on neither, in the system's look and in
/// another.
pub fn rings() {
    let (light, dark) = (WindowAppearance::Light, WindowAppearance::Dark);
    for (name, theme, look) in [
        ("own", Theme::fluent(), light),
        ("themed", Theme::macos(), light),
        ("dark", Theme::fluent(), dark),
        ("contrast", Theme::fluent(), light),
    ] {
        if name == "contrast" {
            println!("CONTRAST {:?}", desk::high_contrast(true));
            std::thread::sleep(Duration::from_millis(1500));
        }
        static NAME: Mutex<&str> = Mutex::new("");
        *NAME.lock().unwrap() = name;
        let backend = WinUiBackend::new().keep_runtime();
        let done = run(app_in(look).theme(theme), backend, |d| {
            let name = *NAME.lock().unwrap();
            let shot = |what: &str| {
                d.settle();
                std::thread::sleep(Duration::from_millis(400));
                let _ = desk::capture_screen(&format!("rings-{name}-{what}.bmp"));
            };
            d.focus("top");
            d.key(VK_TAB);
            shot("table");
            d.key(VK_DOWN);
            d.key(VK_DOWN);
            shot("row");
            desk::click(d.on_row(4));
            shot("pressed");
            d.key_with(VK_DOWN, VK_SHIFT);
            shot("two");
            desk::wheel(d.on_row(4), 3);
            std::thread::sleep(Duration::from_millis(400));
            shot("scrolled");
        });
        check("the app ends well", done.is_ok(), done);
    }
    println!("CONTRAST {:?}", desk::high_contrast(false));
    let ended = Runtime::end();
    check("WinUI ends", ended.is_ok(), ended);
}

/// Over the table: a label, which lets a press through, and a surface that takes it.
fn covered() -> View {
    let over = |up: f32| Edges {
        top: up,
        ..Edges::default()
    };
    let state = State::new(20);
    let chosen = state.chosen;
    effect(move || say(format!("chosen {:?}", chosen.get())));
    Column::new()
        .child(Column::new().height(260.0).child(table(&state, false)))
        .child(Text::new("A label").margin(over(-200.0)).test_id("label"))
        .child(
            Surface::new()
                .width(80.0)
                .height(30.0)
                .margin(over(40.0))
                .background(super::surface_cases::RED)
                .on_click(|| say("clicked lid"))
                .test_id("lid"),
        )
        .into()
}

fn lids(d: &Driver) {
    for (what, on, row) in [("a label", "label", true), ("a surface", "lid", false)] {
        std::thread::sleep(APART);
        let r = d.rect(on);
        let at = d.mark();
        desk::click(POINT {
            x: r.left + 10,
            y: (r.top + r.bottom) / 2,
        });
        d.settle();
        let said = d.since(at);
        let good = match row {
            true => said.len() == 1 && said[0].starts_with("chosen ["),
            false => said == ["clicked lid"],
        };
        check(what, good, said);
    }
}

pub fn through() {
    let app = App::new().window(Window::new("Content", covered).size(420.0, 480.0));
    let done = run(app, WinUiBackend::new(), lids);
    check("the app ends well", done.is_ok(), done);
}

/// The app is in the middle of something while a finger taps: each tap is of its own row.
fn taps_while_busy(d: &Driver) {
    // SAFETY: input on a test machine.
    let ready = unsafe { InitializeTouchInjection(2, TOUCH_FEEDBACK_NONE) };
    check("a finger", ready.is_ok(), ready);
    let [one, two, four] = [1, 2, 4].map(|n| d.on_row(n));
    let said = |what: &str, act: &dyn Fn(), lines: &[&str]| {
        std::thread::sleep(APART);
        let at = d.mark();
        d.while_busy(act);
        let all: Vec<_> = ["did busy"].iter().chain(lines).copied().collect();
        d.rows_told(what, at, &all);
        let many: Vec<_> = (aluminium_winui::COUNTS.iter())
            .map(|n| n.swap(0, Ordering::SeqCst))
            .collect();
        println!(
            "COUNT {what}: heard {} of {}",
            d.since(at).len() - 1,
            lines.len()
        );
        println!("COUNT {what}: pressed {} released {} lost {} tapped {} twice {} | downs {} ups {} moves {} mouse {} known {} {}", many[0], many[1], many[2], many[3], many[4], many[5], many[6], many[7], many[8], many[9], many[10]);
        println!("COUNT {what}: handed {:?}", &many[12..]);
        let heard: Vec<_> = lines
            .iter()
            .map(|line| usize::from(d.since(at).iter().any(|l| l == line)))
            .collect();
        println!("COUNT {what}: of each {heard:?}");
    };
    said("one", &|| finger(one), &["chosen [1]"]);
    let others = || {
        finger(two);
        finger(four);
    };
    said("two rows", &others, &["chosen [2]", "chosen [4]"]);
    let buttons = [d.rect("top"), d.rect("last")].map(|r| POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    });
    let on_buttons = || buttons.into_iter().for_each(finger);
    said("two buttons", &on_buttons, &["clicked top", "clicked last"]);
    let slowly = || {
        finger(one);
        std::thread::sleep(APART);
        finger(two);
    };
    let slow_buttons = || {
        finger(buttons[0]);
        std::thread::sleep(APART);
        finger(buttons[1]);
    };
    let both = ["clicked top", "clicked last"];
    said("two buttons with time between", &slow_buttons, &both);
    said("with time between", &slowly, &["chosen [1]", "chosen [2]"]);
    let hands = || {
        let on = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        for (id, at) in [(0, four), (1, one)] {
            for does in [
                POINTER_FLAG_DOWN | on,
                POINTER_FLAG_UPDATE | on,
                POINTER_FLAG_UP,
            ] {
                let _ = fingers(&[(id, at, does)]);
            }
        }
    };
    said("by two fingers", &hands, &["chosen [4]", "chosen [1]"]);
    let three = || [two, four, one].into_iter().for_each(finger);
    let lines = ["chosen [2]", "chosen [4]", "chosen [1]"];
    said("three rows", &three, &lines);
    let twice = || {
        finger(four);
        finger(four);
    };
    said("two on a row", &twice, &["chosen [4]", "activated [4]"]);
    let was = d.row_rect(1);
    let pulls = || {
        finger(two);
        pull(d.on_row(5), (0, -20), 5);
    };
    said("a tap, and a pull", &pulls, &["chosen [2]"]);
    std::thread::sleep(APART);
    check("which scrolls", d.row_rect(1) != was, ());
}

/// A finger that goes `steps` times `by` before it goes up.
pub(super) fn pull(from: POINT, by: (i32, i32), steps: i32) {
    let on = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
    let place = |step: i32| POINT {
        x: from.x + step * by.0,
        y: from.y + step * by.1,
    };
    let _ = fingers(&[(0, place(0), POINTER_FLAG_DOWN | on)]);
    for step in 1..=steps {
        let _ = fingers(&[(0, place(step), POINTER_FLAG_UPDATE | on)]);
    }
    let _ = fingers(&[(0, place(steps), POINTER_FLAG_UP)]);
}

pub fn touch_busy() {
    with_winui(taps_while_busy);
}

pub fn touch_busy_plain() {
    with_windows(taps_while_busy);
}
