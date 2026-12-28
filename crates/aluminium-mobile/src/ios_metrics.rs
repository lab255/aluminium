//! UIKit layout metrics, independent of UIKit so the host can test them.

use aluminium_core::protocol::DateTime;
use aluminium_core::{
    Appearance, ControlMetrics, ControlSize, DefaultMetrics, Platform, PlatformMetrics, Rgba,
    SystemColor, TextStyle, WidgetKind,
};

pub(crate) struct IosMetrics;

impl PlatformMetrics for IosMetrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        // UISwitch has one native size. Keep its 54×24 default and minimum
        // so changing the control size does not scale the switch.
        let size = if kind == WidgetKind::Switch {
            ControlSize::Regular
        } else {
            size
        };
        DefaultMetrics.control_metrics(kind, size)
    }

    fn body_font(&self) -> TextStyle {
        DefaultMetrics.body_font()
    }

    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }

    fn platform(&self) -> Platform {
        DefaultMetrics.platform()
    }

    fn local_now(&self) -> DateTime {
        DefaultMetrics.local_now()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aluminium_core::{headless::HeadlessUi, App, Column, Row, Switch, Window};

    #[test]
    fn switch_frames_are_the_same_at_every_control_size() {
        for size in [ControlSize::Small, ControlSize::Regular, ControlSize::Large] {
            let app = App::new().window(Window::new("Switch", move || {
                Column::new()
                    .child(Row::new().child(Switch::new().control_size(size).test_id("switch")))
                    .into()
            }));
            let ui = HeadlessUi::with_metrics(app, IosMetrics);
            let frame = ui.widget(ui.find_by_test_id("switch").unwrap()).frame;
            assert_eq!((frame.width, frame.height), (54.0, 24.0), "{size:?}");
        }
    }
}
