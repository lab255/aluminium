//! Content component tests, each under the three idioms and starting
//! layout tables from `ds-base`.

mod assist;
mod columns;
mod elevation;
mod feedback;
mod form;
mod form_rows;
mod group;
mod list;
mod literals;
mod polish;
mod row_press;
mod table;
mod traces;

use crate::headless::HeadlessUi;
use crate::protocol::{Rect, WidgetId};
use crate::theme::{Idiom, LayoutMetrics, Theme};
use crate::view::View;
use crate::{App, Window};

/// An idiom's name and its test theme.
pub(super) type Idiomatic = (&'static str, fn() -> Theme);

/// A theme for each idiom: the headless default's tokens (`Theme::macos()`,
/// whatever the host) with that platform's layout table and conventions.
pub(super) const IDIOMS: [Idiomatic; 3] =
    [("macos", macos), ("windows", windows), ("gnome", gnome)];

pub(super) fn macos() -> Theme {
    Theme::macos()
        .with_layout(LayoutMetrics::macos())
        .with_idiom(Idiom::macos())
}

pub(super) fn windows() -> Theme {
    Theme::macos()
        .with_layout(LayoutMetrics::windows())
        .with_idiom(Idiom::windows())
}

pub(super) fn gnome() -> Theme {
    Theme::macos()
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

/// The visible group surfaces of a form: its sections' (rows joined in
/// one group) and its rows' cards (rows apart), in creation order.
pub(super) fn group_surfaces(ui: &HeadlessUi) -> Vec<WidgetId> {
    let mut ids = tagged(ui, crate::components::content::tags::FORM_GROUP);
    ids.extend(tagged(ui, crate::components::content::tags::FORM_CARD));
    ids.sort_by_key(|id| ui.widgets[id].order);
    ids
}

/// The visible widgets tagged `tag`, in creation order.
pub(super) fn tagged(ui: &HeadlessUi, tag: &str) -> Vec<WidgetId> {
    let mut hits: Vec<(u64, WidgetId)> = ui
        .widgets
        .iter()
        .filter(|(id, _)| ui.core().polish_tag(**id) == Some(tag) && !ui.is_hidden(**id))
        .map(|(id, w)| (w.order, *id))
        .collect();
    hits.sort();
    hits.into_iter().map(|(_, id)| id).collect()
}

/// The window-relative frame of the visible widget showing `text` (a
/// form keeps each label in both presenters' places, one of them hidden).
pub(super) fn frame_of(ui: &HeadlessUi, text: &str) -> Rect {
    ui.absolute_frame(visible_text(ui, text))
}

/// The left and right visible edges of a widget: its frame less its
/// kind's alignment insets (a label's text is 2pt inside its frame under
/// the default metrics).
pub(super) fn visible_edges(ui: &HeadlessUi, id: WidgetId) -> (f32, f32) {
    use crate::metrics::{DefaultMetrics, PlatformMetrics};
    let i = DefaultMetrics
        .control_metrics(ui.widget(id).kind, crate::protocol::ControlSize::Regular)
        .alignment_insets;
    let f = ui.absolute_frame(id);
    (f.x + i.left, f.x + f.width - i.right)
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

/// `theme` with each of `tokens` set to a colour of its own, and that
/// colour by token: a test that expects one token then fails when the code
/// paints another, which two tokens that happen to share a colour in a
/// stock theme would hide.
pub(super) fn distinct(
    mut theme: Theme,
    tokens: &[crate::theme::ColorToken],
) -> (
    Theme,
    impl Fn(crate::theme::ColorToken) -> crate::protocol::Rgba,
) {
    let colour = |i: usize| crate::protocol::Rgba::rgb(10 + i as u8 * 7, 200 - i as u8 * 5, 3);
    for (i, token) in tokens.iter().enumerate() {
        theme = theme.with_color(*token, crate::theme::Color::Rgba(colour(i)));
    }
    let tokens = tokens.to_vec();
    (theme, move |token| {
        let i = tokens
            .iter()
            .position(|t| *t == token)
            .expect("a distinct token");
        colour(i)
    })
}
