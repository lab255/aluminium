//! The composite host: themed controls, layout primitives and semantic
//! components below the tree-ops seam (design review WS-3 Phase B,
//! `DESIGN_SYSTEM.md` §2.5, owner's decision D7).
//!
//! Every component of the design system is an ordinary Rust builder
//! function over a plain-data props struct, named slots and events (rule
//! 10). The composite host registers each one as a [`NodeKind::Composite`]
//! so an ops client (JavaScript, the C ABI, a test) gets exactly what a
//! Rust app gets:
//!
//! * [`Op::CreateNode`] with `NodeKind::Composite(kind)` makes a composite
//!   node. It is a virtual node that lays out as if absent: its expansion,
//!   the subtree its component's builder returns, takes its place.
//! * [`Op::SetCompositeProp`] sets one of the props its kind declares
//!   ([`PropSpec`]). A prop the kind binds to a control (a switch's `on`)
//!   updates the control in place; any other prop re-renders the
//!   composite, and the reconciler patches its native widgets (unchanged
//!   widgets cost nothing).
//! * [`Op::InsertSlotChild`] fills a named slot ([`SlotSpec`]) with client
//!   nodes. A composite in a slot is part of its parent's rendering (a
//!   `Section` in a `Form` is read as the form's data, as in Rust); any
//!   other node is placed where the component puts the slot's content and
//!   keeps its widgets while it stays there.
//! * The component's events come back as [`AppEvent::Node`] for the
//!   composite's id: [`NodeEventKind::Invoked`], [`NodeEventKind::Toggled`],
//!   [`NodeEventKind::Selected`], ... as its kind declares, when the client
//!   listens for them ([`Op::Listen`]).
//! * [`Op::SetTheme`] themes the app, a window or a subtree with a
//!   [`ThemeSpec`] (a platform preset or a [`DesignKit`]). Composites
//!   resolve tokens through the nearest one, reactively: re-theming
//!   patches props and frames and creates nothing.
//!
//! # Registering a kind
//!
//! A kind is one [`CompositeSpec`], declared as a `static` beside the
//! component it exposes, and listed once in [`crate::components::COMPOSITES`]:
//!
//! ```ignore
//! pub(crate) static TOAST: CompositeSpec = CompositeSpec::new(
//!     "Toast",
//!     "components::shell::Toast",
//!     |c| Toast::new(c.text("message")).on_dismiss(c.emitter(NodeEventKind::Dismissed)).into(),
//! )
//! .props(&[PropSpec::text("message", "The toast's text.")])
//! .events(&["Dismissed"]);
//! ```
//!
//! The parity test (`every_public_component_has_a_composite_kind`) scans
//! the component sources for `impl From<X> for View` and fails, naming the
//! component, when one has no registered kind.
//!
//! [`Op::CreateNode`]: super::Op::CreateNode
//! [`Op::SetCompositeProp`]: super::Op::SetCompositeProp
//! [`Op::InsertSlotChild`]: super::Op::InsertSlotChild
//! [`Op::SetTheme`]: super::Op::SetTheme
//! [`Op::Listen`]: super::Op::Listen
//! [`AppEvent::Node`]: super::AppEvent::Node
//! [`NodeEventKind::Invoked`]: super::NodeEventKind::Invoked
//! [`NodeEventKind::Toggled`]: super::NodeEventKind::Toggled
//! [`NodeEventKind::Selected`]: super::NodeEventKind::Selected
//! [`NodeKind::Composite`]: super::NodeKind::Composite
//! [`DesignKit`]: crate::theme::DesignKit

pub(crate) mod build;
pub(crate) mod host;
#[doc(hidden)]
pub mod keys;
pub(crate) mod kinds;
pub(crate) mod record;
pub(crate) mod values;

#[cfg(test)]
mod tests;

pub use build::{Bindable, Composite, Record, RowsWrite, SlotChild};
pub use values::{color_token_named, metric_token_named, metric_tokens, space_named};

use super::{NodeId, NodeKind};
use crate::protocol::{Rgba, SystemColor, WindowId};
use crate::view::View;
use std::fmt;

/// A composite kind, by its stable tag: the 32-bit FNV-1a hash of its
/// [`name`](CompositeSpec::name), so kinds registered by different
/// workstreams never need coordinating. The registry refuses duplicates.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
pub struct CompositeKind(pub u32);

impl CompositeKind {
    /// The kind named `name`.
    pub const fn named(name: &str) -> Self {
        let bytes = name.as_bytes();
        let mut hash: u32 = 0x811c_9dc5;
        let mut i = 0;
        while i < bytes.len() {
            hash ^= bytes[i] as u32;
            hash = hash.wrapping_mul(0x0100_0193);
            i += 1;
        }
        CompositeKind(hash)
    }

    /// The registered spec of this kind.
    pub fn spec(self) -> Option<&'static CompositeSpec> {
        registry().iter().copied().find(|s| s.kind == self)
    }

    /// The node kind of a composite of this kind.
    pub const fn node_kind(self) -> NodeKind {
        NodeKind::Composite(self)
    }
}

impl fmt::Debug for CompositeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.spec() {
            Some(spec) => write!(f, "CompositeKind({:?})", spec.name),
            None => write!(f, "CompositeKind({:#010x})", self.0),
        }
    }
}

/// A composite prop's value on the wire ([`Op::SetCompositeProp`](super::Op::SetCompositeProp)).
///
/// Enumerations are [`Value::Text`] holding the variant's name in
/// `snake_case` (`"prominent"`, `"automatic"`); the kind's [`PropSpec`]
/// lists the names it accepts.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Value {
    /// No value: the prop's default.
    Null,
    Bool(bool),
    Int(i64),
    Number(f64),
    Text(String),
    /// A colour, possibly a theme token.
    Color(ColorSpec),
    /// A length, possibly a theme token.
    Length(LengthSpec),
    List(Vec<Value>),
    /// Named fields (a list row's `key`, `title`, ...).
    Record(Vec<(String, Value)>),
}

/// A colour in a prop: fixed, a theme token resolved by the core against
/// the theme in scope (and again when it changes), a platform colour, or
/// a light/dark pair.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ColorSpec {
    Rgba(Rgba),
    /// A [`ColorToken`](crate::theme::ColorToken) by its name
    /// (`"Accent"`, `"SecondaryLabel"`).
    Token(String),
    System(SystemColor),
    Adaptive {
        light: Rgba,
        dark: Rgba,
    },
}

/// A length in a prop: points, or a theme token times a factor, resolved
/// by the core against the theme in scope.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum LengthSpec {
    Points(f32),
    /// A [`Space`](crate::theme::Space) by its name (`"Control"`, `"Md"`).
    Space(String, f32),
    /// A [`MetricToken`](crate::theme::MetricToken) by its name
    /// (`"RadiusMedium"`).
    Metric(String, f32),
}

/// What [`Op::SetTheme`](super::Op::SetTheme) themes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ThemeTarget {
    /// Every window of the ops client (and composites anywhere).
    App,
    /// One of the client's windows.
    Window(WindowId),
    /// A client node and everything under it (its slots included).
    Node(NodeId),
}

/// The theme [`Op::SetTheme`](super::Op::SetTheme) puts in place.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ThemeSpec {
    /// Remove the target's theme: it follows the theme around it again.
    Inherit,
    /// The platform's design system ([`Theme::system`](crate::theme::Theme::system)).
    System,
    /// A built-in preset.
    Preset(ThemePreset),
    /// A design kit, built by the core
    /// ([`DesignKit::build`](crate::theme::DesignKit::build)).
    Kit(Box<crate::theme::DesignKit>),
}

/// The built-in themes [`ThemeSpec::Preset`] names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ThemePreset {
    Macos,
    Fluent,
    Adwaita,
    /// The house style.
    Aluminium,
}

impl ThemeSpec {
    /// The theme this spec builds, or `None` for [`ThemeSpec::Inherit`].
    pub fn build(&self) -> Option<crate::theme::Theme> {
        use crate::theme::Theme;
        Some(match self {
            ThemeSpec::Inherit => return None,
            ThemeSpec::System => Theme::system(),
            ThemeSpec::Preset(ThemePreset::Macos) => Theme::macos(),
            ThemeSpec::Preset(ThemePreset::Fluent) => Theme::fluent(),
            ThemeSpec::Preset(ThemePreset::Adwaita) => Theme::adwaita(),
            ThemeSpec::Preset(ThemePreset::Aluminium) => Theme::aluminium(),
            ThemeSpec::Kit(kit) => kit.build(),
        })
    }
}

/// Other names for props, as the Rust builders have them, with the name
/// each stands for. A kind lists both in its props.
const PROP_ALIASES: &[(&str, &str)] = &[
    ("spacing", "gap"),
    ("rowSpacing", "rowGap"),
    ("columnSpacing", "columnGap"),
];

/// One field of a [`PropType::Records`] prop: its name and the type of
/// its value (`Null` always allowed: the field is unset).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FieldSpec {
    pub name: &'static str,
    pub ty: PropType,
    /// A binding should ask for it (see [`PropSpec::required`]).
    pub required: bool,
}

impl FieldSpec {
    /// A field of type `ty`.
    pub const fn new(name: &'static str, ty: PropType) -> Self {
        Self {
            name,
            ty,
            required: false,
        }
    }

    /// This field, one a binding should ask for.
    pub const fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// A text field.
    pub const fn text(name: &'static str) -> Self {
        Self::new(name, PropType::Text)
    }

    /// A count field ([`Value::Int`]).
    pub const fn count(name: &'static str) -> Self {
        Self::new(name, PropType::Int)
    }

    /// A number field (an `Int` is accepted too).
    pub const fn number(name: &'static str) -> Self {
        Self::new(name, PropType::Number)
    }

    /// A flag field.
    pub const fn flag(name: &'static str) -> Self {
        Self::new(name, PropType::Bool)
    }
}

/// The type a composite prop takes.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub enum PropType {
    Bool,
    Int,
    Number,
    Text,
    /// Text, or `Null` for none.
    OptText,
    /// One of these names, as [`Value::Text`].
    Enum(&'static [&'static str]),
    /// A [`ColorSpec`], or `Null` for none.
    Color,
    /// A [`LengthSpec`] (or a bare number of points), or `Null`.
    Length,
    /// A length for every edge, or a [`Value::Record`] with one for each of
    /// `left`, `top`, `right` and `bottom` (none for one left out), or `Null`.
    Insets,
    /// A list of [`Value::Text`].
    TextList,
    /// A list of [`Value::Int`]s (a list of indexes).
    IntList,
    /// A list of [`Value::Record`]s with these fields, each of its own
    /// type or `Null`.
    Records(&'static [FieldSpec]),
    /// One [`Value::Record`] with these fields, or `Null`.
    Record(&'static [FieldSpec]),
}

/// The fields of a [`PropType::Insets`] record.
const EDGES: &[FieldSpec] = &[
    FieldSpec::new("left", PropType::Length),
    FieldSpec::new("top", PropType::Length),
    FieldSpec::new("right", PropType::Length),
    FieldSpec::new("bottom", PropType::Length),
];

impl PropType {
    /// The type's name, for generated bindings (`"Enum"`, `"TextList"`).
    pub fn name(self) -> &'static str {
        match self {
            PropType::Bool => "Bool",
            PropType::Int => "Int",
            PropType::Number => "Number",
            PropType::Text => "Text",
            PropType::OptText => "OptText",
            PropType::Enum(_) => "Enum",
            PropType::Color => "Color",
            PropType::Length => "Length",
            PropType::Insets => "Insets",
            PropType::TextList => "TextList",
            PropType::IntList => "IntList",
            PropType::Records(_) => "Records",
            PropType::Record(_) => "Record",
        }
    }

    /// An enumeration's names, or a records type's field names.
    pub fn names(self) -> Vec<&'static str> {
        match self {
            PropType::Enum(names) => names.to_vec(),
            PropType::Records(fields) | PropType::Record(fields) => {
                fields.iter().map(|f| f.name).collect()
            }
            _ => Vec::new(),
        }
    }

    /// A records type's fields (none for any other type).
    pub fn fields(self) -> &'static [FieldSpec] {
        match self {
            PropType::Records(fields) | PropType::Record(fields) => fields,
            _ => &[],
        }
    }

    /// Whether `value` has this type. `Null` always does (the default).
    pub fn accepts(self, value: &Value) -> bool {
        match (self, value) {
            (_, Value::Null) => true,
            (PropType::Bool, Value::Bool(_)) => true,
            (PropType::Int, Value::Int(_)) => true,
            (PropType::Number, Value::Number(_) | Value::Int(_)) => true,
            (PropType::Text | PropType::OptText, Value::Text(_)) => true,
            (PropType::Enum(names), Value::Text(name)) => names.contains(&name.as_str()),
            (PropType::Color, Value::Color(color)) => values::color_is_valid(color),
            (PropType::Length, Value::Length(length)) => values::length_is_valid(length),
            (PropType::Length, Value::Number(_) | Value::Int(_)) => true,
            (PropType::Insets, Value::Record(_)) => PropType::Record(EDGES).accepts(value),
            (PropType::Insets, value) => PropType::Length.accepts(value),
            (PropType::IntList, Value::List(items)) => {
                items.iter().all(|v| matches!(v, Value::Int(_)))
            }
            (PropType::TextList, Value::List(items)) => {
                items.iter().all(|v| matches!(v, Value::Text(_)))
            }
            (PropType::Records(fields), Value::List(items)) => items
                .iter()
                .all(|item| PropType::Record(fields).accepts(item) && *item != Value::Null),
            (PropType::Record(fields), Value::Record(entries)) => entries
                .iter()
                .all(|(name, v)| fields.iter().any(|f| f.name == name && f.ty.accepts(v))),
            _ => false,
        }
    }
}

/// The client props of a kind that builds any view: it can be hidden.
pub const CONTAINER_PROPS: &[&str] = &["Hidden"];

/// The client props of a kind that builds one widget.
pub const WIDGET_PROPS: &[&str] = &[
    "Hidden",
    "Tooltip",
    "AccessibilityLabel",
    "AccessibilityHelp",
    "AccessibilityHidden",
    "AccessibilityIdentifier",
    "AccessibilitySelected",
    "AccessibilityRequired",
];

/// A prop's default, as a `const`-friendly value.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub enum PropDefault {
    Null,
    Bool(bool),
    Int(i64),
    Number(f64),
    /// Text, or an enumeration's variant name.
    Text(&'static str),
}

impl PropDefault {
    /// The default as a [`Value`].
    pub fn value(self) -> Value {
        match self {
            PropDefault::Null => Value::Null,
            PropDefault::Bool(b) => Value::Bool(b),
            PropDefault::Int(i) => Value::Int(i),
            PropDefault::Number(n) => Value::Number(n),
            PropDefault::Text(t) => Value::Text(t.to_string()),
        }
    }
}

/// One prop a composite kind declares.
#[derive(Clone, Copy, Debug)]
pub struct PropSpec {
    pub name: &'static str,
    pub ty: PropType,
    pub default: PropDefault,
    /// The prop is bound to a control: setting it updates the control in
    /// place (no re-render), and the control writes it back when the user
    /// changes it.
    pub bound: bool,
    /// Each write is an event into the control (text a log appends), not
    /// state: writes queue in order, none replaces another, and the kind
    /// takes them with [`Composite::stream`].
    pub stream: bool,
    /// The prop each write of this stream edits (a list's `rows` edit its
    /// `items`): a write to that one starts afresh, whatever its value was
    /// and whatever edits were still queued.
    pub edits: Option<&'static str>,
    /// Setting it updates the control in place (no re-render), as a bound
    /// prop does; the control never writes it. The kind reads it with
    /// [`Composite::live`].
    pub live: bool,
    /// The Rust builder takes it as an argument, so a binding should ask
    /// for it (a field's `label`). The core still builds the kind without
    /// it, with `default`.
    pub required: bool,
    pub doc: &'static str,
}

impl PropSpec {
    /// A prop of type `ty` defaulting to `default`.
    pub const fn new(
        name: &'static str,
        ty: PropType,
        default: PropDefault,
        doc: &'static str,
    ) -> Self {
        Self {
            name,
            ty,
            default,
            bound: false,
            stream: false,
            edits: None,
            live: false,
            required: false,
            doc,
        }
    }

    /// A text prop, empty by default.
    pub const fn text(name: &'static str, doc: &'static str) -> Self {
        Self::new(name, PropType::Text, PropDefault::Text(""), doc)
    }

    /// An optional text prop, none by default.
    pub const fn opt_text(name: &'static str, doc: &'static str) -> Self {
        Self::new(name, PropType::OptText, PropDefault::Null, doc)
    }

    /// A flag.
    pub const fn flag(name: &'static str, default: bool, doc: &'static str) -> Self {
        Self::new(name, PropType::Bool, PropDefault::Bool(default), doc)
    }

    /// A number.
    pub const fn number(name: &'static str, default: f64, doc: &'static str) -> Self {
        Self::new(name, PropType::Number, PropDefault::Number(default), doc)
    }

    /// One of `names`, `default` by default.
    pub const fn choice(
        name: &'static str,
        names: &'static [&'static str],
        default: &'static str,
        doc: &'static str,
    ) -> Self {
        Self::new(name, PropType::Enum(names), PropDefault::Text(default), doc)
    }

    /// A length (points or a theme token), none by default.
    pub const fn length(name: &'static str, doc: &'static str) -> Self {
        Self::new(name, PropType::Length, PropDefault::Null, doc)
    }

    /// A colour (fixed, a token, a platform colour), none by default.
    pub const fn color(name: &'static str, doc: &'static str) -> Self {
        Self::new(name, PropType::Color, PropDefault::Null, doc)
    }

    /// This prop, bound to a control (see [`PropSpec::bound`]).
    pub const fn bound(mut self) -> Self {
        self.bound = true;
        self
    }

    /// This prop, followed by the control as it is (see
    /// [`PropSpec::live`]).
    pub const fn live(mut self) -> Self {
        self.live = true;
        self
    }

    /// This prop, a stream of writes (see [`PropSpec::stream`]).
    pub const fn stream(mut self) -> Self {
        self.stream = true;
        self
    }

    /// This prop, a stream of edits to the prop `name` (see
    /// [`PropSpec::edits`]).
    pub const fn stream_editing(mut self, name: &'static str) -> Self {
        self.edits = Some(name);
        self.stream()
    }

    /// This prop, one a binding should ask for (see
    /// [`PropSpec::required`]).
    pub const fn required(mut self) -> Self {
        self.required = true;
        self
    }
}

/// One slot a composite kind declares.
#[derive(Clone, Copy, Debug)]
pub struct SlotSpec {
    pub name: &'static str,
    /// It shows one child: the first.
    pub single: bool,
    /// It holds something beside what the component is about (a sidebar's
    /// footer action), so a binding takes it as a prop even when it is the
    /// only slot.
    pub aside: bool,
    pub doc: &'static str,
}

impl SlotSpec {
    pub const fn new(name: &'static str, doc: &'static str) -> Self {
        Self {
            name,
            single: false,
            aside: false,
            doc,
        }
    }

    /// A slot that shows one child.
    pub const fn one(name: &'static str, doc: &'static str) -> Self {
        Self {
            name,
            single: true,
            aside: false,
            doc,
        }
    }

    /// Not the main content: see [`SlotSpec::aside`].
    pub const fn aside(self) -> Self {
        Self {
            aside: true,
            ..self
        }
    }
}

/// A registered composite kind: its name, its props, slots and events, and
/// the Rust builder function that expands it.
#[derive(Clone, Copy)]
pub struct CompositeSpec {
    /// The tag (the hash of `name`).
    pub kind: CompositeKind,
    /// The kind's name, as bindings show it (`"Form"`).
    pub name: &'static str,
    /// The public Rust builder this kind exposes, as a path under the
    /// crate (`"components::content::Form"`); the parity test checks
    /// every builder has a kind.
    pub builder: &'static str,
    pub doc: &'static str,
    pub props: &'static [PropSpec],
    pub slots: &'static [SlotSpec],
    /// The [`NodeEventKind`](super::NodeEventKind) variants it reports, by
    /// name.
    pub events: &'static [&'static str],
    /// The props of the native widget a client may set on the composite's
    /// node with [`Op::SetProp`](super::Op::SetProp), by name (see
    /// [`CompositeSpec::client_props`]).
    pub client_props: &'static [&'static str],
    /// Whether [`Op::SetStyle`](super::Op::SetStyle) may give its node an
    /// outer layout (see [`CompositeSpec::no_outer_layout`]).
    pub outer_layout: bool,
    /// Whether [`Op::SetContextMenu`](super::Op::SetContextMenu) may give
    /// its node a menu (see [`CompositeSpec::takes_context_menu`]).
    pub context_menu: bool,
    /// Carries out the client's writes to its rows, for a kind that has
    /// them (see [`CompositeSpec::rows`]).
    pub rows: Option<fn(&Composite, build::RowsWrite) -> bool>,
    /// The props that make up its record (see [`CompositeSpec::record`]).
    pub record: &'static [&'static str],
    /// Builds the composite's view from its props and slots. Runs inside
    /// the composite's theme, like a Rust component function.
    pub build: fn(&Composite) -> View,
}

impl CompositeSpec {
    /// A kind named `name` exposing the Rust builder `builder`, built by
    /// `build`.
    pub const fn new(
        name: &'static str,
        builder: &'static str,
        build: fn(&Composite) -> View,
    ) -> Self {
        Self {
            kind: CompositeKind::named(name),
            name,
            builder,
            doc: "",
            props: &[],
            slots: &[],
            events: &[],
            client_props: CONTAINER_PROPS,
            outer_layout: true,
            context_menu: false,
            rows: None,
            record: &[],
            build,
        }
    }

    /// Its documentation, for generated bindings.
    pub const fn doc(mut self, doc: &'static str) -> Self {
        self.doc = doc;
        self
    }

    pub const fn props(mut self, props: &'static [PropSpec]) -> Self {
        self.props = props;
        self
    }

    pub const fn slots(mut self, slots: &'static [SlotSpec]) -> Self {
        self.slots = slots;
        self
    }

    pub const fn events(mut self, events: &'static [&'static str]) -> Self {
        self.events = events;
        self
    }

    /// Which props [`Op::SetProp`](super::Op::SetProp) may set on the
    /// composite's node: they apply to the widget the kind builds, over
    /// its own. [`CONTAINER_PROPS`] unless the kind says more
    /// (its build then marks the widget with `Composite::control`) or
    /// less (a kind its owner reads as data has no view of its own).
    /// Setting any other prop is an error, never ignored.
    pub const fn client_props(mut self, names: &'static [&'static str]) -> Self {
        self.client_props = names;
        self
    }

    /// The kind has no layout of its own to change: its owner lays out what
    /// it reads of it, or it stands for its content. A style that sets an
    /// outer layout on it is an error, never ignored.
    pub const fn no_outer_layout(mut self) -> Self {
        self.outer_layout = false;
        self
    }

    /// The kind shows a menu of the client's
    /// ([`Op::SetContextMenu`](super::Op::SetContextMenu)): for its rows,
    /// telling which with `RowMenuShown`, or for itself. On any other kind
    /// a menu is an error, never ignored.
    pub const fn takes_context_menu(mut self) -> Self {
        self.context_menu = true;
        self
    }

    /// A kind with rows, which the client writes with one prop and edits
    /// with another ([`PropSpec::stream_editing`]): `write` carries both
    /// out, also before the node is shown.
    pub const fn rows(mut self, write: fn(&Composite, build::RowsWrite) -> bool) -> Self {
        self.rows = Some(write);
        self
    }

    /// The kind shows something it acts on, a record: the props `names` say
    /// what, with the node's menu if it takes one. Its events are about that,
    /// so another one comes whole ([`Op::SetRecord`](super::Op::SetRecord)).
    pub const fn record(mut self, names: &'static [&'static str]) -> Self {
        self.record = names;
        self
    }

    /// The part of the kind's record that a write to the prop `name` is.
    pub(crate) fn part(&self, name: &str) -> Option<&'static str> {
        let prop = self.prop(name)?;
        let name = prop.edits.unwrap_or(prop.name);
        self.record.iter().find(|part| **part == name).copied()
    }

    /// The prop named `name`.
    ///
    /// Another name for a prop (`spacing` for `gap`) gives that prop, so a
    /// write to either is a write to it and the last one wins.
    pub fn prop(&self, name: &str) -> Option<&'static PropSpec> {
        let find = |name: &str| self.props.iter().find(|p| p.name == name);
        let canonical = PROP_ALIASES.iter().find(|(alias, _)| *alias == name);
        canonical
            .and_then(|(_, name)| find(name))
            .or_else(|| find(name))
    }

    /// The slot named `name`.
    pub fn slot(&self, name: &str) -> Option<&'static SlotSpec> {
        self.slots.iter().find(|s| s.name == name)
    }
}

impl fmt::Debug for CompositeSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompositeSpec")
            .field("name", &self.name)
            .field("builder", &self.builder)
            .finish_non_exhaustive()
    }
}

/// Every registered composite kind ([`crate::components::COMPOSITES`]).
pub fn registry() -> &'static [&'static CompositeSpec] {
    crate::components::COMPOSITES
}

/// The kind registered under `name`.
pub fn lookup(name: &str) -> Option<&'static CompositeSpec> {
    registry().iter().copied().find(|s| s.name == name)
}
