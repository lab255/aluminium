//! The layout pass: compute taffy layout and emit changed frames.

use super::{CoreInner, LKey, LNode, TextPolicy};
use crate::layout::{self, MeasureCtx};
use crate::protocol::{Mutation, Prop, Rect, Size, TextMeasurer, Truncation, WidgetId, WidgetKind};
use crate::style::Style;
use crate::view::ElementKind;
use slotmap::SlotMap;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Snap a window-space coordinate to the nearest device pixel at `scale`
/// (device pixels per logical point). At scale 1 this is rounding to whole
/// points.
fn snap(value: f32, scale: f32) -> f32 {
    if scale == 1.0 {
        value.round()
    } else {
        (value * scale).round() / scale
    }
}

/// Snaps the window-space edges of one layout pass, one axis per instance.
///
/// Frames snap their *edges*, not their origin and size separately, so every
/// edge lands on a device pixel. Two widgets that touch in the layout must
/// also touch on screen, but their shared edge is reached by different `f32`
/// sums (`(origin + a.x) + a.width` for one, `origin + b.x` for the other),
/// which can differ in the last bit and land on opposite sides of a rounding
/// tie. So each edge is snapped once: the first raw value seen within
/// [`EdgeSnapper::TOLERANCE`] device pixels of an earlier one reuses that
/// edge's snapped position, making neighbours bit-identical.
struct EdgeSnapper {
    scale: f32,
    /// Bucket (device pixels / tolerance, floored) → (raw device position,
    /// snapped logical position).
    seen: HashMap<i64, Vec<(f32, f32)>>,
}

impl EdgeSnapper {
    /// Raw edges closer than this many device pixels are the same edge.
    const TOLERANCE: f32 = 0.01;

    fn new(scale: f32) -> Self {
        Self {
            scale,
            seen: HashMap::new(),
        }
    }

    fn snap(&mut self, value: f32) -> f32 {
        let device = value * self.scale;
        if !device.is_finite() {
            return snap(value, self.scale);
        }
        let bucket = (device / Self::TOLERANCE).floor() as i64;
        for b in bucket - 1..=bucket + 1 {
            if let Some(edges) = self.seen.get(&b) {
                if let Some(&(_, snapped)) = edges
                    .iter()
                    .find(|(raw, _)| (raw - device).abs() <= Self::TOLERANCE)
                {
                    return snapped;
                }
            }
        }
        let snapped = snap(value, self.scale);
        self.seen.entry(bucket).or_default().push((device, snapped));
        snapped
    }
}

/// `layout::measure` plus the label text policies the runtime tracks
/// (`LineLimit`, `Truncation`).
fn measure_with_policy(
    known: taffy::Size<Option<f32>>,
    available: taffy::Size<taffy::AvailableSpace>,
    ctx: Option<&MeasureCtx>,
    policy: Option<&TextPolicy>,
    measurer: &dyn TextMeasurer,
) -> taffy::Size<f32> {
    let mut size = layout::measure(known, available, ctx, measurer);
    let (Some(ctx), Some(policy)) = (ctx, policy) else {
        return size;
    };
    if ctx.kind != WidgetKind::Label {
        return size;
    }
    if policy.line_limit > 0 && known.height.is_none() {
        let line = measurer.measure("", &ctx.text_style, None).height;
        let insets = layout::chrome_insets(ctx.kind).height;
        size.height = size.height.min(policy.line_limit as f32 * line + insets);
    }
    // A truncating single-line label can shrink to nothing: the backend
    // cuts it with an ellipsis instead of overflowing.
    if policy.truncation != Truncation::None
        && !ctx.wrap
        && known.width.is_none()
        && available.width == taffy::AvailableSpace::MinContent
    {
        size.width = layout::chrome_insets(ctx.kind).width;
    }
    size
}

pub(super) fn relayout_if_dirty(rc: &Rc<RefCell<CoreInner>>) {
    let dirty = {
        let inner = rc.borrow();
        inner.layout_dirty
    };
    if !dirty {
        return;
    }
    let mut inner = rc.borrow_mut();
    let CoreInner {
        taffy,
        nodes,
        windows,
        mutations,
        measurer,
        frames,
        scroll_content,
        layout_dirty,
        hidden_applied,
        pending_creates,
        text_policies,
        ..
    } = &mut *inner;
    *layout_dirty = false;
    let measurer = measurer.clone();

    for window in windows.iter_mut() {
        if !window.open {
            continue;
        }
        let (w, h) = window.size;
        let root = window.root;
        let root_taffy = nodes[root].taffy;

        // Pin the root to the window's content size (skipped when unchanged:
        // `set_style` would needlessly invalidate the root's taffy cache).
        if window.last_layout_size != Some((w, h)) {
            window.last_layout_size = Some((w, h));
            let mut root_style = layout::to_taffy(ElementKind::Column, &Style::default());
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
                    )
                },
            )
            .expect("taffy compute_layout");

        let mut emitter = FrameEmitter {
            nodes,
            taffy,
            frames,
            scroll_content,
            mutations,
            hidden_applied,
            pending_creates,
            x_edges: EdgeSnapper::new(window.scale),
            y_edges: EdgeSnapper::new(window.scale),
        };
        emitter.emit(
            root,
            Origin::default(),
            Visibility {
                virtual_hidden: false,
                subtree_hidden: false,
            },
        );
    }
}

/// Returns whether the subtree at `key` contains a `Scroll`, and relaxes the
/// implicit min-content minimum height (auto → 0) on every `Column`/`Row`
/// ancestor of one. Only `auto` minimums are touched — an explicit
/// `min_height` from the user survives — and `set_style` is only called on
/// an actual change, so already-relaxed nodes don't re-dirty the tree.
fn relax_scroll_ancestors(
    nodes: &SlotMap<LKey, LNode>,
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
    nodes: &'a SlotMap<LKey, LNode>,
    taffy: &'a taffy::TaffyTree<MeasureCtx>,
    frames: &'a mut HashMap<WidgetId, Rect>,
    scroll_content: &'a mut HashMap<WidgetId, Size>,
    mutations: &'a mut Vec<Mutation>,
    hidden_applied: &'a mut HashMap<WidgetId, bool>,
    pending_creates: &'a HashMap<WidgetId, usize>,
    x_edges: EdgeSnapper,
    y_edges: EdgeSnapper,
}

/// Where a node's taffy location is measured from.
#[derive(Clone, Copy, Default)]
struct Origin {
    /// The parent's unsnapped position in window space.
    x: f32,
    y: f32,
    /// The snapped window-space origin of the current native parent, which
    /// frames are relative to.
    native_x: f32,
    native_y: f32,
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
    fn emit(&mut self, key: LKey, origin: Origin, visibility: Visibility) {
        let nodes = self.nodes;
        let node = &nodes[key];
        let layout = *self.taffy.layout(node.taffy).expect("taffy layout");
        let abs_x = origin.x + layout.location.x;
        let abs_y = origin.y + layout.location.y;
        let left = self.x_edges.snap(abs_x);
        let top = self.y_edges.snap(abs_y);
        let subtree_hidden = visibility.subtree_hidden || node.hidden;

        if let Some(id) = node.widget {
            self.apply_hidden(id, visibility.virtual_hidden || node.hidden);
            // A hidden widget keeps its last frame; one created hidden still
            // gets the frame every `Create` must be followed by.
            if !subtree_hidden || !self.frames.contains_key(&id) {
                let right = self.x_edges.snap(abs_x + layout.size.width);
                let bottom = self.y_edges.snap(abs_y + layout.size.height);
                let frame = Rect::new(
                    left - origin.native_x,
                    top - origin.native_y,
                    right - left,
                    bottom - top,
                );
                if self.frames.get(&id) != Some(&frame) {
                    self.frames.insert(id, frame);
                    self.mutations.push(Mutation::SetFrame { id, frame });
                }
            }
            if node.kind == ElementKind::Scroll && !subtree_hidden {
                let content = Size::new(
                    self.x_edges
                        .snap(abs_x + layout.content_size.width.max(layout.size.width))
                        - left,
                    self.y_edges
                        .snap(abs_y + layout.content_size.height.max(layout.size.height))
                        - top,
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

        // Children of a scroll or surface live in its content coordinate
        // space; everyone else stays within the same native-parent space.
        let child_origin = if matches!(node.kind, ElementKind::Scroll | ElementKind::Surface) {
            Origin {
                x: abs_x,
                y: abs_y,
                native_x: left,
                native_y: top,
            }
        } else {
            Origin {
                x: abs_x,
                y: abs_y,
                ..origin
            }
        };
        let child_visibility = Visibility {
            virtual_hidden: node.widget.is_none() && (visibility.virtual_hidden || node.hidden),
            subtree_hidden,
        };
        for &child in &node.children {
            self.emit(child, child_origin, child_visibility);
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
