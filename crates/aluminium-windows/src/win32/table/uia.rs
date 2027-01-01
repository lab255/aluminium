//! UI Automation for a drawn table (`WAVE6.md` §3.6, Win32 row).
//!
//! * The table window is a fragment root: a `DataGrid` with the Grid,
//!   Table, Selection, Scroll and ItemContainer patterns for
//!   `TableSemantics::Table`, a `List` with Selection, Scroll and
//!   ItemContainer for a list.
//! * Its children are the rows in view (the realized ones, as WinUI's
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
//! * An element is its row's id once the row is known (its index before),
//!   so it follows the row through edits and fails once the row is gone.

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use aluminium_core::protocol::{
    AccessibilityAction, Modifiers, RowAlign, RowId, RowQuery, RowRef, TableSelection,
    TableSemantics, WidgetId,
};

use super::super::asked::{ask, What};
use super::super::modals::Began;
use super::super::ui_thread::{on_ui, session_ref, SessionRef};
use super::super::util::text_variant as text;
use super::{read, step_now, table_dpi, with};
use crate::win32::Win32Content;

use windows::core::{implement, IUnknown, IUnknownImpl, Interface, Ref, Result, BOOL};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VT_I4, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;

/// The `LocateRow` request numbers of this process.
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);
/// How many selected rows `GetSelection` lists at most.
const SELECTION_LIMIT: usize = 4096;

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

/// A row, by its id once known, else by its index at `revision`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(in super::super) struct RowKey {
    index: u32,
    id: Option<RowId>,
}

/// One row as UI Automation reads it, on the UI thread.
struct RowRead {
    index: u32,
    name: String,
    help: String,
    identifier: String,
    enabled: bool,
    selected: bool,
    focused: bool,
    in_view: bool,
    count: u32,
    /// The cells' texts, in column order.
    cells: Vec<String>,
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
    read(shared, id, |t| {
        let at_index = (key.index < t.state.count).then_some(key.index);
        match key.id {
            // A row the table holds is where it is now; one it does not
            // (a located row, not yet realized) is where it was found,
            // unless another row is held there.
            Some(row) => t
                .state
                .index_of(row)
                .or(at_index.filter(|&i| t.state.row(i).is_none())),
            None => at_index,
        }
    })
    .ok_or_else(gone)?
    .ok_or_else(gone)
}

/// The key of the row at `index` now.
pub(in super::super) fn key_at(shared: &Win32Content, id: WidgetId, index: u32) -> Option<RowKey> {
    read(shared, id, |t| {
        (index < t.state.count).then(|| RowKey {
            index,
            id: t.state.row(index).map(|r| r.id),
        })
    })
    .flatten()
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

fn read_row(shared: &Rc<Win32Content>, id: WidgetId, key: RowKey) -> Result<RowRead> {
    let index = index_of(shared, id, key)?;
    realize(shared, id, index);
    let dpi = table_dpi(shared, id);
    let scale = f64::from(dpi) / 96.0;
    read(shared, id, |t| {
        let row = t.state.row(index);
        let cells: Vec<String> = row
            .map(|r| r.cells.iter().map(|c| c.text.clone()).collect())
            .unwrap_or_default();
        let name = row
            .map(|r| {
                if r.label.is_empty() {
                    cells.first().cloned().unwrap_or_default()
                } else {
                    r.label.clone()
                }
            })
            .unwrap_or_default();
        let in_view = t.state.rows_in_view().contains(&index);
        let rect = if in_view {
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
        RowRead {
            index,
            name,
            help: row.map(|r| r.help.clone()).unwrap_or_default(),
            identifier: row.map(|r| r.identifier.clone()).unwrap_or_default(),
            enabled: row.is_none_or(|r| r.enabled),
            selected: t.state.is_selected(index),
            focused: t.focused && t.state.lead == Some(index),
            in_view,
            count: t.state.count,
            cells,
            rect,
        }
    })
    .ok_or_else(gone)
}

fn semantics(shared: &Win32Content, id: WidgetId) -> Option<TableSemantics> {
    read(shared, id, |t| t.state.model.as_ref().map(|m| m.semantics)).flatten()
}

fn is_grid(shared: &Win32Content, id: WidgetId) -> bool {
    semantics(shared, id) == Some(TableSemantics::Table)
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
    let index = index_of(shared, id, key).ok()?;
    read(shared, id, |t| {
        let enabled = t.state.row(index).is_none_or(|row| row.enabled);
        enabled.then(|| (t.state.revision, RowRef::new(index, key.id)))
    })
    .flatten()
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
        let (grid, multiple) = self.table.run(|shared, id| {
            let multiple = read(shared, id, |t| {
                t.state.selects() == TableSelection::Multiple
            })
            .unwrap_or(false);
            Ok((is_grid(shared, id), multiple))
        })?;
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
            // The name, help and identifier are the window's (`a11y.rs`).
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
        let shown = table.run(|shared, id| {
            let rows = read(shared, id, |t| t.state.rows_in_view()).unwrap_or_default();
            Ok(rows
                .first()
                .zip(rows.last())
                .map(|(f, l)| (key_at(shared, id, *f), key_at(shared, id, *l))))
        })?;
        let Some((first, last)) = shown else {
            return none();
        };
        match direction {
            d if d == NavigateDirection_FirstChild => match first {
                Some(key) => Ok(table.row(key).into()),
                None => none(),
            },
            d if d == NavigateDirection_LastChild => match last {
                Some(key) => Ok(table.row(key).into()),
                None => none(),
            },
            _ => none(),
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
            let columns = read(shared, id, |t| {
                t.state.model.as_ref().map_or(0, |m| m.columns.len())
            })
            .unwrap_or(0);
            if column as usize >= columns {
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
        self.table.run(|shared, id| {
            Ok(read(shared, id, |t| {
                t.state.model.as_ref().map_or(0, |m| m.columns.len() as i32)
            })
            .unwrap_or(0))
        })
    }
}

impl ITableProvider_Impl for Root_Impl {
    fn GetRowHeaders(&self) -> Result<*mut SAFEARRAY> {
        empty_array()
    }

    fn GetColumnHeaders(&self) -> Result<*mut SAFEARRAY> {
        // The header is drawn; its titles are each cell's column header.
        empty_array()
    }

    fn RowOrColumnMajor(&self) -> Result<RowOrColumnMajor> {
        Ok(RowOrColumnMajor_RowMajor)
    }
}

impl ISelectionProvider_Impl for Root_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let table = self.table;
        let keys = table.run(|shared, id| {
            let indexes: Vec<u32> = read(shared, id, |t| {
                t.state
                    .selection
                    .iter()
                    .flat_map(|r| r.first..r.first + r.count)
                    .take(SELECTION_LIMIT)
                    .collect()
            })
            .unwrap_or_default();
            Ok(indexes
                .into_iter()
                .filter_map(|i| key_at(shared, id, i))
                .collect::<Vec<_>>())
        })?;
        array_of(keys.into_iter().map(|k| table.row(k).into()).collect())
    }

    fn CanSelectMultiple(&self) -> Result<BOOL> {
        self.table.run(|shared, id| {
            Ok(read(shared, id, |t| {
                t.state.selects() == TableSelection::Multiple
            })
            .unwrap_or(false)
            .into())
        })
    }

    fn IsSelectionRequired(&self) -> Result<BOOL> {
        Ok(false.into())
    }
}

/// `UIA_ScrollPatternNoScroll`.
const NO_SCROLL: f64 = -1.0;

impl IScrollProvider_Impl for Root_Impl {
    fn Scroll(&self, horizontal: ScrollAmount, vertical: ScrollAmount) -> Result<()> {
        self.table.run(move |shared, id| {
            reachable(shared, id)?;
            let step = |amount: ScrollAmount, line: f64, page: f64| match amount {
                a if a == ScrollAmount_LargeDecrement => -page,
                a if a == ScrollAmount_SmallDecrement => -line,
                a if a == ScrollAmount_LargeIncrement => page,
                a if a == ScrollAmount_SmallIncrement => line,
                _ => 0.0,
            };
            let (dx, dy, x, y) = read(shared, id, |t| {
                let line = f64::from(t.state.estimate());
                let (vw, vh) = t.state.viewport();
                (
                    step(horizontal, line, vw),
                    step(vertical, line, vh),
                    t.state.sideways(),
                    t.state.offset(),
                )
            })
            .ok_or_else(gone)?;
            let began = Began::now(shared);
            if dy != 0.0 {
                super::input::scroll(shared, id, super::input::Scroll::To(y + dy));
            }
            if dx != 0.0 {
                still_reachable(shared, id, began)?;
                super::input::scroll(shared, id, super::input::Scroll::Sideways(x + dx));
            }
            Ok(())
        })
    }

    fn SetScrollPercent(&self, horizontal: f64, vertical: f64) -> Result<()> {
        self.table.run(move |shared, id| {
            reachable(shared, id)?;
            let (max_x, max_y) = read(shared, id, |t| {
                (t.state.max_sideways(), t.state.max_offset())
            })
            .ok_or_else(gone)?;
            let began = Began::now(shared);
            if vertical != NO_SCROLL {
                super::input::scroll(
                    shared,
                    id,
                    super::input::Scroll::To(max_y * vertical.clamp(0.0, 100.0) / 100.0),
                );
            }
            if horizontal != NO_SCROLL {
                still_reachable(shared, id, began)?;
                super::input::scroll(
                    shared,
                    id,
                    super::input::Scroll::Sideways(max_x * horizontal.clamp(0.0, 100.0) / 100.0),
                );
            }
            Ok(())
        })
    }

    fn HorizontalScrollPercent(&self) -> Result<f64> {
        self.table.run(|shared, id| {
            Ok(read(shared, id, |t| {
                let max = t.state.max_sideways();
                if max > 0.0 {
                    t.state.sideways() / max * 100.0
                } else {
                    NO_SCROLL
                }
            })
            .unwrap_or(NO_SCROLL))
        })
    }

    fn VerticalScrollPercent(&self) -> Result<f64> {
        self.table.run(|shared, id| {
            Ok(read(shared, id, |t| {
                let max = t.state.max_offset();
                if max > 0.0 {
                    t.state.offset() / max * 100.0
                } else {
                    NO_SCROLL
                }
            })
            .unwrap_or(NO_SCROLL))
        })
    }

    fn HorizontalViewSize(&self) -> Result<f64> {
        self.table.run(|shared, id| {
            Ok(read(shared, id, |t| {
                let total = t.state.columns_width();
                if total > 0.0 {
                    (t.state.viewport().0 / total * 100.0).min(100.0)
                } else {
                    100.0
                }
            })
            .unwrap_or(100.0))
        })
    }

    fn VerticalViewSize(&self) -> Result<f64> {
        self.table.run(|shared, id| {
            Ok(read(shared, id, |t| {
                let total = t.state.content_height();
                if total > 0.0 {
                    (t.state.viewport().1 / total * 100.0).min(100.0)
                } else {
                    100.0
                }
            })
            .unwrap_or(100.0))
        })
    }

    fn HorizontallyScrollable(&self) -> Result<BOOL> {
        self.table.run(|shared, id| {
            Ok(read(shared, id, |t| t.state.max_sideways() > 0.0)
                .unwrap_or(false)
                .into())
        })
    }

    fn VerticallyScrollable(&self) -> Result<BOOL> {
        self.table.run(|shared, id| {
            Ok(read(shared, id, |t| t.state.max_offset() > 0.0)
                .unwrap_or(false)
                .into())
        })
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
            Some((property == UIA_NamePropertyId, text))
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
            let Some((by_name, text)) = wanted else {
                let next = after.map_or(0, |i| i + 1);
                return Ok(key_at(shared, id, next));
            };
            let request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
            let query = if by_name {
                RowQuery::Name {
                    text,
                    after: after_id,
                }
            } else {
                RowQuery::Identifier {
                    text,
                    after: after_id,
                }
            };
            with(shared, id, |t| t.state.locate(request, query)).ok_or_else(gone)?;
            step_now(shared);
            let found = read(shared, id, |t| t.state.located(request)).flatten();
            Ok(found.and_then(|(_, row)| row).map(|r| RowKey {
                index: r.index,
                id: r.id,
            }))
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
    fn read(&self) -> Result<RowRead> {
        let key = self.key;
        self.table.run(move |shared, id| read_row(shared, id, key))
    }

    /// Select the row as a click with `modifiers` does: the table keeps the
    /// selection and reports it.
    fn click(
        &self,
        modifiers: Modifiers,
        only_if: impl Fn(&RowRead, bool) -> Result<bool> + Send + 'static,
    ) -> Result<()> {
        let key = self.key;
        self.table.run(move |shared, id| {
            let row = read_row(shared, id, key)?;
            if !row.enabled || !enabled(shared, id) {
                return Err(not_enabled());
            }
            let multiple = read(shared, id, |t| {
                t.state.selects() == TableSelection::Multiple
            })
            .unwrap_or(false);
            if !only_if(&row, multiple)? {
                return Ok(());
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
                if offered && self.read()?.enabled {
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
        let r = self.read()?;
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
            p if p == UIA_HasKeyboardFocusPropertyId => VARIANT::from(r.focused),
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
        let (index, columns, grid, view) = table.run(move |shared, id| {
            let index = index_of(shared, id, key)?;
            let columns = read(shared, id, |t| {
                t.state.model.as_ref().map_or(0, |m| m.columns.len())
            })
            .unwrap_or(0) as u32;
            let view = read(shared, id, |t| t.state.rows_in_view()).unwrap_or_default();
            Ok((index, columns, is_grid(shared, id), view))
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
        let id = [
            UiaAppendRuntimeId as i32,
            (self.table.id.0 & 0x7fff_ffff) as i32,
            tag,
            (row & 0x7fff_ffff) as i32,
            ((row >> 31) & 0x7fff_ffff) as i32,
            self.column.map_or(0, |c| c as i32 + 1),
        ];
        // SAFETY: an array of i32, filled from live values; the caller
        // frees it.
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, id.len() as u32);
            if array.is_null() {
                return Err(E_FAIL.into());
            }
            for (i, part) in id.iter().enumerate() {
                SafeArrayPutElement(array, &(i as i32), part as *const i32 as *const _)?;
            }
            Ok(array)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let r = self.read()?;
        let (mut left, top, mut width, height) = r.rect;
        if let (Some(c), true) = (self.column, width > 0.0) {
            let key = self.key;
            let (x, w) = self.table.run(move |shared, id| {
                let scale = f64::from(table_dpi(shared, id)) / 96.0;
                let _ = key;
                Ok(read(shared, id, |t| {
                    let m = t.state.model.as_ref()?;
                    let spec = m.columns.get(c as usize)?;
                    Some((
                        (t.state.column_x(spec.id) - t.state.sideways()) * scale,
                        f64::from(t.state.width_of(c as usize)) * scale,
                    ))
                })
                .flatten()
                .unwrap_or((0.0, 0.0)))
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
        // The keyboard goes to the table, on this row, as a click.
        let key = self.key;
        self.table.run(move |shared, id| {
            read_row(shared, id, key)?;
            if !enabled(shared, id) {
                return Err(not_enabled());
            }
            let began = Began::now(shared);
            let hwnd = read(shared, id, |t| t.hwnd).ok_or_else(gone)?;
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
                t.state.click_selection(id, index, Modifiers::NONE)
            })
            .ok_or_else(gone)?;
            shared.shell.deliver_now(event);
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
            let row = read_row(shared, id, key)?;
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
        self.click(Modifiers::NONE, |_, _| Ok(true))
    }

    fn AddToSelection(&self) -> Result<()> {
        self.click(Modifiers::CONTROL, |row, multiple| {
            if row.selected {
                return Ok(false);
            }
            if multiple {
                Ok(true)
            } else {
                Err(invalid())
            }
        })
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        self.click(Modifiers::CONTROL, |row, multiple| {
            if !row.selected {
                return Ok(false);
            }
            if multiple {
                Ok(true)
            } else {
                Err(invalid())
            }
        })
    }

    fn IsSelected(&self) -> Result<BOOL> {
        Ok(self.read()?.selected.into())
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
        Ok(self.read()?.index as i32)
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
        empty_array()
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
    let provider: IRawElementProviderSimple = TableRef {
        hwnd: hwnd.0 as isize,
        session: session_ref(shared),
        id,
    }
    .root()
    .into();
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
