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

use std::collections::HashMap;
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{Event, MenuItemId, NativeStatusItem, PointerButton, StatusItemId};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSCellImagePosition, NSEventMask, NSEventType, NSStatusBar, NSStatusBarButton,
    NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};

use super::app::Shared;
use super::menu::MenuBuilder;

/// One item on screen.
pub(super) struct StatusEntry {
    pub(super) item: Retained<NSStatusItem>,
    /// The button's action target (the button holds it weakly).
    target: Retained<StatusTarget>,
    /// What the core last sent.
    pub(super) model: NativeStatusItem,
    /// The ids of its menu's items, registered in `State.menu_items`.
    menu_items: Vec<MenuItemId>,
}

/// Every status item the core has shown, by id.
#[derive(Default)]
pub(super) struct StatusItems {
    pub(super) items: HashMap<StatusItemId, StatusEntry>,
}

impl StatusItems {
    /// Whether `id` is an item of a status item's menu.
    pub(super) fn owns_menu_item(&self, id: MenuItemId) -> bool {
        self.items.values().any(|e| e.menu_items.contains(&id))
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
);

impl StatusTarget {
    fn new(mtm: MainThreadMarker, shared: Weak<Shared>, id: StatusItemId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TargetIvars { shared, id });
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
        let old = self.services.borrow_mut().status_items.items.remove(&id);
        let Some(model) = item else {
            if let Some(old) = old {
                self.unregister_menu_items(|e| old.menu_items.contains(&e.model.id));
                NSStatusBar::systemStatusBar().removeStatusItem(&old.item);
            }
            return;
        };
        let (mtm, delegate) = {
            let st = self.state.borrow();
            (st.mtm, st.delegate.clone())
        };
        let Some(delegate) = delegate else { return };
        let (item, target, old_menu_items) = match old {
            Some(old) => (old.item, old.target, old.menu_items),
            None => {
                let item =
                    NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
                (
                    item,
                    StatusTarget::new(mtm, Rc::downgrade(self), id),
                    Vec::new(),
                )
            }
        };
        // The menu's item ids are new with every `SetStatusItem`.
        self.unregister_menu_items(|e| old_menu_items.contains(&e.model.id));
        let menu_items = self.apply_status_item(mtm, &item, &target, &delegate, &model);
        self.services.borrow_mut().status_items.items.insert(
            id,
            StatusEntry {
                item,
                target,
                model,
                menu_items,
            },
        );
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
        .and_then(|icon| icons::template_image(icon, description));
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

// ---- Icons ---------------------------------------------------------------

/// A local stand-in for WS-4 Phase D's `icons.rs` (the shared table of
/// semantic icons as SF Symbols, which also serves `Prop::Icon`): once it
/// lands, the status item uses its `sf_symbol` and this goes.
pub(crate) mod icons {
    use aluminium_core::protocol::Icon;
    use objc2::rc::Retained;
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSString;

    /// The SF Symbol drawn for `icon`, or `None` for an icon newer than
    /// this table.
    pub(crate) fn sf_symbol(icon: Icon) -> Option<&'static str> {
        Some(match icon {
            Icon::Add => "plus",
            Icon::Remove => "minus",
            Icon::Close => "xmark",
            Icon::Check => "checkmark",
            Icon::Delete => "trash",
            Icon::Edit => "pencil",
            Icon::Search => "magnifyingglass",
            Icon::Settings => "gearshape",
            Icon::Share => "square.and.arrow.up",
            Icon::Refresh => "arrow.clockwise",
            Icon::Download => "arrow.down.circle",
            Icon::Upload => "arrow.up.circle",
            Icon::Copy => "doc.on.doc",
            Icon::Cut => "scissors",
            Icon::Paste => "doc.on.clipboard",
            Icon::Undo => "arrow.uturn.backward",
            Icon::Redo => "arrow.uturn.forward",
            Icon::Save => "square.and.arrow.down",
            Icon::Print => "printer",
            Icon::Filter => "line.3.horizontal.decrease.circle",
            Icon::Sort => "arrow.up.arrow.down",
            Icon::More => "ellipsis",
            // SF Symbols has no vertical ellipsis (macOS draws "more" as
            // a horizontal one in every layout).
            Icon::MoreVertical => "ellipsis",
            Icon::Menu => "line.3.horizontal",
            Icon::Sidebar => "sidebar.left",
            Icon::Inspector => "sidebar.right",
            Icon::ChevronLeft => "chevron.left",
            Icon::ChevronRight => "chevron.right",
            Icon::ChevronUp => "chevron.up",
            Icon::ChevronDown => "chevron.down",
            Icon::ArrowLeft => "arrow.left",
            Icon::ArrowRight => "arrow.right",
            Icon::ArrowUp => "arrow.up",
            Icon::ArrowDown => "arrow.down",
            Icon::Home => "house",
            Icon::Info => "info.circle",
            Icon::Warning => "exclamationmark.triangle",
            Icon::Error => "xmark.circle",
            Icon::Success => "checkmark.circle",
            Icon::Help => "questionmark.circle",
            Icon::Star => "star",
            Icon::Heart => "heart",
            Icon::Bookmark => "bookmark",
            Icon::Flag => "flag",
            Icon::Tag => "tag",
            Icon::Folder => "folder",
            // SF Symbols has no open folder; Finder draws the same folder.
            Icon::FolderOpen => "folder",
            Icon::File => "doc",
            Icon::Document => "doc.text",
            Icon::Image => "photo",
            Icon::Link => "link",
            Icon::ExternalLink => "arrow.up.right.square",
            Icon::Mail => "envelope",
            Icon::Send => "paperplane",
            Icon::Calendar => "calendar",
            Icon::Clock => "clock",
            Icon::User => "person",
            Icon::Users => "person.2",
            Icon::Lock => "lock",
            Icon::Unlock => "lock.open",
            Icon::Key => "key",
            Icon::Eye => "eye",
            Icon::EyeOff => "eye.slash",
            Icon::Bell => "bell",
            Icon::Play => "play.fill",
            Icon::Pause => "pause.fill",
            Icon::Stop => "stop.fill",
            Icon::SkipForward => "forward.end.fill",
            Icon::SkipBack => "backward.end.fill",
            Icon::Volume => "speaker.wave.2",
            Icon::VolumeOff => "speaker.slash",
            Icon::Microphone => "mic",
            Icon::Camera => "camera",
            Icon::Location => "mappin",
            Icon::Globe => "globe",
            Icon::Cloud => "cloud",
            Icon::Sun => "sun.max",
            Icon::Moon => "moon",
            Icon::Grid => "square.grid.2x2",
            Icon::List => "list.bullet",
            Icon::ZoomIn => "plus.magnifyingglass",
            Icon::ZoomOut => "minus.magnifyingglass",
            Icon::Fullscreen => "arrow.up.left.and.arrow.down.right",
            Icon::ExitFullscreen => "arrow.down.right.and.arrow.up.left",
            Icon::Pin => "pin",
            Icon::Terminal => "terminal",
            Icon::Code => "chevron.left.forwardslash.chevron.right",
            Icon::Bug => "ladybug",
            Icon::Power => "power",
            Icon::LogOut => "rectangle.portrait.and.arrow.right",
            Icon::Attachment => "paperclip",
            Icon::Chat => "bubble.left",
            Icon::Phone => "phone",
            Icon::Wifi => "wifi",
            Icon::Bolt => "bolt",
            other => {
                aluminium_core::unhandled!("appkit", "Icon", &other);
                return None;
            }
        })
    }

    /// `icon` as a template image (drawn in the menu bar's or the control's
    /// own colour), described for accessibility as `description`; `None`
    /// when the system has no such symbol.
    pub(crate) fn template_image(icon: Icon, description: &str) -> Option<Retained<NSImage>> {
        let name = sf_symbol(icon)?;
        let description = (!description.is_empty()).then(|| NSString::from_str(description));
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(name),
            description.as_deref(),
        )?;
        image.setTemplate(true);
        Some(image)
    }

    /// Whether the running system draws `icon` (for the native test).
    pub(crate) fn has_symbol(icon: Icon) -> bool {
        template_image(icon, "").is_some()
    }
}
