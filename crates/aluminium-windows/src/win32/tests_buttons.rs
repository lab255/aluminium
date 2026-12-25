//! Native tests for the drawn push button (`button.rs`) and for when the
//! focus visual shows (`cues.rs`), read from captured pixels. The colours
//! expected are WinUI's published ones (`Button_themeresources.xaml`)
//! composited over the window's face, at 100, 150 and 200 percent.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Appearance, WidgetId, WidgetKind, WindowId};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateCompatibleDC, DeleteDC, DrawTextW, SelectObject, DT_CALCRECT,
    DT_NOPREFIX, HGDIOBJ, SYS_COLOR_INDEX,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, VK_SPACE, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, BM_SETSTATE, SPI_SETHIGHCONTRAST, WM_GETFONT, WM_MOUSEMOVE, WM_SETTINGCHANGE,
};

use super::appearance::{high_contrast, ACCENT_OVERRIDE, CONTRAST_THEME};
use super::driver::Win32TestDriver;
use super::tests::{nth, screen_rect, serial, start, SETTLE};
use super::tests_interaction::button_named;
use super::tests_primitives::capture;

const W: WindowId = WindowId(1);
const SCALES: [f32; 3] = [1.0, 1.5, 2.0];

/// Restores the overrides a test sets, however it ends.
struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        ACCENT_OVERRIDE.with(|a| a.set(None));
        CONTRAST_THEME.with(|t| t.set(None));
    }
}

/// What a button shows, in its own pixels.
struct Shot {
    w: i32,
    h: i32,
    scale: f32,
    pixels: Vec<u32>,
}

impl Shot {
    fn of(driver: &Win32TestDriver, id: WidgetId) -> Shot {
        let window = driver.window_hwnd(W).unwrap();
        let rect = screen_rect(driver.hwnd(id).unwrap());
        let mut origin = POINT::default();
        // SAFETY: a plain query on a live window.
        let _ = unsafe { ClientToScreen(window, &mut origin) };
        let (x0, y0) = (rect.left - origin.x, rect.top - origin.y);
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        let (cw, ch, all) = capture(window);
        assert!(
            x0 >= 0 && y0 >= 0 && x0 + w <= cw && y0 + h <= ch,
            "the button is not wholly inside its window"
        );
        let pixels = (0..w * h)
            .map(|i| all[((y0 + i / w) * cw + x0 + i % w) as usize])
            .collect();
        let scale = driver.window_scale(W);
        Shot {
            w,
            h,
            scale,
            pixels,
        }
    }

    fn at(&self, x: i32, y: i32) -> u32 {
        self.pixels[(y * self.w + x) as usize]
    }

    /// The fill: halfway down, 7 points in, left of any label.
    fn fill(&self) -> u32 {
        self.at((7.0 * self.scale) as i32, self.h / 2)
    }

    /// The border's outermost row, halfway along the top and the bottom.
    fn edges(&self) -> (u32, u32) {
        (self.at(self.w / 2, 0), self.at(self.w / 2, self.h - 1))
    }

    /// The clear space left and right of the label, in points: the columns
    /// of the middle half that are all fill, but for the border's.
    fn clear_sides(&self) -> (f32, f32) {
        let fill = self.fill();
        let border = (2.0 * self.scale).ceil() as i32;
        let inked = |x: &i32| (self.h / 4..self.h * 3 / 4).any(|y| off(self.at(*x, y), fill) > 24);
        let first = (border..self.w).find(inked).expect("a label");
        let last = (0..self.w - border).rev().find(inked).expect("a label");
        (
            first as f32 / self.scale,
            (self.w - 1 - last) as f32 / self.scale,
        )
    }

    /// The label's pixel nearest `want`, and how far off it is.
    fn label(&self, want: u32) -> (u32, u32) {
        let inset = (10.0 * self.scale) as i32;
        (inset..self.w - inset)
            .flat_map(|x| (self.h / 4..self.h * 3 / 4).map(move |y| (x, y)))
            .map(|(x, y)| self.at(x, y))
            .map(|p| (off(p, want), p))
            .min()
            .map(|(by, p)| (p, by))
            .expect("a label")
    }
}

/// The largest difference between two colours' channels.
fn off(a: u32, b: u32) -> u32 {
    [16, 8, 0]
        .map(|s| ((a >> s) & 0xFF).abs_diff((b >> s) & 0xFF))
        .into_iter()
        .max()
        .unwrap()
}

#[track_caller]
fn assert_near(what: &str, got: u32, want: u32) {
    assert!(off(got, want) <= 3, "{what}: {got:06X}, want {want:06X}");
}

/// A button of every style, one of each disabled.
fn styles() -> App {
    App::new().window(
        Window::new("Buttons", || {
            let row = |on: bool| {
                let button = move |name: &str| {
                    Button::new(if on {
                        name.to_string()
                    } else {
                        format!("No {name}")
                    })
                    .enabled(on)
                };
                Row::new()
                    .gap(8.0)
                    .child(button("Bordered"))
                    .child(button("Prominent").button_style(ButtonStyle::Prominent))
                    .child(button("Plain").button_style(ButtonStyle::Plain))
                    .child(button("Link").button_style(ButtonStyle::Link))
            };
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(row(true))
                .child(row(false))
                .child(Row::new().child(Button::new("Default").role(ButtonRole::Default)))
                .into()
        })
        .size(480.0, 180.0),
    )
}

/// The pointer over `hwnd`, its button down if `down`. Sent, not posted:
/// the real cursor is elsewhere, and the button is told so once it pumps.
fn point_at(hwnd: HWND, down: bool) {
    // SAFETY: plain messages to a live button of this thread.
    unsafe {
        SendMessageW(
            hwnd,
            WM_MOUSEMOVE,
            None,
            Some(LPARAM((10 << 16 | 10) as isize)),
        );
        SendMessageW(
            hwnd,
            BM_SETSTATE,
            Some(WPARAM(usize::from(down))),
            Some(LPARAM(0)),
        );
    }
}

/// Every style and state has WinUI's fill, label and border, in light and
/// dark and at each scale.
#[test]
fn buttons_have_winuis_colours_in_every_style_and_state() {
    let _serial = serial();
    if high_contrast() {
        return; // `a_contrast_theme_…` is this test's twin
    }
    let _restore = Restore;
    ACCENT_OVERRIDE.with(|a| a.set(Some(Rgba::rgb(0x00, 0x5F, 0xB8))));
    let mut driver = start(styles());
    // Rest, pointer over, pressed, disabled.
    type Fills = [(&'static str, [u32; 4]); 4];
    let light: Fills = [
        ("Bordered", [0xFBFBFB, 0xF6F6F6, 0xF5F5F5, 0xF5F5F5]),
        ("Prominent", [0x005FB8, 0x186EBE, 0x317DC4, 0xBFBFBF]),
        ("Plain", [0xF3F3F3, 0xEAEAEA, 0xEDEDED, 0xF3F3F3]),
        ("Link", [0xF3F3F3, 0xEAEAEA, 0xEDEDED, 0xF3F3F3]),
    ];
    let dark: Fills = [
        ("Bordered", [0x2D2D2D, 0x323232, 0x272727, 0x2A2A2A]),
        ("Prominent", [0x669FD4, 0x5F93C2, 0x5886B0, 0x434343]),
        ("Plain", [0x202020, 0x2D2D2D, 0x292929, 0x202020]),
        ("Link", [0x202020, 0x2D2D2D, 0x292929, 0x202020]),
    ];
    // The labels at rest.
    let light_labels = [0x1B1B1B, 0xFFFFFF, 0x1B1B1B, 0x005FB8];
    let dark_labels = [0xFFFFFF, 0x000000, 0xFFFFFF, 0x99EBFF];
    // The outermost row of the border at the top and at the bottom.
    let light_edges = [(0xE5E5E5, 0xCCCCCC), (0x146CBE, 0x00396E)];
    let dark_edges = [(0x353535, 0x303030), (0x72A7D7, 0x5889B7)];
    for (appearance, fills, labels, edges) in [
        (Appearance::Light, light, light_labels, light_edges),
        (Appearance::Dark, dark, dark_labels, dark_edges),
    ] {
        driver.set_system_appearance(Some(appearance));
        for scale in SCALES {
            driver.simulate_scale(W, scale).unwrap();
            driver.pump(SETTLE);
            for (n, (name, want)) in fills.iter().enumerate() {
                let case = format!("{name}, {appearance:?} at {scale}");
                let id = button_named(&driver, name);
                let hwnd = driver.hwnd(id).unwrap();
                let rest = Shot::of(&driver, id);
                assert_near(&format!("{case}: fill"), rest.fill(), want[0]);
                let (label, by) = rest.label(labels[n]);
                assert!(
                    by <= 80,
                    "{case}: label {label:06X}, want {:06X}",
                    labels[n]
                );
                if let Some((top, bottom)) = edges.get(n) {
                    let got = rest.edges();
                    assert_near(&format!("{case}: top edge"), got.0, *top);
                    assert_near(&format!("{case}: bottom edge"), got.1, *bottom);
                }
                point_at(hwnd, false);
                let over = Shot::of(&driver, id).fill();
                assert_near(&format!("{case}: pointer over"), over, want[1]);
                point_at(hwnd, true);
                let pressed = Shot::of(&driver, id).fill();
                assert_near(&format!("{case}: pressed"), pressed, want[2]);
                point_at(hwnd, false);
                driver.pump(SETTLE);
                let disabled = button_named(&driver, &format!("No {name}"));
                let disabled = Shot::of(&driver, disabled).fill();
                assert_near(&format!("{case}: disabled"), disabled, want[3]);
            }
        }
    }
    driver.set_system_appearance(None);
}

/// The window's default button is filled with the accent, and stays so
/// while another button has the focus, as WinUI's does.
#[test]
fn the_default_button_is_filled_with_the_accent() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let _restore = Restore;
    ACCENT_OVERRIDE.with(|a| a.set(Some(Rgba::rgb(0x00, 0x5F, 0xB8))));
    let mut driver = start(styles());
    driver.set_system_appearance(Some(Appearance::Light));
    driver.pump(SETTLE);
    let default = button_named(&driver, "Default");
    let other = button_named(&driver, "Bordered");
    assert_near("at rest", Shot::of(&driver, default).fill(), 0x005FB8);
    driver.perform(other, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_near("another", Shot::of(&driver, default).fill(), 0x005FB8);
    assert_near("focused", Shot::of(&driver, other).fill(), 0xFBFBFB);
    driver.set_system_appearance(None);
}

/// A button is its label and WinUI's `ButtonPadding` and border, 12 points
/// each side, and 32 points tall, so the label keeps clear of the border.
#[test]
fn a_button_keeps_winuis_padding_round_its_label() {
    let _serial = serial();
    let mut driver = start(styles());
    for scale in SCALES {
        driver.simulate_scale(W, scale).unwrap();
        driver.pump(SETTLE);
        for name in ["Bordered", "Prominent"] {
            let id = button_named(&driver, name);
            let hwnd = driver.hwnd(id).unwrap();
            let shot = Shot::of(&driver, id);
            let text = text_width(hwnd, name) as f32 / scale;
            let (w, h) = (shot.w as f32 / scale, shot.h as f32 / scale);
            assert!(
                (w - text - 24.0).abs() <= 2.0 && (h - 32.0).abs() <= 1.0,
                "{name} at {scale}: {w} by {h} points round {text}"
            );
            let (left, right) = shot.clear_sides();
            assert!(
                left >= 11.0 && right >= 11.0,
                "{name} at {scale}: {left} and {right} points clear"
            );
        }
    }
}

/// `text`'s width in `hwnd`'s font, in pixels.
fn text_width(hwnd: HWND, text: &str) -> i32 {
    let mut rect = RECT::default();
    let mut text: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: a memory DC of our own; the font, the control's, is selected
    // out of it again.
    unsafe {
        let font = SendMessageW(hwnd, WM_GETFONT, None, None);
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, HGDIOBJ(font.0 as *mut _));
        DrawTextW(dc, &mut text, &mut rect, DT_CALCRECT | DT_NOPREFIX);
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
    }
    rect.right
}

/// In a contrast theme buttons have the theme's own colours, by the
/// `HighContrast` resources of WinUI's button.
#[test]
fn a_contrast_theme_paints_buttons_in_its_own_colours() {
    use windows::Win32::Graphics::Gdi::{
        COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
        COLOR_HOTLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT,
    };
    static THEME: [(SYS_COLOR_INDEX, Rgba); 8] = [
        (COLOR_WINDOW, Rgba::rgb(0x00, 0x00, 0x00)),
        (COLOR_WINDOWTEXT, Rgba::rgb(0xFF, 0xFF, 0xFF)),
        (COLOR_HIGHLIGHT, Rgba::rgb(0xD6, 0xB4, 0xFD)),
        (COLOR_HIGHLIGHTTEXT, Rgba::rgb(0x2B, 0x2B, 0x2B)),
        (COLOR_BTNFACE, Rgba::rgb(0x00, 0x00, 0x00)),
        (COLOR_BTNTEXT, Rgba::rgb(0xFF, 0xEE, 0x32)),
        (COLOR_GRAYTEXT, Rgba::rgb(0xA6, 0xA6, 0xA6)),
        (COLOR_HOTLIGHT, Rgba::rgb(0x80, 0x80, 0xFF)),
    ];
    let _serial = serial();
    let _restore = Restore;
    let mut driver = start(styles());
    CONTRAST_THEME.with(|t| t.set(Some(&THEME)));
    let tops = [
        driver.window_hwnd(W).unwrap(),
        driver.session().shared.state.borrow().broadcast_hwnd,
    ];
    for top in tops {
        // SAFETY: a plain message to a live window of this thread.
        unsafe {
            SendMessageW(
                top,
                WM_SETTINGCHANGE,
                Some(WPARAM(SPI_SETHIGHCONTRAST.0 as usize)),
                Some(LPARAM(0)),
            );
        }
    }
    driver.pump(SETTLE);
    // Fill, border and label: at rest, with the pointer over it, disabled.
    let cases = [
        (
            "Bordered",
            [
                (0x000000, 0xFFEE32, 0xFFEE32),
                (0x2B2B2B, 0xD6B4FD, 0xD6B4FD),
                (0x000000, 0xA6A6A6, 0xA6A6A6),
            ],
        ),
        (
            "Prominent",
            [
                (0xD6B4FD, 0xD6B4FD, 0x2B2B2B),
                (0xFFEE32, 0xD6B4FD, 0x000000),
                (0x000000, 0xA6A6A6, 0xA6A6A6),
            ],
        ),
    ];
    let check = |what: String, shot: Shot, (fill, border, label): (u32, u32, u32)| {
        assert_near(&format!("{what}: fill"), shot.fill(), fill);
        assert_near(&format!("{what}: border"), shot.edges().0, border);
        let (got, by) = shot.label(label);
        assert!(by <= 80, "{what}: label {got:06X}, want {label:06X}");
    };
    for (name, [rest, over, disabled]) in cases {
        let id = button_named(&driver, name);
        check(format!("{name} at rest"), Shot::of(&driver, id), rest);
        point_at(driver.hwnd(id).unwrap(), false);
        check(format!("{name} pointed at"), Shot::of(&driver, id), over);
        driver.pump(SETTLE);
        let id = button_named(&driver, &format!("No {name}"));
        check(format!("{name} disabled"), Shot::of(&driver, id), disabled);
    }
}

/// Whether `id` shows the focus visual: its outer stroke along the middle
/// of the left edge, `0x1A1A1A` or so on a light window.
fn ringed(driver: &Win32TestDriver, id: WidgetId) -> bool {
    let shot = Shot::of(driver, id);
    (shot.h * 3 / 8..shot.h * 5 / 8).all(|y| shot.at(0, y) & 0xFF < 0x40)
}

/// The focus visual is on the focused button alone, comes with the
/// keyboard and goes with the pointer.
#[test]
fn the_focus_visual_follows_the_keyboard_and_leaves_with_the_pointer() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let mut driver = start(styles());
    driver.set_system_appearance(Some(Appearance::Light));
    driver.pump(SETTLE);
    let first = button_named(&driver, "Bordered");
    let plain = button_named(&driver, "Plain");
    let click = |driver: &mut Win32TestDriver, id: WidgetId| {
        let frame = driver.snapshot(id).unwrap().frame;
        let shot = screen_rect(driver.hwnd(id).unwrap());
        let mut origin = POINT::default();
        // SAFETY: a plain query on a live window.
        let _ = unsafe { ClientToScreen(driver.window_hwnd(W).unwrap(), &mut origin) };
        let scale = driver.window_scale(W);
        let at = (
            (shot.left - origin.x) as f32 / scale + frame.width / 2.0,
            (shot.top - origin.y) as f32 / scale + frame.height / 2.0,
        );
        let left = PointerButton::Primary;
        driver.pointer_down(W, at, left, Modifiers::NONE).unwrap();
        driver.pointer_up(W, at, left, Modifiers::NONE).unwrap();
        driver.pump(SETTLE);
    };
    click(&mut driver, first);
    assert!(!ringed(&driver, first), "a click shows no focus visual");
    // To "Prominent", then to "Plain".
    for from in [first, button_named(&driver, "Prominent")] {
        driver.press_key(from, VK_TAB.0);
        driver.pump(SETTLE);
    }
    assert_eq!(driver.focused(), Some(plain));
    assert!(ringed(&driver, plain), "Tab shows it on what it focused");
    assert!(!ringed(&driver, first), "and nowhere else");
    click(&mut driver, plain);
    assert!(!ringed(&driver, plain), "the pointer takes it away");
}

/// Windows gives a container the focus of a focused control that is
/// removed from it. The container is not a control, and shows no frame.
#[test]
fn a_container_left_with_the_focus_shows_no_focus_visual() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let mut driver = start(
        App::new().window(
            Window::new("Container", || {
                let shown = signal(true);
                Surface::new()
                    .width(200.0)
                    .height(120.0)
                    .child(show(
                        move || shown.get(),
                        move || {
                            Button::new("Stop")
                                .width(100.0)
                                .on_click(move || shown.set(false))
                                .into()
                        },
                    ))
                    .into()
            })
            .size(300.0, 200.0),
        ),
    );
    driver.set_system_appearance(Some(Appearance::Light));
    let button = button_named(&driver, "Stop");
    let surface = nth(&driver, WidgetKind::Surface, 0);
    let hwnd = driver.hwnd(surface).unwrap();
    // Tab shows the focus visual, and comes back to the only button.
    driver.perform(button, NativeAction::Focus);
    driver.press_key(button, VK_TAB.0);
    driver.pump(SETTLE);
    assert!(ringed(&driver, button), "the button is focused by keyboard");
    // Its own press removes it.
    driver.press_key(button, VK_SPACE.0);
    driver.pump(SETTLE);
    assert!(driver.hwnd(button).is_none(), "the button is gone");
    // SAFETY: a plain query.
    assert_eq!(unsafe { GetFocus() }, hwnd, "Windows moved the focus");
    assert!(!ringed(&driver, surface), "a frame round the container");
}
