//! A text that a panel of ours draws itself, for assistive technology: all of it, what
//! of it is in view and where, what is selected, and its scrolling.
//!
//! How ranges move in the text is `aluminium_windows::text_ranges`, as for a cell grid
//! of the Win32 backend. A range keeps its ends as places in the text, so it stays on it
//! while lines come and go.
#![allow(non_snake_case)]

use std::cell::Cell;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::TextPoint;
use aluminium_windows::text_ranges::{RangeText, TextLines, Unit};
use windows_core::{
    implement_decl, interface_decl, Array, Error, IInspectable, IUnknown, Interface, Ref, HRESULT,
    HSTRING,
};
use windows_reference::IReference;

use super::patterns::{known_peer, INVALID_ARGUMENT, INVALID_OPERATION};
use super::{Peer, Peer_Impl, NOT_ENABLED};
use crate::bindings::*;
use crate::xaml::local::OneThread;
use crate::xaml::Result;

/// `UIA_E_ELEMENTNOTAVAILABLE`.
pub(crate) const GONE: HRESULT = HRESULT(0x8004_0201_u32 as i32);
/// `XAML_E_NOT_SUPPORTED`: how XAML is told that an attribute of a text is not known.
const NOT_KNOWN: HRESULT = HRESULT(0x8013_1515_u32 as i32);
/// `UIA_IsReadOnlyAttributeId`.
const IS_READ_ONLY: i32 = 40015;
/// `UIA_ScrollPatternNoScroll`.
const NO_SCROLL: f64 = -1.0;

/// Two places in a text, in any order.
pub(crate) type Ends = (TextPoint, TextPoint);
pub(crate) type Text<'a> = RangeText<&'a dyn TextLines>;

/// A text that is drawn by the panel and only to read. Places on the panel are in
/// points, from its upper left.
pub(crate) trait Reads {
    /// Do `what` with the whole text.
    fn with(&self, what: &mut dyn FnMut(&Text<'_>));
    /// What of it is in view.
    fn in_view(&self) -> Ends;
    /// The character at `point`, or the nearest.
    fn at(&self, point: Point) -> Result<TextPoint>;
    /// Where the text between `ends` is, as far as it is in view: one for each row.
    fn places(&self, ends: Ends) -> Result<Vec<Rect>>;
    fn select(&self, ends: Ends) -> Result<()>;
    /// Scroll to have the first of `ends` at the top, or the last of them at the
    /// bottom.
    fn bring(&self, ends: Ends, to_top: bool) -> Result<()>;
    /// How far it is scrolled: across and down.
    fn ways(&self) -> Result<[Way; 2]>;
    fn go(&self, across: Go, down: Go) -> Result<()>;
    /// Whether the user can scroll it and select in it.
    fn is_enabled(&self) -> bool;
    /// What draws it.
    fn element(&self) -> Result<UIElement>;
}

/// How far something is scrolled in one direction, in a unit of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Way {
    pub at: f64,
    /// Where it ends; 0 if there is no way to go.
    pub end: f64,
    /// What is in view.
    pub page: f64,
}

/// Where to scroll.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Go {
    Stay,
    /// A step or a page, to the end or back.
    By {
        page: bool,
        back: bool,
    },
    /// A part of the way, from 0 to 1.
    To(f64),
}

/// What `what` finds in the text.
pub(super) fn read<T>(text: &dyn Reads, what: impl FnOnce(&Text<'_>) -> T) -> Result<T> {
    let (mut what, mut found) = (Some(what), None);
    text.with(&mut |text| found = what.take().map(|what| what(text)));
    found.ok_or_else(|| GONE.into())
}

/// The text of the panel changed, or what is selected in it. No word of it is said for
/// that: who listens reads what they want to know.
pub(crate) fn tell_text(panel: &UIElement, text: bool, selection: bool) -> Result<()> {
    let Some(peer) = known_peer(panel).filter(|_| text || selection) else {
        return Ok(());
    };
    if text {
        peer.RaiseAutomationEvent(AutomationEvents::TextPatternOnTextChanged)?;
    }
    if selection {
        peer.RaiseAutomationEvent(AutomationEvents::TextPatternOnTextSelectionChanged)?;
    }
    Ok(())
}

// --- places ---------------------------------------------------------------------------

/// From the panel to the content of its window, where places are given and taken in
/// pixels. XAML makes places on the screen of them, and back.
struct Content {
    origin: Point,
    scale: f32,
}

impl Content {
    fn of(element: &UIElement) -> Result<Self> {
        let ui = element.cast::<IUIElement>()?;
        Ok(Self {
            origin: ui
                .TransformToVisual(None)?
                .TransformPoint(Point::default())?,
            scale: ui.XamlRoot()?.RasterizationScale()? as f32,
        })
    }

    /// Left, top, width and height.
    fn pixels(&self, at: &Rect) -> [f64; 4] {
        let (x, y) = (at.x + self.origin.x, at.y + self.origin.y);
        [x, y, at.width, at.height].map(|points| f64::from(points * self.scale))
    }

    fn point(&self, at: &Point) -> Point {
        Point {
            x: at.x / self.scale - self.origin.x,
            y: at.y / self.scale - self.origin.y,
        }
    }
}

// --- the text ------------------------------------------------------------------------

impl Peer {
    fn reads(&self) -> Result<Rc<dyn Reads>> {
        self.parts.get().reads().ok_or_else(|| GONE.into())
    }
}

impl Peer_Impl {
    fn range(&self, ends: Ends) -> Result<ITextRangeProvider> {
        // SAFETY: called from the object's own methods only.
        let peer = unsafe { self.base.get::<AutomationPeer>() }?;
        Ok(Range::make(
            Rc::downgrade(&self.reads()?),
            self.provider(&peer)?,
            ends,
        ))
    }
}

impl ITextProvider_Impl for Peer_Impl {
    fn DocumentRange(&self) -> Result<ITextRangeProvider> {
        self.range(read(&*self.reads()?, |text| {
            (text.point_at(0), text.point_at(text.len()))
        })?)
    }

    fn SupportedTextSelection(&self) -> Result<SupportedTextSelection> {
        Ok(SupportedTextSelection::Single)
    }

    /// Without one, the place where it would begin.
    fn GetSelection(&self) -> Result<Array<ITextRangeProvider>> {
        let ends = read(&*self.reads()?, |text| {
            let caret = text.caret_offset();
            let (from, to) = text.selected_range().unwrap_or((caret, caret));
            (text.point_at(from), text.point_at(to))
        })?;
        Ok(Array::from_slice(&[Some(self.range(ends)?)]))
    }

    fn GetVisibleRanges(&self) -> Result<Array<ITextRangeProvider>> {
        let range = self.range(self.reads()?.in_view())?;
        Ok(Array::from_slice(&[Some(range)]))
    }

    /// There is nothing in it.
    fn RangeFromChild(&self, _: Ref<IRawElementProviderSimple>) -> Result<ITextRangeProvider> {
        Err(INVALID_ARGUMENT.into())
    }

    fn RangeFromPoint(&self, screenLocation: &Point) -> Result<ITextRangeProvider> {
        let text = self.reads()?;
        let content = Content::of(&text.element()?)?;
        let at = text.at(content.point(screenLocation))?;
        self.range((at, at))
    }
}

// --- its scrolling -------------------------------------------------------------------

impl Way {
    fn is_open(&self) -> bool {
        self.end > 0.0
    }

    /// In parts of a hundred.
    fn percent(&self) -> f64 {
        match self.is_open() {
            true => (self.at / self.end * 100.0).clamp(0.0, 100.0),
            false => NO_SCROLL,
        }
    }

    fn view_size(&self) -> f64 {
        match self.is_open() {
            true => self.page / (self.end + self.page) * 100.0,
            false => 100.0,
        }
    }

    /// Whether `go` can be done here.
    fn allows(&self, go: Go) -> Result<Go> {
        match go {
            Go::To(part) if !(0.0..=1.0).contains(&part) => Err(INVALID_ARGUMENT.into()),
            Go::By { .. } | Go::To(_) if !self.is_open() => Err(INVALID_OPERATION.into()),
            _ => Ok(go),
        }
    }
}

fn by(amount: ScrollAmount) -> Go {
    let by = |page, back| Go::By { page, back };
    match amount {
        ScrollAmount::LargeDecrement => by(true, true),
        ScrollAmount::SmallDecrement => by(false, true),
        ScrollAmount::LargeIncrement => by(true, false),
        ScrollAmount::SmallIncrement => by(false, false),
        _ => Go::Stay,
    }
}

fn to(percent: f64) -> Go {
    match percent == NO_SCROLL {
        true => Go::Stay,
        false => Go::To(percent / 100.0),
    }
}

impl Peer {
    fn way(&self, down: bool) -> Result<Way> {
        Ok(self.reads()?.ways()?[usize::from(down)])
    }

    fn go(&self, across: Go, down: Go) -> Result<()> {
        self.if_enabled(|| {
            let text = self.reads()?;
            let ways = text.ways()?;
            text.go(ways[0].allows(across)?, ways[1].allows(down)?)
        })
    }
}

impl IScrollProvider_Impl for Peer_Impl {
    fn HorizontallyScrollable(&self) -> Result<bool> {
        Ok(self.way(false)?.is_open())
    }

    fn HorizontalScrollPercent(&self) -> Result<f64> {
        Ok(self.way(false)?.percent())
    }

    fn HorizontalViewSize(&self) -> Result<f64> {
        Ok(self.way(false)?.view_size())
    }

    fn VerticallyScrollable(&self) -> Result<bool> {
        Ok(self.way(true)?.is_open())
    }

    fn VerticalScrollPercent(&self) -> Result<f64> {
        Ok(self.way(true)?.percent())
    }

    fn VerticalViewSize(&self) -> Result<f64> {
        Ok(self.way(true)?.view_size())
    }

    fn Scroll(&self, horizontalAmount: ScrollAmount, verticalAmount: ScrollAmount) -> Result<()> {
        self.go(by(horizontalAmount), by(verticalAmount))
    }

    fn SetScrollPercent(&self, horizontalPercent: f64, verticalPercent: f64) -> Result<()> {
        self.go(to(horizontalPercent), to(verticalPercent))
    }
}

// --- a range -------------------------------------------------------------------------

// By which a range knows another one of ours.
interface_decl! {
    unsafe trait IEnds(IEnds_Vtbl, IEnds_Impl): IUnknown
        = 0x72d527fd_3d2c_40f7_a4dd_9f7b3fe6ac5d
    {
        unsafe fn Ends(&self, ends: *mut core::ffi::c_void) -> windows_core::HRESULT;
    }
}

struct Range(OneThread<Inner>);

struct Inner {
    /// A range that a client keeps does not keep the panel.
    text: Weak<dyn Reads>,
    /// The panel, as assistive technology has it.
    element: IRawElementProviderSimple,
    ends: Cell<Ends>,
}

implement_decl! {
    impl Range as Range_Impl: [ITextRangeProvider, IEnds]
}

impl IEnds_Impl for Range_Impl {
    unsafe fn Ends(&self, ends: *mut c_void) -> HRESULT {
        // SAFETY: only `ends_of` asks, with room for them.
        unsafe { ends.cast::<Ends>().write(self.0.get().ends.get()) };
        HRESULT(0)
    }
}

fn ends_of(range: &Ref<ITextRangeProvider>) -> Result<Ends> {
    let other = (range.ok()?.cast::<IEnds>()).map_err(|_| Error::from(INVALID_ARGUMENT))?;
    let mut ends = (TextPoint::new(0, 0), TextPoint::new(0, 0));
    // SAFETY: it writes two places there.
    unsafe { other.Ends((&raw mut ends).cast()) }.ok()?;
    Ok(ends)
}

fn is_start(end: TextPatternRangeEndpoint) -> bool {
    end == TextPatternRangeEndpoint::Start
}

fn unit_of(unit: TextUnit) -> Unit {
    match unit {
        TextUnit::Character => Unit::Character,
        TextUnit::Word => Unit::Word,
        // It is all of one format, and has no pages.
        TextUnit::Line => Unit::Line,
        TextUnit::Paragraph => Unit::Paragraph,
        _ => Unit::Document,
    }
}

/// The beginning of `text`, no longer than `max` units of UTF-16.
fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut units = 0;
    let end = text.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > max
    });
    end.map_or(text, |(at, _)| &text[..at])
}

impl Range {
    fn make(
        text: Weak<dyn Reads>,
        element: IRawElementProviderSimple,
        ends: Ends,
    ) -> ITextRangeProvider {
        let ends = Cell::new(ends);
        let inner = Inner {
            text,
            element,
            ends,
        };
        Range(OneThread::new(inner)).into()
    }

    fn text(&self) -> Result<Rc<dyn Reads>> {
        self.0.get().text.upgrade().ok_or_else(|| GONE.into())
    }

    fn ends(&self) -> Ends {
        self.0.get().ends.get()
    }

    /// Another one of the same text.
    fn other(&self, ends: Ends) -> ITextRangeProvider {
        let inner = self.0.get();
        Self::make(inner.text.clone(), inner.element.clone(), ends)
    }

    /// Where `to` puts the ends, which it gets as offsets, and what it says of it.
    fn set<T>(
        &self,
        to: impl FnOnce(&Text<'_>, (usize, usize)) -> ((usize, usize), T),
    ) -> Result<T> {
        let ends = self.ends();
        let (ends, said) = read(&*self.text()?, |text| {
            let ((from, end), said) = to(text, text.ordered(ends));
            ((text.point_at(from), text.point_at(end)), said)
        })?;
        self.0.get().ends.set(ends);
        Ok(said)
    }

    /// Do `what` as the user could: not while a dialog is over the window.
    fn act(&self, what: impl FnOnce(&dyn Reads, Ends) -> Result<()>) -> Result<()> {
        let text = self.text()?;
        match text.is_enabled() {
            true => what(&*text, self.ends()),
            false => Err(NOT_ENABLED.into()),
        }
    }
}

impl ITextRangeProvider_Impl for Range_Impl {
    fn Clone(&self) -> Result<ITextRangeProvider> {
        Ok(self.other(self.ends()))
    }

    fn Compare(&self, textRangeProvider: Ref<ITextRangeProvider>) -> Result<bool> {
        let (mine, other) = (self.ends(), ends_of(&textRangeProvider)?);
        read(&*self.text()?, |text| {
            text.ordered(mine) == text.ordered(other)
        })
    }

    fn CompareEndpoints(
        &self,
        endpoint: TextPatternRangeEndpoint,
        textRangeProvider: Ref<ITextRangeProvider>,
        targetEndpoint: TextPatternRangeEndpoint,
    ) -> Result<i32> {
        let (mine, other) = (self.ends(), ends_of(&textRangeProvider)?);
        read(&*self.text()?, |text| {
            let at = |ends, end| {
                let (from, to) = text.ordered(ends);
                if is_start(end) {
                    from as i64
                } else {
                    to as i64
                }
            };
            let apart = at(mine, endpoint) - at(other, targetEndpoint);
            apart.clamp(i32::MIN.into(), i32::MAX.into()) as i32
        })
    }

    fn ExpandToEnclosingUnit(&self, unit: TextUnit) -> Result<()> {
        self.set(|text, (from, _)| (text.unit_at(from, unit_of(unit)), ()))
    }

    /// None has another than the rest of the text.
    fn FindAttribute(&self, _: i32, _: Ref<IInspectable>, _: bool) -> Result<ITextRangeProvider> {
        Err(Error::empty())
    }

    fn FindText(
        &self,
        text: &HSTRING,
        backward: bool,
        ignoreCase: bool,
    ) -> Result<ITextRangeProvider> {
        let (ends, what) = (self.ends(), text.to_string_lossy());
        let found = read(&*self.text()?, |text| {
            let found = text.find(text.ordered(ends), &what, backward, ignoreCase);
            found.map(|(from, to)| (text.point_at(from), text.point_at(to)))
        })?;
        match found {
            Some(ends) => Ok(self.other(ends)),
            None => Err(Error::empty()),
        }
    }

    fn GetAttributeValue(&self, attributeId: i32) -> Result<IInspectable> {
        match attributeId {
            IS_READ_ONLY => Ok(IReference::from(true).into()),
            _ => Err(NOT_KNOWN.into()),
        }
    }

    fn GetBoundingRectangles(&self, returnValue: &mut Array<f64>) -> Result<()> {
        let text = self.text()?;
        let places = text.places(self.ends())?;
        let content = Content::of(&text.element()?)?;
        let all: Vec<f64> = places.iter().flat_map(|at| content.pixels(at)).collect();
        *returnValue = Array::from_slice(&all);
        Ok(())
    }

    fn GetEnclosingElement(&self) -> Result<IRawElementProviderSimple> {
        Ok(self.0.get().element.clone())
    }

    fn GetText(&self, maxLength: i32) -> Result<HSTRING> {
        let (ends, max) = (self.ends(), usize::try_from(maxLength).ok());
        read(&*self.text()?, |text| {
            let (from, to) = text.ordered(ends);
            let to = max.map_or(to, |max| to.min(from.saturating_add(max)));
            let found = text.string(from, to);
            max.map_or(&*found, |max| cut(&found, max)).into()
        })
    }

    fn Move(&self, unit: TextUnit, count: i32) -> Result<i32> {
        self.set(|text, ends| text.move_range(ends, unit_of(unit), count))
    }

    fn MoveEndpointByUnit(
        &self,
        endpoint: TextPatternRangeEndpoint,
        unit: TextUnit,
        count: i32,
    ) -> Result<i32> {
        let start = is_start(endpoint);
        self.set(|text, ends| {
            let from = if start { ends.0 } else { ends.1 };
            let (to, moved) = text.move_by(from, unit_of(unit), count);
            (Text::with_end(ends, start, to), moved)
        })
    }

    fn MoveEndpointByRange(
        &self,
        endpoint: TextPatternRangeEndpoint,
        textRangeProvider: Ref<ITextRangeProvider>,
        targetEndpoint: TextPatternRangeEndpoint,
    ) -> Result<()> {
        let other = ends_of(&textRangeProvider)?;
        self.set(|text, ends| {
            let (from, to) = text.ordered(other);
            let to = if is_start(targetEndpoint) { from } else { to };
            (Text::with_end(ends, is_start(endpoint), to), ())
        })
    }

    fn Select(&self) -> Result<()> {
        self.act(|text, ends| text.select(ends))
    }

    /// One part at a time is selected.
    fn AddToSelection(&self) -> Result<()> {
        Err(INVALID_OPERATION.into())
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(INVALID_OPERATION.into())
    }

    fn ScrollIntoView(&self, alignToTop: bool) -> Result<()> {
        self.act(|text, (a, b)| text.bring((a.min(b), a.max(b)), alignToTop))
    }

    fn GetChildren(&self) -> Result<Array<IRawElementProviderSimple>> {
        Ok(Array::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_cut_by_what_windows_counts() {
        assert_eq!(cut("abc", 2), "ab");
        assert_eq!(cut("abc", 9), "abc");
        assert_eq!(cut("\u{e9}\u{e9}", 2), "\u{e9}\u{e9}");
        // Two units, and never half of it.
        assert_eq!(cut("a\u{1f600}b", 2), "a");
        assert_eq!(cut("a\u{1f600}b", 3), "a\u{1f600}");
        assert_eq!(cut("abc", 0), "");
    }

    #[test]
    fn a_way_is_told_in_hundredths() {
        let way = |at, end| Way {
            at,
            end,
            page: 25.0,
        };
        assert_eq!(
            (way(15.0, 75.0).percent(), way(15.0, 75.0).view_size()),
            (20.0, 25.0)
        );
        assert_eq!(
            (way(0.0, 0.0).percent(), way(0.0, 0.0).view_size()),
            (NO_SCROLL, 100.0)
        );
        assert!(way(0.0, 0.0).allows(to(50.0)).is_err());
        assert_eq!(way(0.0, 0.0).allows(to(NO_SCROLL)).unwrap(), Go::Stay);
        assert!(way(0.0, 75.0).allows(to(101.0)).is_err());
        assert!(way(0.0, 75.0).allows(to(f64::NAN)).is_err());
        assert_eq!(way(0.0, 75.0).allows(to(50.0)).unwrap(), Go::To(0.5));
    }
}
