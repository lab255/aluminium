//! What a kind's build function sees: the composite's props, slots and
//! event emitters.

use super::{values, CompositeSpec, Value};
use crate::reactive::{effect, signal, untrack, Scope, Signal};
use crate::runtime::tree::{NodeEventKind, NodeId};
use crate::runtime::CoreInner;
use crate::style::Style;
use crate::theme::{Color, Length};
use crate::view::View;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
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
    /// The layout style the client set (`Op::SetStyle`): its outer layout
    /// (size, flex, margins, alignment) is applied to the expansion's root.
    pub style: RefCell<Option<Style>>,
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
}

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
            Some(theme) => crate::theme::ThemeScope::new_with(theme, view).into(),
            None => view(),
        }
    }

    /// The composite's kind.
    pub fn spec(&self) -> &'static CompositeSpec {
        self.state.spec
    }

    /// The prop `name` as sent (its default when unset).
    pub fn value(&self, name: &str) -> Value {
        self.state.value(name)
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

    /// A length prop, tokens included.
    pub fn length(&self, name: &str) -> Option<Length> {
        values::length_value(&self.value(name))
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
        effect(move || {
            let typed_value = typed.get();
            if untrack(|| source.with(read) != typed_value) {
                source.set(typed_value.to_value());
                untrack(|| report(typed_value));
            }
        });
        typed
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
        Rc::new(move || {
            read(match source.get() {
                Value::Null => spec.default.value(),
                value => value,
            })
        })
    }

    /// Render the composite again, as when an unbound prop changes.
    pub fn rerender(&self) {
        if let Some(core) = self.core.upgrade() {
            super::host::bump(&core, self.state.id);
        }
    }

    /// Pass each write to the stream prop `name` (see
    /// [`super::PropSpec::stream`]) to `sink`, in order: those made before
    /// this render (before the node was shown, too), then each later one.
    pub fn stream(&self, name: &str, sink: impl Fn(Value) + 'static) {
        let spec = self
            .state
            .spec
            .prop(name)
            .filter(|p| p.stream)
            .unwrap_or_else(|| panic!("{} has no stream prop {name:?}", self.state.spec.name));
        let (state, name) = (self.state.clone(), spec.name);
        effect(move || {
            state.streamed.get();
            let taken: Vec<Value> = {
                let mut queue = state.queue.borrow_mut();
                let (taken, rest) = std::mem::take(&mut *queue)
                    .into_iter()
                    .partition::<Vec<_>, _>(|(n, _)| *n == name);
                *queue = rest;
                taken.into_iter().map(|(_, v)| v).collect()
            };
            untrack(|| taken.into_iter().for_each(&sink));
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
        let t = make();
        self.state.kept.borrow_mut().insert(id, Rc::new(t.clone()));
        t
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

    /// Whether the client listens for any of the events in `mask`.
    pub fn listens(&self, mask: crate::runtime::tree::EventMask) -> bool {
        super::host::listens(&self.core, self.state.id, mask)
    }
}

/// One node in a composite's slot.
pub struct SlotChild {
    id: NodeId,
    composite: Option<Rc<CompositeState>>,
    core: Weak<RefCell<CoreInner>>,
}

impl SlotChild {
    fn new(id: NodeId, core: &Weak<RefCell<CoreInner>>) -> Self {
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
            Some(state) => super::host::inline_view(&self.core, state.clone()),
            None => View {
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
