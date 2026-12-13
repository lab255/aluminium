//! Native tests for type: numeric font weights, line height and the
//! Fluent layout metrics.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::WidgetKind;
use aluminium_core::{LayoutMetrics, PlatformMetrics};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{GetObjectW, HFONT, HGDIOBJ, LOGFONTW};
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_GETFONT};

use super::tests::{nth, serial, start, window};
use super::text::{text_metrics, ui_font_face};
use crate::logic::to_px;

/// The LOGFONT of the font a control draws with.
fn logfont(hwnd: HWND) -> LOGFONTW {
    let mut lf = LOGFONTW::default();
    // SAFETY: a live control; lf is valid for writes of its own size.
    unsafe {
        let font = SendMessageW(hwnd, WM_GETFONT, Some(WPARAM(0)), Some(LPARAM(0)));
        let n = GetObjectW(
            HGDIOBJ(font.0 as *mut _),
            std::mem::size_of_val(&lf) as i32,
            Some(&mut lf as *mut _ as *mut std::ffi::c_void),
        );
        assert!(n > 0, "the control has no font");
    }
    lf
}

#[test]
fn labels_render_numeric_weights() {
    let _serial = serial();
    let driver = start(window(|| {
        Column::new()
            .child(Text::new("Regular"))
            .child(Text::new("Light").weight(FontWeight::LIGHT))
            .child(Text::new("Semibold").weight(FontWeight::SEMIBOLD))
            .child(Text::new("Bold").bold())
            // The later weight setter wins over `bold`.
            .child(Text::new("Medium").bold().weight(FontWeight::MEDIUM))
            .into()
    }));
    let weights: Vec<i32> = (0..5)
        .map(|n| logfont(driver.hwnd(nth(&driver, WidgetKind::Label, n)).unwrap()).lfWeight)
        .collect();
    assert_eq!(weights, [400, 300, 600, 700, 500]);
}

#[test]
fn a_line_height_spaces_the_painted_lines_and_the_frame_holds_them() {
    let _serial = serial();
    let text = "The quick brown fox jumps over the lazy dog, then naps in the sun.";
    let driver = start(window(move || {
        Column::new()
            .padding(8.0)
            .child(Text::new(text).wrap().line_height(1.5).width(120.0))
            .child(Text::new("One line").line_height(2.0))
            .child(Text::new(text).wrap().width(120.0))
            // Hard breaks stay; nothing is ellipsized without `End`.
            .child(Text::new("One\nTwo").line_height(1.5))
            .child(
                Text::new("A long unwrapped line")
                    .line_height(1.5)
                    .width(40.0),
            )
            .into()
    }));
    let natural_hwnd = driver.hwnd(nth(&driver, WidgetKind::Label, 2)).unwrap();
    // SAFETY: plain queries on a live label; the memory DC is deleted
    // below and the label's font is only selected for the metrics.
    let (dpi, tm_height) = unsafe {
        let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(natural_hwnd);
        let font = SendMessageW(natural_hwnd, WM_GETFONT, Some(WPARAM(0)), Some(LPARAM(0)));
        let hdc = windows::Win32::Graphics::Gdi::CreateCompatibleDC(None);
        let tm = text_metrics(hdc, HFONT(font.0 as *mut _)).expect("metrics");
        let _ = windows::Win32::Graphics::Gdi::DeleteDC(hdc);
        (dpi, tm.tmHeight)
    };

    let spaced = nth(&driver, WidgetKind::Label, 0);
    let lines = driver
        .rendered_lines(spaced)
        .expect("a spaced label paints itself");
    assert!(lines.len() >= 3, "wraps at 120pt: {lines:?}");
    assert_eq!(lines.join(" "), text, "every word is drawn once");
    let frame = driver.snapshot(spaced).unwrap().frame;
    // Expected spacing worked out here, not with the production helper.
    let step = (tm_height as f32 * 1.5).round() as i32;
    let tops = driver.rendered_line_tops(spaced).unwrap();
    assert!(
        tops.windows(2).all(|t| t[1] - t[0] == step),
        "line tops {tops:?} are {step}px apart ({tm_height}px font line)"
    );
    assert!(
        (to_px(frame.height, dpi) - step * lines.len() as i32).abs() <= 1,
        "frame {frame:?} holds {} lines of {step}px at {dpi} DPI",
        lines.len()
    );

    let single = nth(&driver, WidgetKind::Label, 1);
    assert_eq!(
        driver.rendered_lines(single),
        Some(vec!["One line".to_string()])
    );
    let frame = driver.snapshot(single).unwrap().frame;
    assert!((to_px(frame.height, dpi) - tm_height * 2).abs() <= 1);

    // Review finding 3: a line height never changes the text shown.
    let hard = nth(&driver, WidgetKind::Label, 3);
    assert_eq!(
        driver.rendered_lines(hard),
        Some(vec!["One".to_string(), "Two".to_string()]),
        "hard line breaks stay, without an ellipsis"
    );
    let frame = driver.snapshot(hard).unwrap().frame;
    assert!(
        (to_px(frame.height, dpi) - 2 * step).abs() <= 1,
        "frame {frame:?}"
    );
    let narrow = nth(&driver, WidgetKind::Label, 4);
    assert_eq!(
        driver.rendered_lines(narrow),
        Some(vec!["A long unwrapped line".to_string()]),
        "Truncation::None draws no ellipsis"
    );

    // The natural line height stays with the STATIC.
    let natural = nth(&driver, WidgetKind::Label, 2);
    assert_eq!(driver.rendered_lines(natural), None);
}

#[test]
fn the_layout_metrics_are_fluents() {
    let _serial = serial();
    // SAFETY: NULL module name = handle of the test executable.
    let module = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }
        .expect("module handle");
    let metrics = super::metrics::Win32Metrics::measure(module.into(), &ui_font_face(), 96);
    assert_eq!(metrics.layout_metrics(), LayoutMetrics::windows());
}
