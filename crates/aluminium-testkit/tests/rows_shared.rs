//! Shared behaviour of the two lists (`WAVE6.md` §3.9): each case runs on
//! the composed `List` and on the same list with `BuildRows::Visible` (a
//! native table over the rows core), through the logical-row operations
//! only: rows are named by key, never by widget.

use aluminium_core::components::content::BuildRows;
use aluminium_core::components::{List, ListRow};
use aluminium_core::{
    signal, App, Column, Key, Menu, MenuItem, Modifiers, Signal, Text, Window, WindowId,
};
use aluminium_testkit::logical_rows::RowState;
use aluminium_testkit::scenario::{run, Locator, Scenario, Step};
use aluminium_testkit::HeadlessTarget;

const WINDOW: WindowId = WindowId(1);
const BOTH: [Option<BuildRows>; 2] = [None, Some(BuildRows::Visible)];

const GREEK: [&str; 6] = ["Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta"];

/// A list of `items` labelled "Greek", "Delta" disabled, with the rows
/// activated shown in a text below it ("activated: Beta").
fn greek(
    build: Option<BuildRows>,
    items: Vec<&'static str>,
    multiple: bool,
) -> impl Fn() -> App + 'static {
    move || {
        let items = items.clone();
        App::new().window(
            Window::new("Rows", move || {
                let items = items.clone();
                let activated: Signal<String> = signal(String::new());
                let mut list = List::new(
                    move || items.clone(),
                    |k: &&'static str| *k,
                    |k: &&'static str| ListRow::new(*k).test_id(*k).disabled(*k == "Delta"),
                )
                .label("Greek")
                .on_activate(move |keys: Vec<&'static str>| {
                    activated.set(format!("activated: {}", keys.join(", ")))
                })
                .context_menu(|keys: Vec<&'static str>| {
                    Menu::new("").item(MenuItem::new(format!("Act on {}", keys.join(", ")), || {}))
                })
                .empty(|| Text::new("No letters"));
                list = match multiple {
                    true => list.multi_selection(signal(Vec::new())),
                    false => list.selection(signal(None)),
                };
                if let Some(build) = build {
                    list = list.build_rows(build);
                }
                Column::new()
                    .child(list)
                    .child(Text::dynamic(move || activated.get()))
                    .into()
            })
            .size(300.0, 400.0),
        )
    }
}

fn list() -> Locator {
    Locator::Label("Greek".into())
}

fn click(key: &str, modifiers: Modifiers) -> Step {
    Step::ClickRow {
        list: list(),
        key: key.into(),
        modifiers,
    }
}

fn state(key: &str, state: RowState) -> Step {
    Step::ExpectRowState {
        list: list(),
        key: key.into(),
        state,
    }
}

fn key(key: Key, modifiers: Modifiers) -> Step {
    Step::Key {
        window: WINDOW,
        key,
        modifiers,
    }
}

fn selected(only: &[&str]) -> Vec<Step> {
    GREEK
        .iter()
        .map(|k| {
            let s = match (*k == "Delta", only.contains(k)) {
                (true, _) => RowState::DISABLED,
                (false, true) => RowState::SELECTED,
                (false, false) => RowState::UNSELECTED,
            };
            state(k, s)
        })
        .collect()
}

fn shown(text: &str) -> Step {
    Step::ExpectShown(text.into())
}

/// Run `steps` on both lists, each built by `app`.
fn on_both(name: &str, app: impl Fn(Option<BuildRows>) -> Box<dyn Fn() -> App>, steps: Vec<Step>) {
    for build in BOTH {
        let make = app(build);
        let mut target = HeadlessTarget::new(make());
        let mut s = Scenario::new(name, make);
        s.steps = steps.clone();
        if let Err(e) = run(&s, &mut target) {
            panic!("{name} with {build:?}: {e}");
        }
    }
}

fn all_greek(multiple: bool) -> impl Fn(Option<BuildRows>) -> Box<dyn Fn() -> App> {
    move |build| Box::new(greek(build, GREEK.to_vec(), multiple))
}

#[test]
fn clicks_select_extend_and_toggle_the_same_on_both_lists() {
    let mut steps = vec![Step::ExpectRowsInView {
        list: list(),
        keys: GREEK.map(String::from).to_vec(),
    }];
    steps.push(click("Alpha", Modifiers::NONE));
    steps.extend(selected(&["Alpha"]));
    // Shift-click extends from the anchor, over the disabled row.
    steps.push(click("Epsilon", Modifiers::SHIFT));
    steps.extend(selected(&["Alpha", "Beta", "Gamma", "Epsilon"]));
    // From the anchor, not the last click.
    steps.push(click("Beta", Modifiers::SHIFT));
    steps.extend(selected(&["Alpha", "Beta"]));
    steps.push(click("Gamma", Modifiers::PRIMARY));
    steps.extend(selected(&["Alpha", "Beta", "Gamma"]));
    steps.push(click("Alpha", Modifiers::PRIMARY));
    steps.extend(selected(&["Beta", "Gamma"]));
    // A click on a disabled row takes nothing.
    steps.push(click("Delta", Modifiers::NONE));
    steps.extend(selected(&["Beta", "Gamma"]));
    on_both("rows-shared-clicks", all_greek(true), steps);
}

#[test]
fn keys_move_the_selection_past_disabled_rows_the_same_on_both_lists() {
    let mut steps = vec![click("Beta", Modifiers::NONE)];
    steps.push(key(Key::ArrowDown, Modifiers::NONE));
    steps.extend(selected(&["Gamma"]));
    steps.push(key(Key::ArrowDown, Modifiers::NONE));
    steps.extend(selected(&["Epsilon"]));
    steps.push(key(Key::ArrowUp, Modifiers::NONE));
    steps.extend(selected(&["Gamma"]));
    steps.push(key(Key::End, Modifiers::NONE));
    steps.extend(selected(&["Zeta"]));
    steps.push(key(Key::Home, Modifiers::NONE));
    steps.extend(selected(&["Alpha"]));
    on_both("rows-shared-keys", all_greek(false), steps);
}

#[test]
fn select_all_leaves_out_disabled_rows_the_same_on_both_lists() {
    let mut steps = vec![click("Alpha", Modifiers::NONE)];
    steps.push(key(Key::Character('a'), Modifiers::PRIMARY));
    steps.extend(selected(&["Alpha", "Beta", "Gamma", "Epsilon", "Zeta"]));
    on_both("rows-shared-select-all", all_greek(true), steps);
}

#[test]
fn return_activates_the_selection_the_same_on_both_lists() {
    let steps = vec![
        click("Gamma", Modifiers::NONE),
        key(Key::Enter, Modifiers::NONE),
        shown("activated: Gamma"),
        click("Alpha", Modifiers::NONE),
        click("Beta", Modifiers::SHIFT),
        key(Key::Enter, Modifiers::NONE),
        shown("activated: Alpha, Beta"),
    ];
    on_both("rows-shared-activation", all_greek(true), steps);
}

#[test]
fn typing_selects_the_next_match_the_same_on_both_lists() {
    let mut steps = vec![click("Alpha", Modifiers::NONE)];
    steps.push(key(Key::Character('g'), Modifiers::NONE));
    steps.extend(selected(&["Gamma"]));
    // A disabled match is passed over.
    steps.push(Step::Wait { ms: 2_000 });
    steps.push(key(Key::Character('d'), Modifiers::NONE));
    steps.extend(selected(&["Gamma"]));
    steps.push(Step::Wait { ms: 2_000 });
    steps.push(key(Key::Character('z'), Modifiers::NONE));
    steps.extend(selected(&["Zeta"]));
    on_both("rows-shared-type-select", all_greek(false), steps);
}

#[test]
fn an_empty_list_shows_its_empty_slot_the_same_on_both_lists() {
    let steps = vec![
        shown("No letters"),
        Step::ExpectRowsInView {
            list: list(),
            keys: Vec::new(),
        },
    ];
    on_both(
        "rows-shared-empty",
        |build| Box::new(greek(build, Vec::new(), false)),
        steps,
    );
}

#[test]
fn a_repeated_letter_steps_through_the_rows_it_starts_the_same_on_both_lists() {
    let g = |k: &str, selected: bool| {
        state(
            k,
            match selected {
                true => RowState::SELECTED,
                false => RowState::UNSELECTED,
            },
        )
    };
    let steps = vec![
        click("Alpha", Modifiers::NONE),
        key(Key::Character('g'), Modifiers::NONE),
        g("Gamma", true),
        key(Key::Character('g'), Modifiers::NONE),
        g("Gimel", true),
        key(Key::Character('g'), Modifiers::NONE),
        g("Golf", true),
        key(Key::Character('g'), Modifiers::NONE),
        g("Gamma", true),
    ];
    on_both(
        "rows-shared-repeated-letter",
        |build| Box::new(greek(build, vec!["Alpha", "Gamma", "Gimel", "Golf"], false)),
        steps,
    );
}

fn menu_on(key: &str) -> [Step; 2] {
    [
        Step::HoldNextContextMenu,
        Step::ContextClickRow {
            list: list(),
            key: key.into(),
        },
    ]
}

fn menu(items: &[&str]) -> Vec<Step> {
    vec![
        Step::ExpectContextMenu {
            window: WINDOW,
            items: items.iter().map(|s| s.to_string()).collect(),
        },
        // Closes the menu held open.
        Step::RespondToNextContextMenu(None),
    ]
}

#[test]
fn a_context_menu_acts_on_the_selection_or_the_row_the_same_on_both_lists() {
    for multiple in [false, true] {
        let mut steps = vec![click("Alpha", Modifiers::NONE)];
        // On a selected row: the selection.
        steps.extend(menu_on("Alpha"));
        steps.extend(menu(&["Act on Alpha"]));
        // On a row outside it: that row, which becomes the selection.
        steps.extend(menu_on("Gamma"));
        steps.extend(menu(&["Act on Gamma"]));
        steps.extend(selected(&["Gamma"]));
        // On a disabled row: no menu, and the selection stays.
        steps.extend(menu_on("Delta"));
        steps.push(Step::ExpectNoContextMenu { window: WINDOW });
        steps.extend(selected(&["Gamma"]));
        if multiple {
            steps.push(click("Beta", Modifiers::PRIMARY));
            steps.extend(menu_on("Beta"));
            steps.extend(menu(&["Act on Beta, Gamma"]));
        }
        on_both(
            &format!("context menu, multiple {multiple}"),
            all_greek(multiple),
            steps,
        );
    }
}

#[test]
fn an_assistive_press_selects_and_activates_the_same_on_both_lists() {
    for multiple in [false, true] {
        let mut steps = vec![click("Alpha", Modifiers::NONE)];
        steps.push(Step::PressRow {
            list: list(),
            key: "Gamma".into(),
        });
        steps.extend(selected(&["Gamma"]));
        steps.push(shown("activated: Gamma"));
        on_both("rows-shared-press", all_greek(multiple), steps);
    }
}
