//! Status items: `Mutation::SetStatusItem` as a StatusNotifierItem
//! (freedesktop's tray protocol, as KDE Plasma, the GNOME AppIndicator
//! extension, Xfce, LXQt, Cinnamon, waybar and others host it), with its
//! menu exported as `com.canonical.dbusmenu`. GTK 4 has no tray API.
//!
//! Both interfaces are implemented over GIO's own GDBus, which the GTK
//! stack already links: no D-Bus crate is added.
//!
//! * **Is anything showing items?** At startup the session bus is asked
//!   whether `org.kde.StatusNotifierWatcher` is running and has a host
//!   registered ([`detect`]). Without one (stock GNOME, a bare X server)
//!   `status_items` is declared off, once, with a log line saying why: the
//!   core then sends no status item and warns the app, and an app can show
//!   its status content another way (the polite guest of decision D3).
//! * **One connection per item.** Each item opens its own connection to
//!   the session bus and owns `org.kde.StatusNotifierItem-<pid>-<id>` on
//!   it, the name the watcher tracks: removing the item closes the
//!   connection, the name vanishes, and every host drops the icon. Items
//!   are registered with the watcher once their name is acquired, and
//!   again whenever the watcher itself restarts.
//! * **The item.** `/StatusNotifierItem` serves the title, tooltip and
//!   icon: the semantic `Icon` becomes its symbolic icon-theme name (the
//!   same names as `Prop::Icon`). A tray shows no title; it is the
//!   accessible name and the tooltip's heading. An item with a menu says
//!   `ItemIsMenu`, so hosts open the menu on any click; one without
//!   reports `Activate` as a primary click, `ContextMenu` as a secondary
//!   one and `SecondaryActivate` as a middle one (`StatusItemClicked`).
//! * **The menu.** `/MenuBar` serves the menu model: items, submenus,
//!   separators, checkmarks, enablement and shortcuts. Choosing an item
//!   (dbusmenu's `clicked` event) runs it as the menu bar would: an app
//!   action reports `MenuAction` with no window, a role item performs its
//!   role (Quit asks the core to quit). A disabled item cannot be chosen.
//!   `SetMenuItemState` updates the item in place
//!   (`ItemsPropertiesUpdated`); a new menu is a new layout revision
//!   (`LayoutUpdated`). Its entries get fresh dbusmenu ids, never used
//!   before by the item: a host's click on an entry of the old layout,
//!   in flight when the layout changed, names a retired id and runs the
//!   entry the user saw, never a different command that took over the
//!   number.
//! * **A menu on screen stays.** Between the host's `opened` and `closed`
//!   events a new layout waits, so the host has no cause to rebuild the
//!   menu under the pointer. Not every host sends `closed`: the layout is
//!   also published once an item is chosen, and when the menu is about to
//!   show (`AboutToShow`) or opens again. `AboutToShow` never ends an
//!   opening, though: GNOME's host sends it right after `opened`, for the
//!   same opening (and once when it first attaches to the menu).

use super::Shared;
use aluminium_core::protocol::{
    Event, Key, MenuItemId, Modifiers, NativeMenu, NativeMenuEntry, NativeMenuItem, PointerButton,
    Shortcut, StatusItemId,
};
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::prelude::*;
use gtk4::prelude::ApplicationExt as _;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::OnceLock;

pub(crate) const WATCHER: &str = "org.kde.StatusNotifierWatcher";
pub(crate) const WATCHER_PATH: &str = "/StatusNotifierWatcher";
pub(crate) const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
pub(crate) const ITEM_PATH: &str = "/StatusNotifierItem";
pub(crate) const MENU_IFACE: &str = "com.canonical.dbusmenu";
pub(crate) const MENU_PATH: &str = "/MenuBar";

/// How many replaced layouts still take clicks (as many menus as the core
/// keeps the handlers of).
const RETIRED_LAYOUTS: usize = 32;

/// How long startup waits for the session bus to answer.
const DETECT_TIMEOUT_MS: i32 = 1000;

const ITEM_XML: &str = r#"<node>
  <interface name="org.kde.StatusNotifierItem">
    <method name="ContextMenu"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="Activate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="SecondaryActivate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="Scroll"><arg name="delta" type="i" direction="in"/><arg name="orientation" type="s" direction="in"/></method>
    <method name="ProvideXdgActivationToken"><arg name="token" type="s" direction="in"/></method>
    <signal name="NewTitle"/>
    <signal name="NewIcon"/>
    <signal name="NewAttentionIcon"/>
    <signal name="NewOverlayIcon"/>
    <signal name="NewToolTip"/>
    <signal name="NewStatus"><arg name="status" type="s"/></signal>
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="WindowId" type="i" access="read"/>
    <property name="IconThemePath" type="s" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="IconPixmap" type="a(iiay)" access="read"/>
    <property name="OverlayIconName" type="s" access="read"/>
    <property name="OverlayIconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionIconName" type="s" access="read"/>
    <property name="AttentionIconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionMovieName" type="s" access="read"/>
    <property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
    <property name="Menu" type="o" access="read"/>
  </interface>
</node>"#;

const MENU_XML: &str = r#"<node>
  <interface name="com.canonical.dbusmenu">
    <method name="GetLayout">
      <arg name="parentId" type="i" direction="in"/>
      <arg name="recursionDepth" type="i" direction="in"/>
      <arg name="propertyNames" type="as" direction="in"/>
      <arg name="revision" type="u" direction="out"/>
      <arg name="layout" type="(ia{sv}av)" direction="out"/>
    </method>
    <method name="GetGroupProperties">
      <arg name="ids" type="ai" direction="in"/>
      <arg name="propertyNames" type="as" direction="in"/>
      <arg name="properties" type="a(ia{sv})" direction="out"/>
    </method>
    <method name="GetProperty">
      <arg name="id" type="i" direction="in"/>
      <arg name="name" type="s" direction="in"/>
      <arg name="value" type="v" direction="out"/>
    </method>
    <method name="Event">
      <arg name="id" type="i" direction="in"/>
      <arg name="eventId" type="s" direction="in"/>
      <arg name="data" type="v" direction="in"/>
      <arg name="timestamp" type="u" direction="in"/>
    </method>
    <method name="EventGroup">
      <arg name="events" type="a(isvu)" direction="in"/>
      <arg name="idErrors" type="ai" direction="out"/>
    </method>
    <method name="AboutToShow">
      <arg name="id" type="i" direction="in"/>
      <arg name="needUpdate" type="b" direction="out"/>
    </method>
    <method name="AboutToShowGroup">
      <arg name="ids" type="ai" direction="in"/>
      <arg name="updatesNeeded" type="ai" direction="out"/>
      <arg name="idErrors" type="ai" direction="out"/>
    </method>
    <signal name="ItemsPropertiesUpdated">
      <arg name="updatedProps" type="a(ia{sv})"/>
      <arg name="removedProps" type="a(ias)"/>
    </signal>
    <signal name="LayoutUpdated">
      <arg name="revision" type="u"/>
      <arg name="parent" type="i"/>
    </signal>
    <signal name="ItemActivationRequested">
      <arg name="id" type="i"/>
      <arg name="timestamp" type="u"/>
    </signal>
    <property name="Version" type="u" access="read"/>
    <property name="TextDirection" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconThemePath" type="as" access="read"/>
  </interface>
</node>"#;

fn interface(xml: &str, name: &str) -> gio::DBusInterfaceInfo {
    gio::DBusNodeInfo::for_xml(xml)
        .expect("valid introspection XML")
        .lookup_interface(name)
        .expect("the interface is in its XML")
}

/// Whether a StatusNotifierItem host is showing items on the session bus:
/// the watcher is running and says a host is registered. `Err` says why
/// not.
pub(crate) fn detect() -> Result<(), String> {
    let bus = gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>)
        .map_err(|e| format!("no session bus ({e})"))?;
    let owned = bus
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            Some(&(WATCHER,).to_variant()),
            Some(glib::VariantTy::new("(b)").expect("valid type")),
            gio::DBusCallFlags::NONE,
            DETECT_TIMEOUT_MS,
            None::<&gio::Cancellable>,
        )
        .map_err(|e| format!("the session bus did not answer ({e})"))?
        .get::<(bool,)>()
        .is_some_and(|(owned,)| owned);
    if !owned {
        return Err(format!("no {WATCHER} on the session bus"));
    }
    let host = bus
        .call_sync(
            Some(WATCHER),
            WATCHER_PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&(WATCHER, "IsStatusNotifierHostRegistered").to_variant()),
            Some(glib::VariantTy::new("(v)").expect("valid type")),
            gio::DBusCallFlags::NONE,
            DETECT_TIMEOUT_MS,
            None::<&gio::Cancellable>,
        )
        .map_err(|e| format!("{WATCHER} did not answer ({e})"))?
        .child_value(0)
        .as_variant()
        .and_then(|v| v.get::<bool>())
        .unwrap_or(false);
    if host {
        Ok(())
    } else {
        Err(format!("{WATCHER} has no host registered"))
    }
}

/// The capability, detected when a backend instance starts (a host may
/// come and go between instances), logged once per process when off.
pub(crate) fn supported() -> bool {
    match detect() {
        Ok(()) => true,
        Err(why) => {
            static LOGGED: OnceLock<()> = OnceLock::new();
            if LOGGED.set(()).is_ok() {
                eprintln!(
                    "aluminium-gtk: status items are off: {why}. A tray needs a \
                     StatusNotifierItem host (KDE, Xfce, LXQt, or GNOME with the \
                     AppIndicator extension)."
                );
            }
            false
        }
    }
}

/// Every status item of one backend instance.
#[derive(Default)]
pub(crate) struct StatusItems {
    items: BTreeMap<StatusItemId, Item>,
    /// Stops watching the watcher (which re-registers the items when it
    /// restarts).
    unwatch: Option<Box<dyn FnOnce()>>,
}

impl Drop for StatusItems {
    fn drop(&mut self) {
        if let Some(unwatch) = self.unwatch.take() {
            unwatch();
        }
        for (_, item) in std::mem::take(&mut self.items) {
            item.remove();
        }
    }
}

/// One item: its connection, name and exported objects.
struct Item {
    connection: gio::DBusConnection,
    owner: gio::OwnerId,
    registrations: Vec<gio::RegistrationId>,
    data: Rc<ItemData>,
}

impl Item {
    fn remove(self) {
        gio::bus_unown_name(self.owner);
        for registration in self.registrations {
            let _ = self.connection.unregister_object(registration);
        }
        self.connection.close(None::<&gio::Cancellable>, |_| ());
    }
}

/// What an item shows, shared with its D-Bus handlers.
struct ItemData {
    id: StatusItemId,
    name: String,
    /// Set once the name is acquired: the item may be registered.
    named: Cell<bool>,
    item: RefCell<aluminium_core::protocol::NativeStatusItem>,
    menu: RefCell<Layout>,
    /// Whether a host has the menu on screen, as far as its events say.
    open: Cell<bool>,
    /// The app's newest menu, held back while the menu is on screen
    /// (`item` keeps the published one).
    held: RefCell<Option<Option<NativeMenu>>>,
    /// Layouts replaced since, newest last: a host may still show one (its
    /// menu was open when the app changed it) or have sent a click on one.
    /// Their ids resolve, for clicks only, to the item the user saw; the
    /// core keeps that item's handler as long.
    retired: RefCell<VecDeque<Layout>>,
    revision: Cell<u32>,
    /// The next dbusmenu id: ids are never reused while the item is
    /// exported.
    next_id: Cell<i32>,
}

/// A menu flattened to dbusmenu ids (0 is the root).
#[derive(Default)]
struct Layout {
    nodes: HashMap<i32, Node>,
    by_item: HashMap<MenuItemId, i32>,
}

struct Node {
    kind: NodeKind,
    children: Vec<i32>,
}

enum NodeKind {
    Root,
    Item(NativeMenuItem),
    Submenu(String),
    Separator,
}

impl Layout {
    /// `menu` with ids from `next` on (0 is the root's).
    fn build(menu: Option<&NativeMenu>, next_id: &Cell<i32>) -> Self {
        let mut layout = Layout::default();
        let mut next = next_id.get();
        let children = menu.map_or_else(Vec::new, |m| layout.add(&m.entries, &mut next));
        layout.nodes.insert(
            0,
            Node {
                kind: NodeKind::Root,
                children,
            },
        );
        next_id.set(next);
        layout
    }

    fn add(&mut self, entries: &[NativeMenuEntry], next: &mut i32) -> Vec<i32> {
        let mut ids = Vec::new();
        for entry in entries {
            let id = *next;
            *next += 1;
            let node = match entry {
                NativeMenuEntry::Item(item) => {
                    self.by_item.insert(item.id, id);
                    Node {
                        kind: NodeKind::Item(item.clone()),
                        children: Vec::new(),
                    }
                }
                NativeMenuEntry::Submenu(menu) => Node {
                    kind: NodeKind::Submenu(menu.title.clone()),
                    children: self.add(&menu.entries, next),
                },
                NativeMenuEntry::Separator => Node {
                    kind: NodeKind::Separator,
                    children: Vec::new(),
                },
                _ => continue,
            };
            self.nodes.insert(id, node);
            ids.push(id);
        }
        ids
    }

    /// `menu`, which reads the same as this layout ([`reads_the_same`]),
    /// under this layout's ids.
    fn rekeyed(&self, menu: &NativeMenu) -> Self {
        let mut layout = Layout::default();
        let children = self.nodes.get(&0).map_or(&[][..], |root| &root.children);
        layout.add_as(&menu.entries, children, self);
        layout.nodes.insert(
            0,
            Node {
                kind: NodeKind::Root,
                children: children.to_vec(),
            },
        );
        layout
    }

    fn add_as(&mut self, entries: &[NativeMenuEntry], ids: &[i32], old: &Layout) {
        let known = entries.iter().filter(|entry| {
            matches!(
                entry,
                NativeMenuEntry::Item(_) | NativeMenuEntry::Submenu(_) | NativeMenuEntry::Separator
            )
        });
        for (entry, &id) in known.zip(ids) {
            let children = old.nodes.get(&id).map_or(&[][..], |node| &node.children);
            let kind = match entry {
                NativeMenuEntry::Item(item) => {
                    self.by_item.insert(item.id, id);
                    NodeKind::Item(item.clone())
                }
                NativeMenuEntry::Submenu(menu) => {
                    self.add_as(&menu.entries, children, old);
                    NodeKind::Submenu(menu.title.clone())
                }
                _ => NodeKind::Separator,
            };
            self.nodes.insert(
                id,
                Node {
                    kind,
                    children: children.to_vec(),
                },
            );
        }
    }

    /// What `ItemsPropertiesUpdated` says to go from `old`, which has the
    /// same ids, to this layout: the changed properties and the names of
    /// those gone, by id.
    fn changes_from(&self, old: &Layout) -> (Vec<ChangedNode>, Vec<(i32, Vec<String>)>) {
        let (mut updated, mut removed) = (Vec::new(), Vec::new());
        let mut ids: Vec<i32> = self.nodes.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let (before, mut now) = (old.properties(id, &[]), self.properties(id, &[]));
            let mut gone: Vec<String> = before
                .keys()
                .filter(|name| !now.contains_key(*name))
                .cloned()
                .collect();
            now.retain(|name, value| before.get(name) != Some(value));
            if !now.is_empty() {
                updated.push((id, now));
            }
            if !gone.is_empty() {
                gone.sort_unstable();
                removed.push((id, gone));
            }
        }
        (updated, removed)
    }

    /// dbusmenu properties of node `id`, only those in `names` (all when
    /// empty).
    fn properties(&self, id: i32, names: &[String]) -> HashMap<String, glib::Variant> {
        let mut props: HashMap<String, glib::Variant> = HashMap::new();
        let Some(node) = self.nodes.get(&id) else {
            return props;
        };
        match &node.kind {
            NodeKind::Root => {
                props.insert("children-display".into(), "submenu".to_variant());
            }
            NodeKind::Item(item) => {
                props.insert("label".into(), mnemonic_escape(&item.title).to_variant());
                props.insert("enabled".into(), item.enabled.to_variant());
                props.insert("visible".into(), true.to_variant());
                if let Some(checked) = item.checked {
                    props.insert("toggle-type".into(), "checkmark".to_variant());
                    props.insert("toggle-state".into(), i32::from(checked).to_variant());
                }
                if let Some(shortcut) = item.shortcut {
                    if let Some(keys) = shortcut_keys(shortcut) {
                        props.insert("shortcut".into(), vec![keys].to_variant());
                    }
                }
            }
            NodeKind::Submenu(title) => {
                props.insert("label".into(), mnemonic_escape(title).to_variant());
                props.insert("enabled".into(), true.to_variant());
                props.insert("visible".into(), true.to_variant());
                props.insert("children-display".into(), "submenu".to_variant());
            }
            NodeKind::Separator => {
                props.insert("type".into(), "separator".to_variant());
                props.insert("visible".into(), true.to_variant());
            }
        }
        if !names.is_empty() {
            props.retain(|name, _| names.contains(name));
        }
        props
    }

    /// `(ia{sv}av)` for node `id`, `depth` levels down (-1: all).
    fn subtree(&self, id: i32, depth: i32, names: &[String]) -> glib::Variant {
        let children: Vec<glib::Variant> = match self.nodes.get(&id) {
            Some(node) if depth != 0 => node
                .children
                .iter()
                // `Variant::to_variant` boxes each child into the `av`.
                .map(|child| self.subtree(*child, depth - 1, names))
                .collect(),
            _ => Vec::new(),
        };
        (id, self.properties(id, names), children).to_variant()
    }
}

/// A node's id and its changed properties.
type ChangedNode = (i32, HashMap<String, glib::Variant>);

/// Whether the menus differ at most in what an open menu can show changing
/// under the pointer without misleading the user: the items' states and
/// shortcuts, not their titles or arrangement. A click is sent by the
/// host's process and may cross an update on the bus, so an item that now
/// reads differently must not keep its id: the click would run what the
/// user did not choose.
fn reads_the_same(shown: &NativeMenu, new: &NativeMenu) -> bool {
    fn titles(menu: &NativeMenu, out: &mut Vec<String>) {
        for entry in &menu.entries {
            match entry {
                NativeMenuEntry::Item(item) => out.push(item.title.clone()),
                NativeMenuEntry::Submenu(sub) => {
                    out.push(sub.title.clone());
                    titles(sub, out);
                }
                _ => {}
            }
        }
    }
    let (mut a, mut b) = (Vec::new(), Vec::new());
    titles(shown, &mut a);
    titles(new, &mut b);
    shown.same_shape(new) && a == b
}

/// dbusmenu labels mark mnemonics with `_`: a literal one is doubled.
fn mnemonic_escape(title: &str) -> String {
    title.replace('_', "__")
}

/// A shortcut as dbusmenu's key list (`["Control", "q"]`).
fn shortcut_keys(shortcut: Shortcut) -> Option<Vec<String>> {
    let mut keys = Vec::new();
    for (modifier, name) in [
        (Modifiers::CONTROL, "Control"),
        (Modifiers::ALT, "Alt"),
        (Modifiers::SHIFT, "Shift"),
        (Modifiers::META, "Super"),
    ] {
        if shortcut.modifiers.contains(modifier) {
            keys.push(name.to_owned());
        }
    }
    keys.push(match shortcut.key {
        Key::Character(c) => c.to_string(),
        Key::Enter => "Return".into(),
        Key::Escape => "Escape".into(),
        Key::Tab => "Tab".into(),
        Key::Space => "space".into(),
        Key::Backspace => "BackSpace".into(),
        Key::Delete => "Delete".into(),
        Key::F(n) => format!("F{n}"),
        _ => return None,
    });
    Some(keys)
}

/// `Mutation::SetStatusItem`.
pub(super) fn set(
    shared: &Rc<Shared>,
    id: StatusItemId,
    item: Option<aluminium_core::protocol::NativeStatusItem>,
) {
    if !shared.status_supported.get() {
        return;
    }
    let mut items = shared.status_items.borrow_mut();
    let Some(item) = item else {
        if let Some(old) = items.items.remove(&id) {
            old.remove();
        }
        return;
    };
    if let Some(existing) = items.items.get(&id) {
        update(shared, existing, item);
        return;
    }
    if items.unwatch.is_none() {
        items.unwatch = Some(watch_watcher(shared));
    }
    match create(shared, id, item) {
        Ok(created) => {
            items.items.insert(id, created);
        }
        Err(error) => eprintln!("aluminium-gtk: status item {id:?} could not be shown: {error}"),
    }
}

/// Update an item in place: hosts re-read what changed. A menu that reads
/// the same keeps its ids, so a host that shows it only updates the
/// items' states; any other is a new layout, with ids of its own, and the
/// old one's ids go on taking clicks. It waits while the menu is on screen.
fn update(
    shared: &Rc<Shared>,
    existing: &Item,
    mut item: aluminium_core::protocol::NativeStatusItem,
) {
    let data = &existing.data;
    // Whatever waited is out of date.
    data.held.replace(None);
    let mut menu_changed = data.item.borrow().menu != item.menu;
    let same = match (&data.item.borrow().menu, &item.menu) {
        (Some(shown), Some(new)) if menu_changed => reads_the_same(shown, new),
        _ => false,
    };
    let mut changes = None;
    if let (true, Some(new)) = (same, &item.menu) {
        menu_changed = false;
        let layout = data.menu.borrow().rekeyed(new);
        let old = data.menu.replace(layout);
        let (updated, removed) = data.menu.borrow().changes_from(&old);
        if !updated.is_empty() || !removed.is_empty() {
            changes = Some((updated, removed).to_variant());
        }
    } else if menu_changed && data.open.get() {
        menu_changed = false;
        let shown = data.item.borrow().menu.clone();
        let new = std::mem::replace(&mut item.menu, shown);
        data.held.replace(Some(new));
    }
    let new_layout = menu_changed.then(|| item.menu.clone());
    data.item.replace(item);
    if same && data.open.get() {
        report_shown(shared, data);
    }
    let emit = |iface: &str, path: &str, name: &str, args: Option<glib::Variant>| {
        let _ = existing
            .connection
            .emit_signal(None, path, iface, name, args.as_ref());
    };
    for signal in ["NewTitle", "NewIcon", "NewToolTip"] {
        emit(ITEM_IFACE, ITEM_PATH, signal, None);
    }
    if changes.is_some() {
        emit(MENU_IFACE, MENU_PATH, "ItemsPropertiesUpdated", changes);
    }
    if let Some(menu) = new_layout {
        publish(data, &existing.connection, menu);
    }
}

/// Export `menu` as the item's layout, with ids of its own; the old one's
/// go on taking clicks.
fn publish(data: &ItemData, connection: &gio::DBusConnection, menu: Option<NativeMenu>) {
    let old = data
        .menu
        .replace(Layout::build(menu.as_ref(), &data.next_id));
    data.item.borrow_mut().menu = menu;
    {
        let mut retired = data.retired.borrow_mut();
        retired.push_back(old);
        while retired.len() > RETIRED_LAYOUTS {
            retired.pop_front();
        }
    }
    let revision = data.revision.get() + 1;
    data.revision.set(revision);
    let _ = connection.emit_signal(
        None,
        MENU_PATH,
        MENU_IFACE,
        "LayoutUpdated",
        Some(&(revision, 0i32).to_variant()),
    );
}

/// The menu is not on screen (any more): publish the menu that waited for
/// that, if one did.
fn menu_gone(data: &ItemData, connection: &gio::DBusConnection) {
    data.open.set(false);
    publish_held(data, connection);
}

/// Publish the menu that waits for the one on screen, if one does. Returns
/// whether one did.
fn publish_held(data: &ItemData, connection: &gio::DBusConnection) -> bool {
    let held = data.held.take();
    let waited = held.is_some();
    if let Some(menu) = held {
        publish(data, connection, menu);
    }
    waited
}

/// `AboutToShow` on the root: the menu opens, or has just opened. What
/// waited is published, for a host that never said the last opening ended;
/// right after `opened` nothing waits yet. Either way a menu that was open
/// counts as open still, so the next change waits. Returns whether the
/// host must read the menu again.
fn about_to_show(shared: &Weak<Shared>, data: &ItemData, connection: &gio::DBusConnection) -> bool {
    let changed = publish_held(data, connection);
    if let (true, true, Some(shared)) = (changed, data.open.get(), shared.upgrade()) {
        report_shown(&shared, data);
    }
    changed
}

/// Tell the core which menu is on screen.
fn report_shown(shared: &Rc<Shared>, data: &ItemData) {
    let item = data
        .item
        .borrow()
        .menu
        .as_ref()
        .and_then(|menu| menu.items().first().map(|item| item.id));
    if let Some(item) = item {
        defer_dispatch(shared, Event::StatusMenuShown { id: data.id, item });
    }
}

/// `Mutation::SetMenuItemState` for an item of a status menu.
pub(super) fn set_item_state(
    shared: &Shared,
    item: MenuItemId,
    enabled: bool,
    checked: Option<bool>,
) {
    let items = shared.status_items.borrow();
    for entry in items.items.values() {
        // A menu that waits for the one on screen to close.
        if let Some(Some(menu)) = entry.data.held.borrow_mut().as_mut() {
            if let Some(found) = find_item_mut(menu, item) {
                found.enabled = enabled;
                found.checked = checked;
                return;
            }
        }
        let updated = {
            let mut menu = entry.data.menu.borrow_mut();
            let Some(&node) = menu.by_item.get(&item) else {
                continue;
            };
            if let Some(Node {
                kind: NodeKind::Item(found),
                ..
            }) = menu.nodes.get_mut(&node)
            {
                found.enabled = enabled;
                found.checked = checked;
            }
            // Keep the item's own model in step, so a later rebuild
            // compares against what is shown.
            if let Some(menu) = entry.data.item.borrow_mut().menu.as_mut() {
                if let Some(found) = find_item_mut(menu, item) {
                    found.enabled = enabled;
                    found.checked = checked;
                }
            }
            (node, menu.properties(node, &[]))
        };
        let removed: Vec<(i32, Vec<String>)> = if checked.is_none() {
            vec![(updated.0, vec!["toggle-type".into(), "toggle-state".into()])]
        } else {
            Vec::new()
        };
        let _ = entry.connection.emit_signal(
            None,
            MENU_PATH,
            MENU_IFACE,
            "ItemsPropertiesUpdated",
            Some(&(vec![updated], removed).to_variant()),
        );
    }
}

fn find_item_mut(menu: &mut NativeMenu, id: MenuItemId) -> Option<&mut NativeMenuItem> {
    for entry in &mut menu.entries {
        match entry {
            NativeMenuEntry::Item(item) if item.id == id => return Some(item),
            NativeMenuEntry::Submenu(sub) => {
                if let Some(found) = find_item_mut(sub, id) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

/// Register every named item with the watcher whenever it (re)appears.
fn watch_watcher(shared: &Rc<Shared>) -> Box<dyn FnOnce()> {
    let weak = Rc::downgrade(shared);
    let watch = gio::bus_watch_name(
        gio::BusType::Session,
        WATCHER,
        gio::BusNameWatcherFlags::NONE,
        move |_, _, _| {
            if let Some(shared) = weak.upgrade() {
                for item in shared.status_items.borrow().items.values() {
                    if item.data.named.get() {
                        register(&item.connection, &item.data.name);
                    }
                }
            }
        },
        |_, _| {},
    );
    Box::new(move || gio::bus_unwatch_name(watch))
}

/// Ask the watcher to show the item named `name`.
fn register(connection: &gio::DBusConnection, name: &str) {
    let shown = name.to_owned();
    connection.call(
        Some(WATCHER),
        WATCHER_PATH,
        WATCHER,
        "RegisterStatusNotifierItem",
        Some(&(name,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        DETECT_TIMEOUT_MS * 5,
        None::<&gio::Cancellable>,
        move |result| {
            if let Err(error) = result {
                eprintln!("aluminium-gtk: the tray did not take status item {shown}: {error}");
            }
        },
    );
}

/// Open the item's connection, export its objects and own its name.
fn create(
    shared: &Rc<Shared>,
    id: StatusItemId,
    item: aluminium_core::protocol::NativeStatusItem,
) -> Result<Item, glib::Error> {
    let address =
        gio::dbus_address_get_for_bus_sync(gio::BusType::Session, None::<&gio::Cancellable>)?;
    let connection = gio::DBusConnection::for_address_sync(
        &address,
        gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
        None,
        None::<&gio::Cancellable>,
    )?;
    let name = format!("org.kde.StatusNotifierItem-{}-{}", std::process::id(), id.0);
    let data = Rc::new(ItemData {
        id,
        name: name.clone(),
        named: Cell::new(false),
        menu: RefCell::new(Layout::default()),
        item: RefCell::new(item),
        open: Cell::new(false),
        held: RefCell::default(),
        retired: RefCell::default(),
        revision: Cell::new(1),
        next_id: Cell::new(1),
    });
    data.menu.replace(Layout::build(
        data.item.borrow().menu.as_ref(),
        &data.next_id,
    ));
    let item_info = interface(ITEM_XML, ITEM_IFACE);
    let menu_info = interface(MENU_XML, MENU_IFACE);
    let mut registrations = Vec::new();

    let (weak, d) = (Rc::downgrade(shared), data.clone());
    let (weak_p, d_p) = (Rc::downgrade(shared), data.clone());
    registrations.push(
        connection
            .register_object(ITEM_PATH, &item_info)
            .method_call(move |_, _, _, _, method, _params, invocation| {
                invocation.return_value(None);
                item_method(&weak, &d, method);
            })
            .property(move |_, _, _, _, property| item_property(&weak_p, &d_p, property))
            .build()?,
    );
    let (weak, d) = (Rc::downgrade(shared), data.clone());
    let d_p = data.clone();
    registrations.push(
        connection
            .register_object(MENU_PATH, &menu_info)
            .method_call(move |_, _, _, _, method, params, invocation| {
                menu_method(&weak, &d, method, &params, invocation);
            })
            .property(move |_, _, _, _, property| menu_property(&d_p, property))
            .build()?,
    );
    let d = data.clone();
    let owner = gio::bus_own_name_on_connection(
        &connection,
        &name,
        gio::BusNameOwnerFlags::DO_NOT_QUEUE,
        move |connection, name| {
            d.named.set(true);
            register(&connection, name);
        },
        |_, name| eprintln!("aluminium-gtk: lost the status item name {name}"),
    );
    Ok(Item {
        connection,
        owner,
        registrations,
        data,
    })
}

/// A host clicked the item.
fn item_method(shared: &Weak<Shared>, data: &ItemData, method: &str) {
    let button = match method {
        "Activate" => PointerButton::Primary,
        "ContextMenu" => PointerButton::Secondary,
        "SecondaryActivate" => PointerButton::Middle,
        _ => return,
    };
    // An item with a menu: the host shows the menu itself.
    if data.item.borrow().menu.is_some() {
        return;
    }
    if let Some(shared) = shared.upgrade() {
        defer_dispatch(
            &shared,
            Event::StatusItemClicked {
                id: data.id,
                button,
            },
        );
    }
}

/// Dispatch from a D-Bus handler: at once, or after a batch in progress.
fn defer_dispatch(shared: &Rc<Shared>, event: Event) {
    if shared.suppress.get() {
        shared
            .after_batch
            .borrow_mut()
            .push(Box::new(move |shared| super::dispatch(shared, event)));
    } else {
        super::dispatch(shared, event);
    }
}

fn item_property(shared: &Weak<Shared>, data: &ItemData, property: &str) -> glib::Variant {
    let item = data.item.borrow();
    let icon = icon_name(item.icon);
    let empty_pixmaps: Vec<(i32, i32, Vec<u8>)> = Vec::new();
    match property {
        "Category" => "ApplicationStatus".to_variant(),
        "Id" => app_id(shared).to_variant(),
        "Title" => item.title.to_variant(),
        "Status" => "Active".to_variant(),
        "WindowId" => 0i32.to_variant(),
        "IconName" => icon.to_variant(),
        "IconPixmap" | "OverlayIconPixmap" | "AttentionIconPixmap" => empty_pixmaps.to_variant(),
        "IconThemePath" | "OverlayIconName" | "AttentionIconName" | "AttentionMovieName" => {
            "".to_variant()
        }
        "ToolTip" => {
            // The heading is the title (or the tooltip when untitled).
            let (heading, body) = if item.title.is_empty() {
                (item.tooltip.clone(), String::new())
            } else {
                (item.title.clone(), item.tooltip.clone())
            };
            (icon, empty_pixmaps, heading, body).to_variant()
        }
        "ItemIsMenu" => item.menu.is_some().to_variant(),
        "Menu" => glib::variant::ObjectPath::try_from(if item.menu.is_some() {
            MENU_PATH
        } else {
            "/NO_DBUSMENU"
        })
        .expect("valid object path")
        .to_variant(),
        _ => "".to_variant(),
    }
}

/// The item's icon-theme name: its semantic icon's symbolic name, else
/// the app's own icon.
fn icon_name(icon: Option<aluminium_core::protocol::Icon>) -> String {
    icon.and_then(super::icons::name)
        .map(str::to_owned)
        .or_else(|| gtk4::Window::default_icon_name().map(|n| n.to_string()))
        .unwrap_or_else(|| "application-x-executable-symbolic".to_owned())
}

fn app_id(shared: &Weak<Shared>) -> String {
    shared
        .upgrade()
        .and_then(|s| s.app.as_ref().and_then(|a| a.application_id()))
        .map(|id| id.to_string())
        .or_else(|| glib::prgname().map(|n| n.to_string()))
        .unwrap_or_else(|| "aluminium".to_owned())
}

fn menu_property(data: &ItemData, property: &str) -> glib::Variant {
    let _ = data;
    match property {
        "Version" => 3u32.to_variant(),
        "TextDirection" => "ltr".to_variant(),
        "Status" => "normal".to_variant(),
        "IconThemePath" => Vec::<String>::new().to_variant(),
        _ => "".to_variant(),
    }
}

fn menu_method(
    shared: &Weak<Shared>,
    data: &ItemData,
    method: &str,
    params: &glib::Variant,
    invocation: gio::DBusMethodInvocation,
) {
    match method {
        "GetLayout" => {
            let (parent, depth, names) =
                params
                    .get::<(i32, i32, Vec<String>)>()
                    .unwrap_or((0, -1, Vec::new()));
            let layout = data.menu.borrow().subtree(parent, depth, &names);
            let reply = glib::Variant::tuple_from_iter([data.revision.get().to_variant(), layout]);
            invocation.return_value(Some(&reply));
        }
        "GetGroupProperties" => {
            let (ids, names) = params.get::<(Vec<i32>, Vec<String>)>().unwrap_or_default();
            let menu = data.menu.borrow();
            let ids: Vec<i32> = if ids.is_empty() {
                let mut all: Vec<i32> = menu.nodes.keys().copied().collect();
                all.sort_unstable();
                all
            } else {
                ids
            };
            let props: Vec<(i32, HashMap<String, glib::Variant>)> = ids
                .into_iter()
                .filter(|id| menu.nodes.contains_key(id))
                .map(|id| (id, menu.properties(id, &names)))
                .collect();
            invocation.return_value(Some(&(props,).to_variant()));
        }
        "GetProperty" => {
            let (id, name) = params.get::<(i32, String)>().unwrap_or_default();
            let value = data
                .menu
                .borrow()
                .properties(id, &[name])
                .into_values()
                .next()
                .unwrap_or_else(|| "".to_variant());
            invocation.return_value(Some(&(value,).to_variant()));
        }
        "Event" => {
            let connection = invocation.connection();
            invocation.return_value(None);
            let id = params.child_value(0).get::<i32>().unwrap_or(-1);
            let event = params.child_value(1).get::<String>().unwrap_or_default();
            menu_event(shared, data, &connection, id, &event);
        }
        "EventGroup" => {
            let errors: Vec<i32> = Vec::new();
            let connection = invocation.connection();
            invocation.return_value(Some(&(errors,).to_variant()));
            let count = params.child_value(0).n_children();
            for i in 0..count {
                let event = params.child_value(0).child_value(i);
                let id = event.child_value(0).get::<i32>().unwrap_or(-1);
                let name = event.child_value(1).get::<String>().unwrap_or_default();
                menu_event(shared, data, &connection, id, &name);
            }
        }
        "AboutToShow" => {
            let root = params.child_value(0).get::<i32>() == Some(0);
            let changed = root && about_to_show(shared, data, &invocation.connection());
            invocation.return_value(Some(&(changed,).to_variant()));
        }
        "AboutToShowGroup" => {
            let ids = params.child_value(0).get::<Vec<i32>>().unwrap_or_default();
            let changed = ids.contains(&0) && about_to_show(shared, data, &invocation.connection());
            let updated: Vec<i32> = changed.then_some(0).into_iter().collect();
            invocation.return_value(Some(&(updated, Vec::<i32>::new()).to_variant()));
        }
        other => invocation.return_dbus_error(
            "org.freedesktop.DBus.Error.UnknownMethod",
            &format!("no method {other}"),
        ),
    }
}

/// dbusmenu's `clicked` on an enabled item runs it: the item with that id
/// in the menu, or in the replaced menu the user still saw. `opened` and
/// `closed` on the root say whether the menu is on screen.
fn menu_event(
    shared: &Weak<Shared>,
    data: &ItemData,
    connection: &gio::DBusConnection,
    id: i32,
    event: &str,
) {
    match event {
        "opened" if id == 0 => {
            // Still open? Then the host never said it closed.
            menu_gone(data, connection);
            data.open.set(true);
            if let Some(shared) = shared.upgrade() {
                report_shown(&shared, data);
            }
            return;
        }
        "closed" if id == 0 => {
            menu_gone(data, connection);
            return;
        }
        "clicked" => {}
        _ => return,
    }
    let clickable = |layout: &Layout| match layout.nodes.get(&id) {
        Some(Node {
            kind: NodeKind::Item(item),
            ..
        }) if item.enabled => Some(item.clone()),
        _ => None,
    };
    // Ids are never reused, so at most one layout has it.
    let found = clickable(&data.menu.borrow())
        .or_else(|| data.retired.borrow().iter().rev().find_map(clickable));
    // The choice closes the menu, whether or not the host says so.
    menu_gone(data, connection);
    let Some(item) = found else {
        return;
    };
    let Some(shared) = shared.upgrade() else {
        return;
    };
    if shared.suppress.get() {
        shared
            .after_batch
            .borrow_mut()
            .push(Box::new(move |shared| {
                super::menu::activate(shared, &item, None)
            }));
    } else {
        super::menu::activate(&shared, &item, None);
    }
}

/// The well-known name item `id` owns, if it is shown.
pub(crate) fn bus_name(shared: &Shared, id: StatusItemId) -> Option<String> {
    let items = shared.status_items.borrow();
    let item = items.items.get(&id)?;
    item.data.named.get().then(|| item.data.name.clone())
}
