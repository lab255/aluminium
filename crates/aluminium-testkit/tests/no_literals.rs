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
//! Supplied by WS-11 Phase B. It covers every Rust example by discovery
//! (`examples/*-rs` and `examples/showcase-*`), so a new app is linted
//! from its first commit; [`PENDING`] lists the ones awaiting a rebuild.

use std::path::{Path, PathBuf};

/// Examples discovered but not yet held to the lint, each with the phase
/// that rebuilds it on the design system. Each must still fail the lint:
/// once it passes, remove it here.
pub const PENDING: [(&str, &str); 2] = [
    ("gallery-rs", "WS-11 Phase C1 rebuilds the gallery"),
    ("theme-rs", "WS-11 Phase C4 rebuilds the kit playground"),
];

/// The seven small examples of `DESIGN_SYSTEM.md` §8.1, rebuilt by WS-11
/// Phase B: discovery must find them, and none may be pending.
const REBUILT: [&str; 7] = [
    "calc-rs",
    "colors-rs",
    "counter-rs",
    "crud-rs",
    "temperature-rs",
    "tictactoe-rs",
    "todo-rs",
];

/// Every Rust example crate: a directory of `examples/` named `*-rs` or
/// `showcase-*` with a `Cargo.toml`, sorted.
pub fn discovered() -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(examples_dir())
        .expect("examples/")
        .flatten()
        .filter(|e| e.path().join("Cargo.toml").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name.ends_with("-rs") || name.starts_with("showcase-"))
        .collect();
    found.sort();
    found
}

fn is_pending(example: &str) -> bool {
    PENDING.iter().any(|(name, _)| *name == example)
}

/// Unexplained literals in `example`'s sources, as `path:line: …`.
fn example_failures(example: &str) -> Vec<String> {
    let mut files = Vec::new();
    rust_files(&examples_dir().join(example).join("src"), &mut files);
    assert!(!files.is_empty(), "{example} has no sources");
    files.sort();
    let mut failures = Vec::new();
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
    failures
}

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

/// Stems that make any call a styling call when its name contains one,
/// so variants (`width_percent`, `max_inset`, `corner_radius_top`) are
/// covered without listing each.
const STYLING_STEMS: &[&str] = &[
    "width", "height", "size", "spacing", "gap", "padding", "margin", "radius", "opacity",
    "percent", "inset", "offset", "basis",
];

/// Whether a call named `name` takes layout or styling numbers.
fn is_styling_call(name: &str) -> bool {
    STYLING_CALLS.contains(&name) || {
        let lower = name.to_ascii_lowercase();
        STYLING_STEMS.iter().any(|stem| lower.contains(stem))
    }
}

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
        // `0x`, `0o` and `0b` literals: their digits, in their radix.
        let radix = match (c, chars.get(i + 1)) {
            ('0', Some('x' | 'X')) => 16,
            ('0', Some('o' | 'O')) => 8,
            ('0', Some('b' | 'B')) => 2,
            _ => 10,
        };
        let value = if radix != 10 {
            j += 2;
            while j < chars.len() && (chars[j].is_ascii_hexdigit() || chars[j] == '_') {
                j += 1;
            }
            let digits: String = chars[i + 2..j].iter().filter(|c| **c != '_').collect();
            u64::from_str_radix(&digits, radix).map_or(f64::NAN, |v| v as f64)
        } else {
            while j < chars.len()
                && (chars[j].is_ascii_digit() || chars[j] == '_' || chars[j] == '.')
            {
                if chars[j] == '.' && !chars.get(j + 1).is_some_and(char::is_ascii_digit) {
                    break;
                }
                j += 1;
            }
            // An exponent: `1e2`, `2.5E-3`.
            if matches!(chars.get(j), Some('e' | 'E')) {
                let sign = usize::from(matches!(chars.get(j + 1), Some('+' | '-')));
                if chars.get(j + 1 + sign).is_some_and(char::is_ascii_digit) {
                    j += 1 + sign;
                    while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '_') {
                        j += 1;
                    }
                }
            }
            let text: String = chars[i..j].iter().filter(|c| **c != '_').collect();
            text.parse().unwrap_or(f64::NAN)
        };
        let text: String = chars[i..j].iter().collect();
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
                    if is_styling_call(name) {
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
fn the_examples_have_no_unexplained_literals() {
    let failures: Vec<String> = discovered()
        .iter()
        .filter(|e| !is_pending(e))
        .flat_map(|e| example_failures(e))
        .collect();
    assert!(
        failures.is_empty(),
        "unexplained literals (say why no token fits in a comment):\n{}",
        failures.join("\n")
    );
}

#[test]
fn discovery_finds_the_rebuilt_examples_and_none_is_pending() {
    let found = discovered();
    for example in REBUILT {
        assert!(
            found.iter().any(|f| f == example),
            "{example} not discovered"
        );
        assert!(
            !is_pending(example),
            "{example} is rebuilt; it cannot be pending"
        );
    }
}

#[test]
fn every_pending_example_exists_and_still_fails() {
    let found = discovered();
    for (example, why) in PENDING {
        assert!(
            found.iter().any(|f| f == example),
            "{example} is pending ({why}) but was not discovered"
        );
        assert!(
            !example_failures(example).is_empty(),
            "{example} passes the lint now: remove it from PENDING"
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
fn exponents_radix_literals_and_styling_variants_are_caught() {
    for line in [
        "    .width(1e2)",
        "    .width(2.5E+1)",
        "    .padding(0x10)",
        "    .width_percent(77.0)",
        "    .height_percent(50.0)",
        "    .max_inset(3.0)",
    ] {
        assert_eq!(unexplained(line).len(), 1, "{line} is not flagged");
    }
    // Zero and one stay exempt however they are written.
    for line in ["    .width(1e0)", "    .padding(0x0)", "    .opacity(1.0)"] {
        assert!(unexplained(line).is_empty(), "{line} is flagged");
    }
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
