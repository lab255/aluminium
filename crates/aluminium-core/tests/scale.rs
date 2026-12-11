//! Window scale factors and device-pixel edge snapping.

mod common;
use aluminium_core::Rect;
use common::*;

/// Device pixels of a logical coordinate at `scale`, asserting that it lies
/// on the pixel grid.
fn pixels(value: f32, scale: f32) -> i64 {
    let px = value * scale;
    assert!(
        (px - px.round()).abs() < 1e-3,
        "{value} is not a multiple of 1/{scale} ({px} device pixels)"
    );
    px.round() as i64
}

/// Three equal columns that do not divide the window width evenly.
fn thirds() -> impl Fn() -> View {
    || {
        Row::new()
            .padding(0.5)
            .child(Surface::new().grow().height(20.25))
            .child(Surface::new().grow().height(20.25))
            .child(Surface::new().grow().height(20.25))
            .into()
    }
}

fn frames_in_order(ui: &HeadlessUi) -> Vec<Rect> {
    ui.native_children(NativeParent::Window(WindowId(1)))
        .into_iter()
        .map(|id| ui.widget(id).frame)
        .collect()
}

#[test]
fn at_scale_one_and_a_half_edges_snap_to_device_pixels_and_neighbours_touch() {
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", thirds()).size(401.0, 300.0)));
    ui.set_scale(WindowId(1), 1.5);
    let frames = frames_in_order(&ui);
    assert_eq!(frames.len(), 3);
    for f in &frames {
        for edge in [f.x, f.y, f.x + f.width, f.y + f.height] {
            pixels(edge, 1.5);
        }
    }
    for pair in frames.windows(2) {
        assert_eq!(
            pixels(pair[0].x + pair[0].width, 1.5),
            pixels(pair[1].x, 1.5),
            "adjacent frames share an edge: {pair:?}"
        );
    }
    // The padding (0.5pt = 0.75 device px) snaps to a whole device pixel.
    assert_eq!(pixels(frames[0].x, 1.5), 1);
    // The row fills the window minus padding: 401 - 1 = 400pt = 600 px,
    // starting at device pixel 1.
    assert_eq!(pixels(frames[2].x + frames[2].width, 1.5), 1 + 600);
}

#[test]
fn at_scale_one_edges_are_whole_points() {
    let ui = HeadlessUi::new(App::new().window(Window::new("t", thirds()).size(401.0, 300.0)));
    let frames = frames_in_order(&ui);
    for f in &frames {
        for v in [f.x, f.y, f.width, f.height] {
            assert_eq!(v, v.round(), "{f:?}");
        }
    }
    for pair in frames.windows(2) {
        assert_eq!(pair[0].x + pair[0].width, pair[1].x);
    }
}

#[test]
fn a_scale_change_resends_only_the_frames_that_move() {
    let core = UiCore::new(
        App::new().window(
            Window::new("t", || {
                Column::new()
                    .child(Surface::new().width(10.0).height(10.0))
                    .child(Surface::new().width(10.0).height(10.3))
                    .into()
            })
            .size(100.0, 100.0),
        ),
    );
    core.init();
    // Scale 2: the 10pt surface stays put; the 10.3pt one snaps to 10.5.
    let batch = core.handle_event(Event::WindowScaleChanged {
        window: WindowId(1),
        scale: 2.0,
    });
    let frames: Vec<Rect> = batch
        .iter()
        .filter_map(|m| match m {
            Mutation::SetFrame { frame, .. } => Some(*frame),
            _ => None,
        })
        .collect();
    assert_eq!(frames, vec![Rect::new(0.0, 10.0, 10.0, 10.5)]);
    // An unchanged or invalid scale is ignored.
    for scale in [2.0, 0.0, -1.0, f32::NAN] {
        let batch = core.handle_event(Event::WindowScaleChanged {
            window: WindowId(1),
            scale,
        });
        assert!(batch.is_empty(), "scale {scale}");
    }
}

#[test]
fn surface_content_snaps_in_window_space() {
    // A surface at a fractional offset: its children's edges land on the
    // window's device-pixel grid too, not just relative to the surface.
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("t", || {
                Column::new()
                    .padding(0.4)
                    .child(
                        Surface::new()
                            .padding(0.7)
                            .child(Surface::new().width(10.2).height(10.2)),
                    )
                    .into()
            })
            .size(100.0, 100.0),
        ),
    );
    ui.set_scale(WindowId(1), 3.0);
    let outer = ui.native_children(NativeParent::Window(WindowId(1)))[0];
    let inner = ui.native_children(NativeParent::SurfaceContent(outer))[0];
    let (o, i) = (ui.widget(outer).frame, ui.widget(inner).frame);
    for edge in [i.x, i.y, i.x + i.width, i.y + i.height] {
        pixels(o.x + edge, 3.0);
    }
    // 0.4 + 0.7 = 1.1pt = 3.3 device px -> 3; the surface's own 0.4pt
    // origin (1.2 px -> 1) is subtracted.
    assert_eq!(pixels(o.x, 3.0), 1);
    assert_eq!(pixels(o.x + i.x, 3.0), 3);
}

/// Astra's reproduction: the second and third surfaces' shared edge is
/// reached by differently ordered `f32` sums that straddle a rounding tie
/// at device pixel 7.5.
#[test]
fn neighbours_share_an_edge_when_their_raw_edges_straddle_a_rounding_tie() {
    let mut ui = app(|| {
        Column::new()
            .padding(0.1)
            .child(
                Row::new()
                    .child(Surface::new().width(1.3).height(8.0))
                    .child(Surface::new().width(3.6).height(8.0))
                    .child(Surface::new().width(20.0).height(8.0)),
            )
            .into()
    });
    ui.set_scale(WindowId(1), 1.5);
    let frames = frames_in_order(&ui);
    for pair in frames.windows(2) {
        assert_eq!(
            pixels(pair[0].x + pair[0].width, 1.5),
            pixels(pair[1].x, 1.5),
            "{pair:?}"
        );
    }
}

/// A tiny deterministic generator (xorshift64*), so the property test needs
/// no dependency and every failure is reproducible from its seed.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// A value in `[0, max_tenths / 10]` with one decimal, the kind of
    /// number layouts are written with and the kind that lands on ties.
    fn tenths(&mut self, max_tenths: u64) -> f32 {
        (self.next() % (max_tenths + 1)) as f32 / 10.0
    }
}

/// Device pixels of every edge of `f`, asserting each lies on the grid.
fn device_frame(f: Rect, scale: f32, case: &str) -> [i64; 4] {
    [f.x, f.y, f.x + f.width, f.y + f.height].map(|edge| {
        let px = edge * scale;
        assert!(
            (px - px.round()).abs() < 1e-3,
            "{case}: edge {edge} of {f:?} is off the pixel grid"
        );
        px.round() as i64
    })
}

/// Property, over randomized widths, heights and paddings at fractional and
/// whole scales:
/// * every edge is a device pixel;
/// * widgets that touch in the layout touch on screen, including across
///   levels (a surface filling a virtual column touches the next sibling);
/// * unrelated widgets *before* the tested row (with arbitrary non-integer
///   widths) cannot change that, and resizing them leaves every widget whose
///   own layout did not change on exactly the same device pixels.
///
/// The tested row sits beside a nested surface holding a column, so both
/// axes, a fractional native-parent origin and frames relative to it are
/// covered.
#[test]
fn randomized_layouts_snap_every_edge_and_keep_neighbours_touching() {
    for scale in [1.25_f32, 1.5, 1.75, 2.0] {
        for seed in 1..=150_u64 {
            let mut rng =
                Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(scale.to_bits()));
            // Arbitrary non-integer widths, like Astra's 4.993333.
            let awkward = |rng: &mut Rng| 0.1 + (rng.next() % 200_000) as f32 / 10_000.0;
            let unrelated_count = 1 + (rng.next() % 3) as usize;
            let first: Vec<f32> = (0..unrelated_count + 1)
                .map(|_| awkward(&mut rng))
                .collect();
            let second: Vec<f32> = (0..unrelated_count + 1)
                .map(|_| awkward(&mut rng))
                .collect();
            let outer = rng.tenths(30);
            let inner = rng.tenths(30);
            let widths: Vec<f32> = (0..5).map(|_| 0.1 + rng.tenths(400)).collect();
            let wrapped: Vec<bool> = (0..5).map(|_| rng.next().is_multiple_of(3)).collect();
            let heights: Vec<f32> = (0..4).map(|_| 0.1 + rng.tenths(300)).collect();
            let nested_x = 0.1 + rng.tenths(50);
            let case = format!(
                "scale {scale}, seed {seed}: unrelated {first:?} then {second:?}, \
                 outer {outer}, inner {inner}, widths {widths:?}, wrapped {wrapped:?}, \
                 heights {heights:?}, nested at {nested_x}"
            );
            let unrelated = signal(first.clone());
            let (w, wr, h) = (widths.clone(), wrapped.clone(), heights.clone());
            let mut ui = HeadlessUi::new(
                App::new().window(
                    Window::new("t", move || {
                        let mut row = Row::new().padding(inner);
                        for (&width, &wrap) in w.iter().zip(&wr) {
                            let surface = Surface::new().width(width).height(8.0);
                            row = if wrap {
                                row.child(Column::new().child(surface))
                            } else {
                                row.child(surface)
                            };
                        }
                        let mut column = Column::new().padding(inner);
                        for &height in &h {
                            column = column.child(Surface::new().width(10.0).height(height));
                        }
                        Column::new()
                            .padding(outer)
                            // Unrelated widgets before the tested row: a row
                            // of surfaces, then a lone surface, all 8pt high.
                            .child(Dyn::new(move || {
                                let widths = unrelated.get();
                                let (lone, rest) = widths.split_last().expect("widths");
                                Column::new()
                                    .child(Row::new().children(
                                        rest.iter().map(|&w| Surface::new().width(w).height(8.0)),
                                    ))
                                    .child(Surface::new().width(*lone).height(8.0))
                                    .into()
                            }))
                            .child(row)
                            .child(
                                Row::new()
                                    .child(Column::new().width(nested_x))
                                    .child(Surface::new().child(column)),
                            )
                            .into()
                    })
                    .size(500.0, 400.0),
                ),
            );
            ui.set_scale(WindowId(1), scale);

            let tested = |ui: &HeadlessUi| {
                let top = ui.native_children(NativeParent::Window(WindowId(1)));
                assert_eq!(top.len(), unrelated_count + 1 + widths.len() + 1, "{case}");
                let row: Vec<[i64; 4]> = top[unrelated_count + 1..top.len() - 1]
                    .iter()
                    .map(|&id| device_frame(ui.widget(id).frame, scale, &case))
                    .collect();
                let holder = *top.last().expect("holder");
                let mut nested = vec![device_frame(ui.widget(holder).frame, scale, &case)];
                nested.extend(
                    ui.native_children(NativeParent::SurfaceContent(holder))
                        .into_iter()
                        .map(|id| device_frame(ui.widget(id).frame, scale, &case)),
                );
                for &id in &top[..=unrelated_count] {
                    device_frame(ui.widget(id).frame, scale, &case);
                }
                (row, nested)
            };

            let (row, nested) = tested(&ui);
            for pair in row.windows(2) {
                assert_eq!(pair[0][2], pair[1][0], "{case}: row neighbours {pair:?}");
            }
            for pair in nested[1..].windows(2) {
                assert_eq!(pair[0][3], pair[1][1], "{case}: column neighbours {pair:?}");
            }

            // Resize only the unrelated widgets: nothing else may move.
            unrelated.set(second.clone());
            ui.flush();
            assert_eq!(
                tested(&ui),
                (row, nested),
                "{case}: unrelated resize moved a widget"
            );
        }
    }
}

/// Astra's re-review reproduction: an unrelated surface above the row,
/// with widths that put the shared edge's two raw sums on either side of a
/// tie, must not change whether the row's neighbours touch.
#[test]
fn an_unrelated_earlier_widget_cannot_split_a_shared_edge() {
    for near in [(7.5_f32 - 0.01) / 1.5, (7.5_f32 + 0.01) / 1.5] {
        for delta in -8..=8 {
            let width = f32::from_bits((near.to_bits() as i64 + delta) as u32);
            let mut ui = app(move || {
                Column::new()
                    .child(Surface::new().width(width).height(8.0))
                    .child(
                        Column::new().padding(0.1).child(
                            Row::new()
                                .child(Surface::new().width(1.3).height(8.0))
                                .child(Surface::new().width(3.6).height(8.0))
                                .child(Surface::new().width(20.0).height(8.0)),
                        ),
                    )
                    .into()
            });
            ui.set_scale(WindowId(1), 1.5);
            let ids = ui.native_children(NativeParent::Window(WindowId(1)));
            let (f, g) = (ui.widget(ids[2]).frame, ui.widget(ids[3]).frame);
            assert_eq!(
                pixels(f.x + f.width, 1.5),
                pixels(g.x, 1.5),
                "unrelated width {width:?}: {f:?} {g:?}"
            );
        }
    }
}

/// Astra's re-review reproduction: a 10.504pt surface keeps its 11 device
/// pixels when only the widget above it changes width.
#[test]
fn a_stationary_widget_keeps_its_frame_when_an_unrelated_one_changes() {
    let w = signal(10.496_f32);
    let mut ui = app(move || {
        Column::new()
            .child(Dyn::new(move || {
                Surface::new().width(w.get()).height(4.0).into()
            }))
            .child(Surface::new().width(10.504).height(4.0).test_id("fixed"))
            .into()
    });
    let id = ui.find_by_test_id("fixed").unwrap();
    let original = ui.widget(id).frame;
    assert_eq!(original, Rect::new(0.0, 4.0, 11.0, 4.0));
    w.set(9.0);
    ui.flush();
    assert_eq!(ui.widget(id).frame, original);
}

/// Device pixel of a snapped coordinate, without the grid assertion.
fn px(value: f32, scale: f32) -> i64 {
    (value * scale).round() as i64
}

/// The frames of the window's top-level widgets with these test ids.
fn by_test_id(ui: &HeadlessUi, ids: &[&str]) -> Vec<Rect> {
    ids.iter()
        .map(|id| ui.widget(ui.find_by_test_id(id).expect("test id")).frame)
        .collect()
}

/// Astra: taffy reaches the shared edge as `padding + (margin + width)` for
/// the first surface and `(padding + margin) + width` for the second, which
/// differ in the last bit and straddle a tie at scale 1.5.
#[test]
fn a_leading_margin_does_not_split_the_shared_edge() {
    let mut ui = app(|| {
        Row::new()
            .padding(0.1)
            .child(Surface::new().width(2.8).height(8.0).margin(Edges {
                left: 0.1,
                ..Default::default()
            }))
            .child(Surface::new().width(12.0).height(8.0))
            .into()
    });
    ui.set_scale(WindowId(1), 1.5);
    let frames = frames_in_order(&ui);
    let (a, b) = (frames[0], frames[1]);
    assert_eq!(px(a.x + a.width, 1.5), px(b.x, 1.5), "{a:?} | {b:?}");
}

/// Astra: centre and end justification compute the shared edge through
/// their own sums.
#[test]
fn centred_and_end_justified_neighbours_share_an_edge() {
    for (justify, first, second) in [(Justify::Center, 2.1, 13.5), (Justify::End, 2.0, 12.3)] {
        let mut ui = app(move || {
            Row::new()
                .justify(justify)
                .padding(0.1)
                .width(29.4)
                .child(Surface::new().width(first).height(8.0))
                .child(Surface::new().width(second).height(8.0))
                .into()
        });
        ui.set_scale(WindowId(1), 1.5);
        let frames = frames_in_order(&ui);
        let (a, b) = (frames[0], frames[1]);
        assert_eq!(
            px(a.x + a.width, 1.5),
            px(b.x, 1.5),
            "{justify:?}: {a:?} | {b:?}"
        );
    }
}

/// Astra: a zero-width surface at the end of an end-justified row, after a
/// 0.1pt sibling, received a width of -0.8pt at scale 1.25. Zero stays zero.
#[test]
fn a_zero_width_end_aligned_child_stays_zero_wide() {
    for (row_width, scale) in [(2.7, 1.25), (10.9, 1.5)] {
        let mut ui = app(move || {
            Row::new()
                .child(Surface::new().width(0.1).height(8.0))
                .child(
                    Row::new()
                        .width(row_width)
                        .justify(Justify::End)
                        .child(Surface::new().width(0.0).height(8.0).test_id("zero")),
                )
                .into()
        });
        ui.set_scale(WindowId(1), scale);
        let zero = by_test_id(&ui, &["zero"])[0];
        assert_eq!(zero.width, 0.0, "{row_width} at {scale}: {zero:?}");
    }
}

/// Astra: an empty 2.7pt scroll at y = 0.1 reported content one device pixel
/// taller than its viewport, a phantom overflow. Viewport and content share
/// one edge computation.
#[test]
fn an_empty_scroll_reports_content_exactly_its_viewport() {
    for (height, scale) in [(2.7, 1.25), (10.9, 1.5)] {
        let mut ui = app(move || {
            Column::new()
                .child(Surface::new().height(0.1))
                .child(Scroll::new(Column::new()).height(height))
                .into()
        });
        ui.set_scale(WindowId(1), scale);
        let scroll = ui.widget(ui.only(WidgetKind::Scroll));
        let (width, content_height) = scroll.scroll_content.expect("content size");
        assert_eq!(width, scroll.frame.width, "{height} at {scale}: {scroll:?}");
        assert_eq!(
            content_height, scroll.frame.height,
            "{height} at {scale}: {scroll:?}"
        );
    }
}

/// Only edges that touch are merged: a 0.37pt gap is still a gap of
/// `round(32.37 s) - round(32 s)` device pixels.
#[test]
fn a_small_gap_is_kept() {
    for scale in [1.25_f32, 1.5, 1.75, 2.0, 3.0] {
        let mut ui = app(|| {
            Row::new()
                .gap(0.37)
                .child(Surface::new().width(32.0).height(10.0).test_id("lo"))
                .child(Surface::new().width(12.0).height(10.0).test_id("hi"))
                .into()
        });
        ui.set_scale(WindowId(1), scale);
        let frames = by_test_id(&ui, &["lo", "hi"]);
        let gap = px(frames[1].x, scale) - px(frames[0].x + frames[0].width, scale);
        let expected =
            (32.37 * f64::from(scale)).round() as i64 - (32.0 * f64::from(scale)).round() as i64;
        assert_eq!(gap, expected, "scale {scale}: {frames:?}");
    }
}

/// The f32 step `steps` away from `value`.
fn nudge(value: f32, steps: i32) -> f32 {
    f32::from_bits(value.to_bits().wrapping_add_signed(steps))
}

/// Rows of surfaces whose intended contacts sit exactly on half-device-pixel
/// rounding ties, and one or two `f32` steps either side: fractional padding
/// and leading margins, gaps cancelled by negative margins, every
/// justification that keeps the items touching (start, centre, end, and
/// space-between with no free space). Above each row, an unrelated row ends
/// on, or a hair from, the same tie. Every frame is non-negative and on the
/// grid, every contact is one device edge, and changing the unrelated row
/// moves nothing in the tested one.
///
/// Wrapped, reversed and absolutely positioned items are not expressible with
/// the builders; `runtime::snapping`'s unit test covers them through taffy.
#[test]
fn rows_with_contacts_on_rounding_ties_keep_one_shared_edge() {
    let mut contacts = 0;
    for seed in 1..=16_u64 {
        for justify in [
            Justify::Start,
            Justify::Center,
            Justify::End,
            Justify::SpaceBetween,
        ] {
            for cancelled_gap in [false, true] {
                let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) + 7);
                let widths: Vec<f32> = (0..3).map(|_| 0.1 + rng.tenths(160)).collect();
                let pad = 0.1 + rng.tenths(9);
                let lead = rng.tenths(9);
                let gap = if cancelled_gap {
                    0.1 + rng.tenths(9)
                } else {
                    0.0
                };
                let content: f32 = lead + widths.iter().sum::<f32>();
                let row_width = if justify == Justify::SpaceBetween {
                    content + 2.0 * pad
                } else {
                    content + 2.0 * pad + 9.3
                };
                // Where the first contact lies in the row, near enough
                // (a few ulps) to aim the row's offset at a tie.
                let free = f64::from(row_width) - 2.0 * f64::from(pad) - f64::from(content);
                let shift = match justify {
                    Justify::Center => free / 2.0,
                    Justify::End => free,
                    _ => 0.0,
                };
                let contact = f64::from(pad) + shift + f64::from(lead) + f64::from(widths[0]);
                let case = format!(
                    "seed {seed}, {justify:?}, gap {gap}: widths {widths:?}, pad {pad}, lead {lead}"
                );

                let offset = signal(0.0_f32);
                let unrelated = signal(0.0_f32);
                let w = widths.clone();
                let tested_row = move || {
                    let mut row = Row::new()
                        .padding(pad)
                        .gap(gap)
                        .justify(justify)
                        .width(row_width);
                    for (i, &width) in w.iter().enumerate() {
                        let margin = if i == 0 { lead } else { -gap };
                        row = row.child(
                            Surface::new()
                                .width(width)
                                .height(8.0)
                                .margin(Edges {
                                    left: margin,
                                    ..Default::default()
                                })
                                .test_id(["a", "b", "c"][i]),
                        );
                    }
                    row
                };
                let mut ui = app(move || {
                    let tested_row = tested_row.clone();
                    Column::new()
                        .child(Dyn::new(move || {
                            Row::new()
                                .child(Column::new().width(offset.get()))
                                .child(
                                    Surface::new()
                                        .width(unrelated.get())
                                        .height(8.0)
                                        .test_id("unrelated"),
                                )
                                .into()
                        }))
                        .child(Dyn::new(move || {
                            Row::new()
                                .child(Column::new().width(offset.get()))
                                .child(tested_row())
                                .into()
                        }))
                        .into()
                });
                for scale in [1.25_f32, 1.5, 1.75, 2.0, 3.0] {
                    ui.set_scale(WindowId(1), scale);
                    let s = f64::from(scale);
                    let tie = ((contact * s).ceil() + 0.5) / s;
                    for steps in -2..=2 {
                        offset.set(nudge((tie - contact) as f32, steps));
                        unrelated.set(contact as f32);
                        ui.flush();
                        let frames = by_test_id(&ui, &["a", "b", "c"]);
                        let case = format!("{case}, scale {scale}, step {steps}: {frames:?}");
                        for f in &frames {
                            assert!(f.width >= 0.0 && f.height >= 0.0, "{case}: negative");
                            device_frame(*f, scale, &case);
                        }
                        for pair in frames.windows(2) {
                            contacts += 1;
                            assert_eq!(
                                px(pair[0].x + pair[0].width, scale),
                                px(pair[1].x, scale),
                                "{case}"
                            );
                        }
                        // An unrelated widget ending on, or a hair from, the
                        // same edge cannot move it.
                        for hair in [1e-4_f32, 0.3, 0.0] {
                            unrelated.set(contact as f32 + hair);
                            ui.flush();
                            assert_eq!(
                                by_test_id(&ui, &["a", "b", "c"]),
                                frames,
                                "{case}: unrelated width {}",
                                contact as f32 + hair
                            );
                        }
                    }
                }
            }
        }
    }
    assert!(contacts > 3_500, "only {contacts} contacts were exercised");
}
