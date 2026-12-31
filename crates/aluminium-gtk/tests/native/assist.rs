//! What assistive technology does with the rows of a composed list, over the
//! accessibility bus (`Prop::AccessibilityActions`).

use crate::harness::{self, Case};
use aluminium_core::components::content::{BuildRows, List, ListRow};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{AccessibilityRole, Event, WidgetKind};
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
use aluminium_core::{AccessibilityAction as Action, AccessibilityActions as Actions};
use aluminium_core::{WidgetId, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

pub const CASES: &[Case] = &[
    (
        "assist_a_row_is_selected_and_pressed",
        a_row_is_selected_and_pressed,
    ),
    (
        "assist_a_row_offers_what_its_list_does",
        a_row_offers_what_its_list_does,
    ),
    ("assist_what_is_behind_refuses", what_is_behind_refuses),
    ("assist_what_is_offered_follows", what_is_offered_follows),
    (
        "assist_a_press_comes_after_the_commit",
        a_press_comes_after_the_commit,
    ),
    (
        "assist_a_group_that_offers_is_not_left_out",
        a_group_that_offers_is_not_left_out,
    ),
];

const SETTLE: Duration = Duration::from_millis(300);

thread_local! {
    static SHOWN: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) };
    static ACTIVATED: RefCell<Vec<Vec<u32>>> = const { RefCell::new(Vec::new()) };
}

fn boot(content: impl Fn() -> View + 'static) -> GtkTestDriver {
    let app = App::new().window(Window::new("Assist", content).size(300.0, 300.0));
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    ACTIVATED.take();
    driver
}

/// The rows 1 to 3, and 3 is disabled.
fn rows(list: impl Fn(List<u32, u32>) -> List<u32, u32>) -> View {
    let row = |n: &u32| ListRow::new(format!("Row {n}")).disabled(*n == 3);
    let rows = List::new(|| vec![1, 2, 3], |n| *n, row);
    list(rows.build_rows(BuildRows::All)).into()
}

fn activates(list: List<u32, u32>) -> List<u32, u32> {
    list.on_activate(|keys| ACTIVATED.with_borrow_mut(|all| all.push(keys)))
}

/// The widget assistive technology calls `name`, or that shows it.
fn named(driver: &GtkTestDriver, name: &str) -> WidgetId {
    find(driver, name).unwrap_or_else(|| panic!("no {name:?}"))
}

fn find(driver: &GtkTestDriver, name: &str) -> Option<WidgetId> {
    let of = |id: &WidgetId| driver.snapshot(*id);
    let called = |id: &WidgetId| of(id).and_then(|s| s.a11y_label);
    let ids: Vec<WidgetId> = driver.widgets().into_iter().map(|(id, _)| id).collect();
    let mut called = ids.iter().filter(|id| called(id).as_deref() == Some(name));
    let shows = |id: &&WidgetId| of(id).and_then(|s| s.text).as_deref() == Some(name);
    called.next().or_else(|| ids.iter().find(shows)).copied()
}

fn a_row_offers_what_its_list_does() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let offered = |list: fn(List<u32, u32>) -> List<u32, u32>, row: &str| {
        let driver = boot(move || rows(list));
        let id = named(&driver, row);
        // (GTK has an order of its own.)
        let mut names = driver.a11y_actions(id).expect("AT-SPI actions");
        names.sort();
        names
    };
    let (press, select) = ("surface.press", "surface.select");
    let one = |list: List<u32, u32>| list.selection(signal(None));
    let many = |list: List<u32, u32>| list.multi_selection(signal(vec![]));
    assert_eq!(offered(|list| list, "Row 1"), [""; 0]);
    assert_eq!(offered(activates, "Row 1"), [press]);
    assert_eq!(offered(one, "Row 1"), [select]);
    let more = ["surface.add-to-selection", "surface.remove-from-selection"];
    let both = |list: List<u32, u32>| activates(list.multi_selection(signal(vec![])));
    assert_eq!(offered(both, "Row 1"), [more[0], press, more[1], select]);
    assert_eq!(offered(many, "Row 1"), [more[0], more[1], select]);
    assert_eq!(offered(both, "Row 3"), [""; 0], "it is disabled");
}

/// Selecting leaves the keyboard focus where it is, as in a `GtkColumnView`.
/// A press selects, activates and takes the focus, as a click does.
fn a_row_is_selected_and_pressed() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let mut d = boot(|| {
        let (selected, heard) = (signal(None), signal(0));
        let list = rows(move |list| activates(list.selection(selected).label("list")));
        let said = Text::dynamic(move || format!("{:?}, {}", selected.get(), heard.get()));
        let field = TextInput::new().a11y_label("Field");
        Column::new().child(field).child(said).child(list).into()
    });
    let (field, two) = (named(&d, "Field"), named(&d, "Row 2"));
    d.perform(field, NativeAction::Focus);
    d.pump(SETTLE);
    assert_eq!(d.focused(), Some(field));
    d.perform_accessibility(two, Action::Select).unwrap();
    d.pump(SETTLE);
    assert!(find(&d, "Some(2), 0").is_some(), "it is selected");
    assert_eq!(d.focused(), Some(field), "the focus stays");
    assert_eq!(ACTIVATED.take(), [[0; 0]; 0]);
    d.perform_accessibility(named(&d, "Row 1"), Action::Press)
        .unwrap();
    d.pump(SETTLE);
    assert!(find(&d, "Some(1), 0").is_some(), "it is selected");
    assert_eq!(ACTIVATED.take(), [[1]]);
    let focused = d.focused().expect("something has the focus");
    let label = d.snapshot(focused).and_then(|s| s.a11y_label);
    assert_eq!(label.as_deref(), Some("list"), "the list has it");
}

/// Behind a dialog a row does nothing, and it does again once that has gone.
fn what_is_behind_refuses() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let mut d = boot(|| {
        let selected = signal(None);
        let cover = Button::new("Cover").on_click(|| {
            let over = || Text::new("Over").into();
            SHOWN.set(Some(show_modal_overlay(OverlayPlacement::Center, over)));
        });
        let list = rows(move |list| activates(list.selection(selected)));
        let said = Text::dynamic(move || format!("{:?}", selected.get()));
        Column::new().child(cover).child(said).child(list).into()
    });
    let (cover, two) = (named(&d, "Cover"), named(&d, "Row 2"));
    d.perform(cover, NativeAction::Click);
    d.pump(SETTLE);
    for action in [Action::Press, Action::Select] {
        d.perform_accessibility(two, action).unwrap_err();
    }
    assert!(find(&d, "None").is_some());
    assert_eq!(ACTIVATED.take(), [[0; 0]; 0]);
    SHOWN.take().expect("it is shown").close();
    d.flush();
    d.pump(SETTLE);
    d.perform_accessibility(two, Action::Press).unwrap();
    d.pump(SETTLE);
    assert_eq!(ACTIVATED.take(), [[2]]);
}

/// An app's own surface: what is offered is what the app offers now, and a
/// press is an action where it offers one, else the click of a clickable one.
fn what_is_offered_follows() {
    if !harness::accessibility_bus_available() {
        return;
    }
    thread_local! {
        static OFFERS: std::cell::Cell<Option<Signal<Actions>>> =
            const { std::cell::Cell::new(None) };
    }
    let mut d = boot(|| {
        let offers = signal(Actions::NONE);
        OFFERS.set(Some(offers));
        let surface = Surface::new()
            .height(40.0)
            .a11y_label("Own")
            .on_click(|| {});
        surface.a11y_actions(move || offers.get(), |_| {}).into()
    });
    let own = named(&d, "Own");
    let steps = [
        (Actions::NONE, &["surface.press"][..], "Clicked"),
        (Actions::PRESS, &["surface.press"], "Press"),
        (
            Actions::PRESS | Actions::SELECT,
            &["surface.press", "surface.select"],
            "Press",
        ),
        (Actions::NONE, &["surface.press"], "Clicked"),
    ];
    for (actions, names, heard) in steps {
        let set = move || OFFERS.get().unwrap().set(actions);
        d.core().handle().run_on_ui(set).expect("it runs");
        d.pump(SETTLE);
        assert_eq!(d.a11y_actions(own).unwrap(), names, "{actions:?}");
        d.clear_events();
        d.perform_accessibility(own, Action::Press).unwrap();
        let of_it = |e: Event| match e {
            Event::Clicked { id } if id == own => Some("Clicked"),
            Event::AccessibilityAction { id, action } if id == own => match action {
                Action::Press => Some("Press"),
                _ => Some("another"),
            },
            _ => None,
        };
        let all: Vec<_> = d.events().into_iter().filter_map(of_it).collect();
        assert_eq!(all, [heard], "{actions:?}");
    }
}

/// A field commits what was typed as it loses the focus, and the app may
/// answer that with a dialog: a press of a row comes after both.
fn a_press_comes_after_the_commit() {
    if !harness::accessibility_bus_available() {
        return;
    }
    for opens in [false, true] {
        let value = signal(1.0);
        let read: Rc<RefCell<Vec<f64>>> = Rc::default();
        let reads = read.clone();
        let mut d = boot(move || {
            let field = NumberInput::new(0.0, 10.0)
                .value(move || value.get())
                .on_change(move |to| {
                    value.set(to);
                    let over = || Text::new("Over").into();
                    if opens {
                        SHOWN.set(Some(show_modal_overlay(OverlayPlacement::Center, over)));
                    }
                });
            let reads = reads.clone();
            let list = rows(move |list| {
                let reads = reads.clone();
                list.on_activate(move |_| reads.borrow_mut().push(value.get_untracked()))
            });
            Column::new().child(field).child(list).into()
        });
        let mut all = d.widgets().into_iter();
        let field = all.find(|(_, k)| *k == WidgetKind::NumberInput).unwrap().0;
        d.perform(field, NativeAction::Focus);
        d.pump(SETTLE);
        let spin = d.native_widget(field).expect("its widget");
        let spin = super::behind::find(&spin, &|w| w.is::<gtk4::SpinButton>());
        let spin = spin.and_then(|w| w.downcast::<gtk4::SpinButton>().ok());
        spin.expect("a spin button").select_region(0, -1);
        d.type_text(WindowId(1), "7");
        d.pump(SETTLE);
        assert_eq!(value.get_untracked(), 1.0, "it is typed, not committed");
        d.perform_accessibility(named(&d, "Row 1"), Action::Press)
            .unwrap();
        d.pump(Duration::from_millis(500));
        assert_eq!(value.get_untracked(), 7.0, "a dialog: {opens}");
        let expected: &[f64] = if opens { &[] } else { &[7.0] };
        assert_eq!(*read.borrow(), expected, "a dialog: {opens}");
        assert_eq!(SHOWN.take().is_some(), opens);
    }
}

/// A group that only offers an action is something: its text does not stand in
/// its place.
fn a_group_that_offers_is_not_left_out() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let d = boot(|| {
        let group = |actions, inside: &str| {
            Surface::new()
                .a11y_role(AccessibilityRole::Group)
                .a11y_actions(move || actions, |_| {})
                .child(Text::new(inside.to_string()))
        };
        let offers = group(Actions::PRESS, "offers");
        Column::new()
            .child(offers)
            .child(group(Actions::NONE, "nothing"))
            .into()
    });
    let tree = d.a11y_tree().expect("AT-SPI");
    assert_eq!(tree.matches("  group").count(), 1, "{tree}");
    let offers = tree.find("offers").expect("its text");
    assert!(tree.find("  group").expect("the group") < offers, "{tree}");
}
