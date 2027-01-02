//! What composed controls look like over what lies behind them: cards that
//! are siblings of the controls on them, overlays above other content, and
//! parts that must fit their shell. Read from captured pixels, in light and
//! dark and at 100, 150 and 200%.

use aluminium_core::components::shell::{use_toasts, Dialog, Toast};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{WidgetId, WidgetKind, WindowId};

use windows::core::w;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
use windows::Win32::UI::WindowsAndMessaging::{
    GetParent, SetWindowPos, SetWindowTextW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
};

use super::driver::Win32TestDriver;
use super::tests::{nth, screen_rect, serial, start, window, SETTLE};
use super::tests_primitives::capture;

const W: WindowId = WindowId(1);
const SCALES: [f32; 3] = [1.0, 1.5, 2.0];

type Rgb = (u8, u8, u8);

/// The window's client area as painted, with the widgets' rectangles in its
/// pixels.
struct Shot {
    size: (i32, i32),
    pixels: Vec<u32>,
    origin: POINT,
}

impl Shot {
    fn take(driver: &Win32TestDriver) -> Shot {
        let hwnd = driver.window_hwnd(W).unwrap();
        let mut origin = POINT::default();
        // SAFETY: origin is valid for writes.
        let _ = unsafe { ClientToScreen(hwnd, &mut origin) };
        let (w, h, pixels) = capture(hwnd);
        Shot {
            size: (w, h),
            pixels,
            origin,
        }
    }

    fn rect(&self, hwnd: HWND) -> RECT {
        let r = screen_rect(hwnd);
        RECT {
            left: r.left - self.origin.x,
            top: r.top - self.origin.y,
            right: r.right - self.origin.x,
            bottom: r.bottom - self.origin.y,
        }
    }

    fn at(&self, x: i32, y: i32) -> Rgb {
        let (w, h) = self.size;
        assert!(x >= 0 && y >= 0 && x < w && y < h, "({x}, {y}) is outside");
        let c = self.pixels[(y * w + x) as usize];
        ((c >> 16) as u8, (c >> 8) as u8, c as u8)
    }

    /// Whether the rectangle shows text or a glyph: its lightest and
    /// darkest pixels are far apart.
    fn has_ink(&self, r: RECT) -> bool {
        let light = (r.top..r.bottom)
            .flat_map(|y| (r.left..r.right).map(move |x| (x, y)))
            .map(|(x, y)| luma(self.at(x, y)));
        let (lo, hi) = light.fold((255, 0), |(lo, hi), l| (lo.min(l), hi.max(l)));
        hi - lo > 90
    }
}

fn luma((r, g, b): Rgb) -> i32 {
    (i32::from(r) * 3 + i32::from(g) * 6 + i32::from(b)) / 10
}

fn same(a: Rgb, b: Rgb) -> bool {
    a.0.abs_diff(b.0) <= 2 && a.1.abs_diff(b.1) <= 2 && a.2.abs_diff(b.2) <= 2
}

/// Start an app with its controls drawn by the theme, as apps get them.
pub(super) fn start_themed(
    appearance: WindowAppearance,
    view: impl Fn() -> View + 'static,
) -> Win32TestDriver {
    let app = App::new()
        .theme(ThemeSource::computed(|| {
            use_theme().with(|t| t.clone().with_control_style(ControlStyle::Themed))
        }))
        .window(
            Window::new("Aluminium drawing test", view)
                .size(420.0, 320.0)
                .appearance(appearance),
        );
    let mut driver = Win32TestDriver::new(app).expect("start the Win32 backend");
    // Accept only scripted mouse moves from the first pump. Showing or
    // scaling the window under a stationary pointer can otherwise hover a
    // field, giving its top and bottom edges the same colour.
    driver.shell.driving_pointer = true;
    driver.pump(SETTLE);
    driver.take_events();
    driver
}

/// Show `view` in light and dark, at every scale, and check each.
fn everywhere(view: impl Fn() -> View + Clone + 'static, check: impl Fn(&Win32TestDriver, &str)) {
    for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
        let mut driver = start_themed(appearance, view.clone());
        for scale in SCALES {
            driver.simulate_scale(W, scale).unwrap();
            driver.pump(SETTLE);
            check(&driver, &format!("{appearance:?} at {scale}"));
        }
    }
}

/// A card with `content` on it, and the same content on the window.
fn on_card_and_window<V: Into<View>>(content: impl Fn() -> V + Clone + 'static) -> View {
    let card = content.clone();
    Column::new()
        .padding(16.0)
        .gap(12.0)
        .child(
            Form::new()
                .section(Section::untitled().content(LabeledContent::new("On a card", card))),
        )
        .child(content())
        .into()
}

/// The label whose text is `text`.
fn label(driver: &Win32TestDriver, text: &str) -> WidgetId {
    let is = |id: &WidgetId| {
        let s = driver.snapshot(*id);
        s.is_some_and(|s| s.kind == WidgetKind::Label && s.text.as_deref() == Some(text))
    };
    let mut widgets = driver.widgets().into_iter();
    widgets
        .find(is)
        .unwrap_or_else(|| panic!("no label {text:?}"))
}

fn parent(driver: &Win32TestDriver, id: WidgetId) -> HWND {
    // SAFETY: a plain query on a live window.
    unsafe { GetParent(driver.hwnd(id).unwrap()) }.unwrap()
}

/// The surfaces a visible glyph (a radio's dot, a check mark) is drawn on.
fn marked(driver: &Win32TestDriver) -> Vec<HWND> {
    driver
        .widgets()
        .into_iter()
        .filter(|id| {
            driver
                .snapshot(*id)
                .is_some_and(|s| s.kind == WidgetKind::Shape && !s.hidden)
        })
        .map(|id| parent(driver, id))
        .collect()
}

/// Every corner of `rect` shows what is beside it, not the fill: at most
/// part of the corner's pixel is the fill's (a small radius).
///
/// How large a part is up to the device that draws. A checked box at 100%
/// shows 46 to 51% on a Windows 11 PC's Intel Iris Xe and less than half on
/// the software rasteriser; its corners at 150 and 200%, and a circle's, at
/// most 1%. A square painted over the corner is 100% on every device, so
/// the limit is between: 75%.
fn assert_rounded(shot: &Shot, rect: RECT, what: &str) {
    let middle = (rect.top + rect.bottom) / 2;
    let beside = shot.at(rect.left - 3, middle);
    let edge = shot.at(rect.left + 2, middle);
    let fill = apart(edge, beside);
    assert!(fill > 60, "{what}: {rect:?} is not filled: {edge:?}");
    for (x, y) in [
        (rect.left, rect.top),
        (rect.right - 1, rect.top),
        (rect.left, rect.bottom - 1),
        (rect.right - 1, rect.bottom - 1),
    ] {
        let corner = shot.at(x, y);
        assert!(
            apart(corner, beside) * 4 < fill * 3,
            "{what}: corner ({x}, {y}) of {rect:?} is {corner:?}, beside it {beside:?}"
        );
    }
}

/// How far two colours are from each other, over all channels.
fn apart(a: Rgb, b: Rgb) -> i32 {
    i32::from(a.0.abs_diff(b.0)) + i32::from(a.1.abs_diff(b.1)) + i32::from(a.2.abs_diff(b.2))
}

/// The windows above `hwnd` among its siblings and how its class paints,
/// for a failure's message.
fn debug_z(driver: &Win32TestDriver, hwnd: HWND) -> String {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let st = driver.session().shared.state.borrow();
    let mut above = Vec::new();
    let mut at = hwnd;
    // SAFETY: plain queries on live windows of this thread.
    unsafe {
        while let Ok(next) = GetWindow(at, GW_HWNDPREV) {
            let of = st.widgets.iter().find(|(_, w)| w.hwnd == next);
            above.push(of.map(|(id, w)| format!("{:?} #{id}", w.kind)));
            at = next;
        }
        format!(
            "above: {above:?}, class style {:#x}, style {:#x}",
            GetClassLongPtrW(hwnd, GCL_STYLE),
            GetWindowLongPtrW(hwnd, GWL_STYLE)
        )
    }
}

/// A native button, which a test can press without finding its parts.
fn opener(title: &str, open: impl Fn() + 'static) -> Button {
    Button::new(title)
        .control_style(ControlStyle::Native)
        .on_click(open)
}

/// The dot's and check mark's own windows used to paint a square of the
/// accent over the corners their circle and box had rounded.
#[test]
fn a_selected_radio_and_a_checked_box_keep_their_rounded_corners() {
    let _serial = serial();
    everywhere(
        || {
            on_card_and_window(|| {
                Row::new()
                    .gap(12.0)
                    .child(RadioGroup::new(["One", "Two"]))
                    .child(Checkbox::new("Box").checked(|| true))
            })
        },
        |driver, what| {
            let shot = Shot::take(driver);
            let marked = marked(driver);
            assert!(marked.len() >= 4, "{what}: {} marks", marked.len());
            for hwnd in marked {
                assert_rounded(&shot, shot.rect(hwnd), what);
            }
        },
    );
}

/// The track is a child window of the switch's shell, which clips it.
#[test]
fn a_switch_shows_its_whole_track() {
    let _serial = serial();
    everywhere(
        || on_card_and_window(|| Switch::new().checked(|| true)),
        |driver, what| {
            let shot = Shot::take(driver);
            let mut tracks = 0;
            for id in driver.widgets() {
                let Some(hwnd) = driver.hwnd(id) else {
                    continue;
                };
                let r = shot.rect(hwnd);
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let scale = driver.window_scale(W);
                // The Fluent track is twice as wide as it is high.
                if (w - 2 * h).abs() > 1 || (h as f32) < 18.0 * scale || (h as f32) > 26.0 * scale {
                    continue;
                }
                let shell = shot.rect(parent(driver, id));
                if shell.bottom - shell.top > h + (6.0 * scale) as i32 {
                    continue; // the shell itself, in its row
                }
                tracks += 1;
                assert!(
                    r.left >= shell.left && r.right <= shell.right,
                    "{what}: the track {r:?} does not fit its shell {shell:?}"
                );
                assert_rounded(&shot, r, what);
                // The outermost column: the knob of a switch that is on
                // sits ~1.9 pt in from the end (Fluent's 20 pt knob in a
                // 24 pt track), and its anti-aliased edge reaches the
                // second column at 100%.
                let right = shot.at(r.right - 1, (r.top + r.bottom) / 2);
                let left = shot.at(r.left + 1, (r.top + r.bottom) / 2);
                assert!(
                    apart(left, right) < 40,
                    "{what}: the track's ends differ: {left:?} and {right:?}"
                );
            }
            assert_eq!(tracks, 2, "{what}");
        },
    );
}

/// A section's card is a sibling of its rows, not their parent: what a
/// control does not fill shows the card, not the window's face.
#[test]
fn a_control_without_a_fill_shows_the_card_it_is_on() {
    let _serial = serial();
    everywhere(
        || {
            Column::new()
                .padding(16.0)
                .child(
                    Form::new().section(
                        Section::untitled()
                            .content(LabeledContent::new("Choose", || {
                                RadioGroup::new(["One", "A longer one"])
                            }))
                            .content(LabeledContent::new("Slide", || {
                                Slider::new(0.0, 1.0).width(120.0)
                            })),
                    ),
                )
                .into()
        },
        |driver, what| {
            let shot = Shot::take(driver);
            let window = shot.at(2, 2);
            let st = driver.session().shared.state.borrow();
            let shown = |w: &&super::state::WidgetData| !w.hidden;
            let cards: Vec<RECT> = (st.widgets.values().filter(shown))
                .filter(|w| w.backdrop)
                .map(|w| shot.rect(w.hwnd))
                .collect();
            assert!(!cards.is_empty(), "{what}: no card");
            let mut checked = 0;
            for w in st.widgets.values().filter(shown).filter(|w| !w.backdrop) {
                let r = shot.rect(w.hwnd);
                let on = |c: &&RECT| {
                    c.left < r.left && c.top < r.top && c.right > r.right && c.bottom > r.bottom
                };
                // Thin round parts (a slider's track) cover part of their
                // corner pixels.
                let thin = (10.0 * driver.window_scale(W)) as i32;
                if r.right - r.left < thin || r.bottom - r.top < thin {
                    continue;
                }
                let Some(card) = cards.iter().find(on) else {
                    continue;
                };
                let fill = shot.at(card.left + 4, (card.top + card.bottom) / 2);
                assert!(
                    !same(fill, window),
                    "{what}: the card {card:?} is not visible"
                );
                let corner = shot.at(r.left, r.top);
                assert!(
                    !same(corner, window),
                    "{what}: {:?} at {r:?} paints the window's {window:?} on the card's {fill:?}",
                    w.kind
                );
                checked += 1;
            }
            assert!(checked >= 4, "{what}: {checked} controls on cards");
        },
    );
}

/// The dialog's panel lies above the scrim of its overlay, and the scrim
/// above the window's controls, which show through it.
#[test]
fn a_dialog_shows_its_panel_over_the_dimmed_content() {
    let _serial = serial();
    for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
        let mut driver = start_themed(appearance, || {
            Column::new()
                .padding(8.0)
                .gap(8.0)
                .child(
                    Surface::new()
                        .width(40.0)
                        .height(40.0)
                        .background(Rgba::rgb(220, 30, 30)),
                )
                .child(Text::new("Behind the dialog"))
                .child(Text::new("A title").text_style(TextRole::Headline).wrap())
                .child(
                    Text::new("A date")
                        .text_style(TextRole::Footnote)
                        .align_text(TextAlign::Center)
                        .width(200.0),
                )
                .child(opener("Open", || {
                    Dialog::new("A question", || Text::new("Inside the panel")).show();
                }))
                .into()
        });
        let behind = ["Behind the dialog", "A title", "A date"]
            .map(|text| driver.hwnd(label(&driver, text)).unwrap());
        let button = nth(&driver, WidgetKind::Button, 0);
        driver.perform(button, NativeAction::Click);
        driver.pump(SETTLE);
        for scale in SCALES {
            driver.simulate_scale(W, scale).unwrap();
            driver.pump(SETTLE);
            let what = format!("{appearance:?} at {scale}");
            let shot = Shot::take(&driver);
            let inside = label(&driver, "Inside the panel");
            let r = shot.rect(driver.hwnd(inside).unwrap());
            assert!(shot.has_ink(r), "{what}: the panel's text is not visible");
            // Controls directly in the window, as they are and after they
            // paint while the scrim lies over them.
            let check = |driver: &Win32TestDriver, shot: &Shot, when: &str| {
                for hwnd in &behind {
                    let r = shot.rect(*hwnd);
                    let corner = shot.at(r.left, r.top);
                    let dimmed = shot.at(r.left - 3, r.top);
                    assert!(
                        same(corner, dimmed),
                        "{what}: a label paints over the scrim {when}: {corner:?} on {dimmed:?} {}",
                        debug_z(driver, *hwnd)
                    );
                }
            };
            check(&driver, &shot, "at first");
            for hwnd in &behind {
                // SAFETY: a live window of this thread and a static string.
                let _ = unsafe { SetWindowTextW(*hwnd, w!("Still behind it")) };
            }
            driver.pump(SETTLE);
            let shot = Shot::take(&driver);
            check(&driver, &shot, "after a change");
            let (r, g, b) = shot.at((28.0 * scale) as i32, (28.0 * scale) as i32);
            assert!(
                r > g.saturating_add(40) && r > b.saturating_add(40) && r < 215,
                "{what}: the content behind the scrim is {:?}, not a dimmed red",
                (r, g, b)
            );
        }
    }
}

/// A toast lies above the window's content, whose controls used to paint
/// over it.
#[test]
fn a_toast_shows_above_the_controls_it_covers() {
    let _serial = serial();
    for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
        let mut driver = start_themed(appearance, || {
            let toasts = use_toasts();
            let mut column = Column::new().child(opener("Tell", move || {
                toasts.show(Toast::new("It is done"));
            }));
            for i in 0..20 {
                column = column.child(Text::new(format!("Row {i} of the content under it")));
            }
            column.into()
        });
        let button = nth(&driver, WidgetKind::Button, 0);
        driver.perform(button, NativeAction::Click);
        driver.pump(SETTLE);
        // The controls under it paint again while it is shown.
        for id in driver.widgets() {
            let s = driver.snapshot(id).unwrap();
            if s.text.is_some_and(|t| t.starts_with("Row")) {
                // SAFETY: a live window of this thread and a static string.
                let set = unsafe {
                    SetWindowTextW(
                        driver.hwnd(id).unwrap(),
                        w!("Row of the changed content under it"),
                    )
                };
                set.unwrap();
            }
        }
        driver.pump(SETTLE);
        let shot = Shot::take(&driver);
        let toast = label(&driver, "It is done");
        let text = shot.rect(driver.hwnd(toast).unwrap());
        assert!(shot.has_ink(text), "{appearance:?}: no toast");
        // The toast's own padding beside its text is one flat colour.
        let beside = shot.at(text.left - 4, text.top);
        for y in text.top..text.bottom {
            let c = shot.at(text.left - 4, y);
            assert!(
                same(c, beside),
                "{appearance:?}: content paints over the toast at y {y}: {c:?}"
            );
        }
    }
}

/// An EDIT draws its line at the top of its window; in a themed field,
/// whose editor has no frame of its own, the line goes in the middle and
/// the editor takes the field's fill.
#[test]
fn a_themed_fields_text_is_centred_on_the_fields_fill() {
    let _serial = serial();
    everywhere(
        || {
            Column::new()
                .padding(16.0)
                .child(TextInput::new().text(|| "HHHH".to_string()).width(200.0))
                .into()
        },
        |driver, what| {
            let shot = Shot::take(driver);
            let input = nth(driver, WidgetKind::TextInput, 0);
            let edit = shot.rect(driver.hwnd(input).unwrap());
            let field = shot.rect(parent(driver, input));
            let fill = shot.at(edit.right - 4, (edit.top + edit.bottom) / 2);
            for y in [edit.top, edit.bottom - 1] {
                let c = shot.at(edit.right - 4, y);
                assert!(same(c, fill), "{what}: the editor is {c:?} and {fill:?}");
            }
            let around = shot.at(edit.left - 2, (edit.top + edit.bottom) / 2);
            assert!(
                same(around, fill),
                "{what}: the editor's fill {fill:?} is not its field's {around:?}"
            );
            let inked: Vec<i32> = (edit.top..edit.bottom)
                .filter(|y| {
                    (edit.left..edit.right).any(|x| (luma(shot.at(x, *y)) - luma(fill)).abs() > 90)
                })
                .collect();
            let (first, last) = (*inked.first().expect("text"), *inked.last().unwrap());
            let off = (first + last) as f32 / 2.0 - (field.top + field.bottom - 1) as f32 / 2.0;
            assert!(
                off.abs() <= 2.0 * driver.window_scale(W),
                "{what}: the text is {off} px off the field's middle"
            );
        },
    );
}

/// Native check boxes and radio buttons draw their labels in the theme's
/// colour, which for a radio button is black in a dark window too.
#[test]
fn native_choices_have_readable_labels_in_light_and_dark() {
    let _serial = serial();
    everywhere(
        || {
            on_card_and_window(|| {
                ThemeScope::control_style(
                    ControlStyle::Native,
                    Row::new()
                        .gap(12.0)
                        .child(RadioGroup::new(["Wide", "Mine"]))
                        .child(Checkbox::new("Wide").checked(|| true)),
                )
            })
        },
        |driver, what| {
            let shot = Shot::take(driver);
            let mut rows: Vec<HWND> = Vec::new();
            for id in driver.widgets() {
                let st = driver.session().shared.state.borrow();
                let w = &st.widgets[&id.0];
                match w.kind {
                    WidgetKind::RadioGroup => rows.extend(&w.radio.as_ref().unwrap().buttons),
                    WidgetKind::Checkbox => rows.push(w.hwnd),
                    _ => {}
                }
            }
            assert_eq!(rows.len(), 6, "{what}");
            for row in rows {
                let r = shot.rect(row);
                // Past the circle or box, 13 points wide.
                let label = RECT {
                    left: r.left + (18.0 * driver.window_scale(W)) as i32,
                    ..r
                };
                let behind = luma(shot.at(r.right + 2, r.top));
                let farthest = (label.top..label.bottom)
                    .flat_map(|y| (label.left..label.right).map(move |x| (x, y)))
                    .map(|(x, y)| (luma(shot.at(x, y)) - behind).abs())
                    .max()
                    .unwrap();
                assert!(
                    farthest > 120,
                    "{what}: the label of {r:?} is {farthest} from the {behind} behind it"
                );
            }
        },
    );
}

/// Move widget `id` to `frame` the way the core does, in a batch of its
/// own.
fn move_to(driver: &Win32TestDriver, id: WidgetId, x: f32, y: f32) {
    use aluminium_core::protocol::{Mutation, Rect};
    let frame = driver.snapshot(id).unwrap().frame;
    super::batch::apply_batch(
        &driver.session().shared.shell.shared,
        vec![Mutation::SetFrame {
            id,
            frame: Rect { x, y, ..frame },
        }],
    )
    .expect("apply");
}

/// The middle of widget `id`'s window, as painted.
fn middle(driver: &Win32TestDriver, shot: &Shot, id: WidgetId) -> Rgb {
    let r = shot.rect(driver.hwnd(id).unwrap());
    shot.at((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

fn reddish((r, _, b): Rgb) -> bool {
    r > b.saturating_add(60)
}

fn bluish((r, _, b): Rgb) -> bool {
    b > r.saturating_add(60)
}

/// Review round 1, finding 6: a translucent panel lifted over its earlier
/// siblings keeps a picture of what it covers. Moved without a change of
/// size from over a red surface to over a blue one, it shows the blue one,
/// not the red one it covered before.
#[test]
fn a_lifted_panel_moved_at_the_same_size_shows_what_is_under_it_now() {
    let _serial = serial();
    let mut driver = start_themed(WindowAppearance::Light, || {
        Column::new()
            .child(
                Surface::new()
                    .width(160.0)
                    .height(80.0)
                    .background(Rgba::rgb(220, 30, 30)),
            )
            .child(
                Surface::new()
                    .width(160.0)
                    .height(80.0)
                    .background(Rgba::rgb(30, 30, 220)),
            )
            .child(
                Surface::new()
                    .width(60.0)
                    .height(40.0)
                    .background(Rgba::new(255, 255, 255, 80)),
            )
            .into()
    });
    let panel = nth(&driver, WidgetKind::Surface, 2);
    move_to(&driver, panel, 40.0, 20.0);
    driver.pump(SETTLE);
    let shot = Shot::take(&driver);
    let over_red = middle(&driver, &shot, panel);
    assert!(reddish(over_red), "over the red surface: {over_red:?}");
    move_to(&driver, panel, 40.0, 100.0);
    driver.pump(SETTLE);
    let shot = Shot::take(&driver);
    let over_blue = middle(&driver, &shot, panel);
    assert!(
        bluish(over_blue),
        "moved over the blue surface, the panel shows {over_blue:?}"
    );
    assert!(driver.take_error().is_none());
}

/// Review round 1, finding 6: an animation under a translucent overlay
/// changes what the overlay must show, step by step, without a batch:
/// half way from red to blue, the veil shows the colour in between, not
/// the red it covered when the animation began.
#[test]
fn an_animated_colour_under_an_overlay_shows_through_it() {
    let _serial = serial();
    let blue = signal(false);
    let mut driver = start_themed(WindowAppearance::Light, move || {
        Column::new()
            .padding(20.0)
            .gap(12.0)
            .child(
                Surface::new()
                    .width(160.0)
                    .height(80.0)
                    .dynamic_background(move || {
                        if blue.get() {
                            Rgba::rgb(30, 30, 220)
                        } else {
                            Rgba::rgb(220, 30, 30)
                        }
                    }),
            )
            .child(opener("Veil", || {
                show_overlay(OverlayPlacement::Fill, || {
                    Surface::new()
                        .background(Rgba::new(255, 255, 255, 80))
                        .into()
                });
            }))
            .child(opener("Turn", move || {
                with_animation(Animation::linear(4000), || blue.set(true));
            }))
            .into()
    });
    driver.simulate_environment(Some(aluminium_core::protocol::Environment::default()));
    driver.take_events();
    let card = nth(&driver, WidgetKind::Surface, 0);
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE);
    let shot = Shot::take(&driver);
    let before = middle(&driver, &shot, card);
    assert!(reddish(before), "under the veil at first: {before:?}");
    driver.perform(nth(&driver, WidgetKind::Button, 1), NativeAction::Click);
    let started = std::time::Instant::now();
    // Between a third and two thirds of the way.
    driver.run_for(std::time::Duration::from_millis(2000));
    let shot = Shot::take(&driver);
    let elapsed = started.elapsed();
    let between = middle(&driver, &shot, card);
    if elapsed < std::time::Duration::from_millis(2800) {
        let (r, _, b) = between;
        assert!(
            i32::from(r).abs_diff(i32::from(b)) < 80,
            "{elapsed:?} into four seconds from red to blue, the veil shows {between:?}"
        );
    }
    driver.run_for(std::time::Duration::from_millis(2500));
    let shot = Shot::take(&driver);
    let after = middle(&driver, &shot, card);
    assert!(
        bluish(after),
        "the card turned blue under the veil, which shows {after:?}"
    );
    assert!(driver.take_error().is_none());
}

/// The dialog test's other half (review round 1, finding 6): text that
/// changes under a dialog's scrim shows its new glyphs, not the old ones.
/// A long label becomes a short one; where its end was is bare scrim.
#[test]
fn text_that_changes_under_a_dialog_shows_its_new_glyphs() {
    let _serial = serial();
    let text = signal(String::from("WWWWWWWWWWWWWWWWWWWWWWWW"));
    let mut driver = start_themed(WindowAppearance::Light, move || {
        Column::new()
            .padding(8.0)
            .gap(8.0)
            .child(Text::dynamic(move || text.get()))
            .child(opener("Open", || {
                Dialog::new("A question", || Text::new("Inside the panel")).show();
            }))
            .into()
    });
    let long = label(&driver, "WWWWWWWWWWWWWWWWWWWWWWWW");
    let hwnd = driver.hwnd(long).unwrap();
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE);
    let shot = Shot::take(&driver);
    let r = shot.rect(hwnd);
    // The far end of the old text, away from the panel in the middle.
    let end = RECT {
        left: r.right - (r.right - r.left) / 4,
        ..r
    };
    assert!(shot.has_ink(end), "the long text is not under the scrim");
    driver.core().handle().setter(&text).set(String::from("W"));
    driver.pump(SETTLE);
    let shot = Shot::take(&driver);
    assert!(
        !shot.has_ink(end),
        "the old glyphs still show where the long text ended"
    );
    assert!(driver.take_error().is_none());
}

/// Review round 1, finding 11: a transparent image is composed over the
/// colour behind it; when the card under it changes colour it is composed
/// again.
#[test]
fn a_transparent_image_follows_the_colour_of_the_card_under_it() {
    let _serial = serial();
    let dir = std::env::temp_dir().join(format!("alu-clear-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("clear.png");
    std::fs::write(&file, clear_png(8, 8)).unwrap();
    let source = file.to_string_lossy().into_owned();
    let blue = signal(false);
    let mut driver = start_themed(WindowAppearance::Light, move || {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .padding(16.0)
                    .dynamic_background(move || {
                        if blue.get() {
                            Rgba::rgb(30, 30, 220)
                        } else {
                            Rgba::rgb(220, 30, 30)
                        }
                    })
                    .child(Image::new(source.clone()).width(48.0).height(48.0)),
            )
            .into()
    });
    let image = driver
        .widgets()
        .into_iter()
        .find(|id| {
            driver
                .snapshot(*id)
                .is_some_and(|s| s.kind == WidgetKind::Image)
        })
        .expect("an image");
    let shot = Shot::take(&driver);
    let first = middle(&driver, &shot, image);
    assert!(reddish(first), "on the red card: {first:?}");
    driver.core().handle().setter(&blue).set(true);
    driver.pump(SETTLE);
    let shot = Shot::take(&driver);
    let now = middle(&driver, &shot, image);
    assert!(bluish(now), "the card is blue, the image shows {now:?}");
    assert!(driver.take_error().is_none());
    drop(driver);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Review round 1, finding 11: a label painted here (a line height of its
/// own) that lies half on a card shows the card under that half and the
/// window under the other, not one colour.
#[test]
fn a_self_painted_label_half_on_a_card_shows_both() {
    use aluminium_core::protocol::{Mutation, Prop};
    let _serial = serial();
    let driver = start_themed(WindowAppearance::Light, || {
        Column::new()
            .child(
                Surface::new()
                    .width(100.0)
                    .height(60.0)
                    .background(Rgba::rgb(220, 30, 30)),
            )
            .child(Text::new("i").line_height(3.0).width(200.0))
            .into()
    });
    let card = nth(&driver, WidgetKind::Surface, 0);
    let text = label(&driver, "i");
    super::batch::apply_batch(
        &driver.session().shared.shell.shared,
        vec![Mutation::SetProp {
            id: card,
            prop: Prop::Backdrop(true),
        }],
    )
    .expect("apply");
    move_to(&driver, text, 0.0, 10.0);
    let mut driver = driver;
    driver.pump(SETTLE);
    let shot = Shot::take(&driver);
    let r = shot.rect(driver.hwnd(text).unwrap());
    // Above the glyph, in the line's leading.
    let on = shot.at(r.left + (r.right - r.left) / 4, r.top + 1);
    let off = shot.at(r.right - 4, r.top + 1);
    let window = shot.at(r.right - 4, r.bottom + 30);
    assert!(reddish(on), "on the card the label shows {on:?}");
    assert!(
        same(off, window),
        "off the card the label shows {off:?}, the window {window:?}"
    );
    assert!(driver.take_error().is_none());
}

/// An 8-bit RGBA PNG of `w` × `h` fully transparent pixels.
fn clear_png(w: u32, h: u32) -> Vec<u8> {
    png(w, h, [0; 4])
}

/// An 8-bit RGBA PNG of `w` × `h` pixels of `color`, stored without
/// compression.
pub(super) fn png(w: u32, h: u32, color: [u8; 4]) -> Vec<u8> {
    fn crc(bytes: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in bytes {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        let sum = crc(&out[start..]);
        out.extend(sum.to_be_bytes());
    }
    let mut raw = Vec::new();
    for _ in 0..h {
        raw.push(0); // no filter
        raw.extend(color.repeat(w as usize));
    }
    // A zlib stream of one stored block.
    let mut z = vec![0x78, 0x01, 1];
    let len = raw.len() as u16;
    z.extend(len.to_le_bytes());
    z.extend((!len).to_le_bytes());
    z.extend(&raw);
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend(((b << 16) | a).to_be_bytes());
    let mut ihdr = Vec::new();
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

// ---------------------------------------------------------------------------
// Phase 5d-1: Fluent controls (wave 5 R5-W3, R5-W7, R5-W11)

/// The window a child window lies in, as a rectangle of the shot.
fn parent_rect(shot: &Shot, hwnd: HWND) -> RECT {
    // SAFETY: a plain query on a live window.
    let parent = unsafe { GetParent(hwnd) }.expect("a parent");
    shot.rect(parent)
}

/// R5-W7: a symbol image (an empty state's icon) draws its glyph; it was
/// an empty frame on Win32. A name the backend does not know draws
/// nothing.
#[test]
fn a_symbol_image_draws_its_glyph() {
    let _serial = serial();
    let view = || {
        Column::new()
            .padding(20.0)
            .gap(20.0)
            .child(Image::symbol("tray").width(80.0).height(80.0))
            .child(Image::symbol("no.such.symbol").width(80.0).height(80.0))
            .into()
    };
    everywhere(view, |driver, what| {
        let shot = Shot::take(driver);
        let known = shot.rect(driver.hwnd(nth(driver, WidgetKind::Image, 0)).unwrap());
        let unknown = shot.rect(driver.hwnd(nth(driver, WidgetKind::Image, 1)).unwrap());
        assert_eq!(known.right - known.left, known.bottom - known.top, "{what}");
        assert!(shot.has_ink(known), "{what}: the symbol drew nothing");
        assert!(!shot.has_ink(unknown), "{what}: an unknown symbol drew");
    });
    assert_eq!(super::images::symbol_icon("tray.fill"), Some(Icon::Mail));
    assert_eq!(
        super::images::symbol_icon("folder.badge.plus"),
        Some(Icon::Folder)
    );
    assert_eq!(super::images::symbol_icon("no.such.symbol"), None);
}

/// R5-W3 and R5-W11: a themed text field is Fluent's 32 points high, and
/// its bottom edge is the strong stroke: darker than its top edge at rest,
/// and the accent, two pixels deep, while it has focus.
#[test]
fn a_themed_text_field_is_32_high_with_a_bottom_stroke() {
    let _serial = serial();
    let view = || {
        Column::new()
            .padding(20.0)
            .gap(20.0)
            .child(TextInput::new().a11y_label("Rest").width(200.0))
            .child(TextInput::new().a11y_label("Focused").width(200.0))
            .into()
    };
    everywhere(view, |driver, what| {
        let scale = driver.window_scale(W);
        let rest = driver.hwnd(nth(driver, WidgetKind::TextInput, 0)).unwrap();
        let shot = Shot::take(driver);
        let field = parent_rect(&shot, rest);
        let height = (field.bottom - field.top) as f32 / scale;
        assert!((height - 32.0).abs() < 1.0, "{what}: the field is {height}");
        let mid = (field.left + field.right) / 2;
        let top = luma(shot.at(mid, field.top));
        let bottom = luma(shot.at(mid, field.bottom - 1));
        let fill = luma(shot.at(mid, (field.top + field.bottom) / 2 + (8.0 * scale) as i32));
        assert!(
            (bottom - fill).abs() > (top - fill).abs() + 20,
            "{what}: the bottom edge ({bottom}) is no stronger than the top ({top}) on {fill}"
        );
        // The editor's window stays inside the field's border.
        let editor = shot.rect(rest);
        assert!(
            editor.top > field.top && editor.bottom < field.bottom,
            "{what}"
        );
    });
    // Focused: the accent, two pixels deep.
    let mut driver = start_themed(WindowAppearance::Light, view);
    let focused = nth(&driver, WidgetKind::TextInput, 1);
    driver.perform(focused, NativeAction::Focus);
    driver.pump(SETTLE);
    let shot = Shot::take(&driver);
    let field = parent_rect(&shot, driver.hwnd(focused).unwrap());
    let mid = (field.left + field.right) / 2;
    for y in [field.bottom - 1, field.bottom - 2] {
        let (r, g, b) = shot.at(mid, y);
        assert!(
            b > r.saturating_add(60) && b > g.saturating_add(20),
            "row {y}: {:?} is not the accent",
            (r, g, b)
        );
    }
}

/// The place of a text field is its drawn box, as the core set it, and the
/// driver says so only while the editor's window is where the box has it. What
/// UI Automation gives as the field's place is that window: within the box's
/// border, a point less at the top and two at the bottom.
#[test]
fn a_themed_text_field_is_placed_as_its_box() {
    let _serial = serial();
    let view = || {
        Column::new()
            .padding(20.0)
            .child(TextInput::new().a11y_label("Name").width(200.0))
            .into()
    };
    everywhere(view, |driver, what| {
        let scale = driver.window_scale(W);
        let id = nth(driver, WidgetKind::TextInput, 0);
        let height = |driver: &Win32TestDriver| driver.native_frame(id).unwrap().height;
        assert!((height(driver) - 32.0).abs() < 0.01, "{what}");
        let editor = driver.hwnd(id).unwrap();
        let was = screen_rect(editor);
        // SAFETY: plain COM calls on a live window of this thread.
        let told = unsafe {
            let client: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
            let element = client.ElementFromHandle(editor).unwrap();
            element.CurrentBoundingRectangle().unwrap()
        };
        assert_eq!(told, was, "{what}");
        let border = |points: f32| (points * scale).round() as i32;
        let want = (32.0 * scale).round() as i32 - border(1.0) - border(2.0);
        assert_eq!(was.bottom - was.top, want, "{what}");
        // A pixel less, and it is no longer where the box has it.
        let size = |less: i32| {
            let (width, height) = (was.right - was.left, was.bottom - was.top - less);
            let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
            // SAFETY: a plain call on a live window of this thread.
            unsafe { SetWindowPos(editor, None, 0, 0, width, height, flags) }.unwrap();
        };
        size(1);
        assert!(height(driver) < 30.0, "{what}: {}", height(driver));
        size(0);
    });
}

/// R5-W11: a native text field has Fluent's drawn frame, not the classic
/// black border: its top edge is a faint stroke, its bottom edge the
/// strong one, and it is 32 points high with its text inside.
#[test]
fn a_native_text_field_has_a_fluent_frame() {
    let _serial = serial();
    let mut driver = start(window(|| {
        Column::new()
            .padding(20.0)
            .child(
                TextInput::new()
                    .text(|| "Some text".to_string())
                    .a11y_label("Native")
                    .control_style(ControlStyle::Native)
                    .width(200.0),
            )
            .into()
    }));
    driver.pump(SETTLE);
    let hwnd = driver.hwnd(nth(&driver, WidgetKind::TextInput, 0)).unwrap();
    let shot = Shot::take(&driver);
    let r = shot.rect(hwnd);
    let scale = driver.window_scale(W);
    let height = (r.bottom - r.top) as f32 / scale;
    assert!((height - 32.0).abs() < 1.0, "the field is {height}");
    let x = (r.left + r.right) / 2;
    let fill = luma(shot.at(r.left + (4.0 * scale) as i32, (r.top + r.bottom) / 2));
    let top = luma(shot.at(x, r.top));
    let bottom = luma(shot.at(x, r.bottom - 1));
    assert!(
        (top - fill).abs() < 40,
        "the top edge ({top}) is a dark border on {fill}"
    );
    assert!(
        (bottom - fill).abs() > (top - fill).abs() + 20,
        "the bottom edge ({bottom}) is no stronger than the top ({top})"
    );
    assert!(shot.has_ink(r), "the text is not drawn");
}

/// R5-W11: a number field's spin buttons are drawn flat (Fluent's), not
/// comctl32's bevelled up-down: at rest the buttons' corners are the
/// field's fill, and each half carries a chevron.
#[test]
fn number_field_spin_buttons_are_flat() {
    let _serial = serial();
    let view = || {
        Column::new()
            .padding(20.0)
            .child(
                NumberInput::new(0.0, 10.0)
                    .value(|| 3.0)
                    .a11y_label("Count")
                    .width(160.0),
            )
            .into()
    };
    everywhere(view, |driver, what| {
        let id = nth(driver, WidgetKind::NumberInput, 0);
        let updown = {
            let st = driver.session().shared.state.borrow();
            st.widgets[&id.0].number.as_ref().unwrap().updown
        };
        let shot = Shot::take(driver);
        let r = shot.rect(updown);
        // The field's fill, just left of the buttons (the text is at the
        // other end).
        let fill = shot.at(r.left - 3, r.top + 1);
        for (x, y) in [
            (r.left, r.top),
            (r.right - 1, r.bottom - 1),
            (r.left, (r.top + r.bottom) / 2),
        ] {
            assert!(
                same(shot.at(x, y), fill),
                "{what}: ({x}, {y}) is {:?}, not the field's {fill:?}: a bevel",
                shot.at(x, y)
            );
        }
        let half = (r.top + r.bottom) / 2;
        assert!(
            shot.has_ink(RECT { bottom: half, ..r }),
            "{what}: no up chevron"
        );
        assert!(
            shot.has_ink(RECT { top: half, ..r }),
            "{what}: no down chevron"
        );
    });
}

/// The overlay scroll bar of widget `id`, if it has one.
fn indicator(driver: &Win32TestDriver, id: WidgetId) -> Option<HWND> {
    let st = driver.session().shared.state.borrow();
    let hwnd = st.widgets[&id.0].indicator;
    (!hwnd.is_invalid()).then_some(hwnd)
}

fn style(hwnd: HWND) -> u32 {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongW, GWL_STYLE};
    // SAFETY: a plain query on a live window.
    unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 }
}

fn visible(hwnd: HWND) -> bool {
    // SAFETY: a plain query.
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd) }.as_bool()
}

/// R5-W12: a scroll view takes no gutter for a classic scroll bar; a thin
/// overlay bar lies over its content's right edge, the visible share of
/// the track long, and follows the scrolling.
#[test]
fn a_scroll_view_has_an_overlay_bar_and_no_gutter() {
    use windows::Win32::UI::WindowsAndMessaging::WS_VSCROLL;
    let _serial = serial();
    let view = || {
        Scroll::new((0..40).fold(Column::new().padding(8.0), |c, i| {
            c.child(Text::new(format!("Row {i}")))
        }))
        .into()
    };
    everywhere(view, |driver, what| {
        let scale = driver.window_scale(W);
        let id = nth(driver, WidgetKind::Scroll, 0);
        let hwnd = driver.hwnd(id).unwrap();
        assert_eq!(
            style(hwnd) & WS_VSCROLL.0,
            0,
            "{what}: a classic scroll bar"
        );
        let bar = indicator(driver, id).unwrap_or_else(|| panic!("{what}: no overlay bar"));
        assert!(visible(bar), "{what}: the overlay bar is hidden");
        let shot = Shot::take(driver);
        let (view, at) = (shot.rect(hwnd), shot.rect(bar));
        let width = (at.right - at.left) as f32 / scale;
        assert!(width <= 4.0, "{what}: the bar is {width} wide at rest");
        assert!(
            at.right <= view.right && view.right - at.right <= (4.0 * scale) as i32,
            "{what}: the bar {at:?} is not over the view's right edge {view:?}"
        );
        assert!(at.top >= view.top && at.bottom <= view.bottom, "{what}");
        assert!(
            ((at.bottom - at.top) as f32) < (view.bottom - view.top) as f32 * 0.6,
            "{what}: the bar {at:?} is not the visible share of {view:?}"
        );
        // The bar is drawn, in a colour of its own.
        let mid = shot.at((at.left + at.right) / 2, (at.top + at.bottom) / 2);
        let beside = shot.at(at.left - (6.0 * scale) as i32, (at.top + at.bottom) / 2);
        assert!(apart(mid, beside) > 60, "{what}: {mid:?} on {beside:?}");
    });
    let driver = start_themed(WindowAppearance::Light, view);
    let id = nth(&driver, WidgetKind::Scroll, 0);
    let bar = indicator(&driver, id).unwrap();
    let before = screen_rect(bar);
    super::frames::scroll_to(&driver.session().shared, id, 10_000);
    let after = screen_rect(bar);
    let view = screen_rect(driver.hwnd(id).unwrap());
    assert!(after.top > before.top, "{before:?} -> {after:?}");
    assert!(
        view.bottom - after.bottom <= 10,
        "at the end: {after:?} in {view:?}"
    );
}

/// R5-W12: a text area has no classic black border and no classic scroll
/// bar: its frame is drawn (`field_frame.rs`) and the overlay bar shows
/// while its text overflows, following the wheel.
#[test]
fn a_text_area_has_a_fluent_frame_and_an_overlay_bar() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Controls::EM_GETFIRSTVISIBLELINE;
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_MOUSEWHEEL, WS_BORDER, WS_VSCROLL,
    };
    let _serial = serial();
    let text = (0..40)
        .map(|i| format!("Line {i}"))
        .collect::<Vec<_>>()
        .join("\r\n");
    let view = move || {
        let notes = signal(text.clone());
        Column::new()
            .padding(20.0)
            .child(TextArea::new().bind(notes).width(240.0).height(120.0))
            .into()
    };
    everywhere(view.clone(), |driver, what| {
        let id = nth(driver, WidgetKind::TextArea, 0);
        let hwnd = driver.hwnd(id).unwrap();
        assert_eq!(
            style(hwnd) & (WS_BORDER.0 | WS_VSCROLL.0),
            0,
            "{what}: {:#x}",
            style(hwnd)
        );
        let bar = indicator(driver, id).unwrap_or_else(|| panic!("{what}: no overlay bar"));
        assert!(visible(bar), "{what}");
        let shot = Shot::take(driver);
        let (field, at) = (shot.rect(hwnd), shot.rect(bar));
        assert!(
            at.right < field.right && at.top > field.top && at.bottom < field.bottom,
            "{what}"
        );
        // The rest border is a faint stroke, not black.
        let mid = (field.left + field.right) / 2;
        let top = shot.at(mid, field.top);
        let outside = shot.at(mid, field.top - 3);
        assert!(
            apart(top, outside) < 120,
            "{what}: the top edge is {top:?} on {outside:?}"
        );
    });
    let driver = start_themed(WindowAppearance::Light, view);
    let id = nth(&driver, WidgetKind::TextArea, 0);
    let hwnd = driver.hwnd(id).unwrap();
    let bar = indicator(&driver, id).unwrap();
    let before = screen_rect(bar);
    let down = WPARAM((-120i16 as u16 as usize) << 16);
    // SAFETY: a live window of this thread.
    let first = unsafe {
        SendMessageW(hwnd, WM_MOUSEWHEEL, Some(down), Some(LPARAM(0)));
        SendMessageW(hwnd, EM_GETFIRSTVISIBLELINE, None, None).0
    };
    assert!(first > 0, "the wheel did not scroll the text");
    assert!(screen_rect(bar).top > before.top, "the bar did not follow");
}

/// `ScrollBars::Classic` on a framed text area: the EDIT keeps its
/// `WS_VSCROLL` bar, and the drawn frame goes round it instead of filling
/// over its arrows and thumb.
#[test]
fn a_classic_text_area_keeps_its_scroll_bar_inside_the_frame() {
    use windows::Win32::UI::Controls::STATE_SYSTEM_INVISIBLE;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetScrollBarInfo, OBJID_VSCROLL, SCROLLBARINFO, WS_VSCROLL,
    };
    let _serial = serial();
    let text = (0..40)
        .map(|i| format!("Line {i}"))
        .collect::<Vec<_>>()
        .join("\r\n");
    let driver = start_themed(WindowAppearance::Light, move || {
        let notes = signal(text.clone());
        Column::new()
            .padding(20.0)
            .child(
                TextArea::new()
                    .bind(notes)
                    .scroll_bars(ScrollBars::Classic)
                    .width(240.0)
                    .height(120.0),
            )
            .into()
    });
    let id = nth(&driver, WidgetKind::TextArea, 0);
    let hwnd = driver.hwnd(id).unwrap();
    assert_ne!(style(hwnd) & WS_VSCROLL.0, 0, "no classic bar");
    assert!(indicator(&driver, id).is_none(), "an overlay bar too");
    let mut info = SCROLLBARINFO {
        cbSize: std::mem::size_of::<SCROLLBARINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a plain query on a live window; info is valid for writes.
    unsafe { GetScrollBarInfo(hwnd, OBJID_VSCROLL, &mut info) }.unwrap();
    assert_eq!(
        info.rgstate[0] & STATE_SYSTEM_INVISIBLE.0,
        0,
        "the bar is hidden"
    );
    let shot = Shot::take(&driver);
    let r = info.rcScrollBar;
    let (left, top) = (r.left - shot.origin.x, r.top - shot.origin.y);
    let (right, bottom) = (r.right - shot.origin.x, r.bottom - shot.origin.y);
    let field = shot.rect(hwnd);
    assert!(
        left >= field.left && right <= field.right && top >= field.top && bottom <= field.bottom,
        "the bar {r:?} is outside the field {field:?}"
    );
    // The arrows' glyphs are dark; the field's fill painted over them
    // would leave none.
    let dark = (top + 1..bottom - 1)
        .flat_map(|y| (left + 1..right - 1).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let (r, g, b) = shot.at(x, y);
            (r as u32 + g as u32 + b as u32) / 3 < 140
        })
        .count();
    assert!(dark > 0, "the classic bar {r:?} is painted over");
}

/// The thumb runs along the track it is painted on: dragged from the top
/// of that track to its end, it reaches the end of the content.
#[test]
fn an_overlay_thumb_dragged_its_whole_track_reaches_the_end() {
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, SetCursorPos, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };
    let _serial = serial();
    let driver = start_themed(WindowAppearance::Light, || {
        Scroll::new((0..40).fold(Column::new().padding(8.0), |c, i| {
            c.child(Text::new(format!("Row {i}")))
        }))
        .into()
    });
    let shared = driver.session().shared.clone();
    let id = nth(&driver, WidgetKind::Scroll, 0);
    let view = screen_rect(driver.hwnd(id).unwrap());
    let bar = indicator(&driver, id).expect("an overlay bar");
    let at = screen_rect(bar);
    let scale = driver.window_scale(W);
    let ends = super::overlay_scroll::track_ends(WidgetKind::Scroll, scale);
    let travel = (view.bottom - ends) - at.bottom;
    assert!(travel > 0, "no travel: {at:?} in {view:?}");
    let x = (at.left + at.right) / 2;
    // SAFETY: the cursor and plain messages to a live window of this
    // thread; the drag reads the cursor position.
    unsafe {
        SetCursorPos(x, at.top + 2).unwrap();
        SendMessageW(bar, WM_LBUTTONDOWN, None, None);
        SetCursorPos(x, at.top + 2 + travel).unwrap();
        SendMessageW(bar, WM_MOUSEMOVE, None, None);
        SendMessageW(bar, WM_LBUTTONUP, None, None);
    }
    let (offset, _, _, max) = super::frames::snapshot_scroll(&shared, id).unwrap();
    assert_eq!(offset, max, "the whole track reaches {offset} of {max}");
}

/// The thumb sits directly above its own scroll view: a dialog's scrim
/// over the window stays above it, and it takes no input there.
#[test]
fn an_overlay_thumb_stays_under_a_dialogs_scrim() {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindow, SendMessageW, WindowFromPoint, GW_HWNDPREV, WM_LBUTTONDOWN,
    };
    let _serial = serial();
    let mut driver = start_themed(WindowAppearance::Light, || {
        Column::new()
            .child(opener("Open", || {
                Dialog::new("A question", || Text::new("Inside")).show();
            }))
            .child(
                Scroll::new((0..40).fold(Column::new().padding(8.0), |c, i| {
                    c.child(Text::new(format!("Row {i}")))
                }))
                .grow(),
            )
            .into()
    });
    let id = nth(&driver, WidgetKind::Scroll, 0);
    let scroll = driver.hwnd(id).unwrap();
    let bar = indicator(&driver, id).expect("an overlay bar");
    let r = screen_rect(bar);
    let mid = windows::Win32::Foundation::POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    };
    // SAFETY: plain window-manager queries.
    unsafe {
        assert_eq!(WindowFromPoint(mid), bar, "the thumb is not hit");
        assert_eq!(GetWindow(scroll, GW_HWNDPREV).ok(), Some(bar));
    }
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE);
    // SAFETY: plain window-manager queries.
    unsafe {
        assert_eq!(
            GetWindow(scroll, GW_HWNDPREV).ok(),
            Some(bar),
            "the thumb left its scroll view"
        );
        assert_ne!(
            WindowFromPoint(mid),
            bar,
            "the thumb is hit through the scrim"
        );
        SendMessageW(bar, WM_LBUTTONDOWN, None, None);
        assert_ne!(GetCapture(), bar, "a press under the scrim started a drag");
    }
}

/// A disabled text area's thumb takes no input: it is not hit, and a
/// press on it starts no drag.
#[test]
fn a_disabled_text_areas_thumb_takes_no_input() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, IsWindowEnabled};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WindowFromPoint, WM_LBUTTONDOWN};
    let _serial = serial();
    let text = (0..40)
        .map(|i| format!("Line {i}"))
        .collect::<Vec<_>>()
        .join("\r\n");
    let driver = start_themed(WindowAppearance::Light, move || {
        let notes = signal(text.clone());
        Column::new()
            .padding(20.0)
            .child(
                TextArea::new()
                    .bind(notes)
                    .enabled(false)
                    .width(240.0)
                    .height(120.0),
            )
            .into()
    });
    let id = nth(&driver, WidgetKind::TextArea, 0);
    let bar = indicator(&driver, id).expect("an overlay bar");
    let r = screen_rect(bar);
    let mid = windows::Win32::Foundation::POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    };
    // SAFETY: plain queries and a plain message to a live window.
    unsafe {
        assert!(!IsWindowEnabled(bar).as_bool(), "the thumb is enabled");
        assert_ne!(WindowFromPoint(mid), bar, "the thumb is hit");
        SendMessageW(bar, WM_LBUTTONDOWN, None, None);
        assert_ne!(GetCapture(), bar, "a press started a drag");
    }
}

/// R5-W12: a status bar along the window's bottom edge has no box: the
/// status bar component draws one divider along its top, not the sides
/// and bottom that lay on the window's frame.
#[test]
fn a_status_bar_along_the_window_edge_is_not_boxed() {
    use aluminium_core::components::shell::StatusBar;
    let _serial = serial();
    let view = || {
        Column::new()
            .child(Column::new().grow().child(Text::new("Body")))
            .child(StatusBar::new().text("3 items"))
            .into()
    };
    everywhere(view, |driver, what| {
        let shot = Shot::take(driver);
        let (w, h) = shot.size;
        // The outermost surface around the status text that spans the
        // window and lies in its lower half: the bar with its divider.
        let mut bar = None;
        let mut at = driver.hwnd(label(driver, "3 items"));
        while let Some(hwnd) = at {
            let r = shot.rect(hwnd);
            if r.top < h / 2 {
                break;
            }
            if r.left <= 0 && r.right >= w {
                bar = Some(hwnd);
            }
            // SAFETY: a plain query on a live window.
            at = unsafe { GetParent(hwnd) }.ok();
        }
        let r = shot.rect(bar.expect("a bar spanning the window"));
        assert_eq!(r.bottom, h, "{what}: the bar is not at the bottom");
        let (mid_x, mid_y) = (w * 3 / 4, (r.top + r.bottom) / 2);
        let fill = shot.at(mid_x, mid_y);
        for (x, y, edge) in [
            (mid_x, h - 1, "bottom"),
            (0, mid_y, "left"),
            (w - 1, mid_y, "right"),
        ] {
            assert!(
                same(shot.at(x, y), fill),
                "{what}: the {edge} edge is {:?}, the bar {fill:?}",
                shot.at(x, y)
            );
        }
        assert!(
            !same(shot.at(mid_x, r.top), fill),
            "{what}: the top divider is gone"
        );
    });
}

/// The status bar's divider is the component's: any other bordered surface
/// keeps all its sides, even one that fills the window's content.
#[test]
fn a_bordered_surface_filling_the_window_keeps_all_its_sides() {
    let _serial = serial();
    let view = || {
        Surface::new()
            .grow()
            .background(Rgba::rgb(240, 240, 240))
            .border_color(Rgba::rgb(200, 0, 0))
            .border_width(2.0)
            // Padded, as a bordered surface's content is.
            .padding(12.0)
            .child(Text::new("Inside"))
            .into()
    };
    everywhere(view, |driver, what| {
        let shot = Shot::take(driver);
        let (w, h) = shot.size;
        let red = Rgba::rgb(200, 0, 0);
        // The surface's own frame: it reaches the window's sides and
        // bottom (its top may sit under the window's top inset).
        let r = shot.rect(driver.hwnd(nth(driver, WidgetKind::Surface, 0)).unwrap());
        assert!(
            r.left <= 0 && r.right >= w && r.bottom >= h,
            "{what}: the surface {r:?} does not fill the {w}x{h} window"
        );
        let (mid_x, mid_y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let missing = [
            (mid_x, r.top.max(0), "top"),
            (mid_x, r.bottom.min(h) - 1, "bottom"),
            (r.left.max(0), mid_y, "left"),
            (r.right.min(w) - 1, mid_y, "right"),
        ]
        .into_iter()
        .filter(|&(x, y, _)| apart(shot.at(x, y), (red.r, red.g, red.b)) >= 40)
        .map(|(x, y, edge)| format!("{edge} {:?}", shot.at(x, y)))
        .collect::<Vec<_>>();
        // Every side is checked, and the rows at the top shown, so one run
        // says which sides are missing and where the surface lies.
        let rows: Vec<_> = (0..4.min(h)).map(|y| shot.at(mid_x, y)).collect();
        assert!(
            missing.is_empty(),
            "{what}: no border on {missing:?}; the surface is {r:?} in {w}x{h}, \
             its top rows {rows:?}"
        );
    });
}

/// R5-W17: a core dialog's modal overlay dims the command bar too, as the
/// drawn alert does.
#[test]
fn a_modal_dialog_dims_the_command_bar() {
    let _serial = serial();
    let app = App::new().window(
        Window::new("Bar", || {
            Column::new()
                .padding(12.0)
                .child(opener("Open", || {
                    Dialog::new("A question", || Text::new("Inside")).show();
                }))
                .into()
        })
        .style(WindowStyle::Unified)
        .size(480.0, 300.0)
        .toolbar(|| Toolbar::new().item(ToolbarItem::button("Add").icon(Icon::Add))),
    );
    let mut driver = start(app);
    let dimmed = |driver: &Win32TestDriver| {
        let st = driver.session().shared.shell_state();
        st.windows[&W.0].bar.as_ref().expect("a command bar").dimmed
    };
    let bar_pixel = |driver: &Win32TestDriver| {
        let hwnd = driver.session().shared.shell_state().windows[&W.0]
            .bar
            .as_ref()
            .unwrap()
            .hwnd;
        let shot = Shot::take(driver);
        let r = shot.rect(hwnd);
        shot.at(r.right - 8, (r.top + r.bottom) / 2)
    };
    assert!(!dimmed(&driver));
    let before = bar_pixel(&driver);
    driver.perform(nth(&driver, WidgetKind::Button, 0), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(dimmed(&driver), "the bar is not dimmed under the dialog");
    let after = bar_pixel(&driver);
    assert!(apart(before, after) > 20, "{before:?} -> {after:?}");
}

/// The typed override: `ScrollBars::Classic` keeps the themed `WS_VSCROLL`
/// bar in a gutter the layout reserves, and no overlay bar; switching back
/// to `Overlay` drops both.
#[test]
fn a_classic_scroll_view_keeps_its_bar_and_gutter() {
    use windows::Win32::UI::WindowsAndMessaging::WS_VSCROLL;
    let _serial = serial();
    let bars = signal(ScrollBars::Classic);
    let mut driver = start(window(move || {
        Scroll::new((0..40).fold(Column::new(), |c, i| {
            c.child(
                Surface::new()
                    .height(20.0)
                    .background(Rgba::rgb(200, 30, 30))
                    .child(Text::new(format!("Row {i}"))),
            )
        }))
        .scroll_bars(bars)
        .into()
    }));
    let check = |driver: &Win32TestDriver, classic: bool| {
        let id = nth(driver, WidgetKind::Scroll, 0);
        let hwnd = driver.hwnd(id).unwrap();
        let flag = driver.session().shared.state.borrow().widgets[&id.0].classic_bars;
        assert_eq!(flag, classic, "the backend's ScrollBars");
        assert_eq!(style(hwnd) & WS_VSCROLL.0 != 0, classic, "WS_VSCROLL");
        assert_eq!(
            indicator(driver, id).is_some_and(visible),
            !classic,
            "the overlay bar"
        );
        let view = screen_rect(hwnd);
        let row = screen_rect(driver.hwnd(nth(driver, WidgetKind::Surface, 0)).unwrap());
        let gap = view.right - row.right;
        assert_eq!(gap > 8, classic, "the gutter is {gap} px");
    };
    check(&driver, true);
    driver
        .core()
        .handle()
        .setter(&bars)
        .set(ScrollBars::Overlay);
    driver.pump(SETTLE);
    check(&driver, false);
}
