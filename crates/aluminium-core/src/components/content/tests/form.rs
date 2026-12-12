//! `Form`, `Section`, `Field`, `LabeledContent` and `Group`.

use super::polish::{form_columns_align, no_clipped_text, spacing_on_scale};
use super::{frame_of, gnome, macos, run, tagged, visible_text, windows, IDIOMS};
use crate::components::content::{tags, Field, Form, Group, LabeledContent, Section};
use crate::components::Page;
use crate::headless::HeadlessUi;
use crate::protocol::{ControlSize, WidgetKind};
use crate::reactive::{signal, Signal};
use crate::theme::{FormContext, FormStyle, Theme};
use crate::view::{Select, Text, TextInput, View};
use crate::{App, Window};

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

/// Whether `theme` presents a `context` form as grouped rows.
fn grouped(theme: &Theme, context: FormContext) -> bool {
    theme.idiom.form_style_for(context) == FormStyle::Grouped
}

#[test]
fn the_reference_form_passes_the_polish_assertions_under_every_idiom() {
    for (name, theme) in IDIOMS {
        for context in [FormContext::Page, FormContext::Dialog] {
            let theme = theme();
            let ui = reference_ui(theme.clone(), context, Settings::new());
            let grouped = grouped(&theme, context);
            let what = format!("{name} {context:?} (grouped: {grouped})");
            assert_eq!(tagged(&ui, tags::FORM_LABEL).len(), 4, "{what}");
            assert_eq!(tagged(&ui, tags::FORM_CONTROL).len(), 4, "{what}");
            form_columns_align(&ui, grouped).unwrap_or_else(|e| panic!("{what}: {e}"));
            spacing_on_scale(&ui, &theme).unwrap_or_else(|e| panic!("{what}: {e}"));
            no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
        }
    }
}

#[test]
fn automatic_follows_the_idiom_for_pages_and_dialogs() {
    // D5: grouped on every page; a label column (stacked until `Grid`) in
    // macOS dialogs, stacked in Windows dialogs, grouped in GNOME's.
    let cases = [
        (macos(), FormContext::Page, true),
        (macos(), FormContext::Dialog, false),
        (windows(), FormContext::Page, true),
        (windows(), FormContext::Dialog, false),
        (gnome(), FormContext::Page, true),
        (gnome(), FormContext::Dialog, true),
    ];
    for (theme, context, expect_grouped) in cases {
        let what = format!("{:?} {context:?}", theme.idiom.platform);
        let ui = reference_ui(theme, context, Settings::new());
        let groups = tagged(&ui, tags::FORM_GROUP);
        assert_eq!(groups.len(), 2, "{what}");
        let group = &ui.widgets[&groups[0]];
        // Only a grouped section paints its surface.
        assert_eq!(group.corner_radius > 0.0, expect_grouped, "{what}");
        assert_eq!(group.border_width > 0.0, expect_grouped, "{what}");
        let label = frame_of(&ui, "Name");
        let control = ui.absolute_frame(tagged(&ui, tags::FORM_CONTROL)[0]);
        if expect_grouped {
            assert!(control.x > label.x + label.width, "{what}: beside");
        } else {
            assert!(control.y >= label.y + label.height, "{what}: above");
        }
    }
}

#[test]
fn grouped_rows_use_the_row_insets_and_row_height() {
    for (name, theme) in IDIOMS {
        let theme = theme();
        let layout = theme.layout;
        let ui = reference_ui(theme, FormContext::Page, Settings::new());
        let group = ui.absolute_frame(tagged(&ui, tags::FORM_GROUP)[0]);
        let label = frame_of(&ui, "Name");
        assert_eq!(label.x - group.x, layout.row_inset_horizontal, "{name}");
        assert_eq!(label.y - group.y, layout.row_inset_vertical, "{name}");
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
        let size = frame_of(&ui, "Text size");
        let row_top = select.y.min(size.y) - layout.row_inset_vertical;
        let row_bottom = group.y + group.height;
        assert!(
            row_bottom - row_top >= layout.row_height(ControlSize::Regular) - 0.01,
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
                r#"text-field "Name" id="form.control" value="Notes" help="Shown in the sidebar.""#,
                r#"pop-up-button "Text size" id="form.control" selected="Medium""#,
                r#"switch "Open at login" id="form.control" checked help="Start in the background when you sign in.""#,
                r#"switch "Sync over mobile data" id="form.control""#,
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
    let error = signal(String::new());
    for (name, theme) in IDIOMS {
        for style in [FormStyle::Grouped, FormStyle::Stacked] {
            error.set(String::new());
            let mut ui = run(theme(), 400.0, 300.0, move || {
                Form::new()
                    .style(style)
                    .field(
                        Field::new("Email", TextInput::new)
                            .help("We never share it.")
                            .error(move || error.get()),
                    )
                    .into()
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
            error.set("Enter an address like name@example.com.".to_string());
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
        Field::new("Email", TextInput::new).required(true).into()
    });
    assert!(ui.find_by_text("Email *").is_some());
    let input = &ui.widgets[&ui.only(WidgetKind::TextInput)];
    assert_eq!(input.a11y_label.as_deref(), Some("Email"));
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
    assert!(!label_beside(&ui), "macOS dialogs stack the labels");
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
        assert_eq!(label_beside(&ui), step == "gnome", "{step}: presenter");
        let grouped = step == "gnome";
        form_columns_align(&ui, grouped).unwrap_or_else(|e| panic!("{step}: {e}"));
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
    let label = frame_of(&ui, "Name");
    let group = ui.absolute_frame(tagged(&ui, tags::FORM_GROUP)[0]);
    assert_eq!(label.x - group.x, windows().layout.row_inset_horizontal);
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
    // A label column presents as stacked labels until `Grid` lands.
    let ui = run(macos(), 400.0, 300.0, || {
        Form::new()
            .style(FormStyle::Columns)
            .field(Field::new("Name", TextInput::new))
            .into()
    });
    form_columns_align(&ui, false).unwrap();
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
        assert_eq!(first.x - surface.x, layout.row_inset_horizontal, "{name}");
        assert_eq!(first.y - surface.y, layout.row_inset_vertical, "{name}");
        assert_eq!(
            second.y - (first.y + first.height),
            layout.control,
            "{name}"
        );
        let group = &ui.widgets[&tagged(&ui, tags::GROUP)[0]];
        assert_eq!(group.a11y_label.as_deref(), Some("Network"));
        assert_eq!(group.corner_radius, theme.metrics.radius.large, "{name}");
        spacing_on_scale(&ui, &theme).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}
