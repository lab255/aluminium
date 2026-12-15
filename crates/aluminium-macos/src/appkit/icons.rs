//! Semantic icons as SF Symbols, and the symbol images this backend draws.
//!
//! [`sf_symbol`] maps every [`Icon`] to an SF Symbol available on
//! macOS 14 (decision D9), checked by a native test that asks AppKit for
//! each one. [`symbol_image`] renders a symbol for a box of a given size:
//! at the point size that fills the box, so Core Animation never scales a
//! small raster up (the blur `ListRow::icon` showed), and tinted.

use aluminium_core::protocol::Icon;

use objc2::rc::Retained;
use objc2_app_kit::{NSColor, NSFontWeightRegular, NSImage, NSImageSymbolConfiguration};
use objc2_foundation::NSString;

/// The SF Symbol for `icon`, or `None` for an icon added to the protocol
/// after this table (logged once).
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
        // SF Symbols has no vertical ellipsis glyph on its own; the
        // horizontal one is the macOS "more" convention.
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
        // SF Symbols has no open folder; Finder shows the plain one.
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
        Icon::Play => "play",
        Icon::Pause => "pause",
        Icon::Stop => "stop.fill",
        Icon::SkipForward => "forward.end",
        Icon::SkipBack => "backward.end",
        Icon::Volume => "speaker.wave.2",
        Icon::VolumeOff => "speaker.slash",
        Icon::Microphone => "mic",
        Icon::Camera => "camera",
        Icon::Location => "mappin.and.ellipse",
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

/// The largest box, in points, a symbol in a list row is drawn in: the
/// row icon metric for regular-size inset rows (28 pt rows less their
/// 4 pt vertical insets), as AppKit's sidebar and source-list rows size
/// their icons.
pub(crate) const ROW_ICON_BOX: f64 = 20.0;

/// The ratio of an SF Symbol's drawn height to its point size, for the
/// symbols' typical "medium" scale: a symbol at point size `p` is about
/// `1.2 p` tall with its padding. Dividing a box by it gives the point
/// size that fills the box.
const SYMBOL_HEIGHT_PER_POINT: f64 = 1.2;

/// The point size that makes a symbol fill a `width` × `height` box.
pub(crate) fn point_size_for(width: f64, height: f64) -> f64 {
    (width.min(height) / SYMBOL_HEIGHT_PER_POINT).max(1.0)
}

/// SF Symbol `name` at `point_size`, drawn in `color` (hierarchical, as
/// AppKit's own toolbars and sidebars draw symbols). `None` for a name
/// this system does not have.
pub(crate) fn symbol_image(
    name: &str,
    point_size: Option<f64>,
    color: Option<&NSColor>,
) -> Option<Retained<NSImage>> {
    let base = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        None,
    )?;
    let mut configuration: Option<Retained<NSImageSymbolConfiguration>> = None;
    if let Some(size) = point_size {
        // SAFETY: `NSFontWeightRegular` is a CGFloat constant of AppKit's.
        let weight = unsafe { NSFontWeightRegular };
        configuration =
            Some(NSImageSymbolConfiguration::configurationWithPointSize_weight(size, weight));
    }
    if let Some(color) = color {
        let tint = NSImageSymbolConfiguration::configurationWithHierarchicalColor(color);
        configuration = Some(match configuration {
            Some(size) => size.configurationByApplyingConfiguration(&tint),
            None => tint,
        });
    }
    match configuration {
        Some(configuration) => base.imageWithSymbolConfiguration(&configuration),
        None => Some(base),
    }
}
