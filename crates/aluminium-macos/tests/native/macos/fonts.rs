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
        "fonts::headless_and_native_agree_on_a_variable_family",
        headless_and_native_agree_on_a_variable_family,
    ),
    (
        "fonts::a_replaced_face_is_drawn_no_more",
        a_replaced_face_is_drawn_no_more,
    ),
    (
        "fonts::tabular_figures_keep_the_face_and_give_digits_one_advance",
        tabular_figures_keep_the_face_and_give_digits_one_advance,
    ),
    (
        "fonts::a_kerned_pair_measures_narrower_than_its_glyphs",
        a_kerned_pair_measures_narrower_than_its_glyphs,
    ),
    (
        "fonts::bold_draws_and_measures_wider_than_regular",
        bold_draws_and_measures_wider_than_regular,
    ),
    (
        "fonts::generated_cmaps_measure_alike_headless_and_core_text",
        generated_cmaps_measure_alike_headless_and_core_text,
    ),
];

macro_rules! font {
    ($file:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fonts/typable-sans-0.300/",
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

/// The headless measurer interpolates a variable face's advances and
/// kerning at the weight and optical size Core Text draws.
fn headless_and_native_agree_on_a_variable_family() {
    let typable = family("Typable Variable Agree Mac", &[VARIABLE]);
    let native = MacTextMeasurer::new();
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
                let appkit = native.measure(text, &style, None);
                let tolerance = 1.0f32.max(appkit.width * 0.01);
                assert!(
                    (headless.width - appkit.width).abs() <= tolerance
                        && (headless.height - appkit.height).abs() <= 1.0,
                    "{text:?} at {size}, weight {weight}: headless {headless:?}, AppKit {appkit:?}"
                );
            }
        }
    }
}

/// Another file for the same slot (Bold, calling itself weight 400): the
/// label on screen switches to it and is laid out again.
fn a_replaced_face_is_drawn_no_more() {
    let swapped = family("Typable Swapped Mac", &[REGULAR]);
    let mut driver = driver(App::new().window(Window::new("Swapped", move || {
        Row::new()
            .child(Text::new(TEXT).font_family(swapped))
            .into()
    })));
    let id = find_text(&driver, TEXT);
    let before = driver.snapshot(id).unwrap().frame.width;
    let mut heavy = BOLD.to_vec();
    let be = |at: usize, n: usize| {
        heavy[at..at + n]
            .iter()
            .fold(0, |v, &b| v << 8 | b as usize)
    };
    let os2 = (0..be(4, 2))
        .map(|i| 12 + i * 16)
        .find(|&at| &heavy[at..at + 4] == b"OS/2")
        .map(|at| be(at + 8, 4))
        .expect("an OS/2 table");
    heavy[os2 + 4..os2 + 6].copy_from_slice(&400u16.to_be_bytes());
    register_font("Typable Swapped Mac", FontSource::bytes(heavy)).unwrap();
    let batch = driver.core().flush();
    driver.apply(batch);
    driver.pump(SETTLE);
    let font = label_font(&driver, TEXT);
    assert_eq!(font.fontName().to_string(), "TypableSans-Bold");
    let after = driver.snapshot(id).unwrap().frame.width;
    assert!(after > before + 2.0, "{before} wide, then {after}");
}

/// `Figures::Tabular` keeps a registered family's face and asks it for
/// `tnum`: every digit gets one advance, as the system font's do.
fn tabular_figures_keep_the_face_and_give_digits_one_advance() {
    let typable = family("Typable Tnum Mac", &[REGULAR, TNUM]);
    let variable = family("Typable Tnum Var Mac", &[VARIABLE]);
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
    // The ordinary face draws, with its own `tnum` digits, not the Tnum
    // static.
    assert_eq!(font.fontName().to_string(), "TypableSans-Regular");
    let native = MacTextMeasurer::new();
    // Ten digits, so a difference in advance outgrows rounding.
    let width =
        |style: &TextStyle, digit: &str| native.measure(&digit.repeat(10), style, None).width;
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
        assert!(
            width(&proportional, "1") < width(&proportional, "0"),
            "{family:?} at {weight}: a proportional 1 is narrower than 0"
        );
    }
    // Headless applies `tnum` too.
    let tabular = TextStyle::new(13.0)
        .family(typable)
        .figures(Figures::Tabular);
    let headless = HeuristicMeasurer
        .measure("1111111111", &tabular, None)
        .width;
    assert!((headless - width(&tabular, "1")).abs() <= 1.0);
}

/// Pairs Typable 0.300 kerns by 1.4 to 2.2 pt at 28 pt (Core Text), so by
/// 3.6 to 5.6 pt at 72.
const KERNED: [&str; 4] = ["AV", "To", "LT", "P."];

/// Core Text applies the face's GPOS kerning: a kerned pair is narrower
/// than its two glyphs apart. The same face without GPOS is the control:
/// its glyphs are as wide, and the pair is not narrower.
fn a_kerned_pair_measures_narrower_than_its_glyphs() {
    let kerned = family("Typable Kerned Mac", &[REGULAR]);
    let unkerned = family("Typable Unkerned Mac", &[&without(REGULAR, b"GPOS")]);
    let mut driver = driver(App::new().window(Window::new("Kerning", move || {
        Row::new()
            .child(Text::new("AVATAR").font_family(kerned).font_size(72.0))
            .into()
    })));
    let native = MacTextMeasurer::new();
    let width = |family, text: &str| {
        native
            .measure(text, &TextStyle::new(72.0).family(family), None)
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
        // Headless kerns the pair as Core Text does.
        let style = TextStyle::new(72.0).family(kerned);
        let headless = HeuristicMeasurer.measure(pair, &style, None).width;
        assert!(
            (headless - together).abs() <= 1.0,
            "{pair}: headless {headless}, Core Text {together}"
        );
    }
    // On screen, the label holds the kerned text AppKit draws, narrower
    // than the unkerned text (the frame adds the cell's padding).
    let id = find_text(&driver, "AVATAR");
    let field: Retained<NSTextField> = driver.view(id).unwrap().downcast().unwrap();
    let needed = field.cell().unwrap().cellSize().width as f32;
    let frame = driver.snapshot(id).unwrap().frame.width;
    assert!(
        (frame - needed).abs() <= 1.0,
        "frame {frame}, the cell needs {needed}"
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
    let typable = family("Typable Weights Mac", &[REGULAR, BOLD]);
    let regular_only = family("Typable Regular Only Mac", &[REGULAR]);
    let mut driver = driver(App::new().window(Window::new("Weights", move || {
        Row::new()
            .child(Text::new(TEXT).font_family(typable))
            .child(
                Text::new("WAVE 6 BUNDLES TYPABLE 2049")
                    .font_family(typable)
                    .bold(),
            )
            .into()
    })));
    let regular_font = label_font(&driver, TEXT);
    let bold_font = label_font(&driver, "WAVE 6 BUNDLES TYPABLE 2049");
    assert_eq!(regular_font.fontName().to_string(), "TypableSans-Regular");
    assert_eq!(bold_font.fontName().to_string(), "TypableSans-Bold");
    let regular_frame = driver
        .snapshot(find_text(&driver, TEXT))
        .unwrap()
        .frame
        .width;
    let bold_frame = driver
        .snapshot(find_text(&driver, "WAVE 6 BUNDLES TYPABLE 2049"))
        .unwrap()
        .frame
        .width;
    assert!(
        bold_frame > regular_frame + 5.0,
        "bold {bold_frame}, regular {regular_frame}"
    );
    let native = MacTextMeasurer::new();
    let width = |family, bold| {
        native
            .measure(TEXT, &TextStyle::new(13.0).bold(bold).family(family), None)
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

/// Glyphs of Typable Sans 0.300 Regular with far-apart advances (920, 233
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
fn generated_cmaps_measure_alike_headless_and_core_text() {
    let plain = family("Typable Cmap Plain Mac", &[REGULAR]);

    let cases = cmap_cases();
    for (name, font, text) in [
        (
            "Typable Cmap Shared Rank Mac",
            cases.shared_rank.as_slice(),
            "AAAA",
        ),
        (
            "Typable Cmap Format 12 Mac",
            cases.format12_first.as_slice(),
            "AAAA",
        ),
    ] {
        let generated = family(name, &[font]);
        let style = |family| TextStyle::new(28.0).family(family);
        let headless = HeuristicMeasurer
            .measure(text, &style(generated), None)
            .width;
        let native = MacTextMeasurer::new()
            .measure(text, &style(generated), None)
            .width;
        assert!(
            (headless - native).abs() <= 1.0f32.max(native * 0.01),
            "{name}: headless {headless}, Core Text {native}"
        );
        let original = MacTextMeasurer::new()
            .measure(text, &style(plain), None)
            .width;
        assert!(
            (native - original).abs() > 2.0,
            "{name}: {native} as wide as the original cmap's {original}"
        );
    }
    for (i, font) in cases.refused.iter().enumerate() {
        let name = format!("Typable Cmap Refused {i} Mac");
        assert!(
            matches!(
                register_font(&name, FontSource::bytes(font)),
                Err(aluminium_core::fonts::FontError::Unsupported { .. }
                    | aluminium_core::fonts::FontError::Malformed { .. })
            ),
            "{name}"
        );
    }
}
