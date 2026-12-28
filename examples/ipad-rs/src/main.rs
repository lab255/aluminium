//! A label, a button, a text input and a scroll view on iPad: the smallest
//! app that shows the UIKit backend draws and reacts.
//!
//! * The count and the greeting are signals; the labels follow them.
//! * The size line reads `use_window_size` and `use_breakpoint`, so rotating
//!   the iPad (or opening the keyboard) changes it.
//! * The rows scroll, and a button in the last one is reachable only by
//!   scrolling. So is the text input below it, which the keyboard must not
//!   cover.
//! * The amount can no longer be edited once the count is 3, also while it
//!   is being edited.
//! * Another window opens above this one.
//!
//! Run in the simulator: examples/ipad-rs/run-simulator.sh

#[cfg(target_os = "ios")]
fn main() -> Result<(), aluminium::AluError> {
    aluminium_mobile::launch(app::app())
}

#[cfg(not(target_os = "ios"))]
fn main() -> Result<(), aluminium::AluError> {
    use aluminium::AppExt;
    app::app().run()
}

mod app {
    use aluminium::components::PageScroll;
    use aluminium::prelude::*;

    /// Enough rows to overflow an iPad in either orientation.
    const ROWS: usize = 60;

    pub fn app() -> App {
        // Fit the whole control row and several list rows on desktop. The iPad fills its scene.
        App::new().window(Window::new("First frame", ui).size(640.0, 640.0))
    }

    fn ui() -> View {
        let count = signal(0i64);
        let name = signal(String::new());
        let amount = signal(0.0);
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
                            )
                            .child(
                                NumberInput::new(0.0, 100.0)
                                    .bind(amount)
                                    .enabled(move || count.get() < 3)
                                    .test_id("amount"),
                            )
                            .child(
                                Text::dynamic(move || format!("Amount: {}", amount.get()))
                                    .test_id("amount-shown"),
                            )
                            .child(
                                Button::new("Open a window")
                                    .test_id("open")
                                    .on_click(open_second),
                            ),
                    )
                    .child(
                        TextInput::new()
                            .placeholder("Your name")
                            // Let the list shrink while the field keeps its height.
                            .flex_shrink(0.0)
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

    fn open_second() {
        open_window(Window::new("Second window", || {
            let window = WindowHandle::current();
            Page::new()
                .child(Text::new("Second window").text_style(TextRole::LargeTitle))
                .child(Button::new("Close").test_id("close").on_click(move || {
                    if let Some(window) = &window {
                        window.close()
                    }
                }))
                .into()
        }));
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
        use aluminium::headless::HeadlessUi;

        #[test]
        fn the_window_mounts() {
            let ui = HeadlessUi::new(super::app());
            let tree = ui.a11y_tree();
            assert!(tree.contains("Count: 0"), "{tree}");
            assert!(tree.contains("Row 60"), "{tree}");
        }
    }
}
