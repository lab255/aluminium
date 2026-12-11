//! The reconciler oracle: incremental updates must leave the same native
//! tree as mounting the final view fresh.
//!
//! A case is a random [`Model`] (a view tree, plus the contents of a few
//! keyed lists and nested `Dyn`s it refers to) and a random sequence of
//! [`Change`]s. The app built from the model has a hidden step button whose
//! click applies the next change through a signal, so each change goes
//! through the real event path and the reconciler:
//!
//! * [`Change::Root`] rebuilds the whole tree (positional reconcile,
//!   cascading into nested `Dyn` and keyed hosts);
//! * [`Change::List`] re-runs one keyed list (keyed reconcile: inserts,
//!   removals, reorders);
//! * [`Change::Dyn`] re-runs one nested `Dyn` (positional reconcile at
//!   depth).
//!
//! Trees may also contain [`Node::Themed`] scopes (WS-2A's `ThemeScope`)
//! and accent-coloured widgets, so a rebuild inside a scope must resolve
//! the accent through it, exactly as a fresh mount does.
//!
//! After every change, the headless tree (validated against the contract on
//! every batch) is compared with a fresh [`HeadlessUi`] mounted from the
//! updated model. The comparison is structural, because widget ids differ
//! between the two: per native parent, children are compared in native
//! sibling order (which the contract requires to be document order, and
//! `HeadlessUi` checks after every batch), and every field the headless
//! backend records must be equal.
//!
//! The comparison is strict: native order, every prop and every frame.

use aluminium_core::headless::{FakeWidget, HeadlessUi};
use aluminium_core::prelude::*;
use aluminium_core::reactive::{create_scope, dispose_scope, run_in_scope, Scope};
use aluminium_core::{NativeParent, Rect, WidgetId, WindowId};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestCaseError, TestError, TestRunner};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::rc::Rc;

/// How many keyed lists and nested `Dyn`s a model provides.
pub const SLOTS: usize = 2;

/// The hidden button that applies the next change.
pub const STEP_LABEL: &str = "\u{27f3} oracle step";

/// A view tree with static props.
#[derive(Clone, PartialEq, Debug)]
pub enum Node {
    Column {
        gap: u8,
        children: Vec<Node>,
    },
    Row {
        gap: u8,
        children: Vec<Node>,
    },
    Scroll(Box<Node>),
    Surface {
        /// A gray level, or [`ACCENT`] for the theme's accent token.
        background: Option<u8>,
        children: Vec<Node>,
    },
    Label {
        text: &'static str,
        bold: bool,
        size: Option<u8>,
        /// A gray level, or [`ACCENT`] for the theme's accent token.
        color: Option<u8>,
        wrap: bool,
    },
    Button {
        text: &'static str,
        enabled: bool,
    },
    Checkbox {
        text: &'static str,
        checked: bool,
    },
    Switch {
        checked: bool,
    },
    TextInput {
        text: &'static str,
        placeholder: &'static str,
    },
    TextArea {
        text: &'static str,
    },
    Slider {
        value: u8,
    },
    Progress {
        value: u8,
        indeterminate: bool,
    },
    Select {
        items: Vec<&'static str>,
        selected: usize,
    },
    Radio {
        items: Vec<&'static str>,
        selected: usize,
    },
    Number {
        value: i8,
        step: u8,
    },
    Divider,
    Spacer {
        fixed: Option<u8>,
    },
    /// A `Dyn` whose builder returns this subtree (built once per mount).
    Dyn(Box<Node>),
    /// A `ThemeScope` whose accent is `Rgba::rgb(accent, 0, 0)` around
    /// `child`. Accent-coloured widgets inside resolve through it, including
    /// those a nested `Dyn` or keyed list rebuilds.
    Themed {
        accent: u8,
        child: Box<Node>,
    },
    /// The keyed list in slot `n` of the model.
    KeyedSlot(usize),
    /// The nested `Dyn` reading slot `n` of the model.
    DynSlot(usize),
}

/// Items of a keyed list: unique keys, each with a row.
pub type KeyedItems = Vec<(u8, Node)>;

/// Everything the oracle app shows.
#[derive(Clone, PartialEq, Debug)]
pub struct Model {
    pub root: Node,
    pub lists: [KeyedItems; SLOTS],
    pub dyns: [Node; SLOTS],
}

/// One incremental update.
#[derive(Clone, PartialEq, Debug)]
pub enum Change {
    Root(Node),
    List(usize, KeyedItems),
    Dyn(usize, Node),
}

impl Model {
    pub fn apply(&mut self, change: &Change) {
        match change {
            Change::Root(node) => self.root = node.clone(),
            Change::List(slot, items) => self.lists[*slot] = items.clone(),
            Change::Dyn(slot, node) => self.dyns[*slot] = node.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// Building the app

thread_local! {
    static NEXT: RefCell<Option<Change>> = const { RefCell::new(None) };
    /// [`CaseOptions::cleanup_fault`] for the case running on this thread.
    static CLEANUP_FAULT: std::cell::Cell<Option<fn()>> = const { std::cell::Cell::new(None) };
}

struct Slots {
    lists: Vec<Signal<Rc<KeyedItems>>>,
    dyns: Vec<Signal<Rc<Node>>>,
}

thread_local! {
    static LIVE_MOUNTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Slots {
    fn new(lists: Vec<Signal<Rc<KeyedItems>>>, dyns: Vec<Signal<Rc<Node>>>) -> Self {
        LIVE_MOUNTS.with(|n| n.set(n.get() + 1));
        Slots { lists, dyns }
    }
}

/// The slots live as long as the reactive scope of the window that built
/// them, so counting them counts mounted oracle windows.
impl Drop for Slots {
    fn drop(&mut self) {
        LIVE_MOUNTS.with(|n| n.set(n.get() - 1));
    }
}

/// How many oracle windows on this thread still hold live reactive state.
/// Zero after every [`check_case`] and [`run`], whether they pass or fail:
/// each mount is torn down by closing its window.
pub fn live_mounts() -> usize {
    LIVE_MOUNTS.with(std::cell::Cell::get)
}

const TEXTS: &[&str] = &["", "a", "bb", "Ok", "Cancel", "a b c d e f g h"];

/// In [`Node::Label`]'s `color` and [`Node::Surface`]'s `background`: use
/// [`ColorToken::Accent`], which resolves through the enclosing theme.
pub const ACCENT: u8 = 1;

fn gray(level: u8) -> Rgba {
    Rgba::rgb(level, level, level)
}

/// A gray level, or the accent token for [`ACCENT`].
fn shade(level: u8) -> Color {
    if level == ACCENT {
        ColorToken::Accent.into()
    } else {
        gray(level).into()
    }
}

/// The oracle app for `model`: a step button above the model's tree.
pub fn app(model: &Model) -> App {
    let model = model.clone();
    App::new().window(
        Window::new("oracle", move || {
            let root = signal(Rc::new(model.root.clone()));
            let slots = Rc::new(Slots::new(
                model
                    .lists
                    .iter()
                    .map(|items| signal(Rc::new(items.clone())))
                    .collect(),
                model
                    .dyns
                    .iter()
                    .map(|node| signal(Rc::new(node.clone())))
                    .collect(),
            ));
            let on_step = slots.clone();
            let build_slots = slots.clone();
            Column::new()
                .child(Button::new(STEP_LABEL).on_click(move || {
                    match NEXT.with(|next| next.borrow_mut().take()) {
                        Some(Change::Root(node)) => root.set(Rc::new(node)),
                        Some(Change::List(slot, items)) => on_step.lists[slot].set(Rc::new(items)),
                        Some(Change::Dyn(slot, node)) => on_step.dyns[slot].set(Rc::new(node)),
                        None => {}
                    }
                }))
                .child(Dyn::new(move || build(&root.get(), &build_slots)))
                .into()
        })
        .size(480.0, 360.0),
    )
}

fn build(node: &Node, slots: &Rc<Slots>) -> View {
    match node {
        Node::Column { gap, children } => Column::new()
            .gap(f32::from(*gap))
            .children(children.iter().map(|c| build(c, slots)))
            .into(),
        Node::Row { gap, children } => Row::new()
            .gap(f32::from(*gap))
            .children(children.iter().map(|c| build(c, slots)))
            .into(),
        Node::Scroll(content) => {
            if let Some(fault) = CLEANUP_FAULT.with(std::cell::Cell::get) {
                // Runs when the scope that built this scroll is disposed,
                // which closing its window does.
                on_cleanup(fault);
            }
            Scroll::new(build(content, slots)).into()
        }
        Node::Surface {
            background,
            children,
        } => {
            let mut surface = Surface::new().padding(4.0);
            if let Some(level) = background {
                surface = surface.background(shade(*level));
            }
            surface
                .children(children.iter().map(|c| build(c, slots)))
                .into()
        }
        Node::Label {
            text,
            bold,
            size,
            color,
            wrap,
        } => {
            let mut label = Text::new(*text);
            if *bold {
                label = label.bold();
            }
            if let Some(size) = size {
                label = label.font_size(f32::from(*size));
            }
            if let Some(level) = color {
                label = label.color(shade(*level));
            }
            if *wrap {
                label = label.wrap();
            }
            label.into()
        }
        Node::Button { text, enabled } => {
            let enabled = *enabled;
            Button::new(*text).enabled(move || enabled).into()
        }
        Node::Checkbox { text, checked } => {
            let checked = *checked;
            Checkbox::new(*text).checked(move || checked).into()
        }
        Node::Switch { checked } => {
            let checked = *checked;
            Switch::new().checked(move || checked).into()
        }
        Node::TextInput { text, placeholder } => {
            let text = *text;
            TextInput::new()
                .text(move || text.to_string())
                .placeholder(*placeholder)
                .into()
        }
        Node::TextArea { text } => {
            let text = *text;
            TextArea::new().text(move || text.to_string()).into()
        }
        Node::Slider { value } => {
            let value = f64::from(*value);
            Slider::new(0.0, 100.0).value(move || value).into()
        }
        Node::Progress {
            value,
            indeterminate,
        } => {
            let (value, indeterminate) = (f64::from(*value) / 100.0, *indeterminate);
            ProgressBar::new()
                .value(move || value)
                .indeterminate(move || indeterminate)
                .into()
        }
        Node::Select { items, selected } => {
            let selected = *selected;
            Select::new(items.iter().copied())
                .selected(move || selected)
                .into()
        }
        Node::Radio { items, selected } => {
            let selected = *selected;
            RadioGroup::new(items.iter().copied())
                .selected(move || selected)
                .into()
        }
        Node::Number { value, step } => {
            let value = f64::from(*value);
            NumberInput::new(-5.0, 5.0)
                .step(f64::from(*step))
                .value(move || value)
                .into()
        }
        Node::Divider => Divider::new().into(),
        Node::Spacer { fixed: None } => Spacer::new().into(),
        Node::Spacer { fixed: Some(size) } => Spacer::fixed(f32::from(*size)).into(),
        Node::Dyn(inner) => {
            let (inner, slots) = ((**inner).clone(), slots.clone());
            Dyn::new(move || build(&inner, &slots)).into()
        }
        Node::Themed { accent, child } => {
            let accent = Rgba::rgb(*accent, 0, 0);
            ThemeScope::modify(
                move |theme| theme.colors.accent = accent.into(),
                build(child, slots),
            )
            .into()
        }
        Node::KeyedSlot(slot) => {
            let items = slots.lists[*slot];
            let slots = slots.clone();
            list_keyed(
                move || (*items.get()).clone(),
                |(key, _)| *key,
                move |_, (_, row)| build(row, &slots),
            )
        }
        Node::DynSlot(slot) => {
            let node = slots.dyns[*slot];
            let slots = slots.clone();
            Dyn::new(move || build(&node.get(), &slots)).into()
        }
    }
}

// ---------------------------------------------------------------------------
// Generating cases

fn text() -> impl Strategy<Value = &'static str> {
    prop::sample::select(TEXTS)
}

fn items() -> impl Strategy<Value = Vec<&'static str>> {
    prop::collection::vec(prop::sample::select(&["x", "y", "zz", "w w"][..]), 0..4)
}

fn leaf() -> impl Strategy<Value = Node> {
    prop_oneof![
        (
            text(),
            any::<bool>(),
            prop::option::of(prop::sample::select(&[10u8, 13, 20][..])),
            prop::option::of(prop::sample::select(&[0u8, 128, ACCENT][..])),
            any::<bool>(),
        )
            .prop_map(|(text, bold, size, color, wrap)| Node::Label {
                text,
                bold,
                size,
                color,
                wrap
            }),
        (text(), any::<bool>()).prop_map(|(text, enabled)| Node::Button { text, enabled }),
        (text(), any::<bool>()).prop_map(|(text, checked)| Node::Checkbox { text, checked }),
        any::<bool>().prop_map(|checked| Node::Switch { checked }),
        (text(), text()).prop_map(|(text, placeholder)| Node::TextInput { text, placeholder }),
        text().prop_map(|text| Node::TextArea { text }),
        prop::sample::select(&[0u8, 50, 100][..]).prop_map(|value| Node::Slider { value }),
        (prop::sample::select(&[0u8, 40][..]), any::<bool>()).prop_map(|(value, indeterminate)| {
            Node::Progress {
                value,
                indeterminate,
            }
        }),
        (items(), 0usize..4).prop_map(|(items, selected)| Node::Select { items, selected }),
        (items(), 0usize..4).prop_map(|(items, selected)| Node::Radio { items, selected }),
        (-7i8..7, 1u8..3).prop_map(|(value, step)| Node::Number { value, step }),
        Just(Node::Divider),
        prop::option::of(prop::sample::select(&[0u8, 8][..]))
            .prop_map(|fixed| Node::Spacer { fixed }),
    ]
}

/// A tree. With `slots`, leaves may also be keyed-list and `Dyn` slot
/// references; slot contents are generated without them, so slots never
/// refer to themselves.
pub fn tree(slots: bool) -> BoxedStrategy<Node> {
    let leaves = if slots {
        prop_oneof![
            6 => leaf(),
            1 => (0..SLOTS).prop_map(Node::KeyedSlot),
            1 => (0..SLOTS).prop_map(Node::DynSlot),
        ]
        .boxed()
    } else {
        leaf().boxed()
    };
    leaves
        .prop_recursive(3, 24, 4, |inner| {
            let children = prop::collection::vec(inner.clone(), 0..4);
            prop_oneof![
                (0u8..2, children.clone()).prop_map(|(gap, children)| Node::Column {
                    gap: gap * 8,
                    children
                }),
                (0u8..2, children.clone()).prop_map(|(gap, children)| Node::Row {
                    gap: gap * 8,
                    children
                }),
                inner.clone().prop_map(|n| Node::Scroll(Box::new(n))),
                (
                    prop::option::of(prop::sample::select(&[200u8, 240, ACCENT][..])),
                    prop::collection::vec(inner.clone(), 0..3)
                )
                    .prop_map(|(background, children)| Node::Surface {
                        background,
                        children
                    }),
                inner.clone().prop_map(|n| Node::Dyn(Box::new(n))),
                (prop::sample::select(&[60u8, 200][..]), inner).prop_map(|(accent, n)| {
                    Node::Themed {
                        accent,
                        child: Box::new(n),
                    }
                }),
            ]
        })
        .boxed()
}

/// Keyed-list items with unique keys, in random order.
pub fn keyed_items() -> impl Strategy<Value = KeyedItems> {
    prop::collection::vec((0u8..8, tree(false)), 0..5).prop_map(|mut items| {
        let mut seen = Vec::new();
        items.retain(|(key, _)| {
            let fresh = !seen.contains(key);
            seen.push(*key);
            fresh
        });
        items
    })
}

pub fn model() -> impl Strategy<Value = Model> {
    (
        tree(true),
        [keyed_items(), keyed_items()],
        [tree(false), tree(false)],
    )
        .prop_map(|(root, lists, dyns)| Model { root, lists, dyns })
}

pub fn change() -> impl Strategy<Value = Change> {
    prop_oneof![
        2 => tree(true).prop_map(Change::Root),
        3 => (0..SLOTS, keyed_items()).prop_map(|(slot, items)| Change::List(slot, items)),
        2 => (0..SLOTS, tree(false)).prop_map(|(slot, node)| Change::Dyn(slot, node)),
    ]
}

// ---------------------------------------------------------------------------
// Checking

/// Where a widget was before a step: its native parent, frame and scroll
/// extent.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Placement {
    pub parent: NativeParent,
    pub frame: Rect,
    pub scroll_content: Option<(f32, f32)>,
}

/// Fault injection for testing the oracle itself: called on the incremental
/// tree after every step, with each widget's placement before the step.
pub type Perturb = fn(&mut HeadlessUi, &HashMap<WidgetId, Placement>);

/// How [`check_case`] runs.
#[derive(Clone, Copy, Debug, Default)]
pub struct CaseOptions {
    pub perturb: Option<Perturb>,
    /// Test-only fault injection: the oracle app registers this with
    /// `on_cleanup` in every `Scroll` it builds, so it runs when that
    /// window closes. A panicking hook models a core cleanup bug, which
    /// must fail the case and must not leak mounts silently.
    pub cleanup_fault: Option<fn()>,
}

/// One mount: a reactive scope created *before* the UI is built, and the UI
/// once construction succeeds. The core parents each window's scope to the
/// current scope, so this scope owns every signal, effect and child scope
/// the mount creates, even if construction panics half-way.
struct Mount {
    scope: Scope,
    ui: Option<HeadlessUi>,
}

/// The mounts a case has open. Each is torn down when the case ends, on
/// every path: success, a mismatch, or a panic (a contract violation, also
/// during construction), which is also every attempt proptest makes while
/// shrinking. Without it, every case's signals, effects and scopes would
/// stay registered on the test thread.
#[derive(Default)]
struct Mounts(Vec<Mount>);

impl Mounts {
    /// Mount `model`. The mount is registered for teardown before anything
    /// that can panic runs.
    fn mount(&mut self, model: &Model) -> usize {
        let (scope, ()) = create_scope(|| ());
        self.0.push(Mount { scope, ui: None });
        let index = self.0.len() - 1;
        // Catch inside the scope so `run_in_scope` restores the current
        // scope even when construction panics; then re-raise.
        let built = run_in_scope(scope, || {
            catch_unwind(AssertUnwindSafe(|| HeadlessUi::new(app(model))))
        });
        match built {
            Ok(ui) => self.0[index].ui = Some(ui),
            Err(payload) => resume_unwind(payload),
        }
        index
    }

    fn ui(&self, index: usize) -> &HeadlessUi {
        self.0[index].ui.as_ref().expect("mounted")
    }

    fn ui_mut(&mut self, index: usize) -> &mut HeadlessUi {
        self.0[index].ui.as_mut().expect("mounted")
    }

    fn close_last(&mut self) -> Result<(), String> {
        match self.0.pop() {
            Some(mount) => tear_down(mount),
            None => Ok(()),
        }
    }

    /// Tear down every mount, even after one fails; returns the first
    /// failure.
    fn close_all(&mut self) -> Result<(), String> {
        let mut first = Ok(());
        while !self.0.is_empty() {
            let result = self.close_last();
            if first.is_ok() {
                first = result;
            }
        }
        first
    }
}

/// Close every open window, then dispose the mount's scope, which frees
/// whatever closing did not (everything, if construction panicked). Both
/// always run; a panic in either is caught and returned, and [`check_case`]
/// decides whether it fails the case.
fn tear_down(mount: Mount) -> Result<(), String> {
    let mut result = Ok(());
    if let Some(mut ui) = mount.ui {
        // Dropping the UI runs core cleanup too, so it happens in here.
        result = catch_unwind(AssertUnwindSafe(move || {
            let mut open: Vec<WindowId> = ui
                .windows
                .iter()
                .filter(|(_, w)| w.open)
                .map(|(id, _)| *id)
                .collect();
            open.sort();
            for window in open {
                ui.request_close(window);
            }
            drop(ui);
        }))
        .map_err(|payload| format!("closing a window panicked: {}", panic_message(payload)));
    }
    let disposed = catch_unwind(AssertUnwindSafe(|| dispose_scope(mount.scope)))
        .map_err(|payload| format!("disposing a mount panicked: {}", panic_message(payload)));
    result.and(disposed)
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "panic with a non-string payload".to_string())
}

/// Apply `changes` one by one through the step button and compare the
/// headless tree with a fresh mount after each: structure, every prop and
/// every frame must be equal. A contract violation (a panic inside
/// `HeadlessUi`) is reported as a failure like any other. Every mount is
/// torn down before this returns, whatever the outcome.
///
/// Teardown is part of the case. If the trees matched, a panic while
/// tearing down fails the case, and so does any oracle mount the case
/// leaves live on this thread. If the case had already failed, that
/// failure is reported: a contract violation can leave a UI that its own
/// teardown rejects.
pub fn check_case(initial: &Model, changes: &[Change], options: CaseOptions) -> Result<(), String> {
    let live_before = live_mounts();
    let previous_fault = CLEANUP_FAULT.with(|f| f.replace(options.cleanup_fault));
    let mut mounts = Mounts::default();
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        compare_steps(&mut mounts, initial, changes, options)
    }))
    .unwrap_or_else(|payload| Err(panic_message(payload)));
    let teardown = mounts.close_all();
    CLEANUP_FAULT.with(|f| f.set(previous_fault));
    outcome?;
    match teardown_problems(teardown, live_before) {
        None => Ok(()),
        Some(problems) => Err(format!("the trees matched, but {problems}")),
    }
}

/// What went wrong in a teardown: its error, and any oracle mounts on this
/// thread beyond the `live_before` there were when the torn-down mounts were
/// made. `None` if nothing did.
fn teardown_problems(teardown: Result<(), String>, live_before: usize) -> Option<String> {
    let mut problems = Vec::new();
    if let Err(error) = teardown {
        problems.push(format!("tearing down failed: {error}"));
    }
    let leaked = live_mounts().saturating_sub(live_before);
    if leaked > 0 {
        problems.push(format!(
            "{leaked} oracle mount(s) are still live after teardown"
        ));
    }
    (!problems.is_empty()).then(|| problems.join("; "))
}

fn compare_steps(
    mounts: &mut Mounts,
    initial: &Model,
    changes: &[Change],
    options: CaseOptions,
) -> Result<(), String> {
    let incremental = mounts.mount(initial);
    let step = mounts
        .ui(incremental)
        .find_by_text(STEP_LABEL)
        .ok_or("the oracle app has no step button")?;
    let mut model = initial.clone();
    for (index, change) in changes.iter().enumerate() {
        let before = placements(mounts.ui(incremental));
        model.apply(change);
        NEXT.with(|next| *next.borrow_mut() = Some(change.clone()));
        mounts.ui_mut(incremental).click_id(step);
        if let Some(perturb) = options.perturb {
            perturb(mounts.ui_mut(incremental), &before);
        }
        let live_before_fresh = live_mounts();
        let fresh = mounts.mount(&model);
        let difference = compare(mounts.ui(incremental), mounts.ui(fresh));
        let closed = mounts.close_last();
        if let Some(difference) = difference {
            return Err(format!(
                "after change {index} ({change:?}) the incremental tree differs from a fresh \
                 mount{difference}"
            ));
        }
        if let Some(problems) = teardown_problems(closed, live_before_fresh) {
            return Err(format!(
                "after change {index} ({change:?}) the trees matched, but for the fresh mount \
                 {problems}"
            ));
        }
    }
    Ok(())
}

/// Every widget's placement, by id.
pub fn placements(ui: &HeadlessUi) -> HashMap<WidgetId, Placement> {
    ui.widgets
        .iter()
        .map(|(id, w)| {
            (
                *id,
                Placement {
                    parent: w.parent,
                    frame: w.frame,
                    scroll_content: w.scroll_content,
                },
            )
        })
        .collect()
}

/// `None` if the trees are equal; otherwise a description of how they
/// differ, with both trees.
fn compare(incremental: &HeadlessUi, fresh: &HeadlessUi) -> Option<String> {
    let (inc, fr) = (canonical(incremental), canonical(fresh));
    if inc == fr {
        return None;
    }
    let layout_only = canonical_without_layout(incremental) == canonical_without_layout(fresh);
    Some(format!(
        "{}\n--- incremental\n{inc}--- fresh\n{fr}",
        if layout_only { " in layout only" } else { "" }
    ))
}

/// The headless tree in a form that ignores widget ids.
pub fn canonical(ui: &HeadlessUi) -> String {
    render_canonical(ui, true)
}

/// [`canonical`] without frames and scroll extents.
pub fn canonical_without_layout(ui: &HeadlessUi) -> String {
    render_canonical(ui, false)
}

fn render_canonical(ui: &HeadlessUi, layout: bool) -> String {
    let mut windows: Vec<_> = ui.windows.iter().collect();
    windows.sort_by_key(|(id, _)| **id);
    let mut out = String::new();
    for (id, w) in windows {
        let _ = writeln!(
            out,
            "window {:?} {}x{} open={}",
            w.title, w.width, w.height, w.open
        );
        for child in subtrees(ui, NativeParent::Window(*id), layout) {
            push_indented(&mut out, &child, 1);
        }
    }
    out
}

fn push_indented(out: &mut String, block: &str, depth: usize) {
    for line in block.lines() {
        let _ = writeln!(out, "{}{line}", "  ".repeat(depth));
    }
}

/// Each child of `parent`, in native order, rendered with its own subtree.
fn subtrees(ui: &HeadlessUi, parent: NativeParent, layout: bool) -> Vec<String> {
    ui.native_children(parent)
        .into_iter()
        .map(|id| block(ui, id, &ui.widgets[&id], layout))
        .collect()
}

/// One widget and its nested subtrees.
fn block(ui: &HeadlessUi, id: WidgetId, w: &FakeWidget, layout: bool) -> String {
    let mut block = describe(w, layout);
    block.push('\n');
    for nested in [
        NativeParent::ScrollContent(id),
        NativeParent::SurfaceContent(id),
    ] {
        for child in subtrees(ui, nested, layout) {
            push_indented(&mut block, &child, 1);
        }
    }
    block
}

/// Every field the headless backend records, except ids and order (and
/// layout, unless `layout`).
fn describe(w: &FakeWidget, layout: bool) -> String {
    let geometry = if layout {
        format!("frame={:?} scroll_content={:?} ", w.frame, w.scroll_content)
    } else {
        String::new()
    };
    format!(
        "{:?} {geometry}has_frame={} text={:?} placeholder={:?} checked={} value={} \
         range={}..{} enabled={} font_size={:?} bold={} wrap={} align={:?} text_color={:?} \
         source={:?} symbol={:?} image_tint={:?} fit={:?} \
         indeterminate={} items={:?} selected={} step={} background={:?} border_color={:?} \
         border_width={} corner_radius={} material={:?} font_family={:?}",
        w.kind,
        w.has_frame,
        w.text,
        w.placeholder,
        w.checked,
        w.value,
        w.min,
        w.max,
        w.enabled,
        w.font_size,
        w.bold,
        w.wrap,
        w.align,
        w.text_color,
        w.source,
        w.symbol,
        w.image_tint,
        w.fit,
        w.indeterminate,
        w.items,
        w.selected,
        w.step,
        w.background,
        w.border_color,
        w.border_width,
        w.corner_radius,
        w.material,
        w.font_family,
    )
}

/// Oracle settings.
#[derive(Clone, Copy, Debug)]
pub struct OracleConfig {
    pub cases: u32,
    pub seed: u64,
    /// Maximum number of changes per case.
    pub max_changes: usize,
    /// Fault injection, for testing the oracle itself.
    pub perturb: Option<Perturb>,
    /// See [`CaseOptions::cleanup_fault`].
    pub cleanup_fault: Option<fn()>,
}

/// What a passing run saw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub cases: u32,
}

/// Default number of cases; `ALUMINIUM_ORACLE_CASES` overrides it.
pub const DEFAULT_CASES: u32 = 1_000;
/// Default RNG seed, fixed so CI is reproducible; `ALUMINIUM_ORACLE_SEED`
/// overrides it to explore new cases.
pub const DEFAULT_SEED: u64 = 0xA1_0017_0001;

impl OracleConfig {
    /// The defaults, with environment overrides applied.
    pub fn from_env() -> Self {
        let parse = |name: &str| std::env::var(name).ok().and_then(|v| v.trim().parse().ok());
        OracleConfig {
            cases: parse("ALUMINIUM_ORACLE_CASES")
                .map(|v: u64| v as u32)
                .unwrap_or(DEFAULT_CASES),
            seed: parse("ALUMINIUM_ORACLE_SEED").unwrap_or(DEFAULT_SEED),
            max_changes: 6,
            perturb: None,
            cleanup_fault: None,
        }
    }
}

/// Name of the threads [`run`] checks cases on.
const CASE_THREAD: &str = "aluminium-oracle-case";

/// Run `f` on a fresh thread, and so on a fresh thread-local reactive
/// runtime. The runtime does not restore its bookkeeping (batch depth,
/// flushing, current observer and scope) when a panic unwinds through it,
/// so after a panic inside the core every later case on the same thread
/// would run on a broken runtime, and proptest would shrink towards
/// nonsense. A fresh thread per case keeps cases independent.
fn isolated<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    silence_case_threads();
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name(CASE_THREAD.into())
            .spawn_scoped(scope, f)
            .expect("spawn an oracle case thread")
            .join()
            .unwrap_or_else(|payload| resume_unwind(payload))
    })
}

/// Panics on case threads are expected (contract violations) and reported
/// through the case's result, so keep the panic hook quiet for those
/// threads only, like proptest's own `handle-panics` does for its thread.
fn silence_case_threads() {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().name() != Some(CASE_THREAD) {
                previous(info);
            }
        }));
    });
}

/// Run the oracle. Each case runs on its own thread, so on a fresh reactive
/// runtime: the runtime does not restore its bookkeeping when a panic
/// unwinds through the core, and a shared thread would carry a broken
/// runtime into later cases and the shrinking. On failure, returns
/// proptest's shrunk counterexample and the reason it failed.
pub fn run(config: OracleConfig) -> Result<Outcome, String> {
    let mut runner = TestRunner::new(Config {
        cases: config.cases,
        failure_persistence: None,
        rng_seed: RngSeed::Fixed(config.seed),
        ..Config::default()
    });
    let strategy = (
        model(),
        prop::collection::vec(change(), 1..=config.max_changes),
    );
    let options = CaseOptions {
        perturb: config.perturb,
        cleanup_fault: config.cleanup_fault,
    };
    runner
        .run(&strategy, |(initial, changes)| {
            isolated(|| {
                let result = check_case(&initial, &changes, options);
                // The case thread exits next; nothing may outlive it.
                match live_mounts() {
                    0 => result,
                    live => result.and(Err(format!(
                        "{live} oracle mount(s) still live on the case thread"
                    ))),
                }
            })
            .map_err(TestCaseError::fail)
        })
        .map(|()| Outcome {
            cases: config.cases,
        })
        .map_err(|error| match error {
            TestError::Fail(reason, (initial, changes)) => format!(
                "reconciler oracle failed (seed {:#x}); minimal case:\n\
                 initial = {initial:#?}\nchanges = {changes:#?}\n\n{reason}",
                config.seed
            ),
            TestError::Abort(reason) => format!("reconciler oracle aborted: {reason}"),
        })
}
