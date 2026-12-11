//! App-level presentation state: menus, alerts, the environment and
//! animation. The runtime holds one [`PresentationState`] and reaches the
//! logic here through [`PresentationHost`], so event dispatch only needs a
//! match arm that calls into this module.

use super::menu::{self, MenuBar, MenuOwner, RegisteredItem};
use crate::protocol::{
    AlertOptions, AnimationCurve, Capabilities, Environment, MenuItemId, Mutation, WidgetId,
    WindowId,
};
use crate::reactive::{
    batch, create_scope, dispose_scope, effect, on_cleanup, run_in_scope, scope_is_alive, signal,
    Scope, Signal,
};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// What this module needs from the core. Implemented by the runtime's core
/// state.
pub(crate) trait PresentationHost {
    fn presentation(&mut self) -> &mut PresentationState;
    /// Queue a mutation for the current batch.
    fn emit(&mut self, mutation: Mutation);
    /// The window of a live widget, `None` once it is destroyed.
    fn widget_window(&self, id: WidgetId) -> Option<WindowId>;
    /// Whether the window exists and has not been closed.
    fn window_is_open(&self, window: WindowId) -> bool;
    /// What the backend declared it supports.
    fn capabilities(&self) -> Capabilities;
}

/// Runs a closure against the core, if it is still alive and not borrowed,
/// then drops whatever the closure discarded (see
/// [`PresentationState::discard`]) once the core is released. Captured by
/// effects and cleanups that reach the core later.
pub(crate) type HostHandle = Rc<dyn Fn(&mut dyn FnMut(&mut dyn PresentationHost))>;

/// What an alert reports when it completes: the chosen button's index.
pub(crate) type AlertCallback = Box<dyn FnOnce(Option<usize>)>;

/// A queued alert's callback, keyed by alert id.
struct PendingAlert {
    window: WindowId,
    buttons: usize,
    callback: AlertCallback,
}

/// The context menu currently shown: its items' handlers live until it
/// closes, is replaced, or its widget goes away.
struct ShownContextMenu {
    widget: WidgetId,
    scope: Scope,
}

/// What the app gave a widget for its context menu: the builder, and the
/// scope that was building the widget. The menu's own scope is created
/// inside that one, so it is disposed with the widget.
#[derive(Clone)]
pub(crate) struct ContextMenuSource {
    pub build: Rc<dyn Fn() -> menu::Menu>,
    pub owner: Option<Scope>,
}

#[derive(Default)]
pub(crate) struct PresentationState {
    /// Owns app-lifetime reactive state: the environment signal and the
    /// menu bar's rebuild effect. Disposed at shutdown.
    app_scope: Option<Scope>,
    environment: Option<Signal<Environment>>,
    /// The next menu item id; shared with menu lowering, which runs app
    /// code and so cannot hold the core borrowed.
    next_menu_item: Rc<Cell<u64>>,
    pub(super) menu_items: HashMap<MenuItemId, RegisteredItem>,
    context_menu: Option<ShownContextMenu>,
    next_alert: u64,
    alerts: HashMap<u64, PendingAlert>,
    /// Completions the core owes the app because the backend cannot
    /// answer (an alert or file dialog it does not support). Run once the
    /// current event has been handled, never inside the request.
    deferred: Vec<(WindowId, Box<dyn FnOnce()>)>,
    /// The animations in force, innermost last.
    animations: Vec<Animation>,
    /// App closures removed while the core was borrowed. The runtime drops
    /// them once it releases the core, because their captures' `Drop` may
    /// touch the UI.
    discarded: Vec<Box<dyn Any>>,
}

impl PresentationState {
    pub(super) fn item_ids(&self) -> Rc<Cell<u64>> {
        self.next_menu_item.clone()
    }

    /// Keep `garbage` alive until the core is released.
    pub(crate) fn discard(&mut self, garbage: Box<dyn Any>) {
        self.discarded.push(garbage);
    }

    /// The discarded closures, for the runtime to drop.
    pub(crate) fn take_discarded(&mut self) -> Vec<Box<dyn Any>> {
        std::mem::take(&mut self.discarded)
    }

    /// Owe the app a completion: `f` runs in `window` once the current
    /// event has been handled, unless the window closes first.
    pub(crate) fn defer(&mut self, window: WindowId, f: Box<dyn FnOnce()>) {
        self.deferred.push((window, f));
    }

    /// Forget every registered item owned by `owner` (their handlers are
    /// discarded, not dropped).
    pub(super) fn unregister(&mut self, owner: MenuOwner) {
        let removed: Vec<RegisteredItem> = self
            .menu_items
            .extract_if(|_, item| item.owner == owner)
            .map(|(_, item)| item)
            .collect();
        if !removed.is_empty() {
            self.discard(Box::new(removed));
        }
    }

    /// Close the context menu on the core's side: its items go and its
    /// scope is returned for disposal (outside the core borrow).
    fn drop_context_menu(&mut self) -> Option<Scope> {
        let shown = self.context_menu.take()?;
        self.unregister(MenuOwner::Context(shown.widget));
        Some(shown.scope)
    }
}

/// Create the app-lifetime scope and the environment signal. Called by
/// `UiCore::init` before any window is built, so `use_environment` works
/// while building.
pub(crate) fn init_app(host: &mut dyn PresentationHost) {
    let (scope, env) = create_scope(|| signal(Environment::default()));
    let state = host.presentation();
    state.app_scope = Some(scope);
    state.environment = Some(env);
}

/// Tear down app-level state when the app quits or its core is dropped:
/// the scopes to dispose (after releasing the core) are returned, and
/// every pending callback is discarded unrun.
pub(crate) fn shutdown(host: &mut dyn PresentationHost) -> Vec<Scope> {
    let state = host.presentation();
    let mut scopes: Vec<Scope> = state.app_scope.take().into_iter().collect();
    scopes.extend(state.drop_context_menu());
    state.environment = None;
    state.animations.clear();
    let alerts = std::mem::take(&mut state.alerts);
    let deferred = std::mem::take(&mut state.deferred);
    let items = std::mem::take(&mut state.menu_items);
    state.discard(Box::new((alerts, deferred, items)));
    scopes
}

/// Install the app's menu bar, if it has one: its builder runs in an
/// effect, so a signal it reads rebuilds the whole bar (new item ids, one
/// `SetMenuBar`), while each item's reactive enabled and checked state is
/// its own effect and updates with `SetMenuItemState`. Called by
/// `UiCore::init` after the windows are built.
pub(crate) fn install_menu_bar(handle: HostHandle, builder: Rc<dyn Fn() -> MenuBar>) {
    let mut app_scope = None;
    handle(&mut |host| app_scope = host.presentation().app_scope);
    let Some(app_scope) = app_scope else {
        return;
    };
    run_in_scope(app_scope, || {
        let current: Rc<RefCell<Option<Scope>>> = Rc::new(RefCell::new(None));
        effect(move || {
            if let Some(old) = current.borrow_mut().take() {
                dispose_scope(old);
            }
            let mut ids = None;
            handle(&mut |host| {
                host.presentation().unregister(MenuOwner::Bar);
                ids = Some(host.presentation().item_ids());
            });
            let Some(ids) = ids else {
                return;
            };
            let (scope, (menus, mut items)) = create_scope(|| {
                let bar = builder();
                let mut items = Vec::new();
                let menus = bar
                    .menus
                    .into_iter()
                    .map(|m| menu::lower(m, MenuOwner::Bar, &ids, &handle, &mut items))
                    .collect::<Vec<_>>();
                (menus, items)
            });
            *current.borrow_mut() = Some(scope);
            handle(&mut |host| {
                host.presentation().menu_items.extend(items.drain(..));
                host.emit(Mutation::SetMenuBar {
                    menus: Some(menus.clone()),
                });
            });
        });
    });
}

/// Answer a `MenuAction`: run the handler of a live, enabled item that has
/// one, in a batch. Choosing a context menu item also closes that menu on
/// the core's side (after its handler). An item of a context menu whose
/// widget is gone is stale: the menu is dropped and nothing runs.
pub(crate) fn menu_action(handle: &HostHandle, item: MenuItemId) {
    let mut run = None;
    let mut retire = None;
    handle(&mut |host| {
        let Some((owner, enabled, handler)) = host
            .presentation()
            .menu_items
            .get(&item)
            .map(|entry| (entry.owner, entry.enabled(), entry.handler.clone()))
        else {
            return;
        };
        if let MenuOwner::Context(widget) = owner {
            if host.widget_window(widget).is_none() {
                retire = host.presentation().drop_context_menu();
                return;
            }
            retire = host.presentation().context_menu.as_ref().map(|c| c.scope);
        }
        if enabled {
            run = handler;
        }
    });
    if let Some(handler) = run {
        batch(|| handler());
    }
    if let Some(scope) = retire {
        retire_context_menu(handle, scope);
    }
}

/// Close the context menu whose scope is `scope`, if it is still the one
/// shown, and dispose its scope.
fn retire_context_menu(handle: &HostHandle, scope: Scope) {
    let mut dispose = false;
    handle(&mut |host| {
        let state = host.presentation();
        if state
            .context_menu
            .as_ref()
            .is_some_and(|c| c.scope == scope)
        {
            state.drop_context_menu();
        }
        dispose = true;
    });
    if dispose {
        dispose_scope(scope);
    }
}

/// The window a `MenuAction`'s handler runs in: the reported window when it
/// is open, else, for a context menu item, its widget's window.
pub(crate) fn menu_action_window(
    host: &mut dyn PresentationHost,
    item: MenuItemId,
    reported: Option<WindowId>,
) -> Option<WindowId> {
    if let Some(window) = reported.filter(|w| host.window_is_open(*w)) {
        return Some(window);
    }
    match host.presentation().menu_items.get(&item)?.owner {
        MenuOwner::Context(widget) => host.widget_window(widget),
        MenuOwner::Bar => None,
    }
}

/// Answer a `ContextMenuRequested`: build the widget's menu (app code, in a
/// scope of its own inside the widget's, so it lives while both the menu
/// and the widget do) and show it. An empty menu shows nothing. The
/// previous context menu is closed.
pub(crate) fn context_menu_requested(
    handle: &HostHandle,
    widget: WidgetId,
    source: ContextMenuSource,
    x: f32,
    y: f32,
) {
    let mut ids = None;
    let mut old = None;
    handle(&mut |host| {
        old = host.presentation().drop_context_menu();
        if host.widget_window(widget).is_some() {
            ids = Some(host.presentation().item_ids());
        }
    });
    if let Some(old) = old {
        dispose_scope(old);
    }
    let Some(ids) = ids else {
        return;
    };
    let build = || {
        create_scope(|| {
            let menu = crate::reactive::untrack(|| (source.build)());
            let mut items = Vec::new();
            let native = menu::lower(menu, MenuOwner::Context(widget), &ids, handle, &mut items);
            // When the widget's scope goes (the widget is removed), this
            // scope goes with it: close the menu on the core's side.
            if let Some(scope) = crate::reactive::current_scope() {
                let handle = handle.clone();
                on_cleanup(move || {
                    handle(&mut |host| {
                        let state = host.presentation();
                        if state
                            .context_menu
                            .as_ref()
                            .is_some_and(|c| c.scope == scope)
                        {
                            state.drop_context_menu();
                        }
                    });
                });
            }
            (native, items)
        })
    };
    let (scope, (native, mut items)) = match source.owner.filter(|s| scope_is_alive(*s)) {
        Some(owner) => run_in_scope(owner, build),
        None => build(),
    };
    if native.entries.is_empty() {
        dispose_scope(scope);
        return;
    }
    handle(&mut |host| {
        let state = host.presentation();
        state.menu_items.extend(items.drain(..));
        state.context_menu = Some(ShownContextMenu { widget, scope });
        host.emit(Mutation::ShowContextMenu {
            id: widget,
            menu: native.clone(),
            x,
            y,
        });
    });
}

/// Answer a `ContextMenuClosed`: the menu shown for `widget` closed without
/// a choice. Its handlers go.
pub(crate) fn context_menu_closed(handle: &HostHandle, widget: WidgetId) {
    let mut scope = None;
    handle(&mut |host| {
        let state = host.presentation();
        if state
            .context_menu
            .as_ref()
            .is_some_and(|c| c.widget == widget)
        {
            scope = state.drop_context_menu();
        }
    });
    if let Some(scope) = scope {
        dispose_scope(scope);
    }
}

/// After a window closed (its widgets already unmounted): discard its
/// pending alerts and owed completions, whose callbacks will never run, and
/// close a context menu whose widget went with it. Returns the scopes to
/// dispose once the core is released.
pub(crate) fn window_closed(host: &mut dyn PresentationHost, window: WindowId) -> Vec<Scope> {
    let state = host.presentation();
    let alerts: Vec<PendingAlert> = state
        .alerts
        .extract_if(|_, a| a.window == window)
        .map(|(_, a)| a)
        .collect();
    let deferred: Vec<_> = state
        .deferred
        .extract_if(.., |(w, _)| *w == window)
        .collect();
    state.discard(Box::new((alerts, deferred)));
    let Some(widget) = state.context_menu.as_ref().map(|c| c.widget) else {
        return Vec::new();
    };
    if host.widget_window(widget).is_none() {
        host.presentation()
            .drop_context_menu()
            .into_iter()
            .collect()
    } else {
        Vec::new()
    }
}

/// Queue an alert for `window` and emit its `ShowAlert`. When the backend
/// does not support alerts, nothing is shown and the callback is owed a
/// `None` completion after the current event.
pub(crate) fn request_alert(
    host: &mut dyn PresentationHost,
    window: WindowId,
    options: AlertOptions,
    callback: AlertCallback,
) {
    if !host.capabilities().alerts {
        host.presentation()
            .defer(window, Box::new(move || callback(None)));
        return;
    }
    let AlertOptions {
        style,
        title,
        message,
        mut buttons,
        presentation,
    } = options;
    if buttons.is_empty() {
        buttons.push(
            crate::protocol::AlertButton::new("OK").role(crate::protocol::ButtonRole::Default),
        );
    }
    let state = host.presentation();
    state.next_alert += 1;
    let id = state.next_alert;
    state.alerts.insert(
        id,
        PendingAlert {
            window,
            buttons: buttons.len(),
            callback,
        },
    );
    host.emit(Mutation::ShowAlert {
        id,
        window,
        style,
        title,
        message,
        buttons,
        presentation,
    });
}

/// The completions owed whose window is still open, to run now (each in
/// its window, in a batch). Those for closed windows are discarded.
pub(crate) fn take_deferred(host: &mut dyn PresentationHost) -> Vec<(WindowId, Box<dyn FnOnce()>)> {
    let deferred = std::mem::take(&mut host.presentation().deferred);
    let (due, dead): (Vec<_>, Vec<_>) = deferred
        .into_iter()
        .partition(|(window, _)| host.window_is_open(*window));
    if !dead.is_empty() {
        host.presentation().discard(Box::new(dead));
    }
    due
}

/// The window of a pending alert.
pub(crate) fn alert_window(host: &mut dyn PresentationHost, id: u64) -> Option<WindowId> {
    host.presentation().alerts.get(&id).map(|a| a.window)
}

/// Take a completed alert's callback with the button to report: an index
/// out of range reports `None`. `None` when the alert is unknown (already
/// completed, or its window closed).
pub(crate) fn take_alert(
    host: &mut dyn PresentationHost,
    id: u64,
    button: Option<usize>,
) -> Option<(AlertCallback, Option<usize>)> {
    let alert = host.presentation().alerts.remove(&id)?;
    Some((alert.callback, button.filter(|b| *b < alert.buttons)))
}

/// The environment signal (created by [`init_app`]; gone after shutdown).
pub(crate) fn environment_signal(host: &mut dyn PresentationHost) -> Option<Signal<Environment>> {
    host.presentation().environment
}

/// An animation for [`with_animation`](crate::with_animation): a duration and a timing curve.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Animation {
    pub duration_ms: u32,
    pub curve: AnimationCurve,
}

impl Animation {
    pub const fn new(duration_ms: u32, curve: AnimationCurve) -> Self {
        Self { duration_ms, curve }
    }
    pub const fn linear(duration_ms: u32) -> Self {
        Self::new(duration_ms, AnimationCurve::Linear)
    }
    pub const fn ease_in(duration_ms: u32) -> Self {
        Self::new(duration_ms, AnimationCurve::EaseIn)
    }
    pub const fn ease_out(duration_ms: u32) -> Self {
        Self::new(duration_ms, AnimationCurve::EaseOut)
    }
    pub const fn ease_in_out(duration_ms: u32) -> Self {
        Self::new(duration_ms, AnimationCurve::EaseInOut)
    }
}

impl Default for Animation {
    /// 250ms, ease in and out: the platforms' standard short transition.
    fn default() -> Self {
        Self::ease_in_out(250)
    }
}

/// Start an animation: emit its `Transaction`, unless the user asked for
/// reduced motion or it has no duration. Returns whether it started (then
/// [`end_animation`] must follow).
pub(crate) fn begin_animation(host: &mut dyn PresentationHost, animation: Animation) -> bool {
    let reduce_motion = host
        .presentation()
        .environment
        .and_then(|env| env.try_get())
        .is_some_and(|env| env.reduce_motion);
    if reduce_motion || animation.duration_ms == 0 {
        return false;
    }
    host.presentation().animations.push(animation);
    host.emit(Mutation::Transaction {
        duration_ms: animation.duration_ms,
        curve: animation.curve,
    });
    true
}

/// End the innermost animation (after its changes and their relayout have
/// been emitted): restore the enclosing animation's `Transaction`, or end
/// animation with a zero-duration one.
pub(crate) fn end_animation(host: &mut dyn PresentationHost) {
    let state = host.presentation();
    state.animations.pop();
    let (duration_ms, curve) = match state.animations.last() {
        Some(outer) => (outer.duration_ms, outer.curve),
        None => (0, AnimationCurve::Linear),
    };
    host.emit(Mutation::Transaction { duration_ms, curve });
}
