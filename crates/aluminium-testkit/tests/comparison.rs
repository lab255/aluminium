//! The driver runner compares the native tree with the headless one after
//! every step, and the accessibility dumps at each `a11y` step. Each test
//! injects one fault into the loopback driver and requires the runner to
//! name it; the honest driver passes the same scenario.

use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::prelude::*;
use aluminium_core::{WidgetId, WindowId};
use aluminium_testkit::{
    run, DriverTarget, HeadlessDriver, Input, Scenario, ScenarioTarget, TestDriverExt,
    WindowAction, WindowReadback,
};
use std::time::Duration;

#[derive(Default, Clone)]
struct Faults {
    /// Ignore clicks: the native control never reports them.
    drop_clicks: bool,
    /// Report this frame width for every widget.
    width: Option<f32>,
    /// Report hidden widgets' content as hidden too (a platform that
    /// reports effective visibility rather than the widget's own flag).
    effective_hidden: bool,
    /// Report this instead of the real accessibility dump.
    a11y: Option<String>,
    /// Refuse every input.
    no_inputs: bool,
    /// Report the window this much wider than it is.
    window_slack: f32,
}

struct Faulty {
    inner: HeadlessDriver,
    faults: Faults,
}

impl Faulty {
    fn target(app: impl Fn() -> App, faults: Faults) -> DriverTarget<Faulty> {
        DriverTarget::new(
            Faulty {
                inner: HeadlessDriver::new(app()),
                faults,
            },
            app(),
        )
    }
}

impl BackendTestDriver for Faulty {
    fn pump(&mut self, max: Duration) {
        self.inner.pump(max);
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        let mut s = self.inner.snapshot(id)?;
        if let Some(width) = self.faults.width {
            s.frame.width = width;
        }
        if self.faults.effective_hidden {
            let ui = self.inner.ui();
            s.hidden = ui.is_hidden(id);
        }
        Some(s)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        if !(self.faults.drop_clicks && action == NativeAction::Click) {
            self.inner.perform(id, action);
        }
    }
}

impl TestDriverExt for Faulty {
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        self.inner.perform_window(window, action);
    }
    fn window(&self, window: WindowId) -> WindowReadback {
        match self.inner.window(window) {
            WindowReadback::Native {
                title,
                width,
                height,
                open,
            } => WindowReadback::Native {
                title,
                width: width + self.faults.window_slack,
                height,
                open,
            },
            other => other,
        }
    }
    fn advance(&mut self, ms: u64) {
        self.inner.advance(ms);
    }
    fn input(&mut self, input: &Input) -> Result<(), String> {
        if self.faults.no_inputs {
            Err("this driver does not support it".into())
        } else {
            self.inner.input(input)
        }
    }
    fn accessibility_dump(&self) -> Result<String, String> {
        match &self.faults.a11y {
            Some(dump) => Ok(dump.clone()),
            None => self.inner.accessibility_dump(),
        }
    }
}

fn counter() -> App {
    App::new().window(
        Window::new("Counter", || {
            let count = signal(0);
            let shown = signal(true);
            Column::new()
                .padding(8.0)
                .child(Text::dynamic(move || format!("count {}", count.get())))
                .child(Button::new("Add").on_click(move || count.update(|c| *c += 1)))
                .child(Button::new("Hide").on_click(move || shown.set(false)))
                .child(
                    Surface::new()
                        .hidden(move || !shown.get())
                        .child(Text::new("inside")),
                )
                .into()
        })
        .size(300.0, 200.0),
    )
}

fn scenario() -> Scenario {
    Scenario::new("counter", counter)
        .click("Add")
        .click("Hide")
        .a11y("end")
}

#[test]
fn an_honest_driver_passes() {
    let mut target = Faulty::target(counter, Faults::default());
    run(&scenario(), &mut target).unwrap();
}

/// A platform may report a widget hidden because its container is: the
/// comparison is on effective visibility.
#[test]
fn hidden_means_the_same_whichever_way_a_driver_reports_it() {
    let faults = Faults {
        effective_hidden: true,
        ..Faults::default()
    };
    run(&scenario(), &mut Faulty::target(counter, faults)).unwrap();
}

#[test]
fn a_lost_event_is_caught_on_the_step_that_lost_it() {
    let faults = Faults {
        drop_clicks: true,
        ..Faults::default()
    };
    let error = run(&scenario(), &mut Faulty::target(counter, faults)).unwrap_err();
    assert_eq!(error.step, 0, "{error}");
    assert!(
        error.message.contains(
            "#1 Label: text is Some(\"count 0\") natively, Some(\"count 1\") in the reference"
        ),
        "{}",
        error.message
    );
}

#[test]
fn a_wrong_frame_is_caught() {
    let faults = Faults {
        width: Some(1.0),
        ..Faults::default()
    };
    let error = run(&scenario(), &mut Faulty::target(counter, faults)).unwrap_err();
    assert!(
        error
            .message
            .contains("#1 Label: frame is [8,8 1x19] natively"),
        "{}",
        error.message
    );
}

#[test]
fn a_wrong_window_size_is_caught() {
    let faults = Faults {
        window_slack: 3.0,
        ..Faults::default()
    };
    let error = run(&scenario(), &mut Faulty::target(counter, faults)).unwrap_err();
    assert!(
        error
            .message
            .contains("window 1: content size is 303x200 natively, 300x200 in the reference"),
        "{}",
        error.message
    );
}

#[test]
fn comparison_can_be_turned_off() {
    let faults = Faults {
        width: Some(1.0),
        ..Faults::default()
    };
    let mut target = Faulty::target(counter, faults);
    target.compare = false;
    run(&scenario(), &mut target).unwrap();
}

#[test]
fn a_different_accessibility_tree_is_caught_and_shown() {
    let faults = Faults {
        a11y: Some(
            "window \"Counter\"\n  text \"count 1\"\n  button \"Hide\"\n  button \"Add\"\n".into(),
        ),
        ..Faults::default()
    };
    let error = run(&scenario(), &mut Faulty::target(counter, faults)).unwrap_err();
    assert_eq!(error.step, 2, "{error}");
    assert!(
        error.message.contains(
            "window \"Counter\": children are [text \"count 1\", button \"Hide\", button \"Add\"], \
             expected [text \"count 1\", button \"Add\", button \"Hide\"]"
        ),
        "{}",
        error.message
    );
}

#[test]
fn a_malformed_accessibility_dump_fails() {
    let faults = Faults {
        a11y: Some("window \"Counter\"\n  gizmo\n".into()),
        ..Faults::default()
    };
    let error = run(&scenario(), &mut Faulty::target(counter, faults)).unwrap_err();
    assert!(
        error.message.contains(
            "the driver's accessibility dump is malformed: line 2: unknown role \"gizmo\""
        ),
        "{}",
        error.message
    );
}

#[test]
fn an_input_the_driver_lacks_fails_the_step() {
    let faults = Faults {
        no_inputs: true,
        ..Faults::default()
    };
    let scenario = Scenario::new("keys", counter).key(Key::Enter);
    let error = run(&scenario, &mut Faulty::target(counter, faults)).unwrap_err();
    assert_eq!(error.message, "this driver does not support it");
}

/// A file panel the driver cannot dismiss would block, so the scenario
/// fails before its first step.
#[test]
fn a_scenario_that_needs_a_capability_up_front_fails_in_preflight() {
    let faults = Faults {
        no_inputs: true,
        ..Faults::default()
    };
    let scenario = Scenario::new("files", counter)
        .click("Add")
        .cancel_file_dialogs();
    let mut target = Faulty::target(counter, faults);
    let error = run(&scenario, &mut target).unwrap_err();
    assert_eq!(error.description, "preflight");
    assert!(
        error.message.starts_with("cannot dismiss file panels"),
        "{}",
        error.message
    );
    // Nothing ran.
    assert!(target.tree().render().contains("\"count 0\""));
}
