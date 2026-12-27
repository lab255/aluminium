//! A menu that is open while what it was opened on is built again (W6-Q).
//!
//! The user sees a snapshot. Where the new menu, for the rows the open one was
//! opened on, reads the same, it stays open and runs the new handlers. Where
//! it reads otherwise, or one of its rows is gone, it closes.

mod common;
use aluminium_core::components::content::{
    BuildRows, Cell, List as Rows, ListRow, Table, TableColumn,
};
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
    caps.tables = false;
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
            .into()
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
            return rows.into();
        }
        let menu = |_| Menu::new("").item(MenuItem::new("Go", || {}));
        rows.context_menu(menu).into()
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
