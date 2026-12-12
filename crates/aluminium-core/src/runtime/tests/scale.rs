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
