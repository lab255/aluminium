//! The classic 7GUIs temperature converter — two fields, bidirectional:
//!
//! * `TextInput::bind` + `on_input` — each field is two-way bound to its own
//!   string signal; the handler converts and writes the *other* field.
//! * No update loop by construction: conversion runs only on user edits
//!   (`on_input` fires for keystrokes, never for programmatic sets), so
//!   there is no effect watching both signals to chase its own tail.
//! * `show(...)` — a hint that mounts while one field holds unparseable text.
//! * `batch(...)` — preset buttons set both fields in one notification pass.
//!
//! Run natively:            cargo run -p temperature-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p temperature-rs

use aluminium::prelude::*;

/// Which input currently holds text that doesn't parse as a number.
#[derive(Clone, Copy, PartialEq)]
enum Field {
    Celsius,
    Fahrenheit,
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Field::Celsius => "Celsius",
            Field::Fahrenheit => "Fahrenheit",
        }
    }
    fn other(self) -> Field {
        match self {
            Field::Celsius => Field::Fahrenheit,
            Field::Fahrenheit => Field::Celsius,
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
    App::new()
        .window(
            Window::new("Temperature", ui)
                .size(440.0, 180.0)
                .min_size(320.0, 140.0),
        )
        .run()
}

fn ui() -> View {
    // ---- State --------------------------------------------------------
    // Each field owns its text. Deliberately *not* derived from one shared
    // number: 7GUIs semantics keep whatever the user typed, and a failed
    // parse must leave the other field untouched.
    let celsius = signal(String::new());
    let fahrenheit = signal(String::new());
    let invalid = signal(None::<Field>);

    // One edit handler serves both directions. `bind` writes the edited
    // field's signal first, then this runs with the new text: on success we
    // overwrite only the OTHER signal (its input re-renders through the
    // binding; programmatic sets never re-fire on_input, so no loop), on
    // failure the other field simply keeps its previous value.
    let edit = move |field: Field, text: String| match parse_temp(&text) {
        Some(v) => {
            let converted = match field {
                Field::Celsius => c_to_f(v),
                Field::Fahrenheit => (v - 32.0) * 5.0 / 9.0,
            };
            match field.other() {
                Field::Celsius => celsius.set(format_temp(converted)),
                Field::Fahrenheit => fahrenheit.set(format_temp(converted)),
            }
            invalid.set(None);
        }
        None => invalid.set(Some(field)),
    };

    // Presets write both fields (and clear the hint) in one batch, so
    // subscribers see a single consistent update.
    let preset = move |c: f64| {
        batch(|| {
            celsius.set(format_temp(c));
            fahrenheit.set(format_temp(c_to_f(c)));
            invalid.set(None);
        });
    };

    Column::new()
        .padding(16.0)
        .gap(12.0)
        .child(Text::new("Temperature converter").font_size(22.0).bold())
        // The converter row, straight from the 7GUIs spec.
        .child(
            Row::new()
                .gap(8.0)
                .align(Align::Center)
                .child(
                    TextInput::new()
                        .bind(celsius)
                        .on_input(move |text| edit(Field::Celsius, text))
                        .grow(),
                )
                .child(Text::new("Celsius ="))
                .child(
                    TextInput::new()
                        .bind(fahrenheit)
                        .on_input(move |text| edit(Field::Fahrenheit, text))
                        .grow(),
                )
                .child(Text::new("Fahrenheit")),
        )
        // Presets: 98.6 °F is body temperature (37 °C); −40 is where the
        // scales cross.
        .child(
            Row::new()
                .gap(8.0)
                .child(Button::new("0 °C").on_click(move || preset(0.0)))
                .child(Button::new("100 °C").on_click(move || preset(100.0)))
                .child(Button::new("98.6 °F").on_click(move || preset(37.0)))
                .child(Button::new("-40°").on_click(move || preset(-40.0))),
        )
        // The hint mounts only while a field is unparseable and names it.
        .child(show(
            move || invalid.get().is_some(),
            move || {
                Text::dynamic(move || match invalid.get() {
                    Some(f) => format!(
                        "{} doesn't parse as a number — {} keeps its last value.",
                        f.label(),
                        f.other().label()
                    ),
                    None => String::new(),
                })
                .color(Rgba::rgb(178, 108, 0))
                .wrap()
                .into()
            },
        ))
        .into()
}
