//! The layout pass: compute taffy layout and emit changed frames.

use super::{CoreInner, LKey, LNode};
use crate::layout::{self, MeasureCtx};
use crate::protocol::{Mutation, Rect, Size, WidgetId};
use crate::style::Style;
use crate::view::ElementKind;
use slotmap::SlotMap;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Round to whole logical points for crisp native rendering.
fn rounded(r: Rect) -> Rect {
    Rect::new(r.x.round(), r.y.round(), r.width.round(), r.height.round())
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
        metrics,
        frames,
        scroll_content,
        layout_dirty,
        ..
    } = &mut *inner;
    *layout_dirty = false;
    let measurer = measurer.clone();
    let metrics = metrics.clone();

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
            let mut root_style =
                layout::to_taffy(ElementKind::Column, &Style::default(), &*metrics);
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
                |known, available, _node, ctx, _style| {
                    layout::measure(
                        known,
                        available,
                        ctx.map(|c| &*c),
                        measurer.as_ref(),
                        metrics.as_ref(),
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
        };
        emitter.emit(root, 0.0, 0.0);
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
/// widgets whose frame changed, and scroll content sizes. Split borrows of
/// [`CoreInner`] so the traversal never clones per-node child lists.
struct FrameEmitter<'a> {
    nodes: &'a SlotMap<LKey, LNode>,
    taffy: &'a taffy::TaffyTree<MeasureCtx>,
    frames: &'a mut HashMap<WidgetId, Rect>,
    scroll_content: &'a mut HashMap<WidgetId, Size>,
    mutations: &'a mut Vec<Mutation>,
}

impl FrameEmitter<'_> {
    fn emit(&mut self, key: LKey, origin_x: f32, origin_y: f32) {
        let nodes = self.nodes;
        let node = &nodes[key];
        let layout = *self.taffy.layout(node.taffy).expect("taffy layout");
        let abs_x = origin_x + layout.location.x;
        let abs_y = origin_y + layout.location.y;

        if let Some(id) = node.widget {
            let frame = rounded(Rect::new(
                abs_x,
                abs_y,
                layout.size.width,
                layout.size.height,
            ));
            if self.frames.get(&id) != Some(&frame) {
                self.frames.insert(id, frame);
                self.mutations.push(Mutation::SetFrame { id, frame });
            }
            if node.kind == ElementKind::Scroll {
                let content = Size::new(
                    layout.content_size.width.max(layout.size.width).round(),
                    layout.content_size.height.max(layout.size.height).round(),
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

        // Children of a scroll live in its content coordinate space (origin
        // 0,0); everyone else accumulates within the same native-parent space.
        let (cx, cy) = if matches!(node.kind, ElementKind::Scroll | ElementKind::Surface) {
            (0.0, 0.0)
        } else {
            (abs_x, abs_y)
        };
        for &child in &node.children {
            self.emit(child, cx, cy);
        }
    }
}
