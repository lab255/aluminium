//! Composite host tests: ops-only clients against the Rust builders.

use super::*;
use crate::components::content::{Field, Form, Section};
use crate::components::layout::VStack;
use crate::headless::{headless_capabilities, HeadlessUi};
use crate::prelude::*;
use crate::protocol::{ButtonRole, Mutation, NativeParent, WidgetKind, WindowId};
use crate::runtime::tree::{
    AppEvent, EventMask, NodeEventKind, NodeId, NodeKind, Op, OpError, Prop, WindowOptions,
};
use crate::theme::DesignKit;
use crate::tree::store::prop_default;
use crate::UiCore;
use std::cell::RefCell;
use std::rc::Rc;

mod detached;
mod downloads;
mod given;
mod records;
mod rows;
mod split;
mod surface;

// ---------------------------------------------------------------------------
// Helpers

fn create(id: u64, name: &str) -> Op {
    Op::CreateNode {
        id: NodeId(id),
        kind: lookup(name)
            .unwrap_or_else(|| panic!("no kind {name}"))
            .kind
            .node_kind(),
    }
}

fn prop(id: u64, name: &str, value: Value) -> Op {
    Op::SetCompositeProp {
        id: NodeId(id),
        name: name.into(),
        value,
    }
}

fn text(t: &str) -> Value {
    Value::Text(t.into())
}

/// The whole record `subject` of node 1, of the kind `kind`: what `ops` write
/// to it, and nothing for the parts that they leave out. With the ops that
/// write something else, where they stood.
fn whole(kind: &str, subject: u64, maybe: bool, ops: Vec<Op>) -> Vec<Op> {
    let spec = lookup(kind).expect("a kind");
    let mut props: Vec<(String, Value)> = Vec::new();
    let mut entries = Vec::new();
    let mut out = Vec::new();
    let mut at = None;
    for op in ops {
        match op {
            Op::SetCompositeProp { id, name, value }
                if id == NodeId(1) && spec.part(&name).is_some() =>
            {
                at.get_or_insert(out.len());
                props.push((name, value));
            }
            Op::SetContextMenu { entries: menu, .. } => {
                at.get_or_insert(out.len());
                entries = menu;
            }
            op => out.push(op),
        }
    }
    for part in spec.record.iter().filter(|part| **part != "selected") {
        if !props.iter().any(|(name, _)| spec.part(name) == Some(part)) {
            props.push((part.to_string(), Value::Null));
        }
    }
    let record = Op::SetRecord {
        id: NodeId(1),
        subject,
        maybe,
        props,
        menu: entries,
    };
    out.insert(at.unwrap_or(0), record);
    out
}

fn slot(parent: u64, slot: &str, child: u64) -> Op {
    Op::InsertSlotChild {
        parent: NodeId(parent),
        slot: slot.into(),
        child: NodeId(child),
        before: None,
    }
}

fn open(root: u64) -> Op {
    Op::OpenWindow {
        window: WindowId(1),
        options: WindowOptions::new("Settings").size(480.0, 360.0),
        root: NodeId(root),
    }
}

fn kit() -> DesignKit {
    DesignKit::fluent().name("Acceptance").control_height(30.0)
}

/// An ops-only client's headless driver.
fn client(ops: &[Op]) -> HeadlessUi {
    let mut ui = HeadlessUi::from_core(UiCore::new(App::new()), headless_capabilities());
    ui.flush();
    ui.core().apply_ops(ops).unwrap();
    ui.flush();
    // Window reports (appearance) are not what these tests are about;
    // node events at mount are, and stay.
    let events = ui.core().take_app_events();
    let node_events: Vec<AppEvent> = events
        .into_iter()
        .filter(|e| matches!(e, AppEvent::Node { .. }))
        .collect();
    assert!(
        node_events.is_empty(),
        "nothing reports at mount: {node_events:?}"
    );
    ui
}

/// Press the button titled `title`: the native button, or a themed
/// button's surface.
fn press(ui: &mut HeadlessUi, title: &str) {
    let id = ui.find_by_text(title).expect("the button");
    let target = match (ui.widget(id).kind, ui.widget(id).parent) {
        (WidgetKind::Label, NativeParent::SurfaceContent(surface)) => surface,
        _ => id,
    };
    ui.click_id(target);
}

/// The native tree under every window, without widget ids: what a user
/// (and the platform) sees.
fn dump(ui: &HeadlessUi) -> String {
    fn walk(ui: &HeadlessUi, parent: NativeParent, depth: usize, out: &mut String) {
        for id in ui.native_children(parent) {
            let w = ui.widget(id);
            out.push_str(&format!(
                "{:indent$}{:?} {:?} text={:?} placeholder={:?} checked={} value={} \
                 enabled={} items={:?} selected={} bg={:?} border={:?}/{} radius={} \
                 color={:?} font={:?}/{} hidden={} a11y={:?}/{:?} id={:?}\n",
                "",
                w.kind,
                w.frame,
                w.text,
                w.placeholder,
                w.checked,
                w.value,
                w.enabled,
                w.items,
                w.selected,
                w.background,
                w.border_color,
                w.border_width,
                w.corner_radius,
                w.text_color,
                w.font_size,
                w.bold,
                w.hidden,
                w.a11y_label,
                w.a11y_help,
                w.a11y_identifier,
                indent = depth * 2,
            ));
            for nested in [
                NativeParent::ScrollContent(id),
                NativeParent::SurfaceContent(id),
            ] {
                walk(ui, nested, depth + 1, out);
            }
        }
    }
    let mut windows: Vec<WindowId> = ui.windows.keys().copied().collect();
    windows.sort();
    let mut out = String::new();
    for window in windows {
        out.push_str(&format!("window {:?}\n", ui.windows[&window].title));
        walk(ui, NativeParent::Window(window), 1, &mut out);
    }
    out
}

/// The acceptance form, as ops: a VStack holding a Form (one section, two
/// fields) and a default Button, under a DesignKit app theme.
fn form_ops() -> Vec<Op> {
    vec![
        Op::SetTheme {
            target: ThemeTarget::App,
            theme: ThemeSpec::Kit(Box::new(kit())),
        },
        create(1, "VStack"),
        create(2, "Form"),
        create(3, "Section"),
        prop(3, "title", text("Account")),
        create(4, "Field"),
        prop(4, "label", text("Name")),
        prop(4, "help", text("Shown to others.")),
        create(5, "TextInput"),
        prop(5, "placeholder", text("Jane Doe")),
        create(6, "Field"),
        prop(6, "label", text("Notifications")),
        create(7, "Switch"),
        create(8, "Button"),
        prop(8, "label", text("Save")),
        prop(8, "role", text("Default")),
        slot(4, "control", 5),
        slot(6, "control", 7),
        slot(3, "rows", 4),
        slot(3, "rows", 6),
        slot(2, "sections", 3),
        slot(1, "children", 2),
        slot(1, "children", 8),
        Op::Listen {
            id: NodeId(8),
            events: EventMask::INVOKED,
        },
        open(1),
    ]
}

/// The same form in Rust. Its kit is built for the headless backend's
/// platform, as a `SetTheme` kit is (inside the core, for the backend's
/// platform); built before the core, it would take the host's instead.
fn form_app() -> App {
    use crate::metrics::PlatformMetrics;
    let platform = crate::metrics::DefaultMetrics.platform();
    App::new().theme(kit().build_for(platform)).window(
        Window::new("Settings", || {
            VStack::new()
                .child(
                    Form::new().section(
                        Section::new("Account")
                            .field(
                                Field::new("Name", || TextInput::new().placeholder("Jane Doe"))
                                    .help("Shown to others."),
                            )
                            .field(Field::new("Notifications", Switch::new)),
                    ),
                )
                .child(Button::new("Save").role(ButtonRole::Default))
                .into()
        })
        .size(480.0, 360.0),
    )
}

// ---------------------------------------------------------------------------
// Acceptance

#[test]
fn an_ops_client_builds_the_same_native_tree_as_the_rust_builders() {
    let mut ui = client(&form_ops());
    let mut rust = HeadlessUi::new(form_app());
    rust.flush();
    let ops_tree = dump(&ui);
    assert!(ops_tree.contains("Notifications"), "{ops_tree}");
    assert_eq!(ops_tree, dump(&rust));
    // The kit draws the button (the comparison alone would pass if both
    // sides fell back to the platform's).
    let save = ui.find_by_text("Save").expect("the button's title");
    assert_eq!(ui.widget(save).kind, WidgetKind::Label, "drawn by the kit");
    assert!(
        matches!(ui.widget(save).parent, NativeParent::SurfaceContent(_)),
        "on the kit's surface"
    );

    // The button reports Invoked for the composite.
    press(&mut ui, "Save");
    assert_eq!(
        ui.core().take_app_events(),
        [AppEvent::Node {
            id: NodeId(8),
            seq: 0,
            subject: 0,
            kind: NodeEventKind::Invoked,
        }]
    );
}

/// The mutations an op batch causes, applied to `ui` as well.
fn apply_and_take(ui: &mut HeadlessUi, ops: &[Op]) -> Vec<Mutation> {
    ui.core().apply_ops(ops).unwrap();
    let batch = ui.core().flush();
    ui.apply_mutations(batch.clone());
    batch
}

fn only_patches(batch: &[Mutation], what: &str) {
    assert!(!batch.is_empty(), "{what} must change something");
    for m in batch {
        assert!(
            matches!(m, Mutation::SetProp { .. } | Mutation::SetFrame { .. }),
            "{what} may only patch: {m:?}"
        );
    }
}

/// Kit to kit on a mounted subtree only patches, and so does clearing it:
/// back to the app's kit, exactly as before.
#[test]
fn set_theme_on_a_node_re_themes_its_subtree_with_set_prop_and_set_frame_only() {
    let mut ui = client(&form_ops());
    let before = dump(&ui);

    let batch = apply_and_take(
        &mut ui,
        &[Op::SetTheme {
            target: ThemeTarget::Node(NodeId(2)),
            theme: ThemeSpec::Kit(Box::new(DesignKit::aluminium().control_height(40.0))),
        }],
    );
    only_patches(&batch, "re-theming");
    assert!(batch.iter().any(|m| matches!(m, Mutation::SetFrame { .. })));
    assert_ne!(dump(&ui), before);

    let batch = apply_and_take(
        &mut ui,
        &[Op::SetTheme {
            target: ThemeTarget::Node(NodeId(2)),
            theme: ThemeSpec::Inherit,
        }],
    );
    only_patches(&batch, "un-theming");
    assert_eq!(dump(&ui), before, "back to the app's kit");
}

/// System theme to a kit is a tier swap, approved as for builders
/// (WS-2C): the platform's button gives way to the kit's drawn one, so
/// widgets are destroyed and created. Not a patch, by design; back to the
/// system theme swaps again and restores the native button.
#[test]
fn set_theme_from_the_system_theme_to_a_kit_swaps_tiers() {
    let mut ui = client(&[
        create(1, "VStack"),
        create(2, "Button"),
        prop(2, "label", text("Save")),
        slot(1, "children", 2),
        open(1),
    ]);
    let before = dump(&ui);
    assert_eq!(
        ui.widget(ui.find_by_text("Save").unwrap()).kind,
        WidgetKind::Button
    );

    let batch = apply_and_take(
        &mut ui,
        &[Op::SetTheme {
            target: ThemeTarget::Node(NodeId(1)),
            theme: ThemeSpec::Kit(Box::new(DesignKit::aluminium())),
        }],
    );
    assert!(
        batch.iter().any(|m| matches!(m, Mutation::Destroy { .. })),
        "the native button goes: {batch:?}"
    );
    assert!(batch.iter().any(|m| matches!(
        m,
        Mutation::Create {
            kind: WidgetKind::Surface,
            ..
        }
    )));
    let label = ui.find_by_text("Save").unwrap();
    assert_eq!(ui.widget(label).kind, WidgetKind::Label, "drawn by the kit");

    apply_and_take(
        &mut ui,
        &[Op::SetTheme {
            target: ThemeTarget::Node(NodeId(1)),
            theme: ThemeSpec::Inherit,
        }],
    );
    assert_eq!(dump(&ui), before, "the native button is back");
}

// ---------------------------------------------------------------------------
// Props, slots and events

#[test]
fn a_bound_prop_drives_the_control_and_the_users_change_comes_back() {
    let mut ui = client(&[
        create(1, "Switch"),
        prop(1, "on", Value::Bool(true)),
        Op::Listen {
            id: NodeId(1),
            events: EventMask::TOGGLED,
        },
        open(1),
    ]);
    let switch = ui.only(WidgetKind::Switch);
    assert!(ui.widget(switch).checked);
    ui.core()
        .apply_ops(&[prop(1, "on", Value::Bool(false))])
        .unwrap();
    ui.flush();
    assert_eq!(ui.only(WidgetKind::Switch), switch, "updated in place");
    assert!(!ui.widget(switch).checked);
    let echoed = ui.core().take_app_events();
    assert!(
        echoed.is_empty(),
        "the client's own change is not reported: {echoed:?}"
    );

    ui.flip(switch);
    assert_eq!(
        ui.core().take_app_events(),
        [AppEvent::Node {
            id: NodeId(1),
            seq: 0,
            subject: 0,
            kind: NodeEventKind::Toggled(true),
        }]
    );
    // An unbound prop re-renders; the user's value survives it.
    ui.core()
        .apply_ops(&[prop(1, "enabled", Value::Bool(false))])
        .unwrap();
    ui.flush();
    let switch = ui.only(WidgetKind::Switch);
    assert!(ui.widget(switch).checked);
    assert!(!ui.widget(switch).enabled);
}

#[test]
fn a_slotted_primitive_keeps_its_widget_when_its_owner_re_renders() {
    use crate::Prop;
    let mut ui = client(&[
        create(1, "Group"),
        prop(1, "title", text("Status")),
        Op::CreateNode {
            id: NodeId(2),
            kind: NodeKind::Label,
        },
        Op::SetProp {
            id: NodeId(2),
            prop: Prop::Text("Ready".into()),
        },
        slot(1, "children", 2),
        open(1),
    ]);
    let label = ui.find_by_text("Ready").expect("the slotted label");
    ui.core()
        .apply_ops(&[prop(1, "title", text("State"))])
        .unwrap();
    ui.flush();
    assert!(ui.has_text("State"));
    assert_eq!(ui.find_by_text("Ready"), Some(label), "same widget");

    // The client still owns the node: its ops reach the widget.
    ui.core()
        .apply_ops(&[Op::SetProp {
            id: NodeId(2),
            prop: Prop::Text("Done".into()),
        }])
        .unwrap();
    ui.flush();
    assert_eq!(ui.find_by_text("Done"), Some(label));

    // Removing it from the slot removes it from the group.
    ui.core()
        .apply_ops(&[Op::RemoveNode { id: NodeId(2) }])
        .unwrap();
    ui.flush();
    assert!(!ui.has_text("Done"));
    assert!(ui.has_text("State"));
}

/// A list's rows take the line counts the client sets: one line each when
/// unset, every line for 0, and one again for a count that is none.
#[test]
fn a_lists_rows_take_the_clients_line_counts() {
    let limits = |title: Option<i64>, subtitle: Option<i64>| {
        let mut ops = vec![
            create(1, "List"),
            prop(
                1,
                "items",
                Value::List(vec![Value::Record(vec![
                    ("title".into(), text("A title")),
                    ("subtitle".into(), text("A subtitle")),
                ])]),
            ),
        ];
        ops.extend(title.map(|n| prop(1, "titleLines", Value::Int(n))));
        ops.extend(subtitle.map(|n| prop(1, "subtitleLines", Value::Int(n))));
        ops.push(open(1));
        let ui = client(&ops);
        let limit = |text: &str| ui.widgets[&ui.find_by_text(text).unwrap()].line_limit;
        (limit("A title"), limit("A subtitle"))
    };
    assert_eq!(limits(None, None), (1, 1));
    assert_eq!(limits(Some(2), Some(0)), (2, 0));
    assert_eq!(limits(None, Some(3)), (1, 3));
    assert_eq!(limits(Some(-1), None), (1, 1));
}

/// One row may differ from the list's line counts. The counts are numbers:
/// a text there, or a number for a text field, is refused.
#[test]
fn a_row_takes_its_own_line_counts() {
    let item = |title: &str, lines: Vec<(&str, Value)>| {
        let mut fields = vec![
            ("title".to_string(), text(title)),
            ("subtitle".to_string(), text(&format!("{title} more"))),
        ];
        fields.extend(lines.into_iter().map(|(n, v)| (n.to_string(), v)));
        Value::Record(fields)
    };
    let ui = client(&[
        create(1, "List"),
        prop(1, "subtitleLines", Value::Int(3)),
        prop(
            1,
            "items",
            Value::List(vec![
                item("Plain", vec![]),
                item(
                    "Own",
                    vec![
                        ("titleLines", Value::Int(2)),
                        ("subtitleLines", Value::Int(0)),
                    ],
                ),
                item("None", vec![("titleLines", Value::Int(-1))]),
            ]),
        ),
        open(1),
    ]);
    let limit = |text: &str| ui.widgets[&ui.find_by_text(text).unwrap()].line_limit;
    assert_eq!((limit("Plain"), limit("Plain more")), (1, 3));
    assert_eq!((limit("Own"), limit("Own more")), (2, 0));
    assert_eq!((limit("None"), limit("None more")), (1, 3));

    let list = registry().iter().find(|s| s.name == "List").unwrap();
    let items = list.prop("items").unwrap().ty;
    let one = |field: &str, v: Value| {
        items.accepts(&Value::List(vec![Value::Record(vec![(field.into(), v)])]))
    };
    assert!(one("titleLines", Value::Int(2)) && one("titleLines", Value::Null));
    assert!(!one("titleLines", text("2")) && !one("title", Value::Int(2)));
}

/// `gap` and `spacing` are one prop: the last write of either wins.
#[test]
fn gap_and_spacing_are_one_prop() {
    let y = |writes: &[(&str, f64)]| {
        let mut ops = vec![create(1, "VStack")];
        ops.extend(label(2, "one"));
        ops.extend(label(3, "two"));
        ops.extend([slot(1, "children", 2), slot(1, "children", 3)]);
        ops.extend(writes.iter().map(|(n, v)| prop(1, n, Value::Number(*v))));
        ops.push(open(1));
        let ui = client(&ops);
        let frame = |t: &str| ui.absolute_frame(ui.find_by_text(t).unwrap());
        frame("two").y - frame("one").y - frame("one").height
    };
    assert_eq!(y(&[("gap", 30.0)]), 30.0);
    assert_eq!(y(&[("spacing", 30.0)]), 30.0);
    assert_eq!(y(&[("gap", 10.0), ("spacing", 30.0)]), 30.0);
    assert_eq!(y(&[("spacing", 30.0), ("gap", 10.0)]), 10.0);
    // Every kind with one name lists the other.
    for spec in registry() {
        let has = |name: &str| spec.props.iter().any(|p| p.name == name);
        for (gap, spacing) in [
            ("gap", "spacing"),
            ("rowGap", "rowSpacing"),
            ("columnGap", "columnSpacing"),
        ] {
            assert_eq!(has(gap), has(spacing), "{} {gap}", spec.name);
        }
    }
}

/// A log view wraps unless the client turns it off.
#[test]
fn a_log_views_wrap_reaches_the_widget() {
    let wraps = |wrap: Option<bool>| {
        let mut ops = vec![create(1, "LogView")];
        ops.extend(wrap.map(|w| prop(1, "wrap", Value::Bool(w))));
        ops.push(open(1));
        let ui = client(&ops);
        let (_, log) = ui
            .widgets
            .iter()
            .find(|(_, w)| w.kind == crate::protocol::WidgetKind::LogView)
            .expect("a log view");
        log.wrap
    };
    assert!(wraps(None), "the default");
    assert!(wraps(Some(true)));
    assert!(!wraps(Some(false)));
}

/// Click the list row titled `title`.
fn click_row(ui: &mut HeadlessUi, title: &str) {
    use crate::protocol::{Modifiers, PointerButton};
    let tag = crate::components::content::tags::LIST_ROW;
    let id = *ui
        .widgets
        .iter()
        .find(|(id, w)| {
            ui.core().polish_tag(**id) == Some(tag) && w.a11y_label.as_deref() == Some(title)
        })
        .unwrap_or_else(|| panic!("no row {title:?}"))
        .0;
    let f = ui.absolute_frame(id);
    let window = ui.window_of(id);
    let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
    let hit = ui.pointer_down_with(
        window,
        x,
        y,
        PointerButton::Primary,
        Modifiers::default(),
        1,
    );
    assert_eq!(hit, Some(id), "the row takes the press");
    ui.pointer_up(window, x, y, PointerButton::Primary);
}

/// A list reports the user's selections only: not the client's own
/// `selected`, and not its normalisation at mount. Without a `selection`
/// mode it selects nothing, as `List::from_items` does.
#[test]
fn a_list_reports_the_users_selection_not_the_clients() {
    let listen = Op::Listen {
        id: NodeId(1),
        events: EventMask::SELECTION,
    };
    let selected = |keys: &[&str]| AppEvent::Node {
        id: NodeId(1),
        seq: 0,
        subject: 0,
        kind: NodeEventKind::Selected(keys.iter().map(|k| k.to_string()).collect()),
    };
    // `client` asserts nothing was reported at mount.
    let mut ui = client(&[
        create(1, "List"),
        prop(1, "items", rows()),
        prop(1, "selection", text("Single")),
        prop(1, "selected", Value::List(vec![text("b")])),
        listen.clone(),
        open(1),
    ]);
    ui.core()
        .apply_ops(&[prop(1, "selected", Value::List(vec![]))])
        .unwrap();
    ui.flush();
    assert_eq!(ui.core().take_app_events(), [], "the client's own change");
    click_row(&mut ui, "Alpha");
    assert_eq!(ui.core().take_app_events(), [selected(&["a"])]);

    // Unset `selected`, single selection: still nothing at mount.
    let mut ui = client(&[
        create(1, "List"),
        prop(1, "items", rows()),
        prop(1, "selection", text("Single")),
        listen.clone(),
        open(1),
    ]);
    click_row(&mut ui, "Beta");
    assert_eq!(ui.core().take_app_events(), [selected(&["b"])]);

    // The default: no selection.
    let mut ui = client(&[create(1, "List"), prop(1, "items", rows()), listen, open(1)]);
    click_row(&mut ui, "Alpha");
    assert_eq!(ui.core().take_app_events(), []);
}

// ---------------------------------------------------------------------------
// Errors

#[test]
fn bad_composite_ops_are_rejected_with_their_reason() {
    let core = UiCore::new(App::new());
    core.init();
    core.apply_ops(&[create(1, "Button"), create(2, "Field")])
        .unwrap();
    let cases = [
        (
            Op::CreateNode {
                id: NodeId(9),
                kind: NodeKind::Composite(CompositeKind::named("NoSuchKind")),
            },
            OpError::UnknownComposite(CompositeKind::named("NoSuchKind")),
        ),
        (
            prop(1, "nope", Value::Null),
            OpError::UnknownProp {
                id: NodeId(1),
                name: "nope".into(),
            },
        ),
        (
            prop(1, "label", Value::Bool(true)),
            OpError::BadPropValue {
                id: NodeId(1),
                name: "label".into(),
            },
        ),
        (
            prop(1, "role", text("Sideways")),
            OpError::BadPropValue {
                id: NodeId(1),
                name: "role".into(),
            },
        ),
        (
            slot(2, "nope", 1),
            OpError::UnknownSlot {
                id: NodeId(2),
                slot: "nope".into(),
            },
        ),
        (
            slot(2, "control", 2),
            OpError::CannotInsert {
                parent: NodeId(2),
                child: NodeId(2),
            },
        ),
    ];
    for (op, want) in cases {
        assert_eq!(
            core.apply_ops(std::slice::from_ref(&op)),
            Err(want),
            "{op:?}"
        );
    }
    core.apply_ops(&[Op::CreateNode {
        id: NodeId(3),
        kind: NodeKind::Column,
    }])
    .unwrap();
    assert_eq!(
        core.apply_ops(&[prop(3, "label", text("x"))]),
        Err(OpError::NotAComposite(NodeId(3)))
    );
    // A token that does not exist is a bad value, not a silent default.
    assert_eq!(
        core.apply_ops(&[prop(
            1,
            "label",
            Value::Color(ColorSpec::Token("NoSuchToken".into()))
        )]),
        Err(OpError::BadPropValue {
            id: NodeId(1),
            name: "label".into(),
        })
    );
}

#[test]
fn a_standalone_ui_needs_the_runtime_for_composites() {
    let mut ui = crate::runtime::tree::Ui::new();
    assert!(matches!(
        ui.apply(&[create(1, "Button")]),
        Err(OpError::NeedsRuntime(_))
    ));
}

// ---------------------------------------------------------------------------
// Registry

#[test]
fn every_kind_has_a_unique_name_and_tag_and_valid_defaults() {
    let mut names = std::collections::HashSet::new();
    let mut tags = std::collections::HashSet::new();
    for spec in registry() {
        assert!(names.insert(spec.name), "{} registered twice", spec.name);
        assert!(
            tags.insert(spec.kind),
            "{} collides with another tag",
            spec.name
        );
        assert_eq!(spec.kind, CompositeKind::named(spec.name));
        assert!(!spec.doc.is_empty(), "{} has no doc", spec.name);
        let mut props = std::collections::HashSet::new();
        for p in spec.props {
            assert!(
                props.insert(p.name),
                "{}.{} declared twice",
                spec.name,
                p.name
            );
            assert!(
                p.ty.accepts(&p.default.value()),
                "{}.{}'s default has the wrong type",
                spec.name,
                p.name
            );
        }
        for event in spec.events {
            assert!(
                KNOWN_EVENTS.contains(event),
                "{} reports unknown event {event}",
                spec.name
            );
        }
    }
}

const KNOWN_EVENTS: &[&str] = &[
    "Clicked",
    "TextChanged",
    "Submitted",
    "FocusChanged",
    "Toggled",
    "ValueChanged",
    "DateChanged",
    "ColorChanged",
    "SelectionChanged",
    "Invoked",
    "Selected",
    "Activated",
    "Dismissed",
    "SplitChanged",
    "Navigated",
    "TitleChanged",
    "Message",
    "LoadFailed",
    "DownloadRequested",
    "DownloadChanged",
    "DownloadsMissed",
    // A cell grid's (W6-D).
    "CellInput",
    "CellsResized",
    "CellsCleared",
    "SortRequested",
    "ColumnsChanged",
];

/// Builders that are tree-ops primitives already (a `NodeKind` of their
/// own) or that ops express differently, with the reason.
const NOT_COMPOSITES: &[(&str, &str)] = &[
    ("Column", "NodeKind::Column"),
    ("Row", "NodeKind::Row"),
    ("Spacer", "NodeKind::Spacer"),
    ("Scroll", "NodeKind::Scroll"),
    ("Image", "NodeKind::Image"),
    ("TextArea", "NodeKind::TextArea"),
    ("Shape", "NodeKind::Shape"),
    ("str", "NodeKind::Label"),
    ("String", "NodeKind::Label"),
    ("Dyn", "a Rust closure; an ops client re-sends ops instead"),
    ("ThemeScope", "Op::SetTheme on a node"),
];

/// Every public builder that converts into a `View` has a registered
/// composite kind (or is listed in `NOT_COMPOSITES`).
#[test]
fn every_public_component_has_a_composite_kind() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut builders = std::collections::BTreeSet::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if !path.ends_with("tree") {
                    stack.push(path);
                }
                continue;
            }
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let mut lines = source.lines().map(str::trim).peekable();
            while let Some(line) = lines.next() {
                if let Some(rest) = line.strip_prefix("impl") {
                    if let Some((_, after)) = rest.split_once("From<") {
                        // `for View`, `for crate::view::View`, ...
                        let target = after.split_once("> for ").and_then(|(ty, tail)| {
                            let (path, rest) =
                                tail.split_once(|c: char| c.is_whitespace() || c == '{')?;
                            let rest = if tail[path.len()..].starts_with('{') {
                                "{"
                            } else {
                                rest
                            };
                            (path.rsplit("::").next() == Some("View")).then_some((ty, rest))
                        });
                        if let Some((ty, tail)) = target {
                            if tail.trim_start().starts_with('{') && !ty.contains('$') {
                                let ty = ty.trim_start_matches('&').trim_start_matches("'static ");
                                let ty = ty.split('<').next().unwrap();
                                builders.insert(ty.to_string());
                            }
                        }
                    }
                }
                for mac in ["control_view!(", "into_view!("] {
                    if let Some(rest) = line.strip_prefix(mac) {
                        let ty = rest.split([',', ')']).next().unwrap().trim();
                        if !ty.starts_with('$') {
                            builders.insert(ty.to_string());
                        }
                    }
                }
                if line == "stack!(" {
                    // The first line that is not a doc comment names it.
                    for inner in lines.by_ref() {
                        if !inner.starts_with("///") {
                            builders.insert(inner.trim_end_matches(',').to_string());
                            break;
                        }
                    }
                }
            }
        }
    }
    assert!(
        builders.contains("Form") && builders.contains("Button") && builders.contains("VStack")
    );
    let registered: std::collections::HashSet<&str> = registry()
        .iter()
        .map(|s| s.builder.rsplit("::").next().unwrap())
        .collect();
    let missing: Vec<&String> = builders
        .iter()
        .filter(|b| !registered.contains(b.as_str()) && !NOT_COMPOSITES.iter().any(|(n, _)| n == b))
        .collect();
    assert!(
        missing.is_empty(),
        "public builders with no composite kind (register one in components::COMPOSITES): {missing:?}"
    );
}

// ---------------------------------------------------------------------------
// Robustness

/// xorshift64: deterministic, so a failure names its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

/// A value for `ty`, sometimes of the wrong type.
fn random_value(rng: &mut Rng, ty: PropType) -> Value {
    if rng.below(10) == 0 {
        return Value::Int(rng.next() as i64);
    }
    match ty {
        PropType::Bool => Value::Bool(rng.below(2) == 0),
        PropType::Int => Value::Int(rng.below(5) as i64 - 1),
        PropType::Number => Value::Number(rng.below(200) as f64 - 50.0),
        PropType::Text | PropType::OptText => {
            if rng.below(4) == 0 {
                Value::Null
            } else {
                const WORDS: [&str; 5] = ["", "Alpha", "fill", "120", "add"];
                text(WORDS[rng.below(WORDS.len() as u64) as usize])
            }
        }
        PropType::Enum(names) => text(names[rng.below(names.len() as u64) as usize]),
        PropType::Color => Value::Color(match rng.below(3) {
            0 => ColorSpec::Token("Accent".into()),
            1 => ColorSpec::System(crate::protocol::SystemColor::Label),
            _ => ColorSpec::Rgba(crate::protocol::Rgba::rgb(1, 2, 3)),
        }),
        PropType::Length => Value::Length(match rng.below(3) {
            0 => LengthSpec::Space("Related".into(), 1.0),
            1 => LengthSpec::Metric("RowInset".into(), 0.5),
            _ => LengthSpec::Points(8.0),
        }),
        PropType::Insets => match rng.below(2) {
            0 => random_value(rng, PropType::Length),
            _ => Value::Record(vec![
                ("left".into(), Value::Number(4.0)),
                (
                    "top".into(),
                    Value::Length(LengthSpec::Space("Control".into(), 1.0)),
                ),
            ]),
        },
        PropType::TextList => Value::List(vec![text("a"), text("b")]),
        PropType::IntList => Value::List(vec![Value::Int(1), Value::Int(0)]),
        PropType::Records(_) => Value::List(vec![Value::Record(vec![
            ("key".into(), text("k")),
            ("title".into(), text("Row")),
        ])]),
        PropType::Record(_) => Value::Record(vec![
            ("min".into(), Value::Number(rng.below(300) as f64 - 20.0)),
            ("max".into(), Value::Number(rng.below(300) as f64)),
        ]),
    }
}

/// Random batches of composite ops over a few ids never panic the core
/// (every error is a reported `OpError`), and the native tree stays
/// consistent.
#[test]
fn random_composite_batches_never_panic() {
    let registry = registry();
    for seed in 1..=300u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        // The headless backend checks every mutation it applies (live
        // widget ids, parents, no duplicates).
        let mut ui = client(&[]);
        let mut kinds: std::collections::HashMap<u64, &CompositeSpec> = Default::default();
        for _ in 0..100 {
            let id = 1 + rng.below(12);
            let other = 1 + rng.below(12);
            let op = match rng.below(10) {
                0 | 1 => {
                    let spec = *rng.pick(registry);
                    kinds.insert(id, spec);
                    Op::CreateNode {
                        id: NodeId(id),
                        kind: spec.kind.node_kind(),
                    }
                }
                2 => Op::CreateNode {
                    id: NodeId(id),
                    kind: *rng.pick(&[NodeKind::Label, NodeKind::Column, NodeKind::Button]),
                },
                3 | 4 => match kinds.get(&id).filter(|s| !s.props.is_empty()) {
                    Some(spec) => {
                        let p = rng.pick(spec.props);
                        prop(id, p.name, random_value(&mut rng, p.ty))
                    }
                    None => prop(id, "label", text("x")),
                },
                5 | 6 => match kinds.get(&id).filter(|s| !s.slots.is_empty()) {
                    Some(spec) => slot(id, rng.pick(spec.slots).name, other),
                    None => slot(id, "children", other),
                },
                7 => Op::RemoveNode { id: NodeId(id) },
                8 => Op::SetTheme {
                    target: *rng.pick(&[
                        ThemeTarget::App,
                        ThemeTarget::Node(NodeId(id)),
                        ThemeTarget::Window(WindowId(1)),
                    ]),
                    theme: rng
                        .pick(&[
                            ThemeSpec::Inherit,
                            ThemeSpec::Preset(ThemePreset::Fluent),
                            ThemeSpec::Kit(Box::new(kit())),
                        ])
                        .clone(),
                },
                _ => match rng.below(5) {
                    3 | 4 => Op::SetProp {
                        id: NodeId(id),
                        prop: rng
                            .pick(&[
                                Prop::Hidden(true),
                                Prop::Hidden(false),
                                Prop::Tooltip("tip".into()),
                                Prop::AccessibilityLabel(String::new()),
                                Prop::AccessibilityIdentifier("id".into()),
                            ])
                            .clone(),
                    },
                    0 => Op::CloseWindow {
                        window: WindowId(1),
                    },
                    1 => Op::InsertChild {
                        parent: NodeId(id),
                        child: NodeId(other),
                        before: None,
                    },
                    _ => open(id),
                },
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = ui.core().apply_ops(std::slice::from_ref(&op));
                ui.flush();
            }));
            assert!(result.is_ok(), "seed {seed}: {op:?} panicked");
            if let Op::RemoveNode { id } = op {
                kinds.remove(&id.0);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Review fixes (PR #49)

fn label(id: u64, text: &str) -> Vec<Op> {
    use crate::Prop;
    vec![
        Op::CreateNode {
            id: NodeId(id),
            kind: NodeKind::Label,
        },
        Op::SetProp {
            id: NodeId(id),
            prop: Prop::Text(text.into()),
        },
    ]
}

/// Moving a slotted node within its slot keeps every node alive (a
/// re-render's tail removal must rescue directly slotted children too).
#[test]
fn reordering_a_slot_keeps_its_children() {
    let mut ops = vec![create(1, "VStack")];
    ops.extend(label(2, "A"));
    ops.extend(label(3, "B"));
    ops.extend([slot(1, "children", 2), slot(1, "children", 3), open(1)]);
    let mut ui = client(&ops);
    ui.core()
        .apply_ops(&[Op::InsertSlotChild {
            parent: NodeId(1),
            slot: "children".into(),
            child: NodeId(3),
            before: Some(NodeId(2)),
        }])
        .unwrap();
    ui.flush();
    let window = *ui.windows.keys().next().unwrap();
    let order: Vec<String> = ui
        .native_children(NativeParent::Window(window))
        .into_iter()
        .map(|w| ui.widget(w).text.clone())
        .collect();
    assert_eq!(order, ["B", "A"]);
    // Both nodes are still the client's.
    use crate::Prop;
    ui.core()
        .apply_ops(&[Op::SetProp {
            id: NodeId(2),
            prop: Prop::Text("A2".into()),
        }])
        .unwrap();
    ui.flush();
    assert!(ui.has_text("A2"));
}

/// A C host may prepare its first ops before declaring capabilities and
/// calling `init`: composites expand with the backend's capabilities, not
/// the defaults (a WebView mounts natively, not as its fallback label).
#[test]
fn composites_prepared_before_the_capabilities_use_them() {
    let core = UiCore::new(App::new());
    core.apply_ops(&[
        create(1, "WebView"),
        prop(1, "url", text("https://example.com/")),
        open(1),
    ])
    .unwrap();
    core.set_capabilities(headless_capabilities());
    let batch = core.init();
    let kinds: Vec<WidgetKind> = batch
        .iter()
        .filter_map(|m| match m {
            Mutation::Create { kind, .. } => Some(*kind),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, [WidgetKind::WebView], "{batch:?}");
}

/// Capabilities declared again after composites expanded re-render them.
#[test]
fn new_capabilities_re_render_expanded_composites() {
    let core = UiCore::new(App::new());
    core.set_capabilities(crate::protocol::Capabilities::default());
    core.init();
    core.apply_ops(&[create(1, "WebView"), open(1)]).unwrap();
    let first = core.flush();
    assert!(!first.iter().any(|m| matches!(
        m,
        Mutation::Create {
            kind: WidgetKind::WebView,
            ..
        }
    )));
    core.set_capabilities(headless_capabilities());
    let batch = core.flush();
    assert!(
        batch.iter().any(|m| matches!(
            m,
            Mutation::Create {
                kind: WidgetKind::WebView,
                ..
            }
        )),
        "{batch:?}"
    );
}

fn set_text(id: u64, text: &str, seq: u64) -> Op {
    Op::SetText {
        id: NodeId(id),
        text: text.into(),
        seq,
    }
}

/// A text composite's events come from its editor: the composition state
/// and edit count are the native editor's, and `SetText` on the
/// composite's id answers them as on a primitive, stale answers dropped.
#[test]
fn a_text_composite_reports_its_editors_composition_and_edit_count() {
    for name in ["TextInput", "SecureInput", "SearchField"] {
        let mut ui = client(&[
            create(1, name),
            Op::Listen {
                id: NodeId(1),
                events: EventMask::TEXT,
            },
            open(1),
        ]);
        let kind = if name == "SecureInput" {
            WidgetKind::SecureInput
        } else {
            WidgetKind::TextInput
        };
        let input = ui.only(kind);
        let changed = |seq, text: &str, composing| AppEvent::Node {
            id: NodeId(1),
            seq,
            subject: 0,
            kind: NodeEventKind::TextChanged {
                text: text.into(),
                composing,
            },
        };

        ui.compose_text(input, "ni");
        assert_eq!(
            ui.core().take_app_events(),
            [changed(1, "ni", true)],
            "{name}: composing"
        );
        ui.commit_text(input, "你");
        assert_eq!(
            ui.core().take_app_events(),
            [changed(2, "你", false)],
            "{name}: committed"
        );

        // A current answer reaches the editor.
        ui.core().apply_ops(&[set_text(1, "你好", 2)]).unwrap();
        ui.flush();
        assert_eq!(ui.widget(input).text, "你好", "{name}: current answer");

        // The user typed again: an answer to the older edit is stale.
        ui.type_text(input, "abc");
        assert_eq!(ui.core().take_app_events(), [changed(3, "abc", false)]);
        ui.core().apply_ops(&[set_text(1, "stale", 2)]).unwrap();
        ui.flush();
        assert_eq!(ui.widget(input).text, "abc", "{name}: stale answer dropped");
        ui.core().apply_ops(&[set_text(1, "fresh", 3)]).unwrap();
        ui.flush();
        assert_eq!(ui.widget(input).text, "fresh", "{name}: current again");
    }

    // A composite with no text refuses it.
    let ui = client(&[create(1, "Switch"), open(1)]);
    assert_eq!(
        ui.core().apply_ops(&[set_text(1, "x", 0)]),
        Err(OpError::UnknownProp {
            id: NodeId(1),
            name: "text".into()
        })
    );
}

/// A composite rendered inside its owner (a text input in a field in a
/// form) has no expansion of its own: `Focus` on its id still reaches
/// its control.
#[test]
fn focus_reaches_a_composite_rendered_inside_its_owner() {
    let mut ui = client(&form_ops());
    let input = ui.only(WidgetKind::TextInput);
    assert_ne!(ui.focused(), Some(input));
    ui.core().apply_ops(&[Op::Focus { id: NodeId(5) }]).unwrap();
    ui.flush();
    assert_eq!(ui.focused(), Some(input));

    // Before the control is mounted, the request waits for it.
    let mut ui = client(&[create(1, "TextInput"), Op::Focus { id: NodeId(1) }, open(1)]);
    ui.flush();
    assert_eq!(ui.focused(), Some(ui.only(WidgetKind::TextInput)));
}

/// `Focus` on a composite its owner reads as data (a field in a form)
/// reaches the first focusable control in its slots.
#[test]
fn focus_on_a_field_reaches_its_control() {
    let mut ui = client(&form_ops());
    let input = ui.only(WidgetKind::TextInput);
    assert_ne!(ui.focused(), Some(input));
    ui.core().apply_ops(&[Op::Focus { id: NodeId(4) }]).unwrap();
    ui.flush();
    assert_eq!(ui.focused(), Some(input));
}

/// `SetTheme` on a section a form reads as data reaches its fields'
/// controls; clearing it restores the form's look exactly.
#[test]
fn set_theme_reaches_a_section_read_as_data_by_its_form() {
    let mut ui = client(&form_ops());
    let before = dump(&ui);
    let save = ui.widget(ui.find_by_text("Save").unwrap()).frame;
    ui.core()
        .apply_ops(&[Op::SetTheme {
            target: ThemeTarget::Node(NodeId(3)),
            theme: ThemeSpec::Kit(Box::new(kit().control_height(64.0).name("Tall"))),
        }])
        .unwrap();
    ui.flush();
    assert_ne!(dump(&ui), before, "the section's controls must change");
    // Its field's control looks as it does with the theme on the field.
    let mut by_field = client(&form_ops());
    by_field
        .core()
        .apply_ops(&[Op::SetTheme {
            target: ThemeTarget::Node(NodeId(4)),
            theme: ThemeSpec::Kit(Box::new(kit().control_height(64.0).name("Tall"))),
        }])
        .unwrap();
    by_field.flush();
    let input = |ui: &HeadlessUi| {
        let w = ui.widget(ui.only(WidgetKind::TextInput));
        (w.frame.width, w.frame.height, w.font_size, w.corner_radius)
    };
    assert_eq!(input(&ui), input(&by_field));

    ui.core()
        .apply_ops(&[Op::SetTheme {
            target: ThemeTarget::Node(NodeId(3)),
            theme: ThemeSpec::Inherit,
        }])
        .unwrap();
    ui.flush();
    assert_eq!(dump(&ui), before);
    assert_eq!(ui.widget(ui.find_by_text("Save").unwrap()).frame, save);
}

/// `SetTheme` on a pane a split view reads as data reaches its content:
/// the system theme on a pane in a kit split view gives native controls.
#[test]
fn set_theme_reaches_a_pane_read_as_data_by_its_split_view() {
    let mut ui = client(&[
        Op::SetTheme {
            target: ThemeTarget::App,
            theme: ThemeSpec::Kit(Box::new(kit())),
        },
        create(1, "SplitView"),
        create(2, "Pane"),
        create(3, "Button"),
        prop(3, "label", text("Save")),
        slot(2, "content", 3),
        slot(1, "panes", 2),
        open(1),
    ]);
    let kind = |ui: &HeadlessUi| ui.widget(ui.find_by_text("Save").unwrap()).kind;
    assert_ne!(
        kind(&ui),
        WidgetKind::Button,
        "the kit draws its own button"
    );
    ui.core()
        .apply_ops(&[Op::SetTheme {
            target: ThemeTarget::Node(NodeId(2)),
            theme: ThemeSpec::System,
        }])
        .unwrap();
    ui.flush();
    assert_eq!(kind(&ui), WidgetKind::Button);
}

/// A field a form reads as data never expands on its own: `SetTheme` on
/// it still re-themes its control (the row's label follows the form), and
/// clearing it restores the form's look exactly.
#[test]
fn set_theme_reaches_a_field_read_as_data_by_its_form() {
    let mut ui = client(&form_ops());
    let before = dump(&ui);
    let input = ui.only(WidgetKind::TextInput);
    let other = ui.find_by_text("Notifications").expect("the other field");
    let other_frame = ui.widget(other).frame;
    assert_eq!(ui.widget(input).a11y_label.as_deref(), Some("Name"));

    ui.core()
        .apply_ops(&[Op::SetTheme {
            target: ThemeTarget::Node(NodeId(4)),
            theme: ThemeSpec::Kit(Box::new(kit().control_height(44.0).name("Tall"))),
        }])
        .unwrap();
    ui.flush();
    let themed = dump(&ui);
    assert_ne!(themed, before, "the field's control must change");
    let input = ui.only(WidgetKind::TextInput);
    assert_eq!(
        ui.widget(input).a11y_label.as_deref(),
        Some("Name"),
        "still labelled by its field"
    );
    let other = ui.find_by_text("Notifications").expect("the other field");
    assert_eq!(
        ui.widget(other).frame,
        other_frame,
        "the other field keeps the form's theme"
    );

    ui.core()
        .apply_ops(&[Op::SetTheme {
            target: ThemeTarget::Node(NodeId(4)),
            theme: ThemeSpec::Inherit,
        }])
        .unwrap();
    ui.flush();
    assert_eq!(dump(&ui), before);
}

/// A composite drawn inside another has no node of its own there. The theme
/// set on it still reaches what is below a plain container in its slots, set
/// before the window opens or after, and until it is cleared.
#[test]
fn set_theme_on_an_inner_composite_reaches_what_a_container_in_it_holds() {
    let theme = |theme| Op::SetTheme {
        target: ThemeTarget::Node(NodeId(2)),
        theme,
    };
    let kind = |ui: &HeadlessUi, title| ui.widget(ui.find_by_text(title).unwrap()).kind;
    let mut ui = client(&[
        create(1, "VStack"),
        create(2, "VStack"),
        create(3, "Group"),
        column(4),
        create(5, "Button"),
        prop(5, "label", text("Inside")),
        create(6, "Button"),
        prop(6, "label", text("Outside")),
        theme(ThemeSpec::Kit(Box::new(kit()))),
        insert(4, 5),
        slot(3, "children", 4),
        slot(2, "children", 3),
        slot(1, "children", 2),
        slot(1, "children", 6),
        open(1),
    ]);
    assert_eq!(kind(&ui, "Inside"), WidgetKind::Label, "drawn by the kit");
    assert_eq!(kind(&ui, "Outside"), WidgetKind::Button);
    let mut set = |spec| {
        ui.core().apply_ops(&[theme(spec)]).unwrap();
        ui.flush();
        assert_eq!(kind(&ui, "Outside"), WidgetKind::Button);
        kind(&ui, "Inside")
    };
    assert_eq!(set(ThemeSpec::Inherit), WidgetKind::Button);
    assert_eq!(set(ThemeSpec::Kit(Box::new(kit()))), WidgetKind::Label);
}

// ---------------------------------------------------------------------------
// Token styles

fn column(id: u64) -> Op {
    Op::CreateNode {
        id: NodeId(id),
        kind: NodeKind::Column,
    }
}

fn insert(parent: u64, child: u64) -> Op {
    Op::InsertChild {
        parent: NodeId(parent),
        child: NodeId(child),
        before: None,
    }
}

fn gap_style(gap: crate::theme::Length) -> Op {
    let mut style = crate::style::Style::default();
    style.set_gap(gap);
    Op::SetStyle {
        id: NodeId(1),
        style,
    }
}

/// Node 1, a column of the labels "first" and "second".
fn two_labels() -> Vec<Op> {
    let mut ops = vec![column(1)];
    ops.extend(label(2, "first"));
    ops.extend(label(3, "second"));
    ops.extend([insert(1, 2), insert(1, 3)]);
    ops
}

/// The gap between the labels "first" and "second".
fn label_gap(ui: &HeadlessUi) -> f32 {
    let first = ui.widget(ui.find_by_text("first").unwrap()).frame;
    let second = ui.widget(ui.find_by_text("second").unwrap()).frame;
    second.y - (first.y + first.height)
}

/// A style in points replaces a token style for good: a later theme
/// change must not bring the token back.
#[test]
fn a_points_style_replaces_a_token_style_for_good() {
    let mut ops = two_labels();
    ops.extend([gap_style(Space::Group.into()), open(1)]);
    let mut ui = client(&ops);
    ui.core()
        .apply_ops(&[gap_style(crate::theme::Length::Points(52.0))])
        .unwrap();
    ui.flush();
    assert_eq!(label_gap(&ui), 52.0);

    ui.core()
        .apply_ops(&[Op::SetTheme {
            target: ThemeTarget::App,
            theme: ThemeSpec::Kit(Box::new(kit())),
        }])
        .unwrap();
    ui.flush();
    assert_eq!(label_gap(&ui), 52.0, "the old token effect must be gone");
}

/// A token style resolves against the theme of where the node is placed,
/// whether it was set before or after the node was attached there.
#[test]
fn a_token_style_resolves_where_its_node_is_attached() {
    let themed_parent = |style_first: bool| {
        let mut ops = vec![
            column(10),
            Op::SetTheme {
                target: ThemeTarget::Node(NodeId(10)),
                theme: ThemeSpec::Kit(Box::new(DesignKit::aluminium())),
            },
        ];
        ops.extend(two_labels());
        let style = gap_style(Space::Group.into());
        if style_first {
            ops.extend([style, insert(10, 1), open(10)]);
        } else {
            ops.extend([insert(10, 1), open(10), style]);
        }
        label_gap(&client(&ops))
    };
    let mut ops = two_labels();
    ops.extend([gap_style(Space::Group.into()), open(1)]);
    let unthemed = label_gap(&client(&ops));
    let after = themed_parent(false);
    assert_ne!(after, unthemed, "the kit's group spacing differs");
    assert_eq!(themed_parent(true), after);
}

/// The system metrics, with `group` spacing.
struct Spaced(f32);

impl crate::metrics::PlatformMetrics for Spaced {
    fn control_metrics(
        &self,
        kind: WidgetKind,
        size: crate::protocol::ControlSize,
    ) -> crate::metrics::ControlMetrics {
        crate::metrics::DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> crate::protocol::TextStyle {
        crate::metrics::DefaultMetrics.body_font()
    }
    fn system_color(
        &self,
        color: crate::protocol::SystemColor,
        appearance: crate::protocol::Appearance,
    ) -> crate::protocol::Rgba {
        crate::metrics::DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> crate::theme::Platform {
        crate::theme::Platform::current()
    }
    fn layout_metrics(&self) -> crate::theme::LayoutMetrics {
        let mut layout = crate::theme::LayoutMetrics::for_platform(self.platform());
        layout.group = self.0;
        layout
    }
}

/// New metrics re-theme what an ops client built under the system theme,
/// as they do a builder window: a token gap and a `VStack` follow.
#[test]
fn new_metrics_re_theme_an_ops_window() {
    let mut ops = vec![create(1, "VStack")];
    ops.extend(label(2, "first"));
    ops.extend(label(3, "second"));
    ops.extend([slot(1, "children", 2), slot(1, "children", 3)]);
    let group = Value::Length(LengthSpec::Space("Group".into(), 1.0));
    ops.extend([prop(1, "spacing", group), open(1)]);
    let mut ui = HeadlessUi::from_core(UiCore::new(App::new()), headless_capabilities());
    ui.core().set_metrics(Spaced(10.0));
    ui.flush();
    ui.core().apply_ops(&ops).unwrap();
    ui.flush();
    assert_eq!(label_gap(&ui), 10.0);

    ui.core().set_metrics(Spaced(30.0));
    ui.flush();
    assert_eq!(label_gap(&ui), 30.0);
}

/// An explicit `ThemeSpec::System` follows new metrics too, under a kit
/// app theme that does not.
#[test]
fn new_metrics_re_theme_an_explicit_system_theme() {
    let mut ops = vec![
        Op::SetTheme {
            target: ThemeTarget::App,
            theme: ThemeSpec::Kit(Box::new(kit())),
        },
        create(1, "VStack"),
    ];
    ops.extend(label(2, "first"));
    ops.extend(label(3, "second"));
    ops.extend([slot(1, "children", 2), slot(1, "children", 3)]);
    let group = Value::Length(LengthSpec::Space("Group".into(), 1.0));
    ops.extend([
        prop(1, "spacing", group),
        Op::SetTheme {
            target: ThemeTarget::Node(NodeId(1)),
            theme: ThemeSpec::System,
        },
        open(1),
    ]);
    let mut ui = HeadlessUi::from_core(UiCore::new(App::new()), headless_capabilities());
    ui.core().set_metrics(Spaced(10.0));
    ui.flush();
    ui.core().apply_ops(&ops).unwrap();
    ui.flush();
    assert_eq!(label_gap(&ui), 10.0);

    ui.core().set_metrics(Spaced(30.0));
    ui.flush();
    assert_eq!(label_gap(&ui), 30.0);
}

// ---------------------------------------------------------------------------
// Lifetimes

/// Setting and clearing op themes, and opening and closing client
/// windows, leave no signals, effects or scopes behind.
#[test]
fn theme_cycles_and_window_cycles_do_not_accumulate_reactive_state() {
    use crate::reactive::live_counts;
    let mut ui = client(&form_ops());
    let kit_on = |target| Op::SetTheme {
        target,
        theme: ThemeSpec::Kit(Box::new(DesignKit::aluminium())),
    };
    let kit_off = |target| Op::SetTheme {
        target,
        theme: ThemeSpec::Inherit,
    };
    let cycle = |ui: &mut HeadlessUi, i: u64| {
        let window = WindowId(100 + i as u32);
        let root = 1000 + i;
        ui.core()
            .apply_ops(&[
                kit_on(ThemeTarget::Node(NodeId(2))),
                kit_on(ThemeTarget::Window(WindowId(1))),
                create(root, "VStack"),
                Op::OpenWindow {
                    window,
                    options: WindowOptions::new("Extra").size(200.0, 100.0),
                    root: NodeId(root),
                },
                kit_on(ThemeTarget::Window(window)),
            ])
            .unwrap();
        ui.flush();
        ui.core()
            .apply_ops(&[
                kit_off(ThemeTarget::Node(NodeId(2))),
                kit_off(ThemeTarget::Window(WindowId(1))),
                Op::CloseWindow { window },
            ])
            .unwrap();
        ui.flush();
    };
    cycle(&mut ui, 0);
    let warm = live_counts();
    for i in 1..=100 {
        cycle(&mut ui, i);
    }
    assert_eq!(live_counts(), warm, "(signals, effects, scopes)");
}

// ---------------------------------------------------------------------------
// Defaults

fn row(key: &str, title: &str) -> Value {
    Value::Record(vec![
        ("key".into(), text(key)),
        ("title".into(), text(title)),
    ])
}

fn rows() -> Value {
    Value::List(vec![row("a", "Alpha"), row("b", "Beta")])
}

fn rust_rows() -> Vec<crate::components::content::ListItem<String>> {
    use crate::components::content::{ListItem, ListRowProps};
    vec![
        ListItem::new("a".to_string(), ListRowProps::new("Alpha")),
        ListItem::new("b".to_string(), ListRowProps::new("Beta")),
    ]
}

/// A kind with only its required props set builds what its Rust builder
/// builds with its defaults, and its slots fill the builder's slots: the
/// registry's defaults and slots cannot drift from the builders'.
#[test]
fn every_kind_with_default_props_matches_its_rust_builders_defaults() {
    use crate::components::content::{Banner, EmptyState, Group, List, ProgressView, Severity};
    type Rust = fn() -> View;
    let cases: Vec<(&str, Vec<Op>, Rust)> = vec![
        (
            "Button",
            vec![create(1, "Button"), prop(1, "label", text("OK"))],
            || Button::new("OK").into(),
        ),
        (
            "Text",
            vec![create(1, "Text"), prop(1, "text", text("Plain"))],
            || Text::new("Plain").into(),
        ),
        ("TextInput", vec![create(1, "TextInput")], || {
            TextInput::new().into()
        }),
        (
            "Checkbox",
            vec![create(1, "Checkbox"), prop(1, "label", text("Agree"))],
            || Checkbox::new("Agree").into(),
        ),
        ("Slider", vec![create(1, "Slider")], || {
            Slider::new(0.0, 1.0).into()
        }),
        // Unset, a picker shows now: the headless clock's.
        ("DatePicker", vec![create(1, "DatePicker")], || {
            DatePicker::new(signal("2026-01-15".parse().unwrap())).into()
        }),
        (
            "DatePicker, optional",
            vec![
                create(1, "DatePicker"),
                prop(1, "optional", Value::Bool(true)),
            ],
            || DatePicker::optional(signal(None)).into(),
        ),
        ("TimePicker", vec![create(1, "TimePicker")], || {
            TimePicker::new(signal("09:30".parse().unwrap())).into()
        }),
        (
            "DateTimePicker",
            vec![
                create(1, "DateTimePicker"),
                prop(1, "pickerStyle", text("Calendar")),
            ],
            || {
                DateTimePicker::new(signal("2026-01-15T09:30".parse().unwrap()))
                    .style(DatePickerStyle::Calendar)
                    .into()
            },
        ),
        ("ColorPicker", vec![create(1, "ColorPicker")], || {
            ColorPicker::new(signal(Rgba::rgb(0, 0, 0))).into()
        }),
        (
            "ColorPicker, in the page",
            vec![
                create(1, "ColorPicker"),
                prop(1, "value", text("#33669980")),
                prop(1, "pickerStyle", text("Inline")),
                prop(1, "alpha", Value::Bool(true)),
                prop(1, "palette", swatches(&[("#c33", Some("Urgent"))])),
                prop(1, "hexField", text("No")),
            ],
            || {
                ColorPicker::new(signal(Rgba::new(0x33, 0x66, 0x99, 0x80)))
                    .style(ColorPickerStyle::Inline)
                    .alpha(true)
                    .palette_named([(Rgba::rgb(0xCC, 0x33, 0x33), "Urgent")])
                    .hex_field(false)
                    .into()
            },
        ),
        ("ProgressView", vec![create(1, "ProgressView")], || {
            ProgressView::new(0.0).into()
        }),
        (
            "Banner",
            vec![create(1, "Banner"), prop(1, "title", text("Saved"))],
            || Banner::new(Severity::Info, "Saved").into(),
        ),
        (
            "EmptyState",
            vec![create(1, "EmptyState"), prop(1, "title", text("Nothing"))],
            || EmptyState::new("Nothing").into(),
        ),
        (
            "Group",
            [
                vec![create(1, "Group"), prop(1, "title", text("Box"))],
                label(2, "inside"),
                vec![slot(1, "children", 2)],
            ]
            .concat(),
            || Group::new("Box").children(vec![Text::new("inside")]).into(),
        ),
        // With no role sent a surface is a group: `Surface::new()` has none.
        (
            "Surface",
            [
                vec![create(1, "Surface")],
                label(2, "inside"),
                vec![slot(1, "children", 2)],
            ]
            .concat(),
            || {
                Surface::new()
                    .role(crate::protocol::SurfaceRole::Group)
                    .child(Text::new("inside"))
                    .into()
            },
        ),
        (
            "Surface, no role",
            [
                vec![create(1, "Surface"), prop(1, "role", text("None"))],
                label(2, "inside"),
                vec![slot(1, "children", 2)],
            ]
            .concat(),
            || Surface::new().child(Text::new("inside")).into(),
        ),
        (
            "StatusBar",
            vec![
                create(1, "StatusBar"),
                prop(1, "text", text("12 items")),
                prop(1, "trailingText", text("Synced")),
            ],
            || {
                crate::components::shell::StatusBar::new()
                    .text("12 items")
                    .trailing_text("Synced")
                    .into()
            },
        ),
        (
            "Sidebar",
            vec![
                create(1, "Sidebar"),
                prop(1, "items", rows()),
                prop(1, "selected", text("a")),
            ],
            || {
                use crate::components::shell::{Sidebar, SidebarItem, SidebarSection};
                Sidebar::new(signal(Some("a".to_string())))
                    .section(
                        SidebarSection::untitled()
                            .item(SidebarItem::new("a".to_string(), "Alpha"))
                            .item(SidebarItem::new("b".to_string(), "Beta")),
                    )
                    .into()
            },
        ),
        (
            "Tabs",
            vec![
                create(1, "Tabs"),
                prop(1, "tabs", rows()),
                prop(1, "selected", text("b")),
                create(2, "Button"),
                prop(2, "label", text("One")),
                create(3, "Button"),
                prop(3, "label", text("Two")),
                slot(1, "content", 2),
                slot(1, "content", 3),
            ],
            || {
                use crate::components::shell::{Tab, Tabs};
                Tabs::new(signal("b".to_string()))
                    .tab(Tab::new("a".to_string(), "Alpha", || Button::new("One")))
                    .tab(Tab::new("b".to_string(), "Beta", || Button::new("Two")))
                    .into()
            },
        ),
        (
            "NavigationSplit",
            vec![
                create(1, "NavigationSplit"),
                create(2, "Button"),
                prop(2, "label", text("Side")),
                create(3, "Button"),
                prop(3, "label", text("Main")),
                slot(1, "sidebar", 2),
                slot(1, "content", 3),
            ],
            || {
                crate::components::shell::NavigationSplit::new(
                    || Button::new("Side"),
                    || Button::new("Main"),
                )
                .into()
            },
        ),
        (
            "Grid with no columns",
            [
                vec![create(1, "Grid")],
                vec![create(2, "Button"), prop(2, "label", text("Name"))],
                vec![create(3, "Button"), prop(3, "label", text("Value"))],
                vec![slot(1, "children", 2), slot(1, "children", 3)],
            ]
            .concat(),
            || {
                crate::components::layout::Grid::new()
                    .row([Button::new("Name"), Button::new("Value")])
                    .into()
            },
        ),
        (
            "List",
            vec![create(1, "List"), prop(1, "items", rows())],
            || List::from_items(rust_rows()).into(),
        ),
        (
            "List with an empty slot",
            vec![
                create(1, "List"),
                create(2, "EmptyState"),
                prop(2, "title", text("No rows")),
                slot(1, "empty", 2),
            ],
            || {
                List::<String>::from_items(Vec::new())
                    .empty(|| EmptyState::new("No rows"))
                    .into()
            },
        ),
        (
            "List with accessories",
            [
                vec![
                    create(1, "List"),
                    prop(1, "items", rows()),
                    prop(1, "accessoryKeys", Value::List(vec![text("b")])),
                ],
                label(2, "new"),
                vec![slot(1, "accessory", 2)],
            ]
            .concat(),
            || {
                List::from_items(rust_rows())
                    .accessory(|key: &String| (key == "b").then(|| Text::new("new").into()))
                    .into()
            },
        ),
    ];
    for (name, mut ops, rust) in cases {
        // In a stack, as a window's root fills the window.
        ops.extend([create(100, "VStack"), slot(100, "children", 1), open(100)]);
        let ui = client(&ops);
        let mut builder = HeadlessUi::new(App::new().window(
            Window::new("Settings", move || VStack::new().child(rust()).into()).size(480.0, 360.0),
        ));
        builder.flush();
        assert_eq!(dump(&ui), dump(&builder), "{name}");
    }
}

/// A date goes in and comes back as ISO 8601 text; the user's changes are
/// `DateChanged`, and clearing it is an empty `TextChanged`.
#[test]
fn a_date_picker_takes_and_reports_dates() {
    use crate::protocol::Date;
    let mut ui = client(&[
        create(1, "DatePicker"),
        prop(1, "value", text("2026-03-31")),
        prop(1, "optional", Value::Bool(true)),
        prop(1, "min", text("2026-03-02")),
        prop(1, "max", text("2026-04-20")),
        prop(1, "disabledWeekdays", Value::List(vec![text("Sunday")])),
        prop(1, "disabledDates", Value::List(vec![text("2026-04-01")])),
        Op::Listen {
            id: NodeId(1),
            events: EventMask::VALUE | EventMask::TEXT,
        },
        create(100, "VStack"),
        slot(100, "children", 1),
        open(100),
    ]);
    let value = |ui: &HeadlessUi| {
        let labels: Vec<_> = ui
            .widgets
            .values()
            .filter(|w| w.a11y_role == Some(crate::protocol::AccessibilityRole::Group))
            .map(|w| w.text.clone())
            .collect();
        labels.concat()
    };
    assert_eq!(value(&ui), "31 March 2026");
    let node = |kind| AppEvent::Node {
        id: NodeId(1),
        seq: 0,
        subject: 0,
        kind,
    };
    let at = |date: &str| {
        NodeEventKind::DateChanged(DateTime::new(
            date.parse::<Date>().unwrap(),
            "00:00".parse().unwrap(),
        ))
    };

    // The client's focus reaches the first segment, the year; the day is
    // two along.
    ui.core().apply_ops(&[Op::Focus { id: NodeId(1) }]).unwrap();
    ui.flush();
    let window = WindowId(1);
    let key = |ui: &mut HeadlessUi, key| {
        ui.press_key(window, key, crate::protocol::Modifiers::NONE);
        ui.flush();
    };
    ui.core().take_app_events();
    key(&mut ui, Key::ArrowRight);
    key(&mut ui, Key::ArrowRight);
    key(&mut ui, Key::ArrowDown);
    assert_eq!(ui.core().take_app_events(), [node(at("2026-03-30"))]);
    assert_eq!(value(&ui), "30 March 2026");

    // The client's own change is shown and not reported.
    ui.core()
        .apply_ops(&[prop(1, "value", text("2026-04-02"))])
        .unwrap();
    ui.flush();
    assert_eq!(value(&ui), "2 April 2026");
    assert!(ui.core().take_app_events().is_empty());

    let clear = ui
        .widgets
        .iter()
        .find(|(_, w)| w.a11y_label.as_deref() == Some("Clear date"))
        .map(|(id, _)| *id)
        .expect("a button that clears it");
    ui.click_id(clear);
    ui.flush();
    assert_eq!(
        ui.core().take_app_events(),
        [node(NodeEventKind::TextChanged {
            text: String::new(),
            composing: false,
        })]
    );
    press(&mut ui, "No date");
    ui.flush();
    // Today is before the first day it may be.
    assert_eq!(ui.core().take_app_events(), [node(at("2026-03-02"))]);
}

fn swatches(colors: &[(&str, Option<&str>)]) -> Value {
    let record = |(color, name): &(&str, Option<&str>)| {
        let mut fields = vec![("color".into(), text(color))];
        fields.extend(name.map(|name| ("name".into(), text(name))));
        Value::Record(fields)
    };
    Value::List(colors.iter().map(record).collect())
}

/// A colour goes in and comes back as a hex code; the user's changes are
/// `ColorChanged`, the last one `committed`.
#[test]
fn a_color_picker_takes_and_reports_colours() {
    let color = |hex| crate::controls::color::parse(hex).unwrap();
    let node = |hex, committed| AppEvent::Node {
        id: NodeId(1),
        seq: 0,
        subject: 0,
        kind: NodeEventKind::ColorChanged {
            color: color(hex),
            committed,
        },
    };
    let window = WindowId(1);
    let key = |ui: &mut HeadlessUi, key| {
        ui.press_key(window, key, crate::protocol::Modifiers::NONE);
        ui.flush();
    };
    let well = |ui: &HeadlessUi| {
        let mut wells = ui.widgets.iter();
        let well = wells
            .find(|(_, w)| w.a11y_role == Some(crate::protocol::AccessibilityRole::ColorWell))
            .expect("a well");
        (*well.0, well.1.text.clone())
    };
    for update in ["Live", "OnCommit"] {
        let mut ui = client(&[
            create(1, "ColorPicker"),
            prop(1, "value", text("#000000")),
            prop(1, "update", text(update)),
            prop(1, "palette", swatches(&[("#CC3333", Some("Urgent"))])),
            Op::Listen {
                id: NodeId(1),
                events: EventMask::VALUE,
            },
            create(100, "VStack"),
            slot(100, "children", 1),
            open(100),
        ]);
        ui.core().apply_ops(&[Op::Focus { id: NodeId(1) }]).unwrap();
        ui.flush();
        key(&mut ui, Key::Space);
        ui.core().take_app_events();
        // The square: one step brighter, then away from it by Return.
        key(&mut ui, Key::ArrowUp);
        let live = update == "Live";
        let steps = ui.core().take_app_events();
        assert_eq!(
            steps,
            Vec::from_iter(live.then(|| node("#030303", false))),
            "{update}"
        );
        key(&mut ui, Key::Enter);
        assert_eq!(ui.core().take_app_events(), [node("#030303", true)]);
        assert!(well(&ui).1.ends_with("#030303"), "{}", well(&ui).1);

        // The client's own change is shown and not reported.
        ui.core()
            .apply_ops(&[prop(1, "value", text("#336699"))])
            .unwrap();
        ui.flush();
        assert!(ui.core().take_app_events().is_empty());
        assert_eq!(well(&ui).1, "blue, #336699");

        // A colour of the palette, once.
        ui.click_id(well(&ui).0);
        ui.flush();
        let swatch = ui
            .widgets
            .iter()
            .find(|(_, w)| w.a11y_label.as_deref() == Some("Urgent"))
            .map(|(id, _)| *id)
            .expect("the swatch, by its name");
        ui.click_id(swatch);
        ui.flush();
        assert_eq!(ui.core().take_app_events(), [node("#CC3333", true)]);
    }
}

/// A client's colour picker (node 1) with its panel, driven by a real
/// pointer and keyboard.
struct Colours {
    ui: HeadlessUi,
}

impl Colours {
    /// Of `#336699`, with `props`, and its panel open.
    fn open(props: &[(&str, Value)]) -> Self {
        let mut ops = vec![create(1, "ColorPicker"), prop(1, "value", text("#336699"))];
        ops.extend(
            props
                .iter()
                .map(|(name, value)| Self::prop(name, value.clone())),
        );
        ops.extend([
            Op::Listen {
                id: NodeId(1),
                events: EventMask::VALUE,
            },
            create(100, "VStack"),
            slot(100, "children", 1),
            open(100),
        ]);
        let mut c = Colours { ui: client(&ops) };
        c.apply(&[Op::Focus { id: NodeId(1) }]);
        c.key(Key::Space);
        assert!(c.is_open());
        c.told();
        c
    }

    fn apply(&mut self, ops: &[Op]) {
        self.ui.core().apply_ops(ops).unwrap();
        self.ui.flush();
        self.ui
            .run_until_idle(std::time::Duration::from_secs(1))
            .unwrap();
    }

    fn set(&mut self, name: &str, value: Value) {
        self.apply(&[Self::prop(name, value)]);
    }

    /// As the JavaScript package sends it: the name is a widget prop.
    fn prop(name: &str, value: Value) -> Op {
        let label = match value {
            _ if name != "a11yLabel" => return prop(1, name, value),
            Value::Text(label) => label,
            _ => String::new(),
        };
        set(1, Prop::AccessibilityLabel(label))
    }

    fn key(&mut self, key: Key) {
        let none = crate::protocol::Modifiers::NONE;
        self.ui.press_key(WindowId(1), key, none);
        self.ui.flush();
    }

    /// The part assistive technology calls `name`.
    fn part(&self, name: &str) -> Option<crate::protocol::WidgetId> {
        let mut all = self.ui.widgets.iter();
        let part = all.find(|(_, w)| w.accessible_name() == Some(name));
        part.map(|(id, _)| *id)
    }

    fn is_open(&self) -> bool {
        self.part("Saturation").is_some()
    }

    /// The pointer at `x` of the way along the part, `y` down it.
    fn at(&self, name: &str, x: f32, y: f32) -> (f32, f32) {
        let f = self.ui.absolute_frame(self.part(name).expect(name));
        (f.x + f.width * x, f.y + f.height * y)
    }

    fn down(&mut self, name: &str, x: f32, y: f32) {
        let (x, y) = self.at(name, x, y);
        let button = crate::protocol::PointerButton::Primary;
        self.ui.pointer_down(WindowId(1), x, y, button);
        self.ui.flush();
    }

    fn drag(&mut self, name: &str, x: f32, y: f32) {
        let (x, y) = self.at(name, x, y);
        self.ui.pointer_move(WindowId(1), x, y);
        self.ui.flush();
    }

    fn up(&mut self) {
        let button = crate::protocol::PointerButton::Primary;
        self.ui.pointer_up(WindowId(1), 0.0, 0.0, button);
        self.ui.flush();
    }

    /// What it reported: each colour, and whether it was final.
    fn told(&mut self) -> Vec<(Rgba, bool)> {
        let events = self.ui.core().take_app_events().into_iter();
        let changes = events.filter_map(|event| match event {
            AppEvent::Node {
                kind: NodeEventKind::ColorChanged { color, committed },
                ..
            } => Some((color, committed)),
            _ => None,
        });
        changes.collect()
    }
}

/// Every prop a client changes while the panel is open, in the middle of a
/// drag and with the focus in it: the panel, the drag and the focus stay,
/// and the picker is as the prop says from then on.
#[test]
fn a_color_pickers_props_change_its_open_panel() {
    let red = || swatches(&[("#CC3333", Some("Urgent"))]);
    let both = || swatches(&[("#CC3333", Some("Urgent")), ("#33CC33", Some("Done"))]);
    let shows = |c: &Colours, name: &str| c.part(name).is_some();
    type Check = Box<dyn Fn(&mut Colours)>;
    let is_there = move |name: &'static str, there: bool| -> Check {
        Box::new(move |c: &mut Colours| assert_eq!(shows(c, name), there, "{name}"))
    };
    let changes: Vec<(&str, Value, Value, Check)> = vec![
        (
            "alpha",
            Value::Bool(true),
            Value::Bool(false),
            is_there("Opacity", false),
        ),
        (
            "alpha",
            Value::Bool(false),
            Value::Bool(true),
            is_there("Opacity", true),
        ),
        ("palette", red(), both(), is_there("Done", true)),
        ("palette", red(), Value::Null, is_there("Urgent", false)),
        ("palette", Value::Null, red(), is_there("Urgent", true)),
        (
            "hexField",
            text("Automatic"),
            text("No"),
            is_there("Hex", false),
        ),
        ("hexField", text("No"), text("Yes"), is_there("Hex", true)),
        (
            "controlSize",
            text("Regular"),
            text("Large"),
            Box::new(|c: &mut Colours| {
                let field = c.part("Hex").expect("the field");
                assert_eq!(
                    c.ui.widget(field).control_size,
                    crate::protocol::ControlSize::Large
                );
            }),
        ),
        (
            "a11yLabel",
            text("Accent"),
            text("Tint"),
            is_there("Tint", true),
        ),
        (
            "escape",
            text("Revert"),
            text("Keep"),
            Box::new(|c: &mut Colours| {
                let before = c.told();
                c.key(Key::Escape);
                assert!(!c.is_open());
                assert_eq!(c.told(), [], "kept, after {before:?}");
            }),
        ),
        (
            "escape",
            text("Keep"),
            text("Revert"),
            Box::new(|c: &mut Colours| {
                c.told();
                c.key(Key::Escape);
                assert_eq!(c.told(), [(Rgba::rgb(0x33, 0x66, 0x99), true)]);
            }),
        ),
    ];
    for (name, from, to, check) in changes {
        let what = format!("{name}: {from:?} to {to:?}");
        let mut c = Colours::open(&[(name, from)]);
        let saturation = c.part("Saturation").unwrap();
        assert_eq!(c.ui.focused(), Some(saturation), "{what}");
        c.down("Hue", 0.2, 0.5);
        let hue = c.part("Hue").unwrap();
        c.set(name, to);
        assert!(c.is_open(), "{what}");
        assert_eq!(c.part("Saturation"), Some(saturation), "{what}");
        assert_eq!(c.ui.focused(), Some(hue), "{what}");
        c.told();
        c.drag("Hue", 0.8, 0.5);
        let step = c.told();
        assert!(matches!(step[..], [(_, false)]), "{what}: {step:?}");
        c.up();
        assert_eq!(c.told(), [(step[0].0, true)], "{what}");
        check(&mut c);
    }
}

/// `update` in the middle of a drag: the steps after it are reported, or
/// not, as it says.
#[test]
fn a_color_pickers_update_changes_in_the_middle_of_a_drag() {
    let mut c = Colours::open(&[]);
    c.down("Hue", 0.2, 0.5);
    assert_eq!(c.told().len(), 1);
    c.set("update", text("OnCommit"));
    c.drag("Hue", 0.4, 0.5);
    assert_eq!(c.told(), []);
    c.set("update", text("Live"));
    c.drag("Hue", 0.6, 0.5);
    let step = c.told();
    assert!(matches!(step[..], [(_, false)]), "{step:?}");
    c.set("update", text("OnCommit"));
    c.drag("Hue", 0.8, 0.5);
    assert_eq!(c.told(), []);
    c.up();
    let end = c.told();
    assert!(matches!(end[..], [(_, true)]), "{end:?}");
    assert_ne!(end[0].0, step[0].0);
}

/// A name that comes or goes builds nothing: an open panel, a drag that is
/// not committed and the focus stay, and it is reported once.
#[test]
fn a_color_pickers_name_comes_and_goes_in_the_middle_of_a_drag() {
    for (from, to) in [(Value::Null, text("Accent")), (text("Accent"), Value::Null)] {
        let mut c = Colours::open(&[("update", text("OnCommit")), ("a11yLabel", from)]);
        let widgets: Vec<_> = c.ui.widgets.keys().copied().collect();
        c.down("Hue", 0.2, 0.5);
        c.drag("Hue", 0.8, 0.5);
        c.set("a11yLabel", to.clone());
        assert_eq!(c.part("Accent").is_some(), to != Value::Null);
        assert!(c.ui.widgets.keys().copied().eq(widgets), "{to:?}");
        assert_eq!(c.told(), []);
        c.up();
        let told = c.told();
        assert!(matches!(told[..], [(_, true)]), "{to:?}: {told:?}");
        c.key(Key::Escape);
    }
}

/// Disabled in the middle of a drag, the picker closes its panel and takes
/// no more; its well stays the same one.
#[test]
fn disabling_a_color_picker_closes_its_panel() {
    let mut c = Colours::open(&[("a11yLabel", text("Accent"))]);
    let well = c.part("Accent").expect("the well");
    c.down("Hue", 0.2, 0.5);
    c.told();
    c.set("enabled", Value::Bool(false));
    assert!(!c.is_open());
    c.ui.pointer_move(WindowId(1), 40.0, 40.0);
    c.up();
    assert_eq!(c.told(), []);
    assert_eq!(c.part("Accent"), Some(well));
    c.ui.click_id(well);
    assert!(!c.is_open());
    c.set("enabled", Value::Bool(true));
    c.ui.click_id(well);
    c.ui.flush();
    assert!(c.is_open());
}

/// When what has the focus goes, the focus goes on in the panel; what was
/// half typed goes with its field.
#[test]
fn the_focus_stays_in_a_panel_whose_part_goes() {
    for (name, from, to, part) in [
        ("alpha", Value::Bool(true), Value::Bool(false), "Opacity"),
        ("hexField", text("Yes"), text("No"), "Hex"),
        (
            "palette",
            swatches(&[("#CC3333", Some("Urgent"))]),
            Value::Null,
            "Urgent",
        ),
    ] {
        let mut c = Colours::open(&[(name, from.clone())]);
        let id = c.part(part).expect(part);
        c.ui.focus(id);
        c.ui.flush();
        if name == "hexField" {
            c.ui.type_text(id, "f00");
            c.ui.flush();
        }
        c.told();
        c.set(name, to);
        assert_eq!(c.part(part), None);
        assert_eq!(c.ui.focused(), c.part("Saturation"), "{part}");
        assert_eq!(c.told(), [], "{part}");
        c.set(name, from);
        let back = c.ui.widget(c.part(part).expect(part));
        assert!(name != "hexField" || back.text == "#336699", "{part}");
        c.key(Key::Escape);
        assert!(!c.is_open(), "{part}");
    }
    // Built again, the field keeps the focus and what is typed.
    let mut c = Colours::open(&[]);
    let id = c.part("Hex").unwrap();
    c.ui.focus(id);
    c.ui.type_text(id, "f0");
    c.ui.flush();
    c.set("controlSize", text("Small"));
    assert_eq!(c.ui.focused(), Some(id));
    assert_eq!(c.ui.widget(id).text, "f0");
}

/// A date half typed goes on across the re-render of a client's node, whose
/// own signal is another one each time.
#[test]
fn a_date_pickers_re_render_keeps_what_the_user_was_typing() {
    let mut ui = client(&[
        create(1, "DatePicker"),
        prop(1, "value", text("2026-03-31")),
        create(100, "VStack"),
        slot(100, "children", 1),
        open(100),
    ]);
    let year = |ui: &HeadlessUi| {
        let part = NativeParent::SurfaceContent(ui.focused().unwrap());
        ui.widget(ui.native_children(part)[0]).text.clone()
    };
    ui.core().apply_ops(&[Op::Focus { id: NodeId(1) }]).unwrap();
    ui.flush();
    for key in [Key::Character('1'), Key::Character('9')] {
        ui.press_key(WindowId(1), key, crate::protocol::Modifiers::NONE);
        ui.flush();
    }
    let (on, typed) = (ui.focused(), year(&ui));
    let dates = dump(&ui);
    ui.core()
        .apply_ops(&[prop(1, "controlSize", text("Small"))])
        .unwrap();
    ui.flush();
    assert_eq!(ui.focused(), on);
    assert_eq!(year(&ui), typed);
    assert_ne!(dump(&ui), dates, "it was built again");
    for key in [Key::Character('9'), Key::Character('8')] {
        ui.press_key(WindowId(1), key, crate::protocol::Modifiers::NONE);
        ui.flush();
    }
    assert!(dump(&ui).contains("1998"), "{}", dump(&ui));
}

/// A node that stands for something else keeps nothing of what the user was
/// doing in it: its panel closes, a date half typed is dropped, and the client
/// hears of no value.
#[test]
fn a_picker_drops_what_was_not_written_when_it_stands_for_something_else() {
    for update in ["Live", "OnCommit"] {
        let mut c = Colours::open(&[("update", text(update))]);
        c.key(Key::ArrowUp);
        c.told();
        c.apply(&whole(
            "ColorPicker",
            1,
            false,
            vec![prop(1, "value", text("#336699"))],
        ));
        assert!(!c.is_open(), "{update}");
        c.set("value", text("#CC3333"));
        assert!(c.told().is_empty(), "{update}");
        assert!(dump(&c.ui).contains("#CC3333"), "{update}");
    }
}

/// An event has the number that the core heard last when it produced it. One
/// that came in a batch the core refused is none of them, and the next is.
#[test]
fn an_event_names_the_subject_it_was_produced_for() {
    let mut c = Colours::open(&[]);
    let subjects = |c: &mut Colours| -> Vec<u64> {
        if !c.is_open() {
            c.key(Key::Space);
        }
        c.key(Key::ArrowUp);
        c.key(Key::Enter);
        let events = c.ui.core().take_app_events().into_iter();
        let mut of: Vec<u64> = events
            .filter_map(|e| match e {
                AppEvent::Node { subject, kind, .. } => {
                    assert!(matches!(kind, NodeEventKind::ColorChanged { .. }));
                    Some(subject)
                }
                _ => None,
            })
            .collect();
        of.dedup();
        of
    };
    assert_eq!(subjects(&mut c), [0]);
    // Produced before, and taken after.
    c.key(Key::Space);
    c.key(Key::ArrowUp);
    c.key(Key::Enter);
    let subject = |number| {
        let value = vec![prop(1, "value", text("#336699"))];
        whole("ColorPicker", number, false, value).remove(0)
    };
    c.ui.core().apply_ops(&[subject(5)]).unwrap();
    assert_eq!(subjects(&mut c), [0, 5]);
    let batch = [Op::RemoveNode { id: NodeId(77) }, subject(6)];
    assert!(c.ui.core().apply_ops(&batch).is_err());
    assert_eq!(subjects(&mut c), [5]);
    c.apply(&[subject(7)]);
    assert_eq!(subjects(&mut c), [7]);
}

/// Where the record stands in a batch says nothing. In front of a scope that
/// builds the picker again, or behind it: the panel closes and nothing half
/// typed goes to the new one.
#[test]
fn a_record_may_stand_anywhere_in_a_batch() {
    /// What there is after `ops`, on a control with something half typed.
    /// The client may send them in two parts, at `cut`, with no frame between.
    fn after(kind: &str, ops: &[Op], cut: usize) -> (String, Vec<AppEvent>) {
        let first = match kind {
            "ColorPicker" => "#336699",
            _ => "2026-03-31",
        };
        let mut ui = client(&[
            create(1, kind),
            prop(1, "value", text(first)),
            Op::Listen {
                id: NodeId(1),
                events: EventMask::VALUE | EventMask::TEXT,
            },
            create(2, "ControlSizeScope"),
            prop(2, "controlSize", text("Regular")),
            slot(2, "content", 1),
            create(100, "VStack"),
            slot(100, "children", 2),
            open(100),
        ]);
        let press = |ui: &mut HeadlessUi, key| {
            ui.press_key(WindowId(1), key, crate::protocol::Modifiers::NONE);
            ui.flush();
        };
        ui.core().apply_ops(&[Op::Focus { id: NodeId(1) }]).unwrap();
        ui.flush();
        if kind == "ColorPicker" {
            press(&mut ui, Key::Space);
            let hex = ui.widgets.iter();
            let mut hex = hex.filter(|(_, w)| w.accessible_name() == Some("Hex"));
            let hex = *hex.next().expect("the hex field").0;
            ui.focus(hex);
            ui.type_text(hex, "#ff0000");
        } else {
            press(&mut ui, Key::Character('1'));
        }
        ui.flush();
        ui.core().take_app_events();
        for ops in [&ops[..cut], &ops[cut..]] {
            ui.core().apply_ops(ops).unwrap();
        }
        ui.flush();
        for key in [Key::Enter, Key::ArrowRight] {
            press(&mut ui, key);
        }
        ui.run_until_idle(std::time::Duration::from_secs(1))
            .unwrap();
        let events = ui.core().take_app_events();
        let values = events.into_iter().filter(|e| {
            let AppEvent::Node { id, .. } = e else {
                return false;
            };
            *id == NodeId(1)
        });
        (dump(&ui), values.collect())
    }

    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut below = |n: usize| {
        seed ^= seed >> 12;
        seed ^= seed << 25;
        seed ^= seed >> 27;
        (seed.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n
    };
    for kind in ["ColorPicker", "DatePicker"] {
        // The same value: nothing else tells that it is of another record.
        let (same, other) = match kind {
            "ColorPicker" => ("#336699", "#CC3333"),
            _ => ("2026-03-31", "2024-05-06"),
        };
        for turn in 0..40 {
            let mut ops = vec![
                prop(2, "controlSize", text("Small")),
                set(1, Prop::AccessibilityLabel("Other".into())),
            ];
            // One that takes the focus away, which is when a code is applied.
            if turn % 4 > 1 {
                ops.push(prop(1, "enabled", Value::Bool(false)));
            }
            for i in (1..ops.len()).rev() {
                ops.swap(i, below(i + 1));
            }
            let value = prop(1, "value", text([same, other][turn % 2]));
            let subject = || whole(kind, 1, false, vec![value.clone()]).remove(0);
            let mut first = ops.clone();
            first.insert(0, subject());
            let expected = after(kind, &first, 0);
            assert!(expected.1.is_empty(), "{kind}: {:?}", expected.1);
            // Once or twice, anywhere.
            for _ in 0..=below(2) {
                ops.insert(below(ops.len() + 1), subject());
            }
            for cut in [0, below(ops.len() + 1)] {
                let now = after(kind, &ops, cut);
                assert_eq!(now, expected, "{kind}, cut at {cut}: {ops:?}");
            }
        }
    }
}

/// So does another value of the app's under what is half typed, with or
/// without a word that it is of something else: the next key is of the new
/// value, and the client hears nothing of the old.
#[test]
fn another_value_drops_what_was_half_typed_in_a_picker() {
    for told in [true, false] {
        let mut ui = client(&[
            create(1, "DatePicker"),
            prop(1, "value", text("2026-03-31")),
            Op::Listen {
                id: NodeId(1),
                events: EventMask::VALUE | EventMask::TEXT,
            },
            create(100, "VStack"),
            slot(100, "children", 1),
            open(100),
        ]);
        ui.core().apply_ops(&[Op::Focus { id: NodeId(1) }]).unwrap();
        ui.flush();
        let press = |ui: &mut HeadlessUi, key| {
            ui.press_key(WindowId(1), key, crate::protocol::Modifiers::NONE);
            ui.flush();
        };
        press(&mut ui, Key::Character('1'));
        press(&mut ui, Key::Character('9'));
        ui.core().take_app_events();
        let mut ops = vec![prop(1, "value", text("2024-05-06"))];
        if told {
            ops = whole("DatePicker", 1, false, ops);
        }
        ui.core().apply_ops(&ops).unwrap();
        ui.flush();
        press(&mut ui, Key::ArrowRight);
        assert!(ui.core().take_app_events().is_empty(), "told {told}");
        assert!(dump(&ui).contains("2024"), "{}", dump(&ui));

        let mut c = Colours::open(&[]);
        let hex = c.part("Hex").expect("the hex field");
        c.ui.focus(hex);
        c.ui.type_text(hex, "#ff");
        c.apply(&[]);
        c.told();
        let mut ops = ops[..usize::from(told)].to_vec();
        ops.push(prop(1, "value", text("#CC3333")));
        c.apply(&ops);
        if !told {
            assert!(c.is_open(), "a plain value goes on");
            assert_eq!(c.ui.widget(hex).text, "#CC3333");
            c.key(Key::Enter);
        }
        assert!(c.told().is_empty(), "told {told}");
        assert!(dump(&c.ui).contains("#CC3333"), "told {told}");
    }
}

/// `Focus` on a picker in the page reaches the square, on the part the
/// arrow keys left it on.
#[test]
fn focus_reaches_a_color_picker_in_the_page() {
    let mut c = Colours {
        ui: client(&[
            create(1, "ColorPicker"),
            prop(1, "pickerStyle", text("Inline")),
            prop(1, "value", text("#336699")),
            create(100, "VStack"),
            slot(100, "children", 1),
            open(100),
        ]),
    };
    c.apply(&[Op::Focus { id: NodeId(1) }]);
    assert_eq!(c.ui.focused(), c.part("Saturation"));
    c.key(Key::ArrowUp);
    c.ui.focus(c.part("Hue").unwrap());
    c.apply(&[Op::Focus { id: NodeId(1) }]);
    assert_eq!(c.ui.focused(), c.part("Brightness"));
}

// ---------------------------------------------------------------------------
// Adopted primitives

fn primitive(id: u64, kind: NodeKind) -> Op {
    Op::CreateNode {
        id: NodeId(id),
        kind,
    }
}

/// A field labels a primitive control the client put in it, as it labels
/// a control it builds; the client's own label wins, and keeps winning
/// across the field's re-renders.
#[test]
fn a_field_labels_a_primitive_control_unless_the_client_did() {
    use crate::Prop;
    let mut ui = client(&[
        create(1, "Field"),
        prop(1, "label", text("Password")),
        prop(1, "help", text("At least 8 characters.")),
        primitive(2, NodeKind::SecureInput),
        slot(1, "control", 2),
        open(1),
    ]);
    let input = ui.only(WidgetKind::SecureInput);
    assert_eq!(ui.widget(input).a11y_label.as_deref(), Some("Password"));
    assert_eq!(
        ui.widget(input).a11y_help.as_deref(),
        Some("At least 8 characters.")
    );

    // The field's label changes: the default follows.
    ui.core()
        .apply_ops(&[prop(1, "label", text("Passphrase"))])
        .unwrap();
    ui.flush();
    let input = ui.only(WidgetKind::SecureInput);
    assert_eq!(ui.widget(input).a11y_label.as_deref(), Some("Passphrase"));

    // The client labels it: that sticks through re-renders.
    ui.core()
        .apply_ops(&[
            Op::SetProp {
                id: NodeId(2),
                prop: Prop::AccessibilityLabel("Secret".into()),
            },
            prop(1, "label", text("Key")),
        ])
        .unwrap();
    ui.flush();
    let input = ui.only(WidgetKind::SecureInput);
    assert_eq!(ui.widget(input).a11y_label.as_deref(), Some("Secret"));
}

/// A control size scope sizes a primitive control the client put in it,
/// unless the client sized it.
#[test]
fn a_control_size_scope_sizes_primitive_controls_unless_the_client_did() {
    use crate::protocol::ControlSize;
    use crate::Prop;
    let ui = client(&[
        create(1, "ControlSizeScope"),
        prop(1, "controlSize", text("Small")),
        create(2, "VStack"),
        primitive(3, NodeKind::Button),
        Op::SetProp {
            id: NodeId(3),
            prop: Prop::Text("Inherits".into()),
        },
        primitive(4, NodeKind::Button),
        Op::SetProp {
            id: NodeId(4),
            prop: Prop::Text("Own".into()),
        },
        Op::SetProp {
            id: NodeId(4),
            prop: Prop::ControlSize(ControlSize::Large),
        },
        slot(2, "children", 3),
        slot(2, "children", 4),
        slot(1, "content", 2),
        open(1),
    ]);
    let size = |title| ui.widget(ui.find_by_text(title).unwrap()).control_size;
    assert_eq!(size("Inherits"), ControlSize::Small);
    assert_eq!(size("Own"), ControlSize::Large);
}

// ---------------------------------------------------------------------------
// Streams

/// Every write to a log's `append` is appended, in order: those made
/// before the log is shown, and several in one batch. A re-render keeps
/// the log's widget and lines.
#[test]
fn a_log_appends_every_write_and_keeps_its_lines_across_re_renders() {
    let mut ui = client(&[
        create(1, "LogView"),
        prop(1, "append", text("first\n")),
        prop(1, "append", text("second\n")),
        open(1),
    ]);
    let log = ui.only(WidgetKind::LogView);
    assert_eq!(ui.widget(log).text, "first\nsecond\n");

    ui.core()
        .apply_ops(&[
            prop(1, "append", text("third\n")),
            prop(1, "append", text("fourth\n")),
        ])
        .unwrap();
    ui.flush();
    assert_eq!(ui.widget(log).text, "first\nsecond\nthird\nfourth\n");

    ui.core()
        .apply_ops(&[prop(1, "followTail", Value::Bool(false))])
        .unwrap();
    ui.flush();
    assert_eq!(ui.only(WidgetKind::LogView), log, "the same widget");
    assert_eq!(ui.widget(log).text, "first\nsecond\nthird\nfourth\n");
}

/// Every write to a web view's `postMessage` is sent, in order, even
/// several in one batch.
#[test]
fn a_web_view_sends_every_message_written() {
    let mut ui = client(&[
        create(1, "WebView"),
        prop(1, "url", text("https://example.com")),
        open(1),
    ]);
    ui.core()
        .apply_ops(&[
            prop(1, "postMessage", text("one")),
            prop(1, "postMessage", text("two")),
        ])
        .unwrap();
    ui.flush();
    let web = ui.only(WidgetKind::WebView);
    assert_eq!(ui.widget(web).chrome.posted_messages, ["one", "two"]);
}

// ---------------------------------------------------------------------------
// Round two

/// Inserting a slot child before itself leaves it where it is, as a
/// primitive `InsertChild` does; so does inserting it where it already is.
#[test]
fn inserting_a_slot_child_before_itself_changes_nothing() {
    let ops = [
        vec![create(1, "VStack")],
        label(2, "A"),
        label(3, "B"),
        vec![slot(1, "children", 2), slot(1, "children", 3), open(1)],
    ]
    .concat();
    let mut ui = client(&ops);
    let before = dump(&ui);
    for op in [
        Op::InsertSlotChild {
            parent: NodeId(1),
            slot: "children".into(),
            child: NodeId(2),
            before: Some(NodeId(2)),
        },
        Op::InsertSlotChild {
            parent: NodeId(1),
            slot: "children".into(),
            child: NodeId(2),
            before: Some(NodeId(3)),
        },
    ] {
        ui.core().apply_ops(&[op]).unwrap();
        let batch = ui.core().flush();
        assert_eq!(batch, [], "nothing changes");
        ui.apply_mutations(batch);
        assert_eq!(dump(&ui), before);
    }
}

/// Reordering a slot moves its adopted nodes: a focused editor keeps its
/// widget, its text and keyboard focus.
#[test]
fn reordering_a_slot_keeps_a_focused_editors_widget_and_focus() {
    use crate::Prop;
    let mut ui = client(&[
        create(1, "VStack"),
        primitive(2, NodeKind::TextInput),
        primitive(3, NodeKind::Button),
        Op::SetProp {
            id: NodeId(3),
            prop: Prop::Text("Go".into()),
        },
        slot(1, "children", 2),
        slot(1, "children", 3),
        open(1),
    ]);
    let input = ui.only(WidgetKind::TextInput);
    ui.focus(input);
    ui.type_text(input, "draft");
    assert_eq!(ui.focused(), Some(input));

    ui.core()
        .apply_ops(&[Op::InsertSlotChild {
            parent: NodeId(1),
            slot: "children".into(),
            child: NodeId(3),
            before: Some(NodeId(2)),
        }])
        .unwrap();
    ui.flush();
    assert_eq!(ui.only(WidgetKind::TextInput), input, "the same widget");
    assert_eq!(ui.focused(), Some(input), "still focused");
    assert_eq!(ui.widget(input).text, "draft");
    let go = ui.find_by_text("Go").unwrap();
    assert!(
        ui.widget(go).frame.y < ui.widget(input).frame.y,
        "moved above"
    );
}

/// A text composite's edit count is the binding's, not the native
/// editor's: a tier change that replaces the editor continues it, so a
/// late answer to an old edit stays stale.
#[test]
fn a_text_composites_edit_count_survives_a_tier_change() {
    let mut ui = client(&[
        create(1, "TextInput"),
        Op::Listen {
            id: NodeId(1),
            events: EventMask::TEXT,
        },
        open(1),
    ]);
    let input = ui.only(WidgetKind::TextInput);
    for text in ["o", "on", "one"] {
        ui.type_text(input, text);
    }
    let seqs = |events: Vec<AppEvent>| -> Vec<u64> {
        events
            .into_iter()
            .filter_map(|e| match e {
                AppEvent::Node { seq, .. } => Some(seq),
                _ => None,
            })
            .collect()
    };
    assert_eq!(seqs(ui.core().take_app_events()), [1, 2, 3]);

    // System to a kit: the editor is replaced (an approved tier swap).
    ui.core()
        .apply_ops(&[Op::SetTheme {
            target: ThemeTarget::Node(NodeId(1)),
            theme: ThemeSpec::Kit(Box::new(DesignKit::aluminium())),
        }])
        .unwrap();
    ui.flush();
    let editor = ui.only(WidgetKind::TextInput);
    assert_ne!(editor, input, "a new editor");
    ui.core().take_app_events();
    ui.type_text(editor, "four");
    assert_eq!(seqs(ui.core().take_app_events()), [4]);

    // The answer to edit 1 arrives late: stale.
    ui.core().apply_ops(&[set_text(1, "stale", 1)]).unwrap();
    ui.flush();
    assert_eq!(ui.widget(editor).text, "four");
    ui.core().apply_ops(&[set_text(1, "fresh", 4)]).unwrap();
    ui.flush();
    assert_eq!(ui.widget(editor).text, "fresh");
}

/// A field's adopted defaults follow its props both ways: clearing `help`
/// clears the control's description, and `required` turned off clears
/// its required mark.
#[test]
fn a_fields_adopted_defaults_clear_when_its_props_do() {
    let mut ui = client(&[
        create(1, "Field"),
        prop(1, "label", text("Name")),
        prop(1, "help", text("Shown to others.")),
        prop(1, "required", Value::Bool(true)),
        primitive(2, NodeKind::TextInput),
        slot(1, "control", 2),
        open(1),
    ]);
    let help = |ui: &HeadlessUi| {
        let w = ui.widget(ui.only(WidgetKind::TextInput));
        w.a11y_help.clone().filter(|h| !h.is_empty())
    };
    let required = |ui: &HeadlessUi| {
        ui.widget(ui.only(WidgetKind::TextInput))
            .chrome
            .a11y_required
    };
    assert_eq!(help(&ui).as_deref(), Some("Shown to others."));
    assert!(required(&ui));

    ui.core()
        .apply_ops(&[prop(1, "help", Value::Null)])
        .unwrap();
    ui.flush();
    assert_eq!(help(&ui), None, "a cleared help clears the description");
    assert!(required(&ui));

    ui.core()
        .apply_ops(&[prop(1, "required", Value::Bool(false))])
        .unwrap();
    ui.flush();
    assert!(!required(&ui), "required off clears the mark");
    let input = ui.only(WidgetKind::TextInput);
    assert_eq!(ui.widget(input).a11y_label.as_deref(), Some("Name"));
}

/// A name or a description the client takes back from a control of its own
/// gives way to the field's, as if it had never been set.
#[test]
fn a_name_taken_back_from_a_fields_control_is_the_fields_again() {
    let own = |label: &str, help: &str| {
        let id = NodeId(2);
        let label = Prop::AccessibilityLabel(label.into());
        let help = Prop::AccessibilityHelp(help.into());
        [label, help].map(|prop| Op::SetProp { id, prop })
    };
    let mut ui = client(&[
        create(1, "Field"),
        prop(1, "label", text("Name")),
        prop(1, "help", text("Shown to others.")),
        primitive(2, NodeKind::TextInput),
        slot(1, "control", 2),
        open(1),
    ]);
    let input = ui.only(WidgetKind::TextInput);
    let shown = |ui: &HeadlessUi| {
        let w = ui.widget(input);
        [w.a11y_label.clone(), w.a11y_help.clone()].map(Option::unwrap_or_default)
    };
    let of_the_field = ["Name", "Shown to others."].map(String::from);
    assert_eq!(shown(&ui), of_the_field);
    for (label, help, is) in [
        ("Own", "Mine.", ["Own", "Mine."].map(String::from)),
        ("", "", of_the_field.clone()),
        ("", "Mine.", ["Name", "Mine."].map(String::from)),
    ] {
        ui.core().apply_ops(&own(label, help)).unwrap();
        ui.flush();
        assert_eq!(shown(&ui), is, "{label:?}, {help:?}");
    }
}

/// A control the client inserts later into a primitive a field adopted
/// gets the field's label, description and required mark.
#[test]
fn a_control_inserted_later_into_a_fields_primitive_gets_its_defaults() {
    let mut ui = client(&[
        create(1, "Field"),
        prop(1, "label", text("Name")),
        prop(1, "help", text("Shown to others.")),
        prop(1, "required", Value::Bool(true)),
        column(2),
        slot(1, "control", 2),
        open(1),
    ]);
    ui.core()
        .apply_ops(&[primitive(3, NodeKind::TextInput), insert(2, 3)])
        .unwrap();
    ui.flush();
    let input = ui.widget(ui.only(WidgetKind::TextInput));
    assert_eq!(input.a11y_label.as_deref(), Some("Name"));
    assert_eq!(input.a11y_help.as_deref(), Some("Shown to others."));
    assert!(input.chrome.a11y_required);
}

/// A control the client inserts later under a control size scope takes
/// its size.
#[test]
fn a_control_inserted_later_under_a_control_size_scope_takes_its_size() {
    use crate::protocol::ControlSize;
    use crate::Prop;
    let mut ui = client(&[
        create(1, "ControlSizeScope"),
        prop(1, "controlSize", text("Small")),
        column(2),
        slot(1, "content", 2),
        open(1),
    ]);
    ui.core()
        .apply_ops(&[
            primitive(3, NodeKind::Button),
            Op::SetProp {
                id: NodeId(3),
                prop: Prop::Text("Late".into()),
            },
            insert(2, 3),
        ])
        .unwrap();
    ui.flush();
    let late = ui.find_by_text("Late").unwrap();
    assert_eq!(ui.widget(late).control_size, ControlSize::Small);
}

// ---------------------------------------------------------------------------
// App shell kinds

fn selected_event(id: u64, keys: &[&str]) -> AppEvent {
    AppEvent::Node {
        id: NodeId(id),
        seq: 0,
        subject: 0,
        kind: NodeEventKind::Selected(keys.iter().map(|k| k.to_string()).collect()),
    }
}

/// A sidebar shows its destinations and reports the user's choice, not
/// the client's.
#[test]
fn a_sidebar_reports_the_users_choice_not_the_clients() {
    let mut ui = client(&[
        create(1, "Sidebar"),
        prop(1, "items", rows()),
        prop(1, "selected", text("a")),
        Op::Listen {
            id: NodeId(1),
            events: EventMask::SELECTION,
        },
        open(1),
    ]);
    click_row(&mut ui, "Beta");
    assert_eq!(ui.core().take_app_events(), [selected_event(1, &["b"])]);
    ui.core()
        .apply_ops(&[prop(1, "selected", text("a"))])
        .unwrap();
    ui.flush();
    assert_eq!(ui.core().take_app_events(), [], "the client's own change");
}

/// Tabs show the selected tab's content, keep the others, and report the
/// user's switch.
#[test]
fn tabs_show_the_selected_content_and_report_the_users_switch() {
    let mut ui = client(&[
        create(1, "Tabs"),
        prop(1, "tabs", rows()),
        prop(1, "selected", text("b")),
        create(2, "Button"),
        prop(2, "label", text("One")),
        create(3, "Button"),
        prop(3, "label", text("Two")),
        slot(1, "content", 2),
        slot(1, "content", 3),
        Op::Listen {
            id: NodeId(1),
            events: EventMask::SELECTION,
        },
        open(1),
    ]);
    let shown = |ui: &HeadlessUi, title: &str| {
        let w = ui.widget(ui.find_by_text(title).unwrap());
        !w.hidden && w.frame.width > 0.0
    };
    assert!(shown(&ui, "Two") && !shown(&ui, "One"));
    let one = ui.find_by_text("One").unwrap();
    press(&mut ui, "Alpha");
    ui.flush();
    assert_eq!(ui.core().take_app_events(), [selected_event(1, &["a"])]);
    assert!(shown(&ui, "One") && !shown(&ui, "Two"));
    assert_eq!(ui.find_by_text("One"), Some(one), "kept, not rebuilt");
}

// ---------------------------------------------------------------------------
// Form row icons and subtitles

/// A form of the three row types with an icon and a subtitle each, beside
/// a plain field, with `section` set on the section.
fn icon_rows_ops(section: Option<(&str, Value)>) -> Vec<Op> {
    let mut ops = vec![
        create(1, "Form"),
        prop(1, "style", text("Grouped")),
        create(2, "Section"),
        prop(2, "title", text("Account")),
        create(3, "NavigableRow"),
        prop(3, "label", text("Password")),
        prop(3, "value", text("Set")),
        prop(3, "icon", text("lock")),
        prop(3, "subtitle", text("Changed in May")),
        create(4, "Field"),
        prop(4, "label", text("Name")),
        prop(4, "help", text("As on your card.")),
        prop(4, "icon", text("user")),
        prop(4, "iconColor", token("Accent")),
        prop(4, "subtitle", text("Shown to others")),
        prop(4, "subtitleLines", Value::Int(1)),
        create(5, "TextInput"),
        slot(4, "control", 5),
        create(6, "LabeledContent"),
        prop(6, "label", text("Plan")),
        prop(6, "icon", text("star")),
        prop(6, "subtitle", text("Renews in June")),
        prop(6, "subtitleLines", Value::Int(0)),
        create(7, "Field"),
        prop(7, "label", text("Plain")),
        create(8, "Switch"),
        slot(7, "control", 8),
    ];
    ops.extend(section.map(|(name, value)| prop(2, name, value)));
    ops.extend([3, 4, 6, 7].map(|row| slot(2, "rows", row)));
    ops.extend([
        slot(1, "sections", 2),
        create(100, "VStack"),
        slot(100, "children", 1),
        Op::Listen {
            id: NodeId(3),
            events: EventMask::INVOKED,
        },
        open(100),
    ]);
    ops
}

fn token(name: &str) -> Value {
    Value::Color(ColorSpec::Token(name.into()))
}

/// The same form in Rust, with `section` applied to its section.
fn icon_rows_app(section: fn(Section) -> Section) -> HeadlessUi {
    use crate::components::content::{LabeledContent, NavigableRow};
    use crate::theme::FormStyle;
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Settings", move || {
                let rows = Section::new("Account")
                    .row(
                        NavigableRow::new("Password", || {})
                            .value("Set")
                            .icon("lock")
                            .subtitle("Changed in May"),
                    )
                    .field(
                        Field::new("Name", TextInput::new)
                            .help("As on your card.")
                            .icon("user")
                            .icon_color(ColorToken::Accent)
                            .subtitle("Shown to others")
                            .subtitle_lines(1),
                    )
                    .row(
                        LabeledContent::new("Plan", Column::new)
                            .icon("star")
                            .subtitle("Renews in June")
                            .subtitle_lines(0),
                    )
                    .field(Field::new("Plain", Switch::new));
                let form = Form::new().style(FormStyle::Grouped).section(section(rows));
                VStack::new().child(form).into()
            })
            .size(480.0, 360.0),
        ),
    );
    ui.flush();
    ui
}

/// Every row prop reaches the row its Rust builder makes, and so do the
/// section's: a client's rows are the same native tree.
#[test]
fn rows_with_icons_and_subtitles_are_the_same_from_ops_as_from_rust() {
    use crate::components::content::IconColumn;
    type Case = (Option<(&'static str, Value)>, fn(Section) -> Section);
    let cases: [Case; 3] = [
        (None, |s| s),
        (Some(("iconColumn", text("PerRow"))), |s| {
            s.icon_column(IconColumn::PerRow)
        }),
        (Some(("enabled", Value::Bool(false))), |s| s.enabled(false)),
    ];
    let mut dumps = Vec::new();
    for (section, rust) in cases {
        let what = format!("{section:?}");
        let ui = client(&icon_rows_ops(section));
        for shown in ["Changed in May", "Shown to others", "Renews in June"] {
            assert!(ui.has_text(shown), "{what}: {shown}");
        }
        let tree = dump(&ui);
        assert_eq!(tree, dump(&icon_rows_app(rust)), "{what}");
        assert!(!dumps.contains(&tree), "{what} must change something");
        dumps.push(tree);
    }
}

/// A navigable row is one button, which reports `Invoked` for its node.
#[test]
fn a_navigable_row_reports_its_press() {
    let mut ui = client(&icon_rows_ops(None));
    let row = *ui
        .widgets
        .iter()
        .find(|(_, w)| w.a11y_label.as_deref() == Some("Password"))
        .expect("the row's button")
        .0;
    ui.click_id(row);
    assert_eq!(
        ui.core().take_app_events(),
        [AppEvent::Node {
            id: NodeId(3),
            seq: 0,
            subject: 0,
            kind: NodeEventKind::Invoked,
        }]
    );
}

/// A client's new icon, colour or subtitle leaves the control it has (its
/// widget, and so its focus and text) and those of the rows after it.
#[test]
fn a_rows_icon_and_subtitle_change_without_rebuilding_its_control() {
    for style in ["Grouped", "Columns", "Stacked"] {
        let mut ops = icon_rows_ops(None);
        ops.insert(2, prop(1, "style", text(style)));
        let mut ui = client(&ops);
        let input = ui.only(WidgetKind::TextInput);
        let after = ui.only(WidgetKind::Switch);
        let help = |ui: &HeadlessUi| ui.widget(input).a11y_help.clone().unwrap_or_default();
        assert_eq!(help(&ui), "Shown to others. As on your card.");
        for (name, value, described) in [
            ("subtitle", text("Hidden"), "Hidden. As on your card."),
            ("iconColor", token("Danger"), "Hidden. As on your card."),
            ("icon", text("globe"), "Hidden. As on your card."),
            ("subtitle", Value::Null, "As on your card."),
            ("icon", Value::Null, "As on your card."),
            ("icon", text("user"), "As on your card."),
            ("subtitle", text("Back"), "Back. As on your card."),
        ] {
            ui.core()
                .apply_ops(&[prop(4, name, value.clone())])
                .unwrap();
            ui.flush();
            let what = format!("{style} {name} {value:?}");
            assert_eq!(ui.only(WidgetKind::TextInput), input, "{what}");
            assert_eq!(ui.only(WidgetKind::Switch), after, "{what}");
            assert_eq!(help(&ui), described, "{what}");
        }
    }
}

/// A client's own label in a disabled row's slot takes the disabled colour
/// of the row's title, and gets the client's colour back: the one it had,
/// or the one set while the section was disabled.
#[test]
fn a_clients_text_in_a_disabled_row_is_dimmed_with_it() {
    use crate::protocol::{ColorValue, Rgba};
    use crate::Prop;
    const OWN: Rgba = Rgba::rgb(9, 8, 7);
    const NEW: Rgba = Rgba::rgb(1, 2, 3);
    let colour = |id: u64, c: Rgba| Op::SetProp {
        id: NodeId(id),
        prop: Prop::TextColor(Some(ColorValue::Rgba(c))),
    };
    let shown = |ui: &HeadlessUi, t: &str| ui.widget(ui.find_by_text(t).unwrap()).text_color;
    let row =
        |id: u64, title: &str| vec![create(id, "LabeledContent"), prop(id, "label", text(title))];
    let title = |ui: &HeadlessUi| {
        let ids: Vec<_> = ui
            .widgets
            .iter()
            .filter(|(id, w)| w.text == "Cost" && !ui.is_hidden(**id))
            .collect();
        ids[0].1.text_color
    };
    for at_first in [true, false] {
        let mut ui = client(
            &[
                vec![
                    create(1, "Section"),
                    prop(1, "enabled", Value::Bool(at_first)),
                ],
                row(2, "Cost"),
                label(3, "direct"),
                vec![slot(2, "content", 3), slot(1, "rows", 2)],
                // In a primitive of the client's, with a colour of its own,
                // beside a button's title.
                row(4, "Nested"),
                vec![column(5), slot(4, "content", 5), slot(1, "rows", 4)],
                label(6, "coloured"),
                vec![colour(6, OWN), insert(5, 6), open(1)],
            ]
            .concat(),
        );
        let set = |ui: &mut HeadlessUi, on: bool| {
            ui.core()
                .apply_ops(&[prop(1, "enabled", Value::Bool(on))])
                .unwrap();
            ui.flush();
        };
        set(&mut ui, true);
        assert_eq!(shown(&ui, "direct"), None);
        assert_eq!(shown(&ui, "coloured"), Some(OWN), "enabled");
        let enabled_title = title(&ui);

        set(&mut ui, false);
        let dim = title(&ui);
        assert_ne!(dim, enabled_title);
        assert!(dim.is_some());
        assert_eq!(shown(&ui, "direct"), dim);
        assert_eq!(shown(&ui, "coloured"), dim);

        // Set and inserted while disabled: shown when it is not.
        ui.core()
            .apply_ops(&[vec![colour(6, NEW)], label(7, "late"), vec![insert(5, 7)]].concat())
            .unwrap();
        ui.flush();
        assert_eq!(shown(&ui, "coloured"), dim, "a new colour waits");
        assert_eq!(shown(&ui, "late"), dim, "inserted while disabled");
        set(&mut ui, true);
        assert_eq!(shown(&ui, "coloured"), Some(NEW));
        assert_eq!(shown(&ui, "direct"), None);
        assert_eq!(shown(&ui, "late"), None);

        // The colour of an enabled row's text is the client's alone.
        ui.core().apply_ops(&[colour(6, OWN)]).unwrap();
        ui.flush();
        assert_eq!(shown(&ui, "coloured"), Some(OWN));
    }
}

/// The dimming reaches a client's text through a composite inside a
/// client's primitive, and stops at a form of the client's: that form's
/// sections say how its text looks.
#[test]
fn a_disabled_rows_dimming_stops_at_a_clients_nested_form() {
    for in_stack in [false, true] {
        let mut ops = vec![
            create(1, "Section"),
            create(2, "LabeledContent"),
            prop(2, "label", text("Cost")),
            column(3),
            slot(2, "content", 3),
            slot(1, "rows", 2),
            create(4, "VStack"),
            insert(3, 4),
        ];
        ops.extend(label(5, "stacked"));
        ops.push(slot(4, "children", 5));
        ops.extend([
            create(6, "Form"),
            create(7, "Section"),
            create(8, "LabeledContent"),
        ]);
        ops.push(prop(8, "label", text("Inner")));
        ops.extend(label(9, "nested"));
        ops.extend([
            slot(8, "content", 9),
            slot(7, "rows", 8),
            slot(6, "sections", 7),
            if in_stack {
                slot(4, "children", 6)
            } else {
                insert(3, 6)
            },
            prop(1, "enabled", Value::Bool(false)),
            open(1),
        ]);
        let mut ui = client(&ops);
        let shown = |ui: &HeadlessUi, t: &str| ui.widget(ui.find_by_text(t).unwrap()).text_color;
        assert!(shown(&ui, "stacked").is_some(), "in a stack: {in_stack}");
        assert_eq!(shown(&ui, "nested"), None, "in a stack: {in_stack}");
        // The nested form's own section dims it.
        ui.core()
            .apply_ops(&[
                prop(7, "enabled", Value::Bool(false)),
                prop(1, "enabled", Value::Bool(true)),
            ])
            .unwrap();
        ui.flush();
        assert_eq!(shown(&ui, "stacked"), None, "in a stack: {in_stack}");
        assert!(shown(&ui, "nested").is_some(), "in a stack: {in_stack}");
    }
}

/// A disabled row leaves the text of whatever the user operates its own
/// colour, and dims the rest, alike in what a builder made and in what a
/// client did with ops.
#[test]
fn both_walks_agree_on_what_draws_its_own_disabled_text() {
    use crate::components::LabeledContent;
    use crate::protocol::{ColorValue, Rgba};
    use crate::{Checkbox, Column, Prop, Row, Scroll, Surface, Switch, Text, View};
    const OWN: Rgba = Rgba::rgb(9, 8, 7);
    fn own() -> Text {
        Text::new("own").color(OWN)
    }
    type Case = (&'static str, NodeKind, EventMask, fn() -> View, bool);
    let cases: [Case; 9] = [
        (
            "column",
            NodeKind::Column,
            EventMask::NONE,
            || Column::new().child(own()).into(),
            true,
        ),
        (
            "row",
            NodeKind::Row,
            EventMask::NONE,
            || Row::new().child(own()).into(),
            true,
        ),
        (
            "scroll",
            NodeKind::Scroll,
            EventMask::NONE,
            || Scroll::new(own()).into(),
            true,
        ),
        (
            "surface",
            NodeKind::Surface,
            EventMask::NONE,
            || Surface::new().child(own()).into(),
            true,
        ),
        (
            "hovered surface",
            NodeKind::Surface,
            EventMask::HOVER,
            || Surface::new().on_hover(|_| {}).child(own()).into(),
            true,
        ),
        (
            "clicked surface",
            NodeKind::Surface,
            EventMask::CLICKED,
            || Surface::new().on_click(|| {}).child(own()).into(),
            false,
        ),
        (
            "surface with keys",
            NodeKind::Surface,
            EventMask::KEY_DOWN,
            || Surface::new().on_key_down(|_, _| {}).child(own()).into(),
            false,
        ),
        // Leaves: their own text, beside a text that dims.
        (
            "checkbox",
            NodeKind::Checkbox,
            EventMask::NONE,
            || {
                Column::new()
                    .child(Checkbox::new("title"))
                    .child(own())
                    .into()
            },
            true,
        ),
        (
            "switch",
            NodeKind::Switch,
            EventMask::NONE,
            || Column::new().child(Switch::new()).child(own()).into(),
            true,
        ),
    ];
    let shown = |ui: &HeadlessUi| ui.widget(ui.find_by_text("own").unwrap()).text_color;
    for (name, kind, events, build, dims) in cases {
        let built = HeadlessUi::new(App::new().window(Window::new("t", move || {
            Form::new()
                .section(
                    Section::untitled()
                        .enabled(false)
                        .row(LabeledContent::new("Row", build)),
                )
                .into()
        })));
        // The same as ops, the listener set before and after.
        for listen_late in [false, true] {
            let leaf = matches!(kind, NodeKind::Checkbox | NodeKind::Switch);
            let mut ops = vec![
                create(1, "Section"),
                prop(1, "enabled", Value::Bool(false)),
                create(2, "LabeledContent"),
                prop(2, "label", text("Row")),
                primitive(3, if leaf { NodeKind::Column } else { kind }),
            ];
            if leaf {
                ops.extend([primitive(5, kind), insert(3, 5)]);
            }
            ops.extend(label(4, "own"));
            ops.push(Op::SetProp {
                id: NodeId(4),
                prop: Prop::TextColor(Some(ColorValue::Rgba(OWN))),
            });
            let listen = Op::Listen {
                id: NodeId(3),
                events,
            };
            ops.extend([insert(3, 4), slot(2, "content", 3), slot(1, "rows", 2)]);
            if !listen_late {
                ops.insert(5, listen.clone());
            }
            ops.push(open(1));
            let mut ui = client(&ops);
            if listen_late {
                ui.core().apply_ops(&[listen]).unwrap();
                ui.flush();
            }
            let what = format!("{name}, listening late {listen_late}");
            assert_eq!(shown(&ui) != Some(OWN), dims, "{what}: the client's");
            assert_eq!(shown(&built) != Some(OWN), dims, "{what}: the builder's");
            // A text put into it while disabled is no different.
            ui.core()
                .apply_ops(&[label(6, "late"), vec![insert(3, 6)]].concat())
                .unwrap();
            ui.flush();
            let late = ui.widget(ui.find_by_text("late").unwrap()).text_color;
            assert_eq!(late.is_some(), dims, "{what}: inserted");
            // Listening to nothing, a surface is only a container.
            ui.core()
                .apply_ops(&[Op::Listen {
                    id: NodeId(3),
                    events: EventMask::NONE,
                }])
                .unwrap();
            ui.flush();
            assert_ne!(shown(&ui), Some(OWN), "{what}: no listener");
            ui.core()
                .apply_ops(&[prop(1, "enabled", Value::Bool(true))])
                .unwrap();
            ui.flush();
            assert_eq!(shown(&ui), Some(OWN), "{what}: enabled");
        }
    }
}

/// A `Table` composite (a store underneath) sorts by a header click.
#[test]
fn a_table_composite_sorts_by_a_header_click() {
    let row = |key: &str, cell: &str| {
        Value::Record(vec![
            ("key".into(), text(key)),
            ("cells".into(), Value::List(vec![text(cell)])),
        ])
    };
    let mut ui = client(&[
        create(1, "Table"),
        prop(
            1,
            "columns",
            Value::List(vec![Value::Record(vec![
                ("key".into(), text("name")),
                ("title".into(), text("Name")),
            ])]),
        ),
        prop(
            1,
            "items",
            Value::List(vec![row("a", "beta"), row("b", "alpha"), row("c", "gamma")]),
        ),
        open(1),
    ]);
    let table = *ui
        .widgets
        .iter()
        .find(|(_, w)| w.kind == WidgetKind::Table)
        .expect("a native table")
        .0;
    let names = |ui: &HeadlessUi| {
        (0..3)
            .map(|i| ui.table(table).row(i).unwrap().cells[0].text.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&ui), ["beta", "alpha", "gamma"]);
    let column = ui.table(table).model.as_ref().unwrap().columns[0].id;
    ui.click_table_header(table, column);
    assert_eq!(names(&ui), ["alpha", "beta", "gamma"]);
    ui.click_table_header(table, column);
    assert_eq!(names(&ui), ["gamma", "beta", "alpha"]);
}

// ---------------------------------------------------------------------------
// Client props: `Op::SetProp` on a composite

fn set(id: u64, prop: Prop) -> Op {
    Op::SetProp {
        id: NodeId(id),
        prop,
    }
}

fn app_theme(theme: ThemeSpec) -> Op {
    Op::SetTheme {
        target: ThemeTarget::App,
        theme,
    }
}

fn kit_spec() -> ThemeSpec {
    ThemeSpec::Kit(Box::new(kit()))
}

/// Node 1 of kind `spec`, with enough set to show something: its texts,
/// its items and a label in each slot.
fn filled(spec: &CompositeSpec) -> Vec<Op> {
    let mut ops = vec![create(1, spec.name)];
    for p in spec.props {
        match (p.name, p.ty) {
            ("icon", _) => ops.push(prop(1, p.name, text("search"))),
            ("url", _) => ops.push(prop(1, p.name, text("https://example.com/"))),
            ("autosave" | "selectedKey" | "placeholder" | "a11yLabel", _) => {}
            (_, PropType::Text | PropType::OptText) if !p.stream => {
                ops.push(prop(1, p.name, text("Text")));
            }
            ("items" | "options", PropType::TextList) => {
                ops.push(prop(1, p.name, Value::List(vec![text("A"), text("B")])));
            }
            ("items", PropType::Records(fields)) => {
                let texts = ["key", "title"].into_iter();
                let known = texts.filter(|n| fields.iter().any(|f| f.name == *n));
                let row = known.map(|n| (n.to_string(), text(n))).collect();
                ops.push(prop(1, p.name, Value::List(vec![Value::Record(row)])));
            }
            _ => {}
        }
    }
    for (i, s) in spec.slots.iter().enumerate() {
        let id = 10 + i as u64;
        ops.extend(label(id, s.name));
        ops.push(slot(1, s.name, id));
    }
    ops
}

/// `filled(spec)` between two labels in a stack, or only the labels.
fn between_labels(node: Vec<Op>) -> Vec<Op> {
    let mut ops = vec![create(100, "VStack")];
    ops.extend(label(101, "before"));
    ops.extend(label(102, "after"));
    ops.push(slot(100, "children", 101));
    if !node.is_empty() {
        ops.extend(node);
        ops.push(slot(100, "children", 1));
    }
    ops.extend([slot(100, "children", 102), open(100)]);
    ops
}

/// A value for the client prop `name` that no kind sets itself.
fn client_value(name: &str) -> Prop {
    match name {
        "Hidden" => Prop::Hidden(true),
        "Tooltip" => Prop::Tooltip("client tip".into()),
        "AccessibilityLabel" => Prop::AccessibilityLabel("client name".into()),
        "AccessibilityHelp" => Prop::AccessibilityHelp("client help".into()),
        "AccessibilityHidden" => Prop::AccessibilityHidden(true),
        "AccessibilityIdentifier" => Prop::AccessibilityIdentifier("client-id".into()),
        "AccessibilitySelected" => Prop::AccessibilitySelected(true),
        "AccessibilityRequired" => Prop::AccessibilityRequired(true),
        other => panic!("no value for {other}"),
    }
}

fn sends(batch: &[Mutation], wanted: &Prop) -> bool {
    batch.iter().any(|m| match m {
        Mutation::SetProp { prop, .. } => prop == wanted,
        Mutation::Create { props, .. } => props.contains(wanted),
        _ => false,
    })
}

/// Which tier `theme` draws in, for a message.
fn tier(theme: &ThemeSpec) -> &'static str {
    match theme {
        ThemeSpec::System => "the platform's look",
        _ => "a kit",
    }
}

/// Whether `widget` has the client prop `prop`.
fn holds(widget: &crate::headless::FakeWidget, prop: &Prop) -> bool {
    match prop {
        Prop::Tooltip(t) => widget.tooltip.as_ref() == Some(t),
        Prop::AccessibilityLabel(t) => widget.a11y_label.as_ref() == Some(t),
        Prop::AccessibilityHelp(t) => widget.a11y_help.as_ref() == Some(t),
        Prop::AccessibilityIdentifier(t) => widget.a11y_identifier.as_ref() == Some(t),
        Prop::AccessibilityHidden(b) => widget.a11y_hidden == *b,
        Prop::AccessibilitySelected(b) => widget.chrome.a11y_selected == *b,
        Prop::AccessibilityRequired(b) => widget.chrome.a11y_required == *b,
        other => panic!("not read back: {other:?}"),
    }
}

/// `subject` is the same word for every kind, so none has a prop, an alias or
/// a widget prop of its own by that name, which would never be written.
#[test]
fn no_kind_has_a_prop_called_subject() {
    for word in [super::host::SUBJECT, super::host::MAYBE_SUBJECT] {
        for spec in registry() {
            let own = spec.prop(word).is_some();
            let widgets = spec.client_props.iter();
            let widgets = widgets.filter(|name| name.eq_ignore_ascii_case(word));
            assert!(!own && widgets.count() == 0, "{}", spec.name);
        }
    }
}

/// Every kind that has no record takes it, with a number, when it is made and
/// when it is shown, and sends the backend nothing for it. Anything else is
/// refused, and so is the number alone where a record comes with it.
#[test]
fn every_kind_without_a_record_takes_subject() {
    let words = [super::host::SUBJECT, super::host::MAYBE_SUBJECT];
    for (spec, word) in registry().iter().flat_map(|s| words.map(|w| (s, w))) {
        let made = [create(1, spec.name), prop(1, word, Value::Int(1))];
        let core = UiCore::new(App::new());
        core.init();
        let taken = core.apply_ops(&made);
        if !spec.record.is_empty() {
            let bad = matches!(&taken, Err(OpError::BadRecord(_)));
            assert!(bad, "{}: {taken:?}", spec.name);
            continue;
        }
        assert!(taken.is_ok(), "{}: {taken:?}", spec.name);

        let mut ui = client(&filled(spec));
        for number in [7, 0, i64::MAX] {
            let batch = apply_and_take(&mut ui, &[prop(1, word, Value::Int(number))]);
            assert!(batch.is_empty(), "{}: {batch:?}", spec.name);
        }
        let others = [
            Value::Null,
            Value::Bool(true),
            text("1"),
            Value::Number(1.0),
            Value::Int(-1),
        ];
        for value in others {
            let refused = ui.core().apply_ops(&[prop(1, word, value.clone())]);
            let bad = matches!(&refused, Err(OpError::BadPropValue { .. }));
            assert!(bad, "{}, {value:?}: {refused:?}", spec.name);
        }
        let other = ui.core().apply_ops(&[prop(1, "subjects", Value::Null)]);
        assert!(other.is_err(), "{}: only that word", spec.name);
    }
}

/// Every kind takes the props it declares, in the platform's tier and in a
/// kit's: each reaches a widget, and again when the tier changes and the
/// widgets are new; a re-render keeps it.
#[test]
fn every_client_prop_a_kind_declares_reaches_a_widget_and_survives() {
    let mut missing = Vec::new();
    for spec in registry() {
        for &name in spec.client_props.iter().filter(|n| **n != "Hidden") {
            let wanted = client_value(name);
            for (from, to) in [
                (ThemeSpec::System, kit_spec()),
                (kit_spec(), ThemeSpec::System),
            ] {
                let mut ops = vec![app_theme(from.clone())];
                ops.extend(between_labels(filled(spec)));
                let mut ui = client(&ops);
                let batch = apply_and_take(&mut ui, &[set(1, wanted.clone())]);
                if !sends(&batch, &wanted) {
                    missing.push(format!("{} {name} under {}", spec.name, tier(&from)));
                    continue;
                }
                // Another prop changes and the kind renders again: the
                // widget is the same one, and still has the value.
                let holder = |ui: &HeadlessUi| {
                    let mut has: Vec<_> = ui.widgets.iter().collect();
                    has.retain(|(_, w)| holds(w, &wanted));
                    has.iter().map(|(id, _)| **id).collect::<Vec<_>>()
                };
                let held = holder(&ui);
                assert!(!held.is_empty(), "{} {name}: on no widget", spec.name);
                let mut others = spec.client_props.iter().filter(|n| **n != "Hidden");
                let other = others.find(|n| **n != name);
                let mut ops = vec![with_margin(1, 7.0)];
                ops.extend(other.map(|other| set(1, client_value(other))));
                let batch = apply_and_take(&mut ui, &ops);
                assert!(
                    other.is_none() || !batch.is_empty(),
                    "{} {name}: nothing else changed",
                    spec.name
                );
                assert_eq!(holder(&ui), held, "{} {name}: re-render", spec.name);

                let batch = apply_and_take(&mut ui, &[app_theme(to)]);
                let swapped = batch.iter().any(|m| matches!(m, Mutation::Create { .. }));
                if swapped && !sends(&batch, &wanted) {
                    missing.push(format!(
                        "{} {name} after leaving {}",
                        spec.name,
                        tier(&from)
                    ));
                }
            }
        }
    }
    assert!(missing.is_empty(), "lost: {missing:#?}");
}

/// A hidden composite takes no space, whatever its kind builds, and comes
/// back as it was; a new tier keeps it hidden.
#[test]
fn a_hidden_composite_takes_no_space_and_comes_back() {
    let mut wrong = Vec::new();
    for spec in registry() {
        if !spec.client_props.contains(&"Hidden") {
            continue;
        }
        for (from, to) in [
            (ThemeSpec::System, kit_spec()),
            (kit_spec(), ThemeSpec::System),
        ] {
            let ops = |node| {
                let mut ops = vec![app_theme(from.clone())];
                ops.extend(between_labels(node));
                ops
            };
            let after = |ui: &HeadlessUi| ui.widget(ui.find_by_text("after").unwrap()).frame;
            let mut without = client(&ops(vec![]));
            let mut ui = client(&ops(filled(spec)));
            let shown = dump(&ui);
            ui.core().apply_ops(&[set(1, Prop::Hidden(true))]).unwrap();
            ui.flush();
            if after(&ui) != after(&without) {
                wrong.push(format!("{} takes space under {}", spec.name, tier(&from)));
                continue;
            }
            ui.core().apply_ops(&[set(1, Prop::Hidden(false))]).unwrap();
            ui.flush();
            if dump(&ui) != shown {
                wrong.push(format!(
                    "{} came back different under {}",
                    spec.name,
                    tier(&from)
                ));
            }
            ui.core()
                .apply_ops(&[set(1, Prop::Hidden(true)), app_theme(to.clone())])
                .unwrap();
            ui.flush();
            without.core().apply_ops(&[app_theme(to)]).unwrap();
            without.flush();
            if after(&ui) != after(&without) {
                wrong.push(format!(
                    "{} reappears on leaving {}",
                    spec.name,
                    tier(&from)
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A prop a kind does not take is an error that names it, and nothing
/// changes; so is any widget prop on a kind its owner reads as data.
#[test]
fn a_prop_a_composite_does_not_take_is_refused_by_name() {
    let refused = |ui: &HeadlessUi, prop: Prop, name: &str| {
        assert_eq!(
            ui.core().apply_ops(&[set(1, prop)]).unwrap_err(),
            OpError::UnknownProp {
                id: NodeId(1),
                name: name.into()
            }
        );
    };
    for spec in registry() {
        let ui = client(&between_labels(filled(spec)));
        let before = dump(&ui);
        refused(&ui, Prop::Text("x".into()), "Text");
        refused(&ui, Prop::Enabled(false), "Enabled");
        for name in super::WIDGET_PROPS {
            if !spec.client_props.contains(name) {
                refused(&ui, client_value(name), name);
            }
        }
        assert_eq!(dump(&ui), before, "{}", spec.name);
    }
    let data: Vec<&str> = registry()
        .iter()
        .filter(|s| s.client_props.is_empty())
        .map(|s| s.name)
        .collect();
    assert_eq!(
        data,
        ["Section", "Field", "LabeledContent", "NavigableRow", "Pane"]
    );
}

/// The client's value wins over the kind's own, and unsetting it (an empty
/// text, `false`) gives the kind's back, on the same widget.
#[test]
fn an_unset_client_prop_gives_the_kinds_own_value_back() {
    for theme in [ThemeSpec::System, kit_spec()] {
        let mut ui = client(&[
            app_theme(theme),
            create(1, "Button"),
            prop(1, "label", text("Go")),
            prop(1, "a11yLabel", text("Own name")),
            open(1),
        ]);
        let named = |ui: &HeadlessUi, name: &str| {
            ui.widgets
                .iter()
                .find(|(_, w)| w.a11y_label.as_deref() == Some(name))
                .map(|(id, _)| *id)
        };
        let widget = named(&ui, "Own name").expect("the kind's own name");
        ui.core()
            .apply_ops(&[
                set(1, Prop::AccessibilityLabel("Client name".into())),
                set(1, Prop::Tooltip("Tip".into())),
            ])
            .unwrap();
        ui.flush();
        assert_eq!(named(&ui, "Client name"), Some(widget));
        assert_eq!(ui.widget(widget).tooltip.as_deref(), Some("Tip"));
        ui.core()
            .apply_ops(&[
                set(1, Prop::AccessibilityLabel(String::new())),
                set(1, Prop::Tooltip(String::new())),
            ])
            .unwrap();
        ui.flush();
        assert_eq!(named(&ui, "Own name"), Some(widget), "the same widget");
        let tip = ui.widget(widget).tooltip.as_deref().unwrap_or_default();
        assert_eq!(tip, "");
    }
}

// ---------------------------------------------------------------------------
// Text, Surface and the props added with them (W6-L1)

/// Every prop of `Text` and `Surface` builds what the Rust method does.
#[test]
fn text_and_surface_props_build_what_the_rust_builders_do() {
    use crate::protocol::{FontWeight, SurfaceRole, TextAlign, Truncation};
    use crate::theme::{ColorToken, MetricToken, TextRole};
    type Rust = fn() -> View;
    let long = "A line of text that is much too long for the narrow place it is in";
    let token = |name: &str| Value::Color(ColorSpec::Token(name.into()));
    let cases: Vec<(&str, Vec<Op>, Rust)> = vec![
        (
            "role and colour",
            vec![
                create(1, "Text"),
                prop(1, "text", text("Title")),
                prop(1, "role", text("LargeTitle")),
                prop(1, "color", token("Danger")),
                prop(1, "a11yLabel", text("Count")),
            ],
            || {
                Text::new("Title")
                    .text_style(TextRole::LargeTitle)
                    .color(ColorToken::Danger)
                    .a11y_label("Count")
                    .into()
            },
        ),
        (
            "lines",
            vec![
                create(1, "Text"),
                prop(1, "text", text(long)),
                prop(1, "wrap", Value::Bool(true)),
                prop(1, "lineLimit", Value::Int(2)),
                prop(1, "truncation", text("End")),
                prop(1, "align", text("Center")),
                prop(1, "weight", Value::Int(700)),
                prop(1, "selectable", Value::Bool(true)),
            ],
            || {
                Text::new("A line of text that is much too long for the narrow place it is in")
                    .wrap()
                    .line_limit(2)
                    .truncation(Truncation::End)
                    .align_text(TextAlign::Center)
                    .weight(FontWeight(700))
                    .selectable(true)
                    .into()
            },
        ),
        (
            "a card",
            vec![create(1, "Surface"), prop(1, "role", text("Card"))],
            || Surface::new().role(SurfaceRole::Card).into(),
        ),
        (
            "a swatch",
            vec![
                create(1, "Surface"),
                prop(1, "role", text("None")),
                prop(1, "background", token("Accent")),
                prop(1, "borderColor", token("Border")),
                prop(
                    1,
                    "borderWidth",
                    Value::Length(LengthSpec::Metric("BorderWidth".into(), 1.0)),
                ),
                prop(
                    1,
                    "cornerRadius",
                    Value::Length(LengthSpec::Metric("RadiusLarge".into(), 1.0)),
                ),
                prop(1, "a11yLabel", text("Swatch")),
            ],
            || {
                Surface::new()
                    .background(ColorToken::Accent)
                    .border_color(ColorToken::Border)
                    .border_width(MetricToken::BorderWidth)
                    .corner_radius(MetricToken::RadiusLarge)
                    .a11y_label("Swatch")
                    .into()
            },
        ),
    ];
    for (name, ops, rust) in cases {
        for theme in [ThemeSpec::System, kit_spec()] {
            let mut all = vec![app_theme(theme.clone())];
            all.extend(ops.clone());
            all.extend([create(100, "VStack"), slot(100, "children", 1), open(100)]);
            let ui = client(&all);
            let platform =
                crate::metrics::PlatformMetrics::platform(&crate::metrics::DefaultMetrics);
            let app = match theme {
                ThemeSpec::System => App::new(),
                _ => App::new().theme(kit().build_for(platform)),
            };
            let mut builder = HeadlessUi::new(
                app.window(
                    Window::new("Settings", move || VStack::new().child(rust()).into())
                        .size(480.0, 360.0),
                ),
            );
            builder.flush();
            assert_eq!(dump(&ui), dump(&builder), "{name} under {theme:?}");
        }
    }
}

/// A new text, a new colour and a new kit only patch a text and a surface;
/// tokens follow the kit.
#[test]
fn text_and_surface_are_patched_in_place_and_follow_the_theme() {
    let token = |name: &str| Value::Color(ColorSpec::Token(name.into()));
    let mut ui = client(&[
        app_theme(kit_spec()),
        create(1, "Surface"),
        prop(1, "background", token("Accent")),
        prop(
            1,
            "cornerRadius",
            Value::Length(LengthSpec::Metric("RadiusLarge".into(), 1.0)),
        ),
        create(2, "Text"),
        prop(2, "text", text("0")),
        prop(2, "role", text("Title1")),
        prop(2, "color", token("Accent")),
        slot(1, "children", 2),
        open(1),
    ]);
    let surface = ui.only(WidgetKind::Surface);
    let before = ui.widget(surface).background;

    only_patches(
        &apply_and_take(&mut ui, &[prop(2, "text", text("1"))]),
        "a new text",
    );
    assert!(ui.has_text("1"));
    only_patches(
        &apply_and_take(&mut ui, &[prop(2, "color", token("Danger"))]),
        "a new colour",
    );
    only_patches(
        &apply_and_take(&mut ui, &[prop(1, "background", token("Danger"))]),
        "a new background",
    );
    assert_ne!(ui.widget(surface).background, before);
    ui.core()
        .apply_ops(&[prop(1, "background", token("Accent"))])
        .unwrap();
    ui.flush();
    assert_eq!(ui.widget(surface).background, before);
    let radius = ui.widget(surface).corner_radius;

    let other = DesignKit::aluminium().radius(crate::theme::RadiusScale::pill(20.0));
    let batch = apply_and_take(&mut ui, &[app_theme(ThemeSpec::Kit(Box::new(other)))]);
    only_patches(&batch, "another kit");
    let accent = ui.widget(surface).background;
    assert_ne!(accent, before, "the kit's accent");
    assert_ne!(ui.widget(surface).corner_radius, radius, "the kit's radius");

    // Clearing the colours gives the role's and the platform's own back.
    ui.core()
        .apply_ops(&[
            prop(1, "background", Value::Null),
            prop(2, "color", Value::Null),
        ])
        .unwrap();
    ui.flush();
    assert_ne!(ui.widget(ui.only(WidgetKind::Surface)).background, accent);
}

/// Node 1 as the inspector of a split view with a saved state, which is
/// another widget without one.
fn in_an_inspector() -> Vec<Op> {
    let mut ops = vec![create(100, "NavigationSplit")];
    ops.extend(label(101, "content"));
    ops.extend([
        prop(100, "collapseBelow", Value::Number(0.0)),
        prop(100, "inspectorCollapseBelow", Value::Number(400.0)),
        prop(100, "autosave", text("panes")),
        slot(100, "content", 101),
        slot(100, "inspector", 1),
        open(100),
    ]);
    ops
}

/// Take node 1's `kind` widget down and build it again; the mutations.
fn remount(ui: &mut HeadlessUi, kind: WidgetKind) -> Vec<Mutation> {
    let before = ui.only(kind);
    let batch = apply_and_take(ui, &[prop(100, "autosave", Value::Null)]);
    assert_ne!(ui.only(kind), before, "a new widget");
    batch
}

/// `clear` and `append` act in the order they were written, and an action
/// runs once: no re-render, theme or remount runs it again.
#[test]
fn a_log_is_cleared_in_order_and_only_once() {
    let mut ui = client(
        &[
            create(1, "LogView"),
            prop(1, "append", text("old\n")),
            prop(1, "clear", Value::Bool(true)),
            prop(1, "append", text("new\n")),
        ]
        .into_iter()
        .chain(in_an_inspector())
        .collect::<Vec<_>>(),
    );
    let shown = |ui: &HeadlessUi| ui.widget(ui.only(WidgetKind::LogView)).text.clone();
    assert_eq!(shown(&ui), "new\n");
    let apply = |ui: &mut HeadlessUi, ops: &[Op]| {
        ui.core().apply_ops(ops).unwrap();
        ui.flush();
    };
    apply(
        &mut ui,
        &[
            prop(1, "append", text("a\n")),
            prop(1, "clear", Value::Bool(true)),
            prop(1, "append", text("b\n")),
        ],
    );
    assert_eq!(shown(&ui), "b\n");
    // `false` is no action.
    apply(&mut ui, &[prop(1, "clear", Value::Bool(false))]);
    apply(&mut ui, &[prop(1, "followTail", Value::Bool(false))]);
    assert_eq!(shown(&ui), "b\n", "never again");
    let batch = remount(&mut ui, WidgetKind::LogView);
    assert!(
        !batch
            .iter()
            .any(|m| matches!(m, Mutation::SetProp { prop: Prop::Text(t), .. } if t.is_empty())),
        "cleared again: {batch:?}"
    );
    apply(&mut ui, &[prop(1, "append", text("c\n"))]);
    assert!(shown(&ui).ends_with("c\n"), "{:?}", shown(&ui));
}

/// Who has the page's keys first comes and goes, and the page stays.
#[test]
fn a_web_view_gets_its_keys_first_and_gives_them_back() {
    use crate::protocol::WebKeys;
    let mut ui = client(
        &[
            create(1, "WebView"),
            prop(1, "url", text("https://example.com/")),
        ]
        .into_iter()
        .chain(in_an_inspector())
        .collect::<Vec<_>>(),
    );
    let web = ui.only(WidgetKind::WebView);
    assert_eq!(ui.widget(web).chrome.web_keys, WebKeys::AppFirst);
    for (given, keys) in [
        (text("PageFirst"), WebKeys::PageFirst),
        (text("AppFirst"), WebKeys::AppFirst),
        (text("PageFirst"), WebKeys::PageFirst),
        (Value::Null, WebKeys::AppFirst),
    ] {
        apply_and_take(&mut ui, &[prop(1, "keys", given)]);
        assert_eq!(ui.only(WidgetKind::WebView), web, "the same page");
        assert_eq!(ui.widget(web).chrome.web_keys, keys);
    }
}

/// Each `reload` loads the page once, in order with the messages, and
/// never again on a re-render, a new theme or a remount.
#[test]
fn a_web_view_reloads_once_per_write() {
    let mut ui = client(
        &[
            create(1, "WebView"),
            prop(1, "url", text("https://example.com/")),
            prop(1, "maxRestarts", Value::Int(1)),
        ]
        .into_iter()
        .chain(in_an_inspector())
        .collect::<Vec<_>>(),
    );
    let web = |ui: &HeadlessUi| ui.only(WidgetKind::WebView);
    assert_eq!(ui.widget(web(&ui)).chrome.max_restarts, Some(1));
    let batch = apply_and_take(
        &mut ui,
        &[
            prop(1, "postMessage", text("one")),
            prop(1, "reload", Value::Bool(true)),
            prop(1, "postMessage", text("two")),
        ],
    );
    let order: Vec<&str> = batch
        .iter()
        .filter_map(|m| match m {
            Mutation::ReloadWebView { .. } => Some("reload"),
            Mutation::PostWebMessage { .. } => Some("message"),
            _ => None,
        })
        .collect();
    assert_eq!(order, ["message", "reload", "message"]);
    assert_eq!(ui.widget(web(&ui)).chrome.reloads, 1);
    for ops in [
        vec![prop(1, "reload", Value::Bool(false))],
        vec![prop(1, "maxRestarts", Value::Null)],
    ] {
        let batch = apply_and_take(&mut ui, &ops);
        assert!(
            !batch
                .iter()
                .any(|m| matches!(m, Mutation::ReloadWebView { .. })),
            "{ops:?}"
        );
    }
    remount(&mut ui, WidgetKind::WebView);
    assert_eq!(ui.widget(web(&ui)).chrome.reloads, 0, "the new one");
}

/// A split view's detail, its widths and what they build match the Rust
/// builder; stacked, `detailShown` chooses the pane and the Back button
/// writes it back and reports it.
#[test]
fn a_navigation_split_takes_a_detail_and_width_ranges() {
    use crate::components::shell::NavigationSplit;
    use crate::theme::WidthRange;
    let width = |min: f64, ideal: f64, max: f64| {
        Value::Record(vec![
            ("min".into(), Value::Number(min)),
            ("ideal".into(), Value::Number(ideal)),
            ("max".into(), Value::Number(max)),
        ])
    };
    let mut ops = vec![create(1, "NavigationSplit")];
    for (id, name) in [(2, "sidebar"), (3, "content"), (4, "detail")] {
        ops.extend(label(id, &format!("the {name}")));
        ops.push(slot(1, name, id));
    }
    ops.extend([
        prop(1, "sidebarWidth", width(120.0, 150.0, 200.0)),
        prop(1, "contentWidth", width(100.0, 140.0, 180.0)),
        Op::Listen {
            id: NodeId(1),
            events: EventMask::TOGGLED,
        },
        open(1),
    ]);
    let mut ui = client(&ops);
    let mut builder = HeadlessUi::new(
        App::new().window(
            Window::new("Settings", || {
                NavigationSplit::new(|| Text::new("the sidebar"), || Text::new("the content"))
                    .detail(|| Text::new("the detail"))
                    .sidebar_width(WidthRange::new(120.0, 150.0, 200.0))
                    .content_width(WidthRange::new(100.0, 140.0, 180.0))
                    .into()
            })
            .size(480.0, 360.0),
        ),
    );
    builder.flush();
    let resize = |ui: &mut HeadlessUi, width: f32| {
        ui.resize(WindowId(1), width, 360.0);
        ui.flush();
    };
    let window = *builder.windows.keys().next().unwrap();
    for w in [480.0, 1000.0] {
        resize(&mut ui, w);
        builder.resize(window, w, 360.0);
        builder.flush();
        assert_eq!(dump(&ui), dump(&builder), "{w}");
    }

    resize(&mut ui, 480.0);
    let shows = |ui: &HeadlessUi, t: &str| ui.find_by_text(t).is_some_and(|id| !ui.is_hidden(id));
    assert!(shows(&ui, "the content") && !shows(&ui, "the detail"));
    ui.core()
        .apply_ops(&[prop(1, "detailShown", Value::Bool(true))])
        .unwrap();
    ui.flush();
    assert!(shows(&ui, "the detail") && !shows(&ui, "the content"));
    ui.core().take_app_events();
    let back = |w: &crate::headless::FakeWidget| w.a11y_label.as_deref() == Some("Back");
    let back = *ui.widgets.iter().find(|(_, w)| back(w)).expect("Back").0;
    ui.click_id(back);
    ui.flush();
    assert!(shows(&ui, "the content"), "back");
    let toggled: Vec<NodeEventKind> = ui
        .core()
        .take_app_events()
        .into_iter()
        .filter_map(|e| match e {
            AppEvent::Node {
                id: NodeId(1),
                kind,
                ..
            } => Some(kind),
            _ => None,
        })
        .collect();
    assert_eq!(toggled, [NodeEventKind::Toggled(false)]);
}

/// A slider's `step` and the rows' `testId`s reach their widgets.
#[test]
fn slider_steps_and_row_test_ids_reach_the_widgets() {
    let ui = client(&[
        create(1, "Slider"),
        prop(1, "max", Value::Number(10.0)),
        prop(1, "step", Value::Number(2.5)),
        open(1),
    ]);
    assert_eq!(ui.widget(ui.only(WidgetKind::Slider)).step, 2.5);

    for (kind, field) in [("List", "testId"), ("Sidebar", "testId")] {
        let row = Value::Record(vec![
            ("key".into(), text("k")),
            ("title".into(), text("Row")),
            (field.into(), text("my-row")),
        ]);
        let ui = client(&[
            create(1, kind),
            prop(1, "items", Value::List(vec![row])),
            open(1),
        ]);
        assert!(ui.find_by_test_id("my-row").is_some(), "{kind}");
    }
}

/// An error or a subtitle that comes and goes while the user types must not
/// take the focus: the field's control stays the widget it was, in every
/// form style. The same tree as `Field::error_with`'s in Rust.
#[test]
fn a_field_keeps_its_control_while_a_note_comes_and_goes() {
    const NOTE: &str = "Not a number.";
    for name in ["error", "subtitle"] {
        for style in ["Automatic", "Grouped", "Columns", "Stacked"] {
            for theme in [ThemeSpec::System, kit_spec()] {
                let mut ui = client(&[
                    app_theme(theme.clone()),
                    create(1, "Form"),
                    prop(1, "style", text(style)),
                    create(2, "Field"),
                    prop(2, "label", text("Amount")),
                    prop(2, name, Value::Null),
                    create(3, "TextInput"),
                    slot(2, "control", 3),
                    slot(1, "sections", 2),
                    open(1),
                ]);
                let shown = |ui: &HeadlessUi| {
                    ui.widgets
                        .values()
                        .any(|w| w.kind == WidgetKind::Label && w.text == NOTE && !w.hidden)
                };
                let input = ui.only(WidgetKind::TextInput);
                ui.focus(input);
                assert!(!shown(&ui), "{name}, {style}");
                for value in [text(NOTE), Value::Null, text(NOTE)] {
                    let on = value != Value::Null;
                    let sent = apply_and_take(&mut ui, &[prop(2, name, value)]);
                    assert!(
                        !sent.iter().any(|m| matches!(m, Mutation::Create { .. })),
                        "{name}, {style}: {sent:?}"
                    );
                    assert_eq!(ui.only(WidgetKind::TextInput), input, "{name}, {style}");
                    assert_eq!(
                        ui.focused(),
                        Some(input),
                        "{name}, {style}: the focus stays"
                    );
                    assert_eq!(shown(&ui), on, "{name}, {style}");
                }
            }
        }
    }
}

/// A child that comes into a slot before others, or goes from before them,
/// leaves their widgets alone.
#[test]
fn a_slot_child_that_comes_or_goes_leaves_the_others_mounted() {
    // A client's own nodes, which the composite adopts.
    slot_changes_keep_the_other_inputs(own_input);
    // Composites, which it renders as part of itself.
    slot_changes_keep_the_other_inputs(composite_input);
    // The same in a theme of their own, which mounts a scope.
    slot_changes_keep_the_other_inputs(|id| {
        let mut ops = composite_input(id);
        ops.push(Op::SetTheme {
            target: ThemeTarget::Node(NodeId(id)),
            theme: ThemeSpec::Kit(Box::new(kit())),
        });
        ops
    });
}

fn composite_input(id: u64) -> Vec<Op> {
    vec![
        create(id, "TextInput"),
        prop(id, "a11yLabel", text(&id.to_string())),
    ]
}

fn slot_changes_keep_the_other_inputs(node: impl Fn(u64) -> Vec<Op>) {
    let mut ops = vec![create(1, "VStack")];
    for id in [2, 3, 4] {
        ops.extend(node(id));
        if id != 3 {
            ops.push(slot(1, "children", id));
        }
    }
    ops.push(open(1));
    let mut ui = client(&ops);
    let input = |ui: &HeadlessUi, name: &str| {
        let hit = ui.widgets.iter().find(|(_, w)| {
            w.kind == WidgetKind::TextInput && w.a11y_label.as_deref() == Some(name)
        });
        hit.map(|(id, _)| (*id, ui.absolute_frame(*id).y))
    };
    let (first, last) = (input(&ui, "2").unwrap().0, input(&ui, "4").unwrap().0);
    ui.focus(last);
    apply_and_take(
        &mut ui,
        &[Op::InsertSlotChild {
            parent: NodeId(1),
            slot: "children".into(),
            child: NodeId(3),
            before: Some(NodeId(4)),
        }],
    );
    assert_eq!(input(&ui, "2").unwrap().0, first);
    assert_eq!(input(&ui, "4").unwrap().0, last, "after an insertion");
    assert_eq!(ui.focused(), Some(last));
    let y = |name: &str| input(&ui, name).unwrap().1;
    assert!(y("2") < y("3") && y("3") < y("4"));
    apply_and_take(&mut ui, &[Op::RemoveNode { id: NodeId(2) }]);
    assert_eq!(input(&ui, "4").unwrap().0, last, "after a removal");
    assert_eq!(ui.focused(), Some(last));
}

/// Every kind that lists its children in one container keeps those that
/// stay. (A `Grid` builds rows around them, and a `Form` around its fields:
/// those are matched by position.)
#[test]
fn every_container_keeps_the_children_that_stay() {
    for container in ["VStack", "HStack", "Page", "Group", "Surface"] {
        for node in [own_input, composite_input] {
            let mut ops = vec![create(1, container)];
            ops.extend([2, 3].into_iter().flat_map(node));
            ops.extend(arrange(&[2, 3]));
            ops.push(open(1));
            let mut ui = client(&ops);
            let inputs = |ui: &HeadlessUi| {
                let inputs = ui.widgets.iter().filter_map(|(id, w)| {
                    let input = w.kind == WidgetKind::TextInput;
                    input.then(|| (w.a11y_label.clone().unwrap(), *id))
                });
                inputs.collect::<std::collections::BTreeMap<_, _>>()
            };
            let before = inputs(&ui);
            let mut ops = node(4);
            ops.extend(arrange(&[4, 3, 2]));
            apply_and_take(&mut ui, &ops);
            let mut after = inputs(&ui);
            assert!(after.remove("4").is_some());
            assert_eq!(after, before, "{container}");
        }
    }
}

/// A client's own text input, named `id`, which a composite adopts.
fn own_input(id: u64) -> Vec<Op> {
    use crate::Prop;
    vec![
        Op::CreateNode {
            id: NodeId(id),
            kind: NodeKind::TextInput,
        },
        Op::SetProp {
            id: NodeId(id),
            prop: Prop::AccessibilityLabel(id.to_string()),
        },
    ]
}

/// A text the composite around it renders as an element of its own.
fn inline_text(id: u64) -> Vec<Op> {
    vec![create(id, "Text"), prop(id, "text", text(&id.to_string()))]
}

/// Put `children` in the slot of node 1, in this order.
fn arrange(children: &[u64]) -> impl Iterator<Item = Op> + '_ {
    children.iter().map(|id| slot(1, "children", *id))
}

/// The slot's widgets in native order, each with the id that names it.
fn named_widgets(ui: &HeadlessUi) -> Vec<(u64, crate::protocol::WidgetId)> {
    let window = *ui.windows.keys().next().unwrap();
    ui.native_children(NativeParent::Window(window))
        .into_iter()
        .map(|w| {
            let widget = ui.widget(w);
            let name = widget.a11y_label.as_deref().unwrap_or(&widget.text);
            (name.parse().expect("a named widget"), w)
        })
        .collect()
}

/// A mounted VStack (node 1) of `children`; ids from 100 are composites,
/// which it renders inline.
fn stack_of(children: &[u64]) -> HeadlessUi {
    let mut ops = vec![create(1, "VStack")];
    ops.extend(children.iter().flat_map(|id| any_child(*id)));
    ops.extend(arrange(children));
    ops.push(open(1));
    client(&ops)
}

fn any_child(id: u64) -> Vec<Op> {
    if id < 100 {
        own_input(id)
    } else {
        inline_text(id)
    }
}

fn widgets_made(batch: &[Mutation]) -> usize {
    let made = |m: &&Mutation| matches!(m, Mutation::Create { .. });
    batch.iter().filter(made).count()
}

/// Replacing one of a slot's nodes leaves those after it mounted, with
/// their text, caret focus, composition and scroll position.
#[test]
fn replacing_a_slot_child_leaves_the_state_of_the_others() {
    let mut ops = vec![create(1, "VStack")];
    ops.extend([2, 3, 4].into_iter().flat_map(own_input));
    ops.push(Op::CreateNode {
        id: NodeId(5),
        kind: NodeKind::Scroll,
    });
    ops.extend(style_height(5, 40.0));
    for id in [6, 7, 8] {
        ops.extend(label(id, "line"));
        ops.extend(style_height(id, 40.0));
    }
    ops.push(Op::CreateNode {
        id: NodeId(9),
        kind: NodeKind::Column,
    });
    ops.extend([6, 7, 8].map(|child| insert(9, child)));
    ops.push(insert(5, 9));
    ops.extend(arrange(&[2, 3, 4, 5]));
    ops.push(open(1));
    let mut ui = client(&ops);
    let input = |ui: &HeadlessUi, id: u64| {
        let name = id.to_string();
        let hit = ui
            .widgets
            .iter()
            .find(|(_, w)| w.a11y_label.as_deref() == Some(&*name));
        *hit.expect("an input").0
    };
    let (two, three, four) = (input(&ui, 2), input(&ui, 3), input(&ui, 4));
    let scroll = ui.only(WidgetKind::Scroll);
    ui.type_text(two, "typed");
    ui.focus(four);
    ui.compose_text(four, "にほ");
    ui.scroll_to(scroll, 0.0, 30.0);
    let composing = format!("{:?}", ui.widget(four));

    let mut ops = vec![Op::RemoveNode { id: NodeId(3) }];
    ops.extend(own_input(10));
    ops.push(Op::InsertSlotChild {
        parent: NodeId(1),
        slot: "children".into(),
        child: NodeId(10),
        before: Some(NodeId(4)),
    });
    let batch = apply_and_take(&mut ui, &ops);
    assert_eq!(widgets_made(&batch), 1, "{batch:?}");
    assert!(!ui.widgets.contains_key(&three));
    assert_eq!((input(&ui, 2), input(&ui, 4)), (two, four));
    assert_eq!(ui.widget(two).text, "typed");
    assert_eq!(ui.focused(), Some(four));
    let after = format!("{:?}", ui.widget(four));
    let without_frame = |s: &str| s.split("frame").next().unwrap().to_owned();
    assert_eq!(without_frame(&after), without_frame(&composing));
    ui.commit_text(four, "日本");
    assert_eq!(ui.widget(four).text, "日本");
    assert_eq!(ui.only(WidgetKind::Scroll), scroll);
    assert_eq!(ui.scroll_offset(scroll), (0.0, 30.0));
}

fn with_margin(id: u64, margin: f32) -> Op {
    let style = crate::style::Style {
        margin: Edges::all(margin),
        ..Default::default()
    };
    let id = NodeId(id);
    Op::SetStyle { id, style }
}

fn style_height(id: u64, height: f32) -> Vec<Op> {
    let mut style = crate::style::Style::default();
    style.height = crate::style::Dim::Px(height);
    style.flex_shrink = 0.0;
    vec![Op::SetStyle {
        id: NodeId(id),
        style,
    }]
}

/// A composite's own elements between the client's nodes keep their
/// widgets when a node comes in before them, and so do the nodes after an
/// element that is new.
#[test]
fn a_slot_change_leaves_the_elements_between_the_nodes_mounted() {
    let mut ui = stack_of(&[100, 2, 101, 3]);
    let widget = |ui: &HeadlessUi, id: u64| {
        let widgets = named_widgets(ui);
        widgets.iter().find(|(name, _)| *name == id).unwrap().1
    };
    let before: Vec<_> = [100, 2, 101, 3].map(|id| widget(&ui, id)).into();
    let mut ops = own_input(4);
    ops.extend(arrange(&[100, 2, 4, 101, 3]));
    let batch = apply_and_take(&mut ui, &ops);
    assert_eq!(widgets_made(&batch), 1, "{batch:?}");
    let after: Vec<_> = [100, 2, 101, 3].map(|id| widget(&ui, id)).into();
    assert_eq!(after, before);

    let mut ops = inline_text(102);
    ops.extend(arrange(&[100, 2, 4, 101, 102, 3]));
    let batch = apply_and_take(&mut ui, &ops);
    assert_eq!(widgets_made(&batch), 1, "{batch:?}");
    let order: Vec<u64> = named_widgets(&ui).into_iter().map(|(id, _)| id).collect();
    assert_eq!(order, [100, 2, 4, 101, 102, 3]);
    assert_eq!(widget(&ui, 3), before[3]);
}

/// Random changes of a slot of the client's nodes and inline composites:
/// the widgets end up in the order of the slot, each child that stays keeps
/// its widget, and one that goes is destroyed once and forgotten.
#[test]
fn random_slot_changes_keep_the_nodes_that_stay() {
    for seed in 1..=150u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let (mut next_own, mut next_text) = (2, 100);
        let mut some = |rng: &mut Rng, up_to: u64| -> Vec<u64> {
            (0..rng.below(up_to))
                .map(|_| {
                    let next = match rng.below(3) {
                        0 => &mut next_text,
                        _ => &mut next_own,
                    };
                    *next += 1;
                    *next - 1
                })
                .collect()
        };
        let mut children = some(&mut rng, 8);
        let mut ui = stack_of(&children);
        for step in 0..6 {
            let at = format!("seed {seed}, step {step}");
            let before = named_widgets(&ui);
            let mut ops = Vec::new();
            let mut gone = Vec::new();
            children.retain(|id| {
                let stays = rng.below(4) != 0;
                if !stays {
                    ops.push(Op::RemoveNode { id: NodeId(*id) });
                    gone.push(*id);
                }
                stays
            });
            for id in some(&mut rng, 4) {
                ops.extend(any_child(id));
                children.insert(rng.below(children.len() as u64 + 1) as usize, id);
            }
            for _ in 0..rng.below(3) {
                if !children.is_empty() {
                    let child = children.remove(rng.below(children.len() as u64) as usize);
                    children.insert(rng.below(children.len() as u64 + 1) as usize, child);
                }
            }
            // One insertion at a time, last first, each before the next: a
            // node that is already in place is told so again.
            for (i, id) in children.iter().enumerate().rev() {
                ops.push(Op::InsertSlotChild {
                    parent: NodeId(1),
                    slot: "children".into(),
                    child: NodeId(*id),
                    before: children.get(i + 1).map(|next| NodeId(*next)),
                });
            }
            let batch = apply_and_take(&mut ui, &ops);
            let after = named_widgets(&ui);
            let order: Vec<u64> = after.iter().map(|(id, _)| *id).collect();
            assert_eq!(order, children, "{at}");
            let destroyed = |widget| {
                let hit = |m: &&Mutation| matches!(m, Mutation::Destroy { id } if *id == widget);
                batch.iter().filter(hit).count()
            };
            for (id, widget) in before {
                if gone.contains(&id) {
                    assert_eq!(destroyed(widget), 1, "{at}: {id} goes");
                } else {
                    assert_eq!(destroyed(widget), 0, "{at}: {id} stays");
                    assert!(after.contains(&(id, widget)), "{at}: {id} stays");
                }
            }
            let inline = children.iter().filter(|id| **id >= 100).count();
            assert_eq!(remembered(&ui), inline, "{at}");
        }
    }
}

/// How many nodes the core remembers as an inlined composite's root.
fn remembered(ui: &HeadlessUi) -> usize {
    ui.core().inner.borrow().composite.inlined.len()
}

/// One child of the synthetic list below.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Listed {
    /// A client's node, adopted.
    Own(u64),
    /// A composite rendered inline.
    Inline(u64),
    /// An element with no identity.
    Plain,
    /// The same, as what a dynamic view builds.
    Dyn,
    /// The same, as the row of a keyed list.
    Keyed,
}

impl Listed {
    fn id(&self) -> Option<u64> {
        match self {
            Listed::Own(id) | Listed::Inline(id) => Some(*id),
            _ => None,
        }
    }
}

/// A window showing `list` in one column, rebuilt when it changes. `view`
/// builds an inline child.
fn listed(list: Signal<Vec<Listed>>, view: fn(u64) -> View) -> HeadlessUi {
    listed_in_scopes(list, view, Default::default())
}

/// [`listed`] with the first children in as many scopes each as `scopes`
/// says at the time.
fn listed_in_scopes(
    list: Signal<Vec<Listed>>,
    view: fn(u64) -> View,
    scopes: Rc<RefCell<Vec<u64>>>,
) -> HeadlessUi {
    use crate::components::layout::ControlSizeScope;
    let app = App::new().window(Window::new("List", move || {
        let scopes = scopes.clone();
        Dyn::new(move || {
            let views = list.get().into_iter().enumerate().map(|(i, child)| {
                let bare: View = match child {
                    Listed::Own(id) => View {
                        place: None,
                        node: crate::view::ViewNode::Adopt(crate::view::AdoptView::new(NodeId(id))),
                    },
                    Listed::Inline(id) => view(id).inlined(NodeId(id)),
                    Listed::Plain => Text::new("plain").into(),
                    Listed::Dyn => Dyn::new(|| Text::new("dyn").into()).into(),
                    Listed::Keyed => crate::view::list_keyed(
                        || vec![0],
                        |k| *k,
                        |_, _| Text::new("keyed").into(),
                    ),
                };
                let around = scopes.borrow().get(i).copied().unwrap_or(0);
                (0..around).fold(bare, |view, i| match i % 2 {
                    0 => ThemeScope::modify(|_| {}, view).into(),
                    _ => ControlSizeScope::new(crate::protocol::ControlSize::Small, view).into(),
                })
            });
            Column::new().children(views.collect::<Vec<View>>()).into()
        })
        .into()
    }));
    HeadlessUi::new(app)
}

fn text_named(id: u64) -> View {
    Text::new(id.to_string()).into()
}

/// A text that is what a composite's root may be: an element, or one that a
/// dynamic view or a scope builds.
fn text_of_any_shape(id: u64) -> View {
    match id % 3 {
        0 => text_named(id),
        1 => Dyn::new(move || text_named(id)).into(),
        _ => ThemeScope::modify(|_| {}, text_named(id)).into(),
    }
}

/// The list's widgets in order; `None` names a plain element.
fn listed_widgets(ui: &HeadlessUi) -> Vec<(Option<u64>, crate::protocol::WidgetId)> {
    let window = *ui.windows.keys().next().unwrap();
    ui.native_children(NativeParent::Window(window))
        .into_iter()
        .map(|w| (ui.widget(w).text.parse().ok(), w))
        .collect()
}

/// What keeping a nameless child is worth: a host, which may have the
/// user's text in it, more than every plain text there can be.
fn worth_of(child: Listed) -> usize {
    match child {
        Listed::Plain => 1,
        _ => 1000,
    }
}

/// The most two lists of nameless children have in common, in order.
fn most_in_common(was: &[Listed], is: &[Listed]) -> usize {
    match (was, is) {
        ([one, was @ ..], [other, is @ ..]) if one == other => {
            let both = worth_of(*one) + most_in_common(was, is);
            let apart = most_in_common(was, &[&[*other], is].concat());
            both.max(apart)
                .max(most_in_common(&[&[*one], was].concat(), is))
        }
        ([_, less @ ..], [_, fewer @ ..]) => {
            most_in_common(less, is).max(most_in_common(was, fewer))
        }
        _ => 0,
    }
}

/// Adopted nodes, inline composites and a composite's own elements (plain,
/// dynamic, keyed) at random in one list, each in scopes that come and go:
/// what has an identity keeps its widget by that, and as many of the others
/// as can keep theirs in order, whatever moves around them. No widget is
/// claimed twice.
#[test]
fn random_lists_match_by_identity_and_the_rest_in_order() {
    for seed in 1..=150u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let list = signal(Vec::new());
        let scopes = Rc::new(RefCell::new(Vec::new()));
        let mut ui = listed_in_scopes(list, text_of_any_shape, scopes.clone());
        // An ops client with composites, as whoever adopts nodes has.
        ui.core().apply_ops(&[create(1, "VStack")]).unwrap();
        let mut next = 2;
        let mut shown: Vec<Listed> = Vec::new();
        for step in 0..8 {
            let at = format!("seed {seed}, step {step}");
            let before = listed_widgets(&ui);
            let mut children = list.get();
            children.retain(|_| step != 7 && rng.below(4) != 0);
            for _ in 0..rng.below(5) * u64::from(step != 7) {
                next += 1;
                let child = match rng.below(6) {
                    0 | 1 => {
                        ui.core()
                            .apply_ops(&label(next, &next.to_string()))
                            .unwrap();
                        Listed::Own(next)
                    }
                    2 | 3 => Listed::Inline(next),
                    _ => match rng.below(4) {
                        0 => Listed::Dyn,
                        1 => Listed::Keyed,
                        _ => Listed::Plain,
                    },
                };
                children.insert(rng.below(children.len() as u64 + 1) as usize, child);
            }
            for _ in 0..rng.below(4) {
                if !children.is_empty() {
                    let child = children.remove(rng.below(children.len() as u64) as usize);
                    children.insert(rng.below(children.len() as u64 + 1) as usize, child);
                }
            }
            *scopes.borrow_mut() = children.iter().map(|_| rng.below(4)).collect();
            list.set(children.clone());
            let batch = ui.core().flush();
            ui.apply_mutations(batch.clone());
            let after = listed_widgets(&ui);
            let expected: Vec<Option<u64>> = children.iter().map(Listed::id).collect();
            let order: Vec<Option<u64>> = after.iter().map(|(name, _)| *name).collect();
            assert_eq!(order, expected, "{at}");
            for (name, widget) in before.iter().filter(|(name, _)| name.is_some()) {
                let stays = after.contains(&(*name, *widget));
                assert_eq!(stays, expected.contains(name), "{at}: {name:?}");
            }
            // The nameless ones: each with its text, which is its shape.
            let nameless = |children: &[Listed]| -> Vec<Listed> {
                children
                    .iter()
                    .filter(|c| c.id().is_none())
                    .copied()
                    .collect()
            };
            let widgets = |of: &[(Option<u64>, crate::protocol::WidgetId)]| -> Vec<_> {
                let of = of.iter().filter(|(name, _)| name.is_none());
                of.map(|(_, w)| *w).collect()
            };
            let (was, is) = (nameless(&shown), nameless(&children));
            let same = was.iter().zip(&is).take_while(|(a, b)| a == b).count();
            let (were, are) = (widgets(&before), widgets(&after));
            assert_eq!(were[..same], are[..same], "{at}: the nameless elements");
            // Past them, each took over one of its shape at most, in order,
            // and as many did as can.
            let kept: Vec<(usize, usize)> = are
                .iter()
                .enumerate()
                .filter_map(|(new, w)| Some((were.iter().position(|old| old == w)?, new)))
                .collect();
            assert!(kept.is_sorted_by(|a, b| a.0 < b.0), "{at}: {kept:?}");
            assert!(
                kept.iter().all(|(o, n)| was[*o] == is[*n]),
                "{at}: {kept:?}"
            );
            let worth = kept.iter().map(|(_, n)| worth_of(is[*n])).sum::<usize>();
            assert_eq!(worth, most_in_common(&was, &is), "{at}: {kept:?}");
            shown = children.clone();
            // Destroyed once each: as many as went.
            let gone = before.iter().filter(|child| !after.contains(child)).count();
            let destroyed = |m: &&Mutation| matches!(m, Mutation::Destroy { .. });
            assert_eq!(batch.iter().filter(destroyed).count(), gone, "{at}");
            let inline = |child: &&Listed| matches!(child, Listed::Inline(_));
            assert_eq!(
                remembered(&ui),
                children.iter().filter(inline).count(),
                "{at}"
            );
        }
        assert_eq!(remembered(&ui), 0);
    }
}

/// Beside a client's nodes too, a scope is built after the views before it
/// are mounted, and what has an identity keeps its widget: here the scope
/// reloads the web view it follows, and stands for a client's node or not.
#[test]
fn a_scope_beside_a_clients_nodes_is_built_in_its_turn() {
    use crate::view::{AdoptView, ViewNode, WebView, WebViewHandle};
    for adopts in [false, true] {
        let shown = signal(false);
        let own = |id| View {
            place: None,
            node: ViewNode::Adopt(AdoptView::new(NodeId(id))),
        };
        let mut ui = HeadlessUi::new(App::new().window(Window::new("Turns", move || {
            Dyn::new(move || {
                if !shown.get() {
                    return Column::new().children(vec![own(2), own(3)]).into();
                }
                let handle = WebViewHandle::new();
                let page = WebView::new("https://example.com/").handle(&handle);
                let follows = ThemeScope::new_with(Theme::system(), move || {
                    handle.reload();
                    match adopts {
                        true => own(2),
                        false => Text::new("built").into(),
                    }
                });
                let mut views = vec![own(3), page.into(), follows.into()];
                views.extend((!adopts).then(|| own(2)));
                Column::new().children(views).into()
            })
            .into()
        })));
        for id in [2, 3] {
            let node = label(id, &id.to_string());
            ui.core().apply_ops(&node).unwrap();
        }
        shown.set(true);
        shown.set(false);
        let batch = ui.core().flush();
        ui.apply_mutations(batch);
        let before = listed_widgets(&ui);
        assert_eq!(before.len(), 2);
        shown.set(true);
        let batch = ui.core().flush();
        ui.apply_mutations(batch.clone());
        let after = listed_widgets(&ui);
        let reload = |m: &&Mutation| matches!(m, Mutation::ReloadWebView { .. });
        assert_eq!(batch.iter().filter(reload).count(), 1, "adopts: {adopts}");
        for child in before {
            assert!(after.contains(&child), "adopts: {adopts}, {child:?}");
        }
    }
}

/// An identity never forces a reuse: a child that comes back as something
/// else is mounted again, by itself.
#[test]
fn a_child_of_another_kind_is_mounted_again_alone() {
    thread_local! {
        static AS_INPUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    let list = signal(vec![
        Listed::Inline(2),
        Listed::Inline(3),
        Listed::Inline(4),
    ]);
    let mut ui = listed(list, |id| match id == 3 && AS_INPUT.get() {
        true => TextInput::new().placeholder("3").into(),
        false => text_named(id),
    });
    let before = listed_widgets(&ui);
    AS_INPUT.set(true);
    list.update(|_| {});
    let batch = ui.core().flush();
    ui.apply_mutations(batch.clone());
    let after = listed_widgets(&ui);
    assert_eq!((after[0], after[2]), (before[0], before[2]));
    assert_ne!(after[1].1, before[1].1);
    assert_eq!(ui.widget(after[1].1).kind, WidgetKind::TextInput);
    assert_eq!(widgets_made(&batch), 1);
    assert_eq!(remembered(&ui), 3);
}

/// A child shown twice in one list matches each of its widgets once.
#[test]
fn a_child_shown_twice_keeps_both_widgets() {
    let list = signal(vec![Listed::Inline(2), Listed::Plain, Listed::Inline(2)]);
    let mut ui = listed(list, text_named);
    let before = listed_widgets(&ui);
    list.set(vec![
        Listed::Inline(3),
        Listed::Inline(2),
        Listed::Plain,
        Listed::Inline(2),
    ]);
    ui.flush();
    assert_eq!(listed_widgets(&ui)[1..], before[..]);
    list.set(vec![Listed::Inline(2)]);
    ui.flush();
    assert_eq!(listed_widgets(&ui), before[..1]);
    assert_eq!(remembered(&ui), 1);
}

/// A composite rendered in another container than last time (rows built
/// again, another tab) matches nothing there, and its old widget goes.
#[test]
fn a_composite_shown_in_another_container_is_mounted_there() {
    let inner_has = signal(false);
    let app = App::new().window(Window::new("Two", move || {
        Dyn::new(move || {
            let child = || text_named(2).inlined(NodeId(2));
            let column = |shown: bool, last: u64| {
                let views = shown.then(child).into_iter();
                let last = text_named(last).inlined(NodeId(last));
                Column::new().children(views.chain([last]).collect::<Vec<View>>())
            };
            let moved = inner_has.get();
            Column::new()
                .child(column(!moved, 3))
                .child(column(moved, 4))
                .into()
        })
        .into()
    }));
    let mut ui = HeadlessUi::new(app);
    let before = named_widgets(&ui);
    inner_has.set(true);
    let batch = ui.core().flush();
    ui.apply_mutations(batch.clone());
    let after = named_widgets(&ui);
    let order: Vec<u64> = after.iter().map(|(id, _)| *id).collect();
    assert_eq!(order, [3, 2, 4]);
    assert_eq!((after[0], after[2]), (before[1], before[2]));
    assert!(before.iter().all(|(_, widget)| *widget != after[1].1));
    assert_eq!(widgets_made(&batch), 1);
    assert_eq!(remembered(&ui), 3);
}

/// A node that joins a slot gets what the components around it give their
/// controls, like those that were there.
#[test]
fn a_node_that_joins_a_slot_inherits_like_the_others() {
    use crate::protocol::ControlSize;
    let button = |id: u64| {
        vec![
            Op::CreateNode {
                id: NodeId(id),
                kind: NodeKind::Button,
            },
            Op::SetProp {
                id: NodeId(id),
                prop: crate::Prop::Text(id.to_string()),
            },
        ]
    };
    let mut ops = vec![create(1, "VStack"), prop(1, "controlSize", text("Small"))];
    ops.extend(button(2));
    ops.extend([slot(1, "children", 2), open(1)]);
    let mut ui = client(&ops);
    let mut ops = button(3);
    ops.extend(arrange(&[3, 2]));
    apply_and_take(&mut ui, &ops);
    for (id, widget) in named_widgets(&ui) {
        assert_eq!(
            ui.widget(widget).control_size,
            ControlSize::Small,
            "button {id}"
        );
    }
}

/// The panes of a split view are fixed for its widget: another number of
/// panes makes a new split view, the same number keeps it.
#[test]
fn a_split_view_keeps_its_panes_as_before() {
    let mut ops = vec![create(1, "SplitView")];
    ops.extend([2, 3, 4].into_iter().flat_map(own_input));
    ops.extend([slot(1, "panes", 2), slot(1, "panes", 3), open(1)]);
    let mut ui = client(&ops);
    let split = ui.only(WidgetKind::SplitView);
    let batch = apply_and_take(&mut ui, &[slot(1, "panes", 2)]);
    assert_eq!(ui.only(WidgetKind::SplitView), split, "{batch:?}");
    apply_and_take(&mut ui, &[slot(1, "panes", 4)]);
    assert_ne!(ui.only(WidgetKind::SplitView), split);
    assert_eq!(
        ui.widgets
            .values()
            .filter(|w| w.kind == WidgetKind::TextInput)
            .count(),
        3
    );
}

/// Adding one node to a slot of a thousand makes one widget, moves none,
/// and does not take quadratic time.
#[test]
fn one_node_joins_a_long_slot() {
    joins_a_long_slot("own nodes", own_input);
    joins_a_long_slot("composites", composite_input);
}

fn joins_a_long_slot(kind: &str, node: fn(u64) -> Vec<Op>) {
    let ids: Vec<u64> = (200..1200).collect();
    let mut ops = vec![create(1, "VStack")];
    ops.extend(ids.iter().flat_map(|id| node(*id)));
    ops.extend(arrange(&ids));
    ops.push(open(1));
    let mut ui = client(&ops);
    for (what, id, before) in [("append", 2, None), ("insert at the front", 3, Some(200))] {
        let mut ops = node(id);
        ops.push(Op::InsertSlotChild {
            parent: NodeId(1),
            slot: "children".into(),
            child: NodeId(id),
            before: before.map(NodeId),
        });
        let start = std::time::Instant::now();
        ui.core().apply_ops(&ops).unwrap();
        let applied = start.elapsed();
        let batch = ui.core().flush();
        let all = start.elapsed();
        let count = |f: fn(&Mutation) -> bool| batch.iter().filter(|m| f(m)).count();
        println!(
            "{kind}, {what}: apply {applied:?}, with layout {all:?}, {} mutations ({} Create, {} Destroy, {} Reorder, {} SetFrame)",
            batch.len(),
            count(|m| matches!(m, Mutation::Create { .. })),
            count(|m| matches!(m, Mutation::Destroy { .. })),
            count(|m| matches!(m, Mutation::Reorder { .. })),
            count(|m| matches!(m, Mutation::SetFrame { .. })),
        );
        assert_eq!(widgets_made(&batch), 1, "{kind}, {what}");
        assert_eq!(
            count(|m| matches!(m, Mutation::Destroy { .. } | Mutation::Reorder { .. })),
            0
        );
        ui.apply_mutations(batch);
    }
}

/// The text inputs on screen, by widget.
fn inputs(ui: &HeadlessUi) -> Vec<crate::protocol::WidgetId> {
    let mut ids: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::TextInput)
        .map(|(id, _)| *id)
        .collect();
    ids.sort_unstable();
    ids
}

/// `filled(spec)` with a text input in each slot, the client's own or a
/// composite's.
fn filled_with_inputs(spec: &CompositeSpec, node: fn(u64) -> Vec<Op>) -> Vec<Op> {
    let labels: Vec<NodeId> = (0..spec.slots.len() as u64)
        .map(|i| NodeId(10 + i))
        .collect();
    let is_label = |id: &NodeId| labels.contains(id);
    let mut ops: Vec<Op> = filled(spec)
        .into_iter()
        .filter(|op| match op {
            Op::CreateNode { id, .. } | Op::SetProp { id, .. } => !is_label(id),
            Op::InsertSlotChild { child, .. } => !is_label(child),
            _ => true,
        })
        .collect();
    for (i, s) in spec.slots.iter().enumerate() {
        let id = 10 + i as u64;
        ops.extend(node(id));
        ops.push(slot(1, s.name, id));
    }
    ops
}

/// What comes and goes on a composite does not change the shape of what it
/// builds: a theme in the same tier, a style, a widget prop, `Hidden`. The
/// inputs in its slots and its own keep their widgets, and the focus.
#[test]
fn what_comes_and_goes_keeps_every_input_and_the_focus() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    let themed = |theme: ThemeSpec| Op::SetTheme {
        target: ThemeTarget::Node(NodeId(1)),
        theme,
    };
    for spec in registry() {
        for (theme, other) in [
            (ThemeSpec::System, ThemeSpec::System),
            (
                kit_spec(),
                ThemeSpec::Kit(Box::new(kit().control_height(44.0).name("Tall"))),
            ),
        ] {
            let mut toggles = vec![
                (
                    "the theme it has",
                    themed(theme.clone()),
                    themed(ThemeSpec::Inherit),
                ),
                ("another theme", themed(other), themed(ThemeSpec::Inherit)),
            ];
            // The others refuse one.
            if spec.outer_layout {
                toggles.push(("a style", with_margin(1, 3.0), with_margin(1, 0.0)));
            }
            for &name in spec.client_props {
                let value = client_value(name);
                let off = match &value {
                    Prop::Hidden(_) => Prop::Hidden(false),
                    value => prop_default(value).expect("a default"),
                };
                toggles.push((name, set(1, value), set(1, off)));
            }
            for node in [own_input as fn(u64) -> Vec<Op>, composite_input] {
                let mut ops = vec![app_theme(theme.clone())];
                ops.extend(between_labels(filled_with_inputs(spec, node)));
                let mut ui = client(&ops);
                for (what, on, off) in &toggles {
                    let before = inputs(&ui);
                    for input in &before {
                        ui.focus(*input);
                        let focused = ui.focused();
                        for (op, when) in [(on, "set"), (off, "unset")] {
                            apply_and_take(&mut ui, std::slice::from_ref(op));
                            let at = format!("{} under {}: {what} {when}", spec.name, tier(&theme));
                            if inputs(&ui) != before {
                                wrong.push(format!("{at}: another widget"));
                            } else if ui.focused() != focused && *what != "Hidden" {
                                wrong.push(format!("{at}: the focus went"));
                            }
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    wrong.dedup();
    assert!(wrong.is_empty(), "{} of {checked}: {wrong:#?}", wrong.len());
    assert!(checked > 800, "{checked}");
}

/// The kinds' own props whose change ends an input's focus or gives it a new
/// widget, and why. Everything else a client sets and unsets on a composite
/// leaves the inputs in it alone.
const PROPS_THAT_REACH_AN_INPUT: &[(&str, &str)] = &[
    (
        "Grid.controlSize",
        "in a grid: a scope gets a cell of its own, a stack is one",
    ),
    ("HStack.controlSize", "as for Grid"),
    ("List.buildRows", "other rows"),
    ("List.items", "the focused row leaves"),
    (
        "NavigationSplit.autosave",
        "a split's native state is its widget's",
    ),
    (
        "NavigationSplit.detailShown",
        "a hidden pane cannot have focus",
    ),
    ("Page.controlSize", "as for Grid"),
    (
        "Page.scroll",
        "a scroll view around the page: no op gives a widget another parent",
    ),
    ("Pane.collapsed", "a hidden pane cannot have focus"),
    (
        "SearchField.cursor",
        "no value of it is the platform's own, so without it the widget is another",
    ),
    ("SearchField.enabled", "a disabled input cannot have focus"),
    ("Section.enabled", "a disabled input cannot have focus"),
    (
        "SplitView.autosave",
        "a split's native state is its widget's",
    ),
    (
        "Surface.role",
        "`None` is another widget than a native surface",
    ),
    ("Table.columns", "other cells"),
    (
        "TextInput.borderless",
        "a frame is decided when the widget is made",
    ),
    ("TextInput.controlStyle", "another tier"),
    ("TextInput.cursor", "as for SearchField"),
    ("TextInput.enabled", "a disabled input cannot have focus"),
    ("TextInput.figures", "as for `cursor`"),
    ("TextInput.fontFamily", "as for `cursor`"),
    ("TextInput.fontSize", "as for `cursor`"),
    ("VStack.controlSize", "as for Grid"),
];

/// Every value of each kind's own flags and names, and some of its other
/// props, set and unset, in every place: the same, but for the listed props.
fn props_leave_inputs_alone(theme: ThemeSpec) {
    let mut reach = std::collections::BTreeMap::<String, String>::new();
    let mut checked = 0;
    let mut rng = Rng(7);
    for place in places() {
        for spec in registry() {
            // A client's own inputs too, where the place reads the kind.
            let own = place.len() != 1;
            let nodes = [
                (composite_input as fn(u64) -> Vec<Op>, true),
                (own_input, own),
            ];
            for (node, _) in nodes.into_iter().filter(|(_, run)| *run) {
                let mut ops = vec![app_theme(theme.clone())];
                ops.extend(placed_in(&place, spec, node));
                let mut ui = client(&ops);
                for p in spec.props {
                    let values = match p.ty {
                        PropType::Bool => vec![Value::Bool(true), Value::Bool(false)],
                        PropType::Enum(names) => names.iter().map(|n| text(n)).collect(),
                        ty => (0..3).map(|_| random_value(&mut rng, ty)).collect(),
                    };
                    let inputs_at_first = inputs(&ui).len();
                    for (value, i) in values
                        .iter()
                        .flat_map(|v| (0..inputs_at_first).map(move |i| (v, i)))
                    {
                        let before = inputs(&ui);
                        let Some(input) = before.get(i) else { continue };
                        ui.focus(*input);
                        let focused = ui.focused();
                        for value in [value.clone(), Value::Null] {
                            // Not every value of the type is one of the prop's.
                            if ui.core().apply_ops(&[prop(1, p.name, value)]).is_err() {
                                continue;
                            }
                            ui.flush();
                            checked += 1;
                            if inputs(&ui) != before || ui.focused() != focused {
                                let name = format!("{}.{}", spec.name, p.name);
                                reach.entry(name).or_insert(format!("in {place:?}"));
                            }
                        }
                    }
                    // The next one with what `filled` gave this one.
                    let filled = |op: &Op| matches!(op, Op::SetCompositeProp { id, name, .. } if *id == NodeId(1) && name == p.name);
                    if ops.iter().any(filled) {
                        ui = client(&ops);
                    }
                }
            }
        }
    }
    println!("{checked} steps");
    let known: Vec<&str> = PROPS_THAT_REACH_AN_INPUT.iter().map(|(p, _)| *p).collect();
    let found: Vec<&String> = reach.keys().collect();
    assert_eq!(found, known, "of {checked}: {reach:#?}");
    assert!(checked > 20_000, "{checked}");
}

#[test]
fn a_prop_that_comes_and_goes_keeps_every_input_and_the_focus() {
    props_leave_inputs_alone(ThemeSpec::System);
}

#[test]
fn a_prop_that_comes_and_goes_keeps_every_input_and_the_focus_in_a_kit() {
    props_leave_inputs_alone(kit_spec());
}

// ---------------------------------------------------------------------------
// Props that come and go, wherever the composite is

/// `ops` with every node id moved up by `by`.
fn moved(ops: Vec<Op>, by: u64) -> Vec<Op> {
    let up = |id: NodeId| NodeId(id.0 + by);
    ops.into_iter()
        .map(|op| match op {
            Op::CreateNode { id, kind } => Op::CreateNode { id: up(id), kind },
            Op::SetProp { id, prop } => Op::SetProp { id: up(id), prop },
            Op::SetCompositeProp { id, name, value } => Op::SetCompositeProp {
                id: up(id),
                name,
                value,
            },
            Op::InsertSlotChild {
                parent,
                slot,
                child,
                before,
            } => Op::InsertSlotChild {
                parent: up(parent),
                slot,
                child: up(child),
                before: before.map(up),
            },
            other => panic!("not moved: {other:?}"),
        })
        .collect()
}

/// Every place a composite can be in: a stack, each slot of each kind, and
/// the rows of a form as its sections and fields read them.
fn places() -> Vec<Vec<(&'static str, &'static str)>> {
    let slots = registry()
        .iter()
        .flat_map(|spec| spec.slots.iter().map(|s| vec![(spec.name, s.name)]));
    let form = [("Form", "sections"), ("Section", "rows")];
    let mut places = vec![vec![]];
    places.extend(slots);
    places.push(form.to_vec());
    for row in [("Field", "control"), ("LabeledContent", "content")] {
        places.push([&form[..], &[row]].concat());
        places.push(vec![form[0], row]);
    }
    places.push(vec![("SplitView", "panes"), ("Pane", "content")]);
    places
}

/// The composite `spec` as node 1, with inputs in its slots, in `place`.
fn placed_in(
    place: &[(&'static str, &'static str)],
    spec: &CompositeSpec,
    input: fn(u64) -> Vec<Op>,
) -> Vec<Op> {
    let mut ops = vec![create(100, "VStack")];
    ops.extend(filled_with_inputs(spec, input));
    let mut inner = 1;
    for (i, (kind, name)) in place.iter().enumerate().rev() {
        let by = 1000 * (i as u64 + 1);
        let around = lookup(kind).unwrap();
        ops.extend(moved(filled(around), by).into_iter().filter(|op| {
            // Not the label this node replaces.
            !matches!(op, Op::InsertSlotChild { slot, .. } if slot == name)
        }));
        ops.push(slot(by + 1, name, inner));
        inner = by + 1;
    }
    ops.extend([slot(100, "children", inner), open(100)]);
    ops
}

/// The widget props of `spec` that come and go, each with two values and
/// unset: what the client lays over it, and what its kind declares.
fn coming_and_going(spec: &CompositeSpec) -> Vec<(String, Op, Op, Op)> {
    let mut all = Vec::new();
    for &name in spec.client_props {
        let value = client_value(name);
        let other = match &value {
            Prop::Tooltip(_) => Prop::Tooltip("other".into()),
            Prop::AccessibilityLabel(_) => Prop::AccessibilityLabel("other".into()),
            Prop::AccessibilityHelp(_) => Prop::AccessibilityHelp("other".into()),
            Prop::AccessibilityIdentifier(_) => Prop::AccessibilityIdentifier("other".into()),
            value => value.clone(),
        };
        let off = prop_default(&value).unwrap_or(Prop::Hidden(false));
        all.push((name.into(), set(1, value), set(1, other), set(1, off)));
    }
    for p in spec.props {
        let named = p.name == "label" && p.ty == PropType::OptText;
        let handed_down = spec.name == "Field" && ["help", "required"].contains(&p.name);
        // A bar's label is a text above it: another shape.
        let shape = spec.name == "ProgressView";
        if shape || !named && !handed_down && super::build::widget_prop(p.name).is_none() {
            continue;
        }
        let values = match p.ty {
            PropType::Bool => [Value::Bool(true), Value::Bool(true)],
            PropType::Enum(_) => [text("Small"), text("Large")],
            _ => [text("own"), text("another")],
        };
        let [on, other] = values.map(|v| prop(1, p.name, v));
        all.push((p.name.into(), on, other, prop(1, p.name, Value::Null)));
    }
    all
}

/// [`dump`], and what it leaves out that a client can set.
fn dump_a11y(ui: &HeadlessUi) -> String {
    let mut out = dump(ui);
    let mut ids: Vec<_> = ui.widgets.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        let w = ui.widget(id);
        let text = |t: &Option<String>| t.clone().unwrap_or_default();
        out.push_str(&format!(
            "{id:?} {:?} {:?} {} {} {} {:?}\n",
            text(&w.tooltip),
            text(&w.a11y_identifier),
            w.a11y_hidden,
            w.chrome.a11y_selected,
            w.chrome.a11y_required,
            w.control_size,
        ));
    }
    out
}

/// Focus a text input, else a control the kind draws or has.
fn focus_something(ui: &mut HeadlessUi) {
    ui.blur();
    let mut ids: Vec<_> = ui.widgets.keys().copied().collect();
    ids.sort_unstable();
    for id in inputs(ui).into_iter().chain(ids) {
        ui.focus(id);
        if ui.focused().is_some() {
            break;
        }
    }
    ui.flush();
}

/// What still mounts something again, and why.
const KNOWN_TO_REMOUNT: &[(&str, &str)] = &[
    (
        "Grid.controlSize in [(\"Grid\", ",
        "a size makes a scope of it, and a grid gives a scope a cell of its own where a stack is one",
    ),
    ("HStack.controlSize in [(\"Grid\", ", "as for Grid"),
    ("Page.controlSize in [(\"Grid\", ", "as for Grid"),
    ("VStack.controlSize in [(\"Grid\", ", "as for Grid"),
];

/// Sets, changes and clears each of [`coming_and_going`] on every kind in
/// every place, without a value of the kind's own under it and with one:
/// no widget goes, the focus stays, and cleared, all is as it was.
fn props_come_and_go_everywhere(theme: ThemeSpec) {
    let mut wrong = std::collections::BTreeSet::new();
    let (mut checked, mut focused) = (0, 0);
    for place in places() {
        for spec in registry() {
            let mut ops = vec![app_theme(theme.clone())];
            ops.extend(placed_in(&place, spec, composite_input));
            let mut ui = client(&ops);
            let steps = coming_and_going(spec);
            let own_name = spec.prop("a11yLabel").is_some();
            for own in [false, true] {
                if own && !own_name {
                    continue;
                }
                if own {
                    apply_and_take(&mut ui, &[prop(1, "a11yLabel", text("the kind's"))]);
                }
                for (name, on, other, off) in &steps {
                    if own && name == "a11yLabel" {
                        continue;
                    }
                    // From unset, whatever `filled` gave it.
                    apply_and_take(&mut ui, std::slice::from_ref(off));
                    focus_something(&mut ui);
                    let before = dump_a11y(&ui);
                    let widgets: Vec<_> = ui.widgets.keys().copied().collect();
                    let focus = ui.focused();
                    focused += usize::from(focus.is_some());
                    for (op, when) in [(on, "set"), (other, "changed"), (off, "cleared")] {
                        apply_and_take(&mut ui, std::slice::from_ref(op));
                        checked += 1;
                        let mut fail = |what: &str| {
                            wrong.insert(format!(
                                "{}.{name} in {place:?}, own {own}, {when}: {what}",
                                spec.name
                            ));
                        };
                        if widgets.iter().any(|w| !ui.widgets.contains_key(w)) {
                            fail("a widget went");
                        } else if name != "Hidden" && ui.focused() != focus {
                            fail("the focus went");
                        }
                    }
                    // Focused again: hiding takes the focus, and a date
                    // picker built again does not draw it until then (as in
                    // an app's own `Dyn`).
                    focus_something(&mut ui);
                    if dump_a11y(&ui) != before {
                        wrong.insert(format!(
                            "{}.{name} in {place:?}, own {own}: not as before",
                            spec.name
                        ));
                    }
                }
            }
        }
    }
    println!("{checked} steps, {focused} with a focused control");
    for (known, why) in KNOWN_TO_REMOUNT {
        let all = wrong.len();
        wrong.retain(|at: &String| !at.starts_with(known));
        assert!(wrong.len() < all, "no longer: {known} ({why})");
    }
    let shown: Vec<_> = wrong.iter().take(60).collect();
    assert!(wrong.is_empty(), "{} of {checked}: {shown:#?}", wrong.len());
    assert!(checked > 10_000 && focused > 3_000, "{checked}, {focused}");
}

#[test]
fn props_come_and_go_in_every_place_in_the_platforms_tier() {
    props_come_and_go_everywhere(ThemeSpec::System);
}

#[test]
fn props_come_and_go_in_every_place_in_a_kits_tier() {
    props_come_and_go_everywhere(kit_spec());
}

/// A `Form` builds its fields itself: marking one required, or describing
/// it, and stopping, leaves the control and what is typed in it alone, as in
/// a field on its own.
#[test]
fn a_field_in_a_form_keeps_its_control_when_it_is_no_longer_required() {
    for theme in [ThemeSpec::System, kit_spec()] {
        for input in [own_input as fn(u64) -> Vec<Op>, composite_input] {
            for in_form in [false, true] {
                let mut ops = vec![
                    app_theme(theme.clone()),
                    create(1, "Field"),
                    prop(1, "label", text("Code")),
                ];
                ops.extend(input(2));
                ops.push(slot(1, "control", 2));
                ops.extend(match in_form {
                    false => vec![open(1)],
                    true => vec![create(3, "Form"), slot(3, "sections", 1), open(3)],
                });
                let mut ui = client(&ops);
                let input = ui.only(WidgetKind::TextInput);
                ui.type_text(input, "456");
                ui.focus(input);
                for (name, on) in [
                    ("required", Value::Bool(true)),
                    ("help", text("Six digits")),
                ] {
                    for value in [on, Value::Null] {
                        apply_and_take(&mut ui, &[prop(1, name, value)]);
                        assert_eq!(ui.only(WidgetKind::TextInput), input, "{name} {in_form}");
                        assert_eq!(ui.focused(), Some(input), "{name} {in_form}");
                        assert_eq!(ui.widget(input).text, "456");
                    }
                }
                let w = ui.widget(input);
                assert!(!w.chrome.a11y_required);
                assert_eq!(w.a11y_help.as_deref().unwrap_or_default(), "");
            }
        }
    }
}

/// The accessible name of the control the composite 1 draws or is.
fn control_name(ui: &HeadlessUi) -> String {
    let inner = ui.core().inner.borrow();
    let node = inner.composite.controls_of(NodeId(1));
    let widget = inner.tree.widget(node[0]).expect("a widget");
    drop(inner);
    let w = ui.widget(widget);
    let label = w.a11y_label.clone().filter(|l| !l.is_empty());
    label.unwrap_or_else(|| w.text.clone())
}

/// "Not set" stays visible to who may fill it in: a client's name set and
/// cleared leaves a button its title, on the widget it had.
#[test]
fn a_cleared_name_gives_a_button_its_title_back() {
    let name = |t: &str| set(1, Prop::AccessibilityLabel(t.into()));
    let own = |value| prop(1, "a11yLabel", value);
    for theme in [ThemeSpec::System, kit_spec()] {
        for (on, off) in [
            (name("Custom"), name("")),
            (own(text("Custom")), own(Value::Null)),
        ] {
            let mut ui = client(&[
                app_theme(theme.clone()),
                create(1, "Button"),
                prop(1, "label", text("Save")),
                open(1),
            ]);
            focus_something(&mut ui);
            let (focused, before) = (ui.focused(), dump_a11y(&ui));
            assert!(focused.is_some());
            assert_eq!(control_name(&ui), "Save");
            apply_and_take(&mut ui, &[on]);
            assert_eq!(control_name(&ui), "Custom");
            let batch = apply_and_take(&mut ui, &[off]);
            assert_eq!(widgets_made(&batch), 0, "{batch:?}");
            assert_eq!(control_name(&ui), "Save");
            assert_eq!(ui.focused(), focused);
            assert_eq!(dump_a11y(&ui), before);
            // The title is still what names it.
            apply_and_take(&mut ui, &[prop(1, "label", text("Send"))]);
            assert_eq!(control_name(&ui), "Send");
        }
    }
}

/// The same for the name a field gives its control.
#[test]
fn a_cleared_name_lets_the_field_name_its_control_again() {
    let name = |t: &str| set(1, Prop::AccessibilityLabel(t.into()));
    let own = |value| prop(1, "a11yLabel", value);
    for theme in [ThemeSpec::System, kit_spec()] {
        for kind in ["TextInput", "Switch", "Slider", "Segmented", "DatePicker"] {
            for (on, off) in [
                (name("Custom"), name("")),
                (own(text("Custom")), own(Value::Null)),
            ] {
                let mut ui = client(&[
                    app_theme(theme.clone()),
                    create(3, "Form"),
                    create(2, "Field"),
                    prop(2, "label", text("From the field")),
                    create(1, kind),
                    slot(2, "control", 1),
                    slot(3, "sections", 2),
                    open(3),
                ]);
                assert_eq!(control_name(&ui), "From the field", "{kind}");
                apply_and_take(&mut ui, &[on]);
                assert_eq!(control_name(&ui), "Custom", "{kind}");
                // The field's own changes wait under the client's.
                let renamed = prop(2, "label", text("Renamed"));
                apply_and_take(&mut ui, &[renamed]);
                assert_eq!(control_name(&ui), "Custom", "{kind}");
                let batch = apply_and_take(&mut ui, &[off]);
                assert_eq!(control_name(&ui), "Renamed", "{kind}");
                assert_eq!(widgets_made(&batch), 0, "{kind}: {batch:?}");
            }
        }
    }
}

/// And for the size a scope or a stack gives the controls in it.
#[test]
fn a_cleared_size_lets_the_scope_size_the_control_again() {
    use crate::protocol::ControlSize;
    for (around, slot_name) in [("ControlSizeScope", "content"), ("VStack", "children")] {
        let mut ui = client(&[
            create(2, around),
            prop(2, "controlSize", text("Small")),
            create(1, "Button"),
            prop(1, "label", text("Save")),
            slot(2, slot_name, 1),
            open(2),
        ]);
        let button = ui.only(WidgetKind::Button);
        for (id, value, wanted) in [
            (1, text("Large"), ControlSize::Large),
            (1, Value::Null, ControlSize::Small),
            (2, text("Large"), ControlSize::Large),
            (2, Value::Null, ControlSize::Regular),
        ] {
            assert_eq!(ui.only(WidgetKind::Button), button);
            apply_and_take(&mut ui, &[prop(id, "controlSize", value)]);
            assert_eq!(ui.widget(button).control_size, wanted, "{around}");
        }
        assert_eq!(ui.only(WidgetKind::Button), button);
    }
}

/// What a client sets on a composite goes to its widget without building
/// anything, and waits for the widget while there is none.
#[test]
fn a_clients_widget_props_need_no_build_and_wait_for_the_widget() {
    let mut ops = vec![create(1, "Button"), prop(1, "label", text("Save"))];
    ops.push(set(1, Prop::Tooltip("early".into())));
    let mut ui = client(&ops);
    apply_and_take(&mut ui, &[set(1, Prop::AccessibilityHelp("early".into()))]);
    apply_and_take(
        &mut ui,
        &[create(2, "VStack"), slot(2, "children", 1), open(2)],
    );
    let button = ui.only(WidgetKind::Button);
    assert_eq!(ui.widget(button).tooltip.as_deref(), Some("early"));
    assert_eq!(ui.widget(button).a11y_help.as_deref(), Some("early"));

    // Its version is what a render follows.
    let version = |ui: &HeadlessUi| {
        let inner = ui.core().inner.borrow();
        let version = inner.composite.composites[&NodeId(1)].version;
        drop(inner);
        untrack(|| version.get())
    };
    let before = version(&ui);
    for value in [
        Prop::Tooltip("late".into()),
        Prop::Tooltip(String::new()),
        Prop::Hidden(true),
        Prop::Hidden(false),
    ] {
        let batch = apply_and_take(&mut ui, &[set(1, value)]);
        assert!(!batch.is_empty());
    }
    assert_eq!(version(&ui), before);
    assert_eq!(ui.only(WidgetKind::Button), button);
}

/// An input that is the client's, behind a scope that tells only when it
/// builds, takes nothing over from an app's own input in its place.
#[test]
fn a_scope_that_reveals_a_clients_node_mounts_it_fresh() {
    let clients = signal(false);
    let core = Rc::new(RefCell::new(None::<std::rc::Weak<_>>));
    let app = {
        let core = core.clone();
        App::new().window(Window::new("One", move || {
            let core = core.clone();
            Dyn::new(move || {
                if !clients.get() {
                    return TextInput::new().into();
                }
                let core = core.borrow().clone().expect("the core");
                ThemeScope::new_with(ThemeSource::from(signal(Theme::default())), move || {
                    super::build::SlotChild::new(NodeId(2), &core).view()
                })
                .into()
            })
            .into()
        }))
    };
    let mut ui = HeadlessUi::new(app);
    *core.borrow_mut() = Some(Rc::downgrade(&ui.core().inner));
    ui.core().apply_ops(&composite_input(2)).unwrap();
    let old = ui.only(WidgetKind::TextInput);
    ui.type_text(old, "the app's");
    ui.focus(old);
    clients.set(true);
    ui.flush();
    let new = ui.only(WidgetKind::TextInput);
    assert_ne!(new, old);
    assert_eq!(ui.focused(), None);
    assert_eq!(ui.widget(new).text, "");
    // Its own, it keeps.
    ui.focus(new);
    clients.update(|_| {});
    ui.flush();
    assert_eq!(ui.only(WidgetKind::TextInput), new);
    assert_eq!(ui.focused(), Some(new));
}

/// The same in a list: the app's inputs around such a scope keep their
/// widget, text and focus wherever it comes, as around one that tells at
/// once (`ThemeScope::new`).
#[test]
fn a_scope_that_reveals_a_clients_node_leaves_its_neighbours() {
    use crate::runtime::CoreInner;
    type Core = Rc<RefCell<Option<std::rc::Weak<RefCell<CoreInner>>>>>;
    /// The app's inputs "a", "b" and "c", and the client's nodes 2 and 3.
    fn item(of: char, late: bool, deep: bool, core: &Core) -> View {
        let Some(id) = of.to_digit(10) else {
            return TextInput::new().placeholder(of.to_string()).into();
        };
        let core = core.borrow().clone().expect("the core");
        let node = move || super::build::SlotChild::new(NodeId(id.into()), &core).view();
        let theme = || ThemeSource::from(signal(Theme::default()));
        match (late, deep) {
            (false, _) => ThemeScope::new(Theme::default(), node()).into(),
            (true, false) => ThemeScope::new_with(theme(), node).into(),
            (true, true) => {
                ThemeScope::new_with(theme(), move || ThemeScope::new_with(theme(), node)).into()
            }
        }
    }
    let lists = [
        "2abc", "abc", "a2bc", "abc", "ab2c", "abc", "abc2", "abc", // one
        "23abc", "abc", "a23bc", "abc", "abc23", "abc", // two in a row
        "2a3bc", "a3bc", "a32bc", "2abc3", "3abc2", "abc",
    ];
    for (late, deep, inside) in [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (true, false, true),
        (true, true, true),
    ] {
        for focused in ["a", "b", "c"] {
            let shown = signal("abc");
            let core = Core::default();
            let app = {
                let core = core.clone();
                App::new().window(Window::new("One", move || {
                    let core = core.clone();
                    Dyn::new(move || {
                        let core = core.clone();
                        let column = move || {
                            let items = shown.get().chars();
                            let items = items.map(|of| item(of, late, deep, &core));
                            Column::new().children(items.collect::<Vec<_>>())
                        };
                        match inside {
                            true => ThemeScope::new_with(Theme::system(), column).into(),
                            false => column().into(),
                        }
                    })
                    .into()
                }))
            };
            let mut ui = HeadlessUi::new(app);
            *core.borrow_mut() = Some(Rc::downgrade(&ui.core().inner));
            for id in [2, 3] {
                let mut ops = composite_input(id);
                ops.push(prop(id, "placeholder", text(&id.to_string())));
                ui.core().apply_ops(&ops).unwrap();
            }
            let inputs = |ui: &HeadlessUi| -> Vec<(String, _, String)> {
                let ids = ui.native_children(NativeParent::Window(WindowId(1)));
                let input = |id| {
                    let w = ui.widget(id);
                    (w.placeholder.clone(), id, w.text.clone())
                };
                ids.into_iter().map(input).collect()
            };
            for (name, id, _) in inputs(&ui) {
                ui.type_text(id, &format!("unsaved {name}"));
            }
            let before = inputs(&ui);
            assert_eq!(before.len(), 3);
            let editor = before.iter().find(|(name, ..)| name == focused).unwrap().1;
            ui.focus(editor);
            for list in lists {
                let at = format!("late {late}, deep {deep}, inside {inside}: {list}, {focused}");
                shown.set(list);
                ui.flush();
                let after = inputs(&ui);
                let names: String = after.iter().map(|(name, ..)| name.as_str()).collect();
                assert_eq!(names, list, "{at}");
                let own = |(name, ..): &&(String, _, String)| name.parse::<u32>().is_err();
                let after: Vec<_> = after.iter().filter(own).cloned().collect();
                assert_eq!(after, before, "{at}");
                assert_eq!(ui.focused(), Some(editor), "{at}");
            }
        }
    }
}

/// A native table's and a list's name comes and goes on the same widget.
#[test]
fn a_cleared_name_leaves_a_native_table_and_a_list_mounted() {
    let columns = Value::List(vec![Value::Record(vec![
        ("key".into(), text("a")),
        ("title".into(), text("A")),
    ])]);
    for (kind, columns) in [("Table", Some(columns)), ("List", None)] {
        let mut ops = vec![create(1, kind)];
        ops.extend(columns.map(|columns| prop(1, "columns", columns)));
        ops.push(open(1));
        let mut ui = client(&ops);
        let widgets = |ui: &HeadlessUi| -> std::collections::BTreeSet<_> {
            ui.widgets.keys().copied().collect()
        };
        let (before, all) = (dump_a11y(&ui), widgets(&ui));
        apply_and_take(&mut ui, &[prop(1, "label", text("Files"))]);
        assert!(dump(&ui).contains("Files"), "{kind}");
        apply_and_take(&mut ui, &[prop(1, "label", Value::Null)]);
        assert_eq!(widgets(&ui), all, "{kind}");
        assert_eq!(dump_a11y(&ui), before, "{kind}");
    }
}

// ---------------------------------------------------------------------------
// The client's outer layout

use crate::style::{Dim, Style};
use crate::view::ElementBuilder;

/// A kind, its node 1 as ops, and the Rust builder with a style's outer
/// layout.
type OuterControl = (&'static str, Vec<Op>, fn(&Style) -> View);

/// `$control` with each field `$style` sets given by the builder's own
/// method: nothing here is the code that lays a client's style.
macro_rules! built_with {
    ($control:expr, $style:expr) => {{
        let (mut control, style): (_, &Style) = ($control, $style);
        control = match style.width {
            Dim::Px(w) => control.width(w),
            Dim::Percent(p) => control.width_percent(p),
            Dim::Auto => control,
        };
        control = match style.height {
            Dim::Px(h) => control.height(h),
            Dim::Percent(p) => control.height_percent(p),
            Dim::Auto => control,
        };
        control = match style.min_width {
            Dim::Px(w) => control.min_width(w),
            // No method gives it.
            Dim::Percent(_) => {
                control.el_mut().style.min_width = style.min_width;
                control
            }
            Dim::Auto => control,
        };
        control = match style.min_height {
            Dim::Px(h) => control.min_height(h),
            // No method gives it.
            Dim::Percent(_) => {
                control.el_mut().style.min_height = style.min_height;
                control
            }
            Dim::Auto => control,
        };
        control = match style.max_width {
            Dim::Px(w) => control.max_width(w),
            _ => control,
        };
        control = match style.max_height {
            Dim::Px(h) => control.max_height(h),
            _ => control,
        };
        let default = Style::default();
        if let Some(grow) = style.grow_said() {
            control = control.flex_grow(grow);
        }
        if style.flex_shrink != default.flex_shrink {
            control = control.flex_shrink(style.flex_shrink);
        }
        if style.flex_basis != default.flex_basis {
            // No method gives it either.
            control.el_mut().style.flex_basis = style.flex_basis;
        }
        let token = style.tokens.as_ref().and_then(|t| t.margin);
        if let Some(token) = token {
            control = control.margin(token);
        } else if style.margin != default.margin {
            control = control.margin(style.margin);
        }
        if let Some(align) = style.align_self {
            control = control.align_self(align);
        }
        control
    }};
}

/// The controls whose tier follows the theme.
fn outer_controls() -> Vec<OuterControl> {
    let named = |name: &str, prop_name: &str| {
        let value = match prop_name {
            "label" => text("Label"),
            _ => Value::List(vec![text("A"), text("B")]),
        };
        vec![create(1, name), prop(1, prop_name, value)]
    };
    vec![
        ("Button", named("Button", "label"), |s| {
            built_with!(Button::new("Label"), s).into()
        }),
        ("TextInput", vec![create(1, "TextInput")], |s| {
            built_with!(TextInput::new(), s).into()
        }),
        ("SecureInput", vec![create(1, "SecureInput")], |s| {
            built_with!(SecureInput::new(), s).into()
        }),
        ("Checkbox", named("Checkbox", "label"), |s| {
            built_with!(Checkbox::new("Label"), s).into()
        }),
        ("Switch", vec![create(1, "Switch")], |s| {
            built_with!(Switch::new(), s).into()
        }),
        ("Select", named("Select", "items"), |s| {
            built_with!(Select::new(["A", "B"]), s).into()
        }),
        ("RadioGroup", named("RadioGroup", "items"), |s| {
            built_with!(RadioGroup::new(["A", "B"]), s).into()
        }),
        ("Slider", vec![create(1, "Slider")], |s| {
            built_with!(Slider::new(0.0, 1.0), s).into()
        }),
        ("NumberInput", vec![create(1, "NumberInput")], |s| {
            built_with!(NumberInput::new(0.0, 100.0), s).into()
        }),
        ("ProgressBar", vec![create(1, "ProgressBar")], |s| {
            built_with!(ProgressBar::new(), s).into()
        }),
    ]
}

/// Controls whose Rust builder sets a width and no other layout.
fn width_controls() -> Vec<OuterControl> {
    fn sized<T: Into<View>>(style: &Style, control: T, width: fn(T, f32) -> T) -> View {
        match style.width {
            Dim::Px(w) => width(control, w).into(),
            _ => control.into(),
        }
    }
    use crate::controls::{SearchField, Segmented};
    vec![
        ("SearchField", vec![create(1, "SearchField")], |s| {
            sized(s, SearchField::new(), SearchField::width)
        }),
        (
            "Segmented",
            vec![
                create(1, "Segmented"),
                prop(1, "items", Value::List(vec![text("A"), text("B")])),
            ],
            |s| sized(s, Segmented::new(["A", "B"]), Segmented::width),
        ),
        (
            "DatePicker",
            vec![
                create(1, "DatePicker"),
                prop(1, "value", text("2026-01-15")),
            ],
            |s| {
                let date = signal("2026-01-15".parse().unwrap());
                sized(s, DatePicker::new(date), DatePicker::width)
            },
        ),
        (
            "ColorPicker",
            vec![create(1, "ColorPicker"), prop(1, "value", text("#336699"))],
            |s| {
                let color = signal(Rgba::rgb(0x33, 0x66, 0x99));
                sized(s, ColorPicker::new(color), ColorPicker::width)
            },
        ),
    ]
}

/// The other controls with a tier are compared as every kind is, in
/// `a_clients_outer_layout_on_any_kind_comes_and_goes_without_a_render`.
#[test]
fn every_control_that_follows_the_theme_is_compared_with_its_rust_builder() {
    let mut tested: Vec<&str> = outer_controls().iter().map(|(name, ..)| *name).collect();
    tested.extend(["Divider", "DatePicker", "TimePicker", "DateTimePicker"]);
    tested.push("ColorPicker");
    let themed: Vec<&str> = registry()
        .iter()
        .filter(|s| s.prop("controlStyle").is_some())
        .map(|s| s.name)
        .collect();
    assert_eq!(themed, tested);
}

fn outer_styles() -> Vec<(&'static str, Style)> {
    let style = |edit: fn(&mut Style)| {
        let mut style = Style::default();
        edit(&mut style);
        style
    };
    vec![
        ("width", style(|s| s.width = Dim::Px(210.0))),
        ("a narrow width", style(|s| s.width = Dim::Px(20.0))),
        // More than the half of a form's line that a text entry has
        // without a width.
        ("a wide width", style(|s| s.width = Dim::Px(330.0))),
        ("width %", style(|s| s.width = Dim::Percent(50.0))),
        ("height", style(|s| s.height = Dim::Px(70.0))),
        ("height %", style(|s| s.height = Dim::Percent(40.0))),
        ("min width", style(|s| s.min_width = Dim::Px(260.0))),
        ("min height", style(|s| s.min_height = Dim::Px(64.0))),
        ("min height %", style(|s| s.min_height = Dim::Percent(30.0))),
        ("max width", style(|s| s.max_width = Dim::Px(60.0))),
        ("max height", style(|s| s.max_height = Dim::Px(12.0))),
        ("grow", style(|s| s.flex_grow = 1.0)),
        ("no grow", style(|s| s.say_grow(Some(0.0)))),
        (
            "basis, shrink",
            style(|s| {
                s.flex_basis = Dim::Px(900.0);
                s.flex_shrink = 1.0;
            }),
        ),
        ("margin", style(|s| s.margin = Edges::all(11.0))),
        (
            "a token's margin",
            style(|s| s.set_margin(crate::theme::Length::from(Space::Group).into())),
        ),
        (
            "a token's margin of nothing",
            style(|s| {
                let nothing = crate::theme::Length::Points(0.0);
                s.tokens = Some(Box::new(crate::style::LayoutTokens {
                    margin: Some(nothing.into()),
                    ..Default::default()
                }));
            }),
        ),
        ("align", style(|s| s.align_self = Some(Align::End))),
        (
            "all",
            style(|s| {
                s.width = Dim::Px(150.0);
                s.min_height = Dim::Px(50.0);
                s.margin = Edges::all(3.0);
                s.flex_grow = 2.0;
                s.align_self = Some(Align::Center);
            }),
        ),
    ]
}

fn restyle(id: u64, style: &Style) -> Op {
    Op::SetStyle {
        id: NodeId(id),
        style: style.clone(),
    }
}

/// Node 1 between two labels in node 100, a column or a row.
fn in_a_line(row: bool, node: Vec<Op>) -> Vec<Op> {
    let kind = if row { NodeKind::Row } else { NodeKind::Column };
    let mut ops = vec![primitive(100, kind)];
    ops.extend(label(101, "before"));
    ops.extend(label(102, "after"));
    ops.extend(node);
    ops.extend([insert(100, 101), insert(100, 1), insert(100, 102)]);
    match row {
        // A Rust window's root is a column.
        true => ops.extend([column(103), insert(103, 100), open(103)]),
        false => ops.push(open(100)),
    }
    ops
}

/// What the Rust builders show for [`in_a_line`].
fn rust_line(row: bool, theme: &ThemeSpec, control: fn(&Style) -> View, style: &Style) -> String {
    let style = style.clone();
    let root = move || {
        let children = vec![
            Text::new("before").into(),
            control(&style),
            Text::new("after").into(),
        ];
        match row {
            true => Row::new().children(children).into(),
            false => Column::new().children(children).into(),
        }
    };
    let mut app = App::new().window(Window::new("Settings", root).size(480.0, 360.0));
    if let ThemeSpec::Kit(kit) = theme {
        let platform = crate::metrics::PlatformMetrics::platform(&crate::metrics::DefaultMetrics);
        app = app.theme(kit.build_for(platform));
    }
    dump(&HeadlessUi::with_capabilities(app, headless_capabilities()))
}

/// The style a client gives a control whose tier follows the theme lays it
/// out as the Rust builder with that style does, whenever it comes: before
/// the control is shown, after, instead of another one, or before a change
/// of tier. Cleared, the control is as it was; none of it builds anything.
#[test]
fn a_clients_outer_layout_is_the_rust_builders() {
    let plain = Style::default();
    let mut compared = 0;
    for (name, node, control) in outer_controls() {
        for theme in [ThemeSpec::System, kit_spec()] {
            let other_theme = match theme {
                ThemeSpec::System => kit_spec(),
                _ => ThemeSpec::System,
            };
            for row in [false, true] {
                let start = |node: Vec<Op>, theme: &ThemeSpec| {
                    let mut ops = vec![app_theme(theme.clone())];
                    ops.extend(in_a_line(row, node));
                    client(&ops)
                };
                let unstyled = rust_line(row, &theme, control, &plain);
                let mut live = start(node.clone(), &theme);
                assert_eq!(dump(&live), unstyled, "{name}");
                let control_id = |ui: &HeadlessUi| {
                    let of = ui.core().inner.borrow().composite.controls_of(NodeId(1));
                    of
                };
                // Its version is what a render follows.
                let version = |ui: &HeadlessUi| {
                    let inner = ui.core().inner.borrow();
                    let version = inner.composite.composites[&NodeId(1)].version;
                    drop(inner);
                    untrack(|| version.get())
                };
                let (mounted, built) = (control_id(&live), version(&live));
                for (what, style) in outer_styles() {
                    let at = format!("{name}, {}, row {row}, {what}", tier(&theme));
                    let rust = rust_line(row, &theme, control, &style);

                    let mut styled = node.clone();
                    styled.push(restyle(1, &style));
                    let mut early = start(styled, &theme);
                    assert_eq!(dump(&early), rust, "{at}: at the start");

                    // Another tier, with the style on, and back.
                    apply_and_take(&mut early, &[app_theme(other_theme.clone())]);
                    let swapped = rust_line(row, &other_theme, control, &style);
                    assert_eq!(dump(&early), swapped, "{at}: in the other tier");
                    apply_and_take(&mut early, &[app_theme(theme.clone())]);
                    assert_eq!(dump(&early), rust, "{at}: back");
                    apply_and_take(&mut early, &[restyle(1, &plain)]);
                    assert_eq!(dump(&early), unstyled, "{at}: cleared");

                    // Live, over whatever style was there before.
                    apply_and_take(&mut live, &[restyle(1, &style)]);
                    assert_eq!(dump(&live), rust, "{at}: live");
                    // Hidden and shown again, styled while hidden or not.
                    apply_and_take(&mut live, &[set(1, Prop::Hidden(true))]);
                    apply_and_take(&mut live, &[restyle(1, &plain)]);
                    apply_and_take(&mut live, &[restyle(1, &style)]);
                    apply_and_take(&mut live, &[set(1, Prop::Hidden(false))]);
                    assert_eq!(dump(&live), rust, "{at}: hidden and shown");
                    compared += 1;
                }
                apply_and_take(&mut live, &[restyle(1, &plain)]);
                assert_eq!(dump(&live), unstyled, "{name}: cleared");
                assert_eq!(control_id(&live), mounted, "{name}: the same control");
                assert_eq!(version(&live), built, "{name}: built once");
            }
        }
    }
    assert_eq!(compared, 10 * 2 * 2 * outer_styles().len());
}

/// Under a stacked label a form widens a text entry the app gave no width.
/// One the client gave a width keeps it, as with the Rust builder; a width
/// that comes later wins too, and leaves without a trace.
#[test]
fn a_form_leaves_an_entry_the_width_its_client_gave_it() {
    let sized = |width: Dim| Style {
        width,
        ..Style::default()
    };
    let ops = |theme: &ThemeSpec, width: Option<Dim>| {
        let mut ops = vec![
            app_theme(theme.clone()),
            create(1, "TextInput"),
            create(4, "Field"),
            prop(4, "label", text("Name")),
            slot(4, "control", 1),
            create(3, "Section"),
            slot(3, "rows", 4),
            create(2, "Form"),
            prop(2, "style", text("Stacked")),
            slot(2, "sections", 3),
        ];
        ops.extend(width.map(|width| restyle(1, &sized(width))));
        ops.push(open(2));
        ops
    };
    let rust = |theme: &ThemeSpec, width: Dim| {
        let mut app = App::new().window(
            Window::new("Settings", move || {
                Form::new()
                    .style(crate::theme::FormStyle::Stacked)
                    .section(Section::untitled().field(Field::new("Name", move || {
                        let mut input = TextInput::new();
                        input.el_mut().style.width = width;
                        input
                    })))
                    .into()
            })
            .size(480.0, 360.0),
        );
        if let ThemeSpec::Kit(kit) = theme {
            let platform =
                crate::metrics::PlatformMetrics::platform(&crate::metrics::DefaultMetrics);
            app = app.theme(kit.build_for(platform));
        }
        dump(&HeadlessUi::with_capabilities(app, headless_capabilities()))
    };
    for theme in [ThemeSpec::System, kit_spec()] {
        let at = tier(&theme);
        let (wide, narrow) = (rust(&theme, Dim::Auto), rust(&theme, Dim::Px(90.0)));
        assert_ne!(wide, narrow, "{at}");
        assert_eq!(
            dump(&client(&ops(&theme, Some(Dim::Px(90.0))))),
            narrow,
            "{at}"
        );
        let mut ui = client(&ops(&theme, None));
        assert_eq!(dump(&ui), wide, "{at}");
        apply_and_take(&mut ui, &[restyle(1, &sized(Dim::Px(90.0)))]);
        assert_eq!(dump(&ui), narrow, "{at}: later");
        apply_and_take(&mut ui, &[restyle(1, &sized(Dim::Auto))]);
        assert_eq!(dump(&ui), wide, "{at}: cleared");
        // One that had a width when it came widens without it.
        let mut ui = client(&ops(&theme, Some(Dim::Px(90.0))));
        apply_and_take(&mut ui, &[restyle(1, &sized(Dim::Auto))]);
        assert_eq!(dump(&ui), wide, "{at}: had a width");
    }
}

/// A token's margin on a control is its theme's: it follows a live change
/// of the app's theme, of a kit's density and of the control's own scope,
/// and builds nothing.
#[test]
fn a_controls_token_margin_follows_its_theme() {
    use crate::theme::Density;
    let mut style = Style::default();
    style.set_margin(crate::theme::Length::from(Space::Group).into());
    let button = |s: &Style| {
        let mut button = Button::new("Label");
        button.el_mut().style.tokens = s.tokens.clone();
        button.into()
    };
    let dense = |density: Density| ThemeSpec::Kit(Box::new(kit().density(density)));
    let mut ops = vec![app_theme(dense(Density::Regular))];
    ops.extend(in_a_line(
        false,
        vec![
            create(1, "Button"),
            prop(1, "label", text("Label")),
            restyle(1, &style),
        ],
    ));
    let mut ui = client(&ops);
    let version = |ui: &HeadlessUi| {
        let inner = ui.core().inner.borrow();
        let version = inner.composite.composites[&NodeId(1)].version;
        drop(inner);
        untrack(|| version.get())
    };
    let built = version(&ui);
    let surfaces = |ui: &HeadlessUi| ui.only(WidgetKind::Surface);
    let mut seen = Vec::new();
    for density in [Density::Regular, Density::Comfortable, Density::Compact] {
        let theme = dense(density);
        apply_and_take(&mut ui, &[app_theme(theme.clone())]);
        let shown = dump(&ui);
        assert_eq!(
            shown,
            rust_line(false, &theme, button, &style),
            "{density:?}"
        );
        assert!(!seen.contains(&shown), "{density:?}: a margin of its own");
        seen.push(shown);
    }
    // The theme of a container around it, and the app's again.
    let theme_of = |id, theme| Op::SetTheme {
        target: ThemeTarget::Node(NodeId(id)),
        theme,
    };
    let end = |ui: &HeadlessUi| ui.widget(ui.find_by_text("after").unwrap()).frame.y;
    let compact = end(&ui);
    apply_and_take(&mut ui, &[theme_of(100, dense(Density::Comfortable))]);
    assert!(end(&ui) > compact, "{} > {compact}", end(&ui));
    apply_and_take(&mut ui, &[theme_of(100, ThemeSpec::Inherit)]);
    assert_eq!(dump(&ui), seen[2]);
    assert_eq!(version(&ui), built, "built once");
    // A theme of its own renders it again, in place.
    let widgets = surfaces(&ui);
    apply_and_take(&mut ui, &[theme_of(1, dense(Density::Comfortable))]);
    assert!(end(&ui) > compact, "{} > {compact}", end(&ui));
    apply_and_take(&mut ui, &[theme_of(1, ThemeSpec::Inherit)]);
    assert_eq!(dump(&ui), seen[2]);
    assert_eq!(surfaces(&ui), widgets, "the same widgets");
}

/// A focused editor stays through a theme that would swap it, and through
/// the client's style after that.
#[test]
fn a_style_leaves_a_focused_editor_waiting_for_its_tier() {
    let mut ops = vec![app_theme(ThemeSpec::System)];
    ops.extend(in_a_line(false, vec![create(1, "TextInput")]));
    let mut ui = client(&ops);
    let input = ui.only(WidgetKind::TextInput);
    ui.focus(input);
    apply_and_take(&mut ui, &[app_theme(kit_spec())]);
    assert_eq!(ui.only(WidgetKind::TextInput), input, "the swap waits");
    let style = Style {
        width: Dim::Px(123.0),
        ..Style::default()
    };
    apply_and_take(&mut ui, &[restyle(1, &style)]);
    assert_eq!(ui.only(WidgetKind::TextInput), input, "and still does");
    assert_eq!(ui.widget(input).frame.width, 123.0);
    assert_eq!(ui.focused(), Some(input));
}

/// Controls with a token's margin come and go without leaving a signal, an
/// effect or a scope behind.
#[test]
fn styled_controls_leave_no_reactive_state_behind() {
    use crate::reactive::live_counts;
    let mut style = Style::default();
    style.set_margin(crate::theme::Length::from(Space::Group).into());
    let mut ui = client(&[column(1), open(1)]);
    let kinds = ["Button", "DatePicker", "Divider", "VStack"];
    let cycle = |ui: &mut HeadlessUi, i: u64| {
        let id = 1000 + i;
        let kind = kinds[i as usize % kinds.len()];
        ui.core()
            .apply_ops(&[create(id, kind), restyle(id, &style), insert(1, id)])
            .unwrap();
        ui.flush();
        ui.core()
            .apply_ops(&[Op::RemoveNode { id: NodeId(id) }])
            .unwrap();
        ui.flush();
    };
    (0..5).for_each(|i| cycle(&mut ui, i));
    let (warm, nodes) = (live_counts(), ui.core().inner.borrow().tree.nodes.len());
    for i in 5..=1000 {
        cycle(&mut ui, i);
    }
    assert_eq!(live_counts(), warm, "(signals, effects, scopes)");
    assert_eq!(ui.core().inner.borrow().tree.nodes.len(), nodes);
}

/// Node 1 with `style`, as `node` makes it, between two labels.
fn styled_line(
    row: bool,
    theme: &ThemeSpec,
    mut node: Vec<Op>,
    style: Option<&Style>,
) -> HeadlessUi {
    node.extend(style.map(|style| restyle(1, style)));
    let mut ops = vec![app_theme(theme.clone())];
    ops.extend(in_a_line(row, node));
    client(&ops)
}

/// What is shown, without what takes no space (it keeps the place it had).
fn shown(ui: &HeadlessUi) -> String {
    let dump = dump(ui);
    let seen = |l: &&str| !l.contains("width: 0.0, height: 0.0 }");
    dump.lines().filter(seen).collect::<Vec<_>>().join("\n")
}

/// The space node 1 takes between its labels.
fn length_of(ui: &HeadlessUi, row: bool) -> f32 {
    let frame = |label: &str| ui.widget(ui.find_by_text(label).unwrap()).frame;
    let (before, after) = (frame("before"), frame("after"));
    match row {
        true => after.x - before.x - before.width,
        false => after.y - before.y - before.height,
    }
}

/// On every kind with a view of its own a style is the same layout whether
/// it comes with the node or later, and cleared leaves nothing behind. It
/// never renders the composite.
#[test]
fn a_clients_outer_layout_on_any_kind_comes_and_goes_without_a_render() {
    let version = |ui: &HeadlessUi| {
        let inner = ui.core().inner.borrow();
        let version = inner.composite.composites[&NodeId(1)].version;
        drop(inner);
        untrack(|| version.get())
    };
    let mut wrong = Vec::new();
    for spec in registry().iter().filter(|s| s.outer_layout) {
        for theme in [ThemeSpec::System, kit_spec()] {
            for row in [false, true] {
                let mut live = styled_line(row, &theme, filled(spec), None);
                let (plain, built) = (shown(&live), version(&live));
                for (what, style) in outer_styles() {
                    let at = format!("{}, {}, row {row}, {what}", spec.name, tier(&theme));
                    let early = styled_line(row, &theme, filled(spec), Some(&style));
                    apply_and_take(&mut live, &[restyle(1, &style)]);
                    if shown(&live) != shown(&early) {
                        wrong.push(format!("{at}: later"));
                    }
                    apply_and_take(&mut live, &[restyle(1, &Style::default())]);
                    if shown(&live) != plain {
                        wrong.push(format!("{at}: cleared"));
                    }
                }
                if version(&live) != built {
                    wrong.push(format!("{}: rendered again", spec.name));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A minimum and a token's margin reach every kind that has room for them;
/// the kinds that fill what they are given have the margin.
#[test]
fn a_minimum_and_a_tokens_margin_reach_every_kind() {
    let least = Style {
        min_height: Dim::Px(300.0),
        ..Style::default()
    };
    let mut token = Style::default();
    token.set_margin(crate::theme::Length::from(Space::Group).into());
    for theme in [ThemeSpec::System, kit_spec()] {
        for spec in registry().iter().filter(|s| s.outer_layout) {
            let at = format!("{}, {}", spec.name, tier(&theme));
            let plain = styled_line(false, &theme, filled(spec), None);
            let spaced = styled_line(false, &theme, filled(spec), Some(&token));
            // One line of a native control is as tall as its platform draws.
            let drawn = !matches!(theme, ThemeSpec::System) || spec.prop("controlStyle").is_none();
            if drawn && spec.name != "Icon" {
                let tall = styled_line(false, &theme, filled(spec), Some(&least));
                assert!(length_of(&tall, false) >= 300.0, "{at}: the minimum");
            }
            if spec.name != "EmptyState" {
                assert_ne!(shown(&spaced), shown(&plain), "{at}: the margin");
            }
        }
    }
}

/// A percentage minimum does what it does with the Rust builder in the same
/// place: it replaces the theme's, also where it is of a height nothing
/// fixes and so counts as none.
#[test]
fn a_percentage_minimum_is_the_rust_builders() {
    let mut controls = outer_controls();
    // A composite is in a host of its own, as the others are in Rust. There a
    // percentage of a height counts as none: a core bug older than this,
    // which goes for every `Dyn`.
    controls.push(("Divider", vec![create(1, "Divider")], |s| {
        let style = s.clone();
        Dyn::new(move || built_with!(Divider::new(), &style).into()).into()
    }));
    let least = |height: Dim, percent: f32| Style {
        height,
        min_height: Dim::Percent(percent),
        ..Style::default()
    };
    let wide = Style {
        min_width: Dim::Percent(50.0),
        ..Style::default()
    };
    let styles = [
        ("30%", least(Dim::Auto, 30.0)),
        ("28 and 56%", least(Dim::Px(28.0), 56.0)),
        ("a width of 50%", wide),
    ];
    let mut wrong = Vec::new();
    for (name, node, control) in controls {
        for theme in [ThemeSpec::System, kit_spec()] {
            for tall in [None, Some(50.0)] {
                for (what, style) in &styles {
                    let mut ops = vec![app_theme(theme.clone()), column(100)];
                    ops.extend(node.clone());
                    ops.push(restyle(1, style));
                    // A stack as tall as its content, or a column of 50.
                    ops.extend(match tall {
                        None => vec![create(2, "VStack"), slot(2, "children", 1)],
                        Some(h) => {
                            let height = Style {
                                height: Dim::Px(h),
                                ..Style::default()
                            };
                            vec![column(2), restyle(2, &height), insert(2, 1)]
                        }
                    });
                    ops.extend(label(102, "after"));
                    ops.extend([insert(100, 2), insert(100, 102), open(100)]);
                    let rust = {
                        let style = style.clone();
                        let root = move || {
                            let stack: View = match tall {
                                None => VStack::new().child(control(&style)).into(),
                                Some(h) => Column::new().height(h).child(control(&style)).into(),
                            };
                            Column::new().child(stack).child(Text::new("after")).into()
                        };
                        let mut app =
                            App::new().window(Window::new("Settings", root).size(480.0, 360.0));
                        if let ThemeSpec::Kit(kit) = &theme {
                            let platform = crate::metrics::PlatformMetrics::platform(
                                &crate::metrics::DefaultMetrics,
                            );
                            app = app.theme(kit.build_for(platform));
                        }
                        HeadlessUi::with_capabilities(app, headless_capabilities())
                    };
                    let (ops, rust) = (shown(&client(&ops)), shown(&rust));
                    if ops != rust {
                        let at = tier(&theme);
                        wrong.push(format!("{name}, {at}, {what} in {tall:?}: {ops}\n{rust}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}: {}", wrong.len(), wrong.join("\n\n"));
}

/// The same for a `Segmented`, whose Rust builder has no minimum: with a
/// height and a percentage of a fixed height it is drawn where it is placed,
/// and a percentage of nothing leaves it as tall as its segments.
#[test]
fn a_percentage_minimum_on_a_segmented_is_the_place_it_is_drawn_in() {
    let least = |height: Dim, percent: f32| Style {
        height,
        min_height: Dim::Percent(percent),
        ..Style::default()
    };
    for (stack, style, wanted) in [
        (None, least(Dim::Auto, 30.0), 28.0),
        // Less than the theme's 28.
        (Some(50.0), least(Dim::Px(20.0), 40.0), 20.0),
    ] {
        let mut ops = vec![app_theme(kit_spec()), column(100)];
        ops.extend(filled(super::lookup("Segmented").unwrap()));
        ops.push(restyle(1, &style));
        ops.extend(label(102, "after"));
        // In a slot, or in a host of its own.
        ops.extend(match stack {
            None => vec![
                create(2, "VStack"),
                slot(2, "children", 1),
                slot(2, "children", 102),
            ],
            Some(h) => {
                let height = Style {
                    height: Dim::Px(h),
                    ..Style::default()
                };
                vec![column(2), restyle(2, &height), insert(2, 1), insert(2, 102)]
            }
        });
        ops.extend([insert(100, 2), open(100)]);
        let ui = client(&ops);
        let track = ui
            .widgets
            .values()
            .find(|w| w.a11y_role == Some(crate::protocol::AccessibilityRole::RadioGroup))
            .expect("the track")
            .frame;
        assert_eq!(track.height, wanted, "{style:?}");
        let after = ui.widget(ui.find_by_text("after").unwrap()).frame;
        assert!(after.y >= wanted, "{style:?}: over the label");
    }
}

/// A kind its owner reads as data has no layout of its own to change, nor
/// has a scope that stands for its content: a style that sets any is refused
/// by the field, and nothing changes.
#[test]
fn a_kind_with_no_layout_of_its_own_refuses_one() {
    let mut refused = Vec::new();
    for spec in registry().iter().filter(|s| !s.outer_layout) {
        refused.push(spec.name);
        let mut ui = client(&between_labels(filled(spec)));
        let before = dump(&ui);
        let mut names = Vec::new();
        for (what, style) in outer_styles() {
            match ui.core().apply_ops(&[restyle(1, &style)]) {
                Err(OpError::UnknownProp { id, name }) => {
                    assert_eq!(id, NodeId(1));
                    names.push(name);
                }
                other => panic!("{}, {what}: {other:?}", spec.name),
            }
        }
        names.dedup();
        let expected = [
            "width",
            "height",
            "min_width",
            "min_height",
            "max_width",
            "max_height",
            "flex_grow",
            "flex_basis",
            "margin",
            "align_self",
            "width",
        ];
        assert_eq!(names, expected, "{}", spec.name);
        // One that sets nothing of it is taken, as on any composite.
        let inner = Style {
            gap: 4.0,
            ..Style::default()
        };
        ui.core()
            .apply_ops(&[restyle(1, &Style::default()), restyle(1, &inner)])
            .unwrap();
        ui.flush();
        assert_eq!(dump(&ui), before, "{}", spec.name);
    }
    assert_eq!(
        refused,
        [
            "ControlSizeScope",
            "Section",
            "Field",
            "LabeledContent",
            "NavigableRow",
            "Pane"
        ]
    );
}

/// A `ControlSizeScope` adds no node: the style of its content, set, changed
/// and cleared, is the same layout as without the scope, in the theme of the
/// scope too.
#[test]
fn a_style_on_a_scopes_content_is_the_same_layout_as_without_the_scope() {
    let contents: [Vec<Op>; 3] = [
        vec![primitive(1, NodeKind::Surface)],
        vec![create(1, "Surface")],
        vec![create(1, "Button"), prop(1, "label", text("Label"))],
    ];
    // Under two of them the content is still the one that is laid out.
    for depth in [1, 2] {
        for content in &contents {
            for theme in [ThemeSpec::System, kit_spec()] {
                let start = |scoped: bool| {
                    let mut ops = vec![column(100)];
                    ops.extend(label(101, "before"));
                    ops.extend(label(102, "after"));
                    ops.extend(content.clone());
                    let mut outer = 1;
                    for id in (2..2 + depth).filter(|_| scoped) {
                        ops.extend([create(id, "ControlSizeScope"), slot(id, "content", outer)]);
                        outer = id;
                    }
                    ops.push(Op::SetTheme {
                        target: ThemeTarget::Node(NodeId(outer)),
                        theme: theme.clone(),
                    });
                    ops.extend([insert(100, 101), insert(100, outer), insert(100, 102)]);
                    ops.push(open(100));
                    client(&ops)
                };
                let (mut scoped, mut bare) = (start(true), start(false));
                let plain = shown(&bare);
                assert_eq!(shown(&scoped), plain);
                // The scope is a host, and a percentage of a height counts as
                // none in one (a core bug of every `Dyn`).
                let bare_node = content[0] == primitive(1, NodeKind::Surface);
                let styles: Vec<_> = outer_styles()
                    .into_iter()
                    .filter(|(what, _)| !bare_node || *what != "min height %")
                    .collect();
                for (what, style) in styles.clone() {
                    for style in [style, Style::default()] {
                        apply_and_take(&mut scoped, &[restyle(1, &style)]);
                        apply_and_take(&mut bare, &[restyle(1, &style)]);
                        let at = format!("{what}, {}, {depth}", tier(&theme));
                        assert_eq!(shown(&scoped), shown(&bare), "{at}");
                    }
                    assert_eq!(shown(&scoped), plain, "{what}: cleared");
                }
                // One changed for another.
                for (what, style) in styles {
                    apply_and_take(&mut scoped, &[restyle(1, &style)]);
                    apply_and_take(&mut bare, &[restyle(1, &style)]);
                    assert_eq!(shown(&scoped), shown(&bare), "to {what}");
                }
            }
        }
    }
}

/// In a form, whose lines are laid out by what is in them, a control with
/// its client's style is laid out as the Rust builder with it, in every form
/// style and with a label or without: from the start, later, and without it
/// again. Its widget, its text and its focus stay.
#[test]
fn a_clients_outer_layout_in_a_form_is_the_rust_builders() {
    use crate::theme::FormStyle;
    let app_of = |theme: &ThemeSpec, width: f32, root: Rc<dyn Fn() -> View>| {
        let mut app = App::new().window(Window::new("Settings", move || root()).size(width, 360.0));
        if let ThemeSpec::Kit(kit) = theme {
            let platform =
                crate::metrics::PlatformMetrics::platform(&crate::metrics::DefaultMetrics);
            app = app.theme(kit.build_for(platform));
        }
        HeadlessUi::with_capabilities(app, headless_capabilities())
    };
    let mut wrong = Vec::new();
    let all = outer_controls().into_iter().map(|c| (c, false));
    let width_only = width_controls().into_iter().map(|c| (c, true));
    for ((name, node, control), width_only) in all.chain(width_only) {
        let styles: Vec<_> = outer_styles()
            .into_iter()
            .filter(|(what, _)| !width_only || what.ends_with("width") && !what.starts_with("m"))
            .collect();
        for theme in [ThemeSpec::System, kit_spec()] {
            for (form, form_style) in [
                ("Stacked", FormStyle::Stacked),
                ("Grouped", FormStyle::Grouped),
                ("Columns", FormStyle::Columns),
            ] {
                for (label_text, width) in [("Name", 480.0), ("Name", 230.0), ("", 480.0)] {
                    let app = |style: &Style| {
                        let style = style.clone();
                        let root = move || {
                            let style = style.clone();
                            let field = Field::new(label_text, move || control(&style));
                            Form::new()
                                .style(form_style)
                                .section(Section::untitled().field(field))
                                .into()
                        };
                        app_of(&theme, width, Rc::new(root))
                    };
                    let rust = |style: &Style| shown(&app(style));
                    let start = |style: Option<&Style>| {
                        let mut ops = vec![app_theme(theme.clone())];
                        ops.extend(node.clone());
                        ops.extend(style.map(|style| restyle(1, style)));
                        ops.extend([
                            create(4, "Field"),
                            prop(4, "label", text(label_text)),
                            slot(4, "control", 1),
                            create(3, "Section"),
                            slot(3, "rows", 4),
                            create(2, "Form"),
                            prop(2, "style", text(form)),
                            slot(2, "sections", 3),
                            Op::OpenWindow {
                                window: WindowId(1),
                                options: WindowOptions::new("Settings").size(width, 360.0),
                                root: NodeId(2),
                            },
                        ]);
                        client(&ops)
                    };
                    let plain = rust(&Style::default());
                    let mut live = start(None);
                    let entry = match name {
                        "TextInput" => Some(WidgetKind::TextInput),
                        "SecureInput" => Some(WidgetKind::SecureInput),
                        _ => None,
                    };
                    if let Some(entry) = entry {
                        let input = live.only(entry);
                        live.focus(input);
                    }
                    let (focused, before) = (live.focused(), shown(&live));
                    if entry.is_none() && before != plain {
                        wrong.push(format!("{name} {form}: without a style"));
                    }
                    for (what, style) in styles.clone() {
                        let at = format!(
                            "{name}, {}, {form}, {label_text:?} {width}, {what}",
                            tier(&theme)
                        );
                        let expected = rust(&style);
                        if shown(&start(Some(&style))) != expected {
                            wrong.push(format!("{at}: at the start"));
                        }
                        apply_and_take(&mut live, &[restyle(1, &style)]);
                        // The focused one draws its ring, in Rust too.
                        let expected = match entry {
                            None => expected,
                            Some(entry) => {
                                let mut twin = app(&style);
                                let input = twin.only(entry);
                                twin.focus(input);
                                shown(&twin)
                            }
                        };
                        if shown(&live) != expected {
                            wrong.push(format!("{at}: later"));
                        }
                        if live.focused() != focused {
                            wrong.push(format!("{at}: the focus went"));
                        }
                        apply_and_take(&mut live, &[restyle(1, &Style::default())]);
                        if shown(&live) != before {
                            wrong.push(format!("{at}: cleared"));
                        }
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}: {wrong:#?}", wrong.len());
}

/// A token's margin is the one a Rust builder has in the same place: in the
/// window's theme, and in a scope of the app's around the control. It
/// follows a change of either, and a move to another scope.
#[test]
fn a_token_margin_is_the_theme_where_the_control_is_mounted() {
    let spaced = |group: f32| {
        let mut theme = Theme::system();
        theme.layout.group = group;
        theme
    };
    let mut style = Style::default();
    style.set_margin(crate::theme::Length::from(Space::Group).into());

    // In the app's own scope, beside a Rust button.
    let (theme, elsewhere) = (signal(spaced(47.0)), signal(spaced(29.0)));
    for late in [false, true] {
        theme.set(spaced(47.0));
        let moved = signal(false);
        let shown = signal(false);
        let core = Rc::new(RefCell::new(None::<std::rc::Weak<_>>));
        let app = {
            let core = core.clone();
            App::new().window(Window::new("One", move || {
                let core = core.clone();
                Dyn::new(move || {
                    if !shown.get() {
                        return Column::new().into();
                    }
                    let core = core.borrow().clone().expect("the core");
                    let theme = if moved.get() { elsewhere } else { theme };
                    let row = move || {
                        Column::new()
                            .child(super::build::SlotChild::new(NodeId(1), &core).view())
                            .child(Button::new("rust").margin(Space::Group))
                    };
                    match late {
                        false => ThemeScope::new(ThemeSource::from(theme), row()).into(),
                        true => ThemeScope::new_with(ThemeSource::from(theme), row).into(),
                    }
                })
                .into()
            }))
        };
        let mut ui = HeadlessUi::new(app);
        *core.borrow_mut() = Some(Rc::downgrade(&ui.core().inner));
        ui.core()
            .apply_ops(&[
                create(1, "Button"),
                prop(1, "label", text("client")),
                restyle(1, &style),
            ])
            .unwrap();
        shown.set(true);
        ui.flush();
        for group in [47.0, 13.0] {
            theme.set(spaced(group));
            ui.flush();
            let frame = |t: &str| ui.widget(ui.find_by_text(t).unwrap()).frame;
            assert_eq!(frame("client").x, group, "late {late}");
            assert_eq!(frame("rust").x, group, "late {late}");
        }
        moved.set(true);
        ui.flush();
        let frame = |t: &str| ui.widget(ui.find_by_text(t).unwrap()).frame;
        assert_eq!(frame("client").x, 29.0, "late {late}, in another scope");
        assert_eq!(frame("rust").x, 29.0, "late {late}, in another scope");
    }

    // In an ops window: attached itself, and in another composite's slot.
    use crate::theme::Density;
    let dense = |density| ThemeSpec::Kit(Box::new(kit().density(density)));
    let themed = |target, density| Op::SetTheme {
        target,
        theme: dense(density),
    };
    let group = |density: Density| {
        let platform = crate::metrics::PlatformMetrics::platform(&crate::metrics::DefaultMetrics);
        kit().density(density).build_for(platform).layout.group
    };
    let (small, large) = (Density::Compact, Density::Comfortable);
    assert_ne!(group(small), group(large));
    let button = [
        create(1, "Button"),
        prop(1, "label", text("client")),
        restyle(1, &style),
    ];
    let x = |ui: &HeadlessUi| ui.widget(ui.only(WidgetKind::Surface)).frame.x;
    let window = ThemeTarget::Window(WindowId(1));
    for slotted in [false, true] {
        let mut ops = vec![column(10)];
        ops.extend(button.clone());
        if slotted {
            ops.extend([create(2, "VStack"), slot(2, "children", 1), insert(10, 2)]);
        } else {
            ops.push(insert(10, 1));
        }
        ops.extend([open(10), themed(window, small)]);
        let mut ui = client(&ops);
        let at = format!("slotted {slotted}");
        assert_eq!(x(&ui), group(small), "{at}: the window's");
        apply_and_take(&mut ui, &[themed(window, large)]);
        assert_eq!(x(&ui), group(large), "{at}: the window's changed");
    }
}

/// A window whose root is a component is laid out as a Rust window with it,
/// layer or not, and so it is after its children were put in a new order.
#[test]
fn a_root_component_fills_its_window_and_can_be_reordered() {
    let mut ops = vec![create(1, "VStack")];
    for (id, title) in [(2, "a"), (3, "b"), (4, "c")] {
        ops.extend([create(id, "Text"), prop(id, "text", text(title))]);
        ops.push(slot(1, "children", id));
    }
    ops.extend([prop(1, "justify", text("End")), open(1)]);
    let mut ui = client(&ops);
    let rust = |titles: [&'static str; 3]| {
        let mut ui = HeadlessUi::new(
            App::new().window(
                Window::new("Settings", move || {
                    VStack::new()
                        .justify(Justify::End)
                        .children(titles.map(Text::new))
                        .into()
                })
                .size(480.0, 360.0),
            ),
        );
        ui.flush();
        dump(&ui)
    };
    assert_eq!(dump(&ui), rust(["a", "b", "c"]));
    ui.core()
        .apply_ops(&[Op::InsertSlotChild {
            parent: NodeId(1),
            slot: "children".into(),
            child: NodeId(4),
            before: Some(NodeId(2)),
        }])
        .unwrap();
    ui.flush();
    assert_eq!(dump(&ui), rust(["c", "a", "b"]));
}

#[test]
fn a_page_grows_as_wide_as_the_rust_builders() {
    use crate::components::layout::{Page, PageWidth};
    let rust = |width: PageWidth| -> String {
        let platform = crate::metrics::PlatformMetrics::platform(&crate::metrics::DefaultMetrics);
        let mut ui = HeadlessUi::new(
            App::new().theme(kit().build_for(platform)).window(
                Window::new("Settings", move || {
                    Page::new().width(width).child(Divider::new()).into()
                })
                .size(1600.0, 360.0),
            ),
        );
        ui.flush();
        dump(&ui)
    };
    let ops = |width: Option<&str>| {
        let mut ops = vec![
            app_theme(kit_spec()),
            create(1, "Page"),
            create(2, "Divider"),
            slot(1, "children", 2),
        ];
        ops.extend(width.map(|w| prop(1, "contentWidth", text(w))));
        ops.push(Op::OpenWindow {
            window: WindowId(1),
            options: WindowOptions::new("Settings").size(1600.0, 360.0),
            root: NodeId(1),
        });
        ops
    };
    let mut ui = client(&ops(None));
    assert_eq!(dump(&ui), rust(PageWidth::Readable));
    ui.core()
        .apply_ops(&[prop(1, "contentWidth", text("Full"))])
        .unwrap();
    ui.flush();
    assert_eq!(dump(&ui), rust(PageWidth::Full));
    assert_ne!(rust(PageWidth::Full), rust(PageWidth::Readable));
}

/// The children of a surface change places, with a text behind the surface:
/// what moves to the end is the last in the surface, not before the text.
#[test]
fn a_child_that_moves_to_the_end_of_a_surface_stays_in_it() {
    let mut ops = vec![column(100), create(1, "Surface")];
    ops.extend([2, 3, 4].into_iter().flat_map(own_input));
    ops.extend(label(5, "behind"));
    ops.extend(arrange(&[2, 3, 4]));
    ops.extend([insert(100, 1), insert(100, 5), open(100)]);
    let mut ui = client(&ops);
    let moves: Vec<Op> = arrange(&[3, 4, 2]).collect();
    let batch = apply_and_take(&mut ui, &moves);
    let anchors: Vec<_> = batch
        .iter()
        .filter_map(|m| match m {
            Mutation::Reorder { before, .. } => Some(*before),
            _ => None,
        })
        .collect();
    // Headless panics on an anchor that is not a sibling.
    assert_eq!(anchors.last(), Some(&None), "{anchors:?}");
}

/// A list or a sidebar whose `focusRing` changes while it has the keyboard
/// keeps that, its selection, its place and every widget.
#[test]
fn a_new_focus_ring_leaves_the_focus_the_selection_and_the_place() {
    use crate::protocol::{AccessibilityRole, FocusRingVisibility};
    let many = || {
        let row = |i: u32| {
            let field = |name: &str, value: String| (name.to_string(), Value::Text(value));
            Value::Record(vec![
                field("key", format!("k{i}")),
                field("title", format!("Row {i}")),
            ])
        };
        Value::List((0..60).map(row).collect())
    };
    // The client draws as macOS on every system, where a list with a selected
    // row has none by itself.
    let own = FocusRingVisibility::Hidden;
    for kind in ["List", "Sidebar"] {
        let mut ops = vec![create(1, kind), prop(1, "items", many())];
        if kind == "List" {
            ops.push(prop(1, "selection", text("Single")));
        }
        ops.push(open(1));
        let mut ui = client(&ops);
        click_row(&mut ui, "Row 2");
        let list = ui
            .widgets
            .iter()
            .find(|(_, w)| w.a11y_role == Some(AccessibilityRole::List))
            .map(|(id, _)| *id)
            .expect("the list");
        assert_eq!(ui.focused(), Some(list), "{kind}");
        let scroll = ui.only(WidgetKind::Scroll);
        ui.scroll_to(scroll, 0.0, 120.0);
        let ids = |ui: &HeadlessUi| {
            let mut ids: Vec<_> = ui.widgets.keys().copied().collect();
            ids.sort();
            ids
        };
        let chosen = |ui: &HeadlessUi| {
            let on = |w: &&crate::headless::FakeWidget| w.chrome.a11y_selected;
            ui.widgets.values().filter(on).count()
        };
        let all = ids(&ui);
        assert_eq!(chosen(&ui), 1, "{kind}");
        for (say, is) in [
            (text("Hidden"), FocusRingVisibility::Hidden),
            (text("Shown"), FocusRingVisibility::Shown),
            (Value::Null, own),
            (text("Hidden"), FocusRingVisibility::Hidden),
        ] {
            ui.core().apply_ops(&[prop(1, "focusRing", say)]).unwrap();
            ui.flush();
            let what = format!("{kind} {is:?}");
            assert_eq!(ids(&ui), all, "{what}: the widgets stay");
            assert_eq!(ui.widget(list).chrome.focus_ring, is, "{what}");
            assert_eq!(ui.focused(), Some(list), "{what}: the focus");
            assert_eq!(chosen(&ui), 1, "{what}: the selection");
            assert_eq!(ui.scroll_offset(scroll).1, 120.0, "{what}: its place");
        }
    }
}
