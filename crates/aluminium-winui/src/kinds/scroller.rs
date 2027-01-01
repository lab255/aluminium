//! WinUI's `ScrollViewer` for a view that places what it shows itself: for the
//! wheel, a finger, and the bars. What it scrolls is empty, and has the size of
//! the whole.
//!
//! **Where the view is** is what the view knows, and the `ScrollViewer` follows:
//! after each change it is put to the place that the content has by then. What the
//! user scrolls comes the other way, as the distance from where it was last: so it
//! counts from what they see, also when something is added or cut while they scroll.

use std::cell::Cell;

use windows_core::Interface;

use super::Tell;
use crate::bindings::*;
use crate::xaml::Result;

/// What the pointer finds though nothing is there to see.
const CLEAR: Color = Color {
    a: 0,
    r: 0,
    g: 0,
    b: 0,
};

/// The places of the `ScrollViewer` are no more exact than this, in points.
pub(super) const NEAR: f64 = 1.0;

pub(super) struct Scroller {
    pub view: ScrollViewer,
    /// What is scrolled. It takes the pointer.
    pub empty: Canvas,
    /// The size of what is scrolled.
    whole: Cell<(f64, f64)>,
    /// Where the `ScrollViewer` was when it was last looked at.
    at: Cell<f64>,
    /// Where it was sent, and did not go at once.
    sent: Cell<Option<f64>>,
    /// The end of its way, as it was when the user began to scroll.
    end: Cell<f64>,
    /// The user is scrolling.
    is_moving: Cell<bool>,
    /// We change the view now: what XAML says of it is nothing the user did.
    is_busy: Cell<bool>,
}

/// What the user scrolled down or up.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Heard {
    /// To the start, or the end: the content's own, also if it is not where the
    /// `ScrollViewer` has it.
    Start,
    End,
    By(f64),
}

impl Scroller {
    pub fn new(tell: &Tell) -> Result<Self> {
        let view = tell.control::<ScrollViewer>()?;
        let empty = Canvas::new()?;
        let clear: Brush = SolidColorBrush::CreateInstanceWithColor(CLEAR)?.cast()?;
        empty.cast::<IPanel>()?.SetBackground(&clear)?;
        let place = empty.cast::<IFrameworkElement>()?;
        place.SetHorizontalAlignment(HorizontalAlignment::Left)?;
        place.SetVerticalAlignment(VerticalAlignment::Top)?;
        // The view has the focus and the name; this is a part of it.
        let ui = view.cast::<IUIElement>()?;
        ui.SetIsTabStop(false)?;
        let object = view.cast::<DependencyObject>()?;
        AutomationProperties::SetAccessibilityView(&object, AccessibilityView::Raw)?;
        view.cast::<IScrollViewer>()?
            .SetVerticalScrollBarVisibility(ScrollBarVisibility::Auto)?;
        view.cast::<IContentControl>()?.SetContent(&empty)?;
        Ok(Self {
            view,
            empty,
            whole: Cell::default(),
            at: Cell::default(),
            sent: Cell::default(),
            end: Cell::default(),
            is_moving: Cell::default(),
            is_busy: Cell::default(),
        })
    }

    pub fn bars(&self) -> Result<IScrollViewer> {
        self.view.cast()
    }

    /// Whether the content can be scrolled sideways.
    pub fn set_sideways(&self, on: bool) -> Result<()> {
        let (bar, mode) = match on {
            false => (ScrollBarVisibility::Disabled, ScrollMode::Disabled),
            true => (ScrollBarVisibility::Auto, ScrollMode::Auto),
        };
        let bars = self.bars()?;
        bars.SetHorizontalScrollBarVisibility(bar)?;
        bars.SetHorizontalScrollMode(mode)
    }

    /// Whether a handler is called from inside a change of ours.
    pub fn is_busy(&self) -> bool {
        self.is_busy.get()
    }

    pub fn is_moving(&self) -> bool {
        self.is_moving.get()
    }

    /// From `ViewChanged`: whether more of what the user does is to come.
    pub fn set_moving(&self, moving: bool) {
        self.is_moving.set(moving);
    }

    /// What the user has scrolled since the last look.
    pub fn hear(&self) -> Result<Option<Heard>> {
        let scroll = self.bars()?;
        let (now, was) = (scroll.VerticalOffset()?, self.at.get());
        if self.sent.get().is_some_and(|to| (to - now).abs() <= NEAR) {
            self.sent.set(None);
            self.at.set(now);
            return Ok(None);
        }
        if (now - was).abs() < 0.1 {
            return Ok(None);
        }
        self.at.set(now);
        let end = scroll.ScrollableHeight()?;
        // What came while they were on the way down does not keep them from the
        // end, as long as it is near.
        let was_end = self.end.get() - NEAR;
        let at_end =
            now >= end - NEAR || (now >= was_end && end - now <= scroll.ViewportHeight()?);
        if !self.is_moving.get() {
            self.end.set(end);
        }
        Ok(Some(if now <= NEAR && now < was {
            Heard::Start
        } else if at_end && now > was {
            Heard::End
        } else {
            Heard::By(now - was)
        }))
    }

    /// Put the `ScrollViewer` where the content is: `whole` is its size, and `top`
    /// what of it is at the top of the view. `None`: the user has it in hand.
    pub fn follow(&self, whole: (f64, f64), top: Option<f64>) -> Result<()> {
        let resized = self.whole.replace(whole) != whole;
        if !resized && top.is_none_or(|top| (top - self.at.get()).abs() <= NEAR) {
            return Ok(());
        }
        if self.is_busy.replace(true) {
            return Ok(());
        }
        let done = self.follow_now(whole, top, resized);
        self.is_busy.set(false);
        done
    }

    fn follow_now(&self, whole: (f64, f64), top: Option<f64>, resized: bool) -> Result<()> {
        let scroll = self.bars()?;
        let ui = self.view.cast::<IUIElement>()?;
        if resized {
            let empty = self.empty.cast::<IFrameworkElement>()?;
            empty.SetWidth(whole.0)?;
            empty.SetHeight(whole.1)?;
            ui.UpdateLayout()?;
        }
        let now = scroll.VerticalOffset()?;
        if let Some(top) = top.filter(|top| (now - top).abs() > NEAR) {
            scroll.ChangeViewWithOptionalAnimation(None, Some(top), None, true)?;
            ui.UpdateLayout()?;
        }
        let now = scroll.VerticalOffset()?;
        self.at.set(now);
        if !self.is_moving.get() {
            self.end.set(scroll.ScrollableHeight()?);
        }
        self.sent.set(top.filter(|top| (now - top).abs() > NEAR));
        Ok(())
    }

    pub fn go_sideways(&self, to: f64) -> Result<()> {
        let scroll = self.bars()?;
        let to = to.clamp(0.0, scroll.ScrollableWidth()?);
        scroll.ChangeViewWithOptionalAnimation(Some(to), None, None, true)?;
        // Else the next step goes on from where this one did.
        self.view.cast::<IUIElement>()?.UpdateLayout()
    }
}
