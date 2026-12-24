//! A cell style resolved into a [`CellPaint`] (`WAVE6.md` §6.2, §6.6):
//! inverse, dim, hidden and colour indexes become final colours, so a
//! backend sees only those.

use super::options::MinimumContrast;
use crate::protocol::{CellColor, CellPaint, CellStyle, ColorValue, Rgba};
use crate::theme::kit::color_space::composite;
use crate::theme::{ensure_contrast, indexed_color, TerminalColors};

/// What a grid resolves its styles with.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Painter {
    pub colors: TerminalColors,
    pub minimum_contrast: MinimumContrast,
}

impl Painter {
    pub fn new(colors: TerminalColors) -> Self {
        Painter {
            colors,
            minimum_contrast: MinimumContrast::AsGiven,
        }
    }

    /// The 16 colours, the app's palette over the theme's.
    fn palette(&self) -> &[Rgba; 16] {
        &self.colors.palette
    }

    fn color(&self, c: CellColor) -> Option<ColorValue> {
        Some(match c {
            CellColor::Default => return None,
            CellColor::Ansi(a) => ColorValue::Rgba(self.palette()[a.index() as usize]),
            CellColor::Indexed(i) => ColorValue::Rgba(indexed_color(i, self.palette())),
            CellColor::Rgba(c) => ColorValue::Rgba(c),
        })
    }

    /// Paint 0 to 3: default text on the grid's background (the backend
    /// fills the grid with paint 0's background), the cursor, the
    /// selection with and without focus.
    pub fn reserved(&self) -> [CellPaint; 4] {
        let c = &self.colors;
        let on = |fg: ColorValue, bg: ColorValue| {
            let mut p = CellPaint::new(fg);
            p.background = Some(bg);
            p
        };
        [
            on(c.foreground, c.background),
            on(c.cursor_text, c.cursor),
            on(c.selected_text, c.selection),
            on(c.unfocused_selected_text, c.unfocused_selection),
        ]
    }

    /// `style`'s paint.
    ///
    /// Wherever a background becomes a foreground (inverse, hidden) or a
    /// contrast reference (dim, minimum contrast) it is the opaque one
    /// ([`TerminalColors::opaque_background`], and a translucent cell
    /// background composited over it), never a translucent token: text in
    /// a translucent colour would be composited over whatever the backend
    /// draws it on, not over the cell.
    pub fn paint(&self, style: &CellStyle) -> CellPaint {
        let c = &self.colors;
        let mut fg = self.color(style.foreground).unwrap_or(c.foreground);
        let mut bg = self.color(style.background);
        if style.inverse {
            let back = self.solid(bg);
            bg = Some(fg);
            fg = back;
        }
        let behind = self.shown(self.solid(bg));
        if style.dim {
            fg = ColorValue::Rgba(mix(self.shown(fg), behind, 0.5));
        }
        if style.hidden {
            fg = self.solid(bg);
        } else if let MinimumContrast::AtLeast(minimum) = self.minimum_contrast {
            fg = ColorValue::Rgba(ensure_contrast(self.shown(fg), behind, minimum));
        }
        let mut paint = CellPaint::new(fg);
        paint.background = bg;
        paint.bold = style.bold;
        paint.italic = style.italic;
        paint.underline = style.underline;
        paint.strikethrough = style.strikethrough;
        paint
    }
}

impl Painter {
    /// What a cell with background `bg` (the grid's when `None`) shows
    /// behind its text, opaque: the grid's opaque background, or `bg`
    /// composited over the grid's measured background when translucent.
    /// `v` as dim and minimum contrast compute with it. On a grid whose
    /// background is a concrete colour, the grid's default text and
    /// background, when system colours, are their measured values
    /// ([`TerminalColors::measured_foreground`],
    /// [`TerminalColors::measured_background`]); anything else, and every
    /// colour on a grid whose background is a system colour, is its
    /// placeholder, as before.
    fn shown(&self, v: ColorValue) -> Rgba {
        let c = &self.colors;
        match v {
            ColorValue::System(_) if matches!(c.background, ColorValue::Rgba(_)) => {
                if v == c.foreground {
                    c.measured_foreground
                } else if v == c.opaque_background {
                    c.measured_background
                } else {
                    v.placeholder_rgba()
                }
            }
            other => other.placeholder_rgba(),
        }
    }

    fn solid(&self, bg: Option<ColorValue>) -> ColorValue {
        let grid = self.colors.opaque_background;
        match bg {
            None => grid,
            Some(ColorValue::Rgba(c)) if c.a < 255 => {
                ColorValue::Rgba(composite(c, self.colors.measured_background))
            }
            Some(other) => other,
        }
    }
}

/// `a` mixed with `b`, `t` of the way to `b`.
fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Rgba {
        r: m(a.r, b.r),
        g: m(a.g, b.g),
        b: m(a.b, b.b),
        a: a.a,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Ansi, Appearance};
    use crate::theme::{Platform, Theme};

    fn painter() -> Painter {
        let theme = Theme::for_platform(Platform::MacOS);
        Painter::new(theme.terminal_colors(Platform::MacOS, Appearance::Light, false))
    }

    #[test]
    fn inverse_hidden_and_indexes_become_final_colours() {
        let p = painter();
        let c = p.colors;
        let red = CellStyle::new().foreground(Ansi::Red);
        assert_eq!(p.paint(&red).foreground, ColorValue::Rgba(c.palette[1]));
        let mut inverse = red;
        inverse.inverse = true;
        let paint = p.paint(&inverse);
        assert_eq!(paint.background, Some(ColorValue::Rgba(c.palette[1])));
        assert_eq!(paint.foreground, c.background);
        let mut hidden = red;
        hidden.hidden = true;
        assert_eq!(p.paint(&hidden).foreground, c.background);
        let cube = CellStyle::new().foreground(CellColor::Indexed(196));
        assert_eq!(
            p.paint(&cube).foreground,
            ColorValue::Rgba(Rgba::rgb(255, 0, 0))
        );
        // Plain text is paint 0's, which also carries the grid's
        // background for the backend to fill with.
        let plain = p.paint(&CellStyle::new());
        let zero = p.reserved()[0];
        assert_eq!(zero.background, Some(c.background));
        assert_eq!(
            CellPaint {
                background: None,
                ..zero
            },
            plain
        );
    }

    #[test]
    fn minimum_contrast_moves_only_when_asked() {
        let mut p = painter();
        let pale = CellStyle::new().foreground(Rgba::rgb(250, 250, 240));
        assert_eq!(
            p.paint(&pale).foreground,
            ColorValue::Rgba(Rgba::rgb(250, 250, 240))
        );
        p.minimum_contrast = MinimumContrast::AtLeast(4.5);
        let moved = p.paint(&pale).foreground.placeholder_rgba();
        let bg = p.colors.background.placeholder_rgba();
        assert!(crate::theme::kit::color_space::contrast_ratio(moved, bg) >= 4.5 - 1e-3);
    }
}
