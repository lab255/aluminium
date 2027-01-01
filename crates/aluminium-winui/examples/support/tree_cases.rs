//! A window with pages as another program reads it, for `content_probe`: `web-tree`,
//! and `web-tree-plain` with Win32's own backend, whose answers count. It is searched,
//! walked through both ways, and asked for the focus and for what is at a place,
//! before the pages have loaded and after. `at-point` and `at-point-plain` are the same for
//! the controls in a window without a page. `tree-ends`: our peers go with their
//! controls.

use std::sync::atomic::AtomicBool;

use aluminium_windows::WindowsBackend;
use aluminium_winui::xaml::peers;
use windows::Win32::UI::Accessibility::*;

use super::state_cases::{is_heard, listener};
use super::surface_cases::beat;
use super::*;

/// Ours, from top to bottom, with a page after the first and after the third.
const OURS: [&str; 5] = ["before", "between", "drawn", "after", "last"];
const FIELDS: [&str; 2] = ["field1", "field2"];
/// More than there is, with each page twice.
const MANY: usize = 300;

fn page(n: usize) -> Surface {
    let page = WebView::new(move || {
        format!("data:text/html,<body style='margin:0'><input id='field{n}' style='height:40px'>")
    });
    Surface::new()
        .height(80.0)
        .child(page.on_navigated(|_| say("loaded")))
        .test_id(format!("page{n}"))
}

fn view() -> View {
    let drawn = plain("drawn").control_style(ControlStyle::Themed);
    Column::new()
        .padding(20.0)
        .gap(8.0)
        .child(plain("before").test_id("before"))
        .child(page(1))
        .child(plain("between").test_id("between"))
        .child(drawn.test_id("drawn"))
        .child(page(2))
        .child(plain("after").test_id("after"))
        .child(plain("last").test_id("last"))
        .into()
}

fn id_of(element: &IUIAutomationElement) -> String {
    // SAFETY: a plain read.
    unsafe { element.CurrentAutomationId() }
        .unwrap_or_default()
        .to_string()
}

/// Each element under `root`, in order, and whether there is an end to them.
fn walk(
    walker: &IUIAutomationTreeWalker,
    root: &IUIAutomationElement,
    forwards: bool,
) -> (Vec<IUIAutomationElement>, bool) {
    let (mut all, mut left) = (Vec::new(), vec![root.clone()]);
    while let Some(element) = left.pop() {
        // SAFETY: a UI Automation client.
        unsafe {
            // Its neighbour after what is in it.
            let (inside, next) = match forwards {
                true => (
                    walker.GetFirstChildElement(&element),
                    walker.GetNextSiblingElement(&element),
                ),
                false => (
                    walker.GetLastChildElement(&element),
                    walker.GetPreviousSiblingElement(&element),
                ),
            };
            if !all.is_empty() {
                left.extend(next.ok());
            }
            left.extend(inside.ok());
        }
        all.push(element);
        if all.len() > MANY {
            return (all, false);
        }
    }
    (all, true)
}

/// Each of `want` is there once.
fn once(what: &str, all: &[String], want: &[&str]) {
    let counts: Vec<_> = (want.iter())
        .map(|id| (*id, all.iter().filter(|other| other == id).count()))
        .collect();
    check(what, counts.iter().all(|(_, n)| *n == 1), &counts);
}

fn read(d: &Driver, when: &str, want: &[&str]) {
    // SAFETY: a UI Automation client.
    unsafe {
        let a = &d.automation;
        let root = a.ElementFromHandle(d.hwnd).unwrap();
        let views = [
            ("control", a.ControlViewCondition(), a.ControlViewWalker()),
            ("raw", a.RawViewCondition(), a.RawViewWalker()),
        ];
        for (view, condition, walker) in views {
            let cache = a.CreateCacheRequest().unwrap();
            cache.SetTreeFilter(&condition.unwrap()).unwrap();
            let every = a.CreateTrueCondition().unwrap();
            let found = root.FindAllBuildCache(TreeScope_Descendants, &every, &cache);
            let found = found.unwrap();
            let all: Vec<_> = (0..found.Length().unwrap())
                .map(|n| id_of(&found.GetElement(n).unwrap()))
                .collect();
            once(&format!("{when}, {view}: a search"), &all, want);
            let walker = walker.unwrap();
            for (way, forwards) in [("forwards", true), ("backwards", false)] {
                let (all, ends) = walk(&walker, &root, forwards);
                let what = format!("{when}, {view}: {way}");
                check(&format!("{what}, to an end"), ends, all.len());
                let ids: Vec<_> = all.iter().map(id_of).collect();
                once(&what, &ids, want);
                if view == "control" {
                    for element in all.iter().take(60) {
                        println!("TREE {what}: {}", desk::line_of(element));
                    }
                }
            }
        }
        for id in want {
            let Ok(element) = desk::find(a, &root, id) else {
                check(&format!("{when}: {id} is found"), false, ());
                continue;
            };
            let r = element.CurrentBoundingRectangle().unwrap_or_default();
            // Between its options a group shows nothing.
            let at = match *id {
                "radio" => POINT {
                    x: r.left + 10,
                    y: r.top + (r.bottom - r.top) / 4,
                },
                _ => POINT {
                    x: (r.left + r.right) / 2,
                    y: (r.top + r.bottom) / 2,
                },
            };
            let there = a.ElementFromPoint(at);
            let saw = there.as_ref().map(desk::line_of);
            // Or a part of it: the text field of a number's.
            let up = a.ControlViewWalker().unwrap();
            let (mut next, mut same) = (there.clone(), false);
            // Of a page, the page at least.
            let page = id.replace("field", "page");
            for _ in 0..3 {
                let Ok(now) = next else { break };
                same |= [*id, &page].contains(&&*id_of(&now));
                next = up.GetParentElement(&now);
            }
            check(&format!("{when}: what is at {id}"), same, saw);
            // It is the same one from above, from below and with the focus.
            let is = |other: &IUIAutomationElement| {
                (a.CompareElements(&element, other)).is_ok_and(|same| same.as_bool())
            };
            let mut next =
                (up.GetParentElement(&element)).and_then(|p| up.GetFirstChildElement(&p));
            let mut among = 0;
            while let Ok(child) = next {
                among += usize::from(is(&child));
                next = up.GetNextSiblingElement(&child);
            }
            check(
                &format!("{when}: {id} is in what it is in"),
                among == 1,
                among,
            );
            if let Ok(label) = element.CurrentLabeledBy() {
                println!("TREE {id} has a label: {}", desk::line_of(&label));
            }
            let page = FIELDS.contains(id);
            let can = element
                .CurrentIsKeyboardFocusable()
                .is_ok_and(|can| can.as_bool());
            if can && !page && element.SetFocus().is_ok() {
                d.settle();
                let now = a.GetFocusedElement();
                let same = now.as_ref().is_ok_and(|now| is(now) || id_of(now) != *id);
                let saw = now.map(|now| desk::line_of(&now));
                check(&format!("{when}: {id} with the focus"), same, saw);
            }
        }
    }
}

fn cases(d: &Driver, asked: bool) {
    read(d, "early", &OURS);
    let end = Instant::now() + Duration::from_secs(60);
    let loaded = || d.since(0).iter().filter(|line| *line == "loaded").count() == 2;
    while !loaded() && Instant::now() < end {
        beat();
    }
    check("the pages are there", loaded(), ());
    d.settle();
    let mut want = OURS.to_vec();
    want.extend(FIELDS);
    read(d, "loaded", &want);
    let mut client = listener(d.hwnd);
    for (n, field) in FIELDS.iter().enumerate() {
        let r = d.rect(&format!("page{}", n + 1));
        desk::click(POINT {
            x: r.left + 20,
            y: r.top + 20,
        });
        // What it is in leads to the window. Our answer to a program that asks for the
        // focus, and does not wait to be told, is another: `docs/WINUI.md`.
        let told = wait(|| is_heard(&format!("focus {field} in "), " in the window"));
        check(&format!("another program hears of {field}"), told, ());
        if asked {
            d.until(&format!("{field} has the focus"), || d.focused() == *field);
        }
    }
    drop(client.stdin.take());
    let _ = client.wait();
}

const KINDS: [&str; 14] = [
    "button", "check", "switch", "radio", "slider", "field", "secret", "number", "choice", "area",
    "scroll", "inside", "surface", "words",
];

fn kinds() -> View {
    let native = ControlStyle::Native;
    let inside = plain("inside").control_style(native).test_id("inside");
    Column::new()
        .padding(20.0)
        .gap(6.0)
        .child(plain("button").control_style(native).test_id("button"))
        .child(
            Checkbox::new("check")
                .control_style(native)
                .test_id("check"),
        )
        .child(Switch::new().control_style(native).test_id("switch"))
        .child(
            RadioGroup::new(["One", "Two"])
                .control_style(native)
                .test_id("radio"),
        )
        .child(
            Slider::new(0.0, 10.0)
                .control_style(native)
                .test_id("slider"),
        )
        .child(TextInput::new().control_style(native).test_id("field"))
        .child(SecureInput::new().control_style(native).test_id("secret"))
        .child(
            NumberInput::new(0.0, 10.0)
                .control_style(native)
                .test_id("number"),
        )
        .child(
            Select::new(["One", "Two"])
                .control_style(native)
                .test_id("choice"),
        )
        .child(TextArea::new().height(50.0).test_id("area"))
        .child(
            Scroll::new(Column::new().child(inside))
                .height(50.0)
                .test_id("scroll"),
        )
        .child(
            Surface::new()
                .height(20.0)
                .a11y_role(AccessibilityRole::Button)
                .a11y_label("surface")
                .on_click(|| {})
                .test_id("surface"),
        )
        .child(Text::new("words").test_id("words"))
        .into()
}

/// Whether the app shows more controls.
static MORE: AtomicBool = AtomicBool::new(false);

fn more() -> View {
    let on = signal(false);
    interval(10, move || {
        if on.get() != MORE.load(Ordering::SeqCst) {
            on.set(!on.get());
            say(format!("more {}", on.get()));
        }
    })
    .detach();
    let some = move || {
        let native = ControlStyle::Native;
        let all = Column::new().child(plain("stays"));
        match on.get() {
            false => all.into(),
            true => (0..10)
                .fold(all, |all, _| {
                    all.child(plain("one").control_style(native))
                        .child(Checkbox::new("two").control_style(native))
                        .child(TextInput::new().control_style(native))
                })
                .into(),
        }
    };
    Dyn::new(some).into()
}

/// Our peers go with their controls, also once another program has had them.
pub fn ends() {
    let app = App::new().window(Window::new("Content", more).size(420.0, 700.0));
    let done = run(app, WinUiBackend::new(), |d| {
        let round = || {
            for on in [true, false] {
                let at = d.mark();
                MORE.store(on, Ordering::SeqCst);
                let line = format!("more {on}");
                d.until(&line, || d.since(at).contains(&line));
                d.settle();
                // SAFETY: a UI Automation client.
                unsafe {
                    let walker = d.automation.ControlViewWalker().unwrap();
                    let (all, _) = walk(&walker, &d.root, true);
                    for element in &all {
                        let r = element.CurrentBoundingRectangle().unwrap_or_default();
                        let (x, y) = (r.left + 5, r.top + 5);
                        let _ = d.automation.ElementFromPoint(POINT { x, y });
                    }
                    println!("TREE {line}: {} elements, {} peers", all.len(), peers());
                }
            }
        };
        round();
        d.settle();
        std::thread::sleep(Duration::from_millis(500));
        let first = peers();
        for _ in 0..3 {
            round();
        }
        let back = wait(|| peers() <= first);
        check("the peers go with their controls", back, (first, peers()));
    });
    check("the app ends well", done.is_ok(), done);
    check("and all of them with the app", peers() == 0, peers());
}

fn kinds_shown() -> App {
    App::new().window(Window::new("Content", kinds).size(420.0, 700.0))
}

fn kind_cases(d: &Driver) {
    d.settle();
    read(d, "kinds", &KINDS);
}

/// A calendar's days are found in it, and it is at their places.
fn days(d: &Driver) {
    d.settle();
    // SAFETY: a UI Automation client.
    unsafe {
        let a = &d.automation;
        let walker = a.ControlViewWalker().unwrap();
        for (way, forwards) in [("forwards", true), ("backwards", false)] {
            let (all, ends) = walk(&walker, &d.element("days"), forwards);
            let days = all.iter().filter(|e| desk::line_of(e).contains("2026"));
            let days = days.count();
            check(
                &format!("days {way}"),
                ends && days >= 28,
                (all.len(), days),
            );
        }
        // At each of them is the calendar, or a part of it.
        let (all, _) = walk(&walker, &d.element("days"), true);
        for element in &all[1..] {
            let r = element.CurrentBoundingRectangle().unwrap_or_default();
            if r.right - r.left < 10 || r.bottom - r.top < 10 {
                continue;
            }
            let at = POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            };
            let mut next = a.ElementFromPoint(at);
            let saw = next.as_ref().map(desk::line_of).ok();
            let mut inside = false;
            for _ in 0..6 {
                let Ok(now) = next else { break };
                inside |= id_of(&now) == "days";
                next = walker.GetParentElement(&now);
            }
            let want = desk::line_of(element);
            check("at a part of the calendar", inside, (want, saw));
        }
    }
}

pub fn kinds_tree() {
    let done = run(kinds_shown(), WinUiBackend::new(), kind_cases);
    check("the app ends well", done.is_ok(), done);
    let calendar = || {
        let day = signal(Date::new(2026, 5, 15).unwrap());
        DatePicker::new(day)
            .control_style(ControlStyle::Native)
            .style(DatePickerStyle::Calendar)
            .test_id("days")
            .into()
    };
    let window = Window::new("Content", calendar).size(420.0, 460.0);
    let done = run(App::new().window(window), WinUiBackend::new(), days);
    check("the app ends well", done.is_ok(), done);
}

pub fn kinds_tree_plain() {
    let done = run_by(kinds_shown(), WindowsBackend::new(), kind_cases);
    check("the app ends well", done.is_ok(), done);
}

fn shown() -> App {
    App::new().window(Window::new("Content", view).size(420.0, 460.0))
}

pub fn tree() {
    let done = run(shown(), WinUiBackend::new(), |d| cases(d, false));
    check("the app ends well", done.is_ok(), done);
}

pub fn tree_plain() {
    let done = run_by(shown(), WindowsBackend::new(), |d| cases(d, true));
    check("the app ends well", done.is_ok(), done);
}
