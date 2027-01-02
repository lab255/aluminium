//! `SetToolbar` on `NSToolbar`: the window's toolbar from the core's model.
//!
//! A `SetToolbar` with new items builds a new `NSToolbar` under an
//! identifier of its own, so AppKit never shares or restores a
//! configuration between them, and the user cannot customise it: the model
//! is the app's. One that repeats ids of the current toolbar changes that
//! in place (`ToolbarDelegate::update`): the items that stay keep their
//! native item, a search field with its text and focus, and are not taken
//! out of the toolbar.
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
    Event, Icon, ModalToolbar, NativeToolbar, NativeToolbarItem, ToolbarItemId, ToolbarItemKind,
    ToolbarPlacement, WindowId,
};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{
    define_class, msg_send, sel, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, Message,
};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSButton, NSButtonType, NSCellImagePosition, NSControl,
    NSControlStateValueOff, NSControlStateValueOn, NSControlTextEditingDelegate, NSEventType,
    NSImage, NSMenuItem, NSResponder, NSSearchField, NSSearchFieldDelegate, NSSearchToolbarItem,
    NSSplitView, NSTextField, NSTextFieldDelegate, NSTextInputClient, NSTextView, NSToolbar,
    NSToolbarDelegate, NSToolbarDisplayMode, NSToolbarFlexibleSpaceItemIdentifier, NSToolbarItem,
    NSToolbarItemIdentifier, NSToolbarItemVisibilityPriorityLow,
    NSToolbarItemVisibilityPriorityStandard, NSToolbarSidebarTrackingSeparatorItemIdentifier,
    NSToolbarSpaceItemIdentifier, NSTrackingSeparatorToolbarItem, NSView, NSWindow,
    NSWindowTitleVisibility,
};
use objc2_foundation::{
    NSArray, NSNotification, NSNumber, NSObject, NSObjectProtocol, NSRange, NSSet, NSSize, NSString,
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
    /// The identifiers in the order the app's model puts them.
    declared: RefCell<Vec<Retained<NSString>>>,
    /// The identifiers in display order: the declared one, unless a search
    /// is revealed (`arranged`).
    order: RefCell<Vec<Retained<NSString>>>,
    /// The search fields' text as last reported or written, by item: never
    /// a write that is still `held`.
    search_text: RefCell<HashMap<u64, String>>,
    /// The text the app wrote into a search field during a composition in
    /// it, by item, held until that ends (`input_call_ended`).
    held: RefCell<HashMap<u64, String>>,
    /// The search items whose composition ended while a batch was applied,
    /// and whether it was cancelled: settled after it (`aluSettleSearch:`).
    /// The field had taken the text by then, so it is delivered whatever
    /// the batch did since, also when an alert blocks new input now.
    settling: RefCell<HashMap<u64, bool>>,
    /// The search items brought out of the overflow menu (`reveal`), the
    /// one on screen last. Those before it hold a query: they come back
    /// when its search is over.
    revealed: RefCell<Vec<u64>>,
    /// What the modal surfaces over the window leave of the toolbar: the
    /// other items are shown disabled.
    covered: Cell<Option<ModalToolbar>>,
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

/// How long after its last step a search field's closing is over, and how
/// long the focus has to be gone for the toolbar to notice, in seconds.
/// Without the second the field stays closed.
const TOOLBAR_RESTS: f64 = 0.05;

define_class!(
    // SAFETY: NSSearchField has no subclassing requirements; no `Drop` impl.
    #[unsafe(super(NSSearchField, NSTextField, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumToolbarSearchField"]
    /// A search item's field. `beginSearchInteraction` sends it
    /// `selectText:` when its animation ends, which would take the focus
    /// from whatever the app or the user focused in the meantime.
    ///
    /// The other way round, a narrow toolbar (macOS 26) shows an empty field
    /// without the focus as a button, and the focus opens it again; but as
    /// it opens, or while it was still closing, its layout hides the field
    /// for a moment, which takes the focus from it. What the app asked for
    /// then stands ([`ToolbarSearchField::lost_focus`]).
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

        // SAFETY: overrides NSTextField's method with the same signature.
        #[unsafe(method(textDidEndEditing:))]
        fn text_did_end_editing(&self, notification: &NSNotification) {
            // Before the delegate hears of it, which then finds the search
            // going on and leaves the item where it is (`conceal`).
            self.lost_focus(notification);
            // SAFETY: the superclass implementation, same argument.
            let _: () = unsafe { msg_send![super(self), textDidEndEditing: notification] };
        }

        // SAFETY: overrides NSView's method with the same signature.
        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            // SAFETY: the superclass implementation, same argument.
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            if self.shut() && self.asked().is_some() {
                self.later(sel!(aluOpenAgain:), TOOLBAR_RESTS);
            }
        }

        /// See [`ToolbarSearchField::lost_focus`].
        #[unsafe(method(aluFocusAgain:))]
        fn alu_focus_again(&self, _: Option<&AnyObject>) {
            if !self.take_focus_back() {
                // `conceal_now` may have waited for this.
                // SAFETY: NSTextField's property, an object or nil.
                let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![self, delegate] };
                if let Some(toolbar) = delegate.and_then(|d| d.downcast::<ToolbarDelegate>().ok()) {
                    toolbar.conceal();
                }
            }
        }

        /// See [`ToolbarSearchField::open_again`].
        #[unsafe(method(aluOpenAgain:))]
        fn alu_open_again(&self, _: Option<&AnyObject>) {
            self.open_again();
        }
    }
);

impl ToolbarSearchField {
    /// The editing ends. If the toolbar hid the field while the app's focus
    /// of it (`focus_search`) stands, the focus comes back: on the run
    /// loop's next turn, as AppKit is in the middle of a layout. Otherwise
    /// somebody wanted it so, and the app's focus is history.
    fn lost_focus(&self, notification: &NSNotification) {
        let Some(window) = self.asked() else {
            return;
        };
        if !self.isHiddenOrHasHiddenAncestor() {
            window.search_focus_over();
            return;
        }
        let editor = notification
            .object()
            .and_then(|editor| editor.downcast::<NSTextView>().ok());
        window.keep_search_selection(editor.map(|editor| editor.selectedRange()));
        self.later(sel!(aluFocusAgain:), 0.0);
    }

    /// Whether the field has the focus again.
    fn take_focus_back(&self) -> bool {
        let Some(window) = self.asked().filter(|_| self.still_asked()) else {
            return false;
        };
        let selected = window.keep_search_selection(None);
        let back = window.makeFirstResponder(Some(self));
        let editor = self.currentEditor();
        if let (Some(selected), Some(editor)) = (selected, editor) {
            // What was typed so far is not selected, for the next key to
            // replace.
            if selected.location + selected.length <= editor.string().length() {
                editor.setSelectedRange(selected);
            }
        }
        back
    }

    /// A field focused while the toolbar was closing it keeps the focus and
    /// closes all the same, to a width nobody can read in. Closed, it opens
    /// for the focus, if that was gone long enough for the toolbar to notice.
    fn open_again(&self) {
        let Some(window) = self.asked().filter(|_| self.shut()) else {
            return;
        };
        let Some(editor) = self.currentEditor() else {
            return; // hidden: `lost_focus` sees to it
        };
        if marked_editor(self).is_some() {
            return;
        }
        let selected = editor.selectedRange();
        window.search_focus_rests(|| {
            window.makeFirstResponder(None);
        });
        window.keep_search_selection(Some(selected));
        self.later(sel!(aluFocusAgain:), TOOLBAR_RESTS);
        self.later(sel!(aluOpenAgain:), TOOLBAR_RESTS + 0.3);
    }

    /// Whether the field is as narrow as the button the toolbar closes it
    /// to. An open one is at least four times as wide as it is high.
    fn shut(&self) -> bool {
        let size = self.frame().size;
        size.width < 2.0 * size.height
    }

    /// Send `self` the message `action` in `delay` seconds, once.
    fn later(&self, action: Sel, delay: f64) {
        // SAFETY: the callers' methods are defined on this class and take an
        // object or nil; the run loop retains this until then.
        unsafe {
            let _: () = msg_send![
                NSObject::class(),
                cancelPreviousPerformRequestsWithTarget: self,
                selector: action,
                object: None::<&AnyObject>
            ];
            let _: () = msg_send![
                self,
                performSelector: action,
                withObject: None::<&AnyObject>,
                afterDelay: delay
            ];
        }
    }

    /// The window, if the app's wish for the focus to be here stands.
    fn asked(&self) -> Option<Retained<super::window::AluWindow>> {
        self.window()
            .and_then(|window| window.downcast::<super::window::AluWindow>().ok())
            .filter(|window| window.search_focus_stands(self))
    }

    /// The same once the focus is gone: nothing else has it since.
    fn still_asked(&self) -> bool {
        let free = self.window().is_some_and(|window| {
            window
                .firstResponder()
                .is_none_or(|r| std::ptr::eq(Retained::as_ptr(&r).cast(), &*window))
        });
        free && self.isEnabled() && self.asked().is_some()
    }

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
        #[unsafe(method(aluConcealSearches:))]
        fn alu_conceal_searches(&self, _: Option<&AnyObject>) {
            self.conceal_now();
        }

        /// See [`ToolbarDelegate::input_call_ended`].
        #[unsafe(method(aluSettleSearch:))]
        fn alu_settle_search(&self, id: &NSNumber) {
            let cancelled = self.ivars().settling.borrow_mut().remove(&id.as_u64());
            if let Some(cancelled) = cancelled {
                self.settle_search(ToolbarItemId(id.as_u64()), cancelled, true);
            }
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
            let id = ToolbarItemId(field.tag() as u64);
            // An input method's edit is reported once its call returns.
            if marked_editor(&field).is_none() && !super::text::in_search_call(self, id) {
                self.search_edited(id, &field.stringValue().to_string());
            }
        }

        /// A search field lost the focus: with no text, its search is over.
        // SAFETY: the signature matches the protocol method.
        #[unsafe(method(controlTextDidEndEditing:))]
        fn control_text_did_end_editing(&self, _notification: &NSNotification) {
            self.conceal();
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

/// `field`'s editor, if an input method is composing in it.
fn marked_editor(field: &NSSearchField) -> Option<Retained<NSTextView>> {
    field
        .currentEditor()
        .and_then(|editor| editor.downcast::<NSTextView>().ok())
        .filter(|editor| editor.hasMarkedText())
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

/// The identifiers of `model`'s items in the order the app's placements put
/// them, `separator` (the tracking separator's) after the sidebar toggles.
fn declared_order(
    model: &[NativeToolbarItem],
    separator: Option<Retained<NSString>>,
) -> Vec<Retained<NSString>> {
    // SAFETY: AppKit's item identifier constants.
    let (flexible, space) = unsafe {
        (
            NSToolbarFlexibleSpaceItemIdentifier,
            NSToolbarSpaceItemIdentifier,
        )
    };
    let mut groups: [Vec<Retained<NSString>>; 6] = Default::default();
    for item in model {
        let group = match item.placement {
            ToolbarPlacement::Navigation if item.icon == Some(Icon::Sidebar) => 0,
            ToolbarPlacement::Navigation => 1,
            ToolbarPlacement::Principal => 2,
            ToolbarPlacement::Primary => 3,
            ToolbarPlacement::Secondary => 4,
            ToolbarPlacement::Search => 5,
            _ => 3,
        };
        groups[group].push(match &item.kind {
            ToolbarItemKind::FlexibleSpace => flexible.retain(),
            ToolbarItemKind::Separator => space.retain(),
            _ => NSString::from_str(&identifier(item.id)),
        });
    }
    let [toggles, navigation, principal, primary, secondary, search] = groups;
    let mut order = toggles;
    order.extend(separator);
    order.extend(navigation);
    if !principal.is_empty() {
        order.push(flexible.retain());
        order.extend(principal);
    }
    order.push(flexible.retain());
    order.extend(primary);
    order.extend(secondary);
    order.extend(search);
    order
}

/// Set `native`'s labels, tooltip and priority from `item`; its title.
fn label(native: &NSToolbarItem, item: &NativeToolbarItem) -> Retained<NSString> {
    let title = NSString::from_str(&item.title);
    native.setLabel(&title);
    native.setPaletteLabel(&title);
    native.setToolTip(
        (!item.tooltip.is_empty())
            .then(|| NSString::from_str(&item.tooltip))
            .as_deref(),
    );
    let button = matches!(item.kind, ToolbarItemKind::Button);
    native.setVisibilityPriority(if button && item.placement == ToolbarPlacement::Secondary {
        NSToolbarItemVisibilityPriorityLow
    } else {
        NSToolbarItemVisibilityPriorityStandard
    });
    title
}

fn show_checked(native: &NSToolbarItem, checked: bool) {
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

/// The symbol a button shows, described by its title.
fn item_image(item: &NativeToolbarItem, title: &NSString) -> Option<Retained<NSImage>> {
    let image = item
        .icon
        .and_then(super::icons::sf_symbol)
        .and_then(|name| super::icons::symbol_image(name, None, None))?;
    image.setAccessibilityDescription(Some(title));
    Some(image)
}

impl ToolbarDelegate {
    fn new(mtm: MainThreadMarker, shared: Weak<Shared>, window: WindowId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ToolbarIvars {
            shared,
            window,
            model: RefCell::new(Vec::new()),
            items: RefCell::new(HashMap::new()),
            declared: RefCell::new(Vec::new()),
            order: RefCell::new(Vec::new()),
            search_text: RefCell::new(HashMap::new()),
            held: RefCell::new(HashMap::new()),
            settling: RefCell::new(HashMap::new()),
            revealed: RefCell::new(Vec::new()),
            covered: Cell::new(None),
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

    /// Whether an alert blocks this toolbar's window, or a modal surface
    /// covers its items (`search`: its search fields).
    fn refused(&self, shared: &Shared, search: bool) -> bool {
        shared.refuse_toolbar(self.ivars().window, search)
    }

    /// Whether no modal surface covers an item (`search`: a search field).
    fn uncovered(&self, search: bool) -> bool {
        ModalToolbar::lets_through(self.ivars().covered.get(), search)
    }

    /// A modal surface came over the window, or the last one went.
    pub(super) fn set_covered(&self, covered: Option<ModalToolbar>) {
        if self.ivars().covered.replace(covered) == covered {
            return;
        }
        if covered.is_some() {
            let shared = self.ivars().shared.upgrade();
            let window = shared.and_then(|shared| shared.native_window(self.ivars().window));
            if let Some(ours) = window.and_then(|w| w.downcast::<super::window::AluWindow>().ok()) {
                ours.search_focus_over();
            }
        }
        for item in self.model() {
            if let Some(native) = self.native_item(item.id) {
                self.show_state(&native, item.enabled, item.checked);
            }
        }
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
        if shared.is_some_and(|shared| self.refused(&shared, false)) {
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
        if self.model_item(id).is_some_and(|i| i.enabled) {
            self.report_search(id, text, false);
        }
    }

    /// [`search_edited`](Self::search_edited), also of a disabled item: it
    /// takes no new input, but what its field took before is reported. While
    /// the toolbar is `refused` input, only text that was `accepted` before
    /// is.
    fn report_search(&self, id: ToolbarItemId, text: &str, accepted: bool) {
        if self.ivars().quiet.get() || self.model_item(id).is_none() {
            return;
        }
        let shared = self.ivars().shared.upgrade();
        if !accepted && shared.is_some_and(|shared| self.refused(&shared, true)) {
            let last = self.ivars().held.borrow_mut().remove(&id.0);
            let last = last.or_else(|| self.ivars().search_text.borrow().get(&id.0).cloned());
            self.set_search_text(id, &last.unwrap_or_default());
            return;
        }
        // The app knows the user's text from here on: what it writes now is
        // its answer, and lands at once.
        self.ivars().settling.borrow_mut().remove(&id.0);
        let dropped = self.ivars().held.borrow_mut().remove(&id.0).is_some();
        let changed = self
            .ivars()
            .search_text
            .borrow_mut()
            .insert(id.0, text.to_string())
            .is_none_or(|old| old != text);
        // The app wrote something else meanwhile and has to hear that the
        // user's text won, also where the field's is what it was.
        if changed || dropped {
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
        let mut search_text = HashMap::new();
        for item in &model {
            if let Some(native) = self.native_for(mtm, item) {
                items.insert(identifier(item.id), native);
            }
            if matches!(item.kind, ToolbarItemKind::Search { .. }) {
                search_text.insert(item.id.0, String::new());
            }
        }
        let (tracked, system) = tracking.key();
        self.ivars().tracked.set(tracked);
        self.ivars().system.set(system);
        let separator = match tracking {
            Tracking::Split(split) => {
                let (id, separator) = tracking_separator(split);
                items.insert(id.to_string(), separator);
                Some(id)
            }
            // SAFETY: AppKit's item identifier constant.
            Tracking::Sidebar(_) => {
                Some(unsafe { NSToolbarSidebarTrackingSeparatorItemIdentifier }.retain())
            }
            Tracking::None => None,
        };
        let order = declared_order(&model, separator);
        *self.ivars().model.borrow_mut() = model;
        *self.ivars().items.borrow_mut() = items;
        *self.ivars().declared.borrow_mut() = order.clone();
        *self.ivars().order.borrow_mut() = order;
        *self.ivars().search_text.borrow_mut() = search_text;
    }

    /// A native item for `item`; `None` for the kinds AppKit builds itself.
    fn native_for(
        &self,
        mtm: MainThreadMarker,
        item: &NativeToolbarItem,
    ) -> Option<Retained<NSToolbarItem>> {
        match &item.kind {
            ToolbarItemKind::FlexibleSpace | ToolbarItemKind::Separator => None,
            ToolbarItemKind::Search { placeholder } => Some(self.search_item(item, placeholder)),
            ToolbarItemKind::Button | _ => Some(self.button_item(mtm, item)),
        }
    }

    /// Whether `model` has an item of this toolbar.
    fn repeats(&self, model: &[NativeToolbarItem]) -> bool {
        let now = self.ivars().model.borrow();
        model.iter().any(|new| now.iter().any(|i| i.id == new.id))
    }

    /// Show `model` in this toolbar: the items it has already keep their
    /// native item, which takes the new properties and place; the others
    /// are built, and those left out go. A search field being edited is not
    /// taken out of the toolbar for it ([`rearrange`](Self::rearrange)), as
    /// that would end the editing and a composition in it.
    fn update(&self, toolbar: &NSToolbar, model: Vec<NativeToolbarItem>) {
        let mtm = self.mtm();
        let editing = self.edited_search().and_then(|(_, field)| {
            let range = field.currentEditor()?.selectedRange();
            Some((field, range))
        });
        let old = self.model();
        let mut items = HashMap::new();
        let mut replaced = Vec::new();
        for item in &model {
            let id = identifier(item.id);
            let before = old.iter().find(|o| o.id == item.id);
            let native = self.native_item(item.id);
            let native = match (before, native) {
                (Some(before), Some(native)) => {
                    if before.checked.is_some() == item.checked.is_some() {
                        if before != item {
                            self.dress(&native, item);
                        }
                        Some(native)
                    } else {
                        // A button and a toggle are different items.
                        replaced.push(id.clone());
                        self.native_for(mtm, item)
                    }
                }
                _ => self.native_for(mtm, item),
            };
            if let Some(native) = native {
                items.insert(id, native);
            }
        }
        let ivars = self.ivars();
        // The tracking separator stays as it is (`retrack` follows the
        // window's split view).
        let custom = ivars.items.borrow_mut().remove(TRACKING_IDENTIFIER);
        // SAFETY: AppKit's item identifier constant.
        let sidebar = unsafe { NSToolbarSidebarTrackingSeparatorItemIdentifier };
        let separator = ivars
            .declared
            .borrow()
            .iter()
            .find(|i| ***i == *sidebar || i.to_string() == TRACKING_IDENTIFIER)
            .cloned();
        items.extend(custom.map(|item| (TRACKING_IDENTIFIER.to_string(), item)));
        let is_search = |id: &u64| {
            let mut searches = model
                .iter()
                .filter(|i| matches!(i.kind, ToolbarItemKind::Search { .. }));
            searches.any(|i| i.id.0 == *id)
        };
        {
            let mut texts = ivars.search_text.borrow_mut();
            texts.retain(|id, _| is_search(id));
            for item in &model {
                if is_search(&item.id.0) {
                    texts.entry(item.id.0).or_default();
                }
            }
        }
        ivars.held.borrow_mut().retain(|id, _| is_search(id));
        ivars.revealed.borrow_mut().retain(|id| is_search(id));
        let order = declared_order(&model, separator);
        *ivars.model.borrow_mut() = model;
        if !replaced.is_empty() {
            // Out first: AppKit asks for an item only as it goes in. Nothing
            // goes in yet, as the new items are not known to it.
            let now = ivars.order.borrow().clone();
            for at in (0..now.len()).rev() {
                if replaced.contains(&now[at].to_string()) {
                    self.take_out(toolbar, at);
                }
            }
        }
        *ivars.items.borrow_mut() = items;
        *ivars.declared.borrow_mut() = order;
        self.rearrange(toolbar);
        // It had to be moved after all (a revealed search goes to the end).
        if let Some((field, range)) = editing {
            if field.currentEditor().is_none() && field.isEnabled() {
                if let Some(window) = field.window() {
                    window.makeFirstResponder(Some(&field));
                    if let Some(editor) = field.currentEditor() {
                        editor.setSelectedRange(range);
                    }
                }
            }
        }
        self.conceal();
    }

    /// The search item being edited, and its field.
    fn edited_search(&self) -> Option<(ToolbarItemId, Retained<NSSearchField>)> {
        self.model().iter().find_map(|i| {
            let field = self.search_item_of(i.id)?.searchField();
            field.currentEditor().is_some().then_some((i.id, field))
        })
    }

    /// Give a native item that stays `item`'s properties and state.
    fn dress(&self, native: &NSToolbarItem, item: &NativeToolbarItem) {
        let title = label(native, item);
        let image = item_image(item, &title);
        if let Some(search) = native.downcast_ref::<NSSearchToolbarItem>() {
            let field = search.searchField();
            if let ToolbarItemKind::Search { placeholder } = &item.kind {
                field.setPlaceholderString(Some(&NSString::from_str(placeholder)));
            }
            field.setAccessibilityLabel(Some(&title));
        } else {
            let shown = match image {
                Some(_) => NSString::new(),
                None => title.clone(),
            };
            match native.view().and_then(|v| v.downcast::<NSButton>().ok()) {
                Some(button) => {
                    button.setImage(image.as_deref());
                    button.setTitle(&shown);
                    button.setImagePosition(match image {
                        Some(_) => NSCellImagePosition::ImageOnly,
                        None => NSCellImagePosition::NoImage,
                    });
                    button.setAccessibilityLabel(Some(&title));
                    if let Some(menu_item) = native.menuFormRepresentation() {
                        menu_item.setTitle(&title);
                    }
                }
                None => {
                    native.setImage(image.as_deref());
                    native.setTitle(&shown);
                }
            }
        }
        self.show_state(native, item.enabled, item.checked);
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
            .declared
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
            self.ivars().declared.borrow_mut().remove(at);
            self.ivars().items.borrow_mut().remove(TRACKING_IDENTIFIER);
            self.rearrange(toolbar);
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
        self.ivars().declared.borrow_mut().insert(at, id);
        self.rearrange(toolbar);
    }

    /// The principal items' identifiers, less the search items while those
    /// are away at the toolbar's end.
    fn centred(&self) -> Vec<Retained<NSString>> {
        let away = !self.ivars().revealed.borrow().is_empty();
        self.ivars()
            .model
            .borrow()
            .iter()
            .filter(|i| {
                i.placement == ToolbarPlacement::Principal
                    && !(away && matches!(i.kind, ToolbarItemKind::Search { .. }))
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
        let title = label(&native, item);
        native.setTag(item.id.0 as isize);
        native.setAutovalidates(false);
        let image = item_image(item, &title);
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
        let enabled = item.enabled && self.uncovered(false);
        native.setEnabled(enabled);
        if let Some(button) = native.view().and_then(|v| v.downcast::<NSButton>().ok()) {
            button.setEnabled(enabled);
        }
        native
    }

    fn search_item(&self, item: &NativeToolbarItem, placeholder: &str) -> Retained<NSToolbarItem> {
        let mtm = self.mtm();
        let id = NSString::from_str(&identifier(item.id));
        let native =
            NSSearchToolbarItem::initWithItemIdentifier(NSSearchToolbarItem::alloc(mtm), &id);
        let title = label(&native, item);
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
        let enabled = item.enabled && self.uncovered(true);
        field.setEnabled(enabled);
        native.setEnabled(enabled);
        native.into_super()
    }

    /// Show a toggle's checked state on its button and menu item.
    fn show_checked(&self, id: ToolbarItemId, checked: bool) {
        if let Some(native) = self.native_item(id) {
            show_checked(&native, checked);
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
    /// user's next edit is news). While an input method composes in the
    /// field, replacing its text would cancel the composition under the
    /// user's fingers: the write is held until that ends
    /// ([`input_call_ended`](Self::input_call_ended)). An id that is not a
    /// search item is ignored.
    fn set_search_text(&self, id: ToolbarItemId, text: &str) {
        let Some(item) = self.search_item_of(id) else {
            return;
        };
        let field = item.searchField();
        if marked_editor(&field).is_some()
            || super::text::in_search_call(self, id)
            || self.ivars().settling.borrow().contains_key(&id.0)
        {
            self.ivars()
                .held
                .borrow_mut()
                .insert(id.0, text.to_string());
            return;
        }
        self.ivars().held.borrow_mut().remove(&id.0);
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
            self.conceal();
        }
        self.ivars().quiet.set(quiet);
    }

    /// An input method's call on search item `id`'s field returned
    /// ([`AluTextView::input_call`](super::text::AluTextView)). While it
    /// composes, its provisional text is not reported, as the event for a
    /// search field has no way to say that it is. A write the app made
    /// meanwhile settles when the composition ends, as a text input's does
    /// (the contract's "Text input and IME composition"). Committed, the
    /// user's text wins and is reported, and the held write is dropped;
    /// `cancelled`, the app's write stands and the field shows it. The item
    /// may be disabled by now, which itself ends a composition.
    pub(super) fn input_call_ended(&self, id: ToolbarItemId, cancelled: bool) {
        let (Some(item), Some(shared)) = (self.search_item_of(id), self.ivars().shared.upgrade())
        else {
            return;
        };
        if marked_editor(&item.searchField()).is_some() {
            return;
        }
        // The core hears nothing while a batch is applied (one that moves
        // the focus, or disables the field, ends a composition): settle after
        // it. A write until then waits, as the app does not know the user's
        // text yet.
        if shared.state.try_borrow().map_or(true, |st| st.applying) {
            self.ivars().settling.borrow_mut().insert(id.0, cancelled);
            // SAFETY: the method is defined on this class and takes an
            // object; the run loop retains both until then.
            unsafe {
                let _: () = msg_send![
                    self,
                    performSelector: sel!(aluSettleSearch:),
                    withObject: &*NSNumber::new_u64(id.0),
                    afterDelay: 0.0f64
                ];
            }
            return;
        }
        self.settle_search(id, cancelled, false);
    }

    /// Search item `id`'s composition is over: see
    /// [`input_call_ended`](Self::input_call_ended).
    fn settle_search(&self, id: ToolbarItemId, cancelled: bool, accepted: bool) {
        let Some(item) = self.search_item_of(id) else {
            return;
        };
        let field = item.searchField();
        if marked_editor(&field).is_some() {
            return; // composing again: that one's end settles both
        }
        let held = cancelled.then(|| self.ivars().held.borrow_mut().remove(&id.0));
        match held.flatten() {
            Some(text) => self.set_search_text(id, &text),
            None => self.report_search(id, &field.stringValue().to_string(), accepted),
        }
    }

    /// The window's toolbar goes, and with it whatever its fields still had
    /// to say: nothing is reported from here on.
    fn retire(&self) {
        self.ivars().model.borrow_mut().clear();
        self.ivars().settling.borrow_mut().clear();
        self.ivars().held.borrow_mut().clear();
    }

    /// The order to show the items in. While no search is revealed, the
    /// declared one. Else the search items come after all the others, the
    /// revealed one first: AppKit (26 and 27) finds room for a search field
    /// in any window only there, by showing it as a button that widens when
    /// focused, and does it only for the first search item.
    fn arranged(&self) -> Vec<Retained<NSString>> {
        let declared = self.ivars().declared.borrow().clone();
        let revealed = self.ivars().revealed.borrow();
        if revealed.is_empty() {
            return declared;
        }
        let searches: Vec<String> = self
            .ivars()
            .model
            .borrow()
            .iter()
            .filter(|i| matches!(i.kind, ToolbarItemKind::Search { .. }))
            .map(|i| identifier(i.id))
            .collect();
        let shown: Vec<String> = revealed
            .iter()
            .rev()
            .map(|&id| identifier(ToolbarItemId(id)))
            .collect();
        let (mut away, mut order): (Vec<_>, Vec<_>) = declared
            .into_iter()
            .partition(|i| searches.contains(&i.to_string()));
        // Stable: the searches that are not revealed keep their order.
        away.sort_by_key(|i| {
            let name = i.to_string();
            shown.iter().position(|s| *s == name).unwrap_or(shown.len())
        });
        order.extend(away);
        order
    }

    /// Move the native items into the order they should be in now
    /// ([`arranged`](Self::arranged)), touching no item that need not move.
    /// The search being edited stays where it is, and the others move
    /// around it: taking an item out ends the editing in its field.
    fn rearrange(&self, toolbar: &NSToolbar) {
        let target = self.arranged();
        if *self.ivars().order.borrow() == target {
            return;
        }
        // An item leaving the centre leaves the centred items first; one
        // coming back joins them last.
        if !self.ivars().revealed.borrow().is_empty() {
            self.centre(toolbar);
        }
        let pinned = self.edited_search().and_then(|(id, _)| {
            let id = identifier(id);
            let place = |of: &[Retained<NSString>]| of.iter().position(|i| i.to_string() == id);
            let from = place(&self.ivars().order.borrow())?;
            Some((from, place(&target)?))
        });
        match pinned {
            Some((from, to)) => {
                let (before, after) = (&target[..to], &target[to + 1..]);
                // What goes to the other side leaves this one first.
                let now = self.ivars().order.borrow().clone();
                let mut from = from;
                for at in (0..now.len()).rev().filter(|&at| at != from) {
                    let side = if at < from { before } else { after };
                    if !side.contains(&now[at]) {
                        self.take_out(toolbar, at);
                    }
                }
                from -= now[..from].iter().filter(|i| !before.contains(i)).count();
                let after = self.arrange(toolbar, from + 1, 0, after);
                self.arrange(toolbar, 0, after + 1, before);
            }
            None => {
                self.arrange(toolbar, 0, 0, &target);
            }
        }
        self.centre(toolbar);
    }

    fn take_out(&self, toolbar: &NSToolbar, at: usize) {
        // No borrow held over a call to AppKit, which calls back.
        self.ivars().order.borrow_mut().remove(at);
        toolbar.removeItemAtIndex(at as isize);
    }

    /// Make the items from `start` on, but the last `rest`, `target`, and
    /// return how many they are now: `order` never has one that AppKit did
    /// not take, which the next change tries again.
    fn arrange(
        &self,
        toolbar: &NSToolbar,
        start: usize,
        rest: usize,
        target: &[Retained<NSString>],
    ) -> usize {
        let mut target = target.to_vec();
        let part = || {
            let order = self.ivars().order.borrow();
            order[start..order.len() - rest].to_vec()
        };
        let mut at = 0;
        while at < target.len() {
            let now = part();
            if now.get(at) == Some(&target[at]) {
                at += 1;
            } else if at + 1 < now.len() && now[at + 1] == target[at] {
                self.take_out(toolbar, start + at); // it goes, or goes further on
            } else {
                if let Some(from) = now.iter().skip(at).position(|i| *i == target[at]) {
                    self.take_out(toolbar, start + at + from);
                }
                let to = start + at;
                self.ivars()
                    .order
                    .borrow_mut()
                    .insert(to, target[at].clone());
                toolbar.insertItemWithItemIdentifier_atIndex(&target[at], to as isize);
                let items = toolbar.items();
                if to < items.count() && *items.objectAtIndex(to).itemIdentifier() == *target[at] {
                    at += 1;
                } else {
                    self.ivars().order.borrow_mut().remove(to);
                    target.remove(at);
                }
            }
        }
        while part().len() > target.len() {
            self.take_out(toolbar, start + target.len());
        }
        target.len()
    }

    /// Whether search item `id`'s field has text.
    fn has_query(&self, id: u64) -> bool {
        self.search_item_of(ToolbarItemId(id))
            .is_some_and(|item| !item.searchField().stringValue().is_empty())
    }

    /// Bring search item `id` out of the overflow menu, where its field is
    /// in no window and cannot have focus, by moving it
    /// ([`arranged`](Self::arranged)); a higher visibility priority or fewer
    /// items elsewhere bring nothing back. (Choosing the item in the
    /// overflow menu widens the window for good instead, past the screen's
    /// edge or a fixed size if need be, which is no thing for an app's
    /// `focus()` to do.) It stays there until its search is over
    /// ([`conceal`](Self::conceal)).
    ///
    /// One search is revealed at a time. Another one's goes back, or if it
    /// holds a query, comes next: in the window where there is room, else in
    /// the overflow menu, until this search is over.
    fn reveal(&self, id: ToolbarItemId, window: &NSWindow, toolbar: &NSToolbar) {
        let mut revealed = self.ivars().revealed.borrow().clone();
        revealed.retain(|&other| other != id.0 && self.has_query(other));
        revealed.push(id.0);
        *self.ivars().revealed.borrow_mut() = revealed;
        self.rearrange(toolbar);
        window.layoutIfNeeded();
    }

    /// Put the revealed search items back in their places once their
    /// search is over: the field is empty and without the focus. Later than
    /// now, as a field may be in the middle of losing the focus.
    fn conceal(&self) {
        if self.ivars().revealed.borrow().is_empty() {
            return;
        }
        // SAFETY: the method is defined on this class and takes an object
        // or nil; the run loop retains this until then.
        unsafe {
            let _: () = msg_send![
                self,
                performSelector: sel!(aluConcealSearches:),
                withObject: None::<&AnyObject>,
                afterDelay: 0.0f64
            ];
        }
    }

    fn conceal_now(&self) {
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
        // Moving an item ends the editing in its field: wait for the end
        // of that. So it does for a field about to take the focus back,
        // which comes here again if it does not.
        let editing = self.model().iter().any(|i| {
            self.search_item_of(i.id)
                .map(|item| item.searchField())
                .is_some_and(|field| {
                    let ours = field.downcast_ref::<ToolbarSearchField>();
                    field.currentEditor().is_some() || ours.is_some_and(|f| f.still_asked())
                })
        });
        if editing {
            return;
        }
        let mut revealed = self.ivars().revealed.borrow().clone();
        revealed.retain(|&id| self.has_query(id));
        *self.ivars().revealed.borrow_mut() = revealed;
        self.rearrange(&toolbar);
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
    /// undoing a later choice. The field also takes the focus back if the
    /// toolbar's layout ends it while the field opens. An id that is not a
    /// search item, or whose item is disabled, is ignored.
    fn focus_search(&self, id: ToolbarItemId) {
        let Some(item) = self.search_item_of(id) else {
            return;
        };
        // A disabled field takes no focus: leave the toolbar as it is.
        if self.model_item(id).is_none_or(|i| !i.enabled) {
            return;
        }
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
            ours.search_focus_asked(field.clone().into_super().into_super().into_super());
        }
        if field.window().is_none() {
            if let Some(toolbar) = window.toolbar() {
                self.reveal(id, &window, &toolbar);
            }
        }
        if (field.window().is_none() || REVEAL_ALWAYS.get()) && window.isKeyWindow() {
            if let Some(ours) = ours {
                ours.search_reveal_began();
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
        if let Some(native) = self.native_item(id) {
            self.show_state(&native, enabled, checked);
        }
    }

    /// Show a native item's enabled and checked state. Under a modal surface
    /// it is disabled whatever the app has it.
    fn show_state(&self, native: &NSToolbarItem, enabled: bool, checked: Option<bool>) {
        let search = native
            .downcast_ref::<NSSearchToolbarItem>()
            .map(|search| search.searchField());
        let enabled = enabled && self.uncovered(search.is_some());
        if let Some(field) = search.filter(|_| !enabled) {
            if let Some(editor) = marked_editor(&field) {
                let this = (self.retain(), ToolbarItemId(field.tag() as u64));
                let this = super::text::Disabling::Search(this);
                super::text::while_disabling(&editor, this, &field);
            }
        }
        let quiet = self.ivars().quiet.replace(true);
        native.setEnabled(enabled);
        if let Some(control) = native
            .view()
            .and_then(|v| v.downcast::<objc2_app_kit::NSControl>().ok())
        {
            control.setEnabled(enabled);
        }
        if let Some(search) = native.downcast_ref::<NSSearchToolbarItem>() {
            search.searchField().setEnabled(enabled);
            // Disabling it may have ended a search with no word of it.
            self.conceal();
        }
        if let Some(checked) = checked {
            show_checked(native, checked);
        }
        self.ivars().quiet.set(quiet);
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
    /// `SetToolbar`: replace `window`'s toolbar, change it in place if it
    /// keeps an item, or remove it.
    pub(super) fn set_toolbar(self: &Rc<Self>, window: WindowId, toolbar: Option<NativeToolbar>) {
        let Some(native) = self.native_window(window) else {
            super::violation(format_args!("SetToolbar for unknown {window:?}"));
            return;
        };
        if let (Some(model), Some(delegate), Some(current)) = (
            &toolbar,
            self.toolbar_delegate(window),
            self.native_toolbar(window),
        ) {
            if delegate.repeats(&model.items) {
                delegate.update(&current, model.items.clone());
                native.setTitleVisibility(title_visibility(delegate.hides_title()));
                return;
            }
        }
        let old = self
            .state
            .borrow_mut()
            .windows
            .get_mut(&window)
            .and_then(|entry| entry.toolbar.take());
        if let Some(old) = &old {
            old.delegate.retire();
        }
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
