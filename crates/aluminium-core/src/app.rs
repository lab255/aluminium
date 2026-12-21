//! Application and window descriptions.

use crate::backend::Backend;
use crate::error::AluError;
use crate::protocol::{
    ActivationPolicy, MenuPresentation, StandardMenuBar, WindowActivation, WindowAppearance,
    WindowBackground, WindowControls, WindowPlacement, WindowStyle,
};
use crate::runtime::UiCore;
use crate::runtime::{UiHandle, WindowHandle};
use crate::view::{MenuBar, View};
use std::cell::RefCell;

/// Recommended top padding when extending content beneath a transparent titlebar.
#[deprecated(
    since = "0.1.0",
    note = "use `WindowStyle::FullSizeContent` and pad by the reported insets \
            (`use_window_insets`, `SafeArea`)"
)]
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
    /// How the title bar and content relate (WS-1 Phase D).
    pub style: WindowStyle,
    /// A secondary title line; empty for none.
    pub subtitle: String,
    /// The name the window's frame is saved under; empty for none. Set
    /// with [`Window::autosave`].
    pub autosave: String,
    /// Whether opening the window activates the app. Set with
    /// [`Window::activation`].
    pub activation: WindowActivation,
    /// What the user may do to the window. Set with
    /// [`Window::resizable`], [`Window::minimizable`],
    /// [`Window::zoomable`] and [`Window::closable`].
    pub controls: WindowControls,
    /// Where the window opens. Set with [`Window::placement`].
    pub placement: WindowPlacement,
    /// Builds the window's toolbar, set with [`Window::toolbar`].
    pub(crate) toolbar: Option<Rc<dyn Fn() -> crate::view::Toolbar>>,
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
            style: WindowStyle::Plain,
            subtitle: String::new(),
            autosave: String::new(),
            activation: WindowActivation::Auto,
            controls: WindowControls::ALL,
            placement: WindowPlacement::Auto,
            toolbar: None,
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
    /// How the title bar and the content relate. With
    /// [`WindowStyle::FullSizeContent`] the content runs under the title
    /// bar; pad it by the reported insets with
    /// [`SafeArea`](crate::view::SafeArea) or
    /// [`use_window_insets`](crate::view::use_window_insets).
    pub fn style(mut self, style: WindowStyle) -> Self {
        self.style = style;
        self
    }
    /// A secondary title line (AppKit's subtitle, libadwaita's header-bar
    /// subtitle). Platforms without one leave it out.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }
    /// Save the window's frame (its size and place) under `name` when the
    /// user moves or resizes it, and open it there the next time a window
    /// with that name opens, on a backend with
    /// [`Capabilities::window_frame_autosave`](crate::Capabilities::window_frame_autosave)
    /// (macOS; Windows and GTK keep no frames). `name` must be stable
    /// across launches and unique among the app's windows: a fixed string
    /// per kind of window (`"console"`, `"settings"`), not anything that
    /// depends on the order windows open in.
    ///
    /// Without a name (the default) nothing is saved or restored: the
    /// window always opens at its [`size`](Window::size). A restored frame
    /// still respects [`min_size`](Window::min_size).
    pub fn autosave(mut self, name: impl Into<String>) -> Self {
        self.autosave = name.into();
        self
    }
    /// Whether opening the window activates the app (brings it forward,
    /// taking the keyboard from the app the user is in), on a backend with
    /// [`Capabilities::window_activation`](crate::Capabilities::window_activation).
    /// By default ([`WindowActivation::Auto`]) the windows of the app's
    /// launch do, and every window of a menu-bar (accessory) app; a window
    /// a regular app opens later does not. To bring a window forward that
    /// is already open, call
    /// [`WindowHandle::focus`](crate::runtime::WindowHandle::focus).
    pub fn activation(mut self, activation: WindowActivation) -> Self {
        self.activation = activation;
        self
    }
    /// Whether the user can resize the window (`true`, the default). With
    /// `false` the window opens at exactly its [`size`](Window::size)
    /// ([`min_size`](Window::min_size) does not apply), and the user can
    /// neither change that nor zoom, maximise, tile or snap the window, nor put it in full
    /// screen. A frame saved under its [`autosave`](Window::autosave) name
    /// restores only its place.
    ///
    /// This, [`minimizable`](Window::minimizable),
    /// [`zoomable`](Window::zoomable) and [`closable`](Window::closable)
    /// hold for every way the user has (the title bar, the menus, the
    /// keyboard, assistive technology), on a backend with
    /// [`Capabilities::window_controls`](crate::Capabilities::window_controls).
    pub fn resizable(mut self, on: bool) -> Self {
        self.controls = self.controls.resizable(on);
        self
    }

    /// Whether the user can minimise the window (`true`, the default).
    pub fn minimizable(mut self, on: bool) -> Self {
        self.controls = self.controls.minimizable(on);
        self
    }

    /// Whether the user can zoom or maximise the window, or put it in full
    /// screen (`true`, the default, in a resizable window). Tiling or
    /// snapping it to part of the screen is a resize, and goes with
    /// [`resizable`](Window::resizable).
    pub fn zoomable(mut self, on: bool) -> Self {
        self.controls = self.controls.zoomable(on);
        self
    }

    /// Whether the user can close the window (`true`, the default). With
    /// `false` its close button, Cmd-W, Alt-F4 and the Close menu item do
    /// nothing, on every backend, and
    /// [`on_close_requested`](crate::runtime::on_close_requested) is not
    /// asked. The app still closes it with
    /// [`WindowHandle::close`](crate::runtime::WindowHandle::close), and it
    /// does not stand in the way of quitting: a quit asks its
    /// `on_close_requested` as it asks any window's.
    pub fn closable(mut self, on: bool) -> Self {
        self.controls = self.controls.closable(on);
        self
    }

    /// Where the window opens, on a backend with
    /// [`Capabilities::window_placement`](crate::Capabilities::window_placement):
    /// where the platform puts it ([`WindowPlacement::Auto`], the default),
    /// centred, or at a place of the app's. A frame restored under the
    /// window's [`autosave`](Window::autosave) name wins: `placement` is
    /// for the first time, before the user has put the window anywhere.
    pub fn placement(mut self, placement: WindowPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// The window's toolbar. `build` runs when the window opens, inside an
    /// effect: when a signal it reads changes, the toolbar is rebuilt.
    /// Items' `enabled` and `checked` closures update just their item.
    /// With [`Capabilities::toolbars`](crate::Capabilities::toolbars) the
    /// backend shows it natively; otherwise the core composes it above the
    /// window's content.
    pub fn toolbar(mut self, build: impl Fn() -> crate::view::Toolbar + 'static) -> Self {
        self.toolbar = Some(Rc::new(build));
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
    /// Builds the status items, set with [`App::status_item`].
    pub(crate) status_items: Vec<Rc<dyn Fn() -> crate::view::StatusItem>>,
    /// Set with [`App::activation_policy`].
    pub(crate) activation_policy: ActivationPolicy,
    /// Set with [`App::standard_menu_bar`].
    pub(crate) standard_menu_bar: StandardMenuBar,
    /// Set with [`App::menu_presentation`].
    pub(crate) menu_presentation: MenuPresentation,
    /// Set with [`App::on_reopen`].
    pub(crate) on_reopen: Option<Rc<dyn Fn(bool)>>,
    /// Name, commands and settings, set with `App::name`, `App::commands`
    /// and `App::settings` (WS-10 Phase B, `components::shell`).
    pub(crate) shell: crate::components::shell::AppShell,
    /// Set with [`App::on_start`]; taken (so each runs once) at `init`.
    pub(crate) on_start: RefCell<Vec<StartHook>>,
}

type StartHook = Box<dyn FnOnce(&StartContext)>;

/// What an [`App::on_start`] hook gets: the running core, before any
/// window exists.
///
/// The core is current while the hook runs, so the free functions that
/// need one work too ([`ui_handle`](crate::ui_handle),
/// [`open_window`](crate::runtime::open_window),
/// [`spawn_local`](crate::spawn_local),
/// [`interval`](crate::interval), [`request_quit`](crate::runtime::request_quit),
/// `use_environment`). No window is current.
pub struct StartContext {
    handle: UiHandle,
    /// Not `Send`: the context belongs to the UI thread.
    _ui_thread: std::marker::PhantomData<*const ()>,
}

impl StartContext {
    /// A handle to the running core, for other threads to post work
    /// through ([`UiHandle::run_on_ui`], [`UiHandle::setter`]). It stays
    /// valid until the app quits.
    pub fn ui_handle(&self) -> UiHandle {
        self.handle.clone()
    }

    /// Open a window now. Its widgets are part of the startup batch.
    pub fn open_window(&self, window: Window) -> WindowHandle {
        crate::runtime::open_window(window)
    }
}

/// Run the app's start hooks, once, in order: called by `UiCore::init`
/// with the core current, no window current, inside the app scope (so
/// effects and signals a hook creates live as long as the app) and in one
/// reactive batch.
pub(crate) fn run_start_hooks(app: &App, app_scope: Option<crate::reactive::Scope>) {
    let hooks = std::mem::take(&mut *app.on_start.borrow_mut());
    if hooks.is_empty() {
        return;
    }
    let Some(handle) = crate::runtime::ui_handle() else {
        debug_assert!(false, "start hooks run with the core current");
        return;
    };
    let cx = StartContext {
        handle,
        _ui_thread: std::marker::PhantomData,
    };
    let run = move || {
        crate::reactive::batch(move || {
            for hook in hooks {
                hook(&cx);
            }
        })
    };
    match app_scope {
        Some(scope) => crate::reactive::run_in_scope(scope, run),
        None => run(),
    }
}

impl App {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bundle a font: register `source` under `family` for the process
    /// ([`fonts::register_font`](crate::fonts::register_font)), to select
    /// with [`FontFamily::named`](crate::FontFamily::named) on text, or for
    /// a whole theme through its type scale's
    /// [`FontSlots`](crate::theme::FontSlots). Call it once per file (a
    /// family's weights, its variable font, its tabular static).
    ///
    /// A file that cannot be registered is reported on standard error and
    /// the family draws in the system font, so a broken bundle never stops
    /// the app; call `fonts::register_font` directly to handle the error.
    pub fn font(self, family: &str, source: crate::fonts::FontSource) -> Self {
        if let Err(error) = crate::fonts::register_font(family, source) {
            eprintln!("aluminium: {error}; font family \"{family}\" draws in the system font");
        }
        self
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

    /// Add a status item: an icon (and, on macOS, a title) in the menu bar
    /// or the system tray, with a menu or a click handler. `build` runs
    /// when the app starts, inside an effect: when a signal it reads
    /// changes, the item is updated. Needs
    /// [`Capabilities::status_items`](crate::Capabilities::status_items);
    /// without it the core warns once and shows nothing.
    pub fn status_item(mut self, build: impl Fn() -> crate::view::StatusItem + 'static) -> Self {
        self.status_items.push(Rc::new(build));
        self
    }

    /// How the app presents itself: [`ActivationPolicy::Accessory`] for a
    /// menu-bar or tray app with no Dock icon or taskbar presence. Such an
    /// app usually also sets `quit_on_last_window_closed(false)`.
    pub fn activation_policy(mut self, policy: ActivationPolicy) -> Self {
        self.activation_policy = policy;
        self
    }

    /// Whether the platform adds menus, menu items and shortcuts of its own:
    /// [`StandardMenuBar::Auto`] by default. With
    /// [`StandardMenuBar::None`] an app without a
    /// [`menu_bar`](Self::menu_bar) has none, and no Quit, Close, Minimize
    /// or Hide shortcut that it did not declare; one with a menu bar has
    /// exactly that. Copy, paste and the other editing shortcuts always
    /// work in text fields.
    ///
    /// Needs [`Capabilities::standard_menu_bar`](crate::Capabilities::standard_menu_bar);
    /// without it the core warns once and the platform's stay.
    pub fn standard_menu_bar(mut self, bar: StandardMenuBar) -> Self {
        self.standard_menu_bar = bar;
        self
    }

    /// How the app's menus are drawn: the menu bar, context menus, status
    /// item menus and toolbar overflow menus, unless a menu says otherwise
    /// ([`MenuBar::presentation`], [`Menu::presentation`](crate::Menu::presentation),
    /// [`Toolbar::overflow_presentation`](crate::Toolbar::overflow_presentation)).
    /// [`MenuPresentation::Auto`] by default: drawn in the app's theme on
    /// Windows, native on macOS and GTK.
    ///
    /// `Drawn` needs [`Capabilities::drawn_menus`](crate::Capabilities::drawn_menus),
    /// which no backend has yet; without it menus are native and the core
    /// warns once.
    pub fn menu_presentation(mut self, presentation: MenuPresentation) -> Self {
        self.menu_presentation = presentation;
        self
    }

    /// Called when the user asks to reopen the running app (clicks its
    /// Dock icon, launches it again), with whether any of its windows is
    /// visible. A typical handler opens a window when none is.
    pub fn on_reopen(mut self, handler: impl Fn(bool) + 'static) -> Self {
        self.on_reopen = Some(Rc::new(handler));
        self
    }

    /// Run `start` once when the app starts: after the backend is up,
    /// before the app's windows are built, and whether or not the app has
    /// any. The core is current, so a windowless app (a menu-bar or tray
    /// app) can take a [`UiHandle`] for a background thread here, open a
    /// window, or start a timer. Effects and signals it creates live until
    /// the app quits. Several hooks run in the order they were added.
    ///
    /// ```
    /// # use aluminium_core::prelude::*;
    /// # use aluminium_core::headless::HeadlessUi;
    /// let status = signal(String::from("idle"));
    /// let app = App::new()
    ///     .quit_on_last_window_closed(false)
    ///     .status_item(move || StatusItem::new(status.get()))
    ///     .on_start(move |cx| {
    ///         let set_status = cx.ui_handle().setter(&status);
    ///         std::thread::spawn(move || set_status.set("polled".into()));
    ///     });
    /// # let _ = HeadlessUi::new(app);
    /// ```
    pub fn on_start(self, start: impl FnOnce(&StartContext) + 'static) -> Self {
        self.on_start.borrow_mut().push(Box::new(start));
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
