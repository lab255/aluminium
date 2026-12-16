//! The layout of an alert drawn inside its window (`win32/drawn_alert.rs`),
//! as WinUI's `ContentDialog` lays itself out: a card 320 to 548 points
//! wide, centred in the window, with the style's icon and the title, the
//! message and the "Don't ask again" checkbox in its upper part, and the buttons in a
//! command area along its bottom, sharing its width equally. In a window
//! too short for it the command area stays at the window's bottom and the
//! upper part scrolls (`viewport`, `overflow`). Everything
//! is in device pixels; the measuring is the caller's (GDI on Windows),
//! so the layout itself is plain arithmetic and tested on every platform.

#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

/// A rectangle in device pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Area {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) w: i32,
    pub(crate) h: i32,
}

impl Area {
    pub(crate) fn right(&self) -> i32 {
        self.x + self.w
    }

    pub(crate) fn bottom(&self) -> i32 {
        self.y + self.h
    }

    /// `self` moved by `(dx, dy)`.
    pub(crate) fn offset(self, dx: i32, dy: i32) -> Area {
        Area {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }
}

/// What the caller measures: a text's size wrapped to a width.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Text {
    Title,
    Message,
    /// The checkbox's label.
    Check,
    /// The label of the button at this position in display order.
    Button(usize),
}

/// The parts of a drawn alert.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct CardLayout {
    pub(crate) card: Area,
    /// The alert style's icon, before the title (the task dialog's main
    /// icon).
    pub(crate) icon: Area,
    pub(crate) title: Area,
    pub(crate) message: Option<Area>,
    /// The checkbox: its box and its label.
    pub(crate) check: Option<Area>,
    /// The command area along the bottom, which holds the buttons.
    pub(crate) command: Area,
    /// The buttons, in display order.
    pub(crate) buttons: Vec<Area>,
    /// The upper part of the card, which shows the icon, the title, the
    /// message and the checkbox: all of them, or, in a window too short
    /// for the card, as much as fits above the command area, which stays
    /// in view.
    pub(crate) viewport: Area,
    /// How far the upper part's content scrolls: what does not fit in
    /// `viewport` (0 when it all does).
    pub(crate) overflow: i32,
}

/// `ContentDialog`'s metrics, in points.
pub(crate) const MIN_WIDTH: f32 = 320.0;
pub(crate) const MAX_WIDTH: f32 = 548.0;
/// Around the content and the buttons.
pub(crate) const PADDING: f32 = 24.0;
/// Between the title and the message, and the message and the checkbox.
pub(crate) const GAP: f32 = 12.0;
pub(crate) const BUTTON_HEIGHT: f32 = 32.0;
pub(crate) const BUTTON_SPACING: f32 = 8.0;
/// A button's label from its edges, at least.
pub(crate) const BUTTON_INSET: f32 = 12.0;
/// The checkbox's box, and the row it sits in.
pub(crate) const CHECK_BOX: f32 = 20.0;
pub(crate) const CHECK_ROW: f32 = 32.0;
/// From the box to its label.
pub(crate) const CHECK_LABEL_GAP: f32 = 8.0;
/// The style's icon, and from it to the title.
pub(crate) const ICON: f32 = 24.0;
pub(crate) const ICON_GAP: f32 = 12.0;
/// The least space kept between the card and the window's edges.
pub(crate) const MARGIN: f32 = 12.0;
/// The card's corners.
pub(crate) const CORNER: f32 = 8.0;

/// Lay out an alert with a message or not, a checkbox or not, and
/// `buttons` buttons, centred in `space` (the window's client size) at
/// `scale` device pixels per point. `measure` gives a text's size wrapped
/// to a width (`i32::MAX`: unwrapped).
pub(crate) fn card_layout(
    space: (i32, i32),
    scale: f32,
    has_message: bool,
    has_check: bool,
    buttons: usize,
    measure: impl Fn(Text, i32) -> (i32, i32),
) -> CardLayout {
    let px = |pt: f32| (pt * scale).round() as i32;
    let (pad, gap) = (px(PADDING), px(GAP));
    let spacing = px(BUTTON_SPACING);
    let check_lead = px(CHECK_BOX) + px(CHECK_LABEL_GAP);
    let (icon_px, icon_lead) = (px(ICON), px(ICON) + px(ICON_GAP));
    let available = (space.0 - 2 * px(MARGIN)).max(1);
    let max_w = px(MAX_WIDTH).min(available);
    let min_w = px(MIN_WIDTH).min(max_w);

    // As wide as the texts and the buttons need, within the limits.
    let natural = |text| measure(text, i32::MAX).0;
    let mut content = icon_lead + natural(Text::Title);
    if has_message {
        content = content.max(natural(Text::Message));
    }
    if has_check {
        content = content.max(check_lead + natural(Text::Check));
    }
    // Equal buttons, each wide enough for the widest label.
    let widest = (0..buttons)
        .map(|i| natural(Text::Button(i)) + 2 * px(BUTTON_INSET))
        .max()
        .unwrap_or(0);
    let n = buttons.max(1) as i32;
    let row = widest * n + spacing * (n - 1);
    let width = (content.max(row) + 2 * pad).clamp(min_w, max_w);
    let inner = (width - 2 * pad).max(1);

    // The icon and the title's first line share a middle.
    let mut y = pad;
    let title_w = (inner - icon_lead).max(1);
    let title_h = measure(Text::Title, title_w).1;
    let line = measure(Text::Title, i32::MAX).1.min(title_h);
    let (icon_dy, title_dy) = ((line - icon_px).max(0) / 2, (icon_px - line).max(0) / 2);
    let icon = Area {
        x: pad,
        y: y + icon_dy,
        w: icon_px,
        h: icon_px,
    };
    let title = Area {
        x: pad + icon_lead,
        y: y + title_dy,
        w: title_w,
        h: title_h,
    };
    y += (icon_dy + icon_px).max(title_dy + title_h);
    let message = has_message.then(|| {
        y += gap;
        let h = measure(Text::Message, inner).1;
        let area = Area {
            x: pad,
            y,
            w: inner,
            h,
        };
        y += h;
        area
    });
    let check = has_check.then(|| {
        y += gap;
        let label = measure(Text::Check, (inner - check_lead).max(1)).1;
        let h = px(CHECK_ROW).max(label);
        let area = Area {
            x: pad,
            y,
            w: inner,
            h,
        };
        y += h;
        area
    });
    y += pad;
    // The command area stays in view: in a window too short for the card,
    // the card takes the window's height (at least the command area's) and
    // the upper part shows what fits, scrolled.
    let command_h = pad + px(BUTTON_HEIGHT) + pad;
    let upper = if y + command_h <= space.1 {
        y
    } else {
        (space.1 - command_h).max(0)
    };
    let overflow = y - upper;
    let command = Area {
        x: 0,
        y: upper,
        w: width,
        h: command_h,
    };
    let height = command.bottom();
    let viewport = Area {
        x: 0,
        y: 0,
        w: width,
        h: upper,
    };

    // Equal shares of the row; the last takes what rounding leaves.
    let share = (inner - spacing * (n - 1)) / n;
    let buttons = (0..buttons as i32)
        .map(|i| {
            let x = pad + i * (share + spacing);
            let w = if i == n - 1 { pad + inner - x } else { share };
            Area {
                x,
                y: command.y + pad,
                w,
                h: px(BUTTON_HEIGHT),
            }
        })
        .collect();

    // Centred; a window too small for it keeps its top-left corner in view
    // (too short, it is the window's height: see above).
    let x = ((space.0 - width) / 2).max(0);
    let top = ((space.1 - height) / 2).max(0);
    let layout = CardLayout {
        card: Area {
            x: 0,
            y: 0,
            w: width,
            h: height,
        },
        icon,
        title,
        message,
        check,
        command,
        buttons,
        viewport,
        overflow,
    };
    layout.offset(x, top)
}

impl CardLayout {
    /// Every part moved by `(dx, dy)`.
    pub(crate) fn offset(self, dx: i32, dy: i32) -> CardLayout {
        CardLayout {
            card: self.card.offset(dx, dy),
            icon: self.icon.offset(dx, dy),
            title: self.title.offset(dx, dy),
            message: self.message.map(|a| a.offset(dx, dy)),
            check: self.check.map(|a| a.offset(dx, dy)),
            command: self.command.offset(dx, dy),
            buttons: self.buttons.into_iter().map(|a| a.offset(dx, dy)).collect(),
            viewport: self.viewport.offset(dx, dy),
            overflow: self.overflow,
        }
    }

    /// As it shows with the upper part scrolled by `by` (clamped to
    /// `overflow`): its content moved up; the card, the viewport and the
    /// command area stay.
    pub(crate) fn scrolled(self, by: i32) -> CardLayout {
        let dy = -by.clamp(0, self.overflow);
        CardLayout {
            icon: self.icon.offset(0, dy),
            title: self.title.offset(0, dy),
            message: self.message.map(|a| a.offset(0, dy)),
            check: self.check.map(|a| a.offset(0, dy)),
            ..self
        }
    }

    /// Whether `area` shows whole in the viewport.
    pub(crate) fn shows(&self, area: Area) -> bool {
        area.y >= self.viewport.y && area.bottom() <= self.viewport.bottom()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 7 px per character, 20 px lines, wrapped at the width.
    fn measure(
        texts: [&'static str; 3],
        labels: Vec<&'static str>,
    ) -> impl Fn(Text, i32) -> (i32, i32) {
        move |text, width| {
            let s = match text {
                Text::Title => texts[0],
                Text::Message => texts[1],
                Text::Check => texts[2],
                Text::Button(i) => labels[i],
            };
            let natural = 7 * s.chars().count() as i32;
            let lines = if width == i32::MAX || natural <= width {
                1
            } else {
                (natural + width - 1) / width
            };
            (natural.min(width), 20 * lines)
        }
    }

    #[test]
    fn a_short_alert_is_the_least_width_centred_in_the_window() {
        let m = measure(["Save?", "Changes are lost.", ""], vec!["Save", "Cancel"]);
        let l = card_layout((960, 640), 1.0, true, false, 2, m);
        assert_eq!(l.card.w, 320);
        assert_eq!(l.card.x, (960 - 320) / 2);
        assert_eq!(l.card.y, (640 - l.card.h) / 2);
        // 24 + icon 24 (the title's 20 in its middle) + 12 + message 20
        // + 24, then 24 + 32 + 24.
        assert_eq!(l.card.h, 104 + 80);
        assert_eq!(
            l.icon,
            Area {
                x: l.card.x + 24,
                y: l.card.y + 24,
                w: 24,
                h: 24
            }
        );
        assert_eq!(l.title.x, l.card.x + 24 + 24 + 12);
        assert_eq!(l.title.y, l.card.y + 26);
        assert_eq!(l.message.unwrap().y, l.icon.bottom() + 12);
        assert_eq!(l.message.unwrap().x, l.card.x + 24, "under the icon too");
        assert_eq!(l.command.y, l.message.unwrap().bottom() + 24);
        assert!(l.check.is_none());
    }

    #[test]
    fn the_icon_leads_the_title_and_widens_the_card_for_it() {
        // A title of 300 px: with the icon's 36 and the padding, 408.
        let title = "x".repeat(300 / 7 + 1);
        let m = measure([Box::leak(title.into_boxed_str()), "", ""], vec!["OK"]);
        let l = card_layout((960, 640), 1.0, false, false, 1, m);
        assert_eq!(l.card.w, 24 + 24 + 12 + 7 * (300 / 7 + 1) + 24);
        assert_eq!(l.title.right(), l.card.right() - 24);
        // A title that wraps: the icon stays by its first line.
        let words = "word ".repeat(200);
        let m = measure([Box::leak(words.into_boxed_str()), "", ""], vec!["OK"]);
        let l = card_layout((1400, 640), 1.0, false, false, 1, m);
        assert!(l.title.h > 24, "{:?}", l.title);
        assert_eq!(l.icon.y, l.card.y + 24);
        assert_eq!(l.title.y, l.card.y + 26);
        assert_eq!(l.command.y, l.title.bottom() + 24);
    }

    #[test]
    fn buttons_share_the_row_equally_and_fill_it() {
        let m = measure(["T", "", ""], vec!["A", "B", "C"]);
        let l = card_layout((960, 640), 1.0, false, false, 3, m);
        let row: Vec<_> = l.buttons.iter().map(|b| (b.x - l.card.x, b.w)).collect();
        // (272 - 16) / 3 = 85; the last takes the rounding.
        assert_eq!(row, [(24, 85), (117, 85), (210, 86)]);
        assert_eq!(l.buttons[2].right(), l.card.right() - 24);
        assert!(l
            .buttons
            .iter()
            .all(|b| b.h == 32 && b.y == l.command.y + 24));
    }

    #[test]
    fn long_labels_widen_the_card_up_to_its_limit_then_text_wraps() {
        let label = "An even longer button label, indeed";
        let m = measure(["Title", "", ""], vec![label, label]);
        let l = card_layout((1400, 640), 1.0, false, false, 2, m);
        // Two labels of 245 px plus insets need more than 548.
        assert_eq!(l.card.w, 548);
        let words = "word ".repeat(200);
        let m = measure([Box::leak(words.into_boxed_str()), "", ""], vec!["OK"]);
        let l = card_layout((1400, 640), 1.0, false, false, 1, m);
        assert_eq!(l.card.w, 548);
        assert!(l.title.h > 20, "the title wraps: {:?}", l.title);
    }

    #[test]
    fn the_checkbox_row_comes_after_the_message() {
        let m = measure(
            ["Delete?", "It goes.", "Don't ask again"],
            vec!["Delete", "Keep"],
        );
        let l = card_layout((960, 640), 1.0, true, true, 2, m);
        let check = l.check.unwrap();
        assert_eq!(check.y, l.message.unwrap().bottom() + 12);
        assert_eq!(check.h, 32);
        assert_eq!(l.command.y, check.bottom() + 24);
    }

    #[test]
    fn it_scales_with_the_display() {
        let m = measure(["T", "", ""], vec!["OK"]);
        let l = card_layout((1920, 1280), 2.0, false, false, 1, m);
        assert_eq!(l.card.w, 640);
        assert_eq!((l.icon.w, l.icon.h), (48, 48));
        assert_eq!(l.buttons[0].h, 64);
        assert_eq!(l.command.h, 160);
    }

    #[test]
    fn a_small_window_narrows_the_card_and_keeps_it_in_view() {
        let m = measure(["T", "", ""], vec!["OK"]);
        let l = card_layout((200, 100), 1.0, false, false, 1, m);
        assert_eq!(l.card.w, 200 - 24);
        assert_eq!(l.card.x, 12);
        assert_eq!(l.card.y, 0, "taller than the window: its top stays in view");
        assert_eq!(l.card.h, 100, "the window's height");
        assert_eq!(l.command.bottom(), 100, "the buttons in view");
    }

    #[test]
    fn a_card_that_fits_does_not_scroll() {
        let m = measure(["Save?", "Changes are lost.", "Don't ask"], vec!["OK"]);
        let l = card_layout((960, 640), 1.0, true, true, 1, m);
        assert_eq!(l.overflow, 0);
        assert_eq!(
            l.viewport,
            Area {
                h: l.command.y - l.card.y,
                ..l.card
            }
        );
        assert!(l.shows(l.check.unwrap()));
    }

    /// Review round 1: at 320 x 180 with three lines of message and the
    /// checkbox the buttons fell below the window. The command area stays
    /// at the bottom; the upper part shows what fits and scrolls to the
    /// rest.
    #[test]
    fn a_short_window_keeps_the_buttons_in_view_and_scrolls_the_rest() {
        let message = "word ".repeat(100);
        let m = measure(
            [
                "Save changes?",
                Box::leak(message.into_boxed_str()),
                "Don't ask again",
            ],
            vec!["Save", "Discard", "Cancel"],
        );
        let l = card_layout((320, 180), 1.0, true, true, 3, m);
        assert_eq!((l.card.y, l.card.h), (0, 180), "the window's height");
        assert_eq!(l.command.bottom(), 180);
        assert!(l.buttons.iter().all(|b| b.y >= 0 && b.bottom() <= 180));
        assert_eq!(
            l.viewport,
            Area {
                h: 180 - 80,
                ..l.card
            }
        );
        let check = l.check.unwrap();
        assert!(l.overflow > 0);
        assert!(!l.shows(check), "the checkbox is below the fold");
        assert!(l.shows(l.icon), "the top shows first");
        // Scrolled to the end: the checkbox shows, the padding under it.
        let end = l.clone().scrolled(i32::MAX);
        let check = end.check.unwrap();
        assert!(end.shows(check));
        assert_eq!(check.bottom() + 24, end.viewport.bottom());
        assert_eq!(end.command, l.command, "the buttons stay");
        assert_eq!(end.buttons, l.buttons);
        assert_eq!(l.clone().scrolled(-5), l, "not above the top");
    }
}
