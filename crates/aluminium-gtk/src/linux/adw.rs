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

/// Initialise libadwaita (after `gtk4::init`), when [`enabled`], and add
/// the surface-role rules to the display.
pub(crate) fn init() -> Result<(), String> {
    #[cfg(feature = "libadwaita")]
    if enabled() {
        libadwaita::init().map_err(|e| format!("libadwaita could not start: {e}"))?;
        install_role_css();
    }
    Ok(())
}

/// The style classes `Prop::SurfaceRole` adds, by role: libadwaita's own
/// where one paints a plain widget without changing its size (`card`,
/// `sidebar-pane`), else a rule of the backend's on libadwaita's named
/// colours (classes such as `toolbar` and `navigation-sidebar` add
/// padding, which would fight the core's frames).
pub(crate) fn role_class(role: aluminium_core::protocol::SurfaceRole) -> Option<&'static str> {
    use aluminium_core::protocol::SurfaceRole as R;
    Some(match role {
        R::Group | R::Card => "card",
        R::Sidebar => "sidebar-pane",
        R::Toolbar => "alu-role-toolbar",
        R::Banner => "alu-role-banner",
        R::Popover => "alu-role-popover",
        _ => return None,
    })
}

/// Every class [`role_class`] may add (removed before another is added).
pub(crate) const ROLE_CLASSES: [&str; 5] = [
    "card",
    "sidebar-pane",
    "alu-role-toolbar",
    "alu-role-banner",
    "alu-role-popover",
];

/// Whether the stylesheet draws `widget`'s shadow, outside its frame: a
/// surface with one of the role classes for something raised. Its content is
/// clipped to its outline (`Overflow::Hidden`, set with the class).
pub(crate) fn casts_own_shadow(widget: &gtk4::Widget) -> bool {
    widget.has_css_class("card") || widget.has_css_class("alu-role-popover")
}

/// The corner radius the stylesheet gives `widget` for its role: 12 for
/// libadwaita's `card`, and a popover's inside its hairline.
pub(crate) fn role_radius(widget: &gtk4::Widget) -> Option<f32> {
    match () {
        _ if widget.has_css_class("card") => Some(12.0),
        _ if widget.has_css_class("alu-role-popover") => Some(popover_radius() - 1.0),
        _ => None,
    }
}

/// The corner radius of libadwaita's own popovers, which 1.7 made rounder.
fn popover_radius() -> f32 {
    #[cfg(feature = "libadwaita")]
    if (libadwaita::major_version(), libadwaita::minor_version()) < (1, 7) {
        return 12.0;
    }
    15.0
}

/// The backend's role rules (libadwaita 1.5+ names every colour used), but for
/// a popover's corners ([`popover_radius`]).
///
/// The popover's are libadwaita's own for `popover > contents`, which no
/// style class offers. Its one-point hairline is drawn just outside the
/// frame (the negative margin), as GTK's is drawn outside the popover's
/// content: a border inside would move the content by a point.
#[cfg(feature = "libadwaita")]
const ROLE_CSS_RULES: &str = "\
.alu-role-toolbar { background-color: @headerbar_bg_color; color: @headerbar_fg_color; }
.alu-role-banner { background-color: alpha(@accent_bg_color, 0.3); }
.alu-role-popover { background-color: @popover_bg_color; color: @popover_fg_color; \
background-clip: padding-box; border: 1px solid alpha(black, 0.14); margin: -1px; \
box-shadow: 0 1px 5px 1px alpha(black, 0.09), 0 2px 14px 3px alpha(black, 0.05); }
";

#[cfg(feature = "libadwaita")]
thread_local! {
    /// The displays the role rules are on, with their provider: once per
    /// display, whatever the number of backend instances.
    static ROLE_CSS: std::cell::RefCell<Vec<(gtk4::glib::WeakRef<gtk4::gdk::Display>, gtk4::CssProvider)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// Style-manager handlers connected and not yet disconnected.
    static STYLE_HANDLERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Add the role rules to the default display, unless they are on it.
#[cfg(feature = "libadwaita")]
fn install_role_css() {
    let Some(display) = gtk4::gdk::Display::default() else {
        return;
    };
    ROLE_CSS.with(|installed| {
        let mut installed = installed.borrow_mut();
        installed.retain(|(d, _)| d.upgrade().is_some());
        if installed
            .iter()
            .any(|(d, _)| d.upgrade().as_ref() == Some(&display))
        {
            return;
        }
        let provider = gtk4::CssProvider::new();
        let radius = popover_radius();
        provider.load_from_string(&format!(
            "{ROLE_CSS_RULES}.alu-role-popover {{ border-radius: {radius}px; }}"
        ));
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let weak = gtk4::glib::WeakRef::new();
        weak.set(Some(&display));
        installed.push((weak, provider));
    });
}

/// The role-rule providers installed and the style-manager handlers
/// connected, process-wide (the test driver's leak check).
pub(crate) fn resources() -> (usize, usize) {
    #[cfg(feature = "libadwaita")]
    {
        let providers = ROLE_CSS.with(|i| {
            i.borrow()
                .iter()
                .filter(|(d, _)| d.upgrade().is_some())
                .count()
        });
        (providers, STYLE_HANDLERS.with(|c| c.get()))
    }
    #[cfg(not(feature = "libadwaita"))]
    (0, 0)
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
        // libadwaita gives its windows a 360x200 minimum (1.6+); the core
        // owns window sizes (`min_size`), as without libadwaita.
        window.set_size_request(-1, -1);
        let blocked = leave_close_requests_to_the_core(window.upcast_ref());
        debug_assert_eq!(blocked, 1, "libadwaita's dialog host handles close-request");
        return window.upcast();
    }
    match app {
        Some(app) => gtk4::ApplicationWindow::new(app),
        None => gtk4::ApplicationWindow::builder().build(),
    }
}

/// libadwaita's dialog host answers its window's `close-request` while a
/// dialog is up by closing the dialog and keeping the window. The contract
/// gives every close request to the core (an alert goes with its window,
/// reporting nothing), so the host's handler is blocked. Returns how many
/// handlers were blocked.
#[cfg(feature = "libadwaita")]
fn leave_close_requests_to_the_core(window: &gtk4::Window) -> u32 {
    let mut child = window.first_child();
    let mut host = None;
    while let Some(widget) = child {
        if widget.type_().name() == "AdwDialogHost" {
            host = Some(widget);
            break;
        }
        child = widget.next_sibling();
    }
    let Some(host) = host else {
        return 0;
    };
    let Some(signal) = gtk4::glib::subclass::signal::SignalId::lookup(
        "close-request",
        gtk4::Window::static_type(),
    ) else {
        return 0;
    };
    let instance: *mut gtk4::glib::gobject_ffi::GObject = window.as_ptr() as *mut _;
    let data: *mut gtk4::glib::gobject_ffi::GObject = host.as_ptr() as *mut _;
    // SAFETY: both are live objects; matching by signal and data only
    // blocks the host's own handlers on this window's `close-request`.
    unsafe {
        gtk4::glib::gobject_ffi::g_signal_handlers_block_matched(
            instance,
            gtk4::glib::gobject_ffi::G_SIGNAL_MATCH_ID
                | gtk4::glib::gobject_ffi::G_SIGNAL_MATCH_DATA,
            gtk4::glib::translate::IntoGlib::into_glib(signal),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            data as *mut _,
        )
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
            // What the style manager would choose itself: leave it the
            // scheme, so its own preference (and later changes) stand.
            Some(appearance) if system_dark() == Some(appearance == Appearance::Dark) => {
                libadwaita::ColorScheme::Default
            }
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

#[cfg(feature = "libadwaita")]
thread_local! {
    /// The style manager's own preference, as last read while it chose.
    static SYSTEM_DARK: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// The style manager's own dark preference (from the portal, or
/// `ADW_DEBUG_COLOR_SCHEME`): its dark state while the app leaves the
/// scheme to it, else as last read then (light before any). `None` without
/// libadwaita.
pub(crate) fn system_dark() -> Option<bool> {
    #[cfg(feature = "libadwaita")]
    if enabled() {
        let manager = libadwaita::StyleManager::default();
        if manager.color_scheme() == libadwaita::ColorScheme::Default {
            let dark = manager.is_dark();
            SYSTEM_DARK.with(|d| d.set(Some(dark)));
            return Some(dark);
        }
        return Some(SYSTEM_DARK.with(|d| d.get()).unwrap_or(false));
    }
    None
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
/// accent state changes. Returns the handlers, for
/// [`disconnect_style_changed`] when the backend instance is done.
pub(crate) fn connect_style_changed(
    on_change: impl Fn() + 'static,
) -> Vec<gtk4::glib::SignalHandlerId> {
    #[cfg(feature = "libadwaita")]
    if enabled() {
        let on_change = std::rc::Rc::new(on_change);
        let manager = libadwaita::StyleManager::default();
        let mut handlers = Vec::new();
        for property in ["dark", "high-contrast", "accent-color"] {
            if manager.find_property(property).is_some() {
                let callback = on_change.clone();
                handlers.push(manager.connect_notify_local(Some(property), move |_, _| callback()));
            }
        }
        STYLE_HANDLERS.with(|c| c.set(c.get() + handlers.len()));
        return handlers;
    }
    let _ = on_change;
    Vec::new()
}

/// Disconnect what [`connect_style_changed`] connected.
pub(crate) fn disconnect_style_changed(handlers: Vec<gtk4::glib::SignalHandlerId>) {
    #[cfg(feature = "libadwaita")]
    if !handlers.is_empty() {
        let manager = libadwaita::StyleManager::default();
        STYLE_HANDLERS.with(|c| c.set(c.get().saturating_sub(handlers.len())));
        for handler in handlers {
            manager.disconnect(handler);
        }
        return;
    }
    let _ = handlers;
}
