//! New `PlatformMetrics` after `init` (the platform's density or text size
//! changed): every window is laid out again, and what is derived from the
//! metrics (the system theme an app without its own theme reads) follows.

use crate::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics};
use crate::prelude::*;
use crate::protocol::{
    Appearance, ControlSize, Mutation, Rgba, SystemColor, TextStyle, WidgetId, WidgetKind,
};
use crate::theme::{LayoutMetrics, Platform};
use crate::UiCore;

/// The default metrics on `platform`, with `group` spacing.
struct Spaced {
    platform: Platform,
    group: f32,
}

impl PlatformMetrics for Spaced {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> TextStyle {
        DefaultMetrics.body_font()
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> Platform {
        self.platform
    }
    fn layout_metrics(&self) -> LayoutMetrics {
        let mut layout = LayoutMetrics::for_platform(self.platform);
        layout.group = self.group;
        layout
    }
}

fn spaced_column() -> View {
    Column::new()
        .gap(Space::Group)
        .child(Text::new("first"))
        .child(Text::new("second"))
        .into()
}

fn y_of(batch: &[Mutation], id: WidgetId) -> Option<f32> {
    batch.iter().rev().find_map(|m| match m {
        Mutation::SetFrame { id: i, frame } if *i == id => Some(frame.y),
        _ => None,
    })
}

#[test]
fn new_metrics_after_init_re_theme_the_system_theme_with_set_frame_only() {
    let platform = Platform::current();
    let core = UiCore::new(App::new().window(Window::new("metrics", spaced_column)));
    core.set_metrics(Spaced {
        platform,
        group: 10.0,
    });
    let init = core.init();
    let second = super::panic_safety::widget_with_text(&init, "second");
    let before = y_of(&init, second).expect("laid out");

    core.set_metrics(Spaced {
        platform,
        group: 30.0,
    });
    assert_eq!(core.metrics().layout_metrics().group, 30.0, "the accessor");
    let batch = core.flush();
    assert!(
        batch
            .iter()
            .all(|m| matches!(m, Mutation::SetFrame { .. } | Mutation::SetProp { .. })),
        "nothing created or destroyed: {batch:?}"
    );
    let after = y_of(&batch, second).expect("the second label moved");
    assert_eq!(after - before, 20.0, "{batch:?}");

    // The same metrics again change nothing.
    core.set_metrics(Spaced {
        platform,
        group: 30.0,
    });
    assert!(core.flush().is_empty());
}

#[test]
fn an_app_theme_is_not_replaced_by_new_metrics() {
    let platform = Platform::current();
    let theme = Theme::for_platform(platform);
    let group = theme.space(Space::Group);
    let core = UiCore::new(
        App::new()
            .theme(theme)
            .window(Window::new("metrics", spaced_column)),
    );
    let init = core.init();
    let second = super::panic_safety::widget_with_text(&init, "second");
    let first = super::panic_safety::widget_with_text(&init, "first");
    let gap = y_of(&init, second).unwrap() - y_of(&init, first).unwrap();
    core.set_metrics(Spaced {
        platform,
        group: group + 40.0,
    });
    let batch = core.flush();
    assert_eq!(
        y_of(&batch, second),
        None,
        "the app's theme decides: {batch:?}"
    );
    assert!(gap > 0.0);
}

#[test]
fn the_metrics_accessor_reports_the_default_until_a_backend_sets_its_own() {
    let core = UiCore::new(App::new());
    assert_eq!(core.metrics().body_font(), DefaultMetrics.body_font());
    assert_eq!(
        core.metrics().platform(),
        DefaultMetrics.platform(),
        "DefaultMetrics"
    );
}
