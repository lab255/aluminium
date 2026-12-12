//! Layout metrics: the spacing a platform's design system puts between
//! things, and the semantic [`Space`] names that refer to it.
//!
//! An app author who writes `.gap(Space::Control)` instead of `.gap(8.0)`
//! gets the platform's control spacing under `Theme::system()`, a kit's
//! under a kit, and whatever a [`ThemeScope`](super::ThemeScope) chooses in
//! a subtree. See `DESIGN_SYSTEM.md` §6.

use super::idiom::Platform;
use super::tokens::Length;
use crate::protocol::ControlSize;

/// A spacing token: a semantic name from the theme's [`LayoutMetrics`], or
/// a step of its spacing scale ([`Spacing`](super::Spacing)).
///
/// Accepted wherever a length is (`.gap()`, `.padding()`, `.margin()`,
/// component styles). It is resolved against the theme in scope, and
/// re-resolved when that theme changes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum Space {
    // Semantic names (`LayoutMetrics`).
    /// Content to the window's edge.
    WindowMargin,
    /// Between sibling controls.
    Control,
    /// A label to its control; a control to its help text.
    Related,
    /// Between groups or sections.
    Group,
    /// A section header to its body.
    SectionHeader,
    /// Between adjacent push buttons.
    Button,
    /// Inside a grouped row, horizontally.
    RowInsetHorizontal,
    /// Inside a grouped row, vertically.
    RowInsetVertical,
    // Scale steps (`ThemeMetrics::spacing`), for bespoke layouts.
    Xxs,
    Xs,
    Sm,
    Md,
    Lg,
    Xl,
    Xxl,
}

impl Space {
    /// Every space, semantic names first.
    pub const ALL: [Space; 15] = [
        Space::WindowMargin,
        Space::Control,
        Space::Related,
        Space::Group,
        Space::SectionHeader,
        Space::Button,
        Space::RowInsetHorizontal,
        Space::RowInsetVertical,
        Space::Xxs,
        Space::Xs,
        Space::Sm,
        Space::Md,
        Space::Lg,
        Space::Xl,
        Space::Xxl,
    ];

    /// This space scaled by `factor` (`Space::Control.times(-1.0)` pulls a
    /// view back by the control gap).
    pub const fn times(self, factor: f32) -> Length {
        Length::Space(self, factor)
    }
}

/// A minimum, ideal and maximum width, in logical points.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct WidthRange {
    pub min: f32,
    pub ideal: f32,
    pub max: f32,
}

impl WidthRange {
    pub const fn new(min: f32, ideal: f32, max: f32) -> Self {
        Self { min, ideal, max }
    }
}

/// The spacing and sizing conventions of a design system, in logical
/// points. Filled from the platform under `Theme::system()` and from
/// density under a kit.
///
/// The three starting tables ([`LayoutMetrics::macos`],
/// [`LayoutMetrics::windows`], [`LayoutMetrics::gnome`]) are the values in
/// `DESIGN_SYSTEM.md` §6.1, recalled from each platform's published
/// guidance and **not yet measured**. The backends' Phase D replaces them
/// with measured or confirmed values.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct LayoutMetrics {
    /// [`Space::WindowMargin`].
    pub window_margin: f32,
    /// [`Space::Control`].
    pub control: f32,
    /// [`Space::Related`].
    pub related: f32,
    /// [`Space::Group`].
    pub group: f32,
    /// [`Space::SectionHeader`].
    pub section_header: f32,
    /// [`Space::Button`].
    pub button: f32,
    /// [`Space::RowInsetHorizontal`].
    pub row_inset_horizontal: f32,
    /// [`Space::RowInsetVertical`].
    pub row_inset_vertical: f32,
    /// Minimum list or grouped-row height for [`ControlSize::Small`].
    pub row_height_small: f32,
    /// Minimum list or grouped-row height for [`ControlSize::Regular`].
    pub row_height_regular: f32,
    /// Minimum list or grouped-row height for [`ControlSize::Large`].
    pub row_height_large: f32,
    /// The widest a readable column (a form, a page) grows; `None` for no
    /// limit.
    pub content_max_width: Option<f32>,
    /// A sidebar's width range.
    pub sidebar_width: WidthRange,
    /// The smallest extent of anything clickable.
    pub min_hit_target: f32,
}

impl LayoutMetrics {
    /// macOS (AppKit and the HIG). Starting values, not measured.
    pub const fn macos() -> Self {
        Self {
            window_margin: 20.0,
            control: 8.0,
            related: 6.0,
            group: 20.0,
            section_header: 6.0,
            button: 12.0,
            row_inset_horizontal: 12.0,
            row_inset_vertical: 8.0,
            row_height_small: 24.0,
            row_height_regular: 28.0,
            row_height_large: 32.0,
            // Windows are sized to their content.
            content_max_width: None,
            sidebar_width: WidthRange::new(180.0, 220.0, 320.0),
            min_hit_target: 20.0,
        }
    }

    /// Windows 11 (Fluent 2 / WinUI 3). Starting values, not measured.
    pub const fn windows() -> Self {
        Self {
            window_margin: 24.0,
            control: 8.0,
            related: 4.0,
            group: 24.0,
            section_header: 8.0,
            button: 8.0,
            row_inset_horizontal: 16.0,
            row_inset_vertical: 12.0,
            row_height_small: 40.0,
            row_height_regular: 40.0,
            row_height_large: 40.0,
            content_max_width: Some(1000.0),
            // A navigation pane: 48 compact, 320 open.
            sidebar_width: WidthRange::new(48.0, 320.0, 320.0),
            min_hit_target: 32.0,
        }
    }

    /// GNOME (libadwaita and the GNOME HIG). Starting values, not measured.
    /// `window_margin` is the general value; preference pages use 24.
    pub const fn gnome() -> Self {
        Self {
            window_margin: 12.0,
            control: 6.0,
            related: 6.0,
            group: 24.0,
            section_header: 12.0,
            button: 6.0,
            row_inset_horizontal: 12.0,
            row_inset_vertical: 8.0,
            row_height_small: 50.0,
            row_height_regular: 50.0,
            row_height_large: 50.0,
            content_max_width: Some(600.0),
            sidebar_width: WidthRange::new(180.0, 240.0, 320.0),
            min_hit_target: 34.0,
        }
    }

    /// The starting table for `platform`.
    pub const fn for_platform(platform: Platform) -> Self {
        match platform {
            Platform::Windows => Self::windows(),
            Platform::Linux => Self::gnome(),
            _ => Self::macos(),
        }
    }

    /// The minimum row height for `size`.
    pub fn row_height(&self, size: ControlSize) -> f32 {
        match size {
            ControlSize::Small => self.row_height_small,
            ControlSize::Large => self.row_height_large,
            _ => self.row_height_regular,
        }
    }

    /// The value of a semantic space; `None` for a scale step, which lives
    /// in [`ThemeMetrics::spacing`](super::ThemeMetrics) (use
    /// [`Theme::space`](super::Theme::space) for either).
    pub fn get(&self, space: Space) -> Option<f32> {
        Some(match space {
            Space::WindowMargin => self.window_margin,
            Space::Control => self.control,
            Space::Related => self.related,
            Space::Group => self.group,
            Space::SectionHeader => self.section_header,
            Space::Button => self.button,
            Space::RowInsetHorizontal => self.row_inset_horizontal,
            Space::RowInsetVertical => self.row_inset_vertical,
            _ => return None,
        })
    }

    /// Replace the value of a semantic space. A scale step is not a layout
    /// metric, so it is ignored (edit `theme.metrics.spacing` instead).
    pub fn set(&mut self, space: Space, value: f32) {
        let slot = match space {
            Space::WindowMargin => &mut self.window_margin,
            Space::Control => &mut self.control,
            Space::Related => &mut self.related,
            Space::Group => &mut self.group,
            Space::SectionHeader => &mut self.section_header,
            Space::Button => &mut self.button,
            Space::RowInsetHorizontal => &mut self.row_inset_horizontal,
            Space::RowInsetVertical => &mut self.row_inset_vertical,
            _ => return,
        };
        *slot = value;
    }

    /// A copy with one semantic space replaced (see [`LayoutMetrics::set`]).
    pub fn with(mut self, space: Space, value: f32) -> Self {
        self.set(space, value);
        self
    }
}

impl Default for LayoutMetrics {
    fn default() -> Self {
        Self::macos()
    }
}
