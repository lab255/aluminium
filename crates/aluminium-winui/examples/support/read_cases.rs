//! What a screen reader has of a `LogView` in the real content: `log-read` (all of its
//! text, where it is, what is selected, its scrolling, and what it is told of) and
//! `log-read-wide` (long lines that are not wrapped, and characters that are not ASCII).
//! It also measures what it costs to read a long log.

use std::sync::atomic::AtomicUsize;

use windows::core::{IUnknown, IUnknown_Vtbl, BSTR, GUID, HRESULT};
use windows::Win32::Foundation::{E_NOINTERFACE, S_OK};
use windows::Win32::System::Com::IAgileObject;
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetUBound, SafeArrayUnaccessData,
};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_C, VK_CONTROL, VK_END, VK_HOME, VK_SHIFT};

use super::log_cases::{drive, numbered};
use super::review_cases::copied;
use super::*;

const START: TextPatternRangeEndpoint = TextPatternRangeEndpoint_Start;
const END: TextPatternRangeEndpoint = TextPatternRangeEndpoint_End;

type Range = IUIAutomationTextRange;

/// The events that came: that the text changed, what is selected, and what is to be said.
static CAME: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
const LISTENED: [UIA_EVENT_ID; 3] = [
    UIA_Text_TextChangedEventId,
    UIA_Text_TextSelectionChangedEventId,
    UIA_LiveRegionChangedEventId,
];

/// What listens. By hand, as in `ends_cases.rs`.
#[repr(transparent)]
struct Listener(&'static IUIAutomationEventHandler_Vtbl);

static LISTENER: Listener = Listener(&IUIAutomationEventHandler_Vtbl {
    base__: IUnknown_Vtbl {
        QueryInterface: is,
        AddRef: count,
        Release: count,
    },
    HandleAutomationEvent: came,
});

unsafe extern "system" fn is(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let known = [
        IUnknown::IID,
        IAgileObject::IID,
        IUIAutomationEventHandler::IID,
    ];
    // SAFETY: COM's contract of `QueryInterface`.
    unsafe {
        let is = known.contains(&*iid);
        *out = if is { this } else { std::ptr::null_mut() };
        if is {
            S_OK
        } else {
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn count(_: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn came(_: *mut c_void, _: *mut c_void, event: UIA_EVENT_ID) -> HRESULT {
    if let Some(n) = LISTENED.iter().position(|one| *one == event) {
        CAME[n].fetch_add(1, Ordering::SeqCst);
    }
    S_OK
}

fn events() -> [usize; 3] {
    [0, 1, 2].map(|n| CAME[n].load(Ordering::SeqCst))
}

// SAFETY of the calls below: plain calls of a UI Automation client.
impl Driver {
    fn log_has<T: Interface>(&self, pattern: UIA_PATTERN_ID) -> T {
        unsafe { self.log().GetCurrentPattern(pattern) }
            .and_then(|p| p.cast())
            .unwrap()
    }

    fn all(&self) -> Range {
        let text: IUIAutomationTextPattern = self.log_has(UIA_TextPatternId);
        unsafe { text.DocumentRange() }.unwrap()
    }

    fn found(&self, text: &str) -> Range {
        unsafe { self.all().FindText(&BSTR::from(text), false, false) }.unwrap()
    }

    fn selected(&self) -> Range {
        let text: IUIAutomationTextPattern = self.log_has(UIA_TextPatternId);
        unsafe { text.GetSelection().and_then(|all| all.GetElement(0)) }.unwrap()
    }

    fn seen(&self) -> String {
        let text: IUIAutomationTextPattern = self.log_has(UIA_TextPatternId);
        text_of(&unsafe { text.GetVisibleRanges().and_then(|all| all.GetElement(0)) }.unwrap())
    }

    /// Where the row that draws `text` is on the screen.
    fn drawn_at(&self, text: &str) -> [f64; 4] {
        let (place, scale) = (self.place(), self.scale());
        let row = self.drawn().into_iter().find(|row| row.text == text);
        let row = row.unwrap_or_else(|| panic!("no row {text:?}"));
        [
            f64::from(place.left) + row.left * scale,
            f64::from(place.top) + row.top * scale,
            (row.right - row.left) * scale,
            0.0,
        ]
    }
}

pub(super) fn text_of(range: &Range) -> String {
    unsafe { range.GetText(-1) }.unwrap().to_string()
}

pub(super) fn places(range: &Range) -> Vec<[f64; 4]> {
    unsafe {
        let array = range.GetBoundingRectangles().unwrap();
        let len = SafeArrayGetUBound(array, 1).unwrap() + 1;
        let mut data = std::ptr::null_mut();
        SafeArrayAccessData(array, &mut data).unwrap();
        let all = std::slice::from_raw_parts(data.cast::<f64>(), len as usize).to_vec();
        SafeArrayUnaccessData(array).unwrap();
        SafeArrayDestroy(array).unwrap();
        all.chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect()
    }
}

/// The left, the top and the width: nobody knows the height of a row from outside.
fn is_there(place: &[f64; 4], row: &[f64; 4]) -> bool {
    (0..3).all(|n| (place[n] - row[n]).abs() <= 2.5)
}

pub fn read() {
    drive(true, 1_000, &numbered(0..200), |d| {
        d.ends_with("it opens at the end", "line 199");
        d.stands();
        let log = d.log();
        unsafe {
            let kind = log.CurrentControlType();
            check("an edit", kind == Ok(UIA_EditControlTypeId), kind);
            let live = log
                .cast::<IUIAutomationElement5>()
                .and_then(|e| e.CurrentLiveSetting());
            check("nothing is said by itself", live == Ok(Off), live);
        }

        let whole = numbered(0..200);
        let whole = whole.trim_end();
        let got = text_of(&d.all());
        check("all of its text", got == whole, got.len());
        let value: IUIAutomationValuePattern = d.log_has(UIA_ValuePatternId);
        unsafe {
            let got = value.CurrentValue().unwrap().to_string();
            check("its value too", got == whole, got.len());
            let only = value.CurrentIsReadOnly();
            check(
                "only to read",
                only.as_ref().is_ok_and(|b| b.as_bool()),
                only,
            );
            let set = value.SetValue(&BSTR::from("x"));
            check("nobody sets it", set.is_err(), set);
            let known = d.all().GetAttributeValue(UIA_IsReadOnlyAttributeId);
            let only = known.as_ref().is_ok_and(|v| bool::try_from(v) == Ok(true));
            check("the text says so too", only, known.map(|v| v.vt()));
            let other = d.all().GetAttributeValue(UIA_FontWeightAttributeId);
            let none = (d.automation.ReservedNotSupportedValue())
                .and_then(|none| IUnknown::try_from(&other.clone()?).map(|v| v == none));
            check("what it does not know", none == Ok(true), none);
        }

        // Without a selection: the end that it follows.
        let caret = d.selected();
        unsafe {
            let at = caret.CompareEndpoints(START, &d.all(), END);
            check("the caret is at the end", at == Ok(0), at);
            caret.ExpandToEnclosingUnit(TextUnit_Line).unwrap();
        }
        let got = text_of(&caret);
        check("and has a line", got == "line 199", got);
        let (seen, rows) = (d.seen(), d.rows());
        check(
            "what is in view",
            seen == rows.join("\n"),
            (seen, rows.len()),
        );

        // A place, both ways.
        let range = d.found("line 42\n");
        unsafe {
            (range.MoveEndpointByUnit(END, TextUnit_Character, -1)).unwrap();
            check("out of view", places(&range).is_empty(), places(&range));
            range.ScrollIntoView(true).unwrap();
        }
        d.starts_with("it is brought to the top", "line 42");
        d.stands();
        let (place, row) = (places(&range), d.drawn_at("line 42"));
        let there = place.len() == 1 && is_there(&place[0], &row);
        check("where it is drawn", there, (&place, row));
        let text: IUIAutomationTextPattern = d.log_has(UIA_TextPatternId);
        let row = d.drawn_at("line 45");
        unsafe {
            let at = POINT {
                x: (row[0] + row[2] * 0.9) as i32,
                y: (row[1] + 8.0) as i32,
            };
            let under = text.RangeFromPoint(at).unwrap();
            let (from, _) = (under.Clone().unwrap(), ());
            under.ExpandToEnclosingUnit(TextUnit_Word).unwrap();
            check(
                "what is at a point",
                text_of(&under) == "45",
                text_of(&under),
            );
            under.ExpandToEnclosingUnit(TextUnit_Line).unwrap();
            check("its line", text_of(&under) == "line 45\n", text_of(&under));
            let before = from.CompareEndpoints(START, &under, START);
            check("the character there", before == Ok(6), before);
            let moved = under.Move(TextUnit_Line, 2);
            let got = text_of(&under);
            check(
                "two lines on",
                moved == Ok(2) && got == "line 47\n",
                (moved, got),
            );
            let same = under.Compare(&under.Clone().unwrap());
            check(
                "a copy is the same",
                same.as_ref().is_ok_and(|b| b.as_bool()),
                same,
            );
            let around = under.GetEnclosingElement().unwrap();
            let same = d.automation.CompareElements(&around, &d.log());
            check(
                "it is in the log",
                same.as_ref().is_ok_and(|b| b.as_bool()),
                same,
            );
            range.ScrollIntoView(false).unwrap();
        }
        d.ends_with("it is brought to the bottom", "line 42");

        // The selection, both ways.
        let handler = &LISTENER as *const Listener as *mut c_void;
        let handler = unsafe { IUIAutomationEventHandler::from_raw(handler) };
        for event in LISTENED {
            let listens = unsafe {
                (d.automation).AddAutomationEventHandler(
                    event,
                    &d.log(),
                    TreeScope_Element,
                    None,
                    &handler,
                )
            };
            check("it listens", listens.is_ok(), listens);
        }
        let was = events();
        unsafe { range.Select() }.unwrap();
        desk::click(d.middle());
        d.until("it has the focus", || d.is_log_focused());
        unsafe { range.Select() }.unwrap();
        d.settle();
        let got = copied(|| d.key_with(VK_C, VK_CONTROL));
        check("it is selected", got == "line 42", got);
        let got = text_of(&d.selected());
        check("and read back", got == "line 42", got);
        d.until("that is told", || events()[1] > was[1]);

        // Lines that come, one at a time: no word is said for them.
        let was = events();
        for n in 200..300 {
            d.add(&format!("line {n}\n"));
            std::thread::sleep(Duration::from_millis(5));
        }
        d.until("the text is told to be new", || events()[0] > was[0]);
        d.settle();
        std::thread::sleep(Duration::from_millis(500));
        let now = events();
        check("nothing else is", now[1..] == was[1..], (was, now));
        check(
            "a range stays on its text",
            text_of(&range) == "line 42",
            (),
        );
        // The cap takes the line: the range is at the start of what is left.
        d.add(&numbered(300..1_100));
        d.until("its line goes", || text_of(&range).is_empty());
        unsafe { range.ExpandToEnclosingUnit(TextUnit_Line) }.unwrap();
        let got = text_of(&range);
        check("it is at the start then", got == "line 100\n", got);

        // Its scrolling.
        let view: IUIAutomationScrollPattern = d.log_has(UIA_ScrollPatternId);
        let same = UIA_ScrollPatternNoScroll;
        unsafe {
            view.SetScrollPercent(same, 0.0).unwrap();
            d.starts_with("to the start", "line 100");
            let at = view.CurrentVerticalScrollPercent();
            check("and it says so", at == Ok(0.0), at);
            view.Scroll(ScrollAmount_NoAmount, ScrollAmount_SmallIncrement)
                .unwrap();
            d.starts_with("a step", "line 101");
            view.SetScrollPercent(same, 50.0).unwrap();
            d.settle();
            let at = view.CurrentVerticalScrollPercent();
            let half = at.as_ref().is_ok_and(|at| (at - 50.0).abs() < 1.0);
            check("half of it", half, at);
            let size = view.CurrentVerticalViewSize();
            let some = size.as_ref().is_ok_and(|s| (1.0..5.0).contains(s));
            check("the part in view", some, size);
            let across = view.CurrentHorizontallyScrollable();
            check(
                "not sideways",
                across.as_ref().is_ok_and(|b| !b.as_bool()),
                across,
            );
            let refused = view.SetScrollPercent(50.0, same);
            check("and it refuses", refused.is_err(), refused);
            view.SetScrollPercent(same, 100.0).unwrap();
        }
        d.ends_with("to the end", "line 1099");
        d.add("one more\n");
        d.ends_with("it follows again", "one more");

        // The keys select for it too.
        d.key(VK_HOME);
        d.key_with(VK_END, VK_SHIFT);
        d.settle();
        let got = text_of(&d.selected());
        check("selected by key", !got.is_empty(), got.len());
        d.look("log-read");
    });
}

pub fn wide() {
    let long = "x".repeat(300) + " end\n";
    let text = numbered(0..50) + "\u{5b57}\u{5b57}\tab \u{e9}\u{1f600}!\n" + &long + "last\n";
    drive(false, 0, &text, |d| {
        d.ends_with("it opens", "last");
        d.stands();
        let word = d.found("ab");
        // Two wide characters, and a tab to the eighth column.
        let (place, last) = (places(&word), d.drawn_at("last"));
        let one = last[2] / 4.0;
        let want = [last[0] + 8.0 * one, 0.0, 2.0 * one];
        let there = place.len() == 1
            && (place[0][0] - want[0]).abs() < 2.5
            && (place[0][2] - want[2]).abs() < 2.5;
        check("after a tab", there, (&place, want));
        unsafe {
            // A limit counts what Windows counts, and cuts no character in two.
            let some = d.found("\u{e9}\u{1f600}!");
            let got = [2, 3].map(|n| some.GetText(n).unwrap().to_string());
            check("a limit", got == ["\u{e9}", "\u{e9}\u{1f600}"], got);
            let end = d.found(" end");
            check(
                "the end is beside the view",
                places(&end).is_empty(),
                places(&end),
            );
            end.ScrollIntoView(false).unwrap();
            d.settle();
            d.stands();
            let place = places(&end);
            let (log, one) = (d.place(), place.len() == 1);
            let inside = one && place[0][0] + place[0][2] <= f64::from(log.right) + 1.0;
            check("it is brought into view", inside, (place, log));
            let view: IUIAutomationScrollPattern = d.log_has(UIA_ScrollPatternId);
            let at = view.CurrentHorizontalScrollPercent();
            check("sideways", at.as_ref().is_ok_and(|at| *at > 90.0), at);
            view.SetScrollPercent(0.0, UIA_ScrollPatternNoScroll)
                .unwrap();
            d.settle();
            let at = view.CurrentHorizontalScrollPercent();
            check("and back", at == Ok(0.0), at);
        }
        for lines in [10_000, 90_000] {
            d.add(&numbered(0..lines));
            d.settle();
            cost(d);
        }
    });
}

/// What the calls of a screen reader take: each goes to the UI thread and back.
fn cost(d: &Driver) {
    let text: IUIAutomationTextPattern = d.log_has(UIA_TextPatternId);
    let middle = |act: &dyn Fn()| {
        let mut all: Vec<f64> = (0..21)
            .map(|_| {
                let from = Instant::now();
                act();
                from.elapsed().as_secs_f64() * 1_000.0
            })
            .collect();
        all.sort_by(f64::total_cmp);
        (all[10] * 100.0).round() / 100.0
    };
    unsafe {
        let range = d.selected();
        range.ExpandToEnclosingUnit(TextUnit_Line).unwrap();
        let length = text_of(&d.all()).len();
        let plain = middle(&|| drop(d.log().CurrentControlType()));
        let caret = middle(&|| drop(text.GetSelection()));
        let line = middle(&|| drop(range.Move(TextUnit_Line, -1)));
        let read = middle(&|| drop(range.GetText(-1)));
        let whole = middle(&|| drop(text_of(&d.all())));
        println!(
            "RESULT a log of {length} bytes, ms: a call that needs no text {plain}, \
             the caret {caret}, a line back {line}, that line {read}, all of it {whole}"
        );
    }
}
