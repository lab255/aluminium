//! The choice between the platform's colour well and the drawn one, and the
//! native one's behaviour, on headless backends that have what AppKit's and
//! GTK's have (`WAVE6.md` §5.3).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use super::*;
use crate::app::{App, Window};
use crate::components::content::Field;
use crate::headless::{headless_capabilities, HeadlessUi};
use crate::protocol::{AccessibilityRole, Capabilities, Event, WidgetId, WidgetKind};
use crate::reactive::signal;
use crate::theme::{Theme, ThemeScope};
use crate::view::Dyn;

const BLUE: Rgba = Rgba::rgb(0x33, 0x66, 0x99);
const RED: Rgba = Rgba::rgb(255, 0, 0);
const GREEN: Rgba = Rgba::rgb(0, 128, 0);

fn native() -> Capabilities {
    let mut caps = headless_capabilities();
    caps.color_well = true;
    caps.color_live = true;
    caps
}

fn ui(caps: Capabilities, view: impl Fn() -> View + 'static) -> HeadlessUi {
    HeadlessUi::with_capabilities(App::new().window(Window::new("t", view)), caps)
}

/// `event` as a backend sends it, whatever state the widget is in.
fn send(ui: &mut HeadlessUi, event: Event) {
    let batch = ui.core().handle_event(event);
    ui.apply_mutations(batch);
}

fn settle(ui: &mut HeadlessUi) {
    ui.run_until_idle(Duration::from_secs(1)).unwrap();
}

fn wells(ui: &HeadlessUi) -> Vec<WidgetId> {
    let mut ids: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::ColorWell)
        .map(|(id, _)| *id)
        .collect();
    ids.sort();
    ids
}

fn made_of(caps: Capabilities, view: impl Fn() -> View + 'static) -> String {
    let ui = ui(caps, view);
    let mut out = Vec::new();
    if !wells(&ui).is_empty() {
        out.push("native");
    }
    let mut has = |role, what| {
        let drawn =
            |w: &&crate::headless::FakeWidget| w.kind == WidgetKind::Surface && w.role() == role;
        if ui.widgets.values().any(|w| drawn(&w)) {
            out.push(what);
        }
    };
    has(AccessibilityRole::ColorWell, "drawn");
    has(AccessibilityRole::Slider, "panel");
    has(AccessibilityRole::RadioButton, "swatches");
    out.join(" + ")
}

fn well() -> ColorPicker {
    ColorPicker::new(signal(BLUE))
}

/// Every row of the table of `WAVE6.md` §5.3.
#[test]
fn each_option_selects_the_control_the_table_names() {
    type Make = fn() -> View;
    let rows: &[(&str, Make, &str, &str)] = &[
        ("default", || well().into(), "native", "drawn"),
        (
            "Well",
            || well().style(ColorPickerStyle::Well).into(),
            "native",
            "drawn",
        ),
        (
            "Inline",
            || well().style(ColorPickerStyle::Inline).into(),
            "panel",
            "panel",
        ),
        (
            "Swatches",
            || well().style(ColorPickerStyle::Swatches).into(),
            "swatches",
            "swatches",
        ),
        ("alpha", || well().alpha(true).into(), "native", "drawn"),
        (
            "OnCommit",
            || well().update(ColorUpdate::OnCommit).into(),
            "native",
            "drawn",
        ),
        (
            "palette",
            || well().palette(vec![RED, GREEN]).into(),
            "native + swatches",
            "drawn",
        ),
        (
            "hex_field, on",
            || well().hex_field(true).into(),
            "drawn",
            "drawn",
        ),
        (
            "hex_field, off",
            || well().hex_field(false).into(),
            "drawn",
            "drawn",
        ),
        (
            "escape",
            || well().escape(FlyoutEscape::Revert).into(),
            "drawn",
            "drawn",
        ),
        (
            "escape, keep",
            || well().escape(FlyoutEscape::Keep).into(),
            "drawn",
            "drawn",
        ),
        (
            "Themed",
            || well().control_style(ControlStyle::Themed).into(),
            "drawn",
            "drawn",
        ),
        (
            "Native",
            || well().control_style(ControlStyle::Native).into(),
            "native",
            "drawn",
        ),
        (
            "a kit theme",
            || ThemeScope::new(Theme::aluminium(), well()).into(),
            "drawn",
            "drawn",
        ),
    ];
    for (what, make, with_wells, without) in rows {
        assert_eq!(made_of(native(), *make), *with_wells, "{what}");
        // GTK's, which does not report while the user drags.
        let mut gtk = native();
        gtk.color_live = false;
        assert_eq!(made_of(gtk, *make), *with_wells, "{what} on GTK");
        assert_eq!(made_of(headless_capabilities(), *make), *without, "{what}");
    }
}

/// The well's props follow the picker's options and value.
#[test]
fn a_native_well_takes_the_pickers_options() {
    let value = signal(BLUE);
    let alpha = signal(false);
    let mut ui = ui(native(), move || {
        ColorPicker::new(value)
            .alpha(move || alpha.get())
            .update(ColorUpdate::OnCommit)
            .control_size(ControlSize::Small)
            .into()
    });
    let id = wells(&ui)[0];
    let w = ui.widget(id).clone();
    assert_eq!(w.wave6.color, Some(BLUE));
    assert_eq!(w.wave6.color_update, Some(ColorUpdate::OnCommit));
    assert_eq!(w.control_size, ControlSize::Small);
    assert!(!w.wave6.alpha);
    alpha.set(true);
    value.set(Rgba::new(1, 2, 3, 4));
    settle(&mut ui);
    assert!(ui.widget(id).wave6.alpha);
    assert_eq!(ui.widget(id).wave6.color, Some(Rgba::new(1, 2, 3, 4)));
}

/// Steps of a drag are heard as from the drawn panel: each one, and the
/// last again as final.
#[test]
fn a_native_well_reports_as_the_drawn_one() {
    let heard: Rc<RefCell<Vec<Rgba>>> = Rc::default();
    let value = signal(BLUE);
    let h = heard.clone();
    let mut ui = ui(native(), move || {
        let h = h.clone();
        ColorPicker::new(value)
            .on_change(move |c| h.borrow_mut().push(c))
            .into()
    });
    let id = wells(&ui)[0];
    ui.set_color(id, RED, false);
    assert_eq!(value.get_untracked(), RED);
    ui.set_color(id, GREEN, false);
    ui.set_color(id, GREEN, true);
    assert_eq!(value.get_untracked(), GREEN);
    // The same colour, final, is no new value to the app's signal.
    assert_eq!(heard.take(), [RED, GREEN]);
}

/// No alpha was offered, so a chosen colour has none, and the well shows it
/// so.
#[test]
fn a_native_well_without_alpha_gives_opaque_colours() {
    let value = signal(Rgba::new(1, 2, 3, 40));
    let mut ui = ui(native(), move || ColorPicker::new(value).into());
    let id = wells(&ui)[0];
    assert_eq!(ui.widget(id).wave6.color, Some(Rgba::new(1, 2, 3, 40)));
    ui.set_color(id, Rgba::new(9, 9, 9, 50), true);
    assert_eq!(value.get_untracked(), Rgba::rgb(9, 9, 9));
    assert_eq!(ui.widget(id).wave6.color, Some(Rgba::rgb(9, 9, 9)));
}

/// The app's answer is shown, though it is the colour it had.
#[test]
fn the_apps_answer_is_shown() {
    let value = signal(BLUE);
    let mut ui = ui(native(), move || {
        ColorPicker::new(value)
            .on_change(move |_| value.set(BLUE))
            .into()
    });
    let id = wells(&ui)[0];
    ui.set_color(id, RED, true);
    assert_eq!(ui.widget(id).wave6.color, Some(BLUE));
}

/// What the panel sends after the well was disabled or hidden, as the end
/// of its session does, changes nothing.
#[test]
fn a_disabled_or_hidden_well_takes_nothing() {
    for hide in [false, true] {
        let value = signal(BLUE);
        let off = signal(false);
        let mut ui = ui(native(), move || {
            ColorPicker::new(value)
                .enabled(move || hide || !off.get())
                .hidden(move || hide && off.get())
                .into()
        });
        let id = wells(&ui)[0];
        off.set(true);
        settle(&mut ui);
        send(
            &mut ui,
            Event::ColorChanged {
                id,
                color: RED,
                committed: true,
            },
        );
        assert_eq!(value.get_untracked(), BLUE, "hidden: {hide}");
        off.set(false);
        settle(&mut ui);
        assert_eq!(ui.widget(id).wave6.color, Some(BLUE));
    }
}

/// The panel of a well is not the panel of the one that takes its place.
#[test]
fn a_native_well_is_not_reused_for_another_colour() {
    let (first, second) = (signal(BLUE), signal(GREEN));
    let which = signal(0);
    let mut ui = ui(native(), move || {
        Dyn::new(move || ColorPicker::new(if which.get() < 2 { first } else { second }).into())
            .into()
    });
    let id = wells(&ui)[0];
    which.set(1);
    settle(&mut ui);
    assert_eq!(wells(&ui), [id], "the same colour");
    which.set(2);
    settle(&mut ui);
    assert_ne!(wells(&ui), [id], "another colour");
    send(
        &mut ui,
        Event::ColorChanged {
            id,
            color: RED,
            committed: true,
        },
    );
    assert_eq!(
        (first.get_untracked(), second.get_untracked()),
        (BLUE, GREEN)
    );
}

/// The name and the value are the drawn well's.
#[test]
fn a_native_well_has_the_name_and_value_of_the_drawn_one() {
    let read = |caps| {
        let ui = ui(caps, || {
            Field::new("Accent", || well().palette(vec![RED]).test_id("accent")).into()
        });
        let w = ui.widget(ui.find_by_test_id("accent").unwrap()).clone();
        assert_eq!(w.role(), AccessibilityRole::ColorWell);
        (w.accessible_name().map(str::to_owned), w.text.clone())
    };
    let drawn = read(headless_capabilities());
    assert_eq!(read(native()), drawn);
    assert_eq!(drawn.0.as_deref(), Some("Accent"));
    assert!(!drawn.1.is_empty());
}

/// The palette beside a native well chooses, follows the app and hides with
/// the picker.
#[test]
fn the_palette_beside_a_native_well_works() {
    let value = signal(BLUE);
    let colors = signal(vec![RED, GREEN]);
    let hidden = signal(false);
    let mut ui = ui(native(), move || {
        ColorPicker::new(value)
            .palette(move || colors.get())
            .hidden(move || hidden.get())
            .test_id("c")
            .into()
    });
    let well = wells(&ui)[0];
    let swatch = ui.find_by_test_id("c.swatch.1").unwrap();
    let (a, b) = (
        ui.widget(well).frame,
        ui.absolute_frame(ui.find_by_test_id("c.swatches").unwrap()),
    );
    assert!(b.x >= a.x + a.width, "{b:?} is beside {a:?}");
    ui.click_id(swatch);
    settle(&mut ui);
    assert_eq!(value.get_untracked(), GREEN);
    assert_eq!(ui.widget(well).wave6.color, Some(GREEN));
    colors.set(Vec::new());
    settle(&mut ui);
    assert!(ui.find_by_test_id("c.swatches").is_none());
    assert_eq!(wells(&ui), [well]);
    hidden.set(true);
    settle(&mut ui);
    assert!(ui.is_hidden(well));
}
