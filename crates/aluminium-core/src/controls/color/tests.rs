//! The drawn colour picker, driven headless by real keys, pointer presses
//! and assistive clients (`WAVE6.md` §5.6).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Duration;

use super::model::Hsva;
use super::*;
use crate::app::{App, Window};
use crate::components::content::{Field, Form, Section};
use crate::headless::{headless_capabilities, HeadlessUi};
use crate::metrics::{DefaultMetrics, PlatformMetrics};
use crate::protocol::{
    AccessibilityRole, Capabilities, ColorValue, Event, Key, Modifiers, Mutation, NativeParent,
    PointerButton, PointerEvent, PointerPhase, SystemColor, TextStyle, WidgetId, WidgetKind,
    WindowId,
};
use crate::reactive::{signal, Signal};
use crate::theme::{ColorToken, FormStyle, Platform, Theme, ThemeScope};
use crate::view::{Button, Column};

const BLUE: Rgba = Rgba::rgb(0x33, 0x66, 0x99);
const RED: Rgba = Rgba::rgb(255, 0, 0);
const GREEN: Rgba = Rgba::rgb(0, 128, 0);

/// The headless metrics with a platform and a body font.
#[derive(Clone, Copy)]
struct System {
    platform: Platform,
    body: f32,
}

impl Default for System {
    fn default() -> Self {
        System {
            platform: Platform::MacOS,
            body: DefaultMetrics.body_font().size,
        }
    }
}

impl PlatformMetrics for System {
    fn control_metrics(
        &self,
        kind: WidgetKind,
        size: ControlSize,
    ) -> crate::metrics::ControlMetrics {
        DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> TextStyle {
        TextStyle {
            size: self.body,
            ..DefaultMetrics.body_font()
        }
    }
    fn system_color(&self, color: SystemColor, appearance: crate::protocol::Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> Platform {
        self.platform
    }
}

struct T {
    ui: HeadlessUi,
    window: WindowId,
}

impl T {
    fn new(view: impl Fn() -> View + 'static) -> T {
        T::with(System::default(), headless_capabilities(), view)
    }

    fn with(system: System, caps: Capabilities, view: impl Fn() -> View + 'static) -> T {
        let core = crate::UiCore::new(App::new().window(Window::new("t", view).size(500.0, 600.0)));
        core.set_metrics(system);
        core.set_capabilities(caps);
        let mut ui = HeadlessUi::from_core(core, caps);
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        let window = *ui.windows.keys().next().expect("a window");
        T { ui, window }
    }

    fn id(&self, id: &str) -> WidgetId {
        self.ui
            .find_by_test_id(id)
            .unwrap_or_else(|| panic!("no {id:?} in\n{}", self.ui.a11y_tree()))
    }

    fn has(&self, id: &str) -> bool {
        self.ui.find_by_test_id(id).is_some()
    }

    fn is_open(&self) -> bool {
        self.has("c.panel")
    }

    fn settle(&mut self) {
        self.ui.run_until_idle(Duration::from_secs(1)).unwrap();
    }

    fn press(&mut self, key: Key) {
        self.press_with(key, Modifiers::NONE);
    }

    fn press_with(&mut self, key: Key, modifiers: Modifiers) {
        let before = self.ui.focused();
        self.ui.press_key(self.window, key, modifiers);
        if key == Key::Tab && self.ui.focused() == before && !self.ui.core().key_consumed() {
            self.ui
                .tab(self.window, !modifiers.contains(Modifiers::SHIFT));
        }
        self.settle();
    }

    /// The point `(x, y)` of the way across and down the widget `id`.
    fn at(&self, id: &str, x: f32, y: f32) -> (f32, f32) {
        let f = self.ui.absolute_frame(self.id(id));
        (f.x + f.width * x, f.y + f.height * y)
    }

    fn down(&mut self, id: &str, x: f32, y: f32) {
        let (x, y) = self.at(id, x, y);
        self.ui
            .pointer_down(self.window, x, y, PointerButton::Primary);
        self.settle();
    }

    fn drag(&mut self, id: &str, x: f32, y: f32) {
        let (x, y) = self.at(id, x, y);
        self.ui.pointer_move(self.window, x, y);
        self.settle();
    }

    fn up(&mut self, id: &str, x: f32, y: f32) {
        let (x, y) = self.at(id, x, y);
        self.ui
            .pointer_up(self.window, x, y, PointerButton::Primary);
        self.settle();
    }

    fn click(&mut self, id: &str) {
        self.down(id, 0.5, 0.5);
        self.up(id, 0.5, 0.5);
    }

    /// A click in the corner of the window, outside any flyout.
    fn click_outside(&mut self) {
        for up in [false, true] {
            let (x, y) = (499.0, 599.0);
            match up {
                false => {
                    self.ui
                        .pointer_down(self.window, x, y, PointerButton::Primary);
                }
                true => self
                    .ui
                    .pointer_up(self.window, x, y, PointerButton::Primary),
            }
            self.settle();
        }
    }

    /// Type `text` in the hex field in place of what it has.
    fn type_hex(&mut self, text: &str) {
        let id = self.id("c.hex");
        self.ui.focus(id);
        self.ui.type_text(id, text);
        self.settle();
    }

    fn adjust(&mut self, id: &str, value: f64) {
        let id = self.id(id);
        self.ui.adjust_accessibility(id, value);
        self.settle();
    }

    fn focused(&self) -> String {
        self.ui
            .focused()
            .and_then(|id| self.ui.widget(id).a11y_identifier.clone())
            .unwrap_or_default()
    }

    fn text(&self, id: &str) -> String {
        self.ui.widget(self.id(id)).text.clone()
    }

    fn name(&self, id: &str) -> String {
        let w = self.ui.widget(self.id(id));
        w.accessible_name().unwrap_or_default().to_owned()
    }

    /// The accessible value of a slider, in words.
    fn says(&self, id: &str) -> String {
        let range = &self.ui.widget(self.id(id)).wave6.range;
        range.as_ref().unwrap().words().unwrap().to_owned()
    }

    fn selected(&self, id: &str) -> bool {
        self.ui.widget(self.id(id)).chrome.a11y_selected
    }

    fn fill(&self, id: &str) -> Option<Rgba> {
        self.ui.widget(self.id(id)).background
    }
}

/// What a picker told the app: each colour, in order.
type Told = Rc<RefCell<Vec<Rgba>>>;

/// A picker of `start` with test id `c`, its signal and what it told.
fn picker(
    start: Rgba,
    build: impl Fn(ColorPicker) -> ColorPicker + 'static,
) -> (T, Signal<Rgba>, Told) {
    picker_on(System::default(), headless_capabilities(), start, build)
}

fn picker_on(
    system: System,
    caps: Capabilities,
    start: Rgba,
    build: impl Fn(ColorPicker) -> ColorPicker + 'static,
) -> (T, Signal<Rgba>, Told) {
    let slot = Rc::new(Cell::new(None));
    let told = Told::default();
    let (s, log) = (slot.clone(), told.clone());
    let t = T::with(system, caps, move || {
        let color = signal(start);
        s.set(Some(color));
        let log = log.clone();
        let picker = ColorPicker::new(color)
            .test_id("c")
            .on_change(move |c| log.borrow_mut().push(c));
        Column::new()
            .padding(20.0)
            .align(crate::style::Align::Start)
            .child(build(picker))
            .child(Button::new("After").test_id("after"))
            .into()
    });
    (t, slot.get().unwrap(), told)
}

fn inline(p: ColorPicker) -> ColorPicker {
    p.style(ColorPickerStyle::Inline)
}

/// Saturation, brightness and hue as the user sees them.
fn hsv(color: Rgba) -> (i32, i32, i32) {
    let c = Hsva::of(color, None);
    let round = |v: f64| v.round() as i32;
    (round(c.s * 100.0), round(c.v * 100.0), round(c.h))
}

// ---- the well and its flyout -----------------------------------------------------

#[test]
fn a_well_opens_the_panel_by_pointer_and_by_keyboard() {
    for style in [None, Some(ColorPickerStyle::Well)] {
        let (mut t, color, _) = picker(BLUE, move |p| match style {
            Some(style) => p.style(style),
            None => p,
        });
        assert!(!t.is_open());
        t.click("c");
        assert!(t.is_open());
        assert_eq!(t.focused(), "c.saturation");
        t.press(Key::Escape);
        assert!(!t.is_open());
        assert_eq!(t.focused(), "c", "the focus goes back to the well");
        t.press(Key::Space);
        assert!(t.is_open());
        assert_eq!(color.get(), BLUE);
    }
}

#[test]
fn a_press_let_go_of_elsewhere_opens_nothing() {
    let (mut t, ..) = picker(BLUE, |p| p);
    t.down("c", 0.5, 0.5);
    t.up("after", 0.5, 0.5);
    assert!(!t.is_open());
}

#[test]
fn return_opens_it_only_where_a_focused_control_takes_return() {
    for (platform, opens) in [
        (Platform::MacOS, false),
        (Platform::Windows, true),
        (Platform::Linux, true),
    ] {
        let system = System {
            platform,
            ..System::default()
        };
        let (mut t, ..) = picker_on(system, headless_capabilities(), BLUE, |p| p.autofocus());
        assert_eq!(t.focused(), "c");
        t.press(Key::Enter);
        assert_eq!(t.is_open(), opens, "{platform:?}");
    }
}

#[test]
fn escape_restores_the_colour_from_before_and_keep_does_not() {
    for update in [ColorUpdate::Live, ColorUpdate::OnCommit] {
        for escape in [None, Some(FlyoutEscape::Revert), Some(FlyoutEscape::Keep)] {
            let (mut t, color, told) = picker(BLUE, move |p| {
                let p = p.update(update);
                match escape {
                    Some(escape) => p.escape(escape),
                    None => p,
                }
            });
            t.click("c");
            t.press(Key::ArrowRight);
            t.down("c.hue", 0.9, 0.5);
            t.up("c.hue", 0.9, 0.5);
            let chosen = color.get();
            assert_ne!(chosen, BLUE);
            t.press(Key::Escape);
            assert!(!t.is_open());
            let keeps = escape == Some(FlyoutEscape::Keep);
            assert_eq!(
                color.get(),
                if keeps { chosen } else { BLUE },
                "{update:?} {escape:?}"
            );
            assert_eq!(told.borrow().last(), Some(&color.get()));
        }
    }
}

#[test]
fn escape_reaches_the_flyout_from_every_part_of_it() {
    for from in ["c.saturation", "c.hue", "c.opacity", "c.hex", "c.swatch.1"] {
        let (mut t, color, _) = picker(BLUE, |p| p.alpha(true).palette(vec![RED, GREEN]));
        t.click("c");
        t.press(Key::ArrowRight);
        assert_ne!(color.get(), BLUE);
        let id = t.id(from);
        // A swatch that is no Tab stop is reached by the arrow keys.
        if from == "c.swatch.1" {
            let first = t.id("c.swatch.0");
            t.ui.focus(first);
            t.press(Key::ArrowRight);
        } else {
            t.ui.focus(id);
        }
        assert_eq!(t.focused(), from);
        t.press(Key::Escape);
        assert!(!t.is_open(), "{from}");
        assert_eq!(color.get(), BLUE, "{from}");
    }
}

/// Without the capability the flyout's parts take Escape themselves.
#[test]
fn escape_works_where_surfaces_have_no_key_roles() {
    let mut caps = headless_capabilities();
    caps.surface_button_roles = false;
    for from in ["c.saturation", "c.hue"] {
        let (mut t, color, _) = picker_on(System::default(), caps, BLUE, |p| p);
        t.click("c");
        t.press(Key::ArrowUp);
        assert_ne!(color.get(), BLUE);
        let id = t.id(from);
        t.ui.focus(id);
        t.press(Key::Escape);
        assert!(!t.is_open(), "{from}");
        assert_eq!(color.get(), BLUE, "{from}");
    }
}

#[test]
fn a_click_outside_closes_it_and_keeps_the_colour() {
    for update in [ColorUpdate::Live, ColorUpdate::OnCommit] {
        for escape in [FlyoutEscape::Revert, FlyoutEscape::Keep] {
            let (mut t, color, _) = picker(BLUE, move |p| p.update(update).escape(escape));
            t.click("c");
            t.press(Key::ArrowRight);
            t.click_outside();
            assert!(!t.is_open());
            assert_eq!(hsv(color.get()).0, 68, "{update:?} {escape:?}");
        }
    }
}

/// The keyboard's own way to close it and keep the colour. The window's
/// default button beneath does not hear of the key.
#[test]
fn return_closes_it_and_keeps_the_colour() {
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let system = System {
            platform,
            ..System::default()
        };
        let clicks = Rc::new(Cell::new(0));
        let n = clicks.clone();
        let mut t = T::with(system, headless_capabilities(), move || {
            let n = n.clone();
            let color = signal(BLUE);
            Column::new()
                .child(ColorPicker::new(color).test_id("c"))
                .child(
                    Button::new("OK")
                        .role(crate::protocol::ButtonRole::Default)
                        .on_click(move || n.set(n.get() + 1)),
                )
                .into()
        });
        t.click("c");
        t.press(Key::ArrowRight);
        t.press(Key::Enter);
        assert!(!t.is_open(), "{platform:?}");
        assert_eq!(clicks.get(), 0, "{platform:?}");
        assert!(t.text("c").ends_with("#316599"), "{}", t.text("c"));
    }
}

#[test]
fn a_colour_from_the_app_is_shown_and_is_what_escape_restores() {
    let (mut t, color, told) = picker(BLUE, |p| p);
    t.click("c");
    t.press(Key::ArrowRight);
    color.set(GREEN);
    t.settle();
    assert!(t.is_open());
    assert_eq!(t.text("c.hex"), "#008000");
    assert_eq!(t.says("c.hue"), "120°");
    t.press(Key::ArrowDown);
    assert_ne!(color.get(), GREEN);
    t.press(Key::Escape);
    assert_eq!(color.get(), GREEN);
    // The app's own change was not told back to it.
    let told = told.borrow();
    assert_eq!(told.iter().filter(|c| **c == GREEN).count(), 1);
}

/// An app that answers a colour with one of its own keeps the last word.
#[test]
fn a_colour_the_app_corrects_is_shown_corrected() {
    let mut t = T::new(|| {
        let color = signal(BLUE);
        ColorPicker::new(color)
            .on_change(move |c| {
                color.set(Rgba {
                    b: c.b / 16 * 16,
                    ..c
                })
            })
            .style(ColorPickerStyle::Inline)
            .test_id("c")
            .into()
    });
    t.type_hex("#010203");
    t.press(Key::Enter);
    assert_eq!(t.text("c.hex"), "#010200");
}

#[test]
fn the_flyout_goes_with_a_picker_that_is_disabled_hidden_or_removed() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum How {
        Disabled,
        Hidden,
        Removed,
    }
    for how in [How::Disabled, How::Hidden, How::Removed] {
        for update in [ColorUpdate::Live, ColorUpdate::OnCommit] {
            let slot = Rc::new(Cell::new(None));
            let s = slot.clone();
            let mut t = T::new(move || {
                let (color, off) = (signal(BLUE), signal(false));
                s.set(Some((color, off)));
                let is = move |this| how == this && off.get();
                Column::new()
                    .align(crate::style::Align::Start)
                    .child(crate::view::Dyn::new(move || match is(How::Removed) {
                        true => Column::new().into(),
                        false => ColorPicker::new(color)
                            .update(update)
                            .enabled(move || !is(How::Disabled))
                            .hidden(move || is(How::Hidden))
                            .test_id("c")
                            .into(),
                    }))
                    .into()
            });
            let (color, off) = slot.get().unwrap();
            t.click("c");
            t.down("c.square", 0.5, 0.5);
            t.drag("c.square", 0.9, 0.1);
            let dragged = color.get();
            assert_eq!(dragged == BLUE, update == ColorUpdate::OnCommit);
            off.set(true);
            t.settle();
            assert!(!t.is_open(), "{how:?}");
            t.ui.pointer_move(t.window, 10.0, 10.0);
            t.ui.pointer_up(t.window, 10.0, 10.0, PointerButton::Primary);
            t.settle();
            assert_eq!(color.get(), dragged, "{how:?} {update:?}");
        }
    }
}

// ---- the square ------------------------------------------------------------------

#[test]
fn every_key_of_the_square() {
    let (mut t, color, _) = picker(Rgba::rgb(128, 64, 64), |p| inline(p).autofocus());
    assert_eq!(hsv(color.get()), (50, 50, 0));
    assert_eq!(t.focused(), "c.saturation");
    let shift = Modifiers::SHIFT;
    for (key, modifiers, s, v, on) in [
        (Key::ArrowRight, Modifiers::NONE, 51, 50, "c.saturation"),
        (Key::ArrowLeft, Modifiers::NONE, 50, 50, "c.saturation"),
        (Key::ArrowUp, Modifiers::NONE, 50, 51, "c.brightness"),
        (Key::ArrowDown, Modifiers::NONE, 50, 50, "c.brightness"),
        (Key::ArrowRight, shift, 60, 50, "c.saturation"),
        (Key::ArrowLeft, shift, 50, 50, "c.saturation"),
        (Key::ArrowUp, shift, 50, 60, "c.brightness"),
        (Key::ArrowDown, shift, 50, 50, "c.brightness"),
    ] {
        t.press_with(key, modifiers);
        assert_eq!(t.says("c.saturation"), format!("{s}%"), "{key:?}");
        assert_eq!(t.says("c.brightness"), format!("{v}%"), "{key:?}");
        assert_eq!(t.focused(), on, "{key:?}");
    }
    // To the ends, and no further.
    for _ in 0..12 {
        t.press_with(Key::ArrowRight, shift);
        t.press_with(Key::ArrowUp, shift);
    }
    assert_eq!(color.get(), RED);
    // Not its keys.
    for (key, modifiers) in [
        (Key::ArrowRight, Modifiers::PRIMARY),
        (Key::Character('a'), Modifiers::NONE),
        (Key::Home, Modifiers::NONE),
    ] {
        t.ui.press_key(t.window, key, modifiers);
        assert!(!t.ui.core().key_consumed(), "{key:?}");
    }
}

#[test]
fn the_square_is_one_tab_stop() {
    let (mut t, ..) = picker(BLUE, |p| inline(p).alpha(true).palette(vec![RED, GREEN]));
    let first = t.id("c.saturation");
    t.ui.focus(first);
    t.press(Key::ArrowUp);
    let mut stops = vec![t.focused()];
    for _ in 0..5 {
        t.press(Key::Tab);
        stops.push(t.focused());
    }
    assert_eq!(
        stops,
        [
            "c.brightness",
            "c.hue",
            "c.opacity",
            "c.hex",
            "c.swatch.0",
            "after"
        ]
    );
}

/// The app's handle focuses the square wherever the arrow keys left it, the
/// swatch that is the Tab stop, or the well.
#[test]
fn an_apps_focus_handle_reaches_the_part_that_takes_the_focus() {
    let styles = [
        (ColorPickerStyle::Inline, Key::ArrowUp, "c.brightness"),
        (ColorPickerStyle::Inline, Key::ArrowRight, "c.saturation"),
        (ColorPickerStyle::Swatches, Key::End, "c.swatch.2"),
        (ColorPickerStyle::Well, Key::ArrowRight, "c"),
    ];
    for (style, key, to) in styles {
        let mut t = T::new(move || {
            let (color, handle) = (signal(RED), FocusHandle::new());
            let to = handle.clone();
            let picker = ColorPicker::new(color).style(style);
            Column::new()
                .child(
                    picker
                        .palette(vec![RED, GREEN, BLUE])
                        .focus_handle(&handle)
                        .autofocus()
                        .test_id("c"),
                )
                .child(
                    Button::new("Back")
                        .test_id("back")
                        .on_click(move || to.focus()),
                )
                .into()
        });
        t.press(key);
        assert_eq!(t.focused(), to, "{style:?}");
        let id = t.id("back");
        t.ui.focus(id);
        assert_eq!(t.focused(), "back");
        t.ui.click_id(id);
        t.settle();
        assert_eq!(t.focused(), to, "{style:?}");
    }
}

#[test]
fn a_drag_sets_both_to_where_the_pointer_is_and_stops_at_the_edges() {
    let (mut t, color, _) = picker(RED, inline);
    t.down("c.square", 0.5, 0.5);
    assert_eq!(t.focused(), "c.saturation");
    assert_eq!(hsv(color.get()), (50, 50, 0));
    t.drag("c.square", -2.0, -2.0);
    assert_eq!(color.get(), Rgba::rgb(255, 255, 255));
    t.drag("c.square", 3.0, -2.0);
    assert_eq!(color.get(), RED);
    t.drag("c.square", 3.0, 3.0);
    assert_eq!(color.get(), Rgba::rgb(0, 0, 0));
    t.up("c.square", 3.0, 3.0);
    // Let go of: it no longer follows.
    t.drag("c.square", 0.5, 0.5);
    assert_eq!(color.get(), Rgba::rgb(0, 0, 0));
}

#[test]
fn a_secondary_press_drags_nothing() {
    let (mut t, color, _) = picker(BLUE, inline);
    for part in ["c.square", "c.hue"] {
        let (x, y) = t.at(part, 0.9, 0.5);
        t.ui.pointer_down(t.window, x, y, PointerButton::Secondary);
        t.ui.pointer_up(t.window, x, y, PointerButton::Secondary);
        t.settle();
        assert_eq!(color.get(), BLUE, "{part}");
    }
}

/// The knob is on the colour: its middle is where a press gives the same
/// colour again, to the half point its place is rounded to.
#[test]
fn the_knob_is_where_a_press_gives_its_colour() {
    for body in [13.0, 26.0] {
        let system = System {
            body,
            ..System::default()
        };
        for start in [BLUE, RED, GREEN, Rgba::rgb(250, 240, 230)] {
            let (mut t, color, _) = picker_on(system, headless_capabilities(), start, inline);
            let knob = knob_of(&t, "c.saturation");
            let (x, y) = (knob.x + knob.width / 2.0, knob.y + knob.height / 2.0);
            t.ui.pointer_down(t.window, x, y, PointerButton::Primary);
            t.ui.pointer_up(t.window, x, y, PointerButton::Primary);
            t.settle();
            let now = color.get();
            for (a, b) in [(now.r, start.r), (now.g, start.g), (now.b, start.b)] {
                assert!(a.abs_diff(b) <= 1, "{now:?} {start:?}");
            }
        }
    }
}

/// The frame of the one surface in `part` that is as large as a thumb.
fn knob_of(t: &T, part: &str) -> crate::protocol::Rect {
    t.ui.absolute_frame(knob_id(t, part))
}

fn knob_id(t: &T, part: &str) -> WidgetId {
    let part = t.id(part);
    let children = t.ui.native_children(NativeParent::SurfaceContent(part));
    let last = children
        .iter()
        .rfind(|id| t.ui.widget(**id).kind == WidgetKind::Surface);
    *last.expect("a knob")
}

#[test]
fn the_hue_and_saturation_come_back_through_black_and_grey() {
    for update in [ColorUpdate::Live, ColorUpdate::OnCommit] {
        let (mut t, color, _) = picker(BLUE, move |p| inline(p).update(update));
        let hue = t.says("c.hue");
        t.adjust("c.brightness", 0.0);
        assert_eq!(color.get(), Rgba::rgb(0, 0, 0));
        assert_eq!(
            (t.says("c.hue"), t.says("c.saturation")),
            (hue.clone(), "67%".into())
        );
        t.adjust("c.saturation", 0.0);
        t.adjust("c.brightness", 60.0);
        assert_eq!(color.get(), Rgba::rgb(153, 153, 153));
        assert_eq!(t.says("c.hue"), hue);
        t.adjust("c.saturation", 200.0 / 3.0);
        assert_eq!(color.get(), BLUE);
    }
}

// ---- the sliders -------------------------------------------------------------------

#[test]
fn every_key_of_the_sliders() {
    let (mut t, color, _) = picker(GREEN, |p| inline(p).alpha(true));
    for (id, unit, start, steps) in [
        (
            "c.hue",
            "°",
            120,
            [121, 122, 121, 120, 130, 120, 0, 0, 360, 360],
        ),
        (
            "c.opacity",
            "%",
            100,
            [100, 100, 99, 98, 100, 90, 0, 0, 100, 100],
        ),
    ] {
        let slider = t.id(id);
        t.ui.focus(slider);
        assert_eq!(t.says(id), format!("{start}{unit}"));
        let keys = [
            Key::ArrowRight,
            Key::ArrowUp,
            Key::ArrowLeft,
            Key::ArrowDown,
            Key::PageUp,
            Key::PageDown,
            Key::Home,
            Key::ArrowLeft,
            Key::End,
            Key::PageUp,
        ];
        for (key, value) in keys.into_iter().zip(steps) {
            t.press(key);
            assert_eq!(t.says(id), format!("{value}{unit}"), "{id} {key:?}");
        }
        t.ui.press_key(t.window, Key::ArrowLeft, Modifiers::SHIFT);
        assert!(!t.ui.core().key_consumed());
    }
    // Both ends of the hue are red.
    assert_eq!(color.get(), Rgba::rgb(128, 0, 0));
}

#[test]
fn a_drag_along_a_slider_sets_it() {
    let (mut t, color, _) = picker(RED, |p| inline(p).alpha(true));
    t.down("c.hue", 0.5, 0.5);
    assert_eq!(color.get(), Rgba::rgb(0, 255, 255));
    assert_eq!(t.focused(), "c.hue");
    t.up("c.hue", 0.5, 0.5);
    t.down("c.opacity", 0.5, 0.5);
    t.drag("c.opacity", -1.0, 9.0);
    assert_eq!(color.get(), Rgba::new(0, 255, 255, 0));
    t.drag("c.opacity", 0.5, 9.0);
    t.up("c.opacity", 0.5, 9.0);
    assert_eq!(color.get(), Rgba::new(0, 255, 255, 128));
}

// ---- alpha -------------------------------------------------------------------------

#[test]
fn alpha_is_offered_only_when_asked_for() {
    let half = Rgba { a: 128, ..BLUE };
    let (mut t, color, _) = picker(half, inline);
    assert!(!t.has("c.opacity"));
    assert_eq!(t.text("c.hex"), "#336699");
    assert_eq!(t.fill("c.preview"), Some(half), "the app's colour as it is");
    // What the user then chooses is opaque.
    t.adjust("c.brightness", 100.0);
    assert_eq!(color.get(), Rgba::rgb(85, 170, 255));

    let (mut t, color, _) = picker(half, |p| inline(p).alpha(true));
    assert_eq!(t.text("c.hex"), "#33669980");
    t.adjust("c.brightness", 100.0);
    assert_eq!(color.get(), Rgba::new(85, 170, 255, 128));
}

#[test]
fn turning_alpha_off_while_open_makes_the_next_change_opaque() {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let half = Rgba { a: 128, ..BLUE };
    let mut t = T::new(move || {
        let (color, alpha) = (signal(half), signal(true));
        s.set(Some((color, alpha)));
        ColorPicker::new(color).alpha(alpha).test_id("c").into()
    });
    let (color, alpha) = slot.get().unwrap();
    t.click("c");
    // In the middle of a drag on the slider that goes.
    t.down("c.opacity", 0.25, 0.5);
    let dragged = color.get();
    alpha.set(false);
    t.settle();
    assert!(t.is_open());
    assert!(!t.has("c.opacity"));
    assert_eq!(color.get(), dragged, "nothing yet");
    let id = t.id("c.saturation");
    t.ui.focus(id);
    t.press(Key::ArrowRight);
    assert_eq!(color.get().a, 255);
    t.press(Key::Escape);
    assert_eq!(color.get(), half, "Escape still restores what there was");
}

// ---- when the app hears of it --------------------------------------------------------

#[test]
fn live_tells_each_step_of_a_drag_and_on_commit_the_last() {
    let (mut t, color, told) = picker(BLUE, inline);
    t.down("c.square", 0.2, 0.5);
    t.drag("c.square", 0.5, 0.5);
    t.up("c.square", 0.5, 0.5);
    assert_eq!(told.borrow().len(), 2, "Live is the default");
    assert_eq!(told.borrow().last(), Some(&color.get()));

    let (mut t, color, told) = picker(BLUE, |p| inline(p).update(ColorUpdate::OnCommit));
    t.down("c.square", 0.2, 0.5);
    t.drag("c.square", 0.5, 0.5);
    assert_eq!(color.get(), BLUE);
    assert_eq!(t.says("c.saturation"), "50%", "the panel shows it at once");
    t.up("c.square", 0.5, 0.5);
    assert_eq!(told.borrow().len(), 1);
    assert_eq!(hsv(color.get()).0, 50);
}

/// The pointer taken away in the middle (the window lost the keyboard): the
/// colour it got to is the one chosen, under both policies.
#[test]
fn a_drag_cut_short_keeps_the_colour_it_got_to() {
    for update in [ColorUpdate::Live, ColorUpdate::OnCommit] {
        let (mut t, color, _) = picker(BLUE, move |p| inline(p).update(update));
        t.down("c.square", 0.5, 0.5);
        t.drag("c.square", 1.0, 0.0);
        t.ui.pointer_cancel();
        t.settle();
        assert_eq!(hsv(color.get()), (100, 100, 210), "{update:?}");
        let now = color.get();
        t.drag("c.square", 0.0, 0.0);
        assert_eq!(color.get(), now);
    }
}

#[test]
fn on_commit_waits_for_the_keys_to_be_done() {
    let (mut t, color, told) = picker(BLUE, |p| {
        inline(p).update(ColorUpdate::OnCommit).autofocus()
    });
    t.press(Key::ArrowRight);
    t.press(Key::ArrowUp);
    t.press(Key::ArrowRight);
    assert_eq!(color.get(), BLUE, "still on the square");
    t.press(Key::Tab);
    assert_eq!(hsv(color.get()), (69, 61, 210));
    assert_eq!(told.borrow().len(), 1);

    let (mut t, color, told) = picker(BLUE, |p| p.update(ColorUpdate::OnCommit));
    t.click("c");
    t.press(Key::ArrowRight);
    assert_eq!(color.get(), BLUE);
    t.press(Key::Enter);
    assert_eq!(hsv(color.get()).0, 68);
    assert_eq!(told.borrow().len(), 1);
}

// ---- the hex field -------------------------------------------------------------------

#[test]
fn a_hex_code_is_applied_on_return_and_on_leaving() {
    for (text, becomes) in [
        ("f00", RED),
        ("#008000", GREEN),
        ("00800080", BLUE),
        ("nonsense", BLUE),
        ("", BLUE),
    ] {
        for leave in [false, true] {
            let (mut t, color, _) = picker(BLUE, inline);
            t.type_hex(text);
            assert_eq!(color.get(), BLUE, "not while typing");
            assert_eq!(t.text("c.hex"), text);
            t.press(if leave { Key::Tab } else { Key::Enter });
            assert_eq!(color.get(), becomes, "{text:?}");
            assert_eq!(t.text("c.hex"), model::hex(becomes, false), "{text:?}");
        }
    }
    let (mut t, color, _) = picker(BLUE, |p| inline(p).alpha(true));
    t.type_hex("00800080");
    t.press(Key::Enter);
    assert_eq!(color.get(), Rgba { a: 128, ..GREEN });
}

/// In a flyout Return first applies what was typed, and only the next
/// press closes it; a click outside applies it too, and Escape does not.
#[test]
fn a_hex_code_typed_in_the_flyout() {
    let (mut t, color, _) = picker(BLUE, |p| p);
    t.click("c");
    t.type_hex("#f00");
    t.press(Key::Enter);
    assert!(t.is_open());
    assert_eq!(color.get(), RED);
    t.type_hex("no colour");
    t.press(Key::Enter);
    assert!(t.is_open(), "the old text is back to look at");
    assert_eq!(t.text("c.hex"), "#FF0000");
    t.press(Key::Enter);
    assert!(!t.is_open());

    t.click("c");
    t.type_hex("#008000");
    t.click_outside();
    assert!(!t.is_open());
    assert_eq!(color.get(), GREEN);

    t.click("c");
    t.type_hex("#fff");
    t.press(Key::Escape);
    assert_eq!(color.get(), GREEN);
}

/// An assistive client sets the field's text without the focus: a code is
/// applied at once, as nothing will leave the field.
#[test]
fn a_hex_code_set_without_the_focus_is_applied() {
    let (mut t, color, told) = picker(BLUE, inline);
    let id = t.id("c.hex");
    t.ui.type_text(id, "#ff");
    t.settle();
    assert_eq!((color.get(), t.text("c.hex").as_str()), (BLUE, "#ff"));
    t.ui.type_text(id, "#ff0000");
    t.settle();
    assert_eq!(color.get(), RED);
    assert_eq!(*told.borrow(), [RED]);
    // One that is typed waits.
    t.type_hex("#0f0");
    assert_eq!(color.get(), RED);
}

/// Pasting is the platform's own, in a native text field: it arrives as an
/// edit of the text, whatever was selected.
#[test]
fn a_pasted_hex_code_is_applied_as_a_typed_one() {
    let (mut t, color, _) = picker(BLUE, inline);
    let id = t.id("c.hex");
    assert_eq!(t.ui.widget(id).kind, WidgetKind::TextInput);
    t.type_hex("  #11AAFF\n");
    t.press(Key::Enter);
    assert_eq!(color.get(), Rgba::rgb(0x11, 0xAA, 0xFF));
}

/// The code shown for a translucent colour without an alpha slider names an
/// opaque one: typed, it makes the colour opaque, as a swatch does.
#[test]
fn a_hex_code_without_an_alpha_makes_the_colour_opaque() {
    let half = Rgba { a: 128, ..BLUE };
    for alpha in [false, true] {
        let (mut t, color, told) = picker(half, move |p| inline(p).alpha(alpha));
        t.type_hex("336699");
        t.press(Key::Enter);
        assert_eq!(color.get(), BLUE, "alpha {alpha}");
        assert_eq!(*told.borrow(), [BLUE], "alpha {alpha}");
        // The colour already: nothing to tell.
        t.type_hex("#336699");
        t.press(Key::Enter);
        assert_eq!(told.borrow().len(), 1, "alpha {alpha}");
        // Only looking at the field changes nothing.
        color.set(half);
        t.settle();
        let id = t.id("c.hex");
        t.ui.focus(id);
        t.press(Key::Tab);
        assert_eq!(color.get(), half, "alpha {alpha}");
    }
}

/// What the user was in the middle of ends with the flyout, however it goes:
/// in the next one a code set without the focus is applied, a drag is not
/// going on, and the first press of Return closes it.
#[test]
fn a_flyout_starts_afresh_however_the_last_one_went() {
    type Way = (&'static str, fn(&mut T, Signal<bool>));
    let ways: [Way; 5] = [
        ("Escape", |t, _| t.press(Key::Escape)),
        ("a click outside", |t, _| t.click_outside()),
        ("Return, twice", |t, _| {
            t.press(Key::Enter);
            t.press(Key::Enter);
        }),
        ("disabled", |t, on| {
            on.set(false);
            t.settle();
            on.set(true);
            t.settle();
        }),
        ("a drag outside the window", |t, on| {
            t.down("c.hue", 0.5, 0.5);
            on.set(false);
            t.settle();
            on.set(true);
            t.settle();
        }),
    ];
    for escape in [FlyoutEscape::Revert, FlyoutEscape::Keep] {
        for (way, close) in ways {
            let slot = Rc::new(Cell::new(None));
            let s = slot.clone();
            let mut t = T::new(move || {
                let (color, on) = (signal(BLUE), signal(true));
                s.set(Some((color, on)));
                let picker = ColorPicker::new(color).enabled(on).escape(escape);
                picker.palette(vec![RED]).test_id("c").into()
            });
            let (color, on) = slot.get().unwrap();
            t.click("c");
            t.type_hex("f00");
            assert_eq!(t.focused(), "c.hex");
            close(&mut t, on);
            assert!(!t.is_open(), "{way}");

            t.click("c");
            let shown = color.get();
            assert_eq!(t.focused(), "c.saturation", "{way}");
            assert_eq!(t.text("c.hex"), model::hex(shown, false), "{way}");
            // The pointer over the hue slider, not held.
            t.drag("c.hue", 0.9, 0.5);
            assert_eq!(color.get(), shown, "{way}");
            let id = t.id("c.hex");
            t.ui.type_text(id, "008000");
            t.settle();
            assert_eq!(color.get(), GREEN, "{way}");
            t.press(Key::Enter);
            assert!(!t.is_open(), "{way}");
            assert_eq!(color.get(), GREEN, "{way}");
        }
    }
}

#[test]
fn the_hex_field_can_be_left_out() {
    let (t, ..) = picker(BLUE, inline);
    assert!(t.has("c.hex"));
    let (t, ..) = picker(BLUE, |p| inline(p).hex_field(false));
    assert!(!t.has("c.hex"));
    assert!(t.has("c.preview"));
}

// ---- swatches ------------------------------------------------------------------------

#[test]
fn swatches_are_there_when_asked_for() {
    for style in [ColorPickerStyle::Well, ColorPickerStyle::Inline] {
        let (mut t, ..) = picker(BLUE, move |p| p.style(style));
        t.click("c");
        assert!(!t.has("c.swatch.0"), "{style:?} has none of its own");
        let (mut t, color, _) = picker(BLUE, move |p| p.style(style).palette(vec![RED, GREEN]));
        t.click("c");
        assert!(t.has("c.swatch.1") && !t.has("c.swatch.2"));
        t.click("c.swatch.1");
        assert_eq!(color.get(), GREEN);
        assert!(t.selected("c.swatch.1") && !t.selected("c.swatch.0"));
    }
    let (t, ..) = picker(BLUE, |p| p.style(ColorPickerStyle::Swatches));
    assert!(t.has("c.swatch.15") && !t.has("c.swatch.16"));
    assert_eq!(t.name("c.swatch.0"), "red, #FF0000");
    assert_eq!(t.name("c.swatch.12"), "black, #000000");
    let (t, ..) = picker(BLUE, |p| {
        p.style(ColorPickerStyle::Swatches)
            .palette_named([(RED, "Urgent"), (GREEN, "Done")])
    });
    assert_eq!(
        (t.name("c.swatch.0"), t.name("c.swatch.1")),
        ("Urgent".into(), "Done".into())
    );
    assert!(!t.has("c.swatch.2"));
}

#[test]
fn every_key_of_the_swatches() {
    for platform in [Platform::MacOS, Platform::Linux] {
        let system = System {
            platform,
            ..System::default()
        };
        let (mut t, color, told) = picker_on(system, headless_capabilities(), RED, |p| {
            p.style(ColorPickerStyle::Swatches).autofocus()
        });
        let first = t.ui.absolute_frame(t.id("c.swatch.0"));
        let across = (0..16)
            .filter(|i| t.ui.absolute_frame(t.id(&format!("c.swatch.{i}"))).y == first.y)
            .count();
        assert_eq!(across, if platform == Platform::MacOS { 12 } else { 7 });
        assert_eq!(t.focused(), "c.swatch.0", "the chosen one");
        for (key, to) in [
            (Key::ArrowLeft, 0),
            (Key::ArrowRight, 1),
            (Key::ArrowDown, 1 + across),
            (Key::ArrowUp, 1),
            (Key::ArrowUp, 1),
            (Key::End, 15),
            (Key::ArrowRight, 15),
            (Key::ArrowDown, 15),
            (Key::ArrowLeft, 14),
            (Key::Home, 0),
            (Key::ArrowRight, 1),
        ] {
            t.press(key);
            assert_eq!(t.focused(), format!("c.swatch.{to}"), "{key:?}");
        }
        assert_eq!(color.get(), RED, "moving chooses nothing");
        t.press(Key::Space);
        assert_eq!(color.get(), Rgba::rgb(255, 128, 0));
        t.press(Key::ArrowRight);
        t.press(Key::Enter);
        assert_eq!(color.get(), Rgba::rgb(255, 255, 0));
        assert_eq!(told.borrow().len(), 2);
        // One Tab stop.
        t.press(Key::Tab);
        assert_eq!(t.focused(), "after");
        t.press_with(Key::Tab, Modifiers::SHIFT);
        assert_eq!(t.focused(), "c.swatch.2");
    }
}

/// A swatch held as its flyout goes is not held in the next one, which
/// scrolls to where the focus goes again.
#[test]
fn a_press_ends_with_its_flyout() {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let mut t = T::new(move || {
        let (color, on) = (signal(BLUE), signal(true));
        s.set(Some(on));
        let picker = ColorPicker::new(color).palette(vec![RED]);
        picker.enabled(on).test_id("c").into()
    });
    let on = slot.get().unwrap();
    t.click("c");
    t.down("c.swatch.0", 0.5, 0.5);
    for enabled in [false, true] {
        on.set(enabled);
        t.settle();
    }
    assert!(!t.is_open());
    t.ui.resize(t.window, 400.0, 200.0);
    t.settle();
    t.click("c");
    let scroll = flyout_scroll(&t);
    t.ui.scroll_to(scroll, 0.0, 0.0);
    let last = t.id("c.swatch.0");
    t.ui.focus(last);
    t.settle();
    assert!(t.ui.scroll_offset(scroll).1 > 0.0);
}

/// Return on the swatch that is chosen already goes on to the flyout, which
/// closes, whether or not the platform's Return presses a focused control.
/// On another it chooses.
#[test]
fn return_on_the_chosen_swatch_closes_the_flyout() {
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        for roles in [true, false] {
            let system = System {
                platform,
                ..System::default()
            };
            let mut caps = headless_capabilities();
            caps.surface_button_roles = roles;
            let (mut t, color, _) = picker_on(system, caps, BLUE, |p| p.palette(vec![RED, BLUE]));
            t.click("c");
            let id = t.id("c.swatch.1");
            t.ui.focus(id);
            t.press(Key::ArrowLeft);
            assert_eq!(t.focused(), "c.swatch.0");
            t.press(Key::Enter);
            assert_eq!(color.get(), RED, "{platform:?}");
            assert!(t.is_open(), "{platform:?}");
            // Return in the hex field only applies what is typed there.
            t.type_hex("0000ff");
            t.press(Key::Enter);
            assert!(t.is_open(), "{platform:?}");
            t.type_hex("f00");
            t.press(Key::Enter);
            let id = t.id("c.swatch.0");
            t.ui.focus(id);
            t.press(Key::Enter);
            assert!(!t.is_open(), "{platform:?}, key roles {roles}");
            assert_eq!(color.get(), RED, "{platform:?}");
        }
    }
}

#[test]
fn a_swatch_replaced_under_the_pointer_is_not_chosen() {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let mut t = T::new(move || {
        let (color, palette) = (signal(BLUE), signal(vec![RED]));
        s.set(Some((color, palette)));
        ColorPicker::new(color)
            .style(ColorPickerStyle::Swatches)
            .palette(palette)
            .test_id("c")
            .into()
    });
    let (color, palette) = slot.get().unwrap();
    t.down("c.swatch.0", 0.5, 0.5);
    palette.set(vec![GREEN]);
    t.settle();
    t.up("c.swatch.0", 0.5, 0.5);
    assert_eq!(color.get(), BLUE);
    t.click("c.swatch.0");
    assert_eq!(color.get(), GREEN);
}

/// A part taken away under the pointer ends its press, which no event says:
/// the keyboard chooses again, and the flyout scrolls to the focus.
#[test]
fn a_press_ends_when_its_part_is_taken_away() {
    for part in ["c.swatch.0", "c.opacity"] {
        let slot = Rc::new(Cell::new(None));
        let s = slot.clone();
        let mut t = T::new(move || {
            let (color, palette) = (signal(BLUE), signal(vec![RED]));
            let alpha = signal(true);
            s.set(Some((color, palette, alpha)));
            ColorPicker::new(color)
                .palette(palette)
                .alpha(alpha)
                .update(ColorUpdate::OnCommit)
                .test_id("c")
                .into()
        });
        let (color, palette, alpha) = slot.get().unwrap();
        t.ui.resize(t.window, 500.0, 700.0);
        t.settle();
        t.click("c");
        t.down(part, 0.5, 0.5);
        match part {
            "c.opacity" => alpha.set(false),
            _ => palette.set(Vec::new()),
        }
        t.settle();
        assert!(!t.has(part));
        t.ui.pointer_up(t.window, 250.0, 300.0, PointerButton::Primary);
        t.settle();
        assert!(t.is_open(), "{part}");
        palette.set(vec![GREEN]);
        t.ui.resize(t.window, 500.0, 200.0);
        t.settle();
        let scroll = flyout_scroll(&t);
        t.ui.scroll_to(scroll, 0.0, 0.0);
        t.ui.focus(t.id("c.hex"));
        t.settle();
        let (view, hex) = (
            t.ui.absolute_frame(scroll),
            t.ui.absolute_frame(t.id("c.hex")),
        );
        assert!(
            hex.y >= view.y && hex.y + hex.height <= view.y + view.height,
            "{part}: {hex:?} in {view:?}"
        );
        t.ui.focus(t.id("c.swatch.0"));
        t.settle();
        t.press(Key::Space);
        assert_eq!(color.get(), GREEN, "{part}");
    }
}

// ---- assistive technology --------------------------------------------------------------

#[test]
fn an_assistive_client_reads_and_sets_every_part() {
    for update in [ColorUpdate::Live, ColorUpdate::OnCommit] {
        let (mut t, color, _) = picker(BLUE, move |p| inline(p).alpha(true).update(update));
        for (id, value, says, becomes) in [
            ("c.saturation", 100.0, "100%", Rgba::rgb(0, 77, 153)),
            ("c.brightness", 50.0, "50%", Rgba::rgb(0, 64, 128)),
            ("c.hue", 0.0, "0°", Rgba::rgb(128, 0, 0)),
            ("c.opacity", 50.0, "50%", Rgba::new(128, 0, 0, 128)),
            ("c.brightness", 900.0, "100%", Rgba::new(255, 0, 0, 128)),
        ] {
            let role = t.ui.widget(t.id(id)).a11y_role;
            assert_eq!(role, Some(AccessibilityRole::Slider));
            t.adjust(id, value);
            assert_eq!(t.says(id), says);
            assert_eq!(color.get(), becomes, "{id}");
        }
    }
}

/// Without ranges the numbers are read, and the hex field sets the colour.
#[test]
fn without_ranges_the_sliders_are_read_only() {
    let mut caps = headless_capabilities();
    caps.accessibility_range = false;
    let (mut t, color, _) = picker_on(System::default(), caps, BLUE, inline);
    let w = t.ui.widget(t.id("c.saturation"));
    assert!(w.wave6.range.is_none());
    assert_eq!((w.value, w.a11y_help.as_deref()), (67.0, Some("67%")));
    t.type_hex("#f00");
    t.press(Key::Enter);
    assert_eq!(color.get(), RED);
}

#[test]
fn the_picker_is_named_and_says_its_colour() {
    let (t, ..) = picker(BLUE, |p| p.a11y_label("Accent"));
    let well = t.ui.widget(t.id("c"));
    assert_eq!(well.a11y_role, Some(AccessibilityRole::ColorWell));
    assert_eq!(t.name("c"), "Accent");
    assert_eq!(t.text("c"), "blue, #336699");
    // A field names it, whichever style it has.
    for style in [
        ColorPickerStyle::Well,
        ColorPickerStyle::Inline,
        ColorPickerStyle::Swatches,
    ] {
        let t = T::new(move || {
            let color = signal(BLUE);
            Field::new("Accent", move || {
                ColorPicker::new(color).style(style).test_id("c")
            })
            .into()
        });
        assert_eq!(t.name("c"), "Accent", "{style:?}");
    }
    let mut strings = ColorStrings {
        hue: "Farbton".into(),
        ..ColorStrings::default()
    };
    strings.names.hues[5] = ["dunkelblau", "blau", "hellblau"].map(String::from);
    let (t, ..) = picker(BLUE, move |p| inline(p).strings(strings.clone()));
    assert_eq!(t.name("c.hue"), "Farbton");
    assert_eq!(t.text("c"), "blau, #336699");
}

/// While the pointer drags there is no end to what could be said.
#[test]
fn the_colour_in_words_waits_for_the_end_of_a_drag() {
    let (mut t, ..) = picker(BLUE, inline);
    t.down("c.square", 0.5, 0.5);
    t.drag("c.square", 1.0, 0.0);
    assert_eq!(t.text("c"), "blue, #336699");
    t.up("c.square", 1.0, 0.0);
    assert_eq!(t.text("c"), "blue, #0080FF");
}

// ---- disabled ----------------------------------------------------------------------------

#[test]
fn a_disabled_picker_takes_nothing() {
    for style in [
        ColorPickerStyle::Well,
        ColorPickerStyle::Inline,
        ColorPickerStyle::Swatches,
    ] {
        let (mut t, color, _) = picker(BLUE, move |p| {
            p.style(style).palette(vec![RED]).enabled(false)
        });
        for part in ["c", "c.square", "c.hue", "c.swatch.0"] {
            if t.has(part) {
                t.click(part);
            }
        }
        assert!(!t.is_open());
        for part in ["c.saturation", "c.brightness", "c.hue"] {
            if t.has(part) {
                // Even from a backend that let it through.
                let id = t.id(part);
                let batch =
                    t.ui.core()
                        .handle_event(Event::AccessibilityAdjusted { id, value: 1.0 });
                t.ui.apply_mutations(batch);
                assert!(!t.ui.widget(id).enabled && !t.ui.widget(id).focusable);
            }
        }
        assert_eq!(color.get(), BLUE, "{style:?}");
    }
}

/// The ring of the chosen swatch fades with the colours.
#[test]
fn a_disabled_pickers_colours_are_faint() {
    let look = |enabled| {
        let (t, ..) = picker(RED, move |p| {
            p.style(ColorPickerStyle::Swatches)
                .palette(vec![RED, GREEN])
                .enabled(enabled)
        });
        let id = t.id("c.swatch.0");
        let fills: Vec<_> = (t.ui.widgets.values())
            .filter_map(|w| w.background)
            .filter(|c| c.r == 255 && c.g == 0)
            .map(|c| c.a)
            .collect();
        (t.ui.widget(id).border_color, fills)
    };
    let (on, off) = (look(true), look(false));
    let color = |token: SystemColor| Some(token.placeholder_rgba());
    assert_eq!(on, (color(SystemColor::Accent), vec![255]));
    assert_eq!(off, (color(SystemColor::TertiaryLabel), vec![102]));
}

// ---- without gradients ---------------------------------------------------------------------

#[test]
fn without_gradients_the_square_is_flat_swatches() {
    let gradients = |t: &T| {
        let shapes = t.ui.widgets.values();
        shapes.filter(|w| w.wave6.gradient.is_some()).count()
    };
    let shapes = |t: &T| {
        let shapes = t.ui.widgets.values();
        shapes.filter(|w| w.kind == WidgetKind::Shape).count()
    };
    let build = |p| inline(p).alpha(true);
    let (t, ..) = picker(BLUE, build);
    assert_eq!((gradients(&t), shapes(&t)), (4, 5));

    let mut caps = headless_capabilities();
    caps.shape_gradients = false;
    let (mut t, color, _) = picker_on(System::default(), caps, BLUE, build);
    assert_eq!((gradients(&t), shapes(&t)), (0, 12 * 8));
    let square = t.ui.absolute_frame(t.id("c.square"));
    let mut area = 0.0;
    for (id, w) in &t.ui.widgets {
        if w.kind == WidgetKind::Shape {
            let f = t.ui.absolute_frame(*id);
            assert!(f.x >= square.x && f.x + f.width <= square.x + square.width + 0.1);
            area += f.width * f.height;
        }
    }
    assert!((area / (square.width * square.height) - 1.0).abs() < 0.01);
    // It works as the other does.
    t.down("c.square", 0.99, 0.01);
    t.up("c.square", 0.99, 0.01);
    assert_eq!(color.get(), Rgba::rgb(0, 128, 255));
}

// ---- cost ------------------------------------------------------------------------------------

/// The batch of one step of a drag on `part`, to `at` of the way.
fn drag_step(t: &mut T, part: &str, at: (f32, f32)) -> Vec<Mutation> {
    let id = t.id(part);
    let f = t.ui.absolute_frame(id);
    let event = PointerEvent::new(id, PointerPhase::Move, f.width * at.0, f.height * at.1)
        .button(Some(PointerButton::Primary));
    let batch = t.ui.core().handle_event(Event::Pointer(event));
    t.ui.apply_mutations(batch.clone());
    batch
}

#[test]
fn a_step_of_a_drag_is_six_props_and_one_knob() {
    for (style, alpha) in [
        (ColorPickerStyle::Well, false),
        (ColorPickerStyle::Well, true),
        (ColorPickerStyle::Inline, true),
    ] {
        for (part, at) in [
            ("c.square", (0.7, 0.3)),
            ("c.hue", (0.7, 0.5)),
            ("c.opacity", (0.7, 0.5)),
        ] {
            let (mut t, color, _) = picker(BLUE, move |p| {
                p.style(style).alpha(alpha).palette(vec![RED, GREEN])
            });
            if style == ColorPickerStyle::Well {
                t.click("c");
            }
            if !t.has(part) {
                continue;
            }
            t.down(part, 0.3, 0.6);
            let before = color.get();
            let batch = drag_step(&mut t, part, at);
            assert_ne!(color.get(), before);
            let mut counts = BTreeMap::<&str, usize>::new();
            for m in &batch {
                let kind = match m {
                    Mutation::SetProp { .. } => "prop",
                    Mutation::SetFrame { .. } => "frame",
                    other => panic!("{part}: {other:?}"),
                };
                *counts.entry(kind).or_default() += 1;
            }
            let props = counts.get("prop").copied().unwrap_or(0);
            assert!((3..=6).contains(&props), "{part} {alpha}: {batch:#?}");
            assert_eq!(counts.get("frame"), Some(&1), "{part}: the knob");
        }
    }
}

/// Without gradients the square is flat samples, which a step of the hue
/// repaints: all but those of the grey column and the black row, which have
/// no hue. The budget of `docs/WIDGETS.md`; no layout but the knob's.
#[test]
fn a_step_of_the_hue_without_gradients_repaints_the_samples() {
    let mut caps = headless_capabilities();
    caps.shape_gradients = false;
    for (part, most) in [("c.hue", 96), ("c.square", 6), ("c.opacity", 6)] {
        let (mut t, ..) = picker_on(System::default(), caps, BLUE, |p| {
            inline(p).alpha(true).palette(vec![RED, GREEN])
        });
        t.down(part, 0.3, 0.6);
        let batch = drag_step(&mut t, part, (0.7, 0.3));
        let props = batch.iter();
        let props = props.filter(|m| matches!(m, Mutation::SetProp { .. }));
        let frames = batch.iter();
        let frames = frames.filter(|m| matches!(m, Mutation::SetFrame { .. }));
        let (props, frames) = (props.count(), frames.count());
        assert_eq!((props + frames, frames), (batch.len(), 1), "{part}");
        assert!(props <= most, "{part}: {props}");
        assert_eq!(props > 6, part == "c.hue", "{part}: {props}");
    }
}

// ---- layout -----------------------------------------------------------------------------------

fn frames(t: &T) -> Vec<(String, crate::protocol::Rect)> {
    let mut out: Vec<_> =
        t.ui.widgets
            .iter()
            .filter_map(|(id, w)| Some((w.a11y_identifier.clone()?, t.ui.absolute_frame(*id))))
            .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn the_panel_is_240_points_and_follows_the_text() {
    for (platform, body, width) in [
        (Platform::MacOS, 13.0, 240.0),
        (Platform::MacOS, 26.0, 480.0),
        (Platform::Windows, 14.0, 256.0),
        (Platform::Linux, 14.67, 272.0),
    ] {
        let (mut t, ..) = picker_on(
            System { platform, body },
            headless_capabilities(),
            BLUE,
            |p| inline(p).alpha(true).palette(vec![RED; 20]),
        );
        let window = t.window;
        t.ui.resize(window, 700.0, 900.0);
        t.settle();
        assert_eq!(t.ui.absolute_frame(t.id("c")).width, width, "{platform:?}");
        let panel = t.ui.absolute_frame(t.id("c"));
        for (id, f) in frames(&t) {
            if id.starts_with("c.") {
                let inside = f.x >= panel.x - 0.1
                    && f.x + f.width <= panel.x + panel.width + 0.1
                    && f.y + f.height <= panel.y + panel.height + 0.1;
                assert!(inside, "{platform:?} {id}: {f:?} in {panel:?}");
            }
        }
    }
}

/// What is seen lies at even distances, whatever room the pointer has
/// around it, and a part that is not there leaves no gap.
#[test]
fn the_parts_are_evenly_spaced() {
    for (platform, body) in [
        (Platform::MacOS, 13.0),
        (Platform::Windows, 14.0),
        (Platform::Linux, 14.67),
    ] {
        for (alpha, swatches) in [(false, 0), (true, 0), (false, 4), (true, 4)] {
            let (t, ..) = picker_on(
                System { platform, body },
                headless_capabilities(),
                BLUE,
                move |p| inline(p).alpha(alpha).palette(vec![RED; swatches]),
            );
            let bar = |id: &str| {
                let f = t.ui.absolute_frame(t.id(id));
                let bars = t.ui.native_children(NativeParent::SurfaceContent(t.id(id)));
                let bar = t.ui.absolute_frame(bars[0]);
                assert!(bar.height <= f.height);
                (bar.y, bar.y + bar.height)
            };
            let whole = |id: &str| {
                let f = t.ui.absolute_frame(t.id(id));
                (f.y, f.y + f.height)
            };
            let mut seen = vec![whole("c.square"), bar("c.hue")];
            if alpha {
                seen.push(bar("c.opacity"));
            }
            seen.push(whole("c.preview"));
            if swatches > 0 {
                seen.push(bar("c.swatch.0"));
            }
            let gaps: Vec<f32> = seen.windows(2).map(|w| w[1].0 - w[0].1).collect();
            let even = gaps.iter().all(|g| (g - gaps[0]).abs() < 1.01);
            assert!(even && gaps[0] > 0.0, "{platform:?} {alpha} {gaps:?}");
            let ring = Theme::for_platform(platform);
            let ring = ring.metrics.get(crate::theme::MetricToken::FocusRingWidth);
            let (panel, hex) = (t.ui.absolute_frame(t.id("c")), t.id("c.hex"));
            let hex = t.ui.absolute_frame(hex);
            let right = panel.x + panel.width - hex.x - hex.width;
            assert!(
                (ring - 0.1..ring + 1.1).contains(&right),
                "{platform:?}: {right}"
            );
            let left = |id: &str| t.ui.absolute_frame(t.id(id)).x;
            assert_eq!(left("c.square"), left("c.hue"));
            if swatches > 0 {
                assert_eq!(left("c.square"), left("c.swatch.0") + ring);
            }
            let panel = whole("c").1;
            let last = match swatches {
                // Room for the field's ring.
                0 => whole("c.preview").1 + ring,
                _ => whole("c.swatches").1,
            };
            assert!(
                (panel - last).abs() < 0.1,
                "{platform:?}: ends at {last}, {panel}"
            );
        }
    }
}

/// A flyout that fits neither below its well nor above it opens beside it,
/// all of it in the window.
#[test]
fn the_flyout_stays_in_a_low_window() {
    for (height, beside) in [(340.0, true), (900.0, false)] {
        let (mut t, ..) = picker(BLUE, |p| p.alpha(true).palette(vec![RED; 4]));
        let window = t.window;
        t.ui.resize(window, 700.0, height);
        t.settle();
        t.click("c");
        let well = t.ui.absolute_frame(t.id("c"));
        let panel = t.ui.absolute_frame(t.id("c.panel"));
        assert_eq!(panel.x >= well.x + well.width, beside, "{panel:?} {well:?}");
        assert!(
            panel.y >= 0.0 && panel.y + panel.height <= height,
            "{panel:?}"
        );
    }
}

/// The scroll view of the open flyout.
fn flyout_scroll(t: &T) -> WidgetId {
    let mut scrolls = t.ui.widgets.iter();
    let scroll = scrolls.find(|(_, w)| w.kind == WidgetKind::Scroll);
    *scroll.expect("the flyout's scroll view").0
}

/// At twice the text size the panel is higher than a small window: it stays
/// inside, and each part the keyboard or an assistive client goes to is
/// scrolled into view. A drag scrolls nothing, wherever it goes.
#[test]
fn a_flyout_too_high_for_the_window_scrolls() {
    let system = System {
        body: 2.0 * DefaultMetrics.body_font().size,
        ..System::default()
    };
    for (width, height) in [(500.0, 320.0), (320.0, 320.0), (320.0, 280.0)] {
        let size = format!("{width} x {height}");
        let (mut t, color, _) = picker_on(system, headless_capabilities(), BLUE, |p| {
            p.alpha(true).palette(vec![RED, GREEN, BLUE])
        });
        t.ui.resize(t.window, width, height);
        t.settle();
        t.click("c");
        let scroll = flyout_scroll(&t);
        let view = t.ui.absolute_frame(scroll);
        assert!(
            view.x >= 0.0
                && view.y >= 0.0
                && view.x + view.width <= width
                && view.y + view.height <= height,
            "{size}: {view:?}"
        );
        assert!(view.height > 60.0, "{size}: {view:?}");
        let content = t.ui.absolute_frame(t.id("c.panel"));
        assert!(content.height > view.height, "{size}: nothing to scroll");
        assert!(content.width <= view.width, "{size}");

        let shows = |t: &T, id: &str| {
            let f = t.ui.absolute_frame(t.id(id));
            f.y >= view.y - 0.1 && f.y + f.height <= view.y + view.height + 0.1
        };
        assert!(!shows(&t, "c.hex"), "{size}");
        let parts = ["c.hue", "c.opacity", "c.hex", "c.swatch.2"];
        for part in parts {
            t.press(Key::Tab);
            assert_eq!(t.focused(), part, "{size}");
            assert!(shows(&t, part), "{size}: Tab to {part}");
        }
        for part in parts.iter().rev() {
            // An assistive client's: the focus comes from outside the core.
            let id = t.id(part);
            t.ui.focus(id);
            t.settle();
            assert!(shows(&t, part), "{size}: {part}");
        }

        // The knob of a square higher than the view is what the keys move.
        let id = t.id("c.saturation");
        t.ui.focus(id);
        t.settle();
        let knob = |t: &T| {
            let square = t.ui.absolute_frame(t.id("c.square"));
            let v = Hsva::of(color.get(), None).v as f32;
            let side = 20.0;
            square.y + side / 2.0 + (1.0 - v) * (square.height - side)
        };
        for _ in 0..11 {
            t.press_with(Key::ArrowDown, Modifiers::SHIFT);
            let at = knob(&t);
            assert!(
                at > view.y && at < view.y + view.height,
                "{size}: the knob is at {at} in {view:?}"
            );
        }

        // Drags, from the top and from the end, and past both.
        for part in ["c.square", "c.hue", "c.opacity"] {
            for scrolled in [0.0, 40.0, 1000.0] {
                t.ui.scroll_to(scroll, 0.0, scrolled);
                let before = t.ui.scroll_offset(scroll);
                let f = t.ui.absolute_frame(t.id(part));
                let (from, to) = (f.y.max(view.y), (f.y + f.height).min(view.y + view.height));
                if to - from < 2.0 {
                    continue;
                }
                let y = ((from + to) / 2.0 - f.y) / f.height;
                t.down(part, 0.3, y);
                let pressed = color.get();
                assert_eq!(t.ui.scroll_offset(scroll), before, "{size}: press {part}");
                for (x, y) in [(0.8, y), (0.6, 3.0), (0.4, -3.0), (0.7, y)] {
                    t.drag(part, x, y);
                    assert_eq!(t.ui.scroll_offset(scroll), before, "{size}: {part}");
                    assert_ne!(color.get(), pressed, "{size}: the drag of {part}");
                }
                t.up(part, 0.7, y);
                assert_eq!(t.ui.scroll_offset(scroll), before, "{size}: {part}");
            }
        }
    }
}

/// The room follows the window while the flyout is open.
#[test]
fn an_open_flyout_follows_the_windows_height() {
    let (mut t, ..) = picker(BLUE, |p| p.alpha(true).palette(vec![RED]));
    t.click("c");
    let whole = t.ui.absolute_frame(flyout_scroll(&t));
    assert_eq!(whole.height, t.ui.absolute_frame(t.id("c.panel")).height);
    t.ui.resize(t.window, 500.0, 200.0);
    t.settle();
    assert!(t.is_open());
    let low = t.ui.absolute_frame(flyout_scroll(&t));
    assert!(low.y + low.height <= 200.0, "{low:?}");
    t.ui.resize(t.window, 500.0, 600.0);
    t.settle();
    assert_eq!(t.ui.absolute_frame(flyout_scroll(&t)), whole);
}

/// A window made smaller until there is no room where the flyout opened:
/// it goes to the other side of its well, or over it, and stays inside.
#[test]
fn an_open_flyout_stays_in_a_window_that_shrinks() {
    // (where the well is, the window it opens in, the window made smaller)
    for (at, opened, shrunk) in [
        ((20.0, 270.0), (500.0, 640.0), (500.0, 320.0)),
        ((20.0, 200.0), (640.0, 420.0), (300.0, 420.0)),
        ((400.0, 200.0), (640.0, 420.0), (460.0, 420.0)),
        ((20.0, 270.0), (500.0, 640.0), (280.0, 320.0)),
        // The well itself is below the window's edge then.
        ((20.0, 500.0), (500.0, 900.0), (500.0, 240.0)),
    ] {
        let mut t = T::new(move || {
            let place = crate::Row::new().child(Column::new().width(at.0));
            Column::new()
                .align(crate::style::Align::Start)
                .child(Column::new().height(at.1))
                .child(place.child(ColorPicker::new(signal(BLUE)).test_id("c")))
                .into()
        });
        t.ui.resize(t.window, opened.0, opened.1);
        t.settle();
        t.click("c");
        let whole = t.ui.absolute_frame(flyout_scroll(&t));
        t.ui.resize(t.window, shrunk.0, shrunk.1);
        t.settle();
        assert!(t.is_open());
        let f = t.ui.absolute_frame(flyout_scroll(&t));
        assert!(
            f.x >= 8.0
                && f.y >= 8.0
                && f.x + f.width <= shrunk.0 - 8.0
                && f.y + f.height <= shrunk.1 - 8.0,
            "{at:?} {shrunk:?}: {f:?}"
        );
        assert!(f.height > 100.0 && f.width > 200.0, "{at:?}: {f:?}");
        t.ui.resize(t.window, opened.0, opened.1);
        t.settle();
        assert_eq!(t.ui.absolute_frame(flyout_scroll(&t)), whole, "{at:?}");
    }
}

/// In a narrow place the panel and the swatches are as wide as there is
/// room for, with everything in them.
#[test]
fn it_fits_a_narrow_place() {
    for style in [ColorPickerStyle::Inline, ColorPickerStyle::Swatches] {
        let t = T::new(move || {
            Column::new()
                .width(150.0)
                .child(
                    ColorPicker::new(signal(BLUE))
                        .style(style)
                        .alpha(true)
                        .palette(vec![RED; 9])
                        .test_id("c"),
                )
                .into()
        });
        for (id, f) in frames(&t) {
            assert!(
                f.x >= 0.0 && f.x + f.width <= 150.1 && f.width > 0.0,
                "{style:?} {id}: {f:?}"
            );
        }
    }
}

/// The layout is the same however the window came to be as wide as it is.
#[test]
fn the_layout_does_not_depend_on_how_the_width_was_reached() {
    fn view() -> View {
        let color = signal(BLUE);
        let field = move |name: &'static str, id: &'static str, style| {
            Field::new(name, move || {
                ColorPicker::new(color)
                    .style(style)
                    .palette(vec![RED; 9])
                    .test_id(id)
            })
        };
        Form::new()
            .style(FormStyle::Columns)
            .section(
                Section::untitled()
                    .field(field("Well", "well", ColorPickerStyle::Well))
                    .field(field("Swatches", "swatches", ColorPickerStyle::Swatches))
                    .field(field("Panel", "panel", ColorPickerStyle::Inline)),
            )
            .into()
    }
    let resize = |t: &mut T, width: f32| {
        let window = t.window;
        t.ui.resize(window, width, 700.0);
        t.settle();
    };
    let mut swept = T::new(view);
    let widths: Vec<f32> = (0..=20).map(|i| 140.0 + 23.0 * i as f32).collect();
    let mut at = BTreeMap::new();
    for down in [false, true] {
        let order: Vec<f32> = match down {
            false => widths.clone(),
            true => widths.iter().rev().copied().collect(),
        };
        for width in order {
            resize(&mut swept, width);
            let now = frames(&swept);
            let fresh = at.entry(width as u32).or_insert_with(|| {
                let mut t = T::new(view);
                resize(&mut t, width);
                frames(&t)
            });
            assert_eq!(&now, fresh, "{width}, going down: {down}");
            for (id, f) in &now {
                // A form's column is no narrower than its widest control.
                assert!(
                    f.x >= 0.0 && f.x + f.width <= width.max(240.0) + 0.1,
                    "{width} {id}: {f:?}"
                );
            }
        }
    }
}

// ---- themes --------------------------------------------------------------------------------------

/// Under every kit, light and dark, with more contrast and without: the
/// rings and a knob's outline read against what they lie on.
#[test]
fn the_rings_read_against_the_window_in_every_theme() {
    use crate::protocol::Appearance;
    use crate::theme::kit::color_space::{composite, contrast_ratio};
    for theme in themes() {
        for appearance in [Appearance::Light, Appearance::Dark] {
            for high in [false, true] {
                let of = |c: crate::theme::Color| match theme.resolve_with(c, appearance, high) {
                    ColorValue::Rgba(c) => c,
                    ColorValue::System(c) => live(c, appearance),
                };
                let white = Rgba::rgb(255, 255, 255);
                let window = composite(of(ColorToken::WindowBackground.into()), white);
                let swatch = theme.components.swatch;
                for (what, state) in [("selected", swatch.selected), ("focused", swatch.focused)] {
                    let ring = composite(of(state.border.unwrap()), window);
                    let ratio = contrast_ratio(ring, window);
                    assert!(
                        ratio >= 3.0,
                        "{} {appearance:?} high {high}: {what} {ring:?} on {window:?} {ratio:.2}",
                        theme.name
                    );
                }
                // A knob, over a colour of any kind.
                let thumb = theme.components.slider_thumb.rest.background.unwrap();
                let (fill, line) = (composite(of(thumb), window), of(ColorToken::Label.into()));
                for i in 0..=16u32 {
                    let grey = (i * 255 / 16) as u8;
                    let under = Rgba::rgb(grey, grey, grey);
                    let ink = composite(line, under);
                    let best = contrast_ratio(fill, under).max(contrast_ratio(ink, under));
                    assert!(
                        best >= 3.0,
                        "{} {appearance:?} high {high}: a knob on {under:?} {best:.2}",
                        theme.name
                    );
                }
            }
        }
    }
}

/// The surface around the square, if the picker mounts one: its frame is a
/// ring's width outside the square's.
fn ring_of(t: &T, ring: f32) -> Option<WidgetId> {
    let square = t.ui.absolute_frame(t.id("c.square"));
    let mut all = t.ui.widgets.keys().copied();
    all.find(|id| {
        let f = t.ui.absolute_frame(*id);
        let out = [
            square.x - f.x,
            square.y - f.y,
            f.x + f.width - square.x - square.width,
            f.y + f.height - square.y - square.height,
        ];
        out.iter().all(|out| (out - ring).abs() < 0.01)
    })
}

/// While the square has the focus a ring lies around it, on the panel and
/// clear of the other parts. AppKit draws its own, so there is none there.
#[test]
fn the_focused_square_has_one_ring_around_it() {
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        for popup in [false, true] {
            let system = System {
                platform,
                body: 14.0,
            };
            let (mut t, ..) = picker_on(
                system,
                headless_capabilities(),
                BLUE,
                move |p| match popup {
                    true => p,
                    false => inline(p),
                },
            );
            if popup {
                t.click("c");
            }
            let what = format!("{platform:?}, popup {popup}");
            let theme = Theme::for_platform(platform);
            let width = theme.metrics.get(crate::theme::MetricToken::FocusRingWidth);
            let Some(ring) = ring_of(&t, width) else {
                assert_eq!(platform, Platform::MacOS, "{what}: no ring");
                continue;
            };
            assert_ne!(platform, Platform::MacOS, "{what}: a second ring");
            let shown = |t: &T| t.ui.widget(ring).border_width;
            if !popup {
                assert_eq!(shown(&t), 0.0, "{what}: at rest");
                t.press(Key::Tab);
            }
            assert_eq!(t.focused(), "c.saturation");
            assert_eq!(shown(&t), width, "{what}");
            t.press(Key::ArrowUp);
            assert_eq!(t.focused(), "c.brightness");
            assert_eq!(shown(&t), width, "{what}: the other axis");
            let frame = t.ui.absolute_frame(ring);
            let panel =
                t.ui.absolute_frame(t.id(if popup { "c.panel" } else { "c" }));
            let right = panel.x + panel.width - frame.x - frame.width;
            assert!(
                frame.x >= panel.x && frame.y >= panel.y && right >= 0.0,
                "{what}: {frame:?} in {panel:?}"
            );
            let hue = t.ui.absolute_frame(t.id("c.hue"));
            assert!(frame.y + frame.height <= hue.y, "{what}: over the slider");
            t.press(Key::Tab);
            assert_eq!(t.focused(), "c.hue");
            assert_eq!(shown(&t), 0.0, "{what}: after it");
        }
    }
}

/// With the accent itself chosen: the ring reads against the panel, and the
/// focused knob keeps an edge that reads against its fill and the colour.
#[test]
fn the_focus_shows_on_a_colour_like_the_accent() {
    use crate::protocol::Appearance;
    use crate::theme::kit::color_space::{composite, contrast_ratio};
    for theme in themes() {
        for appearance in [Appearance::Light, Appearance::Dark] {
            for high in [false, true] {
                let of = |c: crate::theme::Color| match theme.resolve_with(c, appearance, high) {
                    ColorValue::Rgba(c) => c,
                    ColorValue::System(c) => live(c, appearance),
                };
                let panel = composite(
                    of(ColorToken::WindowBackground.into()),
                    Rgba::rgb(255, 255, 255),
                );
                let accent = composite(of(ColorToken::Accent.into()), panel);
                let with = theme.clone();
                let system = System {
                    platform: Platform::Linux,
                    ..System::default()
                };
                let mut t = T::with(system, headless_capabilities(), move || {
                    let picker = inline(ColorPicker::new(signal(accent)));
                    ThemeScope::new(with.clone(), picker.test_id("c")).into()
                });
                t.ui.set_appearance(appearance);
                t.ui.set_environment(crate::Environment {
                    increase_contrast: high,
                    ..Default::default()
                });
                t.settle();
                t.press(Key::Tab);
                assert_eq!(t.focused(), "c.saturation");
                let what = format!("{} {appearance:?} high {high}", theme.name);
                // The headless colour of a token, to tell which one it is.
                let label = theme.resolve_with(ColorToken::Label, appearance, high);
                let drawn = |id: WidgetId| {
                    let w = t.ui.widget(id);
                    assert!(w.border_width > 0.0, "{what}");
                    assert_eq!(w.border_color, Some(label.placeholder_rgba()), "{what}");
                    of(ColorToken::Label.into())
                };
                let width = theme.metrics.get(crate::theme::MetricToken::FocusRingWidth);
                let ring = drawn(ring_of(&t, width).expect("a ring"));
                let ratio = contrast_ratio(composite(ring, panel), panel);
                assert!(ratio >= 3.0, "{what}: the ring {ratio:.2}");

                let edge = composite(drawn(knob_id(&t, "c.saturation")), accent);
                let thumb = theme.components.slider_thumb.rest.background.unwrap();
                let fill = composite(of(thumb), panel);
                let ratio = contrast_ratio(edge, fill);
                assert!(ratio >= 3.0, "{what}: the edge on the fill {ratio:.2}");
                let ratio = contrast_ratio(edge, accent).max(contrast_ratio(fill, accent));
                assert!(ratio >= 3.0, "{what}: the knob on the accent {ratio:.2}");
            }
        }
    }
}

/// The edge of a colour: a hairline as elsewhere, and 3:1 against the
/// window where the user, or the theme, asks for more contrast (§5.5).
#[test]
fn a_colours_edge_stands_out_in_high_contrast() {
    use crate::protocol::Appearance;
    use crate::theme::kit::color_space::{composite, contrast_ratio};
    for theme in themes() {
        for appearance in [Appearance::Light, Appearance::Dark] {
            for high in [false, true] {
                let with = theme.clone();
                let mut t = T::new(move || {
                    let color = signal(BLUE);
                    let picker = ColorPicker::new(color).palette(vec![RED, GREEN]);
                    ThemeScope::new(with.clone(), inline(picker).test_id("c")).into()
                });
                t.ui.set_appearance(appearance);
                t.ui.set_environment(crate::Environment {
                    increase_contrast: high,
                    ..Default::default()
                });
                t.settle();
                let token = match theme.resolves_high(high) {
                    true => ColorToken::StrongBorder,
                    false => ColorToken::Separator,
                };
                let of = |c: ColorToken| theme.resolve_with(c, appearance, high);
                let seen = |c: ColorToken| match of(c) {
                    ColorValue::Rgba(c) => c,
                    ColorValue::System(c) => live(c, appearance),
                };
                let what = format!("{} {appearance:?} high {high}", theme.name);
                if token == ColorToken::StrongBorder {
                    let white = Rgba::rgb(255, 255, 255);
                    let window = composite(seen(ColorToken::WindowBackground), white);
                    let ratio = contrast_ratio(composite(seen(token), window), window);
                    assert!(ratio >= 3.0, "{what}: {ratio:.2}");
                }
                for part in ["c.preview", "c.square", "chip"] {
                    let id = match part {
                        "chip" => {
                            let swatch = t.id("c.swatch.1");
                            let on_it = NativeParent::SurfaceContent(swatch);
                            let mut all = t.ui.widgets.iter();
                            *all.find(|(_, w)| w.parent == on_it).expect("a chip").0
                        }
                        _ => t.id(part),
                    };
                    let w = t.ui.widget(id);
                    assert!(w.border_width > 0.0, "{part}");
                    let edge = w.border_color.expect("an edge");
                    assert_eq!(edge, of(token).placeholder_rgba(), "{what}: {part}");
                }
            }
        }
    }
}

/// What a desktop's own colours are, near enough: the core cannot know.
fn live(color: SystemColor, appearance: crate::protocol::Appearance) -> Rgba {
    use SystemColor as S;
    let dark = appearance == crate::protocol::Appearance::Dark;
    let (window, ink, accent) = match dark {
        true => (
            Rgba::rgb(0x20, 0x20, 0x20),
            Rgba::rgb(255, 255, 255),
            Rgba::rgb(0x0A, 0x84, 0xFF),
        ),
        false => (
            Rgba::rgb(0xF3, 0xF3, 0xF3),
            Rgba::rgb(0x1B, 0x1B, 0x1B),
            Rgba::rgb(0, 0x7A, 0xFF),
        ),
    };
    match color {
        S::Label => ink,
        S::WindowBackground => window,
        S::ControlBackground if dark => Rgba::rgb(0x2D, 0x2D, 0x2D),
        S::ControlBackground => Rgba::rgb(255, 255, 255),
        S::Accent => accent,
        other => panic!("{other:?} is not one of the picker's"),
    }
}

fn themes() -> Vec<Theme> {
    use crate::theme::kit::DesignKit;
    let mut all = vec![
        Theme::aluminium(),
        Theme::macos(),
        Theme::fluent(),
        Theme::adwaita(),
    ];
    for kit in [
        DesignKit::aluminium(),
        DesignKit::fluent(),
        DesignKit::graphite(),
        DesignKit::sorbet(),
        DesignKit::paper(),
    ] {
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            all.push(kit.build_for(platform));
        }
    }
    all
}

/// The flyout is in the overlay layer, outside the picker's theme scope: it
/// has the picker's theme all the same.
#[test]
fn the_flyout_has_the_pickers_theme() {
    let mut t = T::new(|| {
        let color = signal(BLUE);
        let mut theme = Theme::fluent();
        theme.layout.min_hit_target = 40.0;
        ThemeScope::new(
            theme,
            ColorPicker::new(color).palette(vec![RED]).test_id("c"),
        )
        .into()
    });
    t.click("c");
    assert_eq!(t.ui.absolute_frame(t.id("c.swatch.0")).height, 40.0);
}

/// The picker leaves nothing behind: opening and closing it again and again
/// keeps the number of widgets.
#[test]
fn a_flyout_leaves_nothing_behind() {
    let (mut t, ..) = picker(BLUE, |p| p.alpha(true).palette(vec![RED]));
    let ids = |t: &T| t.ui.widgets.keys().copied().collect::<BTreeSet<_>>();
    let before = ids(&t);
    for _ in 0..5 {
        t.click("c");
        t.press(Key::Escape);
        assert_eq!(ids(&t), before);
    }
}

/// What each widget in a surface looks like: its border and its fill.
fn looks(t: &T) -> Vec<(WidgetId, Option<Rgba>, f32, Option<Rgba>)> {
    let widgets = t.ui.widgets.iter();
    let mut looks: Vec<_> = widgets
        .map(|(id, w)| (*id, w.border_color, w.border_width, w.background))
        .collect();
    looks.sort_by_key(|look| look.0);
    looks
}

/// A rebuild around a picker that keeps the focused widget keeps the ring
/// where it was, and the keyboard goes on from there.
#[test]
fn a_rebuild_keeps_the_ring_and_the_keyboards_place() {
    use crate::view::Dyn;
    use ColorPickerStyle::{Inline, Swatches, Well};
    // (the style, what has the focus, a key, the focus then)
    for (style, part, key, then) in [
        (Well, "", Key::Tab, None),
        (Inline, "saturation", Key::ArrowLeft, Some("saturation")),
        (Inline, "brightness", Key::ArrowDown, Some("brightness")),
        (Inline, "hue", Key::ArrowRight, Some("hue")),
        (Inline, "opacity", Key::ArrowLeft, Some("opacity")),
        (Inline, "swatch.1", Key::ArrowRight, Some("swatch.2")),
        (Swatches, "swatch.1", Key::ArrowRight, Some("swatch.2")),
    ] {
        let named = |part: &str| match part {
            "" => "c".to_owned(),
            part => format!("c.{part}"),
        };
        let tick = Rc::new(Cell::new(None));
        let to = tick.clone();
        let mut t = T::new(move || {
            let (n, color) = (signal(0), signal(BLUE));
            to.set(Some(n));
            Dyn::new(move || {
                let _ = n.get();
                let picker = ColorPicker::new(color)
                    .style(style)
                    .alpha(true)
                    .palette(vec![RED, GREEN, Rgba::rgb(1, 2, 3)])
                    .test_id("c");
                Column::new()
                    .child(picker)
                    .child(Button::new("After"))
                    .into()
            })
            .into()
        });
        let rest = looks(&t);
        // Two parts are reached by arrow keys alone.
        let (from, go) = match part {
            "brightness" => ("saturation", Some(Key::ArrowDown)),
            "swatch.1" => ("swatch.0", Some(Key::ArrowRight)),
            part => (part, None),
        };
        t.ui.focus(t.id(&named(from)));
        t.settle();
        go.into_iter().for_each(|key| t.press(key));
        let id = t.id(&named(part));
        assert_eq!(t.ui.focused(), Some(id), "{part}");
        let ring = looks(&t);
        assert_ne!(ring, rest, "{part}: the focus shows");
        tick.get().unwrap().update(|n| *n += 1);
        t.settle();
        assert_eq!(t.ui.focused(), Some(id), "{part}: the widget is kept");
        assert_eq!(t.id(&named(part)), id, "{part}");
        assert_eq!(looks(&t), ring, "{part}: the ring stays");
        let stop = t.ui.widget(id).focusable;
        assert!(stop, "{part}: is the Tab stop");
        t.press(key);
        match then {
            Some(then) => {
                assert_eq!(t.focused(), named(then), "{part}");
                assert_ne!(looks(&t), ring, "{part}: the key does something");
            }
            None => assert_eq!(looks(&t), rest, "{part}: the ring goes"),
        }
    }
}

/// An inline `OnCommit` picker with an opacity slider, and signals for a
/// rebuild around it, the app's colour and whether an alpha is offered.
type Rebuilt = (T, Signal<u32>, Signal<Rgba>, Rc<Cell<bool>>, Told);

fn rebuilt() -> Rebuilt {
    let (slot, told) = (Rc::new(Cell::new(None)), Told::default());
    let alpha = Rc::new(Cell::new(true));
    let (to, log, offered) = (slot.clone(), told.clone(), alpha.clone());
    let mut t = T::new(move || {
        let (n, color) = (signal(0), signal(BLUE));
        to.set(Some((n, color)));
        let (log, offered) = (log.clone(), offered.clone());
        crate::view::Dyn::new(move || {
            let _ = n.get();
            let log = log.clone();
            let picker = inline(ColorPicker::new(color))
                .alpha(offered.get())
                .update(ColorUpdate::OnCommit)
                .on_change(move |c| log.borrow_mut().push(c))
                .test_id("c");
            Column::new()
                .child(picker)
                .child(Button::new("After").test_id("after"))
                .into()
        })
        .into()
    });
    t.settle();
    let (n, color) = slot.get().unwrap();
    (t, n, color, alpha, told)
}

fn rebuild(t: &mut T, n: Signal<u32>) {
    n.update(|n| *n += 1);
    t.settle();
}

/// What the user is in the middle of goes on after a rebuild that keeps the
/// focused part, and the app hears of it once, at the end.
#[test]
fn a_rebuild_keeps_what_the_user_was_changing() {
    // The keys.
    let (mut t, n, color, _, told) = rebuilt();
    let hue = t.id("c.hue");
    t.ui.focus(hue);
    t.press(Key::PageUp);
    assert_eq!(t.says("c.hue"), "220°");
    for _ in 0..2 {
        rebuild(&mut t, n);
        assert_eq!(t.ui.focused(), Some(hue));
        assert_eq!(t.says("c.hue"), "220°");
    }
    assert_eq!((color.get(), told.borrow().len()), (BLUE, 0));
    t.press(Key::Tab);
    assert_eq!(hsv(color.get()).2, 220);
    assert_eq!(*told.borrow(), [color.get()]);

    // A drag, of a slider and of the square.
    for part in ["c.hue", "c.square"] {
        let (mut t, n, color, _, told) = rebuilt();
        t.down(part, 0.3, 0.5);
        rebuild(&mut t, n);
        t.drag(part, 0.5, 0.5);
        assert_eq!((color.get(), told.borrow().len()), (BLUE, 0), "{part}");
        t.up(part, 0.5, 0.5);
        let now = hsv(color.get());
        match part {
            "c.hue" => assert_eq!(now.2, 180),
            _ => assert_eq!((now.0, now.1), (50, 50)),
        }
        assert_eq!(told.borrow().len(), 1, "{part}");
        t.press(Key::Tab);
        assert_eq!(told.borrow().len(), 1, "{part}: once");
    }

    // A hex code, half typed.
    let (mut t, n, color, _, told) = rebuilt();
    t.type_hex("#ff");
    let batch = {
        n.update(|n| *n += 1);
        t.ui.core().flush()
    };
    let hex = t.id("c.hex");
    let texts = batch.iter().filter(|m| {
        matches!(m, Mutation::SetProp { id, prop: crate::protocol::Prop::Text(_) } if *id == hex)
    });
    assert_eq!(
        texts.count(),
        0,
        "the field's text is left alone, and its caret"
    );
    t.ui.apply_mutations(batch);
    t.settle();
    assert_eq!(t.focused(), "c.hex");
    assert_eq!(t.text("c.hex"), "#ff");
    t.type_hex("#ff0000");
    t.press(Key::Enter);
    assert_eq!(color.get(), RED);
    assert_eq!(*told.borrow(), [RED]);
}

/// The app's own change in that rebuild wins, of the colour or of what can
/// be chosen, and the draft goes without a word.
#[test]
fn an_apps_change_in_a_rebuild_drops_what_the_user_was_changing() {
    for what in ["colour", "alpha"] {
        let (mut t, n, color, alpha, told) = rebuilt();
        t.ui.focus(t.id("c.hue"));
        t.press(Key::PageUp);
        let expected = match what {
            "colour" => GREEN,
            _ => BLUE,
        };
        crate::reactive::batch(|| {
            match what {
                "colour" => color.set(GREEN),
                _ => alpha.set(false),
            }
            n.update(|n| *n += 1);
        });
        t.settle();
        assert_eq!(t.focused(), "c.hue", "{what}");
        assert_eq!(t.says("c.hue"), format!("{}°", hsv(expected).2), "{what}");
        t.press(Key::Tab);
        assert_eq!(color.get(), expected, "{what}");
        assert!(told.borrow().is_empty(), "{what}");
    }
}

/// An app whose build reads the colour builds again at each change: the hue
/// of a grey, which no colour the app has can say, stays.
#[test]
fn a_rebuild_for_each_change_keeps_the_hue_of_a_grey() {
    let slot = Rc::new(Cell::new(None));
    let to = slot.clone();
    let mut t = T::new(move || {
        let color = signal(BLUE);
        to.set(Some(color));
        crate::view::Dyn::new(move || {
            let _ = color.get();
            inline(ColorPicker::new(color)).test_id("c").into()
        })
        .into()
    });
    t.settle();
    let color = slot.get().unwrap();
    t.down("c.square", 0.5, 0.5);
    for x in [0.3, 0.1, -0.5] {
        t.drag("c.square", x, 0.5);
    }
    t.up("c.square", -0.5, 0.5);
    let grey = color.get();
    assert_eq!((grey.r, grey.g), (grey.g, grey.b));
    assert_eq!(t.says("c.hue"), "210°");
}

/// A rebuild that puts a picker of another colour in the place, and so the
/// widgets, of one the user was changing: the other colour is not theirs to
/// change, though it is the same one, by the name it has too.
#[test]
fn a_rebuild_with_a_picker_of_something_else_drops_what_the_user_was_changing() {
    for what in ["keys", "hex", "drag"] {
        let (slot, told) = (Rc::new(Cell::new(None)), Told::default());
        let (to, log) = (slot.clone(), told.clone());
        let mut t = T::new(move || {
            let (hat, coat, second) = (signal(BLUE), signal(BLUE), signal(false));
            to.set(Some((hat, coat, second)));
            let log = log.clone();
            crate::view::Dyn::new(move || {
                let log = log.clone();
                let picker = inline(ColorPicker::new(if second.get() { coat } else { hat }))
                    .update(ColorUpdate::OnCommit)
                    .on_change(move |c| log.borrow_mut().push(c))
                    .a11y_label("Colour")
                    .test_id("c");
                Column::new()
                    .child(picker)
                    .child(Button::new("After").test_id("after"))
                    .into()
            })
            .into()
        });
        t.settle();
        let (hat, coat, second) = slot.get().unwrap();
        let part = if what == "hex" { "c.hex" } else { "c.hue" };
        let widget = t.id(part);
        match what {
            "keys" => {
                t.ui.focus(widget);
                t.press(Key::PageUp);
            }
            "hex" => t.type_hex("#ff0000"),
            _ => t.down("c.hue", 0.3, 0.5),
        }
        second.set(true);
        t.settle();
        assert_eq!(t.id(part), widget, "{what}: the same widget");
        assert_eq!(t.says("c.hue"), "210°", "{what}");
        if what == "drag" {
            t.drag("c.hue", 0.5, 0.5);
            t.up("c.hue", 0.5, 0.5);
        } else {
            assert_eq!(t.focused(), part, "{what}");
        }
        t.press(Key::Tab);
        t.ui.focus(t.id("after"));
        t.settle();
        assert_eq!((hat.get(), coat.get()), (BLUE, BLUE), "{what}");
        assert!(told.borrow().is_empty(), "{what}");
    }
}

// ---- an app that answers, and one that turns the picker off ------------------------

/// Each colour told, and whether it was final.
type Reports = Rc<RefCell<Vec<(Rgba, bool)>>>;

/// A `caps` picker on an app that stores `answer` of each colour, with what
/// it reported and a switch.
fn answering(
    caps: Capabilities,
    style: ColorPickerStyle,
    update: ColorUpdate,
    answer: fn(Rgba) -> Rgba,
) -> (T, Signal<Rgba>, Reports, Signal<bool>) {
    let slot = Rc::new(Cell::new(None));
    let reports = Reports::default();
    let (s, log) = (slot.clone(), reports.clone());
    let t = T::with(System::default(), caps, move || {
        let (color, on) = (signal(BLUE), signal(true));
        s.set(Some((color, on)));
        let log = log.clone();
        let picker = ColorPicker::with(
            ColorPickerProps::new(move || color.get()),
            Model::Signal(color.key()),
            move |chosen| color.set(answer(chosen)),
            move |color, committed| log.borrow_mut().push((color, committed)),
        );
        picker
            .style(style)
            .update(update)
            .enabled(move || on.get())
            .test_id("c")
            .into()
    });
    let (color, on) = slot.get().unwrap();
    (t, color, reports, on)
}

/// An app that refuses each colour of a drag, or makes it another, hears of
/// each once, and of one final colour: the one that stands.
#[test]
fn a_refused_live_drag_ends_once_with_the_apps_colour() {
    for (what, answer) in [
        ("refused", (|_| BLUE) as fn(Rgba) -> Rgba),
        ("made another", |_| RED),
    ] {
        let (mut t, color, reports, _) = answering(
            headless_capabilities(),
            ColorPickerStyle::Inline,
            ColorUpdate::Live,
            answer,
        );
        t.down("c.square", 0.2, 0.5);
        t.drag("c.square", 0.5, 0.5);
        t.drag("c.square", 0.7, 0.5);
        let told = reports.take();
        assert_eq!(told.len(), 3, "{what}: {told:?}");
        assert!(told.iter().all(|(_, committed)| !committed), "{told:?}");
        t.up("c.square", 0.7, 0.5);
        assert_eq!(reports.take(), [(answer(GREEN), true)], "{what}");
        assert_eq!(color.get(), answer(GREEN));
        t.click("c.square");
        assert_eq!(reports.take().iter().filter(|r| r.1).count(), 1, "{what}");
    }
}

/// A pointer that moves past the edge stays on the colour it had there. The
/// app has answered that one, and does not hear of it again until the next
/// press.
#[test]
fn a_move_past_the_edge_tells_a_refused_colour_once() {
    let (mut t, color, reports, _) = answering(
        headless_capabilities(),
        ColorPickerStyle::Inline,
        ColorUpdate::Live,
        |_| BLUE,
    );
    for _ in 0..2 {
        t.down("c.square", 0.5, 0.5);
        t.drag("c.square", 1.1, 0.5);
        t.drag("c.square", 1.15, 0.5);
        t.drag("c.square", 1.2, 0.5);
        let told = reports.take();
        assert_eq!(told.len(), 2, "the press and the edge: {told:?}");
        t.drag("c.square", 0.5, 0.5);
        t.drag("c.square", 1.1, 0.5);
        assert_eq!(reports.take(), told, "there and back is a change");
        t.up("c.square", 1.1, 0.5);
        assert_eq!(reports.take(), [(BLUE, true)]);
        assert_eq!(color.get(), BLUE);
    }
}

/// A drag the app refuses ends with the colour it had, and the alpha that
/// colour has, though none can be chosen: only a new colour is opaque. That
/// is so for a native well, whatever alpha it says, and for the drawn panel.
#[test]
fn a_refused_drag_keeps_the_alpha_of_the_apps_colour() {
    const FAINT: Rgba = Rgba::new(0x33, 0x66, 0x99, 0x40);
    let mut caps = headless_capabilities();
    (caps.color_well, caps.color_live) = (true, true);
    for update in [ColorUpdate::Live, ColorUpdate::OnCommit] {
        // The app's colour as it is, and as a well without alpha has it.
        for ends_with in [FAINT, Rgba { a: 255, ..FAINT }] {
            let (mut t, color, reports, _) =
                answering(caps, ColorPickerStyle::Well, update, |_| FAINT);
            color.set(FAINT);
            t.settle();
            let id = t.id("c");
            t.ui.set_color(id, GREEN, false);
            t.ui.set_color(id, ends_with, true);
            assert_eq!(reports.take().last(), Some(&(FAINT, true)), "{update:?}");
            assert_eq!(color.get(), FAINT, "{update:?}");
            assert_eq!(t.ui.widget(id).wave6.color, Some(FAINT));
        }
    }
    // Where the app takes what it is given, the model says which it was.
    let (mut t, color, reports, _) =
        answering(caps, ColorPickerStyle::Well, ColorUpdate::OnCommit, |c| c);
    color.set(FAINT);
    t.settle();
    let id = t.id("c");
    t.ui.set_color(id, Rgba { a: 255, ..FAINT }, true);
    assert_eq!(color.get(), FAINT, "the colour it shows is no new one");
    t.ui.set_color(id, Rgba { a: 0x40, ..GREEN }, true);
    assert_eq!(color.get(), Rgba { a: 255, ..GREEN });
    drop(reports);
    let (mut t, color, reports, _) = answering(
        headless_capabilities(),
        ColorPickerStyle::Inline,
        ColorUpdate::Live,
        |_| FAINT,
    );
    color.set(FAINT);
    t.settle();
    t.down("c.square", 0.2, 0.5);
    t.up("c.square", 0.2, 0.5);
    assert_eq!(reports.take().last(), Some(&(FAINT, true)), "drawn");
    assert_eq!(color.get(), FAINT, "drawn");
}

/// The same from a native well, which says itself when the choice is over.
#[test]
fn a_refused_native_choice_ends_once_with_the_apps_colour() {
    let mut caps = headless_capabilities();
    (caps.color_well, caps.color_live) = (true, true);
    let (mut t, color, reports, _) =
        answering(caps, ColorPickerStyle::Well, ColorUpdate::Live, |_| BLUE);
    let id = t.id("c");
    t.ui.set_color(id, RED, false);
    t.ui.set_color(id, GREEN, false);
    assert_eq!(t.ui.widget(id).wave6.color, Some(BLUE), "put back");
    t.ui.set_color(id, BLUE, true);
    let told = [(RED, false), (GREEN, false), (BLUE, true)];
    assert_eq!(reports.take(), told);
    assert_eq!(color.get(), BLUE);
}

/// A picker turned off in the middle of a drag drops the colour the app has
/// not heard, and does not finish the drag later.
#[test]
fn a_picker_turned_off_drops_what_the_app_has_not_heard() {
    let (mut t, color, reports, on) = answering(
        headless_capabilities(),
        ColorPickerStyle::Inline,
        ColorUpdate::OnCommit,
        |chosen| chosen,
    );
    t.down("c.square", 0.2, 0.5);
    t.drag("c.square", 0.5, 0.5);
    on.set(false);
    t.settle();
    t.up("c.square", 0.5, 0.5);
    on.set(true);
    t.settle();
    t.press(Key::Tab);
    assert_eq!(reports.take(), []);
    assert_eq!(color.get(), BLUE);
    assert_eq!(hsv(BLUE).0, 67);
    assert_eq!(t.says("c.saturation"), "67%", "the app's colour is shown");
}

// ---- polish (POL-2) ------------------------------------------------------------------------

/// W2: off macOS the ring of a swatch lies clear of the next one's, about
/// the same centres as the colour it is round, and the swatches still leave
/// no place between them where a press does nothing. The colours line up
/// with the square, and AppKit's swatches are as they were.
#[test]
fn a_swatchs_ring_is_clear_of_the_next_one() {
    // The side of a swatch, the gap around its ring, the ring, the radii of
    // the colour and the ring.
    for (platform, body, theme, side, gap, ring, radii) in [
        (
            Platform::Windows,
            14.0,
            Theme::fluent(),
            32.0,
            1.0,
            2.0,
            (2.0, 4.0),
        ),
        (
            Platform::Linux,
            14.67,
            Theme::adwaita(),
            34.0,
            1.0,
            2.0,
            (6.0, 8.0),
        ),
        (
            Platform::MacOS,
            13.0,
            Theme::macos(),
            20.0,
            0.0,
            3.0,
            (4.0, 4.0),
        ),
    ] {
        let system = System { platform, body };
        let small = theme.metrics.get(crate::theme::MetricToken::RadiusSmall);
        let radii = match platform {
            Platform::Windows => radii,
            // As the theme has them.
            Platform::MacOS => (small, small),
            _ => (small, small + ring),
        };
        let build = |p: ColorPicker| inline(p).palette(vec![RED, GREEN, BLUE]);
        let (mut t, color, _) = picker_on(system, headless_capabilities(), BLUE, build);
        let frame = |t: &T, id: &str| t.ui.absolute_frame(t.id(id));
        let (first, second) = (frame(&t, "c.swatch.0"), frame(&t, "c.swatch.1"));
        assert_eq!(first.width, side - 2.0 * gap, "{platform:?}");
        assert_eq!(first.height, first.width);
        assert_eq!(second.x - first.x, side);
        assert_eq!(second.x - first.x - first.width, 2.0 * gap);
        // Down the page the gap lies below, so that the grid starts with
        // its first ring, on the theme's step; a row is as high as before.
        let grid = frame(&t, "c.swatches");
        assert_eq!((grid.y, grid.height), (first.y, side), "{platform:?}");
        let chip =
            t.ui.native_children(NativeParent::SurfaceContent(t.id("c.swatch.0")))[0];
        let inner = t.ui.absolute_frame(chip);
        assert_eq!((inner.x - first.x, inner.y - first.y), (ring, ring));
        assert_eq!(inner.x, frame(&t, "c.square").x, "{platform:?}");
        let radius = |id| t.ui.widget(id).corner_radius;
        assert_eq!(
            (radius(chip), radius(t.id("c.swatch.0"))),
            radii,
            "{platform:?}"
        );

        // Half a point into the second swatch's side of the gap.
        let window = t.window;
        t.ui.pointer_down(
            window,
            first.x + side - gap + 0.5,
            first.y + 5.0,
            PointerButton::Primary,
        );
        t.settle();
        t.ui.pointer_up(
            window,
            first.x + side - gap + 0.5,
            first.y + 5.0,
            PointerButton::Primary,
        );
        t.settle();
        assert_eq!(color.get(), GREEN, "{platform:?}");
        assert!(t.selected("c.swatch.1"));
    }
}

/// A swatch and the gap round it are one target: a press may cross from one
/// to the other, and the colour is the one it went down on. A palette that
/// changes meanwhile cancels it, wherever it went down.
#[test]
fn a_press_in_a_swatchs_cell_is_of_the_colour_it_went_down_on() {
    let system = System {
        platform: Platform::Windows,
        body: 14.0,
    };
    // From the second swatch's box: in the middle, in its side of the gap,
    // and in the gap below.
    let places = [(15.0, 15.0), (-0.5, 5.0), (15.0, 31.0)];
    for down in places {
        for up in places {
            for changes in [false, true] {
                let palette = Rc::new(Cell::new(None));
                let made = palette.clone();
                let (mut t, color, told) =
                    picker_on(system, headless_capabilities(), BLUE, move |p| {
                        let palette = signal(vec![RED, GREEN]);
                        made.set(Some(palette));
                        p.style(ColorPickerStyle::Swatches).palette(palette)
                    });
                let f = t.ui.absolute_frame(t.id("c.swatch.1"));
                let window = t.window;
                let at = |(x, y): (f32, f32)| (f.x + x, f.y + y);
                let (x, y) = at(down);
                t.ui.pointer_down(window, x, y, PointerButton::Primary);
                t.settle();
                if changes {
                    palette.get().unwrap().set(vec![GREEN, RED]);
                    t.settle();
                }
                let (x, y) = at(up);
                t.ui.pointer_up(window, x, y, PointerButton::Primary);
                t.settle();
                let expected = if changes { (BLUE, 0) } else { (GREEN, 1) };
                assert_eq!(
                    (color.get(), told.borrow().len()),
                    expected,
                    "{down:?} to {up:?}, changed: {changes}"
                );
                // The press is over: the next one counts.
                t.click("c.swatch.0");
                assert_eq!(color.get(), if changes { GREEN } else { RED });
            }
        }
    }
    // Let go on the swatch beside it, it is no click.
    let (mut t, color, _) = picker_on(system, headless_capabilities(), BLUE, |p| {
        p.style(ColorPickerStyle::Swatches)
            .palette(vec![RED, GREEN])
    });
    let f = t.ui.absolute_frame(t.id("c.swatch.1"));
    let window = t.window;
    t.ui.pointer_down(window, f.x - 0.5, f.y + 5.0, PointerButton::Primary);
    t.ui.pointer_up(window, f.x - 5.0, f.y + 5.0, PointerButton::Primary);
    t.settle();
    assert_eq!(color.get(), BLUE);
}

/// A press in the gap of a disabled picker's swatch chooses nothing.
#[test]
fn a_disabled_swatchs_gap_takes_no_press() {
    let system = System {
        platform: Platform::Windows,
        body: 14.0,
    };
    let (mut t, color, told) = picker_on(system, headless_capabilities(), BLUE, |p| {
        p.style(ColorPickerStyle::Swatches)
            .palette(vec![RED, GREEN])
            .enabled(false)
    });
    let f = t.ui.absolute_frame(t.id("c.swatch.1"));
    let window = t.window;
    t.ui.pointer_down(window, f.x - 0.5, f.y + 5.0, PointerButton::Primary);
    t.ui.pointer_up(window, f.x - 0.5, f.y + 5.0, PointerButton::Primary);
    t.settle();
    assert_eq!((color.get(), told.borrow().len()), (BLUE, 0));
}

/// The corner radius of a path that is a rectangle with round corners: where
/// its top edge starts. 0 for one with square corners.
fn path_radius(path: &crate::protocol::ShapePath) -> f32 {
    use crate::protocol::PathCommand;
    match path.commands[0] {
        PathCommand::MoveTo { x, .. } => x,
        ref other => panic!("{other:?}"),
    }
}

/// W5: Win32 clips what is in a surface to a rectangle, so a colour that
/// fills the square or a rail ends within its border and follows its
/// corners itself. AppKit clips to the corners under the border, and gets
/// what it did.
#[test]
fn the_pickers_colours_follow_their_frames_corners() {
    for (platform, body) in [
        (Platform::Windows, 14.0),
        (Platform::Linux, 14.67),
        (Platform::MacOS, 13.0),
    ] {
        let system = System { platform, body };
        let (t, ..) = picker_on(system, headless_capabilities(), BLUE, |p| {
            inline(p).alpha(true)
        });
        let mut seen = 0;
        for (id, w) in &t.ui.widgets {
            let Some(path) = w.path.as_ref().filter(|_| w.kind == WidgetKind::Shape) else {
                continue;
            };
            let f = t.ui.absolute_frame(*id);
            // The frame round it: the smallest one with a border.
            let holds = |o: &crate::protocol::Rect| {
                o.x <= f.x
                    && o.y <= f.y
                    && o.x + o.width >= f.x + f.width
                    && o.y + o.height >= f.y + f.height
            };
            let framed = t.ui.widgets.iter().filter(|(_, o)| o.border_width == 1.0);
            let (outer, around) = framed
                .map(|(o, w)| (t.ui.absolute_frame(*o), w))
                .filter(|(o, _)| holds(o))
                .min_by(|a, b| (a.0.width * a.0.height).total_cmp(&(b.0.width * b.0.height)))
                .expect("a frame");
            seen += 1;
            if platform == Platform::MacOS {
                assert_eq!(f, outer);
                assert_eq!(path_radius(path), 0.0);
                continue;
            }
            assert_eq!((f.x - outer.x, f.y - outer.y), (1.0, 1.0), "{platform:?}");
            assert_eq!(outer.width - f.width, 2.0);
            // Drawn at its own size, so its corners are circles.
            assert!((path.view_box.width - f.width).abs() < 0.01, "{platform:?}");
            assert!((path.view_box.height - f.height).abs() < 0.51);
            let radius = around.corner_radius.min(outer.height / 2.0) - 1.0;
            assert!(radius > 0.0);
            let has = path_radius(path);
            // The frames are whole points, the theme's sizes are not.
            assert!(
                (has - radius).abs() < 0.25,
                "{platform:?}: {has} in {f:?}, {radius} in {outer:?}"
            );
        }
        // Three in the square, two rails.
        assert_eq!(seen, 5, "{platform:?}");
    }
}

// ---- an open flyout and what is around it --------------------------------------

/// A picker in a well, and signals for a rebuild around it, its colour,
/// another colour it may be of then and which.
struct Around {
    t: T,
    n: Signal<u32>,
    color: Signal<Rgba>,
    other: Signal<Rgba>,
    second: Signal<bool>,
    told: Told,
}

impl Around {
    fn new(update: ColorUpdate) -> Around {
        let (slot, told) = (Rc::new(Cell::new(None)), Told::default());
        let (to, log) = (slot.clone(), told.clone());
        let mut t = T::new(move || {
            let (n, color, other) = (signal(0), signal(BLUE), signal(BLUE));
            let second = signal(false);
            to.set(Some((n, color, other, second)));
            let log = log.clone();
            crate::view::Dyn::new(move || {
                let _ = n.get();
                let log = log.clone();
                let picker = ColorPicker::new(if second.get() { other } else { color })
                    .alpha(true)
                    .palette(vec![RED, GREEN])
                    .update(update)
                    .on_change(move |c| log.borrow_mut().push(c))
                    .test_id("c");
                Column::new()
                    .align(crate::style::Align::Start)
                    .child(picker)
                    .child(Button::new("After").test_id("after"))
                    .into()
            })
            .into()
        });
        t.settle();
        let (n, color, other, second) = slot.get().unwrap();
        t.click("c");
        assert!(t.is_open());
        Around {
            t,
            n,
            color,
            other,
            second,
            told,
        }
    }

    /// Rebuild, and check that no widget was made or removed for it and that
    /// nothing asked for the focus.
    fn rebuild(&mut self) {
        self.n.update(|n| *n += 1);
        let batch = self.t.ui.core().flush();
        let moves = batch.iter().filter(|m| {
            matches!(
                m,
                Mutation::Create { .. } | Mutation::Destroy { .. } | Mutation::Focus { .. }
            )
        });
        let moves: Vec<_> = moves.collect();
        assert!(moves.is_empty(), "{moves:?}");
        self.t.ui.apply_mutations(batch);
        self.t.settle();
    }
}

/// An ancestor's rebuild leaves the flyout open, with the focus where it was,
/// and Escape goes back to the colour from before it opened.
#[test]
fn a_rebuild_leaves_the_flyout_open() {
    for update in [ColorUpdate::Live, ColorUpdate::OnCommit] {
        for part in ["c.saturation", "c.hue", "c.opacity", "c.hex", "c.swatch.0"] {
            let mut r = Around::new(update);
            r.t.ui.focus(r.t.id(part));
            r.t.settle();
            r.t.down("c.hue", 0.9, 0.5);
            r.t.up("c.hue", 0.9, 0.5);
            r.t.ui.focus(r.t.id(part));
            r.t.settle();
            let (chosen, told) = (r.color.get(), r.told.borrow().len());
            assert_ne!(chosen, BLUE);
            let (focused, before) = (r.t.ui.focused(), looks(&r.t));
            for _ in 0..3 {
                r.rebuild();
                assert_eq!(r.t.ui.focused(), focused, "{part}");
                assert_eq!(looks(&r.t), before, "{part}");
            }
            assert_eq!(r.told.borrow().len(), told, "{part}: no news");
            r.t.press(Key::Escape);
            assert!(!r.t.is_open(), "{part}");
            assert_eq!(r.color.get(), BLUE, "{part} {update:?}");
            assert_eq!(r.t.focused(), "c", "{part}");
        }
    }
}

/// A drag in the flyout goes on under a rebuild, also where each colour of it
/// builds the picker again; and so do a click and a hex code half typed.
#[test]
fn what_the_user_does_in_the_flyout_goes_on_after_a_rebuild() {
    for update in [ColorUpdate::Live, ColorUpdate::OnCommit] {
        for part in ["c.hue", "c.square", "c.opacity"] {
            let mut r = Around::new(update);
            r.t.down(part, 0.3, 0.5);
            r.rebuild();
            r.t.drag(part, 0.4, 0.5);
            r.rebuild();
            let live = r.told.borrow().len();
            assert_eq!(live > 0, update == ColorUpdate::Live, "{part}");
            r.t.drag(part, 0.5, 0.5);
            r.t.up(part, 0.5, 0.5);
            let now = r.color.get();
            match part {
                "c.hue" => assert_eq!(hsv(now).2, 180),
                "c.square" => assert_eq!((hsv(now).0, hsv(now).1), (50, 50)),
                _ => assert_eq!(now.a, 128),
            }
            assert_eq!(r.told.borrow().last(), Some(&now), "{part}");
            assert!(r.t.is_open());
        }
    }

    let mut r = Around::new(ColorUpdate::Live);
    r.t.down("c.swatch.1", 0.5, 0.5);
    r.rebuild();
    r.t.up("c.swatch.1", 0.5, 0.5);
    assert_eq!(r.color.get(), GREEN);

    r.t.type_hex("#ff");
    let hex = r.t.ui.focused();
    r.rebuild();
    assert_eq!((r.t.ui.focused(), r.t.text("c.hex")), (hex, "#ff".into()));
    r.t.type_hex("#ff0000");
    r.t.press(Key::Enter);
    assert_eq!(r.color.get(), RED);
    r.t.press(Key::Escape);
    assert_eq!(r.color.get(), BLUE);
}

/// The app's own colour in that rebuild stands, and is what Escape goes back
/// to.
#[test]
fn an_open_flyout_shows_what_the_app_changed_in_a_rebuild() {
    let mut r = Around::new(ColorUpdate::OnCommit);
    r.t.press(Key::ArrowRight);
    crate::reactive::batch(|| {
        r.color.set(GREEN);
        r.n.update(|n| *n += 1);
    });
    r.t.settle();
    assert!(r.t.is_open());
    assert_eq!(r.t.text("c.hex"), "#008000FF");
    r.t.press(Key::Escape);
    assert_eq!(r.color.get(), GREEN);
    assert!(r.told.borrow().is_empty());
}

/// A picker of another colour in its place does not get the flyout.
#[test]
fn an_open_flyout_closes_where_the_picker_is_of_something_else() {
    let mut r = Around::new(ColorUpdate::OnCommit);
    let well = r.t.id("c");
    r.t.down("c.hue", 0.3, 0.5);
    r.second.set(true);
    r.t.settle();
    assert!(!r.t.is_open());
    assert_eq!(r.t.id("c"), well);
    assert_eq!(r.t.focused(), "c", "the focus goes to the well, as ever");
    r.t.ui
        .pointer_up(r.t.window, 10.0, 10.0, PointerButton::Primary);
    r.t.settle();
    assert_eq!((r.color.get(), r.other.get()), (BLUE, BLUE));
    assert!(r.told.borrow().is_empty());
}

/// One Return is one thing: it applies the code typed and leaves the flyout
/// open, also where the colour applied builds the picker again in between.
#[test]
fn return_applies_a_code_and_keeps_a_flyout_built_again_by_it() {
    let (color, told) = (signal(BLUE), Told::default());
    let log = told.clone();
    let mut t = T::new(move || {
        let log = log.clone();
        crate::view::Dyn::new(move || {
            let _ = color.get();
            let log = log.clone();
            ColorPicker::new(color)
                .on_change(move |c| log.borrow_mut().push(c))
                .test_id("c")
                .into()
        })
        .into()
    });
    t.settle();
    t.click("c");
    assert!(t.is_open());
    t.type_hex("#FF0000");
    t.press(Key::Enter);
    assert_eq!(color.get(), RED);
    assert!(t.is_open(), "the next Return closes it");
    t.press(Key::Enter);
    assert!(!t.is_open());
    assert_eq!((color.get(), &*told.borrow()), (RED, &vec![RED]));
}

/// A flyout anchored in a table's cell holds the cell's row once, however
/// often it was taken over.
#[test]
fn a_flyout_built_again_in_a_cell_holds_its_row_once() {
    use crate::components::content::{table, Cell as TableCell, Table, TableColumn};
    let (n, color) = (signal(0u32), signal(BLUE));
    let mut t = T::new(move || {
        let cell = move |_: &u32| {
            TableCell::view(move || {
                crate::view::Dyn::new(move || {
                    let _ = n.get();
                    ColorPicker::new(color).test_id("c").into()
                })
            })
        };
        Table::new(|| vec![0u32], |row: &u32| *row)
            .column(TableColumn::new("color", "Color", cell))
            .into()
    });
    t.settle();
    t.click("c");
    assert!(t.is_open());
    assert_eq!(table::HELD.with(Cell::get), 1);
    for _ in 0..4 {
        n.update(|n| *n += 1);
        t.settle();
        assert!(t.is_open());
        assert_eq!(table::HELD.with(Cell::get), 1);
    }
}
