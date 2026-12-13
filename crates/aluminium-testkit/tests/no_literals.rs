//! `no_literals` (`DESIGN_SYSTEM.md` §9.1; design review §4.0 rule 11):
//! the rebuilt examples take spacing, sizes, fonts and colours from tokens
//! and metrics. A numeric literal given to a layout or styling call, a
//! `font_size` call, an `Rgba` or `Color` built in code, or an `f32`
//! constant (which exists to be such a number) needs a comment saying why
//! no token fits:
//!
//! * a `//` comment at the end of the line that has the literal or the
//!   call, or on its own on the line directly above either of them;
//! * for a constant, its `///` doc comment.
//!
//! Domain numbers (a calculator's 100, a colour channel's 255, a board's
//! nine cells) are not styling, so a literal outside the calls below is
//! not checked.
//!
//! Supplied by WS-11 Phase B; [`LINTED`] is the list of examples it
//! covers, for CI (WS-7 Phase D) to wire. Add an example here when it is
//! rebuilt on the design system.

use std::path::{Path, PathBuf};

/// The examples the lint covers: the seven small examples of
/// `DESIGN_SYSTEM.md` §8.1. The gallery and `theme-rs` join when WS-11
/// Phase C rebuilds them.
pub const LINTED: [&str; 7] = [
    "calc-rs",
    "colors-rs",
    "counter-rs",
    "crud-rs",
    "temperature-rs",
    "tictactoe-rs",
    "todo-rs",
];

/// Calls whose numeric arguments are layout or styling: spacing, sizes,
/// radii, borders, insets, opacity and font size.
const STYLING_CALLS: &[&str] = &[
    "gap",
    "spacing",
    "row_spacing",
    "column_spacing",
    "padding",
    "margin",
    "width",
    "height",
    "min_width",
    "min_height",
    "max_width",
    "max_height",
    "size",
    "min_size",
    "corner_radius",
    "border_width",
    "font_size",
    "opacity",
    "flex_basis",
    "limits",
    "collapse_below",
    "symmetric",
    "uniform",
    "all",
    "Points",
    "Px",
    "Fixed",
    "fixed",
    "Shadow",
];

/// Names that are a literal colour or font size wherever they appear.
const ALWAYS: &[&str] = &["Rgba::", "Color::rgb", "Color::hex", "font_size"];

/// A source file's lines, lexed.
#[derive(Debug)]
struct Lexed {
    /// The code with comments removed and strings and characters blanked,
    /// one entry per source line.
    code: Vec<String>,
    /// Whether each line has a `//` comment (not a doc comment) after
    /// code, and whether it is nothing but such a comment.
    trailing_comment: Vec<bool>,
    own_line_comment: Vec<bool>,
    doc_comment: Vec<bool>,
}

/// Strip comments and blank string and character literals, keeping the
/// line structure.
fn lex(source: &str) -> Lexed {
    let mut code = Vec::new();
    let mut trailing_comment = Vec::new();
    let mut own_line_comment = Vec::new();
    let mut doc_comment = Vec::new();
    let mut in_block = 0usize;
    for line in source.lines() {
        let mut out = String::new();
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        let mut comment = false;
        while i < chars.len() {
            let c = chars[i];
            let next = chars.get(i + 1).copied();
            if in_block > 0 {
                if c == '*' && next == Some('/') {
                    in_block -= 1;
                    i += 2;
                } else if c == '/' && next == Some('*') {
                    in_block += 1;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            match c {
                '/' if next == Some('/') => {
                    comment = true;
                    break;
                }
                '/' if next == Some('*') => {
                    in_block += 1;
                    i += 2;
                }
                '"' => {
                    out.push('"');
                    i += 1;
                    while i < chars.len() && chars[i] != '"' {
                        if chars[i] == '\\' {
                            i += 1;
                        }
                        out.push(' ');
                        i += 1;
                    }
                    out.push('"');
                    i += 1;
                }
                // A character literal (`'x'`, `'\n'`, `'\''`), not a
                // lifetime.
                '\'' if next == Some('\\') => {
                    match (i + 3..chars.len()).find(|&k| chars[k] == '\'') {
                        Some(close) => {
                            out.push_str("' '");
                            i = close + 1;
                        }
                        None => {
                            out.push(c);
                            i += 1;
                        }
                    }
                }
                '\'' if chars.get(i + 2) == Some(&'\'') => {
                    out.push_str("' '");
                    i += 3;
                }
                _ => {
                    out.push(c);
                    i += 1;
                }
            }
        }
        let trimmed = line.trim_start();
        let doc = trimmed.starts_with("///") || trimmed.starts_with("//!");
        let blank_code = out.trim().is_empty();
        doc_comment.push(doc);
        own_line_comment.push(comment && blank_code && !doc);
        trailing_comment.push(comment && !blank_code);
        code.push(out);
    }
    Lexed {
        code,
        trailing_comment,
        own_line_comment,
        doc_comment,
    }
}

/// A numeric literal other than 0 and 1 (identities: no gap, a factor of
/// one) found at `col` of a line.
fn literals(code: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = code.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let starts = c.is_ascii_digit()
            && (i == 0
                || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_' || chars[i - 1] == '.'));
        if !starts {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '_' || chars[j] == '.') {
            if chars[j] == '.' && !chars.get(j + 1).is_some_and(char::is_ascii_digit) {
                break;
            }
            j += 1;
        }
        let text: String = chars[i..j].iter().filter(|c| **c != '_').collect();
        let value: f64 = text.parse().unwrap_or(f64::NAN);
        if value != 0.0 && value != 1.0 {
            found.push((i, text));
        }
        while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
            j += 1;
        }
        i = j;
    }
    found
}

/// The identifier that ends just before byte `end` of `s`, if any.
fn ident_before(s: &[char], end: usize) -> String {
    let mut start = end;
    while start > 0 && (s[start - 1].is_alphanumeric() || s[start - 1] == '_') {
        start -= 1;
    }
    s[start..end].iter().collect()
}

/// Every unexplained literal in `source`, as `line: what in `code``.
fn unexplained(source: &str) -> Vec<String> {
    let lexed = lex(source);
    let n = lexed.code.len();
    // Whether line `l` is explained: a trailing comment on it, or a
    // comment on its own on the line above.
    let explained =
        |l: usize| lexed.trailing_comment[l] || (l > 0 && lexed.own_line_comment[l - 1]);
    // The open calls, as (name, line), across lines.
    let mut stack: Vec<(String, usize)> = Vec::new();
    let mut failures = Vec::new();
    for l in 0..n {
        let line: Vec<char> = lexed.code[l].chars().collect();
        let text = &lexed.code[l];
        let mut offenders: Vec<(String, Option<usize>)> = Vec::new();
        // Literals inside a styling call (the innermost named call).
        let lits = literals(text);
        let mut li = 0;
        for (col, &c) in line.iter().enumerate() {
            while li < lits.len() && lits[li].0 == col {
                let call = stack.iter().rev().find(|(name, _)| !name.is_empty());
                if let Some((name, at)) = call {
                    if STYLING_CALLS.contains(&name.as_str()) {
                        offenders.push((format!("{} in {name}(..)", lits[li].1), Some(*at)));
                    }
                }
                li += 1;
            }
            match c {
                '(' => stack.push((ident_before(&line, col), l)),
                ')' => {
                    stack.pop();
                }
                _ => {}
            }
        }
        // An `f32` constant or a literal colour or font size.
        let trimmed = text.trim_start();
        let constant = (trimmed.starts_with("const ") || trimmed.contains(" const "))
            && trimmed.contains(": f32")
            && !literals(text).is_empty();
        if constant {
            offenders.push(("f32 constant".to_string(), None));
        }
        for name in ALWAYS {
            if text.contains(name) {
                offenders.push((name.trim_end_matches(':').to_string(), None));
            }
        }
        if offenders.is_empty() {
            continue;
        }
        let doc_above = l > 0 && lexed.doc_comment[l - 1];
        for (what, call_line) in offenders {
            let ok = explained(l)
                || call_line.is_some_and(explained)
                || (what == "f32 constant" && doc_above);
            if !ok {
                failures.push(format!(
                    "{}: {what} in `{}`",
                    l + 1,
                    source.lines().nth(l).unwrap_or("").trim()
                ));
            }
        }
    }
    failures
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn examples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

#[test]
fn the_rebuilt_examples_have_no_unexplained_literals() {
    let mut failures = Vec::new();
    for example in LINTED {
        let mut files = Vec::new();
        rust_files(&examples_dir().join(example).join("src"), &mut files);
        assert!(!files.is_empty(), "{example} has no sources");
        files.sort();
        for file in files {
            let source = std::fs::read_to_string(&file).unwrap();
            let name = file
                .strip_prefix(examples_dir())
                .unwrap_or(&file)
                .display()
                .to_string();
            failures.extend(
                unexplained(&source)
                    .into_iter()
                    .map(|f| format!("{name}:{f}")),
            );
        }
    }
    assert!(
        failures.is_empty(),
        "unexplained literals (say why no token fits in a comment):\n{}",
        failures.join("\n")
    );
}

#[test]
fn every_linted_example_exists() {
    for example in LINTED {
        assert!(
            examples_dir().join(example).join("src/main.rs").is_file(),
            "{example} is listed but missing"
        );
    }
}

#[test]
fn a_literal_in_a_styling_call_needs_a_comment() {
    assert_eq!(unexplained("x.gap(7.0)\n").len(), 1);
    assert_eq!(
        unexplained("Column::new()\n    .padding(Insets::all(12.0))\n").len(),
        1
    );
    assert!(unexplained("x.gap(7.0) // why\n").is_empty());
    assert!(unexplained("// Why seven.\nx.gap(7.0)\n").is_empty());
    // A comment above the call explains its arguments on later lines.
    assert!(unexplained("// Why.\nx.size(\n    320.0,\n    220.0,\n)\n").is_empty());
    assert_eq!(unexplained("x.size(\n    320.0,\n    220.0,\n)\n").len(), 2);
    // A comment about another call in the chain does not count.
    assert_eq!(
        unexplained("Column::new()\n    // Fills.\n    .grow()\n    .gap(7.0)\n").len(),
        1
    );
    // A doc comment documents an item; it does not explain a literal.
    assert_eq!(unexplained("/// docs\nx.gap(7.0)\n").len(), 1);
}

#[test]
fn domain_numbers_and_identities_are_not_styling() {
    assert!(unexplained("let f = c * 9.0 / 5.0 + 32.0;\n").is_empty());
    assert!(unexplained("x.gap(0.0).width(1.0)\n").is_empty());
    assert!(unexplained("const MAX: usize = 14;\n").is_empty());
    assert!(unexplained("Text::new(\"12 px\").width(w)\n").is_empty());
    assert!(unexplained("Shortcut::primary('9')\n").is_empty());
    // A literal inside a non-styling call nested in a styling one is the
    // inner call's argument.
    assert!(unexplained("x.width(cells(3))\n").is_empty());
}

#[test]
fn constants_colours_and_font_sizes_need_a_reason() {
    assert_eq!(unexplained("const CELL: f32 = 72.0;\n").len(), 1);
    assert!(unexplained("/// Why 72.\nconst CELL: f32 = 72.0;\n").is_empty());
    assert_eq!(unexplained("let c = Rgba::rgb(r, g, b);\n").len(), 1);
    assert!(unexplained("// The mix itself.\nlet c = Rgba::rgb(r, g, b);\n").is_empty());
    assert_eq!(unexplained("t.font_size(size)\n").len(), 1);
    // Mentions in strings and comments are not code.
    assert!(unexplained("let s = \"Rgba::rgb\";\n").is_empty());
    assert!(unexplained("// Rgba::rgb(1, 2, 3)\nlet s = 2;\n").is_empty());
}
