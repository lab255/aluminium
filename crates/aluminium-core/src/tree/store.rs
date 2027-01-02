//! The node store: logical nodes, their taffy nodes and native widgets, and
//! the primitive operations every client (ops or builders) goes through.

use super::{EventMask, NodeId, OpError};
use crate::layout::{self, MeasureCtx};
use crate::metrics::{DefaultMetrics, PlatformMetrics};
use crate::protocol::{
    AccessibilityAction, FontFamily, FontWeight, HeuristicMeasurer, Mutation, NativeGeometry,
    NativeParent, Prop, Rect, Size, TextMeasurer, Truncation, WidgetId, WidgetKind, WindowId,
};
use crate::style::{Fills, Style};
use crate::view::ElementKind;
use slotmap::{new_key_type, SlotMap};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

/// Told a widget's frame and its window's scale whenever a layout places it
/// (`Tree::frame_observers`).
pub(crate) type FrameObserver = Rc<dyn Fn(Rect, f32)>;

new_key_type! {
    pub(crate) struct LKey;
}

/// Something for each of some nodes. The two that every patched node is
/// looked up in are of this type, so a look costs next to nothing.
pub(crate) type ByNode<T> = HashMap<NodeId, T, BuildHasherDefault<NodeHasher>>;

/// Spreads the ids of nodes. An app's client may number them as it likes, in
/// steps or with a field in the high bits, so every bit of an id counts for
/// the ends of the hash, which are what a map goes by. Nothing is guarded
/// against ids chosen to collide.
#[derive(Default)]
pub(crate) struct NodeHasher(u64);

impl Hasher for NodeHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u64(u64::from(*byte));
        }
    }

    fn write_u64(&mut self, id: u64) {
        // Two rounds of a shift, which brings the high bits down, and a
        // product, which takes the low ones up. One round leaves
        // ids in steps in clusters.
        const SPREAD: u64 = 0xD6E8_FEB8_6659_FD93;
        let mut mixed = self.0 ^ id;
        mixed = (mixed ^ (mixed >> 32)).wrapping_mul(SPREAD);
        mixed = (mixed ^ (mixed >> 32)).wrapping_mul(SPREAD);
        self.0 = mixed ^ (mixed >> 32);
    }
}

#[cfg(test)]
mod node_hasher_tests {
    use super::{ByNode, NodeId};
    use std::collections::HashMap;
    use std::hash::BuildHasher;

    /// However an app numbers its nodes, a look finds the one at once: few
    /// share the bits that choose the place in a map (the low ones), and few
    /// of those the bits compared there (the top seven).
    #[test]
    fn ids_in_a_pattern_are_spread() {
        const MANY: u64 = 1 << 15;
        let steps = (0..=48).map(|by| (format!("i << {by}"), 1u64 << by));
        let odd = [3, 1000, 0x0001_0001, 0x0001_0000_0001, 0x9E37_79B9];
        let odd = odd.map(|by| (format!("i * {by:#x}"), by));
        for (what, by) in steps.chain(odd) {
            for base in [0, NodeId::RESERVED, u64::from(u32::MAX) << 16] {
                let ids = (0..MANY).map(|i| base ^ i.wrapping_mul(by));
                let hasher = ByNode::<()>::default().hasher().clone();
                let mut places: HashMap<u64, Vec<u64>> = HashMap::new();
                for id in ids {
                    let hash = hasher.hash_one(NodeId(id));
                    // A map of so many has twice as many places.
                    let place = hash & (2 * MANY - 1);
                    places.entry(place).or_default().push(hash >> 57);
                }
                let most = places.values().map(Vec::len).max().unwrap_or(0);
                assert!(most <= 12, "{what} from {base:#x}: {most} at one place");
                assert!(places.len() as u64 > MANY / 4 * 3, "{what} from {base:#x}");
                let same = |tops: &Vec<u64>| {
                    let mut tops = tops.clone();
                    tops.sort_unstable();
                    tops.windows(2).filter(|two| two[0] == two[1]).count()
                };
                let same: usize = places.values().map(same).sum();
                assert!(same < MANY as usize / 32, "{what} from {base:#x}: {same}");
            }
        }
    }
}

/// A node in the logical tree. Every node has a taffy node; only native
/// kinds also get a `WidgetId`, once the node is attached to a window.
pub(crate) struct Node {
    pub id: NodeId,
    /// The logical parent; `None` for a window root and a detached node.
    pub parent: Option<LKey>,
    pub children: Vec<LKey>,
    pub taffy: taffy::NodeId,
    pub kind: ElementKind,
    pub widget: Option<WidgetId>,
    /// Where the node's widgets go natively; `None` while detached.
    pub native_parent: Option<NativeParent>,
    /// The window the node belongs to; `None` while detached.
    pub window: Option<WindowId>,
    /// The user left `min_height` at `Auto`, so the pre-layout pass may
    /// toggle this node's minimum between min-content and 0 depending on
    /// whether a `Scroll` currently lives below it. An explicit user
    /// minimum (even an explicit 0) is never touched.
    pub relax_min_height: bool,
    /// Last value applied per prop discriminant, so a reactive re-fire that
    /// recomputes an identical value is a no-op (see [`Tree::set_prop`]).
    pub applied_props: Vec<Prop>,
    /// The node is hidden (`Prop::Hidden` or `.hidden(..)`, or by its
    /// veil).
    pub hidden: bool,
    /// Hidden whatever its own `hidden` says, which is kept here (see
    /// [`Tree::veil`]).
    pub veiled: Option<bool>,
    /// What an ops client set over the node's own props (see
    /// [`Tree::set_client_props`]).
    pub client_layer: Option<Box<ClientLayer>>,
    /// The outer layout an ops client gave the composite this node is the
    /// root of, and the node's own style under one (see
    /// [`Tree::set_client_outer`]).
    pub client_outer: Option<Box<ClientOuter>>,
    /// The style the node is laid out with, kept for re-deriving its taffy
    /// style when it is attached (a `Divider` depends on its parent's axis):
    /// the one it was given, under the client's outer layout if it has any.
    pub style: Style,
    /// Props of a native node that is not created yet: sent in its
    /// `Create` when it is attached.
    pub create_props: Vec<Prop>,
    /// Events reported to the ops client.
    pub listen: EventMask,
    /// Text edits so far (see `AppEvent::Node::seq`).
    pub text_seq: u64,
    /// An editable node whose text a build or the ops client set (at
    /// creation or since), as opposed to text only the user typed. A
    /// reused node keeps typed text; text a build set and no longer sets
    /// remounts it (see the reconciler's `patch_element`).
    pub text_from_build: bool,
    /// The node is a window's root.
    pub is_root: bool,
    /// `Focusable` as the ops client set it; `None` lets its listeners
    /// decide (see `Op::Listen`).
    pub explicit_focusable: Option<bool>,
    /// The same for `PointerEvents`.
    pub explicit_pointer: Option<crate::protocol::PointerMask>,
    /// Lays out as if absent (see [`Tree::set_layout_transparent`]).
    pub layout_transparent: bool,
    /// Its index among its parent's children when that was last known. Only
    /// where to look first.
    pub index_seen: usize,
    /// The least width a number input needs, as the backend measured the
    /// control on screen (see [`Tree::set_measured_min_width`]).
    pub measured_min_width: Option<f32>,
    /// The core's overlay layer in an ops client's window: the last child
    /// of its root, and none of the content's (see [`Tree::content_len`]).
    pub overlay_layer: bool,
    /// The node is a composite (WS-3 Phase B): the runtime expands it
    /// when it is attached.
    pub composite: bool,
    /// What the node hosts was to be rebuilt while it was detached: the
    /// runtime does so when it is attached.
    pub asleep: bool,
    /// The composite whose slot holds this node. Such a node is placed by
    /// that composite's expansion, which may move it: removing the
    /// expansion detaches it (keeping the node, its props and children)
    /// rather than destroying it.
    pub slot_owner: Option<NodeId>,
}

/// Whether a press on the widget of `node` is its own, and not of what is
/// beneath ("Pointer events" in `docs/BACKEND_CONTRACT.md`).
fn takes_pointer(node: &Node) -> bool {
    match node.kind {
        ElementKind::Surface | ElementKind::Shape => node.applied_props.iter().any(|p| match p {
            Prop::PointerEvents(mask) => !mask.is_empty(),
            Prop::Clickable(clickable) => *clickable,
            _ => false,
        }),
        ElementKind::Column
        | ElementKind::Row
        | ElementKind::Spacer
        | ElementKind::Label
        | ElementKind::Image
        | ElementKind::ProgressBar
        | ElementKind::Divider
        | ElementKind::Scroll => false,
        _ => true,
    }
}

impl Node {
    /// The style the node was given, without a client's outer layout.
    fn given_style(&self) -> &Style {
        let own = self.client_outer.as_ref().and_then(|o| o.own.as_ref());
        own.unwrap_or(&self.style)
    }
}

/// Props an ops client set over those a build gives a node, at most one of a
/// kind, with the build's own of the same kinds underneath.
pub(crate) struct ClientLayer {
    props: Vec<Prop>,
    own: Vec<Prop>,
}

/// See [`Node::client_outer`].
#[derive(Default)]
pub(crate) struct ClientOuter {
    /// What the client gave this node: it goes to what the node lays out as,
    /// itself or, for a transparent host, its child.
    client: Option<Style>,
    /// This node's own style, if a client's lies over it.
    own: Option<Style>,
}

/// The first field of the outer layout `style` sets, if any.
pub(crate) fn outer_field(style: &Style) -> Option<&'static str> {
    let default = Style::default();
    macro_rules! set {
        ($($field:ident),*) => {
            $( if style.$field != default.$field { return Some(stringify!($field)); } )*
        };
    }
    set!(
        width,
        height,
        min_width,
        min_height,
        max_width,
        max_height,
        flex_shrink,
        flex_basis,
        margin,
        align_self
    );
    if style.grow_said().is_some() {
        return Some("flex_grow");
    }
    let token = style.tokens.as_ref().is_some_and(|t| t.margin.is_some());
    token.then_some("margin")
}

/// Copy the outer layout (size, flex, margins, self-alignment) of `client`
/// onto `own`: the fields that differ from the default.
pub(crate) fn outer_layout(own: &mut Style, client: &Style) {
    let default = Style::default();
    // A drawn control's minimum is its theme's, and only for a control the
    // app gave no size of its own on that axis: `controls::shell::control_box`
    // for the height, a switch's track for the width.
    if own.control_kind.is_some() {
        if client.width != default.width {
            own.min_width = default.min_width;
        }
        if client.height != default.height {
            own.min_height = default.min_height;
        }
    }
    macro_rules! take {
        ($($field:ident),*) => {
            $( if client.$field != default.$field { own.$field = client.$field; } )*
        };
    }
    take!(
        width,
        height,
        min_width,
        min_height,
        max_width,
        max_height,
        flex_shrink,
        flex_basis,
        margin,
        align_self
    );
    if let Some(grow) = client.grow_said() {
        own.say_grow(Some(grow));
    }
}

/// The prop of `kind`'s variant in `props`.
fn find_prop<'a>(props: &'a [Prop], kind: &Prop) -> Option<&'a Prop> {
    let kind = std::mem::discriminant(kind);
    props.iter().find(|p| std::mem::discriminant(*p) == kind)
}

/// Replace the prop of `prop`'s variant in `props`, or add it.
fn put(props: &mut Vec<Prop>, prop: Prop) {
    let kind = std::mem::discriminant(&prop);
    match props
        .iter_mut()
        .find(|p| std::mem::discriminant(&**p) == kind)
    {
        Some(p) => *p = prop,
        None => props.push(prop),
    }
}

/// What a prop is on a new widget of any kind, on every backend: an empty
/// text, `false`, the regular size. `None` for a prop with no such value (or
/// not the same everywhere): a widget that had it and no longer should has
/// to be replaced.
///
/// GTK alone tells a widget that was never `AccessibilitySelected` from one
/// that is not; `false` is what an ops client sends to unset it.
pub(crate) fn prop_default(prop: &Prop) -> Option<Prop> {
    let kind = std::mem::discriminant(prop);
    let mut defaults = prop_defaults().into_iter();
    defaults.find(|default| std::mem::discriminant(default) == kind)
}

/// Every prop that can be set back to what a widget has without it, at that
/// value. A view that no longer gives one of these keeps its widget; for any
/// other it gets a new one.
#[doc(hidden)]
pub fn prop_defaults() -> [Prop; 12] {
    [
        Prop::Tooltip(String::new()),
        Prop::AccessibilityLabel(String::new()),
        Prop::AccessibilityHelp(String::new()),
        Prop::AccessibilityIdentifier(String::new()),
        Prop::AccessibilityHidden(false),
        Prop::AccessibilitySelected(false),
        Prop::AccessibilityRequired(false),
        Prop::ControlSize(Default::default()),
        Prop::ContextMenu(false),
        Prop::TextTabKey(Default::default()),
        Prop::FocusRing(Default::default()),
        Prop::WebKeys(Default::default()),
    ]
}

/// What a window's layout needs.
pub(crate) struct TreeWindow {
    pub id: WindowId,
    pub root: LKey,
    pub size: (f32, f32),
    /// Size the root style was last pinned to; skips the per-relayout root
    /// `set_style` (which would invalidate taffy's root cache) when
    /// unchanged.
    pub last_layout_size: Option<(f32, f32)>,
    /// Backing scale factor; frame edges snap to multiples of `1 / scale`.
    pub scale: f32,
    /// Opened by the ops client (it hears the window's events).
    pub client: bool,
    /// The user may close it (`WindowControls::closable`). A request to
    /// close one that is not goes no further than the core.
    pub closable: bool,
    /// A status item's popover (`WindowPlacement::StatusItem`): it does
    /// not keep the app running, nor does closing it quit the app.
    pub transient: bool,
}

/// A cell root (W6-C, by exception): the core widgets a table cell hosts
/// (`NativeParent::TableCell`), laid out as a root of their own at the
/// cell's content box, which the rows core sets from the row's height and
/// the column's width. It goes with its table's widget.
pub(crate) struct TreeCell {
    pub cell: crate::protocol::CellKey,
    pub root: LKey,
    pub window: WindowId,
    pub size: (f32, f32),
    pub last_layout_size: Option<(f32, f32)>,
    /// The cell's top-left in its table's content, from the rows core's
    /// row geometry: where an overlay anchored inside it is placed.
    pub origin: (f32, f32),
}

/// What a focus request is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FocusTarget {
    Widget(WidgetId),
    /// A native toolbar's search field.
    ToolbarItem {
        window: WindowId,
        item: crate::protocol::ToolbarItemId,
    },
}

/// IME state of one composing text input, from `TextEdit::composing`.
#[derive(Default)]
pub(crate) struct Composition {
    /// Programmatic text was held back while composing; the edit that ends
    /// the composition is answered with the wanted text.
    pub held: bool,
}

/// What a user's text edit means for the app, after the core applied the
/// IME rules (see [`Tree::text_edited`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TextOutcome {
    /// An ordinary user edit: deliver it to bindings, handlers or the
    /// client.
    Edit,
    /// A cancelled composition over a held write: not a user edit. The
    /// input must get the wanted text back (and a binding the model value
    /// it held before the composition's provisional edits).
    CancelledOverHeld,
}

/// Label text policies that change measurement.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct TextPolicy {
    /// `0` means no limit.
    pub line_limit: u32,
    pub truncation: Truncation,
}

/// What [`Tree::remove`] took out, for clients that keep per-node or
/// per-widget state of their own.
#[derive(Default)]
pub(crate) struct Removed {
    pub nodes: Vec<NodeId>,
    pub widgets: Vec<WidgetId>,
    /// Slotted nodes found under the removed subtree: detached, not
    /// removed (see [`Node::slot_owner`]).
    pub orphans: Vec<NodeId>,
    /// Widgets of detached nodes that were destroyed (the nodes stay), by
    /// node: their per-widget state moves to the node's new widget when it
    /// is attached again.
    pub detached: Vec<(NodeId, WidgetId)>,
}

/// A timer started by the ops client.
pub(crate) struct ClientTimer {
    pub client_id: u64,
    pub repeat: bool,
}

pub(crate) struct Tree {
    pub taffy: taffy::TaffyTree<MeasureCtx>,
    pub nodes: SlotMap<LKey, Node>,
    pub ids: ByNode<LKey>,
    pub widget_lookup: HashMap<WidgetId, LKey>,
    pub windows: Vec<TreeWindow>,
    /// Table cells' roots (W6-C).
    pub cells: Vec<TreeCell>,
    /// Every window id ever opened; ids are never reused.
    pub used_windows: HashSet<WindowId>,
    /// What the backend declared (mirrored from `set_capabilities`).
    /// Without `window_styles` a window opens `Plain` with no subtitle;
    /// a client's numeric weight or line height is lowered without
    /// `font_weights` or `line_height`.
    pub capabilities: crate::protocol::Capabilities,
    /// The app's policy is `ActivationPolicy::Prohibited`, and the backend
    /// has no `activation_policy` to keep it by: what would activate the app
    /// is lowered in `finish`.
    pub never_activated: bool,
    /// How the app's menus are drawn when a menu does not say, set from
    /// `App::menu_presentation` at startup.
    pub menu_presentation: crate::protocol::MenuPresentation,
    /// The core has warned that `drawn_menus` is missing.
    warned_drawn_menus: bool,
    /// Whether the warning that `window_placement` is missing was given.
    warned_placement: bool,
    /// Without `slider_step`: each live slider's range and step, which the
    /// backend is not sent and [`Tree::stepped`] applies instead.
    core_stepped: HashMap<WidgetId, (f64, f64, f64)>,
    /// Without `shape_gradients`: each live shape's `Fill` as the app set
    /// it, and whether a gradient's middle colour stands in for it.
    core_filled: HashMap<WidgetId, (Option<crate::protocol::ColorValue>, bool)>,
    /// Client node ids that were removed; ids are never reused.
    pub retired: HashSet<NodeId>,
    pub mutations: Vec<Mutation>,
    /// Index into `mutations` of each still-pending `Create`, so mount-time
    /// `set_prop` calls merge into it in O(1). Cleared when a batch drains.
    pub pending_creates: HashMap<WidgetId, usize>,
    pub layout_dirty: bool,
    /// How many times the windows were laid out.
    pub layouts: u64,
    pub measurer: Rc<dyn TextMeasurer>,
    /// The backend's answers about its native widgets (scroll offsets).
    pub geometry: Option<Rc<dyn NativeGeometry>>,
    pub metrics: Rc<dyn PlatformMetrics>,
    pub next_widget: u64,
    pub next_timer: u64,
    /// Timers of the ops client, by protocol timer id.
    pub client_timers: HashMap<u64, ClientTimer>,
    /// Last text value known to be in the native widget (from either
    /// direction), used to suppress caret-destroying echo writes.
    pub native_text: HashMap<WidgetId, String>,
    /// Text inputs whose input method has marked text.
    pub composition: HashMap<WidgetId, Composition>,
    /// The latest programmatic text of each editable input: what the app
    /// wants it to show, whether that value was sent, held back during a
    /// composition, or suppressed as an echo of what the input already has.
    pub wanted_text: HashMap<WidgetId, String>,
    pub frames: HashMap<WidgetId, Rect>,
    /// Told each widget's frame and its window's scale whenever a layout
    /// places it (W6-D: a cell grid counts the cells that fit). Called
    /// with the tree borrowed: an observer only records or posts.
    pub frame_observers: HashMap<WidgetId, FrameObserver>,
    pub scroll_content: HashMap<WidgetId, Size>,
    /// The `Hidden` value last sent for each widget (absent means visible).
    pub hidden_applied: HashMap<WidgetId, bool>,
    /// `LineLimit` and `Truncation` of labels, keyed by taffy node, which
    /// the measure pass applies on top of `layout::measure`.
    pub text_policies: HashMap<taffy::NodeId, TextPolicy>,
    /// What the layout pass knew of each node at the last layout (WS-9
    /// Phase D), so the next one visits only what changed.
    pub layout_memo: slotmap::SecondaryMap<LKey, crate::layout::NodeMemo>,
    /// Focus requests to append after the batch's layout, each target once,
    /// the latest last ([`Tree::ask_focus`]).
    pub pending_focus: Vec<FocusTarget>,
    /// Those of them made before their target was there, and when.
    early_focus: Vec<(FocusTarget, u64)>,
    /// The widget with keyboard focus, as last reported by the backend.
    pub focused: Option<WidgetId>,
    /// How many commands that can move the keyboard focus the core has
    /// sent or made: widget and window focus, toolbar focus, alerts, file
    /// dialogs, context menus, new windows (counted in `finish`) and
    /// overlays (popovers, modal overlays: counted as they mount). A cell
    /// grid handing its focus on checks that none went out meanwhile.
    pub focus_moves: u64,
    /// The focus went from a widget that could keep it, and nothing has it
    /// since: the user left the window.
    pub focus_left: bool,
    /// Composite nodes attached to a window since the runtime last looked
    /// (it expands them).
    pub attached_composites: Vec<NodeId>,
    /// The nodes asleep ([`Node::asleep`]) until they were attached, since
    /// the runtime last looked.
    pub woken: Vec<NodeId>,
    /// The font registry's [`generation`](crate::fonts::generation) the
    /// measurements were taken at (see [`Tree::refresh_fonts`]).
    pub fonts_seen: u64,
}

/// The native widget kind of an element kind, if it has one.
pub(crate) fn native_kind(kind: ElementKind) -> Option<WidgetKind> {
    match kind {
        ElementKind::Label => Some(WidgetKind::Label),
        ElementKind::Button => Some(WidgetKind::Button),
        ElementKind::TextInput => Some(WidgetKind::TextInput),
        ElementKind::Checkbox => Some(WidgetKind::Checkbox),
        ElementKind::Slider => Some(WidgetKind::Slider),
        ElementKind::Scroll => Some(WidgetKind::Scroll),
        ElementKind::TextArea => Some(WidgetKind::TextArea),
        ElementKind::Image => Some(WidgetKind::Image),
        ElementKind::ProgressBar => Some(WidgetKind::ProgressBar),
        ElementKind::Select => Some(WidgetKind::Select),
        ElementKind::Switch => Some(WidgetKind::Switch),
        ElementKind::RadioGroup => Some(WidgetKind::RadioGroup),
        ElementKind::NumberInput => Some(WidgetKind::NumberInput),
        ElementKind::Divider => Some(WidgetKind::Divider),
        ElementKind::Surface => Some(WidgetKind::Surface),
        ElementKind::SecureInput => Some(WidgetKind::SecureInput),
        ElementKind::Shape => Some(WidgetKind::Shape),
        ElementKind::SplitView => Some(WidgetKind::SplitView),
        ElementKind::WebView => Some(WidgetKind::WebView),
        ElementKind::LogView => Some(WidgetKind::LogView),
        ElementKind::CellGrid => Some(WidgetKind::CellGrid),
        ElementKind::Table => Some(WidgetKind::Table),
        ElementKind::DatePicker => Some(WidgetKind::DatePicker),
        ElementKind::ColorWell => Some(WidgetKind::ColorWell),
        ElementKind::Column | ElementKind::Row | ElementKind::Spacer => None,
    }
}

/// The native parent of child `index` of a node of `kind` (whose widget is
/// `widget`, and whose own native parent is `own`): a scroll view's or
/// surface's content, a split view's pane (each child is one pane), or
/// `own` for virtual containers and leaves.
fn content_parent(
    kind: ElementKind,
    widget: Option<WidgetId>,
    index: usize,
    own: NativeParent,
) -> NativeParent {
    match (kind, widget) {
        (ElementKind::Scroll, Some(w)) => NativeParent::ScrollContent(w),
        (ElementKind::Surface, Some(w)) => NativeParent::SurfaceContent(w),
        (ElementKind::SplitView, Some(w)) => NativeParent::SplitPane {
            split: w,
            pane: index as u32,
        },
        _ => own,
    }
}

fn is_measured(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::Label
            | WidgetKind::Button
            | WidgetKind::Checkbox
            | WidgetKind::RadioGroup
            | WidgetKind::Select
            | WidgetKind::Shape
    ) || layout::fills_its_space(kind)
}

pub(crate) fn is_editable(kind: ElementKind) -> bool {
    matches!(
        kind,
        ElementKind::TextInput | ElementKind::SecureInput | ElementKind::TextArea
    )
}

/// Does this prop change the widget's intrinsic size?
fn affects_measure(prop: &Prop) -> bool {
    matches!(
        prop,
        Prop::Text(_)
            | Prop::Path(_)
            | Prop::FontSize(_)
            | Prop::Bold(_)
            | Prop::FontWeight(_)
            | Prop::LineHeight(_)
            | Prop::Wrap(_)
            | Prop::Items(_)
            | Prop::FontFamily(_)
            | Prop::Figures(_)
            | Prop::ControlSize(_)
    )
}

/// The props a widget's `Create` carries: all of them, less
/// `Figures::Proportional`, which is what a backend draws when it is never
/// sent (so text that never asks for tabular figures sends nothing new).
/// The node's applied props keep it, so a reactive re-run that computes it
/// again sends nothing either.
fn sent_on_create(mut props: Vec<Prop>) -> Vec<Prop> {
    props.retain(|p| *p != Prop::Figures(crate::protocol::Figures::Proportional));
    props
}

/// Whether `prop`, set before its widget's `Create` is sent, changes
/// nothing the `Create` says: the default figures where no figures were
/// asked for (a theme's text style sets them on every label; see
/// [`sent_on_create`]).
fn redundant_on_create(create: &[Prop], prop: &Prop) -> bool {
    *prop == Prop::Figures(crate::protocol::Figures::Proportional)
        && !create.iter().any(|p| matches!(p, Prop::Figures(_)))
}

/// The weight a label is measured at, from its props (`FontWeight`
/// supersedes `Bold`; `fallback` when it has neither), at least bold when
/// the builder reserves bold metrics.
fn live_weight(props: &[Prop], fallback: FontWeight, reserve_bold: bool) -> FontWeight {
    let weight = props
        .iter()
        .rev()
        .find_map(|p| match p {
            Prop::FontWeight(w) => Some(*w),
            _ => None,
        })
        .or_else(|| {
            props.iter().rev().find_map(|p| match p {
                Prop::Bold(true) => Some(FontWeight::BOLD),
                Prop::Bold(false) => Some(FontWeight::REGULAR),
                _ => None,
            })
        })
        .unwrap_or(fallback);
    if reserve_bold {
        weight.max(FontWeight::BOLD)
    } else {
        weight
    }
}

/// The weight a backend with `caps` shows for `weight`: itself with
/// numeric weights, else bold from semibold up (the builders' fallback).
fn shown_weight(caps: &crate::protocol::Capabilities, weight: FontWeight) -> FontWeight {
    if caps.font_weights {
        weight
    } else if weight.is_bold() {
        FontWeight::BOLD
    } else {
        FontWeight::REGULAR
    }
}

/// The line height a backend with `caps` shows: none without the
/// capability (the font's own).
fn shown_line_height(
    caps: &crate::protocol::Capabilities,
    line_height: Option<f32>,
) -> Option<f32> {
    line_height.filter(|_| caps.line_height)
}

/// `prop` as a backend with `caps` receives it: a numeric weight becomes
/// `Bold` without `font_weights`, and a line height is dropped without
/// `line_height`, as an accessible range is without `accessibility_range` and
/// accessible actions are without `accessibility_actions` and a page's keys
/// without `web_view_keys`.
/// An ops client sends them whatever the backend, and its ops may run
/// before the backend declares its capabilities, so this is applied as each
/// batch's mutations leave the tree.
fn lower_prop(caps: &crate::protocol::Capabilities, prop: Prop) -> Option<Prop> {
    match prop {
        Prop::FontWeight(weight) if !caps.font_weights => Some(Prop::Bold(weight.is_bold())),
        Prop::LineHeight(_) if !caps.line_height => None,
        Prop::MaxRestarts(_) if !caps.web_view_failures => None,
        Prop::WebKeys(_) if !caps.web_view_keys => None,
        Prop::AccessibilityRange(_) if !caps.accessibility_range => None,
        Prop::AccessibilityActions(_) if !caps.accessibility_actions => None,
        prop => Some(prop),
    }
}

/// `mutation` as a backend that does not know the app is
/// [`ActivationPolicy::Prohibited`](crate::protocol::ActivationPolicy::Prohibited)
/// receives it: no window asks for the foreground, whatever its own
/// `activation` says, and none is focused, which would activate the app.
fn without_activation(
    caps: &crate::protocol::Capabilities,
    mut mutation: Mutation,
) -> Option<Mutation> {
    match &mut mutation {
        Mutation::FocusWindow { .. } => return None,
        Mutation::CreateWindow { activation, .. } if caps.window_activation => {
            *activation = crate::protocol::WindowActivation::Never;
        }
        _ => {}
    }
    Some(mutation)
}

#[cfg(test)]
thread_local! {
    /// How often the missing `window_placement` was warned of on this
    /// thread.
    pub(crate) static PLACEMENT_WARNINGS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// `mutation` as a backend with `caps` receives it (see [`lower_prop`]);
/// without `window_styles` a window opens `Plain` with no subtitle, and
/// without `window_frame_autosave` with no autosave name.
fn lower_mutation(caps: &crate::protocol::Capabilities, mutation: Mutation) -> Option<Mutation> {
    Some(match mutation {
        Mutation::SetProp { id, prop } => Mutation::SetProp {
            id,
            prop: lower_prop(caps, prop)?,
        },
        Mutation::Create {
            id,
            kind,
            parent,
            props,
            before,
        } => Mutation::Create {
            id,
            kind,
            parent,
            props: props
                .into_iter()
                .filter_map(|p| lower_prop(caps, p))
                .collect(),
            before,
        },
        Mutation::CreateWindow {
            window,
            title,
            width,
            height,
            min_width,
            min_height,
            titlebar_transparent,
            background,
            movable_by_background,
            appearance,
            mut style,
            mut subtitle,
            mut autosave,
            mut activation,
            mut controls,
            mut placement,
        } => {
            if !caps.window_styles {
                style = crate::protocol::WindowStyle::Plain;
                subtitle = String::new();
            }
            if !caps.window_frame_autosave {
                autosave = String::new();
            }
            if !caps.window_activation {
                activation = crate::protocol::WindowActivation::Auto;
            }
            if !caps.window_controls {
                controls = crate::protocol::WindowControls::ALL;
            }
            // A status item's popover needs only the item.
            let status = matches!(
                placement,
                crate::protocol::WindowPlacement::StatusItem { .. }
            );
            if (status && !caps.status_items) || (!status && !caps.window_placement) {
                placement = crate::protocol::WindowPlacement::Auto;
            }
            Mutation::CreateWindow {
                window,
                title,
                width,
                height,
                min_width,
                min_height,
                titlebar_transparent,
                background,
                movable_by_background,
                appearance,
                style,
                subtitle,
                autosave,
                activation,
                controls,
                placement,
            }
        }
        other => other,
    })
}

/// The taffy display mode of a node with `style`: none when hidden, else
/// the style's own (a flex container, or a grid for a `Grid` primitive).
pub(crate) fn display_for(hidden: bool, style: &Style) -> taffy::Display {
    if hidden {
        taffy::Display::None
    } else {
        layout::display(style)
    }
}

impl Tree {
    pub(crate) fn new() -> Self {
        Tree {
            taffy: {
                // The layout pass snaps edges to device pixels itself, at
                // each window's scale, so taffy must not pre-round to whole
                // points.
                let mut taffy = taffy::TaffyTree::new();
                taffy.disable_rounding();
                taffy
            },
            nodes: SlotMap::with_key(),
            ids: ByNode::default(),
            widget_lookup: HashMap::new(),
            windows: Vec::new(),
            cells: Vec::new(),
            used_windows: HashSet::new(),
            capabilities: crate::protocol::Capabilities::default(),
            never_activated: false,
            menu_presentation: crate::protocol::MenuPresentation::Auto,
            warned_drawn_menus: false,
            warned_placement: false,
            core_stepped: HashMap::new(),
            core_filled: HashMap::new(),
            retired: HashSet::new(),
            mutations: Vec::new(),
            pending_creates: HashMap::new(),
            layout_dirty: false,
            layouts: 0,
            measurer: Rc::new(HeuristicMeasurer),
            geometry: None,
            metrics: Rc::new(DefaultMetrics),
            next_widget: 1,
            next_timer: 1,
            client_timers: HashMap::new(),
            native_text: HashMap::new(),
            composition: HashMap::new(),
            wanted_text: HashMap::new(),
            frames: HashMap::new(),
            frame_observers: HashMap::new(),
            scroll_content: HashMap::new(),
            hidden_applied: HashMap::new(),
            text_policies: HashMap::new(),
            layout_memo: slotmap::SecondaryMap::new(),
            pending_focus: Vec::new(),
            early_focus: Vec::new(),
            focused: None,
            focus_moves: 0,
            focus_left: false,
            attached_composites: Vec::new(),
            woken: Vec::new(),
            fonts_seen: crate::fonts::generation(),
        }
    }

    pub(crate) fn key(&self, id: NodeId) -> Result<LKey, OpError> {
        self.ids.get(&id).copied().ok_or(OpError::UnknownNode(id))
    }

    pub(crate) fn widget(&self, id: NodeId) -> Option<WidgetId> {
        self.ids.get(&id).and_then(|k| self.nodes[*k].widget)
    }

    /// A live widget's box in its window's coordinates, from the last
    /// layout, less the offset of every scroll view it is in as the backend
    /// reports it ([`NativeGeometry`]): where it is on screen. For
    /// anchoring overlays.
    pub(crate) fn window_rect(&self, widget: WidgetId) -> Option<crate::protocol::Rect> {
        let mut key = *self.widget_lookup.get(&widget)?;
        let size = self.taffy.layout(self.nodes.get(key)?.taffy).ok()?.size;
        let (mut x, mut y) = (0.0, 0.0);
        let mut first = true;
        loop {
            let node = self.nodes.get(key)?;
            let location = self.taffy.layout(node.taffy).ok()?.location;
            x += location.x;
            y += location.y;
            // What is inside a scroll view moves up and left as it scrolls;
            // the scroll view itself does not.
            if !first && node.kind == ElementKind::Scroll {
                let offset = node
                    .widget
                    .zip(self.geometry.as_ref())
                    .and_then(|(w, g)| g.scroll_offset(w));
                if let Some((ox, oy)) = offset {
                    x -= ox;
                    y -= oy;
                }
            }
            first = false;
            match node.parent {
                Some(parent) => key = parent,
                None => break,
            }
        }
        // In a table's cell: where the cell is in the table, less how far
        // the table is scrolled, from the table's own place.
        if let Some(cell) = self.cells.iter().find(|c| c.root == key) {
            let table = self.window_rect(cell.cell.table)?;
            let (ox, oy) = self
                .geometry
                .as_ref()
                .and_then(|g| g.scroll_offset(cell.cell.table))
                .unwrap_or((0.0, 0.0));
            x += table.x + cell.origin.0 - ox;
            y += table.y + cell.origin.1 - oy;
        }
        Some(crate::protocol::Rect::new(x, y, size.width, size.height))
    }

    /// Whether the live widget `widget` is scrolled out of view: its box
    /// on screen ([`Self::window_rect`]) misses the box of a scroll view or
    /// table it is in, which is that one's visible region. A widget not laid
    /// out is not.
    pub(crate) fn scrolled_out(&self, widget: WidgetId) -> bool {
        let (Some(rect), Some(&start)) =
            (self.window_rect(widget), self.widget_lookup.get(&widget))
        else {
            return false;
        };
        self.any_view_around(start, |view| {
            rect.x >= view.x + view.width
                || rect.x + rect.width <= view.x
                || rect.y >= view.y + view.height
                || rect.y + rect.height <= view.y
        })
    }

    /// Whether the visible region of a scroll view or table that `start` is
    /// in is one that `misses`.
    fn any_view_around(&self, start: LKey, misses: impl Fn(crate::protocol::Rect) -> bool) -> bool {
        let mut key = self.around(start);
        while let Some(k) = key {
            let Some(node) = self.nodes.get(k) else {
                return false;
            };
            // A table whose backend does not say how far it is scrolled has
            // its rows anywhere.
            let clips = |w: &WidgetId| match node.kind {
                ElementKind::Scroll => true,
                ElementKind::Table => {
                    let geometry = self.geometry.as_ref();
                    geometry.is_some_and(|g| g.scroll_offset(*w).is_some())
                }
                _ => false,
            };
            if let Some(view) = node.widget.filter(clips).and_then(|w| self.window_rect(w)) {
                if misses(view) {
                    return true;
                }
            }
            key = self.around(k);
        }
        false
    }

    /// Whether the point `at` in the frame of the live widget `widget` is on
    /// it: inside, in view, and not on something in it that takes the pointer
    /// itself.
    pub(crate) fn is_under(&self, widget: WidgetId, at: (f32, f32)) -> bool {
        let (Some(rect), Some(&start)) =
            (self.window_rect(widget), self.widget_lookup.get(&widget))
        else {
            return false;
        };
        let (x, y) = (rect.x + at.0, rect.y + at.1);
        let has = |r: crate::protocol::Rect| {
            (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y)
        };
        has(rect)
            && !self.any_view_around(start, |view| !has(view))
            && !self.takes_pointer_within(start, &has)
    }

    /// Whether something in `key` that a press would go to, and not to
    /// `key`, is where `has` says.
    fn takes_pointer_within(
        &self,
        key: LKey,
        has: &impl Fn(crate::protocol::Rect) -> bool,
    ) -> bool {
        self.nodes[key].children.iter().any(|&child| {
            let node = &self.nodes[child];
            if node.hidden {
                return false;
            }
            let here = node.widget.and_then(|w| self.window_rect(w)).map(has);
            // What a widget holds is clipped to it, or drawn inside it.
            here != Some(false)
                && (here.is_some() && takes_pointer(node) || self.takes_pointer_within(child, has))
        })
    }

    /// Whether no window is open but status items' popovers: the app's
    /// last window has closed.
    pub(crate) fn no_lasting_windows(&self) -> bool {
        self.windows.iter().all(|w| w.transient)
    }

    /// Whether the focus can be on widget `id`: shown, enabled, and, for a
    /// surface, focusable.
    pub(crate) fn can_hold_focus(&self, id: WidgetId) -> bool {
        use crate::protocol::Prop;
        let Some(&key) = self.widget_lookup.get(&id) else {
            return true; // a component's own, made outside the tree
        };
        let node = &self.nodes[key];
        let has = |prop: &Prop| node.applied_props.contains(prop);
        let cell = Prop::AccessibilityRole(crate::protocol::AccessibilityRole::Cell);
        if has(&Prop::Enabled(false)) && !has(&cell) {
            return false;
        }
        if node.kind == ElementKind::Surface
            && !node.explicit_focusable.unwrap_or(false)
            && !has(&Prop::Focusable(true))
        {
            return false;
        }
        self.shown(key)
    }

    /// Whether widget `id` is one of the tree's, and disabled.
    pub(crate) fn is_disabled(&self, id: WidgetId) -> bool {
        let disabled = crate::protocol::Prop::Enabled(false);
        let node = self.widget_lookup.get(&id).map(|key| &self.nodes[*key]);
        node.is_some_and(|node| node.applied_props.contains(&disabled))
    }

    /// Whether widget `id` is one of the tree's, not one a component made.
    pub(crate) fn knows(&self, id: WidgetId) -> bool {
        self.widget_lookup.contains_key(&id)
    }

    /// Whether neither `key` nor anything it is in is hidden.
    fn shown(&self, key: LKey) -> bool {
        let mut at = Some(key);
        while let Some(node) = at.and_then(|key| self.nodes.get(key)) {
            if node.hidden {
                return false;
            }
            at = at.and_then(|key| self.around(key));
        }
        true
    }

    /// [`Self::shown`], for a widget of the tree.
    pub(crate) fn shows(&self, widget: WidgetId) -> bool {
        self.widget_lookup
            .get(&widget)
            .is_some_and(|key| self.shown(*key))
    }

    /// Whether the live widget `widget` is `ancestor` or inside it.
    pub(crate) fn widget_within(&self, widget: WidgetId, ancestor: NodeId) -> bool {
        let (Some(mut key), Some(&target)) = (
            self.widget_lookup.get(&widget).copied(),
            self.ids.get(&ancestor),
        ) else {
            return false;
        };
        loop {
            if key == target {
                return true;
            }
            match self.around(key) {
                Some(outer) => key = outer,
                None => return false,
            }
        }
    }

    /// What `key` is in: its parent, or for the root of a table's cell,
    /// which has none, the table. Every walk outwards that is about what the
    /// user sees goes by this; `Node::parent` alone is for layout and native
    /// parents, for which each cell is a root of its own.
    pub(crate) fn around(&self, key: LKey) -> Option<LKey> {
        let node = self.nodes.get(key)?;
        node.parent.or_else(|| {
            let cell = self.cells.iter().find(|c| c.root == key)?;
            self.widget_lookup.get(&cell.cell.table).copied()
        })
    }

    /// Give widget `widget`'s node a natural height (`None`: its kind's
    /// default), for a view onto content of any size whose content height
    /// only its component knows (W6-C: a table's rows). It is what
    /// [`layout::measure`] gives the node where nothing else sizes it; the
    /// node still stretches, flexes and shrinks as its style says.
    pub(crate) fn set_natural_height(&mut self, widget: WidgetId, height: Option<f32>) {
        let Some(&key) = self.widget_lookup.get(&widget) else {
            return;
        };
        let taffy_node = self.nodes[key].taffy;
        let Some(ctx) = self.taffy.get_node_context_mut(taffy_node) else {
            return;
        };
        if ctx.natural_height != height {
            ctx.natural_height = height;
            self.taffy.mark_dirty(taffy_node).expect("taffy mark_dirty");
            self.layout_dirty = true;
        }
    }

    /// The backend measured the number input `widget`: it needs `width`,
    /// instead of what the metrics say of every one. The frame of a themed
    /// field holds that and its own padding.
    pub(crate) fn set_measured_min_width(&mut self, widget: WidgetId, width: f32) {
        let mut next = self.widget_lookup.get(&widget).copied();
        while let Some(key) = next {
            let node = &mut self.nodes[key];
            let frame = node.style.control_kind == Some(WidgetKind::NumberInput);
            if (frame || node.kind == ElementKind::NumberInput)
                && node.measured_min_width.replace(width) != Some(width)
            {
                self.refresh_layout_style(key);
                self.refresh_transparent_parent(key);
            }
            next = self.nodes[key].parent.filter(|_| !frame);
        }
    }

    pub(crate) fn node_of(&self, widget: WidgetId) -> Option<NodeId> {
        self.widget_lookup.get(&widget).map(|k| self.nodes[*k].id)
    }

    pub(crate) fn native_parent(&self, widget: WidgetId) -> Option<NativeParent> {
        let key = self.widget_lookup.get(&widget)?;
        self.nodes.get(*key)?.native_parent
    }

    pub(crate) fn kind(&self, id: NodeId) -> Option<ElementKind> {
        self.ids.get(&id).map(|k| self.nodes[*k].kind)
    }

    pub(crate) fn window_of(&self, id: NodeId) -> Option<WindowId> {
        self.ids.get(&id).and_then(|k| self.nodes[*k].window)
    }

    /// The nodes in `id`: its content.
    pub(crate) fn children(&self, id: NodeId) -> Vec<NodeId> {
        self.ids
            .get(&id)
            .map(|k| {
                let content = &self.nodes[*k].children[..self.content_len(*k)];
                content.iter().map(|c| self.nodes[*c].id).collect()
            })
            .unwrap_or_default()
    }

    /// Mark `key` as the overlay layer of the root it is in, which was laid
    /// out around it as around its content.
    pub(crate) fn set_overlay_layer(&mut self, key: LKey) {
        self.nodes[key].overlay_layer = true;
        self.refresh_layout_style(key);
        if let Some(root) = self.nodes[key].parent {
            self.refresh_transparent_host(root);
        }
    }

    /// How many of `key`'s children are its content: all, but for the
    /// overlay layer that stays last in the root of a client's window,
    /// whoever builds or edits the content.
    pub(crate) fn content_len(&self, key: LKey) -> usize {
        let children = &self.nodes[key].children;
        let layer = children
            .last()
            .is_some_and(|c| self.nodes[*c].overlay_layer);
        children.len() - usize::from(layer)
    }

    /// The props the builds gave a node: what it has applied, without those
    /// only an ops client's layer set.
    pub(crate) fn own_props(&self, id: NodeId) -> impl Iterator<Item = &Prop> {
        let node = self.ids.get(&id).map(|k| &self.nodes[*k]);
        node.into_iter().flat_map(|node| {
            let layer = node.client_layer.as_deref();
            node.applied_props.iter().filter(move |p| {
                layer.is_none_or(|l| {
                    find_prop(&l.props, p).is_none() || find_prop(&l.own, p).is_some()
                })
            })
        })
    }

    pub(crate) fn window(&self, window: WindowId) -> Option<&TreeWindow> {
        self.windows.iter().find(|w| w.id == window)
    }

    pub(crate) fn window_mut(&mut self, window: WindowId) -> Option<&mut TreeWindow> {
        self.windows.iter_mut().find(|w| w.id == window)
    }

    pub(crate) fn alloc_timer(&mut self) -> u64 {
        let id = self.next_timer;
        self.next_timer += 1;
        id
    }

    /// Create a detached node with initial props. `props` go to the native
    /// widget's `Create` verbatim, in order (static `FontFamily` values may
    /// repeat as a fallback list); later props go through
    /// [`Tree::set_prop`]. `reserve_bold` and `min_lines` are measurement
    /// policies of the builder layer.
    pub(crate) fn create(
        &mut self,
        id: NodeId,
        kind: ElementKind,
        style: &Style,
        props: Vec<Prop>,
        reserve_bold: bool,
        min_lines: usize,
    ) -> Result<LKey, OpError> {
        if self.ids.contains_key(&id) {
            return Err(OpError::DuplicateNode(id));
        }
        let mut taffy_style = layout::to_taffy(kind, style, &*self.metrics);
        if kind == ElementKind::Scroll {
            // Reserve the platform's permanent scrollbar gutter (0 on
            // overlay-scroller platforms) so content never lays out under
            // the bar.
            taffy_style.scrollbar_width = self
                .measurer
                .scrollbar_inset_for(crate::protocol::ScrollBars::of(&props));
        }
        if kind == ElementKind::Divider {
            layout::divider_axis(&mut taffy_style, style, false);
        }
        let taffy_node = self.taffy.new_leaf(taffy_style).expect("taffy new_leaf");
        let wkind = native_kind(kind);
        // Seed the per-prop cutoff with the initial props (last occurrence
        // wins, matching backend apply order) so a reactive re-fire
        // recomputing an identical value is a no-op, and so the reconciler
        // knows exactly what this node has applied. Editable-text `Text`
        // stays out: `native_text` is authoritative for it.
        let mut seeded: Vec<Prop> = Vec::with_capacity(props.len());
        for p in &props {
            if is_editable(kind) && matches!(p, Prop::Text(_)) {
                continue;
            }
            match seeded
                .iter_mut()
                .find(|q| std::mem::discriminant(&**q) == std::mem::discriminant(p))
            {
                Some(q) => *q = p.clone(),
                None => seeded.push(p.clone()),
            }
        }
        let key = self.nodes.insert(Node {
            id,
            parent: None,
            children: Vec::new(),
            taffy: taffy_node,
            kind,
            widget: None,
            native_parent: None,
            window: None,
            relax_min_height: style.min_height == crate::style::Dim::Auto,
            applied_props: if wkind.is_some() { seeded } else { Vec::new() },
            hidden: false,
            veiled: None,
            client_layer: None,
            client_outer: None,
            measured_min_width: None,
            style: style.clone(),
            create_props: Vec::new(),
            listen: EventMask::NONE,
            text_seq: 0,
            text_from_build: is_editable(kind) && props.iter().any(|p| matches!(p, Prop::Text(_))),
            is_root: false,
            explicit_focusable: None,
            explicit_pointer: None,
            layout_transparent: false,
            index_seen: 0,
            overlay_layer: false,
            composite: false,
            asleep: false,
            slot_owner: None,
        });
        self.ids.insert(id, key);
        if let Some(wkind) = wkind {
            // Attach measurement context for text-sized widgets.
            if is_measured(wkind) {
                let text = props
                    .iter()
                    // A log's text can be long, and does not size it.
                    .filter(|_| !layout::fills_its_space(wkind))
                    .find_map(|p| match p {
                        Prop::Text(t) => Some(t.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                let items = props
                    .iter()
                    .find_map(|p| match p {
                        Prop::Items(i) => Some(i.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                let mut text_style = style.text_style(&*self.metrics);
                text_style.weight = shown_weight(
                    &self.capabilities,
                    live_weight(&props, text_style.weight, reserve_bold),
                );
                text_style.line_height =
                    shown_line_height(&self.capabilities, text_style.line_height);
                // The backend applies the create props in order and skips
                // families it does not support (see set_prop), so the font
                // on screen is the last supported family, else its default.
                text_style.family = props
                    .iter()
                    .rev()
                    .find_map(|p| match p {
                        Prop::FontFamily(f) if self.measurer.supports_family(*f) => Some(*f),
                        _ => None,
                    })
                    .unwrap_or(FontFamily::System);
                crate::fonts::note_use(text_style.family);
                text_style.figures = props
                    .iter()
                    .rev()
                    .find_map(|p| match p {
                        Prop::Figures(f) => Some(*f),
                        _ => None,
                    })
                    .unwrap_or_default();
                // A Shape's natural size is its path's view box.
                let view_box = props.iter().rev().find_map(|p| match p {
                    Prop::Path(path) => Some(path.view_box),
                    _ => None,
                });
                let ctx = MeasureCtx {
                    view_box,
                    natural_height: None,
                    kind: wkind,
                    text,
                    items,
                    text_style,
                    wrap: style.wrap,
                    reserve_bold,
                    min_lines,
                    word_floor: Default::default(),
                    control_size: style.control_size,
                };
                self.taffy
                    .set_node_context(taffy_node, Some(ctx))
                    .expect("taffy set_node_context");
                for p in &props {
                    self.update_text_policy(key, p);
                }
            }
            self.nodes[key].create_props = sent_on_create(props);
        }
        Ok(key)
    }

    /// Insert the detached node `child` into `parent` at child position
    /// `at` (appended when `None`), creating its widgets if `parent` is
    /// attached to a window.
    pub(crate) fn insert(&mut self, parent: LKey, child: LKey, at: Option<usize>) {
        let parent_is_row = self.nodes[parent].kind == ElementKind::Row;
        let child_node = &self.nodes[child];
        if child_node.kind == ElementKind::Divider {
            // 1pt thick along the parent stack's main axis, stretched across
            // the cross axis.
            let mut taffy_style =
                layout::to_taffy(ElementKind::Divider, &child_node.style, &*self.metrics);
            layout::divider_axis(&mut taffy_style, &child_node.style, parent_is_row);
            taffy_style.display = display_for(child_node.hidden, &child_node.style);
            self.taffy
                .set_style(child_node.taffy, taffy_style)
                .expect("taffy set_style");
        }
        let index = at.unwrap_or(self.content_len(parent));
        let (parent_taffy, child_taffy) = (self.nodes[parent].taffy, self.nodes[child].taffy);
        self.taffy
            .insert_child_at_index(parent_taffy, index, child_taffy)
            .expect("taffy insert_child_at_index");
        self.nodes[child].parent = Some(parent);
        self.nodes[parent].children.insert(index, child);
        self.nodes[child].index_seen = index;
        self.layout_dirty = true;
        if self.nodes[parent].layout_transparent {
            self.refresh_layout_style(child);
            self.refresh_transparent_host(parent);
        }
        self.refresh_filling(child);
        if self.nodes[parent].kind == ElementKind::Scroll {
            self.refresh_layout_style(child);
        }
        let p = &self.nodes[parent];
        if let (Some(native_parent), Some(window)) = (p.native_parent, p.window) {
            let native_parent = content_parent(p.kind, p.widget, index, native_parent);
            self.attach(child, native_parent, window);
        }
    }

    /// Report the detached node `id` in [`Tree::woken`] once it is attached.
    /// Whether there is such a node.
    pub(crate) fn sleep_until_attached(&mut self, id: NodeId) -> bool {
        let node = self.ids.get(&id).and_then(|k| self.nodes.get_mut(*k));
        node.map(|node| node.asleep = true).is_some()
    }

    /// Give a detached subtree its window: create its widgets in document
    /// order, each `Create` carrying the props set so far.
    pub(crate) fn attach(&mut self, key: LKey, native_parent: NativeParent, window: WindowId) {
        let node = &mut self.nodes[key];
        node.native_parent = Some(native_parent);
        node.window = Some(window);
        if node.composite {
            self.attached_composites.push(node.id);
        }
        if std::mem::take(&mut node.asleep) {
            self.woken.push(node.id);
        }
        let node = &self.nodes[key];
        let kind = node.kind;
        if let Some(wkind) = native_kind(kind) {
            let id = WidgetId(self.next_widget);
            self.next_widget += 1;
            let props = std::mem::take(&mut self.nodes[key].create_props);
            self.nodes[key].widget = Some(id);
            self.widget_lookup.insert(id, key);
            if is_editable(kind) {
                if let Some(Prop::Text(t)) = props.iter().find(|p| matches!(p, Prop::Text(_))) {
                    self.native_text.insert(id, t.clone());
                }
            }
            let before = super::order::next_widget_after(&self.nodes, key);
            let create_index = self.mutations.len();
            self.mutations.push(Mutation::Create {
                id,
                kind: wkind,
                parent: native_parent,
                props,
                before,
            });
            self.pending_creates.insert(id, create_index);
            self.layout_dirty = true;
        }
        let node = &self.nodes[key];
        let (kind, widget) = (node.kind, node.widget);
        for (index, child) in node.children.clone().into_iter().enumerate() {
            let child_parent = content_parent(kind, widget, index, native_parent);
            self.attach(child, child_parent, window);
        }
    }

    /// Remove the children of `key` from index `start` on.
    pub(crate) fn remove_children_from(&mut self, key: LKey, start: usize) -> Removed {
        let end = self.content_len(key);
        if start >= end {
            return Removed::default();
        }
        let gone = self.nodes[key].children.drain(start..end).collect();
        self.remove_drained(key, gone)
    }

    /// Remove those of the children of `key` that are among `goes`, with one
    /// walk of the list.
    pub(crate) fn remove_children(&mut self, key: LKey, goes: &HashSet<LKey>) -> Removed {
        let children = std::mem::take(&mut self.nodes[key].children);
        crate::steps::count(children.len());
        let (gone, kept): (Vec<_>, Vec<_>) = children.iter().partition(|c| goes.contains(c));
        self.nodes[key].children = kept;
        self.remove_drained(key, gone)
    }

    /// Remove `gone`, which `key` lists no more as its children.
    fn remove_drained(&mut self, key: LKey, gone: Vec<LKey>) -> Removed {
        let mut removed = Removed::default();
        if gone.is_empty() {
            return removed;
        }
        // Taffy would search its own list for each.
        let children = &self.nodes[key].children;
        crate::steps::count(children.len());
        let kept: Vec<taffy::NodeId> = children.iter().map(|c| self.nodes[*c].taffy).collect();
        self.taffy
            .set_children(self.nodes[key].taffy, &kept)
            .expect("taffy set_children");
        for child in gone {
            self.remove_or_rescue(child, &mut removed);
        }
        // Any removal reshapes the taffy tree, whether or not a native
        // widget was involved (virtual columns and spacers still occupy
        // layout space).
        self.layout_dirty = true;
        if self.nodes[key].layout_transparent {
            self.refresh_transparent_host(key);
        }
        removed
    }

    /// Remove a node and its subtree, detaching it from its parent.
    pub(crate) fn remove(&mut self, key: LKey) -> Removed {
        let mut removed = Removed::default();
        let parent = self.nodes[key].parent;
        if let Some(parent) = parent {
            crate::steps::count(self.nodes[parent].children.len());
            self.nodes[parent].children.retain(|c| *c != key);
        }
        self.remove_subtree(key, &mut removed);
        self.layout_dirty = true;
        if let Some(parent) = parent.filter(|p| self.nodes[*p].layout_transparent) {
            self.refresh_transparent_host(parent);
        }
        removed
    }

    /// Remove the unlinked child `key` of a node being removed, unless it
    /// is slotted: a slotted node outlives the expansion that placed it, so
    /// it is detached (its widgets destroyed, the node kept) and reported
    /// as an orphan for its owner to place again.
    fn remove_or_rescue(&mut self, key: LKey, removed: &mut Removed) {
        if self.nodes[key].slot_owner.is_some() {
            self.unlink(key);
            self.detach_subtree(key, removed);
            removed.orphans.push(self.nodes[key].id);
        } else {
            self.remove_subtree(key, removed);
        }
    }

    /// Destroy native widgets leaf-first, drop logical and taffy nodes, and
    /// clear lookup entries. The caller has unlinked `key` from its parent.
    pub(crate) fn remove_subtree(&mut self, key: LKey, removed: &mut Removed) {
        let Some(node) = self.nodes.get_mut(key) else {
            return;
        };
        let children = std::mem::take(&mut node.children);
        for child in children {
            self.remove_or_rescue(child, removed);
        }
        let node = self.nodes.remove(key).expect("node exists");
        self.ids.remove(&node.id);
        removed.nodes.push(node.id);
        if node.id.0 < NodeId::RESERVED {
            self.retired.insert(node.id);
        }
        if let Some(id) = node.widget {
            if node.kind == ElementKind::Table {
                self.remove_cells(id, removed);
            }
            self.mutations.push(Mutation::Destroy { id });
            self.widget_lookup.remove(&id);
            self.native_text.remove(&id);
            self.frames.remove(&id);
            self.scroll_content.remove(&id);
            self.hidden_applied.remove(&id);
            self.composition.remove(&id);
            self.wanted_text.remove(&id);
            self.pending_focus.retain(|t| *t != FocusTarget::Widget(id));
            if self.focused == Some(id) {
                self.focused = None;
            }
            removed.widgets.push(id);
        }
        self.text_policies.remove(&node.taffy);
        // Detach from the taffy parent then drop the taffy node. Children
        // were already removed recursively above, so this removes a leaf.
        // taffy's `remove` does not invalidate the parent's cached layout
        // (unlike `remove_child`), so dirty the parent here: otherwise every
        // ancestor keeps the removed node's space.
        let parent = self.taffy.parent(node.taffy);
        let _ = self.taffy.remove(node.taffy);
        if let Some(parent) = parent {
            self.taffy.mark_dirty(parent).expect("taffy mark_dirty");
            self.layout_dirty = true;
        }
    }

    /// Remove what is mounted in the cells of `table`, which goes: its cell
    /// roots are nobody's children, and their widgets are inside it.
    fn remove_cells(&mut self, table: WidgetId, removed: &mut Removed) {
        let of_it = |c: &TreeCell| c.cell.table == table;
        let roots: Vec<LKey> = self
            .cells
            .iter()
            .filter(|c| of_it(c))
            .map(|c| c.root)
            .collect();
        self.cells.retain(|c| !of_it(c));
        for root in roots {
            self.remove_subtree(root, removed);
        }
    }

    /// Take `key`'s taffy node out of its taffy parent, dirtying the parent.
    fn unlink_taffy(&mut self, key: LKey) {
        let taffy_node = self.nodes[key].taffy;
        if let Some(parent) = self.taffy.parent(taffy_node) {
            let _ = self.taffy.remove_child(parent, taffy_node);
            self.taffy.mark_dirty(parent).expect("taffy mark_dirty");
        }
        self.layout_dirty = true;
    }

    /// Make `key` a node without a parent, and with the layout style of one.
    fn unlink(&mut self, key: LKey) {
        self.unlink_taffy(key);
        let parent = self.nodes[key].parent.take();
        if parent.is_some_and(|p| self.nodes[p].kind == ElementKind::Scroll) {
            self.refresh_layout_style(key);
        }
    }

    /// Detach the attached node `key` from its parent and its window: its
    /// widgets are destroyed, but the nodes stay, with their props (sent
    /// again in the `Create`s when the node is attached again), children,
    /// listeners and slots. A no-op for a detached node.
    pub(crate) fn detach(&mut self, key: LKey) -> Removed {
        let mut removed = Removed::default();
        let Some(parent) = self.nodes[key].parent else {
            return removed;
        };
        crate::steps::count(self.nodes[parent].children.len());
        self.nodes[parent].children.retain(|c| *c != key);
        self.unlink(key);
        self.detach_subtree(key, &mut removed);
        if self.nodes[parent].layout_transparent {
            self.refresh_transparent_host(parent);
        }
        removed
    }

    /// Destroy the widgets of `key`'s subtree, keeping the nodes, which
    /// become detached. The caller has unlinked `key` from its parent.
    fn detach_subtree(&mut self, key: LKey, removed: &mut Removed) {
        let children = self.nodes[key].children.clone();
        for child in children {
            self.detach_subtree(child, removed);
        }
        let node = &mut self.nodes[key];
        node.native_parent = None;
        node.window = None;
        let Some(id) = node.widget.take() else {
            return;
        };
        let node_id = node.id;
        // The props the widget had become the props of its next `Create`.
        let mut props = node.applied_props.clone();
        if let Some(text) = self
            .wanted_text
            .get(&id)
            .or_else(|| self.native_text.get(&id))
        {
            props.retain(|p| !matches!(p, Prop::Text(_)));
            props.push(Prop::Text(text.clone()));
        }
        self.nodes[key].create_props = sent_on_create(props);
        if self.nodes[key].kind == ElementKind::Table {
            self.remove_cells(id, removed);
        }
        self.mutations.push(Mutation::Destroy { id });
        self.pending_creates.remove(&id);
        self.widget_lookup.remove(&id);
        self.native_text.remove(&id);
        self.frames.remove(&id);
        self.scroll_content.remove(&id);
        self.hidden_applied.remove(&id);
        self.composition.remove(&id);
        self.wanted_text.remove(&id);
        self.pending_focus.retain(|t| *t != FocusTarget::Widget(id));
        if self.focused == Some(id) {
            self.focused = None;
        }
        removed.detached.push((node_id, id));
        self.layout_dirty = true;
    }

    /// Apply a prop change to a node: the unchanged-value cutoff, echo
    /// suppression and IME holding for editable text, measurement upkeep,
    /// and the `SetProp` (or a merge into the node's pending `Create`). One
    /// under an ops client's layer waits there.
    pub(crate) fn set_prop(&mut self, key: LKey, prop: Prop) {
        if let Some(layer) = &mut self.nodes[key].client_layer {
            if find_prop(&layer.props, &prop).is_some() {
                put(&mut layer.own, prop);
                return;
            }
        }
        self.apply_prop(key, prop);
    }

    /// Lay `props` over `key`'s own, in place of those laid over it before.
    /// A prop that had one and has none now goes back to the node's own
    /// value, else to its default ([`prop_default`]; every prop laid over a
    /// node has one).
    pub(crate) fn set_client_props(&mut self, key: LKey, props: Vec<Prop>) {
        let old = self.nodes[key].client_layer.take();
        if old.is_none() && props.is_empty() {
            return;
        }
        let ClientLayer {
            props: before,
            mut own,
        } = old.map_or(
            ClientLayer {
                props: Vec::new(),
                own: Vec::new(),
            },
            |old| *old,
        );
        for prop in &before {
            if find_prop(&props, prop).is_some() {
                continue;
            }
            let kind = std::mem::discriminant(prop);
            let at = own.iter().position(|p| std::mem::discriminant(p) == kind);
            if let Some(at) = at {
                let value = own.remove(at);
                self.apply_prop(key, value);
            } else if let Some(default) = prop_default(prop) {
                self.apply_prop(key, default);
                let applied = &mut self.nodes[key].applied_props;
                applied.retain(|p| std::mem::discriminant(p) != kind);
            }
        }
        for prop in &props {
            if find_prop(&before, prop).is_none() {
                own.extend(find_prop(&self.nodes[key].applied_props, prop).cloned());
            }
            self.apply_prop(key, prop.clone());
        }
        if !props.is_empty() {
            self.nodes[key].client_layer = Some(Box::new(ClientLayer { props, own }));
        }
    }

    /// Set a prop on the node's widget.
    fn apply_prop(&mut self, key: LKey, prop: Prop) {
        let kind = self.nodes[key].kind;
        if native_kind(kind).is_none() {
            return; // virtual nodes have no props
        }
        let widget = self.nodes[key].widget;
        let editable_text = is_editable(kind) && matches!(prop, Prop::Text(_));
        if editable_text {
            self.nodes[key].text_from_build = true;
        }

        // Controlled-input echo suppression: don't push a text value the
        // native widget already has (it would reset the caret).
        if editable_text {
            if let (Prop::Text(t), Some(id)) = (&prop, widget) {
                // IME: while the user composes, hold programmatic text
                // back; the edit that ends the composition decides it.
                if let Some(composition) = self.composition.get_mut(&id) {
                    // A binding echoing the provisional text is no write,
                    // and must not replace the value a cancel restores.
                    if self.native_text.get(&id) != Some(t) {
                        composition.held = true;
                        self.wanted_text.insert(id, t.clone());
                    }
                    return;
                }
                self.wanted_text.insert(id, t.clone());
                if self.native_text.get(&id) == Some(t) {
                    return;
                }
                self.native_text.insert(id, t.clone());
            }
        } else {
            // Unchanged-prop cutoff: reactive re-fires routinely recompute
            // an identical value (a timer tick re-rendering a static
            // label); an equal prop must cost nothing — no re-measure, no
            // relayout, no mutation. Editable-text `Text` is excluded
            // because the native value drifts under user edits;
            // `native_text` above is authoritative for it.
            let applied = &mut self.nodes[key].applied_props;
            match applied
                .iter_mut()
                .find(|p| std::mem::discriminant(&**p) == std::mem::discriminant(&prop))
            {
                Some(p) if *p == prop => return,
                Some(p) => *p = prop.clone(),
                None => applied.push(prop.clone()),
            }
            // `CornerRadius` and `CornerRadii` replace each other: only the
            // one in effect stays, so the layout pass re-sends only it.
            match prop {
                Prop::CornerRadius(_) => applied.retain(|p| !matches!(p, Prop::CornerRadii(_))),
                Prop::CornerRadii(_) => applied.retain(|p| !matches!(p, Prop::CornerRadius(_))),
                _ => {}
            }
        }

        // Keep the measurement context in sync for size-affecting props. A
        // family the backend does not render leaves the native font, and so
        // the measured one, unchanged; the prop is still sent so the
        // backend can report it.
        let unsupported_family =
            matches!(prop, Prop::FontFamily(f) if !self.measurer.supports_family(f));
        if affects_measure(&prop) && !unsupported_family {
            let caps = self.capabilities;
            let taffy_node = self.nodes[key].taffy;
            if let Some(ctx) = self.taffy.get_node_context_mut(taffy_node) {
                // A new path re-measures only when its view box changed.
                let same_box = matches!(&prop, Prop::Path(p) if ctx.view_box == Some(p.view_box));
                match &prop {
                    Prop::Path(path) => ctx.view_box = Some(path.view_box),
                    Prop::Text(t) => ctx.text = t.clone(),
                    Prop::FontSize(s) => ctx.text_style.size = *s,
                    Prop::Bold(_) | Prop::FontWeight(_) => {
                        let applied = &self.nodes[key].applied_props;
                        ctx.text_style.weight = shown_weight(
                            &caps,
                            live_weight(applied, ctx.text_style.weight, ctx.reserve_bold),
                        );
                    }
                    Prop::LineHeight(l) => {
                        ctx.text_style.line_height = shown_line_height(&caps, *l);
                    }
                    Prop::FontFamily(f) => {
                        crate::fonts::note_use(*f);
                        ctx.text_style.family = *f;
                    }
                    Prop::Figures(f) => ctx.text_style.figures = *f,
                    Prop::Wrap(w) => ctx.wrap = *w,
                    Prop::Items(i) => ctx.items = i.clone(),
                    Prop::ControlSize(s) => ctx.control_size = *s,
                    _ => {}
                }
                if !same_box {
                    self.taffy.mark_dirty(taffy_node).expect("taffy mark_dirty");
                    self.layout_dirty = true;
                }
            }
        }

        // A scroll view's bars decide its permanent gutter.
        if kind == ElementKind::Scroll && matches!(prop, Prop::ScrollBars(_)) {
            self.refresh_layout_style(key);
            let taffy_node = self.nodes[key].taffy;
            self.taffy.mark_dirty(taffy_node).expect("taffy mark_dirty");
            self.layout_dirty = true;
        }

        // Line limits and truncation change a label's measured size.
        if self.update_text_policy(key, &prop) {
            let taffy_node = self.nodes[key].taffy;
            self.taffy.mark_dirty(taffy_node).expect("taffy mark_dirty");
            self.layout_dirty = true;
        }

        // A backend clamps a selection to the items it has when the
        // selection arrives, and keeps (or clamps again) when the items
        // change. So new items are always followed by the selection the app
        // wants, exactly as in a fresh `Create`, where `Selected` comes
        // after `Items`: otherwise a patched widget would keep a selection
        // clamped to its old items while a fresh mount of the same view
        // clamps to the new ones.
        let reselect = match (&prop, kind) {
            (Prop::Items(_), ElementKind::Select | ElementKind::RadioGroup) => self.nodes[key]
                .applied_props
                .iter()
                .find(|p| matches!(p, Prop::Selected(_)))
                .cloned(),
            _ => None,
        };

        let merge = |props: &mut Vec<Prop>, prop: Prop, reselect: Option<Prop>| {
            props.retain(|p| std::mem::discriminant(p) != std::mem::discriminant(&prop));
            props.push(prop);
            if let Some(selected) = reselect {
                props.retain(|p| !matches!(p, Prop::Selected(_)));
                props.push(selected);
            }
        };
        let Some(id) = widget else {
            // Not created yet: the prop goes into the `Create`.
            if !redundant_on_create(&self.nodes[key].create_props, &prop) {
                merge(&mut self.nodes[key].create_props, prop, reselect);
            }
            return;
        };
        // A surface is sent at most half its laid-out shorter side as a
        // corner radius (the requested one stays in `applied_props`; the
        // layout pass re-sends it when the frame changes).
        let prop = fit_radii(prop, self.frames.get(&id));
        // Merge into a pending Create for the same widget if one is in
        // flight (initial mount): backends then see a single
        // fully-specified Create.
        if let Some(&idx) = self.pending_creates.get(&id) {
            if let Mutation::Create { props, .. } = &mut self.mutations[idx] {
                if !redundant_on_create(props, &prop) {
                    merge(props, prop, reselect);
                }
                return;
            }
        }
        self.mutations.push(Mutation::SetProp { id, prop });
        if let Some(selected) = reselect {
            self.mutations
                .push(Mutation::SetProp { id, prop: selected });
        }
    }

    /// Record a `LineLimit` or `Truncation` for the measure pass. Returns
    /// whether the label's measurement changed.
    fn update_text_policy(&mut self, key: LKey, prop: &Prop) -> bool {
        let taffy_node = self.nodes[key].taffy;
        let mut policy = self
            .text_policies
            .get(&taffy_node)
            .copied()
            .unwrap_or_default();
        match prop {
            Prop::LineLimit(lines) => policy.line_limit = *lines,
            Prop::Truncation(truncation) => policy.truncation = *truncation,
            _ => return false,
        }
        let previous = if policy == TextPolicy::default() {
            self.text_policies.remove(&taffy_node)
        } else {
            self.text_policies.insert(taffy_node, policy)
        };
        previous.unwrap_or_default() != policy
    }

    /// Show or hide a node. A hidden node gets `display: none`, so it and
    /// its subtree take no layout space; the layout pass emits
    /// `Prop::Hidden` for the native widgets this hides and stops sending
    /// them frames.
    ///
    /// Under a veil the node stays hidden, and this is what it goes back to.
    pub(crate) fn set_hidden(&mut self, key: LKey, hidden: bool) {
        match &mut self.nodes[key].veiled {
            Some(own) => *own = hidden,
            None => self.show_hidden(key, hidden),
        }
    }

    /// Hide a node whatever its own `hidden` says, or stop.
    pub(crate) fn veil(&mut self, key: LKey, veiled: bool) {
        let own = self.nodes[key].veiled;
        match (veiled, own) {
            (true, None) => {
                self.nodes[key].veiled = Some(self.nodes[key].hidden);
                self.show_hidden(key, true);
            }
            (false, Some(own)) => {
                self.nodes[key].veiled = None;
                self.show_hidden(key, own);
            }
            _ => {}
        }
    }

    fn show_hidden(&mut self, key: LKey, hidden: bool) {
        let node = &mut self.nodes[key];
        if node.hidden == hidden {
            return;
        }
        node.hidden = hidden;
        let mut style = self.taffy.style(node.taffy).expect("taffy style").clone();
        style.display = display_for(hidden, &node.style);
        self.taffy
            .set_style(node.taffy, style)
            .expect("taffy set_style");
        self.layout_dirty = true;
        // A transparent host is hidden with its child.
        self.refresh_transparent_parent(key);
    }

    /// Update the style of an existing node, calling taffy's `set_style`
    /// (which invalidates its caches for the subtree) only on an actual
    /// change. `kind` is the kind the style is derived for (a `Dyn` host is
    /// a virtual column).
    ///
    /// The outer layout a client gave the composite this node lays out for
    /// goes over `style` (see [`Tree::set_client_outer`]).
    pub(crate) fn set_style(&mut self, key: LKey, kind: ElementKind, style: &Style) {
        let laid = self.under_client_outer(key, style);
        let node = &mut self.nodes[key];
        match (&laid, &mut node.client_outer) {
            (None, None) => {}
            (None, Some(outer)) => {
                outer.own = None;
                if outer.client.is_none() {
                    node.client_outer = None;
                }
            }
            (Some(_), outer) => outer.get_or_insert_default().own = Some(style.clone()),
        }
        let style = laid.as_ref().unwrap_or(style);
        let new_relax = style.min_height == crate::style::Dim::Auto;
        let node = &mut self.nodes[key];
        // The pre-layout scroll pass may have relaxed this node's auto
        // minimum height to 0; keep whatever it decided (it re-decides on
        // every relayout) so an unchanged style compares equal.
        let keep_relaxed = node.relax_min_height
            && new_relax
            && matches!(kind, ElementKind::Column | ElementKind::Row);
        // The semantic pass reads alignment the taffy style cannot show
        // (start and baseline are both flex-start there): a change to it
        // needs a layout even when the taffy style compares equal.
        let semantics_changed = layout::semantics_differ(&node.style, style);
        node.relax_min_height = new_relax;
        node.style = style.clone();
        let own = self.own_taffy_style(key, kind);
        let new_style = self.with_transparency(key, own);
        self.apply_taffy_style(key, new_style, keep_relaxed);
        if semantics_changed {
            self.layout_dirty = true;
            // The semantic passes walk only what taffy marks dirty.
            let taffy_node = self.nodes[key].taffy;
            self.taffy.mark_dirty(taffy_node).expect("taffy mark_dirty");
        }
        self.refresh_transparent_parent(key);
    }

    /// Lay out the composite `key` is the root of with the client's outer
    /// layout (size, flex, margins, self-alignment), or no longer. Its
    /// fields that are not the default win over the node's own, which come
    /// back when they go. A transparent host has no layout of its own, so
    /// they go to the child it shows: a control that changes its tier is
    /// laid out in both as if its builder had set them.
    pub(crate) fn set_client_outer(&mut self, key: LKey, client: Option<Style>) {
        match (&client, &mut self.nodes[key].client_outer) {
            (None, None) => return,
            (_, outer) => outer.get_or_insert_default().client = client,
        }
        // It may have another width: as when a window has one, what a grid
        // in it settled on at the old width is decided again. First, while
        // the grid's columns still say that its cells are stacked.
        layout::unstack_grids(&self.nodes, &mut self.taffy, key);
        self.lay_client_outer(key);
    }

    /// Undo what the grids around `key` settled on, before the node gets
    /// another width: they stack, or not, by what is in them.
    pub(crate) fn unstack_around(&mut self, key: LKey) {
        let mut outermost = None;
        let mut cursor = Some(key);
        while let Some(at) = cursor {
            let node = &self.nodes[at];
            if node.style.semantics().is_some_and(|s| s.grid.is_some()) {
                outermost = Some(at);
            }
            cursor = node.parent;
        }
        if let Some(grid) = outermost {
            layout::unstack_grids(&self.nodes, &mut self.taffy, grid);
        }
    }

    /// `own` with the client's outer layout over it, if `key` has any, from
    /// itself and from the transparent hosts it stands in for.
    fn under_client_outer(&self, key: LKey, own: &Style) -> Option<Style> {
        // A host has its child's: over its own style too, the child's
        // minimum would be the host's own, and one the app could not give.
        if self.hosts_transparently(key) {
            return None;
        }
        let mut laid = None;
        let mut cursor = key;
        loop {
            let node = &self.nodes[cursor];
            if let Some(client) = node.client_outer.as_ref().and_then(|o| o.client.as_ref()) {
                outer_layout(laid.get_or_insert_with(|| own.clone()), client);
            }
            match node.parent {
                Some(parent) if self.hosts_transparently(parent) => cursor = parent,
                _ => return laid,
            }
        }
    }

    /// Style `key`, and what lays out for it, again if a client's outer
    /// layout came to it or left.
    fn lay_client_outer(&mut self, key: LKey) {
        let node = &self.nodes[key];
        let (kind, given) = (node.kind, node.given_style());
        if node.client_outer.is_some() || self.under_client_outer(key, given).is_some() {
            let given = given.clone();
            self.set_style(key, kind, &given);
        }
        if self.nodes[key].layout_transparent {
            // By index: an app without a client pays no copy of the list.
            for i in 0..self.nodes[key].children.len() {
                self.lay_client_outer(self.nodes[key].children[i]);
            }
        }
    }

    /// The transparent host `key` has other children, or became one or
    /// stopped being one.
    fn refresh_transparent_host(&mut self, key: LKey) {
        self.lay_client_outer(key);
        self.refresh_layout_style(key);
        self.refresh_transparent_parent(key);
    }

    /// Make `key` lay out as if it were not there (or stop). A transparent
    /// node with one child takes that child's outer layout (size, minimum
    /// and maximum, margins, insets, flex-item fields, aspect ratio and
    /// visibility) and the child fills it, so the child is sized and placed
    /// against `key`'s parent, percentages included. With no child it is
    /// an ordinary node. `list_keyed_with` uses it for its per-row
    /// rebuild boundaries.
    pub(crate) fn set_layout_transparent(&mut self, key: LKey, transparent: bool) {
        if self.nodes[key].layout_transparent == transparent {
            return;
        }
        self.nodes[key].layout_transparent = transparent;
        let children = self.nodes[key].children.clone();
        for child in children {
            self.refresh_layout_style(child);
        }
        self.refresh_transparent_host(key);
    }

    /// The taffy style `key` derives from its own [`Style`], `kind` and
    /// visibility, before layout transparency.
    fn own_taffy_style(&self, key: LKey, kind: ElementKind) -> taffy::Style {
        let node = &self.nodes[key];
        let parent_is_row = node
            .parent
            .is_some_and(|p| self.nodes[p].kind == ElementKind::Row);
        let mut style = layout::to_taffy(kind, &node.style, &*self.metrics);
        if let Some(width) = node.measured_min_width {
            layout::apply_measured_min_width(&mut style, &node.style, width);
        }
        if kind == ElementKind::Scroll {
            let bars = crate::protocol::ScrollBars::of(&node.applied_props);
            style.scrollbar_width = self.measurer.scrollbar_inset_for(bars);
        }
        if kind == ElementKind::Divider {
            layout::divider_axis(&mut style, &node.style, parent_is_row);
        }
        if node.style.fills != Fills::No {
            layout::fill_rest(&mut style, &node.style, self.lies_in_a_row(key));
        }
        // Visibility is not part of the style: keep a hidden node hidden.
        style.display = display_for(node.hidden, &node.style);
        style
    }

    /// Whether what lays `key` out puts its children side by side. The
    /// transparent hosts around it have no say in that.
    fn lies_in_a_row(&self, key: LKey) -> bool {
        let mut parent = self.nodes[key].parent;
        while let Some(host) = parent.filter(|p| self.hosts_transparently(*p)) {
            parent = self.nodes[host].parent;
        }
        parent.is_some_and(|p| {
            matches!(
                self.nodes[p].kind,
                ElementKind::Row | ElementKind::SplitView
            )
        })
    }

    /// `key` came to a parent: a view that fills it does so along that
    /// parent's axis, also from inside transparent hosts.
    fn refresh_filling(&mut self, key: LKey) {
        let mut shown = key;
        while self.hosts_transparently(shown) {
            shown = self.nodes[shown].children[0];
        }
        if self.nodes[shown].style.fills != Fills::No {
            self.refresh_layout_style(shown);
            self.refresh_transparent_parent(shown);
        }
    }

    /// `own` with layout transparency applied: a transparent host takes its
    /// only child's outer layout, and that child fills its host.
    fn with_transparency(&self, key: LKey, own: taffy::Style) -> taffy::Style {
        let mut style = self.as_transparent_host(key, own);
        let node = &self.nodes[key];
        if !node.overlay_layer && node.parent.is_some_and(|p| self.hosts_transparently(p)) {
            fill_host(&mut style);
        }
        style
    }

    /// Whether `key` is a transparent host with its one child.
    fn hosts_transparently(&self, key: LKey) -> bool {
        let node = &self.nodes[key];
        node.layout_transparent && self.content_len(key) == 1
    }

    /// `style` with `key`'s child's outer layout, if `key` hosts it
    /// transparently.
    fn as_transparent_host(&self, key: LKey, mut style: taffy::Style) -> taffy::Style {
        if self.hosts_transparently(key) {
            let child = self.nodes[key].children[0];
            let kind = self.nodes[child].kind;
            // The child's outer layout as its own parent would see it: a
            // transparent child passes its own child's on.
            let outer = self.as_transparent_host(child, self.own_taffy_style(child, kind));
            take_outer_layout(&mut style, &outer);
        }
        style
    }

    /// Re-derive `key`'s taffy style from its stored style.
    fn refresh_layout_style(&mut self, key: LKey) {
        let node = &self.nodes[key];
        let kind = node.kind;
        let keep_relaxed =
            node.relax_min_height && matches!(kind, ElementKind::Column | ElementKind::Row);
        let own = self.own_taffy_style(key, kind);
        let style = self.with_transparency(key, own);
        self.apply_taffy_style(key, style, keep_relaxed);
    }

    /// A child of a transparent host changed its outer layout: re-derive
    /// the host, and its host in turn.
    fn refresh_transparent_parent(&mut self, key: LKey) {
        let mut child = key;
        while let Some(parent) = self.nodes[child].parent {
            if !self.nodes[parent].layout_transparent {
                break;
            }
            self.refresh_layout_style(parent);
            child = parent;
        }
    }

    /// Set `key`'s taffy style, calling taffy's `set_style` (which
    /// invalidates its caches for the subtree) only on an actual change.
    fn apply_taffy_style(&mut self, key: LKey, mut style: taffy::Style, keep_relaxed: bool) {
        let node = &self.nodes[key];
        let current = self.taffy.style(node.taffy).expect("taffy style");
        if keep_relaxed {
            style.min_size.height = current.min_size.height;
        }
        // What a scroll view shows may be taller than it is: a height in
        // points is not shrunk to the view. One in percent is of the view.
        let scrolled = node
            .parent
            .is_some_and(|p| self.nodes[p].kind == ElementKind::Scroll);
        if scrolled && style.size.height.into_option().is_some() {
            style.flex_shrink = 0.0;
        }
        if *current == style {
            return;
        }
        let (taffy_node, is_root) = (node.taffy, node.is_root);
        self.taffy
            .set_style(taffy_node, style)
            .expect("taffy set_style");
        self.layout_dirty = true;
        // The new style dropped the window's size pin: pin it again.
        if is_root {
            for window in self.windows.iter_mut().filter(|w| w.root == key) {
                window.last_layout_size = None;
            }
        }
    }

    /// Pick up font registrations made since the last layout
    /// ([`crate::fonts`]): every widget whose font is a family that gained
    /// a face is measured again, and gets its `FontFamily` sent again so
    /// the backend draws it with what is registered now (a family that was
    /// drawn in the system font until its registration switches to it).
    /// Nothing happens while the registry is unchanged.
    pub(crate) fn refresh_fonts(&mut self) {
        if self.fonts_seen == crate::fonts::generation() {
            return;
        }
        let (now, changed) = crate::fonts::changed_since(self.fonts_seen);
        self.fonts_seen = now;
        let keys: Vec<LKey> = self.nodes.keys().collect();
        for key in keys {
            let taffy_node = self.nodes[key].taffy;
            let Some(ctx) = self.taffy.get_node_context_mut(taffy_node) else {
                continue;
            };
            let FontFamily::Named(id) = ctx.text_style.family else {
                continue;
            };
            if !changed.contains(&id) {
                continue;
            }
            ctx.word_floor = Default::default();
            let family = ctx.text_style.family;
            self.taffy.mark_dirty(taffy_node).expect("taffy mark_dirty");
            self.layout_dirty = true;
            // A widget still waiting for its `Create` is created with the
            // registry as it is by then.
            if let Some(id) = self.nodes[key].widget {
                if !self.pending_creates.contains_key(&id) {
                    self.mutations.push(Mutation::SetProp {
                        id,
                        prop: Prop::FontFamily(family),
                    });
                }
            }
        }
    }

    /// Re-derive what every node took from the metrics and the measurer
    /// when it was created: its taffy style (control insets, the scroll
    /// gutter) and its default text size. Called when a backend installs
    /// new ones, so nodes prepared earlier (an ops client's first batch, sent
    /// before `run`) or laid out under the old ones (a theme change after
    /// `init`) follow. Every window is re-measured; the next layout moves
    /// what changed, with `SetFrame` only.
    pub(crate) fn refresh_metrics(&mut self) {
        let keys: Vec<LKey> = self.nodes.keys().collect();
        for key in keys {
            let (kind, style) = {
                let node = &self.nodes[key];
                (node.kind, node.given_style().clone())
            };
            self.set_style(key, kind, &style);
            // The weight and line height measured follow the backend's
            // capabilities, which may have arrived after the props.
            let caps = self.capabilities;
            let taffy_node = self.nodes[key].taffy;
            let node = &self.nodes[key];
            let props: Vec<&Prop> = node
                .create_props
                .iter()
                .chain(&node.applied_props)
                .collect();
            let line_height = props
                .iter()
                .rev()
                .find_map(|p| match p {
                    Prop::LineHeight(l) => Some(*l),
                    _ => None,
                })
                .unwrap_or(style.line_height);
            let owned: Vec<Prop> = props.into_iter().cloned().collect();
            if let Some(ctx) = self.taffy.get_node_context_mut(taffy_node) {
                let fallback = style.text_style(&*self.metrics).weight;
                ctx.text_style.weight =
                    shown_weight(&caps, live_weight(&owned, fallback, ctx.reserve_bold));
                ctx.text_style.line_height = shown_line_height(&caps, line_height);
            }
            let explicit_size = style.font_size.is_some()
                || self.nodes[key]
                    .applied_props
                    .iter()
                    .chain(&self.nodes[key].create_props)
                    .any(|p| matches!(p, Prop::FontSize(_)));
            if !explicit_size {
                let size = self.metrics.body_font().size;
                let taffy_node = self.nodes[key].taffy;
                if let Some(ctx) = self.taffy.get_node_context_mut(taffy_node) {
                    ctx.text_style.size = size;
                }
            }
        }
        let windows = self.windows.iter().map(|w| w.root);
        let roots: Vec<LKey> = windows.chain(self.cells.iter().map(|c| c.root)).collect();
        for root in roots {
            super::layout_pass::invalidate_measurements(self, root);
        }
        for window in &mut self.windows {
            window.last_layout_size = None;
        }
        self.layout_dirty = true;
    }

    /// Record a value the user set on a control (a toggle, a slider, a
    /// selection), so the app's answer is compared with what the control
    /// now shows: writing back the old value is a change and is sent.
    pub(crate) fn user_changed(&mut self, widget: WidgetId, prop: Prop) {
        let Some(key) = self.widget_lookup.get(&widget).copied() else {
            return;
        };
        let applied = &mut self.nodes[key].applied_props;
        match applied
            .iter_mut()
            .find(|p| std::mem::discriminant(&**p) == std::mem::discriminant(&prop))
        {
            Some(p) => *p = prop,
            None => applied.push(prop),
        }
    }

    /// Keep the builder layer's measurement-only text policies in sync when
    /// a label is reused. These never reach a backend; they affect only
    /// intrinsic size.
    pub(crate) fn set_measure_policy(&mut self, key: LKey, reserve_bold: bool, min_lines: usize) {
        let taffy_node = self.nodes[key].taffy;
        let applied = &self.nodes[key].applied_props;
        let Some(ctx) = self.taffy.get_node_context_mut(taffy_node) else {
            return;
        };
        let measured = shown_weight(
            &self.capabilities,
            live_weight(applied, FontWeight::REGULAR, reserve_bold),
        );
        if ctx.reserve_bold == reserve_bold
            && ctx.min_lines == min_lines
            && ctx.text_style.weight == measured
        {
            return;
        }
        ctx.reserve_bold = reserve_bold;
        ctx.min_lines = min_lines;
        ctx.text_style.weight = measured;
        self.taffy.mark_dirty(taffy_node).expect("taffy mark_dirty");
        self.layout_dirty = true;
    }

    /// Put `host`'s surviving children in a new order (`order`, a
    /// permutation of its current children) and emit the `Reorder`s that
    /// move their widgets to match. `old_index[i]` is the position
    /// `order[i]` had before.
    pub(crate) fn reorder_children(
        &mut self,
        host: LKey,
        mut order: Vec<LKey>,
        old_index: &[usize],
    ) {
        // An overlay layer is none of them, and stays where it is.
        let mut old_index = old_index.to_vec();
        let content = self.content_len(host);
        order.extend_from_slice(&self.nodes[host].children[content..]);
        old_index.extend(content..self.nodes[host].children.len());
        if self.nodes[host].children != order {
            let taffy_children: Vec<taffy::NodeId> =
                order.iter().map(|k| self.nodes[*k].taffy).collect();
            let host_taffy = self.nodes[host].taffy;
            self.taffy
                .set_children(host_taffy, &taffy_children)
                .expect("taffy set_children");
            self.nodes[host].children = order;
            self.layout_dirty = true;
        }
        crate::steps::count(old_index.len());
        super::order::emit_reorders(self, host, &old_index);
    }

    /// Move the attached child at index `from` of `parent` to index `to`
    /// (an index into the list without it) and move its widgets natively.
    pub(crate) fn move_child(&mut self, parent: LKey, from: usize, to: usize) {
        let child = self.nodes[parent].children.remove(from);
        self.nodes[parent].children.insert(to, child);
        let taffy_children: Vec<taffy::NodeId> = self.nodes[parent]
            .children
            .iter()
            .map(|k| self.nodes[*k].taffy)
            .collect();
        let parent_taffy = self.nodes[parent].taffy;
        self.taffy
            .set_children(parent_taffy, &taffy_children)
            .expect("taffy set_children");
        self.layout_dirty = true;
        if self.nodes[child].window.is_none() {
            return;
        }
        let anchor = super::order::next_widget_after(&self.nodes, child);
        let mut widgets = Vec::new();
        super::order::widgets_in(&self.nodes, child, &mut widgets);
        for id in widgets {
            self.mutations
                .push(Mutation::Reorder { id, before: anchor });
        }
    }

    /// Register a window whose content is the detached node `root`, and
    /// create its widgets. Emits `CreateWindow` first.
    pub(crate) fn open_window(
        &mut self,
        window: WindowId,
        options: &super::WindowOptions,
        root: LKey,
        client: bool,
    ) {
        self.used_windows.insert(window);
        let controls = options.controls.effective();
        // A window of fixed size has that size for its minimum, so no
        // backend grows it to a minimum the app never thought about.
        let (min_width, min_height) = match controls.resizable {
            true => (options.min_width, options.min_height),
            false => (options.width, options.height),
        };
        // Lowered for a backend without `window_styles` in `finish`.
        let (style, subtitle) = (options.style, options.subtitle.clone());
        self.mutations.push(Mutation::CreateWindow {
            window,
            title: options.title.clone(),
            width: options.width,
            height: options.height,
            min_width,
            min_height,
            titlebar_transparent: options.titlebar_transparent,
            background: options.background,
            movable_by_background: options.movable_by_background,
            appearance: options.appearance,
            style,
            subtitle,
            autosave: options.autosave.clone(),
            activation: options.activation,
            controls,
            placement: options.placement,
        });
        self.nodes[root].is_root = true;
        self.windows.push(TreeWindow {
            id: window,
            root,
            size: (options.width, options.height),
            last_layout_size: None,
            scale: 1.0,
            client,
            closable: controls.closable,
            transient: matches!(
                options.placement,
                crate::protocol::WindowPlacement::StatusItem { .. }
            ),
        });
        self.attach(root, NativeParent::Window(window), window);
        self.layout_dirty = true;
    }

    /// Register the detached node `root` as the content of table cell
    /// `cell` in `window`, `size` points, and create its widgets under
    /// `NativeParent::TableCell(cell)`.
    pub(crate) fn open_cell(
        &mut self,
        cell: crate::protocol::CellKey,
        root: LKey,
        window: WindowId,
        size: (f32, f32),
    ) {
        self.nodes[root].is_root = true;
        self.cells.push(TreeCell {
            cell,
            root,
            window,
            size,
            last_layout_size: None,
            origin: (0.0, 0.0),
        });
        self.attach(root, NativeParent::TableCell(cell), window);
        self.layout_dirty = true;
    }

    /// The size cell `cell`'s content takes at its natural size, or, given
    /// `width`, at that width: laid out apart from any window.
    pub(crate) fn measure_cell(
        &mut self,
        cell: crate::protocol::CellKey,
        width: Option<f32>,
    ) -> (f32, f32) {
        let Some(root) = self.cells.iter().find(|c| c.cell == cell).map(|c| c.root) else {
            return (0.0, 0.0);
        };
        let root_taffy = self.nodes[root].taffy;
        let mut style = self.taffy.style(root_taffy).expect("taffy style").clone();
        style.size = taffy::Size::auto();
        self.taffy
            .set_style(root_taffy, style)
            .expect("taffy set_style");
        let available = taffy::Size {
            width: width.map_or(
                taffy::AvailableSpace::MaxContent,
                taffy::AvailableSpace::Definite,
            ),
            height: taffy::AvailableSpace::MaxContent,
        };
        let (measurer, metrics) = (self.measurer.clone(), self.metrics.clone());
        let policies = &self.text_policies;
        self.taffy
            .compute_layout_with_measure(
                root_taffy,
                available,
                |known, available, node, ctx, style| {
                    super::layout_pass::measure_with_policy(
                        crate::layout::without_padding(known, style),
                        available,
                        ctx.map(|c| &*c),
                        policies.get(&node),
                        measurer.as_ref(),
                        metrics.as_ref(),
                    )
                },
            )
            .expect("taffy compute_layout");
        let size = self.taffy.layout(root_taffy).expect("taffy layout").size;
        // Pinned again at the next layout.
        if let Some(c) = self.cells.iter_mut().find(|c| c.cell == cell) {
            c.last_layout_size = None;
        }
        self.layout_dirty = true;
        (size.width.ceil(), size.height.ceil())
    }

    /// The table cells widget `id` is in, the innermost first: more than one
    /// in a table in a table's cell.
    pub(crate) fn cells_of_widget(&self, id: WidgetId) -> Vec<crate::protocol::CellKey> {
        let mut cells = Vec::new();
        if self.cells.is_empty() {
            return cells;
        }
        let mut at = self.widget_lookup.get(&id).copied();
        while let Some(key) = at {
            at = self.around(key);
            if self.nodes[key].parent.is_none() {
                let cell = self.cells.iter().find(|c| c.root == key);
                cells.extend(cell.map(|c| c.cell));
            }
        }
        cells
    }

    /// The roots of the cells of `table`, in reading order.
    pub(crate) fn cell_roots(&self, table: WidgetId) -> Vec<LKey> {
        let of_table = |c: &&TreeCell| c.cell.table == table;
        let mut cells: Vec<_> = self.cells.iter().filter(of_table).collect();
        cells.sort_by(|a, b| {
            let ((ax, ay), (bx, by)) = (a.origin, b.origin);
            ay.total_cmp(&by).then(ax.total_cmp(&bx))
        });
        cells.into_iter().map(|c| c.root).collect()
    }

    /// The table cells whose content changed since it was last laid out or
    /// measured: nothing is computed, so a tree without cells pays nothing.
    pub(crate) fn changed_cells(&mut self) -> Vec<crate::protocol::CellKey> {
        if self.cells.is_empty() {
            return Vec::new();
        }
        // A font that came changes what is measured.
        self.refresh_fonts();
        if !self.layout_dirty {
            return Vec::new();
        }
        let changed = |c: &&TreeCell| {
            let root = self.nodes[c.root].taffy;
            self.taffy.dirty(root).unwrap_or(false)
        };
        self.cells.iter().filter(changed).map(|c| c.cell).collect()
    }

    /// Where cell `cell` is in its table's content (see [`TreeCell::origin`]).
    pub(crate) fn place_cell(&mut self, cell: crate::protocol::CellKey, origin: (f32, f32)) {
        if let Some(c) = self.cells.iter_mut().find(|c| c.cell == cell) {
            c.origin = origin;
        }
    }

    /// Lay cell `cell`'s content out at `size` from the next layout on.
    pub(crate) fn resize_cell(&mut self, cell: crate::protocol::CellKey, size: (f32, f32)) {
        if let Some(c) = self.cells.iter_mut().find(|c| c.cell == cell) {
            if c.size != size {
                c.size = size;
                self.layout_dirty = true;
            }
        }
    }

    /// Remove cell `cell`'s root and content.
    pub(crate) fn close_cell(&mut self, cell: crate::protocol::CellKey) -> Removed {
        let Some(index) = self.cells.iter().position(|c| c.cell == cell) else {
            return Removed::default();
        };
        let root = self.cells.remove(index).root;
        self.remove(root)
    }

    /// Whether the user may close `window` (`WindowControls::closable`).
    pub(crate) fn user_may_close(&self, window: WindowId) -> bool {
        self.windows
            .iter()
            .find(|w| w.id == window)
            .is_none_or(|w| w.closable)
    }

    /// Remove a window and its root (which should have no children left
    /// when the caller wants their teardown ordered first) and emit
    /// `CloseWindow`.
    pub(crate) fn close_window(&mut self, window: WindowId) -> Removed {
        let Some(index) = self.windows.iter().position(|w| w.id == window) else {
            return Removed::default();
        };
        let root = self.windows.remove(index).root;
        let removed = self.remove(root);
        self.mutations.push(Mutation::CloseWindow { window });
        removed
    }

    /// Queue a focus request for the end of the batch. One made again counts
    /// where it was made last.
    pub(crate) fn ask_focus(&mut self, target: FocusTarget) {
        self.ask_focus_at(target, None);
    }

    /// [`Self::ask_focus`]. `early`: the request was made before its target
    /// was there, and when: it goes before those made after it, though their
    /// targets were there first (a toolbar comes before its window's
    /// content).
    pub(crate) fn ask_focus_at(&mut self, target: FocusTarget, early: Option<u64>) {
        self.pending_focus.retain(|t| *t != target);
        self.early_focus.retain(|(t, _)| *t != target);
        let later = |t: &FocusTarget| {
            let mut all = self.early_focus.iter();
            early.is_some_and(|at| all.any(|(e, other)| e == t && *other > at))
        };
        let place = self.pending_focus.iter().position(later);
        let place = place.unwrap_or(self.pending_focus.len());
        self.pending_focus.insert(place, target);
        self.early_focus.extend(early.map(|at| (target, at)));
    }

    /// Relayout if needed, append focus requests, and drain the batch.
    /// Only settled frames leave: see [`settled_frames_only`].
    pub(crate) fn finish(&mut self) -> Vec<Mutation> {
        self.relayout_if_dirty();
        // Focus requests go last, after the frames that place their targets.
        let focus = std::mem::take(&mut self.pending_focus);
        self.early_focus.clear();
        let of = |target: &FocusTarget| match *target {
            FocusTarget::Widget(id) => {
                let key = self.widget_lookup.get(&id)?;
                Some((self.nodes.get(*key)?.window, false))
            }
            FocusTarget::ToolbarItem { window, .. } => {
                self.window(window).map(|w| (Some(w.id), true))
            }
        };
        let asked: Vec<_> = focus.iter().map(of).collect();
        for (target, at) in focus.iter().zip(&asked) {
            let Some((window, toolbar)) = at else {
                continue;
            };
            // A backend may focus widgets after its toolbar's fields,
            // whatever their order here: of the two kinds a window gets
            // only the one asked for last.
            let mut last = asked.iter().rev().flatten();
            if last.find(|(w, _)| w == window) != Some(&(*window, *toolbar)) {
                continue;
            }
            self.mutations.push(match *target {
                FocusTarget::Widget(id) => Mutation::Focus { id },
                FocusTarget::ToolbarItem { window, item } => {
                    Mutation::FocusToolbarItem { window, item }
                }
            });
        }
        self.focus_moves += self.mutations.iter().filter(|m| moves_focus(m)).count() as u64;
        self.pending_creates.clear();
        let caps = self.capabilities;
        let never_activated = self.never_activated;
        let mut mutations = std::mem::take(&mut self.mutations);
        settled_frames_only(&mut mutations);
        if !caps.slider_step {
            mutations.retain_mut(|m| self.keep_step(m));
        }
        if !caps.shape_gradients {
            mutations.retain_mut(|m| self.flatten_gradient(m));
        }
        for m in &mut mutations {
            self.resolve_menus(m);
        }
        if !caps.window_placement && !self.warned_placement {
            let placed = mutations.iter().any(|m| {
                matches!(m, Mutation::CreateWindow { placement, .. }
                    if !matches!(placement, crate::protocol::WindowPlacement::Auto
                        | crate::protocol::WindowPlacement::StatusItem { .. }))
            });
            if placed {
                self.warned_placement = true;
                #[cfg(test)]
                PLACEMENT_WARNINGS.with(|w| w.set(w.get() + 1));
                if cfg!(debug_assertions) {
                    eprintln!(
                        "aluminium: a window's placement needs `Capabilities::window_placement`, \
                         which this backend does not declare; the platform places the window"
                    );
                }
            }
        }
        mutations
            .into_iter()
            .filter_map(|m| lower_mutation(&caps, m))
            .filter_map(|m| match never_activated {
                true => without_activation(&caps, m),
                false => Some(m),
            })
            .collect()
    }

    /// Decide how each menu in `mutation` is drawn: `Native` or `Drawn`,
    /// never `Auto`, the same for a menu and its submenus. A menu's `Auto`
    /// takes the app's; the app's `Auto` is `Drawn` on Windows. `Drawn`
    /// needs `drawn_menus`, and becomes `Native` without it, with one
    /// warning.
    fn resolve_menus(&mut self, mutation: &mut Mutation) {
        if let Mutation::SetMenuBar { presentation, .. } = mutation {
            *presentation = self.resolve_presentation(*presentation);
        }
        match mutation {
            Mutation::SetMenuBar { menus, .. } => {
                for menu in menus.iter_mut().flatten() {
                    self.resolve_menu(menu);
                }
            }
            Mutation::ShowContextMenu { menu, .. } => self.resolve_menu(menu),
            Mutation::SetStatusItem {
                item: Some(crate::protocol::NativeStatusItem { menu: Some(m), .. }),
                ..
            } => self.resolve_menu(m),
            Mutation::SetToolbar {
                toolbar: Some(toolbar),
                ..
            } => toolbar.overflow = self.resolve_presentation(toolbar.overflow),
            _ => {}
        }
    }

    /// [`resolve_menus`](Self::resolve_menus) of one menu.
    pub(crate) fn resolve_menu(&mut self, menu: &mut crate::protocol::NativeMenu) {
        use crate::protocol::MenuPresentation as P;
        fn set(menu: &mut crate::protocol::NativeMenu, to: P) {
            menu.presentation = to;
            for entry in &mut menu.entries {
                if let crate::protocol::NativeMenuEntry::Submenu(sub) = entry {
                    set(sub, to);
                }
            }
        }
        let to = self.resolve_presentation(menu.presentation);
        set(menu, to);
    }

    fn resolve_presentation(
        &mut self,
        own: crate::protocol::MenuPresentation,
    ) -> crate::protocol::MenuPresentation {
        use crate::protocol::MenuPresentation as P;
        let windows = self.metrics.platform() == crate::theme::Platform::Windows;
        let app = self.menu_presentation.known();
        let wanted = match (own.known(), app) {
            (P::Auto, P::Auto) if windows => P::Drawn,
            (P::Auto, P::Auto) => P::Native,
            (P::Auto, app) => app,
            (own, _) => own,
        };
        match wanted {
            P::Drawn if self.capabilities.drawn_menus => return P::Drawn,
            P::Drawn => {}
            _ => return P::Native,
        }
        // Asked for by the app, not by the platform's default.
        let asked = own.known() == P::Drawn || app == P::Drawn;
        if asked && !self.warned_drawn_menus {
            self.warned_drawn_menus = true;
            if cfg!(debug_assertions) {
                eprintln!(
                    "aluminium: a drawn menu needs `Capabilities::drawn_menus`, which this \
                     backend does not declare; the menu is native"
                );
            }
        }
        P::Native
    }

    /// Without `slider_step`: take a slider's `Step` out of `mutation` and
    /// remember it. Whether anything of the mutation is left to send.
    fn keep_step(&mut self, mutation: &mut Mutation) -> bool {
        let apply = |at: &mut (f64, f64, f64), prop: &Prop| match prop {
            Prop::Range { min, max } => (at.0, at.1) = (*min, *max),
            Prop::Step(step) => at.2 = *step,
            _ => {}
        };
        match mutation {
            Mutation::Create {
                id,
                kind: WidgetKind::Slider,
                props,
                ..
            } => {
                let mut at = (0.0, 1.0, 0.0);
                props.iter().for_each(|p| apply(&mut at, p));
                props.retain(|p| !matches!(p, Prop::Step(_)));
                self.core_stepped.insert(*id, at);
            }
            Mutation::SetProp { id, prop } => {
                if let Some(at) = self.core_stepped.get_mut(id) {
                    apply(at, prop);
                    return !matches!(prop, Prop::Step(_));
                }
            }
            Mutation::Destroy { id } => {
                self.core_stepped.remove(id);
            }
            _ => {}
        }
        true
    }

    /// Without `shape_gradients`: a shape's `Gradient` in `mutation`
    /// becomes the `Fill` of its middle colour, and the app's own `Fill`
    /// comes back when the gradient goes. Whether anything of the mutation
    /// is left to send.
    fn flatten_gradient(&mut self, mutation: &mut Mutation) -> bool {
        let middle = |g: &Option<crate::protocol::LinearGradient>| {
            g.as_ref().and_then(|g| g.middle()).map(Into::into)
        };
        match mutation {
            Mutation::Create {
                id,
                kind: WidgetKind::Shape,
                props,
                ..
            } => {
                let (mut fill, mut gradient) = (None, None);
                for p in props.iter() {
                    match p {
                        Prop::Fill(f) => fill = *f,
                        Prop::Gradient(g) => gradient = middle(g),
                        _ => {}
                    }
                }
                props.retain(|p| !matches!(p, Prop::Gradient(_)));
                if gradient.is_some() {
                    props.retain(|p| !matches!(p, Prop::Fill(_)));
                    props.push(Prop::Fill(gradient));
                }
                self.core_filled.insert(*id, (fill, gradient.is_some()));
            }
            Mutation::SetProp { id, prop } => {
                if let Some((fill, covered)) = self.core_filled.get_mut(id) {
                    match prop {
                        Prop::Fill(f) => {
                            *fill = *f;
                            return !*covered;
                        }
                        Prop::Gradient(g) => {
                            let color = middle(g);
                            *covered = color.is_some();
                            *prop = Prop::Fill(color.or(*fill));
                        }
                        _ => {}
                    }
                }
            }
            Mutation::Destroy { id } => {
                self.core_filled.remove(id);
            }
            _ => {}
        }
        true
    }

    /// The value the app gets for `value` that an assistive client asked
    /// widget `id` for: within the widget's `AccessibilityRange`. `None`
    /// for no number, which the app never hears of.
    pub(crate) fn adjusted(&self, id: WidgetId, value: f64) -> Option<f64> {
        let node = self.widget_lookup.get(&id).map(|key| &self.nodes[*key]);
        let range = node.and_then(|n| {
            n.applied_props.iter().find_map(|p| match p {
                Prop::AccessibilityRange(range) => range.as_deref(),
                _ => None,
            })
        });
        match range {
            Some(range) => range.clamp(value),
            None => (!value.is_nan()).then_some(value),
        }
    }

    /// Whether widget `id` offers assistive technology `action` now.
    pub(crate) fn offers(&self, id: WidgetId, action: AccessibilityAction) -> bool {
        let node = self.widget_lookup.get(&id).map(|key| &self.nodes[*key]);
        node.is_some_and(|n| {
            let mut offers = false;
            for prop in &n.applied_props {
                match prop {
                    Prop::Enabled(false) => return false,
                    Prop::AccessibilityActions(actions) => offers = actions.offers(action),
                    _ => {}
                }
            }
            offers
        })
    }

    /// The value the app gets for `value` from widget `id`: on a step,
    /// where the backend cannot keep a slider to its steps. A value off its
    /// step puts the thumb on the step too, bound to a signal or not.
    pub(crate) fn stepped(&mut self, id: WidgetId, value: f64) -> f64 {
        let stepped = self.step_of(id, value);
        if stepped != value {
            self.mutations.push(Mutation::SetProp {
                id,
                prop: Prop::Value(stepped),
            });
        }
        stepped
    }

    fn step_of(&self, id: WidgetId, value: f64) -> f64 {
        match self.core_stepped.get(&id) {
            Some(&(min, max, step)) => crate::protocol::snap_to_step(value, min, max, step),
            None => value,
        }
    }

    /// The native widgets of every open window in document order, grouped
    /// by native parent (parents with no native children are left out).
    pub(crate) fn document_order(&self) -> Vec<(NativeParent, Vec<WidgetId>)> {
        fn walk(
            nodes: &SlotMap<LKey, Node>,
            key: LKey,
            index: &mut HashMap<NativeParent, usize>,
            out: &mut Vec<(NativeParent, Vec<WidgetId>)>,
        ) {
            let node = &nodes[key];
            if let (Some(id), Some(parent)) = (node.widget, node.native_parent) {
                let slot = *index.entry(parent).or_insert_with(|| {
                    out.push((parent, Vec::new()));
                    out.len() - 1
                });
                out[slot].1.push(id);
            }
            for &child in &node.children {
                walk(nodes, child, index, out);
            }
        }
        let mut out = Vec::new();
        let mut index = HashMap::new();
        for window in &self.windows {
            walk(&self.nodes, window.root, &mut index, &mut out);
        }
        out
    }
}

/// Give a transparent host its child's outer layout: everything that places
/// and sizes the child within its parent. The host's own inner layout (a
/// plain column) stays.
fn take_outer_layout(host: &mut taffy::Style, child: &taffy::Style) {
    host.position = child.position;
    host.inset = child.inset;
    host.size = child.size;
    host.min_size = child.min_size;
    host.max_size = child.max_size;
    host.aspect_ratio = child.aspect_ratio;
    host.margin = child.margin;
    host.align_self = child.align_self;
    host.justify_self = child.justify_self;
    host.flex_basis = child.flex_basis;
    host.flex_grow = child.flex_grow;
    host.flex_shrink = child.flex_shrink;
    host.grid_row = child.grid_row.clone();
    host.grid_column = child.grid_column.clone();
    if child.display == taffy::Display::None {
        host.display = taffy::Display::None;
    }
}

/// Make the child of a transparent host fill it exactly: its outer layout
/// now belongs to the host.
fn fill_host(child: &mut taffy::Style) {
    let defaults = taffy::Style::default();
    child.position = defaults.position;
    child.inset = defaults.inset;
    child.size = taffy::Size {
        width: taffy::Dimension::percent(1.0),
        height: taffy::Dimension::percent(1.0),
    };
    // The child keeps its minimum (the host has the same one): its
    // percentage size resolves against a host whose height is auto, which
    // CSS treats as no height at all, so without it a child with a minimum
    // height (a themed control's control height) would shrink to its
    // content inside a host that honours the minimum.
    child.max_size = defaults.max_size;
    child.aspect_ratio = None;
    child.margin = defaults.margin;
    child.align_self = None;
    child.justify_self = None;
    child.flex_basis = defaults.flex_basis;
    child.flex_grow = 0.0;
    child.flex_shrink = 1.0;
    child.grid_row = defaults.grid_row;
    child.grid_column = defaults.grid_column;
}

/// `prop` with any corner radii it sets fitted to `frame`
/// ([`CornerRadii::fitted`](crate::protocol::CornerRadii::fitted)): the one
/// place that does it, so a backend draws what it is given (one that clips
/// to a radius past half the box draws nothing). Other props, and any prop
/// before the first frame, are returned as they are.
pub(crate) fn fit_radii(prop: Prop, frame: Option<&crate::protocol::Rect>) -> Prop {
    let Some(frame) = frame else {
        return prop;
    };
    match prop {
        Prop::CornerRadius(r) => {
            let all = crate::protocol::CornerRadii::new(r, r, r, r);
            Prop::CornerRadius(all.fitted(frame.width, frame.height).top_left)
        }
        Prop::CornerRadii(r) => Prop::CornerRadii(r.fitted(frame.width, frame.height)),
        prop => prop,
    }
}

/// Keep each widget's last `SetFrame` of a batch, where it stands, and drop
/// its earlier ones: a batch laid out more than once (a pane laid out again
/// for the width it published, `UiCore::settle_widths`) sends a backend the
/// settled frames only. The last one comes after the widget's `Create` and
/// any move to another parent, as every one did.
fn settled_frames_only(mutations: &mut Vec<Mutation>) {
    let mut last: HashMap<WidgetId, usize> = HashMap::new();
    let mut frames = 0;
    for (i, m) in mutations.iter().enumerate() {
        if let Mutation::SetFrame { id, .. } = m {
            last.insert(*id, i);
            frames += 1;
        }
    }
    if frames == last.len() {
        return;
    }
    let mut i = 0;
    mutations.retain(|m| {
        let keep = match m {
            Mutation::SetFrame { id, .. } => last.get(id) == Some(&i),
            _ => true,
        };
        i += 1;
        keep
    });
}

/// Whether `mutation` can move the keyboard focus: widget and window
/// focus, toolbar focus, an alert, a file dialog, a context menu or a new
/// window. See [`Tree::focus_moves`].
pub(crate) fn moves_focus(mutation: &Mutation) -> bool {
    matches!(
        mutation,
        Mutation::Focus { .. }
            | Mutation::FocusWindow { .. }
            | Mutation::FocusToolbarItem { .. }
            | Mutation::ShowAlert { .. }
            | Mutation::ShowAppAlert { .. }
            | Mutation::ShowFileDialog { .. }
            | Mutation::ShowContextMenu { .. }
            | Mutation::CreateWindow { .. }
    )
}
