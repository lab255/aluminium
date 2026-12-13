//! Typing into a keyed list's row must not cost the list its key memory:
//! the next change to the items patches the rows it keeps (reported by
//! WS-10B2).

use crate::headless::HeadlessUi;
use crate::prelude::*;
use crate::protocol::WidgetId;

type Items = Signal<Vec<&'static str>>;

fn keyed(items: Items) -> View {
    Column::new()
        .child(list_keyed(
            move || items.get(),
            |a: &&'static str| *a,
            |_, a: &&'static str| TextInput::new().test_id(format!("row.{a}")).into(),
        ))
        .into()
}

fn keyed_with(items: Items) -> View {
    Column::new()
        .child(list_keyed_with(
            move || items.get(),
            |a: &&'static str| *a,
            |row: Memo<&'static str>| {
                let a = row.get_untracked();
                TextInput::new().test_id(format!("row.{a}")).into()
            },
        ))
        .into()
}

/// The row `a`'s widget, text and whether it has focus.
fn row(ui: &HeadlessUi, a: &str) -> Option<(WidgetId, String, bool)> {
    let id = ui.find_by_test_id(&format!("row.{a}"))?;
    Some((id, ui.widget(id).text.clone(), ui.focused() == Some(id)))
}

/// Type into row `b`, then change the items with `change`: `b` (if still
/// there) and `a` keep their widgets and text, and `b` keeps focus.
fn types_then_changes(list: fn(Items) -> View, change: Vec<&'static str>, name: &str) {
    let items = signal(vec!["a", "b"]);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("keyed", move || list(items))));
    ui.flush();
    let a = ui.find_by_test_id("row.a").expect("row a");
    let b = ui.find_by_test_id("row.b").expect("row b");
    ui.focus(b);
    ui.type_text(b, "t");
    ui.flush();
    assert_eq!(row(&ui, "b"), Some((b, "t".into(), true)), "{name}: typed");

    let keeps_b = change.contains(&"b");
    items.set(change);
    ui.flush();
    assert_eq!(
        row(&ui, "a"),
        Some((a, String::new(), false)),
        "{name}: row a"
    );
    if keeps_b {
        assert_eq!(
            row(&ui, "b"),
            Some((b, "t".into(), true)),
            "{name}: row b keeps its widget, text and focus"
        );
    } else {
        assert_eq!(row(&ui, "b"), None, "{name}: row b removed");
    }
}

#[test]
fn typing_in_a_keyed_row_keeps_every_row_through_the_next_change() {
    for (list, kind) in [
        (keyed as fn(Items) -> View, "list_keyed"),
        (keyed_with, "list_keyed_with"),
    ] {
        types_then_changes(list, vec!["a", "b", "c"], &format!("{kind}: insert after"));
        types_then_changes(list, vec!["c", "a", "b"], &format!("{kind}: insert before"));
        types_then_changes(list, vec!["b", "a"], &format!("{kind}: reorder"));
        types_then_changes(list, vec!["a"], &format!("{kind}: remove the typed row"));
        // Removing another row: `a` goes, `b` stays.
        let items = signal(vec!["a", "b"]);
        let mut ui = HeadlessUi::new(App::new().window(Window::new("keyed", move || list(items))));
        ui.flush();
        let b = ui.find_by_test_id("row.b").expect("row b");
        ui.focus(b);
        ui.type_text(b, "t");
        ui.flush();
        items.set(vec!["b"]);
        ui.flush();
        assert_eq!(
            row(&ui, "b"),
            Some((b, "t".into(), true)),
            "{kind}: remove another row"
        );
        assert_eq!(row(&ui, "a"), None, "{kind}: row a removed");
    }
}

/// The other side of the rule: text a build set is the build's, so a
/// reused input whose new build no longer sets it is remounted rather than
/// left showing stale text.
#[test]
fn an_input_whose_build_stops_setting_its_text_is_remounted() {
    let controlled = signal(true);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("keyed", move || {
        Dyn::new(move || {
            let input = TextInput::new().test_id("input");
            if controlled.get() {
                input.text(|| "set by the app".to_string()).into()
            } else {
                input.into()
            }
        })
        .into()
    })));
    ui.flush();
    let before = ui.find_by_test_id("input").expect("the input");
    assert_eq!(ui.widget(before).text, "set by the app");
    controlled.set(false);
    ui.flush();
    let after = ui.find_by_test_id("input").expect("the input");
    assert_ne!(after, before, "remounted");
    assert_eq!(ui.widget(after).text, "");
}
