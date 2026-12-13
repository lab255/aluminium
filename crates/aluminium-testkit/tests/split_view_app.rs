//! An app shaped like the showcases (a split view with a collapsible
//! sidebar, a toolbar with a search field, a subtitle) through the checks
//! `tests/examples.rs` runs on every example: the recorder's mirror agrees
//! with the headless reference after every step, and the driver runner
//! matches the headless runner. Widgets inside split panes are modelled
//! everywhere (placed at their pane's offset, hidden with a collapsed
//! pane, reached by clicks and pointer presses, rendered under their
//! split view).

use aluminium_core::inspect::NativeAction;
use aluminium_core::prelude::*;
use aluminium_core::{WidgetId, WindowId};
use aluminium_testkit::{
    run, DriverTarget, HeadlessDriver, HeadlessTarget, Input, Locator, RecordingTarget, Scenario,
    ScenarioTarget, Tree, WindowAction,
};

fn app() -> App {
    let last = signal(String::from("none"));
    App::new().window(
        Window::new("Notes", move || {
            SplitView::new()
                .pane(
                    Pane::new(
                        Column::new()
                            .child(Text::new("Sidebar"))
                            .child(Button::new("Pick").on_click(move || last.set("pick".into()))),
                    )
                    .size(200.0)
                    .limits(150.0, 300.0)
                    .collapsible(),
                )
                .pane(
                    Pane::new(
                        Column::new()
                            .child(Text::dynamic(move || format!("last {}", last.get())))
                            .child(
                                Surface::new()
                                    .child(Text::new("Row"))
                                    .on_pointer(move |e: PointerEvent| {
                                        if e.phase == PointerPhase::Down {
                                            last.set("row".into());
                                        }
                                    })
                                    .test_id("row"),
                            )
                            .child(Button::new("More").on_click(move || last.set("more".into()))),
                    )
                    .limits(200.0, f32::INFINITY),
                )
                .collapse_below(500.0)
                .test_id("split")
                .into()
        })
        .subtitle("3 notes")
        .style(WindowStyle::Unified)
        .size(800.0, 400.0)
        .toolbar(move || {
            Toolbar::new()
                .item(ToolbarItem::button("Add").on_action(move || last.set("add".into())))
                .item(
                    ToolbarItem::search("Search notes")
                        .on_change(move |t| last.set(format!("search {t}"))),
                )
        }),
    )
}

fn scenario() -> Scenario {
    Scenario::new("split-view-app", app)
        .snapshot("initial")
        .click("Pick")
        .expect_shown("last pick")
        .click("More")
        .expect_shown("last more")
        .pointer_click(Locator::text("Row"))
        .expect_shown("last row")
        .click_toolbar_item("Add")
        .expect_shown("last add")
        .type_in_toolbar_search("Search notes", "milk")
        .expect_shown("last search milk")
        // Below 500pt the sidebar collapses: its widgets are hidden.
        .resize(400.0, 400.0)
        .expect_hidden("Pick", true)
        .expect_hidden("More", false)
        // Tab skips the collapsed pane's button.
        .key(Key::Tab)
        .key(Key::Tab)
        .key(Key::Tab)
        .snapshot("collapsed")
        .resize(800.0, 400.0)
        .expect_hidden("Pick", false)
        .snapshot("expanded")
}

/// Every step's tree, rendered, from both targets, which must be equal.
struct Lockstep<A, B> {
    a: A,
    b: B,
}

impl<A: ScenarioTarget, B: ScenarioTarget> Lockstep<A, B> {
    fn agree(&self, after: &str) -> Result<(), String> {
        let (a, b) = (self.a.tree().render(), self.b.tree().render());
        if a == b {
            Ok(())
        } else {
            Err(format!(
                "targets disagree after {after}\n--- first\n{a}--- second\n{b}"
            ))
        }
    }
}

impl<A: ScenarioTarget, B: ScenarioTarget> ScenarioTarget for Lockstep<A, B> {
    fn tree(&self) -> Tree {
        self.a.tree()
    }
    fn perform(&mut self, id: WidgetId, action: &NativeAction) -> Result<(), String> {
        self.a.perform(id, action)?;
        self.b.perform(id, action)?;
        self.agree(&format!("{action:?} on {id}"))
    }
    fn window_action(&mut self, window: WindowId, action: &WindowAction) -> Result<(), String> {
        self.a.window_action(window, action)?;
        self.b.window_action(window, action)?;
        self.agree(&format!("{action:?}"))
    }
    fn wait(&mut self, ms: u64) {
        self.a.wait(ms);
        self.b.wait(ms);
    }
    fn input(&mut self, input: &Input) -> Result<(), String> {
        self.a.input(input)?;
        self.b.input(input)?;
        self.agree(&format!("{input:?}"))
    }
    fn window_frame(&self, id: WidgetId) -> Result<(WindowId, aluminium_core::Rect), String> {
        let (a, b) = (self.a.window_frame(id)?, self.b.window_frame(id)?);
        if a == b {
            Ok(a)
        } else {
            Err(format!("targets place {id} at {a:?} and {b:?}"))
        }
    }
}

#[test]
fn the_reference_runs_the_split_view_app() {
    let s = scenario();
    let report = run(&s, &mut HeadlessTarget::for_scenario(&s)).unwrap();
    let initial = &report.snapshots[0].1;
    // The panes' widgets are under the split view, the second pane's
    // after the first pane and the divider.
    assert!(
        initial.contains("Pick") && initial.contains("More"),
        "{initial}"
    );
}

#[test]
fn the_recorder_agrees_with_headless_in_split_panes() {
    let s = scenario();
    let mut both = Lockstep {
        a: HeadlessTarget::for_scenario(&s),
        b: RecordingTarget::for_scenario(&s),
    };
    both.agree("init").unwrap();
    run(&s, &mut both).unwrap();
}

#[test]
fn the_driver_runner_matches_headless_in_split_panes() {
    let s = scenario();
    let mut driver = DriverTarget::new(HeadlessDriver::for_scenario(&s), s.app());
    let via_driver = run(&s, &mut driver).unwrap();
    let via_headless = run(&s, &mut HeadlessTarget::for_scenario(&s)).unwrap();
    assert_eq!(via_driver, via_headless);
}

/// A themed list's rows driven by pointer and keys, as a sidebar is
/// navigated: the recorder's mirror must agree with the reference.
fn list_app() -> App {
    let selected = signal(None::<u32>);
    App::new().window(
        Window::new("Sidebar", move || {
            Column::new()
                .child(Text::dynamic(move || {
                    format!("selected {:?}", selected.get())
                }))
                .child(
                    List::new(
                        || vec![(1u32, "Inbox"), (2, "Drafts"), (3, "Archive")],
                        |row| row.0,
                        |row| ListRow::new(row.1),
                    )
                    .label("Folders")
                    .selection(selected),
                )
                .into()
        })
        .size(300.0, 300.0),
    )
}

fn list_scenario() -> Scenario {
    Scenario::new("sidebar-list", list_app)
        // By its accessible name: the list shows no text of its own.
        .focus(Locator::Label("Folders".into()))
        .expect_focused(Locator::Label("Folders".into()), true)
        .pointer_click(Locator::text("Drafts"))
        .expect_shown("selected Some(2)")
        .key(Key::ArrowDown)
        .expect_shown("selected Some(3)")
        .key(Key::ArrowUp)
        .key(Key::ArrowUp)
        .expect_shown("selected Some(1)")
}

#[test]
fn the_recorder_agrees_with_headless_on_list_rows() {
    let s = list_scenario();
    run(&s, &mut HeadlessTarget::for_scenario(&s)).unwrap();
    let mut both = Lockstep {
        a: HeadlessTarget::for_scenario(&s),
        b: RecordingTarget::for_scenario(&s),
    };
    run(&s, &mut both).unwrap();
}
