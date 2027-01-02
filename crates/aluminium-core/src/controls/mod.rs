//! The themed control tier, and the dispatch that picks a control's tier.
//!
//! Every control has two renderings (design review §3.1):
//!
//! * the **native tier**, the platform's own widget;
//! * the **themed tier**, a composition of native primitives (`Surface`,
//!   `Label`, `Shape`, and a native text editor where there is text entry)
//!   driven by pointer, focus and key events and styled entirely by the
//!   theme's component styles ([`Components`](crate::theme::Components)).
//!   It is written once, here, and looks the same on every platform.
//!
//! # Which tier a control uses
//!
//! [`resolve_tier_for`] decides, in this order (the dispatcher mounts what
//! it says):
//!
//! 0. keyboard beats appearance: a button with a default or cancel role
//!    or a shortcut stays native, whatever the app or theme asks, where
//!    the backend's themed surfaces cannot take those keys
//!    ([`ControlNeeds`]);
//! 1. the control's own `.control_style(..)`;
//! 2. the nearest [`ThemeScope`](crate::theme::ThemeScope)'s theme, else
//!    the app's ([`Theme::control_style`](crate::theme::Theme));
//! 3. for [`ControlStyle::Auto`], the backend's [`Capabilities`]: a control
//!    of a kind the §3.1 table draws themed is themed when the backend's
//!    native controls fall short of the bar (they cannot render the
//!    theme's button styles and control sizes:
//!    [`native_controls_meet_the_bar`]) **and** the backend implements the
//!    primitive contract the themed tier is built on
//!    ([`themed_tier_supported`]), and, for a control whose state
//!    assistive technology reads ([`ControlKind::reports_state`]), its
//!    surfaces can report that state (`surface_accessibility_state`):
//!    accessibility beats appearance. Otherwise it is native. With
//!    [`AUTO_RESOLVES_THEMED`] on (since wave 4), that is native on macOS
//!    and GTK, native headless (which draws nothing, so claims no shapes),
//!    and on Win32 themed buttons and text fields, with the stateful
//!    controls native until Win32 reports their state.
//!
//! Labels, images, scroll views, text areas, menus, dialogs and tooltips
//! are always native. Text inputs keep their native editor (and so the
//! platform's IME, selection and editing behaviour) in both tiers; the
//! themed tier draws chrome around it.
//!
//! The tier is resolved when the control is mounted, where the theme in
//! scope and the backend are known, so a control inside
//! `ThemeScope::control_style(..)` follows the scope even though it was
//! built before the scope existed. A control whose tier the theme decides
//! (no `.control_style(..)` of its own) keeps following it: when a theme
//! change changes how it resolves, the control is remounted at the new
//! tier inside a layout-transparent rebuild boundary, keeping the value
//! the user gave it and keyboard focus. A theme change that leaves the
//! tier alone rebuilds nothing. Dividers, and controls that pin their
//! tier, never swap.
//!
//! # Accessibility
//!
//! A themed control is one accessibility element, exposed exactly as its
//! native twin: the outer `Surface` carries the role
//! ([`Prop::AccessibilityRole`](crate::protocol::Prop::AccessibilityRole)),
//! the accessible name, the value (`Checked`, `Value` and `Range`,
//! `Items` and `Selected`, `Indeterminate`), `Enabled`, and the press
//! action (it is clickable). Its inner parts are hidden from assistive
//! technology.
//!
//! # Components are data-shaped
//!
//! Each themed control is a props struct ([`ButtonProps`], [`ToggleProps`],
//! ...), slots and events (design review §4.0, rule 10), so the tree-ops
//! layer can register it as a composite kind later. The props may hold
//! reactive values ([`Reactive`](crate::view::Reactive)): that is the Rust
//! sugar layer; a binding sends static values and updates them by op.
//!
//! # Drawing
//!
//! The controls draw with the general primitives only: surfaces for
//! fills, strokes, corners and shadows, [`Shape`](crate::view::Shape)
//! paths for glyphs ([`glyphs`]), and native labels for text. No control
//! has a private canvas, so anything drawn here (a terminal grid's runs,
//! cursor and selection, say) can be drawn the same way by app code.

mod button;
pub(crate) mod color;
pub(crate) mod date;
mod dispatch;
mod field;
mod flyout;
pub mod glyphs;
mod indicator;
mod progress;
mod segmented;
mod select;
mod shell;
mod slider;
mod state;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_c;
#[cfg(test)]
mod tests_text;

pub use button::ButtonProps;
pub use color::{
    ColorNames, ColorPicker, ColorPickerProps, ColorPickerStyle, ColorStrings, FlyoutEscape,
};
pub(crate) use date::Patterns;
pub use date::{
    CalendarNames, CalendarWords, DateCommit, DatePicker, DatePickerProps, DatePickerStyle,
    DateTimePicker, DisabledDays, TimePicker,
};
pub(crate) use dispatch::dispatch;
pub(crate) use field::FieldInvalid;
pub use field::{SearchField, SearchFieldProps};
pub use indicator::{RadioProps, ToggleProps};
pub use progress::ProgressProps;
pub use segmented::{Segmented, SegmentedProps};
pub use select::SelectProps;
pub(crate) use shell::pressed_control_needs_focus;
pub use slider::SliderProps;
pub(crate) use state::{gated, EnabledGate, Model, CLEAR};

use crate::protocol::Capabilities;
use crate::theme::ControlStyle;

/// The controls that have a themed rendering.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum ControlKind {
    Button,
    Checkbox,
    Switch,
    RadioGroup,
    Slider,
    ProgressBar,
    /// The closed face; the menu it opens is always native.
    Select,
    /// The chrome around a native editor.
    TextInput,
    /// The chrome around a native secure editor.
    SecureInput,
    /// The chrome and steppers around a native numeric editor.
    NumberInput,
    Divider,
    /// A segmented control. No native kind: always themed.
    Segmented,
    /// A search field. No native kind: always themed chrome around a
    /// native editor.
    SearchField,
    /// A date, time or date and time picker: a field with a pop-up
    /// calendar, or a month in the page. Themed too where the backend has
    /// no native one (`Capabilities::date_picker` and `calendar`) or an
    /// option asks for what the native one cannot do.
    DatePicker,
    /// A colour picker: a well that opens a panel, the panel in the page,
    /// or swatches. Themed too where the backend has no native well
    /// (`Capabilities::color_well`), for the panel in the page and the
    /// swatches, and where an option asks for what the platform's panel
    /// cannot do.
    ColorPicker,
}

impl ControlKind {
    /// Whether the protocol has a native widget for this kind.
    pub const fn has_native(self) -> bool {
        !matches!(self, ControlKind::Segmented | ControlKind::SearchField)
    }

    /// Whether `Auto` draws this kind themed on a backend whose native
    /// controls fall short (the "Windows" column of review §3.1). Dividers
    /// stay native: a native separator already matches.
    pub const fn themed_by_auto(self) -> bool {
        !matches!(self, ControlKind::Divider)
    }

    /// Whether a control of this kind whose tier the theme decides is
    /// remounted when a theme change changes that tier. A divider is not:
    /// it looks the same in both tiers, and its layout depends on its
    /// parent's axis.
    pub const fn swaps_tier(self) -> bool {
        self.has_native() && !matches!(self, ControlKind::Divider)
    }

    /// Whether a control of this kind has state that assistive technology
    /// reads (checked, a value, a selection), which a themed surface
    /// reports only with `Capabilities::surface_accessibility_state`.
    pub const fn reports_state(self) -> bool {
        matches!(
            self,
            ControlKind::Checkbox
                | ControlKind::Switch
                | ControlKind::RadioGroup
                | ControlKind::Slider
                | ControlKind::ProgressBar
                | ControlKind::Select
        )
    }

    /// Whether a control of this kind is a text editor (it has a
    /// selection and takes input-method composition).
    pub const fn edits_text(self) -> bool {
        matches!(
            self,
            ControlKind::TextInput
                | ControlKind::SecureInput
                | ControlKind::NumberInput
                | ControlKind::SearchField
        )
    }
}

/// A control's resolved rendering.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tier {
    Native,
    Themed,
}

/// Whether the backend's native controls meet the quality bar `Auto` asks
/// for: they render the theme's variants, so a native control can follow
/// the theme's button styles and control sizes.
pub const fn native_controls_meet_the_bar(caps: &Capabilities) -> bool {
    caps.button_styles && caps.control_sizes
}

/// Whether the backend implements the primitive contract the themed tier
/// is built on: pointer events with capture, focusable surfaces with key
/// events, the accessibility props, shapes and rounded surfaces.
pub const fn themed_tier_supported(caps: &Capabilities) -> bool {
    caps.pointer_events
        && caps.key_events
        && caps.focus
        && caps.accessibility
        && caps.shapes
        && caps.surface_corner_radii
}

/// Whether `Auto` may resolve to the themed tier at all.
///
/// On since wave 4 (WS-2C, after WS-5D pinned `ControlStyle::Native` in
/// the Win32 tests that test native widgets): `Auto` is themed where the
/// native controls fall short and the backend implements the themed
/// primitives, which is Win32 (review §3.1, decision D2), and native on
/// AppKit, GTK and headless. Windows conformance scenarios, which compare
/// against the headless reference, pin `Native` too; the Windows visual
/// captures show the themed default.
pub const AUTO_RESOLVES_THEMED: bool = true;

/// What a control takes part in, beyond its kind, that its themed tier
/// needs a backend capability for: a button's default or cancel role
/// (`surface_button_roles`) and its shortcut (`surface_key_equivalents`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct ControlNeeds {
    /// A `ButtonRole::Default` or `ButtonRole::Cancel` button: Return or
    /// Escape clicks it.
    pub default_or_cancel_role: bool,
    /// A button with a keyboard shortcut (`KeyEquivalent`).
    pub shortcut: bool,
}

impl ControlNeeds {
    /// Whether a backend with `caps` gives a themed surface all of it.
    pub const fn supported(self, caps: &Capabilities) -> bool {
        (!self.default_or_cancel_role || caps.surface_button_roles)
            && (!self.shortcut || caps.surface_key_equivalents)
    }
}

/// The tier a control of `kind` with no default or cancel role and no
/// shortcut uses: [`resolve_tier_for`] with no [`ControlNeeds`].
pub fn resolve_tier(
    kind: ControlKind,
    explicit: Option<ControlStyle>,
    theme: ControlStyle,
    caps: &Capabilities,
) -> Tier {
    resolve_tier_for(kind, ControlNeeds::default(), explicit, theme, caps)
}

/// The tier a control of `kind` uses, as the control dispatcher mounts it:
/// its own choice (`explicit`), else the theme's (`theme`), with `Auto`
/// decided by `caps` as the module docs describe ([`resolve_auto`]). A
/// kind with no native widget is always themed.
///
/// Keyboard beats appearance: a control whose `needs` the backend's themed
/// surfaces cannot meet stays native even under an explicit or theme-wide
/// `Themed`, so Return, Escape and its shortcut keep working. Otherwise an
/// explicit or theme-wide `Themed` is honoured even on a backend that lacks
/// part of the primitive contract: the app asked for it.
pub fn resolve_tier_for(
    kind: ControlKind,
    needs: ControlNeeds,
    explicit: Option<ControlStyle>,
    theme: ControlStyle,
    caps: &Capabilities,
) -> Tier {
    if !kind.has_native() {
        return Tier::Themed;
    }
    if !needs.supported(caps) {
        return Tier::Native;
    }
    match explicit.unwrap_or(theme) {
        ControlStyle::Native => Tier::Native,
        ControlStyle::Themed => Tier::Themed,
        _ => resolve_auto(kind, caps, AUTO_RESOLVES_THEMED),
    }
}

/// What `Auto` resolves to for `kind` on a backend with `caps`, with the
/// themed tier allowed by `Auto` or not ([`AUTO_RESOLVES_THEMED`]):
/// themed when allowed, the kind is themed by `Auto`, the native controls
/// fall short of the bar and are not preferred all the same
/// (`native_controls_preferred`), and the backend implements the themed
/// primitives.
///
/// Accessibility beats appearance: a kind with state assistive technology
/// reads ([`ControlKind::reports_state`]) stays native where themed
/// surfaces cannot report it (`surface_accessibility_state`).
pub fn resolve_auto(kind: ControlKind, caps: &Capabilities, themed_allowed: bool) -> Tier {
    if themed_allowed
        && kind.themed_by_auto()
        && !native_controls_meet_the_bar(caps)
        && !caps.native_controls_preferred
        && themed_tier_supported(caps)
        && (!kind.reports_state() || caps.surface_accessibility_state)
    {
        Tier::Themed
    } else {
        Tier::Native
    }
}

/// The frame the core last laid widget `id` out at, if it is live and the
/// core can be reached (it can while an event is being handled).
fn frame_of(id: crate::protocol::WidgetId) -> Option<crate::protocol::Rect> {
    crate::runtime::with_current_host(|host, _, _| host.widget_frame(id)).flatten()
}
