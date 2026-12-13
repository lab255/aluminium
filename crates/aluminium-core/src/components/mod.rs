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
    Severity,
};
pub use layout::{
    ColumnWidth, ControlSizeScope, Grid, GridCollapse, GridColumn, GridItem, GridProps, HStack,
    Inset, InsetProps, Page, PageProps, PageScroll, PageWidth, StackProps, VStack,
};
