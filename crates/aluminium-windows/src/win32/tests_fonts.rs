//! Native tests for app-bundled fonts on Win32 (W6-F1): a registered
//! family's static faces are installed with GDI privately, one process-wide
//! installation per file, and GDI draws the outlines of the very file the
//! weight rule picks; an unknown family is the UI face; a registration
//! after mount switches the label; a replaced face is removed; tabular
//! figures select the Tnum static.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::fonts::{faces, register_font, FamilyId, FontSource};
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Figures, FontFamily, GdiHeuristicMeasurer, TextMeasurer, TextStyle, WidgetKind,
};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetFontData, GetObjectW, GetTextFaceW,
    SelectObject, HDC, HFONT, HGDIOBJ, LOGFONTW,
};
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_GETFONT};

use super::fonts::{installations_of, private_font, resolve};
use super::tests::{nth, serial, start, window, SETTLE};
use super::text::{create_font, ui_font_face, Win32Measurer};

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
const MEDIUM: &[u8] = font!("TypableSans-Medium.ttf");
const SEMIBOLD: &[u8] = font!("TypableSans-SemiBold.ttf");
const BOLD: &[u8] = font!("TypableSans-Bold.ttf");
/// The statics with tabular digits, family "Typable Sans Tnum".
const TNUM: &[u8] = font!("TypableSansTnum-Regular.ttf");
const TNUM_MEDIUM: &[u8] = font!("TypableSansTnum-Medium.ttf");
const TNUM_SEMIBOLD: &[u8] = font!("TypableSansTnum-SemiBold.ttf");
const TNUM_BOLD: &[u8] = font!("TypableSansTnum-Bold.ttf");
const VARIABLE: &[u8] = font!("TypableSans[wght,opsz,GRAD].ttf");

/// Typable's capitals and figures run wider than Segoe UI's.
const TEXT: &str = "WAVE 6 BUNDLES TYPABLE 2048";

/// The registry is process-wide: each test registers under a name of its
/// own.
fn family(name: &str) -> FontFamily {
    for file in [
        REGULAR,
        MEDIUM,
        SEMIBOLD,
        BOLD,
        TNUM,
        TNUM_MEDIUM,
        TNUM_SEMIBOLD,
        TNUM_BOLD,
    ] {
        register_font(name, FontSource::bytes(file)).expect("registers");
    }
    FontFamily::Named(FamilyId::new(name))
}

fn face_name(face: &[u16]) -> String {
    let len = face.iter().position(|&u| u == 0).unwrap_or(face.len());
    String::from_utf16_lossy(&face[..len])
}

/// The font GDI draws with.
struct Drawn {
    /// The face asked for (the LOGFONT) and the face GDI gave
    /// (`GetTextFaceW`, which names a substitute when the asked-for face is
    /// not installed).
    asked: String,
    actual: String,
    weight: i32,
    /// The font's `glyf` table: the outlines themselves.
    outlines: Vec<u8>,
}

impl Drawn {
    /// GDI draws the outlines of `file`, in the face and at the weight it
    /// was asked for, so with nothing emboldened.
    #[track_caller]
    fn is(&self, file: &[u8], weight: i32) {
        assert_eq!(self.asked, self.actual);
        assert_eq!(self.weight, weight);
        assert!(
            self.outlines == glyf(file),
            "{} draws the outlines of another file",
            self.actual
        );
    }
}

/// The `glyf` table of a font file.
fn glyf(file: &[u8]) -> &[u8] {
    let be = |at: usize, n: usize| {
        file[at..at + n]
            .iter()
            .fold(0usize, |v, &b| v << 8 | usize::from(b))
    };
    (0..be(4, 2))
        .map(|i| 12 + i * 16)
        .find(|&at| &file[at..at + 4] == b"glyf")
        .map(|at| &file[be(at + 8, 4)..][..be(at + 12, 4)])
        .expect("a glyf table")
}

/// The font the control `hwnd` draws with.
fn drawn(hwnd: HWND) -> Drawn {
    // SAFETY: a live control.
    let font = unsafe { SendMessageW(hwnd, WM_GETFONT, Some(WPARAM(0)), Some(LPARAM(0))) };
    drawn_with(HFONT(font.0 as *mut _))
}

fn drawn_with(font: HFONT) -> Drawn {
    let font = HGDIOBJ(font.0);
    let mut lf = LOGFONTW::default();
    let mut actual = [0u16; 32];
    // SAFETY: a live font; a temporary memory DC, deleted below, with the
    // previous font restored first.
    unsafe {
        let n = GetObjectW(
            font,
            std::mem::size_of_val(&lf) as i32,
            Some(&mut lf as *mut _ as *mut std::ffi::c_void),
        );
        assert!(n > 0, "no font");
        let hdc: HDC = CreateCompatibleDC(None);
        let prev = SelectObject(hdc, font);
        GetTextFaceW(hdc, Some(&mut actual));
        let tag = u32::from_le_bytes(*b"glyf");
        let len = GetFontData(hdc, tag, 0, None, 0);
        let mut outlines = vec![0u8; if len == u32::MAX { 0 } else { len as usize }];
        GetFontData(hdc, tag, 0, Some(outlines.as_mut_ptr().cast()), len);
        SelectObject(hdc, prev);
        let _ = DeleteDC(hdc);
        Drawn {
            asked: face_name(&lf.lfFaceName),
            actual: face_name(&actual),
            weight: lf.lfWeight,
            outlines,
        }
    }
}

/// `file` calling itself weight 400: another file for the regular slot.
fn as_regular(file: &[u8]) -> Vec<u8> {
    let mut file = file.to_vec();
    let be = |at: usize, n: usize| {
        file[at..at + n]
            .iter()
            .fold(0usize, |v, &b| v << 8 | usize::from(b))
    };
    let os2 = (0..be(4, 2))
        .map(|i| 12 + i * 16)
        .find(|&at| &file[at..at + 4] == b"OS/2")
        .map(|at| be(at + 8, 4))
        .expect("an OS/2 table");
    file[os2 + 4..os2 + 6].copy_from_slice(&400u16.to_be_bytes());
    file
}

fn measurer() -> Win32Measurer {
    measurer_at(96)
}

/// A measurer at `dpi`, as the backend's measures for a window there.
fn measurer_at(dpi: u32) -> Win32Measurer {
    Win32Measurer::new(ui_font_face(), Rc::new(Cell::new(dpi))).expect("a measurer")
}

/// The DPI the backend measures at (its windows' DPI): the runner's may
/// not be 96.
fn window_dpi(driver: &super::driver::Win32TestDriver) -> u32 {
    driver.session().shared.measure_dpi.get()
}

#[test]
fn a_registered_family_draws_in_its_static_faces() {
    let _serial = serial();
    let typable = family("Typable Win");
    let driver = start(window(move || {
        Column::new()
            .child(Text::new(TEXT).font_family(typable))
            .child(
                Text::new("Semibold")
                    .font_family(typable)
                    .weight(FontWeight::SEMIBOLD),
            )
            .child(Text::new("Bold").font_family(typable).bold())
            // No static at 650: heavier first, so Bold.
            .child(
                Text::new("Between")
                    .font_family(typable)
                    .weight(FontWeight(650)),
            )
            // Rows keep these two at their natural widths, and an explicit
            // size pins their style: the theme scales body text to the
            // platform's, which on the runner is not 13.
            .child(Row::new().child(Text::new(TEXT).font_size(13.0)))
            .child(Row::new().child(Text::new(TEXT).font_family(typable).font_size(13.0)))
            .into()
    }));
    let label = |n| driver.hwnd(nth(&driver, WidgetKind::Label, n)).unwrap();
    drawn(label(0)).is(REGULAR, 400);
    drawn(label(1)).is(SEMIBOLD, 600);
    drawn(label(2)).is(BOLD, 700);
    drawn(label(3)).is(BOLD, 700);

    // The measurer measures in the same face, so the frame holds the text:
    // the frames differ by what the measurer says the faces differ by.
    let gdi = measurer_at(window_dpi(&driver));
    let style = |family| TextStyle::new(13.0).family(family);
    let system = gdi.measure(TEXT, &style(FontFamily::System), None);
    let registered = gdi.measure(TEXT, &style(typable), None);
    assert!(
        (registered.width - system.width).abs() > 2.0,
        "Typable {registered:?} vs the UI font {system:?}: no difference"
    );
    let width = |n| {
        driver
            .snapshot(nth(&driver, WidgetKind::Label, n))
            .unwrap()
            .frame
            .width
    };
    let (frames, measured) = (width(5) - width(4), registered.width - system.width);
    assert!(
        (frames - measured).abs() <= 1.0,
        "the frames differ by {frames}, the measurer by {measured}"
    );
}

/// The headless measurer for Windows adds up what GDI does: static faces
/// (a variable one at its default), advances and kerning each in whole
/// pixels, lines of the Windows metrics. A font without `GSUB` is not
/// kerned: GDI has Uniscribe shape only a font with layout tables.
#[test]
fn headless_and_gdi_agree_on_a_registered_family() {
    let _serial = serial();
    let statics = family("Typable Win Agree");
    let variable = register_font("Typable Win Variable", FontSource::bytes(VARIABLE)).unwrap();
    let gdi = measurer();
    let mut apart = Vec::new();
    let mut unshaped = REGULAR.to_vec();
    let gsub = unshaped
        .windows(4)
        .position(|tag| tag == b"GSUB")
        .expect("a GSUB table");
    unshaped[gsub..gsub + 4].copy_from_slice(b"none");
    let unshaped = register_font("Typable Win Unshaped", FontSource::bytes(unshaped)).unwrap();
    for (family, weights) in [
        (FontFamily::Named(unshaped), &[400][..]),
        (statics, &[400, 500, 600, 700, 900][..]),
        (FontFamily::Named(variable), &[100, 400, 600, 900][..]),
    ] {
        for size in [11.0, 13.0, 14.0, 17.0, 28.0] {
            for text in [
                TEXT,
                "AVATAR Toyota WAVE",
                "Typable Sans 0123456789",
                "The quick brown fox jumps over the lazy dog.",
            ] {
                for &weight in weights {
                    let style = TextStyle::new(size)
                        .weight(FontWeight(weight))
                        .family(family);
                    let headless = GdiHeuristicMeasurer.measure(text, &style, None);
                    let native = gdi.measure(text, &style, None);
                    let off = (headless.width - native.width).abs();
                    let what = format!(
                        "{text:?} at {size}, weight {weight}: headless {headless:?}, GDI {native:?}"
                    );
                    assert_eq!(headless.height, native.height, "{what}");
                    if off > 1.0 {
                        apart.push(format!("{what}\n  {}", by_character(text, &style, &gdi)));
                    }
                }
            }
        }
    }
    assert!(apart.is_empty(), "{}", apart.join("\n"));
}

/// Where a width comes from: each character's in GDI, and headless where
/// it is another, then what GDI makes of the characters together.
fn by_character(text: &str, style: &TextStyle, gdi: &Win32Measurer) -> String {
    let mut sum = 0.0;
    let mut parts = Vec::new();
    let mut seen = Vec::new();
    for c in text.chars() {
        let one = c.to_string();
        let native = gdi.measure(&one, style, None).width;
        let headless = GdiHeuristicMeasurer.measure(&one, style, None).width;
        sum += native;
        if !seen.contains(&c) {
            seen.push(c);
            parts.push(if native == headless {
                format!("{c}{native}")
            } else {
                format!("{c}{native}(headless {headless})")
            });
        }
    }
    let whole = gdi.measure(text, style, None).width;
    format!("{}; {sum} apart, {whole} together", parts.join(" "))
}

/// A family of one variable font is drawn in its default instance: GDI is
/// given the font without what makes it variable, whose named instances it
/// would list as families of their own.
#[test]
fn a_variable_face_is_drawn_at_its_default() {
    let _serial = serial();
    let id = register_font("Typable Win Only Variable", FontSource::bytes(VARIABLE)).unwrap();
    let driver = start(window(move || {
        Text::new(TEXT)
            .font_family(FontFamily::Named(id))
            .bold()
            .into()
    }));
    drawn(driver.hwnd(nth(&driver, WidgetKind::Label, 0)).unwrap()).is(VARIABLE, 400);
}

/// One installation of a file serves every UI thread and family; it goes
/// when the last user does.
#[test]
fn a_file_is_installed_once_for_all_threads_and_let_go_after_the_last() {
    let _serial = serial();
    // A file of this test's own, which nothing else installs.
    let mut file = REGULAR.to_vec();
    file.extend_from_slice(b"installed once");
    let file = &file[..];
    let families = ["Typable Win Shared", "Typable Win Shared Too"]
        .map(|name| FontFamily::Named(register_font(name, FontSource::bytes(file)).unwrap()));
    assert_eq!(installations_of(file), 0, "installed when first drawn");
    let style = |family| TextStyle::new(13.0).family(family);
    let first = measurer();
    first.measure(TEXT, &style(families[0]), None);
    first.measure(TEXT, &style(families[1]), None);
    assert_eq!(installations_of(file), 1);
    let name = || {
        resolve(families[0], 400, Figures::Proportional)
            .unwrap()
            .face
    };
    let here = name();
    std::thread::scope(|threads| {
        for _ in 0..2 {
            threads.spawn(|| {
                let own = measurer();
                assert_eq!(
                    own.measure(TEXT, &style(families[0]), None),
                    GdiHeuristicMeasurer.measure(TEXT, &style(families[0]), None)
                );
                assert_eq!(name(), here, "the same installation");
                assert_eq!(installations_of(file), 1);
            });
        }
    });
    // The other threads' fonts are gone; this one's still draw.
    assert_eq!(installations_of(file), 1);
    let font = create_font(&here, 13.0, 400, 96);
    drawn_with(font).is(file, 400);
    drop(first);
    assert_eq!(installations_of(file), 0);
    // GDI does not know the name any more.
    let after = create_font(&here, 13.0, 400, 96);
    let gone = drawn_with(after);
    assert_ne!(gone.asked, gone.actual);
    // SAFETY: fonts made above, selected nowhere.
    unsafe {
        let _ = DeleteObject(font.into());
        let _ = DeleteObject(after.into());
    }
}

/// Another file for the same slot: the label on screen switches to it, the
/// old face is removed from GDI, and its bytes are freed.
#[test]
fn a_replaced_face_is_drawn_no_more() {
    let _serial = serial();
    let mut old = REGULAR.to_vec();
    old.extend_from_slice(b"to be replaced");
    let new = as_regular(BOLD);
    let id = register_font("Typable Win Swapped", FontSource::bytes(&old)).unwrap();
    let mut driver = start(window(move || {
        Row::new()
            .child(Text::new(TEXT).font_family(FontFamily::Named(id)))
            .into()
    }));
    let label = nth(&driver, WidgetKind::Label, 0);
    let before = driver.snapshot(label).unwrap().frame.width;
    let first = drawn(driver.hwnd(label).unwrap());
    first.is(&old, 400);
    assert_eq!(installations_of(&old), 1);
    let bytes = std::sync::Arc::downgrade(faces(id)[0].data());

    register_font("Typable Win Swapped", FontSource::bytes(&new)).unwrap();
    let batch = driver.core().flush();
    driver.apply_mutations(batch).unwrap();
    driver.pump(SETTLE);

    drawn(driver.hwnd(label).unwrap()).is(&new, 400);
    let after = driver.snapshot(label).unwrap().frame.width;
    assert!(after > before + 2.0, "{before} wide, then {after}");
    assert_eq!(installations_of(&old), 0, "the old face is still installed");
    assert!(bytes.upgrade().is_none(), "the old bytes are still held");
}

#[test]
fn an_unknown_family_draws_and_measures_in_the_ui_face() {
    let _serial = serial();
    let unknown = FontFamily::named("Nobody Registered Win Sans");
    let driver = start(window(move || Text::new(TEXT).font_family(unknown).into()));
    let label = drawn(driver.hwnd(nth(&driver, WidgetKind::Label, 0)).unwrap());
    assert_eq!(label.asked, face_name(&ui_font_face()));
    assert_eq!(label.weight, 400);
    let gdi = measurer();
    let style = |family| TextStyle::new(13.0).family(family);
    assert_eq!(
        gdi.measure(TEXT, &style(unknown), None),
        gdi.measure(TEXT, &style(FontFamily::System), None)
    );
}

#[test]
fn registering_after_mount_switches_the_font_and_re_lays_out() {
    let _serial = serial();
    let late = FontFamily::named("Late Win Sans");
    // In a row, so the label keeps its natural width.
    let mut driver = start(window(move || {
        Row::new().child(Text::new(TEXT).font_family(late)).into()
    }));
    let id = nth(&driver, WidgetKind::Label, 0);
    let before = driver.snapshot(id).unwrap().frame.width;
    assert_eq!(
        drawn(driver.hwnd(id).unwrap()).asked,
        face_name(&ui_font_face())
    );

    register_font("Late Win Sans", FontSource::bytes(REGULAR)).unwrap();
    let batch = driver.core().flush();
    driver.apply_mutations(batch).unwrap();
    driver.pump(SETTLE);

    drawn(driver.hwnd(id).unwrap()).is(REGULAR, 400);
    let after = driver.snapshot(id).unwrap().frame.width;
    assert!(
        (after - before).abs() > 2.0,
        "the frame stayed {before} wide after the registration ({after})"
    );
}

/// GDI cannot turn on `tnum`, so tabular figures in a registered family
/// select its tabular static, at the weight asked for.
#[test]
fn tabular_figures_select_the_tnum_static() {
    let _serial = serial();
    let typable = family("Typable Win Tnum");
    let driver = start(window(move || {
        Column::new()
            .child(
                Text::new("0123456789")
                    .font_family(typable)
                    .figures(Figures::Tabular),
            )
            .child(Text::new("1234567890").font_family(typable))
            .child(
                Text::new("0123456789")
                    .font_family(typable)
                    .weight(FontWeight::MEDIUM)
                    .figures(Figures::Tabular),
            )
            .child(
                Text::new("0123456789")
                    .font_family(typable)
                    .bold()
                    .figures(Figures::Tabular),
            )
            .into()
    }));
    let label = |n| driver.hwnd(nth(&driver, WidgetKind::Label, n)).unwrap();
    drawn(label(0)).is(TNUM, 400);
    drawn(label(1)).is(REGULAR, 400);
    drawn(label(2)).is(TNUM_MEDIUM, 500);
    drawn(label(3)).is(TNUM_BOLD, 700);

    let gdi = measurer();
    for weight in [400, 500, 600, 700] {
        let digits = |figures| {
            let style = TextStyle::new(13.0)
                .weight(FontWeight(weight))
                .family(typable)
                .figures(figures);
            // Ten of each digit, so a difference in advance outgrows the
            // whole-pixel rounding.
            ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"]
                .map(|d| gdi.measure(&d.repeat(10), &style, None).width)
        };
        let tabular = digits(Figures::Tabular);
        assert!(
            tabular.iter().all(|&w| w == tabular[0]),
            "tabular digits share one advance at {weight}: {tabular:?}"
        );
        let proportional = digits(Figures::Proportional);
        let (ones, zeros) = (proportional[1], proportional[0]);
        assert!(
            ones < zeros,
            "proportional ones are narrower at {weight}: {ones} vs {zeros}"
        );
    }
}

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

/// GDI kerns a font with layout tables (Uniscribe shapes it): a kerned
/// pair is narrower than its two glyphs apart, by the pair's kerning in
/// whole pixels. The same font without `GSUB` is the control: GDI does not
/// shape it, so the pair is exactly its glyphs.
#[test]
fn a_kerned_pair_measures_narrower_than_its_glyphs() {
    let _serial = serial();
    let kerned =
        FontFamily::Named(register_font("Typable Win Kerned", FontSource::bytes(REGULAR)).unwrap());
    let unshaped = FontFamily::Named(
        register_font(
            "Typable Win Unshaped Kerning",
            FontSource::bytes(without(REGULAR, b"GSUB")),
        )
        .unwrap(),
    );
    // Rows keep both at their natural widths.
    let driver = start(window(move || {
        Column::new()
            .child(Row::new().child(Text::new("AVATAR").font_family(kerned).font_size(72.0)))
            .child(Row::new().child(Text::new("AVATAR").font_family(unshaped).font_size(72.0)))
            .into()
    }));
    let gdi = measurer();
    let width = |family, text: &str| {
        gdi.measure(text, &TextStyle::new(72.0).family(family), None)
            .width
    };
    // Typable 0.301 kerns these by 50 to 77 units per em, so by 3.6 to
    // 5.5 px at 72 (a 72 px em at 96 dpi), whole pixels in GDI.
    for pair in ["AV", "To", "LT", "P."] {
        let (left, right) = pair.split_at(1);
        let apart = width(kerned, left) + width(kerned, right);
        assert_eq!(
            apart,
            width(unshaped, left) + width(unshaped, right),
            "{pair}"
        );
        let together = width(kerned, pair);
        assert!(
            together <= apart - 3.0,
            "{pair}: {together} together, {apart} apart"
        );
        assert_eq!(width(unshaped, pair), apart, "{pair} unshaped");
        let style = TextStyle::new(72.0).family(kerned);
        assert_eq!(
            GdiHeuristicMeasurer.measure(pair, &style, None).width,
            together,
            "{pair}: headless and GDI"
        );
    }
    // On screen, in the window's DPI: the labels are drawn in the face, and
    // their frames differ by what the measurer says kerning takes off (a
    // frame adds the label's own padding to the text).
    let label = |n| driver.hwnd(nth(&driver, WidgetKind::Label, n)).unwrap();
    drawn(label(0)).is(REGULAR, 400);
    let gdi = measurer_at(window_dpi(&driver));
    let style = |family| TextStyle::new(72.0).family(family);
    let kerned_width = gdi.measure("AVATAR", &style(kerned), None).width;
    let unshaped_width = gdi.measure("AVATAR", &style(unshaped), None).width;
    let frame = |n| {
        driver
            .snapshot(nth(&driver, WidgetKind::Label, n))
            .unwrap()
            .frame
            .width
    };
    let (frames, measured) = (frame(1) - frame(0), unshaped_width - kerned_width);
    assert!(
        measured > 3.0 && (frames - measured).abs() <= 1.0,
        "the frames differ by {frames}, the measurer by {measured}"
    );
}

/// Regular and Bold are different statics, drawn and measured as such:
/// Bold is wider. A family with only the regular static is the control:
/// bold text in it is the regular face at its own weight, which GDI does
/// not embolden, as wide as regular text.
#[test]
fn bold_draws_and_measures_wider_than_regular() {
    let _serial = serial();
    let typable = family("Typable Win Weights");
    let regular_only = FontFamily::Named(
        register_font("Typable Win Regular Only", FontSource::bytes(REGULAR)).unwrap(),
    );
    let driver = start(window(move || {
        Column::new()
            .child(Row::new().child(Text::new(TEXT).font_family(typable).font_size(13.0)))
            .child(Row::new().child(Text::new(TEXT).font_family(typable).font_size(13.0).bold()))
            .child(
                Row::new().child(
                    Text::new(TEXT)
                        .font_family(regular_only)
                        .font_size(13.0)
                        .bold(),
                ),
            )
            .into()
    }));
    let label = |n| driver.hwnd(nth(&driver, WidgetKind::Label, n)).unwrap();
    drawn(label(0)).is(REGULAR, 400);
    drawn(label(1)).is(BOLD, 700);
    drawn(label(2)).is(REGULAR, 400);
    let frame = |n| {
        driver
            .snapshot(nth(&driver, WidgetKind::Label, n))
            .unwrap()
            .frame
            .width
    };
    assert!(
        frame(1) > frame(0) + 5.0,
        "bold {}, regular {}",
        frame(1),
        frame(0)
    );
    assert_eq!(frame(2), frame(0), "regular-only bold");
    let gdi = measurer();
    let width = |family, bold| {
        gdi.measure(TEXT, &TextStyle::new(13.0).bold(bold).family(family), None)
            .width
    };
    assert!(width(typable, true) > width(typable, false) + 5.0);
    assert_eq!(width(regular_only, true), width(regular_only, false));
}

/// GDI's line height for Typable is its Windows metrics. Typable 0.301's
/// (usWinAscent 975, usWinDescent 275) are its typographic ones, so GDI's
/// lines are 1.25 em, each part rounded, as tall as Core Text's, Pango's
/// and headless's (docs/FONTS.md). 0.300's were 1150/450: 1.6 em.
#[test]
fn gdi_lines_are_as_tall_as_on_the_other_platforms() {
    let _serial = serial();
    let typable = family("Typable Win Lines");
    let gdi = measurer();
    let mut table = Vec::new();
    for (size, line) in [
        (11.0f32, 14.0),
        (13.0, 17.0),
        (14.0, 18.0),
        (17.0, 22.0),
        (28.0, 35.0),
    ] {
        let style = TextStyle::new(size).family(typable);
        // A `size` px em at 96 dpi (see `create_font`).
        let gdi_line = gdi.measure("Typable", &style, None).height;
        let typographic = aluminium_core::HeuristicMeasurer
            .measure("Typable", &style, None)
            .height;
        table.push(format!("{size}: GDI {gdi_line}, typographic {typographic}"));
        assert_eq!(gdi_line, line, "at {size}");
        assert_eq!(
            gdi_line,
            (0.975 * size).round() + (0.275 * size).round(),
            "at {size}"
        );
        assert_eq!(gdi_line, typographic, "at {size}");
        assert_eq!(
            gdi_line,
            GdiHeuristicMeasurer.measure("Typable", &style, None).height
        );
    }
    println!("{}", table.join("\n"));
}

/// What GDI makes of Typable's variable font installed for the user, with
/// no statics beside it (W6-F3, for Typable): the families and faces
/// `EnumFontFamiliesExW` lists, so whether its named instances are fonts
/// of their own, and the line height (`tmHeight + tmExternalLeading`) at
/// 11 px. The font is installed as Settings installs one for the current
/// user (the file under `%LOCALAPPDATA%\Microsoft\Windows\Fonts`, a value
/// under `HKCU\...\Fonts`, `AddFontResourceExW`) and uninstalled when the
/// test ends, failed or not.
#[test]
fn a_variable_font_installed_for_the_user_as_gdi_sees_it() {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_SUCCESS, LPARAM};
    use windows::Win32::Graphics::Gdi::{
        AddFontResourceExW, CreateFontW, EnumFontFamiliesExW, GetTextMetricsW,
        RemoveFontResourceExW, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
        DEFAULT_PITCH, ENUMLOGFONTEXW, FF_DONTCARE, FONT_RESOURCE_CHARACTERISTICS,
        OUT_DEFAULT_PRECIS, TEXTMETRICW,
    };
    use windows::Win32::System::Registry::{
        RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
    };

    let _serial = serial();
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    const KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Fonts";
    const VALUE: &str = "Typable Sans Variable W6-F3 (TrueType)";
    let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA"))
        .join(r"Microsoft\Windows\Fonts");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("TypableSans[wght,opsz,GRAD].ttf");
    assert!(!path.exists(), "{} is installed already", path.display());

    /// Uninstalls, in reverse order, whatever was installed.
    struct Installed {
        path: Vec<u16>,
        file: std::path::PathBuf,
        added: bool,
        registered: bool,
    }
    impl Drop for Installed {
        fn drop(&mut self) {
            let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
            // SAFETY: NUL-terminated strings that outlive the calls.
            unsafe {
                if self.added {
                    let _ = RemoveFontResourceExW(PCWSTR(self.path.as_ptr()), 0, None);
                }
                if self.registered {
                    let (key, value) = (wide(KEY), wide(VALUE));
                    let _ = RegDeleteKeyValueW(
                        HKEY_CURRENT_USER,
                        PCWSTR(key.as_ptr()),
                        PCWSTR(value.as_ptr()),
                    );
                }
            }
            let _ = std::fs::remove_file(&self.file);
        }
    }
    std::fs::write(&path, VARIABLE).unwrap();
    let mut installed = Installed {
        path: wide(path.to_str().unwrap()),
        file: path.clone(),
        added: false,
        registered: false,
    };
    let (key, value) = (wide(KEY), wide(VALUE));
    // SAFETY: NUL-terminated strings; the data is the path's UTF-16 with
    // its NUL, its length in bytes.
    let set = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            REG_SZ.0,
            Some(installed.path.as_ptr().cast()),
            (installed.path.len() * 2) as u32,
        )
    };
    assert_eq!(set, ERROR_SUCCESS);
    installed.registered = true;
    // SAFETY: a NUL-terminated path. Public (not FR_PRIVATE), as a user's
    // install is.
    let added = unsafe {
        AddFontResourceExW(
            PCWSTR(installed.path.as_ptr()),
            FONT_RESOURCE_CHARACTERISTICS(0),
            None,
        )
    };
    assert!(added > 0, "AddFontResourceExW added no font");
    installed.added = true;

    /// Each face listed: (family, full name, style, weight).
    type Listed = Vec<(String, String, String, i32)>;
    unsafe extern "system" fn each(
        font: *const LOGFONTW,
        _: *const TEXTMETRICW,
        _: u32,
        listed: LPARAM,
    ) -> i32 {
        // SAFETY: EnumFontFamiliesExW passes an ENUMLOGFONTEXW, and the
        // `Listed` below as `listed`.
        let (font, listed) = unsafe {
            (
                &*(font as *const ENUMLOGFONTEXW),
                &mut *(listed.0 as *mut Listed),
            )
        };
        let face = (
            face_name(&font.elfLogFont.lfFaceName),
            face_name(&font.elfFullName),
            face_name(&font.elfStyle),
            font.elfLogFont.lfWeight,
        );
        if face.0.starts_with("Typable") && !listed.contains(&face) {
            listed.push(face);
        }
        1
    }
    // SAFETY: a memory DC, deleted below.
    let hdc = unsafe { CreateCompatibleDC(None) };
    let enumerate = |face: &str| {
        let mut lf = LOGFONTW {
            lfCharSet: DEFAULT_CHARSET,
            ..Default::default()
        };
        for (to, from) in lf.lfFaceName.iter_mut().zip(face.encode_utf16()) {
            *to = from;
        }
        let mut listed = Listed::new();
        // SAFETY: a live DC; `listed` outlives the call.
        unsafe {
            EnumFontFamiliesExW(
                hdc,
                &lf,
                Some(each),
                LPARAM(&mut listed as *mut Listed as isize),
                0,
            );
        }
        listed
    };
    // Every family (an empty face name lists one face per family), then
    // every face of each Typable one.
    let families = enumerate("");
    let mut faces = Listed::new();
    for (family, ..) in &families {
        faces.extend(enumerate(family));
    }
    // GDI's line for a face name at an 11 px em (as `create_font` asks).
    let line = |face: &str, weight: i32| {
        let face = wide(face);
        // SAFETY: a NUL-terminated face name; the font is selected into
        // the memory DC, then deselected and deleted.
        unsafe {
            let font = CreateFontW(
                -11,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                PCWSTR(face.as_ptr()),
            );
            let prev = SelectObject(hdc, HGDIOBJ(font.0));
            let mut actual = [0u16; 32];
            GetTextFaceW(hdc, Some(&mut actual));
            let mut tm = TEXTMETRICW::default();
            assert!(GetTextMetricsW(hdc, &mut tm).as_bool());
            SelectObject(hdc, prev);
            let _ = DeleteObject(HGDIOBJ(font.0));
            (face_name(&actual), tm.tmHeight + tm.tmExternalLeading)
        }
    };
    let mut lines = vec![("Typable Sans".to_string(), 400, line("Typable Sans", 400))];
    lines.push(("Typable Sans".to_string(), 700, line("Typable Sans", 700)));
    for (family, _, _, weight) in &families {
        lines.push((family.clone(), *weight, line(family, *weight)));
    }
    // SAFETY: the memory DC made above, with its first font selected.
    unsafe {
        let _ = DeleteDC(hdc);
    }
    drop(installed);
    assert!(!path.exists());

    let report = format!(
        "families: {families:?}\nfaces: {faces:?}\nlines at 11 px (asked, weight, (drawn, line)): {lines:?}"
    );
    println!("{report}");
    // What GDI does on windows-2025 (W6-F3, docs/FONTS.md): each named
    // instance of `fvar` is a face. Regular and Bold are the styles of
    // "Typable Sans" (GDI's four-style family); every other instance is a
    // family of its own, named for it ("Typable Sans SemiBold"), with its
    // instance's weight. No instance for the optical size or grade axes.
    let weights = [
        ("Thin", 100),
        ("ExtraLight", 200),
        ("Light", 300),
        ("Regular", 400),
        ("Medium", 500),
        ("SemiBold", 600),
        ("ExtraBold", 800),
        ("Black", 900),
    ];
    let family_of = |style: &str| match style {
        "Regular" | "Bold" => "Typable Sans".to_string(),
        style => format!("Typable Sans {style}"),
    };
    let expected: Listed = weights
        .iter()
        .map(|&(style, weight)| {
            (
                family_of(style),
                format!("Typable Sans {style}"),
                style.to_string(),
                weight,
            )
        })
        .collect();
    assert_eq!(families, expected, "{report}");
    let mut expected_faces = expected.clone();
    expected_faces.insert(
        4,
        (
            "Typable Sans".to_string(),
            "Typable Sans Bold".to_string(),
            "Bold".to_string(),
            700,
        ),
    );
    assert_eq!(faces, expected_faces, "{report}");
    // GDI's line is 1.25 em, 14 px at 11, as with the statics, at every
    // instance: GDI selects each by its name, not a substitute.
    for (asked, _, (drawn, height)) in &lines {
        assert_eq!(asked, drawn, "{report}");
        assert_eq!(*height, 14, "{report}");
    }
}

/// The registry refuses a face whose tables overlap; the rebuild does not
/// rely on it, as each table is copied.
#[test]
fn a_font_whose_tables_add_up_to_more_than_the_file_is_not_rebuilt() {
    let rebuilt = private_font(REGULAR, "Rebuilt #1").expect("a font GDI can have");
    assert!(rebuilt.len() < REGULAR.len() + 1024);
    // The directory again at the end, with one record more: a table that is
    // the whole file.
    let count = u16::from_be_bytes([REGULAR[4], REGULAR[5]]);
    let records = &REGULAR[12..12 + usize::from(count) * 16];
    let mut file = REGULAR.to_vec();
    file[..4].copy_from_slice(b"ttcf");
    file[12..16].copy_from_slice(&(REGULAR.len() as u32).to_be_bytes());
    file.extend_from_slice(&REGULAR[..4]);
    for v in [count + 1, 0, 0, 0] {
        file.extend_from_slice(&v.to_be_bytes());
    }
    file.extend_from_slice(records);
    file.extend_from_slice(b"zzzz");
    for v in [0, 0, REGULAR.len() as u32] {
        file.extend_from_slice(&v.to_be_bytes());
    }
    assert_eq!(private_font(&file, "Rebuilt #2"), None);
}
