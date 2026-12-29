//! Rule 11 (design review §4.0): no numeric or colour literal in
//! `components/content/**` or `components/shell/**` without a comment saying why no token fits.

/// The component sources (tests are exempt).
const SOURCES: [(&str, &str); 8] = [
    ("columns.rs", include_str!("../columns.rs")),
    ("feedback.rs", include_str!("../feedback.rs")),
    ("form.rs", include_str!("../form.rs")),
    ("group.rs", include_str!("../group.rs")),
    ("list.rs", include_str!("../list.rs")),
    ("slot.rs", include_str!("../slot.rs")),
    ("style.rs", include_str!("../style.rs")),
    ("table.rs", include_str!("../table.rs")),
];

/// The shell component sources (`components/shell/**`, tests exempt).
const SHELL_SOURCES: [(&str, &str); 10] = [
    ("shell/mod.rs", include_str!("../../shell/mod.rs")),
    ("shell/app.rs", include_str!("../../shell/app.rs")),
    ("shell/command.rs", include_str!("../../shell/command.rs")),
    ("shell/dialog.rs", include_str!("../../shell/dialog.rs")),
    (
        "shell/navigation.rs",
        include_str!("../../shell/navigation.rs"),
    ),
    (
        "shell/reachability.rs",
        include_str!("../../shell/reachability.rs"),
    ),
    ("shell/settings.rs", include_str!("../../shell/settings.rs")),
    ("shell/status.rs", include_str!("../../shell/status.rs")),
    ("shell/toast.rs", include_str!("../../shell/toast.rs")),
    ("shell/toolbar.rs", include_str!("../../shell/toolbar.rs")),
];

/// `line` with string and character literals blanked, and whether it ends
/// in a `//` comment (which is cut off).
fn code_of(line: &str) -> (String, bool) {
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            match c {
                '\\' => {
                    chars.next();
                }
                '"' => {
                    in_string = false;
                    out.push('"');
                }
                _ => out.push(' '),
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push('"');
            }
            '/' if chars.peek() == Some(&'/') => return (out, true),
            _ => out.push(c),
        }
    }
    (out, false)
}

/// Numeric literals in `code` other than 0 and 1 (identities: no gap, a
/// factor of one, the next index).
fn literals(code: &str) -> Vec<String> {
    let bytes: Vec<char> = code.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        // Not part of an identifier, nor a tuple field (`pair.2`).
        let starts = c.is_ascii_digit()
            && (i == 0
                || !(bytes[i - 1].is_alphanumeric() || bytes[i - 1] == '_' || bytes[i - 1] == '.'));
        if !starts {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == '_' || bytes[j] == '.') {
            // A method call on a literal (`1.max(..)`) ends the number.
            if bytes[j] == '.' && !bytes.get(j + 1).is_some_and(char::is_ascii_digit) {
                break;
            }
            j += 1;
        }
        let text: String = bytes[i..j].iter().filter(|c| **c != '_').collect();
        let value: f64 = text.parse().unwrap_or(f64::NAN);
        if value != 0.0 && value != 1.0 {
            found.push(text);
        }
        // Skip a type suffix (`2u32`, `1.5f32`).
        while j < bytes.len() && bytes[j].is_alphanumeric() {
            j += 1;
        }
        i = j;
    }
    found
}

/// Whether `line` is a plain `//` comment (a doc comment documents an
/// item; it does not explain a literal).
fn is_explanation(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("//") && !line.starts_with("///")
}

/// The unexplained literals in `source`, as `line: literals`.
fn unexplained(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut failures = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") || trimmed.starts_with("#[") {
            continue;
        }
        let (code, commented) = code_of(line);
        let mut offenders = literals(&code);
        if code.contains("Rgba::") {
            offenders.push("Rgba".to_string());
        }
        if offenders.is_empty() || commented {
            continue;
        }
        // A comment on the line itself, or directly above it, explains it:
        // a comment elsewhere in the same statement is about another part.
        // A named constant's doc comment explains its value.
        let constant = trimmed.starts_with("const ") || trimmed.contains(" const ");
        let explained = n > 0
            && (is_explanation(lines[n - 1])
                || constant && lines[n - 1].trim_start().starts_with("///"));
        if !explained {
            failures.push(format!("{}: {offenders:?} in `{}`", n + 1, line.trim()));
        }
    }
    failures
}

#[test]
fn no_unexplained_literals_in_content_components() {
    let failures: Vec<String> = SOURCES
        .iter()
        .chain(SHELL_SOURCES.iter())
        .flat_map(|(file, source)| {
            unexplained(source)
                .into_iter()
                .map(move |f| format!("{file}:{f}"))
        })
        .collect();
    assert!(
        failures.is_empty(),
        "unexplained literals:\n{}",
        failures.join("\n")
    );
}

/// A comment about another call in the same builder chain does not
/// explain a literal (the review's mutation: an unexplained `.gap(7.0)`
/// under a comment about `.min_height(0.0)`).
#[test]
fn a_comment_on_another_call_does_not_explain_a_literal() {
    let chained =
        "Column::new()\n    // Fills the space it is given.\n    .grow()\n    .gap(7.0)\n";
    assert_eq!(unexplained(chained).len(), 1);
    let explained = "Column::new()\n    .grow()\n    // Seven: why.\n    .gap(7.0)\n";
    assert!(unexplained(explained).is_empty());
    assert!(unexplained("x.gap(7.0) // why\n").is_empty());
    assert_eq!(unexplained("/// docs\nx.gap(7.0)\n").len(), 1);
    assert!(unexplained("/// Why seven.\npub(crate) const GAP: f32 = 7.0;\n").is_empty());
}

#[test]
fn the_literal_scan_finds_literals() {
    assert_eq!(literals("x.gap(8.0).width(12)"), vec!["8.0", "12"]);
    assert!(literals("Length::Points(0.0) * 1.0 + 1").is_empty());
    assert!(literals("f32::MAX; v2; u8; pair.2").is_empty());
    assert_eq!(
        code_of(r#"Text::new("12 px") // why"#),
        ("Text::new(\"     \") ".to_string(), true)
    );
}
