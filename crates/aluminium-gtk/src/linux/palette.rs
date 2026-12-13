//! System colours (`ColorValue::System`, `PlatformMetrics::system_color`)
//! from the GTK theme's named colours.
//!
//! At startup the backend reads the theme's light and dark variants (it
//! flips `gtk-application-prefer-dark-theme` for the read and puts it
//! back; no window exists yet). Each [`SystemColor`] maps to the first of
//! a few names the theme defines: libadwaita-style names first
//! (`window_fg_color`, `accent_bg_color`, ...), then the classic ones every
//! GTK theme defines (`theme_fg_color`, `theme_selected_bg_color`, ...).
//! The secondary, tertiary and placeholder text colours are the label
//! colour at GTK's own dimming (the `dim-label` opacity, 0.55; the
//! placeholder's, 0.5; the insensitive colour or 0.3). A colour the theme
//! names under none of them keeps the core's placeholder.
//!
//! The accent has two colours, pinned: [`SystemColor::Accent`] is the
//! accent as a fill (`accent_bg_color`), [`SystemColor::Link`] the accent
//! as text on the window (`accent_color`, lighter in dark so it stays
//! legible). The desktop's accent, when the backend defines it over the
//! theme's (see `accent`), is laid over both and keys the cache.
//!
//! Widgets paint system colours for the appearance they render (see
//! [`refresh`]); when it flips, or the theme changes, the backend re-reads
//! that variant and re-applies every prop that holds one, so they follow
//! the system as the contract requires.
//!
//! `PlatformMetrics::system_color` keeps the startup palette: the core
//! cannot take new metrics after `init` yet.

use aluminium_core::protocol::{Appearance, ColorValue, Prop, Rgba, SystemColor};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};

/// Every system colour, in table order.
const COLORS: [SystemColor; 12] = [
    SystemColor::Label,
    SystemColor::SecondaryLabel,
    SystemColor::TertiaryLabel,
    SystemColor::PlaceholderText,
    SystemColor::Link,
    SystemColor::Accent,
    SystemColor::WindowBackground,
    SystemColor::ControlBackground,
    SystemColor::Separator,
    SystemColor::SelectedContentBackground,
    SystemColor::TextOnAccent,
    SystemColor::SelectedContentText,
];

/// The theme's colours for one appearance, in [`COLORS`] order.
type Table = [Rgba; COLORS.len()];

/// The light and dark tables.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Palette {
    light: Table,
    dark: Table,
}

thread_local! {
    /// The palette widgets paint with (GTK runs on one thread).
    static PALETTE: Cell<Option<Palette>> = const { Cell::new(None) };
    /// Whether widgets render the dark variant.
    static DARK: Cell<bool> = const { Cell::new(false) };
    /// The style context reads go through.
    static PROBE: RefCell<Option<gtk4::Label>> = const { RefCell::new(None) };
    /// The theme, variant and accent the painted table was last read for.
    static READ_FOR: RefCell<Option<(String, bool, Option<Rgba>)>> = const { RefCell::new(None) };
    /// The accent the backend defines over the theme's (see `accent`).
    static ACCENT: Cell<Option<Rgba>> = const { Cell::new(None) };
    /// How many tables were read (each resolves every named colour).
    static READS: Cell<usize> = const { Cell::new(0) };
}

/// How many times a theme's table has been read on this thread.
pub(crate) fn reads() -> usize {
    READS.with(Cell::get)
}

/// The theme GTK has loaded now.
fn theme_name() -> String {
    let name = gtk4::Settings::default()
        .and_then(|s| s.gtk_theme_name())
        .map(|n| n.to_string())
        .unwrap_or_default();
    // libadwaita switches to its high-contrast sheet under the same name.
    if super::adw::high_contrast() {
        name + "+high-contrast"
    } else {
        name
    }
}

impl Palette {
    /// The core's placeholders, for both appearances.
    fn placeholders() -> Self {
        let table = COLORS.map(SystemColor::placeholder_rgba);
        Palette {
            light: table,
            dark: table,
        }
    }

    /// Read both variants of the current theme. GTK must be initialized.
    pub(crate) fn read() -> Self {
        if let Some(was_dark) = super::adw::is_dark() {
            // libadwaita: flip through the style manager, which reloads
            // its sheet at once (it warns about the GTK setting).
            super::adw::render(Some(Appearance::Light));
            let light = read_table(false);
            super::adw::render(Some(Appearance::Dark));
            let dark = read_table(true);
            let _ = was_dark;
            super::adw::render(None);
            PROBE.with(|p| p.borrow_mut().take());
            return Palette { light, dark };
        }
        let Some(settings) = gtk4::Settings::default() else {
            return Self::placeholders();
        };
        let was = settings.is_gtk_application_prefer_dark_theme();
        settings.set_gtk_application_prefer_dark_theme(false);
        let light = read_table(false);
        settings.set_gtk_application_prefer_dark_theme(true);
        let dark = read_table(true);
        settings.set_gtk_application_prefer_dark_theme(was);
        PROBE.with(|p| p.borrow_mut().take());
        Palette { light, dark }
    }

    /// `color` in `appearance`.
    pub(crate) fn get(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        let table = if appearance == Appearance::Dark {
            &self.dark
        } else {
            &self.light
        };
        match COLORS.iter().position(|c| *c == color) {
            Some(i) => table[i],
            None => {
                aluminium_core::unhandled!("gtk", "SystemColor", &color);
                color.placeholder_rgba()
            }
        }
    }
}

/// The current theme's table, by named-colour lookups, for the `dark` or
/// light variant. An accent the backend defines (see [`set_accent`]) is
/// laid over what the theme reports.
fn read_table(dark: bool) -> Table {
    READS.with(|r| r.set(r.get() + 1));
    let lookup = |names: &[&str]| names.iter().find_map(|name| lookup_color(name));
    let label = lookup(&["window_fg_color", "theme_fg_color"]);
    let dim = |alpha: f32| label.map(|c| with_alpha(c, alpha));
    COLORS.map(|color| {
        let found = match color {
            SystemColor::Label => label,
            SystemColor::SecondaryLabel => dim(0.55),
            SystemColor::TertiaryLabel => lookup(&["insensitive_fg_color"]).or_else(|| dim(0.3)),
            SystemColor::PlaceholderText => dim(0.5),
            SystemColor::Link => lookup(&["accent_color", "link_color", "theme_selected_bg_color"]),
            SystemColor::Accent => lookup(&["accent_bg_color", "theme_selected_bg_color"]),
            SystemColor::WindowBackground => lookup(&["window_bg_color", "theme_bg_color"]),
            SystemColor::ControlBackground => lookup(&["view_bg_color", "theme_base_color"]),
            SystemColor::Separator => lookup(&["borders"]),
            SystemColor::SelectedContentBackground => {
                lookup(&["theme_selected_bg_color", "accent_bg_color"])
            }
            SystemColor::TextOnAccent => lookup(&["accent_fg_color", "theme_selected_fg_color"]),
            SystemColor::SelectedContentText => {
                lookup(&["theme_selected_fg_color", "accent_fg_color"])
            }
            _ => None,
        };
        let accent = ACCENT.with(Cell::get);
        let found = match (color, accent) {
            (SystemColor::Accent | SystemColor::SelectedContentBackground, Some(a)) => Some(a),
            (SystemColor::Link, Some(a)) => Some(super::accent::standalone(a, dark)),
            // The text variant of the theme's fill (see `accent`).
            (SystemColor::Link, None) if !super::adw::enabled() => {
                lookup(&["accent_bg_color", "theme_selected_bg_color"])
                    .map(|fill| super::accent::standalone(fill, dark))
                    .or(found)
            }
            _ => found,
        };
        found.unwrap_or_else(|| color.placeholder_rgba())
    })
}

/// Define `accent` over the theme's (`None`: the theme's own). The next
/// [`refresh`] re-reads the table when it changed.
pub(crate) fn set_accent(accent: Option<Rgba>) {
    ACCENT.with(|a| a.set(accent));
}

/// A named colour of the theme as it is loaded now.
pub(crate) fn lookup_color(name: &str) -> Option<Rgba> {
    PROBE.with(|probe| {
        let mut probe = probe.borrow_mut();
        let label = probe.get_or_insert_with(gtk4::Label::default);
        // GTK 4.10 deprecated the style context with no replacement for
        // reading a theme's named colours.
        #[allow(deprecated)]
        let found = label.style_context().lookup_color(name);
        found.map(rgba)
    })
}

fn with_alpha(color: Rgba, alpha: f32) -> Rgba {
    Rgba::new(
        color.r,
        color.g,
        color.b,
        (f32::from(color.a) * alpha).round() as u8,
    )
}

fn rgba(color: gtk4::gdk::RGBA) -> Rgba {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgba::new(
        byte(color.red()),
        byte(color.green()),
        byte(color.blue()),
        byte(color.alpha()),
    )
}

/// Forget which table is painted, so the next [`refresh`] re-reads it
/// (libadwaita changed its sheet: accent or contrast).
pub(crate) fn invalidate() {
    READ_FOR.with(|r| r.borrow_mut().take());
}

/// Make `palette` the one widgets paint with.
pub(crate) fn install(palette: Palette) {
    PALETTE.with(|p| p.set(Some(palette)));
    // The first refresh confirms the variant against the theme.
    READ_FOR.with(|r| r.borrow_mut().take());
}

/// Paint the dark (or light) variant from now on. When the variant or the
/// theme changed since the last read, the variant is re-read from the
/// theme as it is loaded now (it is the variant GTK renders, so no flip
/// is needed): a live theme change within one appearance (Adwaita to
/// HighContrast, say) is picked up too. Otherwise nothing is read, so an
/// ordinary batch costs nothing. Whether what widgets paint changed.
pub(crate) fn refresh(dark: bool) -> bool {
    let flipped = DARK.with(|d| d.replace(dark)) != dark;
    let key = (theme_name(), dark, ACCENT.with(Cell::get));
    if READ_FOR.with(|r| r.borrow().as_ref() == Some(&key)) {
        return flipped;
    }
    READ_FOR.with(|r| *r.borrow_mut() = Some(key));
    let table = read_table(dark);
    PROBE.with(|p| p.borrow_mut().take());
    let reread = PALETTE.with(|p| {
        let mut palette = p.get().unwrap_or_else(Palette::placeholders);
        let slot = if dark {
            &mut palette.dark
        } else {
            &mut palette.light
        };
        let changed = *slot != table;
        *slot = table;
        p.set(Some(palette));
        changed
    });
    flipped || reread
}

/// `color` as widgets paint it now.
pub(crate) fn resolve(color: SystemColor) -> Rgba {
    let appearance = if DARK.with(Cell::get) {
        Appearance::Dark
    } else {
        Appearance::Light
    };
    match PALETTE.with(Cell::get) {
        Some(palette) => palette.get(color, appearance),
        None => color.placeholder_rgba(),
    }
}

/// Whether `prop` paints a system colour (and must be re-applied when the
/// appearance flips).
pub(crate) fn uses_system(prop: &Prop) -> bool {
    let system = |c: &ColorValue| matches!(c, ColorValue::System(_));
    match prop {
        Prop::TextColor(Some(c)) | Prop::Fill(Some(c)) => system(c),
        Prop::Background(c) | Prop::BorderColor(c) | Prop::ImageTint(c) => system(c),
        Prop::Shadow(Some(shadow)) => system(&shadow.color),
        Prop::Stroke(Some(stroke)) => system(&stroke.color),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimmed_labels_keep_the_colour_and_scale_alpha() {
        let c = with_alpha(Rgba::new(10, 20, 30, 200), 0.5);
        assert_eq!(c, Rgba::new(10, 20, 30, 100));
    }

    #[test]
    fn props_with_system_colours_are_found() {
        let system = ColorValue::System(SystemColor::Accent);
        let plain = ColorValue::Rgba(Rgba::rgb(1, 2, 3));
        assert!(uses_system(&Prop::Background(system)));
        assert!(uses_system(&Prop::TextColor(Some(system))));
        assert!(!uses_system(&Prop::Background(plain)));
        assert!(!uses_system(&Prop::TextColor(None)));
        assert!(!uses_system(&Prop::Opacity(0.5)));
    }
}
