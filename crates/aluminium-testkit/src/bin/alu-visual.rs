//! Tools over visual captures (docs/TESTING.md, "Visual snapshots").
//!
//! ```sh
//! alu-visual compare <dir a> <dir b>     # every scene in both: layout, then pixels
//! alu-visual sheets --out <dir> [--title T] [--source S] \
//!     --column "macOS 26=<dir>" --column "Ubuntu 26.04=<dir>" ... [scene prefix ...]
//! ```
//!
//! `compare` reads two capture directories (a report's `<scene>.actual.png`
//! or goldens' `<scene>.png`, with `<scene>.layout.txt`) and prints, per
//! scene in both, whether the layouts are the same and how the pixels
//! differ under the default tolerance; it exits 1 if any scene fails, so
//! two CI runs of the same tree show the capture noise between runners.
//! `sheets` builds the contact sheets (`visual::sheets`).

use aluminium_testkit::visual::{self, sheets, Tolerance};
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("compare") if args.len() == 3 => compare(Path::new(&args[1]), Path::new(&args[2])),
        Some("sheets") => match sheets_command(&args[1..]) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("alu-visual sheets: {e}");
                1
            }
        },
        _ => {
            eprintln!(
                "usage: alu-visual compare <dir a> <dir b>\n       \
                 alu-visual sheets --out <dir> [--title T] [--source S] \
                 --column \"Title=<dir>\" ... [scene prefix ...]"
            );
            2
        }
    };
    std::process::exit(code);
}

/// The scenes with a layout in `dir`, sorted.
fn layouts(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_string_lossy()
                .strip_suffix(".layout.txt")
                .map(String::from)
        })
        .collect();
    out.sort();
    out
}

fn compare(a: &Path, b: &Path) -> i32 {
    let tolerance = Tolerance::default();
    let (mut same, mut inexact, mut failed, mut only) = (0, 0, 0, 0);
    let theirs = layouts(b);
    for scene in layouts(a) {
        if !theirs.contains(&scene) {
            only += 1;
            continue;
        }
        let read = |dir: &Path| std::fs::read_to_string(dir.join(format!("{scene}.layout.txt")));
        let same_layout = match (read(a), read(b)) {
            (Ok(a), Ok(b)) => visual::layout_diff(&a, &b).is_none(),
            (a, b) => a.is_err() && b.is_err(),
        };
        if !same_layout {
            println!("{scene}: LAYOUT DIFFERS");
            failed += 1;
            continue;
        }
        match (sheets::capture_in(a, &scene), sheets::capture_in(b, &scene)) {
            (Some(x), Some(y)) if x.pixels == y.pixels && x.width == y.width => same += 1,
            (Some(x), Some(y)) => {
                let d = visual::diff(&x, &y, &tolerance);
                if d.failed {
                    println!("{scene}: PIXELS FAIL: {}", d.summary());
                    failed += 1;
                } else {
                    println!("{scene}: within tolerance: {}", d.summary());
                    inexact += 1;
                }
            }
            (None, None) => same += 1,
            _ => {
                println!("{scene}: pixels on one side only");
                failed += 1;
            }
        }
    }
    println!(
        "compare: {same} identical, {inexact} within tolerance, {failed} fail, \
         {only} only in {}",
        a.display()
    );
    i32::from(failed > 0)
}

fn sheets_command(args: &[String]) -> Result<(), String> {
    let (mut out, mut title, mut source) = (None, "Contact sheets".to_string(), String::new());
    let mut columns = Vec::new();
    let mut prefixes = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--out" => out = Some(PathBuf::from(value()?)),
            "--title" => title = value()?,
            "--source" => source = value()?,
            "--column" => {
                let v = value()?;
                let (t, d) = v
                    .split_once('=')
                    .ok_or(format!("--column {v:?}: use \"Title=<dir>\""))?;
                columns.push(sheets::Column {
                    title: t.to_string(),
                    dir: PathBuf::from(d),
                });
            }
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other => prefixes.push(other.to_string()),
        }
    }
    let out = out.ok_or("--out is required")?;
    if columns.is_empty() {
        return Err("no --column".into());
    }
    let written = sheets::write(&out, &title, &source, &columns, &prefixes)?;
    println!("{} sheets in {}", written.len(), out.display());
    Ok(())
}
