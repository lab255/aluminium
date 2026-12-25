//! A colour as the panel edits it, and as hex. No views here.

use crate::protocol::Rgba;

/// The greatest hue, in degrees: red again.
pub(super) const TURN: f64 = 360.0;

/// Hue, saturation, brightness and alpha. The hue is in degrees, from 0 to
/// 360 with both ends red, so that a slider can stand at either; the others
/// are from 0 to 1.
///
/// An [`Rgba`] has no hue when it is grey and no saturation when it is
/// black. This has: what the user last chose, so that dragging through black
/// and back returns to the same colour.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Hsva {
    pub h: f64,
    pub s: f64,
    pub v: f64,
    pub a: f64,
}

impl Hsva {
    /// `color`, keeping from `kept` what `color` does not say: all of it
    /// where it is `color` already.
    pub fn of(color: Rgba, kept: Option<Hsva>) -> Hsva {
        if let Some(kept) = kept.filter(|k| k.rgba() == color) {
            return kept;
        }
        let [r, g, b] = [color.r, color.g, color.b].map(f64::from);
        let max = r.max(g).max(b);
        let spread = max - r.min(g).min(b);
        let mut out = Hsva {
            h: kept.map_or(0.0, |k| k.h),
            s: 0.0,
            v: max / 255.0,
            a: f64::from(color.a) / 255.0,
        };
        if spread > 0.0 {
            let sixth = if max == r {
                ((g - b) / spread).rem_euclid(6.0)
            } else if max == g {
                (b - r) / spread + 2.0
            } else {
                (r - g) / spread + 4.0
            };
            out.h = sixth * TURN / 6.0;
            out.s = spread / max;
        } else if max == 0.0 {
            out.s = kept.map_or(0.0, |k| k.s);
        }
        out
    }

    pub fn rgba(self) -> Rgba {
        let sixth = self.h.rem_euclid(TURN) / TURN * 6.0;
        let channel = |offset: f64| {
            let k = (offset + sixth) % 6.0;
            let share = k.min(4.0 - k).clamp(0.0, 1.0);
            byte(self.v * (1.0 - self.s * share))
        };
        Rgba::new(channel(5.0), channel(3.0), channel(1.0), byte(self.a))
    }

    /// Its hue at full saturation and brightness.
    pub fn pure(self) -> Rgba {
        Hsva {
            h: self.h,
            s: 1.0,
            v: 1.0,
            a: 1.0,
        }
        .rgba()
    }
}

fn byte(share: f64) -> u8 {
    (share.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// `color` without its alpha.
pub(super) fn opaque(color: Rgba) -> Rgba {
    Rgba { a: 255, ..color }
}

/// `color` as the hex field shows it: `#1A2B3C`, with the alpha after it
/// where that is offered.
pub(super) fn hex(color: Rgba, alpha: bool) -> String {
    let Rgba { r, g, b, a } = color;
    match alpha {
        true => format!("#{r:02X}{g:02X}{b:02X}{a:02X}"),
        false => format!("#{r:02X}{g:02X}{b:02X}"),
    }
}

/// The colour `text` names: `RGB`, `RRGGBB`, or with `alpha` also
/// `RRGGBBAA`, with or without a `#`, in either case. Without an alpha of
/// its own it is opaque.
pub(super) fn parse_hex(text: &str, alpha: bool) -> Option<Rgba> {
    let text = text.trim();
    let digits: Vec<u8> = text
        .strip_prefix('#')
        .unwrap_or(text)
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()?;
    let pair = |i: usize| digits[2 * i] * 16 + digits[2 * i + 1];
    match digits.len() {
        3 => Some(Rgba::rgb(digits[0] * 17, digits[1] * 17, digits[2] * 17)),
        6 => Some(Rgba::rgb(pair(0), pair(1), pair(2))),
        8 if alpha => Some(Rgba::new(pair(0), pair(1), pair(2), pair(3))),
        _ => None,
    }
}

/// What a palette is when the app gives none: twelve hues a twelfth of a
/// turn apart, black, white and two greys.
pub(super) fn default_palette() -> Vec<Rgba> {
    const HUES: u32 = 12;
    let hue = |i: u32| {
        Hsva {
            h: f64::from(i) * TURN / f64::from(HUES),
            s: 1.0,
            v: 1.0,
            a: 1.0,
        }
        .rgba()
    };
    // Black to white in even steps, the ends first.
    let grey = |thirds: u8| Rgba::rgb(85 * thirds, 85 * thirds, 85 * thirds);
    (0..HUES)
        .map(hue)
        .chain([grey(0), grey(3), grey(1), grey(2)])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_colour_of_four_bits_a_channel_comes_back_equal() {
        for n in 0..4096u32 {
            let c = |shift: u32| ((n >> shift) & 15) as u8 * 17;
            let color = Rgba::rgb(c(8), c(4), c(0));
            assert_eq!(Hsva::of(color, None).rgba(), color, "{color:?}");
        }
    }

    /// Channels that are not multiples of 17 too, and every alpha.
    #[test]
    fn other_colours_come_back_equal() {
        let steps = || (0..=255u8).step_by(7).chain([1, 254, 255]);
        for r in steps() {
            for g in steps() {
                for b in steps() {
                    let color = Rgba::new(r, g, b, r ^ g);
                    assert_eq!(Hsva::of(color, None).rgba(), color, "{color:?}");
                }
            }
        }
        for a in 0..=255 {
            let color = Rgba::new(10, 20, 30, a);
            assert_eq!(Hsva::of(color, None).rgba(), color);
        }
    }

    #[test]
    fn black_and_grey_keep_the_hue_and_black_the_saturation() {
        let blue = Hsva::of(Rgba::rgb(26, 43, 160), None);
        let black = Hsva::of(Rgba::rgb(0, 0, 0), Some(blue));
        assert_eq!((black.h, black.s, black.v), (blue.h, blue.s, 0.0));
        let grey = Hsva::of(Rgba::rgb(90, 90, 90), Some(blue));
        assert_eq!((grey.h, grey.s), (blue.h, 0.0));
        // What is that colour already is kept as it is.
        let exact = Hsva { s: 0.501, ..blue };
        assert_eq!(Hsva::of(exact.rgba(), Some(exact)), exact);
    }

    #[test]
    fn both_ends_of_the_hue_are_red() {
        for h in [0.0, TURN] {
            let hsva = Hsva {
                h,
                s: 1.0,
                v: 1.0,
                a: 1.0,
            };
            assert_eq!(hsva.rgba(), Rgba::rgb(255, 0, 0));
            assert_eq!(Hsva::of(Rgba::rgb(255, 0, 0), Some(hsva)).h, h);
        }
    }

    #[test]
    fn hex_is_read_in_every_form_and_nothing_else() {
        let color = Rgba::rgb(0x11, 0xAA, 0xFF);
        for text in ["#1af", "1AF", "#11aaff", "11AAFF", "  #11aaFF "] {
            assert_eq!(parse_hex(text, false), Some(color), "{text:?}");
            assert_eq!(parse_hex(text, true), Some(color), "{text:?}");
        }
        assert_eq!(
            parse_hex("#11AAFF80", true),
            Some(Rgba::new(0x11, 0xAA, 0xFF, 0x80))
        );
        assert_eq!(parse_hex("#11AAFF80", false), None);
        for text in [
            "",
            "#",
            "##123",
            "12",
            "1234",
            "12345",
            "1234567",
            "123456789",
            "xyz",
            "１２３",
            "12 34 56",
            "+12345",
            "red",
        ] {
            assert_eq!(parse_hex(text, true), None, "{text:?}");
        }
    }

    #[test]
    fn hex_shows_the_alpha_only_where_it_is_offered() {
        let color = Rgba::new(1, 171, 255, 128);
        assert_eq!(hex(color, false), "#01ABFF");
        assert_eq!(hex(color, true), "#01ABFF80");
        assert_eq!(parse_hex(&hex(color, true), true), Some(color));
    }

    #[test]
    fn the_default_palette_is_twelve_hues_black_white_and_two_greys() {
        let palette = default_palette();
        assert_eq!(palette.len(), 16);
        assert_eq!(palette[0], Rgba::rgb(255, 0, 0));
        assert_eq!(palette[1], Rgba::rgb(255, 128, 0));
        assert_eq!(palette[4], Rgba::rgb(0, 255, 0));
        assert_eq!(palette[8], Rgba::rgb(0, 0, 255));
        assert_eq!(palette[12..], [0, 255, 85, 170].map(|c| Rgba::rgb(c, c, c)),);
        for (i, color) in palette.iter().enumerate() {
            assert!(!palette[..i].contains(color), "{color:?} twice");
        }
    }
}
