//! A menu that is open while what it was opened on is built again (W6-Q).
//!
//! The user sees a snapshot. Where the new menu, for the rows the open one was
//! opened on, reads the same, it stays open and runs the new handlers. Where
//! it reads otherwise, or one of its rows is gone, it closes.

mod common;
use aluminium_core::components::content::{
    BuildRows, Cell, List as Rows, ListItem, ListRow, Table, TableColumn, TableColumnProps,
    TableItem,
};
use aluminium_core::components::layout::ControlSizeScope;
use aluminium_core::components::shell::{Sidebar, SidebarItem, SidebarSection};
use aluminium_core::headless::headless_capabilities;
use aluminium_core::reactive::on_cleanup;
use aluminium_core::rows::RowStore;
use aluminium_core::WidgetId;
use common::*;
use std::cell::RefCell;
use std::rc::Rc;

type Log = Rc<RefCell<Vec<String>>>;

/// What the menu of the rows reads, besides its first entry.
#[derive(Clone, Copy, PartialEq)]
struct Reads {
    title: &'static str,
    enabled: bool,
    checked: Option<bool>,
    more: bool,
}

const READS: Reads = Reads {
    title: "Remove",
    enabled: true,
    checked: None,
    more: false,
};

/// The rows of an app, and what its test changes about them.
#[derive(Clone)]
struct Rowed {
    store: RowStore<String>,
    selected: Signal<Vec<String>>,
    /// Counts the builds of what is around the rows.
    around: Signal<usize>,
    reads: Signal<Reads>,
    disabled: Signal<Option<&'static str>>,
    log: Log,
}

/// The kinds of rows made of widgets.
const COMPOSED: [&str; 3] = ["List of all", "List of visible", "Table"];

impl Rowed {
    fn menu(&self, rows: Vec<String>) -> Menu {
        let (log, build) = (self.log.clone(), self.around.get_untracked());
        let Reads {
            title,
            enabled,
            checked,
            more,
        } = self.reads.get_untracked();
        let run = move || log.borrow_mut().push(format!("{} {build}", rows.join("+")));
        let mut item = MenuItem::new(title, run).enabled(enabled);
        if let Some(checked) = checked {
            item = item.checked(checked);
        }
        let menu = Menu::new("").item(item);
        match more {
            true => menu.item(MenuItem::new("Rename", || {})),
            false => menu,
        }
    }

    fn view(&self, kind: &'static str) -> View {
        let (app, disabled) = (self.clone(), self.disabled);
        let key = |t: &String| t.clone();
        let menu = move |rows| app.menu(rows);
        if kind == "Table" {
            let name = |t: &String| Cell::text(t.clone());
            return Table::from_store(&self.store, key)
                .column(TableColumn::new("name", "Name", name))
                .multi_selection(self.selected)
                .disabled(move |t| disabled.get() == Some(t.as_str()))
                .context_menu(menu)
                .into();
        }
        let row =
            move |t: &String| ListRow::new(t.clone()).disabled(disabled.get() == Some(t.as_str()));
        Rows::from_store(&self.store, key, row)
            .build_rows(match kind {
                "List of all" => BuildRows::All,
                _ => BuildRows::Visible,
            })
            .multi_selection(self.selected)
            .context_menu(menu)
            .into()
    }
}

/// `kind` of rows: ada, bea and cyd, in a view that is built again with
/// `around`, on a backend without tables.
fn rows(kind: &'static str) -> (HeadlessUi, Rowed) {
    rows_on(kind, false)
}

/// [`rows`], on a backend with or without tables.
fn rows_on(kind: &'static str, tables: bool) -> (HeadlessUi, Rowed) {
    let slot = Rc::new(RefCell::new(None));
    let to = slot.clone();
    let window = Window::new("Rows", move || {
        let app = Rowed {
            store: RowStore::new(["ada", "bea", "cyd"].map(String::from).to_vec()),
            selected: signal(Vec::new()),
            around: signal(0),
            reads: signal(READS),
            disabled: signal(None),
            log: Log::default(),
        };
        *to.borrow_mut() = Some(app.clone());
        Dyn::new(move || {
            let banner = (app.around.get() % 2 == 1).then(|| Text::new("A banner"));
            let mut column = Column::new();
            if let Some(banner) = banner {
                column = column.child(banner);
            }
            column.child(app.view(kind)).into()
        })
        .into()
    });
    let mut caps = headless_capabilities();
    caps.tables = tables;
    let app = App::new().window(window.size(480.0, 400.0));
    let mut ui = HeadlessUi::with_capabilities(app, caps);
    ui.flush();
    let app = slot.borrow_mut().take().expect("built");
    (ui, app)
}

/// Ask for the menu of the row that shows `title`; the row's surface, and the
/// opening.
fn open_on(ui: &mut HeadlessUi, title: &str) -> (WidgetId, u64) {
    let mut id = ui.find_by_text(title).expect("the row");
    while !ui.widget(id).context_menu {
        id = match ui.widget(id).parent {
            NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) => p,
            other => panic!("no menu round it: {other:?}"),
        };
    }
    assert!(ui.request_context_menu(id, 4.0, 4.0));
    (id, opening(ui).expect("a menu"))
}

fn opening(ui: &HeadlessUi) -> Option<u64> {
    ui.context_menu.as_ref().map(|menu| menu.opening)
}

/// What the app did last, by `Remove`.
fn choose(ui: &mut HeadlessUi, app: &Rowed) -> String {
    ui.choose_context_menu_item(&["Remove"]).unwrap();
    app.log.borrow_mut().pop().expect("it ran")
}

/// A change of an app of rows.
type Change = (&'static str, fn(&Rowed));

/// One, and whether the menu or its choice is still good after it.
type Checked = (&'static str, bool, fn(&Rowed));

#[test]
fn a_row_menu_stays_open_while_what_it_reads_stays() {
    let changes: [Change; 6] = [
        ("a row before", |a| a.store.splice(0..0, ["new".into()])),
        ("a row after", |a| a.store.splice(1..1, ["new".into()])),
        ("another row goes", |a| {
            a.store.splice(2..3, []);
        }),
        ("the rows are sorted", |a| {
            a.store
                .splice(0..3, ["cyd", "bea", "ada"].map(String::from));
        }),
        ("another row is disabled", |a| a.disabled.set(Some("bea"))),
        ("what is around them", |a| a.around.set(1)),
    ];
    for kind in COMPOSED {
        for (what, change) in changes {
            let at = format!("{kind}: {what}");
            let (mut ui, app) = rows(kind);
            let (row, first) = open_on(&mut ui, "ada");
            change(&app);
            ui.flush();
            assert_eq!(opening(&ui), Some(first), "{at}");
            assert_eq!(ui.context_menu.as_ref().unwrap().widget, row, "{at}");
            let build = app.around.get();
            assert_eq!(choose(&mut ui, &app), format!("ada {build}"), "{at}");
            assert_eq!(opening(&ui), None, "{at}");
            // And the next one is another.
            let (_, second) = open_on(&mut ui, "ada");
            assert!(second > first, "{at}");
        }
    }
}

#[test]
fn a_row_menu_closes_when_it_would_read_otherwise() {
    let reads: [(&str, Reads); 4] = [
        (
            "a title",
            Reads {
                title: "Delete",
                ..READS
            },
        ),
        (
            "not enabled",
            Reads {
                enabled: false,
                ..READS
            },
        ),
        (
            "checked",
            Reads {
                checked: Some(true),
                ..READS
            },
        ),
        (
            "one more",
            Reads {
                more: true,
                ..READS
            },
        ),
    ];
    for kind in COMPOSED {
        for (what, reads) in reads {
            let at = format!("{kind}: {what}");
            let (mut ui, app) = rows(kind);
            let (row, _) = open_on(&mut ui, "ada");
            let item = ui.context_menu_item(&["Remove"]).unwrap().id;
            app.reads.set(reads);
            ui.flush();
            assert!(opening(&ui).is_some(), "{at}: nothing was built again");
            app.around.set(1);
            ui.flush();
            assert_eq!(opening(&ui), None, "{at}");
            // A choice that was on its way runs nothing.
            let window = Some(ui.window_of(row));
            ui.deliver(Event::MenuAction { item, window });
            assert!(app.log.borrow().is_empty(), "{at}");
            open_on(&mut ui, "ada");
            assert!(ui.context_menu_item(&[reads.title]).is_some(), "{at}");
        }
    }
}

#[test]
fn a_row_menu_closes_with_one_of_its_rows() {
    let changes: [Change; 3] = [
        ("its row goes", |a| {
            a.store.splice(0..1, []);
        }),
        ("the other of its rows goes", |a| {
            a.store.splice(1..2, []);
        }),
        ("the other of its rows is disabled", |a| {
            a.disabled.set(Some("bea"))
        }),
    ];
    for kind in COMPOSED {
        for (what, change) in changes {
            let at = format!("{kind}: {what}");
            let (mut ui, app) = rows(kind);
            app.selected.set(vec!["ada".into(), "bea".into()]);
            ui.flush();
            open_on(&mut ui, "ada");
            change(&app);
            ui.flush();
            assert_eq!(opening(&ui), None, "{at}");
            assert!(app.log.borrow().is_empty(), "{at}");
        }
    }
}

#[test]
fn an_open_row_menu_never_moves_to_other_rows() {
    for kind in COMPOSED {
        let (mut ui, app) = rows(kind);
        app.selected.set(vec!["ada".into(), "bea".into()]);
        ui.flush();
        let (_, first) = open_on(&mut ui, "ada");
        app.selected.set(vec!["cyd".into()]);
        ui.flush();
        for turn in 1..4 {
            app.around.set(turn);
            app.store.splice(0..0, [format!("new {turn}")]);
            ui.flush();
            assert_eq!(opening(&ui), Some(first), "{kind}: {turn}");
        }
        assert_eq!(choose(&mut ui, &app), "ada+bea 3", "{kind}");
    }
}

/// The app of a surface with a menu, or of a drawn select, built again with
/// `turn`.
fn built_again(view: impl Fn(usize) -> View + 'static) -> (HeadlessUi, Signal<usize>) {
    let turn = signal(0);
    let view = Rc::new(view);
    let ui = app(move || {
        let view = view.clone();
        Dyn::new(move || view(turn.get())).into()
    });
    (ui, turn)
}

#[test]
fn the_handlers_of_a_menu_go_once_with_the_build_they_are_of() {
    let log = Log::default();
    let to = log.clone();
    let (mut ui, turn) = built_again(move |now| {
        let to = to.clone();
        let menu = move |_: Vec<&'static str>| {
            let (gone, ran) = (to.clone(), to.clone());
            on_cleanup(move || gone.borrow_mut().push(format!("gone {now}")));
            let run = move || ran.borrow_mut().push(format!("ran {now}"));
            Menu::new("").item(MenuItem::new("Go", run))
        };
        Rows::new(|| vec!["ada"], |t| *t, |t| ListRow::new(*t))
            .context_menu(menu)
            .key("people")
    });
    let (row, first) = open_on(&mut ui, "ada");
    for now in 1..3 {
        turn.set(now);
        ui.flush();
        assert_eq!(opening(&ui), Some(first));
    }
    assert_eq!(*log.borrow(), ["gone 0", "gone 1"]);
    // The user closes it: the handlers it has now go too.
    ui.context_menu = None;
    ui.deliver(Event::ContextMenuClosed {
        id: row,
        opening: first,
    });
    assert_eq!(*log.borrow(), ["gone 0", "gone 1", "gone 2"]);
    turn.set(3);
    ui.flush();
    assert_eq!(opening(&ui), None, "closed is closed");
    assert_eq!(log.borrow().len(), 3, "and nothing asks for it again");
}

/// Rows without keys go by their order: the surface that takes over the
/// widget is of another row, and its menu reads the same.
#[test]
fn a_menu_of_a_plain_widget_closes_when_it_is_built_again() {
    let log = Log::default();
    let to = log.clone();
    let (mut ui, turn) = built_again(move |now| {
        let names = &["ada", "bea", "cyd"][now..];
        let card = |name: &&'static str| {
            let (to, name) = (to.clone(), *name);
            let remove = move || to.borrow_mut().push(name.to_string());
            Surface::new()
                .height(20.0)
                .child(Text::new(name))
                .context_menu(move || Menu::new("").item(MenuItem::new("Remove", remove.clone())))
        };
        Column::new().children(names.iter().map(card)).into()
    });
    let (card, _) = open_on(&mut ui, "ada");
    let item = ui.context_menu_item(&["Remove"]).unwrap().id;
    turn.set(1);
    ui.flush();
    assert!(ui.widgets.contains_key(&card), "it shows another now");
    assert_eq!(opening(&ui), None);
    let window = Some(ui.window_of(card));
    ui.deliver(Event::MenuAction { item, window });
    assert!(log.borrow().is_empty());
}

#[test]
fn a_menu_goes_with_its_widget() {
    let (mut ui, turn) = built_again(|now| {
        if now == 1 {
            return Text::new("Something else").into();
        }
        let rows = Rows::new(|| vec!["ada"], |t| *t, |t| ListRow::new(*t));
        if now == 2 {
            return rows.key("people");
        }
        let menu = |_| Menu::new("").item(MenuItem::new("Go", || {}));
        rows.context_menu(menu).key("people")
    });
    // To another widget, and to the same rows without a menu.
    for next in [1, 2] {
        turn.set(0);
        ui.flush();
        open_on(&mut ui, "ada");
        turn.set(next);
        ui.flush();
        assert_eq!(opening(&ui), None, "{next}");
    }
}

#[test]
fn the_menu_of_a_drawn_select_stays_open_while_its_items_stay() {
    let (picked, other) = (signal(0usize), signal(0usize));
    let (mut ui, turn) = built_again(move |now| {
        let items: &[&str] = match now {
            2 => &["Small", "Medium", "Large"],
            _ => &["Small", "Large"],
        };
        let mut column = Column::new();
        if now % 2 == 1 {
            column = column.child(Text::new("A banner"));
        }
        let select = Select::new(items.to_vec())
            .bind(if now == 4 { other } else { picked })
            .enabled(now != 3)
            .test_id("size")
            .control_style(ControlStyle::Themed);
        column.child(select).into()
    });
    let size = ui.find_by_test_id("size").unwrap();
    let click = |ui: &mut HeadlessUi| {
        let frame = ui.absolute_frame(size);
        let (x, y) = (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
        let window = ui.window_of(size);
        ui.pointer_down(window, x, y, PointerButton::Primary);
        ui.pointer_up(window, x, y, PointerButton::Primary);
        opening(ui).expect("the items")
    };
    let first = click(&mut ui);
    turn.set(1);
    ui.flush();
    assert_eq!(ui.find_by_test_id("size"), Some(size));
    assert_eq!(opening(&ui), Some(first), "the same items");
    ui.choose_context_menu_item(&["Large"]).unwrap();
    assert_eq!(picked.get(), 1);
    // Another check mark, other items, none to choose, another model.
    for (what, change) in [
        ("another choice", 1usize),
        ("other items", 2),
        ("disabled", 3),
        ("a select of something else", 4),
    ] {
        turn.set(0);
        ui.flush();
        click(&mut ui);
        if change == 1 {
            picked.set(0);
        }
        turn.set(change);
        ui.flush();
        assert_eq!(opening(&ui), None, "{what}");
    }
}

// ---- which collection ----------------------------------------------------------

/// Where a list has its rows from, and what tells one from another.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Source {
    Store,
    Signal,
    /// A closure, or the items of a sidebar: nothing tells.
    Closure,
    /// The same, with a key of the app's.
    Key,
}

type Names = Vec<String>;

/// Two teams with the same row keys, one of them shown.
#[derive(Clone)]
struct Teams {
    stores: [RowStore<String>; 2],
    names: [Signal<Names>; 2],
    listed: [Signal<Vec<ListItem<String>>>; 2],
    tabled: [Signal<Vec<TableItem<String>>>; 2],
    team: Signal<usize>,
    around: Signal<usize>,
    log: Log,
}

fn list_items(names: &[String]) -> Vec<ListItem<String>> {
    let item = |name: &String| ListItem::new(name.clone(), ListRow::new(name.clone()).props);
    names.iter().map(item).collect()
}

fn table_items(names: &[String]) -> Vec<TableItem<String>> {
    let item = |name: &String| TableItem::new(name.clone(), vec![Cell::text(name.clone()).props]);
    names.iter().map(item).collect()
}

impl Teams {
    fn new() -> Self {
        let names: Names = ["ada", "bea"].map(String::from).to_vec();
        let two = [names.clone(), names];
        Teams {
            stores: two.clone().map(RowStore::new),
            listed: two.clone().map(|names| signal(list_items(&names))),
            tabled: two.clone().map(|names| signal(table_items(&names))),
            names: two.map(signal),
            team: signal(0),
            around: signal(0),
            log: Log::default(),
        }
    }

    /// A row more in front of the team shown.
    fn joined(&self) {
        let team = self.team.get();
        self.stores[team].splice(0..0, ["cyd".to_string()]);
        self.names[team].update(|names| names.insert(0, "cyd".into()));
        let names = self.names[team].get();
        self.listed[team].set(list_items(&names));
        self.tabled[team].set(table_items(&names));
    }

    fn view(&self, kind: &'static str, source: Source) -> View {
        let (team, build) = (self.team.get(), self.around.get());
        let log = self.log.clone();
        let menu = move |rows: Names| {
            let log = log.clone();
            let run = move || {
                let rows = rows.join("+");
                log.borrow_mut().push(format!("{team}: {rows} {build}"));
            };
            Menu::new("").item(MenuItem::new("Remove", run))
        };
        let names = self.names[team];
        let key = |name: &String| name.clone();
        let view: View = match kind {
            "Sidebar" => {
                let item = |name: &String| SidebarItem::new(name.clone(), name.clone());
                let section = SidebarSection::new("Team");
                let section = names.with(|names| {
                    let items = names.iter().map(item);
                    items.fold(section, |section, item| section.item(item))
                });
                Sidebar::new(signal(None))
                    .section(section)
                    .context_menu(move |name| menu(vec![name]))
                    .into()
            }
            "Table" => {
                let name = |t: &String| Cell::text(t.clone());
                let name = TableColumn::new("name", "Name", name);
                match source {
                    Source::Store => Table::from_store(&self.stores[team], key)
                        .column(name)
                        .context_menu(menu)
                        .into(),
                    Source::Signal => {
                        let columns = vec![TableColumnProps::new("name", "Name")];
                        Table::from_items(columns, self.tabled[team])
                            .context_menu(menu)
                            .into()
                    }
                    _ => Table::new(move || names.get(), key)
                        .column(name)
                        .context_menu(menu)
                        .into(),
                }
            }
            _ => {
                let rows = match kind {
                    "List of all" => BuildRows::All,
                    _ => BuildRows::Visible,
                };
                let row = |name: &String| ListRow::new(name.clone());
                match source {
                    Source::Store => Rows::from_store(&self.stores[team], key, row)
                        .build_rows(rows)
                        .context_menu(menu)
                        .into(),
                    Source::Signal => Rows::from_items(self.listed[team])
                        .build_rows(rows)
                        .context_menu(menu)
                        .into(),
                    _ => Rows::new(move || names.get(), key, row)
                        .build_rows(rows)
                        .context_menu(menu)
                        .into(),
                }
            }
        };
        match source {
            Source::Key => view.key(format!("team {team}")),
            _ => view,
        }
    }
}

/// Every kind of rows, on a backend with tables (`true`) and without, from
/// every source it takes.
fn collections() -> Vec<(&'static str, bool, Source)> {
    let mut all = Vec::new();
    for tables in [false, true] {
        for kind in ["List of all", "List of visible", "Table", "Sidebar"] {
            for source in [Source::Store, Source::Signal, Source::Closure, Source::Key] {
                let own = matches!(source, Source::Closure | Source::Key);
                if kind != "Sidebar" || own {
                    all.push((kind, tables, source));
                }
            }
        }
    }
    all
}

/// The team in a view that is built again with it and with what is around.
fn teams(kind: &'static str, tables: bool, source: Source) -> (HeadlessUi, Teams) {
    let slot = Rc::new(RefCell::new(None));
    let to = slot.clone();
    let window = Window::new("Teams", move || {
        let app = Teams::new();
        *to.borrow_mut() = Some(app.clone());
        Dyn::new(move || app.view(kind, source)).into()
    });
    let mut caps = headless_capabilities();
    caps.tables = tables;
    let app = App::new().window(window.size(480.0, 400.0));
    let mut ui = HeadlessUi::with_capabilities(app, caps);
    ui.flush();
    let app = slot.borrow_mut().take().expect("built");
    (ui, app)
}

/// The native tables on screen.
fn native_tables(ui: &HeadlessUi) -> Vec<WidgetId> {
    let tables = ui.widgets.iter();
    let tables = tables.filter(|(_, w)| w.kind == WidgetKind::Table);
    tables.map(|(id, _)| *id).collect()
}

/// [`open_on`], where the row may be one of a native table.
fn open_row(ui: &mut HeadlessUi, title: &str) -> u64 {
    for table in native_tables(ui) {
        let at = (0..ui.table(table).count).find(|at| {
            let row = ui.table(table).row(*at);
            row.is_some_and(|row| row.cells[0].text == title)
        });
        if at.is_some() {
            assert!(ui.context_click_row(table, at));
            return opening(ui).expect("a menu");
        }
    }
    open_on(ui, title).1
}

/// "Remove" never goes to another team's row of the same key, though the menu
/// reads the same there: a menu goes on only with what is certainly the same
/// collection.
#[test]
fn a_menu_does_not_go_to_another_collection() {
    for (kind, tables, source) in collections() {
        let at = format!("{kind}, tables {tables}, {source:?}");
        // The same team in a new build: only a closure cannot tell.
        let (mut ui, app) = teams(kind, tables, source);
        let first = open_row(&mut ui, "ada");
        for build in 1..3 {
            app.around.set(build);
            ui.flush();
        }
        if source == Source::Closure {
            assert_eq!(opening(&ui), None, "{at}");
        } else {
            assert_eq!(opening(&ui), Some(first), "{at}");
            ui.choose_context_menu_item(&["Remove"]).unwrap();
            assert_eq!(*app.log.borrow(), ["0: ada 2"], "{at}");
        }

        // The other team.
        let (mut ui, app) = teams(kind, tables, source);
        open_row(&mut ui, "ada");
        let item = ui.context_menu_item(&["Remove"]).unwrap().id;
        app.team.set(1);
        ui.flush();
        assert_eq!(opening(&ui), None, "{at}");
        let window = ui.windows.keys().next().copied();
        ui.deliver(Event::MenuAction { item, window });
        assert!(app.log.borrow().is_empty(), "{at}");
        // Whose own menu is as ever.
        open_row(&mut ui, "ada");
        ui.choose_context_menu_item(&["Remove"]).unwrap();
        assert_eq!(*app.log.borrow(), ["1: ada 0"], "{at}");

        // A row more in the list that stays mounted: also from a closure.
        // The items of a sidebar are of what is around it.
        if kind != "Sidebar" {
            let (mut ui, app) = teams(kind, tables, source);
            let first = open_row(&mut ui, "ada");
            app.joined();
            ui.flush();
            assert_eq!(opening(&ui), Some(first), "{at}");
            ui.choose_context_menu_item(&["Remove"]).unwrap();
            assert_eq!(*app.log.borrow(), ["0: ada 0"], "{at}");
        }
    }
}

/// The key of a scope that stands for the list is the list's.
#[test]
fn a_key_of_a_scope_around_a_list_is_its_own() {
    let (mut ui, turn) = built_again(|now| {
        let menu = |_| Menu::new("").item(MenuItem::new("Go", || {}));
        let rows = Rows::new(|| vec!["ada"], |t| *t, |t| ListRow::new(*t));
        let small = ControlSizeScope::new(ControlSize::Small, rows.context_menu(menu));
        small.key(format!("team {}", now / 10))
    });
    let (_, first) = open_on(&mut ui, "ada");
    for now in [1, 2] {
        turn.set(now);
        ui.flush();
        assert_eq!(opening(&ui), Some(first), "{now}");
    }
    turn.set(10);
    ui.flush();
    assert_eq!(opening(&ui), None);
}

/// The key is the list's own. One further up says which of its siblings that
/// view is, and nothing of where a list in it has its rows from.
#[test]
fn a_key_further_up_does_not_tell_the_collection() {
    let (mut ui, turn) = built_again(|_| {
        let menu = |_| Menu::new("").item(MenuItem::new("Go", || {}));
        let rows = Rows::new(|| vec!["ada"], |t| *t, |t| ListRow::new(*t));
        Column::new().child(rows.context_menu(menu)).key("people")
    });
    let (row, _) = open_on(&mut ui, "ada");
    turn.set(1);
    ui.flush();
    assert!(ui.widgets.contains_key(&row));
    assert_eq!(opening(&ui), None);
}

// ---- the menu of the rows' surface ---------------------------------------------

/// Ask for the menu of all that is selected: with the Menu key, or by a click
/// below the rows.
fn open_below(ui: &mut HeadlessUi, below: bool) -> u64 {
    if let Some(table) = native_tables(ui).first().copied() {
        assert!(match below {
            true => ui.context_click_row(table, None),
            false => ui.request_context_menu(table, 4.0, 4.0),
        });
        return opening(ui).expect("a menu");
    }
    let mut id = ui.find_by_text("ada").expect("the row");
    let mut menus = 0;
    while menus < 2 {
        id = match ui.widget(id).parent {
            NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) => p,
            other => panic!("no menu round it: {other:?}"),
        };
        menus += usize::from(ui.widget(id).context_menu);
    }
    assert!(ui.request_context_menu(id, 4.0, 4.0));
    opening(ui).expect("a menu")
}

/// The menu of the selection belongs to no row. It closes with each of the
/// rows it acts on all the same, and only with those.
#[test]
fn a_menu_opened_below_the_rows_closes_with_one_of_its_rows() {
    let changes: [Checked; 7] = [
        ("a row goes", false, |a| {
            a.store.splice(0..1, []);
        }),
        ("the other row goes", false, |a| {
            a.store.splice(1..2, []);
        }),
        ("a row is disabled", false, |a| a.disabled.set(Some("bea"))),
        ("all rows are others", false, |a| {
            a.store.splice(0..3, ["dan".to_string()]);
        }),
        ("a row of none of its own goes", true, |a| {
            a.store.splice(2..3, []);
        }),
        ("another is disabled", true, |a| a.disabled.set(Some("cyd"))),
        ("one more", true, |a| a.store.splice(0..0, ["new".into()])),
    ];
    for kind in COMPOSED {
        for (tables, below) in [(false, false), (true, false), (true, true)] {
            for (what, stays, change) in changes {
                let at = format!("{kind}, tables {tables}, below {below}: {what}");
                let (mut ui, app) = rows_on(kind, tables);
                app.selected.set(vec!["ada".into(), "bea".into()]);
                ui.flush();
                let first = open_below(&mut ui, below);
                change(&app);
                ui.flush();
                assert_eq!(opening(&ui), stays.then_some(first), "{at}");
                if stays {
                    assert_eq!(choose(&mut ui, &app), "ada+bea 0", "{at}");
                }
                assert!(app.log.borrow().is_empty(), "{at}");
            }
        }
    }
}

/// So does the menu of a row of a native table, which no build of a view
/// tells of its rows.
#[test]
fn a_menu_of_a_native_row_closes_with_one_of_its_rows() {
    let changes: [Change; 3] = [
        ("its row goes", |a| {
            a.store.splice(0..1, []);
        }),
        ("the other of its rows goes", |a| {
            a.store.splice(1..2, []);
        }),
        ("the other of its rows is disabled", |a| {
            a.disabled.set(Some("bea"))
        }),
    ];
    for kind in ["List of visible", "Table"] {
        for (what, change) in changes {
            let (mut ui, app) = rows_on(kind, true);
            app.selected.set(vec!["ada".into(), "bea".into()]);
            ui.flush();
            open_row(&mut ui, "ada");
            change(&app);
            ui.flush();
            assert_eq!(opening(&ui), None, "{kind}: {what}");
        }
    }
}

/// The user chose before the change reached the screen. The choice is for the
/// rows as they are when it runs: with one of them gone or disabled by then,
/// nothing is done to the others either.
#[test]
fn a_choice_that_is_late_for_one_of_its_rows_runs_nothing() {
    let changes: [Checked; 4] = [
        ("a row goes", false, |a| {
            a.store.splice(0..1, []);
        }),
        ("the other row goes", false, |a| {
            a.store.splice(1..2, []);
        }),
        ("a row is disabled", false, |a| a.disabled.set(Some("bea"))),
        ("another is disabled", true, |a| a.disabled.set(Some("cyd"))),
    ];
    for kind in COMPOSED {
        for (tables, on_row) in [(false, false), (false, true), (true, false), (true, true)] {
            for (what, runs, change) in changes {
                let at = format!("{kind}, tables {tables}, on a row {on_row}: {what}");
                let (mut ui, app) = rows_on(kind, tables);
                app.selected.set(vec!["ada".into(), "bea".into()]);
                ui.flush();
                match on_row {
                    true => open_row(&mut ui, "ada"),
                    false => open_below(&mut ui, false),
                };
                let item = ui.context_menu_item(&["Remove"]).unwrap().id;
                let window = ui.windows.keys().next().copied();
                change(&app);
                ui.deliver(Event::MenuAction { item, window });
                ui.flush();
                let ran = std::mem::take(&mut *app.log.borrow_mut());
                // A row made of widgets is built again with the
                // others here, and until the batch ends its open menu is
                // nobody's: the choice is lost.
                let native = tables && kind != "List of all";
                let between = !native && on_row;
                let runs = runs && !between;
                let expected: &[&str] = if runs { &["ada+bea 0"] } else { &[] };
                assert_eq!(ran, expected, "{at}");
                // The menu is done with either way.
                if between {
                    continue;
                }
                ui.deliver(Event::MenuAction { item, window });
                assert!(app.log.borrow().is_empty(), "{at}");
            }
        }
    }
}

// ---- builders ------------------------------------------------------------------

/// A builder that changes what the view around its list is built from would
/// be asked again by each build it causes. It runs once for each opening, and
/// once in a batch for a rebuild around the open menu.
#[test]
fn a_builder_that_builds_its_list_again_is_done() {
    // `always`: each run changes something, or only the first does.
    for (always, stays) in [(true, false), (false, true)] {
        let (ran, seen) = (signal(0usize), signal(0usize));
        let mut ui = app(move || {
            Dyn::new(move || {
                let _ = seen.get();
                let menu = move |_| {
                    let runs = ran.get() + 1;
                    ran.set(runs);
                    // Bounded, for this to end where nothing else ends it.
                    let now = if always { runs.min(20) } else { 1 };
                    if seen.get() != now {
                        seen.set(now);
                    }
                    Menu::new("").item(MenuItem::new("Go", || {}))
                };
                Rows::new(|| vec!["ada"], |t| *t, |t| ListRow::new(*t))
                    .context_menu(menu)
                    .key("people")
            })
            .into()
        });
        let mut id = ui.find_by_text("ada").unwrap();
        while !ui.widget(id).context_menu {
            let NativeParent::SurfaceContent(up) = ui.widget(id).parent else {
                panic!("no menu round it");
            };
            id = up;
        }
        assert!(ui.request_context_menu(id, 4.0, 4.0));
        ui.flush();
        assert_eq!(ran.get(), 2, "always {always}: opened, and taken over");
        assert_eq!(opening(&ui).is_some(), stays, "always {always}");
    }
}

/// What is compared is what the user sees: with the states sent since the
/// menu was built, up to the end of the batch that shows it, and with the
/// presentation it got.
#[test]
fn an_open_menu_is_compared_as_it_is_on_screen() {
    let (asked, can) = (signal(false), signal(true));
    let (mut ui, turn) = built_again(move |now| {
        let menu = move |_| {
            asked.set(true);
            let item = MenuItem::new("Go", || {}).enabled(move || can.get());
            // What `Auto` is here.
            let presentation = match now {
                0 => MenuPresentation::Auto,
                _ => MenuPresentation::Native,
            };
            Menu::new("").item(item).presentation(presentation)
        };
        // An answer of the app's to the question, in the same batch.
        effect(move || {
            if asked.get() {
                can.set(false);
            }
        });
        Rows::new(|| vec!["ada"], |t| *t, |t| ListRow::new(*t))
            .context_menu(menu)
            .key("people")
    });
    let (_, first) = open_on(&mut ui, "ada");
    let go = |ui: &HeadlessUi| ui.context_menu_item(&["Go"]).map(|item| item.enabled);
    assert_eq!(go(&ui), Some(false), "sent before it was on screen");
    for now in 1..3 {
        turn.set(now);
        ui.flush();
        assert_eq!(opening(&ui), Some(first), "{now}");
    }
    // On screen it keeps its states, so an item that can be chosen now is
    // another.
    can.set(true);
    ui.flush();
    assert_eq!((opening(&ui), go(&ui)), (Some(first), Some(false)));
    asked.set(false);
    turn.set(3);
    ui.flush();
    assert_eq!(opening(&ui), None);
}
