//! `WidgetKind::Table` on Win32 (W6-F, `WAVE6.md` §3.4's Win32 column):
//! one child window of class `AluminiumTable`, drawn by the backend.
//!
//! * **Windows.** The table window draws the column header and takes the
//!   keyboard focus; a child of it, the body (`AluminiumTableBody`), draws
//!   the rows and takes the pointer over them. Hosted cells
//!   (`NativeParent::TableCell`) are child windows of the body, which clips
//!   them to the rows' area (§2.1, "Hosted cells"): a host whose row is out
//!   of view stays mapped and is moved outside that clip, never hidden.
//! * **Drawing.** Shapes (row fills, the selection indicator, the focus
//!   ring, header separators, the scroll indicator) go through the
//!   session's Direct2D DC render target (`draw.rs`), and all text through
//!   GDI in the theme's fonts, as every other Win32 control draws: the
//!   owner's ruling that Win32 text is GDI-only in wave 6, which overrides
//!   §3.4's "Direct2D and DirectWrite". Each paint draws into a back buffer
//!   that is copied to the window in one `BitBlt`, so a scroll never
//!   flickers (`paint.rs`).
//! * **Model.** What the table holds, its heights, the anchor and its
//!   selection are `aluminium_core::rows::table`, the headless reference's rules on a
//!   height index that stays a binary search at a million rows.
//! * **The row step** runs in `pump` when its queue is empty and before the
//!   windows a batch created are shown ([`row_step`]): it hands each
//!   request to the core and applies the reply itself, because
//!   `dispatch_event` would only queue it. A scroll by the wheel or the
//!   scroll indicator pumps right after it moves, so the rows it needs come
//!   before its `WM_PAINT`. The table works its visible range out from its
//!   own offset, so it needs no paint for it.
//! * **Scrolling** is the wheel and touchpad, to the pixel, and Fluent's
//!   thin indicator drawn over the rows (`crate::scroll_indicator`), which
//!   widens near the pointer and drags.
//! * **Input** (`input.rs`): clicks select by the shared rules (Shift
//!   extends from the anchor, Ctrl toggles), keys become `RowSelectIntent`s,
//!   typing collects a prefix, Return activates only while
//!   `TableActivates` says so, the header sorts and resizes.
//! * **Accessibility** (`uia.rs`): UI Automation providers for the table,
//!   its rows and cells.

pub(super) mod driver;
pub(super) mod input;
mod paint;
pub(super) mod uia;

#[cfg(test)]
pub(super) mod tests;

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::FrameTime;
use aluminium_core::protocol::{
    CellKey, HostedPlacement, Mutation, NativeParent, Prop, WidgetId, WindowId,
};
use aluminium_core::rows::{TablePolicy, TableState, ROW_STEP_ROUNDS};

use super::dispatch::apply_batch;
use super::procs::class_proc;
use super::state::{Shared, State};
use super::util::key;
use crate::scroll_indicator::{Axis, ScrollIndicator, Wheel};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetClientRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER,
    WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_CONTROLPARENT, WS_VISIBLE,
};

/// The table window's class: the header and the keyboard focus.
pub(super) const TABLE_CLASS: PCWSTR = w!("AluminiumTable");
/// The body's class: the rows, the pointer over them, and the hosts.
pub(super) const BODY_CLASS: PCWSTR = w!("AluminiumTableBody");

/// Every table of a session.
#[derive(Default)]
pub(super) struct Tables {
    tables: HashMap<WidgetId, Table>,
    /// Table and body windows, to their table.
    by_hwnd: HashMap<isize, WidgetId>,
    /// Frame times since the driver last asked (`frame_times`).
    frame_times: Vec<FrameTime>,
    /// When the session's clock started, for `FrameTime::presented`.
    started: Option<Instant>,
    /// The row step is running: a request made meanwhile (an accessibility
    /// client's) is recorded and waits for the next one.
    stepping: bool,
    /// The sliders in cells that the pointer drags.
    drags: aluminium_core::backend::SliderDrags,
}

/// One table's native state.
pub(super) struct Table {
    pub(super) id: WidgetId,
    pub(super) window: WindowId,
    pub(super) hwnd: HWND,
    pub(super) body: HWND,
    pub(super) state: TableState,
    pub(super) vbar: ScrollIndicator,
    pub(super) hbar: ScrollIndicator,
    pub(super) wheel: Wheel,
    pub(super) hwheel: Wheel,
    pub(super) clicks: crate::logic::ClickCounter,
    /// A primary press on a row, until its release.
    pub(super) press: Option<input::RowPress>,
    /// The header under the pointer, pressed, or being resized.
    pub(super) header: input::HeaderState,
    /// The pointer is over the body (a `WM_MOUSELEAVE` is tracked).
    pub(super) tracking: bool,
    /// Whether the table has the keyboard focus.
    pub(super) focused: bool,
    /// The focus came, or was last used, by the keyboard: the lead row
    /// shows Fluent's focus ring.
    pub(super) cues: bool,
    /// Whether the table window was last painted with its part of a ring
    /// round the whole table.
    pub(super) ringed: std::cell::Cell<bool>,
    /// The theme's fonts and sizes, at the window's DPI.
    pub(super) look: Option<paint::Look>,
    /// When the frame's work began: the first change since the last paint.
    pub(super) work_began: Option<Instant>,
    /// The header or the border changed: the table window is invalidated
    /// with the body (once: painting it runs the row step, which must not
    /// invalidate it again, or its paint starves the body's).
    pub(super) header_dirty: bool,
}

impl Table {
    /// Note that something drawn changed: the frame's work starts now if
    /// it has not.
    fn touched(&mut self) {
        if self.work_began.is_none() {
            self.work_began = Some(Instant::now());
        }
    }
}

/// Register the table's two window classes.
pub(super) fn classes() -> [(
    PCWSTR,
    unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
); 2] {
    [(TABLE_CLASS, table_proc), (BODY_CLASS, body_proc)]
}

unsafe extern "system" fn table_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: registered only for the table class, whose creation params
    // are the shared state (`widgets::create_widget`).
    unsafe { class_proc(hwnd, msg, wparam, lparam, input::table_message) }
}

unsafe extern "system" fn body_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: registered only for the body class, created below with the
    // shared state as its creation params.
    unsafe { class_proc(hwnd, msg, wparam, lparam, input::body_message) }
}

/// The table `hwnd` (its window or its body) belongs to.
pub(super) fn table_of(shared: &Shared, hwnd: HWND) -> Option<WidgetId> {
    shared
        .tables
        .try_borrow()
        .ok()?
        .by_hwnd
        .get(&key(hwnd))
        .copied()
}

/// Run `f` on table `id`, if it exists and is not borrowed.
pub(super) fn with<R>(shared: &Shared, id: WidgetId, f: impl FnOnce(&mut Table) -> R) -> Option<R> {
    let mut tables = shared.tables.try_borrow_mut().ok()?;
    tables.tables.get_mut(&id).map(f)
}

/// Read table `id`.
pub(super) fn read<R>(shared: &Shared, id: WidgetId, f: impl FnOnce(&Table) -> R) -> Option<R> {
    let tables = shared.tables.try_borrow().ok()?;
    tables.tables.get(&id).map(f)
}

/// The table window was created (`widgets::create_widget`): make its
/// body and start its state.
pub(super) fn created(shared: &Rc<Shared>, id: WidgetId, hwnd: HWND, window: WindowId) {
    let params = Rc::into_raw(shared.clone()) as *const std::ffi::c_void;
    // SAFETY: the class is registered; the parent is the live table window;
    // the params are released at the body's WM_NCDESTROY.
    let body = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            BODY_CLASS,
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            Some(hwnd),
            None,
            Some(shared.kit.hinstance),
            Some(params),
        )
    };
    let body = match body {
        Ok(body) => body,
        Err(e) => {
            // SAFETY: WM_NCCREATE never ran, so the params were not taken.
            unsafe { drop(Rc::from_raw(params as *const Shared)) };
            eprintln!("aluminium-windows: the table body could not be created: {e}");
            HWND::default()
        }
    };
    let mut tables = shared.tables.borrow_mut();
    tables.started.get_or_insert_with(Instant::now);
    tables.by_hwnd.insert(key(hwnd), id);
    if !body.0.is_null() {
        tables.by_hwnd.insert(key(body), id);
    }
    tables.tables.insert(
        id,
        Table {
            id,
            window,
            hwnd,
            body,
            state: TableState::new(TablePolicy::WIN32),
            vbar: ScrollIndicator::new(Axis::Vertical),
            hbar: ScrollIndicator::new(Axis::Horizontal),
            wheel: Wheel::default(),
            hwheel: Wheel::default(),
            clicks: Default::default(),
            press: None,
            header: Default::default(),
            tracking: false,
            focused: false,
            cues: false,
            ringed: Default::default(),
            look: None,
            work_began: None,
            header_dirty: true,
        },
    );
}

/// Table `id` is being destroyed: its state goes, and the providers it
/// handed to UI Automation are disconnected.
pub(super) fn destroyed(shared: &Shared, id: WidgetId) {
    let removed = {
        let Ok(mut tables) = shared.tables.try_borrow_mut() else {
            return;
        };
        let removed = tables.tables.remove(&id);
        tables.by_hwnd.retain(|_, t| *t != id);
        removed
    };
    if let Ok(mut st) = shared.state.try_borrow_mut() {
        st.content.cell_fills.remove(&id.0);
    }
    if let Some(table) = removed {
        uia::disconnect(table.hwnd);
        if !table.body.0.is_null() {
            // SAFETY: the body is a live child of the table being destroyed.
            unsafe {
                let _ = DestroyWindow(table.body);
            }
        }
    }
}

/// A table prop: true if `prop` was one.
pub(super) fn prop(shared: &Rc<Shared>, id: WidgetId, prop: &Prop) -> bool {
    let handled = with(shared, id, |t| {
        match prop {
            Prop::TableModel(model) => t.state.set_model(id, (**model).clone()),
            Prop::TableLook(look) => t.state.set_look(look.as_deref().cloned()),
            Prop::TableActivates(on) => t.state.activates = *on,
            _ => return false,
        }
        if matches!(prop, Prop::TableModel(_) | Prop::TableLook(_)) {
            // Fonts and sizes follow the theme: read again at the next paint.
            t.look = None;
            t.touched();
        }
        true
    })
    .unwrap_or(false);
    if handled {
        layout(shared, id);
    }
    handled
}

/// A table mutation: true if `m` was one.
pub(super) fn mutation(shared: &Rc<Shared>, m: &Mutation) -> bool {
    let id = match m {
        Mutation::EditRows { id, .. }
        | Mutation::PutRows { id, .. }
        | Mutation::ReleaseRows { id, .. }
        | Mutation::ForgetRowHeights { id }
        | Mutation::SelectRows { id, .. }
        | Mutation::ScrollToRow { id, .. }
        | Mutation::RowLocated { id, .. } => *id,
        _ => return false,
    };
    let scrolled = with(shared, id, |t| {
        let before = (t.state.offset(), t.state.revision);
        match m {
            Mutation::EditRows {
                revision,
                edit,
                anchor,
                ..
            } => {
                // Rows that end take their providers' identity with them;
                // a provider's next call finds its row by id or fails.
                let _ = t.state.edit(id, *revision, edit.clone(), *anchor);
            }
            Mutation::PutRows { rows, .. } => t.state.put(id, rows.clone()),
            Mutation::ReleaseRows { rows, .. } => t.state.release(rows),
            Mutation::ForgetRowHeights { .. } => t.state.forget_heights(),
            Mutation::SelectRows { ranges, lead, .. } => t.state.select(id, ranges.clone(), *lead),
            Mutation::ScrollToRow { index, align, .. } => t.state.scroll_to_row(id, *index, *align),
            Mutation::RowLocated {
                request,
                revision,
                row,
                ..
            } => t.state.set_located(*request, *revision, *row),
            _ => {}
        }
        t.state.dirty = true;
        t.touched();
        before.0 != t.state.offset() || before.1 != t.state.revision
    });
    if scrolled == Some(true) {
        place_hosts(shared, id);
    }
    if let Some(Mutation::SelectRows { .. }) = Some(m) {
        uia::selection_changed(shared, id);
    }
    invalidate(shared, id);
    true
}

/// The table's size, look or model changed: the body fills it below the
/// header, inside its border, and the rows' viewport follows.
pub(super) fn layout(shared: &Rc<Shared>, id: WidgetId) {
    let Some((hwnd, body)) = read(shared, id, |t| (t.hwnd, t.body)) else {
        return;
    };
    let mut client = windows::Win32::Foundation::RECT::default();
    // SAFETY: plain query on a live window.
    if unsafe { GetClientRect(hwnd, &mut client) }.is_err() {
        return;
    }
    let dpi = table_dpi(shared, id);
    let scale = f64::from(dpi) / 96.0;
    let Some(header) = with(shared, id, |t| {
        paint::ensure_look(shared, t, dpi);
        paint::header_height_px(t, dpi)
    }) else {
        return;
    };
    // The rows fill the frame below the header (the reference's viewport,
    // `table_header_height`); the body draws its part of the border.
    let top = header;
    let w = (client.right - client.left).max(0);
    let h = (client.bottom - client.top - top).max(0);
    if !body.0.is_null() {
        // SAFETY: the body is a live child of the table.
        unsafe {
            let _ = SetWindowPos(body, None, 0, top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let _ = read(shared, id, |t| paint::shape_body(t, body, (w, h), dpi));
    }
    let moved = with(shared, id, |t| {
        let before = t.state.offset();
        t.state
            .set_viewport(f64::from(w) / scale, f64::from(h) / scale);
        t.state.dirty = true;
        t.touched();
        before != t.state.offset()
    });
    if moved.is_some() {
        place_hosts(shared, id);
    }
    let _ = moved;
    invalidate_header(shared, id);
}

/// The DPI table `id` draws at: its window's.
pub(super) fn table_dpi(shared: &Shared, id: WidgetId) -> u32 {
    let window = read(shared, id, |t| t.window);
    shared
        .state
        .try_borrow()
        .ok()
        .and_then(|st| {
            window
                .and_then(|w| st.shell.windows.get(&w.0))
                .map(|d| d.dpi)
        })
        .unwrap_or(96)
}

/// The DPI of `hwnd`'s top-level window.
pub(super) fn dpi_of(shared: &Shared, hwnd: HWND) -> u32 {
    let Ok(st) = shared.state.try_borrow() else {
        // SAFETY: plain query.
        return unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) }.max(96);
    };
    let window = st
        .content
        .widget_ids
        .get(&key(hwnd))
        .and_then(|id| st.content.widgets.get(&id.0))
        .map(|w| w.window);
    window
        .and_then(|w| st.shell.windows.get(&w.0))
        .map(|d| d.dpi)
        // SAFETY: plain query.
        .unwrap_or_else(|| unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) }.max(96))
}

/// Repaint table `id`'s rows if anything they show changed, and its
/// header and border if they did ([`invalidate_header`]).
pub(super) fn invalidate(shared: &Shared, id: WidgetId) {
    let Some((hwnd, body, dirty, header)) = with(shared, id, |t| {
        let header = std::mem::take(&mut t.header_dirty);
        (t.hwnd, t.body, t.state.dirty, header)
    }) else {
        return;
    };
    // SAFETY: live windows of this thread.
    unsafe {
        if header {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        if dirty && !body.0.is_null() {
            let _ = InvalidateRect(Some(body), None, false);
        }
    }
}

/// Repaint table `id`'s header and border, and its rows if they changed.
pub(super) fn invalidate_header(shared: &Shared, id: WidgetId) {
    let _ = with(shared, id, |t| t.header_dirty = true);
    invalidate(shared, id);
}

// ---------------------------------------------------------------------------
// The row step
// ---------------------------------------------------------------------------

/// The outer dispatcher (`WAVE6.md` §2.1): for each table with pending
/// work, up to [`ROW_STEP_ROUNDS`] rounds of one request at a time, each
/// reply applied whole before the table is looked up again. Runs in `pump`
/// with its queue empty, so no batch is being applied and no borrow is
/// held; a request made while it runs waits for the next run.
pub(super) fn row_step(shared: &Rc<Shared>) {
    {
        let Ok(mut tables) = shared.tables.try_borrow_mut() else {
            return;
        };
        if tables.stepping || tables.tables.is_empty() {
            return;
        }
        tables.stepping = true;
    }
    for _ in 0..ROW_STEP_ROUNDS {
        let mut sent_in_round = false;
        let ids: Vec<WidgetId> = {
            let mut tables = shared.tables.borrow_mut();
            for t in tables.tables.values_mut() {
                t.state.begin_round();
            }
            let mut ids: Vec<WidgetId> = tables.tables.keys().copied().collect();
            ids.sort();
            ids
        };
        for id in ids {
            let mut sent_visible = false;
            loop {
                if shared.quit.get() {
                    break;
                }
                // Looked up again after each reply: it may have destroyed
                // the table (its pending work goes with it).
                let request = with(shared, id, |t| {
                    let r = t.state.next_request(id, &mut sent_visible);
                    if r.is_some() {
                        t.state.sent += 1;
                        t.touched();
                    }
                    r
                })
                .flatten();
                let Some(request) = request else {
                    break;
                };
                sent_in_round = true;
                if let Some(log) = shared.event_log.borrow_mut().as_mut() {
                    log.push(request.clone());
                }
                let batch = shared.core.handle_event(request);
                if let Err(err) = apply_batch(shared, batch) {
                    *shared.error.borrow_mut() = Some(err);
                    shared.quit.set(true);
                    break;
                }
                let _ = with(shared, id, |t| t.state.refresh());
            }
        }
        if !sent_in_round {
            break;
        }
    }
    let ids: Vec<WidgetId> = {
        let mut tables = shared.tables.borrow_mut();
        for t in tables.tables.values_mut() {
            t.state.end_step();
        }
        tables.stepping = false;
        tables.tables.keys().copied().collect()
    };
    for id in ids {
        // The final cache: hosts at their rows' places, the frame drawn.
        place_hosts(shared, id);
        invalidate(shared, id);
    }
}

/// Run the row step now if nothing is being dispatched (a scroll by the
/// wheel or the indicator, which has no batch): the rows it needs come
/// before its `WM_PAINT`.
pub(super) fn step_now(shared: &Rc<Shared>) {
    if shared.dispatching.get() {
        return;
    }
    super::dispatch::pump(shared);
}

/// A frame of table `id` was painted, taking `paint` of UI time: its
/// presented rows are recorded and its frame time.
pub(super) fn painted(shared: &Shared, id: WidgetId, started: Instant) {
    let Ok(mut tables) = shared.tables.try_borrow_mut() else {
        return;
    };
    let origin = *tables.started.get_or_insert_with(Instant::now);
    let now = Instant::now();
    let Some(t) = tables.tables.get_mut(&id) else {
        return;
    };
    let began = t.work_began.take().unwrap_or(started).min(started);
    t.state.presented();
    t.state.dirty = false;
    let render = now.saturating_duration_since(began);
    tables
        .frame_times
        .push(FrameTime::new(render, now - origin));
    if tables.frame_times.len() > 8192 {
        tables.frame_times.drain(..2048);
    }
}

/// The frame times since the last call.
pub(super) fn take_frame_times(shared: &Shared) -> Vec<FrameTime> {
    shared
        .tables
        .try_borrow_mut()
        .map(|mut t| std::mem::take(&mut t.frame_times))
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Hosted cells
// ---------------------------------------------------------------------------

/// Where a widget hosted in cell `key` goes: the body window and the
/// cell's content box origin in its client pixels. A row out of view puts
/// it outside the body's clip, still mapped.
pub(super) fn host_origin(shared: &Shared, key: CellKey, dpi: u32) -> Option<(HWND, i32, i32)> {
    let tables = shared.tables.try_borrow().ok()?;
    let t = tables.tables.get(&key.table)?;
    let scale = f64::from(dpi) / 96.0;
    let index = t.state.index_of(key.row)?;
    let top = t.state.top_of(index) - t.state.offset();
    let height = f64::from(t.state.height_of(index));
    let mut x = t.state.column_x(key.column) - t.state.sideways();
    let mut y = top;
    // A trailing view sits at the cell's trailing edge, inside its
    // padding, centred on the row; a filling one is the whole cell.
    let column = t.state.column_at(key.column);
    let hosted = t
        .state
        .row(index)
        .zip(column)
        .and_then(|(r, c)| r.cells.get(c))
        .and_then(|c| c.hosted);
    if let (Some(h), Some(c)) = (hosted, column) {
        if h.placement != HostedPlacement::Fill {
            let width = t.state.width_of(c);
            let pad = t.look.as_ref().map_or(0.0, |l| l.pad);
            x += f64::from((width - pad - h.width).max(0.0));
            y += (height - f64::from(h.height)) / 2.0;
        }
    }
    let (_, viewport) = t.state.viewport();
    let inside = top + height > 0.0 && top < viewport;
    let y = if inside {
        (y * scale).round() as i32
    } else {
        // Out of view: above the clip, far enough that nothing of it shows,
        // close enough for GDI's 16-bit coordinates. Never hidden: a pinned
        // host keeps its focus, its composition and its pointer.
        -((height * scale).round() as i32) - 4096
    };
    Some((t.body, (x * scale).round() as i32, y))
}

/// The widgets in the cells of table `id`, in reading order: those in the
/// rows in view, if only in part.
pub(super) fn hosted_in_view(shared: &Shared, st: &State, id: WidgetId) -> Vec<WidgetId> {
    let place = |t: &Table, key: &CellKey| {
        let view = t.state.visible()?;
        let row = t.state.index_of(key.row)?;
        let shown = row >= view.first && row - view.first < view.count;
        let column = t.state.column_at(key.column)?;
        shown.then_some((row, column, key.mount))
    };
    let hosted = |t: &Table| {
        let of_cells = st
            .content
            .widgets
            .iter()
            .filter_map(|(raw, w)| match w.parent {
                NativeParent::TableCell(key) if key.table == id => {
                    Some((place(t, &key)?, WidgetId(*raw), w.parent))
                }
                _ => None,
            });
        let mut hosted: Vec<_> = of_cells.collect();
        // One cell can have more than one, in the order they were placed.
        hosted.sort_by_key(|(at, id, parent)| {
            let order = st.content.top_order.get(parent);
            let among = order.and_then(|order| order.iter().position(|o| o == id));
            (*at, among, id.0)
        });
        hosted.into_iter().map(|(_, id, _)| id).collect()
    };
    read(shared, id, hosted).unwrap_or_default()
}

/// Move every host of table `id` to its row's place (after a scroll, an
/// edit or a reply): queued as frames and flushed together.
pub(super) fn place_hosts(shared: &Rc<Shared>, id: WidgetId) {
    let hosted: Vec<WidgetId> = {
        let Ok(st) = shared.state.try_borrow() else {
            return;
        };
        st.content
            .widgets
            .iter()
            .filter(|(_, w)| matches!(w.parent, NativeParent::TableCell(k) if k.table == id))
            .map(|(raw, _)| WidgetId(*raw))
            .collect()
    };
    if hosted.is_empty() {
        return;
    }
    {
        let Ok(mut st) = shared.state.try_borrow_mut() else {
            return;
        };
        for host in hosted {
            if !st.content.pending_frames.contains(&host) {
                st.content.pending_frames.push(host);
            }
        }
    }
    super::frames::flush_frames(shared);
    // The ring of a control in one is a window of its own beside it.
    super::list_focus::update(shared);
}

/// The scroll offset the core frames a hosted cell's window rectangle
/// with (`NativeGeometry::scroll_offset`): the rows' offset, less the
/// header, which the core's cell origins do not count.
pub(super) fn geometry_offset(shared: &Shared, id: WidgetId) -> Option<(f32, f32)> {
    let tables = shared.tables.try_borrow().ok()?;
    let t = tables.tables.get(&id)?;
    let header = t.look.as_ref().map_or(0.0, |l| f64::from(l.header_pt));
    Some((
        t.state.sideways() as f32,
        (t.state.offset() - header) as f32,
    ))
}

/// How long ago the session's clock started.
pub(super) fn since_start(shared: &Shared) -> Duration {
    shared
        .tables
        .try_borrow()
        .ok()
        .and_then(|t| t.started)
        .map_or(Duration::ZERO, |s| s.elapsed())
}

/// The cell around widget `id`, at any depth: the cell of the nearest
/// ancestor hosted in a table.
fn cell_around(shared: &Shared, id: WidgetId) -> Option<CellKey> {
    let st = shared.state.try_borrow().ok()?;
    let mut parent = st.content.widgets.get(&id.0)?.parent;
    loop {
        match parent {
            NativeParent::TableCell(cell) => return Some(cell),
            other => parent = st.content.widgets.get(&other.container()?.0)?.parent,
        }
    }
}

/// A trackbar's `WM_HSCROLL` `code` from slider `id`: one in a table's
/// cell holds its row from the first move of its thumb to the end of the
/// drag (`TB_THUMBTRACK`, `TB_ENDTRACK`), so the row stays while the
/// pointer has it (`RowHeld`).
pub(super) fn slider_scrolled(shared: &Rc<Shared>, id: WidgetId, code: u16) {
    const TB_THUMBTRACK: u16 = 5;
    const TB_ENDTRACK: u16 = 8;
    let begins = match code {
        TB_THUMBTRACK => true,
        TB_ENDTRACK => false,
        _ => return,
    };
    if !begins {
        if let Some(event) = drag_ended(shared, id) {
            super::dispatch::dispatch_event(shared, event);
        }
        return;
    }
    let Some(cell) = cell_around(shared, id) else {
        return;
    };
    let began = match shared.tables.try_borrow_mut() {
        Ok(mut tables) => tables.drags.begin(id, cell.table, cell.row),
        Err(_) => None,
    };
    if let Some(event) = began {
        super::dispatch::dispatch_event(shared, event);
    }
}

/// Slider `id` is dragged no longer, if it was: what to report.
fn drag_ended(shared: &Shared, id: WidgetId) -> Option<aluminium_core::protocol::Event> {
    shared.tables.try_borrow_mut().ok()?.drags.end(id)
}

/// Widget `id` is about to be destroyed. If it is a slider that is dragged,
/// its row is let go once the batch is done: its window's `TB_ENDTRACK`
/// would come when the backend knows the slider no more, or not at all.
pub(super) fn slider_goes(shared: &Shared, id: WidgetId) {
    if let Some(event) = drag_ended(shared, id) {
        shared.pending.borrow_mut().push_back(event);
    }
}
