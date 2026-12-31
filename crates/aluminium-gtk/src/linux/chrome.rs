//! Window chrome: the header bar, title and subtitle, window styles,
//! insets, the primary menu and toolbars ("Window styles and insets" and
//! "Toolbars" in the contract; GNOME HIG header bars).
//!
//! * **With libadwaita** the window's content is an `AdwToolbarView`
//!   whose top bar is an `AdwHeaderBar`, titled by an `AdwWindowTitle`
//!   (title and subtitle). There is no menu bar: the app's menus are the
//!   submenus of the *primary menu*, a `GtkMenuButton` (`open-menu-
//!   symbolic`) at the header bar's end, which also holds the toolbar's
//!   `Secondary` items. Toolbar items go where libadwaita puts them:
//!   `Navigation` at the start, `Primary` at the end, `Principal` and
//!   `Search` in the title's place (a `GtkSearchEntry`).
//! * **Without it** a `GtkHeaderBar` is the window's title bar (title and
//!   subtitle in the title widget) and the menu bar stays above the
//!   content. Toolbar items go in the header bar as with libadwaita, and
//!   the primary menu holds only the toolbar's `Secondary` items.
//! * **Styles.** `Plain` and `Unified` are the same on GNOME: the header
//!   bar is the toolbar's band. `FullSizeContent` runs the content under
//!   a flat header bar (`extend-content-to-top-edge`, or the header bar
//!   overlaid on the content without libadwaita) and reports the band's
//!   height as the top inset: once the window is laid out, after every
//!   toolbar change, and whenever the content is resized (a scale change,
//!   full screen); never while it is unchanged. The window buttons are in
//!   the band, so the leading and trailing insets are 0.

use super::{dispatch, Shared};
use aluminium_core::protocol::{
    Event, ModalToolbar, NativeToolbar, NativeToolbarItem, ToolbarItemId, ToolbarItemKind,
    ToolbarPlacement, WindowControls, WindowId, WindowInsets, WindowStyle,
};
use gtk4::gio;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The action-group prefix of a window's toolbar items (secondary items
/// are menu entries).
const TOOLBAR_GROUP: &str = "tb";

/// The header bar, whichever kind.
#[derive(Clone)]
enum Header {
    Gtk(gtk4::HeaderBar),
    #[cfg(feature = "libadwaita")]
    Adw(libadwaita::HeaderBar),
}

impl Header {
    fn widget(&self) -> gtk4::Widget {
        match self {
            Header::Gtk(h) => h.clone().upcast(),
            #[cfg(feature = "libadwaita")]
            Header::Adw(h) => h.clone().upcast(),
        }
    }

    fn pack_start(&self, child: &impl IsA<gtk4::Widget>) {
        match self {
            Header::Gtk(h) => h.pack_start(child),
            #[cfg(feature = "libadwaita")]
            Header::Adw(h) => h.pack_start(child),
        }
    }

    fn pack_end(&self, child: &impl IsA<gtk4::Widget>) {
        match self {
            Header::Gtk(h) => h.pack_end(child),
            #[cfg(feature = "libadwaita")]
            Header::Adw(h) => h.pack_end(child),
        }
    }

    fn set_title_widget(&self, child: Option<&gtk4::Widget>) {
        match self {
            Header::Gtk(h) => h.set_title_widget(child),
            #[cfg(feature = "libadwaita")]
            Header::Adw(h) => h.set_title_widget(child),
        }
    }
}

/// The title and subtitle, whichever kind.
#[derive(Clone)]
enum Title {
    /// A vertical box of two labels (GTK's header bar styles `.title` and
    /// `.subtitle`).
    Gtk {
        root: gtk4::Box,
        title: gtk4::Label,
        subtitle: gtk4::Label,
    },
    #[cfg(feature = "libadwaita")]
    Adw(libadwaita::WindowTitle),
}

impl Title {
    fn new() -> Self {
        #[cfg(feature = "libadwaita")]
        if super::adw::enabled() {
            return Title::Adw(libadwaita::WindowTitle::new("", ""));
        }
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.set_valign(gtk4::Align::Center);
        let title = gtk4::Label::new(None);
        title.add_css_class("title");
        title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let subtitle = gtk4::Label::new(None);
        subtitle.add_css_class("subtitle");
        subtitle.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        subtitle.set_visible(false);
        root.append(&title);
        root.append(&subtitle);
        Title::Gtk {
            root,
            title,
            subtitle,
        }
    }

    fn widget(&self) -> gtk4::Widget {
        match self {
            Title::Gtk { root, .. } => root.clone().upcast(),
            #[cfg(feature = "libadwaita")]
            Title::Adw(t) => t.clone().upcast(),
        }
    }

    fn set_title(&self, text: &str) {
        match self {
            Title::Gtk { title, .. } => title.set_text(text),
            #[cfg(feature = "libadwaita")]
            Title::Adw(t) => t.set_title(text),
        }
    }

    fn set_subtitle(&self, text: &str) {
        match self {
            Title::Gtk { subtitle, .. } => {
                subtitle.set_text(text);
                subtitle.set_visible(!text.is_empty());
            }
            #[cfg(feature = "libadwaita")]
            Title::Adw(t) => t.set_subtitle(text),
        }
    }

    fn title(&self) -> String {
        match self {
            Title::Gtk { title, .. } => title.text().to_string(),
            #[cfg(feature = "libadwaita")]
            Title::Adw(t) => t.title().to_string(),
        }
    }

    fn subtitle(&self) -> String {
        match self {
            Title::Gtk { subtitle, .. } => subtitle.text().to_string(),
            #[cfg(feature = "libadwaita")]
            Title::Adw(t) => t.subtitle().to_string(),
        }
    }
}

/// A toolbar item's widget, for state updates and the test driver.
#[derive(Clone)]
pub(crate) enum ItemWidget {
    Button(gtk4::Button),
    Toggle(gtk4::ToggleButton),
    Search(gtk4::SearchEntry),
    /// A `Secondary` item: an entry of the primary menu.
    MenuEntry(gio::SimpleAction),
    /// A separator or flexible space.
    Decoration(gtk4::Widget),
}

impl ItemWidget {
    pub(crate) fn widget(&self) -> Option<gtk4::Widget> {
        match self {
            ItemWidget::Button(b) => Some(b.clone().upcast()),
            ItemWidget::Toggle(b) => Some(b.clone().upcast()),
            ItemWidget::Search(s) => Some(s.clone().upcast()),
            ItemWidget::MenuEntry(_) => None,
            ItemWidget::Decoration(w) => Some(w.clone()),
        }
    }
}

/// One window's chrome.
pub(crate) struct Chrome {
    header: Header,
    title: Title,
    style: WindowStyle,
    /// The `AdwToolbarView` (libadwaita), or the overlay a full-size
    /// window's header bar floats in (GTK).
    #[cfg(feature = "libadwaita")]
    toolbar_view: Option<libadwaita::ToolbarView>,
    /// The primary menu, created on first need (libadwaita).
    primary: RefCell<Option<gtk4::MenuButton>>,
    /// The app menus' model, shown in the primary menu.
    app_menus: RefCell<Option<gio::MenuModel>>,
    /// The toolbar's items, in order, with their widgets.
    items: RefCell<Vec<(NativeToolbarItem, ItemWidget)>>,
    /// The boxes of the toolbar's items, by [`Part`]; the title's part
    /// replaces the title while it has any.
    parts: RefCell<[Option<gtk4::Box>; 3]>,
    actions: gio::SimpleActionGroup,
    /// The last insets reported (full-size windows).
    insets: Cell<Option<WindowInsets>>,
    /// What the modal surfaces over the window leave of the toolbar and the
    /// primary menu: the rest is shown insensitive.
    covered: Cell<Option<ModalToolbar>>,
    /// A programmatic toggle is under way: its `toggled` is not the user's.
    quiet: Rc<Cell<bool>>,
}

/// Build `window`'s chrome around `content` (the vertical box the menu bar
/// and the root canvas live in) and make it the window's content.
pub(crate) fn build(
    window: &gtk4::ApplicationWindow,
    content: &gtk4::Box,
    title: &str,
    subtitle: &str,
    style: WindowStyle,
) -> Chrome {
    let titles = Title::new();
    titles.set_title(title);
    titles.set_subtitle(subtitle);
    let actions = gio::SimpleActionGroup::new();
    window.insert_action_group(TOOLBAR_GROUP, Some(&actions));
    let full = style == WindowStyle::FullSizeContent;

    #[cfg(feature = "libadwaita")]
    if super::adw::enabled() {
        let header = libadwaita::HeaderBar::new();
        header.set_title_widget(Some(&titles.widget()));
        let view = libadwaita::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(content));
        if full {
            view.set_extend_content_to_top_edge(true);
            view.set_top_bar_style(libadwaita::ToolbarStyle::Flat);
        }
        super::adw::set_window_content(window, view.upcast_ref());
        return Chrome {
            header: Header::Adw(header),
            title: titles,
            style,
            toolbar_view: Some(view),
            primary: RefCell::new(None),
            app_menus: RefCell::new(None),
            items: RefCell::new(Vec::new()),
            parts: RefCell::default(),
            actions,
            insets: Cell::new(None),
            covered: Cell::new(None),
            quiet: Rc::default(),
        };
    }

    let header = gtk4::HeaderBar::new();
    header.set_title_widget(Some(&titles.widget()));
    if full {
        // The content fills the window; the header bar floats over its top
        // edge. An invisible title bar keeps client-side decorations.
        header.add_css_class("flat");
        header.set_valign(gtk4::Align::Start);
        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(content));
        overlay.add_overlay(&header);
        let hidden = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        hidden.set_visible(false);
        window.set_titlebar(Some(&hidden));
        super::adw::set_window_content(window, overlay.upcast_ref());
    } else {
        window.set_titlebar(Some(&header));
        super::adw::set_window_content(window, content.upcast_ref());
    }
    Chrome {
        header: Header::Gtk(header),
        title: titles,
        style,
        #[cfg(feature = "libadwaita")]
        toolbar_view: None,
        primary: RefCell::new(None),
        app_menus: RefCell::new(None),
        items: RefCell::new(Vec::new()),
        parts: RefCell::default(),
        actions,
        insets: Cell::new(None),
        covered: Cell::new(None),
        quiet: Rc::default(),
    }
}

impl Chrome {
    pub(crate) fn set_title(&self, title: &str) {
        self.title.set_title(title);
    }

    pub(crate) fn set_subtitle(&self, subtitle: &str) {
        self.title.set_subtitle(subtitle);
    }

    /// The title and subtitle the header bar shows.
    pub(crate) fn titles(&self) -> (String, String) {
        (self.title.title(), self.title.subtitle())
    }

    pub(crate) fn style(&self) -> WindowStyle {
        self.style
    }

    /// Leave the title bar's minimise, maximise and close buttons out
    /// where `controls` turns them off: the desktop's own layout
    /// (`gtk-decoration-layout`) less those buttons. GTK already drops
    /// maximise from a window that is not resizable, and close from one
    /// that is not deletable; this keeps the layout honest for both.
    pub(crate) fn set_controls(&self, controls: WindowControls) {
        if controls == WindowControls::ALL {
            return;
        }
        let layout = gtk4::Settings::default()
            .and_then(|s| s.gtk_decoration_layout())
            .map(|l| l.to_string())
            .unwrap_or_else(|| "menu:minimize,maximize,close".to_string());
        let layout = without_buttons(&layout, controls);
        match &self.header {
            Header::Gtk(header) => header.set_decoration_layout(Some(&layout)),
            #[cfg(feature = "libadwaita")]
            Header::Adw(header) => header.set_decoration_layout(Some(&layout)),
        }
    }

    /// Whether no modal surface covers an item (`search`: a search field).
    fn uncovered(&self, search: bool) -> bool {
        ModalToolbar::lets_through(self.covered.get(), search)
    }

    /// The header bar.
    pub(crate) fn header(&self) -> gtk4::Widget {
        self.header.widget()
    }

    /// Whether the app's menus live in the primary menu (libadwaita: no
    /// menu bar).
    pub(crate) fn uses_primary_menu(&self) -> bool {
        #[cfg(feature = "libadwaita")]
        return self.toolbar_view.is_some();
        #[cfg(not(feature = "libadwaita"))]
        false
    }

    /// The app's menus as the primary menu shows them (libadwaita).
    pub(crate) fn app_menus(&self) -> Option<gio::MenuModel> {
        self.app_menus.borrow().clone()
    }

    /// The toolbar's button or field that `widget` is in, the primary menu's
    /// included; `None` for a decoration and the window's own.
    pub(super) fn has(&self, widget: &gtk4::Widget) -> Option<ItemWidget> {
        let within = |of: &gtk4::Widget| widget == of || widget.is_ancestor(of);
        let items = self.items.borrow();
        let mut items = items.iter().map(|(_, item)| item);
        let item = items.find(|item| {
            let own = !matches!(item, ItemWidget::Decoration(_));
            own && item.widget().is_some_and(|w| within(&w))
        });
        let menu = || {
            let menu = self.primary.borrow().clone()?;
            let button = menu.first_child().and_downcast()?;
            within(menu.upcast_ref()).then_some(ItemWidget::Button(button))
        };
        item.cloned().or_else(menu)
    }

    /// The toolbar's buttons and the primary menu's, each with the control it
    /// belongs to.
    pub(super) fn buttons(&self) -> Vec<(gtk4::Widget, gtk4::Button)> {
        let items = self.items.borrow();
        let own = items.iter().filter_map(|(_, item)| match item {
            ItemWidget::Button(button) => Some((button.clone().upcast(), button.clone())),
            ItemWidget::Toggle(button) => Some((button.clone().upcast(), button.clone().upcast())),
            _ => None,
        });
        let menu = self.primary.borrow().clone();
        let menu = menu.and_then(|menu| {
            let button = menu.first_child().and_downcast()?;
            Some((menu.upcast(), button))
        });
        own.chain(menu).collect()
    }

    /// The primary menu button, when it is shown.
    pub(crate) fn primary_menu(&self) -> Option<gtk4::MenuButton> {
        self.primary.borrow().clone()
    }

    /// Show `menus` (the app's menu bar, as submenus) in the primary menu;
    /// `None` removes them.
    pub(crate) fn set_app_menus(&self, menus: Option<gio::MenuModel>) {
        self.app_menus.replace(menus);
        self.sync_primary_menu();
    }

    /// Build the primary menu's model: the toolbar's secondary items, then
    /// the app's menus. No button while both are empty.
    fn sync_primary_menu(&self) {
        let top = gio::Menu::new();
        let secondary = gio::Menu::new();
        for (item, widget) in self.items.borrow().iter() {
            if let ItemWidget::MenuEntry(_) = widget {
                let entry = gio::MenuItem::new(
                    Some(&item.title),
                    Some(&format!("{TOOLBAR_GROUP}.{}", action_name(item.id))),
                );
                secondary.append_item(&entry);
            }
        }
        if secondary.n_items() > 0 {
            top.append_section(None, &secondary);
        }
        if let Some(menus) = self.app_menus.borrow().as_ref() {
            if menus.n_items() > 0 {
                top.append_section(None, menus);
            }
        }
        let mut primary = self.primary.borrow_mut();
        if top.n_items() == 0 {
            if let Some(button) = primary.take() {
                button.unparent_from_header(&self.header);
            }
            return;
        }
        let button = primary.get_or_insert_with(|| {
            let button = gtk4::MenuButton::new();
            button.set_icon_name("open-menu-symbolic");
            button.set_primary(true);
            button.set_tooltip_text(Some("Main Menu"));
            button.set_sensitive(self.uncovered(false));
            self.header.pack_end(&button);
            button
        });
        button.set_menu_model(Some(&top));
    }

    /// The header bar's height that GTK counts in the window's default
    /// size but the content does not get (0 for a full-size window).
    pub(crate) fn band_height(&self) -> i32 {
        if self.style == WindowStyle::FullSizeContent {
            return 0;
        }
        let (_, natural, _, _) = self
            .header
            .widget()
            .measure(gtk4::Orientation::Vertical, -1);
        natural
    }

    /// The insets last reported for the window (full-size windows).
    pub(crate) fn reported_insets(&self) -> Option<WindowInsets> {
        self.insets.get()
    }

    /// The widget of toolbar item `item`, and the item.
    pub(crate) fn item(&self, item: ToolbarItemId) -> Option<(NativeToolbarItem, ItemWidget)> {
        self.items
            .borrow()
            .iter()
            .find(|(i, _)| i.id == item)
            .cloned()
    }

    /// Every toolbar item, in order.
    pub(crate) fn items(&self) -> Vec<(NativeToolbarItem, ItemWidget)> {
        self.items.borrow().clone()
    }
}

trait UnparentFromHeader {
    fn unparent_from_header(&self, header: &Header);
}

impl UnparentFromHeader for gtk4::MenuButton {
    fn unparent_from_header(&self, header: &Header) {
        remove_from_header(header, self.upcast_ref());
    }
}

fn remove_from_header(header: &Header, child: &gtk4::Widget) {
    match header {
        Header::Gtk(h) => h.remove(child),
        #[cfg(feature = "libadwaita")]
        Header::Adw(h) => h.remove(child),
    }
}

fn action_name(id: ToolbarItemId) -> String {
    format!("item-{}", id.0)
}

/// Install `toolbar` in `window` in the place of the current one, or remove
/// it. An item the window has already (the same id, in the same placement)
/// keeps its widget, which never leaves its parent, also when its order
/// changes (GTK moves a child among its siblings): so a search field keeps
/// its text, selection, focus and an unfinished composition.
pub(crate) fn set_toolbar(shared: &Rc<Shared>, window: WindowId, toolbar: Option<NativeToolbar>) {
    let state = shared.state.borrow();
    let Some(entry) = state.windows.get(&window) else {
        debug_assert!(false, "SetToolbar for unknown {window:?}");
        return;
    };
    let chrome = &entry.chrome;
    let items = toolbar.map(|t| t.items).unwrap_or_default();
    let menu_before = chrome.menu_entries();
    let mut old = chrome.items.take();
    let mut kept = Vec::new();
    for item in &items {
        let at = old.iter().position(|(o, _)| stays(o, item));
        kept.push(at.map(|at| old.remove(at)));
    }
    // Take down what goes.
    for (_, widget) in old {
        match widget {
            ItemWidget::MenuEntry(action) => chrome.actions.remove_action(&action.name()),
            other => {
                if let Some(w) = other.widget() {
                    take_out(&w);
                }
            }
        }
    }
    // Start items in order after the earlier ones; end items in order
    // before the primary menu: a box per part keeps the order.
    let mut last: [Option<gtk4::Widget>; 3] = Default::default();
    let mut built = Vec::new();
    for (item, kept) in items.into_iter().zip(kept) {
        let widget = match kept {
            Some((old, widget)) => {
                if old != item {
                    update_item(chrome, &item, &widget);
                }
                widget
            }
            None => build_item(shared, window, chrome, &item),
        };
        if let Some(w) = widget.widget() {
            let part = Part::of(item.placement);
            let area = chrome.part(part);
            let last = &mut last[part as usize];
            if w.parent().as_ref() == Some(area.upcast_ref()) {
                area.reorder_child_after(&w, last.as_ref());
            } else {
                area.insert_child_after(&w, last.as_ref());
            }
            *last = Some(w);
        }
        built.push((item, widget));
    }
    chrome.drop_empty_parts();
    chrome.items.replace(built);
    let menu_changed = chrome.menu_entries() != menu_before;
    if menu_changed {
        chrome.sync_primary_menu();
    }
    drop(state);
    if menu_changed {
        super::menu::watch_bar(shared, window);
    }
    after_layout(shared, window);
}

/// A part of the header bar that holds toolbar items.
#[derive(Clone, Copy)]
enum Part {
    Start,
    Title,
    End,
}

impl Part {
    fn of(placement: ToolbarPlacement) -> Self {
        match placement {
            ToolbarPlacement::Navigation => Part::Start,
            ToolbarPlacement::Principal | ToolbarPlacement::Search => Part::Title,
            _ => Part::End,
        }
    }
}

impl Chrome {
    /// The box of `part`, in the header bar.
    fn part(&self, part: Part) -> gtk4::Box {
        let mut parts = self.parts.borrow_mut();
        let area = parts[part as usize].get_or_insert_with(|| {
            let area = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            match part {
                Part::Start => self.header.pack_start(&area),
                Part::Title => self.header.set_title_widget(Some(area.upcast_ref())),
                Part::End => self.header.pack_end(&area),
            }
            area
        });
        area.clone()
    }

    /// Remove the boxes without an item; the title comes back.
    fn drop_empty_parts(&self) {
        let mut parts = self.parts.borrow_mut();
        for part in [Part::Start, Part::Title, Part::End] {
            let place = &mut parts[part as usize];
            let Some(area) = place.take_if(|area| area.first_child().is_none()) else {
                continue;
            };
            match part {
                Part::Title => self.header.set_title_widget(Some(&self.title.widget())),
                _ => remove_from_header(&self.header, area.upcast_ref()),
            }
        }
    }

    /// The toolbar's entries of the primary menu, as it shows them.
    fn menu_entries(&self) -> Vec<(ToolbarItemId, String)> {
        let items = self.items.borrow();
        let entries = items
            .iter()
            .filter(|(_, widget)| matches!(widget, ItemWidget::MenuEntry(_)));
        entries.map(|(i, _)| (i.id, i.title.clone())).collect()
    }
}

fn take_out(widget: &gtk4::Widget) {
    let parent = widget.parent().and_downcast::<gtk4::Box>();
    if let Some(parent) = parent {
        parent.remove(widget);
    }
}

/// Whether `item` keeps the widget of `old`: the same item, in its
/// placement, still a button or a toggle as it was.
fn stays(old: &NativeToolbarItem, item: &NativeToolbarItem) -> bool {
    old.id == item.id
        && old.placement == item.placement
        && old.checked.is_some() == item.checked.is_some()
}

/// Give a kept item's widget the item's new properties.
fn update_item(chrome: &Chrome, item: &NativeToolbarItem, widget: &ItemWidget) {
    match (widget, &item.kind) {
        (ItemWidget::Search(entry), ToolbarItemKind::Search { placeholder }) => {
            entry.set_placeholder_text(Some(placeholder));
            entry.update_property(&[gtk4::accessible::Property::Label(&item.title)]);
        }
        (ItemWidget::Button(button), _) => dress(button, item),
        (ItemWidget::Toggle(toggle), _) => dress(toggle.upcast_ref(), item),
        _ => {}
    }
    show_state(chrome, widget, item.enabled, item.checked);
}

/// A button's icon or title, and its tooltip.
fn dress(button: &gtk4::Button, item: &NativeToolbarItem) {
    match item.icon.and_then(super::icons::name) {
        Some(name) => {
            button.set_icon_name(name);
            button.update_property(&[gtk4::accessible::Property::Label(&item.title)]);
        }
        None => {
            button.reset_property(gtk4::AccessibleProperty::Label);
            button.set_label(&item.title);
        }
    }
    let tooltip = match item.tooltip.is_empty() {
        true => &item.title,
        false => &item.tooltip,
    };
    button.set_tooltip_text(Some(tooltip));
}

fn build_item(
    shared: &Rc<Shared>,
    window: WindowId,
    chrome: &Chrome,
    item: &NativeToolbarItem,
) -> ItemWidget {
    let id = item.id;
    let report = {
        let weak = Rc::downgrade(shared);
        move || {
            if let Some(shared) = weak.upgrade() {
                let enabled = shared
                    .state
                    .borrow()
                    .windows
                    .get(&window)
                    .and_then(|w| w.chrome.item(id))
                    .is_some_and(|(i, _)| i.enabled);
                if enabled {
                    dispatch(&shared, Event::ToolbarAction { window, item: id });
                }
            }
        }
    };
    if item.placement == ToolbarPlacement::Secondary && matches!(item.kind, ToolbarItemKind::Button)
    {
        // A checked command keeps its state: a boolean-state action, which
        // the menu draws with a check mark. Activating it only reports;
        // the app's new `checked` comes back as the state.
        let action = match item.checked {
            Some(checked) => {
                gio::SimpleAction::new_stateful(&action_name(id), None, &checked.to_variant())
            }
            None => gio::SimpleAction::new(&action_name(id), None),
        };
        action.set_enabled(item.enabled && chrome.uncovered(false));
        action.connect_activate(move |_, _| report());
        chrome.actions.add_action(&action);
        return ItemWidget::MenuEntry(action);
    }
    match &item.kind {
        ToolbarItemKind::Search { placeholder } => {
            let entry = gtk4::SearchEntry::new();
            entry.set_placeholder_text(Some(placeholder));
            entry.set_sensitive(item.enabled && chrome.uncovered(true));
            entry.update_property(&[gtk4::accessible::Property::Label(&item.title)]);
            let weak = Rc::downgrade(shared);
            // Every edit (`search-changed` waits 150 ms).
            entry.connect_changed(move |entry| {
                if let Some(shared) = weak.upgrade() {
                    if !shared.suppress.get() {
                        dispatch(
                            &shared,
                            Event::ToolbarSearchChanged {
                                window,
                                item: id,
                                text: entry.text().to_string(),
                            },
                        );
                    }
                }
            });
            entry.connect_activate(move |_| report());
            super::refuse::guard_editable(shared, &entry, |_| false);
            if let Some(text) = entry.delegate() {
                super::ime::mark(&text);
            }
            ItemWidget::Search(entry)
        }
        ToolbarItemKind::Separator => {
            ItemWidget::Decoration(gtk4::Separator::new(gtk4::Orientation::Vertical).upcast())
        }
        ToolbarItemKind::FlexibleSpace => {
            let space = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            space.set_hexpand(true);
            ItemWidget::Decoration(space.upcast())
        }
        _ => match item.checked {
            Some(checked) => {
                let toggle = gtk4::ToggleButton::new();
                dress(toggle.upcast_ref(), item);
                toggle.set_sensitive(item.enabled && chrome.uncovered(false));
                toggle.set_active(checked);
                let quiet = chrome.quiet.clone();
                toggle.connect_toggled(move |_| {
                    if !quiet.get() {
                        report();
                    }
                });
                ItemWidget::Toggle(toggle)
            }
            None => {
                let button = gtk4::Button::new();
                dress(&button, item);
                button.set_sensitive(item.enabled && chrome.uncovered(false));
                button.connect_clicked(move |_| report());
                ItemWidget::Button(button)
            }
        },
    }
}

/// Show toolbar item `item` as the app last set it (its button flipped
/// itself, and the press was refused).
pub(crate) fn restore_item(shared: &Shared, window: WindowId, item: ToolbarItemId) {
    let data = {
        let state = shared.state.borrow();
        let entry = state.windows.get(&window);
        entry.and_then(|entry| entry.chrome.item(item))
    };
    if let Some((data, _)) = data {
        set_item_state(shared, window, item, data.enabled, data.checked);
    }
}

/// The widget of toolbar item `item`, if it has one of its own.
pub(crate) fn item_widget(
    shared: &Shared,
    window: WindowId,
    item: ToolbarItemId,
) -> Option<gtk4::Widget> {
    let state = shared.state.borrow();
    let (_, widget) = state.windows.get(&window)?.chrome.item(item)?;
    widget.widget()
}

/// `SetToolbarItemState`: update one item in place (an id not in the
/// current toolbar is ignored).
pub(crate) fn set_item_state(
    shared: &Shared,
    window: WindowId,
    item: ToolbarItemId,
    enabled: bool,
    checked: Option<bool>,
) {
    let state = shared.state.borrow();
    let Some(entry) = state.windows.get(&window) else {
        return;
    };
    let chrome = &entry.chrome;
    let mut items = chrome.items.borrow_mut();
    let Some((data, widget)) = items.iter_mut().find(|(i, _)| i.id == item) else {
        return;
    };
    data.enabled = enabled;
    data.checked = checked;
    show_state(chrome, widget, enabled, checked);
}

/// Disable what a modal surface covers of the toolbar and the primary menu
/// of each window it has come over (`covered`), or enable those nothing is
/// over any more, as far as the app has them enabled. The window's own
/// buttons stay.
pub(crate) fn sync_covered(shared: &Shared, covered: bool) {
    let any = super::behind::has_modals(shared);
    let mut menus = Vec::new();
    let state = shared.state.borrow();
    for (id, entry) in &state.windows {
        let chrome = &entry.chrome;
        let now = any.then(|| super::keys::over_toolbar(shared, *id));
        let now = now.flatten();
        if now.is_some() != covered || chrome.covered.replace(now) == now {
            continue;
        }
        for (item, widget) in chrome.items.borrow().iter() {
            show_state(chrome, widget, item.enabled, item.checked);
        }
        if let Some(button) = chrome.primary.borrow().as_ref() {
            menus.push((button.clone(), chrome.uncovered(false)));
        }
    }
    drop(state);
    for (button, enabled) in menus {
        // An open menu closes as its button is disabled.
        super::pointer::set_sensitive(&button, enabled);
    }
}

fn show_state(chrome: &Chrome, widget: &ItemWidget, enabled: bool, checked: Option<bool>) {
    let search = matches!(widget, ItemWidget::Search(_));
    let enabled = enabled && chrome.uncovered(search);
    match widget {
        ItemWidget::Button(b) => super::pointer::set_sensitive(b, enabled),
        ItemWidget::Toggle(t) => {
            super::pointer::set_sensitive(t, enabled);
            if let Some(checked) = checked {
                chrome.quiet.set(true);
                t.set_active(checked);
                chrome.quiet.set(false);
            }
        }
        ItemWidget::Search(s) => super::pointer::set_sensitive(s, enabled),
        ItemWidget::MenuEntry(a) => {
            a.set_enabled(enabled);
            if let (Some(checked), Some(_)) = (checked, a.state()) {
                a.set_state(&checked.to_variant());
            }
        }
        ItemWidget::Decoration(_) => {}
    }
}

/// Report `window`'s insets once its next frame is laid out.
pub(crate) fn after_layout(shared: &Rc<Shared>, window: WindowId) {
    let gtk_window = match shared.state.borrow().windows.get(&window) {
        Some(entry) if entry.chrome.style == WindowStyle::FullSizeContent => entry.window.clone(),
        _ => return,
    };
    let weak = Rc::downgrade(shared);
    let report = move || {
        if let Some(shared) = weak.upgrade() {
            sync_window_insets(&shared, window);
        }
    };
    let Some(clock) = gtk_window.frame_clock() else {
        // Not realized yet: the first `map` reports.
        let once = Cell::new(Some(report));
        gtk_window.connect_map(move |_| {
            if let Some(report) = once.take() {
                glib_idle(report);
            }
        });
        return;
    };
    let handler: Rc<Cell<Option<gtk4::glib::SignalHandlerId>>> = Rc::default();
    let slot = handler.clone();
    let id_clock = clock.clone();
    let connected = clock.connect_after_paint(move |_| {
        if let Some(handler) = slot.take() {
            id_clock.disconnect(handler);
        }
        report();
    });
    handler.set(Some(connected));
    clock.request_phase(gtk4::gdk::FrameClockPhase::PAINT);
}

fn glib_idle(f: impl FnOnce() + 'static) {
    gtk4::glib::idle_add_local_once(f);
}

/// Report `window`'s insets if they changed (full-size windows).
pub(crate) fn sync_window_insets(shared: &Rc<Shared>, window: WindowId) {
    let found = shared.state.borrow().windows.get(&window).map(|entry| {
        let chrome = &entry.chrome;
        (
            chrome.style,
            chrome.header.widget(),
            chrome.insets.get(),
            entry.root.clone(),
        )
    });
    let Some((style, header, last, root)) = found else {
        return;
    };
    // Not before the header bar is laid out (mapped, with a height).
    if style != WindowStyle::FullSizeContent || !header.is_mapped() || header.height() == 0 {
        return;
    }
    // The band's bottom edge in the content's coordinates.
    let bottom = gtk4::graphene::Point::new(0.0, header.height() as f32);
    let Some(edge) = header.compute_point(&root, &bottom) else {
        return;
    };
    let insets = WindowInsets::new(edge.y().max(0.0).round(), 0.0, 0.0);
    if last == Some(insets) {
        return;
    }
    if let Some(entry) = shared.state.borrow().windows.get(&window) {
        entry.chrome.insets.set(Some(insets));
    }
    dispatch(shared, Event::WindowInsetsChanged { window, insets });
}

/// Turn off every route to a window control `controls` turns off, not
/// only its title-bar button: a title-bar double-click, the title bar's
/// window menu (both through GTK's `window.toggle-maximized` and
/// `window.minimize` actions) and, as a backstop, a window manager's own
/// route (a keyboard shortcut, a compositor's title-bar gesture), whose
/// maximise or minimise is undone. The app's own Window menu roles are
/// refused in `menu::perform_role`.
pub(crate) fn enforce_controls(
    window: &gtk4::ApplicationWindow,
    header: &gtk4::Widget,
    controls: WindowControls,
) {
    let controls = controls.effective();
    if controls.zoomable && controls.minimizable {
        return;
    }
    let disable = move |w: &gtk4::ApplicationWindow| {
        if !controls.zoomable {
            w.action_set_enabled("window.toggle-maximized", false);
        }
        if !controls.minimizable {
            w.action_set_enabled("window.minimize", false);
        }
    };
    disable(window);
    // GTK enables the actions again whenever the window's size policy,
    // modality or parent changes, and as it maps.
    for property in ["resizable", "modal", "transient-for", "deletable"] {
        window.connect_notify_local(Some(property), move |w, _| disable(w));
    }
    window.connect_realize(move |w| disable(w));
    window.connect_map(move |w| disable(w));
    if !controls.zoomable {
        // The title bar's double-click (GTK's `gtk-titlebar-double-click`,
        // toggle-maximize by default): claimed before the title bar's
        // window handle sees it, unless it is on a control of its own (a
        // toolbar button's second click stays the button's).
        let click = gtk4::GestureClick::new();
        click.set_button(gtk4::gdk::BUTTON_PRIMARY);
        click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        click.connect_pressed(|gesture, presses, x, y| {
            if presses < 2 {
                return;
            }
            let Some(bar) = gesture.widget() else {
                return;
            };
            let mut at = bar.pick(x, y, gtk4::PickFlags::DEFAULT);
            while let Some(widget) = at.filter(|w| *w != bar) {
                if widget.is::<gtk4::Button>()
                    || widget.is::<gtk4::MenuButton>()
                    || widget.is::<gtk4::Editable>()
                {
                    return;
                }
                at = widget.parent();
            }
            gesture.set_state(gtk4::EventSequenceState::Claimed);
        });
        header.add_controller(click);
        window.connect_maximized_notify(|w| {
            if w.is_maximized() {
                w.unmaximize();
            }
        });
        window.connect_fullscreened_notify(|w| {
            if w.is_fullscreen() {
                w.unfullscreen();
            }
        });
    }
    if !controls.minimizable {
        let watch = |w: &gtk4::ApplicationWindow| {
            let Some(toplevel) = w
                .surface()
                .and_then(|s| s.downcast::<gtk4::gdk::Toplevel>().ok())
            else {
                return;
            };
            let window = w.downgrade();
            toplevel.connect_state_notify(move |t| {
                if t.state().contains(gtk4::gdk::ToplevelState::MINIMIZED) {
                    if let Some(w) = window.upgrade() {
                        w.present();
                    }
                }
            });
        };
        if window.is_realized() {
            watch(window);
        }
        window.connect_realize(move |w| watch(w));
    }
}

/// A `gtk-decoration-layout` string (`"icon:minimize,maximize,close"`)
/// without the buttons `controls` turns off.
pub(crate) fn without_buttons(layout: &str, controls: WindowControls) -> String {
    let controls = controls.effective();
    let keep = |button: &str| match button {
        "minimize" => controls.minimizable,
        "maximize" => controls.zoomable,
        "close" => controls.closable,
        _ => true,
    };
    layout
        .split(':')
        .map(|side| {
            side.split(',')
                .filter(|b| !b.is_empty() && keep(b.trim()))
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join(":")
}

#[cfg(test)]
mod controls_tests {
    use super::*;

    #[test]
    fn the_layout_loses_what_is_off_and_keeps_its_sides() {
        let off = |f: fn(&mut WindowControls)| {
            let mut c = WindowControls::ALL;
            f(&mut c);
            c
        };
        let all = "icon:minimize,maximize,close";
        assert_eq!(without_buttons(all, WindowControls::ALL), all);
        assert_eq!(
            without_buttons(all, off(|c| c.minimizable = false)),
            "icon:maximize,close"
        );
        assert_eq!(
            without_buttons(all, off(|c| c.resizable = false)),
            "icon:minimize,close",
            "not resizable: no maximise either"
        );
        assert_eq!(
            without_buttons("close,maximize:menu", off(|c| c.closable = false)),
            "maximize:menu"
        );
        assert_eq!(
            without_buttons("appmenu:close", off(|c| c.zoomable = false)),
            "appmenu:close"
        );
    }
}
