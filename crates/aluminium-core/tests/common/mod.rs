//! Shared helpers for the end-to-end core tests. Each test file is its own
//! crate and uses a different subset, hence the allows.
#![allow(dead_code, unused_imports)]

pub use aluminium_core::headless::HeadlessUi;
pub use aluminium_core::prelude::*;
pub use aluminium_core::{Event, Mutation, NativeParent, UiCore, WidgetKind, WindowId};

pub fn app(content: impl Fn() -> View + 'static) -> HeadlessUi {
    HeadlessUi::new(App::new().window(Window::new("Test", content).size(400.0, 300.0)))
}

/// Counts measure calls; sizes come from the standard heuristic.
pub struct CountingMeasurer(pub std::rc::Rc<std::cell::Cell<usize>>);
impl aluminium_core::TextMeasurer for CountingMeasurer {
    fn measure(
        &self,
        text: &str,
        style: &aluminium_core::TextStyle,
        max_width: Option<f32>,
    ) -> aluminium_core::Size {
        self.0.set(self.0.get() + 1);
        aluminium_core::HeuristicMeasurer.measure(text, style, max_width)
    }
}

pub fn find_button(batch: &[Mutation], label: &str) -> aluminium_core::WidgetId {
    batch
        .iter()
        .find_map(|m| match m {
            Mutation::Create {
                id,
                kind: WidgetKind::Button,
                props,
                ..
            } if props
                .iter()
                .any(|p| matches!(p, aluminium_core::Prop::Text(t) if t == label)) =>
            {
                Some(*id)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no button {label:?} in batch"))
}
