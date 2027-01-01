//! What the pointer hovers (`tests/native/hover.rs`), with the real pointer.

use std::time::{Duration, Instant};

use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Mutation, Prop};
use aluminium_core::{HeuristicMeasurer, WidgetId, WindowId};
use aluminium_gtk::GtkTestDriver;

use gtk4::prelude::*;

use crate::harness::Case;

#[path = "../../../../tests/native/hover.rs"]
mod shared;

pub const CASES: &[Case] = &[
    (
        "hover_straight_onto_a_control_inside",
        shared::straight_onto_a_control_inside::<GtkTestDriver>,
    ),
    (
        "hover_under_a_sibling",
        shared::under_a_sibling::<GtkTestDriver>,
    ),
    (
        "hover_under_an_overlay",
        shared::under_an_overlay::<GtkTestDriver>,
    ),
    (
        "hover_under_a_dialog",
        shared::under_a_dialog::<GtkTestDriver>,
    ),
    (
        "hover_under_what_lets_the_pointer_through",
        shared::under_what_lets_the_pointer_through::<GtkTestDriver>,
    ),
    (
        "hover_behind_a_modal_surface_elsewhere",
        shared::behind_a_modal_surface_elsewhere::<GtkTestDriver>,
    ),
    (
        "hover_a_dialog_while_hovered",
        shared::a_dialog_while_hovered::<GtkTestDriver>,
    ),
    (
        "hover_hidden_or_not_hoverable",
        shared::hidden_or_not_hoverable::<GtkTestDriver>,
    ),
    (
        "hover_first_hoverable_under_the_pointer",
        first_hoverable_under_the_pointer,
    ),
    ("hover_beside_an_animation", beside_an_animation),
];

const SETTLE: Duration = Duration::from_millis(300);

impl shared::Pointer for GtkTestDriver {
    // GTK looks again after a layout.
    const COMES_BACK_STILL: bool = true;

    fn start(app: App) -> Self {
        let mut driver = GtkTestDriver::with_measurer(app, HeuristicMeasurer).expect("a driver");
        driver.pump(SETTLE);
        driver
    }

    fn go(&mut self, id: WidgetId, x: f32, y: f32) {
        self.pointer_move(id, x, y).expect("a real pointer");
    }

    fn set(&mut self, id: WidgetId, prop: Prop) {
        self.apply_mutations(vec![Mutation::SetProp { id, prop }]);
    }

    fn settle(&mut self) {
        self.pump(SETTLE);
    }
}

/// GTK tells a controller that is put on a surface under the pointer of no
/// crossing: the next move, on a control inside, starts the hover.
fn first_hoverable_under_the_pointer() {
    use shared::Pointer;
    fn app() -> App {
        let content = || {
            let inside = Button::new("Inside").test_id("inside");
            let card = Surface::new().padding(24.0).test_id("card").child(inside);
            Column::new().align(Align::Start).child(card).into()
        };
        App::new().window(Window::new("Hover", content).size(400.0, 300.0))
    }
    let ids = HeadlessUi::new(app());
    let [card, inside] = ["card", "inside"].map(|id| ids.find_by_test_id(id).unwrap());
    let mut driver = GtkTestDriver::start(app());
    driver.go(inside, 20.0, 10.0);
    driver.settle();
    driver.set(card, Prop::Hoverable(true));
    driver.settle();
    driver.go(inside, 22.0, 10.0);
    driver.settle();
    let told = driver.events().into_iter().filter_map(|e| match e {
        Event::HoverChanged { id, hovered } => Some((id, hovered)),
        _ => None,
    });
    assert_eq!(told.collect::<Vec<_>>(), [(card, true)]);
}

/// An animation that lays its window out in every frame (the gallery's progress
/// bar) draws no more frames beside a hoverable surface, and hovers follow what
/// it finds under a still pointer.
fn beside_an_animation() {
    use shared::Pointer;
    fn app() -> App {
        let content = || {
            let card = Surface::new().padding(24.0).on_hover(|_| {});
            let card = card.test_id("card").child(Text::new("Card"));
            let bar = ProgressBar::new().indeterminate(|| true).test_id("bar");
            Column::new()
                .align(Align::Start)
                .child(card)
                .child(bar)
                .child(Button::new("Below").test_id("below"))
                .into()
        };
        App::new().window(Window::new("Hover", content).size(400.0, 300.0))
    }
    let ids = HeadlessUi::new(app());
    let [card, bar, below] = ["card", "bar", "below"].map(|id| ids.find_by_test_id(id).unwrap());
    let mut driver = GtkTestDriver::start(app());
    let window = driver.window(WindowId(1)).expect("the window");
    let clock = window.frame_clock().expect("a frame clock");
    let drawn = || {
        let (start, before) = (Instant::now(), clock.frame_counter());
        while start.elapsed() < Duration::from_millis(500) {
            gtk4::glib::MainContext::default().iteration(false);
        }
        clock.frame_counter() - before
    };
    // 30 at 60 Hz.
    let beside = drawn();
    assert!((5..=40).contains(&beside), "{beside} frames beside it");

    // This waits for the main loop to be idle.
    driver.go(card, 10.0, 10.0);
    driver.settle();
    let on = drawn();
    assert!((5..=40).contains(&on), "{on} frames on it");
    driver.set(card, Prop::Hidden(true));
    driver.settle();
    driver.set(card, Prop::Hidden(false));
    driver.settle();
    // A popover takes the pointer: by its place that is on the card, but GTK
    // says it is not, however often it is asked.
    // (GTK warns if nothing has the focus then.)
    assert!(driver.native_widget(below).expect("a button").grab_focus());
    let popover = gtk4::Popover::new();
    popover.set_parent(&driver.native_widget(bar).expect("the bar"));
    popover.popup();
    driver.settle();
    let held = drawn();
    assert!((5..=40).contains(&held), "{held} frames behind a popover");
    popover.popdown();
    popover.unparent();
    driver.settle();
    let told = driver.events().into_iter().filter_map(|e| match e {
        Event::HoverChanged { hovered, .. } => Some(hovered),
        _ => None,
    });
    assert_eq!(told.collect::<Vec<_>>(), [true, false, true, false, true]);
}
