//! The theme engine, live.
//!
//! What to try:
//!
//! * **Switch themes** with the picker: *System* follows the platform's own
//!   colours and type scale, *Aluminium* looks the same everywhere, and
//!   *Aluminium, rose* is Aluminium with a different accent. Every swatch,
//!   label and border is a theme token, so a switch patches widgets in
//!   place: nothing is rebuilt.
//! * **Force light or dark** with the appearance picker (on backends that
//!   support a per-window override). Token and adaptive colours re-resolve
//!   for the window's appearance; system colours are followed by the
//!   platform itself.
//! * The **sidebar** is a `ThemeScope` that only changes the accent: it
//!   keeps following the app theme for everything else.
//! * The **type ramp** shows every `TextRole` from the current theme.
//!
//! Run natively:            cargo run -p theme-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p theme-rs

use aluminium::prelude::*;
use aluminium::theme::{Theme, ThemeSource};

const THEMES: &[&str] = &["System", "Aluminium", "Aluminium, rose"];
const APPEARANCES: &[&str] = &["Follow system", "Light", "Dark"];
const ROSE: Rgba = Rgba::rgb(214, 51, 108);
const SIDEBAR_ACCENT: Color = Color::adaptive(Rgba::rgb(0, 128, 96), Rgba::rgb(64, 200, 160));

fn theme_named(index: usize) -> Theme {
    match index {
        0 => Theme::system(),
        1 => Theme::aluminium(),
        _ => Theme::aluminium().with_name("Aluminium, rose").with_color(
            ColorToken::Accent,
            Color::adaptive(ROSE, Rgba::rgb(255, 120, 160)),
        ),
    }
}

fn main() -> Result<(), aluminium::AluError> {
    // The app theme follows the picker: changing it re-themes every
    // window. It is computed where it is used, so it is built for the
    // backend the app runs on (a design kit keeps that platform's idiom and
    // hit target), not the one it was compiled for.
    let choice = signal(1usize);
    App::new()
        .window(
            Window::new("Theme", move || ui(choice))
                .size(720.0, 520.0)
                .min_size(560.0, 420.0),
        )
        .theme(ThemeSource::computed(move || theme_named(choice.get())))
        .run()
}

fn ui(choice: Signal<usize>) -> View {
    Row::new()
        .child(sidebar())
        .child(
            Scroll::new(
                Column::new()
                    .padding(20.0)
                    .gap(16.0)
                    .child(controls(choice))
                    .child(Divider::new())
                    .child(swatches())
                    .child(Divider::new())
                    .child(type_ramp()),
            )
            .grow(),
        )
        .into()
}

fn controls(choice: Signal<usize>) -> View {
    let set_appearance = use_appearance_setter();
    let appearance = signal(0usize);
    Column::new()
        .gap(8.0)
        .child(Text::new("Theme engine").text_style(TextRole::Title1))
        .child(
            Text::new(
                "Pick a theme or an appearance: token colours update in place, \
                 with no widget rebuilt.",
            )
            .color(ColorToken::SecondaryLabel)
            .wrap(),
        )
        .child(
            Row::new()
                .gap(12.0)
                .align(Align::Center)
                .child(Text::new("Theme"))
                .child(
                    Select::new(THEMES.iter().copied())
                        .test_id("theme-picker")
                        .bind(choice),
                )
                .child(Text::new("Appearance"))
                .child(
                    Select::new(APPEARANCES.iter().copied())
                        .test_id("appearance-picker")
                        .bind(appearance)
                        .on_select(move |index| {
                            set_appearance(match index {
                                1 => WindowAppearance::Light,
                                2 => WindowAppearance::Dark,
                                _ => WindowAppearance::System,
                            })
                        }),
                ),
        )
        .into()
}

/// One swatch per colour token, drawn with that token.
fn swatches() -> View {
    let rows = ColorToken::ALL.chunks(4).map(|tokens| {
        Row::new()
            .gap(8.0)
            .children(tokens.iter().map(|&token| swatch(token)))
    });
    Column::new()
        .gap(8.0)
        .child(Text::new("Colour tokens").text_style(TextRole::Headline))
        .children(rows)
        .into()
}

fn swatch(token: ColorToken) -> View {
    let current = use_theme();
    Surface::new()
        .background(ColorToken::ControlBackground)
        .border_color(ColorToken::Separator)
        .border_width(1.0)
        .corner_radius(8.0)
        .padding(8.0)
        .grow()
        .child(
            Column::new()
                .gap(6.0)
                .child(
                    Surface::new()
                        .background(token)
                        .border_color(ColorToken::Separator)
                        .border_width(1.0)
                        .corner_radius(4.0)
                        .height(28.0),
                )
                .child(Text::new(format!("{token:?}")).text_style(TextRole::Caption))
                .child(
                    Text::dynamic(move || describe(current.resolve(token)))
                        .text_style(TextRole::Footnote)
                        .color(ColorToken::TertiaryLabel),
                ),
        )
        .into()
}

fn describe(value: aluminium::ColorValue) -> String {
    match value {
        aluminium::ColorValue::Rgba(c) if c.a == 255 => {
            format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
        }
        aluminium::ColorValue::Rgba(c) => {
            format!(
                "#{:02X}{:02X}{:02X} {}%",
                c.r,
                c.g,
                c.b,
                u32::from(c.a) * 100 / 255
            )
        }
        aluminium::ColorValue::System(s) => format!("system {s:?}"),
        _ => "other".into(),
    }
}

fn type_ramp() -> View {
    Column::new()
        .gap(6.0)
        .child(Text::new("Type scale").text_style(TextRole::Headline))
        .children(
            TextRole::ALL
                .iter()
                .map(|&role| Text::new(format!("{role:?}")).text_style(role)),
        )
        .into()
}

/// A subtree with its own accent. Everything else still follows the app
/// theme, including theme switches.
fn sidebar() -> View {
    ThemeScope::modify(
        |theme| theme.colors.accent = SIDEBAR_ACCENT,
        Surface::new()
            .background(ColorToken::WindowBackground)
            .border_color(ColorToken::Separator)
            .border_width(1.0)
            .width(180.0)
            .padding(16.0)
            .child(
                Column::new()
                    .gap(10.0)
                    .child(Text::new("Sidebar").text_style(TextRole::Title3))
                    .child(
                        Text::new("A ThemeScope with its own accent.")
                            .text_style(TextRole::Callout)
                            .color(ColorToken::SecondaryLabel)
                            .wrap(),
                    )
                    .child(
                        Surface::new()
                            .background(ColorToken::Accent)
                            .corner_radius(6.0)
                            .padding((12.0, 6.0))
                            .child(Text::new("Accent").color(ColorToken::OnAccent)),
                    )
                    .child(Text::new("Accent text").color(ColorToken::Accent)),
            ),
    )
    .into()
}
