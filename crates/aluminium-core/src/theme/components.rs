//! Component styles for the themed tier: per-control, per-state tables
//! written against the theme's tokens.
//!
//! [`Components::standard`] is the one table every built-in theme uses
//! (a design kit fills the slider, progress and switch tracks differently).
//! It refers to colour and metric tokens, never copied values, so a theme
//! (or a design kit) only has to produce tokens: editing a palette or a
//! metric restyles every control and container that refers to it.
//!
//! The themed controls in [`crate::controls`] read these tables; the
//! container styles (`group`, `list_row`, `toolbar`, ...) are for the
//! composed pieces of the semantic components.

use super::color::{Color, ColorToken};
use super::tokens::{Elevation, Insets, Length, MetricToken, Shadow};
use super::Theme;

/// How a [`Banner`](crate::components::content::Banner) is put together.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum BannerAnatomy {
    /// The app's icon if it gave one, a bold title over the message, a
    /// border in the severity's colour and a titled dismiss button (macOS,
    /// GNOME, the house style).
    #[default]
    Standard,
    /// WinUI's `InfoBar` (R5-W9): the severity's glyph at the leading edge
    /// (the app's icon replaces it), a semibold title beside a regular
    /// message, the card's stroke as the border and a close glyph at the
    /// trailing edge named by the dismiss title. The glyphs keep the
    /// severities apart where colour cannot (high contrast).
    InfoBar,
}

/// The interaction state a themed control is drawn in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum ControlState {
    Rest,
    Hover,
    Pressed,
    Focused,
    Disabled,
    Selected,
}

/// How a themed control looks in one state. `None` fields inherit from the
/// rest state (see [`ComponentStyle::resolve`]). Colours and lengths may be
/// tokens; resolve them against the theme where the style is used
/// ([`Theme::resolve`](super::Theme::resolve), [`Length::resolve`],
/// [`Insets::resolve`]), so later edits to the theme carry through.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct StateStyle {
    pub background: Option<Color>,
    pub foreground: Option<Color>,
    pub border: Option<Color>,
    pub border_width: Option<Length>,
    pub radius: Option<Length>,
    pub padding: Option<Insets>,
    /// A shadow of the part's own. Most styles name an
    /// [`elevation`](StateStyle::elevation) instead, so the theme decides
    /// how raised surfaces are drawn; an explicit shadow wins over it.
    pub shadow: Option<Shadow>,
    /// How raised the part is: its shadow, and its fill where the style
    /// sets none, come from the theme's [`Elevations`](super::Elevations)
    /// for this level ([`StateStyle::resolved_shadow`],
    /// [`StateStyle::resolved_background`]).
    pub elevation: Option<Elevation>,
    /// The part's width, for fixed-size parts (a checkbox's box, a
    /// switch's track or thumb). Content-sized parts leave it unset.
    pub width: Option<Length>,
    /// The part's height (see [`StateStyle::width`]).
    pub height: Option<Length>,
}

impl StateStyle {
    /// Fields of `self`, falling back to `base` where `self` has none.
    pub fn or(self, base: StateStyle) -> StateStyle {
        StateStyle {
            background: self.background.or(base.background),
            foreground: self.foreground.or(base.foreground),
            border: self.border.or(base.border),
            border_width: self.border_width.or(base.border_width),
            radius: self.radius.or(base.radius),
            padding: self.padding.or(base.padding),
            shadow: self.shadow.or(base.shadow),
            elevation: self.elevation.or(base.elevation),
            width: self.width.or(base.width),
            height: self.height.or(base.height),
        }
    }

    pub fn background(mut self, color: impl Into<Color>) -> Self {
        self.background = Some(color.into());
        self
    }
    pub fn foreground(mut self, color: impl Into<Color>) -> Self {
        self.foreground = Some(color.into());
        self
    }
    /// Border colour and width: points or a [`MetricToken`](super::MetricToken).
    pub fn border(mut self, color: impl Into<Color>, width: impl Into<Length>) -> Self {
        self.border = Some(color.into());
        self.border_width = Some(width.into());
        self
    }
    /// Corner radius: points or a [`MetricToken`](super::MetricToken).
    pub fn radius(mut self, radius: impl Into<Length>) -> Self {
        self.radius = Some(radius.into());
        self
    }
    /// Padding: points, a [`MetricToken`](super::MetricToken), `(horizontal, vertical)` of
    /// either, or [`Edges`](crate::style::Edges).
    pub fn padding(mut self, padding: impl Into<Insets>) -> Self {
        self.padding = Some(padding.into());
        self
    }
    pub fn shadow(mut self, shadow: Shadow) -> Self {
        self.shadow = Some(shadow);
        self
    }
    /// The elevation level: the theme draws its shadow (and its fill, if
    /// the style has none).
    pub fn elevation(mut self, elevation: Elevation) -> Self {
        self.elevation = Some(elevation);
        self
    }
    /// A fixed height only (a track or rule whose length follows layout).
    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = Some(height.into());
        self
    }
    /// A fixed size: points or [`MetricToken`](super::MetricToken)s.
    pub fn size(mut self, width: impl Into<Length>, height: impl Into<Length>) -> Self {
        self.width = Some(width.into());
        self.height = Some(height.into());
        self
    }
}

/// A themed control's style in every state.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct ComponentStyle {
    pub rest: StateStyle,
    pub hover: StateStyle,
    pub pressed: StateStyle,
    pub focused: StateStyle,
    pub disabled: StateStyle,
    pub selected: StateStyle,
    /// Over `disabled`, when the control is also "on" (a disabled switch
    /// or checkbox that is on). Empty by default, so `disabled` applies
    /// alone; Fluent sets it so a disabled switch that is on keeps a
    /// filled track and a visible knob (wave 5 R5-W6).
    pub selected_disabled: StateStyle,
}

impl ComponentStyle {
    /// A style with only a rest state.
    pub fn new(rest: StateStyle) -> Self {
        Self {
            rest,
            ..Self::default()
        }
    }

    /// The effective style in `state`: that state's fields over the rest
    /// state's.
    pub fn resolve(&self, state: ControlState) -> StateStyle {
        let overlay = match state {
            ControlState::Hover => self.hover,
            ControlState::Pressed => self.pressed,
            ControlState::Focused => self.focused,
            ControlState::Disabled => self.disabled,
            ControlState::Selected => self.selected,
            _ => return self.rest,
        };
        overlay.or(self.rest)
    }
}

/// Button styles, one per visual variant.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct ButtonStyles {
    pub bordered: ComponentStyle,
    pub prominent: ComponentStyle,
    /// What a destructive prominent button draws over `prominent`: its fill
    /// and its text. Without a fill it is [`ColorToken::Danger`], as in a
    /// platform preset. A design kit sets both, because its `Danger` is
    /// solved as text, and a red that reads as text on a dark window is too
    /// pale for a fill. At high contrast a kit's fill moves until the text
    /// reaches 7:1 on it. [`Theme::with_color`] of `Danger` clears this, so
    /// the new colour is also the fill.
    pub destructive: StateStyle,
    pub plain: ComponentStyle,
    pub link: ComponentStyle,
}

/// Per-control style tables for the themed tier, and the container styles
/// composed pieces use.
///
/// Each control reads the parts it draws: `rest.background` is a surface's
/// fill, `rest.foreground` its text or glyph colour, `rest.border` and
/// `rest.border_width` its stroke, `rest.radius` its corners, `padding` the
/// space around its content, and `width` and `height` a fixed-size part.
/// The `selected` state is "on": a checked checkbox, an on switch, the
/// selected segment.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct Components {
    pub button: ButtonStyles,
    /// A checkbox's box; `foreground` is the check mark.
    pub checkbox: ComponentStyle,
    /// A switch's track; `foreground` is the thumb on an on switch.
    pub switch: ComponentStyle,
    /// A switch's thumb.
    pub switch_thumb: ComponentStyle,
    /// A radio button's circle; `foreground` is the dot.
    pub radio: ComponentStyle,
    /// A slider's track: `background` is the rail, `foreground` the filled
    /// part.
    pub slider: ComponentStyle,
    /// A slider's thumb.
    pub slider_thumb: ComponentStyle,
    /// A progress bar: `background` is the rail, `foreground` the bar.
    pub progress: ComponentStyle,
    /// The closed face of a select; `foreground` is its text and chevron.
    pub select: ComponentStyle,
    /// The chrome around a native text editor (text, secure and number
    /// inputs).
    pub text_field: ComponentStyle,
    /// What a text field in error takes over its rest, hover and pressed
    /// states (a [`Field`](crate::components::content::Field) with an error):
    /// Fluent's critical border; nothing in the standard table, whose
    /// fields show an error by the message under them.
    pub field_error: StateStyle,
    /// The chrome around a borderless (plain) text editor
    /// (`TextInput::borderless`): no fill or border, so the text sits on
    /// the content behind it. Focus shows as the idiom shows it on such a
    /// field: the caret only on macOS and Windows (the `focused` state's
    /// clear border keeps the focus ring off), the focus ring on GNOME,
    /// whose flat entries keep their focus outline ([`Components::adwaita`]).
    pub plain_text_field: ComponentStyle,
    /// A separator line: `background` is its colour, `height` its
    /// thickness.
    pub divider: ComponentStyle,
    /// A titled group of rows (a settings section, a grouped form).
    pub group: ComponentStyle,
    /// A list's container (the scrolling area its rows sit in).
    pub list: ComponentStyle,
    /// A row of a list or grouped form; `selected` is a selected row.
    pub list_row: ComponentStyle,
    /// A row of a sidebar's source list.
    pub sidebar_row: ComponentStyle,
    /// The selection indicator at a list or sidebar row's leading edge
    /// (Fluent's pill): `width` and `height` its size, `radius` its
    /// corners and `background` its colour in each state: `selected` on a
    /// selected row of a focused list, `pressed` on a selected row of an
    /// unfocused one (a sidebar keeps `selected`'s). A style without a
    /// `width` draws no indicator, as the standard table's.
    pub row_indicator: ComponentStyle,
    /// A toolbar drawn by the core (where the platform has none).
    pub toolbar: ComponentStyle,
    /// An item in a drawn toolbar.
    pub toolbar_item: ComponentStyle,
    /// A tab in a drawn tab bar; `selected` is the current tab.
    pub tab: ComponentStyle,
    /// The current tab's underline in a drawn tab bar (Windows'
    /// `SelectorBar`): `width` and `height` its size (no width: the
    /// tab's), `radius` its corners, `selected` its colour. A style without
    /// a `height` draws none, and the current tab is shown by `tab` alone.
    /// Where it draws one, the current tab's title is semibold.
    pub tab_indicator: ComponentStyle,
    /// The track of a segmented control.
    pub segmented: ComponentStyle,
    /// One segment of a segmented control; `selected` is the chosen one.
    pub segment: ComponentStyle,
    /// The chrome of a search field (around its native editor).
    pub search_field: ComponentStyle,
    /// An in-content banner (information, warning).
    pub banner: ComponentStyle,
    /// How a banner is put together (see [`BannerAnatomy`]).
    pub banner_anatomy: BannerAnatomy,
    /// A transient toast.
    pub toast: ComponentStyle,
    /// The style of a toast's action button: plain (a tinted title) in
    /// the standard set, bordered on Fluent, where a plain button has no
    /// tint and reads as text (R5-W17).
    pub toast_action: crate::protocol::ButtonStyle,
    /// A small count or status badge.
    pub badge: ComponentStyle,
    /// An in-window dialog's panel.
    pub dialog: ComponentStyle,
    /// The band an in-window dialog's buttons sit in, at the panel's foot
    /// under a separator, where its rest style has a background (Fluent's
    /// ContentDialog, like the drawn alert). Without one the buttons sit
    /// on the panel. Empty in the standard set.
    pub dialog_footer: ComponentStyle,
    /// The dimming layer behind an in-window dialog or sheet.
    pub scrim: ComponentStyle,
    /// A sidebar's pane drawn by the core (where the platform has no
    /// native source list or split view).
    pub sidebar: ComponentStyle,
    /// An inspector's pane drawn by the core.
    pub inspector: ComponentStyle,
    /// A status bar drawn by the core, along a window's bottom edge.
    pub status_bar: ComponentStyle,
    /// A table's column header row (wave 6, W6-C): `rest` the header,
    /// `hover` and `pressed` a clickable header, `selected` the sorted
    /// column's (`theme/table.rs`).
    pub table_header: ComponentStyle,
    /// A cell grid's colours (wave 6, W6-D): default text, cursor,
    /// selection and the 16 ANSI colours, from `theme/terminal.rs`;
    /// resolved by [`Theme::terminal_colors`](super::Theme::terminal_colors).
    pub terminal: TerminalStyle,
    /// A day of the drawn calendar (wave 6, W6-K1): `selected` the chosen
    /// day (and the part of a date field being edited), `focused` the
    /// keyboard's, `disabled` a day that cannot be chosen.
    pub calendar_day: ComponentStyle,
    /// A colour swatch of the drawn colour well and panel (wave 6, W6-K2):
    /// its border and corners; `selected` and `focused` are drawn around
    /// the chosen one and the keyboard's. From `theme/swatch.rs`.
    pub swatch: ComponentStyle,
    /// A menu Aluminium draws (wave 6, W6-M1; see
    /// [`MenuPresentation::Drawn`](crate::protocol::MenuPresentation::Drawn)):
    /// its fill, border, corners and shadow. Its padding is also how far a
    /// highlighted item's fill stays from the menu's sides and from the
    /// next item's.
    pub menu: ComponentStyle,
    /// An item of a drawn menu: `hover` under the pointer, chosen with the
    /// keyboard or with its submenu open. `height` is the item's share of
    /// the menu; `radius` and `padding` are the highlight's. A destructive
    /// item's text is [`ColorToken::Danger`], a shortcut's
    /// [`ColorToken::SecondaryLabel`], unless the state sets a text colour
    /// of its own.
    pub menu_item: ComponentStyle,
}

/// A cell grid's colours ([`Components::terminal`]): they reach the
/// backend as the grid's reserved paints and its palette (`WAVE6.md`
/// §6.6). The standard style sets every reserved colour to a token and
/// leaves the palette `None`. A reserved colour left `None` takes the
/// standard style's token; an ANSI colour left `None` is solved from its
/// hue against the grid's background, and one set is used as given (see
/// [`Theme::terminal_colors`](super::Theme::terminal_colors)).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct TerminalStyle {
    pub background: Option<Color>,
    pub foreground: Option<Color>,
    pub cursor: Option<Color>,
    pub cursor_text: Option<Color>,
    pub selection: Option<Color>,
    pub selected_text: Option<Color>,
    pub unfocused_selection: Option<Color>,
    pub unfocused_selected_text: Option<Color>,
    /// The 16 ANSI colours, by index.
    pub palette: [Option<Color>; 16],
}

impl Components {
    /// `make()`'s table on the heap, for [`Theme::components`](super::Theme::components).
    /// Out of line, so the table is built in a frame that is gone before
    /// the theme being assembled goes on (wave 6 S1).
    #[inline(never)]
    pub(crate) fn boxed(make: fn() -> Components) -> Box<Components> {
        Box::new(make())
    }

    /// The standard component table, written against colour and metric
    /// tokens only, so every theme and design kit restyles it through its
    /// tokens. Used by every built-in theme.
    pub fn standard() -> Components {
        // Each style is built in a function of its own: one struct literal
        // of every style needs about 180 KB of stack in a debug build.
        use standard as s;
        Components {
            button: s::button(),
            checkbox: s::checkbox(),
            switch: s::switch(),
            switch_thumb: s::switch_thumb(),
            radio: s::radio(),
            slider: s::slider(),
            slider_thumb: s::slider_thumb(),
            progress: s::progress(),
            select: s::select(),
            text_field: s::text_field(),
            field_error: StateStyle::default(),
            plain_text_field: s::plain_text_field(),
            divider: s::divider(),
            group: s::group(),
            list: s::list(),
            list_row: s::list_row(),
            sidebar_row: s::sidebar_row(),
            row_indicator: ComponentStyle::default(),
            toolbar: s::toolbar(),
            toolbar_item: s::toolbar_item(),
            tab: s::tab(),
            tab_indicator: ComponentStyle::default(),
            segmented: s::segmented(),
            segment: s::segment(),
            search_field: s::search_field(),
            banner: s::banner(),
            banner_anatomy: BannerAnatomy::Standard,
            toast_action: crate::protocol::ButtonStyle::Plain,
            toast: s::toast(),
            badge: s::badge(),
            dialog: s::dialog(),
            dialog_footer: ComponentStyle::default(),
            scrim: s::scrim(),
            sidebar: s::sidebar(),
            inspector: s::inspector(),
            status_bar: s::status_bar(),
            // Wave 6's styles, declared plain (W6-A1); each widget's
            // phase fills its own.
            table_header: super::table::table_header(),
            terminal: super::terminal::terminal(),
            calendar_day: super::date::calendar_day(),
            swatch: super::swatch::swatch(),
            menu: super::menu::menu(),
            menu_item: super::menu::menu_item(),
        }
    }

    /// [`Components::standard`] as Windows 11 draws it. A group (a
    /// settings card) has the control corner radius, 4pt, as WinUI's
    /// `SettingsCard` does, not the overlay radius: the standard group
    /// reads `MetricToken::RadiusGroup`, which `Theme::fluent` sets to 4
    /// (WS-9 Phase D), so nothing here overrides it.
    ///
    /// Windows 11's selection (R5-W5): a selected row keeps the same subtle
    /// fill whether or not its list has the focus (`ListViewItem` and
    /// `NavigationViewItem` do), and carries the 3 x 16 accent pill at its
    /// leading edge; an unfocused list's pill turns grey.
    ///
    /// A text or search field has no vertical padding: WinUI's text box is
    /// 32 points with its text centred, and the Win32 editor inside the
    /// chrome is that tall and centres its own line, so padding would make
    /// the field 40 (wave 5 R5-W3, phase 5d-1). A disabled switch that is
    /// on still reads as on (R5-W6).
    pub fn fluent() -> Components {
        let mut c = Components::standard();
        fluent::selection(&mut c);
        // R5-W8: a field in error has SystemFillColorCritical's border
        // (the text colour under high contrast).
        c.field_error = StateStyle::default().border(ColorToken::Danger, Length::Points(1.0));
        c.banner_anatomy = BannerAnatomy::InfoBar;
        fluent::selector_bar(&mut c);
        fluent::dialog(&mut c);
        fluent::switch(&mut c);
        fluent::prominent(&mut c);
        // A radio button's dot is text on the accent, as the switch's
        // knob, not a fixed white: white measured 2.40:1 on the dark
        // appearance's light accent shade (review r1 #4).
        c.radio.rest.foreground = Some(ColorToken::OnAccent.into());
        c.toast_action = crate::protocol::ButtonStyle::Bordered;
        super::menu::fluent(&mut c);
        super::terminal::fluent(&mut c);
        for field in [&mut c.text_field, &mut c.search_field] {
            if let Some(padding) = field.rest.padding.as_mut() {
                padding.top = Length::Points(0.0);
                padding.bottom = Length::Points(0.0);
            }
        }
        c
    }

    /// [`Components::standard`] as GNOME draws it: a plain text field
    /// shows the focus ring when focused, as libadwaita's `.flat` entry
    /// keeps its focus outline.
    pub fn adwaita() -> Components {
        let mut components = Components::standard();
        components.plain_text_field.focused = StateStyle::default();
        components
    }

    /// The style of `variant` among the button styles.
    pub fn button_style(&self, variant: crate::protocol::ButtonStyle) -> &ComponentStyle {
        use crate::protocol::ButtonStyle as B;
        match variant {
            B::Prominent => &self.button.prominent,
            B::Plain => &self.button.plain,
            B::Link => &self.button.link,
            _ => &self.button.bordered,
        }
    }
}

/// A checkbox's box, a radio button's circle and a switch's thumb, as a
/// fraction of [`MetricToken::ControlHeightSmall`]: 16 of AppKit's 19pt
/// small control height.
pub const INDICATOR: f32 = 16.0 / 19.0;

/// A switch's track width as a multiple of its height (AppKit and WinUI
/// both draw about 2:1; 40 × 20 in WinUI 3).
pub const SWITCH_ASPECT: f32 = 2.0;

impl StateStyle {
    /// The part's shadow under `theme`: its own, else its elevation's.
    pub fn resolved_shadow(&self, theme: &Theme) -> Option<Shadow> {
        self.shadow
            .or_else(|| theme.elevation.get(self.elevation?).shadow)
    }

    /// The part's fill under `theme`: its own, else its elevation's (a
    /// tinted design kit fills raised surfaces instead of shadowing them).
    pub fn resolved_background(&self, theme: &Theme) -> Option<Color> {
        self.background
            .or_else(|| theme.elevation.get(self.elevation?).background)
    }

    /// The part's size in points under `theme`, for the axes it fixes.
    pub fn resolved_size(&self, theme: &Theme) -> (Option<f32>, Option<f32>) {
        (
            self.width.map(|w| w.resolve(theme)),
            self.height.map(|h| h.resolve(theme)),
        )
    }
}

/// The list and sidebar rows as the table has them before a theme restyles
/// them (`theme::row_inset` tells a theme's own padding from theirs).
pub(super) fn stock_rows() -> (ComponentStyle, ComponentStyle) {
    (standard::list_row(), standard::sidebar_row())
}

/// The parts of [`Components::standard`], one function per style.
mod standard {
    use super::*;
    use ColorToken as T;
    use MetricToken as M;

    const RADIUS: MetricToken = M::RadiusMedium;
    // Strokes (DESIGN_SYSTEM.md §4.1): a hairline in the separator colour
    // around containers, the regular stroke in the border colour around
    // controls, and the strong border where a part must stand out at 3:1
    // (WCAG 1.4.11): an unchecked checkbox or radio ring.
    const HAIRLINE: MetricToken = M::StrokeHairline;
    const BORDER: MetricToken = M::StrokeRegular;
    const PADDING: (MetricToken, MetricToken) = (M::SpacingMd, M::SpacingXs);
    const RAISED: Elevation = Elevation::Raised;

    /// The indicator of a checkbox or radio button, and a switch's thumb,
    /// are as tall as small-control text: the small control height less a
    /// quarter of its chrome. Expressed as a factor of `ControlHeightSmall`
    /// so it follows the theme (16 of 19 under `Theme::system`, as AppKit
    /// draws them).
    fn indicator() -> Length {
        M::ControlHeightSmall.times(INDICATOR)
    }

    fn disabled() -> StateStyle {
        StateStyle::default()
            .background(T::FillDisabled)
            .foreground(T::TertiaryLabel)
    }

    #[inline(never)]
    fn field() -> ComponentStyle {
        ComponentStyle {
            rest: StateStyle::default()
                .background(T::ControlBackground)
                .foreground(T::Label)
                .border(T::Border, BORDER)
                .radius(RADIUS)
                .padding((M::SpacingSm, M::SpacingXs)),
            hover: StateStyle::default().border(T::SecondaryLabel, BORDER),
            focused: StateStyle::default().border(T::Accent, BORDER),
            disabled: disabled(),
            ..ComponentStyle::default()
        }
    }

    #[inline(never)]
    fn toggle() -> ComponentStyle {
        let indicator = indicator();
        ComponentStyle {
            rest: StateStyle::default()
                .background(T::ControlBackground)
                .foreground(T::OnAccent)
                .border(T::StrongBorder, BORDER)
                .radius(M::RadiusSmall)
                .size(indicator, indicator),
            hover: StateStyle::default().background(T::FillHover),
            pressed: StateStyle::default().background(T::FillPressed),
            selected: StateStyle::default()
                .background(T::Accent)
                .border(T::Accent, BORDER),
            disabled: disabled(),
            ..ComponentStyle::default()
        }
    }

    #[inline(never)]
    fn row() -> ComponentStyle {
        ComponentStyle {
            rest: StateStyle::default()
                .foreground(T::Label)
                .radius(M::RadiusSmall)
                .padding(Insets::ROW),
            hover: StateStyle::default().background(T::FillHover),
            pressed: StateStyle::default().background(T::FillPressed),
            selected: StateStyle::default()
                .background(T::SelectedBackground)
                .foreground(T::SelectedLabel),
            disabled: StateStyle::default().foreground(T::TertiaryLabel),
            ..ComponentStyle::default()
        }
    }

    #[inline(never)]
    pub(super) fn button() -> ButtonStyles {
        ButtonStyles {
            bordered: ComponentStyle {
                rest: StateStyle::default()
                    .background(T::ControlBackground)
                    .foreground(T::Label)
                    .border(T::Border, BORDER)
                    .radius(RADIUS)
                    .padding(PADDING)
                    .elevation(RAISED),
                hover: StateStyle::default().background(T::FillHover),
                pressed: StateStyle::default().background(T::FillPressed),
                disabled: disabled(),
                ..ComponentStyle::default()
            },
            prominent: ComponentStyle {
                rest: StateStyle::default()
                    .background(T::Accent)
                    .foreground(T::OnAccent)
                    .radius(RADIUS)
                    .padding(PADDING),
                disabled: disabled(),
                ..ComponentStyle::default()
            },
            destructive: StateStyle::default(),
            plain: ComponentStyle {
                rest: StateStyle::default()
                    .foreground(T::Label)
                    .radius(RADIUS)
                    .padding(PADDING),
                hover: StateStyle::default().background(T::FillHover),
                pressed: StateStyle::default().background(T::FillPressed),
                disabled: StateStyle::default().foreground(T::TertiaryLabel),
                ..ComponentStyle::default()
            },
            link: ComponentStyle {
                rest: StateStyle::default().foreground(T::Link),
                pressed: StateStyle::default().foreground(T::SecondaryLabel),
                disabled: StateStyle::default().foreground(T::TertiaryLabel),
                ..ComponentStyle::default()
            },
        }
    }

    #[inline(never)]
    pub(super) fn checkbox() -> ComponentStyle {
        toggle()
    }

    #[inline(never)]
    pub(super) fn switch() -> ComponentStyle {
        ComponentStyle {
            rest: toggle()
                .rest
                .background(T::FillPressed)
                .radius(M::ControlHeightSmall.times(0.5))
                .size(
                    M::ControlHeightSmall.times(SWITCH_ASPECT),
                    M::ControlHeightSmall,
                ),
            ..toggle()
        }
    }

    /// A switch's thumb and a radio button's dot on the accent fill: white
    /// in both appearances, as AppKit and WinUI draw them, whatever the
    /// accent. The text-on-accent colour is picked for contrast with text
    /// and turns near-black on a light accent (a kit's orange), which a
    /// knob must not.
    const KNOB: crate::protocol::Rgba = crate::protocol::Rgba::rgb(255, 255, 255);

    #[inline(never)]
    pub(super) fn switch_thumb() -> ComponentStyle {
        ComponentStyle {
            rest: StateStyle::default()
                .background(T::ControlBackground)
                .border(T::Border, BORDER)
                .radius(M::ControlHeightSmall.times(INDICATOR / 2.0))
                .size(indicator(), indicator())
                .elevation(RAISED),
            // On: a white knob with its own stroke, so it stands out on a
            // light accent too.
            selected: StateStyle::default()
                .background(KNOB)
                .border(T::Border, BORDER),
            disabled: StateStyle::default().background(T::FillDisabled),
            ..ComponentStyle::default()
        }
    }

    #[inline(never)]
    pub(super) fn radio() -> ComponentStyle {
        ComponentStyle {
            rest: toggle()
                .rest
                .foreground(KNOB)
                .radius(M::ControlHeightSmall.times(INDICATOR / 2.0)),
            ..toggle()
        }
    }

    #[inline(never)]
    pub(super) fn slider() -> ComponentStyle {
        ComponentStyle {
            rest: StateStyle::default()
                .background(T::FillPressed)
                .foreground(T::Accent)
                .radius(M::RadiusSmall)
                .height(M::SpacingXs),
            disabled: StateStyle::default().foreground(T::TertiaryLabel),
            ..ComponentStyle::default()
        }
    }

    #[inline(never)]
    pub(super) fn slider_thumb() -> ComponentStyle {
        ComponentStyle {
            rest: StateStyle::default()
                .background(T::ControlBackground)
                .border(T::Border, BORDER)
                .radius(M::ControlHeightSmall.times(INDICATOR / 2.0))
                .size(indicator(), indicator())
                .elevation(RAISED),
            hover: StateStyle::default().border(T::SecondaryLabel, BORDER),
            pressed: StateStyle::default().background(T::FillPressed),
            // The focus is the theme's ring round it, where the backend does
            // not ring the slider itself.
            disabled: StateStyle::default().background(T::FillDisabled),
            ..ComponentStyle::default()
        }
    }

    #[inline(never)]
    pub(super) fn progress() -> ComponentStyle {
        ComponentStyle {
            rest: StateStyle::default()
                .background(T::FillPressed)
                .foreground(T::Accent)
                .radius(M::RadiusSmall)
                .height(M::SpacingXs),
            ..ComponentStyle::default()
        }
    }

    #[inline(never)]
    pub(super) fn select() -> ComponentStyle {
        ComponentStyle {
            rest: StateStyle {
                padding: Some(PADDING.into()),
                ..field().rest
            },
            hover: StateStyle::default().background(T::FillHover),
            pressed: StateStyle::default().background(T::FillPressed),
            ..field()
        }
    }

    #[inline(never)]
    pub(super) fn text_field() -> ComponentStyle {
        field()
    }

    #[inline(never)]
    pub(super) fn plain_text_field() -> ComponentStyle {
        let clear = Color::Rgba(crate::protocol::Rgba::new(0, 0, 0, 0));
        ComponentStyle {
            // No horizontal inset: the text lines up with the content
            // around it, as a note's title lines up with its body.
            rest: StateStyle::default()
                .foreground(T::Label)
                .radius(RADIUS)
                .padding((0.0, M::SpacingXs)),
            // A focused border of its own (clear) keeps the focus ring
            // off: the caret shows focus.
            focused: StateStyle::default().border(clear, 0.0),
            disabled: StateStyle::default().foreground(T::TertiaryLabel),
            ..ComponentStyle::default()
        }
    }

    #[inline(never)]
    pub(super) fn divider() -> ComponentStyle {
        ComponentStyle::new(
            StateStyle::default()
                .background(T::Separator)
                .height(HAIRLINE),
        )
    }

    #[inline(never)]
    pub(super) fn group() -> ComponentStyle {
        ComponentStyle::new(
            StateStyle::default()
                .background(T::GroupBackground)
                .border(T::GroupBorder, HAIRLINE)
                .radius(M::RadiusGroup),
        )
    }

    #[inline(never)]
    pub(super) fn list() -> ComponentStyle {
        ComponentStyle::new(
            StateStyle::default()
                .background(T::ControlBackground)
                .border(T::GroupBorder, HAIRLINE)
                .radius(M::RadiusGroup),
        )
    }

    #[inline(never)]
    pub(super) fn list_row() -> ComponentStyle {
        row()
    }

    #[inline(never)]
    pub(super) fn sidebar_row() -> ComponentStyle {
        ComponentStyle {
            rest: row().rest.padding((M::SpacingSm, M::SpacingXs)),
            selected: StateStyle::default().background(T::FillPressed),
            ..row()
        }
    }

    #[inline(never)]
    pub(super) fn toolbar() -> ComponentStyle {
        ComponentStyle::new(
            StateStyle::default()
                .background(T::WindowBackground)
                .border(T::Separator, HAIRLINE)
                .padding((M::SpacingSm, M::SpacingXs)),
        )
    }

    #[inline(never)]
    pub(super) fn toolbar_item() -> ComponentStyle {
        ComponentStyle {
            rest: StateStyle::default()
                .foreground(T::Label)
                .radius(M::RadiusSmall)
                .padding((M::SpacingSm, M::SpacingXs)),
            hover: StateStyle::default().background(T::FillHover),
            pressed: StateStyle::default().background(T::FillPressed),
            selected: StateStyle::default().background(T::FillPressed),
            disabled: StateStyle::default().foreground(T::TertiaryLabel),
            ..ComponentStyle::default()
        }
    }

    #[inline(never)]
    pub(super) fn tab() -> ComponentStyle {
        ComponentStyle {
            rest: StateStyle::default()
                .foreground(T::SecondaryLabel)
                .radius(M::RadiusSmall)
                .padding((M::SpacingMd, M::SpacingXs)),
            hover: StateStyle::default().background(T::FillHover),
            selected: StateStyle::default()
                .foreground(T::Label)
                .background(T::ControlBackground),
            disabled: StateStyle::default().foreground(T::TertiaryLabel),
            ..ComponentStyle::default()
        }
    }

    #[inline(never)]
    pub(super) fn segmented() -> ComponentStyle {
        ComponentStyle::new(
            StateStyle::default()
                .background(T::FillHover)
                .radius(RADIUS)
                .padding(M::SpacingXxs),
        )
    }

    #[inline(never)]
    pub(super) fn segment() -> ComponentStyle {
        ComponentStyle {
            rest: StateStyle::default()
                .foreground(T::Label)
                // No radius: it follows the track's (`controls/segmented`).
                .padding((M::SpacingMd, M::SpacingXxs)),
            hover: StateStyle::default().background(T::FillHover),
            pressed: StateStyle::default().background(T::FillPressed),
            selected: StateStyle::default()
                .background(T::ControlBackground)
                .elevation(RAISED),
            disabled: StateStyle::default().foreground(T::TertiaryLabel),
            ..ComponentStyle::default()
        }
    }

    #[inline(never)]
    pub(super) fn search_field() -> ComponentStyle {
        ComponentStyle {
            rest: StateStyle {
                radius: Some(M::ControlHeightRegular.times(0.5)),
                background: Some(T::FillHover.into()),
                ..field().rest
            },
            ..field()
        }
    }

    #[inline(never)]
    pub(super) fn banner() -> ComponentStyle {
        ComponentStyle::new(
            StateStyle::default()
                .background(T::InfoBackground)
                .foreground(T::Label)
                .border(T::Separator, HAIRLINE)
                .radius(RADIUS)
                .padding((M::SpacingMd, M::SpacingSm)),
        )
    }

    // Floating surfaces take their fill from their elevation, so a
    // tinted kit lightens them instead of shadowing them.
    #[inline(never)]
    pub(super) fn toast() -> ComponentStyle {
        ComponentStyle::new(
            StateStyle::default()
                .foreground(T::Label)
                .border(T::Separator, HAIRLINE)
                .radius(M::RadiusLarge)
                .padding((M::SpacingLg, M::SpacingSm))
                .elevation(Elevation::Overlay),
        )
    }

    #[inline(never)]
    pub(super) fn badge() -> ComponentStyle {
        ComponentStyle::new(
            StateStyle::default()
                .background(T::Accent)
                .foreground(T::OnAccent)
                .radius(M::ControlHeightSmall.times(0.5))
                .padding((M::SpacingXs, Length::Points(0.0))),
        )
    }

    #[inline(never)]
    pub(super) fn dialog() -> ComponentStyle {
        ComponentStyle::new(
            StateStyle::default()
                .foreground(T::Label)
                .border(T::Separator, HAIRLINE)
                .radius(M::RadiusXl)
                .padding(M::SpacingXl)
                .elevation(Elevation::Dialog),
        )
    }

    #[inline(never)]
    pub(super) fn scrim() -> ComponentStyle {
        ComponentStyle::new(StateStyle::default().background(T::Scrim))
    }

    // Panes and bars sit on the window: a fill and a hairline on
    // the edge they share with the content (the presenter picks
    // the edge; the style gives the colour and width).
    #[inline(never)]
    pub(super) fn sidebar() -> ComponentStyle {
        ComponentStyle::new(
            StateStyle::default()
                .background(T::SidebarBackground)
                .foreground(T::Label)
                .border(T::Separator, HAIRLINE)
                .padding((M::SpacingSm, M::SpacingSm)),
        )
    }

    #[inline(never)]
    pub(super) fn inspector() -> ComponentStyle {
        ComponentStyle::new(
            StateStyle::default()
                .background(T::WindowBackground)
                .foreground(T::Label)
                .border(T::Separator, HAIRLINE)
                .padding((M::SpacingMd, M::SpacingMd)),
        )
    }

    #[inline(never)]
    pub(super) fn status_bar() -> ComponentStyle {
        ComponentStyle::new(
            StateStyle::default()
                .background(T::WindowBackground)
                .foreground(T::SecondaryLabel)
                .border(T::Separator, HAIRLINE)
                .padding((M::SpacingMd, M::SpacingXxs)),
        )
    }
}

/// The Fluent preset's departures from the standard table, by component.
mod fluent {
    use super::{Color, ComponentStyle, Components, StateStyle};
    use crate::protocol::Rgba;
    use crate::theme::{ColorToken as T, Length, MetricToken as M};

    /// WinUI's selection indicator: 3 x 16, fully rounded.
    const PILL: (f32, f32) = (3.0, 16.0);

    /// R5-W14: tabs are WinUI's `SelectorBar`: no tile behind the current
    /// tab, which has a 3 x 16 accent underline (and a semibold title).
    #[inline(never)]
    pub(super) fn selector_bar(c: &mut Components) {
        c.tab.selected = StateStyle::default().foreground(T::Label);
        c.tab_indicator = ComponentStyle {
            rest: StateStyle::default()
                .size(Length::Points(PILL.1), Length::Points(PILL.0))
                .radius(Length::Points(PILL.0 / 2.0)),
            selected: StateStyle::default().background(T::Accent),
            ..ComponentStyle::default()
        };
    }

    /// R5-W17: a dialog as ContentDialog (and the drawn alert): the
    /// overlay corner radius (8, not 12), and its buttons in a band of the
    /// window's colour at its foot.
    #[inline(never)]
    pub(super) fn dialog(c: &mut Components) {
        c.dialog.rest = c.dialog.rest.radius(M::RadiusLarge);
        c.dialog_footer = ComponentStyle::new(
            StateStyle::default()
                .background(T::WindowBackground)
                .border(T::Separator, M::StrokeHairline),
        );
    }

    /// WinUI's ToggleSwitch: a 40 by 20 track and a 12-point knob, so 4
    /// points of track show around it; the knob flat, in
    /// TextFillColorSecondary off and TextOnAccentFillColorPrimary on.
    /// Sized from the small control height (24 in Fluent, which small
    /// buttons and the check box and radio indicators also read), so a
    /// kit's control height scales them together. Text on the accent
    /// rather than a fixed white keeps the knob readable on the dark
    /// appearance's light accent shade, on a kit's accent and in high
    /// contrast (HighlightText). WinUI's hovered knob (14 points) is not
    /// drawn: a part's size is its rest state's.
    ///
    /// Its disabled states (wave 5 R5-W6). Off: the track's outline and
    /// the knob in the disabled-text colour (a 1.05:1 fill would hide the
    /// knob). On: the track filled with it, no
    /// outline, and the knob in the window's colour, so it still reads as
    /// on. Tokens, not literals, so a contrast theme draws them in its
    /// GrayText and Window colours.
    #[inline(never)]
    pub(super) fn switch(c: &mut Components) {
        let track = M::ControlHeightSmall.times(TRACK);
        c.switch.rest = c
            .switch
            .rest
            .radius(M::ControlHeightSmall.times(TRACK / 2.0))
            .size(
                M::ControlHeightSmall.times(TRACK * super::SWITCH_ASPECT),
                track,
            );
        let knob = M::ControlHeightSmall.times(KNOB);
        c.switch_thumb = ComponentStyle {
            rest: StateStyle::default()
                .background(T::SecondaryLabel)
                .radius(M::ControlHeightSmall.times(KNOB / 2.0))
                .size(knob, knob),
            selected: StateStyle::default().background(T::OnAccent),
            disabled: StateStyle::default().background(T::TertiaryLabel),
            ..ComponentStyle::default()
        };
        let clear = Color::Rgba(Rgba::new(0, 0, 0, 0));
        let track = &mut c.switch;
        track.disabled = track
            .disabled
            .background(clear)
            .border(T::TertiaryLabel, M::StrokeRegular);
        track.selected_disabled = StateStyle::default()
            .background(T::TertiaryLabel)
            .border(clear, M::StrokeRegular);
        let knob = &mut c.switch_thumb;
        knob.disabled = knob
            .disabled
            .background(T::TertiaryLabel)
            .border(clear, M::StrokeRegular);
        knob.selected_disabled = StateStyle::default().background(T::WindowBackground);
    }

    /// R5-W20: a disabled Prominent button is WinUI's disabled accent
    /// button, a slab of `AccentFillColorDisabled` (22% black in light,
    /// 16% white in dark) under `TextOnAccentFillColorDisabled` (white in
    /// light; 53% white in dark, given opaque as it composites over that
    /// slab on a dark card, since GDI text has no alpha). The standard
    /// table's disabled fill (`ControlFillColorDisabled`, #FAFAFA on a
    /// #FBFBFB card) left it no shape in light. Literals, as WinUI's
    /// disabled accent fills are not any of the palette's tokens.
    #[inline(never)]
    pub(super) fn prominent(c: &mut Components) {
        let fill = Color::adaptive(Rgba::new(0, 0, 0, 55), Rgba::new(255, 255, 255, 40));
        let text = Color::adaptive(Rgba::rgb(255, 255, 255), Rgba::rgb(171, 171, 171));
        c.button.prominent.disabled = StateStyle::default().background(fill).foreground(text);
    }

    /// WinUI's track height (20) and knob (12) as shares of Fluent's small
    /// control height (24).
    const TRACK: f32 = 20.0 / 24.0;
    const KNOB: f32 = 12.0 / 24.0;

    #[inline(never)]
    pub(super) fn selection(c: &mut Components) {
        // An unfocused list keeps its selection on the selection fill,
        // with the text on it (the label colour, except under more
        // contrast, where the fill is the system's selection colour).
        for row in [&mut c.list_row, &mut c.sidebar_row] {
            row.pressed = StateStyle::default()
                .background(T::SelectedBackground)
                .foreground(T::SelectedLabel);
        }
        c.row_indicator = ComponentStyle {
            rest: StateStyle::default()
                .size(Length::Points(PILL.0), Length::Points(PILL.1))
                .radius(Length::Points(PILL.0 / 2.0)),
            selected: StateStyle::default().background(T::Accent),
            pressed: StateStyle::default().background(T::StrongBorder),
            ..ComponentStyle::default()
        };
    }
}
