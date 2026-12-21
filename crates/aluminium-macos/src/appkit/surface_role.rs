//! `SurfaceRole`: the platform's own look for a surface's role.
//!
//! With `Capabilities::surface_roles` the core sends a surface only its
//! role, not the theme's colours for it, and this backend paints what
//! AppKit uses for that kind of surface: the sidebar's behind-window
//! vibrancy, the system fills for grouped boxes and banners, the control
//! background for cards. Whatever the app sets itself (`Background`,
//! `BorderColor`, `CornerRadius`, `Material`) wins over the role's look;
//! see `SurfaceView`'s paint paths.

use aluminium_core::protocol::{Rgba, Shadow, SurfaceRole};
use aluminium_core::Material;
use objc2::rc::Retained;
use objc2::ClassType;
use objc2_app_kit::NSColor;
use objc2_foundation::{NSOperatingSystemVersion, NSProcessInfo};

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
    /// A drop shadow: its colour and geometry (the geometry's own colour
    /// is unused).
    pub(super) shadow: Option<(Retained<NSColor>, Shadow)>,
    /// Whether AppKit draws a focus ring while the surface has focus. A
    /// popover's panel takes focus only so keys reach it; NSPopover draws
    /// no ring around itself.
    pub(super) focus_ring: bool,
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
        shadow: None,
        focus_ring: true,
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
        // NSPopover's own look: the popover material (vibrant, following
        // the appearance), a hairline outline, the system's rounding, and
        // the soft shadow AppKit gives a popover's window.
        SurfaceRole::Popover => RoleLook {
            material: Some(Material::Popover),
            // In a test's capture, which draws no material, what is under
            // the popover must not show through it.
            background: super::surface::opaque_materials().then(NSColor::windowBackgroundColor),
            border: Some(NSColor::separatorColor()),
            radius: popover_radius(),
            shadow: Some((
                NSColor::shadowColor().colorWithAlphaComponent(0.25),
                Shadow::new(Rgba::rgb(0, 0, 0), 0.0, 4.0, 24.0),
            )),
            focus_ring: false,
            ..none
        },
        other => {
            aluminium_core::unhandled!("appkit", "SurfaceRole", &other);
            none
        }
    }
}

/// NSPopover's corner radius: 10 pt through macOS 15, and the larger
/// concentric rounding of macOS 26's design.
fn popover_radius() -> f32 {
    let at_least_26 =
        NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
            majorVersion: 26,
            minorVersion: 0,
            patchVersion: 0,
        });
    if at_least_26 && !super::availability::legacy() {
        16.0
    } else {
        10.0
    }
}

/// AppKit's fill for large areas such as a group box
/// (`quaternarySystemFillColor`, macOS 14); the control background before
/// it.
fn large_area_fill() -> Retained<NSColor> {
    if super::availability::class_responds(NSColor::class(), objc2::sel!(quaternarySystemFillColor))
    {
        NSColor::quaternarySystemFillColor()
    } else {
        NSColor::controlBackgroundColor()
    }
}
