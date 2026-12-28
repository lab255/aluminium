//! The Aluminium gallery: every component in every state, in a sidebar app
//! (`docs/design/WAVE4B.md` §3.2).
//!
//! A `NavigationSplit` holds a sidebar of nine destinations in two
//! sections and a detail page per destination. The window's toolbar has
//! the appearance commands and a search field that filters the sidebar.
//! Each page is a `Page` of groups; inside a group a `Grid` has one column
//! per state and one row per variant, so captures are comparable across
//! platforms and runs.
//!
//! Everything runs under `Theme::system()`, the platform's own design
//! system. Only the Design kit page shows a kit, inside a `ThemeScope`.
//! What differs per platform (the sidebar's look, where the toolbar's
//! commands go, alert button order, grouped forms) comes from the idiom,
//! the preset and the backend's capabilities, never from this file.
//!
//! The sample data is fixed, and nothing reads the clock, the network or
//! the user's files, so every capture scene
//! (`tests/visual/scenes/gallery.scenes`) is deterministic. Every
//! destination has `test_id("nav.<destination>")` on its page, and every
//! state-matrix cell `test_id("<page>.<control>.<state>")`.
//!
//! The test kit compiles this file on its own (its `build.rs` copies
//! `src/main.rs`), so the whole gallery lives in this one file.
//!
//! Run natively:            cargo run -p gallery-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p gallery-rs

use aluminium::cells::{CellGridHandle, GridFrame, GridSize};
use aluminium::components::content::NavigableRow;
use aluminium::components::layout::{ControlSizeScope, Grid, GridColumn, GridItem, PageWidth};
use aluminium::components::shell::{
    use_pane_width, Alert, AlertAction, Command, CommandButton, CommandGroup, CommandMenu,
    Commands, Dialog, Inspector, NavigationSplit, Sidebar, SidebarItem, SidebarSection, StatusBar,
    Tab, Tabs, Toast, Toolbar as ShellToolbar, ToolbarItem as ShellToolbarItem,
};
use aluminium::controls::{SearchField, Segmented};
use aluminium::prelude::*;
use aluminium::style::{Align, Dim, Style};
use aluminium::theme::{DesignKit, FormContext, FormStyle};

/// The window's default content size (WAVE4B §3.2: 960 × 640), in points.
/// A window size is the app's choice; no token describes it.
pub const DEFAULT_SIZE: (f32, f32) = (960.0, 640.0);

/// The window's minimum content size (WAVE4B §3.2: 480 × 400), in points:
/// below the 600-point compact breakpoint, so the sidebar collapses.
pub const MIN_SIZE: (f32, f32) = (480.0, 400.0);

/// The height of a frame that holds a nested split view or an empty state
/// on a scrolling page, in points. A frame inside a scroll view has no
/// height of its own to fill, and no token gives a specimen's height.
const FRAME_HEIGHT: f32 = 220.0;
/// The process table's height on the Tables page.
const TABLE_HEIGHT: f32 = 320.0;

// ---------------------------------------------------------------------------
// Destinations

/// The gallery's nine destinations.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Destination {
    Controls,
    Text,
    Forms,
    Lists,
    Dialogs,
    Navigation,
    Feedback,
    Layout,
    Kit,
}

impl Destination {
    /// Every destination, in sidebar order.
    pub const ALL: [Destination; 9] = [
        Destination::Controls,
        Destination::Text,
        Destination::Forms,
        Destination::Lists,
        Destination::Dialogs,
        Destination::Navigation,
        Destination::Feedback,
        Destination::Layout,
        Destination::Kit,
    ];

    /// The title in the sidebar, the window title and the page heading.
    pub fn title(self) -> &'static str {
        match self {
            Destination::Controls => "Controls",
            Destination::Text => "Text",
            Destination::Forms => "Forms",
            Destination::Lists => "Lists",
            Destination::Dialogs => "Dialogs",
            Destination::Navigation => "Navigation",
            Destination::Feedback => "Feedback",
            Destination::Layout => "Layout",
            Destination::Kit => "Design kit",
        }
    }

    /// The stable id: the page's `test_id` is `nav.<id>`, and its cells'
    /// are `<id>.<control>.<state>`.
    pub fn id(self) -> &'static str {
        match self {
            Destination::Controls => "controls",
            Destination::Text => "text",
            Destination::Forms => "forms",
            Destination::Lists => "lists",
            Destination::Dialogs => "dialogs",
            Destination::Navigation => "navigation",
            Destination::Feedback => "feedback",
            Destination::Layout => "layout",
            Destination::Kit => "kit",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Destination::Controls => Icon::Settings,
            Destination::Text => Icon::Document,
            Destination::Forms => Icon::Edit,
            Destination::Lists => Icon::List,
            Destination::Dialogs => Icon::Info,
            Destination::Navigation => Icon::Sidebar,
            Destination::Feedback => Icon::Bell,
            Destination::Layout => Icon::Grid,
            Destination::Kit => Icon::Star,
        }
    }

    /// Whether it is in the sidebar's System section (else Components).
    fn is_system(self) -> bool {
        matches!(self, Destination::Layout | Destination::Kit)
    }
}

/// The window's appearance, chosen with the View menu's commands (also in
/// the toolbar).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Mode {
    Automatic,
    Light,
    Dark,
}

impl Mode {
    const ALL: [Mode; 3] = [Mode::Automatic, Mode::Light, Mode::Dark];

    fn command_id(self) -> &'static str {
        match self {
            Mode::Automatic => "appearance.automatic",
            Mode::Light => "appearance.light",
            Mode::Dark => "appearance.dark",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Mode::Automatic => "Automatic",
            Mode::Light => "Light",
            Mode::Dark => "Dark",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Mode::Automatic => Icon::Fullscreen,
            Mode::Light => Icon::Sun,
            Mode::Dark => Icon::Moon,
        }
    }

    fn window_appearance(self) -> WindowAppearance {
        match self {
            Mode::Automatic => WindowAppearance::System,
            Mode::Light => WindowAppearance::Light,
            Mode::Dark => WindowAppearance::Dark,
        }
    }
}

// ---------------------------------------------------------------------------
// State

/// The app's state: shared by the commands, the toolbar and the window.
/// Every signal is created once, before the app starts, so rebuilding a
/// page (a `Dyn` over the selection or the breakpoint) keeps every value.
#[derive(Clone, Copy)]
pub struct Gallery {
    /// The sidebar's selection.
    pub selection: Signal<Option<Destination>>,
    /// The toolbar search field's text, which filters the sidebar.
    pub filter: Signal<String>,
    /// The appearance the window is forced to.
    pub mode: Signal<Mode>,
    /// The Layout page's metrics overlay.
    pub overlay: Signal<bool>,
    /// Whether the Forms page shows its icon and subtitle rows instead of
    /// the form styles.
    pub form_rows: Signal<bool>,
    /// Whether the date pickers are shown instead of the Controls page.
    pub show_pickers: Signal<bool>,
    /// Whether the colour pickers are shown instead of the Controls page.
    pub show_colors: Signal<bool>,
    /// Whether the terminal is shown instead of the Text page.
    pub show_terminal: Signal<bool>,
    /// Whether the Lists page builds only its visible rows (a native table
    /// where the backend has one), for comparing the two lists.
    pub visible_rows: Signal<bool>,
    /// Whether the Tables page is shown instead of the Lists page.
    pub show_tables: Signal<bool>,
    /// What the last sample command did (the context menu's commands).
    pub last_command: Signal<String>,
    controls: ControlsState,
    /// The Design kit page's specimens: the platform's, then each of
    /// [`kits`] in order. Kept here, as each page's state is, so edits
    /// survive a visit to another page.
    kit: [ControlsState; KIT_SPECIMENS],
    pickers: PickersState,
    terminal: TerminalState,
    tables: TablesState,
    forms: FormsState,
    lists: ListsState,
    dialogs: DialogsState,
    navigation: NavigationState,
    feedback: FeedbackState,
}

impl Gallery {
    /// Fresh state, on the Controls page.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            selection: signal(Some(Destination::Controls)),
            filter: signal(String::new()),
            mode: signal(Mode::Automatic),
            overlay: signal(false),
            form_rows: signal(false),
            show_pickers: signal(false),
            show_colors: signal(false),
            show_terminal: signal(false),
            visible_rows: signal(false),
            show_tables: signal(false),
            last_command: signal(String::new()),
            controls: ControlsState::new(),
            kit: std::array::from_fn(|_| ControlsState::new()),
            pickers: PickersState::new(),
            terminal: TerminalState::new(),
            tables: TablesState::new(),
            forms: FormsState::new(),
            lists: ListsState::new(),
            dialogs: DialogsState::new(),
            navigation: NavigationState::new(),
            feedback: FeedbackState::new(),
        }
    }

    /// Draw the Pickers page in `design`: 0 the platform's, then each kit.
    pub fn set_picker_design(&self, design: usize) {
        self.pickers.design.set(design);
    }

    /// Draw the Terminal page in `design`: 0 the platform's, then each kit.
    pub fn set_terminal_design(&self, design: usize) {
        self.terminal.design.set(design);
    }

    /// Draw the Tables page in `design`: 0 the platform's, then each kit.
    pub fn set_table_design(&self, design: usize) {
        self.tables.design.set(design);
    }
}

// ---------------------------------------------------------------------------
// The app

fn main() -> Result<(), aluminium::AluError> {
    app().run()
}

/// The gallery app: its name, commands and one window. Public so the
/// tests in `tests/` build exactly what `main` runs.
pub fn app() -> App {
    let gallery = Gallery::new();
    let (width, height) = DEFAULT_SIZE;
    let (min_width, min_height) = MIN_SIZE;
    App::new()
        .name("Aluminium Gallery")
        .commands(move || commands(gallery))
        .window(
            Window::new(Destination::Controls.title(), move || window(gallery))
                .size(width, height)
                .min_size(min_width, min_height)
                .toolbar(move || toolbar(gallery).into()),
        )
}

/// Every command, declared once. The menu bar, the toolbar, the context
/// menu specimen and the primary menu (on GNOME, or where there is no
/// menu bar) all come from these.
pub fn commands(gallery: Gallery) -> Commands {
    let appearance = Mode::ALL.map(|mode| {
        Command::new(mode.command_id(), mode.title())
            .icon(mode.icon())
            .help(format!(
                "Show the gallery in the {} appearance",
                mode.title()
            ))
            .checked_with(move || gallery.mode.get() == mode)
            .on_invoke(move || gallery.mode.set(mode))
    });
    let sample = |id: &str, title: &str, done: &'static str| {
        let last = gallery.last_command;
        Command::new(id, title).on_invoke(move || last.set(done.to_string()))
    };
    Commands::standard()
        .group(CommandGroup::View, appearance)
        .command(
            CommandGroup::View,
            Command::new("view.metrics", "Show Metrics Overlay")
                .icon(Icon::Grid)
                .checked_with(move || gallery.overlay.get())
                .on_invoke(move || gallery.overlay.update(|on| *on = !*on)),
        )
        .command(
            CommandGroup::View,
            Command::new("view.form-rows", "Show Form Rows")
                .icon(Icon::List)
                .help("Show rows with icons and subtitles on the Forms page")
                .checked_with(move || gallery.form_rows.get())
                .on_invoke(move || {
                    gallery.form_rows.update(|on| *on = !*on);
                    if gallery.form_rows.get() {
                        gallery.selection.set(Some(Destination::Forms));
                    }
                }),
        )
        .command(
            CommandGroup::View,
            Command::new("view.pickers", "Show Pickers")
                .icon(Icon::Calendar)
                .help("Show the date and time pickers on the Controls page")
                .checked_with(move || gallery.show_pickers.get())
                .on_invoke(move || {
                    gallery.show_pickers.update(|on| *on = !*on);
                    gallery.show_colors.set(false);
                    if gallery.show_pickers.get() {
                        gallery.selection.set(Some(Destination::Controls));
                    }
                }),
        )
        .command(
            CommandGroup::View,
            Command::new("view.colors", "Show Color Pickers")
                .help("Show the color pickers on the Controls page")
                .checked_with(move || gallery.show_colors.get())
                .on_invoke(move || {
                    gallery.show_colors.update(|on| *on = !*on);
                    gallery.show_pickers.set(false);
                    if gallery.show_colors.get() {
                        gallery.selection.set(Some(Destination::Controls));
                    }
                }),
        )
        .command(
            CommandGroup::View,
            Command::new("view.visible-rows", "Build Only Visible Rows")
                .icon(Icon::List)
                .help("Build only the visible rows of the lists on the Lists page")
                .checked_with(move || gallery.visible_rows.get())
                .on_invoke(move || {
                    gallery.visible_rows.update(|on| *on = !*on);
                    gallery.show_tables.set(false);
                    gallery.selection.set(Some(Destination::Lists));
                }),
        )
        .command(
            CommandGroup::View,
            Command::new("view.tables", "Show Tables")
                .icon(Icon::Grid)
                .help("Show the tables on the Lists page")
                .checked_with(move || gallery.show_tables.get())
                .on_invoke(move || {
                    gallery.show_tables.update(|on| *on = !*on);
                    if gallery.show_tables.get() {
                        gallery.selection.set(Some(Destination::Lists));
                    }
                }),
        )
        .command(
            CommandGroup::View,
            Command::new("view.terminal", "Show Terminal")
                .icon(Icon::Terminal)
                .help("Show a terminal replaying a recorded session on the Text page")
                .checked_with(move || gallery.show_terminal.get())
                .on_invoke(move || {
                    gallery.show_terminal.update(|on| *on = !*on);
                    if gallery.show_terminal.get() {
                        gallery.selection.set(Some(Destination::Text));
                    }
                }),
        )
        .group(
            CommandGroup::Custom("Item".to_string()),
            [
                sample("item.duplicate", "Duplicate", "Duplicated Report.pdf").icon(Icon::Copy),
                sample("item.rename", "Rename…", "Renamed Report.pdf").icon(Icon::Edit),
                sample("item.info", "Get Info", "Showed the info of Report.pdf")
                    .icon(Icon::Info)
                    .shortcut(Shortcut::primary('i')),
                sample("item.favorite", "Favorite", "Report.pdf is a favorite").checked(true),
                sample(
                    "item.restore",
                    "Restore Earlier Version",
                    "Restored Report.pdf",
                )
                .icon(Icon::Clock)
                .enabled(false),
                sample("item.mail", "Mail", "Mailed Report.pdf").icon(Icon::Mail),
                sample("item.link", "Copy Link", "Copied a link to Report.pdf").icon(Icon::Link),
                sample(
                    "item.trash",
                    "Move to Trash",
                    "Moved Report.pdf to the Trash",
                )
                .icon(Icon::Delete)
                .role(aluminium::components::shell::CommandRole::Destructive),
            ],
        )
}

/// The window's toolbar: the appearance commands and the sidebar search.
/// Where they go (the unified toolbar, the command bar's overflow, the
/// header bar and its primary menu) is the platform's choice.
pub fn toolbar(gallery: Gallery) -> ShellToolbar {
    let mut toolbar = ShellToolbar::new().item(ShellToolbarItem::flexible_space());
    for mode in Mode::ALL {
        toolbar = toolbar.item(
            ShellToolbarItem::command(mode.command_id()).placement(ToolbarPlacement::Secondary),
        );
    }
    // TODO(WS-10B2): a segmented toolbar item over the three appearance
    // commands (WAVE4B §3.2's "( Auto │ Light │ Dark )").
    toolbar.item(ShellToolbarItem::search("Search").bind(gallery.filter))
}

/// The window: the sidebar split, the window title following the page,
/// and the forced appearance.
pub fn window(gallery: Gallery) -> View {
    // The window title names the page (in the toolbar on macOS, the title
    // bar on Windows, the header bar on GNOME).
    if let Some(handle) = WindowHandle::current() {
        effect(move || {
            let title = gallery
                .selection
                .get()
                .unwrap_or(Destination::Controls)
                .title();
            handle.set_title(title);
        });
    }
    // The appearance commands force the window's appearance; the first run
    // leaves it to the system.
    let set_appearance = use_appearance_setter();
    let first = std::cell::Cell::new(true);
    effect(move || {
        let mode = gallery.mode.get();
        if !first.replace(false) {
            set_appearance(mode.window_appearance());
        }
    });
    NavigationSplit::new(move || sidebar(gallery), move || content(gallery))
        .autosave("gallery.sidebar")
        .into()
}

/// The sidebar: Components and System, filtered by the toolbar search
/// (case-insensitive). A filtered-out destination stays selected.
pub fn sidebar(gallery: Gallery) -> View {
    let rebuilt = Dyn::new(move || {
        let query = gallery.filter.with(|f| f.trim().to_lowercase());
        let shown = |d: &Destination| query.is_empty() || d.title().to_lowercase().contains(&query);
        let section = |title: &str, system: bool| {
            Destination::ALL
                .iter()
                .filter(|d| d.is_system() == system && shown(d))
                .fold(SidebarSection::new(title), |section, d| {
                    section.item(SidebarItem::new(*d, d.title()).icon(d.icon()))
                })
        };
        let (components, system) = (section("Components", false), section("System", true));
        if components.items.is_empty() && system.items.is_empty() {
            return Column::new()
                .padding(Space::Md)
                .child(
                    Text::new("No Results")
                        .text_style(TextRole::Headline)
                        .color(ColorToken::SecondaryLabel),
                )
                .into();
        }
        let mut sidebar = Sidebar::new(gallery.selection).label("Gallery");
        for section in [components, system] {
            if !section.items.is_empty() {
                sidebar = sidebar.section(section);
            }
        }
        sidebar.into()
    })
    .container_style(fill());
    rebuilt.into()
}

/// The detail pane: the selected destination's page.
pub fn content(gallery: Gallery) -> View {
    Dyn::new(move || {
        let destination = gallery.selection.get().unwrap_or(Destination::Controls);
        page(gallery, destination)
    })
    .container_style(fill())
    .into()
}

/// The style of a `Dyn` that fills its pane: it grows, and it may shrink
/// below its content, so a page's scroll view, not the window, takes the
/// overflow.
fn fill() -> Style {
    let mut style = Style::default();
    style.flex_grow = 1.0;
    style.flex_shrink = 1.0;
    style.min_width = Dim::Px(0.0);
    style.min_height = Dim::Px(0.0);
    style.align_self = Some(Align::Stretch);
    style
}

/// The page for `destination`, with its heading and `nav.<id>` test id.
pub fn page(gallery: Gallery, destination: Destination) -> View {
    let pickers = destination == Destination::Controls && gallery.show_pickers.get();
    let colors = destination == Destination::Controls && gallery.show_colors.get();
    let terminal = destination == Destination::Text && gallery.show_terminal.get();
    let tables = destination == Destination::Lists && gallery.show_tables.get();
    let body: Vec<View> = match destination {
        Destination::Controls if pickers => pickers_page(gallery.pickers, picker_samples),
        Destination::Controls if colors => pickers_page(gallery.pickers, color_samples),
        Destination::Controls => controls_page(gallery.controls, Destination::Controls.id()),
        Destination::Text if terminal => terminal_page(gallery.terminal),
        Destination::Text => text_page(),
        Destination::Forms if gallery.form_rows.get() => form_rows_page(gallery.forms),
        Destination::Forms => forms_page(gallery.forms),
        Destination::Lists if tables => tables_page(gallery.tables),
        Destination::Lists => lists_page(gallery.lists, gallery.visible_rows.get()),
        Destination::Dialogs => dialogs_page(gallery.dialogs),
        Destination::Navigation => navigation_page(gallery),
        Destination::Feedback => feedback_page(gallery.feedback),
        Destination::Layout => layout_page(gallery.overlay),
        Destination::Kit => kit_page(gallery.kit),
    };
    // The state matrices use the page's whole width; the rest keep a
    // readable column.
    let width = match destination {
        Destination::Controls | Destination::Kit | Destination::Navigation => PageWidth::Full,
        _ => PageWidth::Readable,
    };
    // The heading is what `Page::title` builds (a `Title1` text first in the
    // column), written out so it can carry the destination's test id.
    // TODO(WS-10): `Page::title` and `Page::test_id` exist now, but the
    // title's heading carries a polish tag, and its label's 2pt alignment
    // inset then reads as an off-scale inset (core layout, alignment
    // rects): switch once that is fixed.
    // Sections a group gap apart, as a settings page's (R5-W16).
    let (title, id) = match (pickers, terminal, tables) {
        (true, _, _) => ("Pickers", "pickers"),
        _ if colors => ("Color pickers", "colors"),
        (_, true, _) => ("Terminal", "terminal"),
        (_, _, true) => ("Tables", "tables"),
        _ => (destination.title(), destination.id()),
    };
    let mut page = Page::new().width(width).gap(Space::Group).child(
        Text::new(title)
            .text_style(TextRole::Title1)
            .test_id(format!("nav.{id}")),
    );
    for view in body {
        page = page.child(view);
    }
    // Another page is another view, however alike their controls are.
    View::from(page).key(id)
}

// ---------------------------------------------------------------------------
// Shared pieces

/// A titled specimen whose content brings its own surface (a form, a list,
/// a banner): a headline above it, `Space::SectionHeader` apart.
fn specimen(title: &str, content: impl Into<View>) -> VStack {
    VStack::new()
        .spacing(Space::SectionHeader)
        .child(Text::new(title).wrap().text_style(TextRole::Headline))
        .child(content)
}

/// Secondary text: a caption under a specimen, or a result beside a
/// button.
fn note(text: impl Into<String>) -> Text {
    Text::new(text)
        .wrap()
        .text_style(TextRole::Footnote)
        .color(ColorToken::SecondaryLabel)
}

/// A live result beside a button.
fn result(text: Signal<String>, id: &str) -> Text {
    Text::dynamic(move || text.get())
        .color(ColorToken::SecondaryLabel)
        .test_id(id.to_string())
}

/// Two specimens side by side when the window has room, stacked at compact
/// width. The views are built again when the breakpoint changes; their
/// state lives in signals created outside.
fn pair(left: impl Fn() -> View + 'static, right: impl Fn() -> View + 'static) -> View {
    let breakpoint = use_breakpoint();
    Dyn::new(move || {
        if breakpoint.get() == Breakpoint::Compact {
            VStack::new()
                .spacing(Space::Group)
                .child(left())
                .child(right())
                .into()
        } else {
            HStack::new()
                .spacing(Space::Group)
                .align(Align::Start)
                .child(Column::new().grow().child(left()))
                .child(Column::new().grow().child(right()))
                .into()
        }
    })
    .into()
}

/// [`pair`] in equal halves, whatever the length of the text in each: a
/// column that grows from its content's width gives a long line the room
/// of the other.
fn halves(left: impl Fn() -> View + 'static, right: impl Fn() -> View + 'static) -> View {
    let breakpoint = use_breakpoint();
    Dyn::new(move || {
        let grid = Grid::new().spacing(Space::Group);
        if breakpoint.get() == Breakpoint::Compact {
            grid.columns([GridColumn::fill()])
                .row([left()])
                .row([right()])
                .into()
        } else {
            grid.columns([GridColumn::fill(), GridColumn::fill()])
                .row([left(), right()])
                .into()
        }
    })
    .into()
}

/// A state matrix: a header row naming the states, then one row per
/// variant, its name in a leading column. Every cell's view is built by
/// `cell(variant, state)`; `None` leaves the cell empty. The cells of a
/// variant for which `stretch(variant)` holds fill their column (the
/// control needs a zero minimum width and a 100% width); the others keep
/// their natural width at the column's leading edge.
///
/// The states are shown as many at a time as the detail pane has room
/// for ([`states_per_row`]): all of them, or two (a header row and the
/// variants for the first two states, then for the next two), or one, so
/// no column is narrower than its controls. The cells are built again
/// when that count changes; their values live in signals created outside.
fn matrix(
    states: &'static [&'static str],
    variants: &'static [&'static str],
    stretch: impl Fn(usize) -> bool + 'static,
    cell: impl Fn(usize, usize) -> Option<View> + 'static,
) -> View {
    let per_row = states_per_row(states.len());
    let theme = use_theme();
    let names_width = memo(move || theme.type_style(TextRole::Body).size * VARIANT_NAME);
    Dyn::new(move || {
        let per_row = per_row.get();
        let columns = std::iter::once(GridColumn::fit())
            .chain((0..per_row).map(|_| GridColumn::fill()))
            .collect::<Vec<_>>();
        let mut grid = Grid::new()
            .columns(columns)
            .row_spacing(Space::Control)
            .column_spacing(Space::Control)
            .align(Align::Center);
        for (chunk, names) in states.chunks(per_row).enumerate() {
            let first = chunk * per_row;
            // Every matrix of a page has the same column of names, so their
            // states line up from group to group (POL-W15). A cell of its
            // own follows the text size: the controls stay as they are.
            let mut header = vec![GridItem::new(Dyn::new(move || {
                Text::new("").min_width(names_width.get()).into()
            }))];
            for name in names {
                // A state's name is one word: in a column too narrow for
                // it (large text at the minimum width) it truncates.
                // The Focused column is focused only in its own scenes
                // (one control holds focus at a time): its heading is
                // marked, and the page's footnote says so.
                let shown = if *name == "Focused" { "Focused*" } else { name };
                header.push(GridItem::new(
                    Text::new(shown)
                        .truncation(Truncation::End)
                        .text_style(TextRole::Caption)
                        .color(ColorToken::SecondaryLabel),
                ));
            }
            grid = grid.row(header);
            for (v, variant) in variants.iter().enumerate() {
                let mut row = vec![GridItem::new(
                    Text::new(*variant).wrap().color(ColorToken::SecondaryLabel),
                )];
                for s in first..first + per_row {
                    let view = (s < states.len())
                        .then(|| cell(v, s))
                        .flatten()
                        .unwrap_or_else(|| Text::new("").into());
                    let justify = if stretch(v) {
                        Align::Stretch
                    } else {
                        Align::Start
                    };
                    row.push(GridItem::new(view).justify(justify));
                }
                grid = grid.row(row);
            }
        }
        grid.into()
    })
    .into()
}

/// The width, in percent, of a matrix cell's control that fills its
/// column (text entries, sliders, number fields, progress bars).
const WHOLE_COLUMN: f32 = 100.0;

/// The width of a matrix's column of names, in ems of the body text: room
/// for the longest name of the page's matrices ("Checkbox off", "Search
/// field"). Each matrix is a grid of its own in its own group, so their
/// columns are not fitted together; a name that is wider still gets its
/// room. No token measures a column of labels.
const VARIANT_NAME: f32 = 7.5;

/// The width of the metrics form's column of labels, in ems of the body
/// text, as [`VARIANT_NAME`]: room for "Email". Its bands lie between its
/// rows, so the rows are no grid.
const FIELD_NAME: f32 = 3.5;

/// The width, in points, a state matrix takes beside its state columns:
/// the column of variant names (up to "Checkbox off") and its group
/// card's insets. No token measures a column of labels; the shell test
/// `the_state_matrices_keep_their_cells_apart_across_the_breakpoint`
/// holds it on every platform.
const MATRIX_LEADING: f32 = 110.0;

/// The narrowest a matrix's state column may be, in points: the widest
/// control of fixed width in a cell (the three-segment control, 112pt)
/// and the gap to the next column. No token measures a control; the same
/// shell test holds it.
const STATE_COLUMN: f32 = 118.0;

/// How many of a matrix's `states` fit side by side in the detail pane:
/// all, else [`COMPACT_STATES`], else one. The room is the pane's width
/// ([`use_pane_width`]), which follows the sidebar's divider, less the
/// page's margins. A memo: the matrix rebuilds only when the count changes.
fn states_per_row(states: usize) -> Memo<usize> {
    let pane = use_pane_width();
    let theme = use_theme();
    memo(move || {
        let margin = theme.with(|t| t.space(Space::WindowMargin));
        let room = pane.get() - 2.0 * margin - MATRIX_LEADING;
        let fit = (room / STATE_COLUMN).floor().max(1.0) as usize;
        [states, COMPACT_STATES, 1]
            .into_iter()
            .find(|n| *n <= fit)
            .unwrap_or(1)
    })
}

/// How many states a matrix shows side by side at compact width.
const COMPACT_STATES: usize = 2;

/// The `test_id` of a state-matrix cell: `<page>.<control>.<state>`, the
/// names lower-cased with spaces as hyphens.
fn cell_id(page: &str, control: &str, state: &str) -> String {
    let slug = |s: &str| s.to_lowercase().replace(' ', "-");
    format!("{page}.{}.{}", slug(control), slug(state))
}

// ---------------------------------------------------------------------------
// Controls

/// The Controls page's states, as columns.
const CONTROL_STATES: [&str; 4] = ["Rest", "Focused", "Disabled", "Small"];

/// Options for the selection specimens.
const FRUITS: [&str; 3] = ["Apple", "Banana", "Cherry"];
const SEGMENTS: [&str; 3] = ["A", "B", "C"];
const RADIO: [&str; 3] = ["One", "Two", "Three"];

/// One signal per matrix cell that holds a value, so every cell is live
/// but independent.
#[derive(Clone, Copy)]
struct ControlsState {
    toggles: [Signal<bool>; 16],
    choices: [Signal<usize>; 12],
    values: [Signal<f64>; 8],
    texts: [Signal<String>; 17],
}

impl ControlsState {
    fn new() -> Self {
        Self {
            toggles: std::array::from_fn(|i| signal(i % 8 >= 4)),
            choices: std::array::from_fn(|_| signal(0)),
            values: std::array::from_fn(|i| signal(if i < 4 { 0.4 } else { 1.0 })),
            texts: std::array::from_fn(|i| {
                signal(match i / 4 {
                    // The text field and the search field start empty, so
                    // their placeholders show; the secure field holds a
                    // password, the text area a sentence.
                    1 => "hunter2".to_string(),
                    3 => "A few lines of notes.".to_string(),
                    _ => String::new(),
                })
            }),
        }
    }
}

/// Applies a matrix state to a control: disabled, small, or as it is.
fn state_props(state: usize) -> (bool, ControlSize) {
    match CONTROL_STATES.get(state) {
        Some(&"Disabled") => (false, ControlSize::Regular),
        Some(&"Small") => (true, ControlSize::Small),
        _ => (true, ControlSize::Regular),
    }
}

/// The Controls page's groups. `page` prefixes the cells' test ids: the
/// Controls page's id, or the Design kit page's and the kit's name, so ids
/// stay unique where the kit page repeats the groups.
fn controls_page(state: ControlsState, page: &str) -> Vec<View> {
    const BUTTONS: [&str; 4] = ["Bordered", "Prominent", "Plain", "Destructive"];
    let buttons = BUTTONS;
    let id_page = page.to_string();
    let button_group = Group::new("Buttons").child(matrix(
        &CONTROL_STATES,
        &BUTTONS,
        |_| false,
        move |v, s| {
            let page = id_page.as_str();
            let (enabled, size) = state_props(s);
            let (title, style, role) = match v {
                0 => ("Button", ButtonStyle::Bordered, ButtonRole::Normal),
                1 => ("Button", ButtonStyle::Prominent, ButtonRole::Normal),
                2 => ("Button", ButtonStyle::Plain, ButtonRole::Normal),
                _ => ("Delete", ButtonStyle::Bordered, ButtonRole::Destructive),
            };
            Some(
                Button::new(title)
                    .button_style(style)
                    .role(role)
                    .enabled(enabled)
                    .control_size(size)
                    .a11y_label(format!("{} button, {}", buttons[v], CONTROL_STATES[s]))
                    .test_id(cell_id(
                        page,
                        &format!("button {}", buttons[v]),
                        CONTROL_STATES[s],
                    ))
                    .into(),
            )
        },
    ));

    const TOGGLES: [&str; 5] = [
        "Checkbox off",
        "Checkbox on",
        "Switch off",
        "Switch on",
        "Radio",
    ];
    let toggles = TOGGLES;
    let id_page = page.to_string();
    let toggle_group = Group::new("Toggles").child(matrix(
        &CONTROL_STATES,
        &TOGGLES,
        |_| false,
        move |v, s| {
            let page = id_page.as_str();
            let (enabled, size) = state_props(s);
            let id = cell_id(page, toggles[v], CONTROL_STATES[s]);
            let label = format!("{}, {}", toggles[v], CONTROL_STATES[s]);
            let view: View = match v {
                0 | 1 => {
                    let on = state.toggles[v * 4 + s];
                    ControlSizeScope::new(
                        size,
                        Checkbox::new(if v == 0 { "Off" } else { "On" })
                            .bind(on)
                            .enabled(enabled)
                            .a11y_label(label)
                            .test_id(id),
                    )
                    .into()
                }
                2 | 3 => {
                    let on = state.toggles[v * 4 + s];
                    ControlSizeScope::new(
                        size,
                        Switch::new()
                            .bind(on)
                            .enabled(enabled)
                            .a11y_label(label)
                            .test_id(id),
                    )
                    .into()
                }
                _ => ControlSizeScope::new(
                    size,
                    RadioGroup::new(RADIO)
                        .bind(state.choices[s])
                        .enabled(enabled)
                        .a11y_label(label)
                        .test_id(id),
                )
                .into(),
            };
            Some(view)
        },
    ));

    const SELECTION: [&str; 5] = ["Select", "Segmented", "Slider", "Number", "Progress"];
    let selection = SELECTION;
    let id_page = page.to_string();
    let selection_group = Group::new("Selection and range").child(matrix(
        &CONTROL_STATES,
        &SELECTION,
        // Sliders, number fields and progress bars fill their column
        // (their natural width overflows a narrow content pane).
        |v| v >= 2,
        move |v, s| {
            let page = id_page.as_str();
            let (enabled, size) = state_props(s);
            let id = cell_id(page, selection[v], CONTROL_STATES[s]);
            let label = format!("{}, {}", selection[v], CONTROL_STATES[s]);
            let view: View = match v {
                0 => ControlSizeScope::new(
                    size,
                    Select::new(FRUITS)
                        .bind(state.choices[4 + s])
                        .enabled(enabled)
                        .a11y_label(label)
                        .test_id(id),
                )
                .into(),
                1 => Segmented::new(SEGMENTS)
                    .bind(state.choices[8 + s])
                    .enabled(enabled)
                    .control_size(size)
                    .a11y_label(label)
                    .test_id(id)
                    .into(),
                2 => ControlSizeScope::new(
                    size,
                    Slider::new(0.0, 1.0)
                        .bind(state.values[s])
                        .enabled(enabled)
                        .a11y_label(label)
                        .test_id(id)
                        .width_percent(WHOLE_COLUMN)
                        .min_width(0.0),
                )
                .into(),
                3 => ControlSizeScope::new(
                    size,
                    NumberInput::new(0.0, 10.0)
                        .bind(state.values[4 + s])
                        .enabled(enabled)
                        .a11y_label(label)
                        .test_id(id)
                        .width_percent(WHOLE_COLUMN)
                        .min_width(0.0),
                )
                .into(),
                // A progress bar has no focused or disabled state: the
                // first column is determinate, the small column
                // indeterminate.
                _ => match s {
                    0 => ProgressBar::new()
                        .value(|| 0.6)
                        .a11y_label(label)
                        .test_id(id)
                        .width_percent(WHOLE_COLUMN)
                        .min_width(0.0)
                        .into(),
                    3 => ControlSizeScope::new(
                        size,
                        ProgressBar::new()
                            .indeterminate(|| true)
                            .a11y_label(label)
                            .test_id(id)
                            .width_percent(WHOLE_COLUMN)
                            .min_width(0.0),
                    )
                    .into(),
                    _ => return None,
                },
            };
            Some(view)
        },
    ));

    const ENTRIES: [&str; 4] = ["Text field", "Secure field", "Search field", "Text area"];
    let entries = ENTRIES;
    let id_page = page.to_string();
    // Text entries fill their column: at their natural width (180pt) four
    // of them overflow the content pane and overlap.
    let entry_matrix = matrix(
        &CONTROL_STATES,
        &ENTRIES,
        |_| true,
        move |v, s| {
            let page = id_page.as_str();
            let (enabled, size) = state_props(s);
            let text = state.texts[v * 4 + s];
            let id = cell_id(page, entries[v], CONTROL_STATES[s]);
            let label = format!("{}, {}", entries[v], CONTROL_STATES[s]);
            // An entry focused below the fold (the `controls-focus-text`
            // capture, or Tab) scrolls into view, so its focus shows.
            let handle = FocusHandle::new();
            let reveal = {
                let handle = handle.clone();
                move |focused: bool| {
                    if focused {
                        handle.scroll_to_visible();
                    }
                }
            };
            let control: View = match v {
                0 => TextInput::new()
                    .placeholder("Name")
                    .bind(text)
                    .enabled(enabled)
                    .a11y_label(label)
                    .test_id(id)
                    .focus_handle(&handle)
                    .on_focus(reveal)
                    .width_percent(WHOLE_COLUMN)
                    .min_width(0.0)
                    .into(),
                1 => SecureInput::new()
                    .placeholder("Password")
                    .bind(text)
                    .enabled(enabled)
                    .a11y_label(label)
                    .test_id(id)
                    .focus_handle(&handle)
                    .on_focus(reveal)
                    .width_percent(WHOLE_COLUMN)
                    .min_width(0.0)
                    .into(),
                // A search field composes a field and its clear button and
                // has no width builders: a full-width row that may shrink
                // lets it grow to the column.
                2 => Row::new()
                    .width_percent(WHOLE_COLUMN)
                    .min_width(0.0)
                    .child(
                        SearchField::new()
                            .placeholder("Find")
                            .bind(text)
                            .enabled(enabled)
                            .a11y_label(label)
                            .test_id(id)
                            .grow(),
                    )
                    .into(),
                _ => TextArea::new()
                    .bind(text)
                    .enabled(enabled)
                    .a11y_label(label)
                    .test_id(id)
                    .focus_handle(&handle)
                    .on_focus(reveal)
                    .width_percent(WHOLE_COLUMN)
                    .min_width(0.0)
                    .into(),
            };
            Some(ControlSizeScope::new(size, control).into())
        },
    );
    // The error state: a field with its error under it, as the idiom
    // presents a form's errors (the Forms page has more).
    let error_text = state.texts[16];
    let error_id = cell_id(page, "text field", "error");
    let entry_group = Group::new("Text entry").child(entry_matrix).child(
        Form::new().style(FormStyle::Columns).field(
            Field::new("Error", move || {
                TextInput::new()
                    .placeholder("Name")
                    .bind(error_text)
                    .test_id(error_id.clone())
            })
            .required(true)
            .error("Enter a name."),
        ),
    );

    vec![
        button_group.into(),
        toggle_group.into(),
        selection_group.into(),
        entry_group.into(),
        note(
            "* Only one control can have keyboard focus at a time, so the \
             Focused column looks like Rest here; each family is captured \
             focused in a scene of its own (controls-focus-buttons, \
             controls-focus-text).",
        )
        .into(),
    ]
}

// ---------------------------------------------------------------------------
// Text

/// A paragraph long enough to wrap at any width.
const PARAGRAPH: &str = "Text wraps to the width its container gives it. This \
paragraph re-flows when the window is resized, and keeps the line height its \
text role sets.";

fn text_page() -> Vec<View> {
    let roles = [
        (TextRole::LargeTitle, "Large Title"),
        (TextRole::Title1, "Title 1"),
        (TextRole::Title2, "Title 2"),
        (TextRole::Title3, "Title 3"),
        (TextRole::Headline, "Headline"),
        (TextRole::Body, "Body"),
        (TextRole::Callout, "Callout"),
        (TextRole::Footnote, "Footnote"),
        (TextRole::Caption, "Caption"),
    ];
    let ramp = roles
        .iter()
        .fold(Group::new("Type ramp"), |group, (role, name)| {
            group.child(Text::new(*name).wrap().text_style(*role))
        });
    let colours = [
        (ColorToken::Label, "Label"),
        (ColorToken::SecondaryLabel, "Secondary label"),
        (ColorToken::TertiaryLabel, "Tertiary label"),
        (ColorToken::AccentText, "Accent text"),
        (ColorToken::Link, "Link"),
        (ColorToken::Info, "Information"),
        (ColorToken::Success, "Success"),
        (ColorToken::Warning, "Warning"),
        (ColorToken::Danger, "Danger"),
    ];
    let colour_group = colours
        .iter()
        .fold(Group::new("Colour roles"), |group, (token, name)| {
            group.child(Text::new(*name).wrap().color(*token))
        });
    let wrapping = Group::new("Wrapping and truncation")
        .child(Text::new(PARAGRAPH).wrap())
        .child(
            Text::new(
                "A single line that truncates at its end when the window is too \
                 narrow to show all of it, rather than wrapping.",
            )
            .truncation(Truncation::End),
        );
    let selectable = Group::new("Selectable text").child(
        Text::new("This text can be selected and copied: ID 7F3A-21C9.")
            .wrap()
            .selectable(true),
    );
    vec![
        ramp.into(),
        colour_group.into(),
        wrapping.into(),
        selectable.into(),
    ]
}

// ---------------------------------------------------------------------------
// Forms

const TEXT_SIZES: [&str; 3] = ["Small", "Medium", "Large"];

#[derive(Clone, Copy)]
struct FormsState {
    name: Signal<String>,
    size: Signal<usize>,
    login: Signal<bool>,
    mobile: Signal<bool>,
    column_name: Signal<String>,
    column_email: Signal<String>,
    column_website: Signal<String>,
    news: Signal<bool>,
    stacked_name: Signal<String>,
    stacked_email: Signal<String>,
    email: Signal<String>,
    alerts: Signal<bool>,
    opened: Signal<String>,
}

impl FormsState {
    fn new() -> Self {
        Self {
            name: signal("Ada Lovelace".to_string()),
            size: signal(1),
            login: signal(true),
            mobile: signal(false),
            column_name: signal("Ada".to_string()),
            column_email: signal("ada@example.com".to_string()),
            column_website: signal("https://example.com".to_string()),
            news: signal(false),
            stacked_name: signal("Ada".to_string()),
            stacked_email: signal("ada@example.com".to_string()),
            email: signal(String::new()),
            alerts: signal(false),
            opened: signal("Not opened yet".to_string()),
        }
    }
}

/// The validation message for `email`: none while it is empty or has an
/// `@` with something either side.
fn email_error(email: &str) -> Option<String> {
    let valid = email
        .split_once('@')
        .is_some_and(|(user, host)| !user.is_empty() && !host.is_empty());
    (!email.is_empty() && !valid).then(|| "Enter a valid email address.".to_string())
}

fn forms_page(state: FormsState) -> Vec<View> {
    // The section's title names the style, as the Columns and Stacked
    // specimens' titles do (a specimen title above it read as a second
    // heading).
    let grouped = Form::new().style(FormStyle::Grouped).section(
        Section::new("Grouped")
            .field(Field::new("Name", move || {
                TextInput::new().bind(state.name).test_id("forms.name.rest")
            }))
            .field(Field::new("Text size", move || {
                Select::new(TEXT_SIZES).bind(state.size)
            }))
            .field(
                Field::toggle("Open at login", state.login)
                    .help("Start in the background when you sign in."),
            )
            .field(
                Field::new("Sync over mobile data", move || {
                    Switch::new()
                        .bind(state.mobile)
                        .enabled(false)
                        .test_id("forms.mobile.disabled")
                })
                .help("Needs a signed-in account."),
            ),
    );
    let columns = move || -> View {
        Form::new()
            .style(FormStyle::Columns)
            .section(
                Section::untitled()
                    .field(Field::new("Name", move || {
                        TextInput::new().bind(state.column_name)
                    }))
                    .field(Field::new("Email", move || {
                        TextInput::new().bind(state.column_email)
                    }))
                    .field(Field::new("Website", move || {
                        TextInput::new().bind(state.column_website)
                    }))
                    .field(Field::new("Newsletter", move || {
                        Checkbox::new("Send me news").bind(state.news)
                    })),
            )
            .into()
    };
    let stacked = move || -> View {
        Form::new()
            .style(FormStyle::Stacked)
            .section(
                Section::untitled()
                    .field(Field::new("Name", move || {
                        TextInput::new().bind(state.stacked_name)
                    }))
                    .field(Field::new("Email", move || {
                        TextInput::new().bind(state.stacked_email)
                    })),
            )
            .into()
    };
    let validation = Form::new().style(FormStyle::Grouped).section(
        Section::new("Validation")
            .footer("The address is checked as you type.")
            .field(
                Field::new("Email", move || {
                    TextInput::new()
                        .placeholder("name@example.com")
                        .bind(state.email)
                        .test_id("forms.email.error")
                })
                .required(true)
                .error_with(move || state.email.with(|e| email_error(e))),
            ),
    );
    // Validation comes second, so its error shows in the window as it
    // opens (the `forms-error` capture).
    vec![
        grouped.into(),
        validation.into(),
        pair(
            move || specimen("Columns", columns()).into(),
            move || specimen("Stacked", stacked()).into(),
        ),
    ]
}

/// Rows with icons and subtitles, in each form style: mixed in the grouped
/// section, whose labels keep one column; on the row of the other two; and
/// in a disabled section. Short enough to show whole at the default size on
/// every platform. Choosing Show Form Rows from the View menu swaps the
/// Forms page to it.
fn form_rows_page(state: FormsState) -> Vec<View> {
    let grouped = Form::new().style(FormStyle::Grouped).section(
        Section::new("Icons and subtitles")
            .row(
                NavigableRow::new("Password", move || {
                    state.opened.set("Opened just now".to_string());
                })
                .icon(Icon::Lock)
                .icon_color(ColorToken::Accent)
                .subtitle(state.opened)
                .value("Strong"),
            )
            .field(
                Field::new("Name", move || TextInput::new().bind(state.name))
                    .subtitle("Shown to people you share with"),
            ),
    );
    let details = move |style: FormStyle| -> View {
        Form::new()
            .style(style)
            .section(
                Section::untitled().field(
                    Field::new("Email", move || TextInput::new().bind(state.column_email))
                        .icon(Icon::Mail)
                        .subtitle("Not verified")
                        .help("We never share it."),
                ),
            )
            .into()
    };
    let disabled = Form::new().style(FormStyle::Grouped).section(
        Section::new("Disabled")
            .enabled(false)
            .field(
                Field::new("Alerts", move || Switch::new().bind(state.alerts))
                    .icon(Icon::Bell)
                    .subtitle("Turned off by your organisation"),
            )
            .row(
                LabeledContent::new("Storage", || {
                    Text::new("12 GB").color(ColorToken::SecondaryLabel)
                })
                .icon(Icon::Cloud)
                .subtitle("Renews in June"),
            ),
    );
    vec![
        grouped.into(),
        pair(
            move || specimen("Columns", details(FormStyle::Columns)).into(),
            move || specimen("Stacked", details(FormStyle::Stacked)).into(),
        ),
        disabled.into(),
    ]
}

// ---------------------------------------------------------------------------
// Pickers

/// What the Pickers page's samples show, in an autumn that is over, so no
/// capture has today in it.
#[derive(Clone, Copy)]
struct PickersState {
    /// Which design draws them: the platform's, then each of [`kits`].
    design: Signal<usize>,
    enabled: Signal<bool>,
    date: Signal<Date>,
    time: Signal<Time>,
    starts: Signal<DateTime>,
    reminder: Signal<Option<Date>>,
    delivery: Signal<Date>,
    month: Signal<Date>,
    accent: Signal<Rgba>,
    highlight: Signal<Rgba>,
    tag: Signal<Rgba>,
    canvas: Signal<Rgba>,
}

/// A date of the samples' own month.
fn october(day: u8) -> Date {
    Date::new(2024, 10, day).expect("a day of October")
}

impl PickersState {
    fn new() -> Self {
        let half_past_nine = Time::new(9, 30, 0).expect("a time");
        Self {
            design: signal(0),
            enabled: signal(true),
            date: signal(october(16)),
            time: signal(half_past_nine),
            starts: signal(DateTime::new(october(17), half_past_nine)),
            reminder: signal(None),
            delivery: signal(october(18)),
            month: signal(october(23)),
            accent: signal(Rgba::rgb(0x33, 0x66, 0x99)), // the value picked, not a style
            highlight: signal(Rgba::new(0xFF, 0xCC, 0x00, 0x80)), // the value picked, not a style
            tag: signal(TAGS[2].0),
            canvas: signal(Rgba::rgb(0xCC, 0x5C, 0x33)), // the value picked, not a style
        }
    }
}

/// Saturdays and Sundays.
fn weekends() -> DisabledDays {
    DisabledDays::Weekdays(vec![Weekday::Saturday, Weekday::Sunday])
}

/// The validation message for a delivery on `date`.
fn delivery_error(date: Date) -> Option<String> {
    weekends()
        .contains(date)
        .then(|| "We deliver from Monday to Friday.".to_string())
}

/// The date and time pickers, or the colour pickers (`samples`), in the
/// design chosen at the top: the platform's, or one of the kits'. Choosing
/// Show Pickers or Show Color Pickers from the View menu shows it in place
/// of the Controls page.
fn pickers_page(state: PickersState, samples: fn(PickersState) -> View) -> Vec<View> {
    let designs: Vec<String> = std::iter::once("Platform")
        .chain(kits().into_iter().map(|(name, _)| name))
        .map(str::to_string)
        .collect();
    let choices = Form::new().style(FormStyle::Grouped).section(
        Section::untitled()
            .field(Field::new("Design", move || {
                Select::new(designs.clone())
                    .bind(state.design)
                    .test_id("pickers.design")
            }))
            .field(Field::new("Enabled", move || {
                Switch::new().bind(state.enabled).test_id("pickers.enabled")
            })),
    );
    let samples = Dyn::new(move || {
        let kit = state.design.get().checked_sub(1);
        let theme = kit.and_then(|i| kits().into_iter().nth(i));
        match theme {
            Some((_, theme)) => ThemeScope::new_with(theme, move || samples(state)).into(),
            None => samples(state),
        }
    });
    vec![choices.into(), samples.into()]
}

fn picker_samples(state: PickersState) -> View {
    let enabled = move || state.enabled.get();
    let fields = move || -> View {
        Form::new()
            .style(FormStyle::Columns)
            .section(
                Section::untitled()
                    .field(Field::new("Date", move || {
                        DatePicker::new(state.date)
                            .enabled(enabled)
                            .test_id("pickers.date")
                    }))
                    .field(
                        Field::new("Delivery", move || {
                            // Drawn everywhere: a native field cannot show
                            // the error on itself.
                            DatePicker::new(state.delivery)
                                .control_style(ControlStyle::Themed)
                                .enabled(enabled)
                                .test_id("pickers.delivery")
                        })
                        .error_with(move || delivery_error(state.delivery.get())),
                    )
                    .field(Field::new("Time", move || {
                        TimePicker::new(state.time)
                            .enabled(enabled)
                            .test_id("pickers.time")
                    }))
                    .field(Field::new("Starts", move || {
                        DateTimePicker::new(state.starts)
                            .enabled(enabled)
                            .test_id("pickers.starts")
                    }))
                    .field(Field::new("Reminder", move || {
                        DatePicker::optional(state.reminder)
                            .enabled(enabled)
                            .test_id("pickers.reminder")
                    })),
            )
            .into()
    };
    let month = move || -> View {
        VStack::new()
            .align(Align::Start)
            .child(
                DatePicker::new(state.month)
                    .style(DatePickerStyle::Calendar)
                    .disabled_days(weekends())
                    .week_numbers(true)
                    .enabled(enabled)
                    .a11y_label("Month")
                    .test_id("pickers.month"),
            )
            .into()
    };
    halves(
        move || Group::new("Fields").child(fields()).into(),
        move || Group::new("Calendar").child(month()).into(),
    )
}

/// The colours a tag may have, by name: data, so no token says them.
const TAGS: [(Rgba, &str); 6] = [
    (Rgba::rgb(0xD9, 0x3A, 0x3A), "Urgent"),   // the user's data
    (Rgba::rgb(0xE0, 0x8A, 0x1E), "Waiting"),  // the user's data
    (Rgba::rgb(0x2E, 0x9E, 0x5B), "Done"),     // the user's data
    (Rgba::rgb(0x2F, 0x6F, 0xDE), "Planned"),  // the user's data
    (Rgba::rgb(0x8A, 0x4F, 0xD0), "Idea"),     // the user's data
    (Rgba::rgb(0x8E, 0x8E, 0x93), "Archived"), // the user's data
];

/// Every form of colour picker: wells that open the panel, swatches alone,
/// and the panel in the page with a slider for the opacity and a palette.
fn color_samples(state: PickersState) -> View {
    let enabled = move || state.enabled.get();
    let fields = move || -> View {
        Form::new()
            .style(FormStyle::Stacked)
            .section(
                Section::untitled()
                    .field(Field::new("Accent", move || {
                        ColorPicker::new(state.accent)
                            .enabled(enabled)
                            .test_id("colors.accent")
                    }))
                    .field(Field::new("Highlight", move || {
                        ColorPicker::new(state.highlight)
                            .alpha(true)
                            .enabled(enabled)
                            .test_id("colors.highlight")
                    }))
                    .field(Field::new("Tag", move || {
                        ColorPicker::new(state.tag)
                            .style(ColorPickerStyle::Swatches)
                            .palette_named(TAGS)
                            .enabled(enabled)
                            .test_id("colors.tag")
                    }))
                    .field(Field::new("Folder", move || {
                        ColorPicker::new(state.accent)
                            .style(ColorPickerStyle::Swatches)
                            .enabled(enabled)
                            .test_id("colors.folder")
                    })),
            )
            .into()
    };
    let panel = move || -> View {
        VStack::new()
            .align(Align::Start)
            .child(
                ColorPicker::new(state.canvas)
                    .style(ColorPickerStyle::Inline)
                    .alpha(true)
                    .palette_named(TAGS)
                    .enabled(enabled)
                    .a11y_label("Canvas")
                    .test_id("colors.canvas"),
            )
            .into()
    };
    halves(
        move || Group::new("Wells and swatches").child(fields()).into(),
        move || Group::new("Panel").child(panel()).into(),
    )
}

// ---------------------------------------------------------------------------
// Terminal

/// The Terminal page's choices.
#[derive(Clone, Copy)]
struct TerminalState {
    /// Which design draws it: the platform's, then each of [`kits`].
    design: Signal<usize>,
}

impl TerminalState {
    fn new() -> Self {
        Self { design: signal(0) }
    }
}

/// The recorded session the page replays (its format is in the file).
const SESSION: &str = include_str!("../assets/terminal-session.txt");

/// One command of [`SESSION`].
#[derive(Clone, Debug, PartialEq)]
enum Recorded {
    Text(CellStyle, String),
    NewLine,
    Title(String),
}

/// [`SESSION`]'s frames.
fn session_frames() -> Vec<Vec<Recorded>> {
    let mut frames: Vec<Vec<Recorded>> = Vec::new();
    for line in SESSION.lines() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (command, rest) = line.split_once(' ').unwrap_or((line, ""));
        let recorded = match command {
            "frame" => {
                frames.push(Vec::new());
                continue;
            }
            "nl" => Recorded::NewLine,
            "title" => Recorded::Title(rest.to_string()),
            "text" => {
                let (style, text) = rest.split_once('|').expect("text <style>|<text>|");
                let text = text.strip_suffix('|').expect("a closing bar");
                Recorded::Text(session_style(style), text.to_string())
            }
            other => panic!("{other:?} is no session command"),
        };
        frames.last_mut().expect("a frame first").push(recorded);
    }
    frames
}

fn session_colour(name: &str) -> Ansi {
    let (bright, name) = match name.strip_prefix("bright-") {
        Some(name) => (8, name),
        None => (0, name),
    };
    let names = [
        "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
    ];
    let index = names
        .iter()
        .position(|n| *n == name)
        .unwrap_or_else(|| panic!("{name:?} is no colour"));
    Ansi::ALL[index + bright]
}

fn session_style(spec: &str) -> CellStyle {
    let mut style = CellStyle::new();
    for part in spec.split(',').filter(|p| !p.is_empty()) {
        style = match part.split_once('=') {
            Some(("fg", c)) => style.foreground(session_colour(c)),
            Some(("bg", c)) => style.background(session_colour(c)),
            _ => match part {
                "bold" => style.bold(),
                "dim" => style.dim(),
                "italic" => style.italic(),
                "underline" => style.underline(Underline::Single),
                "double" => style.underline(Underline::Double),
                "curly" => style.underline(Underline::Curly),
                "strike" => style.strikethrough(),
                "inverse" => style.inverse(),
                other => panic!("{other:?} is no style"),
            },
        };
    }
    style
}

/// Where the replay writes next.
#[derive(Clone, Copy, Default)]
struct ReplayCursor {
    row: u16,
    column: u16,
}

/// Write `frame` at `cursor`, as a program's output would arrive, and show
/// the cursor after it.
fn replay(f: &mut GridFrame<'_>, frame: &[Recorded], cursor: &mut ReplayCursor) {
    let rows = f.size().rows;
    for command in frame {
        match command {
            Recorded::Text(style, text) => {
                cursor.column = f.put(cursor.row, cursor.column, text, *style).end();
            }
            Recorded::NewLine => {
                cursor.column = 0;
                if cursor.row + 1 < rows {
                    cursor.row += 1;
                } else {
                    f.scroll(0..rows, 1);
                }
            }
            Recorded::Title(title) => f.title(title.clone()),
        }
    }
    f.cursor(Some(CellCursor::new(cursor.row, cursor.column)));
}

/// A terminal replaying [`SESSION`], in the design chosen at the top: the
/// platform's, or one of the kits'. Choosing Show Terminal from the View
/// menu shows it in place of the Text page. No shell is started: what is
/// typed into it is echoed, and Return starts a new prompt.
fn terminal_page(state: TerminalState) -> Vec<View> {
    let designs: Vec<String> = std::iter::once("Platform")
        .chain(kits().into_iter().map(|(name, _)| name))
        .map(str::to_string)
        .collect();
    let choices = Form::new()
        .style(FormStyle::Grouped)
        .section(Section::untitled().field(Field::new("Design", move || {
            Select::new(designs.clone())
                .bind(state.design)
                .test_id("terminal.design")
        })));
    let sample = Dyn::new(move || {
        let kit = state.design.get().checked_sub(1);
        let theme = kit.and_then(|i| kits().into_iter().nth(i));
        match theme {
            Some((_, theme)) => ThemeScope::new_with(theme, terminal_sample).into(),
            None => terminal_sample(),
        }
    });
    vec![choices.into(), sample.into()]
}

/// The terminal, with the whole session replayed into it.
fn terminal_sample() -> View {
    let handle = CellGridHandle::new();
    let cursor = std::rc::Rc::new(std::cell::Cell::new(ReplayCursor::default()));
    handle.update(|f| {
        let mut at = cursor.get();
        for frame in session_frames() {
            replay(f, &frame, &mut at);
        }
        cursor.set(at);
    });
    let echo = handle.clone();
    CellGrid::new(&handle)
        .label("Recorded session")
        .size(GridSize::Fixed {
            columns: 72, // the recorded session's width, in cells, not points
            rows: 20,    // its height: a size in cells has no token
        })
        .on_input(move |input| {
            let frame: Vec<Recorded> = match input {
                CellInput::Text(text) => vec![Recorded::Text(CellStyle::new(), text)],
                CellInput::Key {
                    key: Key::Enter, ..
                } => {
                    let mut prompt = session_frames().pop().expect("the prompt");
                    prompt.insert(0, Recorded::NewLine);
                    prompt
                }
                _ => return,
            };
            echo.update(|f| {
                let mut at = cursor.get();
                replay(f, &frame, &mut at);
                cursor.set(at);
            });
        })
        .test_id("terminal.grid")
        .into()
}

// ---------------------------------------------------------------------------
// Lists

#[derive(Clone, Copy)]
struct ListsState {
    mailbox: Signal<Option<&'static str>>,
    files: Signal<Vec<&'static str>>,
    event: Signal<Option<&'static str>>,
    items: Signal<Vec<String>>,
}

impl ListsState {
    fn new() -> Self {
        Self {
            mailbox: signal(Some("inbox")),
            files: signal(vec!["report", "notes"]),
            event: signal(None),
            items: signal(Vec::new()),
        }
    }
}

/// The single-selection specimen's rows: key, title, icon, unread count.
const MAILBOXES: [(&str, &str, Icon, &str); 4] = [
    ("inbox", "Inbox", Icon::Mail, "12"),
    ("drafts", "Drafts", Icon::Edit, "3"),
    ("sent", "Sent", Icon::Send, ""),
    ("archive", "Archive", Icon::Folder, ""),
];

/// The multiple-selection specimen's rows: key, file name, icon.
const FILES: [(&str, &str, Icon); 4] = [
    ("report", "Report.pdf", Icon::Document),
    ("notes", "Notes.txt", Icon::File),
    ("photo", "Photo.png", Icon::Image),
    ("budget", "Budget.xlsx", Icon::Grid),
];

/// The detail rows: key, title, subtitle, icon. The second's subtitle is
/// longer than any row: it keeps to one line, and the row its chevron.
const EVENTS: [(&str, &str, &str, Icon); 3] = [
    ("review", "Design review", "Tomorrow, 10:00", Icon::Calendar),
    (
        "notes",
        "Release notes",
        "Draft. Covers the new list rows, pane widths and text padding, and \
         still needs the migration steps, a screenshot from each platform and \
         a last read by whoever is on release duty this week",
        Icon::Document,
    ),
    ("sync", "Weekly sync", "Friday, 14:30", Icon::Users),
];

/// `list` as tall as its rows; with `visible`, building only the rows in
/// view, at most `rows` rows tall (FitContent needs every row built).
fn sized<K: Eq + std::hash::Hash + Clone + 'static, T: 'static>(
    list: List<K, T>,
    rows: usize,
    visible: bool,
) -> List<K, T> {
    use aluminium::components::content::{BuildRows, ListSizing};
    match visible {
        true => list
            .build_rows(BuildRows::Visible)
            .sizing(ListSizing::MaxVisibleRows(rows as u16)),
        false => list.sizing(ListSizing::FitContent),
    }
}

/// The Lists page. With `visible` (View > Build Only Visible Rows) each
/// list builds only the rows in view, as tall as all of its rows: the two
/// ways of building must look the same (`lists-pair`, WAVE6 §3.9).
fn lists_page(state: ListsState, visible: bool) -> Vec<View> {
    use aluminium::components::content::BuildRows;
    let single = move || -> View {
        let list = List::new(
            || MAILBOXES.to_vec(),
            |m| m.0,
            |m| {
                // The spec's disabled row (WAVE4B §3.2).
                let row = ListRow::new(m.1).icon(m.2).disabled(m.0 == "archive");
                if m.3.is_empty() {
                    row
                } else {
                    // A count follows the selection (review r1 #4): a
                    // secondary-coloured accessory did not read on the
                    // high-contrast selection.
                    row.detail(m.3)
                }
            },
        )
        .label("Mailboxes")
        .selection(state.mailbox);
        sized(list, MAILBOXES.len(), visible).into()
    };
    let multiple = move || -> View {
        let list = List::new(|| FILES.to_vec(), |f| f.0, |f| ListRow::new(f.1).icon(f.2))
            .label("Files")
            .multi_selection(state.files);
        sized(list, FILES.len(), visible).into()
    };
    let detail = move || -> View {
        let list = List::new(
            || EVENTS.to_vec(),
            |e| e.0,
            |e| {
                ListRow::new(e.1)
                    .subtitle(e.2)
                    .icon(e.3)
                    .accessory(icon(Icon::ChevronRight))
            },
        )
        .label("Events")
        .selection(state.event);
        sized(list, EVENTS.len(), visible).into()
    };
    let empty = move || -> View {
        let items = state.items;
        Column::new()
            .height(FRAME_HEIGHT)
            .min_height(FRAME_HEIGHT)
            .child(
                {
                    let list = List::new(
                        move || items.get(),
                        |i| i.clone(),
                        |i| ListRow::new(i.clone()),
                    );
                    match visible {
                        true => list.build_rows(BuildRows::Visible),
                        false => list,
                    }
                }
                .label("Items")
                .empty(move || {
                    EmptyState::new("No Items")
                        .icon("tray")
                        .message("Items you add appear here.")
                        .action("Add Item", move || {
                            items.update(|v| v.push(format!("Item {}", v.len() + 1)))
                        })
                }),
            )
            .into()
    };
    // Both rows in equal halves, so their columns line up (R5-W16).
    vec![
        halves(
            move || specimen("Single selection", single()).into(),
            move || specimen("Multiple selection", multiple()).into(),
        ),
        halves(
            move || specimen("Rows with detail", detail()).into(),
            move || specimen("Empty", empty()).into(),
        ),
        note(
            "A list shows its selection in the accent colours while it has \
             focus and in the unfocused colours otherwise: click one list, \
             and the others show the unfocused state.",
        )
        .into(),
    ]
}

// ---------------------------------------------------------------------------
// Tables

/// A row of the Tables page's process table.
#[derive(Clone, PartialEq, Debug)]
struct Process {
    pid: u32,
    name: String,
    /// Tenths of a percent.
    cpu: u32,
    /// Megabytes.
    memory: u32,
}

/// The process table's rows: 10,000 of them, the same on every run.
fn processes() -> Vec<Process> {
    const NAMES: [&str; 8] = [
        "Mail", "Music", "Photos", "Notes", "Calendar", "Terminal", "Weather", "Maps",
    ];
    (0..10_000u32)
        .map(|i| Process {
            pid: 100 + i,
            name: format!("{} Helper {}", NAMES[(i % 8) as usize], i / 8 + 1),
            cpu: (i * 37) % 1000,
            memory: (i * 7919) % 4096 + 16,
        })
        .collect()
}

#[derive(Clone, Copy)]
struct TablesState {
    rows: Signal<std::rc::Rc<Vec<Process>>>,
    selection: Signal<Vec<u32>>,
    sort: Signal<Option<aluminium::components::content::SortOrder>>,
    /// The design the tables are drawn in: 0 the platform's, then each kit.
    design: Signal<usize>,
    /// What a double-click or Return opened last.
    opened: Signal<String>,
}

impl TablesState {
    fn new() -> Self {
        use aluminium::components::content::SortOrder;
        use aluminium::protocol::SortDirection;
        Self {
            rows: signal(std::rc::Rc::new(processes())),
            selection: signal(vec![102, 105]),
            sort: signal(Some(SortOrder::new("cpu", SortDirection::Descending))),
            design: signal(0),
            opened: signal("Nothing opened yet".to_string()),
        }
    }
}

/// The Tables page: a long table with a header, a sort mark, number
/// columns and a selection; an empty one; both in the design chosen at the
/// top. Choosing Show Tables from the View menu shows it in place of the
/// Lists page.
fn tables_page(state: TablesState) -> Vec<View> {
    let designs: Vec<String> = std::iter::once("Platform")
        .chain(kits().into_iter().map(|(name, _)| name))
        .map(str::to_string)
        .collect();
    let choices = Form::new()
        .style(FormStyle::Grouped)
        .section(Section::untitled().field(Field::new("Design", move || {
            Select::new(designs.clone())
                .bind(state.design)
                .test_id("tables.design")
        })));
    let samples = Dyn::new(move || {
        let kit = state.design.get().checked_sub(1);
        let theme = kit.and_then(|i| kits().into_iter().nth(i));
        match theme {
            Some((_, theme)) => ThemeScope::new_with(theme, move || table_samples(state)).into(),
            None => table_samples(state),
        }
    });
    vec![choices.into(), samples.into()]
}

fn table_samples(state: TablesState) -> View {
    use aluminium::components::content::{
        natural_cmp, Cell, RowsHandle, Table, TableColumn, TableColumnWidth,
    };
    use aluminium::protocol::RowAlign;
    let handle = RowsHandle::new();
    let processes = {
        let handle = handle.clone();
        let rows = state.rows;
        move || -> View {
            let number = |id: &str, title: &str, f: fn(&Process) -> String| {
                TableColumn::new(id, title, move |p: &Process| Cell::number(f(p))).width(
                    TableColumnWidth::Fixed(aluminium::theme::Length::Points(88.0)), // a number column: "100.0 %" in the body font, no token is a column width
                )
            };
            let table = Table::new(move || (*rows.get()).clone(), |p: &Process| p.pid)
                .label("Processes")
                .column(
                    TableColumn::new("name", "Name", |p: &Process| Cell::text(p.name.clone()))
                        .sort_by(|a: &Process, b: &Process| natural_cmp(&a.name, &b.name)),
                )
                .column(
                    number("pid", "PID", |p| p.pid.to_string())
                        .sort_by(|a: &Process, b: &Process| a.pid.cmp(&b.pid)),
                )
                .column(
                    number("cpu", "% CPU", |p| format!("{}.{}", p.cpu / 10, p.cpu % 10))
                        .sort_by(|a: &Process, b: &Process| a.cpu.cmp(&b.cpu)),
                )
                .column(
                    number("memory", "Memory", |p| format!("{} MB", p.memory))
                        .sort_by(|a: &Process, b: &Process| a.memory.cmp(&b.memory)),
                )
                .multi_selection(state.selection)
                .sort(state.sort)
                .on_activate(move |pids: Vec<u32>| {
                    let names: Vec<String> = rows.with(|rows| {
                        pids.iter()
                            .filter_map(|pid| rows.iter().find(|p| p.pid == *pid))
                            .map(|p| p.name.clone())
                            .collect()
                    });
                    state.opened.set(format!("Opened {}", names.join(", ")));
                })
                .handle(&handle);
            Column::new()
                .height(TABLE_HEIGHT)
                .min_height(TABLE_HEIGHT)
                .child(table)
                .into()
        }
    };
    let go = Button::new("Go to Row 5,000").on_click(move || {
        // The 5,000th row in the table's order, whatever the sort.
        let pid = state.rows.with(|rows| {
            let mut sorted: Vec<&Process> = rows.iter().collect();
            if let Some(order) = state.sort.get() {
                use aluminium::protocol::SortDirection;
                let key = |p: &Process| match order.column.as_str() {
                    "pid" => p.pid,
                    "cpu" => p.cpu,
                    "memory" => p.memory,
                    _ => 0,
                };
                let cmp = |a: &Process, b: &Process| match order.column.as_str() {
                    "name" => natural_cmp(&a.name, &b.name),
                    _ => key(a).cmp(&key(b)),
                };
                // As the table sorts: stable, ties in their order both ways.
                sorted.sort_by(|a, b| match order.direction {
                    SortDirection::Descending => cmp(b, a),
                    _ => cmp(a, b),
                });
            }
            sorted[4_999].pid
        });
        handle.scroll_to(&pid, RowAlign::Start);
    });
    let empty = move || -> View {
        Column::new()
            .height(FRAME_HEIGHT)
            .min_height(FRAME_HEIGHT)
            .child(
                Table::new(Vec::<Process>::new, |p: &Process| p.pid)
                    .label("Downloads")
                    .column(TableColumn::new("name", "Name", |p: &Process| {
                        Cell::text(p.name.clone())
                    }))
                    .column(TableColumn::new("size", "Size", |p: &Process| {
                        Cell::number(format!("{} MB", p.memory))
                    }))
                    .empty(|| {
                        EmptyState::new("No Downloads")
                            .icon("tray")
                            .message("Files you download appear here.")
                    }),
            )
            .into()
    };
    VStack::new()
        .spacing(Space::Group)
        .child(specimen("Processes", processes()))
        .child(trigger(go, Text::dynamic(move || state.opened.get())))
        .child(specimen("Empty", empty()))
        .child(note(
            "A click on a column's header sorts by it; a second click reverses \
             the order. Rows are built only while they are in view.",
        ))
        .child(note(
            "Native tables are coming to macOS, Windows and Linux; until then \
             the platform builds every row, so these 10,000 take a while to appear.",
        ))
        .into()
}

// ---------------------------------------------------------------------------
// Dialogs

#[derive(Clone, Copy)]
struct DialogsState {
    alert: Signal<String>,
    destructive: Signal<String>,
    suppress: Signal<bool>,
    /// The choice "Don't ask again" was checked with: the trigger makes it
    /// without asking from then on.
    remembered: Signal<Option<usize>>,
    suppression: Signal<String>,
    dialog: Signal<String>,
    dialog_name: Signal<String>,
    files: Signal<String>,
}

impl DialogsState {
    fn new() -> Self {
        let none = || signal("No result yet".to_string());
        Self {
            alert: none(),
            destructive: none(),
            suppress: signal(false),
            remembered: signal(None),
            suppression: none(),
            dialog: none(),
            dialog_name: signal(String::new()),
            files: none(),
        }
    }
}

/// The title of the alert action at `index` in `titles`, or "Cancelled"
/// when the alert was dismissed.
fn chose(titles: &[&str], index: Option<usize>) -> String {
    match index.and_then(|i| titles.get(i)) {
        Some(title) => format!("Chose {title}"),
        None => "Cancelled".to_string(),
    }
}

/// A row of a button that opens something and the result beside it.
fn trigger(button: Button, result_view: Text) -> HStack {
    HStack::new()
        .spacing(Space::Control)
        .child(button)
        .child(result_view)
}

fn dialogs_page(state: DialogsState) -> Vec<View> {
    let alerts = Group::new("Alerts")
        .child(trigger(
            Button::new("Show Alert")
                .test_id("dialogs.alert")
                .on_click(move || {
                    let titles = ["Save", "Cancel"];
                    Alert::new("Save changes to “Report”?")
                        .message("Your changes will be lost if you don’t save them.")
                        .action(AlertAction::default(titles[0]))
                        .action(AlertAction::cancel())
                        .on_choose(move |i| state.alert.set(chose(&titles, i)))
                        .show();
                }),
            result(state.alert, "dialogs.alert.result"),
        ))
        .child(trigger(
            Button::new("Show Destructive Alert")
                .test_id("dialogs.alert-destructive")
                .on_click(move || {
                    let titles = ["Archive", "Delete", "Cancel"];
                    Alert::new("Delete “Report”?")
                        .message("This item will be deleted immediately. You can’t undo this.")
                        .style(AlertStyle::Warning)
                        .action(AlertAction::default(titles[0]))
                        .action(AlertAction::destructive(titles[1]))
                        .action(AlertAction::cancel())
                        .on_choose(move |i| state.destructive.set(chose(&titles, i)))
                        .show();
                }),
            result(state.destructive, "dialogs.alert-destructive.result"),
        ))
        .child(trigger(
            Button::new("Show Alert with Suppression")
                .test_id("dialogs.alert-suppression")
                .on_click(move || {
                    let titles = ["Empty Trash", "Cancel"];
                    // Asked not to ask again: make the remembered choice.
                    if state.suppress.get_untracked() {
                        let choice = chose(&titles, state.remembered.get_untracked());
                        state.suppression.set(format!("{choice} without asking"));
                        return;
                    }
                    Alert::new("Empty the Trash?")
                        .message("Items in the Trash will be deleted.")
                        .action(AlertAction::destructive(titles[0]))
                        .action(AlertAction::cancel())
                        .suppression("Don’t ask again", state.suppress)
                        .on_choose(move |i| {
                            let mut text = chose(&titles, i);
                            state.remembered.set(i);
                            if state.suppress.get() {
                                text.push_str(", won’t ask again");
                            }
                            state.suppression.set(text);
                        })
                        .show();
                }),
            result(state.suppression, "dialogs.alert-suppression.result"),
        ));

    let dialog = Group::new("Dialog with a form").child(trigger(
        Button::new("Show Dialog")
            .test_id("dialogs.dialog")
            .on_click(move || {
                let name = state.dialog_name;
                Dialog::new("New Project", move || {
                    Form::new()
                        .context(FormContext::Dialog)
                        .section(Section::untitled().field(Field::new("Name", move || {
                            TextInput::new().placeholder("Untitled").bind(name)
                        })))
                })
                .action(AlertAction::default("Create"))
                .action(AlertAction::cancel())
                .on_action(move |i| {
                    let text = match i {
                        Some(0) => format!("Created “{}”", name.with(|n| n.clone())),
                        _ => "Cancelled".to_string(),
                    };
                    state.dialog.set(text);
                })
                .show();
            }),
        result(state.dialog, "dialogs.dialog.result"),
    ));

    let files = Group::new("File dialogs").child(
        trigger(
            Button::new("Open…").on_click(move || {
                open_file_dialog(FileDialogOptions::default(), move |path| {
                    state.files.set(match path {
                        Some(p) => format!(
                            "Opened {}",
                            p.file_name()
                                .map_or_else(String::new, |n| n.to_string_lossy().into())
                        ),
                        None => "Cancelled".to_string(),
                    });
                });
            }),
            result(state.files, "dialogs.files.result"),
        )
        .child(Button::new("Save…").on_click(move || {
            save_file_dialog(FileDialogOptions::default(), move |path| {
                state.files.set(match path {
                    Some(p) => format!(
                        "Saved {}",
                        p.file_name()
                            .map_or_else(String::new, |n| n.to_string_lossy().into())
                    ),
                    None => "Cancelled".to_string(),
                });
            });
        })),
    );

    let anchor = FocusHandle::new();
    // In a row of its own, so the button keeps its width (a group's
    // column stretches its children).
    let popover = Group::new("Popover").child(
        HStack::new().child(Button::new("Show Popover").focus_handle(&anchor).on_click(
            move || {
                Popover::new(|| {
                    VStack::new()
                        .spacing(Space::Related)
                        .child(Text::new("Popover").text_style(TextRole::Headline))
                        .child(note("Click outside or press Escape to close it."))
                        .into()
                })
                .anchor(&anchor)
                .show();
            },
        )),
    );

    vec![
        alerts.into(),
        dialog.into(),
        files.into(),
        popover.into(),
        note(
            "Each idiom orders the buttons and binds Return and Escape: the \
             default button trailing on macOS, leading on Windows, Cancel \
             first on GNOME. A destructive button is never the default.",
        )
        .into(),
    ]
}

// ---------------------------------------------------------------------------
// Navigation

const TAB_TITLES: [&str; 3] = ["General", "Advanced", "About"];

#[derive(Clone, Copy)]
struct NavigationState {
    tab: Signal<usize>,
    folder: Signal<Option<&'static str>>,
}

impl NavigationState {
    fn new() -> Self {
        Self {
            tab: signal(0),
            folder: signal(Some("all")),
        }
    }
}

fn navigation_page(gallery: Gallery) -> Vec<View> {
    let state = gallery.navigation;
    let tabs = TAB_TITLES
        .iter()
        .enumerate()
        .fold(Tabs::new(state.tab), |tabs, (i, title)| {
            tabs.tab(Tab::new(i, *title, move || {
                note(format!("The {} tab’s content.", TAB_TITLES[i]))
            }))
        });

    let folder = state.folder;
    let split = Column::new()
        .height(FRAME_HEIGHT)
        .min_height(FRAME_HEIGHT)
        .child(
            NavigationSplit::new(
                move || {
                    Sidebar::new(folder).label("Folders").section(
                        SidebarSection::new("Library")
                            .item(
                                SidebarItem::new("all", "All Notes")
                                    .icon(Icon::Folder)
                                    .badge("8"),
                            )
                            .item(SidebarItem::new("shared", "Shared").icon(Icon::Users))
                            .item(SidebarItem::new("trash", "Trash").icon(Icon::Delete)),
                    )
                },
                move || {
                    Dyn::new(move || {
                        let title = match folder.get() {
                            Some("shared") => "Shared",
                            Some("trash") => "Trash",
                            _ => "All Notes",
                        };
                        Column::new()
                            .padding(Space::Md)
                            .gap(Space::Related)
                            .child(Text::new(title).text_style(TextRole::Title3))
                            .child(note("The content follows the sidebar's selection."))
                            .into()
                    })
                },
            )
            // Narrower panes than a window's, so the three fit in the page:
            // the inspector hides below 1000 points of window, or where the
            // content would be narrower than 240.
            .sidebar_width(aluminium::theme::WidthRange::new(140.0, 160.0, 200.0))
            .inspector(
                Inspector::new(|| {
                    Column::new()
                        .padding(Space::Md)
                        .gap(Space::Related)
                        .child(Text::new("Inspector").text_style(TextRole::Headline))
                        .child(note(
                            "Shown in an expanded window; hidden below 1000 points.",
                        ))
                })
                .width(aluminium::theme::WidthRange::new(160.0, 160.0, 200.0)),
            ),
        );

    let placements = Group::new("Toolbar placements").child(note(
        "This window's toolbar holds the three appearance commands \
         (secondary placement) and a search field (search placement). The \
         platform decides where they go: the unified toolbar on macOS, the \
         command bar and its overflow on Windows, the header bar and its \
         primary menu on GNOME.",
    ));

    let last = gallery.last_command;
    let menu = Group::new("Context menu")
        .child(
            Surface::new()
                .padding(Space::Md)
                .background(ColorToken::ControlBackground)
                .border_color(ColorToken::Separator)
                .a11y_label("Report.pdf")
                .context_menu(|| {
                    CommandMenu::new()
                        .command("item.duplicate")
                        .command("item.rename")
                        .command("item.info")
                        .command("item.favorite")
                        .command("item.restore")
                        .submenu(
                            "Share",
                            CommandMenu::new().command("item.mail").command("item.link"),
                        )
                        .separator()
                        .command("item.trash")
                        .into()
                })
                .child(Text::new("Secondary-click Report.pdf for its menu").wrap()),
        )
        .child(trigger(
            Button::command("item.duplicate").test_id("navigation.duplicate"),
            Text::dynamic(move || {
                last.with(|l| {
                    if l.is_empty() {
                        "No command yet".to_string()
                    } else {
                        l.clone()
                    }
                })
            })
            .color(ColorToken::SecondaryLabel)
            .test_id("navigation.menu.result"),
        ));

    vec![
        specimen("Tabs", tabs).into(),
        specimen("Sidebar, content and inspector", split).into(),
        placements.into(),
        menu.into(),
    ]
}

// ---------------------------------------------------------------------------
// Feedback

#[derive(Clone, Copy)]
struct FeedbackState {
    banners: [Signal<bool>; 4],
    toast: Signal<String>,
}

impl FeedbackState {
    fn new() -> Self {
        Self {
            banners: std::array::from_fn(|_| signal(true)),
            toast: signal("No toast yet".to_string()),
        }
    }
}

fn feedback_page(state: FeedbackState) -> Vec<View> {
    let banner =
        |i: usize, severity: Severity, title: &'static str, action: Option<&'static str>| {
            let shown = state.banners[i];
            show(
                move || shown.get(),
                move || {
                    let mut banner =
                        Banner::new(severity, title).on_dismiss(move || shown.set(false));
                    if let Some(action) = action {
                        banner = banner.action(action, || {});
                    }
                    banner.into()
                },
            )
        };
    let any_dismissed = move || state.banners.iter().any(|b| !b.get());
    let banners = VStack::new()
        .spacing(Space::Related)
        .child(banner(
            0,
            Severity::Info,
            "A new version is available.",
            Some("Update"),
        ))
        .child(banner(
            1,
            Severity::Success,
            "Your changes were saved.",
            None,
        ))
        .child(banner(
            2,
            Severity::Warning,
            "Storage is almost full.",
            Some("Manage"),
        ))
        .child(banner(
            3,
            Severity::Error,
            "Couldn’t connect to the server.",
            Some("Retry"),
        ))
        .child(show(any_dismissed, move || {
            Button::new("Show All Banners")
                .on_click(move || state.banners.iter().for_each(|b| b.set(true)))
                .into()
        }));

    let progress = Group::new("Progress")
        .child(
            ProgressView::new(0.6)
                .label("Exporting…")
                .value_label("60%"),
        )
        .child(ProgressView::indeterminate().label("Syncing…"))
        // Labelled like the others, so it does not read as Syncing's
        // second bar (R5-W16).
        .child(ProgressView::new(0.25).label("Uploading…"));

    let toast = state.toast;
    // The window's toast queue, taken while the page is built (a click
    // handler runs outside the build).
    let queue = aluminium::components::shell::use_toasts();
    let undo_queue = queue.clone();
    let toasts = Group::new("Toasts").child(
        HStack::new()
            .spacing(Space::Control)
            .child(
                Button::new("Show Toast")
                    .test_id("feedback.toast")
                    .on_click(move || {
                        queue.show(Toast::new("Your note was shared."));
                        toast.set("Showed a toast".to_string());
                    }),
            )
            .child(
                Button::new("Show Undo Toast")
                    .test_id("feedback.toast-undo")
                    .on_click(move || {
                        undo_queue
                            .show(Toast::new("Note deleted").action("Undo", move || {
                                toast.set("Restored the note".to_string())
                            }));
                        toast.set("Deleted the note".to_string());
                    }),
            )
            .child(result(toast, "feedback.toast.result")),
    );

    let empty = pair(
        || {
            specimen(
                "Empty state with an action",
                Column::new()
                    .height(FRAME_HEIGHT)
                    .min_height(FRAME_HEIGHT)
                    .child(
                        EmptyState::new("No Documents")
                            .icon("doc")
                            .message("Documents you create appear here.")
                            .action("New Document", || {}),
                    ),
            )
            .into()
        },
        || {
            specimen(
                "Empty state",
                Column::new()
                    .height(FRAME_HEIGHT)
                    .min_height(FRAME_HEIGHT)
                    .child(
                        EmptyState::new("No Selection")
                            .icon("square.dashed")
                            .message("Select an item to see its details."),
                    ),
            )
            .into()
        },
    );

    let status = specimen(
        "Status bar",
        StatusBar::new().text("12 items").trailing_text("Synced"),
    );

    vec![
        specimen("Banners", banners).into(),
        progress.into(),
        toasts.into(),
        empty,
        status.into(),
    ]
}

// ---------------------------------------------------------------------------
// Layout

fn layout_page(overlay: Signal<bool>) -> Vec<View> {
    let vstack = Group::new("VStack").child(
        VStack::new()
            .spacing(Space::Related)
            .child(Text::new("First"))
            .child(Text::new("Second, Space::Related below the first").wrap())
            .child(Text::new("Third")),
    );
    let hstack = Group::new("HStack, baseline alignment").child(
        HStack::new()
            .spacing(Space::Control)
            .align(Align::Baseline)
            .child(Text::new("Label"))
            .child(
                TextInput::new()
                    .placeholder("Field")
                    .a11y_label("Baseline field"),
            )
            .child(Button::new("Button"))
            .child(Text::new("Caption").text_style(TextRole::Caption)),
    );
    let grid = Group::new("Grid").child(
        Grid::new()
            .columns([GridColumn::fit(), GridColumn::fill()])
            .row_spacing(Space::Related)
            .column_spacing(Space::Control)
            .row([
                GridItem::new(Text::new("Kind").color(ColorToken::SecondaryLabel)),
                GridItem::new(Text::new("Document")),
            ])
            .row([
                GridItem::new(Text::new("Size").color(ColorToken::SecondaryLabel)),
                GridItem::new(Text::new("1.2 MB")),
            ])
            .row([
                GridItem::new(Text::new("Modified").color(ColorToken::SecondaryLabel)),
                GridItem::new(Text::new("Yesterday")),
            ]),
    );
    let widths = Group::new("Page widths").child(note(
        "A page grows to the theme's readable width and centres beyond it; \
         a full-width page (a split view, an editor) takes the whole window.",
    ));
    let inset = Group::new("Inset").child(
        Inset::new(
            Surface::new()
                .padding(Space::Md)
                .background(ColorToken::ControlBackground)
                .child(Text::new("Inset by the window margin").wrap()),
        )
        .insets(Space::WindowMargin),
    );

    let metrics = Group::new("Metrics overlay")
        .child(
            HStack::new()
                .spacing(Space::Control)
                .child(Text::new("Show metrics"))
                .child(
                    Switch::new()
                        .bind(overlay)
                        .a11y_label("Show metrics")
                        .test_id("layout.metrics.toggle"),
                ),
        )
        .child(metrics_reference(overlay));

    // The overlay first, so it shows whole in the window as it opens
    // (the `layout-metrics` capture).
    vec![
        metrics.into(),
        vstack.into(),
        hstack.into(),
        grid.into(),
        widths.into(),
        inset.into(),
    ]
}

/// The overlay legend's heading, shown only while the overlay is on.
pub const OVERLAY_LEGEND: &str = "Each band is as large as the metric it names:";

/// The metrics the overlay draws, each with its tint.
///
/// The tints are the one place the gallery uses literal colours: the
/// overlay marks spacing, which no colour token describes, and must look
/// the same under every theme so a reviewer can read it.
fn overlay_tints() -> [(Space, &'static str, Rgba); 4] {
    [
        // Translucent red, green, blue and amber: measurement marks, not
        // theme colours (see above).
        (
            Space::WindowMargin,
            "WindowMargin",
            // Translucent red: a measurement mark.
            Rgba::new(230, 60, 60, 90),
        ),
        // Translucent green: a measurement mark.
        (Space::Control, "Control", Rgba::new(40, 170, 90, 90)),
        // Translucent blue: a measurement mark.
        (Space::Group, "Group", Rgba::new(50, 110, 230, 90)),
        (
            Space::RowInsetHorizontal,
            "RowInsetHorizontal",
            // Translucent amber: a measurement mark.
            Rgba::new(230, 160, 30, 90),
        ),
    ]
}

/// A reference form whose margins and gaps are bands exactly as large as
/// the metric they stand for: clear while the overlay is off, tinted (with
/// a legend of token names and values) while it is on. The bands always
/// take their space, so turning the overlay on moves nothing.
fn metrics_reference(overlay: Signal<bool>) -> View {
    let theme = use_theme();
    Dyn::new(move || {
        let tints = overlay_tints();
        // Read inside the `Dyn`, so the bands follow a theme change.
        let lengths = theme.with(|t| tints.map(|(space, _, _)| t.space(space)));
        let swatch = theme.with(|t| t.space(Space::Md));
        let band = move |i: usize, horizontal: bool| -> View {
            let (_, name, tint) = tints[i];
            let length = lengths[i];
            let surface = Surface::new()
                .dynamic_background(move || {
                    if overlay.get() {
                        Color::from(tint)
                    } else {
                        // Fully transparent: the band keeps its space
                        // but shows nothing while the overlay is off.
                        Color::from(Rgba::new(0, 0, 0, 0))
                    }
                })
                .a11y_hidden(true)
                .test_id(format!("layout.metrics.{}", name.to_lowercase()));
            if horizontal {
                surface.width(length).into()
            } else {
                surface.height(length).into()
            }
        };
        let label_width = theme.type_style(TextRole::Body).size * FIELD_NAME;
        let field = |label: &str| {
            HStack::new()
                .spacing(Space::Control)
                .align(Align::Baseline)
                .child(Text::new(label).min_width(label_width))
                .child(TextInput::new().a11y_label(label.to_string()).grow())
        };
        let form = Column::new()
            .grow()
            .child(band(0, false))
            .child(field("Name"))
            .child(band(1, false))
            .child(field("Email"))
            .child(band(2, false))
            .child(
                Row::new()
                    .child(band(3, true))
                    .child(Checkbox::new("Remember me"))
                    .child(Spacer::new()),
            )
            .child(band(0, false));
        let reference = Row::new()
            .align(Align::Stretch)
            .child(band(0, true))
            .child(form)
            .child(band(0, true));
        let legend = show(
            move || overlay.get(),
            move || {
                tints
                    .iter()
                    .zip(lengths)
                    .fold(
                        VStack::new()
                            .spacing(Space::Related)
                            .child(note(OVERLAY_LEGEND)),
                        |legend, ((_, name, tint), length)| {
                            legend.child(
                                HStack::new()
                                    .spacing(Space::Related)
                                    .align(Align::Center)
                                    .child(
                                        Surface::new()
                                            .background(Color::from(*tint))
                                            .width(swatch)
                                            .height(swatch)
                                            .a11y_hidden(true),
                                    )
                                    .child(note(format!("{name}: {length} pt"))),
                            )
                        },
                    )
                    .into()
            },
        );
        VStack::new()
            .spacing(Space::Control)
            .child(reference)
            .child(legend)
            .into()
    })
    .into()
}

// ---------------------------------------------------------------------------
// Design kit

/// The built-in kits the Design kit page shows (WAVE4B §2.6), by name,
/// beside the platform's own controls.
fn kits() -> Vec<(&'static str, Theme)> {
    vec![
        ("Aluminium", DesignKit::aluminium().build()),
        ("Graphite", DesignKit::graphite().build()),
        ("Sorbet", DesignKit::sorbet().build()),
        ("Paper", DesignKit::paper().build()),
    ]
}

/// The Design kit page's specimens: the platform's controls and each kit's.
const KIT_SPECIMENS: usize = 5;

/// A design kit's specimens under its name: a `Title3`, above the groups'
/// own headlines, so the kit's name does not read as one of them
/// (R5-W16).
fn kit(title: &str, content: impl Into<View>) -> VStack {
    VStack::new()
        .spacing(Space::SectionHeader)
        .child(Text::new(title).wrap().text_style(TextRole::Title3))
        .child(content)
}

fn kit_page(state: [ControlsState; KIT_SPECIMENS]) -> Vec<View> {
    let mut views: Vec<View> = vec![kit(
        "Platform",
        VStack::new()
            .spacing(Space::Group)
            .children(controls_page(state[0], "kit.platform").into_iter().take(2)),
    )
    .into()];
    for (i, (name, theme)) in kits().into_iter().enumerate() {
        let kit_state = state[i + 1];
        views.push(
            kit(
                name,
                ThemeScope::new_with(theme, move || {
                    let prefix = format!("kit.{}", name.to_lowercase());
                    VStack::new()
                        .spacing(Space::Group)
                        .children(controls_page(kit_state, &prefix).into_iter().take(2))
                }),
            )
            .into(),
        );
    }
    views
}
