//! Thread-local build/event context: the window and core currently being
//! built or handling an event, plus timer and file-dialog registration.

use super::{CoreInner, PendingFileDialog};
use crate::protocol::{
    Appearance, FileDialogKind, FileDialogOptions, Mutation, Size, WidgetId, WindowAppearance,
    WindowId,
};
use crate::reactive::Signal;
use crate::view::presentation::{HostHandle, PresentationHost, PresentationState};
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

pub(super) struct CurrentCoreGuard(Option<Weak<RefCell<CoreInner>>>);
impl CurrentCoreGuard {
    pub(super) fn enter(core: &Rc<RefCell<CoreInner>>) -> Self {
        Self(CURRENT_CORE.with(|slot| slot.replace(Some(Rc::downgrade(core)))))
    }
}
impl Drop for CurrentCoreGuard {
    fn drop(&mut self) {
        CURRENT_CORE.with(|slot| *slot.borrow_mut() = self.0.take());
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
        CURRENT_WINDOW_ID.with(|slot| *slot.borrow_mut() = self.0.take());
    }
}

pub(crate) fn current_window_size() -> Option<Signal<Size>> {
    CURRENT_WINDOW.with(|w| *w.borrow())
}
pub(crate) fn current_appearance() -> Option<Signal<Appearance>> {
    CURRENT_APPEARANCE.with(|v| *v.borrow())
}

pub(crate) fn current_window_appearance_setter() -> Option<impl Fn(WindowAppearance) + Clone> {
    let window = CURRENT_WINDOW_ID.with(|slot| *slot.borrow())?;
    let core = CURRENT_CORE.with(|slot| slot.borrow().clone())?;
    Some(move |appearance| {
        let strong = core.upgrade().expect("UI core is no longer alive");
        strong
            .borrow_mut()
            .mutations
            .push(Mutation::SetWindowAppearance { window, appearance });
    })
}

pub(crate) fn set_current_window_appearance(appearance: WindowAppearance) {
    let window = CURRENT_WINDOW_ID.with(|slot| {
        slot.borrow().expect(
            "set_window_appearance() must be called while building a window or handling one of its events",
        )
    });
    CURRENT_CORE.with(|slot| {
        let core = slot.borrow().clone().expect(
            "set_window_appearance() must be called while building a window or handling one of its events",
        );
        let strong = core.upgrade().expect("UI core is no longer alive");
        strong
            .borrow_mut()
            .mutations
            .push(Mutation::SetWindowAppearance { window, appearance });
    });
}

/// The presentation layer's view of the core (see `view::presentation`).
impl PresentationHost for CoreInner {
    fn presentation(&mut self) -> &mut PresentationState {
        &mut self.presentation
    }
    fn emit(&mut self, mutation: Mutation) {
        self.mutations.push(mutation);
    }
    fn widget_window(&self, id: WidgetId) -> Option<WindowId> {
        self.widget_lookup
            .get(&id)
            .map(|key| self.nodes[*key].window)
    }
    fn window_is_open(&self, window: WindowId) -> bool {
        self.windows.iter().any(|w| w.id == window && w.open)
    }
    fn capabilities(&self) -> crate::protocol::Capabilities {
        self.capabilities
    }
}

/// Drop the app closures discarded while the core was borrowed, now that it
/// is not: their captures' `Drop` may write signals that patch the UI.
pub(super) fn drop_discarded(core: &Rc<RefCell<CoreInner>>) {
    loop {
        let bin = match core.try_borrow_mut() {
            Ok(mut inner) => inner.presentation.take_discarded(),
            Err(_) => return,
        };
        if bin.is_empty() {
            return;
        }
        drop(bin);
    }
}

/// Relayout the current core now, if anything changed, so the frames that
/// follow from changes made so far are emitted at this point of the batch
/// (`with_animation` puts them inside its transaction).
pub(crate) fn relayout_current() {
    let Some(core) = CURRENT_CORE
        .with(|slot| slot.borrow().clone())
        .and_then(|w| w.upgrade())
    else {
        return;
    };
    if core.try_borrow_mut().is_ok() {
        super::layout_pass::relayout_if_dirty(&core);
    }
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
                drop_discarded(&core);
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
    drop_discarded(&core);
    Some(out)
}

pub(crate) fn request_file_dialog(
    kind: FileDialogKind,
    options: FileDialogOptions,
    callback: impl FnOnce(Vec<PathBuf>) + 'static,
) {
    let window = CURRENT_WINDOW_ID.with(|slot| {
        slot.borrow().expect(
            "file dialogs must be requested while building a window or handling one of its events",
        )
    });
    CURRENT_CORE.with(|slot| {
        let core = slot.borrow().clone().expect(
            "file dialogs must be requested while building a window or handling one of its events",
        );
        let strong = core.upgrade().expect("UI core is no longer alive");
        let mut inner = strong.borrow_mut();
        if !inner.capabilities.file_dialogs {
            // No backend dialog will ever answer: complete as cancelled
            // once the current event has been handled.
            inner
                .presentation
                .defer(window, Box::new(move || callback(Vec::new())));
            return;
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
        inner.mutations.push(Mutation::ShowFileDialog {
            id,
            window,
            kind,
            options,
        });
    });
}

pub(crate) struct TimerRegistration {
    pub id: u64,
    core: Weak<RefCell<CoreInner>>,
    active: Rc<std::cell::Cell<bool>>,
}
impl TimerRegistration {
    pub fn cancel(&self) {
        if !self.active.replace(false) {
            return;
        }
        if let Some(core) = self.core.upgrade() {
            let mut inner = core.borrow_mut();
            inner.timers.remove(&self.id);
            inner.mutations.push(Mutation::StopTimer { id: self.id });
        }
    }
}
pub(crate) fn register_timer(ms: u64, f: impl FnMut() + 'static) -> TimerRegistration {
    assert!(ms > 0, "interval duration must be non-zero");
    CURRENT_CORE.with(|slot| {
        let core = slot
            .borrow()
            .clone()
            .expect("interval() must be called while building a view");
        let strong = core.upgrade().expect("UI core is no longer alive");
        let id = {
            let mut inner = strong.borrow_mut();
            let id = inner.next_timer;
            inner.next_timer += 1;
            inner.timers.insert(id, Rc::new(RefCell::new(f)));
            inner.mutations.push(Mutation::StartTimer { id, ms });
            id
        };
        TimerRegistration {
            id,
            core,
            active: Rc::new(std::cell::Cell::new(true)),
        }
    })
}
