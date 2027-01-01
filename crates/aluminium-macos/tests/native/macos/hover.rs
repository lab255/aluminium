//! What the pointer hovers (`tests/native/hover.rs`), with moves made for our
//! own window: the real pointer stays where it is.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::components::shell::{AlertAction, Dialog};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, PointerButton, Prop};
use aluminium_core::view::OverlayPlacement;
use aluminium_core::{WidgetId, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2::rc::Retained;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
use objc2_foundation::NSPoint;

use super::common::{driver, make_key, wait_for};

#[path = "../../../../../tests/native/hover.rs"]
mod shared;

pub const TESTS: &[(&str, fn())] = &[
    (
        "hover::straight_onto_a_control_inside",
        shared::straight_onto_a_control_inside::<MacosTestDriver>,
    ),
    (
        "hover::under_a_sibling",
        shared::under_a_sibling::<MacosTestDriver>,
    ),
    (
        "hover::under_an_overlay",
        shared::under_an_overlay::<MacosTestDriver>,
    ),
    (
        "hover::under_a_dialog",
        shared::under_a_dialog::<MacosTestDriver>,
    ),
    (
        "hover::under_what_lets_the_pointer_through",
        shared::under_what_lets_the_pointer_through::<MacosTestDriver>,
    ),
    (
        "hover::behind_a_modal_surface_elsewhere",
        shared::behind_a_modal_surface_elsewhere::<MacosTestDriver>,
    ),
    (
        "hover::a_dialog_while_hovered",
        shared::a_dialog_while_hovered::<MacosTestDriver>,
    ),
    (
        "hover::hidden_or_not_hoverable",
        shared::hidden_or_not_hoverable::<MacosTestDriver>,
    ),
    (
        "hover::a_tracking_area_is_only_its_rectangle",
        a_tracking_area_is_only_its_rectangle,
    ),
    (
        "hover::an_enter_may_say_where_the_pointer_was",
        an_enter_may_say_where_the_pointer_was,
    ),
    (
        "hover::a_move_begins_a_hover_appkit_says_nothing_of",
        a_move_begins_a_hover_appkit_says_nothing_of,
    ),
    (
        "hover::a_hover_appkit_says_nothing_of_ends",
        a_hover_appkit_says_nothing_of_ends,
    ),
    (
        "hover::a_hover_goes_on_when_its_enter_or_an_old_exit_comes_late",
        a_hover_goes_on_when_its_enter_or_an_old_exit_comes_late,
    ),
    (
        "hover::a_move_with_a_button_down_begins_no_hover",
        a_move_with_a_button_down_begins_no_hover,
    ),
];

const WINDOW: WindowId = WindowId(1);

impl shared::Pointer for MacosTestDriver {
    const COMES_BACK_STILL: bool = false;

    fn start(app: App) -> Self {
        let mut driver = driver(app);
        make_key(&mut driver, WINDOW);
        driver
    }

    fn go(&mut self, id: WidgetId, x: f32, y: f32) {
        let view = self.view(id).expect("its view");
        let content = self.window(WINDOW).unwrap().contentView().unwrap();
        // Points from the top left, whichever way a view counts.
        let (x, y) = (f64::from(x), f64::from(y));
        let down = |flipped: bool, height: f64, y: f64| if flipped { y } else { height - y };
        let at = NSPoint::new(x, down(view.isFlipped(), view.bounds().size.height, y));
        let at = content.convertPoint_fromView(at, Some(&view));
        let y = down(content.isFlipped(), content.bounds().size.height, at.y);
        self.pointer_move(WINDOW, at.x as f32, y as f32).unwrap();
    }

    fn set(&mut self, id: WidgetId, prop: Prop) {
        self.apply(vec![Mutation::SetProp { id, prop }]);
    }

    fn settle(&mut self) {
        self.run_for(Duration::from_millis(150));
        wait_for(self, "the look after a modal surface", |driver| {
            !driver.hovers_may_begin()
        });
    }
}

/// AppKit tells a surface that the pointer came into its area or left it, in
/// any order for surfaces inside one another, and whatever lies over it there.
/// The outermost is hovered first, and what is covered is not.
fn a_tracking_area_is_only_its_rectangle() {
    type Told = Rc<RefCell<Vec<(&'static str, bool)>>>;
    fn app(told: Told, covered: bool) -> App {
        let content = move || {
            let card = |name: &'static str| {
                let told = told.clone();
                let hover = move |on| told.borrow_mut().push((name, on));
                Surface::new().padding(20.0).on_hover(hover).test_id(name)
            };
            let inner = card("inner").child(Button::new("Inside"));
            let cards = card("outer").child(inner);
            if covered {
                let panel = || Surface::new().width(400.0).height(300.0).on_click(|| {});
                show_overlay(OverlayPlacement::Fill, move || panel().into());
            }
            Column::new().align(Align::Start).child(cards).into()
        };
        App::new().window(Window::new("Areas", content).size(400.0, 300.0))
    }
    for covered in [false, true] {
        let told = Told::default();
        let ids = HeadlessUi::new(app(Told::default(), covered));
        let [outer, inner] = ["outer", "inner"].map(|id| ids.find_by_test_id(id).unwrap());
        let mut driver = driver(app(told.clone(), covered));
        let window = make_key(&mut driver, WINDOW);
        // Not over the cards, whatever the real one is over.
        driver.put_pointer(WINDOW, 390.0, 290.0).unwrap();
        let [outer, inner] = [outer, inner].map(|id| driver.view(id).unwrap());
        let size = inner.bounds().size;
        let middle = NSPoint::new(size.width / 2.0, size.height / 2.0);
        let crossing = |kind| {
            let at = inner.convertPoint_toView(middle, None);
            let number = window.windowNumber();
            crossing_event(kind, at, number)
        };
        let hovers = |on: [(&'static str, bool); 2]| if covered { vec![] } else { on.to_vec() };
        // The real pointer may be over the window, and AppKit have said so.
        let exited = crossing(NSEventType::MouseExited);
        inner.mouseExited(&exited);
        outer.mouseExited(&exited);
        told.borrow_mut().clear();
        let entered = crossing(NSEventType::MouseEntered);
        inner.mouseEntered(&entered);
        outer.mouseEntered(&entered);
        let both = hovers([("outer", true), ("inner", true)]);
        assert_eq!(told.take(), both, "covered: {covered}");
        // Another window came over the pointer, which is where it was.
        inner.mouseExited(&exited);
        outer.mouseExited(&exited);
        let neither = hovers([("inner", false), ("outer", false)]);
        assert_eq!(told.take(), neither, "covered: {covered}");
    }
}

fn crossing_event(kind: NSEventType, at: NSPoint, window: isize) -> Retained<NSEvent> {
    let flags = NSEventModifierFlags::empty();
    // SAFETY: an event for no tracking area, which nothing asks for.
    unsafe {
        NSEvent::enterExitEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_trackingNumber_userData(
            kind, at, flags, 0.0, window, None, 0, 0, std::ptr::null_mut(),
        )
    }
    .expect("an event")
}

/// An event that says the pointer came into an area, and a place outside it:
/// the pointer itself is asked where it is, and only that place counts.
fn an_enter_may_say_where_the_pointer_was() {
    let told: Rc<RefCell<Vec<bool>>> = Rc::default();
    let app = |told: Rc<RefCell<Vec<bool>>>| {
        let content = move || {
            let told = told.clone();
            let card = Surface::new().width(100.0).height(80.0).test_id("card");
            let card = card.on_hover(move |on| told.borrow_mut().push(on));
            Column::new().align(Align::Start).child(card).into()
        };
        App::new().window(Window::new("Late", content).size(400.0, 300.0))
    };
    let card = HeadlessUi::new(app(Rc::default()));
    let card = card.find_by_test_id("card").unwrap();
    let mut driver = driver(app(told.clone()));
    let window = make_key(&mut driver, WINDOW);
    let view = driver.view(card).unwrap();
    // The event says the right bottom of the window's content.
    let late = NSPoint::new(390.0, 10.0);
    let entered = crossing_event(NSEventType::MouseEntered, late, window.windowNumber());
    driver.put_pointer(WINDOW, 300.0, 200.0).unwrap();
    // The real pointer may be over the window, and AppKit have said so.
    let exited = crossing_event(NSEventType::MouseExited, late, window.windowNumber());
    view.mouseExited(&exited);
    told.borrow_mut().clear();
    view.mouseEntered(&entered);
    assert_eq!(told.take(), [], "the pointer is not there either");
    driver.put_pointer(WINDOW, 50.0, 40.0).unwrap();
    assert_eq!(told.take(), [], "nothing said that it is there");
    view.mouseEntered(&entered);
    assert_eq!(told.take(), [true], "it is there");
}

/// Two windows, a card in the first, and a pointer that AppKit says nothing
/// of: only its moves come, or not even those.
struct Silent {
    driver: MacosTestDriver,
    told: Rc<RefCell<Vec<bool>>>,
    /// What the app does next: a dialog, or no card any more.
    next: Rc<Cell<Option<&'static str>>>,
    card: WidgetId,
}

/// On the card, and beside it.
const ON: (f32, f32) = (50.0, 40.0);
const BESIDE: (f32, f32) = (300.0, 200.0);
const OTHER: WindowId = WindowId(2);

impl Silent {
    fn new() -> Self {
        type Told = Rc<RefCell<Vec<bool>>>;
        type Next = Rc<Cell<Option<&'static str>>>;
        fn app(told: Told, next: Next) -> App {
            let content = move || {
                let is_gone = signal(false);
                let next = next.clone();
                let told = told.clone();
                let card = move || {
                    let told = told.clone();
                    let card = Surface::new().width(100.0).height(80.0).test_id("card");
                    card.on_hover(move |on| told.borrow_mut().push(on)).into()
                };
                let turn = move || match next.take() {
                    Some("dialog") => {
                        let dialog = Dialog::new("Sure", || Text::new("Really?"));
                        dialog.action(AlertAction::cancel()).show();
                    }
                    Some(_) => is_gone.set(true),
                    None => {}
                };
                interval(20, turn).detach();
                Column::new()
                    .align(Align::Start)
                    .child(Dyn::new(move || match is_gone.get() {
                        true => Spacer::new().into(),
                        false => card(),
                    }))
                    .into()
            };
            App::new()
                .window(Window::new("Silent", content).size(400.0, 300.0))
                .window(Window::new("Other", || Text::new("Other").into()).size(200.0, 100.0))
        }
        let ids = HeadlessUi::new(app(Rc::default(), Rc::default()));
        let card = ids.find_by_test_id("card").unwrap();
        let (told, next) = (Told::default(), Next::default());
        let mut driver = driver(app(told.clone(), next.clone()));
        make_key(&mut driver, WINDOW);
        let mut on = Silent {
            driver,
            told,
            next,
            card,
        };
        on.put(WINDOW, BESIDE);
        // The real pointer may be over the window, and AppKit have said so.
        on.crossing(NSEventType::MouseExited);
        on.told.take();
        on
    }

    /// The pointer goes there, and no event says so.
    fn put(&mut self, window: WindowId, at: (f32, f32)) {
        self.driver.put_pointer(window, at.0, at.1).unwrap();
    }

    fn at(&self, at: (f32, f32)) -> NSPoint {
        NSPoint::new(f64::from(at.0), 300.0 - f64::from(at.1))
    }

    /// The pointer goes there, and only a move says so.
    fn moved(&mut self, at: (f32, f32)) -> Vec<bool> {
        self.put(WINDOW, at);
        let window = self.driver.window(WINDOW).unwrap();
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            NSEventType::MouseMoved, self.at(at), NSEventModifierFlags::empty(), 0.0,
            window.windowNumber(), None, 0, 0, 0.0,
        );
        window.sendEvent(&event.expect("an event"));
        self.told.take()
    }

    /// AppKit says that the pointer came into the card's area, or left it.
    fn crossing(&mut self, kind: NSEventType) -> Vec<bool> {
        let window = self.driver.window(WINDOW).unwrap();
        let event = crossing_event(kind, self.at(ON), window.windowNumber());
        let view = self.driver.view(self.card).unwrap();
        match kind {
            NSEventType::MouseEntered => view.mouseEntered(&event),
            _ => view.mouseExited(&event),
        }
        self.told.take()
    }

    /// What a timer tells, however late, and all that comes after it.
    fn tells(&mut self) -> Vec<bool> {
        let told = self.told.clone();
        wait_for(&mut self.driver, "a hover", |_| !told.borrow().is_empty());
        self.later()
    }

    /// The app has its turn.
    fn app_does(&mut self, what: &'static str) {
        self.next.set(Some(what));
        let next = self.next.clone();
        wait_for(&mut self.driver, what, |_| next.get().is_none());
    }

    fn later(&mut self) -> Vec<bool> {
        self.driver.run_for(Duration::from_millis(250));
        self.told.take()
    }

    fn set(&mut self, prop: Prop) -> Vec<bool> {
        let id = self.card;
        self.driver.apply(vec![Mutation::SetProp { id, prop }]);
        self.told.take()
    }
}

fn a_move_begins_a_hover_appkit_says_nothing_of() {
    let mut on = Silent::new();
    assert_eq!(on.moved(BESIDE), [], "beside it");
    assert_eq!(on.moved(ON), [true], "onto it");
    assert_eq!(on.moved((60.0, 50.0)), [], "on it");
    assert_eq!(on.later(), [], "still on it");
    assert_eq!(on.moved(BESIDE), [false], "beside it again");
    assert_eq!(on.moved(ON), [true], "and back");
    // A move that is late: the pointer is in another window by now.
    on.moved(BESIDE);
    let window = on.driver.window(WINDOW).unwrap();
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::MouseMoved, on.at(ON), NSEventModifierFlags::empty(), 0.0,
        window.windowNumber(), None, 0, 0, 0.0,
    );
    on.put(OTHER, (10.0, 10.0));
    on.told.take();
    window.sendEvent(&event.expect("an event"));
    assert_eq!(on.told.take(), [], "a late move");
}

/// What ends it, each time with no event for the card's window after the move
/// that began it, unless it is said.
fn a_hover_appkit_says_nothing_of_ends() {
    let mut on = Silent::new();
    // Beside the window, and onto another window that is over the card.
    for (window, at) in [(WINDOW, (900.0, 700.0)), (OTHER, (10.0, 10.0))] {
        assert_eq!(on.moved(ON), [true], "onto it");
        on.put(window, at);
        assert_eq!(
            on.tells(),
            [false],
            "the pointer is at {at:?} of {window:?}"
        );
        assert_eq!(on.later(), [], "once");
    }
    for [off, back] in [
        [Prop::Hidden(true), Prop::Hidden(false)],
        [Prop::Hoverable(false), Prop::Hoverable(true)],
    ] {
        assert_eq!(on.moved(ON), [true], "onto it");
        assert_eq!(on.set(off.clone()), [false], "{off:?}");
        assert_eq!(on.later(), [], "{off:?}: once");
        on.set(back);
        on.moved(BESIDE);
        on.told.take();
    }
    assert_eq!(on.moved(ON), [true], "onto it");
    on.app_does("gone");
    assert_eq!(on.later(), [], "a surface that is gone hears nothing");
    assert!(on.driver.view(on.card).is_none(), "it is gone");
    assert_eq!(on.moved(BESIDE), [], "nor later");
    drop(on);
    let mut on = Silent::new();
    assert_eq!(on.moved(ON), [true], "onto it");
    on.app_does("dialog");
    assert_eq!(on.tells(), [false], "under a dialog");
    assert_eq!(on.moved(ON), [], "a move over that");
}

fn a_hover_goes_on_when_its_enter_or_an_old_exit_comes_late() {
    let mut on = Silent::new();
    assert_eq!(on.moved(ON), [true], "onto it");
    assert_eq!(on.crossing(NSEventType::MouseEntered), [], "its enter");
    assert_eq!(on.crossing(NSEventType::MouseExited), [], "an old exit");
    assert_eq!(on.later(), [], "it goes on");
    // No other exit comes.
    on.put(OTHER, (10.0, 10.0));
    assert_eq!(on.tells(), [false], "away");
    assert_eq!(on.moved(ON), [true], "onto it");
    assert_eq!(on.crossing(NSEventType::MouseExited), [], "an old exit");
    on.put(OTHER, (10.0, 10.0));
    assert_eq!(on.crossing(NSEventType::MouseExited), [false], "its exit");
    assert_eq!(on.later(), [], "once");
}

fn a_move_with_a_button_down_begins_no_hover() {
    let mut on = Silent::new();
    let (x, y) = BESIDE;
    let button = PointerButton::Primary;
    on.driver.pointer_down(WINDOW, x, y, button).unwrap();
    on.driver.pointer_move(WINDOW, ON.0, ON.1).unwrap();
    assert_eq!(on.later(), [], "a drag onto it");
    on.driver.pointer_up(WINDOW, ON.0, ON.1, button).unwrap();
    assert_eq!(on.later(), [], "the release");
    assert_eq!(on.moved(ON), [true], "a move after it");
}
