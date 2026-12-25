//! The app-level shell: `App::name`, `App::commands` and `App::settings`,
//! and the state every window of the app shares.

use super::command::{
    self, settings_shortcut, settings_title, Command, CommandRole, CommandSet, Commands,
};
use super::settings::{Settings, SettingsState};
use super::toast::ToastQueue;
use crate::app::App;
use crate::reactive::{provide_context, use_context};
use crate::theme::{Idiom, Platform};
use std::cell::RefCell;
use std::rc::Rc;

/// The shell part of an [`App`]: shared by its menu bar and its windows.
#[derive(Clone, Default)]
pub(crate) struct AppShell(pub(crate) Option<Rc<ShellShared>>);

impl AppShell {
    fn get_or_init(&mut self) -> Rc<ShellShared> {
        self.0.get_or_insert_with(Rc::default).clone()
    }
}

/// What the menu bar and every window of a shell app share.
#[derive(Default)]
pub(crate) struct ShellShared {
    name: RefCell<Option<String>>,
    build_commands: RefCell<Option<Rc<dyn Fn() -> Commands>>>,
    commands: RefCell<Option<Rc<CommandSet>>>,
    pub(crate) build_settings: RefCell<Option<Rc<dyn Fn() -> Settings>>>,
    pub(crate) settings: SettingsState,
    /// The backend's platform, recorded as windows build (the menu bar is
    /// built where no core is current).
    platform: std::cell::Cell<Option<Platform>>,
    /// Where the shell put each command, by id, for
    /// [`command_reachability`](super::command_reachability).
    pub(crate) reach: RefCell<super::reachability::Reach>,
}

/// The id of the command [`App::settings`] declares.
pub(crate) const SETTINGS_COMMAND: &str = "app.settings";

impl ShellShared {
    /// The app's name: [`App::name`], or the first window's title.
    pub(crate) fn name(&self) -> String {
        self.name.borrow().clone().unwrap_or_default()
    }

    /// The app's commands, built on first use, with the Settings command
    /// added when the app has settings and declared none of its own.
    pub(crate) fn commands(self: &Rc<Self>) -> Option<Rc<CommandSet>> {
        if let Some(set) = self.commands.borrow().clone() {
            return Some(set);
        }
        let build = self.build_commands.borrow().clone();
        if build.is_none() && self.build_settings.borrow().is_none() {
            return None;
        }
        // Built once for the app's lifetime, outside any window's scope, so
        // closing the window that first asked does not dispose what the
        // builder created.
        let mut commands = crate::reactive::without_scope(|| {
            crate::reactive::untrack(|| build.map(|b| b()).unwrap_or_default())
        });
        if self.build_settings.borrow().is_some()
            && !commands
                .iter()
                .any(|c| c.props.role == CommandRole::Settings)
        {
            let idiom = self.idiom();
            let weak = Rc::downgrade(self);
            let settings = Command::new(SETTINGS_COMMAND, settings_title(&idiom))
                .shortcut(settings_shortcut())
                .role(CommandRole::Settings)
                .on_invoke(move || {
                    if let Some(shell) = weak.upgrade() {
                        super::settings::open(&shell);
                    }
                });
            commands = commands.command(super::CommandGroup::App, settings);
        }
        let set = Rc::new(CommandSet::new(commands));
        *self.commands.borrow_mut() = Some(set.clone());
        Some(set)
    }

    /// The command `id`, if declared.
    pub(crate) fn command(self: &Rc<Self>, id: &str) -> Option<Command> {
        self.commands()?.get(id).cloned()
    }

    /// The command that opens settings, if any.
    pub(crate) fn settings_command(self: &Rc<Self>, _idiom: &Idiom) -> Option<Command> {
        self.commands()?.with_role(CommandRole::Settings).cloned()
    }
}

/// The idiom of the backend's platform. Behavioural conventions (where
/// commands surface, the Settings shortcut) follow the platform, not the
/// theme (`DESIGN_SYSTEM.md` §2.4).
pub(crate) fn platform_idiom() -> Idiom {
    Idiom::for_platform(current_platform().unwrap_or_else(Platform::current))
}

impl ShellShared {
    /// The behavioural idiom of the platform the app runs on: the current
    /// core's, else the one its windows were built for, else the host's.
    fn idiom(&self) -> Idiom {
        match current_platform().or(self.platform.get()) {
            Some(p) => Idiom::for_platform(p),
            None => platform_idiom(),
        }
    }
}

/// The platform of the core building or handling an event here, if any.
fn current_platform() -> Option<Platform> {
    crate::runtime::with_current_host(|host, _, _| host.platform())
        .or_else(|| crate::runtime::current_metrics().map(|m| m.platform()))
}

/// What each window of an app keeps for the shell components: its toast
/// queue, and what its toolbar shows for a collapsed sidebar.
pub(crate) struct WindowShell {
    pub(crate) toasts: ToastQueue,
    /// Whether the window's toolbar is a shell [`Toolbar`](super::Toolbar),
    /// which takes the sidebar toggle.
    pub(crate) shell_toolbar: crate::reactive::Signal<bool>,
    /// The collapsed sidebar a [`NavigationSplit`](super::NavigationSplit)
    /// in the window offers to show, while it is collapsed.
    pub(crate) sidebar_toggle: crate::reactive::Signal<Option<SidebarToggle>>,
}

/// The toolbar's "Show Sidebar" item for a collapsed sidebar.
#[derive(Clone)]
pub(crate) struct SidebarToggle {
    /// The split that offers it: only that split takes it back.
    pub(crate) owner: u64,
    pub(crate) title: String,
    pub(crate) show: Rc<dyn Fn()>,
}

/// The shell context in a window's scope.
#[derive(Clone)]
pub(crate) struct ShellContext {
    pub(crate) app: Option<Rc<ShellShared>>,
    pub(crate) window: Rc<WindowShell>,
}

/// Provide the shell context in a window's scope, as the window is built.
/// Called by the runtime for every window, shell app or not.
pub(crate) fn provide_window_shell(app: &App) {
    if let (Some(shell), Some(platform)) = (&app.shell.0, current_platform()) {
        shell.platform.set(Some(platform));
    }
    if let (Some(shell), Some(first)) = (&app.shell.0, app.windows.first()) {
        let mut name = shell.name.borrow_mut();
        if name.is_none() {
            *name = Some(first.title.clone());
        }
    }
    if let Some(shell) = &app.shell.0 {
        THREAD_SHELL.with(|c| *c.borrow_mut() = Rc::downgrade(shell));
    }
    provide_context(ShellContext {
        app: app.shell.0.clone(),
        window: Rc::new(WindowShell::new()),
    });
}

impl WindowShell {
    /// A new window's, whose signals live in the current scope.
    pub(crate) fn new() -> Self {
        WindowShell {
            toasts: ToastQueue::default(),
            shell_toolbar: crate::reactive::signal(false),
            sidebar_toggle: crate::reactive::signal(None),
        }
    }
}

/// The shell context of the window being built, if any.
pub(crate) fn shell_context() -> Option<ShellContext> {
    use_context::<ShellContext>()
}

/// The app being built's shell: its name and commands. Call it while
/// building a view and keep the handle: event handlers run outside the
/// window's scope.
#[derive(Clone)]
pub struct Shell(pub(crate) Rc<ShellShared>);

impl Shell {
    /// The app's name ([`App::name`]).
    pub fn name(&self) -> String {
        self.0.name()
    }

    /// Invoke the command `id` as if the user chose it (nothing happens
    /// while it is disabled). Returns whether it exists and was enabled.
    pub fn invoke(&self, id: &str) -> bool {
        match self.0.command(id) {
            Some(c) => command::invoke(&c),
            None => {
                command::warn_unknown(id);
                false
            }
        }
    }

    /// Whether the command `id` exists and is enabled now. Tracked.
    pub fn is_enabled(&self, id: &str) -> bool {
        self.0.command(id).is_some_and(|c| c.is_enabled())
    }

    /// The ids and titles of every declared command, in declaration order
    /// (including the Settings command [`App::settings`] adds).
    pub fn commands(&self) -> Vec<(String, String)> {
        self.0
            .commands()
            .map(|set| {
                set.commands
                    .iter()
                    .map(|c| (c.props.id.clone(), c.props.title.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Open the app's settings (see [`Settings`]).
    pub fn open_settings(&self) {
        super::settings::open(&self.0);
    }
}

/// The shell of the app whose window is being built, or `None` outside a
/// window build or for an app with no [`App::name`], [`App::commands`] or
/// [`App::settings`].
pub fn use_shell() -> Option<Shell> {
    shell_context()
        .and_then(|c| c.app)
        .or_else(thread_shell)
        .map(Shell)
}

thread_local! {
    /// The shell of the app whose windows this thread builds (one app a UI
    /// thread), for code running where no window's context is in scope:
    /// an event handler (`open_settings` from a button), reachability.
    static THREAD_SHELL: RefCell<std::rc::Weak<ShellShared>> =
        const { RefCell::new(std::rc::Weak::new()) };
}

/// The shell of the app whose windows this thread builds, if any.
pub(crate) fn thread_shell() -> Option<Rc<ShellShared>> {
    THREAD_SHELL.with(|c| c.borrow().upgrade())
}

impl Shell {
    pub(crate) fn command(&self, id: &str) -> Option<Command> {
        self.0.command(id)
    }
}

impl App {
    /// The app's name: the app menu's title and its About and Quit items on
    /// macOS, the Settings window's owner, and the name assistive
    /// technology announces. Defaults to the first window's title.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        let shell = self.shell.get_or_init();
        *shell.name.borrow_mut() = Some(name.into());
        self.install_menu_bar();
        self
    }

    /// The app's commands, declared once (see [`Commands`]). `build` runs
    /// once, the first time the app needs its commands. The menu bar is
    /// derived from them: this replaces [`App::menu_bar`].
    pub fn commands(mut self, build: impl Fn() -> Commands + 'static) -> Self {
        let shell = self.shell.get_or_init();
        *shell.build_commands.borrow_mut() = Some(Rc::new(build));
        self.install_menu_bar();
        self
    }

    /// The app's settings (see [`Settings`]), presented as a window, a page
    /// or a dialog by the idiom, opened from the platform's menu entry and
    /// shortcut (⌘, on macOS, Ctrl+, elsewhere). `build` runs each time the
    /// settings are presented.
    pub fn settings(mut self, build: impl Fn() -> Settings + 'static) -> Self {
        let shell = self.shell.get_or_init();
        *shell.build_settings.borrow_mut() = Some(Rc::new(build));
        self.install_menu_bar();
        self
    }

    /// Settings as the app's only scene (a companion or menu-bar utility):
    /// the settings window opens when the app starts, as one of its
    /// windows, and the Settings command and shortcut bring it back rather
    /// than opening another. Combine it with [`App::window`] for an app
    /// that also has other windows.
    pub fn settings_scene(self, build: impl Fn() -> Settings + 'static) -> Self {
        let build: Rc<dyn Fn() -> Settings> = Rc::new(build);
        let mut app = self.settings({
            let build = build.clone();
            move || build()
        });
        let shell = app.shell.get_or_init();
        let window = super::settings::settings_window(
            Rc::new(crate::reactive::untrack(|| build())),
            platform_idiom().platform,
            Some(Rc::downgrade(&shell)),
            None,
        );
        app.windows.push(window);
        app
    }

    /// Derive the menu bar from the shell.
    fn install_menu_bar(&mut self) {
        let shell = self.shell.get_or_init();
        if shell.name.borrow().is_none() {
            if let Some(first) = self.windows.first() {
                *shell.name.borrow_mut() = Some(first.title.clone());
            }
        }
        self.menu_bar = Some(Rc::new(move || command::menu_bar(&shell, &shell.idiom())));
    }
}

/// An app shell an ops client drives (`Op::SetCommands`, W6-A2): its own
/// name, and commands replaced as a whole, lowered by the same code as a
/// Rust app's.
pub(crate) struct OpsShell(Rc<ShellShared>);

impl OpsShell {
    pub(crate) fn new(name: Option<String>) -> Self {
        let shell = Rc::new(ShellShared::default());
        *shell.name.borrow_mut() = name;
        Self(shell)
    }

    /// Name the app, if it has no name; whether it had none.
    pub(crate) fn name_if_none(&self, name: &str) -> bool {
        let mut own = self.0.name.borrow_mut();
        let none = own.is_none();
        own.get_or_insert_with(|| name.into());
        none
    }

    /// Replace the commands; what was built from the old ones keeps them.
    pub(crate) fn replace_commands(&self, commands: Commands) {
        *self.0.build_commands.borrow_mut() = Some(Rc::new(move || commands.clone()));
        *self.0.commands.borrow_mut() = None;
    }

    /// The menu bar, as [`App::commands`] derives it.
    pub(crate) fn menu_bar(&self) -> crate::view::MenuBar {
        command::menu_bar(&self.0, &self.0.idiom())
    }

    /// A menu item for `command`, as the menu bar's.
    pub(crate) fn menu_item(&self, command: &Command) -> crate::view::MenuItem {
        command::item(command, &self.0)
    }

    /// Invoke `command` as a toolbar item or button does: nothing while it
    /// is disabled, and its confirmation first.
    pub(crate) fn invoke(command: &Command) -> bool {
        command::invoke(command)
    }
}

/// A window's toolbar builder, as [`Window::toolbar`](crate::Window::toolbar)
/// keeps it.
pub(crate) type ToolbarBuilder = Rc<dyn Fn() -> crate::view::Toolbar>;

/// What a shell app's window needs on a backend without a menu bar, where
/// the commands and shortcuts the menu bar carries would be lost (review
/// of #46, round 2): a toolbar for the primary menu when the window has
/// none (the primary menu then holds every command), and each command's
/// shortcut as a key equivalent (see [`shortcut_keys`]). Called by the
/// runtime as it builds each window, in the window's scope. Returns the
/// toolbar to install and a view to add after the content.
pub(crate) fn menu_less_window(
    app: &App,
    menu_bar: bool,
    toolbar: Option<ToolbarBuilder>,
) -> (Option<ToolbarBuilder>, Option<crate::view::View>) {
    let commands = match &app.shell.0 {
        Some(shell) if !menu_bar => shell.commands(),
        _ => None,
    };
    let Some(commands) = commands else {
        return (toolbar, None);
    };
    let shell = app.shell.0.clone();
    let toolbar: ToolbarBuilder = match (toolbar, shell.clone()) {
        // A low-level `view::Toolbar` gets the primary menu too (a shell
        // `Toolbar` adds its own).
        (Some(build), Some(shell)) => Rc::new(move || with_primary_menu(build(), &shell)),
        (Some(build), None) => build,
        (None, _) => Rc::new(|| super::Toolbar::new().into()),
    };
    (Some(toolbar), shell.map(|s| shortcut_keys(&s, &commands)))
}

/// `toolbar` with the primary menu holding every command, unless it is a
/// shell [`Toolbar`](super::Toolbar)'s (which holds the commands it does
/// not show). For a window without a menu bar.
fn with_primary_menu(
    toolbar: crate::view::Toolbar,
    shell: &Rc<ShellShared>,
) -> crate::view::Toolbar {
    let from_shell = shell_context().is_some_and(|c| c.window.shell_toolbar.get_untracked());
    if from_shell {
        return toolbar;
    }
    let menu = super::toolbar::primary_menu_commands(shell, &[]);
    let in_menu: Vec<String> = menu.iter().map(|c| c.props.id.clone()).collect();
    let toolbar = match menu.is_empty() {
        true => toolbar,
        false => toolbar.item(super::toolbar::primary_menu_item(shell, menu)),
    };
    if let Some(window) = crate::runtime::WindowHandle::current() {
        shell
            .reach
            .borrow_mut()
            .set_toolbar(window.id(), Vec::new(), in_menu);
    }
    toolbar
}

/// Each command's shortcut as the key equivalent of a button that takes
/// no space, is hidden from assistive technology and takes no focus: what
/// the menu bar's key equivalents do where there is none. A button is
/// the one thing every backend clicks by shortcut while its window is
/// active (`Prop::KeyEquivalent`); it is not a surface showing the
/// command, so reachability does not count it.
fn shortcut_keys(shell: &Rc<ShellShared>, commands: &CommandSet) -> crate::view::View {
    use crate::protocol::Prop;
    use crate::style::Dim;
    use crate::view::{Button, Column, ElementBuilder};
    let none = Dim::Px(0.0);
    let mut keys = Column::new();
    keys.el_mut().style.max_width = none;
    keys.el_mut().style.max_height = none;
    for command in commands.commands.iter() {
        let Some(shortcut) = command.props.shortcut else {
            continue;
        };
        let enabled = command.clone();
        let weak = Rc::downgrade(shell);
        let id = command.props.id.clone();
        let mut key = Button::new(command.props.title.clone())
            .shortcut(shortcut)
            .a11y_hidden(true)
            .enabled(move || enabled.is_enabled())
            .on_click(move || {
                if let Some(command) = weak.upgrade().and_then(|s| s.command(&id)) {
                    command::invoke(&command);
                }
            });
        let el = key.el_mut();
        el.style.max_width = none;
        el.style.max_height = none;
        el.push_static_prop(Prop::Focusable(false));
        keys = keys.child(key);
    }
    keys.into()
}
