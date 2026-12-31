//! The app writes a control's value or text on the UIKit backend while the
//! user's for it are queued, which no scenario can say: run after one, in the
//! simulator.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{HeuristicMeasurer, WidgetId, WidgetKind};
use aluminium_mobile::IosTestDriver;
use std::time::Duration;

pub fn run() {
    run_each! {
        the_users_queued_values_win_over_the_apps_write();
    }
}

/// The control keeps the user's last value, which the app gets; a write with
/// nothing queued shows.
fn the_users_queued_values_win_over_the_apps_write() {
    let (level, on, at) = (signal(0.0), signal(false), signal(0usize));
    let (text, capitals) = (signal(String::new()), signal(String::new()));
    let write = move || {
        text.set("own".into());
        level.set(50.0);
        on.set(true);
        at.set(2);
    };
    let app = App::new().window(Window::new("Values", move || {
        let native = ControlStyle::Native;
        let items = ["a", "b", "c", "d"].map(String::from).to_vec();
        Column::new()
            .child(Button::new("Write").control_style(native).on_click(write))
            .child(Slider::new(0.0, 100.0).control_style(native).bind(level))
            .child(Switch::new().control_style(native).bind(on))
            .child(Select::new(items).control_style(native).bind(at))
            .child(TextInput::new().bind(text))
            .child(
                TextArea::new()
                    .bind(capitals)
                    .on_input(move |typed| capitals.set(typed.to_uppercase())),
            )
            .into()
    }));
    let mut driver = IosTestDriver::with_measurer(app, HeuristicMeasurer).unwrap();
    driver.pump(Duration::from_secs(1));
    let of = |driver: &IosTestDriver, kind| -> WidgetId {
        let is = |id: &WidgetId| driver.snapshot(*id).is_some_and(|w| w.kind == kind);
        driver.widget_ids().into_iter().find(is).unwrap()
    };
    let button = of(&driver, WidgetKind::Button);
    let slider = of(&driver, WidgetKind::Slider);
    let switch = of(&driver, WidgetKind::Switch);
    let select = of(&driver, WidgetKind::Select);
    let field = of(&driver, WidgetKind::TextInput);
    let area = of(&driver, WidgetKind::TextArea);
    let texts = |driver: &IosTestDriver| {
        let of = |id| driver.snapshot(id).unwrap().text.unwrap_or_default();
        (of(field), of(area))
    };
    let shown = |driver: &IosTestDriver| {
        let of = |id| driver.snapshot(id).unwrap();
        let (level, on) = (of(slider).value, of(switch).checked);
        (level, on, of(select).selected)
    };

    driver.while_handling(|driver| {
        let mut act = |id, action| driver.try_perform(id, action).unwrap();
        act(button, NativeAction::Click);
        for value in [54.0, 55.0, 56.0] {
            act(slider, NativeAction::SetValue(value));
            act(switch, NativeAction::Toggle);
        }
        act(switch, NativeAction::Toggle);
        act(select, NativeAction::Select(1));
        act(select, NativeAction::Select(3));
        for typed in ["a", "ab", "abc"] {
            act(field, NativeAction::SetText(typed.into()));
            act(area, NativeAction::SetText(typed.into()));
        }
    });
    let typed = |field: &str, area: &str| (field.to_string(), area.to_string());
    assert_eq!((text.get(), capitals.get()), typed("abc", "ABC"));
    assert_eq!(texts(&driver), typed("abc", "ABC"));
    assert_eq!((level.get(), on.get(), at.get()), (56.0, false, 3));
    assert_eq!(shown(&driver), (Some(56.0), Some(false), Some(3)));

    driver.try_perform(button, NativeAction::Click).unwrap();
    assert_eq!(shown(&driver), (Some(50.0), Some(true), Some(2)));
    assert_eq!(texts(&driver), typed("own", "ABC"));
}
