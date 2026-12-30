//! What changes on a node while its owner does not show it, when it is in no
//! window: there when it is shown again, and followed from then on.

use super::*;

fn apply(ui: &mut HeadlessUi, ops: &[Op]) {
    ui.core().apply_ops(ops).unwrap();
    ui.flush();
}

/// [`dump`] without what is hidden, which has no frame to speak of, and what
/// the native tables show.
fn shown(ui: &HeadlessUi) -> String {
    let mut out = String::new();
    let mut hidden = usize::MAX;
    for line in dump(ui).lines() {
        let depth = line.len() - line.trim_start().len();
        if depth <= hidden {
            hidden = usize::MAX;
            match line.contains("hidden=true") {
                true => hidden = depth,
                false => out.push_str(&format!("{line}\n")),
            }
        }
    }
    let mut tables: Vec<_> = ui.widgets.iter().collect();
    tables.retain(|(_, w)| w.kind == WidgetKind::Table);
    tables.sort_by_key(|(id, _)| **id);
    for (id, _) in tables {
        let table = ui.table(*id);
        out.push_str(&format!("{:?} {:?}\n", table.model, table.look));
        for row in table.rows() {
            let cells: Vec<_> = row.cells.iter().map(|c| &c.text).collect();
            let (index, height) = (row.index, row.height);
            out.push_str(&format!("{index} {cells:?} {height:?} {}\n", row.enabled));
        }
        let selected = table.snapshot_selection();
        out.push_str(&format!("{:?} {:?}\n", selected.ranges, selected.lead));
    }
    out
}

/// `ops` make node 1. It is in the sidebar of a narrow split view, which is
/// in no window while it is closed ([`away`], and [`back`]). In a primitive: a
/// composite in another's slot is drawn by that one and has no node there.
fn placed(mut ops: Vec<Op>) -> HeadlessUi {
    ops.extend([
        create(900, "NavigationSplit"),
        prop(900, "collapseBelow", Value::Number(700.0)),
        column(901),
        insert(901, 1),
        slot(900, "sidebar", 901),
        create(902, "Text"),
        slot(900, "content", 902),
        open(900),
    ]);
    let mut ui = HeadlessUi::from_core(UiCore::new(App::new()), headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    apply(&mut ui, &ops);
    back(&mut ui);
    ui
}

/// Close the sidebar: a press beside it.
fn away(ui: &mut HeadlessUi) {
    ui.pointer_down(WindowId(1), 470.0, 300.0, PointerButton::Primary);
    ui.pointer_up(WindowId(1), 470.0, 300.0, PointerButton::Primary);
    ui.flush();
    let window = ui.core().inner.borrow().tree.window_of(NodeId(1));
    assert_eq!(window, None, "closed");
}

/// Open it.
fn back(ui: &mut HeadlessUi) {
    use crate::components::shell::tags::SIDEBAR_SHOW;
    // Not one in the closed sidebar.
    let button = |id: &&_| ui.core().polish_tag(**id) == Some(SIDEBAR_SHOW) && !ui.is_hidden(**id);
    let id = *ui.widgets.keys().find(button).expect("the button");
    ui.click_id(id);
    ui.flush();
    let window = ui.core().inner.borrow().tree.window_of(NodeId(1));
    assert_eq!(window, Some(WindowId(1)), "open");
}

/// Two values other than the one [`filled`] gives each prop of `spec` that
/// an app changes to show something else.
fn changes(spec: &CompositeSpec) -> Vec<(String, [Op; 2])> {
    let mut all = Vec::new();
    for p in spec.props {
        let values = match (p.name, p.ty) {
            (_, PropType::Bool) => [Value::Bool(true), Value::Bool(false)],
            ("icon", _) => [text("add"), text("settings")],
            ("url" | "autosave" | "selectedKey" | "selected", _) => continue,
            (_, PropType::Text | PropType::OptText) if !p.stream => [text("One"), text("Two")],
            (_, PropType::TextList) => {
                [&["A", "C"][..], &["D"]].map(|l| Value::List(l.iter().map(|t| text(t)).collect()))
            }
            ("items", PropType::Records(fields)) => {
                let named = |n: &str| fields.iter().any(|f| f.name == n);
                let record = |t: &str| {
                    let known = ["key", "title"].into_iter().filter(|n| named(n));
                    Value::Record(known.map(|n| (n.to_string(), text(t))).collect())
                };
                [&["one"][..], &["one", "two"]]
                    .map(|l| Value::List(l.iter().map(|t| record(t)).collect()))
            }
            _ => continue,
        };
        all.push((p.name.into(), values.map(|v| prop(1, p.name, v))));
    }
    all
}

/// Changed while it was away, or with it in the window all the time: the
/// same. Twice, as the first change is all a host that forgets what it
/// follows would hear.
fn away_or_not(at: &str, ops: &[Op], [one, two]: &[Vec<Op>; 2], wrong: &mut Vec<String>) {
    let mut there = placed(ops.to_vec());
    let mut gone = placed(ops.to_vec());
    away(&mut gone);
    back(&mut gone);
    if shown(&there) != shown(&gone) {
        wrong.push(format!("{at}: not as it was"));
    }
    away(&mut gone);
    for ui in [&mut there, &mut gone] {
        apply(ui, one);
        apply(ui, two);
    }
    back(&mut gone);
    if shown(&there) != shown(&gone) {
        wrong.push(format!("{at}: not what it is now"));
        return;
    }
    for ops in [one, two] {
        for ui in [&mut there, &mut gone] {
            apply(ui, ops);
        }
        if shown(&there) != shown(&gone) {
            wrong.push(format!("{at}: does not follow"));
        }
    }
}

#[test]
fn every_kind_shows_what_changed_while_it_was_in_no_window() {
    let (mut wrong, mut checked) = (Vec::new(), 0);
    for theme in [ThemeSpec::System, kit_spec()] {
        for spec in registry() {
            let mut ops = vec![app_theme(theme.clone())];
            ops.extend(filled(spec));
            for (name, [one, two]) in changes(spec) {
                let at = format!("{}.{name}, {}", spec.name, tier(&theme));
                away_or_not(&at, &ops, &[vec![one], vec![two]], &mut wrong);
                checked += 1;
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked}: {wrong:#?}", wrong.len());
    assert!(checked > 200, "{checked}");
}

/// The theme is what the hosts further in follow by themselves. The node's
/// own: another theme of the app closes the sidebar.
#[test]
fn every_kind_takes_the_theme_of_the_time_it_was_in_no_window() {
    let mut wrong = Vec::new();
    let theme = |theme: &ThemeSpec| {
        vec![Op::SetTheme {
            target: ThemeTarget::Node(NodeId(1)),
            theme: theme.clone(),
        }]
    };
    let [kit, system] = [kit_spec(), ThemeSpec::System];
    for (first, then) in [(&kit, &system), (&system, &kit)] {
        for spec in registry() {
            let ops = [filled(spec), theme(first)].concat();
            let at = format!("{} from {}", spec.name, tier(first));
            for steps in [[theme(then), theme(first)], [theme(first), theme(then)]] {
                away_or_not(&at, &ops, &steps, &mut wrong);
            }
        }
    }
    assert!(wrong.is_empty(), "{}: {wrong:#?}", wrong.len());
}

/// Rows edited one by one, not written anew.
#[test]
fn rows_edited_in_no_window_are_there_when_it_is_shown_again() {
    let mut wrong = Vec::new();
    for kind in ["List", "Table"] {
        let row = |title: &str| {
            let shown = match kind {
                "Table" => ("cells", Value::List(vec![text(title)])),
                _ => ("title", text(title)),
            };
            let fields = [("key", text(title)), shown];
            Value::Record(fields.map(|(n, v)| (n.to_string(), v)).into())
        };
        let splice = |at: i64, remove: i64, title: &str| {
            let fields = [
                ("at", Value::Int(at)),
                ("remove", Value::Int(remove)),
                ("insert", Value::List(vec![row(title)])),
            ];
            let edit = Value::Record(fields.map(|(n, v)| (n.to_string(), v)).into());
            prop(1, "rows", Value::List(vec![edit]))
        };
        for build_rows in ["All", "Visible"] {
            let mut ops = vec![
                create(1, kind),
                prop(1, "buildRows", text(build_rows)),
                prop(1, "selection", text("Multiple")),
            ];
            if kind == "Table" {
                let column = [("key", text("name")), ("title", text("Name"))];
                let column = Value::Record(column.map(|(n, v)| (n.to_string(), v)).into());
                ops.push(prop(1, "columns", Value::List(vec![column])));
            }
            ops.push(prop(1, "items", Value::List(vec![row("a"), row("b")])));
            let edited = [vec![splice(0, 1, "c")], vec![splice(1, 0, "d")]];
            let selected =
                ["b", "a"].map(|key| vec![prop(1, "selected", Value::List(vec![text(key)]))]);
            let selected_too = [vec![splice(0, 1, "c")], selected[0].clone()];
            let themed = [kit_spec(), ThemeSpec::System].map(|theme| {
                let target = ThemeTarget::Node(NodeId(1));
                vec![Op::SetTheme { target, theme }]
            });
            let all = [
                ("edited", edited),
                ("selected", selected),
                ("edited and selected", selected_too),
                ("themed", themed),
            ];
            for (what, steps) in all {
                let at = format!("{kind}, {build_rows}, {what}");
                away_or_not(&at, &ops, &steps, &mut wrong);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Appliance's: the list of a sidebar that is closed, opened again.
#[test]
fn a_closed_sidebar_shows_what_changed_when_it_opens_again() {
    use crate::components::content::tags::LIST_ROW;
    let mut ui = placed(vec![create(1, "Sidebar"), prop(1, "items", rows())]);
    let titles = |ui: &HeadlessUi| -> Vec<String> {
        let row = |id| ui.core().polish_tag(id) == Some(LIST_ROW) && !ui.is_hidden(id);
        let mut all: Vec<_> = ui.widgets.iter().filter(|(id, _)| row(**id)).collect();
        all.sort_by_key(|(id, _)| ui.absolute_frame(**id).y as i64);
        let names = all.iter().filter_map(|(_, w)| w.a11y_label.clone());
        names.collect()
    };
    let set = |ui: &mut HeadlessUi, names: &[&str]| {
        let rows = names.iter().map(|name| row(name, name)).collect();
        apply(ui, &[prop(1, "items", Value::List(rows))]);
    };
    assert_eq!(titles(&ui), ["Alpha", "Beta"]);
    away(&mut ui);
    assert!(titles(&ui).is_empty(), "closed");
    set(&mut ui, &["One"]);
    set(&mut ui, &["One", "Two"]);
    back(&mut ui);
    assert_eq!(titles(&ui), ["One", "Two"]);
    set(&mut ui, &["Three"]);
    assert_eq!(titles(&ui), ["Three"]);
}

/// The widgets that have something to hear their events or to watch their
/// frame: a component that owns them, handlers, a frame observer.
fn heard(ui: &HeadlessUi) -> [Vec<crate::protocol::WidgetId>; 3] {
    let inner = ui.core().inner.borrow();
    let mut all = [
        inner.owners.owned().collect(),
        inner.handlers.keys().copied().collect(),
        inner.tree.frame_observers.keys().copied().collect(),
    ];
    all.iter_mut().for_each(|ids: &mut Vec<_>| ids.sort());
    all
}

/// The widget a node had before it was in no window is gone for good:
/// nothing hears an event for it, and each closing leaves nothing behind.
#[test]
fn a_widget_that_is_gone_has_nothing_that_hears_it() {
    use crate::protocol::{Event, RowQuery};
    let (mut wrong, mut with_owner, mut with_handlers) = (Vec::new(), Vec::new(), Vec::new());
    for spec in registry() {
        let mut ops = filled(spec);
        if spec.props.iter().any(|p| p.name == "buildRows") {
            // A native table.
            ops.push(prop(1, "buildRows", text("Visible")));
        }
        if spec.name == "Table" {
            let column = [("key", text("name")), ("title", text("Name"))];
            let column = Value::Record(column.map(|(n, v)| (n.to_string(), v)).into());
            ops.push(prop(1, "columns", Value::List(vec![column])));
        }
        let mut ui = placed(ops);
        let first = heard(&ui).map(|ids| ids.len());
        if first[0] > 0 {
            with_owner.push(spec.name);
        }
        for _ in 0..3 {
            let [owned, handled, _] = heard(&ui);
            away(&mut ui);
            if handled != heard(&ui)[1] {
                with_handlers.push(spec.name);
            }
            back(&mut ui);
            let now = heard(&ui);
            for id in now.iter().flatten() {
                if !ui.widgets.contains_key(id) {
                    wrong.push(format!(
                        "{}: something hears {id}, which is gone",
                        spec.name
                    ));
                }
            }
            if now.map(|ids| ids.len()) != first {
                wrong.push(format!("{}: not as many as at first", spec.name));
            }
            for id in owned {
                let (text, after) = ("title".to_string(), None);
                let (request, query) = (7, RowQuery::Name { text, after });
                let event = Event::LocateRow { id, request, query };
                let said = ui.core().handle_event(event);
                if !ui.widgets.contains_key(&id) && !said.is_empty() {
                    wrong.push(format!("{}: {id} is gone, and says {said:?}", spec.name));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    for kind in ["List", "Table", "CellGrid"] {
        assert!(
            with_owner.contains(&kind),
            "{kind} is not in {with_owner:?}"
        );
    }
    // Its rows are drawn, so it has no native table.
    let sidebar = with_handlers.contains(&"Sidebar");
    assert!(sidebar, "Sidebar is not in {with_handlers:?}");
}
