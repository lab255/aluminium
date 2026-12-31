//! The UI Automation Scroll pattern of an overlay scroll view (R5-W12).
//!
//! A classic scroll view has `WS_VSCROLL`, and Windows' own non-client
//! provider gives its window the Scroll pattern from the scroll bar. An
//! overlay scroll view (`ScrollBars::Auto` or `Overlay`, the Fluent
//! default) has no `WS_VSCROLL`, so that provider has nothing to read:
//! the view answers UIA's root-object request (`WM_GETOBJECT` with
//! `UiaRootObjectId`) with this server-side provider instead. It reports a
//! pane, and the Scroll pattern on the vertical axis (Win32 scroll views
//! scroll on one): the position and the visible share as percentages,
//! `Scroll` by a line or a page, and `SetScrollPercent`, all read from and
//! applied to the view's current scroll state on the UI thread
//! (`frames::scroll_to`). Bounds, focus and the rest come from the
//! window's host provider.

use std::rc::Rc;

use aluminium_core::protocol::{WidgetId, WidgetKind};

use super::frames::{scroll_to, snapshot_scroll};
use super::ui_thread::{on_ui, session_ref, SessionRef};
use super::uia_provider::gone;
use super::util::{key, text_variant as text};
use super::Win32Content;

use windows::core::{implement, IUnknown, IUnknownImpl, Interface, Result, BOOL};
use windows::Win32::Foundation::{E_INVALIDARG, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, IScrollProvider,
    IScrollProvider_Impl, ProviderOptions, ProviderOptions_ServerSideProvider,
    ProviderOptions_UseComThreading, ScrollAmount, ScrollAmount_LargeDecrement,
    ScrollAmount_LargeIncrement, ScrollAmount_NoAmount, ScrollAmount_SmallDecrement,
    ScrollAmount_SmallIncrement, UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId,
    UIA_NamePropertyId, UIA_PaneControlTypeId, UIA_ScrollPatternId, UIA_ScrollPatternNoScroll,
    UiaHostProviderFromHwnd, UiaReturnRawElementProvider, UiaRootObjectId, UIA_E_ELEMENTNOTENABLED,
    UIA_E_INVALIDOPERATION, UIA_PATTERN_ID, UIA_PROPERTY_ID,
};

/// An overlay scroll view's provider. It holds plain data; each call reads
/// the view on the UI thread (`ui_thread.rs`).
#[implement(IRawElementProviderSimple, IScrollProvider, Agile = false)]
struct ScrollProvider {
    hwnd: isize,
    session: SessionRef<Win32Content>,
}

/// A scroll view's state as UIA reports it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Position {
    /// The offset from the top, pixels.
    pub(super) offset: i32,
    /// A line and a page (the viewport), pixels.
    pub(super) line: i32,
    pub(super) page: i32,
    /// The furthest offset, pixels; 0 when the content fits.
    pub(super) max: i32,
}

impl Position {
    pub(super) fn scrollable(self) -> bool {
        self.max > 0
    }

    /// `VerticalScrollPercent`: 0 at the top, 100 at the bottom, or
    /// `UIA_ScrollPatternNoScroll` when the content fits.
    pub(super) fn percent(self) -> f64 {
        if self.scrollable() {
            100.0 * self.offset as f64 / self.max as f64
        } else {
            UIA_ScrollPatternNoScroll
        }
    }

    /// `VerticalViewSize`: the visible share of the content, percent.
    pub(super) fn view_size(self) -> f64 {
        let total = self.page + self.max;
        if total <= 0 {
            100.0
        } else {
            100.0 * self.page as f64 / total as f64
        }
    }

    /// The offset `Scroll` reaches with `amount`.
    pub(super) fn scrolled(self, amount: ScrollAmount) -> Option<i32> {
        let to = match amount {
            a if a == ScrollAmount_NoAmount => return Some(self.offset),
            a if a == ScrollAmount_SmallDecrement => self.offset - self.line,
            a if a == ScrollAmount_SmallIncrement => self.offset + self.line,
            a if a == ScrollAmount_LargeDecrement => self.offset - self.page,
            a if a == ScrollAmount_LargeIncrement => self.offset + self.page,
            _ => return None,
        };
        Some(to.clamp(0, self.max))
    }

    /// The offset `SetScrollPercent` reaches with `percent` (0 to 100).
    pub(super) fn at_percent(self, percent: f64) -> i32 {
        ((percent / 100.0) * self.max as f64).round() as i32
    }
}

fn position(shared: &Rc<Win32Content>, id: WidgetId) -> Option<Position> {
    let (offset, line, page, max) = snapshot_scroll(shared, id)?;
    Some(Position {
        offset,
        line,
        page,
        max,
    })
}

/// The scroll view behind `hwnd`, if it is one.
fn scroll_id(shared: &Win32Content, hwnd: HWND) -> Option<WidgetId> {
    let st = shared.state.try_borrow().ok()?;
    let id = *st.content.widget_ids.get(&key(hwnd))?;
    (st.content.widgets.get(&id.0)?.kind == WidgetKind::Scroll).then_some(id)
}

impl ScrollProvider {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// Run `f` with the view on the UI thread: `Err` if the window or the
    /// session is gone, or the view is not a scroll view now.
    fn with_view<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Rc<Win32Content>, WidgetId) -> Option<T> + Send + 'static,
    ) -> Result<T> {
        let hwnd = self.hwnd;
        on_ui(self.session, self.hwnd(), move |shared| {
            let id = scroll_id(shared, HWND(hwnd as *mut _))?;
            f(shared, id)
        })
        .flatten()
        .ok_or_else(gone)
    }

    fn position(&self) -> Result<Position> {
        self.with_view(position)
    }

    /// Scroll to `to` (pixels) on the UI thread.
    fn scroll_to(&self, to: i32) -> Result<()> {
        let done = self.with_view(move |shared, id| {
            // Behind a dialog nothing scrolls.
            let reached = !super::overlay_scroll::covered(shared, id);
            if reached {
                scroll_to(shared, id, to);
            }
            Some(reached)
        })?;
        match done {
            true => Ok(()),
            false => Err(windows::core::HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into()),
        }
    }
}

impl IRawElementProviderSimple_Impl for ScrollProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        if pattern == UIA_ScrollPatternId {
            let scroll: IScrollProvider = self.to_interface();
            return scroll.cast();
        }
        Err(windows::core::Error::empty())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let (label, identifier) = self.with_view(|shared, id| {
            let st = shared.state.try_borrow().ok()?;
            let w = st.content.widgets.get(&id.0)?;
            Some((w.a11y.label.clone(), w.a11y.identifier.clone()))
        })?;
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(UIA_PaneControlTypeId.0),
            p if p == UIA_NamePropertyId => text(&label),
            p if p == UIA_AutomationIdPropertyId => text(&identifier),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(self.hwnd()) }
    }
}

/// The error for a horizontal request: Win32 scroll views scroll
/// vertically only.
fn no_horizontal() -> windows::core::Error {
    windows::core::HRESULT(UIA_E_INVALIDOPERATION as i32).into()
}

impl IScrollProvider_Impl for ScrollProvider_Impl {
    fn Scroll(&self, horizontal: ScrollAmount, vertical: ScrollAmount) -> Result<()> {
        if horizontal != ScrollAmount_NoAmount {
            return Err(no_horizontal());
        }
        let p = self.position()?;
        if !p.scrollable() && vertical != ScrollAmount_NoAmount {
            return Err(no_horizontal());
        }
        let to = p
            .scrolled(vertical)
            .ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
        self.scroll_to(to)
    }
    fn SetScrollPercent(&self, horizontal: f64, vertical: f64) -> Result<()> {
        if horizontal != UIA_ScrollPatternNoScroll {
            return Err(no_horizontal());
        }
        if vertical == UIA_ScrollPatternNoScroll {
            return Ok(());
        }
        if !(0.0..=100.0).contains(&vertical) {
            return Err(E_INVALIDARG.into());
        }
        let p = self.position()?;
        if !p.scrollable() {
            return Err(no_horizontal());
        }
        self.scroll_to(p.at_percent(vertical))
    }
    fn HorizontalScrollPercent(&self) -> Result<f64> {
        Ok(UIA_ScrollPatternNoScroll)
    }
    fn VerticalScrollPercent(&self) -> Result<f64> {
        Ok(self.position()?.percent())
    }
    fn HorizontalViewSize(&self) -> Result<f64> {
        Ok(100.0)
    }
    fn VerticalViewSize(&self) -> Result<f64> {
        Ok(self.position()?.view_size())
    }
    fn HorizontallyScrollable(&self) -> Result<BOOL> {
        Ok(false.into())
    }
    fn VerticallyScrollable(&self) -> Result<BOOL> {
        Ok(self.position()?.scrollable().into())
    }
}

/// Whether `hwnd` is a scroll view with overlay bars, served by this
/// provider (a classic one has Windows' own).
pub(super) fn is_overlay_scroll(shared: &Win32Content, hwnd: HWND) -> bool {
    let st = shared.state.borrow();
    st.content
        .widget_ids
        .get(&key(hwnd))
        .and_then(|id| st.content.widgets.get(&id.0))
        .is_some_and(|w| w.kind == WidgetKind::Scroll && !w.classic_bars)
}

/// Answer `WM_GETOBJECT` for an overlay scroll view: its provider for
/// UIA's root-object request, `None` for any other object.
pub(super) fn get_object(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId || !is_overlay_scroll(shared, hwnd) {
        return None;
    }
    let provider: IRawElementProviderSimple = ScrollProvider {
        hwnd: hwnd.0 as isize,
        session: session_ref(shared),
    }
    .into();
    // SAFETY: the documented reply to WM_GETOBJECT for UiaRootObjectId.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(offset: i32) -> Position {
        Position {
            offset,
            line: 10,
            page: 100,
            max: 300,
        }
    }

    #[test]
    fn percentages_follow_the_offset_and_the_visible_share() {
        assert_eq!(at(0).percent(), 0.0);
        assert_eq!(at(150).percent(), 50.0);
        assert_eq!(at(300).percent(), 100.0);
        assert_eq!(at(0).view_size(), 25.0);
        let fits = Position { max: 0, ..at(0) };
        assert_eq!(fits.percent(), UIA_ScrollPatternNoScroll);
        assert_eq!(fits.view_size(), 100.0);
    }

    #[test]
    fn scroll_amounts_move_by_a_line_or_a_page_within_the_range() {
        assert_eq!(at(50).scrolled(ScrollAmount_SmallIncrement), Some(60));
        assert_eq!(at(50).scrolled(ScrollAmount_LargeIncrement), Some(150));
        assert_eq!(at(50).scrolled(ScrollAmount_LargeDecrement), Some(0));
        assert_eq!(at(250).scrolled(ScrollAmount_LargeIncrement), Some(300));
        assert_eq!(at(50).scrolled(ScrollAmount_NoAmount), Some(50));
        assert_eq!(at(0).at_percent(50.0), 150);
    }
}
