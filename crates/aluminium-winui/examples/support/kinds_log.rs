//! `log <lines>`: what a line more costs in a log of so many, on the UI thread.
//! `log-change`: what the reader sees when the log's settings change.

use std::time::Instant;

use aluminium_core::protocol::Prop;
use aluminium_winui::bindings::*;
use aluminium_winui::kinds::{log_view, Control, Tell};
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

/// Top, left, text.
type Row = (f64, f64, String);

/// The rows that are drawn, by their place.
fn rows(log: &log_view::LogView) -> windows_core::Result<Vec<Row>> {
    let mut all: Vec<Row> = Vec::new();
    let panel: DependencyObject = log.element()?.cast()?;
    for part in 0..VisualTreeHelper::GetChildrenCount(&panel)? {
        let Ok(canvas) = VisualTreeHelper::GetChild(&panel, part)?.cast::<Canvas>() else {
            continue;
        };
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
    root.cast::<IPanel>()?.Children()?.Clear()?;
    match wrong {
        0 => Ok(()),
        _ => Err("WRONG".into()),
    }
}
