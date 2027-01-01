//! The table's model against the headless reference's rules and appendix
//! A's traces (`WAVE6.md`), each test with every platform's policy.

use super::super::keys::tests::Rng;
use super::*;
use crate::protocol::{TableCell, TableColumnSpec};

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
fn table(p: TablePolicy, count: u32, row_height: f32, viewport: f64) -> TableState {
    let mut t = TableState::new(p);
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

fn a1_the_first_mount_asks_for_the_visible_rows_once(p: TablePolicy) {
    let mut t = table(p, 1000, 24.0, 240.0);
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

fn a2_a_fling_keeps_the_top_row_where_it_landed_as_heights_arrive(p: TablePolicy) {
    let mut t = table(p, 1000, 24.0, 240.0);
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

fn a4_a_splice_in_view_asks_again_at_the_new_revision(p: TablePolicy) {
    let mut t = table(p, 100, 24.0, 240.0);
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

fn a7_the_anchor_holds_through_inserts_heights_and_a_reset(p: TablePolicy) {
    let mut t = table(p, 100, 24.0, 240.0);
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

fn a_move_carries_rows_heights_and_the_selection(p: TablePolicy) {
    let mut t = table(p, 20, 24.0, 240.0);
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

fn removed_rows_leave_the_selection_and_the_ids(p: TablePolicy) {
    let mut t = table(p, 20, 24.0, 240.0);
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

fn a_revision_that_skips_is_a_core_bug_logged_once_and_ignored(p: TablePolicy) {
    let mut t = table(p, 20, 24.0, 240.0);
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
    let mut t = table(p, 20, 24.0, 240.0);
    for _ in 0..2 {
        t.put(T, vec![row(25, 1, 24.0)]);
    }
    assert_eq!((t.held(), t.bugs.len()), (0, 1));
}

/// After a refused edit the core goes on, and the table misses all it says.
/// It says so once, and a later `Reset` brings it back, with the rows the
/// core has put since.
fn a_reset_brings_a_table_back_that_refused_an_edit(p: TablePolicy) {
    let insert = |at| RowEdit::Splice {
        at,
        removed: 0,
        inserted: 1,
    };
    let reset = |held: &[(u64, u32)]| RowEdit::Reset {
        count: 30,
        held: held.iter().map(|(id, i)| (RowId(*id), *i)).collect(),
    };
    let mut t = table(p, 20, 24.0, 240.0);
    put(&mut t, 0..3);
    // The core inserts one row at the top; the table refuses this edit, and
    // all that the core sends after it.
    t.edit(T, 2, insert(21), AnchorRule::KeepTop);
    for revision in 3..100 {
        t.edit(T, revision, insert(0), AnchorRule::KeepTop);
        t.edit(T, revision, reset(&[(77, 0)]), AnchorRule::KeepTop);
    }
    t.put(T, vec![row(0, 5, 40.0), row(29, 6, 24.0), row(28, 7, 24.0)]);
    t.release(&[RowId(1002), RowId(7)]);
    t.edit(T, 1, reset(&[]), AnchorRule::KeepTop);
    assert_eq!(t.bugs.len(), 1, "{:?}", t.bugs);
    assert_eq!((t.revision, t.count, t.held()), (1, 20, 2));
    assert_eq!(t.row(0).map(|r| r.id), Some(RowId(1000)), "still the old");

    let ended = t.edit(
        T,
        150,
        reset(&[(5, 0), (1000, 1), (6, 29)]),
        AnchorRule::KeepTop,
    );
    assert_eq!(ended, [RowId(1001)]);
    let held: Vec<(u32, u64)> = t.rows().map(|r| (r.index, r.id.0)).collect();
    assert_eq!(held, [(0, 5), (1, 1000), (29, 6)]);
    assert_eq!((t.revision, t.count, t.height_of(0)), (150, 30, 40.0));
    assert_eq!(t.index_of(RowId(6)), Some(29));
    // In step again: edits and puts work, and the next bug is logged.
    t.edit(T, 151, insert(0), AnchorRule::KeepTop);
    t.put(T, vec![row(0, 8, 24.0)]);
    assert_eq!((t.count, t.held(), t.bugs.len()), (31, 4, 1));
    t.edit(T, 153, insert(0), AnchorRule::KeepTop);
    assert_eq!((t.revision, t.bugs.len()), (151, 2));
    // In step, a `Reset` that skips is a core bug as any edit; the next one
    // is heard.
    let mut t = table(p, 20, 24.0, 240.0);
    t.edit(T, 3, reset(&[]), AnchorRule::KeepTop);
    assert_eq!((t.revision, t.bugs.len()), (1, 1));
    t.edit(T, 4, reset(&[]), AnchorRule::KeepTop);
    assert_eq!((t.revision, t.count, t.bugs.len()), (4, 30, 1));
}

/// What waits for the `Reset` is what the core holds: one row at an index,
/// each where the edits refused meanwhile have moved it, and with no height
/// once the core forgot them.
fn the_rows_waiting_for_a_reset_are_those_the_core_holds(p: TablePolicy) {
    let splice = |at, removed, inserted| RowEdit::Splice {
        at,
        removed,
        inserted,
    };
    let held = |t: &TableState| -> Vec<(u32, u64)> {
        let mut rows: Vec<_> = t.waiting.values().map(|r| (r.index, r.id.0)).collect();
        rows.sort_unstable();
        rows
    };
    let mut t = table(p, 20, 24.0, 240.0);
    t.edit(T, 3, splice(0, 0, 1), AnchorRule::KeepTop);
    for id in 100..1100 {
        t.put(T, vec![row(4, id, 24.0)]);
    }
    assert_eq!(held(&t), [(4, 1099)]);
    // Two rows change places.
    t.put(T, vec![row(5, 7, 24.0)]);
    t.put(T, vec![row(4, 7, 57.0), row(5, 1099, 24.0)]);
    assert_eq!(held(&t), [(4, 7), (5, 1099)]);
    // A row comes above them, and is put where the first one was.
    t.edit(T, 4, splice(0, 0, 1), AnchorRule::KeepTop);
    t.put(T, vec![row(4, 8, 24.0)]);
    assert_eq!(held(&t), [(4, 8), (5, 7), (6, 1099)]);
    let moved = RowEdit::Move {
        from: 4,
        count: 1,
        to: 9,
    };
    t.edit(T, 5, moved, AnchorRule::KeepTop);
    assert_eq!(held(&t), [(4, 7), (5, 1099), (9, 8)]);
    // One of the past, and one out of range: neither moves a row wrongly.
    t.edit(T, 1, splice(0, 9, 0), AnchorRule::KeepTop);
    assert_eq!(held(&t).len(), 3);
    t.edit(T, 6, splice(5, 1, 0), AnchorRule::KeepTop);
    assert_eq!(held(&t), [(4, 7), (8, 8)]);

    t.forget_heights();
    let reset = RowEdit::Reset {
        count: 30,
        held: vec![(RowId(7), 0), (RowId(8), 1)],
    };
    t.edit(T, 7, reset, AnchorRule::KeepTop);
    assert_eq!((t.revision, t.count, t.held()), (7, 30, 2));
    assert_eq!(t.height_of(0), 24.0, "the height was forgotten");
    // Out of all range, an edit is refused as any other.
    let far = |from, count, to| RowEdit::Move { from, count, to };
    t.edit(T, 9, splice(0, 0, 1), AnchorRule::KeepTop);
    for (i, edit) in [
        splice(0, 0, u32::MAX),
        far(9, 1, u32::MAX),
        far(0, u32::MAX, 5),
    ]
    .into_iter()
    .enumerate()
    {
        t.put(T, vec![row(4, 9, 24.0)]);
        t.edit(T, 10 + i as u64, edit, AnchorRule::KeepTop);
    }
    assert_eq!((t.revision, t.count), (7, 30));
}

fn a_native_selection_is_kept_with_its_lead_and_its_anchor(p: TablePolicy) {
    let mut t = table(p, 50, 24.0, 240.0);
    put(&mut t, 0..12);
    let event = t.native_selection(T, vec![RowRange::new(3, 1).unwrap()], Some(3), false);
    assert!(matches!(
        event,
        Event::RowSelectionChanged { ref ranges, lead: Some(lead), revision: 1, .. }
            if *ranges == vec![RowRange::new(3, 1).unwrap()] && lead.id == Some(RowId(1003))
    ));
    assert_eq!(t.selection_anchor, Some(3));
    // A Shift-click's range keeps the anchor where it was.
    t.native_selection(T, vec![RowRange::new(3, 4).unwrap()], Some(6), true);
    assert_eq!((t.lead, t.selection_anchor), (Some(6), Some(3)));
    // A Command-click's row is the anchor of the next Shift-click.
    t.native_selection(
        T,
        vec![RowRange::new(3, 4).unwrap(), RowRange::new(9, 1).unwrap()],
        Some(9),
        false,
    );
    assert_eq!(t.selection_anchor, Some(9));
    // Ranges come back merged and in order.
    t.native_selection(
        T,
        vec![RowRange::new(5, 1).unwrap(), RowRange::new(3, 2).unwrap()],
        Some(5),
        false,
    );
    assert_eq!(t.selection, vec![RowRange::new(3, 3).unwrap()]);
}

fn a_click_in_a_table_that_does_not_select_names_the_row(p: TablePolicy) {
    let mut t = table(p, 50, 24.0, 240.0);
    t.set_model(T, model(24.0, TableSelection::None));
    let e = t.native_selection(T, vec![RowRange::new(8, 1).unwrap()], Some(8), false);
    assert!(
        matches!(e, Event::RowSelectionChanged { ref ranges, lead: Some(lead), .. } if ranges.is_empty() && lead.index == 8)
    );
}

fn shift_click_extends_from_the_anchor_and_a_primary_click_toggles(p: TablePolicy) {
    let mut t = table(p, 50, 24.0, 240.0);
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
    t.click_selection(T, 9, p.primary);
    assert_eq!(
        t.selection,
        vec![RowRange::new(3, 4).unwrap(), RowRange::new(9, 1).unwrap()]
    );
    // The primary modifier on a selected row takes it out; the anchor is that row now.
    t.click_selection(T, 4, p.primary);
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

fn a_single_selection_ignores_the_modifiers_and_no_selection_names_the_row(p: TablePolicy) {
    let mut t = table(p, 50, 24.0, 240.0);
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

fn keys_move_extend_toggle_and_select_all_as_intents(p: TablePolicy) {
    let mut t = table(p, 50, 24.0, 240.0);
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
    // Command-A on macOS, Ctrl-A elsewhere, written out: the policy is what
    // is tested.
    let select_all = match p.backend {
        "aluminium-macos" => Modifiers::META,
        "aluminium-gtk" | "aluminium-windows" => Modifiers::CONTROL,
        other => panic!("{other}: which modifier selects all?"),
    };
    assert_eq!(
        intent(&mut t, Key::Character('a'), select_all),
        Some(SelectIntent::All)
    );
    // Ctrl-Space toggles the lead on Windows and GNOME only (§3.5); on
    // macOS it switches the input source, and Ctrl-A is not the table's.
    let macos = p == TablePolicy::APPKIT;
    assert_eq!(
        t.key(T, Key::Space, Modifiers::CONTROL, 0, 10.0),
        if macos {
            KeyOutcome::Pass
        } else {
            KeyOutcome::Send(Event::RowSelectIntent {
                id: T,
                intent: SelectIntent::ToggleLead,
            })
        }
    );
    let other = if macos {
        Modifiers::CONTROL
    } else {
        Modifiers::META
    };
    assert_eq!(
        t.key(T, Key::Character('a'), other, 0, 10.0),
        KeyOutcome::Pass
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
    // Neither in a single selection.
    t.set_model(T, model(24.0, TableSelection::Single));
    for (key, modifiers) in [
        (Key::Character('a'), select_all),
        (Key::Space, Modifiers::CONTROL),
    ] {
        assert_eq!(t.key(T, key, modifiers, 0, 10.0), KeyOutcome::Pass);
    }
}

fn typing_collects_a_prefix_until_a_pause_and_takes_space_inside_it(p: TablePolicy) {
    let mut t = table(p, 50, 24.0, 240.0);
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

fn return_is_claimed_only_while_the_table_activates(p: TablePolicy) {
    let mut t = table(p, 50, 24.0, 240.0);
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

fn sideways_keys_scroll_only_when_the_columns_are_wider_than_the_view(p: TablePolicy) {
    let mut t = table(p, 10, 24.0, 240.0);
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

fn a_click_follows_its_row_through_the_handlers_edits(p: TablePolicy) {
    let mut t = table(p, 20, 24.0, 240.0);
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

/// Two clicks that wait for their turn, the later one pressed on another row and a
/// third press under way: each has its own row, wherever it went.
fn a_kept_click_has_its_own_row_and_keys(p: TablePolicy) {
    let mut t = table(p, 20, 24.0, 240.0);
    put(&mut t, 0..20);
    let due = |row, modifiers| DueClick {
        row,
        modifiers,
        activates: false,
    };
    t.click_of(5, 1);
    let first = t.keep_click(Modifiers::CONTROL, 1).unwrap();
    t.click_of(9, 1);
    let second = t.keep_click(Modifiers::NONE, 1).unwrap();
    t.click_of(None, 1);
    let splice = |at, removed, inserted| RowEdit::Splice {
        at,
        removed,
        inserted,
    };
    t.edit(T, 2, splice(0, 0, 2), AnchorRule::KeepTop);
    let at_five = due(Some(7), Modifiers::CONTROL);
    assert_eq!(t.kept_click(first), Some(at_five));
    assert_eq!(t.take_click(first), Some(at_five));
    assert_eq!(t.take_click(first), None);
    t.edit(T, 3, splice(11, 1, 0), AnchorRule::KeepTop);
    assert_eq!(t.take_click(second), Some(due(None, Modifiers::NONE)));
    // One whose turn never came does not stand for the next one.
    t.click_of(3, 1);
    let lost = t.keep_click(Modifiers::CONTROL, 1).unwrap();
    t.click_of(4, 1);
    let next = t.keep_click(Modifiers::NONE, 1).unwrap();
    assert_eq!(t.take_click(next), Some(due(Some(4), Modifiers::NONE)));
    assert_eq!(t.kept_click(lost), None);
}

fn the_height_index_matches_a_plain_sum_through_random_edits(p: TablePolicy) {
    // A small xorshift: the same sequence on every host.
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % u64::from(n.max(1))) as u32
    };
    let mut t = table(p, 500, 20.0, 300.0);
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

fn a_million_rows_keep_whole_points_past_sixteen_million(p: TablePolicy) {
    let mut t = table(p, 1_000_000, 24.0, 600.0);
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

fn a_wanted_row_overtaken_by_an_edit_is_asked_again_at_the_new_revision(p: TablePolicy) {
    let mut t = table(p, 100, 24.0, 240.0);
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

fn scroll_to_a_row_not_held_aligns_again_once_it_comes(p: TablePolicy) {
    let mut t = table(p, 1000, 24.0, 240.0);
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
fn a_column_zero_wide_fills_the_rest_of_the_viewport(p: TablePolicy) {
    let mut t = TableState::new(p);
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

/// A row as a plain list has it: who it is, whether the table holds it, the
/// height it was given, whether it is selected.
#[derive(Clone, Debug)]
struct Plain {
    tag: u64,
    held: Option<RowId>,
    /// `None`: it has the estimate, whatever that is.
    height: Option<f32>,
    selected: bool,
}

/// A viewport over a plain list: where it is, and the row whose place on
/// the screen no edit may move, by its tag, with its distance from the top
/// edge. Worked out here, from the rows' heights one by one.
#[derive(Clone, Debug, Default)]
struct PlainView {
    offset: f64,
    anchor: Option<(u64, f64)>,
}

const PLAIN_GAP: f32 = 3.0;
const PLAIN_VIEWPORT: f64 = 200.0;

/// The top of every row, and the end of the last.
fn plain_tops(list: &[Plain], estimate: f32) -> (Vec<f64>, f64) {
    let mut end = 0.0;
    let mut tops = Vec::new();
    for (i, row) in list.iter().enumerate() {
        let top = if i == 0 {
            0.0
        } else {
            end + f64::from(PLAIN_GAP)
        };
        end = top + f64::from(row.height.unwrap_or(estimate));
        tops.push(top);
    }
    (tops, end)
}

impl PlainView {
    fn go_to(&mut self, offset: f64, list: &[Plain], estimate: f32) {
        let (_, end) = plain_tops(list, estimate);
        self.offset = offset.clamp(0.0, (end - PLAIN_VIEWPORT).max(0.0));
    }

    /// The first row any part of which is below the top edge.
    fn take_anchor(&mut self, list: &[Plain], estimate: f32) {
        let (tops, _) = plain_tops(list, estimate);
        let below = |i: &usize| {
            let height = list[*i].height.unwrap_or(estimate);
            tops[*i] + f64::from(height) > self.offset
        };
        let row = (0..list.len()).find(below).or(list.len().checked_sub(1));
        self.anchor = row.map(|i| (list[i].tag, tops[i] - self.offset));
    }

    /// The rows changed: the anchor is where it was, as far as they reach.
    fn follow(&mut self, list: &[Plain], estimate: f32) {
        let (tops, _) = plain_tops(list, estimate);
        let place = self.anchor.and_then(|(tag, distance)| {
            let at = list.iter().position(|r| r.tag == tag)?;
            Some(tops[at] - distance)
        });
        self.go_to(place.unwrap_or(self.offset), list, estimate);
        if place.is_none() {
            self.take_anchor(list, estimate);
        }
    }

    /// The anchor's row left `old`: of the rows that `stay`, the next one
    /// after it stands in for it, or else the last one before it, where it
    /// is on the screen.
    fn replace_anchor(&mut self, old: &[Plain], estimate: f32, stay: impl Fn(&Plain) -> bool) {
        let Some((tag, _)) = self.anchor else { return };
        let at = old.iter().position(|r| r.tag == tag).expect("in the list");
        if stay(&old[at]) {
            return;
        }
        let (tops, _) = plain_tops(old, estimate);
        let next = (at..old.len()).find(|i| stay(&old[*i]));
        let near = next.or_else(|| (0..at).rev().find(|i| stay(&old[*i])));
        self.anchor = near.map(|i| (old[i].tag, tops[i] - self.offset));
    }
}

/// The table against a plain list of its rows through every kind of
/// message: what it holds, its heights and tops, the row at an offset, the
/// selection, the lead, the row clicked, the rows an edit ends, and where it
/// is scrolled to, which keeps a row in its place through edits, heights and
/// new estimates.
fn random_messages_leave_the_table_as_they_leave_a_plain_list(p: TablePolicy) {
    const HEIGHTS: [f32; 3] = [20.0, 31.5, 44.0];
    for seed in 1..=40u64 {
        let mut rng = Rng::new(seed * 7919);
        let mut tag = 0u64;
        let mut fresh = |n: usize| -> Vec<Plain> {
            (0..n)
                .map(|_| {
                    tag += 1;
                    Plain {
                        tag,
                        held: None,
                        height: None,
                        selected: false,
                    }
                })
                .collect()
        };
        let mut t = TableState::new(p);
        let mut estimate = HEIGHTS[0];
        let look = |estimate| {
            let mut m = model(estimate, TableSelection::Multiple);
            m.row_gap = PLAIN_GAP;
            m
        };
        t.set_model(T, look(estimate));
        t.set_viewport(400.0, PLAIN_VIEWPORT);
        let mut list: Vec<Plain> = Vec::new();
        let mut view = PlainView::default();
        let (mut lead, mut clicked) = (None::<u64>, None::<u64>);
        let mut revision = 0u64;
        for step in 0..400 {
            let say = format!("seed {seed}, step {step}");
            let before = list.clone();
            let mut ended = Vec::new();
            let mut edit = None;
            match rng.below(10) {
                0 | 1 => {
                    // Now and then every row goes.
                    let all = rng.below(12) == 0;
                    let at = if all { 0 } else { rng.below(list.len() + 1) };
                    let removed = if all {
                        list.len()
                    } else {
                        rng.below((list.len() - at).min(6) + 1)
                    };
                    let inserted = if list.len() > 120 { 0 } else { rng.below(12) };
                    let gone = list.splice(at..at + removed, fresh(inserted));
                    ended.extend(gone.filter_map(|r| r.held));
                    edit = Some(RowEdit::Splice {
                        at: at as u32,
                        removed: removed as u32,
                        inserted: inserted as u32,
                    });
                    let stays = |r: &Plain| list.iter().any(|now| now.tag == r.tag);
                    view.replace_anchor(&before, estimate, stays);
                    // Nothing it could stay at: the new rows from the top.
                    if view.anchor.is_none() {
                        view.offset = 0.0;
                    }
                }
                2 if !list.is_empty() => {
                    let count = 1 + rng.below(list.len().min(5));
                    let from = rng.below(list.len() - count + 1);
                    let to = rng.below(list.len() - count + 1);
                    let moved: Vec<Plain> = list.drain(from..from + count).collect();
                    list.splice(to..to, moved);
                    edit = Some(RowEdit::Move {
                        from: from as u32,
                        count: count as u32,
                        to: to as u32,
                    });
                }
                3 if rng.below(4) == 0 => {
                    // Some of the held rows stay, in any order.
                    let mut next = fresh(rng.below(60) + 1);
                    let mut held = Vec::new();
                    for old in &list {
                        let Some(id) = old.held else { continue };
                        let at = rng.below(next.len());
                        let free = next[at].held.is_none();
                        if free && rng.below(2) == 0 {
                            next[at] = Plain {
                                selected: false,
                                ..old.clone()
                            };
                            held.push((id, at as u32));
                        } else {
                            ended.push(id);
                        }
                    }
                    list = next;
                    edit = Some(RowEdit::Reset {
                        count: list.len() as u32,
                        held,
                    });
                    let stays = |r: &Plain| list.iter().any(|now| now.tag == r.tag);
                    view.replace_anchor(&before, estimate, stays);
                }
                4 | 5 if !list.is_empty() => {
                    let at = rng.below(list.len());
                    let to = (at + 1 + rng.below(8)).min(list.len());
                    let mut rows = Vec::new();
                    for (i, plain) in list.iter_mut().enumerate().take(to).skip(at) {
                        // A row has one id for good, as the core gives them.
                        let id = *plain.held.get_or_insert(RowId(plain.tag));
                        let height = HEIGHTS[rng.below(3)];
                        plain.height = Some(height);
                        rows.push(row(i as u32, id.0, height));
                    }
                    t.put(T, rows);
                }
                6 => {
                    // A released row keeps its height, if it was another
                    // than the estimate.
                    let mut gone = Vec::new();
                    for plain in &mut list {
                        if plain.held.is_some() && rng.below(4) == 0 {
                            gone.extend(plain.held.take());
                            plain.height = plain.height.filter(|h| *h != estimate);
                        }
                    }
                    t.release(&gone);
                }
                7 if !list.is_empty() => {
                    let first = rng.below(list.len());
                    let count = 1 + rng.below(list.len() - first);
                    let at = first + rng.below(count);
                    for (i, plain) in list.iter_mut().enumerate() {
                        plain.selected = (first..first + count).contains(&i);
                    }
                    lead = Some(list[at].tag);
                    let range = RowRange::new(first as u32, count as u32).unwrap();
                    t.select(T, vec![range], Some(at as u32));
                    let at = rng.below(list.len());
                    clicked = Some(list[at].tag);
                    t.set_clicked(at as u32);
                }
                8 if rng.below(3) == 0 => {
                    // The rows held stay as tall as they are; of the others,
                    // one as tall as the new estimate follows it from now on.
                    let new = HEIGHTS[rng.below(3)];
                    for plain in &mut list {
                        plain.height = match plain.held {
                            Some(_) => Some(plain.height.unwrap_or(estimate)),
                            None => plain.height.filter(|h| *h != new),
                        };
                    }
                    estimate = new;
                    t.set_model(T, look(new));
                }
                _ => {
                    if rng.below(8) == 0 {
                        list.iter_mut().for_each(|r| r.height = None);
                        t.forget_heights();
                    } else {
                        let to = rng.below(4000) as f64;
                        t.scroll_to_offset(to);
                        view.go_to(to, &list, estimate);
                        view.take_anchor(&list, estimate);
                    }
                }
            }
            let reset = matches!(edit, Some(RowEdit::Reset { .. }));
            if let Some(edit) = edit {
                revision += 1;
                let mut got = t.edit(T, revision, edit, AnchorRule::KeepTop);
                got.sort();
                ended.sort();
                assert_eq!(got, ended, "{say}: the rows it ended");
            }
            assert!(t.bugs.is_empty(), "{say}: {:?}", t.bugs);
            assert_eq!(t.count as usize, list.len(), "{say}");

            let place = |tag: Option<u64>| {
                let at = list.iter().position(|r| Some(r.tag) == tag);
                at.map(|i| i as u32)
            };
            if place(lead).is_none() || reset {
                lead = None;
            }
            assert_eq!(t.lead, place(lead), "{say}: the lead");
            assert_eq!(t.clicked_now(), place(clicked), "{say}: the row clicked");
            let (tops, end) = plain_tops(&list, estimate);
            for (i, (plain, top)) in list.iter().zip(tops).enumerate() {
                let i = i as u32;
                let height = plain.height.unwrap_or(estimate);
                assert_eq!(t.row(i).map(|r| r.id), plain.held, "{say}: row {i}");
                assert_eq!(t.height_of(i), height, "{say}: the height of {i}");
                assert!((t.top_of(i) - top).abs() < 1e-6, "{say}: the top of {i}");
                assert_eq!(t.is_selected(i), plain.selected, "{say}: selected {i}");
                if let Some(id) = plain.held {
                    assert_eq!(t.index_of(id), Some(i), "{say}: {id:?}");
                }
                let middle = top + f64::from(height) / 2.0;
                assert_eq!(t.index_at(middle), i, "{say}: the row at {middle}");
            }
            assert_eq!(t.held(), list.iter().filter(|r| r.held.is_some()).count());
            assert!((t.content_height() - end).abs() < 1e-6, "{say}");
            view.follow(&list, estimate);
            assert!(
                (t.offset() - view.offset).abs() < 1e-6,
                "{say}: scrolled to {}, not {}, by {:?}",
                t.offset(),
                view.offset,
                view.anchor
            );
        }
    }
}

/// Emptied and filled again, a table keeps its topmost row in its place as
/// before: rows that come above it are above it.
fn a_table_emptied_and_filled_again_keeps_its_top_row(p: TablePolicy) {
    let mut t = table(p, 50, 24.0, 240.0);
    let splices = [(0, 50, 0), (0, 0, 40), (0, 0, 2)];
    for (i, (at, removed, inserted)) in splices.into_iter().enumerate() {
        let edit = RowEdit::Splice {
            at,
            removed,
            inserted,
        };
        t.edit(T, i as u64 + 2, edit, AnchorRule::KeepTop);
    }
    assert_eq!((t.offset(), t.anchor()), (48.0, Some((2, 0.0))));
}

/// A new estimate is for the rows whose heights are not known: the rows
/// held keep theirs, those given at the old estimate too.
fn a_new_estimate_leaves_the_heights_of_the_rows_held(p: TablePolicy) {
    let mut t = table(p, 100, 24.0, 240.0);
    t.put(T, vec![row(0, 1000, 24.0), row(1, 1001, 30.0)]);
    t.put(T, vec![row(2, 1002, 40.0)]);
    t.set_model(T, model(30.0, TableSelection::Multiple));
    let heights: Vec<f32> = (0..4).map(|i| t.height_of(i)).collect();
    assert_eq!(heights, [24.0, 30.0, 40.0, 30.0]);
    assert_eq!(t.top_of(3), 94.0);
}

/// A row that was released keeps the height it was given, until an estimate
/// equals it: then it is a row that was not measured, on every platform.
fn a_released_row_follows_an_estimate_that_equals_its_height(p: TablePolicy) {
    let mut t = table(p, 100, 24.0, 240.0);
    t.put(
        T,
        vec![row(1, 1001, 30.0), row(2, 1002, 35.0), row(3, 1003, 30.0)],
    );
    t.release(&[RowId(1001), RowId(1002)]);
    let mut heights = |estimate| {
        t.set_model(T, model(estimate, TableSelection::Multiple));
        [1, 2, 3].map(|i| t.height_of(i))
    };
    assert_eq!(heights(26.0), [30.0, 35.0, 30.0]);
    assert_eq!(heights(30.0), [30.0, 35.0, 30.0]);
    // Row 3 is held.
    assert_eq!(heights(40.0), [40.0, 35.0, 30.0]);
}

/// An edit that cannot be applied changes nothing: not the rows, and not
/// what waits for a row or follows one.
fn an_edit_that_is_refused_changes_nothing(p: TablePolicy) {
    let edits = [
        RowEdit::Splice {
            at: 3,
            removed: 98,
            inserted: 0,
        },
        RowEdit::Splice {
            at: 0,
            removed: 0,
            inserted: u32::MAX,
        },
        RowEdit::Move {
            from: 3,
            count: 5,
            to: 96,
        },
        // A row it does not hold, one out of range, one row twice, and two
        // at one place.
        RowEdit::Reset {
            count: 10,
            held: vec![(RowId(1005), 1), (RowId(1), 2)],
        },
        RowEdit::Reset {
            count: 10,
            held: vec![(RowId(1005), 10)],
        },
        RowEdit::Reset {
            count: 10,
            held: vec![(RowId(1005), 1), (RowId(1005), 2)],
        },
        RowEdit::Reset {
            count: 10,
            held: vec![(RowId(1005), 1), (RowId(1006), 1)],
        },
    ];
    for edit in edits {
        let mut t = table(p, 100, 24.0, 240.0);
        put(&mut t, 0..12);
        t.select(T, vec![RowRange::new(4, 2).unwrap()], Some(5));
        t.set_clicked(5);
        t.want(50);
        t.scroll_to_row(T, 40, RowAlign::Start);
        let before = format!(
            "{:?}",
            TableState {
                bugs: vec![],
                ..t.clone()
            }
        );
        let ended = t.edit(T, 2, edit.clone(), AnchorRule::KeepRow(RowId(1006)));
        assert_eq!((ended, t.bugs.len()), (vec![], 1), "{edit:?}");
        t.bugs.clear();
        assert!(std::mem::take(&mut t.out_of_step));
        assert_eq!(format!("{t:?}"), before, "{edit:?}");
    }
}

/// A put that cannot be applied changes nothing either, whichever of its
/// rows is wrong.
fn a_put_with_one_wrong_row_changes_nothing(p: TablePolicy) {
    let mut cells = row(8, 9, 24.0);
    cells.cells.pop();
    let wrong = [
        row(100, 9, 24.0),
        cells,
        // Held at 2.
        row(8, 1002, 24.0),
        // At the place of the first.
        row(1, 9, 24.0),
        // The first one again.
        row(8, 5, 24.0),
    ];
    for wrong in wrong {
        for first in [false, true] {
            let mut t = table(p, 100, 24.0, 240.0);
            put(&mut t, 0..3);
            let before = format!("{t:?}");
            let mut rows = vec![row(1, 5, 40.0), row(7, 6, 40.0)];
            let say = format!("{wrong:?}, first: {first}");
            rows.insert(if first { 0 } else { 2 }, wrong.clone());
            t.put(T, rows);
            assert_eq!(t.bugs.len(), 1, "{say}");
            t.bugs.clear();
            assert_eq!(format!("{t:?}"), before, "{say}");
        }
    }
    // Two rows that change places are in no wrong one.
    let mut t = table(p, 100, 24.0, 240.0);
    put(&mut t, 0..3);
    t.put(T, vec![row(1, 1002, 24.0), row(2, 1001, 24.0)]);
    let places = [1001, 1002].map(|id| t.index_of(RowId(id)));
    assert_eq!((places, t.bugs.len()), ([Some(2), Some(1)], 0));
}

/// One row cannot be in two places: the rows stay as they were.
fn a_put_that_names_a_row_twice_is_refused(p: TablePolicy) {
    let mut t = table(p, 100, 24.0, 240.0);
    put(&mut t, 0..3);
    t.put(
        T,
        vec![row(1, 1001, 40.0), row(7, 5, 24.0), row(8, 5, 24.0)],
    );
    assert_eq!((t.held(), t.bugs.len()), (3, 1));
    assert_eq!(t.height_of(1), 24.0);
    assert_eq!(t.index_of(RowId(5)), None);
}

/// A double click is two clicks of one row: if the first one's handler
/// brought another row under the pointer, the second does not activate it.
fn the_second_click_of_another_row_is_no_double_click(p: TablePolicy) {
    let edits = [
        RowEdit::Splice {
            at: 5,
            removed: 1,
            inserted: 0,
        },
        RowEdit::Splice {
            at: 5,
            removed: 1,
            inserted: 1,
        },
        RowEdit::Move {
            from: 5,
            count: 1,
            to: 9,
        },
    ];
    for edit in edits {
        let mut t = table(p, 20, 24.0, 240.0);
        put(&mut t, 0..20);
        assert_eq!(t.click_of(5, 1), 1);
        t.edit(T, 2, edit, AnchorRule::KeepTop);
        assert_eq!(t.click_of(5, 2), 0);
        // The next double click there is of the row there now.
        t.forget_clicked();
        assert_eq!((t.click_of(5, 1), t.click_of(5, 2)), (1, 2));
    }
}

/// The first click has to be of the row too: not of blank space, and not of
/// a row clicked before that.
fn a_second_click_after_one_on_no_row_is_no_double_click(p: TablePolicy) {
    let mut t = table(p, 20, 24.0, 240.0);
    put(&mut t, 0..20);
    assert_eq!(t.click_of(5, 2), 0, "nothing was clicked before");
    assert_eq!(t.click_of(5, 2), 2);
    assert_eq!(t.click_of(None, 1), 0);
    assert_eq!(t.clicked_now(), None);
    assert_eq!(t.click_of(5, 2), 0, "blank space was");
}

/// A click ends on the row it began on, if that one is still there: not on
/// another row, not on none, and not on the row that took its place.
fn a_release_off_the_row_pressed_is_no_click(p: TablePolicy) {
    let mut t = table(p, 20, 24.0, 240.0);
    put(&mut t, 0..20);
    t.click_of(3, 1);
    assert!(t.released_on(Some(3)));
    assert!(!t.released_on(Some(7)) && !t.released_on(None));
    let splice = |inserted| RowEdit::Splice {
        at: 3,
        removed: 1,
        inserted,
    };
    t.edit(T, 2, splice(1), AnchorRule::KeepTop);
    t.put(T, vec![row(3, 5, 24.0)]);
    assert!(!t.released_on(Some(3)), "replaced");
    t.click_of(3, 1);
    t.edit(T, 3, splice(0), AnchorRule::KeepTop);
    assert!(!t.released_on(Some(3)) && !t.released_on(None), "removed");
}

/// Only Shift extends: a toggling click next to the selection makes one
/// range with the old anchor in it, and is the new anchor all the same.
fn a_toggling_click_beside_the_selection_moves_the_anchor(p: TablePolicy) {
    let range = |first, count| vec![RowRange::new(first, count).unwrap()];
    let mut t = table(p, 50, 24.0, 240.0);
    t.native_selection(T, range(3, 1), Some(3), false);
    t.native_selection(T, range(3, 2), Some(4), false);
    assert_eq!(t.selection_anchor, Some(4));
    t.native_selection(T, range(4, 5), Some(8), true);
    assert_eq!(t.selection_anchor, Some(4));
    // The same clicks on a table that draws its rows.
    let mut t = table(p, 50, 24.0, 240.0);
    t.click_selection(T, 3, Modifiers::NONE);
    t.click_selection(T, 4, p.primary);
    assert_eq!(
        (t.selection.clone(), t.selection_anchor),
        (range(3, 2), Some(4))
    );
    t.click_selection(T, 8, Modifiers::SHIFT);
    assert_eq!(
        (t.selection.clone(), t.selection_anchor),
        (range(4, 5), Some(4))
    );
    // One row at a time extends nothing, whatever is held.
    t.set_model(T, model(24.0, TableSelection::Single));
    t.native_selection(T, range(9, 1), Some(9), true);
    assert_eq!(t.selection_anchor, Some(9));
}

/// Every test above, once with each platform's policy.
macro_rules! on_every_platform {
    ($($test:ident,)*) => {
        on_every_platform!(@ appkit APPKIT $($test)*);
        on_every_platform!(@ gtk GTK $($test)*);
        on_every_platform!(@ win32 WIN32 $($test)*);
    };
    (@ $platform:ident $policy:ident $($test:ident)*) => {
        mod $platform {
            $(
                #[test]
                fn $test() {
                    super::$test(super::TablePolicy::$policy);
                }
            )*
        }
    };
}

on_every_platform! {
    a1_the_first_mount_asks_for_the_visible_rows_once,
    a2_a_fling_keeps_the_top_row_where_it_landed_as_heights_arrive,
    a4_a_splice_in_view_asks_again_at_the_new_revision,
    a7_the_anchor_holds_through_inserts_heights_and_a_reset,
    a_move_carries_rows_heights_and_the_selection,
    removed_rows_leave_the_selection_and_the_ids,
    a_revision_that_skips_is_a_core_bug_logged_once_and_ignored,
    a_reset_brings_a_table_back_that_refused_an_edit,
    the_rows_waiting_for_a_reset_are_those_the_core_holds,
    a_native_selection_is_kept_with_its_lead_and_its_anchor,
    a_click_in_a_table_that_does_not_select_names_the_row,
    shift_click_extends_from_the_anchor_and_a_primary_click_toggles,
    a_single_selection_ignores_the_modifiers_and_no_selection_names_the_row,
    keys_move_extend_toggle_and_select_all_as_intents,
    typing_collects_a_prefix_until_a_pause_and_takes_space_inside_it,
    return_is_claimed_only_while_the_table_activates,
    sideways_keys_scroll_only_when_the_columns_are_wider_than_the_view,
    a_click_follows_its_row_through_the_handlers_edits,
    a_kept_click_has_its_own_row_and_keys,
    the_height_index_matches_a_plain_sum_through_random_edits,
    a_million_rows_keep_whole_points_past_sixteen_million,
    a_wanted_row_overtaken_by_an_edit_is_asked_again_at_the_new_revision,
    scroll_to_a_row_not_held_aligns_again_once_it_comes,
    a_column_zero_wide_fills_the_rest_of_the_viewport,
    random_messages_leave_the_table_as_they_leave_a_plain_list,
    a_table_emptied_and_filled_again_keeps_its_top_row,
    a_new_estimate_leaves_the_heights_of_the_rows_held,
    a_released_row_follows_an_estimate_that_equals_its_height,
    an_edit_that_is_refused_changes_nothing,
    a_put_with_one_wrong_row_changes_nothing,
    a_put_that_names_a_row_twice_is_refused,
    the_second_click_of_another_row_is_no_double_click,
    a_second_click_after_one_on_no_row_is_no_double_click,
    a_release_off_the_row_pressed_is_no_click,
    a_toggling_click_beside_the_selection_moves_the_anchor,
}
