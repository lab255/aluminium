//! What assistive technology does with the rows of a composed list
//! (`Prop::AccessibilityActions`).

use super::list::{list_widget, row_widget};
use crate::components::content::{
    BuildRows, Cell, List, ListRow, Selection, SelectionMode, Table, TableColumn,
};
use crate::headless::HeadlessUi;
use crate::protocol::{
    AccessibilityAction as Action, AccessibilityActions as Actions, AccessibilityRange,
    AccessibilityRole, Capabilities, Event, Mutation, PointerEvent, PointerPhase, Prop, RowRef,
    WidgetId, WidgetKind, WindowId,
};
use crate::reactive::{signal, Signal};
use crate::runtime::WindowHandle;
use crate::theme::Theme;
use crate::view::{
    show_modal_overlay, Button, Column, ElementBuilder, OverlayHandle, OverlayPlacement, Surface,
    Text, TextInput, View,
};
use crate::{App, FocusHandle, Window};
use std::cell::RefCell;
use std::rc::Rc;

type Activated = Rc<RefCell<Vec<Vec<u32>>>>;

const ALL: [Action; 4] = [
    Action::Press,
    Action::Select,
    Action::AddToSelection,
    Action::RemoveFromSelection,
];

/// A list, or a table drawn as one, of `items`: 3 is disabled.
fn rows(
    table: bool,
    items: Signal<Vec<u32>>,
    selection: Selection<u32>,
    activated: Option<Activated>,
) -> HeadlessUi {
    let list = move || -> View {
        let activate = activated.clone();
        let activate = activate.map(|to| move |keys| to.borrow_mut().push(keys));
        if table {
            let mut table = Table::new(move || items.get(), |n: &u32| *n)
                .column(TableColumn::new("n", "N", |n: &u32| {
                    Cell::text(n.to_string())
                }))
                .disabled(|n| *n == 3);
            table = match selection {
                Selection::None => table,
                Selection::Single(one) => table.selection(one),
                Selection::Multiple(many) => table.multi_selection(many),
            };
            return match activate {
                Some(f) => table.on_activate(f).into(),
                None => table.into(),
            };
        }
        let row = |n: &u32| ListRow::new(n.to_string()).disabled(*n == 3);
        let mut list = List::new(move || items.get(), |n| *n, row).build_rows(BuildRows::All);
        list = match selection {
            Selection::None => list,
            Selection::Single(one) => list.selection(one),
            Selection::Multiple(many) => list.multi_selection(many),
        };
        match activate {
            Some(f) => list.on_activate(f).into(),
            None => list.into(),
        }
    };
    let view = move || {
        let cover = Button::new("Cover").on_click(|| {
            let over = || Text::new("Over").into();
            SHOWN.set(Some(show_modal_overlay(OverlayPlacement::Center, over)));
        });
        View::from(Column::new().child(cover).child(list()))
    };
    let app = App::new().window(Window::new("t", view).size(400.0, 600.0));
    let capabilities = Capabilities {
        tables: false,
        ..crate::headless::headless_capabilities()
    };
    HeadlessUi::with_capabilities(app.theme(Theme::macos()), capabilities)
}

fn offered(ui: &HeadlessUi, title: &str) -> Actions {
    ui.widget(row_widget(ui, title)).wave6.actions
}

fn assist(ui: &mut HeadlessUi, title: &str, action: Action) -> Result<(), String> {
    let id = row_widget(ui, title);
    ui.perform_accessibility(id, action)
}

/// A row offers what its list does: no `on_activate`, no press; no selection,
/// none of that; and one at a time, no adding.
#[test]
fn a_row_offers_what_its_list_does() {
    for table in [false, true] {
        for mode in [
            SelectionMode::None,
            SelectionMode::Single,
            SelectionMode::Multiple,
        ] {
            for activates in [false, true] {
                let (selection, selects) = match mode {
                    SelectionMode::None => (Selection::None, Actions::NONE),
                    SelectionMode::Single => (Selection::Single(signal(None)), Actions::SELECT),
                    _ => (
                        Selection::Multiple(signal(vec![])),
                        Actions::SELECT | Actions::EXTEND,
                    ),
                };
                let log = activates.then(Activated::default);
                let ui = rows(table, signal(vec![1, 2, 3]), selection, log);
                let press = match activates {
                    true => Actions::PRESS,
                    false => Actions::NONE,
                };
                let case = format!("table: {table}, {mode:?}, activates: {activates}");
                assert_eq!(offered(&ui, "1"), press | selects, "{case}");
                assert_eq!(offered(&ui, "3"), Actions::NONE, "{case}: disabled");
            }
        }
    }
}

/// Selecting is alone, and leaves the keyboard focus. A press is a click that
/// activates: it selects, and the list has the focus.
#[test]
fn select_and_press_do_what_a_native_row_does() {
    for table in [false, true] {
        let (one, log) = (signal(None), Activated::default());
        let selection = Selection::Single(one);
        let mut ui = rows(table, signal(vec![1, 2, 3]), selection, Some(log.clone()));
        assist(&mut ui, "2", Action::Select).unwrap();
        assert_eq!(one.get(), Some(2));
        assert_eq!(ui.focused(), None, "the focus stays");
        assert!(log.borrow().is_empty());
        for refused in [Action::AddToSelection, Action::RemoveFromSelection] {
            assist(&mut ui, "1", refused).unwrap_err();
            assert_eq!(one.get(), Some(2), "nothing is replaced");
        }
        assist(&mut ui, "1", Action::Press).unwrap();
        assert_eq!(one.get(), Some(1));
        assert_eq!(*log.borrow(), [[1]]);
        assert_eq!(ui.focused(), Some(list_widget(&ui)));
        for action in ALL {
            assist(&mut ui, "3", action).unwrap_err();
        }
        assert_eq!((one.get(), log.borrow().len()), (Some(1), 1), "disabled");
    }
}

#[test]
fn a_press_activates_where_nothing_is_selected() {
    let log = Activated::default();
    let mut ui = rows(
        false,
        signal(vec![1, 2]),
        Selection::None,
        Some(log.clone()),
    );
    assist(&mut ui, "2", Action::Press).unwrap();
    assert_eq!(*log.borrow(), [[2]]);
}

/// Adding keeps the list's order, and what is so already changes nothing.
#[test]
fn rows_are_added_and_removed_one_by_one() {
    let many = signal(vec![4]);
    let mut ui = rows(
        false,
        signal(vec![1, 2, 3, 4]),
        Selection::Multiple(many),
        None,
    );
    let mut then = |title, action, selected: &[u32]| {
        assist(&mut ui, title, action).unwrap();
        assert_eq!(many.get(), selected, "{title} {action:?}");
    };
    then("1", Action::AddToSelection, &[1, 4]);
    then("2", Action::AddToSelection, &[1, 2, 4]);
    then("2", Action::AddToSelection, &[1, 2, 4]);
    then("1", Action::RemoveFromSelection, &[2, 4]);
    then("1", Action::RemoveFromSelection, &[2, 4]);
    then("4", Action::Select, &[4]);
}

/// An action that comes late, for a row that has gone or was disabled: nobody
/// else's, as a row's widget is never another's.
#[test]
fn a_late_action_is_no_other_rows() {
    let (items, one, log) = (signal(vec![1, 2]), signal(None), Activated::default());
    let mut ui = rows(false, items, Selection::Single(one), Some(log.clone()));
    let gone = row_widget(&ui, "2");
    items.set(vec![1, 5, 6]);
    ui.flush();
    for title in ["1", "5", "6"] {
        assert_ne!(row_widget(&ui, title), gone, "{title}");
    }
    for action in ALL {
        ui.deliver(Event::AccessibilityAction { id: gone, action });
    }
    // Nor one that the row does not offer, or the core does not know.
    let there = row_widget(&ui, "5");
    for action in [Action::AddToSelection, Action::Unknown] {
        ui.deliver(Event::AccessibilityAction { id: there, action });
    }
    assert_eq!((one.get(), log.borrow().len()), (None, 0));
}

thread_local! {
    static SHOWN: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) };
}

/// Behind a dialog no row does anything.
#[test]
fn a_row_behind_a_dialog_refuses() {
    let (one, log) = (signal(None), Activated::default());
    let mut ui = rows(
        false,
        signal(vec![1, 2]),
        Selection::Single(one),
        Some(log.clone()),
    );
    ui.click("Cover");
    for action in [Action::Press, Action::Select] {
        assist(&mut ui, "1", action).unwrap_err();
    }
    SHOWN.take().expect("it is shown").close();
    ui.flush();
    assist(&mut ui, "1", Action::Press).unwrap();
    assert_eq!((one.get(), log.borrow().len()), (Some(1), 1));
}

/// A surface may have a range and actions: each is asked for by itself, in
/// whatever order they were given.
#[test]
fn a_surface_hears_of_its_range_and_of_its_actions() {
    for range_first in [false, true] {
        let heard: Rc<RefCell<Vec<String>>> = Rc::default();
        let (adjusted, acted) = (heard.clone(), heard.clone());
        let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
            let (adjusted, acted) = (adjusted.clone(), acted.clone());
            let range = |s: Surface| {
                s.a11y_range(
                    || AccessibilityRange::new(0.0, 0.0, 9.0, 1.0),
                    move |v| adjusted.borrow_mut().push(v.to_string()),
                )
            };
            let actions = |s: Surface| {
                let hear = move |a| acted.borrow_mut().push(format!("{a:?}"));
                s.a11y_actions(|| Actions::PRESS, hear)
            };
            let surface = Surface::new().test_id("both");
            match range_first {
                true => actions(range(surface)).into(),
                false => range(actions(surface)).into(),
            }
        })));
        let is = |w: &crate::headless::FakeWidget| w.a11y_identifier.as_deref() == Some("both");
        let id = *ui.widgets.iter().find(|(_, w)| is(w)).expect("it").0;
        ui.adjust_accessibility(id, 3.0);
        ui.perform_accessibility(id, Action::Press).unwrap();
        assert_eq!(*heard.borrow(), ["3", "Press"], "{range_first}");
    }
}

/// A backend that cannot offer the actions is not sent them.
#[test]
fn a_backend_without_them_is_sent_none() {
    for able in [false, true] {
        let capabilities = Capabilities {
            accessibility_actions: able,
            ..crate::headless::headless_capabilities()
        };
        let own = || {
            let own = Surface::new().test_id("own");
            own.a11y_actions(|| Actions::PRESS, |_| {}).into()
        };
        let app = App::new().window(Window::new("t", own));
        let ui = HeadlessUi::with_capabilities(app, capabilities);
        let is = |w: &&crate::headless::FakeWidget| w.a11y_identifier.as_deref() == Some("own");
        let sent = ui.widgets.values().find(is).expect("it").wave6.actions;
        assert_eq!(sent == Actions::PRESS, able);
    }
}

/// The row left the list, or was disabled, and the change is not on the
/// screen yet: the core has it before it hands the action on.
#[test]
fn a_row_on_its_way_out_does_nothing() {
    for leaves in [true, false] {
        let (items, off) = (signal(vec![1, 2]), signal(0u32));
        let (one, log) = (signal(None), Activated::default());
        let activated = log.clone();
        let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
            let activated = activated.clone();
            let row = move |n: &u32| {
                let n = *n;
                ListRow::new(n.to_string()).disabled(off.get() == n)
            };
            List::new(move || items.get(), |n| *n, row)
                .build_rows(BuildRows::All)
                .selection(one)
                .on_activate(move |keys| activated.borrow_mut().push(keys))
                .into()
        })));
        let id = row_widget(&ui, "2");
        match leaves {
            true => items.set(vec![1]),
            false => off.set(2),
        }
        for action in [Action::Select, Action::Press] {
            ui.deliver(Event::AccessibilityAction { id, action });
        }
        let after = (one.get(), log.borrow().len());
        assert_eq!(after, (None, 0), "leaves: {leaves}");
    }
}

/// The rows of a list of buttons are pressed as the buttons they are.
#[test]
fn a_row_that_is_a_button_offers_its_click_alone() {
    let clicks = signal(0);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        List::new(|| vec![1u32], |n| *n, |n| ListRow::new(n.to_string()))
            .build_rows(BuildRows::All)
            .selection(signal(None))
            .invoke(move || clicks.update(|n| *n += 1))
            .into()
    })));
    assert_eq!(offered(&ui, "1"), Actions::NONE);
    assist(&mut ui, "1", Action::Select).unwrap_err();
    assist(&mut ui, "1", Action::Press).unwrap();
    assert_eq!(clicks.get(), 1);
}

/// A disabled surface of an app's own does nothing, whatever it offers.
#[test]
fn a_disabled_surface_does_nothing() {
    let (on, heard) = (signal(true), signal(0));
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        let mut own = Surface::new().test_id("own");
        own.el_mut().push_dynamic(Prop::Enabled, move || on.get());
        own.a11y_actions(|| Actions::PRESS, move |_| heard.update(|n| *n += 1))
            .into()
    })));
    let is = |w: &crate::headless::FakeWidget| w.a11y_identifier.as_deref() == Some("own");
    let id = *ui.widgets.iter().find(|(_, w)| is(w)).expect("it").0;
    let action = Action::Press;
    for (enabled, times) in [(true, 1), (false, 1), (true, 2)] {
        on.set(enabled);
        ui.flush();
        ui.deliver(Event::AccessibilityAction { id, action });
        assert_eq!(heard.get(), times, "{enabled}");
    }
}

/// What the app does as a field that lost the focus commits.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Commit {
    Only,
    /// It opens a dialog.
    Opens,
    /// The dialog is gone by the time the list could go on.
    Flashes,
    /// The row leaves.
    Removes,
    Disables,
    Hides,
    /// The list activates no more.
    Withdraws,
    /// Another field gets the focus.
    FocusesOther,
}

/// A press moves the focus first, so the field that loses it commits and the
/// app answers that, before anything is selected or activated: the activation
/// reads the new value. Then all is asked again.
#[test]
fn a_press_comes_after_what_loses_the_focus() {
    use Commit::*;
    for (table, native) in [(false, false), (true, false), (false, true), (true, true)] {
        for commit in [
            Only,
            Opens,
            Flashes,
            Removes,
            Disables,
            Hides,
            Withdraws,
            FocusesOther,
        ] {
            let case = format!("table: {table}, native: {native}, {commit:?}");
            let (committed, one) = (signal(1), signal(None));
            let (items, off) = (signal(vec![1u32, 2]), signal(0u32));
            let (hidden, listens) = (signal(false), signal(true));
            let log: Rc<RefCell<Vec<(u32, i32)>>> = Rc::default();
            let (other, activated) = (FocusHandle::new(), log.clone());
            let app = App::new().window(Window::new("t", move || {
                let to = other.clone();
                let lost = move |has: bool| {
                    if has {
                        return;
                    }
                    committed.set(7);
                    let over = || Text::new("Over").into();
                    match commit {
                        Only => {}
                        Opens | Flashes => {
                            SHOWN.set(Some(show_modal_overlay(OverlayPlacement::Center, over)))
                        }
                        Removes => items.set(vec![1]),
                        Disables => off.set(2),
                        Hides => hidden.set(true),
                        Withdraws => listens.set(false),
                        FocusesOther => to.focus(),
                    }
                };
                let log = activated.clone();
                let activate = move |keys: Vec<u32>| {
                    log.borrow_mut().push((keys[0], committed.get_untracked()));
                };
                let now: Rc<dyn Fn() -> bool> = Rc::new(move || listens.get());
                let list: View = if table {
                    Table::new(move || items.get(), |n: &u32| *n)
                        .column(TableColumn::new("n", "N", |n: &u32| {
                            Cell::text(n.to_string())
                        }))
                        .disabled(move |n| *n == off.get())
                        .selection(one)
                        .on_activate(activate)
                        .activates_while(now)
                        .into()
                } else {
                    let row = move |n: &u32| {
                        let n = *n;
                        ListRow::new(n.to_string()).disabled(off.get() == n)
                    };
                    let list = List::new(move || items.get(), |n| *n, row);
                    let list = match native {
                        true => list.build_rows(BuildRows::Visible),
                        false => list.build_rows(BuildRows::All),
                    };
                    list.selection(one)
                        .on_activate(activate)
                        .activates_while(now)
                        .into()
                };
                Column::new()
                    .child(TextInput::new().test_id("field").on_focus(lost))
                    .child(TextInput::new().focus_handle(&other))
                    .child(Column::new().child(list).hidden(move || hidden.get()))
                    .into()
            }));
            let capabilities = Capabilities {
                tables: native,
                ..crate::headless::headless_capabilities()
            };
            let mut ui = HeadlessUi::with_capabilities(app, capabilities);
            let is =
                |w: &crate::headless::FakeWidget| w.a11y_identifier.as_deref() == Some("field");
            let field = *ui.widgets.iter().find(|(_, w)| is(w)).expect("it").0;
            ui.focus(field);
            let (list, press) = if native {
                let id = ui.only(WidgetKind::Table);
                let row = RowRef::new(1, ui.table(id).row(1).map(|r| r.id));
                let revision = ui.table(id).revision;
                (id, Event::RowPressed { id, revision, row })
            } else {
                let (id, action) = (row_widget(&ui, "2"), Action::Press);
                (list_widget(&ui), Event::AccessibilityAction { id, action })
            };
            if commit == Flashes {
                // Between the two reports, as a backend may have them.
                let core = ui.core().clone();
                core.handle_event(press);
                let lost = Event::FocusChanged {
                    id: field,
                    focused: false,
                };
                core.handle_event(lost);
                SHOWN.take().expect("it is shown").close();
                core.flush();
                let focused = true;
                core.handle_event(Event::FocusChanged { id: list, focused });
            } else {
                ui.event(press);
            }
            if commit == FocusesOther {
                assert!(log.borrow().is_empty(), "{case}: the list has no focus");
                ui.advance_timers(250);
            }
            let done = [Only, FocusesOther].contains(&commit);
            let expected: &[(u32, i32)] = if done { &[(2, 7)] } else { &[] };
            assert_eq!(*log.borrow(), expected, "{case}");
            assert_eq!(one.get(), done.then_some(2), "{case}");
            // It is over: nothing comes of it later.
            drop(SHOWN.take());
            ui.advance_timers(1000);
            assert_eq!(*log.borrow(), expected, "{case}: later");
        }
    }
}

/// The list and its rows, and the core by itself: what it is told, and what
/// it answers, without a backend that does as it asks at once.
fn told(
    ui: &HeadlessUi,
) -> (
    crate::runtime::UiCore,
    WidgetId,
    impl Fn(&str) -> WidgetId + '_,
) {
    (ui.core().clone(), list_widget(ui), |t| row_widget(ui, t))
}

/// With the focus on the list there is nothing to wait for.
#[test]
fn a_press_in_the_focused_list_is_done_at_once() {
    let (one, log) = (signal(None), Activated::default());
    let mut ui = rows(
        false,
        signal(vec![1, 2]),
        Selection::Single(one),
        Some(log.clone()),
    );
    let list = list_widget(&ui);
    ui.focus(list);
    let (core, _, row) = told(&ui);
    let action = Action::Press;
    let sent = core.handle_event(Event::AccessibilityAction {
        id: row("2"),
        action,
    });
    assert_eq!(*log.borrow(), [[2]]);
    let asks = |m: &Mutation| matches!(m, Mutation::Focus { .. } | Mutation::StartTimer { .. });
    assert!(!sent.iter().any(asks), "{sent:?}");
}

/// What is asked for while a press waits for the focus comes after it, in
/// order; a second press goes on at once then.
#[test]
fn what_follows_a_press_waits_for_it() {
    let (one, log) = (signal(None), Activated::default());
    let ui = rows(
        false,
        signal(vec![1, 2, 4]),
        Selection::Single(one),
        Some(log.clone()),
    );
    let (core, list, row) = told(&ui);
    let ask = |title, action| {
        let id = row(title);
        core.handle_event(Event::AccessibilityAction { id, action })
    };
    let sent = ask("1", Action::Press);
    assert!(sent.contains(&Mutation::Focus { id: list }), "{sent:?}");
    ask("2", Action::Press);
    ask("4", Action::Select);
    assert_eq!((one.get(), log.borrow().len()), (None, 0));
    let (id, focused) = (list, true);
    let sent = core.handle_event(Event::FocusChanged { id, focused });
    assert_eq!(
        (one.get(), &*log.borrow()),
        (Some(4), &vec![vec![1], vec![2]])
    );
    let stops = |m: &Mutation| matches!(m, Mutation::StopTimer { .. });
    assert!(sent.iter().any(stops), "{sent:?}");
}

/// A dialog that comes meanwhile ends what waits, though it is gone again as
/// the focus comes.
#[test]
fn a_dialog_ends_what_waits_for_a_press() {
    for comes in [false, true] {
        let (one, log) = (signal(None), Activated::default());
        let activated = log.clone();
        let ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
            let open = Button::new("Open").on_click(|| {
                let over = || Text::new("Over").into();
                SHOWN.set(Some(show_modal_overlay(OverlayPlacement::Center, over)));
            });
            let log = activated.clone();
            let row = |n: &u32| ListRow::new(n.to_string());
            let list = List::new(|| vec![1u32, 2], |n| *n, row)
                .build_rows(BuildRows::All)
                .selection(one)
                .on_activate(move |keys| log.borrow_mut().push(keys));
            Column::new().child(open).child(list).into()
        })));
        let (core, list, row) = told(&ui);
        for (title, action) in [("1", Action::Press), ("2", Action::Select)] {
            let id = row(title);
            core.handle_event(Event::AccessibilityAction { id, action });
        }
        if comes {
            let id = ui.only(crate::protocol::WidgetKind::Button);
            core.handle_event(Event::Clicked { id });
            SHOWN.take().expect("it is shown").close();
            core.flush();
        }
        let (id, focused) = (list, true);
        core.handle_event(Event::FocusChanged { id, focused });
        let expected = if comes { (None, 0) } else { (Some(2), 1) };
        assert_eq!((one.get(), log.borrow().len()), expected, "{comes}");
    }
}

/// Two windows: a field and a list of 1 and 2 in the first, a surface of the
/// app's own in the second. All write down what they do and the current
/// window.
struct Two {
    core: crate::runtime::UiCore,
    list: WidgetId,
    row: [WidgetId; 2],
    field: WidgetId,
    own: WidgetId,
    did: Rc<RefCell<Vec<(&'static str, u32)>>>,
    /// The timers that run, as a backend has them.
    timers: Vec<u64>,
    ui: HeadlessUi,
}

impl Two {
    /// `lost`: the first's field lost the focus; `acted`: the second's surface
    /// hears of an action.
    fn new(lost: fn(&WindowHandle), acted: fn()) -> Self {
        let did: Rc<RefCell<Vec<(&'static str, u32)>>> = Rc::default();
        let here = || WindowHandle::current().expect("a window").id().0;
        let (pressed, asked) = (did.clone(), did.clone());
        let first = move || {
            let did = pressed.clone();
            let its = WindowHandle::current().expect("it is being built");
            let row = |n: &u32| ListRow::new(n.to_string());
            let list = List::new(|| vec![1u32, 2], |n| *n, row)
                .build_rows(BuildRows::All)
                .on_activate(move |_| did.borrow_mut().push(("activated", here())));
            let field = TextInput::new().on_focus(move |has| {
                if !has {
                    lost(&its);
                }
            });
            Column::new().child(field).child(list).into()
        };
        let second = move || {
            let did = asked.clone();
            let act = move |action| {
                let press = action == Action::Press;
                let what = if press { "press" } else { "select" };
                did.borrow_mut().push((what, here()));
                acted();
            };
            Surface::new()
                .test_id("own")
                .a11y_actions(|| Actions::PRESS | Actions::SELECT, act)
                .into()
        };
        let app = App::new().window(Window::new("first", first));
        let mut ui = HeadlessUi::new(app.window(Window::new("second", second)));
        let field = ui.only(WidgetKind::TextInput);
        ui.focus(field);
        let is = |w: &crate::headless::FakeWidget| w.a11y_identifier.as_deref() == Some("own");
        let own = *ui.widgets.iter().find(|(_, w)| is(w)).expect("it").0;
        Two {
            core: ui.core().clone(),
            list: list_widget(&ui),
            row: ["1", "2"].map(|title| row_widget(&ui, title)),
            field,
            own,
            did,
            timers: Vec::new(),
            ui,
        }
    }

    fn tell(&mut self, event: Event) -> Vec<Mutation> {
        let told = self.core.handle_event(event);
        for mutation in &told {
            match mutation {
                Mutation::StartTimer { id, .. } => self.timers.push(*id),
                Mutation::StopTimer { id } => self.timers.retain(|on| on != id),
                _ => {}
            }
        }
        told
    }

    fn ask(&mut self, id: WidgetId, action: Action) -> Vec<Mutation> {
        self.tell(Event::AccessibilityAction { id, action })
    }

    fn focus(&mut self, id: WidgetId, focused: bool) {
        self.tell(Event::FocusChanged { id, focused });
    }
}

/// A press waits for the focus in its own window: what is asked for in
/// another is done at once, there, and the press goes on with the focus or
/// without it.
#[test]
fn a_press_that_waits_is_nothing_to_another_window() {
    for comes in [true, false] {
        let acted = || {
            let over = || Text::new("Over").test_id("over").into();
            SHOWN.set(Some(show_modal_overlay(OverlayPlacement::Center, over)));
        };
        let mut two = Two::new(|_| {}, acted);
        two.ask(two.row[0], Action::Press);
        // Behind it, in its window.
        two.ask(two.row[1], Action::Press);
        assert_eq!(two.did.take(), [], "they wait");
        two.ask(two.own, Action::Select);
        assert_eq!(two.did.take(), [("select", 2)], "at once");
        // The dialog is over the second window, and ends nothing in the first.
        two.ask(two.own, Action::Select);
        assert_eq!(two.did.take(), [], "a dialog is over it");
        if comes {
            two.focus(two.list, true);
        } else {
            let id = two.timers.pop().expect("one runs");
            two.tell(Event::Tick { id });
            // The second asks for the focus itself.
            two.focus(two.list, true);
        }
        assert_eq!(two.did.take(), [("activated", 1); 2], "{comes}");
        assert_eq!(two.timers, [0; 0], "{comes}");
        drop(SHOWN.take());
    }
}

/// A press waits in each of two windows, and each goes on by itself.
#[test]
fn two_windows_wait_by_themselves() {
    let app = |title: &'static str| {
        let row = |n: &u32| ListRow::new(n.to_string());
        let list = move || {
            List::new(|| vec![1u32], |n| *n, row)
                .build_rows(BuildRows::All)
                .on_activate(move |_| DID.with_borrow_mut(|all| all.push(title)))
                .into()
        };
        Window::new(title, list)
    };
    thread_local! {
        static DID: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }
    let ui = HeadlessUi::new(App::new().window(app("first")).window(app("second")));
    let core = ui.core().clone();
    let of = |role: AccessibilityRole| {
        let is = |w: &crate::headless::FakeWidget| w.a11y_role == Some(role);
        let mut all: Vec<_> = ui.widgets.iter().filter(|(_, w)| is(w)).collect();
        all.sort_by_key(|(id, _)| id.0);
        all.iter().map(|(id, _)| **id).collect::<Vec<_>>()
    };
    let (rows, lists) = (of(AccessibilityRole::ListItem), of(AccessibilityRole::List));
    let action = Action::Press;
    for id in &rows {
        core.handle_event(Event::AccessibilityAction { id: *id, action });
    }
    assert_eq!(DID.take(), [""; 0], "both wait");
    for (list, title) in lists.iter().zip(["first", "second"]).rev() {
        let (id, focused) = (*list, true);
        core.handle_event(Event::FocusChanged { id, focused });
        assert_eq!(DID.take(), [title]);
    }
}

/// The window closes while a press there waits, as the app answers the field's
/// commit so or the user does it: the wait goes with it, and its timer.
#[test]
fn a_window_that_closes_takes_its_wait_along() {
    for by_the_user in [false, true] {
        let lost: fn(&WindowHandle) = if by_the_user {
            |_| {}
        } else {
            |its| its.close()
        };
        let mut two = Two::new(lost, || {});
        two.ask(two.row[0], Action::Press);
        two.ask(two.row[1], Action::Press);
        two.focus(two.field, false);
        if by_the_user {
            let window = WindowId(1);
            two.tell(Event::WindowCloseRequested { window });
        }
        assert_eq!(two.timers, [0; 0], "by the user: {by_the_user}");
        assert_eq!(two.core.presses_waiting(), 0);
        two.ask(two.own, Action::Select);
        two.ask(two.own, Action::Press);
        assert_eq!(two.did.take(), [("select", 2), ("press", 2)]);
        assert!(two.ui.widgets.contains_key(&two.own));
    }
}

/// A press that is asked for while the pointer holds one is none, though
/// another waits for the focus and the pointer has let go as that comes.
#[test]
fn a_press_under_the_pointer_does_not_wait() {
    for held in [true, false] {
        let mut two = Two::new(|_| {}, || {});
        let at = |id, phase| Event::Pointer(PointerEvent::new(id, phase, 5.0, 5.0));
        two.ask(two.row[0], Action::Press);
        if held {
            two.tell(at(two.field, PointerPhase::Down));
        }
        two.ask(two.row[1], Action::Press);
        two.tell(at(two.field, PointerPhase::Cancel));
        two.focus(two.list, true);
        let times = if held { 1 } else { 2 };
        assert_eq!(two.did.take(), vec![("activated", 1); times], "{held}");
    }
}

/// While the pointer holds a press in the window it is the only one: an
/// assistive press does nothing, on any row. Selecting is no press.
#[test]
fn a_press_does_nothing_while_the_pointer_holds_one() {
    let (one, log) = (signal(None), Activated::default());
    let ui = rows(
        false,
        signal(vec![1, 2]),
        Selection::Single(one),
        Some(log.clone()),
    );
    let (core, list, row) = told(&ui);
    let (id, focused) = (list, true);
    core.handle_event(Event::FocusChanged { id, focused });
    let ask = |title, action| {
        let id = row(title);
        core.handle_event(Event::AccessibilityAction { id, action });
    };
    let at = |title, phase| {
        let event = PointerEvent::new(row(title), phase, 5.0, 5.0);
        let event = event.button(Some(crate::protocol::PointerButton::Primary));
        core.handle_event(Event::Pointer(event.click_count(1)));
    };
    for ends in [PointerPhase::Up, PointerPhase::Cancel] {
        log.borrow_mut().clear();
        at("1", PointerPhase::Down);
        assert_eq!(one.get(), Some(1));
        for title in ["1", "2"] {
            ask(title, Action::Press);
            assert_eq!((one.get(), log.borrow().len()), (Some(1), 0), "{title}");
        }
        ask("2", Action::Select);
        assert_eq!(one.get(), Some(2), "selecting still works");
        at("1", ends);
        ask("2", Action::Press);
        assert_eq!(*log.borrow(), [[2]], "after {ends:?}");
    }
}

/// A press held on what is gone since holds nothing.
#[test]
fn a_press_on_what_is_gone_is_over() {
    let (items, log) = (signal(vec![1, 2]), Activated::default());
    let ui = rows(false, items, Selection::None, Some(log.clone()));
    let (core, list, row) = told(&ui);
    let (gone, id) = (row("2"), row("1"));
    core.handle_event(Event::FocusChanged {
        id: list,
        focused: true,
    });
    let down = PointerEvent::new(gone, PointerPhase::Down, 5.0, 5.0);
    core.handle_event(Event::Pointer(down));
    items.set(vec![1]);
    core.flush();
    let action = Action::Press;
    core.handle_event(Event::AccessibilityAction { id, action });
    assert_eq!(*log.borrow(), [[1]]);
}

/// Hidden with what it is in, a row does nothing, also for a backend that
/// still asks.
#[test]
fn a_hidden_row_does_nothing() {
    let (hidden, one) = (signal(false), signal(None));
    let ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        let row = |n: &u32| ListRow::new(n.to_string());
        let list = List::new(|| vec![1u32, 2], |n| *n, row).build_rows(BuildRows::All);
        let around = Column::new().child(list.selection(one));
        Column::new()
            .child(around.hidden(move || hidden.get()))
            .into()
    })));
    let (core, _, row) = told(&ui);
    let (id, action) = (row("2"), Action::Select);
    for (off, then) in [(true, None), (false, Some(2))] {
        hidden.set(off);
        core.flush();
        core.handle_event(Event::AccessibilityAction { id, action });
        assert_eq!(one.get(), then, "hidden: {off}");
    }
}
