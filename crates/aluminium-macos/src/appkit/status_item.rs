//! Status items: `SetStatusItem` on `NSStatusItem`, in the menu bar.
//!
//! Each item is an `NSStatusItem` of variable length from the system
//! status bar. Its button shows the item's title and, for an `Icon`, the
//! SF Symbol as a template image (so the menu bar tints it for light,
//! dark and highlighted states), with the tooltip as its help tag. The
//! icon's accessibility description is the title, or the tooltip when the
//! title is empty, so an icon-only item still has a name.
//!
//! An item with a menu opens it on click: the menu is built from the model
//! by the menu bar's builder, its items are registered by id like the
//! bar's (so `SetMenuItemState` reaches them and choices report
//! `MenuAction`, with no window), and its Quit role asks the core to quit
//! as the app menu's does. An item without a menu reports
//! `StatusItemClicked` from its button's action, which fires on the
//! release of the primary, secondary or middle button: the release event
//! (`-[NSApplication currentEvent]`) says which.
//!
//! Items are removed from the menu bar when the core removes them and when
//! the controller drops (a test driver's items must not outlive it).
//!
//! **Updates never pull the menu from under the user** (wave 5 B2). The
//! item's target is its menu's delegate, so the backend knows when the
//! menu is open. A new menu with the same shape as the one shown
//! (`NativeMenu::same_shape`) is applied in place, open or not: each
//! `NSMenuItem` takes its new title, shortcut, state and id, so a click
//! reports the item as it now reads. A menu of another shape, while the
//! menu is open, waits until it closes (`menuDidClose:`); meanwhile the
//! open menu keeps its items and ids, and a click reports the item the
//! user saw, which the core still knows (it keeps earlier status menus'
//! handlers, and the one on screen, which `StatusMenuShown` names, for as
//! long as it is). `SetMenuItemState` for the waiting menu goes to its
//! model. The items of the menu a rebuild replaced stay registered
//! until the next rebuild, so a choice AppKit sends after
//! `menuDidClose:` still resolves.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    Event, Icon, MenuItemId, NativeMenu, NativeMenuEntry, NativeMenuItem, NativeStatusItem,
    PointerButton, StatusItemId,
};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSCellImagePosition, NSEventMask, NSEventType, NSImage, NSMenu, NSMenuDelegate,
    NSMenuItem, NSStatusBar, NSStatusBarButton, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{
    NSObject, NSObjectProtocol, NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer,
};

use super::app::Shared;
use super::menu::MenuBuilder;

/// One item on screen.
pub(super) struct StatusEntry {
    pub(super) item: Retained<NSStatusItem>,
    /// The button's action target (the button holds it weakly).
    target: Retained<StatusTarget>,
    /// What is shown: the model last applied to the button and menu.
    pub(super) model: NativeStatusItem,
    /// The ids of its menu's items, registered in `State.menu_items`.
    menu_items: Vec<MenuItemId>,
    /// The items of the menu the last rebuild replaced, still registered
    /// (a choice from it can arrive after `menuDidClose:`).
    replaced_items: Vec<MenuItemId>,
    /// A model of another shape that arrived while the menu was open,
    /// applied when it closes.
    pending: Option<NativeStatusItem>,
}

/// Every status item the core has shown, by id.
#[derive(Default)]
pub(super) struct StatusItems {
    pub(super) items: HashMap<StatusItemId, StatusEntry>,
    /// Open menus updated in place by the batch being applied: their items
    /// have new ids, reported after it.
    updated_open: Vec<StatusItemId>,
}

impl StatusItems {
    /// Whether `id` is an item of a status item's menu.
    pub(super) fn owns_menu_item(&self, id: MenuItemId) -> bool {
        self.items
            .values()
            .any(|e| e.menu_items.contains(&id) || e.replaced_items.contains(&id))
    }
}

impl Drop for StatusItems {
    fn drop(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let bar = NSStatusBar::systemStatusBar();
        for (_, entry) in self.items.drain() {
            bar.removeStatusItem(&entry.item);
        }
    }
}

pub(super) struct TargetIvars {
    shared: Weak<Shared>,
    id: StatusItemId,
    /// Whether the item's menu is open (between `menuWillOpen:` and
    /// `menuDidClose:`).
    tracking: Cell<bool>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; `StatusTarget` has
    // no `Drop` impl.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumStatusItemTarget"]
    #[ivars = TargetIvars]
    /// The action target of one status item's button.
    pub(super) struct StatusTarget;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for StatusTarget {}

    impl StatusTarget {
        // SAFETY: signature matches a standard `-(void)action:(id)sender`.
        #[unsafe(method(aluStatusItemClicked:))]
        fn clicked(&self, _sender: &AnyObject) {
            let Some(shared) = self.ivars().shared.upgrade() else {
                return;
            };
            let mtm = self.mtm();
            let button = match NSApplication::sharedApplication(mtm)
                .currentEvent()
                .map(|e| e.r#type())
            {
                Some(NSEventType::RightMouseUp | NSEventType::RightMouseDown) => {
                    PointerButton::Secondary
                }
                Some(NSEventType::OtherMouseUp | NSEventType::OtherMouseDown) => {
                    PointerButton::Middle
                }
                _ => PointerButton::Primary,
            };
            shared.status_item_clicked(self.ivars().id, button);
        }
    }

    // SAFETY: `NSMenuDelegate`'s methods are optional; the two implemented
    // match its signatures.
    unsafe impl NSMenuDelegate for StatusTarget {
        #[unsafe(method(menuWillOpen:))]
        fn menu_will_open(&self, _menu: &NSMenu) {
            self.ivars().tracking.set(true);
            if let Some(shared) = self.ivars().shared.upgrade() {
                shared.report_shown_status_menu(self.ivars().id);
            }
        }

        #[unsafe(method(menuDidClose:))]
        fn menu_did_close(&self, _menu: &NSMenu) {
            self.ivars().tracking.set(false);
            // Not from inside the menu's own close: the swap replaces the
            // menu that is closing. A zero-delay timer runs it once the
            // tracking loop has unwound.
            let shared = self.ivars().shared.clone();
            let id = self.ivars().id;
            let apply = block2::StackBlock::new(move |_timer: std::ptr::NonNull<NSTimer>| {
                if let Some(shared) = shared.upgrade() {
                    shared.apply_pending_status_item(id);
                }
            })
            .copy();
            // SAFETY: the block takes the timer, as the API requires; the
            // mode is Foundation's immutable common-modes constant.
            unsafe {
                let timer = NSTimer::timerWithTimeInterval_repeats_block(0.0, false, &apply);
                NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
            }
        }
    }
);

impl StatusTarget {
    fn new(mtm: MainThreadMarker, shared: Weak<Shared>, id: StatusItemId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TargetIvars {
            shared,
            id,
            tracking: Cell::new(false),
        });
        // SAFETY: `NSObject`'s `init` on an allocated instance with ivars.
        unsafe { msg_send![super(this), init] }
    }
}

impl Shared {
    /// `SetStatusItem`: show, update or (with `None`) remove an item.
    pub(super) fn set_status_item(
        self: &Rc<Self>,
        id: StatusItemId,
        item: Option<NativeStatusItem>,
    ) {
        let Some(model) = item else {
            let old = self.services.borrow_mut().status_items.items.remove(&id);
            if let Some(old) = old {
                self.unregister_menu_items(|e| {
                    old.menu_items.contains(&e.model.id) || old.replaced_items.contains(&e.model.id)
                });
                NSStatusBar::systemStatusBar().removeStatusItem(&old.item);
            }
            return;
        };
        let (mtm, delegate) = {
            let st = self.state.borrow();
            (st.mtm, st.delegate.clone())
        };
        let Some(delegate) = delegate else { return };
        // An item on screen: update it without pulling its menu from
        // under the user (see the module docs).
        let shown = {
            let services = self.services.borrow();
            services.status_items.items.get(&id).map(|e| {
                (
                    e.item.clone(),
                    e.target.ivars().tracking.get(),
                    e.model.menu.clone(),
                )
            })
        };
        if let Some((item, tracking, shown_menu)) = shown {
            if let Some(button) = item.button(mtm) {
                configure_button(&button, &model);
            }
            let in_place = matches!(
                (&shown_menu, &model.menu),
                (Some(shown), Some(new)) if shown.same_shape(new)
            );
            if in_place {
                self.update_status_menu_in_place(id, model);
                return;
            }
            if tracking {
                let mut services = self.services.borrow_mut();
                if let Some(entry) = services.status_items.items.get_mut(&id) {
                    entry.pending = Some(model);
                }
                return;
            }
        }
        self.replace_status_item(mtm, &delegate, id, model);
    }

    /// Show `model` on item `id`, building its menu afresh (a new item,
    /// or a menu of another shape while the menu is closed).
    fn replace_status_item(
        self: &Rc<Self>,
        mtm: MainThreadMarker,
        delegate: &super::delegate::AluDelegate,
        id: StatusItemId,
        model: NativeStatusItem,
    ) {
        let old = self.services.borrow_mut().status_items.items.remove(&id);
        let (item, target, old_menu_items, stale) = match old {
            Some(old) => (old.item, old.target, old.menu_items, old.replaced_items),
            None => {
                let item =
                    NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
                (
                    item,
                    StatusTarget::new(mtm, Rc::downgrade(self), id),
                    Vec::new(),
                    Vec::new(),
                )
            }
        };
        // The menu's item ids are new with every rebuild. The replaced
        // menu's stay registered until the next one.
        self.unregister_menu_items(|e| stale.contains(&e.model.id));
        let menu_items = self.apply_status_item(mtm, &item, &target, delegate, &model);
        self.services.borrow_mut().status_items.items.insert(
            id,
            StatusEntry {
                item,
                target,
                model,
                menu_items,
                replaced_items: old_menu_items,
                pending: None,
            },
        );
    }

    /// Tell the core which menu item `id` has on screen.
    fn report_shown_status_menu(self: &Rc<Self>, id: StatusItemId) {
        let item = self
            .services
            .borrow()
            .status_items
            .items
            .get(&id)
            .and_then(|e| e.menu_items.first().copied());
        if let Some(item) = item {
            self.dispatch(Event::StatusMenuShown { id, item });
        }
    }

    /// After a batch: report the open menus it updated in place.
    pub(super) fn report_shown_status_menus(self: &Rc<Self>) {
        let updated = std::mem::take(&mut self.services.borrow_mut().status_items.updated_open);
        for id in updated {
            self.report_shown_status_menu(id);
        }
    }

    /// `SetMenuItemState` for an item of a menu that waits for the open
    /// one to close.
    pub(super) fn set_pending_status_item_state(
        &self,
        id: MenuItemId,
        enabled: bool,
        checked: Option<bool>,
    ) {
        let mut services = self.services.borrow_mut();
        for entry in services.status_items.items.values_mut() {
            if let Some(menu) = entry.pending.as_mut().and_then(|m| m.menu.as_mut()) {
                if let Some(item) = find_item_mut(menu, id) {
                    item.enabled = enabled;
                    item.checked = checked;
                    return;
                }
            }
        }
    }

    /// The menu of item `id` closed: apply the model that waited for it.
    fn apply_pending_status_item(self: &Rc<Self>, id: StatusItemId) {
        let pending = {
            let mut services = self.services.borrow_mut();
            match services.status_items.items.get_mut(&id) {
                // Reopened meanwhile: it waits for the next close.
                Some(entry) if !entry.target.ivars().tracking.get() => entry.pending.take(),
                _ => None,
            }
        };
        let Some(model) = pending else { return };
        let (mtm, delegate) = {
            let st = self.state.borrow();
            (st.mtm, st.delegate.clone())
        };
        if let Some(delegate) = delegate {
            self.replace_status_item(mtm, &delegate, id, model);
        }
    }

    /// Apply `model`, whose menu has the shape of the one shown, to the
    /// shown menu's items: each takes its counterpart's title, shortcut,
    /// state and id (so a click reports the item as it now reads), and a
    /// pending model of another shape is dropped.
    fn update_status_menu_in_place(&self, id: StatusItemId, model: NativeStatusItem) {
        let (shown, old_ids) = {
            let services = self.services.borrow();
            let Some(entry) = services.status_items.items.get(&id) else {
                return;
            };
            (entry.model.menu.clone(), entry.menu_items.clone())
        };
        let (Some(shown), Some(new)) = (shown, model.menu.clone()) else {
            return;
        };
        // The shown items, in model order, with their native items.
        let natives: Vec<(Retained<NSMenuItem>, Option<objc2::runtime::Sel>)> = {
            let st = self.state.borrow();
            shown
                .items()
                .iter()
                .filter_map(|item| st.menu_items.get(&item.id))
                .map(|entry| (entry.item.clone(), entry.native_action))
                .collect()
        };
        let new_items: Vec<_> = new.items().into_iter().cloned().collect();
        if natives.len() != new_items.len() {
            return; // not registered as built: leave it
        }
        self.unregister_menu_items(|e| old_ids.contains(&e.model.id));
        let mut built = Vec::with_capacity(new_items.len());
        for ((native, native_action), model_item) in natives.into_iter().zip(new_items) {
            super::menu::update_item(&native, &model_item, native_action);
            built.push(super::menu::MenuItemEntry {
                item: native,
                model: model_item,
                native_action,
                opening: None,
            });
        }
        // Submenu titles.
        update_submenu_titles(&shown, &new, &self.status_menu(id));
        let ids = built.iter().map(|e| e.model.id).collect();
        self.register_menu_items(built);
        let menu = self.status_menu(id);
        let mut open = false;
        let mut services = self.services.borrow_mut();
        if let Some(entry) = services.status_items.items.get_mut(&id) {
            entry.menu_items = ids;
            entry.model = model;
            entry.pending = None;
            if entry.target.ivars().tracking.get() {
                open = true;
            }
        }
        if open {
            services.status_items.updated_open.push(id);
        }
        drop(services);
        if let Some(menu) = menu {
            menu.update();
        }
    }

    /// The `NSMenu` item `id` shows.
    fn status_menu(&self, id: StatusItemId) -> Option<Retained<NSMenu>> {
        let mtm = self.state.borrow().mtm;
        let item = self
            .services
            .borrow()
            .status_items
            .items
            .get(&id)?
            .item
            .clone();
        item.menu(mtm)
    }

    /// Put `model` on `item`'s button and menu; returns its menu's item ids.
    fn apply_status_item(
        self: &Rc<Self>,
        mtm: MainThreadMarker,
        item: &NSStatusItem,
        target: &StatusTarget,
        delegate: &super::delegate::AluDelegate,
        model: &NativeStatusItem,
    ) -> Vec<MenuItemId> {
        if let Some(button) = item.button(mtm) {
            configure_button(&button, model);
            match &model.menu {
                // The menu opens on mouse-down; the button sends nothing.
                // SAFETY: clearing a button's action is always valid.
                Some(_) => unsafe { button.setAction(None) },
                None => {
                    let target: &AnyObject = target;
                    // SAFETY: `aluStatusItemClicked:` is a one-argument
                    // action on the target, which the status entry keeps
                    // alive while the button (holding it weakly) exists.
                    unsafe {
                        button.setTarget(Some(target));
                        button.setAction(Some(sel!(aluStatusItemClicked:)));
                    }
                    button.sendActionOn(
                        NSEventMask::LeftMouseUp
                            | NSEventMask::RightMouseUp
                            | NSEventMask::OtherMouseUp,
                    );
                }
            }
        }
        let Some(menu_model) = &model.menu else {
            item.setMenu(None);
            return Vec::new();
        };
        let mut builder = MenuBuilder {
            mtm,
            delegate,
            opening: None,
            built: Vec::new(),
        };
        let menu = builder.menu(menu_model);
        let built = std::mem::take(&mut builder.built);
        drop(builder);
        let ids = built.iter().map(|e| e.model.id).collect();
        self.register_menu_items(built);
        // The target hears when the menu opens and closes (it is the
        // menu's weak delegate; the status entry keeps it alive).
        menu.setDelegate(Some(ProtocolObject::from_ref(target)));
        item.setMenu(Some(&menu));
        ids
    }

    /// A status item without a menu was clicked.
    fn status_item_clicked(self: &Rc<Self>, id: StatusItemId, button: PointerButton) {
        let known = self
            .services
            .borrow()
            .status_items
            .items
            .get(&id)
            .is_some_and(|e| e.model.menu.is_none());
        if known {
            self.dispatch(Event::StatusItemClicked { id, button });
        }
    }

    /// Whether menu item `id` belongs to a status item's menu (its choice
    /// reports no window).
    pub(super) fn is_status_menu_item(&self, id: MenuItemId) -> bool {
        self.services.borrow().status_items.owns_menu_item(id)
    }

    /// The native item for `id`, for the test driver.
    pub(super) fn status_item(&self, id: StatusItemId) -> Option<Retained<NSStatusItem>> {
        self.services
            .borrow()
            .status_items
            .items
            .get(&id)
            .map(|e| e.item.clone())
    }
}

/// Title, tooltip and icon on the item's button.
fn configure_button(button: &NSStatusBarButton, model: &NativeStatusItem) {
    button.setTitle(&NSString::from_str(&model.title));
    let tooltip = (!model.tooltip.is_empty()).then(|| NSString::from_str(&model.tooltip));
    button.setToolTip(tooltip.as_deref());
    let description = if model.title.is_empty() {
        &model.tooltip
    } else {
        &model.title
    };
    let image = model
        .icon
        .and_then(|icon| template_image(icon, description));
    button.setImage(image.as_deref());
    button.setImagePosition(if model.title.is_empty() {
        NSCellImagePosition::ImageOnly
    } else {
        NSCellImagePosition::ImageLeading
    });
    // An item with neither title nor icon would be invisible and
    // unnamed; its tooltip, if any, is its name.
    if model.title.is_empty() && image.is_none() && !model.tooltip.is_empty() {
        button.setTitle(&NSString::from_str(&model.tooltip));
    }
}

/// `icon` as a template image for the menu bar (which tints it for light,
/// dark and highlighted states), described for accessibility as
/// `description`; `None` when the system has no symbol for it.
fn template_image(icon: Icon, description: &str) -> Option<Retained<NSImage>> {
    let name = super::icons::sf_symbol(icon)?;
    let image = super::icons::symbol_image(name, None, None)?;
    image.setTemplate(true);
    if !description.is_empty() {
        image.setAccessibilityDescription(Some(&NSString::from_str(description)));
    }
    Some(image)
}

/// The item `id` of `menu` or its submenus.
fn find_item_mut(menu: &mut NativeMenu, id: MenuItemId) -> Option<&mut NativeMenuItem> {
    menu.entries.iter_mut().find_map(|entry| match entry {
        NativeMenuEntry::Item(item) if item.id == id => Some(item),
        NativeMenuEntry::Submenu(sub) => find_item_mut(sub, id),
        _ => None,
    })
}

/// Retitle the submenus of `native` (showing `shown`) as `new` titles
/// them; both have the same shape.
fn update_submenu_titles(shown: &NativeMenu, new: &NativeMenu, native: &Option<Retained<NSMenu>>) {
    let Some(native) = native else { return };
    for (index, (a, b)) in shown.entries.iter().zip(&new.entries).enumerate() {
        if let (NativeMenuEntry::Submenu(a), NativeMenuEntry::Submenu(b)) = (a, b) {
            if let Some(item) = native.itemAtIndex(index as isize) {
                if a.title != b.title {
                    item.setTitle(&NSString::from_str(&b.title));
                }
                let sub = item.submenu();
                if let Some(sub) = &sub {
                    if a.title != b.title {
                        sub.setTitle(&NSString::from_str(&b.title));
                    }
                }
                update_submenu_titles(a, b, &sub);
            }
        }
    }
}
