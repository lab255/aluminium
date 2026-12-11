//! Known core bugs found by the test kit, pinned as ignored tests with the
//! correct expectation. Run them with
//! `cargo test -p aluminium-testkit --test known_issues -- --ignored`.
//! When one starts passing, delete its `#[ignore]` (and, for the stale
//! layout bug, the oracle's layout-only allowance).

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
