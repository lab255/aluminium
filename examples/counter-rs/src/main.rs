//! The canonical Aluminium example: a counter with reactive text, semantic
//! spacing, and a disabled-state binding — on real native widgets.
//!
//! * `Page` is the window's content root: it fills the window and keeps the
//!   platform's window margin; the `VStack` inside it grows to fill the page
//!   and centres the counter both ways, at any window size.
//! * Spacing and type come from the theme: `Space::Button` between the two
//!   push buttons, `TextRole::LargeTitle` for the count. No numbers.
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

    Page::new()
        .child(
            VStack::new()
                .grow()
                .align(Align::Center)
                .justify(Justify::Center)
                .child(
                    Text::dynamic(move || format!("Count: {}", count.get()))
                        .text_style(TextRole::LargeTitle),
                )
                .child(
                    HStack::new()
                        .spacing(Space::Button)
                        .child(Button::new("−1").on_click(move || count.update(|c| *c -= 1)))
                        .child(Button::new("+1").on_click(move || count.update(|c| *c += 1))),
                )
                .child(
                    Button::new("Reset")
                        .on_click(move || count.set(0))
                        .enabled(move || count.get() != 0),
                ),
        )
        .into()
}
