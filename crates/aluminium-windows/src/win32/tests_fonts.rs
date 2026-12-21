//! Native tests for app-bundled fonts on Win32 (W6-F1): a registered
//! family's static faces are registered with GDI privately and drawn by
//! name and weight; an unknown family is the UI face; a registration after
//! mount switches the label; tabular figures select the Tnum static.
//!
//! GDI's private fonts are per process, not per registry family, and the
//! interim Typable statics all call themselves "Typable Sans" (with
//! "Typable Sans Medium", "Typable Sans SemiBold" and the same again under
//! "Typable Sans Tnum"), so every test registers the same files; the
//! variable font, also "Typable Sans", is left out (GDI draws statics).

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::fonts::{register_font, FamilyId, FontSource};
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Figures, FontFamily, HeuristicMeasurer, TextMeasurer, TextStyle, WidgetKind,
};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, GetObjectW, GetTextFaceW, SelectObject, HGDIOBJ, LOGFONTW,
};
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_GETFONT};

use super::tests::{nth, serial, start, window, SETTLE};
use super::text::{ui_font_face, Win32Measurer};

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
const MEDIUM: &[u8] = font!("TypableSans-Medium.ttf");
const SEMIBOLD: &[u8] = font!("TypableSans-SemiBold.ttf");
const BOLD: &[u8] = font!("TypableSans-Bold.ttf");
/// The statics with tabular digits, family "Typable Sans Tnum".
const TNUM: &[u8] = font!("TypableSansTnum-Regular.ttf");
const TNUM_MEDIUM: &[u8] = font!("TypableSansTnum-Medium.ttf");
const TNUM_SEMIBOLD: &[u8] = font!("TypableSansTnum-SemiBold.ttf");
const TNUM_BOLD: &[u8] = font!("TypableSansTnum-Bold.ttf");

/// Typable's capitals and figures run wider than Segoe UI's.
const TEXT: &str = "WAVE 6 BUNDLES TYPABLE 2048";

/// The registry is process-wide: each test registers under a name of its
/// own (the files are the same; see the module doc).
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

/// The font a control draws with: the face it asked GDI for (the LOGFONT)
/// and the face GDI gave it (`GetTextFaceW`, which names a substitute when
/// the asked-for face is not installed), and its weight.
fn drawn(hwnd: HWND) -> (String, String, i32) {
    let mut lf = LOGFONTW::default();
    let mut actual = [0u16; 32];
    // SAFETY: a live control and its font; a temporary memory DC, deleted
    // below, with the previous font restored first.
    unsafe {
        let font = SendMessageW(hwnd, WM_GETFONT, Some(WPARAM(0)), Some(LPARAM(0)));
        let font = HGDIOBJ(font.0 as *mut _);
        let n = GetObjectW(
            font,
            std::mem::size_of_val(&lf) as i32,
            Some(&mut lf as *mut _ as *mut std::ffi::c_void),
        );
        assert!(n > 0, "the control has no font");
        let hdc = CreateCompatibleDC(None);
        let prev = SelectObject(hdc, font);
        GetTextFaceW(hdc, Some(&mut actual));
        SelectObject(hdc, prev);
        let _ = DeleteDC(hdc);
    }
    (face_name(&lf.lfFaceName), face_name(&actual), lf.lfWeight)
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
            // No static at 650: the nearest (CSS rules) is Bold.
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
    let faces: Vec<_> = (0..4).map(|n| drawn(label(n))).collect();
    let typable_sans = |w| ("Typable Sans".to_string(), "Typable Sans".to_string(), w);
    assert_eq!(faces[0], typable_sans(400));
    assert_eq!(
        faces[1],
        (
            "Typable Sans SemiBold".to_string(),
            "Typable Sans SemiBold".to_string(),
            600
        )
    );
    assert_eq!(faces[2], typable_sans(700));
    assert_eq!(faces[3], typable_sans(700));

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

/// GDI's advances are hinted to whole pixels and the headless measurer's
/// are not, so they agree within 3 pt and 5% wide (hinting moves small
/// sizes most: 4% at 11 pt). Heights differ by the
/// font: GDI's line is the face's usWinAscent + usWinDescent (1.6 em in
/// the interim build), the headless measurer's, like Core Text's and
/// Pango's, its typographic line (1.25 em). Layout follows the native
/// measurer, so what is drawn fits; F2 is to give the Windows metrics the
/// typographic line.
#[test]
fn headless_and_gdi_agree_on_a_registered_family() {
    let _serial = serial();
    let typable = family("Typable Win Agree");
    let gdi = measurer();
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
                let native = gdi.measure(text, &style, None);
                let tolerance = 3.0f32.max(native.width * 0.05);
                assert!(
                    (headless.width - native.width).abs() <= tolerance,
                    "{text:?} at {size} bold {bold}: headless {headless:?}, GDI {native:?}"
                );
                let win_line = (size * 1.6).ceil();
                assert!(
                    (native.height - win_line).abs() <= 1.0,
                    "{text:?} at {size}: GDI line {} (usWin metrics {win_line})",
                    native.height
                );
            }
        }
    }
}

#[test]
fn an_unknown_family_draws_and_measures_in_the_ui_face() {
    let _serial = serial();
    let unknown = FontFamily::named("Nobody Registered Win Sans");
    let driver = start(window(move || Text::new(TEXT).font_family(unknown).into()));
    let (asked, _, weight) = drawn(driver.hwnd(nth(&driver, WidgetKind::Label, 0)).unwrap());
    assert_eq!(asked, face_name(&ui_font_face()));
    assert_eq!(weight, 400);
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
        drawn(driver.hwnd(id).unwrap()).0,
        face_name(&ui_font_face())
    );

    register_font("Late Win Sans", FontSource::bytes(REGULAR)).unwrap();
    let batch = driver.core().flush();
    driver.apply_mutations(batch).unwrap();
    driver.pump(SETTLE);

    let (asked, actual, _) = drawn(driver.hwnd(id).unwrap());
    assert_eq!(
        (asked.as_str(), actual.as_str()),
        ("Typable Sans", "Typable Sans")
    );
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
    let face = |name: &str, weight| (name.to_string(), name.to_string(), weight);
    assert_eq!(drawn(label(0)), face("Typable Sans Tnum", 400));
    assert_eq!(drawn(label(1)), face("Typable Sans", 400));
    assert_eq!(drawn(label(2)), face("Typable Sans Tnum Medium", 500));
    assert_eq!(drawn(label(3)), face("Typable Sans Tnum", 700));

    let gdi = measurer();
    for weight in [400, 500, 600, 700] {
        let digits = |figures| {
            let style = TextStyle::new(13.0)
                .weight(FontWeight(weight))
                .family(typable)
                .figures(figures);
            (
                gdi.measure("1111", &style, None).width,
                gdi.measure("0000", &style, None).width,
            )
        };
        let (ones, zeros) = digits(Figures::Tabular);
        assert_eq!(ones, zeros, "tabular digits share one advance at {weight}");
        let (ones, zeros) = digits(Figures::Proportional);
        assert!(
            ones < zeros,
            "proportional ones are narrower at {weight}: {ones} vs {zeros}"
        );
    }
}
