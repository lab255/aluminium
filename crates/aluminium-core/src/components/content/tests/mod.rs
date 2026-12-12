//! Content component tests, each under the three idioms and starting
//! layout tables from `ds-base`.

mod feedback;
mod form;
mod list;
mod literals;
mod polish;

use crate::headless::HeadlessUi;
use crate::protocol::{Rect, WidgetId};
use crate::theme::{Idiom, LayoutMetrics, Theme};
use crate::view::View;
use crate::{App, Window};

/// An idiom's name and its test theme.
pub(super) type Idiomatic = (&'static str, fn() -> Theme);

/// A theme for each idiom: the headless default's tokens with that
/// platform's layout table and conventions (the full presets arrive with
/// WS-9 Phase C).
pub(super) const IDIOMS: [Idiomatic; 3] =
    [("macos", macos), ("windows", windows), ("gnome", gnome)];

pub(super) fn macos() -> Theme {
    Theme::system()
        .with_layout(LayoutMetrics::macos())
        .with_idiom(Idiom::macos())
}

pub(super) fn windows() -> Theme {
    Theme::system()
        .with_layout(LayoutMetrics::windows())
        .with_idiom(Idiom::windows())
}

pub(super) fn gnome() -> Theme {
    Theme::system()
        .with_layout(LayoutMetrics::gnome())
        .with_idiom(Idiom::gnome())
}

pub(super) fn run(
    theme: Theme,
    width: f32,
    height: f32,
    view: impl Fn() -> View + 'static,
) -> HeadlessUi {
    HeadlessUi::new(
        App::new()
            .window(Window::new("t", view).size(width, height))
            .theme(theme),
    )
}

/// The visible widgets tagged `tag`, in creation order.
pub(super) fn tagged(ui: &HeadlessUi, tag: &str) -> Vec<WidgetId> {
    let mut hits: Vec<(u64, WidgetId)> = ui
        .widgets
        .iter()
        .filter(|(id, w)| w.a11y_identifier.as_deref() == Some(tag) && !ui.is_hidden(**id))
        .map(|(id, w)| (w.order, *id))
        .collect();
    hits.sort();
    hits.into_iter().map(|(_, id)| id).collect()
}

/// The window-relative frame of the widget showing `text`.
pub(super) fn frame_of(ui: &HeadlessUi, text: &str) -> Rect {
    let id = ui
        .find_by_text(text)
        .unwrap_or_else(|| panic!("no widget shows {text:?}"));
    ui.absolute_frame(id)
}

/// The visible widget showing `text` (hidden duplicates are skipped).
pub(super) fn visible_text(ui: &HeadlessUi, text: &str) -> WidgetId {
    let mut hits: Vec<(u64, WidgetId)> = ui
        .widgets
        .iter()
        .filter(|(id, w)| w.text == text && !ui.is_hidden(**id))
        .map(|(id, w)| (w.order, *id))
        .collect();
    hits.sort();
    hits.first()
        .unwrap_or_else(|| panic!("no visible widget shows {text:?}"))
        .1
}
