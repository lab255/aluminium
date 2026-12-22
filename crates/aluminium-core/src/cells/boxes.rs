//! Box drawing and block characters as geometry (`WAVE6.md` §6.5).
//!
//! Every native backend draws U+2500 to U+259F from [`box_glyph`] rather
//! than from the font, so lines join on every platform at every scale:
//!
//! - every edge of every [`BoxPart::Rect`] is on a whole device pixel;
//! - a stroke's thickness depends only on the cell, never on the glyph:
//!   light is `max(1, round(height / 16))` device pixels, heavy twice
//!   light, double two light strokes with a light gap;
//! - a stroke of a given weight sits at the same place in every glyph
//!   (its start is the floor of the centred position), and an arm reaches
//!   the cell's edge exactly, so `─┼┐` side by side meet with no gap, no
//!   overlap and no step;
//! - a junction's arms overlap its centre, so there is no notch;
//! - halves, eighths and quadrants split the cell at rounded device
//!   pixels, so complementary blocks (`▀▄`, `▌▐`, `▘▟`, …) tile it.
//!
//! Work is done in whole device pixels and returned in points from the
//! cell's top-left.

use crate::protocol::CellMetrics;

/// A cell's box in points and the window's backing scale. The width and
/// height are whole device pixels at `scale` (`CellMetrics` promises it);
/// anything else is rounded to the nearest pixel.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct BoxCell {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

impl BoxCell {
    pub const fn new(width: f32, height: f32, scale: f32) -> Self {
        Self {
            width,
            height,
            scale,
        }
    }

    /// The cell of a grid's metrics at the window's scale.
    pub const fn from_metrics(metrics: &CellMetrics, scale: f32) -> Self {
        Self::new(metrics.width, metrics.height, scale)
    }
}

/// Which quarter of its circle a [`BoxPart::Arc`] draws, in a y-down
/// space: `TopLeft` runs from the circle's leftmost point to its topmost.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Quarter {
    TopLeft,
    TopRight,
    BottomRight,
    BottomLeft,
}

/// One piece of a box glyph, in points from the cell's top-left. A
/// backend fills every part in the cell's foreground colour and clips to
/// the cell.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BoxPart {
    /// A filled rectangle whose edges are all on device pixels. `alpha`
    /// is 1.0 except for the shades `░▒▓` (0.25, 0.5, 0.75), which the
    /// backend draws as the foreground at that opacity.
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        alpha: f32,
    },
    /// A quarter circle stroked with butt ends (`╭╮╯╰`): centre, radius to
    /// the stroke's middle, and the stroke's width. Its two ends meet the
    /// light lines at the cell's edges (or a [`BoxPart::Rect`] that carries
    /// the line on to the edge), with the same position and width.
    Arc {
        cx: f32,
        cy: f32,
        radius: f32,
        quarter: Quarter,
        width: f32,
    },
    /// A straight stroke from one corner of the cell to another (`╱╲╳`),
    /// with butt ends; clipped to the cell it meets its neighbours' at the
    /// corners.
    Diagonal {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width: f32,
    },
}

/// The geometry of a box drawing or block character (U+2500 to U+259F)
/// in `cell`; empty for any other character, or a cell under one device
/// pixel.
pub fn box_glyph(c: char, cell: BoxCell) -> Vec<BoxPart> {
    let Some(px) = Px::new(cell) else {
        return Vec::new();
    };
    let code = c as u32;
    if !(0x2500..=0x259F).contains(&code) {
        return Vec::new();
    }
    let mut out = Out::new(cell.scale);
    match code {
        0x2504..=0x250B | 0x254C..=0x254F => {
            let (n, horizontal, weight) = dash_kind(code);
            for r in dashes(&px, n, horizontal, weight) {
                out.rect(r, 1.0);
            }
        }
        0x256D..=0x2570 => arc(&px, code, &mut out),
        0x2571..=0x2573 => {
            let width = px.light as f32 / cell.scale;
            let (w, h) = (cell_w(&px, cell.scale), cell_h(&px, cell.scale));
            if code != 0x2572 {
                out.parts.push(BoxPart::Diagonal {
                    x0: 0.0,
                    y0: h,
                    x1: w,
                    y1: 0.0,
                    width,
                });
            }
            if code != 0x2571 {
                out.parts.push(BoxPart::Diagonal {
                    x0: 0.0,
                    y0: 0.0,
                    x1: w,
                    y1: h,
                    width,
                });
            }
        }
        0x2500..=0x257F => {
            let a = arms(code).expect("every other line glyph has arms");
            let (fills, clears) = lines(&px, a);
            for r in merge(&px, &fills, &clears) {
                out.rect(r, 1.0);
            }
        }
        _ => block(&px, code, &mut out),
    }
    out.parts
}

fn cell_w(px: &Px, scale: f32) -> f32 {
    px.w as f32 / scale
}

fn cell_h(px: &Px, scale: f32) -> f32 {
    px.h as f32 / scale
}

/// A stroke's weight.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Weight {
    None,
    Light,
    Heavy,
    Double,
}

/// The four arms of a line glyph.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Arms {
    up: Weight,
    right: Weight,
    down: Weight,
    left: Weight,
}

/// The arms of U+2500 to U+257F, `None` for the dashes, arcs and
/// diagonals.
fn arms(code: u32) -> Option<Arms> {
    use Weight::{Double as D, Heavy as H, Light as L, None as N};
    // Up, right, down, left.
    let (up, right, down, left) = match code {
        0x2500 => (N, L, N, L),
        0x2501 => (N, H, N, H),
        0x2502 => (L, N, L, N),
        0x2503 => (H, N, H, N),
        0x250C => (N, L, L, N),
        0x250D => (N, H, L, N),
        0x250E => (N, L, H, N),
        0x250F => (N, H, H, N),
        0x2510 => (N, N, L, L),
        0x2511 => (N, N, L, H),
        0x2512 => (N, N, H, L),
        0x2513 => (N, N, H, H),
        0x2514 => (L, L, N, N),
        0x2515 => (L, H, N, N),
        0x2516 => (H, L, N, N),
        0x2517 => (H, H, N, N),
        0x2518 => (L, N, N, L),
        0x2519 => (L, N, N, H),
        0x251A => (H, N, N, L),
        0x251B => (H, N, N, H),
        0x251C => (L, L, L, N),
        0x251D => (L, H, L, N),
        0x251E => (H, L, L, N),
        0x251F => (L, L, H, N),
        0x2520 => (H, L, H, N),
        0x2521 => (H, H, L, N),
        0x2522 => (L, H, H, N),
        0x2523 => (H, H, H, N),
        0x2524 => (L, N, L, L),
        0x2525 => (L, N, L, H),
        0x2526 => (H, N, L, L),
        0x2527 => (L, N, H, L),
        0x2528 => (H, N, H, L),
        0x2529 => (H, N, L, H),
        0x252A => (L, N, H, H),
        0x252B => (H, N, H, H),
        0x252C => (N, L, L, L),
        0x252D => (N, L, L, H),
        0x252E => (N, H, L, L),
        0x252F => (N, H, L, H),
        0x2530 => (N, L, H, L),
        0x2531 => (N, L, H, H),
        0x2532 => (N, H, H, L),
        0x2533 => (N, H, H, H),
        0x2534 => (L, L, N, L),
        0x2535 => (L, L, N, H),
        0x2536 => (L, H, N, L),
        0x2537 => (L, H, N, H),
        0x2538 => (H, L, N, L),
        0x2539 => (H, L, N, H),
        0x253A => (H, H, N, L),
        0x253B => (H, H, N, H),
        0x253C => (L, L, L, L),
        0x253D => (L, L, L, H),
        0x253E => (L, H, L, L),
        0x253F => (L, H, L, H),
        0x2540 => (H, L, L, L),
        0x2541 => (L, L, H, L),
        0x2542 => (H, L, H, L),
        0x2543 => (H, L, L, H),
        0x2544 => (H, H, L, L),
        0x2545 => (L, L, H, H),
        0x2546 => (L, H, H, L),
        0x2547 => (H, H, L, H),
        0x2548 => (L, H, H, H),
        0x2549 => (H, L, H, H),
        0x254A => (H, H, H, L),
        0x254B => (H, H, H, H),
        0x2550 => (N, D, N, D),
        0x2551 => (D, N, D, N),
        0x2552 => (N, D, L, N),
        0x2553 => (N, L, D, N),
        0x2554 => (N, D, D, N),
        0x2555 => (N, N, L, D),
        0x2556 => (N, N, D, L),
        0x2557 => (N, N, D, D),
        0x2558 => (L, D, N, N),
        0x2559 => (D, L, N, N),
        0x255A => (D, D, N, N),
        0x255B => (L, N, N, D),
        0x255C => (D, N, N, L),
        0x255D => (D, N, N, D),
        0x255E => (L, D, L, N),
        0x255F => (D, L, D, N),
        0x2560 => (D, D, D, N),
        0x2561 => (L, N, L, D),
        0x2562 => (D, N, D, L),
        0x2563 => (D, N, D, D),
        0x2564 => (N, D, L, D),
        0x2565 => (N, L, D, L),
        0x2566 => (N, D, D, D),
        0x2567 => (L, D, N, D),
        0x2568 => (D, L, N, L),
        0x2569 => (D, D, N, D),
        0x256A => (L, D, L, D),
        0x256B => (D, L, D, L),
        0x256C => (D, D, D, D),
        0x2574 => (N, N, N, L),
        0x2575 => (L, N, N, N),
        0x2576 => (N, L, N, N),
        0x2577 => (N, N, L, N),
        0x2578 => (N, N, N, H),
        0x2579 => (H, N, N, N),
        0x257A => (N, H, N, N),
        0x257B => (N, N, H, N),
        0x257C => (N, H, N, L),
        0x257D => (L, N, H, N),
        0x257E => (N, L, N, H),
        0x257F => (H, N, L, N),
        _ => return None,
    };
    Some(Arms {
        up,
        right,
        down,
        left,
    })
}

/// A rectangle in device pixels, `[x0, x1) × [y0, y1)`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct R {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

const fn r(x0: i32, y0: i32, x1: i32, y1: i32) -> R {
    R { x0, y0, x1, y1 }
}

/// The cell in device pixels and its stroke thicknesses.
struct Px {
    w: i32,
    h: i32,
    light: i32,
    heavy: i32,
}

impl Px {
    fn new(cell: BoxCell) -> Option<Self> {
        let BoxCell {
            width,
            height,
            scale,
        } = cell;
        if !(width.is_finite() && height.is_finite() && scale.is_finite() && scale > 0.0) {
            return None;
        }
        let w = (width * scale).round();
        let h = (height * scale).round();
        if !(1.0..=1_000_000.0).contains(&w) || !(1.0..=1_000_000.0).contains(&h) {
            return None;
        }
        let (w, h) = (w as i32, h as i32);
        let light = ((h + 8) / 16).max(1);
        Some(Self {
            w,
            h,
            light,
            heavy: light * 2,
        })
    }

    fn thick(&self, weight: Weight) -> i32 {
        match weight {
            Weight::None => 0,
            Weight::Light => self.light,
            Weight::Heavy => self.heavy,
            Weight::Double => self.light * 3,
        }
    }

    /// The left edge of a vertical stroke `t` wide, centred (floor).
    fn vstart(&self, t: i32) -> i32 {
        (self.w - t).div_euclid(2).max(0)
    }

    /// The top edge of a horizontal stroke `t` high, centred (floor).
    fn hstart(&self, t: i32) -> i32 {
        (self.h - t).div_euclid(2).max(0)
    }
}

/// The rectangles to fill and then to clear for a line glyph. A double
/// arm fills its whole band (two lines and the gap) and clears the gap.
fn lines(px: &Px, a: Arms) -> (Vec<R>, Vec<R>) {
    use Weight::{Double as D, None as N};
    let (w, h, l) = (px.w, px.h, px.light);
    let tv = px.thick(a.up).max(px.thick(a.down));
    let th = px.thick(a.left).max(px.thick(a.right));
    // The centre's span across each axis: an arm runs on to its far side.
    let (cx0, cx1) = if tv > 0 {
        (px.vstart(tv), px.vstart(tv) + tv)
    } else {
        (w / 2, w / 2)
    };
    let (cy0, cy1) = if th > 0 {
        (px.hstart(th), px.hstart(th) + th)
    } else {
        (h / 2, h / 2)
    };
    // Where the lines of a double band start.
    let e = px.vstart(3 * l);
    let d = px.hstart(3 * l);
    let v_through = a.up == D && a.down == D;
    let h_through = a.left == D && a.right == D;

    let mut fills = Vec::new();
    let mut clears = Vec::new();

    if a.left != N {
        let t = px.thick(a.left);
        let y = px.hstart(t);
        // A single arm off one side of a through double stops at its near
        // line (`╢`); otherwise it crosses to the far side (`╖`, `╫`).
        let end = if a.left != D && v_through && a.right == N {
            e + l
        } else {
            cx1
        };
        fills.push(r(0, y, end, y + t));
    }
    if a.right != N {
        let t = px.thick(a.right);
        let y = px.hstart(t);
        let start = if a.right != D && v_through && a.left == N {
            e + 2 * l
        } else {
            cx0
        };
        fills.push(r(start, y, w, y + t));
    }
    if a.up != N {
        let t = px.thick(a.up);
        let x = px.vstart(t);
        let end = if a.up != D && h_through && a.down == N {
            d + l
        } else {
            cy1
        };
        fills.push(r(x, 0, x + t, end));
    }
    if a.down != N {
        let t = px.thick(a.down);
        let x = px.vstart(t);
        let start = if a.down != D && h_through && a.up == N {
            d + 2 * l
        } else {
            cy0
        };
        fills.push(r(x, start, x + t, h));
    }

    // The gap of a horizontal double, broken where a vertical crosses it.
    if a.left == D || a.right == D {
        let (left_end, right_start) = if a.up == D || a.down == D {
            (e + 2 * l, e + l)
        } else if tv > 0 && !(h_through && (a.up == N || a.down == N)) {
            (px.vstart(tv), px.vstart(tv) + tv)
        } else {
            (w, 0)
        };
        if a.left == D {
            clears.push(r(0, d + l, left_end, d + 2 * l));
        }
        if a.right == D {
            clears.push(r(right_start, d + l, w, d + 2 * l));
        }
    }
    // The gap of a vertical double, likewise.
    if a.up == D || a.down == D {
        let (up_end, down_start) = if a.left == D || a.right == D {
            (d + 2 * l, d + l)
        } else if th > 0 && !(v_through && (a.left == N || a.right == N)) {
            (px.hstart(th), px.hstart(th) + th)
        } else {
            (h, 0)
        };
        if a.up == D {
            clears.push(r(e + l, 0, e + 2 * l, up_end));
        }
        if a.down == D {
            clears.push(r(e + l, down_start, e + 2 * l, h));
        }
    }
    (fills, clears)
}

/// The union of `fills` less the union of `clears`, clipped to the cell,
/// as disjoint rectangles: rows of a grid on every rectangle's edges,
/// with equal runs in neighbouring rows merged.
fn merge(px: &Px, fills: &[R], clears: &[R]) -> Vec<R> {
    let clip = |q: &R| {
        r(
            q.x0.clamp(0, px.w),
            q.y0.clamp(0, px.h),
            q.x1.clamp(0, px.w),
            q.y1.clamp(0, px.h),
        )
    };
    let fills: Vec<R> = fills.iter().map(clip).collect();
    let clears: Vec<R> = clears.iter().map(clip).collect();
    let mut xs = vec![0, px.w];
    let mut ys = vec![0, px.h];
    for q in fills.iter().chain(&clears) {
        xs.extend([q.x0, q.x1]);
        ys.extend([q.y0, q.y1]);
    }
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();
    let inside = |q: &R, x: i32, y: i32| q.x0 <= x && x < q.x1 && q.y0 <= y && y < q.y1;

    let mut done = Vec::new();
    // Rectangles still growing down: the run they cover.
    let mut open: Vec<R> = Vec::new();
    for row in ys.windows(2) {
        let (y0, y1) = (row[0], row[1]);
        let mut runs: Vec<(i32, i32)> = Vec::new();
        for col in xs.windows(2) {
            let (x0, x1) = (col[0], col[1]);
            let on = fills.iter().any(|q| inside(q, x0, y0))
                && !clears.iter().any(|q| inside(q, x0, y0));
            if on {
                match runs.last_mut() {
                    Some(last) if last.1 == x0 => last.1 = x1,
                    _ => runs.push((x0, x1)),
                }
            }
        }
        let mut next = Vec::new();
        for (x0, x1) in runs {
            if let Some(i) = open
                .iter()
                .position(|q| q.x0 == x0 && q.x1 == x1 && q.y1 == y0)
            {
                let mut q = open.swap_remove(i);
                q.y1 = y1;
                next.push(q);
            } else {
                next.push(r(x0, y0, x1, y1));
            }
        }
        done.append(&mut open);
        open = next;
    }
    done.append(&mut open);
    done.sort_by_key(|q| (q.y0, q.x0));
    done
}

/// The dash count, direction and weight of the dashed lines.
fn dash_kind(code: u32) -> (i32, bool, Weight) {
    let weight = if code.is_multiple_of(2) {
        Weight::Light
    } else {
        Weight::Heavy
    };
    match code {
        0x2504 | 0x2505 => (3, true, weight),
        0x2506 | 0x2507 => (3, false, weight),
        0x2508 | 0x2509 => (4, true, weight),
        0x250A | 0x250B => (4, false, weight),
        0x254C | 0x254D => (2, true, weight),
        _ => (2, false, weight),
    }
}

/// `n` dashes along the cell's centre line: the cell is split into `n`
/// segments at rounded pixels, and each is a dash with a gap split
/// between its two ends, so the rhythm carries on into the next cell.
fn dashes(px: &Px, n: i32, horizontal: bool, weight: Weight) -> Vec<R> {
    let t = px.thick(weight);
    let len = if horizontal { px.w } else { px.h };
    let mut out = Vec::new();
    for i in 0..n {
        let s0 = div_round(len * i, n);
        let s1 = div_round(len * (i + 1), n);
        let seg = s1 - s0;
        let gap = if seg >= 2 { ((seg + 2) / 4).max(1) } else { 0 };
        let a = s0 + gap / 2;
        let b = s1 - (gap - gap / 2);
        if b <= a {
            continue;
        }
        out.push(if horizontal {
            let y = px.hstart(t);
            r(a, y, b, y + t)
        } else {
            let x = px.vstart(t);
            r(x, a, x + t, b)
        });
    }
    out
}

/// `a / b` rounded half up, for non-negative `a` and positive `b`.
fn div_round(a: i32, b: i32) -> i32 {
    (2 * a + b) / (2 * b)
}

/// `╭╮╯╰`: a quarter circle from the light horizontal line to the light
/// vertical one, with straight light lines on to whichever edge the arc
/// does not reach. All in half pixels while working, since a light line's
/// middle is on a half pixel when it is an odd number of pixels wide.
fn arc(px: &Px, code: u32, out: &mut Out) {
    let l = px.light;
    let (vs, hs) = (px.vstart(l), px.hstart(l));
    // The middles of the light lines, doubled.
    let mx = 2 * vs + l;
    let my = 2 * hs + l;
    let (w2, h2) = (2 * px.w, 2 * px.h);
    let (to_right, to_down) = match code {
        0x256D => (true, true),
        0x256E => (false, true),
        0x256F => (false, false),
        _ => (true, false),
    };
    let reach_x = if to_right { w2 - mx } else { mx };
    let reach_y = if to_down { h2 - my } else { my };
    let r2 = reach_x.min(reach_y);
    let sx = if to_right { 1 } else { -1 };
    let sy = if to_down { 1 } else { -1 };
    let (cx2, cy2) = (mx + sx * r2, my + sy * r2);
    let quarter = match (to_right, to_down) {
        (true, true) => Quarter::TopLeft,
        (false, true) => Quarter::TopRight,
        (false, false) => Quarter::BottomRight,
        (true, false) => Quarter::BottomLeft,
    };
    let s = out.scale;
    out.parts.push(BoxPart::Arc {
        cx: cx2 as f32 / 2.0 / s,
        cy: cy2 as f32 / 2.0 / s,
        radius: r2 as f32 / 2.0 / s,
        quarter,
        width: l as f32 / s,
    });
    // The arc ends at x = cx (on the horizontal line) and y = cy (on the
    // vertical one); both are whole pixels (see the tests).
    let (cx, cy) = (cx2 / 2, cy2 / 2);
    let horizontal = if to_right {
        r(cx, hs, px.w, hs + l)
    } else {
        r(0, hs, cx, hs + l)
    };
    let vertical = if to_down {
        r(vs, cy, vs + l, px.h)
    } else {
        r(vs, 0, vs + l, cy)
    };
    for q in [horizontal, vertical] {
        if q.x1 > q.x0 && q.y1 > q.y0 {
            out.rect(q, 1.0);
        }
    }
}

/// U+2580 to U+259F: halves, eighths, shades and quadrants.
fn block(px: &Px, code: u32, out: &mut Out) {
    let (w, h) = (px.w, px.h);
    // The k-th eighth line from the top or the left.
    let ey = |k: i32| div_round(h * k, 8);
    let ex = |k: i32| div_round(w * k, 8);
    let full = r(0, 0, w, h);
    let (mx, my) = (ex(4), ey(4));
    let quads = |ul: bool, ur: bool, ll: bool, lr: bool| {
        [
            (ul, r(0, 0, mx, my)),
            (ur, r(mx, 0, w, my)),
            (ll, r(0, my, mx, h)),
            (lr, r(mx, my, w, h)),
        ]
        .into_iter()
        .filter_map(|(on, q)| on.then_some(q))
        .collect::<Vec<_>>()
    };
    let (rects, alpha): (Vec<R>, f32) = match code {
        0x2580 => (vec![r(0, 0, w, ey(4))], 1.0),
        // Lower one to eight eighths.
        0x2581..=0x2588 => {
            let n = (code - 0x2580) as i32;
            (vec![r(0, ey(8 - n), w, h)], 1.0)
        }
        // Left seven to one eighths.
        0x2589..=0x258F => {
            let n = (0x2590 - code) as i32;
            (vec![r(0, 0, ex(n), h)], 1.0)
        }
        0x2590 => (vec![r(ex(4), 0, w, h)], 1.0),
        0x2591 => (vec![full], 0.25),
        0x2592 => (vec![full], 0.5),
        0x2593 => (vec![full], 0.75),
        0x2594 => (vec![r(0, 0, w, ey(1))], 1.0),
        0x2595 => (vec![r(ex(7), 0, w, h)], 1.0),
        0x2596 => (quads(false, false, true, false), 1.0),
        0x2597 => (quads(false, false, false, true), 1.0),
        0x2598 => (quads(true, false, false, false), 1.0),
        0x2599 => (quads(true, false, true, true), 1.0),
        0x259A => (quads(true, false, false, true), 1.0),
        0x259B => (quads(true, true, true, false), 1.0),
        0x259C => (quads(true, true, false, true), 1.0),
        0x259D => (quads(false, true, false, false), 1.0),
        0x259E => (quads(false, true, true, false), 1.0),
        _ => (quads(false, true, true, true), 1.0),
    };
    for q in rects {
        if q.x1 > q.x0 && q.y1 > q.y0 {
            out.rect(q, alpha);
        }
    }
}

/// The parts being built, in points.
struct Out {
    scale: f32,
    parts: Vec<BoxPart>,
}

impl Out {
    fn new(scale: f32) -> Self {
        Self {
            scale,
            parts: Vec::new(),
        }
    }

    fn rect(&mut self, q: R, alpha: f32) {
        let s = self.scale;
        self.parts.push(BoxPart::Rect {
            x: q.x0 as f32 / s,
            y: q.y0 as f32 / s,
            width: (q.x1 - q.x0) as f32 / s,
            height: (q.y1 - q.y0) as f32 / s,
            alpha,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cells of §6.9: whole device pixels at 1×, 1.25×, 1.5× and 2×,
    /// and 3× with a third-of-a-point width.
    fn cells() -> Vec<BoxCell> {
        vec![
            BoxCell::new(8.0, 17.0, 1.0),
            BoxCell::new(11.0 / 1.25, 21.0 / 1.25, 1.25),
            BoxCell::new(13.0 / 1.5, 26.0 / 1.5, 1.5),
            BoxCell::new(8.5, 17.0, 2.0),
            BoxCell::new(25.0 / 3.0, 50.0 / 3.0, 3.0),
            // Odd and even sizes both ways, and a wide light line.
            BoxCell::new(9.0, 16.0, 1.0),
            BoxCell::new(10.0, 18.0, 2.0),
        ]
    }

    fn all_chars() -> impl Iterator<Item = char> {
        (0x2500..=0x259F).map(|u| char::from_u32(u).unwrap())
    }

    /// A value in points as whole device pixels, failing if it is not one.
    fn dev(v: f32, scale: f32, what: &str) -> i64 {
        let p = v * scale;
        let rounded = p.round();
        assert!(
            (p - rounded).abs() < 1e-3,
            "{what}: {v} pt × {scale} = {p} is not on a device pixel"
        );
        rounded as i64
    }

    /// A glyph's rectangles in device pixels `(x0, y0, x1, y1, alpha)`.
    fn rects(c: char, cell: BoxCell) -> Vec<(i64, i64, i64, i64)> {
        box_glyph(c, cell)
            .into_iter()
            .filter_map(|p| match p {
                BoxPart::Rect {
                    x,
                    y,
                    width,
                    height,
                    ..
                } => {
                    let s = cell.scale;
                    let what = format!("{c} U+{:04X} at {cell:?}", c as u32);
                    let x0 = dev(x, s, &what);
                    let y0 = dev(y, s, &what);
                    let x1 = dev(x + width, s, &what);
                    let y1 = dev(y + height, s, &what);
                    Some((x0, y0, x1, y1))
                }
                _ => None,
            })
            .collect()
    }

    fn size(cell: BoxCell) -> (i64, i64) {
        (
            (cell.width * cell.scale).round() as i64,
            (cell.height * cell.scale).round() as i64,
        )
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Edge {
        Left,
        Right,
        Top,
        Bottom,
    }

    /// The union of the spans where a glyph's rectangles touch `edge`.
    fn edge_spans(c: char, cell: BoxCell, edge: Edge) -> Vec<(i64, i64)> {
        let (w, h) = size(cell);
        let mut spans: Vec<(i64, i64)> = rects(c, cell)
            .into_iter()
            .filter_map(|(x0, y0, x1, y1)| match edge {
                Edge::Left => (x0 == 0).then_some((y0, y1)),
                Edge::Right => (x1 == w).then_some((y0, y1)),
                Edge::Top => (y0 == 0).then_some((x0, x1)),
                Edge::Bottom => (y1 == h).then_some((x0, x1)),
            })
            .collect();
        spans.sort_unstable();
        let mut merged: Vec<(i64, i64)> = Vec::new();
        for (a, b) in spans {
            match merged.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        merged
    }

    /// Per pixel, how many of the rectangles cover it.
    fn coverage(cell: BoxCell, rs: &[(i64, i64, i64, i64)]) -> Vec<u32> {
        let (w, h) = size(cell);
        let mut grid = vec![0u32; (w * h) as usize];
        for &(x0, y0, x1, y1) in rs {
            for y in y0..y1 {
                for x in x0..x1 {
                    grid[(y * w + x) as usize] += 1;
                }
            }
        }
        grid
    }

    #[test]
    fn every_rect_edge_is_on_a_device_pixel_and_inside_the_cell() {
        for cell in cells() {
            let (w, h) = size(cell);
            for c in all_chars() {
                for (x0, y0, x1, y1) in rects(c, cell) {
                    assert!(
                        0 <= x0 && x0 < x1 && x1 <= w && 0 <= y0 && y0 < y1 && y1 <= h,
                        "{c} at {cell:?}: ({x0}, {y0})–({x1}, {y1}) is empty or outside {w}×{h}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_glyphs_rects_do_not_overlap() {
        for cell in cells() {
            for c in all_chars() {
                let rs = rects(c, cell);
                assert!(
                    coverage(cell, &rs).iter().all(|&n| n <= 1),
                    "{c} at {cell:?} overlaps itself"
                );
            }
        }
    }

    #[test]
    fn every_box_char_has_geometry_and_nothing_else_does() {
        for cell in cells() {
            for c in all_chars() {
                assert!(!box_glyph(c, cell).is_empty(), "{c} U+{:04X}", c as u32);
            }
            for c in ['a', ' ', '\u{24FF}', '\u{25A0}', '█'] {
                let parts = box_glyph(c, cell);
                assert_eq!(parts.is_empty(), c != '█', "{c}");
            }
        }
        assert!(box_glyph('─', BoxCell::new(0.0, 17.0, 1.0)).is_empty());
        assert!(box_glyph('─', BoxCell::new(8.0, 17.0, f32::NAN)).is_empty());
    }

    /// The weight of each arm of every glyph with arms, from the table.
    fn line_glyphs() -> Vec<(char, Arms)> {
        all_chars()
            .filter_map(|c| arms(c as u32).map(|a| (c, a)))
            .collect()
    }

    #[test]
    fn arms_reach_the_edge_exactly_where_the_glyph_has_one() {
        for cell in cells() {
            for (c, a) in line_glyphs() {
                for (edge, weight) in [
                    (Edge::Left, a.left),
                    (Edge::Right, a.right),
                    (Edge::Top, a.up),
                    (Edge::Bottom, a.down),
                ] {
                    let spans = edge_spans(c, cell, edge);
                    let want = match weight {
                        Weight::None => 0,
                        Weight::Double => 2,
                        _ => 1,
                    };
                    assert_eq!(spans.len(), want, "{c} {edge:?} at {cell:?}: {spans:?}");
                }
            }
        }
    }

    #[test]
    fn horizontal_neighbours_meet_at_the_shared_edge() {
        let glyphs = line_glyphs();
        for cell in cells() {
            let mut checked = 0;
            for &(left, la) in &glyphs {
                for &(right, ra) in &glyphs {
                    if la.right == Weight::None || la.right != ra.left {
                        continue;
                    }
                    let a = edge_spans(left, cell, Edge::Right);
                    let b = edge_spans(right, cell, Edge::Left);
                    assert!(!a.is_empty(), "{left}{right} at {cell:?}");
                    assert_eq!(a, b, "{left}{right} at {cell:?}");
                    checked += 1;
                }
            }
            assert!(checked > 1000, "only {checked} pairs");
        }
    }

    #[test]
    fn vertical_neighbours_meet_at_the_shared_edge() {
        let glyphs = line_glyphs();
        for cell in cells() {
            let mut checked = 0;
            for &(top, ta) in &glyphs {
                for &(bottom, ba) in &glyphs {
                    if ta.down == Weight::None || ta.down != ba.up {
                        continue;
                    }
                    let a = edge_spans(top, cell, Edge::Bottom);
                    let b = edge_spans(bottom, cell, Edge::Top);
                    assert!(!a.is_empty(), "{top}/{bottom} at {cell:?}");
                    assert_eq!(a, b, "{top}/{bottom} at {cell:?}");
                    checked += 1;
                }
            }
            assert!(checked > 1000, "only {checked} pairs");
        }
    }

    #[test]
    fn named_neighbours_line_up() {
        // The examples of §6.5, spelled out: ─┼┐, ━╋┓, ═╬╗ and down.
        for cell in cells() {
            for row in ["─┼┐", "━╋┓", "═╬╗", "╔╦╗", "├─┤", "╞═╡", "╟─╢"]
            {
                let cs: Vec<char> = row.chars().collect();
                for pair in cs.windows(2) {
                    let a = edge_spans(pair[0], cell, Edge::Right);
                    let b = edge_spans(pair[1], cell, Edge::Left);
                    assert!(!a.is_empty());
                    assert_eq!(a, b, "{}{} at {cell:?}", pair[0], pair[1]);
                }
            }
            for col in ["│┼┘", "┃╋┛", "║╬╝", "╔╠╚", "┬│┴"] {
                let cs: Vec<char> = col.chars().collect();
                for pair in cs.windows(2) {
                    let a = edge_spans(pair[0], cell, Edge::Bottom);
                    let b = edge_spans(pair[1], cell, Edge::Top);
                    assert!(!a.is_empty());
                    assert_eq!(a, b, "{}/{} at {cell:?}", pair[0], pair[1]);
                }
            }
        }
    }

    #[test]
    fn a_junction_has_no_notch() {
        // A corner or tee covers the square where its arms meet.
        for cell in cells() {
            let (w, _) = size(cell);
            for c in [
                '┐', '┏', '┼', '╋', '┟', '┍', '╔', '╬', '╠', '╦', '╒', '╓', '╟', '╢', '╤', '╧',
                '╞', '╥', '╫', '╪',
            ] {
                let rs = rects(c, cell);
                let cov = coverage(cell, &rs);
                // Flood fill (4-connected, so a corner touching only
                // diagonally is a notch) finds each separate line once: a
                // single line's arms are one piece; a double's lines are
                // apart, and a single arm off a through double meets only
                // its near line (`╟`) while one that crosses joins both.
                let lines = match c {
                    '╔' | '╟' | '╢' | '╤' | '╧' => 2,
                    '╬' => 4,
                    '╠' | '╦' => 3,
                    _ => 1,
                };
                assert_eq!(components(&cov, w), lines, "{c} at {cell:?}");
            }
        }
    }

    /// The number of 4-connected regions of covered pixels.
    fn components(cov: &[u32], w: i64) -> usize {
        let w = w as usize;
        let mut seen = vec![false; cov.len()];
        let mut count = 0;
        for start in 0..cov.len() {
            if cov[start] == 0 || seen[start] {
                continue;
            }
            count += 1;
            let mut stack = vec![start];
            seen[start] = true;
            while let Some(i) = stack.pop() {
                let (x, y) = (i % w, i / w);
                let mut near = Vec::new();
                if x > 0 {
                    near.push(i - 1);
                }
                if x + 1 < w {
                    near.push(i + 1);
                }
                if y > 0 {
                    near.push(i - w);
                }
                if i + w < cov.len() {
                    near.push(i + w);
                }
                for j in near {
                    if cov[j] > 0 && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        count
    }

    #[test]
    fn strokes_have_one_thickness_per_weight() {
        for cell in cells() {
            let (_, h) = size(cell);
            let light = ((h + 8) / 16).max(1);
            // A centred stroke starts at the floor of its centred place.
            let (w, _) = size(cell);
            assert_eq!(edge_spans('─', cell, Edge::Left)[0].0, (h - light) / 2);
            assert_eq!(edge_spans('│', cell, Edge::Top)[0].0, (w - light) / 2);
            assert_eq!(
                edge_spans('─', cell, Edge::Left)[0].1 - edge_spans('─', cell, Edge::Left)[0].0,
                light
            );
            let heavy = edge_spans('━', cell, Edge::Left)[0];
            assert_eq!(heavy.1 - heavy.0, 2 * light);
            let double = edge_spans('═', cell, Edge::Left);
            assert_eq!(double[0].1 - double[0].0, light);
            assert_eq!(double[1].1 - double[1].0, light);
            assert_eq!(double[1].0 - double[0].1, light, "the gap");
            // The heavy stroke contains the light one, so ┥ and ┝ centre.
            let l = edge_spans('─', cell, Edge::Left)[0];
            assert!(heavy.0 <= l.0 && l.1 <= heavy.1);
        }
    }

    #[test]
    fn complementary_blocks_tile_the_cell() {
        let pairs = [
            ('▀', '▄'),
            ('▌', '▐'),
            ('▘', '▟'),
            ('▝', '▙'),
            ('▖', '▜'),
            ('▗', '▛'),
            ('▚', '▞'),
            ('▔', '▇'),
            ('▉', '▕'),
        ];
        for cell in cells() {
            for (a, b) in pairs {
                let mut rs = rects(a, cell);
                rs.extend(rects(b, cell));
                let cov = coverage(cell, &rs);
                assert!(cov.iter().all(|&n| n == 1), "{a}{b} at {cell:?}: {cov:?}");
            }
            // The four single quadrants tile it too, as do the eighths.
            let mut rs = Vec::new();
            for c in ['▘', '▝', '▖', '▗'] {
                rs.extend(rects(c, cell));
            }
            assert!(coverage(cell, &rs).iter().all(|&n| n == 1), "{cell:?}");
            assert_eq!(rects('█', cell), vec![(0, 0, size(cell).0, size(cell).1)]);
        }
    }

    #[test]
    fn eighths_grow_one_step_at_a_time() {
        for cell in cells() {
            let (w, h) = size(cell);
            let mut last = 0;
            for c in ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'] {
                let rs = rects(c, cell);
                assert_eq!(rs.len(), 1);
                let (x0, y0, x1, y1) = rs[0];
                assert_eq!((x0, x1, y1), (0, w, h), "{c}");
                assert!(h - y0 > last, "{c} at {cell:?}");
                last = h - y0;
            }
            let mut last = w + 1;
            for c in ['█', '▉', '▊', '▋', '▌', '▍', '▎', '▏'] {
                let (x0, y0, x1, y1) = rects(c, cell)[0];
                assert_eq!((x0, y0, y1), (0, 0, h), "{c}");
                assert!(x1 < last, "{c} at {cell:?}");
                last = x1;
            }
        }
    }

    #[test]
    fn shades_are_whole_cells_at_their_alpha() {
        let cell = BoxCell::new(8.0, 17.0, 1.0);
        for (c, want) in [('░', 0.25), ('▒', 0.5), ('▓', 0.75), ('█', 1.0)] {
            match box_glyph(c, cell).as_slice() {
                [BoxPart::Rect {
                    x,
                    y,
                    width,
                    height,
                    alpha,
                }] => {
                    assert_eq!(
                        (*x, *y, *width, *height, *alpha),
                        (0.0, 0.0, 8.0, 17.0, want)
                    );
                }
                other => panic!("{c}: {other:?}"),
            }
        }
    }

    #[test]
    fn dashes_stay_on_the_line_and_leave_gaps() {
        for cell in cells() {
            for (c, n, solid) in [
                ('┄', 3, '─'),
                ('┅', 3, '━'),
                ('┈', 4, '─'),
                ('┉', 4, '━'),
                ('╌', 2, '─'),
                ('╍', 2, '━'),
            ] {
                let rs = rects(c, cell);
                assert_eq!(rs.len(), n, "{c} at {cell:?}");
                let line = edge_spans(solid, cell, Edge::Left)[0];
                for &(_, y0, _, y1) in &rs {
                    assert_eq!((y0, y1), line, "{c} at {cell:?}");
                }
            }
            for (c, n, solid) in [
                ('┆', 3, '│'),
                ('┇', 3, '┃'),
                ('┊', 4, '│'),
                ('┋', 4, '┃'),
                ('╎', 2, '│'),
                ('╏', 2, '┃'),
            ] {
                let rs = rects(c, cell);
                assert_eq!(rs.len(), n, "{c} at {cell:?}");
                let line = edge_spans(solid, cell, Edge::Top)[0];
                for &(x0, _, x1, _) in &rs {
                    assert_eq!((x0, x1), line, "{c} at {cell:?}");
                }
                let (_, h) = size(cell);
                let covered: i64 = rs.iter().map(|&(_, y0, _, y1)| y1 - y0).sum();
                assert!(covered < h, "{c} at {cell:?} has no gaps");
            }
        }
    }

    #[test]
    fn rounded_corners_meet_the_light_lines() {
        for cell in cells() {
            let s = cell.scale;
            let (w, h) = size(cell);
            let hl = edge_spans('─', cell, Edge::Left)[0];
            let vl = edge_spans('│', cell, Edge::Top)[0];
            // The middles of the light lines, in pixels.
            let my = (hl.0 + hl.1) as f32 / 2.0;
            let mx = (vl.0 + vl.1) as f32 / 2.0;
            for (c, right, down) in [
                ('╭', true, true),
                ('╮', false, true),
                ('╯', false, false),
                ('╰', true, false),
            ] {
                let parts = box_glyph(c, cell);
                let arcs: Vec<_> = parts
                    .iter()
                    .filter_map(|p| match *p {
                        BoxPart::Arc {
                            cx,
                            cy,
                            radius,
                            width,
                            ..
                        } => Some((cx * s, cy * s, radius * s, width * s)),
                        _ => None,
                    })
                    .collect();
                assert_eq!(arcs.len(), 1, "{c}");
                let (cx, cy, radius, width) = arcs[0];
                assert!((width - (hl.1 - hl.0) as f32).abs() < 1e-3, "{c}");
                // One end on the horizontal line, the other on the vertical.
                assert!((cy - if down { radius } else { -radius } - my).abs() < 1e-3);
                assert!((cx - if right { radius } else { -radius } - mx).abs() < 1e-3);
                // The arc's ends, carried on by rects, reach both edges.
                let x_edge = if right { w } else { 0 };
                let y_edge = if down { h } else { 0 };
                let reaches_x = (cx - x_edge as f32).abs() < 1e-3
                    || edge_spans(c, cell, if right { Edge::Right } else { Edge::Left })
                        == vec![hl];
                let reaches_y = (cy - y_edge as f32).abs() < 1e-3
                    || edge_spans(c, cell, if down { Edge::Bottom } else { Edge::Top }) == vec![vl];
                assert!(reaches_x && reaches_y, "{c} at {cell:?}");
                // No rect on the edges it does not join.
                assert!(
                    edge_spans(c, cell, if right { Edge::Left } else { Edge::Right }).is_empty()
                );
                assert!(
                    edge_spans(c, cell, if down { Edge::Top } else { Edge::Bottom }).is_empty()
                );
            }
        }
    }

    #[test]
    fn diagonals_run_corner_to_corner() {
        let cell = BoxCell::new(8.5, 17.0, 2.0);
        assert_eq!(
            box_glyph('╱', cell),
            vec![BoxPart::Diagonal {
                x0: 0.0,
                y0: 17.0,
                x1: 8.5,
                y1: 0.0,
                width: 1.0,
            }]
        );
        assert_eq!(box_glyph('╳', cell).len(), 2);
        assert!(matches!(
            box_glyph('╲', cell)[0],
            BoxPart::Diagonal {
                x0: 0.0,
                y0: 0.0,
                ..
            }
        ));
    }

    #[test]
    fn half_lines_meet_in_the_middle() {
        for cell in cells() {
            let mut rs = rects('╴', cell);
            rs.extend(rects('╶', cell));
            assert_eq!(coverage(cell, &rs), coverage(cell, &rects('─', cell)));
            let mut rs = rects('╵', cell);
            rs.extend(rects('╷', cell));
            assert_eq!(coverage(cell, &rs), coverage(cell, &rects('│', cell)));
        }
    }
}
