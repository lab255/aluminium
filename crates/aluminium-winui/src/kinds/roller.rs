//! Scrolling for a view of ours that draws only what shows: WinUI's `ScrollViewer`,
//! for the wheel, a finger, and the bars. It lies over the view, and what it scrolls
//! is empty and has the size of the whole content.
//!
//! **Where the view is** is what the view itself knows, and the `ScrollViewer`
//! follows: after each change it is [`put`](Roller::put) to the place that the content
//! has by then. What the user scrolls comes the other way, as the distance from where
//! it was last ([`hear`](Roller::hear)): so it counts from what they see, also when
//! the content grows or is cut while they scroll. And a place far down in a long
//! content is never one of XAML's, in which there would be no single pixels any more.

use std::cell::Cell;
use std::time::{Duration, Instant};

use windows_core::Interface;

use super::Tell;
use crate::bindings::*;
use crate::xaml::Result;

/// What the pointer finds though nothing is there to see.
pub(super) const CLEAR: Color = Color {
    a: 0,
    r: 0,
    g: 0,
    b: 0,
};

/// The places of the `ScrollViewer` are no more exact than this, in points.
const NEAR: f64 = 1.0;

/// How much of the view one notch of the wheel scrolls in a `ScrollViewer`.
const NOTCH: f64 = 0.15;

/// What one turn of the wheel began is done after this.
const REST: Duration = Duration::from_millis(500);

pub(super) struct Roller {
    pub view: ScrollViewer,
    /// What is scrolled.
    pub empty: Canvas,
    /// The size of that.
    whole: Cell<(f64, f64)>,
    /// Where the `ScrollViewer` was when it was last looked at.
    at: Cell<f64>,
    /// Where it was sent, and did not go at once.
    sent: Cell<Option<f64>>,
    /// The same of the way sideways, for a view that goes it ([`go_across`](Self::go_across)).
    at_x: Cell<f64>,
    sent_x: Cell<Option<f64>>,
    /// The end of its way, as it was when the user began to scroll.
    end: Cell<f64>,
    /// The user is scrolling.
    is_moving: Cell<bool>,
    /// Where the wheel over something that lies over it sends it, until it is there:
    /// sideways or not ([`turn`](Self::turn)).
    aim: Cell<Option<(bool, f64)>>,
    /// Since when the way it goes counts for nothing.
    over: Cell<Option<Instant>>,
    /// It is being put somewhere now: what XAML says of it is nothing the user did.
    is_busy: Cell<bool>,
}

/// What the user scrolled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Rolled {
    /// To an end of the content, also if the `ScrollViewer` is not where the view is.
    Start,
    End,
    /// Down by so many points, or up.
    By(f64),
}

impl Roller {
    pub fn new(tell: &Tell) -> Result<Self> {
        let view = tell.control::<ScrollViewer>()?;
        let empty = Canvas::new()?;
        let clear: Brush = SolidColorBrush::CreateInstanceWithColor(CLEAR)?.cast()?;
        empty.cast::<IPanel>()?.SetBackground(&clear)?;
        let place = empty.cast::<IFrameworkElement>()?;
        place.SetHorizontalAlignment(HorizontalAlignment::Left)?;
        place.SetVerticalAlignment(VerticalAlignment::Top)?;
        // The panel has the focus and the name; this is a part of it.
        view.cast::<IUIElement>()?.SetIsTabStop(false)?;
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
            at_x: Cell::default(),
            sent_x: Cell::default(),
            end: Cell::default(),
            is_moving: Cell::default(),
            aim: Cell::default(),
            over: Cell::default(),
            is_busy: Cell::default(),
        })
    }

    /// The view goes sideways too.
    pub fn go_across(&self) -> Result<()> {
        let scroll = self.view.cast::<IScrollViewer>()?;
        scroll.SetHorizontalScrollBarVisibility(ScrollBarVisibility::Auto)
    }

    /// It says that its view changed.
    pub fn saw(&self, args: &ScrollViewerViewChangedEventArgs) {
        self.is_moving.set(args.IsIntermediate().unwrap_or(false));
        if !self.is_moving.get() {
            self.aim.set(None);
        }
    }

    pub fn is_busy(&self) -> bool {
        self.is_busy.get()
    }

    /// The user has it in hand.
    pub fn is_moving(&self) -> bool {
        self.is_moving.get()
    }

    /// Something else scrolls now: what the wheel began is over.
    pub fn take_over(&self) {
        self.is_moving.set(false);
    }

    /// What the wheel began is over for the view, which something else scrolls now. The
    /// `ScrollViewer` goes its way to the end and is put to the view's place then. Ask
    /// [`hear`](Self::hear) first.
    pub fn stop(&self) {
        self.aim.set(None);
        if self.is_moving.get() {
            self.over.set(Some(Instant::now()));
        }
    }

    /// The user turns the wheel: that counts.
    pub fn wheel(&self) {
        self.over.set(None);
    }

    /// The wheel turned by `delta` over something that lies over it: it scrolls as far as
    /// WinUI has it go by itself. `false`: it is at that end already.
    pub fn turn(&self, delta: i32, across: bool) -> Result<bool> {
        let scroll = self.view.cast::<IScrollViewer>()?;
        let (now, page, end) = match across {
            true => (
                scroll.HorizontalOffset()?,
                scroll.ViewportWidth()?,
                scroll.ScrollableWidth()?,
            ),
            false => (
                scroll.VerticalOffset()?,
                scroll.ViewportHeight()?,
                scroll.ScrollableHeight()?,
            ),
        };
        let way = f64::from(delta) / 120.0 * NOTCH * page;
        // On from where the last turn sent it, which it may not have come to yet.
        let aim = self.aim.get().filter(|(aside, _)| *aside == across);
        let from = aim.map_or(now, |(_, to)| to);
        // To the right the wheel counts up, and down it counts down.
        let to = (if across { from + way } else { from - way }).clamp(0.0, end.max(0.0));
        if (to - now).abs() < 0.01 && aim.is_none() {
            return Ok(false);
        }
        self.wheel();
        self.aim.set(Some((across, to)));
        let (x, y) = if across {
            (Some(to), None)
        } else {
            (None, Some(to))
        };
        scroll.ChangeViewWithOptionalAnimation(x, y, None, false)?;
        Ok(true)
    }

    /// Whether there is anything to scroll to, sideways or not.
    pub fn goes(&self, across: bool) -> Result<bool> {
        let scroll = self.view.cast::<IScrollViewer>()?;
        let end = match across {
            true => scroll.ScrollableWidth()?,
            false => scroll.ScrollableHeight()?,
        };
        Ok(end > 0.5)
    }

    /// A finger over something that lies over it pulls by so much.
    pub fn pull(&self, x: f64, y: f64) -> Result<()> {
        self.go(x, y, true)
    }

    /// It goes on by so much after the finger.
    pub fn swing(&self, x: f64, y: f64) -> Result<()> {
        self.go(x, y, false)
    }

    fn go(&self, x: f64, y: f64, at_once: bool) -> Result<()> {
        let scroll = self.view.cast::<IScrollViewer>()?;
        self.over.set(None);
        self.aim.set(None);
        let to = |now: f64, by: f64, end: f64| (now + by).clamp(0.0, end.max(0.0));
        let x = to(scroll.HorizontalOffset()?, x, scroll.ScrollableWidth()?);
        let y = to(scroll.VerticalOffset()?, y, scroll.ScrollableHeight()?);
        scroll.ChangeViewWithOptionalAnimation(Some(x), Some(y), None, at_once)?;
        match at_once {
            true => self.view.cast::<IUIElement>()?.UpdateLayout(),
            false => Ok(()),
        }
    }

    /// Whether it still goes the way that is over.
    fn is_over(&self) -> bool {
        let over = (self.over.get()).is_some_and(|since| since.elapsed() < REST);
        if !over || !self.is_moving.get() {
            self.over.set(None);
        }
        over
    }

    /// What the user has scrolled since the last look.
    pub fn hear(&self) -> Result<Option<Rolled>> {
        let scroll = self.view.cast::<IScrollViewer>()?;
        let (now, was) = (scroll.VerticalOffset()?, self.at.get());
        if self.sent.get().is_some_and(|to| (to - now).abs() <= NEAR) {
            self.sent.set(None);
            self.at.set(now);
            return Ok(None);
        }
        if self.is_over() {
            self.at.set(now);
            return Ok(None);
        }
        if (now - was).abs() < 0.1 {
            return Ok(None);
        }
        self.at.set(now);
        let end = scroll.ScrollableHeight()?;
        // What came at the end while they were on the way down does not keep them from
        // it, as long as it is near.
        let was_end = self.end.get() - NEAR;
        let at_end =
            now >= end - NEAR || (now >= was_end && end - now <= scroll.ViewportHeight()?);
        if !self.is_moving.get() {
            self.end.set(end);
        }
        Ok(Some(if now <= NEAR && now < was {
            Rolled::Start
        } else if at_end && now > was {
            Rolled::End
        } else {
            Rolled::By(now - was)
        }))
    }

    /// Where the user has scrolled sideways since the last look. No content is so wide
    /// that its places would not do.
    pub fn hear_across(&self) -> Result<Option<f64>> {
        let now = self.view.cast::<IScrollViewer>()?.HorizontalOffset()?;
        let was = self.at_x.replace(now);
        if self.sent_x.get().is_some_and(|to| (to - now).abs() <= NEAR) {
            self.sent_x.set(None);
            return Ok(None);
        }
        Ok((!self.is_over() && (now - was).abs() >= 0.1).then_some(now))
    }

    /// The content has the size `whole`, and the view is at `top` of it. `None`: the
    /// user has it in hand. What is heard next is how far they go from here, and the
    /// last of it brings the two together.
    pub fn put(&self, whole: (f64, f64), top: Option<f64>) -> Result<()> {
        self.put_both(whole, None, top)
    }

    /// The same, and it is at `left` of it too.
    pub fn put_both(&self, whole: (f64, f64), left: Option<f64>, top: Option<f64>) -> Result<()> {
        let resized = self.whole.replace(whole) != whole;
        let is_at = |to: Option<f64>, at: &Cell<f64>| to.is_none_or(|to| is_near(to, at.get()));
        if !resized && is_at(top, &self.at) && is_at(left, &self.at_x) {
            return Ok(());
        }
        if self.is_busy.replace(true) {
            return Ok(());
        }
        let done = self.put_now(whole, left, top, resized);
        self.is_busy.set(false);
        done
    }

    fn put_now(
        &self,
        whole: (f64, f64),
        left: Option<f64>,
        top: Option<f64>,
        resized: bool,
    ) -> Result<()> {
        let scroll = self.view.cast::<IScrollViewer>()?;
        let ui = self.view.cast::<IUIElement>()?;
        if resized {
            let empty = self.empty.cast::<IFrameworkElement>()?;
            empty.SetWidth(whole.0)?;
            empty.SetHeight(whole.1)?;
            ui.UpdateLayout()?;
        }
        let (x, y) = (scroll.HorizontalOffset()?, scroll.VerticalOffset()?);
        let to_x = left.filter(|left| !is_near(*left, x));
        let to_y = top.filter(|top| !is_near(*top, y));
        if to_x.is_some() || to_y.is_some() {
            self.aim.set(None);
            scroll.ChangeViewWithOptionalAnimation(to_x, to_y, None, true)?;
            ui.UpdateLayout()?;
        }
        let (x, y) = (scroll.HorizontalOffset()?, scroll.VerticalOffset()?);
        self.at.set(y);
        self.at_x.set(x);
        if !self.is_moving.get() {
            self.end.set(scroll.ScrollableHeight()?);
        }
        self.sent.set(top.filter(|top| !is_near(*top, y)));
        self.sent_x.set(left.filter(|left| !is_near(*left, x)));
        Ok(())
    }
}

fn is_near(one: f64, other: f64) -> bool {
    (one - other).abs() <= NEAR
}
