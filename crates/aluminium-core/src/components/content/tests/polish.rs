//! Local copies of the `polish` assertions this phase is judged by
//! (`DESIGN_SYSTEM.md` §9.1), until WS-7 Phase C adds them to the test
//! kit. They read the widgets the components tag (see `tags`), so they
//! work on any backend's tree; here they run on the headless one.
//!
//! Each returns `Err` with the offending widgets, so the tests below can
//! also check that an injected defect fails.

use super::tagged;
use crate::components::content::tags;
use crate::headless::HeadlessUi;
use crate::protocol::WidgetKind;
use crate::protocol::{HeuristicMeasurer, NativeParent, Rect, TextMeasurer, TextStyle, WidgetId};
use crate::style::DEFAULT_FONT_SIZE;
use crate::theme::{Space, Theme};

const EPSILON: f32 = 0.01;

/// The spacing values on the theme's scale: every semantic space, every
/// scale step, and zero.
fn scale(theme: &Theme) -> Vec<f32> {
    let mut values: Vec<f32> = Space::ALL.iter().map(|s| theme.space(*s)).collect();
    values.push(0.0);
    values
}

fn on_scale(value: f32, scale: &[f32]) -> bool {
    scale.iter().any(|s| (s - value).abs() < EPSILON)
}

/// Every widget carrying any content-component tag, visible, by id.
fn all_tagged(ui: &HeadlessUi) -> Vec<WidgetId> {
    let mut ids: Vec<(u64, WidgetId)> = ui
        .widgets
        .iter()
        .filter(|(id, _)| {
            !ui.is_hidden(**id)
                && ui
                    .core()
                    .polish_tag(**id)
                    .is_some_and(|t| t.contains('.') || t == tags::GROUP || t == tags::LIST)
        })
        .map(|(id, w)| (w.order, *id))
        .collect();
    ids.sort();
    ids.into_iter().map(|(_, id)| id).collect()
}

/// `spacing_on_scale`: every gap between adjacent tagged frames is on the
/// theme's scale.
///
/// - Consecutive tagged native siblings, one below the other and
///   overlapping horizontally: the vertical gap between them.
/// - Consecutive tagged native siblings side by side: the horizontal gap,
///   unless the second is pinned at its tagged container's trailing inset
///   (a grouped row's control), where the gap is the line's slack.
/// - A tagged widget inside a tagged container that draws (a background
///   or a border): its leading or its trailing inset.
pub(super) fn spacing_on_scale(ui: &HeadlessUi, theme: &Theme) -> Result<(), String> {
    let scale = scale(theme);
    let tagged = all_tagged(ui);
    let mut failures = Vec::new();
    // Group by native parent, in native order.
    let mut parents: Vec<NativeParent> = tagged.iter().map(|id| ui.widgets[id].parent).collect();
    parents.dedup();
    for parent in parents {
        let siblings: Vec<WidgetId> = ui
            .native_children(parent)
            .into_iter()
            .filter(|id| tagged.contains(id))
            .collect();
        let container = match parent {
            NativeParent::SurfaceContent(c) | NativeParent::ScrollContent(c) => Some(c),
            _ => None,
        };
        // A widget pinned at its tagged container's trailing inset: the
        // space before it is the line's slack, not a gap anyone chose.
        let pinned_trailing = |id: WidgetId| {
            container.filter(|c| tagged.contains(c)).is_some_and(|c| {
                let (f, outer) = (ui.widgets[&id].frame, ui.widgets[&c].frame);
                on_scale(outer.width - (f.x + f.width), &scale)
            })
        };
        for pair in siblings.windows(2) {
            let (a, b) = (ui.absolute_frame(pair[0]), ui.absolute_frame(pair[1]));
            let below = b.y >= a.y + a.height - EPSILON;
            let overlap_x = b.x < a.x + a.width && a.x < b.x + b.width;
            let beside = b.x >= a.x + a.width - EPSILON;
            let overlap_y = b.y < a.y + a.height && a.y < b.y + b.height;
            let gap = if below && overlap_x {
                Some(b.y - (a.y + a.height))
            } else if beside && overlap_y && !pinned_trailing(pair[1]) {
                Some(b.x - (a.x + a.width))
            } else {
                None
            };
            if let Some(gap) = gap.filter(|g| !on_scale(*g, &scale)) {
                failures.push(format!(
                    "gap {gap} between {} and {}",
                    describe(ui, pair[0]),
                    describe(ui, pair[1])
                ));
            }
        }
        // Insets count only inside a container that draws (a background or
        // a border): a bare surface (a stacked or label-column section) has
        // no edge to be inset from.
        let draws = |c: &WidgetId| {
            let w = &ui.widgets[c];
            w.border_width > 0.0 || w.background.is_some_and(|b| b.a > 0)
        };
        if let Some(container) = container.filter(|c| tagged.contains(c) && draws(c)) {
            let outer = ui.widgets[&container].frame;
            for id in &siblings {
                let f = ui.widgets[id].frame;
                let leading = f.x;
                let trailing = outer.width - (f.x + f.width);
                if !on_scale(leading, &scale) && !on_scale(trailing, &scale) {
                    failures.push(format!(
                        "insets {leading} / {trailing} of {} in {}",
                        describe(ui, *id),
                        describe(ui, container)
                    ));
                }
            }
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

/// How a form lays out its labels, for [`form_columns_align`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum FormLayout {
    Grouped,
    Stacked,
    Columns,
}

impl FormLayout {
    /// The layout `theme` gives a `context` form.
    pub(super) fn of(theme: &Theme, context: crate::theme::FormContext) -> Self {
        match theme.idiom.form_style_for(context) {
            crate::theme::FormStyle::Grouped => FormLayout::Grouped,
            crate::theme::FormStyle::Columns => FormLayout::Columns,
            _ => FormLayout::Stacked,
        }
    }
}

/// `form_columns_align`: in a grouped form, every row's label sits at the
/// same leading inset from its group and every control at the same
/// trailing inset; in a stacked form, the labels share a leading edge and
/// so do the controls; in a label column, each section's labels share a
/// trailing edge, and its controls a leading edge after it.
pub(super) fn form_columns_align(ui: &HeadlessUi, layout: FormLayout) -> Result<(), String> {
    let labels = tagged(ui, tags::FORM_LABEL);
    let controls = tagged(ui, tags::FORM_CONTROL);
    if labels.is_empty() || controls.is_empty() {
        return Err("no tagged labels or controls".into());
    }
    let edges = |ids: &[WidgetId], edge: &dyn Fn(WidgetId) -> f32| -> Result<f32, String> {
        let first = edge(ids[0]);
        for id in ids {
            let e = edge(*id);
            if (e - first).abs() > EPSILON {
                return Err(format!("{} at {e}, expected {first}", describe(ui, *id)));
            }
        }
        Ok(first)
    };
    match layout {
        FormLayout::Grouped => {
            let group_of = |id: WidgetId| -> Rect {
                match ui.widgets[&id].parent {
                    NativeParent::SurfaceContent(group) => ui.absolute_frame(group),
                    _ => panic!("{} is not on a group surface", describe(ui, id)),
                }
            };
            edges(&labels, &|id| ui.absolute_frame(id).x - group_of(id).x)?;
            edges(&controls, &|id| {
                let (f, g) = (ui.absolute_frame(id), group_of(id));
                (g.x + g.width) - (f.x + f.width)
            })?;
        }
        FormLayout::Stacked => {
            let label_edge = edges(&labels, &|id| ui.absolute_frame(id).x)?;
            let control_edge = edges(&controls, &|id| ui.absolute_frame(id).x)?;
            if (label_edge - control_edge).abs() > EPSILON {
                return Err(format!(
                    "stacked labels at {label_edge}, controls at {control_edge}"
                ));
            }
        }
        FormLayout::Columns => {
            // Each section has its label column.
            let mut sections: Vec<NativeParent> =
                labels.iter().map(|id| ui.widgets[id].parent).collect();
            sections.dedup();
            for section in sections {
                let of = |ids: &[WidgetId]| -> Vec<WidgetId> {
                    ids.iter()
                        .copied()
                        .filter(|id| ui.widgets[id].parent == section)
                        .collect()
                };
                let label_edge = edges(&of(&labels), &|id| {
                    let f = ui.absolute_frame(id);
                    f.x + f.width
                })?;
                let control_edge = edges(&of(&controls), &|id| ui.absolute_frame(id).x)?;
                if control_edge <= label_edge {
                    return Err(format!(
                        "label column ends at {label_edge}, controls start at {control_edge}"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// `no_clipped_text`: no visible label's text, measured as layout measures
/// it, is larger than its frame: wider, or (wrapped) taller once wrapped to
/// it or with a word wider than it.
pub(super) fn no_clipped_text(ui: &HeadlessUi) -> Result<(), String> {
    let mut failures = Vec::new();
    for (id, w) in &ui.widgets {
        if w.kind != WidgetKind::Label || ui.is_hidden(*id) || w.text.is_empty() {
            continue;
        }
        let mut style = TextStyle::new(w.font_size.unwrap_or(DEFAULT_FONT_SIZE)).bold(w.bold);
        style.family = w.font_family;
        if let Some(weight) = w.chrome.font_weight {
            style.weight = weight;
        }
        style.line_height = w.chrome.line_height;
        let f = w.frame;
        let fits = if w.wrap {
            let size = HeuristicMeasurer.measure(&w.text, &style, Some(f.width));
            // Wrapping breaks between words, never inside one: every word
            // must fit the width on its own.
            let words_fit = w.text.split_whitespace().all(|word| {
                HeuristicMeasurer.measure(word, &style, None).width <= f.width + EPSILON
            });
            words_fit && size.height <= f.height + EPSILON
        } else {
            let size = HeuristicMeasurer.measure(&w.text, &style, None);
            size.width <= f.width + EPSILON && size.height <= f.height + EPSILON
        };
        if !fits {
            failures.push(format!("{:?} clipped in {f:?}", w.text));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

fn describe(ui: &HeadlessUi, id: WidgetId) -> String {
    let w = &ui.widgets[&id];
    format!(
        "{:?} {:?} {:?}",
        w.kind,
        ui.core().polish_tag(id).unwrap_or(""),
        w.text
    )
}

// ---------------------------------------------------------------------------
// The assertions catch what they are for.

use super::{macos, run};
use crate::components::content::{Field, Form};
use crate::theme::FormStyle;
use crate::view::{Column, Text, TextInput, View};

/// A stacked form whose second label is pushed 2pt off the leading edge
/// fails `form_columns_align`.
#[test]
fn a_misaligned_label_fails_form_columns_align() {
    let ui = run(macos(), 400.0, 300.0, || {
        Column::new()
            .child(
                Form::new()
                    .style(FormStyle::Stacked)
                    .field(Field::new("Name", TextInput::new))
                    .field(Field::new("Email", TextInput::new)),
            )
            .into()
    });
    form_columns_align(&ui, FormLayout::Stacked).expect("aligned as built");
    let mut ui = ui;
    let email = super::visible_text(&ui, "Email");
    ui.widgets.get_mut(&email).unwrap().frame.x += 2.0;
    assert!(form_columns_align(&ui, FormLayout::Stacked).is_err());
}

/// An off-scale gap between tagged siblings fails `spacing_on_scale`.
#[test]
fn an_off_scale_gap_fails_spacing_on_scale() {
    fn tagged_text(text: &str) -> View {
        crate::components::content::slot::tagged(Text::new(text), tags::FORM_HELP).into()
    }
    let theme = macos();
    let on = run(theme.clone(), 300.0, 200.0, || {
        Column::new()
            .gap(Space::Related)
            .child(tagged_text("a"))
            .child(tagged_text("b"))
            .into()
    });
    spacing_on_scale(&on, &theme).expect("Space::Related is on the scale");
    let off = run(theme.clone(), 300.0, 200.0, || {
        // Seven points: no space in any table.
        Column::new()
            .gap(7.0)
            .child(tagged_text("a"))
            .child(tagged_text("b"))
            .into()
    });
    assert!(spacing_on_scale(&off, &theme).is_err());
}

/// A label squeezed below its text width fails `no_clipped_text`.
#[test]
fn a_squeezed_label_fails_no_clipped_text() {
    let mut ui = run(macos(), 300.0, 200.0, || Text::new("Hello, world").into());
    no_clipped_text(&ui).expect("fits as laid out");
    let id = ui.find_by_text("Hello, world").unwrap();
    let style = TextStyle {
        size: DEFAULT_FONT_SIZE,
        ..TextStyle::default()
    };
    let text = HeuristicMeasurer.measure("Hello, world", &style, None);
    ui.widgets.get_mut(&id).unwrap().frame.width = text.width - 1.0;
    assert!(no_clipped_text(&ui).is_err());
}

/// A horizontal off-scale gap between tagged siblings fails
/// `spacing_on_scale`.
#[test]
fn an_off_scale_horizontal_gap_fails_spacing_on_scale() {
    use crate::view::Row;
    let theme = macos();
    let ui = run(theme.clone(), 400.0, 300.0, || {
        // Seven points: no space in any table.
        Row::new()
            .gap(7.0)
            .child(Text::new("a").polish_tag(tags::FORM_LABEL))
            .child(Text::new("b").polish_tag(tags::FORM_CONTROL))
            .into()
    });
    assert!(spacing_on_scale(&ui, &theme).is_err());
}

/// A wrapped word wider than its frame fails `no_clipped_text`, however
/// tall the frame.
#[test]
fn a_word_wider_than_its_wrapped_frame_fails_no_clipped_text() {
    let mut ui = run(macos(), 400.0, 300.0, || {
        Text::new("Component").wrap().into()
    });
    no_clipped_text(&ui).expect("fits as laid out");
    let id = ui.find_by_text("Component").unwrap();
    let frame = &mut ui.widgets.get_mut(&id).unwrap().frame;
    frame.width = 2.0;
    frame.height = 100.0;
    assert!(no_clipped_text(&ui).is_err());
}

/// A label in a label column pushed 2pt off the shared trailing edge
/// fails `form_columns_align`.
#[test]
fn a_misaligned_column_label_fails_form_columns_align() {
    let mut ui = run(macos(), 400.0, 300.0, || {
        Form::new()
            .style(FormStyle::Columns)
            .field(Field::new("Name", TextInput::new))
            .field(Field::new("Email address", TextInput::new))
            .into()
    });
    form_columns_align(&ui, FormLayout::Columns).expect("aligned as built");
    let name = super::visible_text(&ui, "Name");
    ui.widgets.get_mut(&name).unwrap().frame.x -= 2.0;
    assert!(form_columns_align(&ui, FormLayout::Columns).is_err());
}
