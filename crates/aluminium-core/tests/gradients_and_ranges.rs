//! The two primitives of W6-K2 (`WAVE6.md` §2.3) in the core: a shape's
//! gradient, with the colour that stands in for it where a backend draws
//! none, and a surface's accessible range, with the clamping of what an
//! assistive client asks for.

use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::protocol::*;
use aluminium_core::tree::*;
use aluminium_core::view::{PathBuilder, Shape};
use aluminium_core::{signal, App, Column, Signal, Surface, SystemColor, UiCore, Window};
use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

const RED: Rgba = Rgba::rgb(255, 0, 0);
const BLUE: Rgba = Rgba::rgb(0, 0, 255);
const GREY: Rgba = Rgba::rgb(90, 90, 90);

fn red_to(end: Rgba) -> LinearGradient {
    LinearGradient::new(
        (0.0, 0.0),
        (1.0, 0.0),
        vec![GradientStop::new(0.0, RED), GradientStop::new(1.0, end)],
    )
}

fn without_gradients() -> Capabilities {
    let mut caps = headless_capabilities();
    caps.shape_gradients = false;
    caps
}

/// A shape filled grey, with a gradient while `gradient` holds one.
fn shape_app(gradient: Rc<Cell<Option<Signal<Option<LinearGradient>>>>>) -> App {
    App::new().window(Window::new("w", move || {
        let shown = signal(Some(red_to(BLUE)));
        gradient.set(Some(shown));
        Column::new()
            .child(
                Shape::new(PathBuilder::rect(40.0, 20.0))
                    .fill(GREY)
                    .dynamic_gradient(move || shown.get())
                    .test_id("shape"),
            )
            .into()
    }))
}

#[test]
fn a_shape_shows_its_gradient_and_its_fill_again_without_one() {
    let slot = Rc::default();
    let mut ui = HeadlessUi::new(shape_app(Rc::clone(&slot)));
    let shown = slot.get().unwrap();
    let id = ui.find_by_test_id("shape").unwrap();
    assert_eq!(ui.widget(id).wave6.gradient, Some(red_to(BLUE)));
    assert_eq!(ui.widget(id).fill, Some(GREY));
    shown.set(None);
    ui.flush();
    assert_eq!(ui.widget(id).wave6.gradient, None);
    assert_eq!(ui.widget(id).fill, Some(GREY));
}

/// Without the capability the middle colour is the fill, on creation and
/// on every change, and no gradient is sent.
#[test]
fn without_the_capability_the_middle_colour_fills_the_shape() {
    let slot = Rc::default();
    let mut ui = HeadlessUi::with_capabilities(shape_app(Rc::clone(&slot)), without_gradients());
    let shown = slot.get().unwrap();
    let id = ui.find_by_test_id("shape").unwrap();
    let state = |ui: &HeadlessUi| {
        assert_eq!(ui.widget(id).wave6.gradient, None, "never sent");
        ui.widget(id).fill
    };
    assert_eq!(state(&ui), Some(Rgba::rgb(128, 0, 128)));
    shown.set(Some(red_to(RED)));
    ui.flush();
    assert_eq!(state(&ui), Some(RED));
    shown.set(None);
    ui.flush();
    assert_eq!(state(&ui), Some(GREY), "the app's own fill is back");
    shown.set(Some(red_to(BLUE)));
    ui.flush();
    assert_eq!(state(&ui), Some(Rgba::rgb(128, 0, 128)));
}

/// A fill that changes under the gradient does not show through, and is
/// the one that comes back.
#[test]
fn without_the_capability_a_fill_changed_under_a_gradient_waits() {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let app = App::new().window(Window::new("w", move || {
        let (fill, on) = (signal(GREY), signal(true));
        s.set(Some((fill, on)));
        Shape::new(PathBuilder::rect(40.0, 20.0))
            .dynamic_fill(move || fill.get())
            .dynamic_gradient(move || on.get().then(|| red_to(RED)))
            .test_id("shape")
            .into()
    }));
    let mut ui = HeadlessUi::with_capabilities(app, without_gradients());
    let (fill, on): (Signal<Rgba>, Signal<bool>) = slot.get().unwrap();
    let id = ui.find_by_test_id("shape").unwrap();
    fill.set(BLUE);
    ui.flush();
    assert_eq!(ui.widget(id).fill, Some(RED));
    on.set(false);
    ui.flush();
    assert_eq!(ui.widget(id).fill, Some(BLUE));
}

/// A system colour set as the fill comes back as one.
#[test]
fn without_the_capability_a_system_fill_survives_the_gradient() {
    let slot = Rc::new(Cell::new(None));
    let s = slot.clone();
    let app = App::new().window(Window::new("w", move || {
        let on = signal(true);
        s.set(Some(on));
        Shape::new(PathBuilder::rect(40.0, 20.0))
            .fill(SystemColor::Accent)
            .dynamic_gradient(move || on.get().then(|| red_to(RED)))
            .test_id("shape")
            .into()
    }));
    let mut ui = HeadlessUi::with_capabilities(app, without_gradients());
    let on: Signal<bool> = slot.get().unwrap();
    on.set(false);
    ui.flush();
    let id = ui.find_by_test_id("shape").unwrap();
    assert_eq!(
        ui.widget(id).fill,
        Some(SystemColor::Accent.placeholder_rgba())
    );
}

#[test]
fn the_reference_refuses_a_gradient_no_backend_could_draw() {
    let app = App::new().window(Window::new("w", || {
        Shape::new(PathBuilder::rect(4.0, 4.0))
            .gradient(LinearGradient::new((0.0, 0.0), (1.0, 0.0), Vec::new()))
            .into()
    }));
    let refused = catch_unwind(AssertUnwindSafe(|| HeadlessUi::new(app)));
    let message = *refused
        .err()
        .expect("refused")
        .downcast::<String>()
        .unwrap();
    assert!(message.contains("invalid gradient"), "{message}");
}

/// A drawn volume control: a value from 0 to 1 in steps of 0.1.
fn volume_app(heard: Rc<RefCell<Vec<f64>>>) -> App {
    App::new().window(Window::new("w", move || {
        let volume = signal(0.5);
        let heard = heard.clone();
        Surface::new()
            .width(100.0)
            .height(20.0)
            .a11y_role(AccessibilityRole::Slider)
            .a11y_label("Volume")
            .a11y_range(
                move || {
                    let value = volume.get();
                    AccessibilityRange::new(value, 0.0, 1.0, 0.1)
                        .text(format!("{} percent", (value * 100.0).round()))
                },
                move |value| {
                    heard.borrow_mut().push(value);
                    volume.set(value);
                },
            )
            .test_id("volume")
            .into()
    }))
}

#[test]
fn an_assistive_client_adjusts_a_surface_within_its_range() {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let mut ui = HeadlessUi::new(volume_app(heard.clone()));
    let id = ui.find_by_test_id("volume").unwrap();
    let line = |ui: &HeadlessUi| ui.a11y_tree().lines().nth(1).unwrap().trim().to_owned();
    assert_eq!(
        line(&ui),
        r#"slider "Volume" id="volume" value=0.5 value-text="50 percent""#
    );
    ui.adjust_accessibility(id, 0.75);
    assert_eq!(
        line(&ui),
        r#"slider "Volume" id="volume" value=0.75 value-text="75 percent""#
    );
    // What it asks for past an end is that end, and no number is nothing.
    ui.adjust_accessibility(id, 40.0);
    ui.adjust_accessibility(id, f64::NEG_INFINITY);
    ui.adjust_accessibility(id, f64::NAN);
    assert_eq!(*heard.borrow(), [0.75, 1.0, 0.0]);
}

#[test]
fn without_the_capability_a_surface_only_says_its_value() {
    let mut caps = headless_capabilities();
    caps.accessibility_range = false;
    let ui = HeadlessUi::with_capabilities(volume_app(Rc::default()), caps);
    let id = ui.find_by_test_id("volume").unwrap();
    assert_eq!(ui.widget(id).wave6.range, None);
    let tree = ui.a11y_tree();
    assert!(
        tree.contains(r#"slider "Volume" id="volume" value=0.5 help="50 percent""#),
        "{tree}"
    );
}

/// An ops client's props go through the same, though they are prepared
/// before the backend says what it draws: the gradient is flattened and the
/// range left out.
#[test]
fn an_ops_client_s_gradient_and_range_are_lowered() {
    let shown = |caps: Capabilities| {
        let core = UiCore::new(App::new().name("Ops"));
        let (window, root, shape, surface) = (WindowId(1), NodeId(1), NodeId(2), NodeId(3));
        let range = AccessibilityRange::new(2.0, 1.0, 3.0, 1.0);
        let node = |id, kind| Op::CreateNode { id, kind };
        let prop = |id, prop| Op::SetProp { id, prop };
        let insert = |child| Op::InsertChild {
            parent: root,
            child,
            before: None,
        };
        core.apply_ops(&[
            node(root, NodeKind::Column),
            node(shape, NodeKind::Shape),
            prop(shape, Prop::Path(PathBuilder::rect(10.0, 10.0))),
            prop(shape, Prop::Gradient(Some(red_to(BLUE)))),
            insert(shape),
            node(surface, NodeKind::Surface),
            prop(surface, Prop::AccessibilityRole(AccessibilityRole::Slider)),
            prop(surface, Prop::AccessibilityRange(Some(Box::new(range)))),
            insert(surface),
            Op::OpenWindow {
                window,
                options: WindowOptions::new("Ops"),
                root,
            },
        ])
        .expect("the ops apply");
        let mut ui = HeadlessUi::from_core(core, caps);
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        let only = |kind| {
            let mut found = ui.widgets.values().filter(|w| w.kind == kind);
            let w = found.next().expect("one");
            assert!(found.next().is_none());
            w
        };
        let (shape, surface) = (only(WidgetKind::Shape), only(WidgetKind::Surface));
        (
            shape.fill,
            shape.wave6.gradient.clone(),
            surface.wave6.range.is_some(),
        )
    };
    assert_eq!(
        shown(headless_capabilities()),
        (None, Some(red_to(BLUE)), true)
    );
    let mut caps = without_gradients();
    caps.accessibility_range = false;
    assert_eq!(shown(caps), (Some(Rgba::rgb(128, 0, 128)), None, false));
}
