//! Application and window descriptions.

use crate::backend::Backend;
use crate::error::AluError;
use crate::protocol::{WindowAppearance, WindowBackground};
use crate::runtime::UiCore;
use crate::view::{MenuBar, View};

/// Recommended top padding when extending content beneath a transparent titlebar.
pub const TRANSPARENT_TITLEBAR_INSET: f32 = 28.0;
use std::rc::Rc;

/// Description of a top-level window.
#[non_exhaustive]
pub struct Window {
    pub title: String,
    /// Initial content-area size in logical points.
    pub width: f32,
    pub height: f32,
    pub min_width: f32,
    pub min_height: f32,
    pub titlebar_transparent: bool,
    pub background: WindowBackground,
    pub movable_by_background: bool,
    pub appearance: WindowAppearance,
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
            titlebar_transparent: false,
            background: WindowBackground::Default,
            movable_by_background: false,
            appearance: WindowAppearance::System,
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
    pub fn titlebar_transparent(mut self, value: bool) -> Self {
        self.titlebar_transparent = value;
        self
    }
    pub fn background(mut self, value: WindowBackground) -> Self {
        self.background = value;
        self
    }
    pub fn movable_by_background(mut self, value: bool) -> Self {
        self.movable_by_background = value;
        self
    }
    pub fn appearance(mut self, value: WindowAppearance) -> Self {
        self.appearance = value;
        self
    }
}

/// An Aluminium application: one or more windows plus the reactive state
/// their views close over.
#[derive(Default)]
pub struct App {
    pub windows: Vec<Window>,
    /// The app-wide theme, set with `App::theme` (in `theme`).
    pub(crate) theme: Option<crate::theme::ThemeSource>,
    /// Builds the menu bar, set with [`App::menu_bar`].
    pub(crate) menu_bar: Option<Rc<dyn Fn() -> MenuBar>>,
    /// Keep running with no windows, set with
    /// [`App::quit_on_last_window_closed`].
    pub(crate) keep_running_without_windows: bool,
}

impl App {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn window(mut self, window: Window) -> Self {
        self.windows.push(window);
        self
    }

    /// The app's menu bar. `build` runs when the app starts, inside an
    /// effect: when a signal it reads changes, the whole bar is rebuilt.
    /// Items' `enabled` and `checked` closures update just their item.
    ///
    /// Without a menu bar, the backend installs the platform's standard
    /// one (on macOS: the app, Edit, Window and Help menus; Windows and
    /// GTK apps have none by default).
    pub fn menu_bar(mut self, build: impl Fn() -> MenuBar + 'static) -> Self {
        self.menu_bar = Some(Rc::new(build));
        self
    }

    /// Whether the app quits when its last open window closes (the
    /// default, `true`). With `false` it keeps running with no windows
    /// until it calls [`quit`](crate::runtime::quit) or opens another
    /// window. The same as calling
    /// [`quit_on_last_window_closed`](crate::runtime::quit_on_last_window_closed)
    /// while the app runs.
    pub fn quit_on_last_window_closed(mut self, quit: bool) -> Self {
        self.keep_running_without_windows = !quit;
        self
    }

    /// Run with an explicit backend. Platform selection sugar (`.run()`)
    /// lives in the umbrella `aluminium` crate.
    ///
    /// An app with no builder windows is valid: it starts with zero windows
    /// (it does not quit at startup, whatever the quit policy) and opens
    /// them later, with [`open_window`](crate::runtime::open_window) or an
    /// ops client's `Op::OpenWindow`.
    pub fn run_with(self, backend: impl Backend) -> Result<(), AluError> {
        backend.run(UiCore::new(self))
    }
}
