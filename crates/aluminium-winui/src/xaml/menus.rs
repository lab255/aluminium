//! The app's menu bar: a WinUI `MenuBar` above the content of each window.

use std::collections::HashMap;
use std::rc::Rc;

use aluminium_core::protocol::{
    Event, Key, MenuItemId, Modifiers, NativeMenu, NativeMenuEntry, NativeMenuItem, Shortcut,
    WindowId as CoreWindow,
};
use windows_collections::IVector;
use windows_core::{EventRevoker, Interface};

use super::app::Session;
use super::Result;
use crate::bindings::*;
use crate::handler;

/// The height of WinUI's bar, before it is laid out.
const HEIGHT: f32 = 40.0;

pub(crate) struct Bar {
    // Before the elements they listen to.
    _events: Vec<EventRevoker>,
    items: HashMap<u64, MenuFlyoutItem>,
    bar: MenuBar,
}

impl Bar {
    pub(crate) fn height(&self) -> f32 {
        let read = self
            .bar
            .cast::<IFrameworkElement>()
            .and_then(|e| e.ActualHeight());
        match read {
            Ok(height) if height > 0.0 => height as f32,
            _ => HEIGHT,
        }
    }
}

fn accelerator(shortcut: Shortcut) -> Option<Result<KeyboardAccelerator>> {
    let key = match shortcut.key {
        Key::Character(c) if c.is_ascii_alphanumeric() => VirtualKey(c.to_ascii_uppercase() as i32),
        Key::F(n @ 1..=24) => VirtualKey(VirtualKey::F1.0 + i32::from(n) - 1),
        Key::Delete => VirtualKey::Delete,
        Key::Enter => VirtualKey::Enter,
        _ => return None,
    };
    let mut modifiers = VirtualKeyModifiers::None;
    for (ours, theirs) in [
        (Modifiers::CONTROL, VirtualKeyModifiers::Control),
        (Modifiers::SHIFT, VirtualKeyModifiers::Shift),
        (Modifiers::ALT, VirtualKeyModifiers::Menu),
        (Modifiers::META, VirtualKeyModifiers::Windows),
    ] {
        if shortcut.modifiers.contains(ours) {
            modifiers = VirtualKeyModifiers(modifiers.0 | theirs.0);
        }
    }
    Some((|| {
        let accelerator = KeyboardAccelerator::new()?;
        accelerator.SetKey(key)?;
        accelerator.SetModifiers(modifiers)?;
        Ok(accelerator)
    })())
}

struct Builder<'a> {
    session: &'a Rc<Session>,
    window: CoreWindow,
    events: Vec<EventRevoker>,
    items: HashMap<u64, MenuFlyoutItem>,
    missing: &'a mut Vec<String>,
}

impl Builder<'_> {
    fn item(&mut self, item: &NativeMenuItem) -> Result<MenuFlyoutItemBase> {
        if item.role.is_some() || !item.action {
            self.missing
                .push(format!("the menu item {:?} with a role", item.title));
        }
        let made: MenuFlyoutItem = match item.checked {
            Some(on) => {
                let toggle = ToggleMenuFlyoutItem::new()?;
                toggle.SetIsChecked(on)?;
                toggle.cast()?
            }
            None => MenuFlyoutItem::new()?,
        };
        made.SetText(&item.title)?;
        made.cast::<IControl>()?.SetIsEnabled(item.enabled)?;
        if let Some(shortcut) = item.shortcut {
            match accelerator(shortcut) {
                Some(accelerator) => made
                    .cast::<IUIElement>()?
                    .KeyboardAccelerators()?
                    .Append(&accelerator?)?,
                None => self.missing.push(format!("the shortcut {shortcut:?}")),
            }
        }
        let (me, window, id) = (Rc::downgrade(self.session), self.window, item.id);
        self.events.push(made.Click(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.emit(Event::MenuAction {
                    item: id,
                    window: Some(window),
                });
            }
        }))?);
        self.items.insert(item.id.0, made.clone());
        made.cast()
    }

    fn entries(
        &mut self,
        entries: &[NativeMenuEntry],
        to: &IVector<MenuFlyoutItemBase>,
    ) -> Result<()> {
        for entry in entries {
            let made = match entry {
                NativeMenuEntry::Item(item) => self.item(item)?,
                NativeMenuEntry::Submenu(menu) => {
                    let sub = MenuFlyoutSubItem::new()?;
                    sub.SetText(&menu.title)?;
                    self.entries(&menu.entries, &sub.Items()?)?;
                    sub.cast()?
                }
                _ => MenuFlyoutSeparator::new()?.cast()?,
            };
            to.Append(&made)?;
        }
        Ok(())
    }
}

pub(crate) fn set_bar(
    session: &Rc<Session>,
    menus: Option<Vec<NativeMenu>>,
    missing: &mut Vec<String>,
) -> Result<()> {
    session.menus.borrow_mut().clone_from(&menus);
    let windows: Vec<(CoreWindow, StackPanel)> = {
        let windows = session.windows.borrow();
        let all = windows.iter();
        all.map(|(id, w)| (CoreWindow(*id), w.column.clone()))
            .collect()
    };
    for (id, column) in windows {
        let children = column.cast::<IPanel>()?.Children()?;
        let old = session
            .windows
            .borrow_mut()
            .get_mut(&id.0)
            .and_then(|w| w.menu_bar.take());
        if old.is_some() {
            children.RemoveAt(0)?;
        }
        drop(old);
        let Some(menus) = &menus else { continue };
        let bar = MenuBar::new()?;
        let mut builder = Builder {
            session,
            window: id,
            events: Vec::new(),
            items: HashMap::new(),
            missing,
        };
        for menu in menus {
            let item = MenuBarItem::new()?;
            item.SetTitle(&menu.title)?;
            builder.entries(&menu.entries, &item.Items()?)?;
            bar.Items()?.Append(&item)?;
        }
        let (events, items) = (builder.events, builder.items);
        children.InsertAt(0, &bar.cast::<UIElement>()?)?;
        if let Some(window) = session.windows.borrow_mut().get_mut(&id.0) {
            window.menu_bar = Some(Bar {
                _events: events,
                items,
                bar,
            });
        }
        session.resized(id);
    }
    Ok(())
}

pub(crate) fn set_state(
    session: &Session,
    item: MenuItemId,
    enabled: bool,
    checked: Option<bool>,
) -> Result<()> {
    for window in session.windows.borrow().values() {
        let Some(made) = window.menu_bar.as_ref().and_then(|b| b.items.get(&item.0)) else {
            continue;
        };
        made.cast::<IControl>()?.SetIsEnabled(enabled)?;
        if let (Some(on), Ok(toggle)) = (checked, made.cast::<IToggleMenuFlyoutItem>()) {
            toggle.SetIsChecked(on)?;
        }
    }
    Ok(())
}
