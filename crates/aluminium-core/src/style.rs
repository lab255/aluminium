//! Layout and text styling for views.
//!
//! A deliberately small, flexbox-shaped model: it maps 1:1 onto the layout
//! engine and stays honest about what native widgets can actually do (native
//! controls don't restyle arbitrarily — Aluminium styles *layout* richly and
//! *text* modestly).

use crate::metrics::PlatformMetrics;
use crate::protocol::{ControlSize, FontFamily, Rgba, TextAlign};
use crate::theme::{Insets, Length, Theme};
use std::sync::Arc;

/// The body font size of [`DefaultMetrics`](crate::metrics::DefaultMetrics)
/// (AppKit's 13pt system font). Layout no longer assumes it: text with no
/// size uses the backend's [`PlatformMetrics::body_font`].
pub const DEFAULT_FONT_SIZE: f32 = 13.0;

/// A length: automatic, absolute logical points, or percent of the parent.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Dim {
    #[default]
    Auto,
    Px(f32),
    /// 0.0..=100.0
    Percent(f32),
}

/// Per-edge spacing in logical points.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Edges {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Edges {
    pub const fn all(v: f32) -> Self {
        Self {
            left: v,
            top: v,
            right: v,
            bottom: v,
        }
    }
    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self {
            left: horizontal,
            top: vertical,
            right: horizontal,
            bottom: vertical,
        }
    }
}

impl From<f32> for Edges {
    fn from(v: f32) -> Self {
        Edges::all(v)
    }
}

impl From<(f32, f32)> for Edges {
    /// (horizontal, vertical)
    fn from((h, v): (f32, f32)) -> Self {
        Edges::symmetric(h, v)
    }
}

/// Cross-axis alignment (maps to flexbox `align-items` / `align-self`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
    /// In a `Row` (and a `Grid` row), move children down so that their
    /// first baselines meet. A control's first baseline is where it draws
    /// its first line of text ([`ControlMetrics::first_baseline_in`]); a
    /// container's is its first child's; anything without text aligns its
    /// bottom edge. Children are not stretched. In a `Column` it is `Start`.
    ///
    /// [`ControlMetrics::first_baseline_in`]: crate::metrics::ControlMetrics::first_baseline_in
    Baseline,
}

/// Main-axis distribution (maps to flexbox `justify-content`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Justify {
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// Full style for a view node. Users normally set these through builder
/// methods (`.padding(16)`, `.grow()`) rather than constructing `Style`.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct Style {
    pub width: Dim,
    pub height: Dim,
    pub min_width: Dim,
    pub min_height: Dim,
    pub max_width: Dim,
    pub max_height: Dim,
    /// 0 is a view that the app said nothing of: one that fills its space by
    /// default does. `.flex_grow(0.0)` says that it does not.
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Dim,
    pub padding: Edges,
    pub margin: Edges,
    /// Gap between children (containers only), logical points.
    pub gap: f32,
    pub align_items: Option<Align>,
    pub justify_content: Option<Justify>,
    pub align_self: Option<Align>,
    // Text
    /// Font size in logical points; `None` is the platform body size.
    pub font_size: Option<f32>,
    pub bold: bool,
    /// A numeric weight set with `Text::weight`; overrides `bold` when set.
    pub font_weight: Option<crate::protocol::FontWeight>,
    /// Line height as a multiple of the natural one (`Text::line_height`).
    pub line_height: Option<f32>,
    pub font_family: FontFamily,
    /// The concrete text colour set with `Text::color`, if any. Token,
    /// system and adaptive colours are applied as props and not mirrored
    /// here.
    pub text_color: Option<Rgba>,
    pub wrap: bool,
    pub text_align: TextAlign,
    /// The control's size class, set with `.control_size(..)` (and kept
    /// when `.style(..)` replaces the rest). Layout sizes the control from
    /// the platform's metrics for it.
    pub(crate) control_size: ControlSize,
    /// It fills the space left along its parent's main axis unless the app
    /// says otherwise: a size along that axis, or a grow factor of its own
    /// (`layout::fill_rest`).
    pub(crate) fills: Fills,
    /// The app said the grow factor, and said 0 ([`Style::grow_said`]).
    pub(crate) no_grow: bool,
    /// The native control this element stands in for (a themed control's
    /// outer surface): layout gives it that control's default width and
    /// minimum width from the platform's [`ControlMetrics`], and a window
    /// root keeps it at its own size instead of filling the window, as it
    /// would the native control. Heights stay the element's own (the
    /// theme's control heights).
    ///
    /// [`ControlMetrics`]: crate::metrics::ControlMetrics
    pub(crate) control_kind: Option<crate::protocol::WidgetKind>,
    /// Spacing set with theme tokens (`.gap(Space::Control)`), resolved
    /// against the theme in scope when the view is mounted and again when
    /// that theme changes. Until then the concrete fields above hold
    /// whatever they held before. Boxed, and `None` when nothing is a
    /// token, so a plain style stays small (views carry styles by value).
    pub(crate) tokens: Option<Box<LayoutTokens>>,
    /// Taken out of flex layout and placed against the parent's box at
    /// these insets (left, top, right, bottom; `None` leaves that edge
    /// free). The overlay layer (WS-1 Phase D) uses it; not public.
    pub(crate) absolute: Option<[Option<f32>; 4]>,
    /// Layout semantics the layout primitives set (alignment rects, grid
    /// tracks and cells). Boxed and `None` for raw flexbox, like `tokens`.
    pub(crate) semantics: Option<Box<LayoutSemantics>>,
}

/// What the layout primitives add to raw flexbox. None of it is on the
/// tree-ops wire yet (WS-3 Phase B moves the components below the seam).
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct LayoutSemantics {
    /// Align the visible edges of this container's controls rather than
    /// their frames, using each control's
    /// [`ControlMetrics::alignment_insets`](crate::metrics::ControlMetrics::alignment_insets).
    pub alignment_rects: bool,
    /// This container is a grid with these columns.
    pub grid: Option<GridTemplate>,
    /// Where this child sits in its parent grid.
    pub cell: Option<GridCell>,
    /// As a grid's cell, it lies in the cell before it
    /// (`components::layout::grid::sharing_cell`). The grid clears it as
    /// it places the cell, so no mounted node has it.
    pub shares_cell: bool,
    /// At least what the nearest grid deciding its columns leaves (see
    /// [`GridFloor`]).
    pub grid_floor: Option<GridFloor>,
    /// Whether this scroll view keeps its content clear of the thumb.
    pub scroll_clearance: crate::view::ScrollClearance,
}

/// A minimum width relative to the grid a node is in: the grid's content
/// width less a share of it (rounded down) and some points. A
/// [`GridCollapse::Stack`](crate::components::layout::GridCollapse::Stack)
/// grid counts it in its column's minimum, so a form's control column
/// keeps what its label column at its widest share leaves, in the form's
/// own width rather than its window's.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct GridFloor {
    /// The share of the grid's width left to the other columns.
    pub leave: f32,
    /// Points left besides (the gap after the other columns).
    pub less: f32,
}

impl GridFloor {
    /// The floor in a grid whose content is `width` wide.
    pub(crate) fn resolve(self, width: f32) -> f32 {
        if !width.is_finite() {
            return 0.0;
        }
        (width - (width * self.leave).floor() - self.less).max(0.0)
    }
}

/// A grid container's columns and row gap.
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct GridTemplate {
    pub columns: Vec<crate::components::layout::GridColumn>,
    /// The gap between rows, in points (the column gap is `Style::gap`).
    pub row_gap: f32,
    /// Whether the grid stacks its cells when it is too narrow.
    pub collapse: crate::components::layout::GridCollapse,
}

/// A grid child's cell: zero-based row and column, the columns and rows it
/// spans, and its horizontal alignment within the cell.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct GridCell {
    pub row: u16,
    pub column: u16,
    pub span: u16,
    /// The rows it spans, from `row` down (at least one).
    pub row_span: u16,
    /// Horizontal alignment in the cell; `None` stretches across it.
    pub justify: Option<Align>,
    /// The cell lies behind the cells after it (a section's background,
    /// see `GridItem::behind`): a stacked grid keeps it behind them rather
    /// than giving it a row.
    pub behind: bool,
}

/// The spacing fields of a [`Style`] that were set with theme tokens.
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct LayoutTokens {
    pub gap: Option<Length>,
    pub padding: Option<Insets>,
    pub margin: Option<Insets>,
    /// Sizes read from the theme in scope (a themed control's height and
    /// padding from its component style), applied after the spacing.
    pub sizer: Option<Sizer>,
    /// A grid's row gap (resolved into [`GridTemplate::row_gap`]).
    pub row_gap: Option<Length>,
    /// A maximum width from the theme's layout metrics.
    pub max_width: Option<WidthToken>,
    /// A minimum height from the theme's layout metrics.
    pub min_height: Option<HeightToken>,
}

/// A height the theme's [`LayoutMetrics`](crate::theme::LayoutMetrics)
/// defines.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum HeightToken {
    /// The least a list in a scrolling page keeps: three regular rows.
    ListFloor,
}

impl HeightToken {
    fn resolve(self, theme: &Theme) -> Dim {
        match self {
            // Three rows: enough to show it is a list and scroll it. No
            // layout metric names this, so the count is written here.
            HeightToken::ListFloor => Dim::Px(theme.layout.row_height_regular * 3.0),
        }
    }
}

/// A width the theme's [`LayoutMetrics`](crate::theme::LayoutMetrics)
/// defines.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum WidthToken {
    /// [`LayoutMetrics::content_max_width`](crate::theme::LayoutMetrics::content_max_width);
    /// none means no maximum.
    ContentMax,
}

impl WidthToken {
    fn resolve(self, theme: &Theme) -> Dim {
        match self {
            WidthToken::ContentMax => theme.layout.content_max_width.map_or(Dim::Auto, Dim::Px),
        }
    }
}

impl LayoutTokens {
    pub(crate) fn is_empty(&self) -> bool {
        self.gap.is_none()
            && self.padding.is_none()
            && self.margin.is_none()
            && self.row_gap.is_none()
            && self.max_width.is_none()
            && self.min_height.is_none()
            && self.sizer.is_none()
    }
}

/// A style adjustment that depends on the theme in scope, re-applied
/// whenever that theme changes (like token spacing): how a themed control
/// takes its geometry from the active component styles and metrics.
#[derive(Clone)]
pub(crate) struct Sizer(pub Arc<SizeFn>);

/// What a [`Sizer`] runs: set sizes on the style from the theme.
pub(crate) type SizeFn = dyn Fn(&Theme, &mut Style) + Send + Sync;

impl PartialEq for Sizer {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for Sizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sizer")
    }
}

/// What a view does with the space left along its parent's main axis while the
/// app says nothing of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Fills {
    /// It has its content's size.
    #[default]
    No,
    /// It grows from its content's size.
    Rest,
    /// It grows from nothing: what is beside it keeps its own size, however
    /// much is in this view.
    FromNothing,
}

impl Style {
    /// The grow factor that the app said, if any: 0 too.
    pub(crate) fn grow_said(&self) -> Option<f32> {
        (self.flex_grow != 0.0 || self.no_grow).then_some(self.flex_grow)
    }

    pub(crate) fn say_grow(&mut self, grow: Option<f32>) {
        self.flex_grow = grow.unwrap_or(0.0);
        self.no_grow = grow == Some(0.0);
    }
}

impl Default for Style {
    fn default() -> Self {
        Self {
            width: Dim::Auto,
            height: Dim::Auto,
            min_width: Dim::Auto,
            min_height: Dim::Auto,
            max_width: Dim::Auto,
            max_height: Dim::Auto,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Dim::Auto,
            padding: Edges::default(),
            margin: Edges::default(),
            gap: 0.0,
            align_items: None,
            justify_content: None,
            align_self: None,
            font_size: None,
            bold: false,
            font_weight: None,
            line_height: None,
            font_family: FontFamily::System,
            text_color: None,
            wrap: false,
            text_align: TextAlign::Start,
            control_size: ControlSize::Regular,
            fills: Fills::No,
            no_grow: false,
            control_kind: None,
            tokens: None,
            absolute: None,
            semantics: None,
        }
    }
}

impl Style {
    /// Edit the token spacing, dropping the box when nothing is left. A
    /// style with no tokens is left alone when the edit only clears.
    fn edit_tokens(&mut self, clearing: bool, edit: impl FnOnce(&mut LayoutTokens)) {
        if clearing && self.tokens.is_none() {
            return;
        }
        let mut tokens = self.tokens.take().unwrap_or_default();
        edit(&mut tokens);
        if !tokens.is_empty() {
            self.tokens = Some(tokens);
        }
    }

    /// Set the gap: concrete at once when it needs no theme, else as a
    /// token resolved at mount. Either way it replaces an earlier gap.
    pub(crate) fn set_gap(&mut self, gap: Length) {
        let token = match gap.as_points() {
            Some(points) => {
                self.gap = points;
                None
            }
            None => Some(gap),
        };
        self.edit_tokens(token.is_none(), |t| t.gap = token);
    }

    /// Set the padding (see [`Style::set_gap`]).
    pub(crate) fn set_padding(&mut self, padding: Insets) {
        let token = match padding.as_edges() {
            Some(edges) => {
                self.padding = edges;
                None
            }
            None => Some(padding),
        };
        self.edit_tokens(token.is_none(), |t| t.padding = token);
    }

    /// Set the margin (see [`Style::set_gap`]).
    pub(crate) fn set_margin(&mut self, margin: Insets) {
        let token = match margin.as_edges() {
            Some(edges) => {
                self.margin = edges;
                None
            }
            None => Some(margin),
        };
        self.edit_tokens(token.is_none(), |t| t.margin = token);
    }

    /// Re-size this style from the theme in scope with `sizer`, now and
    /// whenever that theme changes. Replaces an earlier sizer.
    pub(crate) fn set_sizer(&mut self, sizer: impl Fn(&Theme, &mut Style) + Send + Sync + 'static) {
        self.edit_tokens(false, |t| t.sizer = Some(Sizer(Arc::new(sizer))));
    }

    /// Set a grid's row gap (see [`Style::set_gap`]). Only meaningful on a
    /// grid container.
    pub(crate) fn set_row_gap(&mut self, gap: Length) {
        let token = match gap.as_points() {
            Some(points) => {
                self.grid_mut().row_gap = points;
                None
            }
            None => Some(gap),
        };
        self.edit_tokens(token.is_none(), |t| t.row_gap = token);
    }

    /// Set the maximum width to a theme width, resolved like token spacing.
    pub(crate) fn set_max_width_token(&mut self, width: WidthToken) {
        self.edit_tokens(false, |t| t.max_width = Some(width));
    }

    /// Set the minimum height to a theme height, resolved like token
    /// spacing.
    pub(crate) fn set_min_height_token(&mut self, height: HeightToken) {
        self.edit_tokens(false, |t| t.min_height = Some(height));
    }

    /// The layout semantics, created on first use.
    pub(crate) fn semantics_mut(&mut self) -> &mut LayoutSemantics {
        self.semantics.get_or_insert_with(Default::default)
    }

    /// The grid template, created on first use.
    pub(crate) fn grid_mut(&mut self) -> &mut GridTemplate {
        self.semantics_mut()
            .grid
            .get_or_insert_with(Default::default)
    }

    /// The layout semantics, if any were set.
    pub(crate) fn semantics(&self) -> Option<&LayoutSemantics> {
        self.semantics.as_deref()
    }

    /// Whether any spacing is a theme token that needs resolving.
    pub(crate) fn has_tokens(&self) -> bool {
        self.tokens.is_some()
    }

    /// This style with its token spacing resolved against `theme`.
    pub(crate) fn resolved(&self, theme: &Theme) -> Style {
        let mut style = self.clone();
        let Some(tokens) = self.tokens.as_deref().cloned() else {
            return style;
        };
        if let Some(gap) = tokens.row_gap {
            style.grid_mut().row_gap = gap.resolve(theme);
        }
        if let Some(width) = tokens.max_width {
            style.max_width = width.resolve(theme);
        }
        if let Some(height) = tokens.min_height {
            style.min_height = height.resolve(theme);
        }
        if let Some(gap) = tokens.gap {
            style.gap = gap.resolve(theme);
        }
        if let Some(padding) = tokens.padding {
            style.padding = padding.resolve(theme);
        }
        if let Some(margin) = tokens.margin {
            style.margin = margin.resolve(theme);
        }
        if let Some(sizer) = tokens.sizer {
            // The resolved style is concrete: it compares by value, so an
            // identical rebuild (a new sizer, the same sizes) changes
            // nothing.
            if let Some(t) = style.tokens.as_mut() {
                t.sizer = None;
            }
            if style.tokens.as_ref().is_some_and(|t| t.is_empty()) {
                style.tokens = None;
            }
            (sizer.0)(theme, &mut style);
        }
        style
    }

    /// The font this style measures with. An unset size is the platform body
    /// size from [`PlatformMetrics::body_font`].
    pub(crate) fn text_style(&self, metrics: &dyn PlatformMetrics) -> crate::protocol::TextStyle {
        crate::protocol::TextStyle::new(self.font_size.unwrap_or_else(|| metrics.body_font().size))
            .weight(self.font_weight.unwrap_or(if self.bold {
                crate::protocol::FontWeight::BOLD
            } else {
                crate::protocol::FontWeight::REGULAR
            }))
            .family(self.font_family)
            .line_height(self.line_height)
    }
}
