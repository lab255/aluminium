//! An RGB color mixer built on sliders:
//!
//! * `Form` — the three channels and the web-safe switch are fields of a
//!   form, beside the swatch; the idiom decides how the rows look (grouped
//!   rows on macOS, cards on Windows, a boxed list on GNOME).
//! * `Slider::bind` — three channels two-way bound to `f64` signals.
//! * `memo` — the shown color is *derived*: rounding and the optional
//!   web-safe snap happen in a memo, never by writing back to the sliders.
//! * `Surface::dynamic_background` — the swatch is a native surface whose
//!   fill follows the memo; it and the hex/rgb labels are patched in place,
//!   never rebuilt.
//! * `Segmented` — the presets, plus "Custom", which is selected whenever
//!   the mix matches no preset and brings back the last mix you made
//!   yourself. Choosing a preset sets all three channels in one `batch`.
//!
//! Run natively:            cargo run -p colors-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p colors-rs

use aluminium::prelude::*;

/// Named preset colors, one segment each.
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
            // Window sizes are the app's choice; no token describes them.
            .size(560.0, 360.0)
            // The narrowest and shortest window that fits the seven
            // segments in one row and the form beside the swatch inside
            // the page's margins, with the tallest platform's controls
            // (GNOME's; `tests/native_fit.rs`).
            .min_size(520.0, 330.0),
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

/// The swatch's width. No token describes a colour sample's size: it is
/// sized to read as a patch of colour beside the form, not to align with a
/// control. Its height is the form's.
const SWATCH_WIDTH: f32 = 160.0;

/// The segment that stands for the mix the user made.
const CUSTOM: usize = PRESETS.len();

fn ui() -> View {
    // ---- State --------------------------------------------------------
    // The sliders own their exact positions; everything shown beside them
    // is derived. The starting values spell a pleasant blue (#3A7BD5),
    // which is also the first custom mix.
    let red = signal(58.0f64);
    let green = signal(123.0f64);
    let blue = signal(213.0f64);
    let custom = signal((58.0f64, 123.0f64, 213.0f64));
    let web_safe = signal(false);

    // ---- Derived values -----------------------------------------------
    // The web-safe snap happens HERE, in the memo, not by writing back to
    // the channel signals: turn it on and the swatch snaps while the
    // sliders keep their positions; turn it off and the exact mix returns.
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
    // The preset the sliders spell, or Custom.
    let preset = memo(move || {
        let mix = (red.get(), green.get(), blue.get());
        PRESETS
            .iter()
            .position(|&(_, r, g, b)| (r, g, b) == mix)
            .unwrap_or(CUSTOM)
    });

    // ---- Actions ------------------------------------------------------
    // Dragging a slider makes the mix the user's own: remember it, so the
    // Custom segment can bring it back after trying a preset.
    let remember = move |_: f64| {
        custom.set((
            red.get_untracked(),
            green.get_untracked(),
            blue.get_untracked(),
        ))
    };
    // Choosing a segment writes all three channels inside `batch`, so the
    // sliders, values and swatch update in one notification.
    let choose = move |index: usize| {
        let (r, g, b) = match PRESETS.get(index) {
            Some(&(_, r, g, b)) => (r, g, b),
            None => custom.get_untracked(),
        };
        batch(|| {
            red.set(r);
            green.set(g);
            blue.set(b);
        })
    };

    let channel = move |label: &'static str, value: Signal<f64>| {
        Field::new(label, move || {
            Slider::new(0.0, 255.0)
                .bind(value)
                .on_change(remember)
                .grow()
        })
    };

    Page::new()
        .spacing(Space::Group)
        // The form and swatch take the page's spare height, so a taller
        // window shows a larger swatch rather than an empty band.
        .child(
            HStack::new()
                .grow()
                .spacing(Space::Group)
                .align(Align::Stretch)
                .child(
                    VStack::new().grow().child(
                        Form::new()
                            .field(channel("Red", red))
                            .field(channel("Green", green))
                            .field(channel("Blue", blue))
                            .field(
                                Field::toggle("Web safe", web_safe)
                                    .help("Snaps each channel to a multiple of 51."),
                            ),
                    ),
                )
                .child(swatch(channels, hex)),
        )
        // The presets span the page: a segmented control grows along a
        // row, so it sits in one.
        .child(
            HStack::new().child(
                aluminium::controls::Segmented::new(PRESETS.iter().map(|p| p.0).chain(["Custom"]))
                    .selected(move || preset.get())
                    .on_select(choose)
                    .a11y_label("Preset")
                    .grow(),
            ),
        )
        .into()
}

/// The swatch: a surface filled with the mixed colour, with the hex and
/// rgb readouts under it. Only props change as the mix changes.
fn swatch(channels: Memo<(u8, u8, u8)>, hex: Memo<String>) -> View {
    // The border and radius are read once from the theme: this window
    // never switches themes.
    let (border, radius) = use_theme().with(|t| (t.metrics.border_width, t.metrics.radius.large));
    let column = VStack::new()
        .grow()
        .spacing(Space::Related)
        .align(Align::Center)
        .child(
            Surface::new()
                .dynamic_background(move || {
                    let (r, g, b) = channels.get();
                    // The swatch is the mixed colour itself, not a token.
                    Rgba::rgb(r, g, b)
                })
                .border_color(ColorToken::Separator)
                .border_width(border)
                .corner_radius(radius)
                .a11y_label("Swatch")
                .align_self(Align::Stretch)
                .grow(),
        )
        .child(Text::dynamic(move || hex.get()).text_style(TextRole::Title2))
        .child(
            Text::dynamic(move || {
                let (r, g, b) = channels.get();
                format!("rgb({r}, {g}, {b})")
            })
            .color(ColorToken::SecondaryLabel),
        );
    // A raw column, because a stack has no width of its own.
    Column::new().width(SWATCH_WIDTH).child(column).into()
}
