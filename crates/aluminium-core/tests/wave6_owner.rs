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
    let id = f.ui.core().reserve_widget_id();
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
