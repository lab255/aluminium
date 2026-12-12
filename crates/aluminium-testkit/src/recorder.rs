//! A headless target that records the exact mutation stream.
//!
//! [`HeadlessUi`](aluminium_core::headless::HeadlessUi) applies batches
//! internally and does not expose them, so the recorder drives a
//! [`UiCore`] itself, declaring the same capabilities. It applies every
//! batch to its own [`Mirror`] (which checks the same contract invariants
//! as `HeadlessUi`, including native sibling order against the core's
//! document order, plus "`Quit` ends its batch"), synthesizes events with the same rules as `HeadlessUi`'s
//! interaction helpers, and keeps a text log of every event and batch for
//! golden files. A test runs each example scenario on both targets and
//! requires identical trees after every step, so the mirror cannot drift
//! from the reference.

use crate::headless::{field_of, tab_direction, FieldValues};
use crate::scenario::{refuse_if_disabled, Field, Input, ScenarioTarget, WindowAction};
use crate::tree::{document_positions, state_snapshot, NodeInfo, Tree, WindowInfo};
use aluminium_core::headless::headless_capabilities;
use aluminium_core::inspect::{NativeAction, WidgetSnapshot};
use aluminium_core::{
    App, Appearance, ButtonRole, Event, HeuristicMeasurer, Key, Modifiers, Mutation, NativeParent,
    Prop, Rect, Shortcut, TextEdit, UiCore, WidgetId, WidgetKind, WindowAppearance, WindowId,
};
use aluminium_core::{ButtonStyle, ControlSize, Truncation};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt::Write as _;
use std::path::PathBuf;

/// The fields of a native widget that scenarios observe.
#[derive(Clone, Debug)]
pub struct MirrorWidget {
    pub kind: WidgetKind,
    pub parent: NativeParent,
    pub frame: Option<Rect>,
    pub text: String,
    pub placeholder: String,
    pub checked: bool,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub enabled: bool,
    pub items: Vec<String>,
    pub selected: usize,
    /// `Prop::Hidden` as applied to this widget (see [`Mirror::is_hidden`]).
    pub hidden: bool,
    /// `Prop::Focusable`, which makes a surface keyboard-focusable.
    pub focusable: bool,
    /// `Prop::Clickable`.
    pub clickable: bool,
    /// `Prop::AccessibilityIdentifier`.
    pub test_id: Option<String>,
    pub key_equivalent: Option<Shortcut>,
    pub button_role: ButtonRole,
    /// An input method has marked text in this input.
    pub composing: bool,
    /// A `Text` held while composing, discarded when the composition ends.
    pub deferred_text: Option<String>,
    /// The text from before the composition, restored by a cancel.
    pub composition_base: Option<String>,
    pub tooltip: Option<String>,
    pub selectable: bool,
    pub line_limit: u32,
    pub truncation: Truncation,
    pub control_size: ControlSize,
    pub button_style: ButtonStyle,
    pub indeterminate: bool,
}

impl MirrorWidget {
    /// Whether this widget can take keyboard focus, ignoring visibility:
    /// the same rule as the headless reference.
    fn can_focus(&self) -> bool {
        match self.kind {
            WidgetKind::Surface => self.focusable,
            WidgetKind::Button
            | WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::TextArea
            | WidgetKind::Checkbox
            | WidgetKind::Slider
            | WidgetKind::Select
            | WidgetKind::Switch
            | WidgetKind::RadioGroup
            | WidgetKind::NumberInput => self.enabled,
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct MirrorWindow {
    pub title: String,
    pub width: f32,
    pub height: f32,
    pub open: bool,
    pub appearance: WindowAppearance,
    pub effective: Appearance,
}

/// A validating model of the native tree, built only from mutations.
#[derive(Default, Debug)]
pub struct Mirror {
    pub widgets: HashMap<WidgetId, MirrorWidget>,
    pub windows: BTreeMap<WindowId, MirrorWindow>,
    /// Timer id → (period, elapsed) in milliseconds.
    pub timers: BTreeMap<u64, (u64, u64)>,
    pub quit: bool,
    /// Native children of each parent, in native sibling order.
    pub children: HashMap<NativeParent, Vec<WidgetId>>,
    /// The widget with keyboard focus.
    pub focused: Option<WidgetId>,
    /// `Focus` requests from the last batch, applied after it by
    /// [`RecordingTarget`].
    focus_requests: Vec<WidgetId>,
    /// File panels shown and not completed yet.
    pub file_dialogs: BTreeSet<u64>,
    /// The system appearance windows following `System` resolve to.
    pub system_appearance: Appearance,
}

impl Mirror {
    /// Apply one batch, panicking on any contract violation. Returns the
    /// appearance reports a backend sends once the batch is applied.
    pub fn apply(&mut self, batch: &[Mutation]) -> Vec<(WindowId, Appearance)> {
        let mut created = Vec::new();
        let mut reports = Vec::new();
        for (index, m) in batch.iter().enumerate() {
            match m {
                Mutation::CreateWindow {
                    window,
                    title,
                    width,
                    height,
                    appearance,
                    ..
                } => {
                    assert!(
                        !self.windows.contains_key(window),
                        "contract: window {window:?} created twice"
                    );
                    let effective = effective(*appearance, self.system_appearance);
                    self.windows.insert(
                        *window,
                        MirrorWindow {
                            title: title.clone(),
                            width: *width,
                            height: *height,
                            open: true,
                            appearance: *appearance,
                            effective,
                        },
                    );
                    reports.push((*window, effective));
                }
                Mutation::SetWindowTitle { window, title } => {
                    self.window_mut(*window).title = title.clone();
                }
                Mutation::Create {
                    id,
                    kind,
                    parent,
                    props,
                    before,
                } => {
                    assert!(
                        !self.widgets.contains_key(id),
                        "contract: widget {id} created twice"
                    );
                    self.check_parent(*id, *parent);
                    self.insert_child(*parent, *id, *before);
                    let mut w = MirrorWidget {
                        kind: *kind,
                        parent: *parent,
                        frame: None,
                        text: String::new(),
                        placeholder: String::new(),
                        checked: false,
                        value: 0.0,
                        min: 0.0,
                        max: 1.0,
                        step: 1.0,
                        enabled: true,
                        items: Vec::new(),
                        selected: 0,
                        hidden: false,
                        focusable: false,
                        clickable: false,
                        test_id: None,
                        key_equivalent: None,
                        button_role: ButtonRole::Normal,
                        composing: false,
                        deferred_text: None,
                        composition_base: None,
                        tooltip: None,
                        selectable: false,
                        line_limit: 0,
                        truncation: Truncation::default(),
                        control_size: ControlSize::default(),
                        button_style: ButtonStyle::default(),
                        indeterminate: false,
                    };
                    for prop in props {
                        apply_prop(&mut w, prop);
                    }
                    self.widgets.insert(*id, w);
                    created.push(*id);
                }
                Mutation::Reorder { id, before } => {
                    let parent = self.widget_mut(*id, "Reorder").parent;
                    assert_ne!(Some(*id), *before, "contract: {id} reordered before itself");
                    self.remove_child(parent, *id);
                    self.insert_child(parent, *id, *before);
                }
                Mutation::Focus { id } => {
                    self.widget_mut(*id, "Focus");
                    self.focus_requests.push(*id);
                }
                Mutation::SetProp { id, prop } => apply_prop(self.widget_mut(*id, "SetProp"), prop),
                Mutation::SetFrame { id, frame } => {
                    self.widget_mut(*id, "SetFrame").frame = Some(*frame);
                }
                Mutation::SetScrollContentSize { id, .. } => {
                    let kind = self.widget_mut(*id, "SetScrollContentSize").kind;
                    assert_eq!(
                        kind,
                        WidgetKind::Scroll,
                        "contract: SetScrollContentSize on a {kind:?}"
                    );
                }
                Mutation::Destroy { id } => {
                    let inside: Vec<WidgetId> = self
                        .widgets
                        .iter()
                        .filter(|(_, w)| {
                            w.parent == NativeParent::ScrollContent(*id)
                                || w.parent == NativeParent::SurfaceContent(*id)
                        })
                        .map(|(child, _)| *child)
                        .collect();
                    assert!(
                        inside.is_empty(),
                        "contract: Destroy {id} while children {inside:?} still exist"
                    );
                    let gone = self.widgets.remove(id);
                    let gone =
                        gone.unwrap_or_else(|| panic!("contract: Destroy for unknown widget {id}"));
                    self.remove_child(gone.parent, *id);
                    if self.focused == Some(*id) {
                        // A destroyed widget loses focus silently: there is
                        // no widget left to report it for.
                        self.focused = None;
                    }
                }
                Mutation::CloseWindow { window } => self.window_mut(*window).open = false,
                Mutation::Quit => {
                    assert_eq!(
                        index,
                        batch.len() - 1,
                        "contract: Quit must be the last mutation of its batch"
                    );
                    self.quit = true;
                }
                Mutation::SetWindowAppearance { window, appearance } => {
                    let effective = effective(*appearance, self.system_appearance);
                    let w = self.window_mut(*window);
                    w.appearance = *appearance;
                    if w.effective != effective {
                        w.effective = effective;
                        reports.push((*window, effective));
                    }
                }
                Mutation::StartTimer { id, ms } => {
                    self.timers.insert(*id, (*ms, 0));
                }
                Mutation::StopTimer { id } => {
                    self.timers.remove(id);
                }
                Mutation::ShowFileDialog { id, window, .. } => {
                    assert!(
                        self.windows.contains_key(window),
                        "contract: ShowFileDialog for unknown window {window:?}"
                    );
                    self.file_dialogs.insert(*id);
                }
                other => panic!("mirror: no model for {other:?}; add it to recorder.rs"),
            }
        }
        for id in created {
            if let Some(w) = self.widgets.get(&id) {
                assert!(
                    w.frame.is_some(),
                    "contract: widget {id} created without a SetFrame in the same batch"
                );
            }
        }
        reports
    }

    /// The `Focus` requests of the batch just applied, in order.
    pub fn take_focus_requests(&mut self) -> Vec<WidgetId> {
        std::mem::take(&mut self.focus_requests)
    }

    /// Whether `id` or a native ancestor (scroll or surface) is hidden.
    pub fn is_hidden(&self, id: WidgetId) -> bool {
        let mut current = Some(id);
        while let Some(id) = current {
            let Some(w) = self.widgets.get(&id) else {
                return false;
            };
            if w.hidden {
                return true;
            }
            current = match w.parent {
                NativeParent::ScrollContent(p) | NativeParent::SurfaceContent(p) => Some(p),
                _ => None,
            };
        }
        false
    }

    /// Whether `id` can take focus right now: live, visible and focusable.
    pub fn can_take_focus(&self, id: WidgetId) -> bool {
        self.widgets.get(&id).is_some_and(MirrorWidget::can_focus) && !self.is_hidden(id)
    }

    /// Insert `id` into `parent`'s native children before `before`, which
    /// must be an existing sibling, or last.
    fn insert_child(&mut self, parent: NativeParent, id: WidgetId, before: Option<WidgetId>) {
        let siblings = self.children.entry(parent).or_default();
        let index = match before {
            None => siblings.len(),
            Some(b) => siblings.iter().position(|s| *s == b).unwrap_or_else(|| {
                panic!("contract: {id} placed before {b}, which is not a sibling in {parent:?}")
            }),
        };
        siblings.insert(index, id);
    }

    fn remove_child(&mut self, parent: NativeParent, id: WidgetId) {
        if let Some(siblings) = self.children.get_mut(&parent) {
            siblings.retain(|s| *s != id);
            if siblings.is_empty() {
                self.children.remove(&parent);
            }
        }
    }

    /// Contract: native sibling order equals the core's document order, for
    /// every native parent, after every batch.
    pub fn assert_document_order(&self, document: Vec<(NativeParent, Vec<WidgetId>)>) {
        let expected: HashMap<NativeParent, Vec<WidgetId>> = document.into_iter().collect();
        for (parent, order) in &expected {
            let actual = self.children.get(parent).map(Vec::as_slice).unwrap_or(&[]);
            assert_eq!(
                actual,
                order.as_slice(),
                "contract: native sibling order in {parent:?} differs from document order"
            );
        }
        for (parent, actual) in &self.children {
            assert!(
                expected.contains_key(parent),
                "contract: native children {actual:?} in {parent:?} are not in the document"
            );
        }
    }

    fn check_parent(&self, id: WidgetId, parent: NativeParent) {
        let container = |p: WidgetId, kind: WidgetKind| {
            let w = self
                .widgets
                .get(&p)
                .unwrap_or_else(|| panic!("contract: widget {id} created in unknown parent {p}"));
            assert_eq!(
                w.kind, kind,
                "contract: parent {p} of {id} is not a {kind:?}"
            );
        };
        match parent {
            NativeParent::Window(w) => assert!(
                self.windows.contains_key(&w),
                "contract: widget {id} created in unknown window {w:?}"
            ),
            NativeParent::ScrollContent(p) => container(p, WidgetKind::Scroll),
            NativeParent::SurfaceContent(p) => container(p, WidgetKind::Surface),
            other => panic!("mirror: no model for parent {other:?}"),
        }
    }

    fn widget_mut(&mut self, id: WidgetId, what: &str) -> &mut MirrorWidget {
        self.widgets
            .get_mut(&id)
            .unwrap_or_else(|| panic!("contract: {what} for unknown widget {id}"))
    }

    fn window_mut(&mut self, id: WindowId) -> &mut MirrorWindow {
        self.windows
            .get_mut(&id)
            .unwrap_or_else(|| panic!("contract: mutation for unknown window {id:?}"))
    }

    /// Widget `id`'s state in driver terms, including keyboard focus.
    fn snapshot(&self, id: WidgetId, w: &MirrorWidget) -> WidgetSnapshot {
        let mut snapshot = state_snapshot(
            w.kind,
            w.frame.unwrap_or_default(),
            &w.text,
            w.enabled,
            w.checked,
            w.value,
            w.selected,
            w.items.len(),
        );
        snapshot.focused = self.focused == Some(id);
        snapshot.hidden = w.hidden;
        snapshot
    }

    /// The tree in backend-neutral terms.
    pub fn tree(&self) -> Tree {
        let positions = document_positions(self.windows.keys().copied(), |parent| {
            self.children.get(&parent).cloned().unwrap_or_default()
        });
        Tree {
            windows: self
                .windows
                .iter()
                .map(|(id, w)| WindowInfo {
                    id: *id,
                    title: w.title.clone(),
                    width: w.width,
                    height: w.height,
                    open: w.open,
                    verified: true,
                })
                .collect(),
            nodes: self
                .widgets
                .iter()
                .map(|(id, w)| NodeInfo {
                    id: *id,
                    parent: w.parent,
                    order: positions.get(id).copied().unwrap_or(u64::MAX),
                    placeholder: w.placeholder.clone(),
                    test_id: w.test_id.clone(),
                    state: Some(self.snapshot(*id, w)),
                })
                .collect(),
            problems: Vec::new(),
        }
    }
}

/// A window's effective appearance, as the headless reference resolves it.
fn effective(appearance: WindowAppearance, system: Appearance) -> Appearance {
    match appearance {
        WindowAppearance::Dark => Appearance::Dark,
        WindowAppearance::Light => Appearance::Light,
        _ => system,
    }
}

/// Same semantics as the headless reference for the observed fields.
fn apply_prop(w: &mut MirrorWidget, prop: &Prop) {
    match prop {
        // The marked-text guard, as in the headless reference.
        Prop::Text(t) if w.composing => w.deferred_text = Some(t.clone()),
        Prop::Text(t) => {
            w.text = t.clone();
            w.deferred_text = None;
        }
        Prop::Placeholder(p) => w.placeholder = p.clone(),
        Prop::Checked(c) => w.checked = *c,
        Prop::Value(v) if w.kind == WidgetKind::NumberInput => w.value = v.clamp(w.min, w.max),
        Prop::Value(v) => w.value = *v,
        Prop::Range { min, max } => {
            w.min = *min;
            w.max = *max;
            if w.kind == WidgetKind::NumberInput {
                w.value = w.value.clamp(*min, *max);
            }
        }
        Prop::Enabled(e) => w.enabled = *e,
        Prop::Items(items) => {
            w.items = items.clone();
            w.selected = w.selected.min(w.items.len().saturating_sub(1));
        }
        Prop::Selected(i) => w.selected = (*i).min(w.items.len().saturating_sub(1)),
        Prop::Step(s) => w.step = *s,
        Prop::Hidden(h) => w.hidden = *h,
        Prop::Focusable(f) => w.focusable = *f,
        Prop::Clickable(c) => w.clickable = *c,
        Prop::AccessibilityIdentifier(id) => w.test_id = Some(id.clone()),
        Prop::KeyEquivalent(shortcut) => w.key_equivalent = Some(*shortcut),
        Prop::ButtonRole(role) => w.button_role = *role,
        Prop::Tooltip(tip) => w.tooltip = Some(tip.clone()).filter(|t| !t.is_empty()),
        Prop::Selectable(on) => w.selectable = *on,
        Prop::LineLimit(n) => w.line_limit = *n,
        Prop::Truncation(t) => w.truncation = *t,
        Prop::ControlSize(size) => w.control_size = *size,
        Prop::ButtonStyle(style) => w.button_style = *style,
        Prop::Indeterminate(on) => w.indeterminate = *on,
        // Recorded in the mutation log; not observed by scenarios.
        _ => {}
    }
}

/// Which `Prop` and `Event` variants a recording has seen, by name: every
/// prop in a `Create` or `SetProp`, and every event delivered to the core.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Coverage {
    pub props: BTreeSet<String>,
    pub events: BTreeSet<String>,
    /// The `Mutation` variants the core sent.
    pub mutations: BTreeSet<String>,
}

impl Coverage {
    pub fn extend(&mut self, other: &Coverage) {
        self.props.extend(other.props.iter().cloned());
        self.events.extend(other.events.iter().cloned());
        self.mutations.extend(other.mutations.iter().cloned());
    }
}

/// An enum value's variant name: the identifier its `Debug` form starts
/// with (`Text("a")` → `Text`, `Clicked { id: .. }` → `Clicked`).
pub fn variant_name(value: &dyn std::fmt::Debug) -> String {
    format!("{value:?}")
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect()
}

/// Drives a [`UiCore`] directly and records every event and batch.
pub struct RecordingTarget {
    core: UiCore,
    pub mirror: Mirror,
    log: String,
    coverage: Coverage,
    /// Each window's backing scale, once a step changed it.
    scales: HashMap<WindowId, f32>,
    /// File panel responses armed and not used yet.
    armed: VecDeque<Option<Vec<PathBuf>>>,
}

impl RecordingTarget {
    pub fn new(app: App) -> Self {
        let core = UiCore::new(app);
        core.set_measurer(HeuristicMeasurer);
        core.set_capabilities(headless_capabilities());
        let mut target = RecordingTarget {
            core,
            mirror: Mirror::default(),
            log: String::new(),
            coverage: Coverage::default(),
            scales: HashMap::new(),
            armed: VecDeque::new(),
        };
        let batch = target.core.init();
        target.log.push_str("> init\n");
        target.apply(batch);
        target.answer_file_dialogs();
        target
    }

    /// Answer every open file panel, oldest first, with the next armed
    /// response, or cancel it: the headless reference's rule.
    fn answer_file_dialogs(&mut self) {
        while let Some(id) = self.mirror.file_dialogs.pop_first() {
            let path = self
                .armed
                .pop_front()
                .flatten()
                .and_then(|paths| paths.into_iter().next());
            self.event(Event::FileDialogCompleted { id, path });
        }
    }

    /// Whether the focused widget of `window` has marked text.
    fn composing_in(&self, window: WindowId) -> bool {
        self.mirror.focused.is_some_and(|id| {
            self.mirror.widgets.get(&id).is_some_and(|w| w.composing)
                && self.window_of(id) == Some(window)
        })
    }

    /// Every event and mutation so far, one per line. Lines starting with
    /// `#` label scenario steps, `>` an event, and the rest are mutations
    /// in `Debug` form, so nothing the core emits is left out.
    pub fn log(&self) -> &str {
        &self.log
    }

    /// The `Prop`, `Event` and `Mutation` variants seen so far.
    pub fn coverage(&self) -> &Coverage {
        &self.coverage
    }

    fn apply(&mut self, batch: Vec<Mutation>) {
        for m in &batch {
            let _ = writeln!(self.log, "{m:?}");
            self.coverage.mutations.insert(variant_name(m));
            match m {
                Mutation::Create { props, .. } => {
                    for prop in props {
                        self.coverage.props.insert(variant_name(prop));
                    }
                }
                Mutation::SetProp { prop, .. } => {
                    self.coverage.props.insert(variant_name(prop));
                }
                _ => {}
            }
        }
        let reports = self.mirror.apply(&batch);
        let focus_requests = self.mirror.take_focus_requests();
        self.mirror
            .assert_document_order(self.core.document_order());
        // Focus, with the headless reference's semantics. A focused widget
        // that became hidden or disabled loses focus.
        if let Some(id) = self.mirror.focused {
            if !self.mirror.can_take_focus(id) {
                self.mirror.focused = None;
                self.event(Event::FocusChanged { id, focused: false });
            }
        }
        // Requests take effect after the full batch; one for a widget that
        // cannot take focus (gone, hidden, disabled, not focusable) is
        // ignored.
        for id in focus_requests {
            if self.mirror.widgets.contains_key(&id) {
                self.move_focus(Some(id));
            }
        }
        for (window, appearance) in reports {
            self.event(Event::WindowAppearanceChanged { window, appearance });
        }
    }

    /// Move focus to `target` (or clear it), as the headless reference
    /// does: the old owner hears `FocusChanged(false)` first. If its handler
    /// moved focus itself, that newer move wins; if it made the target
    /// unable to take focus, focus stays cleared and the target hears
    /// nothing.
    fn move_focus(&mut self, target: Option<WidgetId>) {
        if target.is_some_and(|id| !self.mirror.can_take_focus(id)) || self.mirror.focused == target
        {
            return;
        }
        if let Some(old) = self.mirror.focused.take() {
            self.event(Event::FocusChanged {
                id: old,
                focused: false,
            });
            if self.mirror.focused.is_some() {
                return;
            }
        }
        if let Some(id) = target.filter(|id| self.mirror.can_take_focus(*id)) {
            self.mirror.focused = Some(id);
            self.event(Event::FocusChanged { id, focused: true });
        }
    }

    /// Deliver an event and apply the batch it returns.
    pub fn event(&mut self, event: Event) {
        let _ = writeln!(self.log, "> {event:?}");
        self.coverage.events.insert(variant_name(&event));
        let batch = self.core.handle_event(event);
        self.apply(batch);
    }

    fn text_input(&mut self, id: WidgetId) -> Result<&mut MirrorWidget, String> {
        let w = self.widget(id)?;
        refuse_if_disabled(id, w.enabled, &NativeAction::Focus)?;
        match w.kind {
            WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::TextArea => Ok(w),
            kind => Err(format!("IME composition does not apply to a {kind:?}")),
        }
    }

    /// Commit (`Some`) or cancel (`None`) a composition, as the headless
    /// reference does.
    fn end_composition(&mut self, id: WidgetId, committed: Option<&String>) -> Result<(), String> {
        let w = self.text_input(id)?;
        if !w.composing {
            return Err(format!("no composition in progress on {id}"));
        }
        let base = w.composition_base.take();
        w.text = match committed {
            Some(text) => text.clone(),
            None => base.unwrap_or_default(),
        };
        w.composing = false;
        let discarded = w.deferred_text.take().is_some();
        let text = w.text.clone();
        self.event(Event::TextEdited(
            TextEdit::new(id, text)
                .discarded_text(discarded)
                .cancelled(committed.is_none()),
        ));
        Ok(())
    }

    /// Every widget of `window` in native order (parents before content).
    fn widgets_in_order(&self, window: WindowId) -> Vec<WidgetId> {
        let positions = document_positions([window], |parent| {
            self.mirror
                .children
                .get(&parent)
                .cloned()
                .unwrap_or_default()
        });
        let mut ids: Vec<(u64, WidgetId)> = positions.into_iter().map(|(id, n)| (n, id)).collect();
        ids.sort();
        ids.into_iter().map(|(_, id)| id).collect()
    }

    fn window_of(&self, id: WidgetId) -> Option<WindowId> {
        let mut id = id;
        loop {
            match self.mirror.widgets.get(&id)?.parent {
                NativeParent::Window(window) => return Some(window),
                NativeParent::ScrollContent(p) | NativeParent::SurfaceContent(p) => id = p,
                _ => return None,
            }
        }
    }

    /// The key-view loop, as `HeadlessUi::tab`.
    fn tab(&mut self, window: WindowId, forward: bool) {
        let mut order: Vec<WidgetId> = self
            .widgets_in_order(window)
            .into_iter()
            .filter(|id| self.mirror.can_take_focus(*id))
            .collect();
        if order.is_empty() {
            return;
        }
        if !forward {
            order.reverse();
        }
        let next = match self
            .mirror
            .focused
            .and_then(|f| order.iter().position(|id| *id == f))
        {
            Some(i) => order[(i + 1) % order.len()],
            None => order[0],
        };
        self.move_focus(Some(next));
    }

    /// Keyboard dispatch, as `HeadlessUi::press_key`.
    fn press_key(&mut self, window: WindowId, key: Key, modifiers: Modifiers) {
        let plain = modifiers.is_empty();
        let focused = self
            .mirror
            .focused
            .filter(|id| self.window_of(*id) == Some(window));
        if let Some(id) = focused {
            let w = &self.mirror.widgets[&id];
            let (kind, clickable, focusable, composing, checked) =
                (w.kind, w.clickable, w.focusable, w.composing, w.checked);
            if composing {
                return;
            }
            let text_entry = matches!(
                kind,
                WidgetKind::TextInput
                    | WidgetKind::SecureInput
                    | WidgetKind::TextArea
                    | WidgetKind::NumberInput
            );
            if text_entry && is_editing_key(key, modifiers) {
                return;
            }
            match kind {
                WidgetKind::TextArea if key == Key::Enter => return,
                WidgetKind::TextInput | WidgetKind::SecureInput if key == Key::Enter && plain => {
                    self.event(Event::Submitted { id });
                }
                WidgetKind::Button if key == Key::Space && plain => {
                    self.event(Event::Clicked { id });
                    return;
                }
                WidgetKind::Checkbox | WidgetKind::Switch if key == Key::Space && plain => {
                    let value = !checked;
                    self.mirror.widgets.get_mut(&id).expect("focused").checked = value;
                    self.event(Event::Toggled { id, value });
                    return;
                }
                WidgetKind::Surface if focusable => {
                    self.event(Event::KeyDown { id, key, modifiers });
                    if clickable
                        && key == Key::Space
                        && plain
                        && self.mirror.focused == Some(id)
                        && self.mirror.can_take_focus(id)
                    {
                        self.event(Event::Clicked { id });
                        return;
                    }
                }
                WidgetKind::Slider | WidgetKind::Select | WidgetKind::RadioGroup
                    if matches!(
                        key,
                        Key::ArrowLeft
                            | Key::ArrowRight
                            | Key::ArrowUp
                            | Key::ArrowDown
                            | Key::Home
                            | Key::End
                            | Key::PageUp
                            | Key::PageDown
                            | Key::Space
                    ) =>
                {
                    return;
                }
                _ => {}
            }
        }
        if !self.mirror.windows.get(&window).is_some_and(|w| w.open) {
            return;
        }
        let buttons: Vec<WidgetId> = self
            .widgets_in_order(window)
            .into_iter()
            .filter(|id| {
                let w = &self.mirror.widgets[id];
                w.kind == WidgetKind::Button && w.enabled && !self.mirror.is_hidden(*id)
            })
            .collect();
        let shortcut = Shortcut::new(key, modifiers);
        let by_equivalent = buttons
            .iter()
            .copied()
            .find(|id| self.mirror.widgets[id].key_equivalent == Some(shortcut));
        let by_role = || {
            let role = match (key, plain) {
                (Key::Enter, true) => ButtonRole::Default,
                (Key::Escape, true) => ButtonRole::Cancel,
                _ => return None,
            };
            buttons
                .iter()
                .copied()
                .find(|id| self.mirror.widgets[id].button_role == role)
        };
        if let Some(hit) = by_equivalent.or_else(by_role) {
            self.event(Event::Clicked { id: hit });
        }
    }

    fn widget(&mut self, id: WidgetId) -> Result<&mut MirrorWidget, String> {
        self.mirror
            .widgets
            .get_mut(&id)
            .ok_or_else(|| format!("no widget {id}"))
    }
}

impl ScenarioTarget for RecordingTarget {
    fn tree(&self) -> Tree {
        self.mirror.tree()
    }

    fn perform(&mut self, id: WidgetId, action: &NativeAction) -> Result<(), String> {
        use WidgetKind as K;
        let w = self.widget(id)?;
        refuse_if_disabled(id, w.enabled, action)?;
        let wrong_kind =
            |w: &MirrorWidget| Err(format!("{action:?} does not apply to a {:?}", w.kind));
        let event = match action {
            NativeAction::Click => Some(Event::Clicked { id }),
            NativeAction::SetText(text) => match w.kind {
                K::TextInput | K::SecureInput | K::TextArea => {
                    w.text = text.clone();
                    w.composing = false;
                    w.composition_base = None;
                    if w.deferred_text.take().is_some() {
                        Some(Event::TextEdited(
                            TextEdit::new(id, text.clone()).discarded_text(true),
                        ))
                    } else {
                        Some(Event::TextChanged {
                            id,
                            text: text.clone(),
                        })
                    }
                }
                _ => return wrong_kind(w),
            },
            NativeAction::Submit => match w.kind {
                K::TextInput | K::SecureInput => Some(Event::Submitted { id }),
                _ => return wrong_kind(w),
            },
            NativeAction::Toggle => match w.kind {
                K::Checkbox | K::Switch => {
                    w.checked = !w.checked;
                    Some(Event::Toggled {
                        id,
                        value: w.checked,
                    })
                }
                _ => return wrong_kind(w),
            },
            NativeAction::SetValue(value) => match w.kind {
                K::Slider => {
                    w.value = *value;
                    Some(Event::ValueChanged { id, value: *value })
                }
                K::NumberInput => {
                    w.value = value.clamp(w.min, w.max);
                    Some(Event::ValueChanged { id, value: w.value })
                }
                _ => return wrong_kind(w),
            },
            // An arrow click at a bound changes nothing and emits nothing.
            NativeAction::Step(up) => match w.kind {
                K::NumberInput => {
                    let delta = if *up { w.step } else { -w.step };
                    let value = (w.value + delta).clamp(w.min, w.max);
                    (value != w.value).then(|| {
                        w.value = value;
                        Event::ValueChanged { id, value }
                    })
                }
                _ => return wrong_kind(w),
            },
            NativeAction::Select(index) => match w.kind {
                K::Select | K::RadioGroup if *index < w.items.len() => {
                    w.selected = *index;
                    Some(Event::SelectionChanged { id, index: *index })
                }
                K::Select | K::RadioGroup => {
                    return Err(format!(
                        "index {index} out of range ({} items)",
                        w.items.len()
                    ))
                }
                _ => return wrong_kind(w),
            },
            NativeAction::Hover(hovered) => Some(Event::HoverChanged {
                id,
                hovered: *hovered,
            }),
            NativeAction::Focus => {
                self.move_focus(Some(id));
                None
            }
            other => return Err(format!("recorder does not support {other:?}")),
        };
        if let Some(event) = event {
            self.event(event);
        }
        self.answer_file_dialogs();
        Ok(())
    }

    fn input(&mut self, input: &Input) -> Result<(), String> {
        match input {
            Input::Key {
                window,
                key,
                modifiers,
            } => {
                if !self.mirror.windows.contains_key(window) {
                    return Err(format!("no window {}", window.0));
                }
                // The input method has first refusal on every key, Tab
                // included (see the headless reference).
                match tab_direction(*key, *modifiers) {
                    Some(forward) if !self.composing_in(*window) => self.tab(*window, forward),
                    _ => self.press_key(*window, *key, *modifiers),
                }
            }
            Input::Compose { id, text } => {
                let w = self.text_input(*id)?;
                let before = std::mem::replace(&mut w.text, text.clone());
                w.composing = true;
                w.composition_base.get_or_insert(before);
                self.event(Event::TextEdited(
                    TextEdit::new(*id, text.clone()).composing(true),
                ));
            }
            Input::CommitComposition { id, text } => self.end_composition(*id, Some(text))?,
            Input::CancelComposition { id } => self.end_composition(*id, None)?,
            Input::Scale { window, scale } => {
                if !self.mirror.windows.contains_key(window) {
                    return Err(format!("no window {}", window.0));
                }
                // Headless starts every window at scale 1 and reports only
                // changes.
                let previous = self.scales.insert(*window, *scale).unwrap_or(1.0);
                if previous != *scale {
                    self.event(Event::WindowScaleChanged {
                        window: *window,
                        scale: *scale,
                    });
                }
            }
            Input::SystemAppearance(appearance) => {
                self.mirror.system_appearance = *appearance;
                let windows: Vec<WindowId> = self.mirror.windows.keys().copied().collect();
                for window in windows {
                    let w = self.mirror.windows.get_mut(&window).expect("known window");
                    if w.appearance == WindowAppearance::System && w.effective != *appearance {
                        w.effective = *appearance;
                        self.event(Event::WindowAppearanceChanged {
                            window,
                            appearance: *appearance,
                        });
                    }
                }
            }
            Input::RespondToNextFileDialog(response) => self.armed.push_back(response.clone()),
        }
        self.answer_file_dialogs();
        Ok(())
    }

    fn read_field(&self, id: WidgetId, field: Field) -> Result<Option<String>, String> {
        let w = self
            .mirror
            .widgets
            .get(&id)
            .ok_or_else(|| format!("no widget {id}"))?;
        Ok(field_of(
            w.kind,
            field,
            FieldValues {
                tooltip: w.tooltip.clone(),
                selectable: w.selectable,
                line_limit: w.line_limit,
                truncation: format!("{:?}", w.truncation),
                control_size: format!("{:?}", w.control_size),
                button_style: format!("{:?}", w.button_style),
                indeterminate: w.indeterminate,
            },
        ))
    }

    fn window_action(&mut self, window: WindowId, action: &WindowAction) -> Result<(), String> {
        let w = self
            .mirror
            .windows
            .get_mut(&window)
            .ok_or_else(|| format!("no window {}", window.0))?;
        let event = match action {
            WindowAction::Resize { width, height } => {
                w.width = *width;
                w.height = *height;
                Event::WindowResized {
                    window,
                    width: *width,
                    height: *height,
                }
            }
            WindowAction::RequestClose => Event::WindowCloseRequested { window },
        };
        self.event(event);
        self.answer_file_dialogs();
        Ok(())
    }

    /// Same deterministic clock as `HeadlessUi::advance_timers`: due ticks
    /// fire by ascending timer id, skipping timers stopped meanwhile.
    fn wait(&mut self, ms: u64) {
        let mut due = Vec::new();
        for (&id, (period, elapsed)) in &mut self.mirror.timers {
            *elapsed += ms;
            due.extend(std::iter::repeat_n(id, (*elapsed / *period) as usize));
            *elapsed %= *period;
        }
        due.sort_unstable();
        for id in due {
            if self.mirror.timers.contains_key(&id) {
                self.event(Event::Tick { id });
            }
        }
        self.answer_file_dialogs();
    }

    fn begin_step(&mut self, index: usize, description: &str) {
        let _ = writeln!(self.log, "# step {index}: {description}");
    }
}

/// Keys a focused text-entry control consumes; the same table as the
/// headless reference's (`is_editing_key` in `aluminium-core/src/headless.rs`).
fn is_editing_key(key: Key, modifiers: Modifiers) -> bool {
    let shift_only = (modifiers | Modifiers::SHIFT) == Modifiers::SHIFT;
    let primary = Modifiers::PRIMARY;
    let apple = cfg!(any(target_os = "macos", target_os = "ios"));
    match key {
        Key::Character(_) if shift_only => true,
        Key::Character(c) => {
            let editing = (modifiers == primary || modifiers == (primary | Modifiers::SHIFT))
                && (matches!(c, 'a' | 'c' | 'v' | 'x' | 'z') || (!apple && c == 'y'));
            let emacs = apple
                && modifiers == Modifiers::CONTROL
                && matches!(
                    c,
                    'a' | 'b' | 'd' | 'e' | 'f' | 'h' | 'k' | 'n' | 'o' | 'p' | 't' | 'v' | 'y'
                );
            editing || emacs
        }
        Key::Space => shift_only,
        Key::ArrowLeft
        | Key::ArrowRight
        | Key::ArrowUp
        | Key::ArrowDown
        | Key::Home
        | Key::End
        | Key::PageUp
        | Key::PageDown
        | Key::Backspace
        | Key::Delete => true,
        _ => false,
    }
}
