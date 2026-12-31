//! The keys of a shortcut as a client writes them: `primary+shift+k`,
//! `ctrl+F5`, `alt+arrow-left`. The one grammar for every text a client
//! gives; a binding that checks a text itself does it by these tables, which
//! it gets with the schema.

use crate::protocol::{Key, Modifiers, Shortcut};

/// The names of the modifiers, in small letters.
pub const MODIFIERS: &[(&str, Modifiers)] = &[
    ("primary", Modifiers::PRIMARY),
    ("shift", Modifiers::SHIFT),
    ("control", Modifiers::CONTROL),
    ("ctrl", Modifiers::CONTROL),
    ("alt", Modifiers::ALT),
    ("option", Modifiers::ALT),
    ("meta", Modifiers::META),
    ("command", Modifiers::META),
    ("cmd", Modifiers::META),
];

/// The names of the keys that are no character, in small letters and without
/// the hyphens they may have (`arrow-left`), and `plus`, which the grammar
/// needs for itself.
pub const KEYS: &[(&str, Key)] = &[
    ("plus", Key::Character('+')),
    ("enter", Key::Enter),
    ("tab", Key::Tab),
    ("space", Key::Space),
    ("escape", Key::Escape),
    ("backspace", Key::Backspace),
    ("delete", Key::Delete),
    ("arrowleft", Key::ArrowLeft),
    ("arrowright", Key::ArrowRight),
    ("arrowup", Key::ArrowUp),
    ("arrowdown", Key::ArrowDown),
    ("home", Key::Home),
    ("end", Key::End),
    ("pageup", Key::PageUp),
    ("pagedown", Key::PageDown),
    ("insert", Key::Insert),
];

/// The function keys are `F1` to this one.
pub const FUNCTION_KEYS: u8 = 24;

/// The shortcut `text` names: modifiers and one key joined with `+`. A key is
/// a character, a function key or one of [`KEYS`], in letters of either size,
/// with hyphens or without; a second `+` (`primary++`) is the plus key. `None`
/// for anything else.
///
/// Spaces, tabs and line ends around a part do not count, and are the space
/// key where a key should be. No other white space is one, nor a control
/// character. A character is in its small form, if that is one character too.
pub fn shortcut(text: &str) -> Option<Shortcut> {
    let mut parts: Vec<&str> = text.split('+').collect();
    let last = parts.pop()?;
    let mut name = trim(last);
    if name.is_empty() {
        if parts.last().is_some_and(|p| trim(p).is_empty()) {
            parts.pop();
            name = "plus";
        } else if !last.is_empty() {
            name = "space";
        }
    }
    let mut modifiers = Modifiers::NONE;
    for part in parts {
        let part = trim(part).to_ascii_lowercase();
        modifiers |= MODIFIERS.iter().find(|(n, _)| *n == part)?.1;
    }
    Some(Shortcut::new(key(name)?, modifiers))
}

fn trim(part: &str) -> &str {
    part.trim_matches([' ', '\t', '\r', '\n'])
}

fn key(name: &str) -> Option<Key> {
    let mut chars = name.chars();
    if let (Some(c), "") = (chars.next(), chars.as_str()) {
        let none = c.is_whitespace() || c.is_control() || c == '\u{feff}';
        let mut small = c.to_lowercase();
        let small = match (small.next(), small.next()) {
            (Some(small), None) => small,
            _ => c,
        };
        return (!none).then_some(Key::Character(small));
    }
    let lower = name.to_lowercase();
    let mut chars = lower.chars();
    match (chars.next(), chars.as_str()) {
        (Some('f'), n) if n.bytes().all(|b| b.is_ascii_digit()) => {
            let n = n.parse().ok()?;
            (1..=FUNCTION_KEYS).contains(&n).then_some(Key::F(n))
        }
        _ => {
            let bare = lower.replace('-', "");
            KEYS.iter().find(|(n, _)| *n == bare).map(|(_, key)| *key)
        }
    }
}

/// How many wrong texts are remembered, so that each is said once.
const SAID_AT_MOST: usize = 64;

thread_local! {
    static SAID: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::default();
}

/// [`shortcut`] of a text a client gave as `what`. One that names no key is
/// said once, and is none; after [`SAID_AT_MOST`] of them it may be said again.
pub(crate) fn shortcut_given(text: &str, what: &str) -> Option<Shortcut> {
    let shortcut = shortcut(text);
    if shortcut.is_none() {
        let line = format!(
            "aluminium: {what} {text:?} names no key: write it as \"primary+shift+k\", \
             \"ctrl+F5\" or \"alt+ArrowLeft\""
        );
        let new = SAID.with_borrow_mut(|said| {
            if said.len() >= SAID_AT_MOST && !said.contains(&line) {
                said.clear();
            }
            said.insert(line.clone())
        });
        if new {
            eprintln!("{line}");
            #[cfg(test)]
            LINES.with_borrow_mut(|lines| lines.push(line));
        }
    }
    shortcut
}

#[cfg(test)]
thread_local! {
    /// What [`shortcut_given`] said.
    pub(crate) static LINES: std::cell::RefCell<Vec<String>> = std::cell::RefCell::default();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_is_modifiers_and_one_key() {
        let is = |text, key, modifiers| {
            assert_eq!(
                shortcut(text),
                Some(Shortcut::new(key, modifiers)),
                "{text}"
            )
        };
        is("primary+K", Key::Character('k'), Modifiers::PRIMARY);
        is(
            "ctrl+shift+F5",
            Key::F(5),
            Modifiers::CONTROL | Modifiers::SHIFT,
        );
        is("f", Key::Character('f'), Modifiers::NONE);
        is("alt+Plus", Key::Character('+'), Modifiers::ALT);
        is("primary++", Key::Character('+'), Modifiers::PRIMARY);
        is("+", Key::Character('+'), Modifiers::NONE);
        is("primary+-", Key::Character('-'), Modifiers::PRIMARY);
        is("ctrl+ ", Key::Space, Modifiers::CONTROL);
        is("meta+ArrowLeft", Key::ArrowLeft, Modifiers::META);
        is("Meta + arrow-left", Key::ArrowLeft, Modifiers::META);
        is("page-up", Key::PageUp, Modifiers::NONE);
        is(
            "\tprimary\r\n+ s\n",
            Key::Character('s'),
            Modifiers::PRIMARY,
        );
        is("primary+\t", Key::Space, Modifiers::PRIMARY);
        is("primary+É", Key::Character('é'), Modifiers::PRIMARY);
        // Its small form is two characters.
        is("primary+İ", Key::Character('İ'), Modifiers::PRIMARY);
        for none in [
            "",
            "ctrl+",
            "+k",
            "hyper+k",
            "F0",
            "ctrl+F25",
            "ctrl+nope",
            "f-5",
            "primary+\u{feff}s",
            "primary+\u{feff}",
            "\u{a0}primary+s",
            "primary+\u{a0}",
            "primary+\u{85}",
            "primary+\u{b}",
        ] {
            assert_eq!(shortcut(none), None, "{none:?}");
        }
    }

    /// Every key there is has a name here, so that a client can write it.
    #[test]
    fn every_key_has_a_name() {
        for (name, key) in KEYS {
            let named = match key {
                Key::Character(_) => "plus".to_string(),
                Key::Enter
                | Key::Tab
                | Key::Space
                | Key::Escape
                | Key::Backspace
                | Key::Delete
                | Key::ArrowLeft
                | Key::ArrowRight
                | Key::ArrowUp
                | Key::ArrowDown
                | Key::Home
                | Key::End
                | Key::PageUp
                | Key::PageDown
                // A new one goes into `KEYS` too.
                | Key::Insert => format!("{key:?}").to_lowercase(),
                Key::F(_) => unreachable!("by its number"),
            };
            assert_eq!(*name, named);
        }
        assert_eq!(KEYS.len(), 16);
    }

    #[test]
    fn a_text_that_names_no_key_is_said_once() {
        LINES.take();
        for _ in 0..2 {
            assert_eq!(shortcut_given("ctrl+nope", "a Button's shortcut"), None);
        }
        assert!(shortcut_given("ctrl+k", "a Button's shortcut").is_some());
        let said = LINES.take();
        assert_eq!(said.len(), 1, "{said:?}");
        for part in [
            "a Button's shortcut",
            "\"ctrl+nope\"",
            "\"primary+shift+k\"",
        ] {
            assert!(said[0].contains(part), "{}", said[0]);
        }
        for n in 0..SAID_AT_MOST * 3 {
            shortcut_given(&format!("ctrl+nope{n}"), "a Button's shortcut");
        }
        assert_eq!(LINES.take().len(), SAID_AT_MOST * 3);
        assert!(SAID.with_borrow(|said| said.len()) <= SAID_AT_MOST);
    }
}
