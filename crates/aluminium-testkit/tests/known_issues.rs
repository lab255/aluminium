//! Known core bugs found by the test kit, pinned as ignored tests with the
//! correct expectation. Run them with
//! `cargo test -p aluminium-testkit --test known_issues -- --ignored`.
//! When one starts passing, delete its `#[ignore]` (and, for the stale
//! layout bug, the oracle's waiver: `oracle::WAIVE_KNOWN_STALE_LAYOUT` and
//! the code it guards).

use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;

/// Shrinking a `list` must give its space back. Today the remaining
/// siblings keep their old frames: `remove_subtree`
/// (`aluminium-core/src/runtime/mount.rs`) removes the taffy node without
/// marking its parent dirty, and taffy 0.12's `remove` does not either, so
/// every ancestor keeps a stale cached layout.
#[test]
#[ignore = "core bug: removing a child leaves its ancestors' layout stale (docs/TESTING.md)"]
fn shrinking_a_list_moves_the_widgets_below_it_up() {
    let app = |rows: Vec<u8>| {
        App::new().window(Window::new("list", move || {
            let rows = signal(rows.clone());
            Column::new()
                .child(Button::new("shrink").on_click(move || rows.set(vec![1])))
                .child(list(
                    move || rows.get(),
                    |_, row| Text::new(format!("row {row}")).into(),
                ))
                .child(Text::new("below"))
                .into()
        }))
    };
    let below_y = |ui: &HeadlessUi| ui.widget(ui.find_by_text("below").unwrap()).frame.y;

    let mut shrunk = HeadlessUi::new(app(vec![1, 2, 3]));
    shrunk.click("shrink");
    let fresh = HeadlessUi::new(app(vec![1]));
    assert_eq!(below_y(&shrunk), below_y(&fresh));
}

/// A select's selection must not depend on the order its props arrived in.
/// Rebuilding a select whose selection is out of range for its old items
/// (none) but in range for its new ones (two) leaves index 0, while a fresh
/// mount of the same view clamps to the last item, index 1. Found by the
/// reconciler oracle with `ALUMINIUM_ORACLE_SEED=26`.
#[test]
#[ignore = "core bug: an updated select keeps a selection clamped to its old items"]
fn a_rebuilt_select_clamps_its_selection_like_a_fresh_one() {
    let app = |grown: bool| {
        App::new().window(Window::new("select", move || {
            let grown = signal(grown);
            Column::new()
                .child(Button::new("grow").on_click(move || grown.set(true)))
                .child(Dyn::new(move || {
                    let items: Vec<&str> = if grown.get() { vec!["x", "x"] } else { vec![] };
                    Select::new(items).selected(|| 2).into()
                }))
                .into()
        }))
    };
    let selected = |ui: &HeadlessUi| {
        let id = ui
            .widgets
            .iter()
            .find(|(_, w)| w.kind == aluminium_core::WidgetKind::Select)
            .map(|(id, _)| *id)
            .unwrap();
        ui.widget(id).selected
    };
    let mut rebuilt = HeadlessUi::new(app(false));
    rebuilt.click("grow");
    let fresh = HeadlessUi::new(app(true));
    assert_eq!(selected(&rebuilt), selected(&fresh));
}
