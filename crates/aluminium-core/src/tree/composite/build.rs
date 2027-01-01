//! What a kind's build function sees: the composite's props, slots and
//! event emitters.

use super::{values, ColorSpec, CompositeSpec, Value};
use crate::protocol::{CellKey, ColumnId, Prop};
use crate::reactive::{create_scope, effect, signal, untrack, Scope, Signal};
use crate::rows::RowStore;
use crate::runtime::tree::{CallbackId, EventMask, NodeEventKind, NodeId};
use crate::runtime::CoreInner;
use crate::style::Style;
use crate::theme::{Color, Insets, Length};
use crate::view::{Menu, View};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

/// The runtime state of one composite node.
pub(crate) struct CompositeState {
    pub id: NodeId,
    pub spec: &'static CompositeSpec,
    /// Unbound props the client set (absent: the default).
    pub props: RefCell<HashMap<&'static str, Value>>,
    /// Bound and live props, one signal each (see
    /// [`super::PropSpec::bound`] and [`super::PropSpec::live`]).
    pub bound: HashMap<&'static str, Signal<Value>>,
    /// Bumped when an unbound prop or a slot changes, here or in a
    /// composite rendered as part of this one: the expansion re-renders.
    pub version: Signal<u64>,
    /// Slot contents, in the kind's slot order.
    pub slots: RefCell<Vec<(&'static str, Vec<NodeId>)>>,
    /// The composite whose slot holds this one, if any.
    pub owner: Cell<Option<NodeId>>,
    /// Owns the node's signals and its expansion; disposed when the node
    /// is removed.
    pub scope: Scope,
    /// The style the client set (`Op::SetStyle`).
    pub style: Signal<Style>,
    /// That style with its tokens resolved in the theme where the
    /// expansion's root is mounted: its outer layout (size, flex, margins,
    /// alignment) lies over that root.
    pub outer: RefCell<Option<Style>>,
    /// The widget props the client set on the node (`Op::SetProp`), at most
    /// one of a kind: laid over what the expansion mounts, if it is mounted.
    pub client_props: RefCell<Vec<Prop>>,
    /// What the client listens for: the node's `listen`, within reach of a
    /// handler without the core.
    pub listening: Rc<Cell<EventMask>>,
    /// Bound to the control the kind renders, across renders: the client's
    /// `Focus` reaches it, and its events carry the editor's edit count
    /// and composition state.
    pub focus: crate::view::FocusHandle,
    /// Its owner reads it as data ([`SlotChild::as_kind`]) rather than
    /// rendering it: its own theme reaches what the owner builds from it
    /// through [`Composite::in_own_theme`].
    pub data: Cell<bool>,
    /// The public edit count of a text kind (see [`EditCount`]).
    pub edits: Cell<EditCount>,
    /// Writes to stream props not taken yet, in order.
    pub queue: RefCell<Vec<(&'static str, Value)>>,
    /// Bumped by each stream write.
    pub streamed: Signal<u64>,
    /// Objects the kind keeps across renders ([`Composite::keep`]).
    pub kept: RefCell<HashMap<std::any::TypeId, Rc<dyn std::any::Any>>>,
    /// Closes what the node's picker has open ([`super::host::SUBJECT`]).
    pub on_another: RefCell<Option<Rc<dyn Fn()>>>,
    /// The selection the client asked for last, or was told of since.
    pub asked: RefCell<Vec<String>>,
    /// Whether it asked since the list was last looked at.
    pub unchecked: Cell<bool>,
    /// What the list had selected when it did: it may keep that, also a
    /// sidebar's destination that a filter hides.
    pub had: RefCell<Vec<String>>,
    /// The last selection of the client's that was accepted.
    pub granted: RefCell<Vec<String>>,
    /// Which of some keys the list built now can have selected
    /// ([`Composite::bound_selection`]).
    pub selects: RefCell<Option<Selects>>,
    /// How often the client said that the node stands for something else.
    pub subjects: Rc<Cell<u64>>,
    /// Shown as disabled: no whole record came to it ([`super::host::Stale`]).
    pub unavailable: Cell<bool>,
}

/// The keys, of those given, that a list can have selected.
pub(crate) type Selects = Rc<dyn Fn(&[String]) -> Vec<String>>;

/// A text kind's edit count as the client sees it: it outlives the native
/// editor, which a tier change (native to themed) replaces with one whose
/// own count starts again. The public count continues from where the old
/// editor's left off.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct EditCount {
    /// The editor the count follows.
    pub widget: Option<crate::protocol::WidgetId>,
    /// That editor's own count when it took over (0: from its mount).
    pub at_bind: u64,
    /// The public count then.
    pub base: u64,
    /// The public count last seen.
    pub last: u64,
}

impl CompositeState {
    /// The current value of `name`, with the default filled in.
    pub(crate) fn value(&self, name: &str) -> Value {
        if name == "enabled" && self.unavailable.get() {
            return Value::Bool(false);
        }
        let Some(spec) = self.spec.prop(name) else {
            return Value::Null;
        };
        let value = match self.bound.get(spec.name) {
            Some(signal) => untrack(|| signal.get()),
            None => self
                .props
                .borrow()
                .get(spec.name)
                .cloned()
                .unwrap_or(Value::Null),
        };
        match value {
            Value::Null => spec.default.value(),
            value => value,
        }
    }

    /// The nodes in slot `name`.
    pub(crate) fn slot(&self, name: &str) -> Vec<NodeId> {
        self.slots
            .borrow()
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, children)| children.clone())
            .unwrap_or_default()
    }

    /// Every node in every slot.
    pub(crate) fn slot_children(&self) -> Vec<NodeId> {
        self.slots
            .borrow()
            .iter()
            .flat_map(|(_, c)| c.iter().copied())
            .collect()
    }
}

/// A composite as its kind's build function sees it.
///
/// Reads are untracked: the composite re-renders when one of its unbound
/// props or slots changes (or one of a composite it renders as part of
/// itself), whatever the build function read.
#[derive(Clone)]
pub struct Composite {
    pub(crate) state: Rc<CompositeState>,
    pub(crate) core: Weak<RefCell<CoreInner>>,
}

impl Composite {
    /// The composite's node.
    pub fn id(&self) -> NodeId {
        self.state.id
    }

    /// A focus handle that lives as long as the node. A kind binds it to
    /// the control a client's `Focus` should reach (and, for a text kind,
    /// the editor whose edits it reports).
    pub fn focus(&self) -> &crate::view::FocusHandle {
        &self.state.focus
    }

    /// Build `view` in this node's op theme, if it has one, or else the
    /// theme of the nearest owner that is itself read as data (a `Field`
    /// in a `Section` in a `Form`). For what a kind read as data renders:
    /// its own expansion, which would apply its theme, never runs. A theme
    /// set or cleared later re-renders the owner.
    pub fn in_own_theme(&self, view: impl FnOnce() -> View + 'static) -> View {
        match super::host::data_theme(&self.core, &self.state) {
            Some(theme) => super::host::themed(theme, view),
            None => view(),
        }
    }

    /// Whether the kind shows itself as disabled: the client's record for it
    /// was refused ([`Op::SetRecord`](super::super::Op::SetRecord)). One with
    /// an `enabled` prop finds that `false`.
    pub(crate) fn is_unavailable(&self) -> bool {
        self.state.unavailable.get()
    }

    /// The composite's kind.
    pub fn spec(&self) -> &'static CompositeSpec {
        self.state.spec
    }

    /// The prop `name` as sent (its default when unset).
    pub fn value(&self, name: &str) -> Value {
        self.state.value(name)
    }

    /// Whether the client ever wrote the prop `name` (one that is not bound),
    /// be it with `Null`: one it may write again.
    pub(crate) fn written(&self, name: &str) -> bool {
        self.state.props.borrow().contains_key(name)
    }

    /// A text prop (empty when unset or not text).
    pub fn text(&self, name: &str) -> String {
        match self.value(name) {
            Value::Text(t) => t,
            _ => String::new(),
        }
    }

    /// An optional text prop.
    pub fn opt_text(&self, name: &str) -> Option<String> {
        match self.value(name) {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }

    /// A flag.
    pub fn flag(&self, name: &str) -> bool {
        matches!(self.value(name), Value::Bool(true))
    }

    /// A number (an integer converts).
    pub fn number(&self, name: &str) -> f64 {
        match self.value(name) {
            Value::Number(n) => n,
            Value::Int(i) => i as f64,
            _ => 0.0,
        }
    }

    /// An enumeration's variant name (the default when unset).
    pub fn choice(&self, name: &str) -> String {
        self.text(name)
    }

    /// A colour prop, tokens included.
    pub fn color(&self, name: &str) -> Option<Color> {
        match self.value(name) {
            Value::Color(spec) => values::color(&spec),
            _ => None,
        }
    }

    /// The bound colour prop `name`, for a builder's reactive colour: a new
    /// colour is patched in place. `None` while it is unset; setting and
    /// clearing it re-render the composite (`host::set_prop`).
    pub fn bound_color(&self, name: &str) -> Option<impl Fn() -> Color + 'static> {
        let first = self.color(name)?;
        let color = self.bound::<Option<ColorSpec>>(name);
        Some(move || {
            color
                .with(|c| c.as_ref().and_then(values::color))
                .unwrap_or(first)
        })
    }

    /// A length prop, tokens included.
    pub fn length(&self, name: &str) -> Option<Length> {
        values::length_value(&self.value(name))
    }

    /// A prop of a length per edge ([`super::PropType::Insets`]), tokens
    /// included. An edge that is not given has none.
    pub fn insets(&self, name: &str) -> Option<Insets> {
        let value = self.value(name);
        let Value::Record(edges) = value else {
            return values::length_value(&value).map(Insets::all);
        };
        let edge = |name| {
            let given = edges.iter().rev().find(|(n, _)| n == name);
            let length = given.and_then(|(_, v)| values::length_value(v));
            length.unwrap_or(Length::Points(0.0))
        };
        Some(Insets {
            left: edge("left"),
            top: edge("top"),
            right: edge("right"),
            bottom: edge("bottom"),
        })
    }

    /// A list of texts.
    pub fn texts(&self, name: &str) -> Vec<String> {
        match self.value(name) {
            Value::List(items) => items
                .into_iter()
                .filter_map(|v| match v {
                    Value::Text(t) => Some(t),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// A single record.
    pub fn record(&self, name: &str) -> Option<Record> {
        match self.value(name) {
            Value::Record(fields) => Some(Record(fields)),
            _ => None,
        }
    }

    /// A list of records.
    pub fn records(&self, name: &str) -> Vec<Record> {
        Record::list(self.value(name)).unwrap_or_default()
    }

    /// The bound prop `name` as a typed signal for a control's `.bind(..)`:
    /// the client's writes reach the control and the control's writes are
    /// kept as the prop's value. Lives as long as the current render.
    pub fn bound<T: Bindable>(&self, name: &str) -> Signal<T> {
        self.bound_reporting(name, |_: T| {})
    }

    /// [`Composite::bound`], calling `report` with each value the control
    /// writes (the user's changes), not with the client's: the hook for a
    /// semantic event the control has no callback for.
    pub fn bound_reporting<T: Bindable>(
        &self,
        name: &str,
        report: impl Fn(T) + 'static,
    ) -> Signal<T> {
        let spec = self
            .state
            .spec
            .prop(name)
            .unwrap_or_else(|| panic!("{} has no prop {name:?}", self.state.spec.name));
        let source = *self.state.bound.get(spec.name).unwrap_or_else(|| {
            panic!(
                "prop {name:?} of {} is not declared bound",
                self.state.spec.name
            )
        });
        let default = spec.default;
        let read = move |v: &Value| -> T {
            match v {
                Value::Null => T::from_value(&default.value()),
                v => T::from_value(v),
            }
            .unwrap_or_else(|| T::from_value(&default.value()).unwrap_or_else(T::fallback))
        };
        let typed = signal(untrack(|| source.with(read)));
        effect(move || {
            let v = source.with(read);
            if untrack(|| typed.with(|t| *t != v)) {
                typed.set(v);
            }
        });
        // Compared as `T`: an unset source already means its default, so
        // the first read (`Null` as `[]`) is no change to write or report.
        let (core, id, name) = (self.core.clone(), self.state.id, spec.name);
        effect(move || {
            let typed_value = typed.get();
            if untrack(|| source.with(read) != typed_value) {
                super::record::control_writes(&core, id, name, || untrack(|| source.get()));
                source.set(typed_value.to_value());
                untrack(|| report(typed_value));
            }
        });
        typed
    }

    /// The bound `selected` prop of a kind that selects rows. `Selected`
    /// tells the client what the list has, where that is not what the client
    /// asked for: see `host::hold_selections`. `rows` gives the keys, of
    /// those asked for, that the list can have.
    pub fn bound_selection<T: Bindable>(
        &self,
        rows: impl Fn(&[String]) -> Vec<String> + 'static,
    ) -> Signal<T> {
        let (core, id) = (self.core.clone(), self.state.id);
        let rows: Selects = Rc::new(rows);
        *self.state.selects.borrow_mut() = Some(rows.clone());
        let state = Rc::downgrade(&self.state);
        crate::reactive::on_cleanup(move || {
            let Some(state) = state.upgrade() else { return };
            let mut selects = state.selects.borrow_mut();
            // Not what the next build put there.
            if selects.as_ref().is_some_and(|now| Rc::ptr_eq(now, &rows)) {
                *selects = None;
            }
        });
        super::host::selection_built(&core, id);
        self.bound_reporting("selected", move |_: T| {
            super::host::selection_touched(&core, id, false);
        })
    }

    /// [`Composite::bound_selection`] of a kind with a row store: none of
    /// its disabled rows, and only the first key where `one` is selected.
    pub(crate) fn row_selection<T: Clone + 'static>(
        &self,
        one: bool,
        key: fn(&T) -> &str,
        disabled: fn(&T) -> bool,
    ) -> Signal<Vec<String>> {
        let store = self.row_store::<T>();
        self.bound_selection(move |asked| {
            let asked = if one {
                &asked[..asked.len().min(1)]
            } else {
                asked
            };
            let mut wanted: HashSet<&str> = asked.iter().map(String::as_str).collect();
            let mut has = HashSet::new();
            store.with(|rows| {
                for row in rows {
                    // The rest of a long list is not looked at.
                    if wanted.is_empty() {
                        break;
                    }
                    if let Some(found) = wanted.take(key(row)) {
                        if !disabled(row) {
                            has.insert(found);
                        }
                    }
                }
            });
            asked
                .iter()
                .filter(|k| has.contains(k.as_str()))
                .cloned()
                .collect()
        })
    }

    /// The live prop `name` (see [`super::PropSpec::live`]), as `read` makes
    /// of it, now and whenever the client sets it: the closure is tracked.
    pub fn live<T: 'static>(
        &self,
        name: &str,
        read: impl Fn(Value) -> T + 'static,
    ) -> Rc<dyn Fn() -> T> {
        let spec = self.state.spec.prop(name).filter(|p| p.live);
        let spec =
            spec.unwrap_or_else(|| panic!("{} has no live prop {name:?}", self.state.spec.name));
        let source = self.state.bound[spec.name];
        let state = self.state.clone();
        let switches = spec.name == "enabled";
        Rc::new(move || {
            // Told of by the version.
            if switches && state.version.with(|_| state.unavailable.get()) {
                return read(Value::Bool(false));
            }
            read(match source.get() {
                Value::Null => spec.default.value(),
                value => value,
            })
        })
    }

    /// Pass each write to the stream prop `name` (see
    /// [`super::PropSpec::stream`]) to `sink`, in order: those made before
    /// this render (before the node was shown, too), then each later one.
    pub fn stream(&self, name: &'static str, sink: impl Fn(Value) + 'static) {
        self.streams(&[name], move |_, value| sink(value));
    }

    /// [`Composite::stream`] for several props whose writes act on the same
    /// thing (a log's `append` and `clear`): `sink` gets them in the order
    /// they were made, whichever prop each was to. A write is passed on
    /// once, and never again by a later render.
    pub fn streams(&self, names: &[&'static str], sink: impl Fn(&str, Value) + 'static) {
        for name in names {
            assert!(
                self.state.spec.prop(name).is_some_and(|p| p.stream),
                "{} has no stream prop {name:?}",
                self.state.spec.name
            );
        }
        let (state, names) = (self.state.clone(), names.to_vec());
        effect(move || {
            state.streamed.get();
            let taken: Vec<(&'static str, Value)> = {
                let mut queue = state.queue.borrow_mut();
                let (taken, rest) = std::mem::take(&mut *queue)
                    .into_iter()
                    .partition(|(n, _)| names.contains(n));
                *queue = rest;
                taken
            };
            untrack(|| {
                for (name, value) in taken {
                    sink(name, value);
                }
            });
        });
    }

    /// The `T` this node keeps across renders, made by `make` the first
    /// time: a handle whose widget state must outlive a re-render.
    pub fn keep<T: Clone + 'static>(&self, make: impl FnOnce() -> T) -> T {
        let id = std::any::TypeId::of::<T>();
        if let Some(kept) = self.state.kept.borrow().get(&id) {
            if let Some(t) = kept.downcast_ref::<T>() {
                return t.clone();
            }
        }
        // Its signals live as long as the node, not as this render.
        let t = crate::reactive::run_in_scope(self.state.scope, make);
        self.state.kept.borrow_mut().insert(id, Rc::new(t.clone()));
        t
    }

    /// The rows of a kind whose `rows` prop edits its `items`
    /// ([`super::CompositeSpec::rows`]). They are made as the client writes
    /// them ([`Composite::write_rows`]), shown or not, and kept across
    /// renders: an edit outlives a change of any other prop, and what a row
    /// names (a cell factory) is held from the write until the row goes.
    pub(crate) fn row_store<T: Clone + 'static>(&self) -> RowStore<T> {
        self.keep(|| RowStore::new(Vec::new()))
    }

    /// Carry a write to `items` or `rows` out on the kind's row store,
    /// making each new row with `make(composite, index, record)`. `false`
    /// refuses the write: an edit in it names rows that are not there.
    pub(crate) fn write_rows<T: HasViews + 'static>(
        &self,
        write: RowsWrite,
        make: fn(&Composite, usize, &Record) -> T,
    ) -> bool {
        let store = self.row_store::<T>();
        let make = |i: usize, record: &Record| make(self, i, record);
        match write {
            RowsWrite::Items(items) => {
                let records = Record::list(items).unwrap_or_default();
                let rows = records.iter().enumerate().map(|(i, r)| make(i, r));
                store.set_all(rows.collect());
                true
            }
            RowsWrite::Again => {
                let mut rows: Vec<T> = (0..store.len()).filter_map(|i| store.get(i)).collect();
                rows.iter_mut().for_each(|row| row.renew(self));
                store.set_all(rows);
                true
            }
            RowsWrite::Edits(edits) => {
                crate::components::content::table::apply_row_edits(&store, edits, &make)
            }
        }
    }

    /// The menu the client gave this node (`Op::SetContextMenu`), built
    /// from its entries as they are each time it opens. A kind that shows
    /// it says so ([`super::CompositeSpec::takes_context_menu`]).
    pub(crate) fn client_menu(&self) -> Option<Rc<dyn Fn() -> Menu>> {
        crate::runtime::shell_ops::client_menu(&self.core.upgrade()?, self.id(), None)
    }

    /// [`Composite::client_menu`] for rows: `RowMenuShown` names the rows it
    /// opens for, and so does each command chosen in it.
    pub(crate) fn row_menu(&self) -> Option<impl Fn(Vec<String>) -> Menu + Clone + 'static> {
        self.client_menu()?;
        let (core, id) = (self.core.clone(), self.id());
        Some(move |keys: Vec<String>| match core.upgrade() {
            Some(rc) => crate::runtime::shell_ops::row_menu(&rc, id, keys),
            None => Menu::new(""),
        })
    }

    /// The cell factory `id`, kept by each row that names it: it retires
    /// when the last row has gone and its last cell with it.
    pub(crate) fn cell_factory(&self, id: u64) -> Option<CellFactory> {
        let factory = CallbackId(id);
        let kept = crate::runtime::shell_ops::keep_factory(&self.core.upgrade()?, factory);
        Some(CellFactory(Rc::new(FactoryState {
            table: self.id(),
            factory,
            core: self.core.clone(),
            _kept: kept,
            cell: RefCell::new(None),
            views: Cell::new(0),
        })))
    }

    /// The nodes in slot `name`.
    pub fn slot(&self, name: &str) -> Vec<SlotChild> {
        self.state
            .slot(name)
            .into_iter()
            .map(|id| SlotChild::new(id, &self.core))
            .collect()
    }

    /// The first node in slot `name`.
    pub fn first(&self, name: &str) -> Option<SlotChild> {
        self.slot(name).into_iter().next()
    }

    /// Mark `builder`'s element as this composite's control: the widget the
    /// client's own props go to (`Op::SetProp` on the node), and which goes
    /// back to the default of a prop the kind stops setting. Every kind with
    /// client props other than `Hidden` marks one.
    ///
    /// Only the mark: the client's values are laid over what is built
    /// (`Tree::set_client_props`), so no builder sees them and none runs when
    /// one changes. An empty text or `false` means "not set", and the kind's
    /// own value shows: a client cannot show what the kind hides from
    /// assistive technology.
    pub(crate) fn control<B: crate::view::ElementBuilder>(&self, mut builder: B) -> B {
        builder.el_mut().interaction.client = Some(self.state.id);
        builder
    }

    /// Report `kind` for this composite now (if the client listens for it).
    pub fn emit(&self, kind: NodeEventKind) {
        super::host::emit(&self.core, self.state.id, kind);
    }

    /// A handler that reports `kind` each time it is called.
    pub fn emitter(&self, kind: NodeEventKind) -> impl Fn() + 'static {
        let (core, id) = (self.core.clone(), self.state.id);
        move || super::host::emit(&core, id, kind.clone())
    }

    /// A handler that reports `make(value)` each time it is called.
    pub fn emitter_with<T>(
        &self,
        make: impl Fn(T) -> NodeEventKind + 'static,
    ) -> impl Fn(T) + 'static {
        let (core, id) = (self.core.clone(), self.state.id);
        move |value| super::host::emit(&core, id, make(value))
    }

    /// The handler of a control's focus. Most clients listen to none, and
    /// the focus goes over every control on its way: without a listener it
    /// looks nothing up in the core.
    pub(crate) fn focus_emitter(&self) -> impl Fn(bool) + 'static {
        let listening = self.state.listening.clone();
        let (core, id) = (self.core.clone(), self.state.id);
        move |focused| {
            if listening.get().contains(EventMask::FOCUS) {
                super::host::emit(&core, id, NodeEventKind::FocusChanged(focused));
            }
        }
    }

    /// Whether the client listens for any of the events in `mask`.
    pub fn listens(&self, mask: crate::runtime::tree::EventMask) -> bool {
        super::host::listens(&self.core, self.state.id, mask)
    }

    /// Whether the client listens for `Activated` now, for what a row offers
    /// assistive technology: it may listen, or stop, with the list shown.
    pub(crate) fn hears_activation(&self) -> Rc<dyn Fn() -> bool> {
        let hears = self.keep(|| HearsActivation(signal(self.listens(EventMask::ACTIVATED))));
        Rc::new(move || hears.0.get())
    }

    /// Whether the client listened for any of `mask` when the node was first
    /// shown, for a kind that is something else for a listener (a button, a
    /// grid that takes keys). It stays what it is from then on, as a native
    /// role does. Ask on every build, also while the answer makes no
    /// difference (`matters`), so that it is known when it does: `instead`
    /// then tells a client that listens later what to do.
    pub(crate) fn mounted_listening(
        &self,
        mask: crate::runtime::tree::EventMask,
        matters: bool,
        instead: &'static str,
    ) -> bool {
        let mounted = self.keep(|| MountedListening {
            mask,
            listening: Rc::new(self.listens(mask).into()),
            batch: self
                .core
                .upgrade()
                .map(|rc| rc.borrow().presentation.chrome.batches),
            matters: Rc::default(),
            instead,
        });
        mounted.matters.set(matters);
        mounted.listening.get()
    }
}

/// What [`Composite::hears_activation`] reads, kept with the node.
#[derive(Clone, Copy)]
struct HearsActivation(Signal<bool>);

/// What [`Composite::mounted_listening`] found, kept with the node.
#[derive(Clone)]
struct MountedListening {
    mask: crate::runtime::tree::EventMask,
    listening: Rc<std::cell::Cell<bool>>,
    /// The batch it was mounted in: until that is sent nothing is shown, and
    /// the order of the ops in it does not matter.
    batch: Option<u64>,
    /// Whether the last build was one thing or the other for it.
    matters: Rc<std::cell::Cell<bool>>,
    instead: &'static str,
}

/// What a change of a composite's listeners means for it.
pub(crate) enum Listened {
    /// Nothing: it is what it is.
    Same,
    /// It is not shown yet, and is to be built as the other thing.
    Rebuild,
    /// It is shown and the listener comes too late: what to do instead.
    TooLate(&'static str),
}

impl CompositeState {
    /// The signal of [`Composite::hears_activation`], if `events` change it.
    pub(crate) fn activation_heard(&self, events: EventMask) -> Option<(Signal<bool>, bool)> {
        let kept = self.kept.borrow();
        let hears = kept.get(&std::any::TypeId::of::<HearsActivation>())?;
        let HearsActivation(signal) = *hears.downcast_ref()?;
        let now = events.contains(EventMask::ACTIVATED);
        (untrack(|| signal.get()) != now).then_some((signal, now))
    }

    /// The client now listens for `events`, in `batch`.
    pub(crate) fn listened(&self, events: crate::runtime::tree::EventMask, batch: u64) -> Listened {
        let kept = self.kept.borrow();
        let mounted = kept
            .get(&std::any::TypeId::of::<MountedListening>())
            .and_then(|kept| kept.downcast_ref::<MountedListening>());
        let Some(mounted) = mounted else {
            return Listened::Same;
        };
        let now = events.0 & mounted.mask.0 != 0;
        if now == mounted.listening.get() {
            Listened::Same
        } else if mounted.batch == Some(batch) {
            mounted.listening.set(now);
            Listened::Rebuild
        } else if now && mounted.matters.get() {
            Listened::TooLate(mounted.instead)
        } else {
            Listened::Same
        }
    }
}

/// The name of a widget prop a client may set on some composite, as
/// [`super::CompositeSpec::client_props`] lists it.
pub(crate) fn client_prop_name(prop: &Prop) -> Option<&'static str> {
    Some(match prop {
        Prop::Hidden(_) => "Hidden",
        Prop::Tooltip(_) => "Tooltip",
        Prop::AccessibilityLabel(_) => "AccessibilityLabel",
        Prop::AccessibilityHelp(_) => "AccessibilityHelp",
        Prop::AccessibilityHidden(_) => "AccessibilityHidden",
        Prop::AccessibilityIdentifier(_) => "AccessibilityIdentifier",
        Prop::AccessibilitySelected(_) => "AccessibilitySelected",
        Prop::AccessibilityRequired(_) => "AccessibilityRequired",
        _ => return None,
    })
}

/// The widget prop a kind's own prop `name` sets on its control.
#[cfg(test)]
pub(crate) fn widget_prop(name: &str) -> Option<Prop> {
    Some(match name {
        "a11yLabel" => Prop::AccessibilityLabel(String::new()),
        "a11yHidden" => Prop::AccessibilityHidden(false),
        "controlSize" => Prop::ControlSize(Default::default()),
        _ => return None,
    })
}

/// Whether `spec` is a container (a list, a table, a sidebar) whose optional
/// `label` is the accessible name of the widget at its root, which is then
/// its control as [`Composite::control`] has it. The kinds of one widget
/// mark theirs themselves.
pub(crate) fn names_its_root(spec: &super::CompositeSpec) -> bool {
    let label = spec.props.iter().find(|p| p.name == "label");
    spec.client_props == super::CONTAINER_PROPS
        && label.is_some_and(|p| p.ty == super::PropType::OptText)
}

impl CompositeState {
    /// The client's widget props that are set, but for `Hidden`.
    pub(crate) fn widget_props(&self) -> Vec<Prop> {
        let props = self.client_props.borrow();
        let set =
            |p: &&Prop| crate::runtime::tree::store::prop_default(p).is_some_and(|d| d != **p);
        props.iter().filter(set).cloned().collect()
    }

    /// Whether the client hid it.
    pub(crate) fn is_hidden(&self) -> bool {
        self.client_props.borrow().contains(&Prop::Hidden(true))
    }
}

/// A client callback that builds a view for a row (a table's cell, a list
/// row's accessory; `WAVE6.md` §2.5), as the row's record keeps it: its
/// clones are the same one.
///
/// The cell belongs to the record, not to one mount of it. A row built
/// again from the same record (a composed list builds every row again when
/// one changes, and any list does when another of its props changes) shows
/// the content it has; a cell nothing shows once the update has settled
/// ends.
#[derive(Clone)]
pub(crate) struct CellFactory(Rc<FactoryState>);

struct FactoryState {
    table: NodeId,
    factory: CallbackId,
    core: Weak<RefCell<CoreInner>>,
    _kept: Rc<crate::runtime::shell_ops::Registration>,
    cell: RefCell<Option<RecordedCell>>,
    /// How many views show the cell: 1, or 2 while one replaces another.
    views: Cell<u32>,
}

/// A cell that was asked for and not ended.
struct RecordedCell {
    key: CellKey,
    content: Signal<Option<NodeId>>,
    /// Owns `content`.
    scope: Scope,
}

impl FactoryState {
    /// The content of the record's cell, which is asked for if it is not
    /// live. `column` tells the client's log which cell it is.
    fn show(&self, column: ColumnId) -> Signal<Option<NodeId>> {
        self.views.set(self.views.get() + 1);
        if let Some(cell) = &*self.cell.borrow() {
            return cell.content;
        }
        let (scope, content) = crate::reactive::without_scope(|| create_scope(|| signal(None)));
        if let Some(rc) = self.core.upgrade() {
            use crate::runtime::shell_ops::want_cell;
            let key = want_cell(&rc, self.table, self.factory, column, content);
            *self.cell.borrow_mut() = Some(RecordedCell {
                key,
                content,
                scope,
            });
        }
        content
    }

    /// End the cell, unless a view shows it again.
    fn settle(&self) {
        if self.views.get() == 0 {
            self.end();
        }
    }

    fn end(&self) {
        let Some(cell) = self.cell.borrow_mut().take() else {
            return;
        };
        // With the core busy its table is being removed, and that ends the
        // cells still live (`ShellOps::forget_node`).
        if let Some(rc) = self.core.upgrade().filter(|rc| rc.try_borrow().is_ok()) {
            crate::runtime::shell_ops::release_cells(&rc, vec![cell.key]);
        }
        if crate::reactive::runtime_available() {
            crate::reactive::dispose_scope(cell.scope);
        }
    }
}

impl CellFactory {
    /// This one, or `old` if it is of the same callback: its cell stays.
    pub(crate) fn or_old(self, old: Option<&CellFactory>) -> CellFactory {
        match old {
            Some(old) if old.0.factory == self.0.factory => old.clone(),
            _ => self,
        }
    }

    /// Another one of the same callback, with a cell of its own.
    pub(crate) fn renewed(&self, c: &Composite) -> Option<CellFactory> {
        c.cell_factory(self.0.factory.0)
    }

    /// The view of the cell. Mounted, it asks the client for its content
    /// (`CellsWanted`) and shows it once it is attached; unmounted, it ends
    /// the cell (`CellsReleased`), whose content is disposed then, or when
    /// it arrives.
    pub(crate) fn view(&self, column: ColumnId) -> View {
        let state = self.0.clone();
        let build = move || -> View {
            let content = state.show(column);
            crate::reactive::on_cleanup(move || {
                state.views.set(state.views.get() - 1);
                let later = state.clone();
                let settled = async move { later.settle() };
                if let Err(_no_core) = crate::runtime::spawn_local(settled) {
                    state.settle();
                }
            });
            crate::view::Dyn::new(move || match content.get() {
                Some(node) => View {
                    place: None,
                    node: crate::view::ViewNode::Adopt(crate::view::AdoptView::new(node)),
                },
                None => crate::view::Column::new().into(),
            })
            .into()
        };
        View {
            place: None,
            node: crate::view::ViewNode::Scoped(crate::view::ScopedView {
                told: None,
                shape: crate::view::ViewShape::Unknown,
                build: Box::new(build),
                scope: None,
                control: None,
                inline: None,
            }),
        }
    }
}

/// A client's write to the rows of a kind that has them.
pub enum RowsWrite {
    /// To `items`: every row.
    Items(Value),
    /// To the prop that edits them: a list of edits.
    Edits(Value),
    /// The rows that are there, with new views.
    Again,
}

/// A row that names the views in it.
pub(crate) trait HasViews: Clone {
    /// Give it views of its own in place of those it has.
    fn renew(&mut self, c: &Composite);
    /// It takes the place of `old`: the views that both name stay, if it is
    /// the same row.
    fn take_over(&mut self, old: &Self);
}

/// One node in a composite's slot.
pub struct SlotChild {
    id: NodeId,
    composite: Option<Rc<CompositeState>>,
    core: Weak<RefCell<CoreInner>>,
}

impl SlotChild {
    pub(super) fn new(id: NodeId, core: &Weak<RefCell<CoreInner>>) -> Self {
        let composite = core
            .upgrade()
            .and_then(|rc| rc.borrow().composite.composites.get(&id).cloned());
        Self {
            id,
            composite,
            core: core.clone(),
        }
    }

    /// The node.
    pub fn id(&self) -> NodeId {
        self.id
    }

    /// The child as a composite of kind `spec`, to read as data (a `Form`
    /// reads its `Section`s).
    pub fn as_kind(&self, spec: &CompositeSpec) -> Option<Composite> {
        self.composite
            .as_ref()
            .filter(|s| s.spec.kind == spec.kind)
            .inspect(|state| state.data.set(true))
            .map(|state| Composite {
                state: state.clone(),
                core: self.core.clone(),
            })
    }

    /// Whether the child is a composite (of any kind).
    pub fn is_composite(&self) -> bool {
        self.composite.is_some()
    }

    /// The child as a view: a composite renders as part of its parent, any
    /// other node is placed as it is, keeping its widgets.
    pub fn view(&self) -> View {
        match &self.composite {
            Some(state) => super::host::inline_view(&self.core, state.clone()).inlined(self.id),
            None => View {
                place: None,
                node: crate::view::ViewNode::Adopt(crate::view::AdoptView::new(self.id)),
            },
        }
    }
}

/// A record in a records prop (a list row).
#[derive(Clone, PartialEq, Debug)]
pub struct Record(pub Vec<(String, Value)>);

impl Record {
    /// The records of a list; `None` for anything else.
    pub fn list(value: Value) -> Option<Vec<Record>> {
        let Value::List(items) = value else {
            return None;
        };
        let records = items.into_iter().filter_map(|v| match v {
            Value::Record(fields) => Some(Record(fields)),
            _ => None,
        });
        Some(records.collect())
    }

    /// The text field `name`, if set.
    pub fn text(&self, name: &str) -> Option<String> {
        self.0.iter().find_map(|(n, v)| match v {
            Value::Text(t) if n == name => Some(t.clone()),
            _ => None,
        })
    }

    /// The number field `name` (an `Int` too), if set.
    pub fn number(&self, name: &str) -> Option<f64> {
        self.0.iter().find_map(|(n, v)| match v {
            Value::Number(x) if n == name => Some(*x),
            Value::Int(i) if n == name => Some(*i as f64),
            _ => None,
        })
    }

    /// The flag field `name`, if set.
    pub fn flag(&self, name: &str) -> Option<bool> {
        self.0.iter().find_map(|(n, v)| match v {
            Value::Bool(b) if n == name => Some(*b),
            _ => None,
        })
    }

    /// The field `name`'s value, if present.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.iter().find_map(|(n, v)| (n == name).then_some(v))
    }

    /// The count field `name`, if set to one (not negative).
    pub fn count(&self, name: &str) -> Option<u32> {
        self.0.iter().find_map(|(n, v)| match v {
            Value::Int(i) if n == name => u32::try_from(*i).ok(),
            _ => None,
        })
    }
}

/// A type a bound prop can hold.
pub trait Bindable: Clone + PartialEq + 'static {
    fn from_value(value: &Value) -> Option<Self>;
    fn to_value(&self) -> Value;
    /// Used when neither the value nor the default converts.
    fn fallback() -> Self;
}

impl Bindable for bool {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }
    fn to_value(&self) -> Value {
        Value::Bool(*self)
    }
    fn fallback() -> Self {
        false
    }
}

impl Bindable for f64 {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Number(n) => Some(*n),
            Value::Int(i) => Some(*i as f64),
            _ => None,
        }
    }
    fn to_value(&self) -> Value {
        Value::Number(*self)
    }
    fn fallback() -> Self {
        0.0
    }
}

impl Bindable for usize {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Int(i) if *i >= 0 => Some(*i as usize),
            Value::Number(n) if *n >= 0.0 => Some(*n as usize),
            _ => None,
        }
    }
    fn to_value(&self) -> Value {
        Value::Int(*self as i64)
    }
    fn fallback() -> Self {
        0
    }
}

impl Bindable for String {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Text(t) => Some(t.clone()),
            _ => None,
        }
    }
    fn to_value(&self) -> Value {
        Value::Text(self.clone())
    }
    fn fallback() -> Self {
        String::new()
    }
}

impl Bindable for Option<String> {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Text(t) => Some(Some(t.clone())),
            Value::Null => Some(None),
            _ => None,
        }
    }
    fn to_value(&self) -> Value {
        match self {
            Some(t) => Value::Text(t.clone()),
            None => Value::Null,
        }
    }
    fn fallback() -> Self {
        None
    }
}

impl Bindable for Option<ColorSpec> {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Color(color) => Some(Some(color.clone())),
            Value::Null => Some(None),
            _ => None,
        }
    }
    fn to_value(&self) -> Value {
        match self {
            Some(color) => Value::Color(color.clone()),
            None => Value::Null,
        }
    }
    fn fallback() -> Self {
        None
    }
}

impl Bindable for Vec<String> {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::List(items) => items
                .iter()
                .map(|v| match v {
                    Value::Text(t) => Some(t.clone()),
                    _ => None,
                })
                .collect(),
            Value::Null => Some(Vec::new()),
            _ => None,
        }
    }
    fn to_value(&self) -> Value {
        Value::List(self.iter().cloned().map(Value::Text).collect())
    }
    fn fallback() -> Self {
        Vec::new()
    }
}
