//! libadwaita (D1: 1.5+, behind the default `libadwaita` cargo feature).
//!
//! With the feature the backend is a GNOME app: `AdwApplication` (which
//! loads the Adwaita stylesheet and follows the portal itself),
//! `AdwApplicationWindow` with an `AdwToolbarView` holding an
//! `AdwHeaderBar`, the appearance through `AdwStyleManager` (libadwaita
//! warns about `gtk-application-prefer-dark-theme`), and alerts on
//! `AdwAlertDialog`. Without it, or with `ALUMINIUM_GTK_ADWAITA=0` in the
//! environment (one build can then run both configurations, as the
//! conformance suite does), it is a plain GTK app: a `GtkHeaderBar` title
//! bar, the menu bar, `GtkAlertDialog`-era windows, and settings from the
//! portal.
//!
//! Everything else in the backend asks [`enabled`]; the libadwaita types
//! appear only in this module and behind `cfg(feature = "libadwaita")`.

use aluminium_core::protocol::Appearance;
use gtk4::prelude::*;
#[cfg(feature = "libadwaita")]
use libadwaita::prelude::*;
use std::sync::OnceLock;

/// Whether this process uses libadwaita: built with the feature, not
/// switched off by `ALUMINIUM_GTK_ADWAITA=0`, and initialised.
pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        cfg!(feature = "libadwaita")
            && std::env::var("ALUMINIUM_GTK_ADWAITA").map_or(true, |v| v != "0")
    })
}

/// Initialise libadwaita (after `gtk4::init`), when [`enabled`].
pub(crate) fn init() -> Result<(), String> {
    #[cfg(feature = "libadwaita")]
    if enabled() {
        libadwaita::init().map_err(|e| format!("libadwaita could not start: {e}"))?;
    }
    Ok(())
}

/// The application: an `AdwApplication` when [`enabled`].
pub(crate) fn application(
    flags: gtk4::gio::ApplicationFlags,
    id: Option<&str>,
) -> gtk4::Application {
    #[cfg(feature = "libadwaita")]
    if enabled() {
        let mut builder = libadwaita::Application::builder().flags(flags);
        if let Some(id) = id {
            builder = builder.application_id(id);
        }
        return builder.build().upcast();
    }
    let mut builder = gtk4::Application::builder().flags(flags);
    if let Some(id) = id {
        builder = builder.application_id(id);
    }
    builder.build()
}

/// A top-level window: an `AdwApplicationWindow` when [`enabled`].
pub(crate) fn window(app: Option<&gtk4::Application>) -> gtk4::ApplicationWindow {
    #[cfg(feature = "libadwaita")]
    if enabled() {
        let window = match app {
            Some(app) => libadwaita::ApplicationWindow::new(app),
            None => libadwaita::ApplicationWindow::builder().build(),
        };
        return window.upcast();
    }
    match app {
        Some(app) => gtk4::ApplicationWindow::new(app),
        None => gtk4::ApplicationWindow::builder().build(),
    }
}

/// Make `content` the window's content (`AdwApplicationWindow` has its
/// own content property; `set_child` on it is an error).
pub(crate) fn set_window_content(window: &gtk4::ApplicationWindow, content: &gtk4::Widget) {
    #[cfg(feature = "libadwaita")]
    if let Some(window) = window.downcast_ref::<libadwaita::ApplicationWindow>() {
        window.set_content(Some(content));
        return;
    }
    window.set_child(Some(content));
}

/// Render `appearance` through the style manager. `None` gives the
/// choice back to the system. Returns false without libadwaita (the
/// caller then uses `GtkSettings`).
pub(crate) fn render(appearance: Option<Appearance>) -> bool {
    #[cfg(feature = "libadwaita")]
    if enabled() {
        let scheme = match appearance {
            Some(Appearance::Dark) => libadwaita::ColorScheme::ForceDark,
            Some(Appearance::Light) => libadwaita::ColorScheme::ForceLight,
            _ => libadwaita::ColorScheme::Default,
        };
        let manager = libadwaita::StyleManager::default();
        if manager.color_scheme() != scheme {
            manager.set_color_scheme(scheme);
        }
        return true;
    }
    let _ = appearance;
    false
}

/// Whether the style manager renders dark now (`None` without
/// libadwaita).
pub(crate) fn is_dark() -> Option<bool> {
    #[cfg(feature = "libadwaita")]
    if enabled() {
        return Some(libadwaita::StyleManager::default().is_dark());
    }
    None
}

/// Whether the style manager asks for high contrast (the portal's
/// `contrast`, as libadwaita reads it).
pub(crate) fn high_contrast() -> bool {
    #[cfg(feature = "libadwaita")]
    if enabled() {
        return libadwaita::StyleManager::default().is_high_contrast();
    }
    false
}

/// Whether libadwaita applies the desktop's accent to its stylesheet
/// itself (1.6+). It maps the portal's colour to the nearest of its
/// named accents, so the backend then leaves the accent to it.
pub(crate) fn follows_portal_accent() -> bool {
    #[cfg(feature = "libadwaita")]
    if enabled() {
        return libadwaita::major_version() > 1 || libadwaita::minor_version() >= 6;
    }
    false
}

/// Call `on_change` when the style manager's dark, high-contrast or
/// accent state changes.
pub(crate) fn connect_style_changed(on_change: impl Fn() + 'static) {
    #[cfg(feature = "libadwaita")]
    if enabled() {
        let on_change = std::rc::Rc::new(on_change);
        let manager = libadwaita::StyleManager::default();
        for property in ["dark", "high-contrast", "accent-color"] {
            if manager.find_property(property).is_some() {
                let callback = on_change.clone();
                manager.connect_notify_local(Some(property), move |_, _| callback());
            }
        }
        return;
    }
    let _ = on_change;
}
