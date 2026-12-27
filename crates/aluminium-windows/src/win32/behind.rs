//! What lies behind a child window, and painting it.
//!
//! Win32 child windows do not blend: each paints its whole rectangle. A
//! control whose look has holes (a rounded or translucent surface, a shape,
//! a label) therefore paints what is behind it first, and that has to be
//! what is really there. [`behind`] works it out from the widgets: the
//! surfaces it lies in, each with its own fill, border and corners, and the
//! backdrops beneath it (a form section's card is its rows' *sibling*, not
//! their parent). So the dot of a radio button leaves its circle round, and
//! a slider without a fill on a card shows the card.
//!
//! **Over other content.** A surface lifted over its earlier siblings
//! (`order::stack_overlaps`: a dialog's scrim, a toast, a popover's panel)
//! may have anything under it, native controls included. While one that
//! does not hide everything is shown, the session keeps a *snapshot* of
//! what it covers: every window beneath it printed (`WM_PRINT`) into a
//! bitmap, which the surface paints first. A scrim then dims the window
//! instead of replacing it with a flat grey. [`refresh`] prints it again
//! after a batch that changed something outside the surface. What a child
//! window of another process draws (a web page) is not in it.

use std::collections::HashMap;
use std::rc::Rc;

use aluminium_core::protocol::{CornerRadii, NativeParent, Rgba, WidgetId, WidgetKind};

use super::appearance::{resolve, Palette};
use super::draw::{inside as inset, radii_px, ChildShadow, Clip};
use super::state::{Shared, State, WidgetData};
use super::util::colorref;
use super::widgets::composite;
use crate::logic::to_px;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, CreateSolidBrush, DeleteDC, DeleteObject,
    FillRect, IntersectClipRect, MapWindowPoints, OffsetRect, OffsetViewportOrgEx, RedrawWindow,
    RestoreDC, SaveDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    HBRUSH, HDC, NULLREGION, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowRect, SendMessageW, GWL_STYLE, GW_CHILD,
    GW_HWNDLAST, GW_HWNDPREV, PRF_CHILDREN, PRF_CLIENT, PRF_ERASEBKGND, PRF_NONCLIENT, WM_PRINT,
    WS_VISIBLE,
};

/// What is at the bottom, behind every layer.
#[derive(Clone, PartialEq)]
pub(super) enum Base {
    Color(Rgba),
    /// A snapshot (`Snapshot`), and where the window being painted is in
    /// it. Whoever keeps this keeps the picture, also once a newer one has
    /// taken its place in the state.
    Snapshot(Rc<Picture>, (i32, i32)),
}

/// A bitmap of our own, deleted with the last that holds it.
pub(super) struct Picture {
    bitmap: HBITMAP,
    /// The window's face, for when the bitmap cannot be read.
    face: Rgba,
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        self.bitmap == other.bitmap
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: the bitmap is owned here and selected into no DC.
        unsafe {
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

/// One painted surface behind a window, in that window's client pixels.
#[derive(Clone, PartialEq)]
pub(super) struct Layer {
    pub(super) rect: D2D_RECT_F,
    pub(super) radii: CornerRadii,
    /// The insides of the outlines it lies in itself, those that cut some
    /// of it where the window is.
    pub(super) clips: Vec<Clip>,
    /// As the app gave it, alpha included.
    pub(super) fill: Option<Rgba>,
    pub(super) border: Option<(Rgba, f32)>,
    /// The shadows drawn on it, over its fill.
    pub(super) shadows: Vec<ChildShadow>,
}

/// Everything behind a window, bottom first.
#[derive(Clone, PartialEq)]
pub(super) struct Behind {
    pub(super) base: Base,
    pub(super) layers: Vec<Layer>,
    /// The insides of the outlines the window lies in, those that cut some
    /// of what can be seen of it: its own drawing stays inside them.
    pub(super) clips: Vec<Clip>,
    /// The window's size, pixels.
    size: (i32, i32),
}

/// Backdrop `id` changed its look, its place or whether it is shown: the
/// siblings that lie on it paint it, so they repaint. `was`: where it was
/// before, in its parent's pixels, if it moved.
pub(super) fn repaint_over(st: &State, id: WidgetId, was: Option<(i32, i32, i32, i32)>) {
    let Some(w) = st.widgets.get(&id.0).filter(|w| w.backdrop) else {
        return;
    };
    let now = rect_px(st, w);
    let meets = |a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)| {
        a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
    };
    let siblings = st.top_order.get(&w.parent).into_iter().flatten();
    for s in siblings.filter_map(|s| st.widgets.get(&s.0)) {
        let at = rect_px(st, s);
        let on = meets(at, now) || was.is_some_and(|was| meets(at, was));
        if !s.backdrop && !s.hidden && on {
            // SAFETY: a live window of this thread.
            unsafe {
                let _ = RedrawWindow(
                    Some(s.hwnd),
                    None,
                    None,
                    RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN,
                );
            }
        }
    }
}

/// What a surface covers, printed.
pub(super) struct Snapshot {
    picture: Rc<Picture>,
    /// What it was printed for: it is current only for the same.
    key: SnapshotKey,
}

/// Where a snapshot was taken, and over what: its surface's place in the
/// window and size, pixels, and a fingerprint of the backdrop painted
/// under the windows it printed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct SnapshotKey {
    origin: (i32, i32),
    size: (i32, i32),
    backdrop: u64,
}

/// The snapshots of the surfaces shown over other content, and those that
/// a change made out of date.
#[derive(Default)]
pub(super) struct Snapshots {
    shown: HashMap<u64, Snapshot>,
    stale: std::collections::HashSet<u64>,
}

// ---------------------------------------------------------------------------
// Geometry, from the widgets' frames
// ---------------------------------------------------------------------------

/// Widget `w`'s rectangle in its native parent's client pixels, as
/// `frames::flush_frames` places it.
pub(super) fn rect_px(st: &State, w: &WidgetData) -> (i32, i32, i32, i32) {
    let dpi = st.windows.get(&w.window.0).map_or(96, |d| d.dpi);
    let frame = w.presented.unwrap_or(w.frame);
    let offset = match w.parent {
        NativeParent::ScrollContent(p) => st
            .widgets
            .get(&p.0)
            .and_then(|p| p.scroll.as_ref())
            .map_or(0, |s| s.offset_px),
        // A window's content starts below its command bar.
        NativeParent::Window(win) => -super::command_bar::content_top_px(st, win),
        _ => 0,
    };
    (
        to_px(frame.x, dpi),
        to_px(frame.y, dpi) - offset,
        to_px(frame.width, dpi),
        to_px(frame.height, dpi),
    )
}

fn intersects(r: &D2D_RECT_F, (w, h): (i32, i32)) -> bool {
    r.left < w as f32 && r.top < h as f32 && r.right > 0.0 && r.bottom > 0.0
}

/// The surfaces painted below widget `id` among its siblings, topmost
/// first: its parent's backdrops, and for a lifted widget the earlier
/// siblings too. Nothing else overlaps it (`order.rs`).
pub(super) fn siblings_below(st: &State, id: WidgetId) -> Vec<WidgetId> {
    let Some(w) = st.widgets.get(&id.0) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if st.lifted.contains(&id.0) {
        let order = st.top_order.get(&w.parent).map_or(&[][..], |o| &o[..]);
        let at = order.iter().position(|o| *o == id).unwrap_or(0);
        out.extend(order[..at].iter().rev().copied().filter(|o| {
            st.widgets
                .get(&o.0)
                .is_some_and(|s| s.kind == WidgetKind::Surface && !s.backdrop && !s.hidden)
        }));
    }
    if !w.backdrop {
        let backdrops = st.backdrops.get(&w.parent).into_iter().flatten();
        out.extend(
            backdrops
                .rev()
                .filter(|b| {
                    st.widgets
                        .get(b)
                        .is_some_and(|s| !s.hidden && shown(s.hwnd))
                })
                .map(|b| WidgetId(*b)),
        );
    }
    out
}

/// Whether `hwnd` itself is shown (its parents may not be).
fn shown(hwnd: HWND) -> bool {
    // SAFETY: a plain query.
    unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0 }
}

/// `shadows` moved by `(x, y)`, those that reach a window of `size`.
fn moved(mut shadows: Vec<ChildShadow>, (x, y): (i32, i32), size: (i32, i32)) -> Vec<ChildShadow> {
    for s in &mut shadows {
        s.offset_by(x as f32, y as f32);
    }
    shadows.retain(|s| intersects(&s.reach(), size));
    shadows
}

/// Surface `id` as a layer whose top-left corner is at `(x, y)` in the
/// target's pixels. `except`: a widget whose own shadow is left out.
fn layer(
    st: &State,
    id: WidgetId,
    (x, y): (i32, i32),
    except: WidgetId,
    size: (i32, i32),
) -> Option<Layer> {
    let w = st
        .widgets
        .get(&id.0)
        .filter(|w| w.kind == WidgetKind::Surface)?;
    let (_, _, width, height) = rect_px(st, w);
    let dpi = st.windows.get(&w.window.0).map_or(96, |d| d.dpi);
    let shadows = moved(shadows_on(st, id, Some(except)), (x, y), size);
    Some(Layer {
        rect: rect_at((x, y), (width, height)),
        radii: radii_px(w.radii, dpi).fitted(width as f32, height as f32),
        clips: Vec::new(),
        fill: w.background,
        border: border(w, dpi),
        shadows,
    })
}

fn rect_at((x, y): (i32, i32), (width, height): (i32, i32)) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x as f32,
        top: y as f32,
        right: (x + width) as f32,
        bottom: (y + height) as f32,
    }
}

/// Whether `w` is a surface whose outline can cut what lies in it: it is
/// rounded, or has a border. A plain one ends where its window does.
pub(super) fn has_outline(w: &WidgetData) -> bool {
    w.kind == WidgetKind::Surface && (super::draw::has_radius(w.radii) || w.border_width > 0.0)
}

/// Where a point at `inside` in hosted widget `w` is in its table's client
/// area: a host's frame is in its cell, and the rows scroll under it.
pub(super) fn in_table(w: &WidgetData, table: &WidgetData, inside: (i32, i32)) -> (i32, i32) {
    let mut at = [POINT {
        x: inside.0,
        y: inside.1,
    }];
    // SAFETY: windows of this thread; the point is valid for writes.
    unsafe {
        MapWindowPoints(Some(w.hwnd), Some(table.hwnd), &mut at);
    }
    (at[0].x, at[0].y)
}

/// The insides of the outlines that cut widget `id`, in its client pixels:
/// of what it lies in, and only where some of it can be seen, which the
/// windows round it decide.
fn clips(st: &State, id: WidgetId) -> Vec<Clip> {
    let mut clips = Vec::new();
    let Some(w) = st.widgets.get(&id.0) else {
        return clips;
    };
    let (_, _, width, height) = rect_px(st, w);
    let mut seen = rect_at((0, 0), (width, height));
    let mut current = w;
    let (mut dx, mut dy) = (0, 0);
    loop {
        let inside = (dx, dy);
        let (x, y, ..) = rect_px(st, current);
        dx += x;
        dy += y;
        let within = match current.parent {
            NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) => p,
            NativeParent::TableCell(cell) => cell.table,
            _ => break,
        };
        let Some(p) = st.widgets.get(&within.0) else {
            break;
        };
        if matches!(current.parent, NativeParent::TableCell(_)) {
            (dx, dy) = in_table(current, p, inside);
        }
        let (_, _, width, height) = rect_px(st, p);
        let rect = rect_at((-dx, -dy), (width, height));
        seen.left = seen.left.max(rect.left);
        seen.top = seen.top.max(rect.top);
        seen.right = seen.right.min(rect.right);
        seen.bottom = seen.bottom.min(rect.bottom);
        if has_outline(p) {
            let dpi = st.windows.get(&p.window.0).map_or(96, |d| d.dpi);
            let radii = radii_px(p.radii, dpi).fitted(width as f32, height as f32);
            let border = border(p, dpi).map_or(0.0, |(_, width)| width);
            let (rect, radii) = inset(rect, radii, border);
            clips.push(Clip { rect, radii });
        }
        current = p;
    }
    if seen.left >= seen.right || seen.top >= seen.bottom {
        return Vec::new();
    }
    clips.retain(|c| !c.holds(&seen));
    clips
}

/// The pixels of a box of `size` at `(x, y)` in `host`, the window of
/// `parent`'s content, that the curves of what `parent` is and lies in cut
/// ([`Behind::holes`]).
pub(super) fn cut_in(
    st: &State,
    parent: NativeParent,
    host: HWND,
    (mut x, mut y): (i32, i32),
    size: (i32, i32),
) -> Vec<super::list_focus::Px> {
    let p = match parent {
        NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) => p,
        NativeParent::TableCell(cell) => cell.table,
        _ => return Vec::new(),
    };
    let Some(w) = st.widgets.get(&p.0) else {
        return Vec::new();
    };
    // A table's cells are in a window in the table's.
    if let Some(at) = super::list_focus::client_in(host, Some(w.hwnd)) {
        (x, y) = (x + at.left, y + at.top);
    }
    let mut cut = Behind::face(Rgba::rgb(0, 0, 0));
    cut.clips = clips(st, p);
    if has_outline(w) {
        let dpi = st.windows.get(&w.window.0).map_or(96, |d| d.dpi);
        let (_, _, width, height) = rect_px(st, w);
        let radii = radii_px(w.radii, dpi).fitted(width as f32, height as f32);
        let border = border(w, dpi).map_or(0.0, |(_, width)| width);
        let (rect, radii) = inset(rect_at((0, 0), (width, height)), radii, border);
        cut.clips.push(Clip { rect, radii });
    }
    cut.shift(-x as f32, -y as f32);
    cut.holes(size)
}

/// Whether an outline cuts some of what can be seen of widget `id`.
pub(super) fn is_cut(st: &State, id: WidgetId) -> bool {
    !clips(st, id).is_empty()
}

/// A surface's border: its colour as given, and its width in pixels.
pub(super) fn border(w: &WidgetData, dpi: u32) -> Option<(Rgba, f32)> {
    (w.border_width > 0.0).then(|| {
        (
            w.border_color.unwrap_or(Rgba::rgb(128, 128, 128)),
            (w.border_width * dpi as f32 / 96.0).max(1.0),
        )
    })
}

/// What lies behind widget `id`, for its painter: what the outlines it lies
/// in leave of it. `clipping.rs` puts the rest ([`behind_whole`]) round that.
pub(super) fn behind(st: &State, id: WidgetId) -> Behind {
    gather(st, id, true).inside()
}

/// What lies behind all of widget `id`'s window, beyond the outlines it lies
/// in too, with those: for [`super::draw::paint_clipped`].
pub(super) fn behind_whole(st: &State, id: WidgetId) -> Behind {
    gather(st, id, true)
}

/// What lies behind `hwnd`, a window of widget `id`'s: its own, one in it (a
/// radio button), or one over it (a scroll indicator). `None` where no outline
/// cuts it.
pub(super) fn behind_cut(st: &State, id: WidgetId, hwnd: HWND) -> Option<Behind> {
    if !is_cut(st, id) {
        return None;
    }
    let mut behind = behind_whole(st, id);
    let own = st.widgets.get(&id.0)?.hwnd;
    if own != hwnd {
        // Between the windows, frames included: a tall one-line editor has
        // its client area in the middle.
        let (mut at, mut from) = (RECT::default(), RECT::default());
        // SAFETY: plain queries on live windows, and a rectangle of our own.
        unsafe {
            GetWindowRect(hwnd, &mut at).ok()?;
            GetWindowRect(own, &mut from).ok()?;
            let _ = OffsetRect(&mut at, -from.left, -from.top);
        }
        behind.shift(-at.left as f32, -at.top as f32);
        let whole = rect_at((0, 0), (at.right - at.left, at.bottom - at.top));
        behind.clips.retain(|c| !c.holds(&whole));
    }
    (!behind.clips.is_empty()).then_some(behind)
}

/// `behind`, with the snapshot of `id` itself only if `own`.
fn gather(st: &State, id: WidgetId, own: bool) -> Behind {
    let mut layers: Vec<Layer> = Vec::new(); // topmost first, until the end
    let mut size = (0, 0);
    let mut palette = Palette::Light;
    if let Some(w) = st.widgets.get(&id.0) {
        let (_, _, width, height) = rect_px(st, w);
        size = (width, height);
        palette = Palette::of(st, w.window);
    }
    let mut current = id;
    // Where the target is in `current`'s client pixels.
    let (mut dx, mut dy) = (0, 0);
    let mut base = Base::Color(palette.face());
    while let Some(w) = st.widgets.get(&current.0) {
        if own || current != id {
            if let Some(s) = st.snapshots.shown.get(&current.0) {
                base = Base::Snapshot(s.picture.clone(), (dx, dy));
                break;
            }
        }
        // Where the target is in `current`'s own client pixels.
        let inside = (dx, dy);
        let (x, y, ..) = rect_px(st, w);
        dx += x;
        dy += y;
        if own || current != id {
            for below in siblings_below(st, current) {
                let Some(b) = st.widgets.get(&below.0) else {
                    continue;
                };
                let (bx, by, ..) = rect_px(st, b);
                if let Some(l) = layer(st, below, (bx - dx, by - dy), current, size) {
                    if intersects(&l.rect, size) {
                        layers.push(l);
                    }
                }
            }
        }
        match w.parent {
            NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) => {
                if let Some(l) = layer(st, p, (-dx, -dy), current, size) {
                    // Everything found so far is inside it.
                    let clip = l.inside();
                    if !clip.covers(size) {
                        layers.iter_mut().for_each(|l| l.clips.push(clip));
                    }
                    layers.push(l);
                }
                current = p;
            }
            // A hosted cell lies on its row's fill over the table's
            // background, as its body painted them (`table/paint.rs`);
            // then on what is behind the table.
            NativeParent::TableCell(cell) => {
                let Some(table) = st.widgets.get(&cell.table.0) else {
                    break;
                };
                let whole = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: size.0 as f32,
                    bottom: size.1 as f32,
                };
                let fill = |color: Rgba| Layer {
                    rect: whole,
                    radii: CornerRadii::default(),
                    clips: Vec::new(),
                    fill: Some(color),
                    border: None,
                    shadows: Vec::new(),
                };
                if let Some(fills) = st.cell_fills.get(&cell.table.0) {
                    if let Some(row) = fills.rows.get(&cell.row.0) {
                        layers.push(fill(*row));
                    }
                    if let Some(background) = fills.background {
                        layers.push(fill(background));
                    }
                }
                (dx, dy) = in_table(w, table, inside);
                current = cell.table;
            }
            // The window's face, with the shadows of what is on it.
            parent => {
                let shadows = moved(shadows_in(st, parent, Some(current)), (-dx, -dy), size);
                if !shadows.is_empty() {
                    layers.push(Layer {
                        rect: D2D_RECT_F {
                            left: 0.0,
                            top: 0.0,
                            right: size.0 as f32,
                            bottom: size.1 as f32,
                        },
                        radii: CornerRadii::default(),
                        clips: Vec::new(),
                        fill: None,
                        border: None,
                        shadows,
                    });
                }
                break;
            }
        }
    }
    layers.reverse();
    Behind {
        base,
        layers,
        clips: clips(st, id),
        size,
    }
}

impl Clip {
    /// Whether the whole of a window of `(w, h)` is inside, corners and all.
    fn covers(&self, size: (i32, i32)) -> bool {
        self.holds(&rect_at((0, 0), size))
    }

    /// Whether the whole of `part` is inside, corners and all.
    fn holds(&self, part: &D2D_RECT_F) -> bool {
        // How far inside each edge it stays.
        let l = part.left - self.rect.left;
        let t = part.top - self.rect.top;
        let r = self.rect.right - part.right;
        let b = self.rect.bottom - part.bottom;
        if l < 0.0 || t < 0.0 || r < 0.0 || b < 0.0 {
            return false;
        }
        // Each corner of it against the arc nearest to it: `x` and `y` are
        // its distances from the layer's two edges there.
        let clear = |x: f32, y: f32, radius: f32| {
            x >= radius || y >= radius || (radius - x).hypot(radius - y) <= radius
        };
        clear(l, t, self.radii.top_left)
            && clear(r, t, self.radii.top_right)
            && clear(r, b, self.radii.bottom_right)
            && clear(l, b, self.radii.bottom_left)
    }
}

impl Layer {
    /// The inside of its outline, border left out: what is on it stays there.
    fn inside(&self) -> Clip {
        let border = self.border.map_or(0.0, |(_, width)| width);
        let (rect, radii) = inset(self.rect, self.radii, border);
        Clip { rect, radii }
    }

    /// Whether the whole of `size` is on this layer's fill, clear of its
    /// border and corners.
    fn covers(&self, size: (i32, i32)) -> bool {
        self.clips.is_empty() && self.inside().covers(size)
    }

    fn painted(&self) -> bool {
        (self.fill, self.border) != (None, None)
    }
}

impl Behind {
    /// Only the window's face.
    pub(super) fn face(color: Rgba) -> Self {
        Behind {
            base: Base::Color(color),
            layers: Vec::new(),
            clips: Vec::new(),
            size: (0, 0),
        }
    }

    /// What of this shows inside the clips, without them: nothing under a
    /// layer whose opaque fill is all there is to see there.
    pub(super) fn inside(mut self) -> Self {
        let clips = std::mem::take(&mut self.clips);
        let reaches = |c: &Clip| c.covers(self.size) || clips.contains(c);
        let hides = |l: &Layer| {
            l.fill.is_some_and(|fill| fill.a == 255)
                && reaches(&l.inside())
                && l.clips.iter().all(reaches)
        };
        if let Some(at) = self.layers.iter().rposition(hides) {
            self.layers.drain(..at);
            let shows = &mut self.layers[0];
            if let Some(fill) = shows.fill.take() {
                self.base = Base::Color(fill);
            }
            shows.border = None;
            if shows.shadows.is_empty() {
                self.layers.remove(0);
            }
        }
        for l in &mut self.layers {
            l.clips.retain(|c| !reaches(c));
        }
        self
    }

    /// The one colour behind the whole window, if it is one.
    pub(super) fn flat(&self) -> Option<Rgba> {
        let Base::Color(mut color) = self.base else {
            return None;
        };
        if !self.clips.is_empty() {
            return None;
        }
        for l in &self.layers {
            if !l.shadows.is_empty() || (l.painted() && !l.covers(self.size)) {
                return None;
            }
            if let Some(fill) = l.fill {
                color = composite(fill, color);
            }
        }
        Some(color)
    }

    /// Whether an outline crosses the window: a corner or a border of what
    /// it lies in, or the edge of a card half under it.
    pub(super) fn crossed(&self) -> bool {
        let crosses = |l: &Layer| l.painted() && !l.covers(self.size);
        !self.clips.is_empty() || self.layers.iter().any(crosses)
    }

    /// The parts of the window, or of one in it that this was shifted for, of
    /// `size` pixels, that the clips may cut, none over another.
    pub(super) fn bands(&self, size: (i32, i32)) -> Vec<RECT> {
        bands(&self.clips, size)
    }

    /// The pixels of a window of `size` that the clips cut, even in part, as
    /// left, top, width and height, by runs of rows: what a window region
    /// takes from a control that paints as it likes.
    pub(super) fn holes(&self, (w, h): (i32, i32)) -> Vec<super::list_focus::Px> {
        // The columns of row `y` that are inside, all of each pixel.
        let inside = |y: i32| {
            let (mut from, mut to) = (0, w);
            for Clip { rect, radii } in &self.clips {
                let (above, below) = (y as f32 - rect.top, rect.bottom - (y + 1) as f32);
                if above < 0.0 || below < 0.0 {
                    return (w, w);
                }
                // How far in the arc of a corner is, `off` from its edge.
                let arc = |radius: f32, off: f32| match radius - off {
                    dy if dy > 0.0 => radius - (radius * radius - dy * dy).max(0.0).sqrt(),
                    _ => 0.0,
                };
                let left = arc(radii.top_left, above).max(arc(radii.bottom_left, below));
                let right = arc(radii.top_right, above).max(arc(radii.bottom_right, below));
                from = from.max((rect.left + left - 0.01).ceil() as i32);
                to = to.min((rect.right - right + 0.01).floor() as i32);
            }
            if from < to {
                (from, to)
            } else {
                (w, w)
            }
        };
        let mut holes = Vec::new();
        let mut y = 0;
        while y < h && !self.clips.is_empty() {
            let (from, to) = inside(y);
            let rows = (y..h).take_while(|y| inside(*y) == (from, to)).count() as i32;
            let run = [(0, y, from, rows), (to, y, w - to, rows)];
            holes.extend(run.into_iter().filter(|hole| hole.2 > 0));
            y += rows;
        }
        holes
    }

    /// Move everything found by `(x, y)`: for a child window at `(-x, -y)`.
    pub(super) fn shift(&mut self, x: f32, y: f32) {
        let moved = |r: &mut D2D_RECT_F| {
            r.left += x;
            r.right += x;
            r.top += y;
            r.bottom += y;
        };
        for layer in &mut self.layers {
            moved(&mut layer.rect);
            layer.clips.iter_mut().for_each(|c| moved(&mut c.rect));
            for shadow in &mut layer.shadows {
                shadow.offset_by(x, y);
            }
        }
        self.clips.iter_mut().for_each(|c| moved(&mut c.rect));
        if let Base::Snapshot(_, (bx, by)) = &mut self.base {
            *bx -= x as i32;
            *by -= y as i32;
        }
    }

    /// The colour behind the window's centre: for a control that can only
    /// take one (`WM_CTLCOLOR*`). `face` stands in for a snapshot.
    pub(super) fn color(&self, face: Rgba) -> Rgba {
        let mut color = match self.base {
            Base::Color(c) => c,
            Base::Snapshot(..) => face,
        };
        let (x, y) = (self.size.0 as f32 / 2.0, self.size.1 as f32 / 2.0);
        for l in &self.layers {
            let r = &l.rect;
            if let (Some(fill), true) = (
                l.fill,
                r.left <= x && x <= r.right && r.top <= y && y <= r.bottom,
            ) {
                color = composite(fill, color);
            }
        }
        color
    }

    /// Paint the base over `rect` of `hdc`.
    pub(super) fn paint_base(&self, hdc: HDC, rect: &RECT) {
        // SAFETY: a brush of our own, deleted after the fill.
        let fill = |c: Rgba| unsafe {
            let brush = CreateSolidBrush(colorref(c));
            FillRect(hdc, rect, brush);
            let _ = DeleteObject(brush.into());
        };
        match &self.base {
            Base::Color(c) => fill(*c),
            // SAFETY: the picture owns its bitmap, which is selected only
            // here, for the copy.
            Base::Snapshot(picture, (x, y)) => unsafe {
                let dc = CreateCompatibleDC(Some(hdc));
                let old = SelectObject(dc, picture.bitmap.into());
                if old.is_invalid() {
                    // The DC holds a blank pixel instead.
                    fill(picture.face);
                    let _ = DeleteDC(dc);
                    return;
                }
                let _ = BitBlt(
                    hdc,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    Some(dc),
                    *x,
                    *y,
                    SRCCOPY,
                );
                SelectObject(dc, old);
                let _ = DeleteDC(dc);
            },
        }
    }
}

/// See [`Behind::bands`].
fn bands(clips: &[Clip], (w, h): (i32, i32)) -> Vec<RECT> {
    // To the end of what lies beyond an edge, or of the arcs there, and a
    // pixel for the smoothing.
    let deep = |past: f32| match past > 0.0 {
        true => past.ceil() as i32 + 1,
        false => 0,
    };
    // The deepest of all the clips at each edge, past `radius` too.
    let most = |past: &dyn Fn(&Clip) -> f32| {
        let past = clips.iter().map(|c| deep(past(c)));
        past.max().unwrap_or(0)
    };
    let edge = (
        most(&|c| c.rect.left),
        most(&|c| c.rect.top),
        most(&|c| w as f32 - c.rect.right),
        most(&|c| h as f32 - c.rect.bottom),
    );
    let arc = (
        most(&|c| c.rect.left + c.radii.top_left.max(c.radii.bottom_left)),
        most(&|c| c.rect.top + c.radii.top_left.max(c.radii.top_right)),
        most(&|c| w as f32 - c.rect.right + c.radii.top_right.max(c.radii.bottom_right)),
        most(&|c| h as f32 - c.rect.bottom + c.radii.bottom_left.max(c.radii.bottom_right)),
    );
    let top = arc.1.min(h);
    let bottom = (h - arc.3).max(top);
    let left = edge.0.min(w);
    let right = (w - edge.2).max(left);
    let mut bands = vec![(0, top, left, bottom), (right, top, w, bottom)];
    // The corners alone, where they are little of the width.
    let (from, to) = (arc.0, w - arc.2);
    let apart = to - from > w / 2;
    for (y0, y1, over) in [(0, top, (0, edge.1)), (bottom, h, (h - edge.3, h))] {
        if apart {
            bands.extend([(0, y0, from, y1), (to, y0, w, y1)]);
            bands.push((from, over.0.max(y0), to, over.1.min(y1)));
        } else {
            bands.push((0, y0, w, y1));
        }
    }
    let rect = |(left, top, right, bottom)| RECT {
        left,
        top,
        right,
        bottom,
    };
    let bands = bands.into_iter().map(rect);
    bands
        .filter(|r| r.left < r.right && r.top < r.bottom)
        .collect()
}

/// The colour behind widget `id` (see [`Behind::color`]).
pub(super) fn color_behind(st: &State, id: WidgetId) -> Rgba {
    let face = st
        .widgets
        .get(&id.0)
        .map_or(Palette::Light, |w| Palette::of(st, w.window))
        .face();
    behind(st, id).color(face)
}

/// A brush of the colour behind widget `id`. It is owned by the state (a
/// surface's own, or one kept per colour) and outlives the paint it is
/// for; `None` means the window's own brush.
pub(super) fn brush_behind(st: &State, id: WidgetId) -> Option<HBRUSH> {
    let w = st.widgets.get(&id.0)?;
    let face = Palette::of(st, w.window).face();
    let color = behind(st, id).color(face);
    let of = |s: WidgetId| {
        let s = st.widgets.get(&s.0)?;
        (s.surface_fill == Some(color) && !s.surface_brush.0.is_null()).then_some(s.surface_brush)
    };
    // The enclosing surface's brush, or a backdrop's.
    let mut parent = w.parent;
    while let NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) = parent {
        let Some(surface) = st.widgets.get(&p.0) else {
            break;
        };
        if surface.kind == WidgetKind::Surface {
            if let Some(brush) = of(p) {
                return Some(brush);
            }
            break;
        }
        parent = surface.parent;
    }
    // One that lies behind it: cards in other rows may share its colour.
    let (x, y, width, height) = rect_px(st, w);
    let overlaps = |s: &WidgetId| {
        st.widgets.get(&s.0).is_some_and(|s| {
            let (l, t, w, h) = rect_px(st, s);
            l < x + width && x < l + w && t < y + height && y < t + h
        })
    };
    let mut below = siblings_below(st, id).into_iter().filter(overlaps);
    if let Some(brush) = below.find_map(of) {
        return Some(brush);
    }
    if color == face {
        return None;
    }
    let mut brushes = st.brushes.borrow_mut();
    // An animated colour must not collect brushes without end.
    if brushes.len() > 64 && !brushes.contains_key(&colorref(color).0) {
        for (_, brush) in brushes.drain() {
            // SAFETY: ours; a control paints with the brush it was given
            // before it asks for another.
            unsafe {
                let _ = DeleteObject(brush.into());
            }
        }
    }
    Some(
        *brushes
            .entry(colorref(color).0)
            // SAFETY: plain GDI object creation; deleted above or with the
            // state.
            .or_insert_with(|| unsafe { CreateSolidBrush(colorref(color)) }),
    )
}

// ---------------------------------------------------------------------------
// Shadows
// ---------------------------------------------------------------------------

/// Keep the index of surfaces with a shadow in step (`State::shadowed`).
pub(super) fn set_shadowed(st: &mut State, parent: NativeParent, id: WidgetId, on: bool) {
    if on {
        st.shadowed.entry(parent).or_default().insert(id.0);
    } else if let Some(set) = st.shadowed.get_mut(&parent) {
        set.remove(&id.0);
        if set.is_empty() {
            st.shadowed.remove(&parent);
        }
    }
}

/// Surface `id`'s shadow, in its parent's client pixels, if it is shown.
fn shadow_of(st: &State, id: u64) -> Option<ChildShadow> {
    let w = st.widgets.get(&id).filter(|w| !w.hidden)?;
    let shadow = w.shadow?;
    let (x, y, width, height) = rect_px(st, w);
    let dpi = st.windows.get(&w.window.0).map_or(96, |d| d.dpi);
    let s = dpi as f32 / 96.0;
    Some(ChildShadow {
        rect: D2D_RECT_F {
            left: x as f32,
            top: y as f32,
            right: (x + width) as f32,
            bottom: (y + height) as f32,
        },
        radii: radii_px(w.radii, dpi).fitted(width as f32, height as f32),
        color: resolve(shadow.color, Palette::of(st, w.window)),
        offset: (shadow.offset_x * s, shadow.offset_y * s),
        blur: shadow.blur * s,
    })
}

/// The shadows of `parent`'s shown child surfaces, in the parent's client
/// pixels, without `except`'s.
pub(super) fn shadows_in(
    st: &State,
    parent: NativeParent,
    except: Option<WidgetId>,
) -> Vec<ChildShadow> {
    st.shadowed
        .get(&parent)
        .into_iter()
        .flatten()
        .filter(|id| except.is_none_or(|e| e.0 != **id))
        .filter_map(|id| shadow_of(st, *id))
        .collect()
}

/// Whether sibling `other` lies over surface `id`.
fn lies_over(st: &State, other: u64, id: WidgetId) -> bool {
    let (Some(o), Some(w)) = (st.widgets.get(&other), st.widgets.get(&id.0)) else {
        return false;
    };
    if w.backdrop {
        return !o.backdrop;
    }
    st.lifted.contains(&other)
        && st.top_order.get(&w.parent).is_some_and(|order| {
            let place = |id: u64| order.iter().position(|o| o.0 == id);
            place(other) > place(id.0)
        })
}

/// The shadows that fall on surface `id`, in its client pixels: its
/// children's, and those of the siblings it lies under (a button on a
/// card, a dialog's panel over its scrim), without `except`'s.
pub(super) fn shadows_on(st: &State, id: WidgetId, except: Option<WidgetId>) -> Vec<ChildShadow> {
    let mut out = shadows_in(st, NativeParent::SurfaceContent(id), except);
    let Some(w) = st.widgets.get(&id.0) else {
        return out;
    };
    let (x, y, width, height) = rect_px(st, w);
    let siblings = st.shadowed.get(&w.parent).into_iter().flatten();
    for other in siblings.filter(|o| **o != id.0 && except.is_none_or(|e| e.0 != **o)) {
        if let Some(mut shadow) = shadow_of(st, *other) {
            shadow.offset_by(-x as f32, -y as f32);
            if intersects(&shadow.reach(), (width, height)) && lies_over(st, *other, id) {
                out.push(shadow);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Snapshots
// ---------------------------------------------------------------------------

/// Whether `id` needs to know what it covers: it is lifted over other
/// content and does not hide all of it.
fn needs_snapshot(st: &State, id: WidgetId) -> bool {
    st.widgets.get(&id.0).is_some_and(|w| {
        let opaque = w.background.is_some_and(|c| c.a == 255) && !super::draw::has_radius(w.radii);
        matches!(w.kind, WidgetKind::Surface | WidgetKind::Shape)
            && !w.hidden
            && w.frame.width > 0.0
            && w.frame.height > 0.0
            && !opaque
    })
}

/// Whether widget `id` is `ancestor` or inside it.
fn inside(st: &State, mut id: WidgetId, ancestor: WidgetId) -> bool {
    loop {
        if id == ancestor {
            return true;
        }
        match st.widgets.get(&id.0).map(|w| w.parent) {
            Some(NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p)) => id = p,
            _ => return false,
        }
    }
}

/// Widget `id` (`None`: anything) is about to change, or has: the
/// snapshots it may be in are out of date.
pub(super) fn changed(st: &mut State, id: Option<WidgetId>) {
    if st.snapshots.shown.is_empty() {
        return;
    }
    let stale: Vec<u64> = st
        .snapshots
        .shown
        .keys()
        .copied()
        .filter(|s| id.is_none_or(|id| !inside(st, id, WidgetId(*s))))
        .collect();
    st.snapshots.stale.extend(stale);
}

/// Widget `id`'s place in its window's client area, pixels.
fn origin_in_window(st: &State, id: WidgetId) -> (i32, i32) {
    let (mut x, mut y) = (0, 0);
    let mut at = id;
    while let Some(w) = st.widgets.get(&at.0) {
        let (wx, wy, ..) = rect_px(st, w);
        x += wx;
        y += wy;
        match w.parent {
            NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p) => at = p,
            _ => break,
        }
    }
    (x, y)
}

/// A fingerprint of `behind`'s base colour and layers.
fn fingerprint(behind: &Behind) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let color = |c: Option<Rgba>| c.map(|c| (c.r, c.g, c.b, c.a));
    match &behind.base {
        Base::Color(c) => color(Some(*c)).hash(&mut h),
        Base::Snapshot(picture, at) => (picture.bitmap.0 as usize, at).hash(&mut h),
    }
    let mut outline = |r: &D2D_RECT_F, c: &CornerRadii| {
        [r.left, r.top, r.right, r.bottom]
            .into_iter()
            .chain([c.top_left, c.top_right, c.bottom_right, c.bottom_left])
            .for_each(|v| v.to_bits().hash(&mut h));
    };
    for c in &behind.clips {
        outline(&c.rect, &c.radii);
    }
    for l in &behind.layers {
        outline(&l.rect, &l.radii);
    }
    for l in &behind.layers {
        color(l.fill).hash(&mut h);
        l.border
            .map(|(c, w)| (color(Some(c)), w.to_bits()))
            .hash(&mut h);
        l.shadows.len().hash(&mut h);
    }
    behind.size.hash(&mut h);
    h.finish()
}

/// What surface `id`'s snapshot would be taken for now.
fn snapshot_key(st: &State, id: WidgetId) -> Option<SnapshotKey> {
    let w = st.widgets.get(&id.0)?;
    let (_, _, width, height) = rect_px(st, w);
    Some(SnapshotKey {
        origin: origin_in_window(st, id),
        size: (width, height),
        backdrop: fingerprint(&gather(st, id, false)),
    })
}

/// How deep widget `id` is in the native tree.
fn depth(st: &State, id: WidgetId) -> usize {
    let (mut at, mut depth) = (id, 0);
    while let Some(NativeParent::SurfaceContent(p) | NativeParent::ScrollContent(p)) =
        st.widgets.get(&at.0).map(|w| w.parent)
    {
        at = p;
        depth += 1;
    }
    depth
}

/// Print what the lifted surfaces cover, for those that are new or out of
/// date, and repaint them. Called after a batch's frames and z-order are
/// applied.
pub(super) fn refresh(shared: &Rc<Shared>) {
    let todo = {
        let mut st = shared.state.borrow_mut();
        let mut wanted: Vec<(usize, usize, WidgetId)> = st
            .lifted
            .iter()
            .map(|id| WidgetId(*id))
            .filter(|id| needs_snapshot(&st, *id))
            .map(|id| {
                let parent = st.widgets[&id.0].parent;
                let order = st.top_order.get(&parent);
                let at = order.and_then(|o| o.iter().position(|o| *o == id));
                (depth(&st, id), at.unwrap_or(0), id)
            })
            .collect();
        // Outer ones first, then lower ones: each shows in those above it.
        wanted.sort_by_key(|(depth, at, _)| (*depth, *at));
        let keep: Vec<u64> = wanted.iter().map(|(.., id)| id.0).collect();
        st.snapshots.shown.retain(|id, _| keep.contains(id));
        let stale = std::mem::take(&mut st.snapshots.stale);
        // A snapshot is current only where and over what it was taken: a
        // surface that moved, grew or got another backdrop prints again.
        wanted
            .into_iter()
            .map(|(.., id)| id)
            .filter(|id| {
                let key = snapshot_key(&st, *id);
                stale.contains(&id.0)
                    || st
                        .snapshots
                        .shown
                        .get(&id.0)
                        .is_none_or(|s| Some(s.key) != key)
            })
            .collect::<Vec<_>>()
    };
    for id in todo {
        let snapshot = print_below(shared, id);
        let mut st = shared.state.borrow_mut();
        match snapshot {
            Some(s) => st.snapshots.shown.insert(id.0, s),
            None => st.snapshots.shown.remove(&id.0),
        };
        let hwnd = st.widgets.get(&id.0).map(|w| w.hwnd);
        drop(st);
        if let Some(hwnd) = hwnd {
            // SAFETY: a live window of this thread.
            unsafe {
                let _ = RedrawWindow(
                    Some(hwnd),
                    None,
                    None,
                    RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN,
                );
            }
        }
    }
}

/// Release every snapshot (the session is ending).
pub(super) fn release_all(shared: &Shared) {
    shared.state.borrow_mut().snapshots = Snapshots::default();
}

/// A top-down 32-bit bitmap of `w` by `h` pixels, and those pixels.
fn bitmap(w: i32, h: i32) -> Option<(HBITMAP, *mut std::ffi::c_void)> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: info and bits are valid for the call; the section owns its
    // memory.
    let made = unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) };
    Some((made.ok()?, bits))
}

/// A memory DC and its bitmap, released however the paint into it ends (a
/// panic in it unwinds through here).
struct Buffer {
    dc: HDC,
    old: windows::Win32::Graphics::Gdi::HGDIOBJ,
    bitmap: HBITMAP,
    bits: *mut std::ffi::c_void,
}

impl Buffer {
    fn new(like: HDC, w: i32, h: i32) -> Option<Buffer> {
        let (bitmap, bits) = bitmap(w, h)?;
        // SAFETY: a memory DC and bitmap owned by the guard.
        unsafe {
            let dc = CreateCompatibleDC(Some(like));
            let old = SelectObject(dc, bitmap.into());
            let selected = !old.is_invalid();
            let buffer = Buffer {
                dc,
                old,
                bitmap,
                bits,
            };
            // Otherwise its paint would go nowhere, and a blank be copied.
            selected.then_some(buffer)
        }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: the DC and bitmap are owned here; the bitmap is
        // deselected before both are deleted.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

/// Draw with `paint` into a bitmap of `rect`'s size, then copy it to `hdc`.
/// Direct2D ignores a DC's origin and clipping, which a DC handed over with
/// `WM_PRINTCLIENT` has. False when `paint` fails or `hdc` got nothing.
pub(super) fn buffered(hdc: HDC, rect: &RECT, paint: impl FnOnce(HDC) -> bool) -> bool {
    buffered_with(hdc, rect, |dc, _| paint(dc))
}

/// [`buffered`], for a painter that reads what it drew: the bitmap's pixels
/// come with its DC, top row first (blue in the low byte of each).
pub(super) fn buffered_with(
    hdc: HDC,
    rect: &RECT,
    paint: impl FnOnce(HDC, *const u32) -> bool,
) -> bool {
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    if w <= 0 || h <= 0 {
        return true;
    }
    let Some(buffer) = Buffer::new(hdc, w, h) else {
        return false;
    };
    if !paint(buffer.dc, buffer.bits.cast()) {
        return false;
    }
    #[cfg(test)]
    if FAIL_COPY.with(std::cell::Cell::get) {
        return false;
    }
    // SAFETY: both DCs are live for the copy.
    unsafe {
        BitBlt(
            hdc,
            rect.left,
            rect.top,
            w,
            h,
            Some(buffer.dc),
            0,
            0,
            SRCCOPY,
        )
    }
    .is_ok()
}

#[cfg(test)]
thread_local! {
    /// Tests: the copy out of [`buffered`] fails.
    pub(super) static FAIL_COPY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Everything surface `id` covers, printed.
fn print_below(shared: &Rc<Shared>, id: WidgetId) -> Option<Snapshot> {
    let (behind, origin, size, below, key, face) = {
        let st = shared.state.borrow();
        let w = st.widgets.get(&id.0)?;
        let (x, y, width, height) = rect_px(&st, w);
        let order = st.top_order.get(&w.parent).map_or(&[][..], |o| &o[..]);
        let at = order.iter().position(|o| *o == id)?;
        let mut below: Vec<(u8, usize, WidgetId)> = order
            .iter()
            .enumerate()
            .filter_map(|(i, o)| {
                let s = st.widgets.get(&o.0).filter(|s| !s.hidden)?;
                let lifted = st.lifted.contains(&o.0);
                let (sx, sy, sw, sh) = rect_px(&st, s);
                let touches = sx < x + width && x < sx + sw && sy < y + height && y < sy + sh;
                // The z-order, bottom first: backdrops, the rest, then the
                // lifted ones before this one.
                let level = match (s.backdrop, lifted) {
                    (true, _) => 0,
                    (_, false) => 1,
                    _ => 2,
                };
                (touches && (level < 2 || i < at)).then_some((level, i, *o))
            })
            .collect();
        below.sort();
        let below: Vec<HWND> = below
            .iter()
            .filter_map(|(.., o)| st.widgets.get(&o.0))
            .flat_map(|s| {
                s.number
                    .as_ref()
                    .map(|n| n.updown)
                    .into_iter()
                    .chain([s.hwnd])
            })
            .collect();
        let key = snapshot_key(&st, id)?;
        let face = Palette::of(&st, w.window).face();
        let behind = gather(&st, id, false);
        (behind, w.hwnd, (width, height), below, key, face)
    };
    let orders = paint_orders(&shared.state.borrow());
    if size.0 <= 0 || size.1 <= 0 {
        return None;
    }
    let (bitmap, _) = bitmap(size.0, size.1)?;
    let picture = Rc::new(Picture { bitmap, face });
    let mut at = RECT::default();
    let all = RECT {
        left: 0,
        top: 0,
        right: size.0,
        bottom: size.1,
    };
    // SAFETY: a memory DC owned here, released before returning; the
    // windows are live windows of this thread, and no state is borrowed
    // while they print (they ask their parents for colours).
    unsafe {
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, bitmap.into());
        if old.is_invalid() {
            let _ = DeleteDC(dc);
            return None; // blank, it would hide what is there
        }
        super::draw::paint_layers(shared, dc, &all, &behind);
        let _ = GetWindowRect(origin, &mut at);
        shared.printing.set(true);
        for hwnd in below {
            print(hwnd, dc, (at.left, at.top), &orders);
        }
        shared.printing.set(false);
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
    }
    Some(Snapshot { picture, key })
}

/// The children of each native parent with lifted children, in the order
/// they paint, bottom first: the others, then the lifted ones in document
/// order (`order.rs`: the z-order stays the document's, and regions let a
/// lifted window show over the earlier ones).
fn paint_orders(st: &State) -> HashMap<isize, Vec<HWND>> {
    let mut out = HashMap::new();
    for (parent, order) in &st.top_order {
        if !order.iter().any(|id| st.lifted.contains(&id.0)) {
            continue;
        }
        let Some(parent) = super::order::parent_hwnd(st, *parent) else {
            continue;
        };
        let (lifted, rest): (Vec<WidgetId>, Vec<WidgetId>) =
            order.iter().partition(|id| st.lifted.contains(&id.0));
        let hwnds = rest
            .iter()
            .rev()
            .chain(&lifted)
            .filter_map(|id| st.widgets.get(&id.0))
            .flat_map(|w| [w.number.as_ref().map(|n| n.updown), Some(w.hwnd)])
            .flatten()
            .collect();
        out.insert(parent.0 as isize, hwnds);
    }
    out
}

/// Print `hwnd` and its children into `hdc`, whose origin is at `origin` on
/// the screen. Children are printed here, bottom first, rather than with
/// `PRF_CHILDREN`, so a lifted one ends up on top (`orders`: the paint
/// order of parents with lifted children; others go by z-order).
///
/// # Safety
/// `hwnd` must be a live window of this thread and `hdc` a memory DC.
unsafe fn print(hwnd: HWND, hdc: HDC, origin: (i32, i32), orders: &HashMap<isize, Vec<HWND>>) {
    // SAFETY: plain calls on the caller's window and DC; the DC's state is
    // restored.
    unsafe {
        if GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_VISIBLE.0 as isize == 0 {
            return;
        }
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return;
        }
        let saved = SaveDC(hdc);
        let _ = OffsetViewportOrgEx(hdc, r.left - origin.0, r.top - origin.1, None);
        // Nothing of it, or of what is inside it, is in the bitmap.
        if IntersectClipRect(hdc, 0, 0, r.right - r.left, r.bottom - r.top) == NULLREGION {
            let _ = RestoreDC(hdc, saved);
            return;
        }
        let class = class_name(hwnd);
        // The windows inside a web view are another process's: they are
        // not sent anything.
        let web = class == "AluminiumWebView";
        let container = !web && class.starts_with("Aluminium");
        let mut flags = PRF_NONCLIENT | PRF_CLIENT | PRF_ERASEBKGND;
        if !container && !web {
            flags |= PRF_CHILDREN;
        }
        SendMessageW(
            hwnd,
            WM_PRINT,
            Some(WPARAM(hdc.0 as usize)),
            Some(LPARAM(flags as isize)),
        );
        if container {
            if let Some(children) = orders.get(&(hwnd.0 as isize)) {
                for c in children {
                    print(*c, hdc, (r.left, r.top), orders);
                }
            } else {
                let first = GetWindow(hwnd, GW_CHILD).ok();
                let mut child = first.and_then(|c| GetWindow(c, GW_HWNDLAST).ok());
                while let Some(c) = child.filter(|c| !c.0.is_null()) {
                    print(c, hdc, (r.left, r.top), orders);
                    child = GetWindow(c, GW_HWNDPREV).ok();
                }
            }
        }
        let _ = RestoreDC(hdc, saved);
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut name = [0u16; 64];
    // SAFETY: the buffer is valid for writes.
    let len = unsafe { GetClassNameW(hwnd, &mut name) }.max(0);
    String::from_utf16_lossy(&name[..len as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACE: Rgba = Rgba::rgb(240, 240, 240);
    const CARD: Rgba = Rgba::rgb(255, 250, 245);
    const WASH: Rgba = Rgba::new(0, 0, 0, 20);

    /// A window of 200 by 100 pixels which fills a round card with a border.
    fn on_a_card(fill: Rgba) -> Behind {
        let card = Layer {
            rect: rect_at((-1, -1), (202, 102)),
            radii: CornerRadii::all(16.0),
            clips: Vec::new(),
            fill: Some(fill),
            border: Some((Rgba::rgb(90, 90, 90), 1.0)),
            shadows: Vec::new(),
        };
        Behind {
            base: Base::Color(FACE),
            clips: vec![card.inside()],
            layers: vec![card],
            size: (200, 100),
        }
    }

    /// Something in the window's middle, cut by the card too.
    fn wash(of: &Behind) -> Layer {
        Layer {
            rect: rect_at((50, 20), (60, 30)),
            radii: CornerRadii::all(4.0),
            clips: of.clips.clone(),
            fill: Some(WASH),
            border: None,
            shadows: Vec::new(),
        }
    }

    #[test]
    fn a_painter_gets_only_what_shows_inside_the_curves_round_it() {
        // All that shows of an opaque card inside its own outline is its
        // fill, corners or not.
        let whole = on_a_card(CARD);
        assert_eq!(whole.flat(), None);
        assert_eq!(whole.clone().inside().flat(), Some(CARD));

        // What is on the card stays, uncut: the card's curve cuts it later.
        let mut more = whole.clone();
        more.layers.push(wash(&whole));
        let inside = more.inside();
        assert_eq!((inside.layers.len(), inside.flat()), (1, None));
        assert!(inside.layers[0].clips.is_empty());
        assert!(matches!(inside.base, Base::Color(CARD)));

        // Through a translucent card what is under it shows.
        let inside = on_a_card(WASH).inside();
        assert_eq!(inside.layers.len(), 1);
        assert!(matches!(inside.base, Base::Color(FACE)));

        // One that ends in the window hides nothing beside it.
        let mut short = on_a_card(CARD);
        short.layers[0].rect.bottom = 60.0;
        short.clips.clear();
        assert_eq!(short.inside().layers.len(), 1);
    }

    #[test]
    fn a_shadow_on_an_opaque_layer_outlives_what_is_under_it() {
        let mut all = on_a_card(CARD);
        let shadow = ChildShadow {
            rect: rect_at((20, 20), (40, 40)),
            radii: CornerRadii::all(4.0),
            color: WASH,
            offset: (0.0, 2.0),
            blur: 8.0,
        };
        all.layers[0].shadows.push(shadow.clone());
        all.layers.insert(0, wash(&on_a_card(CARD)));
        let inside = all.inside();
        assert_eq!(inside.layers.len(), 1);
        let left = &inside.layers[0];
        assert_eq!(
            (left.fill, left.border, left.shadows.len()),
            (None, None, 1)
        );
        assert!(matches!(inside.base, Base::Color(CARD)));
    }
}
