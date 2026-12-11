//! Removing views must give their space back: the removed node's layout
//! parent is re-laid out, so containers shrink and siblings move up.
//! (Found by WS-7A's differential oracle: taffy's `remove` detaches a node
//! without dirtying its parent, so every ancestor kept its cached layout.)

mod common;
use common::*;

/// The oracle's shrunk case: labels removed from a scroll's content leave
/// one label behind, and the scroll content shrinks to it.
#[test]
fn removing_labels_from_a_scroll_shrinks_its_content() {
    let rows = signal(40_usize);
    let mut ui = app(move || {
        Scroll::new(list(
            move || (0..rows.get()).collect(),
            |_, i| Text::new(format!("row {i}")).into(),
        ))
        .into()
    });
    let scroll = ui.only(WidgetKind::Scroll);
    let viewport = ui.widget(scroll).frame.height;
    let (_, tall) = ui.widget(scroll).scroll_content.expect("content size");
    assert!(tall > viewport, "the content overflows at first");
    rows.set(1);
    ui.flush();
    let (_, height) = ui.widget(scroll).scroll_content.expect("content size");
    assert_eq!(height, viewport, "one label fits in the viewport");
}

/// A shrunk tree compared against a fresh layout of the same final tree:
/// every frame and scroll content size must match, so no stale space
/// survives anywhere.
#[test]
fn a_shrunk_tree_lays_out_exactly_like_a_fresh_one() {
    fn tree(rows: impl Fn() -> usize + 'static) -> View {
        Column::new()
            .child(
                Scroll::new(list(
                    move || (0..rows()).collect(),
                    |_, i| Text::new(format!("row {i}")).into(),
                ))
                .height(120.0),
            )
            .child(list(|| vec![()], |_, _| Text::new("between").into()))
            .child(Button::new("after"))
            .into()
    }
    let rows = signal(12_usize);
    let mut shrunk = app(move || tree(move || rows.get()));
    rows.set(1);
    shrunk.flush();
    let fresh = app(|| tree(|| 1));

    let layout = |ui: &HeadlessUi| {
        let mut all: Vec<String> = ui
            .widgets
            .values()
            .map(|w| {
                format!(
                    "{:?} {:?} {:?} {:?}",
                    w.kind, w.text, w.frame, w.scroll_content
                )
            })
            .collect();
        all.sort();
        all
    };
    assert_eq!(layout(&shrunk), layout(&fresh));
}

/// WS-7A's `known_issues.rs` case: a shrinking list moves the widgets
/// after it up.
#[test]
fn removing_list_rows_moves_following_siblings_up() {
    let items = signal(vec!["a", "b", "c", "d"]);
    let mut ui = app(move || {
        Column::new()
            .child(list(move || items.get(), |_, item| Text::new(*item).into()))
            .child(Button::new("after"))
            .into()
    });
    let after = ui.find_by_text("after").unwrap();
    let before = ui.widget(after).frame.y;
    let a = ui.find_by_text("a").unwrap();
    let row = ui.widget(a).frame.height;
    items.set(vec!["a"]);
    ui.flush();
    assert_eq!(ui.widget(after).frame.y, before - 3.0 * row);
}
