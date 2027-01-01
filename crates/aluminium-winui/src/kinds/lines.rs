//! The ends of lines. The app's are `\n`, those in a field of XAML's `\r`, and
//! what comes from elsewhere may have both, or U+2029: each of them is one line's
//! end, and one unit of the text on either side, so a caret counts the same.
//! U+2028, a new line in the same paragraph, is U+000B in the field.

use std::borrow::Cow;

/// `text` as the app has it. XAML makes its own of what it is given.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn of_app(text: &str) -> Cow<'_, str> {
    match text.contains(['\r', '\u{b}', '\u{2029}']) {
        true => text
            .replace("\r\n", "\n")
            .replace(['\r', '\u{2029}'], "\n")
            .replace('\u{b}', "\u{2028}")
            .into(),
        false => text.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::of_app;

    #[test]
    fn each_end_of_a_line_is_one() {
        for (from, app) in [
            ("", ""),
            ("a\nb", "a\nb"),
            ("a\rb\r", "a\nb\n"),
            ("a\r\nb\r\n\r\n", "a\nb\n\n"),
            ("\r\r\n\n", "\n\n\n"),
            ("a\u{2028}b\u{2029}", "a\u{2028}b\n"),
            ("a\u{b}b", "a\u{2028}b"),
        ] {
            assert_eq!(of_app(from), app, "{from:?}");
            assert_eq!(of_app(app), app, "{from:?}");
        }
    }
}
