//! The Aluminium widget gallery — every widget kind in one window, plus a
//! responsive-layout demo. This doubles as the manual QA app: if a backend
//! renders this correctly and every control responds, the backend works.
//!
//! What to try:
//!
//! * **Resize the window.** Below 600 pt wide the three sections stack in a
//!   `Column`; wider, they sit side by side in a `Row`. The switch is a
//!   [`Dyn`] over [`use_breakpoint`], so it happens exactly at the
//!   breakpoint — not on every resize pixel — and all control state
//!   (slider, checkbox, input) survives the rebuild.
//! * Drag the slider and watch the label track it live.
//! * Toggle the checkbox to enable the "Continue" button.
//! * Type in the input; press Enter to bump the submit counter.
//!
//! Run natively:            cargo run -p gallery-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p gallery-rs

use aluminium::prelude::*;

/// A paragraph long enough to demonstrate word wrap at any window width.
const LONG_TEXT: &str = "Labels can opt into word wrap with .wrap(): this \
paragraph re-flows to fit whatever width the layout gives it, and the row \
of sections below reflows around it. Native text, native wrapping — the \
core only computes the frame.";

fn main() -> Result<(), aluminium::AluError> {
    App::new()
        .window(
            Window::new("Aluminium Gallery", ui)
                .size(760.0, 560.0)
                .min_size(320.0, 400.0),
        )
        .run()
}

fn ui() -> View {
    // Reactive window metrics. `use_breakpoint()` is a memo over the window
    // size: dependents re-run only when the breakpoint actually changes.
    let size = use_window_size();
    let bp = use_breakpoint();

    // Shared state, created once in the window scope. It lives *outside*
    // the responsive `Dyn` below, so switching between Row and Column
    // layouts rebuilds widgets but keeps every value.
    let clicks = signal(0u32);
    let level = signal(35.0f64);
    let agreed = signal(false);
    let name = signal(String::new());
    let submits = signal(0u32);

    Column::new()
        .padding(16.0)
        .gap(12.0)
        // Header with a live readout of the window size and breakpoint.
        .child(
            Row::new()
                .gap(8.0)
                .align(Align::Center)
                .child(Text::new("Aluminium gallery").font_size(22.0).bold())
                .child(Spacer::new())
                .child(
                    Text::dynamic(move || {
                        let s = size.get();
                        format!("{:.0} × {:.0} pt · {:?}", s.width, s.height, bp.get())
                    })
                    .color(Rgba::rgb(130, 130, 130)),
                ),
        )
        .child(
            Text::new(
                "Resize the window: sections sit side by side when there is \
                 room and stack vertically below 600 pt.",
            )
            .wrap()
            .color(Rgba::rgb(130, 130, 130)),
        )
        // The responsive body. The scroll viewport stays put; only the
        // arrangement inside it rebuilds when the breakpoint flips.
        .child(Scroll::new(Dyn::new(move || {
            if bp.get() == Breakpoint::Compact {
                Column::new()
                    .gap(20.0)
                    .padding((0.0, 8.0))
                    .child(text_section())
                    .child(controls_section(clicks, level, agreed))
                    .child(input_section(name, submits))
                    .into()
            } else {
                Row::new()
                    .gap(20.0)
                    .padding((0.0, 8.0))
                    .align(Align::Start)
                    .child(text_section().grow())
                    .child(controls_section(clicks, level, agreed).grow())
                    .child(input_section(name, submits).grow())
                    .into()
            }
        })))
        .into()
}

/// Static text styling: sizes, weight, color, wrapping, and alignment.
fn text_section() -> Column {
    section("Text")
        .child(Text::new("Plain label"))
        .child(Text::new("Larger and bold").font_size(17.0).bold())
        .child(Text::new("Colored").color(Rgba::rgb(0, 122, 255)))
        .child(Text::new(LONG_TEXT).wrap())
        .child(Text::new("Centered within its box").align_text(TextAlign::Center))
}

/// Buttons, checkbox, and the slider-with-live-label demo.
fn controls_section(clicks: Signal<u32>, level: Signal<f64>, agreed: Signal<bool>) -> Column {
    section("Controls")
        .child(
            Row::new()
                .gap(8.0)
                .align(Align::Center)
                .child(Button::new("Click me").on_click(move || clicks.update(|c| *c += 1)))
                .child(Text::dynamic(move || format!("{} clicks", clicks.get()))),
        )
        // The checkbox drives the button's enabled() binding; clicking
        // "Continue" un-checks it again, disabling itself.
        .child(Checkbox::new("I have read the fine print").bind(agreed))
        .child(
            Button::new("Continue")
                .enabled(move || agreed.get())
                .on_click(move || agreed.set(false)),
        )
        .child(Spacer::fixed(4.0))
        // A slider bound to a live value label: both read the same signal.
        .child(Text::dynamic(move || {
            format!("Level: {:.0} %", level.get())
        }))
        .child(Slider::new(0.0, 100.0).bind(level))
}

/// Text input: two-way binding, placeholder, submit, and a clear button.
fn input_section(name: Signal<String>, submits: Signal<u32>) -> Column {
    section("Input")
        .child(
            TextInput::new()
                .placeholder("Type your name…")
                .bind(name)
                .on_submit(move || submits.update(|n| *n += 1)),
        )
        .child(Text::dynamic(move || {
            name.with(|n| {
                if n.is_empty() {
                    "Hello, stranger.".to_string()
                } else {
                    format!("Hello, {n}!")
                }
            })
        }))
        .child(Text::dynamic(move || {
            format!("Enter pressed {} time(s)", submits.get())
        }))
        .child(Spacer::fixed(4.0))
        .child(
            Button::new("Clear")
                .on_click(move || name.set(String::new()))
                .enabled(move || name.with(|n| !n.is_empty())),
        )
}

/// A titled section column, shared by the three sections above.
fn section(title: &str) -> Column {
    Column::new()
        .gap(10.0)
        .child(Text::new(title).font_size(15.0).bold())
}
