//! Application and window descriptions.

use crate::backend::Backend;
use crate::error::AluError;
use crate::runtime::UiCore;
use crate::view::View;
use std::rc::Rc;

/// Description of a top-level window.
pub struct Window {
    pub title: String,
    /// Initial content-area size in logical points.
    pub width: f32,
    pub height: f32,
    pub min_width: f32,
    pub min_height: f32,
    /// Builds the window's UI. Runs once at startup inside the window's
    /// reactive scope.
    pub builder: Rc<dyn Fn() -> View>,
}

impl Window {
    pub fn new(title: impl Into<String>, content: impl Fn() -> View + 'static) -> Self {
        Self {
            title: title.into(),
            width: 480.0,
            height: 360.0,
            min_width: 200.0,
            min_height: 150.0,
            builder: Rc::new(content),
        }
    }

    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    pub fn min_size(mut self, width: f32, height: f32) -> Self {
        self.min_width = width;
        self.min_height = height;
        self
    }
}

/// An Aluminium application: one or more windows plus the reactive state
/// their views close over.
#[derive(Default)]
pub struct App {
    pub windows: Vec<Window>,
}

impl App {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn window(mut self, window: Window) -> Self {
        self.windows.push(window);
        self
    }

    /// Run with an explicit backend. Platform selection sugar (`.run()`)
    /// lives in the umbrella `aluminium` crate.
    pub fn run_with(self, backend: impl Backend) -> Result<(), AluError> {
        if self.windows.is_empty() {
            return Err(AluError::Setup("App has no windows".into()));
        }
        backend.run(UiCore::new(self))
    }
}
