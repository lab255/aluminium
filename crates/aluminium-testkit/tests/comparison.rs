//! The driver runner compares the native tree with the headless one after
//! every step, and the accessibility dumps at each `a11y` step. Each test
//! injects one fault into the loopback driver and requires the runner to
//! name it; the honest driver passes the same scenario.

use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::prelude::*;
use aluminium_core::{WidgetId, WindowId};
use aluminium_testkit::native::hooks::DriverHooks;
use aluminium_testkit::{
    compare_trees, run, DriverTarget, Field, HeadlessDriver, HeadlessTarget, Input, Locator,
    Scenario, ScenarioTarget, TestDriverExt, WindowAction, WindowReadback,
};
use std::path::PathBuf;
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
    /// Have no accessibility dump hook at all.
    no_a11y_hook: bool,
    /// Read this field back as this value instead of the real one.
    field: Option<(Field, Option<String>)>,
    /// Have no readback hooks at all.
    no_readback: bool,
    /// Report every progress bar's value as 0 (as a marquee bar does).
    zero_progress: bool,
    /// Have no composition hooks.
    no_compose_hook: bool,
}

/// A driver with no hooks, for the fallbacks' genuine messages.
struct NoHooks;
impl DriverHooks for NoHooks {}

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
        if self.faults.zero_progress && s.kind == aluminium_core::WidgetKind::ProgressBar {
            s.value = Some(0.0);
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
        } else if let (true, Input::Compose { id, text }) = (self.faults.no_compose_hook, input) {
            NoHooks.compose_text(*id, text)
        } else {
            self.inner.input(input)
        }
    }
    fn accessibility_dump(&self) -> Result<String, String> {
        if self.faults.no_a11y_hook {
            return NoHooks.a11y_tree();
        }
        match &self.faults.a11y {
            Some(dump) => Ok(dump.clone()),
            None => self.inner.accessibility_dump(),
        }
    }
    fn window_scale(&self, window: WindowId) -> f32 {
        self.inner.window_scale(window)
    }
    fn read_field(&self, id: WidgetId, field: Field) -> Result<Option<String>, String> {
        if self.faults.no_readback {
            return Err(aluminium_testkit::native::hooks::missing_readback(field));
        }
        match &self.faults.field {
            Some((f, value)) if *f == field => Ok(value.clone()),
            _ => self.inner.read_field(id, field),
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
    assert_eq!(error.kind.to_string(), "mismatch #1.text");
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
    assert_eq!(
        error.kind.to_string(),
        "mismatch #1.frame,#2.frame,#3.frame,#4.frame,#5.frame"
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
    assert_eq!(error.kind.to_string(), "mismatch window1.size");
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
    let print = aluminium_testkit::FailureKind::a11y_fingerprint(&[
        "window \"Counter\": children are [text \"count 1\", button \"Hide\", button \"Add\"], \
         expected [text \"count 1\", button \"Add\", button \"Hide\"]",
    ]);
    assert_eq!(error.kind.to_string(), format!("a11y-mismatch {print}"));
    assert!(
        error
            .to_string()
            .contains(&format!("[a11y-mismatch {print}]")),
        "{error}"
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
    // A broken dump is not the missing hook a list may name.
    assert_eq!(error.kind.to_string(), "other");
}

#[test]
fn a_missing_hook_is_named() {
    let faults = Faults {
        no_a11y_hook: true,
        ..Faults::default()
    };
    let error = run(&scenario(), &mut Faulty::target(counter, faults)).unwrap_err();
    assert_eq!(
        (error.step, error.kind.to_string()),
        (2, "missing-hook a11y_tree".to_string())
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
    assert_eq!(
        error.message,
        "the driver refused: this driver does not support it"
    );
    assert_eq!(error.kind.to_string(), "refused");
}

/// The response to a file panel is armed before the action that opens it,
/// so a driver that cannot answer panels fails on the arming step and the
/// panel never opens (on a platform that runs it modally, it would block).
#[test]
fn a_file_panel_response_is_armed_before_the_click() {
    let faults = Faults {
        no_inputs: true,
        ..Faults::default()
    };
    let scenario = Scenario::new("files", counter)
        .cancel_next_file_dialog()
        .click("Add");
    let mut target = Faulty::target(counter, faults);
    let error = run(&scenario, &mut target).unwrap_err();
    assert_eq!(error.step, 0, "{error}");
    // Nothing after it ran.
    assert!(target.tree().render().contains("\"count 0\""));
}

fn files() -> App {
    App::new().window(Window::new("Files", || {
        let result = signal(String::from("idle"));
        Column::new()
            .child(Button::new("Open").on_click(move || {
                open_file_dialog(FileDialogOptions::new("Pick"), move |path| {
                    result.set(match path {
                        Some(p) => format!("picked {}", p.display()),
                        None => "cancelled".to_string(),
                    })
                });
            }))
            .child(Text::dynamic(move || result.get()))
            .into()
    }))
}

/// Armed responses are used in order, one per panel; a panel opened with
/// nothing armed is cancelled.
#[test]
fn armed_responses_answer_panels_in_order() {
    let scenario = Scenario::new("files", files)
        .choose_in_next_file_dialog(vec![PathBuf::from("/a")])
        .cancel_next_file_dialog()
        .click("Open")
        .expect_shown("picked /a")
        .click("Open")
        .expect_shown("cancelled")
        .choose_in_next_file_dialog(vec![PathBuf::from("/b")])
        .click("Open")
        .expect_shown("picked /b")
        .click("Open")
        .expect_shown("cancelled");
    run(&scenario, &mut HeadlessTarget::new(files())).unwrap();
    run(
        &scenario,
        &mut aluminium_testkit::RecordingTarget::new(files()),
    )
    .unwrap();
    run(&scenario, &mut Faulty::target(files, Faults::default())).unwrap();
}

fn fields() -> App {
    App::new().window(Window::new("Fields", || {
        let tip = signal("before".to_string());
        Column::new()
            .child(
                Button::new("Tip")
                    .tooltip(move || tip.get())
                    .on_click(move || tip.set("after".to_string())),
            )
            .child(Text::new("Label").line_limit(2))
            .into()
    }))
}

fn field_scenario() -> Scenario {
    Scenario::new("fields", fields)
        .expect_field("Tip", Field::Tooltip, Some("before"))
        .expect_field("Label", Field::LineLimit, Some("2"))
        .expect_field("Tip", Field::LineLimit, None)
        .click("Tip")
        .expect_field("Tip", Field::Tooltip, Some("after"))
}

#[test]
fn read_back_fields_are_compared() {
    run(
        &field_scenario(),
        &mut Faulty::target(fields, Faults::default()),
    )
    .unwrap();

    // A platform that shows a stale tooltip after the update.
    let faults = Faults {
        field: Some((Field::Tooltip, Some("before".into()))),
        ..Faults::default()
    };
    let error = run(&field_scenario(), &mut Faulty::target(fields, faults)).unwrap_err();
    assert_eq!(error.step, 4, "{error}");
    assert_eq!(error.kind.to_string(), "mismatch #1.tooltip");
    assert!(
        error
            .message
            .contains("tooltip is Some(\"before\") natively, Some(\"after\") in the reference"),
        "{}",
        error.message
    );

    // A driver that cannot read the field back.
    let faults = Faults {
        no_readback: true,
        ..Faults::default()
    };
    let error = run(&field_scenario(), &mut Faulty::target(fields, faults)).unwrap_err();
    assert_eq!(
        (error.step, error.kind.to_string()),
        (0, "missing-readback tooltip".to_string())
    );
}

/// An app whose padding lands between device pixels at scale 2.
fn fractional() -> App {
    App::new().window(
        Window::new("Dense", || {
            Column::new()
                .padding(10.25)
                .gap(3.25)
                .child(Text::new("first"))
                .child(Button::new("second"))
                .into()
        })
        .size(300.0, 200.0),
    )
}

/// A backend at scale 2 lays out on the half-point grid; the shadow takes
/// the driver's scale and agrees exactly.
#[test]
fn the_shadow_lays_out_at_the_drivers_scale() {
    let scenario = Scenario::new("dense", fractional)
        .click("second")
        .snapshot("dense");
    let mut target = DriverTarget::new(HeadlessDriver::with_scale(fractional(), 2.0), fractional());
    let report = run(&scenario, &mut target).unwrap();
    // The geometry really is off the 1x grid.
    assert!(
        report.snapshots[0].1.contains(".5"),
        "{}",
        report.snapshots[0].1
    );
    let label = Locator::text("first").resolve(&target.tree()).unwrap();
    let frame = target.driver.snapshot(label).unwrap().frame;
    assert_eq!(frame.x, 10.5);

    // A shadow left at 1x would reject the same correct geometry.
    let native = DriverTarget::new(HeadlessDriver::with_scale(fractional(), 2.0), fractional());
    let at_1x = HeadlessTarget::new(fractional());
    let mut native_tree = at_1x.tree();
    for node in &mut native_tree.nodes {
        node.state = native.driver.snapshot(node.id);
    }
    let differences = compare_trees(&native_tree, &at_1x.tree());
    assert!(
        differences.iter().any(|d| d.contains("frame is [10.5,")),
        "{differences:?}"
    );
}

fn progress() -> App {
    App::new().window(Window::new("Progress", || {
        let busy = signal(false);
        Column::new()
            .child(
                ProgressBar::new()
                    .value(|| 0.5)
                    .indeterminate(move || busy.get()),
            )
            .child(Button::new("Busy").on_click(move || busy.set(true)))
            .child(Button::new("Resume").on_click(move || busy.set(false)))
            .into()
    }))
}

/// The contract lets an indeterminate bar ignore its value, so a platform
/// that reports 0 then passes; once the bar is determinate again, the value
/// must be the recorded one.
#[test]
fn an_indeterminate_progress_bar_value_is_not_compared() {
    let faults = Faults {
        zero_progress: true,
        ..Faults::default()
    };
    let busy = Scenario::new("busy", progress).click("Busy");
    run(&busy, &mut Faulty::target(progress, faults.clone())).unwrap();
    let resumed = busy.click("Resume");
    let error = run(&resumed, &mut Faulty::target(progress, faults)).unwrap_err();
    assert_eq!(
        (error.step, error.kind.to_string()),
        (1, "mismatch #1.value".to_string())
    );
}

fn editor() -> App {
    App::new().window(Window::new("Editor", || {
        let text = signal(String::new());
        Column::new()
            .child(
                aluminium_core::TextInput::new()
                    .placeholder("Here")
                    .text(move || text.get())
                    .on_input(move |t| text.set(t)),
            )
            .child(Text::dynamic(move || format!("value {:?}", text.get())))
            .into()
    }))
}

/// A driver without the hook for an input does not deliver it, so the
/// shadow must not get it either: the step fails as the missing hook, not
/// as the difference the undelivered input would leave.
#[test]
fn a_missing_input_hook_leaves_the_shadow_alone() {
    let scenario = Scenario::new("compose", editor)
        .focus(Locator::placeholder("Here"))
        .compose(Locator::placeholder("Here"), "ka");
    run(&scenario, &mut Faulty::target(editor, Faults::default())).unwrap();
    let faults = Faults {
        no_compose_hook: true,
        ..Faults::default()
    };
    let error = run(&scenario, &mut Faulty::target(editor, faults)).unwrap_err();
    assert_eq!(
        (error.step, error.kind.to_string()),
        (1, "missing-hook compose_text".to_string()),
        "{error}"
    );
}

fn hidden_label() -> App {
    App::new().window(
        Window::new("Hidden", || {
            let shown = signal(true);
            Column::new()
                .child(Text::new("ghost").hidden(move || !shown.get()))
                .child(Button::new("Hide").on_click(move || shown.set(false)))
                .into()
        })
        .size(300.0, 200.0),
    )
}

/// The core does not lay a hidden widget out again, so a platform keeps the
/// frame it had when shown while the reference has another. Hidden on both
/// sides, the frames are not compared; hidden on one side only, they are.
#[test]
fn a_widget_hidden_on_both_sides_has_no_frame_compared() {
    let mut reference = HeadlessTarget::new(hidden_label());
    let label = Locator::text("ghost").resolve(&reference.tree()).unwrap();
    let hide = Locator::text("Hide").resolve(&reference.tree()).unwrap();
    reference.perform(hide, &NativeAction::Click).unwrap();
    let want = reference.tree();
    assert!(want.effectively_hidden(label));

    let mut native = want.clone();
    let node = native.nodes.iter_mut().find(|n| n.id == label).unwrap();
    let state = node.state.as_mut().unwrap();
    state.frame.x += 37.0;
    state.frame.width += 11.0;
    let differences = compare_trees(&native, &want);
    assert!(differences.is_empty(), "{differences:?}");

    // Shown natively, the moved frame is a difference again.
    let node = native.nodes.iter_mut().find(|n| n.id == label).unwrap();
    node.state.as_mut().unwrap().hidden = false;
    let differences = compare_trees(&native, &want);
    assert!(
        differences.iter().any(|d| d.contains("frame is")),
        "{differences:?}"
    );
}
