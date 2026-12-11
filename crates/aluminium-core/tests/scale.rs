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
