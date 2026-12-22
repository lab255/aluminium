//! The drawn menu bar's strip of titles (`win32/drawn_menu_bar.rs`), as
//! plain data: which titles fit in its one row, which go into its "…" menu,
//! where each is, and which title a typed letter names. None of this
//! touches the `windows` crate, so it is unit tested on every host.
//!
//! The strip follows WinUI's `MenuBar`: one row of titles from the left.
//! It never wraps. Titles that do not fit go, from the end, into a "…"
//! menu at the end of the row, so at the narrowest only "…" is left; the
//! row never asks the window for more width.

// Off Windows only the unit tests use it.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

/// The strip's height in points (WinUI's `MenuBarHeight`).
pub(crate) const STRIP_HEIGHT: f32 = 40.0;
/// Space either side of a title's text, in points.
pub(crate) const TITLE_PADDING: f32 = 10.0;
/// Space between the strip's edge and its first title, and round each
/// title's highlight (above and below), in points.
pub(crate) const STRIP_INSET: f32 = 4.0;
/// The title of the menu that holds the titles that do not fit.
pub(crate) const MORE: &str = "…";

/// A place in the strip: a title of the bar (its index among the bar's
/// menus), or the "…" menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Slot {
    Title(usize),
    More,
}

/// A slot where the strip shows it: `x` and `w` in pixels from the strip's
/// left edge.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Placed {
    pub(crate) slot: Slot,
    pub(crate) x: i32,
    pub(crate) w: i32,
}

/// Lay out titles of widths `widths` (pixels, padding included) in a strip
/// `width` pixels wide, beginning `inset` pixels in, with a "…" of width
/// `more`. Every title shows when all fit; otherwise as many as fit before
/// "…", in order, and the rest are in "…" (none at the narrowest). With no
/// titles the strip is empty.
pub(crate) fn fit(widths: &[i32], more: i32, width: i32, inset: i32) -> Vec<Placed> {
    let room = width - inset;
    let all: i32 = widths.iter().sum();
    let kept = if all <= room {
        widths.len()
    } else {
        let mut used = 0;
        widths
            .iter()
            .take_while(|w| {
                used += **w;
                used + more <= room
            })
            .count()
    };
    let mut x = inset;
    let mut placed = Vec::with_capacity(kept + 1);
    for (i, w) in widths.iter().take(kept).enumerate() {
        placed.push(Placed {
            slot: Slot::Title(i),
            x,
            w: *w,
        });
        x += w;
    }
    if kept < widths.len() {
        placed.push(Placed {
            slot: Slot::More,
            x,
            w: more,
        });
    }
    placed
}

/// The titles in "…": those the layout `placed` of `count` titles left out.
pub(crate) fn in_more(placed: &[Placed], count: usize) -> std::ops::Range<usize> {
    let kept = placed
        .iter()
        .filter(|p| matches!(p.slot, Slot::Title(_)))
        .count();
    kept.min(count)..count
}

/// The slot `by` places from `from` among `placed`, round the ends.
pub(crate) fn neighbour(placed: &[Placed], from: Slot, by: isize) -> Option<Slot> {
    let n = placed.len() as isize;
    let at = placed.iter().position(|p| p.slot == from)? as isize;
    Some(placed[(at + by).rem_euclid(n) as usize].slot)
}

/// The slot at `x` pixels from the strip's left edge.
pub(crate) fn slot_at(placed: &[Placed], x: i32) -> Option<Slot> {
    placed
        .iter()
        .find(|p| x >= p.x && x < p.x + p.w)
        .map(|p| p.slot)
}

/// The title that typing `c` names: the first after `from` (round the end)
/// whose first letter is `c`, ignoring case, as a native bar's mnemonic
/// without an `&`; and whether it is the only one (then it opens at once,
/// else it is only highlighted, and the next press goes on to the next).
pub(crate) fn mnemonic(titles: &[String], from: Option<usize>, c: char) -> Option<(usize, bool)> {
    let first = |t: &String| {
        t.chars()
            .next()
            .map(|f| f.to_lowercase().eq(c.to_lowercase()))
    };
    let matches: Vec<usize> = (0..titles.len())
        .filter(|i| first(&titles[*i]) == Some(true))
        .collect();
    let next = match from {
        Some(from) => matches
            .iter()
            .copied()
            .find(|i| *i > from)
            .or(matches.first().copied()),
        None => matches.first().copied(),
    }?;
    Some((next, matches.len() == 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots(placed: &[Placed]) -> Vec<Slot> {
        placed.iter().map(|p| p.slot).collect()
    }

    #[test]
    fn every_title_shows_when_all_fit() {
        let placed = fit(&[40, 40, 50], 30, 134, 4);
        assert_eq!(
            slots(&placed),
            [Slot::Title(0), Slot::Title(1), Slot::Title(2)]
        );
        assert_eq!(placed[1].x, 44);
        assert_eq!(placed[2].x, 84);
    }

    #[test]
    fn titles_that_do_not_fit_go_into_more_from_the_end() {
        // 4 + 40 + 40 + 30 = 114 fits; a third title would not.
        let placed = fit(&[40, 40, 50], 30, 133, 4);
        assert_eq!(slots(&placed), [Slot::Title(0), Slot::Title(1), Slot::More]);
        assert_eq!(placed[2].x, 84);
        assert_eq!(in_more(&placed, 3), 2..3);
    }

    #[test]
    fn at_the_narrowest_only_more_is_left() {
        for width in [0, 10, 73] {
            let placed = fit(&[40, 40], 30, width, 4);
            assert_eq!(slots(&placed), [Slot::More], "{width}");
            assert_eq!(in_more(&placed, 2), 0..2);
        }
    }

    #[test]
    fn no_titles_no_strip() {
        assert!(fit(&[], 30, 100, 4).is_empty());
    }

    #[test]
    fn neighbours_go_round() {
        let placed = fit(&[40, 40, 50], 30, 133, 4);
        assert_eq!(neighbour(&placed, Slot::More, 1), Some(Slot::Title(0)));
        assert_eq!(neighbour(&placed, Slot::Title(0), -1), Some(Slot::More));
        assert_eq!(neighbour(&placed, Slot::Title(0), 1), Some(Slot::Title(1)));
        assert_eq!(neighbour(&placed, Slot::Title(2), 1), None, "not shown");
    }

    #[test]
    fn a_point_names_its_slot() {
        let placed = fit(&[40, 40], 30, 200, 4);
        assert_eq!(slot_at(&placed, 3), None);
        assert_eq!(slot_at(&placed, 4), Some(Slot::Title(0)));
        assert_eq!(slot_at(&placed, 44), Some(Slot::Title(1)));
        assert_eq!(slot_at(&placed, 84), None);
    }

    #[test]
    fn a_letter_names_a_title_and_goes_on_to_the_next() {
        let titles: Vec<String> = ["File", "Edit", "Format", "Help"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(mnemonic(&titles, None, 'h'), Some((3, true)));
        assert_eq!(mnemonic(&titles, None, 'H'), Some((3, true)));
        assert_eq!(mnemonic(&titles, None, 'f'), Some((0, false)));
        assert_eq!(mnemonic(&titles, Some(0), 'f'), Some((2, false)));
        assert_eq!(mnemonic(&titles, Some(2), 'f'), Some((0, false)));
        assert_eq!(mnemonic(&titles, None, 'x'), None);
    }
}
