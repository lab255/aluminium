//! UI Automation for a drawn table (`WAVE6.md` §3.6, Win32 row).
//!
//! * The table window is a fragment root: a `DataGrid` with the Grid,
//!   Table, Selection, Scroll and ItemContainer patterns for
//!   `TableSemantics::Table`, a `List` with Selection, Scroll and
//!   ItemContainer for a list.
//! * If it has a header, that is its first child: a `Header` with a `HeaderItem` for
//!   each column ([`Head`]), which has Invoke while the rows can be in its order.
//!   The table and each cell name them as their column headers.
//! * Its other children are the rows in view (the realized ones, as WinUI's
//!   virtualized lists expose): a `ListItem` or a `DataItem` with
//!   SelectionItem, ScrollItem and VirtualizedItem, named by the row's
//!   accessibility label (its first cell's text when it has none), placed
//!   by `PositionInSet` and `SizeOfSet` among all the rows. While the table
//!   offers the press of its rows (`AccessibilityActions`), an enabled row has
//!   Invoke: what it asks for is done from the table's own message handling
//!   (`asked.rs`). A table row's
//!   children are its cells, `Text` with GridItem and TableItem.
//! * A row not held yet is still reachable: `Grid.GetItem` and
//!   `FindItemByProperty` (through the core's `LocateRow`) name any row,
//!   and reading it, or `VirtualizedItem.Realize`, asks the core for it
//!   (`RowWanted`) and runs the row step at once, so the answer carries
//!   its content.
//! * The body, the window that the rows are drawn in, is the one that Windows
//!   finds at a point. So it has a provider of its own ([`Body`]), which hands a
//!   point on to the table and is left out of what a client walks through.
//! * An element is its row's id once the row is known (its index before),
//!   so it follows the row through edits and fails once the row is gone.

use std::rc::Rc;

use aluminium_core::protocol::{
    AccessibilityAction, ColumnId, Modifiers, RowAlign, RowRef, TableSelection, WidgetId,
};
use aluminium_core::rows::TableState;

use super::super::asked::{ask, What};
use super::super::modals::Began;
use super::super::ui_thread::{on_ui, session_ref, SessionRef};
use super::super::util::text_variant as text;
use super::paint::header_height_px;
use super::{read, step_now, table_dpi, with, Table};
pub(in super::super) use crate::table_reading::RowKey;
use crate::table_reading::{self, Amount, RowRead, Sought, NO_SCROLL};
use crate::table_rules::{header_at, header_takes_keys};
use crate::win32::state::A11yData;
use crate::win32::Win32Content;

use windows::core::{implement, IUnknown, IUnknownImpl, Interface, Ref, Result, BOOL};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VT_I4, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;

fn gone() -> windows::core::Error {
    windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into()
}

fn not_enabled() -> windows::core::Error {
    windows::core::HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into()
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

/// A table window of a session: plain data, so any thread may hold it.
#[derive(Clone, Copy)]
struct TableRef {
    hwnd: isize,
    session: SessionRef<Win32Content>,
    id: WidgetId,
}

/// One row as UI Automation reads it, on the UI thread.
struct Shown {
    row: RowRead,
    focused: bool,
    /// On the screen, pixels; empty out of view.
    rect: (f64, f64, f64, f64),
}

impl TableRef {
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

    /// What the app says of the table. The annotations of `a11y.rs` do not reach a
    /// window that has a provider.
    fn says(&self, what: fn(&A11yData) -> &String) -> Result<VARIANT> {
        let said = self.run(move |shared, id| {
            let state = shared.state.borrow();
            let widget = state.widgets.get(&id.0).ok_or_else(gone)?;
            Ok(what(&widget.a11y).clone())
        })?;
        Ok(match said.is_empty() {
            true => VARIANT::default(),
            false => text(&said),
        })
    }

    fn root(&self) -> Root {
        Root { table: *self }
    }

    fn row(&self, key: RowKey) -> Item {
        Item {
            table: *self,
            key,
            column: None,
        }
    }

    /// The header, or the title of `column`.
    fn head(&self, column: Option<ColumnId>) -> Head {
        Head {
            table: *self,
            column,
        }
    }

    /// The columns whose titles it shows, in their order; none without a header.
    fn titles(&self) -> Result<Vec<ColumnId>> {
        self.run(|shared, id| Ok(titles(shared, id)))
    }

    fn cell(&self, key: RowKey, column: u32) -> Item {
        Item {
            table: *self,
            key,
            column: Some(column),
        }
    }
}

/// Where row `key` of table `id` is now.
fn index_of(shared: &Win32Content, id: WidgetId, key: RowKey) -> Result<u32> {
    read(shared, id, |t| key.index_in(&t.state))
        .ok_or_else(gone)?
        .ok_or_else(gone)
}

/// The key of the row at `index` now.
pub(in super::super) fn key_at(shared: &Win32Content, id: WidgetId, index: u32) -> Option<RowKey> {
    read(shared, id, |t| RowKey::at(&t.state, index)).flatten()
}

/// Ask the core for row `index` if the table does not hold it, and run
/// the row step now so it arrives before the answer.
fn realize(shared: &Rc<Win32Content>, id: WidgetId, index: u32) {
    let wanted = with(shared, id, |t| {
        let missing = t.state.row(index).is_none() && index < t.state.count;
        if missing {
            t.state.want(index);
        }
        missing
    })
    .unwrap_or(false);
    if wanted {
        step_now(shared);
    }
}

fn read_row(shared: &Rc<Win32Content>, id: WidgetId, key: RowKey) -> Result<Shown> {
    let index = index_of(shared, id, key)?;
    realize(shared, id, index);
    let dpi = table_dpi(shared, id);
    let scale = f64::from(dpi) / 96.0;
    read(shared, id, |t| {
        let row = RowRead::of(&t.state, index);
        let rect = if row.in_view {
            let mut origin = POINT::default();
            // SAFETY: plain coordinate conversion on a live window.
            unsafe {
                let _ = ClientToScreen(t.body, &mut origin);
            }
            let (vw, _) = t.state.viewport();
            let top = (t.state.top_of(index) - t.state.offset()) * scale;
            (
                f64::from(origin.x),
                f64::from(origin.y) + top,
                vw * scale,
                f64::from(t.state.height_of(index)) * scale,
            )
        } else {
            (0.0, 0.0, 0.0, 0.0)
        };
        Shown {
            row,
            focused: t.focused && t.state.lead == Some(index) && super::head::title(t).is_none(),
            rect,
        }
    })
    .ok_or_else(gone)
}

fn is_grid(shared: &Win32Content, id: WidgetId) -> bool {
    read(shared, id, |t| table_reading::is_grid(&t.state)).unwrap_or(false)
}

fn is_multiple(shared: &Win32Content, id: WidgetId) -> bool {
    read(shared, id, |t| table_reading::is_multiple(&t.state)).unwrap_or(false)
}

fn columns(shared: &Win32Content, id: WidgetId) -> u32 {
    read(shared, id, |t| table_reading::columns(&t.state)).unwrap_or(0)
}

/// The columns whose titles table `id` shows, in their order.
fn titles(shared: &Win32Content, id: WidgetId) -> Vec<ColumnId> {
    let dpi = table_dpi(shared, id);
    let all = read(shared, id, |t| {
        let model = t.state.model.as_ref()?;
        let shows = table_reading::is_grid(&t.state) && header_height_px(t, dpi) > 0;
        shows.then(|| model.columns.iter().map(|column| column.id).collect())
    });
    all.flatten().unwrap_or_default()
}

/// Whether the rows of table `id` can be in the order of `column`, whose title shows.
pub(in super::super) fn sorts(shared: &Win32Content, id: WidgetId, column: ColumnId) -> bool {
    let title = read(shared, id, |t| table_reading::title(&t.state, column)).flatten();
    title.is_some_and(|(_, sorts)| sorts) && titles(shared, id).contains(&column)
}

/// From where to where column `at` goes, in pixels of the view.
fn sides(t: &Table, at: usize, scale: f64) -> Option<(f64, f64)> {
    let column = t.state.model.as_ref()?.columns.get(at)?;
    let left = (t.state.column_x(column.id) - t.state.sideways()) * scale;
    Some((left, f64::from(t.state.width_of(at)) * scale))
}

/// Whether table `id` offers the press of its rows.
fn offers_press(shared: &Win32Content, id: WidgetId) -> bool {
    let Ok(st) = shared.try_state() else {
        return false;
    };
    let w = st.widgets.get(&id.0);
    w.is_some_and(|w| w.a11y.actions.offers(AccessibilityAction::Press))
}

/// Row `key` of table `id` where it is now, and the revision of that, if it is
/// there and enabled.
pub(in super::super) fn pressable(
    shared: &Win32Content,
    id: WidgetId,
    key: RowKey,
) -> Option<(u64, RowRef)> {
    read(shared, id, |t| table_reading::pressable(&t.state, key)).flatten()
}

/// The object of row `index` of table `id`.
pub(in super::super) fn row(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    index: u32,
) -> Result<IRawElementProviderSimple> {
    let hwnd = read(shared, id, |t| t.hwnd).ok_or_else(gone)?;
    let key = key_at(shared, id, index).ok_or_else(gone)?;
    let table = TableRef {
        hwnd: hwnd.0 as isize,
        session: session_ref(shared),
        id,
    };
    Ok(table.row(key).into())
}

/// Press row `index` of table `id` as a client does, by the pattern it has.
pub(in super::super) fn press(shared: &Rc<Win32Content>, id: WidgetId, index: u32) -> Result<()> {
    let row = row(shared, id, index)?;
    // SAFETY: plain calls on a live object.
    unsafe {
        let press = row.GetPatternProvider(UIA_InvokePatternId)?;
        press.cast::<IInvokeProvider>()?.Invoke()
    }
}

/// Whether the user may change the table now.
fn enabled(shared: &Win32Content, id: WidgetId) -> bool {
    let hwnd = read(shared, id, |t| t.hwnd);
    hwnd.is_some_and(|hwnd| super::super::set_aside::may_change(shared, hwnd))
}

fn array_of(items: Vec<IRawElementProviderSimple>) -> Result<*mut SAFEARRAY> {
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

fn numbers(all: &[i32]) -> Result<*mut SAFEARRAY> {
    // SAFETY: an array of i32, filled from live values; the caller frees it.
    unsafe {
        let array = SafeArrayCreateVector(VT_I4, 0, all.len() as u32);
        if array.is_null() {
            return Err(E_FAIL.into());
        }
        for (i, one) in all.iter().enumerate() {
            SafeArrayPutElement(array, &(i as i32), one as *const i32 as *const _)?;
        }
        Ok(array)
    }
}

fn empty_array() -> Result<*mut SAFEARRAY> {
    array_of(Vec::new())
}

// ---------------------------------------------------------------------------
// The table
// ---------------------------------------------------------------------------

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    IGridProvider,
    ITableProvider,
    ISelectionProvider,
    IScrollProvider,
    IItemContainerProvider,
    Agile = false
)]
struct Root {
    table: TableRef,
}

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let grid = self.table.run(|shared, id| Ok(is_grid(shared, id)))?;
        match pattern {
            p if p == UIA_SelectionPatternId => self.to_interface::<ISelectionProvider>().cast(),
            p if p == UIA_ScrollPatternId => self.to_interface::<IScrollProvider>().cast(),
            p if p == UIA_ItemContainerPatternId => {
                self.to_interface::<IItemContainerProvider>().cast()
            }
            p if p == UIA_GridPatternId && grid => self.to_interface::<IGridProvider>().cast(),
            p if p == UIA_TablePatternId && grid => self.to_interface::<ITableProvider>().cast(),
            _ => none(),
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let (grid, multiple) = self
            .table
            .run(|shared, id| Ok((is_grid(shared, id), is_multiple(shared, id))))?;
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(if grid {
                UIA_DataGridControlTypeId.0
            } else {
                UIA_ListControlTypeId.0
            }),
            p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                VARIANT::from(true)
            }
            p if p == UIA_IsKeyboardFocusablePropertyId => VARIANT::from(true),
            p if p == UIA_SelectionCanSelectMultiplePropertyId => VARIANT::from(multiple),
            p if p == UIA_NamePropertyId => self.table.says(|a11y| &a11y.label)?,
            p if p == UIA_HelpTextPropertyId => self.table.says(|a11y| &a11y.help)?,
            p if p == UIA_AutomationIdPropertyId => self.table.says(|a11y| &a11y.identifier)?,
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(self.table.hwnd()) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let table = self.table;
        let (has_header, first, last) = table.run(|shared, id| {
            let rows = read(shared, id, |t| t.state.rows_in_view()).unwrap_or_default();
            let key = |row: Option<&u32>| row.and_then(|row| key_at(shared, id, *row));
            let has_header = !titles(shared, id).is_empty();
            Ok((has_header, key(rows.first()), key(rows.last())))
        })?;
        let row = match direction {
            d if d == NavigateDirection_FirstChild => first.filter(|_| !has_header),
            d if d == NavigateDirection_LastChild => last,
            _ => return none(),
        };
        match row {
            Some(key) => Ok(table.row(key).into()),
            None if has_header => Ok(table.head(None).into()),
            None => none(),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        Ok(UiaRect::default())
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        self.table.run(|shared, id| {
            if !enabled(shared, id) {
                return Err(not_enabled());
            }
            let hwnd = read(shared, id, |t| t.hwnd).ok_or_else(gone)?;
            super::head::leave(shared, id);
            // SAFETY: a live window of this thread.
            unsafe { SetFocus(Some(hwnd)) }
                .map(|_| ())
                .map_err(|_| E_FAIL.into())
        })
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let table = self.table;
        let in_header = table.run(move |shared, id| {
            let dpi = table_dpi(shared, id);
            let found = read(shared, id, |t| {
                let mut p = POINT {
                    x: x as i32,
                    y: y as i32,
                };
                // SAFETY: plain coordinate conversion on a live window.
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(t.hwnd, &mut p);
                }
                let is_in = (0..header_height_px(t, dpi)).contains(&p.y);
                let at = header_at(&t.state, f64::from(crate::logic::to_pt(p.x, dpi)));
                is_in.then_some(at.map(|(at, _)| at))
            });
            let titles = titles(shared, id);
            let found = found.flatten().filter(|_| !titles.is_empty());
            Ok(found.map(|at| at.and_then(|at| titles.get(at).copied())))
        })?;
        if let Some(column) = in_header {
            return Ok(table.head(column).into());
        }
        let key = table.run(move |shared, id| {
            let dpi = table_dpi(shared, id);
            let at = read(shared, id, |t| {
                let mut p = POINT {
                    x: x as i32,
                    y: y as i32,
                };
                // SAFETY: plain coordinate conversion on a live window.
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(t.body, &mut p);
                }
                t.state.row_at(f64::from(crate::logic::to_pt(p.y, dpi)))
            })
            .flatten();
            Ok(at.and_then(|i| key_at(shared, id, i)))
        })?;
        match key {
            Some(key) => Ok(table.row(key).into()),
            None => Ok(self.to_interface()),
        }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let table = self.table;
        if let Some(column) = table.run(|shared, id| Ok(title_with_focus(shared, id)))? {
            return Ok(table.head(Some(column)).into());
        }
        let key = table.run(|shared, id| {
            let lead = read(shared, id, |t| t.state.lead.filter(|_| t.focused)).flatten();
            Ok(lead.and_then(|i| key_at(shared, id, i)))
        })?;
        match key {
            Some(key) => Ok(table.row(key).into()),
            None => none(),
        }
    }
}

impl IGridProvider_Impl for Root_Impl {
    fn GetItem(&self, row: i32, column: i32) -> Result<IRawElementProviderSimple> {
        let table = self.table;
        let (row, column) = (
            u32::try_from(row).map_err(|_| invalid())?,
            u32::try_from(column).map_err(|_| invalid())?,
        );
        let key = table.run(move |shared, id| {
            if column >= columns(shared, id) {
                return Err(invalid());
            }
            realize(shared, id, row);
            key_at(shared, id, row).ok_or_else(invalid)
        })?;
        Ok(table.cell(key, column).into())
    }

    fn RowCount(&self) -> Result<i32> {
        self.table
            .run(|shared, id| Ok(read(shared, id, |t| t.state.count as i32).unwrap_or(0)))
    }

    fn ColumnCount(&self) -> Result<i32> {
        self.table.run(|shared, id| Ok(columns(shared, id) as i32))
    }
}

impl ITableProvider_Impl for Root_Impl {
    fn GetRowHeaders(&self) -> Result<*mut SAFEARRAY> {
        empty_array()
    }

    fn GetColumnHeaders(&self) -> Result<*mut SAFEARRAY> {
        let titles = self.table.titles()?.into_iter();
        array_of(titles.map(|c| self.table.head(Some(c)).into()).collect())
    }

    fn RowOrColumnMajor(&self) -> Result<RowOrColumnMajor> {
        Ok(RowOrColumnMajor_RowMajor)
    }
}

impl ISelectionProvider_Impl for Root_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let table = self.table;
        let keys = table.run(|shared, id| {
            Ok(read(shared, id, |t| table_reading::selected(&t.state)).unwrap_or_default())
        })?;
        array_of(keys.into_iter().map(|k| table.row(k).into()).collect())
    }

    fn CanSelectMultiple(&self) -> Result<BOOL> {
        self.table
            .run(|shared, id| Ok(is_multiple(shared, id).into()))
    }

    fn IsSelectionRequired(&self) -> Result<BOOL> {
        Ok(false.into())
    }
}

/// Go to these places, from the left and from the top.
fn scroll(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    (x, y): (Option<f64>, Option<f64>),
) -> Result<()> {
    let began = Began::now(shared);
    if let Some(y) = y {
        super::input::scroll(shared, id, super::input::Scroll::To(y));
    }
    if let Some(x) = x {
        still_reachable(shared, id, began)?;
        super::input::scroll(shared, id, super::input::Scroll::Sideways(x));
    }
    Ok(())
}

fn amount(of: ScrollAmount) -> Amount {
    match of {
        a if a == ScrollAmount_LargeDecrement => Amount::PageBack,
        a if a == ScrollAmount_SmallDecrement => Amount::LineBack,
        a if a == ScrollAmount_LargeIncrement => Amount::Page,
        a if a == ScrollAmount_SmallIncrement => Amount::Line,
        _ => Amount::Nothing,
    }
}

impl Root {
    /// What `of` says of the table's place, or `gone` if it is no more.
    fn scrolled(&self, of: fn(&TableState) -> (f64, f64), gone: f64) -> Result<(f64, f64)> {
        self.table
            .run(move |shared, id| Ok(read(shared, id, |t| of(&t.state)).unwrap_or((gone, gone))))
    }
}

impl IScrollProvider_Impl for Root_Impl {
    fn Scroll(&self, horizontal: ScrollAmount, vertical: ScrollAmount) -> Result<()> {
        self.table.run(move |shared, id| {
            reachable(shared, id)?;
            let (across, down) = (amount(horizontal), amount(vertical));
            let to = read(shared, id, |t| {
                table_reading::stepped(&t.state, across, down)
            });
            scroll(shared, id, to.ok_or_else(gone)?)
        })
    }

    fn SetScrollPercent(&self, horizontal: f64, vertical: f64) -> Result<()> {
        self.table.run(move |shared, id| {
            reachable(shared, id)?;
            let to = read(shared, id, |t| {
                table_reading::at_percent(&t.state, horizontal, vertical)
            });
            scroll(shared, id, to.ok_or_else(gone)?)
        })
    }

    fn HorizontalScrollPercent(&self) -> Result<f64> {
        Ok(self.scrolled(table_reading::percent, NO_SCROLL)?.0)
    }

    fn VerticalScrollPercent(&self) -> Result<f64> {
        Ok(self.scrolled(table_reading::percent, NO_SCROLL)?.1)
    }

    fn HorizontalViewSize(&self) -> Result<f64> {
        Ok(self.scrolled(table_reading::view_size, 100.0)?.0)
    }

    fn VerticalViewSize(&self) -> Result<f64> {
        Ok(self.scrolled(table_reading::view_size, 100.0)?.1)
    }

    fn HorizontallyScrollable(&self) -> Result<BOOL> {
        Ok((self.HorizontalScrollPercent()? != NO_SCROLL).into())
    }

    fn VerticallyScrollable(&self) -> Result<BOOL> {
        Ok((self.VerticalScrollPercent()? != NO_SCROLL).into())
    }
}

impl IItemContainerProvider_Impl for Root_Impl {
    /// A row by name or identifier, through the core (`LocateRow`), after
    /// `start` (from the first row with none). With no property, the row
    /// after `start`.
    fn FindItemByProperty(
        &self,
        start: Ref<IRawElementProviderSimple>,
        property: UIA_PROPERTY_ID,
        value: &VARIANT,
    ) -> Result<IRawElementProviderSimple> {
        let table = self.table;
        // The row `start` is, by its place among the rows.
        let after: Option<u32> = match start.as_ref() {
            Some(start) => {
                // SAFETY: a provider UI Automation hands back to us.
                let place = unsafe { start.GetPropertyValue(UIA_PositionInSetPropertyId) }?;
                let place = i32::try_from(&place).map_err(|_| invalid())?;
                Some(u32::try_from(place - 1).map_err(|_| invalid())?)
            }
            None => None,
        };
        let wanted = if property.0 == 0 {
            None
        } else if property == UIA_NamePropertyId || property == UIA_AutomationIdPropertyId {
            if value.vt() != VT_BSTR {
                return Err(invalid());
            }
            // SAFETY: a BSTR variant, checked above; read, not taken.
            let text = unsafe { value.Anonymous.Anonymous.Anonymous.bstrVal.to_string() };
            Some(match property == UIA_NamePropertyId {
                true => Sought::Name(text),
                false => Sought::Identifier(text),
            })
        } else {
            return Err(windows::core::Error::from(
                windows::Win32::Foundation::E_INVALIDARG,
            ));
        };
        let key = table.run(move |shared, id| {
            let after_id = match after {
                Some(i) => {
                    realize(shared, id, i);
                    Some(
                        key_at(shared, id, i)
                            .and_then(|k| k.id)
                            .ok_or_else(invalid)?,
                    )
                }
                None => None,
            };
            let Some(sought) = wanted else {
                let next = after.map_or(0, |i| i + 1);
                return Ok(key_at(shared, id, next));
            };
            let request = with(shared, id, |t| {
                table_reading::seek(&mut t.state, sought, after_id)
            });
            let request = request.ok_or_else(gone)?;
            step_now(shared);
            Ok(read(shared, id, |t| table_reading::found(&t.state, request)).flatten())
        })?;
        match key {
            Some(key) => Ok(table.row(key).into()),
            None => none(),
        }
    }
}

// ---------------------------------------------------------------------------
// Rows and cells
// ---------------------------------------------------------------------------

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    ISelectionItemProvider,
    IScrollItemProvider,
    IVirtualizedItemProvider,
    IGridItemProvider,
    ITableItemProvider,
    Agile = false
)]
struct Item {
    table: TableRef,
    key: RowKey,
    /// A cell of the row; `None` for the row.
    column: Option<u32>,
}

impl Item {
    fn read(&self) -> Result<Shown> {
        let key = self.key;
        self.table.run(move |shared, id| read_row(shared, id, key))
    }

    /// Select the row as a click with `modifiers` does: the table keeps the
    /// selection and reports it. Not if it is selected as `wanted` already.
    fn click(&self, modifiers: Modifiers, wanted: Option<bool>) -> Result<()> {
        let key = self.key;
        self.table.run(move |shared, id| {
            let row = read_row(shared, id, key)?.row;
            if !row.enabled || !enabled(shared, id) {
                return Err(not_enabled());
            }
            if let Some(wanted) = wanted {
                let multiple = is_multiple(shared, id);
                if !table_reading::changes(row.selected, wanted, multiple).ok_or_else(invalid)? {
                    return Ok(());
                }
            }
            let event = with(shared, id, |t| {
                t.state.click_selection(id, row.index, modifiers)
            })
            .ok_or_else(gone)?;
            shared.shell.deliver_now(event);
            super::invalidate(shared, id);
            Ok(())
        })
    }
}

impl IRawElementProviderSimple_Impl for Item_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let selects = self.table.run(|shared, id| {
            Ok(read(shared, id, |t| t.state.selects() != TableSelection::None).unwrap_or(false))
        })?;
        match (self.column, pattern) {
            (None, p) if p == UIA_InvokePatternId => {
                let offered = self.table.run(|shared, id| Ok(offers_press(shared, id)))?;
                if offered && self.read()?.row.enabled {
                    self.to_interface::<IInvokeProvider>().cast()
                } else {
                    none()
                }
            }
            (None, p) if p == UIA_SelectionItemPatternId && selects => {
                self.to_interface::<ISelectionItemProvider>().cast()
            }
            (None, p) if p == UIA_ScrollItemPatternId => {
                self.to_interface::<IScrollItemProvider>().cast()
            }
            (_, p) if p == UIA_VirtualizedItemPatternId => {
                self.to_interface::<IVirtualizedItemProvider>().cast()
            }
            (Some(_), p) if p == UIA_GridItemPatternId => {
                self.to_interface::<IGridItemProvider>().cast()
            }
            (Some(_), p) if p == UIA_TableItemPatternId => {
                self.to_interface::<ITableItemProvider>().cast()
            }
            _ => none(),
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let Shown {
            row: r, focused, ..
        } = self.read()?;
        let grid = self.table.run(|shared, id| Ok(is_grid(shared, id)))?;
        if let Some(column) = self.column {
            let cell = r.cells.get(column as usize).cloned().unwrap_or_default();
            return Ok(match property {
                p if p == UIA_ControlTypePropertyId => VARIANT::from(UIA_TextControlTypeId.0),
                p if p == UIA_NamePropertyId => text(&cell),
                p if p == UIA_IsEnabledPropertyId => VARIANT::from(r.enabled),
                p if p == UIA_IsOffscreenPropertyId => VARIANT::from(!r.in_view),
                p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                    VARIANT::from(true)
                }
                _ => VARIANT::default(),
            });
        }
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(if grid {
                UIA_DataItemControlTypeId.0
            } else {
                UIA_ListItemControlTypeId.0
            }),
            p if p == UIA_NamePropertyId => text(&r.name),
            p if p == UIA_HelpTextPropertyId => text(&r.help),
            p if p == UIA_AutomationIdPropertyId => text(&r.identifier),
            p if p == UIA_IsEnabledPropertyId => VARIANT::from(r.enabled),
            p if p == UIA_IsKeyboardFocusablePropertyId => VARIANT::from(r.enabled),
            p if p == UIA_HasKeyboardFocusPropertyId => VARIANT::from(focused),
            p if p == UIA_IsOffscreenPropertyId => VARIANT::from(!r.in_view),
            p if p == UIA_PositionInSetPropertyId => VARIANT::from(r.index as i32 + 1),
            p if p == UIA_SizeOfSetPropertyId => VARIANT::from(r.count as i32),
            p if p == UIA_SelectionItemIsSelectedPropertyId => VARIANT::from(r.selected),
            p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                VARIANT::from(true)
            }
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        none()
    }
}

impl IRawElementProviderFragment_Impl for Item_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let table = self.table;
        let key = self.key;
        if direction == NavigateDirection_Parent {
            return Ok(match self.column {
                Some(_) => table.row(key).into(),
                None => table.root().into(),
            });
        }
        let (index, columns, grid, view, has_header) = table.run(move |shared, id| {
            let index = index_of(shared, id, key)?;
            let columns = columns(shared, id);
            let view = read(shared, id, |t| t.state.rows_in_view()).unwrap_or_default();
            let has_header = !titles(shared, id).is_empty();
            Ok((index, columns, is_grid(shared, id), view, has_header))
        })?;
        match self.column {
            Some(c) => {
                let to = match direction {
                    d if d == NavigateDirection_NextSibling => c.checked_add(1),
                    d if d == NavigateDirection_PreviousSibling => c.checked_sub(1),
                    _ => None,
                };
                match to.filter(|c| *c < columns) {
                    Some(c) => Ok(table.cell(key, c).into()),
                    None => none(),
                }
            }
            None => {
                let sibling = match direction {
                    d if d == NavigateDirection_NextSibling => index.checked_add(1),
                    d if d == NavigateDirection_PreviousSibling => index.checked_sub(1),
                    d if (d == NavigateDirection_FirstChild
                        || d == NavigateDirection_LastChild)
                        && grid
                        && columns > 0 =>
                    {
                        let c = if d == NavigateDirection_FirstChild {
                            0
                        } else {
                            columns - 1
                        };
                        return Ok(table.cell(key, c).into());
                    }
                    _ => None,
                };
                if direction == NavigateDirection_PreviousSibling
                    && has_header
                    && view.first() == Some(&index)
                {
                    return Ok(table.head(None).into());
                }
                // Siblings among the rows in view.
                let Some(to) = sibling.filter(|i| view.contains(i)) else {
                    return none();
                };
                let to_key =
                    table.run(move |shared, id| key_at(shared, id, to).ok_or_else(gone))?;
                Ok(table.row(to_key).into())
            }
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let (tag, row) = match self.key.id {
            Some(id) => (1, id.0),
            None => (2, u64::from(self.key.index)),
        };
        numbers(&[
            UiaAppendRuntimeId as i32,
            (self.table.id.0 & 0x7fff_ffff) as i32,
            tag,
            (row & 0x7fff_ffff) as i32,
            ((row >> 31) & 0x7fff_ffff) as i32,
            self.column.map_or(0, |c| c as i32 + 1),
        ])
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let r = self.read()?;
        let (mut left, top, mut width, height) = r.rect;
        if let (Some(c), true) = (self.column, width > 0.0) {
            let (x, w) = self.table.run(move |shared, id| {
                let scale = f64::from(table_dpi(shared, id)) / 96.0;
                let sides = read(shared, id, |t| sides(t, c as usize, scale));
                Ok(sides.flatten().unwrap_or((0.0, 0.0)))
            })?;
            left += x;
            width = w;
        }
        Ok(UiaRect {
            left,
            top,
            width,
            height,
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        // The keyboard goes to the table, on this row.
        let key = self.key;
        self.table.run(move |shared, id| {
            read_row(shared, id, key)?;
            if !enabled(shared, id) {
                return Err(not_enabled());
            }
            let began = Began::now(shared);
            let hwnd = read(shared, id, |t| t.hwnd).ok_or_else(gone)?;
            super::head::leave(shared, id);
            // SAFETY: a live window of this thread.
            unsafe {
                let _ = SetFocus(Some(hwnd));
            }
            step_now(shared);
            // The app may have opened a dialog at that, or changed the rows:
            // the row is found again by its key.
            if !enabled(shared, id) {
                return Err(not_enabled());
            }
            still_reachable(shared, id, began)?;
            read_row(shared, id, key)?;
            // Realized by now: another row in its old place is told from it.
            let index = index_of(shared, id, key)?;
            let event = with(shared, id, |t| {
                table_reading::lead_to(&mut t.state, id, index)
            });
            shared.shell.deliver_now(event.ok_or_else(gone)?);
            super::invalidate(shared, id);
            Ok(())
        })
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.table.root().into())
    }
}

impl IInvokeProvider_Impl for Item_Impl {
    fn Invoke(&self) -> Result<()> {
        let key = self.key;
        self.table.run(move |shared, id| {
            // By its id from here on.
            let row = read_row(shared, id, key)?.row;
            let key = key_at(shared, id, row.index).ok_or_else(gone)?;
            let hwnd = read(shared, id, |t| t.hwnd).ok_or_else(gone)?;
            ask(shared, hwnd, id, |w| {
                if !w.a11y.actions.offers(AccessibilityAction::Press) {
                    Err(invalid())
                } else if !row.enabled {
                    Err(not_enabled())
                } else {
                    Ok(Some(What::Row(key)))
                }
            })
        })
    }
}

impl ISelectionItemProvider_Impl for Item_Impl {
    fn Select(&self) -> Result<()> {
        self.click(Modifiers::NONE, None)
    }

    fn AddToSelection(&self) -> Result<()> {
        self.click(Modifiers::CONTROL, Some(true))
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        self.click(Modifiers::CONTROL, Some(false))
    }

    fn IsSelected(&self) -> Result<BOOL> {
        Ok(self.read()?.row.selected.into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        Ok(self.table.root().into())
    }
}

impl IScrollItemProvider_Impl for Item_Impl {
    fn ScrollIntoView(&self) -> Result<()> {
        let key = self.key;
        self.table.run(move |shared, id| {
            reachable(shared, id)?;
            let index = index_of(shared, id, key)?;
            scroll_into_view(shared, id, index);
            Ok(())
        })
    }
}

impl IVirtualizedItemProvider_Impl for Item_Impl {
    /// The row is asked for and scrolled into view.
    fn Realize(&self) -> Result<()> {
        let key = self.key;
        self.table.run(move |shared, id| {
            reachable(shared, id)?;
            let index = index_of(shared, id, key)?;
            realize(shared, id, index);
            scroll_into_view(shared, id, index);
            Ok(())
        })
    }
}

impl IGridItemProvider_Impl for Item_Impl {
    fn Row(&self) -> Result<i32> {
        Ok(self.read()?.row.index as i32)
    }

    fn Column(&self) -> Result<i32> {
        Ok(self.column.unwrap_or(0) as i32)
    }

    fn RowSpan(&self) -> Result<i32> {
        Ok(1)
    }

    fn ColumnSpan(&self) -> Result<i32> {
        Ok(1)
    }

    fn ContainingGrid(&self) -> Result<IRawElementProviderSimple> {
        Ok(self.table.root().into())
    }
}

impl ITableItemProvider_Impl for Item_Impl {
    fn GetRowHeaderItems(&self) -> Result<*mut SAFEARRAY> {
        empty_array()
    }

    fn GetColumnHeaderItems(&self) -> Result<*mut SAFEARRAY> {
        let titles = self.table.titles()?;
        let own = self.column.and_then(|c| titles.get(c as usize).copied());
        let own = own.map(|c| self.table.head(Some(c)).into());
        array_of(own.into_iter().collect())
    }
}

// ---------------------------------------------------------------------------
// The header and its titles
// ---------------------------------------------------------------------------

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    Agile = false
)]
struct Head {
    table: TableRef,
    /// The title of this column; `None` for the header.
    column: Option<ColumnId>,
}

impl Head {
    /// The title it is, and whether it sorts. `Err`: the column is gone, or the header.
    fn title(&self) -> Result<Option<(String, bool)>> {
        let column = self.column;
        self.table.run(move |shared, id| {
            let titles = titles(shared, id);
            if titles.is_empty() || column.is_some_and(|column| !titles.contains(&column)) {
                return Err(gone());
            }
            let title = |column| read(shared, id, |t| table_reading::title(&t.state, column));
            Ok(column.and_then(title).flatten())
        })
    }
}

impl IRawElementProviderSimple_Impl for Head_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let sorts = self.title()?.is_some_and(|(_, sorts)| sorts);
        match pattern == UIA_InvokePatternId && sorts {
            true => self.to_interface::<IInvokeProvider>().cast(),
            false => none(),
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let title = self.title()?;
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(match title {
                Some(_) => UIA_HeaderItemControlTypeId.0,
                None => UIA_HeaderControlTypeId.0,
            }),
            p if p == UIA_NamePropertyId => title.map_or_else(VARIANT::default, |t| text(&t.0)),
            p if p == UIA_IsEnabledPropertyId => {
                let is = self.table.run(|shared, id| Ok(enabled(shared, id)))?;
                VARIANT::from(is)
            }
            p if p == UIA_IsOffscreenPropertyId => {
                let place = self.BoundingRectangle()?;
                VARIANT::from(!(place.width > 0.0 && place.height > 0.0))
            }
            p if p == UIA_IsKeyboardFocusablePropertyId => {
                let takes = self.table.run(|shared, id| Ok(takes_keys(shared, id)))?;
                VARIANT::from(takes && self.column.is_some())
            }
            p if p == UIA_HasKeyboardFocusPropertyId => {
                let on = self
                    .table
                    .run(|shared, id| Ok(title_with_focus(shared, id)))?;
                VARIANT::from(on.is_some() && on == self.column)
            }
            p if p == UIA_IsControlElementPropertyId => VARIANT::from(true),
            // It is read with the cells.
            p if p == UIA_IsContentElementPropertyId => VARIANT::from(false),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        none()
    }
}

impl IRawElementProviderFragment_Impl for Head_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let table = self.table;
        let titles = table.titles()?;
        let Some(column) = self.column else {
            let title = match direction {
                d if d == NavigateDirection_Parent => return Ok(table.root().into()),
                d if d == NavigateDirection_NextSibling => {
                    let row = table.run(|shared, id| {
                        let rows = read(shared, id, |t| t.state.rows_in_view());
                        let first = rows.and_then(|rows| rows.first().copied());
                        Ok(first.and_then(|row| key_at(shared, id, row)))
                    })?;
                    return row.map_or_else(none, |key| Ok(table.row(key).into()));
                }
                d if d == NavigateDirection_FirstChild => titles.first(),
                d if d == NavigateDirection_LastChild => titles.last(),
                _ => None,
            };
            return title.map_or_else(none, |c| Ok(table.head(Some(*c)).into()));
        };
        let at = titles.iter().position(|c| *c == column).ok_or_else(gone)?;
        let to = match direction {
            d if d == NavigateDirection_Parent => return Ok(table.head(None).into()),
            d if d == NavigateDirection_NextSibling => at.checked_add(1),
            d if d == NavigateDirection_PreviousSibling => at.checked_sub(1),
            _ => None,
        };
        let to = to.and_then(|to| titles.get(to));
        to.map_or_else(none, |c| Ok(table.head(Some(*c)).into()))
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let column = self.column.map_or(0, |column| u64::from(column.0) + 1);
        numbers(&[
            UiaAppendRuntimeId as i32,
            (self.table.id.0 & 0x7fff_ffff) as i32,
            3,
            (column & 0x7fff_ffff) as i32,
            ((column >> 31) & 0x7fff_ffff) as i32,
        ])
    }

    /// What shows of it.
    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let column = self.column;
        self.table.run(move |shared, id| {
            let dpi = table_dpi(shared, id);
            let scale = f64::from(dpi) / 96.0;
            let place = read(shared, id, |t| {
                let mut origin = POINT::default();
                // SAFETY: plain coordinate conversion on a live window.
                unsafe {
                    let _ = ClientToScreen(t.hwnd, &mut origin);
                }
                let all = t.state.viewport().0 * scale;
                let (left, width) = match column {
                    Some(column) => sides(t, t.state.column_at(column)?, scale)?,
                    None => (0.0, all),
                };
                let (from, to) = (left.clamp(0.0, all), (left + width).clamp(0.0, all));
                let high = f64::from(header_height_px(t, dpi));
                let shows = to > from && high > 0.0;
                Some(shows.then(|| UiaRect {
                    left: f64::from(origin.x) + from,
                    top: f64::from(origin.y),
                    width: to - from,
                    height: high,
                }))
            });
            Ok(place.flatten().ok_or_else(gone)?.unwrap_or_default())
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    /// The keyboard goes to the table, on this title, if the header takes it.
    fn SetFocus(&self) -> Result<()> {
        let column = self.column.ok_or_else(invalid)?;
        self.table.run(move |shared, id| {
            if !takes_keys(shared, id) {
                return Err(invalid());
            }
            if !enabled(shared, id) {
                return Err(not_enabled());
            }
            let found = read(shared, id, |t| (t.hwnd, t.state.column_at(column)));
            let (hwnd, at) = found.ok_or_else(gone)?;
            super::head::go(shared, id, Some(at.ok_or_else(gone)?));
            // SAFETY: a live window of this thread.
            unsafe { SetFocus(Some(hwnd)) }
                .map(|_| ())
                .map_err(|_| E_FAIL.into())
        })
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.table.root().into())
    }
}

impl IInvokeProvider_Impl for Head_Impl {
    /// As a click on the title. The answer does not wait for the app.
    fn Invoke(&self) -> Result<()> {
        let column = self.column.ok_or_else(invalid)?;
        self.table.run(move |shared, id| {
            let sorts = sorts(shared, id, column);
            let hwnd = read(shared, id, |t| t.hwnd).ok_or_else(gone)?;
            ask(shared, hwnd, id, |_| match sorts {
                true => Ok(Some(What::Title(column))),
                false => Err(invalid()),
            })
        })
    }
}

fn takes_keys(shared: &Win32Content, id: WidgetId) -> bool {
    read(shared, id, |t| header_takes_keys(&t.state)).unwrap_or(false)
}

/// The column whose title has the keyboard.
fn title_with_focus(shared: &Win32Content, id: WidgetId) -> Option<ColumnId> {
    read(shared, id, |t| {
        let at = super::head::title(t).filter(|_| t.focused)?;
        Some(t.state.model.as_ref()?.columns.get(at)?.id)
    })
    .flatten()
}

/// Tell that the keyboard is at another title of table `id`, or at its rows again, while
/// the table keeps the focus.
pub(super) fn focus_moved(shared: &Rc<Win32Content>, id: WidgetId) {
    // SAFETY: plain query.
    if !unsafe { UiaClientsAreListening() }.as_bool() {
        return;
    }
    let Some(hwnd) = read(shared, id, |t| t.hwnd) else {
        return;
    };
    let table = TableRef {
        hwnd: hwnd.0 as isize,
        session: session_ref(shared),
        id,
    };
    let root: IRawElementProviderFragmentRoot = table.root().into();
    // SAFETY: providers of this thread; UI Automation takes its own reference.
    unsafe {
        let now: Result<IRawElementProviderSimple> = root.GetFocus().and_then(|on| on.cast());
        if let Ok(now) = now.or_else(|_| root.cast()) {
            let _ = UiaRaiseAutomationEvent(&now, UIA_AutomationFocusChangedEventId);
        }
    }
}

/// Behind a dialog nothing scrolls.
fn reachable(shared: &Win32Content, id: WidgetId) -> Result<()> {
    match super::input::in_reach(shared, id) {
        true => Ok(()),
        false => Err(not_enabled()),
    }
}

/// [`reachable`], for what goes on after the app was told of the first part.
fn still_reachable(shared: &Win32Content, id: WidgetId, began: Began) -> Result<()> {
    let hwnd = read(shared, id, |t| t.hwnd).ok_or_else(gone)?;
    match began.goes_on(shared, hwnd) {
        true => Ok(()),
        false => Err(not_enabled()),
    }
}

/// Scroll row `index` into view, nearest edge, as the core would.
fn scroll_into_view(shared: &Rc<Win32Content>, id: WidgetId, index: u32) {
    let moved = with(shared, id, |t| {
        let before = t.state.offset();
        t.state.scroll_to_row(id, index, RowAlign::Nearest);
        t.state.refresh();
        t.state.dirty = true;
        before != t.state.offset()
    })
    .unwrap_or(false);
    if moved {
        super::place_hosts(shared, id);
        step_now(shared);
    }
    super::invalidate(shared, id);
}

// ---------------------------------------------------------------------------
// The window's entry points and events
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// The body
// ---------------------------------------------------------------------------

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    Agile = false
)]
struct Body {
    hwnd: isize,
    table: IRawElementProviderFragmentRoot,
}

impl IRawElementProviderSimple_Impl for Body_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        none()
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(match property {
            p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                VARIANT::from(false)
            }
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(HWND(self.hwnd as *mut _)) }
    }
}

impl IRawElementProviderFragment_Impl for Body_Impl {
    fn Navigate(&self, _direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        none()
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        Ok(UiaRect::default())
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        // SAFETY: a provider of ours (here and below).
        unsafe { self.table.cast::<IRawElementProviderFragment>()?.SetFocus() }
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Body_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        unsafe { self.table.ElementProviderFromPoint(x, y) }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        unsafe { self.table.GetFocus() }
    }
}

/// `WM_GETOBJECT` on the table window: its provider for UI Automation's
/// root-object request.
pub(in super::super) fn get_object(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let id = super::table_of(shared, hwnd)?;
    let table = read(shared, id, |t| t.hwnd)?;
    let root = TableRef {
        hwnd: table.0 as isize,
        session: session_ref(shared),
        id,
    }
    .root();
    let provider: IRawElementProviderSimple = match table == hwnd {
        true => root.into(),
        false => Body {
            hwnd: hwnd.0 as isize,
            table: root.into(),
        }
        .into(),
    };
    // SAFETY: the documented reply to WM_GETOBJECT for UiaRootObjectId.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

/// The table window is going: UI Automation lets go of its providers.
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

/// The selection changed: the lead row's ElementSelected (or the
/// container's Invalidated for a change of several).
pub(super) fn selection_changed(shared: &Rc<Win32Content>, id: WidgetId) {
    if !listening() {
        return;
    }
    let Some((hwnd, lead, many)) = read(shared, id, |t| {
        let count: u32 = t.state.selection.iter().map(|r| r.count).sum();
        (t.hwnd, t.state.lead, count > 1)
    }) else {
        return;
    };
    let table = TableRef {
        hwnd: hwnd.0 as isize,
        session: session_ref(shared),
        id,
    };
    if many {
        let root: IRawElementProviderSimple = table.root().into();
        // SAFETY: a provider of ours.
        unsafe {
            let _ = UiaRaiseAutomationEvent(&root, UIA_Selection_InvalidatedEventId);
        }
        return;
    }
    if let Some(key) = lead.and_then(|i| key_at(shared, id, i)) {
        let row: IRawElementProviderSimple = table.row(key).into();
        // SAFETY: a provider of ours.
        unsafe {
            let _ = UiaRaiseAutomationEvent(&row, UIA_SelectionItem_ElementSelectedEventId);
        }
    }
}

/// The rows scrolled: the children UI Automation sees changed.
pub(super) fn scrolled(shared: &Rc<Win32Content>, id: WidgetId) {
    if !listening() {
        return;
    }
    let Some(hwnd) = read(shared, id, |t| t.hwnd) else {
        return;
    };
    let root: IRawElementProviderSimple = TableRef {
        hwnd: hwnd.0 as isize,
        session: session_ref(shared),
        id,
    }
    .root()
    .into();
    // SAFETY: a provider of ours; no runtime id for a whole subtree.
    unsafe {
        let _ = UiaRaiseStructureChangedEvent(
            &root,
            StructureChangeType_ChildrenInvalidated,
            std::ptr::null_mut(),
            0,
        );
    }
}
