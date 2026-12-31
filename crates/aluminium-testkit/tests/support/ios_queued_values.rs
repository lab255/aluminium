//! The app writes a control's value on the UIKit backend while values of the
//! user's for it are queued, which no scenario can say: run after one, in the
//! simulator.

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{HeuristicMeasurer, WidgetId, WidgetKind};
use aluminium_mobile::IosTestDriver;
use std::time::Duration;

/// The control keeps the user's last value, which the app gets; a write with
/// nothing queued shows.
pub fn run() {
    let (level, on, at) = (signal(0.0), signal(false), signal(0usize));
    let write = move || {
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
    });
    assert_eq!((level.get(), on.get(), at.get()), (56.0, false, 3));
    assert_eq!(shown(&driver), (Some(56.0), Some(false), Some(3)));

    driver.try_perform(button, NativeAction::Click).unwrap();
    assert_eq!(shown(&driver), (Some(50.0), Some(true), Some(2)));
}
