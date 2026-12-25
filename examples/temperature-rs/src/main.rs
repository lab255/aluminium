//! The classic 7GUIs temperature converter — two fields, bidirectional:
//!
//! * `TextInput::bind` + `on_input` — each field is two-way bound to its own
//!   string signal; the handler converts and writes the *other* field.
//! * No update loop by construction: conversion runs only on user edits
//!   (`on_input` fires for keystrokes, never for programmatic sets), so
//!   there is no effect watching both signals to chase its own tail.
//! * `Form` with `FormStyle::Columns` — the two fields share a label
//!   column, on their labels' baselines; spacing comes from the theme.
//! * `Field::error_with` — while one field holds unparseable text, the form
//!   shows why under it, in the danger colour, and tells assistive
//!   technology.
//! * `batch(...)` — preset buttons set both fields in one notification pass.
//!
//! Run natively:            cargo run -p temperature-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p temperature-rs

use aluminium::prelude::*;

/// Which scale's input currently holds text that doesn't parse as a number.
#[derive(Clone, Copy, PartialEq)]
enum Scale {
    Celsius,
    Fahrenheit,
}

impl Scale {
    fn label(self) -> &'static str {
        match self {
            Scale::Celsius => "Celsius",
            Scale::Fahrenheit => "Fahrenheit",
        }
    }
    fn other(self) -> Scale {
        match self {
            Scale::Celsius => Scale::Fahrenheit,
            Scale::Fahrenheit => Scale::Celsius,
        }
    }
}

// ---- Conversion helpers (plain functions, no UI) --------------------------

fn c_to_f(c: f64) -> f64 {
    c * 9.0 / 5.0 + 32.0
}

/// Lenient numeric parse: trims whitespace, rejects empty/NaN/infinite input.
fn parse_temp(text: &str) -> Option<f64> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Round to 1 decimal for display; drop a trailing ".0" so presets read
/// "100", not "100.0".
fn format_temp(v: f64) -> String {
    let s = format!("{v:.1}");
    let s = s.strip_suffix(".0").unwrap_or(&s);
    if s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

fn main() -> Result<(), aluminium::AluError> {
    app().run()
}

/// The app `main` runs. Public so tests can build exactly this app
/// headlessly.
pub fn app() -> App {
    App::new().window(
        Window::new("Temperature", ui)
            // Window sizes are the app's choice; no token describes
            // them. The minimum width is the default: any narrower and
            // the label column (at most 40% of the form) is narrower
            // than "Fahrenheit" at 200% text, which cannot wrap (on
            // Windows' margin; GNOME's needs 412, macOS's 428). It fits
            // both fields and the four presets on every platform.
            .size(440.0, 220.0)
            // As above.
            .min_size(440.0, 200.0),
    )
}

fn ui() -> View {
    // ---- State --------------------------------------------------------
    // Each field owns its text. Deliberately *not* derived from one shared
    // number: 7GUIs semantics keep whatever the user typed, and a failed
    // parse must leave the other field untouched.
    let celsius = signal(String::new());
    let fahrenheit = signal(String::new());
    let invalid = signal(None::<Scale>);

    // One edit handler serves both directions. `bind` writes the edited
    // field's signal first, then this runs with the new text: on success we
    // overwrite only the OTHER signal (its input re-renders through the
    // binding; programmatic sets never re-fire on_input, so no loop), on
    // failure the other field simply keeps its previous value.
    let edit = move |field: Scale, text: String| match parse_temp(&text) {
        Some(v) => {
            let converted = match field {
                Scale::Celsius => c_to_f(v),
                Scale::Fahrenheit => (v - 32.0) * 5.0 / 9.0,
            };
            match field.other() {
                Scale::Celsius => celsius.set(format_temp(converted)),
                Scale::Fahrenheit => fahrenheit.set(format_temp(converted)),
            }
            invalid.set(None);
        }
        // An empty field is not an error: it is waiting for input.
        None if text.trim().is_empty() => invalid.set(None),
        None => invalid.set(Some(field)),
    };

    // Presets write both fields (and clear the error) in one batch, so
    // subscribers see a single consistent update.
    let preset = move |c: f64| {
        batch(|| {
            celsius.set(format_temp(c));
            fahrenheit.set(format_temp(c_to_f(c)));
            invalid.set(None);
        });
    };

    // The error a field shows while its text doesn't parse; the form puts
    // it under the field, in the danger colour, and in its accessible
    // description.
    let error = move |field: Scale| {
        move || {
            (invalid.get() == Some(field)).then(|| {
                format!(
                    "Not a number. {} keeps its last value.",
                    field.other().label()
                )
            })
        }
    };

    // The window's title names the app, so the page starts with the form:
    // two fields in a label column, whose labels share one edge and whose
    // fields share another, on each label's baseline.
    Page::new()
        .spacing(Space::Group)
        .child(
            Form::new()
                .style(aluminium::theme::FormStyle::Columns)
                .field(
                    Field::new(Scale::Celsius.label(), move || {
                        TextInput::new()
                            .placeholder("°C")
                            .bind(celsius)
                            .on_input(move |text| edit(Scale::Celsius, text))
                    })
                    .error_with(error(Scale::Celsius)),
                )
                .field(
                    Field::new(Scale::Fahrenheit.label(), move || {
                        TextInput::new()
                            .placeholder("°F")
                            .bind(fahrenheit)
                            .on_input(move |text| edit(Scale::Fahrenheit, text))
                    })
                    .error_with(error(Scale::Fahrenheit)),
                ),
        )
        // Presets: 98.6 °F is body temperature (37 °C); −40 is where the
        // scales cross.
        .child(
            HStack::new()
                .spacing(Space::Button)
                .justify(Justify::End)
                .child(Button::new("0 °C").on_click(move || preset(0.0)))
                .child(Button::new("100 °C").on_click(move || preset(100.0)))
                .child(Button::new("98.6 °F").on_click(move || preset(37.0)))
                .child(Button::new("−40°").on_click(move || preset(-40.0))),
        )
        .into()
}
