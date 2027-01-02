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

use crate::a11y::{A11yNode, AttrValue};
use crate::tree::{frame, NodeInfo, Tree};
use aluminium_core::headless::FakeWidget;
use aluminium_core::inspect::{
    CellsSnapshot, FrameTime, NativeAction, PresentedFrame, TableRowSnapshot,
    TableSelectionSnapshot, WidgetSnapshot,
};
use aluminium_core::protocol::{StatusItemId, ToolbarItemId, SPLIT_DIVIDER_THICKNESS};
use aluminium_core::theme::ReturnKey;
use aluminium_core::{
    AccessibilityAction, App, Appearance, Environment, Key, Modifiers, PointerButton, Rect,
    WidgetId, WidgetKind, WindowId,
};
use std::fmt;
use std::path::PathBuf;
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
    /// The `index`-th widget of `kind`, counting in document order from 0. A
    /// control that is drawn on a surface counts as the kind it is drawn as
    /// (its accessibility role), as it does to a user; a drawn button, which
    /// has a title to be found by, counts as the surface. A surface that is
    /// only there to be looked at (a drawn field's box) is not counted.
    Nth(WidgetKind, usize),
    /// A widget id. Ids are allocated deterministically, so the same app
    /// has the same ids on every target.
    Id(WidgetId),
    /// The earliest widget, in document order, whose test identifier
    /// (`AccessibilityIdentifier`, set with `.test_id()`) equals this.
    TestId(String),
    /// The earliest widget, in document order, with this button role
    /// (`Prop::ButtonRole`): a dialog's default or cancel button. Not
    /// [`ButtonRole::Normal`](aluminium_core::ButtonRole::Normal), which
    /// every other button has.
    Role(aluminium_core::ButtonRole),
    /// The earliest widget, in document order, whose accessible name
    /// (`.a11y_label()`, `Prop::AccessibilityLabel`) equals this: a themed
    /// control or a list that shows no text of its own.
    Label(String),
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
                .filter(|n| n.shown_kind() == Some(*kind))
                .nth(*index),
            Locator::Id(id) => nodes.iter().find(|n| n.id == *id),
            // A test id names one thing on screen: a hidden copy (a
            // collapsed sidebar's rows, while its overlay shows them) only
            // answers when none is shown, as on a native backend, whose
            // hidden views are out of the accessibility tree.
            Locator::TestId(test_id) => {
                let mut hits = nodes
                    .iter()
                    .filter(|n| n.test_id.as_deref() == Some(test_id.as_str()));
                let first = hits.clone().next();
                hits.find(|n| !tree.effectively_hidden(n.id)).or(first)
            }
            Locator::Label(label) => nodes
                .iter()
                .find(|n| n.a11y_label.as_deref() == Some(label.as_str())),
            Locator::Role(role) => nodes
                .iter()
                .filter(|_| *role != aluminium_core::ButtonRole::Normal)
                .find(|n| n.button_role == *role),
        };
        hit.map(|n| n.id).ok_or_else(|| match self {
            // The divider that the core makes is a widget; a platform's own, which
            // has no keys, is none.
            Locator::TestId(id) if is_divider(id) => {
                crate::native::hooks::missing_hook_named("split_divider_keys")
            }
            _ => format!("no widget matches {self}"),
        })
    }

    /// The widget and the action that perform `action` on what this
    /// locator names, as a user would. A click goes where
    /// [`Locator::resolve_click`] says. A toggle on a themed checkbox or
    /// switch (a clickable surface, with its label in a label inside it)
    /// is a click on that surface: the locator may name the surface or its
    /// label. A choice in a themed drop-down goes to its surface likewise,
    /// and each target performs it as a press followed by choosing the item
    /// from the menu that opens; one in a themed radio group is a click on that
    /// option. The focus goes to the control, if the locator names its title.
    /// Any other action, and a toggle on a native checkbox or switch, goes to
    /// [`Locator::resolve`]'s widget unchanged.
    pub fn resolve_action(
        &self,
        tree: &Tree,
        action: &NativeAction,
    ) -> Result<(WidgetId, NativeAction), String> {
        match action {
            NativeAction::Click => Ok((self.resolve_click(tree)?, NativeAction::Click)),
            NativeAction::Toggle => {
                let id = self.resolve_click(tree)?;
                let surface = tree.node(id).is_some_and(|n| {
                    n.clickable
                        && n.state
                            .as_ref()
                            .is_some_and(|s| s.kind == WidgetKind::Surface)
                });
                Ok((
                    id,
                    if surface {
                        NativeAction::Click
                    } else {
                        NativeAction::Toggle
                    },
                ))
            }
            // A themed drop-down is found by its label too; the target
            // turns the choice into a press and a menu item.
            NativeAction::Select(index) => {
                let id = self.resolve_click(tree)?;
                if tree.drawn(id) == Some(WidgetKind::RadioGroup) {
                    let option = tree.radio_button(id, *index)?;
                    return Ok((option, NativeAction::Click));
                }
                Ok((id, action.clone()))
            }
            // The title of a drawn control cannot have the focus: it is the
            // control's.
            NativeAction::Focus => Ok((self.resolve_click(tree)?, NativeAction::Focus)),
            other => Ok((self.resolve(tree)?, other.clone())),
        }
    }

    /// [`Locator::resolve`] for a click: a static widget (a label or an
    /// image) inside a clickable surface resolves to the nearest clickable
    /// ancestor, which is where a user's click lands. A themed button is
    /// such a surface, with its title in a label inside it, so
    /// `click("OK")` reaches the button rather than its label.
    pub fn resolve_click(&self, tree: &Tree) -> Result<WidgetId, String> {
        let hit = self.resolve(tree)?;
        let is_static = |id: WidgetId| {
            tree.node(id)
                .and_then(|n| n.state.as_ref())
                .is_some_and(|s| matches!(s.kind, WidgetKind::Label | WidgetKind::Image))
        };
        if !is_static(hit) {
            return Ok(hit);
        }
        let mut node = tree.node(hit);
        while let Some(n) = node {
            if n.clickable {
                return Ok(n.id);
            }
            node = crate::tree::container_of(n.parent).and_then(|p| tree.node(p));
        }
        Ok(hit)
    }

    /// The widget whose state a user means by what this locator names: a
    /// drawn control by the title in it ([`resolve_click`](Self::resolve_click)),
    /// whose state is the control's, not the title's. Its text, its place and
    /// whether it shows are its own.
    fn resolve_state(&self, tree: &Tree, expect: &Expect) -> Result<WidgetId, String> {
        match expect {
            Expect::Text(_) | Expect::Frame(_) | Expect::Hidden(_) => self.resolve(tree),
            _ => self.resolve_click(tree),
        }
    }

    /// [`resolve_state`](Self::resolve_state) for a property that is read back.
    fn resolve_field(&self, tree: &Tree, field: Field) -> Result<WidgetId, String> {
        match field {
            Field::Tooltip | Field::ControlSize | Field::ButtonStyle => self.resolve_click(tree),
            _ => self.resolve(tree),
        }
    }

    /// The widget a secondary click on what this locator names asks for a
    /// context menu from: the widget itself if it has one
    /// (`Prop::ContextMenu`), else the nearest container that does (a
    /// list row's title is a label in the row), else the widget.
    pub fn resolve_context_menu(&self, tree: &Tree) -> Result<WidgetId, String> {
        let hit = self.resolve(tree)?;
        let mut node = tree.node(hit);
        while let Some(n) = node {
            if n.context_menu {
                return Ok(n.id);
            }
            node = crate::tree::container_of(n.parent).and_then(|p| tree.node(p));
        }
        Ok(hit)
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
            Locator::Role(role) => write!(f, "the {role:?} button"),
            Locator::Label(label) => write!(f, "accessible name {label:?}"),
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
        let state =
            state.ok_or_else(|| format!("expected {self:?}, but {id} has no native widget"))?;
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
    /// Arm the response to the next file panel: `None` cancels it,
    /// `Some(paths)` chooses those paths. Each step arms one response, used
    /// in order by the panels that open later. Arm before the action that
    /// opens the panel: some platforms run the panel modally inside that
    /// action, so no later step could answer it.
    RespondToNextFileDialog(Option<Vec<PathBuf>>),
    /// Read a property back that the tree does not carry, and require
    /// `value` (`None`: the property does not apply to the widget). A
    /// native target also requires the platform's value to equal the
    /// reference's.
    ExpectField {
        target: Locator,
        field: Field,
        value: Option<String>,
    },
    /// Capture the accessibility tree under `name` (see [`crate::a11y`]).
    /// A native target compares the platform tree with the headless one and
    /// fails on any difference.
    A11y { name: String },
    /// Capture a window for a visual snapshot (see [`crate::visual`]): its
    /// layout, and its pixels where the target can render. A target that
    /// cannot render records why instead; that is not a step failure, as
    /// visual results are compared (and reported) after the run.
    Capture { name: String, window: WindowId },
    /// Choose a menu bar item by its path (the menu's title, any submenu
    /// titles, then the item's title), as the user would with `window` key.
    /// The driver hook is WS-1D's `choose_menu_item(window, path)`.
    ChooseMenuItem { window: WindowId, path: Vec<String> },
    /// Arm the answer to the next context menu that opens: `Some(path)`
    /// chooses that item (submenu titles, then the item's title), `None`
    /// dismisses it. Used in order, like [`Step::RespondToNextFileDialog`];
    /// a menu opened with nothing armed is dismissed. WS-1D's
    /// `respond_to_next_context_menu`.
    RespondToNextContextMenu(Option<Vec<String>>),
    /// Leave the next context menu up, unanswered, so a capture shows it
    /// (a later armed answer closes it). A native driver cannot hold a
    /// context menu yet (`hold_next_context_menu`, a missing hook).
    HoldNextContextMenu,
    /// Ask for a widget's context menu with a secondary click at `(x, y)`
    /// relative to its frame. WS-1D's `secondary_click(id, x, y)`.
    SecondaryClick { target: Locator, x: f32, y: f32 },
    /// Set the located surface's accessible range as an assistive client
    /// does (`BackendTestDriver::adjust_accessibility`).
    AdjustAccessibility { target: Locator, value: f64 },
    /// Ask the located surface for `action` as an assistive client does
    /// (`BackendTestDriver::perform_accessibility`).
    PerformAccessibility {
        target: Locator,
        action: AccessibilityAction,
    },
    /// Arm the answer to the next alert that opens (the front alert of
    /// its window). Used in order; an alert opened with nothing armed is
    /// dismissed. WS-1D's `respond_to_next_alert`.
    RespondToNextAlert(AlertResponse),
    /// Press a pointer button at `(x, y)` in `window`'s content
    /// coordinates. WS-1D's `pointer_down(window, x, y, press)`.
    PointerDown {
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    },
    /// Move the pointer to `(x, y)` in `window`. WS-1D's
    /// `pointer_move(window, x, y, modifiers)`.
    PointerMove {
        window: WindowId,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    },
    /// Release a pointer button at `(x, y)` in `window`. WS-1D's
    /// `pointer_up(window, x, y, press)`.
    PointerUp {
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    },
    /// The system takes the pointer away (the window lost key status, a
    /// gesture began). WS-1D's `pointer_cancel(window)`.
    PointerCancel { window: WindowId },
    /// The platform's accessibility or display settings change. WS-1D's
    /// `simulate_environment`.
    SimulateEnvironment(Environment),
    /// Let work posted through a `UiHandle` from another thread run: the
    /// backend's waker fires and it delivers `Event::Wake`. A native target
    /// needs no driver hook for this, only a backend that installs a waker.
    Wake,
    /// Arm the answer to the next file panel with every path it returns
    /// (`None` cancels), reported as `Event::FileDialogFinished`. Shares
    /// one queue, in order, with [`Step::RespondToNextFileDialog`], whose
    /// answers are reported with the legacy single-path event. WS-1D's
    /// `respond_to_next_file_panel`.
    RespondToNextFilePanel(Option<Vec<PathBuf>>),
    /// Click the toolbar button titled `title` on `window`'s native
    /// toolbar. WS-1D's `click_toolbar_item`.
    ClickToolbarItem { window: WindowId, title: String },
    /// Type `text` into the toolbar search field whose placeholder is
    /// `title` (a search field has no title of its own), reported
    /// as `ToolbarSearchChanged`. The test kit's `type_in_toolbar_search`
    /// hook (the core trait has no method for it yet).
    TypeInToolbarSearch {
        window: WindowId,
        title: String,
        text: String,
    },
    /// Click the status item titled `title` with `button`. WS-1D's
    /// `click_status_item`.
    ClickStatusItem {
        title: String,
        button: PointerButton,
    },
    /// Drag divider `divider` of a split view to `position` along its axis,
    /// relative to the split view's frame. WS-1D's `drag_split_divider`.
    DragSplitDivider {
        target: Locator,
        divider: usize,
        position: f32,
    },
    /// The user reopens the app (clicks its Dock icon). WS-1D's
    /// `simulate_reopen`.
    SimulateReopen,
    /// The platform asks the app to quit. WS-1D's `simulate_quit_request`.
    SimulateQuitRequest,
    /// The page in a web view navigates to `url` (a link), which the app's
    /// policy decides. The test kit's `web_navigate` hook.
    WebNavigate { target: Locator, url: String },
    /// The page in a web view changes its title. The test kit's
    /// `web_set_page_title` hook.
    WebSetPageTitle { target: Locator, title: String },
    /// The page's script posts `message` to the host. The test kit's
    /// `web_post_from_page` hook.
    WebPostFromPage { target: Locator, message: String },
    /// From here on, `OpenUrl` is recorded instead of opening anything (a
    /// conformance run must never launch a browser). The test kit's
    /// `intercept_open_url` hook; put it before anything that opens a URL.
    InterceptOpenUrl,
    /// The text on the system clipboard, read back (WS-1D's
    /// `clipboard_text`).
    ExpectClipboard(Option<String>),
    /// The URLs the app opened since [`Step::InterceptOpenUrl`], in order.
    ExpectOpenedUrls(Vec<String>),
    /// Press and release the primary pointer button at the centre of the
    /// located widget, to a whole point (a display's pointer goes to no
    /// others), in its window's coordinates (where the target shows
    /// it, [`ScenarioTarget::window_frame`]). For what takes pointer events
    /// rather than clicks: a list row, located by its title, gets the press
    /// its label lets through.
    PointerClick { target: Locator },
    /// The located widget's window reports a top inset (its title bar, and
    /// toolbar) of at least `bar` points, and the widget's top edge clears
    /// it: content in a full-size-content window is not under the title
    /// bar. Both read back from the target
    /// ([`ScenarioTarget::window_insets`], [`ScenarioTarget::window_frame`]).
    ExpectClearsTitleBar { target: Locator, bar: f32 },
    /// A pointer aimed at the located widget's centre (where
    /// [`Step::PointerClick`] presses, [`ScenarioTarget::window_frame`])
    /// lands inside its window and inside every scroll view enclosing it:
    /// after a scroll, the pointer follows the content to where the
    /// platform shows it.
    ExpectPointerInView { target: Locator },
    /// Whether the located widget has been scrolled into view: the
    /// reference records the `ScrollToVisible` it was sent, a native
    /// driver reads whether the platform shows it within its scroll view
    /// ([`ScenarioTarget::scrolled_into_view`]).
    ExpectScrolledIntoView { target: Locator, shown: bool },
    /// The messages the app posted to the located web view's page, in
    /// order, as the page received them
    /// ([`ScenarioTarget::web_messages`]).
    ExpectWebMessages {
        target: Locator,
        messages: Vec<String>,
    },
    /// The located web view has reported `count` load failures in all
    /// ([`ScenarioTarget::web_failures`]). A real web engine reports a
    /// failure when its load gives up, so this waits for it.
    ExpectWebFailures { target: Locator, count: u32 },
    /// Click `target`, then wait for the web view `web` to have reported
    /// `count` load failures in all before the step ends (and its native
    /// tree is compared with the reference's): for a click that makes a
    /// real web engine fail later, as a reload of a failed address does.
    /// The step fails if it has not by then.
    ClickAwaitingWebFailures {
        target: Locator,
        web: Locator,
        count: u32,
    },
    /// `window` shows an alert titled `title` (an alert is not a widget,
    /// so [`Step::Expect`] cannot find it): give
    /// [`AlertResponse::Hold`] before the step that opens it
    /// ([`ScenarioTarget::alert_titles`]).
    ExpectAlert { window: WindowId, title: String },
    /// `window` shows a context menu with exactly these top-level items
    /// (a submenu as its title followed by ` ▸`, separators left out): a
    /// menu is not a widget, so give [`Step::HoldNextContextMenu`] before
    /// the step that opens it ([`ScenarioTarget::context_menu_items`]).
    ExpectContextMenu {
        window: WindowId,
        items: Vec<String>,
    },
    /// Some widget that is not hidden (by itself or a hidden ancestor)
    /// shows exactly this text ([`Scenario::expect_shown`]): a hidden
    /// label with the text, such as a list's unused empty slot, does not
    /// count.
    ExpectShown(String),
    /// Expect widgets showing exactly this text to exist, and every one of
    /// them to be hidden (its own state, or an ancestor's): a collapsed
    /// sidebar, say, whose rows stay mounted.
    ExpectHiddenText(String),
    /// Expect a visible widget showing exactly this text in the window a
    /// [`Step::Capture`] of this scenario would take
    /// ([`Scenario::capture_newest_window`]).
    ExpectCaptured(String),
    /// Expect the window a [`Step::Capture`] of this scenario would take to
    /// have a content size of at most this. Not exactly: a platform does not
    /// make a window narrower than its content, which its font decides.
    ExpectCapturedAtMost { width: f32, height: f32 },
    /// Scroll the located table as the user would until row `top` is at
    /// its top edge ([`ScenarioTarget::scroll_table`], `WAVE6.md` §2.6).
    ScrollTable { target: Locator, top: u32 },
    /// The rows the located table holds, in index order, as `(index,
    /// title)`: what it was given and has not released
    /// ([`ScenarioTarget::table_rows`]).
    ExpectTableRows {
        target: Locator,
        rows: Vec<(u32, String)>,
    },
    /// The located table's selection, as `(first, count)` index ranges,
    /// and its lead row ([`ScenarioTarget::table_selection`]).
    ExpectTableSelection {
        target: Locator,
        ranges: Vec<(u32, u32)>,
        lead: Option<u32>,
    },
    /// The newest frame the located table drew since the last frame step:
    /// each visible row's title, top to bottom, `None` for a placeholder
    /// ([`ScenarioTarget::presented`]). Reads, so takes, the frames.
    ExpectLastFrame {
        target: Locator,
        rows: Vec<Option<String>>,
    },
    /// No frame the located table drew since the last frame step showed a
    /// placeholder, where §2.1 guarantees none (a first mount, a fling
    /// through held rows). Reads, so takes, the frames.
    ExpectNoPlaceholder { target: Locator },
    /// The text of each visible line of the located cell grid, top to
    /// bottom, blanks as spaces ([`ScenarioTarget::cells`]).
    ExpectCellRows { target: Locator, rows: Vec<String> },
    /// The located cell grid's text as assistive technology reads it
    /// ([`ScenarioTarget::cell_text`]).
    ExpectCellText { target: Locator, text: String },
    /// Some visible line of the located cell grid, without its trailing
    /// blanks, is `line` ([`ScenarioTarget::cells`]): for a scene, which
    /// names one line rather than the whole screen.
    ExpectCellLine { target: Locator, line: String },
    /// Click the row of the located list whose key is `key`, with
    /// `modifiers`: a logical-row operation (`WAVE6.md` §3.9) that runs on
    /// the composed `List` and on a native table alike. A row's key is its
    /// test identifier ([`crate::logical_rows`]).
    ClickRow {
        list: Locator,
        key: String,
        modifiers: Modifiers,
    },
    /// The state of the located list's row `key` ([`crate::logical_rows`]).
    ExpectRowState {
        list: Locator,
        key: String,
        state: crate::logical_rows::RowState,
    },
    /// The keys of the located list's rows in view, top to bottom
    /// ([`crate::logical_rows`]).
    ExpectRowsInView { list: Locator, keys: Vec<String> },
    /// The located list's first rows in view are `keys`, in order; more
    /// may follow, as many as the platform's row height lets fit.
    ExpectTopRowsInView { list: Locator, keys: Vec<String> },
    /// The located table is scrolled to its end: the last of its rows, which
    /// `keys` has in order, are in view down to the very last, and as many
    /// of them as the height of its rows lets fit, which each platform has
    /// of its own.
    ExpectEndRowsInView { list: Locator, keys: Vec<String> },
    /// The located text, by what Return does on this platform
    /// ([`ScenarioTarget::return_key`]): `default_button` where it goes to
    /// the default button, `focused_control` where a focused button takes it.
    ExpectTextByReturnKey {
        target: Locator,
        default_button: String,
        focused_control: String,
    },
    /// Ask for the context menu of the located list's row `key`, as a
    /// secondary click on it: a logical-row operation, on the composed
    /// `List` and on a native table alike.
    ContextClickRow { list: Locator, key: String },
    /// Press the located list's row `key` as assistive technology does,
    /// through the platform's accessibility API: a logical-row operation.
    PressRow { list: Locator, key: String },
    /// `window` shows no context menu (give
    /// [`Step::HoldNextContextMenu`] before the step that would open one).
    ExpectNoContextMenu { window: WindowId },
}

/// A pointer press: WS-1D's `inspect::PointerPress`, mirrored until that
/// lands in the core.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PointerPress {
    pub button: PointerButton,
    pub modifiers: Modifiers,
    /// 1 for a single press, 2 for the second press of a double click.
    pub click_count: u32,
}

impl PointerPress {
    /// A single press of `button` with no modifiers.
    pub fn new(button: PointerButton) -> Self {
        PointerPress {
            button,
            modifiers: Modifiers::NONE,
            click_count: 1,
        }
    }

    pub fn modifiers(mut self, modifiers: Modifiers) -> Self {
        self.modifiers = modifiers;
        self
    }

    pub fn click_count(mut self, click_count: u32) -> Self {
        self.click_count = click_count;
        self
    }
}

/// How to answer an alert: WS-1D's `inspect::AlertResponse`, mirrored.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum AlertResponse {
    /// Click the button at this index into the alert's buttons as sent.
    Button(usize),
    /// Press this key in the alert: Return answers with the
    /// `Default`-role button and Escape with the `Cancel`-role one; with
    /// no such button the alert closes without one.
    Key(aluminium_core::Key),
    /// Close the alert without a button.
    Dismiss,
    /// Leave the alert up, unanswered, as a user who has not answered yet:
    /// it stays on screen for [`Step::ExpectAlert`] and captures, until a
    /// later armed answer completes it. Natively, AppKit holds a sheet
    /// (`MacosTestDriver::hold_next_alert`), GTK its dialog, and Win32 its
    /// task dialog (`Win32TestDriver::hold_next_alert`).
    Hold,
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
            Step::RespondToNextFileDialog(None) => write!(f, "cancel the next file dialog"),
            Step::RespondToNextFileDialog(Some(paths)) => {
                write!(f, "choose {paths:?} in the next file dialog")
            }
            Step::ExpectField {
                target,
                field,
                value,
            } => write!(f, "expect {target} {field} {value:?}"),
            Step::A11y { name } => write!(f, "accessibility tree {name:?}"),
            Step::Capture { name, window } => write!(f, "capture {name:?} of window {}", window.0),
            Step::ChooseMenuItem { window, path } => {
                write!(f, "choose menu item {path:?} in window {}", window.0)
            }
            Step::RespondToNextContextMenu(None) => write!(f, "dismiss the next context menu"),
            Step::HoldNextContextMenu => write!(f, "hold the next context menu open"),
            Step::RespondToNextContextMenu(Some(path)) => {
                write!(f, "choose {path:?} in the next context menu")
            }
            Step::SecondaryClick { target, x, y } => {
                write!(f, "secondary click on {target} at ({x}, {y})")
            }
            Step::AdjustAccessibility { target, value } => {
                write!(f, "set {target} to {value} as an assistive client")
            }
            Step::PerformAccessibility { target, action } => {
                write!(f, "ask {target} for {action:?} as an assistive client")
            }
            Step::RespondToNextAlert(response) => write!(f, "answer the next alert {response:?}"),
            Step::PointerDown {
                window,
                x,
                y,
                press,
            } => write!(
                f,
                "pointer down {:?} x{} at ({x}, {y}) in window {}",
                press.button, press.click_count, window.0
            ),
            Step::PointerMove { window, x, y, .. } => {
                write!(f, "pointer move to ({x}, {y}) in window {}", window.0)
            }
            Step::PointerUp {
                window,
                x,
                y,
                press,
            } => write!(
                f,
                "pointer up {:?} at ({x}, {y}) in window {}",
                press.button, window.0
            ),
            Step::PointerCancel { window } => write!(f, "pointer cancel in window {}", window.0),
            Step::SimulateEnvironment(environment) => write!(f, "environment {environment:?}"),
            Step::Wake => write!(f, "wake"),
            Step::RespondToNextFilePanel(None) => write!(f, "cancel the next file panel"),
            Step::RespondToNextFilePanel(Some(paths)) => {
                write!(f, "choose {paths:?} in the next file panel")
            }
            Step::ClickToolbarItem { window, title } => {
                write!(f, "click toolbar item {title:?} in window {}", window.0)
            }
            Step::TypeInToolbarSearch {
                window,
                title,
                text,
            } => write!(
                f,
                "type {text:?} in toolbar search {title:?} in window {}",
                window.0
            ),
            Step::ClickStatusItem { title, button } => {
                write!(f, "click status item {title:?} with {button:?}")
            }
            Step::DragSplitDivider {
                target,
                divider,
                position,
            } => write!(f, "drag divider {divider} of {target} to {position}"),
            Step::SimulateReopen => write!(f, "reopen the app"),
            Step::SimulateQuitRequest => write!(f, "the platform asks the app to quit"),
            Step::WebNavigate { target, url } => write!(f, "page in {target} navigates to {url:?}"),
            Step::WebSetPageTitle { target, title } => {
                write!(f, "page in {target} sets its title to {title:?}")
            }
            Step::WebPostFromPage { target, message } => {
                write!(f, "page in {target} posts {message:?}")
            }
            Step::InterceptOpenUrl => write!(f, "intercept opened URLs"),
            Step::ExpectClipboard(text) => write!(f, "expect the clipboard to hold {text:?}"),
            Step::ExpectOpenedUrls(urls) => write!(f, "expect opened URLs {urls:?}"),
            Step::PointerClick { target } => write!(f, "pointer click at the centre of {target}"),
            Step::ExpectClearsTitleBar { target, bar } => {
                write!(f, "expect {target} below a title bar of at least {bar}pt")
            }
            Step::ExpectPointerInView { target } => {
                write!(f, "expect a pointer aimed at {target} to land in view")
            }
            Step::ExpectScrolledIntoView { target, shown } => {
                write!(f, "expect {target} scrolled into view {shown}")
            }
            Step::ExpectWebMessages { target, messages } => {
                write!(f, "expect {target}'s page to have received {messages:?}")
            }
            Step::ExpectWebFailures { target, count } => {
                write!(f, "expect {target} to have reported {count} load failures")
            }
            Step::ClickAwaitingWebFailures { target, web, count } => {
                write!(
                    f,
                    "click {target}, then await {count} load failures of {web}"
                )
            }
            Step::ExpectAlert { window, title } => {
                write!(f, "expect an alert {title:?} in window {}", window.0)
            }
            Step::ExpectContextMenu { window, items } => {
                write!(f, "expect a context menu {items:?} in window {}", window.0)
            }
            // As `expect_text(text, text)` printed it, which the example
            // goldens record.
            Step::ExpectShown(text) => {
                write!(f, "expect {text:?} {:?}", Expect::Text(text.clone()))
            }
            Step::ExpectHiddenText(text) => write!(f, "expect {text:?} hidden"),
            Step::ExpectCaptured(text) => write!(f, "expect {text:?} in the captured window"),
            Step::ExpectCapturedAtMost { width, height } => {
                write!(
                    f,
                    "expect the captured window to be at most {width}x{height}"
                )
            }
            Step::ScrollTable { target, top } => {
                write!(f, "scroll table {target} to row {top}")
            }
            Step::ExpectTableRows { target, rows } => {
                write!(f, "expect table {target} to hold {rows:?}")
            }
            Step::ExpectTableSelection {
                target,
                ranges,
                lead,
            } => write!(
                f,
                "expect table {target} to have selected {ranges:?} with lead {lead:?}"
            ),
            Step::ExpectLastFrame { target, rows } => {
                write!(f, "expect table {target}'s last frame to show {rows:?}")
            }
            Step::ExpectNoPlaceholder { target } => {
                write!(f, "expect no frame of table {target} to show a placeholder")
            }
            Step::ExpectCellRows { target, rows } => {
                write!(f, "expect cell grid {target} to show {rows:?}")
            }
            Step::ExpectCellText { target, text } => {
                write!(f, "expect cell grid {target} to read {text:?}")
            }
            Step::ExpectCellLine { target, line } => {
                write!(f, "expect cell grid {target} to show the line {line:?}")
            }
            Step::ClickRow {
                list,
                key,
                modifiers,
            } => write!(f, "click row {key:?} of {list} with {modifiers:?}"),
            Step::ExpectRowState { list, key, state } => {
                write!(f, "expect row {key:?} of {list} to be {state:?}")
            }
            Step::ExpectRowsInView { list, keys } => {
                write!(f, "expect {list} to show rows {keys:?}")
            }
            Step::ExpectTopRowsInView { list, keys } => {
                write!(f, "expect {list} to show rows {keys:?} first")
            }
            Step::ExpectEndRowsInView { list, keys } => {
                write!(f, "expect {list} at the end of rows {keys:?}")
            }
            Step::ExpectTextByReturnKey {
                target,
                default_button,
                focused_control,
            } => write!(
                f,
                "expect {target} text {default_button:?} if Return is the default button's, \
                 {focused_control:?} if it is the focused control's"
            ),
            Step::ContextClickRow { list, key } => {
                write!(f, "ask for the context menu of row {key:?} of {list}")
            }
            Step::PressRow { list, key } => {
                write!(f, "assistive press of row {key:?} of {list}")
            }
            Step::ExpectNoContextMenu { window } => {
                write!(f, "expect no context menu in window {}", window.0)
            }
        }
    }
}

/// An app constructor plus a list of steps.
#[derive(Clone)]
pub struct Scenario {
    pub name: String,
    app: Rc<dyn Fn() -> App>,
    pub steps: Vec<Step>,
    /// The capabilities the reference targets declare for this scenario
    /// (see [`Scenario::reference_capabilities`]).
    capabilities: Option<aluminium_core::Capabilities>,
    /// Whether the windows it captures come to rest.
    motion: Motion,
    newest_window: bool,
    ends_pressed: bool,
}

/// Whether a window a scenario captures comes to rest
/// ([`ScenarioTarget::capture`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Motion {
    /// It does: one that keeps changing cannot be captured, which is a
    /// failure.
    #[default]
    ComesToRest,
    /// It shows something that never stops (a spinner) and is captured in
    /// motion ([`Scenario::continuous_motion`]).
    Continuous,
}

/// The first window an app creates.
pub const MAIN_WINDOW: WindowId = WindowId(1);

impl Scenario {
    pub fn new(name: impl Into<String>, app: impl Fn() -> App + 'static) -> Self {
        Scenario {
            name: name.into(),
            app: Rc::new(app),
            steps: Vec::new(),
            capabilities: None,
            motion: Motion::ComesToRest,
            newest_window: false,
            ends_pressed: false,
        }
    }

    /// Declare that the windows this scenario captures show something that
    /// never stops moving, so a capture does not need them at rest
    /// ([`Motion::Continuous`]).
    pub fn continuous_motion(mut self) -> Self {
        self.motion = Motion::Continuous;
        self
    }

    /// Declare that [`capture`](Self::capture) takes the window opened last
    /// of those still open, rather than the main window: a Settings window,
    /// say, which is one on macOS and Windows and a dialog in the main
    /// window under GNOME.
    pub fn capture_newest_window(mut self) -> Self {
        self.newest_window = true;
        self
    }

    /// Declare that this scenario means to end with a button still down: one
    /// that captures something while it is pressed. Any other that does
    /// fails, as the next one on the same display would find the button down.
    pub fn ends_pressed(mut self) -> Self {
        self.ends_pressed = true;
        self
    }

    /// The step that pressed a button which no later one lets go, and the
    /// button. The system taking the pointer away lets go of none.
    fn left_pressed(&self) -> Option<(usize, aluminium_core::PointerButton)> {
        let mut down = Vec::new();
        for (index, step) in self.steps.iter().enumerate() {
            match step {
                Step::PointerDown { press, .. } => down.push((index, press.button)),
                Step::PointerUp { press, .. } => down.retain(|(_, b)| *b != press.button),
                _ => {}
            }
        }
        down.first().copied().filter(|_| !self.ends_pressed)
    }

    /// Declare more than the headless capabilities on the reference
    /// targets ([`HeadlessTarget::for_scenario`](crate::HeadlessTarget::for_scenario),
    /// [`RecordingTarget::for_scenario`](crate::RecordingTarget::for_scenario)),
    /// for a feature the core only sends to a backend that claims it (a
    /// native icon, a surface role). A native target ignores this: its
    /// shadow declares what the backend declares, so both sides take the
    /// same path.
    pub fn with_capabilities(
        mut self,
        change: impl FnOnce(&mut aluminium_core::Capabilities),
    ) -> Self {
        let mut caps = self.reference_capabilities();
        change(&mut caps);
        self.capabilities = Some(caps);
        self
    }

    /// The capabilities the reference targets declare: the headless ones,
    /// unless [`Scenario::with_capabilities`] changed them.
    pub fn reference_capabilities(&self) -> aluminium_core::Capabilities {
        self.capabilities
            .unwrap_or_else(aluminium_core::headless::headless_capabilities)
    }

    /// Whether a backend that has `capabilities` is the one the scenario is
    /// about: an error where it changed them
    /// ([`Scenario::with_capabilities`]) and the change is not in effect.
    /// For runs that are about one backend (a visual scene): the scenario
    /// would pass there and show something else.
    pub fn check_capabilities(
        &self,
        capabilities: Option<aluminium_core::Capabilities>,
    ) -> Result<(), String> {
        if self.capabilities.is_none() || self.capabilities == capabilities {
            return Ok(());
        }
        Err(format!(
            "{} changes the backend's capabilities, and this run does not have the change: \
             it would show another picture than its own",
            self.name
        ))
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

    /// Click `target` and wait for `web` to have reported `count` load
    /// failures ([`Step::ClickAwaitingWebFailures`]).
    pub fn click_awaiting_web_failures(
        self,
        target: impl Into<Locator>,
        web: impl Into<Locator>,
        count: u32,
    ) -> Self {
        self.step(Step::ClickAwaitingWebFailures {
            target: target.into(),
            web: web.into(),
            count,
        })
    }

    pub fn type_text(self, target: impl Into<Locator>, text: impl Into<String>) -> Self {
        self.act(target, NativeAction::SetText(text.into()))
    }

    /// Choose `date` in a date picker, native or drawn: a drawn one is asked
    /// for a day of the month it shows, and is named by its test id.
    pub fn choose_date(
        self,
        target: impl Into<Locator>,
        date: aluminium_core::protocol::Date,
    ) -> Self {
        let midnight = aluminium_core::protocol::DateTime::UNIX_EPOCH.time;
        let at = aluminium_core::protocol::DateTime::new(date, midnight);
        self.act(target, NativeAction::SetDate(at))
    }

    /// Choose `color` in a colour picker's panel, native or drawn, and have
    /// done with it. A drawn one is named by its test id.
    pub fn choose_color(self, target: impl Into<Locator>, color: aluminium_core::Rgba) -> Self {
        let committed = true;
        self.act(target, NativeAction::SetColor { color, committed })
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

    /// Click a number input's up (`true`) or down (`false`) arrow, or move a
    /// slider one step, as its keys and assistive technology do.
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

    /// Whether a step has an input method compose.
    pub fn composes(&self) -> bool {
        let composes = |step: &Step| matches!(step, Step::Compose { .. });
        self.steps.iter().any(composes)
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
    /// Expect some visible widget to show exactly `text`
    /// ([`Step::ExpectShown`]).
    pub fn expect_shown(self, text: &str) -> Self {
        self.step(Step::ExpectShown(text.to_string()))
    }

    /// [`Step::ExpectHiddenText`].
    pub fn expect_hidden_text(self, text: &str) -> Self {
        self.step(Step::ExpectHiddenText(text.to_string()))
    }

    /// [`Step::ExpectCaptured`].
    pub fn expect_captured(self, text: &str) -> Self {
        self.step(Step::ExpectCaptured(text.to_string()))
    }

    /// [`Step::ExpectCapturedAtMost`].
    pub fn expect_captured_at_most(self, width: f32, height: f32) -> Self {
        self.step(Step::ExpectCapturedAtMost { width, height })
    }

    /// The window a capture of `window` takes: that one, or the one opened
    /// last and still open ([`capture_newest_window`](Self::capture_newest_window)).
    fn captured_window(&self, tree: &Tree, window: WindowId) -> WindowId {
        let newest = tree.windows.iter().filter(|w| w.open).map(|w| w.id).max();
        newest.filter(|_| self.newest_window).unwrap_or(window)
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

    /// Cancel the next file panel (see [`Step::RespondToNextFileDialog`]).
    pub fn cancel_next_file_dialog(self) -> Self {
        self.step(Step::RespondToNextFileDialog(None))
    }

    /// Choose `paths` in the next file panel.
    pub fn choose_in_next_file_dialog(self, paths: Vec<PathBuf>) -> Self {
        self.step(Step::RespondToNextFileDialog(Some(paths)))
    }

    /// Require `field` of `target` to read back as `value` (see
    /// [`Step::ExpectField`]).
    pub fn expect_field(
        self,
        target: impl Into<Locator>,
        field: Field,
        value: Option<&str>,
    ) -> Self {
        self.step(Step::ExpectField {
            target: target.into(),
            field,
            value: value.map(str::to_string),
        })
    }

    /// Capture (headless) or compare (native) the accessibility tree.
    pub fn a11y(self, name: impl Into<String>) -> Self {
        self.step(Step::A11y { name: name.into() })
    }

    /// Capture the main window for a visual snapshot named `name`.
    pub fn capture(self, name: impl Into<String>) -> Self {
        self.step(Step::Capture {
            name: name.into(),
            window: MAIN_WINDOW,
        })
    }

    /// Choose a menu bar item with the main window key (see
    /// [`Step::ChooseMenuItem`]).
    pub fn choose_menu_item(self, path: &[&str]) -> Self {
        self.step(Step::ChooseMenuItem {
            window: MAIN_WINDOW,
            path: path.iter().map(|s| s.to_string()).collect(),
        })
    }

    /// Arm the next context menu's answer (see
    /// [`Step::RespondToNextContextMenu`]).
    pub fn respond_to_next_context_menu(self, path: Option<&[&str]>) -> Self {
        self.step(Step::RespondToNextContextMenu(
            path.map(|p| p.iter().map(|s| s.to_string()).collect()),
        ))
    }

    /// Secondary-click `target` at `(x, y)` relative to its frame.
    pub fn secondary_click(self, target: impl Into<Locator>, x: f32, y: f32) -> Self {
        self.step(Step::SecondaryClick {
            target: target.into(),
            x,
            y,
        })
    }

    /// Set `target`'s accessible range as an assistive client does (see
    /// [`Step::AdjustAccessibility`]).
    pub fn adjust_accessibility(self, target: impl Into<Locator>, value: f64) -> Self {
        self.step(Step::AdjustAccessibility {
            target: target.into(),
            value,
        })
    }

    /// Ask `target` for `action` as an assistive client does (see
    /// [`Step::PerformAccessibility`]).
    pub fn perform_accessibility(
        self,
        target: impl Into<Locator>,
        action: AccessibilityAction,
    ) -> Self {
        self.step(Step::PerformAccessibility {
            target: target.into(),
            action,
        })
    }

    /// Arm the next alert's answer (see [`Step::RespondToNextAlert`]).
    pub fn respond_to_next_alert(self, response: AlertResponse) -> Self {
        self.step(Step::RespondToNextAlert(response))
    }

    /// Press at `(x, y)` in the main window.
    pub fn pointer_down(self, x: f32, y: f32, press: PointerPress) -> Self {
        self.step(Step::PointerDown {
            window: MAIN_WINDOW,
            x,
            y,
            press,
        })
    }

    /// Move the pointer to `(x, y)` in the main window, with no modifiers.
    pub fn pointer_move(self, x: f32, y: f32) -> Self {
        self.step(Step::PointerMove {
            window: MAIN_WINDOW,
            x,
            y,
            modifiers: Modifiers::NONE,
        })
    }

    /// Release at `(x, y)` in the main window.
    pub fn pointer_up(self, x: f32, y: f32, press: PointerPress) -> Self {
        self.step(Step::PointerUp {
            window: MAIN_WINDOW,
            x,
            y,
            press,
        })
    }

    /// The system takes the pointer away from the main window.
    pub fn pointer_cancel(self) -> Self {
        self.step(Step::PointerCancel {
            window: MAIN_WINDOW,
        })
    }

    pub fn simulate_environment(self, environment: Environment) -> Self {
        self.step(Step::SimulateEnvironment(environment))
    }

    /// Let work posted from another thread run (see [`Step::Wake`]).
    pub fn wake(self) -> Self {
        self.step(Step::Wake)
    }

    /// Arm the next file panel's answer with every path (see
    /// [`Step::RespondToNextFilePanel`]).
    pub fn click_toolbar_item(self, title: &str) -> Self {
        self.step(Step::ClickToolbarItem {
            window: MAIN_WINDOW,
            title: title.to_string(),
        })
    }

    pub fn type_in_toolbar_search(self, title: &str, text: &str) -> Self {
        self.step(Step::TypeInToolbarSearch {
            window: MAIN_WINDOW,
            title: title.to_string(),
            text: text.to_string(),
        })
    }

    pub fn click_status_item(self, title: &str, button: PointerButton) -> Self {
        self.step(Step::ClickStatusItem {
            title: title.to_string(),
            button,
        })
    }

    pub fn drag_split_divider(
        self,
        target: impl Into<Locator>,
        divider: usize,
        position: f32,
    ) -> Self {
        self.step(Step::DragSplitDivider {
            target: target.into(),
            divider,
            position,
        })
    }

    pub fn simulate_reopen(self) -> Self {
        self.step(Step::SimulateReopen)
    }

    pub fn simulate_quit_request(self) -> Self {
        self.step(Step::SimulateQuitRequest)
    }

    pub fn web_navigate(self, target: impl Into<Locator>, url: &str) -> Self {
        self.step(Step::WebNavigate {
            target: target.into(),
            url: url.to_string(),
        })
    }

    pub fn web_set_page_title(self, target: impl Into<Locator>, title: &str) -> Self {
        self.step(Step::WebSetPageTitle {
            target: target.into(),
            title: title.to_string(),
        })
    }

    pub fn web_post_from_page(self, target: impl Into<Locator>, message: &str) -> Self {
        self.step(Step::WebPostFromPage {
            target: target.into(),
            message: message.to_string(),
        })
    }

    pub fn intercept_open_url(self) -> Self {
        self.step(Step::InterceptOpenUrl)
    }

    /// Scroll a table until row `top` is at its top ([`Step::ScrollTable`]).
    pub fn scroll_table(self, target: impl Into<Locator>, top: u32) -> Self {
        self.step(Step::ScrollTable {
            target: target.into(),
            top,
        })
    }

    /// Expect a table to hold these `(index, title)` rows
    /// ([`Step::ExpectTableRows`]).
    pub fn expect_table_rows(self, target: impl Into<Locator>, rows: &[(u32, &str)]) -> Self {
        self.step(Step::ExpectTableRows {
            target: target.into(),
            rows: rows.iter().map(|(i, t)| (*i, t.to_string())).collect(),
        })
    }

    /// Expect a table's selection ([`Step::ExpectTableSelection`]).
    pub fn expect_table_selection(
        self,
        target: impl Into<Locator>,
        ranges: &[(u32, u32)],
        lead: Option<u32>,
    ) -> Self {
        self.step(Step::ExpectTableSelection {
            target: target.into(),
            ranges: ranges.to_vec(),
            lead,
        })
    }

    /// Expect the newest frame of a table to show these rows, `None` for a
    /// placeholder ([`Step::ExpectLastFrame`]).
    pub fn expect_last_frame(self, target: impl Into<Locator>, rows: &[Option<&str>]) -> Self {
        self.step(Step::ExpectLastFrame {
            target: target.into(),
            rows: rows.iter().map(|r| r.map(str::to_string)).collect(),
        })
    }

    /// Expect no placeholder in a table's frames
    /// ([`Step::ExpectNoPlaceholder`]).
    pub fn expect_no_placeholder(self, target: impl Into<Locator>) -> Self {
        self.step(Step::ExpectNoPlaceholder {
            target: target.into(),
        })
    }

    /// Expect a cell grid's visible lines ([`Step::ExpectCellRows`]).
    pub fn expect_cell_rows(self, target: impl Into<Locator>, rows: &[&str]) -> Self {
        self.step(Step::ExpectCellRows {
            target: target.into(),
            rows: rows.iter().map(|r| r.to_string()).collect(),
        })
    }

    /// Expect a cell grid's accessible text ([`Step::ExpectCellText`]).
    pub fn expect_cell_text(self, target: impl Into<Locator>, text: &str) -> Self {
        self.step(Step::ExpectCellText {
            target: target.into(),
            text: text.to_string(),
        })
    }

    /// Expect one of a cell grid's visible lines ([`Step::ExpectCellLine`]).
    pub fn expect_cell_line(self, target: impl Into<Locator>, line: &str) -> Self {
        self.step(Step::ExpectCellLine {
            target: target.into(),
            line: line.to_string(),
        })
    }

    /// Click a list's row by key ([`Step::ClickRow`]).
    pub fn click_row(self, list: impl Into<Locator>, key: &str, modifiers: Modifiers) -> Self {
        self.step(Step::ClickRow {
            list: list.into(),
            key: key.to_string(),
            modifiers,
        })
    }

    /// Press a list's row by key as assistive technology does
    /// ([`Step::PressRow`]).
    pub fn press_row(self, list: impl Into<Locator>, key: &str) -> Self {
        let (list, key) = (list.into(), key.to_string());
        self.step(Step::PressRow { list, key })
    }

    /// Expect a list row's state ([`Step::ExpectRowState`]).
    pub fn expect_row_state(
        self,
        list: impl Into<Locator>,
        key: &str,
        state: crate::logical_rows::RowState,
    ) -> Self {
        self.step(Step::ExpectRowState {
            list: list.into(),
            key: key.to_string(),
            state,
        })
    }

    /// Expect a list's rows in view ([`Step::ExpectRowsInView`]).
    pub fn expect_rows_in_view(self, list: impl Into<Locator>, keys: &[&str]) -> Self {
        self.step(Step::ExpectRowsInView {
            list: list.into(),
            keys: keys.iter().map(|k| k.to_string()).collect(),
        })
    }

    /// Expect a list's first rows in view ([`Step::ExpectTopRowsInView`]).
    pub fn expect_top_rows_in_view(self, list: impl Into<Locator>, keys: &[&str]) -> Self {
        self.step(Step::ExpectTopRowsInView {
            list: list.into(),
            keys: keys.iter().map(|k| k.to_string()).collect(),
        })
    }

    /// Expect a table to be scrolled to the end of its rows, which are
    /// `keys` ([`Step::ExpectEndRowsInView`]).
    pub fn expect_end_rows_in_view(self, list: impl Into<Locator>, keys: &[&str]) -> Self {
        self.step(Step::ExpectEndRowsInView {
            list: list.into(),
            keys: keys.iter().map(|k| k.to_string()).collect(),
        })
    }

    /// Expect `target`'s text by the platform's rule for Return
    /// ([`Step::ExpectTextByReturnKey`]).
    pub fn expect_text_by_return_key(
        self,
        target: impl Into<Locator>,
        default_button: &str,
        focused_control: &str,
    ) -> Self {
        self.step(Step::ExpectTextByReturnKey {
            target: target.into(),
            default_button: default_button.to_string(),
            focused_control: focused_control.to_string(),
        })
    }

    pub fn expect_clipboard(self, text: Option<&str>) -> Self {
        self.step(Step::ExpectClipboard(text.map(str::to_string)))
    }

    /// Press and release the primary button at the centre of `target`
    /// ([`Step::PointerClick`]).
    pub fn pointer_click(self, target: impl Into<Locator>) -> Self {
        self.step(Step::PointerClick {
            target: target.into(),
        })
    }

    /// Leave the next context menu up, unanswered
    /// ([`Step::HoldNextContextMenu`]).
    pub fn hold_next_context_menu(self) -> Self {
        self.step(Step::HoldNextContextMenu)
    }

    /// Expect the main window to show a context menu with these top-level
    /// items ([`Step::ExpectContextMenu`]).
    pub fn expect_context_menu(self, items: &[&str]) -> Self {
        self.step(Step::ExpectContextMenu {
            window: MAIN_WINDOW,
            items: items.iter().map(|s| s.to_string()).collect(),
        })
    }

    /// Expect the main window to show an alert titled `title`
    /// ([`Step::ExpectAlert`]).
    pub fn expect_alert(self, title: &str) -> Self {
        self.step(Step::ExpectAlert {
            window: MAIN_WINDOW,
            title: title.to_string(),
        })
    }

    /// Expect `target` below its window's title bar, which is at least
    /// `bar` points tall ([`Step::ExpectClearsTitleBar`]).
    pub fn expect_clears_title_bar(self, target: impl Into<Locator>, bar: f32) -> Self {
        self.step(Step::ExpectClearsTitleBar {
            target: target.into(),
            bar,
        })
    }

    /// Expect a pointer aimed at `target` to land inside its window and
    /// every enclosing scroll view ([`Step::ExpectPointerInView`]).
    pub fn expect_pointer_in_view(self, target: impl Into<Locator>) -> Self {
        self.step(Step::ExpectPointerInView {
            target: target.into(),
        })
    }

    /// Expect `target` scrolled into view, or not
    /// ([`Step::ExpectScrolledIntoView`]).
    pub fn expect_scrolled_into_view(self, target: impl Into<Locator>, shown: bool) -> Self {
        self.step(Step::ExpectScrolledIntoView {
            target: target.into(),
            shown,
        })
    }

    /// Expect `target`'s page to have received `messages`
    /// ([`Step::ExpectWebMessages`]).
    pub fn expect_web_messages(self, target: impl Into<Locator>, messages: &[&str]) -> Self {
        self.step(Step::ExpectWebMessages {
            target: target.into(),
            messages: messages.iter().map(|m| m.to_string()).collect(),
        })
    }

    /// Expect `target` to have reported `count` load failures in all
    /// ([`Step::ExpectWebFailures`]).
    pub fn expect_web_failures(self, target: impl Into<Locator>, count: u32) -> Self {
        self.step(Step::ExpectWebFailures {
            target: target.into(),
            count,
        })
    }

    pub fn expect_opened_urls(self, urls: &[&str]) -> Self {
        self.step(Step::ExpectOpenedUrls(
            urls.iter().map(|u| u.to_string()).collect(),
        ))
    }

    pub fn respond_to_next_file_panel(self, paths: Option<Vec<PathBuf>>) -> Self {
        self.step(Step::RespondToNextFilePanel(paths))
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
    RespondToNextFileDialog(Option<Vec<PathBuf>>),
    ChooseMenuItem {
        window: WindowId,
        path: Vec<String>,
    },
    RespondToNextContextMenu(Option<Vec<String>>),
    HoldNextContextMenu,
    SecondaryClick {
        id: WidgetId,
        x: f32,
        y: f32,
    },
    /// [`Step::AdjustAccessibility`].
    AdjustAccessibility {
        id: WidgetId,
        value: f64,
    },
    /// [`Step::PerformAccessibility`].
    PerformAccessibility {
        id: WidgetId,
        action: AccessibilityAction,
    },
    RespondToNextAlert(AlertResponse),
    PointerDown {
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    },
    PointerMove {
        window: WindowId,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    },
    PointerUp {
        window: WindowId,
        x: f32,
        y: f32,
        press: PointerPress,
    },
    PointerCancel {
        window: WindowId,
    },
    SimulateEnvironment(Environment),
    Wake,
    RespondToNextFilePanel(Option<Vec<PathBuf>>),
    /// See [`Step::ClickToolbarItem`]. `item` is the id the reference gave
    /// the item, filled in by a target that has one (a native target from
    /// its shadow); `None` when the reference has no native toolbar item of
    /// that title.
    ClickToolbarItem {
        window: WindowId,
        title: String,
        item: Option<ToolbarItemId>,
    },
    TypeInToolbarSearch {
        window: WindowId,
        title: String,
        item: Option<ToolbarItemId>,
        text: String,
    },
    /// See [`Step::ClickStatusItem`]; `item` as for toolbar items.
    ClickStatusItem {
        title: String,
        item: Option<StatusItemId>,
        button: PointerButton,
    },
    DragSplitDivider {
        id: WidgetId,
        divider: usize,
        position: f32,
    },
    SimulateReopen,
    SimulateQuitRequest,
    WebNavigate {
        id: WidgetId,
        url: String,
    },
    WebSetPageTitle {
        id: WidgetId,
        title: String,
    },
    WebPostFromPage {
        id: WidgetId,
        message: String,
    },
    InterceptOpenUrl,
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
            Input::RespondToNextFileDialog(_) => "answering file panels",
            Input::ChooseMenuItem { .. } => "choosing menu bar items",
            Input::RespondToNextContextMenu(_) => "answering context menus",
            Input::HoldNextContextMenu => "holding context menus open",
            Input::SecondaryClick { .. } => "secondary clicks",
            Input::AdjustAccessibility { .. } => "adjusting accessible ranges",
            Input::PerformAccessibility { .. } => "assistive actions",
            Input::RespondToNextAlert(_) => "answering alerts",
            Input::PointerDown { .. }
            | Input::PointerMove { .. }
            | Input::PointerUp { .. }
            | Input::PointerCancel { .. } => "pointer events",
            Input::SimulateEnvironment(_) => "environment changes",
            Input::Wake => "waking for posted work",
            Input::RespondToNextFilePanel(_) => "answering file panels with several paths",
            Input::ClickToolbarItem { .. } => "clicking toolbar items",
            Input::TypeInToolbarSearch { .. } => "typing in toolbar search fields",
            Input::ClickStatusItem { .. } => "clicking status items",
            Input::DragSplitDivider { .. } => "dragging split view dividers",
            Input::SimulateReopen => "reopening the app",
            Input::SimulateQuitRequest => "platform quit requests",
            Input::WebNavigate { .. }
            | Input::WebSetPageTitle { .. }
            | Input::WebPostFromPage { .. } => "web page events",
            Input::InterceptOpenUrl => "intercepting opened URLs",
        }
    }
}

/// A widget property read back by [`Step::ExpectField`], beyond what
/// the tree's [`WidgetSnapshot`] carries. The name is also the driver
/// hook that reads it (see [`crate::native::hooks`]) and the
/// `missing-readback` name in an expected-failure entry.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum Field {
    /// Any kind: the tooltip text.
    Tooltip,
    /// `Label`: whether its text can be selected and copied.
    Selectable,
    /// `Label`: the line limit, 0 for none.
    LineLimit,
    /// `Label`: `None`, `End` or `Middle`.
    Truncation,
    /// The controls: `Small`, `Regular` or `Large`.
    ControlSize,
    /// `Button`: `Bordered`, `Prominent`, `Plain` or `Link`.
    ButtonStyle,
    /// `ProgressBar`: whether it shows the indeterminate animation.
    Indeterminate,
    /// `Surface`: the opacity the platform composites it with (the native
    /// view's alpha), two decimals.
    Opacity,
    /// `Scroll` and `TextArea`: the scroll bar presentation the backend
    /// was given and shows (`Auto`, `Overlay` or `Classic`). A backend
    /// that honours neither `Overlay` nor `Classic` draws only the
    /// platform's own bars, so there is nothing to read: its driver
    /// target takes the reference's value.
    ScrollBars,
}

impl Field {
    pub const ALL: [Field; 9] = [
        Field::Tooltip,
        Field::Selectable,
        Field::LineLimit,
        Field::Truncation,
        Field::ControlSize,
        Field::ButtonStyle,
        Field::Indeterminate,
        Field::Opacity,
        Field::ScrollBars,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Field::Tooltip => "tooltip",
            Field::Selectable => "selectable",
            Field::LineLimit => "line_limit",
            Field::Truncation => "truncation",
            Field::ControlSize => "control_size",
            Field::ButtonStyle => "button_style",
            Field::Indeterminate => "indeterminate",
            Field::Opacity => "opacity",
            Field::ScrollBars => "scroll_bars",
        }
    }
}

impl fmt::Display for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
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

    /// Read `field` of `id` back: `Ok(None)` when it does not apply to the
    /// widget's kind. The default refuses.
    fn read_field(&self, id: WidgetId, field: Field) -> Result<Option<String>, String> {
        let _ = id;
        Err(format!("this target cannot read {field} back"))
    }

    /// The text on the clipboard ([`Step::ExpectClipboard`]). The default
    /// refuses.
    fn clipboard(&self) -> Result<Option<String>, String> {
        Err("this target cannot read the clipboard".to_string())
    }

    /// Widget `id`'s frame in its window's content coordinates, and the
    /// window, as this target shows it ([`Step::PointerClick`],
    /// [`Step::ExpectClearsTitleBar`]). The default refuses.
    fn window_frame(&self, id: WidgetId) -> Result<(WindowId, Rect), String> {
        Err(format!("this target cannot place {id} in its window"))
    }

    /// Whether `id` has been scrolled into view
    /// ([`Step::ExpectScrolledIntoView`]). The default cannot read it back.
    fn scrolled_into_view(&self, id: WidgetId) -> Result<bool, String> {
        let _ = id;
        Err(crate::native::hooks::missing_readback_named(
            "scrolled_into_view",
        ))
    }

    /// The messages web view `id`'s page received from the app
    /// ([`Step::ExpectWebMessages`]). The default cannot read them back.
    fn web_messages(&self, id: WidgetId) -> Result<Vec<String>, String> {
        let _ = id;
        Err(crate::native::hooks::missing_readback_named("web_messages"))
    }

    /// The same, waiting, on a real backend, until there are `at_least` or
    /// none comes: the page is a process of its own, which may be busy.
    fn wait_for_web_messages(
        &mut self,
        id: WidgetId,
        at_least: usize,
    ) -> Result<Vec<String>, String> {
        let _ = at_least;
        self.web_messages(id)
    }

    /// Called at the end of a step that did what it should, before its tree
    /// is checked: wait for what a web page still has to report. By default
    /// there is nothing to wait for.
    fn wait_for_pages(&mut self) {}

    /// How many load failures web view `id` has reported, waiting, on a
    /// real backend, until there are `at_least` or its loads give up
    /// ([`Step::ExpectWebFailures`]). The default cannot read them back.
    fn web_failures(&mut self, id: WidgetId, at_least: u32) -> Result<u32, String> {
        let _ = (id, at_least);
        Err(crate::native::hooks::missing_readback_named("web_failures"))
    }

    /// The item titles of the context menu open in `window`, in order
    /// (`None`: no menu open), for captures. The default refuses as a
    /// missing readback.
    fn context_menu_items(&self, window: WindowId) -> Result<Option<Vec<String>>, String> {
        let _ = window;
        Err(crate::native::hooks::missing_readback_named(
            "context_menu_items",
        ))
    }

    /// The titles of the alerts `window` shows, front first
    /// ([`Step::ExpectAlert`]). The default refuses as a missing readback.
    fn alert_titles(&self, window: WindowId) -> Result<Vec<String>, String> {
        let _ = window;
        Err(crate::native::hooks::missing_readback_named("alert_titles"))
    }

    /// The insets `window` reports ([`Step::ExpectClearsTitleBar`]). The
    /// default cannot read them back.
    fn window_insets(&self, window: WindowId) -> Result<aluminium_core::WindowInsets, String> {
        let _ = window;
        Err(crate::native::hooks::missing_readback_named(
            "window_insets",
        ))
    }

    /// The URLs opened since [`Step::InterceptOpenUrl`]
    /// ([`Step::ExpectOpenedUrls`]). The default refuses.
    fn opened_urls(&self) -> Result<Vec<String>, String> {
        Err("this target cannot report opened URLs".to_string())
    }

    /// Render `window`'s pixels for [`Step::Capture`]. `Err` says why this
    /// target cannot (the default: it has no pixels). `motion` is the
    /// scenario's: a window that never comes to rest is an error unless it
    /// is declared [`Motion::Continuous`].
    fn capture(
        &mut self,
        window: WindowId,
        motion: Motion,
    ) -> Result<crate::visual::Image, String> {
        let _ = (window, motion);
        Err("this target has no pixels to capture".to_string())
    }

    /// The rows table `id` holds, in index order (`WAVE6.md` §2.6,
    /// `BackendTestDriver::table_rows`). The default cannot read them.
    fn table_rows(&self, id: WidgetId) -> Result<Vec<TableRowSnapshot>, String> {
        let _ = id;
        Err(crate::native::hooks::missing_readback_named("table_rows"))
    }

    /// Table `id`'s selection (`BackendTestDriver::table_selection`).
    fn table_selection(&self, id: WidgetId) -> Result<TableSelectionSnapshot, String> {
        let _ = id;
        Err(crate::native::hooks::missing_readback_named(
            "table_selection",
        ))
    }

    /// The height that table `id` has for its rows: its frame's, as this
    /// target shows it, without the header. The default cannot say.
    fn table_room(&self, id: WidgetId) -> Result<f32, String> {
        let _ = id;
        Err(crate::native::hooks::missing_readback_named("table_room"))
    }

    /// What assistive technology is told of widget `id`, a control that is
    /// drawn on a surface ([`Tree::drawn`]), as the platform tells it. `None`,
    /// the default: this target cannot say, and the control's own state does.
    fn element(&self, id: WidgetId) -> Result<Option<A11yNode>, String> {
        let _ = id;
        Ok(None)
    }

    /// Bring widget `id` to where a pointer reaches it, as a user does who has
    /// to scroll for it. The default has nothing to do: its pointer reaches
    /// what is scrolled out of view too.
    fn scroll_into_reach(&mut self, id: WidgetId) -> Result<(), String> {
        let _ = id;
        Ok(())
    }

    /// Widget `id` as the reference has it, for what a scenario names by its
    /// place in the app's own list or range. The default has none.
    fn reference(&self, id: WidgetId) -> Option<&FakeWidget> {
        let _ = id;
        None
    }

    /// Who has Return on the platform whose rules apply: the one of the
    /// metrics that the target's core runs on. The default is that of the
    /// core's own metrics.
    fn return_key(&self) -> ReturnKey {
        ReturnKey::DefaultButton
    }

    /// The indexes of the rows table `id` shows now, top to bottom. The
    /// default cannot read them.
    fn table_rows_in_view(&self, id: WidgetId) -> Result<Vec<u32>, String> {
        let _ = id;
        Err(crate::native::hooks::missing_readback_named(
            "table_rows_in_view",
        ))
    }

    /// Scroll table `id` as the user would until row `top` is at its top
    /// edge, and let the result settle (`BackendTestDriver::scroll_table`).
    fn scroll_table(&mut self, id: WidgetId, top: u32) -> Result<(), String> {
        let _ = (id, top);
        Err(crate::native::hooks::missing_hook_named("scroll_table"))
    }

    /// Ask for the context menu of row `index` of table `id`, as a
    /// secondary click on it would, and let the result settle. The default
    /// refuses as a missing hook.
    fn context_click_table_row(&mut self, id: WidgetId, index: u32) -> Result<(), String> {
        let _ = (id, index);
        Err(crate::native::hooks::missing_hook_named(
            "context_click_table_row",
        ))
    }

    /// Press row `index` of table `id` as assistive technology does, and let
    /// the result settle. The default refuses as a missing hook.
    fn press_table_row(&mut self, id: WidgetId, index: u32) -> Result<(), String> {
        let _ = (id, index);
        Err(crate::native::hooks::missing_hook_named("press_table_row"))
    }

    /// Click row `index` of table `id` with `modifiers`, as the user would,
    /// and let the result settle. The default refuses as a missing hook.
    fn click_table_row(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: Modifiers,
    ) -> Result<(), String> {
        let _ = (id, index, modifiers);
        Err(crate::native::hooks::missing_hook_named("click_table_row"))
    }

    /// The frames table or cell grid `id` drew since the last call
    /// (`BackendTestDriver::presented`).
    fn presented(&mut self, id: WidgetId) -> Result<Vec<PresentedFrame>, String> {
        let _ = id;
        Err(crate::native::hooks::missing_readback_named("presented"))
    }

    /// Each frame's timing since the last call
    /// (`BackendTestDriver::frame_times`). Reported, never gated on.
    fn frame_times(&mut self) -> Result<Vec<FrameTime>, String> {
        Err(crate::native::hooks::missing_readback_named("frame_times"))
    }

    /// Cell grid `id`'s visible state (`BackendTestDriver::cells`).
    fn cells(&self, id: WidgetId) -> Result<CellsSnapshot, String> {
        let _ = id;
        Err(crate::native::hooks::missing_readback_named("cells"))
    }

    /// Cell grid `id`'s text for assistive technology
    /// (`BackendTestDriver::cell_text`).
    fn cell_text(&self, id: WidgetId) -> Result<String, String> {
        let _ = id;
        Err(crate::native::hooks::missing_readback_named("cell_text"))
    }

    /// Whether widget `id` is marked selected for assistive technology
    /// (`Prop::AccessibilitySelected`): a composed list row's selection.
    /// The default cannot read it.
    fn a11y_selected(&self, id: WidgetId) -> Result<bool, String> {
        let _ = id;
        Err(crate::native::hooks::missing_readback_named(
            "a11y_selected",
        ))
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
    /// Each [`Step::Capture`], in order.
    pub captures: Vec<crate::visual::Capture>,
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
    /// What made it fail, as an expected-failure entry names it.
    pub kind: FailureKind,
    /// The rendered tree when the step failed.
    pub tree: String,
}

/// What made a step fail, in the terms of an expected-failure entry
/// (`tests/conformance/expected-fail/<platform>.txt`; see
/// [`crate::conformance`]). The text form, [`FailureKind::parse`]'s input,
/// is the [`Display`](fmt::Display) output: `missing-hook a11y_tree`,
/// `missing-readback tooltip`, `mismatch #4.frame,#4.text`, `expectation`,
/// `a11y-mismatch 5c1e0f6d2b9a8e47`, `refused` or `other`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FailureKind {
    /// The driver lacks this hook (see [`crate::native::hooks`]).
    MissingHook(String),
    /// The driver cannot read this [`Field`] back.
    MissingReadback(String),
    /// After the step, the platform disagrees with the reference about
    /// these `<subject>.<field>`s (sorted, without duplicates). The subject
    /// is a widget (`#4`) or a window (`window1`), so a difference in
    /// another widget is another failure. The field is a snapshot field
    /// (`frame`, `text`, `hidden`, ...), a [`Field`], `title` or `size` of
    /// a window, `widget` (missing natively), `retired` (destroyed by the
    /// app, still present natively), `extra` (present only natively) or
    /// `open` (a window's open state).
    Mismatch(Vec<String>),
    /// An expectation step does not hold.
    Expectation,
    /// The platform accessibility tree differs from the reference, in the
    /// differences this fingerprint names ([`FailureKind::a11y_fingerprint`]
    /// of the difference lines). A listed entry so accepts only those
    /// differences: any other, or one more, is another failure.
    A11yMismatch(String),
    /// The driver has the hook but refused to act.
    Refused,
    /// Anything else: a locator that matches nothing, a step the reference
    /// itself refuses, a malformed accessibility dump. Never listable.
    Other,
}

impl FailureKind {
    /// Whether an expected-failure entry may name this kind. `other` may
    /// not: it says nothing specific enough to stay true.
    pub fn listable(&self) -> bool {
        !matches!(self, FailureKind::Other)
    }

    /// Parse the [`Display`](fmt::Display) form.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut words = text.split_whitespace();
        let head = words.next().unwrap_or_default();
        let arg = words.next();
        if words.next().is_some() {
            return Err(format!("{text:?}: too many words in the failure kind"));
        }
        let need = |arg: Option<&str>| {
            arg.map(str::to_string)
                .ok_or_else(|| format!("{text:?}: `{head}` needs a name"))
        };
        let none = |kind: FailureKind| match arg {
            None => Ok(kind),
            Some(_) => Err(format!("{text:?}: `{head}` takes no name")),
        };
        match head {
            "missing-hook" => Ok(FailureKind::MissingHook(need(arg)?)),
            "missing-readback" => Ok(FailureKind::MissingReadback(need(arg)?)),
            "mismatch" => {
                let fields: Vec<String> = need(arg)?.split(',').map(str::to_string).collect();
                let mut sorted = fields.clone();
                sorted.sort();
                sorted.dedup();
                if sorted != fields || fields.iter().any(String::is_empty) {
                    return Err(format!(
                        "{text:?}: list the mismatched fields sorted, once each, \
                         separated by commas"
                    ));
                }
                if let Some(bad) = fields.iter().find(|f| !valid_subject_field(f)) {
                    return Err(format!(
                        "{text:?}: {bad:?} must be `<subject>.<field>`, such as `#4.text` \
                         or `window1.size`"
                    ));
                }
                Ok(FailureKind::Mismatch(fields))
            }
            "expectation" => none(FailureKind::Expectation),
            "a11y-mismatch" => {
                let print = need(arg)?;
                if print.len() != 16 || !print.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
                    return Err(format!(
                        "{text:?}: `a11y-mismatch` needs the 16-digit lowercase hex \
                         fingerprint of the differences, as the failure prints it"
                    ));
                }
                Ok(FailureKind::A11yMismatch(print))
            }
            "refused" => none(FailureKind::Refused),
            "other" => none(FailureKind::Other),
            _ => Err(format!(
                "{text:?}: unknown failure kind (expected missing-hook, missing-readback, \
                 mismatch, expectation, a11y-mismatch or refused)"
            )),
        }
    }

    /// Classify a step's error message. The messages come from this crate
    /// (the hook fallbacks, [`DriverTarget`](crate::DriverTarget) and the
    /// expectations), and the tests pin each shape.
    pub fn of_message(message: &str) -> FailureKind {
        if let Some(name) = crate::native::hooks::missing_hook_name(message) {
            return FailureKind::MissingHook(name.to_string());
        }
        if let Some(field) = crate::native::hooks::missing_readback_field(message) {
            return FailureKind::MissingReadback(field.to_string());
        }
        if message.starts_with(crate::driver::REFUSED) {
            return FailureKind::Refused;
        }
        if message.starts_with(crate::driver::A11Y_DIFFERS) {
            let differences: Vec<&str> = message
                .lines()
                .skip(1)
                .take_while(|line| *line != crate::driver::A11Y_PLATFORM)
                .collect();
            return FailureKind::A11yMismatch(FailureKind::a11y_fingerprint(&differences));
        }
        if message.starts_with("expected ") {
            return FailureKind::Expectation;
        }
        FailureKind::of_problems(&message.lines().collect::<Vec<_>>())
    }

    /// The fingerprint an `a11y-mismatch` names: 64-bit FNV-1a of the
    /// difference lines ([`A11yTree::diff`](crate::a11y::A11yTree::diff)),
    /// each followed by a newline, in lowercase hex.
    pub fn a11y_fingerprint(differences: &[&str]) -> String {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in differences
            .iter()
            .flat_map(|line| line.bytes().chain(*b"\n"))
        {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        format!("{hash:016x}")
    }

    /// Classify comparison problems: `mismatch` with every
    /// `<subject>.<field>` they name, or `other` if any is not a comparison
    /// problem.
    pub fn of_problems(problems: &[&str]) -> FailureKind {
        let mut fields = Vec::new();
        for problem in problems {
            match crate::driver::problem_subject(problem) {
                Some(field) => fields.push(field),
                None => return FailureKind::Other,
            }
        }
        if fields.is_empty() {
            return FailureKind::Other;
        }
        fields.sort();
        fields.dedup();
        FailureKind::Mismatch(fields)
    }
}

/// `#<digits>.<field>` or `window<digits>.<field>`.
fn valid_subject_field(text: &str) -> bool {
    let Some((subject, field)) = text.split_once('.') else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let subject_ok = subject.strip_prefix('#').is_some_and(digits)
        || subject.strip_prefix("window").is_some_and(digits);
    subject_ok && !field.is_empty() && field.chars().all(|c| c.is_ascii_lowercase() || c == '_')
}

impl fmt::Display for FailureKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FailureKind::MissingHook(name) => write!(f, "missing-hook {name}"),
            FailureKind::MissingReadback(field) => write!(f, "missing-readback {field}"),
            FailureKind::Mismatch(fields) => write!(f, "mismatch {}", fields.join(",")),
            FailureKind::Expectation => f.write_str("expectation"),
            FailureKind::A11yMismatch(print) => write!(f, "a11y-mismatch {print}"),
            FailureKind::Refused => f.write_str("refused"),
            FailureKind::Other => f.write_str("other"),
        }
    }
}

impl fmt::Display for ScenarioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "scenario {:?}, step {} ({}): [{}] {}\ntree:\n{}",
            self.scenario, self.step, self.description, self.kind, self.message, self.tree
        )
    }
}

impl std::error::Error for ScenarioError {}

/// Resolve the widget of a step whose input needs a native widget of a
/// kind the core composes from other widgets when the backend lacks it (a
/// split view, a web view). On a native target the shadow declares the
/// backend's capabilities, so without the capability there is no such
/// widget: the step fails as the driver method it would need, which an
/// expected-failure list can name, rather than as an unresolved locator.
/// The headless reference declares every capability, so a wrong locator
/// still fails there.
fn native_only(locator: &Locator, tree: &Tree, step: &str) -> Result<WidgetId, String> {
    use crate::native::hooks::{missing_readback_named, missing_unified};
    locator.resolve(tree).map_err(|why| {
        let signature = match step {
            "ExpectWebMessages" => {
                return format!("{}: {why}", missing_readback_named("web_messages"))
            }
            "DragSplitDivider" => "drag_split_divider(&mut self, WidgetId, usize, f32)",
            "WebNavigate" => "web_navigate(&mut self, WidgetId, &str)",
            "WebSetPageTitle" => "web_set_page_title(&mut self, WidgetId, &str)",
            _ => "web_post_from_page(&mut self, WidgetId, &str)",
        };
        format!(
            "{}: {why}, so the backend has no native widget to act on (it does not \
             declare the capability, and the core composed the view from other widgets)",
            missing_unified(signature)
        )
    })
}

/// Drag divider `divider` of the split view at `locator` to `position`: the
/// platform's own by its driver, or, where the core made the split view, its
/// surface `<split>-divider-<n>` with the pointer, as a user does.
fn drag_divider<T: ScenarioTarget + ?Sized>(
    target: &mut T,
    locator: &Locator,
    divider: usize,
    position: f32,
) -> Result<(), String> {
    let tree = target.tree();
    let surface = |n: usize| {
        let Locator::TestId(split) = locator else {
            return None;
        };
        Locator::test_id(format!("{split}-divider-{n}"))
            .resolve(&tree)
            .ok()
    };
    let Some(id) = surface(divider) else {
        let id = native_only(locator, &tree, "DragSplitDivider")?;
        return target.input(&Input::DragSplitDivider {
            id,
            divider,
            position,
        });
    };
    // Where it is now: the panes before it, as wide as their dividers say, and the
    // lines between them.
    let mut now = 0.0;
    for n in 0..=divider {
        let range = surface(n).and_then(|id| target.reference(id)?.wave6.range.as_ref());
        let size = range.ok_or_else(|| format!("divider {n} of {locator} has no value"))?;
        let line = n < divider && size.value > 0.0;
        now += size.value as f32 + if line { SPLIT_DIVIDER_THICKNESS } else { 0.0 };
    }
    let (window, at) = target.window_frame(id)?;
    let (from, y) = (
        at.x + (at.width / 2.0).floor(),
        at.y + (at.height / 2.0).floor(),
    );
    let to = from + position - now;
    let press = PointerPress::new(aluminium_core::PointerButton::Primary);
    target.input(&Input::PointerDown {
        window,
        x: from,
        y,
        press,
    })?;
    target.input(&Input::PointerMove {
        window,
        x: to,
        y,
        modifiers: Modifiers::NONE,
    })?;
    target.input(&Input::PointerUp {
        window,
        x: to,
        y,
        press,
    })
}

/// Whether `test_id` is a composed split view's divider's: `<split>-divider-<n>`.
fn is_divider(test_id: &str) -> bool {
    let end = test_id.rsplit_once("-divider-");
    end.is_some_and(|(_, n)| n.parse::<usize>().is_ok())
}

/// `SetDate` or `SetColor` on the picker at `locator`: on the platform's own
/// control where the backend has one, else as the user does it in the drawn
/// picker, whose parts have the test ids `<picker>.<part>`. So one scenario
/// asks both for the same choice, and the app must hear the same.
///
/// A drawn date picker is asked for a day of the month it shows, and a drawn
/// colour picker for a committed colour.
fn choose_in_picker<T: ScenarioTarget + ?Sized>(
    target: &mut T,
    locator: &Locator,
    action: &NativeAction,
) -> Result<(), String> {
    let kind = match action {
        NativeAction::SetDate(_) => WidgetKind::DatePicker,
        _ => WidgetKind::ColorWell,
    };
    let id = locator.resolve(&target.tree())?;
    let is_native = |tree: &Tree, id: WidgetId| {
        let state = tree.node(id).and_then(|n| n.state.as_ref());
        state.is_some_and(|s| s.kind == kind)
    };
    if is_native(&target.tree(), id) {
        return target.perform(id, action);
    }
    let Locator::TestId(name) = locator else {
        return Err(format!(
            "{locator} is a drawn picker: name it by its test id"
        ));
    };
    let part = |tree: &Tree, part: &str| Locator::test_id(format!("{name}.{part}")).resolve(tree);
    // A picker of more than one widget.
    for of in ["field", "calendar"] {
        let tree = target.tree();
        if let Some(id) = part(&tree, of).ok().filter(|id| is_native(&tree, *id)) {
            return target.perform(id, action);
        }
    }
    match action {
        NativeAction::SetDate(at) => {
            let day = at.date.to_string();
            if part(&target.tree(), &day).is_err() {
                let open = part(&target.tree(), "open")?;
                target.perform(open, &NativeAction::Click)?;
            }
            let day = part(&target.tree(), &day)?;
            target.perform(day, &NativeAction::Click)
        }
        NativeAction::SetColor {
            color,
            committed: true,
        } => {
            let window = target
                .tree()
                .windows
                .first()
                .map(|w| w.id)
                .ok_or("no window")?;
            target.perform(id, &NativeAction::Click)?;
            let hex = part(&target.tree(), "hex")?;
            target.perform(hex, &NativeAction::Focus)?;
            let aluminium_core::Rgba { r, g, b, a } = *color;
            let code = format!("#{r:02X}{g:02X}{b:02X}{a:02X}");
            let code = if a == 255 { &code[..7] } else { &code[..] };
            target.perform(hex, &NativeAction::SetText(code.to_owned()))?;
            target.input(&Input::Key {
                window,
                key: Key::Enter,
                modifiers: Modifiers::NONE,
            })
        }
        _ => Err(format!("{action:?} needs the platform's own picker")),
    }
}

/// What the last press on a drawn slider was for.
struct Pressed {
    value: f64,
    /// What one point along the slider is worth: a press is at a whole one.
    point: f64,
}

impl Pressed {
    /// Whether `have` is what a press for `want` gives.
    fn allows(pressed: &Option<Pressed>, want: f64, have: f64) -> bool {
        let point = pressed.as_ref().filter(|p| p.value == want);
        (have - want).abs() <= point.map_or(1e-9, |p| p.point)
    }
}

/// Perform `action` on what `locator` names. On a control that is drawn on a
/// surface, in a way that a user has with it: a slider is pressed where the
/// value is, and goes a step by its arrow keys.
///
/// `pressed` is what such a press was to set, and how near it a whole point of
/// the slider comes.
fn operate<T: ScenarioTarget + ?Sized>(
    target: &mut T,
    locator: &Locator,
    action: &NativeAction,
    pressed: &mut Option<Pressed>,
) -> Result<(), String> {
    use NativeAction as A;
    if matches!(action, A::SetDate(_) | A::SetColor { .. }) {
        return choose_in_picker(target, locator, action);
    }
    let tree = target.tree();
    let (id, action) = locator.resolve_action(&tree, action)?;
    match (tree.drawn(id), &action) {
        (Some(WidgetKind::Slider), A::SetValue(value)) => {
            target.scroll_into_reach(id)?;
            let (window, x, y, point) = on_slider(target, &tree, id, *value)?;
            *pressed = Some(Pressed {
                value: *value,
                point,
            });
            let press = PointerPress::new(aluminium_core::PointerButton::Primary);
            for input in [
                Input::PointerDown {
                    window,
                    x,
                    y,
                    press,
                },
                Input::PointerUp {
                    window,
                    x,
                    y,
                    press,
                },
            ] {
                target.input(&input)?;
            }
            Ok(())
        }
        (Some(WidgetKind::Slider), A::Step(up)) => {
            let window = tree.window_of(id);
            let window = window.ok_or_else(|| format!("{id} is in no window"))?;
            target.perform(id, &A::Focus)?;
            target.input(&Input::Key {
                window,
                key: if *up { Key::ArrowRight } else { Key::ArrowLeft },
                modifiers: Modifiers::NONE,
            })
        }
        _ => target.perform(id, &action),
    }
}

/// The point of drawn slider `id` that stands for `value`: where its thumb's
/// centre is then, which a press brings there; and what one point along it is
/// worth.
fn on_slider<T: ScenarioTarget + ?Sized>(
    target: &T,
    tree: &Tree,
    id: WidgetId,
    value: f64,
) -> Result<(WindowId, f32, f32, f64), String> {
    let range = target.reference(id).map(|w| (w.min, w.max));
    let (min, max) = range
        .filter(|(min, max)| min < max)
        .ok_or_else(|| format!("{id} has no range"))?;
    // The rail before the thumb, the thumb, the rail after it.
    let parts = tree.in_order().into_iter();
    let mut parts = parts.filter(|n| n.parent == aluminium_core::NativeParent::SurfaceContent(id));
    let thumb = parts.nth(1).ok_or_else(|| format!("{id} has no thumb"))?.id;
    let (window, all) = target.window_frame(id)?;
    let (_, thumb) = target.window_frame(thumb)?;
    let share = ((value - min) / (max - min)).clamp(0.0, 1.0) as f32;
    let way = all.width - thumb.width;
    let x = all.x + thumb.width / 2.0 + share * way;
    let point = (max - min) / f64::from(way.max(1.0));
    Ok((window, x.round(), (all.y + all.height / 2.0).round(), point))
}

/// Check `expect` against what `locator` names. What a control that is drawn
/// on a surface says, is checked or has chosen is asked of the platform as
/// assistive technology asks it ([`ScenarioTarget::element`]).
fn check_state<T: ScenarioTarget + ?Sized>(
    target: &T,
    locator: &Locator,
    expect: &Expect,
    pressed: &Option<Pressed>,
) -> Result<(), String> {
    let tree = target.tree();
    let id = locator.resolve_state(&tree, expect)?;
    let Some(kind) = tree.drawn(id) else {
        return expect.check_in(&tree, id);
    };
    let own = matches!(
        expect,
        Expect::Frame(_) | Expect::Hidden(_) | Expect::Focused(_)
    );
    let said = matches!(expect, Expect::Text(_));
    if own || (said && !matches!(kind, WidgetKind::Button | WidgetKind::Checkbox)) {
        return expect.check_in(&tree, id);
    }
    if matches!(expect, Expect::Enabled(_)) {
        expect.check_in(&tree, id)?;
    }
    let Some(element) = drawn_element(target, &tree, id)? else {
        return expect.check_in(&tree, id);
    };
    let flag = |name: &str| element.flags.iter().any(|flag| flag == name);
    let attr = |name: &str| element.attrs.get(name);
    let ok = match expect {
        Expect::Text(want) => element.name.as_ref() == Some(want),
        Expect::Checked(want) => flag("checked") == *want,
        Expect::Enabled(want) => flag("disabled") != *want,
        Expect::Value(want) => {
            let have = element.number();
            have.is_some_and(|have| Pressed::allows(pressed, *want, have))
        }
        Expect::Selected(want) => {
            let items = target.reference(id).map(|w| &w.items);
            let title = items.and_then(|items| items.get(*want));
            let title = title.ok_or_else(|| format!("{id} has no choice {want}"))?;
            attr("selected") == Some(&AttrValue::Text(title.clone()))
        }
        Expect::Frame(_) | Expect::Hidden(_) | Expect::Focused(_) => true,
    };
    if ok {
        Ok(())
    } else {
        Err(format!("expected {expect:?}, found {element:?}"))
    }
}

/// What the platform tells assistive technology of drawn control `id`, which
/// has to be the control it is drawn as. `None`: this target cannot say.
fn drawn_element<T: ScenarioTarget + ?Sized>(
    target: &T,
    tree: &Tree,
    id: WidgetId,
) -> Result<Option<A11yNode>, String> {
    let Some(element) = target.element(id)? else {
        return Ok(None);
    };
    match tree.node(id) {
        Some(node) if !element.is(node.role) => Err(format!(
            "expected {id} to be a {} to assistive technology, found {element:?}",
            node.role.name()
        )),
        _ => Ok(Some(element)),
    }
}

/// `field` of what `locator` names. Whether a drawn progress bar is
/// indeterminate is asked as [`check_state`] asks.
fn read_state_field<T: ScenarioTarget + ?Sized>(
    target: &T,
    locator: &Locator,
    field: Field,
) -> Result<Option<String>, String> {
    let tree = target.tree();
    let id = locator.resolve_field(&tree, field)?;
    if (field, tree.drawn(id)) == (Field::Indeterminate, Some(WidgetKind::ProgressBar)) {
        if let Some(element) = drawn_element(target, &tree, id)? {
            let now = AttrValue::Bare("indeterminate".to_string());
            return Ok(Some((element.attrs.get("value") == Some(&now)).to_string()));
        }
    }
    target.read_field(id, field)
}

/// The composed toolbar's search field with placeholder `placeholder` in
/// `window`: a `TextInput` widget, which a backend that does not declare
/// `toolbars` shows in place of a native search item.
fn composed_search(tree: &Tree, window: WindowId, placeholder: &str) -> Option<WidgetId> {
    let reachable = tree.reachable_from(&[window]);
    tree.nodes
        .iter()
        .find(|n| {
            reachable.contains(&n.id)
                && n.placeholder == placeholder
                && n.state
                    .as_ref()
                    .is_some_and(|s| s.kind == aluminium_core::WidgetKind::TextInput)
        })
        .map(|n| n.id)
}

/// Run `scenario` against `target`, stopping at the first failing step.
///
/// The target must have been built from `scenario.app()`.
// A failed run is rare and the error is moved once; boxing it would only
// make every caller unwrap a box.
#[allow(clippy::result_large_err)]
pub fn run(scenario: &Scenario, target: &mut dyn ScenarioTarget) -> Result<Report, ScenarioError> {
    let mut report = Report::default();
    let mut pressed = None;
    target
        .preflight(&scenario.steps)
        .map_err(|message| ScenarioError {
            scenario: scenario.name.clone(),
            step: 0,
            description: "preflight".to_string(),
            message,
            kind: FailureKind::Other,
            tree: target.tree().render(),
        })?;
    for (index, step) in scenario.steps.iter().enumerate() {
        let description = step.to_string();
        target.begin_step(index, &description);
        let fail =
            |target: &dyn ScenarioTarget, message: String, kind: FailureKind| ScenarioError {
                scenario: scenario.name.clone(),
                step: index,
                description: description.clone(),
                message,
                kind,
                tree: target.tree().render(),
            };
        let outcome = match step {
            Step::Act {
                target: locator,
                action,
            } => operate(target, locator, action, &mut pressed),
            Step::ClickAwaitingWebFailures {
                target: locator,
                web,
                count,
            } => (|| {
                let tree = target.tree();
                let (id, action) = locator.resolve_action(&tree, &NativeAction::Click)?;
                target.perform(id, &action)?;
                let web = web.resolve(&target.tree())?;
                let have = target.web_failures(web, *count)?;
                if have == *count {
                    Ok(())
                } else {
                    Err(format!(
                        "expected {web} to have reported {count} load failures after the \
                         click, but it has {have}"
                    ))
                }
            })(),
            Step::Window { window, action } => target.window_action(*window, action),
            Step::Wait { ms } => {
                target.wait(*ms);
                Ok(())
            }
            Step::Expect {
                target: locator,
                expect,
            } => check_state(target, locator, expect, &pressed),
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
            Step::RespondToNextFileDialog(response) => {
                target.input(&Input::RespondToNextFileDialog(response.clone()))
            }
            Step::ChooseMenuItem { window, path } => target.input(&Input::ChooseMenuItem {
                window: *window,
                path: path.clone(),
            }),
            Step::HoldNextContextMenu => target.input(&Input::HoldNextContextMenu),
            Step::RespondToNextContextMenu(path) => {
                target.input(&Input::RespondToNextContextMenu(path.clone()))
            }
            Step::SecondaryClick {
                target: locator,
                x,
                y,
            } => locator
                .resolve_context_menu(&target.tree())
                .and_then(|id| target.input(&Input::SecondaryClick { id, x: *x, y: *y })),
            Step::AdjustAccessibility {
                target: locator,
                value,
            } => locator
                .resolve(&target.tree())
                .and_then(|id| target.input(&Input::AdjustAccessibility { id, value: *value })),
            Step::PerformAccessibility {
                target: locator,
                action,
            } => locator.resolve(&target.tree()).and_then(|id| {
                target.input(&Input::PerformAccessibility {
                    id,
                    action: *action,
                })
            }),
            Step::RespondToNextAlert(response) => {
                target.input(&Input::RespondToNextAlert(*response))
            }
            Step::PointerDown {
                window,
                x,
                y,
                press,
            } => target.input(&Input::PointerDown {
                window: *window,
                x: *x,
                y: *y,
                press: *press,
            }),
            Step::PointerMove {
                window,
                x,
                y,
                modifiers,
            } => target.input(&Input::PointerMove {
                window: *window,
                x: *x,
                y: *y,
                modifiers: *modifiers,
            }),
            Step::PointerUp {
                window,
                x,
                y,
                press,
            } => target.input(&Input::PointerUp {
                window: *window,
                x: *x,
                y: *y,
                press: *press,
            }),
            Step::PointerCancel { window } => {
                target.input(&Input::PointerCancel { window: *window })
            }
            Step::PointerClick { target: locator } => (|| {
                let id = locator.resolve(&target.tree())?;
                let (window, frame) = target.window_frame(id)?;
                // At a whole point: a display's pointer goes to no others.
                let middle = |at: f32, length: f32| (at + length / 2.0).round();
                let (x, y) = (middle(frame.x, frame.width), middle(frame.y, frame.height));
                let press = PointerPress::new(aluminium_core::PointerButton::Primary);
                target.input(&Input::PointerDown {
                    window,
                    x,
                    y,
                    press,
                })?;
                target.input(&Input::PointerUp {
                    window,
                    x,
                    y,
                    press,
                })
            })(),
            Step::ExpectClearsTitleBar {
                target: locator,
                bar,
            } => (|| {
                let id = locator.resolve(&target.tree())?;
                let (window, frame) = target.window_frame(id)?;
                let insets = target.window_insets(window)?;
                if insets.top < bar - 0.01 {
                    return Err(format!(
                        "expected a title bar of at least {bar}pt, but {window:?} reports a top \
                         inset of {}",
                        insets.top
                    ));
                }
                if frame.y < insets.top - 0.01 {
                    return Err(format!(
                        "expected {id} to clear the top inset {}, but its top edge is at {}",
                        insets.top, frame.y
                    ));
                }
                Ok(())
            })(),
            Step::ExpectPointerInView { target: locator } => (|| {
                let tree = target.tree();
                let id = locator.resolve(&tree)?;
                let (window, frame) = target.window_frame(id)?;
                let (x, y) = (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
                let inside = |r: Rect| {
                    x >= r.x - 0.01
                        && x <= r.x + r.width + 0.01
                        && y >= r.y - 0.01
                        && y <= r.y + r.height + 0.01
                };
                let size = tree
                    .windows
                    .iter()
                    .find(|w| w.id == window)
                    .ok_or_else(|| format!("{window:?} is not open"))?;
                if !inside(Rect::new(0.0, 0.0, size.width, size.height)) {
                    return Err(format!(
                        "expected a pointer aimed at {id} to land in {window:?} ({}x{}), but \
                         it lands at ({x}, {y})",
                        size.width, size.height
                    ));
                }
                let mut parent = tree.node(id).map(|n| n.parent);
                while let Some(up) = parent {
                    let Some(container) = crate::tree::container_of(up) else {
                        break;
                    };
                    if let aluminium_core::NativeParent::ScrollContent(scroll) = up {
                        let (_, view) = target.window_frame(scroll)?;
                        if !inside(view) {
                            return Err(format!(
                                "expected a pointer aimed at {id} to land in its scroll view \
                                 {scroll} at {view:?}, but it lands at ({x}, {y})"
                            ));
                        }
                    }
                    parent = tree.node(container).map(|n| n.parent);
                }
                Ok(())
            })(),
            Step::ExpectScrolledIntoView {
                target: locator,
                shown,
            } => (|| {
                let id = locator.resolve_click(&target.tree())?;
                let have = target.scrolled_into_view(id)?;
                if have == *shown {
                    Ok(())
                } else {
                    Err(format!(
                        "expected {id} scrolled into view {shown}, but it is {}",
                        if have { "in view" } else { "out of view" }
                    ))
                }
            })(),
            Step::ExpectShown(text) => {
                let tree = target.tree();
                let showing = tree.showing(text);
                if showing.is_empty() {
                    Err(format!(
                        "no widget matches {}",
                        Locator::text(text.as_str())
                    ))
                } else if showing.iter().all(|id| tree.effectively_hidden(*id)) {
                    Err(format!(
                        "expected {text:?} shown, but every widget showing it is hidden: {showing:?}"
                    ))
                } else {
                    Ok(())
                }
            }
            Step::ExpectContextMenu { window, items } => target
                .context_menu_items(*window)
                .and_then(|have| match have {
                    Some(have) if have == *items => Ok(()),
                    Some(have) => Err(format!(
                        "expected a context menu {items:?} in window {}, but it shows {have:?}",
                        window.0
                    )),
                    None => Err(format!(
                        "expected a context menu {items:?} in window {}, but none is shown",
                        window.0
                    )),
                }),
            Step::ExpectAlert { window, title } => target.alert_titles(*window).and_then(|have| {
                if have.iter().any(|t| t == title) {
                    Ok(())
                } else {
                    Err(format!(
                        "expected an alert {title:?} in window {}, but it shows {have:?}",
                        window.0
                    ))
                }
            }),
            Step::ExpectWebMessages {
                target: locator,
                messages,
            } => (|| {
                let id = native_only(locator, &target.tree(), "ExpectWebMessages")?;
                let have = target.wait_for_web_messages(id, messages.len())?;
                if have == *messages {
                    Ok(())
                } else {
                    Err(format!(
                        "expected {id}'s page to have received {messages:?}, but it has {have:?}"
                    ))
                }
            })(),
            Step::ExpectWebFailures {
                target: locator,
                count,
            } => (|| {
                let id = locator.resolve(&target.tree())?;
                let have = target.web_failures(id, *count)?;
                if have == *count {
                    Ok(())
                } else {
                    Err(format!(
                        "expected {id} to have reported {count} load failures, but it has {have}"
                    ))
                }
            })(),
            Step::SimulateEnvironment(environment) => {
                target.input(&Input::SimulateEnvironment(*environment))
            }
            Step::Wake => target.input(&Input::Wake),
            Step::RespondToNextFilePanel(paths) => {
                target.input(&Input::RespondToNextFilePanel(paths.clone()))
            }
            Step::ClickToolbarItem { window, title } => target.input(&Input::ClickToolbarItem {
                window: *window,
                title: title.clone(),
                item: None,
            }),
            Step::TypeInToolbarSearch {
                window,
                title,
                text,
            } => {
                // A backend without native toolbars (Win32, the composed
                // toolbar) shows the search field as a TextInput: type into
                // it through the normal text path. Only a native toolbar
                // search field takes the driver's `type_in_toolbar_search`.
                let tree = target.tree();
                match composed_search(&tree, *window, title) {
                    Some(id) => target.perform(id, &NativeAction::SetText(text.clone())),
                    None => target.input(&Input::TypeInToolbarSearch {
                        window: *window,
                        title: title.clone(),
                        item: None,
                        text: text.clone(),
                    }),
                }
            }
            Step::ClickStatusItem { title, button } => target.input(&Input::ClickStatusItem {
                title: title.clone(),
                item: None,
                button: *button,
            }),
            Step::DragSplitDivider {
                target: locator,
                divider,
                position,
            } => drag_divider(target, locator, *divider, *position),
            Step::SimulateReopen => target.input(&Input::SimulateReopen),
            Step::SimulateQuitRequest => target.input(&Input::SimulateQuitRequest),
            Step::WebNavigate {
                target: locator,
                url,
            } => native_only(locator, &target.tree(), "WebNavigate").and_then(|id| {
                target.input(&Input::WebNavigate {
                    id,
                    url: url.clone(),
                })
            }),
            Step::WebSetPageTitle {
                target: locator,
                title,
            } => native_only(locator, &target.tree(), "WebSetPageTitle").and_then(|id| {
                target.input(&Input::WebSetPageTitle {
                    id,
                    title: title.clone(),
                })
            }),
            Step::WebPostFromPage {
                target: locator,
                message,
            } => native_only(locator, &target.tree(), "WebPostFromPage").and_then(|id| {
                target.input(&Input::WebPostFromPage {
                    id,
                    message: message.clone(),
                })
            }),
            Step::InterceptOpenUrl => target.input(&Input::InterceptOpenUrl),
            Step::ExpectClipboard(want) => target.clipboard().and_then(|have| {
                if have == *want {
                    Ok(())
                } else {
                    Err(format!(
                        "expected the clipboard to hold {want:?}, found {have:?}"
                    ))
                }
            }),
            Step::ExpectOpenedUrls(want) => target.opened_urls().and_then(|have| {
                if have == *want {
                    Ok(())
                } else {
                    Err(format!("expected opened URLs {want:?}, found {have:?}"))
                }
            }),
            Step::ExpectField {
                target: locator,
                field,
                value,
            } => read_state_field(target, locator, *field).and_then(|have| {
                if have == *value {
                    Ok(())
                } else {
                    Err(format!("expected {field} {value:?}, found {have:?}"))
                }
            }),
            Step::A11y { name } => target.a11y().map(|dump| {
                report.a11y.push((name.clone(), dump));
            }),
            Step::ExpectHiddenText(text) => {
                let tree = target.tree();
                let showing = tree.showing(text);
                let visible: Vec<_> = showing
                    .iter()
                    .filter(|id| !tree.effectively_hidden(**id))
                    .collect();
                if showing.is_empty() {
                    Err(format!(
                        "no widget matches {}",
                        Locator::text(text.as_str())
                    ))
                } else if !visible.is_empty() {
                    Err(format!(
                        "expected {text:?} hidden, but it shows: {visible:?}"
                    ))
                } else {
                    Ok(())
                }
            }
            Step::ExpectCaptured(text) => {
                let tree = target.tree();
                let window = scenario.captured_window(&tree, MAIN_WINDOW);
                let shown = tree
                    .showing(text)
                    .into_iter()
                    .any(|id| !tree.effectively_hidden(id) && tree.window_of(id) == Some(window));
                if shown {
                    Ok(())
                } else {
                    Err(format!(
                        "window {}, which the capture takes, does not show {text:?}",
                        window.0
                    ))
                }
            }
            Step::ExpectCapturedAtMost { width, height } => {
                let tree = target.tree();
                let window = scenario.captured_window(&tree, MAIN_WINDOW);
                match tree.windows.iter().find(|w| w.id == window) {
                    None => Err(format!("there is no window {} to capture", window.0)),
                    Some(w) if w.width > width + 0.5 || w.height > height + 0.5 => Err(format!(
                        "window {}, which the capture takes, is {}x{}, more than {width}x{height}",
                        window.0, w.width, w.height
                    )),
                    Some(_) => Ok(()),
                }
            }
            Step::ScrollTable {
                target: locator,
                top,
            } => locator
                .resolve(&target.tree())
                .and_then(|id| crate::logical_rows::scroll_table(&mut *target, id, *top)),
            Step::ExpectTableRows {
                target: locator,
                rows,
            } => (|| {
                let id = locator.resolve(&target.tree())?;
                let have: Vec<(u32, String)> = target
                    .table_rows(id)?
                    .into_iter()
                    .map(|r| (r.index, r.title))
                    .collect();
                if have == *rows {
                    Ok(())
                } else {
                    Err(format!("expected table rows {rows:?}, found {have:?}"))
                }
            })(),
            Step::ExpectTableSelection {
                target: locator,
                ranges,
                lead,
            } => (|| {
                let id = locator.resolve(&target.tree())?;
                let have = target.table_selection(id)?;
                let have_ranges: Vec<(u32, u32)> =
                    have.ranges.iter().map(|r| (r.first, r.count)).collect();
                if have_ranges == *ranges && have.lead == *lead {
                    Ok(())
                } else {
                    Err(format!(
                        "expected the selection {ranges:?} with lead {lead:?}, found \
                         {have_ranges:?} with lead {:?}",
                        have.lead
                    ))
                }
            })(),
            Step::ExpectLastFrame {
                target: locator,
                rows,
            } => (|| {
                let id = locator.resolve(&target.tree())?;
                let frame = target
                    .presented(id)?
                    .pop()
                    .ok_or_else(|| format!("{id} drew no frame since the last frame step"))?;
                let have: Vec<Option<String>> = frame
                    .rows
                    .iter()
                    .map(|r| r.id.map(|_| r.title.clone()))
                    .collect();
                if have == *rows {
                    Ok(())
                } else {
                    Err(format!("expected a last frame of {rows:?}, found {have:?}"))
                }
            })(),
            Step::ExpectNoPlaceholder { target: locator } => (|| {
                let id = locator.resolve(&target.tree())?;
                let frames = target.presented(id)?;
                let bad: Vec<String> = frames
                    .iter()
                    .enumerate()
                    .flat_map(|(n, f)| {
                        f.rows
                            .iter()
                            .filter(|r| r.id.is_none())
                            .map(move |r| format!("frame {n} row {}", r.index))
                    })
                    .collect();
                if bad.is_empty() {
                    Ok(())
                } else {
                    Err(format!(
                        "{} of {} frames showed a placeholder: {}",
                        frames
                            .iter()
                            .filter(|f| f.rows.iter().any(|r| r.id.is_none()))
                            .count(),
                        frames.len(),
                        bad.join(", ")
                    ))
                }
            })(),
            Step::ExpectCellRows {
                target: locator,
                rows,
            } => (|| {
                let id = locator.resolve(&target.tree())?;
                let have = target.cells(id)?.rows;
                if have == *rows {
                    Ok(())
                } else {
                    Err(format!("expected the lines {rows:?}, found {have:?}"))
                }
            })(),
            Step::ExpectCellText {
                target: locator,
                text,
            } => (|| {
                let id = locator.resolve(&target.tree())?;
                let have = target.cell_text(id)?;
                if have == *text {
                    Ok(())
                } else {
                    Err(format!("expected the text {text:?}, found {have:?}"))
                }
            })(),
            Step::ExpectCellLine {
                target: locator,
                line,
            } => (|| {
                let id = locator.resolve(&target.tree())?;
                let have = target.cells(id)?.rows;
                if have.iter().any(|row| row.trim_end_matches(' ') == line) {
                    Ok(())
                } else {
                    Err(format!("expected a line {line:?}, found {have:?}"))
                }
            })(),
            Step::ClickRow {
                list,
                key,
                modifiers,
            } => list
                .resolve(&target.tree())
                .and_then(|id| crate::logical_rows::click_row(&mut *target, id, key, *modifiers)),
            Step::ExpectRowState { list, key, state } => (|| {
                let id = list.resolve(&target.tree())?;
                let have = crate::logical_rows::row_state(&*target, id, key)?;
                if have == *state {
                    Ok(())
                } else {
                    Err(format!("expected row {key:?} {state:?}, found {have:?}"))
                }
            })(),
            Step::ExpectRowsInView { list, keys } => (|| {
                let id = list.resolve(&target.tree())?;
                let have = crate::logical_rows::rows_in_view(&*target, id)?;
                if have == *keys {
                    Ok(())
                } else {
                    Err(format!("expected rows {keys:?} in view, found {have:?}"))
                }
            })(),
            Step::ExpectTopRowsInView { list, keys } => (|| {
                let id = list.resolve(&target.tree())?;
                let have = crate::logical_rows::rows_in_view(&*target, id)?;
                if have.starts_with(keys) {
                    Ok(())
                } else {
                    Err(format!(
                        "expected rows {keys:?} first in view, found {have:?}"
                    ))
                }
            })(),
            Step::ExpectEndRowsInView { list, keys } => (|| {
                let id = list.resolve(&target.tree())?;
                crate::logical_rows::at_the_end(&*target, id, keys)
            })(),
            Step::ExpectTextByReturnKey {
                target: locator,
                default_button,
                focused_control,
            } => {
                let want = match target.return_key() {
                    ReturnKey::FocusedControl => focused_control,
                    _ => default_button,
                };
                let (tree, want) = (target.tree(), Expect::Text(want.clone()));
                (locator.resolve(&tree)).and_then(|id| want.check_in(&tree, id))
            }
            Step::ContextClickRow { list, key } => list
                .resolve(&target.tree())
                .and_then(|id| crate::logical_rows::context_click_row(&mut *target, id, key)),
            Step::PressRow { list, key } => list
                .resolve(&target.tree())
                .and_then(|id| crate::logical_rows::press_row(&mut *target, id, key)),
            Step::ExpectNoContextMenu { window } => {
                target
                    .context_menu_items(*window)
                    .and_then(|have| match have {
                        None => Ok(()),
                        Some(have) => Err(format!(
                            "expected no context menu in window {}, but it shows {have:?}",
                            window.0
                        )),
                    })
            }
            Step::Capture { name, window } => {
                let tree = target.tree();
                let window = &scenario.captured_window(&tree, *window);
                match tree.windows.iter().find(|w| w.id == *window) {
                    None => Err(format!("there is no window {} to capture", window.0)),
                    Some(w) if !w.verified => Err(format!(
                        "this target cannot read window {} back from the native window, \
                         so capture {name:?} cannot be verified",
                        window.0
                    )),
                    Some(_) => {
                        // Capture first (the target settles the window),
                        // then read the layout: both from the same state.
                        let (image, no_image) = match target.capture(*window, scenario.motion) {
                            Ok(image) => (Some(image), None),
                            Err(why) => (None, Some(why)),
                        };
                        let mut layout = target.tree().render_window(*window);
                        // Alerts and menus are not widgets: list the ones on
                        // screen.
                        for title in target.alert_titles(*window).unwrap_or_default() {
                            layout.push_str(&format!("  alert {title:?}\n"));
                        }
                        if let Ok(Some(items)) = target.context_menu_items(*window) {
                            layout.push_str(&format!("  context menu {items:?}\n"));
                        }
                        // A cell grid draws its cells in one view: list each
                        // row's text and paints (WAVE6.md §6.9), where the
                        // target reads them back.
                        let tree = target.tree();
                        for node in tree.in_order() {
                            let grid = node
                                .state
                                .as_ref()
                                .is_some_and(|w| w.kind == WidgetKind::CellGrid);
                            if !grid || tree.window_of(node.id) != Some(*window) {
                                continue;
                            }
                            if let Ok(cells) = target.cells(node.id) {
                                layout.push_str(&crate::visual::cells_layout(node.id, &cells));
                            }
                        }
                        report.captures.push(crate::visual::Capture {
                            name: name.clone(),
                            layout,
                            image,
                            no_image,
                        });
                        Ok(())
                    }
                }
            }
            Step::ExpectAbsent { target: locator } => match locator.resolve(&target.tree()) {
                Ok(id) => Err(format!(
                    "expected nothing to match {locator}, but {id} matches it"
                )),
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
        if outcome.is_ok() {
            target.wait_for_pages();
        }
        // The comparison is checked even when the step failed: a step
        // failure (a missing hook, say) must not hide that the platform also
        // disagrees with the reference, so the mismatch decides the kind.
        let problems = target.tree().problems;
        if let Err(message) = outcome {
            return Err(if problems.is_empty() {
                let kind = FailureKind::of_message(&message);
                fail(target, message, kind)
            } else {
                let kind = FailureKind::of_problems(
                    &problems.iter().map(String::as_str).collect::<Vec<_>>(),
                );
                fail(
                    target,
                    format!("{}\nand the step failed: {message}", problems.join("\n")),
                    kind,
                )
            });
        }
        if !problems.is_empty() {
            let kind =
                FailureKind::of_problems(&problems.iter().map(String::as_str).collect::<Vec<_>>());
            return Err(fail(target, problems.join("\n"), kind));
        }
    }
    if let Some((step, button)) = scenario.left_pressed() {
        return Err(ScenarioError {
            scenario: scenario.name.clone(),
            step,
            description: scenario.steps[step].to_string(),
            message: format!(
                "the scenario ends with the {button:?} button still down: let go of it \
                 (`pointer_up`), or declare that it means to (`Scenario::ends_pressed`)"
            ),
            kind: FailureKind::Other,
            tree: target.tree().render(),
        });
    }
    Ok(report)
}

/// A context menu's top-level items as [`Step::ExpectContextMenu`] lists
/// them: items by title, a submenu by its title and ` ▸`, no separators.
pub(crate) fn menu_items(menu: &aluminium_core::protocol::NativeMenu) -> Vec<String> {
    menu.entries
        .iter()
        .filter_map(|entry| match entry {
            aluminium_core::protocol::NativeMenuEntry::Item(item) => Some(item.title.clone()),
            aluminium_core::protocol::NativeMenuEntry::Submenu(menu) => {
                Some(format!("{} ▸", menu.title))
            }
            _ => None,
        })
        .collect()
}
