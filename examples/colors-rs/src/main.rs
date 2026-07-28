//! An RGB color mixer built on sliders:
//!
//! * `Slider::bind` — three channels two-way bound to `f64` signals.
//! * `memo` — the shown color is *derived*: rounding and the optional
//!   web-safe snap happen in a memo, never by writing back to the sliders.
//! * `Dyn` — the swatch rebuilds to recolor (`Text::color` is a
//!   creation-time prop); the hex/rgb labels are dynamic-prop `Text`s.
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
    App::new()
        .window(
            Window::new("Color Mixer", ui)
                .size(460.0, 400.0)
                .min_size(360.0, 320.0),
        )
        .run()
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

/// The swatch body: a few lines of full-block glyphs. Block characters
/// render in the label's text color, so coloring the label paints a patch.
fn swatch_text() -> String {
    let line = "█".repeat(18);
    [line.as_str(); 4].join("\n")
}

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

    Column::new()
        .padding(16.0)
        .gap(10.0)
        .child(channel_row("R", red))
        .child(channel_row("G", green))
        .child(channel_row("B", blue))
        // The swatch. `Text::color` is a creation-time prop, so the block
        // text sits in a `Dyn` and is rebuilt whenever the mixed color
        // changes; the two labels under it only change their text, so
        // plain dynamic props suffice.
        .child(
            Column::new()
                .gap(2.0)
                .align(Align::Center)
                .child(Dyn::new(move || {
                    let (r, g, b) = channels.get();
                    Text::new(swatch_text())
                        .color(Rgba::rgb(r, g, b))
                        .align_text(TextAlign::Center)
                        .into()
                }))
                .child(Text::dynamic(move || hex.get()).font_size(22.0).bold())
                .child(
                    Text::dynamic(move || {
                        let (r, g, b) = channels.get();
                        format!("rgb({r}, {g}, {b})")
                    })
                    .color(Rgba::rgb(130, 130, 130)),
                ),
        )
        .child(Spacer::new())
        // Presets: each button writes all three channels inside `batch`, so
        // sliders, value labels, and swatch update in one notification.
        .child({
            let mut row = Row::new().gap(8.0).justify(Justify::Center);
            for (name, r, g, b) in PRESETS {
                row = row.child(Button::new(name).on_click(move || {
                    batch(|| {
                        red.set(r);
                        green.set(g);
                        blue.set(b);
                    })
                }));
            }
            row
        })
        .child(
            Row::new()
                .gap(8.0)
                .align(Align::Center)
                .child(Checkbox::new("Web safe").bind(web_safe))
                .child(
                    Text::new("snaps the mix to multiples of 51").color(Rgba::rgb(130, 130, 130)),
                ),
        )
        .into()
}

/// One channel row: bold letter, slider bound to the raw signal, and a
/// fixed-width live value so the row doesn't jitter as digits change.
fn channel_row(label: &str, chan: Signal<f64>) -> View {
    Row::new()
        .gap(10.0)
        .align(Align::Center)
        .child(Text::new(label).bold().width(16.0))
        .child(Slider::new(0.0, 255.0).bind(chan).grow())
        .child(
            Text::dynamic(move || format!("{}", chan.get().round() as i64))
                .width(34.0)
                .align_text(TextAlign::End),
        )
        .into()
}
