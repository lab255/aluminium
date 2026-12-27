//! Keys (`View::key`, `Field::key`, `Grid::keyed_row`): which widget goes
//! with which view when a list is built again (W6-Q).

mod common;
use aluminium_core::components::content::{Field, Form, Group, LabeledContent, Section};
use aluminium_core::components::layout::{ControlSizeScope, Grid, HStack, Inset, Page, VStack};
use aluminium_core::theme::ThemeScope;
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
        ("scopes that build later", |rows| {
            let children = rows.iter().map(|(key, name)| {
                let build = move || match key {
                    Some(key) => input(name).key(*key),
                    None => input(name).into(),
                };
                View::from(ThemeScope::modify_with(|_| {}, build))
            });
            Column::new().children(children).into()
        }),
        ("scopes in scopes", |rows| {
            let children = rows.iter().map(|(key, name)| {
                let build = move || match key {
                    Some(key) => input(name).key(*key),
                    None => input(name).into(),
                };
                let sized = move || ControlSizeScope::new_with(ControlSize::Small, build);
                View::from(ThemeScope::modify_with(|_| {}, sized))
            });
            Column::new().children(children).into()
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
        ui.select_text(widget, 3..3);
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
            assert_eq!(shown.text_selection, 3..3, "{what}");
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

/// Whatever is around one view: the view, by its key.
type Around = (
    &'static str,
    fn(fn(Option<u32>) -> View, Option<u32>) -> View,
);

/// Everything that shows one view as it is.
fn around_one_view() -> Vec<Around> {
    vec![
        ("nothing", |view, key| view(key)),
        ("a Dyn", |view, key| Dyn::new(move || view(key)).into()),
        ("show", |view, key| show(|| true, move || view(key))),
        ("a theme", |view, key| {
            ThemeScope::modify(|_| {}, view(key)).into()
        }),
        ("a theme that builds it", |view, key| {
            ThemeScope::modify_with(|_| {}, move || view(key)).into()
        }),
        ("a control size", |view, key| {
            ControlSizeScope::new(ControlSize::Small, view(key)).into()
        }),
        ("a control size that builds it", |view, key| {
            ControlSizeScope::new_with(ControlSize::Small, move || view(key)).into()
        }),
        ("scopes in each other", |view, key| {
            let sized = move || ControlSizeScope::new_with(ControlSize::Small, move || view(key));
            ThemeScope::modify_with(|_| {}, sized).into()
        }),
        ("a scope with a key", |view, key| {
            ThemeScope::modify_with(|_| {}, move || view(key)).key("around")
        }),
        ("a scope with the key of its view", |view, key| {
            ThemeScope::modify_with(|_| {}, move || view(key)).key(1)
        }),
        ("a column", |view, key| {
            Column::new().child(view(key)).into()
        }),
        ("a surface", |view, key| {
            Surface::new().child(view(key)).into()
        }),
        ("a scroll view", |view, key| Scroll::new(view(key)).into()),
        ("a pane", |view, key| {
            let panes = SplitView::new().pane(Pane::new(Text::new("beside")));
            panes.pane(Pane::new(view(key))).into()
        }),
        ("a page", |view, key| Page::new().child(view(key)).into()),
        ("an inset", |view, key| Inset::new(view(key)).into()),
        ("a stack", |view, key| HStack::new().child(view(key)).into()),
        ("a stack with a control size", |view, key| {
            let stack = VStack::new().control_size(ControlSize::Small);
            stack.child(view(key)).into()
        }),
        ("a group", |view, key| {
            Group::untitled().child(view(key)).into()
        }),
        ("a group with a title", |view, key| {
            Group::new("Account").child(view(key)).into()
        }),
        ("a grid cell", |view, key| {
            Grid::new().row([view(key)]).into()
        }),
        ("a field", |view, key| {
            Field::new("Name", move || view(key)).into()
        }),
        ("a field in a form", |view, key| {
            let field = Field::new("Name", move || view(key));
            Form::new().section(Section::untitled().field(field)).into()
        }),
        ("labelled content", |view, key| {
            LabeledContent::new("Name", move || view(key)).into()
        }),
        ("content in a form", |view, key| {
            let content = LabeledContent::new("Name", move || view(key));
            Form::new()
                .section(Section::untitled().content(content))
                .into()
        }),
    ]
}

/// A view that is all there is in what is around it keeps its widget while
/// its key stays, and starts over with another, or with none.
#[test]
fn a_key_holds_in_whatever_is_around_the_view() {
    fn input(key: Option<u32>) -> View {
        let input = TextInput::new().test_id("only");
        match key {
            Some(key) => input.key(key),
            None => input.into(),
        }
    }
    // Not the control itself, but a view of the app's that shows it.
    fn themed(key: Option<u32>) -> View {
        let input = || TextInput::new().test_id("only");
        let view = ThemeScope::modify_with(|_| {}, input);
        match key {
            Some(key) => view.key(key),
            None => view.into(),
        }
    }
    for (view_is, view) in [("a field", input as fn(_) -> _), ("a scope", themed)] {
        for (what, around) in around_one_view() {
            let what = format!("{view_is} in {what}");
            let slot = std::rc::Rc::new(std::cell::Cell::new(None));
            let to = slot.clone();
            let mut ui = app(move || {
                let shown = signal((Some(0), 0));
                to.set(Some(shown));
                Dyn::new(move || around(view, shown.get().0)).into()
            });
            ui.flush();
            let shown: Signal<(Option<u32>, u32)> = slot.get().expect("built");
            let mut at = ui.find_by_test_id("only").expect("the field");
            let mut before = Some(0);
            let keys = [Some(0), Some(1), Some(1), None, None, Some(1), Some(0)];
            for (turn, key) in (1..).zip(keys) {
                ui.type_text(at, "secret");
                shown.set((key, turn));
                ui.flush();
                let now = ui.find_by_test_id("only").expect("the field");
                let change = format!("{what}: {before:?} to {key:?}");
                assert_eq!(now == at, key == before, "{change}");
                let kept = ui.widget(now).text == "secret";
                assert_eq!(kept, key == before, "{change}");
                (at, before) = (now, key);
            }
        }
    }
}

/// Rows whose keys are of another type are other rows: none takes over a
/// widget, by its place either.
#[test]
fn keys_of_another_type_match_nothing() {
    fn row<K>(_: usize, _: &K) -> View {
        TextInput::new().test_id("row").into()
    }
    fn memo_row<K>(_: Memo<K>) -> View {
        TextInput::new().test_id("row").into()
    }
    type Build = fn() -> View;
    let lists: [(&str, Build); 5] = [
        ("numbers", || list_keyed(|| vec![1], |key| *key, row)),
        ("texts", || list_keyed(|| vec!["NEW"], |key| *key, row)),
        ("wide numbers", || {
            list_keyed(|| vec![1_u64], |key| *key, row)
        }),
        ("numbers of memos", || {
            list_keyed_with(|| vec![1], |key| *key, memo_row)
        }),
        ("texts of memos", || {
            list_keyed_with(|| vec!["NEW"], |key| *key, memo_row)
        }),
    ];
    for (from, _) in lists.iter().enumerate() {
        for (to, _) in lists.iter().enumerate() {
            let slot = std::rc::Rc::new(std::cell::Cell::new(None));
            let out = slot.clone();
            let mut ui = app(move || {
                let at = signal((from, 0));
                out.set(Some(at));
                Dyn::new(move || lists[at.get().0].1()).into()
            });
            ui.flush();
            let before = ui.find_by_test_id("row").expect("a row");
            ui.type_text(before, "secret");
            slot.get().expect("built").set((to, 1));
            ui.flush();
            let now = ui.find_by_test_id("row").expect("a row");
            let what = format!("{} to {}", lists[from].0, lists[to].0);
            assert_eq!(now == before, from == to, "{what}");
            let kept = ui.widget(now).text == "secret";
            assert_eq!(kept, from == to, "{what}");
        }
    }
}
