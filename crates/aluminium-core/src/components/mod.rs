//! Components built on the primitives: layout primitives now, semantic
//! components (forms, lists, shell) in later phases.
//!
//! Every component here is *data-shaped* (design review §4.0, rule 10): a
//! plain-data props struct, named slots for child content, and events. Its
//! builder takes no closures other than event handlers and slot content,
//! and its numbers come from theme tokens, never literals (rule 11). That
//! is what lets the tree-ops layer expose the same components to the
//! bindings later (`DESIGN_SYSTEM.md` §2.5).

pub mod content;
pub mod layout;
pub mod shell;

pub use content::{
    Banner, EmptyState, Field, Form, Group, LabeledContent, List, ListRow, ProgressView, Section,
    Severity, SubtitleAccessibility,
};
pub use layout::{
    ColumnWidth, ControlSizeScope, Grid, GridCollapse, GridColumn, GridItem, GridProps, HStack,
    Inset, InsetProps, Page, PageProps, PageScroll, PageWidth, StackProps, VStack,
};

use crate::tree::composite::kinds as k;
use crate::tree::composite::CompositeSpec;

/// Every composite kind the tree-ops seam serves (`tree::composite`): the
/// themed controls, layout primitives and semantic components, by name.
///
/// To expose a new component to ops clients, declare its
/// [`CompositeSpec`] as a `static` beside the component and add one line
/// here (keep each workstream's lines together). The parity test fails for
/// a public component builder with no entry.
pub const COMPOSITES: &[&CompositeSpec] = &[
    // Themed controls.
    &k::controls::BUTTON,
    &k::controls::TEXT_INPUT,
    &k::controls::SECURE_INPUT,
    &k::controls::SEARCH_FIELD,
    &k::controls::CHECKBOX,
    &k::controls::SWITCH,
    &k::controls::SELECT,
    &k::controls::RADIO_GROUP,
    &k::controls::SEGMENTED,
    &k::controls::SLIDER,
    &k::controls::NUMBER_INPUT,
    &k::controls::PROGRESS_BAR,
    &k::controls::DIVIDER,
    &k::controls::DATE_PICKER,
    &k::controls::TIME_PICKER,
    &k::controls::DATE_TIME_PICKER,
    &k::controls::COLOR_PICKER,
    // Layout primitives.
    &k::layout::VSTACK,
    &k::layout::HSTACK,
    &k::layout::GRID,
    &k::layout::INSET,
    &k::layout::PAGE,
    &k::layout::CONTROL_SIZE_SCOPE,
    // Semantic components.
    &k::content::FORM,
    &k::content::SECTION,
    &k::content::FIELD,
    &k::content::LABELED_CONTENT,
    &k::content::NAVIGABLE_ROW,
    &k::content::GROUP,
    &k::content::LIST,
    &content::table::TABLE,
    &k::content::EMPTY_STATE,
    &k::content::BANNER,
    &k::content::PROGRESS_VIEW,
    // Content views, icons and surfaces.
    &k::views::SPLIT_VIEW,
    &k::views::PANE,
    &k::views::WEB_VIEW,
    &k::views::LOG_VIEW,
    // The terminal cell grid (W6-D).
    &k::cells::CELL_GRID,
    &k::views::ICON,
    &k::views::SURFACE,
    &k::views::TEXT,
    // App shell views.
    &k::shell::NAVIGATION_SPLIT,
    &k::shell::SIDEBAR,
    &k::shell::TABS,
    &k::shell::STATUS_BAR,
];
