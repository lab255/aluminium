//! What a kind's build function sees: the composite's props, slots and
//! event emitters.

use super::{values, ColorSpec, CompositeSpec, Value};
use crate::protocol::Prop;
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
    /// Bound props, one signal each (see [`super::PropSpec::bound`]).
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
    /// The style of the scope this composite is the whole content of
    /// ([`Composite::scoped_view`]), over its own.
    pub scope_style: RefCell<Option<Style>>,
    /// The kind's build has given its root the client's style already
    /// ([`Composite::client_props_on`]).
    pub styled: Cell<bool>,
    /// The widget props the client set on the node (`Op::SetProp`), at most
    /// one of a kind: applied over the expansion's own on every render.
    pub client_props: RefCell<Vec<Prop>>,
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
    /// The client's styles for the root of what this renders, each over the
    /// one before.
    pub fn styles(&self) -> impl Iterator<Item = Style> {
        let own = self.style.borrow().clone();
        own.into_iter().chain(self.scope_style.borrow().clone())
    }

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
            Some(theme) => super::host::themed(theme, view),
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
        match self.value(name) {
            Value::List(items) => items
                .into_iter()
                .filter_map(|v| match v {
                    Value::Record(fields) => Some(Record(fields)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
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

    /// The first node in slot `name` as all of this composite's view: a
    /// composite there takes this one's outer layout, over its own.
    pub fn scoped_view(&self, name: &str) -> Option<View> {
        let child = self.first(name)?;
        if !child.is_composite() {
            return Some(child.view());
        }
        self.state.styled.set(true);
        let style = self.state.styles().reduce(|mut own, scope| {
            super::host::outer_layout(&mut own, &scope);
            own
        });
        Some(child.view_in(style))
    }

    /// The first node in slot `name`.
    pub fn first(&self, name: &str) -> Option<SlotChild> {
        self.slot(name).into_iter().next()
    }

    /// Apply the client's widget props (`Op::SetProp` on the node) to the
    /// builder of the kind's widget, as if the client had called its
    /// methods last. A kind with [`super::WIDGET_PROPS`] calls it.
    ///
    /// The client's value wins, except that an empty text or `false` means
    /// "not set": the kind's own value stays, so a client cannot show what
    /// the kind hides from assistive technology. Without one the prop goes
    /// back to its default on the same widget (`reconcile::patch_element`).
    pub(crate) fn client_props_on<B: crate::view::ElementBuilder>(&self, mut builder: B) -> B {
        let el = builder.el_mut();
        // The style too, here rather than on the finished view: a control
        // becomes a boundary that has no layout of its own, around whichever
        // tier the theme picks. So it is laid out as Rust's builder is.
        for style in self.state.styles() {
            super::host::outer_layout(&mut el.style, &style);
        }
        self.state.styled.set(true);
        for prop in self.state.client_props.borrow().iter() {
            // `host::render` hides the whole view.
            if !matches!(prop, Prop::Hidden(_)) && client_prop_default(prop).as_ref() != Some(prop)
            {
                el.push_static_prop(prop.clone());
            }
        }
        builder
    }

    /// The text of the client prop `kind` (only its variant is used), if
    /// set: for a kind whose builder takes it as an argument.
    pub(crate) fn client_text(&self, kind: Prop) -> Option<String> {
        let kind = std::mem::discriminant(&kind);
        let props = self.state.client_props.borrow();
        let prop = props.iter().find(|p| std::mem::discriminant(*p) == kind)?;
        match prop {
            Prop::AccessibilityLabel(t) | Prop::AccessibilityIdentifier(t) if !t.is_empty() => {
                Some(t.clone())
            }
            _ => None,
        }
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

/// What a prop a client may set on some composite is when nothing sets it:
/// an empty text, `false`. `None` for any other prop.
pub(crate) fn client_prop_default(prop: &Prop) -> Option<Prop> {
    Some(match prop {
        Prop::Tooltip(_) => Prop::Tooltip(String::new()),
        Prop::AccessibilityLabel(_) => Prop::AccessibilityLabel(String::new()),
        Prop::AccessibilityHelp(_) => Prop::AccessibilityHelp(String::new()),
        Prop::AccessibilityIdentifier(_) => Prop::AccessibilityIdentifier(String::new()),
        Prop::AccessibilityHidden(_) => Prop::AccessibilityHidden(false),
        Prop::AccessibilitySelected(_) => Prop::AccessibilitySelected(false),
        Prop::AccessibilityRequired(_) => Prop::AccessibilityRequired(false),
        _ => return None,
    })
}

/// What a prop goes back to on the widget it was applied to, when a build no
/// longer sets it: what an ops client may unset on a composite, by itself or
/// with a prop of the kind's (`controlSize`). `None` for a prop whose
/// absence needs a new widget.
pub(crate) fn unset_prop(prop: &Prop) -> Option<Prop> {
    match prop {
        Prop::ControlSize(_) => Some(Prop::ControlSize(Default::default())),
        prop => client_prop_default(prop),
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
        self.view_in(None)
    }

    /// [`view`](Self::view), with the outer layout of a scope around it.
    fn view_in(&self, scope: Option<Style>) -> View {
        match &self.composite {
            Some(state) => {
                *state.scope_style.borrow_mut() = scope;
                super::host::inline_view(&self.core, state.clone()).inlined(self.id)
            }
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
