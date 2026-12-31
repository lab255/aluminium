//! UI Automation for a cell grid (`WAVE6.md` §6.8, Win32 column).
//!
//! The grid window's provider is a `Document` (localized "terminal") with
//! the Text and Scroll patterns. Its text is the whole text, history and
//! screen, as on AppKit and GTK (`text.rs`): the lines the core publishes,
//! read without the screen's lock, each followed by `\n` unless the
//! program wrapped it onto the next, as Copy gives it. The document range,
//! a range's text, its bounding rectangles, the lines a range moves by,
//! the selection and the caret all count in that one text, so they agree.
//!
//! A range holds its two ends as points (line number, character), so it
//! stays on its text while output scrolls lines out of the history; an end
//! whose line is gone is at the text's start.
//!
//! `Select` asks the core for the selection (`CellSelectRequested`); the
//! next `GetSelection` reads the selection the core published. Scrolling
//! (`IScrollProvider`, `ScrollIntoView`) moves the grid as the wheel does,
//! and the core hears it (`CellScrolled`).
//!
//! The core's announcements (`Mutation::Announce`) are raised as UIA
//! notifications (`UiaRaiseNotificationEvent`) on the announcing window's
//! element: a provider of the window that adds nothing to its host.

use std::rc::Rc;

use aluminium_core::protocol::{AnnouncementPriority, Event, TextPoint, WidgetId, WindowId};

use super::super::ui_thread::{on_ui, session_ref, SessionRef};
use super::super::util::text_variant;
use super::read;
use super::text::{A11yText, Unit};
use crate::win32::Win32Content;

use windows::core::{implement, IUnknown, IUnknownImpl, Interface, Ref, Result, BOOL, BSTR};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_R8, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::*;

fn gone() -> windows::core::Error {
    windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into()
}

fn invalid() -> windows::core::Error {
    windows::core::HRESULT(UIA_E_INVALIDOPERATION as i32).into()
}

fn options() -> ProviderOptions {
    ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading
}

fn none<T>() -> Result<T> {
    Err(windows::core::Error::empty())
}

/// A grid window of a session: plain data, so any thread may hold it.
#[derive(Clone, Copy)]
struct GridRef {
    hwnd: isize,
    session: SessionRef<Win32Content>,
    id: WidgetId,
}

impl GridRef {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// `work` on the UI thread with the session.
    fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Rc<Win32Content>, WidgetId) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let id = self.id;
        on_ui(self.session, self.hwnd(), move |shared| work(shared, id)).ok_or_else(gone)?
    }

    /// `work` with the grid's accessible text.
    fn text<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Rc<Win32Content>, WidgetId, &A11yText) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.run(move |shared, id| {
            let text = super::a11y(shared, id).ok_or_else(gone)?;
            work(shared, id, &text)
        })
    }

    fn range(&self, start: TextPoint, end: TextPoint) -> ITextRangeProvider {
        Range {
            grid: *self,
            ends: std::cell::Cell::new((start, end)),
        }
        .into()
    }
}

fn unit_of(unit: TextUnit) -> Unit {
    match unit {
        u if u == TextUnit_Character => Unit::Character,
        u if u == TextUnit_Word => Unit::Word,
        u if u == TextUnit_Line || u == TextUnit_Format => Unit::Line,
        u if u == TextUnit_Paragraph => Unit::Paragraph,
        _ => Unit::Document,
    }
}

fn unknown_array(items: Vec<IUnknown>) -> Result<*mut SAFEARRAY> {
    // SAFETY: the array takes its own references; the caller frees it.
    unsafe {
        let array = SafeArrayCreateVector(VT_UNKNOWN, 0, items.len() as u32);
        if array.is_null() {
            return Err(E_FAIL.into());
        }
        for (i, item) in items.iter().enumerate() {
            SafeArrayPutElement(array, &(i as i32), item.as_raw())?;
        }
        Ok(array)
    }
}

fn double_array(values: &[f64]) -> Result<*mut SAFEARRAY> {
    // SAFETY: each element is copied in; the caller frees the array.
    unsafe {
        let array = SafeArrayCreateVector(VT_R8, 0, values.len() as u32);
        if array.is_null() {
            return Err(E_FAIL.into());
        }
        for (i, v) in values.iter().enumerate() {
            SafeArrayPutElement(array, &(i as i32), (v as *const f64).cast())?;
        }
        Ok(array)
    }
}

// ---------------------------------------------------------------------------
// The terminal
// ---------------------------------------------------------------------------

#[implement(
    IRawElementProviderSimple,
    ITextProvider,
    IScrollProvider,
    IValueProvider,
    Agile = false
)]
struct Terminal {
    grid: GridRef,
}

impl IRawElementProviderSimple_Impl for Terminal_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        match pattern {
            p if p == UIA_TextPatternId => self.to_interface::<ITextProvider>().cast(),
            p if p == UIA_ScrollPatternId => self.to_interface::<IScrollProvider>().cast(),
            p if p == UIA_ValuePatternId => self.to_interface::<IValueProvider>().cast(),
            _ => none(),
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(match property {
            p if p == UIA_IsValuePatternAvailablePropertyId => VARIANT::from(true),
            p if p == UIA_ValueIsReadOnlyPropertyId => VARIANT::from(true),
            p if p == UIA_ControlTypePropertyId => VARIANT::from(UIA_DocumentControlTypeId.0),
            p if p == UIA_LocalizedControlTypePropertyId => text_variant("terminal"),
            p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                VARIANT::from(true)
            }
            p if p == UIA_IsKeyboardFocusablePropertyId => VARIANT::from(true),
            p if p == UIA_IsTextPatternAvailablePropertyId
                || p == UIA_IsScrollPatternAvailablePropertyId =>
            {
                VARIANT::from(true)
            }
            // The name, help and identifier are the window's (`a11y.rs`).
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(self.grid.hwnd()) }
    }
}

impl ITextProvider_Impl for Terminal_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let grid = self.grid;
        let (start, end) = grid.text(|_, _, t| {
            Ok(match t.selected_range() {
                Some((a, b)) => (t.point_at(a), t.point_at(b)),
                // No selection: the caret, as an empty range.
                None => {
                    let at = t.point_at(t.caret_offset());
                    (at, at)
                }
            })
        })?;
        unknown_array(vec![grid.range(start, end).cast()?])
    }

    fn GetVisibleRanges(&self) -> Result<*mut SAFEARRAY> {
        let grid = self.grid;
        let (start, end) = grid.text(|shared, id, t| Ok(visible_points(shared, id, t)))?;
        unknown_array(vec![grid.range(start, end).cast()?])
    }

    fn RangeFromChild(&self, _child: Ref<IRawElementProviderSimple>) -> Result<ITextRangeProvider> {
        Err(E_INVALIDARG.into())
    }

    fn RangeFromPoint(&self, point: &UiaPoint) -> Result<ITextRangeProvider> {
        let grid = self.grid;
        let (x, y) = (point.x, point.y);
        let at = grid.text(move |shared, id, t| Ok(point_from_screen(shared, id, t, (x, y))))?;
        Ok(grid.range(at, at))
    }

    fn DocumentRange(&self) -> Result<ITextRangeProvider> {
        let grid = self.grid;
        let (start, end) = grid.text(|_, _, t| Ok((t.point_at(0), t.point_at(t.len()))))?;
        Ok(grid.range(start, end))
    }

    fn SupportedTextSelection(&self) -> Result<SupportedTextSelection> {
        Ok(SupportedTextSelection_Single)
    }
}

/// The value is the whole text, as the text pattern's document range
/// gives it (and as AppKit's `AXValue` and GTK's text are): read-only, the
/// program owns what the grid shows.
impl IValueProvider_Impl for Terminal_Impl {
    fn SetValue(&self, _value: &windows::core::PCWSTR) -> Result<()> {
        Err(invalid())
    }

    fn Value(&self) -> Result<BSTR> {
        let text = self.grid.text(|_, _, t| Ok(t.string(0, t.len())))?;
        Ok(BSTR::from(text))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok(true.into())
    }
}

/// `UIA_ScrollPatternNoScroll`.
const NO_SCROLL: f64 = -1.0;

/// Behind a dialog nothing scrolls.
fn reachable(shared: &Win32Content, id: WidgetId) -> Result<()> {
    match super::in_reach(shared, id) {
        true => Ok(()),
        false => Err(windows::core::HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into()),
    }
}

impl IScrollProvider_Impl for Terminal_Impl {
    fn Scroll(&self, horizontal: ScrollAmount, vertical: ScrollAmount) -> Result<()> {
        let _ = horizontal;
        self.grid.run(move |shared, id| {
            reachable(shared, id)?;
            let dpi = super::dpi(shared, id);
            let (value, line, page) = read(shared, id, |g| {
                let h = g.cell_px(dpi).map_or(1.0, |c| f64::from(c.1));
                (g.value, h, (g.page - h).max(h))
            })
            .ok_or_else(gone)?;
            let by = match vertical {
                a if a == ScrollAmount_LargeDecrement => -page,
                a if a == ScrollAmount_SmallDecrement => -line,
                a if a == ScrollAmount_LargeIncrement => page,
                a if a == ScrollAmount_SmallIncrement => line,
                _ => 0.0,
            };
            if by != 0.0 {
                super::scroll_to(shared, id, value + by);
            }
            Ok(())
        })
    }

    fn SetScrollPercent(&self, horizontal: f64, vertical: f64) -> Result<()> {
        let _ = horizontal;
        self.grid.run(move |shared, id| {
            if vertical == NO_SCROLL {
                return Ok(());
            }
            reachable(shared, id)?;
            let max = read(shared, id, |g| (g.upper - g.page).max(0.0)).ok_or_else(gone)?;
            super::scroll_to(shared, id, max * vertical.clamp(0.0, 100.0) / 100.0);
            Ok(())
        })
    }

    fn HorizontalScrollPercent(&self) -> Result<f64> {
        Ok(NO_SCROLL)
    }

    fn VerticalScrollPercent(&self) -> Result<f64> {
        self.grid.run(|shared, id| {
            Ok(read(shared, id, |g| {
                let max = g.upper - g.page;
                if max > 0.5 {
                    g.value / max * 100.0
                } else {
                    NO_SCROLL
                }
            })
            .unwrap_or(NO_SCROLL))
        })
    }

    fn HorizontalViewSize(&self) -> Result<f64> {
        Ok(100.0)
    }

    fn VerticalViewSize(&self) -> Result<f64> {
        self.grid.run(|shared, id| {
            Ok(read(shared, id, |g| {
                if g.upper > 0.0 {
                    (g.page / g.upper * 100.0).min(100.0)
                } else {
                    100.0
                }
            })
            .unwrap_or(100.0))
        })
    }

    fn HorizontallyScrollable(&self) -> Result<BOOL> {
        Ok(false.into())
    }

    fn VerticallyScrollable(&self) -> Result<BOOL> {
        self.grid.run(|shared, id| {
            Ok(read(shared, id, |g| g.upper - g.page > 0.5)
                .unwrap_or(false)
                .into())
        })
    }
}

/// The text the grid shows now: from the line at its top edge to the end
/// of the last line in view.
fn visible_points(shared: &Win32Content, id: WidgetId, t: &A11yText) -> (TextPoint, TextPoint) {
    let dpi = super::dpi(shared, id);
    let lines = read(shared, id, |g| {
        let (_, h, _) = g.cell_px(dpi)?;
        let top = g.scrolled_line(h)?;
        let rows = (g.page / f64::from(h)).ceil().max(1.0) as u64;
        let first = top.floor().max(0.0) as u64;
        Some((first, first + rows - 1))
    })
    .flatten();
    let Some((first, last)) = lines else {
        return (t.point_at(0), t.point_at(t.len()));
    };
    let clamp_line = |line: u64| -> usize {
        let count = t.line_count();
        if count == 0 {
            return 0;
        }
        let firsts = t.line_number(0).unwrap_or(0);
        let index = line.saturating_sub(firsts) as usize;
        index.min(count - 1)
    };
    let (a, b) = (clamp_line(first), clamp_line(last));
    let start = t.line_start(a);
    let end = t.line_start(b) + t.line_len(b);
    (t.point_at(start), t.point_at(end))
}

/// The point under screen pixel `(x, y)`.
fn point_from_screen(
    shared: &Win32Content,
    id: WidgetId,
    t: &A11yText,
    (x, y): (f64, f64),
) -> TextPoint {
    let dpi = super::dpi(shared, id);
    let found = read(shared, id, |g| {
        let (cw, ch, _) = g.cell_px(dpi)?;
        let mut p = POINT {
            x: x as i32,
            y: y as i32,
        };
        // SAFETY: plain coordinate conversion on a live window.
        unsafe {
            let _ = ScreenToClient(g.hwnd, &mut p);
        }
        let top = g.scrolled_line(ch)?;
        let line = (top + f64::from(p.y) / f64::from(ch)).floor().max(0.0) as u64;
        let column = (p.x / cw).max(0) as u16;
        let v = &g.grid.viewport;
        let character = line
            .checked_sub(v.top_line)
            .filter(|r| *r < u64::from(v.size.1))
            .map_or(u32::from(column), |row| character_of(v, row as u16, column));
        Some(TextPoint::new(line, character))
    })
    .flatten();
    found.unwrap_or_else(|| t.point_at(t.caret_offset()))
}

/// The character index of column `column` in viewport row `row`: each
/// cell's characters before it (a wide character's trail has none).
fn character_of(v: &aluminium_core::cells::patch::CellViewport, row: u16, column: u16) -> u32 {
    use aluminium_core::cells::patch::Cell as C;
    let mut n = 0u32;
    for (i, cell) in v.row(row).iter().enumerate() {
        if i as u16 >= column {
            break;
        }
        n += match cell {
            C::Text { text, .. } | C::Wide { text, .. } => text.chars().count() as u32,
            C::Trail { .. } => 0,
            _ => 1,
        };
    }
    n
}

/// The column of character `character` in viewport row `row`, and whether
/// it is a wide character.
fn column_of(
    v: &aluminium_core::cells::patch::CellViewport,
    row: u16,
    character: u32,
) -> (u16, u16) {
    use aluminium_core::cells::patch::Cell as C;
    let mut n = 0u32;
    for (i, cell) in v.row(row).iter().enumerate() {
        let (chars, span) = match cell {
            C::Text { text, .. } => (text.chars().count() as u32, 1),
            C::Wide { text, .. } => (text.chars().count() as u32, 2),
            C::Trail { .. } => continue,
            _ => (1, 1),
        };
        if n + chars > character {
            return (i as u16, span);
        }
        n += chars;
    }
    (v.size.0, 1)
}

// ---------------------------------------------------------------------------
// Ranges
// ---------------------------------------------------------------------------

#[implement(ITextRangeProvider, Agile = false)]
struct Range {
    grid: GridRef,
    ends: std::cell::Cell<(TextPoint, TextPoint)>,
}

impl Range_Impl {
    /// Run `work` with the text and this range's ends (as points: the work
    /// runs on the UI thread, maybe from another).
    fn with_text<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Rc<Win32Content>, WidgetId, &A11yText, (TextPoint, TextPoint)) -> Result<T>
            + Send
            + 'static,
    ) -> Result<T> {
        let ends = self.ends.get();
        self.grid
            .text(move |shared, id, t| work(shared, id, t, ends))
    }
}

fn ordered(t: &A11yText, (a, b): (TextPoint, TextPoint)) -> (usize, usize) {
    let (a, b) = (t.offset_of(a), t.offset_of(b));
    (a.min(b), a.max(b))
}

fn other_ends(range: &Ref<ITextRangeProvider>) -> Result<(TextPoint, TextPoint)> {
    let range = range.as_ref().ok_or(E_INVALIDARG)?;
    let other = range.cast_object_ref::<Range>().map_err(|_| E_INVALIDARG)?;
    Ok(other.ends.get())
}

fn is_start(endpoint: TextPatternRangeEndpoint) -> bool {
    endpoint == TextPatternRangeEndpoint_Start
}

/// Move offset `at` by `count` units: the units it moved by.
fn move_by(t: &A11yText, mut at: usize, unit: Unit, count: i32) -> (usize, i32) {
    let mut moved = 0;
    if unit == Unit::Character {
        let to = (at as i64 + i64::from(count)).clamp(0, t.len() as i64) as usize;
        return (to, (to as i64 - at as i64) as i32);
    }
    if count > 0 {
        for _ in 0..count {
            if at >= t.len() {
                break;
            }
            at = t.next_unit(at, unit);
            moved += 1;
        }
    } else {
        for _ in 0..count.unsigned_abs() {
            if at == 0 {
                break;
            }
            at = t.previous_unit(at, unit);
            moved -= 1;
        }
    }
    (at, moved)
}

impl ITextRangeProvider_Impl for Range_Impl {
    fn Clone(&self) -> Result<ITextRangeProvider> {
        let (a, b) = self.ends.get();
        Ok(self.grid.range(a, b))
    }

    fn Compare(&self, range: Ref<ITextRangeProvider>) -> Result<BOOL> {
        let other = other_ends(&range)?;
        let mine = self.ends.get();
        self.grid
            .text(move |_, _, t| Ok((ordered(t, mine) == ordered(t, other)).into()))
    }

    fn CompareEndpoints(
        &self,
        endpoint: TextPatternRangeEndpoint,
        target: Ref<ITextRangeProvider>,
        target_endpoint: TextPatternRangeEndpoint,
    ) -> Result<i32> {
        let other = other_ends(&target)?;
        let (mine_start, theirs_start) = (is_start(endpoint), is_start(target_endpoint));
        self.with_text(move |_, _, t, mine| {
            let (a0, a1) = ordered(t, mine);
            let (b0, b1) = ordered(t, other);
            let a = if mine_start { a0 } else { a1 };
            let b = if theirs_start { b0 } else { b1 };
            Ok((a as i64 - b as i64).clamp(i32::MIN as i64, i32::MAX as i64) as i32)
        })
    }

    fn ExpandToEnclosingUnit(&self, unit: TextUnit) -> Result<()> {
        let unit = unit_of(unit);
        let (start, end) = self.with_text(move |_, _, t, ends| {
            let (a, _) = ordered(t, ends);
            let (s, e) = t.unit_at(a, unit);
            Ok((t.point_at(s), t.point_at(e)))
        })?;
        self.ends.set((start, end));
        Ok(())
    }

    fn FindAttribute(
        &self,
        _attribute: UIA_TEXTATTRIBUTE_ID,
        _value: &VARIANT,
        _backward: BOOL,
    ) -> Result<ITextRangeProvider> {
        none()
    }

    fn FindText(
        &self,
        text: &BSTR,
        backward: BOOL,
        ignore_case: BOOL,
    ) -> Result<ITextRangeProvider> {
        let needle = text.to_string();
        let (backward, ignore_case) = (backward.as_bool(), ignore_case.as_bool());
        let found = self.with_text(move |_, _, t, ends| {
            let (a, b) = ordered(t, ends);
            let hay = t.string(a, b);
            let (hay, needle) = if ignore_case {
                (hay.to_lowercase(), needle.to_lowercase())
            } else {
                (hay, needle)
            };
            if needle.is_empty() {
                return Ok(None);
            }
            let at = if backward {
                hay.rfind(&needle)
            } else {
                hay.find(&needle)
            };
            Ok(at.map(|byte| {
                let start = a + hay[..byte].chars().count();
                let end = start + needle.chars().count();
                (t.point_at(start), t.point_at(end))
            }))
        })?;
        match found {
            Some((s, e)) => Ok(self.grid.range(s, e)),
            None => none(),
        }
    }

    fn GetAttributeValue(&self, attribute: UIA_TEXTATTRIBUTE_ID) -> Result<VARIANT> {
        if attribute == UIA_IsReadOnlyAttributeId {
            let read_only = self
                .grid
                .run(|shared, id| Ok(read(shared, id, |g| !g.input).unwrap_or(true)))?;
            return Ok(VARIANT::from(read_only));
        }
        // SAFETY: plain query of UIA's sentinel.
        let unsupported = unsafe { UiaGetReservedNotSupportedValue() }?;
        Ok(VARIANT::from(unsupported))
    }

    fn GetBoundingRectangles(&self) -> Result<*mut SAFEARRAY> {
        let rects =
            self.with_text(|shared, id, t, ends| Ok(bounding_rects(shared, id, t, ends)))?;
        double_array(&rects)
    }

    fn GetEnclosingElement(&self) -> Result<IRawElementProviderSimple> {
        Ok(Terminal { grid: self.grid }.into())
    }

    fn GetText(&self, max: i32) -> Result<BSTR> {
        let text = self.with_text(move |_, _, t, ends| {
            let (a, b) = ordered(t, ends);
            let b = if max >= 0 { b.min(a + max as usize) } else { b };
            Ok(t.string(a, b))
        })?;
        Ok(BSTR::from(text))
    }

    fn Move(&self, unit: TextUnit, count: i32) -> Result<i32> {
        let unit = unit_of(unit);
        let (start, end, moved) = self.with_text(move |_, _, t, ends| {
            let (a, b) = ordered(t, ends);
            if a == b {
                let (to, moved) = move_by(t, a, unit, count);
                return Ok((t.point_at(to), t.point_at(to), moved));
            }
            // The range becomes the unit `count` units from its start's.
            let (from, _) = t.unit_at(a, unit);
            let (to, moved) = move_by(t, from, unit, count);
            let (s, e) = t.unit_at(to, unit);
            Ok((t.point_at(s), t.point_at(e), moved))
        })?;
        self.ends.set((start, end));
        Ok(moved)
    }

    fn MoveEndpointByUnit(
        &self,
        endpoint: TextPatternRangeEndpoint,
        unit: TextUnit,
        count: i32,
    ) -> Result<i32> {
        let unit = unit_of(unit);
        let start_end = is_start(endpoint);
        let (start, end, moved) = self.with_text(move |_, _, t, ends| {
            let (mut a, mut b) = ordered(t, ends);
            let moved;
            if start_end {
                let (to, m) = move_by(t, a, unit, count);
                a = to;
                b = b.max(a);
                moved = m;
            } else {
                let (to, m) = move_by(t, b, unit, count);
                b = to;
                a = a.min(b);
                moved = m;
            }
            Ok((t.point_at(a), t.point_at(b), moved))
        })?;
        self.ends.set((start, end));
        Ok(moved)
    }

    fn MoveEndpointByRange(
        &self,
        endpoint: TextPatternRangeEndpoint,
        target: Ref<ITextRangeProvider>,
        target_endpoint: TextPatternRangeEndpoint,
    ) -> Result<()> {
        let other = other_ends(&target)?;
        let (start_end, theirs_start) = (is_start(endpoint), is_start(target_endpoint));
        let (start, end) = self.with_text(move |_, _, t, ends| {
            let (mut a, mut b) = ordered(t, ends);
            let (b0, b1) = ordered(t, other);
            let to = if theirs_start { b0 } else { b1 };
            if start_end {
                a = to;
                b = b.max(a);
            } else {
                b = to;
                a = a.min(b);
            }
            Ok((t.point_at(a), t.point_at(b)))
        })?;
        self.ends.set((start, end));
        Ok(())
    }

    fn Select(&self) -> Result<()> {
        self.with_text(|shared, id, t, ends| {
            let hwnd = read(shared, id, |g| g.hwnd);
            if !hwnd.is_some_and(|hwnd| super::super::set_aside::may_change(shared, hwnd)) {
                return Err(windows::core::HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
            }
            let (a, b) = ordered(t, ends);
            let (start, end) = (t.point_at(a), t.point_at(b));
            super::send(shared, id, Event::CellSelectRequested { id, start, end });
            Ok(())
        })
    }

    fn AddToSelection(&self) -> Result<()> {
        Err(invalid())
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(invalid())
    }

    fn ScrollIntoView(&self, align_to_top: BOOL) -> Result<()> {
        let top = align_to_top.as_bool();
        self.with_text(move |shared, id, t, ends| {
            reachable(shared, id)?;
            let (a, b) = ordered(t, ends);
            let line = t.point_at(if top { a } else { b }).line;
            let dpi = super::dpi(shared, id);
            let to = read(shared, id, |g| {
                let (_, h, _) = g.cell_px(dpi)?;
                let first = g.grid.viewport.history.first_line;
                let y = line.saturating_sub(first) as f64 * f64::from(h);
                Some(if top { y } else { y + f64::from(h) - g.page })
            })
            .flatten();
            if let Some(to) = to {
                super::scroll_to(shared, id, to);
            }
            Ok(())
        })
    }

    fn GetChildren(&self) -> Result<*mut SAFEARRAY> {
        unknown_array(Vec::new())
    }
}

/// The screen rectangles (left, top, width, height) of each line of a
/// range the grid shows: from its first character's cell to past its last
/// one's (an empty range: a caret's width of none at its place).
fn bounding_rects(
    shared: &Win32Content,
    id: WidgetId,
    t: &A11yText,
    ends: (TextPoint, TextPoint),
) -> Vec<f64> {
    let (a, b) = ordered(t, ends);
    let dpi = super::dpi(shared, id);
    read(shared, id, |g| {
        let Some((cw, ch, _)) = g.cell_px(dpi) else {
            return Vec::new();
        };
        let v = &g.grid.viewport;
        let mut origin = POINT::default();
        // SAFETY: plain coordinate conversion on a live window.
        unsafe {
            let _ = ClientToScreen(g.hwnd, &mut origin);
        }
        let mut out = Vec::new();
        let (first, last) = (t.line_for(a), t.line_for(b));
        for index in first..=last {
            let Some(line) = t.line_number(index) else {
                break;
            };
            let Some(row) = line
                .checked_sub(v.top_line)
                .filter(|r| *r < u64::from(v.size.1))
            else {
                continue;
            };
            let y = g.row_y(row as u16, ch);
            if y + f64::from(ch) <= 0.0 || y >= g.page {
                continue;
            }
            let start = t.line_start(index);
            let len = t.line_len(index);
            let from = a.saturating_sub(start).min(len) as u32;
            let to = (b.saturating_sub(start)).min(len) as u32;
            let (c0, _) = column_of(v, row as u16, from);
            let right = if to > from {
                let (c1, span) = column_of(v, row as u16, to - 1);
                c1 + span
            } else {
                c0
            };
            out.extend([
                f64::from(origin.x) + f64::from(i32::from(c0) * cw),
                f64::from(origin.y) + y,
                f64::from((i32::from(right) - i32::from(c0)) * cw),
                f64::from(ch),
            ]);
        }
        out
    })
    .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// The window's entry points and events
// ---------------------------------------------------------------------------

fn terminal(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND) -> IRawElementProviderSimple {
    Terminal {
        grid: GridRef {
            hwnd: hwnd.0 as isize,
            session: session_ref(shared),
            id,
        },
    }
    .into()
}

/// `WM_GETOBJECT` on the grid window: its provider for UI Automation's
/// root-object request.
pub(super) fn get_object(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let id = super::grid_of(shared, hwnd)?;
    let provider = terminal(shared, id, hwnd);
    // SAFETY: the documented reply to WM_GETOBJECT for UiaRootObjectId.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

/// The grid window is going: UI Automation lets go of its provider.
pub(super) fn disconnect(hwnd: HWND) {
    // SAFETY: the documented release for a window whose providers go.
    unsafe {
        let _ = UiaReturnRawElementProvider(hwnd, WPARAM(0), LPARAM(0), None);
    }
}

fn listening() -> bool {
    // SAFETY: plain query.
    unsafe { UiaClientsAreListening() }.as_bool()
}

/// The caret or the selection moved: TextSelectionChanged. New output is
/// spoken through the core's announcements, not as changed text, which a
/// screen reader would read a second time.
pub(super) fn text_changed(shared: &Rc<Win32Content>, id: WidgetId, _selection: bool) {
    if !listening() {
        return;
    }
    let Some(hwnd) = read(shared, id, |g| g.hwnd) else {
        return;
    };
    let provider = terminal(shared, id, hwnd);
    // SAFETY: a provider of ours.
    unsafe {
        let _ = UiaRaiseAutomationEvent(&provider, UIA_Text_TextSelectionChangedEventId);
    }
}

/// The grid scrolled.
pub(super) fn scrolled(shared: &Rc<Win32Content>, id: WidgetId) {
    if !listening() {
        return;
    }
    let Some((hwnd, percent)) = read(shared, id, |g| {
        let max = g.upper - g.page;
        (
            g.hwnd,
            if max > 0.5 {
                g.value / max * 100.0
            } else {
                NO_SCROLL
            },
        )
    }) else {
        return;
    };
    let provider = terminal(shared, id, hwnd);
    // SAFETY: a provider of ours; the values are plain numbers.
    unsafe {
        let _ = UiaRaiseAutomationPropertyChangedEvent(
            &provider,
            UIA_ScrollVerticalScrollPercentPropertyId,
            &VARIANT::from(NO_SCROLL),
            &VARIANT::from(percent),
        );
    }
}

// ---------------------------------------------------------------------------
// Announcements
// ---------------------------------------------------------------------------

/// The element an announcement of a window is raised on: a provider of the
/// window adding nothing to its host's.
#[implement(IRawElementProviderSimple, Agile = false)]
struct Announcer {
    hwnd: isize,
}

impl IRawElementProviderSimple_Impl for Announcer_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        none()
    }

    fn GetPropertyValue(&self, _property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(VARIANT::default())
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while the event is raised.
        unsafe { UiaHostProviderFromHwnd(HWND(self.hwnd as *mut _)) }
    }
}

/// `Mutation::Announce`: read `message` out (after what the screen reader is
/// reading, or, `Assertive`, before what waits), on window `window`'s element (the focused
/// grid's when a grid of that window has the focus, so a terminal's output
/// is spoken from the terminal), or the first open window's.
pub(in super::super) fn announce(
    shared: &Rc<Win32Content>,
    window: Option<WindowId>,
    message: &str,
    priority: AnnouncementPriority,
) {
    let target = {
        let Ok(st) = shared.state.try_borrow() else {
            return;
        };
        let hwnd = window
            .and_then(|w| st.shell.windows.get(&w.0))
            .or_else(|| st.shell.windows.values().next())
            .map(|w| w.hwnd);
        hwnd
    };
    let focused_grid = super::ids(shared)
        .into_iter()
        .find(|id| super::has_focus(shared, *id))
        .filter(|id| window.is_none_or(|w| read(shared, *id, |g| g.window == w).unwrap_or(false)));
    let provider: IRawElementProviderSimple = match (focused_grid, target) {
        (Some(id), _) => match read(shared, id, |g| g.hwnd) {
            Some(hwnd) => terminal(shared, id, hwnd),
            None => return,
        },
        (None, Some(hwnd)) => Announcer {
            hwnd: hwnd.0 as isize,
        }
        .into(),
        (None, None) => return,
    };
    let processing = match priority {
        AnnouncementPriority::Assertive => NotificationProcessing_ImportantAll,
        _ => NotificationProcessing_All,
    };
    let display = BSTR::from(message);
    let activity = BSTR::from("aluminium.announce");
    // SAFETY: a provider of ours and two live strings.
    unsafe {
        let _ = UiaRaiseNotificationEvent(
            &provider,
            NotificationKind_Other,
            processing,
            &display,
            &activity,
        );
    }
}
