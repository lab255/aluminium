//! A form row's icon and subtitle (`docs/design/WAVE6.md` §7).

use super::polish::{form_columns_align, no_clipped_text, spacing_on_scale, FormLayout};
use super::{
    frame_of, gnome, group_surfaces, macos, run, tagged, visible_edges, visible_text, windows,
    IDIOMS,
};
use crate::components::content::{
    tags, Field, Form, FormRow, IconColumn, LabeledContent, NavigableRow, RowIcon, Section,
    FALLBACK_ICON,
};
use crate::components::Page;
use crate::headless::{headless_capabilities, HeadlessUi};
use crate::protocol::{ColorValue, Icon, Mutation, Prop, Rect, Rgba, WidgetId, WidgetKind};
use crate::reactive::{signal, Signal};
use crate::theme::{ColorToken, FormStyle, Space, Theme};
use crate::view::{Text, TextInput, View};
use crate::{App, Window};

const STYLES: [(FormStyle, FormLayout); 3] = [
    (FormStyle::Grouped, FormLayout::Grouped),
    (FormStyle::Stacked, FormLayout::Stacked),
    (FormStyle::Columns, FormLayout::Columns),
];

/// Whole points: a centre or a baseline on a half point rounds either way.
const ROUNDING: f32 = 1.0;

fn centre(r: Rect) -> f32 {
    r.y + r.height / 2.0
}

fn icon_frame(ui: &HeadlessUi) -> Rect {
    let icons = tagged(ui, tags::FORM_ICON);
    assert_eq!(icons.len(), 1, "one icon shows");
    ui.absolute_frame(icons[0])
}

/// Every widget tagged `tag`, hidden ones included.
fn all_tagged(ui: &HeadlessUi, tag: &str) -> usize {
    let tag = Some(tag);
    ui.widgets
        .keys()
        .filter(|id| ui.core().polish_tag(**id) == tag)
        .count()
}

fn page(style: FormStyle, section: impl Fn() -> Section + 'static) -> impl Fn() -> View + 'static {
    move || {
        Page::new()
            .child(Form::new().style(style).section(section()))
            .into()
    }
}

/// A text field named "Name" with the asked-for parts, and its help.
fn name_row(icon: bool, subtitle: bool) -> Field {
    let mut field = Field::new("Name", TextInput::new).help("Help text.");
    if icon {
        field = field.icon(Icon::User);
    }
    if subtitle {
        field = field.subtitle("Shown to others");
    }
    field
}

/// §7.2's table: where the icon and the subtitle go, in each presenter
/// under each idiom, with neither, one and both.
#[test]
fn the_icon_and_subtitle_go_where_the_presenter_puts_them() {
    for (name, theme) in IDIOMS {
        for (style, layout) in STYLES {
            // Where the label is on its control's line with neither.
            let mut plain = None;
            for (icon, subtitle) in [(false, false), (true, false), (false, true), (true, true)] {
                let theme = theme();
                let what = format!("{name} {style:?} icon {icon} subtitle {subtitle}");
                let ui = run(
                    theme.clone(),
                    560.0,
                    400.0,
                    page(style, move || {
                        Section::new("Account").field(name_row(icon, subtitle))
                    }),
                );
                assert_eq!(
                    all_tagged(&ui, tags::FORM_ICON),
                    usize::from(icon),
                    "{what}"
                );
                assert_eq!(
                    all_tagged(&ui, tags::FORM_SUBTITLE),
                    usize::from(subtitle),
                    "{what}"
                );
                no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
                spacing_on_scale(&ui, &theme).unwrap_or_else(|e| panic!("{what}: {e}"));
                let label = frame_of(&ui, "Name");
                let label_text = visible_edges(&ui, visible_text(&ui, "Name")).0;
                let control = ui.absolute_frame(ui.only(WidgetKind::TextInput));
                let help = frame_of(&ui, "Help text.");
                let gap = theme.space(Space::Control);
                if icon {
                    let icon = icon_frame(&ui);
                    let size = theme.layout.row_icon_size;
                    assert_eq!((icon.width, icon.height), (size, size), "{what}");
                    assert_eq!(label_text - (icon.x + icon.width), gap, "{what}: the gap");
                    if layout == FormLayout::Grouped {
                        // At the leading inset, centred on the whole row
                        // (one row here: its group or card).
                        let row = ui.absolute_frame(group_surfaces(&ui)[0]);
                        assert_eq!(icon.x - row.x, theme.layout.row_inset_horizontal, "{what}");
                        assert!((centre(icon) - centre(row)).abs() <= ROUNDING, "{what}");
                    } else {
                        // On the first line, by the type scale's line
                        // height; the headless one is a little taller.
                        assert!((centre(icon) - centre(label)).abs() <= 2.0, "{what}");
                    }
                }
                // The icon and subtitle leave the label on its control's
                // line, or above its control.
                if layout == FormLayout::Stacked {
                    assert!(control.y >= label.y + label.height, "{what}: above");
                } else if layout == FormLayout::Columns {
                    // On one first baseline, exactly as without them.
                    let drop = label.y - control.y;
                    assert_eq!(drop, *plain.get_or_insert(drop), "{what}: the baseline");
                } else {
                    assert!(
                        (centre(label) - centre(control)).abs() <= 2.0,
                        "{what}: beside"
                    );
                }
                if subtitle {
                    let sub = frame_of(&ui, "Shown to others");
                    let sub_text = visible_edges(&ui, visible_text(&ui, "Shown to others")).0;
                    assert!(help.y >= sub.y + sub.height, "{what}: help follows");
                    match layout {
                        FormLayout::Grouped => {
                            assert!(sub.y >= label.y + label.height, "{what}: under the label");
                            assert_eq!(sub_text, label_text, "{what}");
                        }
                        FormLayout::Stacked => {
                            assert!(sub.y >= label.y + label.height, "{what}: under the label");
                            assert!(control.y >= sub.y + sub.height, "{what}: above the control");
                            assert_eq!(sub_text, label_text, "{what}");
                        }
                        FormLayout::Columns => {
                            assert!(sub.y >= control.y + control.height, "{what}: under it");
                            assert_eq!(sub_text, control.x, "{what}");
                        }
                    }
                }
            }
        }
    }
}

/// The three row types take the same two props.
#[test]
fn every_row_type_takes_an_icon_and_a_subtitle() {
    for (name, theme) in IDIOMS {
        for (style, _) in STYLES {
            let ui = run(
                theme(),
                560.0,
                500.0,
                page(style, || {
                    Section::new("Network")
                        .field(
                            Field::toggle("Wi-Fi", signal(true))
                                .icon("globe")
                                .subtitle("Home"),
                        )
                        .row(
                            NavigableRow::new("Bluetooth", || {})
                                .icon(Icon::Link)
                                .subtitle("2 devices")
                                .value("On"),
                        )
                        .content(
                            LabeledContent::new("Disk", || Text::new("256 GB"))
                                .icon(Icon::Folder)
                                .subtitle("Macintosh HD"),
                        )
                }),
            );
            let what = format!("{name} {style:?}");
            assert_eq!(tagged(&ui, tags::FORM_ICON).len(), 3, "{what}");
            for text in ["Home", "2 devices", "Macintosh HD"] {
                let id = visible_text(&ui, text);
                assert_eq!(
                    ui.core().polish_tag(id),
                    Some(tags::FORM_SUBTITLE),
                    "{what}"
                );
            }
            no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
        }
    }
}

/// `leading_edges_align` over the labels of a section where only some rows
/// have an icon, and the separators' edge with them; `PerRow` gives each
/// row its own.
#[test]
fn labels_share_one_edge_beside_icons_unless_asked_per_row() {
    for (name, theme) in IDIOMS {
        for column in [IconColumn::Automatic, IconColumn::PerRow] {
            let theme = theme();
            let what = format!("{name} {column:?}");
            let ui = run(
                theme.clone(),
                560.0,
                500.0,
                page(FormStyle::Grouped, move || {
                    Section::new("Account")
                        .icon_column(column)
                        .field(Field::new("Name", TextInput::new).icon(Icon::User))
                        .field(Field::new("Email", TextInput::new))
                        .content(LabeledContent::new("Plan", || Text::new("Free")))
                }),
            );
            let inset = theme.layout.row_inset_horizontal;
            let room = theme.layout.row_icon_size + theme.space(Space::Control);
            let left = ui.absolute_frame(group_surfaces(&ui)[0]).x;
            let edges: Vec<f32> = ["Name", "Email", "Plan"]
                .iter()
                .map(|t| visible_edges(&ui, visible_text(&ui, t)).0 - left)
                .collect();
            let mut dividers: Vec<Rect> = ui
                .widgets
                .iter()
                .filter(|(id, w)| w.kind == WidgetKind::Divider && !ui.is_hidden(**id))
                .map(|(id, _)| ui.absolute_frame(*id))
                .collect();
            dividers.sort_by(|a, b| a.y.total_cmp(&b.y));
            let separators: Vec<f32> = dividers.iter().map(|d| d.x - left).collect();
            let with = inset + room;
            let (labels, lines) = match column {
                IconColumn::Automatic => (vec![with; 3], vec![with; 2]),
                IconColumn::PerRow => (vec![with, inset, inset], vec![with, inset]),
            };
            assert_eq!(edges, labels, "{what}");
            if theme.layout.row_gap == 0.0 {
                assert_eq!(separators, lines, "{what}: separators");
            }
            if column == IconColumn::Automatic {
                form_columns_align(&ui, FormLayout::Grouped)
                    .unwrap_or_else(|e| panic!("{what}: {e}"));
            }
        }
    }
}

/// Long words in both wrap or are cut, never clipped by a control, and
/// leave it its room.
#[test]
fn long_words_leave_the_control_its_room() {
    const LABEL: &str = "Benutzerkontenverwaltung account recovery";
    const SUBTITLE: &str = "Rechtsschutzversicherungsgesellschaften connected through the \
                            office network and shared with everyone in the building today";
    for (name, theme) in IDIOMS {
        for (style, _) in STYLES {
            for width in [320.0, 480.0, 800.0] {
                let ui = run(
                    theme(),
                    width,
                    600.0,
                    page(style, || {
                        Section::untitled().field(
                            Field::new(LABEL, TextInput::new)
                                .icon(Icon::User)
                                .subtitle(SUBTITLE)
                                .subtitle_lines(0),
                        )
                    }),
                );
                let what = format!("{name} {style:?} at {width}");
                no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
                let control = ui.absolute_frame(ui.only(WidgetKind::TextInput));
                assert!(control.width >= 40.0, "{what}: {control:?}");
                for id in [
                    tagged(&ui, tags::FORM_LABEL)[0],
                    tagged(&ui, tags::FORM_SUBTITLE)[0],
                    tagged(&ui, tags::FORM_ICON)[0],
                ] {
                    let f = ui.absolute_frame(id);
                    let apart = f.x + f.width <= control.x + 0.01
                        || f.y + f.height <= control.y + 0.01
                        || f.y >= control.y + control.height - 0.01;
                    assert!(apart, "{what}: {f:?} over {control:?}");
                    assert!(f.x >= 0.0 && f.x + f.width <= width, "{what}: {f:?}");
                }
            }
        }
    }
}

/// Two lines and an ellipsis by default; any other count, or all, on
/// request.
#[test]
fn a_subtitle_shows_two_lines_unless_told_otherwise() {
    const LONG: &str = "One line of text that is long enough to need a good many lines when \
                        the window is narrow, whatever the platform's font, and then some";
    let mount = |lines: Option<u32>| {
        run(macos(), 300.0, 500.0, move || {
            let mut field = Field::new("Name", TextInput::new).subtitle(LONG);
            if let Some(lines) = lines {
                field = field.subtitle_lines(lines);
            }
            field.into()
        })
    };
    let look = |lines| {
        let ui = mount(lines);
        let id = visible_text(&ui, LONG);
        let w = ui.widget(id);
        (w.line_limit, w.truncation, w.frame.height)
    };
    use crate::protocol::Truncation;
    let (limit, truncation, two) = look(None);
    assert_eq!((limit, truncation), (2, Truncation::End));
    let (limit, _, one) = look(Some(1));
    assert_eq!(limit, 1);
    let (limit, truncation, all) = look(Some(0));
    assert_eq!((limit, truncation), (0, Truncation::None));
    assert!((two - 2.0 * one).abs() <= ROUNDING, "{two} is two of {one}");
    assert!(all > two, "{all} shows more than {two}");
}

/// Subtitle, error, help, in that order; an app's own description wins; a
/// navigable row's button is described by its subtitle; the icon is
/// nowhere in the accessibility tree.
#[test]
fn the_description_is_the_subtitle_then_the_error_then_the_help() {
    let error = signal(None::<String>);
    let subtitle = signal("Connected".to_string());
    for (name, theme) in IDIOMS {
        for (style, _) in STYLES {
            error.set(None);
            subtitle.set("Connected".to_string());
            let mut ui = run(
                theme(),
                560.0,
                500.0,
                page(style, move || {
                    Section::untitled()
                        .field(
                            Field::new("Name", TextInput::new)
                                .icon(Icon::User)
                                .subtitle(subtitle)
                                .error(error)
                                .help("Turn this off to save power."),
                        )
                        .row(
                            NavigableRow::new("Bluetooth", || {})
                                .icon(Icon::Link)
                                .subtitle("2 devices"),
                        )
                }),
            );
            let what = format!("{name} {style:?}");
            let input = ui.only(WidgetKind::TextInput);
            let help = |ui: &HeadlessUi| ui.widgets[&input].a11y_help.clone().unwrap();
            assert_eq!(
                help(&ui),
                "Connected. Turn this off to save power.",
                "{what}"
            );
            error.set(Some("No route.".to_string()));
            ui.flush();
            assert_eq!(
                help(&ui),
                "Connected. No route. Turn this off to save power.",
                "{what}"
            );
            subtitle.set("Connected to Home.".to_string());
            ui.flush();
            assert_eq!(
                help(&ui),
                "Connected to Home. No route. Turn this off to save power.",
                "{what}"
            );
            subtitle.set(String::new());
            ui.flush();
            assert_eq!(
                help(&ui),
                "No route. Turn this off to save power.",
                "{what}"
            );
            let tree = ui.a11y_tree();
            let row = tree
                .lines()
                .find(|l| l.trim().starts_with(r#"button "Bluetooth""#))
                .unwrap_or_else(|| panic!("{what}: no button\n{tree}"));
            assert!(row.contains(r#"help="2 devices""#), "{what}: {row}");
            assert!(!tree.contains("image"), "{what}: a decorative icon\n{tree}");
            assert!(ui.unlabeled_interactive().is_empty(), "{what}");
            assert!(ui.chrome.announcements.is_empty(), "{what}");
        }
    }
    let ui = run(macos(), 400.0, 300.0, || {
        Field::new("Name", || TextInput::new().a11y_help("Mine"))
            .subtitle("Theirs")
            .into()
    });
    let input = ui.widget(ui.only(WidgetKind::TextInput));
    assert_eq!(input.a11y_help.as_deref(), Some("Mine"));
}

/// The batch a signal write causes, applied to `ui` too.
fn batch(ui: &mut HeadlessUi) -> Vec<Mutation> {
    let batch = ui.core().flush();
    ui.apply_mutations(batch.clone());
    batch
}

/// A subtitle that changes sets text (and the description), and one that
/// comes or goes also shows, hides and moves: no widget is created.
#[test]
fn a_live_subtitle_builds_nothing() {
    for (style, _) in STYLES {
        let subtitle = signal("Connected to Home".to_string());
        let mut ui = run(
            macos(),
            560.0,
            400.0,
            page(style, move || {
                Section::untitled()
                    .field(Field::new("Wi-Fi", TextInput::new).subtitle(subtitle))
                    .field(Field::new("Name", TextInput::new))
            }),
        );
        let below = |ui: &HeadlessUi| frame_of(ui, "Name").y;
        let shown = below(&ui);
        subtitle.set("Connected to Work".to_string());
        let patch = batch(&mut ui);
        assert_eq!(patch.len(), 2, "{style:?}: {patch:?}");
        for m in &patch {
            let text = matches!(
                m,
                Mutation::SetProp {
                    prop: Prop::Text(_) | Prop::AccessibilityHelp(_),
                    ..
                }
            );
            assert!(text, "{style:?}: {m:?}");
        }
        for (text, there) in [("", false), ("Off", true), ("", false)] {
            subtitle.set(text.to_string());
            for m in &batch(&mut ui) {
                assert!(
                    matches!(m, Mutation::SetProp { .. } | Mutation::SetFrame { .. }),
                    "{style:?}: {m:?}"
                );
            }
            assert_eq!(
                !tagged(&ui, tags::FORM_SUBTITLE).is_empty(),
                there,
                "{style:?}"
            );
            assert_eq!(below(&ui) == shown, there, "{style:?}: no gap is left");
        }
    }
}

/// An empty subtitle leaves the row as it is without one.
#[test]
fn an_empty_subtitle_takes_no_room() {
    for (name, theme) in IDIOMS {
        for (style, _) in STYLES {
            let frames = |subtitle: bool| {
                let ui = run(
                    theme(),
                    560.0,
                    400.0,
                    page(style, move || {
                        let mut first = Field::new("Name", TextInput::new);
                        if subtitle {
                            first = first.subtitle("");
                        }
                        Section::untitled()
                            .field(first)
                            .field(Field::new("Email", TextInput::new))
                    }),
                );
                tagged(&ui, tags::FORM_CONTROL)
                    .into_iter()
                    .map(|id| ui.absolute_frame(id))
                    .collect::<Vec<_>>()
            };
            assert_eq!(frames(true), frames(false), "{name} {style:?}");
        }
    }
}

/// At most two more widgets for a row with both, whichever presenter and
/// however often it changes; none for a row with neither, whatever its
/// neighbours have.
#[test]
fn a_row_costs_at_most_an_icon_and_a_subtitle() {
    for (style, _) in STYLES {
        let count = |icon: bool, subtitle: bool, rows: usize| {
            run(
                macos(),
                560.0,
                600.0,
                page(style, move || {
                    let mut section = Section::untitled().field(name_row(icon, subtitle));
                    for i in 1..rows {
                        section = section.field(Field::new(format!("Row {i}"), TextInput::new));
                    }
                    section
                }),
            )
            .widgets
            .len()
        };
        let plain = count(false, false, 1);
        assert_eq!(count(true, false, 1), plain + 1, "{style:?}");
        assert_eq!(count(false, true, 1), plain + 1, "{style:?}");
        assert_eq!(count(true, true, 1), plain + 2, "{style:?}");
        assert_eq!(
            count(true, true, 5) - count(true, true, 1),
            count(false, false, 5) - plain,
            "{style:?}: rows with neither"
        );
    }
}

/// A change of idiom, presenter or window width moves the icon and the
/// subtitle and keeps the control: its widget, its draft and its focus.
#[test]
fn a_new_presenter_moves_both_and_keeps_the_control() {
    use crate::theme::FormContext;
    let theme = signal(macos());
    let mut ui = HeadlessUi::new(
        App::new()
            .window(
                Window::new("t", || {
                    Page::new()
                        .child(
                            Form::new()
                                .context(FormContext::Dialog)
                                .field(name_row(true, true)),
                        )
                        .into()
                })
                .size(560.0, 400.0),
            )
            .theme(theme),
    );
    let input = ui.only(WidgetKind::TextInput);
    ui.focus(input);
    ui.type_text(input, "draft");
    let widgets = ui.widgets.len();
    let check = |ui: &HeadlessUi, layout: FormLayout, step: &str| {
        let now = ui.only(WidgetKind::TextInput);
        assert_eq!(
            (now, ui.widgets[&now].text.as_str(), ui.focused()),
            (input, "draft", Some(input)),
            "{step}"
        );
        assert_eq!(ui.widgets.len(), widgets, "{step}: as many widgets");
        let (icon, label) = (icon_frame(ui), frame_of(ui, "Name"));
        assert!(icon.x + icon.width < label.x + label.width, "{step}");
        let (sub, control) = (frame_of(ui, "Shown to others"), ui.absolute_frame(input));
        let above = sub.y + sub.height <= control.y;
        assert_eq!(above, layout == FormLayout::Stacked, "{step}");
    };
    check(&ui, FormLayout::Columns, "macos");
    let window = ui.window_of(input);
    ui.resize(window, 320.0, 400.0);
    check(&ui, FormLayout::Stacked, "narrow");
    ui.resize(window, 560.0, 400.0);
    check(&ui, FormLayout::Columns, "wide");
    for (step, next, layout) in [
        ("gnome", gnome(), FormLayout::Grouped),
        ("windows", windows(), FormLayout::Stacked),
        ("macos again", macos(), FormLayout::Columns),
    ] {
        theme.set(next);
        ui.flush();
        check(&ui, layout, step);
    }
}

type Rows = Signal<Vec<(&'static str, bool)>>;

fn keyed(rows: Rows, extra: bool) -> Section {
    let mut section = Section::new("Devices");
    if extra {
        section = section.field(Field::new("Name", TextInput::new));
    }
    section.rows_keyed(
        move || rows.get(),
        |row| row.0,
        |(name, icon)| {
            let field = Field::new(*name, TextInput::new);
            let field = if *icon { field.icon(Icon::Link) } else { field };
            FormRow::from(field)
        },
    )
}

/// The section's icon column comes with the first keyed row that has an
/// icon and goes with the last, moving every label and keeping every
/// control.
#[test]
fn keyed_rows_bring_and_take_the_icon_column() {
    for (name, theme) in IDIOMS {
        let theme = theme();
        let room = theme.layout.row_icon_size + theme.space(Space::Control);
        let inset = theme.layout.row_inset_horizontal;
        let rows: Rows = signal(vec![("Mouse", false)]);
        let mut ui = run(
            theme.clone(),
            560.0,
            700.0,
            page(FormStyle::Grouped, move || keyed(rows, true)),
        );
        let edges = |ui: &HeadlessUi| -> Vec<f32> {
            let left = ui.absolute_frame(group_surfaces(ui)[0]).x;
            tagged(ui, tags::FORM_LABEL)
                .into_iter()
                .map(|id| visible_edges(ui, id).0 - left)
                .collect()
        };
        let mouse = |ui: &HeadlessUi| tagged(ui, tags::FORM_CONTROL)[1];
        let kept = mouse(&ui);
        ui.type_text(kept, "draft");
        assert_eq!(edges(&ui), [inset; 2], "{name}: no icons");
        rows.set(vec![("Mouse", false), ("Phone", true)]);
        ui.flush();
        assert_eq!(edges(&ui), [inset + room; 3], "{name}: one icon");
        rows.set(vec![("Phone", true), ("Mouse", false), ("Watch", true)]);
        ui.flush();
        assert_eq!(edges(&ui), [inset + room; 4], "{name}: two icons");
        rows.set(vec![("Watch", true), ("Mouse", false)]);
        ui.flush();
        assert_eq!(edges(&ui), [inset + room; 3], "{name}: one again");
        rows.set(vec![("Mouse", false)]);
        ui.flush();
        assert_eq!(edges(&ui), [inset; 2], "{name}: none again");
        assert_eq!(ui.widgets[&kept].text, "draft", "{name}");
        // The same key, with an icon now.
        rows.set(vec![("Mouse", true)]);
        ui.flush();
        assert_eq!(edges(&ui), [inset + room; 2], "{name}: gained");
        assert_eq!(ui.widgets[&kept].text, "draft", "{name}: the control stays");
        no_clipped_text(&ui).unwrap_or_else(|e| panic!("{name}: {e}"));
        // Opened that way, the first frame has the column.
        let opened = run(
            theme,
            560.0,
            700.0,
            page(FormStyle::Grouped, move || keyed(rows, true)),
        );
        assert_eq!(edges(&opened), [inset + room; 2], "{name}: at mount");
    }
}

/// The colour an icon is drawn in, native or drawn.
fn icon_color(ui: &HeadlessUi, id: WidgetId) -> Rgba {
    let w = ui.widget(id);
    match (w.kind, &w.stroke) {
        (WidgetKind::Shape, Some(stroke)) => match stroke.color {
            ColorValue::Rgba(c) => c,
            other => panic!("unresolved {other:?}"),
        },
        _ => w.image_tint.expect("an icon has a tint"),
    }
}

/// `SecondaryLabel` or the app's colour; `TertiaryLabel` while the section
/// is disabled; under a backend with its own icons and one without.
#[test]
fn an_icon_takes_its_colour_and_dims_with_its_section() {
    const OWN: Rgba = Rgba::rgb(9, 8, 7);
    for native in [false, true] {
        let mut caps = headless_capabilities();
        caps.icons = native;
        let enabled = signal(true);
        let (theme, colour) = super::distinct(
            macos(),
            &[ColorToken::SecondaryLabel, ColorToken::TertiaryLabel],
        );
        let mut ui = HeadlessUi::with_capabilities(
            App::new()
                .window(
                    Window::new(
                        "t",
                        page(FormStyle::Grouped, move || {
                            Section::new("Network")
                                .enabled(enabled)
                                .field(Field::new("A", TextInput::new).icon(Icon::User))
                                .field(
                                    Field::new("B", TextInput::new)
                                        .icon(Icon::Link)
                                        .icon_color(OWN),
                                )
                        }),
                    )
                    .size(560.0, 400.0),
                )
                .theme(theme),
            caps,
        );
        let icons = tagged(&ui, tags::FORM_ICON);
        let kind = if native {
            WidgetKind::Image
        } else {
            WidgetKind::Shape
        };
        let look = |ui: &HeadlessUi| -> Vec<Rgba> {
            assert_eq!(tagged(ui, tags::FORM_ICON), icons, "the same widgets");
            icons.iter().map(|id| icon_color(ui, *id)).collect()
        };
        assert!(icons.iter().all(|id| ui.widget(*id).kind == kind));
        assert_eq!(look(&ui), [colour(ColorToken::SecondaryLabel), OWN]);
        enabled.set(false);
        ui.flush();
        assert_eq!(look(&ui), [colour(ColorToken::TertiaryLabel); 2]);
        enabled.set(true);
        ui.flush();
        assert_eq!(look(&ui), [colour(ColorToken::SecondaryLabel), OWN]);
    }
}

/// A platform symbol where the backend has them, the fallback drawing
/// elsewhere.
#[test]
fn a_platform_symbol_falls_back_without_the_capability() {
    for symbols in [true, false] {
        let mut caps = headless_capabilities();
        caps.symbol_images = symbols;
        caps.icons = true;
        let ui = HeadlessUi::with_capabilities(
            App::new().window(Window::new("t", || {
                Field::new("Name", TextInput::new)
                    .icon(RowIcon::Symbol("bolt".into()))
                    .into()
            })),
            caps,
        );
        let icon = ui.widget(tagged(&ui, tags::FORM_ICON)[0]);
        if symbols {
            assert_eq!(icon.symbol.as_deref(), Some("bolt"));
        } else {
            assert_eq!(icon.chrome.icon, Some(FALLBACK_ICON));
        }
        let size = macos().layout.row_icon_size;
        assert_eq!((icon.frame.width, icon.frame.height), (size, size));
    }
}

/// A checkbox shows its own label: its icon stands where the label would,
/// and its subtitle is under it.
#[test]
fn a_control_with_its_own_label_takes_both() {
    for (name, theme) in IDIOMS {
        for (style, _) in STYLES {
            let ui = run(
                theme(),
                560.0,
                400.0,
                page(style, || {
                    Section::untitled()
                        .field(Field::new("Name", TextInput::new))
                        .field(
                            Field::checkbox("Send me news", signal(true))
                                .icon(Icon::Mail)
                                .subtitle("Once a month"),
                        )
                }),
            );
            let what = format!("{name} {style:?}");
            let (icon, sub) = (icon_frame(&ui), frame_of(&ui, "Once a month"));
            let checkbox = ui.absolute_frame(ui.only(WidgetKind::Checkbox));
            assert!(icon.x + icon.width <= checkbox.x, "{what}: before it");
            assert!(sub.y >= checkbox.y + checkbox.height, "{what}: under it");
            if style == FormStyle::Columns {
                let input = ui.absolute_frame(ui.only(WidgetKind::TextInput));
                assert_eq!(checkbox.x, input.x, "{what}: the control column");
            }
            if style != FormStyle::Grouped {
                assert!((centre(icon) - centre(checkbox)).abs() <= 2.0, "{what}");
            }
            no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
        }
    }
}

/// Text at 200%, with the icon size the platform would report for it.
struct Large(crate::theme::Platform);

impl crate::metrics::PlatformMetrics for Large {
    fn control_metrics(
        &self,
        kind: WidgetKind,
        size: crate::protocol::ControlSize,
    ) -> crate::metrics::ControlMetrics {
        crate::metrics::DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> crate::protocol::TextStyle {
        crate::protocol::TextStyle::new(26.0)
    }
    fn system_color(
        &self,
        color: crate::protocol::SystemColor,
        appearance: crate::protocol::Appearance,
    ) -> Rgba {
        crate::metrics::DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> crate::theme::Platform {
        self.0
    }
    fn layout_metrics(&self) -> crate::theme::LayoutMetrics {
        let mut layout = crate::theme::LayoutMetrics::for_platform(self.0);
        layout.row_icon_size *= 2.0;
        layout
    }
}

#[test]
fn at_200_percent_the_icon_grows_and_nothing_is_clipped() {
    use crate::theme::Platform;
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        for (style, _) in STYLES {
            for width in [400.0, 900.0] {
                let ui = HeadlessUi::with_metrics(
                    App::new().window(
                        Window::new(
                            "t",
                            page(style, || {
                                Section::new("Network")
                                    .field(name_row(true, true))
                                    .field(Field::new("Email", TextInput::new))
                            }),
                        )
                        .size(width, 700.0),
                    ),
                    Large(platform),
                );
                let what = format!("{platform:?} {style:?} at {width}");
                let label = ui.widget(visible_text(&ui, "Name"));
                // Through a type scale, so not to the last bit.
                let size = label.font_size.expect("a label has a size");
                assert!((size - 26.0).abs() < 0.01, "{what}: large text, {size}");
                let icon = icon_frame(&ui);
                assert_eq!((icon.width, icon.height), (32.0, 32.0), "{what}");
                no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
            }
        }
    }
}

/// The icon (3:1) and the subtitle (4.5:1, 7:1 at high contrast) read on a
/// group and on a hovered navigable row, as mounted, in every built-in kit
/// at both appearances and contrasts.
#[test]
fn both_read_at_rest_and_hovered_in_every_built_in_kit() {
    use crate::protocol::{Appearance, Environment};
    use crate::theme::kit::built_in_kits;
    use crate::theme::kit::color_space::{composite, contrast_ratio};
    use crate::theme::Platform;
    for kit in built_in_kits() {
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            for appearance in [Appearance::Light, Appearance::Dark] {
                for high in [false, true] {
                    let theme: Theme = kit.build_for(platform);
                    let mut ui = run(theme.clone(), 560.0, 300.0, || {
                        Form::new()
                            .style(FormStyle::Grouped)
                            .row(
                                NavigableRow::new("Bluetooth", || {})
                                    .icon(Icon::Link)
                                    .subtitle("2 devices"),
                            )
                            .into()
                    });
                    ui.set_environment(Environment {
                        increase_contrast: high,
                        ..Environment::default()
                    });
                    ui.set_appearance(appearance);
                    ui.flush();
                    let what = format!("{} {platform:?} {appearance:?} high {high}", kit.name);
                    let row = tagged(&ui, tags::FORM_NAVIGABLE_ROW)[0];
                    let window =
                        match theme.resolve_with(ColorToken::WindowBackground, appearance, high) {
                            ColorValue::Rgba(c) => c,
                            ColorValue::System(s) => {
                                use crate::metrics::{DefaultMetrics, PlatformMetrics};
                                DefaultMetrics.system_color(s, appearance)
                            }
                        };
                    let group = ui.widget(group_surfaces(&ui)[0]).background.unwrap();
                    let group = composite(group, window);
                    for hovered in [false, true] {
                        ui.hover(row, hovered);
                        ui.flush();
                        let wash = ui.widget(row).background.unwrap_or(Rgba::new(0, 0, 0, 0));
                        assert_eq!(wash.a > 0, hovered, "{what}: the hover shows");
                        let fill = composite(wash, group);
                        let ratio = |c: Rgba| contrast_ratio(composite(c, fill), fill);
                        let icon = icon_color(&ui, tagged(&ui, tags::FORM_ICON)[0]);
                        let text = ui.widget(tagged(&ui, tags::FORM_SUBTITLE)[0]);
                        let text = text.text_color.expect("a subtitle has a colour");
                        let min = if high && !theme.high_contrast_follows_os() {
                            7.0
                        } else {
                            4.5
                        };
                        assert!(ratio(icon) >= 3.0, "{what}: icon {:.2}", ratio(icon));
                        assert!(ratio(text) >= min, "{what}: subtitle {:.2}", ratio(text));
                    }
                }
            }
        }
    }
}

/// Clicking the icon or the subtitle of a navigable row presses the row,
/// as clicking its label does.
#[test]
fn a_click_on_either_presses_a_navigable_row() {
    use crate::protocol::PointerButton;
    let presses = signal(0);
    let mut ui = run(
        macos(),
        560.0,
        300.0,
        page(FormStyle::Grouped, move || {
            Section::untitled().row(
                NavigableRow::new("Bluetooth", move || presses.update(|n| *n += 1))
                    .icon(Icon::Link)
                    .subtitle("2 devices"),
            )
        }),
    );
    let row = tagged(&ui, tags::FORM_NAVIGABLE_ROW)[0];
    let window = ui.window_of(row);
    for (i, id) in [
        visible_text(&ui, "Bluetooth"),
        tagged(&ui, tags::FORM_ICON)[0],
        tagged(&ui, tags::FORM_SUBTITLE)[0],
    ]
    .into_iter()
    .enumerate()
    {
        let f = ui.absolute_frame(id);
        let (x, y) = (f.x + f.width.min(20.0) / 2.0, centre(f));
        ui.pointer_down(window, x, y, PointerButton::Primary);
        ui.pointer_up(window, x, y, PointerButton::Primary);
        ui.flush();
        assert_eq!(presses.get(), i + 1);
    }
}

#[test]
fn row_props_are_plain_data_with_sane_defaults() {
    let field = Field::new("Name", TextInput::new);
    assert_eq!(field.props.icon, None);
    assert_eq!(field.props.icon_color, None);
    assert_eq!(field.props.subtitle, None);
    assert_eq!(field.props.subtitle_lines, 2);
    assert_eq!(super::super::FieldProps::default().subtitle_lines, 2);
    let field = field
        .icon("settings")
        .icon_color(ColorToken::Accent)
        .subtitle("s")
        .subtitle_lines(0);
    assert_eq!(field.props.icon, Some(RowIcon::Icon(Icon::Settings)));
    assert_eq!(field.props.icon_color, Some(ColorToken::Accent.into()));
    assert_eq!(field.props.subtitle, Some("s".into()));
    assert_eq!(field.props.subtitle_lines, 0);
    let section = Section::untitled();
    assert_eq!(section.props.icon_column, IconColumn::Automatic);
}

/// While a section is disabled no text of its rows reads stronger than
/// their labels: subtitles, help and values (whatever colour the app gave
/// one, and built late or not) take the label's disabled colour, and only
/// an error keeps its own. In every idiom, kit and presenter, light, dark
/// and at high contrast, and back when the section is enabled.
#[test]
fn a_disabled_sections_text_never_reads_stronger_than_its_labels() {
    use crate::protocol::{Appearance, Environment};
    use crate::theme::kit::built_in_kits;
    use crate::theme::Platform;
    use crate::Dyn;
    const OWN: Rgba = Rgba::rgb(9, 8, 7);
    let mut themes: Vec<(String, Theme)> = IDIOMS
        .iter()
        .map(|(name, theme)| (name.to_string(), theme()))
        .collect();
    for kit in built_in_kits() {
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            themes.push((
                format!("{} {platform:?}", kit.name),
                kit.build_for(platform),
            ));
        }
    }
    for (name, theme) in themes {
        for (style, _) in STYLES {
            for appearance in [Appearance::Light, Appearance::Dark] {
                for high in [false, true] {
                    let enabled = signal(true);
                    let mut ui = run(
                        theme.clone(),
                        560.0,
                        600.0,
                        page(style, move || {
                            Section::new("Account")
                                .enabled(enabled)
                                .field(
                                    Field::new("Name", TextInput::new)
                                        .subtitle("Subtitle")
                                        .help("Help")
                                        .error("Error"),
                                )
                                .row(
                                    NavigableRow::new("Password", || {})
                                        .subtitle("Row subtitle")
                                        .value("Row value"),
                                )
                                .row(LabeledContent::new("Plain", || Text::new("Plain value")))
                                .row(
                                    LabeledContent::new("Coloured", || {
                                        Text::new("Coloured value").color(OWN)
                                    })
                                    .subtitle("Content subtitle"),
                                )
                                .row(LabeledContent::new("Late", || {
                                    Dyn::new(|| {
                                        Text::new("Late value")
                                            .color(ColorToken::SecondaryLabel)
                                            .into()
                                    })
                                }))
                        }),
                    );
                    ui.set_environment(Environment {
                        increase_contrast: high,
                        ..Environment::default()
                    });
                    ui.set_appearance(appearance);
                    ui.flush();
                    let what = format!("{name} {style:?} {appearance:?} high {high}");
                    let colour =
                        |ui: &HeadlessUi, text: &str| ui.widget(visible_text(ui, text)).text_color;
                    let texts = [
                        "Subtitle",
                        "Help",
                        "Row subtitle",
                        "Row value",
                        "Plain value",
                        "Coloured value",
                        "Content subtitle",
                        "Late value",
                    ];
                    let before = texts.map(|t| colour(&ui, t));
                    let error = colour(&ui, "Error");
                    let label = colour(&ui, "Name");
                    assert_eq!(colour(&ui, "Coloured value"), Some(OWN), "{what}");

                    enabled.set(false);
                    ui.flush();
                    let disabled = colour(&ui, "Name");
                    assert!(disabled.is_some() && disabled != label, "{what}: dimmed");
                    for text in texts.iter().chain(&["Password", "Coloured"]) {
                        assert_eq!(colour(&ui, text), disabled, "{what}: {text}");
                    }
                    assert_eq!(colour(&ui, "Error"), error, "{what}: the error");

                    enabled.set(true);
                    ui.flush();
                    assert_eq!(texts.map(|t| colour(&ui, t)), before, "{what}: back");
                }
            }
        }
    }
}

/// A control in a `LabeledContent` draws its own disabled title: the same
/// one as in a `Field`, not the row's.
#[test]
fn a_control_in_a_disabled_row_keeps_its_own_disabled_title() {
    use crate::theme::kit::built_in_kits;
    use crate::theme::Platform;
    use crate::{Button, Checkbox, Row};
    for kit in built_in_kits() {
        let theme = kit.build_for(Platform::MacOS);
        let colours = |in_field: bool| {
            let ui = run(theme.clone(), 560.0, 400.0, move || {
                let controls = || {
                    Row::new()
                        .child(Button::new("Press"))
                        .child(Checkbox::new("Tick"))
                };
                let section = Section::untitled().enabled(false);
                Form::new()
                    .style(FormStyle::Grouped)
                    .section(if in_field {
                        section.field(Field::new("A", controls))
                    } else {
                        section.row(LabeledContent::new("A", controls))
                    })
                    .into()
            });
            ["Press", "Tick"].map(|t| ui.widget(visible_text(&ui, t)).text_color)
        };
        assert_eq!(colours(false), colours(true), "{}", kit.name);
    }
    // Which holds for any surface that acts as a control.
    const OWN: Rgba = Rgba::rgb(9, 8, 7);
    let ui = run(macos(), 560.0, 400.0, || {
        Form::new()
            .section(
                Section::untitled()
                    .enabled(false)
                    .row(LabeledContent::new("A", || {
                        crate::Surface::new()
                            .on_click(|| {})
                            .child(Text::new("Own").color(OWN))
                    })),
            )
            .into()
    });
    assert_eq!(ui.widget(visible_text(&ui, "Own")).text_color, Some(OWN));
}

/// An icon is decoration: whether the platform draws it or the bundled
/// one stands in, assistive technology finds no image without a name.
#[test]
fn an_icon_is_not_in_the_accessibility_tree() {
    for native in [true, false] {
        for style in STYLES.map(|s| s.0) {
            for icon in [Icon::User.into(), RowIcon::Symbol("bolt".into())] {
                let mut caps = headless_capabilities();
                caps.icons = native;
                caps.symbol_images = native;
                let ui = HeadlessUi::with_capabilities(
                    App::new().window(Window::new(
                        "t",
                        page(style, move || {
                            Section::untitled()
                                .field(
                                    Field::new("Name", TextInput::new)
                                        .icon(icon.clone())
                                        .subtitle("Public name"),
                                )
                                .row(NavigableRow::new("Password", || {}).icon(icon.clone()))
                        }),
                    )),
                    caps,
                );
                assert_eq!(tagged(&ui, tags::FORM_ICON).len(), 2);
                let tree = ui.a11y_tree();
                assert!(tree.contains("Name"), "{tree}");
                assert!(
                    !tree.contains("image"),
                    "native {native} {style:?}:\n{tree}"
                );
            }
        }
    }
}

/// `section` in a grouped form `width` wide, with text at 100% under each
/// idiom's theme and at 200% as each platform reports it, and how many
/// times larger than normal its text is.
fn grouped_at(
    width: f32,
    section: impl Fn() -> Section + Clone + 'static,
) -> Vec<(String, f32, HeadlessUi)> {
    use crate::theme::Platform;
    let mut out = Vec::new();
    for (name, theme) in IDIOMS {
        let ui = run(
            theme(),
            width,
            700.0,
            page(FormStyle::Grouped, section.clone()),
        );
        out.push((format!("{name} 100% at {width}"), 1.0, ui));
    }
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let window = Window::new("t", page(FormStyle::Grouped, section.clone()));
        let ui = HeadlessUi::with_metrics(
            App::new().window(window.size(width, 700.0)),
            Large(platform),
        );
        out.push((format!("{platform:?} 200% at {width}"), 2.0, ui));
    }
    out
}

/// The input of the row labelled `label` and whether it is under it.
fn entry_of(ui: &HeadlessUi, label: &str) -> (Rect, bool) {
    let l = frame_of(ui, label);
    let inputs: Vec<Rect> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::TextInput)
        .map(|(id, _)| ui.absolute_frame(*id))
        .collect();
    let beside = inputs
        .iter()
        .find(|i| i.y < l.y + l.height && l.y < i.y + i.height && i.x >= l.x);
    if let Some(input) = beside {
        return (*input, false);
    }
    let below = inputs
        .iter()
        .filter(|i| i.y >= l.y + l.height)
        .min_by(|a, b| a.y.total_cmp(&b.y));
    (*below.expect("an input under the label"), true)
}

/// A grouped row's entry keeps room for some eight characters whatever its
/// label, its text size and the icon column take: the row then puts its
/// label above it, and only that row.
#[test]
fn a_grouped_entry_keeps_a_usable_width_or_goes_under_its_label() {
    const LONG: &str = "Benutzerkontenverwaltung";
    for icon in [false, true] {
        for width in [320.0, 480.0, 800.0] {
            let section = move || {
                let name = Field::new("Name", TextInput::new);
                Section::untitled()
                    .field(Field::new("Authentication", TextInput::new))
                    .field(if icon { name.icon(Icon::User) } else { name })
                    .field(Field::new(LONG, TextInput::new))
            };
            for (what, scale, ui) in grouped_at(width, section) {
                let what = format!("{what} icon {icon}");
                // Four body lines wide: 16 points or more each at 100%.
                let least = 60.0 * scale;
                for label in ["Authentication", "Name", LONG] {
                    let (input, under) = entry_of(&ui, label);
                    assert!(input.width >= least, "{what} {label}: {input:?}");
                    assert!(input.x + input.width <= width, "{what} {label}: {input:?}");
                    if under {
                        let text = visible_edges(&ui, visible_text(&ui, label)).0;
                        assert!((input.x - text).abs() <= 0.01, "{what} {label}: one edge");
                    }
                }
                no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
                if scale == 1.0 || width > 320.0 {
                    assert!(
                        !entry_of(&ui, "Name").1,
                        "{what}: a short label stays beside"
                    );
                }
                if width == 800.0 {
                    assert!(!entry_of(&ui, LONG).1, "{what}: room for both");
                } else if width == 320.0 && scale == 2.0 {
                    assert!(entry_of(&ui, "Authentication").1, "{what}: goes under");
                }
            }
        }
    }
}

/// A row that crosses the limit as its window is resized moves its frames
/// and keeps its widgets, both ways.
#[test]
fn a_resize_across_the_limit_builds_nothing() {
    for (name, theme) in IDIOMS {
        let mut ui = run(
            theme(),
            800.0,
            500.0,
            page(FormStyle::Grouped, || {
                Section::untitled().field(Field::new(
                    "Benutzerkontenverwaltungseinheit",
                    TextInput::new,
                ))
            }),
        );
        let label = "Benutzerkontenverwaltungseinheit";
        let wide = entry_of(&ui, label);
        let ids = (ui.only(WidgetKind::TextInput), visible_text(&ui, label));
        assert!(!wide.1, "{name}: beside");
        ui.resize(crate::protocol::WindowId(1), 280.0, 500.0);
        ui.flush();
        assert!(entry_of(&ui, label).1, "{name}: under");
        assert_eq!(
            ids,
            (ui.only(WidgetKind::TextInput), visible_text(&ui, label))
        );
        ui.resize(crate::protocol::WindowId(1), 800.0, 500.0);
        ui.flush();
        assert_eq!(entry_of(&ui, label), wide, "{name}: back");
    }
}

/// Whether a row stacks follows from its width alone: whatever widths the
/// window went through, down and up, every frame is the one of a form that
/// opened at this width, nothing is outside the window, and the entry keeps
/// its text and focus.
#[test]
fn a_rows_shape_does_not_depend_on_how_it_got_its_width() {
    use crate::theme::Platform;
    use crate::Theme;
    let frames = |ui: &HeadlessUi| {
        let mut all: Vec<_> = ui
            .widgets
            .iter()
            .filter(|(id, _)| !ui.is_hidden(**id))
            .map(|(id, w)| (w.order, w.kind, w.text.clone(), ui.absolute_frame(*id)))
            .collect();
        all.sort_by_key(|w| w.0);
        // The caller types into one entry; frames do not depend on it.
        all.into_iter()
            .map(|(_, kind, text, f)| {
                let text = if kind == WidgetKind::TextInput {
                    String::new()
                } else {
                    text
                };
                (kind, text, f)
            })
            .collect::<Vec<_>>()
    };
    const HEIGHT: f32 = 600.0;
    let mut presentations: Vec<(&str, Theme, Option<Platform>)> = Vec::new();
    for ((name, theme), platform) in
        IDIOMS
            .into_iter()
            .zip([Platform::MacOS, Platform::Windows, Platform::Linux])
    {
        presentations.push((name, theme(), None));
        presentations.push((name, theme(), Some(platform)));
    }
    for (name, theme, large) in presentations {
        for icon in [false, true] {
            let mount = |width: f32| {
                let content = page(FormStyle::Grouped, move || {
                    let field = Field::new("Authentication", TextInput::new);
                    Section::untitled()
                        .field(if icon { field.icon(Icon::User) } else { field })
                        .field(Field::new("Benutzerkonto", TextInput::new))
                });
                match large {
                    None => run(theme.clone(), width, HEIGHT, content),
                    Some(platform) => HeadlessUi::with_metrics(
                        App::new().window(Window::new("t", content).size(width, HEIGHT)),
                        Large(platform),
                    ),
                }
            };
            // The widths the review found, then steps of 7 (so the limit is
            // met from many distances) down and up.
            let down = (0..=68).map(|i| 796.0 - 7.0 * i as f32);
            let up = (0..=68).map(|i| 320.0 + 7.0 * i as f32);
            let widths: Vec<f32> = [800.0, 379.0, 376.0, 320.0, 800.0]
                .into_iter()
                .chain(down)
                .chain(up)
                .collect();
            let mut ui = mount(800.0);
            let input = tagged(&ui, tags::FORM_CONTROL)
                .into_iter()
                .chain(ui.widgets.keys().copied())
                .find(|id| {
                    let w = &ui.widgets[id];
                    w.kind == WidgetKind::TextInput
                        && w.a11y_label.as_deref() == Some("Authentication")
                })
                .expect("the entry");
            ui.focus(input);
            ui.type_text(input, "draft");
            let mut stacked = 0;
            for width in &widths {
                let what = format!("{name} large {} icon {icon} at {width}", large.is_some());
                ui.resize(crate::protocol::WindowId(1), *width, HEIGHT);
                ui.flush();
                let now = frames(&ui);
                assert_eq!(now, frames(&mount(*width)), "{what}");
                for (kind, text, f) in &now {
                    assert!(
                        f.x >= 0.0 && f.x + f.width <= width + 0.01,
                        "{what}: {kind:?} {text:?} {f:?}"
                    );
                }
                stacked += usize::from(entry_of(&ui, "Authentication").1);
                assert_eq!(ui.focused(), Some(input), "{what}");
                assert_eq!(ui.widget(input).text, "draft", "{what}");
            }
            if large.is_some() {
                assert!(stacked > 0 && stacked < widths.len(), "{name}: both shapes");
            }
        }
    }
}

/// Whether the entry of a form in a `Row` is under its label at each of
/// `widths`, for one window resized through them and for a form opened at
/// each. The form is as wide as its content, or with `fill` as its row.
fn shapes_in_a_row(fill: bool, widths: &[f32]) -> (Vec<bool>, Vec<bool>) {
    const LABEL: &str = "Benutzerkontenverwaltungseinheit";
    let mount = |width: f32| {
        run(gnome(), width, 500.0, move || {
            let form = crate::Column::new().child(
                Form::new()
                    .style(FormStyle::Grouped)
                    .field(Field::new(LABEL, TextInput::new)),
            );
            crate::Row::new()
                .child(if fill { form.grow() } else { form })
                .into()
        })
    };
    let mut ui = mount(widths[0]);
    let swept = widths.iter().map(|width| {
        ui.resize(crate::protocol::WindowId(1), *width, 500.0);
        ui.flush();
        entry_of(&ui, LABEL).1
    });
    let swept = swept.collect();
    let fresh = widths.iter().map(|w| entry_of(&mount(*w), LABEL).1);
    (swept, fresh.collect())
}

/// The exception to the rule above: a form that sizes itself to its
/// content has no width of its own to decide from, so once stacked it is
/// as wide as its stacked rows and stays so in a wider window.
#[test]
#[ignore = "W6-M: a content-sized form stays stacked when its window widens"]
fn a_content_sized_forms_shape_does_not_depend_on_how_it_got_its_width() {
    let (swept, fresh) = shapes_in_a_row(false, &[800.0, 280.0, 800.0]);
    assert_eq!(swept, fresh);
}

/// The way round it: let the form fill its row.
#[test]
fn a_form_that_fills_its_row_goes_back_beside_its_labels() {
    let (swept, fresh) = shapes_in_a_row(true, &[800.0, 280.0, 800.0]);
    assert_eq!(swept, fresh);
    assert_eq!(swept, [false, true, false]);
}

/// A form in a disabled row's content is a scope of its own: its controls
/// are disabled with the row, its texts keep their colours, an error above
/// all, also in content built later.
#[test]
fn a_disabled_row_leaves_a_nested_forms_text_its_colours() {
    use crate::Dyn;
    for (name, theme) in IDIOMS {
        for late in [false, true] {
            let enabled = signal(true);
            let mut ui = run(theme(), 560.0, 500.0, move || {
                let nested = || -> View {
                    Form::new()
                        .field(
                            Field::new("Inner", TextInput::new)
                                .help("Inner help")
                                .error("Bad input"),
                        )
                        .row(LabeledContent::new("Inner row", || {
                            Text::new("Inner value")
                        }))
                        .into()
                };
                Form::new()
                    .section(
                        Section::untitled()
                            .enabled(enabled)
                            .row(LabeledContent::new("Outer", move || -> View {
                                if late {
                                    Dyn::new(nested).into()
                                } else {
                                    nested()
                                }
                            })),
                    )
                    .into()
            });
            let what = format!("{name} late {late}");
            let texts = ["Inner", "Bad input", "Inner row", "Inner value"];
            let colours =
                |ui: &HeadlessUi| texts.map(|t| ui.widget(visible_text(ui, t)).text_color);
            let (before, outer) = (
                colours(&ui),
                ui.widget(visible_text(&ui, "Outer")).text_color,
            );
            enabled.set(false);
            ui.flush();
            assert_eq!(colours(&ui), before, "{what}");
            assert_ne!(
                ui.widget(visible_text(&ui, "Outer")).text_color,
                outer,
                "{what}"
            );
            assert!(!ui.widget(ui.only(WidgetKind::TextInput)).enabled, "{what}");
            enabled.set(true);
            ui.flush();
            assert_eq!(colours(&ui), before, "{what}: back");
        }
    }
}

/// The kits' themes on every platform: their entries are drawn, and have a
/// width of their own.
fn kit_themes() -> Vec<(String, Theme)> {
    use crate::theme::Platform;
    let mut themes = Vec::new();
    for kit in crate::theme::kit::built_in_kits() {
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            themes.push((
                format!("{} on {platform:?}", kit.name),
                kit.build_for(platform),
            ));
        }
    }
    themes
}

/// The widths of the text entries, in creation order.
fn entry_widths(ui: &HeadlessUi) -> Vec<f32> {
    let mut entries: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::TextInput)
        .map(|(id, w)| (w.order, ui.absolute_frame(*id).width))
        .collect();
    entries.sort_by_key(|e| e.0);
    entries.into_iter().map(|e| e.1).collect()
}

/// A form sized by its content asks for its entry's own width: a dialog
/// with a text field in it is as wide as the field on its own would be,
/// with the label above or beside it.
#[test]
fn a_content_sized_form_asks_for_its_entrys_own_width() {
    use crate::components::shell::{AlertAction, Dialog};
    use crate::{Column, Row};
    for (name, theme) in kit_themes() {
        let alone = run(theme.clone(), 900.0, 600.0, || {
            Column::new()
                .align(crate::Align::Center)
                .child(Row::new().child(TextInput::new()))
                .into()
        });
        let own = entry_widths(&alone)[0];
        assert!(own > 100.0, "{name}: a width of its own, {own}");
        for style in [FormStyle::Stacked, FormStyle::Columns] {
            let ui = run(theme.clone(), 900.0, 600.0, move || {
                Dialog::new("New", move || {
                    Form::new()
                        .style(style)
                        .field(Field::new("Name", TextInput::new))
                })
                .action(AlertAction::default("OK"))
                .show();
                Text::new("beneath").into()
            });
            let entry = entry_widths(&ui)[0];
            assert!(entry >= own - ROUNDING, "{name} {style:?}: {entry} < {own}");
        }
    }
}

/// Two forms side by side, each growing from its content's width, share
/// the row by it: the entry above whose label stands gets what the entry
/// beside its label does.
#[test]
fn forms_side_by_side_share_the_row_by_their_entries() {
    use crate::components::HStack;
    use crate::Column;
    for (name, theme) in kit_themes() {
        for styles in [
            [FormStyle::Columns, FormStyle::Stacked],
            [FormStyle::Stacked, FormStyle::Columns],
        ] {
            let ui = run(theme.clone(), 640.0, 400.0, move || {
                let form = move |style| {
                    Column::new().grow().child(
                        Form::new()
                            .style(style)
                            .field(Field::new("Name", TextInput::new))
                            .field(Field::new("Email address", TextInput::new)),
                    )
                };
                HStack::new()
                    .spacing(Space::Group)
                    .child(form(styles[0]))
                    .child(form(styles[1]))
                    .into()
            });
            let widths = entry_widths(&ui);
            assert_eq!(widths.len(), 4, "{name}");
            assert!(
                widths.iter().all(|w| (w - widths[0]).abs() <= ROUNDING),
                "{name} {styles:?}: {widths:?}"
            );
        }
    }
}
