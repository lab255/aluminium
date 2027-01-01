//! The focus ring of a surface, where the core has it (`UiCore::focus_ring`)
//! and as the theme has it. XAML's own would go round the element's frame
//! only, and round its corners only if the element cut its shadow with them.

use std::cell::RefCell;

use aluminium_core::protocol::{CornerRadii, Rect, Rgba};
use aluminium_core::theme::{Band, FocusRingBands};
use windows_core::Interface;

use super::outline::drawn_radii;
use super::surface::{all_round, brush, corners};
use crate::bindings::*;
use crate::xaml::Result;

/// A ring: its place in the widget, and its two strokes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ring {
    pub frame: Rect,
    pub radii: CornerRadii,
    pub bands: FocusRingBands,
    pub outer: Rgba,
    pub inner: Rgba,
}

/// The strokes in a panel, over all else in it, as long as there is a ring.
#[derive(Default)]
pub(super) struct Strokes(RefCell<Vec<Border>>);

impl Strokes {
    pub fn show(&self, on: &Panel, ring: Option<Ring>) -> Result<()> {
        let list = on.cast::<IPanel>()?.Children()?;
        for _ in self.0.take() {
            list.RemoveAtEnd()?;
        }
        let Some(ring) = ring else {
            return Ok(());
        };
        let keyline = ring.bands.keyline.map(|band| (band, ring.inner));
        for (band, color) in [(ring.bands.ring, ring.outer)].into_iter().chain(keyline) {
            let stroke = stroke(band, &ring, color)?;
            list.Append(&stroke.cast::<UIElement>()?)?;
            self.0.borrow_mut().push(stroke);
        }
        Ok(())
    }
}

fn stroke(band: Band, ring: &Ring, color: Rgba) -> Result<Border> {
    let (frame, by) = (ring.frame, band.outer);
    let border = Border::new()?;
    let look = border.cast::<IBorder>()?;
    look.SetBorderBrush(&brush(color)?)?;
    look.SetBorderThickness(all_round(band.width()))?;
    let radii = ring.radii.fitted(frame.width, frame.height).inset(by);
    look.SetCornerRadius(corners(drawn_radii(radii, band.width())))?;
    let place = border.cast::<IFrameworkElement>()?;
    place.SetHorizontalAlignment(HorizontalAlignment::Left)?;
    place.SetVerticalAlignment(VerticalAlignment::Top)?;
    place.SetWidth((frame.width - 2.0 * by).max(0.0).into())?;
    place.SetHeight((frame.height - 2.0 * by).max(0.0).into())?;
    place.SetMargin(Thickness {
        left: (frame.x + by).into(),
        top: (frame.y + by).into(),
        right: 0.0,
        bottom: 0.0,
    })?;
    border.cast::<IUIElement>()?.SetIsHitTestVisible(false)?;
    Ok(border)
}
