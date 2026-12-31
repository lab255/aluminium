//! The layout pass: compute taffy layout and emit changed frames.

use super::snapping::{self, Box2};
use super::store::{LKey, Node, TextPolicy, Tree};
use crate::clearance::{self, Clearing};
use crate::layout::{self, MeasureCtx};
use crate::metrics::PlatformMetrics;
use crate::protocol::{Mutation, Prop, Rect, Size, TextMeasurer, Truncation, WidgetId, WidgetKind};
use crate::view::ElementKind;
use slotmap::{SecondaryMap, SlotMap};
use std::collections::{HashMap, HashSet};

/// `layout::measure` plus the label text policies the runtime tracks
/// (`LineLimit`, `Truncation`).
pub(crate) fn measure_with_policy(
    known: taffy::Size<Option<f32>>,
    available: taffy::Size<taffy::AvailableSpace>,
    ctx: Option<&MeasureCtx>,
    policy: Option<&TextPolicy>,
    measurer: &dyn TextMeasurer,
    metrics: &dyn PlatformMetrics,
) -> taffy::Size<f32> {
    let mut size = layout::measure(known, available, ctx, measurer, metrics);
    let (Some(ctx), Some(policy)) = (ctx, policy) else {
        return size;
    };
    if ctx.kind != WidgetKind::Label {
        return size;
    }
    if policy.line_limit > 0 && known.height.is_none() {
        let line = measurer.measure("", &ctx.text_style, None).height;
        let insets = layout::chrome(ctx, metrics).height;
        size.height = size.height.min(policy.line_limit as f32 * line + insets);
    }
    // A truncating single-line label can shrink to nothing: the backend
    // cuts it with an ellipsis instead of overflowing. So its min-content
    // width is its chrome, and given a definite width it takes no more
    // (a grid item's automatic minimum is measured that way, at its
    // track's width).
    if policy.truncation != Truncation::None && !ctx.wrap && known.width.is_none() {
        let chrome = layout::chrome(ctx, metrics).width;
        match available.width {
            taffy::AvailableSpace::MinContent => size.width = chrome,
            taffy::AvailableSpace::Definite(w) => size.width = size.width.min(w.max(chrome)),
            taffy::AvailableSpace::MaxContent => {}
        }
    }
    size
}

impl Tree {
    /// Lay out every window if anything changed, emitting the frames,
    /// scroll content sizes and visibility changes that result.
    pub(crate) fn relayout_if_dirty(&mut self) {
        self.refresh_fonts();
        if !self.layout_dirty {
            return;
        }
        let Tree {
            taffy,
            nodes,
            windows,
            cells,
            mutations,
            measurer,
            metrics,
            frames,
            frame_observers,
            scroll_content,
            layout_dirty,
            layouts,
            hidden_applied,
            pending_creates,
            text_policies,
            layout_memo,
            ..
        } = self;
        *layout_dirty = false;
        *layouts += 1;
        let measurer = measurer.clone();
        let metrics = metrics.clone();

        // Each window's root at the window's size, then each table cell's
        // root (W6-C) at the cell's content box, in its window's scale.
        let scales: std::collections::HashMap<crate::protocol::WindowId, f32> =
            windows.iter().map(|w| (w.id, w.scale)).collect();
        let roots = windows
            .iter_mut()
            .map(|w| (w.root, w.size, w.scale, &mut w.last_layout_size))
            .chain(cells.iter_mut().map(|c| {
                let scale = scales.get(&c.window).copied().unwrap_or(1.0);
                (c.root, c.size, scale, &mut c.last_layout_size)
            }));
        for (root, (w, h), scale, last_layout_size) in roots {
            let root_taffy = nodes[root].taffy;

            // Pin the root to the window's content size (skipped when unchanged:
            // `set_style` would needlessly invalidate the root's taffy cache).
            let resized = last_layout_size.is_some_and(|(before, _)| before != w);
            if *last_layout_size != Some((w, h)) {
                if resized {
                    layout::unstack_grids(nodes, taffy, root);
                }
                *last_layout_size = Some((w, h));
                // Everything but the size is the root's own style (a `Row`
                // root stays a row).
                let mut root_style = taffy.style(root_taffy).expect("taffy style").clone();
                root_style.size = taffy::Size {
                    width: taffy::prelude::length(w),
                    height: taffy::prelude::length(h),
                };
                taffy
                    .set_style(root_taffy, root_style)
                    .expect("taffy set_style");
            }

            // Flexbox's implicit `min-height: min-content` would keep any
            // ancestor stack of a Scroll from shrinking, so scrolling would
            // never activate for nested viewports. Relax auto min-heights to 0
            // on exactly those ancestors (explicit user minimums are kept).
            relax_scroll_ancestors(nodes, taffy, layout_memo, root, true);
            // POL-2: the room beside a scroll view's thumb is found again
            // for a new width, and below for what changed.
            let mut clearing = Clearing::start(
                &mut clearance::Tree {
                    nodes,
                    taffy,
                    memo: layout_memo,
                },
                root,
                resized,
                measurer.as_ref(),
                metrics.as_ref(),
            );
            // WS-9 Phase D: margins that need no layout first, so the
            // semantic rounds below only run when a baseline moves.
            let mut semantics = layout::SemanticState::new(text_policies, layout_memo);
            layout::apply_static_semantics(
                nodes,
                taffy,
                root,
                measurer.as_ref(),
                metrics.as_ref(),
                &mut semantics,
            );

            // POL-2: what changed in a scroll view with room beside its
            // thumb is laid out without the room, then given it again:
            // alone, before the window, where it can be.
            let dirty = semantics.changed();
            let mut tree = clearance::Tree {
                nodes,
                taffy,
                memo: semantics.memo(),
            };
            let edits = clearing.edits(&mut tree, root, &dirty);
            for &part in &edits.stripped {
                layout::apply_static_semantics(
                    nodes,
                    taffy,
                    part,
                    measurer.as_ref(),
                    metrics.as_ref(),
                    &mut semantics,
                );
            }
            let mut pass = Pass {
                nodes,
                taffy,
                text_policies,
                measurer: measurer.as_ref(),
                metrics: metrics.as_ref(),
            };
            for alone in &edits.alone {
                pass.lay_out_alone(alone, &mut clearing, &mut semantics);
            }

            let window = taffy::Size {
                width: taffy::AvailableSpace::Definite(w),
                height: taffy::AvailableSpace::Definite(h),
            };
            #[cfg(test)]
            COMPUTES.with(|n| n.set(n.get() + 1));
            pass.settle(root, window, &mut semantics);
            while clearing.round(&mut pass.tree(&mut semantics), root) {
                pass.record_again(root, &mut semantics);
                #[cfg(test)]
                COMPUTES.with(|n| n.set(n.get() + 1));
                pass.settle(root, window, &mut semantics);
            }

            let touched = semantics.touched();
            let root_layout = *taffy.layout(root_taffy).expect("taffy layout");
            let root_box =
                snapping::root_box(root_layout.size.width, root_layout.size.height, scale);
            let mut emitter = FrameEmitter {
                nodes,
                taffy,
                frames,
                frame_observers,
                scroll_content,
                mutations,
                hidden_applied,
                pending_creates,
                scale,
                memo: layout_memo,
                touched: &touched,
                // A widget created in this batch needs its first frame even
                // where its node is clean (a subtree attached again), so
                // nothing is skipped then.
                reuse: pending_creates.is_empty(),
            };
            emitter.emit(
                root,
                root_box,
                (0.0, 0.0),
                Visibility {
                    virtual_hidden: false,
                    subtree_hidden: false,
                },
            );
        }
    }
}

/// What laying out a tree takes: the window's, or a part of it alone.
struct Pass<'a> {
    nodes: &'a SlotMap<LKey, Node>,
    taffy: &'a mut taffy::TaffyTree<MeasureCtx>,
    text_policies: &'a HashMap<taffy::NodeId, TextPolicy>,
    measurer: &'a dyn TextMeasurer,
    metrics: &'a dyn PlatformMetrics,
}

impl Pass<'_> {
    fn tree<'t>(&'t mut self, semantics: &'t mut layout::SemanticState<'_>) -> clearance::Tree<'t> {
        clearance::Tree {
            nodes: self.nodes,
            taffy: self.taffy,
            memo: semantics.memo(),
        }
    }

    fn compute(&mut self, root: LKey, available: taffy::Size<taffy::AvailableSpace>) {
        let (policies, measurer, metrics) = (self.text_policies, self.measurer, self.metrics);
        self.taffy
            .compute_layout_with_measure(
                self.nodes[root].taffy,
                available,
                |known, available, node, ctx, style| {
                    measure_with_policy(
                        layout::without_padding(known, style),
                        available,
                        ctx.map(|c| &*c),
                        policies.get(&node),
                        measurer,
                        metrics,
                    )
                },
            )
            .expect("taffy compute_layout");
    }

    fn apply_semantics(&mut self, root: LKey, semantics: &mut layout::SemanticState<'_>) -> bool {
        layout::apply_semantics(
            self.nodes,
            self.taffy,
            root,
            self.measurer,
            self.metrics,
            semantics,
        )
    }

    /// Lay `root` out. Alignment rects and first baselines (WS-9 Phase B)
    /// move children by margin from the computed frames; lay out again
    /// until they stop moving (a fixpoint, normally one or two rounds; see
    /// `layout::SEMANTIC_ROUNDS`).
    fn settle(
        &mut self,
        root: LKey,
        available: taffy::Size<taffy::AvailableSpace>,
        semantics: &mut layout::SemanticState<'_>,
    ) {
        self.compute(root, available);
        let mut settled = false;
        for _ in 0..layout::SEMANTIC_ROUNDS {
            if !self.apply_semantics(root, semantics) {
                settled = true;
                break;
            }
            self.compute(root, available);
        }
        debug_assert!(
            settled || !self.apply_semantics(root, semantics),
            "layout semantics did not settle in {} rounds",
            layout::SEMANTIC_ROUNDS
        );
    }

    /// Record what the thumb's room restyled, for the passes after the
    /// coming layout.
    fn record_again(&mut self, root: LKey, semantics: &mut layout::SemanticState<'_>) {
        semantics.record_again(self.nodes, self.taffy, root, self.measurer, self.metrics);
    }

    /// Lay a changed part of a scroll view's content out by itself, at the
    /// width its column gave it, and give it the room it needs beside the
    /// thumb.
    fn lay_out_alone(
        &mut self,
        alone: &clearance::Alone,
        clearing: &mut Clearing,
        semantics: &mut layout::SemanticState<'_>,
    ) {
        let part = alone.part;
        let node = self.nodes[part].taffy;
        let width = |taffy: &mut taffy::TaffyTree<MeasureCtx>, to: taffy::Dimension| {
            let mut style = taffy.style(node).expect("taffy style").clone();
            let was = std::mem::replace(&mut style.size.width, to);
            taffy.set_style(node, style).expect("taffy set_style");
            was
        };
        let fit = |pass: &mut Self, state: &mut layout::SemanticState<'_>| {
            let to = alone.width(&pass.tree(state))?;
            Some(width(pass.taffy, taffy::prelude::length(to)))
        };
        let own = fit(self, semantics);
        let available = taffy::Size {
            width: taffy::AvailableSpace::Definite(alone.available()),
            height: taffy::AvailableSpace::MaxContent,
        };
        let mut inner = layout::SemanticState::new(self.text_policies, semantics.memo());
        layout::apply_static_semantics(
            self.nodes,
            self.taffy,
            part,
            self.measurer,
            self.metrics,
            &mut inner,
        );
        self.settle(part, available, &mut inner);
        let bare = self.tree(&mut inner).layout(part).size.height;
        let mut given = HashMap::new();
        for _ in 0..clearance::ROUNDS {
            if !clearing.look(&mut self.tree(&mut inner), alone, &mut given) {
                break;
            }
            fit(self, &mut inner);
            self.record_again(part, &mut inner);
            self.settle(part, available, &mut inner);
        }
        clearing.settled(&mut self.tree(&mut inner), alone, bare);
        let touched = inner.touched();
        semantics.also_touched(touched);
        if let Some(own) = own {
            width(self.taffy, own);
        }
    }
}

impl Tree {
    /// The width the last layout gave `node` (0 where it or what holds it
    /// is hidden), `None` once it is gone.
    pub(crate) fn laid_out_width(&self, node: super::NodeId) -> Option<f32> {
        let node = &self.nodes[self.key(node).ok()?];
        Some(self.taffy.layout(node.taffy).ok()?.size.width)
    }
}

/// Forget every intrinsic measurement cached for the subtree at `key`
/// (taffy's per-node caches and the longest-word floor), so the next
/// layout measures its text again, and mark the layout dirty.
pub(crate) fn invalidate_measurements(tree: &mut Tree, key: LKey) {
    let mut stack = vec![key];
    while let Some(key) = stack.pop() {
        let Some(node) = tree.nodes.get(key) else {
            continue;
        };
        stack.extend(node.children.iter().copied());
        let taffy_node = node.taffy;
        if let Some(ctx) = tree.taffy.get_node_context_mut(taffy_node) {
            ctx.word_floor = Default::default();
            // Marking a node dirty also dirties its ancestors.
            tree.taffy.mark_dirty(taffy_node).expect("taffy mark_dirty");
        }
    }
    tree.layout_dirty = true;
}

/// Returns whether the subtree at `key` contains a `Scroll` (or another view
/// that scrolls what it shows, a web view or a log view), and relaxes the
/// implicit min-content minimum height (auto → 0) on every `Column`/`Row`
/// ancestor of one that lies in a height-bounded region. Only `auto`
/// minimums are touched — an explicit `min_height` from the user survives —
/// and `set_style` is only called on an actual change, so already-relaxed
/// nodes don't re-dirty the tree.
///
/// `bounded`: whether the height `key` gets is limited from above (the
/// window's at the root). A scroll view's content is not: it may grow to
/// whatever it needs, so a column there is never relaxed (its minimum is
/// what keeps a fixed-height block inside it from being overlapped by the
/// content after it). A node with a fixed height bounds its subtree again.
///
/// A subtree taffy has not marked dirty since the last layout is as it
/// was (a change of children or style marks a node and its ancestors), so
/// its answer from then stands and it is not walked, as long as it was
/// walked with the same `bounded`.
fn relax_scroll_ancestors(
    nodes: &SlotMap<LKey, Node>,
    taffy: &mut taffy::TaffyTree<MeasureCtx>,
    memo: &mut SecondaryMap<LKey, layout::NodeMemo>,
    key: LKey,
    bounded: bool,
) -> bool {
    let node = &nodes[key];
    let (kind, taffy_node, eligible) = (node.kind, node.taffy, node.relax_min_height);
    if !taffy.dirty(taffy_node).unwrap_or(true) {
        if let Some(known) = memo.get(key).and_then(|m| m.contains_scroll) {
            if known.bounded == bounded {
                return known.contains;
            }
        }
    }
    #[cfg(test)]
    RELAX_VISITS.with(|n| n.set(n.get() + 1));
    // A web view or a log view is a viewport of its own, like a scroll view.
    let mut contains = kind == ElementKind::Scroll
        || layout::widget_kind(kind).is_some_and(layout::fills_its_space);
    let children_bounded = if kind == ElementKind::Scroll {
        false
    } else {
        // A height in points (not auto, not a percentage of a parent that
        // may itself be unbounded).
        let height = taffy.style(taffy_node).expect("taffy style").size.height;
        bounded || height.into_option().is_some()
    };
    let mut with_scroll = Vec::new();
    for &child in &node.children {
        if relax_scroll_ancestors(nodes, taffy, memo, child, children_bounded) {
            contains = true;
            with_scroll.push(child);
        }
    }
    // Two-way: relax while a Scroll lives below, restore min-content when it
    // no longer does (a Dyn may swap the Scroll out; its host node — and any
    // ancestor — must not keep the relaxed minimum, or identical trees would
    // lay out differently and overlap). Eligibility is recorded at creation,
    // never inferred from the current style, so a user's explicit
    // `min_height(0.0)` is indistinguishable-proof.
    if eligible && matches!(kind, ElementKind::Column | ElementKind::Row) {
        let auto_min: taffy::Dimension = taffy::prelude::auto();
        let desired = if contains && bounded {
            taffy::prelude::length(0.0_f32)
        } else {
            auto_min
        };
        let style = taffy.style(taffy_node).expect("taffy style");
        if style.min_size.height != desired {
            let mut style = style.clone();
            style.min_size.height = desired;
            taffy.set_style(taffy_node, style).expect("taffy set_style");
        }
    }
    if let Some(m) = memo.entry(key).map(|e| e.or_default()) {
        m.contains_scroll = Some(layout::ScrollWalk { contains, bounded });
        m.with_scroll = with_scroll;
    }
    contains
}

#[cfg(test)]
thread_local! {
    /// Nodes the scroll-ancestor relaxation walked, on this thread.
    pub(crate) static RELAX_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Times a window's tree was laid out, on this thread.
    pub(crate) static COMPUTES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Nodes the frame emission walked, on this thread.
    pub(crate) static EMIT_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// What the frame emission last did at a node: the box and context it
/// was emitted with, and its children's raw and snapped boxes. While the
/// node is untouched and gets the same box, its subtree emits nothing new.
pub(crate) struct Emitted {
    edges: Box2,
    native: (f32, f32),
    visibility: (bool, bool),
    scale: f32,
    children: Option<ChildBoxes>,
}

impl Emitted {
    /// The node's box as emitted, in its window's coordinates (its cell's,
    /// in a table), with nothing scrolled.
    pub(super) fn frame(&self) -> Rect {
        let [x, y] = &self.edges;
        Rect::new(
            x.snapped_near,
            y.snapped_near,
            (x.snapped_far - x.snapped_near).max(0.0),
            (y.snapped_far - y.snapped_near).max(0.0),
        )
    }
}

/// A parent's children as last snapped: the same content box and raw
/// boxes snap to the same boxes.
struct ChildBoxes {
    keys: Vec<LKey>,
    content: Box2,
    raw: Vec<[(f64, f64); 2]>,
    hidden: Vec<bool>,
    boxes: Vec<Box2>,
}

/// Walks the logical tree accumulating positions; emits `SetFrame` for real
/// widgets whose frame changed, scroll content sizes, and `Hidden` for
/// widgets whose visibility changed. Split borrows of [`CoreInner`] so the
/// traversal never clones per-node child lists.
struct FrameEmitter<'a> {
    nodes: &'a SlotMap<LKey, Node>,
    taffy: &'a taffy::TaffyTree<MeasureCtx>,
    frames: &'a mut HashMap<WidgetId, Rect>,
    frame_observers: &'a HashMap<WidgetId, super::store::FrameObserver>,
    scroll_content: &'a mut HashMap<WidgetId, Size>,
    mutations: &'a mut Vec<Mutation>,
    hidden_applied: &'a mut HashMap<WidgetId, bool>,
    pending_creates: &'a HashMap<WidgetId, usize>,
    scale: f32,
    memo: &'a mut SecondaryMap<LKey, layout::NodeMemo>,
    touched: &'a HashSet<LKey>,
    /// Whether an untouched subtree with the same box may be skipped.
    reuse: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Visibility {
    /// A virtual ancestor below the nearest native ancestor is hidden. Its
    /// native descendants up to the next native parent get `Hidden(true)`;
    /// deeper ones are hidden by their native parent.
    virtual_hidden: bool,
    /// Some ancestor (or the node) is hidden: no frames are sent.
    subtree_hidden: bool,
}

impl FrameEmitter<'_> {
    /// Emit `key`, whose snapped box is `edges`, and its subtree. `native`
    /// is the snapped window-space origin of the current native parent,
    /// which frames are relative to.
    fn emit(&mut self, key: LKey, edges: Box2, native: (f32, f32), visibility: Visibility) {
        #[cfg(test)]
        EMIT_VISITS.with(|n| n.set(n.get() + 1));
        let nodes = self.nodes;
        let node = &nodes[key];
        let layout = *self.taffy.layout(node.taffy).expect("taffy layout");
        let scale = self.scale;
        let insets = [
            (
                layout.padding.left + layout.border.left,
                layout.padding.right + layout.border.right,
            ),
            (
                layout.padding.top + layout.border.top,
                layout.padding.bottom + layout.border.bottom,
            ),
        ];
        // The widget's own box: the node's, less the padding it has no box
        // to draw in.
        let [x, y] = if layout::pads_content(node.kind) {
            snapping::content_box(&edges, insets, scale)
        } else {
            edges
        };
        let (left, top) = (x.snapped_near, y.snapped_near);
        let subtree_hidden = visibility.subtree_hidden || node.hidden;

        if let Some(id) = node.widget {
            self.apply_hidden(id, visibility.virtual_hidden || node.hidden);
            // A hidden widget keeps its last frame; one created hidden still
            // gets the frame every `Create` must be followed by.
            if !subtree_hidden || !self.frames.contains_key(&id) {
                let frame = Rect::new(
                    left - native.0,
                    top - native.1,
                    // Never negative: padding can exceed a squeezed box.
                    (x.snapped_far - left).max(0.0),
                    (y.snapped_far - top).max(0.0),
                );
                if let Some(observer) = self.frame_observers.get(&id) {
                    observer(frame, scale);
                }
                if self.frames.get(&id) != Some(&frame) {
                    let before = self.frames.insert(id, frame);
                    self.mutations.push(Mutation::SetFrame { id, frame });
                    // The corner radius sent is clamped to the frame
                    // (`fit_radii`): re-send it when the clamp moves.
                    for prop in &node.applied_props {
                        if !matches!(prop, Prop::CornerRadius(_) | Prop::CornerRadii(_)) {
                            continue;
                        }
                        let was = super::store::fit_radii(prop.clone(), before.as_ref());
                        let now = super::store::fit_radii(prop.clone(), Some(&frame));
                        if was == now {
                            continue;
                        }
                        // A widget created in this batch gets the clamped
                        // radius in its `Create`: a backend never sees one
                        // past its box (a pill kit's 999).
                        let create = self.pending_creates.get(&id).copied();
                        match create.map(|i| &mut self.mutations[i]) {
                            Some(Mutation::Create { props, .. }) => {
                                for p in props.iter_mut() {
                                    if std::mem::discriminant(p) == std::mem::discriminant(&now) {
                                        *p = now.clone();
                                    }
                                }
                            }
                            _ => self.mutations.push(Mutation::SetProp { id, prop: now }),
                        }
                    }
                }
            }
            if node.kind == ElementKind::Scroll && !subtree_hidden {
                // The content extent is an edge like any other: where it
                // coincides with the viewport's far edge it *is* that edge.
                let extent = |axis: snapping::Axis, content: f32, size: f32| {
                    let far = axis.near + f64::from(content.max(size));
                    let snapped = if (far - axis.far).abs() < snapping::tolerance(far, axis.far) {
                        axis.snapped_far
                    } else {
                        snapping::snap(far, scale)
                    };
                    snapped.max(axis.snapped_far) - axis.snapped_near
                };
                let content = Size::new(
                    extent(x, self.content_width(key), layout.size.width),
                    extent(y, layout.content_size.height, layout.size.height),
                );
                if self.scroll_content.get(&id) != Some(&content) {
                    self.scroll_content.insert(id, content);
                    self.mutations.push(Mutation::SetScrollContentSize {
                        id,
                        width: content.width,
                        height: content.height,
                    });
                }
            }
        }

        let previous = self.memo.get_mut(key).and_then(|m| m.emitted.take());
        let mut emitted = Emitted {
            edges,
            native,
            visibility: (visibility.virtual_hidden, visibility.subtree_hidden),
            scale,
            children: None,
        };
        if node.children.is_empty() {
            self.remember(key, emitted);
            return;
        }
        // Children of a scroll or surface live in its content coordinate
        // space; everyone else stays within the same native-parent space.
        let child_native = if matches!(node.kind, ElementKind::Scroll | ElementKind::Surface) {
            (left, top)
        } else {
            native
        };
        // Each child of a split view is a pane: its content is relative to
        // the pane's own origin.
        let split = node.kind == ElementKind::SplitView;
        let child_visibility = Visibility {
            virtual_hidden: node.widget.is_none() && (visibility.virtual_hidden || node.hidden),
            subtree_hidden,
        };
        let content = snapping::content_box(&edges, insets, scale);
        let raw: Vec<[(f64, f64); 2]> = node
            .children
            .iter()
            .map(|&child| {
                let l = self.taffy.layout(nodes[child].taffy).expect("taffy layout");
                let cx = x.near + f64::from(l.location.x);
                let cy = y.near + f64::from(l.location.y);
                [
                    (cx, cx + f64::from(l.size.width)),
                    (cy, cy + f64::from(l.size.height)),
                ]
            })
            .collect();
        // A hidden child (`display: none`) is never on screen, so it shares
        // no edges; it still gets its own box for its initial frame.
        let hidden: Vec<bool> = node.children.iter().map(|&c| nodes[c].hidden).collect();
        // The same children in the same raw boxes snap as before.
        let reused = previous
            .filter(|p| p.scale == scale)
            .and_then(|p| p.children)
            .filter(|p| {
                self.reuse
                    && p.keys == node.children
                    && p.content == content
                    && p.raw == raw
                    && p.hidden == hidden
            })
            .map(|p| p.boxes);
        let boxes =
            reused.unwrap_or_else(|| snapping::snap_children(&content, &raw, &hidden, scale));
        for (&child, &child_edges) in node.children.iter().zip(&boxes) {
            let child_native = if split {
                (child_edges[0].snapped_near, child_edges[1].snapped_near)
            } else {
                child_native
            };
            if !self.unchanged(child, child_edges, child_native, child_visibility) {
                self.emit(child, child_edges, child_native, child_visibility);
            }
        }
        emitted.children = Some(ChildBoxes {
            keys: node.children.clone(),
            content,
            raw,
            hidden,
            boxes,
        });
        self.remember(key, emitted);
    }

    /// How wide `key`'s content is: taffy's `content_size`, less the
    /// frames that stand out of their column so that their text is at its
    /// edges ([`ControlMetrics::alignment_insets`]). Those are in the space
    /// beside the column, but taffy adds the padding after them, which made
    /// every page with a label at its edges 4pt wider than its viewport.
    ///
    /// [`ControlMetrics::alignment_insets`]: crate::metrics::ControlMetrics::alignment_insets
    fn content_width(&self, key: LKey) -> f32 {
        let layout = self.taffy.layout(self.nodes[key].taffy);
        let claimed = layout.expect("taffy layout").content_size.width;
        let (from, to) = self.content_span(key);
        (to - from).min(claimed)
    }

    /// Where `key`'s content starts and ends, from its left edge, with its
    /// padding around what is in the flow. Walks only boxes taffy says
    /// overflow.
    fn content_span(&self, key: LKey) -> (f32, f32) {
        let node = &self.nodes[key];
        let layout = self.taffy.layout(node.taffy).expect("taffy layout");
        let own = (0.0, layout.size.width);
        if layout.content_size.width <= layout.size.width {
            return own;
        }
        if node.children.is_empty() {
            return (0.0, layout.content_size.width);
        }
        let shown = node.children.iter().filter(|&&c| !self.nodes[c].hidden);
        shown.fold(own, |(from, to), &c| {
            let child = &self.nodes[c];
            let at = self.taffy.layout(child.taffy).expect("taffy layout");
            let style = self.taffy.style(child.taffy).expect("taffy style");
            let (start, end) = match style.overflow.x {
                taffy::Overflow::Visible => self.content_span(c),
                _ => (0.0, at.size.width),
            };
            let padding = match child.style.absolute {
                Some(_) => taffy::Rect::zero(),
                None => layout.padding,
            };
            // How far the semantic pass pushed the frame out of its place:
            // less than the margins the app set.
            let set = self.own_margin(c);
            let left = (set.left - at.margin.left).max(0.0);
            let right = (set.right - at.margin.right).max(0.0);
            (
                from.min(at.location.x + start + left - padding.left),
                to.max(at.location.x + end - right + padding.right),
            )
        })
    }

    /// The margins the app gave `key`, or the element it is a transparent
    /// host of (which has taken them over).
    fn own_margin(&self, mut key: LKey) -> crate::style::Edges {
        while self.nodes[key].layout_transparent && self.nodes[key].children.len() == 1 {
            key = self.nodes[key].children[0];
        }
        self.nodes[key].style.margin
    }

    /// Whether `key`'s subtree would emit nothing: untouched by this
    /// layout, and given the box and context it was last emitted with.
    fn unchanged(
        &self,
        key: LKey,
        edges: Box2,
        native: (f32, f32),
        visibility: Visibility,
    ) -> bool {
        self.reuse
            && !self.touched.contains(&key)
            && self
                .memo
                .get(key)
                .and_then(|m| m.emitted.as_ref())
                .is_some_and(|e| {
                    e.edges == edges
                        && e.native == native
                        && e.visibility == (visibility.virtual_hidden, visibility.subtree_hidden)
                        && e.scale == self.scale
                })
    }

    fn remember(&mut self, key: LKey, emitted: Emitted) {
        if let Some(m) = self.memo.entry(key).map(|e| e.or_default()) {
            m.emitted = Some(emitted);
        }
    }

    /// Send `Hidden` when a widget's visibility changes, merged into its
    /// `Create` when that is still pending in this batch.
    fn apply_hidden(&mut self, id: WidgetId, hidden: bool) {
        let applied = self.hidden_applied.get(&id).copied().unwrap_or(false);
        if applied == hidden {
            return;
        }
        if hidden {
            self.hidden_applied.insert(id, true);
        } else {
            self.hidden_applied.remove(&id);
        }
        let prop = Prop::Hidden(hidden);
        if let Some(&index) = self.pending_creates.get(&id) {
            if let Mutation::Create { props, .. } = &mut self.mutations[index] {
                props.retain(|p| !matches!(p, Prop::Hidden(_)));
                props.push(prop);
                return;
            }
        }
        self.mutations.push(Mutation::SetProp { id, prop });
    }
}

#[cfg(test)]
mod relax_tests {
    use super::*;
    use crate::style::{Dim, Style};
    use crate::tree::NodeId;

    /// The relaxation's memo answers for the bound it was walked with: a
    /// column a clean subtree relaxed while bounded gets its minimum back
    /// when the same subtree is walked unbounded (an ancestor lost its fixed
    /// height, which dirties the ancestor, not the subtree), and is relaxed
    /// again when bounded once more.
    #[test]
    fn a_clean_subtree_is_walked_again_when_its_bound_changes() {
        let mut tree = Tree::new();
        let style = Style::default();
        let node = |tree: &mut Tree, id: u64, kind: ElementKind| {
            tree.create(NodeId(id), kind, &style, Vec::new(), false, 0)
                .expect("create")
        };
        let column = node(&mut tree, 1, ElementKind::Column);
        let scroll = node(&mut tree, 2, ElementKind::Scroll);
        tree.insert(column, scroll, None);
        let min = |tree: &Tree| {
            tree.taffy
                .style(tree.nodes[column].taffy)
                .expect("style")
                .min_size
                .height
        };
        let walk = |tree: &mut Tree, bounded: bool| {
            let Tree {
                nodes,
                taffy,
                layout_memo,
                ..
            } = tree;
            let contains = relax_scroll_ancestors(nodes, taffy, layout_memo, column, bounded);
            // A layout clears taffy's dirty marks: the subtree is clean for
            // the next walk.
            taffy
                .compute_layout(
                    nodes[column].taffy,
                    taffy::Size {
                        width: taffy::AvailableSpace::MaxContent,
                        height: taffy::AvailableSpace::MaxContent,
                    },
                )
                .expect("layout");
            assert!(contains);
        };
        let relaxed: taffy::Dimension = taffy::prelude::length(0.0_f32);
        let auto: taffy::Dimension = taffy::prelude::auto();
        walk(&mut tree, true);
        assert_eq!(min(&tree), relaxed, "bounded: relaxed");
        assert!(!tree.taffy.dirty(tree.nodes[column].taffy).unwrap());
        walk(&mut tree, false);
        assert_eq!(min(&tree), auto, "unbounded: its minimum back");
        walk(&mut tree, true);
        assert_eq!(min(&tree), relaxed, "bounded again: relaxed");
    }

    /// A height in points does not shrink in a scroll view. A slotted node
    /// is taken out of one and placed elsewhere: it shrinks there as it did.
    #[test]
    fn a_height_shrinks_again_out_of_a_scroll_view() {
        let mut tree = Tree::new();
        let node = |tree: &mut Tree, id: u64, kind: ElementKind, height: Dim| {
            let style = Style {
                height,
                ..Default::default()
            };
            tree.create(NodeId(id), kind, &style, Vec::new(), false, 0)
                .expect("create")
        };
        let scroll = node(&mut tree, 1, ElementKind::Scroll, Dim::Auto);
        let column = node(&mut tree, 2, ElementKind::Column, Dim::Auto);
        let block = node(&mut tree, 3, ElementKind::Column, Dim::Px(500.0));
        let shrink = |tree: &Tree| {
            let style = tree.taffy.style(tree.nodes[block].taffy);
            style.expect("style").flex_shrink
        };
        for _ in 0..2 {
            tree.insert(scroll, block, None);
            assert_eq!(shrink(&tree), 0.0);
            tree.detach(block);
            tree.insert(column, block, None);
            assert_eq!(shrink(&tree), 1.0);
            tree.detach(block);
        }
        // Of its own accord it may shrink again too.
        tree.insert(scroll, block, None);
        tree.set_style(block, ElementKind::Column, &Style::default());
        assert_eq!(shrink(&tree), 1.0);
    }
}
