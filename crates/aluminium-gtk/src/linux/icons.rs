//! `Prop::Icon` in the symbolic icon theme ("Icons" in the contract).
//!
//! Each semantic icon is the Adwaita icon theme's symbolic icon for it
//! (GNOME's own choices: chevrons are `pan-*`, arrows `go-*`), recoloured
//! by GTK with the widget's foreground or `ImageTint`. Every name below
//! ships in the Adwaita icon theme on Ubuntu 24.04 and 26.04 (a native
//! test loads each one), except `ExternalLink`, which is libadwaita's own
//! `adw-external-link-symbolic` when libadwaita is loaded and the web
//! browser icon otherwise.

use aluminium_core::protocol::{Icon, Rgba};
use gtk4::gdk;
use gtk4::prelude::*;

/// Show `icon` in `picture`, recoloured with `tint` (the theme's label
/// colour when `None`); `None` empties it. A GtkPicture draws a paintable
/// as is, so the symbolic icon is wrapped in [`TintedIcon`], which draws
/// it through `GtkSymbolicPaintable` in the tint.
pub(crate) fn show(picture: &gtk4::Picture, icon: Option<Icon>, tint: Option<Rgba>) {
    let Some(name) = icon.and_then(name) else {
        if let Some(icon) = icon {
            aluminium_core::unhandled!("gtk", "Icon", &icon);
        }
        picture.set_paintable(None::<&gdk::Paintable>);
        return;
    };
    let theme = gtk4::IconTheme::for_display(&picture.display());
    // Symbolic icons are SVG: the lookup size only picks the file.
    let paintable = theme.lookup_icon(
        name,
        &[],
        LOOKUP_SIZE,
        picture.scale_factor(),
        gtk4::TextDirection::None,
        gtk4::IconLookupFlags::FORCE_SYMBOLIC,
    );
    let tint = tint
        .unwrap_or_else(|| super::palette::resolve(aluminium_core::protocol::SystemColor::Label));
    let tinted = TintedIcon::new(paintable, super::props::gdk_rgba(tint));
    picture.set_paintable(Some(&tinted));
}

const LOOKUP_SIZE: i32 = 16;

/// A symbolic icon drawn in one colour.
mod tinted {
    use gtk4::gdk;
    use gtk4::glib;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    pub(crate) struct TintedIcon {
        pub(super) icon: RefCell<Option<gtk4::IconPaintable>>,
        pub(super) color: Cell<[f32; 4]>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TintedIcon {
        const NAME: &'static str = "AluminiumTintedIcon";
        type Type = super::TintedIcon;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for TintedIcon {}

    impl PaintableImpl for TintedIcon {
        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            let Some(icon) = self.icon.borrow().clone() else {
                return;
            };
            let [r, g, b, a] = self.color.get();
            let color = gdk::RGBA::new(r, g, b, a);
            // Foreground, then the error, warning and success colours a
            // symbolic icon may also use: all the tint.
            icon.snapshot_symbolic(snapshot, width, height, &[color, color, color, color]);
        }

        fn intrinsic_width(&self) -> i32 {
            super::LOOKUP_SIZE
        }

        fn intrinsic_height(&self) -> i32 {
            super::LOOKUP_SIZE
        }
    }
}

gtk4::glib::wrapper! {
    /// See [`show`].
    pub(crate) struct TintedIcon(ObjectSubclass<tinted::TintedIcon>)
        @implements gdk::Paintable;
}

impl TintedIcon {
    fn new(icon: gtk4::IconPaintable, color: gdk::RGBA) -> Self {
        use gtk4::subclass::prelude::ObjectSubclassIsExt;
        let this: Self = gtk4::glib::Object::new();
        let imp = this.imp();
        *imp.icon.borrow_mut() = Some(icon);
        imp.color
            .set([color.red(), color.green(), color.blue(), color.alpha()]);
        this
    }
}

/// Draw `picture`'s icon (one [`show`] gave it) in `color` from now on,
/// without a new paintable: for a tint that follows CSS (a table cell's
/// icon in its row's state). True when the colour changed.
pub(crate) fn retint(picture: &gtk4::Picture, color: gdk::RGBA) -> bool {
    use gtk4::subclass::prelude::ObjectSubclassIsExt;
    let Some(icon) = picture
        .paintable()
        .and_then(|p| p.downcast::<TintedIcon>().ok())
    else {
        return false;
    };
    let new = [color.red(), color.green(), color.blue(), color.alpha()];
    icon.imp().color.replace(new) != new
}

/// The colour `picture`'s icon is drawn in, if [`show`] gave it one.
pub(crate) fn tint_of(picture: &gtk4::Picture) -> Option<[f32; 4]> {
    use gtk4::subclass::prelude::ObjectSubclassIsExt;
    let icon = picture.paintable()?.downcast::<TintedIcon>().ok()?;
    Some(icon.imp().color.get())
}

/// The symbolic icon name for `icon`; `None` for one this table does not
/// know (a newer core).
pub(crate) fn name(icon: Icon) -> Option<&'static str> {
    Some(match icon {
        Icon::Add => "list-add-symbolic",
        Icon::Remove => "list-remove-symbolic",
        Icon::Close => "window-close-symbolic",
        Icon::Check => "object-select-symbolic",
        Icon::Delete => "user-trash-symbolic",
        Icon::Edit => "document-edit-symbolic",
        Icon::Search => "system-search-symbolic",
        Icon::Settings => "emblem-system-symbolic",
        Icon::Share => "send-to-symbolic",
        Icon::Refresh => "view-refresh-symbolic",
        Icon::Download => "folder-download-symbolic",
        Icon::Upload => "document-send-symbolic",
        Icon::Copy => "edit-copy-symbolic",
        Icon::Cut => "edit-cut-symbolic",
        Icon::Paste => "edit-paste-symbolic",
        Icon::Undo => "edit-undo-symbolic",
        Icon::Redo => "edit-redo-symbolic",
        Icon::Save => "document-save-symbolic",
        Icon::Print => "printer-symbolic",
        Icon::Filter => "edit-find-symbolic",
        Icon::Sort => "view-sort-ascending-symbolic",
        Icon::More => "view-more-horizontal-symbolic",
        Icon::MoreVertical => "view-more-symbolic",
        Icon::Menu => "open-menu-symbolic",
        Icon::Sidebar => "sidebar-show-symbolic",
        Icon::Inspector => "sidebar-show-right-symbolic",
        Icon::ChevronLeft => "pan-start-symbolic",
        Icon::ChevronRight => "pan-end-symbolic",
        Icon::ChevronUp => "pan-up-symbolic",
        Icon::ChevronDown => "pan-down-symbolic",
        Icon::ArrowLeft => "go-previous-symbolic",
        Icon::ArrowRight => "go-next-symbolic",
        Icon::ArrowUp => "go-up-symbolic",
        Icon::ArrowDown => "go-down-symbolic",
        Icon::Home => "go-home-symbolic",
        Icon::Info => "dialog-information-symbolic",
        Icon::Warning => "dialog-warning-symbolic",
        Icon::Error => "dialog-error-symbolic",
        Icon::Success => "checkbox-checked-symbolic",
        Icon::Help => "help-about-symbolic",
        Icon::Star => "starred-symbolic",
        Icon::Heart => "emote-love-symbolic",
        Icon::Bookmark => "user-bookmarks-symbolic",
        Icon::Flag => "emoji-flags-symbolic",
        Icon::Tag => "bookmark-new-symbolic",
        Icon::Folder => "folder-symbolic",
        Icon::FolderOpen => "folder-open-symbolic",
        Icon::File => "text-x-generic-symbolic",
        Icon::Document => "x-office-document-symbolic",
        Icon::Image => "image-x-generic-symbolic",
        Icon::Link => "insert-link-symbolic",
        Icon::Mail => "mail-unread-symbolic",
        Icon::Send => "mail-send-symbolic",
        Icon::Calendar => "x-office-calendar-symbolic",
        Icon::Clock => "alarm-symbolic",
        Icon::User => "avatar-default-symbolic",
        Icon::Users => "system-users-symbolic",
        Icon::Lock => "changes-prevent-symbolic",
        Icon::Unlock => "changes-allow-symbolic",
        Icon::Key => "dialog-password-symbolic",
        Icon::Eye => "view-reveal-symbolic",
        Icon::EyeOff => "view-conceal-symbolic",
        Icon::Bell => "preferences-system-notifications-symbolic",
        Icon::Play => "media-playback-start-symbolic",
        Icon::Pause => "media-playback-pause-symbolic",
        Icon::Stop => "media-playback-stop-symbolic",
        Icon::SkipForward => "media-skip-forward-symbolic",
        Icon::SkipBack => "media-skip-backward-symbolic",
        Icon::Volume => "audio-volume-high-symbolic",
        Icon::VolumeOff => "audio-volume-muted-symbolic",
        Icon::Microphone => "audio-input-microphone-symbolic",
        Icon::Camera => "camera-photo-symbolic",
        Icon::Location => "mark-location-symbolic",
        Icon::Globe => "preferences-desktop-locale-symbolic",
        Icon::Cloud => "weather-overcast-symbolic",
        Icon::Sun => "weather-clear-symbolic",
        Icon::Moon => "weather-clear-night-symbolic",
        Icon::Grid => "view-grid-symbolic",
        Icon::List => "view-list-symbolic",
        Icon::ZoomIn => "zoom-in-symbolic",
        Icon::ZoomOut => "zoom-out-symbolic",
        Icon::Fullscreen => "view-fullscreen-symbolic",
        Icon::ExitFullscreen => "view-restore-symbolic",
        Icon::Pin => "view-pin-symbolic",
        Icon::Terminal => "utilities-terminal-symbolic",
        Icon::Code => "system-run-symbolic",
        Icon::Bug => "emblem-important-symbolic",
        Icon::Power => "system-shutdown-symbolic",
        Icon::LogOut => "system-log-out-symbolic",
        Icon::Attachment => "mail-attachment-symbolic",
        Icon::Chat => "chat-message-new-symbolic",
        Icon::Phone => "call-start-symbolic",
        Icon::Wifi => "network-wireless-symbolic",
        Icon::Bolt => "thunderbolt-symbolic",
        Icon::ExternalLink => {
            if super::adw::enabled() {
                "adw-external-link-symbolic"
            } else {
                "web-browser-symbolic"
            }
        }
        _ => return None,
    })
}

/// Every icon the table maps, for tests.
pub(crate) const ALL: &[Icon] = &[
    Icon::Add,
    Icon::Remove,
    Icon::Close,
    Icon::Check,
    Icon::Delete,
    Icon::Edit,
    Icon::Search,
    Icon::Settings,
    Icon::Share,
    Icon::Refresh,
    Icon::Download,
    Icon::Upload,
    Icon::Copy,
    Icon::Cut,
    Icon::Paste,
    Icon::Undo,
    Icon::Redo,
    Icon::Save,
    Icon::Print,
    Icon::Filter,
    Icon::Sort,
    Icon::More,
    Icon::MoreVertical,
    Icon::Menu,
    Icon::Sidebar,
    Icon::Inspector,
    Icon::ChevronLeft,
    Icon::ChevronRight,
    Icon::ChevronUp,
    Icon::ChevronDown,
    Icon::ArrowLeft,
    Icon::ArrowRight,
    Icon::ArrowUp,
    Icon::ArrowDown,
    Icon::Home,
    Icon::Info,
    Icon::Warning,
    Icon::Error,
    Icon::Success,
    Icon::Help,
    Icon::Star,
    Icon::Heart,
    Icon::Bookmark,
    Icon::Flag,
    Icon::Tag,
    Icon::Folder,
    Icon::FolderOpen,
    Icon::File,
    Icon::Document,
    Icon::Image,
    Icon::Link,
    Icon::ExternalLink,
    Icon::Mail,
    Icon::Send,
    Icon::Calendar,
    Icon::Clock,
    Icon::User,
    Icon::Users,
    Icon::Lock,
    Icon::Unlock,
    Icon::Key,
    Icon::Eye,
    Icon::EyeOff,
    Icon::Bell,
    Icon::Play,
    Icon::Pause,
    Icon::Stop,
    Icon::SkipForward,
    Icon::SkipBack,
    Icon::Volume,
    Icon::VolumeOff,
    Icon::Microphone,
    Icon::Camera,
    Icon::Location,
    Icon::Globe,
    Icon::Cloud,
    Icon::Sun,
    Icon::Moon,
    Icon::Grid,
    Icon::List,
    Icon::ZoomIn,
    Icon::ZoomOut,
    Icon::Fullscreen,
    Icon::ExitFullscreen,
    Icon::Pin,
    Icon::Terminal,
    Icon::Code,
    Icon::Bug,
    Icon::Power,
    Icon::LogOut,
    Icon::Attachment,
    Icon::Chat,
    Icon::Phone,
    Icon::Wifi,
    Icon::Bolt,
];
