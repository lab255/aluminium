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
use windows::Win32::UI::WindowsAndMessaging::{GetParent, SetWindowTextW};

use super::driver::Win32TestDriver;
use super::tests::{nth, screen_rect, serial, SETTLE};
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
fn start_themed(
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
            apart(corner, beside) * 2 < fill,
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
                let right = shot.at(r.right - 2, (r.top + r.bottom) / 2);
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
