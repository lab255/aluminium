//! `WindowScaleChanged` re-measures the window's text, even when the
//! window's logical size is unchanged.

use crate::prelude::*;
use crate::protocol::{Event, Mutation, Rect, Size, TextMeasurer, TextStyle, WidgetId, WindowId};
use crate::UiCore;
use std::cell::Cell;
use std::rc::Rc;

/// A measurer whose text gets wider at higher scales, as a platform
/// measuring at the window's DPI can (hinting, a different font size).
struct ScaledMeasurer(Rc<Cell<f32>>);

impl TextMeasurer for ScaledMeasurer {
    fn measure(&self, text: &str, style: &TextStyle, _max_width: Option<f32>) -> Size {
        let per_char = style.size * 0.5 * self.0.get();
        Size::new(text.chars().count() as f32 * per_char, style.size * 1.25)
    }
}

fn app() -> App {
    App::new().window(Window::new("scale", || {
        Row::new()
            .child(Button::new("Measured"))
            .child(Text::new("label text wraps").wrap())
            .into()
    }))
}

fn frames(batch: &[Mutation], into: &mut std::collections::BTreeMap<WidgetId, Rect>) {
    for m in batch {
        if let Mutation::SetFrame { id, frame } = m {
            into.insert(*id, *frame);
        }
    }
}

#[test]
fn a_scale_change_measures_text_again() {
    let factor = Rc::new(Cell::new(1.0));
    let core = UiCore::new(app());
    core.set_measurer(ScaledMeasurer(factor.clone()));
    let mut changed = Default::default();
    frames(&core.init(), &mut changed);
    let before = changed.clone();

    factor.set(1.5);
    frames(
        &core.handle_event(Event::WindowScaleChanged {
            window: WindowId(1),
            scale: 2.0,
        }),
        &mut changed,
    );

    // A core started at the new scale, for comparison.
    let fresh_core = UiCore::new(app());
    fresh_core.set_measurer(ScaledMeasurer(factor.clone()));
    let mut fresh = Default::default();
    frames(&fresh_core.init(), &mut fresh);
    frames(
        &fresh_core.handle_event(Event::WindowScaleChanged {
            window: WindowId(1),
            scale: 2.0,
        }),
        &mut fresh,
    );
    assert_ne!(before, fresh, "the measurer must change the layout");
    assert_eq!(changed, fresh);
}

/// An ops client's window: a row with a button and a wrapping label.
fn client_core(factor: &Rc<Cell<f32>>) -> UiCore {
    use crate::runtime::tree::{NodeId, NodeKind, Op, WindowOptions};
    use crate::Prop;
    let core = UiCore::new(App::new());
    core.set_measurer(ScaledMeasurer(factor.clone()));
    core.init();
    let mut ops = vec![
        Op::CreateNode {
            id: NodeId(1),
            kind: NodeKind::Row,
        },
        Op::CreateNode {
            id: NodeId(2),
            kind: NodeKind::Button,
        },
        Op::SetProp {
            id: NodeId(2),
            prop: Prop::Text("Measured".into()),
        },
        Op::CreateNode {
            id: NodeId(3),
            kind: NodeKind::Label,
        },
        Op::SetProp {
            id: NodeId(3),
            prop: Prop::Text("label text wraps".into()),
        },
    ];
    for child in [2, 3] {
        ops.push(Op::InsertChild {
            parent: NodeId(1),
            child: NodeId(child),
            before: None,
        });
    }
    ops.push(Op::OpenWindow {
        window: WindowId(1),
        options: WindowOptions::new("client"),
        root: NodeId(1),
    });
    core.apply_ops(&ops).unwrap();
    core
}

#[test]
fn a_scale_change_measures_an_ops_client_windows_text_again() {
    use crate::runtime::tree::{AppEvent, WindowEventKind};
    let factor = Rc::new(Cell::new(1.0));
    let core = client_core(&factor);
    let mut changed = Default::default();
    frames(&core.flush(), &mut changed);
    let before = changed.clone();
    core.take_app_events();

    // The logical size is unchanged; only the scale (and so the text's
    // measured extent) is.
    factor.set(1.5);
    frames(
        &core.handle_event(Event::WindowScaleChanged {
            window: WindowId(1),
            scale: 2.0,
        }),
        &mut changed,
    );
    assert_eq!(
        core.take_app_events(),
        [AppEvent::Window {
            window: WindowId(1),
            kind: WindowEventKind::ScaleChanged(2.0),
        }]
    );

    let fresh_core = client_core(&factor);
    let mut fresh = Default::default();
    frames(&fresh_core.flush(), &mut fresh);
    frames(
        &fresh_core.handle_event(Event::WindowScaleChanged {
            window: WindowId(1),
            scale: 2.0,
        }),
        &mut fresh,
    );
    assert_ne!(before, fresh, "the measurer must change the layout");
    assert_eq!(changed, fresh);
}
