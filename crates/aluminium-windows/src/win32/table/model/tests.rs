//! The Win32 table's model against the headless reference's rules and
//! appendix A's traces (`WAVE6.md`).

use super::*;
use aluminium_core::protocol::{TableCell, TableColumnSpec};

const T: WidgetId = WidgetId(7);

fn model(row_height: f32, selection: TableSelection) -> TableModel {
    let mut m = TableModel::new(
        vec![
            TableColumnSpec::new(ColumnId(1), "Name", 120.0),
            TableColumnSpec::new(ColumnId(2), "CPU", 60.0),
        ],
        row_height,
    );
    m.selection = selection;
    m
}

fn row(index: u32, id: u64, height: f32) -> TableRow {
    TableRow::new(
        RowId(id),
        index,
        height,
        vec![
            TableCell::text(format!("Row {index}")),
            TableCell::text("1%"),
        ],
    )
}

/// A table of `count` rows at revision 1, `viewport` points tall.
fn table(count: u32, row_height: f32, viewport: f64) -> TableState {
    let mut t = TableState::new();
    t.set_model(T, model(row_height, TableSelection::Multiple));
    t.edit(
        T,
        1,
        RowEdit::Splice {
            at: 0,
            removed: 0,
            inserted: count,
        },
        AnchorRule::KeepTop,
    );
    t.set_viewport(400.0, viewport);
    t
}

fn put(t: &mut TableState, range: std::ops::Range<u32>) {
    let rows = range
        .map(|i| row(i, 1000 + u64::from(i), t.estimate()))
        .collect();
    t.put(T, rows);
}

fn request(t: &mut TableState) -> Option<Event> {
    let mut sent = false;
    t.next_request(T, &mut sent)
}

#[test]
fn a1_the_first_mount_asks_for_the_visible_rows_once() {
    let mut t = table(1000, 24.0, 240.0);
    assert_eq!(
        request(&mut t),
        Some(Event::RowsVisible {
            id: T,
            revision: 1,
            rows: RowRange::new(0, 10).unwrap()
        })
    );
    put(&mut t, 0..15);
    t.refresh();
    // Same revision, same range: nothing more.
    assert_eq!(request(&mut t), None);
    assert!(!t.has_pending());
    let frame = t.presented().clone();
    assert_eq!(frame.rows.len(), 10);
    assert!(frame.rows.iter().all(|r| r.id.is_some()), "no placeholder");
    assert_eq!(t.misses, 0);
}

#[test]
fn a2_a_fling_keeps_the_top_row_where_it_landed_as_heights_arrive() {
    let mut t = table(1000, 24.0, 240.0);
    put(&mut t, 0..15);
    t.scroll_to_offset(t.top_of(400));
    assert_eq!(t.visible(), RowRange::new(400, 10));
    // Placeholders until the reply.
    let frame = t.presented().clone();
    assert!(frame.rows.iter().all(|r| r.id.is_none()));
    assert_eq!(t.misses, 10);
    assert!(matches!(
        request(&mut t),
        Some(Event::RowsVisible { rows, .. }) if rows == RowRange::new(400, 10).unwrap()
    ));
    let mut rows: Vec<TableRow> = (395..415)
        .map(|i| row(i, 1000 + u64::from(i), 24.0))
        .collect();
    rows[8].height = 54.0; // row 403
    t.put(T, rows);
    t.release(&(0..15).map(|i| RowId(1000 + i)).collect::<Vec<_>>());
    // Row 400 is still at the top: heights below the anchor move nothing.
    assert_eq!(t.top_of(400) - t.offset(), 0.0);
    assert_eq!(t.visible(), RowRange::new(400, 9));
    assert!(matches!(
        request(&mut t),
        Some(Event::RowsVisible { rows, .. }) if rows == RowRange::new(400, 9).unwrap()
    ));
}

#[test]
fn a4_a_splice_in_view_asks_again_at_the_new_revision() {
    let mut t = table(100, 24.0, 240.0);
    put(&mut t, 0..30);
    t.scroll_to_offset(t.top_of(10));
    let _ = request(&mut t);
    let ended = t.edit(
        T,
        2,
        RowEdit::Splice {
            at: 12,
            removed: 2,
            inserted: 2,
        },
        AnchorRule::KeepTop,
    );
    assert_eq!(ended, vec![RowId(1012), RowId(1013)]);
    // The new rows are not held yet: placeholders, never the old ones.
    assert!(t.row(12).is_none() && t.row(13).is_none());
    assert!(matches!(
        request(&mut t),
        Some(Event::RowsVisible { revision: 2, rows, .. }) if rows == RowRange::new(10, 10).unwrap()
    ));
}

#[test]
fn a7_the_anchor_holds_through_inserts_heights_and_a_reset() {
    let mut t = table(100, 24.0, 240.0);
    let mut rows: Vec<TableRow> = (0..40).map(|i| row(i, 1000 + u64::from(i), 24.0)).collect();
    rows[20].height = 90.0;
    t.put(T, rows);
    t.scroll_to_offset(t.top_of(20) + 30.0);
    assert_eq!(t.anchor(), Some((20, -30.0)));
    // Three rows inserted at 5: row 20 is 23 now, still at -30.
    t.edit(
        T,
        2,
        RowEdit::Splice {
            at: 5,
            removed: 0,
            inserted: 3,
        },
        AnchorRule::KeepTop,
    );
    assert_eq!(t.anchor(), Some((23, -30.0)));
    assert_eq!(t.top_of(23) - t.offset(), -30.0);
    // Its height forgotten and put again taller: still at -30.
    t.forget_heights();
    let mut tall = row(23, 1020, 108.0);
    tall.index = 23;
    t.put(T, vec![tall]);
    assert_eq!(t.top_of(23) - t.offset(), -30.0);
    // A reset that drops row 23 keeps the next survivor at its place.
    let place_of_24 = t.top_of(24) - t.offset();
    t.edit(
        T,
        3,
        RowEdit::Reset {
            count: 50,
            held: vec![(RowId(1021), 7)],
        },
        AnchorRule::KeepTop,
    );
    assert_eq!(t.anchor(), Some((7, place_of_24)));
    assert_eq!(t.index_of(RowId(1021)), Some(7));
    assert!(t.index_of(RowId(1020)).is_none());
}

#[test]
fn a_move_carries_rows_heights_and_the_selection() {
    let mut t = table(20, 24.0, 240.0);
    let mut rows: Vec<TableRow> = (0..20).map(|i| row(i, 1000 + u64::from(i), 24.0)).collect();
    rows[2].height = 40.0;
    t.put(T, rows);
    t.select(T, vec![RowRange::new(2, 1).unwrap()], Some(2));
    t.edit(
        T,
        2,
        RowEdit::Move {
            from: 2,
            count: 1,
            to: 10,
        },
        AnchorRule::KeepTop,
    );
    assert_eq!(t.index_of(RowId(1002)), Some(10));
    assert_eq!(t.height_of(10), 40.0);
    assert_eq!(t.height_of(2), 24.0);
    assert_eq!(t.selection, vec![RowRange::new(10, 1).unwrap()]);
    assert_eq!(t.lead, Some(10));
}

#[test]
fn removed_rows_leave_the_selection_and_the_ids() {
    let mut t = table(20, 24.0, 240.0);
    put(&mut t, 0..20);
    t.select(T, vec![RowRange::new(4, 4).unwrap()], Some(7));
    let ended = t.edit(
        T,
        2,
        RowEdit::Splice {
            at: 5,
            removed: 2,
            inserted: 0,
        },
        AnchorRule::KeepTop,
    );
    assert_eq!(ended, vec![RowId(1005), RowId(1006)]);
    assert_eq!(t.selection, vec![RowRange::new(4, 2).unwrap()]);
    assert_eq!(t.lead, Some(5));
    assert_eq!(t.count, 18);
    assert_eq!(t.index_of(RowId(1007)), Some(5));
}

#[test]
fn a_revision_that_skips_is_a_core_bug_logged_once_and_ignored() {
    let mut t = table(20, 24.0, 240.0);
    for _ in 0..2 {
        t.edit(
            T,
            5,
            RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: 1,
            },
            AnchorRule::KeepTop,
        );
    }
    assert_eq!((t.revision, t.count, t.bugs.len()), (1, 20, 1));
    t.put(T, vec![row(25, 1, 24.0)]);
    assert_eq!((t.held(), t.bugs.len()), (0, 2));
}

#[test]
fn shift_click_extends_from_the_anchor_and_ctrl_click_toggles() {
    let mut t = table(50, 24.0, 240.0);
    put(&mut t, 0..12);
    let event = t.click_selection(T, 3, Modifiers::NONE);
    assert!(
        matches!(event, Event::RowSelectionChanged { ref ranges, .. } if *ranges == vec![RowRange::new(3, 1).unwrap()])
    );
    t.click_selection(T, 6, Modifiers::SHIFT);
    assert_eq!(t.selection, vec![RowRange::new(3, 4).unwrap()]);
    // A second Shift-click extends from the same anchor, not the lead.
    t.click_selection(T, 1, Modifiers::SHIFT);
    assert_eq!(t.selection, vec![RowRange::new(1, 3).unwrap()]);
    assert_eq!(t.lead, Some(1));
    t.click_selection(T, 6, Modifiers::SHIFT);
    t.click_selection(T, 9, Modifiers::CONTROL);
    assert_eq!(
        t.selection,
        vec![RowRange::new(3, 4).unwrap(), RowRange::new(9, 1).unwrap()]
    );
    // Ctrl on a selected row takes it out; the anchor is that row now.
    t.click_selection(T, 4, Modifiers::CONTROL);
    assert_eq!(
        t.selection,
        vec![
            RowRange::new(3, 1).unwrap(),
            RowRange::new(5, 2).unwrap(),
            RowRange::new(9, 1).unwrap()
        ]
    );
    assert_eq!(t.selection_anchor, Some(4));
}

#[test]
fn a_single_selection_ignores_the_modifiers_and_no_selection_names_the_row() {
    let mut t = table(50, 24.0, 240.0);
    t.set_model(T, model(24.0, TableSelection::Single));
    t.click_selection(T, 3, Modifiers::NONE);
    t.click_selection(T, 6, Modifiers::SHIFT);
    assert_eq!(t.selection, vec![RowRange::new(6, 1).unwrap()]);
    t.set_model(T, model(24.0, TableSelection::None));
    let e = t.click_selection(T, 8, Modifiers::NONE);
    assert!(
        matches!(e, Event::RowSelectionChanged { ref ranges, lead: Some(lead), .. } if ranges.is_empty() && lead.index == 8)
    );
}

#[test]
fn keys_move_extend_toggle_and_select_all_as_intents() {
    let mut t = table(50, 24.0, 240.0);
    let intent = |t: &mut TableState, key, m| match t.key(T, key, m, 0, 10.0) {
        KeyOutcome::Send(Event::RowSelectIntent { intent, .. }) => Some(intent),
        _ => None,
    };
    assert_eq!(
        intent(&mut t, Key::ArrowDown, Modifiers::NONE),
        Some(SelectIntent::Move {
            step: RowStep::Down,
            extend: false
        })
    );
    assert_eq!(
        intent(&mut t, Key::ArrowDown, Modifiers::SHIFT),
        Some(SelectIntent::Move {
            step: RowStep::Down,
            extend: true
        })
    );
    // A page is the rows wholly in view: 10 of 24 points in 240.
    assert_eq!(
        intent(&mut t, Key::PageDown, Modifiers::NONE),
        Some(SelectIntent::Move {
            step: RowStep::PageDown(10),
            extend: false
        })
    );
    assert_eq!(
        intent(&mut t, Key::Space, Modifiers::CONTROL),
        Some(SelectIntent::ToggleLead)
    );
    assert_eq!(
        intent(&mut t, Key::Character('a'), Modifiers::CONTROL),
        Some(SelectIntent::All)
    );
    // Escape and plain Space are not the table's.
    assert_eq!(
        t.key(T, Key::Escape, Modifiers::NONE, 0, 10.0),
        KeyOutcome::Pass
    );
    assert_eq!(
        t.key(T, Key::Space, Modifiers::NONE, 0, 10.0),
        KeyOutcome::Pass
    );
    // Ctrl-Space and Ctrl-A only in a multiple selection.
    t.set_model(T, model(24.0, TableSelection::Single));
    assert_eq!(
        t.key(T, Key::Space, Modifiers::CONTROL, 0, 10.0),
        KeyOutcome::Pass
    );
}

#[test]
fn typing_collects_a_prefix_until_a_pause_and_takes_space_inside_it() {
    let mut t = table(50, 24.0, 240.0);
    let typed = |o: KeyOutcome| match o {
        KeyOutcome::Send(Event::TableTypeSelect { text, .. }) => text,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        typed(t.key(T, Key::Character('m'), Modifiers::NONE, 100, 10.0)),
        "m"
    );
    assert_eq!(
        typed(t.key(T, Key::Character('a'), Modifiers::NONE, 300, 10.0)),
        "ma"
    );
    assert_eq!(
        typed(t.key(T, Key::Space, Modifiers::NONE, 400, 10.0)),
        "ma "
    );
    let later = 400 + TYPE_SELECT_PAUSE_MS;
    assert_eq!(
        typed(t.key(T, Key::Character('x'), Modifiers::NONE, later, 10.0)),
        "x"
    );
    // After a pause Space is not part of a prefix.
    assert_eq!(
        t.key(
            T,
            Key::Space,
            Modifiers::NONE,
            later + TYPE_SELECT_PAUSE_MS,
            10.0
        ),
        KeyOutcome::Pass
    );
}

#[test]
fn return_is_claimed_only_while_the_table_activates() {
    let mut t = table(50, 24.0, 240.0);
    put(&mut t, 0..12);
    t.select(T, vec![RowRange::new(4, 1).unwrap()], Some(4));
    assert_eq!(
        t.key(T, Key::Enter, Modifiers::NONE, 0, 10.0),
        KeyOutcome::Pass
    );
    t.activates = true;
    assert_eq!(
        t.key(T, Key::Enter, Modifiers::NONE, 0, 10.0),
        KeyOutcome::Send(Event::RowsActivated {
            id: T,
            revision: 1,
            targets: ActivationTargets::Row(RowRef::new(4, Some(RowId(1004))))
        })
    );
    t.select(T, vec![RowRange::new(2, 3).unwrap()], Some(4));
    assert!(matches!(
        t.key(T, Key::Enter, Modifiers::NONE, 0, 10.0),
        KeyOutcome::Send(Event::RowsActivated {
            targets: ActivationTargets::Ranges(_),
            ..
        })
    ));
}

#[test]
fn sideways_keys_scroll_only_when_the_columns_are_wider_than_the_view() {
    let mut t = table(10, 24.0, 240.0);
    assert_eq!(
        t.key(T, Key::ArrowRight, Modifiers::NONE, 0, 10.0),
        KeyOutcome::Pass
    );
    t.set_viewport(100.0, 240.0);
    assert_eq!(
        t.key(T, Key::ArrowRight, Modifiers::NONE, 0, 10.0),
        KeyOutcome::ScrollSideways(10.0)
    );
    assert!(t.scroll_sideways_to(500.0));
    assert_eq!(t.sideways(), 80.0);
}

#[test]
fn a_click_follows_its_row_through_the_handlers_edits() {
    let mut t = table(20, 24.0, 240.0);
    put(&mut t, 0..20);
    t.set_clicked(5);
    t.edit(
        T,
        2,
        RowEdit::Splice {
            at: 0,
            removed: 0,
            inserted: 2,
        },
        AnchorRule::KeepTop,
    );
    assert_eq!(t.clicked_now(), Some(7));
    t.edit(
        T,
        3,
        RowEdit::Splice {
            at: 7,
            removed: 1,
            inserted: 0,
        },
        AnchorRule::KeepTop,
    );
    assert_eq!(t.clicked_now(), None);
}

#[test]
fn the_height_index_matches_a_plain_sum_through_random_edits() {
    // A small xorshift: the same sequence on every host.
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % u64::from(n.max(1))) as u32
    };
    let mut t = table(500, 20.0, 300.0);
    let mut reference: Vec<f32> = vec![20.0; 500];
    let mut revision = 1;
    let mut id = 10_000u64;
    for _ in 0..400 {
        match next(4) {
            0 => {
                let index = next(t.count);
                let height = [20.0, 31.5, 44.0][next(3) as usize];
                id += 1;
                t.put(T, vec![row(index, id, height)]);
                reference[index as usize] = height;
            }
            1 => {
                let at = next(t.count);
                let removed = next((t.count - at).min(5));
                let inserted = next(5);
                revision += 1;
                t.edit(
                    T,
                    revision,
                    RowEdit::Splice {
                        at,
                        removed,
                        inserted,
                    },
                    AnchorRule::KeepTop,
                );
                let (at, removed) = (at as usize, removed as usize);
                reference.splice(
                    at..at + removed,
                    std::iter::repeat_n(20.0, inserted as usize),
                );
            }
            2 => {
                let count = next(3) + 1;
                let from = next(t.count - count + 1);
                let to = next(t.count - count + 1);
                revision += 1;
                t.edit(
                    T,
                    revision,
                    RowEdit::Move { from, count, to },
                    AnchorRule::KeepTop,
                );
                let moved: Vec<f32> = reference
                    .drain(from as usize..(from + count) as usize)
                    .collect();
                reference.splice(to as usize..to as usize, moved);
            }
            _ => {
                let i = next(t.count + 1);
                let plain: f64 = reference[..i as usize].iter().map(|h| f64::from(*h)).sum();
                assert!((t.top_of(i) - plain).abs() < 1e-6, "top of {i}");
            }
        }
        assert_eq!(t.count as usize, reference.len());
    }
    let total: f64 = reference.iter().map(|h| f64::from(*h)).sum();
    assert!((t.content_height() - total).abs() < 1e-6);
}

#[test]
fn a_million_rows_keep_whole_points_past_sixteen_million() {
    let mut t = table(1_000_000, 24.0, 600.0);
    let last = t.top_of(999_999);
    assert_eq!(last, 23_999_976.0);
    t.scroll_to_offset(t.max_offset());
    let visible = t.visible().unwrap();
    assert_eq!(visible.first + visible.count, 1_000_000);
    assert_eq!(t.row_at(599.0), Some(999_999));
    // A lookup is a binary search: a few thousand of them are instant.
    let start = std::time::Instant::now();
    for i in 0..5000u32 {
        let _ = t.index_at(f64::from(i) * 4_799.0);
    }
    assert!(start.elapsed() < std::time::Duration::from_secs(1));
}

#[test]
fn a_wanted_row_overtaken_by_an_edit_is_asked_again_at_the_new_revision() {
    let mut t = table(100, 24.0, 240.0);
    put(&mut t, 0..15);
    let _ = request(&mut t);
    t.want(50);
    assert_eq!(
        request(&mut t),
        Some(Event::RowWanted {
            id: T,
            revision: 1,
            index: 50
        })
    );
    // The reply was an edit, not the row.
    t.edit(
        T,
        2,
        RowEdit::Splice {
            at: 0,
            removed: 0,
            inserted: 1,
        },
        AnchorRule::KeepTop,
    );
    t.begin_round();
    let mut sent = false;
    assert_eq!(
        t.next_request(T, &mut sent),
        Some(Event::RowWanted {
            id: T,
            revision: 2,
            index: 51
        })
    );
}

#[test]
fn scroll_to_a_row_not_held_aligns_again_once_it_comes() {
    let mut t = table(1000, 24.0, 240.0);
    t.scroll_to_row(T, 500, RowAlign::Center);
    let estimated = t.offset();
    let mut tall: Vec<TableRow> = (490..510)
        .map(|i| row(i, 1000 + u64::from(i), 60.0))
        .collect();
    tall.iter_mut().for_each(|r| r.height = 60.0);
    t.put(T, tall);
    t.refresh();
    let top = t.top_of(500) - t.offset();
    assert!((top - (120.0 - 30.0)).abs() < 1e-9, "centred: {top}");
    assert!(t.offset() != estimated);
}

/// A column 0 points wide (a list's one column) fills what the others
/// leave of the viewport, and follows the viewport's width.
#[test]
fn a_column_zero_wide_fills_the_rest_of_the_viewport() {
    let mut t = TableState::new();
    t.set_model(
        T,
        TableModel::new(vec![TableColumnSpec::new(ColumnId(1), "", 0.0)], 24.0),
    );
    t.set_viewport(300.0, 200.0);
    assert_eq!(t.width_of(0), 300.0);
    assert_eq!(t.columns_width(), 300.0);
    assert_eq!(t.max_sideways(), 0.0);
    t.set_viewport(280.0, 200.0);
    assert_eq!(t.width_of(0), 280.0);
    let mut m = model(24.0, TableSelection::Single);
    m.columns
        .push(TableColumnSpec::new(ColumnId(3), "Notes", 0.0));
    t.set_model(T, m);
    assert_eq!(t.width_of(2), 100.0);
    assert_eq!(t.column_x(ColumnId(3)), 180.0);
    // Narrower than the fixed columns: the filling one keeps its minimum.
    t.set_viewport(100.0, 200.0);
    assert_eq!(t.width_of(2), 0.0);
    assert_eq!(t.width_of(0), 120.0);
}
