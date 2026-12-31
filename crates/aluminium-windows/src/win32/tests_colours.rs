//! Native tests for phase 5e-1's colours, read from captured pixels in
//! light and dark: a divider is Fluent's divider stroke (R5-W18), and a
//! placeholder is the palette's placeholder colour at 4.5:1 on its field
//! (R5-W19), in a text input and in the command bar's search field.

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Appearance, Rgba, WidgetKind, WindowId};

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use super::driver::Win32TestDriver;
use super::palette::{high_contrast, sys_color, Palette};
use super::tests::{nth, serial, start, SETTLE};
use super::tests_primitives::capture;
use crate::logic::contrast_ratio;

const W: WindowId = WindowId(1);

fn rgba(c: u32) -> Rgba {
    Rgba::rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn near(c: Rgba, want: Rgba, by: u8) -> bool {
    [(c.r, want.r), (c.g, want.g), (c.b, want.b)]
        .iter()
        .all(|(a, b)| a.abs_diff(*b) <= by)
}

/// The window's client area as painted, and `control`'s client area in
/// its pixels.
fn shot(driver: &Win32TestDriver, control: HWND) -> (i32, Vec<u32>, RECT) {
    shot_of(driver, control, false)
}

/// As [`shot`], with `control`'s whole window rectangle (`whole`: its
/// non-client edge included) rather than its client area.
fn shot_of(driver: &Win32TestDriver, control: HWND, whole: bool) -> (i32, Vec<u32>, RECT) {
    let window = driver.window_hwnd(W).unwrap();
    let (w, _, pixels) = capture(window);
    let mut origin = POINT::default();
    let mut at = POINT::default();
    let mut client = RECT::default();
    // SAFETY: plain queries on live windows; the out-parameters are valid.
    unsafe {
        let _ = ClientToScreen(window, &mut origin);
        let _ = ClientToScreen(control, &mut at);
        let _ = GetClientRect(control, &mut client);
    }
    if whole {
        let screen = super::tests::screen_rect(control);
        let rect = RECT {
            left: screen.left - origin.x,
            top: screen.top - origin.y,
            right: screen.right - origin.x,
            bottom: screen.bottom - origin.y,
        };
        return (w, pixels, rect);
    }
    let (dx, dy) = (at.x - origin.x, at.y - origin.y);
    let rect = RECT {
        left: client.left + dx,
        top: client.top + dy,
        right: client.right + dx,
        bottom: client.bottom + dy,
    };
    (w, pixels, rect)
}

/// The palettes a test runs in: light and dark, through the system
/// appearance (a contrast theme overrides both: then only its own).
fn palettes(driver: &mut Win32TestDriver, each: &mut dyn FnMut(&mut Win32TestDriver, Palette)) {
    if high_contrast() {
        each(driver, Palette::HighContrast);
        return;
    }
    for (appearance, palette) in [
        (Appearance::Light, Palette::Light),
        (Appearance::Dark, Palette::Dark),
    ] {
        driver.set_system_appearance(Some(appearance));
        driver.pump(SETTLE);
        let st = driver.session().shared.state.borrow();
        assert_eq!(Palette::of(&st, W), palette, "the window follows");
        drop(st);
        each(driver, palette);
    }
    driver.set_system_appearance(None);
}

/// R5-W18: a divider is Fluent's `DividerStrokeColorDefault` over the page
/// (about #E5E5E5 in light, #323232 in dark), not the etched line's
/// #A0A0A0 in both: the drawn split's pane divider, as in every gallery
/// and showcase scene, and a divider between rows of a page.
#[test]
fn a_divider_is_fluents_divider_stroke_in_light_and_dark() {
    let _serial = serial();
    let mut driver = start(
        App::new().window(
            Window::new("Divider", || {
                SplitView::new()
                    .pane(Pane::new(Column::new().child(Text::new("Sidebar"))).size(140.0))
                    .pane(Pane::new(
                        Column::new()
                            .padding(12.0)
                            .child(Text::new("Above"))
                            .child(Divider::new())
                            .child(Text::new("Below")),
                    ))
                    .into()
            })
            .size(420.0, 200.0),
        ),
    );
    let dividers: Vec<HWND> = (0..2)
        .map(|n| {
            driver
                .hwnd(nth(&driver, WidgetKind::Divider, n))
                .expect("a divider")
        })
        .collect();
    palettes(&mut driver, &mut |driver, palette| {
        for (n, divider) in dividers.iter().enumerate() {
            let (w, pixels, r) = shot_of(driver, *divider, true);
            assert!(r.right > r.left && r.bottom > r.top, "divider {n}: {r:?}");
            let x = (r.left + r.right - 1) / 2;
            let y = (r.top + r.bottom - 1) / 2;
            let got = rgba(pixels[(y * w + x) as usize]);
            let want = super::divider::color(palette, palette.face());
            assert!(
                near(got, want, 2),
                "{palette:?}, divider {n} {r:?}: {got:?}, want {want:?}"
            );
            assert!(
                !near(got, Rgba::rgb(160, 160, 160), 8),
                "{palette:?}, divider {n}: not the etched grey"
            );
            if palette != Palette::HighContrast {
                // Quiet on the page: under 1.4:1 (the etched line was
                // 2.4:1 on the light page and 6.2:1 on the dark one).
                let ratio = contrast_ratio(got, palette.face());
                assert!(ratio < 1.4, "{palette:?}: {ratio:.2}:1 on the page");
            }
        }
    });
    assert!(driver.take_error().is_none());
}

/// The pixel of `rect` that contrasts most with `fill`, and its ratio.
fn strongest(w: i32, pixels: &[u32], rect: RECT, fill: Rgba) -> (Rgba, f64) {
    let mut best = (fill, 1.0);
    for y in rect.top..rect.bottom {
        for x in rect.left..rect.right {
            let c = rgba(pixels[(y * w + x) as usize]);
            let ratio = contrast_ratio(c, fill);
            if ratio > best.1 {
                best = (c, ratio);
            }
        }
    }
    best
}

/// Check the placeholder painted in `edit` (empty, unfocused) in
/// `palette`: its ink is the palette's placeholder colour over the field,
/// at 4.5:1 at least.
fn check_placeholder(driver: &Win32TestDriver, edit: HWND, palette: Palette, what: &str) {
    let (w, pixels, r) = shot(driver, edit);
    // The field's own fill, at the client area's top-left corner.
    let fill = rgba(pixels[((r.top + 1) * w + r.left + 1) as usize]);
    let (ink, ratio) = strongest(w, &pixels, r, fill);
    let want = super::palette::composite(super::placeholder::color(palette), fill);
    assert!(
        ratio >= 4.5,
        "{what}, {palette:?}: the placeholder {ink:?} on {fill:?} is {ratio:.2}:1"
    );
    assert!(
        near(ink, want, 24),
        "{what}, {palette:?}: the placeholder is {ink:?}, want {want:?} on {fill:?}"
    );
}

/// R5-W19: a text field's placeholder takes the palette's placeholder
/// colour (`TextFillColorSecondary`; `WindowText` in a contrast theme), not
/// the cue banner's #575757, which was 1.6:1 to 1.9:1 on a dark field. The
/// cue banner is still the field's placeholder for UI Automation.
#[test]
fn a_text_fields_placeholder_reads_on_its_field_in_light_and_dark() {
    let _serial = serial();
    let mut driver = start(
        App::new().window(
            Window::new("Placeholder", || {
                Column::new()
                    .padding(12.0)
                    .child(Button::new("First"))
                    .child(TextInput::new().placeholder("name@example.com"))
                    .child(SecureInput::new().placeholder("Password"))
                    .into()
            })
            .size(320.0, 200.0),
        ),
    );
    let text = driver
        .hwnd(nth(&driver, WidgetKind::TextInput, 0))
        .expect("a text input");
    let secure = driver
        .hwnd(nth(&driver, WidgetKind::SecureInput, 0))
        .expect("a secure input");
    palettes(&mut driver, &mut |driver, palette| {
        check_placeholder(driver, text, palette, "a text input");
        check_placeholder(driver, secure, palette, "a secure input");
    });
    assert_eq!(
        super::placeholder::cue_banner(text).map(|c| String::from_utf16_lossy(&c)),
        Some("name@example.com".to_owned())
    );
    assert!(driver.take_error().is_none());
}

/// R5-W19: the command bar's search field, on every scene's bar, too.
#[test]
fn the_search_fields_placeholder_reads_on_its_field_in_light_and_dark() {
    use super::tests_command_bar::{bar_app, search_id, Log};
    let _serial = serial();
    let mut driver = start(bar_app(Log::default(), signal(false), signal(false), 640.0));
    let search = search_id(&driver);
    let edit = {
        let st = driver.session().shared.state.borrow();
        st.shell.windows[&W.0]
            .bar
            .as_ref()
            .and_then(|b| b.field(search))
            .map(|f| f.edit)
            .expect("a search field")
    };
    palettes(&mut driver, &mut |driver, palette| {
        check_placeholder(driver, edit, palette, "the search field");
    });
    assert!(driver.take_error().is_none());
}

/// A disabled field's placeholder is dimmer than an enabled field's:
/// `TextFillColorDisabled` over the field (the contrast theme's
/// `GrayText`, which reads on its field), not the ordinary text colour the
/// parent sets for a disabled `EDIT` (`WM_CTLCOLORSTATIC`), which drew it
/// black in light and near white in dark, brighter than the enabled one.
#[test]
fn a_disabled_fields_placeholder_is_dimmer_than_an_enabled_ones() {
    let _serial = serial();
    let mut driver = start(
        App::new().window(
            Window::new("Disabled placeholder", || {
                Column::new()
                    .padding(12.0)
                    .child(Button::new("First"))
                    .child(TextInput::new().placeholder("Name"))
                    .child(TextInput::new().placeholder("Name").enabled(false))
                    .into()
            })
            .size(320.0, 200.0),
        ),
    );
    let field = |n| {
        driver
            .hwnd(nth(&driver, WidgetKind::TextInput, n))
            .expect("a text input")
    };
    let (enabled, disabled) = (field(0), field(1));
    palettes(&mut driver, &mut |driver, palette| {
        let ink = |edit| {
            let (w, pixels, r) = shot(driver, edit);
            let fill = rgba(pixels[((r.top + 1) * w + r.left + 1) as usize]);
            let (ink, ratio) = strongest(w, &pixels, r, fill);
            (ink, ratio, fill)
        };
        let (on_ink, on, on_fill) = ink(enabled);
        let (got, off, fill) = ink(disabled);
        if palette == Palette::HighContrast {
            // W6-S2b: painted, the enabled placeholder is WindowText and
            // the disabled one GrayText.
            use windows::Win32::Graphics::Gdi::{COLOR_GRAYTEXT, COLOR_WINDOWTEXT};
            let text = super::palette::composite(sys_color(COLOR_WINDOWTEXT), on_fill);
            let gray = super::palette::composite(sys_color(COLOR_GRAYTEXT), fill);
            assert!(
                near(on_ink, text, 24),
                "the enabled placeholder is {on_ink:?}, want WindowText {text:?}"
            );
            assert!(
                near(got, gray, 24),
                "the disabled placeholder is {got:?}, want GrayText {gray:?}"
            );
        }
        let want = super::palette::composite(super::placeholder::disabled_color(palette), fill);
        assert!(
            near(got, want, 24),
            "{palette:?}: the disabled placeholder is {got:?}, want {want:?} on {fill:?}"
        );
        if palette == Palette::HighContrast {
            assert!(
                off >= 4.5,
                "{palette:?}: the disabled placeholder {got:?} on {fill:?} is {off:.2}:1"
            );
        } else {
            assert!(
                off < on,
                "{palette:?}: the disabled placeholder ({off:.2}:1) is not dimmer than the \
                 enabled one ({on:.2}:1)"
            );
        }
    });
    // The command bar's search field picks its placeholder the same way.
    for palette in [Palette::Light, Palette::Dark] {
        let ratio = |enabled| {
            let [fill, _, placeholder] =
                super::command_bar::field_colors(palette, false, false, enabled);
            contrast_ratio(placeholder, fill)
        };
        assert!(
            ratio(false) < ratio(true),
            "{palette:?}: a disabled search field's placeholder is not dimmer"
        );
    }
    assert!(driver.take_error().is_none());
}

/// R5-W18, R5-W19, W6-S2b: under a contrast theme the divider and a
/// disabled field's placeholder are the theme's `GrayText`, which a
/// contrast theme sets apart from its `Window` colour; an enabled field's
/// placeholder is `WindowText`, as the Fluent preset's `Placeholder` token
/// resolves there (GrayText is the theme's disabled text). The command
/// bar's search field paints the same pair.
#[test]
fn a_contrast_theme_draws_dividers_and_placeholders_in_gray_text() {
    use windows::Win32::Graphics::Gdi::{COLOR_GRAYTEXT, COLOR_WINDOWTEXT};
    let gray = sys_color(COLOR_GRAYTEXT);
    let text = sys_color(COLOR_WINDOWTEXT);
    let hc = Palette::HighContrast;
    assert_eq!(super::divider::stroke(hc), gray);
    assert_eq!(super::placeholder::color(hc), text);
    assert_eq!(super::placeholder::color_for(hc, true), text);
    assert_eq!(super::placeholder::disabled_color(hc), gray);
    assert_eq!(super::placeholder::color_for(hc, false), gray);
    for (enabled, want) in [(true, text), (false, gray)] {
        let [fill, _, placeholder] = super::command_bar::field_colors(hc, false, false, enabled);
        assert_eq!(
            placeholder,
            super::palette::composite(want, fill),
            "the search field's placeholder, enabled {enabled}"
        );
    }
}
