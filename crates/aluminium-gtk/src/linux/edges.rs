//! Where a control's visible edge is inside its frame
//! (`ControlMetrics::alignment_insets`, `WidgetSnapshot::alignment_rect`).
//!
//! GTK themes put space of their own between a control's allocation and
//! what they draw: Adwaita pads a check button by 3px, so its box starts
//! 3px right of a label's text at the same x, and a scale by 12px, so its
//! trough does. The core lines up visible edges when it knows the insets,
//! so they are read from the widgets themselves, laid out: from the parts
//! that draw (the box and its label, the trough and the knob's ends), in
//! whatever theme and size class applies. [`metrics`](super::metrics)
//! reads them from prototypes, the driver from the control on screen.
//!
//! **Only the left and right edges.** The space above and below a control's
//! drawing takes pointer input (a scale's is 12px a side). Reported, it
//! would let a row be that much shorter than the control, whose frame would
//! then lie over the rows above and below and take their clicks. So the
//! top and bottom insets are zero, and the frame's height is what counts.

use super::native::Native;
use aluminium_core::protocol::Rect;
use aluminium_core::Edges;
use gtk4::prelude::*;

/// `widget`'s margin, border and padding together on the left and right: a
/// GTK widget's own coordinates (and width) start inside them, its
/// allocation outside.
fn box_sides(widget: &gtk4::Widget) -> (f32, f32) {
    // `GtkStyleContext` is deprecated, but it is the only way to read a
    // widget's computed boxes.
    #[allow(deprecated)]
    let style = widget.style_context();
    #[allow(deprecated)]
    let (m, b, p) = (style.margin(), style.border(), style.padding());
    (
        f32::from(m.left() + b.left() + p.left()),
        f32::from(m.right() + b.right() + p.right()),
    )
}

/// The first widget under `root` with CSS name `name`.
fn find(root: &gtk4::Widget, name: &str) -> Option<gtk4::Widget> {
    let mut child = root.first_child();
    while let Some(widget) = child {
        if widget.css_name() == name {
            return Some(widget);
        }
        if let Some(found) = find(&widget, name) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

/// The insets of the span `from..to` (in `root`'s own coordinates) inside
/// `root`'s allocation.
fn inside(root: &gtk4::Widget, from: f32, to: f32) -> Edges {
    let (left, right) = box_sides(root);
    Edges {
        left: (from + left).max(0.0),
        right: (root.width() as f32 + right - to).max(0.0),
        ..Edges::default()
    }
}

/// A check or radio button's: from its box to the end of its label.
pub(super) fn check(check: &gtk4::CheckButton) -> Option<Edges> {
    let root: &gtk4::Widget = check.upcast_ref();
    let mut span: Option<(f32, f32)> = None;
    let mut child = root.first_child();
    while let Some(part) = child {
        child = part.next_sibling();
        // Its own flag: a prototype's window is never shown.
        if !part.get_visible() {
            continue;
        }
        let bounds = part.compute_bounds(root)?;
        let (from, to) = (bounds.x(), bounds.x() + bounds.width());
        span = Some(span.map_or((from, to), |(a, b)| (a.min(from), b.max(to))));
    }
    let (from, to) = span?;
    Some(inside(root, from, to))
}

/// A scale's: its trough, or the knob at the end of its travel where that
/// reaches further.
pub(super) fn scale(scale: &gtk4::Scale) -> Option<Edges> {
    let root: &gtk4::Widget = scale.upcast_ref();
    let trough = find(root, "trough")?;
    let bounds = trough.compute_bounds(root)?;
    let (mut from, mut to) = (bounds.x(), bounds.x() + bounds.width());
    if let Some(knob) = find(&trough, "slider") {
        // The knob travels the trough's content box, its margin included:
        // a negative one lets it out past the ends.
        #[allow(deprecated)]
        let margin = knob.style_context().margin();
        let start = trough.compute_point(root, &gtk4::graphene::Point::new(0.0, 0.0))?;
        let end = start.x() + trough.width() as f32;
        from = from.min(start.x() + f32::from(margin.left()));
        to = to.max(end - f32::from(margin.right()));
    }
    Some(inside(root, from, to))
}

/// Any other control's: its border box, so only a CSS margin counts.
pub(super) fn border_box(widget: &gtk4::Widget) -> Option<Edges> {
    let bounds = widget.compute_bounds(widget)?;
    Some(inside(widget, bounds.x(), bounds.x() + bounds.width()))
}

/// The visible bounds of the control on screen, in the space of `frame`
/// (its frame): what `alignment_insets` describe. `None` before GTK has laid
/// it out.
pub(super) fn visible_rect(native: &Native, frame: Rect) -> Option<Rect> {
    // Where the control is in its frame, for one centred in a wrapper.
    let mut placed = Rect::new(0.0, 0.0, frame.width, frame.height);
    let insets = match native {
        Native::Label(_) => {
            let padding = f32::from(super::css::LABEL_PADDING_X);
            Edges {
                left: padding,
                right: padding,
                ..Edges::default()
            }
        }
        Native::Check { check: button, .. } => check(button)?,
        Native::Radio { canvas, rows, .. } => {
            // The rows are as wide as their text: the group's right edge is
            // its widest row's.
            let mut widest = 0.0f32;
            let mut insets = Edges::default();
            for (row, _) in rows {
                let at = canvas.frame_of(row)?;
                if at.width > widest {
                    widest = at.width;
                    insets = check(row)?;
                }
            }
            placed.width = widest;
            insets
        }
        Native::Scale {
            wrapper, scale: s, ..
        } => {
            placed = wrapper.frame_of(s)?;
            scale(s)?
        }
        Native::Switch { wrapper, switch } => {
            placed = wrapper.frame_of(switch)?;
            border_box(switch.upcast_ref())?
        }
        Native::Surface { .. }
        | Native::Scroll { .. }
        | Native::Split(_)
        | Native::Placeholder(_) => Edges::default(),
        other => border_box(&other.root())?,
    };
    Some(Rect::new(
        frame.x + placed.x + insets.left,
        frame.y,
        (placed.width - insets.left - insets.right).max(0.0),
        frame.height,
    ))
}
