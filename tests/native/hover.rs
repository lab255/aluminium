//! What a pointer hovers ("A hoverable surface is hovered while ..." in
//! `docs/BACKEND_CONTRACT.md`), the same cases on every backend that uses this
//! file. [`Pointer`] is the backend's side.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::components::shell::{AlertAction, Dialog};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::Prop;
use aluminium_core::view::OverlayPlacement;
use aluminium_core::{Insets, Length, WidgetId};

/// A driver, and its pointer.
pub trait Pointer: BackendTestDriver {
    /// Whether a hover comes back as what covered the surface goes, or the
    /// surface is hoverable and shown again. Otherwise the next move brings it.
    /// As a modal surface goes it comes back at once everywhere.
    const COMES_BACK_STILL: bool;
    fn start(app: App) -> Self;
    /// The pointer goes to a place in widget `id`, which may be beside it.
    fn go(&mut self, id: WidgetId, x: f32, y: f32);
    fn set(&mut self, id: WidgetId, prop: Prop);
    /// Time passes until everything is told, however slow the machine is.
    fn settle(&mut self);
}

type Told = Vec<(&'static str, bool)>;
type Close = Box<dyn Fn()>;

thread_local! {
    static TOLD: RefCell<Told> = const { RefCell::new(Vec::new()) };
    /// Whether what covers the cards is to come or to go.
    static COVER: Cell<Option<bool>> = const { Cell::new(None) };
    static CLOSE: RefCell<Option<Close>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Cover {
    /// A surface raised over them, which takes the pointer.
    Sibling,
    /// An overlay with a panel that does.
    Overlay,
    /// An in-window dialog.
    Dialog,
    /// A surface raised over them, which lets the pointer through.
    Glass,
}

fn card(name: &'static str, inside: impl Into<View>) -> Surface {
    Surface::new()
        .padding(24.0)
        .test_id(name)
        .on_hover(move |on| TOLD.with(|told| told.borrow_mut().push((name, on))))
        .child(inside)
}

/// What the pointer finds at first, at the left: the outer card, the inner in
/// it, and two buttons in that, one disabled.
fn app(cover: Cover) -> App {
    let content = move || {
        let down = signal(true);
        let show = move || {
            let close: Close = match cover {
                Cover::Overlay => {
                    let panel = || Surface::new().width(400.0).height(300.0).on_click(|| {});
                    let panel = move || panel().child(Text::new("Over it")).into();
                    let overlay = show_overlay(OverlayPlacement::Fill, panel);
                    Box::new(move || overlay.close())
                }
                Cover::Dialog => {
                    let dialog = Dialog::new("Sure", || Text::new("Really?"));
                    let dialog = dialog.action(AlertAction::cancel()).show();
                    Box::new(move || dialog.close())
                }
                Cover::Sibling | Cover::Glass => {
                    down.set(false);
                    Box::new(move || down.set(true))
                }
            };
            CLOSE.with(|c| *c.borrow_mut() = Some(close));
        };
        // In an event of its own, with the pointer still.
        let turn = move || match COVER.take() {
            Some(true) => show(),
            Some(false) => CLOSE.with(|c| c.borrow_mut().take()).expect("a cover")(),
            None => {}
        };
        interval(30, turn).detach();
        let controls = Column::new()
            .gap(16.0)
            .child(Button::new("Inside").test_id("inside"))
            .child(Button::new("Off").enabled(false).test_id("off"));
        let up = Insets {
            top: Length::Points(-120.0),
            ..Insets::all(0.0)
        };
        let over = Surface::new().width(200.0).height(120.0).margin(up);
        let over = over.hidden(move || down.get());
        let over = match cover {
            Cover::Glass => over,
            _ => over.on_click(|| {}),
        };
        Column::new()
            .align(Align::Start)
            .child(card("outer", card("inner", controls)))
            .child(over)
            .child(Surface::new().width(60.0).height(30.0).test_id("elsewhere"))
            .into()
    };
    App::new().window(Window::new("Hover", content).size(500.0, 420.0))
}

fn wait_for<P: Pointer>(pointer: &mut P, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        let told = || TOLD.with(|told| told.borrow().clone());
        let waited = start.elapsed();
        assert!(waited < Duration::from_secs(10), "told: {:?}", told());
        pointer.pump(Duration::from_millis(10));
    }
}

struct Scene<P> {
    pointer: P,
    headless: HeadlessUi,
    at: f32,
}

impl<P: Pointer> Scene<P> {
    fn new(cover: Cover) -> Self {
        // The same ids, by name.
        let headless = HeadlessUi::new(app(cover));
        let pointer = P::start(app(cover));
        let mut scene = Scene {
            pointer,
            headless,
            at: 20.0,
        };
        scene.away();
        scene
    }

    fn id(&self, name: &str) -> WidgetId {
        self.headless.find_by_test_id(name).expect(name)
    }

    /// What was told meanwhile, hovers that ended by name.
    fn told(&mut self) -> Told {
        self.pointer.settle();
        let mut told = TOLD.with(|told| told.take());
        if told.iter().all(|(_, on)| !on) {
            told.sort();
        }
        told
    }

    fn to(&mut self, name: &str, x: f32, y: f32) -> Told {
        let id = self.id(name);
        self.pointer.go(id, x, y);
        self.told()
    }

    /// On the button in the inner card, each time at another place of it.
    fn inside(&mut self) -> Told {
        self.at = if self.at < 30.0 { self.at + 1.0 } else { 20.0 };
        self.to("inside", self.at, 10.0)
    }

    fn away(&mut self) -> Told {
        self.to("outer", 480.0, 400.0)
    }

    fn cover(&mut self, comes: bool) -> Told {
        COVER.set(Some(comes));
        // The app's turn, which may be late.
        wait_for(&mut self.pointer, || COVER.get().is_none());
        self.told()
    }

    fn set(&mut self, name: &str, prop: Prop) -> Told {
        let id = self.id(name);
        self.pointer.set(id, prop);
        self.told()
    }
}

const BOTH: [(&str, bool); 2] = [("outer", true), ("inner", true)];
const NEITHER: [(&str, bool); 2] = [("inner", false), ("outer", false)];
const NOTHING: [(&str, bool); 0] = [];

/// Onto a control, enabled or not, hovers what it is in, the outermost first.
/// Between a surface and what is in it nothing is told.
pub fn straight_onto_a_control_inside<P: Pointer>() {
    let mut on = Scene::<P>::new(Cover::Sibling);
    for name in ["inside", "off"] {
        assert_eq!(on.to(name, 20.0, 10.0), BOTH, "onto {name}");
        assert_eq!(on.to("inner", 5.0, 5.0), NOTHING, "{name} to the inner");
        assert_eq!(on.to(name, 22.0, 10.0), NOTHING, "back onto {name}");
        let outer = on.to("outer", 5.0, 5.0);
        assert_eq!(outer, [("inner", false)], "{name} to the outer");
        assert_eq!(on.to(name, 20.0, 10.0), [("inner", true)], "onto {name}");
        assert_eq!(on.away(), NEITHER, "away from {name}");
    }
}

fn covered<P: Pointer>(cover: Cover) {
    let mut on = Scene::<P>::new(cover);
    assert_eq!(on.inside(), BOTH, "{cover:?}: onto the button");
    assert_eq!(on.cover(true), NEITHER, "{cover:?}: it comes");
    assert_eq!(on.inside(), NOTHING, "{cover:?}: a move over it");
    on.away();
    assert_eq!(on.inside(), NOTHING, "{cover:?}: over it again");
    // Back at once or with the next move, and once. A dialog is modal.
    let (still, moved) = match P::COMES_BACK_STILL || cover == Cover::Dialog {
        true => (BOTH.to_vec(), vec![]),
        false => (vec![], BOTH.to_vec()),
    };
    assert_eq!(on.cover(false), still, "{cover:?}: it goes");
    assert_eq!(on.inside(), moved, "{cover:?}: a move after it");
    assert_eq!(on.away(), NEITHER, "{cover:?}: away");
}

/// What something covers at that place is not hovered: neither when the
/// pointer comes there, nor any more when the cover does.
pub fn under_a_sibling<P: Pointer>() {
    covered::<P>(Cover::Sibling);
}

pub fn under_an_overlay<P: Pointer>() {
    covered::<P>(Cover::Overlay);
}

pub fn under_a_dialog<P: Pointer>() {
    covered::<P>(Cover::Dialog);
}

/// What lets the pointer through covers nothing.
pub fn under_what_lets_the_pointer_through<P: Pointer>() {
    let mut on = Scene::<P>::new(Cover::Glass);
    assert_eq!(on.inside(), BOTH, "onto the button");
    assert_eq!(on.cover(true), NOTHING, "it comes");
    assert_eq!(on.inside(), NOTHING, "a move");
    assert_eq!(on.away(), NEITHER, "away");
    assert_eq!(on.inside(), BOTH, "onto it under that");
}

/// While a modal surface is up that covers nothing of them, they are not
/// hovered: neither when the pointer comes there, nor any more when the modal
/// surface does. As that goes they are at once, if the pointer is there.
pub fn behind_a_modal_surface_elsewhere<P: Pointer>() {
    let mut on = Scene::<P>::new(Cover::Sibling);
    on.set("elsewhere", Prop::Modal(true));
    assert_eq!(on.inside(), NOTHING, "onto the button");
    assert_eq!(on.to("outer", 5.0, 5.0), NOTHING, "onto the surface");
    on.away();
    on.set("elsewhere", Prop::Modal(false));
    assert_eq!(on.inside(), BOTH, "without it");
    for round in 1..=2 {
        let came = on.set("elsewhere", Prop::Modal(true));
        assert_eq!(came, NEITHER, "{round}: it comes");
        assert_eq!(on.inside(), NOTHING, "{round}: a move");
        let gone = on.set("elsewhere", Prop::Modal(false));
        assert_eq!(gone, BOTH, "{round}: it goes");
        assert_eq!(on.inside(), NOTHING, "{round}: a move after it");
    }
    assert_eq!(on.away(), NEITHER, "away");
    // The pointer comes while it is up, and then is elsewhere.
    on.set("elsewhere", Prop::Modal(true));
    assert_eq!(on.inside(), NOTHING, "onto the button behind it");
    let gone = on.set("elsewhere", Prop::Modal(false));
    assert_eq!(gone, BOTH, "it goes under the pointer");
    assert_eq!(on.set("elsewhere", Prop::Modal(true)), NEITHER, "again");
    assert_eq!(on.away(), NOTHING, "away behind it");
    let gone = on.set("elsewhere", Prop::Modal(false));
    assert_eq!(gone, NOTHING, "it goes, the pointer is elsewhere");
}

/// An app that shows a dialog as a hover starts and closes it as that ends
/// flickers, for the one brings the other. It goes on all the same: each
/// change has its turn, and none is told inside another without end.
pub fn a_dialog_while_hovered<P: Pointer>() {
    fn app() -> App {
        let content = || {
            let close: Rc<RefCell<Option<Close>>> = Rc::default();
            let hover = move |on| {
                TOLD.with(|told| told.borrow_mut().push(("card", on)));
                let before = close.take();
                if on {
                    let dialog = Dialog::new("Sure", || Text::new("Really?"));
                    let dialog = dialog.action(AlertAction::cancel()).show();
                    *close.borrow_mut() = Some(Box::new(move || dialog.close()));
                } else if let Some(close) = before {
                    close();
                }
            };
            let card = Surface::new().width(200.0).height(100.0).on_hover(hover);
            let card = card.test_id("card").child(Text::new("Card"));
            Column::new().align(Align::Start).child(card).into()
        };
        App::new().window(Window::new("Flicker", content).size(500.0, 420.0))
    }
    let card = HeadlessUi::new(app()).find_by_test_id("card").unwrap();
    let mut pointer = P::start(app());
    pointer.go(card, 480.0, 400.0);
    pointer.settle();
    TOLD.with(|told| told.take());
    pointer.go(card, 20.0, 20.0);
    // Round once, and again. It is never over while the pointer is there.
    wait_for(&mut pointer, || TOLD.with(|told| told.borrow().len() >= 4));
    pointer.go(card, 480.0, 400.0);
    pointer.settle();
    let told = TOLD.with(|told| told.take());
    let turns = told.iter().enumerate();
    let in_turn = turns
        .into_iter()
        .all(|(n, (_, on))| *on == n.is_multiple_of(2));
    assert!(in_turn && told.len().is_multiple_of(2), "{told:?}");
}

/// A surface that hides, or is not hoverable any more, is not hovered.
pub fn hidden_or_not_hoverable<P: Pointer>() {
    let hoverable = [Prop::Hoverable(false), Prop::Hoverable(true)];
    let hidden = [Prop::Hidden(true), Prop::Hidden(false)];
    let outer = vec![("outer", false)];
    for ([off, back], ends) in [(hoverable, outer), (hidden, NEITHER.to_vec())] {
        let starts: Told = ends.iter().rev().map(|(name, _)| (*name, true)).collect();
        let mut on = Scene::<P>::new(Cover::Sibling);
        assert_eq!(on.inside(), BOTH, "{off:?}: onto the button");
        assert_eq!(on.set("outer", off.clone()), ends, "{off:?}");
        assert_eq!(on.inside(), NOTHING, "{off:?}: a move");
        // At once, or with the next move where the system says nothing of a
        // pointer that is still.
        let mut told = on.set("outer", back.clone());
        if P::COMES_BACK_STILL {
            assert_eq!(told, starts, "{back:?}");
        }
        told.extend(on.inside());
        assert_eq!(told, starts, "{back:?}: and a move");
        assert_eq!(on.away(), NEITHER, "{back:?}: away");
    }
}
