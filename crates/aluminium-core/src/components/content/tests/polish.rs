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
///   overlapping horizontally: the vertical gap between them, unless a
///   divider lies between them (the gap is two rows' insets).
/// - Consecutive tagged native siblings side by side: the horizontal gap,
///   unless the second is pinned at its tagged container's trailing inset
///   (a grouped row's control), where the gap is the line's slack.
/// - A tagged widget inside a tagged container that draws (a background
///   or a border): its leading or its trailing inset, or its gap after a
///   form row's icon.
///
/// Gaps and insets are measured between visible edges ([`visible`]).
pub(super) fn spacing_on_scale(ui: &HeadlessUi, theme: &Theme) -> Result<(), String> {
    let scale = scale(theme);
    let tagged = all_tagged(ui);
    let mut failures = Vec::new();
    // Group by native parent, in native order.
    let mut parents: Vec<NativeParent> = tagged.iter().map(|id| ui.widgets[id].parent).collect();
    parents.dedup();
    for parent in parents {
        // A row's icon shares its label's line, whose gaps are the ones
        // chosen; `form_rows` measures the icon's own.
        let icons = super::tagged(ui, tags::FORM_ICON);
        let siblings: Vec<WidgetId> = ui
            .native_children(parent)
            .into_iter()
            .filter(|id| tagged.contains(id) && !icons.contains(id))
            .collect();
        // Backdrops (group surfaces and cards) lie behind the rows. From a
        // widget on one backdrop to the next backdrop is that backdrop's
        // inset (checked below) and the gap between the two backdrops
        // (checked as a pair of its own), not a gap of its own.
        let backdrop = |id: WidgetId| ui.widgets[&id].chrome.backdrop;
        let backdrops: Vec<WidgetId> = siblings
            .iter()
            .copied()
            .filter(|id| backdrop(*id))
            .collect();
        let pairs: Vec<[WidgetId; 2]> = siblings
            .windows(2)
            .filter(|p| {
                !(backdrop(p[1])
                    && enclosing(ui, &tagged, p[0]).is_some_and(|c| backdrop(c) && c != p[1]))
            })
            // Two backdrops are adjacent when nothing in front lies
            // between them (a section header separates two sections).
            .chain(backdrops.windows(2).filter(|p| {
                let (top, bottom) = {
                    let (a, b) = (ui.absolute_frame(p[0]), ui.absolute_frame(p[1]));
                    (a.y + a.height, b.y)
                };
                !siblings.iter().any(|id| {
                    let f = ui.absolute_frame(*id);
                    !backdrop(*id) && f.y >= top - EPSILON && f.y + f.height <= bottom + EPSILON
                })
            }))
            .map(|p| [p[0], p[1]])
            .collect();
        // A widget pinned at its tagged container's trailing inset: the
        // space before it is the line's slack, not a gap anyone chose.
        let pinned_trailing = |id: WidgetId| {
            enclosing(ui, &tagged, id).is_some_and(|c| {
                let (f, outer) = (ui.absolute_frame(id), ui.absolute_frame(c));
                on_scale((outer.x + outer.width) - (f.x + f.width), &scale)
            })
        };
        // A divider between two rows: from a widget on one row to one on
        // the next is the rows' insets either side of it, not a gap of
        // its own.
        let divided = |a: crate::protocol::Rect, b: crate::protocol::Rect| {
            ui.widgets.iter().any(|(id, w)| {
                let d = ui.absolute_frame(*id);
                w.kind == crate::protocol::WidgetKind::Divider
                    && !ui.is_hidden(*id)
                    && d.y >= a.y + a.height - EPSILON
                    && d.y + d.height <= b.y + EPSILON
                    && d.x < a.x + a.width
                    && a.x < d.x + d.width
            })
        };
        for pair in &pairs {
            let (a, b) = (visible(ui, pair[0]), visible(ui, pair[1]));
            let below = b.y >= a.y + a.height - EPSILON && !divided(a, b);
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
    }
    // Insets count only inside a container that draws (a background or a
    // border): a bare surface (a stacked or label-column section) has no
    // edge to be inset from.
    let draws = |c: WidgetId| {
        let w = &ui.widgets[&c];
        w.border_width > 0.0 || w.background.is_some_and(|b| b.a > 0)
    };
    let icons: Vec<Rect> = super::tagged(ui, tags::FORM_ICON)
        .into_iter()
        .map(|id| ui.absolute_frame(id))
        .collect();
    for id in &tagged {
        let Some(container) = enclosing(ui, &tagged, *id).filter(|c| draws(*c)) else {
            continue;
        };
        let (f, outer) = (visible(ui, *id), visible(ui, container));
        let leading = f.x - outer.x;
        let trailing = (outer.x + outer.width) - (f.x + f.width);
        // Beside a row's icon (its own, or one whose column its section
        // keeps for every row), the leading inset is the icon's and this
        // is the gap after it. Another section's icon keeps no room here.
        let section = section_around(ui, container, theme.layout.row_gap);
        let beside_icon = icons
            .iter()
            .filter(|i| {
                // Within it both ways: sections can be side by side.
                i.x >= section.x
                    && i.x + i.width <= section.x + section.width
                    && i.y >= section.y
                    && i.y + i.height <= section.y + section.height
            })
            .any(|i| on_scale(f.x - (i.x + i.width), &scale));
        if !beside_icon && !on_scale(leading, &scale) && !on_scale(trailing, &scale) {
            failures.push(format!(
                "insets {leading} / {trailing} of {} in {}",
                describe(ui, *id),
                describe(ui, container)
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

/// A widget's visible part in window coordinates: its frame less its
/// kind's alignment insets under the default metrics (a label's text is
/// inside its frame). Gaps and insets are measured between these.
fn visible(ui: &HeadlessUi, id: WidgetId) -> crate::protocol::Rect {
    use crate::metrics::{DefaultMetrics, PlatformMetrics};
    let i = DefaultMetrics
        .control_metrics(ui.widgets[&id].kind, crate::protocol::ControlSize::Regular)
        .alignment_insets;
    let f = ui.absolute_frame(id);
    crate::protocol::Rect::new(
        f.x + i.left,
        f.y + i.top,
        f.width - i.left - i.right,
        f.height - i.top - i.bottom,
    )
}

/// The tagged container `id` is drawn in: its native parent if that is a
/// tagged surface, else the innermost tagged surface behind it (a form
/// section's group surface lies behind its rows rather than holding them).
fn enclosing(ui: &HeadlessUi, tagged: &[WidgetId], id: WidgetId) -> Option<WidgetId> {
    if let NativeParent::SurfaceContent(c) | NativeParent::ScrollContent(c) = ui.widgets[&id].parent
    {
        if tagged.contains(&c) {
            return Some(c);
        }
    }
    let f = ui.absolute_frame(id);
    tagged
        .iter()
        .copied()
        .filter(|c| *c != id && ui.widgets[c].kind == WidgetKind::Surface)
        .filter(|c| ui.widgets[c].order < ui.widgets[&id].order)
        .map(|c| (c, ui.absolute_frame(c)))
        .filter(|(_, g)| {
            f.x >= g.x - EPSILON
                && f.y >= g.y - EPSILON
                && f.x + f.width <= g.x + g.width + EPSILON
                && f.y + f.height <= g.y + g.height + EPSILON
        })
        .min_by(|(_, a), (_, b)| (a.width * a.height).total_cmp(&(b.width * b.height)))
        .map(|(c, _)| c)
}

/// The part of the window a form section's rows take, given the surface one
/// of them is on: its group, or in a design that gives each row a card, the
/// cards that follow each other a row gap apart.
fn section_around(ui: &HeadlessUi, container: WidgetId, row_gap: f32) -> Rect {
    let mut section = ui.absolute_frame(container);
    let cards: Vec<Rect> = super::tagged(ui, tags::FORM_CARD)
        .into_iter()
        .map(|id| ui.absolute_frame(id))
        .filter(|c| c.x == section.x && c.width == section.width)
        .collect();
    if ui.core().polish_tag(container) != Some(tags::FORM_CARD) {
        return section;
    }
    // In order, so one pass each way finds them all.
    let by_y = |a: &&Rect, b: &&Rect| a.y.total_cmp(&b.y);
    let mut down: Vec<&Rect> = cards.iter().collect();
    down.sort_by(by_y);
    for c in down.iter().filter(|c| c.y > section.y).collect::<Vec<_>>() {
        if c.y - (section.y + section.height) <= row_gap + EPSILON {
            section.height = c.y + c.height - section.y;
        }
    }
    for c in down
        .iter()
        .rev()
        .filter(|c| c.y < section.y)
        .collect::<Vec<_>>()
    {
        if section.y - (c.y + c.height) <= row_gap + EPSILON {
            section.height += section.y - c.y;
            section.y = c.y;
        }
    }
    section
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
/// so do the controls; in a label column, the form's labels share an edge
/// and all its controls one leading edge after them.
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
            // The group surface behind the widget (sections' surfaces lie
            // behind their rows rather than holding them).
            let groups: Vec<Rect> = super::group_surfaces(ui)
                .into_iter()
                .map(|g| ui.absolute_frame(g))
                .collect();
            let group_of = |id: WidgetId| -> Rect {
                let f = ui.absolute_frame(id);
                groups
                    .iter()
                    .copied()
                    .find(|g| {
                        f.x >= g.x
                            && f.y >= g.y
                            && f.x + f.width <= g.x + g.width
                            && f.y + f.height <= g.y + g.height
                    })
                    .unwrap_or_else(|| panic!("{} is not on a group surface", describe(ui, id)))
            };
            edges(&labels, &|id| ui.absolute_frame(id).x - group_of(id).x)?;
            edges(&controls, &|id| {
                let g = group_of(id);
                (g.x + g.width) - super::visible_edges(ui, id).1
            })?;
        }
        FormLayout::Stacked => {
            // Visible edges, as the testkit's check compares them: a
            // label's text is inside its frame.
            let visible = |id: WidgetId| super::visible_edges(ui, id).0;
            let label_edge = edges(&labels, &visible)?;
            let control_edge = edges(&controls, &visible)?;
            if (label_edge - control_edge).abs() > EPSILON {
                return Err(format!(
                    "stacked labels at {label_edge}, controls at {control_edge}"
                ));
            }
        }
        FormLayout::Columns => {
            // One label column through the whole form: the labels share an
            // edge (the trailing one, or the leading one where the idiom
            // puts labels there), and every control starts at one edge
            // after the widest label.
            let trailing = edges(&labels, &|id| {
                let f = ui.absolute_frame(id);
                f.x + f.width
            });
            let leading = edges(&labels, &|id| ui.absolute_frame(id).x);
            if let (Err(t), Err(l)) = (&trailing, &leading) {
                return Err(format!("labels share no edge: {t}; {l}"));
            }
            let label_end = labels
                .iter()
                .map(|id| {
                    let f = ui.absolute_frame(*id);
                    f.x + f.width
                })
                .fold(f32::MIN, f32::max);
            let control_edge = edges(&controls, &|id| ui.absolute_frame(id).x)?;
            if control_edge <= label_end {
                return Err(format!(
                    "label column ends at {label_end}, controls start at {control_edge}"
                ));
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

/// A label out of line by an icon's room fails `spacing_on_scale` in a
/// section without icons, whatever icons another section of the form has:
/// only the section that reserves the column has the room.
#[test]
fn another_sections_icon_excuses_no_inset() {
    use crate::components::content::{Field, Form, Section};
    use crate::protocol::Icon;
    use crate::view::TextInput;
    for (name, theme) in super::IDIOMS {
        let t = theme();
        let mut ui = run(t.clone(), 480.0, 600.0, || {
            Form::new()
                .style(crate::theme::FormStyle::Grouped)
                .section(
                    Section::new("With")
                        .field(Field::new("Name", TextInput::new).icon(Icon::User))
                        .field(Field::new("Email", TextInput::new)),
                )
                .section(Section::new("Without").field(Field::new("Phone", TextInput::new)))
                .into()
        });
        spacing_on_scale(&ui, &t).unwrap_or_else(|e| panic!("{name}: {e}"));
        let x = |ui: &HeadlessUi, text| ui.absolute_frame(super::visible_text(ui, text)).x;
        let room = x(&ui, "Name") - x(&ui, "Phone");
        assert_eq!(x(&ui, "Email"), x(&ui, "Name"), "{name}: one column");
        assert!(room > 0.0, "{name}");
        let phone = super::visible_text(&ui, "Phone");
        ui.widgets.get_mut(&phone).unwrap().frame.x += room;
        let error = spacing_on_scale(&ui, &t).expect_err(name);
        assert!(error.contains("insets"), "{name}: {error}");
    }
}

/// Nor does the icon of a section beside this one, at the same height.
#[test]
fn a_neighbouring_sections_icon_excuses_no_inset() {
    use crate::components::content::{Field, Form};
    use crate::protocol::Icon;
    use crate::view::{Row, TextInput};
    for (name, theme) in super::IDIOMS {
        let t = theme();
        let form = |label: &'static str, icon: bool| {
            let field = Field::new(label, TextInput::new);
            Column::new().width(360.0).child(
                Form::new()
                    .style(crate::theme::FormStyle::Grouped)
                    .field(if icon { field.icon(Icon::User) } else { field }),
            )
        };
        let mut ui = run(t.clone(), 800.0, 400.0, move || {
            Row::new()
                .gap(Space::Control)
                .child(form("With", true))
                .child(form("Without", false))
                .into()
        });
        spacing_on_scale(&ui, &t).unwrap_or_else(|e| panic!("{name}: {e}"));
        let icon = ui.absolute_frame(super::tagged(&ui, tags::FORM_ICON)[0]);
        let id = super::visible_text(&ui, "Without");
        let (text, group) = (visible(&ui, id), {
            let groups = super::group_surfaces(&ui);
            ui.absolute_frame(groups[1])
        });
        let scale = scale(&t);
        // The icon at its own section's trailing edge, near this one.
        let icon_id = super::tagged(&ui, tags::FORM_ICON)[0];
        let gap = t.space(Space::Control) + 3.0; // off the scale
        ui.widgets.get_mut(&icon_id).unwrap().frame.x += group.x - gap - icon.width - icon.x;
        let icon = ui.absolute_frame(super::tagged(&ui, tags::FORM_ICON)[0]);
        // This label out of line, off the scale from its group but on it
        // from the neighbour's icon.
        let dx = (1..40)
            .map(|dx| dx as f32)
            .find(|dx| {
                let x = text.x + dx;
                on_scale(x - (icon.x + icon.width), &scale) && !on_scale(x - group.x, &scale)
            })
            .expect("a place the neighbour's icon would excuse");
        ui.widgets.get_mut(&id).unwrap().frame.x += dx;
        let error = spacing_on_scale(&ui, &t).expect_err(name);
        // (The icon's own row is out of line too, without its icon.)
        let this = error
            .lines()
            .any(|l| l.contains("insets") && l.contains("Without"));
        assert!(this, "{name}: {error}");
    }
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
