//! Kit Playground: every `DesignKit` parameter, live, with the platform's
//! own controls beside the kit's (`WAVE4B.md` §3.5).
//!
//! What to try:
//!
//! * **Pick a preset** (Aluminium, Graphite, Sorbet, Paper, Fluent): the
//!   form on the leading side loads every parameter of that kit. Move any
//!   control and the kit becomes *Custom*; **Reset** brings back the preset
//!   it started from.
//! * **Preview**: the leading column is the platform default, what an app
//!   gets that asks for nothing: `Theme::system()` with the tier each
//!   platform chooses per control (native on macOS and GNOME, drawn in
//!   Fluent for most on Windows). **View ▸ Native Controls Only** makes it
//!   `ControlStyle::Native` instead, and its heading says so. The trailing
//!   column is the same form
//!   under a `ThemeScope` with the kit, drawn by the themed tier. Moving a
//!   parameter patches widgets in place (`SetProp`, and `SetFrame` where a
//!   metric changes): nothing in the preview is created or destroyed.
//! * **Tokens**, **Type** and **Contrast** show the built theme: every
//!   colour token, the metrics, the type ramp, and every contrast pair in
//!   light, dark and high contrast with the failing cells marked.
//! * The **status bar** is `DesignKit::validate()`, live.
//! * **Copy TOML** writes the kit to the clipboard (or shows it in a
//!   dialog where the backend cannot write the clipboard); the TOML loads
//!   back with `DesignKit::from_toml`.
//!
//! The window itself runs under `Theme::system()` (decision D4): the
//! parameter form is the platform's own.
//!
//! Run natively:            cargo run -p theme-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p theme-rs

use aluminium::components::layout::{Grid, GridColumn, GridItem};
use aluminium::components::shell::{
    AlertAction, Command, CommandGroup, Commands, Dialog, NavigationSplit, StatusBar, Tab, Tabs,
    Toast, Toolbar, ToolbarItem,
};
use aluminium::controls::{SearchField, Segmented};
use aluminium::prelude::*;
use aluminium::theme::kit::{reference_system_color, CONTRAST_PAIRS};
use aluminium::theme::{
    Accent, Contrast, Density, DesignKit, Easing, ElevationStyle, FocusRingStyle, FontWeight,
    MetricToken, Platform, RadiusStyle, WidthRange,
};
use aluminium::{Appearance, ColorValue, FontFamily};

// ---------------------------------------------------------------------------
// Presets

/// The toolbar's presets, in order. The last is the kit the user made.
pub const PRESETS: [&str; 6] = [
    "Aluminium",
    "Graphite",
    "Sorbet",
    "Paper",
    "Fluent",
    "Custom",
];

/// The index of "Custom" in [`PRESETS`].
pub const CUSTOM: usize = PRESETS.len() - 1;

/// The built-in kit at `index` in [`PRESETS`] (Aluminium for Custom).
pub fn preset_kit(index: usize) -> DesignKit {
    match index {
        1 => DesignKit::graphite(),
        2 => DesignKit::sorbet(),
        3 => DesignKit::paper(),
        4 => DesignKit::fluent(),
        _ => DesignKit::aluminium(),
    }
}

const APPEARANCE_LABEL: &str = "Appearance";
const APPEARANCES: [&str; 3] = ["Auto", "Light", "Dark"];

// ---------------------------------------------------------------------------
// The app

fn main() -> Result<(), aluminium::AluError> {
    app().run()
}

/// The playground's state, shared by the window, the toolbar and the
/// commands.
#[derive(Clone, Copy)]
pub struct State {
    /// The kit being edited.
    pub kit: Signal<DesignKit>,
    /// The preset the form shows: an index into [`PRESETS`].
    pub preset: Signal<usize>,
    /// The built-in preset the current kit started from, for Reset.
    pub base: Signal<usize>,
    /// Auto, Light or Dark.
    pub appearance: Signal<usize>,
    /// Bumped by the Copy TOML command; the window reacts.
    pub copy_requests: Signal<u32>,
    /// The preview's open tab: its tab strip and the View menu set it.
    pub tab: Signal<PreviewTab>,
    /// Bumped whenever a built-in preset loads (a preset choice or Reset):
    /// the colour fields drop the text they could not parse.
    pub loads: Signal<u32>,
    /// The preview's leading column has native controls only, not the
    /// platform's choice.
    pub native_only: Signal<bool>,
}

impl State {
    fn new() -> Self {
        Self {
            kit: signal(preset_kit(0)),
            preset: signal(0),
            base: signal(0),
            appearance: signal(0),
            copy_requests: signal(0),
            tab: signal(PreviewTab::Preview),
            loads: signal(0),
            native_only: signal(false),
        }
    }

    /// Load the built-in preset `index` into every control; Custom keeps
    /// the current kit.
    pub fn choose_preset(self, index: usize) {
        if index >= CUSTOM {
            self.preset.set(CUSTOM);
            return;
        }
        batch(|| {
            self.kit.set(preset_kit(index));
            self.preset.set(index);
            self.base.set(index);
            self.loads.update(|n| *n += 1);
        });
    }

    /// Change one parameter: the kit becomes Custom. An edited built-in
    /// kit is no longer that kit, so a built-in name becomes "Custom"; a
    /// name the user gave it stays.
    pub fn edit(self, f: impl FnOnce(&mut DesignKit)) {
        batch(|| {
            self.kit.update(|kit| {
                f(kit);
                if PRESETS[..CUSTOM].contains(&kit.name.as_str()) {
                    kit.name = PRESETS[CUSTOM].to_string();
                }
            });
            self.preset.set(CUSTOM);
        });
    }

    /// Back to the preset the kit started from.
    pub fn reset(self) {
        self.choose_preset(self.base.get_untracked());
    }
}

/// The app `main` runs. Public so the tests (`tests/playground.rs`) can
/// build exactly this app headlessly.
pub fn app() -> App {
    let state = State::new();
    App::new()
        .name("Kit Playground")
        .commands(move || commands(state))
        .window(
            Window::new("Kit Playground", move || ui(state))
                .toolbar(toolbar)
                // Window sizes are the app's choice (`WAVE4B.md` §3.5).
                .size(1100.0, 720.0)
                // The narrowest window that keeps the form and both
                // preview columns readable (`WAVE4B.md` §3.5).
                .min_size(720.0, 520.0),
        )
}

/// Every command, declared once: the menu bar and the toolbar refer to
/// them by id.
fn commands(state: State) -> Commands {
    let kit_menu = CommandGroup::Custom("Kit".into());
    let mut commands = Commands::standard()
        .command(
            kit_menu.clone(),
            Command::new("kit.copy-toml", "Copy TOML")
                .icon(Icon::Copy)
                .help("Copy the kit as TOML, readable by DesignKit::from_toml")
                .on_invoke(move || state.copy_requests.update(|n| *n += 1)),
        )
        .command(
            kit_menu.clone(),
            Command::new("kit.reset", "Reset")
                .icon(Icon::Refresh)
                .help("Back to the preset this kit started from")
                .enabled_with(move || state.preset.get() == CUSTOM)
                .on_invoke(move || state.reset()),
        );
    for (index, name) in PRESETS.iter().enumerate().take(CUSTOM) {
        commands = commands.command(
            kit_menu.clone(),
            Command::new(format!("kit.preset.{}", name.to_lowercase()), *name)
                .checked_with(move || state.preset.get() == index)
                .on_invoke(move || state.choose_preset(index)),
        );
    }
    // The tabs are also View commands, ⌘1 to ⌘4 (Ctrl elsewhere): the
    // keyboard way to them, and the same way on every platform, where
    // the tab strip is a segmented control (macOS) or a tab bar.
    for (tab, key) in PREVIEW_TABS.into_iter().zip(['1', '2', '3', '4']) {
        commands = commands.command(
            CommandGroup::View,
            Command::new(format!("view.{}", tab.title().to_lowercase()), tab.title())
                .shortcut(Shortcut::primary(key))
                .checked_with(move || state.tab.get() == tab)
                .on_invoke(move || state.tab.set(tab)),
        );
    }
    commands = commands.command(
        CommandGroup::View,
        Command::new("view.native-only", "Native Controls Only")
            .help("Show the platform's own controls beside the kit, also where it would choose drawn ones")
            .checked_with(move || state.native_only.get())
            .on_invoke(move || state.native_only.update(|on| *on = !*on)),
    );
    for (index, name) in APPEARANCES.iter().enumerate() {
        commands = commands.command(
            CommandGroup::View,
            Command::new(
                format!("kit.appearance.{}", name.to_lowercase()),
                format!("{name} Appearance"),
            )
            .checked_with(move || state.appearance.get() == index)
            .on_invoke(move || state.appearance.set(index)),
        );
    }
    commands
}

/// The toolbar: export and reset.
// TODO(WS-10B2): the preset picker moves here as a `ToolbarItem::choice`
// in the `Principal` placement (a segmented control on macOS, a combo box
// in the Windows command bar, a dropdown in the GNOME header bar). Until
// then it heads the parameter pane, and the presets are also checkable
// commands in the Kit menu.
fn toolbar() -> aluminium::Toolbar {
    Toolbar::new()
        .item(ToolbarItem::flexible_space())
        .item(ToolbarItem::command("kit.copy-toml"))
        .item(ToolbarItem::command("kit.reset"))
        .into()
}

/// The window's content with `tab` open, for the minimum-size polish
/// test (`tests/playground.rs`), which mounts views, not apps.
pub fn window_view(tab: PreviewTab) -> View {
    let state = State::new();
    state.tab.set(tab);
    ui(state)
}

fn ui(state: State) -> View {
    // The window's appearance follows the appearance control.
    let set_appearance = use_appearance_setter();
    effect(move || {
        set_appearance(match state.appearance.get() {
            1 => WindowAppearance::Light,
            2 => WindowAppearance::Dark,
            _ => WindowAppearance::System,
        })
    });
    copy_toml_on_request(state);
    let pane = parameter_pane_width();

    Column::new()
        .grow()
        .child(
            NavigationSplit::new(move || parameters(state), move || preview(state))
                // A divider drag must leave room for the segmented rows too.
                // Beyond 420 pt the sliders gain little from a wider pane.
                .sidebar_width(WidthRange::new(pane, pane, 420.0))
                .autosave("kit-playground"),
        )
        .child(status_bar(state))
        .into()
}

/// Copy TOML: on the clipboard with a toast, or in a dialog with
/// selectable text where the backend cannot write the clipboard.
fn copy_toml_on_request(state: State) {
    let toasts = aluminium::components::shell::use_toasts();
    let first = std::cell::Cell::new(true);
    effect(move || {
        state.copy_requests.get();
        if first.replace(false) {
            return;
        }
        let toml = state
            .kit
            .with_untracked(|kit| kit.to_toml())
            .unwrap_or_else(|e| format!("# {e}"));
        if set_clipboard_text(toml.clone()) {
            toasts.show(Toast::new("Kit copied as TOML"));
        } else {
            Dialog::new("Kit TOML", move || {
                TextArea::new()
                    .text({
                        let toml = toml.clone();
                        move || toml.clone()
                    })
                    .a11y_label("Kit TOML")
                    .grow()
            })
            .action(AlertAction::default("Done"))
            .show();
        }
    });
}

// ---------------------------------------------------------------------------
// The parameter form

/// A slider parameter: its TOML key, label, range, how it reads and
/// writes the kit, and how its value is shown.
pub struct SliderParam {
    pub key: &'static str,
    pub label: &'static str,
    pub min: f64,
    pub max: f64,
    pub get: fn(&DesignKit) -> f64,
    pub set: fn(&mut DesignKit, f64),
    pub show: fn(f64) -> String,
}

/// How a one-of-N parameter is shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChoiceStyle {
    /// A segmented control: a few options short enough to fit the
    /// parameter pane at its narrowest.
    Segmented,
    /// A pop-up: longer lists, and options too wide to sit side by side in
    /// the pane (Density's "Comfortable" overflows a 320 pt pane).
    Select,
}

/// A one-of-N parameter.
pub struct ChoiceParam {
    pub key: &'static str,
    pub label: &'static str,
    pub items: &'static [&'static str],
    pub style: ChoiceStyle,
    pub get: fn(&DesignKit) -> usize,
    pub set: fn(&mut DesignKit, usize),
}

/// An on/off parameter.
pub struct SwitchParam {
    pub key: &'static str,
    pub label: &'static str,
    pub get: fn(&DesignKit) -> bool,
    pub set: fn(&mut DesignKit, bool),
}

/// A colour parameter typed as `#RRGGBB`. An empty field is `None` (the
/// kit's default) where the parameter is optional, and `system` is the
/// system accent where the parameter allows it.
pub struct ColorParam {
    pub key: &'static str,
    pub label: &'static str,
    pub placeholder: &'static str,
    pub get: fn(&DesignKit) -> String,
    /// Writes the parsed text; `false` when it is not a colour.
    pub set: fn(&mut DesignKit, &str) -> bool,
}

/// One row of the parameter form.
pub enum Param {
    Slider(SliderParam),
    Choice(ChoiceParam),
    Switch(SwitchParam),
    Color(ColorParam),
}

impl Param {
    /// The parameter's TOML key; its control's test id is `kit.<key>`.
    pub fn key(&self) -> &'static str {
        match self {
            Param::Slider(p) => p.key,
            Param::Choice(p) => p.key,
            Param::Switch(p) => p.key,
            Param::Color(p) => p.key,
        }
    }
}

fn points(v: f64) -> String {
    format!("{v:.0} pt")
}

fn one_decimal(v: f64) -> String {
    format!("{v:.1}")
}

fn two_decimals(v: f64) -> String {
    format!("{v:.2}")
}

fn three_decimals(v: f64) -> String {
    format!("{v:.3}")
}

fn degrees(v: f64) -> String {
    format!("{v:.0}°")
}

fn times(v: f64) -> String {
    format!("{v:.2}×")
}

/// Round to `step`, for parameters whose TOML should read cleanly.
fn snap(v: f64, step: f64) -> f32 {
    ((v / step).round() * step) as f32
}

/// `#RRGGBB` for a colour.
pub fn hex(c: Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

/// Parse `#RRGGBB` (the `#` is optional).
pub fn parse_hex(text: &str) -> Option<Rgba> {
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() != 6 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    // A colour from its channels: the user's value, not a token.
    Some(Rgba::rgb(channel(0)?, channel(2)?, channel(4)?))
}

fn optional_hex(c: Option<Rgba>) -> String {
    c.map(hex).unwrap_or_default()
}

/// Write an optional colour from text: empty is `None`.
fn set_optional(slot: &mut Option<Rgba>, text: &str) -> bool {
    if text.is_empty() {
        *slot = None;
        return true;
    }
    match parse_hex(text) {
        Some(c) => {
            *slot = Some(c);
            true
        }
        None => false,
    }
}

const WEIGHTS: [&str; 9] = [
    "Thin",
    "Extra Light",
    "Light",
    "Regular",
    "Medium",
    "Semibold",
    "Bold",
    "Heavy",
    "Black",
];

/// The easing curves the form offers: the four CSS keywords, the
/// emphasized curve every kit starts with, and Fluent's decelerate curve.
/// A kit loaded with any other curve shows "Custom curve".
const EASINGS: [Easing; 6] = [
    Easing::Linear,
    Easing::EaseIn,
    Easing::EaseOut,
    Easing::EaseInOut,
    Easing::CubicBezier(0.2, 0.0, 0.0, 1.0),
    Easing::CubicBezier(0.0, 0.0, 0.0, 1.0),
];

fn weight_index(w: FontWeight) -> usize {
    usize::from(w.0.clamp(100, 900) / 100) - 1
}

fn weight_at(index: usize) -> FontWeight {
    FontWeight((index.min(8) as u16 + 1) * 100)
}

/// The parameter form's sections: every public field of `DesignKit`
/// (`WAVE4B.md` §3.5), in the wireframe's order.
pub const SECTIONS: [(&str, &[Param]); 4] = [
    (
        "Colour",
        &[
            Param::Color(ColorParam {
                key: "accent",
                label: "Accent",
                placeholder: "#RRGGBB or system",
                get: |k| match k.accent {
                    Accent::Seed(c) => hex(c),
                    _ => "system".to_string(),
                },
                set: |k, text| {
                    if text.eq_ignore_ascii_case("system") {
                        k.accent = Accent::System;
                        return true;
                    }
                    parse_hex(text)
                        .map(|c| k.accent = Accent::Seed(c))
                        .is_some()
                },
            }),
            Param::Slider(SliderParam {
                key: "neutral.hue",
                label: "Neutral hue",
                min: 0.0,
                max: 360.0,
                get: |k| f64::from(k.neutral.hue),
                set: |k, v| k.neutral.hue = snap(v, 1.0),
                show: degrees,
            }),
            Param::Slider(SliderParam {
                key: "neutral.chroma",
                label: "Neutral chroma",
                min: 0.0,
                max: 0.08,
                get: |k| f64::from(k.neutral.chroma),
                set: |k, v| k.neutral.chroma = snap(v, 0.001),
                show: three_decimals,
            }),
            Param::Slider(SliderParam {
                key: "neutral.contrast",
                label: "Contrast",
                min: 0.0,
                max: 1.0,
                get: |k| f64::from(k.neutral.contrast),
                set: |k, v| k.neutral.contrast = snap(v, 0.01),
                show: two_decimals,
            }),
            Param::Color(ColorParam {
                key: "status.danger",
                label: "Danger",
                placeholder: "Default",
                get: |k| optional_hex(k.status.danger),
                set: |k, t| set_optional(&mut k.status.danger, t),
            }),
            Param::Color(ColorParam {
                key: "status.warning",
                label: "Warning",
                placeholder: "Default",
                get: |k| optional_hex(k.status.warning),
                set: |k, t| set_optional(&mut k.status.warning, t),
            }),
            Param::Color(ColorParam {
                key: "status.success",
                label: "Success",
                placeholder: "Default",
                get: |k| optional_hex(k.status.success),
                set: |k, t| set_optional(&mut k.status.success, t),
            }),
            Param::Color(ColorParam {
                key: "status.info",
                label: "Info",
                placeholder: "Default",
                get: |k| optional_hex(k.status.info),
                set: |k, t| set_optional(&mut k.status.info, t),
            }),
        ],
    ),
    (
        "Shape",
        &[
            Param::Slider(SliderParam {
                key: "radius.base",
                label: "Radius",
                min: 0.0,
                max: 24.0,
                get: |k| f64::from(k.radius.base),
                set: |k, v| k.radius.base = snap(v, 1.0),
                show: points,
            }),
            Param::Choice(ChoiceParam {
                key: "radius.style",
                label: "Corners",
                items: &["Sharp", "Rounded", "Pill"],
                style: ChoiceStyle::Segmented,
                get: |k| match k.radius.style {
                    RadiusStyle::Sharp => 0,
                    RadiusStyle::Pill => 2,
                    _ => 1,
                },
                set: |k, i| {
                    k.radius.style = match i {
                        0 => RadiusStyle::Sharp,
                        2 => RadiusStyle::Pill,
                        _ => RadiusStyle::Rounded,
                    }
                },
            }),
            Param::Slider(SliderParam {
                key: "stroke.width",
                label: "Stroke",
                min: 0.5,
                max: 4.0,
                get: |k| f64::from(k.stroke.width),
                set: |k, v| k.stroke.width = snap(v, 0.5),
                show: one_decimal,
            }),
            Param::Slider(SliderParam {
                key: "stroke.contrast",
                label: "Stroke contrast",
                min: 0.0,
                max: 1.0,
                get: |k| f64::from(k.stroke.contrast),
                set: |k, v| k.stroke.contrast = snap(v, 0.01),
                show: two_decimals,
            }),
            Param::Choice(ChoiceParam {
                key: "elevation",
                label: "Elevation",
                items: &["Flat", "Shadow", "Tinted"],
                style: ChoiceStyle::Select,
                get: |k| match k.elevation {
                    ElevationStyle::Flat => 0,
                    ElevationStyle::Tinted => 2,
                    _ => 1,
                },
                set: |k, i| {
                    k.elevation = match i {
                        0 => ElevationStyle::Flat,
                        2 => ElevationStyle::Tinted,
                        _ => ElevationStyle::Shadow,
                    }
                },
            }),
        ],
    ),
    (
        "Size",
        &[
            Param::Choice(ChoiceParam {
                key: "density",
                label: "Density",
                items: &["Compact", "Regular", "Comfortable"],
                style: ChoiceStyle::Select,
                get: |k| match k.density {
                    Density::Compact => 0,
                    Density::Comfortable => 2,
                    _ => 1,
                },
                set: |k, i| {
                    k.density = match i {
                        0 => Density::Compact,
                        2 => Density::Comfortable,
                        _ => Density::Regular,
                    }
                },
            }),
            Param::Slider(SliderParam {
                key: "control_height",
                label: "Control height",
                min: 16.0,
                max: 64.0,
                get: |k| f64::from(k.control_height),
                set: |k, v| k.control_height = snap(v, 1.0),
                show: points,
            }),
            Param::Switch(SwitchParam {
                key: "fit_hit_target",
                label: "Fit hit target",
                get: |k| k.fit_hit_target,
                set: |k, on| k.fit_hit_target = on,
            }),
            Param::Choice(ChoiceParam {
                key: "type_scale.family",
                label: "Font",
                items: &["System", "Monospaced", "Tabular digits"],
                style: ChoiceStyle::Select,
                get: |k| match k.type_scale.family {
                    FontFamily::Mono => 1,
                    FontFamily::MonoDigits => 2,
                    _ => 0,
                },
                set: |k, i| {
                    k.type_scale.family = match i {
                        1 => FontFamily::Mono,
                        2 => FontFamily::MonoDigits,
                        _ => FontFamily::System,
                    }
                },
            }),
            Param::Slider(SliderParam {
                key: "type_scale.base",
                label: "Type base",
                min: 8.0,
                max: 32.0,
                get: |k| f64::from(k.type_scale.base),
                set: |k, v| k.type_scale.base = snap(v, 1.0),
                show: points,
            }),
            Param::Slider(SliderParam {
                key: "type_scale.ratio",
                label: "Type ratio",
                min: 1.0,
                max: 2.0,
                get: |k| f64::from(k.type_scale.ratio),
                set: |k, v| k.type_scale.ratio = snap(v, 0.01),
                show: two_decimals,
            }),
            Param::Choice(ChoiceParam {
                key: "type_scale.regular",
                label: "Body weight",
                items: &WEIGHTS,
                style: ChoiceStyle::Select,
                get: |k| weight_index(k.type_scale.regular),
                set: |k, i| k.type_scale.regular = weight_at(i),
            }),
            Param::Choice(ChoiceParam {
                key: "type_scale.emphasis",
                label: "Title weight",
                items: &WEIGHTS,
                style: ChoiceStyle::Select,
                get: |k| weight_index(k.type_scale.emphasis),
                set: |k, i| k.type_scale.emphasis = weight_at(i),
            }),
            Param::Switch(SwitchParam {
                key: "type_scale.relative_to_platform_body",
                label: "Follow text size",
                get: |k| k.type_scale.relative_to_platform_body,
                set: |k, on| k.type_scale.relative_to_platform_body = on,
            }),
        ],
    ),
    (
        "Focus and motion",
        &[
            Param::Slider(SliderParam {
                key: "focus_ring.width",
                label: "Ring width",
                min: 1.0,
                max: 6.0,
                get: |k| f64::from(k.focus_ring.width),
                set: |k, v| k.focus_ring.width = snap(v, 1.0),
                show: points,
            }),
            Param::Slider(SliderParam {
                key: "focus_ring.offset",
                label: "Ring offset",
                min: -4.0,
                max: 6.0,
                get: |k| f64::from(k.focus_ring.offset),
                set: |k, v| k.focus_ring.offset = snap(v, 1.0),
                show: points,
            }),
            Param::Color(ColorParam {
                key: "focus_ring.color",
                label: "Ring colour",
                placeholder: "From the accent",
                get: |k| optional_hex(k.focus_ring.color),
                set: |k, t| set_optional(&mut k.focus_ring.color, t),
            }),
            Param::Choice(ChoiceParam {
                key: "focus_ring.style",
                label: "Ring style",
                items: &["Outline", "Two-tone", "Inset"],
                style: ChoiceStyle::Select,
                get: |k| match k.focus_ring.style {
                    FocusRingStyle::TwoTone => 1,
                    FocusRingStyle::Inset => 2,
                    _ => 0,
                },
                set: |k, i| {
                    k.focus_ring.style = match i {
                        1 => FocusRingStyle::TwoTone,
                        2 => FocusRingStyle::Inset,
                        _ => FocusRingStyle::Outline,
                    }
                },
            }),
            Param::Slider(SliderParam {
                key: "motion.speed",
                label: "Speed",
                min: 0.25,
                max: 4.0,
                get: |k| f64::from(k.motion.speed),
                set: |k, v| k.motion.speed = snap(v, 0.05),
                show: times,
            }),
            Param::Choice(ChoiceParam {
                key: "motion.easing",
                label: "Easing",
                items: &[
                    "Linear",
                    "Ease In",
                    "Ease Out",
                    "Ease In Out",
                    "Emphasized",
                    "Decelerate",
                    "Custom curve",
                ],
                style: ChoiceStyle::Select,
                get: |k| {
                    EASINGS
                        .iter()
                        .position(|e| *e == k.motion.easing)
                        .unwrap_or(EASINGS.len())
                },
                set: |k, i| {
                    if let Some(e) = EASINGS.get(i) {
                        k.motion.easing = *e;
                    }
                },
            }),
            Param::Choice(ChoiceParam {
                key: "contrast",
                label: "Contrast mode",
                items: &["System", "Standard", "High"],
                style: ChoiceStyle::Select,
                get: |k| match k.contrast {
                    Contrast::Standard => 1,
                    Contrast::High => 2,
                    _ => 0,
                },
                set: |k, i| {
                    k.contrast = match i {
                        1 => Contrast::Standard,
                        2 => Contrast::High,
                        _ => Contrast::System,
                    }
                },
            }),
        ],
    ),
];

/// The split needs a width before the page is laid out. Budget the widest
/// label and the widest segmented control independently, using the same
/// reference measurements on all platforms. This leaves room for a scroll
/// bar without depending on its style or changing the split as it appears.
fn parameter_pane_width() -> f32 {
    use aluminium_core::{
        DefaultMetrics, HeuristicMeasurer, PlatformMetrics, TextMeasurer, WidgetKind,
    };

    let theme = Theme::for_platform(DefaultMetrics.platform());
    let body = DefaultMetrics.body_font();
    let text = |s: &str| HeuristicMeasurer.measure(s, &body, None).width.ceil();
    let padding = |insets: Option<Insets>| {
        insets.map_or(0.0, |i| {
            let edges = i.resolve(&theme);
            edges.left + edges.right
        })
    };
    let label = DefaultMetrics.control_metrics(WidgetKind::Label, ControlSize::Regular);
    let segment = padding(theme.components.segment.rest.padding) + label.chrome.width;
    let track = padding(theme.components.segmented.rest.padding);
    let control = |items: &[&str]| track + items.iter().map(|s| text(s) + segment).sum::<f32>();
    let mut caption = text(APPEARANCE_LABEL);
    let mut choices = control(&APPEARANCES);
    for param in SECTIONS.iter().flat_map(|(_, params)| params.iter()) {
        if let Param::Choice(ChoiceParam {
            label,
            items,
            style: ChoiceStyle::Segmented,
            ..
        }) = param
        {
            caption = caption.max(text(label));
            choices = choices.max(control(items));
        }
    }
    caption
        + choices
        + theme.space(Space::Control)
        + padding(Some(Insets::ROW))
        + padding(Some(Insets::PAGE))
}

/// The control for one parameter, as a form field.
fn field(state: State, param: &'static Param) -> Field {
    let kit = state.kit;
    match param {
        Param::Slider(p) => {
            let &SliderParam {
                key,
                label,
                min,
                max,
                get,
                set,
                show,
            } = p;
            Field::new(label, move || {
                HStack::new()
                    .spacing(Space::Control)
                    .align(Align::Center)
                    .child(
                        Slider::new(min, max)
                            .value(move || kit.with(get))
                            .on_change(move |v| state.edit(|k| set(k, v)))
                            .a11y_label(label)
                            .test_id(format!("kit.{key}"))
                            .grow(),
                    )
                    .child(
                        Text::dynamic(move || show(kit.with(get)))
                            .font_family(FontFamily::MonoDigits)
                            .color(ColorToken::SecondaryLabel),
                    )
            })
        }
        Param::Choice(p) => {
            let &ChoiceParam {
                key,
                label,
                items,
                style,
                get,
                set,
            } = p;
            Field::new(label, move || -> View {
                match style {
                    ChoiceStyle::Segmented => HStack::new()
                        .child(
                            Segmented::new(items.iter().copied())
                                .selected(move || kit.with(get))
                                .on_select(move |i| state.edit(|k| set(k, i)))
                                .a11y_label(label)
                                .test_id(format!("kit.{key}"))
                                .grow(),
                        )
                        .into(),
                    ChoiceStyle::Select => Select::new(items.iter().copied())
                        .selected(move || kit.with(get))
                        .on_select(move |i| state.edit(|k| set(k, i)))
                        .a11y_label(label)
                        .test_id(format!("kit.{key}"))
                        .into(),
                }
            })
        }
        Param::Switch(p) => {
            let &SwitchParam {
                key,
                label,
                get,
                set,
            } = p;
            Field::new(label, move || {
                Switch::new()
                    .checked(move || kit.with(get))
                    .on_toggle(move |on| state.edit(|k| set(k, on)))
                    .a11y_label(label)
                    .test_id(format!("kit.{key}"))
            })
        }
        Param::Color(p) => {
            let &ColorParam {
                key,
                label,
                placeholder,
                get,
                set,
            } = p;
            let draft = signal(None::<String>);
            // A loaded preset replaces whatever the field could not parse.
            effect(move || {
                let _ = state.loads.get();
                draft.set(None);
            });
            Field::new(label, move || {
                TextInput::new()
                    .text(move || kit.with(get))
                    .placeholder(placeholder)
                    .on_input(move |text| {
                        let text_trimmed = text.trim();
                        let mut probe = kit.get_untracked();
                        if set(&mut probe, text_trimmed) {
                            // Blank clears an optional colour (its setter
                            // takes ""); anything else it parsed.
                            draft.set(None);
                            if probe != kit.get_untracked() {
                                state.edit(|k| *k = probe.clone());
                            }
                        } else if text_trimmed.is_empty() {
                            // A blank required colour is mid-edit, not a
                            // mistake: it keeps the kit and shows no error.
                            // (GTK's set_text passes through "" on its way
                            // to the new text.)
                            draft.set(None);
                        } else {
                            draft.set(Some(text));
                        }
                    })
                    .a11y_label(label)
                    .test_id(format!("kit.{key}"))
            })
            .error_with(move || {
                draft
                    .get()
                    .map(|text| format!("{text:?} is not a colour: type #RRGGBB"))
            })
        }
    }
}

fn parameters(state: State) -> View {
    let kit = state.kit;
    // TODO(WS-10B2): the preset picker moves to the toolbar's `Principal`
    // placement as a `ToolbarItem::choice`.
    let preset_row = Field::new("Preset", move || {
        Select::new(PRESETS)
            .selected(move || state.preset.get())
            .on_select(move |i| state.choose_preset(i))
            .a11y_label("Preset")
            .test_id("kit.preset")
    });
    let appearance_row = Field::new(APPEARANCE_LABEL, move || {
        HStack::new().child(
            Segmented::new(APPEARANCES)
                .bind(state.appearance)
                .a11y_label(APPEARANCE_LABEL)
                .test_id("kit.appearance")
                .grow(),
        )
    });
    let name_row = Field::new("Name", move || {
        TextInput::new()
            .text(move || kit.with(|k| k.name.clone()))
            .on_input(move |name| {
                batch(|| {
                    kit.update(|k| k.name = name);
                    state.preset.set(CUSTOM);
                })
            })
            .a11y_label("Name")
            .test_id("kit.name")
    });
    let mut form = Form::new().section(
        Section::untitled()
            .field(preset_row)
            .field(appearance_row)
            .field(name_row),
    );
    for (title, params) in SECTIONS.iter() {
        let mut section = Section::new(*title);
        for param in params.iter() {
            section = section.field(field(state, param));
        }
        form = form.section(section);
    }
    // A Page scrolls its own content.
    Page::new().child(form).into()
}

// ---------------------------------------------------------------------------
// The preview

/// The trailing pane's tabs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PreviewTab {
    Preview,
    Tokens,
    Type,
    Contrast,
}

/// The tabs, in strip order.
pub const PREVIEW_TABS: [PreviewTab; 4] = [
    PreviewTab::Preview,
    PreviewTab::Tokens,
    PreviewTab::Type,
    PreviewTab::Contrast,
];

impl PreviewTab {
    /// The tab's title, in its strip and the View menu.
    pub fn title(self) -> &'static str {
        match self {
            PreviewTab::Preview => "Preview",
            PreviewTab::Tokens => "Tokens",
            PreviewTab::Type => "Type",
            PreviewTab::Contrast => "Contrast",
        }
    }
}

fn preview(state: State) -> View {
    let tab = state.tab;
    let kit = state.kit;
    // One build per change, shared by every scope that shows the kit, and
    // for the platform the status bar and the Contrast tab check, so the
    // three share one kept build (`BuildCache`).
    let os = platform();
    let theme = memo(move || kit.with(|k| k.build_for(os)));
    // Everything but the leading column of Preview is drawn with the kit.
    // Each part is built inside the scope, so the Tokens and Type tabs read
    // the kit's values, not the window's, while building. The scopes read
    // the memo by reference: a computed source, or a modifying scope inside
    // (`ThemeScope::control_style`), would copy the whole theme on every
    // read of every themed prop. A built kit's control tier is already
    // `ControlStyle::Themed`.
    let with_kit = move |build: Box<dyn FnOnce() -> View>| -> View {
        ThemeScope::new_with(ThemeSource::from(theme), build).into()
    };
    // A plain padded column rather than a `Page`: layout cost grows with
    // depth (see the cross-workstream note in the PR), so the preview keeps
    // its tree shallow.
    Column::new()
        .grow()
        .padding(Space::WindowMargin)
        .child(
            Tabs::new(tab)
                .tab(Tab::new(
                    PreviewTab::Preview,
                    PreviewTab::Preview.title(),
                    move || side_by_side(state, with_kit),
                ))
                .tab(Tab::new(
                    PreviewTab::Tokens,
                    PreviewTab::Tokens.title(),
                    move || with_kit(Box::new(tokens)),
                ))
                .tab(Tab::new(
                    PreviewTab::Type,
                    PreviewTab::Type.title(),
                    move || with_kit(Box::new(type_ramp)),
                ))
                .tab(Tab::new(
                    PreviewTab::Contrast,
                    PreviewTab::Contrast.title(),
                    move || with_kit(Box::new(move || contrast(state))),
                )),
        )
        .into()
}

/// The parts of the sample, one grid row each.
const SAMPLE_PARTS: usize = 6;

/// The platform default beside the kit: one grid, a row per part of the
/// sample, so each part lines up with its twin.
fn side_by_side(
    state: State,
    with_kit: impl Fn(Box<dyn FnOnce() -> View>) -> View + Copy + 'static,
) -> View {
    let heading = |title: &str, subtitle: &str| {
        VStack::new()
            .spacing(Space::Related)
            .child(Text::new(title).text_style(TextRole::Headline))
            .child(
                Text::new(subtitle)
                    .text_style(TextRole::Footnote)
                    .color(ColorToken::SecondaryLabel),
            )
            .into_view()
    };
    let native = Sample::new("native");
    let themed = Sample::new("themed");
    // The two columns share the width (they grow along the row) and keep
    // their natural height: no cross-axis stretch, which taffy pays for
    // twice per level.
    // Side by side, the columns share the row's width (they grow along
    // it); stacked, each keeps its natural height and never shrinks to the
    // pane's (they would be drawn over each other).
    let column = move |title: &str, subtitle: &str, parts: Vec<View>, wide: bool| {
        let column = Column::new()
            .gap(Space::Group)
            .child(heading(title, subtitle))
            .children(parts);
        if wide {
            column.grow()
        } else {
            column.flex_shrink(0.0)
        }
    };
    // Side by side in a wide window; below the expanded breakpoint the
    // preview pane is too narrow for two columns of controls (the kit's
    // Save button and segmented control clip at the 720 pt minimum), so
    // the kit column moves under the platform's. The samples keep their
    // state across the switch: it lives in `native` and `themed`.
    let breakpoint = use_breakpoint();
    let wide = memo(move || breakpoint.get() == Breakpoint::Expanded);
    Scroll::new(Dyn::new(move || {
        let wide = wide.get();
        // The platform default is the tier the platform chooses per control
        // (POL-W10), not the native one: that has a name of its own.
        let (title, subtitle, tier) = if state.native_only.get() {
            (
                "Forced native",
                "ControlStyle::Native",
                ControlStyle::Native,
            )
        } else {
            ("Platform default", "Theme::system()", ControlStyle::Auto)
        };
        let platform = column(
            title,
            subtitle,
            (0..SAMPLE_PARTS)
                .map(|p| ThemeScope::control_style(tier, native.part(p)).into_view())
                .collect(),
            wide,
        );
        let kit = column(
            "This kit",
            "ThemeScope",
            (0..SAMPLE_PARTS)
                .map(|p| with_kit(Box::new(move || themed.part(p))))
                .collect(),
            wide,
        );
        if wide {
            Row::new()
                .gap(Space::Group)
                .align(Align::Start)
                .child(platform)
                .child(kit)
                .into()
        } else {
            Column::new()
                .gap(Space::Xl)
                .child(platform)
                .child(kit)
                .into()
        }
    }))
    .grow()
    .into()
}

/// The kit column's sample on its own (the polish tests mount it under
/// each built-in kit).
pub fn sample_column() -> View {
    let sample = Sample::new("themed");
    VStack::new()
        .spacing(Space::Group)
        .children((0..SAMPLE_PARTS).map(|p| sample.part(p)))
        .into()
}

/// The sample both columns show: a small form, a search field and buttons,
/// choices, progress, a banner and a list. Its state is its own, per column.
#[derive(Clone, Copy)]
struct Sample {
    /// Prefixes its test ids.
    side: &'static str,
    name: Signal<String>,
    size: Signal<usize>,
    sync: Signal<bool>,
    check: Signal<bool>,
    radio: Signal<usize>,
    level: Signal<f64>,
    segment: Signal<usize>,
    banner: Signal<bool>,
    row: Signal<Option<u32>>,
    query: Signal<String>,
}

impl Sample {
    fn new(side: &'static str) -> Self {
        Self {
            side,
            name: signal("Ada".to_string()),
            size: signal(1),
            sync: signal(true),
            check: signal(true),
            radio: signal(0),
            level: signal(0.6),
            segment: signal(0),
            banner: signal(true),
            row: signal(Some(2)),
            query: signal(String::new()),
        }
    }

    fn part(self, part: usize) -> View {
        let Sample {
            side,
            name,
            size,
            sync,
            check,
            radio,
            level,
            segment,
            banner,
            row,
            query,
        } = self;
        match part {
            0 => Form::new()
                .field(Field::new("Name", move || {
                    TextInput::new().bind(name).test_id(format!("{side}.name"))
                }))
                .field(Field::new("Size", move || {
                    Select::new(["Small", "Medium", "Large"])
                        .bind(size)
                        .test_id(format!("{side}.size"))
                }))
                .field(Field::new("Sync", move || {
                    Switch::new().bind(sync).test_id(format!("{side}.sync"))
                }))
                .into(),
            1 => HStack::new()
                .spacing(Space::Button)
                .align(Align::Center)
                .child(
                    SearchField::new()
                        .bind(query)
                        .placeholder("Search")
                        .a11y_label("Search")
                        .test_id(format!("{side}.search"))
                        .grow(),
                )
                .child(Button::new("Cancel").test_id(format!("{side}.cancel")))
                .child(
                    Button::new("Save")
                        .button_style(ButtonStyle::Prominent)
                        .test_id(format!("{side}.save")),
                )
                .into(),
            2 => HStack::new()
                .spacing(Space::Control)
                .align(Align::Center)
                .child(
                    Checkbox::new("Check")
                        .bind(check)
                        .test_id(format!("{side}.check")),
                )
                .child(
                    RadioGroup::new(["Radio", "Other"])
                        .bind(radio)
                        .a11y_label("Choice")
                        .test_id(format!("{side}.radio")),
                )
                .child(
                    Slider::new(0.0, 1.0)
                        .bind(level)
                        .a11y_label("Level")
                        .test_id(format!("{side}.level"))
                        .grow(),
                )
                .into(),
            3 => HStack::new()
                .spacing(Space::Control)
                .align(Align::Center)
                .child(ProgressBar::new().value(move || level.get()).grow())
                .child(
                    Segmented::new(["A", "B", "C"])
                        .bind(segment)
                        .a11y_label("Option")
                        .test_id(format!("{side}.segment")),
                )
                .into(),
            4 => Column::new()
                .hidden(move || !banner.get())
                .child(
                    Banner::new(Severity::Info, "Banner")
                        .message("A kit changes appearance, not behaviour.")
                        .on_dismiss(move || banner.set(false)),
                )
                .into(),
            // Kept at its rows' height: a tall kit (Sorbet) would otherwise
            // squeeze the list, the column's only shrinkable part, to nothing.
            _ => Column::new()
                .flex_shrink(0.0)
                .child(
                    List::new(
                        || vec![(1u32, "List row"), (2, "Selected row")],
                        |(key, _)| *key,
                        |(_, title)| ListRow::new(*title),
                    )
                    .selection(row)
                    .label("Sample list"),
                )
                .into(),
        }
    }
}

/// Every colour token as a swatch, then the metrics.
/// How many swatch columns fit the preview pane of a window `width` wide:
/// as many cards of [`SWATCH_WIDTH`] as fit beside the parameter pane, two
/// to four. At the 720 pt minimum the two cards can be narrower. With
/// Windows scroll bars, Sorbet can clip `ElevatedBackground` by a few points.
pub fn swatch_columns(width: f32) -> usize {
    let pane = width - parameter_pane_width() - PREVIEW_INSETS;
    ((pane / SWATCH_WIDTH) as usize).clamp(2, 4)
}

/// The narrowest swatch card that shows every token name whole (a card's
/// own padding included). No token describes a sample card's width.
const SWATCH_WIDTH: f32 = 165.0;
/// The preview's window margins and the swatch grid's gaps, together.
const PREVIEW_INSETS: f32 = 64.0;

fn tokens() -> View {
    let theme = use_theme();
    let size = use_window_size();
    let columns = memo(move || swatch_columns(size.get().width));
    let grid = Dyn::new(move || {
        let columns = columns.get();
        let mut grid = Grid::new()
            .columns(std::iter::repeat_n(GridColumn::fill(), columns))
            .spacing(Space::Control);
        for chunk in ColorToken::ALL.chunks(columns) {
            let mut cells: Vec<View> = chunk.iter().map(|&t| swatch(t)).collect();
            // Pad the last row so every column keeps its share.
            cells.resize_with(columns, || Spacer::new().into());
            grid = grid.row(cells);
        }
        grid.into()
    });
    let spacing = [
        ("xxs", MetricToken::SpacingXxs),
        ("xs", MetricToken::SpacingXs),
        ("sm", MetricToken::SpacingSm),
        ("md", MetricToken::SpacingMd),
        ("lg", MetricToken::SpacingLg),
        ("xl", MetricToken::SpacingXl),
        ("xxl", MetricToken::SpacingXxl),
    ];
    let bars = HStack::new()
        .spacing(Space::Control)
        .align(Align::End)
        .children(spacing.map(|(name, token)| {
            VStack::new()
                .spacing(Space::Related)
                .align(Align::Center)
                .child(
                    // A square twice the step on a side: the padding is the
                    // token, so it follows the kit.
                    Surface::new()
                        .background(ColorToken::Accent)
                        .padding((token, token))
                        .a11y_label(format!("Spacing {name}")),
                )
                .child(Text::new(name).text_style(TextRole::Caption))
        }));
    let metrics = Text::dynamic(move || {
        theme.with(|t| {
            let r = t.metrics.radius;
            format!(
                "Radii {} / {} / {} / {} · controls {} / {} / {} · border {} · focus ring {} at {}",
                r.small,
                r.medium,
                r.large,
                r.xl,
                t.metrics.control_height(ControlSize::Small),
                t.metrics.control_height(ControlSize::Regular),
                t.metrics.control_height(ControlSize::Large),
                t.metrics.border_width,
                t.metrics.focus_ring_width,
                t.metrics.focus_ring_offset,
            )
        })
    })
    .color(ColorToken::SecondaryLabel)
    .wrap();
    Scroll::new(
        VStack::new()
            .spacing(Space::Group)
            .child(Text::new("Colour tokens").text_style(TextRole::Headline))
            .child(grid)
            .child(Text::new("Spacing").text_style(TextRole::Headline))
            .child(bars)
            .child(Text::new("Metrics").text_style(TextRole::Headline))
            .child(metrics)
            .child(Text::new("Elevation").text_style(TextRole::Headline))
            .child(
                HStack::new().spacing(Space::Group).children(
                    ["Flat", "Raised", "Overlay", "Popover"]
                        .map(|level| Group::untitled().child(Text::new(level)).into_view()),
                ),
            ),
    )
    .grow()
    .into()
}

trait IntoViewExt {
    fn into_view(self) -> View;
}

impl<T: Into<View>> IntoViewExt for T {
    fn into_view(self) -> View {
        self.into()
    }
}

/// A colour token: a chip in the colour, its name and its value.
fn swatch(token: ColorToken) -> View {
    let theme = use_theme();
    Group::untitled()
        .spacing(Space::Related)
        .child(
            Surface::new()
                .background(token)
                .border_color(ColorToken::Separator)
                .border_width(MetricToken::StrokeHairline)
                .corner_radius(MetricToken::RadiusSmall)
                // The chip's height: tall enough to read as a patch of
                // colour; no token describes a sample's size.
                .height(28.0)
                .test_id(format!("swatch.{token:?}")),
        )
        .child(Text::new(format!("{token:?}")).text_style(TextRole::Caption))
        .child(
            Text::dynamic(move || describe(theme.resolve(token)))
                .text_style(TextRole::Footnote)
                .font_family(FontFamily::MonoDigits)
                .color(ColorToken::SecondaryLabel)
                .test_id(format!("swatch.{token:?}.value")),
        )
        .into()
}

pub fn describe(value: ColorValue) -> String {
    match value {
        ColorValue::Rgba(c) if c.a == 255 => hex(c),
        ColorValue::Rgba(c) => format!("{} {}%", hex(c), u32::from(c.a) * 100 / 255),
        ColorValue::System(s) => format!("system {s:?}"),
        _ => "other".into(),
    }
}

/// Every text role in its own style, with its size, line height and
/// weight.
fn type_ramp() -> View {
    let theme = use_theme();
    let mut grid = Grid::new()
        .columns([GridColumn::fill(), GridColumn::fit()])
        .row_spacing(Space::Control)
        .column_spacing(Space::Group);
    for &role in TextRole::ALL.iter() {
        let theme = theme.clone();
        grid = grid.row([
            Text::new(format!("{role:?}")).text_style(role).into_view(),
            Text::dynamic(move || {
                theme.with(|t| {
                    let s = t.type_scale.get(role);
                    format!("{:.0} / {:.0}  {}", s.size, s.line_height, s.weight.0)
                })
            })
            .font_family(FontFamily::MonoDigits)
            .color(ColorToken::SecondaryLabel)
            .test_id(format!("type.{role:?}"))
            .into_view(),
        ]);
    }
    Scroll::new(grid).grow().into()
}

// ---------------------------------------------------------------------------
// Contrast

/// The four conditions every pair is measured in.
pub const CONDITIONS: [(Appearance, bool); 4] = [
    (Appearance::Light, false),
    (Appearance::Dark, false),
    (Appearance::Light, true),
    (Appearance::Dark, true),
];

/// One measured cell of the contrast table.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cell {
    pub ratio: f64,
    pub minimum: f64,
    /// Below the minimum: in `Theme::contrast_issues`.
    pub fails: bool,
}

/// The platform the app runs on.
pub fn platform() -> Platform {
    Theme::system().idiom.platform
}

/// Every pair of `CONTRAST_PAIRS` in each of [`CONDITIONS`], for `theme`
/// on `platform`. A cell fails exactly when `Theme::contrast_issues`
/// reports that pair (not a cell grid's pair that names the same tokens,
/// `ContrastIssue::terminal`); the ratio is measured the way that check measures it
/// (system colours at the platform's reference values, translucent
/// colours composited over what they sit on).
pub fn contrast_table(theme: &Theme, platform: Platform) -> Vec<[Cell; 4]> {
    let issues = theme.contrast_issues(platform);
    // Measure at the contrast asked for, whatever the theme's own mode.
    let mut probe = theme.clone();
    probe.contrast = Contrast::System;
    CONTRAST_PAIRS
        .iter()
        .map(|&(fg, bg, class)| {
            CONDITIONS.map(|(appearance, high)| {
                let fails = issues.iter().any(|i| {
                    i.terminal.is_none()
                        && i.foreground == fg
                        && i.background == bg
                        && i.appearance == appearance
                        && i.high_contrast == high
                });
                Cell {
                    ratio: measure(&probe, platform, appearance, high, fg, bg),
                    minimum: class.minimum(high),
                    fails,
                }
            })
        })
        .collect()
}

fn measure(
    theme: &Theme,
    platform: Platform,
    appearance: Appearance,
    high: bool,
    fg: ColorToken,
    bg: ColorToken,
) -> f64 {
    let concrete = |token: ColorToken| match theme.resolve_with(token, appearance, high) {
        ColorValue::System(s) => reference_system_color(platform, s, appearance, high),
        ColorValue::Rgba(c) => c,
        // Not reachable for a token; black is the safe measurement.
        _ => Rgba::rgb(0, 0, 0),
    };
    let base = match appearance {
        // The window's backdrop: black in dark, white in light.
        Appearance::Dark => Rgba::rgb(0, 0, 0),
        _ => Rgba::rgb(255, 255, 255), // the light backdrop, as the check uses
    };
    let window = composite(concrete(ColorToken::WindowBackground), base);
    let back = if bg == ColorToken::WindowBackground {
        window
    } else {
        composite(concrete(bg), window)
    };
    ratio(composite(concrete(fg), back), back)
}

fn composite(fg: Rgba, bg: Rgba) -> Rgba {
    let a = f64::from(fg.a) / 255.0;
    let mix = |f: u8, b: u8| (f64::from(f) * a + f64::from(b) * (1.0 - a)).round() as u8;
    let alpha = (f64::from(fg.a) + f64::from(bg.a) * (1.0 - a)).round() as u8;
    // Plain colour arithmetic, not a token.
    Rgba::new(mix(fg.r, bg.r), mix(fg.g, bg.g), mix(fg.b, bg.b), alpha)
}

/// The WCAG 2 contrast ratio of two opaque colours.
fn ratio(a: Rgba, b: Rgba) -> f64 {
    let channel = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let lum = |c: Rgba| 0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b);
    let (la, lb) = (lum(a), lum(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// A cell as the table shows it.
pub fn cell_text(cell: Cell) -> String {
    format!("{:.2} {}", cell.ratio, if cell.fails { "✗" } else { "✓" })
}

fn contrast(state: State) -> View {
    let kit = state.kit;
    let os = platform();
    let table = memo(move || kit.with(|k| contrast_table(&k.build_for(os), os)));
    let header = |text: &str| {
        Text::new(text)
            .text_style(TextRole::Footnote)
            .color(ColorToken::SecondaryLabel)
            .into_view()
    };
    let cell = move |row: usize, column: usize| {
        Text::dynamic(move || {
            table.with(|t| t.get(row).map(|r| cell_text(r[column])).unwrap_or_default())
        })
        .font_family(FontFamily::MonoDigits)
        .test_id(format!("contrast.{row}.{column}"))
        .into_view()
    };
    let minimum = |class: aluminium::theme::kit::ContrastClass| {
        Text::new(format!(
            "{:.1} / {:.1}",
            class.minimum(false),
            class.minimum(true)
        ))
        .font_family(FontFamily::MonoDigits)
        .color(ColorToken::SecondaryLabel)
        .into_view()
    };
    let pair = |fg: ColorToken, bg: ColorToken| Text::new(format!("{fg:?} / {bg:?}")).into_view();
    let conditions = ["Light", "Dark", "Light, high", "Dark, high", "Min"];
    // A row per pair beside its name in a wide window. Below the expanded
    // breakpoint the names (up to "Label / ElevatedBackground") leave the
    // ratios no room, so each name heads its own row, across the table.
    let breakpoint = use_breakpoint();
    let wide = memo(move || breakpoint.get() == Breakpoint::Expanded);
    Scroll::new(Dyn::new(move || {
        let wide = wide.get();
        let columns = (if wide { 1 } else { 0 }) + conditions.len();
        let mut grid = Grid::new()
            .columns(
                (wide.then(GridColumn::fill))
                    .into_iter()
                    .chain(std::iter::repeat_n(GridColumn::fit(), conditions.len())),
            )
            .row_spacing(Space::Related)
            // Not a group's space: five of those leave the longest name
            // ("SecondaryLabel / WindowBackground") too little on Windows.
            .column_spacing(Space::Control.times(if wide { 2.0 } else { 1.0 }));
        let headers = wide
            .then_some("Pair")
            .into_iter()
            .chain(conditions)
            .map(header);
        grid = grid.row(headers);
        for (row, &(fg, bg, class)) in CONTRAST_PAIRS.iter().enumerate() {
            let mut cells: Vec<GridItem> = Vec::new();
            if wide {
                cells.push(pair(fg, bg).into());
            } else {
                grid = grid.row([GridItem::new(pair(fg, bg)).span(columns as u16)]);
            }
            cells.extend((0..CONDITIONS.len()).map(|column| GridItem::from(cell(row, column))));
            cells.push(minimum(class).into());
            grid = grid.row(cells);
        }
        grid.into()
    }))
    .grow()
    .into()
}

// ---------------------------------------------------------------------------
// Status

/// What the status bar shows for `warnings`: the contrast issues leading,
/// every other warning trailing.
pub fn status_text(warnings: &[aluminium::theme::KitWarning]) -> (String, String) {
    use aluminium::theme::KitWarning;
    // A cell grid's pairs are checked by `validate` too, but the
    // playground shows only `CONTRAST_PAIRS`; the bar counts what the
    // contrast tab shows.
    let contrast = warnings
        .iter()
        .filter(|w| matches!(w, KitWarning::Contrast(i) if i.terminal.is_none()))
        .count();
    let leading = match contrast {
        0 => "✓ No contrast issues".to_string(),
        1 => "1 contrast issue".to_string(),
        n => format!("{n} contrast issues"),
    };
    let others: Vec<&'static str> = warnings
        .iter()
        .filter_map(|w| match w {
            KitWarning::Contrast(_) => None,
            KitWarning::HitTarget { .. } => Some("hit target"),
            KitWarning::Parameter { name, .. } => Some(*name),
            _ => Some("other"),
        })
        .collect();
    let trailing = match others.len() {
        0 => String::new(),
        1 => format!("1 warning: {}", others[0]),
        n => format!("{n} warnings: {}", others.join(", ")),
    };
    (leading, trailing)
}

fn status_bar(state: State) -> View {
    let kit = state.kit;
    let os = platform();
    let text = memo(move || kit.with(|k| status_text(&k.validate_for(os))));
    StatusBar::new()
        .leading(Text::dynamic(move || text.with(|t| t.0.clone())).test_id("status.contrast"))
        .trailing(Text::dynamic(move || text.with(|t| t.1.clone())).test_id("status.warnings"))
        .into()
}
