//! App-bundled fonts on GTK (W6-F1): a registered family is drawn and
//! measured in its own face (fontconfig application fonts, Pango), an
//! unknown one in the system font, and a registration made after mount
//! switches what is on screen.

use crate::harness::Case;
use aluminium_core::fonts::{register_font, FamilyId, FontSource};
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::{
    Figures, FontFamily, FontWeight, HeuristicMeasurer, TextMeasurer, TextStyle, WidgetId,
};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::time::Duration;

pub const CASES: &[Case] = &[
    (
        "fonts_a_registered_family_draws_and_measures_in_its_face",
        a_registered_family_draws_and_measures_in_its_face,
    ),
    (
        "fonts_headless_and_native_agree_on_a_registered_family",
        headless_and_native_agree_on_a_registered_family,
    ),
    (
        "fonts_an_unknown_family_draws_and_measures_as_the_system_font",
        an_unknown_family_draws_and_measures_as_the_system_font,
    ),
    (
        "fonts_registering_after_mount_switches_the_font_and_re_lays_out",
        registering_after_mount_switches_the_font_and_re_lays_out,
    ),
    (
        "fonts_a_variable_face_draws_the_weight_asked_for",
        a_variable_face_draws_the_weight_asked_for,
    ),
    (
        "fonts_tabular_figures_give_digits_one_advance",
        tabular_figures_give_digits_one_advance,
    ),
];

const SETTLE: Duration = Duration::from_millis(300);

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
const TNUM: &[u8] = font!("TypableSansTnum-Regular.ttf");
const VARIABLE: &[u8] = font!("TypableSans[wght,opsz,GRAD].ttf");

/// Typable's capitals and figures run wider than the system font's.
const TEXT: &str = "WAVE 6 BUNDLES TYPABLE 2048";

/// The registry is process-wide: each case registers under a name of its
/// own.
fn family(name: &str, files: &[&[u8]]) -> FontFamily {
    for file in files {
        register_font(name, FontSource::bytes(file)).expect("registers");
    }
    FontFamily::Named(FamilyId::new(name))
}

fn driver(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    driver
}

fn find_text(driver: &GtkTestDriver, text: &str) -> WidgetId {
    driver
        .widgets()
        .into_iter()
        .find(|(id, _)| driver.snapshot(*id).and_then(|s| s.text).as_deref() == Some(text))
        .unwrap_or_else(|| panic!("no widget with text {text:?}"))
        .0
}

fn label(driver: &GtkTestDriver, id: WidgetId) -> gtk4::Label {
    driver
        .native_widget(id)
        .unwrap()
        .downcast::<gtk4::Label>()
        .expect("a label")
}

/// The face Pango drew the label's first run in.
fn drawn_face(label: &gtk4::Label) -> gtk4::pango::FontDescription {
    let layout = label.layout();
    let mut iter = layout.iter();
    let run = iter.run_readonly().expect("a run of text");
    run.item().analysis().font().describe()
}

/// The width GTK needs for the label, which the core's frame should hold.
fn natural_width(label: &gtk4::Label) -> f32 {
    let (_, natural, _, _) = label.measure(gtk4::Orientation::Horizontal, -1);
    natural as f32
}

/// Fontconfig's answer for a name nobody registered: the system face.
fn system_face() -> String {
    let probe = gtk4::Label::new(Some(TEXT));
    drawn_face(&probe)
        .family()
        .map(|f| f.to_string())
        .unwrap_or_default()
}

/// Pango resolves the registered family to the face's own family; the
/// measurer measures in it, and the core's frame holds what GTK draws.
fn a_registered_family_draws_and_measures_in_its_face() {
    let typable = family("Typable Gtk", &[REGULAR, BOLD]);
    let mut driver = driver(App::new().window(Window::new("Fonts", move || {
        Row::new()
            .child(Text::new(TEXT).font_family(typable))
            .child(Text::new("Bold Typable").font_family(typable).bold())
            .into()
    })));
    let id = find_text(&driver, TEXT);
    let regular = drawn_face(&label(&driver, id));
    assert_eq!(regular.family().as_deref(), Some("Typable Sans"));
    let bold = drawn_face(&label(&driver, find_text(&driver, "Bold Typable")));
    assert_eq!(bold.family().as_deref(), Some("Typable Sans"));
    assert_eq!(bold.weight(), gtk4::pango::Weight::Bold);

    let style = |family| TextStyle::new(13.0).family(family);
    let system = driver.measure_text(TEXT, &style(FontFamily::System), None);
    let registered = driver.measure_text(TEXT, &style(typable), None);
    assert!(
        (registered.width - system.width).abs() > 2.0,
        "Typable {registered:?} vs the system font {system:?}: no difference"
    );
    let frame = driver.snapshot(id).unwrap().frame.width;
    let needed = natural_width(&label(&driver, id));
    assert!(
        (frame - needed).abs() <= 1.0,
        "frame {frame}, GTK needs {needed}"
    );
    driver.pump(SETTLE);
}

/// The headless measurer reads the face's advances and GPOS pair kerning;
/// Pango shapes the same face with HarfBuzz. They agree within a point and
/// 1% wide, and a point high.
fn headless_and_native_agree_on_a_registered_family() {
    let typable = family("Typable Gtk Agree", &[REGULAR, BOLD]);
    let driver = driver(App::new().window(Window::new("Agree", move || {
        Text::new(TEXT).font_family(typable).into()
    })));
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
                let pango = driver.measure_text(text, &style, None);
                let tolerance = 1.0f32.max(pango.width * 0.01);
                assert!(
                    (headless.width - pango.width).abs() <= tolerance,
                    "{text:?} at {size} bold {bold}: headless {headless:?}, Pango {pango:?}"
                );
                assert!(
                    (headless.height - pango.height).abs() <= 1.0,
                    "{text:?} at {size} bold {bold}: headless {headless:?}, Pango {pango:?}"
                );
            }
        }
    }
}

/// No error and no change of layout: a family nobody registered is the
/// system font, on screen and to the measurer.
fn an_unknown_family_draws_and_measures_as_the_system_font() {
    let unknown = FontFamily::named("Nobody Registered Gtk Sans");
    let mut driver = driver(App::new().window(Window::new("Fallback", move || {
        Row::new()
            .child(Text::new(TEXT).font_family(unknown))
            .into()
    })));
    let id = find_text(&driver, TEXT);
    let drawn = drawn_face(&label(&driver, id));
    assert_eq!(
        drawn.family().map(|f| f.to_string()).unwrap_or_default(),
        system_face()
    );
    let style = |family| TextStyle::new(13.0).family(family);
    assert_eq!(
        driver.measure_text(TEXT, &style(unknown), None),
        driver.measure_text(TEXT, &style(FontFamily::System), None)
    );
    driver.pump(SETTLE);
}

/// A label in a family registered only after it is on screen: the next
/// batch re-sends its font, and the label is drawn and laid out in it.
fn registering_after_mount_switches_the_font_and_re_lays_out() {
    let late = FontFamily::named("Late Gtk Sans");
    let mut driver = driver(App::new().window(Window::new("Late", move || {
        Row::new().child(Text::new(TEXT).font_family(late)).into()
    })));
    let id = find_text(&driver, TEXT);
    let before = driver.snapshot(id).unwrap().frame.width;
    assert_ne!(
        drawn_face(&label(&driver, id)).family().as_deref(),
        Some("Typable Sans")
    );

    register_font("Late Gtk Sans", FontSource::bytes(REGULAR)).unwrap();
    driver.flush();
    driver.pump(SETTLE);

    assert_eq!(
        drawn_face(&label(&driver, id)).family().as_deref(),
        Some("Typable Sans")
    );
    let after = driver.snapshot(id).unwrap().frame.width;
    assert!(
        (after - before).abs() > 2.0,
        "the frame stayed {before} wide after the registration ({after})"
    );
    let needed = natural_width(&label(&driver, id));
    assert!(
        (after - needed).abs() <= 1.0,
        "frame {after}, GTK needs {needed}"
    );
}

/// A family of one variable font: Pango is asked for the weight on its
/// `wght` axis, and draws wider for heavier.
fn a_variable_face_draws_the_weight_asked_for() {
    let typable = family("Typable Gtk Variable", &[VARIABLE]);
    let mut driver = driver(App::new().window(Window::new("Variable", move || {
        Row::new()
            .child(Text::new(TEXT).font_family(typable).weight(FontWeight(600)))
            .into()
    })));
    let style = |w| TextStyle::new(13.0).weight(FontWeight(w)).family(typable);
    let regular = driver.measure_text(TEXT, &style(400), None).width;
    let semibold = driver.measure_text(TEXT, &style(600), None).width;
    let black = driver.measure_text(TEXT, &style(900), None).width;
    assert!(
        regular < semibold && semibold < black,
        "widths at 400, 600, 900: {regular}, {semibold}, {black}"
    );
    let id = find_text(&driver, TEXT);
    let face = drawn_face(&label(&driver, id));
    assert_eq!(face.family().as_deref(), Some("Typable Sans"));
    let variations = face.variations().map(|v| v.to_string()).unwrap_or_default();
    assert!(variations.contains("wght=600"), "variations {variations:?}");
    driver.pump(SETTLE);
}

/// `Figures::Tabular` keeps a registered family's face and asks it for
/// `tnum`: every digit gets one advance, as the system font's do.
fn tabular_figures_give_digits_one_advance() {
    let typable = family("Typable Gtk Tnum", &[REGULAR, TNUM]);
    let variable = family("Typable Gtk Tnum Var", &[VARIABLE]);
    let mut driver = driver(App::new().window(Window::new("Tabular", move || {
        Row::new()
            .child(
                Text::new("0123456789")
                    .font_family(typable)
                    .figures(Figures::Tabular),
            )
            .into()
    })));
    let id = find_text(&driver, "0123456789");
    let label = label(&driver, id);
    assert_eq!(drawn_face(&label).family().as_deref(), Some("Typable Sans"));
    let features: Vec<String> = label
        .attributes()
        .map(|list| {
            list.attributes()
                .into_iter()
                .filter_map(|a| {
                    a.downcast_ref::<gtk4::pango::AttrFontFeatures>()
                        .map(|f| f.features().to_string())
                })
                .collect()
        })
        .unwrap_or_default();
    assert!(
        features.iter().any(|f| f.contains("tnum")),
        "font features {features:?}"
    );
    // Ten digits, so a difference in advance outgrows rounding.
    let width =
        |style: &TextStyle, digit: &str| driver.measure_text(&digit.repeat(10), style, None).width;
    for (family, weight) in [
        (FontFamily::System, 400),
        (typable, 400),
        (variable, 400),
        (variable, 600),
    ] {
        let proportional = TextStyle::new(13.0)
            .weight(FontWeight(weight))
            .family(family);
        let tabular = proportional.clone().figures(Figures::Tabular);
        for digit in ["1", "2", "3", "4", "5", "6", "7", "8", "9"] {
            assert_eq!(
                width(&tabular, digit),
                width(&tabular, "0"),
                "{family:?} at {weight}: tabular {digit} and 0"
            );
        }
        // The system font of a test machine may tabulate by default.
        if family != FontFamily::System {
            assert!(
                width(&proportional, "1") < width(&proportional, "0"),
                "{family:?} at {weight}: a proportional 1 is narrower than 0"
            );
        }
    }
    // Headless measures the Tnum static; Pango's `tnum` agrees.
    let tabular = TextStyle::new(13.0)
        .family(typable)
        .figures(Figures::Tabular);
    let headless = HeuristicMeasurer
        .measure("1111111111", &tabular, None)
        .width;
    assert!((headless - width(&tabular, "1")).abs() <= 1.0);
    driver.pump(SETTLE);
}
