//! An RGB color mixer built on sliders:
//!
//! * `Slider::bind` — three channels two-way bound to `f64` signals.
//! * `memo` — the shown color is *derived*: rounding and the optional
//!   web-safe snap happen in a memo, never by writing back to the sliders.
//! * `Surface::dynamic_background` — the swatch is a native surface whose
//!   fill follows the memo; it and the hex/rgb labels are patched in place,
//!   never rebuilt.
//! * `batch` — preset buttons set all three channels in one notification.
//!
//! Run natively:            cargo run -p colors-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p colors-rs

use aluminium::prelude::*;

/// Named preset colors for the one-click swatch buttons.
const PRESETS: [(&str, f64, f64, f64); 6] = [
    ("Coral", 255.0, 127.0, 80.0),
    ("Mint", 62.0, 180.0, 137.0),
    ("Sky", 135.0, 206.0, 235.0),
    ("Sun", 255.0, 196.0, 0.0),
    ("Plum", 142.0, 69.0, 133.0),
    ("Slate", 112.0, 128.0, 144.0),
];

fn main() -> Result<(), aluminium::AluError> {
    app().run()
}

/// The app `main` runs. Public so the layout tests (`tests/layout.rs`)
/// can build exactly this app headlessly.
pub fn app() -> App {
    App::new().window(
        Window::new("Color Mixer", ui)
            .size(460.0, 440.0)
            // The narrowest and shortest window that fits the six presets
            // in one row and every group inside the page's margins, with
            // the tallest platform's controls (GTK's; `tests/native_fit.rs`).
            .min_size(440.0, 410.0),
    )
}

/// Round a raw slider position to a displayable channel, optionally snapped
/// to the web-safe palette (multiples of 51). Plain math, kept out of the
/// view code.
fn to_channel(raw: f64, web_safe: bool) -> u8 {
    let c = raw.round().clamp(0.0, 255.0) as u8;
    if web_safe {
        ((c as f64 / 51.0).round() as u8) * 51
    } else {
        c
    }
}

/// The swatch's height. No token describes a colour sample's size: it is
/// sized to read as a patch of colour, not to align with a control.
const SWATCH_HEIGHT: f32 = 72.0;

fn ui() -> View {
    // ---- State --------------------------------------------------------
    // The sliders own their exact positions; everything shown below them
    // is derived. The starting values spell a pleasant blue (#3A7BD5).
    let red = signal(58.0f64);
    let green = signal(123.0f64);
    let blue = signal(213.0f64);
    let web_safe = signal(false);

    // ---- Derived values -----------------------------------------------
    // The web-safe snap happens HERE, in the memo, not by writing back to
    // the channel signals: check the box and the swatch snaps while the
    // sliders keep their positions; uncheck and the exact mix returns.
    let channels = memo(move || {
        let snap = web_safe.get();
        (
            to_channel(red.get(), snap),
            to_channel(green.get(), snap),
            to_channel(blue.get(), snap),
        )
    });
    let hex = memo(move || {
        let (r, g, b) = channels.get();
        format!("#{r:02X}{g:02X}{b:02X}")
    });

    // Three groups: the sliders, the swatch, and the presets at the bottom.
    Page::new()
        .spacing(Space::Group)
        .child(
            VStack::new()
                .child(channel_row("R", red))
                .child(channel_row("G", green))
                .child(channel_row("B", blue)),
        )
        // The swatch: a surface filled with the mixed colour, with the hex
        // and rgb readouts under it. Only props change as the mix changes.
        .child(
            VStack::new()
                .spacing(Space::Related)
                .align(Align::Center)
                .child(
                    Surface::new()
                        .dynamic_background(move || {
                            let (r, g, b) = channels.get();
                            Rgba::rgb(r, g, b)
                        })
                        // The border and radius are read once from the
                        // theme: this window never switches themes.
                        .border_color(ColorToken::Separator)
                        .border_width(use_theme().with(|t| t.metrics.border_width))
                        .corner_radius(use_theme().with(|t| t.metrics.radius.large))
                        .align_self(Align::Stretch)
                        .height(SWATCH_HEIGHT),
                )
                .child(Text::dynamic(move || hex.get()).text_style(TextRole::Title2))
                .child(
                    Text::dynamic(move || {
                        let (r, g, b) = channels.get();
                        format!("rgb({r}, {g}, {b})")
                    })
                    .color(ColorToken::SecondaryLabel),
                ),
        )
        .child(Spacer::new())
        // Presets: each button writes all three channels inside `batch`, so
        // sliders, value labels, and swatch update in one notification.
        .child(presets(red, green, blue, web_safe))
        .into()
}

/// The bottom group: one button per preset, and the web-safe checkbox.
fn presets(
    red: Signal<f64>,
    green: Signal<f64>,
    blue: Signal<f64>,
    web_safe: Signal<bool>,
) -> View {
    VStack::new()
        .child(
            HStack::new()
                .spacing(Space::Button)
                .justify(Justify::Center)
                .children(PRESETS.map(|(name, r, g, b)| {
                    Button::new(name).on_click(move || {
                        batch(|| {
                            red.set(r);
                            green.set(g);
                            blue.set(b);
                        })
                    })
                })),
        )
        .child(
            HStack::new()
                .child(Checkbox::new("Web safe").bind(web_safe))
                .child(
                    Text::new("snaps the mix to multiples of 51").color(ColorToken::SecondaryLabel),
                ),
        )
        .into()
}

/// One channel row: the channel's letter, a slider bound to the raw
/// signal, and a fixed-width live value so the row doesn't jitter as digits
/// change. The two widths are text columns sized for one letter and for
/// "255"; no token describes a column that fits given text.
fn channel_row(label: &str, chan: Signal<f64>) -> View {
    HStack::new()
        .child(Text::new(label).text_style(TextRole::Headline).width(16.0))
        .child(Slider::new(0.0, 255.0).bind(chan).grow())
        .child(
            Text::dynamic(move || format!("{}", chan.get().round() as i64))
                .width(34.0)
                .align_text(TextAlign::End),
        )
        .into()
}
