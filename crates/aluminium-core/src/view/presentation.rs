//! App-level presentation state: menus, alerts, the environment and
//! animation. The runtime holds one [`PresentationState`] and reaches the
//! logic here through [`PresentationHost`], so event dispatch only needs a
//! match arm that calls into this module.

use super::menu::{self, MenuBar, MenuOwner, RegisteredItem};
use super::{Place, ViewKey};
use crate::controls::Model;
use crate::metrics::CalendarLocale;
use crate::protocol::{
    AlertAnswer, AlertOptions, AlertPresentation, AnimationCurve, Capabilities, Environment,
    MenuItemId, Mutation, NativeMenu, WidgetId, WindowId,
};
use crate::reactive::{
    batch, create_scope, dispose_scope, effect, on_cleanup, run_in_scope, scope_is_alive, signal,
    without_scope, Scope, Signal,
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
    /// Request keyboard focus for a native toolbar's search field, in the
    /// queue of the widgets' requests: behind an open dialog it waits.
    /// `early`: see [`FocusHandle::take_early`](crate::runtime::FocusHandle).
    fn focus_toolbar_item(
        &mut self,
        window: WindowId,
        item: crate::protocol::ToolbarItemId,
        early: Option<u64>,
    );
    /// The window of a live widget, `None` once it is destroyed.
    fn widget_window(&self, id: WidgetId) -> Option<WindowId>;
    /// Decide how `menu` is drawn, as it is for one that is sent.
    fn resolve_menu(&mut self, menu: &mut NativeMenu);
    /// The menu a live widget has now.
    fn menu_source(&self, id: WidgetId, kind: MenuKind) -> Option<ContextMenuSource>;
    /// Whether the window exists and has not been closed.
    fn window_is_open(&self, window: WindowId) -> bool;
    /// What the backend declared it supports.
    fn capabilities(&self) -> Capabilities;
    /// A live widget's box in window coordinates, laying the tree out
    /// first if it changed (a resize in this batch, say).
    fn widget_rect(&mut self, id: WidgetId) -> Option<crate::protocol::Rect>;
    /// Whether a live, laid-out widget is scrolled out of view: outside
    /// the visible region of a scroll view it is in.
    fn widget_scrolled_out(&mut self, id: WidgetId) -> bool;
    /// An open window's content size.
    fn window_size(&self, window: WindowId) -> Option<crate::protocol::Size>;
    /// An open window's content-size signal (it changes as the window
    /// resizes).
    fn window_size_signal(&self, window: WindowId) -> Option<crate::Signal<crate::protocol::Size>>;
    /// The frame the core last laid a live widget out at, relative to its
    /// native parent; `None` before its first layout or once it is
    /// destroyed. Themed controls read it to turn a pointer position into
    /// a value (a slider) or to place a popup (a select's menu).
    fn widget_frame(&self, id: WidgetId) -> Option<crate::protocol::Rect>;
    /// The platform whose idiom applies (from the backend's
    /// `PlatformMetrics`).
    fn platform(&self) -> crate::theme::Platform;
    /// The backend's metrics: a date picker's locale and clock.
    fn metrics(&self) -> Rc<dyn crate::metrics::PlatformMetrics>;
    /// The width of `text`, unwrapped: a control sized to the widest thing
    /// it can show (a date's segments and days).
    fn text_width(&self, text: &str, style: &crate::protocol::TextStyle) -> f32;
}

/// Runs a closure against the core, if it is still alive and not borrowed,
/// then drops whatever the closure parked (see [`PresentationState::park`])
/// once the core is released. Captured by effects and cleanups that reach
/// the core later.
pub(crate) type HostHandle = Rc<dyn Fn(&mut dyn FnMut(&mut dyn PresentationHost))>;

/// What an alert reports when it completes.
pub(crate) type AlertCallback = Box<dyn FnOnce(AlertAnswer)>;

/// A queued alert's callback, keyed by alert id.
struct PendingAlert {
    /// `None` for an alert with no window (`ShowAppAlert`).
    window: Option<WindowId>,
    buttons: usize,
    callback: AlertCallback,
    /// It asked for a checkbox the backend cannot show: whatever comes
    /// back, nobody ticked a box (`suppressed` is `false`).
    unshown: bool,
}

/// The context menu currently shown: one opening of a widget's menu. Its
/// items' handlers live until that opening ends.
struct ShownContextMenu {
    widget: WidgetId,
    opening: u64,
    scope: Scope,
    /// Where its theme is found (see [`ContextMenuSource::mounted`]).
    themed: Option<Scope>,
    kind: MenuKind,
    /// What the user sees, which does not change once it is on screen.
    native: NativeMenu,
    /// The dispatch whose batch shows it. Until that is over the menu is not
    /// on screen, and what is sent of its items still changes it.
    shown_in: Option<u64>,
    /// The dispatch in which it was last taken over ([`go_on`]).
    taken_over_in: Option<u64>,
    /// The id before that of its first item.
    ids_from: u64,
    subject: MenuSubject,
    holds: Option<Rc<dyn Fn() -> bool>>,
    /// `scope` is gone: at the end of the batch the widget's new menu takes
    /// it over, or it closes ([`go_on`]).
    left: bool,
}

/// Which of a widget's menus.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MenuKind {
    /// Its context menu.
    Context,
    /// The one it opens as a control: a drawn select's.
    Select,
}

/// What an opening of a menu acts on: rows of a collection, by their keys.
pub(crate) type MenuSubject = Rc<dyn Any>;

/// Builds a menu for what the user asks about now, and tells what that is;
/// or, given the subject of a menu that is open, builds it again for that:
/// an empty one if that is gone.
pub(crate) type MenuBuild = Rc<dyn Fn(Option<&MenuSubject>) -> AskedMenu>;

/// What a [`MenuBuild`] answers.
pub(crate) struct AskedMenu {
    pub menu: menu::Menu,
    pub subject: MenuSubject,
    /// Whether what the menu acts on is still there. Tracked: the open menu
    /// closes as soon as it is not, built again or not.
    pub holds: Option<Rc<dyn Fn() -> bool>>,
}

impl AskedMenu {
    /// No menu.
    pub(crate) fn none() -> Self {
        AskedMenu {
            menu: menu::Menu::new(""),
            subject: Rc::new(()),
            holds: None,
        }
    }
}

/// Which collection a list, a table or a sidebar shows. The keys of rows say
/// which row only within one: another account's records may have the same.
#[derive(Clone)]
pub(crate) struct Collection(Rc<CollectionParts>);

struct CollectionParts {
    /// The store or signal its rows come from, or the client's node, which
    /// tells the core when it shows another one (`Op::SetCompositeProp`).
    source: Option<Model>,
    /// The key the app gave what shows it, with those of the scopes around
    /// it; told as it is mounted.
    key: RefCell<Option<ViewKey>>,
}

impl Collection {
    pub(crate) fn new(source: Option<Model>) -> Self {
        Collection(Rc::new(CollectionParts {
            source,
            key: RefCell::new(None),
        }))
    }

    /// What shows it is mounted at `place`.
    pub(crate) fn is_at(&self, place: Option<&Place>) {
        let key = place.and_then(|place| place.app_key());
        *self.0.key.borrow_mut() = key.cloned();
    }

    /// Whether the two are certainly the same: one build of one view, the
    /// same source, or the same key of the app's. A closure tells nothing.
    fn same(&self, other: &Collection) -> bool {
        let (a, b) = (&*self.0, &*other.0);
        let key = a.key.borrow();
        Rc::ptr_eq(&self.0, &other.0)
            || (a.source.is_some() && a.source == b.source)
            || (key.is_some() && *key == *b.key.borrow())
    }
}

/// The rows a menu acts on.
struct RowsOf<K> {
    of: Collection,
    rows: Vec<K>,
}

/// The menu the app gave a widget, which tells nothing of what it acts on.
/// The view that takes over the widget may be of something else (rows without
/// keys go by their order), so an open one is never built again.
pub(crate) fn menu_of_widget(menu: impl Fn() -> menu::Menu + 'static) -> MenuBuild {
    Rc::new(move |open| {
        let mut asked = AskedMenu::none();
        if open.is_none() {
            asked.menu = menu();
        }
        asked
    })
}

/// The menu of rows of the collection `of`: those `asked` about now, `None`
/// for none, or those it was opened on while it is certainly of the same
/// collection and all of them are still `there`, which is tracked.
pub(crate) fn menu_of_rows<K: Clone + 'static>(
    of: Collection,
    asked: impl Fn() -> Option<Vec<K>> + 'static,
    there: impl Fn(&[K]) -> bool + 'static,
    menu: Rc<dyn Fn(Vec<K>) -> menu::Menu>,
) -> MenuBuild {
    let there = Rc::new(there);
    Rc::new(move |open| {
        let rows = match open {
            None => asked(),
            Some(open) => {
                let open = open.downcast_ref::<RowsOf<K>>();
                let open = open.filter(|open| open.of.same(&of) && there(&open.rows));
                open.map(|open| open.rows.clone())
            }
        };
        let Some(rows) = rows else {
            return AskedMenu::none();
        };
        let (still, watched) = (there.clone(), rows.clone());
        AskedMenu {
            menu: menu(rows.clone()),
            subject: Rc::new(RowsOf {
                of: of.clone(),
                rows,
            }),
            holds: Some(Rc::new(move || still(&watched))),
        }
    })
}

/// What the app gave a widget for its context menu: the builder, and the
/// scope that was building the widget. Each opening's scope is created
/// inside that one, so it is disposed with the widget's.
#[derive(Clone)]
pub(crate) struct ContextMenuSource {
    pub build: MenuBuild,
    pub owner: Option<Scope>,
    /// The scope the widget was mounted in, inside every `ThemeScope`
    /// around it. `owner` is not: a scope's child is usually built before
    /// the scope exists. `None` where the owner's is the same.
    pub mounted: Option<Scope>,
}

impl ContextMenuSource {
    /// Where the theme around the widget is found.
    pub(crate) fn themed(&self) -> Option<Scope> {
        self.mounted.or(self.owner)
    }
}

/// Counts the core entry points (`init`, `handle_event`, `flush`) running
/// on the stack, so work owed "after the event" waits for the outermost.
pub(crate) struct DispatchGuard(Rc<Cell<u32>>);

impl Drop for DispatchGuard {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

/// A completion the core owes the app, run with its window current.
type Deferred = (Option<WindowId>, Box<dyn FnOnce()>);

#[derive(Default)]
pub(crate) struct PresentationState {
    /// Owns app-lifetime reactive state: the menu bar's rebuild effect.
    /// Disposed at shutdown.
    app_scope: Option<Scope>,
    /// Owns the signals of the platform ([`init_signals`]), for as long.
    signals_scope: Option<Scope>,
    environment: Option<Signal<Environment>>,
    /// The user's calendar locale, while a mounted date picker follows it,
    /// and how many do.
    calendar_locale: Option<Signal<Option<Rc<CalendarLocale>>>>,
    calendar_locale_users: Rc<Cell<usize>>,
    /// Counts how often the backend's metrics were set
    /// ([`use_metrics_changes`]).
    metrics_changes: Option<Signal<u64>>,
    /// The next menu item id; shared with menu lowering, which runs app
    /// code and so cannot hold the core borrowed.
    next_menu_item: Rc<Cell<u64>>,
    pub(super) menu_items: HashMap<MenuItemId, RegisteredItem>,
    /// An item of the bar the user last opened a menu of
    /// (`Event::MenuBarShown`).
    shown_bar: Option<MenuItemId>,
    /// Drops each replaced bar the user is no longer shown; run after a
    /// `MenuBarShown` or once the bar closed, outside the core borrow.
    prune_bars: Option<Rc<dyn Fn()>>,
    context_menu: Option<ShownContextMenu>,
    next_opening: u64,
    next_alert: u64,
    alerts: HashMap<u64, PendingAlert>,
    /// Completions the core owes the app because the backend cannot
    /// answer (an alert or file dialog it does not support), in order. Run
    /// as the outermost entry point finishes, never inside the request.
    deferred: Vec<Deferred>,
    /// The animation the batch being built is marked with.
    batch_animation: Option<Animation>,
    dispatch_depth: Rc<Cell<u32>>,
    /// Counts the outermost ones.
    dispatches: u64,
    /// App closures (and other app-owned values) removed or replaced while
    /// the core was borrowed. The runtime drops them once it releases the
    /// core, because their captures' `Drop` may touch the UI.
    parked: Vec<Box<dyn Any>>,
    /// Toolbars, window insets, status items and reopen (WS-1 Phase D).
    pub(crate) chrome: super::chrome::ChromeState,
}

impl PresentationState {
    /// The widget whose context menu is open.
    pub(crate) fn menu_widget(&self) -> Option<WidgetId> {
        self.context_menu.as_ref().map(|shown| shown.widget)
    }

    /// Whether an alert (of `window`, or of the app) or a context menu is
    /// open: what a cell grid handing its focus on must not take it from
    /// (W6-D).
    pub(crate) fn blocks_window(&self, window: WindowId) -> bool {
        self.context_menu.is_some() || self.alert_blocks(window)
    }

    /// Whether an alert of `window`, or of the app, is open.
    pub(crate) fn alert_blocks(&self, window: WindowId) -> bool {
        let mut alerts = self.alerts.values();
        alerts.any(|a| a.window.is_none_or(|w| w == window))
    }

    pub(super) fn item_ids(&self) -> Rc<Cell<u64>> {
        self.next_menu_item.clone()
    }

    /// The one way to let go of an app closure, or anything holding one,
    /// while the core is borrowed: keep it until the core is released.
    pub(crate) fn park<T: 'static>(&mut self, value: T) {
        self.parked.push(Box::new(value));
    }

    /// The parked values, for the runtime to drop with the core released.
    pub(crate) fn take_parked(&mut self) -> Vec<Box<dyn Any>> {
        std::mem::take(&mut self.parked)
    }

    /// Owe the app a completion: `f` runs in `window` as the outermost core
    /// entry point finishes, unless the window has closed by then.
    pub(crate) fn defer(&mut self, window: WindowId, f: Box<dyn FnOnce()>) {
        self.deferred.push((Some(window), f));
    }

    /// [`defer`](Self::defer) for a completion that may have no window: it
    /// runs with no window current.
    fn defer_in(&mut self, window: Option<WindowId>, f: Box<dyn FnOnce()>) {
        self.deferred.push((window, f));
    }

    /// Note that a core entry point is running until the guard drops
    /// (unwinding included).
    pub(crate) fn enter_dispatch(&mut self) -> DispatchGuard {
        if self.dispatch_depth.get() == 0 {
            self.dispatches += 1;
        }
        self.dispatch_depth.set(self.dispatch_depth.get() + 1);
        DispatchGuard(self.dispatch_depth.clone())
    }

    /// The outermost dispatch that is running, if one is.
    fn dispatch(&self) -> Option<u64> {
        (self.dispatch_depth.get() > 0).then_some(self.dispatches)
    }

    /// The state of `item` is sent. A menu shown in this batch opens with it;
    /// one on screen already stays as it is.
    pub(super) fn item_state_sent(&mut self, item: MenuItemId, on: bool, checked: Option<bool>) {
        let now = self.dispatch();
        if let Some(shown) = &mut self.context_menu {
            if now.is_some() && shown.shown_in == now {
                shown.native.set_item_state(item, on, checked);
            }
        }
    }

    /// Whether the entry point now finishing is the outermost one.
    pub(crate) fn is_outermost_dispatch(&self) -> bool {
        self.dispatch_depth.get() <= 1
    }

    /// The animation the finished batch was marked with, clearing it.
    pub(crate) fn take_batch_animation(&mut self) -> Option<Animation> {
        self.batch_animation.take()
    }

    /// Everything to tear down at shutdown, leaving this state empty but
    /// keeping its id counters and dispatch depth.
    pub(crate) fn take_for_shutdown(&mut self) -> PresentationState {
        PresentationState {
            app_scope: self.app_scope.take(),
            signals_scope: self.signals_scope.take(),
            environment: self.environment.take(),
            calendar_locale: self.calendar_locale.take(),
            calendar_locale_users: self.calendar_locale_users.clone(),
            metrics_changes: self.metrics_changes.take(),
            next_menu_item: self.next_menu_item.clone(),
            menu_items: std::mem::take(&mut self.menu_items),
            shown_bar: self.shown_bar.take(),
            prune_bars: self.prune_bars.take(),
            context_menu: self.context_menu.take(),
            next_opening: self.next_opening,
            next_alert: self.next_alert,
            alerts: std::mem::take(&mut self.alerts),
            deferred: std::mem::take(&mut self.deferred),
            batch_animation: self.batch_animation.take(),
            dispatch_depth: Rc::new(Cell::new(0)),
            dispatches: self.dispatches,
            parked: std::mem::take(&mut self.parked),
            chrome: self.chrome.take_for_shutdown(),
        }
    }

    /// Forget every registered item owned by `owner` (their handlers are
    /// parked, not dropped).
    pub(super) fn unregister(&mut self, owner: MenuOwner) {
        let removed: Vec<RegisteredItem> = self
            .menu_items
            .extract_if(|_, item| item.owner == owner)
            .map(|(_, item)| item)
            .collect();
        if !removed.is_empty() {
            self.park(removed);
        }
    }

    /// The bar with `item` is the one the user sees. Returns what drops
    /// the replaced bars this makes unseen, to run outside the core
    /// borrow: their handlers go now, not at the next rebuild, so what
    /// their closures hold (an ops client's callback ids) is let go once
    /// nobody can choose it.
    pub(crate) fn menu_bar_shown(&mut self, item: MenuItemId) -> Option<Rc<dyn Fn()>> {
        let of_a_bar = |entry: &RegisteredItem| entry.owner == MenuOwner::Bar;
        if self.menu_items.get(&item).is_some_and(of_a_bar) {
            self.shown_bar = Some(item);
            return self.prune_bars.clone();
        }
        None
    }

    /// The bar the user had open has closed. Returns what drops it if it
    /// was replaced meanwhile, as [`menu_bar_shown`](Self::menu_bar_shown)
    /// does.
    pub(crate) fn menu_bar_closed(&mut self) -> Option<Rc<dyn Fn()>> {
        self.shown_bar.take()?;
        self.prune_bars.clone()
    }

    /// Forget the registered menu items `ids` (a bar, or a status item's
    /// menu, that is no longer retained).
    pub(super) fn unregister_items(&mut self, ids: &[MenuItemId]) {
        let removed: Vec<RegisteredItem> = ids
            .iter()
            .filter_map(|id| self.menu_items.remove(id))
            .collect();
        if !removed.is_empty() {
            self.park(removed);
        }
    }

    /// The environment signal (see [`environment_signal`]).
    pub(crate) fn environment_signal(&self) -> Option<Signal<Environment>> {
        self.environment
    }

    /// Where the theme of the context menu `widget` shows is found, if it
    /// shows one.
    pub(crate) fn shown_menu_theme(&self, widget: WidgetId) -> Option<Scope> {
        self.context_menu
            .as_ref()
            .filter(|shown| shown.widget == widget)?
            .themed
    }

    /// End the shown context menu on the core's side: its items go and its
    /// scope is returned for disposal (outside the core borrow).
    fn drop_context_menu(&mut self) -> Option<Scope> {
        let shown = self.context_menu.take()?;
        self.unregister(MenuOwner::Context(shown.widget));
        Some(shown.scope)
    }
}

/// Create the signals that views read of the platform, unless they are there:
/// before anything is built, which for an ops client is before
/// [`init_app`]. What is built without them never hears of a change. Their
/// scope is a root: the core that runs what asks for them may be another one.
pub(crate) fn init_signals(host: &mut dyn PresentationHost) {
    if host.presentation().signals_scope.is_some() {
        return;
    }
    let make = || {
        (
            signal(Environment::default()),
            signal(None),
            signal(0),
            signal(HashMap::<WindowId, crate::protocol::WindowInsets>::new()),
        )
    };
    let (scope, (env, locale, metrics, insets)) = without_scope(|| create_scope(make));
    let state = host.presentation();
    state.signals_scope = Some(scope);
    state.environment = Some(env);
    state.calendar_locale = Some(locale);
    state.metrics_changes = Some(metrics);
    state.chrome.insets = Some(insets);
}

/// Create the app-lifetime scope. Called by `UiCore::init` before any window
/// is built, so `use_environment` works while building.
pub(crate) fn init_app(host: &mut dyn PresentationHost, reopen: Option<Rc<dyn Fn(bool)>>) {
    init_signals(host);
    let (scope, ()) = create_scope(|| ());
    let state = host.presentation();
    state.app_scope = Some(scope);
    state.chrome.set_reopen(reopen);
}

/// The app-lifetime scope (gone after shutdown).
pub(crate) fn app_scope(host: &mut dyn PresentationHost) -> Option<Scope> {
    host.presentation().app_scope
}

/// Tear down presentation state at shutdown: window-level state first
/// (pending alerts, owed completions, the context menu and its handlers,
/// everything parked), then app-level state (the environment and the menu
/// bar's scope). Runs app cleanups and destructors, so call it with the
/// core released, on state taken out of it with
/// [`PresentationState::take_for_shutdown`]. If a cleanup panics, what is
/// left of `state` is dropped as the caller unwinds.
pub(crate) fn shutdown(state: &mut PresentationState) {
    let context = state.context_menu.take();
    let window_level = (
        std::mem::take(&mut state.alerts),
        std::mem::take(&mut state.deferred),
        std::mem::take(&mut state.menu_items),
        state.take_parked(),
    );
    drop(window_level);
    if let Some(shown) = context {
        dispose_scope(shown.scope);
    }
    state.environment = None;
    state.calendar_locale = None;
    state.metrics_changes = None;
    state.batch_animation = None;
    drop(std::mem::take(&mut state.chrome));
    let scopes = [state.app_scope.take(), state.signals_scope.take()];
    for scope in scopes.into_iter().flatten() {
        dispose_scope(scope);
    }
    drop(state.take_parked());
}

/// Install the app's menu bar, if it has one: its builder runs in an
/// effect, so a signal it reads rebuilds the whole bar (new item ids, one
/// `SetMenuBar`), while each item's reactive enabled and checked state is
/// its own effect and updates with `SetMenuItemState`. A rebuild drops the
/// bar it replaces, unless the user has that one open (`MenuBarShown`): its
/// items still run, until it closes (`UiCore::menu_bar_closed`).
/// Called by `UiCore::init` after the windows are built.
pub(crate) fn install_menu_bar(handle: HostHandle, builder: Rc<dyn Fn() -> MenuBar>) {
    let mut app_scope = None;
    handle(&mut |host| {
        let has = host.capabilities().menu_bar;
        // A backend without menus would only report an unhandled mutation.
        if super::chrome::require(host, has, "menu_bar", "App::menu_bar") {
            app_scope = host.presentation().app_scope;
        }
    });
    let Some(app_scope) = app_scope else {
        return;
    };
    // A rebuild a signal causes outside any core entry point still has the
    // core current, so `ui_handle()` works in the builder every time.
    let context = crate::runtime::core_context();
    run_in_scope(app_scope, || {
        // The bars kept: each one's scope and item ids.
        type Bar = (Scope, Vec<MenuItemId>);
        let bars: Rc<RefCell<Vec<Bar>>> = Rc::default();
        // After a `MenuBarShown`: drop every bar but the newest and the one
        // shown.
        let prune: Rc<dyn Fn()> = {
            let (bars, handle) = (bars.clone(), handle.clone());
            Rc::new(move || {
                let mut shown = None;
                handle(&mut |host| shown = host.presentation().shown_bar);
                let replaced: Vec<Bar> = {
                    let mut bars = bars.borrow_mut();
                    let newest = bars.len().saturating_sub(1);
                    let mut at = 0;
                    bars.extract_if(.., |(_, items)| {
                        let keep = at == newest || shown.is_some_and(|s| items.contains(&s));
                        at += 1;
                        !keep
                    })
                    .collect()
                };
                for (scope, _) in &replaced {
                    dispose_scope(*scope);
                }
                if !replaced.is_empty() {
                    handle(&mut |host| {
                        for (_, items) in &replaced {
                            host.presentation().unregister_items(items);
                        }
                    });
                }
            })
        };
        handle(&mut |host| host.presentation().prune_bars = Some(prune.clone()));
        effect(move || {
            let mut shown = None;
            handle(&mut |host| shown = host.presentation().shown_bar);
            let replaced: Vec<_> = bars
                .borrow_mut()
                .extract_if(.., |(_, items)| !shown.is_some_and(|s| items.contains(&s)))
                .collect();
            for (scope, _) in &replaced {
                dispose_scope(*scope);
            }
            let mut ids = None;
            handle(&mut |host| {
                for (_, items) in &replaced {
                    host.presentation().unregister_items(items);
                }
                ids = Some(host.presentation().item_ids());
            });
            let Some(ids) = ids else {
                return;
            };
            let (scope, (menus, presentation, mut items)) = create_scope(|| {
                let bar = match &context {
                    Some(context) => context.enter(|| builder()),
                    None => builder(),
                };
                let presentation = bar.own_presentation();
                let mut items = Vec::new();
                let menus = bar
                    .into_menus()
                    .into_iter()
                    .map(|m| menu::lower(m, MenuOwner::Bar, &ids, &handle, &mut items))
                    .collect::<Vec<_>>();
                (menus, presentation, items)
            });
            let item_ids = items.iter().map(|(id, _)| *id).collect();
            bars.borrow_mut().push((scope, item_ids));
            handle(&mut |host| {
                host.presentation().menu_items.extend(items.drain(..));
                host.emit(Mutation::SetMenuBar {
                    menus: Some(menus.clone()),
                    presentation,
                });
            });
        });
    });
}

/// Answer a `MenuAction`: run the handler of a live item that has one, in a
/// batch. The backend reports only an item the open menu showed enabled; it
/// may be disabled by now, and runs (one never enabled does not). Choosing
/// a context menu item also closes that menu on the core's side (after its
/// handler). An item of a context menu whose
/// widget is gone is stale: the menu is dropped and nothing runs. Nor does
/// anything where a row that the menu acts on is gone or disabled by now.
pub(crate) fn menu_action(handle: &HostHandle, item: MenuItemId) {
    let mut run = None;
    let mut retire = None;
    let mut holds = None;
    handle(&mut |host| {
        let Some((owner, may_run, handler)) = host
            .presentation()
            .menu_items
            .get(&item)
            .map(|entry| (entry.owner, entry.may_run(), entry.handler.clone()))
        else {
            return;
        };
        if let MenuOwner::Context(widget) = owner {
            if host.widget_window(widget).is_none() {
                retire = host.presentation().drop_context_menu();
                return;
            }
            let shown = host.presentation().context_menu.as_ref();
            retire = shown.map(|c| c.scope);
            holds = shown.and_then(|c| c.holds.clone());
        }
        if may_run {
            run = handler;
        }
    });
    // The rows may have changed since the user saw them, with the menu still to
    // be closed for it.
    let holds = holds.is_none_or(|holds| crate::reactive::untrack(|| holds()));
    if let Some(handler) = run.filter(|_| holds) {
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
        MenuOwner::Bar | MenuOwner::Status(_) => None,
    }
}

/// Answer a `ContextMenuRequested`: build the widget's menu (app code, in a
/// scope of its own inside the widget's, so it lives while both the menu
/// and the widget do) and show it. An empty menu shows nothing. The
/// previous context menu is closed.
pub(crate) fn context_menu_requested(
    handle: &HostHandle,
    widget: WidgetId,
    kind: MenuKind,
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
    let themed = source.themed();
    let mut made = MadeMenu::build(handle, widget, &source, None, &ids);
    if made.native.entries.is_empty() {
        dispose_scope(made.scope);
        return;
    }
    handle(&mut |host| {
        host.resolve_menu(&mut made.native);
        let state = host.presentation();
        state.menu_items.extend(made.items.drain(..));
        state.next_opening += 1;
        let opening = state.next_opening;
        state.context_menu = Some(ShownContextMenu {
            widget,
            opening,
            scope: made.scope,
            themed,
            kind,
            native: made.native.clone(),
            shown_in: state.dispatch(),
            taken_over_in: None,
            ids_from: made.ids_from,
            subject: made.subject.clone(),
            holds: made.holds.clone(),
            left: false,
        });
        host.emit(Mutation::ShowContextMenu {
            id: widget,
            menu: made.native.clone(),
            x,
            y,
            opening,
        });
    });
}

/// A widget's menu, built in a scope of its own.
struct MadeMenu {
    scope: Scope,
    native: NativeMenu,
    ids_from: u64,
    items: Vec<(MenuItemId, RegisteredItem)>,
    subject: MenuSubject,
    holds: Option<Rc<dyn Fn() -> bool>>,
}

impl MadeMenu {
    /// Build the menu of `widget`, for `subject` if it is open already, with
    /// the item ids after `ids`.
    fn build(
        handle: &HostHandle,
        widget: WidgetId,
        source: &ContextMenuSource,
        subject: Option<&MenuSubject>,
        ids: &Rc<Cell<u64>>,
    ) -> Self {
        let build = || {
            create_scope(|| {
                let asked = crate::reactive::untrack(|| (source.build)(subject));
                let AskedMenu {
                    menu,
                    subject,
                    holds,
                } = asked;
                let mut items = Vec::new();
                let ids_from = ids.get();
                let owner = MenuOwner::Context(widget);
                let native = menu::lower(menu, owner, ids, handle, &mut items);
                // When the scope that built the widget goes (the widget is
                // removed, or a rebuild gives it to a new view), the handlers
                // of this opening go with it.
                if let Some(scope) = crate::reactive::current_scope() {
                    let (left, gone) = (handle.clone(), handle.clone());
                    on_cleanup(move || scope_left(&left, widget, scope));
                    if let Some(holds) = holds.clone() {
                        // The first run is of what was just asked about.
                        let first = Cell::new(true);
                        effect(move || {
                            if !holds() && !first.get() {
                                subject_gone(&gone, widget, scope);
                            }
                            first.set(false);
                        });
                    }
                }
                (native, ids_from, items, subject, holds)
            })
        };
        let (scope, (native, ids_from, items, subject, holds)) =
            match source.owner.filter(|s| scope_is_alive(*s)) {
                Some(owner) => run_in_scope(owner, build),
                None => build(),
            };
        MadeMenu {
            scope,
            native,
            ids_from,
            items,
            subject,
            holds,
        }
    }
}

/// What the menu of `widget` that is open with `scope` acts on is gone: it
/// closes at the end of the batch, unless what was built anew has taken it
/// over by then, which looks for itself.
fn subject_gone(handle: &HostHandle, widget: WidgetId, scope: Scope) {
    handle(&mut |host| {
        let window = host.widget_window(widget);
        let state = host.presentation();
        let shown = state.context_menu.as_ref();
        let shown = shown.is_some_and(|c| c.scope == scope && !c.left);
        if let Some(window) = window.filter(|_| shown) {
            let handle = handle.clone();
            let close = move || close_context_menu(&handle, |c| c.scope == scope && !c.left);
            state.defer(window, Box::new(close));
        }
    });
}

/// Take down the context menu that is open, if `which` says so of it.
fn close_context_menu(handle: &HostHandle, which: impl Fn(&ShownContextMenu) -> bool) {
    let mut scope = None;
    handle(&mut |host| {
        let shown = host.presentation().context_menu.as_ref();
        let Some(shown) = shown.filter(|shown| which(shown)) else {
            return;
        };
        let (widget, opening) = (shown.widget, shown.opening);
        scope = host.presentation().drop_context_menu();
        if host.widget_window(widget).is_some() {
            host.emit(Mutation::CloseContextMenu {
                id: widget,
                opening,
            });
        }
    });
    if let Some(scope) = scope {
        dispose_scope(scope);
    }
}

/// Take down the context menu of `widget`, if it is open: what that shows is
/// another thing now.
pub(crate) fn close_menu_of(handle: &HostHandle, widget: WidgetId) {
    close_context_menu(handle, |shown| shown.widget == widget);
}

/// The scope of an opening of `widget`'s menu goes. If that menu is still
/// shown, and the widget there, the end of the batch tells what becomes of
/// it.
fn scope_left(handle: &HostHandle, widget: WidgetId, scope: Scope) {
    handle(&mut |host| {
        let window = host.widget_window(widget);
        let state = host.presentation();
        let shown = state.context_menu.as_mut().filter(|c| c.scope == scope);
        let Some(shown) = shown else {
            return;
        };
        let Some(window) = window else {
            state.drop_context_menu();
            return;
        };
        shown.left = true;
        let opening = shown.opening;
        state.unregister(MenuOwner::Context(widget));
        let handle = handle.clone();
        // Behind what the rebuild itself asked for the end of the batch.
        let last = move || {
            handle(&mut |host| {
                let handle = handle.clone();
                let go_on = move || go_on(&handle, opening);
                host.presentation().defer(window, Box::new(go_on));
            });
        };
        state.defer(window, Box::new(last));
    });
}

/// What was built anew in the batch has the widget whose menu `opening`
/// shows. The user sees a snapshot: where the new menu, for what this one was
/// opened on, reads the same, it stays open with the new handlers; else it
/// closes. So it does when the menu that takes it over is built again at once:
/// a builder that changes what it is built from would never be done.
fn go_on(handle: &HostHandle, opening: u64) {
    let mut left = None;
    handle(&mut |host| {
        let now = host.presentation().dispatch();
        let shown = host.presentation().context_menu.as_mut();
        let Some(shown) = shown.filter(|c| c.opening == opening && c.left) else {
            return;
        };
        let again = now.is_some() && shown.taken_over_in == now;
        shown.taken_over_in = now;
        let (widget, kind) = (shown.widget, shown.kind);
        let (subject, ids) = (shown.subject.clone(), Rc::new(Cell::new(shown.ids_from)));
        let source = match again {
            true => None,
            false => host.menu_source(widget, kind),
        };
        left = Some((widget, subject, ids, source));
    });
    let Some((widget, subject, ids, source)) = left else {
        return;
    };
    // With the ids the open menu has, so that the two compare as a whole.
    let made = source.map(|source| {
        let made = MadeMenu::build(handle, widget, &source, Some(&subject), &ids);
        (made, source.themed())
    });
    let mut dispose = None;
    if let Some((mut made, themed)) = made {
        dispose = Some(made.scope);
        handle(&mut |host| {
            host.resolve_menu(&mut made.native);
            let state = host.presentation();
            let shown = state.context_menu.as_mut();
            let shown = shown.filter(|c| c.opening == opening && c.native == made.native);
            if let Some(shown) = shown {
                dispose = None;
                shown.scope = made.scope;
                shown.themed = themed;
                shown.subject = made.subject.clone();
                shown.holds = made.holds.clone();
                shown.left = false;
                state.menu_items.extend(made.items.drain(..));
            }
        });
    }
    if let Some(scope) = dispose {
        dispose_scope(scope);
    }
    close_context_menu(handle, |c| c.opening == opening && c.left);
}

/// Answer a `ContextMenuClosed`: that opening of `widget`'s menu ended
/// without a reported action. Its handlers go. A report for an older
/// opening is ignored.
pub(crate) fn context_menu_closed(handle: &HostHandle, widget: WidgetId, opening: u64) {
    let mut scope = None;
    handle(&mut |host| {
        let state = host.presentation();
        if state
            .context_menu
            .as_ref()
            .is_some_and(|c| c.widget == widget && c.opening == opening)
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
        .extract_if(|_, a| a.window == Some(window))
        .map(|(_, a)| a)
        .collect();
    let deferred: Vec<_> = state
        .deferred
        .extract_if(.., |(w, _)| *w == Some(window))
        .collect();
    state.park((alerts, deferred));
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

/// Queue an alert for `window` and emit its `ShowAlert`, or, with no
/// window, its `ShowAppAlert`. When the backend does not
/// support it, nothing is shown and the callback is owed a `None`
/// completion after the current event.
pub(crate) fn request_alert(
    host: &mut dyn PresentationHost,
    window: Option<WindowId>,
    options: AlertOptions,
    callback: AlertCallback,
) {
    request_tracked_alert(host, window, options, callback);
}

/// A confirmation owned by a view can be withdrawn when the view goes away.
pub(crate) fn request_tracked_alert(
    host: &mut dyn PresentationHost,
    window: Option<WindowId>,
    options: AlertOptions,
    callback: AlertCallback,
) -> Option<u64> {
    let capabilities = host.capabilities();
    let supported = match window {
        Some(_) => capabilities.alerts,
        None => {
            capabilities.alerts
                && super::chrome::require(
                    host,
                    capabilities.windowless_alerts,
                    "windowless_alerts",
                    "an alert with no window",
                )
        }
    };
    if !supported {
        let answer = AlertAnswer {
            button: None,
            suppressed: options.suppression.is_some_and(|s| s.checked),
        };
        host.presentation()
            .defer_in(window, Box::new(move || callback(answer)));
        return None;
    }
    let AlertOptions {
        style,
        title,
        message,
        mut buttons,
        behavior,
        presentation,
        suppression,
    } = options;
    let in_window = match (window, presentation) {
        (None, _) | (_, AlertPresentation::Native) => false,
        (_, AlertPresentation::InWindow) => super::chrome::require(
            host,
            capabilities.in_window_alerts,
            "in_window_alerts",
            "an alert drawn inside its window",
        ),
        (_, AlertPresentation::Auto) => {
            capabilities.in_window_alerts && host.platform() == crate::theme::Platform::Windows
        }
    };
    let presentation = match in_window {
        true => AlertPresentation::InWindow,
        false => AlertPresentation::Native,
    };
    let (suppression, unshown) = match suppression {
        Some(_)
            if !super::chrome::require(
                host,
                capabilities.alert_suppression,
                "alert_suppression",
                "an alert's suppression checkbox",
            ) =>
        {
            (None, true)
        }
        suppression => (suppression, false),
    };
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
            unshown,
        },
    );
    host.emit(match window {
        Some(window) => Mutation::ShowAlert {
            id,
            window,
            style,
            title,
            message,
            buttons,
            behavior,
            presentation,
            suppression,
        },
        None => Mutation::ShowAppAlert {
            id,
            style,
            title,
            message,
            buttons,
            behavior,
            suppression,
        },
    });
    Some(id)
}

/// The next completion owed whose window is still open (or that has no
/// window), to run now (in its window, in a batch). Checked one at a
/// time, since running one may close the window of the next. Those for
/// closed windows are parked.
pub(crate) fn take_next_deferred(host: &mut dyn PresentationHost) -> Option<Deferred> {
    loop {
        if host.presentation().deferred.is_empty() {
            return None;
        }
        let (window, complete) = host.presentation().deferred.remove(0);
        if window.is_none_or(|w| host.window_is_open(w)) {
            return Some((window, complete));
        }
        host.presentation().park(complete);
    }
}

/// The window of a pending alert.
pub(crate) fn alert_window(host: &mut dyn PresentationHost, id: u64) -> Option<WindowId> {
    host.presentation().alerts.get(&id).and_then(|a| a.window)
}

/// Take a completed alert's callback with the answer to report: a button
/// index out of range reports `None`. `None` when the alert is unknown (already
/// completed, or its window closed).
pub(crate) fn take_alert(
    host: &mut dyn PresentationHost,
    id: u64,
    button: Option<usize>,
    suppressed: bool,
) -> Option<(AlertCallback, AlertAnswer)> {
    let alert = host.presentation().alerts.remove(&id)?;
    let answer = AlertAnswer {
        button: button.filter(|b| *b < alert.buttons),
        suppressed: suppressed && !alert.unshown,
    };
    Some((alert.callback, answer))
}

/// The environment signal (created by [`init_signals`]; gone after shutdown).
pub(crate) fn environment_signal(host: &mut dyn PresentationHost) -> Option<Signal<Environment>> {
    host.presentation().environment
}

/// The user's calendar locale, following the system's for as long as the
/// current scope lives: read from the backend's metrics when the first date
/// picker asks, then kept by [`refresh_calendar_locale`] while one is
/// mounted. Outside a core, the default locale.
pub(crate) fn use_calendar_locale() -> Rc<dyn Fn() -> Rc<CalendarLocale>> {
    let found = crate::runtime::with_current_host(|host, _, _| {
        let metrics = host.metrics();
        let state = host.presentation();
        Some((
            state.calendar_locale?,
            state.calendar_locale_users.clone(),
            metrics,
        ))
    })
    .flatten();
    let Some((locale, users, metrics)) = found else {
        let locale = Rc::new(CalendarLocale::default());
        return Rc::new(move || locale.clone());
    };
    if users.get() == 0 {
        // Nobody reads it yet, so nobody need hear.
        locale.set_untracked(Some(Rc::new(metrics.calendar_locale())));
    }
    users.set(users.get() + 1);
    crate::reactive::on_cleanup(move || users.set(users.get() - 1));
    Rc::new(move || locale.get().unwrap_or_default())
}

/// Read the system's calendar locale again, if a mounted date picker
/// follows it: the pickers follow a different one in place. The signal is
/// set in any case: a clock or a time zone that was set comes with the same
/// report, and a calendar on screen looks at today again. Call it with the
/// core current and not borrowed.
pub(crate) fn refresh_calendar_locale() {
    let found = crate::runtime::with_current_host(|host, _, _| {
        let state = host.presentation();
        let locale = state.calendar_locale?;
        (state.calendar_locale_users.get() > 0).then(|| (locale, host.metrics()))
    });
    let Some((locale, metrics)) = found.flatten() else {
        return;
    };
    let now = metrics.calendar_locale();
    batch(|| locale.set(Some(Rc::new(now))));
}

/// Tracks the backend setting its metrics again, for what reads one that no
/// theme holds (a table's inset).
pub(crate) fn use_metrics_changes() -> impl Fn() + Clone + 'static {
    let changes =
        crate::runtime::with_current_host(|host, _, _| host.presentation().metrics_changes);
    let changes = changes.flatten();
    move || {
        if let Some(changes) = changes {
            changes.get();
        }
    }
}

/// The backend set its metrics. Call it with the core current and not
/// borrowed.
pub(crate) fn metrics_changed() {
    let changes =
        crate::runtime::with_current_host(|host, _, _| host.presentation().metrics_changes);
    if let Some(changes) = changes.flatten() {
        batch(|| changes.update(|n| *n += 1));
    }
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

/// Mark the batch being built with `animation`, unless the user asked for
/// reduced motion or it has no duration: the core then sends its
/// `Transaction` first in the batch, so every frame and prop change in the
/// batch animates with it. One animation per batch: a second, different
/// one is a bug in debug builds and is ignored otherwise (the first is
/// kept); the same one again (nested calls) is fine. Returns whether this
/// call set the mark, so a panicking closure can take it back.
pub(crate) fn mark_animation(host: &mut dyn PresentationHost, animation: Animation) -> bool {
    let reduce_motion = host
        .presentation()
        .environment
        .and_then(|env| env.try_get())
        .is_some_and(|env| env.reduce_motion);
    if reduce_motion || animation.duration_ms == 0 {
        return false;
    }
    let state = host.presentation();
    match state.batch_animation {
        None => {
            state.batch_animation = Some(animation);
            true
        }
        Some(marked) => {
            debug_assert!(
                marked == animation,
                "with_animation({animation:?}) in a batch already animated with {marked:?}: \
                 one animation per batch"
            );
            false
        }
    }
}

/// Take back the mark `mark_animation` set (its closure panicked).
pub(crate) fn unmark_animation(host: &mut dyn PresentationHost) {
    host.presentation().batch_animation = None;
}

/// The `Transaction` that opens a batch marked with `animation`.
pub(crate) fn transaction(animation: Animation) -> Mutation {
    Mutation::Transaction {
        duration_ms: animation.duration_ms,
        curve: animation.curve,
    }
}
