//! A text without its middle, where it is too long: the name of a file keeps
//! its start and its ending.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

const ELLIPSIS: char = '…';

/// The longest part of `text` that `fits`, with an ellipsis for what is left
/// out of its middle. None: all of it fits. Only an ellipsis when nothing else
/// does. What one sees as one character stays whole. With it comes the length
/// of its start, in units of UTF-16.
pub fn cut<E>(
    text: &str,
    mut fits: impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<(String, usize)>, E> {
    if fits(text)? {
        return Ok(None);
    }
    let marks: Vec<&str> = text.graphemes(true).collect();
    let with = |count: usize| {
        let (start, end) = (count.div_ceil(2), count / 2);
        // No space beside the ellipsis: it looks like a second word.
        let start = marks[..start].concat();
        let end = marks[marks.len() - end..].concat();
        let start = start.trim_end();
        let shown = format!("{start}{ELLIPSIS}{}", end.trim_start());
        (shown, start.encode_utf16().count())
    };
    // `least` fits, or is none at all; `most` does not.
    let (mut least, mut most) = (0, marks.len());
    while most - least > 1 {
        let count = (least + most) / 2;
        match fits(&with(count).0)? {
            true => least = count,
            false => most = count,
        }
    }
    Ok(Some(with(least)))
}

/// The part of `whole` that the characters `chosen` of `shown` stand for,
/// `shown` being what [`cut`] made of it and `kept` the length of its start.
/// Over the ellipsis, that is with all that was left out. Counted in units of
/// UTF-16, as XAML does.
pub fn behind(whole: &str, shown: &str, kept: usize, chosen: Range<usize>) -> String {
    let units: Vec<u16> = whole.encode_utf16().collect();
    let left_out = units.len() + 1 - shown.encode_utf16().count();
    // Before the ellipsis, or after it.
    let place = |at: usize| if at <= kept { at } else { at - 1 + left_out };
    let (start, end) = (place(chosen.start), place(chosen.end).min(units.len()));
    String::from_utf16_lossy(units.get(start..end).unwrap_or_default())
}

/// `text` without the units `from..to` of UTF-16, as far as it has them: XAML's
/// selection may be of a text that is newer. None: half a character is left.
pub fn without(text: &str, from: usize, to: usize) -> Option<String> {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    let from = from.min(units.len());
    units.drain(from..to.clamp(from, units.len()));
    String::from_utf16(&units).ok()
}

#[cfg(test)]
mod tests {
    use super::{behind, cut, without};
    use unicode_segmentation::UnicodeSegmentation;

    /// Every character is one wide.
    fn to(text: &str, width: usize) -> Option<String> {
        let cut = cut(text, |t| Ok::<_, ()>(t.graphemes(true).count() <= width));
        let (shown, kept) = cut.unwrap()?;
        let start: Vec<u16> = shown.encode_utf16().take(kept + 1).collect();
        assert!(String::from_utf16(&start).unwrap().ends_with('…'));
        Some(shown)
    }

    #[test]
    fn it_keeps_both_ends() {
        let text = "a-long-name.tar.gz";
        assert_eq!(to(text, 18), None);
        for (width, want) in [
            (17, "a-long-n…e.tar.gz"),
            (9, "a-lo…r.gz"),
            (4, "a-…z"),
            (3, "a…z"),
            (2, "a…"),
            (1, "…"),
            (0, "…"),
        ] {
            let got = to(text, width).unwrap();
            assert_eq!(got, want, "{width}");
        }
        assert_eq!(to("", 0), None);
        assert_eq!(to("one two three", 7).unwrap(), "one…ree");
    }

    #[test]
    fn a_part_is_the_wholes() {
        // Four units before the ellipsis, the first of them a pair.
        let (whole, shown) = ("🙂ab-left-out-yz", "🙂ab…yz");
        for (chosen, want) in [
            (0..7, whole),
            (0..4, "🙂ab"),
            (2..3, "a"),
            (5..7, "yz"),
            (6..7, "z"),
            (4..5, "-left-out-"),
            (3..5, "b-left-out-"),
            (4..6, "-left-out-y"),
            (3..6, "b-left-out-y"),
            (4..4, ""),
        ] {
            assert_eq!(behind(whole, shown, 4, chosen.clone()), want, "{chosen:?}");
        }
    }

    #[test]
    fn a_character_of_several_stays_whole() {
        let text = "e\u{301}e\u{301}e\u{301}👩‍👩‍👧👩‍👩‍👧👩‍👩‍👧";
        assert_eq!(to(text, 3).unwrap(), "e\u{301}…👩‍👩‍👧");
    }

    #[test]
    fn a_selection_goes_as_far_as_the_text_does() {
        let is = |text, from, to, left: &str| {
            assert_eq!(without(text, from, to).as_deref(), Some(left));
        };
        is("abc", 1, 2, "ac");
        is("a😀c", 1, 3, "ac");
        // The caret of a letter that is not known yet.
        is("", 1, 1, "");
        is("ab", 1, 5, "a");
        is("ab", 3, 5, "ab");
        assert_eq!(without("😀", 0, 1), None);
    }
}
