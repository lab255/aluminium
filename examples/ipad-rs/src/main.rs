//! A label, a button, a text input and a scroll view on iPad: the smallest
//! app that shows the UIKit backend draws and reacts.
//!
//! * The count and the greeting are signals; the labels follow them.
//! * The size line reads `use_window_size` and `use_breakpoint`, so rotating
//!   the iPad (or opening the keyboard) changes it.
//! * The rows scroll, and a button in the last one is reachable only by
//!   scrolling. So is the text input below it, which the keyboard must not
//!   cover.
//!
//! Run in the simulator: examples/ipad-rs/run-simulator.sh

#[cfg(target_os = "ios")]
fn main() {
    aluminium_mobile::launch(app::app())
}

#[cfg(not(target_os = "ios"))]
fn main() {
    eprintln!("ipad-rs runs on iOS: see examples/ipad-rs/run-simulator.sh");
}

#[cfg(any(target_os = "ios", test))]
mod app {
    use aluminium_core::components::PageScroll;
    use aluminium_core::prelude::*;

    /// Enough rows to overflow an iPad in either orientation.
    const ROWS: usize = 60;

    pub fn app() -> App {
        App::new().window(Window::new("First frame", ui))
    }

    fn ui() -> View {
        let count = signal(0i64);
        let name = signal(String::new());
        let size = use_window_size();
        let breakpoint = use_breakpoint();
        Page::new()
            // The rows scroll, not the page.
            .scroll(PageScroll::Never)
            .child(
                VStack::new()
                    .grow()
                    .spacing(Space::Group)
                    .child(Text::new("Aluminium on iPad").text_style(TextRole::LargeTitle))
                    .child(
                        Text::dynamic(move || {
                            let size = size.get();
                            let class = breakpoint.get();
                            format!("Window {} x {}, {class:?}", size.width, size.height)
                        })
                        .test_id("size"),
                    )
                    .child(
                        HStack::new()
                            .spacing(Space::Button)
                            .child(
                                Button::new("Add one")
                                    .test_id("add")
                                    .on_click(move || count.update(|c| *c += 1)),
                            )
                            .child(
                                Text::dynamic(move || format!("Count: {}", count.get()))
                                    .test_id("count"),
                            ),
                    )
                    .child(
                        TextInput::new()
                            .placeholder("Your name")
                            .bind(name)
                            .test_id("name"),
                    )
                    .child(
                        Text::dynamic(move || {
                            let name = name.get();
                            if name.is_empty() {
                                "Type a name above.".to_string()
                            } else {
                                format!("Hello, {name}.")
                            }
                        })
                        .test_id("greeting"),
                    )
                    .child(Scroll::new(rows(count)).grow().test_id("rows")),
            )
            .into()
    }

    fn rows(count: Signal<i64>) -> View {
        let note = signal(String::new());
        let mut stack = VStack::new().spacing(Space::Group);
        for n in 1..=ROWS {
            stack = stack.child(Text::new(format!("Row {n}")));
        }
        stack
            .child(
                Button::new("Reset the count")
                    .test_id("reset")
                    .on_click(move || count.set(0)),
            )
            .child(
                TextInput::new()
                    .placeholder("Last field")
                    .bind(note)
                    .test_id("last"),
            )
            .into()
    }

    #[cfg(test)]
    mod tests {
        use aluminium_core::headless::HeadlessUi;

        #[test]
        fn the_window_mounts() {
            let ui = HeadlessUi::new(super::app());
            let tree = ui.a11y_tree();
            assert!(tree.contains("Count: 0"), "{tree}");
            assert!(tree.contains("Row 60"), "{tree}");
        }
    }
}
