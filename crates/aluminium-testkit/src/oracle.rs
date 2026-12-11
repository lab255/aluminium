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
//! After every change, the headless tree (validated against the contract on
//! every batch) is compared with a fresh [`HeadlessUi`] mounted from the
//! updated model. The comparison is structural, because widget ids differ
//! between the two: per native parent, children are matched by frame and
//! then by content, and every field the headless backend records must be
//! equal. Siblings are ordered by geometry rather than creation order
//! because native sibling order does not follow document order yet (design
//! review H7); tighten this once `Create` carries an insert position.
//!
//! ## Known core bug: stale layout after a removal
//!
//! `remove_subtree` (`aluminium-core/src/runtime/mount.rs`) removes a
//! child's taffy node without marking the parent dirty, and taffy 0.12's
//! `remove` does not do it either, so every ancestor keeps its cached
//! layout: shrinking a `list` leaves the old space behind. WS-1B is fixing
//! it. Until then, layout differences that this bug explains are waived
//! (counted in [`Outcome::stale_layout_steps`]) instead of failing. The
//! waiver is narrow; see [`WAIVE_KNOWN_STALE_LAYOUT`] for exactly what it
//! accepts. Everything else fails: structure, every prop, and any layout
//! difference outside the removal's reach, such as a widget a step moved
//! to the wrong place with nothing removed inside or before it.
//!
//! Set `ALUMINIUM_ORACLE_STRICT_LAYOUT=1` to waive nothing; CI runs that as
//! a non-blocking step so the bug stays visible. When WS-1B's fix merges,
//! delete the waiver and the strict mode is the only mode.

use aluminium_core::headless::{FakeWidget, HeadlessUi};
use aluminium_core::prelude::*;
use aluminium_core::{NativeParent, Rect, WidgetId, WindowId};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestCaseError, TestError, TestRunner};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::panic::{catch_unwind, AssertUnwindSafe};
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
        background: Option<u8>,
        children: Vec<Node>,
    },
    Label {
        text: &'static str,
        bold: bool,
        size: Option<u8>,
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

fn gray(level: u8) -> Rgba {
    Rgba::rgb(level, level, level)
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
        Node::Scroll(content) => Scroll::new(build(content, slots)).into(),
        Node::Surface {
            background,
            children,
        } => {
            let mut surface = Surface::new().padding(4.0);
            if let Some(level) = background {
                surface = surface.background(gray(*level));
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
                label = label.color(gray(*level));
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
            prop::option::of(prop::sample::select(&[0u8, 128][..])),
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
                    prop::option::of(prop::sample::select(&[200u8, 240][..])),
                    prop::collection::vec(inner.clone(), 0..3)
                )
                    .prop_map(|(background, children)| Node::Surface {
                        background,
                        children
                    }),
                inner.prop_map(|n| Node::Dyn(Box::new(n))),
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

/// How [`check_case`] compares.
#[derive(Clone, Copy, Debug, Default)]
pub struct CaseOptions {
    /// Fail on every layout difference, waived or not (see the module docs).
    pub strict_layout: bool,
    pub perturb: Option<Perturb>,
}

/// The mounts a case has open. Each is closed when the case ends, on every
/// path: success, a mismatch, or a panic (a contract violation), which is
/// also every attempt proptest makes while shrinking. Closing the window
/// disposes its reactive scope; without it, every case's signals, effects
/// and scopes would stay registered on the test thread.
#[derive(Default)]
struct Mounts(Vec<HeadlessUi>);

impl Mounts {
    fn mount(&mut self, model: &Model) -> usize {
        self.0.push(HeadlessUi::new(app(model)));
        self.0.len() - 1
    }

    fn close_last(&mut self) {
        if let Some(ui) = self.0.pop() {
            close(ui);
        }
    }

    fn close_all(&mut self) {
        while !self.0.is_empty() {
            self.close_last();
        }
    }
}

/// Close every open window. A case that panicked may have left the UI in a
/// state the contract checks reject; that does not matter here, so a panic
/// while closing is swallowed.
fn close(mut ui: HeadlessUi) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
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
    }));
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "panic with a non-string payload".to_string())
}

/// Apply `changes` one by one through the step button and compare the
/// headless tree with a fresh mount after each. A contract violation
/// (a panic inside `HeadlessUi`) is reported as a failure like any other.
///
/// Returns how many steps had waived layout differences (see the module
/// docs). Every mount is closed before this returns, whatever the outcome.
pub fn check_case(
    initial: &Model,
    changes: &[Change],
    options: CaseOptions,
) -> Result<usize, String> {
    let mut mounts = Mounts::default();
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        compare_steps(&mut mounts, initial, changes, options)
    }))
    .unwrap_or_else(|payload| Err(panic_message(payload)));
    mounts.close_all();
    outcome
}

fn compare_steps(
    mounts: &mut Mounts,
    initial: &Model,
    changes: &[Change],
    options: CaseOptions,
) -> Result<usize, String> {
    let mut stale_layout_steps = 0;
    let incremental = mounts.mount(initial);
    let step = mounts.0[incremental]
        .find_by_text(STEP_LABEL)
        .ok_or("the oracle app has no step button")?;
    let mut model = initial.clone();
    let mut removal_seen = false;
    let mut removals = Removals::default();
    for (index, change) in changes.iter().enumerate() {
        let before = placements(&mounts.0[incremental]);
        removal_seen |= removes(&model, change);
        model.apply(change);
        NEXT.with(|next| *next.borrow_mut() = Some(change.clone()));
        mounts.0[incremental].click_id(step);
        if let Some(perturb) = options.perturb {
            perturb(&mut mounts.0[incremental], &before);
        }
        let fresh = mounts.mount(&model);
        let ui = &mounts.0[incremental];
        removal_seen |= before.keys().any(|id| !ui.widgets.contains_key(id));
        removals.record(ui, &before);
        let history = History {
            before: &before,
            removal_seen,
            removals: &removals,
        };
        let verdict = compare(ui, &mounts.0[fresh], &history, options);
        mounts.close_last();
        match verdict {
            Verdict::Equal => {}
            Verdict::Waived => stale_layout_steps += 1,
            Verdict::Differs { summary, detail } => {
                return Err(format!(
                    "after change {index} ({change:?}) the incremental tree differs from a \
                     fresh mount{summary}\n{detail}"
                ))
            }
        }
    }
    Ok(stale_layout_steps)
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

enum Verdict {
    Equal,
    /// Differs only in layout, and only in ways the known bug explains.
    Waived,
    Differs {
        summary: String,
        detail: String,
    },
}

/// What the waiver needs to know about the case so far.
struct History<'a> {
    /// The incremental tree's placements before this step.
    before: &'a HashMap<WidgetId, Placement>,
    /// Whether any step so far, this one included, removed something: a
    /// native widget, or (judged from the model) a view node.
    removal_seen: bool,
    /// Where native widgets were removed so far.
    removals: &'a Removals,
}

/// Where removed space sits, accumulated over a case: every native widget
/// destroyed so far, and every surviving native ancestor of one. The bug's
/// stale cache persists until something else dirties it, so a removal can
/// misplace widgets several steps later.
#[derive(Default)]
struct Removals {
    anchors: Vec<Placement>,
    ancestors: Vec<WidgetId>,
}

impl Removals {
    fn record(&mut self, ui: &HeadlessUi, before: &HashMap<WidgetId, Placement>) {
        for (id, placement) in before {
            if ui.widgets.contains_key(id) {
                continue;
            }
            self.anchors.push(*placement);
            let mut parent = placement.parent;
            while let NativeParent::ScrollContent(up) | NativeParent::SurfaceContent(up) = parent {
                let Some(w) = ui.widgets.get(&up) else {
                    break;
                };
                if !self.ancestors.contains(&up) {
                    self.ancestors.push(up);
                    self.anchors.push(Placement {
                        parent: w.parent,
                        frame: w.frame,
                        scroll_content: w.scroll_content,
                    });
                }
                parent = w.parent;
            }
        }
    }

    /// Whether `w` (with this id) is a native ancestor of removed space, or
    /// comes after removed space in its native parent.
    fn downstream(&self, id: WidgetId, w: &FakeWidget) -> bool {
        self.ancestors.contains(&id)
            || self
                .anchors
                .iter()
                .any(|a| a.parent == w.parent && precedes(a.frame, w.frame))
    }
}

/// Whether `change` can remove a view node from `model`: it drops a key from
/// a keyed list, or replaces a subtree with a different one.
fn removes(model: &Model, change: &Change) -> bool {
    match change {
        Change::Root(node) => model.root != *node,
        Change::Dyn(slot, node) => model.dyns[*slot] != *node,
        Change::List(slot, items) => model.lists[*slot]
            .iter()
            .any(|(key, _)| !items.iter().any(|(k, _)| k == key)),
    }
}

fn compare(
    incremental: &HeadlessUi,
    fresh: &HeadlessUi,
    history: &History,
    options: CaseOptions,
) -> Verdict {
    let (inc, fr) = (canonical(incremental), canonical(fresh));
    if inc == fr {
        return Verdict::Equal;
    }
    let detail = format!("--- incremental\n{inc}--- fresh\n{fr}");
    if canonical_without_layout(incremental) != canonical_without_layout(fresh) {
        return Verdict::Differs {
            summary: String::new(),
            detail,
        };
    }
    if !WAIVE_KNOWN_STALE_LAYOUT || options.strict_layout {
        return Verdict::Differs {
            summary: " in layout only (strict layout; see the known stale-layout bug in the \
                      oracle module docs)"
                .into(),
            detail,
        };
    }
    match unexplained_layout(incremental, fresh, history) {
        None => Verdict::Waived,
        Some(reason) => Verdict::Differs {
            summary: format!(
                " in layout, in a way the known stale-layout bug does not explain: {reason}"
            ),
            detail,
        },
    }
}

/// Waive layout differences that the known stale-layout bug explains (see
/// the module docs), instead of failing on them. What counts as explained
/// is documented on `unexplained_layout`: some removal has happened in the
/// case, and each differing widget is stale (unchanged by the step), a
/// native ancestor of removed space, or after removed space in its native
/// parent.
///
/// **Delete this switch, `unexplained_layout` and the code they guard
/// once WS-1B's fix to `remove_subtree` merges.** The oracle then compares
/// layout strictly, and CI's non-blocking strict step becomes redundant.
pub const WAIVE_KNOWN_STALE_LAYOUT: bool = true;

/// The first layout difference the known bug cannot explain, if any.
///
/// The bug leaves cached layout in place after a removal. A widget whose
/// layout differs is explained only if some removal has happened in the
/// case so far, and one of these holds:
///
/// * it kept the frame it had before the step (*stale*: its cached layout
///   was never recomputed);
/// * it contained a widget destroyed so far in the case (a native ancestor
///   of the removal, whose content size is stale);
/// * it comes after, in reading order and in the same native parent, a
///   widget destroyed so far or such an ancestor (it was placed after space
///   that was never given back).
///
/// Anything else fails: for example, a widget this step moved to the wrong
/// place with no removal in or before it.
fn unexplained_layout(
    incremental: &HeadlessUi,
    fresh: &HeadlessUi,
    history: &History,
) -> Option<String> {
    if !history.removal_seen {
        return Some("nothing has been removed in this case".into());
    }
    for (id, fresh_id) in pair_up(incremental, fresh) {
        let (w, f) = (&incremental.widgets[&id], &fresh.widgets[&fresh_id]);
        if w.frame == f.frame && w.scroll_content == f.scroll_content {
            continue;
        }
        let stale = history
            .before
            .get(&id)
            .is_some_and(|p| p.frame == w.frame && p.scroll_content == w.scroll_content);
        if !stale && !history.removals.downstream(id, w) {
            return Some(format!(
                "this step placed {id} ({:?} {:?}) at {:?} (scroll {:?}), but a fresh mount puts \
                 it at {:?} (scroll {:?}), and nothing was removed inside it or before it",
                w.kind, w.text, w.frame, w.scroll_content, f.frame, f.scroll_content
            ));
        }
    }
    None
}

/// Whether `a` comes before `b` in reading order.
fn precedes(a: Rect, b: Rect) -> bool {
    a.y < b.y || (a.y == b.y && a.x <= b.x)
}

/// Pair each incremental widget with its fresh counterpart. Only called
/// when the two trees are equal without layout, so per native parent the
/// children are the same multiset of subtrees: sort both sides by content,
/// break ties between identical subtrees by position, and pair in order.
fn pair_up(incremental: &HeadlessUi, fresh: &HeadlessUi) -> Vec<(WidgetId, WidgetId)> {
    fn children(ui: &HeadlessUi, parent: NativeParent) -> Vec<WidgetId> {
        let mut ids: Vec<(String, f32, f32, WidgetId)> = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.parent == parent)
            .map(|(id, w)| (block(ui, *id, w, false), w.frame.y, w.frame.x, *id))
            .collect();
        ids.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.total_cmp(&b.1))
                .then(a.2.total_cmp(&b.2))
        });
        ids.into_iter().map(|(.., id)| id).collect()
    }
    fn walk(
        incremental: &HeadlessUi,
        fresh: &HeadlessUi,
        parents: (NativeParent, NativeParent),
        out: &mut Vec<(WidgetId, WidgetId)>,
    ) {
        let pairs = children(incremental, parents.0)
            .into_iter()
            .zip(children(fresh, parents.1));
        for (a, b) in pairs {
            out.push((a, b));
            walk(
                incremental,
                fresh,
                (
                    NativeParent::ScrollContent(a),
                    NativeParent::ScrollContent(b),
                ),
                out,
            );
            walk(
                incremental,
                fresh,
                (
                    NativeParent::SurfaceContent(a),
                    NativeParent::SurfaceContent(b),
                ),
                out,
            );
        }
    }
    let mut windows: Vec<WindowId> = incremental.windows.keys().copied().collect();
    windows.sort();
    let mut out = Vec::new();
    for window in windows {
        let parent = NativeParent::Window(window);
        walk(incremental, fresh, (parent, parent), &mut out);
    }
    out
}

/// The headless tree in a form that ignores widget ids and creation order.
pub fn canonical(ui: &HeadlessUi) -> String {
    render_canonical(ui, true)
}

/// [`canonical`] without frames and scroll extents, siblings ordered by
/// content alone.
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

/// Each child of `parent` rendered with its own subtree, sorted by
/// position and then by content.
fn subtrees(ui: &HeadlessUi, parent: NativeParent, layout: bool) -> Vec<String> {
    let mut children: Vec<(&WidgetId, &FakeWidget)> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.parent == parent)
        .collect();
    children.sort_by(|a, b| {
        let (fa, fb) = (a.1.frame, b.1.frame);
        fa.y.total_cmp(&fb.y).then(fa.x.total_cmp(&fb.x))
    });
    let mut rendered: Vec<((f32, f32), String)> = children
        .into_iter()
        .map(|(id, w)| {
            let block = block(ui, *id, w, layout);
            let position = if layout {
                (w.frame.y, w.frame.x)
            } else {
                (0.0, 0.0)
            };
            (position, block)
        })
        .collect();
    rendered.sort_by(|a, b| {
        a.0 .0
            .total_cmp(&b.0 .0)
            .then(a.0 .1.total_cmp(&b.0 .1))
            .then_with(|| a.1.cmp(&b.1))
    });
    rendered.into_iter().map(|(_, block)| block).collect()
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
    /// Waive no layout difference (see the module docs).
    pub strict_layout: bool,
    /// Fault injection, for testing the oracle itself.
    pub perturb: Option<Perturb>,
}

/// What a passing run saw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub cases: u32,
    /// Steps whose layout differences were waived as the known stale-layout
    /// bug. Zero once the core marks parents dirty on removal.
    pub stale_layout_steps: usize,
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
            strict_layout: std::env::var_os("ALUMINIUM_ORACLE_STRICT_LAYOUT")
                .is_some_and(|v| !v.is_empty() && v != "0"),
            perturb: None,
        }
    }
}

/// Run the oracle. On failure, returns proptest's shrunk counterexample and
/// the reason it failed.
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
    let stale = std::cell::Cell::new(0);
    runner
        .run(&strategy, |(initial, changes)| {
            let options = CaseOptions {
                strict_layout: config.strict_layout,
                perturb: config.perturb,
            };
            let steps = check_case(&initial, &changes, options).map_err(TestCaseError::fail)?;
            stale.set(stale.get() + steps);
            Ok(())
        })
        .map(|()| Outcome {
            cases: config.cases,
            stale_layout_steps: stale.get(),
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
