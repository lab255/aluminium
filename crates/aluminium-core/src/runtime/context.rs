//! Thread-local build/event context: the window and core currently being
//! built or handling an event, plus timer and file-dialog registration.

use super::{CoreInner, PendingFileDialog};
use crate::protocol::{
    Appearance, FileDialogKind, FileDialogOptions, Mutation, Size, WindowAppearance, WindowId,
};
use crate::reactive::Signal;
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
/// leave a stale window or core current on this thread.
pub(super) struct BuildContextGuard {
    size: Option<Signal<Size>>,
    appearance: Option<Signal<Appearance>>,
    core: Option<Weak<RefCell<CoreInner>>>,
    _window: CurrentWindowGuard,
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

pub(crate) fn request_file_dialog(
    kind: FileDialogKind,
    options: FileDialogOptions,
    callback: impl FnOnce(Option<PathBuf>) + 'static,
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
