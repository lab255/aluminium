//! End-to-end core tests: views → mutations → fake native tree → events.
//! These exercise exactly the protocol a real backend sees, with contract
//! validation on every batch.
//!
//! Windows: resize, breakpoints, close and multiple windows.

mod common;
use common::*;

#[test]
fn resize_updates_breakpoint_views() {
    let mut ui = app(|| {
        Column::new()
            .child(Dyn::new(|| {
                let bp = use_breakpoint();
                Text::dynamic(move || format!("{:?}", bp.get())).into()
            }))
            .into()
    });
    assert!(ui.has_text("Compact"), "texts: {:?}", ui.texts());
    ui.resize(WindowId(1), 800.0, 600.0);
    assert!(ui.has_text("Medium"), "texts: {:?}", ui.texts());
    ui.resize(WindowId(1), 1200.0, 800.0);
    assert!(ui.has_text("Expanded"));
    // Same breakpoint on a small change → memo cutoff, no rebuild needed.
    ui.resize(WindowId(1), 1210.0, 800.0);
    assert!(ui.has_text("Expanded"));
}

#[test]
fn resize_relayouts_frames() {
    let mut ui = app(|| {
        Row::new()
            .child(Button::new("left"))
            .child(Spacer::new())
            .child(Button::new("right"))
            .into()
    });
    let before = ui.widget(ui.find_by_text("right").unwrap()).frame;
    ui.resize(WindowId(1), 600.0, 300.0);
    let after = ui.widget(ui.find_by_text("right").unwrap()).frame;
    assert!(after.x > before.x, "before {before:?}, after {after:?}");
    assert!(after.x + after.width >= 595.0);
}

#[test]
fn window_close_quits_and_destroys() {
    let mut ui = app(|| Column::new().child(Text::new("hi")).into());
    assert!(!ui.is_quit());
    ui.request_close(WindowId(1));
    assert!(ui.is_quit());
    assert!(ui.widgets.is_empty(), "widgets destroyed on close");
}

#[test]
fn multiple_windows() {
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("One", || {
                Column::new().child(Text::new("w1")).into()
            }))
            .window(Window::new("Two", || {
                Column::new().child(Text::new("w2")).into()
            })),
    );
    assert_eq!(ui.windows.len(), 2);
    assert!(ui.has_text("w1"));
    assert!(ui.has_text("w2"));
    ui.request_close(WindowId(1));
    assert!(!ui.is_quit(), "one window still open");
    ui.request_close(WindowId(2));
    assert!(ui.is_quit());
}

#[test]
fn resize_event_for_closed_window_is_ignored() {
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("One", || {
                Column::new().child(Text::new("w1")).into()
            }))
            .window(Window::new("Two", || {
                Column::new()
                    .child(Dyn::new(|| {
                        let bp = use_breakpoint();
                        Text::dynamic(move || format!("{:?}", bp.get())).into()
                    }))
                    .into()
            })),
    );
    ui.request_close(WindowId(2));
    // A late resize for the closed window (races happen in real backends)
    // must be a no-op, not a disposed-signal panic.
    ui.resize(WindowId(2), 900.0, 600.0);
    assert!(ui.has_text("w1"));
    assert!(!ui.is_quit());
}
