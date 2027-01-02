//! An open menu is a snapshot: nothing in it changes from the moment it
//! opens until it has closed and its choice, if any, has been sent.
//!
//! AppKit tracks a menu in a run loop of its own, which goes on running the
//! app's timers and posted work, and sends a chosen item's action only
//! after the menu has blinked and closed, about half a second after the
//! choice. Changing an `NSMenuItem` meanwhile changes what the choice does,
//! and nothing AppKit says afterwards tells what the user saw.
//!
//! So every menu update (`SetMenuBar`, `SetStatusItem`, `SetMenuItemState`)
//! is held from `NSMenuDidBeginTrackingNotification` on, whichever of the
//! process's menus it names: the bar, a status item's menu, a context menu
//! (submenus are part of their root's tracking). Once the last open menu
//! has ended tracking, the loop that tracked it returns, having sent the
//! action; the updates are applied as the app's own loop next turns, before
//! it takes an event that could open a menu again.

use std::rc::Rc;

use aluminium_core::backend::HeldMenuUpdates;
use aluminium_core::protocol::{Event, MenuItemId, Mutation, NativeMenu};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{sel, Message};
use objc2_app_kit::{
    NSApplication, NSMenu, NSMenuDidBeginTrackingNotification, NSMenuDidEndTrackingNotification,
    NSModalPanelRunLoopMode,
};
use objc2_foundation::{NSArray, NSDefaultRunLoopMode, NSNotificationCenter, NSRunLoop};

use super::app::Shared;
use super::delegate::AluDelegate;

/// The open menus, and the updates that wait for them.
#[derive(Default)]
pub(super) struct MenuTracking {
    /// The root menus being tracked.
    open: Vec<Retained<NSMenu>>,
    /// Set from the end of tracking until the updates are applied.
    closing: bool,
    /// Whether an alert with no window was up when the menu opened.
    alert: bool,
    held: HeldMenuUpdates,
}

impl MenuTracking {
    /// Whether updates wait.
    fn holds(&self) -> bool {
        !self.open.is_empty() || self.closing
    }

    /// Whether the menus are blocked by the alert with no window, `up` now:
    /// an open menu stays as it opened.
    pub(super) fn blocked_by_alert(&self, up: bool) -> bool {
        if self.holds() {
            self.alert
        } else {
            up
        }
    }
}

/// Have the delegate told when any menu of the process begins and ends
/// tracking.
pub(super) fn observe(delegate: &AluDelegate) {
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: the selectors are defined on `AluDelegate` and take the
    // notification; the centre drops the observer when it deallocates, and
    // the names are AppKit's immutable constants.
    unsafe {
        center.addObserver_selector_name_object(
            delegate,
            sel!(aluMenuOpened:),
            Some(NSMenuDidBeginTrackingNotification),
            None,
        );
        center.addObserver_selector_name_object(
            delegate,
            sel!(aluMenuClosed:),
            Some(NSMenuDidEndTrackingNotification),
            None,
        );
    }
}

impl Shared {
    /// A `SetMenuBar`, `SetStatusItem` or `SetMenuItemState`: apply it, or
    /// hold it while a menu is open.
    pub(super) fn update_menus(self: &Rc<Self>, update: Mutation) {
        let holds = {
            let st = self.state.borrow();
            // A context menu that is yet to open takes its batch's changes.
            let unopened = match (&update, &st.context_pending) {
                (Mutation::SetMenuItemState { item, .. }, Some(pending)) => st
                    .menu_items
                    .get(item)
                    .is_some_and(|entry| entry.opening == Some(pending.opening)),
                _ => false,
            };
            st.menu_tracking.holds() && !unopened
        };
        if let Mutation::SetStatusItem { id, item: None } = &update {
            // Gone, not changed: its menu closes, and runs nothing.
            let mut st = self.state.borrow_mut();
            st.menu_tracking.held.forget_status_item(*id);
            drop(st);
            let mtm = self.state.borrow().mtm;
            if let Some(menu) = self.status_item(*id).and_then(|item| item.menu(mtm)) {
                self.cancel_menus(|open| std::ptr::eq(open, &*menu));
            }
            self.apply_menu_update(update);
            return;
        }
        if !holds {
            self.apply_menu_update(update);
            return;
        }
        if let Mutation::SetStatusItem {
            id,
            item: Some(item),
        } = &update
        {
            // Its title and icon are not in the menu.
            self.configure_status_button(*id, item);
        }
        let st = &mut *self.state.borrow_mut();
        let applied = |item| st.menu_items.contains_key(&item);
        st.menu_tracking.held.hold(update, applied);
    }

    /// Close the open menus that `which` names, with no choice.
    pub(super) fn cancel_menus(&self, which: impl Fn(&NSMenu) -> bool) {
        let open = self.state.borrow().menu_tracking.open.clone();
        for menu in open.iter().filter(|menu| which(menu)) {
            menu.cancelTracking();
        }
    }

    fn apply_menu_update(self: &Rc<Self>, update: Mutation) {
        match update {
            Mutation::SetMenuBar { menus, .. } => self.set_menu_bar(menus),
            Mutation::SetStatusItem { id, item } => self.set_status_item(id, item),
            Mutation::SetMenuItemState {
                item,
                enabled,
                checked,
            } => self.set_menu_item_state(item, enabled, checked),
            other => aluminium_core::unhandled!("appkit", "Mutation", &other),
        }
    }

    /// `menu` came on screen: from now on it is a snapshot. The core keeps
    /// the commands of the bar or status menu the user sees.
    pub(super) fn menu_opened(self: &Rc<Self>, menu: &NSMenu) {
        let mtm = {
            let mut st = self.state.borrow_mut();
            let alert = st.app_alert.is_some();
            let tracking = &mut st.menu_tracking;
            if !tracking.holds() {
                tracking.alert = alert;
            }
            tracking.open.push(menu.retain());
            st.mtm
        };
        let windows: Vec<_> = {
            let st = self.state.borrow();
            st.windows.values().map(|w| w.window.clone()).collect()
        };
        for window in windows {
            if let Ok(window) = window.downcast::<super::window::AluWindow>() {
                window.search_focus_over();
            }
        }
        let first = |menus: &[NativeMenu]| -> Option<MenuItemId> {
            menus
                .iter()
                .flat_map(NativeMenu::items)
                .next()
                .map(|i| i.id)
        };
        let bar = NSApplication::sharedApplication(mtm).mainMenu();
        let event = if bar.is_some_and(|bar| std::ptr::eq(&*bar, menu)) {
            let st = self.state.borrow();
            let item = st.menu_bar.as_deref().and_then(first);
            item.map(|item| Event::MenuBarShown { item })
        } else {
            self.status_item_with_menu(menu).and_then(|(id, model)| {
                let item = first(std::slice::from_ref(&model))?;
                Some(Event::StatusMenuShown { id, item })
            })
        };
        if let Some(event) = event {
            self.dispatch(event);
        }
    }

    /// `menu` closed. Its action, if the user chose, comes before the loop
    /// that tracked it returns.
    pub(super) fn menu_closed(self: &Rc<Self>, menu: &NSMenu) {
        {
            let mut st = self.state.borrow_mut();
            let open = &mut st.menu_tracking.open;
            let at = open.iter().position(|m| std::ptr::eq(&**m, menu));
            let Some(at) = at else { return };
            open.remove(at);
            if !open.is_empty() {
                return;
            }
        }
        self.state.borrow_mut().menu_tracking.closing = true;
        let weak = Rc::downgrade(self);
        let release = RcBlock::new(move || {
            if let Some(shared) = weak.upgrade() {
                shared.release_menu_updates();
            }
        });
        // Not in the tracking loop's mode. An alert the action opens may
        // run one of its own.
        // SAFETY: the modes are immutable constants; the block takes and
        // returns nothing, as the API requires.
        unsafe {
            let modes = NSArray::from_slice(&[NSDefaultRunLoopMode, NSModalPanelRunLoopMode]);
            NSRunLoop::currentRunLoop().performInModes_block(&modes, &release);
        }
    }

    /// Apply what waited for the menus to close, unless one is open, and
    /// have the core drop the commands of a bar replaced meanwhile: the
    /// choice, if any, has been sent.
    pub(super) fn release_menu_updates(self: &Rc<Self>) {
        let held = {
            let mut st = self.state.borrow_mut();
            let tracking = &mut st.menu_tracking;
            if !tracking.open.is_empty() || !std::mem::take(&mut tracking.closing) {
                return;
            }
            tracking.held.take()
        };
        for update in held {
            self.apply_menu_update(update);
        }
        let batch = self.core.menu_bar_closed();
        if !batch.is_empty() {
            self.apply(batch);
        }
    }
}
