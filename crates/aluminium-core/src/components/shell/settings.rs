//! `Settings` and `SettingsPane`: the app's settings, presented by the
//! idiom (`DESIGN_SYSTEM.md` §5.2): a separate window on macOS, a page in
//! the app's navigation on Windows, a preferences dialog on GNOME.

use super::app::{ShellShared, SETTINGS_COMMAND};
use super::dialog::{current_idiom, ActionRole, AlertAction, Dialog, DialogHandle};
use super::navigation::{NavigationSplit, Sidebar, SidebarItem, SidebarSection, Tab, Tabs};
use crate::components::content::{build_slot, slot, Slot};
use crate::components::layout::Page;
use crate::protocol::{Icon, ToolbarPlacement};
use crate::reactive::{signal, Signal};
use crate::runtime::WindowHandle;
use crate::theme::{Platform, SettingsPresentation};
use crate::view::{Column, Dyn, View};
use crate::Window;
use std::cell::RefCell;
use std::rc::Rc;

/// The most panes a settings window shows as toolbar tabs; more get a
/// sidebar, as System Settings has (`DESIGN_SYSTEM.md` §5.2: "toolbar tabs
/// for a few panes, a sidebar for many"). Seven toolbar items fill a
/// typical settings window's toolbar; no token covers a count.
pub const SETTINGS_TOOLBAR_MAX_PANES: usize = 7;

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
}

/// Open the app's settings from a view being built or one of its event
/// handlers (the Settings command does the same). Returns whether the app
/// has settings.
pub fn open_settings() -> bool {
    super::invoke_command(SETTINGS_COMMAND)
}

/// Where the settings are on screen.
#[derive(Default)]
pub(crate) struct SettingsState {
    /// Per window: whether its settings page is shown, and how many
    /// NavigationSplits there host it.
    pages: RefCell<std::collections::HashMap<crate::protocol::WindowId, (Signal<bool>, usize)>>,
    window: RefCell<Option<WindowHandle>>,
    dialog: RefCell<Option<DialogHandle>>,
    /// The settings `open` built for the page it is about to show, so the
    /// page does not build them again.
    for_page: RefCell<Option<Rc<Settings>>>,
}

impl SettingsState {
    /// Whether the settings page is shown in the current window (page
    /// presentation); in no window outside one.
    pub(crate) fn page(&self) -> Signal<bool> {
        let window = crate::runtime::WindowHandle::current().map(|w| w.id());
        let mut pages = self.pages.borrow_mut();
        match window {
            Some(id) => {
                pages
                    .entry(id)
                    .or_insert_with(|| (crate::reactive::without_scope(|| signal(false)), 0))
                    .0
            }
            None => crate::reactive::without_scope(|| signal(false)),
        }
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
                pages.remove(&id);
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
            .filter(|(_, hosts)| *hosts > 0)
            .map(|(page, _)| *page)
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
    if shell.settings.window_open() {
        // Already open (or the app's scene): not a second presentation.
        return;
    }
    // Built once per presentation: the window, its panes, the page and
    // the dialog all read this one.
    let settings = Rc::new(crate::reactive::untrack(|| build()));
    let presentation = settings.presentation.unwrap_or(idiom.settings_presentation);
    match presentation {
        // The page of the window the command came from, where it has one.
        SettingsPresentation::Page if shell.settings.hosted_page().is_some() => {
            if let Some(page) = shell.settings.hosted_page() {
                *shell.settings.for_page.borrow_mut() = Some(settings);
                page.set(true);
            }
        }
        SettingsPresentation::Dialog => {
            if shell.settings.dialog_open() {
                return;
            }
            let title = super::command::settings_title(&idiom)
                .trim_end_matches('…')
                .to_string();
            let handle = Dialog::new(title, move || panes_view(&settings))
                .action(AlertAction::new("Close", ActionRole::Cancel))
                .show();
            *shell.settings.dialog.borrow_mut() = Some(handle);
        }
        _ => {
            let handle =
                crate::runtime::open_window(settings_window(settings, idiom.platform, None));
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
pub(crate) fn settings_window(
    settings: Rc<Settings>,
    platform: Platform,
    scene: Option<std::rc::Weak<ShellShared>>,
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
    let many = titles.len() > SETTINGS_TOOLBAR_MAX_PANES;
    let content_settings = settings.clone();
    // A settings window is sized for a form, not by its content: the
    // `Window` default (480 × 360) is too short for a pane of sections.
    let pane_titles: Vec<String> = titles.iter().map(|t| t.0.clone()).collect();
    let mut window =
        Window::new(first, move || {
            let settings = content_settings.clone();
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
                let titles = settings.panes.iter().enumerate().fold(
                    SidebarSection::untitled(),
                    |s, (i, p)| {
                        let mut item = SidebarItem::new(i, p.props.title.clone());
                        if let Some(icon) = p.props.icon {
                            item = item.icon(icon);
                        }
                        s.item(item)
                    },
                );
                NavigationSplit::new(
                    move || Sidebar::new(selection).section(titles.clone()),
                    move || pane_view(&settings, current),
                )
                .into()
            } else {
                pane_view(&settings, current)
            }
        })
        .size(600.0, 480.0); // System Settings-like form window (see above)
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

/// The pane `current` shows, in a page.
fn pane_view(settings: &Rc<Settings>, current: Signal<usize>) -> View {
    let settings = settings.clone();
    Dyn::new(move || {
        let i = current.get();
        match settings.panes.get(i).or(settings.panes.first()) {
            Some(pane) => Page::new().child(build_slot(&pane.content)).into(),
            None => Column::new().into(),
        }
    })
    .into()
}

/// Every pane: one pane alone, several behind [`Tabs`].
fn panes_view(settings: &Settings) -> View {
    match settings.panes.len() {
        0 => Column::new().into(),
        1 => build_slot(&settings.panes[0].content),
        _ => {
            let current = signal(0usize);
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
    }
}

/// The settings page in a [`NavigationSplit`]'s content pane.
pub(crate) fn page_view(shell: &Rc<ShellShared>) -> View {
    let Some(build) = shell.build_settings.borrow().clone() else {
        return Column::new().into();
    };
    let built = shell.settings.for_page.borrow_mut().take();
    let settings = built.unwrap_or_else(|| Rc::new(crate::reactive::untrack(|| build())));
    Page::new().child(panes_view(&settings)).into()
}
