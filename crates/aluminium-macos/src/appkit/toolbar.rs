//! `SetToolbar` on `NSToolbar`: the window's toolbar from the core's model.
//!
//! Every `SetToolbar` builds a new `NSToolbar` (item ids are new each
//! time, as for menus) under an identifier of its own, so AppKit never
//! shares or restores a configuration between them, and the user cannot
//! customise it: the model is the app's.
//!
//! Placements map to AppKit's regions (`DESIGN_SYSTEM.md` §5.2), in this
//! order:
//!
//! ```text
//! [sidebar toggles] | [navigation] ⟷ [principal] ⟷ [primary] [secondary] [search]
//! ```
//!
//! `|` is an `NSTrackingSeparatorToolbarItem` bound to the window's first
//! split view's first divider when it has one, so items over the sidebar
//! stay over it as the divider moves (Finder, Mail); a navigation item
//! with the `Sidebar` icon goes before it. When the split view is hosted
//! in an `NSSplitViewController` (`sidebar.rs`), `|` is AppKit's own
//! sidebar tracking separator instead, the title stays visible (AppKit
//! places it past the separator), and the `Sidebar` item also sends
//! `toggleSidebar:` to the controller. `⟷` is a flexible space; the
//! principal items are the toolbar's centred items. Secondary items give
//! way first when the window is too narrow, into AppKit's overflow menu.
//!
//! Buttons are standard toolbar items (an SF Symbol from their icon, or
//! their title as a bordered button), toggles a pressed-state button in
//! the item, and the search item an `NSSearchToolbarItem`. Each item's tag
//! is its `ToolbarItemId`, so an action from a toolbar replaced since is
//! recognised as stale and ignored.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    Event, Icon, NativeToolbar, NativeToolbarItem, ToolbarItemId, ToolbarItemKind,
    ToolbarPlacement, WindowId,
};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSButton, NSButtonType, NSControl, NSControlStateValueOff,
    NSControlStateValueOn, NSControlTextEditingDelegate, NSEventType, NSMenuItem, NSResponder,
    NSSearchField, NSSearchFieldDelegate, NSSearchToolbarItem, NSSplitView, NSTextField,
    NSTextFieldDelegate, NSToolbar, NSToolbarDelegate, NSToolbarDisplayMode,
    NSToolbarFlexibleSpaceItemIdentifier, NSToolbarItem, NSToolbarItemIdentifier,
    NSToolbarItemVisibilityPriorityLow, NSToolbarSidebarTrackingSeparatorItemIdentifier,
    NSToolbarSpaceItemIdentifier, NSTrackingSeparatorToolbarItem, NSView, NSWindow,
    NSWindowTitleVisibility,
};
use objc2_foundation::{
    NSArray, NSNotification, NSNumber, NSObject, NSObjectProtocol, NSRange, NSSet, NSString,
};

use super::app::Shared;
use super::widget::NativeWidget;

/// A window's toolbar: the native toolbar and its delegate, which owns
/// the items.
pub(super) struct Toolbar {
    pub(super) toolbar: Retained<NSToolbar>,
    pub(super) delegate: Retained<ToolbarDelegate>,
}

thread_local! {
    /// `MacosTestDriver::reveal_toolbar_search_always`.
    pub(super) static REVEAL_ALWAYS: Cell<bool> = const { Cell::new(false) };
}

pub(super) struct ToolbarIvars {
    shared: Weak<Shared>,
    window: WindowId,
    /// The model, with each item's current state.
    model: RefCell<Vec<NativeToolbarItem>>,
    /// The native items, by identifier, built with the toolbar.
    items: RefCell<HashMap<String, Retained<NSToolbarItem>>>,
    /// The identifiers in display order.
    order: RefCell<Vec<Retained<NSString>>>,
    /// The search fields' text as last reported, by item.
    search_text: RefCell<HashMap<u64, String>>,
    /// The search items moved to the toolbar's end to be on screen, until
    /// their search is over (`reveal`), each with its own place: how many
    /// items it comes after, the tracking separator not counted.
    revealed: RefCell<HashMap<u64, usize>>,
    /// Set while this backend changes an item, so AppKit's echo is not
    /// reported.
    quiet: Cell<bool>,
    /// The split view the tracking separator follows (its address; 0 for
    /// none), to rebuild when the window's first split view changes.
    tracked: Cell<usize>,
    /// The separator is AppKit's sidebar tracking separator, for a split
    /// view hosted in an `NSSplitViewController`.
    system: Cell<bool>,
}

/// What the toolbar's tracking separator follows.
#[derive(Clone, Copy)]
pub(super) enum Tracking<'a> {
    None,
    /// The first divider of a split view of our own.
    Split(&'a NSSplitView),
    /// The sidebar of the `NSSplitViewController` hosting this split view
    /// (`sidebar.rs`): AppKit's sidebar tracking separator.
    Sidebar(&'a NSSplitView),
}

impl Tracking<'_> {
    /// The split view's address (0 for none) and whether the separator is
    /// AppKit's.
    fn key(self) -> (usize, bool) {
        match self {
            Tracking::None => (0, false),
            Tracking::Split(s) => (s as *const NSSplitView as usize, false),
            Tracking::Sidebar(s) => (s as *const NSSplitView as usize, true),
        }
    }
}

define_class!(
    // SAFETY: NSSearchField has no subclassing requirements; no `Drop` impl.
    #[unsafe(super(NSSearchField, NSTextField, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumToolbarSearchField"]
    /// A search item's field. `beginSearchInteraction` sends it
    /// `selectText:` when its animation ends, which would take the focus
    /// from whatever the app or the user focused in the meantime.
    struct ToolbarSearchField;

    impl ToolbarSearchField {
        // SAFETY: overrides NSTextField's method with the same signature.
        #[unsafe(method(selectText:))]
        fn select_text(&self, sender: Option<&AnyObject>) {
            let late = self
                .window()
                .and_then(|window| window.downcast::<super::window::AluWindow>().ok())
                .is_some_and(|window| window.late_reveal_focus(self));
            if !late {
                // SAFETY: the superclass implementation, same argument.
                let _: () = unsafe { msg_send![super(self), selectText: sender] };
            }
        }
    }
);

impl ToolbarSearchField {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        // SAFETY: NSView's plain initializer.
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no `Drop` impl.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumToolbarDelegate"]
    #[ivars = ToolbarIvars]
    /// Supplies a toolbar's items and turns their actions into events.
    pub(super) struct ToolbarDelegate;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for ToolbarDelegate {}

    impl ToolbarDelegate {
        /// A button or toggle was clicked (or its overflow menu item
        /// chosen).
        #[unsafe(method(aluToolbarItem:))]
        fn alu_toolbar_item(&self, sender: &AnyObject) {
            // SAFETY: every sender (toolbar item, button, menu item) has
            // an NSInteger `tag`.
            let tag: isize = unsafe { msg_send![sender, tag] };
            self.activate(ToolbarItemId(tag as u64));
        }

        /// See [`ToolbarDelegate::conceal`].
        #[unsafe(method(aluConcealSearch:))]
        fn alu_conceal_search(&self, id: &NSNumber) {
            self.conceal_now(ToolbarItemId(id.as_u64()));
        }

        /// The search field's action: Return, or the clear button.
        #[unsafe(method(aluToolbarSearch:))]
        fn alu_toolbar_search(&self, sender: &NSSearchField) {
            let item = ToolbarItemId(sender.tag() as u64);
            self.search_edited(item, &sender.stringValue().to_string());
            let mtm = self.mtm();
            let returned = NSApplication::sharedApplication(mtm)
                .currentEvent()
                .is_some_and(|e| {
                    e.r#type() == NSEventType::KeyDown && matches!(e.keyCode(), 36 | 76)
                });
            if returned {
                self.activate(item);
            }
        }
    }

    // SAFETY: the signatures match the protocol's methods.
    unsafe impl NSToolbarDelegate for ToolbarDelegate {
        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn toolbar_item_for_identifier(
            &self,
            _toolbar: &NSToolbar,
            identifier: &NSToolbarItemIdentifier,
            _inserted: bool,
        ) -> Option<Retained<NSToolbarItem>> {
            self.ivars().items.borrow().get(&identifier.to_string()).cloned()
        }

        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn default_identifiers(&self, _toolbar: &NSToolbar) -> Retained<NSArray<NSToolbarItemIdentifier>> {
            self.identifiers()
        }

        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn allowed_identifiers(&self, _toolbar: &NSToolbar) -> Retained<NSArray<NSToolbarItemIdentifier>> {
            self.identifiers()
        }
    }

    // SAFETY: `NSControlTextEditingDelegate` has no safety requirements.
    unsafe impl NSControlTextEditingDelegate for ToolbarDelegate {
        /// Every edit of a search field.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, notification: &NSNotification) {
            let Some(field) = notification
                .object()
                .and_then(|o| o.downcast::<NSSearchField>().ok())
            else {
                return;
            };
            self.search_edited(ToolbarItemId(field.tag() as u64), &field.stringValue().to_string());
        }

        /// A search field lost the focus: with no text, its search is over.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(controlTextDidEndEditing:))]
        fn control_text_did_end_editing(&self, notification: &NSNotification) {
            if let Some(field) = notification
                .object()
                .and_then(|o| o.downcast::<NSSearchField>().ok())
            {
                self.conceal(ToolbarItemId(field.tag() as u64));
            }
        }
    }

    // SAFETY: no safety requirements.
    unsafe impl NSTextFieldDelegate for ToolbarDelegate {}
    // SAFETY: no safety requirements.
    unsafe impl NSSearchFieldDelegate for ToolbarDelegate {}
);

/// The identifier of model item `id`.
fn identifier(id: ToolbarItemId) -> String {
    format!("aluminium.item.{}", id.0)
}

const TRACKING_IDENTIFIER: &str = "aluminium.tracking-separator";

/// Whether `id` is a tracking separator's, ours or AppKit's.
fn is_tracking(id: &NSString) -> bool {
    // SAFETY: AppKit's item identifier constant.
    let system = unsafe { NSToolbarSidebarTrackingSeparatorItemIdentifier };
    id.to_string() == TRACKING_IDENTIFIER || *id == *system
}

/// A tracking separator bound to `split`'s first divider, and its
/// identifier.
fn tracking_separator(split: &NSSplitView) -> (Retained<NSString>, Retained<NSToolbarItem>) {
    // (AppKit's sidebar separator, `NSToolbarSidebarTrackingSeparator
    // ItemIdentifier`, is a standard item: AppKit builds it itself.)
    let id = NSString::from_str(TRACKING_IDENTIFIER);
    let separator =
        NSTrackingSeparatorToolbarItem::trackingSeparatorToolbarItemWithIdentifier_splitView_dividerIndex(
            &id, split, 0,
        );
    (id, separator.into_super())
}

/// The title visibility for a toolbar whose delegate says `hidden`.
fn title_visibility(hidden: bool) -> NSWindowTitleVisibility {
    if hidden {
        NSWindowTitleVisibility::Hidden
    } else {
        NSWindowTitleVisibility::Visible
    }
}

/// A fresh identifier for each toolbar this process builds.
fn toolbar_identifier(window: WindowId) -> Retained<NSString> {
    thread_local!(static BUILT: Cell<u64> = const { Cell::new(0) });
    let n = BUILT.with(|b| {
        b.set(b.get() + 1);
        b.get()
    });
    NSString::from_str(&format!("aluminium.toolbar.{}.{n}", window.0))
}

impl ToolbarDelegate {
    fn new(mtm: MainThreadMarker, shared: Weak<Shared>, window: WindowId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ToolbarIvars {
            shared,
            window,
            model: RefCell::new(Vec::new()),
            items: RefCell::new(HashMap::new()),
            order: RefCell::new(Vec::new()),
            search_text: RefCell::new(HashMap::new()),
            revealed: RefCell::new(HashMap::new()),
            quiet: Cell::new(false),
            tracked: Cell::new(0),
            system: Cell::new(false),
        });
        // SAFETY: NSObject's `init` on an allocated instance.
        unsafe { msg_send![super(this), init] }
    }

    /// The identifiers in display order, for AppKit.
    fn identifiers(&self) -> Retained<NSArray<NSToolbarItemIdentifier>> {
        let order = self.ivars().order.borrow();
        let refs: Vec<&NSString> = order.iter().map(|s| &**s).collect();
        NSArray::from_slice(&refs)
    }

    /// The model item `id`, if it is in this toolbar.
    fn model_item(&self, id: ToolbarItemId) -> Option<NativeToolbarItem> {
        self.ivars()
            .model
            .borrow()
            .iter()
            .find(|i| i.id == id)
            .cloned()
    }

    /// Whether an alert blocks this toolbar's window.
    fn refused(&self, shared: &Shared) -> bool {
        shared.refuse_input(shared.native_window(self.ivars().window))
    }

    /// Report `ToolbarAction` for an enabled item of this toolbar.
    fn activate(&self, id: ToolbarItemId) {
        if self.ivars().quiet.get() {
            return;
        }
        let Some(item) = self.model_item(id) else {
            return; // a stale id: the toolbar was replaced
        };
        if !item.enabled {
            return;
        }
        let shared = self.ivars().shared.upgrade();
        if shared.is_some_and(|shared| self.refused(&shared)) {
            if let Some(checked) = item.checked {
                self.show_checked(id, checked);
            }
            return;
        }
        if item.placement == ToolbarPlacement::Navigation && item.icon == Some(Icon::Sidebar) {
            if let Some(host) = self
                .ivars()
                .shared
                .upgrade()
                .and_then(|shared| shared.sidebar_host_of(self.ivars().window))
            {
                // SAFETY: the controller's action, sent with no sender as
                // a menu item without one does.
                unsafe { host.controller.toggleSidebar(None) };
            }
        }
        // A toggle shows the state the core sends, not AppKit's flip.
        if let Some(checked) = item.checked {
            self.show_checked(id, checked);
        }
        if let Some(shared) = self.ivars().shared.upgrade() {
            shared.dispatch(Event::ToolbarAction {
                window: self.ivars().window,
                item: id,
            });
        }
    }

    /// Report a search field's text when it differs from the last report.
    fn search_edited(&self, id: ToolbarItemId, text: &str) {
        if self.ivars().quiet.get() || self.model_item(id).is_none_or(|i| !i.enabled) {
            return;
        }
        let shared = self.ivars().shared.upgrade();
        if shared.is_some_and(|shared| self.refused(&shared)) {
            let last = self.ivars().search_text.borrow().get(&id.0).cloned();
            self.set_search_text(id, &last.unwrap_or_default());
            return;
        }
        let changed = self
            .ivars()
            .search_text
            .borrow_mut()
            .insert(id.0, text.to_string())
            .is_none_or(|old| old != text);
        if changed {
            if let Some(shared) = self.ivars().shared.upgrade() {
                shared.dispatch(Event::ToolbarSearchChanged {
                    window: self.ivars().window,
                    item: id,
                    text: text.to_string(),
                });
            }
        }
    }

    /// The model items, with their current state.
    pub(super) fn model(&self) -> Vec<NativeToolbarItem> {
        self.ivars().model.borrow().clone()
    }

    /// The native item for model item `id`.
    pub(super) fn native_item(&self, id: ToolbarItemId) -> Option<Retained<NSToolbarItem>> {
        self.ivars().items.borrow().get(&identifier(id)).cloned()
    }

    /// The identifiers in display order.
    pub(super) fn order(&self) -> Vec<String> {
        self.ivars()
            .order
            .borrow()
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    /// Build every native item and the display order from `model`, with a
    /// tracking separator for `tracking`.
    fn build(&self, model: Vec<NativeToolbarItem>, tracking: Tracking<'_>) {
        let mtm = self.mtm();
        let mut items = HashMap::new();
        let mut groups: HashMap<u8, Vec<Retained<NSString>>> = HashMap::new();
        // SAFETY: AppKit's item identifier constants.
        let (flexible, space) = unsafe {
            (
                NSToolbarFlexibleSpaceItemIdentifier,
                NSToolbarSpaceItemIdentifier,
            )
        };
        let mut search_text = HashMap::new();
        for item in &model {
            let group = match item.placement {
                ToolbarPlacement::Navigation if item.icon == Some(Icon::Sidebar) => 0,
                ToolbarPlacement::Navigation => 1,
                ToolbarPlacement::Principal => 2,
                ToolbarPlacement::Primary => 3,
                ToolbarPlacement::Secondary => 4,
                ToolbarPlacement::Search => 5,
                _ => 3,
            };
            let id = match &item.kind {
                ToolbarItemKind::FlexibleSpace => flexible.retain(),
                ToolbarItemKind::Separator => space.retain(),
                ToolbarItemKind::Search { placeholder } => {
                    let native = self.search_item(item, placeholder);
                    search_text.insert(item.id.0, String::new());
                    let id = NSString::from_str(&identifier(item.id));
                    items.insert(id.to_string(), native);
                    id
                }
                ToolbarItemKind::Button | _ => {
                    let native = self.button_item(mtm, item);
                    let id = NSString::from_str(&identifier(item.id));
                    items.insert(id.to_string(), native);
                    id
                }
            };
            groups.entry(group).or_default().push(id);
        }
        let mut take = |g: u8| groups.remove(&g).unwrap_or_default();
        let mut order: Vec<Retained<NSString>> = take(0);
        let (tracked, system) = tracking.key();
        self.ivars().tracked.set(tracked);
        self.ivars().system.set(system);
        match tracking {
            Tracking::Split(split) => {
                let (id, separator) = tracking_separator(split);
                items.insert(id.to_string(), separator);
                order.push(id);
            }
            // SAFETY: AppKit's item identifier constant.
            Tracking::Sidebar(_) => {
                order.push(unsafe { NSToolbarSidebarTrackingSeparatorItemIdentifier }.retain())
            }
            Tracking::None => {}
        }
        order.extend(take(1));
        let principal = take(2);
        if !principal.is_empty() {
            order.push(flexible.retain());
            order.extend(principal.iter().cloned());
        }
        order.push(flexible.retain());
        order.extend(take(3));
        order.extend(take(4));
        order.extend(take(5));
        *self.ivars().model.borrow_mut() = model;
        *self.ivars().items.borrow_mut() = items;
        *self.ivars().order.borrow_mut() = order;
        *self.ivars().search_text.borrow_mut() = search_text;
    }

    /// Whether the toolbar has a sidebar toggle (a navigation item with the
    /// `Sidebar` icon): the app's sign that its first split pane is a
    /// sidebar.
    fn has_sidebar_toggle(&self) -> bool {
        self.ivars()
            .model
            .borrow()
            .iter()
            .any(|i| i.placement == ToolbarPlacement::Navigation && i.icon == Some(Icon::Sidebar))
    }

    /// Whether the window's title is hidden: with a tracking separator
    /// after a sidebar toggle. A unified toolbar puts the title at its
    /// leading edge, before the items; AppKit moves it past the tracking
    /// separator only for a sidebar owned by an `NSSplitViewController`.
    /// With a split view of our own the title would push the sidebar's
    /// items past the divider, so the title is hidden, as sidebar windows
    /// do. Without a sidebar toggle nothing goes over the sidebar and the
    /// title stays. The window keeps its title either way (the Window
    /// menu, assistive technology).
    fn hides_title(&self) -> bool {
        self.ivars().tracked.get() != 0 && !self.ivars().system.get() && self.has_sidebar_toggle()
    }

    /// Point the tracking separator at `tracking`, in place: re-bind it,
    /// swap it for AppKit's sidebar separator or back, insert it or remove
    /// it, leaving every other item (a search field's text, a toggle's
    /// state) as it is.
    fn retrack(&self, toolbar: &NSToolbar, tracking: Tracking<'_>) {
        let custom = NSString::from_str(TRACKING_IDENTIFIER);
        // SAFETY: AppKit's item identifier constant.
        let sidebar = unsafe { NSToolbarSidebarTrackingSeparatorItemIdentifier };
        let at = self
            .ivars()
            .order
            .borrow()
            .iter()
            .position(|i| **i == *custom || **i == *sidebar);
        let was_system = self.ivars().system.get();
        let (tracked, system) = tracking.key();
        self.ivars().tracked.set(tracked);
        self.ivars().system.set(system);
        // A separator of our own re-binds to another split view in place.
        if let (Some(_), false, Tracking::Split(split)) = (at, was_system, tracking) {
            let item = self
                .ivars()
                .items
                .borrow()
                .get(TRACKING_IDENTIFIER)
                .cloned();
            if let Some(separator) =
                item.and_then(|i| i.downcast::<NSTrackingSeparatorToolbarItem>().ok())
            {
                separator.setSplitView(split);
                separator.setDividerIndex(0);
            }
            return;
        }
        if let (Some(_), true, Tracking::Sidebar(_)) = (at, was_system, tracking) {
            return;
        }
        if let Some(at) = at {
            self.ivars().order.borrow_mut().remove(at);
            self.ivars().items.borrow_mut().remove(TRACKING_IDENTIFIER);
            // No borrow held: AppKit may call back into the delegate.
            toolbar.removeItemAtIndex(at as isize);
        }
        // After the sidebar toggles, which lead the order.
        let at = self
            .ivars()
            .model
            .borrow()
            .iter()
            .filter(|i| {
                i.placement == ToolbarPlacement::Navigation && i.icon == Some(Icon::Sidebar)
            })
            .count();
        let id = match tracking {
            Tracking::None => return,
            Tracking::Split(split) => {
                let (id, separator) = tracking_separator(split);
                self.ivars()
                    .items
                    .borrow_mut()
                    .insert(id.to_string(), separator);
                id
            }
            Tracking::Sidebar(_) => sidebar.retain(),
        };
        self.ivars().order.borrow_mut().insert(at, id.clone());
        toolbar.insertItemWithItemIdentifier_atIndex(&id, at as isize);
    }

    /// The principal items' identifiers, less a search item that is away at
    /// the toolbar's end.
    fn centred(&self) -> Vec<Retained<NSString>> {
        let revealed = self.ivars().revealed.borrow();
        self.ivars()
            .model
            .borrow()
            .iter()
            .filter(|i| {
                i.placement == ToolbarPlacement::Principal
                    && !revealed.contains_key(&i.id.0)
                    && !matches!(
                        i.kind,
                        ToolbarItemKind::FlexibleSpace | ToolbarItemKind::Separator
                    )
            })
            .map(|i| NSString::from_str(&identifier(i.id)))
            .collect()
    }

    fn button_item(
        &self,
        mtm: MainThreadMarker,
        item: &NativeToolbarItem,
    ) -> Retained<NSToolbarItem> {
        let id = NSString::from_str(&identifier(item.id));
        let native = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(mtm), &id);
        let title = NSString::from_str(&item.title);
        native.setLabel(&title);
        native.setPaletteLabel(&title);
        native.setTag(item.id.0 as isize);
        native.setToolTip(
            (!item.tooltip.is_empty())
                .then(|| NSString::from_str(&item.tooltip))
                .as_deref(),
        );
        native.setAutovalidates(false);
        if item.placement == ToolbarPlacement::Secondary {
            native.setVisibilityPriority(NSToolbarItemVisibilityPriorityLow);
        }
        let image = item
            .icon
            .and_then(super::icons::sf_symbol)
            .and_then(|name| super::icons::symbol_image(name, None, None));
        if let Some(image) = &image {
            image.setAccessibilityDescription(Some(&title));
        }
        let target: &AnyObject = self.as_ref();
        match item.checked {
            None => {
                match &image {
                    Some(image) => native.setImage(Some(image)),
                    None => native.setTitle(&title),
                }
                native.setBordered(true);
                // SAFETY: the action is defined on this delegate, which
                // the toolbar keeps alive (`Toolbar`).
                unsafe {
                    native.setTarget(Some(target));
                    native.setAction(Some(sel!(aluToolbarItem:)));
                }
            }
            Some(checked) => {
                // A toggle: a push-on/push-off button shows its state.
                let button = match &image {
                    // SAFETY: the target outlives the button (as above).
                    Some(image) => unsafe {
                        NSButton::buttonWithImage_target_action(
                            image,
                            Some(target),
                            Some(sel!(aluToolbarItem:)),
                            mtm,
                        )
                    },
                    None => unsafe {
                        NSButton::buttonWithTitle_target_action(
                            &title,
                            Some(target),
                            Some(sel!(aluToolbarItem:)),
                            mtm,
                        )
                    },
                };
                button.setButtonType(NSButtonType::PushOnPushOff);
                button.setBezelStyle(objc2_app_kit::NSBezelStyle::Toolbar);
                button.setTag(item.id.0 as isize);
                button.setState(if checked {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
                button.setAccessibilityLabel(Some(&title));
                native.setView(Some(&button));
                // In the overflow menu, a checkable menu item.
                let menu_item = NSMenuItem::new(mtm);
                menu_item.setTitle(&title);
                menu_item.setTag(item.id.0 as isize);
                // SAFETY: as above.
                unsafe {
                    menu_item.setTarget(Some(target));
                    menu_item.setAction(Some(sel!(aluToolbarItem:)));
                }
                menu_item.setState(if checked {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
                native.setMenuFormRepresentation(Some(&menu_item));
            }
        }
        native.setEnabled(item.enabled);
        if let Some(button) = native.view().and_then(|v| v.downcast::<NSButton>().ok()) {
            button.setEnabled(item.enabled);
        }
        native
    }

    fn search_item(&self, item: &NativeToolbarItem, placeholder: &str) -> Retained<NSToolbarItem> {
        let mtm = self.mtm();
        let id = NSString::from_str(&identifier(item.id));
        let native =
            NSSearchToolbarItem::initWithItemIdentifier(NSSearchToolbarItem::alloc(mtm), &id);
        let title = NSString::from_str(&item.title);
        native.setLabel(&title);
        native.setPaletteLabel(&title);
        native.setTag(item.id.0 as isize);
        let field = ToolbarSearchField::new(mtm);
        native.setSearchField(&field);
        field.setTag(item.id.0 as isize);
        field.setPlaceholderString(Some(&NSString::from_str(placeholder)));
        field.setAccessibilityLabel(Some(&title));
        // Return (and the clear button) send the action; every edit
        // reaches `controlTextDidChange:`.
        field.setSendsWholeSearchString(true);
        let target: &AnyObject = self.as_ref();
        // SAFETY: the delegate outlives the field (the toolbar keeps it).
        unsafe {
            field.setTarget(Some(target));
            field.setAction(Some(sel!(aluToolbarSearch:)));
        }
        // SAFETY: the delegate outlives the field, as above; the field's
        // delegate property is weak.
        unsafe { field.setDelegate(Some(ProtocolObject::from_ref(self))) };
        field.setEnabled(item.enabled);
        native.setEnabled(item.enabled);
        native.setToolTip(
            (!item.tooltip.is_empty())
                .then(|| NSString::from_str(&item.tooltip))
                .as_deref(),
        );
        native.into_super()
    }

    /// Show a toggle's checked state on its button and menu item.
    fn show_checked(&self, id: ToolbarItemId, checked: bool) {
        let Some(native) = self.native_item(id) else {
            return;
        };
        let state = if checked {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        };
        if let Some(button) = native.view().and_then(|v| v.downcast::<NSButton>().ok()) {
            button.setState(state);
        }
        if let Some(menu_item) = native.menuFormRepresentation() {
            menu_item.setState(state);
            native.setMenuFormRepresentation(Some(&menu_item));
        }
    }

    /// Model item `id`'s native item, when it is a search item.
    fn search_item_of(&self, id: ToolbarItemId) -> Option<Retained<NSSearchToolbarItem>> {
        if !matches!(self.model_item(id)?.kind, ToolbarItemKind::Search { .. }) {
            return None;
        }
        self.native_item(id)?.downcast::<NSSearchToolbarItem>().ok()
    }

    /// `SetToolbarSearchText`: the field shows `text`, as the app wrote
    /// it, with the insertion point at the end, and the write is not
    /// reported back (the last reported text becomes `text`, so only the
    /// user's next edit is news). An id that is not a search item is
    /// ignored.
    fn set_search_text(&self, id: ToolbarItemId, text: &str) {
        let Some(item) = self.search_item_of(id) else {
            return;
        };
        let field = item.searchField();
        self.ivars()
            .search_text
            .borrow_mut()
            .insert(id.0, text.to_string());
        let quiet = self.ivars().quiet.replace(true);
        field.setStringValue(&NSString::from_str(text));
        if let Some(editor) = field.currentEditor() {
            let end = editor.string().length();
            editor.setSelectedRange(NSRange::new(end, 0));
        } else {
            self.conceal(id);
        }
        self.ivars().quiet.set(quiet);
    }

    /// Bring search item `id` out of the overflow menu, where its field is
    /// in no window and cannot have focus, by moving it to the toolbar's
    /// end. Only there does AppKit (26 and 27) find room for a search field
    /// in any window, by showing it as a button that widens when focused; a
    /// higher visibility priority or fewer items elsewhere bring nothing
    /// back. (Choosing the item in the overflow menu widens the window for
    /// good instead, past the screen's edge or a fixed size if need be,
    /// which is no thing for an app's `focus()` to do.) It stays there until
    /// its search is over ([`conceal`](Self::conceal)).
    fn reveal(&self, id: ToolbarItemId, window: &NSWindow, toolbar: &NSToolbar) {
        let name = NSString::from_str(&identifier(id));
        let (at, home) = {
            let mut order = self.ivars().order.borrow_mut();
            let Some(at) = order.iter().position(|i| **i == *name) else {
                return;
            };
            if at + 1 == order.len() {
                return; // at the end: AppKit shows it when it can
            }
            let home = order[..at].iter().filter(|i| !is_tracking(i)).count();
            let item = order.remove(at);
            order.push(item);
            (at, home)
        };
        self.ivars().revealed.borrow_mut().insert(id.0, home);
        // No borrow held: AppKit calls back into the delegate.
        self.centre(toolbar);
        toolbar.removeItemAtIndex(at as isize);
        toolbar.insertItemWithItemIdentifier_atIndex(&name, toolbar.items().count() as isize);
        window.layoutIfNeeded();
    }

    /// Put search item `id` back in its own place once its search is over:
    /// its field is empty and without the focus. Later than now, as the
    /// field may be in the middle of losing the focus.
    fn conceal(&self, id: ToolbarItemId) {
        if !self.ivars().revealed.borrow().contains_key(&id.0) {
            return;
        }
        // SAFETY: the method is defined on this class and takes an object;
        // the run loop retains both until then.
        unsafe {
            let _: () = msg_send![
                self,
                performSelector: sel!(aluConcealSearch:),
                withObject: &*NSNumber::new_u64(id.0),
                afterDelay: 0.0f64
            ];
        }
    }

    fn conceal_now(&self, id: ToolbarItemId) {
        let Some(shared) = self.ivars().shared.upgrade() else {
            return;
        };
        // Replaced since: the new toolbar has items of its own.
        let Some(toolbar) = shared.native_toolbar(self.ivars().window).filter(|_| {
            shared
                .toolbar_delegate(self.ivars().window)
                .is_some_and(|d| std::ptr::eq(&*d, self))
        }) else {
            return;
        };
        let Some(item) = self.search_item_of(id) else {
            return;
        };
        let field = item.searchField();
        if field.currentEditor().is_some() || !field.stringValue().is_empty() {
            return; // still searching
        }
        let Some(home) = self.ivars().revealed.borrow_mut().remove(&id.0) else {
            return;
        };
        let name = NSString::from_str(&identifier(id));
        let (from, to) = {
            let mut order = self.ivars().order.borrow_mut();
            let Some(from) = order.iter().position(|i| **i == *name) else {
                return;
            };
            let item = order.remove(from);
            let mut to = 0;
            let mut before = 0;
            while to < order.len() && (before < home || is_tracking(&order[to])) {
                before += usize::from(!is_tracking(&order[to]));
                to += 1;
            }
            order.insert(to, item);
            (from, to)
        };
        toolbar.removeItemAtIndex(from as isize);
        toolbar.insertItemWithItemIdentifier_atIndex(&name, to as isize);
        self.centre(&toolbar);
    }

    /// Centre the principal items (macOS 13 and later).
    fn centre(&self, toolbar: &NSToolbar) {
        if !super::availability::responds(toolbar, sel!(setCenteredItemIdentifiers:)) {
            return;
        }
        let centred = self.centred();
        let refs: Vec<&NSString> = centred.iter().map(|s| &**s).collect();
        toolbar.setCenteredItemIdentifiers(&NSSet::from_slice(&refs));
    }

    /// `FocusToolbarItem`: the search item's field takes keyboard focus.
    /// The field becomes its window's first responder, as
    /// `Mutation::Focus` does for a widget, and AppKit widens an item it
    /// had squeezed. A field in the overflow menu is in no window, and is
    /// first brought back into the toolbar ([`reveal`](Self::reveal)). Only
    /// one that is still in no window then needs `beginSearchInteraction`
    /// to bring it on screen. It is used only in the key window,
    /// as it makes its window key, and focus never activates. It is not
    /// used otherwise because it focuses the field again when its animation
    /// ends, about 0.2 s later; [`ToolbarSearchField`] stops that from
    /// undoing a later choice. An id that is not a search item is ignored.
    fn focus_search(&self, id: ToolbarItemId) {
        let Some(item) = self.search_item_of(id) else {
            return;
        };
        // The toolbar's window: a field that is not on screen has none.
        let Some(window) = self
            .ivars()
            .shared
            .upgrade()
            .and_then(|shared| shared.native_window(self.ivars().window))
        else {
            return;
        };
        let field = item.searchField();
        let ours = window.downcast_ref::<super::window::AluWindow>();
        if let Some(ours) = ours {
            ours.search_reveal_over();
        }
        if field.window().is_none() {
            if let Some(toolbar) = window.toolbar() {
                self.reveal(id, &window, &toolbar);
            }
        }
        if (field.window().is_none() || REVEAL_ALWAYS.get()) && window.isKeyWindow() {
            if let Some(ours) = ours {
                ours.search_reveal_began(field.clone().into_super().into_super().into_super());
            }
            item.beginSearchInteraction();
        }
        if field.currentEditor().is_none() {
            if let Some(window) = field.window() {
                window.makeFirstResponder(Some(&field));
            }
        }
    }

    /// `SetToolbarItemState`.
    fn set_state(&self, id: ToolbarItemId, enabled: bool, checked: Option<bool>) {
        {
            let mut model = self.ivars().model.borrow_mut();
            let Some(item) = model.iter_mut().find(|i| i.id == id) else {
                return; // not in this toolbar: replaced since
            };
            item.enabled = enabled;
            if checked.is_some() {
                item.checked = checked;
            }
        }
        let Some(native) = self.native_item(id) else {
            return;
        };
        self.ivars().quiet.set(true);
        native.setEnabled(enabled);
        if let Some(control) = native
            .view()
            .and_then(|v| v.downcast::<objc2_app_kit::NSControl>().ok())
        {
            control.setEnabled(enabled);
        }
        if let Some(search) = native.downcast_ref::<NSSearchToolbarItem>() {
            search.searchField().setEnabled(enabled);
        }
        if let Some(checked) = checked {
            self.show_checked(id, checked);
        }
        self.ivars().quiet.set(false);
    }
}

/// A window with a toolbar, and the toolbar's delegate.
type WindowToolbar = (
    WindowId,
    Retained<objc2_app_kit::NSWindow>,
    Retained<NSToolbar>,
    Retained<ToolbarDelegate>,
);

impl Shared {
    /// `SetToolbar`: replace `window`'s toolbar, or remove it.
    pub(super) fn set_toolbar(self: &Rc<Self>, window: WindowId, toolbar: Option<NativeToolbar>) {
        let Some(native) = self.native_window(window) else {
            super::violation(format_args!("SetToolbar for unknown {window:?}"));
            return;
        };
        let old = self
            .state
            .borrow_mut()
            .windows
            .get_mut(&window)
            .and_then(|entry| entry.toolbar.take());
        let Some(model) = toolbar else {
            // As when a toolbar goes on: the content keeps its size, and the
            // frame gives up the toolbar's height.
            let content = super::window::content_size(&native);
            native.setToolbar(None);
            native.setTitleVisibility(NSWindowTitleVisibility::Visible);
            if super::window::content_size(&native) != content {
                super::window::set_content_size(&native, content);
            }
            drop(old);
            return;
        };
        let mtm = self.state.borrow().mtm;
        let delegate = ToolbarDelegate::new(mtm, Rc::downgrade(self), window);
        let split = self.first_split_in(&native);
        delegate.build(model.items, self.tracking(window, split.as_deref()));
        let toolbar =
            NSToolbar::initWithIdentifier(NSToolbar::alloc(mtm), &toolbar_identifier(window));
        toolbar.setAllowsUserCustomization(false);
        toolbar.setAutosavesConfiguration(false);
        // Icon-only, as macOS 11 and later (and the HIG) draw a toolbar:
        // an item's label shows in the overflow menu, and stays its
        // accessibility title (the image's description, the toggle's
        // label). An item without an icon shows its title in its button.
        toolbar.setDisplayMode(NSToolbarDisplayMode::IconOnly);
        toolbar.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        delegate.centre(&toolbar);
        native.setTitleVisibility(title_visibility(delegate.hides_title()));
        // `setToolbar:` keeps the frame's height in step with the toolbar's
        // whole height, but a unified toolbar takes in the title bar, so the
        // content view would come out a title bar taller than the app asked
        // for (and a title bar shorter when the toolbar goes). Keep the
        // content size the window had.
        let content = super::window::content_size(&native);
        native.setToolbar(Some(&toolbar));
        if super::window::content_size(&native) != content {
            super::window::set_content_size(&native, content);
        }
        if let Some(entry) = self.state.borrow_mut().windows.get_mut(&window) {
            entry.toolbar = Some(Toolbar { toolbar, delegate });
        }
        drop(old);
    }

    /// `SetToolbarItemState`.
    pub(super) fn set_toolbar_item_state(
        &self,
        window: WindowId,
        item: ToolbarItemId,
        enabled: bool,
        checked: Option<bool>,
    ) {
        let delegate = self
            .state
            .borrow()
            .windows
            .get(&window)
            .and_then(|entry| entry.toolbar.as_ref().map(|t| t.delegate.clone()));
        if let Some(delegate) = delegate {
            delegate.set_state(item, enabled, checked);
        }
    }

    /// `SetToolbarSearchText`.
    pub(super) fn set_toolbar_search_text(
        &self,
        window: WindowId,
        item: ToolbarItemId,
        text: &str,
    ) {
        if let Some(delegate) = self.toolbar_delegate(window) {
            delegate.set_search_text(item, text);
        }
    }

    /// `FocusToolbarItem`.
    pub(super) fn focus_toolbar_item(&self, window: WindowId, item: ToolbarItemId) {
        if let Some(delegate) = self.toolbar_delegate(window) {
            delegate.focus_search(item);
        }
    }

    /// What `window`'s tracking separator follows, given its first split
    /// view: AppKit's sidebar when that split view is hosted with a
    /// sidebar first (`sidebar.rs`).
    fn tracking<'a>(
        &self,
        window: WindowId,
        split: Option<&'a super::split::AluSplitView>,
    ) -> Tracking<'a> {
        let Some(split) = split else {
            return Tracking::None;
        };
        let hosted = self
            .state
            .borrow()
            .windows
            .get(&window)
            .and_then(|e| e.sidebar.as_ref())
            .is_some_and(|h| std::ptr::eq(&*h.split, split));
        let sidebar_first = split
            .model()
            .first()
            .is_some_and(|p| p.role == aluminium_core::protocol::PaneRole::Sidebar);
        if hosted && sidebar_first {
            Tracking::Sidebar(split)
        } else {
            Tracking::Split(split)
        }
    }

    /// The first split view, in document order, in `window`.
    fn first_split_in(
        &self,
        window: &objc2_app_kit::NSWindow,
    ) -> Option<Retained<super::split::AluSplitView>> {
        let st = self.state.borrow();
        let mut splits: Vec<(u64, Retained<super::split::AluSplitView>)> = st
            .widgets
            .iter()
            .filter_map(|(id, entry)| match &entry.widget {
                NativeWidget::SplitView(split)
                    if split.window().is_some_and(|w| std::ptr::eq(&*w, window)) =>
                {
                    Some((id.0, split.clone()))
                }
                _ => None,
            })
            .collect();
        splits.sort_by_key(|(id, _)| *id);
        splits.into_iter().next().map(|(_, s)| s)
    }

    /// After a batch: re-point the tracking separator of each toolbar
    /// whose window's first split view changed (one created or destroyed
    /// since), in place, so the toolbar's other items keep their state.
    pub(super) fn refresh_toolbar_tracking(self: &Rc<Self>) {
        let windows: Vec<WindowToolbar> = self
            .state
            .borrow()
            .windows
            .iter()
            .filter_map(|(&id, e)| {
                let toolbar = e.toolbar.as_ref()?;
                Some((
                    id,
                    e.window.clone(),
                    toolbar.toolbar.clone(),
                    toolbar.delegate.clone(),
                ))
            })
            .collect();
        for (id, window, toolbar, delegate) in windows {
            let split = self.first_split_in(&window);
            let tracking = self.tracking(id, split.as_deref());
            let now = tracking.key();
            if now
                != (
                    delegate.ivars().tracked.get(),
                    delegate.ivars().system.get(),
                )
            {
                delegate.retrack(&toolbar, tracking);
                window.setTitleVisibility(title_visibility(delegate.hides_title()));
            }
        }
    }

    /// The toolbar delegate of `window`, for the test driver.
    pub(super) fn toolbar_delegate(&self, window: WindowId) -> Option<Retained<ToolbarDelegate>> {
        self.state
            .borrow()
            .windows
            .get(&window)
            .and_then(|e| e.toolbar.as_ref().map(|t| t.delegate.clone()))
    }

    /// The `NSToolbar` this backend built for `window`.
    pub(super) fn native_toolbar(&self, window: WindowId) -> Option<Retained<NSToolbar>> {
        self.state
            .borrow()
            .windows
            .get(&window)
            .and_then(|e| e.toolbar.as_ref().map(|t| t.toolbar.clone()))
    }
}
