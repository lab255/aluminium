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
        "fonts_headless_and_native_agree_on_a_variable_family",
        headless_and_native_agree_on_a_variable_family,
    ),
    (
        "fonts_a_replaced_face_is_drawn_no_more",
        a_replaced_face_is_drawn_no_more,
    ),
    (
        "fonts_a_weight_the_family_lacks_is_not_emboldened",
        a_weight_the_family_lacks_is_not_emboldened,
    ),
    (
        "fonts_the_bytes_registered_are_drawn_whatever_becomes_of_the_file",
        the_bytes_registered_are_drawn_whatever_becomes_of_the_file,
    ),
    (
        "fonts_tabular_figures_give_digits_one_advance",
        tabular_figures_give_digits_one_advance,
    ),
    (
        "fonts_a_kerned_pair_measures_narrower_than_its_glyphs",
        a_kerned_pair_measures_narrower_than_its_glyphs,
    ),
    (
        "fonts_bold_draws_and_measures_wider_than_regular",
        bold_draws_and_measures_wider_than_regular,
    ),
    (
        "fonts_generated_cmaps_measure_alike_headless_and_pango",
        generated_cmaps_measure_alike_headless_and_pango,
    ),
    (
        "fonts_a_face_survives_the_apps_own_font_refresh",
        a_face_survives_the_apps_own_font_refresh,
    ),
    (
        "fonts_a_face_survives_a_refresh_on_a_second_font_map",
        a_face_survives_a_refresh_on_a_second_font_map,
    ),
    (
        "fonts_copies_go_with_their_process",
        copies_go_with_their_process,
    ),
];

const SETTLE: Duration = Duration::from_millis(300);

macro_rules! font {
    ($file:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fonts/typable-sans-0.301/",
            $file
        ))
    };
}

const REGULAR: &[u8] = font!("TypableSans-Regular.ttf");
const BOLD: &[u8] = font!("TypableSans-Bold.ttf");
const TNUM: &[u8] = font!("TypableSansTnum-Regular.ttf");
const VARIABLE: &[u8] = font!("TypableSans[wght,opsz,GRAD].ttf");

/// The same file with one table renamed out of reach, as if it had none.
fn without(font: &[u8], tag: &[u8; 4]) -> Vec<u8> {
    let mut font = font.to_vec();
    let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
    let record = (0..count)
        .map(|i| 12 + i * 16)
        .find(|&at| &font[at..at + 4] == tag)
        .expect("the table");
    font[record..record + 4].copy_from_slice(b"none");
    font
}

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

/// Whether the label is drawn in a face the app registered: each has a
/// fontconfig family of its own, made from the name in the file.
fn is_typable(label: &gtk4::Label) -> bool {
    drawn_face(label)
        .family()
        .is_some_and(|f| f.starts_with("Typable Sans (app font "))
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
    let regular = label(&driver, id);
    assert!(is_typable(&regular), "{:?}", drawn_face(&regular));
    let bold = label(&driver, find_text(&driver, "Bold Typable"));
    assert!(is_typable(&bold), "{:?}", drawn_face(&bold));
    assert_eq!(drawn_face(&bold).weight(), gtk4::pango::Weight::Bold);
    assert_ne!(drawn_face(&bold).family(), drawn_face(&regular).family());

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
    assert!(!is_typable(&label(&driver, id)));

    register_font("Late Gtk Sans", FontSource::bytes(REGULAR)).unwrap();
    driver.flush();
    driver.pump(SETTLE);

    assert!(is_typable(&label(&driver, id)));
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
    assert!(is_typable(&label(&driver, id)));
    let face = drawn_face(&label(&driver, id));
    let variations = face.variations().map(|v| v.to_string()).unwrap_or_default();
    assert!(variations.contains("wght=600"), "variations {variations:?}");
    // Core Text sets the optical size by itself; Pango has to be told.
    assert!(variations.contains("opsz=13"), "variations {variations:?}");
    driver.pump(SETTLE);
}

/// The headless measurer interpolates a variable face's advances and
/// kerning at the weight and optical size Pango draws.
fn headless_and_native_agree_on_a_variable_family() {
    let typable = family("Typable Gtk Variable Agree", &[VARIABLE]);
    let driver = driver(App::new().window(Window::new("Agree", move || {
        Text::new(TEXT).font_family(typable).into()
    })));
    for size in [11.0, 13.0, 17.0, 28.0] {
        for weight in [100, 400, 600, 900] {
            for text in [
                TEXT,
                "AVATAR Toyota WAVE",
                "Typable Sans 0123456789",
                // Kerned by pair sets, where the others are by classes.
                "TřTřTřTřTřTřTřTřTřTřTřTř",
                "474747474747474747474747",
            ] {
                let style = TextStyle::new(size)
                    .weight(FontWeight(weight))
                    .family(typable);
                let headless = HeuristicMeasurer.measure(text, &style, None);
                let pango = driver.measure_text(text, &style, None);
                let tolerance = 1.0f32.max(pango.width * 0.01);
                assert!(
                    (headless.width - pango.width).abs() <= tolerance
                        && (headless.height - pango.height).abs() <= 1.0,
                    "{text:?} at {size}, weight {weight}: headless {headless:?}, Pango {pango:?}"
                );
            }
        }
    }
}

/// `font` with `usWeightClass` 400: another file for the regular slot.
fn as_regular(font: &[u8]) -> Vec<u8> {
    let mut font = font.to_vec();
    let be = |at: usize, n: usize| font[at..at + n].iter().fold(0, |v, &b| v << 8 | b as usize);
    let os2 = (0..be(4, 2))
        .map(|i| 12 + i * 16)
        .find(|&at| &font[at..at + 4] == b"OS/2")
        .map(|at| be(at + 8, 4))
        .expect("an OS/2 table");
    font[os2 + 4..os2 + 6].copy_from_slice(&400u16.to_be_bytes());
    font
}

/// Another file for the same slot: the label on screen switches to it, and
/// the other family, loaded before, is still drawn.
fn a_replaced_face_is_drawn_no_more() {
    let swapped = family("Typable Gtk Swapped", &[REGULAR]);
    let other = family("Typable Gtk Bystander", &[REGULAR]);
    let mut driver = driver(App::new().window(Window::new("Swapped", move || {
        Row::new()
            .child(Text::new(TEXT).font_family(swapped))
            .child(Text::new("Bystander").font_family(other))
            .into()
    })));
    let id = find_text(&driver, TEXT);
    let bystander = find_text(&driver, "Bystander");
    let (before, first) = (
        driver.snapshot(id).unwrap().frame.width,
        drawn_face(&label(&driver, id)),
    );
    register_font("Typable Gtk Swapped", FontSource::bytes(as_regular(BOLD))).unwrap();
    driver.flush();
    driver.pump(SETTLE);
    let now = label(&driver, id);
    assert!(is_typable(&now), "{:?}", drawn_face(&now));
    assert_ne!(drawn_face(&now).family(), first.family());
    let after = driver.snapshot(id).unwrap().frame.width;
    assert!(after > before + 2.0, "{before} wide, then {after}");
    let needed = natural_width(&now);
    assert!((after - needed).abs() <= 1.0, "{after}, needs {needed}");
    assert!(is_typable(&label(&driver, bystander)));
}

/// Black text in a family whose heaviest face is regular is drawn in that
/// face as it is: Pango adds no weight of its own, which headless would
/// not measure and Core Text does not add.
fn a_weight_the_family_lacks_is_not_emboldened() {
    let typable = family("Typable Gtk Light Only", &[REGULAR]);
    let mut driver = driver(App::new().window(Window::new("Weights", move || {
        Row::new()
            .child(Text::new(TEXT).font_family(typable).weight(FontWeight(900)))
            .into()
    })));
    let label = label(&driver, find_text(&driver, TEXT));
    assert!(is_typable(&label));
    assert_eq!(
        drawn_face(&label).weight(),
        gtk4::pango::Weight::Normal,
        "the face's own weight is asked for"
    );
    driver.pump(SETTLE);
}

/// The registry checked one set of bytes; what is drawn is those, though
/// the app's file has been changed by the time the family is first drawn.
fn the_bytes_registered_are_drawn_whatever_becomes_of_the_file() {
    let file = std::env::temp_dir().join(format!("alu-moving-{}.ttf", std::process::id()));
    std::fs::write(&file, REGULAR).unwrap();
    register_font("Typable Gtk Moving", FontSource::path(&file)).unwrap();
    std::fs::write(&file, BOLD).unwrap();
    let moving = FontFamily::named("Typable Gtk Moving");
    let fixed = family("Typable Gtk Fixed", &[REGULAR]);
    let mut driver = driver(App::new().window(Window::new("Moving", move || {
        Row::new().child(Text::new(TEXT).font_family(moving)).into()
    })));
    let id = find_text(&driver, TEXT);
    assert!(is_typable(&label(&driver, id)));
    let style = |family| TextStyle::new(28.0).family(family);
    assert_eq!(
        driver.measure_text(TEXT, &style(moving), None),
        driver.measure_text(TEXT, &style(fixed), None)
    );
    driver.pump(SETTLE);
    let _ = std::fs::remove_file(&file);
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
    assert!(is_typable(&label));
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
    // Headless applies `tnum` too.
    let tabular = TextStyle::new(13.0)
        .family(typable)
        .figures(Figures::Tabular);
    let headless = HeuristicMeasurer
        .measure("1111111111", &tabular, None)
        .width;
    assert!((headless - width(&tabular, "1")).abs() <= 1.0);
    driver.pump(SETTLE);
}

/// Pairs Typable 0.301 kerns by 1.4 to 2.2 pt at 28 pt, so by 3.6 to
/// 5.6 pt at 72.
const KERNED: [&str; 4] = ["AV", "To", "LT", "P."];

/// Pango (HarfBuzz) applies the face's GPOS kerning: a kerned pair is
/// narrower than its two glyphs apart. The same face without GPOS is the
/// control: its glyphs are as wide, and the pair is not narrower.
fn a_kerned_pair_measures_narrower_than_its_glyphs() {
    let kerned = family("Typable Gtk Kerned", &[REGULAR]);
    let unkerned = family("Typable Gtk Unkerned", &[&without(REGULAR, b"GPOS")]);
    let mut driver = driver(App::new().window(Window::new("Kerning", move || {
        Row::new()
            .child(Text::new("AVATAR").font_family(kerned).font_size(72.0))
            .into()
    })));
    let width = |family, text: &str| {
        driver
            .measure_text(text, &TextStyle::new(72.0).family(family), None)
            .width
    };
    for pair in KERNED {
        let (left, right) = pair.split_at(1);
        let apart = width(kerned, left) + width(kerned, right);
        assert_eq!(
            apart,
            width(unkerned, left) + width(unkerned, right),
            "{pair}: one set of advances"
        );
        // Widths are rounded up to the point: apart is at most 2 over.
        let together = width(kerned, pair);
        assert!(
            together < apart - 2.0,
            "{pair}: {together} together, {apart} apart"
        );
        let unkerned_pair = width(unkerned, pair);
        assert!(
            unkerned_pair >= apart - 1.0,
            "{pair} without GPOS: {unkerned_pair} together, {apart} apart"
        );
        let style = TextStyle::new(72.0).family(kerned);
        let headless = HeuristicMeasurer.measure(pair, &style, None).width;
        assert!(
            (headless - together).abs() <= 1.0,
            "{pair}: headless {headless}, Pango {together}"
        );
    }
    // On screen, the label is drawn in the face and holds the kerned text,
    // narrower than the unkerned.
    let id = find_text(&driver, "AVATAR");
    let label = label(&driver, id);
    assert!(is_typable(&label), "{:?}", drawn_face(&label));
    let needed = natural_width(&label);
    let frame = driver.snapshot(id).unwrap().frame.width;
    assert!(
        (frame - needed).abs() <= 1.0,
        "frame {frame}, GTK needs {needed}"
    );
    assert!(
        frame < width(unkerned, "AVATAR") - 2.0,
        "AVATAR: frame {frame}, kerned {}, unkerned {}",
        width(kerned, "AVATAR"),
        width(unkerned, "AVATAR")
    );
    driver.pump(SETTLE);
}

/// Regular and Bold are different faces, drawn and measured as such: Bold
/// is wider. A family with only the regular face is the control: bold text
/// in it is the regular face, as wide as regular text (nothing emboldens).
fn bold_draws_and_measures_wider_than_regular() {
    let typable = family("Typable Gtk Weights", &[REGULAR, BOLD]);
    let regular_only = family("Typable Gtk Regular Only", &[REGULAR]);
    const BOLD_TEXT: &str = "WAVE 6 BUNDLES TYPABLE 2049";
    let mut driver = driver(App::new().window(Window::new("Weights", move || {
        Row::new()
            .child(Text::new(TEXT).font_family(typable))
            .child(Text::new(BOLD_TEXT).font_family(typable).bold())
            .into()
    })));
    let regular_id = find_text(&driver, TEXT);
    let bold_id = find_text(&driver, BOLD_TEXT);
    let regular = label(&driver, regular_id);
    let bold = label(&driver, bold_id);
    assert!(is_typable(&regular) && is_typable(&bold));
    assert_eq!(drawn_face(&regular).weight(), gtk4::pango::Weight::Normal);
    assert_eq!(drawn_face(&bold).weight(), gtk4::pango::Weight::Bold);
    let regular_frame = driver.snapshot(regular_id).unwrap().frame.width;
    let bold_frame = driver.snapshot(bold_id).unwrap().frame.width;
    assert!(
        bold_frame > regular_frame + 5.0,
        "bold {bold_frame}, regular {regular_frame}"
    );
    let width = |family, bold| {
        driver
            .measure_text(TEXT, &TextStyle::new(13.0).bold(bold).family(family), None)
            .width
    };
    assert!(width(typable, true) > width(typable, false) + 5.0);
    assert_eq!(width(regular_only, true), width(regular_only, false));
    driver.pump(SETTLE);
}

/// A format 4 `cmap` subtable of `segments` (start, end, idDelta) and the
/// terminator.
fn cmap4_subtable(segments: &[(char, char, u16)]) -> Vec<u8> {
    let mut segments: Vec<(u16, u16, u16)> = segments
        .iter()
        .map(|&(start, end, delta)| (start as u16, end as u16, delta))
        .collect();
    segments.push((0xFFFF, 0xFFFF, 1));
    let n = segments.len() as u16;
    let mut sub = Vec::new();
    for v in [4, 16 + 8 * n, 0, 2 * n, 0, 0, 0] {
        sub.extend_from_slice(&v.to_be_bytes());
    }
    for column in 0..4 {
        if column == 1 {
            sub.extend_from_slice(&[0, 0]);
        }
        for &(start, end, delta) in &segments {
            sub.extend_from_slice(&[end, start, delta, 0][column].to_be_bytes());
        }
    }
    sub
}

/// A format 12 `cmap` subtable of `groups` (start, end, first glyph).
fn cmap12_subtable(groups: &[(char, char, u16)]) -> Vec<u8> {
    let mut sub = vec![0, 12, 0, 0];
    sub.extend_from_slice(&(16 + 12 * groups.len() as u32).to_be_bytes());
    sub.extend_from_slice(&[0; 4]);
    sub.extend_from_slice(&(groups.len() as u32).to_be_bytes());
    for &(start, end, glyph) in groups {
        for v in [start as u32, end as u32, u32::from(glyph)] {
            sub.extend_from_slice(&v.to_be_bytes());
        }
    }
    sub
}

/// `font` with its `cmap` replaced by `subtables` and `records` (platform,
/// encoding, index of the subtable), put at the end of the file. Records
/// may share a subtable.
fn with_cmap(font: &[u8], subtables: &[Vec<u8>], records: &[(u16, u16, usize)]) -> Vec<u8> {
    let mut offsets = Vec::new();
    let mut at = 4 + 8 * records.len() as u32;
    for sub in subtables {
        offsets.push(at);
        at += sub.len() as u32;
    }
    let mut cmap = vec![0, 0];
    cmap.extend_from_slice(&(records.len() as u16).to_be_bytes());
    for &(platform, encoding, index) in records {
        cmap.extend_from_slice(&platform.to_be_bytes());
        cmap.extend_from_slice(&encoding.to_be_bytes());
        cmap.extend_from_slice(&offsets[index].to_be_bytes());
    }
    for sub in subtables {
        cmap.extend_from_slice(sub);
    }
    let mut font = font.to_vec();
    let start = font.len();
    font.extend_from_slice(&cmap);
    let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
    let record = (0..count)
        .map(|i| 12 + i * 16)
        .find(|&at| &font[at..at + 4] == b"cmap")
        .expect("a cmap");
    font[record + 8..record + 12].copy_from_slice(&(start as u32).to_be_bytes());
    font[record + 12..record + 16].copy_from_slice(&(cmap.len() as u32).to_be_bytes());
    font
}

/// Glyphs of Typable Sans 0.301 Regular with far-apart advances (920, 233
/// and 874 units: W, i and m; the core's font tests check them).
const GLYPH_W: u16 = 35;
const GLYPH_I: u16 = 170;
const GLYPH_M: u16 = 180;

/// The idDelta that maps `c` to `glyph`.
fn delta(c: char, glyph: u16) -> u16 {
    glyph.wrapping_sub(c as u16)
}

/// Astra's fonts (#128, round 2), and a format 12 beside an overlapping
/// format 4: registered, they measure as the platform reads them; or they
/// are refused.
struct CmapCases {
    /// No overlaps; (0, 0) names a narrow subtable, (0, 1) and (3, 1) a
    /// wide one: (3, 1) ranks first, so A is m.
    shared_rank: Vec<u8>,
    /// A format 12 (A–B as m and the glyph after) beside a format 4 whose
    /// segments overlap: the format 12 is read.
    format12_first: Vec<u8>,
    /// Refused: a clean (0, 3) beside an overlapping (3, 1); segments B–B
    /// then A–C, which agree on B; Druk's shape, A–B then B–B (all
    /// Unsupported); three (3, 1) records naming subtables that map A to
    /// W, i and m, which each platform reads another of (Malformed).
    refused: [Vec<u8>; 4],
}

fn cmap_cases() -> CmapCases {
    let narrow = cmap4_subtable(&[('A', 'B', delta('A', GLYPH_I))]);
    let wide = cmap4_subtable(&[('A', 'B', delta('A', GLYPH_M))]);
    let ambiguous = cmap4_subtable(&[
        ('A', 'B', delta('A', GLYPH_W)),
        ('B', 'B', delta('B', GLYPH_I)),
    ]);
    let reaching_left = cmap4_subtable(&[
        ('B', 'B', delta('B', GLYPH_W)),
        ('A', 'C', delta('A', GLYPH_W)),
    ]);
    let format12 = cmap12_subtable(&[('A', 'B', GLYPH_M)]);
    let one = |glyph| cmap4_subtable(&[('A', 'A', delta('A', glyph))]);
    let tied = with_cmap(
        REGULAR,
        &[one(GLYPH_W), one(GLYPH_I), one(GLYPH_M)],
        &[(3, 1, 0), (3, 1, 1), (3, 1, 2)],
    );
    CmapCases {
        shared_rank: with_cmap(
            REGULAR,
            &[narrow.clone(), wide],
            &[(0, 0, 0), (0, 1, 1), (3, 1, 1)],
        ),
        format12_first: with_cmap(
            REGULAR,
            &[ambiguous.clone(), format12],
            &[(3, 1, 0), (3, 10, 1)],
        ),
        refused: [
            with_cmap(
                REGULAR,
                &[narrow, ambiguous.clone()],
                &[(0, 3, 0), (3, 1, 1)],
            ),
            with_cmap(REGULAR, &[reaching_left], &[(3, 1, 0)]),
            with_cmap(REGULAR, &[ambiguous], &[(3, 1, 0)]),
            tied,
        ],
    }
}
/// Fonts with a generated cmap: those registered measure natively as
/// headless, by the subtable the platform reads (and differently from the
/// face's own cmap, so the generated one is in use); those whose cmap the
/// platforms would read differently are refused.
fn generated_cmaps_measure_alike_headless_and_pango() {
    let plain = family("Typable Cmap Plain Gtk", &[REGULAR]);
    let mut driver = driver(App::new().window(Window::new("Cmap", || Text::new("cmap").into())));
    let cases = cmap_cases();
    for (name, font, text) in [
        (
            "Typable Cmap Shared Rank Gtk",
            cases.shared_rank.as_slice(),
            "AAAA",
        ),
        (
            "Typable Cmap Format 12 Gtk",
            cases.format12_first.as_slice(),
            "AAAA",
        ),
    ] {
        let generated = family(name, &[font]);
        let style = |family| TextStyle::new(28.0).family(family);
        let headless = HeuristicMeasurer
            .measure(text, &style(generated), None)
            .width;
        let native = driver.measure_text(text, &style(generated), None).width;
        assert!(
            (headless - native).abs() <= 1.0f32.max(native * 0.01),
            "{name}: headless {headless}, Pango {native}"
        );
        let original = driver.measure_text(text, &style(plain), None).width;
        assert!(
            (native - original).abs() > 2.0,
            "{name}: {native} as wide as the original cmap's {original}"
        );
    }
    for (i, font) in cases.refused.iter().enumerate() {
        let name = format!("Typable Cmap Refused {i} Gtk");
        assert!(
            matches!(
                register_font(&name, FontSource::bytes(font)),
                Err(aluminium_core::fonts::FontError::Unsupported { .. }
                    | aluminium_core::fonts::FontError::Malformed { .. })
            ),
            "{name}"
        );
    }
    driver.pump(SETTLE);
}

/// The app starts its own fontconfig fonts over, which takes ours with
/// them, on the same configuration and with no fewer fonts than before, and
/// tells Pango.
fn refresh_the_apps_fonts() {
    use std::ffi::{c_char, c_int, c_void, CString};
    #[link(name = "fontconfig")]
    extern "C" {
        fn FcConfigGetCurrent() -> *mut c_void;
        fn FcConfigAppFontClear(config: *mut c_void);
        fn FcConfigAppFontAddFile(config: *mut c_void, file: *const c_char) -> c_int;
    }
    #[link(name = "pangoft2-1.0")]
    extern "C" {
        fn pango_fc_font_map_get_config(map: *mut c_void) -> *mut c_void;
        fn pango_fc_font_map_config_changed(map: *mut c_void);
    }
    #[link(name = "pangocairo-1.0")]
    extern "C" {
        fn pango_cairo_font_map_get_default() -> *mut c_void;
    }
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fonts/typable-sans-0.301/TypableSans-Medium.ttf"
    );
    let file = CString::new(file).unwrap();
    // SAFETY: this thread's live font map and its configuration, and a
    // NUL-terminated path.
    unsafe {
        let map = pango_cairo_font_map_get_default();
        let config = match pango_fc_font_map_get_config(map) {
            own if own.is_null() => FcConfigGetCurrent(),
            own => own,
        };
        FcConfigAppFontClear(config);
        for _ in 0..100 {
            assert_ne!(FcConfigAppFontAddFile(config, file.as_ptr()), 0);
        }
        pango_fc_font_map_config_changed(map);
    }
}

/// A slot swapped back to earlier bytes after the app refreshed its own
/// fonts is drawn in them, and a face that is on screen all along is drawn in its
/// own again without being touched.
fn a_face_survives_the_apps_own_font_refresh() {
    survives_a_refresh("Typable Gtk Refreshed", "Typable Gtk Steady");
}

/// The same in an app's second session on this thread, when the default
/// font map is another than the first session drew with.
fn a_face_survives_a_refresh_on_a_second_font_map() {
    use gtk4::glib::translate::{from_glib_full, from_glib_none};
    use gtk4::glib::Object;
    use std::ffi::c_void;
    #[link(name = "pangocairo-1.0")]
    extern "C" {
        fn pango_cairo_font_map_new() -> *mut c_void;
        fn pango_cairo_font_map_get_default() -> *mut c_void;
        fn pango_cairo_font_map_set_default(map: *mut c_void);
    }
    /// The default map of the other cases, put back at the end.
    struct Before(Object);
    impl Drop for Before {
        fn drop(&mut self) {
            set_default(&self.0);
        }
    }
    fn set_default(map: &Object) {
        // SAFETY: a live font map, which Pango takes a reference to.
        unsafe { pango_cairo_font_map_set_default(map.as_ptr().cast()) }
    }
    // SAFETY: a new map, whose reference `Object` takes over.
    let new = || -> Object { unsafe { from_glib_full(pango_cairo_font_map_new().cast()) } };
    // SAFETY: this thread's live default map.
    let _before = Before(unsafe { from_glib_none(pango_cairo_font_map_get_default().cast()) });

    set_default(&new());
    let first = family("Typable Gtk First Map", &[REGULAR]);
    let session = driver(App::new().window(Window::new("First map", move || {
        Text::new(TEXT).font_family(first).into()
    })));
    assert!(is_typable(&label(&session, find_text(&session, TEXT))));
    drop(session);

    set_default(&new());
    survives_a_refresh("Typable Gtk Second Map", "Typable Gtk Second Steady");
}

fn survives_a_refresh(slot: &'static str, steady: &str) {
    let swapped = family(slot, &[REGULAR]);
    let steady = family(steady, &[as_regular(BOLD).leak()]);
    let mut driver = driver(App::new().window(Window::new("Refreshed", move || {
        Row::new()
            .child(Text::new(TEXT).font_family(swapped))
            .child(Text::new("Steady").font_family(steady))
            .into()
    })));
    let id = find_text(&driver, TEXT);
    let still = find_text(&driver, "Steady");
    let first = drawn_face(&label(&driver, id)).family().unwrap();
    let face = drawn_face(&label(&driver, still)).family().unwrap();
    assert!(face.starts_with("Typable Sans (app font "), "{face}");
    let swap = |driver: &mut GtkTestDriver, file: &[u8]| {
        register_font(slot, FontSource::bytes(file)).unwrap();
        driver.flush();
    };
    // The same slot, in other bytes.
    swap(&mut driver, &[REGULAR, &[0]].concat());
    assert_ne!(drawn_face(&label(&driver, id)).family().unwrap(), first);
    refresh_the_apps_fonts();
    // At once, before the loop has run.
    swap(&mut driver, REGULAR);
    assert_eq!(drawn_face(&label(&driver, id)).family().unwrap(), first);
    driver.pump(SETTLE);
    assert_eq!(drawn_face(&label(&driver, still)).family().unwrap(), face);

    refresh_the_apps_fonts();
    let lost = drawn_face(&label(&driver, still)).family().unwrap();
    assert_ne!(lost, face, "the refresh takes it");
    driver.pump(SETTLE);
    for (id, face) in [(id, first), (still, face)] {
        let label = label(&driver, id);
        assert_eq!(drawn_face(&label).family().unwrap(), face);
        let frame = driver.snapshot(id).unwrap().frame.width;
        assert!((frame - natural_width(&label)).abs() <= 1.0);
    }
}

/// Set for the child process of [`copies_go_with_their_process`].
const COPIES_CHILD: &str = "ALUMINIUM_TEST_FONT_COPIES";

/// An app that draws a bundled font removes, as it starts, the copies that
/// ended processes left in the runtime and in the cache directory, leaves a
/// running one's alone, and has none of its own left when it has exited.
fn copies_go_with_their_process() {
    if let Some(runtime) = std::env::var_os(COPIES_CHILD) {
        let typable = family("Typable Gtk Copies", &[REGULAR]);
        let driver = driver(App::new().window(Window::new("Copies", move || {
            Row::new()
                .child(Text::new(TEXT).font_family(typable))
                .into()
        })));
        assert!(is_typable(&label(&driver, find_text(&driver, TEXT))));
        // The test's own, and this process's: a directory and a lock each.
        assert_eq!(std::fs::read_dir(runtime).unwrap().count(), 4);
        return;
    }
    let scratch = std::env::temp_dir().join(format!("alu-font-copies-{}", std::process::id()));
    let [runtime, cache] = ["runtime", "cache"].map(|name| scratch.join(name));
    let [in_runtime, in_cache] = [&runtime, &cache].map(|base| base.join("aluminium-fonts"));
    // Copies as a process keeps them, here with nobody holding the lock.
    let plant = |base: &std::path::Path, name: &str| {
        std::fs::create_dir_all(base.join(name)).unwrap();
        let copy = format!("{:032x}.ttf", 1);
        std::fs::write(base.join(name).join(copy), REGULAR).unwrap();
        let lock = base.join(format!("{name}.lock"));
        std::fs::write(&lock, "aluminium-fonts claim 1\n").unwrap();
        std::fs::File::open(lock).unwrap()
    };
    drop(plant(&in_runtime, "1-a-0"));
    drop(plant(&in_cache, "1-a-0"));
    let running = plant(&in_runtime, "2-a-0");
    running.lock().unwrap();
    let output = std::process::Command::new(std::env::current_exe().expect("this binary"))
        .arg("fonts_copies_go_with_their_process")
        .env(COPIES_CHILD, &in_runtime)
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("XDG_CACHE_HOME", &cache)
        .output()
        .expect("the child run");
    let left = |base: &std::path::Path| {
        let mut names: Vec<_> = std::fs::read_dir(base)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let (left_in_runtime, left_in_cache) = (left(&in_runtime), left(&in_cache));
    let _ = std::fs::remove_dir_all(&scratch);
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && printed.contains("1 passed; 0 failed"),
        "{printed}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(left_in_runtime, ["2-a-0", "2-a-0.lock"]);
    assert!(left_in_cache.is_empty(), "{left_in_cache:?}");
}
