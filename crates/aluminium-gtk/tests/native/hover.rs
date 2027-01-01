//! What the pointer hovers (`tests/native/hover.rs`), with the real pointer.

use std::time::Duration;

use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, Prop};
use aluminium_core::{HeuristicMeasurer, WidgetId};
use aluminium_gtk::GtkTestDriver;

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
        "hover_hidden_or_not_hoverable",
        shared::hidden_or_not_hoverable::<GtkTestDriver>,
    ),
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
