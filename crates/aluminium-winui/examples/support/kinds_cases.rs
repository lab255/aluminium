//! The kinds in the real content, for `content_probe`: `kinds` (pointer, keys,
//! the app's writes, UI Automation), `drop` (the drop-down's Return and
//! Escape against the window's buttons), `open` and `close-open` (what the
//! open list does as things change around it) and `kinds-looks`.

use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_END, VK_LEFT, VK_RIGHT, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
};

use super::*;

/// The app changes all of them at once (1), the drop-down's items (2),
/// hides the drop-down (3), changes the group's rows (4, 5), disables the
/// drop-down (6), enables it (7) or removes it (8).
static WRITE: AtomicU32 = AtomicU32::new(0);

/// 40 x 20 pixels, red and blue halves.
pub(super) fn picture(name: &str) -> String {
    let mut file = b"BM".to_vec();
    let head: [u32; 13] = [54 + 3200, 0, 54, 40, 40, 20, 1 | 32 << 16, 0, 0, 0, 0, 0, 0];
    file.extend(head.iter().flat_map(|v| v.to_le_bytes()));
    for _ in 0..20 {
        for x in 0..40 {
            file.extend(match x < 20 {
                true => [0, 0, 255, 255],
                false => [255, 0, 0, 255],
            });
        }
    }
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, file).unwrap();
    path.to_str().unwrap().into()
}

fn focus(name: &'static str) -> impl Fn(bool) {
    move |on| say(format!("focus {name} {on}"))
}

fn all() -> View {
    let checked = signal(false);
    let on = signal(false);
    let choice = signal(0);
    let value = signal(5.0);
    let picked = signal(0);
    let part = signal(0.25);
    let more = signal(false);
    let gone = signal(false);
    let enabled = signal(true);
    let there = signal(true);
    let rows = signal(vec!["One", "Two", "Three"]);
    interval(50, move || {
        let what = WRITE.swap(0, Ordering::SeqCst);
        match what {
            0 => return,
            1 => {
                checked.set(true);
                on.set(true);
                choice.set(2);
                value.set(8.0);
                picked.set(2);
                part.set(0.75);
            }
            2 => more.set(true),
            3 => gone.set(true),
            4 => rows.set(vec!["Eins", "Zwei"]),
            5 => rows.set(vec!["Only"]),
            6 => enabled.set(false),
            7 => enabled.set(true),
            _ => there.set(false),
        }
        say(format!("wrote {what}"));
    })
    .detach();
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(
            Checkbox::new("Check")
                .control_style(ControlStyle::Native)
                .checked(move || checked.get())
                .on_toggle(|on| say(format!("check {on}")))
                .on_focus(focus("check"))
                .test_id("check"),
        )
        .child(
            Switch::new()
                .control_style(ControlStyle::Native)
                .checked(move || on.get())
                .on_toggle(|on| say(format!("switch {on}")))
                .on_focus(focus("switch"))
                .test_id("switch"),
        )
        .child(
            RadioGroup::dynamic(move || rows.get().into_iter().map(String::from).collect())
                .control_style(ControlStyle::Native)
                .selected(move || choice.get())
                .on_select(|i| say(format!("radio {i}")))
                .on_focus(focus("radio"))
                .test_id("radio"),
        )
        .child(
            Slider::new(0.0, 10.0)
                .control_style(ControlStyle::Native)
                .step(3.0)
                .value(move || value.get())
                .on_change(|v| say(format!("slider {v}")))
                .on_focus(focus("slider"))
                .test_id("slider"),
        )
        .child(list_keyed(
            move || match there.get() {
                true => vec![()],
                false => vec![],
            },
            |_| 0,
            move |_, _| {
                Select::dynamic(move || match more.get() {
                    false => vec!["A".into(), "B".into(), "C".into()],
                    true => vec!["X".into(), "Y".into()],
                })
                .control_style(ControlStyle::Native)
                .selected(move || picked.get())
                .on_select(|i| say(format!("select {i}")))
                .on_focus(focus("select"))
                .hidden(move || gone.get())
                .enabled(move || enabled.get())
                .test_id("select")
                .into()
            },
        ))
        .child(
            Checkbox::new("Off")
                .control_style(ControlStyle::Native)
                .enabled(false)
                .on_toggle(|on| say(format!("off {on}")))
                .on_focus(focus("off"))
                .test_id("off"),
        )
        .child(
            ProgressBar::new()
                .control_style(ControlStyle::Native)
                .value(move || part.get())
                .test_id("progress"),
        )
        .child(
            Image::new(picture("kinds in the content.bmp"))
                .width(100.0)
                .height(50.0)
                .a11y_label("A picture")
                .test_id("image"),
        )
        .child(plain("OK").role(ButtonRole::Default))
        .child(plain("Cancel").role(ButtonRole::Cancel))
        .into()
}

fn window_of_all() -> Window {
    Window::new("Content", all).size(420.0, 640.0)
}

/// `cases`, in a window with all of them.
fn drive(cases: fn(&Driver)) {
    let done = run(
        App::new().window(window_of_all()),
        WinUiBackend::new(),
        cases,
    );
    check("the app ends well", done.is_ok(), done);
}

impl Driver {
    pub(super) fn pattern<T: Interface>(&self, id: &str, pattern: UIA_PATTERN_ID) -> T {
        // SAFETY: a UI Automation client.
        unsafe { self.element(id).GetCurrentPattern(pattern) }
            .and_then(|p| p.cast())
            .unwrap()
    }

    pub(super) fn is_on(&self, id: &str) -> bool {
        let toggle: IUIAutomationTogglePattern = self.pattern(id, UIA_TogglePatternId);
        // SAFETY: a plain read.
        unsafe { toggle.CurrentToggleState() }.is_ok_and(|s| s == ToggleState_On)
    }

    pub(super) fn value(&self, id: &str) -> f64 {
        let range: IUIAutomationRangeValuePattern = self.pattern(id, UIA_RangeValuePatternId);
        // SAFETY: a plain read.
        unsafe { range.CurrentValue() }.unwrap_or(f64::NAN)
    }

    pub(super) fn is_open(&self, id: &str) -> bool {
        let list: IUIAutomationExpandCollapsePattern =
            self.pattern(id, UIA_ExpandCollapsePatternId);
        // SAFETY: a plain read.
        unsafe { list.CurrentExpandCollapseState() }
            .is_ok_and(|s| s == ExpandCollapseState_Expanded)
    }

    /// The name of what is chosen in `id`.
    pub(super) fn chosen(&self, id: &str) -> String {
        let choice: IUIAutomationSelectionPattern = self.pattern(id, UIA_SelectionPatternId);
        // SAFETY: plain reads.
        let name = unsafe {
            choice
                .GetCurrentSelection()
                .and_then(|all| all.GetElement(0))
                .and_then(|one| one.CurrentName())
        };
        name.map(|name| name.to_string()).unwrap_or_default()
    }

    /// The radio button called `name`.
    fn row(&self, name: &str) -> IUIAutomationSelectionItemPattern {
        self.item("radio", name)
    }

    /// What is called `name` in `of`, to choose.
    pub(super) fn item(&self, of: &str, name: &str) -> IUIAutomationSelectionItemPattern {
        // SAFETY: a UI Automation client.
        unsafe {
            let name = windows::Win32::System::Variant::VARIANT::from(name);
            let named = self
                .automation
                .CreatePropertyCondition(UIA_NamePropertyId, &name)
                .unwrap();
            self.element(of)
                .FindFirst(TreeScope_Descendants, &named)
                .and_then(|row| row.GetCurrentPattern(UIA_SelectionItemPatternId))
                .and_then(|p| p.cast())
                .unwrap()
        }
    }

    /// Print what has the focus and which rows are chosen.
    fn rows_focus(&self, when: &str) {
        // SAFETY: plain reads.
        let focus = unsafe { self.automation.GetFocusedElement() };
        let focus = focus.map(|e| desk::line_of(&e)).unwrap_or_default();
        println!("ROWS {when}: {focus}");
        // SAFETY: plain reads.
        unsafe {
            let any = self.automation.ControlViewCondition().unwrap();
            let rows = self.element("radio").FindAll(TreeScope_Children, &any);
            for i in 0..rows.as_ref().map_or(0, |r| r.Length().unwrap_or(0)) {
                let row = rows.as_ref().unwrap().GetElement(i).unwrap();
                println!("ROWS   {}", desk::line_of(&row));
            }
        }
    }

    fn is_chosen(&self, row: &str) -> bool {
        // SAFETY: a plain read.
        unsafe { self.row(row).CurrentIsSelected() }.is_ok_and(|b| b.as_bool())
    }
}

pub fn kinds() {
    drive(|d| {
        // What it shows before anyone touches it, and where.
        let start = (d.is_on("check"), d.is_on("switch"), d.value("slider"));
        check("as the app made them", start == (false, false, 5.0), start);
        let chosen = (d.chosen("select"), d.is_chosen("One"));
        check("the first choices", chosen == ("A".into(), true), chosen);
        // SAFETY: a plain query.
        let scale = f64::from(unsafe { GetDpiForWindow(d.hwnd) }) / 96.0;
        for (id, height) in [
            ("check", 32.0),
            ("switch", 40.0),
            ("radio", 112.0),
            ("slider", 32.0),
            // 32, and the highlight of WinUI's template round it, which UI
            // Automation counts: 4 on each side.
            ("select", 40.0),
            ("progress", 3.0),
            ("image", 50.0),
        ] {
            let r = d.rect(id);
            let good = (f64::from(r.bottom - r.top) - height * scale).abs() <= 1.0;
            check(&format!("{id}: its height"), good, r);
        }
        let r = d.rect("image");
        let y = (r.top + r.bottom) / 2;
        let halves = [r.left + 10, r.right - 10].map(|x| desk::pixel(POINT { x, y }));
        check("the picture", halves == ["#ff0000", "#0000ff"], halves);

        // The pointer and Space.
        let at = d.mark();
        d.click("check");
        d.told("a click", at, &["focus check true", "check true"]);
        check("it shows it", d.is_on("check"), ());
        let at = d.mark();
        d.key(VK_SPACE);
        d.told("Space", at, &["check false"]);
        let at = d.mark();
        d.click("off");
        d.told("a disabled one", at, &[]);

        // Return on what does not take it is the default button's.
        let at = d.mark();
        d.key(VK_RETURN);
        d.told("Return on a checkbox", at, &["clicked OK"]);

        // Tab: every one is one stop, the group of three rows too.
        let order = [
            "check", "switch", "radio", "slider", "select", "OK", "Cancel",
        ];
        for pair in order.windows(2) {
            let at = d.mark();
            d.key(VK_TAB);
            let lines = pair_of(pair[0], pair[1]);
            d.told("Tab", at, &[&lines[0], &lines[1]]);
            match pair[1] {
                "switch" => {
                    let at = d.mark();
                    d.key(VK_SPACE);
                    d.told("Space on a switch", at, &["switch true"]);
                    let at = d.mark();
                    d.key(VK_RETURN);
                    d.told("Return on a switch", at, &["clicked OK"]);
                }
                "radio" => {
                    let at = d.mark();
                    d.key(VK_DOWN);
                    d.told("Down in the group", at, &["radio 1"]);
                    let at = d.mark();
                    d.key(VK_RETURN);
                    d.told("Return in the group", at, &["clicked OK"]);
                    let at = d.mark();
                    d.key(VK_ESCAPE);
                    d.told("Escape in the group", at, &["clicked Cancel"]);
                }
                "slider" => {
                    for (key, line) in [
                        (VK_RIGHT, "slider 6"),
                        (VK_LEFT, "slider 3"),
                        (VK_END, "slider 10"),
                        (VK_LEFT, "slider 9"),
                    ] {
                        let at = d.mark();
                        d.key(key);
                        d.told("a key on the slider", at, &[line]);
                    }
                    let at = d.mark();
                    d.key(VK_RETURN);
                    d.told("Return on a slider", at, &["clicked OK"]);
                }
                "select" => {
                    let at = d.mark();
                    d.key(VK_DOWN);
                    d.told("Down on a closed list", at, &["select 1"]);
                }
                _ => {}
            }
        }
        for pair in ["Cancel", "OK", "select", "slider", "radio", "switch"].windows(2) {
            let at = d.mark();
            d.key_with(VK_TAB, VK_SHIFT);
            let lines = pair_of(pair[0], pair[1]);
            d.told("Shift+Tab", at, &[&lines[0], &lines[1]]);
        }

        // The app writes: all show it, none tells it.
        let at = d.mark();
        WRITE.store(1, Ordering::SeqCst);
        d.told("the app writes", at, &["wrote 1"]);
        let now = (d.is_on("check"), d.is_on("switch"), d.value("slider"));
        check("they show it", now == (true, true, 8.0), now);
        let chosen = (d.chosen("select"), d.is_chosen("Three"));
        check("and the choices", chosen == ("C".into(), true), chosen);
        let part = d.value("progress");
        check("and the bar", (part - 0.75).abs() < 1e-6, part);
        let at = d.mark();
        WRITE.store(2, Ordering::SeqCst);
        d.told("fewer items", at, &["wrote 2"]);
        check(
            "the last one then",
            d.chosen("select") == "Y",
            d.chosen("select"),
        );

        // Another program.
        let at = d.mark();
        let toggle: IUIAutomationTogglePattern = d.pattern("check", UIA_TogglePatternId);
        // SAFETY: a UI Automation client.
        let done = unsafe { toggle.Toggle() };
        check("toggle", done.is_ok(), done);
        // WinUI gives a control the focus that another program works.
        let lines = ["focus switch false", "focus check true", "check false"];
        d.told("a toggle by UI Automation", at, &lines);
        let at = d.mark();
        // SAFETY: a UI Automation client.
        let done = unsafe { d.row("Two").Select() };
        check("select a row", done.is_ok(), done);
        d.ends("a row by UI Automation", at, &["radio 1"]);
        let at = d.mark();
        let range: IUIAutomationRangeValuePattern = d.pattern("slider", UIA_RangeValuePatternId);
        // SAFETY: a UI Automation client.
        let done = unsafe { range.SetValue(4.0) };
        check("set the value", done.is_ok(), done);
        let lines = ["focus radio false", "focus slider true", "slider 3"];
        d.told("a value by UI Automation", at, &lines);
        d.print();
    });
}

fn pair_of(from: &str, to: &str) -> [String; 2] {
    [format!("focus {from} false"), format!("focus {to} true")]
}

pub fn drop_down() {
    drive(|d| {
        d.focus("select");
        d.until("it has the focus", || d.focused() == "select");
        let at = d.mark();
        d.key(VK_RETURN);
        d.until("Return opens it", || d.is_open("select"));
        d.told("and the default button is not clicked", at, &[]);
        d.key(VK_DOWN);
        d.settle();
        d.told("an arrow in it is no choice yet", at, &[]);
        d.key(VK_RETURN);
        d.until("Return closes it", || !d.is_open("select"));
        d.told("and chooses, no more", at, &["select 1"]);
        check("it shows it", d.chosen("select") == "B", d.chosen("select"));

        let at = d.mark();
        d.key(VK_RETURN);
        d.until("open again", || d.is_open("select"));
        d.settle();
        d.key(VK_UP);
        d.settle();
        d.key(VK_ESCAPE);
        d.until("Escape closes it", || !d.is_open("select"));
        d.told("no choice, and no cancel button", at, &[]);
        check("the old one", d.chosen("select") == "B", d.chosen("select"));
        let at = d.mark();
        d.key(VK_ESCAPE);
        d.told("Escape on the closed one", at, &["clicked Cancel"]);

        // By the pointer, and out of it by a click beside it.
        let at = d.mark();
        d.click("select");
        d.until("a click opens it", || d.is_open("select"));
        d.settle();
        let r = d.rect("switch");
        desk::click(POINT {
            x: r.right + 100,
            y: r.top + 5,
        });
        d.until("a click beside it closes it", || !d.is_open("select"));
        d.told("and says nothing", at, &[]);
        let at = d.mark();
        d.key(VK_TAB);
        d.told(
            "Tab goes on from it",
            at,
            &["focus select false", "focus OK true"],
        );
    });
}

/// Open the list by the keyboard.
fn open(d: &Driver, what: &str) {
    d.focus("select");
    d.until("it has the focus", || d.focused() == "select");
    d.key(VK_RETURN);
    d.until(what, || d.is_open("select"));
    d.settle();
}

/// What happens to the open list as things change around it.
pub fn open_list() {
    drive(|d| {
        open(d, "open, then another window");
        let at = d.mark();
        d.leave();
        std::thread::sleep(Duration::from_secs(1));
        check("another window closes it", !d.is_open("select"), ());
        let _ = desk::capture_screen("left.bmp");
        d.come_back();
        check("closed after coming back", !d.is_open("select"), ());
        d.told("no choice by that", at, &[]);
        d.until("and the focus is back", || d.focused() == "select");
        if d.is_open("select") {
            d.key(VK_ESCAPE);
            d.settle();
        }

        open(d, "open, then the window moves");
        let mut r = RECT::default();
        // SAFETY: plain calls on a live window.
        unsafe {
            GetWindowRect(d.hwnd, &mut r).unwrap();
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(d.hwnd, None, r.left + 150, r.top + 30, 0, 0, flags).unwrap();
        }
        std::thread::sleep(Duration::from_millis(600));
        let _ = desk::capture_screen("moved.bmp");
        check(
            "open after the move (to be seen)",
            true,
            d.is_open("select"),
        );
        if d.is_open("select") {
            d.key(VK_ESCAPE);
            d.until("Escape closes it there", || !d.is_open("select"));
        }

        open(d, "open, then other items");
        let at = d.mark();
        // An arrow first: the list goes, and what it was on is no choice.
        d.key(VK_DOWN);
        d.settle();
        WRITE.store(2, Ordering::SeqCst);
        d.told("the focus stays, nothing is chosen", at, &["wrote 2"]);
        d.until("it has the focus still", || d.focused() == "select");
        check(
            "still a choice",
            d.chosen("select") == "X",
            d.chosen("select"),
        );
        let still = d.is_open("select");
        check("open with the new items (to be seen)", true, still);
        if still {
            let at = d.mark();
            d.key(VK_DOWN);
            d.key(VK_RETURN);
            d.told("and they can be chosen", at, &["select 1"]);
        }

        open(d, "open, then the app hides it");
        // On another row, which is no choice.
        d.key(VK_UP);
        d.settle();
        let at = d.mark();
        WRITE.store(3, Ordering::SeqCst);
        let lines = ["wrote 3", "focus select false"];
        d.told("the focus goes with it", at, &lines);
        let _ = desk::capture_screen("hidden.bmp");
        let at = d.mark();
        d.key(VK_RETURN);
        d.told("the keys are the window's again", at, &["clicked OK"]);
    });
}

/// The drop-down goes while its list is open.
pub fn open_gone() {
    drive(|d| {
        let at = d.mark();
        d.click("select");
        d.until("a click opens it", || d.is_open("select"));
        d.told("it has the focus at once", at, &["focus select true"]);
        let at = d.mark();
        WRITE.store(6, Ordering::SeqCst);
        let lines = ["wrote 6", "focus select false"];
        d.told("disabled: the focus goes", at, &lines);
        d.until("and the list", || !d.is_open("select"));
        let at = d.mark();
        d.key(VK_RETURN);
        d.told("the keys are the window's", at, &["clicked OK"]);
        let at = d.mark();
        WRITE.store(7, Ordering::SeqCst);
        d.told("enabled again: nothing moves", at, &["wrote 7"]);
        open(d, "open, then the app removes it");
        let at = d.mark();
        WRITE.store(8, Ordering::SeqCst);
        // Its handlers went with it: nobody is told.
        d.told("removed", at, &["wrote 8"]);
        let _ = desk::capture_screen("removed.bmp");
        let at = d.mark();
        d.key(VK_RETURN);
        d.told("the keys are the window's again", at, &["clicked OK"]);
        let at = d.mark();
        d.key(VK_TAB);
        d.told("Tab starts over", at, &["focus check true"]);
    });
}

/// The rows change while one of them has the focus.
pub fn rows_change() {
    drive(|d| rows_go(d, false));
}

/// The same with the keyboard used last, when the focus chooses.
pub fn rows_change_by_keys() {
    drive(|d| rows_go(d, true));
}

fn rows_go(d: &Driver, by_keys: bool) {
    let r = d.rect("radio");
    // The third row: its middle is 96 below the top, at any scale 6/7.
    let y = r.top + (r.bottom - r.top) * 6 / 7;
    desk::click(POINT { x: r.left + 10, y });
    d.told("the third", 0, &["focus radio true", "radio 2"]);
    if by_keys {
        let at = d.mark();
        d.key(VK_UP);
        d.key(VK_DOWN);
        d.told("up and down", at, &["radio 1", "radio 2"]);
    }
    d.rows_focus("after the click");
    for (write, chosen) in [(4, "Zwei"), (5, "Only")] {
        let at = d.mark();
        WRITE.store(write, Ordering::SeqCst);
        let line = format!("wrote {write}");
        d.told("fewer rows, no word and the focus stays", at, &[&line]);
        check(&format!("{chosen} is chosen"), d.is_chosen(chosen), ());
        d.rows_focus("after the change");
        if write == 4 {
            let at = d.mark();
            d.key(VK_UP);
            d.told("the arrows go on", at, &["radio 0"]);
            d.rows_focus("after Up");
            let at = d.mark();
            d.key(VK_DOWN);
            d.told("and back", at, &["radio 1"]);
        }
    }
    let at = d.mark();
    d.key(VK_TAB);
    let lines = ["focus radio false", "focus slider true"];
    d.told("Tab leaves it", at, &lines);
    let at = d.mark();
    d.key_with(VK_TAB, VK_SHIFT);
    let lines = ["focus slider false", "focus radio true"];
    d.told("and enters it", at, &lines);
}

/// The same with the focus on a row that stays.
pub fn rows_stay() {
    drive(|d| {
        let r = d.rect("radio");
        let y = r.top + (r.bottom - r.top) / 7;
        d.focus("select");
        d.settle();
        desk::click(POINT { x: r.left + 10, y });
        let at = d.mark();
        d.key(VK_DOWN);
        d.told("Down", at, &["radio 1"]);
        let at = d.mark();
        WRITE.store(4, Ordering::SeqCst);
        d.told("fewer rows", at, &["wrote 4"]);
        d.rows_focus("after the change");
        let at = d.mark();
        d.key(VK_UP);
        d.told("the arrows go on", at, &["radio 0"]);
        d.rows_focus("after Up");
    });
}

/// The window closes with the list open.
pub fn close_open() {
    drive(|d| open(d, "open, then the window closes"));
}

pub fn looks_of_kinds() {
    for look in [WindowAppearance::Light, WindowAppearance::Dark] {
        let drive = match look {
            WindowAppearance::Light => |d: &Driver| d.look("kinds-light"),
            _ => |d: &Driver| d.look("kinds-dark"),
        };
        let app = App::new().window(window_of_all().appearance(look));
        let done = run(app, WinUiBackend::new().keep_runtime(), drive);
        check("the app ends well", done.is_ok(), done);
    }
    let ended = Runtime::end();
    check("WinUI ends", ended.is_ok(), ended);
}
