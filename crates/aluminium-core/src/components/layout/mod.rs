//! Layout primitives: views that own spacing and alignment, paint nothing
//! and mean nothing (`DESIGN_SYSTEM.md` §6.3). Their numbers are theme
//! tokens, so the same code gets each platform's spacing under
//! `Theme::system()` and a kit's under a kit.
//!
//! | Primitive | What it does | Defaults |
//! |---|---|---|
//! | [`VStack`], [`HStack`] | A column or row with semantic spacing. | Gap [`Space::Control`](crate::theme::Space::Control); an `HStack` aligns first baselines. |
//! | [`Grid`] | Rows and columns with shared column widths. | Gaps [`Space::Control`](crate::theme::Space::Control); a fitted column, then a filling one; rows align first baselines. |
//! | [`Inset`] | Padding by a space. | [`Space::Md`](crate::theme::Space::Md) on every edge. |
//! | [`Page`] | The content root of a window or pane. | Fills, margin [`Space::WindowMargin`](crate::theme::Space::WindowMargin) at the sides and [`Space::WindowMarginBlock`](crate::theme::Space::WindowMarginBlock) above and below, clamped to `content_max_width` ([`PageWidth::Readable`]), scrolls on overflow. |
//! | [`ControlSizeScope`] | A control size for every control inside. | — |
//!
//! Stacks, grids and pages align the *visible* edges of their controls
//! (each control's
//! [`alignment_insets`](crate::metrics::ControlMetrics::alignment_insets)),
//! not their frames, so a label's text, a field's bezel and a button's
//! bezel share a leading edge.
//!
//! `Column` and `Row` keep their raw-flexbox defaults (no gap, no
//! padding, frames aligned), so nothing existing moves.

mod control_size;
mod grid;
mod inset;
mod page;
mod stack;

#[cfg(test)]
mod tests;

pub use control_size::{use_control_size, ControlSizeScope};
pub(crate) use grid::sharing_cell;
pub use grid::{ColumnWidth, Grid, GridCollapse, GridColumn, GridItem, GridProps};
pub use inset::{Inset, InsetProps};
pub(crate) use page::dynamic_page_title;
pub use page::{Page, PageProps, PageScroll, PageWidth};
pub use stack::{HStack, StackProps, VStack};

use crate::style::Style;
use crate::view::{Column, View, ViewNode};
use std::rc::Rc;

/// Edit the style of the node `view` mounts as. A control resolved at
/// mount (its tier) is its own node, so the edit applies to what it
/// builds. Another view that is not a node of its own (a `ThemeScope`, a
/// keyed list) is wrapped in a column first, so the edit has a node to
/// apply to.
pub(crate) fn edit_style(view: View, edit: impl Fn(&mut Style) + 'static) -> View {
    edit_style_rc(view, Rc::new(edit))
}

/// [`edit_style`], with the edit shared: a transparent rebuild host (a
/// control that swaps its tier on a theme change) applies it to every view
/// it builds.
fn edit_style_rc(view: View, edit: Rc<dyn Fn(&mut Style)>) -> View {
    let place = view.place.clone();
    match view.node {
        ViewNode::Dyn(mut dv) if dv.transparent => {
            let build = dv.builder;
            dv.builder = Rc::new(move || edit_style_rc(build(), edit.clone()));
            View {
                place,
                node: ViewNode::Dyn(dv),
            }
        }
        ViewNode::Scoped(mut sv) if sv.control.is_some() => {
            let build = std::mem::replace(&mut sv.build, Box::new(built_once));
            sv.build = Box::new(move || edit_style_rc(build(), edit));
            View {
                place,
                node: ViewNode::Scoped(sv),
            }
        }
        // It has the layout of the view in it.
        ViewNode::Element(mut el) if el.transparent => {
            let children = std::mem::take(&mut el.children).into_iter();
            el.children = children
                .map(|child| edit_style_rc(child, edit.clone()))
                .collect();
            View {
                place,
                node: ViewNode::Element(el),
            }
        }
        ViewNode::Element(mut el) => {
            edit(&mut el.style);
            View {
                place,
                node: ViewNode::Element(el),
            }
        }
        ViewNode::Dyn(mut dv) => {
            edit(&mut dv.style);
            View {
                place,
                node: ViewNode::Dyn(dv),
            }
        }
        node @ (ViewNode::Scoped(_) | ViewNode::Keyed(_) | ViewNode::Adopt(_)) => {
            let view = View { node, place: None };
            let place = view.place_of_wrapper().or(place);
            let mut wrapper: View = Column::new().child(view).into();
            wrapper.place = place;
            edit_style_rc(wrapper, edit)
        }
    }
}

fn built_once() -> View {
    unreachable!("a scoped view is built once")
}

/// Mark a container built by a primitive: it aligns its controls' visible
/// edges.
pub(crate) fn aligning_visible_edges(view: View) -> View {
    edit_style(view, |s| s.semantics_mut().alignment_rects = true)
}
