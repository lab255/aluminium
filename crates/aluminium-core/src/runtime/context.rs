//! Thread-local build/event context: the window and core currently being
//! built or handling an event, plus timer and file-dialog registration.

use super::{CoreInner, PendingFileDialog};
use crate::protocol::{
    Appearance, FileDialogKind, FileDialogOptions, Mutation, Size, WidgetId, WindowAppearance,
    WindowId,
};
use crate::reactive::Signal;
use crate::view::presentation::{
    ContextMenuSource, HostHandle, MenuKind, PresentationHost, PresentationState,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

thread_local! {
    /// Window whose UI is currently being built (for `use_window_size`).
    pub(super) static CURRENT_WINDOW: RefCell<Option<Signal<Size>>> = const { RefCell::new(None) };
    pub(super) static CURRENT_APPEARANCE: RefCell<Option<Signal<Appearance>>> = const { RefCell::new(None) };
    pub(super) static CURRENT_CORE: RefCell<Option<Weak<RefCell<CoreInner>>>> = const { RefCell::new(None) };
    pub(super) static CURRENT_WINDOW_ID: RefCell<Option<WindowId>> = const { RefCell::new(None) };
}

/// Everything a window's build context sets: the window id, its size and
/// appearance signals, and the core. Entered while a window's UI is built
/// (at `init`, when a window opens, and on every `Dyn` rebuild) and
/// restored when dropped, on unwind too, so a builder that panics cannot
/// leave a stale window or core current on this thread. The commands a scope
/// around it holds back are suspended meanwhile ([`held::apart`](super::held::apart)).
pub(super) struct BuildContextGuard {
    size: Option<Signal<Size>>,
    appearance: Option<Signal<Appearance>>,
    core: Option<Weak<RefCell<CoreInner>>>,
    _window: CurrentWindowGuard,
    /// What is asked of handles in here is not the opener's.
    _queue: super::held::Restore,
}

impl BuildContextGuard {
    pub(super) fn enter(
        core: &Rc<RefCell<CoreInner>>,
        window: WindowId,
        size: Option<Signal<Size>>,
        appearance: Option<Signal<Appearance>>,
    ) -> Self {
        let window_guard = CurrentWindowGuard::enter(Some(window));
        Self {
            size: CURRENT_WINDOW.with(|slot| slot.replace(size)),
            appearance: CURRENT_APPEARANCE.with(|slot| slot.replace(appearance)),
            core: CURRENT_CORE.with(|slot| slot.replace(Some(Rc::downgrade(core)))),
            _window: window_guard,
            _queue: super::held::apart(),
        }
    }
}

impl Drop for BuildContextGuard {
    fn drop(&mut self) {
        let (size, appearance, core) = (self.size.take(), self.appearance.take(), self.core.take());
        let _ = CURRENT_WINDOW.try_with(|slot| *slot.borrow_mut() = size);
        let _ = CURRENT_APPEARANCE.try_with(|slot| *slot.borrow_mut() = appearance);
        let _ = CURRENT_CORE.try_with(|slot| *slot.borrow_mut() = core);
    }
}

pub(super) struct CurrentCoreGuard(Option<Weak<RefCell<CoreInner>>>);
impl CurrentCoreGuard {
    pub(super) fn enter(core: &Rc<RefCell<CoreInner>>) -> Self {
        Self(CURRENT_CORE.with(|slot| slot.replace(Some(Rc::downgrade(core)))))
    }
}
impl Drop for CurrentCoreGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        let _ = CURRENT_CORE.try_with(|slot| *slot.borrow_mut() = previous);
    }
}

pub(super) struct CurrentWindowGuard(Option<WindowId>);
impl CurrentWindowGuard {
    pub(super) fn enter(window: Option<WindowId>) -> Self {
        Self(CURRENT_WINDOW_ID.with(|slot| slot.replace(window)))
    }
}
impl Drop for CurrentWindowGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        let _ = CURRENT_WINDOW_ID.try_with(|slot| *slot.borrow_mut() = previous);
    }
}

pub(crate) fn current_window_size() -> Option<Signal<Size>> {
    CURRENT_WINDOW.with(|w| *w.borrow())
}
pub(crate) fn current_appearance() -> Option<Signal<Appearance>> {
    CURRENT_APPEARANCE.with(|v| *v.borrow())
}

/// Why a window-scoped call could not run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum ContextError {
    /// Called outside a window build and outside the handling of an event
    /// (or timer tick) that belongs to a window.
    NoWindow,
    /// The core that built the window has been dropped.
    CoreDropped,
}

impl std::fmt::Display for ContextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ContextError::NoWindow => {
                "must be called while building a window or handling one of its events"
            }
            ContextError::CoreDropped => "the UI core is no longer alive",
        })
    }
}

impl std::error::Error for ContextError {}

/// The current window and the core it belongs to.
pub(super) fn current_window_in_core() -> Result<(WindowId, Rc<RefCell<CoreInner>>), ContextError> {
    let window = CURRENT_WINDOW_ID
        .with(|slot| *slot.borrow())
        .ok_or(ContextError::NoWindow)?;
    let core = CURRENT_CORE
        .with(|slot| slot.borrow().clone())
        .ok_or(ContextError::NoWindow)?
        .upgrade()
        .ok_or(ContextError::CoreDropped)?;
    Ok((window, core))
}

pub(crate) fn current_window_appearance_setter() -> Option<impl Fn(WindowAppearance) + Clone> {
    let window = CURRENT_WINDOW_ID.with(|slot| *slot.borrow())?;
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone())?;
    // Called after the core is gone (a callback the app kept), it does
    // nothing: there is no window left to change.
    Some(move |appearance| {
        if let Some(strong) = core.upgrade() {
            let mut inner = strong.borrow_mut();
            // Kept past its window's close, it has nothing left to change.
            if inner.windows.iter().any(|w| w.id == window && w.open) {
                inner
                    .tree
                    .mutations
                    .push(Mutation::SetWindowAppearance { window, appearance });
            }
        }
    })
}

pub(crate) fn set_current_window_appearance(appearance: WindowAppearance) {
    try_set_window_appearance(appearance)
        .unwrap_or_else(|e| panic!("set_window_appearance(): {e}"));
}

/// [`set_window_appearance`](crate::set_window_appearance), returning an
/// error instead of panicking outside a window's build or events.
pub fn try_set_window_appearance(appearance: WindowAppearance) -> Result<(), ContextError> {
    let (window, core) = current_window_in_core()?;
    core.borrow_mut()
        .tree
        .mutations
        .push(Mutation::SetWindowAppearance { window, appearance });
    Ok(())
}

/// The presentation layer's view of the core (see `view::presentation`).
impl PresentationHost for CoreInner {
    fn presentation(&mut self) -> &mut PresentationState {
        &mut self.presentation
    }
    fn emit(&mut self, mutation: Mutation) {
        self.tree.mutations.push(mutation);
    }
    fn resolve_menu(&mut self, menu: &mut crate::protocol::NativeMenu) {
        self.tree.resolve_menu(menu);
    }
    fn menu_source(&self, id: WidgetId, kind: MenuKind) -> Option<ContextMenuSource> {
        let handlers = self.handlers.get(&id)?;
        match kind {
            MenuKind::Context => handlers.context_menu.clone(),
            MenuKind::Select => handlers.own_menu().cloned(),
        }
    }
    fn focus_toolbar_item(
        &mut self,
        window: WindowId,
        item: crate::protocol::ToolbarItemId,
        early: Option<u64>,
    ) {
        let target = crate::tree::store::FocusTarget::ToolbarItem { window, item };
        self.tree.ask_focus_at(target, early);
    }
    fn widget_window(&self, id: WidgetId) -> Option<WindowId> {
        self.window_of_widget(id)
    }
    fn window_is_open(&self, window: WindowId) -> bool {
        self.windows.iter().any(|w| w.id == window && w.open)
            // A window the ops client opened (W6-A2's shell ops).
            || self.tree.window(window).is_some_and(|w| w.client)
    }
    fn capabilities(&self) -> crate::protocol::Capabilities {
        self.capabilities
    }
    fn widget_rect(&mut self, id: WidgetId) -> Option<crate::protocol::Rect> {
        self.tree.relayout_if_dirty();
        self.tree.window_rect(id)
    }
    fn widget_scrolled_out(&mut self, id: WidgetId) -> bool {
        self.tree.relayout_if_dirty();
        self.tree.scrolled_out(id)
    }
    fn window_size(&self, window: WindowId) -> Option<crate::protocol::Size> {
        self.window_size_signal(window).map(|s| s.get_untracked())
    }
    fn window_size_signal(&self, window: WindowId) -> Option<Signal<crate::protocol::Size>> {
        self.windows
            .iter()
            .find(|w| w.id == window && w.open)
            .map(|w| w.size_signal)
            // A window the ops client opened (W6-A2's shell ops).
            .or_else(|| self.composite.client_window_size(window))
    }

    fn widget_frame(&self, id: WidgetId) -> Option<crate::protocol::Rect> {
        self.tree.frames.get(&id).copied()
    }

    fn platform(&self) -> crate::theme::Platform {
        self.tree.metrics.platform()
    }

    fn metrics(&self) -> Rc<dyn crate::metrics::PlatformMetrics> {
        self.tree.metrics.clone()
    }

    fn text_width(&self, text: &str, style: &crate::protocol::TextStyle) -> f32 {
        self.tree.measurer.measure(text, style, None).width
    }
}

/// Drop what was parked while the core was borrowed (see
/// [`PresentationState::park`]), now that it is not: app closures'
/// captures may touch the UI when dropped. Call after every borrow that
/// may have parked something.
pub(super) fn release_parked(core: &Rc<RefCell<CoreInner>>) {
    loop {
        let bin = match core.try_borrow_mut() {
            Ok(mut inner) => inner.presentation.take_parked(),
            Err(_) => return,
        };
        if bin.is_empty() {
            break;
        }
        drop(bin);
    }
    // Scopes of removed composites, and op-theme changes made while the
    // core was borrowed.
    super::tree::composite::host::settle(core);
}

/// A handle that runs a closure against this core while it is alive and
/// not borrowed, for presentation effects that emit mutations later.
pub(super) fn host_handle(core: &Rc<RefCell<CoreInner>>) -> HostHandle {
    let weak = Rc::downgrade(core);
    Rc::new(move |f: &mut dyn FnMut(&mut dyn PresentationHost)| {
        if let Some(core) = weak.upgrade() {
            let borrowed = core.try_borrow_mut();
            debug_assert!(
                borrowed.is_ok(),
                "presentation effect ran with the core borrowed"
            );
            if let Ok(mut inner) = borrowed {
                f(&mut *inner);
                drop(inner);
                release_parked(&core);
            }
        }
    })
}

/// Run `f` with the core building a window or handling an event on this
/// thread, its current window, and a [`HostHandle`] to it; `None` when
/// there is no such core.
pub(crate) fn with_current_host<R>(
    f: impl FnOnce(&mut dyn PresentationHost, Option<WindowId>, HostHandle) -> R,
) -> Option<R> {
    let window = CURRENT_WINDOW_ID.with(|slot| *slot.borrow());
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone())?.upgrade()?;
    let handle = host_handle(&core);
    let mut inner = core.try_borrow_mut().ok()?;
    let out = f(&mut *inner, window, handle);
    drop(inner);
    release_parked(&core);
    Some(out)
}

/// The core (and window) current while a view builds, kept so work a
/// signal starts later, between events when no core is current, can still
/// reach it: a control's timer, say.
#[derive(Clone)]
pub(crate) struct CoreContext {
    core: Weak<RefCell<CoreInner>>,
    window: Option<WindowId>,
}

/// The core context current on this thread, if any.
pub(crate) fn core_context() -> Option<CoreContext> {
    Some(CoreContext {
        core: CURRENT_CORE.with(|slot| slot.borrow().clone())?,
        window: CURRENT_WINDOW_ID.with(|slot| *slot.borrow()),
    })
}

impl CoreContext {
    /// Run `f` with this context current (restored afterwards, on unwind
    /// too). What `f` sends goes out with the core's next batch.
    pub(crate) fn enter<R>(&self, f: impl FnOnce() -> R) -> R {
        let _core =
            CurrentCoreGuard(CURRENT_CORE.with(|slot| slot.replace(Some(self.core.clone()))));
        let _window = CurrentWindowGuard::enter(self.window);
        f()
    }
}

/// Run `f` once the current core entry point is finishing, after the
/// views it built are mounted (so focus handles are bound) and before its
/// batch is sent: a signal `f` writes is in the same batch. Returns `false`
/// (and drops `f`) outside a window's build or events.
pub(crate) fn after_batch(f: impl FnOnce() + 'static) -> bool {
    let Ok((window, core)) = current_window_in_core() else {
        return false;
    };
    let Ok(mut inner) = core.try_borrow_mut() else {
        return false;
    };
    inner.presentation.defer(window, Box::new(f));
    true
}

pub(crate) fn request_file_dialog(
    kind: FileDialogKind,
    options: FileDialogOptions,
    callback: impl FnOnce(Vec<PathBuf>) + 'static,
) {
    try_request_file_dialog(kind, options, callback)
        .unwrap_or_else(|e| panic!("file dialogs: {e}"));
}

/// [`open_file_dialog`](crate::open_file_dialog), returning an error
/// instead of panicking outside a window's build or events.
pub fn try_open_file_dialog(
    options: FileDialogOptions,
    on_complete: impl FnOnce(Option<PathBuf>) + 'static,
) -> Result<(), ContextError> {
    try_request_file_dialog(FileDialogKind::Open, options, move |paths| {
        on_complete(paths.into_iter().next())
    })
}

/// [`save_file_dialog`](crate::save_file_dialog), returning an error
/// instead of panicking outside a window's build or events.
pub fn try_save_file_dialog(
    options: FileDialogOptions,
    on_complete: impl FnOnce(Option<PathBuf>) + 'static,
) -> Result<(), ContextError> {
    try_request_file_dialog(FileDialogKind::Save, options, move |paths| {
        on_complete(paths.into_iter().next())
    })
}

fn try_request_file_dialog(
    kind: FileDialogKind,
    options: FileDialogOptions,
    callback: impl FnOnce(Vec<PathBuf>) + 'static,
) -> Result<(), ContextError> {
    let (window, core) = current_window_in_core()?;
    let mut inner = core.borrow_mut();
    if !inner.capabilities.file_dialogs {
        // No backend dialog will ever answer: complete as cancelled once
        // the outermost dispatch is finishing.
        inner
            .presentation
            .defer(window, Box::new(move || callback(Vec::new())));
        return Ok(());
    }
    let id = inner.next_file_dialog;
    inner.next_file_dialog += 1;
    inner.file_dialogs.insert(
        id,
        PendingFileDialog {
            window,
            callback: Box::new(callback),
        },
    );
    inner.tree.mutations.push(Mutation::ShowFileDialog {
        id,
        window,
        kind,
        options,
    });
    Ok(())
}

pub(crate) struct TimerRegistration {
    pub id: u64,
    core: Weak<RefCell<CoreInner>>,
    active: Rc<std::cell::Cell<bool>>,
}
impl TimerRegistration {
    /// A registration for no timer, for [`interval`](crate::interval)
    /// called after the app quit.
    pub(crate) fn inert() -> Self {
        TimerRegistration {
            id: 0,
            core: Weak::new(),
            active: Rc::new(std::cell::Cell::new(false)),
        }
    }

    /// Mark the timer as one idle detection ignores, or not.
    pub fn set_background(&self, background: bool) {
        if !self.active.get() {
            return;
        }
        if let Some(core) = self.core.upgrade() {
            if let Some(timer) = core.borrow_mut().timers.get_mut(&self.id) {
                timer.background = background;
            }
        }
    }

    pub fn cancel(&self) {
        if !self.active.replace(false) {
            return;
        }
        if let Some(core) = self.core.upgrade() {
            let mut inner = core.borrow_mut();
            // Already stopped when its window closed.
            if let Some(timer) = inner.timers.remove(&self.id) {
                // Its callback's captures may touch the UI when dropped.
                inner.presentation.park(timer);
                inner
                    .tree
                    .mutations
                    .push(Mutation::StopTimer { id: self.id });
            }
            drop(inner);
            release_parked(&core);
        }
    }
}
/// Why a timer could not be registered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum TimerError {
    /// Called outside a window build and outside event handling, where
    /// there is no core to run the timer.
    NoCore,
    /// The duration was zero.
    ZeroDuration,
    /// The app is quitting or has quit (a timer started from a cleanup
    /// during teardown, say).
    Quitting,
}

impl std::fmt::Display for TimerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            TimerError::NoCore => {
                "interval() must be called while building a view or handling an event"
            }
            TimerError::ZeroDuration => "interval duration must be non-zero",
            TimerError::Quitting => "the app is quitting",
        })
    }
}

impl std::error::Error for TimerError {}

pub(crate) fn register_timer(
    ms: u64,
    f: impl FnMut() + 'static,
) -> Result<TimerRegistration, TimerError> {
    if ms == 0 {
        return Err(TimerError::ZeroDuration);
    }
    let core = CURRENT_CORE
        .with(|slot| slot.borrow().clone())
        .ok_or(TimerError::NoCore)?;
    let strong = core.upgrade().ok_or(TimerError::NoCore)?;
    let id = {
        let mut inner = strong.borrow_mut();
        if !inner.running() {
            return Err(TimerError::Quitting);
        }
        let id = inner.tree.alloc_timer();
        let window = CURRENT_WINDOW_ID.with(|slot| *slot.borrow());
        inner.timers.insert(
            id,
            super::Timer {
                window,
                scoped: crate::reactive::current_scope().is_some(),
                background: false,
                callback: Rc::new(RefCell::new(f)),
            },
        );
        inner.tree.mutations.push(Mutation::StartTimer { id, ms });
        id
    };
    Ok(TimerRegistration {
        id,
        core,
        active: Rc::new(std::cell::Cell::new(true)),
    })
}

/// A [`UiHandle`](super::UiHandle) to the core current on this thread
/// (while a window builds, or an event, timer or posted closure runs).
pub fn ui_handle() -> Option<super::UiHandle> {
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone())?.upgrade()?;
    let shared = core.try_borrow().ok()?.shared.clone();
    Some(super::UiHandle { shared })
}

/// Register a local task with the core current on this thread.
pub(super) fn spawn_task(future: super::handle::LocalTask) -> Option<()> {
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone())?.upgrade()?;
    match super::client::spawn_task(&core, future) {
        Ok(()) => Some(()),
        Err(refused) => {
            // Dropped outside every borrow of the core.
            drop(refused);
            None
        }
    }
}

/// [`use_window_size`](crate::use_window_size), returning
/// [`ContextError::NoWindow`] instead of panicking outside a window build.
pub fn try_use_window_size() -> Result<Signal<Size>, ContextError> {
    current_window_size().ok_or(ContextError::NoWindow)
}

/// [`use_appearance`](crate::use_appearance), returning
/// [`ContextError::NoWindow`] instead of panicking outside a window build.
pub fn try_use_appearance() -> Result<impl Fn() -> Appearance, ContextError> {
    let signal = current_appearance().ok_or(ContextError::NoWindow)?;
    Ok(move || signal.get())
}

/// [`use_appearance_setter`](crate::use_appearance_setter), returning
/// [`ContextError::NoWindow`] instead of panicking outside a window build.
pub fn try_use_appearance_setter() -> Result<impl Fn(WindowAppearance) + Clone, ContextError> {
    current_window_appearance_setter().ok_or(ContextError::NoWindow)
}

/// A popover opened anchored on `widget`: if the widget is hosted in a
/// table's cell, the table keeps its row built while `open` says the
/// popover is (W6-C, `Pin::Popover`). Call with nothing borrowed.
pub(crate) fn hold_anchor(widget: WidgetId, open: Rc<dyn Fn() -> bool>) {
    let Some(core) = CURRENT_CORE
        .with(|slot| slot.borrow().clone())
        .and_then(|w| w.upgrade())
    else {
        return;
    };
    let owners: Vec<_> = {
        let Ok(inner) = core.try_borrow() else {
            return;
        };
        let cells = inner.tree.cells_of_widget(widget);
        let owner = |cell: crate::protocol::CellKey| inner.owners.owner(cell.table);
        cells.into_iter().filter_map(owner).collect()
    };
    for owner in owners {
        owner.anchor_held(widget, open.clone());
    }
}

/// The text measurer of the core current on this thread: the backend's,
/// so a native table's rows are as tall as the lines it draws (W6-C).
pub(crate) fn current_measurer() -> Option<Rc<dyn crate::protocol::TextMeasurer>> {
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone())?.upgrade()?;
    let inner = core.try_borrow().ok()?;
    Some(inner.tree.measurer.clone())
}
