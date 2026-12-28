//! `Settings` and `SettingsPane`: the app's settings, presented by the
//! idiom (`DESIGN_SYSTEM.md` §5.2): a separate window on macOS, a page in
//! the app's navigation on Windows, a preferences dialog on GNOME.

use super::app::{ShellShared, SETTINGS_COMMAND};
use super::dialog::{current_idiom, ActionRole, AlertAction, Dialog, DialogHandle};
use super::navigation::{NavigationSplit, Sidebar, SidebarItem, SidebarSection, Tab, Tabs};
use crate::components::content::{build_slot, slot, Slot};
use crate::components::layout::Page;
use crate::protocol::{Icon, ToolbarPlacement};
use crate::reactive::{signal, Scope, Signal};
use crate::runtime::WindowHandle;
use crate::theme::{Platform, SettingsPresentation};
use crate::view::{Column, Dyn, ElementBuilder, Row, View};
use crate::Window;
use std::cell::RefCell;
use std::rc::Rc;

/// The most panes a settings window shows as toolbar tabs; more get a
/// sidebar, as System Settings has (`DESIGN_SYSTEM.md` §5.2: "toolbar tabs
/// for a few panes, a sidebar for many"). Seven toolbar items fill a
/// typical settings window's toolbar; no token covers a count.
pub const SETTINGS_TOOLBAR_MAX_PANES: usize = 7;

/// How a settings window or page switches between its panes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum SettingsNavigation {
    /// By the idiom and the count: toolbar tabs for up to
    /// [`SETTINGS_TOOLBAR_MAX_PANES`] panes in a window, a sidebar for
    /// more; tabs on a page; the view switcher in GNOME's dialog.
    #[default]
    Automatic,
    /// Toolbar tabs in a window, tabs on a page, however many panes.
    Tabs,
    /// A sidebar of the panes for any count above one (System Settings,
    /// the Windows Settings app), in a window and on a page. GNOME's
    /// preferences dialog keeps its view switcher: a sidebar is not its
    /// idiom.
    Sidebar,
}

/// The size a settings window opens at unless the app sets one: a form
/// window (System Settings), taller than [`Window`]'s default.
pub const SETTINGS_WINDOW_SIZE: (f32, f32) = (600.0, 480.0);

/// The props of a [`SettingsPane`].
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct SettingsPaneProps {
    pub title: String,
    pub icon: Option<Icon>,
}

/// One pane of [`Settings`]: a title, an icon and its content (a
/// [`Form`](crate::components::content::Form)). Changes apply at once:
/// there is no OK or Cancel.
pub struct SettingsPane {
    pub props: SettingsPaneProps,
    /// The `content` slot, built each time the pane is shown.
    pub content: Slot,
}

impl SettingsPane {
    pub fn new<V: Into<View>>(
        title: impl Into<String>,
        icon: Icon,
        content: impl Fn() -> V + 'static,
    ) -> Self {
        Self {
            props: SettingsPaneProps {
                title: title.into(),
                icon: Some(icon),
            },
            content: slot(content),
        }
    }
}

/// The app's settings: panes, each a title, an icon and a form. Given to
/// [`App::settings`](crate::App::settings), which declares the Settings
/// command (⌘, on macOS, Ctrl+, elsewhere; "Settings…" in the app menu on
/// macOS, "Settings" in File on Windows, "Preferences" on GNOME).
///
/// | Idiom | Presentation |
/// |---|---|
/// | macOS | A separate window: toolbar tabs for up to [`SETTINGS_TOOLBAR_MAX_PANES`] panes, a sidebar for more. Opening it again does not open a second. |
/// | Windows | A page in the content pane of the app's [`NavigationSplit`], whose sidebar gains a Settings button; choosing a destination leaves it. An app without one gets a window. |
/// | GNOME | A dialog over the window, with a view switcher for several panes; Escape closes it. |
///
/// [`navigation`](Self::navigation) chooses tabs or a sidebar of panes,
/// and [`size`](Self::size) and [`min_size`](Self::min_size) size the
/// settings window (they do not apply to a page or a dialog).
///
/// ```no_run
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::content::{Field, Form, Section};
/// use aluminium_core::components::shell::{Settings, SettingsPane};
/// use aluminium_core::Icon;
/// let sync = signal(true);
/// let app = App::new().settings(move || {
///     Settings::new().pane(SettingsPane::new("General", Icon::Settings, move || {
///         Form::new().section(Section::new("Startup").field(Field::toggle("Sync", sync)))
///     }))
/// });
/// # let _ = app;
/// ```
#[derive(Default)]
pub struct Settings {
    pub panes: Vec<SettingsPane>,
    /// Override the idiom's presentation (behavioural; leave it `None`
    /// unless the app has a reason, `DESIGN_SYSTEM.md` §2.4).
    pub presentation: Option<SettingsPresentation>,
    /// How the panes are switched between.
    pub navigation: SettingsNavigation,
    /// The settings window's size; `None`: [`SETTINGS_WINDOW_SIZE`].
    pub size: Option<(f32, f32)>,
    /// The settings window's minimum size; `None`: the window default.
    pub min_size: Option<(f32, f32)>,
}

impl Settings {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pane(mut self, pane: SettingsPane) -> Self {
        self.panes.push(pane);
        self
    }

    pub fn presentation(mut self, presentation: SettingsPresentation) -> Self {
        self.presentation = Some(presentation);
        self
    }

    /// Switch panes with tabs or a sidebar rather than as the idiom and
    /// the pane count choose.
    pub fn navigation(mut self, navigation: SettingsNavigation) -> Self {
        self.navigation = navigation;
        self
    }

    /// The size the settings window opens at.
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = Some((width, height));
        self
    }

    /// The smallest the user may make the settings window.
    pub fn min_size(mut self, width: f32, height: f32) -> Self {
        self.min_size = Some((width, height));
        self
    }

    /// Whether a window or page lists the panes in a sidebar.
    fn sidebar(&self, window: bool) -> bool {
        let count = self.panes.len();
        match self.navigation {
            SettingsNavigation::Sidebar => count > 1,
            SettingsNavigation::Tabs => false,
            _ => window && count > SETTINGS_TOOLBAR_MAX_PANES,
        }
    }
}

/// Open the app's settings from a view being built or one of its event
/// handlers (the Settings command does the same). Returns whether the app
/// has settings.
pub fn open_settings() -> bool {
    super::invoke_command(SETTINGS_COMMAND)
}

/// Whether the settings page shows in the window being built, for a view
/// beside the page's [`NavigationSplit`] (a status bar that has nothing to
/// say about the settings, say). Call it while building a view and keep
/// the function: it reads the window's page, tracked, and is false for an
/// app without settings or in an idiom without a settings page (only
/// Windows has one).
pub fn use_settings_page_shown() -> impl Fn() -> bool + Clone + 'static {
    let shell = super::app::shell_context().and_then(|c| c.app);
    let window = crate::runtime::WindowHandle::current().map(|w| w.id());
    move || match (&shell, window) {
        (Some(shell), Some(id)) => shell.settings.page_shown(id),
        _ => false,
    }
}

/// Where the settings are on screen.
/// A window's settings page: its shown signal, its host count, and the
/// scope the signal lives in.
type PageState = (Signal<bool>, usize, Scope);

#[derive(Default)]
pub(crate) struct SettingsState {
    /// Per window: whether its settings page is shown, and how many
    /// NavigationSplits there host it.
    /// The signal lives in a scope of its own, disposed with the entry.
    pages: RefCell<std::collections::HashMap<crate::protocol::WindowId, PageState>>,
    window: RefCell<Option<WindowHandle>>,
    dialog: RefCell<Option<DialogHandle>>,
    /// The settings `open` built for the page it is about to show, and the
    /// scope they were built in, so the page does not build them again and
    /// owns what the builder created.
    for_page: RefCell<Option<(Rc<Settings>, Scope)>>,
    /// Changed when a window's page state comes or goes, for
    /// [`page_shown`](Self::page_shown) readers that outlive one, and the
    /// scope it lives in, disposed with the state.
    epoch: std::cell::OnceCell<(Scope, Signal<u64>)>,
}

impl Drop for SettingsState {
    /// The epoch's scope belongs to no view, so it goes with the state
    /// (review r1 minor: it outlived every app). Destructors run outside
    /// the runtime's borrow; at thread exit there is nothing to free.
    fn drop(&mut self) {
        if let Some((scope, _)) = self.epoch.get() {
            if crate::reactive::runtime_available() {
                crate::reactive::dispose_scope(*scope);
            }
        }
    }
}

impl SettingsState {
    /// Whether the settings page is shown in the current window (page
    /// presentation); in no window outside one.
    pub(crate) fn page(&self) -> Signal<bool> {
        let window = crate::runtime::WindowHandle::current().map(|w| w.id());
        match window {
            Some(id) => {
                let mut pages = self.pages.borrow_mut();
                let created = !pages.contains_key(&id);
                let page = pages
                    .entry(id)
                    .or_insert_with(|| {
                        let (scope, page) = crate::reactive::without_scope(|| {
                            crate::reactive::create_scope(|| signal(false))
                        });
                        (page, 0, scope)
                    })
                    .0;
                drop(pages);
                if created {
                    self.bump_epoch();
                }
                page
            }
            // Outside a window: owned by the caller's scope.
            None => signal(false),
        }
    }

    fn epoch(&self) -> Signal<u64> {
        self.epoch
            .get_or_init(|| {
                crate::reactive::without_scope(|| crate::reactive::create_scope(|| signal(0u64)))
            })
            .1
    }

    fn bump_epoch(&self) {
        let epoch = self.epoch();
        crate::reactive::untrack(|| epoch.update(|n| *n += 1));
    }

    /// Whether `window`'s settings page shows. Tracked, also across the
    /// page state coming and going with the window's splits.
    pub(crate) fn page_shown(&self, window: crate::protocol::WindowId) -> bool {
        self.epoch().with(|_| ());
        let page = self.pages.borrow().get(&window).map(|(page, _, _)| *page);
        page.is_some_and(|page| page.get())
    }

    /// The page signal of `window`, if it has one.
    #[cfg(test)]
    pub(crate) fn page_signal(&self, window: crate::protocol::WindowId) -> Option<Signal<bool>> {
        self.pages.borrow().get(&window).map(|(page, _, _)| *page)
    }

    /// A NavigationSplit in the current window hosts the settings page.
    pub(crate) fn add_page_host(&self) {
        let _ = self.page();
        if let Some(id) = crate::runtime::WindowHandle::current().map(|w| w.id()) {
            if let Some(entry) = self.pages.borrow_mut().get_mut(&id) {
                entry.1 += 1;
            }
        }
    }

    /// The host in `window` is gone; the window's state goes with its last.
    pub(crate) fn remove_page_host(&self, window: Option<crate::protocol::WindowId>) {
        let Some(id) = window else {
            return;
        };
        let mut pages = self.pages.borrow_mut();
        if let Some(entry) = pages.get_mut(&id) {
            entry.1 = entry.1.saturating_sub(1);
            if entry.1 == 0 {
                if let Some((_, _, scope)) = pages.remove(&id) {
                    drop(pages);
                    crate::reactive::dispose_scope(scope);
                    self.bump_epoch();
                }
            }
        }
    }

    /// The page signal of the current window, if a NavigationSplit there
    /// hosts the page.
    fn hosted_page(&self) -> Option<Signal<bool>> {
        let id = crate::runtime::WindowHandle::current()?.id();
        self.pages
            .borrow()
            .get(&id)
            .filter(|(_, hosts, _)| *hosts > 0)
            .map(|(page, _, _)| *page)
    }

    /// Whether the settings window is open.
    pub fn window_open(&self) -> bool {
        self.window.borrow().as_ref().is_some_and(|w| w.is_open())
    }

    /// Whether the settings dialog is shown.
    pub fn dialog_open(&self) -> bool {
        self.dialog.borrow().as_ref().is_some_and(|d| d.is_open())
    }
}

/// Present the settings by the idiom.
pub(crate) fn open(shell: &Rc<ShellShared>) {
    let Some(build) = shell.build_settings.borrow().clone() else {
        return;
    };
    let idiom = current_idiom();
    // Already presented: left as it is, with what the user has done in it
    // (an edit in progress, the pane shown), and nothing built again.
    // TODO(wave 5): bring the window forward (no mutation for it yet).
    let page_shown = shell
        .settings
        .hosted_page()
        .is_some_and(|p| p.get_untracked());
    if shell.settings.window_open() || shell.settings.dialog_open() || page_shown {
        return;
    }
    // Built once per presentation, in a scope of its own that the
    // presentation owns and disposes when it goes: what the builder
    // creates lives as long as the settings, not as long as whatever
    // asked for them. The window, its panes, the page and the dialog all
    // read this one.
    let (scope, settings) = crate::reactive::without_scope(|| {
        crate::reactive::create_scope(|| Rc::new(crate::reactive::untrack(|| build())))
    });
    let presentation = settings.presentation.unwrap_or(idiom.settings_presentation);
    match presentation {
        // The page of the window the command came from, where it has one.
        SettingsPresentation::Page if shell.settings.hosted_page().is_some() => {
            if let Some(page) = shell.settings.hosted_page() {
                *shell.settings.for_page.borrow_mut() = Some((settings, scope));
                page.set(true);
            }
        }
        SettingsPresentation::Dialog => {
            let title = super::command::settings_title(&idiom)
                .trim_end_matches('…')
                .to_string();
            let handle = Dialog::new(title, move || {
                crate::reactive::on_cleanup(move || crate::reactive::dispose_scope(scope));
                panes_view(&settings, false)
            })
            .action(AlertAction::new("Close", ActionRole::Cancel))
            .show();
            *shell.settings.dialog.borrow_mut() = Some(handle);
        }
        _ => {
            let handle = crate::runtime::open_window(settings_window(
                settings,
                idiom.platform,
                None,
                Some(scope),
            ));
            *shell.settings.window.borrow_mut() = Some(handle);
        }
    }
}

/// The settings window: toolbar tabs for a few panes, a sidebar for many.
/// Provided inside the settings window: a NavigationSplit there is not a
/// host for the settings page.
#[derive(Clone, Copy)]
pub(crate) struct InSettings;

/// `scene`: the settings are the app's scene, a window it opens at launch,
/// which registers itself with the shell so the Settings command shows it
/// rather than a second one.
/// `owned`: the scope the settings were built in, disposed with the
/// window.
pub(crate) fn settings_window(
    settings: Rc<Settings>,
    platform: Platform,
    scene: Option<std::rc::Weak<ShellShared>>,
    owned: Option<Scope>,
) -> Window {
    let titles: Vec<(String, Option<Icon>)> = settings
        .panes
        .iter()
        .map(|p| (p.props.title.clone(), p.props.icon))
        .collect();
    let first = titles.first().map(|t| t.0.clone()).unwrap_or_else(|| {
        super::command::settings_title(&crate::theme::Idiom::for_platform(platform))
            .trim_end_matches('…')
            .to_string()
    });
    let current = crate::reactive::without_scope(|| signal(0usize));
    let many = settings.sidebar(true);
    let (width, height) = settings.size.unwrap_or(SETTINGS_WINDOW_SIZE);
    let min_size = settings.min_size;
    let content_settings = settings.clone();
    // A settings window is sized for a form, not by its content: the
    // `Window` default (480 × 360) is too short for a pane of sections.
    let pane_titles: Vec<String> = titles.iter().map(|t| t.0.clone()).collect();
    let mut window = Window::new(first, move || {
        let settings = content_settings.clone();
        if let Some(scope) = owned {
            crate::reactive::on_cleanup(move || crate::reactive::dispose_scope(scope));
        }
        crate::reactive::provide_context(InSettings);
        if let Some(shell) = scene.as_ref().and_then(std::rc::Weak::upgrade) {
            *shell.settings.window.borrow_mut() = crate::runtime::WindowHandle::current();
        }
        // The window is titled with its pane (macOS System Settings). The
        // first run is the title the window opened with.
        if let Some(handle) = crate::runtime::WindowHandle::current() {
            let titles = pane_titles.clone();
            let opened = std::cell::Cell::new(true);
            crate::reactive::effect(move || {
                let i = current.get();
                if !opened.replace(false) {
                    if let Some(title) = titles.get(i) {
                        handle.set_title(title.clone());
                    }
                }
            });
        }
        if many {
            let selection = signal(Some(current.get_untracked()));
            crate::reactive::effect(move || {
                if let Some(i) = selection.get() {
                    current.set(i);
                }
            });
            let titles = pane_section(&settings);
            NavigationSplit::new(
                move || Sidebar::new(selection).section(titles.clone()),
                move || pane_view(&settings, current, false),
            )
            .into()
        } else {
            pane_view(&settings, current, false)
        }
    })
    .size(width, height);
    if let Some((w, h)) = min_size {
        window = window.min_size(w, h);
    }
    if !many && titles.len() > 1 {
        window = window.toolbar(move || {
            let mut toolbar = crate::view::Toolbar::new();
            for (i, (title, icon)) in titles.iter().enumerate() {
                let mut item = crate::view::ToolbarItem::button(title.clone())
                    .placement(ToolbarPlacement::Principal)
                    .checked(move || current.get() == i)
                    .on_action(move || current.set(i));
                if let Some(icon) = icon {
                    item = item.icon(*icon);
                }
                toolbar = toolbar.item(item);
            }
            toolbar
        });
    }
    window
}

/// A settings sidebar row's test id is this, then the pane's index
/// (`settings.pane.0`).
pub const PANE_TEST_ID_PREFIX: &str = "settings.pane.";

/// The panes as one untitled sidebar section, keyed by index.
fn pane_section(settings: &Settings) -> SidebarSection<usize> {
    settings
        .panes
        .iter()
        .enumerate()
        .fold(SidebarSection::untitled(), |s, (i, p)| {
            let mut item = SidebarItem::new(i, p.props.title.clone())
                .test_id(format!("{PANE_TEST_ID_PREFIX}{i}"));
            if let Some(icon) = p.props.icon {
                item = item.icon(icon);
            }
            s.item(item)
        })
}

/// The test id of the settings page's pane, beside its sidebar of panes;
/// its title heading is `"settings.pane.title"`.
pub const PANE_PAGE_TEST_ID: &str = "settings.pane";

/// The test id of the pane picker a narrow settings page shows in place
/// of its pane sidebar.
pub const PANE_PICKER_TEST_ID: &str = "settings.panes";

/// The settings page's panes beside a sidebar of them (the Windows
/// Settings app): the sidebar at the theme's sidebar width, the pane
/// taking the rest. Not a [`NavigationSplit`]: the page is already in one's
/// content pane, whose Show Sidebar item is the window's. In a window
/// narrower than [`COMPACT_WIDTH`](super::COMPACT_WIDTH) there is no room
/// for both, so the sidebar gives way to a picker of the panes above the
/// pane.
fn sidebar_panes(settings: &Rc<Settings>) -> View {
    let settings = settings.clone();
    crate::components::content::scoped(move || {
        crate::reactive::provide_context(InSettings);
        sidebar_panes_in_scope(&settings)
    })
}

fn sidebar_panes_in_scope(settings: &Rc<Settings>) -> View {
    let current = signal(0usize);
    let selection = signal(Some(0usize));
    crate::reactive::effect(move || {
        if let Some(i) = selection.get() {
            current.set(i);
        }
    });
    // A pane chosen in the picker is the sidebar's selection when it is
    // back.
    crate::reactive::effect(move || {
        let i = current.get();
        if selection.get_untracked() != Some(i) {
            selection.set(Some(i));
        }
    });
    let size = crate::use_window_size();
    let compact = crate::reactive::memo(move || size.get().width < super::COMPACT_WIDTH);
    let width = crate::theme::use_theme().with(|t| t.layout.sidebar_width);
    let section = pane_section(settings);
    let mut list = Column::new()
        .width(width.ideal.clamp(width.min, width.max.max(width.min)))
        .hidden(move || compact.get())
        .child(Sidebar::new(selection).label("Settings").section(section));
    list.el_mut().style.flex_shrink = 0.0;
    list.el_mut().style.align_self = Some(crate::style::Align::Stretch);
    let titles: Vec<String> = settings
        .panes
        .iter()
        .map(|p| p.props.title.clone())
        .collect();
    let picker = Page::new().child(
        crate::view::Select::new(titles)
            .bind(current)
            .a11y_label("Settings")
            .test_id(PANE_PICKER_TEST_ID),
    );
    let picker = Column::new().hidden(move || !compact.get()).child(picker);
    let mut pane = Column::new()
        .grow()
        .child(picker)
        .child(pane_view(settings, current, true));
    pane.el_mut().style.flex_basis = crate::style::Dim::Px(0.0);
    pane.el_mut().style.min_width = crate::style::Dim::Px(0.0);
    Row::new()
        .grow()
        .align(crate::style::Align::Stretch)
        .child(list)
        .child(crate::view::Divider::new().hidden(move || compact.get()))
        .child(pane)
        .into()
}

/// The pane `current` shows, in a page. On the settings page (`titled`)
/// the page is titled with the pane's name, the Windows Settings app's
/// in-content title (R5-W14); a settings window is titled with it instead.
fn pane_view(settings: &Rc<Settings>, current: Signal<usize>, titled: bool) -> View {
    let settings = settings.clone();
    Dyn::new(move || {
        let i = current.get();
        let page: View = match settings.panes.get(i).or(settings.panes.first()) {
            Some(pane) if titled => Page::new()
                .title(pane.props.title.clone())
                .test_id(PANE_PAGE_TEST_ID)
                .child(build_slot(&pane.content))
                .into(),
            Some(pane) => Page::new().child(build_slot(&pane.content)).into(),
            None => Column::new().into(),
        };
        // Another pane is another view: what the user typed in one, and how
        // far it was scrolled, is not the other's.
        page.key(i)
    })
    .into()
}

/// Every pane: one pane alone, several behind [`Tabs`] (or, on a page,
/// beside a sidebar of them when the app asks for one).
fn panes_view(settings: &Rc<Settings>, page: bool) -> View {
    if page && settings.sidebar(false) {
        return sidebar_panes(settings);
    }
    match settings.panes.len() {
        0 => Column::new().into(),
        1 => build_slot(&settings.panes[0].content),
        _ => tabbed_panes(settings, signal(0usize)),
    }
}

/// The panes behind [`Tabs`], `current` the shown one's index.
fn tabbed_panes(settings: &Rc<Settings>, current: Signal<usize>) -> View {
    let mut tabs = Tabs::new(current);
    for (i, pane) in settings.panes.iter().enumerate() {
        let content = pane.content.clone();
        let mut tab = Tab::new(i, pane.props.title.clone(), move || build_slot(&content));
        if let Some(icon) = pane.props.icon {
            tab = tab.icon(icon);
        }
        tabs = tabs.tab(tab);
    }
    tabs.into()
}

/// The settings page in a [`NavigationSplit`]'s content pane.
pub(crate) fn page_view(shell: &Rc<ShellShared>) -> View {
    let Some(build) = shell.build_settings.borrow().clone() else {
        return Column::new().into();
    };
    // Built by `open` in a scope the page now owns, or here, in the page's.
    let built = shell.settings.for_page.borrow_mut().take();
    let settings = match built {
        Some((settings, scope)) => {
            crate::reactive::on_cleanup(move || crate::reactive::dispose_scope(scope));
            settings
        }
        None => Rc::new(crate::reactive::untrack(|| build())),
    };
    if settings.sidebar(false) {
        // Each pane is a page of its own beside the sidebar.
        return panes_view(&settings, true);
    }
    // Titled in its content, like each pane beside a sidebar (R5-W14):
    // behind tabs, by the current pane's name, as a pane beside the
    // sidebar is (review r1 minor); one pane, by the settings' title.
    if settings.panes.len() > 1 {
        let current = signal(0usize);
        let titles: Vec<String> = settings
            .panes
            .iter()
            .map(|p| p.props.title.clone())
            .collect();
        let title = move || titles.get(current.get()).cloned().unwrap_or_default();
        return Page::new()
            .test_id(PAGE_TEST_ID)
            .child(crate::components::layout::dynamic_page_title(
                title,
                Some(PAGE_TEST_ID),
            ))
            .child(tabbed_panes(&settings, current))
            .into();
    }
    let idiom = crate::reactive::untrack(|| crate::theme::use_theme().with(|t| t.idiom));
    let title = super::command::settings_title(&idiom);
    Page::new()
        .title(title)
        .test_id(PAGE_TEST_ID)
        .child(panes_view(&settings, true))
        .into()
}

/// The test id of the settings page whose panes are one or behind tabs;
/// its title heading is `"settings.page.title"`.
pub const PAGE_TEST_ID: &str = "settings.page";

#[cfg(test)]
mod state_tests {
    use super::SettingsState;

    /// The page epoch's scope goes with the state that made it (review r1
    /// minor): an app's settings state leaves no signal or scope behind.
    #[test]
    fn the_settings_state_leaves_no_scope_behind() {
        let before = crate::reactive::live_counts();
        {
            let state = SettingsState::default();
            assert!(!state.page_shown(crate::protocol::WindowId(1)));
            assert_ne!(crate::reactive::live_counts(), before, "the epoch lives");
        }
        assert_eq!(crate::reactive::live_counts(), before);
    }
}
