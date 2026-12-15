//! The AppKit text measurer against AppKit's own controls.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, Prop};
use aluminium_core::{FontFamily, TextMeasurer, TextStyle, WindowId};
use aluminium_macos::MacTextMeasurer;

use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSBitmapImageRep, NSDeviceRGBColorSpace, NSFont, NSFontWeightBold, NSFontWeightRegular,
    NSLineBreakMode, NSTextField,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use super::common::{driver, find_text, make_key, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "measure::realigning_a_selected_label_realigns_its_editor",
        realigning_a_selected_label_realigns_its_editor,
    ),
    (
        "measure::a_three_word_wrapping_label_at_width_one_is_its_longest_word",
        a_three_word_wrapping_label_at_width_one_is_its_longest_word,
    ),
    (
        "measure::wrapping_breaks_where_appkit_breaks",
        wrapping_breaks_where_appkit_breaks,
    ),
    (
        "measure::measured_sizes_match_label_cells",
        measured_sizes_match_label_cells,
    ),
    (
        "measure::a_label_draws_all_its_text_in_its_measured_size",
        a_label_draws_all_its_text_in_its_measured_size,
    ),
    (
        "measure::a_selected_centred_label_keeps_its_lines",
        a_selected_centred_label_keeps_its_lines,
    ),
];

fn style(size: f32, bold: bool, family: FontFamily) -> TextStyle {
    TextStyle::new(size).bold(bold).family(family)
}

/// The core's min-content probe: a wrapping label measured at width 1. The
/// result must be at least as wide as its longest word, not one character
/// per line.
fn a_three_word_wrapping_label_at_width_one_is_its_longest_word() {
    let measurer = MacTextMeasurer::new();
    let style = TextStyle::default();
    let text = "Wrap these words";
    let longest = ["Wrap", "these", "words"]
        .iter()
        .map(|word| measurer.measure(word, &style, None).width)
        .fold(0.0f32, f32::max);
    let line = measurer.measure("Wrap", &style, None).height;

    let size = measurer.measure(text, &style, Some(1.0));
    assert!(
        size.width >= longest,
        "measured {size:?} at width 1; the longest word is {longest} wide"
    );
    // One word per line, not one character per line.
    assert!(
        size.height <= 3.0 * line + 1.0,
        "measured {size:?} at width 1; three lines are {} tall",
        3.0 * line
    );
}

fn label(text: &str, style: &TextStyle) -> objc2::rc::Retained<NSTextField> {
    let mtm = MainThreadMarker::new().expect("main thread");
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    // SAFETY: plain CGFloat constants exported by AppKit.
    let weight = if style.is_bold() {
        unsafe { NSFontWeightBold }
    } else {
        unsafe { NSFontWeightRegular }
    };
    let size = f64::from(style.size);
    let font = match style.family {
        FontFamily::Mono => NSFont::monospacedSystemFontOfSize_weight(size, weight),
        _ => NSFont::systemFontOfSize_weight(size, weight),
    };
    label.setFont(Some(&font));
    label
}

/// The horizontal padding a label cell adds around its text (2pt line
/// fragment padding per side). The core adds the same amount to every label
/// (`layout::chrome_insets`) and asks the measurer to wrap at the frame
/// width minus it.
const LABEL_INSET: f32 = 4.0;

/// What the measurer reports, plus the core's label inset, is what a label
/// cell needs: unwrapped, the label's `fittingSize` (and at least its
/// fractional `cellSize`, so nothing clips); wrapped into a frame of width
/// `w`, the height `cellSizeForBounds:` reports at `w`, within that width.
fn measured_sizes_match_label_cells() {
    let measurer = MacTextMeasurer::new();
    let mut wrapped_comparisons = 0;
    for style in [
        style(13.0, false, FontFamily::System),
        style(13.0, true, FontFamily::System),
        style(20.0, false, FontFamily::System),
        style(11.0, false, FontFamily::Mono),
    ] {
        for text in [
            "Hello",
            "Save changes?",
            "The quick brown fox jumps over the lazy dog",
            "Settings could not be saved because the disk is full.",
        ] {
            let what = format!(
                "{text:?} at {}pt bold={} {:?}",
                style.size,
                style.is_bold(),
                style.family
            );
            let field = label(text, &style);
            let cell = field.cell().expect("cell");
            let measured = measurer.measure(text, &style, None);
            let fitting = field.fittingSize();
            let cell_size = cell.cellSize();
            assert!(
                ((measured.width + LABEL_INSET) as f64 - fitting.width).abs() <= 1.0,
                "{what}: measured {measured:?} + {LABEL_INSET} vs fittingSize {fitting:?}"
            );
            assert!(
                (measured.width + LABEL_INSET) as f64 >= cell_size.width,
                "{what}: measured {measured:?} + {LABEL_INSET} would clip cellSize {cell_size:?}"
            );
            assert_eq!(measured.height as f64, fitting.height, "{what}: height");

            field.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
            for fraction in [0.75, 0.5, 0.35] {
                let frame_width = ((measured.width + LABEL_INSET) * fraction).round();
                let wrapped = measurer.measure(text, &style, Some(frame_width - LABEL_INSET));
                if wrapped.width + LABEL_INSET > frame_width {
                    // Narrower than the longest word: the measurer widens to
                    // it, and the core gives the label that width instead.
                    continue;
                }
                let bounds = NSRect::new(
                    NSPoint::new(0.0, 0.0),
                    NSSize::new(f64::from(frame_width), 1.0e6),
                );
                let cell_wrapped = cell.cellSizeForBounds(bounds);
                assert_eq!(
                    wrapped.height as f64, cell_wrapped.height,
                    "{what} in a {frame_width}pt frame: measured {wrapped:?}, cell {cell_wrapped:?}"
                );
                assert!(
                    cell_wrapped.width <= f64::from(frame_width),
                    "{what}: the cell wrapped wider than its {frame_width}pt frame"
                );
                wrapped_comparisons += 1;
            }
        }
    }
    assert!(
        wrapped_comparisons >= 24,
        "only {wrapped_comparisons} wrapped cases compared"
    );
}

/// Wrapped measurements break where AppKit's text system breaks: Thai at
/// its dictionary word boundaries, text at explicit zero-width spaces,
/// Chinese and Japanese between characters (keeping punctuation with its
/// neighbour), and a long word nowhere.
///
/// Each case is measured just wider than its widest word, where AppKit
/// wraps it word by word without splitting any. The measurer must not
/// widen beyond that width (its longest-word floor must not join words
/// that AppKit can break apart), and the label cell must need exactly the
/// measured height in the frame the core then gives it.
fn wrapping_breaks_where_appkit_breaks() {
    let measurer = MacTextMeasurer::new();
    let style = TextStyle::default();
    let cases: [(&str, &[&str]); 4] = [
        ("ภาษาไทยภาษาไทย", &["ภาษา", "ไทย"]),
        ("one\u{200b}two\u{200b}three", &["one", "two", "three"]),
        ("日本語テキスト、です。", &["ト、", "す。"]),
        ("Wrap these words", &["Wrap", "these", "words"]),
    ];
    for (text, words) in cases {
        let widest = words
            .iter()
            .map(|word| measurer.measure(word, &style, None).width)
            .fold(0.0f32, f32::max);
        let width = widest + 1.0;
        let measured = measurer.measure(text, &style, Some(width));
        assert!(
            measured.width <= width,
            "{text:?} at width {width}: measured {measured:?}, wider than AppKit needs"
        );
        let field = label(text, &style);
        field.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        let cell = field.cell().expect("cell");
        let frame_width = f64::from(width + LABEL_INSET);
        let bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(frame_width, 1.0e6));
        let needed = cell.cellSizeForBounds(bounds);
        assert_eq!(
            measured.height as f64, needed.height,
            "{text:?} at width {width}: measured {measured:?}, the label cell needs {needed:?} \
             in a {frame_width}pt frame"
        );
    }

    // A word with no break opportunity is never split: at width 1 it is
    // its own width, on one line.
    let word = "Supercalifragilisticexpialidocious";
    let natural = measurer.measure(word, &style, None);
    let measured = measurer.measure(word, &style, Some(1.0));
    assert_eq!(measured, natural, "{word:?} at width 1");
}

/// The ink of `field` at `scale` device pixels per point, one sum of alpha
/// for each pixel row that has any. The sums say nothing of where in its row the text
/// is, so a frame with room to spare can be compared with a tight one.
fn ink_rows(field: &NSTextField, scale: isize) -> Vec<u64> {
    let bounds = field.bounds();
    let (w, h) = (bounds.size.width as isize, bounds.size.height as isize);
    // SAFETY: null planes ask the rep to allocate its own; the format is a
    // standard 8-bit RGBA one.
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            w * scale,
            h * scale,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }
    .expect("a bitmap");
    rep.setSize(bounds.size);
    field.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
    let stride = rep.bytesPerRow() as usize;
    // SAFETY: the rep owns `stride * rows` bytes of meshed RGBA.
    let data =
        unsafe { std::slice::from_raw_parts(rep.bitmapData(), stride * rep.pixelsHigh() as usize) };
    data.chunks(stride)
        .map(|row| {
            row[..(w * scale) as usize * 4]
                .chunks(4)
                .map(|p| u64::from(p[3]))
                .sum()
        })
        .filter(|&sum| sum > 0)
        .collect()
}

/// Run `f` on the native label showing `text`, with its frame set to
/// `size` for the time.
fn at_size<R>(field: &NSTextField, size: NSSize, f: impl FnOnce(&NSTextField) -> R) -> R {
    let was = field.frame().size;
    field.setFrameSize(size);
    let out = f(field);
    field.setFrameSize(was);
    out
}

/// Every label the backend makes draws all of its text in the size the
/// core gives it, the measured text plus the label's inset: on one line
/// and wrapped, at the leading, centre and trailing edge, in regular and
/// bold, at 1x and 2x. A frame with room to spare must show no more ink.
/// (AppKit insets centred text further than other text. A centred label
/// wrapped, clipped or truncated 4pt early and lost its last word.)
fn a_label_draws_all_its_text_in_its_measured_size() {
    const TEXTS: [&str; 3] = [
        "55%",
        "Select a note, or create a new one.",
        "Could not be saved because the disk is full, yjg\u{c5}.",
    ];
    let measurer = MacTextMeasurer::new();
    let mut compared = 0;
    for size in [11.0f32, 12.0, 13.0, 15.0, 22.0] {
        for bold in [false, true] {
            for align in [TextAlign::Start, TextAlign::Center, TextAlign::End] {
                for (wrap, truncation) in [
                    (false, Truncation::None),
                    (false, Truncation::End),
                    (true, Truncation::None),
                    (true, Truncation::End),
                ] {
                    let driver = driver(
                        App::new().window(
                            Window::new("Measured", move || {
                                let mut column = Column::new().align(Align::Start);
                                for text in TEXTS {
                                    let mut label = Text::new(text)
                                        .font_size(size)
                                        .align_text(align)
                                        .truncation(truncation);
                                    if bold {
                                        label = label.bold();
                                    }
                                    column = column.child(if wrap { label.wrap() } else { label });
                                }
                                column.into()
                            })
                            .size(900.0, 400.0),
                        ),
                    );
                    for text in TEXTS {
                        let what = format!(
                            "{text:?} {size}pt bold={bold} {align:?} wrap={wrap} {truncation:?}"
                        );
                        let id = find_text(&driver, text);
                        let field = driver.view(id).unwrap().downcast::<NSTextField>().unwrap();
                        let style = style(size, bold, FontFamily::System);
                        let measured = measurer.measure(text, &style, None);
                        let frame = field.frame().size;
                        assert_eq!(
                            (frame.width, frame.height),
                            (
                                f64::from(measured.width + LABEL_INSET),
                                f64::from(measured.height)
                            ),
                            "{what}: the core's frame"
                        );
                        let needs = field
                            .cell()
                            .unwrap()
                            .cellSizeForBounds(NSRect::new(NSPoint::ZERO, frame));
                        assert!(
                            needs.width <= frame.width && needs.height <= frame.height,
                            "{what}: the label needs {needs:?} of {frame:?}"
                        );
                        for scale in [1, 2] {
                            // An even amount keeps centred text on the same
                            // pixel phase.
                            let roomy = NSSize::new(frame.width + 40.0, frame.height + 40.0);
                            assert_eq!(
                                ink_rows(&field, scale),
                                at_size(&field, roomy, |f| ink_rows(f, scale)),
                                "{what} at {scale}x: text is missing in its own size"
                            );
                            compared += 1;
                        }
                        if !wrap {
                            continue;
                        }
                        // Wrapped narrower: every line shows in the height
                        // measured at that width.
                        for fraction in [0.75f32, 0.5] {
                            let width = (measured.width * fraction).round();
                            let wrapped = measurer.measure(text, &style, Some(width));
                            if wrapped.width > width {
                                continue; // narrower than a word
                            }
                            let width = f64::from(width + LABEL_INSET);
                            let tight = NSSize::new(width, f64::from(wrapped.height));
                            let tall = NSSize::new(width, tight.height + 40.0);
                            for scale in [1, 2] {
                                assert_eq!(
                                    at_size(&field, tight, |f| ink_rows(f, scale)),
                                    at_size(&field, tall, |f| ink_rows(f, scale)),
                                    "{what} at {scale}x in {tight:?}: a line is missing"
                                );
                                compared += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(compared > 1000, "only {compared} drawings compared");
}

/// Selecting a centred label's text puts the window's field editor over
/// it, which must break its lines where the label does.
fn a_selected_centred_label_keeps_its_lines() {
    const TEXT: &str = "Select a note, or create a new one.";
    let mut driver = driver(App::new().window(Window::new("Selected", || {
        Column::new()
            .align(Align::Start)
            .child(
                Text::new(TEXT)
                    .wrap()
                    .align_text(TextAlign::Center)
                    .selectable(true),
            )
            .into()
    })));
    make_key(&mut driver, WindowId(1));
    let field: Retained<NSTextField> = driver
        .view(find_text(&driver, TEXT))
        .unwrap()
        .downcast()
        .unwrap();
    // SAFETY: no sender is needed to select the text.
    unsafe { field.selectText(None) };
    let editor = field
        .currentEditor()
        .expect("the label's text is selected")
        .downcast::<objc2_app_kit::NSTextView>()
        .expect("a text view");
    // SAFETY: the layout manager and container belong to the editor, which
    // outlives their use here.
    let used = unsafe {
        let layout = editor.layoutManager().expect("a layout manager");
        let container = editor.textContainer().expect("a container");
        layout.ensureLayoutForTextContainer(&container);
        layout.usedRectForTextContainer(&container)
    };
    assert!(
        used.size.height <= field.frame().size.height + 1.0,
        "the selected text takes {used:?} of {:?}",
        field.frame()
    );
}

/// Changing the alignment of a label whose text is selected shows at once:
/// the editor that draws the selection takes the new alignment and the room
/// that goes with it, and the selection stays.
fn realigning_a_selected_label_realigns_its_editor() {
    const TEXT: &str = "Select a note, or create a new one.";
    let mut driver = driver(App::new().window(Window::new("Realigned", || {
        Column::new()
            .align(Align::Start)
            .child(Text::new(TEXT).wrap().selectable(true))
            .into()
    })));
    make_key(&mut driver, WindowId(1));
    let id = find_text(&driver, TEXT);
    let field: Retained<NSTextField> = driver.view(id).unwrap().downcast().unwrap();
    // SAFETY: no sender is needed to select the text.
    unsafe { field.selectText(None) };
    let editor = field.currentEditor().expect("selected");
    let range = objc2_foundation::NSRange::new(2, 5);
    editor.setSelectedRange(range);
    let start = editor.frame().size.width;
    let mut widths = Vec::new();
    for (align, native) in [
        (TextAlign::Center, objc2_app_kit::NSTextAlignment::Center),
        (TextAlign::End, objc2_app_kit::NSTextAlignment::Right),
        (TextAlign::Start, objc2_app_kit::NSTextAlignment::Natural),
    ] {
        driver.apply(vec![Mutation::SetProp {
            id,
            prop: Prop::Align(align),
        }]);
        driver.pump(SETTLE);
        let now = field.currentEditor().expect("still selected");
        assert_eq!(now.alignment(), native, "{align:?}");
        assert_eq!(now.selectedRange(), range, "{align:?}: the selection");
        widths.push(now.frame().size.width);
    }
    assert_eq!(widths[1..], [start, start], "{widths:?}");
    assert_eq!(field.stringValue().to_string(), TEXT);
}
