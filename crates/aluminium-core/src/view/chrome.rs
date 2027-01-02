//! Window chrome and app-level presentation (WS-1 Phase D): toolbars,
//! window insets, status items, the activation policy, reopen, and the
//! one-time warnings for features the backend lacks.
//!
//! A [`Toolbar`] is a description with closures, like a
//! [`MenuBar`](crate::MenuBar): the core lowers it to the protocol's
//! plain-data [`NativeToolbar`], allocating a [`ToolbarItemId`] per item
//! (never reused), and keeps the handlers. A backend without
//! [`Capabilities::toolbars`](crate::Capabilities::toolbars) gets the
//! toolbar composed from ordinary widgets at the top of the window instead.

use super::menu::{self, Menu, MenuOwner};
use super::presentation::{HostHandle, PresentationHost};
use super::value::{IntoReactive, Reactive};
use super::{Button, Column, Divider, Dyn, ElementBuilder, Row, Spacer, TextInput, View};
use crate::protocol::{
    AnnouncementPriority, Icon, MenuItemId, Mutation, NativeStatusItem, NativeToolbar,
    NativeToolbarItem, PointerButton, StatusItemId, ToolbarItemId, ToolbarPlacement, WindowId,
    WindowInsets,
};
use crate::reactive::{batch, create_scope, dispose_scope, effect, on_cleanup, Scope, Signal};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

// ---------------------------------------------------------------------------
// Builders

/// A window's toolbar, built by the closure given to
/// [`Window::toolbar`](crate::Window::toolbar).
#[derive(Default)]
pub struct Toolbar {
    pub(crate) items: Vec<ToolbarItem>,
    leading: Option<Leading>,
    overflow: crate::protocol::MenuPresentation,
}

/// What a toolbar's leading item is now, if there is one. Tracked.
type Leading = Rc<dyn Fn() -> Option<ToolbarItem>>;

impl Toolbar {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append an item.
    pub fn item(mut self, item: ToolbarItem) -> Self {
        self.items.push(item);
        self
    }

    /// A button ahead of the others that comes and goes by itself (Show
    /// Sidebar): `leading` is tracked, and when it changes the toolbar is
    /// not built again. The other items stay the ones they are, with a
    /// search field's text and focus.
    pub(crate) fn leading(mut self, leading: impl Fn() -> Option<ToolbarItem> + 'static) -> Self {
        self.leading = Some(Rc::new(leading));
        self
    }

    /// How the menu of the items that do not fit is drawn.
    /// [`MenuPresentation::Auto`](crate::MenuPresentation::Auto) by
    /// default: as [`App::menu_presentation`](crate::App::menu_presentation)
    /// says.
    pub fn overflow_presentation(
        mut self,
        presentation: crate::protocol::MenuPresentation,
    ) -> Self {
        self.overflow = presentation;
        self
    }
}

/// What a [`ToolbarItem`] is.
#[derive(Clone)]
pub(crate) enum ToolbarItemKind {
    Button,
    Search {
        placeholder: String,
        on_change: Option<Rc<dyn Fn(String)>>,
        /// The text the app writes into the field, when it does.
        text: Option<SearchText>,
        /// Focuses the field when the app asks.
        focus: Option<crate::runtime::FocusHandle>,
    },
    FlexibleSpace,
    Separator,
}

/// One item of a [`Toolbar`]: a button, a search field, a flexible space or
/// a separator.
pub struct ToolbarItem {
    pub(crate) title: String,
    pub(crate) icon: Option<Icon>,
    pub(crate) placement: ToolbarPlacement,
    pub(crate) kind: ToolbarItemKind,
    pub(crate) tooltip: String,
    pub(crate) enabled: Reactive<bool>,
    pub(crate) checked: Option<Reactive<bool>>,
    pub(crate) on_action: Option<Rc<dyn Fn()>>,
}

impl ToolbarItem {
    fn with_kind(title: String, kind: ToolbarItemKind) -> Self {
        Self {
            title,
            icon: None,
            placement: ToolbarPlacement::Primary,
            kind,
            tooltip: String::new(),
            enabled: Reactive::Static(true),
            checked: None,
            on_action: None,
        }
    }

    /// A button titled `title`. Give it an [`icon`](Self::icon) too: the
    /// platform shows the icon and uses the title as its label and
    /// accessible name.
    pub fn button(title: impl Into<String>) -> Self {
        Self::with_kind(title.into(), ToolbarItemKind::Button)
    }

    /// A search field showing `placeholder` while empty. Its text is
    /// reported to [`on_change`](Self::on_change).
    pub fn search(placeholder: impl Into<String>) -> Self {
        let mut item = Self::with_kind(
            String::new(),
            ToolbarItemKind::Search {
                placeholder: placeholder.into(),
                on_change: None,
                text: None,
                focus: None,
            },
        );
        item.placement = ToolbarPlacement::Search;
        item
    }

    /// The text a search field shows, written by the app: a `String`, a
    /// closure or a signal. With [`on_change`](Self::on_change) writing
    /// the same signal, the field and the signal stay in step both ways.
    /// Native toolbars need `Capabilities::toolbar_search_control` (the
    /// core warns once without it and only reports the field's text); a
    /// composed toolbar always has it. Ignored on other items.
    pub fn text(mut self, text: impl IntoReactive<String>) -> Self {
        if let ToolbarItemKind::Search { text: t, .. } = &mut self.kind {
            *t = Some(match text.into_reactive() {
                Reactive::Static(text) => Rc::new(move || text.clone()),
                Reactive::Dynamic(read) => read,
            });
        }
        self
    }

    /// Focus a search field through `handle` ([`FocusHandle::focus`]):
    /// Find (⌘F / Ctrl+F) moving to the toolbar's search. Native toolbars
    /// need `Capabilities::toolbar_search_control`, as for
    /// [`text`](Self::text). Ignored on other items.
    ///
    /// [`FocusHandle::focus`]: crate::runtime::FocusHandle::focus
    pub fn focus_handle(mut self, handle: &crate::runtime::FocusHandle) -> Self {
        if let ToolbarItemKind::Search { focus, .. } = &mut self.kind {
            *focus = Some(handle.clone());
        }
        self
    }

    /// Space that grows to push the items after it to the far edge.
    pub fn flexible_space() -> Self {
        Self::with_kind(String::new(), ToolbarItemKind::FlexibleSpace)
    }

    /// A visual separator between groups of items.
    pub fn separator() -> Self {
        Self::with_kind(String::new(), ToolbarItemKind::Separator)
    }

    /// The item's icon.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Where the platform places the item (see [`ToolbarPlacement`]).
    pub fn placement(mut self, placement: ToolbarPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// A tooltip, also the item's accessibility help.
    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = tooltip.into();
        self
    }

    /// Whether the item can be used. Takes a `bool`, a closure or a
    /// signal; a disabled item's handlers never run.
    pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
        self.enabled = enabled.into_reactive();
        self
    }

    /// Make the button a toggle, shown pressed while `checked` is true.
    pub fn checked(mut self, checked: impl IntoReactive<bool>) -> Self {
        self.checked = Some(checked.into_reactive());
        self
    }

    /// Run `f` when the button is clicked.
    pub fn on_action(mut self, f: impl Fn() + 'static) -> Self {
        self.on_action = Some(Rc::new(f));
        self
    }

    /// Run `f` with a search field's text whenever it changes. Ignored on
    /// other items.
    pub fn on_change(mut self, f: impl Fn(String) + 'static) -> Self {
        if let ToolbarItemKind::Search { on_change, .. } = &mut self.kind {
            *on_change = Some(Rc::new(f));
        }
        self
    }
}

/// A status item (a menu-bar extra on macOS, a tray icon on Windows and
/// Linux), built by the closure given to
/// [`App::status_item`](crate::App::status_item). The closure runs in an
/// effect: when a signal it reads changes, the item is rebuilt.
pub struct StatusItem {
    pub(crate) title: String,
    pub(crate) tooltip: String,
    pub(crate) icon: Option<Icon>,
    pub(crate) menu: Option<Menu>,
    pub(crate) on_click: Option<Rc<dyn Fn(PointerButton)>>,
}

impl StatusItem {
    /// A status item showing `title` (shown next to the icon, or alone).
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            tooltip: String::new(),
            icon: None,
            menu: None,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = tooltip.into();
        self
    }

    /// The menu shown when the item is clicked. With a menu, a primary
    /// click opens it and is not reported to [`on_click`](Self::on_click).
    pub fn menu(mut self, menu: Menu) -> Self {
        self.menu = Some(menu);
        self
    }

    /// Run `f` with the button when the item is clicked.
    pub fn on_click(mut self, f: impl Fn(PointerButton) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

// ---------------------------------------------------------------------------
// State

/// The core's record of a toolbar item: one on the window's toolbar, or
/// one of the toolbar an open overflow menu showed, since replaced
/// ([`OpenOverflow`]).
struct ToolbarEntry {
    window: WindowId,
    /// Current `(enabled, checked)`, updated by the item's effect.
    state: Rc<Cell<(bool, Option<bool>)>>,
    /// Whether the item was enabled when the window's overflow menu
    /// opened: an open menu is a snapshot, so a choice from it runs if
    /// the item was, as a menu item's does (`RegisteredItem::may_run`).
    enabled_at_open: bool,
    /// The item belongs to a toolbar since replaced.
    retired: bool,
    on_action: Option<Rc<dyn Fn()>>,
    on_change: Option<Rc<dyn Fn(String)>>,
    /// A search field's text as the backend last has it (reported or
    /// written), so the app's write of the same text is not sent back.
    search_text: Option<Rc<RefCell<String>>>,
}

struct StatusEntry {
    on_click: Option<Rc<dyn Fn(PointerButton)>>,
    /// Its tooltip, or else its title: the name of its popover's window.
    name: String,
}

/// Chrome state kept in [`PresentationState`](super::presentation::PresentationState).
#[derive(Default)]
pub(crate) struct ChromeState {
    /// Each window's insets as last reported (absent: zero). Created in the
    /// app scope by `init_app`.
    pub(crate) insets: Option<Signal<HashMap<WindowId, WindowInsets>>>,
    next_toolbar_item: Rc<Cell<u64>>,
    toolbar_items: HashMap<ToolbarItemId, ToolbarEntry>,
    /// Each window whose overflow menu is open (`ToolbarOverflowShown`).
    open_overflows: HashMap<WindowId, OpenOverflow>,
    next_status_item: u64,
    status_items: HashMap<StatusItemId, StatusEntry>,
    /// An item of the menu each status item last showed the user
    /// (`Event::StatusMenuShown`).
    shown_status_menus: HashMap<StatusItemId, MenuItemId>,
    /// How many batches were finished.
    pub(crate) batches: u64,
    reopen: Option<Rc<dyn Fn(bool)>>,
    /// Capabilities already warned about.
    warned: HashSet<&'static str>,
    /// Each open window's overlay layer node.
    pub(crate) overlay_layers: HashMap<WindowId, crate::runtime::tree::NodeId>,
    /// Shown overlays, and closed ones whose empty hosts are not swept yet.
    pub(crate) overlays: Vec<crate::runtime::overlay::OverlayRecord>,
    /// Flyouts whose control an ancestor's rebuild took away in this batch,
    /// which what closes them at its end holds.
    pub(crate) left_open: Vec<std::rc::Weak<crate::runtime::overlay::LeftOpen>>,
    /// The modal overlays closed in this batch that have a focus to give.
    pub(crate) returning: Vec<crate::runtime::modal_focus::Returning>,
    /// How popovers closed in this batch give the focus back, if what was
    /// asked for before cannot take it.
    pub(crate) refocus: Vec<Rc<dyn Fn()>>,
    /// The dialogs and popovers that came and went.
    pub(crate) surfaces: Rc<Cell<crate::runtime::SurfaceCounts>>,
}

impl ChromeState {
    /// Everything to tear down at shutdown, keeping the id counters.
    pub(crate) fn take_for_shutdown(&mut self) -> ChromeState {
        ChromeState {
            insets: self.insets.take(),
            next_toolbar_item: self.next_toolbar_item.clone(),
            toolbar_items: std::mem::take(&mut self.toolbar_items),
            open_overflows: std::mem::take(&mut self.open_overflows),
            next_status_item: self.next_status_item,
            status_items: std::mem::take(&mut self.status_items),
            shown_status_menus: std::mem::take(&mut self.shown_status_menus),
            batches: self.batches,
            reopen: self.reopen.take(),
            warned: self.warned.clone(),
            overlay_layers: std::mem::take(&mut self.overlay_layers),
            overlays: std::mem::take(&mut self.overlays),
            left_open: std::mem::take(&mut self.left_open),
            returning: Vec::new(),
            refocus: std::mem::take(&mut self.refocus),
            surfaces: self.surfaces.clone(),
        }
    }

    /// Whether `item` is on a window's toolbar now, and enabled.
    pub(crate) fn toolbar_item_enabled(&self, item: ToolbarItemId) -> bool {
        let entry = self.toolbar_items.get(&item);
        entry.is_some_and(|e| !e.retired && e.state.get().0)
    }

    /// The menu with `item` is the one the user sees on status item `id`.
    pub(crate) fn status_menu_shown(&mut self, id: StatusItemId, item: MenuItemId) {
        if self.status_items.contains_key(&id) {
            self.shown_status_menus.insert(id, item);
        }
    }

    pub(crate) fn set_reopen(&mut self, reopen: Option<Rc<dyn Fn(bool)>>) {
        self.reopen = reopen;
    }

    /// Every item of `window`'s toolbars, the replaced ones too: the
    /// window is going.
    /// The scope of the toolbar an open overflow menu showed, if it was
    /// replaced (the window is going: its scope takes this one).
    fn unregister_toolbar(&mut self, window: WindowId) -> (Vec<ToolbarEntry>, Option<Scope>) {
        let pinned = self
            .open_overflows
            .remove(&window)
            .and_then(|open| open.pinned);
        let gone = self
            .toolbar_items
            .extract_if(|_, e| e.window == window)
            .map(|(_, e)| e)
            .collect();
        (gone, pinned)
    }

    /// `item` leaves its toolbar, whose other items stay. An open overflow
    /// menu that shows it may still run it, so it is kept until that closes.
    fn retire_item(&mut self, window: WindowId, item: ToolbarItemId) -> Option<ToolbarEntry> {
        if let Some(open) = self.open_overflows.get_mut(&window) {
            open.replaced = true;
            self.toolbar_items.get_mut(&item)?.retired = true;
            return None;
        }
        self.toolbar_items.remove(&item)
    }

    /// `window`'s toolbar, built in `scope`, is being replaced. While its
    /// overflow menu is open the first replaced toolbar is the one the
    /// menu shows: it is kept, items and scope, until the menu closes.
    /// Any other replaced toolbar goes now: its items are handed back, and
    /// its scope, to dispose.
    fn retire_toolbar(
        &mut self,
        window: WindowId,
        scope: Option<Scope>,
    ) -> (Vec<ToolbarEntry>, Option<Scope>) {
        if let Some(open) = self.open_overflows.get_mut(&window) {
            if open.pinned.is_none() {
                for entry in self.toolbar_items.values_mut() {
                    if entry.window == window && !entry.retired {
                        entry.retired = true;
                    }
                }
                open.pinned = scope;
                open.replaced = true;
                return (Vec::new(), None);
            }
        }
        let gone = self
            .toolbar_items
            .extract_if(|_, e| e.window == window && !e.retired)
            .map(|(_, e)| e)
            .collect();
        (gone, scope)
    }
}

/// Warn once per capability, in debug builds, that the app used a feature
/// the backend lacks (`what`), instead of the backend reporting an
/// unhandled mutation. Returns whether the capability is there.
pub(crate) fn require(
    host: &mut dyn PresentationHost,
    supported: bool,
    capability: &'static str,
    what: &str,
) -> bool {
    if !supported && host.presentation().chrome.warned.insert(capability) && cfg!(debug_assertions)
    {
        eprintln!(
            "aluminium: {what} needs `Capabilities::{capability}`, which this backend does not \
             declare; it is left out"
        );
    }
    supported
}

/// Whether the backend of the core building (or handling an event) on this
/// thread has the capability `has` reads, warning once when it does not.
/// `true` outside a core, where nothing will be sent.
pub(crate) fn supports(
    has: fn(&crate::protocol::Capabilities) -> bool,
    capability: &'static str,
    what: &str,
) -> bool {
    crate::runtime::with_current_host(|host, _, _| {
        let supported = has(&host.capabilities());
        require(host, supported, capability, what)
    })
    .unwrap_or(true)
}

// ---------------------------------------------------------------------------
// Window insets

/// Answer a `WindowInsetsChanged`: the signal to update, outside the core
/// borrow.
pub(crate) fn insets_signal(
    host: &mut dyn PresentationHost,
) -> Option<Signal<HashMap<WindowId, WindowInsets>>> {
    host.presentation().chrome.insets
}

/// The current window's insets: how far its content must stay from the
/// top, leading and trailing edges to clear the title bar and window
/// controls drawn over a [`WindowStyle::FullSizeContent`] window. Zero for
/// other windows and on backends without
/// [`Capabilities::window_insets`](crate::Capabilities::window_insets).
/// Reading it inside a closure (a reactive prop, [`SafeArea`]) tracks it.
///
/// [`WindowStyle::FullSizeContent`]: crate::WindowStyle::FullSizeContent
pub fn use_window_insets() -> WindowInsets {
    let found =
        crate::runtime::with_current_host(|host, window, _| Some((insets_signal(host)?, window?)))
            .flatten();
    match found {
        Some((signal, window)) => signal
            .try_with(|map| map.get(&window).copied())
            .ok()
            .flatten()
            .unwrap_or(WindowInsets::ZERO),
        None => WindowInsets::ZERO,
    }
}

/// A container whose content keeps clear of the window's title bar and
/// controls: it pads its child by [`use_window_insets`], and moves the
/// child (keeping its widgets and state) when the insets change.
pub struct SafeArea;

impl SafeArea {
    /// Pad `child` by the current window's insets. The container grows to
    /// fill the window like any root view.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(child: impl Into<View>) -> Column {
        let insets = crate::runtime::with_current_host(|host, window, _| {
            Some((insets_signal(host)?, window?))
        })
        .flatten();
        let mut column = Column::new().grow().child(child);
        if let Some((signal, window)) = insets {
            column.el_mut().interaction.restyle = Some(Rc::new(move |style| {
                let insets = signal
                    .with(|map| map.get(&window).copied())
                    .unwrap_or(WindowInsets::ZERO);
                style.padding.top += insets.top;
                style.padding.left += insets.leading;
                style.padding.right += insets.trailing;
            }));
        }
        column
    }
}

// ---------------------------------------------------------------------------
// Toolbars

/// Install `window`'s toolbar in the current scope (the window's): its
/// builder runs in an effect, so a signal it reads rebuilds the whole
/// toolbar (new item ids, one `SetToolbar`), while each item's reactive
/// enabled and checked state is its own effect and updates with
/// `SetToolbarItemState`. Without the capability nothing is sent: the
/// window's content shows [`fallback_toolbar`] instead.
pub(crate) fn install_toolbar(
    handle: HostHandle,
    window: WindowId,
    builder: Rc<dyn Fn() -> Toolbar>,
) {
    let (mut supported, mut control) = (false, false);
    handle(&mut |host| {
        let has = host.capabilities().toolbars;
        supported = require(host, has, "toolbars", "a window toolbar");
        control = host.capabilities().toolbar_search_control;
    });
    if !supported {
        return;
    }
    let current: Rc<RefCell<Option<Scope>>> = Rc::new(RefCell::new(None));
    // Counts the toolbars built: the scope of one that was replaced may be
    // kept for an open overflow menu, and its leading item says no more.
    let latest = Rc::new(Cell::new(0u64));
    {
        let handle = handle.clone();
        let current = current.clone();
        on_cleanup(move || {
            let mut pinned = None;
            handle(&mut |host| {
                let (gone, scope) = host.presentation().chrome.unregister_toolbar(window);
                host.presentation().park(gone);
                pinned = scope;
            });
            for old in [current.borrow_mut().take(), pinned].into_iter().flatten() {
                dispose_scope(old);
            }
        });
    }
    effect(move || {
        // Kept here unless the chrome state takes it (no host: disposed).
        let mut dispose = current.borrow_mut().take();
        let mut ids = None;
        handle(&mut |host| {
            let (gone, scope) = host
                .presentation()
                .chrome
                .retire_toolbar(window, dispose.take());
            host.presentation().park(gone);
            dispose = scope;
            ids = Some(host.presentation().chrome.next_toolbar_item.clone());
        });
        // A replaced toolbar's scope goes once nothing can choose its items
        // (an open overflow menu keeps it): a handler may read its signals.
        if let Some(old) = dispose {
            dispose_scope(old);
        }
        let Some(ids) = ids else {
            return;
        };
        latest.set(latest.get() + 1);
        let (scope, (native, mut entries, texts)) = create_scope(|| {
            let mut toolbar = builder();
            let leading = toolbar.leading.take();
            let mut entries = Vec::new();
            let mut texts = SearchTexts::default();
            let into = &mut (&mut entries, &mut texts);
            let mut native = NativeToolbar::new(Vec::new());
            native.overflow = toolbar.overflow;
            for item in toolbar.items {
                let item = lower_item(item, (window, control), &ids, &handle, into);
                native.items.push(item);
            }
            if let Some(leading) = leading {
                let (latest, this) = (latest.clone(), latest.get());
                follow_leading(
                    leading,
                    &mut native,
                    (window, &ids, &handle),
                    move || latest.get() == this,
                    &mut entries,
                );
            }
            (native, entries, texts)
        });
        *current.borrow_mut() = Some(scope);
        let mut sent = false;
        handle(&mut |host| {
            if !host.window_is_open(window) {
                return;
            }
            sent = true;
            host.presentation()
                .chrome
                .toolbar_items
                .extend(entries.drain(..));
            host.emit(Mutation::SetToolbar {
                window,
                toolbar: Some(native.clone()),
            });
            // Search fields that start with text.
            for (item, text) in &texts.texts {
                host.emit(Mutation::SetToolbarSearchText {
                    window,
                    item: *item,
                    text: text.clone(),
                });
            }
        });
        // Focus handles attach once their field is on the backend's
        // toolbar, so a request made before (pending) follows `SetToolbar`.
        if sent {
            for (focus, item) in texts.focuses {
                let early = focus.take_early();
                let ask = handle.clone();
                focus.set_action(Some(Rc::new(move || {
                    ask(&mut |host| host.focus_toolbar_item(window, item, None))
                })));
                if early.is_some() {
                    handle(&mut |host| host.focus_toolbar_item(window, item, early));
                }
            }
        }
    });
}

/// The text the app writes into a search field.
type SearchText = Rc<dyn Fn() -> String>;

/// What a toolbar's search fields start with, sent after the toolbar:
/// their text, and the focus handles to attach.
#[derive(Default)]
struct SearchTexts {
    texts: Vec<(ToolbarItemId, String)>,
    focuses: Vec<(crate::runtime::FocusHandle, ToolbarItemId)>,
}

/// A search field's app-written text: sent now and whenever it changes
/// (unless the backend already shows it), and focus requests through its
/// handle, where the backend declares `toolbar_search_control`; a warning
/// once where it does not.
fn control_search_field(
    (window, id): (WindowId, ToolbarItemId),
    control: bool,
    handle: &HostHandle,
    (text, focus): (Option<SearchText>, Option<crate::runtime::FocusHandle>),
    initial: &mut SearchTexts,
) -> Option<Rc<RefCell<String>>> {
    if text.is_none() && focus.is_none() {
        return None;
    }
    if !control {
        handle(&mut |host| {
            require(
                host,
                false,
                "toolbar_search_control",
                "writing or focusing a toolbar search field",
            );
        });
        return None;
    }
    let shown: Rc<RefCell<String>> = Rc::default();
    if let Some(read) = text {
        // The effect's first run (now) records the starting text, sent
        // after the toolbar; later runs send what the app writes.
        let started = Rc::new(Cell::new(false));
        {
            let (shown, handle, started) = (shown.clone(), handle.clone(), started.clone());
            effect(move || {
                let now = read();
                if *shown.borrow() == now {
                    return;
                }
                shown.replace(now.clone());
                if started.get() {
                    handle(&mut |host| {
                        host.emit(Mutation::SetToolbarSearchText {
                            window,
                            item: id,
                            text: now.clone(),
                        })
                    });
                }
            });
        }
        started.set(true);
        let text = shown.borrow().clone();
        if !text.is_empty() {
            initial.texts.push((id, text));
        }
    }
    if let Some(focus) = focus {
        initial.focuses.push((focus.clone(), id));
        on_cleanup(move || focus.set_action(None));
    }
    Some(shown)
}

fn read_bool(r: &Reactive<bool>) -> bool {
    match r {
        Reactive::Static(v) => *v,
        Reactive::Dynamic(f) => f(),
    }
}

/// Lower one item: what the backend gets, and into `entries` what the core
/// keeps of it.
fn lower_item(
    item: ToolbarItem,
    (window, control): (WindowId, bool),
    ids: &Rc<Cell<u64>>,
    handle: &HostHandle,
    (entries, texts): &mut (&mut Vec<(ToolbarItemId, ToolbarEntry)>, &mut SearchTexts),
) -> NativeToolbarItem {
    ids.set(ids.get() + 1);
    let id = ToolbarItemId(ids.get());
    let ToolbarItem {
        title,
        icon,
        placement,
        kind,
        tooltip,
        enabled,
        checked,
        on_action,
    } = item;
    let state = Rc::new(Cell::new((true, None)));
    let reactive =
        matches!(enabled, Reactive::Dynamic(_)) || matches!(checked, Some(Reactive::Dynamic(_)));
    let read = move |e: &Reactive<bool>, c: &Option<Reactive<bool>>| {
        (read_bool(e), c.as_ref().map(read_bool))
    };
    if reactive {
        let state = state.clone();
        let handle = handle.clone();
        let first = Cell::new(true);
        effect(move || {
            let now = read(&enabled, &checked);
            let before = state.replace(now);
            if !first.replace(false) && before != now {
                handle(&mut |host| {
                    host.emit(Mutation::SetToolbarItemState {
                        window,
                        item: id,
                        enabled: now.0,
                        checked: now.1,
                    })
                });
            }
        });
    } else {
        state.set(read(&enabled, &checked));
    }
    let (now_enabled, now_checked) = state.get();
    let mut out = NativeToolbarItem::new(id, title);
    out.icon = icon;
    out.placement = placement;
    out.tooltip = tooltip;
    out.enabled = now_enabled;
    out.checked = now_checked;
    let (mut on_change, mut search_text) = (None, None);
    out.kind = match kind {
        ToolbarItemKind::Button => crate::protocol::ToolbarItemKind::Button,
        ToolbarItemKind::Search {
            placeholder,
            on_change: change,
            text,
            focus,
        } => {
            on_change = change;
            search_text = control_search_field((window, id), control, handle, (text, focus), texts);
            crate::protocol::ToolbarItemKind::Search { placeholder }
        }
        ToolbarItemKind::FlexibleSpace => crate::protocol::ToolbarItemKind::FlexibleSpace,
        ToolbarItemKind::Separator => crate::protocol::ToolbarItemKind::Separator,
    };
    entries.push((
        id,
        ToolbarEntry {
            window,
            state,
            enabled_at_open: false,
            retired: false,
            on_action,
            on_change,
            search_text,
        },
    ));
    out
}

/// Put a toolbar's leading item into `native` and `entries`, the toolbar
/// about to be sent, and send that again whenever the item alone changes:
/// with the ids of its other items, which stay the ones they are
/// (`Mutation::SetToolbar`). An id is so repeated only for a copy of its own
/// item, whose kind and placement are the same; every item that is lowered,
/// the leading one each time too, has a new one. `is_latest`: the toolbar is
/// still the window's.
fn follow_leading(
    leading: Leading,
    native: &mut NativeToolbar,
    (window, ids, handle): (WindowId, &Rc<Cell<u64>>, &HostHandle),
    is_latest: impl Fn() -> bool + 'static,
    entries: &mut Vec<(ToolbarItemId, ToolbarEntry)>,
) {
    let lower = {
        let (ids, handle) = (ids.clone(), handle.clone());
        move || {
            let item = leading()?;
            debug_assert!(matches!(item.enabled, Reactive::Static(_)) && item.checked.is_none());
            let mut entries = Vec::new();
            let mut texts = SearchTexts::default();
            let into = &mut (&mut entries, &mut texts);
            let item = lower_item(item, (window, false), &ids, &handle, into);
            Some((item, entries.pop()?.1))
        }
    };
    let others = native.clone();
    let first = Rc::new(RefCell::new(None));
    let handle = handle.clone();
    let starting = RefCell::new(Some(first.clone()));
    let shown = Cell::new(None);
    effect(move || {
        let mut now = lower();
        let id = now.as_ref().map(|(item, _)| item.id);
        if let Some(first) = starting.borrow_mut().take() {
            shown.set(id);
            first.replace(now);
            return;
        }
        if !is_latest() || (shown.get().is_none() && id.is_none()) {
            return;
        }
        handle(&mut |host| {
            if !host.window_is_open(window) {
                return;
            }
            let chrome = &mut host.presentation().chrome;
            let gone = shown.take().and_then(|old| chrome.retire_item(window, old));
            let mut toolbar = others.clone();
            for item in &mut toolbar.items {
                if let Some(entry) = chrome.toolbar_items.get(&item.id) {
                    (item.enabled, item.checked) = entry.state.get();
                }
            }
            if let Some((item, entry)) = now.take() {
                shown.set(Some(item.id));
                chrome.toolbar_items.insert(item.id, entry);
                toolbar.items.insert(0, item);
            }
            host.presentation().park(gone);
            host.emit(Mutation::SetToolbar {
                window,
                toolbar: Some(toolbar),
            });
        });
    });
    if let Some((item, entry)) = first.take() {
        entries.push((item.id, entry));
        native.items.insert(0, item);
    }
}

/// A window's open overflow menu (`ToolbarOverflowShown`): a snapshot,
/// which the backend keeps on screen however the app rebuilds the toolbar
/// meanwhile, and reports a choice from by the id it showed. The toolbar
/// it showed is kept, its items' handlers and the reactive scope its
/// builder ran in, until the menu closes; toolbars built and replaced
/// while it is open were never shown in it and go at once.
#[derive(Default)]
struct OpenOverflow {
    /// The scope of the toolbar the menu showed, once replaced.
    pinned: Option<Scope>,
    /// The toolbar the menu showed has been replaced, or its leading item.
    replaced: bool,
}

/// Answer a `ToolbarOverflowShown`. Opening snapshots which items the
/// menu shows enabled; closing lets go of the toolbar it showed if the
/// app has replaced it.
pub(crate) fn toolbar_overflow_shown(handle: &HostHandle, window: WindowId, open: bool) {
    let mut dispose = None;
    handle(&mut |host| {
        let chrome = &mut host.presentation().chrome;
        if open {
            if chrome.open_overflows.contains_key(&window) {
                return;
            }
            chrome
                .open_overflows
                .insert(window, OpenOverflow::default());
            for entry in chrome.toolbar_items.values_mut() {
                if entry.window == window && !entry.retired {
                    entry.enabled_at_open = entry.state.get().0;
                }
            }
            return;
        }
        let Some(closed) = chrome.open_overflows.remove(&window) else {
            return;
        };
        if closed.replaced {
            let gone: Vec<ToolbarEntry> = chrome
                .toolbar_items
                .extract_if(|_, e| e.window == window && e.retired)
                .map(|(_, e)| e)
                .collect();
            host.presentation().park(gone);
        }
        dispose = closed.pinned;
    });
    if let Some(scope) = dispose {
        dispose_scope(scope);
    }
}

/// Answer a `ToolbarAction`: run the button's handler, in a window still
/// open. The backend reports the item a click or an open overflow menu
/// showed. A click runs an item of the toolbar as it is, enabled; an open
/// menu is a snapshot, so the rule for a choice from it is a menu item's:
/// the item runs if it was enabled when the menu opened, though disabled
/// since or on a toolbar since replaced ([`OpenOverflow`]).
pub(crate) fn toolbar_action(handle: &HostHandle, item: ToolbarItemId) {
    let mut run = None;
    handle(&mut |host| {
        let chrome = &host.presentation().chrome;
        let Some(entry) = chrome.toolbar_items.get(&item) else {
            return;
        };
        let live = !entry.retired && entry.state.get().0;
        let from_menu = chrome.open_overflows.contains_key(&entry.window) && entry.enabled_at_open;
        let (window, handler) = (entry.window, entry.on_action.clone());
        if (live || from_menu) && host.window_is_open(window) {
            run = handler;
        }
    });
    if let Some(handler) = run {
        batch(|| handler());
    }
}

/// Answer a `ToolbarSearchChanged`: report the text to a live search field's
/// handler, though the item is disabled by now: `enabled` decides whether
/// the field takes input, not whether what it took is reported (an input
/// method may finish after the app disabled the item). One that names another
/// window than the item's is dropped.
pub(crate) fn toolbar_search(
    handle: &HostHandle,
    window: WindowId,
    item: ToolbarItemId,
    text: String,
) {
    let mut run = None;
    handle(&mut |host| {
        let entries = &host.presentation().chrome.toolbar_items;
        let Some(entry) = entries.get(&item).filter(|e| e.window == window) else {
            return;
        };
        if let Some(shown) = &entry.search_text {
            // What the field shows now: the app writing it back is not
            // sent again.
            shown.replace(text.clone());
        }
        if !entry.retired {
            run = entry.on_change.clone();
        }
    });
    if let Some(handler) = run {
        batch(|| handler(text));
    }
}

/// The toolbar composed from ordinary widgets, for a backend without
/// `Capabilities::toolbars`: a row of buttons and search fields at the top
/// of the window, rebuilt when the builder's signals change. Items keep
/// their placement (navigation at the leading edge, principal items in
/// the centre, the rest at the trailing edge with search last) and their
/// enabled and checked state (a checked item is drawn prominent and
/// marked selected).
pub(crate) fn fallback_toolbar(builder: Rc<dyn Fn() -> Toolbar>) -> View {
    Dyn::new(move || {
        let toolbar = builder();
        // The main commands lead the Windows command bar and trail
        // elsewhere (`ToolbarPlacement::Primary`).
        let primary_leads =
            crate::theme::use_theme().with(|t| t.idiom.platform == crate::theme::Platform::Windows);
        let (mut leading, mut main, mut centre, mut trailing, mut search) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let leads = toolbar.leading.and_then(|leading| leading());
        for item in leads.into_iter().chain(toolbar.items) {
            let placement = item.placement;
            // Windows draws its command bar's buttons subtle (Fluent):
            // borderless until hovered, like its icon buttons.
            let view = fallback_item(item, primary_leads);
            match placement {
                ToolbarPlacement::Navigation => leading.push(view),
                ToolbarPlacement::Primary if primary_leads => main.push(view),
                ToolbarPlacement::Principal => centre.push(view),
                ToolbarPlacement::Search => search.push(view),
                _ => trailing.push(view),
            }
        }
        // Two equal halves either side of the centre, so it sits in the
        // middle of the window whenever it fits.
        let half = |row: Row| {
            let mut row = row.gap(8.0).grow().min_width(0.0);
            row.el_mut().style.flex_basis = crate::style::Dim::Px(0.0);
            row
        };
        let mut start = half(Row::new());
        for view in leading.into_iter().chain(main) {
            start = start.child(view);
        }
        let mut middle = Row::new().gap(8.0);
        for view in centre {
            middle = middle.child(view);
        }
        let mut end = half(Row::new()).justify(crate::style::Justify::End);
        for view in trailing.into_iter().chain(search) {
            end = end.child(view);
        }
        Row::new()
            .gap(8.0)
            .padding(8.0)
            .child(start)
            .child(middle)
            .child(end)
            .into()
    })
    .into()
}

/// A composed toolbar button with an icon: the icon alone, as native
/// toolbars show it, with the title as its accessible name and tooltip
/// (the item's tooltip if it has one).
fn fallback_icon_item(item: ToolbarItem, icon: crate::protocol::Icon) -> View {
    let tooltip = if item.tooltip.is_empty() {
        item.title.clone()
    } else {
        item.tooltip.clone()
    };
    fallback_subtle_item(item, crate::view::icons::icon(icon).into(), tooltip)
}

/// A composed toolbar button drawn subtle, in the theme's toolbar item
/// style: no border or fill at rest, the subtle fill under the pointer and
/// while pressed, and a checked item (a choice's selected segment) in the
/// selected state. `content` is its icon or its title; its title is its
/// accessible name.
fn fallback_subtle_item(item: ToolbarItem, content: View, tooltip: String) -> View {
    use crate::theme::ControlState;
    let enabled: Rc<dyn Fn() -> bool> = match item.enabled {
        Reactive::Static(value) => Rc::new(move || value),
        Reactive::Dynamic(f) => f,
    };
    let checked: Rc<dyn Fn() -> bool> = match item.checked {
        None => Rc::new(|| false),
        Some(Reactive::Static(value)) => Rc::new(move || value),
        Some(Reactive::Dynamic(f)) => f,
    };
    let (hovered, pressed) = (
        crate::reactive::signal(false),
        crate::reactive::signal(false),
    );
    // At least the idiom's minimum hit target, its content centred.
    let target = crate::theme::use_theme().with(|t| t.layout.min_hit_target);
    let mut surface = crate::view::Surface::new()
        .a11y_role(crate::protocol::AccessibilityRole::Button)
        .a11y_label(item.title)
        .padding(crate::theme::Space::Xxs)
        .min_width(target)
        .min_height(target)
        .align(crate::style::Align::Center)
        .justify(crate::style::Justify::Center)
        .on_hover(move |inside| hovered.set(inside))
        .on_pointer(move |event| match event.phase {
            crate::protocol::PointerPhase::Down => pressed.set(true),
            crate::protocol::PointerPhase::Up | crate::protocol::PointerPhase::Cancel => {
                pressed.set(false)
            }
            _ => {}
        })
        .child(content);
    if !tooltip.is_empty() {
        surface = surface.tooltip(tooltip);
    }
    {
        let (on, checked) = (enabled.clone(), checked.clone());
        surface = surface.a11y_selected(move || checked());
        surface.el_mut().push_dyn_prop(
            crate::protocol::Prop::Enabled(true),
            Rc::new(move || crate::protocol::Prop::Enabled(on())),
        );
    }
    if let Some(f) = item.on_action {
        let on = enabled.clone();
        surface = surface.on_click(move || {
            if on() {
                f()
            }
        });
    }
    let state = move || {
        if !enabled() {
            ControlState::Disabled
        } else if pressed.get() {
            ControlState::Pressed
        } else if checked() {
            ControlState::Selected
        } else if hovered.get() {
            ControlState::Hover
        } else {
            ControlState::Rest
        }
    };
    crate::components::content::paint_component_in(surface, |c| c.toolbar_item, state)
        .polish_tag(FALLBACK_TOOLBAR_ITEM)
        .into()
}

/// One composed toolbar item.
/// The polish tag of a button the composed toolbar made from a toolbar
/// item, so assertions can tell it from a content button.
pub(crate) const FALLBACK_TOOLBAR_ITEM: &str = "toolbar.fallback.item";

fn fallback_item(item: ToolbarItem, subtle: bool) -> View {
    if let (ToolbarItemKind::Button, Some(icon)) = (&item.kind, item.icon) {
        return fallback_icon_item(item, icon);
    }
    if subtle && matches!(item.kind, ToolbarItemKind::Button) {
        // The title in the item's foreground: the label colour, dimmed
        // while disabled.
        let on: Rc<dyn Fn() -> bool> = match &item.enabled {
            Reactive::Static(value) => {
                let value = *value;
                Rc::new(move || value)
            }
            Reactive::Dynamic(f) => f.clone(),
        };
        let title = crate::view::Text::new(item.title.clone()).dynamic_color(move || {
            if on() {
                crate::theme::ColorToken::Label
            } else {
                crate::theme::ColorToken::TertiaryLabel
            }
        });
        let tooltip = item.tooltip.clone();
        return fallback_subtle_item(item, title.into(), tooltip);
    }
    let enabled = item.enabled;
    match item.kind {
        ToolbarItemKind::Button => {
            let (title, tooltip, on_action) = (item.title, item.tooltip, item.on_action);
            let enabled: Rc<dyn Fn() -> bool> = match enabled {
                Reactive::Static(value) => Rc::new(move || value),
                Reactive::Dynamic(f) => f,
            };
            let make = move |checked: bool| {
                let enabled = enabled.clone();
                let mut button = Button::new(title.clone()).enabled(move || enabled());
                if checked {
                    button = button.button_style(crate::protocol::ButtonStyle::Prominent);
                }
                if let Some(f) = on_action.clone() {
                    button = button.on_click(move || f());
                }
                if !tooltip.is_empty() {
                    button = button.tooltip(tooltip.clone());
                }
                button
                    .a11y_selected(checked)
                    .polish_tag(FALLBACK_TOOLBAR_ITEM)
            };
            match item.checked {
                None => View::from(make(false)),
                Some(Reactive::Static(checked)) => View::from(make(checked)),
                Some(Reactive::Dynamic(checked)) => {
                    Dyn::new(move || View::from(make(checked()))).into()
                }
            }
        }
        ToolbarItemKind::Search {
            placeholder,
            on_change,
            text,
            focus,
        } => {
            let mut input = TextInput::new()
                .placeholder(placeholder)
                .enabled(enabled)
                .width(180.0);
            if let Some(read) = text {
                input = input.text(move || read());
            }
            if let Some(focus) = focus {
                input = input.focus_handle(&focus);
            }
            if let Some(f) = on_change {
                input = input.on_input(move |text| f(text));
            }
            View::from(input)
        }
        ToolbarItemKind::FlexibleSpace => View::from(Spacer::new()),
        ToolbarItemKind::Separator => View::from(Divider::new()),
    }
}

// ---------------------------------------------------------------------------
// Status items, activation policy, reopen

/// A status menu that was sent: the scope and the item ids of its build,
/// and the batch it was sent in.
type StatusMenuGeneration = (Scope, Vec<MenuItemId>, u64);

/// How many earlier menus of a status item, besides the one the user was
/// last shown, keep their items' handlers after a rebuild (see
/// [`install_status_items`]).
pub(crate) const RETAINED_STATUS_MENUS: usize = 32;

/// Install the app's status items in the app scope: each builder runs in an
/// effect and its item is sent with `SetStatusItem`, reusing its id on a
/// rebuild. Its menu's items are registered like the menu bar's.
///
/// A rebuilt menu's items have new ids, as every menu's do, but the items
/// of the menus it replaces stay registered, handlers and all, for the
/// last [`RETAINED_STATUS_MENUS`] menus: a backend that keeps an open menu
/// on screen until it closes (the contract asks it to) reports a choice
/// from it by the old id, and the core runs the item the user saw. The
/// oldest menu's items go, and its scope is disposed, once that many newer
/// ones have been sent.
///
/// The menu the backend last reported as shown (`StatusMenuShown`) does not
/// go by age: it is kept until another is shown, so the command the user
/// looks at works however long the menu stays open. The others are kept for
/// choices on their way from a tray host in another process. No menu goes
/// in the batch that sends it: the backend may put it on screen, and report
/// so, only after applying that.
pub(crate) fn install_status_items(
    handle: HostHandle,
    app_scope: Scope,
    builders: Vec<Rc<dyn Fn() -> StatusItem>>,
) {
    if builders.is_empty() {
        return;
    }
    let mut supported = false;
    handle(&mut |host| {
        let has = host.capabilities().status_items;
        supported = require(host, has, "status_items", "a status item");
    });
    if !supported {
        return;
    }
    // As for the menu bar: the core is current for every rebuild.
    let context = crate::runtime::core_context();
    crate::reactive::run_in_scope(app_scope, || {
        for builder in builders {
            let context = context.clone();
            let mut id = None;
            handle(&mut |host| {
                let chrome = &mut host.presentation().chrome;
                chrome.next_status_item += 1;
                id = Some(StatusItemId(chrome.next_status_item));
            });
            let Some(id) = id else {
                return;
            };
            let handle = handle.clone();
            // The menus sent so far, oldest first: each one's scope and
            // item ids. The last is the current one.
            let generations: Rc<RefCell<VecDeque<StatusMenuGeneration>>> =
                Rc::new(RefCell::new(VecDeque::new()));
            effect(move || {
                let mut ids = None;
                handle(&mut |host| {
                    ids = Some(host.presentation().item_ids());
                });
                let Some(ids) = ids else {
                    return;
                };
                let (scope, (native, on_click, mut items)) = create_scope(|| {
                    let item = match &context {
                        Some(context) => context.enter(|| builder()),
                        None => builder(),
                    };
                    let mut items = Vec::new();
                    let menu = item
                        .menu
                        .map(|m| menu::lower(m, MenuOwner::Status(id), &ids, &handle, &mut items));
                    let mut native = NativeStatusItem::new(item.title);
                    native.tooltip = item.tooltip;
                    native.icon = item.icon;
                    native.menu = menu;
                    (native, item.on_click, items)
                });
                let item_ids: Vec<MenuItemId> = items.iter().map(|(id, _)| *id).collect();
                let (mut shown, mut batch) = (None, 0);
                handle(&mut |host| {
                    batch = host.presentation().chrome.batches;
                    shown = host
                        .presentation()
                        .chrome
                        .shown_status_menus
                        .get(&id)
                        .copied();
                });
                let expired = {
                    let mut generations = generations.borrow_mut();
                    // Before the new menu is added: it is the current one.
                    let by_age: Vec<usize> = (0..generations.len())
                        .filter(|&i| !shown.is_some_and(|item| generations[i].1.contains(&item)))
                        .collect();
                    let excess = by_age.len().saturating_sub(RETAINED_STATUS_MENUS);
                    // Backwards, so the indexes left stay right.
                    let expired: Vec<_> = by_age[..excess]
                        .iter()
                        .rev()
                        .filter(|&&i| generations[i].2 != batch)
                        .copied()
                        .collect();
                    let expired: Vec<_> = expired
                        .into_iter()
                        .filter_map(|i| generations.remove(i))
                        .collect();
                    generations.push_back((scope, item_ids, batch));
                    expired
                };
                let mut on_click = Some(on_click);
                handle(&mut |host| {
                    let state = host.presentation();
                    for (_, ids, _) in &expired {
                        state.unregister_items(ids);
                    }
                    state.menu_items.extend(items.drain(..));
                    let old = state.chrome.status_items.insert(
                        id,
                        StatusEntry {
                            on_click: on_click.take().flatten(),
                            name: if native.tooltip.is_empty() {
                                native.title.clone()
                            } else {
                                native.tooltip.clone()
                            },
                        },
                    );
                    state.park(old);
                    host.emit(Mutation::SetStatusItem {
                        id,
                        item: Some(native.clone()),
                    });
                });
                for (scope, ..) in expired {
                    dispose_scope(scope);
                }
            });
        }
    });
}

/// Answer a `StatusItemClicked`.
pub(crate) fn status_item_clicked(handle: &HostHandle, id: StatusItemId, button: PointerButton) {
    let mut run = None;
    handle(&mut |host| {
        run = host
            .presentation()
            .chrome
            .status_items
            .get(&id)
            .and_then(|e| e.on_click.clone());
    });
    if let Some(handler) = run {
        let previous = CLICKED_STATUS_ITEM.with(|slot| slot.replace(Some(id)));
        batch(|| handler(button));
        CLICKED_STATUS_ITEM.with(|slot| slot.set(previous));
    }
}

thread_local! {
    /// The status item whose click handler is running, for a
    /// [`Popover`](super::Popover) shown from it.
    static CLICKED_STATUS_ITEM: std::cell::Cell<Option<StatusItemId>> =
        const { std::cell::Cell::new(None) };
}

/// The status item whose click handler is running, if one is.
pub(crate) fn clicked_status_item() -> Option<StatusItemId> {
    CLICKED_STATUS_ITEM.with(|slot| slot.get())
}

/// The title a status item's popover window carries, for assistive apps:
/// the item's tooltip, or else its title.
pub(crate) fn status_item_title(id: StatusItemId) -> String {
    let mut title = String::new();
    crate::runtime::with_current_host(|host, _, _| {
        if let Some(entry) = host.presentation().chrome.status_items.get(&id) {
            title = entry.name.clone();
        }
    });
    title
}

/// Answer a `Reopen`.
pub(crate) fn reopen(handle: &HostHandle, has_visible_windows: bool) {
    let mut run = None;
    handle(&mut |host| run = host.presentation().chrome.reopen.clone());
    if let Some(handler) = run {
        batch(|| handler(has_visible_windows));
    }
}

/// `content` with the [`fallback_toolbar`] above it, filling the window.
pub(crate) fn with_fallback_toolbar(builder: Rc<dyn Fn() -> Toolbar>, content: View) -> View {
    Column::new()
        .grow()
        .child(fallback_toolbar(builder))
        .child(content)
        .into()
}

/// Send the app's activation policy at startup when it is not the default.
pub(crate) fn init_activation_policy(
    host: &mut dyn PresentationHost,
    policy: crate::protocol::ActivationPolicy,
) {
    if policy == crate::protocol::ActivationPolicy::Regular {
        return;
    }
    let has = host.capabilities().activation_policy;
    if require(
        host,
        has,
        "activation_policy",
        "an accessory activation policy",
    ) {
        host.emit(Mutation::SetActivationPolicy { policy });
    }
}

/// Send the app's choice about the platform's own menus at startup when it
/// is not the default.
pub(crate) fn init_standard_menu_bar(
    host: &mut dyn PresentationHost,
    bar: crate::protocol::StandardMenuBar,
) {
    if bar == crate::protocol::StandardMenuBar::Auto {
        return;
    }
    let has = host.capabilities().standard_menu_bar;
    if require(
        host,
        has,
        "standard_menu_bar",
        "an app without the platform's menus and shortcuts",
    ) {
        host.emit(Mutation::SetStandardMenuBar { bar });
    }
}

// ---------------------------------------------------------------------------
// Clipboard and URLs

/// Put `text` on the system clipboard, replacing what is there. Sent with
/// the current batch. Returns `false` (with a warning in debug builds)
/// when the backend lacks
/// [`Capabilities::clipboard_write`](crate::Capabilities::clipboard_write)
/// or no core is building or handling an event on this thread.
pub fn set_clipboard_text(text: impl Into<String>) -> bool {
    let text = text.into();
    crate::runtime::with_current_host(|host, _, _| {
        let has = host.capabilities().clipboard_write;
        if require(host, has, "clipboard_write", "writing the clipboard") {
            host.emit(Mutation::SetClipboardText { text: text.clone() });
            true
        } else {
            false
        }
    })
    .unwrap_or(false)
}

/// Have assistive technology read `message` out politely, without moving
/// focus: for a toast or a finished task, which a screen reader would not
/// otherwise notice. Concerns the current window, if any. Sent with the
/// current batch. Returns `false` (with a warning in debug builds) when the
/// backend lacks
/// [`Capabilities::announcements`](crate::Capabilities::announcements),
/// the message is empty, or no core is building or handling an event on
/// this thread. Give the message's own view the
/// [`AccessibilityRole::Status`](crate::AccessibilityRole::Status) role too:
/// the message is still announced once. [`announce_with`] sets the priority.
pub fn announce(message: impl Into<String>) -> bool {
    announce_with(message, AnnouncementPriority::Polite)
}

/// [`announce`] with a priority:
/// [`Assertive`](AnnouncementPriority::Assertive) goes before what waits to
/// be read. It moves no focus either.
pub fn announce_with(message: impl Into<String>, priority: AnnouncementPriority) -> bool {
    let message = message.into();
    if message.is_empty() {
        return false;
    }
    crate::runtime::with_current_host(|host, window, _| {
        let has = host.capabilities().announcements;
        if require(host, has, "announcements", "an announcement") {
            host.emit(Mutation::Announce {
                window,
                message: message.clone(),
                priority,
            });
            true
        } else {
            false
        }
    })
    .unwrap_or(false)
}

/// Open `url` in the user's default handler (the browser for `https:`,
/// the mail client for `mailto:`). Sent with the current batch. Returns
/// `false` (with a warning in debug builds) when the backend lacks
/// [`Capabilities::open_url`](crate::Capabilities::open_url), the URL is
/// empty, or no core is building or handling an event on this thread.
pub fn open_url(url: impl Into<String>) -> bool {
    let url = url.into();
    if url.is_empty() {
        return false;
    }
    crate::runtime::with_current_host(|host, _, _| {
        let has = host.capabilities().open_url;
        if require(host, has, "open_url", "opening a URL") {
            host.emit(Mutation::OpenUrl { url: url.clone() });
            true
        } else {
            false
        }
    })
    .unwrap_or(false)
}
