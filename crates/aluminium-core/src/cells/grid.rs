//! A grid's handle, its sender and its UI side (`WAVE6.md` §6.2).
//!
//! **Threads.** The [`CellGridHandle`] owns a [`Screen`] behind a mutex.
//! [`CellGridSender::update`] locks it, runs the closure on the calling
//! thread and posts one wake to the UI thread if none is coming. The UI
//! takes the changes at most once per frame: a wake takes them at once and
//! starts a frame timer, which takes what arrived meanwhile once per frame
//! and stops after a frame with nothing new. What is sent is the
//! difference to the viewport last delivered ([`Differ`]), so frames the
//! user never saw are merged and a fast writer queues nothing.
//!
//! The UI never waits for the lock: if a writer holds it, the UI leaves a
//! flag and tries again next frame. A writer that sees the flag lets the UI
//! go first, so one `update` that returns never makes the UI miss two
//! frames in a row.
//!
//! **Who owns what.** The handle holds the `GridCore`, the UI side. The
//! grid's [`FocusHandle`] holds it too, and the mounted widget holds that
//! handle; binding it to the widget makes the core the widget's
//! [`WidgetOwner`] and the observer of its frame (`MountObserver`).

use super::diff::{Differ, ViewState};
use super::keys::{classify, KeyAction, KeyContext, ScrollBy};
use super::options::{
    Announce, CellMouse, CursorBlink, Follow, GridDimensions, GridMode, GridOptions, GridSize,
};
use super::paint::Painter;
use super::screen::{CellWidth, Changes, Screen};
use super::selection::{CellPoint, SelectMode, Selection};
use super::text::{CellText, TextCache};
use crate::protocol::{
    CellCursor, CellEdit, CellInput, CellLine, CellMetrics, CellPointer, CellPointerAction,
    CellStyle, Event, Key, Modifiers, Mutation, PointerButton, PointerEvent, PointerPhase, Prop,
    Rect, TextMeasurer, TextPoint, TextStyle,
};
use crate::runtime::{
    held, register_timer, with_current_host, FocusHandle, MountObserver, OwnerReply,
    TimerRegistration, UiHandle, WidgetOwner,
};
use crate::theme::TerminalColors;
use std::cell::{Cell as StdCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

/// How often the UI takes a busy grid's changes: once per frame.
pub(crate) const FRAME_MS: u64 = 16;

/// Typed text that appears within this long is taken as its echo (§6.8).
const ECHO: Duration = Duration::from_millis(500);

/// New lines read out per second at most (§6.3); the rest are counted.
const ANNOUNCED_PER_SECOND: usize = 5;

/// The longest a writer waits for the UI to take its turn: a UI that is
/// gone or stuck never blocks a writer for good.
const WRITER_WAIT: Duration = Duration::from_millis(100);

/// The size of a screen before its widget has one.
pub(crate) const UNPLACED: (u16, u16) = (80, 24);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

// ---------------------------------------------------------------------------
// The shared screen

/// Where a grid's writers deliver.
#[derive(Default)]
enum Phase {
    /// Not mounted: changes wait in the screen.
    #[default]
    Waiting,
    /// Mounted in this core: post wakes to it.
    Mounted(UiHandle),
}

#[derive(Default)]
struct Link {
    phase: Phase,
    /// Counts mounts: a wake from an earlier one does nothing.
    epoch: u64,
    /// A wake is posted, or the frame timer runs: writers post nothing.
    scheduled: bool,
}

/// What a grid's handle and senders share.
struct Shared {
    /// The grid's key in the UI thread's [`GRIDS`].
    id: u64,
    screen: Mutex<Screen>,
    /// The screen's columns and rows, readable without the lock.
    size: AtomicU32,
    /// The UI found the lock held and waits for its turn.
    ui_waiting: AtomicBool,
    gate: Mutex<()>,
    turn: Condvar,
    link: Mutex<Link>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Screen> {
        self.screen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn try_lock(&self) -> Option<MutexGuard<'_, Screen>> {
        match self.screen.try_lock() {
            Ok(screen) => Some(screen),
            Err(TryLockError::Poisoned(p)) => Some(p.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    fn link(&self) -> MutexGuard<'_, Link> {
        self.link.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn note_size(&self, screen: &Screen) {
        let (c, r) = screen.size();
        self.size
            .store(((c as u32) << 16) | r as u32, Ordering::Relaxed);
    }

    fn size(&self) -> (u16, u16) {
        let v = self.size.load(Ordering::Relaxed);
        ((v >> 16) as u16, v as u16)
    }

    /// A writer about to lock: if the UI is waiting for the lock, let it go
    /// first.
    fn wait_for_ui(&self) {
        if !self.ui_waiting.load(Ordering::Acquire) {
            return;
        }
        let deadline = Instant::now() + WRITER_WAIT;
        let mut gate = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        while self.ui_waiting.load(Ordering::Acquire) {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            gate = match self.turn.wait_timeout(gate, deadline - now) {
                Ok((gate, _)) => gate,
                Err(e) => e.into_inner().0,
            };
        }
    }

    /// The UI had its turn.
    fn ui_done(&self) {
        if self.ui_waiting.swap(false, Ordering::AcqRel) {
            let _gate = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
            self.turn.notify_all();
        }
    }

    /// After a change: wake the UI if no wake is coming.
    fn schedule(self: &Arc<Self>) {
        let post = {
            let mut link = self.link();
            let ui = match &link.phase {
                Phase::Mounted(ui) if !link.scheduled => Some(ui.clone()),
                _ => None,
            };
            ui.map(|ui| {
                link.scheduled = true;
                (ui, link.epoch)
            })
        };
        if let Some((ui, epoch)) = post {
            let wake = Wake {
                shared: self.clone(),
                epoch,
                done: false,
            };
            // Refused by a core that quit: dropping the wake unschedules.
            let _ = ui.run_on_ui(move || wake.run());
        }
    }
}

/// A posted wake. Dropped unrun (its core refused it, or ended), it leaves
/// the grid unscheduled, so a later mount is woken again.
struct Wake {
    shared: Arc<Shared>,
    epoch: u64,
    done: bool,
}

impl Wake {
    fn run(mut self) {
        self.done = true;
        let core = GRIDS.with(|g| g.borrow().get(&self.shared.id).and_then(Weak::upgrade));
        match core {
            Some(core) if core.epoch.get() == self.epoch => core.woken(),
            _ => self.unschedule(),
        }
    }

    fn unschedule(&self) {
        let mut link = self.shared.link();
        if link.epoch == self.epoch {
            link.scheduled = false;
        }
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        if !self.done {
            self.unschedule();
        }
    }
}

thread_local! {
    /// This (UI) thread's mounted grids, by id. Weak: the widget owns its
    /// core.
    static GRIDS: RefCell<HashMap<u64, Weak<GridCore>>> = RefCell::default();
}

// ---------------------------------------------------------------------------
// Editing a screen

/// The screen as [`CellGridSender::update`] edits it. Rows and columns
/// count from 0 at the screen's top left; edits outside it are clipped.
pub struct GridFrame<'a> {
    screen: &'a mut Screen,
}

/// What [`GridFrame::put`] wrote: mark its row as wrapped from here.
pub struct Put<'f> {
    screen: &'f mut Screen,
    row: u16,
    end: u16,
}

impl Put<'_> {
    /// Mark the row as continuing on the next one (wrapped by the program,
    /// not ended), so copying joins them.
    pub fn wrapped(self, wrapped: bool) -> Self {
        self.screen.set_wrapped(self.row, wrapped);
        self
    }

    /// The column after the last cell written.
    pub fn end(&self) -> u16 {
        self.end
    }
}

impl GridFrame<'_> {
    /// Columns and rows of the screen.
    pub fn size(&self) -> GridDimensions {
        let (columns, rows) = self.screen.size();
        GridDimensions { columns, rows }
    }

    /// Write `text` from (`row`, `column`) in `style`: one cell per
    /// character, two per wide one (by `unicode-width`), combining marks
    /// with what they follow.
    pub fn put(&mut self, row: u16, column: u16, text: &str, style: CellStyle) -> Put<'_> {
        let end = self.screen.put(row, column, text, &style);
        Put {
            screen: self.screen,
            row,
            end,
        }
    }

    /// Write `text` from (`row`, `column`) in `style` as one cluster of
    /// `width` cells, the width the program gave it, where [`Self::put`]
    /// decides by its own table (an emulator that counts `wcwidth` per
    /// code point, say a ZWJ sequence as one cell). The backends draw the
    /// cluster in those cells. An empty `text`, or one with a control
    /// character, writes nothing.
    pub fn put_cluster(
        &mut self,
        row: u16,
        column: u16,
        text: &str,
        width: CellWidth,
        style: CellStyle,
    ) -> Put<'_> {
        let end = self.screen.put_cluster(row, column, text, width, &style);
        Put {
            screen: self.screen,
            row,
            end,
        }
    }

    /// Blank `columns` of `row`.
    pub fn clear(&mut self, row: u16, columns: Range<u16>) {
        self.screen.clear(row, columns.start, columns.end);
    }

    /// Move `rows` up by `by` (down if negative). Rows that leave the top
    /// of the whole screen go to the history.
    pub fn scroll(&mut self, rows: Range<u16>, by: i32) {
        self.screen.scroll(rows.start, rows.end, by);
    }

    /// Mark `row` as continuing on the next one, for copying.
    pub fn wrapped(&mut self, row: u16, wrapped: bool) {
        self.screen.set_wrapped(row, wrapped);
    }

    /// Show the cursor there, or hide it (`None`). Until a frame does, an
    /// interactive grid shows the default cursor, [`CellCursor::new`] at
    /// (0, 0), a blinking block; a read-only grid shows none (§6.3).
    pub fn cursor(&mut self, cursor: Option<CellCursor>) {
        self.screen.set_cursor(cursor);
    }

    /// Change the screen's size. Rows lost go from the top into the history.
    pub fn resize(&mut self, columns: u16, rows: u16) {
        self.screen.resize(columns, rows);
    }

    /// Blank the whole screen.
    pub fn clear_all(&mut self) {
        self.screen.clear_all();
    }

    /// How many styles the screen keeps: those its cells use, and up to as
    /// many again written since they were last counted.
    #[doc(hidden)]
    pub fn style_count(&self) -> usize {
        self.screen.styles.len()
    }

    /// Forget the history.
    pub fn clear_history(&mut self) {
        self.screen.clear_history();
    }

    /// Replace the history, for an emulator that reflows it.
    pub fn replace_history(&mut self, lines: Vec<CellLine>) {
        self.screen.replace_history(lines);
    }

    /// The session's title, which assistive technology reads.
    pub fn title(&mut self, title: impl Into<String>) {
        self.screen.set_title(title.into());
    }

    /// This frame's new text is an echo of what the user typed: it is not
    /// announced (§6.8).
    pub fn echo(&mut self) {
        self.screen.echo();
    }

    /// Apply one edit.
    pub fn apply(&mut self, edit: CellEdit) {
        apply_edit(self.screen, edit);
    }
}

/// Apply one edit to `screen`.
pub(crate) fn apply_edit(screen: &mut Screen, edit: CellEdit) {
    match edit {
        CellEdit::Put {
            row,
            column,
            text,
            style,
        } => {
            screen.put(row, column, &text, &style);
        }
        CellEdit::Clear { row, first, end } => screen.clear(row, first, end),
        CellEdit::Scroll { top, bottom, by } => screen.scroll(top, bottom, by as i32),
        CellEdit::Wrapped { row, wrapped } => screen.set_wrapped(row, wrapped),
        CellEdit::Resize { columns, rows } => screen.resize(columns, rows),
        CellEdit::Cursor(cursor) => screen.set_cursor(cursor),
        CellEdit::ClearAll => screen.clear_all(),
        CellEdit::ClearHistory => screen.clear_history(),
        CellEdit::ReplaceHistory(lines) => screen.replace_history(lines),
        CellEdit::Title(title) => screen.set_title(title),
        CellEdit::Echo => screen.echo(),
    }
}

// ---------------------------------------------------------------------------
// The sender

/// Writes to a [`CellGrid`](crate::view::CellGrid)'s screen from any
/// thread. Made by [`CellGridHandle::sender`], then cloned and moved to the
/// thread that runs the emulator.
///
/// `CellGridSender` is `Send + Sync + Clone`. Each
/// [`update`](Self::update) applies its edits in order to the grid's
/// screen, which always holds the latest state; the UI shows it at its next
/// frame, sending only what changed since the frame it showed last, so a
/// writer faster than the display is never queued and memory does not
/// grow. Unlike a [`LogSender`](crate::view::LogSender), it does not
/// deliver every intermediate state.
///
/// What is written before the grid is mounted, or after its view is gone,
/// stays in the screen and shows when a view of the handle is mounted.
#[derive(Clone)]
pub struct CellGridSender {
    shared: Arc<Shared>,
}

impl fmt::Debug for CellGridSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CellGridSender")
            .field("grid", &self.shared.id)
            .finish()
    }
}

impl CellGridSender {
    /// Edit the screen: lock it, run `edit` on this thread, and have the UI
    /// show the result at its next frame. Returns what `edit` returns.
    pub fn update<R>(&self, edit: impl FnOnce(&mut GridFrame<'_>) -> R) -> R {
        self.shared.wait_for_ui();
        let out = {
            let mut screen = self.shared.lock();
            let out = edit(&mut GridFrame {
                screen: &mut screen,
            });
            self.shared.note_size(&screen);
            out
        };
        self.shared.schedule();
        out
    }

    /// Apply a [`CellFrame`](crate::protocol::CellFrame)'s edits, in one
    /// update.
    pub fn apply(&self, frame: crate::protocol::CellFrame) {
        self.update(|f| {
            for edit in frame.edits {
                f.apply(edit);
            }
        });
    }

    /// Columns and rows of the screen now.
    pub fn size(&self) -> GridDimensions {
        let (columns, rows) = self.shared.size();
        GridDimensions { columns, rows }
    }
}

// ---------------------------------------------------------------------------
// The UI side

/// A grid's settings from its view, and the app's callbacks.
#[derive(Clone, Default)]
pub(crate) struct Config {
    pub options: GridOptions,
    pub on_input: Option<Rc<dyn Fn(CellInput)>>,
    pub on_resize: Option<Rc<dyn Fn(GridDimensions)>>,
    pub mouse: Option<Rc<dyn Fn() -> CellMouse>>,
}

impl Config {
    /// Whether the grid takes text and keys.
    pub(crate) fn interactive(&self) -> bool {
        match self.options.mode {
            Some(GridMode::Interactive) => true,
            Some(GridMode::ReadOnly) => false,
            None => self.on_input.is_some(),
        }
    }

    fn mouse(&self) -> CellMouse {
        self.mouse
            .as_ref()
            .map_or(CellMouse::Select, |m| crate::reactive::untrack(|| m()))
    }
}

/// A drag that selects.
#[derive(Clone, Copy, Debug)]
struct Drag {
    anchor: CellPoint,
    mode: SelectMode,
    moved: bool,
}

/// A press that was reported as input.
#[derive(Clone, Copy, Debug)]
struct Pressed {
    /// The grid's widget then: a press goes with it, and nothing ends it.
    id: crate::protocol::WidgetId,
    button: PointerButton,
    /// The row and the column it was last reported in.
    cell: (u16, u16),
}

/// Rate limit of announcements.
#[derive(Default)]
struct Spoken {
    since: Option<Instant>,
    lines: usize,
    skipped: usize,
}

#[derive(Default)]
struct UiState {
    differ: Differ,
    cache: TextCache,
    painter: Option<Painter>,
    /// The widget's frame and its window's scale.
    frame: Option<(Rect, f32)>,
    metrics: Option<CellMetrics>,
    metrics_scale: Option<f32>,
    metrics_sent: Option<CellMetrics>,
    /// The line at the top, while scrolled away from the end.
    top: Option<u64>,
    screen_line: u64,
    first_line: u64,
    selection: Option<Selection>,
    drag: Option<Drag>,
    /// The press the program was told of, until it is told of its release.
    pressed: Option<Pressed>,
    /// The cell a reported pointer was last in.
    pointer_cell: Option<(u16, u16)>,
    focused: bool,
    reduce_motion: bool,
    /// Send a snapshot next.
    snapshot: bool,
    /// The size last reported to `on_resize`.
    reported: Option<GridDimensions>,
    history_cap: Option<usize>,
    typed: VecDeque<(Instant, String)>,
    spoken: Spoken,
    /// The composed fallback's lines.
    fallback: Option<crate::reactive::Signal<Vec<String>>>,
    /// The scale a fixed-size grid's natural size was measured at: set to
    /// the window's, so the widget is restyled to whole cells there.
    natural_scale: Option<crate::reactive::Signal<f32>>,
}

/// The UI side of a grid. Lives on the UI thread.
pub(crate) struct GridCore {
    me: Weak<GridCore>,
    shared: Arc<Shared>,
    pub(crate) focus: FocusHandle,
    config: RefCell<Config>,
    st: RefCell<UiState>,
    text: RefCell<Arc<CellText>>,
    timer: RefCell<Option<TimerRegistration>>,
    epoch: StdCell<u64>,
    timers: StdCell<bool>,
    /// The live view's number, 0 while none is mounted: a handle has one
    /// live view at a time.
    live: StdCell<u64>,
    /// The last view number given.
    views: StdCell<u64>,
    /// Views built while another was live, oldest first, each with the
    /// signal that makes it build the grid when it takes over.
    waiters: RefCell<VecDeque<(u64, crate::reactive::Signal<bool>)>>,
    /// Whether a view left waiting was warned about.
    refused: StdCell<bool>,
    /// The live view had the focus when it went, and where: the waiter
    /// taking over takes it once its update has settled, if it is in that
    /// window and nothing else took the focus meanwhile.
    hand_focus: RefCell<Option<crate::runtime::FocusMark>>,
}

/// What a pump found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pumped {
    /// Something was taken or sent.
    Busy,
    /// The lock was held: try next frame.
    Locked,
    /// Nothing to do: the frame timer may stop.
    Idle,
}

impl GridCore {
    fn new() -> Rc<Self> {
        let (columns, rows) = UNPLACED;
        let screen = Screen::new(columns, rows, GridOptions::default().history.lines());
        let shared = Arc::new(Shared {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            screen: Mutex::new(screen),
            size: AtomicU32::new(((columns as u32) << 16) | rows as u32),
            ui_waiting: AtomicBool::new(false),
            gate: Mutex::new(()),
            turn: Condvar::new(),
            link: Mutex::default(),
        });
        let core = Rc::new_cyclic(|me: &Weak<GridCore>| GridCore {
            me: me.clone(),
            shared,
            focus: FocusHandle::new(),
            config: RefCell::default(),
            st: RefCell::default(),
            text: RefCell::new(Arc::new(CellText::default())),
            timer: RefCell::default(),
            epoch: StdCell::new(0),
            timers: StdCell::new(true),
            live: StdCell::new(0),
            views: StdCell::new(0),
            waiters: RefCell::default(),
            refused: StdCell::new(false),
            hand_focus: RefCell::default(),
        });
        // Weakly: the handle is the core's own, so a strong observer would
        // keep the core, its history and its callbacks alive for ever. A
        // mounted grid is kept by its widget's owner entry instead.
        core.focus.set_observer(Rc::new(WeakGrid(core.me.clone())));
        core
    }

    /// A number for a view being built.
    pub(crate) fn new_view(&self) -> u64 {
        let view = self.views.get() + 1;
        self.views.set(view);
        view
    }

    /// Make `view` the live one if none is. Whether it is now.
    pub(crate) fn claim_view(&self, view: u64) -> bool {
        if self.live.get() != 0 {
            return false;
        }
        self.live.set(view);
        true
    }

    /// `view` waits for the live one to go: then the oldest waiter still
    /// mounted takes over, by `take_over` being set.
    pub(crate) fn wait_for_view(&self, view: u64, take_over: crate::reactive::Signal<bool>) {
        self.waiters.borrow_mut().push_back((view, take_over));
    }

    /// Whether `view` is still waiting.
    pub(crate) fn is_waiting(&self, view: u64) -> bool {
        self.waiters.borrow().iter().any(|(v, _)| *v == view)
    }

    /// View `view` was disposed. A waiter leaves the queue; the live one
    /// hands the grid to the oldest waiter still mounted, in the same
    /// update (its signal is written now, so its view is rebuilt in this
    /// flush). A view rebuilt in place is not a waiter: its old node is
    /// disposed (and released) before the new one is built.
    pub(crate) fn release_view(&self, view: u64) {
        if self.live.get() != view {
            self.waiters.borrow_mut().retain(|(v, _)| *v != view);
            return;
        }
        self.live.set(0);
        // As the grid last heard from the backend: a focus that went to
        // another control since is not handed on. Its node is disposed
        // before its widget, so the widget has not lost it yet.
        let focused = self.st.try_borrow().is_ok_and(|st| st.focused);
        let mut mark = focused.then(|| self.focus.focus_mark()).flatten();
        loop {
            let next = self.waiters.borrow_mut().pop_front();
            let Some((next, take_over)) = next else {
                return;
            };
            // A waiter whose scope is gone is not mounted any more.
            self.live.set(next);
            // Set first: the write may build the waiter's view at once.
            *self.hand_focus.borrow_mut() = mark.take();
            if take_over.try_set(true).is_ok() {
                return;
            }
            mark = self.hand_focus.borrow_mut().take();
            self.live.set(0);
        }
    }

    /// Where the focus was when the live view went, for the view taking
    /// over (once).
    pub(crate) fn take_hand_focus(&self) -> Option<crate::runtime::FocusMark> {
        self.hand_focus.borrow_mut().take()
    }

    /// A view still waits once its update settled: warn, once per handle,
    /// in any build. Whether this call warned.
    pub(crate) fn warn_waiting(&self) -> bool {
        if self.refused.replace(true) {
            return false;
        }
        eprintln!(
            "aluminium: a CellGridHandle (grid {}) is already shown by a live view; \
             a second view of it stays empty until that one is removed",
            self.shared.id
        );
        true
    }

    /// The view was built with `config`.
    pub(crate) fn configure(&self, config: Config) {
        // Never waits for a writer: a size that already matches takes no
        // lock, and a held lock leaves the resize to the next pump.
        if let GridSize::Fixed { columns, rows } = config.options.size {
            if self.shared.size() != (columns, rows) {
                if let Some(mut screen) = self.shared.try_lock() {
                    if screen.size() != (columns, rows) {
                        screen.resize(columns, rows);
                        self.shared.note_size(&screen);
                    }
                }
            }
        }
        *self.config.borrow_mut() = config;
        let mut st = self.st.borrow_mut();
        st.history_cap = None;
        st.metrics = None;
        st.metrics_scale = None;
        drop(st);
        // Built again in place, its widget and its handle kept: nothing
        // mounts, so an idle grid would wait for the next write.
        self.shared.schedule();
    }

    /// A fixed-size grid's natural size follows `scale`: the pump sets it
    /// to the window's.
    pub(crate) fn set_natural_scale(&self, scale: crate::reactive::Signal<f32>) {
        self.st.borrow_mut().natural_scale = Some(scale);
    }

    /// The screen's rows as text, if no writer holds the lock: what a
    /// fallback built now shows before its first pump.
    pub(crate) fn screen_rows(&self) -> Option<Vec<String>> {
        let screen = self.shared.try_lock()?;
        let (_, rows) = screen.size();
        Some(
            (0..rows)
                .map(|r| screen.row(r).map(|l| l.text()).unwrap_or_default())
                .collect(),
        )
    }

    /// Show the composed fallback's `lines` instead of a native widget.
    pub(crate) fn set_fallback(&self, lines: crate::reactive::Signal<Vec<String>>) {
        self.st.borrow_mut().fallback = Some(lines);
    }

    /// A view is being built for a new mount: forget what the last one
    /// set up (its fallback, its natural-size signal). A handle can be
    /// mounted again in a host with other capabilities, where the grid is
    /// native after a fallback or the other way.
    pub(crate) fn new_mount(&self) {
        let mut st = self.st.borrow_mut();
        st.fallback = None;
        st.natural_scale = None;
    }

    /// The theme's colours changed (or were first resolved).
    pub(crate) fn set_colors(&self, colors: TerminalColors) {
        let minimum = self.config.borrow().options.minimum_contrast;
        let mut colors = colors;
        if let Some(palette) = self.config.borrow().options.palette {
            colors.palette = palette.0;
        }
        {
            let mut st = self.st.borrow_mut();
            let painter = Painter {
                colors,
                minimum_contrast: minimum,
            };
            if st.painter == Some(painter) {
                return;
            }
            st.painter = Some(painter);
            st.differ.forget_paints();
        }
        self.refresh();
    }

    /// The platform asked for reduced motion, or stopped.
    pub(crate) fn set_reduce_motion(&self, on: bool) {
        let changed = {
            let mut st = self.st.borrow_mut();
            std::mem::replace(&mut st.reduce_motion, on) != on
        };
        if changed {
            self.refresh();
        }
    }

    fn mounted_here(&self) -> bool {
        matches!(self.shared.link().phase, Phase::Mounted(_))
    }

    /// A UI-side change: show it now if the lock is free, else next frame.
    fn refresh(&self) {
        if self.mounted_here() {
            self.pump(false);
        }
    }

    /// Woken by a writer.
    fn woken(&self) {
        if self.pump(false) != Pumped::Locked {
            // Writes that arrive within the frame wait for the timer.
            if self.timers.get() {
                self.ensure_timer();
            } else {
                self.unschedule();
            }
        }
    }

    /// Without a frame timer, the next write posts the next wake. A write
    /// made while this pump ran its callbacks (an `on_resize` that writes
    /// through a sender, say) saw the grid still scheduled and posted
    /// nothing, so look for one after unmarking it. A writer holding the
    /// lock now sees the mark gone and posts its own wake.
    fn unschedule(&self) {
        self.shared.link().scheduled = false;
        let pending = self.shared.try_lock().is_some_and(|s| s.changes().any);
        if pending {
            self.shared.schedule();
        }
    }

    fn ensure_timer(&self) {
        if self.timer.borrow().is_some() || !self.timers.get() {
            return;
        }
        let me = self.me.clone();
        let timer = register_timer(FRAME_MS, move || {
            if let Some(core) = me.upgrade() {
                if core.pump(true) == Pumped::Idle {
                    core.stop_timer();
                }
            }
        });
        match timer {
            Ok(timer) => *self.timer.borrow_mut() = Some(timer),
            // No core to time it: take everything on each wake instead.
            Err(_) => self.unschedule(),
        }
    }

    /// The lock was held: make sure a pump comes after the writer. The
    /// frame timer will; without one, the writer's own wake must, so the
    /// grid is unscheduled. A writer that let go before that saw it still
    /// scheduled and posted nothing: then post the wake here.
    fn retry_later(&self) {
        self.ensure_timer();
        if self.timer.borrow().is_some() {
            return;
        }
        self.shared.link().scheduled = false;
        if self.shared.try_lock().is_some() {
            self.shared.schedule();
        }
    }

    fn stop_timer(&self) {
        let timer = self.timer.borrow_mut().take();
        if let Some(timer) = timer {
            timer.cancel();
        }
    }

    /// The cell size at `scale`, from the backend's measurer.
    fn measure(&self, scale: f32) -> CellMetrics {
        let config = self.config.borrow();
        let style = cell_style(&config.options);
        match crate::runtime::current_measurer() {
            Some(measurer) => measurer.cell_metrics(&style, scale),
            None => crate::protocol::HeuristicMeasurer.cell_metrics(&style, scale),
        }
    }

    /// Columns and rows that fit the widget, if it has a frame.
    fn fitting(&self, st: &UiState) -> Option<(u16, u16)> {
        match self.config.borrow().options.size {
            GridSize::Fixed { columns, rows } => Some((columns, rows)),
            GridSize::Fit => {
                let (frame, _) = st.frame?;
                let m = st.metrics?;
                let count = |space: f32, cell: f32| {
                    if cell <= 0.0 {
                        return 1;
                    }
                    ((space / cell + 1e-3).floor() as i64).clamp(1, u16::MAX as i64) as u16
                };
                Some((count(frame.width, m.width), count(frame.height, m.height)))
            }
        }
    }

    /// Take the writers' changes and send what the viewport needs.
    fn pump(&self, from_tick: bool) -> Pumped {
        let Some(mut screen) = self.shared.try_lock() else {
            self.shared.ui_waiting.store(true, Ordering::Release);
            self.retry_later();
            return Pumped::Locked;
        };
        let mut st = self.st.borrow_mut();
        // The cell size, at the window's scale.
        let scale = st.frame.map_or(1.0, |(_, scale)| scale);
        if st.metrics.is_none() || st.metrics_scale != Some(scale) {
            st.metrics = Some(self.measure(scale));
            st.metrics_scale = Some(scale);
        }
        let config = self.config.borrow();
        let options = &config.options;
        if st.history_cap != Some(options.history.lines()) {
            screen.set_history_cap(options.history.lines());
            st.history_cap = Some(options.history.lines());
        }
        // The size that fits.
        let mut resized = None;
        // A fixed size holds for the fallback too (configure leaves it
        // here when a writer held the lock).
        let fits = match (st.fallback.is_none(), options.size) {
            (true, _) => self.fitting(&st),
            (false, GridSize::Fixed { columns, rows }) => Some((columns, rows)),
            (false, GridSize::Fit) => None,
        };
        if let Some((columns, rows)) = fits {
            if screen.size() != (columns, rows) {
                screen.resize(columns, rows);
            }
            let dims = GridDimensions { columns, rows };
            if options.size == GridSize::Fit && st.reported != Some(dims) {
                st.reported = Some(dims);
                resized = Some(dims);
            }
        }
        // §6.3: until the app shows or hides it, an interactive grid has
        // a blinking block at the origin and a read-only one none.
        screen.set_default_cursor(config.interactive().then(|| CellCursor::new(0, 0)));
        self.shared.note_size(&screen);
        let changes = screen.take_changes();
        // Renumbered styles: the backend's paints follow the old ids.
        if changes.restyled {
            st.snapshot = true;
        }
        let (columns, rows) = screen.size();
        let screen_line = screen.screen_line();
        let first_line = screen.first_line();
        // Which lines the view shows.
        if changes.any {
            match options.follow {
                Follow::Always => st.top = None,
                Follow::Never if st.top.is_none() && screen_line != st.screen_line => {
                    st.top = Some(st.screen_line);
                }
                _ => {}
            }
        }
        st.screen_line = screen_line;
        st.first_line = first_line;
        if let Some(top) = st.top {
            let top = top.clamp(first_line, screen_line);
            st.top = (top < screen_line).then_some(top);
        }
        // Writing over selected cells clears the selection.
        let old_text = self.text.borrow().clone();
        // The cells it covers, read from the text it was made on: a word
        // or line selection moved by a scroll must not be measured against
        // what its new line numbers held before.
        let mut extent = st
            .selection
            .map(|s| s.resolved(&old_text, &options.word_separators, columns));
        // A selection moves with text a scroll moved.
        if changes.any {
            if let Some(selection) = st.selection {
                st.selection = selection.moved(&changes);
                extent = extent.and_then(|e| e.moved(&changes));
                let anchor = st.drag.as_ref().map(|d| changes.moved_line(d.anchor.0));
                match (st.selection, anchor) {
                    (Some(_), Some(Some(line))) => {
                        if let Some(drag) = &mut st.drag {
                            drag.anchor.0 = line;
                        }
                    }
                    _ => st.drag = None,
                }
            }
        }
        if let Some(selection) = st.selection {
            // An extent a move cut into (a wrapped word or line reaching
            // past its anchor's rows) had its text changed.
            if extent
                .is_none_or(|extent| selection_written(&extent, &changes, columns, screen_line))
                || selection.anchor.0.max(selection.head.0) < first_line
            {
                st.selection = None;
                st.drag = None;
            } else if changes.any {
                // Kept: as the cells it covered, which text written beside
                // a word or line must not join (a drag in progress keeps
                // its own anchor and mode).
                st.selection = extent;
            }
        }
        // The published text.
        let mut text = if changes.any || old_text.end_line() == 0 && screen.end_line() > 0 {
            st.cache.publish(&screen)
        } else {
            (*old_text).clone()
        };
        text.caret = screen.cursor().map(|c| {
            let line = screen_line + c.row as u64;
            let index = text
                .text_line(line)
                .map_or(c.column as usize, |l| l.index_of(c.column));
            TextPoint::new(line, index as u32)
        });
        text.selection = st
            .selection
            .map(|s| s.points(&text, &options.word_separators, columns));
        text.title = screen.title().to_string();
        // What to read out.
        let spoken = if options.announce == Announce::Output && changes.any && !changes.echo {
            new_lines(
                &changes,
                &text,
                screen_line,
                rows,
                &mut st.typed,
                text.caret,
            )
        } else {
            Vec::new()
        };
        // The view; the published text reads what it shows.
        let top = st.top.unwrap_or(screen_line);
        text.set_view(top);
        let view_rows = rows.saturating_add(1);
        let cursor = screen.cursor().and_then(|c| {
            let row = (screen_line + c.row as u64).checked_sub(top)?;
            (row < view_rows as u64).then(|| {
                let mut c = c;
                c.row = row as u16;
                c.blink = st.focused
                    && match options.cursor_blink {
                        CursorBlink::Platform => c.blink && !st.reduce_motion,
                        CursorBlink::Always => true,
                        CursorBlink::Never => false,
                    };
                c
            })
        });
        let selection = st.selection.map_or_else(Vec::new, |s| {
            s.spans(&text, &options.word_separators, top, view_rows, columns)
        });
        let painter = st.painter.unwrap_or_else(default_painter);
        let view = ViewState {
            top_line: top,
            rows: view_rows,
            cursor,
            selection,
            reserved: painter.reserved(),
        };
        let fallback = st.fallback;
        let natural_scale = st
            .natural_scale
            .filter(|s| s.try_get().is_some_and(|v| v != scale));
        // A new mount shows everything again, the fallback's labels too.
        let fresh = fallback.is_some() && std::mem::take(&mut st.snapshot);
        let patch = if fallback.is_some() {
            None
        } else {
            let snapshot = std::mem::take(&mut st.snapshot);
            st.differ.diff(
                &screen,
                &view,
                &changes.scrolls,
                &mut |style| painter.paint(style),
                snapshot,
            )
        };
        let fallback_lines = fallback
            .filter(|_| fresh || changes.any || changes.resized)
            .map(|_| {
                (0..rows)
                    .map(|r| text.line(screen_line + r as u64).unwrap_or("").to_string())
                    .collect::<Vec<_>>()
            });
        let metrics = st
            .metrics
            .filter(|m| st.metrics_sent != Some(*m) && fallback.is_none());
        if metrics.is_some() {
            st.metrics_sent = metrics;
        }
        let quiet = !changes.any && patch.is_none() && metrics.is_none() && st.spoken.skipped == 0;
        if quiet && (from_tick || !self.timers.get()) {
            // Under the screen lock, so a writer that changes it from now
            // on sees this and wakes the UI again.
            self.shared.link().scheduled = false;
        }
        drop(screen);
        self.shared.ui_done();
        let on_resize = config.on_resize.clone();
        drop(config);
        // Read out at most a few lines a second; count the rest.
        let announce = st.spoken_lines(spoken, &text);
        drop(st);
        *self.text.borrow_mut() = Arc::new(text);
        // Send.
        if let Some(m) = metrics {
            let set = |id| Mutation::SetProp {
                id,
                prop: Prop::CellMetrics(m),
            };
            self.focus.emit_now(|_| true, set);
        }
        if let Some(patch) = patch {
            let update = |id| Mutation::UpdateCells {
                id,
                patch: Box::new(patch),
            };
            let sent = self.focus.emit_now(|_| true, update);
            if !sent {
                // Never delivered: the next patch replaces everything.
                let mut st = self.st.borrow_mut();
                st.differ.reset();
                st.metrics_sent = None;
            }
        }
        if let (Some(signal), Some(lines)) = (fallback, fallback_lines) {
            let _ = signal.try_set(lines);
        }
        if let Some(signal) = natural_scale {
            let _ = signal.try_set(scale);
        }
        if !announce.is_empty() && announcements() {
            crate::view::announce(announce);
        }
        if let Some(dims) = resized {
            if let Some(on_resize) = on_resize {
                on_resize(dims);
            }
        }
        if quiet {
            Pumped::Idle
        } else {
            Pumped::Busy
        }
    }

    /// The frame layout gave the widget. Called with the tree borrowed:
    /// only records, and posts a pump.
    fn observe_frame(&self, frame: Rect, scale: f32) {
        let Ok(mut st) = self.st.try_borrow_mut() else {
            return;
        };
        if st.frame == Some((frame, scale)) {
            return;
        }
        st.frame = Some((frame, scale));
        drop(st);
        self.shared.schedule();
    }

    // ---- what the handle does ----

    fn columns(&self) -> u16 {
        self.shared.size().0
    }

    fn selected_text(&self) -> Option<String> {
        let selection = self.st.borrow().selection?;
        let text = self.text.borrow().clone();
        let config = self.config.borrow();
        Some(selection.copy_text(&text, &config.options.word_separators, self.columns()))
    }

    fn copy(&self) -> bool {
        let Some(text) = self.selected_text().filter(|t| !t.is_empty()) else {
            return false;
        };
        // Through the grid's own core, so a handle used outside an event
        // copies too; the mutation goes with the next batch.
        self.focus.emit_if(
            |c| c.clipboard_write,
            move |_| Mutation::SetClipboardText { text },
        )
    }

    fn select_all(&self) {
        // `.selectable(false)` turns every way of selecting off.
        if !self.config.borrow().options.selectable {
            return;
        }
        let text = self.text.borrow().clone();
        let all = Selection::all(text.first_line(), text.end_line(), self.columns());
        self.st.borrow_mut().selection = Some(all);
        self.refresh();
    }

    fn clear_selection(&self) {
        let had = {
            let mut st = self.st.borrow_mut();
            st.drag = None;
            st.selection.take().is_some()
        };
        if had {
            self.refresh();
        }
    }

    /// Scroll the view by `by`.
    fn scroll(&self, by: ScrollBy) {
        {
            let mut st = self.st.borrow_mut();
            let page = self.shared.size().1.max(1) as i64;
            let now = st.top.unwrap_or(st.screen_line) as i64;
            let to = match by {
                ScrollBy::Lines(n) => now + n as i64,
                ScrollBy::Pages(n) => now + n as i64 * page,
                ScrollBy::Start => st.first_line as i64,
                ScrollBy::End => st.screen_line as i64,
            };
            let to = to.clamp(st.first_line as i64, st.screen_line as i64) as u64;
            st.top = (to < st.screen_line).then_some(to);
        }
        self.refresh();
    }

    /// The user typed or pasted: back to the end, if asked.
    fn input_scrolls(&self) {
        if !self.config.borrow().options.scroll_on_input {
            return;
        }
        let moved = self.st.borrow_mut().top.take().is_some();
        if moved {
            self.refresh();
        }
    }

    fn send_input(&self, input: CellInput) {
        let on_input = self.config.borrow().on_input.clone();
        if let Some(on_input) = on_input {
            on_input(input);
        }
    }

    fn key(&self, id: crate::protocol::WidgetId, key: Key, modifiers: Modifiers) -> OwnerReply {
        let mac = mac_keys();
        let action = {
            let config = self.config.borrow();
            let st = self.st.borrow();
            let cx = KeyContext {
                mac,
                interactive: config.interactive(),
                tab: config.options.tab_key,
                copy_key: config.options.copy_key,
                has_selection: st.selection.is_some(),
                has_history: st.first_line < st.screen_line,
                pass_through: &config.options.pass_through,
            };
            classify(key, modifiers, &cx)
        };
        match action {
            // Step 2 (§6.4): the grid moves the focus on itself, in the
            // window's Tab order, since no platform's own traversal takes
            // Ctrl-Tab from every view (Win32's dialog navigation does
            // not). With nothing else to focus the key goes on.
            KeyAction::FocusNext | KeyAction::FocusPrevious => {
                let forward = action == KeyAction::FocusNext;
                match self.focus.neighbour(forward) {
                    Some(id) => OwnerReply::consumed(vec![Mutation::Focus { id }]),
                    None => OwnerReply::default(),
                }
            }
            KeyAction::Window => OwnerReply::default(),
            KeyAction::Copy => {
                self.copy();
                // Ctrl-C copies and clears; ⌘C, Ctrl-Shift-C and
                // Ctrl-Insert keep it.
                if !mac && modifiers == Modifiers::CONTROL && key != Key::Insert {
                    self.clear_selection();
                }
                OwnerReply::consumed(Vec::new())
            }
            KeyAction::Paste => OwnerReply::consumed(vec![Mutation::PasteCells { id }]),
            KeyAction::SelectAll => {
                self.select_all();
                OwnerReply::consumed(Vec::new())
            }
            KeyAction::Scroll(by) => {
                self.scroll(by);
                OwnerReply::consumed(Vec::new())
            }
            KeyAction::Program => {
                self.input_scrolls();
                self.send_input(CellInput::Key { key, modifiers });
                OwnerReply::consumed(Vec::new())
            }
        }
    }

    /// The cell under (`x`, `y`) of the widget, in viewport rows.
    fn cell_at(&self, x: f32, y: f32) -> (u16, u16) {
        let st = self.st.borrow();
        let m = st
            .metrics
            .unwrap_or(CellMetrics::new(8.0, 16.0, 12.0, 13.0));
        let (columns, rows) = self.shared.size();
        let column = (x / m.width.max(1.0))
            .floor()
            .clamp(0.0, columns.saturating_sub(1) as f32);
        let row = (y / m.height.max(1.0)).floor().clamp(0.0, rows as f32);
        (row as u16, column as u16)
    }

    fn pointer(&self, p: PointerEvent) {
        let (row, column) = self.cell_at(p.x, p.y);
        let (dragging, pressed) = {
            let st = self.st.borrow();
            (st.drag.is_some(), st.pressed.filter(|its| its.id == p.id))
        };
        let (report, selectable, copy_on_select) = {
            let config = self.config.borrow();
            (
                // A selecting drag goes on selecting to its end, and a press
                // that was reported is to its own, with Shift too.
                config.mouse() == CellMouse::Report
                    && config.interactive()
                    && (pressed.is_some() || !p.modifiers.contains(Modifiers::SHIFT))
                    && !dragging,
                config.options.selectable,
                config.options.copy_on_select,
            )
        };
        if report || pressed.is_some() {
            let cell = (row, column);
            let (action, (row, column)) = match (p.phase, pressed) {
                (PointerPhase::Down, _) if report => {
                    let Some(button) = p.button else { return };
                    let mut st = self.st.borrow_mut();
                    let id = p.id;
                    st.pressed = Some(Pressed { id, button, cell });
                    st.pointer_cell = Some(cell);
                    (CellPointerAction::Press(button), cell)
                }
                (PointerPhase::Move, _) if report => {
                    let mut st = self.st.borrow_mut();
                    if st.pointer_cell.replace(cell) == Some(cell) {
                        return;
                    }
                    if let Some(pressed) = &mut st.pressed {
                        pressed.cell = cell;
                    }
                    (CellPointerAction::Move { held: p.button }, cell)
                }
                // A program that hears a press and no release stays in its
                // drag: it hears one however the press ends, and whatever the
                // pointer does in the grid by then.
                (PointerPhase::Up, Some(pressed)) => {
                    (CellPointerAction::Release(pressed.button), cell)
                }
                (PointerPhase::Cancel, Some(pressed)) => {
                    (CellPointerAction::Release(pressed.button), pressed.cell)
                }
                _ => return,
            };
            if matches!(action, CellPointerAction::Release(_)) {
                self.st.borrow_mut().pressed = None;
            }
            let input = CellPointer::new(action, row, column, p.modifiers);
            self.send_input(CellInput::Pointer(input));
            return;
        }
        if !selectable {
            return;
        }
        let height = self.st.borrow().frame.map_or(f32::MAX, |(f, _)| f.height);
        let line = |core: &GridCore| {
            let st = core.st.borrow();
            st.top.unwrap_or(st.screen_line) + row as u64
        };
        match p.phase {
            PointerPhase::Down if p.button == Some(PointerButton::Primary) => {
                let mode = match p.click_count {
                    2 => SelectMode::Word,
                    n if n >= 3 => SelectMode::Line,
                    _ if p.modifiers.contains(Modifiers::ALT) => SelectMode::Block,
                    _ => SelectMode::Character,
                };
                let at = (line(self), column);
                {
                    let mut st = self.st.borrow_mut();
                    st.drag = Some(Drag {
                        anchor: at,
                        mode,
                        moved: false,
                    });
                    st.selection =
                        (mode != SelectMode::Character).then(|| Selection::new(at, at, mode));
                }
                self.refresh();
            }
            PointerPhase::Move => {
                let Some(drag) = self.st.borrow().drag else {
                    return;
                };
                // Dragging past an edge scrolls.
                if p.y < 0.0 {
                    self.scroll(ScrollBy::Lines(-1));
                } else if p.y > height {
                    self.scroll(ScrollBy::Lines(1));
                }
                let at = (line(self), column);
                {
                    let mut st = self.st.borrow_mut();
                    st.drag = Some(Drag {
                        moved: true,
                        ..drag
                    });
                    st.selection = Some(Selection::new(drag.anchor, at, drag.mode));
                }
                self.refresh();
            }
            PointerPhase::Up => {
                let drag = self.st.borrow_mut().drag.take();
                if let Some(drag) = drag {
                    if drag.mode == SelectMode::Character && !drag.moved {
                        self.clear_selection();
                    } else if copy_on_select {
                        self.copy();
                    }
                }
            }
            PointerPhase::Cancel => self.st.borrow_mut().drag = None,
            _ => {}
        }
    }
}

/// Whether keys follow macOS's rules (the core's keyboard platform).
fn mac_keys() -> bool {
    crate::runtime::keyboard_platform() == crate::theme::Platform::MacOS
}

/// Default painter before the theme's colours arrive.
fn default_painter() -> Painter {
    let platform = crate::theme::Platform::current();
    let theme = crate::theme::Theme::for_platform(platform);
    Painter::new(theme.terminal_colors(platform, crate::protocol::Appearance::Light, false))
}

/// Whether the backend reads announcements, without the debug warning a
/// grid with nothing to say would cause.
fn announcements() -> bool {
    with_current_host(|host, _, _| host.capabilities().announcements).unwrap_or(false)
}

/// The text style of `options`' cells.
pub(crate) fn cell_style(options: &GridOptions) -> TextStyle {
    let size = options.font_size.unwrap_or_else(|| {
        crate::runtime::current_metrics()
            .map(|m| m.body_font().size)
            .unwrap_or(13.0)
    });
    TextStyle {
        size,
        family: options.font,
        line_height: options.line_height,
        ..TextStyle::default()
    }
}

/// Whether `changes` wrote over `selection`, a resolved one (its cells).
fn selection_written(
    selection: &Selection,
    changes: &Changes,
    columns: u16,
    screen_line: u64,
) -> bool {
    if !changes.any {
        return false;
    }
    if changes.history_replaced {
        return true;
    }
    match &changes.written {
        Some(written) => written
            .iter()
            .any(|&(line, first, end)| selection.touches(line, first, end, columns)),
        // Too many writes to list: any on the screen.
        None => selection.anchor.0.max(selection.head.0) >= screen_line,
    }
}

/// The lines this take wrote, for reading out: each with text, not an
/// echo of what was typed in the last half second. Only their numbers:
/// a line's text is made when it is read out (most of a flood is only
/// counted, and its history blocks need no text).
fn new_lines(
    changes: &Changes,
    text: &CellText,
    screen_line: u64,
    rows: u16,
    typed: &mut VecDeque<(Instant, String)>,
    caret: Option<TextPoint>,
) -> Vec<u64> {
    expire_typed(typed);
    let typed_text: String = typed.iter().map(|(_, t)| t.as_str()).collect();
    let mut lines: Vec<u64> = match &changes.written {
        Some(written) => written.iter().map(|w| w.0).collect(),
        None => (screen_line..screen_line + rows as u64).collect(),
    };
    lines.sort_unstable();
    lines.dedup();
    lines.retain(|&line| {
        if !text.has_text(line) {
            return false;
        }
        // An echo: what was typed, appearing at the cursor.
        let at_cursor = caret.is_some_and(|c| c.line == line);
        !(at_cursor
            && !typed_text.trim().is_empty()
            && text
                .line(line)
                .is_some_and(|shown| shown.trim_end().ends_with(typed_text.trim())))
    });
    lines
}

/// Forget what was typed longer ago than an echo takes.
fn expire_typed(typed: &mut VecDeque<(Instant, String)>) {
    let now = Instant::now();
    while typed
        .front()
        .is_some_and(|(at, _)| now.duration_since(*at) > ECHO)
    {
        typed.pop_front();
    }
}

impl UiState {
    /// What to announce now of `lines` of `text`: at most
    /// [`ANNOUNCED_PER_SECOND`] a second, then "and N more lines".
    fn spoken_lines(&mut self, lines: Vec<u64>, text: &CellText) -> String {
        let now = Instant::now();
        let spoken = &mut self.spoken;
        let mut out = Vec::new();
        let fresh = spoken
            .since
            .is_none_or(|since| now.duration_since(since) >= Duration::from_secs(1));
        if fresh {
            if spoken.skipped > 0 {
                out.push(more_lines(spoken.skipped));
                spoken.skipped = 0;
            }
            spoken.since = Some(now);
            spoken.lines = 0;
        }
        for line in lines {
            if spoken.lines < ANNOUNCED_PER_SECOND {
                // Not `line`: that would make and keep its block's text.
                let said = text.line_once(line).unwrap_or_default();
                // White space alone says nothing and costs nothing.
                if said.trim().is_empty() {
                    continue;
                }
                spoken.lines += 1;
                out.push(said.trim_end().to_string());
            } else {
                spoken.skipped += 1;
            }
        }
        out.join("\n")
    }
}

fn more_lines(n: usize) -> String {
    if n == 1 {
        "and 1 more line".into()
    } else {
        format!("and {n} more lines")
    }
}

impl MountObserver for GridCore {
    fn mounted(
        &self,
        handle: &FocusHandle,
        ui: UiHandle,
        _previous: Option<Rc<dyn MountObserver>>,
    ) {
        let epoch = self.epoch.get() + 1;
        self.epoch.set(epoch);
        self.stop_timer();
        self.timers
            .set(with_current_host(|host, _, _| host.capabilities().timers).unwrap_or(true));
        GRIDS.with(|g| g.borrow_mut().insert(self.shared.id, self.me.clone()));
        let fallback = self.st.borrow().fallback.is_some();
        if !fallback {
            let me = self.me.clone();
            let observe: Rc<dyn Fn(Rect, f32)> = Rc::new(move |frame, scale| {
                if let Some(core) = me.upgrade() {
                    core.observe_frame(frame, scale);
                }
            });
            let owner: Option<Rc<dyn WidgetOwner>> =
                self.me.upgrade().map(|c| c as Rc<dyn WidgetOwner>);
            if let Some(owner) = owner {
                if let Some(Some(placed)) = handle.own_widget(owner, observe) {
                    if let Ok(mut st) = self.st.try_borrow_mut() {
                        st.frame = Some(placed);
                    }
                }
            }
        }
        {
            let mut st = self.st.borrow_mut();
            // A new widget: everything is sent again.
            st.differ.reset();
            st.snapshot = true;
            st.metrics_sent = None;
            st.reported = None;
            st.focused = false;
        }
        {
            let mut link = self.shared.link();
            link.phase = Phase::Mounted(ui);
            link.epoch = epoch;
            link.scheduled = false;
        }
        self.shared.schedule();
    }

    fn unmounted(&self) -> Option<u64> {
        let _ = GRIDS.try_with(|g| g.borrow_mut().remove(&self.shared.id));
        {
            let mut link = self.shared.link();
            link.phase = Phase::Waiting;
            link.scheduled = false;
        }
        // Not stopped here: the core may be borrowed. It stops it.
        self.timer.borrow_mut().take().map(|timer| timer.id)
    }

    fn ends_mid_line(&self) -> bool {
        false
    }
}

/// The focus handle's observer: the grid, without keeping it.
struct WeakGrid(Weak<GridCore>);

impl MountObserver for WeakGrid {
    fn mounted(&self, handle: &FocusHandle, ui: UiHandle, previous: Option<Rc<dyn MountObserver>>) {
        if let Some(core) = self.0.upgrade() {
            core.mounted(handle, ui, previous);
        }
    }

    fn unmounted(&self) -> Option<u64> {
        self.0.upgrade().and_then(|core| core.unmounted())
    }

    fn ends_mid_line(&self) -> bool {
        false
    }
}

impl WidgetOwner for GridCore {
    fn event(&self, event: Event) -> OwnerReply {
        match event {
            Event::KeyDown { id, key, modifiers } => return self.key(id, key, modifiers),
            Event::CellText { text, .. } => {
                let config = self.config.borrow();
                if config.interactive() && !text.is_empty() {
                    // Kept only to tell an echo from output that is read
                    // out; not kept when nothing is, and never for long.
                    if config.options.announce == Announce::Output {
                        let mut st = self.st.borrow_mut();
                        expire_typed(&mut st.typed);
                        st.typed.push_back((Instant::now(), text.clone()));
                    }
                    drop(config);
                    self.input_scrolls();
                    self.send_input(CellInput::Text(text));
                }
            }
            Event::CellPaste { text, .. } => {
                if self.config.borrow().interactive() && !text.is_empty() {
                    self.input_scrolls();
                    self.send_input(CellInput::Paste(text));
                }
            }
            Event::CellScrolled { line, .. } => {
                {
                    let mut st = self.st.borrow_mut();
                    let line = if line.is_finite() {
                        line.max(0.0) as u64
                    } else {
                        0
                    };
                    let line = line.clamp(st.first_line, st.screen_line);
                    st.top = (line < st.screen_line).then_some(line);
                }
                self.refresh();
            }
            Event::CellSnapshotRequested { .. } => {
                self.st.borrow_mut().snapshot = true;
                self.refresh();
            }
            // `.selectable(false)` refuses assistive selection too.
            Event::CellSelectRequested { start, end, .. }
                if self.config.borrow().options.selectable =>
            {
                let text = self.text.borrow().clone();
                self.st.borrow_mut().selection = Selection::from_points(&text, start, end);
                self.refresh();
            }
            Event::FocusChanged { focused, .. } => {
                let changed = {
                    let mut st = self.st.borrow_mut();
                    std::mem::replace(&mut st.focused, focused) != focused
                };
                if changed {
                    if self.config.borrow().interactive() {
                        self.send_input(CellInput::Focus(focused));
                    }
                    self.refresh();
                }
            }
            Event::Pointer(p) => self.pointer(p),
            _ => {}
        }
        OwnerReply::default()
    }

    fn cell_text(&self) -> Option<Arc<CellText>> {
        Some(self.text.borrow().clone())
    }
}

// ---------------------------------------------------------------------------
// The handle

/// A terminal grid's screen and its controls, kept by the app. Make one,
/// show it with [`CellGrid::new`](crate::view::CellGrid::new), and write
/// to it from any thread through a [`sender`](Self::sender). Cheap to
/// clone; clones are the same grid.
///
/// # One live view
///
/// A handle is shown by one view at a time. A second
/// [`CellGrid`](crate::view::CellGrid) of the same handle, mounted while
/// the first is shown, waits: until it takes over it takes no room
/// (whatever size, padding or margin the app gave it; only its test id is
/// kept), has no focus and no input, and says nothing to assistive
/// clients. The live view keeps its callbacks, its output and its focus,
/// and removing a waiting view does not touch it.
///
/// When the live view is removed, the oldest waiting view still mounted
/// takes over in the same update: it takes its own size, shows the screen
/// as it was, gets its own callbacks and is seen by assistive clients. If
/// the live view had the keyboard focus when it was removed, the view
/// taking over takes it once the update has settled, but only in the same
/// window, only if nothing that can move the focus happened meanwhile (a
/// control or window focused, an alert, file dialog, context menu,
/// popover or modal opened), and only if that window is not behind an
/// alert or modal then. It never moves the focus to another window, and
/// never activates one. A waiting
/// view removed first never takes over. So switching between two
/// [`show`](crate::view::show) branches with the same handle hands the
/// grid over whichever branch is mounted first, and a view rebuilt in
/// place by a [`Dyn`](crate::view::Dyn) replaces the old one.
///
/// A view still waiting once its update has settled (two views genuinely
/// shown at once) prints a warning, once per handle, in any build; it
/// never panics. A handoff within one update prints nothing.
#[derive(Clone)]
pub struct CellGridHandle(pub(crate) Rc<GridCore>);

impl Default for CellGridHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for CellGridHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CellGridHandle")
            .field("grid", &self.0.shared.id)
            .field("size", &self.size())
            .finish()
    }
}

impl CellGridHandle {
    pub fn new() -> Self {
        CellGridHandle(GridCore::new())
    }

    /// Whether `command` is held, as a scope is built before its turn.
    fn held(&self, command: fn(&Self)) -> bool {
        let early = held::early();
        if early {
            let grid = self.clone();
            held::hold(move || command(&grid));
        }
        early
    }

    /// Whether a view of this handle was left waiting for another to go
    /// and was warned about. For tests.
    #[doc(hidden)]
    pub fn warned_of_a_waiting_view(&self) -> bool {
        self.0.refused.get()
    }

    /// A sender, to write to the screen from any thread.
    pub fn sender(&self) -> CellGridSender {
        CellGridSender {
            shared: self.0.shared.clone(),
        }
    }

    /// Edit the screen on the UI thread, as
    /// [`CellGridSender::update`] does on any other.
    pub fn update<R>(&self, edit: impl FnOnce(&mut GridFrame<'_>) -> R) -> R {
        let out = {
            let mut screen = self.0.shared.lock();
            let out = edit(&mut GridFrame {
                screen: &mut screen,
            });
            self.0.shared.note_size(&screen);
            out
        };
        self.0.shared.schedule();
        out
    }

    /// Columns and rows of the screen.
    pub fn size(&self) -> GridDimensions {
        let (columns, rows) = self.0.shared.size();
        GridDimensions { columns, rows }
    }

    /// The selected text as copying gives it, if there is a selection.
    pub fn selected_text(&self) -> Option<String> {
        self.0.selected_text()
    }

    /// Select the whole history and screen; nothing when the grid is not
    /// [`selectable`](crate::view::CellGrid::selectable).
    ///
    /// This and the other commands below, given while a scope is built
    /// ([`ThemeScope::new_with`](crate::ThemeScope::new_with)), wait for the
    /// scope's turn, after the views in front of it are mounted.
    pub fn select_all(&self) {
        if self.held(Self::select_all) {
            return;
        }
        self.0.select_all();
    }

    pub fn clear_selection(&self) {
        if self.held(Self::clear_selection) {
            return;
        }
        self.0.clear_selection();
    }

    /// Copy the selection to the clipboard. Returns whether there was one
    /// to copy and the backend writes the clipboard; while a scope is built,
    /// `true` only means that the command was taken.
    pub fn copy(&self) -> bool {
        if self.held(|grid| _ = grid.copy()) {
            return true;
        }
        self.0.copy()
    }

    /// Show the end of the output, the screen.
    pub fn scroll_to_end(&self) {
        if self.held(Self::scroll_to_end) {
            return;
        }
        self.0.scroll(ScrollBy::End);
    }

    /// Give the grid the keyboard focus.
    pub fn focus(&self) {
        self.0.focus.focus();
    }

    /// The text assistive technology reads: the latest published snapshot.
    pub fn text(&self) -> Arc<CellText> {
        self.0.text.borrow().clone()
    }

    /// The core's own copy of what the backend shows, for tests.
    #[doc(hidden)]
    pub fn top_line(&self) -> Option<u64> {
        self.0.st.borrow().top
    }
}

#[cfg(test)]
#[path = "grid_tests.rs"]
mod tests;
