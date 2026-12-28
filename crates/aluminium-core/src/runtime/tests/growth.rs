//! What a rebuild of a long list looks at goes up with the list, not with
//! its square: over the whole reconciliation, from the scopes that are built
//! to the widgets that are created, moved and destroyed.

use crate::components::layout::ControlSizeScope;
use crate::prelude::*;
use crate::{steps, UiCore};

const FEW: usize = 1_000;
const MANY: usize = 4 * FEW;

/// Which rows there are before a change, or after it.
type Rows = fn(usize) -> Vec<usize>;
/// The list that shows them.
type Show = fn(Signal<Vec<usize>>) -> View;

fn all(n: usize) -> Vec<usize> {
    (0..n).collect()
}

/// Every third row is missing, all over the list.
fn some(n: usize) -> Vec<usize> {
    (0..n).filter(|i| i % 3 != 1).collect()
}

fn others(n: usize) -> Vec<usize> {
    (n..2 * n).collect()
}

fn backwards(n: usize) -> Vec<usize> {
    (0..n).rev().collect()
}

fn in_a_column(rows: Signal<Vec<usize>>, row: fn(usize) -> View) -> View {
    let build = move || {
        Column::new()
            .children(rows.get().into_iter().map(row))
            .into()
    };
    Dyn::new(build).into()
}

fn field(row: usize) -> View {
    View::from(TextInput::new()).key(row as u64)
}

const SHOWN: [(&str, Show); 7] = [
    ("keys", |rows| in_a_column(rows, field)),
    ("rows of two", |rows| {
        in_a_column(rows, |row| {
            let two = Row::new().child(Text::new("")).child(TextInput::new());
            View::from(two).key(row as u64)
        })
    }),
    ("scopes", |rows| {
        in_a_column(rows, |row| {
            ControlSizeScope::new(ControlSize::Small, field(row)).into()
        })
    }),
    ("scopes built late", |rows| {
        in_a_column(rows, |row| {
            let inner = move || ThemeScope::new_with(Theme::system(), move || field(row));
            View::from(ThemeScope::new_with(Theme::system(), inner)).key("all of one key")
        })
    }),
    ("no keys", |rows| {
        in_a_column(rows, |row| match row % 2 {
            0 => TextInput::new().into(),
            _ => Text::new("").into(),
        })
    }),
    ("list_keyed", |rows| {
        list_keyed(
            move || rows.get(),
            |row| *row,
            |_, _| TextInput::new().into(),
        )
    }),
    ("list_keyed_with", |rows| {
        list_keyed_with(move || rows.get(), |row| *row, |_| TextInput::new().into())
    }),
];

/// The steps the change takes for a list of `n`.
fn change(show: Show, before: Rows, after: Rows, n: usize) -> usize {
    let rows = signal(before(n));
    let core = UiCore::new(App::new().window(Window::new("t", move || show(rows))));
    core.init();
    let after = after(n);
    steps::of(|| {
        rows.set(after);
        drop(core.flush());
    })
}

fn grows_with_the_list(name: &str, before: Rows, after: Rows) {
    for (list, show) in SHOWN {
        let few = change(show, before, after, FEW);
        let many = change(show, before, after, MANY);
        // A `list_keyed_with` whose rows are the same has nothing to do.
        let nothing = (name, list) == ("the same", "list_keyed_with") && many == 0;
        let every = few >= FEW / 2 || nothing;
        assert!(every, "{name}, {list}: {few} are not all of them");
        assert!(many <= 5 * few, "{name}, {list}: {few}, then {many}");
    }
}

#[test]
fn a_list_built_again() {
    grows_with_the_list("the same", all, all);
}

#[test]
fn rows_that_go_from_all_over_a_list() {
    grows_with_the_list("removed", all, some);
}

#[test]
fn rows_that_come_all_over_a_list() {
    grows_with_the_list("added", some, all);
}

#[test]
fn a_list_of_other_rows() {
    grows_with_the_list("all others", all, others);
}

#[test]
fn a_list_turned_round() {
    grows_with_the_list("backwards", all, backwards);
}
