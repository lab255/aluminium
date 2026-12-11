//! App-level presentation state: menus, alerts, the environment and
//! animation. The runtime holds one [`PresentationState`] and reaches the
//! logic here through [`PresentationHost`], so event dispatch only needs a
//! match arm that calls into this module.

use super::menu::{self, MenuBar, MenuOwner, RegisteredItem};
use crate::protocol::{
    AlertOptions, AnimationCurve, Environment, MenuItemId, Mutation, WidgetId, WindowId,
};
use crate::reactive::{create_scope, dispose_scope, effect, run_in_scope, signal, Scope, Signal};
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
}

/// Runs a closure against the core, if it is still alive and not borrowed.
/// Captured by effects that emit mutations later (menu item state).
pub(crate) type HostHandle = Rc<dyn Fn(&mut dyn FnMut(&mut dyn PresentationHost))>;

/// What an alert reports when it completes: the chosen button's index.
pub(crate) type AlertCallback = Box<dyn FnOnce(Option<usize>)>;

/// A queued alert's callback, keyed by alert id.
struct PendingAlert {
    window: WindowId,
    buttons: usize,
    callback: AlertCallback,
}

/// The context menu currently shown (or last shown): its items' handlers
/// live until it is replaced or its widget goes away.
struct ShownContextMenu {
    widget: WidgetId,
    scope: Scope,
}

#[derive(Default)]
pub(crate) struct PresentationState {
    /// Owns app-lifetime reactive state: the environment signal and the
    /// menu bar's rebuild effect.
    app_scope: Option<Scope>,
    environment: Option<Signal<Environment>>,
    /// The next menu item id; shared with menu lowering, which runs app
    /// code and so cannot hold the core borrowed.
    next_menu_item: Rc<Cell<u64>>,
    pub(super) menu_items: HashMap<MenuItemId, RegisteredItem>,
    context_menu: Option<ShownContextMenu>,
    next_alert: u64,
    alerts: HashMap<u64, PendingAlert>,
}

impl PresentationState {
    pub(super) fn item_ids(&self) -> Rc<Cell<u64>> {
        self.next_menu_item.clone()
    }

    /// Forget every registered item owned by `owner`.
    pub(super) fn unregister(&mut self, owner: MenuOwner) {
        self.menu_items.retain(|_, item| item.owner != owner);
    }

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

/// What a `MenuAction` does.
pub(crate) enum MenuActionOutcome {
    /// Run the item's handler.
    Run(Rc<dyn Fn()>),
    /// The item belongs to a context menu whose widget is gone: dispose the
    /// menu's scope (after releasing the core) and run nothing.
    Stale(Scope),
    /// Unknown, disabled, or without a handler: nothing happens.
    Nothing,
}

/// What to do for a `MenuAction`: run the handler of a live, enabled item
/// that has one. An item of a context menu whose widget is gone is stale:
/// the menu is dropped and nothing runs.
pub(crate) fn menu_action(host: &mut dyn PresentationHost, item: MenuItemId) -> MenuActionOutcome {
    let Some((owner, enabled, handler)) = host
        .presentation()
        .menu_items
        .get(&item)
        .map(|entry| (entry.owner, entry.enabled(), entry.handler.clone()))
    else {
        return MenuActionOutcome::Nothing;
    };
    if let MenuOwner::Context(widget) = owner {
        if host.widget_window(widget).is_none() {
            return match host.presentation().drop_context_menu() {
                Some(scope) => MenuActionOutcome::Stale(scope),
                None => MenuActionOutcome::Nothing,
            };
        }
    }
    match handler {
        Some(handler) if enabled => MenuActionOutcome::Run(handler),
        _ => MenuActionOutcome::Nothing,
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
/// scope of its own that lives while the menu does) and show it. An empty
/// menu shows nothing. The previous context menu's handlers are dropped.
pub(crate) fn context_menu_requested(
    handle: &HostHandle,
    widget: WidgetId,
    builder: Rc<dyn Fn() -> menu::Menu>,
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
    let (scope, (native, mut items)) = create_scope(|| {
        let menu = crate::reactive::untrack(|| builder());
        let mut items = Vec::new();
        let native = menu::lower(menu, MenuOwner::Context(widget), &ids, handle, &mut items);
        (native, items)
    });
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

/// After a window closed (its widgets already unmounted): drop its pending
/// alerts, whose callbacks will never run, and a context menu whose widget
/// went with it.
pub(crate) fn window_closed(host: &mut dyn PresentationHost, window: WindowId) -> Option<Scope> {
    host.presentation().alerts.retain(|_, a| a.window != window);
    let widget = host.presentation().context_menu.as_ref()?.widget;
    if host.widget_window(widget).is_none() {
        host.presentation().drop_context_menu()
    } else {
        None
    }
}

/// Queue an alert for `window` and emit its `ShowAlert`.
pub(crate) fn request_alert(
    host: &mut dyn PresentationHost,
    window: WindowId,
    options: AlertOptions,
    callback: AlertCallback,
) {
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

/// The environment signal (created by [`init_app`]).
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

/// Emit the `Transaction` that starts an animation, unless the user asked
/// for reduced motion or the animation has no duration. Returns whether it
/// was emitted.
pub(crate) fn begin_animation(host: &mut dyn PresentationHost, animation: Animation) -> bool {
    let reduce_motion = host
        .presentation()
        .environment
        .and_then(|env| env.try_get())
        .is_some_and(|env| env.reduce_motion);
    if reduce_motion || animation.duration_ms == 0 {
        return false;
    }
    host.emit(Mutation::Transaction {
        duration_ms: animation.duration_ms,
        curve: animation.curve,
    });
    true
}
