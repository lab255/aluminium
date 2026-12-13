//! The layout pass: compute taffy layout and emit changed frames.

use super::snapping::{self, Box2};
use super::store::{LKey, Node, TextPolicy, Tree};
use crate::layout::{self, MeasureCtx};
use crate::metrics::PlatformMetrics;
use crate::protocol::{Mutation, Prop, Rect, Size, TextMeasurer, Truncation, WidgetId, WidgetKind};
use crate::view::ElementKind;
use slotmap::SlotMap;
use std::collections::HashMap;

/// `layout::measure` plus the label text policies the runtime tracks
/// (`LineLimit`, `Truncation`).
fn measure_with_policy(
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
    // cuts it with an ellipsis instead of overflowing.
    if policy.truncation != Truncation::None
        && !ctx.wrap
        && known.width.is_none()
        && available.width == taffy::AvailableSpace::MinContent
    {
        size.width = layout::chrome(ctx, metrics).width;
    }
    size
}

impl Tree {
    /// Lay out every window if anything changed, emitting the frames,
    /// scroll content sizes and visibility changes that result.
    pub(crate) fn relayout_if_dirty(&mut self) {
        if !self.layout_dirty {
            return;
        }
        let Tree {
            taffy,
            nodes,
            windows,
            mutations,
            measurer,
            metrics,
            frames,
            scroll_content,
            layout_dirty,
            hidden_applied,
            pending_creates,
            text_policies,
            ..
        } = self;
        *layout_dirty = false;
        let measurer = measurer.clone();
        let metrics = metrics.clone();

        for window in windows.iter_mut() {
            let (w, h) = window.size;
            let root = window.root;
            let root_taffy = nodes[root].taffy;

            // Pin the root to the window's content size (skipped when unchanged:
            // `set_style` would needlessly invalidate the root's taffy cache).
            if window.last_layout_size != Some((w, h)) {
                window.last_layout_size = Some((w, h));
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
            relax_scroll_ancestors(nodes, taffy, root);

            let compute = |taffy: &mut taffy::TaffyTree<MeasureCtx>| {
                taffy
                    .compute_layout_with_measure(
                        root_taffy,
                        taffy::Size {
                            width: taffy::AvailableSpace::Definite(w),
                            height: taffy::AvailableSpace::Definite(h),
                        },
                        |known, available, node, ctx, _style| {
                            measure_with_policy(
                                known,
                                available,
                                ctx.map(|c| &*c),
                                text_policies.get(&node),
                                measurer.as_ref(),
                                metrics.as_ref(),
                            )
                        },
                    )
                    .expect("taffy compute_layout");
            };
            compute(taffy);
            // Alignment rects and first baselines (WS-9 Phase B) move
            // children by margin from the computed frames; lay out again
            // until they stop moving (a fixpoint, normally one or two
            // rounds; see `layout::SEMANTIC_ROUNDS`).
            let mut settled = false;
            for _ in 0..layout::SEMANTIC_ROUNDS {
                if !layout::apply_semantics(nodes, taffy, root, measurer.as_ref(), metrics.as_ref())
                {
                    settled = true;
                    break;
                }
                compute(taffy);
            }
            debug_assert!(
                settled
                    || !layout::apply_semantics(
                        nodes,
                        taffy,
                        root,
                        measurer.as_ref(),
                        metrics.as_ref()
                    ),
                "layout semantics did not settle in {} rounds",
                layout::SEMANTIC_ROUNDS
            );

            let root_layout = *taffy.layout(root_taffy).expect("taffy layout");
            let root_box = snapping::root_box(
                root_layout.size.width,
                root_layout.size.height,
                window.scale,
            );
            let mut emitter = FrameEmitter {
                nodes,
                taffy,
                frames,
                scroll_content,
                mutations,
                hidden_applied,
                pending_creates,
                scale: window.scale,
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

/// Returns whether the subtree at `key` contains a `Scroll`, and relaxes the
/// implicit min-content minimum height (auto → 0) on every `Column`/`Row`
/// ancestor of one. Only `auto` minimums are touched — an explicit
/// `min_height` from the user survives — and `set_style` is only called on
/// an actual change, so already-relaxed nodes don't re-dirty the tree.
fn relax_scroll_ancestors(
    nodes: &SlotMap<LKey, Node>,
    taffy: &mut taffy::TaffyTree<MeasureCtx>,
    key: LKey,
) -> bool {
    let node = &nodes[key];
    let (kind, taffy_node, eligible) = (node.kind, node.taffy, node.relax_min_height);
    let mut contains = kind == ElementKind::Scroll;
    for &child in &node.children {
        contains |= relax_scroll_ancestors(nodes, taffy, child);
    }
    // Two-way: relax while a Scroll lives below, restore min-content when it
    // no longer does (a Dyn may swap the Scroll out; its host node — and any
    // ancestor — must not keep the relaxed minimum, or identical trees would
    // lay out differently and overlap). Eligibility is recorded at creation,
    // never inferred from the current style, so a user's explicit
    // `min_height(0.0)` is indistinguishable-proof.
    if eligible && matches!(kind, ElementKind::Column | ElementKind::Row) {
        let auto_min: taffy::Dimension = taffy::prelude::auto();
        let desired = if contains {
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
    contains
}

/// Walks the logical tree accumulating positions; emits `SetFrame` for real
/// widgets whose frame changed, scroll content sizes, and `Hidden` for
/// widgets whose visibility changed. Split borrows of [`CoreInner`] so the
/// traversal never clones per-node child lists.
struct FrameEmitter<'a> {
    nodes: &'a SlotMap<LKey, Node>,
    taffy: &'a taffy::TaffyTree<MeasureCtx>,
    frames: &'a mut HashMap<WidgetId, Rect>,
    scroll_content: &'a mut HashMap<WidgetId, Size>,
    mutations: &'a mut Vec<Mutation>,
    hidden_applied: &'a mut HashMap<WidgetId, bool>,
    pending_creates: &'a HashMap<WidgetId, usize>,
    scale: f32,
}

#[derive(Clone, Copy)]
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
        let nodes = self.nodes;
        let node = &nodes[key];
        let layout = *self.taffy.layout(node.taffy).expect("taffy layout");
        let scale = self.scale;
        let [x, y] = edges;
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
                    x.snapped_far - left,
                    y.snapped_far - top,
                );
                if self.frames.get(&id) != Some(&frame) {
                    let before = self.frames.insert(id, frame);
                    self.mutations.push(Mutation::SetFrame { id, frame });
                    // The corner radius sent is clamped to the frame
                    // (`clamp_radius`): re-send it when the clamp moves.
                    for prop in &node.applied_props {
                        if !matches!(prop, Prop::CornerRadius(_) | Prop::CornerRadii(_)) {
                            continue;
                        }
                        let was = super::store::clamp_radius(prop.clone(), before.as_ref());
                        let now = super::store::clamp_radius(prop.clone(), Some(&frame));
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
                    extent(x, layout.content_size.width, layout.size.width),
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

        if node.children.is_empty() {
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
        let boxes = snapping::snap_children(&content, &raw, &hidden, scale);
        for (&child, child_edges) in node.children.iter().zip(boxes) {
            let child_native = if split {
                (child_edges[0].snapped_near, child_edges[1].snapped_near)
            } else {
                child_native
            };
            self.emit(child, child_edges, child_native, child_visibility);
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
