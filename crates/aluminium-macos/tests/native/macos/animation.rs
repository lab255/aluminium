//! Transactions on Core Animation, and the environment.

use std::cell::{Cell, RefCell};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::view::show;
use aluminium_core::{Animation, Environment, Rgba, WidgetId, WidgetKind};
use aluminium_macos::MacosTestDriver;

use objc2_app_kit::NSWorkspace;
use objc2_foundation::NSString;
use objc2_quartz_core::CAMediaTiming;

use super::common::{driver, find_text, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "animation::a_transaction_animates_frames_and_props_but_not_new_widgets",
        a_transaction_animates_frames_and_props_but_not_new_widgets,
    ),
    (
        "animation::changes_without_a_transaction_apply_at_once",
        changes_without_a_transaction_apply_at_once,
    ),
    (
        "animation::unequal_corner_radii_interpolate_in_a_transaction",
        unequal_corner_radii_interpolate_in_a_transaction,
    ),
    (
        "animation::an_interrupted_corner_animation_continues_from_where_it_is",
        an_interrupted_corner_animation_continues_from_where_it_is,
    ),
    (
        "animation::the_environment_is_reported_and_simulated",
        the_environment_is_reported_and_simulated,
    ),
];

thread_local! {
    static SEEN: RefCell<Vec<Environment>> = const { RefCell::new(Vec::new()) };
    static ANIMATE: Cell<bool> = const { Cell::new(true) };
}

/// A row: a label whose text grows, then a surface that moves right when it
/// does and fades; a label shown by the same change. "Go" makes the change,
/// in `with_animation` when `ANIMATE` is set.
fn scene() -> App {
    App::new().window(
        Window::new("Animate", || {
            let changed = signal(false);
            Column::new()
                .padding(20.0)
                .gap(10.0)
                .child(Button::new("Go").on_click(move || {
                    if ANIMATE.with(Cell::get) {
                        with_animation(Animation::linear(400), || changed.set(true));
                    } else {
                        changed.set(true);
                    }
                }))
                .child(
                    Row::new()
                        .gap(10.0)
                        .child(Text::dynamic(move || {
                            if changed.get() {
                                "A much longer label"
                            } else {
                                "Short"
                            }
                            .to_string()
                        }))
                        .child(
                            Surface::new()
                                .width(40.0)
                                .height(40.0)
                                .background(Rgba::rgb(0, 128, 255))
                                .opacity(move || if changed.get() { 0.5 } else { 1.0 }),
                        ),
                )
                .child(show(move || changed.get(), || Text::new("Appeared").into()))
                .into()
        })
        .size(400.0, 240.0),
    )
}

fn surface(driver: &MacosTestDriver) -> WidgetId {
    driver
        .widget_ids()
        .into_iter()
        .find(|id| {
            driver
                .snapshot(*id)
                .is_some_and(|s| s.kind == WidgetKind::Surface)
        })
        .expect("the surface")
}

/// The animations on `id`'s layer, by key, with their durations.
fn animations(driver: &MacosTestDriver, id: WidgetId) -> Vec<(String, f64)> {
    let layer = driver.view(id).and_then(|v| v.layer()).expect("a layer");
    let mut found: Vec<(String, f64)> = layer
        .animationKeys()
        .map(|keys| {
            keys.iter()
                .filter_map(|key: objc2::rc::Retained<NSString>| {
                    // SAFETY: the key is one of the layer's own animation
                    // keys; the animation is only read.
                    let animation = unsafe { layer.animationForKey(&key) }?;
                    Some((key.to_string(), animation.duration()))
                })
                .collect()
        })
        .unwrap_or_default();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

fn go(driver: &mut MacosTestDriver) {
    let go = find_text(driver, "Go");
    driver.perform(go, NativeAction::Click);
}

/// Inside the transaction, the surface's move and fade animate over its
/// duration, from where they were; the label that appears in the same
/// batch is placed at once.
fn a_transaction_animates_frames_and_props_but_not_new_widgets() {
    ANIMATE.with(|a| a.set(true));
    let mut driver = driver(scene());
    // Reduced motion would stop the core sending transactions.
    driver.simulate_environment(Some(Environment::default()));
    driver.pump(SETTLE);
    let surface = surface(&driver);
    let before = driver.view(surface).expect("view").frame();
    go(&mut driver);
    let after = driver.view(surface).expect("view").frame();
    assert!(after.origin.x > before.origin.x, "the surface did not move");
    let keys = animations(&driver, surface);
    let names: Vec<&str> = keys.iter().map(|(k, _)| k.as_str()).collect();
    assert!(names.contains(&"opacity"), "{keys:?}");
    assert!(names.contains(&"position"), "{keys:?}");
    assert!(
        keys.iter().all(|(_, d)| (*d - 0.4).abs() < 1e-6),
        "{keys:?}"
    );
    let appeared = find_text(&driver, "Appeared");
    assert_eq!(animations(&driver, appeared), Vec::<(String, f64)>::new());
    driver.pump(SETTLE);
}

fn changes_without_a_transaction_apply_at_once() {
    ANIMATE.with(|a| a.set(false));
    let mut driver = driver(scene());
    driver.simulate_environment(Some(Environment::default()));
    driver.pump(SETTLE);
    let surface = surface(&driver);
    go(&mut driver);
    assert_eq!(animations(&driver, surface), Vec::<(String, f64)>::new());
    ANIMATE.with(|a| a.set(true));
}

/// The backend reads the platform's settings; a change (here simulated)
/// reaches `use_environment`, and ending the simulation reports the
/// platform's again.
fn the_environment_is_reported_and_simulated() {
    SEEN.with(|s| s.borrow_mut().clear());
    let mut driver = driver(App::new().window(Window::new("Env", || {
        let environment = use_environment();
        Text::dynamic(move || {
            let env = environment();
            SEEN.with(|s| s.borrow_mut().push(env));
            format!("reduce {}", env.reduce_motion)
        })
        .into()
    })));
    driver.pump(SETTLE);
    let platform = driver.platform_environment();
    let workspace = NSWorkspace::sharedWorkspace();
    assert_eq!(
        platform.reduce_motion,
        workspace.accessibilityDisplayShouldReduceMotion()
    );
    assert_eq!(
        platform.increase_contrast,
        workspace.accessibilityDisplayShouldIncreaseContrast()
    );
    assert!(platform.accent.is_some(), "macOS has an accent colour");
    assert_eq!(platform.text_scale, 1.0);
    // Reported after init: the accent alone differs from the default.
    assert_eq!(SEEN.with(|s| s.borrow().last().cloned()), Some(platform));

    let mut reduced = Environment::default();
    reduced.reduce_motion = true;
    driver.simulate_environment(Some(reduced));
    driver.pump(SETTLE);
    assert_eq!(SEEN.with(|s| s.borrow().last().cloned()), Some(reduced));
    driver.simulate_environment(None);
    driver.pump(SETTLE);
    assert_eq!(SEEN.with(|s| s.borrow().last().cloned()), Some(platform));
}

/// Unequal radii clip through a shape-layer mask; changed inside a
/// transaction, the mask is reshaped rather than replaced, so its path
/// animates from the old corners to the new ones over the duration.
fn unequal_corner_radii_interpolate_in_a_transaction() {
    use aluminium_core::protocol::{AnimationCurve, Mutation, Prop};
    use aluminium_core::CornerRadii;
    let mut driver = driver(App::new().window(Window::new("Corners", || {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(120.0)
                    .height(80.0)
                    .background(Rgba::rgb(0, 128, 255))
                    .corner_radii(CornerRadii::new(4.0, 20.0, 4.0, 20.0)),
            )
            .into()
    })));
    driver.pump(SETTLE);
    let id = surface(&driver);
    let layer = driver.view(id).and_then(|v| v.layer()).expect("a layer");
    let before = layer.mask().expect("a mask for unequal radii");
    driver.apply(vec![
        Mutation::Transaction {
            duration_ms: 400,
            curve: AnimationCurve::Linear,
        },
        Mutation::SetProp {
            id,
            prop: Prop::CornerRadii(CornerRadii::new(30.0, 2.0, 30.0, 2.0)),
        },
    ]);
    let after = layer.mask().expect("a mask for unequal radii");
    assert!(std::ptr::eq(&*before, &*after), "the mask was replaced");
    // SAFETY: the key names the mask's own implicit animation; it is only
    // read.
    let path = unsafe { after.animationForKey(&NSString::from_str("path")) };
    let duration = path.map(|a| a.duration());
    assert_eq!(duration, Some(0.4), "the corners did not animate");
    driver.pump(SETTLE);
}

/// A corner change that interrupts another one starts from the corners as
/// they are on screen (the mask's presentation), not from the first
/// change's target or its start.
fn an_interrupted_corner_animation_continues_from_where_it_is() {
    use aluminium_core::protocol::{AnimationCurve, Mutation, Prop};
    use aluminium_core::CornerRadii;
    use objc2::runtime::AnyObject;
    let mut driver = driver(App::new().window(Window::new("Corners", || {
        Column::new()
            .padding(20.0)
            .child(
                Surface::new()
                    .width(120.0)
                    .height(80.0)
                    .background(Rgba::rgb(0, 128, 255))
                    .corner_radii(CornerRadii::new(4.0, 20.0, 4.0, 20.0)),
            )
            .into()
    })));
    driver.pump(SETTLE);
    let id = surface(&driver);
    let layer = driver.view(id).and_then(|v| v.layer()).expect("a layer");
    let mask = layer.mask().expect("a mask for unequal radii");
    let shape_layer: objc2::rc::Retained<objc2_quartz_core::CAShapeLayer> =
        mask.clone().downcast().expect("a shape layer");
    // The mask's current path, kept as an object to compare.
    let shape = |_: &objc2_quartz_core::CALayer| -> objc2::rc::Retained<AnyObject> {
        let path = shape_layer.path().expect("a path");
        // SAFETY: a CGPath is a CoreFoundation object, bridged to an
        // Objective-C object; retained here for the comparison.
        unsafe {
            objc2::rc::Retained::retain(&*path as *const _ as *mut AnyObject).expect("non-null")
        }
    };
    let change = |driver: &mut MacosTestDriver, radii| {
        driver.apply(vec![
            Mutation::Transaction {
                duration_ms: 1000,
                curve: AnimationCurve::Linear,
            },
            Mutation::SetProp {
                id,
                prop: Prop::CornerRadii(radii),
            },
        ]);
    };
    let start = shape(&mask);
    change(&mut driver, CornerRadii::new(30.0, 2.0, 30.0, 2.0));
    let target = shape(&mask);
    driver.run_for(std::time::Duration::from_millis(300));
    change(&mut driver, CornerRadii::new(12.0, 10.0, 10.0, 10.0));
    // SAFETY: the key names the mask's own path animation; it is only read.
    let animation = unsafe { mask.animationForKey(&NSString::from_str("path")) }
        .expect("the second change animates");
    let basic: objc2::rc::Retained<objc2_quartz_core::CABasicAnimation> =
        animation.downcast().expect("a basic animation");
    let from = basic.fromValue().expect("a from value");
    // SAFETY: `isEqual:` compares CoreFoundation objects with CFEqual.
    let same =
        |a: &AnyObject, b: &AnyObject| -> bool { unsafe { objc2::msg_send![a, isEqual: b] } };
    assert!(
        !same(&from, &target),
        "started from the first change's target"
    );
    assert!(
        !same(&from, &start),
        "started from the first change's start"
    );
    driver.pump(SETTLE);
}
