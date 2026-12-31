//! What the outside review of the kinds found, for `content_probe`: the
//! slider's grid, its held arrow, its range and its queue, a picture whose
//! file is gone, and the label that is cut in the middle.

use std::sync::atomic::AtomicBool;

use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_A, VK_C, VK_DOWN, VK_F10, VK_INSERT, VK_LEFT, VK_RIGHT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, SetWindowPos, TranslateMessage, MSG, PM_REMOVE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOZORDER,
};

use super::*;

/// The driver asks the app for something: what, is the case's.
static ASK: AtomicU32 = AtomicU32::new(0);

fn on_ask(mut act: impl FnMut(u32) + 'static) {
    interval(30, move || {
        let what = ASK.swap(0, Ordering::SeqCst);
        if what > 0 {
            act(what);
            say(format!("did {what}"));
        }
    })
    .detach();
}

fn window_with(ui: fn() -> View, drive: fn(&Driver)) {
    let window = Window::new("Content", ui).size(420.0, 300.0);
    let done = run(App::new().window(window), WinUiBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
}

fn sliders(min: f64, max: f64, step: f64, start: f64) -> View {
    let value = signal(start);
    Column::new()
        .padding(20.0)
        .spacing(20.0)
        .child(
            Slider::new(min, max)
                .control_style(ControlStyle::Native)
                .step(step)
                .bind(value)
                .on_change(|v| say(format!("slider {v}")))
                .width(338.0)
                .test_id("slider"),
        )
        .child(plain("other"))
        .into()
}

impl Driver {
    /// Where the middle of the thumb is with the slider at `part` of its
    /// length. The thumb is 18 wide.
    fn on_track(&self, part: f64) -> POINT {
        let r = self.rect("slider");
        // SAFETY: a plain query.
        let half = 9.0 * f64::from(unsafe { GetDpiForWindow(self.hwnd) }) / 96.0;
        let length = f64::from(r.right - r.left) - 2.0 * half;
        POINT {
            x: (f64::from(r.left) + half + part * length).round() as i32,
            y: (r.top + r.bottom) / 2,
        }
    }

    /// Take the thumb from one part of the length to another.
    fn drag(&self, from: f64, to: f64) {
        desk::press(self.on_track(from));
        for i in 1..=10 {
            desk::move_to(self.on_track(from + (to - from) * f64::from(i) / 10.0));
            std::thread::sleep(Duration::from_millis(20));
        }
        self.settle();
        desk::release();
        self.settle();
    }

    fn set_value(&self, value: f64) {
        let range: IUIAutomationRangeValuePattern = self.pattern("slider", UIA_RangeValuePatternId);
        // SAFETY: a UI Automation client.
        let done = unsafe { range.SetValue(value) };
        check(&format!("set it to {value}"), done.is_ok(), done);
    }

    fn is_at(&self, value: f64) {
        let shown = self.value("slider");
        check(&format!("it shows {value}"), shown == value, shown);
    }
}

/// 1 to 11 in steps of 4: 1, 5, 9 and 11.
pub fn slider_grid() {
    window_with(
        || sliders(1.0, 11.0, 4.0, 1.0),
        |d| {
            d.focus("slider");
            let at = |value: f64| (value - 1.0) / 10.0;
            let m = d.mark();
            d.drag(at(1.0), at(2.6));
            d.told("a drag to 2.6 is one to 1, no news", m, &[]);
            d.is_at(1.0);
            let m = d.mark();
            d.drag(at(1.0), at(3.6));
            d.told("a drag to 3.6 is one to 5", m, &["slider 5"]);
            d.is_at(5.0);
            let m = d.mark();
            d.drag(at(5.0), at(6.6));
            d.told("on to 6.6", m, &[]);
            d.is_at(5.0);
            let m = d.mark();
            desk::click(d.on_track(at(8.0)));
            d.told("a click on the track at 8", m, &["slider 9"]);
            d.is_at(9.0);
            for (value, says) in [(2.6, "slider 1"), (11.0, "slider 11"), (6.0, "slider 5")] {
                let m = d.mark();
                d.set_value(value);
                d.told("another program's value", m, &[says]);
            }
            for says in ["slider 9", "slider 11"] {
                let m = d.mark();
                d.key(VK_RIGHT);
                d.told("an arrow", m, &[says]);
            }
        },
    );
}

/// Halfway between the only two steps: the upper one, as in the core.
pub fn slider_tie() {
    window_with(
        || sliders(1.0, 22.0, 21.0, 1.0),
        |d| {
            // By the frame: the slider is 338 wide at 20, and what UI
            // Automation has of it a little less. A click, as a drag comes to
            // the middle with a little more.
            let y = d.on_track(0.5).y;
            let middle = desk::to_screen(d.hwnd, 20 + 338 / 2, 0).x;
            d.focus("slider");
            let mut saw = Vec::new();
            for by in [-1, 0, 1] {
                d.set_value(1.0);
                d.settle();
                desk::click(POINT { x: middle + by, y });
                d.settle();
                saw.push(d.value("slider"));
            }
            check("the pixels about 11.5", saw == [1.0, 22.0, 22.0], &saw);
        },
    );
}

/// The app's value is outside of the range: an arrow starts at the thumb.
/// (`kinds_probe second` has a range that shrinks.)
pub fn slider_outside() {
    window_with(
        || sliders(0.0, 100.0, 0.0, 200.0),
        |d| {
            d.focus("slider");
            d.is_at(100.0);
            let m = d.mark();
            d.key(VK_RIGHT);
            d.told("an arrow at the end", m, &[]);
            d.key(VK_LEFT);
            d.told("back from the end", m, &["slider 99"]);
            d.is_at(99.0);
        },
    );
}

/// What else changes the value while an arrow is held is not a step of it.
pub fn slider_held() {
    window_with(
        || sliders(0.0, 100.0, 1.0, 10.0),
        |d| {
            d.focus("slider");
            let m = d.mark();
            desk::key_half(VK_RIGHT, false);
            d.told("the arrow goes down", m, &["slider 11"]);
            let m = d.mark();
            d.set_value(80.0);
            d.told("a value while it is held", m, &["slider 80"]);
            d.is_at(80.0);
            let m = d.mark();
            desk::key_half(VK_RIGHT, false);
            d.told("it repeats", m, &["slider 81"]);
            // The key goes up over another control.
            d.focus("other");
            desk::key_half(VK_RIGHT, true);
            d.settle();
            let m = d.mark();
            d.set_value(30.0);
            d.ends("a value after the focus left", m, &["slider 30"]);
            d.is_at(30.0);
        },
    );
}

/// A range that is none: nowhere to go, for the pointer or for a program.
pub fn slider_range() {
    window_with(
        || sliders(0.0, f64::INFINITY, 0.0, 0.0),
        |d| {
            d.focus("slider");
            d.is_at(0.0);
            let m = d.mark();
            desk::click(d.on_track(0.6));
            d.told("a click", m, &[]);
            d.is_at(0.0);
            d.drag(0.0, 0.4);
            d.told("a drag", m, &[]);
            d.key(VK_RIGHT);
            d.told("an arrow", m, &[]);
            d.is_at(0.0);
        },
    );
}

fn loop_for(time: Duration) {
    let end = Instant::now() + time;
    let mut msg = MSG::default();
    while Instant::now() < end {
        // SAFETY: an ordinary message loop on the window's thread.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Two values of the user's wait, and the app answers the first one with a
/// value of its own: in the end the slider shows what the app has.
pub fn slider_queue() {
    static ANSWER: AtomicBool = AtomicBool::new(false);
    static HAS: AtomicU32 = AtomicU32::new(0);
    fn ui() -> View {
        let value = signal(10.0);
        // The app is busy (1), or in a loop of its own, as under a dialog that
        // it opened itself (2): what the user does meanwhile waits.
        on_ask(|what| match what {
            1 => std::thread::sleep(Duration::from_millis(700)),
            _ => loop_for(Duration::from_millis(700)),
        });
        effect(move || HAS.store(value.get() as u32, Ordering::SeqCst));
        Column::new()
            .padding(20.0)
            .child(
                Slider::new(0.0, 100.0)
                    .control_style(ControlStyle::Native)
                    .step(1.0)
                    .bind(value)
                    .on_change(move |v| {
                        say(format!("slider {v}"));
                        if ANSWER.swap(false, Ordering::SeqCst) {
                            value.set(50.0);
                            say("answer 50");
                        }
                    })
                    .width(338.0)
                    .test_id("slider"),
            )
            .into()
    }
    window_with(ui, |d| {
        d.focus("slider");
        let agrees = |what: &str| {
            d.settle();
            let (has, shows) = (HAS.load(Ordering::SeqCst), d.value("slider"));
            check(what, f64::from(has) == shows, (has, shows));
        };
        // Keys, all at once.
        ANSWER.store(true, Ordering::SeqCst);
        let m = d.mark();
        ASK.store(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        for _ in 0..4 {
            d.key(VK_RIGHT);
        }
        d.until("keys", || d.since(m).len() >= 5);
        println!("SAID {:?}", d.since(m));
        agrees("after keys");
        // The same in a loop of the app's.
        ANSWER.store(true, Ordering::SeqCst);
        let m = d.mark();
        ASK.store(2, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        for _ in 0..4 {
            d.key(VK_RIGHT);
        }
        d.until("keys in its loop", || d.since(m).len() >= 5);
        println!("SAID {:?}", d.since(m));
        d.settle();
        let (has, shows) = (HAS.load(Ordering::SeqCst), d.value("slider"));
        // The core takes the later value for what the slider shows, though it
        // wrote its own after it (card UV-1). When that is mended this says
        // so, and the line becomes one as the others.
        let differ = f64::from(has) != shows;
        check("EXPECTED FAIL, UV-1: they differ", differ, (has, shows));
        // Two programs, each with a value.
        ANSWER.store(true, Ordering::SeqCst);
        let m = d.mark();
        ASK.store(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        let hwnd = d.hwnd.0 as isize;
        let all: Vec<_> = [20.0, 30.0, 40.0]
            .map(|value| {
                std::thread::spawn(move || {
                    let automation = desk::automation().unwrap();
                    // SAFETY: a UI Automation client on a thread of its own.
                    unsafe {
                        let root = automation.ElementFromHandle(HWND(hwnd as *mut c_void));
                        desk::find(&automation, &root.unwrap(), "slider")
                            .and_then(|s| s.GetCurrentPattern(UIA_RangeValuePatternId))
                            .and_then(|p| p.cast::<IUIAutomationRangeValuePattern>())
                            .and_then(|p| p.SetValue(value))
                            .is_ok()
                    }
                })
            })
            .into();
        let set = all.into_iter().all(|t| t.join().unwrap_or(false));
        check("three programs' values", set, ());
        d.until("they are told", || d.since(m).len() >= 4);
        println!("SAID {:?}", d.since(m));
        agrees("after three programs");
        // The pointer, quicker than the app.
        ANSWER.store(true, Ordering::SeqCst);
        let m = d.mark();
        desk::press(d.on_track(0.2));
        for i in 0..200 {
            desk::move_to(d.on_track(0.2 + f64::from(i) / 400.0));
        }
        desk::release();
        d.settle();
        println!("SAID {:?}", d.since(m));
        agrees("after a drag");
    });
}

/// A picture that was shown, and whose file cannot be read any more: nothing,
/// not the picture as XAML remembers it.
pub fn image_gone() {
    const NAMES: [&str; 2] = ["gone from the content.bmp", "locked in the content.bmp"];
    fn ui() -> View {
        let more = signal(0);
        on_ask(move |what| more.set(what));
        let image = |file: usize, id: &'static str| {
            let path = std::env::temp_dir().join(NAMES[file]);
            Image::new(path.to_str().unwrap().to_owned())
                .width(100.0)
                .height(50.0)
                .a11y_label("A picture")
                .test_id(id)
        };
        Column::new()
            .padding(20.0)
            .spacing(10.0)
            .child(image(0, "first"))
            .child(image(1, "second"))
            .child(list_keyed(
                move || (0..more.get()).collect::<Vec<_>>(),
                |i| *i,
                move |_, i| match i {
                    0 => image(0, "gone").into(),
                    _ => image(1, "locked").into(),
                },
            ))
            .into()
    }
    let files = NAMES.map(kinds_cases::picture);
    static FILES: Mutex<Vec<String>> = Mutex::new(Vec::new());
    *FILES.lock().unwrap() = files.to_vec();
    window_with(ui, |d| {
        let files = FILES.lock().unwrap().clone();
        let colour = |id: &str| {
            // One under the other: an empty one has no place for UI Automation.
            let (a, b) = (d.rect("first"), d.rect("second"));
            let mut row = ["first", "second", "gone", "locked"].iter();
            let row = row.position(|i| *i == id).unwrap() as i32;
            let y = (a.top + a.bottom) / 2 + row * (b.top - a.top);
            [10, 120].map(|x| desk::pixel(POINT { x: a.left + x, y }))
        };
        for id in ["first", "second"] {
            d.until("they are shown", || colour(id)[0] == "#ff0000");
        }
        std::fs::remove_file(&files[0]).unwrap();
        // Nobody else may open it.
        let locked = {
            use std::os::windows::fs::OpenOptionsExt;
            let mut how = std::fs::OpenOptions::new();
            how.read(true).share_mode(0).open(&files[1])
        };
        check("one is locked", locked.is_ok(), &locked);
        ASK.store(2, Ordering::SeqCst);
        d.element("locked");
        // Time for a picture that should not come.
        std::thread::sleep(Duration::from_millis(1500));
        for id in ["gone", "locked"] {
            let [inside, beside] = colour(id);
            let nothing = inside == beside && inside != "#ff0000";
            check(&format!("nothing for {id}"), nothing, (inside, beside));
        }
        let _ = desk::capture_screen("gone.bmp");
    });
}

const FILE: &str = "a-long-name-of-a-file-that-does-not-fit-here-2026-report.tar.gz";

/// The part of `text` as another program reads it.
fn shown_of(d: &Driver, id: &str) -> String {
    let text: IUIAutomationTextPattern = d.pattern(id, UIA_TextPatternId);
    // SAFETY: plain reads.
    unsafe { text.DocumentRange().and_then(|all| all.GetText(-1)) }
        .unwrap_or_default()
        .to_string()
}

/// What `act` puts on the clipboard.
fn copied(act: impl FnOnce()) -> String {
    desk::set_clipboard("nothing").unwrap();
    act();
    let mut got = String::new();
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        got = desk::clipboard();
        if got != "nothing" && got != "(busy)" {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    got
}

/// What a selection of a label gives the clipboard: the file's name as the app
/// has it, never the ellipsis, by the keys and by the menu.
pub fn label_copy() {
    fn ui() -> View {
        // Batches for what has nothing to do with the label: they leave it the
        // focus.
        let turns = signal(0);
        interval(50, move || turns.update(|n| *n += 1)).detach();
        Column::new()
            .padding(20.0)
            .spacing(10.0)
            .child(plain("one"))
            .child(
                Row::new().child(
                    Text::new(FILE)
                        .truncation(Truncation::Middle)
                        .selectable(true)
                        .test_id("copy"),
                ),
            )
            .child(Text::new("short.txt").selectable(true).test_id("free"))
            .child(plain("two"))
            .child(Text::dynamic(move || format!("{}", turns.get())))
            .into()
    }
    window_with(ui, |d| {
        let all_of = |id: &str| {
            d.click(id);
            d.settle();
            d.until("it has the keyboard", || d.focused() == id);
            d.key_with(VK_A, VK_CONTROL);
            d.settle();
        };
        let keys = || d.key_with(VK_C, VK_CONTROL);
        // Item `item` of the menu, whoever's it is, by the keyboard; the first
        // has it as the menu comes. And a picture.
        let menu = |picture: &str, item: usize| {
            d.key_with(VK_F10, VK_SHIFT);
            std::thread::sleep(Duration::from_millis(700));
            let _ = desk::capture_screen(picture);
            for _ in 0..item {
                d.key(VK_DOWN);
                d.settle();
            }
            d.key(VK_RETURN);
            std::thread::sleep(Duration::from_millis(400));
        };
        // Not cut: all WinUI's.
        all_of("free");
        let got = copied(keys);
        check("a label is copied", got == "short.txt", got);
        let got = copied(|| menu("menu-free.bmp", 0));
        check("by WinUI's menu", got == "short.txt", got);

        let shown = shown_of(d, "copy");
        let count = shown.chars().count() as i32;
        let (start, end) = shown.split_once('…').unwrap_or((&shown, ""));
        check("it is cut", !end.is_empty(), &shown);
        let kept = start.len() as i32;
        all_of("copy");
        let got = copied(keys);
        check("all of it is copied", got == FILE, got);
        let got = copied(|| d.key_with(VK_INSERT, VK_CONTROL));
        check("by the other key too", got == FILE, got);
        let got = copied(|| menu("menu-cut.bmp", 0));
        check("and by the menu", got == FILE, got);
        d.settle();
        let after = FILE.len() - end.len();
        for (from, to, want) in [
            (2, 6, &FILE[2..6]),
            (0, kept, start),
            (count - 6, count, "tar.gz"),
            (kept + 1, count, end),
            (kept, kept + 1, &FILE[start.len()..after]),
            (kept - 2, kept + 1, &FILE[start.len() - 2..after]),
            (kept - 2, kept + 4, &FILE[start.len() - 2..after + 3]),
        ] {
            let text: IUIAutomationTextPattern = d.pattern("copy", UIA_TextPatternId);
            // SAFETY: a UI Automation client.
            let done = unsafe {
                text.DocumentRange().and_then(|part| {
                    let unit = TextUnit_Character;
                    part.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, unit, from)?;
                    part.MoveEndpointByUnit(TextPatternRangeEndpoint_End, unit, to - count)?;
                    part.Select()
                })
            };
            check("select a part", done.is_ok(), done);
            d.settle();
            let got = copied(keys);
            check(&format!("{from} to {to} is copied"), got == want, got);
        }

        // A part is selected: its other item takes all.
        menu("menu-part.bmp", 1);
        let got = copied(keys);
        check("Select All in the menu", got == FILE, got);

        // Somebody else has the clipboard for a moment.
        d.key_with(VK_A, VK_CONTROL);
        d.settle();
        let got = copied(|| {
            let held = desk::hold_clipboard(Duration::from_millis(50));
            d.key_with(VK_C, VK_CONTROL);
            held.join().unwrap();
        });
        check("copied when it is free again", got == FILE, got);

        // It has room again: all WinUI's again.
        let mut r = RECT::default();
        // SAFETY: plain calls on a live window.
        unsafe {
            GetWindowRect(d.hwnd, &mut r).unwrap();
            let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(d.hwnd, None, 0, 0, 900, r.bottom - r.top, flags).unwrap();
        }
        d.until("it is not cut", || shown_of(d, "copy") == FILE);
        all_of("copy");
        let got = copied(keys);
        check("the keys then", got == FILE, got);
        let got = copied(|| menu("menu-wide.bmp", 0));
        check("and WinUI's menu", got == FILE, got);

        // Tab goes by a label, and the app hears of the buttons only.
        d.focus("one");
        let m = d.mark();
        d.key(VK_TAB);
        d.told("Tab", m, &["focus one false", "focus two true"]);
    });
}

/// Cut in the middle, in a window of a changing width.
pub fn label_middle() {
    fn ui() -> View {
        let text = signal(FILE.to_string());
        on_ask(move |_| text.set(format!("new-{FILE}")));
        let cut = |id: &'static str, text: Text| {
            let text = text.truncation(Truncation::Middle).test_id(id);
            Row::new().child(text)
        };
        Column::new()
            .padding(20.0)
            .spacing(10.0)
            .child(cut("cut", Text::dynamic(move || text.get())))
            .child(cut("bold", Text::new(FILE).bold()))
            .child(
                Text::new(FILE)
                    .wrap()
                    .line_limit(1)
                    .truncation(Truncation::Middle)
                    .test_id("line"),
            )
            .child(cut("named", Text::new(FILE).a11y_label("The report")))
            .child(cut("fits", Text::new("short.txt")))
            .into()
    }
    window_with(ui, |d| {
        let shows = |id: &str| {
            let text: IUIAutomationTextPattern = d.pattern(id, UIA_TextPatternId);
            // SAFETY: plain reads.
            unsafe { text.DocumentRange().and_then(|all| all.GetText(-1)) }
                .unwrap_or_default()
                .to_string()
        };
        let widen = |width: i32| {
            let mut r = RECT::default();
            // SAFETY: plain calls on a live window.
            unsafe {
                let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
                GetWindowRect(d.hwnd, &mut r).unwrap();
                SetWindowPos(d.hwnd, None, 0, 0, width, r.bottom - r.top, flags).unwrap();
            }
            d.settle();
            std::thread::sleep(Duration::from_millis(300));
        };
        let is_cut = |id: &str, whole: &str| {
            let shown = shows(id);
            let (start, end) = shown.split_once('…').unwrap_or_default();
            let good = start.len() > 5
                && start.len().abs_diff(end.len()) <= 2
                && whole.starts_with(start)
                && whole.ends_with(end);
            check(&format!("{id} is cut in the middle"), good, &shown);
            shown.len()
        };
        widen(340);
        let narrow = is_cut("cut", FILE);
        for id in ["line", "named"] {
            let long = is_cut(id, FILE);
            check("as long as the first", long == narrow, (long, narrow));
        }
        // Not the cut for the window as it was before: bold is wider.
        let bold = is_cut("bold", FILE);
        check("a bold one shows less", bold < narrow, (bold, narrow));
        check("one that fits", shows("fits") == "short.txt", shows("fits"));
        for (id, name) in [
            ("cut", FILE),
            ("bold", FILE),
            ("named", "The report"),
            ("fits", "short.txt"),
        ] {
            check(&format!("{id} is called"), d.name(id) == name, d.name(id));
        }
        let _ = desk::capture_screen("narrow.bmp");
        widen(420);
        let wider = is_cut("cut", FILE);
        check("a wider one shows more", wider > narrow, (narrow, wider));
        let m = d.mark();
        ASK.store(1, Ordering::SeqCst);
        d.told("another text", m, &["did 1"]);
        let whole = format!("new-{FILE}");
        is_cut("cut", &whole);
        check("and its name", d.name("cut") == whole, d.name("cut"));
        widen(900);
        for (id, text) in [("cut", whole.as_str()), ("bold", FILE), ("named", FILE)] {
            check(&format!("all of {id}"), shows(id) == text, shows(id));
        }
        check("the name still", d.name("named") == "The report", ());
        widen(340);
        is_cut("cut", &whole);
        let again = is_cut("bold", FILE);
        check("as before", again == bold, (again, bold));
        let _ = desk::capture_screen("again.bmp");
    });
}
