//! Keys (`View::key`, `Field::key`, `Grid::keyed_row`): which widget goes
//! with which view when a list is built again (W6-Q).

mod common;
use aluminium_core::components::content::{Field, Form, Section};
use aluminium_core::components::layout::Grid;
use aluminium_core::{Prop, WidgetId};
use common::*;

/// What is in the lists of a case, in order: a key, if there is one, and
/// what the input there is called.
type Rows = &'static [(Option<&'static str>, &'static str)];

/// A container of such a list, by name.
type List = (&'static str, fn(Rows) -> View);

/// The containers a key works in.
fn lists() -> Vec<List> {
    fn input(name: &str) -> TextInput {
        TextInput::new().test_id(name.to_string())
    }
    vec![
        ("column", |rows| {
            let children = rows.iter().map(|(key, name)| match key {
                Some(key) => input(name).key(*key),
                None => input(name).into(),
            });
            Column::new().children(children).into()
        }),
        ("grid", |rows| {
            let grid = rows.iter().fold(Grid::new(), |grid, (key, name)| {
                let cells: [View; 2] = [Text::new("1").into(), input(name).into()];
                match key {
                    Some(key) => grid.keyed_row(*key, cells),
                    None => grid.row(cells),
                }
            });
            grid.into()
        }),
        ("form", |rows| {
            let section = rows
                .iter()
                .fold(Section::untitled(), |section, (key, name)| {
                    // One label for all: only a key tells the rows apart.
                    let field = Field::new("Name", move || input(name));
                    section.field(match key {
                        Some(key) => field.key(*key),
                        None => field,
                    })
                });
            Form::new().section(section).into()
        }),
        ("sections", |rows| {
            let form = rows.iter().fold(Form::new(), |form, (key, name)| {
                let section = Section::new("Address");
                let section = match key {
                    Some(key) => section.key(*key),
                    None => section,
                };
                form.section(section.field(Field::new("Name", move || input(name))))
            });
            form.into()
        }),
    ]
}

/// Show `before`, type into its input `held` and compose there, then show
/// `after`: the input called `now` is that widget still, untouched, and the
/// others are not it.
fn holds(before: Rows, held: &str, after: Rows, now: Option<&str>) {
    for (list, build) in lists() {
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let to = slot.clone();
        let mut ui = app(move || {
            let rows = signal(before);
            to.set(Some(rows));
            Dyn::new(move || build(rows.get())).into()
        });
        ui.flush();
        let widget = ui.find_by_test_id(held).expect("the input");
        ui.focus(widget);
        ui.type_text(widget, "draft");
        ui.compose_text(widget, "draft\u{3042}");
        slot.get().unwrap().set(after);
        let batch = ui.core().flush();
        let wrote = batch
            .iter()
            .any(|m| matches!(m, Mutation::SetProp { id, prop: Prop::Text(_) } if *id == widget));
        ui.apply_mutations(batch);
        let what = format!("{list}: {before:?} to {after:?}");
        let found: Vec<Option<WidgetId>> = after
            .iter()
            .map(|(_, name)| ui.find_by_test_id(name))
            .collect();
        assert!(found.iter().all(Option::is_some), "{what}: {found:?}");
        for ((_, name), id) in after.iter().zip(found) {
            let same = Some(*name) == now;
            assert_eq!(id == Some(widget), same, "{what}: {name}");
        }
        if now.is_some() {
            assert!(!wrote, "{what}: the text was written");
            assert_eq!(ui.focused(), Some(widget), "{what}");
            let shown = ui.widget(widget);
            assert_eq!(shown.text, "draft\u{3042}", "{what}");
            assert!(shown.composing, "{what}");
        }
    }
}

const A: (Option<&str>, &str) = (Some("a"), "one");
const B: (Option<&str>, &str) = (Some("b"), "two");
const C: (Option<&str>, &str) = (Some("c"), "three");

#[test]
fn a_keyed_row_is_inserted_before() {
    holds(&[A, B], "one", &[C, A, B], Some("one"));
    holds(&[A, B], "two", &[A, C, B], Some("two"));
}

#[test]
fn a_keyed_row_is_removed() {
    holds(&[C, A, B], "one", &[A, B], Some("one"));
    // The one the user was in: nothing else takes its widget.
    holds(&[A, B, C], "two", &[A, C], None);
}

#[test]
fn keyed_rows_change_places() {
    holds(&[A, B, C], "one", &[C, B, A], Some("one"));
    holds(&[A, B, C], "two", &[C, B, A], Some("two"));
    holds(&[A, B, C], "three", &[C, A, B], Some("three"));
}

#[test]
fn a_key_twice_goes_by_order() {
    const FIRST: (Option<&str>, &str) = (Some("a"), "first");
    const SECOND: (Option<&str>, &str) = (Some("a"), "second");
    const THIRD: (Option<&str>, &str) = (Some("a"), "third");
    holds(
        &[FIRST, SECOND, B],
        "second",
        &[B, FIRST, SECOND],
        Some("second"),
    );
    holds(
        &[FIRST, B],
        "first",
        &[FIRST, SECOND, THIRD, B],
        Some("first"),
    );
}

#[test]
fn a_key_on_some_only() {
    const PLAIN: (Option<&str>, &str) = (None, "plain");
    const OTHER: (Option<&str>, &str) = (None, "other");
    holds(&[PLAIN, A, OTHER], "one", &[A, PLAIN, OTHER], Some("one"));
    holds(&[PLAIN, A], "plain", &[B, PLAIN, A], Some("plain"));
    // Neither takes the other's widget.
    holds(&[A], "one", &[PLAIN], None);
    holds(&[PLAIN], "plain", &[A], None);
}

#[test]
fn a_new_key_on_the_only_view_starts_over() {
    let build = |key: u32| TextInput::new().test_id("only").key(key);
    let slot = std::rc::Rc::new(std::cell::Cell::new(None));
    let to = slot.clone();
    let mut ui = app(move || {
        let key = signal(1);
        to.set(Some(key));
        Dyn::new(move || build(key.get())).into()
    });
    ui.flush();
    let input = ui.find_by_test_id("only").unwrap();
    slot.get().unwrap().set(1);
    ui.flush();
    assert_eq!(ui.find_by_test_id("only"), Some(input));
    slot.get().unwrap().set(2);
    ui.flush();
    assert_ne!(ui.find_by_test_id("only"), Some(input));
}

/// Two labels swap while the fields stay: the label wins, and a key settles
/// it the other way.
#[test]
fn labels_that_swap() {
    for (keyed, moves) in [(false, true), (true, false)] {
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let to = slot.clone();
        let mut ui = app(move || {
            let swapped = signal(false);
            to.set(Some(swapped));
            Dyn::new(move || {
                let mut labels = ["From", "To"];
                if swapped.get() {
                    labels.reverse();
                }
                let fields = labels.into_iter().zip(["first", "second"]);
                let section = fields.fold(Section::untitled(), |section, (label, id)| {
                    let field = Field::new(label, move || TextInput::new().test_id(id));
                    section.field(match keyed {
                        true => field.key(id),
                        false => field,
                    })
                });
                Form::new().section(section).into()
            })
            .into()
        });
        ui.flush();
        let first = ui.find_by_test_id("first");
        slot.get().unwrap().set(true);
        ui.flush();
        let now = ui.find_by_test_id(if moves { "second" } else { "first" });
        assert_eq!(now, first, "keyed: {keyed}");
    }
}

/// A keyed list that is built again by what it is in, with other items at
/// the same time, goes on from the keys it had.
#[test]
fn a_keyed_list_keeps_its_rows_when_it_is_built_again() {
    fn row(name: &&'static str) -> View {
        TextInput::new().test_id(name.to_string()).into()
    }
    type Build = fn(Vec<&'static str>) -> View;
    let lists: [(&str, Build); 2] = [
        ("list_keyed", |names| {
            list_keyed(move || names.clone(), |name| *name, |_, name| row(name))
        }),
        ("list_keyed_with", |names| {
            let name = |name: Memo<&'static str>| row(&name.get_untracked());
            list_keyed_with(move || names.clone(), |name| *name, name)
        }),
    ];
    for (what, list) in lists {
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let to = slot.clone();
        let mut ui = app(move || {
            let names = signal(vec!["a", "kept", "b"]);
            to.set(Some(names));
            Dyn::new(move || list(names.get())).into()
        });
        let names: Signal<Vec<&'static str>> = slot.get().expect("built");
        let kept = ui.find_by_test_id("kept").expect("the field");
        ui.focus(kept);
        ui.type_text(kept, "draft");
        for now in [vec!["kept", "b"], vec!["new", "b", "kept"]] {
            names.set(now.clone());
            ui.flush();
            assert_eq!(ui.find_by_test_id("kept"), Some(kept), "{what}, {now:?}");
            assert_eq!(ui.focused(), Some(kept), "{what}, {now:?}");
            assert_eq!(ui.widget(kept).text, "draft", "{what}, {now:?}");
        }
        // Rows of which none is left give their widgets to no other.
        names.set(vec!["other"]);
        ui.flush();
        let other = ui.find_by_test_id("other").expect("a row");
        assert_ne!(other, kept, "{what}");
        assert_eq!(ui.widget(other).text, "", "{what}");
    }
}
