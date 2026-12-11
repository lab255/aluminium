//! The scenario format: build an app, then run steps against it.
//!
//! A [`Scenario`] is plain data plus an app constructor. It knows nothing
//! about backends: [`run`] executes it against any [`ScenarioTarget`]
//! (headless, the mutation recorder, or a native backend's test driver), so
//! the same script checks every backend.
//!
//! ```
//! use aluminium_core::prelude::*;
//! use aluminium_core::WidgetKind;
//! use aluminium_testkit::{run, HeadlessTarget, Locator, Scenario};
//!
//! let scenario = Scenario::new("counter", || {
//!     App::new().window(Window::new("Counter", || {
//!         let count = signal(0);
//!         Column::new()
//!             .child(Text::dynamic(move || format!("Count: {}", count.get())))
//!             .child(Button::new("Add").on_click(move || count.update(|c| *c += 1)))
//!             .into()
//!     }))
//! })
//! .click("Add")
//! .expect_text(Locator::nth(WidgetKind::Label, 0), "Count: 1");
//!
//! let mut target = HeadlessTarget::new(scenario.app());
//! run(&scenario, &mut target).unwrap();
//! ```

use crate::tree::{frame, NodeInfo, Tree};
use aluminium_core::inspect::{NativeAction, WidgetSnapshot};
use aluminium_core::{App, Appearance, Key, Modifiers, Rect, WidgetId, WidgetKind, WindowId};
use std::fmt;
use std::rc::Rc;

/// Finds one widget in a target's tree.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub enum Locator {
    /// The earliest-created widget whose visible text equals this (labels,
    /// buttons, checkboxes, and inputs by their current value).
    Text(String),
    /// The earliest-created input whose placeholder equals this.
    Placeholder(String),
    /// The `index`-th widget of `kind`, counting in document order from 0.
    Nth(WidgetKind, usize),
    /// A widget id. Ids are allocated deterministically, so the same app
    /// has the same ids on every target.
    Id(WidgetId),
    /// The earliest widget, in document order, whose test identifier
    /// (`AccessibilityIdentifier`, set with `.test_id()`) equals this.
    TestId(String),
}

impl Locator {
    pub fn text(text: impl Into<String>) -> Self {
        Locator::Text(text.into())
    }

    pub fn placeholder(text: impl Into<String>) -> Self {
        Locator::Placeholder(text.into())
    }

    pub fn nth(kind: WidgetKind, index: usize) -> Self {
        Locator::Nth(kind, index)
    }

    pub fn test_id(id: impl Into<String>) -> Self {
        Locator::TestId(id.into())
    }

    /// Resolve against a tree. Text matching uses each node's state, so
    /// for a native driver it matches what the platform reports.
    pub fn resolve(&self, tree: &Tree) -> Result<WidgetId, String> {
        let nodes = tree.in_order();
        let state = |n: &&NodeInfo| n.state.clone();
        let hit = match self {
            Locator::Text(text) => nodes
                .iter()
                .find(|n| state(n).and_then(|s| s.text).as_deref() == Some(text.as_str())),
            Locator::Placeholder(text) => nodes.iter().find(|n| n.placeholder == *text),
            Locator::Nth(kind, index) => nodes
                .iter()
                .filter(|n| state(n).is_some_and(|s| s.kind == *kind))
                .nth(*index),
            Locator::Id(id) => nodes.iter().find(|n| n.id == *id),
            Locator::TestId(test_id) => nodes
                .iter()
                .find(|n| n.test_id.as_deref() == Some(test_id.as_str())),
        };
        hit.map(|n| n.id)
            .ok_or_else(|| format!("no widget matches {self}"))
    }
}

impl fmt::Display for Locator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Locator::Text(text) => write!(f, "{text:?}"),
            Locator::Placeholder(text) => write!(f, "placeholder {text:?}"),
            Locator::Nth(kind, index) => write!(f, "{kind:?}[{index}]"),
            Locator::Id(id) => write!(f, "{id}"),
            Locator::TestId(test_id) => write!(f, "test id {test_id:?}"),
        }
    }
}

impl From<&str> for Locator {
    fn from(text: &str) -> Self {
        Locator::Text(text.to_string())
    }
}

impl From<WidgetId> for Locator {
    fn from(id: WidgetId) -> Self {
        Locator::Id(id)
    }
}

/// A window-level action. [`NativeAction`] covers widgets only; a native
/// driver supports these through [`TestDriverExt`](crate::TestDriverExt).
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub enum WindowAction {
    /// Resize the content area, in logical points.
    Resize { width: f32, height: f32 },
    /// Click the window's close button.
    RequestClose,
}

/// A state assertion on one widget.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub enum Expect {
    Text(String),
    Checked(bool),
    Value(f64),
    Selected(usize),
    Enabled(bool),
    /// The frame in logical points, relative to the native parent.
    Frame(Rect),
    /// Whether the widget has keyboard focus.
    Focused(bool),
    /// Whether the widget is hidden, by its own `Hidden` or a hidden native
    /// ancestor (see [`Tree::effectively_hidden`]).
    Hidden(bool),
}

impl Expect {
    /// Check against `id` in `tree`, whose state must be present.
    fn check_in(&self, tree: &Tree, id: WidgetId) -> Result<(), String> {
        let state = tree.node(id).and_then(|n| n.state.clone());
        let state = state.ok_or_else(|| format!("{id} has no native widget"))?;
        if let Expect::Hidden(want) = self {
            let hidden = tree.effectively_hidden(id);
            return if hidden == *want {
                Ok(())
            } else {
                Err(format!("expected {self:?}, found {hidden}"))
            };
        }
        self.check(&state)
    }

    fn check(&self, s: &WidgetSnapshot) -> Result<(), String> {
        let (ok, actual) = match self {
            Expect::Text(want) => (s.text.as_ref() == Some(want), format!("{:?}", s.text)),
            Expect::Checked(want) => (s.checked == Some(*want), format!("{:?}", s.checked)),
            Expect::Value(want) => (s.value == Some(*want), format!("{:?}", s.value)),
            Expect::Selected(want) => (s.selected == Some(*want), format!("{:?}", s.selected)),
            Expect::Enabled(want) => (s.enabled == *want, format!("{}", s.enabled)),
            Expect::Frame(want) => (s.frame == *want, frame(s.frame)),
            Expect::Focused(want) => (s.focused == *want, format!("{}", s.focused)),
            Expect::Hidden(want) => (s.hidden == *want, format!("{}", s.hidden)),
        };
        if ok {
            Ok(())
        } else {
            Err(format!("expected {self:?}, found {actual}"))
        }
    }
}

/// One scenario step.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub enum Step {
    /// Perform a user action on a widget.
    Act {
        target: Locator,
        action: NativeAction,
    },
    /// Perform a window-level action.
    Window {
        window: WindowId,
        action: WindowAction,
    },
    /// Let `ms` milliseconds pass: headless targets advance their timer
    /// clock, native drivers pump the event loop for that long.
    Wait { ms: u64 },
    /// Assert a widget's state.
    Expect { target: Locator, expect: Expect },
    /// Assert that no widget matches.
    ExpectAbsent { target: Locator },
    /// Capture the whole tree under `name`. [`run`] returns the captures;
    /// tests compare them with golden files.
    Snapshot { name: String },
    /// Press a key in a window, routed as "Keyboard dispatch" in
    /// `docs/BACKEND_CONTRACT.md` describes: the focused widget first, then
    /// key equivalents, then button roles. Plain Tab and Shift-Tab move
    /// focus through the key-view loop instead.
    Key {
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
    },
    /// Update an input method's marked (provisional) text in an input.
    Compose { target: Locator, text: String },
    /// End the composition in an input, committing `text`.
    CommitComposition { target: Locator, text: String },
    /// Cancel the composition in an input: it reverts to its text from
    /// before the composition.
    CancelComposition { target: Locator },
    /// Move a window to a display with this backing scale factor.
    Scale { window: WindowId, scale: f32 },
    /// Change the system light/dark appearance.
    SystemAppearance(Appearance),
    /// Dismiss every open file panel, as the user pressing Cancel would.
    CancelFileDialogs,
    /// Capture the accessibility tree under `name` (see [`crate::a11y`]).
    /// A native target compares the platform tree with the headless one and
    /// fails on any difference.
    A11y { name: String },
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Step::Act { target, action } => write!(f, "{action:?} on {target}"),
            Step::Window { window, action } => write!(f, "{action:?} window {}", window.0),
            Step::Wait { ms } => write!(f, "wait {ms}ms"),
            Step::Expect { target, expect } => write!(f, "expect {target} {expect:?}"),
            Step::ExpectAbsent { target } => write!(f, "expect no {target}"),
            Step::Snapshot { name } => write!(f, "snapshot {name:?}"),
            Step::Key {
                window,
                key,
                modifiers,
            } => write!(f, "key {modifiers:?}+{key:?} in window {}", window.0),
            Step::Compose { target, text } => write!(f, "compose {text:?} in {target}"),
            Step::CommitComposition { target, text } => {
                write!(f, "commit composition {text:?} in {target}")
            }
            Step::CancelComposition { target } => write!(f, "cancel composition in {target}"),
            Step::Scale { window, scale } => write!(f, "scale window {} to {scale}", window.0),
            Step::SystemAppearance(appearance) => write!(f, "system appearance {appearance:?}"),
            Step::CancelFileDialogs => write!(f, "cancel file dialogs"),
            Step::A11y { name } => write!(f, "accessibility tree {name:?}"),
        }
    }
}

/// An app constructor plus a list of steps.
#[derive(Clone)]
pub struct Scenario {
    pub name: String,
    app: Rc<dyn Fn() -> App>,
    pub steps: Vec<Step>,
}

/// The first window an app creates.
pub const MAIN_WINDOW: WindowId = WindowId(1);

impl Scenario {
    pub fn new(name: impl Into<String>, app: impl Fn() -> App + 'static) -> Self {
        Scenario {
            name: name.into(),
            app: Rc::new(app),
            steps: Vec::new(),
        }
    }

    /// Build a fresh instance of the scenario's app.
    pub fn app(&self) -> App {
        (self.app)()
    }

    pub fn step(mut self, step: Step) -> Self {
        self.steps.push(step);
        self
    }

    pub fn act(self, target: impl Into<Locator>, action: NativeAction) -> Self {
        self.step(Step::Act {
            target: target.into(),
            action,
        })
    }

    pub fn click(self, target: impl Into<Locator>) -> Self {
        self.act(target, NativeAction::Click)
    }

    pub fn type_text(self, target: impl Into<Locator>, text: impl Into<String>) -> Self {
        self.act(target, NativeAction::SetText(text.into()))
    }

    pub fn submit(self, target: impl Into<Locator>) -> Self {
        self.act(target, NativeAction::Submit)
    }

    pub fn toggle(self, target: impl Into<Locator>) -> Self {
        self.act(target, NativeAction::Toggle)
    }

    pub fn set_value(self, target: impl Into<Locator>, value: f64) -> Self {
        self.act(target, NativeAction::SetValue(value))
    }

    /// Click a number input's up (`true`) or down (`false`) arrow.
    pub fn spin(self, target: impl Into<Locator>, up: bool) -> Self {
        self.act(target, NativeAction::Step(up))
    }

    pub fn select(self, target: impl Into<Locator>, index: usize) -> Self {
        self.act(target, NativeAction::Select(index))
    }

    pub fn hover(self, target: impl Into<Locator>, inside: bool) -> Self {
        self.act(target, NativeAction::Hover(inside))
    }

    /// Resize the main window's content area.
    pub fn resize(self, width: f32, height: f32) -> Self {
        self.step(Step::Window {
            window: MAIN_WINDOW,
            action: WindowAction::Resize { width, height },
        })
    }

    /// Click the main window's close button.
    pub fn request_close(self) -> Self {
        self.step(Step::Window {
            window: MAIN_WINDOW,
            action: WindowAction::RequestClose,
        })
    }

    pub fn wait(self, ms: u64) -> Self {
        self.step(Step::Wait { ms })
    }

    pub fn expect(self, target: impl Into<Locator>, expect: Expect) -> Self {
        self.step(Step::Expect {
            target: target.into(),
            expect,
        })
    }

    pub fn expect_text(self, target: impl Into<Locator>, text: impl Into<String>) -> Self {
        self.expect(target, Expect::Text(text.into()))
    }

    /// Assert that some widget shows exactly `text`.
    pub fn expect_shown(self, text: &str) -> Self {
        self.expect_text(text, text)
    }

    pub fn expect_absent(self, target: impl Into<Locator>) -> Self {
        self.step(Step::ExpectAbsent {
            target: target.into(),
        })
    }

    pub fn snapshot(self, name: impl Into<String>) -> Self {
        self.step(Step::Snapshot { name: name.into() })
    }

    /// Give a widget keyboard focus, as clicking into it would.
    pub fn focus(self, target: impl Into<Locator>) -> Self {
        self.act(target, NativeAction::Focus)
    }

    pub fn expect_focused(self, target: impl Into<Locator>, focused: bool) -> Self {
        self.expect(target, Expect::Focused(focused))
    }

    pub fn expect_hidden(self, target: impl Into<Locator>, hidden: bool) -> Self {
        self.expect(target, Expect::Hidden(hidden))
    }

    /// Press `key` with `modifiers` in the main window.
    pub fn key_with(self, key: Key, modifiers: Modifiers) -> Self {
        self.step(Step::Key {
            window: MAIN_WINDOW,
            key,
            modifiers,
        })
    }

    /// Press `key` with no modifiers in the main window.
    pub fn key(self, key: Key) -> Self {
        self.key_with(key, Modifiers::NONE)
    }

    pub fn compose(self, target: impl Into<Locator>, text: impl Into<String>) -> Self {
        self.step(Step::Compose {
            target: target.into(),
            text: text.into(),
        })
    }

    pub fn commit_composition(self, target: impl Into<Locator>, text: impl Into<String>) -> Self {
        self.step(Step::CommitComposition {
            target: target.into(),
            text: text.into(),
        })
    }

    pub fn cancel_composition(self, target: impl Into<Locator>) -> Self {
        self.step(Step::CancelComposition {
            target: target.into(),
        })
    }

    /// Move the main window to a display with this backing scale.
    pub fn scale(self, scale: f32) -> Self {
        self.step(Step::Scale {
            window: MAIN_WINDOW,
            scale,
        })
    }

    pub fn system_appearance(self, appearance: Appearance) -> Self {
        self.step(Step::SystemAppearance(appearance))
    }

    pub fn cancel_file_dialogs(self) -> Self {
        self.step(Step::CancelFileDialogs)
    }

    /// Capture (headless) or compare (native) the accessibility tree.
    pub fn a11y(self, name: impl Into<String>) -> Self {
        self.step(Step::A11y { name: name.into() })
    }
}

/// An interaction beyond [`NativeAction`] and [`WindowAction`], with its
/// widget resolved. [`Step`] has one variant per input; [`run`] resolves
/// the locator and hands the input to [`ScenarioTarget::input`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub enum Input {
    /// See [`Step::Key`].
    Key {
        window: WindowId,
        key: Key,
        modifiers: Modifiers,
    },
    Compose {
        id: WidgetId,
        text: String,
    },
    CommitComposition {
        id: WidgetId,
        text: String,
    },
    CancelComposition {
        id: WidgetId,
    },
    Scale {
        window: WindowId,
        scale: f32,
    },
    SystemAppearance(Appearance),
    CancelFileDialogs,
}

impl Input {
    /// A short name for messages: "key press", "IME composition", ...
    pub fn describe(&self) -> &'static str {
        match self {
            Input::Key { .. } => "key presses",
            Input::Compose { .. } | Input::CommitComposition { .. } => "IME composition",
            Input::CancelComposition { .. } => "IME composition",
            Input::Scale { .. } => "backing scale changes",
            Input::SystemAppearance(_) => "system appearance changes",
            Input::CancelFileDialogs => "dismissing file panels",
        }
    }
}

/// Refuse an action a user could not perform because the widget is
/// disabled. Native toolkits ignore input to a disabled control, so a
/// reference target that dispatched it anyway could reach states no real
/// user can. Only pointer movement still reaches a disabled widget.
pub(crate) fn refuse_if_disabled(
    id: WidgetId,
    enabled: bool,
    action: &NativeAction,
) -> Result<(), String> {
    if enabled || matches!(action, NativeAction::Hover(_)) {
        Ok(())
    } else {
        Err(format!("{id} is disabled, so a user cannot {action:?} it"))
    }
}

/// Something a scenario can run against.
pub trait ScenarioTarget {
    /// The windows and widgets as this target currently sees them.
    fn tree(&self) -> Tree;

    /// Perform a user action on a widget, and let the resulting events
    /// settle.
    fn perform(&mut self, id: WidgetId, action: &NativeAction) -> Result<(), String>;

    /// Perform a window-level action, and let the resulting events settle.
    fn window_action(&mut self, window: WindowId, action: &WindowAction) -> Result<(), String>;

    /// Let `ms` milliseconds pass (see [`Step::Wait`]).
    fn wait(&mut self, ms: u64);

    /// Perform an [`Input`], and let the resulting events settle. The
    /// default refuses: a target that cannot perform an input must fail the
    /// step, never skip it.
    fn input(&mut self, input: &Input) -> Result<(), String> {
        Err(format!("this target does not support {}", input.describe()))
    }

    /// The accessibility tree in the normalized text format of
    /// [`crate::a11y`]. A target that compares two trees (a native driver
    /// against its headless shadow) returns `Err` with the differences.
    fn a11y(&self) -> Result<String, String> {
        Err("this target cannot dump its accessibility tree".to_string())
    }

    /// Called once before the first step, with all of them. A target that
    /// cannot run some step safely refuses here, failing the scenario
    /// before it starts. The default accepts.
    fn preflight(&mut self, steps: &[Step]) -> Result<(), String> {
        let _ = steps;
        Ok(())
    }

    /// Called before each step with its index and description. The recorder
    /// uses it to label mutation batches.
    fn begin_step(&mut self, index: usize, description: &str) {
        let _ = (index, description);
    }
}

/// What a successful run produced.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Report {
    /// `(name, rendered tree)` for each [`Step::Snapshot`], in order.
    pub snapshots: Vec<(String, String)>,
    /// `(name, accessibility tree)` for each [`Step::A11y`], in order.
    pub a11y: Vec<(String, String)>,
}

/// A failed step, with the tree at the moment it failed.
#[derive(Clone, PartialEq, Debug)]
pub struct ScenarioError {
    pub scenario: String,
    /// Index of the failing step.
    pub step: usize,
    /// The failing step, as text.
    pub description: String,
    pub message: String,
    /// The rendered tree when the step failed.
    pub tree: String,
}

impl fmt::Display for ScenarioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "scenario {:?}, step {} ({}): {}\ntree:\n{}",
            self.scenario, self.step, self.description, self.message, self.tree
        )
    }
}

impl std::error::Error for ScenarioError {}

/// Run `scenario` against `target`, stopping at the first failing step.
///
/// The target must have been built from `scenario.app()`.
pub fn run(scenario: &Scenario, target: &mut dyn ScenarioTarget) -> Result<Report, ScenarioError> {
    let mut report = Report::default();
    target
        .preflight(&scenario.steps)
        .map_err(|message| ScenarioError {
            scenario: scenario.name.clone(),
            step: 0,
            description: "preflight".to_string(),
            message,
            tree: target.tree().render(),
        })?;
    for (index, step) in scenario.steps.iter().enumerate() {
        let description = step.to_string();
        target.begin_step(index, &description);
        let fail = |target: &dyn ScenarioTarget, message: String| ScenarioError {
            scenario: scenario.name.clone(),
            step: index,
            description: description.clone(),
            message,
            tree: target.tree().render(),
        };
        let outcome = match step {
            Step::Act {
                target: locator,
                action,
            } => locator
                .resolve(&target.tree())
                .and_then(|id| target.perform(id, action)),
            Step::Window { window, action } => target.window_action(*window, action),
            Step::Wait { ms } => {
                target.wait(*ms);
                Ok(())
            }
            Step::Expect {
                target: locator,
                expect,
            } => {
                let tree = target.tree();
                locator
                    .resolve(&tree)
                    .and_then(|id| expect.check_in(&tree, id))
            }
            Step::Key {
                window,
                key,
                modifiers,
            } => target.input(&Input::Key {
                window: *window,
                key: *key,
                modifiers: *modifiers,
            }),
            Step::Compose {
                target: locator,
                text,
            } => locator.resolve(&target.tree()).and_then(|id| {
                target.input(&Input::Compose {
                    id,
                    text: text.clone(),
                })
            }),
            Step::CommitComposition {
                target: locator,
                text,
            } => locator.resolve(&target.tree()).and_then(|id| {
                target.input(&Input::CommitComposition {
                    id,
                    text: text.clone(),
                })
            }),
            Step::CancelComposition { target: locator } => locator
                .resolve(&target.tree())
                .and_then(|id| target.input(&Input::CancelComposition { id })),
            Step::Scale { window, scale } => target.input(&Input::Scale {
                window: *window,
                scale: *scale,
            }),
            Step::SystemAppearance(appearance) => {
                target.input(&Input::SystemAppearance(*appearance))
            }
            Step::CancelFileDialogs => target.input(&Input::CancelFileDialogs),
            Step::A11y { name } => target.a11y().map(|dump| {
                report.a11y.push((name.clone(), dump));
            }),
            Step::ExpectAbsent { target: locator } => match locator.resolve(&target.tree()) {
                Ok(id) => Err(format!("{id} matches {locator}")),
                Err(_) => Ok(()),
            },
            Step::Snapshot { name } => {
                let tree = target.tree();
                match tree.windows.iter().find(|w| !w.verified) {
                    Some(w) => Err(format!(
                        "this target cannot read window {} back from the native window, \
                         so snapshot {name:?} cannot be verified",
                        w.id.0
                    )),
                    None => {
                        report.snapshots.push((name.clone(), tree.render()));
                        Ok(())
                    }
                }
            }
        };
        outcome.map_err(|message| fail(target, message))?;
        let problems = target.tree().problems;
        if !problems.is_empty() {
            return Err(fail(target, problems.join("\n")));
        }
    }
    Ok(report)
}
