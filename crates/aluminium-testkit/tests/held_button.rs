//! A scenario that leaves a button down fails, unless it says that it means to.

use aluminium_core::prelude::*;
use aluminium_core::PointerButton;
use aluminium_testkit::{run, HeadlessTarget, PointerPress, Scenario};

fn primary() -> PointerPress {
    PointerPress::new(PointerButton::Primary)
}

fn press() -> Scenario {
    let app = || App::new().window(Window::new("Press", || Text::new("text").into()));
    Scenario::new("press", app)
        .expect_shown("text")
        .pointer_down(5.0, 5.0, primary())
}

fn outcome(scenario: Scenario) -> Result<(), (usize, String)> {
    run(&scenario, &mut HeadlessTarget::new(scenario.app()))
        .map(drop)
        .map_err(|e| (e.step, e.message))
}

#[test]
fn a_button_left_down_fails_the_scenario() {
    for scenario in [press(), press().pointer_cancel()] {
        let (step, message) = outcome(scenario).unwrap_err();
        assert_eq!(step, 1);
        assert!(message.contains("Primary button still down"), "{message}");
    }
    let other = PointerPress::new(PointerButton::Secondary);
    outcome(press().pointer_up(5.0, 5.0, other)).unwrap_err();
}

#[test]
fn one_let_go_or_declared_does_not() {
    outcome(press().pointer_up(5.0, 5.0, primary())).unwrap();
    outcome(press().pointer_cancel().pointer_up(5.0, 5.0, primary())).unwrap();
    outcome(press().ends_pressed()).unwrap();
}
