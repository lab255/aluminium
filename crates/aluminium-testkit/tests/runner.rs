//! The scenario runner and the recorder's contract checks.

use aluminium_core::prelude::*;
use aluminium_core::{HeuristicMeasurer, Mutation, UiCore, WidgetId, WidgetKind};
use aluminium_testkit::recorder::Mirror;
use aluminium_testkit::{run, Expect, HeadlessTarget, Locator, RecordingTarget, Scenario};

fn form() -> App {
    App::new().window(Window::new("form", || {
        let on = signal(false);
        let level = signal(0.0);
        let pick = signal(0usize);
        Column::new()
            .child(Checkbox::new("Agree").bind(on))
            .child(Text::dynamic(move || format!("agree={}", on.get())))
            .child(Slider::new(0.0, 10.0).bind(level))
            .child(Text::dynamic(move || format!("level={}", level.get())))
            .child(Select::new(["a", "b", "c"]).bind(pick))
            .child(TextInput::new().placeholder("Name"))
            .into()
    }))
}

fn form_scenario() -> Scenario {
    Scenario::new("form", form)
        .toggle("Agree")
        .expect_shown("agree=true")
        .expect("Agree", Expect::Checked(true))
        .set_value(Locator::nth(WidgetKind::Slider, 0), 4.0)
        .expect_shown("level=4")
        .select(Locator::nth(WidgetKind::Select, 0), 2)
        .expect(Locator::nth(WidgetKind::Select, 0), Expect::Selected(2))
        .type_text(Locator::placeholder("Name"), "Ada")
        .expect_text(Locator::placeholder("Name"), "Ada")
        .resize(300.0, 200.0)
        .snapshot("end")
}

#[test]
fn a_scenario_runs_identically_on_headless_and_the_recorder() {
    let scenario = form_scenario();
    let headless = run(&scenario, &mut HeadlessTarget::new(scenario.app())).unwrap();
    let recorded = run(&scenario, &mut RecordingTarget::new(scenario.app())).unwrap();
    assert_eq!(headless, recorded);
    assert!(headless.snapshots[0]
        .1
        .contains("window 1 \"form\" 300x200"));
}

#[test]
fn a_failing_expectation_names_the_step_and_shows_the_tree() {
    let scenario = Scenario::new("form", form)
        .toggle("Agree")
        .expect("Agree", Expect::Checked(false));
    let error = run(&scenario, &mut HeadlessTarget::new(scenario.app())).unwrap_err();
    assert_eq!(error.step, 1);
    assert!(
        error.message.contains("found Some(true)"),
        "{}",
        error.message
    );
    assert!(
        error.tree.contains("Checkbox #1 \"Agree\""),
        "{}",
        error.tree
    );
}

#[test]
fn unknown_locators_and_misapplied_actions_are_errors_not_panics() {
    let missing = Scenario::new("form", form).click("No such button");
    let error = run(&missing, &mut HeadlessTarget::new(missing.app())).unwrap_err();
    assert!(
        error.message.contains("no widget matches"),
        "{}",
        error.message
    );

    let misapplied = Scenario::new("form", form).toggle(Locator::nth(WidgetKind::Slider, 0));
    for target in [
        &mut HeadlessTarget::new(misapplied.app()) as &mut dyn aluminium_testkit::ScenarioTarget,
        &mut RecordingTarget::new(misapplied.app()),
    ] {
        let error = run(&misapplied, target).unwrap_err();
        assert!(
            error.message.contains("does not apply to a Slider"),
            "{}",
            error.message
        );
    }

    let out_of_range = Scenario::new("form", form).select(Locator::nth(WidgetKind::Select, 0), 9);
    let error = run(&out_of_range, &mut HeadlessTarget::new(out_of_range.app())).unwrap_err();
    assert!(error.message.contains("out of range"), "{}", error.message);
}

/// A native user cannot activate a disabled control, so neither reference
/// target may: dispatching the click would reach a state no backend can.
#[test]
fn reference_targets_refuse_to_act_on_disabled_widgets() {
    let app = || {
        App::new().window(Window::new("w", || {
            let fired = signal(false);
            Column::new()
                .child(
                    Button::new("Locked")
                        .enabled(|| false)
                        .on_click(move || fired.set(true)),
                )
                .child(Text::dynamic(move || format!("fired={}", fired.get())))
                .into()
        }))
    };
    let scenario = Scenario::new("disabled", app)
        .click("Locked")
        .expect_shown("fired=true");
    for target in [
        &mut HeadlessTarget::new(scenario.app()) as &mut dyn aluminium_testkit::ScenarioTarget,
        &mut RecordingTarget::new(scenario.app()),
    ] {
        let error = run(&scenario, target).unwrap_err();
        assert_eq!(error.step, 0, "{error}");
        assert!(
            error
                .message
                .contains("is disabled, so a user cannot Click it"),
            "{}",
            error.message
        );
        assert!(error.tree.contains("\"fired=false\""), "{}", error.tree);
    }

    // Pointer movement still reaches a disabled widget.
    let hover = Scenario::new("disabled", app).hover("Locked", true);
    run(&hover, &mut HeadlessTarget::new(hover.app())).unwrap();
    run(&hover, &mut RecordingTarget::new(hover.app())).unwrap();
}

#[test]
fn expect_absent_fails_when_the_widget_exists() {
    let scenario = Scenario::new("form", form).expect_absent("Agree");
    let error = run(&scenario, &mut HeadlessTarget::new(scenario.app())).unwrap_err();
    assert!(error.message.contains("matches"), "{}", error.message);
}

#[test]
fn closing_the_last_window_records_close_and_quit() {
    let scenario = Scenario::new("form", form).request_close();
    let mut recorder = RecordingTarget::new(scenario.app());
    run(&scenario, &mut recorder).unwrap();
    assert!(recorder.mirror.quit);
    assert!(recorder
        .log()
        .contains("CloseWindow { window: WindowId(1) }\nQuit\n"));
}

#[test]
fn waiting_fires_due_timers_on_both_headless_targets() {
    let ticking = || {
        App::new().window(Window::new("t", || {
            let ticks = signal(0);
            interval(100, move || ticks.update(|t| *t += 1)).detach();
            Text::dynamic(move || format!("ticks={}", ticks.get())).into()
        }))
    };
    let scenario = Scenario::new("ticks", ticking)
        .wait(250)
        .expect_shown("ticks=2")
        .wait(50)
        .expect_shown("ticks=3");
    run(&scenario, &mut HeadlessTarget::new(scenario.app())).unwrap();
    run(&scenario, &mut RecordingTarget::new(scenario.app())).unwrap();
}

// ---- the mirror's contract checks ------------------------------------------
//
// The batches come from the real core, not hand-built mutations, so the
// fixtures follow protocol changes (new fields on `Create`, say) without
// edits here.

/// The core's first batch for an app that shows `view` in one window.
/// WS-1B's `Create { before }` and `Mutation::Reorder` place native
/// siblings in document order. Both reference targets follow them: the
/// recorder's mirror models both (and checks its order against the core's
/// document order after every batch), and snapshots list siblings in
/// native order, not creation order.
#[test]
fn both_reference_targets_keep_native_siblings_in_document_order() {
    let app = || {
        App::new().window(Window::new("w", || {
            let shown = signal(false);
            let items = signal(vec!["x", "y", "z"]);
            Column::new()
                .child(Button::new("Insert").on_click(move || shown.set(true)))
                .child(Button::new("Reverse").on_click(move || items.update(|v| v.reverse())))
                .child(show(move || shown.get(), || Text::new("inserted").into()))
                .child(Text::new("after"))
                .child(list_keyed(
                    move || items.get(),
                    |item| *item,
                    |_, item| Text::new(*item).into(),
                ))
                .into()
        }))
    };
    let scenario = Scenario::new("order", app)
        .click("Insert")
        .click("Reverse")
        .snapshot("reordered");
    let mut recorder = RecordingTarget::new(scenario.app());
    let recorded = run(&scenario, &mut recorder).unwrap();
    let headless = run(&scenario, &mut HeadlessTarget::new(scenario.app())).unwrap();
    assert_eq!(recorded, headless);
    assert!(
        recorder.log().contains("before: Some("),
        "{}",
        recorder.log()
    );
    assert!(recorder.log().contains("Reorder {"), "{}", recorder.log());

    let tree = &recorded.snapshots[0].1;
    let texts: Vec<&str> = tree
        .lines()
        .filter_map(|line| line.split('"').nth(1))
        .filter(|text| ["inserted", "after", "x", "y", "z"].contains(text))
        .collect();
    assert_eq!(texts, ["inserted", "after", "z", "y", "x"], "{tree}");
}

/// Astra's case: an autofocused input whose `on_focus` updates a label.
/// Both reference targets apply the `Focus` request after the batch and
/// deliver `FocusChanged`, so the label reads `focus=true` and the input is
/// shown focused on both.
#[test]
fn both_reference_targets_deliver_autofocus() {
    let app = || {
        App::new().window(Window::new("w", || {
            let has_focus = signal(false);
            Column::new()
                .child(
                    TextInput::new()
                        .placeholder("name")
                        .autofocus()
                        .on_focus(move |focused| has_focus.set(focused)),
                )
                .child(Text::dynamic(move || format!("focus={}", has_focus.get())))
                .into()
        }))
    };
    let scenario = Scenario::new("autofocus", app)
        .expect_shown("focus=true")
        .snapshot("focused");
    let mut recorder = RecordingTarget::new(scenario.app());
    let recorded = run(&scenario, &mut recorder).unwrap_or_else(|e| panic!("{e}"));
    let headless = run(&scenario, &mut HeadlessTarget::new(scenario.app())).unwrap();
    assert_eq!(recorded, headless);
    assert!(recorder.log().contains("Focus {"), "{}", recorder.log());
    let tree = &recorded.snapshots[0].1;
    assert!(
        tree.lines()
            .any(|l| l.trim_start().starts_with("TextInput") && l.ends_with(" focused")),
        "{tree}"
    );
}

/// A `Focus` request for a widget that cannot take focus (here a disabled
/// input) is ignored on both reference targets, as the headless reference
/// specifies.
#[test]
fn both_reference_targets_ignore_focus_for_a_disabled_widget() {
    let app = || {
        App::new().window(Window::new("w", || {
            let has_focus = signal(false);
            Column::new()
                .child(
                    TextInput::new()
                        .autofocus()
                        .enabled(|| false)
                        .on_focus(move |focused| has_focus.set(focused)),
                )
                .child(Text::dynamic(move || format!("focus={}", has_focus.get())))
                .into()
        }))
    };
    let scenario = Scenario::new("disabled autofocus", app)
        .expect_shown("focus=false")
        .snapshot("unfocused");
    let recorded =
        run(&scenario, &mut RecordingTarget::new(scenario.app())).unwrap_or_else(|e| panic!("{e}"));
    let headless = run(&scenario, &mut HeadlessTarget::new(scenario.app())).unwrap();
    assert_eq!(recorded, headless);
    assert!(
        !recorded.snapshots[0].1.contains(" focused"),
        "{recorded:?}"
    );
}

/// Focus moves from one input to another through a `FocusHandle`. The old
/// owner hears `FocusChanged(false)` before the new one hears `true`, on
/// both reference targets, and only the new owner is shown focused.
#[test]
fn both_reference_targets_move_focus_blur_first() {
    let app = || {
        App::new().window(Window::new("w", || {
            let log = signal(String::new());
            let second = FocusHandle::new();
            let note = move |name: &'static str| {
                move |focused: bool| {
                    log.update(|l| {
                        l.push_str(&format!("{name}{} ", if focused { '+' } else { '-' }))
                    })
                }
            };
            Column::new()
                .child(
                    TextInput::new()
                        .placeholder("a")
                        .autofocus()
                        .on_focus(note("a")),
                )
                .child(
                    TextInput::new()
                        .placeholder("b")
                        .focus_handle(&second)
                        .on_focus(note("b")),
                )
                .child(Button::new("Next").on_click(move || second.focus()))
                .child(Text::dynamic(move || {
                    format!("log: {}", log.get().trim_end())
                }))
                .into()
        }))
    };
    let scenario = Scenario::new("move focus", app)
        .expect_shown("log: a+")
        .click("Next")
        .expect_shown("log: a+ a- b+")
        .snapshot("moved");
    let recorded =
        run(&scenario, &mut RecordingTarget::new(scenario.app())).unwrap_or_else(|e| panic!("{e}"));
    let headless = run(&scenario, &mut HeadlessTarget::new(scenario.app())).unwrap();
    assert_eq!(recorded, headless);
    let focused: Vec<&str> = recorded.snapshots[0]
        .1
        .lines()
        .filter(|l| l.ends_with(" focused"))
        .collect();
    assert_eq!(focused.len(), 1, "{focused:?}");
    assert!(
        focused[0].trim_start().starts_with("TextInput #2"),
        "{focused:?}"
    );
}

fn init_batch(view: fn() -> View) -> Vec<Mutation> {
    let core = UiCore::new(App::new().window(Window::new("w", view)));
    core.set_measurer(HeuristicMeasurer);
    core.init()
}

fn scrolled_label() -> View {
    Scroll::new(Text::new("inside")).into()
}

fn created_ids(batch: &[Mutation]) -> Vec<WidgetId> {
    batch
        .iter()
        .filter_map(|m| match m {
            Mutation::Create { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

#[test]
#[should_panic(expected = "while children")]
fn the_mirror_rejects_destroying_a_parent_before_its_children() {
    let batch = init_batch(scrolled_label);
    let scroll = created_ids(&batch)[0];
    let mut mirror = Mirror::default();
    mirror.apply(&batch);
    mirror.apply(&[Mutation::Destroy { id: scroll }]);
}

#[test]
#[should_panic(expected = "without a SetFrame")]
fn the_mirror_rejects_a_create_without_a_frame() {
    let mut batch = init_batch(|| Text::new("label").into());
    batch.retain(|m| !matches!(m, Mutation::SetFrame { .. }));
    Mirror::default().apply(&batch);
}

#[test]
#[should_panic(expected = "Quit must be the last mutation")]
fn the_mirror_rejects_mutations_after_quit() {
    let mut mirror = Mirror::default();
    mirror.apply(&[Mutation::Quit, Mutation::StopTimer { id: 1 }]);
}

#[test]
fn the_mirror_accepts_the_core_batches_its_rejection_tests_start_from() {
    let mut mirror = Mirror::default();
    let batch = init_batch(scrolled_label);
    assert_eq!(created_ids(&batch).len(), 2, "{batch:?}");
    mirror.apply(&batch);
    Mirror::default().apply(&init_batch(|| Text::new("label").into()));
}

// ---- the injected-bug check, at the stream level ---------------------------

/// The design review's acceptance bug, "a parent `Destroy` before its
/// children", injected into a real core batch: tearing down a `Scroll`
/// that holds a label. The unmodified batch applies cleanly; with the
/// destroys reordered parent-first, the contract check rejects it. (The same
/// bug injected into the core's `remove_subtree` makes the reconciler
/// oracle fail with this minimal case; see docs/TESTING.md.)
#[test]
fn a_parent_destroyed_before_its_children_is_caught() {
    use aluminium_core::Event;
    let app = || {
        App::new().window(Window::new("w", || {
            let scrolled = signal(true);
            Column::new()
                .child(Button::new("swap").on_click(move || scrolled.set(false)))
                .child(Dyn::new(move || {
                    if scrolled.get() {
                        Scroll::new(Text::new("inside")).into()
                    } else {
                        Text::new("inside").into()
                    }
                }))
                .into()
        }))
    };
    let teardown = |reorder: bool| {
        let core = UiCore::new(app());
        core.set_measurer(HeuristicMeasurer);
        let mut mirror = Mirror::default();
        mirror.apply(&core.init());
        let mut batch = core.handle_event(Event::Clicked { id: WidgetId(1) });
        let destroys: Vec<usize> = batch
            .iter()
            .enumerate()
            .filter(|(_, m)| matches!(m, Mutation::Destroy { .. }))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(destroys.len(), 2, "label then scroll: {batch:?}");
        if reorder {
            batch.swap(destroys[0], destroys[1]);
        }
        mirror.apply(&batch);
    };
    teardown(false);
    let caught = std::panic::catch_unwind(|| teardown(true)).unwrap_err();
    let message = caught.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(message.contains("while children"), "{message}");
}

/// A clickable surface with its title in a label (a themed button, WS-2B
/// #29): a click located by the title lands on the surface, on both
/// reference targets.
#[test]
fn a_click_on_a_label_inside_a_clickable_surface_reaches_the_surface() {
    fn app() -> App {
        let clicks = signal(0u32);
        App::new().window(Window::new("w", move || {
            Column::new()
                .child(
                    Surface::new()
                        .on_click(move || clicks.set(clicks.get() + 1))
                        .child(Text::new("Press me")),
                )
                .child(Text::dynamic(move || format!("clicks {}", clicks.get())))
                .into()
        }))
    }
    let scenario = Scenario::new("themed-button", app)
        .click("Press me")
        .expect_text(Locator::nth(WidgetKind::Label, 1), "clicks 1");
    run(&scenario, &mut HeadlessTarget::new(scenario.app())).expect("headless");
    run(&scenario, &mut RecordingTarget::new(scenario.app())).expect("recorder");
}

/// The options of a drawn radio group are no elements of their own to assistive
/// technology, and a user still clicks one.
#[test]
fn a_choice_in_a_drawn_radio_group_clicks_its_option() {
    use aluminium_core::theme::{ControlStyle, ThemeScope};
    fn app() -> App {
        App::new().window(Window::new("w", || {
            let size = signal(0usize);
            let group = RadioGroup::new(["Small", "Medium", "Large"]).bind(size);
            let size = Text::dynamic(move || format!("size {}", size.get()));
            let all = Column::new().child(group).child(size);
            ThemeScope::control_style(ControlStyle::Themed, all).into()
        }))
    }
    let scenario = Scenario::new("drawn-radio-group", app)
        .select(Locator::nth(WidgetKind::RadioGroup, 0), 2)
        .expect_shown("size 2")
        .select(Locator::nth(WidgetKind::RadioGroup, 0), 1)
        .expect_shown("size 1");
    run(&scenario, &mut HeadlessTarget::new(scenario.app())).expect("headless");
    run(&scenario, &mut RecordingTarget::new(scenario.app())).expect("recorder");
}

#[test]
fn a_toggle_on_a_themed_checkbox_clicks_its_surface() {
    // A themed checkbox: a clickable surface that flips on click, with its
    // label in a label inside it.
    fn app() -> App {
        let on = signal(false);
        App::new().window(Window::new("w", move || {
            Column::new()
                .child(
                    Surface::new()
                        .test_id("remember")
                        .on_click(move || on.set(!on.get()))
                        .child(Text::new("Remember me")),
                )
                .child(Text::dynamic(move || format!("on {}", on.get())))
                .into()
        }))
    }
    let scenario = Scenario::new("themed-checkbox", app)
        .toggle("Remember me")
        .expect_text(Locator::nth(WidgetKind::Label, 1), "on true")
        .toggle(Locator::test_id("remember"))
        .expect_text(Locator::nth(WidgetKind::Label, 1), "on false");
    run(&scenario, &mut HeadlessTarget::new(scenario.app())).expect("headless");
    run(&scenario, &mut RecordingTarget::new(scenario.app())).expect("recorder");
}
