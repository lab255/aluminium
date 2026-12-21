//! The owner seam (`WidgetOwner`, W6-A2): who hears an event of an owned
//! widget, for one in the app's tree and one its owner created itself, and
//! which keys go on to the window's buttons. Driven from the window: every
//! event here comes from a key press or a pointer press.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::protocol::*;
use aluminium_core::runtime::{OwnerReply, WidgetOwner};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const W: WindowId = WindowId(1);

/// Consumes the keys `takes` names, and keeps what it heard.
struct Owner {
    takes: Rc<Cell<&'static [Key]>>,
    heard: Rc<RefCell<Vec<Event>>>,
}

impl WidgetOwner for Owner {
    fn event(&self, event: Event) -> OwnerReply {
        let take = matches!(&event, Event::KeyDown { key, .. } if self.takes.get().contains(key));
        self.heard.borrow_mut().push(event);
        match take {
            true => OwnerReply::consumed(Vec::new()),
            false => Vec::new().into(),
        }
    }
}

struct Fixture {
    ui: HeadlessUi,
    takes: Rc<Cell<&'static [Key]>>,
    heard: Rc<RefCell<Vec<Event>>>,
    /// How often the default and the cancel button were pressed.
    pressed: Signal<(u32, u32)>,
}

impl Fixture {
    /// A window of `content` and a default and a cancel button.
    fn new(content: impl Fn() -> View + 'static) -> Self {
        let pressed = signal((0, 0));
        let ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
            Column::new()
                .child(content())
                .child(
                    Button::new("OK")
                        .role(ButtonRole::Default)
                        .on_click(move || pressed.update(|p| p.0 += 1)),
                )
                .child(
                    Button::new("Cancel")
                        .role(ButtonRole::Cancel)
                        .on_click(move || pressed.update(|p| p.1 += 1)),
                )
                .into()
        })));
        Fixture {
            ui,
            takes: Rc::new(Cell::new(&[])),
            heard: Rc::default(),
            pressed,
        }
    }

    fn own(&self, id: WidgetId) {
        self.ui.core().set_widget_owner(
            id,
            Some(Rc::new(Owner {
                takes: self.takes.clone(),
                heard: self.heard.clone(),
            })),
        );
    }

    /// Press `key`; the keys the owner heard since the last call.
    fn press(&mut self, key: Key) -> Vec<Key> {
        self.ui.press_key(W, key, Modifiers::NONE);
        let heard = std::mem::take(&mut *self.heard.borrow_mut());
        heard
            .iter()
            .filter_map(|e| match e {
                Event::KeyDown { key, .. } => Some(*key),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn an_owned_surface_in_the_tree_answers_for_its_keys() {
    let app_keys = Rc::new(RefCell::new(Vec::new()));
    let app_takes = Rc::new(Cell::new(false));
    let (keys, takes) = (app_keys.clone(), app_takes.clone());
    let mut f = Fixture::new(move || {
        let (keys, takes) = (keys.clone(), takes.clone());
        Surface::new()
            .width(80.0)
            .height(40.0)
            .focusable(true)
            .on_key_press(move |key, _| {
                keys.borrow_mut().push(key);
                takes.get()
            })
            .into()
    });
    let id = f.ui.only(WidgetKind::Surface);
    f.own(id);
    // Its owner registered, the window still checks out against the tree.
    f.ui.flush();
    f.ui.focus(id);
    let focused = Event::FocusChanged { id, focused: true };
    assert!(f.heard.borrow().contains(&focused), "every event of it");

    // Not consumed: the owner hears it after the app, then the button.
    assert_eq!(f.press(Key::Enter), [Key::Enter]);
    assert_eq!(*app_keys.borrow(), [Key::Enter]);
    assert_eq!(f.pressed.get(), (1, 0));
    // The owner consumes Return and Escape: neither button fires.
    f.takes.set(&[Key::Enter, Key::Escape]);
    assert_eq!(f.press(Key::Enter), [Key::Enter]);
    assert_eq!(f.press(Key::Escape), [Key::Escape]);
    assert_eq!(f.pressed.get(), (1, 0));
    // One claim does not outlive its key.
    f.takes.set(&[]);
    f.press(Key::Escape);
    assert_eq!(f.pressed.get(), (1, 1));
    // The app's own handler consumed it: the owner does not hear of it.
    app_takes.set(true);
    assert_eq!(f.press(Key::Enter), []);
    assert_eq!(f.pressed.get(), (1, 1));
}

#[test]
fn an_owned_surface_in_the_tree_hears_the_pointer_after_the_app() {
    let presses = signal(0);
    let mut f = Fixture::new(move || {
        Surface::new()
            .width(80.0)
            .height(40.0)
            .on_pointer(move |e: PointerEvent| {
                if e.phase == PointerPhase::Down {
                    presses.update(|n| *n += 1);
                }
            })
            .into()
    });
    let id = f.ui.only(WidgetKind::Surface);
    f.own(id);
    let at = f.ui.absolute_frame(id);
    f.ui.pointer_down(W, at.x + 3.0, at.y + 3.0, PointerButton::Primary);
    f.ui.pointer_up(W, at.x + 3.0, at.y + 3.0, PointerButton::Primary);
    assert_eq!(presses.get(), 1);
    let phases: Vec<PointerPhase> = f
        .heard
        .borrow()
        .iter()
        .filter_map(|e| match e {
            Event::Pointer(p) => Some(p.phase),
            _ => None,
        })
        .collect();
    assert_eq!(phases, [PointerPhase::Down, PointerPhase::Up]);
}

/// `WAVE6.md` §6.4: Return and Escape belong to a grid's program, so the
/// default and cancel buttons do not fire; a read-only grid passes them on.
#[test]
fn a_cell_grid_keeps_return_and_escape_from_the_buttons_while_it_takes_input() {
    let mut f = Fixture::new(|| Column::new().into());
    let id = f.ui.core().reserve_widget_id(NativeParent::Window(W));
    f.own(id);
    f.ui.apply_mutations(vec![
        Mutation::Create {
            id,
            kind: WidgetKind::CellGrid,
            parent: NativeParent::Window(W),
            props: vec![Prop::CellInput(true)],
            before: None,
        },
        Mutation::SetFrame {
            id,
            frame: Rect::new(0.0, 0.0, 200.0, 100.0),
        },
    ]);
    f.ui.focus(id);
    f.takes.set(&[Key::Enter, Key::Escape]);
    assert_eq!(f.press(Key::Enter), [Key::Enter]);
    assert_eq!(f.press(Key::Escape), [Key::Escape]);
    assert_eq!(f.pressed.get(), (0, 0));
    // What it can type is text, never also a key.
    assert_eq!(f.press(Key::Character('a')), []);
    // Read-only: the grid's owner takes neither, and both go on.
    f.takes.set(&[]);
    f.ui.apply_mutations(vec![Mutation::SetProp {
        id,
        prop: Prop::CellInput(false),
    }]);
    f.press(Key::Enter);
    f.press(Key::Escape);
    assert_eq!(f.pressed.get(), (1, 1));
}

// ---------------------------------------------------------------------------
// The window of a widget outside the tree

const W2: WindowId = WindowId(2);

/// Runs what it is given on every event, as an owner's callbacks do.
struct Acts<F>(F);

impl<F: Fn(&Event)> WidgetOwner for Acts<F> {
    fn event(&self, event: Event) -> OwnerReply {
        (self.0)(&event);
        OwnerReply::default()
    }
}

fn two_windows() -> HeadlessUi {
    let window = |title: &str| {
        Window::new(title, || Column::new().child(Button::new("Beneath")).into()).size(400.0, 300.0)
    };
    let mut caps = aluminium_core::headless::headless_capabilities();
    caps.modal_surfaces = false;
    HeadlessUi::with_capabilities(App::new().window(window("one")).window(window("two")), caps)
}

/// Create a widget outside the tree in `parent`, owned by `act`.
fn create(
    ui: &mut HeadlessUi,
    kind: WidgetKind,
    parent: NativeParent,
    props: Vec<Prop>,
    act: impl Fn(&Event) + 'static,
) -> WidgetId {
    let id = ui.core().reserve_widget_id(parent);
    ui.core().set_widget_owner(id, Some(Rc::new(Acts(act))));
    ui.apply_mutations(vec![
        Mutation::Create {
            id,
            kind,
            parent,
            props,
            before: None,
        },
        Mutation::SetFrame {
            id,
            frame: Rect::new(0.0, 0.0, 200.0, 100.0),
        },
    ]);
    id
}

/// A key in a grid of the second window: its owner's callback opens a file
/// dialog there, as a handler of the app's would.
#[test]
fn an_owners_callback_runs_in_the_window_of_its_widget() {
    let mut ui = two_windows();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    let grid = create(
        &mut ui,
        WidgetKind::CellGrid,
        NativeParent::Window(W2),
        vec![Prop::CellInput(true)],
        move |e| {
            if let Event::KeyDown { .. } = e {
                let asked = try_open_file_dialog(FileDialogOptions::default(), |_| {});
                log.borrow_mut()
                    .push((WindowHandle::current().map(|w| w.id()), asked.is_ok()));
            }
        },
    );
    ui.focus(grid);
    ui.press_key(W2, Key::Enter, Modifiers::NONE);
    assert_eq!(*seen.borrow(), [(Some(W2), true)]);
    let asked: Vec<WindowId> = ui.file_dialogs.values().map(|d| d.window).collect();
    assert_eq!(asked, [W2]);
}

/// An editor inside a surface inside a cell of a table of the second
/// window is in that window too.
#[test]
fn an_owner_of_a_widget_hosted_at_any_depth_runs_in_its_window() {
    let mut ui = two_windows();
    let model = TableModel::new(vec![TableColumnSpec::new(ColumnId(1), "Name", 200.0)], 24.0);
    let table = create(
        &mut ui,
        WidgetKind::Table,
        NativeParent::Window(W2),
        vec![Prop::TableModel(Box::new(model))],
        |_| {},
    );
    ui.apply_mutations(vec![
        Mutation::EditRows {
            id: table,
            revision: 1,
            edit: RowEdit::Reset {
                count: 1,
                held: Vec::new(),
            },
            anchor: AnchorRule::Start,
        },
        Mutation::PutRows {
            id: table,
            rows: vec![TableRow::new(
                RowId(1),
                0,
                24.0,
                vec![TableCell::text("row")],
            )],
        },
    ]);
    let cell = CellKey::new(table, RowId(1), ColumnId(1), 1);
    let cell = NativeParent::TableCell(cell);
    let surface = create(&mut ui, WidgetKind::Surface, cell, Vec::new(), |_| {});
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    let editor = create(
        &mut ui,
        WidgetKind::TextInput,
        NativeParent::SurfaceContent(surface),
        Vec::new(),
        move |e| {
            if let Event::TextEdited(_) = e {
                log.borrow_mut()
                    .push(WindowHandle::current().map(|w| w.id()));
            }
        },
    );
    ui.focus(editor);
    ui.compose_text(editor, "a");
    assert_eq!(*seen.borrow(), [Some(W2)]);
}

/// A popover a grid's owner opens takes the focus, and closing it gives the
/// focus back to the grid, as to a widget of the tree. One the user has
/// left for the grid does not take it from there.
#[test]
fn a_popover_opened_from_an_owned_widget_gives_the_focus_back_to_it() {
    let mut ui = two_windows();
    let shown: Rc<RefCell<Option<OverlayHandle>>> = Rc::default();
    let slot = shown.clone();
    let grid = create(
        &mut ui,
        WidgetKind::CellGrid,
        NativeParent::Window(W2),
        vec![Prop::CellInput(true)],
        move |e| {
            if let Event::KeyDown {
                key: Key::Enter, ..
            } = e
            {
                *slot.borrow_mut() =
                    Some(Popover::new(|| TextInput::new().test_id("field").into()).show());
            }
        },
    );
    ui.focus(grid);
    ui.press_key(W2, Key::Enter, Modifiers::NONE);
    let field = ui.find_by_test_id("field").expect("shown in the window");
    assert_eq!(ui.window_of(field), W2);
    ui.focus(field);
    ui.press_key(W2, Key::Escape, Modifiers::NONE);
    assert!(ui.find_by_test_id("field").is_none(), "closed");
    assert_eq!(ui.focused(), Some(grid));

    // Another of its widgets has the focus when it closes: it keeps it.
    let other = create(
        &mut ui,
        WidgetKind::CellGrid,
        NativeParent::Window(W2),
        vec![Prop::CellInput(true)],
        |_| {},
    );
    ui.press_key(W2, Key::Enter, Modifiers::NONE);
    ui.focus(other);
    let handle = shown.borrow_mut().take().expect("open");
    handle.close();
    ui.flush();
    assert!(ui.find_by_test_id("field").is_none(), "closed");
    assert_eq!(ui.focused(), Some(other));
}

/// The widget is destroyed and its owner removed while a popover it opened
/// is up: closing that gives the focus to nothing, not to a dead widget.
#[test]
fn a_destroyed_opener_is_not_given_the_focus() {
    let mut ui = two_windows();
    let grid = create(
        &mut ui,
        WidgetKind::CellGrid,
        NativeParent::Window(W2),
        vec![Prop::CellInput(true)],
        |e| {
            if let Event::KeyDown {
                key: Key::Enter, ..
            } = e
            {
                Popover::new(|| TextInput::new().test_id("field").into()).show();
            }
        },
    );
    ui.focus(grid);
    ui.press_key(W2, Key::Enter, Modifiers::NONE);
    let field = ui.find_by_test_id("field").expect("shown");
    ui.focus(field);
    ui.core().set_widget_owner(grid, None);
    ui.apply_mutations(vec![Mutation::Destroy { id: grid }]);
    ui.press_key(W2, Key::Escape, Modifiers::NONE);
    assert!(ui.find_by_test_id("field").is_none(), "closed");
    assert_eq!(ui.focused(), None);
}

/// What an owned widget holds is its owner's at any depth, owned itself or
/// not: the check against the document leaves all of it out.
#[test]
fn what_is_nested_in_an_owned_widget_is_not_looked_for_in_the_document() {
    let mut ui = two_windows();
    let outer = create(
        &mut ui,
        WidgetKind::Surface,
        NativeParent::Window(W),
        Vec::new(),
        |_| {},
    );
    let mut parent = NativeParent::SurfaceContent(outer);
    for kind in [WidgetKind::Surface, WidgetKind::Surface, WidgetKind::Label] {
        let id = ui.core().reserve_widget_id(parent);
        ui.apply_mutations(vec![
            Mutation::Create {
                id,
                kind,
                parent,
                props: Vec::new(),
                before: None,
            },
            Mutation::SetFrame {
                id,
                frame: Rect::new(0.0, 0.0, 10.0, 10.0),
            },
        ]);
        parent = NativeParent::SurfaceContent(id);
    }
    ui.flush();
}

// ---------------------------------------------------------------------------
// A press in one window, released in another

/// Released at the same place in window 2, a press in window 1 clicks
/// nothing, and no later release completes it (Astra round 3).
#[test]
fn a_release_in_another_window_clicks_nothing() {
    let mut ui = two_windows();
    let heard = Rc::new(RefCell::new(Vec::new()));
    let log = heard.clone();
    let mut model = TableModel::new(vec![TableColumnSpec::new(ColumnId(1), "Name", 200.0)], 24.0);
    model.selection = TableSelection::Single;
    model.activation = RowActivation::SingleClick;
    let table = create(
        &mut ui,
        WidgetKind::Table,
        NativeParent::Window(W),
        vec![Prop::TableModel(Box::new(model))],
        move |e| {
            if let Event::RowSelectionChanged { .. } | Event::RowsActivated { .. } = e {
                log.borrow_mut().push(e.clone());
            }
        },
    );
    ui.apply_mutations(vec![Mutation::EditRows {
        id: table,
        revision: 1,
        edit: RowEdit::Reset {
            count: 3,
            held: Vec::new(),
        },
        anchor: AnchorRule::Start,
    }]);
    let (x, y) = (50.0, 30.0);
    assert_eq!(ui.hit_test(W, x, y), Some(table));
    ui.pointer_down(W, x, y, PointerButton::Primary);
    ui.pointer_up(W2, x, y, PointerButton::Primary);
    ui.pointer_up(W, x, y, PointerButton::Primary);
    assert_eq!(*heard.borrow(), []);
    // A press whose release never came does not outlive the next press,
    // here on nothing.
    ui.pointer_down(W, x, y, PointerButton::Primary);
    assert_eq!(
        ui.pointer_down(W2, 390.0, 290.0, PointerButton::Primary),
        None
    );
    ui.pointer_up(W, x, y, PointerButton::Primary);
    assert_eq!(*heard.borrow(), []);
    ui.pointer_down(W, x, y, PointerButton::Primary);
    ui.pointer_up(W, x, y, PointerButton::Primary);
    assert_eq!(heard.borrow().len(), 2, "selected and activated");
}

/// The same for what else a press clicks: a clickable surface (a themed
/// button, a list's action row). A native button and a cell grid take
/// nothing from the window-level pointer, and a list selects on the press.
#[test]
fn a_surface_pressed_in_one_window_is_not_clicked_by_a_release_in_another() {
    let clicks = signal(0);
    let window = move |title: &str| {
        Window::new(title, move || {
            Surface::new()
                .width(80.0)
                .height(40.0)
                .on_click(move || clicks.update(|n| *n += 1))
                .into()
        })
        .size(200.0, 100.0)
    };
    let mut ui = HeadlessUi::new(App::new().window(window("one")).window(window("two")));
    ui.pointer_down(W, 20.0, 20.0, PointerButton::Primary);
    ui.pointer_up(W2, 20.0, 20.0, PointerButton::Primary);
    ui.pointer_up(W, 20.0, 20.0, PointerButton::Primary);
    assert_eq!(clicks.get(), 0);
    ui.pointer_down(W, 20.0, 20.0, PointerButton::Primary);
    ui.pointer_up(W, 20.0, 20.0, PointerButton::Primary);
    assert_eq!(clicks.get(), 1);
}
