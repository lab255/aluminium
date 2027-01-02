//! `List` and `ListRow`.
//!
//! Keyed rows with single or multiple selection, arrow keys, Return to
//! activate, and a context-menu hook that acts on the selection.
//!
//! Virtualisation is opt-in. `.build_rows(BuildRows::Visible)` builds
//! only the rows on screen and a few around them, as a one-column native
//! table on the rows core ([`crate::rows`], `WAVE6.md` §3), so a list of a
//! million rows costs what a screenful does; use it for any list that can
//! grow past a few hundred rows. Without it a list builds every row as a
//! widget subtree in a scroll view, as it always has: meant for up to a few
//! hundred rows (a 500-row list mounts within the operation budget its
//! tests pin), and warning once in debug builds past 500. `FitContent`,
//! and a backend without the `tables` capability, use that composed list
//! too. The two look and behave the same.

use super::form::scoped_for;
use super::slot::{self, tagged, tags, Bound, Slot};
use super::style;
use crate::controls::Model;
use crate::protocol::{
    AccessibilityAction, AccessibilityActions, AccessibilityRole, ColorValue, ControlSize,
    FocusRingVisibility, Icon, Key, Modifiers, PointerButton, PointerEvent, PointerPhase, Prop,
    RowActivation, Truncation, WidgetId,
};
use crate::reactive::{effect, memo, on_cleanup, signal, untrack, Memo, Signal};
use crate::rows::click;
use crate::runtime::FocusHandle;
use crate::style::{Align, Fills};
use crate::theme::{
    use_theme, Color, ColorToken, ComponentStyle, ControlState, Length, Space, StateStyle,
    TextRole, ThemeHandle,
};
use crate::view::presentation::Collection;
use crate::view::{
    list_keyed, Assistive, Column, ElementBuilder, Image, Menu, Row, Scroll, Surface, Text, View,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::rc::Rc;

use super::table::{
    self, Activation, AfterReorder, BuildRows, Insertion, RowHeight, RowInfo, RowsHandle,
    Separators,
};
use crate::rows::{Overscan, RowStore};

/// How many rows a list lets the user select.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum SelectionMode {
    /// Rows can be activated but not selected.
    #[default]
    None,
    /// At most one row.
    Single,
    /// Any number: Command-click (Control-click elsewhere) toggles a row,
    /// Shift-click and Shift-arrow extend a range, ⌘A (Ctrl+A) selects
    /// every row.
    Multiple,
}

/// The selection a list reads and writes.
#[non_exhaustive]
pub enum Selection<K: 'static> {
    None,
    Single(Signal<Option<K>>),
    /// The selected keys, kept in list order.
    Multiple(Signal<Vec<K>>),
}

impl<K: 'static> Clone for Selection<K> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<K: 'static> Copy for Selection<K> {}

impl<K: 'static> Selection<K> {
    pub fn mode(&self) -> SelectionMode {
        match self {
            Selection::None => SelectionMode::None,
            Selection::Single(_) => SelectionMode::Single,
            Selection::Multiple(_) => SelectionMode::Multiple,
        }
    }
}

/// One row of a [`List`] as data: its key and what it shows.
#[derive(Clone, PartialEq, Debug)]
pub struct ListItem<K> {
    /// Unique among the list's items and stable across updates: the row's
    /// identity for selection and for reusing its widgets.
    pub key: K,
    /// What the row shows.
    pub row: ListRowProps,
}

impl<K> ListItem<K> {
    pub fn new(key: K, row: ListRowProps) -> Self {
        Self { key, row }
    }
}

impl<K: Clone + 'static> From<Vec<ListItem<K>>> for Bound<Vec<ListItem<K>>> {
    fn from(items: Vec<ListItem<K>>) -> Self {
        Bound::Value(items)
    }
}

/// The props of a [`List`]: plain data (rule 10). The items are keyed
/// rows (a value, or a signal the app writes); the selection is a signal
/// of keys.
#[non_exhaustive]
pub struct ListProps<K: 'static> {
    /// The list's accessible name ("Virtual machines").
    pub label: Option<String>,
    /// The rows, in order.
    pub items: Bound<Vec<ListItem<K>>>,
    /// The selection the list reads and writes.
    pub selection: Selection<K>,
    /// How rows are drawn: a content list or a sidebar's source list.
    pub style: ListStyle,
    /// How tall the list is.
    pub sizing: ListSizing,
    /// Extra space between rows (`None`: rows touch, as platform lists do).
    pub gap: Option<Length>,
    /// Which rows are built (`None`: every row, with the long-list warning;
    /// see [`List::build_rows`]).
    pub build_rows: Option<BuildRows>,
    /// Whether the list has a focus ring (see [`List::focus_ring`]).
    pub focus_ring: FocusRingVisibility,
}

/// How a [`List`] draws its rows.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum ListStyle {
    /// A content list: the theme's `list` and `list_row` styles.
    #[default]
    Plain,
    /// A sidebar's source list: the `sidebar_row` style, with no list
    /// surface of its own (the sidebar's background shows through).
    Sidebar,
    /// A list that fills a split pane edge to edge, as a mail or notes
    /// app's middle column: the `list` style's background without its box
    /// (no border, no rounded corners), and `list_row` rows.
    Pane,
}

/// How tall a [`List`] is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum ListSizing {
    /// Fill the height its container gives it (it grows in a column) and
    /// scroll its rows.
    #[default]
    Fill,
    /// As tall as its rows, without scrolling: a short list in a page or a
    /// sidebar section, which an enclosing scroll view scrolls.
    FitContent,
    /// As tall as its first this-many rows, then scroll. Each row counts
    /// at its own height: a row with a subtitle or more title lines is
    /// taller than the platform's row height. A list with fewer rows is as
    /// tall as they are (an empty one keeps room for one row), and a change
    /// to one of the first rows resizes the list.
    MaxVisibleRows(u16),
}

impl<K: Clone + 'static> Clone for ListProps<K> {
    fn clone(&self) -> Self {
        Self {
            label: self.label.clone(),
            items: self.items.clone(),
            selection: self.selection,
            style: self.style,
            sizing: self.sizing,
            gap: self.gap,
            build_rows: self.build_rows,
            focus_ring: self.focus_ring,
        }
    }
}

/// A list of keyed rows.
///
/// Its props are data: [`ListItem`]s (key and row) and a selection signal
/// ([`List::from_items`]). [`List::new`] is the Rust adapter that derives
/// the items from app values with a key and a row function.
///
/// ```
/// use aluminium_core::prelude::*;
/// use aluminium_core::components::content::{EmptyState, List, ListRow};
/// use aluminium_core::view::{Menu, MenuItem};
///
/// #[derive(Clone)]
/// struct Vm { id: u32, name: String, state: &'static str }
///
/// let vms = signal(vec![Vm { id: 1, name: "build-01".into(), state: "Running" }]);
/// let selected = signal(Vec::<u32>::new());
/// let list: View = List::new(
///     move || vms.get(),
///     |vm| vm.id,
///     |vm| ListRow::new(vm.name.clone()).subtitle(vm.state),
/// )
/// .label("Virtual machines")
/// .multi_selection(selected)
/// .on_activate(|ids| println!("open {ids:?}"))
/// .context_menu(|ids| {
///     Menu::new("").item(MenuItem::new(format!("Stop {} VMs", ids.len()), || {}))
/// })
/// .empty(|| EmptyState::new("No Virtual Machines"))
/// .into();
/// ```
pub struct List<K: 'static, T: 'static = ListItem<K>> {
    /// The list's props.
    pub props: ListProps<K>,
    /// The `activate` event (Return, or a double click: at the release, on
    /// the row that was pressed), with the rows it
    /// acts on, in list order. Only rows in the list are passed.
    pub on_activate: Option<Rc<dyn Fn(Vec<K>)>>,
    /// The `context_menu` hook: builds the menu for the rows a context
    /// click acts on, in list order (see [`List::context_menu`]).
    pub context_menu: Option<Rc<dyn Fn(Vec<K>) -> Menu>>,
    /// The `empty` slot: shown instead of the rows while there are none.
    pub empty: Option<Slot>,
    /// The `accessory` slot of a data row, by key (see
    /// [`List::accessory`]).
    pub accessory: Option<Accessory<K>>,
    /// Mounts the list: from app values ([`List::new`]), a store
    /// ([`List::from_store`]) or `props.items` ([`List::from_items`]).
    adapter: Option<Adapter<K, T>>,
    /// How the rows are built and the options that go with it (§3.3).
    rows: RowOptions<K, T>,
    /// While this is false the list draws no row selected, whatever its
    /// selection holds (a sidebar while another destination, the settings
    /// page, is shown).
    selection_shown: Option<Rc<dyn Fn() -> bool>>,
    /// [`List::invoke`].
    invoke: Option<Rc<dyn Fn()>>,
    /// [`List::activates_while`].
    activates: Option<Rc<dyn Fn() -> bool>>,
    /// The store its rows come from ([`List::from_store`]).
    store: Option<Model>,
    /// What it is a part of says which collection it shows (see
    /// [`List::part_of`]).
    part_of: Option<Collection>,
}

/// The menu of rows, and which collection they are of.
type RowMenu<K> = (Collection, Rc<dyn Fn(Vec<K>) -> Menu>);

/// A data row's accessory, by key (see [`List::accessory`]).
pub type Accessory<K> = Rc<dyn Fn(&K) -> Option<View>>;

/// Builds a row's view-level description from an item.
type RowFn<T> = Rc<dyn Fn(&T) -> ListRow>;

/// Mounts a list (see [`List::new`]).
type Adapter<K, T> = Box<dyn FnOnce(Parts<K>, RowOptions<K, T>) -> View>;

/// A list's `row_info` closure.
type RowInfoFn<T> = Rc<dyn for<'a> Fn(&'a T) -> RowInfo<'a>>;

/// How a list builds its rows, and the options that need the native
/// rows (`WAVE6.md` §3.3). `None`: not chosen.
pub(crate) struct RowOptions<K: 'static, T: 'static> {
    build_rows: Option<BuildRows>,
    row_info: Option<RowInfoFn<T>>,
    overscan: Option<Overscan>,
    row_height: RowHeight,
    activation: Activation,
    separators: Separators,
    after_reorder: Option<AfterReorder>,
    insertion: Option<Insertion>,
    type_select: bool,
    handle: Option<RowsHandle<K>>,
}

impl<K: 'static, T: 'static> Default for RowOptions<K, T> {
    fn default() -> Self {
        Self {
            build_rows: None,
            row_info: None,
            overscan: None,
            row_height: RowHeight::Automatic,
            activation: Activation::Automatic,
            separators: Separators::Automatic,
            after_reorder: None,
            insertion: None,
            type_select: true,
            handle: None,
        }
    }
}

/// Everything a list mounts with besides its rows.
struct Parts<K: 'static> {
    /// `props.items`, for [`List::from_items`].
    items: Bound<Vec<ListItem<K>>>,
    accessory: Option<Accessory<K>>,
    label: Option<String>,
    style: ListStyle,
    sizing: ListSizing,
    gap: Option<Length>,
    focus_ring: FocusRingVisibility,
    selection: Selection<K>,
    on_activate: Option<Rc<dyn Fn(Vec<K>)>>,
    context_menu: Option<Rc<dyn Fn(Vec<K>) -> Menu>>,
    empty: Option<Slot>,
    selection_shown: Option<Rc<dyn Fn() -> bool>>,
    invoke: Option<Rc<dyn Fn()>>,
    activates: Option<Rc<dyn Fn() -> bool>>,
    /// The collection it shows, for its menu.
    of: Option<Collection>,
}

impl<K: Eq + Hash + Clone + 'static> List<K> {
    /// A list of the keyed rows `items`: a `Vec<ListItem<K>>`, or a signal
    /// of one.
    ///
    /// Keys must be unique: two rows with one key are two rows, but a
    /// selection by that key picks only one (debug builds warn once).
    pub fn from_items(items: impl Into<Bound<Vec<ListItem<K>>>>) -> Self {
        let mut list = Self::bare(items.into());
        list.adapter = Some(Box::new(|parts: Parts<K>, options| {
            let items: Rc<dyn Fn() -> Vec<ListItem<K>>> = parts.items.reader();
            let accessory = parts.accessory.clone();
            let row: RowFn<ListItem<K>> = Rc::new(move |item| ListRow {
                props: item.row.clone(),
                accessory: accessory.as_ref().and_then(|a| a(&item.key)),
            });
            mount(
                parts,
                options,
                items,
                None,
                Rc::new(|item: &ListItem<K>| item.key.clone()),
                row,
            )
        }));
        list
    }

    /// A list of app values `items`, keyed by `key`, each shown as the row
    /// `row` builds: a Rust adapter over [`List::from_items`]. `items` is
    /// read reactively; a row may carry an accessory view.
    ///
    /// Without [`build_rows`](List::build_rows) a list builds every row,
    /// which suits up to a few hundred rows; a longer list builds only
    /// the rows on screen with `.build_rows(BuildRows::Visible)`. Keys
    /// must be unique, as for [`List::from_items`].
    pub fn new<T: 'static>(
        items: impl Fn() -> Vec<T> + 'static,
        key: impl Fn(&T) -> K + 'static,
        row: impl Fn(&T) -> ListRow + 'static,
    ) -> List<K, T> {
        let mut list = List::<K, T>::bare(Bound::Value(Vec::new()));
        let items: Rc<dyn Fn() -> Vec<T>> = Rc::new(items);
        let key: Rc<dyn Fn(&T) -> K> = Rc::new(key);
        let row: RowFn<T> = Rc::new(row);
        list.adapter = Some(Box::new(move |parts, options| {
            mount(parts, options, items, None, key, row)
        }));
        list
    }

    /// A list of a [`RowStore`]: each edit of the store costs what it
    /// changed (with `.build_rows(BuildRows::Visible)`). Keys must be
    /// unique, as for [`List::from_items`].
    pub fn from_store<T: Clone + 'static>(
        store: &RowStore<T>,
        key: impl Fn(&T) -> K + 'static,
        row: impl Fn(&T) -> ListRow + 'static,
    ) -> List<K, T> {
        let mut list = List::<K, T>::bare(Bound::Value(Vec::new()));
        let read = store.clone();
        let items: Rc<dyn Fn() -> Vec<T>> = Rc::new(move || {
            read.track();
            read.with(|rows| rows.to_vec())
        });
        list.store = Some(store.model());
        let store = store.clone();
        let key: Rc<dyn Fn(&T) -> K> = Rc::new(key);
        let row: RowFn<T> = Rc::new(row);
        list.adapter = Some(Box::new(move |parts, options| {
            mount(parts, options, items, Some(store), key, row)
        }));
        list
    }
}

impl<K: Eq + Hash + Clone + 'static, T: 'static> List<K, T> {
    fn bare(items: Bound<Vec<ListItem<K>>>) -> Self {
        Self {
            props: ListProps {
                label: None,
                items,
                selection: Selection::None,
                style: ListStyle::Plain,
                sizing: ListSizing::Fill,
                gap: None,
                build_rows: None,
                focus_ring: FocusRingVisibility::Platform,
            },
            on_activate: None,
            context_menu: None,
            empty: None,
            accessory: None,
            adapter: None,
            rows: RowOptions::default(),
            selection_shown: None,
            invoke: None,
            activates: None,
            store: None,
            part_of: None,
        }
    }

    /// The list shows the collection `of` a table or a sidebar, whose key it
    /// goes by.
    pub(crate) fn part_of(mut self, of: Option<Collection>) -> Self {
        self.part_of = of;
        self
    }

    /// Which rows the list builds. Without it a list builds every row, as
    /// [`BuildRows::All`] does, and warns in debug builds once it holds
    /// more than 500. [`BuildRows::Visible`] builds only the rows on
    /// screen and a few around them, so a list of a million rows costs
    /// what a screenful does; state kept inside a row is then dropped
    /// when the row scrolls far away (keep it outside the row).
    pub fn build_rows(mut self, build: BuildRows) -> Self {
        self.props.build_rows = Some(build);
        self
    }

    /// Whether each row is enabled, and its text for type-to-select,
    /// Select All and search, for rows nobody has built: cheap, so these
    /// need not build every row. It wins over [`ListRow::disabled`] and
    /// the title, and a built row is drawn disabled by it too. Without it,
    /// the row closure runs for each row asked about.
    pub fn row_info(mut self, info: impl for<'a> Fn(&'a T) -> RowInfo<'a> + 'static) -> Self {
        self.rows.row_info = Some(Rc::new(info));
        self
    }

    /// Rows kept built beyond the viewport ([`BuildRows::Visible`] only).
    pub fn overscan(mut self, overscan: Overscan) -> Self {
        self.rows.overscan = Some(overscan);
        self
    }

    /// How tall rows are.
    pub fn row_height(mut self, height: RowHeight) -> Self {
        self.rows.row_height = height;
        self
    }

    /// What activates a row with the pointer: a double click by default.
    pub fn activation(mut self, activation: Activation) -> Self {
        self.rows.activation = activation;
        self
    }

    /// How rows are told apart: none by default on a list.
    pub fn separators(mut self, separators: Separators) -> Self {
        self.rows.separators = separators;
        self
    }

    /// What stays in place after a sort or a filter
    /// ([`BuildRows::Visible`] only).
    pub fn after_reorder(mut self, after: AfterReorder) -> Self {
        self.rows.after_reorder = Some(after);
        self
    }

    /// What rows added above the viewport do ([`BuildRows::Visible`]
    /// only).
    pub fn insertion(mut self, insertion: Insertion) -> Self {
        self.rows.insertion = Some(insertion);
        self
    }

    /// Type-to-select (on by default).
    pub fn type_select(mut self, on: bool) -> Self {
        self.rows.type_select = on;
        self
    }

    /// Scroll the list from code and read the rows in view.
    pub fn handle(mut self, handle: &RowsHandle<K>) -> Self {
        self.rows.handle = Some(handle.clone());
        self
    }

    /// Make each row a button for `f`, as a destination entry is: a click,
    /// the row's default accessibility action (UIA's Invoke, through the
    /// clickable row) and Enter or Space while the list has the focus call
    /// it, selected or not (review r1 #5: the Settings entry had lost
    /// them when it became a pane row).
    pub(crate) fn invoke(mut self, f: impl Fn() + 'static) -> Self {
        self.invoke = Some(Rc::new(f));
        self
    }

    /// Whether [`List::on_activate`] does anything now, read reactively: a
    /// client's list always has the handler, and offers assistive technology
    /// no press while the client does not listen. Without this it always
    /// does.
    pub(crate) fn activates_while(mut self, f: Rc<dyn Fn() -> bool>) -> Self {
        self.activates = Some(f);
        self
    }

    /// Draw the selection only while `shown` is true (see
    /// [`List::selection_shown`]).
    pub(crate) fn selection_shown(mut self, shown: impl Fn() -> bool + 'static) -> Self {
        self.selection_shown = Some(Rc::new(shown));
        self
    }

    /// How rows are drawn (see [`ListStyle`]).
    pub fn style(mut self, style: ListStyle) -> Self {
        self.props.style = style;
        self
    }

    /// How tall the list is (see [`ListSizing`]). A list in a [`Page`]
    /// fills the height left over by default; a short list wants
    /// `FitContent` or `MaxVisibleRows`.
    ///
    /// [`Page`]: crate::components::layout::Page
    pub fn sizing(mut self, sizing: ListSizing) -> Self {
        self.props.sizing = sizing;
        self
    }

    /// Whether the list has a focus ring while it has the keyboard focus,
    /// round itself or the row that shows the focus: as the platform has it
    /// unless said ([`FocusRingVisibility`]). Without one ([`FocusRingVisibility::Hidden`]) show
    /// in another way where the focus is.
    ///
    /// Nothing on iPad, nor in a list of [`BuildRows::Visible`], which is the
    /// platform's own table and has the ring that one has.
    pub fn focus_ring(mut self, ring: FocusRingVisibility) -> Self {
        self.props.focus_ring = ring;
        self
    }

    /// Space between rows: a [`Space`] or points.
    pub fn gap(mut self, gap: impl Into<Length>) -> Self {
        self.props.gap = Some(gap.into());
        self
    }

    /// Another name for [`gap`](Self::gap).
    pub fn spacing(self, spacing: impl Into<Length>) -> Self {
        self.gap(spacing)
    }

    /// The accessible name of the list.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.props.label = Some(label.into());
        self
    }

    /// Single selection, read from and written to `selection`.
    pub fn selection(mut self, selection: Signal<Option<K>>) -> Self {
        self.props.selection = Selection::Single(selection);
        self
    }

    /// Multiple selection, read from and written to `selection` (kept in
    /// list order).
    pub fn multi_selection(mut self, selection: Signal<Vec<K>>) -> Self {
        self.props.selection = Selection::Multiple(selection);
        self
    }

    /// Called with the rows to act on when the user presses Return in the
    /// list or double-clicks a row: on Return the selection, or, in a list
    /// that does not select, the row last clicked; on a double click the row
    /// clicked, as the second click is released on it. Let go elsewhere, or
    /// with the row gone, it activates nothing. Keys in the selection that
    /// are not in the list (yet) are never passed.
    pub fn on_activate(mut self, f: impl Fn(Vec<K>) + 'static) -> Self {
        self.on_activate = Some(Rc::new(f));
        self
    }

    /// A context menu for rows. `menu` is called when the user asks for
    /// one, with the keys it acts on, in list order:
    ///
    /// - on a selected row: every selected row;
    /// - on a row outside the selection: that row, which becomes the
    ///   selection (in a list that selects);
    /// - on the list itself (the Menu key, or a click below the rows): the
    ///   selection, possibly empty.
    ///
    /// Only rows in the list are passed: selected keys whose rows have not
    /// arrived (a selection restored before its items load) stay selected
    /// but are not acted on. Return an empty menu to show none.
    ///
    /// The menu closes when one of those rows goes or is disabled. `menu`
    /// runs again, for the same rows, when a rebuild around the list takes
    /// over an open menu, at most once in a batch: let it only build the
    /// menu. The open one goes on, with the new handlers, if it reads the
    /// same and the list is certainly of the same collection: the same store
    /// or signal, or the same key of the list's own (`.key(..)`). Give a
    /// list that switches its source a key for each: a closure that reads
    /// another array now, or a store emptied and filled with other rows,
    /// looks like an edit. A choice made just before one of the rows went or
    /// was disabled runs nothing.
    pub fn context_menu(mut self, menu: impl Fn(Vec<K>) -> Menu + 'static) -> Self {
        self.context_menu = Some(Rc::new(menu));
        self
    }

    /// What to show while there are no items, typically an
    /// [`EmptyState`](super::EmptyState).
    pub fn empty<V: Into<View>>(mut self, empty: impl Fn() -> V + 'static) -> Self {
        self.empty = Some(slot::slot(empty));
        self
    }

    /// A trailing view for the data row with each key ([`List::from_items`];
    /// a [`List::new`] row sets its own with [`ListRow::accessory`]).
    pub fn accessory(mut self, accessory: impl Fn(&K) -> Option<View> + 'static) -> Self {
        self.accessory = Some(Rc::new(accessory));
        self
    }
}

/// Where a [`ListRow`]'s subtitle goes for assistive technology, so it
/// is read with the row ([`ListRow::subtitle_accessibility`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
pub enum SubtitleAccessibility {
    /// The platform's way, which reads it right after the title: in the
    /// name on macOS and Windows, as VoiceOver reads a table row's texts
    /// and Narrator a list item's; the description on Linux, as
    /// libadwaita's action rows give their subtitle, which Orca reads
    /// after the name.
    #[default]
    Auto,
    /// After the title in the accessible name, `"Title, subtitle"`.
    Name,
    /// The accessible description (`AccessibilityHelp`): AT-SPI's
    /// description, UI Automation's help text, a VoiceOver hint (which
    /// VoiceOver reads after a pause, or only on request).
    Description,
    /// Not exposed: the title alone is the row's name.
    Hidden,
}

impl SubtitleAccessibility {
    /// [`Auto`](Self::Auto) resolved for `platform`.
    pub fn resolve(self, platform: crate::theme::Platform) -> Self {
        match self {
            Self::Auto if platform == crate::theme::Platform::Linux => Self::Description,
            Self::Auto => Self::Name,
            other => other,
        }
    }
}

/// The props of a [`ListRow`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct ListRowProps {
    /// The row's title, and its accessible name.
    pub title: String,
    /// A second line in the secondary colour, read with the row as
    /// [`subtitle_accessibility`](Self::subtitle_accessibility) says.
    pub subtitle: Option<String>,
    /// Where the subtitle goes for assistive technology: by default the
    /// platform's way of reading it with the title.
    pub subtitle_accessibility: SubtitleAccessibility,
    /// The most lines the title shows; what does not fit is cut with an
    /// ellipsis. One by default, `0` for every line.
    pub title_lines: u32,
    /// The most lines the subtitle shows, as
    /// [`title_lines`](Self::title_lines).
    pub subtitle_lines: u32,
    /// The icon at the leading edge, at the row icon size.
    pub icon: Option<RowIcon>,
    /// Whether the row is shown but unavailable: dimmed, never selected
    /// (by a click, the keyboard, type-to-select or Select All), skipped
    /// by the arrow keys, never activated, and reported disabled to
    /// assistive technology.
    pub disabled: bool,
    /// A stable identifier for UI tests on the row. Never read aloud.
    pub test_id: Option<String>,
    /// A short text at the trailing edge (a count, a date), in the
    /// subtitle's colour in every state: secondary at rest, the selection's
    /// text on a selected row, so it reads on the selection fill (high
    /// contrast's system Highlight included). Read on its own after the
    /// row, as an accessory is.
    pub detail: Option<String>,
    /// Whether the title is only the row's name, and not drawn (a composed
    /// table's row whose first cell is a view).
    pub(crate) title_hidden: bool,
}

impl Default for ListRowProps {
    fn default() -> Self {
        Self {
            title: String::new(),
            subtitle: None,
            subtitle_accessibility: SubtitleAccessibility::Auto,
            title_lines: 1,
            subtitle_lines: 1,
            icon: None,
            disabled: false,
            test_id: None,
            detail: None,
            title_hidden: false,
        }
    }
}

impl ListRowProps {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// Where the subtitle goes for assistive technology (see
    /// [`SubtitleAccessibility`]).
    pub fn subtitle_accessibility(mut self, place: SubtitleAccessibility) -> Self {
        self.subtitle_accessibility = place;
        self
    }

    /// Show up to `lines` lines of the title, `0` for all of them (see
    /// [`ListRowProps::title_lines`]).
    pub fn title_lines(mut self, lines: u32) -> Self {
        self.title_lines = lines;
        self
    }

    /// Show up to `lines` lines of the subtitle, `0` for all of them (see
    /// [`ListRowProps::title_lines`]).
    pub fn subtitle_lines(mut self, lines: u32) -> Self {
        self.subtitle_lines = lines;
        self
    }

    /// The leading icon: a semantic [`Icon`], or its name (`"play"`; see
    /// [`RowIcon`]).
    pub fn icon(mut self, icon: impl Into<RowIcon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Show the row as unavailable (see [`ListRowProps::disabled`]).
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// A stable identifier for UI tests on the row.
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }

    /// A platform symbol as the leading icon: the escape hatch for a symbol
    /// the semantic set lacks (an SF Symbol name on macOS).
    pub fn symbol(mut self, name: impl Into<String>) -> Self {
        self.icon = Some(RowIcon::Symbol(name.into()));
        self
    }

    /// A short trailing text that follows the selection (see
    /// [`ListRowProps::detail`]).
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// A list row's icon. Every kind is drawn at the row icon size
/// ([`LayoutMetrics::row_icon_size`](crate::theme::LayoutMetrics)),
/// whatever the image's own size.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum RowIcon {
    /// A semantic icon: the platform's own symbol where the backend has
    /// [`Capabilities::icons`](crate::Capabilities::icons), the bundled
    /// drawing otherwise.
    Icon(Icon),
    /// A platform symbol name (an SF Symbol on macOS), for backends with
    /// [`Capabilities::symbol_images`](crate::Capabilities::symbol_images);
    /// elsewhere the bundled fallback drawing, with a warning.
    Symbol(String),
}

impl From<Icon> for RowIcon {
    fn from(icon: Icon) -> Self {
        RowIcon::Icon(icon)
    }
}

impl From<&str> for RowIcon {
    /// A semantic icon by its name ([`Icon::name`]). An unknown name warns
    /// (in debug builds) and draws the bundled fallback; use
    /// [`ListRow::symbol`] for a platform symbol name.
    fn from(name: &str) -> Self {
        match Icon::from_name(name) {
            Some(icon) => RowIcon::Icon(icon),
            None => {
                if cfg!(debug_assertions) {
                    eprintln!(
                        "aluminium: {name:?} is not a semantic icon name; the row draws the \
                         fallback icon (use `ListRow::symbol` for a platform symbol)"
                    );
                }
                RowIcon::Icon(FALLBACK_ICON)
            }
        }
    }
}

impl From<String> for RowIcon {
    fn from(name: String) -> Self {
        RowIcon::from(name.as_str())
    }
}

/// The icon a row draws for a name it cannot show.
pub const FALLBACK_ICON: Icon = Icon::File;

/// A row icon's side as a multiple of the body text size, which rows used
/// before [`LayoutMetrics::row_icon_size`](crate::theme::LayoutMetrics)
/// named it.
#[deprecated(note = "rows draw icons at `LayoutMetrics::row_icon_size`")]
pub const ROW_ICON_SCALE: f32 = 16.0 / 13.0; // kept for compatibility: no token, deprecated

/// A row's icon at `size`, tinted with the row's title colour.
fn row_icon(
    icon: &RowIcon,
    size: f32,
    look: Memo<RowLook>,
    row_state: &Rc<dyn Fn() -> ControlState>,
) -> View {
    let caps =
        crate::runtime::with_current_host(|host, _, _| host.capabilities()).unwrap_or_default();
    let native = |prop: Prop| -> View {
        let mut image = Image::symbol(String::new()).width(size).height(size);
        let el = image.el_mut();
        el.props.retain(|p| !matches!(p, Prop::Symbol(_)));
        el.style.flex_shrink = 0.0;
        el.push_static_prop(prop);
        row_prop(
            image,
            Prop::ImageTint(style::CLEAR.into()),
            look,
            row_state,
            |p| Prop::ImageTint(p.title),
        )
        .a11y_hidden(true)
        .into()
    };
    // The bundled set's icon (the drawing where the backend has no
    // `icons`; its icon otherwise, a GTK row's fallback for a symbol) in
    // the theme's secondary colour. Under a kit that marks the selection
    // with an indicator (Fluent's pill), a drawing is stroked in the row's
    // title colour instead, as a native icon is tinted, so it reads on a
    // selected row's fill (R5-W10); other kits keep the secondary colour
    // (review r1 #6: GTK's fallback had lost the theme's colour).
    let follows_row = untrack(|| look.with(|l| l.indicator.is_some()));
    let drawn = |icon: Icon| -> View {
        // A row that follows the title takes the drawing's stroke as a
        // template, so it is built static (a token colour makes the stroke
        // dynamic and there would be none to take: the regression run
        // 50301968422 showed); the colour is replaced below.
        let color: crate::theme::Color = if follows_row {
            crate::protocol::SystemColor::SecondaryLabel.into()
        } else {
            ColorToken::SecondaryLabel.into()
        };
        let mut view: View = crate::view::icon(icon).size(size).color(color).into();
        if !follows_row {
            return view;
        }
        if let crate::view::ViewNode::Element(el) = &mut view.node {
            let stroke = el.props.iter().find_map(|p| match p {
                Prop::Stroke(Some(s)) => Some(*s),
                _ => None,
            });
            debug_assert!(
                stroke.is_some() || el.kind != crate::view::ElementKind::Shape,
                "a drawn row icon has a static stroke to follow the row with"
            );
            if let Some(stroke) = stroke {
                let row_state = row_state.clone();
                el.push_dyn_prop(
                    Prop::Stroke(None),
                    Rc::new(move || {
                        let color = look.with(|l| l.paint(row_state()).title);
                        Prop::Stroke(Some(crate::protocol::Stroke { color, ..stroke }))
                    }),
                );
            }
        }
        view
    };
    match icon {
        RowIcon::Icon(i) if caps.icons => native(Prop::Icon(Some(*i))),
        RowIcon::Icon(i) => drawn(*i),
        RowIcon::Symbol(name)
            if crate::view::chrome::supports(
                |c| c.symbol_images,
                "symbol_images",
                "a row's symbol",
            ) =>
        {
            native(Prop::Symbol(name.clone()))
        }
        RowIcon::Symbol(_) => drawn(FALLBACK_ICON),
    }
}

/// One row of a [`List`]: an optional icon, a title, an optional subtitle,
/// and an optional trailing accessory (a checkbox, a badge, a button).
///
/// The accessory is always whole: the texts take the width it leaves. Each
/// is one line, cut with an ellipsis, unless
/// [`title_lines`](Self::title_lines) or
/// [`subtitle_lines`](Self::subtitle_lines) gives it more.
pub struct ListRow {
    /// The row's props.
    pub props: ListRowProps,
    /// The `accessory` slot, at the trailing edge.
    pub accessory: Option<View>,
}

impl ListRow {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            props: ListRowProps {
                title: title.into(),
                ..ListRowProps::default()
            },
            accessory: None,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.props.subtitle = Some(subtitle.into());
        self
    }

    /// Where the subtitle goes for assistive technology: by default
    /// ([`SubtitleAccessibility::Auto`]) the platform's way of reading it
    /// with the title, in the name on macOS and Windows and the
    /// description on Linux.
    pub fn subtitle_accessibility(mut self, place: SubtitleAccessibility) -> Self {
        self.props.subtitle_accessibility = place;
        self
    }

    /// Show up to `lines` lines of the title and cut the rest with an
    /// ellipsis: one by default, `0` for every line. The row grows to fit.
    pub fn title_lines(mut self, lines: u32) -> Self {
        self.props.title_lines = lines;
        self
    }

    /// Show up to `lines` lines of the subtitle and cut the rest with an
    /// ellipsis: one by default, `0` for every line. The row grows to fit.
    pub fn subtitle_lines(mut self, lines: u32) -> Self {
        self.props.subtitle_lines = lines;
        self
    }

    /// The leading icon (see [`ListRowProps::icon`]).
    pub fn icon(mut self, icon: impl Into<RowIcon>) -> Self {
        self.props.icon = Some(icon.into());
        self
    }

    /// A platform symbol as the leading icon (see [`ListRowProps::symbol`]).
    pub fn symbol(mut self, name: impl Into<String>) -> Self {
        self.props.icon = Some(RowIcon::Symbol(name.into()));
        self
    }

    /// A short trailing text that follows the selection, before any
    /// accessory (see [`ListRowProps::detail`]). Prefer it to a
    /// secondary-coloured text accessory, which does not read on a
    /// selected row under high contrast.
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.props.detail = Some(detail.into());
        self
    }

    /// A view at the trailing edge. It stays accessible on its own.
    pub fn accessory(mut self, accessory: impl Into<View>) -> Self {
        self.accessory = Some(accessory.into());
        self
    }

    /// Show the row as unavailable (see [`ListRowProps::disabled`]).
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.props.disabled = disabled;
        self
    }

    /// A stable identifier for UI tests on the row.
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.props.test_id = Some(id.into());
        self
    }
}

// ---------------------------------------------------------------------------
// Behaviour

/// A list's live state, shared by its rows' handlers.
struct State<K: 'static> {
    /// The keys in list order.
    keys: Memo<Vec<K>>,
    /// The selected keys, for membership tests.
    selected: Memo<HashSet<K>>,
    selection: Selection<K>,
    /// Where a Shift-extended range starts.
    anchor: Signal<Option<K>>,
    /// The row the keyboard moves from.
    cursor: Signal<Option<K>>,
    /// The row last pressed, while it is in the list. A double click is two
    /// presses of one row. The list does not hear of a press on blank space,
    /// so a row pressed before that one stays remembered.
    pressed: RefCell<Option<Pressed<K>>>,
    /// Whether the list has keyboard focus.
    focused: Signal<bool>,
    /// Whether `focused` has been read from the bound widget once: a list
    /// rebuilt in place keeps a widget that may already have focus.
    focus_synced: Cell<bool>,
    /// Whether what a previous build left (see [`Memory`]) is too old to
    /// adopt: this build started with no rows.
    memory_expired: Cell<bool>,
    focus: FocusHandle,
    /// Each drawn row's handle, so a keyboard move can scroll its row into
    /// view.
    rows: RefCell<HashMap<K, FocusHandle>>,
    /// Each drawn row's title, for type-to-select.
    titles: RefCell<HashMap<K, String>>,
    /// The drawn rows that are disabled: never selected nor activated.
    disabled: RefCell<HashSet<K>>,
    /// Counts the rows that became disabled.
    more_disabled: Signal<usize>,
    /// What has been typed to select a row, until a pause clears it.
    typeahead: Rc<RefCell<String>>,
    typeahead_timer: RefCell<Option<crate::timer::IntervalHandle>>,
    on_activate: Option<Rc<dyn Fn(Vec<K>)>>,
    /// Whether a context click on an unselected row selects it: not in a
    /// sidebar, whose selection is the window's destination (a source
    /// list's context click outlines the row and leaves the selection).
    context_selects: bool,
    /// The primary modifier of the backend's platform, which the events
    /// carry (Command on macOS, Control elsewhere).
    primary: Modifiers,
    /// [`List::selection_shown`]: while it is false, choosing the selected
    /// row sets the selection again, since the row shows as unselected.
    selection_shown: Option<Rc<dyn Fn() -> bool>>,
    /// [`List::invoke`].
    invoke: Option<Rc<dyn Fn()>>,
    /// [`List::activates_while`].
    activates: Option<Rc<dyn Fn() -> bool>>,
    /// The click that activates ([`List::activation`]).
    activation: RowActivation,
    /// [`List::type_select`].
    type_select: bool,
}

/// How long a pause in typing ends a type-to-select search, in
/// milliseconds: AppKit's and the Win32 list view's typeahead both reset
/// after about a second.
pub const TYPEAHEAD_TIMEOUT_MS: u64 = 1000;

impl<K: Eq + Hash + Clone + 'static> State<K> {
    fn mode(&self) -> SelectionMode {
        self.selection.mode()
    }

    /// Whether `key` is selected, for drawing. Tracked, through the memo.
    fn is_selected(&self, key: &K) -> bool {
        self.selected.with(|s| s.contains(key))
    }

    /// The selection as it is now, in list order. Untracked, and read from
    /// the signal rather than the memo, which only catches up after the
    /// event: a double click's second press must see what its first
    /// selected.
    fn selected_keys(&self) -> Vec<K> {
        untrack(|| {
            let current: Vec<K> = match self.selection {
                Selection::None => Vec::new(),
                Selection::Single(sig) => sig.get().into_iter().collect(),
                Selection::Multiple(sig) => sig.get(),
            };
            let mut ordered: Vec<(Option<usize>, K)> = current
                .into_iter()
                .map(|k| (self.index_of(&k), k))
                .collect();
            // Keys not in the list (yet) go last, in their own order.
            ordered.sort_by_key(|(index, _)| index.unwrap_or(usize::MAX));
            ordered.into_iter().map(|(_, k)| k).collect()
        })
    }

    /// The selected keys whose rows are in the list, in list order: what
    /// actions act on.
    fn targets(&self) -> Vec<K> {
        let mut keys = self.enabled_only(self.selected_keys());
        keys.retain(|k| self.index_of(k).is_some());
        keys
    }

    /// Whether `key` is selected now (see [`State::selected_keys`]).
    fn is_selected_now(&self, key: &K) -> bool {
        untrack(|| match self.selection {
            Selection::None => false,
            Selection::Single(sig) => sig.with(|s| s.as_ref() == Some(key)),
            Selection::Multiple(sig) => sig.with(|v| v.contains(key)),
        })
    }

    /// Whether the row `key` is disabled.
    fn is_disabled(&self, key: &K) -> bool {
        self.disabled.borrow().contains(key)
    }

    /// Whether `rows` are all there, and none is disabled. Tracked.
    fn may_act_on(&self, rows: &[K]) -> bool {
        self.more_disabled.get();
        let there = self.keys.with(|keys| {
            let keys: HashSet<&K> = keys.iter().collect();
            rows.iter().all(|key| keys.contains(key))
        });
        there && !rows.iter().any(|key| self.is_disabled(key))
    }

    /// `keys` without the disabled rows.
    fn enabled_only(&self, mut keys: Vec<K>) -> Vec<K> {
        let disabled = self.disabled.borrow();
        if !disabled.is_empty() {
            keys.retain(|k| !disabled.contains(k));
        }
        keys
    }

    /// The nearest enabled row from index `from`, stepping by `step`
    /// (`1` down, `-1` up) and stopping at the list's ends; `from` itself
    /// if it is enabled.
    fn enabled_from(&self, from: usize, step: isize) -> Option<usize> {
        untrack(|| {
            self.keys.with(|keys| {
                let mut i = from;
                loop {
                    let key = keys.get(i)?;
                    if !self.is_disabled(key) {
                        return Some(i);
                    }
                    i = i.checked_add_signed(step)?;
                }
            })
        })
    }

    fn index_of(&self, key: &K) -> Option<usize> {
        untrack(|| self.keys.with(|keys| keys.iter().position(|k| k == key)))
    }

    /// Replace the selection with `keys` (in list order), leaving out
    /// disabled rows.
    fn select(&self, keys: Vec<K>) {
        let keys = self.enabled_only(keys);
        let hidden = untrack(|| self.selection_shown.as_ref().is_some_and(|shown| !shown()));
        match self.selection {
            Selection::None => {}
            Selection::Single(sig) => {
                let next = keys.into_iter().next_back();
                if hidden || untrack(|| sig.get()) != next {
                    sig.set(next);
                }
            }
            Selection::Multiple(sig) => {
                if hidden || untrack(|| sig.with(|cur| *cur != keys)) {
                    sig.set(keys);
                }
            }
        }
    }

    /// The keys from index `a` to index `b`, inclusive, in list order.
    fn range(&self, a: usize, b: usize) -> Vec<K> {
        let (lo, hi) = (a.min(b), a.max(b));
        untrack(|| self.keys.with(|keys| keys[lo..=hi].to_vec()))
    }

    /// Select `key` alone and make it the anchor and the cursor.
    fn select_only(&self, key: &K) {
        self.select(vec![key.clone()]);
        self.anchor.set(Some(key.clone()));
        self.cursor.set(Some(key.clone()));
    }

    /// Select `key` as well as the others, or no longer, and make it the
    /// anchor and the cursor.
    fn toggle(&self, key: &K) {
        let mut keys = self.selected_keys();
        if let Some(at) = keys.iter().position(|k| k == key) {
            keys.remove(at);
        } else {
            let index = self.index_of(key);
            keys.push(key.clone());
            // Back into list order.
            keys.sort_by_key(|k| self.index_of(k).or(index));
        }
        self.select(keys);
        self.anchor.set(Some(key.clone()));
        self.cursor.set(Some(key.clone()));
    }

    /// What assistive technology may do with a row, as with one of a native
    /// table: press it while a press activates, and select it as the list
    /// selects. A list of buttons ([`List::invoke`]) has their press alone.
    /// Tracked.
    fn assistive_actions(&self) -> AccessibilityActions {
        if self.invoke.is_some() {
            return AccessibilityActions::NONE;
        }
        let activates =
            self.on_activate.is_some() && self.activates.as_ref().is_none_or(|now| now());
        let press = match activates {
            true => AccessibilityActions::PRESS,
            false => AccessibilityActions::NONE,
        };
        press
            | match self.mode() {
                SelectionMode::None => AccessibilityActions::NONE,
                SelectionMode::Single => AccessibilityActions::SELECT,
                SelectionMode::Multiple => {
                    AccessibilityActions::SELECT | AccessibilityActions::EXTEND
                }
            }
    }

    /// Assistive technology asked for `action` on the row `key`, which offers
    /// it now: it is there and enabled, or the core would not have handed
    /// this on. Selecting leaves the keyboard focus where it is, as in a
    /// native table; a press is a click that activates, focus included: like
    /// that it does nothing before the list has the focus, and what loses it
    /// was heard.
    fn assist(&self, key: &K, action: AccessibilityAction, row: WidgetId) {
        match action {
            AccessibilityAction::Press => {
                if !crate::runtime::press_after_focus(row, &self.focus) {
                    self.assistive_press(key);
                }
            }
            AccessibilityAction::Select => self.select_only(key),
            AccessibilityAction::AddToSelection if !self.is_selected_now(key) => self.toggle(key),
            AccessibilityAction::RemoveFromSelection if self.is_selected_now(key) => {
                self.toggle(key)
            }
            _ => {}
        }
    }

    fn assistive_press(&self, key: &K) {
        match self.mode() {
            SelectionMode::None => self.cursor.set(Some(key.clone())),
            _ => self.select_only(key),
        }
        self.activate(vec![key.clone()]);
    }

    /// The press before is over, or was taken away with no release: it is no
    /// click any more.
    fn end_press(&self) {
        if let Some(pressed) = self.pressed.borrow_mut().as_mut() {
            pressed.activates = false;
        }
    }

    /// The press on the row `key` ended, `on_it` or elsewhere. Only here
    /// does a click activate its row, as in a native table (`rows::click`).
    fn release(&self, key: &K, on_it: bool) {
        let pressed = self.pressed.borrow().clone();
        self.end_press();
        let Some(pressed) = pressed.filter(|p| p.activates) else {
            return;
        };
        // The row's widget may be another row's by now.
        if click::ends_click(Some(&pressed.key), on_it.then_some(key)) {
            self.activate(self.enabled_only(vec![pressed.key]));
        }
    }

    /// A primary-button press on the row `key`.
    fn press(&self, key: &K, modifiers: Modifiers, clicks: u32) {
        // On macOS a Control-click is the context-menu click, which the
        // platform reports separately; elsewhere Control is the primary
        // modifier and toggles.
        if self.primary != Modifiers::CONTROL && modifiers.contains(Modifiers::CONTROL) {
            return;
        }
        // The platform counts presses by place and time. The first one may
        // have been on blank space, or its handlers may have brought another
        // row there: this one is pressed once.
        let disabled = self.is_disabled(key);
        let before = self.pressed.borrow_mut().take();
        let count = click::count_on_row(before.is_some_and(|p| p.key == *key), clicks);
        self.pressed.replace(Some(Pressed {
            key: key.clone(),
            activates: !disabled && click::activates(self.activation, modifiers, count),
        }));
        // The list takes focus, as a native table does (W6-C), but a
        // disabled row takes no click.
        self.focus.focus();
        if disabled {
            return;
        }
        match self.mode() {
            SelectionMode::Multiple if modifiers.contains(self.primary) => {
                self.toggle(key);
            }
            SelectionMode::Multiple if modifiers.contains(Modifiers::SHIFT) => {
                let anchor = untrack(|| self.anchor.get()).and_then(|a| self.index_of(&a));
                match (anchor, self.index_of(key)) {
                    (Some(a), Some(b)) => {
                        self.select(self.range(a, b));
                        self.cursor.set(Some(key.clone()));
                    }
                    _ => self.select_only(key),
                }
            }
            SelectionMode::None => self.cursor.set(Some(key.clone())),
            _ => self.select_only(key),
        }
    }

    /// Activate `targets`. Returns whether anything was activated.
    fn activate(&self, targets: Vec<K>) -> bool {
        match (&self.on_activate, targets.is_empty()) {
            (Some(f), false) => {
                f(targets);
                true
            }
            _ => false,
        }
    }

    /// The row the keyboard moves from: the row last clicked or moved to,
    /// while it is still selected; otherwise the last selected row in the
    /// list (the bound selection may have changed since).
    fn keyboard_origin(&self, selected: &[K]) -> Option<usize> {
        untrack(|| self.cursor.get())
            .filter(|c| selected.contains(c))
            .or_else(|| selected.last().cloned())
            .and_then(|k| self.index_of(&k))
    }

    /// A key pressed while the list has focus. Returns whether the list
    /// handled it, so the key goes no further: Return only when it
    /// activated rows (otherwise the window's default button has it).
    fn key_down(&self, key: Key, modifiers: Modifiers) -> bool {
        if let Some(invoke) = &self.invoke {
            if modifiers.is_empty() && matches!(key, Key::Enter | Key::Character(' ')) {
                invoke();
                return true;
            }
        }
        let count = untrack(|| self.keys.with(Vec::len));
        let mode = self.mode();
        match key {
            Key::Enter if modifiers.is_empty() => {
                let targets = match mode {
                    // A list that does not select activates the row last
                    // clicked.
                    SelectionMode::None => untrack(|| self.cursor.get())
                        .filter(|c| self.index_of(c).is_some() && !self.is_disabled(c))
                        .into_iter()
                        .collect(),
                    _ => self.targets(),
                };
                self.activate(targets)
            }
            Key::Character('a') if modifiers == self.primary => {
                let multiple = mode == SelectionMode::Multiple;
                if multiple {
                    self.select(untrack(|| self.keys.get()));
                }
                multiple
            }
            Key::Character(c)
                if count > 0
                    && self.type_select
                    && mode != SelectionMode::None
                    && !c.is_control()
                    // A space starts nothing (it may be the platform's
                    // Quick Look or activation key); it continues a search.
                    && (c != ' ' || !self.typeahead.borrow().is_empty())
                    && (modifiers.is_empty() || modifiers == Modifiers::SHIFT) =>
            {
                self.type_to_select(c)
            }
            Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::PageUp | Key::PageDown
                if count > 0 && mode != SelectionMode::None =>
            {
                let selected = self.targets();
                let origin = self.keyboard_origin(&selected);
                let last = count - 1;
                let page = self.page_rows();
                let (next, down) = match (key, origin) {
                    (Key::Home, _) => (0, true),
                    (Key::End, _) => (last, false),
                    (Key::ArrowDown, Some(i)) => ((i + 1).min(last), true),
                    (Key::ArrowUp, Some(i)) => (i.saturating_sub(1), false),
                    (Key::PageDown, Some(i)) => ((i + page).min(last), true),
                    (Key::PageUp, Some(i)) => (i.saturating_sub(page), false),
                    (Key::ArrowDown | Key::PageDown, None) => (0, true),
                    _ => (last, false),
                };
                // Past disabled rows the way the key moves, else back the
                // other way (a disabled row at the end); with none
                // enabled, the key does nothing.
                let (on, back) = if down { (1, -1) } else { (-1, 1) };
                let Some(next) = self
                    .enabled_from(next, on)
                    .or_else(|| self.enabled_from(next, back))
                else {
                    return true;
                };
                let next_key = untrack(|| self.keys.with(|k| k[next].clone()));
                let extend = mode == SelectionMode::Multiple && modifiers == Modifiers::SHIFT;
                if extend {
                    // The range runs from the anchor while it is selected,
                    // else from where the keyboard starts.
                    let anchor = untrack(|| self.anchor.get())
                        .filter(|a| selected.contains(a))
                        .and_then(|a| self.index_of(&a))
                        .or(origin)
                        .unwrap_or(next);
                    let anchor_key = untrack(|| self.keys.with(|k| k[anchor].clone()));
                    self.anchor.set(Some(anchor_key));
                    self.select(self.range(anchor, next));
                    self.reveal(&next_key);
                    self.cursor.set(Some(next_key));
                    true
                } else if modifiers.is_empty() {
                    self.select_only(&next_key);
                    self.reveal(&next_key);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// How many rows Page Up and Page Down move: the rows the list shows
    /// at once (at least one).
    fn page_rows(&self) -> usize {
        let frame = |handle: &FocusHandle| {
            handle.widget().and_then(|id| {
                crate::runtime::with_current_host(|host, _, _| host.widget_frame(id)).flatten()
            })
        };
        let Some(list) = frame(&self.focus) else {
            return 1;
        };
        // The pitch between the first two rows (a row and the gap after
        // it), else one row's height.
        let pitch = untrack(|| {
            self.keys
                .with(|k| k.iter().take(2).cloned().collect::<Vec<K>>()) // the first two rows
        })
        .iter()
        .filter_map(|k| self.rows.borrow().get(k).and_then(frame))
        .collect::<Vec<_>>();
        let pitch = match pitch.as_slice() {
            [a, b, ..] => b.y - a.y,
            [a] => a.height,
            [] => 0.0,
        };
        if pitch <= 0.0 {
            return 1;
        }
        // Whole rows only; the cast is in range (a frame's height over a
        // positive pitch, floored and at least one).
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rows = (list.height / pitch).floor().max(1.0) as usize;
        rows
    }

    /// Type-to-select: select the first row from the current one whose
    /// title starts with what has been typed since the last pause
    /// (ignoring case). Repeating one letter steps through the rows that
    /// start with it.
    fn type_to_select(&self, c: char) -> bool {
        let query = {
            let mut typed = self.typeahead.borrow_mut();
            typed.extend(c.to_lowercase());
            typed.clone()
        };
        // A pause ends the search.
        if let Some(timer) = self.typeahead_timer.borrow_mut().take() {
            timer.cancel();
        }
        let typed = Rc::downgrade(&self.typeahead);
        let timer = crate::timer::try_interval(TYPEAHEAD_TIMEOUT_MS, move || {
            if let Some(typed) = typed.upgrade() {
                typed.borrow_mut().clear();
            }
        })
        .ok();
        *self.typeahead_timer.borrow_mut() = timer;

        let keys = untrack(|| self.keys.get());
        let titles = self.titles.borrow();
        let origin = self.keyboard_origin(&self.targets());
        let mut chars = query.chars();
        let first = chars.next();
        let repeated = first.is_some_and(|f| chars.all(|c| c == f)) && query.chars().count() > 1;
        // A growing prefix may still match the current row; a repeated
        // letter moves past it.
        let (search, start) = if repeated {
            (
                first.map(String::from).unwrap_or_default(),
                origin.map_or(0, |i| i + 1),
            )
        } else {
            (query.clone(), origin.unwrap_or(0))
        };
        let matches = |i: &usize| {
            !self.is_disabled(&keys[*i])
                && titles
                    .get(&keys[*i])
                    .is_some_and(|t| t.to_lowercase().starts_with(&search))
        };
        let found = (start..keys.len()).chain(0..start).find(matches);
        drop(titles);
        let Some(i) = found else {
            return true;
        };
        let key = keys[i].clone();
        self.select_only(&key);
        self.reveal(&key);
        true
    }

    /// Scroll the row `key` into view, as the keyboard moves to it.
    fn reveal(&self, key: &K) {
        if let Some(handle) = self.rows.borrow().get(key) {
            handle.scroll_to_visible();
        }
    }

    /// The keys a context click on the row `key` acts on (see
    /// [`List::context_menu`]).
    fn targets_for(&self, key: &K) -> Vec<K> {
        if self.is_disabled(key) {
            return Vec::new();
        }
        if self.is_selected_now(key) {
            return self.targets();
        }
        if self.context_selects && self.mode() != SelectionMode::None {
            self.select_only(key);
        }
        vec![key.clone()]
    }

    /// The state a row is drawn in.
    fn row_state(&self, key: &K) -> ControlState {
        if self.is_disabled(key) {
            return ControlState::Disabled;
        }
        if !self.focus_synced.replace(true) {
            // Rows mount after the list's widget is bound, so this is the
            // first moment its focus, and what an earlier build of the
            // same widget remembered, can be read.
            if self.focus.is_focused() {
                self.focused.set(true);
            }
            self.adopt_memory();
        }
        if !self.is_selected(key) {
            // The keyboard's row in a focused list (the row last clicked
            // or moved to) takes the style's `focused`.
            let cursor = self.focused.get() && self.cursor.with(|c| c.as_ref() == Some(key));
            if cursor {
                ControlState::Focused
            } else {
                ControlState::Rest
            }
        } else if self.focused.get() {
            ControlState::Selected
        } else {
            // A selection in a list without focus: the style's `pressed`.
            ControlState::Pressed
        }
    }

    /// Pick up the cursor, the anchor and the row pressed a previous build
    /// of this list left for its widget (see [`Memory`]).
    fn adopt_memory(&self) {
        // Taken, so the old build's keys are released here whatever
        // happens to them.
        let Some(memory) = self.focus.take_carried() else {
            return;
        };
        if self.memory_expired.get() {
            // The rows changed between the rebuild and this list's first
            // rows (it was rebuilt empty): what was clicked then is no
            // longer what the user sees, so a restored row needs a fresh
            // click.
            return;
        }
        let Ok(memory) = memory.downcast::<Memory<K>>() else {
            return;
        };
        let (cursor, anchor, pressed) = memory.borrow().clone();
        let present = |k: &Option<K>| k.as_ref().is_some_and(|k| self.index_of(k).is_some());
        if present(&cursor) && untrack(|| self.cursor.get()).is_none() {
            self.cursor.set(cursor);
        }
        if present(&anchor) && untrack(|| self.anchor.get()).is_none() {
            self.anchor.set(anchor);
        }
        if present(&pressed.as_ref().map(|p| p.key.clone())) && self.pressed.borrow().is_none() {
            self.pressed.replace(pressed);
        }
    }

    /// Leave the cursor, the anchor and the row pressed for the next build
    /// of this list's widget (see [`Memory`]).
    fn leave_memory(&self) {
        let pressed = self.pressed.borrow().clone();
        let remembered = untrack(|| (self.cursor.get(), self.anchor.get(), pressed));
        let memory: Rc<Memory<K>> = Rc::new(RefCell::new(remembered));
        self.focus.set_carried(memory);
    }

    /// Drop selected keys, the anchor and the cursor when their rows leave
    /// the list. Keys that were never in the list (a selection restored
    /// before its items load) are kept.
    fn prune(&self, gone: &HashSet<K>) {
        self.titles.borrow_mut().retain(|k, _| !gone.contains(k));
        self.disabled.borrow_mut().retain(|k| !gone.contains(k));
        let kept: Vec<K> = untrack(|| match self.selection {
            Selection::Multiple(sig) => sig.get(),
            Selection::Single(sig) => sig.get().into_iter().collect(),
            Selection::None => Vec::new(),
        })
        .into_iter()
        .filter(|k| !gone.contains(k))
        .collect();
        match self.selection {
            Selection::Multiple(sig) => {
                if untrack(|| sig.with(|cur| cur.len() != kept.len())) {
                    sig.set(kept);
                }
            }
            Selection::Single(sig) => {
                if kept.is_empty() && untrack(|| sig.get()).is_some() {
                    sig.set(None);
                }
            }
            Selection::None => {}
        }
        let left = |k: &Option<K>| k.as_ref().is_some_and(|k| gone.contains(k));
        let pressed = self.pressed.borrow().as_ref().map(|p| p.key.clone());
        if left(&pressed) {
            self.pressed.replace(None);
        }
        for slot in [self.anchor, self.cursor] {
            if untrack(|| slot.with(|k| k.as_ref().is_some_and(|k| gone.contains(k)))) {
                slot.set(None);
            }
        }
    }
}

impl<K: Eq + Hash + Clone + 'static> table::HandleTarget<K> for State<K> {
    fn scroll_to(&self, key: &K, _align: crate::protocol::RowAlign) -> bool {
        if self.index_of(key).is_none() {
            return false;
        }
        self.reveal(key);
        true
    }
}

/// What a list remembers for its widget across rebuilds: the row last
/// clicked or moved to (the cursor), the range anchor and the row last
/// pressed. An ancestor
/// rebuilding the list reuses its native widget but makes a new list with
/// new state, so the list leaves these on its focus handle, which hands
/// them to the next handle bound to the same widget
/// ([`FocusHandle::set_carried`]); they are dropped with the widget.
type Memory<K> = RefCell<(Option<K>, Option<K>, Option<Pressed<K>>)>;

/// The row last pressed.
#[derive(Clone)]
struct Pressed<K> {
    key: K,
    /// Whether its release activates the row. Until then: a press is
    /// released once.
    activates: bool,
}

// ---------------------------------------------------------------------------
// Presentation

impl<K: Eq + Hash + Clone + 'static, T: 'static> From<List<K, T>> for View {
    fn from(list: List<K, T>) -> View {
        let List {
            props,
            on_activate,
            context_menu,
            empty,
            accessory,
            adapter,
            rows,
            selection_shown,
            invoke,
            activates,
            store,
            part_of,
        } = list;
        let ListProps {
            label,
            items,
            selection,
            style: list_style,
            sizing,
            gap,
            build_rows,
            focus_ring,
        } = props;
        // The props are the one source of truth (set by `build_rows` or
        // directly).
        let rows = RowOptions { build_rows, ..rows };
        let told = (context_menu.is_some() && part_of.is_none()).then(|| {
            Collection::new(store.or(match &items {
                Bound::Signal(items) => Some(Model::Signal(items.key())),
                Bound::Value(_) => None,
            }))
        });
        let parts = Parts {
            items,
            accessory,
            label,
            style: list_style,
            sizing,
            gap,
            focus_ring,
            selection,
            on_activate,
            context_menu,
            empty,
            selection_shown,
            invoke,
            activates,
            of: part_of.or(told.clone()),
        };
        let adapter = adapter.expect("every list has an adapter");
        scoped_for(told, move || adapter(parts, rows))
    }
}

/// Mount a list: native rows for `BuildRows::Visible` where the backend
/// has them and the sizing allows, else the composed list (§3.3's
/// matrix, with its warnings).
fn mount<T: 'static, K: Eq + Hash + Clone + 'static>(
    parts: Parts<K>,
    options: RowOptions<K, T>,
    items: Rc<dyn Fn() -> Vec<T>>,
    store: Option<RowStore<T>>,
    key: Rc<dyn Fn(&T) -> K>,
    row: RowFn<T>,
) -> View {
    let tables =
        crate::runtime::with_current_host(|host, _, _| host.capabilities().tables).unwrap_or(false);
    let name = table::list_name(&parts.label);
    let visible = options.build_rows == Some(BuildRows::Visible);
    // A sidebar's destination list keeps its composed rows.
    let sidebar_only = parts.invoke.is_some() || parts.selection_shown.is_some();
    let count = {
        let items = items.clone();
        move || memo(move || items().len())
    };
    match options.build_rows {
        None => table::warn_when_long(name.clone(), None, count()),
        Some(BuildRows::Visible) if parts.sizing == ListSizing::FitContent => {
            table::warn(format!(
                "aluminium: {name} asks for `BuildRows::Visible` with \
                 `ListSizing::FitContent`; this size needs every row, so it builds them all. \
                 Use `ListSizing::Fill` or `ListSizing::MaxVisibleRows(n)` to build only the \
                 rows on screen."
            ));
        }
        Some(BuildRows::Visible) if !tables => table::warn_when_long(
            name.clone(),
            Some("this backend has no native table"),
            count(),
        ),
        _ => {}
    }
    if visible && tables && parts.sizing != ListSizing::FitContent && !sidebar_only {
        if parts.focus_ring != FocusRingVisibility::Platform {
            table::warn(format!(
                "aluminium: {name} builds the rows on screen only, so `.focus_ring(..)` does \
                 nothing: it is the platform's own table, with the ring that one has."
            ));
        }
        return native_list(parts, options, items, store, key, row);
    }
    let needs_visible = [
        options.overscan.map(|_| "overscan"),
        options.after_reorder.map(|_| "after_reorder"),
        options.insertion.map(|_| "insertion"),
    ];
    for option in needs_visible.into_iter().flatten() {
        table::warn(format!(
            "aluminium: {name} builds every row, so `.{option}(..)` does nothing; it needs \
             `.build_rows(BuildRows::Visible)`."
        ));
    }
    // `row_info` wins over the row's own disabled state.
    let row: RowFn<T> = match options.row_info.clone() {
        Some(info) => Rc::new(move |item: &T| {
            let mut r = row(item);
            r.props.disabled = !info(item).enabled;
            r
        }),
        None => row,
    };
    mount_composed(parts, options, items, key, row)
}

/// The height a `ListSizing::MaxVisibleRows(rows)` list is at most: its
/// first `rows` rows as tall as each is (a row with a subtitle or more
/// lines is taller than the platform's row height), the gaps between them
/// and the inset at each end. A list with fewer rows is as tall as they
/// are; an empty one keeps room for one row, where its empty state shows.
/// Tracked: an item, the theme or the store changing it recomputes.
///
/// A row's height is the one a native list gives the backend for it
/// ([`table::RowMetrics::height_of`]), which a composed row is laid out
/// at too; only the first `rows` items are read into rows, each in a
/// scope that is thrown away (an accessory in it is never mounted).
fn max_visible_height<T: 'static>(
    rows: u16,
    items: Rc<dyn Fn() -> Vec<T>>,
    store: Option<RowStore<T>>,
    row: RowFn<T>,
    metrics: Rc<dyn Fn() -> table::RowMetrics>,
    spacing: impl Fn() -> (f32, f32) + 'static,
) -> Memo<f32> {
    memo(move || {
        let m = metrics();
        let (between, inset) = spacing();
        let n = usize::from(rows.max(1));
        let height = |item: &T| -> f32 {
            let (scope, h) = crate::reactive::create_scope(|| {
                let props = row(item).props;
                let detail_lines = if props.subtitle.is_some() {
                    props.subtitle_lines.max(1)
                } else {
                    0
                };
                m.height_of(props.title_lines.max(1), detail_lines)
            });
            crate::reactive::dispose_scope(scope);
            h
        };
        let heights: Vec<f32> = match &store {
            Some(store) => {
                store.track();
                store.with(|all| all.iter().take(n).map(height).collect())
            }
            None => items().iter().take(n).map(height).collect(),
        };
        let shown = heights.len().max(1) as f32;
        let rows: f32 = match heights.is_empty() {
            true => m.height,
            false => heights.iter().sum(),
        };
        rows + (shown - 1.0) * between + 2.0 * inset // an inset at each end
    })
}

/// The list's frame at most `height` tall, following it.
fn cap_height(surface: &mut Surface, height: Memo<f32>) {
    let el = surface.el_mut();
    el.style.max_height = crate::style::Dim::Px(height.get_untracked());
    el.style.flex_shrink = 1.0;
    el.interaction.restyle = Some(Rc::new(move |style: &mut crate::style::Style| {
        style.max_height = crate::style::Dim::Px(height.get());
    }));
}

/// The native list: one `Table` of one column, without a header, that
/// builds only the rows in view.
fn native_list<T: 'static, K: Eq + Hash + Clone + 'static>(
    parts: Parts<K>,
    options: RowOptions<K, T>,
    items: Rc<dyn Fn() -> Vec<T>>,
    store: Option<RowStore<T>>,
    key: Rc<dyn Fn(&T) -> K>,
    row: RowFn<T>,
) -> View {
    use crate::protocol::{ColumnId, HostedCell, HostedPlacement, TableSelection};
    let Parts {
        label,
        style: list_style,
        sizing,
        gap,
        selection,
        on_activate,
        activates,
        context_menu,
        empty,
        of,
        ..
    } = parts;
    let theme = use_theme();
    let platform = theme.with(|t| t.idiom.platform);
    let metrics = table::row_metrics(
        move |t| match list_style {
            ListStyle::Sidebar => sidebar_row_height(t),
            _ => t.layout.row_height(ControlSize::Regular),
        },
        options.row_height,
    );
    let platform_kind = crate::runtime::keyboard_platform();
    let content: table::ContentFn<T> = {
        let row = row.clone();
        let info = options.row_info.clone();
        Rc::new(move |item: &T, m: &table::RowMetrics| {
            let ListRow { props, accessory } = row(item);
            let mut cell = crate::protocol::TableCell::text(props.title.clone());
            if let Some(s) = &props.subtitle {
                cell.detail = s.clone();
            }
            cell.text_lines = props.title_lines.clamp(1, 255) as u8; // the wire carries a u8
            cell.detail_lines = props.subtitle_lines.clamp(1, 255) as u8; // the wire carries a u8
            cell.icon = props.icon.as_ref().map(table::table_icon);
            if accessory.is_some() || props.detail.is_some() {
                cell.hosted = Some(HostedCell::new(0, 0.0, 0.0, HostedPlacement::Trailing));
            }
            let enabled = match &info {
                Some(info) => info(item).enabled,
                None => !props.disabled,
            };
            let (label, help) = match (
                &props.subtitle,
                props.subtitle_accessibility.resolve(platform_kind),
            ) {
                (Some(s), SubtitleAccessibility::Name) => {
                    (format!("{}, {s}", props.title), String::new())
                }
                (Some(s), SubtitleAccessibility::Description) => (props.title.clone(), s.clone()),
                _ => (props.title.clone(), String::new()),
            };
            let detail_lines = if props.subtitle.is_some() {
                props.subtitle_lines.max(1)
            } else {
                0
            };
            crate::rows::RowContent {
                height: m.height_of(props.title_lines.max(1), detail_lines),
                cells: vec![cell],
                enabled,
                label,
                help,
                identifier: props.test_id.clone().unwrap_or_default(),
            }
        })
    };
    let hosted: table::HostedFn<T> = {
        let row = row.clone();
        let look = {
            let theme = theme.clone();
            memo(move || RowLook::resolve(&theme, list_style))
        };
        Rc::new(move |item: &T| {
            let ListRow { props, accessory } = row(item);
            if accessory.is_none() && props.detail.is_none() {
                return Vec::new();
            }
            let parts = RefCell::new((accessory, props.detail));
            // Runs in the mounted cell's scope: what it makes follows the
            // row's state, as a composed row's accessory does.
            let build: Rc<dyn Fn() -> View> = Rc::new(move || {
                let state = crate::reactive::use_context::<table::HostedRowState>().map_or_else(
                    || Rc::new(|| ControlState::Rest) as Rc<dyn Fn() -> ControlState>,
                    |s| s.0,
                );
                crate::reactive::provide_context(DrawnState {
                    state: state.clone(),
                    look,
                });
                let (accessory, detail) = parts.take();
                row_trailing(detail, accessory, look, &state, Space::Control)
                    .unwrap_or_else(|| Column::new().into())
            });
            vec![(ColumnId(1), build)]
        })
    };
    let info: Rc<dyn Fn(&T) -> crate::rows::Info> = match options.row_info.clone() {
        Some(f) => Rc::new(move |item: &T| {
            let i = f(item);
            crate::rows::Info {
                enabled: i.enabled,
                search: i.search.into_owned(),
            }
        }),
        // The row closure, in a scope that is thrown away: an accessory in
        // it is never mounted.
        None => {
            let row = row.clone();
            Rc::new(move |item: &T| {
                let (scope, info) = crate::reactive::create_scope(|| {
                    let r = row(item);
                    crate::rows::Info {
                        enabled: !r.props.disabled,
                        search: r.props.title,
                    }
                });
                crate::reactive::dispose_scope(scope);
                info
            })
        }
    };
    let identifier: Rc<dyn Fn(&T) -> String> = {
        let row = row.clone();
        Rc::new(move |item: &T| {
            let (scope, id) = crate::reactive::create_scope(|| row(item).props.test_id);
            crate::reactive::dispose_scope(scope);
            id.unwrap_or_default()
        })
    };
    let mode = selection.mode();
    let activation = options.activation;
    let separators = options.separators;
    let row_gap = gap.map(|g| theme.with(|t| g.resolve(t))).unwrap_or(0.0);
    let model: Rc<dyn Fn() -> crate::protocol::TableModel> = {
        let metrics = metrics.clone();
        let label = label.clone().unwrap_or_default();
        Rc::new(move || {
            let m = metrics();
            let column = table::column_spec(ColumnId(1), &label, 0.0);
            let mut model = crate::protocol::TableModel::new(vec![column], m.height);
            model.semantics = table::semantics(false);
            model.selection = match mode {
                SelectionMode::None => TableSelection::None,
                SelectionMode::Single => TableSelection::Single,
                _ => TableSelection::Multiple,
            };
            model.activation = match activation {
                Activation::SingleClick => crate::protocol::RowActivation::SingleClick,
                _ => crate::protocol::RowActivation::DoubleClick,
            };
            model.style = match list_style {
                ListStyle::Sidebar => crate::protocol::TableStyle::Sidebar,
                ListStyle::Pane => crate::protocol::TableStyle::Pane,
                ListStyle::Plain => crate::protocol::TableStyle::Plain,
            };
            model.separators = table::resolve_separators(separators, false, platform);
            model.row_gap = row_gap;
            model
        })
    };
    let max_height = match sizing {
        ListSizing::MaxVisibleRows(rows) => {
            let theme = theme.clone();
            Some(max_visible_height(
                rows,
                items.clone(),
                store.clone(),
                row.clone(),
                metrics.clone(),
                // The rows' inset in the list's box, as on the composed list.
                move || (row_gap, theme.with(|t| t.space(Space::Xxs))),
            ))
        }
        _ => None,
    };
    let items = match store {
        Some(store) => table::Items::Store(store),
        None => table::Items::Closure(items),
    };
    let table = table::mount_native(table::NativeParts {
        label,
        items,
        key,
        content,
        hosted: Some(hosted),
        info,
        identifier,
        model,
        metrics,
        selection,
        on_activate,
        activates,
        context_menu,
        of,
        empty,
        overscan: options.overscan.unwrap_or_default(),
        build_all: false,
        after_reorder: options.after_reorder.unwrap_or_default(),
        insertion: options.insertion.unwrap_or_default(),
        type_select: options.type_select,
        handle: options.handle,
        on_sort: None,
        on_columns: None,
        order: None,
        max_height: None,
        test_id: None,
        after_rows: None,
        menu_selects: list_style != ListStyle::Sidebar,
        // The rows' inset in the list's box, as on the composed list.
        inset: Some(Space::Xxs),
        look: {
            let theme = theme.clone();
            let platform = table::mounting_platform();
            let own = table::mounting_own_look();
            // In the list's box, which draws the background and border
            // round the table, as round the composed list's rows.
            Rc::new(move || {
                // On macOS and Linux the composed list is the core's own
                // drawing, not NSTableView's or GtkListView's, so a native
                // list draws the same look to look the same (`lists-pair`,
                // W6-G, W6-I), even in the platform's preset.
                let look = if matches!(
                    platform,
                    crate::theme::Platform::MacOS | crate::theme::Platform::Linux
                ) {
                    drawn_table_look(&theme, list_style)
                } else {
                    table_look(&theme, list_style, platform, own)
                };
                look.map(|l| in_box(&theme, l))
            })
        },
        // Its one column fills the table.
        shown_width: None,
    });
    // In the list's box, the rows inset as the composed list's are
    // (`inset`): they fall at the same frames either way.
    let mut surface = Surface::new().min_height(0.0).child(table);
    surface.el_mut().style.fills = Fills::Rest;
    if let Some(h) = max_height {
        cap_height(&mut surface, h);
    }
    paint_list(surface, list_style).into()
}

/// Today's composed list: every row is a subtree of widgets.
fn mount_composed<T: 'static, K: Eq + Hash + Clone + 'static>(
    parts: Parts<K>,
    options: RowOptions<K, T>,
    items: Rc<dyn Fn() -> Vec<T>>,
    key: Rc<dyn Fn(&T) -> K>,
    row: RowFn<T>,
) -> View {
    let Parts {
        label,
        style: list_style,
        sizing,
        gap,
        focus_ring,
        selection,
        on_activate,
        context_menu,
        empty,
        selection_shown,
        invoke,
        activates,
        of,
        ..
    } = parts;
    let context_menu = context_menu.map(|menu| (of.unwrap_or_else(|| Collection::new(None)), menu));
    // What `MaxVisibleRows` sizes from: the first rows, as they are.
    let (items_for_size, row_for_size, row_height) =
        (items.clone(), row.clone(), options.row_height);
    let theme = use_theme();
    let look = {
        let theme = theme.clone();
        memo(move || RowLook::resolve(&theme, list_style))
    };
    // What a row's layout reads: a theme change that only repaints rows
    // leaves it equal, so no row is rebuilt.
    let metrics = memo(move || look.with(RowLook::metrics));
    let keys = {
        let (items, key) = (items.clone(), key.clone());
        memo(move || items().iter().map(|item| key(item)).collect::<Vec<K>>())
    };
    let selected = memo({
        let selection_shown = selection_shown.clone();
        move || -> HashSet<K> {
            if selection_shown.as_ref().is_some_and(|shown| !shown()) {
                return HashSet::new();
            }
            match selection {
                Selection::None => HashSet::new(),
                Selection::Single(sig) => sig.with(|s| s.iter().cloned().collect()),
                Selection::Multiple(sig) => sig.with(|v| v.iter().cloned().collect()),
            }
        }
    });
    let state = Rc::new(State {
        keys,
        selected,
        selection,
        anchor: signal(None),
        cursor: signal(None),
        pressed: RefCell::new(None),
        focused: signal(false),
        focus_synced: Cell::new(false),
        memory_expired: Cell::new(false),
        focus: FocusHandle::default(),
        rows: RefCell::new(HashMap::new()),
        titles: RefCell::new(HashMap::new()),
        disabled: RefCell::new(HashSet::new()),
        more_disabled: signal(0),
        typeahead: Rc::default(),
        typeahead_timer: RefCell::new(None),
        on_activate,
        context_selects: list_style != ListStyle::Sidebar,
        primary: Modifiers::primary_for(crate::runtime::keyboard_platform()),
        selection_shown,
        invoke,
        activates,
        activation: match options.activation {
            Activation::SingleClick => RowActivation::SingleClick,
            _ => RowActivation::DoubleClick,
        },
        type_select: options.type_select,
    });

    {
        let state = state.clone();
        on_cleanup(move || state.leave_memory());
    }
    // A handle sees every row; scrolling to one brings it into view.
    if let Some(handle) = &options.handle {
        let target: Rc<dyn table::HandleTarget<K>> = state.clone();
        handle.attach(Rc::downgrade(&target));
        crate::reactive::on_cleanup(move || drop(target));
        let handle = handle.clone();
        effect(move || {
            let n = keys.with(Vec::len);
            untrack(|| handle.set_visible(0..n));
        });
    }

    // Prune the selection of rows that leave the list.
    {
        let state = state.clone();
        let previous: RefCell<Vec<K>> = RefCell::new(Vec::new());
        let first = Cell::new(true);
        effect(move || {
            let now = keys.get();
            // A list built with no rows draws its first row only once rows
            // arrive, later: what the previous build left has expired.
            if first.replace(false) && now.is_empty() {
                state.memory_expired.set(true);
                // Released as the widget is bound, not when rows next
                // appear.
                state.focus.decline_carried();
            }
            let gone: HashSet<K> = {
                let present: HashSet<&K> = now.iter().collect();
                previous
                    .borrow()
                    .iter()
                    .filter(|k| !present.contains(k))
                    .cloned()
                    .collect()
            };
            *previous.borrow_mut() = now;
            if !gone.is_empty() {
                untrack(|| state.prune(&gone));
            }
        });
    }

    let rows = {
        let (state, context_menu) = (state.clone(), context_menu.clone());
        let key_of = key.clone();
        list_keyed(
            move || items(),
            move |item| key(item),
            move |_, item| {
                let key = key_of(item);
                let row = row_view(
                    &state,
                    key.clone(),
                    row(item),
                    (look, metrics),
                    context_menu.clone(),
                );
                gap_before(row, gap, keys, key)
            },
        )
    };

    let is_empty = move || keys.with(Vec::is_empty);
    let has_empty = empty.is_some();
    // Inset so a selected row's rounded fill clears the list's edge.
    let column = Column::new().padding(Space::Xxs).child(rows);
    let body: View = match sizing {
        // As tall as its rows: no scroll view of its own.
        ListSizing::FitContent => column.hidden(move || has_empty && is_empty()).into(),
        _ => Scroll::new(column)
            .hidden(move || has_empty && is_empty())
            .into(),
    };

    let mut surface = Surface::new()
        .a11y_role(AccessibilityRole::List)
        .focus_handle(&state.focus)
        .child(body);
    if focus_ring != FocusRingVisibility::Platform {
        surface = surface.focus_ring(focus_ring);
    } else if table::mounting_platform() == crate::theme::Platform::MacOS {
        // As a table of macOS, whose selected row in the accent colour says
        // where the focus is. With none of its rows selected nothing would
        // say it, and the list has a ring.
        let (keys, selected) = (state.keys, state.selected);
        let ring = memo(move || {
            let selects =
                selected.with(|s| !s.is_empty() && keys.with(|k| k.iter().any(|k| s.contains(k))));
            match selects {
                true => FocusRingVisibility::Hidden,
                false => FocusRingVisibility::Platform,
            }
        });
        surface
            .el_mut()
            .push_dynamic(Prop::FocusRing, move || ring.get());
    }
    surface = match sizing {
        // Exactly as tall as it is given, so the rows scroll instead of
        // stretching the list.
        ListSizing::Fill => {
            surface.el_mut().style.fills = Fills::Rest;
            surface.min_height(0.0)
        }
        ListSizing::FitContent => surface,
        ListSizing::MaxVisibleRows(rows) => {
            let metrics = table::row_metrics(
                move |t| match list_style {
                    ListStyle::Sidebar => sidebar_row_height(t),
                    _ => t.layout.row_height(ControlSize::Regular),
                },
                row_height,
            );
            let theme = theme.clone();
            let most = max_visible_height(
                rows,
                items_for_size,
                None,
                row_for_size,
                metrics,
                move || theme.with(|t| (gap.map_or(0.0, |g| g.resolve(t)), t.space(Space::Xxs))),
            );
            let mut surface = surface.min_height(0.0);
            cap_height(&mut surface, most);
            surface
        }
    };
    if let Some(label) = label {
        surface = surface.a11y_label(label);
    }
    if let Some(empty) = empty {
        // Takes the list's whole frame while shown, so an empty state
        // centres in the list.
        surface = surface.child(
            Column::new()
                .grow()
                .hidden(move || !is_empty())
                .child(slot::build(&empty)),
        );
    }
    {
        let state = state.clone();
        surface = surface.on_focus(move |focused| state.focused.set(focused));
    }
    {
        let state = state.clone();
        surface = surface.on_key_press(move |key, modifiers| state.key_down(key, modifiers));
    }
    if let Some((of, menu)) = context_menu {
        let (state, there) = (state.clone(), state.clone());
        surface = surface.context_menu_of(crate::view::presentation::menu_of_rows(
            of,
            move || Some(state.targets()),
            move |rows| there.may_act_on(rows),
            menu,
        ));
    }
    let surface = paint_list(surface, list_style);
    tagged(surface, tags::LIST).into()
}

/// A list's box in `style`: the same for the composed list and a table of
/// visible rows, so the two look the same (`lists-pair`).
fn paint_list(surface: Surface, list_style: ListStyle) -> Surface {
    match list_style {
        ListStyle::Plain => style::paint(surface, |c| c.list, || ControlState::Rest),
        ListStyle::Sidebar => style::paint(
            surface,
            |_| ComponentStyle::default(),
            || ControlState::Rest,
        ),
        // The list's background, edge to edge: the pane's divider is its
        // edge.
        ListStyle::Pane => style::paint(
            surface,
            |c| {
                let mut rest = StateStyle::default();
                rest.background = c.list.rest.background;
                ComponentStyle::new(rest)
            },
            || ControlState::Rest,
        ),
    }
}

/// The look a table of `list_style` rows is drawn with on `platform`
/// where the platform does not draw its own (`theme::sends_table_look`):
/// the composed list's paints, state by state, so the two lists look the
/// same. `own`: the backend has the platform's own look
/// ([`PlatformMetrics::own_table_look`](crate::metrics::PlatformMetrics::own_table_look)).
/// Tracked: the theme and the appearance.
pub(crate) fn table_look(
    theme: &ThemeHandle,
    list_style: ListStyle,
    platform: crate::theme::Platform,
    own: bool,
) -> Option<crate::protocol::TableLook> {
    if !theme.with(|t| crate::theme::sends_table_look(t, platform)) {
        return None;
    }
    if own && keeps_table_look(theme, list_style, platform) {
        return None;
    }
    drawn_table_look(theme, list_style)
}

/// Whether the app left everything that a table is drawn with as `platform`'s
/// preset has it: then the platform's own look is the theme's. Its spacing is
/// no part of that, for it is no part of a look.
fn keeps_table_look(
    theme: &ThemeHandle,
    list_style: ListStyle,
    platform: crate::theme::Platform,
) -> bool {
    let is_native = theme.with(|t| {
        t.native_palette == Some(platform) && t.control_style != crate::theme::ControlStyle::Themed
    });
    let paints = |theme: &ThemeHandle| {
        let rows = RowLook::resolve(theme, list_style);
        let states = [
            rows.rest,
            rows.hovered,
            rows.selected,
            rows.unfocused,
            rows.disabled,
        ];
        let marker = rows.indicator.map(|i| (i.width, i.height, i.radius));
        // What a backend reads of the theme beside the look.
        let header = theme.with(|t| t.components.table_header);
        let header = [header.hover, header.pressed, header.selected]
            .map(|s| [s.background, s.foreground].map(|c| c.map(|c| theme.resolve(c))));
        (drawn_table_look(theme, list_style), states, marker, header)
    };
    is_native && paints(theme) == paints(&theme.preset(platform))
}

/// [`table_look`] whatever the platform draws: the composed list's paints.
fn drawn_table_look(
    theme: &ThemeHandle,
    list_style: ListStyle,
) -> Option<crate::protocol::TableLook> {
    use crate::protocol::{RowLook as Look, TableLook};
    let rows = RowLook::resolve(theme, list_style);
    let row = |p: RowPaint| Look::new(p.background, p.title, p.subtitle);
    let (list, header, divider) = theme.with(|t| {
        let c = style::content_styles(t);
        (
            c.list.resolve(ControlState::Rest),
            t.components.table_header.resolve(ControlState::Rest),
            t.components.divider.resolve(ControlState::Rest),
        )
    });
    let clear = || Color::Rgba(style::CLEAR);
    let boxed = list_style == ListStyle::Plain;
    let background = match list_style {
        ListStyle::Sidebar => theme.resolve(clear()),
        _ => theme.resolve(list.background.unwrap_or_else(clear)),
    };
    let mut look = TableLook::new(background, row(rows.rest));
    look.header = Look::new(
        theme.resolve(header.background.unwrap_or_else(clear)),
        theme.resolve(
            header
                .foreground
                .unwrap_or(ColorToken::SecondaryLabel.into()),
        ),
        theme.resolve(ColorToken::SecondaryLabel),
    );
    look.hovered = row(rows.hovered);
    look.selected = row(rows.selected);
    look.selected_unfocused = row(rows.unfocused);
    look.disabled = row(rows.disabled);
    look.alternate = Look {
        background: theme.resolve(ColorToken::GroupBackground),
        ..row(rows.rest)
    };
    look.separator = theme.resolve(divider.background.unwrap_or(ColorToken::Separator.into()));
    theme.with(|t| {
        let width = |w: Option<crate::theme::Length>| w.map_or(0.0, |w| w.resolve(t));
        look.separator_width = width(header.border_width).max(width(divider.height));
        if boxed {
            look.border_width = width(list.border_width);
            look.corner_radius = width(list.radius);
        }
    });
    if boxed {
        look.border = theme.resolve(list.border.unwrap_or_else(clear));
    }
    look.row_radius = rows.selected.radius;
    Some(look)
}

/// `look` for a table inside its list's box (`paint_list`): the box
/// draws the background, border and corners, so the table draws none, or
/// a translucent background would be laid twice.
fn in_box(theme: &ThemeHandle, mut look: crate::protocol::TableLook) -> crate::protocol::TableLook {
    look.background = theme.resolve(Color::Rgba(style::CLEAR));
    look.border_width = 0.0;
    look.corner_radius = 0.0;
    look
}

/// The state a row is drawn in, for a view in it (a sidebar's badge) whose
/// colour depends on the row's fill: context of the accessory's scope.
#[derive(Clone)]
pub(crate) struct DrawnState {
    state: Rc<dyn Fn() -> ControlState>,
    look: Memo<RowLook>,
}

impl DrawnState {
    /// The colour the row's title is drawn in while the row draws a
    /// selection, `None` while it draws none (tracked).
    pub(crate) fn on_selection(&self) -> Option<ColorValue> {
        let state = (self.state)();
        matches!(state, ControlState::Selected | ControlState::Pressed)
            .then(|| self.look.with(|l| l.paint(state).title))
    }
}

/// `text` where it reads on a selected row's `fill`, else `title`, the
/// row's title on the same fill: a secondary label is solved for the
/// list's background, and on the platforms' grey selections it is under
/// 4.5:1 (3.75:1 on macOS, 3.10:1 on GNOME). System colours are taken at
/// their reference values. Tracked.
fn legible_on_selection(
    theme: &ThemeHandle,
    list_style: ListStyle,
    (text, title, fill): (ColorValue, ColorValue, ColorValue),
) -> ColorValue {
    use crate::theme::kit::color_space::{composite, contrast_ratio};
    use crate::theme::kit::{reference_system_color, ContrastClass};
    if text == title {
        return text;
    }
    let (appearance, increase) = (theme.appearance(), theme.increase_contrast());
    let platform = theme.with(|t| t.idiom.platform);
    let concrete = |c: ColorValue| match c {
        ColorValue::Rgba(c) => c,
        ColorValue::System(s) => reference_system_color(platform, s, appearance, increase),
    };
    let token = |t: ColorToken| concrete(theme.resolve(t));
    let list = match list_style {
        ListStyle::Sidebar => ColorToken::SidebarBackground,
        _ => ColorToken::ControlBackground,
    };
    let under = composite(token(list), token(ColorToken::WindowBackground));
    let fill = composite(concrete(fill), under);
    let ratio = |c| contrast_ratio(composite(concrete(c), fill), fill);
    // A title that reads no better changes nothing.
    match ratio(text) >= ContrastClass::TextOnFill.minimum(false) || ratio(title) <= ratio(text) {
        true => text,
        false => title,
    }
}

/// How rows are painted in each state, resolved once per list against
/// the theme and appearance in scope, so a row's props only pick a value
/// (rows are many; the theme lookups are not repeated per row).
#[derive(Clone, Copy, PartialEq, Debug)]
struct RowLook {
    height: f32,
    /// The side of a row's icon, in points.
    icon: f32,
    /// The row's padding and the gap between its parts, in points: rows
    /// are many, so their spacing is resolved here once rather than as
    /// token styles on every row.
    inset_horizontal: f32,
    inset_vertical: f32,
    /// The vertical inset of a row with a subtitle.
    subtitle_inset_vertical: f32,
    gap: f32,
    /// The selection indicator, if the theme draws one
    /// ([`Components::row_indicator`](crate::theme::Components)).
    indicator: Option<Indicator>,
    rest: RowPaint,
    /// Under the pointer: what a native table draws (a composed row takes
    /// its hover from the style's reactive props).
    hovered: RowPaint,
    selected: RowPaint,
    unfocused: RowPaint,
    focused: RowPaint,
    disabled: RowPaint,
}

/// A row's paint in one state: every part of the shared `list_row` style
/// a row draws.
#[derive(Clone, Copy, PartialEq, Debug)]
struct RowPaint {
    background: ColorValue,
    title: ColorValue,
    subtitle: ColorValue,
    border: ColorValue,
    border_width: f32,
    radius: f32,
    /// The selection indicator's colour (clear where it is not shown).
    indicator: ColorValue,
}

/// The height of a sidebar row
/// ([`LayoutMetrics::sidebar_row_height`](crate::theme::LayoutMetrics);
/// AppKit reports it from the sidebar icon size).
pub(crate) fn sidebar_row_height(theme: &crate::theme::Theme) -> f32 {
    theme.layout.sidebar_row_height
}

impl RowLook {
    fn resolve(theme: &ThemeHandle, list_style: ListStyle) -> Self {
        let (style, height, spaces) = theme.with(|t| {
            let spaces = (
                crate::theme::row_inset(t, list_style == ListStyle::Sidebar),
                t.space(Space::Xxs),
                t.space(Space::Control),
                // Windows lists give a two-line row WinUI's 12pt margin
                // above and below its lines (R5-W16); elsewhere a row keeps
                // its one inset.
                if t.idiom.platform == crate::theme::Platform::Windows {
                    t.space(Space::Md)
                } else {
                    t.space(Space::Xxs)
                },
            );
            let styles = style::content_styles(t);
            (
                match list_style {
                    ListStyle::Plain | ListStyle::Pane => styles.list_row,
                    ListStyle::Sidebar => styles.sidebar_row,
                },
                match list_style {
                    ListStyle::Plain | ListStyle::Pane => t.layout.row_height(ControlSize::Regular),
                    ListStyle::Sidebar => sidebar_row_height(t),
                },
                spaces,
            )
        });
        let icon = theme.with(|t| t.layout.row_icon_size);
        let marker = theme.with(|t| t.components.row_indicator);
        let indicator = theme.with(|t| {
            let rest = marker.rest;
            let w = rest.width.map(|w| w.resolve(t))?;
            let h = rest.height.map_or(w, |h| h.resolve(t));
            Some(Indicator {
                width: w,
                height: h,
                radius: rest.radius.map_or(0.0, |r| r.resolve(t)),
                inset: crate::theme::FocusRingBands::within(&t.metrics).depth(),
            })
        });
        // A sidebar's selection keeps its indicator when the pane does not
        // have the focus, as WinUI's navigation pane does.
        let marker_state = |state: ControlState| match (list_style, state) {
            (ListStyle::Sidebar, ControlState::Pressed) => ControlState::Selected,
            _ => state,
        };
        // Under high contrast the selection fill is the system's selection
        // colour: the accent may equal it and a stroke may not read on it,
        // so a pill on it takes the system's text on the selection, the
        // pair `CONTRAST_PAIRS` holds to 4.5:1 (a graphic needs 3:1;
        // R5-W10, WCAG 1.4.11). Tracked.
        let increase = theme.increase_contrast();
        let high = theme.with(|t| t.resolves_high(increase));
        let paint = |state: ControlState, subtitle: ColorToken| {
            let m = marker.resolve(marker_state(state));
            let mark = match m.background {
                Some(_) if high => Color::Token(ColorToken::SelectedLabel),
                Some(color) => color,
                None => Color::Rgba(style::CLEAR),
            };
            let s = style.resolve(state);
            let (border_width, radius) = theme.with(|t| {
                (
                    s.border_width.map_or(0.0, |w| w.resolve(t)),
                    s.radius.map_or(0.0, |r| r.resolve(t)),
                )
            });
            RowPaint {
                background: theme.resolve(s.background.unwrap_or(Color::Rgba(style::CLEAR))),
                title: theme.resolve(s.foreground.unwrap_or(ColorToken::Label.into())),
                subtitle: theme.resolve(subtitle),
                border: theme.resolve(s.border.unwrap_or(Color::Rgba(style::CLEAR))),
                border_width,
                radius,
                indicator: theme.resolve(mark),
            }
        };
        let on_selection = |p: RowPaint| RowPaint {
            subtitle: legible_on_selection(theme, list_style, (p.subtitle, p.title, p.background)),
            ..p
        };
        Self {
            height,
            icon,
            inset_horizontal: spaces.0,
            inset_vertical: spaces.1,
            subtitle_inset_vertical: spaces.3,
            gap: spaces.2,
            indicator,
            rest: paint(ControlState::Rest, ColorToken::SecondaryLabel),
            hovered: paint(ControlState::Hover, ColorToken::SecondaryLabel),
            selected: on_selection(paint(ControlState::Selected, ColorToken::SelectedLabel)),
            // A style whose unfocused selection takes the selected text
            // (Fluent's) gives the subtitle that colour too under high
            // contrast, on the system's selection fill.
            unfocused: on_selection(paint(
                ControlState::Pressed,
                if high && style.pressed.foreground == Some(ColorToken::SelectedLabel.into()) {
                    ColorToken::SelectedLabel
                } else {
                    ColorToken::SecondaryLabel
                },
            )),
            focused: paint(ControlState::Focused, ColorToken::SecondaryLabel),
            disabled: RowPaint {
                // The style's own disabled colour, else the dimmed label.
                title: theme.resolve(
                    style
                        .disabled
                        .foreground
                        .unwrap_or(ColorToken::TertiaryLabel.into()),
                ),
                ..paint(ControlState::Disabled, ColorToken::TertiaryLabel)
            },
        }
    }

    fn paint(&self, state: ControlState) -> RowPaint {
        match state {
            ControlState::Selected => self.selected,
            ControlState::Pressed => self.unfocused,
            ControlState::Focused => self.focused,
            ControlState::Disabled => self.disabled,
            _ => self.rest,
        }
    }

    fn metrics(&self) -> RowMetrics {
        RowMetrics {
            height: self.height,
            icon: self.icon,
            inset_horizontal: self.inset_horizontal,
            inset_vertical: self.inset_vertical,
            subtitle_inset_vertical: self.subtitle_inset_vertical,
            gap: self.gap,
            indicator: self.indicator,
        }
    }
}

/// A row's layout: its size and spacing, the part of [`RowLook`] a row is
/// built from (its paint is applied through reactive props).
#[derive(Clone, Copy, PartialEq, Debug)]
struct RowMetrics {
    height: f32,
    icon: f32,
    inset_horizontal: f32,
    inset_vertical: f32,
    subtitle_inset_vertical: f32,
    gap: f32,
    indicator: Option<Indicator>,
}

/// A reactive prop on `el` from the row's paint in its current state.
fn row_prop<B: ElementBuilder>(
    mut builder: B,
    sample: Prop,
    look: Memo<RowLook>,
    row_state: &Rc<dyn Fn() -> ControlState>,
    make: fn(RowPaint) -> Prop,
) -> B {
    let row_state = row_state.clone();
    builder.el_mut().push_dyn_prop(
        sample,
        Rc::new(move || make(look.with(|l| l.paint(row_state())))),
    );
    builder
}

/// A row with the list's gap above it, except the first row. The rows sit
/// in a keyed host of their own, which a gap on the list's column does not
/// reach.
fn gap_before<K: Eq + Hash + Clone + 'static>(
    row: View,
    gap: Option<Length>,
    keys: Memo<Vec<K>>,
    key: K,
) -> View {
    let Some(gap) = gap else {
        return row;
    };
    let zero = Length::Points(0.0);
    let first = memo(move || keys.with(|k| k.first() == Some(&key)));
    Column::new()
        .child(
            Column::new()
                .padding(crate::theme::Insets {
                    left: zero,
                    top: gap,
                    right: zero,
                    bottom: zero,
                })
                .hidden(move || first.get()),
        )
        .child(row)
        .into()
}

/// How much more readily the gap before a row's accessory shrinks than the
/// accessory, per point of width, and the texts than the gap: enough that
/// the share of any shortage the next one takes is far below a device
/// pixel. So the texts give up their whole width, then the gap its own,
/// and only an accessory wider than the room beside the icon is narrowed.
const GAP_SHRINK: f32 = 1e6;
const TEXT_SHRINK: f32 = GAP_SHRINK * GAP_SHRINK;

/// `accessory` free to be narrowed below its content's width, but not
/// below a minimum the app gave it: the row's surface clips that. Nor one
/// with a number input in it, whose buttons would be cut off: the
/// platform's minimum holds there until the app says otherwise.
fn shrinkable(accessory: View) -> View {
    if holds_number_input(&accessory) {
        return accessory;
    }
    crate::components::layout::edit_style(accessory, |s| {
        if s.min_width == crate::style::Dim::Auto {
            s.min_width = crate::style::Dim::Px(0.0);
        }
    })
}

fn holds_number_input(view: &View) -> bool {
    use crate::view::{ElementKind, ScopedControl, ViewNode};
    match &view.node {
        ViewNode::Element(el) => {
            el.kind == ElementKind::NumberInput
                || el.style.control_kind == Some(crate::protocol::WidgetKind::NumberInput)
                || el.children.iter().any(holds_number_input)
        }
        ViewNode::Scoped(scoped) => scoped
            .control
            .as_ref()
            .is_some_and(|(kind, _)| *kind == ScopedControl::Kind(ElementKind::NumberInput)),
        _ => false,
    }
}

/// What a row shows at its trailing edge: its detail, in the subtitle's
/// colour, which follows the row's state, before any accessory (review
/// r1 #4). The same for the composed and the native list.
fn row_trailing(
    detail: Option<String>,
    accessory: Option<View>,
    look: Memo<RowLook>,
    row_state: &Rc<dyn Fn() -> ControlState>,
    gap: impl Into<Length>,
) -> Option<View> {
    let Some(detail) = detail else {
        return accessory;
    };
    let mut detail = Text::new(detail);
    detail
        .el_mut()
        .handlers
        .set_row_text(crate::rows::RowText::Detail);
    let detail: View = row_prop(detail, Prop::TextColor(None), look, row_state, |p| {
        Prop::TextColor(Some(p.subtitle))
    })
    .into();
    Some(match accessory {
        None => detail,
        Some(accessory) => Row::new()
            .align(Align::Center)
            .gap(gap)
            .child(detail)
            .child(accessory)
            .into(),
    })
}

/// A row's texts with a [`shrinkable`] `accessory` after them, `gap` apart.
fn beside_accessory(mut texts: Column, gap: f32, accessory: View) -> Row {
    texts.el_mut().style.flex_shrink = TEXT_SHRINK;
    let spacer = Column::new()
        .width(gap)
        .min_width(0.0)
        .flex_shrink(GAP_SHRINK);
    Row::new()
        .grow()
        .min_width(0.0)
        .align(Align::Center)
        .child(texts)
        .child(spacer)
        .child(accessory)
}

/// `text` showing at most `lines` lines, the last cut with an ellipsis
/// when there is more (`0`: every line).
pub(super) fn limit_lines(text: Text, lines: u32) -> Text {
    let text = text.line_limit(lines);
    match lines {
        0 => text.wrap(),
        1 => text.truncation(Truncation::End),
        _ => text.wrap().truncation(Truncation::End),
    }
}

/// A row's selection indicator (Fluent's pill), in points.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Indicator {
    width: f32,
    height: f32,
    radius: f32,
    /// How far in from the row's leading edge it is: past the focus ring,
    /// which the row has when the list has the focus.
    inset: f32,
}

/// The selection indicator of a row, near the row's leading edge and
/// centred on its height, out of the row's layout so its content does not
/// move. Clear unless the row is selected.
fn selection_indicator(
    indicator: Indicator,
    look: Memo<RowLook>,
    row_state: &Rc<dyn Fn() -> ControlState>,
) -> View {
    let Indicator {
        width,
        height,
        radius,
        inset,
    } = indicator;
    let pill = Surface::new().width(width).height(height).a11y_hidden(true);
    let mut pill = row_prop(
        pill,
        Prop::Background(style::CLEAR.into()),
        look,
        row_state,
        |p| Prop::Background(p.indicator),
    );
    pill.el_mut().push_static_prop(Prop::CornerRadius(radius));
    let mut column = Column::new()
        .justify(crate::style::Justify::Center)
        .child(slot::tagged(pill, tags::ROW_INDICATOR));
    column.el_mut().style.absolute = Some([Some(inset), Some(0.0), None, Some(0.0)]);
    column.into()
}

/// The row `key` with what assistive technology may do with it.
fn assistive<K: Eq + Hash + Clone + 'static>(
    mut surface: Surface,
    state: &Rc<State<K>>,
    key: &K,
) -> Surface {
    let changes = state.on_activate.is_some() && state.activates.is_some();
    let actions = untrack(|| state.assistive_actions());
    if !changes && actions.is_empty() {
        return surface;
    }
    let (acting, key) = (state.clone(), key.clone());
    let el = surface.el_mut();
    el.handlers.hear_assistive(move |asked| match asked {
        Assistive::Act(action, row) => {
            acting.assist(&key, action, row);
            true
        }
        Assistive::Press => {
            acting.assistive_press(&key);
            true
        }
        _ => false,
    });
    if changes {
        let state = state.clone();
        el.push_dynamic(Prop::AccessibilityActions, move || {
            state.assistive_actions()
        });
    } else {
        el.push_static_prop(Prop::AccessibilityActions(actions));
    }
    surface
}

fn row_view<K: Eq + Hash + Clone + 'static>(
    state: &Rc<State<K>>,
    key: K,
    row: ListRow,
    (look, metrics): (Memo<RowLook>, Memo<RowMetrics>),
    context_menu: Option<RowMenu<K>>,
) -> View {
    let ListRow {
        mut props,
        accessory,
    } = row;
    state
        .titles
        .borrow_mut()
        .insert(key.clone(), props.title.clone());
    if props.disabled {
        if state.disabled.borrow_mut().insert(key.clone()) {
            state.more_disabled.update(|n| *n += 1);
        }
    } else {
        state.disabled.borrow_mut().remove(&key);
    }
    // Only the layout is read tracked: a theme change that moves rows
    // rebuilds them, one that only repaints them reaches the reactive
    // props below and keeps every widget (an accessory's editor and its
    // draft included).
    let l = metrics.get();
    let row_state: Rc<dyn Fn() -> ControlState> = {
        let (state, key) = (state.clone(), key.clone());
        Rc::new(move || state.row_state(&key))
    };
    let sample = Prop::TextColor(None);
    let drawn = match props.title_hidden {
        true => String::new(),
        false => props.title.clone(),
    };
    let title = limit_lines(Text::new(drawn), props.title_lines)
        .text_style(TextRole::Body)
        .a11y_hidden(true);
    let mut texts: Vec<View> = vec![row_prop(title, sample.clone(), look, &row_state, |p| {
        Prop::TextColor(Some(p.title))
    })
    .into()];
    if let Some(subtitle) = &props.subtitle {
        let subtitle = limit_lines(Text::new(subtitle.clone()), props.subtitle_lines)
            .text_style(TextRole::Footnote)
            .a11y_hidden(true);
        texts.push(
            row_prop(subtitle, sample, look, &row_state, |p| {
                Prop::TextColor(Some(p.subtitle))
            })
            .into(),
        );
    }
    let accessory = row_trailing(props.detail.take(), accessory, look, &row_state, l.gap);
    let inset_vertical = match props.subtitle {
        Some(_) => l.subtitle_inset_vertical,
        None => l.inset_vertical,
    };
    let mut surface = Surface::new()
        .padding((l.inset_horizontal, inset_vertical))
        .min_height(l.height)
        .justify(crate::style::Justify::Center)
        .a11y_role(AccessibilityRole::ListItem);
    // The name, and the description when the subtitle goes there, by the
    // accessibility platform: the installed metrics' (the backend's, or a
    // headless preset's), not the emulated keyboard's.
    let platform = crate::runtime::with_current_host(|host, _, _| host.platform())
        .unwrap_or_else(crate::runtime::host_platform);
    let place = props.subtitle_accessibility.resolve(platform);
    surface = match (&props.subtitle, place) {
        (Some(subtitle), SubtitleAccessibility::Name) => {
            surface.a11y_label(format!("{}, {subtitle}", props.title))
        }
        (Some(subtitle), SubtitleAccessibility::Description) => {
            surface.a11y_label(props.title).a11y_help(subtitle.clone())
        }
        _ => surface.a11y_label(props.title),
    };
    surface = if props.icon.is_none() && accessory.is_none() {
        // The common row is the surface and its texts: no layout node more
        // than it needs, since a list has hundreds of rows.
        surface.children(texts)
    } else {
        let mut content = Row::new().align(Align::Center).gap(l.gap);
        if let Some(icon) = &props.icon {
            content = content.child(row_icon(icon, l.icon, look, &row_state));
        }
        let texts = Column::new().grow().min_width(0.0).children(texts);
        content = match accessory {
            Some(accessory) => {
                // Rows are built in one scope, so the row's state is context
                // of a scope of the accessory's own.
                let drawn = DrawnState {
                    state: row_state.clone(),
                    look,
                };
                let accessory = super::scoped(move || {
                    crate::reactive::provide_context(drawn);
                    shrinkable(accessory)
                });
                content.child(beside_accessory(texts, l.gap, accessory))
            }
            None => content.child(texts),
        };
        surface.child(content)
    };
    if props.disabled {
        surface.el_mut().push_static_prop(Prop::Enabled(false));
    }
    if let Some(id) = props.test_id {
        surface = surface.test_id(id);
    }
    if !props.disabled {
        surface = assistive(surface, state, &key);
    }
    if let Some(invoke) = state.invoke.clone() {
        // The list keeps the keyboard focus, as for any row.
        surface = surface.on_click(move || invoke()).focusable(false);
    }
    {
        let (state, key) = (state.clone(), key.clone());
        surface = surface.a11y_selected(move || state.is_selected(&key));
    }
    {
        let handle = FocusHandle::default();
        surface = surface.focus_handle(&handle);
        let (pressable, row, widget) = (state.clone(), key.clone(), handle.clone());
        surface = surface.on_pointer(move |e: PointerEvent| {
            let primary = e.button == Some(PointerButton::Primary);
            match e.phase {
                PointerPhase::Down => {
                    pressable.end_press();
                    if primary {
                        pressable.press(&row, e.modifiers, e.click_count);
                    }
                }
                PointerPhase::Up if primary => pressable.release(&row, widget.is_under(e.x, e.y)),
                _ => {}
            }
        });
        state.rows.borrow_mut().insert(key.clone(), handle);
        let (state, key) = (state.clone(), key.clone());
        on_cleanup(move || {
            state.rows.borrow_mut().remove(&key);
        });
    }
    if let Some((of, menu)) = context_menu {
        let (state, key, there) = (state.clone(), key.clone(), state.clone());
        surface = surface.context_menu_of(crate::view::presentation::menu_of_rows(
            of,
            // A disabled row has no menu: the app's builder is not asked.
            move || Some(state.targets_for(&key)).filter(|targets| !targets.is_empty()),
            move |rows| there.may_act_on(rows),
            menu,
        ));
    }
    let mut surface = row_prop(
        surface,
        Prop::Background(style::CLEAR.into()),
        look,
        &row_state,
        |p| Prop::Background(p.background),
    );
    surface = row_prop(surface, Prop::CornerRadius(0.0), look, &row_state, |p| {
        Prop::CornerRadius(p.radius)
    });
    surface = row_prop(
        surface,
        Prop::BorderColor(style::CLEAR.into()),
        look,
        &row_state,
        |p| Prop::BorderColor(p.border),
    );
    surface = row_prop(surface, Prop::BorderWidth(0.0), look, &row_state, |p| {
        Prop::BorderWidth(p.border_width)
    });
    if let Some(size) = l.indicator {
        surface = surface.child(selection_indicator(size, look, &row_state));
    }
    tagged(surface, tags::LIST_ROW).into()
}

#[cfg(test)]
mod selection_contrast_tests {
    use super::*;
    use crate::headless::HeadlessUi;
    use crate::protocol::{Appearance, Environment, Rgba};
    use crate::theme::kit::color_space::{composite, contrast_ratio};
    use crate::theme::kit::{built_in_kits, reference_system_color, ContrastClass};
    use crate::theme::{Platform, Theme};

    /// Every built-in theme with the platform it is measured on.
    fn themes() -> Vec<(Rc<Theme>, Platform)> {
        let mut out = Vec::new();
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            out.push((Rc::new(Theme::for_platform(platform)), platform));
            out.push((Rc::new(Theme::aluminium()), platform));
            for kit in built_in_kits() {
                out.push((Rc::new(kit.build_for(platform)), platform));
            }
        }
        out
    }

    #[test]
    fn every_text_of_a_selected_row_reads_on_its_fill() {
        let mut failed = Vec::new();
        for (theme, platform) in themes() {
            let name = theme.name.clone();
            let slot: Rc<RefCell<Option<ThemeHandle>>> = Rc::default();
            let keep = slot.clone();
            let app = crate::App::new()
                .window(crate::Window::new("t", move || {
                    *keep.borrow_mut() = Some(use_theme());
                    Column::new().into()
                }))
                .theme((*theme).clone());
            let mut ui = HeadlessUi::new(app);
            let handle = slot.borrow_mut().take().unwrap();
            for appearance in [Appearance::Light, Appearance::Dark] {
                for increase in [false, true] {
                    ui.set_appearance(appearance);
                    ui.set_environment(Environment {
                        increase_contrast: increase,
                        ..Default::default()
                    });
                    ui.flush();
                    let concrete = |c: ColorValue| -> Rgba {
                        match c {
                            ColorValue::Rgba(c) => c,
                            ColorValue::System(s) => {
                                reference_system_color(platform, s, appearance, increase)
                            }
                        }
                    };
                    for style in [ListStyle::Plain, ListStyle::Pane, ListStyle::Sidebar] {
                        let look = untrack(|| RowLook::resolve(&handle, style));
                        let under = match style {
                            ListStyle::Sidebar => ColorToken::SidebarBackground,
                            _ => ColorToken::ControlBackground,
                        };
                        let window = concrete(handle.resolve(ColorToken::WindowBackground));
                        let under = composite(concrete(handle.resolve(under)), window);
                        for (state, p) in
                            [("focused", look.selected), ("unfocused", look.unfocused)]
                        {
                            let fill = composite(concrete(p.background), under);
                            for (text, c) in [("title", p.title), ("subtitle", p.subtitle)] {
                                let ratio = contrast_ratio(composite(concrete(c), fill), fill);
                                if ratio < ContrastClass::TextOnFill.minimum(false) {
                                    failed.push(format!(
                                        "{name} on {platform:?}, {appearance:?}, more contrast \
                                         {increase}, {style:?}, {state}: the {text} is {ratio:.2}:1"
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(
            failed.is_empty(),
            "{}:\n{}",
            failed.len(),
            failed.join("\n")
        );
    }
}
