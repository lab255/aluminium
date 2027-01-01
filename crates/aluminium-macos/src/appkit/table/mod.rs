//! `WidgetKind::Table` on AppKit (W6-G, `WAVE6.md` §3.4's AppKit column):
//! a view-based `NSTableView` in an `NSScrollView`.
//!
//! * **Views.** [`view::AluTableView`] is the table, its own data source
//!   and delegate. Its rows are [`view::AluRowView`]s and its cells
//!   [`view::AluCellView`]s, reused by AppKit, configured from the rows the
//!   core put. The header is `NSTableHeaderView` at AppKit's own height
//!   under every theme, which `theme::table_header_height` has for macOS:
//!   AppKit draws its line, and lets the first row start, for that height
//!   only (W6-BF). The scroll bars are the system's overlay ones, kept overlay
//!   when the system shows legacy ones ([`view::TableScroll`]).
//! * **Look.** Without a `TableLook` (the theme is the platform's own
//!   preset), AppKit draws: `.inset` for `TableStyle::Plain`, `.sourceList`
//!   for `Sidebar`, `.fullWidth` for `Pane`, with its own selection,
//!   separators and alternating rows. With one (a kit, and a `List`, whose
//!   composed twin is the core's own drawing: `lists-pair`), the style is
//!   `.plain` and the row view draws the look's fills and the cells its
//!   colours.
//! * **Model.** What the table holds, its heights, the anchor, the
//!   selection as it holds it and the requests the row step sends are
//!   [`TableState`], the headless reference's rules on a height
//!   index. `NSTableView` asks its data source for the count and heights,
//!   and builds cells from the rows held; a row not held is a placeholder
//!   (no text, its height and selection) and a miss.
//! * **Positions.** `NSTableView` estimates the heights of rows it has not
//!   measured from the average of those it has, so its offset of a row far
//!   from the viewport is not the model's. The two are mapped through the
//!   anchor, the topmost row in view and its distance from the top edge,
//!   which both see alike ([`native_scrolled`], [`push_scroll`]): rows in
//!   view never move because of the estimate.
//! * **The row step** ([`Shared::tables_step`]) runs where `row_step.rs`
//!   runs the core's: at the end of the outermost `apply`, as the clip view
//!   moves, and before the main loop waits. It hands each request to the
//!   core and applies the reply at once, up to `ROW_STEP_ROUNDS` rounds.
//!   After each reply it brings the native table up to date ([`flush`]):
//!   heights, cells of rows put, the selection, the scroll position, the
//!   hosts.
//! * **Edits.** A small `Splice` or `Move` is `insertRowsAtIndexes:`,
//!   `removeRowsAtIndexes:` or `moveRowAtIndex:toIndex:`, made as the edit
//!   is applied, so AppKit's rows shift as the model's do; a large one and
//!   a `Reset` reload the table.
//! * **Input.** Clicks and drags select natively, and are reported
//!   (`RowSelectionChanged`); keys that move the selection, typing and
//!   Command-A are the core's (`RowSelectIntent`, `TableTypeSelect`).
//!   Return activates only while `TableActivates` says so. Assistive
//!   technology presses a row by the text of its cells
//!   ([`view::AluCellText`]).
//! * **Hosted cells** live in one layer over the rows ([`view::HostLayer`]),
//!   one host per `CellKey`, placed at the cell's frame; a host whose row
//!   is out of view is moved far outside the clip, never hidden.

pub(super) mod cells;
pub(super) mod driver;
pub(super) mod hosted_text;
pub(super) mod view;

use std::collections::BTreeSet;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use aluminium_core::inspect::{FrameTime, PresentedFrame, PresentedRow};
use aluminium_core::protocol::{
    ActivationTargets, CellKey, ColumnId, Event, HostedPlacement, Key, Modifiers, Mutation, Prop,
    RowEdit, RowId, RowRef, SelectIntent, SortDirection, TableModel, TableSelection,
    TableSemantics, TableStyle, WidgetId,
};
use aluminium_core::rows::{KeyOutcome, TablePolicy, TableState, ROW_STEP_ROUNDS};
use aluminium_core::theme::ThemePlace;

use objc2::rc::Retained;
use objc2::{msg_send, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAccessibility, NSAnimationContext, NSEvent, NSEventModifierFlags, NSEventType, NSImage,
    NSScrollerStyle, NSTableColumn, NSTableColumnResizingOptions, NSTableHeaderView, NSTableView,
    NSTableViewAnimationOptions, NSTableViewColumnAutoresizingStyle, NSTableViewGridLineStyle,
    NSTableViewStyle, NSUserInterfaceItemIdentification, NSView, NSWindow,
};
use objc2_foundation::{
    NSIndexSet, NSInteger, NSNotification, NSPoint, NSRange, NSRect, NSSize, NSString,
};

use super::app::Shared;
use super::widget::{NativeWidget, WidgetEntry};
use super::window::FlippedView;
use view::{AluCellView, AluRowView, AluTableView, HostLayer, RowPaint, TableClip, TableScroll};

/// An edit of more rows than this reloads the table instead of inserting,
/// removing or moving them one range at a time.
const RELOAD_ABOVE: u32 = 2_000;

/// How many frame times are kept for the driver.
const FRAME_TIMES_KEPT: usize = 8192;

/// Where a host whose row is out of view goes: far above the rows, where
/// the clip view never shows (it is mapped still: hiding a focused view
/// drops its focus).
const AWAY: f64 = -1_000_000.0;

/// A table's native parts.
pub(super) struct Table {
    pub(super) scroll: Retained<TableScroll>,
    pub(super) clip: Retained<TableClip>,
    pub(super) view: Retained<AluTableView>,
    /// The header view, kept while the model hides it.
    pub(super) header: Retained<NSTableHeaderView>,
}

/// What is left to bring the native table up to date ([`flush`]).
#[derive(Default)]
pub(super) struct Pending {
    reload: bool,
    heights: BTreeSet<u32>,
    content: BTreeSet<u32>,
    /// Every row view in view is configured again (an edit shifted them,
    /// the look or the model changed).
    rows: bool,
    columns: bool,
    /// The model's selection changed (`SelectRows`): AppKit's follows. Not
    /// otherwise, so a step that runs inside AppKit's tracking of a click
    /// never puts back the selection the click is changing.
    selection: bool,
    style: bool,
}

/// A table's state (in [`view::TableIvars`]).
pub(super) struct Inner {
    pub(super) state: TableState,
    /// The rows AppKit holds, as reported (`RowHeld`).
    platform_held: BTreeSet<RowId>,
    /// Which click of a series on its row the last press is; 0 for none.
    click: u32,
    /// The modifiers of that press: the click it ends in activates by them.
    modifiers: Modifiers,
    /// Shift is down in the press AppKit handles now: the selection it
    /// makes is extended.
    extends: bool,
    pub(super) paint: Option<Rc<cells::Paint>>,
    pub(super) pending: Pending,
    /// When the frame's work began: the first change since the last frame
    /// was presented.
    pub(super) work_began: Option<Instant>,
    /// The table's frame size.
    pub(super) size: (f64, f64),
    /// The height AppKit gives a table's header.
    pub(super) header: f64,
    /// Each column's inset after its cells' text (`None`: the paint's):
    /// a trailing column's text ends where its header title does.
    pub(super) trailing: Vec<Option<f64>>,
}

impl Inner {
    pub(super) fn new() -> Self {
        Self {
            state: TableState::new(TablePolicy::APPKIT),
            platform_held: BTreeSet::new(),
            click: 0,
            modifiers: Modifiers::NONE,
            extends: false,
            paint: None,
            pending: Pending::default(),
            work_began: None,
            size: (0.0, 0.0),
            header: 0.0,
            trailing: Vec::new(),
        }
    }

    /// Note that AppKit holds `row`, or lets go of it; whether that changed
    /// anything.
    fn hold(&mut self, row: RowId, held: bool) -> bool {
        if held {
            self.platform_held.insert(row)
        } else {
            self.platform_held.remove(&row)
        }
    }

    fn touched(&mut self) {
        self.state.dirty = true;
        if self.work_began.is_none() {
            self.work_began = Some(Instant::now());
        }
    }
}

/// Every table's shared state, in [`Shared`].
#[derive(Default)]
pub(super) struct Tables {
    /// The row step is running: a request made meanwhile waits for the
    /// next run.
    stepping: bool,
    frame_times: Vec<FrameTime>,
    started: Option<Instant>,
    /// The rows of the hosted sliders the pointer is dragging: let go
    /// when the button comes up.
    dragged: Vec<(WidgetId, RowId)>,
}

impl Tables {
    fn since_start(&mut self) -> Duration {
        self.started.get_or_insert_with(Instant::now).elapsed()
    }
}

// ---------------------------------------------------------------------------
// Creation, props

pub(super) fn create_table(
    mtm: MainThreadMarker,
    shared: Weak<Shared>,
    id: WidgetId,
) -> NativeWidget {
    let scroll = TableScroll::new(mtm);
    scroll.setScrollerStyle(NSScrollerStyle::Overlay);
    let clip = TableClip::new(mtm);
    scroll.setContentView(&clip);
    let view = AluTableView::new(mtm, shared, id);
    view.setStyle(NSTableViewStyle::Plain);
    view.setIntercellSpacing(NSSize::new(0.0, 0.0));
    view.setColumnAutoresizingStyle(NSTableViewColumnAutoresizingStyle::NoColumnAutoresizing);
    view.setAllowsTypeSelect(false);
    view.setAllowsEmptySelection(true);
    view.setAllowsColumnReordering(false);
    view.setUsesAutomaticRowHeights(false);
    view.setRowHeight(24.0);
    // The core lays the table out left to right whatever the system
    // language (`WAVE6.md` §1.3 rule 2).
    view.setUserInterfaceLayoutDirection(
        objc2_app_kit::NSUserInterfaceLayoutDirection::LeftToRight,
    );
    let header = view
        .headerView()
        .unwrap_or_else(|| NSTableHeaderView::new(mtm));
    view.inner().header = header.frame().size.height;
    let layer = HostLayer::new(mtm);
    view.addSubview(&layer);
    if let Some(l) = super::image::backing_layer(&layer) {
        // Over the row views, which AppKit adds and reorders as it likes.
        // SAFETY: `zPosition` is a CGFloat property of CALayer.
        let _: () = unsafe { msg_send![&*l, setZPosition: 1000.0f64] };
    }
    view.ivars().layer.replace(Some(layer));
    scroll.setDocumentView(Some(&view));
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setDrawsBackground(false);
    clip.ivars()
        .table
        .replace(Some(objc2::rc::Weak::from(&*view)));
    clip.setPostsBoundsChangedNotifications(true);
    // SAFETY: the selector is defined on `TableClip` and takes the
    // notification; the centre drops the observer when it deallocates,
    // and the name is AppKit's immutable constant.
    unsafe {
        objc2_foundation::NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &clip,
            objc2::sel!(aluTableClipMoved:),
            Some(objc2_app_kit::NSViewBoundsDidChangeNotification),
            Some(&clip),
        );
    }
    // The scroll view is not an element: the table is.
    scroll.setAccessibilityElement(false);
    NativeWidget::Table(Box::new(Table {
        scroll,
        clip,
        view,
        header,
    }))
}

/// A table prop; false if `prop` is not one.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: &Prop) -> bool {
    let NativeWidget::Table(table) = &entry.widget else {
        return false;
    };
    let view = &table.view;
    let id = view.id();
    match prop {
        Prop::TableModel(model) => {
            let mut inner = view.inner();
            let old = inner.state.model.clone();
            inner.state.set_model(id, (**model).clone());
            let estimate_changed = old.as_ref().map(|m| (m.row_height, m.row_gap))
                != Some((model.row_height, model.row_gap));
            inner.pending.reload |= estimate_changed && old.is_some();
            inner.pending.columns = true;
            inner.pending.style = true;
            inner.pending.rows = true;
            // The rows' heights follow the theme, read with the paint.
            inner.paint = None;
            inner.touched();
            drop(inner);
            view.ivars().estimate.set(f64::from(model.row_height));
            view.ivars()
                .selects
                .set(model.selection != TableSelection::None);
            // A list is a list to assistive technology, as the composed
            // list is (`WAVE6.md` §3.6): `TableModel::semantics`. Set, not
            // overridden: AppKit answers a client's `AXRole` without
            // asking `accessibilityRole`.
            // SAFETY: AppKit's immutable constants.
            let role = unsafe {
                match model.semantics {
                    TableSemantics::List => objc2_app_kit::NSAccessibilityListRole,
                    _ => objc2_app_kit::NSAccessibilityTableRole,
                }
            };
            view.setAccessibilityRole(Some(role));
        }
        Prop::TableLook(look) => {
            view.ivars()
                .look
                .replace(look.as_deref().cloned().map(Rc::new));
            let mut inner = view.inner();
            inner.state.set_look(look.as_deref().cloned());
            inner.pending.style = true;
            inner.pending.rows = true;
            inner.paint = None;
            inner.touched();
        }
        Prop::TableActivates(on) => view.inner().state.activates = *on,
        Prop::AccessibilityActions(actions) => {
            let press = aluminium_core::AccessibilityAction::Press;
            view.ivars().pressed.set(actions.offers(press));
        }
        // A disabled table takes no click, key or driver action, and says
        // so to assistive technology.
        Prop::Enabled(on) => {
            view.setEnabled(*on);
            if let Ok(mut inner) = view.ivars().inner.try_borrow_mut() {
                inner.pending.rows = true;
                inner.touched();
            }
        }
        _ => return false,
    }
    true
}

/// The frame changed: the viewport follows (less the header, as the
/// reference counts it), and the columns that fill it.
pub(super) fn layout(view: &AluTableView) {
    let Some(parts) = table_of(view) else { return };
    let size = parts.scroll.frame().size;
    ensure_paint(view);
    {
        let mut inner = view.inner();
        let header = header_height(&inner);
        inner.size = (size.width, size.height);
        inner
            .state
            .set_viewport(size.width, (size.height - header).max(0.0));
        inner.pending.columns = true;
        inner.touched();
    }
    flush(view);
}

/// Test-only (`ALUMINIUM_TEST_OPAQUE_MATERIALS`, as `surface.rs` draws
/// materials): the header's material is drawn as its opaque fallback, the
/// table's background, as with Reduce Transparency. A capture of the view
/// (`cacheDisplay`) draws no material: the rows scrolled under the header
/// showed through it. A band of our own behind AppKit's header draws the
/// background (`TableScroll::set_header_band`); AppKit resets its header
/// clip view's own background as it tiles.
fn paint_header(view: &AluTableView) {
    if !super::surface::opaque_materials() {
        return;
    }
    let Some(t) = table_of(view) else { return };
    let drawn = view.ivars().look.borrow().is_some();
    let color = if drawn {
        objc2_app_kit::NSColor::windowBackgroundColor()
    } else {
        view.backgroundColor()
    };
    t.scroll.set_header_band(color);
}

/// Read the theme's fonts and metrics, once per theme.
fn ensure_paint(view: &AluTableView) {
    let Some(shared) = view.shared() else { return };
    let id = view.id();
    let theme = shared
        .core
        .theme_at(ThemePlace::Widget(id))
        .or_else(|| shared.core.theme_at(ThemePlace::App));
    let Some(theme) = theme else { return };
    let Ok(mut inner) = view.ivars().inner.try_borrow_mut() else {
        return;
    };
    let model = inner.state.model.as_ref();
    let sidebar = model.is_some_and(|m| m.style == TableStyle::Sidebar);
    let paint = inner.paint.as_ref();
    if paint.is_some_and(|p| p.theme == theme && p.sidebar == sidebar) {
        return;
    }
    // Text under a header lines up under its titles; a list (no header)
    // is inset as the composed rows it matches.
    let under_header = inner.state.model.as_ref().is_some_and(|m| m.header);
    inner.paint = Some(Rc::new(cells::Paint::new(theme, under_header, sidebar)));
    inner.pending.rows = true;
    inner.pending.columns = true;
}

/// The header's height: none without a header.
fn header_height(inner: &Inner) -> f64 {
    if !inner.state.model.as_ref().is_some_and(|m| m.header) {
        return 0.0;
    }
    inner.header
}

fn native_header_height(view: &NSTableView) -> f64 {
    view.headerView().map_or(0.0, |h| h.frame().size.height)
}

// ---------------------------------------------------------------------------
// Mutations

impl Shared {
    /// The table view of widget `id`.
    pub(super) fn table_view(&self, id: WidgetId) -> Option<Retained<AluTableView>> {
        let st = self.state.try_borrow().ok()?;
        match &st.widgets.get(&id)?.widget {
            NativeWidget::Table(t) => Some(t.view.clone()),
            _ => None,
        }
    }

    pub(super) fn apply_table_mutation(self: &Rc<Self>, m: &Mutation) {
        let id = match m {
            Mutation::EditRows { id, .. }
            | Mutation::PutRows { id, .. }
            | Mutation::ReleaseRows { id, .. }
            | Mutation::ForgetRowHeights { id }
            | Mutation::SelectRows { id, .. }
            | Mutation::ScrollToRow { id, .. }
            | Mutation::RowLocated { id, .. } => *id,
            other => {
                aluminium_core::unhandled!("appkit", "Mutation", other);
                return;
            }
        };
        let Some(view) = self.table_view(id) else {
            super::violation(format_args!("a table mutation for {id}, which is no table"));
            return;
        };
        match m {
            Mutation::EditRows {
                revision,
                edit,
                anchor,
                ..
            } => edit_rows(&view, *revision, edit, *anchor),
            Mutation::PutRows { rows, .. } => {
                let mut inner = view.inner();
                for r in rows {
                    let was = inner.state.height_of(r.index);
                    if r.index < inner.state.count && was != r.height {
                        inner.pending.heights.insert(r.index);
                    }
                    inner.pending.content.insert(r.index);
                }
                inner.state.put(id, rows.clone());
                inner.touched();
            }
            Mutation::ReleaseRows { rows, .. } => {
                let mut inner = view.inner();
                inner.state.release(rows);
            }
            Mutation::ForgetRowHeights { .. } => {
                let mut inner = view.inner();
                inner.state.forget_heights();
                // Every height may have changed.
                inner.pending.reload = true;
                inner.touched();
            }
            Mutation::SelectRows { ranges, lead, .. } => {
                let mut inner = view.inner();
                inner.state.select(id, ranges.clone(), *lead);
                inner.pending.selection = true;
                inner.touched();
            }
            Mutation::ScrollToRow { index, align, .. } => {
                let mut inner = view.inner();
                inner.state.scroll_to_row(id, *index, *align);
                inner.touched();
            }
            Mutation::RowLocated {
                request,
                revision,
                row,
                ..
            } => view.inner().state.set_located(*request, *revision, *row),
            _ => {}
        }
        // The native table follows now when nothing else will (a batch
        // applied with the step running, or one the step does not run
        // after); `flush` is cheap with nothing pending.
        flush(&view);
    }
}

/// One `EditRows`: the model first, then AppKit's rows, which must agree
/// with the model's count when AppKit asks.
fn edit_rows(
    view: &AluTableView,
    revision: u64,
    edit: &RowEdit,
    anchor: aluminium_core::protocol::AnchorRule,
) {
    let id = view.id();
    let (applied, before) = {
        let mut inner = view.inner();
        let before = inner.state.count;
        let was = inner.state.revision;
        inner.state.edit(id, revision, edit.clone(), anchor);
        let applied = inner.state.revision != was;
        if applied {
            inner.pending.rows = true;
            inner.touched();
        }
        (applied, before)
    };
    if !applied {
        return;
    }
    let (count, reload) = {
        let inner = view.inner();
        let big = match edit {
            RowEdit::Splice {
                removed, inserted, ..
            } => before == 0 || removed.saturating_add(*inserted) > RELOAD_ABOVE,
            RowEdit::Move { count, .. } => *count > 64,
            _ => true,
        };
        (inner.state.count, big || inner.pending.reload)
    };
    view.ivars().count.set(count);
    if reload {
        view.inner().pending.reload = true;
        return;
    }
    let none = NSTableViewAnimationOptions::empty();
    match *edit {
        RowEdit::Splice {
            at,
            removed,
            inserted,
        } => {
            view.beginUpdates();
            if removed > 0 {
                view.removeRowsAtIndexes_withAnimation(&index_range(at, removed), none);
            }
            if inserted > 0 {
                view.insertRowsAtIndexes_withAnimation(&index_range(at, inserted), none);
            }
            view.endUpdates();
        }
        RowEdit::Move { from, count, to } => {
            view.beginUpdates();
            for i in 0..count {
                if to <= from {
                    view.moveRowAtIndex_toIndex((from + i) as NSInteger, (to + i) as NSInteger);
                } else {
                    view.moveRowAtIndex_toIndex(from as NSInteger, (to + count - 1) as NSInteger);
                }
            }
            view.endUpdates();
        }
        _ => {}
    }
}

fn index_range(first: u32, count: u32) -> Retained<NSIndexSet> {
    NSIndexSet::indexSetWithIndexesInRange(NSRange::new(first as usize, count as usize))
}

// ---------------------------------------------------------------------------
// Bringing the native table up to date

/// Apply what is pending to AppKit: the style and columns, a reload or the
/// heights and cells that changed, the selection, the scroll position and
/// the hosts. Never holds the state's borrow across a call into AppKit.
pub(super) fn flush(view: &AluTableView) {
    ensure_paint(view);
    let Ok(mut inner) = view.ivars().inner.try_borrow_mut() else {
        return;
    };
    let pending = std::mem::take(&mut inner.pending);
    let model = inner.state.model.clone();
    let paint = inner.paint.clone();
    let count = inner.state.count;
    drop(inner);
    view.ivars().count.set(count);
    let Some(model) = model else {
        return;
    };
    let drawn = view.ivars().look.borrow().is_some();
    if pending.style {
        apply_style(view, &model, drawn);
    }
    if pending.columns {
        sync_columns(view, &model);
    }
    if pending.reload {
        view.reloadData();
    } else {
        if !pending.heights.is_empty() {
            let set = objc2_foundation::NSMutableIndexSet::new();
            for i in pending.heights.iter().filter(|i| **i < count) {
                set.addIndex(*i as usize);
            }
            // Heights change without animation (`WAVE6.md` §3.4).
            NSAnimationContext::beginGrouping();
            NSAnimationContext::currentContext().setDuration(0.0);
            view.noteHeightOfRowsWithIndexesChanged(&set);
            NSAnimationContext::endGrouping();
        }
        if pending.rows {
            refresh_rows(view, None, paint.as_ref());
        } else if !pending.content.is_empty() {
            refresh_rows(view, Some(&pending.content), paint.as_ref());
        }
    }
    // An edit shifts the selection with the rows, and a reload drops
    // AppKit's.
    if pending.selection || pending.rows || pending.reload {
        sync_selection(view);
    }
    push_scroll(view);
    place_hosts(view);
}

/// AppKit's style for a table of `style`, `drawn` with a look or not.
pub(super) fn native_style(style: TableStyle, drawn: bool) -> NSTableViewStyle {
    match (drawn, style) {
        (true, _) => NSTableViewStyle::Plain,
        (false, TableStyle::Sidebar) => NSTableViewStyle::SourceList,
        (false, TableStyle::Pane) => NSTableViewStyle::FullWidth,
        (false, _) => NSTableViewStyle::Inset,
    }
}

/// The table's style, header and lines for `model` and its look.
fn apply_style(view: &AluTableView, model: &TableModel, drawn: bool) {
    let style = native_style(model.style, drawn);
    if view.style() != style {
        view.setStyle(style);
    }
    view.setIntercellSpacing(NSSize::new(0.0, f64::from(model.row_gap)));
    view.setRowHeight(f64::from(model.row_height).max(1.0));
    view.setAllowsMultipleSelection(model.selection == TableSelection::Multiple);
    let native_lines = !drawn && model.separators == aluminium_core::protocol::RowSeparators::Lines;
    view.setGridStyleMask(if native_lines {
        NSTableViewGridLineStyle::SolidHorizontalGridLineMask
    } else {
        NSTableViewGridLineStyle::empty()
    });
    view.setUsesAlternatingRowBackgroundColors(
        !drawn && model.separators == aluminium_core::protocol::RowSeparators::Alternating,
    );
    if drawn {
        // The row views draw the look's background; the table draws none
        // of its own.
        view.setBackgroundColor(&objc2_app_kit::NSColor::clearColor());
    } else {
        view.setBackgroundColor(&objc2_app_kit::NSColor::controlBackgroundColor());
    }
    let table = table_of(view);
    if model.header {
        if let Some(t) = &table {
            if view.headerView().is_none() {
                view.setHeaderView(Some(&t.header));
            }
            // After tiling, which redoes the header's clip view.
            paint_header(view);
        }
    } else if view.headerView().is_some() {
        view.setHeaderView(None);
        if let Some(t) = &table {
            t.scroll.tile();
        }
    }
}

/// The native parts of `view`'s table.
fn table_of(view: &AluTableView) -> Option<TableParts> {
    let shared = view.shared()?;
    let st = shared.state.try_borrow().ok()?;
    match &st.widgets.get(&view.id())?.widget {
        NativeWidget::Table(t) => Some(TableParts {
            scroll: t.scroll.clone(),
            clip: t.clip.clone(),
            header: t.header.clone(),
        }),
        _ => None,
    }
}

struct TableParts {
    scroll: Retained<TableScroll>,
    clip: Retained<TableClip>,
    header: Retained<NSTableHeaderView>,
}

/// The column identifier of column `id`.
fn column_identifier(id: ColumnId) -> Retained<NSString> {
    NSString::from_str(&id.0.to_string())
}

fn column_id(column: &NSTableColumn) -> Option<ColumnId> {
    column.identifier().to_string().parse().ok().map(ColumnId)
}

/// The native columns: the model's, in its order, at its widths (a column
/// 0 points wide fills what the others leave), with the sort mark.
fn sync_columns(view: &AluTableView, model: &TableModel) {
    let mtm = view.mtm();
    let native: Vec<Retained<NSTableColumn>> = view.tableColumns().to_vec();
    let same = native.len() == model.columns.len()
        && native
            .iter()
            .zip(&model.columns)
            .all(|(n, c)| column_id(n) == Some(c.id));
    let was = view.ivars().syncing.replace(true);
    if !same {
        for c in &native {
            view.removeTableColumn(c);
        }
        for spec in &model.columns {
            let column = NSTableColumn::initWithIdentifier(
                NSTableColumn::alloc(mtm),
                &column_identifier(spec.id),
            );
            view.addTableColumn(&column);
        }
    }
    let widths: Vec<f32> = {
        let inner = view.inner();
        (0..model.columns.len())
            .map(|i| inner.state.width_of(i))
            .collect()
    };
    let columns: Vec<Retained<NSTableColumn>> = view.tableColumns().to_vec();
    let fill_last = model.columns.last().is_some_and(|c| c.width <= 0.0);
    for (i, (column, spec)) in columns.iter().zip(&model.columns).enumerate() {
        column.setTitle(&NSString::from_str(&spec.title));
        column.setMinWidth(f64::from(spec.min.max(0.0)));
        column.setMaxWidth(spec.max.map_or(f64::from(f32::MAX), f64::from));
        column.setResizingMask(if spec.resizable {
            NSTableColumnResizingOptions::UserResizingMask
        } else {
            NSTableColumnResizingOptions::empty()
        });
        let mut w = f64::from(widths[i]);
        if fill_last && i + 1 == columns.len() {
            // The model's share of the viewport, less the style's padding
            // at both sides (`.inset` pads the rows; the column starts
            // after it).
            let inset = view.rectOfColumn(0).origin.x.max(0.0);
            w = (w - 2.0 * inset).max(column.minWidth());
        }
        if (column.width() - w).abs() > 0.01 {
            column.setWidth(w);
        }
        let header_cell = column.headerCell();
        header_cell.setAlignment(match spec.align {
            aluminium_core::protocol::TextAlign::Center => objc2_app_kit::NSTextAlignment::Center,
            aluminium_core::protocol::TextAlign::End => objc2_app_kit::NSTextAlignment::Right,
            _ => objc2_app_kit::NSTextAlignment::Left,
        });
        let sorted = model.sort.filter(|s| s.column == spec.id);
        let indicator = sorted.and_then(|s| {
            let name = match s.direction {
                SortDirection::Descending => "NSDescendingSortIndicator",
                _ => "NSAscendingSortIndicator",
            };
            NSImage::imageNamed(&NSString::from_str(name))
        });
        view.setIndicatorImage_inTableColumn(indicator.as_deref(), column);
        if sorted.is_some() {
            view.setHighlightedTableColumn(Some(column));
        }
    }
    if model.sort.is_none() {
        view.setHighlightedTableColumn(None);
    }
    let trailing = trailing_insets(view, model);
    if let Ok(mut inner) = view.ivars().inner.try_borrow_mut() {
        inner.trailing = trailing;
    }
    place_cells(view);
    view.ivars().syncing.set(was);
}

/// Put the cell views in view at their columns. AppKit leaves the cells it
/// made before a column's width changed where they were (on mount, the
/// cells made at a new column's default width stayed 100 points wide
/// under 88-point titles).
fn place_cells(view: &AluTableView) {
    let visible = view.rowsInRect(view.visibleRect());
    let columns = view.numberOfColumns();
    for row in visible.location..visible.location + visible.length {
        let row = row as NSInteger;
        let Some(row_view) = view.rowViewAtRow_makeIfNecessary(row, false) else {
            continue;
        };
        for c in 0..columns {
            let Some(cell) = view.viewAtColumn_row_makeIfNecessary(c, row, false) else {
                continue;
            };
            let frame =
                row_view.convertRect_fromView(view.frameOfCellAtColumn_row(c, row), Some(view));
            if cell.frame() != frame {
                cell.setFrame(frame);
            }
        }
    }
}

/// The gap AppKit leaves between a trailing header title and the sort
/// mark after it, less the label's own inset (measured in the pixels
/// drawn, macOS 26).
const SORT_MARK_GAP: f64 = 6.0;

/// Each column's inset after its cells' text under a header: a trailing
/// (number) column's text ends where AppKit draws its title, as in
/// Activity Monitor. The label and the header cell inset their text
/// alike, so that is the cell's edge, or before the sort mark in the
/// sorted column. Other columns keep the paint's inset.
fn trailing_insets(view: &AluTableView, model: &TableModel) -> Vec<Option<f64>> {
    let header = view.headerView().filter(|_| model.header);
    let columns: Vec<Retained<NSTableColumn>> = view.tableColumns().to_vec();
    model
        .columns
        .iter()
        .enumerate()
        .map(|(i, spec)| {
            let header = header.as_ref()?;
            if spec.align != aluminium_core::protocol::TextAlign::End {
                return None;
            }
            let column = columns.get(i)?;
            if view.indicatorImageInTableColumn(column).is_none() {
                return Some(0.0);
            }
            let bounds = header.headerRectOfColumn(i as NSInteger);
            let mark = column.headerCell().sortIndicatorRectForBounds(bounds);
            let cell = view.frameOfCellAtColumn_row(i as NSInteger, 0);
            let edge = cell.origin.x + cell.size.width;
            Some((edge - mark.origin.x + SORT_MARK_GAP).max(0.0))
        })
        .collect()
}

/// Configure the row views in view (all of them, or the rows in `only`)
/// and their cells from the rows held.
fn refresh_rows(
    view: &AluTableView,
    only: Option<&BTreeSet<u32>>,
    paint: Option<&Rc<cells::Paint>>,
) {
    let Some(paint) = paint else { return };
    let visible = view.rowsInRect(view.visibleRect());
    let first = visible.location as u32;
    let end = first + visible.length as u32;
    let rows: Vec<u32> = match only {
        Some(only) => only.range(first..end).copied().collect(),
        None => (first..end).collect(),
    };
    let columns = view.numberOfColumns();
    for index in rows {
        let Some(row_view) = view.rowViewAtRow_makeIfNecessary(index as NSInteger, false) else {
            continue;
        };
        let row_view = match row_view.downcast::<AluRowView>() {
            Ok(r) => r,
            Err(_) => continue,
        };
        row_view.configure(row_paint(view, index), view.ivars().look.borrow().clone());
        for c in 0..columns {
            let Some(cell) = view.viewAtColumn_row_makeIfNecessary(c, index as NSInteger, false)
            else {
                continue;
            };
            if let Ok(cell) = cell.downcast::<AluCellView>() {
                configure_cell(view, &cell, c as usize, index, paint);
                cell.recolor(&row_view);
            }
        }
    }
}

/// What row `index`'s view draws besides its selection.
fn row_paint(view: &AluTableView, index: u32) -> RowPaint {
    let Ok(inner) = view.ivars().inner.try_borrow() else {
        return RowPaint {
            index,
            enabled: true,
            ..RowPaint::default()
        };
    };
    let model = inner.state.model.as_ref();
    let separators = model.map(|m| m.separators);
    RowPaint {
        index,
        enabled: inner.state.row(index).is_none_or(|r| r.enabled),
        alternate: separators == Some(aluminium_core::protocol::RowSeparators::Alternating)
            && index % 2 == 1,
        hovered: view.ivars().hovered.get() == Some(index),
        separator: separators == Some(aluminium_core::protocol::RowSeparators::Lines),
    }
}

/// Show column `column` of row `index` in `cell`: the row's cell if held,
/// else a placeholder.
fn configure_cell(
    view: &AluTableView,
    cell: &AluCellView,
    column: usize,
    index: u32,
    paint: &Rc<cells::Paint>,
) {
    let (content, id, align, trailing) = {
        let Ok(inner) = view.ivars().inner.try_borrow() else {
            return;
        };
        let trailing = inner.trailing.get(column).copied().flatten();
        let row = inner.state.row(index);
        let align = inner
            .state
            .model
            .as_ref()
            .and_then(|m| m.columns.get(column))
            .map(|c| c.align)
            .unwrap_or_default();
        (
            row.and_then(|r| r.cells.get(column).cloned()),
            row.map(|r| r.id),
            align,
            trailing,
        )
    };
    cell.configure(content.as_ref(), id, index, (align, trailing), paint);
}

/// Make the native selection the model's.
fn sync_selection(view: &AluTableView) {
    let ranges = {
        let Ok(inner) = view.ivars().inner.try_borrow() else {
            return;
        };
        inner.state.selection.clone()
    };
    if view.native_ranges() != ranges {
        view.set_native_selection(&ranges);
    }
}

// ---------------------------------------------------------------------------
// Scrolling

/// The clip view moved (the user scrolled, or the table did): the model's
/// offset follows through the anchor, and the row step runs before AppKit
/// lays out the rows.
pub(super) fn native_scrolled(view: &AluTableView) {
    if view.ivars().syncing.get() {
        return;
    }
    let Some(parts) = table_of(view) else { return };
    let offset = model_offset_from_native(view, &parts);
    let sideways = parts.clip.bounds().origin.x.max(0.0);
    let moved = {
        let Ok(mut inner) = view.ivars().inner.try_borrow_mut() else {
            return;
        };
        let moved = offset.is_some_and(|o| inner.state.scroll_to_offset(o));
        let sideways_moved = inner.state.scroll_sideways_to(sideways);
        if moved || sideways_moved {
            inner.touched();
        }
        moved
    };
    if moved {
        place_hosts(view);
    }
    if let Some(shared) = view.shared() {
        shared.run_row_step_outside_batch();
    }
}

/// Where the model's viewport is, from where AppKit's clip view is: the
/// topmost row in view and its distance from the top edge, which both
/// place alike.
fn model_offset_from_native(view: &AluTableView, parts: &TableParts) -> Option<f64> {
    let clip = parts.clip.bounds();
    let header = native_header_height(view);
    let top = clip.origin.y + header;
    let count = view.ivars().count.get();
    let inner = view.ivars().inner.try_borrow().ok()?;
    if count == 0 {
        return Some(0.0);
    }
    let base = view.rectOfRow(0).origin.y;
    if top <= base + 0.25 {
        return Some(0.0);
    }
    let document = view.frame().size.height;
    if clip.origin.y + clip.size.height >= document - 0.25 {
        return Some(inner.state.max_offset());
    }
    let mut row = view.rowAtPoint(NSPoint::new(1.0, top));
    if row < 0 {
        let rows = view.rowsInRect(NSRect::new(
            NSPoint::new(0.0, top),
            NSSize::new(1.0, clip.size.height - header),
        ));
        row = rows.location as NSInteger;
    }
    let row = (row.max(0) as u32).min(count - 1);
    let distance = view.rectOfRow(row as NSInteger).origin.y - top;
    Some(inner.state.top_of(row) - distance)
}

/// Move AppKit's clip view to the model's offset, through its anchor.
fn push_scroll(view: &AluTableView) {
    let Some(parts) = table_of(view) else { return };
    let (offset, max, anchor, sideways) = {
        let Ok(inner) = view.ivars().inner.try_borrow() else {
            return;
        };
        let s = &inner.state;
        let anchor = s
            .visible()
            .map(|r| (r.first, s.top_of(r.first) - s.offset()));
        (s.offset(), s.max_offset(), anchor, s.sideways())
    };
    let header = native_header_height(view);
    let clip = parts.clip.bounds();
    let document = view.frame().size.height;
    let lowest = -header;
    let highest = (document - clip.size.height).max(lowest);
    let target = if offset <= 0.0 {
        lowest
    } else if offset >= max - 0.25 {
        highest
    } else {
        match anchor {
            // The row's top is `distance` below the viewport's top edge.
            Some((row, distance)) => view.rectOfRow(row as NSInteger).origin.y - distance - header,
            None => lowest,
        }
    }
    .clamp(lowest, highest);
    let x = sideways.max(0.0);
    if (clip.origin.y - target).abs() > 0.25 || (clip.origin.x - x).abs() > 0.25 {
        let was = view.ivars().syncing.replace(true);
        parts.clip.scrollToPoint(NSPoint::new(x, target));
        parts.scroll.reflectScrolledClipView(&parts.clip);
        view.ivars().syncing.set(was);
    }
}

// ---------------------------------------------------------------------------
// The data source's cells

/// The view for column `column` of row `row`: the row's cell if held, else
/// a placeholder and a miss. A row an accessibility client asks for, out
/// of view, starts the dispatcher (§2.1, "Row requests").
pub(super) fn cell_view_for(
    view: &AluTableView,
    column: &NSTableColumn,
    row: NSInteger,
) -> Option<Retained<NSView>> {
    let index = u32::try_from(row).ok()?;
    let col = view.tableColumns().iter().position(|c| &*c == column)?;
    let held = view
        .ivars()
        .inner
        .try_borrow()
        .is_ok_and(|inner| inner.state.row(index).is_some());
    if !held {
        if is_client_request(view, index) {
            row_for_client(view, index);
        } else {
            view.ivars().misses.set(view.ivars().misses.get() + 1);
        }
    }
    let paint = view.ivars().inner.try_borrow().ok()?.paint.clone()?;
    let identifier = NSString::from_str("AluminiumCell");
    // SAFETY: the owner may be nil; a view made earlier with this
    // identifier is one of ours.
    let reused = unsafe { view.makeViewWithIdentifier_owner(&identifier, None) };
    let cell = match reused.and_then(|v| v.downcast::<AluCellView>().ok()) {
        Some(cell) => cell,
        None => {
            let cell = AluCellView::new(view.mtm());
            cell.setIdentifier(Some(&identifier));
            cell
        }
    };
    configure_cell(view, &cell, col, index, &paint);
    Some(Retained::into_super(Retained::into_super(cell)))
}

/// A row view for row `row`.
pub(super) fn row_view_for(
    view: &AluTableView,
    row: NSInteger,
) -> Retained<objc2_app_kit::NSTableRowView> {
    let identifier = NSString::from_str("AluminiumRow");
    // SAFETY: as in `cell_view_for`.
    let reused = unsafe { view.makeViewWithIdentifier_owner(&identifier, None) };
    let row_view = match reused.and_then(|v| v.downcast::<AluRowView>().ok()) {
        Some(r) => r,
        None => {
            let r = AluRowView::new(view.mtm());
            r.setIdentifier(Some(&identifier));
            r
        }
    };
    let index = u32::try_from(row).unwrap_or(0);
    row_view.configure(row_paint(view, index), view.ivars().look.borrow().clone());
    Retained::into_super(row_view)
}

/// Whether AppKit asks for row `index` for an accessibility client (or
/// anything else that is not drawing): outside what it prepares around the
/// viewport, while no batch is applied, no step runs and no event is
/// handled.
fn is_client_request(view: &AluTableView, index: u32) -> bool {
    let Some(shared) = view.shared() else {
        return false;
    };
    // Not while an event is handled: a wheel's scroll makes AppKit prepare
    // the rows it scrolls to before the clip moves, and those are the row
    // step's to ask for, as it moves. An accessibility client's question
    // never comes through `sendEvent:`.
    let idle = shared
        .state
        .try_borrow()
        .is_ok_and(|st| !st.applying && st.in_event == 0)
        && shared.tables.try_borrow().is_ok_and(|t| !t.stepping);
    if !idle {
        return false;
    }
    let prepared = view.preparedContentRect();
    let rect = view.rectOfRow(index as NSInteger);
    let top = rect.origin.y;
    let bottom = top + rect.size.height;
    let (p_top, p_bottom) = (prepared.origin.y, prepared.origin.y + prepared.size.height);
    bottom <= p_top || top >= p_bottom
}

/// An accessibility client asks for row `index`, which the table does not
/// hold: ask for it now, and answer with it.
fn row_for_client(view: &AluTableView, index: u32) {
    if let Ok(mut inner) = view.ivars().inner.try_borrow_mut() {
        inner.state.want(index);
    }
    if let Some(shared) = view.shared() {
        shared.tables_step();
    }
}

// ---------------------------------------------------------------------------
// Input

fn modifiers_of(flags: NSEventModifierFlags) -> Modifiers {
    let mut m = Modifiers::NONE;
    for (flag, modifier) in [
        (NSEventModifierFlags::Shift, Modifiers::SHIFT),
        (NSEventModifierFlags::Control, Modifiers::CONTROL),
        (NSEventModifierFlags::Option, Modifiers::ALT),
        (NSEventModifierFlags::Command, Modifiers::META),
    ] {
        if flags.contains(flag) {
            m |= modifier;
        }
    }
    m
}

/// The row under the pointer at `event`: none on blank space, on a hosted
/// view or outside what shows of the table.
fn row_under(view: &AluTableView, event: &NSEvent) -> Option<u32> {
    let point = view.convertPoint_fromView(event.locationInWindow(), None);
    let shown = view.visibleRect();
    let inside = (shown.origin.x..shown.origin.x + shown.size.width).contains(&point.x)
        && (shown.origin.y..shown.origin.y + shown.size.height).contains(&point.y);
    if !inside || view.host_at(point).is_some() {
        return None;
    }
    u32::try_from(view.rowAtPoint(point)).ok()
}

/// A primary press: remember its row before anything is dispatched.
pub(super) fn pressed(view: &AluTableView, event: &NSEvent) {
    let row = row_under(view, event);
    let count = u32::try_from(event.clickCount()).unwrap_or(0);
    let mut inner = view.inner();
    inner.modifiers = modifiers_of(event.modifierFlags());
    inner.extends = inner.modifiers.contains(Modifiers::SHIFT);
    inner.click = inner.state.click_of(row, count);
}

/// AppKit is done with the press.
pub(super) fn released(view: &AluTableView, _event: &NSEvent) {
    view.inner().extends = false;
}

/// AppKit's selection changed (a click or a drag): kept and reported.
pub(super) fn native_selection_changed(view: &AluTableView) {
    let Some(shared) = view.shared() else { return };
    if shared.refuse_change(view) {
        return sync_selection(view);
    }
    let ranges = view.native_ranges();
    let clicked = view.clickedRow();
    let lead = if clicked >= 0 {
        Some(clicked as u32)
    } else {
        u32::try_from(view.selectedRow()).ok()
    };
    let event = {
        let mut inner = view.inner();
        inner.touched();
        let extends = inner.extends;
        inner
            .state
            .native_selection(view.id(), ranges, lead, extends)
    };
    shared.dispatch(event);
}

/// The table's action (`count` 1) or double action (2), sent as a click
/// ends: a click in a table that does not select names its row, and the
/// click that activates (by `TableModel::activation`) activates its row.
/// Released off the row that was pressed (a drag, which AppKit selects by),
/// or with that row gone, it is no click.
pub(super) fn clicked(view: &AluTableView, count: u32) {
    let Some(shared) = view.shared() else { return };
    if view.clickedRow() < 0 {
        return;
    }
    let mtm = view.mtm();
    let event = objc2_app_kit::NSApplication::sharedApplication(mtm).currentEvent();
    // AppKit sends the action from the release it tracked the press to.
    let release = event.filter(|e| e.r#type() == NSEventType::LeftMouseUp);
    let released_on = match &release {
        Some(release) => row_under(view, release),
        None => u32::try_from(view.clickedRow()).ok(),
    };
    let id = view.id();
    let (select_event, activate) = {
        let mut inner = view.inner();
        if !inner.state.released_on(released_on) {
            return;
        }
        let Some(row) = inner.state.clicked_now() else {
            return;
        };
        // The second click of a pair on two rows activates neither.
        let count = if inner.click == 0 { 0 } else { count };
        let select_event =
            (count < 2 && inner.state.selects() == TableSelection::None).then(|| {
                inner
                    .state
                    .native_selection(id, Vec::new(), Some(row), false)
            });
        let activate = inner
            .state
            .click_activates(inner.modifiers, count)
            .then(|| Event::RowsActivated {
                id,
                revision: inner.state.revision,
                targets: ActivationTargets::Row(RowRef::new(
                    row,
                    inner.state.row(row).map(|r| r.id),
                )),
            });
        (select_event, activate)
    };
    if let Some(e) = select_event {
        shared.dispatch(e);
    }
    if let Some(e) = activate {
        shared.dispatch(e);
    }
}

/// What the press of row `row` by assistive technology is, if the table offers
/// it and the row is there and enabled.
fn row_press(view: &AluTableView, row: RowId) -> Option<(Rc<Shared>, Event)> {
    if !view.ivars().pressed.get() || !view.isEnabled() {
        return None;
    }
    let shared = view.shared()?;
    let inner = view.ivars().inner.try_borrow().ok()?;
    let index = inner.state.index_of(row)?;
    if !inner.state.row(index)?.enabled {
        return None;
    }
    let (revision, row) = (inner.state.revision, RowRef::new(index, Some(row)));
    let id = view.id();
    Some((shared, Event::RowPressed { id, revision, row }))
}

/// A click on a column's header: the core sorts by a sortable column.
pub(super) fn header_clicked(view: &AluTableView, column: &NSTableColumn) {
    let Some(shared) = view.shared() else { return };
    let Some(column) = column_id(column) else {
        return;
    };
    let sortable = view.ivars().inner.try_borrow().is_ok_and(|inner| {
        inner
            .state
            .model
            .as_ref()
            .and_then(|m| m.columns.iter().find(|c| c.id == column))
            .is_some_and(|c| c.sortable)
    });
    if sortable {
        shared.dispatch(Event::SortRequested {
            id: view.id(),
            column,
        });
    }
}

/// The user resized a column.
pub(super) fn column_resized(view: &AluTableView, notification: &NSNotification) {
    let Some(shared) = view.shared() else { return };
    let resizing = view.headerView().is_some_and(|h| h.resizedColumn() >= 0);
    if !resizing {
        return;
    }
    let Some(info) = notification.userInfo() else {
        return;
    };
    let column = info
        .objectForKey(&NSString::from_str("NSTableColumn"))
        .and_then(|c| c.downcast::<NSTableColumn>().ok());
    let Some(column) = column else { return };
    let Some(id) = column_id(&column) else { return };
    if shared.refuse_change(view) {
        // AppKit follows the drag to its end all the same.
        let model = view.inner().state.model.clone();
        if let Some(model) = model {
            sync_columns(view, &model);
        }
        return;
    }
    shared.dispatch(Event::ColumnResized {
        id: view.id(),
        column: id,
        width: column.width() as f32,
    });
}

/// Command-A, or Edit ▸ Select All.
pub(super) fn select_all(view: &AluTableView) {
    let Some(shared) = view.shared() else { return };
    let multiple = view
        .ivars()
        .inner
        .try_borrow()
        .is_ok_and(|i| i.state.selects() == TableSelection::Multiple);
    if multiple {
        shared.dispatch(Event::RowSelectIntent {
            id: view.id(),
            intent: SelectIntent::All,
        });
    }
}

/// Keys that would move AppKit's own selection: never AppKit's.
pub(super) fn native_key_is_ours(event: &NSEvent) -> bool {
    matches!(
        super::keyboard::key_of(event).map(|(k, _)| k),
        Some(Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown | Key::Home | Key::End)
    )
}

pub(super) fn focus_changed(view: &AluTableView) {
    if let Ok(mut inner) = view.ivars().inner.try_borrow_mut() {
        inner.touched();
    }
}

/// The pointer is over row `row` (or none).
pub(super) fn hover(view: &AluTableView, row: Option<u32>) {
    let was = view.ivars().hovered.replace(row);
    if was == row {
        return;
    }
    for index in [was, row].into_iter().flatten() {
        if let Some(row_view) = view
            .rowViewAtRow_makeIfNecessary(index as NSInteger, false)
            .and_then(|r| r.downcast::<AluRowView>().ok())
        {
            row_view.configure(row_paint(view, index), view.ivars().look.borrow().clone());
        }
    }
}

/// `AXList` for a table with list semantics, else `None` (AppKit's own).
pub(super) fn list_role(view: &AluTableView) -> Option<Retained<NSString>> {
    let list = view.ivars().inner.try_borrow().is_ok_and(|inner| {
        inner
            .state
            .model
            .as_ref()
            .is_some_and(|m| m.semantics == TableSemantics::List)
    });
    // SAFETY: AppKit's immutable constant.
    list.then(|| unsafe { objc2_app_kit::NSAccessibilityListRole }.retain())
}

impl Shared {
    /// A key pressed while table `id` has the focus (`WAVE6.md` §3.5):
    /// whether the table took it.
    pub(super) fn table_key(self: &Rc<Self>, id: WidgetId, key: Key, modifiers: Modifiers) -> bool {
        let Some(view) = self.table_view(id) else {
            return false;
        };
        if !view.isEnabled() {
            return false;
        }
        let now = {
            let Ok(mut t) = self.tables.try_borrow_mut() else {
                return false;
            };
            t.since_start().as_millis() as u64
        };
        let line = view.rowHeight();
        let outcome = view.inner().state.key(id, key, modifiers, now, line);
        match outcome {
            KeyOutcome::Pass => false,
            KeyOutcome::Send(event) => {
                self.dispatch(event);
                true
            }
            KeyOutcome::ScrollSideways(by) => {
                let Some(parts) = table_of(&view) else {
                    return true;
                };
                let clip = parts.clip.bounds();
                let x = {
                    let mut inner = view.inner();
                    let x = inner.state.sideways() + by;
                    inner.state.scroll_sideways_to(x);
                    inner.state.sideways()
                };
                parts.clip.scrollToPoint(NSPoint::new(x, clip.origin.y));
                parts.scroll.reflectScrolledClipView(&parts.clip);
                true
            }
        }
    }

    /// A context click on table `id` at `location` (the window's
    /// coordinates): `RowMenuRequested` for the row under it, at its point
    /// in the table.
    pub(super) fn table_menu_event(&self, id: WidgetId, location: NSPoint) -> Option<Event> {
        let view = self.table_view(id)?;
        let point = view.convertPoint_fromView(location, None);
        // Over the header: no row.
        let header = native_header_height(&view);
        let under_header = point.y < view.visibleRect().origin.y + header;
        let row = u32::try_from(view.rowAtPoint(point))
            .ok()
            .filter(|_| !under_header);
        let parts = table_of(&view)?;
        let (x, y) = super::context_menu::top_left_point(
            &parts.scroll,
            parts.scroll.convertPoint_fromView(location, None),
        );
        let inner = view.ivars().inner.try_borrow().ok()?;
        Some(Event::RowMenuRequested {
            id,
            revision: inner.state.revision,
            row: row.map(|i| RowRef::new(i, inner.state.row(i).map(|r| r.id))),
            x,
            y,
        })
    }
}

// ---------------------------------------------------------------------------
// The row step

impl Shared {
    /// Every table view.
    fn table_views(&self) -> Vec<Retained<AluTableView>> {
        let Ok(st) = self.state.try_borrow() else {
            return Vec::new();
        };
        let mut views: Vec<(WidgetId, Retained<AluTableView>)> = st
            .widgets
            .iter()
            .filter_map(|(id, e)| match &e.widget {
                NativeWidget::Table(t) => Some((*id, t.view.clone())),
                _ => None,
            })
            .collect();
        views.sort_by_key(|(id, _)| *id);
        views.into_iter().map(|(_, v)| v).collect()
    }

    /// The outer dispatcher (`WAVE6.md` §2.1): for each table with pending
    /// work, up to [`ROW_STEP_ROUNDS`] rounds of one request at a time,
    /// each reply applied whole before the table is looked up again. Runs
    /// with no batch applied and no borrow held; a request made while it
    /// runs waits for the next run.
    pub(super) fn tables_step(self: &Rc<Self>) {
        {
            let Ok(mut tables) = self.tables.try_borrow_mut() else {
                return;
            };
            if tables.stepping {
                return;
            }
            tables.stepping = true;
        }
        let views = self.table_views();
        for view in &views {
            flush(view);
        }
        let ids: Vec<WidgetId> = views.iter().map(|v| v.id()).collect();
        for _ in 0..ROW_STEP_ROUNDS {
            let mut sent_in_round = false;
            for id in &ids {
                if let Some(view) = self.table_view(*id) {
                    if let Ok(mut inner) = view.ivars().inner.try_borrow_mut() {
                        inner.state.begin_round();
                    }
                }
            }
            for &id in &ids {
                let mut sent_visible = false;
                loop {
                    if self.state.borrow().quit {
                        break;
                    }
                    // Looked up again after each reply: it may have
                    // destroyed the table (its pending work goes with it).
                    let Some(view) = self.table_view(id) else {
                        break;
                    };
                    let request = {
                        let Ok(mut inner) = view.ivars().inner.try_borrow_mut() else {
                            break;
                        };
                        let r = inner.state.next_request(id, &mut sent_visible);
                        if r.is_some() {
                            inner.state.sent += 1;
                            inner.touched();
                        }
                        r
                    };
                    let Some(request) = request else {
                        break;
                    };
                    sent_in_round = true;
                    let batch = self.core.handle_event(request);
                    self.apply(batch);
                    let Some(view) = self.table_view(id) else {
                        break;
                    };
                    if let Ok(mut inner) = view.ivars().inner.try_borrow_mut() {
                        inner.state.refresh();
                    }
                    flush(&view);
                }
            }
            if !sent_in_round {
                break;
            }
        }
        let views = self.table_views();
        for view in &views {
            if let Ok(mut inner) = view.ivars().inner.try_borrow_mut() {
                inner.state.end_step();
            }
            flush(view);
        }
        self.tables.borrow_mut().stepping = false;
        for view in &views {
            self.present(view);
        }
    }

    /// Record a frame of `view` if anything it shows changed: what AppKit
    /// shows in each row in view once it has laid the rows out.
    fn present(&self, view: &AluTableView) {
        let dirty = view
            .ivars()
            .inner
            .try_borrow()
            .is_ok_and(|inner| inner.state.dirty);
        if !dirty || view.window().is_none() {
            return;
        }
        view.layoutSubtreeIfNeeded();
        view.displayIfNeeded();
        let frame = presented_frame(view);
        let now = Instant::now();
        let began = {
            let mut inner = view.inner();
            inner.state.dirty = false;
            inner.state.push_frame(frame);
            inner.work_began.take().unwrap_or(now)
        };
        let mut tables = self.tables.borrow_mut();
        let at = tables.since_start();
        tables
            .frame_times
            .push(FrameTime::new(now.saturating_duration_since(began), at));
        if tables.frame_times.len() > FRAME_TIMES_KEPT {
            tables.frame_times.drain(..FRAME_TIMES_KEPT / 4);
        }
    }

    /// The frame times since the driver last asked.
    pub(super) fn take_table_frame_times(&self) -> Vec<FrameTime> {
        self.tables
            .try_borrow_mut()
            .map(|mut t| std::mem::take(&mut t.frame_times))
            .unwrap_or_default()
    }
}

/// What `view` shows now: each row in view, its id (none for a placeholder
/// or a row AppKit has no view for), its top from the viewport's top edge,
/// its height and its first column's title.
fn presented_frame(view: &AluTableView) -> PresentedFrame {
    let mut frame = PresentedFrame::default();
    let Some(parts) = table_of(view) else {
        return frame;
    };
    let header = native_header_height(view);
    let clip = parts.clip.bounds();
    let top = clip.origin.y + header;
    let height = (clip.size.height - header).max(0.0);
    let rows = view.rowsInRect(NSRect::new(
        NSPoint::new(0.0, top),
        NSSize::new(clip.size.width.max(1.0), height),
    ));
    for row in rows.location..rows.location + rows.length {
        let rect = view.rectOfRow(row as NSInteger);
        if rect.origin.y + rect.size.height <= top || rect.origin.y >= top + height {
            continue;
        }
        let cell = view
            .viewAtColumn_row_makeIfNecessary(0, row as NSInteger, false)
            .and_then(|v| v.downcast::<AluCellView>().ok());
        let (id, title) = match cell {
            Some(cell) if cell.shows().1 == row as u32 => (cell.shows().0, cell.title_text()),
            _ => (None, String::new()),
        };
        frame.rows.push(PresentedRow::new(
            row as u32,
            id,
            rect.origin.y - top,
            rect.size.height as f32,
            title,
        ));
    }
    frame
}

// ---------------------------------------------------------------------------
// Hosted cells

impl Shared {
    /// The host of cell `key`, made on its first child (`WAVE6.md` §2.1,
    /// "Hosted cells").
    pub(super) fn table_host(&self, key: CellKey) -> Option<Retained<FlippedView>> {
        let view = self.table_view(key.table)?;
        if let Some(host) = view.ivars().hosts.borrow().get(&key) {
            return Some(host.clone());
        }
        let layer = view.ivars().layer.borrow().clone()?;
        let host = FlippedView::new(view.mtm());
        layer.addSubview(&host);
        view.ivars().hosts.borrow_mut().insert(key, host.clone());
        place_host(&view, key, &host);
        Some(host)
    }

    /// The scroll offset the core frames a hosted cell's window rectangle
    /// with (`NativeGeometry::scroll_offset`): the rows' offset, less the
    /// header, which the core's cell origins do not count.
    pub(super) fn table_geometry_offset(&self, id: WidgetId) -> Option<(f32, f32)> {
        let view = self.table_view(id)?;
        let inner = view.ivars().inner.try_borrow().ok()?;
        let header = header_height(&inner);
        Some((
            inner.state.sideways() as f32,
            (inner.state.offset() - header) as f32,
        ))
    }

    /// A slider in a table's cell is being dragged (`held`) or let go: its
    /// row stays while the pointer has it (`RowHeld`).
    /// A press or release reaching a window, before AppKit has it. A drag
    /// of a slider in a table's cell holds its row while the pointer has
    /// it (`RowHeld`, `WAVE6.md` §2.1, "Hosted cells"): the press holds
    /// it, and the release lets go, wherever the slider is by then.
    /// (`NSSlider`'s own `mouseDown:` must stay unwrapped: an override
    /// makes AppKit track the drag differently; and its actions arrive
    /// outside the pointer's events.)
    pub(super) fn table_pointer(self: &Rc<Self>, window: &NSWindow, event: &NSEvent) {
        match event.r#type() {
            NSEventType::LeftMouseDown => {
                let Some(slider) = self.slider_at(window, event) else {
                    return;
                };
                if let Some(cell) = self.cell_around(slider) {
                    if self.hold_row(cell.table, cell.row, true) {
                        self.tables
                            .borrow_mut()
                            .dragged
                            .push((cell.table, cell.row));
                    }
                }
            }
            NSEventType::LeftMouseUp => {
                let dragged = std::mem::take(&mut self.tables.borrow_mut().dragged);
                for (table, row) in dragged {
                    self.hold_row(table, row, false);
                }
            }
            _ => {}
        }
    }

    /// The slider widget under `event`, if any.
    fn slider_at(&self, window: &NSWindow, event: &NSEvent) -> Option<WidgetId> {
        let content = window.contentView()?;
        // SAFETY: `superview` is a plain property read on the main thread.
        let superview = unsafe { content.superview() }.unwrap_or_else(|| content.clone());
        let point = superview.convertPoint_fromView(event.locationInWindow(), None);
        let mut view = superview.hitTest(point)?;
        let st = self.state.try_borrow().ok()?;
        loop {
            let ptr = Retained::as_ptr(&view) as usize;
            if let Some(&id) = st.widget_by_ptr.get(&ptr) {
                return match st.widgets.get(&id).map(|entry| &entry.widget) {
                    Some(NativeWidget::Slider(_)) => Some(id),
                    _ => None,
                };
            }
            // SAFETY: `superview` is a plain property read on the main
            // thread.
            view = unsafe { view.superview() }?;
        }
    }

    /// Holds or lets go of `row` of `table`; whether that changed it.
    fn hold_row(self: &Rc<Self>, table: WidgetId, row: RowId, held: bool) -> bool {
        let Some(view) = self.table_view(table) else {
            return false;
        };
        let changed = view.inner().hold(row, held);
        if changed {
            self.dispatch(Event::RowHeld {
                id: table,
                row,
                held,
            });
        }
        changed
    }

    /// The hosts of the row of `cell`, in column order.
    pub(in crate::appkit) fn hosts_of_row(&self, cell: CellKey) -> Vec<Retained<NSView>> {
        let Some(view) = self.table_view(cell.table) else {
            return Vec::new();
        };
        let hosts = view.ivars().hosts.borrow();
        let of_row = hosts.iter().filter(|(key, _)| key.row == cell.row);
        let mut of_row: Vec<_> = of_row
            .map(|(key, host)| (*key, host.clone().into_super()))
            .collect();
        if let Ok(inner) = view.ivars().inner.try_borrow() {
            of_row.sort_by_key(|(key, _)| inner.state.column_at(key.column));
        }
        of_row.into_iter().map(|(_, host)| host).collect()
    }

    /// The tables, each with the hosts of its cells whose rows are in view,
    /// in reading order.
    pub(in crate::appkit) fn hosts_in_view(&self) -> Vec<(WidgetId, Vec<Retained<NSView>>)> {
        let in_view = |view: &AluTableView| {
            let hosts = view.ivars().hosts.borrow();
            let Ok(inner) = view.ivars().inner.try_borrow() else {
                return Vec::new();
            };
            let mut shown: Vec<_> = hosts
                .iter()
                .filter_map(|(key, host)| {
                    let row = inner.state.index_of(key.row)?;
                    let column = inner.state.column_at(key.column)?;
                    let cell = view.frameOfCellAtColumn_row(column as NSInteger, row as NSInteger);
                    let at = (row, column, key.mount);
                    row_in_view(view, cell).then(|| (at, host.clone().into_super()))
                })
                .collect();
            shown.sort_by_key(|(at, _)| *at);
            shown.into_iter().map(|(_, host)| host).collect()
        };
        let tables = self.table_views();
        tables.iter().map(|t| (t.ivars().id, in_view(t))).collect()
    }

    /// The cell around widget `id`, at any depth.
    pub(in crate::appkit) fn cell_around(&self, id: WidgetId) -> Option<CellKey> {
        let st = self.state.try_borrow().ok()?;
        let mut view: Retained<NSView> = st.widgets.get(&id)?.view().retain();
        drop(st);
        let views = self.table_views();
        loop {
            // SAFETY: `superview` is a plain property read on the main
            // thread.
            let parent = unsafe { view.superview() }?;
            for table in &views {
                let hosts = table.ivars().hosts.borrow();
                if let Some((key, _)) = hosts.iter().find(|(_, h)| {
                    let host: &NSView = h;
                    std::ptr::eq(host, &*parent)
                }) {
                    return Some(*key);
                }
            }
            view = parent;
        }
    }
}

/// The view of the row `host`'s cell is in, if it is in view.
fn row_view_of_host(view: &AluTableView, host: &NSView) -> Option<Retained<view::AluRowView>> {
    let key = {
        let hosts = view.ivars().hosts.borrow();
        let found = hosts.iter().find(|(_, h)| {
            let h: &NSView = h;
            std::ptr::eq(h, host)
        });
        *found?.0
    };
    let index = {
        let inner = view.ivars().inner.try_borrow().ok()?;
        inner.state.index_of(key.row)?
    };
    let row = view.rowViewAtRow_makeIfNecessary(index as NSInteger, false)?;
    row.downcast().ok()
}

/// Place every host of `view` at its cell, or away; a host left with no
/// content goes.
pub(super) fn place_hosts(view: &AluTableView) {
    let hosts: Vec<(CellKey, Retained<FlippedView>)> = view
        .ivars()
        .hosts
        .borrow()
        .iter()
        .map(|(k, h)| (*k, h.clone()))
        .collect();
    if let Some(layer) = view.ivars().layer.borrow().clone() {
        let size = view.frame().size;
        if layer.frame().size != size {
            layer.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), size));
        }
    }
    for (key, host) in hosts {
        if host.subviews().is_empty() {
            host.removeFromSuperview();
            view.ivars().hosts.borrow_mut().remove(&key);
            continue;
        }
        place_host(view, key, &host);
    }
}

/// Whether the row of a cell at `cell` shows, if only in part, under the
/// header.
fn row_in_view(view: &AluTableView, cell: NSRect) -> bool {
    let visible = view.visibleRect();
    let header = native_header_height(view);
    cell.origin.y + cell.size.height > visible.origin.y + header
        && cell.origin.y < visible.origin.y + visible.size.height
}

/// Place one host at its cell's content box, or away when its row is out
/// of view or not held.
fn place_host(view: &AluTableView, key: CellKey, host: &FlippedView) {
    let (index, column, hosted, pad) = {
        let Ok(inner) = view.ivars().inner.try_borrow() else {
            return;
        };
        let index = inner.state.index_of(key.row);
        let column = inner.state.column_at(key.column);
        let hosted = index
            .zip(column)
            .and_then(|(i, c)| inner.state.row(i)?.cells.get(c)?.hosted);
        let pad = inner.paint.as_ref().map_or(8.0, |p| p.pad);
        (index, column, hosted, pad)
    };
    let away = |size: NSSize| {
        let frame = NSRect::new(NSPoint::new(0.0, AWAY - size.height), size);
        if host.frame() != frame {
            host.setFrame(frame);
        }
    };
    let (Some(index), Some(column)) = (index, column) else {
        away(host.frame().size);
        return;
    };
    let cell = view.frameOfCellAtColumn_row(column as NSInteger, index as NSInteger);
    let mut frame = cell;
    if let Some(h) = hosted {
        if h.placement != HostedPlacement::Fill {
            frame = NSRect::new(
                NSPoint::new(
                    cell.origin.x + cell.size.width - pad - f64::from(h.width),
                    cell.origin.y + ((cell.size.height - f64::from(h.height)) / 2.0).round(),
                ),
                NSSize::new(f64::from(h.width), f64::from(h.height)),
            );
        }
    }
    if !row_in_view(view, cell) {
        away(frame.size);
        return;
    }
    if host.frame() != frame {
        host.setFrame(frame);
    }
}
