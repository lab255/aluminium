//! `SurfaceRole`: the platform's own look for a surface's role.
//!
//! With `Capabilities::surface_roles` the core sends a surface only its
//! role, not the theme's colours for it, and this backend paints what
//! AppKit uses for that kind of surface: the sidebar's behind-window
//! vibrancy, the system fills for grouped boxes and banners, the control
//! background for cards. Whatever the app sets itself (`Background`,
//! `BorderColor`, `CornerRadius`, `Material`) wins over the role's look;
//! see `SurfaceView`'s paint paths.

use aluminium_core::protocol::SurfaceRole;
use aluminium_core::Material;
use objc2::rc::Retained;
use objc2::ClassType;
use objc2_app_kit::NSColor;

/// What a role paints when the app sets nothing itself.
pub(super) struct RoleLook {
    /// A visual-effect material behind the surface's content.
    pub(super) material: Option<Material>,
    /// The fill, as a dynamic system colour.
    pub(super) background: Option<Retained<NSColor>>,
    /// A 1 pt border, as a dynamic system colour.
    pub(super) border: Option<Retained<NSColor>>,
    /// The corner radius, in points.
    pub(super) radius: f32,
}

/// The macOS look for `role` (the HIG's grouped box, sidebar, card and
/// banner; System Settings' groups are 10 pt rounded boxes on the
/// quaternary system fill with a separator outline).
pub(super) fn role_look(role: SurfaceRole) -> RoleLook {
    let none = RoleLook {
        material: None,
        background: None,
        border: None,
        radius: 0.0,
    };
    match role {
        SurfaceRole::Group => RoleLook {
            background: Some(large_area_fill()),
            border: Some(NSColor::separatorColor()),
            radius: 10.0,
            ..none
        },
        SurfaceRole::Sidebar => RoleLook {
            material: Some(Material::Sidebar),
            ..none
        },
        SurfaceRole::Toolbar => RoleLook {
            background: Some(NSColor::windowBackgroundColor()),
            ..none
        },
        SurfaceRole::Card => RoleLook {
            background: Some(NSColor::controlBackgroundColor()),
            border: Some(NSColor::separatorColor()),
            radius: 12.0,
            ..none
        },
        SurfaceRole::Banner => RoleLook {
            background: Some(large_area_fill()),
            border: Some(NSColor::separatorColor()),
            radius: 8.0,
            ..none
        },
        // WS-4E owns the popover's look; a placeholder until then.
        SurfaceRole::Popover => RoleLook {
            material: Some(Material::Popover),
            radius: 12.0,
            ..none
        },
        other => {
            aluminium_core::unhandled!("appkit", "SurfaceRole", &other);
            none
        }
    }
}

/// AppKit's fill for large areas such as a group box
/// (`quaternarySystemFillColor`, macOS 14); the control background before
/// it.
fn large_area_fill() -> Retained<NSColor> {
    if NSColor::class().responds_to(objc2::sel!(quaternarySystemFillColor)) {
        NSColor::quaternarySystemFillColor()
    } else {
        NSColor::controlBackgroundColor()
    }
}
