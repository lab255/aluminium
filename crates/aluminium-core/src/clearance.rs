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
//! others keep theirs. Whether the content overflows is asked of the
//! layout without the room too: each part knows how much taller its room
//! made it, and the scroll view keeps the sum.

use crate::layout::{through, unstack_grids, MeasureCtx, NodeMemo, MARGIN_EPSILON};
use crate::metrics::PlatformMetrics;
use crate::protocol::{AccessibilityRole, Prop, ScrollBars, TextMeasurer};
use crate::runtime::tree::store::{LKey, Node};
use crate::view::{ElementKind, ScrollClearance};
use slotmap::{SecondaryMap, SlotMap};
use std::collections::HashMap;
use taffy::{AlignItems, FlexDirection, LengthPercentageAuto, TaffyTree};

/// The most times one scroll view's room is looked at again after a
/// layout. A stretched control has it at once; one centred moves half as
/// far as its margin grows, so it takes a second; a grid that stacked for
/// it brings others to the edge.
const ROUNDS: usize = 6;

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
    /// How much taller its room made a part.
    taller: f32,
    /// A column of parts: where its content was when they got their room.
    column: Option<ColumnBox>,
    /// A scroll view whose content has its room.
    scroll: Option<ScrollRoom>,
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

/// How far a control reached under the thumb, and the room it was given
/// for it, in the round before.
#[derive(Clone, Copy)]
struct Lacked {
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
    /// Before a layout: take the room back from what changed since the
    /// last, or from all of it in a window of another width.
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
        let mut clearing = Clearing {
            clearance,
            changed: HashMap::new(),
            working: HashMap::new(),
        };
        let mut scrolls = Vec::new();
        tree.scrolls(root, &mut scrolls);
        for key in scrolls {
            let Some(room) = tree.clear(key).and_then(|c| c.scroll) else {
                continue;
            };
            if resized || clearance == 0.0 {
                tree.strip_scroll(key);
            } else if tree.dirty(key) {
                let mut changed = Changed::default();
                let mut shorter = 0.0;
                for &child in &tree.nodes[key].children {
                    shorter += tree.strip_changed(child, &mut changed);
                }
                if let Some(memo) = tree.memo.get_mut(key) {
                    memo.clear.scroll = Some(ScrollRoom {
                        taller: (room.taller - shorter).max(0.0),
                        ..room
                    });
                }
                clearing.changed.insert(key, changed);
            }
        }
        clearing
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
                let mut lacking = Vec::new();
                tree.lacking(part, tree.left_of(part, key), limit, &mut lacking);
                for (target, lacks) in lacking {
                    let lacks = lacks.min(self.clearance);
                    let given = match lacked.get(&target) {
                        None => lacks,
                        // It moved by less than its margin grew (centred):
                        // in that proportion.
                        Some(before) if lacks < before.lacks - MARGIN_EPSILON => {
                            let share = before.given / (before.lacks - lacks);
                            (lacks * share).min(2.0 * self.clearance)
                        }
                        // It does not move: too wide for its place.
                        Some(_) => continue,
                    };
                    lacked.insert(target, Lacked { lacks, given });
                    tree.add_room(target, given);
                    changed = true;
                }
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

    fn dirty(&self, key: LKey) -> bool {
        self.taffy.dirty(self.nodes[key].taffy).unwrap_or(true)
    }

    fn layout(&self, key: LKey) -> taffy::Layout {
        let node = self.nodes[key].taffy;
        *self.taffy.layout(node).expect("taffy layout")
    }

    /// The scroll views under `key`, outermost first.
    fn scrolls(&self, key: LKey, out: &mut Vec<LKey>) {
        let holds = |m: &NodeMemo| m.contains_scroll.is_some_and(|walk| walk.contains);
        if !self.memo.get(key).is_some_and(holds) {
            return;
        }
        let node = &self.nodes[key];
        if node.kind == ElementKind::Scroll {
            out.push(key);
        }
        for &child in &node.children {
            self.scrolls(child, out);
        }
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

    /// Strip the parts of `key` that changed since the last layout, and
    /// tell how much taller their room had made them.
    fn strip_changed(&mut self, key: LKey, out: &mut Changed) -> f32 {
        if !self.dirty(key) {
            return 0.0;
        }
        #[cfg(test)]
        CLEAR_VISITS.with(|n| n.set(n.get() + 1));
        let nodes = self.nodes;
        if !self.is_column(key) {
            out.parts.push(key);
            return self.strip(key);
        }
        let column = through(nodes, key);
        if self.clear(column).is_none_or(|c| c.column.is_none()) {
            // New, or no column before: all of it.
            self.parts(key, &mut out.parts);
            return self.strip(key);
        }
        out.columns.push(column);
        let children = nodes[column].children.iter();
        children.map(|&c| self.strip_changed(c, out)).sum()
    }

    /// Take back the room of everything in `key`, itself too. Tells how
    /// much taller it had made the parts in it.
    fn strip(&mut self, key: LKey) -> f32 {
        let (mut taller, mut any) = (0.0, false);
        self.strip_all(key, &mut taller, &mut any);
        if any {
            // Shapes the grids took for want of what the room took.
            unstack_grids(self.nodes, self.taffy, key);
        }
        taller
    }

    fn strip_all(&mut self, key: LKey, taller: &mut f32, any: &mut bool) {
        #[cfg(test)]
        CLEAR_VISITS.with(|n| n.set(n.get() + 1));
        if let Some(memo) = self.memo.get_mut(key) {
            let was = std::mem::take(&mut memo.clear);
            *taller += was.taller;
            if was.room > 0.0 {
                *any = true;
                self.widen_margin(key, -was.room);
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

    /// What in `key`, which starts at `x`, must keep clear of the thumb
    /// and reaches past `limit`, and by how much.
    fn lacking(&self, key: LKey, x: f32, limit: f32, out: &mut Vec<(LKey, f32)>) {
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
            if lacks > MARGIN_EPSILON {
                out.push((key, lacks));
            }
            return;
        }
        for &child in &node.children {
            self.lacking(child, x + self.layout(child).location.x, limit, out);
        }
    }
}
