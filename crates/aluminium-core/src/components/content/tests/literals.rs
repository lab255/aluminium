//! Rule 11 (design review §4.0): no numeric or colour literal in
//! `components/content/**` without a comment saying why no token fits.

/// The component sources (tests are exempt).
const SOURCES: [(&str, &str); 6] = [
    ("feedback.rs", include_str!("../feedback.rs")),
    ("form.rs", include_str!("../form.rs")),
    ("group.rs", include_str!("../group.rs")),
    ("list.rs", include_str!("../list.rs")),
    ("slot.rs", include_str!("../slot.rs")),
    ("style.rs", include_str!("../style.rs")),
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

#[test]
fn no_unexplained_literals_in_content_components() {
    let mut failures = Vec::new();
    for (file, source) in SOURCES {
        let lines: Vec<&str> = source.lines().collect();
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
            // A comment block directly above the statement explains it.
            let explained = lines[..n]
                .iter()
                .rev()
                .take_while(|l| {
                    let l = l.trim_start();
                    !l.ends_with(';') && !l.ends_with('{') && !l.ends_with('}')
                        || l.starts_with("//")
                })
                .any(|l| l.trim_start().starts_with("//") && !l.trim_start().starts_with("///"))
                || lines[..n]
                    .last()
                    .is_some_and(|l| l.trim_start().starts_with("//"));
            if !explained {
                failures.push(format!(
                    "{file}:{}: {offenders:?} in `{}`",
                    n + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "unexplained literals:\n{}",
        failures.join("\n")
    );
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
