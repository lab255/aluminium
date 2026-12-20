//! App-bundled fonts on AppKit (W6-F1): a registered family is drawn and
//! measured in its own face, an unknown one in the system font, and a
//! registration made after mount switches what is on screen.

use aluminium_core::fonts::{register_font, FamilyId, FontSource};
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::{Figures, FontFamily, FontWeight, HeuristicMeasurer, TextMeasurer, TextStyle};
use aluminium_macos::MacTextMeasurer;

use objc2::rc::Retained;
use objc2_app_kit::{NSFont, NSFontVariationAttribute, NSTextField};
use objc2_foundation::NSNumber;

use super::common::{driver, find_text, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "fonts::a_registered_family_draws_and_measures_in_its_face",
        a_registered_family_draws_and_measures_in_its_face,
    ),
    (
        "fonts::headless_and_native_agree_on_a_registered_family",
        headless_and_native_agree_on_a_registered_family,
    ),
    (
        "fonts::an_unknown_family_draws_and_measures_as_the_system_font",
        an_unknown_family_draws_and_measures_as_the_system_font,
    ),
    (
        "fonts::registering_after_mount_switches_the_font_and_re_lays_out",
        registering_after_mount_switches_the_font_and_re_lays_out,
    ),
    (
        "fonts::a_variable_face_draws_the_weight_asked_for",
        a_variable_face_draws_the_weight_asked_for,
    ),
    (
        "fonts::tabular_figures_keep_the_face_and_tabulate_the_system_font",
        tabular_figures_keep_the_face_and_tabulate_the_system_font,
    ),
];

macro_rules! font {
    ($file:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fonts/typable-sans-interim/",
            $file
        ))
    };
}

const REGULAR: &[u8] = font!("TypableSans-Regular.ttf");
const BOLD: &[u8] = font!("TypableSans-Bold.ttf");
const VARIABLE: &[u8] = font!("TypableSans[wght,opsz,GRAD].ttf");

/// Typable's capitals and figures run wider than the system font's, so
/// this measures differently in the two (a lowercase run of narrow letters
/// can come out the same to the point).
const TEXT: &str = "WAVE 6 BUNDLES TYPABLE 2048";

/// The registry is process-wide: each test registers under a name of its
/// own.
fn family(name: &str, files: &[&[u8]]) -> FontFamily {
    for file in files {
        register_font(name, FontSource::bytes(file)).expect("registers");
    }
    FontFamily::Named(FamilyId::new(name))
}

fn label_font(driver: &aluminium_macos::MacosTestDriver, text: &str) -> Retained<NSFont> {
    let field: Retained<NSTextField> = driver
        .view(find_text(driver, text))
        .unwrap()
        .downcast()
        .unwrap();
    field.font().expect("a label has a font")
}

fn width(family: FontFamily, text: &str) -> f32 {
    MacTextMeasurer::new()
        .measure(text, &TextStyle::new(13.0).family(family), None)
        .width
}

/// Bridged to the CTFont it is, a registered face reports its own family
/// and PostScript names; the measurer measures with that same font.
fn a_registered_family_draws_and_measures_in_its_face() {
    let typable = family("Typable Mac", &[REGULAR, BOLD]);
    let mut driver = driver(App::new().window(Window::new("Fonts", move || {
        Row::new()
            .child(Text::new(TEXT).font_family(typable))
            .child(Text::new("Bold Typable").font_family(typable).bold())
            .into()
    })));
    let font = label_font(&driver, TEXT);
    assert_eq!(font.familyName().unwrap().to_string(), "Typable Sans");
    assert_eq!(font.fontName().to_string(), "TypableSans-Regular");
    assert_eq!(font.pointSize(), 13.0);
    let bold = label_font(&driver, "Bold Typable");
    assert_eq!(bold.fontName().to_string(), "TypableSans-Bold");

    let system = width(FontFamily::System, TEXT);
    let registered = width(typable, TEXT);
    assert!(
        (registered - system).abs() > 2.0,
        "Typable {registered} vs the system font {system}: no difference"
    );
    // The frame the core gave the label holds the text AppKit draws in
    // that font, to the point.
    let id = find_text(&driver, TEXT);
    let field: Retained<NSTextField> = driver.view(id).unwrap().downcast().unwrap();
    let needed = field.cell().unwrap().cellSize().width as f32;
    let frame = driver.snapshot(id).unwrap().frame.width;
    assert!(
        (frame - needed).abs() <= 1.0,
        "frame {frame}, the cell needs {needed}"
    );
    driver.pump(SETTLE);
}

/// The headless measurer reads the face's advances and GPOS pair kerning;
/// Core Text shapes the same face. They agree within a point and 1%.
fn headless_and_native_agree_on_a_registered_family() {
    let typable = family("Typable Agree", &[REGULAR, BOLD]);
    let native = MacTextMeasurer::new();
    for size in [11.0, 13.0, 17.0, 28.0] {
        for text in [
            TEXT,
            "AVATAR Toyota WAVE",
            "Typable Sans 0123456789",
            "The quick brown fox jumps over the lazy dog.",
        ] {
            for bold in [false, true] {
                let style = TextStyle::new(size).bold(bold).family(typable);
                let headless = HeuristicMeasurer.measure(text, &style, None);
                let appkit = native.measure(text, &style, None);
                let tolerance = 1.0f32.max(appkit.width * 0.01);
                assert!(
                    (headless.width - appkit.width).abs() <= tolerance,
                    "{text:?} at {size} bold {bold}: headless {headless:?}, AppKit {appkit:?}"
                );
                assert!(
                    (headless.height - appkit.height).abs() <= 1.0,
                    "{text:?} at {size} bold {bold}: headless {headless:?}, AppKit {appkit:?}"
                );
            }
        }
    }
}

/// No error and no change of layout: a family nobody registered is the
/// system font, on screen and to the measurer.
fn an_unknown_family_draws_and_measures_as_the_system_font() {
    let unknown = FontFamily::named("Nobody Registered Mac Sans");
    let mut driver = driver(App::new().window(Window::new("Fallback", move || {
        Row::new()
            .child(Text::new(TEXT).font_family(unknown))
            .into()
    })));
    let font = label_font(&driver, TEXT);
    let system = NSFont::systemFontOfSize(13.0);
    assert_eq!(font.fontName(), system.fontName());
    assert_eq!(width(unknown, TEXT), width(FontFamily::System, TEXT));
    driver.pump(SETTLE);
}

/// A label in a family registered only after it is on screen: the next
/// batch re-sends its font and its new width.
fn registering_after_mount_switches_the_font_and_re_lays_out() {
    let late = FontFamily::named("Late Mac Sans");
    let mut driver = driver(App::new().window(Window::new("Late", move || {
        Row::new().child(Text::new(TEXT).font_family(late)).into()
    })));
    let id = find_text(&driver, TEXT);
    let before = driver.snapshot(id).unwrap().frame.width;
    let system = NSFont::systemFontOfSize(13.0);
    assert_eq!(label_font(&driver, TEXT).fontName(), system.fontName());

    register_font("Late Mac Sans", FontSource::bytes(REGULAR)).unwrap();
    let batch = driver.core().flush();
    driver.apply(batch);
    driver.pump(SETTLE);

    let font = label_font(&driver, TEXT);
    assert_eq!(font.fontName().to_string(), "TypableSans-Regular");
    let after = driver.snapshot(id).unwrap().frame.width;
    assert!(
        (after - before).abs() > 2.0,
        "the frame stayed {before} wide after the registration ({after})"
    );
    let field: Retained<NSTextField> = driver.view(id).unwrap().downcast().unwrap();
    let needed = field.cell().unwrap().cellSize().width as f32;
    assert!(
        (after - needed).abs() <= 1.0,
        "frame {after}, needed {needed}"
    );
}

/// A family of one variable font: Core Text draws the weight asked for on
/// its `wght` axis, and wider for heavier.
fn a_variable_face_draws_the_weight_asked_for() {
    let typable = family("Typable Variable Mac", &[VARIABLE]);
    let style = |w| TextStyle::new(13.0).weight(FontWeight(w)).family(typable);
    let native = MacTextMeasurer::new();
    let regular = native.measure(TEXT, &style(400), None).width;
    let semibold = native.measure(TEXT, &style(600), None).width;
    let black = native.measure(TEXT, &style(900), None).width;
    assert!(
        regular < semibold && semibold < black,
        "widths at 400, 600, 900: {regular}, {semibold}, {black}"
    );
    let mut driver = driver(App::new().window(Window::new("Variable", move || {
        Row::new()
            .child(Text::new(TEXT).font_family(typable).weight(FontWeight(600)))
            .into()
    })));
    let font = label_font(&driver, TEXT);
    driver.pump(SETTLE);
    let attributes = font.fontDescriptor().fontAttributes();
    // SAFETY: AppKit's attribute-name constant.
    let variations = attributes
        .objectForKey(unsafe { NSFontVariationAttribute })
        .expect("a variation dictionary");
    let variations: Retained<objc2_foundation::NSDictionary<NSNumber, NSNumber>> =
        unsafe { Retained::cast_unchecked(variations) };
    let wght = variations
        .objectForKey(&NSNumber::new_u32(u32::from_be_bytes(*b"wght")))
        .expect("a wght value");
    assert!(
        (wght.doubleValue() - 600.0).abs() < 0.5,
        "wght {}",
        wght.doubleValue()
    );
}

/// `Figures::Tabular` keeps a registered family's face (asking it for
/// `tnum`, which the interim Typable build lacks: its digits do not change
/// yet, README) and draws the system font's tabular digits for the system
/// family.
fn tabular_figures_keep_the_face_and_tabulate_the_system_font() {
    let typable = family("Typable Tnum Mac", &[REGULAR]);
    let mut driver = driver(App::new().window(Window::new("Tabular", move || {
        Row::new()
            .child(
                Text::new("0123456789")
                    .font_family(typable)
                    .figures(Figures::Tabular),
            )
            .into()
    })));
    let font = label_font(&driver, "0123456789");
    driver.pump(SETTLE);
    // The registered face draws. Core Text keeps a feature setting only
    // when the face has the feature, and the interim build has no `tnum`
    // yet, so it cannot be read back here: `fonts::tests` checks that the
    // setting is asked for.
    assert_eq!(font.fontName().to_string(), "TypableSans-Regular");
    let native = MacTextMeasurer::new();
    let tabular = TextStyle::new(13.0).figures(Figures::Tabular);
    assert_eq!(
        native.measure("1111", &tabular, None).width,
        native.measure("0000", &tabular, None).width,
        "the system font's tabular digits"
    );
    let proportional = TextStyle::new(13.0);
    assert_ne!(
        native.measure("1111", &proportional, None).width,
        native.measure("0000", &proportional, None).width
    );
}
