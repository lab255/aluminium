//! `NavigationSplit`, `Sidebar`, `Inspector` and `Tabs`: navigation is a
//! selection plus a destination (`DESIGN_SYSTEM.md` §5.1, contract 3).

use super::app::shell_context;
use super::tags;
use crate::components::content::{
    paint_component_in, scoped_for, slot, slot_tagged, Bound, List, ListItem, ListRowProps,
    ListSizing, ListStyle, Slot,
};
use crate::controls::{Model, Segmented};
use crate::protocol::{
    AccessibilityRole, ButtonStyle, FocusRingVisibility, Icon, Key, SurfaceRole,
    SPLIT_DIVIDER_THICKNESS,
};
use crate::reactive::{effect, memo, signal, untrack, Memo, Signal};
use crate::style::{Align, Justify};
use crate::theme::{
    use_theme, ColorToken, ComponentStyle, ControlState, Platform, SettingsPresentation, Space,
    TextRole, WidthRange,
};
use crate::view::presentation::Collection;
use crate::view::Menu;
use crate::view::{
    show, show_overlay, Button, Column, ElementBuilder, OverlayHandle, OverlayPlacement, Pane,
    Place, Row, Scroll, SplitDividers, SplitStrings, SplitView, Surface, Text, View,
};
use std::cell::RefCell;
use std::hash::Hash;
use std::rc::Rc;

/// The window width below which a [`NavigationSplit`] collapses its
/// sidebar: the end of [`Breakpoint::Compact`](crate::Breakpoint::Compact)
/// ([`Breakpoint::COMPACT_MAX`](crate::Breakpoint::COMPACT_MAX)).
pub const COMPACT_WIDTH: f32 = crate::Breakpoint::COMPACT_MAX;

/// The window width below which an [`Inspector`] hides: the start of
/// [`Breakpoint::Expanded`](crate::Breakpoint::Expanded)
/// ([`Breakpoint::MEDIUM_MAX`](crate::Breakpoint::MEDIUM_MAX)). A sidebar,
/// content and an inspector need an expanded window.
pub const INSPECTOR_WIDTH: f32 = crate::Breakpoint::MEDIUM_MAX;

// ---------------------------------------------------------------------------
// Sidebar

/// The prefix of a sidebar row's default test id.
const TEST_ID_PREFIX: &str = "nav.";

/// A sidebar item's test id: its own, else `nav.<key>` for a string or
/// integer key.
fn sidebar_test_id<K: 'static>(item: &SidebarItemProps<K>) -> Option<String> {
    use std::any::Any;
    if let Some(id) = &item.test_id {
        return Some(id.clone());
    }
    let key: &dyn Any = &item.key;
    macro_rules! shown {
        ($($t:ty),*) => {
            $(if let Some(k) = key.downcast_ref::<$t>() {
                return Some(format!("{TEST_ID_PREFIX}{k}"));
            })*
        };
    }
    shown!(
        &'static str,
        String,
        char,
        u8,
        u16,
        u32,
        u64,
        u128,
        usize,
        i8,
        i16,
        i32,
        i64,
        i128,
        isize
    );
    None
}

/// The props of a [`SidebarItem`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SidebarItemProps<K> {
    pub key: K,
    pub title: String,
    pub icon: Option<Icon>,
    /// A count or status at the trailing edge ("3").
    pub badge: Option<Bound<String>>,
    /// The row's identifier for UI tests. Without one, a string or integer
    /// key gives `nav.<key>` (see [`SidebarItem::test_id`]).
    pub test_id: Option<String>,
}

/// One destination in a [`Sidebar`]: an icon, a title and a badge.
#[derive(Clone, Debug)]
pub struct SidebarItem<K> {
    pub props: SidebarItemProps<K>,
}

impl<K> SidebarItem<K> {
    pub fn new(key: K, title: impl Into<String>) -> Self {
        Self {
            props: SidebarItemProps {
                key,
                title: title.into(),
                icon: None,
                badge: None,
                test_id: None,
            },
        }
    }

    /// The row's identifier for UI tests. Without one, an item whose key
    /// is a string or an integer is `nav.<key>` (`nav.inbox`, `nav.3`);
    /// any other key needs one here to be found.
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.props.test_id = Some(id.into());
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.props.icon = Some(icon);
        self
    }

    /// A badge: a string, or a `Signal<String>` (empty hides it).
    pub fn badge(mut self, badge: impl Into<Bound<String>>) -> Self {
        self.props.badge = Some(badge.into());
        self
    }
}

/// A titled group of [`SidebarItem`]s.
#[derive(Clone, Debug)]
pub struct SidebarSection<K> {
    pub title: Option<String>,
    pub items: Vec<SidebarItem<K>>,
}

impl<K> SidebarSection<K> {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: Some(title.into()),
            items: Vec::new(),
        }
    }

    /// A section without a header.
    pub fn untitled() -> Self {
        Self {
            title: None,
            items: Vec::new(),
        }
    }

    pub fn item(mut self, item: SidebarItem<K>) -> Self {
        self.items.push(item);
        self
    }
}

/// A sidebar: sections of destinations with one selection
/// (`DESIGN_SYSTEM.md` §5.2): source-list rows on macOS, navigation items
/// on Windows, `.navigation-sidebar` rows on GNOME, on the platform's
/// sidebar background.
///
/// Each section is a [`List`] in the sidebar row style, and every section
/// writes the same selection signal, so selecting in one deselects the
/// others. Arrow keys move within a section; Tab moves to the next.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::shell::{Sidebar, SidebarItem, SidebarSection};
/// use aluminium_core::Icon;
/// let current = signal(Some("inbox"));
/// let sidebar: View = Sidebar::new(current)
///     .section(SidebarSection::new("Mail")
///         .item(SidebarItem::new("inbox", "Inbox").icon(Icon::Mail).badge("3"))
///         .item(SidebarItem::new("sent", "Sent").icon(Icon::Send)))
///     .into();
/// ```
pub struct Sidebar<K: 'static> {
    pub sections: Vec<SidebarSection<K>>,
    /// The current destination.
    pub selection: Signal<Option<K>>,
    /// The sidebar's accessible name.
    pub label: Option<String>,
    /// Items pinned at the foot of the sidebar (Settings, an account),
    /// sharing the selection.
    pub footer: Vec<SidebarItem<K>>,
    /// The `context_menu` hook: the menu for the item context-clicked.
    pub context_menu: Option<Rc<dyn Fn(K) -> Menu>>,
    /// The `actions` slot: controls at the very foot of the sidebar ("New
    /// Folder"), after the footer items.
    pub actions: Vec<View>,
    /// Whether its lists have a focus ring (see [`Sidebar::focus_ring`]).
    pub focus_ring: FocusRingVisibility,
    /// Every destination is shown as disabled (`Op::SetRecord`).
    pub(crate) unavailable: bool,
}

impl<K: Eq + Hash + Clone + 'static> Sidebar<K> {
    pub fn new(selection: Signal<Option<K>>) -> Self {
        Self {
            sections: Vec::new(),
            selection,
            label: None,
            footer: Vec::new(),
            context_menu: None,
            actions: Vec::new(),
            focus_ring: FocusRingVisibility::Platform,
            unavailable: false,
        }
    }

    /// The menu for an item the user context-clicks (or opens the menu on
    /// from the keyboard), given its key. As in a source list, the click
    /// leaves the selection where it was: the menu acts on the item
    /// clicked, not the destination shown. An empty menu shows none.
    ///
    /// `menu` also runs when a rebuild around the sidebar takes over an open
    /// menu, which goes on only in a sidebar with the same key of its own
    /// (`.key(..)`): see
    /// [`List::context_menu`](crate::components::content::List::context_menu).
    pub fn context_menu(mut self, menu: impl Fn(K) -> Menu + 'static) -> Self {
        self.context_menu = Some(Rc::new(menu));
        self
    }

    /// Add a control at the very foot of the sidebar, after the footer
    /// items: a "New Folder" button.
    pub fn footer_action(mut self, action: impl Into<View>) -> Self {
        self.actions.push(action.into());
        self
    }

    /// Whether the section that has the keyboard focus has a focus ring,
    /// round itself or the destination that shows the focus: as the platform
    /// has it unless said ([`FocusRingVisibility`]). Without one
    /// ([`FocusRingVisibility::Hidden`]) show in another way where the focus is.
    /// Nothing on iPad.
    pub fn focus_ring(mut self, ring: FocusRingVisibility) -> Self {
        self.focus_ring = ring;
        self
    }

    /// Pin `item` at the foot of the sidebar.
    pub fn footer(mut self, item: SidebarItem<K>) -> Self {
        self.footer.push(item);
        self
    }

    pub fn section(mut self, section: SidebarSection<K>) -> Self {
        self.sections.push(section);
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl<K: Eq + Hash + Clone + 'static> From<Sidebar<K>> for View {
    fn from(sidebar: Sidebar<K>) -> View {
        sidebar.build(None)
    }
}

impl<K: Eq + Hash + Clone + 'static> Sidebar<K> {
    /// The sidebar as a view. Its items come from `source`, where that is
    /// known: an app gives them as they are.
    pub(crate) fn build(self, source: Option<Model>) -> View {
        let Sidebar {
            sections,
            selection,
            label,
            footer,
            context_menu,
            actions,
            focus_ring,
            unavailable,
        } = self;
        let of = context_menu.is_some().then(|| Collection::new(source));
        // The item's menu, for a list's context click (on no item: none).
        let menu_for = context_menu.map(|menu| {
            move |keys: Vec<K>| match keys.into_iter().next() {
                Some(key) => menu(key),
                None => Menu::new(""), // empty: no menu
            }
        });
        // Choosing a destination leaves a settings page shown in its place
        // (choosing one of the settings' own panes does not).
        let in_settings = crate::reactive::use_context::<super::settings::InSettings>().is_some();
        let windows = untrack(|| use_theme().with(|t| t.idiom.platform == Platform::Windows));
        // While the settings page shows, Windows' pane shows Settings as
        // the selected destination and no other (R5-W14); the selection
        // itself is kept for when the page closes.
        let mut settings_page: Option<Signal<bool>> = None;
        if let Some(shell) = shell_context().and_then(|c| c.app).filter(|_| !in_settings) {
            let page = shell.settings.page();
            settings_page = windows.then_some(page);
            let first = std::cell::Cell::new(true);
            effect(move || {
                selection.with(|_| ());
                if !first.replace(false) {
                    untrack(|| page.set(false));
                }
            });
        }
        // Shown over the content at compact width: choosing a destination
        // hides it.
        if let Some(TransientSidebar(close)) = crate::reactive::use_context::<TransientSidebar>() {
            let first = std::cell::Cell::new(true);
            effect(move || {
                selection.with(|_| ());
                if !first.replace(false) {
                    let handle = close.borrow().clone();
                    if let Some(h) = handle {
                        untrack(|| h.close());
                    }
                }
            });
        }
        let mut column = Column::new().gap(Space::SectionHeader).padding(Space::Xs);
        // Windows' navigation pane starts a section header at its rows'
        // icon edge (R5-W5): the list's inset plus a row's.
        let header_inset = untrack(|| {
            use_theme().with(|t| {
                (t.idiom.platform == Platform::Windows)
                    .then(|| t.space(Space::Xxs) + crate::theme::row_inset(t, true))
            })
        });
        for section in sections {
            // A section that comes or goes leaves the others' lists.
            let place = Place::new(
                None,
                None,
                Some(("section", section.title.as_deref().unwrap_or_default())),
            );
            if let Some(title) = &section.title {
                let mut header = Text::new(title.clone())
                    .text_style(TextRole::Caption)
                    .color(ColorToken::SecondaryLabel);
                if let Some(inset) = header_inset {
                    header.el_mut().style.margin.left = inset;
                }
                let header = View::from(slot_tagged(header, tags::SIDEBAR_HEADER));
                column = column.child(header.at(Place::part(&place, "header")));
            }
            let badges: Vec<(K, Bound<String>)> = section
                .items
                .iter()
                .filter_map(|i| i.props.badge.clone().map(|b| (i.props.key.clone(), b)))
                .collect();
            let items: Vec<ListItem<K>> = section
                .items
                .into_iter()
                .map(|i| {
                    let test_id = sidebar_test_id(&i.props);
                    let mut row = ListRowProps::new(i.props.title);
                    row.icon = i.props.icon.map(Into::into);
                    row.test_id = test_id;
                    row.disabled = unavailable;
                    ListItem::new(i.props.key, row)
                })
                .collect();
            let mut list = List::from_items(items)
                .selection(selection)
                .style(ListStyle::Sidebar)
                .focus_ring(focus_ring)
                .sizing(ListSizing::FitContent);
            // An untitled section's list is named by the sidebar.
            if let Some(title) = section.title.or_else(|| label.clone()) {
                list = list.label(title);
            }
            if let Some(menu) = menu_for.clone() {
                list = list.context_menu(menu).part_of(of.clone());
            }
            if let Some(page) = settings_page {
                list = list.selection_shown(move || !page.get());
            }
            if !badges.is_empty() {
                list = list.accessory(move |key| {
                    let badge = badges.iter().find(|(k, _)| k == key)?.1.clone();
                    Some(badge_view(badge))
                });
            }
            column = column.child(View::from(list).at(Place::part(&place, "list")));
        }
        // Each part by its name: the pinned ones come and go apart.
        let mut surface = Surface::new()
            .role(SurfaceRole::Sidebar)
            .grow()
            .child(View::from(Scroll::new(column)).part("destinations"));
        if !footer.is_empty() {
            let items: Vec<ListItem<K>> = footer
                .into_iter()
                .map(|i| {
                    let test_id = sidebar_test_id(&i.props);
                    let mut row = ListRowProps::new(i.props.title);
                    row.icon = i.props.icon.map(Into::into);
                    row.test_id = test_id;
                    row.disabled = unavailable;
                    ListItem::new(i.props.key, row)
                })
                .collect();
            let mut list = List::from_items(items)
                .selection(selection)
                .style(ListStyle::Sidebar)
                .focus_ring(focus_ring)
                .sizing(ListSizing::FitContent);
            if let Some(menu) = menu_for.clone() {
                list = list.context_menu(menu).part_of(of.clone());
            }
            if let Some(page) = settings_page {
                list = list.selection_shown(move || !page.get());
            }
            let footer = Column::new().padding(Space::Xs).child(list);
            surface = surface.child(View::from(footer).part("footer"));
        }
        if !actions.is_empty() {
            let actions = slot_tagged(
                Surface::new().padding(Space::Xs).child(
                    Row::new()
                        .gap(Space::Control)
                        .align(Align::Center)
                        .children(actions),
                ),
                tags::SIDEBAR_ACTIONS,
            );
            surface = surface.child(View::from(actions).part("actions"));
        }
        if let Some(label) = label {
            surface = surface.a11y_label(label);
        }
        match of {
            None => surface.into(),
            Some(of) => scoped_for(Some(of), move || surface.into()),
        }
    }
}

/// A sidebar item's badge, hidden while empty, by idiom: a macOS source
/// list shows a count as plain secondary text (a filled pill there means
/// unread or attention); GNOME's sidebars and Windows' navigation views show
/// it as a pill (an InfoBadge on Windows), on the theme's badge style.
/// A plain count on the selected row takes the colour of the row's title,
/// with the list's focus and without it, since secondary text on the
/// selection fill is too faint to read (3.95:1 in macOS dark).
fn badge_view(badge: Bound<String>) -> View {
    let text = badge.clone();
    let hidden = move || badge.get().is_empty();
    let theme = use_theme();
    // Read in the accessory's scope, where the count is mounted.
    let on_selection = || {
        crate::reactive::use_context::<crate::components::content::DrawnState>()
            .and_then(|row| row.on_selection())
    };
    let plain = untrack(|| theme.with(|t| !badge_is_pill(t.idiom.platform)));
    let mut count = Text::dynamic(move || text.get())
        .text_style(TextRole::Caption)
        .dynamic_color(move || {
            theme.with(|t| match badge_is_pill(t.idiom.platform) {
                true => (t.components.badge.rest.foreground).unwrap_or(ColorToken::OnAccent.into()),
                false => on_selection()
                    .map_or(ColorToken::SecondaryLabel.into(), crate::theme::Color::from),
            })
        });
    if plain {
        count
            .el_mut()
            .handlers
            .set_row_text(crate::rows::RowText::Title);
    }
    let surface = crate::components::content::paint_with(
        Surface::new()
            .padding((Space::Xs, Space::Xxs))
            .hidden(hidden)
            .child(count),
        |t| match badge_is_pill(t.idiom.platform) {
            true => t.components.badge,
            false => ComponentStyle::default(),
        },
        || ControlState::Rest,
    );
    slot_tagged(surface, tags::SIDEBAR_BADGE).into()
}

/// Whether `platform`'s sidebars show a count as a filled pill (GNOME,
/// Windows) rather than as plain text (macOS).
fn badge_is_pill(platform: Platform) -> bool {
    platform != Platform::MacOS
}

// ---------------------------------------------------------------------------
// NavigationSplit and Inspector

/// The props of an [`Inspector`].
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct InspectorProps {
    /// Its width range; `None`: the theme's sidebar width.
    pub width: Option<WidthRange>,
    /// The window width below which it hides ([`INSPECTOR_WIDTH`]).
    pub collapse_below: f32,
}

impl Default for InspectorProps {
    fn default() -> Self {
        Self {
            width: None,
            collapse_below: INSPECTOR_WIDTH,
        }
    }
}

/// A trailing pane of a [`NavigationSplit`] (an inspector split item on
/// macOS, a right pane on Windows, an overlay split on GNOME). It hides
/// below [`InspectorProps::collapse_below`] and comes back, at the width it
/// had, when the window widens. The user may collapse it by dragging its
/// divider.
pub struct Inspector {
    pub props: InspectorProps,
    /// The `content` slot.
    pub content: Slot,
}

impl Inspector {
    pub fn new<V: Into<View>>(content: impl Fn() -> V + 'static) -> Self {
        Self {
            props: InspectorProps::default(),
            content: slot(content),
        }
    }

    pub fn width(mut self, width: WidthRange) -> Self {
        self.props.width = Some(width);
        self
    }

    pub fn collapse_below(mut self, width: f32) -> Self {
        self.props.collapse_below = width;
        self
    }
}

/// The props of a [`NavigationSplit`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct NavigationSplitProps {
    /// The sidebar's width range; `None`: the theme's
    /// [`LayoutMetrics::sidebar_width`](crate::theme::LayoutMetrics).
    pub sidebar_width: Option<WidthRange>,
    /// The window width below which the sidebar collapses
    /// ([`COMPACT_WIDTH`]).
    pub collapse_below: f32,
    /// Persist the divider positions across launches under this name.
    pub autosave: Option<String>,
    /// The title of the button that shows the collapsed sidebar.
    pub sidebar_title: String,
    /// With a [`detail`](NavigationSplit::detail): the content pane's
    /// width range beside it; `None`: the theme's sidebar width.
    pub content_width: Option<WidthRange>,
    /// The title of the button that goes back from a stacked detail to the
    /// content.
    pub back_title: String,
    /// How the user moves the divider after the sidebar.
    pub dividers: SplitDividers,
    /// What assistive technology is told of that divider.
    pub split_strings: SplitStrings,
}

impl Default for NavigationSplitProps {
    fn default() -> Self {
        let split_strings = SplitStrings {
            resize: "Resize Sidebar".to_string(),
            ..SplitStrings::default()
        };
        Self {
            sidebar_width: None,
            collapse_below: COMPACT_WIDTH,
            autosave: None,
            sidebar_title: "Show Sidebar".to_string(),
            content_width: None,
            back_title: "Back".to_string(),
            dividers: SplitDividers::default(),
            split_strings,
        }
    }
}

/// A sidebar, content and an optional [`Inspector`], on a split view
/// (`DESIGN_SYSTEM.md` §5.2).
///
/// Below [`NavigationSplitProps::collapse_below`] the sidebar collapses
/// and the content takes the window; a button above the content then shows
/// the sidebar over the content, and choosing a destination (any change of
/// the selection the app binds) hides it again. The selection is the app's
/// signal, so it survives collapsing; widening the window restores the
/// sidebar at the divider position it had. On a backend without split
/// views the panes are composed from surfaces, with the same collapsing, and
/// the divider after the sidebar is the core's own ([`SplitView`]).
///
/// With a [`detail`](Self::detail) the split has three panes: the
/// sidebar, the content (a list of notes, say) at
/// [`NavigationSplitProps::content_width`], and the detail (the note)
/// taking the rest. Below `collapse_below` the content and the detail
/// stack: the app's [`detail_shown`](Self::detail_shown) signal chooses
/// which is shown, and a Back button above the detail clears it. The
/// sidebar is shown from the stack's root (the content) only. Both stay
/// built while hidden, so neither loses its state.
///
/// Where the idiom presents settings as a page (Windows), the content
/// pane shows the app's [`Settings`](super::Settings) when they are
/// opened, and the sidebar ends with a Settings button.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::shell::{NavigationSplit, Sidebar, SidebarItem, SidebarSection};
/// let current = signal(Some(1u32));
/// let view: View = NavigationSplit::new(
///     move || Sidebar::new(current)
///         .section(SidebarSection::untitled().item(SidebarItem::new(1, "One"))),
///     move || Dyn::new(move || Text::new(format!("{:?}", current.get())).into()),
/// )
/// .into();
/// ```
pub struct NavigationSplit {
    pub props: NavigationSplitProps,
    /// The `sidebar` slot. Built once, or twice while a collapsed sidebar
    /// is shown over the content.
    pub sidebar: Slot,
    /// The `content` slot. Built once.
    pub content: Slot,
    /// The `inspector` slot.
    pub inspector: Option<Inspector>,
    /// The `detail` slot: a third pane after the content. Built once.
    pub detail: Option<Slot>,
    /// Whether a stacked detail is shown rather than the content (at
    /// compact width). `None`: the split's own, initially `false`.
    pub detail_shown: Option<Signal<bool>>,
}

impl NavigationSplit {
    pub fn new<S: Into<View>, C: Into<View>>(
        sidebar: impl Fn() -> S + 'static,
        content: impl Fn() -> C + 'static,
    ) -> Self {
        Self {
            props: NavigationSplitProps::default(),
            sidebar: slot(sidebar),
            content: slot(content),
            inspector: None,
            detail: None,
            detail_shown: None,
        }
    }

    /// A third pane after the content (see the type's docs).
    pub fn detail<D: Into<View>>(mut self, detail: impl Fn() -> D + 'static) -> Self {
        self.detail = Some(slot(detail));
        self
    }

    /// The signal that chooses between the content and the detail while
    /// they stack: the app sets it when the user opens an item, and the
    /// Back button clears it. It is left as it is when the window widens,
    /// so narrowing again shows what was shown.
    pub fn detail_shown(mut self, shown: Signal<bool>) -> Self {
        self.detail_shown = Some(shown);
        self
    }

    pub fn content_width(mut self, width: WidthRange) -> Self {
        self.props.content_width = Some(width);
        self
    }

    pub fn inspector(mut self, inspector: Inspector) -> Self {
        self.inspector = Some(inspector);
        self
    }

    pub fn sidebar_width(mut self, width: WidthRange) -> Self {
        self.props.sidebar_width = Some(width);
        self
    }

    pub fn collapse_below(mut self, width: f32) -> Self {
        self.props.collapse_below = width;
        self
    }

    pub fn autosave(mut self, name: impl Into<String>) -> Self {
        self.props.autosave = Some(name.into());
        self
    }

    /// How the user moves the divider after the sidebar.
    pub fn dividers(mut self, dividers: SplitDividers) -> Self {
        self.props.dividers = dividers;
        self
    }

    /// What assistive technology is told of that divider, in the app's language.
    pub fn split_strings(mut self, strings: SplitStrings) -> Self {
        self.props.split_strings = strings;
        self
    }
}

impl From<NavigationSplit> for View {
    fn from(split: NavigationSplit) -> View {
        crate::components::content::scoped(move || build_split(split))
    }
}

// TODO(wave 5): a sidebar and inspector toggle in a wide window needs
// `SplitView` controlled collapse; until then only the compact-width
// overlay reveals a collapsed sidebar.
/// Whether the views in this scope are shown, for the ones that act on
/// the window while shown (a split's Show Sidebar item): `Tabs` provides it
/// to each tab's content, which stays mounted while another tab is
/// current. None provided: shown.
#[derive(Clone)]
pub(crate) struct Shown(Rc<dyn Fn() -> bool>);

impl Shown {
    /// Whether the views in this scope are shown (reactive).
    pub(crate) fn get(&self) -> bool {
        (self.0)()
    }
}

thread_local! {
    static NEXT_SPLIT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn next_split_id() -> u64 {
    NEXT_SPLIT.with(|n| {
        n.set(n.get() + 1);
        n.get()
    })
}

/// The width of the pane the view is in, provided to each pane's content.
#[derive(Clone, Copy)]
struct PaneWidth(Signal<f32>);

/// The width, in points, of the [`NavigationSplit`] pane the view is
/// built in: the sidebar's, the content's, the detail's or the
/// inspector's, or the window's outside a split. It follows the divider,
/// the window and a collapsing pane, so a view can choose how many columns
/// fit beside the sidebar; a [`Breakpoint`](crate::Breakpoint) follows the
/// window only. Call it while building (a pane's closure, a `Dyn`
/// builder).
///
/// It is the width layout gave the pane, content that keeps it wider
/// included, and it changes in the batch that changes the pane: what reads
/// it is laid out again before anything is drawn. Content that makes its
/// own pane wider or narrower by what it reads is laid out a few times,
/// then left as it is. A hidden pane's width is 0, and the first build of
/// a pane reads what it would get with nothing else pushing it.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::shell::{use_pane_width, NavigationSplit, Sidebar};
/// let current = signal(None::<u32>);
/// let view: View = NavigationSplit::new(
///     move || Sidebar::new(current),
///     || {
///         let width = use_pane_width();
///         Text::dynamic(move || if width.get() < 480.0 { "Narrow" } else { "Wide" }.into())
///     },
/// )
/// .into();
/// ```
pub fn use_pane_width() -> Memo<f32> {
    match crate::reactive::use_context::<PaneWidth>() {
        Some(pane) => memo(move || pane.0.get()),
        None => {
            let size = crate::use_window_size();
            memo(move || size.get().width)
        }
    }
}

/// `slot`'s view, built with [`use_pane_width`] giving `width`.
fn pane_slot(slot: &Slot, width: Signal<f32>) -> View {
    let slot = slot.clone();
    crate::components::content::scoped(move || {
        crate::reactive::provide_context(PaneWidth(width));
        crate::components::content::build_slot(&slot)
    })
}

/// The narrowest a split's content is drawn beside an inspector, before
/// the inspector hides (R5-W13): the width WinUI's two-pane guidance gives
/// a content pane, and room for a title and a few words a line.
const CONTENT_MIN_WIDTH: f32 = 240.0;

fn build_split(split: NavigationSplit) -> View {
    let NavigationSplit {
        props,
        sidebar,
        content,
        inspector,
        detail,
        detail_shown,
    } = split;
    let theme = use_theme();
    let (sidebar_width, idiom) = theme.with(|t| (t.layout.sidebar_width, t.idiom));
    let width = props.sidebar_width.unwrap_or(sidebar_width);
    let size = crate::use_window_size();
    let compact = memo(move || size.get().width < props.collapse_below);
    // What each pane is shown at, for `use_pane_width`: layout publishes
    // it. Until the first layout, before anything is drawn, a pane is
    // taken to have its ideal width and the content the rest.
    let extent = use_pane_width().get_untracked();
    let beside = |w: Signal<f32>| match w.get_untracked() {
        w if w > 0.0 => w + SPLIT_DIVIDER_THICKNESS,
        _ => 0.0,
    };
    let ideal = |w: WidthRange| w.ideal.clamp(w.min, w.max.max(w.min));
    let sidebar_pane = signal(if compact.get_untracked() {
        0.0
    } else {
        ideal(width)
    });
    // The width this split's panes are given (the window's, or the outer
    // pane's when nested), as layout publishes it. Tracked.
    let split_width = use_pane_width();
    // The content's minimum beside an inspector (R5-W13).
    let content_min = width.min.max(CONTENT_MIN_WIDTH);
    let inspector_shown = inspector.as_ref().map(|inspector| {
        let below = inspector.props.collapse_below;
        let side = ideal(inspector.props.width.unwrap_or(sidebar_width));
        // Hidden below its window width, and where what the split gives
        // the content and the inspector, beside the sidebar as it is
        // shown, cannot hold the content's minimum and the inspector (a
        // nested split, R5-W13). The decision and the allocation use the
        // same width, so a shown inspector never passes the split's edge.
        let hidden = memo(move || {
            let sidebar = match sidebar_pane.get() {
                w if w > 0.0 => w + SPLIT_DIVIDER_THICKNESS,
                _ => 0.0,
            };
            let room = split_width.get() - sidebar;
            size.get().width < below || room < content_min + SPLIT_DIVIDER_THICKNESS + side
        });
        (side, hidden)
    });
    let inspector_pane = signal(match inspector_shown {
        Some((width, hidden)) if !hidden.get_untracked() => width,
        _ => 0.0,
    });
    let content_pane = signal((extent - beside(sidebar_pane) - beside(inspector_pane)).max(0.0));
    // With a detail: whether it is shown stacked over the content.
    let detail_shown = detail
        .as_ref()
        .map(|_| detail_shown.unwrap_or_else(|| crate::reactive::signal(false)));
    let stacked_detail = move || compact.get() && detail_shown.is_some_and(|s| s.get());

    // The settings page, where the idiom has one.
    let context = shell_context();
    let shell = context.and_then(|c| c.app);
    let page_settings = shell
        .as_ref()
        .filter(|s| s.build_settings.borrow().is_some())
        .filter(|_| idiom.settings_presentation == SettingsPresentation::Page)
        // Not inside the settings window itself.
        .filter(|_| crate::reactive::use_context::<super::settings::InSettings>().is_none())
        .cloned();
    let settings_open = match &page_settings {
        Some(shell) => {
            shell.settings.add_page_host();
            let shell = shell.clone();
            let window = crate::runtime::WindowHandle::current().map(|w| w.id());
            crate::reactive::on_cleanup(move || shell.settings.remove_page_host(window));
            Some(shell_page(&page_settings))
        }
        None => None,
    };

    // The Settings entry at the sidebar's foot, in its pane and over the
    // content at compact width.
    let settings_entry: Option<Rc<dyn Fn() -> View>> = settings_open.map(|open| {
        let title = super::command::settings_title(&idiom);
        if idiom.platform == Platform::Windows {
            return Rc::new(move || settings_pane_item(title.to_string(), open))
                as Rc<dyn Fn() -> View>;
        }
        Rc::new(move || {
            Row::new()
                .padding(Space::Xs)
                .child(
                    Button::new(title)
                        .button_style(ButtonStyle::Plain)
                        .on_click(move || open.set(true)),
                )
                .into()
        }) as Rc<dyn Fn() -> View>
    });

    // The sidebar pane.
    let mut sidebar_column = Column::new()
        .grow()
        .child(pane_slot(&sidebar, sidebar_pane));
    sidebar_column.el_mut().interaction.shown_width = Some(sidebar_pane);
    if let Some(entry) = &settings_entry {
        sidebar_column = sidebar_column.child(entry());
    }

    // The content pane, with the button that shows a collapsed sidebar.
    let overlay: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let show_sidebar = {
        let (overlay, sidebar) = (overlay.clone(), sidebar.clone());
        move || {
            if overlay.borrow().as_ref().is_some_and(|h| h.is_open()) {
                return;
            }
            let close: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
            let sidebar = sidebar.clone();
            let close_inner = close.clone();
            let entry = settings_entry.clone();
            let handle = show_overlay(OverlayPlacement::Fill, move || {
                overlay_sidebar(&sidebar, entry.as_deref(), close_inner.clone(), width.ideal)
            });
            *close.borrow_mut() = Some(handle.clone());
            *overlay.borrow_mut() = Some(handle);
        }
    };
    // A widened window takes the sidebar back into its pane, and opening
    // the settings page hides it; it never outlives the split (the overlay
    // belongs to the window).
    // Whether this split is shown (not in another tab, say).
    let shown = crate::reactive::use_context::<Shown>();
    let is_shown = move || shown.as_ref().is_none_or(|s| (s.0)());
    {
        let overlay = overlay.clone();
        let is_shown = is_shown.clone();
        effect(move || {
            let settings = settings_open.is_some_and(|open| open.get());
            if !compact.get() || settings || !is_shown() {
                let handle = overlay.borrow_mut().take();
                if let Some(h) = handle {
                    untrack(|| h.close());
                }
            }
        });
    }
    {
        let overlay = overlay.clone();
        crate::reactive::on_cleanup(move || {
            let handle = overlay.borrow_mut().take();
            if let Some(h) = handle {
                h.close();
            }
        });
    }
    // While collapsed, the window's toolbar shows the sidebar toggle (a
    // shell toolbar's leading item with the sidebar symbol); a window
    // without one shows the same symbol as a button above the content.
    // The window has one toggle: the split shown takes it while collapsed
    // (another tab's split, mounted but hidden, does not), and a split
    // takes back only its own.
    let window_shell =
        crate::runtime::client_window_shell().or_else(|| shell_context().map(|c| c.window));
    let show_sidebar: Rc<dyn Fn()> = Rc::new(show_sidebar);
    if let Some(window) = window_shell.clone() {
        let owner = next_split_id();
        let toggle = super::app::SidebarToggle {
            owner,
            title: props.sidebar_title.clone(),
            show: show_sidebar.clone(),
        };
        let slot = window.sidebar_toggle;
        let owns = move || slot.with(|t| t.as_ref().is_some_and(|t| t.owner == owner));
        effect(move || {
            let active = compact.get() && is_shown() && !stacked_detail();
            untrack(|| {
                if active && !owns() {
                    slot.set(Some(toggle.clone()));
                } else if !active && owns() {
                    slot.set(None);
                }
            });
        });
        crate::reactive::on_cleanup(move || {
            if slot.try_with(|t| t.as_ref().is_some_and(|t| t.owner == owner)) == Ok(true) {
                slot.set(None);
            }
        });
    }
    let in_toolbar = move || window_shell.as_ref().is_some_and(|w| w.shell_toolbar.get());
    let sidebar_title = props.sidebar_title.clone();
    let target = theme.with(|t| t.layout.min_hit_target);
    let reveal = show(
        move || compact.get() && !in_toolbar() && !stacked_detail(),
        move || {
            let show_sidebar = show_sidebar.clone();
            Row::new()
                .padding(Space::Xs)
                .child(slot_tagged(
                    Surface::new()
                        .a11y_role(crate::protocol::AccessibilityRole::Button)
                        .a11y_label(sidebar_title.clone())
                        .tooltip(sidebar_title.clone())
                        .padding(Space::Xxs)
                        // At least the idiom's minimum hit target.
                        .min_width(target)
                        .min_height(target)
                        .align(crate::style::Align::Center)
                        .justify(crate::style::Justify::Center)
                        .on_click(move || show_sidebar())
                        .child(crate::view::icons::icon(Icon::Sidebar)),
                    tags::SIDEBAR_SHOW,
                ))
                .into()
        },
    );

    let main: View = match (detail, detail_shown) {
        (Some(detail), Some(shown)) => {
            let content_width = props.content_width.unwrap_or(sidebar_width);
            content_and_detail(
                &content,
                &detail,
                shown,
                compact,
                content_width,
                content_pane.get_untracked(),
                props.back_title.clone(),
            )
        }
        _ => pane_slot(&content, content_pane),
    };
    let mut content_column = Column::new()
        .grow()
        .child(reveal)
        .child(match &settings_open {
            Some(open) => {
                let open = *open;
                Column::new()
                    .grow()
                    .hidden(move || open.get())
                    .child(main)
                    .into()
            }
            None => main,
        });
    if let (Some(open), Some(shell)) = (settings_open, page_settings.clone()) {
        content_column = content_column.child(show(
            move || open.get(),
            move || super::settings::page_view(&shell),
        ));
    }

    // The inspector: at its ideal width (within its limits) at the
    // trailing edge, the content taking the rest; hidden below its width.
    // Not a nested `SplitView`, whose last pane takes the remaining space
    // and ignores its maximum.
    // TODO(wave 5): a draggable inspector divider needs a `SplitView`
    // whose flexible pane is not the last.
    content_column.el_mut().interaction.shown_width = Some(content_pane);
    let content_view: View = match inspector {
        None => content_column.into(),
        Some(inspector) => {
            let (side_width, hidden) = inspector_shown.expect("the split has an inspector");
            let mut content = content_column;
            content.el_mut().style.flex_basis = crate::style::Dim::Px(0.0);
            // The content keeps its minimum beside a shown inspector; with
            // the inspector hidden it yields to the split, rather than
            // overflowing a window too narrow even for it.
            content.el_mut().interaction.restyle = Some(Rc::new(move |style| {
                style.min_width =
                    crate::style::Dim::Px(if hidden.get() { 0.0 } else { content_min });
            }));
            let mut side = Column::new()
                .width(side_width)
                .hidden(move || hidden.get())
                .child(pane_slot(&inspector.content, inspector_pane));
            side.el_mut().interaction.shown_width = Some(inspector_pane);
            side.el_mut().style.flex_shrink = 0.0;
            side.el_mut().style.align_self = Some(Align::Stretch);
            Row::new()
                .grow()
                .align(Align::Stretch)
                .child(content)
                .child(crate::view::Divider::new().hidden(move || hidden.get()))
                .child(side)
                .into()
        }
    };
    let mut view = SplitView::new()
        .pane(
            Pane::new(sidebar_column)
                .size(width.ideal)
                .limits(width.min, width.max)
                .collapsible(),
        )
        .pane(Pane::new(content_view).limits(width.min, f32::INFINITY))
        .collapse_below(props.collapse_below)
        .dividers(props.dividers)
        .strings(props.split_strings);
    if let Some(name) = props.autosave {
        view = view.autosave(name);
    }
    view.into()
}

/// The content and the detail of a three-pane split: side by side, the
/// content at its width; stacked below the compact width, with a Back
/// button above the detail.
// TODO(wave 5): a draggable divider between them needs a `SplitView` whose
// panes can hide (the stacked case); until then it is fixed, like the
// inspector's.
fn content_and_detail(
    content: &Slot,
    detail: &Slot,
    shown: Signal<bool>,
    compact: crate::reactive::Memo<bool>,
    width: WidthRange,
    room: f32,
    back_title: String,
) -> View {
    let stacked = move || compact.get() && shown.get();
    let ideal = width.ideal.clamp(width.min, width.max.max(width.min));
    // What each is shown at before the first layout: side by side, the
    // list at its width and the detail at the rest; stacked, the one shown
    // has all of it.
    let (list_width, detail_width) = match (compact.get_untracked(), shown.get_untracked()) {
        (true, true) => (0.0, room),
        (true, false) => (room, 0.0),
        (false, _) => (ideal, (room - ideal - SPLIT_DIVIDER_THICKNESS).max(0.0)),
    };
    let (list_width, detail_width) = (signal(list_width), signal(detail_width));
    let mut list = Column::new()
        .hidden(move || compact.get() && shown.get())
        .child(pane_slot(content, list_width));
    {
        let el = list.el_mut();
        el.interaction.shown_width = Some(list_width);
        el.style.align_self = Some(Align::Stretch);
        el.interaction.restyle = Some(Rc::new(move |style| {
            if compact.get() {
                // The stack's root takes the window.
                style.width = crate::style::Dim::Auto;
                style.flex_grow = 1.0;
                style.flex_shrink = 1.0;
                style.flex_basis = crate::style::Dim::Px(0.0);
                style.min_width = crate::style::Dim::Px(0.0);
            } else {
                style.width = crate::style::Dim::Px(ideal);
                style.flex_grow = 0.0;
                style.flex_shrink = 1.0;
                style.flex_basis = crate::style::Dim::Auto;
                style.min_width = crate::style::Dim::Px(width.min);
            }
        }));
    }
    let (target, platform) = use_theme().with(|t| (t.layout.min_hit_target, t.idiom.platform));
    let back = show(stacked, move || {
        let icon = if platform == Platform::Windows {
            Icon::ArrowLeft
        } else {
            Icon::ChevronLeft
        };
        Row::new()
            .padding(Space::Xs)
            .child(slot_tagged(
                Surface::new()
                    .a11y_role(crate::protocol::AccessibilityRole::Button)
                    .a11y_label(back_title.clone())
                    .tooltip(back_title.clone())
                    .padding(Space::Xxs)
                    // At least the idiom's minimum hit target.
                    .min_width(target)
                    .min_height(target)
                    .align(crate::style::Align::Center)
                    .justify(crate::style::Justify::Center)
                    .on_click(move || shown.set(false))
                    .child(crate::view::icons::icon(icon)),
                tags::DETAIL_BACK,
            ))
            .into()
    });
    let mut detail_column = Column::new()
        .grow()
        .hidden(move || compact.get() && !shown.get())
        .child(back)
        .child(pane_slot(detail, detail_width));
    {
        let el = detail_column.el_mut();
        el.interaction.shown_width = Some(detail_width);
        el.style.flex_basis = crate::style::Dim::Px(0.0);
        el.style.align_self = Some(Align::Stretch);
    }
    Row::new()
        .grow()
        .align(Align::Stretch)
        .child(list)
        .child(crate::view::Divider::new().hidden(move || compact.get()))
        .child(detail_column)
        .into()
}

/// The settings-open signal of a page-presenting shell.
fn shell_page(shell: &Option<Rc<super::app::ShellShared>>) -> Signal<bool> {
    shell.as_ref().expect("a shell").settings.page()
}

/// Provided while a collapsed sidebar is shown over the content: how to
/// hide it.
#[derive(Clone)]
struct TransientSidebar(Rc<RefCell<Option<OverlayHandle>>>);

/// Windows' Settings destination at the navigation pane's foot (R5-W14):
/// a pane row like the others, with the settings glyph, selected while
/// the settings page shows.
fn settings_pane_item(title: String, open: Signal<bool>) -> View {
    let selected = signal(open.get_untracked().then_some(()));
    effect(move || {
        let shown = open.get().then_some(());
        if untrack(|| selected.get()) != shown {
            untrack(|| selected.set(shown));
        }
    });
    effect(move || {
        if selected.get().is_some() && !untrack(|| open.get()) {
            untrack(|| open.set(true));
        }
    });
    let mut row = ListRowProps::new(title.clone());
    row.icon = Some(crate::protocol::Icon::Settings.into());
    row.test_id = Some("sidebar.settings".into());
    let list = List::from_items(vec![ListItem::new((), row)])
        .label(title)
        .selection(selected)
        .style(ListStyle::Sidebar)
        .sizing(ListSizing::FitContent)
        .invoke(move || open.set(true));
    Column::new().padding(Space::Xs).child(list).into()
}

/// The sidebar shown over the content at compact width: the sidebar slot
/// built again on the sidebar surface at the leading edge, above a scrim
/// that hides it when clicked (or on Escape).
fn overlay_sidebar(
    sidebar: &Slot,
    settings_entry: Option<&dyn Fn() -> View>,
    close: Rc<RefCell<Option<OverlayHandle>>>,
    width: f32,
) -> View {
    let dismiss = {
        let close = close.clone();
        move || {
            let handle = close.borrow().clone();
            if let Some(h) = handle {
                h.close();
            }
        }
    };
    let escape = dismiss.clone();
    let mut scrim = Surface::new()
        .background(ColorToken::Scrim)
        .focusable(false)
        .a11y_hidden(true)
        .on_click(dismiss.clone());
    scrim.el_mut().style = crate::style::Style {
        absolute: Some([Some(0.0); 4]), // pinned on all four edges
        ..crate::style::Style::default()
    };
    let shown_width = signal(width);
    let mut panel = crate::view::overlay::takes_presses(Surface::new())
        .role(SurfaceRole::Sidebar)
        .width(width)
        .on_key_down(move |key, _| {
            if key == Key::Escape {
                escape();
            }
        })
        .child({
            crate::reactive::provide_context(TransientSidebar(close));
            pane_slot(sidebar, shown_width)
        })
        .children(settings_entry.map(|entry| entry()));
    panel.el_mut().interaction.shown_width = Some(shown_width);
    Row::new()
        .grow()
        .align(Align::Stretch)
        .child(scrim)
        .child(panel)
        .into()
}

// ---------------------------------------------------------------------------
// Tabs

/// How [`Tabs`] present their tab strip.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum TabsStyle {
    /// By the idiom: a segmented control on macOS, a tab bar (Windows'
    /// selector bar, GNOME's view switcher) elsewhere.
    #[default]
    Automatic,
    /// A segmented control above the content.
    Segmented,
    /// A row of tabs with the current one marked.
    Bar,
}

/// The props of a [`Tab`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct TabProps<K> {
    pub key: K,
    pub title: String,
    pub icon: Option<Icon>,
}

/// One peer view of a [`Tabs`].
pub struct Tab<K> {
    pub props: TabProps<K>,
    /// The `content` slot, built once.
    pub content: Slot,
}

impl<K> Tab<K> {
    pub fn new<V: Into<View>>(
        key: K,
        title: impl Into<String>,
        content: impl Fn() -> V + 'static,
    ) -> Self {
        Self {
            props: TabProps {
                key,
                title: title.into(),
                icon: None,
            },
            content: slot(content),
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.props.icon = Some(icon);
        self
    }
}

/// Peer views, one current (`DESIGN_SYSTEM.md` §5.2). The app binds the
/// current tab's key. Every tab's content is built once and kept while
/// another tab is current, so its state (scroll position, an unsaved
/// edit, focus) survives switching.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::shell::{Tab, Tabs};
/// let current = signal("general");
/// let tabs: View = Tabs::new(current)
///     .tab(Tab::new("general", "General", || Text::new("General")))
///     .tab(Tab::new("advanced", "Advanced", || Text::new("Advanced")))
///     .into();
/// ```
pub struct Tabs<K: 'static> {
    pub selection: Signal<K>,
    pub tabs: Vec<Tab<K>>,
    pub style: TabsStyle,
    /// The tab strip's accessible name ("Tabs" by default).
    pub label: String,
}

impl<K: PartialEq + Clone + 'static> Tabs<K> {
    pub fn new(selection: Signal<K>) -> Self {
        Self {
            selection,
            tabs: Vec::new(),
            style: TabsStyle::Automatic,
            label: "Tabs".to_string(),
        }
    }

    pub fn tab(mut self, tab: Tab<K>) -> Self {
        self.tabs.push(tab);
        self
    }

    pub fn style(mut self, style: TabsStyle) -> Self {
        self.style = style;
        self
    }

    /// The tab strip's accessible name.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }
}

impl<K: PartialEq + Clone + 'static> From<Tabs<K>> for View {
    fn from(tabs: Tabs<K>) -> View {
        crate::components::content::scoped(move || build_tabs(tabs))
    }
}

fn build_tabs<K: PartialEq + Clone + 'static>(tabs: Tabs<K>) -> View {
    let Tabs {
        selection,
        tabs,
        style,
        label,
    } = tabs;
    let idiom = use_theme().with(|t| t.idiom);
    let style = match style {
        TabsStyle::Automatic if idiom.platform == Platform::MacOS => TabsStyle::Segmented,
        TabsStyle::Automatic => TabsStyle::Bar,
        other => other,
    };
    let keys: Rc<Vec<K>> = Rc::new(tabs.iter().map(|t| t.props.key.clone()).collect());
    let strip: View = match style {
        TabsStyle::Segmented => {
            let keys_sel = keys.clone();
            let keys_set = keys.clone();
            Row::new()
                .justify(Justify::Center)
                .child(
                    Segmented::new(tabs.iter().map(|t| t.props.title.clone()))
                        .a11y_label(label.clone())
                        .selected(move || {
                            let k = selection.get();
                            keys_sel.iter().position(|x| *x == k).unwrap_or(0)
                        })
                        .on_select(move |i| {
                            if let Some(k) = keys_set.get(i) {
                                selection.set(k.clone());
                            }
                        }),
                )
                .into()
        }
        _ => {
            // The current tab's underline, where the theme draws one: a
            // memo read where the strip mounts, so a kit switched at run
            // time redraws the strip (review r1 minor).
            let theme = use_theme();
            let underline = memo(move || {
                theme.with(|t| {
                    let rest = t.components.tab_indicator.rest;
                    let height = rest.height?.resolve(t);
                    Some((
                        rest.width.map(|w| w.resolve(t)),
                        height,
                        rest.radius.map_or(0.0, |r| r.resolve(t)),
                    ))
                })
            });
            let metas: Rc<Vec<TabProps<K>>> = Rc::new(
                tabs.iter()
                    .map(|t| TabProps {
                        key: t.props.key.clone(),
                        title: t.props.title.clone(),
                        icon: t.props.icon,
                    })
                    .collect(),
            );
            crate::view::Dyn::new(move || bar_strip(&metas, selection, &label, underline.get()))
                .into()
        }
    };
    let mut body = Column::new().grow();
    let parent = crate::reactive::use_context::<Shown>();
    for tab in tabs {
        let key = tab.props.key.clone();
        // The tab's content is shown while the tab is current (and the
        // tabs are shown).
        let shown_key = key.clone();
        let parent = parent.clone();
        // Its own scope, built as it mounts, so what it builds (also
        // scoped, built later) finds the context.
        let content = crate::components::content::scoped(move || {
            crate::reactive::provide_context(Shown(Rc::new(move || {
                selection.with(|s| *s == shown_key) && parent.as_ref().is_none_or(|p| (p.0)())
            })));
            crate::components::content::build_slot(&tab.content)
        });
        body = body.child(
            Column::new()
                .grow()
                .hidden(move || selection.with(|s| *s != key))
                .child(content),
        );
    }
    Column::new()
        .grow()
        .gap(Space::Control)
        .child(strip)
        .child(body)
        .into()
}

/// A press gives the tab the focus where the backend does not, as GTK's own tabs
/// take it.
fn focused_by_press(tab: Surface, handle: &crate::FocusHandle) -> Surface {
    use crate::protocol::{PointerButton, PointerMask, PointerPhase};
    if !crate::controls::pressed_control_needs_focus(AccessibilityRole::RadioButton) {
        return tab;
    }
    let handle = handle.clone();
    tab.on_pointer_events(PointerMask::PRESS, move |event| {
        if event.phase == PointerPhase::Down && event.button == Some(PointerButton::Primary) {
            handle.focus();
        }
    })
}

/// A tab bar: one tab per entry of `tabs`, with the theme's `underline`
/// under the current one when it draws one. Left and Right (Up and Down
/// too) move to the previous or next tab, select it and focus it, as
/// WinUI's SelectorBar and a radio group do (review r1 minor).
fn bar_strip<K: PartialEq + Clone + 'static>(
    tabs: &Rc<Vec<TabProps<K>>>,
    selection: Signal<K>,
    label: &str,
    underline: Option<(Option<f32>, f32, f32)>,
) -> View {
    let mut row = Row::new().gap(Space::Xxs);
    let handles: Rc<Vec<crate::FocusHandle>> =
        Rc::new(tabs.iter().map(|_| crate::FocusHandle::new()).collect());
    for (index, tab) in tabs.iter().enumerate() {
        let key = tab.key.clone();
        let key_sel = key.clone();
        let selected = move || selection.with(|s| *s == key_sel);
        let state = {
            let selected = selected.clone();
            move || {
                if selected() {
                    ControlState::Selected
                } else {
                    ControlState::Rest
                }
            }
        };
        let mut content = Row::new().gap(Space::Xs).align(Align::Center);
        if let Some(icon) = tab.icon {
            content = content.child(crate::view::icon(icon));
        }
        let tab_view: View = match underline {
            None => content.child(Text::new(tab.title.clone())).into(),
            Some((width, height, radius)) => {
                // A semibold title on the current tab, as the
                // selector bar draws it.
                let title = tab.title.clone();
                let current = selected.clone();
                let content = content.child(crate::view::Dyn::new(move || {
                    let weight = if current() {
                        crate::theme::FontWeight::SEMIBOLD
                    } else {
                        crate::theme::FontWeight::REGULAR
                    };
                    Text::new(title.clone()).weight(weight).into()
                }));
                let mut line = Surface::new().height(height).a11y_hidden(true);
                line = match width {
                    Some(w) => line.width(w),
                    None => line.align_self(Align::Stretch),
                };
                line.el_mut()
                    .push_static_prop(crate::protocol::Prop::CornerRadius(radius));
                let line = paint_component_in(line, |c| c.tab_indicator, state.clone());
                Column::new()
                    .gap(Space::Xxs)
                    .align(Align::Center)
                    .child(content)
                    .child(slot_tagged(line, tags::TAB_INDICATOR))
                    .into()
            }
        };
        let surface = paint_component_in(
            Surface::new()
                .padding((Space::Md, Space::Xs))
                .a11y_role(AccessibilityRole::RadioButton)
                .a11y_label(tab.title.clone())
                .a11y_selected(selected)
                .on_click(move || selection.set(key.clone()))
                .focus_handle(&handles[index])
                .on_key_press({
                    let (tabs, handles) = (tabs.clone(), handles.clone());
                    move |k, modifiers| {
                        let step: isize = match k {
                            Key::ArrowLeft | Key::ArrowUp if modifiers.is_empty() => -1,
                            Key::ArrowRight | Key::ArrowDown if modifiers.is_empty() => 1,
                            _ => return false,
                        };
                        let count = tabs.len() as isize;
                        let next = (index as isize + step).rem_euclid(count) as usize;
                        selection.set(tabs[next].key.clone());
                        handles[next].focus();
                        true
                    }
                })
                .child(tab_view),
            |c| c.tab,
            state,
        );
        let surface = focused_by_press(surface, &handles[index]);
        row = row.child(slot_tagged(surface, tags::TAB));
    }
    // One choice of several, as the segmented strip is and as AppKit's
    // own tabs are (radio buttons): the protocol has no tab roles.
    Surface::new()
        .a11y_role(AccessibilityRole::RadioGroup)
        .a11y_label(label)
        .child(row)
        .into()
}
