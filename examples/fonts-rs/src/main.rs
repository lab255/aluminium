//! Fonts bundled with the app (docs/FONTS.md): the interim Typable Sans,
//! registered once and named wherever text should use it.
//!
//! * `App::font` registers each file under the family's name: its four
//!   static weights, and the same four with tabular figures. This example
//!   reads them from the repository; an app that ships would compile them
//!   in, with `FontSource::bytes(include_bytes!("fonts/..."))`, and need
//!   nothing installed.
//! * `FontFamily::named("Typable Sans")` selects the family on a label;
//!   weights pick the nearest face (CSS's rules), and the system font is
//!   one line away for comparison.
//! * `Figures::Tabular` gives every digit one advance, so a changing
//!   number keeps its width: Windows (GDI) draws the family's Tnum static,
//!   macOS and GTK ask the face for OpenType `tnum`.
//! * A family nobody registered draws in the system font, with no error
//!   (a debug build says so once on standard error).
//!
//! The faces are the interim build, not the release: see
//! tests/fonts/typable-sans-interim/README.md, and its OFL.txt for the
//! licence the files are bundled under.
//!
//! Run natively:            cargo run -p fonts-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p fonts-rs

use aluminium::fonts::FontSource;
use aluminium::prelude::*;
use aluminium::Figures;

/// The family the example bundles.
const TYPABLE: &str = "Typable Sans";

/// The interim build's files, read when the app starts: the test kit
/// compiles every example into itself, and should not carry their fonts.
/// The path is from the crate's manifest, so the test kit, a crate as
/// deep, finds them too.
macro_rules! typable {
    ($file:literal) => {
        FontSource::path(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fonts/typable-sans-interim/",
            $file
        ))
    };
}

/// One sentence with capitals, lowercase and figures, in every specimen.
const SAMPLE: &str = "Sphinx of black quartz, judge my vow: 0123456789";

fn main() -> Result<(), aluminium::AluError> {
    app().run()
}

/// The app: its fonts, then its window.
pub fn app() -> App {
    App::new()
        .font(TYPABLE, typable!("TypableSans-Regular.ttf"))
        .font(TYPABLE, typable!("TypableSans-Medium.ttf"))
        .font(TYPABLE, typable!("TypableSans-SemiBold.ttf"))
        .font(TYPABLE, typable!("TypableSans-Bold.ttf"))
        // The same weights with tabular digits, which Windows (GDI) draws
        // for `Figures::Tabular`.
        .font(TYPABLE, typable!("TypableSansTnum-Regular.ttf"))
        .font(TYPABLE, typable!("TypableSansTnum-Medium.ttf"))
        .font(TYPABLE, typable!("TypableSansTnum-SemiBold.ttf"))
        .font(TYPABLE, typable!("TypableSansTnum-Bold.ttf"))
        .window(
            Window::new("Fonts", ui)
                // Window sizes are the app's choice; no token describes
                // them. Wide enough for the sample in both fonts, and tall
                // enough for every section on Windows, where GDI gives the
                // interim Typable 1.6 em lines (docs/FONTS.md).
                .size(560.0, 520.0)
                // As above.
                .min_size(480.0, 400.0),
        )
}

fn ui() -> View {
    let typable = FontFamily::named(TYPABLE);
    let count = signal(1111u32);
    Page::new()
        .child(
            VStack::new()
                .spacing(Space::Group)
                .child(specimen(
                    "The system font",
                    Text::new(SAMPLE).text_style(TextRole::Body),
                ))
                .child(specimen(
                    "Typable Sans, bundled with the app",
                    Text::new(SAMPLE)
                        .text_style(TextRole::Body)
                        .font_family(typable),
                ))
                .child(
                    VStack::new()
                        .spacing(Space::Related)
                        .child(Text::new("Weights").text_style(TextRole::Headline))
                        .child(weight("Regular 400", FontWeight::REGULAR))
                        .child(weight("Medium 500", FontWeight::MEDIUM))
                        .child(weight("Semibold 600", FontWeight::SEMIBOLD))
                        .child(weight("Bold 700", FontWeight::BOLD)),
                )
                .child(specimen(
                    "Tabular figures",
                    HStack::new()
                        .spacing(Space::Button)
                        .align(Align::Center)
                        .child(
                            Text::dynamic(move || format!("{} items", count.get()))
                                .text_style(TextRole::Body)
                                .font_family(typable)
                                .figures(Figures::Tabular),
                        )
                        .child(
                            Button::new("Add 1111").on_click(move || count.update(|c| *c += 1111)),
                        ),
                ))
                .child(specimen(
                    "A family nobody registered falls back",
                    Text::new(SAMPLE)
                        .text_style(TextRole::Body)
                        .font_family(FontFamily::named("Not Installed Sans")),
                )),
        )
        .into()
}

/// A specimen under its heading.
fn specimen(heading: &str, content: impl Into<View>) -> View {
    VStack::new()
        .spacing(Space::Related)
        .child(Text::new(heading).text_style(TextRole::Headline))
        .child(content)
        .into()
}

/// A line of Typable at `weight`.
fn weight(label: &str, weight: FontWeight) -> View {
    Text::new(format!("{label}: {SAMPLE}"))
        .text_style(TextRole::Body)
        .font_family(FontFamily::named(TYPABLE))
        .weight(weight)
        .into()
}
