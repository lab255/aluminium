//! Behaviour of the rebuilt small examples (WS-11 Phase B) that their
//! scenarios do not show: properties read straight off the headless
//! widgets.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::{AccessibilityRole, WidgetId};
use aluminium_testkit::examples::Example;

fn cell(ui: &HeadlessUi, i: usize) -> WidgetId {
    ui.find_by_test_id(&format!("cell-{i}"))
        .unwrap_or_else(|| panic!("no cell-{i}"))
}

/// A tic-tac-toe cell is a button only while it can be played: once
/// marked it takes no clicks and no keyboard focus, and is not exposed as
/// a button.
#[test]
fn a_played_cell_is_not_a_button() {
    let mut ui = HeadlessUi::new(Example::named("tictactoe-rs").app());
    let is_button = |ui: &HeadlessUi, id| {
        let w = &ui.widgets[&id];
        (w.clickable, w.focusable, w.a11y_role)
    };
    let empty = cell(&ui, 0);
    assert_eq!(
        is_button(&ui, empty),
        (true, true, Some(AccessibilityRole::Button))
    );
    ui.click_id(empty);
    let played = cell(&ui, 0);
    let (clickable, focusable, role) = is_button(&ui, played);
    assert!(!clickable, "a played cell takes no clicks");
    assert!(!focusable, "a played cell takes no keyboard focus");
    assert_ne!(role, Some(AccessibilityRole::Button));
    // The other cells are still playable.
    assert_eq!(
        is_button(&ui, cell(&ui, 1)),
        (true, true, Some(AccessibilityRole::Button))
    );
}
