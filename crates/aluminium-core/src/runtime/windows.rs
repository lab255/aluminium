//! Window lifecycle: opening windows at any time, closing them from code,
//! vetoing a user's close request, and the quit-on-last-close policy.

use super::context::{BuildContextGuard, CurrentWindowGuard, CURRENT_CORE, CURRENT_WINDOW_ID};
use super::mount::{mount_view_at, unmount_children};
use super::tree::WindowOptions;
use super::{CoreInner, UiCore, WindowState};
use crate::app::Window;
use crate::protocol::{Appearance, Mutation, Size, WindowId};
use crate::reactive::{batch, create_scope, dispose_scope, on_cleanup, run_in_scope};
use crate::style::Style;
use crate::view::ElementKind;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// The answer to a user's request to close a window (see
/// [`on_close_requested`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum CloseDecision {
    /// Close the window.
    #[default]
    Close,
    /// Keep the window open (for example, to ask about unsaved changes).
    Cancel,
}

/// A window opened with [`open_window`], or the window being built (see
/// [`WindowHandle::current`]). Cheap to clone; it does not keep the window
/// open.
#[derive(Clone)]
pub struct WindowHandle {
    id: WindowId,
    core: Weak<RefCell<CoreInner>>,
}

impl std::fmt::Debug for WindowHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("WindowHandle").field(&self.id).finish()
    }
}

impl WindowHandle {
    /// The window being built, or whose event is being handled; `None`
    /// outside both.
    pub fn current() -> Option<WindowHandle> {
        let id = CURRENT_WINDOW_ID.with(|slot| *slot.borrow())?;
        let core = CURRENT_CORE.with(|slot| slot.borrow().clone())?;
        Some(WindowHandle { id, core })
    }

    /// The window's protocol id.
    pub fn id(&self) -> WindowId {
        self.id
    }

    /// Whether the window is still open (a close requested with
    /// [`WindowHandle::close`] takes effect when the current batch ends).
    ///
    /// Every window reports closed once the app is quitting or has quit.
    pub fn is_open(&self) -> bool {
        self.core.upgrade().is_some_and(|core| {
            let inner = core.borrow();
            inner.running()
                && inner.windows.iter().any(|w| w.id == self.id && w.open)
                && !inner.pending_closes.contains(&self.id)
        })
    }

    /// Close the window, without consulting its close handler. The window,
    /// its widgets and its reactive state are torn down when the current
    /// event (or flush) finishes, so a handler can close its own window and
    /// keep running. Closing an already closed window does nothing.
    pub fn close(&self) {
        let Some(core) = self.core.upgrade() else {
            return;
        };
        let mut inner = core.borrow_mut();
        if inner.windows.iter().any(|w| w.id == self.id) && !inner.pending_closes.contains(&self.id)
        {
            inner.pending_closes.push(self.id);
        }
    }

    /// Bring the window to the front, make it the key (focused) window and
    /// activate the app, for a window the user asked for: a status-item
    /// menu's "Show Window", say. A minimised window is restored first.
    /// Activation takes the foreground from the active app, also for an
    /// [`ActivationPolicy::Accessory`](crate::protocol::ActivationPolicy::Accessory)
    /// app, within what the platform allows (Windows refuses the
    /// foreground to an app the user is not interacting with, and flashes
    /// its taskbar button instead); an
    /// [`ActivationPolicy::Prohibited`](crate::protocol::ActivationPolicy::Prohibited)
    /// app is never activated.
    ///
    /// Applied when the current event (or flush) finishes, after the
    /// windows it opened are shown, so `open_window(w).focus()` works. Does
    /// nothing once the window has closed. Needs
    /// [`Capabilities::window_focus`](crate::Capabilities::window_focus);
    /// without it the core warns once and does nothing.
    pub fn focus(&self) {
        let Some(core) = self.core.upgrade() else {
            return;
        };
        let mut inner = core.borrow_mut();
        let open = inner.running()
            && inner.windows.iter().any(|w| w.id == self.id && w.open)
            && !inner.pending_closes.contains(&self.id);
        if !open {
            return;
        }
        let supported = inner.capabilities.window_focus;
        if crate::view::chrome::require(&mut *inner, supported, "window_focus", "focusing a window")
        {
            inner
                .tree
                .mutations
                .push(Mutation::FocusWindow { window: self.id });
        }
    }

    /// Change the window's title (from an event handler, effect or timer).
    /// Does nothing once the window has closed. While a page shown in the
    /// window titles it (where the idiom puts a page's title in the title
    /// bar), the page's title stays; this one returns when no page claims
    /// the title.
    pub fn set_title(&self, title: impl Into<String>) {
        let Some(core) = self.core.upgrade() else {
            return;
        };
        let mut inner = core.borrow_mut();
        let title = title.into();
        let Some(w) = inner.windows.iter_mut().find(|w| w.id == self.id && w.open) else {
            return;
        };
        w.title = title.clone();
        if w.title_claims.is_empty() {
            w.shown_title = title.clone();
            inner.tree.mutations.push(Mutation::SetWindowTitle {
                window: self.id,
                title,
            });
        }
    }

    /// Title the window `title` for `claimant`, ahead of its own title and
    /// of earlier claims, until [`WindowHandle::release_title`]. Claiming
    /// again moves the claim last.
    pub(crate) fn claim_title(&self, claimant: u64, title: String) {
        self.edit_title_claims(|claims| {
            claims.retain(|(c, _)| *c != claimant);
            claims.push((claimant, title));
        });
    }

    /// Drop `claimant`'s claim: the window takes the claim before it, or
    /// its own title.
    pub(crate) fn release_title(&self, claimant: u64) {
        self.edit_title_claims(|claims| claims.retain(|(c, _)| *c != claimant));
    }

    fn edit_title_claims(&self, edit: impl FnOnce(&mut Vec<(u64, String)>)) {
        let Some(core) = self.core.upgrade() else {
            return;
        };
        let Ok(mut inner) = core.try_borrow_mut() else {
            return;
        };
        let Some(w) = inner.windows.iter_mut().find(|w| w.id == self.id && w.open) else {
            return;
        };
        edit(&mut w.title_claims);
        let title = w
            .title_claims
            .last()
            .map_or_else(|| w.title.clone(), |(_, t)| t.clone());
        if title != w.shown_title {
            w.shown_title = title.clone();
            inner.tree.mutations.push(Mutation::SetWindowTitle {
                window: self.id,
                title,
            });
        }
    }
}

/// Why a window could not be opened.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum OpenWindowError {
    /// Called outside a window build and outside event handling, where
    /// there is no core to open the window in. Use [`UiCore::open_window`].
    NoCore,
    /// The app is quitting or has quit.
    Quitting,
}

impl std::fmt::Display for OpenWindowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            OpenWindowError::NoCore => {
                "open_window() must be called while building a window or handling an event"
            }
            OpenWindowError::Quitting => "the app is quitting",
        })
    }
}

impl std::error::Error for OpenWindowError {}

/// Open a window now, from an event handler, effect, timer or window
/// builder. Its `CreateWindow`, widgets and first layout are part of the
/// current batch.
///
/// Once the app is quitting or has quit (from a cleanup during teardown,
/// say) this does nothing and returns a handle that is never open.
///
/// # Panics
///
/// Outside a window build and outside event handling (see
/// [`try_open_window`]).
pub fn open_window(window: Window) -> WindowHandle {
    match try_open_window(window) {
        Ok(handle) => handle,
        Err(OpenWindowError::Quitting) => WindowHandle {
            id: WindowId(0),
            core: Weak::new(),
        },
        Err(e) => panic!("{e}"),
    }
}

/// [`open_window`], returning an error instead of panicking.
pub fn try_open_window(window: Window) -> Result<WindowHandle, OpenWindowError> {
    let core = CURRENT_CORE
        .with(|slot| slot.borrow().clone())
        .and_then(|core| core.upgrade())
        .ok_or(OpenWindowError::NoCore)?;
    UiCore::open_in(&core, &window)
}

/// Decide what happens when the user asks to close the window being built
/// (its close button, Cmd-W, Alt-F4). `decide` runs as an event handler,
/// with the window current; returning [`CloseDecision::Cancel`] keeps the
/// window open. A later call replaces the handler, and the handler is
/// removed when the scope that installed it is disposed (a `Dyn` rebuild,
/// for example). Closing from code ([`WindowHandle::close`]) does not
/// consult it.
///
/// Does nothing outside a window build or event handling.
pub fn on_close_requested(decide: impl Fn() -> CloseDecision + 'static) {
    let Some(handle) = WindowHandle::current() else {
        return;
    };
    let Some(core) = handle.core.upgrade() else {
        return;
    };
    let registration = {
        let mut inner = core.borrow_mut();
        let registration = inner.next_close_handler;
        inner.next_close_handler += 1;
        let Some(w) = inner.windows.iter_mut().find(|w| w.id == handle.id) else {
            return;
        };
        w.close_handler = Some((registration, Rc::new(decide)));
        registration
    };
    let weak = handle.core.clone();
    on_cleanup(move || {
        let Some(core) = weak.upgrade() else { return };
        let Ok(mut inner) = core.try_borrow_mut() else {
            return;
        };
        if let Some(w) = inner.windows.iter_mut().find(|w| w.id == handle.id) {
            if w.close_handler
                .as_ref()
                .is_some_and(|(r, _)| *r == registration)
            {
                w.close_handler = None;
            }
        }
    });
}

/// Choose whether the app quits when its last open window closes (the
/// default) from inside a window build or event handler. With `false`, the
/// app keeps running with no windows until it calls [`quit`] or opens
/// another window. See also [`UiCore::set_quit_on_last_window_closed`].
pub fn quit_on_last_window_closed(quit: bool) {
    if let Some(core) = CURRENT_CORE
        .with(|slot| slot.borrow().clone())
        .and_then(|c| c.upgrade())
    {
        core.borrow_mut().quit_on_last_window_closed = quit;
    }
}

/// Quit the app when the current event (or flush) finishes: the batch ends
/// with `Quit`. Does nothing outside a window build or event handling.
pub fn quit() {
    if let Some(core) = CURRENT_CORE
        .with(|slot| slot.borrow().clone())
        .and_then(|c| c.upgrade())
    {
        core.borrow_mut().request_quit();
    }
}

/// Ask the app to quit the way the platform's Quit does: when the current
/// event (or flush) finishes, every open window is asked to close, in
/// order, running its `on_close_requested` handler; if none refuses, the
/// batch ends with `Quit` whatever
/// [`quit_on_last_window_closed`] says. Unlike [`quit`], a window can veto
/// it (to ask about unsaved changes). Does nothing outside a window build
/// or event handling; from another thread use
/// [`UiHandle::request_quit`](crate::UiHandle::request_quit).
pub fn request_quit() {
    if let Some(core) = CURRENT_CORE
        .with(|slot| slot.borrow().clone())
        .and_then(|c| c.upgrade())
    {
        core.borrow_mut().quit_request_pending = true;
    }
}

impl UiCore {
    /// Open a window from outside the core's callbacks (a backend, a test,
    /// or a [`UiHandle::run_on_ui`](crate::runtime::UiHandle::run_on_ui)
    /// closure holding the core). The mutations are returned by the next
    /// [`UiCore::flush`].
    pub fn open_window(&self, window: Window) -> Result<WindowHandle, OpenWindowError> {
        Self::open_in(&self.inner, &window)
    }

    /// Close `window` for a backend or a test driver that is going away,
    /// and return the batch: its cleanups run, its widgets and then the
    /// window go. Nobody is asked: neither its `on_close_requested` nor
    /// [`WindowControls::closable`](crate::protocol::WindowControls::closable)
    /// keeps it. Returns nothing for a window that is not open. For a
    /// user's close, send [`Event::WindowCloseRequested`](crate::Event::WindowCloseRequested).
    pub fn take_down_window(&self, window: WindowId) -> Vec<Mutation> {
        self.contain(|| {
            if !self.inner.borrow().running() {
                return self.quit_batch();
            }
            let _dispatch = self.inner.borrow_mut().presentation.enter_dispatch();
            let _current = CurrentWindowGuard::enter(Some(window));
            if !self.close_window(window) {
                // An ops client's window is the tree's alone.
                let mut inner = self.inner.borrow_mut();
                let removed = inner.tree.close_window(window);
                inner.forget(removed);
            }
            self.finish()
        })
    }

    /// Choose whether the app quits when its last open window closes. The
    /// default is `true`.
    pub fn set_quit_on_last_window_closed(&self, quit: bool) {
        self.inner.borrow_mut().quit_on_last_window_closed = quit;
    }

    fn open_in(
        core: &Rc<RefCell<CoreInner>>,
        window: &Window,
    ) -> Result<WindowHandle, OpenWindowError> {
        if !core.borrow().running() {
            return Err(OpenWindowError::Quitting);
        }
        let id = build_window_in(core, window, true);
        Ok(WindowHandle {
            id,
            core: Rc::downgrade(core),
        })
    }

    /// Create a window and build its UI (at `init`, and for every window
    /// opened later).
    pub(super) fn build_window(&self, spec: &Window) -> WindowId {
        build_window_in(&self.inner, spec, false)
    }

    /// Close the windows [`WindowHandle::close`] asked to close.
    pub(super) fn close_pending_windows(&self) {
        loop {
            let next = {
                let mut inner = self.inner.borrow_mut();
                if inner.pending_closes.is_empty() {
                    break;
                }
                inner.pending_closes.remove(0)
            };
            let _current = CurrentWindowGuard::enter(Some(next));
            self.close_window(next);
        }
    }

    /// A user's request to close `window`: ask its close handler, then close
    /// it unless the handler cancels. Returns whether the window closed.
    pub(super) fn request_close(&self, window: WindowId) -> bool {
        let handler = {
            let inner = self.inner.borrow();
            let Some(w) = inner.windows.iter().find(|w| w.id == window) else {
                return false;
            };
            w.close_handler.as_ref().map(|(_, h)| h.clone())
        };
        if let Some(handler) = handler {
            if batch(|| handler()) == CloseDecision::Cancel {
                return false;
            }
        }
        self.close_window(window)
    }

    /// Close an open window: tear down its widgets and reactive state, stop
    /// the timers registered while building or handling it, emit
    /// `CloseWindow`, and start quitting when it was the last open window
    /// and the policy says so. Returns `false` (and does nothing) when the
    /// window is unknown or already closed.
    pub(super) fn close_window(&self, window: WindowId) -> bool {
        let (scope, root) = {
            let mut inner = self.inner.borrow_mut();
            let Some(w) = inner.windows.iter_mut().find(|w| w.id == window && w.open) else {
                return false;
            };
            w.open = false;
            (w.scope, w.root)
        };
        // Tear down the window's reactive state and widgets. Cleanups run
        // here (cancelling intervals, for example), with the window still
        // listed so window-scoped setters keep working.
        unmount_children(&self.inner, root);
        dispose_scope(scope);
        let mut inner = self.inner.borrow_mut();
        // Unowned timers registered in this window (an interval started
        // in a handler, say) stop with it. A timer some scope owns stops
        // with that scope, which can outlive the window: `alu` starts its
        // app-wide JS timers under its own root while the first window
        // builds.
        let mut orphans: Vec<u64> = inner
            .timers
            .iter()
            .filter(|(_, t)| t.window == Some(window) && !t.scoped)
            .map(|(id, _)| *id)
            .collect();
        orphans.sort_unstable();
        for id in orphans {
            inner.timers.remove(&id);
            inner.tree.mutations.push(Mutation::StopTimer { id });
        }
        // The survivors (owned by a scope outside the window) tick on with
        // no window: window-scoped calls from them now report `NoWindow`
        // instead of reaching a closed window.
        for timer in inner.timers.values_mut() {
            if timer.window == Some(window) {
                timer.window = None;
            }
        }
        // Callbacks and the window's alerts and context menu are dropped
        // once the core is released (their captures' `Drop` may touch the
        // UI); see `view::presentation`.
        let dialogs: Vec<_> = inner
            .file_dialogs
            .extract_if(|_, dialog| dialog.window == window)
            .collect();
        inner.presentation.park(dialogs);
        let stale = crate::view::presentation::window_closed(&mut *inner, window);
        // A status item's popover closing is not the app's last window
        // closing.
        let transient = inner
            .tree
            .windows
            .iter()
            .any(|w| w.id == window && w.transient);
        let removed = inner.tree.close_window(window);
        inner.forget(removed);
        let _ = root;
        inner.windows.retain(|w| w.id != window);
        inner.pending_closes.retain(|w| *w != window);
        if !transient && inner.tree.no_lasting_windows() && inner.quit_on_last_window_closed {
            inner.request_quit();
        }
        drop(inner);
        super::context::release_parked(&self.inner);
        for scope in stale {
            dispose_scope(scope);
        }
        super::context::release_parked(&self.inner);
        true
    }

    /// The `ALUMINIUM_SMOKE_MS` tick: stop the smoke timer and close every
    /// open window, exactly as if the user had closed each one and every
    /// close handler agreed, which ends in a clean `Quit`.
    pub(super) fn smoke_close_all_windows(&self, timer: u64) {
        let open: Vec<WindowId> = {
            let mut inner = self.inner.borrow_mut();
            inner.smoke_timer = None;
            if let Some(armed) = inner.smoke_armed_at.take() {
                eprintln!("{}={}", super::SMOKE_ELAPSED, armed.elapsed().as_millis());
            }
            inner.tree.mutations.push(Mutation::StopTimer { id: timer });
            inner.quit_on_last_window_closed = true;
            inner.windows.iter().map(|w| w.id).collect()
        };
        for window in open {
            // Tick carries no window, so cleanups that call window-scoped
            // setters (set_window_appearance, ...) need the window entered.
            let _current = CurrentWindowGuard::enter(Some(window));
            self.close_window(window);
        }
        // Windows an ops client opened (a JavaScript app's) are not in
        // `inner.windows`: close them as the client's `CloseWindow` would.
        // The client hears nothing more of them, since the app now quits.
        let mut inner = self.inner.borrow_mut();
        let client: Vec<WindowId> = inner.tree.windows.iter().map(|w| w.id).collect();
        for window in client {
            let removed = inner.tree.close_window(window);
            inner.forget(removed);
        }
        if inner.tree.no_lasting_windows() && inner.quit_on_last_window_closed {
            inner.request_quit();
        }
    }
}

/// A signal holding [`Theme::system`](crate::theme::Theme::system) for
/// the backend's metrics. Out of line, and no `Theme` held by the caller: a
/// `Theme` is about 30 KB, and kept in [`build_window_in`]'s frame it cost
/// every window's whole mount ~100 KB of stack in a debug build (wave 6 S1).
#[inline(never)]
fn system_theme_signal(
    rc: &Rc<RefCell<CoreInner>>,
) -> crate::reactive::Signal<crate::theme::Theme> {
    let theme = super::system_theme(&*rc.borrow().tree.metrics);
    crate::reactive::signal(theme)
}

/// Create the window `spec` in `core` and build its UI. With `root_scope`,
/// the window's reactive scope has no parent: a window opened from a `Dyn`
/// or an effect must outlive the scope that opened it. Windows built at
/// `init` keep the caller's scope as their parent, so an embedder that
/// builds a core inside a scope of its own frees everything by disposing
/// it.
fn build_window_in(rc: &Rc<RefCell<CoreInner>>, spec: &Window, root_scope: bool) -> WindowId {
    let (window, root_key) = {
        let mut inner = rc.borrow_mut();
        let mut window = WindowId(inner.next_window);
        // Skip ids an ops client has used.
        while inner.tree.used_windows.contains(&window) {
            window = WindowId(window.0 + 1);
        }
        inner.next_window = window.0 + 1;
        let root = inner.alloc_node();
        let tree = &mut inner.tree;
        let key = tree
            .create(
                root,
                ElementKind::Column,
                &Style::default(),
                Vec::new(),
                false,
                0,
            )
            .expect("fresh builder node id");
        tree.open_window(window, &WindowOptions::from(spec), key, false);
        let styled = spec.style != crate::protocol::WindowStyle::Plain || !spec.subtitle.is_empty();
        let supported = inner.capabilities.window_styles;
        if styled {
            crate::view::chrome::require(
                &mut *inner,
                supported,
                "window_styles",
                "a window style or subtitle",
            );
        }
        (window, root)
    };
    // The window scope owns everything created while building this window's
    // UI, including the size signal. Register the window state BEFORE
    // mounting: `Dyn` effects run during the mount and may look the window
    // up (e.g. `use_breakpoint`).
    // An app without a theme of its own reads `Theme::system` for the
    // backend's metrics; the window holds it in a signal so that new
    // metrics (`UiCore::set_metrics`) re-theme what reads it.
    let themed = rc
        .borrow()
        .app
        .upgrade()
        .is_some_and(|app| app.theme.is_some());
    let make = || {
        create_scope(|| {
            (
                crate::reactive::signal(Size::new(spec.width, spec.height)),
                crate::reactive::signal(Appearance::Light),
                (!themed).then(|| system_theme_signal(rc)),
            )
        })
    };
    let (scope, (size_signal, appearance_signal, system_theme)) = if root_scope {
        crate::reactive::without_scope(make)
    } else {
        make()
    };
    {
        let mut inner = rc.borrow_mut();
        inner.windows.push(WindowState {
            id: window,
            root: root_key,
            size_signal,
            appearance_signal,
            scope,
            open: true,
            close_handler: None,
            system_theme,
            title: spec.title.clone(),
            title_claims: Vec::new(),
            shown_title: spec.title.clone(),
        });
    }
    let builder = spec.builder.clone();
    run_in_scope(scope, || {
        let _context =
            BuildContextGuard::enter(rc, window, Some(size_signal), Some(appearance_signal));
        let app = rc.borrow().app.upgrade();
        if let Some(app) = &app {
            crate::theme::provide_app_theme(app);
            crate::components::shell::provide_window_shell(app);
        }
        if let Some(theme) = system_theme {
            super::provide_system_theme(theme);
        }
        // WS-9 Phase D (by exception): a theme that paints its own window
        // does, unless the app chose the window's background itself.
        if spec.background == crate::protocol::WindowBackground::Default {
            follow_theme_window_background(rc, window);
        }
        // WS-1 Phase D: the overlay layer exists before the builder runs, so
        // the builder can show overlays; it goes when the window does.
        super::overlay::create_layer(rc, window, root_key);
        {
            let handle = super::context::host_handle(rc);
            crate::reactive::on_cleanup(move || {
                handle(&mut |host| super::overlay::forget_window(host.presentation(), window));
            });
        }
        // The app's root view fills the window (DESIGN_SYSTEM.md §6.3).
        let mut view = crate::layout::fill_window(builder());
        // WS-10B2: a shell app on a backend without a menu bar gets its
        // commands and shortcuts some other way.
        let (toolbar, keys) = match &app {
            Some(app) => {
                let menu_bar = rc.borrow().capabilities.menu_bar;
                crate::components::shell::menu_less_window(app, menu_bar, spec.toolbar.clone())
            }
            None => (spec.toolbar.clone(), None),
        };
        if let Some(keys) = keys {
            view = crate::layout::fill_window(
                crate::view::Column::new().child(view).child(keys).into(),
            );
        }
        if let Some(toolbar) = toolbar {
            // WS-1 Phase D: a native toolbar, or one composed from widgets
            // above the content when the backend has none.
            if rc.borrow().capabilities.toolbars {
                crate::view::chrome::install_toolbar(
                    super::context::host_handle(rc),
                    window,
                    toolbar,
                );
            } else {
                view = crate::view::chrome::with_fallback_toolbar(toolbar, view);
                let mut inner = rc.borrow_mut();
                crate::view::chrome::require(&mut *inner, false, "toolbars", "a window toolbar");
            }
        }
        // The content goes before the overlay layer (created above), so its
        // widgets are below the overlays in native order.
        mount_view_at(rc, view, root_key, Some(0));
    });
    window
}

/// Keep `window`'s background the theme's
/// [`window_background`](crate::theme::Theme::window_background), resolved
/// in the window's appearance (WS-9 Phase D): `SetWindowBackground` with
/// the colour when the theme has one, and with `Default` again when it
/// changes to one that leaves the window to the platform. Nothing is sent
/// while the background is what `CreateWindow` gave it, nor to a backend
/// without `window_background_updates`.
fn follow_theme_window_background(rc: &Rc<RefCell<CoreInner>>, window: WindowId) {
    use crate::protocol::WindowBackground;
    let theme = crate::theme::use_theme();
    let core = Rc::downgrade(rc);
    let mut sent = WindowBackground::Default;
    crate::reactive::effect(move || {
        let wanted = match theme.with(|t| t.window_background) {
            Some(color) => WindowBackground::Solid(theme.resolve(color)),
            None => WindowBackground::Default,
        };
        let Some(core) = core.upgrade() else { return };
        let borrowed = core.try_borrow_mut();
        debug_assert!(
            borrowed.is_ok(),
            "window background effect ran with the core borrowed"
        );
        let Ok(mut inner) = borrowed else { return };
        let open = inner.windows.iter().any(|w| w.id == window && w.open);
        if wanted == sent || !open || !inner.capabilities.window_background_updates {
            return;
        }
        let background = wanted;
        inner
            .tree
            .mutations
            .push(Mutation::SetWindowBackground { window, background });
        sent = wanted;
    });
}
