//! Where a control's focus ring may lie: what the control paints, and what
//! the clips round it leave (`docs/design/POLISH_CONTRACT.md`, rule 1).

use super::store::{LKey, Node};
use super::Tree;
use crate::protocol::{ColorValue, CornerRadii, NativeParent, Prop, Rect, SurfaceRole, WidgetId};
use crate::theme::{rings_its_parts, rings_outside};
use crate::view::ElementKind;

/// What [`Tree::ring_ground`] finds. Rectangles are in the widget's own
/// coordinates: its frame's top-left corner is (0, 0).
pub(crate) struct Ground {
    pub frame: Rect,
    pub radii: CornerRadii,
    /// The control has its ring outside what it shows ([`rings_outside`]):
    /// not one with a background or border of its own.
    pub outside: bool,
    /// Round what a control shows whose ring is round its parts
    /// ([`rings_its_parts`]), and its corners, if one part is as large as
    /// all of them.
    pub painted: Option<(Rect, Option<CornerRadii>)>,
    /// What all the clips it is in leave.
    pub room: Rect,
    /// The nearest of them, and where the widget is in its content.
    pub clip: NativeParent,
    pub origin: (f32, f32),
}

/// Whether `node` shows a background or a border.
fn paints(node: &Node) -> bool {
    let seen = |c: &ColorValue| !matches!(c, ColorValue::Rgba(c) if c.a == 0);
    let has = |f: fn(&Prop) -> Option<&ColorValue>| node.applied_props.iter().find_map(f);
    has(|p| match p {
        Prop::Background(c) => Some(c),
        _ => None,
    })
    .is_some_and(seen)
        || (border(node) > 0.0
            && has(|p| match p {
                Prop::BorderColor(c) => Some(c),
                _ => None,
            })
            .is_some_and(seen))
}

fn border(node: &Node) -> f32 {
    let width = node.applied_props.iter().find_map(|p| match p {
        Prop::BorderWidth(width) => Some(*width),
        _ => None,
    });
    width.unwrap_or(0.0)
}

/// The corners `node` is drawn with in `frame`.
fn radii(node: &Node, frame: Rect) -> CornerRadii {
    let radii = node.applied_props.iter().find_map(|p| match p {
        Prop::CornerRadius(r) => Some(CornerRadii::all(*r)),
        Prop::CornerRadii(r) => Some(*r),
        _ => None,
    });
    radii.unwrap_or_default().fitted(frame.width, frame.height)
}

/// Whether a backend with [`Capabilities::surface_roles`], the only one that
/// is sent roles, fills a surface for `role` by itself, so that its edge can
/// be seen. All do for each there is, as the theme's look for a role on the
/// others has a background too; a new role has to be decided on here.
///
/// [`Capabilities::surface_roles`]: crate::Capabilities::surface_roles
fn fills(role: SurfaceRole) -> bool {
    match role {
        // A rounded box: libadwaita's `card`.
        SurfaceRole::Group | SurfaceRole::Card => true,
        // A rounded panel with a shadow.
        SurfaceRole::Popover => true,
        // Square and filled, with no outline besides.
        SurfaceRole::Sidebar | SurfaceRole::Toolbar | SurfaceRole::Banner => true,
    }
}

/// Whether surface `node` can be seen to clip what is in it: it has an
/// outline of its own, or one its role gives it. Every surface clips its
/// children, but one that paints nothing and is square is there for layout
/// or input only, and a ring that ended at it would end at nothing.
fn clips(node: &Node) -> bool {
    paints(node)
        || node.applied_props.iter().any(|p| match p {
            Prop::Material(material) => material.is_some(),
            Prop::SurfaceRole(role) => role.is_some_and(fills),
            Prop::Shadow(shadow) => shadow.is_some(),
            Prop::CornerRadius(r) => *r > 0.0,
            Prop::CornerRadii(r) => *r != CornerRadii::all(0.0),
            _ => false,
        })
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    let right = (a.x + a.width).max(b.x + b.width);
    let bottom = (a.y + a.height).max(b.y + b.height);
    Rect::new(x, y, right - x, bottom - y)
}

fn intersection(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    Rect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
}

/// The way out from the widget to its window.
struct Walk {
    /// Where the widget is, in the coordinates of [`Emitted::frame`] for
    /// what is round it: its own place, less what is scrolled between.
    ///
    /// [`Emitted::frame`]: super::layout_pass::Emitted::frame
    at: (f32, f32),
    room: Option<Rect>,
    /// The first clip met, and where the widget is in its content.
    nearest: Option<(NativeParent, (f32, f32))>,
}

impl Walk {
    /// `area`, the visible part of `parent`'s content, cuts what is beyond.
    /// The widget is at `origin` in that content.
    fn cut(&mut self, area: Rect, parent: NativeParent, origin: (f32, f32)) {
        let (x, y) = self.at;
        let area = Rect::new(area.x - x, area.y - y, area.width, area.height);
        self.room = Some(match self.room {
            Some(room) => intersection(room, area),
            None => area,
        });
        self.nearest.get_or_insert((parent, origin));
    }

    /// Where the widget is in a content whose top-left corner is `from`'s.
    fn inside(&self, from: Rect) -> (f32, f32) {
        (self.at.0 - from.x, self.at.1 - from.y)
    }
}

impl Tree {
    fn emitted_frame(&self, key: LKey) -> Option<Rect> {
        Some(self.layout_memo.get(key)?.emitted.as_ref()?.frame())
    }

    /// What `widget` scrolls its content by, as the backend has it now.
    fn scrolled_by(&self, widget: WidgetId) -> (f32, f32) {
        let geometry = self.geometry.as_ref();
        let offset = geometry.and_then(|g| g.scroll_offset(widget));
        offset.unwrap_or((0.0, 0.0))
    }

    /// The tables with a header that `widget` is in a cell of.
    pub(crate) fn headed_tables(&self, widget: WidgetId) -> Vec<WidgetId> {
        let mut tables = Vec::new();
        let mut next = self.widget_lookup.get(&widget).copied();
        while let Some(key) = next {
            next = self.nodes.get(key).and_then(|n| n.parent);
            if next.is_none() {
                let Some(cell) = self.cells.iter().find(|c| c.root == key) else {
                    break;
                };
                let table = cell.cell.table;
                next = self.widget_lookup.get(&table).copied();
                let headed = |p: &Prop| matches!(p, Prop::TableModel(m) if m.header);
                let node = next.and_then(|key| self.nodes.get(key));
                if node.is_some_and(|n| n.applied_props.iter().any(headed)) {
                    tables.push(table);
                }
            }
        }
        tables
    }

    /// Where the ring of `widget` may lie, from the last layout and where
    /// the backend's scroll views are now. `headers` has the height of each
    /// of [`Self::headed_tables`]' headers. `None` for a widget that is gone
    /// or was not laid out.
    pub(crate) fn ring_ground(
        &self,
        widget: WidgetId,
        headers: &[(WidgetId, f32)],
    ) -> Option<Ground> {
        let start = *self.widget_lookup.get(&widget)?;
        let node = self.nodes.get(start)?;
        let own = self.emitted_frame(start)?;
        let role = node.applied_props.iter().find_map(|p| match p {
            Prop::AccessibilityRole(role) => Some(*role),
            _ => None,
        });
        let mut walk = Walk {
            at: (own.x, own.y),
            room: None,
            nearest: None,
        };
        let mut key = start;
        loop {
            let Some(parent) = self.nodes.get(key)?.parent else {
                // A root: the window's, or a table cell's, whose host cuts
                // what is in it, as the table does.
                let root = self.emitted_frame(key)?;
                if let Some(window) = self.windows.iter().find(|w| w.root == key) {
                    walk.cut(root, NativeParent::Window(window.id), walk.inside(root));
                    break;
                }
                let cell = self.cells.iter().find(|c| c.root == key)?;
                walk.cut(root, NativeParent::TableCell(cell.cell), walk.inside(root));
                key = *self.widget_lookup.get(&cell.cell.table)?;
                let table = self.emitted_frame(key)?;
                let id = cell.cell.table;
                let header = headers.iter().find(|(t, _)| *t == id);
                let header = header.map_or(0.0, |(_, height)| *height);
                // A backend that does not say has its rows at rest, under
                // the header.
                let offset = self.geometry.as_ref().and_then(|g| g.scroll_offset(id));
                let (dx, dy) = offset.unwrap_or((0.0, -header));
                let (x, y) = walk.inside(root);
                walk.at = (
                    table.x + cell.origin.0 + x - dx,
                    table.y + cell.origin.1 + y - dy,
                );
                let parent = NativeParent::TableCell(cell.cell);
                let body = Rect::new(
                    table.x,
                    table.y + header,
                    table.width,
                    (table.height - header).max(0.0),
                );
                walk.cut(body, parent, (x, y));
                continue;
            };
            let outer = self.nodes.get(parent)?;
            let area = self.emitted_frame(parent)?;
            match (outer.kind, outer.widget) {
                (ElementKind::Scroll, Some(id)) => {
                    let (dx, dy) = self.scrolled_by(id);
                    // In the content, which does not move under what is in it.
                    let origin = walk.inside(area);
                    walk.at = (walk.at.0 - dx, walk.at.1 - dy);
                    // A classic bar has a lane of its own beside the content.
                    let bars = self.taffy.layout(outer.taffy).ok()?.scrollbar_size;
                    let view = Rect::new(
                        area.x,
                        area.y,
                        (area.width - bars.width).max(0.0),
                        (area.height - bars.height).max(0.0),
                    );
                    walk.cut(view, NativeParent::ScrollContent(id), origin);
                }
                (ElementKind::SplitView, Some(split)) => {
                    let pane = outer.children.iter().position(|c| *c == key)? as u32;
                    let area = self.emitted_frame(key)?;
                    let parent = NativeParent::SplitPane { split, pane };
                    walk.cut(area, parent, walk.inside(area));
                }
                (ElementKind::Surface, Some(id)) if clips(outer) => {
                    let b = border(outer);
                    let inner = Rect::new(
                        area.x + b,
                        area.y + b,
                        (area.width - 2.0 * b).max(0.0),
                        (area.height - 2.0 * b).max(0.0),
                    );
                    walk.cut(inner, NativeParent::SurfaceContent(id), walk.inside(area));
                }
                _ => {}
            }
            key = parent;
        }
        let (clip, origin) = walk.nearest?;
        Some(Ground {
            frame: Rect::new(0.0, 0.0, own.width, own.height),
            radii: radii(node, own),
            outside: rings_outside(role) && !paints(node),
            painted: (rings_its_parts(role) && !paints(node))
                .then(|| self.painted(start, own))
                .flatten(),
            room: walk.room?,
            clip,
            origin,
        })
    }

    /// Round what shows in the content of `key`, a widget at `own`: labels,
    /// shapes and painting surfaces with a size, in its coordinates; and the
    /// corners of the surface that is as large as all of them, if one is (a
    /// switch's track, the box of a checkbox without a label).
    fn painted(&self, key: LKey, own: Rect) -> Option<(Rect, Option<CornerRadii>)> {
        let mut all: Option<Rect> = None;
        let mut surfaces = Vec::new();
        let mut inside = self.nodes.get(key)?.children.clone();
        while let Some(key) = inside.pop() {
            let Some(node) = self.nodes.get(key).filter(|n| !n.hidden) else {
                continue;
            };
            let shows = match node.kind {
                ElementKind::Surface => paints(node),
                _ => node.widget.is_some(),
            };
            let frame = self.emitted_frame(key).filter(|_| shows);
            if let Some(f) = frame.filter(|f| f.width > 0.0 && f.height > 0.0) {
                let f = Rect::new(f.x - own.x, f.y - own.y, f.width, f.height);
                all = Some(all.map_or(f, |all| union(all, f)));
                if node.kind == ElementKind::Surface {
                    surfaces.push((f, radii(node, f)));
                }
            }
            inside.extend(&node.children);
        }
        let all = all?;
        let whole = surfaces.into_iter().find(|(f, _)| *f == all);
        Some((all, whole.map(|(_, radii)| radii)))
    }
}
