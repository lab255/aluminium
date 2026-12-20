//! Apps the native tests drive.

use aluminium_core::prelude::*;
use aluminium_core::{use_appearance, use_appearance_setter, Appearance};
use std::cell::Cell;
use std::rc::Rc;

/// The gallery's committed test image.
pub fn gradient_path() -> String {
    format!(
        "{}/../../examples/gallery-rs/assets/gradient.png",
        env!("CARGO_MANIFEST_DIR")
    )
}

const LONG_TEXT: &str = "Labels can opt into word wrap with .wrap(): this \
paragraph re-flows to fit whatever width the layout gives it, and the row of \
sections below reflows around it.";

/// Every widget kind, nested the way the gallery (`examples/gallery-rs`)
/// nests them: rows inside a scroll view, a surface with children, images
/// in each fit, wrapping and aligned labels, and every control.
pub fn gallery() -> App {
    App::new().window(
        Window::new("Gallery", || {
            let clicks = signal(0u32);
            let level = signal(35.0f64);
            let agreed = signal(false);
            let name = signal(String::new());
            let notes = signal(String::new());
            let busy = signal(true);
            let fruit = signal(1usize);
            let advanced = signal(true);
            let shirt = signal(0usize);
            let qty = signal(1.5f64);
            let password = signal(String::new());
            let hovered = signal(false);
            Column::new()
                .padding(16.0)
                .gap(12.0)
                .child(
                    Row::new()
                        .gap(8.0)
                        .align(Align::Center)
                        .child(Text::new("Aluminium gallery").font_size(22.0).bold())
                        .child(Spacer::new())
                        .child(Text::new("760 × 560").color(Rgba::rgb(130, 130, 130))),
                )
                .child(
                    Scroll::new(
                        Column::new()
                            .gap(20.0)
                            .padding((0.0, 8.0))
                            .child(
                                Row::new()
                                    .gap(20.0)
                                    .align(Align::Start)
                                    .child(
                                        Column::new()
                                            .gap(8.0)
                                            .grow()
                                            .child(Text::new("Text").font_size(17.0).bold())
                                            .child(Text::new("Plain label"))
                                            .child(
                                                Text::new("Colored").color(Rgba::rgb(0, 122, 255)),
                                            )
                                            .child(Text::new(LONG_TEXT).wrap())
                                            .child(
                                                Text::new("Centered").align_text(TextAlign::Center),
                                            )
                                            .child(
                                                Text::new("Monospace 0123")
                                                    .font_family(FontFamily::Mono),
                                            ),
                                    )
                                    .child(
                                        Column::new()
                                            .gap(8.0)
                                            .grow()
                                            .child(
                                                Row::new()
                                                    .gap(8.0)
                                                    .align(Align::Center)
                                                    .child(Button::new("Click me").on_click(
                                                        move || clicks.update(|c| *c += 1),
                                                    ))
                                                    .child(Text::dynamic(move || {
                                                        format!("{} clicks", clicks.get())
                                                    })),
                                            )
                                            .child(
                                                Checkbox::new("I have read the fine print")
                                                    .bind(agreed),
                                            )
                                            .child(
                                                Button::new("Continue")
                                                    .enabled(move || agreed.get()),
                                            )
                                            .child(Slider::new(0.0, 100.0).bind(level)),
                                    )
                                    .child(
                                        Column::new()
                                            .gap(8.0)
                                            .grow()
                                            .child(
                                                TextInput::new()
                                                    .placeholder("Type your name…")
                                                    .bind(name),
                                            )
                                            .child(TextArea::new().bind(notes)),
                                    ),
                            )
                            .child(
                                Row::new()
                                    .gap(20.0)
                                    .align(Align::Start)
                                    .child(
                                        Column::new()
                                            .gap(8.0)
                                            .grow()
                                            .child(
                                                ProgressBar::new()
                                                    .value(move || level.get() / 100.0),
                                            )
                                            .child(
                                                ProgressBar::new()
                                                    .indeterminate(move || busy.get()),
                                            )
                                            .child(
                                                Select::new([
                                                    "Apple",
                                                    "Banana",
                                                    "Cherry",
                                                    "Dragonfruit",
                                                ])
                                                .bind(fruit),
                                            )
                                            .child(Divider::new())
                                            .child(
                                                Row::new()
                                                    .gap(8.0)
                                                    .align(Align::Center)
                                                    .child(Switch::new().bind(advanced))
                                                    .child(Text::new("Advanced options")),
                                            )
                                            .child(
                                                RadioGroup::new(["Small", "Medium", "Large"])
                                                    .bind(shirt),
                                            )
                                            .child(NumberInput::new(0.0, 10.0).step(0.5).bind(qty)),
                                    )
                                    .child(Divider::new())
                                    .child(
                                        Row::new()
                                            .gap(8.0)
                                            .child(
                                                Image::new(gradient_path())
                                                    .fit(ImageFit::Contain)
                                                    .width(80.0)
                                                    .height(60.0),
                                            )
                                            .child(
                                                Image::new(gradient_path())
                                                    .fit(ImageFit::Cover)
                                                    .width(80.0)
                                                    .height(60.0),
                                            )
                                            .child(
                                                Image::new(gradient_path())
                                                    .fit(ImageFit::Stretch)
                                                    .width(80.0)
                                                    .height(60.0),
                                            ),
                                    ),
                            )
                            .child(
                                Surface::new()
                                    .material(Some(Material::Glass))
                                    .background(Rgba::new(0, 122, 255, 45))
                                    .border_color(Rgba::new(0, 0, 0, 90))
                                    .border_width(1.0)
                                    .corner_radius(14.0)
                                    .padding(14.0)
                                    .gap(8.0)
                                    .on_hover(move |value| hovered.set(value))
                                    .on_click(move || clicks.update(|c| *c += 1))
                                    .child(Text::new("Glass & appearance").font_size(15.0).bold())
                                    .child(
                                        SecureInput::new()
                                            .placeholder("Secure input")
                                            .bind(password),
                                    ),
                            ),
                    )
                    .grow(),
                )
                .into()
        })
        .size(760.0, 560.0)
        .min_size(320.0, 400.0),
    )
}

/// The scripted form: one of every input, each echoed by a label.
pub fn form() -> App {
    App::new().window(
        Window::new("Form", || {
            let name = signal(String::new());
            let password = signal(String::new());
            let agreed = signal(false);
            let submits = signal(0u32);
            let level = signal(25.0f64);
            let fruit = signal(0usize);
            let size = signal(1usize);
            let notify = signal(false);
            let qty = signal(2.0f64);
            let notes = signal(String::new());
            Column::new()
                .padding(12.0)
                .gap(8.0)
                .child(Text::new("Sign up").font_size(17.0).bold())
                .child(
                    TextInput::new()
                        .placeholder("Name")
                        .bind(name)
                        .on_submit(move || submits.update(|s| *s += 1)),
                )
                .child(SecureInput::new().placeholder("Password").bind(password))
                .child(Text::dynamic(move || format!("Hello, {}", name.get())))
                .child(Text::dynamic(move || {
                    format!("{} characters", password.get().len())
                }))
                .child(Checkbox::new("I agree").bind(agreed))
                .child(
                    Button::new("Submit")
                        .enabled(move || agreed.get())
                        .on_click(move || submits.update(|s| *s += 1)),
                )
                .child(Text::dynamic(move || {
                    format!("Submitted {} times", submits.get())
                }))
                .child(Slider::new(0.0, 100.0).bind(level))
                .child(Text::dynamic(move || format!("Level {:.0}", level.get())))
                .child(Select::new(["Apple", "Banana", "Cherry"]).bind(fruit))
                .child(RadioGroup::new(["Small", "Medium", "Large"]).bind(size))
                .child(Switch::new().bind(notify))
                .child(NumberInput::new(0.0, 10.0).step(0.5).bind(qty))
                .child(TextArea::new().bind(notes))
                .child(Text::dynamic(move || {
                    format!(
                        "fruit {} size {} qty {} notify {} notes {}",
                        fruit.get(),
                        size.get(),
                        qty.get(),
                        notify.get(),
                        notes.get().len()
                    )
                }))
                .into()
        })
        .size(480.0, 760.0),
    )
}

/// Labels and text controls at known font sizes.
pub fn fonts() -> App {
    App::new().window(Window::new("Fonts", || {
        Column::new()
            .padding(8.0)
            .gap(4.0)
            .child(Text::new("Default size"))
            .child(Text::new("Explicit 13").font_size(13.0))
            .child(Text::new("Title 22").font_size(22.0))
            .child(Text::new("Bold 13").bold())
            .child(Text::new("Mono 13").font_family(FontFamily::Mono))
            .child(Button::new("Button default"))
            .child(Checkbox::new("Checkbox 15").font_size(15.0))
            .child(RadioGroup::new(["Radio default", "Second"]))
            .child(Select::new(["Select default", "Other"]))
            .into()
    }))
}

/// A clickable, hoverable surface with a border and a child.
pub fn surface() -> App {
    App::new().window(Window::new("Surface", || {
        let clicks = signal(0u32);
        let hovered = signal(false);
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .background(Rgba::new(0, 0, 0, 30))
                    .border_color(Rgba::rgb(200, 0, 0))
                    .border_width(4.0)
                    .corner_radius(8.0)
                    .padding(10.0)
                    .on_click(move || clicks.update(|c| *c += 1))
                    .on_hover(move |h| hovered.set(h))
                    .child(Text::dynamic(move || format!("clicks {}", clicks.get())))
                    .child(Text::dynamic(move || format!("hovered {}", hovered.get()))),
            )
            .into()
    }))
}

/// A label stacked over a button, both at the start of one column.
pub fn label_over_button() -> App {
    App::new().window(Window::new("Edge", || {
        VStack::new()
            .align(Align::Start)
            .child(Text::new("Name"))
            .child(Button::new("Save"))
            .into()
    }))
}

/// A window with a fixed appearance override.
pub fn dark_window() -> App {
    App::new()
        .window(Window::new("Dark", || Text::new("dark").into()).appearance(WindowAppearance::Dark))
}

/// One plain window.
pub fn plain() -> App {
    App::new().window(Window::new("Plain", || {
        Column::new().padding(8.0).child(Text::new("plain")).into()
    }))
}

/// A button that opens a file panel and shows the result.
pub fn file_dialog() -> App {
    App::new().window(file_dialog_window())
}

/// [`file_dialog`]'s window, then a second, plain window that keeps the app
/// running when the first closes.
pub fn file_dialog_two_windows() -> App {
    App::new()
        .window(file_dialog_window())
        .window(Window::new("Other", || Text::new("other").into()))
}

fn file_dialog_window() -> Window {
    Window::new("Files", || {
        let result = signal(String::from("none"));
        Column::new()
            .padding(8.0)
            .gap(8.0)
            .child(Button::new("Open…").on_click(move || {
                open_file_dialog(
                    FileDialogOptions::new("Pick a picture").allowed_extensions([".png", "jpg"]),
                    move |path| {
                        result.set(match path {
                            Some(path) => path.display().to_string(),
                            None => "cancelled".into(),
                        })
                    },
                )
            }))
            .child(Text::dynamic(move || format!("result {}", result.get())))
            .into()
    })
}

/// A hoverable surface filling a large window, so it sits under Xvfb's
/// initial pointer (the screen centre); a label shows the hover state, and
/// the window's `on_cleanup` counts into `cleanups`.
pub fn hover_cleanup(cleanups: Rc<Cell<u32>>) -> App {
    App::new().window(
        Window::new("Hover", move || {
            let cleanups = cleanups.clone();
            on_cleanup(move || cleanups.set(cleanups.get() + 1));
            let hovered = signal(false);
            Column::new()
                .grow()
                .child(
                    Surface::new()
                        .grow()
                        .background(Rgba::new(0, 0, 0, 30))
                        .on_hover(move |h| hovered.set(h))
                        .child(Text::dynamic(move || format!("hovered {}", hovered.get()))),
                )
                .into()
        })
        .size(1000.0, 700.0),
    )
}

/// Two windows. Window 1 answers a dark system with a light override from
/// an effect; window 2 shows the appearance it was told.
pub fn reactive_override() -> App {
    App::new()
        .window(Window::new("Overrides", || {
            let appearance = use_appearance();
            let set = use_appearance_setter();
            effect(move || {
                if appearance() == Appearance::Dark {
                    set(WindowAppearance::Light);
                }
            });
            Text::new("window 1").into()
        }))
        .window(Window::new("Follows", || {
            let appearance = use_appearance();
            Text::dynamic(move || format!("window 2 {:?}", appearance())).into()
        }))
}

/// Two number inputs: a fine one (step 1e-7) and a coarse one (step 0.01)
/// holding a value with more decimals than its step shows.
pub fn precise_numbers() -> App {
    App::new().window(Window::new("Numbers", || {
        let fine = signal(0.0f64);
        let coarse = signal(0.123456789f64);
        Column::new()
            .padding(8.0)
            .gap(8.0)
            .child(NumberInput::new(0.0, 1.0).step(0.0000001).bind(fine))
            .child(NumberInput::new(0.0, 1.0).step(0.01).bind(coarse))
            .into()
    }))
}

/// Every interactive kind, disabled.
pub fn disabled_controls() -> App {
    App::new().window(
        Window::new("Disabled", || {
            let off = || false;
            Column::new()
                .padding(8.0)
                .gap(8.0)
                .child(Button::new("Button").enabled(off).on_click(|| {}))
                .child(Checkbox::new("Check").enabled(off))
                .child(TextInput::new().enabled(off))
                .child(SecureInput::new().enabled(off))
                .child(Slider::new(0.0, 10.0).enabled(off))
                .child(Select::new(["A", "B"]).enabled(off))
                .child(RadioGroup::new(["A", "B"]).enabled(off))
                .child(Switch::new().enabled(off))
                .child(NumberInput::new(0.0, 10.0).step(1.0).enabled(off))
                .child(TextArea::new().enabled(off))
                .into()
        })
        .size(400.0, 700.0),
    )
}

/// A typed value, then a number input's range and step.
pub type NumberCase = (f64, f64, f64, f64);

/// The number-input parity table (shared with WS-5A's Win32 test, plus
/// the step-0.5 and step-1e-7 cases).
pub const NUMBER_CASES: [NumberCase; 12] = [
    (0.25, 0.25, 0.75, 1.0),
    (0.75, 0.25, 0.75, 1.0),
    (0.5, 0.25, 0.75, 1.0),
    (1_000_000_000.25, 0.0, 2e9, 1.0),
    (0.2, 0.0, 10.0, 0.1),
    (0.000_000_000_5, 0.0, 1.0, 0.000_000_000_1),
    (2.555, 0.0, 10.0, 0.01),
    (7.25, 0.0, 10.0, 0.5),
    (0.1234567, 0.0, 1.0, 0.0000001),
    (-3.0, -5.0, 5.0, 2.5),
    (12.0, 0.0, 10.0, 1.0),
    (-1.0, 0.0, 10.0, 0.5),
];

/// One number input per [`NUMBER_CASES`] row.
pub fn number_cases() -> App {
    App::new().window(
        Window::new("Number cases", || {
            Column::new()
                .gap(4.0)
                .children(
                    NUMBER_CASES.iter().map(|&(_, min, max, step)| {
                        View::from(NumberInput::new(min, max).step(step))
                    }),
                )
                .into()
        })
        .size(400.0, 700.0),
    )
}

/// One window whose report handler, once `armed`, answers every appearance
/// report by requesting the opposite override, `flips` times in all; the
/// last value it requested is kept in `last`.
pub fn flipping_override(
    flips: u32,
    armed: Rc<Cell<bool>>,
    last: Rc<Cell<Option<WindowAppearance>>>,
) -> App {
    App::new().window(Window::new("Flips", move || {
        let appearance = use_appearance();
        let set = use_appearance_setter();
        let done = Rc::new(Cell::new(0u32));
        let armed = armed.clone();
        let last = last.clone();
        effect(move || {
            let now = appearance();
            if !armed.get() || done.get() >= flips {
                return;
            }
            done.set(done.get() + 1);
            let wanted = if now == Appearance::Dark {
                WindowAppearance::Light
            } else {
                WindowAppearance::Dark
            };
            last.set(Some(wanted));
            set(wanted);
        });
        Text::new("flips").into()
    }))
}
