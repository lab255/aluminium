//! Native tests of the one clipping rule (`clipping.rs`): whatever a widget
//! paints, its foreground and its focus ring too, stays inside the curves of
//! the surfaces it lies in, wherever it is scrolled or moved to. All of them
//! read what the window really shows, not a print of it, which is painted
//! afresh.

use aluminium_core::components::content::{Cell, Table, TableColumn};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Appearance, GradientStop, LinearGradient, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::view::{PathBuilder, Shape};
use aluminium_core::Stroke;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_MOUSEWHEEL};

use super::appearance::high_contrast;
use super::driver::Win32TestDriver;
use super::list_focus::client_in;
use super::tests::{nth, screen_rect, serial, start, SETTLE};
use super::tests_buttons::on_screen;
use super::tests_primitives::focus_cues;

const W: WindowId = WindowId(1);
/// The card's fill, its radius and size, points.
const GREEN: Rgba = Rgba::rgb(0, 160, 60);
const BLUE: Rgba = Rgba::rgb(20, 40, 220);
const RADIUS: f32 = 32.0;
const SIZE: (f32, f32) = (200.0, 140.0);

fn apart(a: u32, b: u32) -> u32 {
    let channel = |c: u32, s: u32| (c >> s) & 0xFF;
    let by = |s| channel(a, s).abs_diff(channel(b, s));
    by(16).max(by(8)).max(by(0))
}

/// `inside` in a rounded card without a border, 20 points into the window.
fn carded(inside: impl Fn() -> View + 'static, scale: f32) -> Win32TestDriver {
    let mut driver = start(
        App::new().window(
            Window::new("Clipping", move || {
                let card = Surface::new()
                    .width(SIZE.0)
                    .height(SIZE.1)
                    .corner_radius(RADIUS)
                    .background(GREEN)
                    .child(inside());
                Column::new().padding(20.0).child(card).into()
            })
            .size(360.0, 240.0),
        ),
    );
    driver.set_system_appearance(Some(Appearance::Light));
    driver.simulate_scale(W, scale).unwrap();
    driver.pump(SETTLE);
    driver
}

/// The four corners of the card as the window shows them: how many pixels
/// outside its curve are not the window's, and how many just inside it are
/// neither the window's nor the card's (what is in the card reaches there).
fn corners(driver: &Win32TestDriver) -> (usize, usize) {
    let window = driver.window_hwnd(W).unwrap();
    let origin = client_in(window, None).unwrap();
    let card = screen_rect(driver.hwnd(nth(driver, WidgetKind::Surface, 0)).unwrap());
    let shown = on_screen(window);
    let width = origin.right - origin.left;
    let at = |x: i32, y: i32| {
        let (x, y) = (x + card.left - origin.left, y + card.top - origin.top);
        shown[(y * width + x) as usize] & 0x00FF_FFFF
    };
    let face = at(-4, -4);
    let green = u32::from_be_bytes([0, GREEN.r, GREEN.g, GREEN.b]);
    let r = RADIUS * driver.window_scale(W);
    let (w, h) = (card.right - card.left, card.bottom - card.top);
    let (mut spilt, mut reached) = (0, 0);
    for y in 0..r as i32 {
        for x in 0..r as i32 {
            // From the centre of the arc.
            let out = (r - x as f32 - 0.5).hypot(r - y as f32 - 0.5) - r;
            for (x, y) in [
                (x, y),
                (w - 1 - x, y),
                (x, h - 1 - y),
                (w - 1 - x, h - 1 - y),
            ] {
                let c = at(x, y);
                if out > 1.0 {
                    spilt += usize::from(apart(c, face) > 6);
                } else if (-4.0..-1.0).contains(&out) {
                    reached += usize::from(apart(c, face) > 40 && apart(c, green) > 40);
                }
            }
        }
    }
    (spilt, reached)
}

/// A picture on disk, blue, for as long as this lives.
struct Picture(std::path::PathBuf);

impl Picture {
    fn new(name: &str) -> Picture {
        let dir = std::env::temp_dir().join(format!("alu-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = super::tests_drawing::png(8, 8, [BLUE.r, BLUE.g, BLUE.b, 255]);
        std::fs::write(dir.join("blue.png"), png).unwrap();
        Picture(dir)
    }

    fn source(&self) -> String {
        self.0.join("blue.png").to_string_lossy().into_owned()
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every painter, filling the card: text of solid blocks, a ringed surface,
/// controls that Windows paints and those painted here, a line, a gradient,
/// a picture, a view hosted in a table.
#[test]
fn nothing_a_child_paints_leaves_its_cards_curve() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let picture = Picture::new("clipping");
    let source = picture.source();
    type Case = (&'static str, bool, Box<dyn Fn() -> Box<dyn Fn() -> View>>);
    let (w, h) = SIZE;
    // Each, and whether it has something of its own along the curve.
    let all: Vec<Case> = vec![
        (
            "text",
            true,
            make(|| Text::new("\u{2588}".repeat(8)).font_size(140.0).into()),
        ),
        (
            "ringed surface",
            true,
            make(move || Surface::new().focusable(true).width(w).height(h).into()),
        ),
        (
            "ringed fill",
            true,
            make(move || {
                Surface::new()
                    .focusable(true)
                    .background(BLUE)
                    .width(w)
                    .height(h)
                    .into()
            }),
        ),
        (
            "button",
            false,
            make(move || Button::new("B").width(w).height(h).into()),
        ),
        (
            "check box",
            false,
            make(move || Checkbox::new("C").width(w).height(h).into()),
        ),
        (
            "switch",
            false,
            make(move || Switch::new().width(w).height(h).into()),
        ),
        (
            "slider",
            false,
            make(move || Slider::new(0.0, 1.0).width(w).height(h).into()),
        ),
        (
            "radio",
            false,
            make(move || RadioGroup::new(["A", "B"]).width(w).height(h).into()),
        ),
        (
            "progress",
            true,
            make(move || ProgressBar::new().value(|| 1.0).width(w).height(h).into()),
        ),
        ("line", false, make(|| Divider::new().into())),
        (
            "gradient",
            true,
            make(move || {
                let stops = vec![GradientStop::new(0.0, BLUE), GradientStop::new(1.0, BLUE)];
                Shape::new(PathBuilder::rect(w, h))
                    .gradient(LinearGradient::new((0.0, 0.0), (1.0, 0.0), stops))
                    .into()
            }),
        ),
        (
            "stroke",
            true,
            make(move || {
                Shape::new(PathBuilder::rect(w, h))
                    .stroke(Stroke::new(BLUE, 8.0))
                    .into()
            }),
        ),
        (
            "select",
            false,
            make(move || Select::new(["A", "B"]).width(w).height(h).into()),
        ),
        (
            "text field",
            false,
            make(move || TextInput::new().width(w).height(h).into()),
        ),
        (
            "number field",
            false,
            make(move || NumberInput::new(0.0, 9.0).width(w).height(h).into()),
        ),
        (
            "text area",
            false,
            make(move || TextArea::new().width(w).height(h).into()),
        ),
        (
            "log",
            false,
            make(move || LogView::new(&LogHandle::new()).width(w).height(h).into()),
        ),
        (
            "picture",
            true,
            Box::new(move || {
                let source = source.clone();
                Box::new(move || {
                    let image = Image::new(source.clone()).fit(ImageFit::Stretch);
                    image.width(w).height(h).into()
                })
            }),
        ),
        (
            "hosted view",
            true,
            make(|| {
                Table::new(|| (0..40).collect(), |i: &u32| *i)
                    .label("Hosted")
                    .header(false)
                    .column(TableColumn::new("fill", "Fill", |_: &u32| {
                        Cell::view(|| Surface::new().grow().background(BLUE))
                    }))
                    .into()
            }),
        ),
    ];
    let mut wrong = Vec::new();
    for (what, reaches, make) in all {
        for scale in [1.0, 1.5, 2.0] {
            let mut driver = carded(make(), scale);
            if what.starts_with("ringed") {
                driver.perform(nth(&driver, WidgetKind::Surface, 1), NativeAction::Focus);
                focus_cues(&mut driver, true);
                driver.pump(SETTLE);
            }
            let (spilt, reached) = corners(&driver);
            if spilt > 0 || (reaches && reached == 0) {
                wrong.push(format!(
                    "{what} at {scale}: {spilt} outside, {reached} along it"
                ));
            }
            assert!(driver.take_error().is_none(), "{what}");
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn make(view: impl Fn() -> View + Clone + 'static) -> Box<dyn Fn() -> Box<dyn Fn() -> View>> {
    Box::new(move || Box::new(view.clone()))
}

fn wheel(driver: &mut Win32TestDriver, id: WidgetId, delta: i16) {
    let view = driver.hwnd(id).unwrap();
    let r = screen_rect(view);
    let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let at = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    // SAFETY: a post to a live window of this thread.
    let sent = unsafe {
        let turn = WPARAM((delta as u16 as usize) << 16);
        PostMessageW(Some(view), WM_MOUSEWHEEL, turn, at)
    };
    sent.unwrap();
    driver.pump(SETTLE);
}

/// What the wheel moves into a corner is cut there, and whole again once it
/// has left it: a picture, a fill, text and a control.
#[test]
fn the_wheel_moves_things_under_a_cards_curve() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let picture = Picture::new("wheel");
    let mut wrong = Vec::new();
    for what in ["picture", "fill", "text", "button", "text area", "table"] {
        let source = picture.source();
        let mut driver = carded(
            move || {
                let row = |i: usize| -> View {
                    match (i % 2, what) {
                        (0, _) => Surface::new().height(30.0).into(),
                        (_, "picture") => {
                            let image = Image::new(source.clone()).fit(ImageFit::Stretch);
                            image.width(SIZE.0).height(70.0).into()
                        }
                        (_, "fill") => Surface::new().background(BLUE).height(70.0).into(),
                        (_, "text") => Text::new("\u{2588}".repeat(12)).font_size(50.0).into(),
                        (_, "text area") => TextArea::new().height(70.0).into(),
                        _ => Button::new("B").height(70.0).into(),
                    }
                };
                if what == "table" {
                    // Hosted fills between rows of the table's own.
                    let cell = |i: &u32| match i % 3 {
                        0 => Cell::view(|| Surface::new().grow().background(BLUE)),
                        _ => Cell::text("\u{2588}".repeat(30)),
                    };
                    return Table::new(|| (0..40).collect(), |i: &u32| *i)
                        .label("Hosted")
                        .header(false)
                        .column(TableColumn::new("fill", "Fill", cell))
                        .into();
                }
                Scroll::new(
                    Column::new()
                        .align(Align::Stretch)
                        .children((0..12).map(row)),
                )
                .width(SIZE.0)
                .height(SIZE.1)
                .into()
            },
            1.0,
        );
        let kind = match what {
            "table" => WidgetKind::Table,
            _ => WidgetKind::Scroll,
        };
        let scroll = nth(&driver, kind, 0);
        let mut reached = 0;
        for (at, delta) in [-60i16, -60, -40, -40, -40, 40, 40, 60, 60]
            .into_iter()
            .enumerate()
        {
            wheel(&mut driver, scroll, delta);
            let (spilt, along) = corners(&driver);
            reached += along;
            if spilt > 0 {
                wrong.push(format!("{what} after turn {at}: {spilt} outside"));
            }
            // As if all of it had just been painted.
            let window = driver.window_hwnd(W).unwrap();
            let was = on_screen(window);
            super::tests_buttons::repaint_all(window);
            let now = on_screen(window);
            let stale = was
                .iter()
                .zip(&now)
                .filter(|(a, b)| apart(**a, **b) > 6)
                .count();
            if stale > 0 {
                wrong.push(format!("{what} after turn {at}: {stale} left from before"));
            }
        }
        // An editor is as light as the window.
        let seen = reached > 0 || what == "text area";
        assert!(seen, "{what}: never at the curve");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The same when a change of layout moves it, or what holds it.
#[test]
fn a_layout_change_moves_things_under_a_cards_curve() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let picture = Picture::new("layout");
    let mut wrong = Vec::new();
    for held in [false, true] {
        let above = signal(60.0f32);
        let source = picture.source();
        let mut driver = carded(
            move || {
                let image = Image::new(source.clone()).fit(ImageFit::Stretch);
                let image: View = image.width(SIZE.0).height(50.0).into();
                let image = match held {
                    true => Surface::new().child(image).into(),
                    false => image,
                };
                Column::new()
                    .child(Dyn::new(move || Surface::new().height(above.get()).into()))
                    .child(image)
                    .into()
            },
            1.0,
        );
        let mut reached = 0;
        for y in [0.0, 6.0, 40.0, 90.0, 60.0, 0.0] {
            above.set(y);
            driver.pump(SETTLE);
            let (spilt, along) = corners(&driver);
            reached += along;
            let window = driver.window_hwnd(W).unwrap();
            let was = on_screen(window);
            super::tests_buttons::repaint_all(window);
            let now = on_screen(window);
            let stale = was
                .iter()
                .zip(&now)
                .filter(|(a, b)| apart(**a, **b) > 6)
                .count();
            if spilt + stale > 0 {
                wrong.push(format!(
                    "held {held}, at {y}: {spilt} outside, {stale} stale"
                ));
            }
        }
        assert!(reached > 0, "never at the curve");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Where a card's curve cuts an editor's corner off, the pointer does not
/// reach the editor either (`POLISH_CONTRACT.md`); a click just inside what
/// is left puts the caret there, at the curve and at a straight edge.
#[test]
fn a_click_just_inside_the_visible_edge_of_a_cut_editor_puts_the_caret_there() {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::UI::Controls::{EM_CHARFROMPOS, EM_GETSEL, EM_SETSEL};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WindowFromPoint};
    let _serial = serial();
    let text = "HHHHHHHHHH\n".repeat(5) + "end";
    for scale in [1.0f32, 2.0] {
        let text = signal(text.clone());
        let mut driver = carded(
            move || {
                let area = TextArea::new().bind(text);
                area.width(SIZE.0).height(SIZE.1).into()
            },
            scale,
        );
        let editor = driver.hwnd(nth(&driver, WidgetKind::TextArea, 0)).unwrap();
        let send = |message: u32, w: usize, l: isize| {
            // SAFETY: a message with plain numbers to a live EDIT.
            unsafe { SendMessageW(editor, message, Some(WPARAM(w)), Some(LPARAM(l))) }.0
        };
        let card = screen_rect(driver.hwnd(nth(&driver, WidgetKind::Surface, 0)).unwrap());
        let at = screen_rect(editor);
        // On the diagonal, so far (points) inside the curve.
        let curve = |inside: f32| RADIUS - (RADIUS - inside) / 2f32.sqrt();
        let px = |v: f32| (v * scale).round() as i32;
        for (what, x, y, reaches) in [
            ("inside the curve", curve(3.0), curve(3.0), true),
            ("inside the straight edge", 2.0, 70.0, true),
            ("beyond the curve", curve(-3.0), curve(-3.0), false),
        ] {
            let what = format!("{what} at {scale}");
            let (x, y) = (card.left + px(x), card.top + px(y));
            // SAFETY: a plain query.
            let under = unsafe { WindowFromPoint(POINT { x, y }) };
            assert_eq!(under == editor, reaches, "{what}: the window there");
            let last = 9999;
            send(EM_SETSEL, last, last as isize);
            let caret = |l: isize| (l & 0xFFFF, l >> 16);
            let end = caret(send(EM_GETSEL, 0, 0));
            super::tests_buttons::click(
                &mut driver,
                RECT {
                    left: x,
                    top: y,
                    right: x + 1,
                    bottom: y + 1,
                },
            );
            let now = caret(send(EM_GETSEL, 0, 0));
            if !reaches {
                assert_eq!(now, end, "{what}: the caret stayed");
                continue;
            }
            let local = ((y - at.top) << 16 | (x - at.left)) as isize;
            let there = send(EM_CHARFROMPOS, 0, local) & 0xFFFF;
            assert_eq!(now, (there, there), "{what}: the caret");
            assert_ne!(now, end, "{what}: it moved");
        }
    }
}
