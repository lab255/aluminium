//! Device-pixel snapping of frame edges.
//!
//! Frames snap their *edges*, not their origin and size separately, to the
//! window's device-pixel grid (`round(edge × scale) / scale`), in window
//! coordinates. Snapping each edge on its own would split edges that two
//! widgets share: taffy reaches a shared edge through different `f32` sums
//! for the two widgets (`padding + (margin + width)` for one,
//! `(padding + margin) + width` for the other, and other orders for
//! end/centre justification, wrapped lines, reversed rows, gaps cancelled by
//! margins and absolute insets), which can differ in the last bit and land
//! on opposite sides of a rounding tie. So contacts are found
//! **structurally and locally**, then each shared edge is snapped once:
//!
//! * Raw edges are `f64` window coordinates: `near = parent.near + loc` and
//!   `far = near + size`, from taffy's parent-relative values.
//! * **Siblings.** Within one parent, a child's far edge and another
//!   child's near edge on the same axis are a contact when they are within
//!   [`tolerance`] of each other and the two children overlap on the other
//!   axis. That is layout adjacency, whatever the order in which taffy
//!   placed them (reversed rows, wrapped lines).
//! * **Parent and child.** A child edge within tolerance of its parent's
//!   content-box edge is a contact with it. A content-box edge with no
//!   padding or border *is* the parent's own edge, so an edge shared across
//!   levels (a surface filling a virtual column, and that column's next
//!   sibling) is exact too.
//! * Contacts form clusters. A cluster that includes a parent content edge
//!   takes that edge's snapped position, otherwise the snapped position of
//!   its lowest raw value. Every member gets that one value. A box of no
//!   size on an axis has a single edge there.
//! * Hidden children (`display: none`) are never on screen and share no
//!   edges; their own edges snap on their own.
//! * After snapping, `far >= near`: a zero-size box stays zero, never
//!   negative.
//!
//! A widget's device edges therefore depend only on its own raw edges, its
//! parent's, and those of the siblings it touches — never on unrelated
//! widgets or on traversal order.
//!
//! Edges closer than the tolerance are one edge, so a chain of boxes each
//! thinner than it (under 1/1000 pt) collapses to one edge: 1,500 boxes of
//! 0.0008 pt snap to zero total rather than 1.2 pt. Nothing that small is
//! visible on its own, and keeping such chains would need contacts matched
//! pairwise.
//!
//! The contact search sorts each parent's edges, so it is `O(n log n)` in
//! the number of children, however many share an edge.

#[cfg(test)]
thread_local! {
    /// Steps the contact search has taken on this thread: sort
    /// comparisons, sweep visits and union-find steps. Tests compare it at
    /// two sizes to check the search's complexity without timing it.
    /// Test builds only.
    static OPERATIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Count `steps` of the contact search. A no-op outside test builds.
#[inline(always)]
fn count(_steps: u64) {
    #[cfg(test)]
    OPERATIONS.with(|ops| ops.set(ops.get() + _steps));
}

/// The contact-search steps taken on this thread so far (see
/// [`OPERATIONS`]). For complexity tests only.
#[cfg(test)]
pub(crate) fn operation_count() -> u64 {
    OPERATIONS.with(std::cell::Cell::get)
}

/// A box's edges on one axis: raw window coordinates and their snapped
/// positions in logical points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Axis {
    pub near: f64,
    pub far: f64,
    pub snapped_near: f32,
    pub snapped_far: f32,
}

/// A box on both axes, `[x, y]`.
pub(super) type Box2 = [Axis; 2];

/// Snap a window coordinate to the nearest device pixel at `scale` (device
/// pixels per logical point), in logical points.
pub(super) fn snap(value: f64, scale: f32) -> f32 {
    let scale = f64::from(scale);
    ((value * scale).round() / scale) as f32
}

/// How far apart two raw edges may be and still be one edge.
///
/// Raw edges are sums of taffy's `f32` values, so two computations of one
/// edge differ by a few `f32` ulps of its magnitude. `1e-3` pt covers that
/// for coordinates up to about 4096 pt (an ulp there is 4.9e-4 pt); beyond,
/// the bound grows with the magnitude, 4 ulps (`4 × f32::EPSILON × |v|`).
/// It is far below anything intentional: a 1/1000 pt gap is 0.003 device
/// pixels at scale 3, invisible, so treating it as contact loses nothing.
pub(super) fn tolerance(a: f64, b: f64) -> f64 {
    (a.abs().max(b.abs()) * 4.0 * f64::from(f32::EPSILON)).max(1e-3)
}

fn touching(a: f64, b: f64) -> bool {
    (a - b).abs() < tolerance(a, b)
}

/// The box of a window's root, `width` × `height` at the origin.
pub(super) fn root_box(width: f32, height: f32, scale: f32) -> Box2 {
    let axis = |size: f32| Axis {
        near: 0.0,
        far: f64::from(size),
        snapped_near: 0.0,
        snapped_far: snap(f64::from(size), scale).max(0.0),
    };
    [axis(width), axis(height)]
}

/// The content box of `parent`, inset by padding plus border:
/// `insets[axis] = (near, far)`. An edge with no inset is the parent's own
/// edge, snapped position included.
pub(super) fn content_box(parent: &Box2, insets: [(f32, f32); 2], scale: f32) -> Box2 {
    let mut content = *parent;
    for (axis, (near_inset, far_inset)) in content.iter_mut().zip(insets) {
        if near_inset != 0.0 {
            axis.near += f64::from(near_inset);
            axis.snapped_near = snap(axis.near, scale);
        }
        if far_inset != 0.0 {
            axis.far -= f64::from(far_inset);
            axis.snapped_far = snap(axis.far, scale);
        }
    }
    content
}

/// Snap the boxes of one parent's children. `children[i][axis]` is child
/// `i`'s raw `(near, far)` on that axis; `content` is the parent's content
/// box ([`content_box`]). Children with `hidden[i]` set (`display: none`,
/// never on screen) take no part in contacts: their edges snap on their own.
///
/// Runs in `O(n log n)` for `n` children, however many share an edge.
pub(super) fn snap_children(
    content: &Box2,
    children: &[[(f64, f64); 2]],
    hidden: &[bool],
    scale: f32,
) -> Vec<Box2> {
    let n = children.len();
    let mut out: Vec<Box2> = children
        .iter()
        .map(|c| {
            [0, 1].map(|axis| Axis {
                near: c[axis].0,
                far: c[axis].1,
                ..Axis::default()
            })
        })
        .collect();
    let shown: Vec<usize> = (0..n).filter(|&i| !hidden[i]).collect();
    for axis in 0..2 {
        let other = 1 - axis;
        // Edge ids: child i's near is 2i, its far 2i + 1; the parent's
        // content near is 2n, its content far 2n + 1.
        let raw = |e: usize| -> f64 {
            if e < 2 * n {
                let (near, far) = children[e / 2][axis];
                if e.is_multiple_of(2) {
                    near
                } else {
                    far
                }
            } else if e == 2 * n {
                content[axis].near
            } else {
                content[axis].far
            }
        };
        let mut sets = UnionFind::new(2 * n + 2);

        // Siblings: i's far touches j's near, and they overlap across. Sort
        // the edges along the axis; edges each within tolerance of the next
        // form a group, and within a group a sweep across the other axis
        // joins every far edge to the near edges it overlaps.
        let mut edges: Vec<usize> = shown.iter().flat_map(|&i| [2 * i, 2 * i + 1]).collect();
        edges.sort_by(|&a, &b| {
            count(1);
            raw(a).total_cmp(&raw(b))
        });
        let mut group_start = 0;
        for k in 1..=edges.len() {
            count(1);
            if k < edges.len() && touching(raw(edges[k - 1]), raw(edges[k])) {
                continue;
            }
            join_overlapping(&mut sets, &edges[group_start..k], |e| {
                children[e / 2][other]
            });
            group_start = k;
        }
        // A box of no size on this axis has one edge, not two.
        for &i in &shown {
            if children[i][axis].0 == children[i][axis].1 {
                sets.union(2 * i, 2 * i + 1);
            }
        }
        // Parent and child: any child edge on a content-box edge.
        for &i in &shown {
            for e in [2 * i, 2 * i + 1] {
                for c in [2 * n, 2 * n + 1] {
                    if touching(raw(e), raw(c)) {
                        sets.union(e, c);
                    }
                }
            }
        }

        // One snapped value per cluster.
        let mut value: Vec<Option<f32>> = vec![None; 2 * n + 2];
        let mut lowest: Vec<f64> = vec![f64::INFINITY; 2 * n + 2];
        for e in 0..2 * n + 2 {
            let root = sets.find(e);
            lowest[root] = lowest[root].min(raw(e));
        }
        for (c, snapped) in [
            (2 * n, content[axis].snapped_near),
            (2 * n + 1, content[axis].snapped_far),
        ] {
            let root = sets.find(c);
            value[root].get_or_insert(snapped);
        }
        for (i, child) in out.iter_mut().enumerate() {
            count(1);
            let mut edge = |e: usize| {
                let root = sets.find(e);
                *value[root].get_or_insert_with(|| snap(lowest[root], scale))
            };
            let near = edge(2 * i);
            let far = edge(2 * i + 1);
            child[axis].snapped_near = near;
            child[axis].snapped_far = far.max(near);
        }
    }
    out
}

/// Join every far edge (odd id) in `group` to every near edge (even id)
/// whose box overlaps its box by more than the tolerance on the other axis
/// (`across(edge)` is that range), so boxes meeting on this axis are side
/// by side rather than corner to corner.
///
/// A sweep in order of the ranges' starts: when a range starts, the open
/// ranges of the opposite kind that still reach past its start overlap it.
/// Once joined they are one set, so they are kept as a single entry with
/// their furthest end, which keeps the sweep `O(g log g)` for a group of `g`
/// edges even when all of them overlap.
fn join_overlapping(sets: &mut UnionFind, group: &[usize], across: impl Fn(usize) -> (f64, f64)) {
    if group.len() < 2 {
        return;
    }
    let eps = group
        .iter()
        .map(|&e| {
            let (a, b) = across(e);
            tolerance(a, b)
        })
        .fold(0.0, f64::max);
    let mut order: Vec<usize> = group.to_vec();
    order.sort_by(|&a, &b| {
        count(1);
        across(a).0.total_cmp(&across(b).0)
    });
    // Open ranges, near edges in [0] and far edges in [1]: (end, edge).
    let mut open: [Vec<(f64, usize)>; 2] = [Vec::new(), Vec::new()];
    for e in order {
        let (start, end) = across(e);
        if end - start <= eps {
            continue; // Overlaps nothing by more than the tolerance.
        }
        let kind = e % 2;
        let others = &mut open[1 - kind];
        others.retain(|&(other_end, _)| {
            count(1);
            other_end - start > eps
        });
        if !others.is_empty() {
            let mut reach = f64::NEG_INFINITY;
            for &(other_end, other) in others.iter() {
                count(1);
                sets.union(e, other);
                reach = reach.max(other_end);
            }
            others.clear();
            others.push((reach, e));
        }
        open[kind].push((end, e));
    }
}

/// Disjoint sets over edge ids.
struct UnionFind(Vec<usize>);

impl UnionFind {
    fn new(n: usize) -> Self {
        Self((0..n).collect())
    }
    fn find(&mut self, mut e: usize) -> usize {
        while self.0[e] != e {
            count(1);
            self.0[e] = self.0[self.0[e]];
            e = self.0[e];
        }
        e
    }
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use taffy::prelude::*;

    /// Device pixel of a snapped logical coordinate.
    fn px(v: f32, scale: f32) -> i64 {
        (f64::from(v) * f64::from(scale)).round() as i64
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn tenths(&mut self, max: u64) -> f32 {
            (self.next() % (max + 1)) as f32 / 10.0
        }
    }

    /// Lay out one flex container with taffy (unrounded, as the runtime
    /// does), place it at `origin` in window space, and snap its children.
    /// Returns the children's raw and snapped boxes.
    fn lay_out(container: Style, items: Vec<Style>, origin: (f64, f64), scale: f32) -> Vec<Box2> {
        let mut tree: TaffyTree<()> = TaffyTree::new();
        tree.disable_rounding();
        let ids: Vec<NodeId> = items
            .into_iter()
            .map(|s| tree.new_leaf(s).unwrap())
            .collect();
        let root = tree.new_with_children(container, &ids).unwrap();
        tree.compute_layout(root, Size::MAX_CONTENT).unwrap();
        let parent_layout = *tree.layout(root).unwrap();
        let axis = |near: f64, size: f32| Axis {
            near,
            far: near + f64::from(size),
            snapped_near: snap(near, scale),
            snapped_far: snap(near + f64::from(size), scale),
        };
        let parent = [
            axis(origin.0, parent_layout.size.width),
            axis(origin.1, parent_layout.size.height),
        ];
        let insets = [
            (
                parent_layout.padding.left + parent_layout.border.left,
                parent_layout.padding.right + parent_layout.border.right,
            ),
            (
                parent_layout.padding.top + parent_layout.border.top,
                parent_layout.padding.bottom + parent_layout.border.bottom,
            ),
        ];
        let content = content_box(&parent, insets, scale);
        let raw: Vec<[(f64, f64); 2]> = ids
            .iter()
            .map(|id| {
                let l = tree.layout(*id).unwrap();
                let x = origin.0 + f64::from(l.location.x);
                let y = origin.1 + f64::from(l.location.y);
                [
                    (x, x + f64::from(l.size.width)),
                    (y, y + f64::from(l.size.height)),
                ]
            })
            .collect();
        snap_children(&content, &raw, &vec![false; raw.len()], scale)
    }

    /// Every pair of boxes that touch in the raw layout (far edge within
    /// 2e-5 of the other's near edge, overlapping across) shares its device
    /// edge; no box is negative. Returns the number of contacts checked.
    fn check(boxes: &[Box2], scale: f32, case: &str) -> usize {
        let mut contacts = 0;
        for b in boxes {
            for axis in b {
                assert!(
                    axis.snapped_far >= axis.snapped_near,
                    "{case}: negative {b:?}"
                );
            }
        }
        for a in boxes {
            for b in boxes {
                for axis in 0..2 {
                    let other = 1 - axis;
                    let overlap = a[other].far.min(b[other].far) - a[other].near.max(b[other].near);
                    if std::ptr::eq(a, b)
                        || overlap <= 1e-4
                        || (a[axis].far - b[axis].near).abs() > 2e-5
                    {
                        continue;
                    }
                    contacts += 1;
                    assert_eq!(
                        px(a[axis].snapped_far, scale),
                        px(b[axis].snapped_near, scale),
                        "{case}: split contact on axis {axis}: {a:?} | {b:?}"
                    );
                }
            }
        }
        contacts
    }

    /// The flex arrangements the public builders cannot express (wrapped,
    /// reversed and absolutely positioned children, borders, gaps cancelled
    /// by negative margins) as well as the ones they can, with fractional
    /// leading margins and padding. Each container is placed so that one
    /// intended contact sits exactly on a half-device-pixel tie, and one
    /// `f32` step either side of it.
    #[test]
    fn contacts_share_one_device_edge_in_every_flex_arrangement() {
        let modes = [
            "ordinary",
            "leading-margin",
            "border",
            "gap-cancelled",
            "center",
            "end",
            "space-between",
            "wrap",
            "wrap-reverse",
            "row-reverse",
            "column-reverse",
            "absolute",
        ];
        let mut contacts = 0;
        for mode in modes {
            for seed in 0..48_u64 {
                let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) + 1);
                let column = mode == "column-reverse";
                let sizes: Vec<f32> = (0..4).map(|_| 0.1 + rng.tenths(80)).collect();
                let pad = 0.1 + rng.tenths(12);
                let gap = if mode == "gap-cancelled" { 0.37 } else { 0.0 };
                let mut items = Vec::new();
                let mut inset = 0.0_f32;
                for (i, &len) in sizes.iter().enumerate() {
                    let (w, h) = if column { (4.3, len) } else { (len, 4.3) };
                    let mut s = Style {
                        flex_shrink: 0.0,
                        size: Size {
                            width: length(w),
                            height: length(h),
                        },
                        ..Default::default()
                    };
                    let main_start = if mode == "leading-margin" && i == 0 {
                        0.1 + rng.tenths(9)
                    } else if mode == "gap-cancelled" && i > 0 {
                        -gap
                    } else {
                        0.0
                    };
                    if column {
                        s.margin.top = length(main_start);
                    } else {
                        s.margin.left = length(main_start);
                    }
                    if mode == "absolute" {
                        s.position = Position::Absolute;
                        s.inset.left = length(inset);
                        s.inset.top = length(0.0_f32);
                        inset += len;
                    }
                    items.push(s);
                }
                let total: f32 = sizes.iter().sum();
                let main = match mode {
                    "wrap" | "wrap-reverse" => total * 0.6 + 2.0 * pad,
                    "space-between" => total + 2.0 * pad,
                    _ => total + 13.7,
                };
                let border = if mode == "border" { 0.3_f32 } else { 0.0 };
                let container = Style {
                    flex_direction: match mode {
                        "row-reverse" => FlexDirection::RowReverse,
                        "column-reverse" => FlexDirection::ColumnReverse,
                        _ => FlexDirection::Row,
                    },
                    flex_wrap: match mode {
                        "wrap" => FlexWrap::Wrap,
                        "wrap-reverse" => FlexWrap::WrapReverse,
                        _ => FlexWrap::NoWrap,
                    },
                    justify_content: Some(match mode {
                        "center" => JustifyContent::CENTER,
                        "end" => JustifyContent::END,
                        "space-between" => JustifyContent::SPACE_BETWEEN,
                        _ => JustifyContent::FLEX_START,
                    }),
                    align_content: Some(AlignContent::FLEX_START),
                    padding: Rect {
                        left: length(pad),
                        right: length(pad),
                        top: length(pad),
                        bottom: length(pad),
                    },
                    border: Rect {
                        left: length(border),
                        right: length(border),
                        top: length(border),
                        bottom: length(border),
                    },
                    gap: Size {
                        width: length(gap),
                        height: length(0.0_f32),
                    },
                    size: if column {
                        Size {
                            width: length(32.0_f32),
                            height: length(main),
                        }
                    } else {
                        Size {
                            width: length(main),
                            height: length(32.0_f32),
                        }
                    },
                    ..Default::default()
                };
                for scale in [1.25_f32, 1.5, 1.75, 2.0, 3.0] {
                    // Find the first contact at the origin, then move the
                    // container so that contact sits on a tie (and one f32
                    // step either side).
                    let probe = lay_out(container.clone(), items.clone(), (0.0, 0.0), scale);
                    let axis = usize::from(column);
                    let edge = probe
                        .iter()
                        .map(|b| b[axis].far)
                        .find(|&far| probe.iter().any(|b| (b[axis].near - far).abs() < 2e-5))
                        .unwrap_or(probe[0][axis].far);
                    let tie = ((edge * f64::from(scale)).ceil() + 0.5) / f64::from(scale);
                    let offset = (tie - edge) as f32;
                    for step in [-1_i64, 0, 1] {
                        let shifted = f32::from_bits((offset.to_bits() as i64 + step) as u32);
                        let origin = if column {
                            (0.3, f64::from(shifted))
                        } else {
                            (f64::from(shifted), 0.3)
                        };
                        let boxes = lay_out(container.clone(), items.clone(), origin, scale);
                        let case = format!("{mode} seed {seed} scale {scale} step {step}");
                        contacts += check(&boxes, scale, &case);
                    }
                }
            }
        }
        assert!(contacts > 5_000, "only {contacts} contacts were exercised");
    }

    /// Astra: a zero-width child at the end of a short row received a
    /// negative width. Zero stays zero.
    #[test]
    fn a_zero_size_child_never_gets_a_negative_size() {
        for scale in [1.25_f32, 1.5, 2.0] {
            for origin in [0.1_f64, 0.3, 0.75] {
                let parent = [
                    Axis {
                        near: origin,
                        far: origin + 2.7,
                        snapped_near: snap(origin, scale),
                        snapped_far: snap(origin + 2.7, scale),
                    },
                    Axis {
                        near: 0.0,
                        far: 8.0,
                        snapped_near: 0.0,
                        snapped_far: 8.0,
                    },
                ];
                let end = origin + 2.7;
                // Slightly off the parent edge, as taffy's end alignment
                // computes it.
                let raw = [[(end + 1e-6, end + 1e-6), (0.0, 8.0)]];
                let boxes = snap_children(&parent, &raw, &[false], scale);
                assert!(boxes[0][0].snapped_far >= boxes[0][0].snapped_near);
                assert_eq!(boxes[0][0].snapped_far, boxes[0][0].snapped_near);
            }
        }
    }
}
