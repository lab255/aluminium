//! Hosted cells: the core widgets an app puts in a table's cell
//! (`Cell::view`, a list row's accessory), mounted as a cell root under
//! `NativeParent::TableCell` (`WAVE6.md` §2.1, "Hosted cells").
//!
//! A cell root is laid out apart from its window, at the cell's content
//! box: a `Fill` cell's is the column's width and the row's height (the
//! row grows to the content's height where the row height is automatic),
//! a `Trailing` cell's is the content's own size. It has its own reactive
//! scope under the table's and goes when its row is released or ended, or
//! with the table. When its row changes the content is built again and
//! matched with what is there, as in any rebuild: a control that is still in
//! it keeps its widget, and what the user typed there.

/// One mounted cell's content. Dropping it unmounts the content.
pub(crate) type CellMount = crate::runtime::mount::CellRoot;
