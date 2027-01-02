//! `Scroll`: WinUI's `ScrollViewer` round a `Canvas`, on which the core places
//! the content.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::protocol::{least_scroll, Prop, ScrollBars};
use windows_core::Interface;

use super::{Control, Made, Read, Tell};
use crate::bindings::*;
use crate::xaml::Result;

pub struct Scroll {
    view: ScrollViewer,
    canvas: Canvas,
    /// As the app asked for them.
    bars: Cell<ScrollBars>,
}

pub fn make(tell: Tell) -> Result<Made<Scroll>> {
    let view = tell.control::<ScrollViewer>()?;
    let canvas = Canvas::new()?;
    view.cast::<IUIElement>()?.SetIsTabStop(false)?;
    // Down only, as the core's layout has it. The bar comes over the content.
    let bars = view.cast::<IScrollViewer>()?;
    bars.SetHorizontalScrollBarVisibility(ScrollBarVisibility::Disabled)?;
    bars.SetHorizontalScrollMode(ScrollMode::Disabled)?;
    bars.SetVerticalScrollBarVisibility(ScrollBarVisibility::Auto)?;
    // Else it is in the middle of a view that is larger, as WinUI has it.
    let place = canvas.cast::<IFrameworkElement>()?;
    place.SetHorizontalAlignment(HorizontalAlignment::Left)?;
    place.SetVerticalAlignment(VerticalAlignment::Top)?;
    view.cast::<IContentControl>()?.SetContent(&canvas)?;
    Ok(Made {
        events: Vec::new(),
        kind: Rc::new(Scroll {
            view,
            canvas,
            bars: Cell::default(),
        }),
    })
}

impl Control for Scroll {
    fn element(&self) -> Result<UIElement> {
        self.view.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            // Only bars over the content: `Classic` is `Auto` then, as the
            // capabilities say.
            Prop::ScrollBars(bars) => {
                self.bars.set(bars.known());
                Ok(None)
            }
            other => Ok(Some(other)),
        }
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            scroll_bars: Some(self.bars.get()),
            ..Read::default()
        })
    }

    fn children(&self) -> Result<Option<UIElementCollection>> {
        self.canvas.cast::<IPanel>()?.Children().map(Some)
    }

    fn as_scroll(&self) -> Option<&Scroll> {
        Some(self)
    }
}

impl Scroll {
    /// How large the content is, in points.
    pub fn set_content_size(&self, width: f32, height: f32) -> Result<()> {
        let canvas = self.canvas.cast::<IFrameworkElement>()?;
        canvas.SetWidth(f64::from(width.max(0.0)))?;
        canvas.SetHeight(f64::from(height.max(0.0)))
    }

    /// How far down it is scrolled, in points.
    pub fn offset(&self) -> Result<f32> {
        Ok(self.view.cast::<IScrollViewer>()?.VerticalOffset()? as f32)
    }

    /// Show what lies at `start`, `extent` high, with the least movement.
    /// Returns the offset then: XAML may refuse.
    pub fn show(&self, start: f32, extent: f32) -> Result<f32> {
        // The frames of the batch count from here on.
        self.view.cast::<IUIElement>()?.UpdateLayout()?;
        let view = self.view.cast::<IScrollViewer>()?;
        let (now, page) = (view.VerticalOffset()? as f32, view.ViewportHeight()? as f32);
        let to = least_scroll(now, page, start, extent, view.ExtentHeight()? as f32);
        let goes = to != now
            && view.ChangeViewWithOptionalAnimation(None, Some(f64::from(to)), None, true)?;
        Ok(if goes { to } else { now })
    }
}
