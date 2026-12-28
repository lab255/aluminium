//! Room for an overlay scroll thumb (POL-2,
//! [`ScrollMetrics::clearance`](crate::metrics::ScrollMetrics::clearance)).
//!
//! While a scroll view's content overflows, the texts and controls in it
//! that reach under the thumb move out from under it, or get narrower;
//! what they lie on (backgrounds, a list's rows, a card round a field)
//! keeps its width and goes on under the thumb.
//!
//! What moves, and by how much, is read from the layout *without* the
//! room, so it depends on the content and the viewport only, never on the
//! layout before. To read that without laying a long page out twice for
//! each edit, the content is taken in *parts*: what is in the columns as
//! wide as the content, whose children do not see each other's widths. A
//! part that changed is laid out without its room and given it again; the
//! others keep theirs. That is done with the part *alone*, at the width its
//! column gave it, so the window itself is laid out once, as it is without
//! a thumb. Whether the content overflows is asked of
//! the layout without the room too: each part knows how much taller its
//! room made it, and the scroll view keeps the sum.
//!
//! A control with a width in percent that reaches under the thumb has it of
//! the space clear of the thumb: a margin would only push it on. So have
//! the others in its row, for two halves to stay equal. One whose own box is
//! clear keeps its width.

use crate::layout::{through, unstack_grids, MeasureCtx, NodeMemo, MARGIN_EPSILON};
use crate::metrics::PlatformMetrics;
use crate::protocol::{AccessibilityRole, Prop, ScrollBars, TextMeasurer};
use crate::runtime::tree::store::{LKey, Node};
use crate::view::{ElementKind, ScrollClearance};
use slotmap::{SecondaryMap, SlotMap};
use std::collections::HashMap;
use taffy::{AlignItems, CompactLength, Dimension, FlexDirection, LengthPercentageAuto, TaffyTree};

/// The most times one scroll view's room is looked at again after a
/// layout. A stretched control has it at once; one centred moves half as
/// far as its margin grows, so it takes a second; a grid that stacked for
/// it brings others to the edge.
pub(crate) const ROUNDS: usize = 6;

#[cfg(test)]
thread_local! {
    /// Nodes looked at for a thumb's room, on this thread.
    pub(crate) static CLEAR_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// What the layout keeps of a node for the thumb's room.
#[derive(Default)]
pub(crate) struct ClearMemo {
    /// Points added to the node's right margin.
    pub(crate) room: f32,
    /// The node's widths in percent, now of what the thumb leaves clear.
    percent: Option<Percents>,
    /// How much taller its room made a part.
    taller: f32,
    /// A column of parts: where its content was when they got their room.
    column: Option<ColumnBox>,
    /// A scroll view whose content has its room.
    scroll: Option<ScrollRoom>,
    /// A window's root: a scroll view in it has had some.
    thumbs: bool,
}

/// A node's width, and the least and most it may be: as its style has them,
/// and as they are while a part of what they are percentages of lies under
/// the thumb.
#[derive(Clone, Copy)]
struct Percents {
    own: [Dimension; 4],
    clear: [Dimension; 4],
}

impl Percents {
    fn of(style: &taffy::Style) -> [Dimension; 4] {
        [
            style.size.width,
            style.min_size.width,
            style.max_size.width,
            style.flex_basis,
        ]
    }

    fn set(style: &mut taffy::Style, to: [Dimension; 4]) {
        [
            style.size.width,
            style.min_size.width,
            style.max_size.width,
            style.flex_basis,
        ] = to;
    }
}

fn percent(d: Dimension) -> Option<f32> {
    let raw = d.into_raw();
    (raw.tag() == CompactLength::PERCENT_TAG).then(|| raw.value())
}

#[derive(Clone, Copy)]
struct ScrollRoom {
    /// The viewport's width.
    width: f32,
    /// At least the sum of the parts' `taller`: a part that went leaves
    /// its own in it, until the room is taken back and given afresh.
    taller: f32,
}

/// What decides where a column's children are, across.
#[derive(Clone, Copy, PartialEq)]
struct ColumnBox {
    x: f32,
    width: f32,
    left: f32,
    right: f32,
    align: Option<AlignItems>,
}

/// One layout's work on the thumb's room.
pub(crate) struct Clearing {
    clearance: f32,
    /// What changed in the scroll views whose content has its room.
    changed: HashMap<LKey, Changed>,
    working: HashMap<LKey, Working>,
}

/// What changed in a scroll view's content since the last layout.
#[derive(Default)]
struct Changed {
    /// Its changed parts, stripped of their room before the first layout.
    parts: Vec<LKey>,
    /// The columns round them.
    columns: Vec<LKey>,
}

/// A changed part that can be laid out alone.
#[derive(Clone, Copy)]
pub(crate) struct Alone {
    scroll: LKey,
    pub(crate) part: LKey,
    /// Where it starts in the scroll view.
    x: f32,
    /// The width its column has for it, where its style leaves it that.
    width: Option<f32>,
    /// The inside of its column.
    around: Inside,
}

impl Alone {
    /// The width its column leaves it now: less the room it has itself.
    pub(crate) fn width(&self, tree: &Tree<'_>) -> Option<f32> {
        let room = tree.clear(self.part).map_or(0.0, |c| c.room);
        self.width.map(|width| width - room)
    }

    /// How much room its column has for it.
    pub(crate) fn available(&self) -> f32 {
        self.around.width
    }
}

/// What [`Clearing::edits`] did, and what is left to do.
#[derive(Default)]
pub(crate) struct Edits {
    /// Parts it took the room back from: restyled.
    pub(crate) stripped: Vec<LKey>,
    /// Parts to lay out alone.
    pub(crate) alone: Vec<Alone>,
}

/// How far a control reached under the thumb, and the room it was given
/// for it, in the round before.
#[derive(Clone, Copy)]
pub(crate) struct Lacked {
    lacks: f32,
    given: f32,
}

enum Working {
    /// All its room was taken back, to look at the content without.
    Bare,
    /// Its parts were given room: whether that was enough.
    Given {
        parts: Vec<(LKey, f32)>,
        /// What each control still lacked in the round before.
        lacked: HashMap<LKey, Lacked>,
        rounds: usize,
    },
    Done,
}

/// The tree a layout works on.
pub(crate) struct Tree<'a> {
    pub nodes: &'a SlotMap<LKey, Node>,
    pub taffy: &'a mut TaffyTree<MeasureCtx>,
    pub memo: &'a mut SecondaryMap<LKey, NodeMemo>,
}

impl Clearing {
    /// Before a layout: in a window of another width, or without a thumb,
    /// take all the room back.
    pub(crate) fn start(
        tree: &mut Tree<'_>,
        root: LKey,
        resized: bool,
        measurer: &dyn TextMeasurer,
        metrics: &dyn PlatformMetrics,
    ) -> Self {
        let scroll = metrics.scroll_metrics();
        // A bar with a gutter of its own is over nothing.
        let own = scroll.reserved() > 0.0 || measurer.scrollbar_inset_for(ScrollBars::Auto) > 0.0;
        let asked = scroll.clearance;
        let clearance = if own || !asked.is_finite() {
            0.0
        } else {
            asked.max(0.0)
        };
        if (resized || clearance == 0.0) && tree.clear(root).is_some_and(|c| c.thumbs) {
            let mut scrolls = Vec::new();
            tree.scrolls(root, &mut scrolls);
            for key in scrolls {
                if tree.clear(key).is_some_and(|c| c.scroll.is_some()) {
                    tree.strip_scroll(key);
                }
            }
        }
        Clearing {
            clearance,
            changed: HashMap::new(),
            working: HashMap::new(),
        }
    }

    /// Before a layout: take the room back from what changed since the
    /// last, which is what `dirty` names, each after what holds it.
    pub(crate) fn edits(&mut self, tree: &mut Tree<'_>, root: LKey, dirty: &[LKey]) -> Edits {
        let mut edits = Edits::default();
        if self.clearance == 0.0 || !tree.clear(root).is_some_and(|c| c.thumbs) {
            return edits;
        }
        let mut below: Below = HashMap::new();
        for &key in dirty {
            if let Some(parent) = tree.nodes[key].parent {
                below.entry(parent).or_default().push(key);
            }
        }
        let mut scrolls = Vec::new();
        tree.scrolls(root, &mut scrolls);
        for key in scrolls {
            let Some(room) = tree.clear(key).and_then(|c| c.scroll) else {
                continue;
            };
            let Some(children) = below.get(&key) else {
                continue;
            };
            let mut changed = Changed::default();
            let mut shorter = 0.0;
            for &child in children {
                shorter += tree.strip_changed(child, &below, &mut changed, &mut edits.stripped);
            }
            if let Some(memo) = tree.memo.get_mut(key) {
                memo.clear.scroll = Some(ScrollRoom {
                    taller: (room.taller - shorter).max(0.0),
                    ..room
                });
            }
            let alone = changed.parts.iter().filter_map(|&p| tree.alone(p, key));
            edits.alone.extend(alone);
            self.changed.insert(key, changed);
        }
        edits
    }

    /// One look at a part laid out alone: give it the room it lacks, or
    /// more of it. Whether it has to be laid out again.
    pub(crate) fn look(
        &self,
        tree: &mut Tree<'_>,
        alone: &Alone,
        given: &mut HashMap<LKey, Lacked>,
    ) -> bool {
        let Some(room) = tree.clear(alone.scroll).and_then(|c| c.scroll) else {
            return false;
        };
        let limit = room.width - self.clearance;
        self.give(tree, alone.part, alone.x, Some(alone.around), limit, given)
    }

    /// `alone` has its room; it was `bare` high without.
    pub(crate) fn settled(&mut self, tree: &mut Tree<'_>, alone: &Alone, bare: f32) {
        let part = alone.part;
        let taller = (tree.layout(part).size.height - bare).max(0.0);
        if taller > 0.0 {
            if let Some(memo) = tree.memo.entry(part).map(|e| e.or_default()) {
                memo.clear.taller = taller;
            }
        }
        let room = tree.memo.get_mut(alone.scroll);
        if let Some(room) = room.and_then(|m| m.clear.scroll.as_mut()) {
            room.taller += taller;
        }
        if let Some(changed) = self.changed.get_mut(&alone.scroll) {
            changed.parts.retain(|p| *p != part);
        }
    }

    /// After a layout: give what needs it its room, or more of it. Whether
    /// anything changed, so that the tree has to be laid out again.
    pub(crate) fn round(&mut self, tree: &mut Tree<'_>, root: LKey) -> bool {
        if self.clearance == 0.0 {
            return false;
        }
        let mut scrolls = Vec::new();
        tree.scrolls(root, &mut scrolls);
        let mut changed = false;
        if let Some(memo) = tree.memo.entry(root).map(|e| e.or_default()) {
            memo.clear.thumbs |= !scrolls.is_empty();
        }
        for key in scrolls {
            // One in another waits for that one's room, which may make it
            // narrower.
            let mut around =
                std::iter::successors(tree.nodes[key].parent, |&p| tree.nodes[p].parent);
            let waits = around.any(|p| {
                tree.nodes[p].kind == ElementKind::Scroll
                    && !matches!(self.working.get(&p), Some(Working::Done))
            });
            if waits {
                continue;
            }
            let own = tree.nodes[key].style.semantics();
            let covered = own.is_some_and(|s| s.scroll_clearance == ScrollClearance::Overlay);
            changed |= self.scroll(tree, key, covered);
        }
        changed
    }

    fn scroll(&mut self, tree: &mut Tree<'_>, key: LKey, covered: bool) -> bool {
        let before = self.working.remove(&key);
        if let Some(Working::Done) = before {
            self.working.insert(key, Working::Done);
            return false;
        }
        let layout = tree.layout(key);
        let (width, height) = (layout.size.width, layout.size.height);
        let limit = width - self.clearance;
        if let Some(Working::Given {
            parts,
            lacked,
            rounds,
        }) = before
        {
            return self.again(tree, key, limit, parts, lacked, rounds);
        }
        let bare = matches!(before, Some(Working::Bare));
        let room = tree.clear(key).and_then(|c| c.scroll);
        let taller = room.map_or(0.0, |room| room.taller);
        let overflows = !covered && layout.content_size.height - taller > height + MARGIN_EPSILON;
        let changed = self.changed.remove(&key).unwrap_or_default();
        let parts = match room {
            Some(room)
                if !overflows || room.width != width || tree.moved(key, &changed.columns) =>
            {
                // The content may fit now, or lies elsewhere: look at it
                // without the room.
                tree.strip_scroll(key);
                self.working.insert(key, Working::Bare);
                return true;
            }
            Some(_) => changed.parts,
            None if overflows => {
                // Scroll views in it may have room in them for their own.
                if !bare && tree.strip_scroll(key) {
                    self.working.insert(key, Working::Bare);
                    return true;
                }
                let mut parts = Vec::new();
                for &child in &tree.nodes[key].children {
                    tree.parts(child, &mut parts);
                }
                parts
            }
            None => {
                self.working.insert(key, Working::Done);
                return false;
            }
        };
        if let Some(memo) = tree.memo.entry(key).map(|e| e.or_default()) {
            memo.clear.scroll = Some(ScrollRoom { width, taller });
        }
        tree.remember_columns(key, &parts);
        let height_of = |part: LKey| (part, tree.layout(part).size.height);
        let parts = parts.into_iter().map(height_of).collect();
        self.again(tree, key, limit, parts, HashMap::new(), 0)
    }

    /// Give the controls of `parts` what they lack still.
    fn again(
        &mut self,
        tree: &mut Tree<'_>,
        key: LKey,
        limit: f32,
        parts: Vec<(LKey, f32)>,
        mut lacked: HashMap<LKey, Lacked>,
        rounds: usize,
    ) -> bool {
        let mut changed = false;
        if rounds < ROUNDS {
            for &(part, _) in &parts {
                let x = tree.left_of(part, key);
                let from = x - tree.layout(part).location.x;
                let around = tree.nodes[part].parent.map(|p| tree.inside(p, from));
                changed |= self.give(tree, part, x, around, limit, &mut lacked);
            }
        }
        if changed {
            let given = Working::Given {
                parts,
                lacked,
                rounds: rounds + 1,
            };
            self.working.insert(key, given);
            return true;
        }
        let mut taller = 0.0;
        for (part, before) in parts {
            let by = (tree.layout(part).size.height - before).max(0.0);
            taller += by;
            if by > 0.0 {
                if let Some(memo) = tree.memo.entry(part).map(|e| e.or_default()) {
                    memo.clear.taller = by;
                }
            }
        }
        if let Some(room) = tree.memo.get_mut(key).and_then(|m| m.clear.scroll.as_mut()) {
            room.taller += taller;
        }
        self.working.insert(key, Working::Done);
        false
    }

    /// Give the controls of `part`, which starts at `x` in `around`, what
    /// they lack still.
    fn give(
        &self,
        tree: &mut Tree<'_>,
        part: LKey,
        x: f32,
        around: Option<Inside>,
        limit: f32,
        given: &mut HashMap<LKey, Lacked>,
    ) -> bool {
        let mut lacking = Lacking::default();
        tree.lacking(part, x, around.map(Basis::of), limit, &mut lacking);
        // What is a share of the thumb's space gets its share of what is
        // clear first: it may lack nothing then.
        for &(target, share) in &lacking.percent {
            tree.scale(target, share);
        }
        let mut changed = !lacking.percent.is_empty();
        if changed {
            return changed;
        }
        for (target, lacks) in lacking.points {
            let lacks = lacks.min(self.clearance);
            let more = match given.get(&target) {
                None => lacks,
                // It moved by less than its margin grew (centred): in that
                // proportion.
                Some(before) if lacks < before.lacks - MARGIN_EPSILON => {
                    let share = before.given / (before.lacks - lacks);
                    (lacks * share).min(2.0 * self.clearance)
                }
                // It does not move: too wide for its place.
                Some(_) => continue,
            };
            given.insert(target, Lacked { lacks, given: more });
            tree.add_room(target, more);
            changed = true;
        }
        changed
    }
}

/// The changed nodes of each changed node, in order.
type Below = HashMap<LKey, Vec<LKey>>;

/// What in a part reaches under the thumb.
#[derive(Default)]
struct Lacking {
    /// By how much.
    points: Vec<(LKey, f32)>,
    /// What has a width in percent, and how much of what it is one of is
    /// clear.
    percent: Vec<(LKey, f32)>,
}

/// Whether a scroll thumb must not cover `node` itself: the user reads or
/// operates it. Pictures, fills, dividers and a list's rows it may; what is
/// in them counts by itself.
fn keeps_clear(node: &Node) -> bool {
    match node.kind {
        ElementKind::Column
        | ElementKind::Row
        | ElementKind::Spacer
        | ElementKind::Scroll
        | ElementKind::SplitView
        | ElementKind::Shape
        | ElementKind::Image
        | ElementKind::Divider => false,
        ElementKind::Surface => {
            let has = |prop: Prop| node.applied_props.contains(&prop);
            let row = has(Prop::AccessibilityRole(AccessibilityRole::List))
                || has(Prop::AccessibilityRole(AccessibilityRole::ListItem));
            !row && (node.style.control_kind.is_some()
                || node.explicit_focusable == Some(true)
                || has(Prop::Focusable(true)))
        }
        _ => true,
    }
}

impl Tree<'_> {
    fn clear(&self, key: LKey) -> Option<&ClearMemo> {
        self.memo.get(key).map(|m| &m.clear)
    }

    pub(crate) fn layout(&self, key: LKey) -> taffy::Layout {
        let node = self.nodes[key].taffy;
        *self.taffy.layout(node).expect("taffy layout")
    }

    /// The scroll views under `key`, outermost first. Goes only where there
    /// are some, and past nothing on the way.
    fn scrolls(&self, key: LKey, out: &mut Vec<LKey>) {
        #[cfg(test)]
        CLEAR_VISITS.with(|n| n.set(n.get() + 1));
        // Something hidden is not walked by each layout, and may name what
        // is gone.
        let (Some(node), Some(memo)) = (self.nodes.get(key), self.memo.get(key)) else {
            return;
        };
        if node.kind == ElementKind::Scroll {
            out.push(key);
        }
        for &child in &memo.with_scroll {
            self.scrolls(child, out);
        }
    }

    /// `part` of scroll view `scroll` as it can be laid out alone, `None`
    /// where its size takes more than its column's width: what is beside it
    /// or the column's height has a say, or a scroll view in it has room of
    /// its own to find.
    fn alone(&self, part: LKey, scroll: LKey) -> Option<Alone> {
        let memo = self.memo.get(part)?;
        if self.nodes[part].kind == ElementKind::Scroll || !memo.with_scroll.is_empty() {
            return None;
        }
        let column = self.clear(self.nodes[part].parent?)?.column?;
        let style = self.taffy.style(self.nodes[part].taffy).ok()?;
        let fixed = |d: Dimension| percent(d).is_none();
        let plain = style.display != taffy::Display::None
            && style.position == taffy::Position::Relative
            && style.box_sizing == taffy::BoxSizing::BorderBox
            && style.flex_grow == 0.0
            && style.flex_basis == Dimension::auto()
            && style.aspect_ratio.is_none()
            && fixed(style.size.height)
            && fixed(style.min_size.height)
            && fixed(style.max_size.height);
        if !plain {
            return None;
        }
        let points = |l: LengthPercentageAuto| l.resolve_to_option(0.0, |_, _| 0.0);
        let (left, right) = (points(style.margin.left)?, points(style.margin.right)?);
        let inner = column.width - column.left - column.right;
        let from = column.x + column.left;
        let width = match style.align_self.or(column.align) {
            None | Some(AlignItems::STRETCH) if style.size.width == Dimension::auto() => {
                Some(inner - left - right)
            }
            // At the start, as wide as its style says.
            None | Some(AlignItems::STRETCH | AlignItems::FLEX_START)
                if style.size.width != Dimension::auto() =>
            {
                None
            }
            _ => return None,
        };
        (inner > 0.0 && width.is_none_or(|w| w > 0.0)).then_some(Alone {
            scroll,
            part,
            x: from + left,
            width,
            around: Inside {
                x: from,
                width: inner,
            },
        })
    }

    /// Whether `key`, in a column whose children do not see each other's
    /// widths, is one more: a column as wide as what it is in.
    fn is_column(&self, key: LKey) -> bool {
        let node = &self.nodes[through(self.nodes, key)];
        if node.children.is_empty()
            || !matches!(node.kind, ElementKind::Column | ElementKind::Surface)
            || keeps_clear(node)
            || node.style.absolute.is_some()
        {
            return false;
        }
        let (Ok(own), Ok(outer)) = (
            self.taffy.style(node.taffy),
            self.taffy.style(self.nodes[key].taffy),
        ) else {
            return false;
        };
        let parent = self.nodes[key].parent.map(|p| self.nodes[p].taffy);
        let parent = parent.and_then(|p| self.taffy.style(p).ok());
        let align = outer
            .align_self
            .or_else(|| parent.and_then(|p| p.align_items));
        let stretched = matches!(align, None | Some(AlignItems::STRETCH))
            && outer.size.width == taffy::Dimension::auto();
        let whole = outer.size.width == taffy::Dimension::percent(1.0);
        own.display == taffy::Display::Flex
            && own.flex_direction == FlexDirection::Column
            && own.flex_wrap == taffy::FlexWrap::NoWrap
            && (stretched || whole)
    }

    /// The parts of `key`, a child of a column of parts.
    fn parts(&self, key: LKey, out: &mut Vec<LKey>) {
        #[cfg(test)]
        CLEAR_VISITS.with(|n| n.set(n.get() + 1));
        if self.is_column(key) {
            for &child in &self.nodes[through(self.nodes, key)].children {
                self.parts(child, out);
            }
        } else {
            out.push(key);
        }
    }

    /// Strip the parts of `key`, which changed since the last layout as
    /// what `below` names in it did, and tell how much taller their room
    /// had made them.
    fn strip_changed(
        &mut self,
        key: LKey,
        below: &Below,
        out: &mut Changed,
        stripped: &mut Vec<LKey>,
    ) -> f32 {
        #[cfg(test)]
        CLEAR_VISITS.with(|n| n.set(n.get() + 1));
        let nodes = self.nodes;
        if !self.is_column(key) {
            out.parts.push(key);
            return self.strip(key, stripped);
        }
        let column = through(nodes, key);
        if self.clear(column).is_none_or(|c| c.column.is_none()) {
            // New, or no column before: all of it.
            self.parts(key, &mut out.parts);
            return self.strip(key, stripped);
        }
        out.columns.push(column);
        let children = below.get(&column).into_iter().flatten();
        children
            .map(|&c| self.strip_changed(c, below, out, stripped))
            .sum()
    }

    /// Take back the room of everything in `key`, itself too, and add it to
    /// `stripped` if there was any. Tells how much taller it had made the
    /// parts in it.
    fn strip(&mut self, key: LKey, stripped: &mut Vec<LKey>) -> f32 {
        let (mut taller, mut any) = (0.0, false);
        self.strip_all(key, &mut taller, &mut any);
        if any {
            // Shapes the grids took for want of what the room took.
            unstack_grids(self.nodes, self.taffy, key);
            stripped.push(key);
        }
        taller
    }

    fn strip_all(&mut self, key: LKey, taller: &mut f32, any: &mut bool) {
        #[cfg(test)]
        CLEAR_VISITS.with(|n| n.set(n.get() + 1));
        if let Some(memo) = self.memo.get_mut(key) {
            let thumbs = memo.clear.thumbs;
            let was = std::mem::take(&mut memo.clear);
            memo.clear.thumbs = thumbs;
            *taller += was.taller;
            if was.room > 0.0 {
                *any = true;
                self.widen_margin(key, -was.room);
            }
            if let Some(was) = was.percent {
                *any = true;
                self.unscale(key, was);
            }
        }
        for &child in &self.nodes[key].children {
            self.strip_all(child, taller, any);
        }
    }

    /// Take back the room of all of scroll view `key`'s content. Whether
    /// there was any.
    fn strip_scroll(&mut self, key: LKey) -> bool {
        let (mut taller, mut any) = (0.0, false);
        for &child in &self.nodes[key].children {
            self.strip_all(child, &mut taller, &mut any);
        }
        if any {
            unstack_grids(self.nodes, self.taffy, key);
        }
        if let Some(memo) = self.memo.get_mut(key) {
            memo.clear.scroll = None;
            memo.clear.column = None;
        }
        any
    }

    fn widen_margin(&mut self, key: LKey, by: f32) {
        let node = self.nodes[key].taffy;
        let mut style = self.taffy.style(node).expect("taffy style").clone();
        let right = style.margin.right.resolve_to_option(0.0, |_, _| 0.0);
        style.margin.right = LengthPercentageAuto::length(right.unwrap_or(0.0) + by);
        self.taffy.set_style(node, style).expect("taffy set_style");
    }

    fn add_room(&mut self, key: LKey, room: f32) {
        self.widen_margin(key, room);
        if let Some(memo) = self.memo.entry(key).map(|e| e.or_default()) {
            memo.clear.room += room;
        }
    }

    /// Have `key`'s widths in percent be ones of the `share` that is clear
    /// of what they are percentages of.
    fn scale(&mut self, key: LKey, share: f32) {
        let node = self.nodes[key].taffy;
        let mut style = self.taffy.style(node).expect("taffy style").clone();
        let own = Percents::of(&style);
        let clear = own.map(|d| percent(d).map_or(d, |p| Dimension::percent(p * share)));
        Percents::set(&mut style, clear);
        self.taffy.set_style(node, style).expect("taffy set_style");
        if let Some(memo) = self.memo.entry(key).map(|e| e.or_default()) {
            memo.clear.percent = Some(Percents { own, clear });
        }
    }

    fn unscale(&mut self, key: LKey, was: Percents) {
        let node = self.nodes[key].taffy;
        let mut style = self.taffy.style(node).expect("taffy style").clone();
        // One the app has set since is the app's.
        let mut now = Percents::of(&style);
        for ((now, clear), own) in now.iter_mut().zip(was.clear).zip(was.own) {
            if *now == clear {
                *now = own;
            }
        }
        Percents::set(&mut style, now);
        self.taffy.set_style(node, style).expect("taffy set_style");
    }

    /// Whether one of `key`'s widths is in percent.
    fn in_percent(&self, key: LKey) -> bool {
        let style = self.taffy.style(self.nodes[key].taffy);
        style.is_ok_and(|s| Percents::of(s).into_iter().any(|d| percent(d).is_some()))
    }

    /// How much of `basis`, which `key`'s widths are percentages of, is
    /// clear of the thumb, where `key` reaches under it or stands in a row
    /// with one like it that does.
    fn clear_share(&self, key: LKey, basis: Option<Basis>, lacks: f32, limit: f32) -> Option<f32> {
        let basis = basis.filter(|basis| lacks > MARGIN_EPSILON || basis.together)?;
        if self.clear(key).is_some_and(|c| c.percent.is_some()) || !self.in_percent(key) {
            return None;
        }
        let Inside { x, width } = basis.of;
        let under = x + width - limit;
        (under > MARGIN_EPSILON && width > under).then_some((width - under) / width)
    }

    /// What the widths in percent of each of `key`'s children are
    /// percentages of, in order: `inside`, or, in a grid, the columns of the
    /// child's cell.
    fn bases(&self, key: LKey, x: f32, inside: Inside, limit: f32) -> Vec<Basis> {
        let node = &self.nodes[key];
        let whole = Basis::of(inside);
        let Ok(style) = self.taffy.style(node.taffy) else {
            return vec![whole; node.children.len()];
        };
        if style.display == taffy::Display::Grid {
            let taffy::DetailedLayoutInfo::Grid(grid) = self.taffy.detailed_layout_info(node.taffy)
            else {
                return vec![whole; node.children.len()];
            };
            // Where each column starts and ends: a gap lies before each of
            // them, and one after the last.
            let mut at = inside.x;
            let columns: Vec<(f32, f32)> =
                std::iter::zip(&grid.columns.gutters, &grid.columns.sizes)
                    .map(|(gap, size)| {
                        let from = at + gap;
                        at = from + size;
                        (from, at)
                    })
                    .collect();
            let mut cells = grid.items.iter();
            let in_cell = |&child: &LKey| {
                let style = self.taffy.style(self.nodes[child].taffy).ok()?;
                if style.display == taffy::Display::None
                    || style.position == taffy::Position::Absolute
                {
                    return None;
                }
                // Lines count from 1.
                let cell = cells.next()?;
                let from = columns
                    .get(usize::from(cell.column_start).checked_sub(1)?)?
                    .0;
                let to = columns.get(usize::from(cell.column_end).checked_sub(2)?)?.1;
                Some(Basis::of(Inside {
                    x: from,
                    width: to - from,
                }))
            };
            let bases = node.children.iter().map(in_cell);
            return bases.map(|basis| basis.unwrap_or(whole)).collect();
        }
        let row = matches!(
            style.flex_direction,
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let together = row
            && node.children.iter().any(|&child| {
                let layout = self.layout(child);
                x + layout.location.x + layout.size.width - limit > MARGIN_EPSILON
                    && self.in_percent(child)
                    && keeps_clear(&self.nodes[through(self.nodes, child)])
            });
        vec![Basis { together, ..whole }; node.children.len()]
    }

    /// The inside of `key`, which starts at `x`.
    fn inside(&self, key: LKey, x: f32) -> Inside {
        let layout = self.layout(key);
        let (left, right) = (
            layout.padding.left + layout.border.left,
            layout.padding.right + layout.border.right,
        );
        Inside {
            x: x + left,
            width: layout.size.width - left - right,
        }
    }

    /// Where `key` starts in scroll view `scroll`.
    fn left_of(&self, key: LKey, scroll: LKey) -> f32 {
        let mut at = Some(key).filter(|key| *key != scroll);
        let mut x = 0.0;
        while let Some(key) = at {
            x += self.layout(key).location.x;
            at = self.nodes[key].parent.filter(|parent| *parent != scroll);
        }
        x
    }

    fn column_box(&self, key: LKey, scroll: LKey) -> ColumnBox {
        let layout = self.layout(key);
        let style = self.taffy.style(self.nodes[key].taffy);
        ColumnBox {
            x: self.left_of(key, scroll),
            width: layout.size.width,
            left: layout.padding.left + layout.border.left,
            right: layout.padding.right + layout.border.right,
            align: style.ok().and_then(|s| s.align_items),
        }
    }

    /// Whether one of the changed `columns` of scroll view `key`, or its
    /// own content box, puts its children elsewhere than when they got
    /// their room.
    fn moved(&self, key: LKey, columns: &[LKey]) -> bool {
        let was = |column| self.clear(column).and_then(|c| c.column);
        let mut all = columns.iter().copied().chain([key]);
        all.any(|column| was(column) != Some(self.column_box(column, key)))
    }

    fn remember_columns(&mut self, scroll: LKey, parts: &[LKey]) {
        let nodes = self.nodes;
        let mut known = std::collections::HashSet::new();
        for &part in parts {
            let mut at = nodes[part].parent;
            while let Some(key) = at.filter(|key| known.insert(*key)) {
                let now = self.column_box(key, scroll);
                if let Some(memo) = self.memo.entry(key).map(|e| e.or_default()) {
                    memo.clear.column = Some(now);
                }
                at = nodes[key].parent.filter(|_| key != scroll);
            }
        }
        if known.insert(scroll) {
            let now = self.column_box(scroll, scroll);
            if let Some(memo) = self.memo.entry(scroll).map(|e| e.or_default()) {
                memo.clear.column = Some(now);
            }
        }
    }

    /// What in `key`, which starts at `x`, must keep clear of the thumb and
    /// reaches past `limit`, and by how much; and what of it has a width in
    /// percent, `basis` being what `key`'s own is one of.
    fn lacking(&self, key: LKey, x: f32, basis: Option<Basis>, limit: f32, out: &mut Lacking) {
        #[cfg(test)]
        CLEAR_VISITS.with(|n| n.set(n.get() + 1));
        let hidden = |s: &taffy::Style| s.display == taffy::Display::None;
        if self.taffy.style(self.nodes[key].taffy).is_ok_and(hidden) {
            return;
        }
        let layout = self.layout(key);
        let inner = through(self.nodes, key);
        let node = &self.nodes[inner];
        // One that overflows has a thumb of its own at its edge.
        let thumb = node.kind == ElementKind::Scroll
            && layout.content_size.height > layout.size.height + MARGIN_EPSILON;
        if thumb || keeps_clear(node) {
            let lacks = x + layout.size.width - limit;
            if let Some(share) = self.clear_share(key, basis, lacks, limit) {
                out.percent.push((key, share));
            }
            if lacks > MARGIN_EPSILON {
                out.points.push((key, lacks));
            }
            return;
        }
        let inside = self.inside(inner, x);
        let bases = self.bases(inner, x, inside, limit);
        for (&child, basis) in node.children.iter().zip(bases) {
            let at = x + self.layout(child).location.x;
            self.lacking(child, at, Some(basis), limit, out);
        }
    }
}

/// The inside of a node, in its scroll view.
#[derive(Clone, Copy)]
pub(crate) struct Inside {
    x: f32,
    width: f32,
}

/// What a width in percent is one of.
#[derive(Clone, Copy)]
struct Basis {
    of: Inside,
    /// Another in the same row, with a width in percent too, reaches under
    /// the thumb.
    together: bool,
}

impl Basis {
    fn of(of: Inside) -> Self {
        let together = false;
        Basis { of, together }
    }
}
