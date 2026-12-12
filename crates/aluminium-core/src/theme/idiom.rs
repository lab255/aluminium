//! Idioms: a platform's behavioural and structural conventions, as data.
//!
//! An [`Idiom`] says where the default button goes, where commands
//! surface, how a form is laid out and how settings are presented. It is
//! carried by the theme ([`Theme::idiom`](super::Theme)) so semantic
//! components can read it while building. See `DESIGN_SYSTEM.md` §2.1 and
//! §2.4: a kit changes appearance, not these conventions, so the
//! behavioural fields (`button_order`, `menu_placement`,
//! `settings_presentation`) should follow the platform; the presentational
//! ones (`form_style`, `label_alignment`) may be overridden.

/// The desktop platform a backend runs on, as reported by
/// [`PlatformMetrics::platform`](crate::metrics::PlatformMetrics::platform).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum Platform {
    /// macOS (AppKit).
    MacOS,
    /// Windows (Win32).
    Windows,
    /// Linux and other freedesktop systems (GTK 4 and libadwaita), whose
    /// design system is GNOME's.
    Linux,
}

impl Platform {
    /// The platform this binary was compiled for. Targets without a
    /// desktop backend of their own (other Unixes) report
    /// [`Platform::Linux`], whose backend they would use; Apple's mobile
    /// targets report [`Platform::MacOS`].
    pub const fn current() -> Self {
        if cfg!(target_os = "windows") {
            Platform::Windows
        } else if cfg!(target_vendor = "apple") {
            Platform::MacOS
        } else {
            Platform::Linux
        }
    }
}

/// Whether a focused clickable control handles plain Return, or the
/// window's default button does. Return has exactly one owner per press:
/// the focused widget gets the first claim, and only if it does not take
/// the key does the default button fire. See "Keyboard dispatch" in
/// `docs/BACKEND_CONTRACT.md`. Space presses a focused clickable control
/// on every platform.
///
/// This follows the backend's platform, not the theme: a kit changes how
/// controls look, not how the keyboard behaves. Read it with
/// [`return_key`](crate::return_key).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum ReturnKey {
    /// Return goes to the default button; a focused clickable surface or
    /// themed button does not take it (macOS).
    DefaultButton,
    /// Return activates the focused clickable surface or themed button,
    /// and the default button does not fire (Windows, GNOME).
    FocusedControl,
}

impl ReturnKey {
    /// The convention of `platform`.
    pub const fn for_platform(platform: Platform) -> Self {
        match platform {
            Platform::Windows | Platform::Linux => ReturnKey::FocusedControl,
            _ => ReturnKey::DefaultButton,
        }
    }
}

/// Where a dialog's default (affirmative) button sits relative to its
/// cancel button.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum ButtonOrder {
    /// Cancel, then the default button at the trailing end (macOS, GNOME).
    DefaultTrailing,
    /// The default button first, then cancel (Windows).
    DefaultLeading,
}

/// How a form lays out its labels and controls.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum FormStyle {
    /// Chosen by the idiom for where the form is presented (see
    /// [`Idiom::form_style_for`]).
    Automatic,
    /// Grouped rows: label at the leading row inset, control at the
    /// trailing one (System Settings, Fluent settings cards, boxed lists).
    Grouped,
    /// A label column as wide as the widest label, beside a control column.
    Columns,
    /// Each label above its control.
    Stacked,
}

/// Where a form is presented, for resolving [`FormStyle::Automatic`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum FormContext {
    /// A settings pane or a page: the main content of a window.
    Page,
    /// A dialog, sheet or narrow inspector.
    Dialog,
}

/// How labels align within a label column.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum LabelAlignment {
    /// Against the leading edge.
    Leading,
    /// Against the trailing edge, next to their controls (macOS).
    Trailing,
}

/// Where an app's commands surface.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum MenuPlacement {
    /// A global menu bar that holds every command (macOS).
    GlobalMenuBar,
    /// A menu bar or command bar inside each window (Windows).
    WindowMenuBar,
    /// A primary menu in the header bar (GNOME).
    PrimaryMenu,
}

/// How an app's settings are presented.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum SettingsPresentation {
    /// A separate settings window (macOS, opened with ⌘,).
    Window,
    /// A page inside the main window (Windows).
    Page,
    /// A modal preferences dialog (GNOME).
    Dialog,
}

/// A platform's conventions. Build one with [`Idiom::macos`],
/// [`Idiom::windows`], [`Idiom::gnome`] or [`Idiom::for_platform`], then
/// adjust its public fields.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub struct Idiom {
    /// The platform whose conventions these are.
    pub platform: Platform,
    pub button_order: ButtonOrder,
    /// The form style components use; `Automatic` follows the idiom.
    pub form_style: FormStyle,
    pub label_alignment: LabelAlignment,
    pub menu_placement: MenuPlacement,
    pub settings_presentation: SettingsPresentation,
}

impl Idiom {
    /// macOS: default button trailing, global menu bar, a settings window,
    /// trailing-aligned labels.
    pub const fn macos() -> Self {
        Self {
            platform: Platform::MacOS,
            button_order: ButtonOrder::DefaultTrailing,
            form_style: FormStyle::Automatic,
            label_alignment: LabelAlignment::Trailing,
            menu_placement: MenuPlacement::GlobalMenuBar,
            settings_presentation: SettingsPresentation::Window,
        }
    }

    /// Windows 11: default button leading, an in-window menu or command
    /// bar, a settings page, leading-aligned labels.
    pub const fn windows() -> Self {
        Self {
            platform: Platform::Windows,
            button_order: ButtonOrder::DefaultLeading,
            form_style: FormStyle::Automatic,
            label_alignment: LabelAlignment::Leading,
            menu_placement: MenuPlacement::WindowMenuBar,
            settings_presentation: SettingsPresentation::Page,
        }
    }

    /// GNOME: default button trailing, a primary menu, a preferences
    /// dialog, leading-aligned labels.
    pub const fn gnome() -> Self {
        Self {
            platform: Platform::Linux,
            button_order: ButtonOrder::DefaultTrailing,
            form_style: FormStyle::Automatic,
            label_alignment: LabelAlignment::Leading,
            menu_placement: MenuPlacement::PrimaryMenu,
            settings_presentation: SettingsPresentation::Dialog,
        }
    }

    /// The idiom of `platform`.
    pub const fn for_platform(platform: Platform) -> Self {
        match platform {
            Platform::Windows => Self::windows(),
            Platform::Linux => Self::gnome(),
            _ => Self::macos(),
        }
    }

    /// The form style to use in `context`: [`Idiom::form_style`] unless it
    /// is [`FormStyle::Automatic`], which resolves per platform (owner's
    /// decision D5 for macOS):
    ///
    /// | Platform | `Page` | `Dialog` |
    /// |---|---|---|
    /// | macOS | grouped | label column |
    /// | Windows | grouped (settings cards) | stacked |
    /// | GNOME | grouped (boxed lists) | grouped |
    pub const fn form_style_for(&self, context: FormContext) -> FormStyle {
        match self.form_style {
            FormStyle::Automatic => match (self.platform, context) {
                (_, FormContext::Page) => FormStyle::Grouped,
                (Platform::Windows, FormContext::Dialog) => FormStyle::Stacked,
                (Platform::Linux, FormContext::Dialog) => FormStyle::Grouped,
                (_, FormContext::Dialog) => FormStyle::Columns,
            },
            style => style,
        }
    }
}

impl Default for Idiom {
    fn default() -> Self {
        Self::macos()
    }
}
