//! What the picker calls things: its parts, and colours in words.

use super::model::{hex, Hsva};
use crate::protocol::Rgba;

/// What a [`ColorPicker`](super::ColorPicker) calls its parts and colours,
/// for assistive technology: plain data, in English unless the app
/// translates it.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::ColorStrings;
/// let mut strings = ColorStrings::default();
/// strings.hue = "Farbton".into();
/// let picker = ColorPicker::new(signal(Rgba::rgb(0, 0, 0))).strings(strings);
/// # let _ = picker;
/// ```
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct ColorStrings {
    /// The panel a well opens.
    pub panel: String,
    /// The square, which holds the next two.
    pub square: String,
    pub saturation: String,
    pub brightness: String,
    pub hue: String,
    pub opacity: String,
    /// The hex field.
    pub hex: String,
    /// The colours to choose from.
    pub swatches: String,
    pub names: ColorNames,
}

impl Default for ColorStrings {
    fn default() -> Self {
        ColorStrings {
            panel: "Color".into(),
            square: "Saturation and brightness".into(),
            saturation: "Saturation".into(),
            brightness: "Brightness".into(),
            hue: "Hue".into(),
            opacity: "Opacity".into(),
            hex: "Hex".into(),
            swatches: "Swatches".into(),
            names: ColorNames::default(),
        }
    }
}

/// The names of 24 bands of colour: three without a hue, and seven hues
/// each dark, plain and light.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct ColorNames {
    pub black: String,
    pub gray: String,
    pub white: String,
    /// From red round to purple, each `[dark, plain, light]`: red, orange,
    /// yellow, green, teal, blue, purple.
    pub hues: [[String; 3]; 7],
}

impl Default for ColorNames {
    fn default() -> Self {
        ColorNames {
            black: "black".into(),
            gray: "gray".into(),
            white: "white".into(),
            hues: [
                ["dark red", "red", "pink"],
                ["brown", "orange", "light orange"],
                ["dark yellow", "yellow", "light yellow"],
                ["dark green", "green", "light green"],
                ["dark teal", "teal", "light teal"],
                ["dark blue", "blue", "light blue"],
                ["dark purple", "purple", "light purple"],
            ]
            .map(|shades| shades.map(String::from)),
        }
    }
}

/// Where each hue's band ends, in degrees; past the last it is red again.
const HUE_ENDS: [f64; 7] = [15.0, 45.0, 70.0, 160.0, 200.0, 255.0, 330.0];
/// The spread of the channels under which a colour reads as grey.
const GREY: f64 = 0.08;
/// The lightness under which a grey reads as black, and over which as white.
const BLACK_WHITE: (f64, f64) = (0.08, 0.95);
/// The lightness under which a hue is dark, and over which light.
const DARK_LIGHT: (f64, f64) = (0.35, 0.7);

impl ColorNames {
    /// The name of the band `color` is in, whatever its alpha.
    pub fn name(&self, color: Rgba) -> &str {
        let channels = [color.r, color.g, color.b].map(|c| f64::from(c) / 255.0);
        let max = channels.iter().copied().fold(0.0, f64::max);
        let min = channels.iter().copied().fold(1.0, f64::min);
        let lightness = (max + min) / 2.0;
        if max - min < GREY {
            return match lightness {
                l if l < BLACK_WHITE.0 => &self.black,
                l if l > BLACK_WHITE.1 => &self.white,
                _ => &self.gray,
            };
        }
        let hue = Hsva::of(color, None).h;
        let band = HUE_ENDS.iter().position(|end| hue < *end).unwrap_or(0);
        let shade = match lightness {
            l if l < DARK_LIGHT.0 => 0,
            l if l > DARK_LIGHT.1 => 2,
            _ => 1,
        };
        &self.hues[band][shade]
    }

    /// `color` in words and as hex: "dark blue, #1A2B6C", with the alpha
    /// after it unless it is opaque.
    pub(super) fn spoken(&self, color: Rgba) -> String {
        format!("{}, {}", self.name(color), hex(color, color.a != u8::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alpha_is_said_where_there_is_one() {
        let names = ColorNames::default();
        assert_eq!(names.spoken(Rgba::rgb(255, 0, 0)), "red, #FF0000");
        assert_eq!(names.spoken(Rgba::new(255, 0, 0, 128)), "red, #FF000080");
    }

    #[test]
    fn colours_have_the_names_people_give_them() {
        let names = ColorNames::default();
        for (color, name) in [
            ((0, 0, 0), "black"),
            ((255, 255, 255), "white"),
            ((128, 128, 128), "gray"),
            ((255, 0, 0), "red"),
            ((255, 0, 40), "red"),
            ((128, 0, 0), "dark red"),
            ((255, 192, 203), "pink"),
            ((255, 165, 0), "orange"),
            ((139, 69, 19), "brown"),
            ((255, 255, 0), "yellow"),
            ((0, 128, 0), "dark green"),
            ((0, 255, 0), "green"),
            ((0, 200, 200), "teal"),
            ((0, 0, 128), "dark blue"),
            ((173, 216, 230), "light teal"),
            ((160, 180, 255), "light blue"),
            ((160, 32, 240), "purple"),
        ] {
            assert_eq!(names.name(Rgba::rgb(color.0, color.1, color.2)), name);
        }
        assert_eq!(names.spoken(Rgba::rgb(0, 0, 128)), "dark blue, #000080");
    }

    #[test]
    fn there_are_24_names_and_no_two_alike() {
        let names = ColorNames::default();
        let mut all: Vec<&String> = names.hues.iter().flatten().collect();
        all.extend([&names.black, &names.gray, &names.white]);
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 24);
    }
}
