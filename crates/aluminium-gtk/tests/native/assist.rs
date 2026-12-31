//! What assistive technology does with the rows of a composed list, over the
//! accessibility bus (`Prop::AccessibilityActions`).

use crate::harness::{self, Case};
use aluminium_core::components::content::{BuildRows, List, ListRow};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::Event;
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
use aluminium_core::{AccessibilityAction as Action, AccessibilityActions as Actions, WidgetId};
use aluminium_gtk::GtkTestDriver;
use std::cell::RefCell;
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
        let list = rows(move |list| activates(list.selection(selected)));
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
    assert_ne!(d.focused(), Some(field), "the list has the focus");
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
