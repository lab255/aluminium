//! Light and dark appearance (finding H2).
//!
//! **Reading the system preference.** GTK 4.14 does not read the desktop's
//! colour scheme itself (libadwaita does). This module reads it from the
//! XDG settings portal (`org.freedesktop.appearance color-scheme`: 1 is
//! prefer-dark, 2 prefer-light, 0 no preference) and follows its
//! `SettingChanged` signal. Without a portal, or with no preference, it
//! uses GTK 4.20's own `gtk-interface-color-scheme` setting when GTK has
//! it and it says dark or light, then falls back to the GTK theme name (a
//! `-dark` theme) and to the `gtk-application-prefer-dark-theme` value from
//! the user's `settings.ini`. Changes to any of these are followed. With
//! libadwaita neither of the last two applies: its style manager loads its
//! own stylesheet whatever the theme name, and follows only the colour
//! scheme, so with no portal preference the appearance is the style
//! manager's own (light, or dark under `ADW_DEBUG_COLOR_SCHEME`).
//!
//! **Rendering it.** The effective appearance is written to
//! `gtk-application-prefer-dark-theme`, so the theme's dark variant follows
//! the system the way a libadwaita app would. With libadwaita it is the
//! style manager's colour scheme: forced only when it differs from what
//! the manager would choose itself, and left to the manager otherwise.
//!
//! **Overrides.** GTK has one appearance per process, not per window, so a
//! window's `SetWindowAppearance` override is applied to the whole
//! application: the most recently set override among open windows wins,
//! and every window reports the result. `Capabilities::
//! window_appearance_override` stays `false` to say that a single window
//! cannot differ from the others. A theme with no light variant (a `-dark`
//! theme name) cannot be forced light; windows then report `Dark`, which is
//! what they render.

use aluminium_core::protocol::{Appearance, Environment, Rgba};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE_NAMESPACE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME_KEY: &str = "color-scheme";
/// `contrast`: 1 is high contrast, 0 no preference.
const CONTRAST_KEY: &str = "contrast";
/// `accent-color`: an sRGB triple in 0..1; out of range means unset.
const ACCENT_KEY: &str = "accent-color";
/// GTK 4.20's contrast setting (an enum: no-preference, more, less).
const INTERFACE_CONTRAST: &str = "gtk-interface-contrast";
/// GTK 4.20's colour-scheme setting (an enum: default, dark, light).
const INTERFACE_COLOR_SCHEME: &str = "gtk-interface-color-scheme";

/// How long startup may wait for the portal's answer.
const PORTAL_TIMEOUT_MS: i32 = 1000;

pub(crate) struct SystemAppearance {
    settings: Option<gtk4::Settings>,
    /// Kept alive for its `SettingChanged` subscription.
    portal: RefCell<Option<gio::DBusProxy>>,
    /// The portal's last `color-scheme` value.
    portal_scheme: Rc<Cell<Option<u32>>>,
    /// `gtk-application-prefer-dark-theme` before this backend first wrote
    /// it: the user's own setting.
    initial_prefer_dark: bool,
    /// The portal's last `contrast` value.
    portal_contrast: Rc<Cell<Option<u32>>>,
    /// The portal's last `accent-color`, when set.
    portal_accent: Rc<Cell<Option<(f64, f64, f64)>>>,
    /// An environment the test driver holds in place of the platform's.
    simulated: Cell<Option<Environment>>,
}

impl SystemAppearance {
    /// Must run after GTK is initialized.
    pub(crate) fn new() -> Self {
        let settings = gtk4::Settings::default();
        let initial_prefer_dark = settings
            .as_ref()
            .is_some_and(|s| s.is_gtk_application_prefer_dark_theme());
        let portal = session_bus_available().then(connect_portal).flatten();
        let portal_scheme = portal.as_ref().and_then(read_color_scheme);
        let portal_contrast = portal
            .as_ref()
            .and_then(|p| read_setting(p, APPEARANCE_NAMESPACE, CONTRAST_KEY))
            .and_then(unwrap_u32);
        let portal_accent = portal
            .as_ref()
            .and_then(|p| read_setting(p, APPEARANCE_NAMESPACE, ACCENT_KEY))
            .and_then(unwrap_accent);
        SystemAppearance {
            settings,
            portal: RefCell::new(portal),
            portal_scheme: Rc::new(Cell::new(portal_scheme)),
            initial_prefer_dark,
            portal_contrast: Rc::new(Cell::new(portal_contrast)),
            portal_accent: Rc::new(Cell::new(portal_accent)),
            simulated: Cell::new(None),
        }
    }

    /// The platform's accessibility and display settings
    /// (`Event::EnvironmentChanged`):
    ///
    /// * `reduce_motion`: `gtk-enable-animations` off (GTK reads the
    ///   desktop's animation setting into it);
    /// * `increase_contrast`: the portal's `contrast`, GTK 4.20's
    ///   `gtk-interface-contrast`, a high-contrast theme, or libadwaita's
    ///   style manager's high contrast;
    /// * `accent`: the portal's `accent-color`, when the desktop sets one;
    /// * `text_scale`: `gtk-xft-dpi` over 96 dpi (the desktop's text scaling
    ///   factor ends up there).
    pub(crate) fn environment(&self) -> Environment {
        if let Some(simulated) = self.simulated.get() {
            return simulated;
        }
        let mut environment = Environment::default();
        if let Some(settings) = &self.settings {
            environment.reduce_motion = !settings.is_gtk_enable_animations();
            let dpi = settings.gtk_xft_dpi();
            if dpi > 0 {
                let scale = dpi as f32 / (96.0 * 1024.0);
                // Rounded to 1/1000: the setting is fixed point.
                environment.text_scale = (scale * 1000.0).round() / 1000.0;
            }
        }
        let interface_more = self.settings.as_ref().is_some_and(|settings| {
            settings.find_property(INTERFACE_CONTRAST).is_some()
                && glib::EnumValue::from_value(&settings.property_value(INTERFACE_CONTRAST))
                    .is_some_and(|(_, v)| v.nick() == "more")
        });
        let theme_high = self
            .settings
            .as_ref()
            .and_then(|s| s.gtk_theme_name())
            .is_some_and(|name| name.to_ascii_lowercase().contains("highcontrast"));
        // libadwaita's style manager also reads `ADW_DEBUG_HIGH_CONTRAST`.
        environment.increase_contrast = self.portal_contrast.get() == Some(1)
            || interface_more
            || theme_high
            || super::adw::high_contrast();
        environment.accent = self.portal_accent.get().map(|(r, g, b)| {
            let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            Rgba::rgb(byte(r), byte(g), byte(b))
        });
        environment
    }

    /// Call `on_change` whenever the environment may have changed. Returns
    /// the `GtkSettings` handlers (see [`connect_changed`](Self::connect_changed)).
    pub(crate) fn connect_environment_changed(
        &self,
        on_change: impl Fn() + 'static,
    ) -> Vec<glib::SignalHandlerId> {
        let on_change = Rc::new(on_change);
        let mut handlers = Vec::new();
        if let Some(settings) = &self.settings {
            for property in [
                "gtk-enable-animations",
                "gtk-xft-dpi",
                "gtk-theme-name",
                INTERFACE_CONTRAST,
            ] {
                if settings.find_property(property).is_some() {
                    let callback = on_change.clone();
                    handlers.push(
                        settings.connect_notify_local(Some(property), move |_, _| callback()),
                    );
                }
            }
        }
        if let Some(portal) = self.portal.borrow().as_ref() {
            let contrast = self.portal_contrast.clone();
            let accent = self.portal_accent.clone();
            portal.connect_local("g-signal", false, move |values| {
                let signal: String = values.get(2)?.get().ok()?;
                let params: glib::Variant = values.get(3)?.get().ok()?;
                if signal != "SettingChanged" {
                    return None;
                }
                let namespace = params.try_child_value(0)?.get::<String>()?;
                let key = params.try_child_value(1)?.get::<String>()?;
                if namespace != APPEARANCE_NAMESPACE {
                    return None;
                }
                let value = params.try_child_value(2)?;
                match key.as_str() {
                    CONTRAST_KEY => contrast.set(unwrap_u32(value)),
                    ACCENT_KEY => accent.set(unwrap_accent(value)),
                    _ => return None,
                }
                on_change();
                None
            });
        }
        handlers
    }

    /// The system's preferred appearance.
    pub(crate) fn system(&self) -> Appearance {
        match self.portal_scheme.get() {
            Some(1) => return Appearance::Dark,
            Some(2) => return Appearance::Light,
            _ => {}
        }
        // libadwaita's style manager reads the portal itself and writes
        // the scheme it renders into `gtk-interface-color-scheme`, so with
        // it that setting says what the app forced, not what the system
        // prefers: the manager's own preference stands (it also ignores
        // the theme name).
        if let Some(dark) = super::adw::system_dark() {
            return if dark {
                Appearance::Dark
            } else {
                Appearance::Light
            };
        }
        if let Some(appearance) = self.interface_color_scheme() {
            return appearance;
        }
        if self.theme_is_dark_only() || self.initial_prefer_dark {
            Appearance::Dark
        } else {
            Appearance::Light
        }
    }

    /// `gtk-interface-color-scheme` when GTK has it (4.20+) and it states a
    /// preference.
    fn interface_color_scheme(&self) -> Option<Appearance> {
        let settings = self.settings.as_ref()?;
        settings.find_property(INTERFACE_COLOR_SCHEME)?;
        let value = settings.property_value(INTERFACE_COLOR_SCHEME);
        let (_, scheme) = glib::EnumValue::from_value(&value)?;
        match scheme.nick() {
            "dark" => Some(Appearance::Dark),
            "light" => Some(Appearance::Light),
            _ => None,
        }
    }

    /// The theme has no light variant to switch to (never with
    /// libadwaita, which ignores the theme name).
    pub(crate) fn theme_is_dark_only(&self) -> bool {
        !super::adw::enabled()
            && self
                .settings
                .as_ref()
                .and_then(|s| s.gtk_theme_name())
                .is_some_and(|name| name.to_ascii_lowercase().ends_with("-dark"))
    }

    /// Render `appearance`: ask the theme for its dark or light variant.
    pub(crate) fn render(&self, appearance: Appearance) {
        if super::adw::render(Some(appearance)) {
            return;
        }
        if let Some(settings) = &self.settings {
            let dark = appearance == Appearance::Dark;
            if settings.is_gtk_application_prefer_dark_theme() != dark {
                settings.set_gtk_application_prefer_dark_theme(dark);
            }
        }
    }

    /// Put back the user's own dark-theme preference (for a test driver
    /// that is done with the process-wide setting).
    pub(crate) fn restore(&self) {
        if super::adw::render(None) {
            return;
        }
        if let Some(settings) = &self.settings {
            settings.set_gtk_application_prefer_dark_theme(self.initial_prefer_dark);
        }
    }

    /// Call `on_change` whenever the system preference may have changed.
    /// Returns the `GtkSettings` handlers, which outlive this backend
    /// instance unless the caller disconnects them (the portal subscription
    /// ends with the proxy).
    pub(crate) fn connect_changed(
        &self,
        on_change: impl Fn() + 'static,
    ) -> Vec<glib::SignalHandlerId> {
        let on_change = Rc::new(on_change);
        let mut handlers = Vec::new();
        if let Some(settings) = &self.settings {
            let callback = on_change.clone();
            handlers.push(settings.connect_gtk_theme_name_notify(move |_| callback()));
            if settings.find_property(INTERFACE_COLOR_SCHEME).is_some() {
                let callback = on_change.clone();
                handlers.push(
                    settings
                        .connect_notify_local(Some(INTERFACE_COLOR_SCHEME), move |_, _| callback()),
                );
            }
        }
        if let Some(portal) = self.portal.borrow().as_ref() {
            let scheme = self.portal_scheme.clone();
            let callback = on_change;
            portal.connect_local("g-signal", false, move |values| {
                let signal: String = values.get(2)?.get().ok()?;
                let params: glib::Variant = values.get(3)?.get().ok()?;
                if signal == "SettingChanged" {
                    if let Some(value) = parse_setting_changed(&params) {
                        scheme.set(Some(value));
                        callback();
                    }
                }
                None
            });
        }
        handlers
    }

    /// Report `environment` in place of the platform's until called with
    /// `None` (the test driver's `simulate_environment`).
    pub(crate) fn simulate_environment(&self, environment: Option<Environment>) {
        self.simulated.set(environment);
    }

    /// The accent the backend must define over the theme's: the
    /// environment's, unless libadwaita applies the desktop's itself (a
    /// simulated accent is always defined: libadwaita cannot see it).
    pub(crate) fn accent_to_define(&self) -> Option<Rgba> {
        let accent = self.environment().accent;
        if self.simulated.get().is_none() && super::adw::follows_portal_accent() {
            None
        } else {
            accent
        }
    }

    /// Act as if the portal had reported `scheme` (the test driver's way to
    /// change the system appearance without a desktop session).
    pub(crate) fn simulate_portal_scheme(&self, scheme: Option<u32>) {
        self.portal_scheme.set(scheme);
    }
}

/// Whether a session bus can be reached without GLib autolaunching one
/// (which would spawn a bus daemon from an app that only wanted a setting).
fn session_bus_available() -> bool {
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
        || std::env::var_os("XDG_RUNTIME_DIR")
            .is_some_and(|dir| std::path::Path::new(&dir).join("bus").exists())
}

fn connect_portal() -> Option<gio::DBusProxy> {
    gio::DBusProxy::for_bus_sync(
        gio::BusType::Session,
        gio::DBusProxyFlags::DO_NOT_LOAD_PROPERTIES,
        None,
        PORTAL_NAME,
        PORTAL_PATH,
        PORTAL_SETTINGS,
        None::<&gio::Cancellable>,
    )
    .ok()
}

fn read_color_scheme(proxy: &gio::DBusProxy) -> Option<u32> {
    unwrap_u32(read_setting(proxy, APPEARANCE_NAMESPACE, COLOR_SCHEME_KEY)?)
}

/// An sRGB triple inside any number of `v` wrappers; `None` when it is out
/// of range (the portal's way of saying unset).
fn unwrap_accent(mut value: glib::Variant) -> Option<(f64, f64, f64)> {
    while value.is_type(glib::VariantTy::VARIANT) {
        value = value.as_variant()?;
    }
    let (r, g, b) = value.get::<(f64, f64, f64)>()?;
    [r, g, b]
        .iter()
        .all(|c| (0.0..=1.0).contains(c))
        .then_some((r, g, b))
}

/// One portal setting, still wrapped.
fn read_setting(proxy: &gio::DBusProxy, namespace: &str, key: &str) -> Option<glib::Variant> {
    let args = (namespace, key).to_variant();
    // `ReadOne` is portal version 2; `Read` (which wraps the value once
    // more) is the fallback for older portals.
    let reply = ["ReadOne", "Read"].iter().find_map(|method| {
        proxy
            .call_sync(
                method,
                Some(&args),
                gio::DBusCallFlags::NONE,
                PORTAL_TIMEOUT_MS,
                None::<&gio::Cancellable>,
            )
            .ok()
    })?;
    reply.try_child_value(0)
}

/// `SettingChanged(namespace, key, value)`, when it is the colour scheme.
fn parse_setting_changed(params: &glib::Variant) -> Option<u32> {
    let namespace = params.try_child_value(0)?.get::<String>()?;
    let key = params.try_child_value(1)?.get::<String>()?;
    if namespace != APPEARANCE_NAMESPACE || key != COLOR_SCHEME_KEY {
        return None;
    }
    unwrap_u32(params.try_child_value(2)?)
}

/// A `u32` inside any number of `v` wrappers. The type is checked before
/// each unwrap: unwrapping a non-`v` value is a GLib precondition failure.
fn unwrap_u32(mut value: glib::Variant) -> Option<u32> {
    while value.is_type(glib::VariantTy::VARIANT) {
        value = value.as_variant()?;
    }
    value.get::<u32>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_values_unwrap_through_variant_layers() {
        let once = 1u32.to_variant().to_variant();
        assert_eq!(unwrap_u32(once), Some(1));
        let twice = 2u32.to_variant().to_variant().to_variant();
        assert_eq!(unwrap_u32(twice), Some(2));
        assert_eq!(unwrap_u32("dark".to_variant()), None);
    }

    /// `g_variant_get_variant` on a non-`v` value is a precondition
    /// failure: GLib logs a CRITICAL (fatal under `G_DEBUG=fatal-criticals`).
    #[test]
    fn unwrapping_raises_no_glib_critical() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CRITICALS: AtomicUsize = AtomicUsize::new(0);
        let handler = glib::log_set_handler(
            Some("GLib"),
            glib::LogLevels::LEVEL_CRITICAL,
            false,
            false,
            |_, _, message| {
                eprintln!("GLib-CRITICAL: {message}");
                CRITICALS.fetch_add(1, Ordering::SeqCst);
            },
        );
        assert_eq!(unwrap_u32(1u32.to_variant().to_variant()), Some(1));
        assert_eq!(unwrap_u32(2u32.to_variant()), Some(2));
        assert_eq!(unwrap_u32("dark".to_variant()), None);
        glib::log_remove_handler(Some("GLib"), handler);
        assert_eq!(CRITICALS.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn setting_changed_is_filtered_to_the_colour_scheme() {
        let scheme = glib::Variant::tuple_from_iter([
            APPEARANCE_NAMESPACE.to_variant(),
            COLOR_SCHEME_KEY.to_variant(),
            1u32.to_variant().to_variant(),
        ]);
        assert_eq!(parse_setting_changed(&scheme), Some(1));
        let other = glib::Variant::tuple_from_iter([
            APPEARANCE_NAMESPACE.to_variant(),
            "accent-color".to_variant(),
            1u32.to_variant().to_variant(),
        ]);
        assert_eq!(parse_setting_changed(&other), None);
    }
}
