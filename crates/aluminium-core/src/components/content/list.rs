//! `List` and `ListRow`, first version.
//!
//! Keyed rows in a scroll view, with single or multiple selection, arrow
//! keys, Return to activate, and a context-menu hook that acts on the
//! selection. Rows are real widgets, one subtree per item: the list is
//! **not virtualised**, and is meant for up to a few hundred rows (a
//! 500-row list mounts within the operation budget its tests pin). The
//! virtualised list and table arrive as native kinds behind this API in a
//! later wave (`DESIGN_SYSTEM.md` §10.2, wave 6).

use super::form::scoped;
use super::slot::{self, tagged, tags, Slot};
use super::style;
use crate::protocol::{
    AccessibilityRole, ColorValue, ControlSize, Key, Modifiers, PointerButton, PointerEvent,
    PointerPhase, Prop,
};
use crate::reactive::{effect, memo, signal, untrack, Memo, Signal};
use crate::runtime::FocusHandle;
use crate::style::Align;
use crate::theme::{use_theme, Color, ColorToken, ControlState, Space, TextRole, ThemeHandle};
use crate::view::{
    list_keyed, show, Column, ElementBuilder, Image, Menu, Row, Scroll, Surface, Text, View,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::hash::Hash;
use std::rc::Rc;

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

/// The props of a [`List`].
#[derive(Clone, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct ListProps {
    /// The list's accessible name ("Virtual machines").
    pub label: Option<String>,
}

/// A list of keyed rows.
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
pub struct List<T: 'static, K: 'static> {
    /// The list's props.
    pub props: ListProps,
    /// The items, read reactively.
    pub items: Rc<dyn Fn() -> Vec<T>>,
    /// Each item's key: unique and stable across updates.
    pub key: Rc<dyn Fn(&T) -> K>,
    /// The `row` slot: each item's row.
    pub row: Rc<dyn Fn(&T) -> ListRow>,
    /// The selection the list reads and writes.
    pub selection: Selection<K>,
    /// The `activate` event (Return, or a double click), with the rows it
    /// acts on, in list order.
    pub on_activate: Option<Rc<dyn Fn(Vec<K>)>>,
    /// The `context_menu` hook: builds the menu for the rows a context
    /// click acts on, in list order (see [`List::context_menu`]).
    pub context_menu: Option<Rc<dyn Fn(Vec<K>) -> Menu>>,
    /// The `empty` slot: shown instead of the rows while there are none.
    pub empty: Option<Slot>,
}

impl<T: 'static, K: Eq + Hash + Clone + 'static> List<T, K> {
    /// A list of `items`, keyed by `key`, each shown as the row `row`
    /// builds.
    pub fn new(
        items: impl Fn() -> Vec<T> + 'static,
        key: impl Fn(&T) -> K + 'static,
        row: impl Fn(&T) -> ListRow + 'static,
    ) -> Self {
        Self {
            props: ListProps::default(),
            items: Rc::new(items),
            key: Rc::new(key),
            row: Rc::new(row),
            selection: Selection::None,
            on_activate: None,
            context_menu: None,
            empty: None,
        }
    }

    /// The accessible name of the list.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.props.label = Some(label.into());
        self
    }

    /// Single selection, read from and written to `selection`.
    pub fn selection(mut self, selection: Signal<Option<K>>) -> Self {
        self.selection = Selection::Single(selection);
        self
    }

    /// Multiple selection, read from and written to `selection` (kept in
    /// list order).
    pub fn multi_selection(mut self, selection: Signal<Vec<K>>) -> Self {
        self.selection = Selection::Multiple(selection);
        self
    }

    /// Called with the rows to act on when the user presses Return in the
    /// list (the selection) or double-clicks a row (the selection, which
    /// the click has just made include that row).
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
    /// Return an empty menu to show none.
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
}

/// The props of a [`ListRow`].
#[derive(Clone, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct ListRowProps {
    /// The row's title, and its accessible name.
    pub title: String,
    /// A second line in the secondary colour, and the row's accessible
    /// description.
    pub subtitle: Option<String>,
    /// A platform symbol name at the leading edge (an SF Symbol on macOS;
    /// the semantic `Icon` vocabulary replaces it in WS-1 Phase D).
    pub icon: Option<String>,
}

/// One row of a [`List`]: an optional icon, a title, an optional subtitle,
/// and an optional trailing accessory (a checkbox, a badge, a button).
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

    /// A platform symbol name (see [`ListRowProps::icon`]).
    pub fn icon(mut self, symbol: impl Into<String>) -> Self {
        self.props.icon = Some(symbol.into());
        self
    }

    /// A view at the trailing edge. It stays accessible on its own.
    pub fn accessory(mut self, accessory: impl Into<View>) -> Self {
        self.accessory = Some(accessory.into());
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
    /// Whether the list has keyboard focus.
    focused: Signal<bool>,
    focus: FocusHandle,
    on_activate: Option<Rc<dyn Fn(Vec<K>)>>,
}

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

    /// Whether `key` is selected now (see [`State::selected_keys`]).
    fn is_selected_now(&self, key: &K) -> bool {
        untrack(|| match self.selection {
            Selection::None => false,
            Selection::Single(sig) => sig.with(|s| s.as_ref() == Some(key)),
            Selection::Multiple(sig) => sig.with(|v| v.contains(key)),
        })
    }

    fn index_of(&self, key: &K) -> Option<usize> {
        untrack(|| self.keys.with(|keys| keys.iter().position(|k| k == key)))
    }

    /// Replace the selection with `keys` (in list order).
    fn select(&self, keys: Vec<K>) {
        match self.selection {
            Selection::None => {}
            Selection::Single(sig) => {
                let next = keys.into_iter().next_back();
                if untrack(|| sig.get()) != next {
                    sig.set(next);
                }
            }
            Selection::Multiple(sig) => {
                if untrack(|| sig.with(|cur| *cur != keys)) {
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

    /// A primary-button press on the row `key`.
    fn press(&self, key: &K, modifiers: Modifiers, clicks: u32) {
        // On macOS a Control-click is the context-menu click, which the
        // platform reports separately; elsewhere Control is the primary
        // modifier and toggles.
        if Modifiers::PRIMARY != Modifiers::CONTROL && modifiers.contains(Modifiers::CONTROL) {
            return;
        }
        self.focus.focus();
        match self.mode() {
            SelectionMode::Multiple if modifiers.contains(Modifiers::PRIMARY) => {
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
        // The second press of a double click (or a later one).
        if clicks >= 2 && !modifiers.contains(Modifiers::SHIFT | Modifiers::PRIMARY) {
            let targets = match self.mode() {
                SelectionMode::None => vec![key.clone()],
                _ => self.selected_keys(),
            };
            self.activate(targets);
        }
    }

    fn activate(&self, targets: Vec<K>) {
        if let (Some(f), false) = (&self.on_activate, targets.is_empty()) {
            f(targets);
        }
    }

    /// A key pressed while the list has focus.
    fn key_down(&self, key: Key, modifiers: Modifiers) {
        let count = untrack(|| self.keys.with(Vec::len));
        let mode = self.mode();
        match key {
            Key::Enter if modifiers.is_empty() => self.activate(self.selected_keys()),
            Key::Character('a') if modifiers == Modifiers::PRIMARY => {
                if mode == SelectionMode::Multiple {
                    self.select(untrack(|| self.keys.get()));
                }
            }
            Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End
                if count > 0 && mode != SelectionMode::None =>
            {
                let cursor = untrack(|| self.cursor.get())
                    .and_then(|c| self.index_of(&c))
                    .or_else(|| {
                        let selected = self.selected_keys();
                        selected.last().and_then(|k| self.index_of(k))
                    });
                let last = count - 1;
                let next = match (key, cursor) {
                    (Key::Home, _) => 0,
                    (Key::End, _) => last,
                    (Key::ArrowDown, Some(i)) => (i + 1).min(last),
                    (Key::ArrowUp, Some(i)) => i.saturating_sub(1),
                    (Key::ArrowDown, None) => 0,
                    _ => last,
                };
                let next_key = untrack(|| self.keys.with(|k| k[next].clone()));
                let extend = mode == SelectionMode::Multiple && modifiers == Modifiers::SHIFT;
                if extend {
                    let anchor = untrack(|| self.anchor.get())
                        .and_then(|a| self.index_of(&a))
                        .or(cursor)
                        .unwrap_or(next);
                    if untrack(|| self.anchor.get()).is_none() {
                        let anchor_key = untrack(|| self.keys.with(|k| k[anchor].clone()));
                        self.anchor.set(Some(anchor_key));
                    }
                    self.select(self.range(anchor, next));
                    self.cursor.set(Some(next_key));
                } else if modifiers.is_empty() {
                    self.select_only(&next_key);
                }
            }
            _ => {}
        }
    }

    /// The keys a context click on the row `key` acts on (see
    /// [`List::context_menu`]).
    fn targets_for(&self, key: &K) -> Vec<K> {
        if self.is_selected_now(key) {
            return self.selected_keys();
        }
        if self.mode() != SelectionMode::None {
            self.select_only(key);
        }
        vec![key.clone()]
    }

    /// The state a row is drawn in.
    fn row_state(&self, key: &K) -> ControlState {
        if !self.is_selected(key) {
            ControlState::Rest
        } else if self.focused.get() {
            ControlState::Selected
        } else {
            // A selection in a list without focus: the style's `pressed`.
            ControlState::Pressed
        }
    }

    /// Drop selected keys, the anchor and the cursor when their rows leave
    /// the list. Keys that were never in the list (a selection restored
    /// before its items load) are kept.
    fn prune(&self, gone: &HashSet<K>) {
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
        for slot in [self.anchor, self.cursor] {
            if untrack(|| slot.with(|k| k.as_ref().is_some_and(|k| gone.contains(k)))) {
                slot.set(None);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Presentation

impl<T: 'static, K: Eq + Hash + Clone + 'static> From<List<T, K>> for View {
    fn from(list: List<T, K>) -> View {
        scoped(move || mount(list))
    }
}

fn mount<T: 'static, K: Eq + Hash + Clone + 'static>(list: List<T, K>) -> View {
    let List {
        props,
        items,
        key,
        row,
        selection,
        on_activate,
        context_menu,
        empty,
    } = list;
    let theme = use_theme();
    let look = memo(move || RowLook::resolve(&theme));
    let keys = {
        let (items, key) = (items.clone(), key.clone());
        memo(move || items().iter().map(|item| key(item)).collect::<Vec<K>>())
    };
    let selected = memo(move || -> HashSet<K> {
        match selection {
            Selection::None => HashSet::new(),
            Selection::Single(sig) => sig.with(|s| s.iter().cloned().collect()),
            Selection::Multiple(sig) => sig.with(|v| v.iter().cloned().collect()),
        }
    });
    let state = Rc::new(State {
        keys,
        selected,
        selection,
        anchor: signal(None),
        cursor: signal(None),
        focused: signal(false),
        focus: FocusHandle::default(),
        on_activate,
    });

    // Prune the selection of rows that leave the list.
    {
        let state = state.clone();
        let previous: RefCell<Vec<K>> = RefCell::new(Vec::new());
        effect(move || {
            let now = keys.get();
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
            move |_, item| row_view(&state, key_of(item), row(item), look, context_menu.clone()),
        )
    };

    let is_empty = move || keys.with(Vec::is_empty);
    let has_empty = empty.is_some();
    let scroll = Scroll::new(
        // Inset so a selected row's rounded fill clears the list's edge.
        Column::new().padding(Space::Xxs).child(rows),
    )
    .hidden(move || has_empty && is_empty());

    let mut surface = Surface::new()
        .grow()
        // Exactly as tall as it is given, so the rows scroll instead of
        // stretching the list.
        .min_height(0.0)
        .a11y_role(AccessibilityRole::List)
        .focus_handle(&state.focus)
        .child(scroll);
    if let Some(label) = props.label {
        surface = surface.a11y_label(label);
    }
    if let Some(empty) = empty {
        surface = surface.child(show(is_empty, move || slot::build(&empty)));
    }
    {
        let state = state.clone();
        surface = surface.on_focus(move |focused| state.focused.set(focused));
    }
    {
        let state = state.clone();
        surface = surface.on_key_down(move |key, modifiers| state.key_down(key, modifiers));
    }
    if let Some(menu) = context_menu {
        let state = state.clone();
        surface = surface.context_menu(move || menu(state.selected_keys()));
    }
    tagged(
        style::paint(surface, |c| c.list, || ControlState::Rest, None),
        tags::LIST,
    )
    .into()
}

/// How rows are painted in each state, resolved once per list against
/// the theme and appearance in scope, so a row's props only pick a value
/// (rows are many; the theme lookups are not repeated per row).
#[derive(Clone, Copy, PartialEq, Debug)]
struct RowLook {
    height: f32,
    radius: f32,
    /// The row's padding and the gap between its parts, in points: rows
    /// are many, so their spacing is resolved here once rather than as
    /// token styles on every row.
    inset_horizontal: f32,
    inset_vertical: f32,
    gap: f32,
    rest: RowPaint,
    selected: RowPaint,
    unfocused: RowPaint,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct RowPaint {
    background: ColorValue,
    title: ColorValue,
    subtitle: ColorValue,
}

impl RowLook {
    fn resolve(theme: &ThemeHandle) -> Self {
        let (style, height, radius, spaces) = theme.with(|t| {
            let style = style::content_styles(t).list_row;
            let radius = style.rest.radius.map_or(0.0, |r| r.resolve(t));
            let spaces = (
                t.space(Space::Sm),
                t.space(Space::Xxs),
                t.space(Space::Control),
            );
            (
                style,
                t.layout.row_height(ControlSize::Regular),
                radius,
                spaces,
            )
        });
        let paint = |state: ControlState, subtitle: ColorToken| {
            let s = style.resolve(state);
            RowPaint {
                background: theme.resolve(s.background.unwrap_or(Color::Rgba(style::CLEAR))),
                title: theme.resolve(s.foreground.unwrap_or(ColorToken::Label.into())),
                subtitle: theme.resolve(subtitle),
            }
        };
        Self {
            height,
            radius,
            inset_horizontal: spaces.0,
            inset_vertical: spaces.1,
            gap: spaces.2,
            rest: paint(ControlState::Rest, ColorToken::SecondaryLabel),
            selected: paint(ControlState::Selected, ColorToken::OnAccent),
            unfocused: paint(ControlState::Pressed, ColorToken::SecondaryLabel),
        }
    }

    fn paint(&self, state: ControlState) -> RowPaint {
        match state {
            ControlState::Selected => self.selected,
            ControlState::Pressed => self.unfocused,
            _ => self.rest,
        }
    }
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

fn row_view<K: Eq + Hash + Clone + 'static>(
    state: &Rc<State<K>>,
    key: K,
    row: ListRow,
    look: Memo<RowLook>,
    context_menu: Option<Rc<dyn Fn(Vec<K>) -> Menu>>,
) -> View {
    let ListRow { props, accessory } = row;
    // Read tracked: the list re-renders its rows when the theme changes
    // what does not depend on the selection.
    let l = look.get();
    let row_state: Rc<dyn Fn() -> ControlState> = {
        let (state, key) = (state.clone(), key.clone());
        Rc::new(move || state.row_state(&key))
    };
    let sample = Prop::TextColor(None);
    let title = Text::new(props.title.clone())
        .text_style(TextRole::Body)
        .a11y_hidden(true);
    let mut texts: Vec<View> = vec![row_prop(title, sample.clone(), look, &row_state, |p| {
        Prop::TextColor(Some(p.title))
    })
    .into()];
    if let Some(subtitle) = &props.subtitle {
        let subtitle = Text::new(subtitle.clone())
            .text_style(TextRole::Footnote)
            .a11y_hidden(true);
        texts.push(
            row_prop(subtitle, sample, look, &row_state, |p| {
                Prop::TextColor(Some(p.subtitle))
            })
            .into(),
        );
    }
    let mut surface = Surface::new()
        .padding((l.inset_horizontal, l.inset_vertical))
        .min_height(l.height)
        .corner_radius(l.radius)
        .justify(crate::style::Justify::Center)
        .a11y_role(AccessibilityRole::ListItem)
        .a11y_label(props.title);
    surface = if props.icon.is_none() && accessory.is_none() {
        // The common row is the surface and its texts: no layout node more
        // than it needs, since a list has hundreds of rows.
        surface.children(texts)
    } else {
        let mut content = Row::new().align(Align::Center).gap(l.gap);
        if let Some(icon) = props.icon {
            let image = row_prop(
                Image::symbol(icon),
                Prop::ImageTint(style::CLEAR.into()),
                look,
                &row_state,
                |p| Prop::ImageTint(p.title),
            );
            content = content.child(image.a11y_hidden(true));
        }
        content = content.child(Column::new().grow().children(texts));
        if let Some(accessory) = accessory {
            content = content.child(accessory);
        }
        surface.child(content)
    };
    if let Some(subtitle) = props.subtitle {
        surface = surface.a11y_help(subtitle);
    }
    {
        let (state, key) = (state.clone(), key.clone());
        surface = surface.on_pointer(move |e: PointerEvent| {
            if e.phase == PointerPhase::Down && e.button == Some(PointerButton::Primary) {
                state.press(&key, e.modifiers, e.click_count);
            }
        });
    }
    if let Some(menu) = context_menu {
        let (state, key) = (state.clone(), key.clone());
        surface = surface.context_menu(move || menu(state.targets_for(&key)));
    }
    let surface = row_prop(
        surface,
        Prop::Background(style::CLEAR.into()),
        look,
        &row_state,
        |p| Prop::Background(p.background),
    );
    tagged(surface, tags::LIST_ROW).into()
}
