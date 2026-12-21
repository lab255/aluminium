//! `Form`, `Section`, `Field`, `LabeledContent` and `Group`.

use super::polish::{form_columns_align, no_clipped_text, spacing_on_scale, FormLayout};
use super::{frame_of, gnome, group_surfaces, macos, run, tagged, visible_text, windows, IDIOMS};
use crate::components::content::{tags, Field, Form, Group, LabeledContent, Section};
use crate::components::Page;
use crate::headless::HeadlessUi;
use crate::protocol::WidgetKind;
use crate::reactive::{signal, Signal};
use crate::theme::{FormContext, FormStyle, Theme};
use crate::view::{Column, Select, Text, TextInput, View};
use crate::{App, Window};
use std::rc::Rc;

#[derive(Clone, Copy)]
struct Settings {
    name: Signal<String>,
    size: Signal<usize>,
    launch: Signal<bool>,
    sync: Signal<bool>,
}

impl Settings {
    fn new() -> Self {
        Self {
            name: signal("Notes".to_string()),
            size: signal(1),
            launch: signal(true),
            sync: signal(false),
        }
    }
}

/// The reference form: two sections, a text field with help, a select,
/// and two toggles, one with help, under a footer.
fn reference(s: Settings, context: FormContext) -> Form {
    Form::new()
        .context(context)
        .section(
            Section::new("Library")
                .field(
                    Field::new("Name", move || TextInput::new().bind(s.name))
                        .help("Shown in the sidebar."),
                )
                .field(Field::new("Text size", move || {
                    Select::new(["Small", "Medium", "Large"]).bind(s.size)
                })),
        )
        .section(
            Section::new("Startup")
                .footer("Syncing keeps notes up to date on every device.")
                .field(
                    Field::toggle("Open at login", s.launch)
                        .help("Start in the background when you sign in."),
                )
                .field(Field::toggle("Sync over mobile data", s.sync)),
        )
}

fn reference_ui(theme: Theme, context: FormContext, s: Settings) -> HeadlessUi {
    run(theme, 560.0, 560.0, move || {
        Page::new().child(reference(s, context)).into()
    })
}

#[test]
fn the_reference_form_passes_the_polish_assertions_under_every_idiom() {
    for (name, theme) in IDIOMS {
        for context in [FormContext::Page, FormContext::Dialog] {
            let theme = theme();
            let ui = reference_ui(theme.clone(), context, Settings::new());
            let layout = FormLayout::of(&theme, context);
            let what = format!("{name} {context:?} ({layout:?})");
            assert_eq!(tagged(&ui, tags::FORM_LABEL).len(), 4, "{what}");
            assert_eq!(tagged(&ui, tags::FORM_CONTROL).len(), 4, "{what}");
            form_columns_align(&ui, layout).unwrap_or_else(|e| panic!("{what}: {e}"));
            spacing_on_scale(&ui, &theme).unwrap_or_else(|e| panic!("{what}: {e}"));
            no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
        }
    }
}

#[test]
fn automatic_follows_the_idiom_for_pages_and_dialogs() {
    // D5: grouped on every page; a label column in macOS dialogs, stacked
    // in Windows dialogs, grouped in GNOME's.
    use FormLayout::{Columns, Grouped, Stacked};
    let cases = [
        (macos(), FormContext::Page, Grouped),
        (macos(), FormContext::Dialog, Columns),
        (windows(), FormContext::Page, Grouped),
        (windows(), FormContext::Dialog, Stacked),
        (gnome(), FormContext::Page, Grouped),
        (gnome(), FormContext::Dialog, Grouped),
    ];
    for (theme, context, expect) in cases {
        let what = format!("{:?} {context:?}", theme.idiom.platform);
        let ui = reference_ui(theme, context, Settings::new());
        // Windows settings cards: one per row (four), else one per section.
        let cards = what == "Windows Page";
        let groups = if cards {
            tagged(&ui, tags::FORM_CARD)
        } else {
            tagged(&ui, tags::FORM_GROUP)
        };
        assert_eq!(groups.len(), if cards { 4 } else { 2 }, "{what}");
        let group = &ui.widgets[&groups[0]];
        // Only a grouped section paints its surface.
        assert_eq!(group.corner_radius > 0.0, expect == Grouped, "{what}");
        assert_eq!(group.border_width > 0.0, expect == Grouped, "{what}");
        let label = frame_of(&ui, "Name");
        let control = ui.absolute_frame(tagged(&ui, tags::FORM_CONTROL)[0]);
        if expect == Stacked {
            assert!(control.y >= label.y + label.height, "{what}: above");
        } else {
            assert!(control.x > label.x + label.width, "{what}: beside");
        }
        form_columns_align(&ui, expect).unwrap_or_else(|e| panic!("{what}: {e}"));
    }
}

#[test]
fn grouped_rows_use_the_row_insets_and_row_height() {
    for (name, theme) in IDIOMS {
        let theme = theme();
        let layout = theme.layout;
        let min_height = match theme.idiom.platform {
            // docs/design/WAVE4B.md: System Settings, SettingsCard, AdwActionRow.
            crate::theme::Platform::MacOS => 36.0,
            crate::theme::Platform::Windows => 68.0,
            _ => 50.0,
        };
        let cards = theme.idiom.platform == crate::theme::Platform::Windows;
        let ui = reference_ui(theme, FormContext::Page, Settings::new());
        let group = ui.absolute_frame(group_surfaces(&ui)[0]);
        // The label's text, not its frame, at the row inset.
        let label = frame_of(&ui, "Name");
        let text = text_edges(&ui, "Name").0;
        assert_eq!(text - group.x, layout.row_inset_horizontal, "{name}");
        // The line's top: the label centres on its control, so whichever
        // of the two is taller.
        let input = ui.absolute_frame(ui.only(WidgetKind::TextInput));
        let top = label.y.min(input.y);
        if cards {
            // A card taller than its content centres it.
            assert!(top - group.y >= layout.row_inset_vertical, "{name}");
        } else {
            assert_eq!(top - group.y, layout.row_inset_vertical, "{name}");
        }
        let select = ui.absolute_frame(ui.only(WidgetKind::Select));
        assert_eq!(
            group.x + group.width - (select.x + select.width),
            layout.row_inset_horizontal,
            "{name}: trailing"
        );
        // The second row starts after a divider; every row is at least the
        // idiom's row height.
        let divider = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Divider)
            .count();
        assert_eq!(divider, 2, "{name}: one between each pair of rows");
        if cards {
            // Separate cards, each at least the row height, `row_gap` (4)
            // apart within a section, with no divider showing.
            let visible_dividers = ui
                .widgets
                .iter()
                .filter(|(id, w)| w.kind == WidgetKind::Divider && !ui.is_hidden(**id))
                .count();
            assert_eq!(visible_dividers, 0, "{name}");
            let frames: Vec<_> = tagged(&ui, tags::FORM_CARD)
                .into_iter()
                .map(|id| ui.absolute_frame(id))
                .collect();
            assert_eq!(frames.len(), 4, "{name}: a card per row");
            for f in &frames {
                assert!(f.height >= min_height - 0.01, "{name}: row height");
            }
            assert_eq!(
                frames[1].y - (frames[0].y + frames[0].height),
                4.0,
                "{name}: gap"
            );
            let size = frame_of(&ui, "Text size");
            let card = frames
                .iter()
                .find(|f| f.y <= size.y && size.y < f.y + f.height)
                .expect("on a card");
            assert!(
                size.y >= card.y + layout.row_inset_vertical - 0.01,
                "{name}"
            );
            continue;
        }
        // The last row runs from the divider above it to the group's end.
        let divider = ui
            .widgets
            .iter()
            .filter(|(id, w)| w.kind == WidgetKind::Divider && !ui.is_hidden(**id))
            .map(|(id, _)| ui.absolute_frame(*id))
            .filter(|f| f.y < group.y + group.height)
            .fold(f32::MIN, |top, f| top.max(f.y + f.height));
        let row_top = divider;
        let row_bottom = group.y + group.height;
        let size = frame_of(&ui, "Text size");
        assert!(
            size.y >= row_top + layout.row_inset_vertical - 0.01,
            "{name}: the top inset"
        );
        assert!(
            row_bottom - row_top >= min_height - 0.01,
            "{name}: row height"
        );
    }
}

#[test]
fn stacked_labels_sit_a_related_space_above_their_controls() {
    for (name, theme) in IDIOMS {
        let theme = theme();
        let related = theme.layout.related;
        let ui = run(theme, 400.0, 400.0, || {
            Form::new()
                .style(FormStyle::Stacked)
                .field(Field::new("Name", TextInput::new).help("Your full name."))
                .into()
        });
        let label = frame_of(&ui, "Name");
        let input = ui.absolute_frame(ui.only(WidgetKind::TextInput));
        let help = frame_of(&ui, "Your full name.");
        assert_eq!(input.y - (label.y + label.height), related, "{name}");
        assert_eq!(help.y - (input.y + input.height), related, "{name}");
        assert_eq!(input.width, 400.0, "{name}: the control spans the form");
    }
}

#[test]
fn every_control_is_labelled_by_its_field_and_described_by_its_help() {
    for (name, theme) in IDIOMS {
        for context in [FormContext::Page, FormContext::Dialog] {
            let ui = reference_ui(theme(), context, Settings::new());
            let tree = ui.a11y_tree();
            for line in [
                r#"text-field "Name" value="Notes" help="Shown in the sidebar.""#,
                r#"pop-up-button "Text size" selected="Medium""#,
                r#"switch "Open at login" checked help="Start in the background when you sign in.""#,
                r#"switch "Sync over mobile data""#,
            ] {
                assert!(
                    tree.lines().any(|l| l.trim() == line),
                    "{name} {context:?}: no line {line}\n{tree}"
                );
            }
            assert!(ui.unlabeled_interactive().is_empty(), "{name}");
            // Hidden duplicates never reach assistive technology: each label
            // appears once.
            assert_eq!(tree.matches(r#"text "Name""#).count(), 1, "{name}\n{tree}");
        }
    }
}

#[test]
fn an_error_shows_while_set_and_is_read_before_the_help() {
    let error = signal(None::<String>);
    for (name, theme) in IDIOMS {
        for style in [FormStyle::Grouped, FormStyle::Stacked] {
            error.set(None);
            let mut ui = run(theme(), 400.0, 300.0, move || {
                let field = Field::new("Email", TextInput::new).help("We never share it.");
                // The plain-data prop (a signal) in one presenter, the
                // closure adapter in the other.
                let field = if style == FormStyle::Grouped {
                    field.error(error)
                } else {
                    field.error_with(move || error.get())
                };
                Form::new().style(style).field(field).into()
            });
            let what = format!("{name} {style:?}");
            let input = ui.only(WidgetKind::TextInput);
            assert!(tagged(&ui, tags::FORM_ERROR).is_empty(), "{what}");
            assert_eq!(
                ui.widgets[&input].a11y_help.as_deref(),
                Some("We never share it."),
                "{what}"
            );
            let before = ui.absolute_frame(input);
            error.set(Some("Enter an address like name@example.com.".to_string()));
            ui.flush();
            assert_eq!(tagged(&ui, tags::FORM_ERROR).len(), 1, "{what}");
            assert_eq!(
                ui.widgets[&input].a11y_help.as_deref(),
                Some("Enter an address like name@example.com. We never share it."),
                "{what}"
            );
            assert_eq!(ui.absolute_frame(input).x, before.x, "{what}: no jump");
            no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
        }
    }
}

#[test]
fn an_explicit_accessible_name_or_test_id_wins() {
    let ui = run(macos(), 400.0, 300.0, || {
        Form::new()
            .field(Field::new("Name", || {
                TextInput::new()
                    .a11y_label("Full name")
                    .test_id("name-field")
            }))
            .into()
    });
    let input = &ui.widgets[&ui.only(WidgetKind::TextInput)];
    assert_eq!(input.a11y_label.as_deref(), Some("Full name"));
    assert_eq!(input.a11y_identifier.as_deref(), Some("name-field"));
}

#[test]
fn a_required_field_marks_its_label_but_not_its_accessible_name() {
    let ui = run(macos(), 400.0, 300.0, || {
        Form::new()
            .field(Field::new("Email", TextInput::new).required(true))
            .field(Field::new("Name", TextInput::new))
            .into()
    });
    assert!(ui.find_by_text("Email *").is_some());
    let mut required: Vec<(u64, Option<&str>, bool)> = ui
        .widgets
        .values()
        .filter(|w| w.kind == WidgetKind::TextInput)
        .map(|w| (w.order, w.a11y_label.as_deref(), w.chrome.a11y_required))
        .collect();
    required.sort_by_key(|r| r.0);
    let required: Vec<_> = required.into_iter().map(|(_, l, r)| (l, r)).collect();
    assert_eq!(
        required,
        vec![(Some("Email"), true), (Some("Name"), false)],
        "the control is marked required for assistive technology"
    );
}

#[test]
fn labeled_content_is_not_labelled_for_assistive_technology() {
    let ui = run(macos(), 400.0, 300.0, || {
        Form::new()
            .row(LabeledContent::new("Version", || Text::new("1.2")))
            .into()
    });
    let value = &ui.widgets[&ui.find_by_text("1.2").unwrap()];
    assert_eq!(value.a11y_label, None);
    assert!(ui.find_by_text("Version").is_some());
}

/// Switching idiom re-presents the form without losing field values or
/// focus: the controls keep their native widgets.
#[test]
fn switching_idiom_re_presents_without_losing_values_or_focus() {
    let theme = signal(macos());
    let s = Settings::new();
    let mut ui = HeadlessUi::new(
        App::new()
            .window(
                Window::new("t", move || {
                    Page::new().child(reference(s, FormContext::Dialog)).into()
                })
                .size(560.0, 560.0),
            )
            .theme(theme),
    );
    let input = ui.only(WidgetKind::TextInput);
    let select = ui.only(WidgetKind::Select);
    let switches: Vec<_> = tagged(&ui, tags::FORM_CONTROL)
        .into_iter()
        .filter(|id| ui.widgets[id].kind == WidgetKind::Switch)
        .collect();
    ui.focus(input);
    ui.type_text(input, "Notes and more");
    assert_eq!(s.name.get(), "Notes and more");
    let label_beside = |ui: &HeadlessUi| {
        let label = ui.absolute_frame(visible_text(ui, "Name"));
        let input = ui.absolute_frame(input);
        input.x > label.x + label.width
    };
    assert!(label_beside(&ui), "macOS dialogs have a label column");
    for (step, next) in [
        ("gnome", gnome()),
        ("windows", windows()),
        ("macos", macos()),
    ] {
        theme.set(next);
        ui.flush();
        // Same widgets, same values, focus kept.
        assert!(ui.widgets.contains_key(&input), "{step}: input kept");
        assert!(ui.widgets.contains_key(&select), "{step}: select kept");
        for id in &switches {
            assert!(ui.widgets.contains_key(id), "{step}: switch kept");
        }
        assert_eq!(ui.focused(), Some(input), "{step}: focus kept");
        assert_eq!(ui.widgets[&input].text, "Notes and more", "{step}");
        assert_eq!(ui.widgets[&select].selected, 1, "{step}");
        assert_eq!(label_beside(&ui), step != "windows", "{step}: presenter");
        let layout = match step {
            "gnome" => FormLayout::Grouped,
            "windows" => FormLayout::Stacked,
            _ => FormLayout::Columns,
        };
        form_columns_align(&ui, layout).unwrap_or_else(|e| panic!("{step}: {e}"));
    }
    // Typing still reaches the same signal.
    ui.type_text(input, "Notes and more!");
    assert_eq!(s.name.get(), "Notes and more!");
}

#[test]
fn a_theme_change_that_keeps_the_presenter_moves_frames_only() {
    // macOS to Windows pages are both grouped: tokens re-resolve, nothing
    // is rebuilt.
    let theme = signal(macos());
    let s = Settings::new();
    let mut ui = HeadlessUi::new(
        App::new()
            .window(
                Window::new("t", move || {
                    Page::new().child(reference(s, FormContext::Page)).into()
                })
                .size(560.0, 560.0),
            )
            .theme(theme),
    );
    let before: Vec<_> = {
        let mut ids: Vec<_> = ui.widgets.keys().copied().collect();
        ids.sort();
        ids
    };
    theme.set(windows());
    ui.flush();
    let mut after: Vec<_> = ui.widgets.keys().copied().collect();
    after.sort();
    assert_eq!(before, after, "no widget created or destroyed");
    let text = text_edges(&ui, "Name").0;
    let group = ui.absolute_frame(group_surfaces(&ui)[0]);
    assert_eq!(text - group.x, windows().layout.row_inset_horizontal);
}

#[test]
fn form_props_are_plain_data() {
    let form = Form::new()
        .style(FormStyle::Columns)
        .context(FormContext::Dialog);
    assert_eq!(form.props.style, FormStyle::Columns);
    assert_eq!(form.props.context, FormContext::Dialog);
    let field = Field::new("Name", TextInput::new).help("h").required(true);
    assert_eq!(field.props.label, "Name");
    assert_eq!(field.props.help.as_deref(), Some("h"));
    assert!(field.props.required);
    let section = Section::new("S").footer("f");
    assert_eq!(section.props.title.as_deref(), Some("S"));
    assert_eq!(section.props.footer.as_deref(), Some("f"));
    // A label column: labels in a column of their own, controls beside.
    let ui = run(macos(), 400.0, 300.0, || {
        Form::new()
            .style(FormStyle::Columns)
            .field(Field::new("Name", TextInput::new))
            .field(Field::new("Email address", TextInput::new))
            .into()
    });
    form_columns_align(&ui, FormLayout::Columns).unwrap();
}

#[test]
fn a_group_titles_its_content_on_the_group_surface() {
    for (name, theme) in IDIOMS {
        let theme = theme();
        let layout = theme.layout;
        let ui = run(theme.clone(), 400.0, 300.0, || -> View {
            Group::new("Network")
                .child(Text::new("Connected"))
                .child(Text::new("Wi-Fi"))
                .into()
        });
        let title = frame_of(&ui, "Network");
        let surface = ui.absolute_frame(tagged(&ui, tags::GROUP)[0]);
        assert_eq!(
            surface.y - (title.y + title.height),
            layout.section_header,
            "{name}"
        );
        let first = frame_of(&ui, "Connected");
        let second = frame_of(&ui, "Wi-Fi");
        // Its text, not its frame, at the row inset.
        let text = text_edges(&ui, "Connected").0;
        assert_eq!(text - surface.x, layout.row_inset_horizontal, "{name}");
        assert_eq!(first.y - surface.y, layout.row_inset_vertical, "{name}");
        assert_eq!(
            second.y - (first.y + first.height),
            layout.control,
            "{name}"
        );
        let group = &ui.widgets[&tagged(&ui, tags::GROUP)[0]];
        assert_eq!(group.a11y_label.as_deref(), Some("Network"));
        assert_eq!(group.corner_radius, theme.metrics.radius_group, "{name}");
        spacing_on_scale(&ui, &theme).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// WS-9 Phase D: a group and a plain (boxed) list are drawn with the
/// group's own tokens, `RadiusGroup` and `GroupBorder`, not a step of the
/// radius scale and the separator. Fluent's settings card is 4pt; a design
/// kit's group is 1.5× its base radius, which is neither its control
/// (`medium`) nor its large radius, so the kit tells the tokens apart. The
/// border is checked with a `GroupBorder` no theme uses.
#[test]
fn a_group_and_a_boxed_list_use_the_group_radius_and_border() {
    use crate::components::content::{List, ListRow};
    use crate::protocol::Rgba;
    use crate::theme::kit::DesignKit;
    use crate::theme::ColorToken;
    let own = Rgba::rgb(1, 2, 3);
    for (name, mut theme) in [
        ("fluent", Theme::fluent()),
        ("kit", DesignKit::aluminium().build()),
    ] {
        let r = theme.metrics.radius;
        let group_radius = theme.metrics.radius_group;
        if name == "fluent" {
            assert_eq!(group_radius, 4.0);
        } else {
            assert!(
                group_radius != r.medium && group_radius != r.large,
                "the kit's group radius {group_radius} is a radius step ({r:?})"
            );
        }
        theme.colors.set(ColorToken::GroupBorder, own);
        let ui = run(theme, 400.0, 400.0, || -> View {
            crate::view::Column::new()
                .child(Group::new("Network").child(Text::new("Connected")))
                .child(
                    List::new(
                        || vec![1u32, 2],
                        |n| *n,
                        |n| ListRow::new(format!("row {n}")),
                    )
                    .label("Rows"),
                )
                .into()
        });
        for tag in [tags::GROUP, tags::LIST] {
            let w = &ui.widgets[&tagged(&ui, tag)[0]];
            assert_eq!(w.corner_radius, group_radius, "{name} {tag}");
            assert_eq!(w.border_color, Some(own), "{name} {tag}");
        }
    }
}

// ---------------------------------------------------------------------------
// Review regressions (PR #28): each failed before its fix.

/// An uncontrolled text field (no binding) keeps its widget, its text and
/// its focus through every idiom switch: the form never rebuilds its
/// controls.
#[test]
fn an_unbound_text_field_survives_an_idiom_switch() {
    let theme = signal(macos());
    let mut ui = HeadlessUi::new(
        App::new()
            .window(
                Window::new("t", || {
                    Form::new()
                        .context(FormContext::Dialog)
                        .field(Field::new("Name", TextInput::new))
                        .into()
                })
                .size(500.0, 300.0),
            )
            .theme(theme),
    );
    let id = ui.only(WidgetKind::TextInput);
    ui.focus(id);
    ui.type_text(id, "unsaved draft");
    for (step, next) in [
        ("gnome", gnome()),
        ("windows", windows()),
        ("macos", macos()),
    ] {
        theme.set(next);
        ui.flush();
        let now = ui.only(WidgetKind::TextInput);
        assert_eq!(
            (now, ui.widgets[&now].text.as_str(), ui.focused()),
            (id, "unsaved draft", Some(id)),
            "{step}"
        );
    }
}

/// A deferred builder before the control (a `Dyn` status line, a scoped
/// decoration) does not take the field's label from it.
#[test]
fn a_deferred_view_before_the_control_does_not_take_its_label() {
    use crate::view::{Column, Dyn};
    let decorations: [fn() -> View; 2] = [
        || Dyn::new(|| Text::new("Status").into()).into(),
        || crate::components::content::form::scoped(|| Text::new("Status").into()),
    ];
    for decoration in decorations {
        let ui = run(macos(), 500.0, 300.0, move || {
            Field::new("Name", move || {
                Column::new().child(decoration()).child(TextInput::new())
            })
            .help("Full name")
            .into()
        });
        let input = &ui.widgets[&ui.only(WidgetKind::TextInput)];
        assert_eq!(
            (input.a11y_label.as_deref(), input.a11y_help.as_deref()),
            (Some("Name"), Some("Full name"))
        );
    }
}

/// A control the field only learns of when a deferred builder runs is
/// still labelled, and a static control after it is not labelled twice.
#[test]
fn a_control_inside_a_deferred_view_is_labelled_when_it_builds() {
    use crate::view::{Column, Dyn};
    let ui = run(macos(), 500.0, 300.0, || {
        Field::new("Name", || Dyn::new(|| TextInput::new().into()))
            .help("Full name")
            .into()
    });
    let input = &ui.widgets[&ui.only(WidgetKind::TextInput)];
    assert_eq!(input.a11y_label.as_deref(), Some("Name"));
    let ui = run(macos(), 500.0, 300.0, || {
        Field::new("Name", || {
            Column::new()
                .child(TextInput::new().test_id("first"))
                .child(Dyn::new(|| TextInput::new().test_id("second").into()))
        })
        .into()
    });
    let label_of = |tag: &str| {
        let (_, w) = ui
            .widgets
            .iter()
            .find(|(_, w)| w.a11y_identifier.as_deref() == Some(tag))
            .unwrap();
        w.a11y_label.clone()
    };
    assert_eq!(label_of("first").as_deref(), Some("Name"));
    assert_eq!(label_of("second"), None);
}

/// In a stacked form a control that is not a text entry keeps its own
/// width.
#[test]
fn a_stacked_button_keeps_its_own_width() {
    for (name, theme) in IDIOMS {
        let ui = run(theme(), 500.0, 300.0, || {
            Form::new()
                .style(FormStyle::Stacked)
                .field(Field::new("Retry", || crate::view::Button::new("Go")))
                .into()
        });
        let f = ui.absolute_frame(ui.only(WidgetKind::Button));
        assert!(f.width < 250.0, "{name}: {f:?}");
    }
}

// ---------------------------------------------------------------------------
// Review round 2 regressions (PR #28): each failed before its fix.

/// A control inside a nested deferred view (`show` around a
/// `ThemeScope`) is labelled again when it is hidden and shown: the
/// disposed subtree gives the label back.
#[test]
fn a_remounted_nested_control_is_labelled_again() {
    let visible = signal(true);
    let mut ui = run(macos(), 400.0, 220.0, move || {
        Field::new("Name", move || {
            crate::view::show(
                move || visible.get(),
                || crate::theme::ThemeScope::new(macos(), TextInput::new()).into(),
            )
        })
        .help("Full name")
        .into()
    });
    let check = |ui: &HeadlessUi, stage: &str| {
        let w = &ui.widgets[&ui.only(WidgetKind::TextInput)];
        assert_eq!(
            (w.a11y_label.as_deref(), w.a11y_help.as_deref()),
            (Some("Name"), Some("Full name")),
            "{stage}"
        );
    };
    check(&ui, "first mount");
    for round in 0..2 {
        visible.set(false);
        ui.flush();
        visible.set(true);
        ui.flush();
        check(&ui, &format!("remount {round}"));
    }
}

/// A long grouped label wraps, so the control beside it keeps a usable
/// width inside the form at every window width.
#[test]
fn a_long_grouped_label_wraps_and_leaves_the_control_room() {
    const LABEL: &str = "Email address to use for account recovery";
    let controls: [fn() -> View; 3] = [
        || TextInput::new().into(),
        || Select::new(["Small", "Medium", "Large"]).into(),
        || crate::view::Switch::new().into(),
    ];
    for (name, theme) in IDIOMS {
        for width in [320.0, 480.0, 800.0] {
            for control in controls {
                let ui = run(theme(), width, 400.0, move || {
                    Form::new()
                        .style(FormStyle::Grouped)
                        .field(Field::new(LABEL, control))
                        .into()
                });
                let what = format!("{name} at {width}");
                let label = frame_of(&ui, LABEL);
                let id = tagged(&ui, tags::FORM_CONTROL)[0];
                let c = ui.absolute_frame(id);
                assert!(c.width >= 40.0, "{what}: control {c:?}");
                assert!(
                    label.x + label.width <= c.x,
                    "{what}: {label:?} overlaps {c:?}"
                );
                assert!(
                    c.x + c.width <= width,
                    "{what}: control {c:?} off the window"
                );
                no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
            }
        }
    }
}

const LONG_LABEL: &str = "Please enter the email address we should use to recover your account";

/// A macOS dialog form with a long label: the label column.
fn long_label_ui(width: f32) -> HeadlessUi {
    run(macos(), width, 400.0, || {
        Page::new()
            .child(
                Form::new()
                    .context(FormContext::Dialog)
                    .field(Field::new(LONG_LABEL, TextInput::new))
                    .field(Field::new("Name", TextInput::new)),
            )
            .into()
    })
}

/// A long label never takes its control's room (#28's rule, in the label
/// column): the column is capped at a share of the form and its labels
/// wrap; each control keeps at least `MIN_CONTROL_WIDTH`, inside the
/// window; and a window too narrow for that stacks the labels.
#[test]
fn a_long_label_wraps_and_leaves_its_control_room() {
    use crate::components::content::form::{LABEL_COLUMN_SHARE, MIN_CONTROL_WIDTH};
    for width in [320.0, 480.0, 800.0] {
        let ui = long_label_ui(width);
        let what = format!("{width}pt");
        no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
        let controls = tagged(&ui, tags::FORM_CONTROL);
        let long = frame_of(&ui, LONG_LABEL);
        let margin = macos().layout.window_margin;
        for c in &controls {
            let f = ui.absolute_frame(*c);
            assert!(
                f.x + f.width <= width - margin + 0.5,
                "{what}: inside the window"
            );
        }
        if width < 400.0 {
            // No room for a label column: labels above their controls.
            form_columns_align(&ui, FormLayout::Stacked).unwrap_or_else(|e| panic!("{what}: {e}"));
            let input = ui.absolute_frame(controls[0]);
            assert!(input.y >= long.y + long.height, "{what}: above");
            continue;
        }
        form_columns_align(&ui, FormLayout::Columns).unwrap_or_else(|e| panic!("{what}: {e}"));
        let form_width = width - 2.0 * margin;
        let (start, end) = text_edges(&ui, LONG_LABEL);
        assert!(
            end - start <= (form_width * LABEL_COLUMN_SHARE).floor() + 0.5,
            "{what}: the label column is capped ({})",
            end - start
        );
        for c in &controls {
            let f = ui.absolute_frame(*c);
            assert!(f.width >= MIN_CONTROL_WIDTH, "{what}: control {}", f.width);
        }
        let name = frame_of(&ui, "Name");
        assert!(long.height > name.height, "{what}: the long label wraps");
    }
}

/// A form re-presents when its window crosses the width a label column
/// needs, and keeps its controls (and their values) while it does.
#[test]
fn a_narrowed_window_stacks_the_label_column_without_rebuilding() {
    let mut ui = long_label_ui(800.0);
    let input = tagged(&ui, tags::FORM_CONTROL)[1];
    ui.type_text(input, "Ada");
    let window = ui.window_of(input);
    ui.resize(window, 320.0, 400.0);
    form_columns_align(&ui, FormLayout::Stacked).expect("stacked");
    assert_eq!(
        tagged(&ui, tags::FORM_CONTROL)[1],
        input,
        "the same control"
    );
    assert_eq!(ui.widgets[&input].text, "Ada");
    ui.resize(window, 800.0, 400.0);
    form_columns_align(&ui, FormLayout::Columns).expect("a label column again");
}

/// The label and its control share their first baseline (§6.4) whatever
/// help the field has: help and errors are in a row of their own under the
/// control, not in what the label aligns with.
#[test]
fn a_label_shares_its_controls_first_baseline_whatever_its_help() {
    use crate::style::Align;
    use crate::view::Row;
    // The offset a baseline-aligned row gives a label beside a text field.
    let row = run(macos(), 480.0, 400.0, || {
        Row::new()
            .align(Align::Baseline)
            .child(Text::new("Email"))
            .child(TextInput::new())
            .into()
    });
    let expected = frame_of(&row, "Email").y - ui_input(&row).y;
    let helps: [Option<&str>; 3] = [
        None,
        Some("Shown in the sidebar."),
        Some(
            "We send a link to this address when you forget your password, \
             and never share it with anyone else for any reason at all.",
        ),
    ];
    for help in helps {
        let ui = run(macos(), 480.0, 400.0, move || {
            let mut field = Field::new("Email", TextInput::new);
            if let Some(help) = help {
                field = field.help(help);
            }
            Page::new()
                .child(Form::new().context(FormContext::Dialog).field(field))
                .into()
        });
        let offset = frame_of(&ui, "Email").y - ui_input(&ui).y;
        assert!(
            (offset - expected).abs() < 0.5,
            "help {help:?}: label {offset} from the control, expected {expected}"
        );
        if let Some(help) = help {
            let (h, input) = (frame_of(&ui, help), ui_input(&ui));
            assert!(
                h.y >= input.y + input.height,
                "the help is under the control"
            );
            // Its text, not its frame, which is 2pt wider on each side.
            let text = text_edges(&ui, help).0;
            assert!((text - input.x).abs() < 0.5, "at the control's edge");
        }
    }
}

/// In a grouped row too the label meets its control's first baseline
/// whatever help it has: the help is in a row under the line, not beside
/// the control with the label, which would lift the label by half the
/// help's height (found by WS-4D on AppKit: "Name" 8 points above).
#[test]
fn a_grouped_label_meets_its_controls_baseline_whatever_its_help() {
    use crate::style::Align;
    use crate::view::Row;
    // Frames are whole points: a fractional baseline offset (a Windows
    // card centres its line on a half point) rounds either way.
    const ROUNDING: f32 = 1.0;
    for (name, theme) in IDIOMS {
        let row = run(theme(), 560.0, 400.0, || {
            Row::new()
                .align(Align::Baseline)
                .child(Text::new("Name"))
                .child(TextInput::new())
                .into()
        });
        let expected = frame_of(&row, "Name").y - ui_input(&row).y;
        for help in [None, Some("Shown in the sidebar.")] {
            let ui = run(theme(), 560.0, 400.0, move || {
                let mut field = Field::new("Name", TextInput::new);
                if let Some(help) = help {
                    field = field.help(help);
                }
                Page::new()
                    .child(
                        Form::new()
                            .style(FormStyle::Grouped)
                            .section(Section::new("Account").field(field)),
                    )
                    .into()
            });
            let (label, input) = (frame_of(&ui, "Name"), ui_input(&ui));
            let offset = label.y - input.y;
            assert!(
                (offset - expected).abs() <= ROUNDING,
                "{name} help {help:?}: label {offset} from the control, expected {expected}"
            );
            if let Some(help) = help {
                let h = frame_of(&ui, help);
                assert!(
                    h.y >= (label.y + label.height).max(input.y + input.height),
                    "{name}: the help is under the line"
                );
                assert!((h.x - label.x).abs() < 0.5, "{name}: at the label's edge");
            }
        }
        // A large field: centring would put the label well off its
        // baseline.
        let big = || TextInput::new().font_size(28.0);
        let row = run(theme(), 560.0, 400.0, move || {
            Row::new()
                .align(Align::Baseline)
                .child(Text::new("Name"))
                .child(big())
                .into()
        });
        let expected = frame_of(&row, "Name").y - ui_input(&row).y;
        let ui = run(theme(), 560.0, 400.0, move || {
            Page::new()
                .child(
                    Form::new()
                        .style(FormStyle::Grouped)
                        .section(Section::new("Account").field(Field::new("Name", big))),
                )
                .into()
        });
        let offset = frame_of(&ui, "Name").y - ui_input(&ui).y;
        assert!(
            (offset - expected).abs() <= ROUNDING,
            "{name}: large field label {offset}, expected {expected}"
        );
        // A pop-up meets the label's baseline too; a switch, which draws
        // no text, centres on it.
        let row = run(theme(), 560.0, 400.0, || {
            Row::new()
                .align(Align::Baseline)
                .child(Text::new("Size"))
                .child(Select::new(["Small", "Large"]))
                .into()
        });
        let select = |ui: &HeadlessUi| ui.absolute_frame(ui.only(WidgetKind::Select));
        let expected = frame_of(&row, "Size").y - select(&row).y;
        let on = signal(false);
        let ui = run(theme(), 560.0, 400.0, move || {
            Page::new()
                .child(
                    Form::new().style(FormStyle::Grouped).section(
                        Section::new("Account")
                            .field(
                                Field::new("Size", || Select::new(["Small", "Large"]))
                                    .help("Shown in the sidebar."),
                            )
                            .field(Field::toggle("Sync", on).help("Over mobile data.")),
                    ),
                )
                .into()
        });
        let offset = frame_of(&ui, "Size").y - select(&ui).y;
        assert!(
            (offset - expected).abs() <= ROUNDING,
            "{name}: select label {offset}, expected {expected}"
        );
        let (label, switch) = (
            frame_of(&ui, "Sync"),
            ui.absolute_frame(ui.only(WidgetKind::Switch)),
        );
        let centre = |r: crate::protocol::Rect| r.y + r.height / 2.0;
        assert!(
            (centre(label) - centre(switch)).abs() <= ROUNDING,
            "{name}: the switch centres on its label"
        );
    }
}

/// The label finds the first baseline of a control with its own font
/// size, not that of an empty spacer beside it.
#[test]
fn a_label_finds_the_baseline_of_a_large_text_input() {
    use crate::style::Align;
    use crate::view::Row;
    let big = || TextInput::new().font_size(28.0);
    let row = run(macos(), 480.0, 400.0, move || {
        Row::new()
            .align(Align::Baseline)
            .child(Text::new("Email"))
            .child(big())
            .into()
    });
    let expected = frame_of(&row, "Email").y - ui_input(&row).y;
    let ui = run(macos(), 480.0, 400.0, move || {
        Page::new()
            .child(
                Form::new()
                    .context(FormContext::Dialog)
                    .field(Field::new("Email", big)),
            )
            .into()
    });
    let offset = frame_of(&ui, "Email").y - ui_input(&ui).y;
    assert!(
        (offset - expected).abs() < 0.5,
        "label {offset} below the control's top, expected {expected}"
    );
}

fn ui_input(ui: &HeadlessUi) -> crate::protocol::Rect {
    ui.absolute_frame(ui.only(WidgetKind::TextInput))
}

/// An idiom whose labels sit at the leading edge keeps them there in the
/// label column.
#[test]
fn the_label_column_follows_the_idioms_label_alignment() {
    use crate::theme::LabelAlignment;
    for (alignment, trailing) in [
        (LabelAlignment::Leading, false),
        (LabelAlignment::Trailing, true),
    ] {
        let mut theme = macos();
        theme.idiom.label_alignment = alignment;
        let ui = run(theme, 560.0, 400.0, || {
            Page::new()
                .child(
                    Form::new()
                        .style(FormStyle::Columns)
                        .field(Field::new("Name", TextInput::new))
                        .field(Field::new("Email address", TextInput::new)),
                )
                .into()
        });
        let (name, email) = (frame_of(&ui, "Name"), frame_of(&ui, "Email address"));
        let (leading, end) = (
            (name.x - email.x).abs() < 0.5,
            (name.x + name.width - (email.x + email.width)).abs() < 0.5,
        );
        assert_eq!((leading, end), (!trailing, trailing), "{alignment:?}");
        form_columns_align(&ui, FormLayout::Columns).unwrap_or_else(|e| panic!("{e}"));
    }
}

/// One control edge through every section, even when a section holds only
/// labelled content (no tagged control).
#[test]
fn every_section_shares_the_label_column() {
    let ui = run(macos(), 560.0, 400.0, || {
        Page::new()
            .child(
                Form::new()
                    .style(FormStyle::Columns)
                    .section(Section::new("Account").field(Field::new("Name", TextInput::new)))
                    .section(
                        Section::new("About")
                            .content(LabeledContent::new("Installed version", || {
                                Text::new("1.2")
                            })),
                    )
                    .section(
                        Section::new("Sync").field(Field::new("Server address", TextInput::new)),
                    ),
            )
            .into()
    });
    form_columns_align(&ui, FormLayout::Columns).unwrap_or_else(|e| panic!("{e}"));
    let value = frame_of(&ui, "1.2");
    let control = ui.absolute_frame(tagged(&ui, tags::FORM_CONTROL)[0]);
    assert!(
        (value.x - control.x).abs() < 3.0,
        "content starts at the control edge"
    );
}

/// A grouped section's surface takes the theme's own `group` style.
#[test]
fn a_grouped_section_takes_the_themes_group_style() {
    let mut theme = macos();
    theme.components.group.rest.radius = Some(crate::theme::Length::Points(13.0));
    theme.components.group.rest.background = Some(crate::theme::Color::Rgba(
        crate::protocol::Rgba::rgb(1, 2, 3),
    ));
    let ui = run(theme, 560.0, 400.0, || {
        Form::new()
            .style(FormStyle::Grouped)
            .section(Section::new("Account").field(Field::new("Name", TextInput::new)))
            .into()
    });
    let group = &ui.widgets[&tagged(&ui, tags::FORM_GROUP)[0]];
    assert_eq!(group.corner_radius, 13.0);
    assert_eq!(group.background, Some(crate::protocol::Rgba::rgb(1, 2, 3)));
}

/// A section's background is emitted as a backdrop (`Prop::Backdrop`,
/// hidden from assistive technology) before its rows among their native
/// siblings, so a backend draws it below them: by sibling order (AppKit,
/// GTK) or by keeping backdrops at the bottom (Win32).
#[test]
fn a_sections_background_is_a_backdrop_before_its_rows() {
    let ui = run(windows(), 560.0, 400.0, || {
        Page::new()
            .child(
                Form::new().style(FormStyle::Grouped).section(
                    Section::new("Account")
                        .field(Field::new("Name", TextInput::new))
                        .field(Field::new("Email", TextInput::new)),
                ),
            )
            .into()
    });
    let group = group_surfaces(&ui)[0];
    let w = &ui.widgets[&group];
    assert!(w.chrome.backdrop, "a backdrop");
    assert!(w.a11y_hidden, "hidden from assistive technology");
    let siblings = ui.native_children(w.parent);
    let at = |id| siblings.iter().position(|s| *s == id).expect("a sibling");
    for control in tagged(&ui, tags::FORM_CONTROL) {
        assert!(
            at(group) < at(control),
            "the backdrop comes before the rows"
        );
    }
}

/// A grouped section with surface roles: on a backend that paints them, the
/// platform's group box (`SurfaceRole::Group`) unless the theme asks for
/// themed controls; the theme's `group` style otherwise.
#[test]
fn a_grouped_section_uses_the_platforms_group_surface_where_the_backend_paints_it() {
    use crate::protocol::SurfaceRole;
    use crate::theme::ControlStyle;
    let form = |style: FormStyle| {
        move || {
            Form::new()
                .style(style)
                .section(Section::new("Account").field(Field::new("Name", TextInput::new)))
                .into()
        }
    };
    let mount = |theme: Theme, style: FormStyle, roles: bool| {
        let mut caps = crate::headless::headless_capabilities();
        caps.surface_roles = roles;
        HeadlessUi::with_capabilities(
            App::new()
                .window(Window::new("t", form(style)).size(560.0, 400.0))
                .theme(theme),
            caps,
        )
    };
    let role = |ui: &HeadlessUi| {
        ui.widgets[&tagged(ui, tags::FORM_GROUP)[0]]
            .chrome
            .surface_role
    };

    let ui = mount(macos(), FormStyle::Grouped, true);
    assert_eq!(role(&ui), Some(SurfaceRole::Group));
    let ui = mount(macos(), FormStyle::Columns, true);
    assert_eq!(role(&ui), None, "not grouped");
    let ui = mount(
        macos().with_control_style(ControlStyle::Themed),
        FormStyle::Grouped,
        true,
    );
    assert_eq!(role(&ui), None, "a themed theme draws its own group");
    assert!(ui.widgets[&tagged(&ui, tags::FORM_GROUP)[0]]
        .background
        .is_some());
    let ui = mount(macos(), FormStyle::Grouped, false);
    assert_eq!(role(&ui), None, "no surface roles");
    assert!(ui.widgets[&tagged(&ui, tags::FORM_GROUP)[0]]
        .background
        .is_some());
}

/// A `Group` is the platform's group box too where the backend paints
/// one (`SurfaceRole::Group`), unless the theme draws its own controls.
#[test]
fn a_group_uses_the_platforms_group_surface_where_the_backend_paints_it() {
    use crate::protocol::SurfaceRole;
    use crate::theme::ControlStyle;
    let mount = |theme: Theme, roles: bool| {
        let mut caps = crate::headless::headless_capabilities();
        caps.surface_roles = roles;
        HeadlessUi::with_capabilities(
            App::new()
                .window(Window::new("t", || {
                    Group::new("Network").child(Text::new("Connected")).into()
                }))
                .theme(theme),
            caps,
        )
    };
    let look = |ui: &HeadlessUi| {
        let w = &ui.widgets[&tagged(ui, tags::GROUP)[0]];
        (w.chrome.surface_role, w.background.is_some())
    };
    let ui = mount(macos(), true);
    assert_eq!(look(&ui).0, Some(SurfaceRole::Group));
    let ui = mount(macos().with_control_style(ControlStyle::Themed), true);
    assert_eq!(look(&ui), (None, true), "themed");
    let ui = mount(macos(), false);
    assert_eq!(look(&ui), (None, true), "no surface roles");
}

/// A checkbox row sits in the control column, its title its own: aligned
/// with the controls above it in a label column, at the label's edge when
/// stacked, leading in a grouped row.
#[test]
fn a_checkbox_row_aligns_to_the_control_column() {
    for (name, theme) in IDIOMS {
        for style in [FormStyle::Columns, FormStyle::Stacked, FormStyle::Grouped] {
            let on = signal(false);
            let ui = run(theme(), 560.0, 400.0, move || {
                Form::new()
                    .style(style)
                    .field(Field::new("Name", TextInput::new))
                    .field(Field::checkbox("Remember me", on))
                    .into()
            });
            let what = format!("{name} {style:?}");
            assert_eq!(
                tagged(&ui, tags::FORM_LABEL).len(),
                1,
                "{what}: no label drawn"
            );
            let input = ui.absolute_frame(ui.only(WidgetKind::TextInput));
            let checkbox_id = ui.only(WidgetKind::Checkbox);
            let checkbox = ui.absolute_frame(checkbox_id);
            assert_eq!(ui.widgets[&checkbox_id].text, "Remember me", "{what}");
            assert_eq!(
                ui.widgets[&checkbox_id]
                    .a11y_label
                    .as_deref()
                    .unwrap_or("Remember me"),
                "Remember me",
                "{what}"
            );
            match style {
                FormStyle::Columns => assert_eq!(checkbox.x, input.x, "{what}"),
                FormStyle::Stacked => {
                    // The label's text, not its frame.
                    let label = text_edges(&ui, "Name").0;
                    assert_eq!(checkbox.x, label, "{what}: at the leading edge");
                }
                _ => {
                    // The label's text, not its frame.
                    let label = text_edges(&ui, "Name").0;
                    assert_eq!(checkbox.x, label, "{what}: at the leading edge");
                }
            }
            assert!(checkbox.y >= input.y + input.height, "{what}: below");
        }
    }
}

#[test]
fn a_grouped_sections_footer_sits_inside_the_group_inset() {
    for (name, theme) in IDIOMS {
        for style in [FormStyle::Grouped, FormStyle::Columns] {
            let theme = theme();
            let inset = theme.layout.row_inset_horizontal;
            let ui = run(theme, 560.0, 560.0, move || {
                let s = Settings::new();
                Page::new()
                    .child(reference(s, FormContext::Page).style(style))
                    .into()
            });
            let footer_id = tagged(&ui, tags::FORM_SECTION_FOOTER)[0];
            let footer = ui.absolute_frame(footer_id);
            // Text edges, not frames.
            let (footer_start, footer_end) = super::visible_edges(&ui, footer_id);
            let label = text_edges(&ui, "Name").0;
            if style == FormStyle::Grouped {
                let group = ui.absolute_frame(group_surfaces(&ui)[0]);
                assert_eq!(
                    footer_start - group.x,
                    inset,
                    "{name}: the footer starts at the row inset"
                );
                assert_eq!(footer_start, label, "{name}: with the rows' text");
                assert!(
                    footer_end <= group.x + group.width - inset + 0.01,
                    "{name}: and wraps inside the trailing inset"
                );
            } else {
                let header = frame_of(&ui, "Library");
                assert_eq!(footer.x, header.x, "{name}: at the form's edge");
            }
        }
    }
}

/// Review of #57 batch 2: a long footer under grouped rows, in a narrow
/// window, wraps inside the group's trailing inset (a short footer never
/// reaches the trailing edge, so it cannot tell).
#[test]
fn a_long_grouped_footer_wraps_inside_the_trailing_inset() {
    for (name, theme) in IDIOMS {
        let theme = theme();
        let inset = theme.layout.row_inset_horizontal;
        let ui = run(theme, 360.0, 600.0, move || {
            let s = Settings::new();
            Page::new()
                .child(
                    Form::new().style(FormStyle::Grouped).section(
                        Section::new("Startup")
                            .footer(
                                "Syncing keeps notes up to date on every device you sign \
                                 in to, over Wi-Fi or mobile data, and resolves edits made \
                                 on two devices at once by keeping both.",
                            )
                            .field(Field::toggle("Open at login", s.launch)),
                    ),
                )
                .into()
        });
        let footer_id = tagged(&ui, tags::FORM_SECTION_FOOTER)[0];
        let footer = ui.absolute_frame(footer_id);
        // Its text, not its frame.
        let (start, end) = super::visible_edges(&ui, footer_id);
        let group = ui.absolute_frame(group_surfaces(&ui)[0]);
        let line = frame_of(&ui, "Open at login").height;
        assert!(footer.height > line * 1.5, "{name}: it wraps");
        assert_eq!(start - group.x, inset, "{name}: the leading inset");
        assert!(
            end <= group.x + group.width - inset + 0.01,
            "{name}: inside the trailing inset: footer {footer:?}, group {group:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Keyed rows, navigable rows and a section's enabled state (WS-11C3, Appliance)

use crate::components::content::NavigableRow;

fn visible_dividers(ui: &HeadlessUi) -> usize {
    ui.widgets
        .iter()
        .filter(|(id, w)| w.kind == WidgetKind::Divider && !ui.is_hidden(**id))
        .count()
}

fn accounts_form(accounts: Signal<Vec<&'static str>>) -> View {
    Page::new()
        .child(
            Form::new()
                .section(
                    Section::new("Accounts")
                        .field(Field::new("Name", TextInput::new))
                        .rows_keyed(
                            move || accounts.get(),
                            |a| *a,
                            |a| {
                                Field::new(format!("Account {a}"), {
                                    let id = format!("account.{a}");
                                    move || TextInput::new().test_id(id.clone())
                                })
                                .into()
                            },
                        ),
                )
                .section(Section::new("Devices").rows_keyed(
                    move || accounts.get(),
                    |a| *a,
                    |a| LabeledContent::new(format!("Device {a}"), || Text::new("on")).into(),
                )),
        )
        .into()
}

/// Keyed rows are the section's rows: grouped and separated like its
/// others, labelled like its fields, and a row whose key stays keeps its
/// control through additions, removals and reorders. A section of keyed
/// rows with none draws no group.
#[test]
fn keyed_rows_keep_their_controls_and_are_grouped_like_the_sections_rows() {
    for (name, theme) in IDIOMS {
        let theme = theme();
        let cards = theme.idiom.platform == crate::theme::Platform::Windows;
        let accounts = signal(vec!["a", "b"]);
        let mut ui = run(theme, 560.0, 700.0, move || accounts_form(accounts));
        // Name, Account a, Account b; Device a, Device b.
        let separators = if cards { 0 } else { 3 };
        assert_eq!(visible_dividers(&ui), separators, "{name}");
        if cards {
            assert_eq!(
                tagged(&ui, tags::FORM_CARD).len(),
                5,
                "{name}: a card per row"
            );
        } else {
            assert_eq!(group_surfaces(&ui).len(), 2, "{name}");
        }
        let b = ui.find_by_test_id("account.b").unwrap();
        assert_eq!(
            ui.widgets[&b].a11y_label.as_deref(),
            Some("Account b"),
            "{name}"
        );
        ui.type_text(b, "kept");
        let name_label = frame_of(&ui, "Name");
        let a_label = frame_of(&ui, "Account a");
        assert_eq!(a_label.x, name_label.x, "{name}: at the row inset");
        assert!(a_label.y > name_label.y, "{name}: after the section's row");

        accounts.set(vec!["c", "b"]);
        ui.flush();
        assert_eq!(ui.find_by_test_id("account.b"), Some(b), "{name}: kept");
        assert_eq!(ui.widgets[&b].text, "kept", "{name}: with its text");
        assert!(ui.find_by_test_id("account.a").is_none(), "{name}");
        assert!(ui.has_text("Account c"), "{name}");
        assert_eq!(visible_dividers(&ui), separators, "{name}");
        assert!(
            frame_of(&ui, "Account c").y < frame_of(&ui, "Account b").y,
            "{name}: in the list's order"
        );

        accounts.set(Vec::new());
        ui.flush();
        assert_eq!(visible_dividers(&ui), 0, "{name}: Name is the last row");
        assert_eq!(
            group_surfaces(&ui).len(),
            1,
            "{name}: an empty keyed section draws no group"
        );
        assert!(ui.has_text("Devices"), "{name}: its header stays");

        accounts.set(vec!["d"]);
        ui.flush();
        assert_eq!(visible_dividers(&ui), if cards { 0 } else { 1 }, "{name}");
    }
}

/// A navigable row is one button named by its label, with its value and
/// the disclosure chevron at the trailing edge; a click or Space runs it.
#[test]
fn a_navigable_row_is_one_button_with_its_value_and_a_disclosure() {
    for (name, theme) in IDIOMS {
        let opened = signal(0u32);
        let mut ui = run(theme(), 560.0, 400.0, move || {
            Page::new()
                .child(
                    Form::new().section(
                        Section::new("Sync")
                            .field(Field::new("Name", TextInput::new))
                            .row(
                                NavigableRow::new("Accounts", move || opened.update(|n| *n += 1))
                                    .value("2")
                                    .test_id("accounts"),
                            ),
                    ),
                )
                .into()
        });
        let row = ui.find_by_test_id("accounts").expect("the row");
        let w = &ui.widgets[&row];
        assert_eq!(
            w.a11y_role,
            Some(crate::protocol::AccessibilityRole::Button),
            "{name}"
        );
        assert_eq!(w.a11y_label.as_deref(), Some("Accounts"), "{name}");
        let row_frame = ui.absolute_frame(row);
        let label = frame_of(&ui, "Accounts");
        let value = frame_of(&ui, "2");
        let chevron = ui.absolute_frame(tagged(&ui, tags::FORM_DISCLOSURE)[0]);
        assert!(
            label.x < value.x && value.x < chevron.x,
            "{name}: label, value, chevron"
        );
        assert!(
            chevron.x + chevron.width > row_frame.x + row_frame.width - 40.0,
            "{name}: the chevron at the trailing edge: {chevron:?} in {row_frame:?}"
        );
        assert!(
            label.x >= row_frame.x && label.x + label.width <= row_frame.x + row_frame.width,
            "{name}: the label is in the button"
        );
        assert!(
            ui.widgets[&tagged(&ui, tags::FORM_DISCLOSURE)[0]]
                .a11y_label
                .is_none(),
            "{name}: the chevron is decoration"
        );
        ui.click_id(row);
        assert_eq!(opened.get(), 1, "{name}");
        ui.focus(row);
        ui.press_key(
            crate::protocol::WindowId(1),
            crate::protocol::Key::Space,
            crate::protocol::Modifiers::NONE,
        );
        assert_eq!(opened.get(), 2, "{name}: Space presses it");
    }
}

/// A disabled section disables every control in its rows (its keyed rows
/// and navigable rows too) and draws its labels disabled; enabling it
/// again leaves a control the app disabled itself disabled.
#[test]
fn a_disabled_section_disables_its_rows() {
    for (name, theme) in IDIOMS {
        let on = signal(false);
        let opened = signal(0u32);
        let mut ui = run(theme(), 560.0, 600.0, move || {
            Page::new()
                .child(
                    Form::new()
                        .section(Section::new("Sync").field(Field::toggle("Sync", on)))
                        .section(
                            Section::new("Options")
                                .enabled(on)
                                .field(Field::new("Server", || TextInput::new().test_id("server")))
                                .field(Field::new("Port", || {
                                    TextInput::new().enabled(false).test_id("port")
                                }))
                                .rows_keyed(
                                    || vec![1u8],
                                    |k| *k,
                                    |_| {
                                        Field::new("Folder", || TextInput::new().test_id("folder"))
                                            .into()
                                    },
                                )
                                .row(
                                    NavigableRow::new("Advanced", move || {
                                        opened.update(|n| *n += 1)
                                    })
                                    .test_id("advanced"),
                                ),
                        ),
                )
                .into()
        });
        let ids = ["server", "port", "folder", "advanced"]
            .map(|id| ui.find_by_test_id(id).unwrap_or_else(|| panic!("{id}")));
        for id in ids {
            assert!(!ui.widgets[&id].enabled, "{name}: {id:?}");
        }
        let disabled_label = ui.widgets[&visible_text(&ui, "Server")].text_color;
        ui.click_id(ids[3]);
        assert_eq!(opened.get(), 0, "{name}: a disabled row does nothing");

        on.set(true);
        ui.flush();
        for (i, id) in ids.into_iter().enumerate() {
            assert_eq!(ui.widgets[&id].enabled, i != 1, "{name}: {i}");
        }
        let enabled_label = ui.widgets[&visible_text(&ui, "Server")].text_color;
        assert_ne!(
            disabled_label, enabled_label,
            "{name}: drawn disabled until enabled"
        );
        ui.click_id(ids[3]);
        assert_eq!(opened.get(), 1, "{name}");
    }
}

/// A disabled section also disables a control inside a keyed list in one
/// of its fields (an app's `list_keyed`, not the section's own keyed
/// rows): the list's rows are gated as they are built, including rows
/// added while the section is disabled.
#[test]
fn a_disabled_section_disables_a_keyed_list_inside_a_field() {
    for (name, theme) in IDIOMS {
        let on = signal(false);
        let jobs = signal(vec![1u8]);
        let runs = signal(0u32);
        let mut ui = run(theme(), 560.0, 600.0, move || {
            Page::new()
                .child(
                    Form::new().section(Section::new("Jobs").enabled(on).field(Field::new(
                        "Jobs",
                        move || {
                            crate::view::list_keyed(
                                move || jobs.get(),
                                |k| *k,
                                move |_, k| {
                                    crate::view::Button::new("Run")
                                        .test_id(format!("run.{k}"))
                                        .on_click(move || runs.update(|n| *n += 1))
                                        .into()
                                },
                            )
                        },
                    ))),
                )
                .into()
        });
        let first = ui.find_by_test_id("run.1").expect("the first row's button");
        assert!(
            !ui.widgets[&first].enabled,
            "{name}: disabled with its section"
        );
        let click = crate::inspect::NativeAction::Click;
        assert!(
            ui.perform(first, &click).is_err(),
            "{name}: a user cannot click it"
        );
        assert_eq!(runs.get(), 0, "{name}: a disabled button does nothing");
        jobs.set(vec![1, 2]);
        ui.flush();
        let second = ui.find_by_test_id("run.2").expect("an added row's button");
        assert!(!ui.widgets[&second].enabled, "{name}: an added row too");
        on.set(true);
        ui.flush();
        assert!(ui.widgets[&first].enabled, "{name}");
        assert!(ui.widgets[&second].enabled, "{name}");
        ui.perform(second, &click).expect("enabled again");
        assert_eq!(runs.get(), 1, "{name}");
    }
}

/// Keyed rows read their items a fixed number of times on mount, however
/// many rows there are: whether a row is the last is worked out once per
/// change, not by each row reading every item.
#[test]
fn keyed_rows_read_their_items_a_fixed_number_of_times() {
    let reads = |n: u32| {
        let count = Rc::new(std::cell::Cell::new(0u32));
        let counter = count.clone();
        let _ui = run(macos(), 560.0, 600.0, move || {
            let counter = counter.clone();
            Page::new()
                .child(Form::new().section(Section::new("Rows").rows_keyed(
                    move || {
                        counter.set(counter.get() + 1);
                        (0..n).collect::<Vec<_>>()
                    },
                    |k| *k,
                    |k| Field::new(format!("Row {k}"), TextInput::new).into(),
                )))
                .into()
        });
        count.get()
    };
    let (few, many) = (reads(16), reads(64));
    assert_eq!(few, many, "16 rows read {few} times, 64 rows {many}");
}

// ---------------------------------------------------------------------------
// A label word wider than its room stacks (batch 4, WS-11C4 temperature)

/// `theme` with its text at 200%, as the 200% text check lays it out.
fn at_200_percent(mut theme: Theme) -> Theme {
    use crate::metrics::PlatformMetrics as _;
    use crate::theme::TextRole;
    let body = crate::metrics::DefaultMetrics.body_font();
    let scale = theme.type_scale;
    for (role, slot) in [
        (TextRole::LargeTitle, &mut theme.type_scale.large_title),
        (TextRole::Title1, &mut theme.type_scale.title1),
        (TextRole::Title2, &mut theme.type_scale.title2),
        (TextRole::Title3, &mut theme.type_scale.title3),
        (TextRole::Headline, &mut theme.type_scale.headline),
        (TextRole::Body, &mut theme.type_scale.body),
        (TextRole::Callout, &mut theme.type_scale.callout),
        (TextRole::Footnote, &mut theme.type_scale.footnote),
        (TextRole::Caption, &mut theme.type_scale.caption),
    ] {
        let mut style = scale.resolve(role, &body);
        style.size *= 2.0;
        style.line_height *= 2.0;
        *slot = style;
    }
    theme.type_scale.relative_to_platform_body = false;
    theme
}

fn temperature_ui(
    theme: Theme,
    word: &'static str,
    context: FormContext,
    style: Option<FormStyle>,
    width: f32,
) -> HeadlessUi {
    run(theme, width, 600.0, move || {
        let mut form = Form::new().context(context);
        if let Some(style) = style {
            form = form.style(style);
        }
        Page::new()
            .child(
                form.field(Field::new("Celsius", TextInput::new))
                    .field(Field::new(word, TextInput::new)),
            )
            .into()
    })
}

/// Whether `label`'s visible copy sits above `control` (stacked) rather
/// than beside it.
fn stacked_above(ui: &HeadlessUi, label: &str, control: crate::protocol::WidgetId) -> bool {
    let l = frame_of(ui, label);
    let c = ui.absolute_frame(control);
    l.y + l.height <= c.y + 0.5
}

/// A label whose one word is wider than the room beside its control (a
/// label column capped at 40% of the form, a grouped row's leading half)
/// stacks above the control: on every preset, in every presenter and
/// context, at every width, it is never clipped. "Fahrenheit" at 200% text
/// clipped in a GNOME label column at 380 points (WS-11C4); a long German
/// compound does at 100%. A label that fits keeps the presenter's layout.
#[test]
fn a_label_word_too_wide_for_its_room_stacks_and_is_never_clipped() {
    type Case = (&'static str, fn(Theme) -> Theme, &'static str);
    let cases: [Case; 2] = [
        ("Fahrenheit", at_200_percent, "200%"),
        ("Datenschutzeinstellungen", |t| t, "100%"),
    ];
    for (name, theme) in IDIOMS {
        for (word, text, size) in cases {
            for context in [FormContext::Page, FormContext::Dialog] {
                for style in [
                    None,
                    Some(FormStyle::Grouped),
                    Some(FormStyle::Columns),
                    Some(FormStyle::Stacked),
                ] {
                    for width in [320.0, 380.0, 440.0, 520.0] {
                        let theme = text(theme());
                        let margin = theme.layout.window_margin;
                        let ui = temperature_ui(theme, word, context, style, width);
                        let what = format!("{name} {word} {size} {context:?} {style:?} at {width}");
                        no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
                        let controls = tagged(&ui, tags::FORM_CONTROL);
                        assert_eq!(controls.len(), 2, "{what}");
                        let label = frame_of(&ui, word);
                        let c = ui.absolute_frame(controls[1]);
                        assert!(
                            stacked_above(&ui, word, controls[1])
                                || label.x + label.width <= c.x + 0.5,
                            "{what}: {label:?} overlaps its control {c:?}"
                        );
                        // Beside its control, a label column keeps to its
                        // share: a wider word stacks instead of squeezing
                        // the controls.
                        let share = ((width - 2.0 * margin) * 0.4).floor();
                        assert!(
                            style != Some(FormStyle::Columns)
                                || stacked_above(&ui, word, controls[1])
                                || label.width <= share + 0.5,
                            "{what}: a {} pt label column beside its control (share {share})",
                            label.width
                        );
                    }
                }
            }
        }
    }
}

/// A label that fits beside its control stays there: stacking is for a
/// word that does not fit, not for every narrow form.
#[test]
fn a_label_that_fits_keeps_its_column() {
    for (name, theme) in IDIOMS {
        let ui = temperature_ui(
            theme(),
            "Fahrenheit",
            FormContext::Dialog,
            Some(FormStyle::Columns),
            520.0,
        );
        let controls = tagged(&ui, tags::FORM_CONTROL);
        assert!(!stacked_above(&ui, "Fahrenheit", controls[1]), "{name}");
        form_columns_align(&ui, FormLayout::Columns).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// A label of many words wider than the label column's share wraps inside
/// it: the controls keep the rest of the form, and nothing stacks.
#[test]
fn a_long_label_wraps_inside_its_share() {
    const LABEL: &str = "Show the temperature in the menu bar and on the lock screen";
    for (name, theme) in IDIOMS {
        let theme = theme();
        let margin = theme.layout.window_margin;
        let width = 640.0;
        let ui = temperature_ui(
            theme,
            LABEL,
            FormContext::Dialog,
            Some(FormStyle::Columns),
            width,
        );
        let controls = tagged(&ui, tags::FORM_CONTROL);
        // Its text (the frame stands out of the column by its insets).
        let (start, end) = text_edges(&ui, LABEL);
        let share = ((width - 2.0 * margin) * 0.4).floor();
        assert!(!stacked_above(&ui, LABEL, controls[1]), "{name}: stacked");
        assert!(
            end - start <= share + 0.5,
            "{name}: a {} pt label beside its control (share {share})",
            end - start
        );
        no_clipped_text(&ui).unwrap_or_else(|e| panic!("{name}: {e}"));
        form_columns_align(&ui, FormLayout::Columns).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// A grouped row's label starts its text at the row inset, where a
/// grouped list's text does (it sat 2 pt further in on macOS and GNOME),
/// and the row's trailing control ends at the inset (part A: rows space
/// visible edges).
#[test]
fn a_grouped_rows_label_text_starts_at_the_row_inset() {
    for (name, theme) in IDIOMS {
        let t = theme();
        let ui = run(theme(), 560.0, 400.0, move || {
            Page::new()
                .child(
                    Form::new()
                        .style(FormStyle::Grouped)
                        .section(Section::untitled().field(Field::new("Name", TextInput::new))),
                )
                .into()
        });
        let group = ui.absolute_frame(group_surfaces(&ui)[0]);
        let label = text_edges(&ui, "Name");
        assert_eq!(
            label.0 - group.x,
            t.layout.row_inset_horizontal,
            "{name}: the label's text at the row inset"
        );
    }
}

/// The visible edges of the label showing `text`.
fn text_edges(ui: &HeadlessUi, text: &str) -> (f32, f32) {
    super::visible_edges(ui, visible_text(ui, text))
}

/// A trailing value's text ends at the row inset, where a pop-up's or a
/// field's bezel in the next row does, not 2pt short of it: alone, and as
/// the unit after a number.
#[test]
fn a_trailing_value_ends_at_the_row_inset() {
    use crate::components::HStack;
    use crate::view::NumberInput;
    for (name, theme) in IDIOMS {
        let theme = theme();
        let inset = theme.layout.row_inset_horizontal;
        let ui = run(theme, 560.0, 400.0, || {
            Page::new()
                .child(
                    Form::new().style(FormStyle::Grouped).section(
                        Section::new("About")
                            .content(LabeledContent::new("Version", || Text::new("2.1")))
                            .field(Field::new("Delay", || {
                                HStack::new()
                                    .child(NumberInput::new(0.0, 60.0))
                                    .child(Text::new("minutes"))
                            }))
                            .field(Field::new("Size", || Select::new(["Small", "Large"]))),
                    ),
                )
                .into()
        });
        let group = ui.absolute_frame(group_surfaces(&ui)[0]);
        let select = ui.absolute_frame(ui.only(WidgetKind::Select));
        let end = group.x + group.width - inset;
        assert_eq!(select.x + select.width, end, "{name}");
        assert_eq!(text_edges(&ui, "2.1").1, end, "{name}");
        assert_eq!(text_edges(&ui, "minutes").1, end, "{name}");
    }
}

/// A stacked label, its control, and the help under it start at one edge.
#[test]
fn a_stacked_label_starts_at_its_controls_edge() {
    for (name, theme) in IDIOMS {
        let ui = run(theme(), 400.0, 400.0, || {
            Form::new()
                .style(FormStyle::Stacked)
                .field(Field::new("Name", TextInput::new).help("Your full name."))
                .into()
        });
        let input = ui_input(&ui).x;
        assert_eq!(text_edges(&ui, "Name").0, input, "{name}");
        assert_eq!(text_edges(&ui, "Your full name.").0, input, "{name}");
    }
}

/// A number with a unit after it still draws a line of text, so the row's
/// label meets the number's baseline as it does a number's alone, rather
/// than centring on the stack. A slider with its value keeps its label on
/// the value's line, and a row of things without text centres.
#[test]
fn a_label_meets_the_baseline_of_a_number_with_a_unit() {
    use crate::components::HStack;
    // Taller text than the label's, as a number is against its label in
    // the Windows and GNOME metrics: centring and the baseline differ.
    let number = || crate::view::NumberInput::new(0.0, 60.0).font_size(28.0);
    for (name, theme) in IDIOMS {
        for style in [FormStyle::Grouped, FormStyle::Columns] {
            let offset = |unit: bool| {
                let ui = run(theme(), 560.0, 400.0, move || {
                    Page::new()
                        .child(Form::new().style(style).field(Field::new(
                            "Delay",
                            move || -> View {
                                if unit {
                                    HStack::new()
                                        .child(number())
                                        .child(Text::new("minutes"))
                                        .into()
                                } else {
                                    number().into()
                                }
                            },
                        )))
                        .into()
                });
                let input = ui.absolute_frame(ui.only(WidgetKind::NumberInput));
                if unit {
                    let (label, unit) = (frame_of(&ui, "Delay"), frame_of(&ui, "minutes"));
                    assert!((label.y - unit.y).abs() <= 1.0, "{name}: one line");
                }
                frame_of(&ui, "Delay").y - input.y
            };
            let (alone, with_unit) = (offset(false), offset(true));
            assert!(
                (alone - with_unit).abs() <= 1.0,
                "{name} {style:?}: label {with_unit} below the number, {alone} alone"
            );
        }
    }
}

/// A label column too narrow for a label's widest word stacks its labels,
/// and they look as `FormStyle::Stacked`'s do: each starts at its
/// control's edge, `Space::Related` above it, wherever the idiom puts the
/// labels of a column. A section's keyed rows too.
#[test]
fn labels_stacked_by_a_narrow_grid_start_at_their_controls() {
    const WORD: &str = "Datenschutzeinstellungen";
    for (name, theme) in IDIOMS {
        for keyed in [false, true] {
            let theme = theme();
            let related = theme.layout.related;
            let ui = run(theme, 380.0, 400.0, move || {
                let section = Section::untitled();
                let section = if keyed {
                    section.rows_keyed(
                        || vec![WORD],
                        |w| *w,
                        |w| Field::new(*w, TextInput::new).into(),
                    )
                } else {
                    section.field(Field::new(WORD, TextInput::new))
                };
                Column::new()
                    .width(330.0)
                    .child(Form::new().style(FormStyle::Columns).section(section))
                    .into()
            });
            let (label, input) = (frame_of(&ui, WORD), ui_input(&ui));
            let what = format!("{name} keyed {keyed}");
            assert_eq!(text_edges(&ui, WORD).0, input.x, "{what}: leading edge");
            assert_eq!(input.y - (label.y + label.height), related, "{what}: gap");
        }
    }
}

/// A label that fits beside its control keeps to one line, the widest of
/// its column included (it wrapped when the column was measured without
/// the gap after it).
#[test]
fn the_widest_label_of_a_column_keeps_to_one_line() {
    for (name, theme) in IDIOMS {
        let ui = run(theme(), 560.0, 400.0, || {
            Form::new()
                .style(FormStyle::Columns)
                .field(Field::new("Error *", TextInput::new))
                .into()
        });
        let line = run(theme(), 560.0, 400.0, || Text::new("Error *").into());
        assert_eq!(
            frame_of(&ui, "Error *").height,
            frame_of(&line, "Error *").height,
            "{name}"
        );
    }
}

/// A slider centred on its value has no line of its own: its label, also
/// one that wraps, centres on it and the row stays as tall as its content.
#[test]
fn a_label_centres_on_a_row_that_centres() {
    use crate::components::HStack;
    use crate::view::Slider;
    for (name, theme) in IDIOMS {
        let ui = run(theme(), 340.0, 400.0, || {
            Form::new()
                .style(FormStyle::Grouped)
                .field(Field::new("Neutral chroma amount", || {
                    HStack::new()
                        .align(crate::style::Align::Center)
                        .child(Slider::new(0.0, 1.0).min_width(120.0))
                        .child(Text::new("0.012"))
                }))
                .into()
        });
        let (label, slider) = (
            frame_of(&ui, "Neutral chroma amount"),
            ui.absolute_frame(ui.only(WidgetKind::Slider)),
        );
        let centre = |r: crate::protocol::Rect| r.y + r.height / 2.0;
        assert!(label.height > slider.height, "{name}: the label wraps");
        assert!(slider.x >= label.x + label.width, "{name}: beside it");
        assert!(
            (centre(label) - centre(slider)).abs() <= 1.0,
            "{name}: {label:?} {slider:?}"
        );
    }
}

/// A group's title meets its card's edge, and its content and a label
/// column's labels its padding's edge, by their text: a label's text is
/// inside its frame by the text inset, so the frame stands out by as much
/// (they sat 2 pt inside on macOS and GNOME, phase 5b-7). The label's text
/// ends `Space::Control` before its control.
#[test]
fn a_groups_title_content_and_label_column_meet_their_edges_by_their_text() {
    use super::visible_edges;
    use crate::theme::Space;
    for (name, theme) in IDIOMS {
        let t = theme();
        let ui = run(theme(), 560.0, 560.0, move || {
            Page::new()
                .child(
                    Group::new("Title").child(Text::new("inside")).child(
                        Form::new()
                            .style(FormStyle::Columns)
                            .section(Section::untitled().field(Field::new("Name", TextInput::new))),
                    ),
                )
                .into()
        });
        let card = ui.absolute_frame(tagged(&ui, tags::GROUP)[0]);
        let content = ui.absolute_frame(group_surfaces(&ui)[0]).x;
        let title = visible_edges(&ui, tagged(&ui, tags::GROUP_TITLE)[0]);
        let inside = visible_edges(&ui, visible_text(&ui, "inside"));
        let label = visible_edges(&ui, visible_text(&ui, "Name"));
        let field = ui.absolute_frame(tagged(&ui, tags::FORM_CONTROL)[0]);
        assert_eq!(
            title.0, card.x,
            "{name}: the title's text at the card's edge"
        );
        assert_eq!(
            inside.0, content,
            "{name}: content text at the padding's edge"
        );
        assert_eq!(
            label.0, content,
            "{name}: a label's text at the column's edge"
        );
        assert_eq!(
            field.x - label.1,
            t.space(Space::Control),
            "{name}: the label's text ends the control gap before the field"
        );
    }
}

/// R5-W8: on Windows a field in error is marked on the field (the theme's
/// critical border on its chrome) and by a glyph before its message, so the
/// error survives high contrast, where the critical colour is the text's.
#[test]
fn a_windows_field_in_error_is_marked_on_the_field_and_by_a_glyph() {
    use crate::protocol::NativeParent;
    use crate::theme::{Color, ColorToken as T, ControlStyle};
    let danger = crate::protocol::Rgba::rgb(200, 1, 2);
    let theme = Theme::fluent().with_color(T::Danger, Color::Rgba(danger));
    let error = signal(None::<String>);
    let mut ui = run(theme, 400.0, 300.0, move || {
        Form::new()
            .field(
                Field::new("Email", || {
                    TextInput::new().control_style(ControlStyle::Themed)
                })
                .error(error),
            )
            .field(Field::new("Name", || {
                TextInput::new().control_style(ControlStyle::Themed)
            }))
            .into()
    });
    let chrome_of = |ui: &HeadlessUi, label: &str| {
        let editor = ui
            .widgets
            .iter()
            .find(|(_, w)| {
                w.kind == WidgetKind::TextInput && w.a11y_label.as_deref() == Some(label)
            })
            .map(|(id, _)| *id)
            .expect("the editor");
        let NativeParent::SurfaceContent(chrome) = ui.widgets[&editor].parent else {
            panic!("a themed editor sits in its chrome");
        };
        ui.widgets[&chrome].border_color
    };
    let valid = chrome_of(&ui, "Email");
    assert_ne!(valid, Some(danger));
    assert!(tagged(&ui, tags::FORM_ERROR_GLYPH).is_empty());
    error.set(Some("Enter a valid email address.".to_string()));
    ui.flush();
    assert_eq!(chrome_of(&ui, "Email"), Some(danger), "the critical border");
    assert_eq!(chrome_of(&ui, "Name"), valid, "only the field in error");
    let glyph = tagged(&ui, tags::FORM_ERROR_GLYPH);
    assert_eq!(glyph.len(), 1);
    let message = frame_of(&ui, "Enter a valid email address.");
    let g = ui.absolute_frame(glyph[0]);
    assert!(
        g.x + g.width <= message.x,
        "the glyph leads: {g:?} {message:?}"
    );
    assert_eq!(g.y, message.y, "on the message's first line");
    assert_eq!(
        ui.widgets[&glyph[0]].stroke.as_ref().map(|s| s.color),
        Some(danger.into())
    );
    error.set(None);
    ui.flush();
    assert_eq!(chrome_of(&ui, "Email"), valid, "cleared with the error");
    assert!(tagged(&ui, tags::FORM_ERROR_GLYPH).is_empty());
}

/// The other idioms keep an error to its message.
#[test]
fn other_idioms_show_an_error_by_its_message_only() {
    use crate::theme::ControlStyle;
    for theme in [Theme::macos(), Theme::adwaita()] {
        let ui = run(theme, 400.0, 300.0, move || {
            Form::new()
                .field(
                    Field::new("Email", || {
                        TextInput::new().control_style(ControlStyle::Themed)
                    })
                    .error("Enter a valid email address."),
                )
                .into()
        });
        assert!(tagged(&ui, tags::FORM_ERROR_GLYPH).is_empty());
        assert!(tagged(&ui, tags::FORM_ERROR_ROW).is_empty());
        assert_eq!(tagged(&ui, tags::FORM_ERROR).len(), 1);
    }
}

/// A section's `enabled` disables its themed controls as their own
/// `enabled(false)` does, look included: a themed switch that is on in a
/// disabled section paints its disabled track and knob, not the accent
/// (R5-W6; the gate used to reach only the element, which the native
/// controls read).
#[test]
fn a_disabled_section_paints_its_themed_controls_disabled() {
    use crate::theme::ControlStyle;
    use crate::view::Switch;
    let allow = signal(false);
    let mut ui = run(Theme::fluent(), 400.0, 300.0, move || {
        let switch = || {
            Switch::new()
                .checked(|| true)
                .control_style(ControlStyle::Themed)
        };
        Form::new()
            .section(
                Section::untitled()
                    .enabled(allow)
                    .field(Field::new("Gated", move || switch().test_id("gated"))),
            )
            .section(Section::untitled().field(Field::new("Own", move || {
                switch().enabled(|| false).test_id("own")
            })))
            .section(Section::untitled().field(Field::new("On", move || switch().test_id("on"))))
            .into()
    });
    // The fills inside the switch, top to bottom and leading to trailing.
    let painted = |ui: &HeadlessUi, id: &str| {
        let s = ui.absolute_frame(ui.find_by_test_id(id).unwrap());
        let mut fills: Vec<_> = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::Surface && !w.hidden)
            .map(|(&wid, w)| (ui.absolute_frame(wid), w))
            .filter(|(f, _)| {
                f.x >= s.x
                    && f.y >= s.y
                    && f.x + f.width <= s.x + s.width
                    && f.y + f.height <= s.y + s.height
            })
            .map(|(f, w)| {
                (
                    (f.x - s.x, f.y - s.y, f.width),
                    w.background,
                    w.border_color,
                )
            })
            .collect();
        // Whole entries: two surfaces share the track's frame.
        fills.sort_by_key(|f| format!("{f:?}"));
        fills
    };
    assert!(
        !painted(&ui, "own").is_empty(),
        "a themed switch paints surfaces"
    );
    assert_eq!(painted(&ui, "gated"), painted(&ui, "own"), "gated off");
    allow.set(true);
    ui.flush();
    assert_eq!(painted(&ui, "gated"), painted(&ui, "on"), "gated on again");
}

/// Every path inside a section that acts later checks the section's gate
/// too, not only the control's own `enabled` (review r1 #2): a themed
/// select's menu opened before the section turns off commits nothing,
/// and a search field's Clear neither shows nor clears under the gate.
#[test]
fn a_disabled_section_refuses_a_pending_select_choice_and_clear() {
    use crate::controls::SearchField;
    use crate::protocol::{AccessibilityRole, PointerButton};
    use crate::theme::ControlStyle;
    let allow = signal(true);
    let pick = signal(0usize);
    let query = signal(String::from("cats"));
    let mut ui = run(Theme::fluent(), 400.0, 300.0, move || {
        Form::new()
            .section(
                Section::untitled()
                    .enabled(allow)
                    .field(Field::new("Letter", move || {
                        Select::new(["A", "B"])
                            .bind(pick)
                            .control_style(ControlStyle::Themed)
                    }))
                    .field(Field::new("Find", move || {
                        SearchField::new().bind(query).a11y_label("Search")
                    })),
            )
            .into()
    });
    let select = *ui
        .widgets
        .iter()
        .find(|(_, w)| w.role() == AccessibilityRole::PopUpButton)
        .expect("a themed select")
        .0;
    let clear = *ui
        .widgets
        .iter()
        .find(|(_, w)| w.accessible_name() == Some("Clear"))
        .expect("a clear button")
        .0;
    assert!(!ui.is_hidden(clear), "Clear shows while the section allows");

    // The menu opens while the section is on; it turns off; B is chosen.
    let f = ui.absolute_frame(select);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    let window = ui.window_of(select);
    ui.pointer_down(window, x, y, PointerButton::Primary);
    ui.pointer_up(window, x, y, PointerButton::Primary);
    allow.set(false);
    ui.flush();
    let _ = ui.choose_context_menu_item(&["B"]);
    assert_eq!(pick.get(), 0, "the section is off: nothing is chosen");

    assert!(ui.is_hidden(clear), "no Clear while the section is off");
    ui.click_id(clear);
    assert_eq!(
        query.get(),
        "cats",
        "the section is off: nothing is cleared"
    );

    // On again, both work.
    allow.set(true);
    ui.flush();
    ui.pointer_down(window, x, y, PointerButton::Primary);
    ui.pointer_up(window, x, y, PointerButton::Primary);
    ui.choose_context_menu_item(&["B"]).unwrap();
    assert_eq!(pick.get(), 1);
    ui.click_id(clear);
    assert_eq!(query.get(), "");
}

/// A field's error marks the themed fields its keyed children build too,
/// as it marks its direct ones (review r1 minor: `mark_invalid` skipped a
/// keyed list).
#[test]
fn a_fields_error_marks_its_keyed_children() {
    use crate::protocol::NativeParent;
    use crate::theme::{Color, ColorToken as T, ControlStyle};
    let danger = crate::protocol::Rgba::rgb(200, 1, 2);
    let theme = Theme::fluent().with_color(T::Danger, Color::Rgba(danger));
    let error = signal(None::<String>);
    let mut ui = run(theme, 400.0, 300.0, move || {
        Form::new()
            .field(
                Field::new("Emails", || {
                    crate::view::list_keyed(
                        || vec!["a", "b"],
                        |k| *k,
                        |_, k| {
                            TextInput::new()
                                .a11y_label(*k)
                                .control_style(ControlStyle::Themed)
                                .into()
                        },
                    )
                })
                .error(error),
            )
            .into()
    });
    let borders = |ui: &HeadlessUi| -> Vec<_> {
        ui.widgets
            .values()
            .filter(|w| w.kind == WidgetKind::TextInput)
            .map(|w| {
                let NativeParent::SurfaceContent(chrome) = w.parent else {
                    panic!("a themed editor sits in its chrome");
                };
                ui.widgets[&chrome].border_color
            })
            .collect()
    };
    assert_eq!(borders(&ui).len(), 2);
    assert!(borders(&ui).iter().all(|b| *b != Some(danger)));
    error.set(Some("Enter valid addresses.".to_string()));
    ui.flush();
    assert_eq!(borders(&ui), vec![Some(danger); 2], "the critical border");
}
