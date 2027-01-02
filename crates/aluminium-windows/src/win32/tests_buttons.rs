//! Native tests for the drawn push button (`button.rs`) and for when the
//! focus visual shows (`cues.rs`), read from captured pixels. The colours
//! expected are WinUI's published ones (`Button_themeresources.xaml`)
//! composited over the window's face, at 100, 150 and 200 percent, but for
//! the accent and `Link`, which are this backend's (WinUI's shades of them,
//! asked for in `docs/design/WAVE4B.md`, are still to come).

use std::cell::RefCell;

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Appearance, Key, MenuPresentation, WidgetId, WidgetKind, WindowId};

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC,
    DeleteObject, DrawTextW, FillRect, GetBitmapBits, GetDC, RedrawWindow, ReleaseDC, SelectObject,
    UpdateWindow, DT_CALCRECT, DT_NOPREFIX, HGDIOBJ, RDW_INVALIDATE, RDW_UPDATENOW, SRCCOPY,
    SYS_COLOR_INDEX,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS, GR_USEROBJECTS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, VK_DOWN, VK_ESCAPE, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, PostMessageW, SendMessageW, SetWindowTextW, BM_SETSTATE, SPI_SETHIGHCONTRAST,
    WM_CONTEXTMENU, WM_GETFONT, WM_MOUSEMOVE, WM_PAINT, WM_SETTINGCHANGE,
};

use crate::command_bar_logic::Slot;

use super::button::button_proc;
use super::comctl::comctl32;
use super::driver::Win32TestDriver;
use super::driver_toolbar::ToolbarFocus;
use super::palette::{high_contrast, ACCENT_OVERRIDE, CONTRAST_THEME};
use super::tests::{nth, screen_rect, serial, start, SETTLE};
use super::tests_command_bar::{bar_app, item, Log};
use super::tests_drawn_menu_bar;
use super::tests_drawn_menus::{shown, to_front, until};
use super::tests_interaction::button_named;
use super::tests_primitives::{capture, focus_cues};
use super::window::focus_cues_shown;

const W: WindowId = WindowId(1);
const SCALES: [f32; 3] = [1.0, 1.5, 2.0];

/// Restores the overrides and failures a test sets, however it ends.
pub(super) struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        ACCENT_OVERRIDE.with(|a| a.set(None));
        CONTRAST_THEME.with(|t| t.set(None));
        super::draw::DRAWS_LEFT.with(|d| d.set(usize::MAX));
        super::buffer::FAIL_COPY.with(|f| f.set(false));
    }
}

/// What a button shows, in its own pixels.
pub(super) struct Shot {
    pub(super) w: i32,
    pub(super) h: i32,
    pub(super) scale: f32,
    pixels: Vec<u32>,
}

impl Shot {
    pub(super) fn of(driver: &Win32TestDriver, id: WidgetId) -> Shot {
        Shot::at_screen(driver, screen_rect(driver.hwnd(id).unwrap()))
    }

    /// What window 1 shows in `rect`, in screen pixels.
    pub(super) fn at_screen(driver: &Win32TestDriver, rect: RECT) -> Shot {
        let window = driver.window_hwnd(W).unwrap();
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

    pub(super) fn at(&self, x: i32, y: i32) -> u32 {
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

    /// The label's ink: in each channel (ClearType covers them apart), the
    /// value furthest from the fill, where a stem covers the most of it.
    fn label(&self) -> u32 {
        let inset = (10.0 * self.scale) as i32;
        let fill = self.fill();
        [0xFF0000, 0xFF00, 0xFF]
            .map(|channel| {
                (inset..self.w - inset)
                    .flat_map(|x| (self.h / 4..self.h * 3 / 4).map(move |y| (x, y)))
                    .map(|(x, y)| self.at(x, y) & channel)
                    .max_by_key(|p| p.abs_diff(fill & channel))
                    .expect("a label")
            })
            .into_iter()
            .sum()
    }

    /// Whether it has the focus visual: its outer stroke along the middle
    /// of the left edge, `0x1A1A1A` or so on a light window.
    fn ringed(&self) -> bool {
        (self.h * 3 / 8..self.h * 5 / 8).all(|y| self.at(0, y) & 0xFF < 0x40)
    }
}

/// `label` is ink of colour `want` on `fill`: never past it, and at least
/// two thirds of the way there (a thin stem does not cover a pixel).
#[track_caller]
fn assert_ink(what: &str, shot: &Shot, want: u32) {
    let (fill, label) = (shot.fill(), shot.label());
    for s in [16, 8, 0] {
        let channel = |c: u32| ((c >> s) & 0xFF) as i32;
        let (from, to, got) = (channel(fill), channel(want), channel(label));
        let (reach, went) = ((to - from).abs(), (got - from) * (to - from).signum());
        assert!(
            (reach * 2 / 3 - 4..=reach + 4).contains(&went) || reach == 0,
            "{what}: label {label:06X} on {fill:06X}, want {want:06X}"
        );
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

/// Every style and state has its fill, label and border, in light and dark
/// and at each scale: WinUI's, over this backend's accent and link colour.
#[test]
fn buttons_have_their_colours_in_every_style_and_state() {
    let _serial = serial();
    if high_contrast() {
        return; // `a_contrast_theme_…` is this test's twin
    }
    let _restore = Restore;
    ACCENT_OVERRIDE.with(|a| a.set(Some(Rgba::rgb(0x00, 0x5F, 0xB8))));
    let mut driver = start(styles());
    /// The fill, the label, and the border's outermost row at the top and
    /// at the bottom.
    type Look = (u32, u32, (u32, u32));
    /// Rest, pointer over, pressed, disabled.
    type Style = (&'static str, [Look; 4]);
    // A borderless button's edge is its fill.
    let flat = |fill, label| (fill, label, (fill, fill));
    let light: [Style; 4] = [
        (
            "Bordered",
            [
                (0xFBFBFB, 0x1B1B1B, (0xE5E5E5, 0xCCCCCC)),
                (0xF6F6F6, 0x1A1A1A, (0xE5E5E5, 0xCCCCCC)),
                (0xF5F5F5, 0x5D5D5D, (0xE5E5E5, 0xE5E5E5)),
                (0xF5F5F5, 0x9D9D9D, (0xE5E5E5, 0xE5E5E5)),
            ],
        ),
        (
            "Prominent",
            [
                (0x005FB8, 0xFFFFFF, (0x146CBE, 0x00396E)),
                (0x186EBE, 0xFFFFFF, (0x2A79C3, 0x0E4272)),
                flat(0x317DC4, 0xC1D8ED),
                flat(0xBFBFBF, 0xFFFFFF),
            ],
        ),
        (
            "Plain",
            [
                flat(0xF3F3F3, 0x1A1A1A),
                flat(0xEAEAEA, 0x191919),
                flat(0xEDEDED, 0x5A5A5A),
                flat(0xF3F3F3, 0x9B9B9B),
            ],
        ),
        (
            "Link",
            [
                flat(0xF3F3F3, 0x005FB8),
                flat(0xEAEAEA, 0x005FB8),
                flat(0xEDEDED, 0x005FB8),
                flat(0xF3F3F3, 0x9B9B9B),
            ],
        ),
    ];
    let dark: [Style; 4] = [
        (
            "Bordered",
            [
                (0x2D2D2D, 0xFFFFFF, (0x353535, 0x303030)),
                (0x323232, 0xFFFFFF, (0x353535, 0x303030)),
                (0x272727, 0xCECECE, (0x303030, 0x303030)),
                (0x2A2A2A, 0x787878, (0x303030, 0x303030)),
            ],
        ),
        (
            "Prominent",
            [
                (0x669FD4, 0x000000, (0x72A7D7, 0x5889B7)),
                (0x5F93C2, 0x000000, (0x6C9BC7, 0x527FA7)),
                flat(0x5886B0, 0x2C4358),
                flat(0x434343, 0xA6A6A6),
            ],
        ),
        (
            "Plain",
            [
                flat(0x202020, 0xFFFFFF),
                flat(0x2D2D2D, 0xFFFFFF),
                flat(0x292929, 0xCECECE),
                flat(0x202020, 0x717171),
            ],
        ),
        (
            "Link",
            [
                flat(0x202020, 0x99EBFF),
                flat(0x2D2D2D, 0x99EBFF),
                flat(0x292929, 0x99EBFF),
                flat(0x202020, 0x717171),
            ],
        ),
    ];
    let check = |case: String, shot: Shot, (fill, label, edges): Look| {
        assert_near(&format!("{case}: fill"), shot.fill(), fill);
        assert_ink(&case, &shot, label);
        let got = shot.edges();
        assert_near(&format!("{case}: top edge"), got.0, edges.0);
        assert_near(&format!("{case}: bottom edge"), got.1, edges.1);
    };
    for (appearance, styles) in [(Appearance::Light, light), (Appearance::Dark, dark)] {
        driver.set_system_appearance(Some(appearance));
        for scale in SCALES {
            driver.simulate_scale(W, scale).unwrap();
            driver.pump(SETTLE);
            for (name, [rest, over, pressed, disabled]) in styles {
                let case = |state| format!("{name} {state}, {appearance:?} at {scale}");
                let id = button_named(&driver, name);
                let hwnd = driver.hwnd(id).unwrap();
                check(case("at rest"), Shot::of(&driver, id), rest);
                point_at(hwnd, false);
                check(case("pointed at"), Shot::of(&driver, id), over);
                point_at(hwnd, true);
                check(case("pressed"), Shot::of(&driver, id), pressed);
                point_at(hwnd, false);
                driver.pump(SETTLE);
                let id = button_named(&driver, &format!("No {name}"));
                check(case("disabled"), Shot::of(&driver, id), disabled);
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

/// Put `driver`'s windows in a contrast theme, until [`Restore`] drops.
pub(super) fn use_contrast_theme(driver: &mut Win32TestDriver) {
    use windows::Win32::Graphics::Gdi::{
        COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
        COLOR_HOTLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT,
    };
    static THEME: [(SYS_COLOR_INDEX, Rgba); 8] = [
        (COLOR_WINDOW, Rgba::rgb(0x10, 0x10, 0x10)),
        (COLOR_WINDOWTEXT, Rgba::rgb(0xFF, 0xFF, 0xFF)),
        (COLOR_HIGHLIGHT, Rgba::rgb(0xD6, 0xB4, 0xFD)),
        (COLOR_HIGHLIGHTTEXT, Rgba::rgb(0x2B, 0x2B, 0x2B)),
        (COLOR_BTNFACE, Rgba::rgb(0x00, 0x00, 0x00)),
        (COLOR_BTNTEXT, Rgba::rgb(0xFF, 0xEE, 0x32)),
        (COLOR_GRAYTEXT, Rgba::rgb(0xA6, 0xA6, 0xA6)),
        (COLOR_HOTLIGHT, Rgba::rgb(0x80, 0x80, 0xFF)),
    ];
    CONTRAST_THEME.with(|t| t.set(Some(&THEME)));
    let tops = [
        driver.window_hwnd(W).unwrap(),
        driver.session().shared.shell_state().broadcast_hwnd,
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
}

/// In a contrast theme buttons have the theme's own colours, by the
/// `HighContrast` resources of WinUI's button.
#[test]
fn a_contrast_theme_paints_buttons_in_its_own_colours() {
    let _serial = serial();
    let _restore = Restore;
    let mut driver = start(styles());
    use_contrast_theme(&mut driver);
    // Fill, border and label: at rest, pointed at, pressed, disabled.
    let standard = [
        (0x000000, 0xFFEE32, 0xFFEE32),
        (0x2B2B2B, 0xD6B4FD, 0xD6B4FD),
        (0x2B2B2B, 0x2B2B2B, 0xD6B4FD),
        (0x000000, 0xA6A6A6, 0xA6A6A6),
    ];
    let accent = [
        (0xD6B4FD, 0xD6B4FD, 0x2B2B2B),
        (0xFFEE32, 0xD6B4FD, 0x000000),
        (0x000000, 0xD6B4FD, 0xD6B4FD),
        (0x000000, 0xA6A6A6, 0xA6A6A6),
    ];
    // On the window's colour, which is not the face behind it.
    let link = [0x8080FF, 0xFFFFFF, 0xD6B4FD, 0xA6A6A6].map(|label| (0x101010, 0x101010, label));
    let check = |what: String, shot: Shot, (fill, border, label): (u32, u32, u32)| {
        assert_near(&format!("{what}: fill"), shot.fill(), fill);
        assert_near(&format!("{what}: border"), shot.edges().0, border);
        assert_ink(&what, &shot, label);
    };
    for (name, [rest, over, pressed, disabled]) in [
        ("Bordered", standard),
        ("Prominent", accent),
        ("Plain", standard),
        ("Link", link),
    ] {
        let id = button_named(&driver, name);
        let hwnd = driver.hwnd(id).unwrap();
        check(format!("{name} at rest"), Shot::of(&driver, id), rest);
        point_at(hwnd, false);
        check(format!("{name} pointed at"), Shot::of(&driver, id), over);
        point_at(hwnd, true);
        check(format!("{name} pressed"), Shot::of(&driver, id), pressed);
        point_at(hwnd, false);
        driver.pump(SETTLE);
        let id = button_named(&driver, &format!("No {name}"));
        check(format!("{name} disabled"), Shot::of(&driver, id), disabled);
    }
}

/// Whether `id` shows the focus visual.
fn ringed(driver: &Win32TestDriver, id: WidgetId) -> bool {
    Shot::of(driver, id).ringed()
}

/// Press and release the primary button in the middle of `rect`, in screen
/// pixels.
pub(super) fn click(driver: &mut Win32TestDriver, rect: RECT) {
    let mut origin = POINT::default();
    // SAFETY: a plain query on a live window.
    let _ = unsafe { ClientToScreen(driver.window_hwnd(W).unwrap(), &mut origin) };
    let scale = driver.window_scale(W);
    let at = (
        ((rect.left + rect.right) / 2 - origin.x) as f32 / scale,
        ((rect.top + rect.bottom) / 2 - origin.y) as f32 / scale,
    );
    let left = PointerButton::Primary;
    driver.pointer_down(W, at, left, Modifiers::NONE).unwrap();
    driver.pointer_up(W, at, left, Modifiers::NONE).unwrap();
    driver.pump(SETTLE);
}

pub(super) fn click_on(driver: &mut Win32TestDriver, id: WidgetId) {
    click(driver, screen_rect(driver.hwnd(id).unwrap()));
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
    click_on(&mut driver, first);
    assert!(!ringed(&driver, first), "a click shows no focus visual");
    // To "Prominent", then to "Plain".
    for from in [first, button_named(&driver, "Prominent")] {
        driver.press_key(from, VK_TAB.0);
        driver.pump(SETTLE);
    }
    assert_eq!(driver.focused(), Some(plain));
    assert!(ringed(&driver, plain), "Tab shows it on what it focused");
    assert!(!ringed(&driver, first), "and nowhere else");
    click_on(&mut driver, plain);
    assert!(!ringed(&driver, plain), "the pointer takes it away");
    driver.press_key(plain, VK_TAB.0);
    driver.pump(SETTLE);
    let link = button_named(&driver, "Link");
    assert_eq!(driver.focused(), Some(link));
    assert!(ringed(&driver, link), "and the keyboard brings it back");
}

/// Where `slot` of `bar` is on the screen.
fn rect_of(bar: &super::command_bar::CommandBar, slot: Slot, dpi: u32) -> RECT {
    let r = bar.slot_rect(slot, dpi).unwrap();
    let at = screen_rect(bar.hwnd);
    RECT {
        left: at.left + r.left,
        top: at.top + r.top,
        right: at.left + r.right,
        bottom: at.top + r.bottom,
    }
}

/// The command bar's focus visual follows the keyboard as the content's
/// does: F6 and the arrows show it, a press on the bar hides it, though
/// the bar keeps the focus.
#[test]
fn a_press_after_f6_takes_the_focus_visual_off_the_bar() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let mut driver = start(bar_app(Log::default(), signal(false), signal(false), 640.0));
    driver.set_system_appearance(Some(Appearance::Light));
    let input = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(input, NativeAction::Focus);
    driver.pump(SETTLE);
    let slot = |driver: &Win32TestDriver, title: &str| {
        let items = driver.toolbar_items(W);
        let index = items.iter().position(|i| i.title == title).unwrap();
        let shell = driver.session().shared.shell_state();
        let w = &shell.windows[&W.0];
        let bar = w.bar.as_ref().unwrap();
        rect_of(bar, Slot::Item(index), w.dpi)
    };
    let ringed = |driver: &Win32TestDriver, title: &str| {
        Shot::at_screen(driver, slot(driver, title)).ringed()
    };
    let add = Some(ToolbarFocus::Item(item(&driver, "Add").id));
    driver.key_press(W, Key::F(6), Modifiers::NONE).unwrap();
    driver.pump(SETTLE);
    assert_eq!(driver.toolbar_focus(W), add);
    assert!(ringed(&driver, "Add"), "F6 shows it");
    let at = slot(&driver, "Add");
    click(&mut driver, at);
    assert_eq!(driver.toolbar_focus(W), add, "the bar keeps the focus");
    assert!(!ringed(&driver, "Add"), "the pointer takes it away");
    driver
        .key_press(W, Key::ArrowRight, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    assert!(ringed(&driver, "Share"), "an arrow brings it back");
    assert!(!ringed(&driver, "Add"));
    // So does every other key that moves in the bar.
    for key in [Key::End, Key::Home, Key::ArrowRight, Key::ArrowLeft] {
        focus_cues(&mut driver, false);
        let before = driver.toolbar_focus(W);
        driver.key_press(W, key, Modifiers::NONE).unwrap();
        driver.pump(SETTLE);
        assert!(driver.toolbar_focus(W) != before, "{key:?} moves");
        let slot = {
            let shell = driver.session().shared.shell_state();
            let w = &shell.windows[&W.0];
            let bar = w.bar.as_ref().unwrap();
            rect_of(bar, bar.focus.unwrap(), w.dpi)
        };
        let shot = Shot::at_screen(&driver, slot);
        assert!(shot.ringed(), "{key:?} shows it where it went");
    }
}

/// Outside the bar too, a key that moves the focus or a selection shows the
/// focus visual, and one that types or does nothing leaves it.
#[test]
fn the_keys_that_move_show_the_focus_visual() {
    let _serial = serial();
    let picked = signal(None::<&'static str>);
    let chosen = signal(0usize);
    let handle = FocusHandle::new();
    let target = handle.clone();
    let mut driver = start(
        App::new().window(
            Window::new("Keys", move || {
                let target = target.clone();
                Column::new()
                    .padding(16.0)
                    .gap(8.0)
                    .child(Button::new("Go").on_click(move || target.focus()))
                    .child(TextInput::new().a11y_label("Name").focus_handle(&handle))
                    .child(Select::new(["Free", "Pro", "Team"]).bind(chosen))
                    .child(
                        List::new(
                            || vec!["Apple", "Banana", "Cherry"],
                            |name| *name,
                            |name| ListRow::new(name.to_string()),
                        )
                        .label("Fruit")
                        .selection(picked),
                    )
                    .into()
            })
            .size(320.0, 360.0),
        ),
    );
    driver.pump(SETTLE);
    let go = button_named(&driver, "Go");
    let field = nth(&driver, WidgetKind::TextInput, 0);
    let select = nth(&driver, WidgetKind::Select, 0);
    // The one surface here that takes the focus.
    let list = *driver
        .widgets()
        .iter()
        .find(|id| {
            let st = driver.session().shared.state.borrow();
            let w = &st.widgets[&id.0];
            w.kind == WidgetKind::Surface && w.focusable
        })
        .expect("the list");
    let shown_after = |driver: &mut Win32TestDriver, id: WidgetId, key: Key| {
        driver.perform(id, NativeAction::Focus);
        driver.pump(SETTLE);
        assert_eq!(driver.focused(), Some(id));
        focus_cues(driver, false);
        driver.key_press(W, key, Modifiers::NONE).unwrap();
        driver.pump(SETTLE);
        focus_cues_shown(driver.window_hwnd(W).unwrap())
    };
    for key in [
        Key::Tab,
        Key::F(6),
        Key::ArrowLeft,
        Key::ArrowUp,
        Key::ArrowRight,
        Key::ArrowDown,
        Key::Home,
        Key::End,
        Key::PageUp,
        Key::PageDown,
    ] {
        assert!(shown_after(&mut driver, list, key), "{key:?}");
    }
    let letter = Key::Character;
    assert!(shown_after(&mut driver, list, letter('b')), "into the list");
    assert_eq!(picked.get(), Some("Banana"));
    assert!(
        shown_after(&mut driver, select, letter('t')),
        "to an option"
    );
    assert_eq!(chosen.get(), 2);
    assert!(!shown_after(&mut driver, field, letter('b')), "typed");
    assert!(!shown_after(&mut driver, go, letter('b')), "nothing");
    // Return moves nothing itself: what it presses does.
    assert!(shown_after(&mut driver, go, Key::Enter), "to the field");
    assert_eq!(driver.focused(), Some(field));
}

/// The keys that move in an open menu show the focus visual of the button
/// behind it, focused by a click: the keyboard is in use. Opening it with the
/// pointer and closing it with Escape do not.
#[test]
fn a_menus_arrows_show_the_focus_visual_behind_it() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let mut driver = start(
        App::new().window(
            Window::new("Menu", || {
                Surface::new()
                    .padding(16.0)
                    .child(Button::new("Behind"))
                    .context_menu(|| {
                        Menu::new("")
                            .item(MenuItem::new("One", || {}))
                            .item(MenuItem::new("Two", || {}))
                    })
                    .into()
            })
            .size(300.0, 200.0),
        ),
    );
    driver.set_system_appearance(Some(Appearance::Light));
    to_front(&mut driver);
    let button = button_named(&driver, "Behind");
    click_on(&mut driver, button);
    assert_eq!(driver.focused(), Some(button));
    assert!(!ringed(&driver, button));
    let surface = nth(&driver, WidgetKind::Surface, 0);
    let hwnd = driver.hwnd(surface).unwrap();
    let at = screen_rect(hwnd);
    let point = LPARAM(((at.top as isize + 4) << 16) | (at.left as isize + 4));
    // SAFETY: a post to a live window of this thread, as the pointer's.
    unsafe { PostMessageW(Some(hwnd), WM_CONTEXTMENU, WPARAM(hwnd.0 as usize), point) }.unwrap();
    until(&mut driver, "the menu opens", |d| shown(d).len() == 1);
    assert!(!ringed(&driver, button), "opened with the pointer");
    for _ in 0..2 {
        driver.press_key(button, VK_DOWN.0);
        driver.run_for(SETTLE);
    }
    assert_eq!(
        shown(&driver)[0].highlighted.as_deref(),
        Some("Two"),
        "the menu took them"
    );
    assert!(ringed(&driver, button), "while the menu is open");
    driver.press_key(button, VK_ESCAPE.0);
    until(&mut driver, "the menu closes", |d| shown(d).is_empty());
    driver.run_for(SETTLE);
    assert_eq!(driver.focused(), Some(button));
    assert!(ringed(&driver, button), "and once it has closed");
}

/// What the screen has of `hwnd`: its own surface, not a print of it.
pub(super) fn on_screen(hwnd: HWND) -> Vec<u32> {
    let mut rect = RECT::default();
    // SAFETY: plain queries on a live window; the DCs and the bitmap are
    // released, the bitmap deselected first.
    unsafe {
        let _ = GetClientRect(hwnd, &mut rect);
        let (w, h) = (rect.right, rect.bottom);
        let from = GetDC(Some(hwnd));
        let dc = CreateCompatibleDC(Some(from));
        let bitmap = CreateCompatibleBitmap(from, w, h);
        let old = SelectObject(dc, bitmap.into());
        BitBlt(dc, 0, 0, w, h, Some(from), 0, 0, SRCCOPY).unwrap();
        SelectObject(dc, old);
        let mut pixels = vec![0u32; (w * h) as usize];
        // The screen's bitmaps have four bytes a pixel, the last unused.
        GetBitmapBits(bitmap, w * h * 4, pixels.as_mut_ptr().cast());
        pixels.iter_mut().for_each(|p| *p &= 0x00FF_FFFF);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        ReleaseDC(Some(hwnd), from);
        pixels
    }
}

const BLANK: u32 = 0x00FF00FF;

/// Cover the live window `hwnd`, have it painted, and count what of the
/// cover is left.
fn left_blank(hwnd: HWND) -> usize {
    // SAFETY: a brush of our own, over a live window of this thread.
    unsafe {
        let dc = GetDC(Some(hwnd));
        let brush = CreateSolidBrush(COLORREF(BLANK));
        let mut rect = RECT::default();
        let _ = GetClientRect(hwnd, &mut rect);
        FillRect(dc, &rect, brush);
        let _ = DeleteObject(brush.into());
        ReleaseDC(Some(hwnd), dc);
    }
    repaint(hwnd);
    on_screen(hwnd).iter().filter(|p| **p == BLANK).count()
}

fn repaint(hwnd: HWND) {
    // SAFETY: a live window of this thread.
    let _ = unsafe { RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW) };
}

/// Paint `hwnd` and everything in it again, now.
pub(super) fn repaint_all(hwnd: HWND) {
    use windows::Win32::Graphics::Gdi::{RDW_ALLCHILDREN, RDW_ERASE};
    let all = RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW;
    // SAFETY: a live window of this thread.
    let _ = unsafe { RedrawWindow(Some(hwnd), None, None, all) };
}

/// When Direct2D or the copy to the window fails in a paint, the button is
/// painted all the same, by comctl32, in that paint: another comes only
/// when something changes.
#[test]
fn a_button_whose_drawing_fails_is_not_left_blank() {
    let _serial = serial();
    let _restore = Restore;
    let mut driver = start(styles());
    driver.pump(SETTLE);
    let hwnd = driver.hwnd(button_named(&driver, "Bordered")).unwrap();
    for copy in [false, true] {
        super::draw::DRAWS_LEFT.with(|d| d.set(if copy { usize::MAX } else { 0 }));
        super::buffer::FAIL_COPY.with(|f| f.set(copy));
        let left = left_blank(hwnd);
        let shown = on_screen(hwnd);
        // comctl32 leaves the corners outside its rounded shape to the
        // parent.
        assert!(
            left * 50 < shown.len(),
            "copy {copy}: {left} of {} blank",
            shown.len()
        );
        let face = shown[shown.len() / 2 + 4];
        let ink = |p: &u32| off(*p, face) > 100 && *p != BLANK;
        let inked = shown.iter().filter(|p| ink(p)).count();
        assert!(inked > 20, "copy {copy}: a label");
    }
}

/// A focus visual that cannot be drawn is a failed paint too: comctl32
/// draws the button, with its own.
#[test]
fn a_button_whose_focus_visual_fails_is_drawn_by_comctl32() {
    let _serial = serial();
    let _restore = Restore;
    let mut driver = start(styles());
    let id = button_named(&driver, "Bordered");
    let hwnd = driver.hwnd(id).unwrap();
    driver.perform(id, NativeAction::Focus);
    focus_cues(&mut driver, true);
    let with_draws = |left: usize| {
        super::draw::DRAWS_LEFT.with(|d| d.set(left));
        repaint(hwnd);
        (
            on_screen(hwnd),
            left - super::draw::DRAWS_LEFT.with(std::cell::Cell::get),
        )
    };
    let (own, draws) = with_draws(1000);
    let (native, _) = with_draws(0);
    assert!(own != native);
    let (last_fails, _) = with_draws(draws - 1);
    assert!(last_fails == native, "all but the focus visual was drawn");
}

/// The bars have no other look to fall back on: they are drawn straight
/// onto the window.
#[test]
fn a_bar_that_cannot_be_copied_is_not_left_blank() {
    let _serial = serial();
    let _restore = Restore;
    let auto = MenuPresentation::Auto;
    let (driver, _log) = tests_drawn_menu_bar::launch(auto, auto);
    let strip = tests_drawn_menu_bar::strip(&driver).unwrap();
    let bar = {
        let st = driver.session().shared.shell_state();
        st.windows[&W.0].bar.as_ref().unwrap().hwnd
    };
    for (what, hwnd) in [("toolbar", bar), ("menu bar", strip)] {
        repaint(hwnd);
        let drawn = on_screen(hwnd);
        super::buffer::FAIL_COPY.with(|f| f.set(true));
        assert_eq!(left_blank(hwnd), 0, "{what}");
        // But for the rounding of what Direct2D blends.
        let far = on_screen(hwnd)
            .iter()
            .zip(&drawn)
            .map(|(a, b)| off(*a, *b))
            .max();
        assert!(far <= Some(3), "{what}: as it always is, {far:?}");
        super::buffer::FAIL_COPY.with(|f| f.set(false));
    }
}

/// The style read back is the one drawn: with the renderer gone, it is
/// comctl32's only one.
#[test]
fn a_button_that_is_not_drawn_here_reads_back_as_bordered() {
    let _serial = serial();
    let driver = start(styles());
    let id = button_named(&driver, "Prominent");
    assert_eq!(driver.button_style(id), Some(ButtonStyle::Prominent));
    let raw = driver.session().shared.clone();
    let raw = std::rc::Rc::as_ptr(&raw);
    // SAFETY: the subclass is ours; the count it held is released, as its
    // WM_NCDESTROY would.
    unsafe {
        let uid = id.0 as usize;
        let hwnd = driver.hwnd(id).unwrap();
        let removed = comctl32().remove_window_subclass(hwnd, Some(button_proc), uid);
        assert!(removed);
        std::rc::Rc::decrement_strong_count(raw);
    }
    assert_eq!(driver.button_style(id), Some(ButtonStyle::Bordered));
}

thread_local! {
    /// What was on the screen at the start of each `WM_PAINT` of a button
    /// that is [`watch`]ed.
    static BEFORE_PAINT: RefCell<Vec<Vec<u32>>> = const { RefCell::new(Vec::new()) };
}

/// Keep what the screen shows of the live button `hwnd` as each of its
/// paints starts, until the button goes.
fn watch(hwnd: HWND) {
    unsafe extern "system" fn spy(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if msg == WM_PAINT {
            BEFORE_PAINT.with(|b| b.borrow_mut().push(on_screen(hwnd)));
        }
        // SAFETY: standard forwarding along the subclass chain.
        unsafe { comctl32().def_subclass_proc(hwnd, msg, wparam, lparam) }
    }
    // SAFETY: the procedure is 'static and owns nothing. Installed last, it
    // is called first.
    assert!(unsafe { comctl32().set_window_subclass(hwnd, Some(spy), usize::MAX, 0) });
}

fn before_paints() -> Vec<Vec<u32>> {
    BEFORE_PAINT.with(RefCell::take)
}

/// comctl32 draws a button of its own when the text or the enabled state
/// changes. It never reaches the screen: until the new look, the old stays.
#[test]
fn comctl32s_own_look_never_flashes() {
    let _serial = serial();
    let mut driver = start(styles());
    driver.pump(SETTLE);
    let hwnd = driver.hwnd(button_named(&driver, "Prominent")).unwrap();
    watch(hwnd);
    type Change = fn(HWND);
    let changes: [(&str, Change); 3] = [
        ("text", |hwnd| {
            // SAFETY: a live window of this thread; a static string.
            unsafe { SetWindowTextW(hwnd, w!("Changed")) }.unwrap();
        }),
        ("disabled", |hwnd| {
            // SAFETY: as above.
            let _ = unsafe { EnableWindow(hwnd, false) };
        }),
        ("enabled", |hwnd| {
            // SAFETY: as above.
            let _ = unsafe { EnableWindow(hwnd, true) };
        }),
    ];
    for (what, change) in changes {
        let old = on_screen(hwnd);
        before_paints();
        change(hwnd);
        let seen = before_paints();
        assert!(!seen.is_empty(), "{what}: it was redrawn");
        assert!(seen[0] == old, "{what}: something else was drawn first");
        assert!(on_screen(hwnd) != old, "{what}: and shows the change");
    }
}

/// A pointer moving over a button repaints it when it comes and when it
/// goes, not at every step.
#[test]
fn a_pointer_moving_over_a_button_repaints_it_once() {
    let _serial = serial();
    let driver = start(styles());
    let hwnd = driver.hwnd(button_named(&driver, "Bordered")).unwrap();
    watch(hwnd);
    point_at(hwnd, false);
    assert!(!before_paints().is_empty(), "the pointer came");
    for x in 0..50 {
        // SAFETY: plain messages to a live button of this thread.
        unsafe {
            SendMessageW(hwnd, WM_MOUSEMOVE, None, Some(LPARAM(10 << 16 | (10 + x))));
            let _ = UpdateWindow(hwnd);
        }
    }
    assert_eq!(before_paints().len(), 0, "it only moved");
}

/// Painting keeps no GDI or USER object, in any state.
#[test]
fn a_thousand_repaints_leave_nothing_behind() {
    let _serial = serial();
    let mut driver = start(styles());
    let used = || {
        // SAFETY: plain queries.
        [GR_GDIOBJECTS, GR_USEROBJECTS]
            .map(|kind| unsafe { GetGuiResources(GetCurrentProcess(), kind) } as i64)
    };
    let mut round = |times: usize| {
        for n in 0..times {
            for name in ["Bordered", "Prominent", "Plain", "Link", "No Bordered"] {
                let hwnd = driver.hwnd(button_named(&driver, name)).unwrap();
                if n % 2 == 0 {
                    point_at(hwnd, n % 4 == 0);
                }
                // SAFETY: a live window of this thread.
                unsafe {
                    let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
                }
            }
        }
        driver.pump(SETTLE);
    };
    round(20);
    let before = used();
    round(200);
    let after = used();
    for (kind, (before, after)) in before.into_iter().zip(after).enumerate() {
        assert!(after - before <= 4, "kind {kind}: {before} to {after}");
    }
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
