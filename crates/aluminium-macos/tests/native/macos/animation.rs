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
