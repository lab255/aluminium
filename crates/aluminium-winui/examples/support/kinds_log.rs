//! `log <lines>`: what a line more costs in a log of so many, on the UI thread.
//! `log-long`: lines of a megabyte, and one that grows by pieces.
//! `text-size`: whether text follows Windows' text size setting.
//! `log-places`: where its text is for assistive technology, at other scales.
//! `log-change`: what the reader sees when the log's settings change.

use std::time::Instant;

use aluminium_core::protocol::Prop;
use aluminium_windows::line::Edit;
use aluminium_winui::bindings::*;
use aluminium_winui::kinds::{log_view, Control, Tell};
use windows::core::{Interface as _, BSTR};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::System::Ole::{SafeArrayDestroy, SafeArrayGetElement};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_C, VK_CONTROL, VK_RIGHT, VK_SHIFT};
use windows_core::Interface;

use super::desk;
use super::probe::{beat, named, tree_stage, wait};
use super::stage::{pump, result, Stage};

/// What the user may notice: a line in and a line out, in milliseconds.
const LIMIT: f64 = 5.0;

/// 60 letters with its end.
fn lines(from: usize, count: usize) -> String {
    (from..from + count)
        .map(|n| format!("{n:08} the quick brown fox jumps over the lazy dog, twice\n"))
        .collect()
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

/// The step, with the work that XAML has of it: the turns of the loop until three
/// were short.
fn cost(step: impl FnOnce() -> windows_core::Result<()>) -> windows_core::Result<f64> {
    beat("a step");
    let start = Instant::now();
    step()?;
    let (mut all, mut short) = (ms(start), 0);
    while short < 3 {
        // Its picture is made for the next frame.
        std::thread::sleep(std::time::Duration::from_millis(17));
        let turn = Instant::now();
        pump();
        let took = ms(turn);
        all += took;
        short = if took < 0.3 { short + 1 } else { 0 };
        if all > 2000.0 {
            break;
        }
    }
    Ok(all)
}

fn middle(mut all: Vec<f64>) -> (f64, f64) {
    all.sort_by(f64::total_cmp);
    let round = |x: f64| (x * 100.0).round() / 100.0;
    (round(all[all.len() / 2]), round(all[all.len() - 1]))
}

pub fn log(rest: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let count: usize = rest.first().map_or(Ok(10_000), |n| n.parse())?;
    let (stage, root): (Stage, _) = tree_stage("<Canvas @ x:Name='root'/>")?;
    let root: Canvas = named(&root, "root")?;
    stage.show();
    let base = desk::private_mb();
    let kind = log_view::make(Tell::new(|_| {}))?;
    let log = kind.kind.clone();
    let sized: IFrameworkElement = log.element()?.cast()?;
    sized.SetWidth(600.0)?;
    sized.SetHeight(400.0)?;
    root.cast::<IPanel>()?.Children()?.Append(&log.element()?)?;
    log.framed()?;
    wait(300);
    let mut wrong = 0;
    for wrap in [true, false] {
        log.set(Prop::Wrap(wrap))?;
        log.set(Prop::MaxLines(count as u32))?;
        let fill = cost(|| {
            log.set(Prop::Text(lines(0, count)))?;
            log.settle()
        })?;
        let say =
            |what: &str, value: String| result(&format!("{count} wrap {wrap}: {what}"), value);
        say("fill, ms", format!("{fill:.1}"));
        let mut all = Vec::new();
        for n in 0..60 {
            all.push(cost(|| {
                log.append(&lines(count + n, 1));
                log.settle()
            })?);
        }
        let (median, most) = middle(all);
        let good = median < LIMIT || count > 10_000;
        wrong += usize::from(!good);
        let word = if good { "ok" } else { "WRONG" };
        say(
            "a line in and one out, ms",
            format!("{word} {median}, most {most}"),
        );
        let other = cost(|| {
            log.set(Prop::Wrap(!wrap))?;
            log.settle()
        })?;
        say("wrapped the other way, ms", format!("{other:.1}"));
    }
    result("memory, MB", desk::private_mb().saturating_sub(base));
    root.cast::<IPanel>()?.Children()?.Clear()?;
    match wrong {
        0 => Ok(()),
        _ => Err("too slow".into()),
    }
}

/// What is less than a frame, in milliseconds.
const FRAME: f64 = 16.0;

/// Lines that are long, and one that grows.
pub fn long(_: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let (stage, root): (Stage, _) = tree_stage("<Canvas @ x:Name='root'/>")?;
    let root: Canvas = named(&root, "root")?;
    stage.show();
    let kind = log_view::make(Tell::new(|_| {}))?;
    let log = kind.kind.clone();
    let sized: IFrameworkElement = log.element()?.cast()?;
    sized.SetWidth(600.0)?;
    sized.SetHeight(400.0)?;
    root.cast::<IPanel>()?.Children()?.Append(&log.element()?)?;
    log.framed()?;
    wait(300);
    let scroll = {
        let panel: DependencyObject = log.element()?.cast()?;
        VisualTreeHelper::GetChild(&panel, 2)?.cast::<IScrollViewer>()?
    };
    let mut wrong = 0;
    let mut say = |what: &str, all: Vec<f64>| {
        let (median, most) = middle(all);
        let word = if median < FRAME { "ok" } else { "WRONG" };
        wrong += usize::from(median >= FRAME);
        result(what, format!("{word} {median}, most {most}"));
    };
    let json = r#"{"id":12345,"name":"a name","tags":["one","two"],"ok":true},"#;
    for (name, piece, wrap) in [
        ("JSON, wrapped", json.to_string(), true),
        ("JSON, not wrapped", json.to_string(), false),
        ("with tabs, not wrapped", json.replace(',', ",\t"), false),
        ("with tabs, wrapped", json.replace(',', ",\t"), true),
        ("CJK, wrapped", "\u{65e5}\u{672c}\u{8a9e}, ".repeat(6), true),
        (
            "CJK, not wrapped",
            "\u{65e5}\u{672c}\u{8a9e}, ".repeat(6),
            false,
        ),
    ] {
        let text = lines(0, 100) + &piece.repeat((1 << 20) / piece.len()) + "\n" + &lines(100, 3);
        log.set(Prop::Wrap(wrap))?;
        let fill = cost(|| {
            log.set(Prop::Text(text))?;
            log.settle()
        })?;
        result(&format!("1 MB {name}: fill, ms"), format!("{fill:.1}"));
        let mut all = Vec::new();
        for n in 0..12 {
            all.push(cost(|| {
                log.append(&lines(200 + n, 1));
                log.settle()
            })?);
        }
        say(&format!("1 MB {name}: a line after it, ms"), all);
        let mut all = Vec::new();
        // Into it: down in its rows, or along its only one.
        let middle = scroll.ScrollableHeight()? / 2.0;
        if !wrap {
            // It is line 100.
            scroll.ScrollToVerticalOffset(95.0 * 17.0)?;
            wait(300);
            let there = rows(&log)?.iter().any(|row| row.2.contains(&piece[..9]));
            result("it is in view", if there { "ok" } else { "WRONG" });
        }
        for n in 0..12 {
            let on = f64::from(n) * 51.0;
            all.push(cost(|| match wrap {
                true => scroll.ScrollToVerticalOffset(middle + on),
                false => {
                    let to = scroll.ScrollableWidth()? / 2.0 + on;
                    scroll.ChangeViewWithOptionalAnimation(Some(to), None, None, true)?;
                    Ok(())
                }
            })?);
        }
        say(&format!("1 MB {name}: a step inside it, ms"), all);
        let all = (0..12).map(|n| {
            cost(|| {
                log.append(&lines(300 + n, 1));
                log.settle()
            })
        });
        say(
            &format!("1 MB {name}: a line while it is in view, ms"),
            all.collect::<windows_core::Result<_>>()?,
        );
    }
    for wrap in [true, false] {
        log.set(Prop::Wrap(wrap))?;
        log.set(Prop::Text(String::new()))?;
        log.settle()?;
        beat("pieces");
        // A change for each hundred pieces: shown 1000 times.
        let (mut first, mut last) = (Vec::new(), Vec::new());
        let start = Instant::now();
        for n in 0..1000 {
            let one = Instant::now();
            for _ in 0..100 {
                log.append("0123 56.8 ");
            }
            log.settle()?;
            match n {
                0..30 => first.push(ms(one)),
                970.. => last.push(ms(one)),
                _ => {}
            }
            beat("pieces");
        }
        let all = ms(start);
        result(
            &format!("100,000 pieces of 10 bytes, wrap {wrap}: all, ms"),
            format!("{all:.0}"),
        );
        say(&format!("the first hundreds, wrap {wrap}, ms"), first);
        say(&format!("the last hundreds, wrap {wrap}, ms"), last);
        pump();
    }
    // A large text, of which little is kept.
    log.set(Prop::MaxLines(100))?;
    let text = lines(0, 200_000);
    let fill = cost(|| {
        log.set(Prop::Text(text))?;
        log.settle()
    })?;
    result("200,000 lines, 100 kept: fill, ms", format!("{fill:.1}"));
    root.cast::<IPanel>()?.Children()?.Clear()?;
    match wrong {
        0 => Ok(()),
        _ => Err("too slow".into()),
    }
}

/// What a text measures, and after Windows' text size was set to `<percent>`, which
/// is done on a runner only.
pub fn text_size(rest: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let (stage, root): (Stage, _) = tree_stage("<Canvas @ x:Name='root'/>")?;
    let root: Canvas = named(&root, "root")?;
    stage.show();
    let make = || -> windows_core::Result<TextBlock> {
        let block = TextBlock::new()?;
        block.SetFontSize(14.0)?;
        block.SetText("0123456789012345")?;
        Ok(block)
    };
    let of = |block: &TextBlock| -> windows_core::Result<Size> {
        let ui = block.cast::<IUIElement>()?;
        ui.Measure(Size {
            width: f32::INFINITY,
            height: f32::INFINITY,
        })?;
        ui.DesiredSize()
    };
    let (shown, ruler) = (make()?, make()?);
    (root.cast::<IPanel>()?.Children()?).Append(&shown.cast::<UIElement>()?)?;
    wait(300);
    result(
        "at the start",
        format!("{:?} {:?}", of(&shown)?, of(&ruler)?),
    );
    if let Some(percent) = rest.first() {
        if std::env::var_os("GITHUB_ACTIONS").is_none() {
            return Err("only on a runner".into());
        }
        let key = r"HKCU\Software\Microsoft\Accessibility";
        let args = ["add", key, "/v", "TextScaleFactor", "/t", "REG_DWORD", "/d"];
        let done = std::process::Command::new("reg")
            .args(args)
            .args([percent, "/f"])
            .status()?;
        result("set", done);
        desk::settings_changed();
        wait(2000);
        let now = (of(&shown)?, of(&ruler)?, of(&make()?)?);
        result("shown, a ruler, a new one", format!("{now:?}"));
    }
    root.cast::<IPanel>()?.Children()?.Clear()?;
    Ok(())
}

/// Top, left, text.
type Row = (f64, f64, String);

/// The rows that are drawn, by their place.
fn rows(log: &log_view::LogView) -> windows_core::Result<Vec<Row>> {
    let mut all: Vec<Row> = Vec::new();
    let panel: DependencyObject = log.element()?.cast()?;
    // What marks the selection, the text, and the part of it that is selected.
    let layers = VisualTreeHelper::GetChild(&panel, 1)?;
    for part in 1..VisualTreeHelper::GetChildrenCount(&layers)? {
        let canvas = VisualTreeHelper::GetChild(&layers, part)?.cast::<Canvas>()?;
        for block in &*canvas.cast::<IPanel>()?.Children()? {
            let text = block.cast::<ITextBlock>()?.Text()?;
            if !text.is_empty() {
                let to = block.cast::<IUIElement>()?.TransformToVisual(&canvas)?;
                let at = to.TransformPoint(Point { x: 0.0, y: 0.0 })?;
                all.push((at.y.into(), at.x.into(), text));
            }
        }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(all)
}

pub fn change(_: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let (stage, root): (Stage, _) = tree_stage("<Canvas @ x:Name='root'/>")?;
    let root: Canvas = named(&root, "root")?;
    stage.show();
    let kind = log_view::make(Tell::new(|_| {}))?;
    let log = kind.kind.clone();
    let sized: IFrameworkElement = log.element()?.cast()?;
    sized.SetWidth(300.0)?;
    sized.SetHeight(200.0)?;
    root.cast::<IPanel>()?.Children()?.Append(&log.element()?)?;
    log.framed()?;
    log.set(Prop::FollowTail(false))?;
    log.set(Prop::Text(lines(0, 100)))?;
    log.settle()?;
    wait(300);
    let mut wrong = 0;
    let mut look = |what: &str, good: &dyn Fn(&[Row]) -> bool| {
        let mut rows = rows(&log)?;
        let word = if good(&rows) { "ok" } else { "WRONG" };
        wrong += usize::from(word != "ok");
        rows.truncate(2);
        result(what, format!("{word} {rows:?}"));
        windows_core::Result::Ok(())
    };
    look("it begins at the top", &|r| r[0].2.starts_with("00000000"))?;
    let set = |prop: Prop| -> windows_core::Result<()> {
        log.set(prop)?;
        log.settle()?;
        wait(200);
        Ok(())
    };
    // To line 40, as the bar does it.
    let scroll = {
        let panel: DependencyObject = log.element()?.cast()?;
        VisualTreeHelper::GetChild(&panel, 2)?.cast::<IScrollViewer>()?
    };
    let row = rows(&log)?[1].0 - rows(&log)?[0].0;
    let each = rows(&log)?.iter().filter(|r| !r.2.starts_with("0")).count();
    result("rows", format!("{row} {each}"));
    set(Prop::Wrap(false))?;
    look("not wrapped at the top", &|r| {
        r[1].2.starts_with("00000001")
    })?;
    scroll.ScrollToVerticalOffset(40.0 * row)?;
    wait(300);
    look("line 40", &|r| r[0].2.starts_with("00000040"))?;
    set(Prop::Wrap(true))?;
    look("wrapped: the same line", &|r| {
        r[0].2.starts_with("00000040")
    })?;
    set(Prop::MaxLines(70))?;
    look("the cap cuts above it", &|r| r[0].2.starts_with("00000040"))?;
    set(Prop::FontSize(20.0))?;
    look("larger letters", &|r| {
        r[0].2.starts_with("00000040") && r[1].0 - r[0].0 > row + 4.0
    })?;
    sized.SetWidth(500.0)?;
    log.framed()?;
    log.settle()?;
    wait(200);
    look("wider", &|r| r[0].2.starts_with("00000040"))?;
    set(Prop::MaxLines(20))?;
    look("the cap takes it", &|r| r[0].2.starts_with("00000080"))?;
    set(Prop::Text("other\n".into()))?;
    look("another text", &|r| r.len() == 1 && r[0].2 == "other")?;
    wrong += off(&stage, &*log)?;
    root.cast::<IPanel>()?.Children()?.Clear()?;
    match wrong {
        0 => Ok(()),
        _ => Err("WRONG".into()),
    }
}

/// A disabled log does nothing for the user, and what they were in the middle of ends.
/// It is that of `change`, at its top. Returns how much is wrong.
fn off(stage: &Stage, log: &dyn Control) -> Result<usize, Box<dyn std::error::Error>> {
    log.set(Prop::FontSize(14.0))?;
    log.settle()?;
    let ui = log.element()?.cast::<IUIElement>()?;
    let mut wrong = 0;
    let mut check = |what: &str, good: bool, saw: &str| {
        wrong += usize::from(!good);
        let word = if good { "ok" } else { "WRONG" };
        result(what, format!("{word} {saw:?}"));
    };
    let enable = |on: bool| -> windows_core::Result<()> {
        log.set(Prop::Enabled(on))?;
        log.settle()?;
        wait(200);
        Ok(())
    };
    let copied = || -> Result<String, Box<dyn std::error::Error>> {
        desk::set_clipboard("nothing")?;
        log.edit(Edit::Copy)?;
        wait(200);
        Ok(desk::clipboard())
    };
    let place = |x: i32, y: i32| desk::to_screen(stage.hwnd, x, y);

    desk::press(place(40, 20));
    wait(100);
    desk::move_to(place(90, 60));
    wait(200);
    let was = copied()?;
    check("a drag", was != "nothing" && !was.is_empty(), &was);
    enable(false)?;
    // Back over the whole line: a press that went on would select it.
    desk::move_to(place(3, 20));
    wait(200);
    enable(true)?;
    desk::move_to(place(4, 21));
    wait(200);
    desk::release();
    let now = copied()?;
    check("disabled, it ends", now == was, &now);

    ui.Focus(FocusState::Programmatic)?;
    enable(false)?;
    desk::set_clipboard("nothing")?;
    desk::key_with(VK_C, Some(VK_CONTROL));
    wait(200);
    let now = desk::clipboard();
    check("Ctrl+C does nothing", now == "nothing", &now);
    desk::key_with(VK_A, Some(VK_CONTROL));
    desk::key_with(VK_RIGHT, Some(VK_SHIFT));
    log.edit(Edit::SelectAll)?;
    desk::press(place(40, 100));
    desk::move_to(place(90, 140));
    desk::release();
    wait(200);
    let now = copied()?;
    check("nor Copy", now == "nothing", &now);
    enable(true)?;
    let now = copied()?;
    check("nor what selects", now == was, &now);

    let menu = ui.ContextFlyout()?.cast::<IFlyoutBase>()?;
    desk::right_click(place(60, 60));
    wait(700);
    check("its menu", menu.IsOpen()?, "");
    enable(false)?;
    wait(500);
    check("goes", !menu.IsOpen()?, "");
    desk::right_click(place(60, 60));
    wait(700);
    check("and does not come", !menu.IsOpen()?, "");
    // The app has one, which the content shows: this one stays away, whatever else
    // changes.
    log.set(Prop::ContextMenu(true))?;
    for on in [false, true] {
        enable(on)?;
        desk::right_click(place(60, 60));
        wait(700);
        let what = format!("nor beside the app's, enabled: {on}");
        let none = ui.ContextFlyout().is_err();
        check(&what, none && !menu.IsOpen()?, "");
    }
    log.set(Prop::ContextMenu(false))?;
    desk::right_click(place(60, 60));
    wait(700);
    check("without the app's it comes", menu.IsOpen()?, "");
    menu.Hide()?;
    Ok(wrong)
}

/// Where UI Automation says that a row is: as a range of the text, and as the block
/// that draws it. And the line that it finds in the middle of that block.
fn places_of(hwnd: isize, row: &str) -> windows::core::Result<([f64; 4], RECT, String)> {
    let automation = desk::automation()?;
    // SAFETY: a UI Automation client of a window of this process.
    unsafe {
        let root = automation.ElementFromHandle(HWND(hwnd as _))?;
        let find = |property, value: &str, within: &IUIAutomationElement| {
            let is = automation.CreatePropertyCondition(property, &VARIANT::from(value))?;
            within.FindFirst(TreeScope_Subtree, &is)
        };
        let log = find(UIA_LocalizedControlTypePropertyId, "log", &root)?;
        let text: IUIAutomationTextPattern = log.GetCurrentPattern(UIA_TextPatternId)?.cast()?;
        let range = text
            .DocumentRange()?
            .FindText(&BSTR::from(row), false, false)?;
        let array = range.GetBoundingRectangles()?;
        let mut place = [f64::NAN; 4];
        for (n, to) in place.iter_mut().enumerate() {
            SafeArrayGetElement(array, &(n as i32), (to as *mut f64).cast())?;
        }
        SafeArrayDestroy(array)?;
        let walker = automation.RawViewWalker()?;
        let mut next = walker.GetFirstChildElement(&log)?;
        while next.CurrentName()? != row {
            next = walker.GetNextSiblingElement(&next)?;
        }
        let block = next.CurrentBoundingRectangle()?;
        let under = text.RangeFromPoint(POINT {
            x: (block.left + block.right) / 2,
            y: (block.top + block.bottom) / 2,
        })?;
        under.ExpandToEnclosingUnit(TextUnit_Line)?;
        Ok((place, block, under.GetText(-1)?.to_string()))
    }
}

pub fn places(_: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let (stage, root): (Stage, _) = tree_stage("<Canvas @ x:Name='root'/>")?;
    let root: Canvas = named(&root, "root")?;
    stage.show();
    let kind = log_view::make(Tell::new(|_| {}))?;
    let log = kind.kind.clone();
    let sized: IFrameworkElement = log.element()?.cast()?;
    sized.SetWidth(300.0)?;
    sized.SetHeight(200.0)?;
    root.cast::<IPanel>()?.Children()?.Append(&log.element()?)?;
    log.framed()?;
    log.append("line 1\nline 2\nline 3\nline 4\n");
    log.settle()?;
    let (hwnd, mut wrong) = (stage.hwnd.0 as isize, 0);
    for scale in [1.0, 1.5, 2.0] {
        let bridge = stage.island.bridge()?.cast::<IContentSiteBridge>()?;
        bridge.SetOverrideScale(scale)?;
        wait(500);
        let asked =
            std::thread::spawn(move || places_of(hwnd, "line 3").map_err(|e| e.to_string()));
        while !asked.is_finished() {
            wait(20);
        }
        let (at, block, under) = asked.join().map_err(|_| "it panicked")??;
        let near = |a: f64, b: i32| (a - f64::from(b)).abs() <= 2.5;
        let good = near(at[0], block.left)
            && near(at[1], block.top)
            && near(at[0] + at[2], block.right)
            && under == "line 3\n";
        wrong += usize::from(!good);
        let word = if good { "ok" } else { "WRONG" };
        let line = format!("{word} {at:?} {block:?} {under:?}");
        result(&format!("at a scale of {scale}"), line);
    }
    root.cast::<IPanel>()?.Children()?.Clear()?;
    match wrong {
        0 => Ok(()),
        _ => Err("WRONG".into()),
    }
}
