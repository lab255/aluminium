//! What the pointer hovers (`tests/native/hover.rs`), with moves made for our
//! own window: the real pointer stays where it is.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Mutation, Prop};
use aluminium_core::view::OverlayPlacement;
use aluminium_core::{WidgetId, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
use objc2_foundation::NSPoint;

use super::common::{driver, make_key};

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
        "hover::hidden_or_not_hoverable",
        shared::hidden_or_not_hoverable::<MacosTestDriver>,
    ),
    (
        "hover::a_tracking_area_is_only_its_rectangle",
        a_tracking_area_is_only_its_rectangle,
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
        told.borrow_mut().clear();
        let [outer, inner] = [outer, inner].map(|id| driver.view(id).unwrap());
        let size = inner.bounds().size;
        let middle = NSPoint::new(size.width / 2.0, size.height / 2.0);
        let crossing = |kind| {
            let at = inner.convertPoint_toView(middle, None);
            let flags = NSEventModifierFlags::empty();
            let number = window.windowNumber();
            // SAFETY: an event for no tracking area, which nothing asks for.
            unsafe {
                NSEvent::enterExitEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_trackingNumber_userData(
                    kind, at, flags, 0.0, number, None, 0, 0, std::ptr::null_mut(),
                )
            }
            .expect("an event")
        };
        let hovers = |on: [(&'static str, bool); 2]| if covered { vec![] } else { on.to_vec() };
        let entered = crossing(NSEventType::MouseEntered);
        inner.mouseEntered(&entered);
        outer.mouseEntered(&entered);
        let both = hovers([("outer", true), ("inner", true)]);
        assert_eq!(told.take(), both, "covered: {covered}");
        // Another window came over the pointer, which is where it was.
        let exited = crossing(NSEventType::MouseExited);
        inner.mouseExited(&exited);
        outer.mouseExited(&exited);
        let neither = hovers([("inner", false), ("outer", false)]);
        assert_eq!(told.take(), neither, "covered: {covered}");
    }
}
