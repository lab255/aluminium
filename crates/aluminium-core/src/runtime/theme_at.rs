//! [`UiCore::theme_at`]: the theme of a place in the app, for a backend
//! that draws something in it itself (wave 6, W6-M1).

use super::context::CurrentCoreGuard;
use super::tree::composite::host::{op_theme_of_node, op_theme_of_window};
use super::{system_theme, CoreInner, UiCore};
use crate::protocol::{Appearance, WidgetId, WindowId};
use crate::reactive::{
    create_scope, dispose_scope, run_in_scope, scope_is_alive, untrack, without_scope, Scope,
    Signal,
};
use crate::theme::{nearest_theme_now, signal_theme_now, Theme, ThemePlace, ThemeSnapshot};
use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

/// Where a theme is read from: found with the core borrowed, read with it
/// released, since a computed theme runs app code.
enum Source {
    Op(Signal<Theme>),
    Scope(Scope),
    /// The app's own theme, or `Theme::system` without one.
    App,
}

impl UiCore {
    /// The theme in effect at `place` now, resolved for that window's
    /// appearance and the platform's contrast setting. For a backend that
    /// draws a surface itself, such as a drawn menu
    /// ([`MenuPresentation::Drawn`](crate::protocol::MenuPresentation::Drawn));
    /// `docs/BACKEND_CONTRACT.md` says which place each menu asks for.
    ///
    /// Reads only: nothing subscribes to the theme and nothing it creates
    /// outlives the call, so ask again after an event, or after a batch
    /// that may have changed the theme, and compare. It may be called while
    /// an event is being dispatched. `None` for a widget or window that is
    /// gone, once the core is quitting, while the core is borrowed, or if
    /// the app's own code computing the theme panics (the message is kept
    /// for [`UiCore::take_panic`]).
    pub fn theme_at(&self, place: ThemePlace) -> Option<ThemeSnapshot> {
        let (source, appearance, environment, body) = {
            let inner = self.inner.try_borrow().ok()?;
            if !inner.running() {
                return None;
            }
            let (source, window) = find(&inner, place)?;
            let appearance = window.and_then(|w| appearance_of(&inner, w));
            let environment = inner.presentation.environment_signal();
            (
                source,
                appearance,
                environment,
                inner.tree.metrics.body_font(),
            )
        };
        let read = || {
            let _core = CurrentCoreGuard::enter(&self.inner);
            untrack(|| {
                let theme = read(&self.inner, &source);
                let appearance = appearance.and_then(|a| a.try_get()).unwrap_or_default();
                let contrast = environment
                    .and_then(|e| e.try_get())
                    .is_some_and(|e| e.increase_contrast);
                ThemeSnapshot::new(theme, appearance, contrast, body)
            })
        };
        match catch_unwind(AssertUnwindSafe(read)) {
            Ok(snapshot) => Some(snapshot),
            Err(payload) => {
                if let Ok(mut inner) = self.inner.try_borrow_mut() {
                    inner.panic.get_or_insert(super::panic::message(&*payload));
                }
                None
            }
        }
    }
}

/// The source of `place`'s theme, and its window.
fn find(inner: &CoreInner, place: ThemePlace) -> Option<(Source, Option<WindowId>)> {
    match place {
        ThemePlace::Widget(id) => of_widget(inner, id),
        ThemePlace::Window(id) => Some((of_window(inner, id)?, Some(id))),
        ThemePlace::App => Some((
            op_theme_of_window(inner, None).map_or(Source::App, Source::Op),
            None,
        )),
    }
}

/// The scope of the menu the widget shows, or the one it was given, was
/// mounted in; else an ops client's theme for its node; else its window's.
fn of_widget(inner: &CoreInner, id: WidgetId) -> Option<(Source, Option<WindowId>)> {
    let window = inner.window_of_widget(id)?;
    let given = inner
        .handlers
        .get(&id)
        .and_then(|h| h.context_menu.as_ref());
    let scope = inner
        .presentation
        .shown_menu_theme(id)
        .or_else(|| given?.themed())
        .filter(|scope| scope_is_alive(*scope));
    let source = match scope {
        Some(scope) => Source::Scope(scope),
        None => match inner
            .tree
            .node_of(id)
            .and_then(|n| op_theme_of_node(inner, n))
        {
            Some(theme) => Source::Op(theme),
            None => of_window(inner, window)?,
        },
    };
    Some((source, Some(window)))
}

fn of_window(inner: &CoreInner, id: WindowId) -> Option<Source> {
    if let Some(window) = inner.windows.iter().find(|w| w.id == id && w.open) {
        return Some(Source::Scope(window.scope));
    }
    inner.composite.client_windows.get(&id)?;
    Some(op_theme_of_window(inner, Some(id)).map_or(Source::App, Source::Op))
}

fn appearance_of(inner: &CoreInner, id: WindowId) -> Option<Signal<Appearance>> {
    let built = inner.windows.iter().find(|w| w.id == id && w.open);
    built.map(|w| w.appearance_signal).or_else(|| {
        let (_, appearance) = inner.composite.client_windows.get(&id)?;
        Some(*appearance)
    })
}

/// Read `source`. App code (a computed or mapped theme) runs in a scope of
/// its own, disposed here, so signals and effects it creates go with it.
#[inline(never)]
fn read(rc: &Rc<RefCell<CoreInner>>, source: &Source) -> Box<Theme> {
    if let Source::Op(signal) = source {
        return signal_theme_now(*signal);
    }
    let app = rc.borrow().app.upgrade();
    let make = || create_scope(|| ()).0;
    let scope = Disposed(match source {
        Source::Scope(scope) => run_in_scope(*scope, make),
        _ => without_scope(make),
    });
    run_in_scope(scope.0, || {
        if let Source::App = source {
            match app.filter(|app| app.theme.is_some()) {
                Some(app) => crate::theme::provide_app_theme(&app),
                None => return Box::new(system_theme(&*rc.borrow().tree.metrics)),
            }
        }
        nearest_theme_now()
    })
}

/// Disposes its scope when dropped: on return, and if the app's code
/// panics.
struct Disposed(Scope);

impl Drop for Disposed {
    fn drop(&mut self) {
        dispose_scope(self.0);
    }
}
