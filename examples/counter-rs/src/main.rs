//! The canonical Aluminium example: a counter with reactive text, spacing,
//! and a disabled-state binding — on real native widgets.
//!
//! Run natively:            cargo run -p counter-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p counter-rs

use aluminium::prelude::*;

fn main() -> Result<(), aluminium::AluError> {
    App::new()
        .window(Window::new("Counter", ui).size(320.0, 220.0))
        .run()
}

fn ui() -> View {
    let count = signal(0i64);

    Column::new()
        .padding(20.0)
        .gap(12.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .child(
            Text::dynamic(move || format!("Count: {}", count.get()))
                .font_size(28.0)
                .bold(),
        )
        .child(
            Row::new()
                .gap(8.0)
                .child(Button::new("−1").on_click(move || count.update(|c| *c -= 1)))
                .child(Button::new("+1").on_click(move || count.update(|c| *c += 1))),
        )
        .child(
            Button::new("Reset")
                .on_click(move || count.set(0))
                .enabled(move || count.get() != 0),
        )
        .into()
}
