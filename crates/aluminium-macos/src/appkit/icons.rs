//! The semantic [`Icon`] names (design decision D8) as SF Symbols.
//!
//! One table for every place this backend draws an `Icon`: status items
//! (WS-4 Phase E), and `Prop::Icon` on images and toolbar items (WS-4
//! Phase D extends this module for them). Each
//! name is checked against the running system by the native test
//! `every_icon_has_an_sf_symbol`.

use aluminium_core::protocol::Icon;
use objc2::rc::Retained;
use objc2_app_kit::NSImage;
use objc2_foundation::NSString;

/// The SF Symbol drawn for `icon`, or `None` for an icon newer than this
/// table.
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
