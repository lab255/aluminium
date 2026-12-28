//! How a table's columns share its width.

use crate::components::content::columns::{Column, Widths};

fn flexible(min: f32, ideal: f32, max: Option<f32>) -> Column {
    Column {
        min,
        width: ideal,
        max,
        flexible: true,
    }
}

fn fixed(width: f32) -> Column {
    Column {
        min: width,
        width,
        max: Some(width),
        flexible: false,
    }
}

#[test]
fn flexible_columns_share_what_the_others_leave() {
    let columns = [
        flexible(50.0, 100.0, None),
        fixed(80.0),
        flexible(50.0, 60.0, None),
    ];
    let at = |room| Widths::default().in_room(&columns, &[], room);
    assert_eq!(at(0.0), [100.0, 80.0, 60.0], "not laid out: their own");
    assert_eq!(at(340.0), [150.0, 80.0, 110.0]);
    assert_eq!(at(341.0), [151.0, 80.0, 110.0], "whole points");
    assert_eq!(at(340.5), [150.0, 80.0, 110.5], "and the fraction");
    assert_eq!(at(210.0), [80.0, 80.0, 50.0], "to the least width");
    assert_eq!(at(100.0), [50.0, 80.0, 50.0], "then it scrolls");
}

/// The columns end at the table's edge also where their own widths are
/// fractions, whichever of them have room.
#[test]
fn fractions_are_shared_too() {
    let sum = |columns: &[Column], room| {
        let widths = Widths::default().in_room(columns, &[], room);
        (widths.iter().sum::<f32>() - room).abs()
    };
    let own = flexible(50.0, 100.1, None);
    for room in [402.0, 200.0, 170.0, 333.3] {
        assert!(sum(&[own; 2], room) < 0.001, "{room}");
        assert!(sum(&[own; 3], room) < 0.001, "{room}");
    }
    // The last has room for a part of a point only.
    let full = flexible(50.0, 100.1, Some(100.4));
    assert!(sum(&[own, full], 402.0) < 0.001);
    let least = flexible(99.9, 100.1, None);
    assert!(sum(&[own, least], 190.0) < 0.001);
}

#[test]
fn a_column_at_its_most_leaves_the_rest_to_the_others() {
    let columns = [
        flexible(50.0, 100.0, Some(120.0)),
        flexible(50.0, 100.0, None),
    ];
    let at = |room| Widths::default().in_room(&columns, &[], room);
    assert_eq!(at(300.0), [120.0, 180.0]);
    let capped = [columns[0], columns[0]];
    assert_eq!(
        Widths::default().in_room(&capped, &[], 300.0),
        [120.0, 120.0],
        "both at their most: the rest is free"
    );
}

/// Drag column `at` to `width` as the table does: the width is the
/// column's own from then on.
fn drag(
    w: &mut Widths,
    columns: &mut [Column],
    layout: &mut Vec<(String, f32)>,
    (at, width): (usize, f32),
    room: f32,
) -> Vec<f32> {
    let order: Vec<usize> = (0..columns.len()).collect();
    layout.retain(|(c, _)| *c != at.to_string());
    layout.push((at.to_string(), width));
    columns[at].width = width;
    columns[at].flexible = false;
    w.resized(columns, &order, at, width, layout);
    w.in_room(columns, layout, room)
}

#[test]
fn a_users_width_stays_and_the_columns_after_it_make_room() {
    let mut columns = [flexible(50.0, 100.0, None); 4];
    let (mut w, mut layout) = (Widths::default(), Vec::new());
    assert_eq!(w.in_room(&columns, &layout, 400.0), [100.0; 4]);
    let mut to = |at, room| drag(&mut w, &mut columns, &mut layout, at, room);
    assert_eq!(to((1, 140.0), 400.0), [100.0, 140.0, 80.0, 80.0]);
    assert_eq!(to((1, 90.0), 400.0), [100.0, 90.0, 105.0, 105.0]);
    // The ones after it are at their least: those before give way
    // before the last column leaves the table.
    assert_eq!(to((1, 220.0), 400.0), [80.0, 220.0, 50.0, 50.0]);
    assert_eq!(to((1, 300.0), 400.0), [50.0, 300.0, 50.0, 50.0], "scrolls");
    assert_eq!(to((1, 100.0), 400.0), [50.0, 100.0, 125.0, 125.0]);
    // A new table width is shared by all but the user's.
    assert_eq!(
        w.in_room(&columns, &layout, 460.0),
        [70.0, 100.0, 145.0, 145.0]
    );
    assert_eq!(
        w.in_room(&columns, &layout, 340.0),
        [50.0, 100.0, 95.0, 95.0]
    );
    assert_eq!(
        w.in_room(&columns, &layout, 400.0),
        [50.0, 100.0, 125.0, 125.0]
    );
    // The app forgets the user's width: as at first.
    let columns = [flexible(50.0, 100.0, None); 4];
    assert_eq!(w.in_room(&columns, &[], 400.0), [100.0; 4]);
}

#[test]
fn room_the_user_leaves_after_the_last_column_stays_free() {
    let mut columns = [flexible(50.0, 100.0, None), flexible(50.0, 100.0, None)];
    let (mut w, mut layout) = (Widths::default(), Vec::new());
    w.in_room(&columns, &layout, 200.0);
    let shown = drag(&mut w, &mut columns, &mut layout, (1, 60.0), 200.0);
    assert_eq!(shown, [100.0, 60.0], "the first does not move");
    assert_eq!(w.in_room(&columns, &layout, 180.0), [100.0, 60.0]);
    assert_eq!(w.in_room(&columns, &layout, 140.0), [80.0, 60.0]);
    assert_eq!(w.in_room(&columns, &layout, 230.0), [130.0, 60.0]);
}

#[test]
fn a_column_that_fits_its_content_grows_at_the_flexible_ones_cost() {
    let fit = |w| Column {
        max: None,
        flexible: false,
        ..fixed(w)
    };
    let mut columns = [flexible(50.0, 100.0, None), fit(40.0), fixed(50.0)];
    let (mut w, mut layout) = (Widths::default(), Vec::new());
    assert_eq!(w.in_room(&columns, &layout, 300.0), [210.0, 40.0, 50.0]);
    columns[1].width = 70.0;
    assert_eq!(w.in_room(&columns, &layout, 300.0), [180.0, 70.0, 50.0]);
    drag(&mut w, &mut columns, &mut layout, (2, 60.0), 300.0);
    columns[1].width = 90.0;
    assert_eq!(w.in_room(&columns, &layout, 300.0), [150.0, 90.0, 60.0]);
}
