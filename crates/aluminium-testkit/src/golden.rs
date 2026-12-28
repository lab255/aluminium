//! Golden files: compare text with a checked-in snapshot.
//!
//! Snapshots live in `crates/aluminium-testkit/tests/snapshots/`. To accept
//! new output after an intended change, re-run the tests with
//! `ALUMINIUM_BLESS=1` and review the diff before committing.

use std::path::PathBuf;

/// Set to `1` to write actual output over the golden files.
pub const BLESS_ENV: &str = "ALUMINIUM_BLESS";

/// The directory holding golden files.
pub fn snapshot_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")
}

fn blessing() -> bool {
    std::env::var_os(BLESS_ENV).is_some_and(|v| !v.is_empty() && v != "0")
}

/// Assert that `actual` equals the golden file `name`, or rewrite the file
/// when [`BLESS_ENV`] is set. Line endings are normalised, so a CRLF
/// checkout compares equal.
pub fn assert_golden(name: &str, actual: &str) {
    if let Err(message) = check_golden(name, actual) {
        panic!("{message}");
    }
}

/// Like [`assert_golden`], but returns the mismatch instead of panicking,
/// so a test can check every golden before failing. A layout
/// (`<name>.layout.txt`) may have other widget ids
/// ([`layout_diff`](crate::visual::layout_diff)).
pub fn check_golden(name: &str, actual: &str) -> Result<(), String> {
    let path = snapshot_dir().join(name);
    let actual = normalise(actual);
    if blessing() {
        std::fs::create_dir_all(path.parent().expect("snapshot path has a parent"))
            .expect("create snapshot directory");
        let unchanged = std::fs::read_to_string(&path).is_ok_and(|old| normalise(&old) == actual);
        if !unchanged {
            std::fs::write(&path, &actual).expect("write golden file");
        }
        return Ok(());
    }
    let expected = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "golden file {} is missing or unreadable ({e}).\n\
             If this is new output (a new example or scenario), generate it with\n\
             \x20   {BLESS_ENV}=1 cargo test -p aluminium-testkit\n\
             then review the file. Snapshots belong to WS-7: outside WS-7, list the\n\
             file under Cross-workstream requests (docs/TESTING.md, snapshot ownership).",
            path.display()
        )
    })?;
    let expected = normalise(&expected);
    if expected == actual {
        return Ok(());
    }
    let difference = if name.ends_with(".layout.txt") {
        match crate::visual::layout_diff(&expected, &actual) {
            Some(lines) => lines,
            None => return Ok(()),
        }
    } else {
        first_difference(&expected, &actual)
    };
    Err(format!(
        "{} differs from the actual output; if the change is intended, re-run with \
         {BLESS_ENV}=1 and review the diff\n{difference}",
        path.display(),
    ))
}

fn normalise(text: &str) -> String {
    let mut out = text.replace("\r\n", "\n");
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// The first differing line with a few lines of context on each side.
fn first_difference(expected: &str, actual: &str) -> String {
    let e: Vec<&str> = expected.lines().collect();
    let a: Vec<&str> = actual.lines().collect();
    let at = e
        .iter()
        .zip(&a)
        .position(|(x, y)| x != y)
        .unwrap_or(e.len().min(a.len()));
    let from = at.saturating_sub(3);
    let mut out = format!(
        "first difference at line {} (expected {} lines, actual {}):\n",
        at + 1,
        e.len(),
        a.len()
    );
    for (label, lines) in [("expected", &e), ("actual", &a)] {
        out.push_str(&format!("--- {label}\n"));
        for (i, line) in lines.iter().enumerate().skip(from).take(at - from + 4) {
            let marker = if i == at { '>' } else { ' ' };
            out.push_str(&format!("{marker}{:5} {line}\n", i + 1));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difference_points_at_the_first_changed_line() {
        let report = first_difference("a\nb\nc\n", "a\nx\nc\n");
        assert!(report.contains("first difference at line 2"), "{report}");
        assert!(
            report.contains(">    2 b") && report.contains(">    2 x"),
            "{report}"
        );
    }

    #[test]
    fn crlf_and_missing_final_newline_compare_equal() {
        assert_eq!(normalise("a\r\nb"), normalise("a\nb\n"));
    }
}
