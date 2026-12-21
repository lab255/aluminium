//! What a drawn menu does, without the `windows` crate, so it is tested on
//! every host: its rows and columns, where it goes on the screen, which row
//! a key or a typed letter reaches, and when a pointer on its way to an open
//! submenu keeps it open. Everything is in device pixels.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use aluminium_core::protocol::{Icon, MenuItemStyle, NativeMenu, NativeMenuEntry, NativeMenuItem};
use aluminium_core::theme::MenuLook;

use crate::alert_layout::Area;
use crate::logic::to_px;
use crate::menu_logic::shortcut_text;

/// The sizes the theme does not give, WinUI's (`MenuFlyout_themeresources`),
/// in points: a mark or an icon, the gap after it, the gap before a
/// shortcut or a chevron, a chevron, and the narrowest and widest menu.
const ICON: f32 = 16.0;
const ICON_GAP: f32 = 12.0;
const TAIL_GAP: f32 = 24.0;
const CHEVRON: f32 = 12.0;
const MIN_WIDTH: f32 = 96.0;
const MAX_WIDTH: f32 = 456.0;
/// The strips a menu too tall for the screen scrolls by.
const STRIP: f32 = 16.0;
/// How far a submenu lies over its parent's edge.
const OVERLAP: f32 = 4.0;

/// One row of a menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Row {
    /// Its entry in the menu.
    pub(crate) entry: usize,
    pub(crate) kind: RowKind,
    /// Its place in the menu's whole list, scrolled or not.
    pub(crate) top: i32,
    pub(crate) height: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RowKind {
    Item { enabled: bool },
    Submenu,
    Separator,
}

impl Row {
    /// Whether the pointer and the keyboard can be on it.
    pub(crate) fn selectable(&self) -> bool {
        matches!(
            self.kind,
            RowKind::Item { enabled: true } | RowKind::Submenu
        )
    }
}

/// A menu laid out at one DPI. Horizontal places are from the menu's left
/// edge.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Layout {
    pub(crate) rows: Vec<Row>,
    /// Around the rows: border and padding, on the left and top, then on
    /// the right and bottom.
    pub(crate) inset_x: i32,
    pub(crate) inset_y: i32,
    pub(crate) inset_right: i32,
    pub(crate) inset_bottom: i32,
    pub(crate) border: i32,
    pub(crate) width: i32,
    /// With every row showing.
    pub(crate) height: i32,
    pub(crate) rows_height: i32,
    /// A check mark's, an icon's and the title's left edge.
    pub(crate) mark_x: Option<i32>,
    pub(crate) icon_x: Option<i32>,
    pub(crate) text_x: i32,
    /// The title's right edge at most.
    pub(crate) text_right: i32,
    /// A shortcut's right edge, and a chevron's.
    pub(crate) tail_right: i32,
    pub(crate) icon: i32,
    pub(crate) chevron: i32,
    pub(crate) strip: i32,
}

/// The icon an item shows: its own, or for a destructive item without one
/// a warning sign, so that what sets it apart is not its colour alone (a
/// contrast theme, or a reader who cannot tell red).
pub(crate) fn icon_of(item: &NativeMenuItem) -> Option<Icon> {
    let destructive = item.style.known() == MenuItemStyle::Destructive;
    item.icon.or(destructive.then_some(Icon::Warning))
}

/// Lay `menu` out as `look` says at `dpi`; `measure` is a text's width.
pub(crate) fn layout(
    menu: &NativeMenu,
    look: &MenuLook,
    dpi: u32,
    mut measure: impl FnMut(&str) -> i32,
) -> Layout {
    let px = |v: f32| to_px(v, dpi);
    // A hairline stays one.
    let line = |v: f32| if v > 0.0 { px(v).max(1) } else { 0 };
    let border = line(look.border_width);
    let (inset_x, inset_y) = (
        border + px(look.padding.left),
        border + px(look.padding.top),
    );
    let (inset_right, inset_bottom) = (
        border + px(look.padding.right),
        border + px(look.padding.bottom),
    );
    let item_height = px(look.item_height).max(1);
    // The gap between two highlights, with the line in its middle.
    let separator_height = line(look.separator_width) + px(look.padding.top);
    let (mut title, mut tail) = (0, 0);
    let (mut marks, mut icons) = (false, false);
    let mut rows = Vec::with_capacity(menu.entries.len());
    let mut top = 0;
    for (entry, e) in menu.entries.iter().enumerate() {
        let (kind, height) = match e {
            NativeMenuEntry::Item(item) => {
                title = title.max(measure(&item.title));
                if let Some(text) = item.shortcut.and_then(shortcut_text) {
                    tail = tail.max(measure(&text));
                }
                marks |= item.checked.is_some();
                icons |= icon_of(item).is_some();
                let enabled = item.enabled;
                (RowKind::Item { enabled }, item_height)
            }
            NativeMenuEntry::Submenu(sub) => {
                title = title.max(measure(&sub.title));
                tail = tail.max(px(CHEVRON));
                (RowKind::Submenu, item_height)
            }
            NativeMenuEntry::Separator => (RowKind::Separator, separator_height),
            _ => continue,
        };
        rows.push(Row {
            entry,
            kind,
            top,
            height,
        });
        top += height;
    }
    let mut x = inset_x + px(look.item_padding.left);
    let mut column = |shown: bool| {
        shown.then(|| {
            let at = x;
            x += px(ICON + ICON_GAP);
            at
        })
    };
    let (mark_x, icon_x) = (column(marks), column(icons));
    let text_x = x;
    let tail_room = if tail > 0 { px(TAIL_GAP) + tail } else { 0 };
    let after = px(look.item_padding.right) + inset_right;
    let width = (text_x + title + tail_room + after).clamp(px(MIN_WIDTH), px(MAX_WIDTH));
    Layout {
        rows,
        inset_x,
        inset_y,
        inset_right,
        inset_bottom,
        border,
        width,
        height: top + inset_y + inset_bottom,
        rows_height: top,
        mark_x,
        icon_x,
        text_x,
        text_right: (width - after - tail_room).max(text_x),
        tail_right: width - after,
        icon: px(ICON),
        chevron: px(CHEVRON),
        strip: px(STRIP),
    }
}

/// The part of a menu that shows, when it is `height` tall: its rows from
/// `scroll` on, between the strips a menu too tall has.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct View {
    /// The first row's place, from the menu's top, were nothing scrolled.
    pub(crate) top: i32,
    pub(crate) height: i32,
    pub(crate) scroll: i32,
    pub(crate) max_scroll: i32,
}

/// What a point in a menu is on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Spot {
    Row(usize),
    /// The strip that scrolls up (`true`) or down.
    Strip(bool),
    Nothing,
}

impl Layout {
    pub(crate) fn view(&self, height: i32, scroll: i32) -> View {
        let scrolls = height < self.height;
        let strips = if scrolls { self.strip } else { 0 };
        let shown = (height - self.inset_y - self.inset_bottom - 2 * strips).max(1);
        let max_scroll = if scrolls {
            (self.rows_height - shown).max(0)
        } else {
            0
        };
        View {
            top: self.inset_y + strips,
            height: if scrolls { shown } else { self.rows_height },
            scroll: scroll.clamp(0, max_scroll),
            max_scroll,
        }
    }

    /// Row `row`'s highlight, from the menu's top left corner. It may lie
    /// outside the view.
    pub(crate) fn row_area(&self, row: usize, view: &View) -> Area {
        let r = self.rows[row];
        Area {
            x: self.inset_x,
            y: view.top + r.top - view.scroll,
            w: self.width - self.inset_x - self.inset_right,
            h: r.height,
        }
    }

    /// What (`x`, `y`), from the menu's top left corner, is on.
    pub(crate) fn spot(&self, view: &View, x: i32, y: i32) -> Spot {
        if x < 0 || x >= self.width {
            return Spot::Nothing;
        }
        if view.max_scroll > 0 && y < view.top {
            return Spot::Strip(true);
        }
        if view.max_scroll > 0 && y >= view.top + view.height {
            return Spot::Strip(false);
        }
        let at = y - view.top + view.scroll;
        if y < view.top || y >= view.top + view.height {
            return Spot::Nothing;
        }
        self.rows
            .iter()
            .position(|r| at >= r.top && at < r.top + r.height)
            .map_or(Spot::Nothing, Spot::Row)
    }

    /// The scroll that brings `row` into view, moving as little as it can.
    pub(crate) fn reveal(&self, row: usize, view: &View) -> i32 {
        let r = self.rows[row];
        view.scroll
            .min(r.top)
            .max(r.top + r.height - view.height)
            .clamp(0, view.max_scroll)
    }
}

/// What a menu opens from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Anchor {
    /// The pointer, or a point the app names: the menu's top left corner.
    Point(i32, i32),
    /// A button: under it, their right edges in line.
    UnderRight(Area),
}

/// Where a menu that is `width` × `height` goes in work area `work`: from
/// its anchor, over to the other side of it where it does not fit, and
/// along the edge where it fits on neither. A menu taller than the room it
/// gets comes back shorter: it scrolls.
pub(crate) fn place(anchor: Anchor, (width, height): (i32, i32), work: Area) -> Area {
    let width = width.min(work.w);
    let slide = |x: i32| x.min(work.right() - width).max(work.x);
    match anchor {
        Anchor::Point(x, y) => {
            let x = if x + width > work.right() && x - width >= work.x {
                (x - width).min(work.right() - width)
            } else {
                slide(x)
            };
            let h = height.min(work.h);
            let y = if y + h > work.bottom() && y - h >= work.y {
                (y - h).min(work.bottom() - h)
            } else {
                y.min(work.bottom() - h).max(work.y)
            };
            Area { x, y, w: width, h }
        }
        Anchor::UnderRight(button) => {
            let x = slide(button.right() - width);
            let below = work.bottom() - button.bottom();
            let above = button.y - work.y;
            // Never over the button, unless it leaves no room at all.
            let (y, h) = if height <= below || (below >= above && below > 0) {
                (button.bottom().max(work.y), height.min(below))
            } else if above > 0 {
                let h = height.min(above);
                (button.y - h, h)
            } else {
                let h = height.min(work.h);
                (work.bottom() - h, h)
            };
            // A button partly or wholly off the work area (below it, say)
            // leaves the menu inside it all the same.
            let h = h.min(work.h);
            let y = y.min(work.bottom() - h).max(work.y);
            Area { x, y, w: width, h }
        }
    }
}

/// Where the submenu of the row whose highlight is `row` goes, `parent`
/// being its menu: beside it with the first items in line (`inset_y` is the
/// submenu's), on the side its parent opened to (`to_left`) while there is
/// room, else on the other. Returns the side it took.
pub(crate) fn place_submenu(
    parent: Area,
    row: Area,
    (width, height): (i32, i32),
    inset_y: i32,
    to_left: bool,
    work: Area,
    dpi: u32,
) -> (Area, bool) {
    let overlap = to_px(OVERLAP, dpi);
    let width = width.min(work.w);
    let right = parent.right() - overlap;
    let left = parent.x + overlap - width;
    let fits_right = right + width <= work.right();
    let fits_left = left >= work.x;
    let to_left = match (fits_left, fits_right) {
        (true, true) => to_left,
        (true, false) => true,
        (false, true) => false,
        (false, false) => parent.x - work.x > work.right() - parent.right(),
    };
    let x = if to_left { left } else { right };
    let h = height.min(work.h);
    let area = Area {
        x: x.min(work.right() - width).max(work.x),
        y: (row.y - inset_y).min(work.bottom() - h).max(work.y),
        w: width,
        h,
    };
    (area, to_left)
}

/// Where a key moves the highlight.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Move {
    Next,
    Previous,
    First,
    Last,
}

/// The row a [`Move`] from `from` reaches: separators and disabled items are
/// passed over, and the ends join. `None` in a menu with nothing to choose.
pub(crate) fn step(rows: &[Row], from: Option<usize>, by: Move) -> Option<usize> {
    let n = rows.len();
    let (start, back) = match (by, from) {
        (Move::Next, Some(at)) => (at + 1, false),
        (Move::Previous, Some(at)) => (at + n - 1, true),
        (Move::First | Move::Next, _) => (0, false),
        (Move::Last | Move::Previous, _) => (n.saturating_sub(1), true),
    };
    (0..n)
        .map(|i| {
            if back {
                (start + n - i) % n
            } else {
                (start + i) % n
            }
        })
        .find(|&i| rows[i].selectable())
}

/// What a typed character finds in a menu: the rows whose title starts with
/// it, from the one after `from`. One alone is chosen at once; of several
/// the next is highlighted.
pub(crate) fn typed(
    menu: &NativeMenu,
    rows: &[Row],
    from: Option<usize>,
    character: char,
) -> Option<(usize, bool)> {
    let fold = |c: char| c.to_lowercase().next();
    let wanted = fold(character)?;
    let matches: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].selectable())
        .filter(|&i| {
            let title = title(&menu.entries[rows[i].entry]);
            title.trim_start().chars().next().and_then(fold) == Some(wanted)
        })
        .collect();
    let next = matches
        .iter()
        .find(|&&i| from.is_none_or(|f| i > f))
        .or(matches.first())?;
    Some((*next, matches.len() == 1))
}

/// An entry's title; empty for a separator.
pub(crate) fn title(entry: &NativeMenuEntry) -> &str {
    match entry {
        NativeMenuEntry::Item(item) => &item.title,
        NativeMenuEntry::Submenu(sub) => &sub.title,
        _ => "",
    }
}

/// The item or submenu of `row`.
pub(crate) fn item_of<'a>(menu: &'a NativeMenu, row: &Row) -> Option<&'a NativeMenuItem> {
    match &menu.entries[row.entry] {
        NativeMenuEntry::Item(item) => Some(item),
        _ => None,
    }
}

pub(crate) fn submenu_of<'a>(menu: &'a NativeMenu, row: &Row) -> Option<&'a NativeMenu> {
    match &menu.entries[row.entry] {
        NativeMenuEntry::Submenu(sub) => Some(sub),
        _ => None,
    }
}

/// Whether a pointer that went from `from` to `to` is on its way into the
/// submenu at `submenu`: inside the triangle from where it was to the near
/// edge's two corners. A submenu then stays open though the pointer crosses
/// its parent's other rows.
pub(crate) fn heads_for(from: (i32, i32), to: (i32, i32), submenu: Area) -> bool {
    // The near edge: the one on the pointer's side.
    let edge = if from.0 < submenu.x {
        submenu.x
    } else if from.0 >= submenu.right() {
        submenu.right()
    } else {
        return false;
    };
    let toward = (edge - from.0).signum();
    if (to.0 - from.0).signum() != toward {
        return false;
    }
    let side = |corner: i32| {
        let (ax, ay) = (i64::from(edge - from.0), i64::from(corner - from.1));
        let (bx, by) = (i64::from(to.0 - from.0), i64::from(to.1 - from.1));
        (ax * by - ay * bx) * i64::from(toward)
    };
    side(submenu.y) >= 0 && side(submenu.bottom()) <= 0
}

// ---------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------

/// How much of pixel (`x`, `y`) the rounded rectangle `area` covers, 0 to 1.
fn coverage(area: Area, radius: f32, x: i32, y: i32) -> f32 {
    let (hw, hh) = (area.w as f32 / 2.0, area.h as f32 / 2.0);
    let radius = radius.min(hw).min(hh).max(0.0);
    let dx = (x as f32 + 0.5 - area.x as f32 - hw).abs() - (hw - radius);
    let dy = (y as f32 + 0.5 - area.y as f32 - hh).abs() - (hh - radius);
    let outside = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
    (0.5 - outside).clamp(0.0, 1.0)
}

/// An opaque picture being painted: blue, green, red and an unused byte, as
/// GDI has them, top row first.
pub(crate) struct Canvas<'a> {
    pub(crate) pixels: &'a mut [u8],
    pub(crate) width: i32,
    pub(crate) height: i32,
}

impl Canvas<'_> {
    fn blend(&mut self, x: i32, y: i32, [r, g, b]: [u8; 3], a: f32) {
        let at = ((y * self.width + x) * 4) as usize;
        for (under, over) in self.pixels[at..at + 3].iter_mut().zip([b, g, r]) {
            *under = (f32::from(*under) * (1.0 - a) + f32::from(over) * a).round() as u8;
        }
    }

    /// Fill `area`, its corners rounded, between rows `clip`.
    pub(crate) fn fill(&mut self, area: Area, radius: f32, color: [u8; 3], clip: (i32, i32)) {
        for y in area.y.max(clip.0).max(0)..area.bottom().min(clip.1).min(self.height) {
            for x in area.x.max(0)..area.right().min(self.width) {
                self.blend(x, y, color, coverage(area, radius, x, y));
            }
        }
    }

    /// A line `width` wide just inside `area`'s rounded edge.
    pub(crate) fn outline(&mut self, area: Area, radius: f32, width: i32, color: [u8; 3]) {
        let inner = Area {
            x: area.x + width,
            y: area.y + width,
            w: (area.w - 2 * width).max(0),
            h: (area.h - 2 * width).max(0),
        };
        for y in area.y.max(0)..area.bottom().min(self.height) {
            for x in area.x.max(0)..area.right().min(self.width) {
                let ring =
                    coverage(area, radius, x, y) - coverage(inner, radius - width as f32, x, y);
                if ring > 0.0 {
                    self.blend(x, y, color, ring);
                }
            }
        }
    }
}

/// A shadow in pixels: how far it is from its menu, how much it is blurred,
/// and its colour with its strength.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Shadow {
    pub(crate) dx: i32,
    pub(crate) dy: i32,
    pub(crate) blur: i32,
    pub(crate) color: [u8; 3],
    pub(crate) alpha: u8,
}

/// The room around a menu for its shadow: left, top, right, bottom.
pub(crate) fn margins(shadow: Option<Shadow>) -> [i32; 4] {
    shadow.map_or([0; 4], |s| {
        [
            (s.blur - s.dx).max(0),
            (s.blur - s.dy).max(0),
            (s.blur + s.dx).max(0),
            (s.blur + s.dy).max(0),
        ]
    })
}

/// A menu's shadow: how strong it is at each pixel of the menu's window,
/// which is the menu and its [`margins`]. The blur is a Gaussian's, whose
/// deviation is half the blur's radius, as three box blurs.
pub(crate) fn shadow_mask(size: (i32, i32), radius: f32, shadow: Shadow) -> Vec<u8> {
    let [l, t, r, b] = margins(Some(shadow));
    let (w, h) = ((size.0 + l + r) as usize, (size.1 + t + b) as usize);
    let caster = Area {
        x: l + shadow.dx,
        y: t + shadow.dy,
        w: size.0,
        h: size.1,
    };
    let strength = f32::from(shadow.alpha);
    let mut mask: Vec<f32> = (0..w * h)
        .map(|i| coverage(caster, radius, (i % w) as i32, (i / w) as i32) * strength)
        .collect();
    // Three boxes this wide have the deviation blur / 2.
    let half = ((shadow.blur as f32 / 2.0).powi(2) * 4.0 + 1.0).sqrt() as usize / 2;
    let mut line = vec![0.0; w.max(h)];
    for _ in 0..3 {
        for y in 0..h {
            box_blur(&mut mask, y * w, 1, w, half, &mut line);
        }
        for x in 0..w {
            box_blur(&mut mask, x, w, h, half, &mut line);
        }
    }
    mask.into_iter().map(|a| a.round() as u8).collect()
}

/// Average each of the `n` values from `start`, `stride` apart, with the
/// `half` before and after it; past the ends is nothing.
fn box_blur(v: &mut [f32], start: usize, stride: usize, n: usize, half: usize, line: &mut [f32]) {
    if half == 0 {
        return;
    }
    let scale = 1.0 / (2 * half + 1) as f32;
    let mut sum: f32 = (0..half.min(n)).map(|i| v[start + i * stride]).sum();
    for i in 0..n {
        if i + half < n {
            sum += v[start + (i + half) * stride];
        }
        line[i] = sum * scale;
        if i >= half {
            sum -= v[start + (i - half) * stride];
        }
    }
    for i in 0..n {
        v[start + i * stride] = line[i].max(0.0);
    }
}

/// The menu's window, premultiplied: `body` (as [`Canvas`] has it) with its
/// corners rounded, over its shadow (`mask`, from [`shadow_mask`]).
pub(crate) fn compose(
    body: &[u8],
    size: (i32, i32),
    radius: f32,
    shadow: Option<(Shadow, &[u8])>,
    out: &mut [u8],
) {
    let [l, t, r, b] = margins(shadow.map(|(s, _)| s));
    let (w, h) = (size.0 + l + r, size.1 + t + b);
    let whole = Area {
        x: 0,
        y: 0,
        w: size.0,
        h: size.1,
    };
    for y in 0..h {
        for x in 0..w {
            let at = (y * w + x) as usize;
            let (under, dark) = match shadow {
                Some((s, mask)) => (s.color, f32::from(mask[at]) / 255.0),
                None => ([0; 3], 0.0),
            };
            let (bx, by) = (x - l, y - t);
            let inside = bx >= 0 && by >= 0 && bx < size.0 && by < size.1;
            let cover = if inside {
                coverage(whole, radius, bx, by)
            } else {
                0.0
            };
            let px = &mut out[at * 4..at * 4 + 4];
            for (channel, value) in px[..3].iter_mut().enumerate() {
                let over = if inside {
                    f32::from(body[((by * size.0 + bx) * 4) as usize + channel])
                } else {
                    0.0
                };
                let below = f32::from(under[2 - channel]) * dark;
                *value = (over * cover + below * (1.0 - cover)).round() as u8;
            }
            px[3] = ((cover + dark * (1.0 - cover)) * 255.0).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aluminium_core::protocol::{Icon, Key, MenuItemId, Modifiers, Shortcut};
    use aluminium_core::theme::{Theme, ThemePlace};

    const WORK: Area = Area {
        x: 0,
        y: 0,
        w: 1000,
        h: 800,
    };

    fn area(x: i32, y: i32, w: i32, h: i32) -> Area {
        Area { x, y, w, h }
    }

    fn item(title: &str, enabled: bool) -> NativeMenuEntry {
        let mut item = NativeMenuItem::new(MenuItemId(1), title);
        item.enabled = enabled;
        NativeMenuEntry::Item(item)
    }

    fn menu(entries: Vec<NativeMenuEntry>) -> NativeMenu {
        let mut menu = NativeMenu::new("");
        menu.entries = entries;
        menu
    }

    fn sample() -> NativeMenu {
        menu(vec![
            item("Open", true),
            item("Rename", false),
            NativeMenuEntry::Separator,
            NativeMenuEntry::Submenu({
                let mut more = menu(vec![item("Delete", true)]);
                more.title = "More".into();
                more
            }),
            item("Move", true),
            item("Off", false),
        ])
    }

    fn look() -> MenuLook {
        let app = aluminium_core::App::new().theme(Theme::fluent());
        let core = aluminium_core::UiCore::new(app);
        core.init();
        core.theme_at(ThemePlace::App).expect("a theme").menu()
    }

    /// Ten pixels a character.
    fn laid_out(menu: &NativeMenu, dpi: u32) -> Layout {
        layout(menu, &look(), dpi, |t| t.chars().count() as i32 * 10)
    }

    #[test]
    fn a_fluent_menu_has_winuis_sizes_at_every_scale() {
        let m = sample();
        let l = laid_out(&m, 96);
        assert_eq!((l.border, l.inset_x, l.inset_y), (1, 5, 3));
        assert_eq!(l.rows[0].height, 32);
        assert_eq!(l.rows[2].height, 3, "the line and its gap");
        assert_eq!(l.rows_height, 5 * 32 + 3);
        assert_eq!(l.height, l.rows_height + 6);
        assert_eq!(l.text_x, 5 + 11, "no mark or icon: no room for one");
        // Six letters, the gap before the chevron, and the chevron.
        assert_eq!(l.width, 16 + 60 + 24 + 12 + 16);
        let l = laid_out(&m, 192);
        assert_eq!((l.border, l.rows[0].height, l.icon), (2, 64, 32));
        assert_eq!((l.inset_x, l.inset_y), (10, 6));
    }

    /// A mark column when an item can be checked, an icon column when one
    /// has an icon, and the shortcuts in line at the right.
    #[test]
    fn marks_icons_and_shortcuts_have_columns_of_their_own() {
        let mut entries = vec![item("One", true), item("Two", true)];
        let with = |entries: &mut Vec<_>, i: usize, f: &dyn Fn(&mut NativeMenuItem)| {
            if let NativeMenuEntry::Item(item) = &mut entries[i] {
                f(item)
            }
        };
        with(&mut entries, 0, &|i| i.checked = Some(false));
        let l = laid_out(&menu(entries.clone()), 96);
        assert_eq!((l.mark_x, l.icon_x, l.text_x), (Some(16), None, 44));
        with(&mut entries, 1, &|i| i.icon = Some(Icon::Copy));
        with(&mut entries, 1, &|i| {
            i.shortcut = Some(Shortcut::new(Key::Character('c'), Modifiers::CONTROL))
        });
        let l = laid_out(&menu(entries), 96);
        assert_eq!((l.mark_x, l.icon_x, l.text_x), (Some(16), Some(44), 72));
        assert_eq!(l.tail_right - l.text_right, 24 + 60, "Ctrl+C and its gap");
        assert_eq!(l.width, l.tail_right + 16);
    }

    /// Review round 1: a destructive item is told apart by more than its
    /// colour. Without an icon of its own it shows a warning sign, which
    /// needs the icon column; with one, its own.
    #[test]
    fn a_destructive_item_has_a_mark_besides_its_colour() {
        let mut entries = vec![item("Keep", true), item("Discard", true)];
        if let NativeMenuEntry::Item(i) = &mut entries[1] {
            i.style = MenuItemStyle::Destructive;
        }
        let l = laid_out(&menu(entries.clone()), 96);
        assert!(l.icon_x.is_some(), "a column for the sign");
        let of = |e: &NativeMenuEntry| match e {
            NativeMenuEntry::Item(i) => icon_of(i),
            _ => None,
        };
        assert_eq!(of(&entries[0]), None);
        assert_eq!(of(&entries[1]), Some(Icon::Warning));
        if let NativeMenuEntry::Item(i) = &mut entries[1] {
            i.icon = Some(Icon::Delete);
        }
        assert_eq!(of(&entries[1]), Some(Icon::Delete), "its own icon");
    }

    #[test]
    fn a_menu_is_never_narrower_or_wider_than_winuis() {
        assert_eq!(laid_out(&menu(vec![item("A", true)]), 96).width, 96);
        let long = "x".repeat(400);
        let l = laid_out(&menu(vec![item(&long, true)]), 96);
        assert_eq!((l.width, l.text_right), (456, 440), "the title is cut");
    }

    #[test]
    fn a_menu_goes_to_the_other_side_or_along_the_edge_where_it_does_not_fit() {
        let size = (200, 300);
        let at = |x, y| place(Anchor::Point(x, y), size, WORK);
        assert_eq!(at(10, 20), area(10, 20, 200, 300));
        assert_eq!(at(900, 700), area(700, 400, 200, 300));
        // Neither side holds it: along the edge.
        assert_eq!(
            place(Anchor::Point(150, 20), (900, 300), WORK),
            area(100, 20, 900, 300)
        );
        // A point outside the work area (over the taskbar).
        assert_eq!(at(990, 830), area(790, 500, 200, 300));
        // On a monitor left of and above the first.
        let left = area(-1920, -200, 1920, 1000);
        assert_eq!(
            place(Anchor::Point(-10, 790), size, left),
            area(-210, 490, 200, 300)
        );
        // Taller than the screen: all of it, and it scrolls.
        assert_eq!(
            place(Anchor::Point(10, 300), (200, 2000), WORK),
            area(10, 0, 200, 800)
        );
    }

    #[test]
    fn a_buttons_menu_is_under_it_or_over_it_but_never_on_it() {
        let button = area(500, 100, 40, 32);
        let under = |button, h| place(Anchor::UnderRight(button), (200, h), WORK);
        assert_eq!(under(button, 300), area(340, 132, 200, 300));
        let low = area(500, 700, 40, 32);
        assert_eq!(under(low, 300), area(340, 400, 200, 300));
        // Too tall for either side: the larger one.
        assert_eq!(under(low, 900), area(340, 0, 200, 700));
        assert_eq!(under(button, 900), area(340, 132, 200, 668));
        // At the left edge it slides right.
        assert_eq!(under(area(0, 100, 40, 32), 300).x, 0);
        // Review round 1: a button below the work area (a window partly
        // off the screen) leaves the menu inside it.
        for y in [WORK.bottom() + 10, WORK.bottom() - 10, WORK.y - 50] {
            let m = under(area(500, y, 40, 32), 200);
            assert!(m.y >= WORK.y && m.bottom() <= WORK.bottom(), "{y}: {m:?}");
            assert_eq!(m.h, 200, "{y}");
        }
    }

    /// Review round 1: the right and bottom padding are the theme's own,
    /// not the left and top again.
    #[test]
    fn each_side_has_its_own_padding() {
        let m = sample();
        let even = layout(&m, &look(), 96, |t| t.chars().count() as i32 * 10);
        let mut uneven = look();
        uneven.padding.right += 13.0;
        uneven.padding.bottom += 7.0;
        let l = layout(&m, &uneven, 96, |t| t.chars().count() as i32 * 10);
        assert_eq!((l.width - even.width, l.height - even.height), (13, 7));
        assert_eq!((l.inset_x, l.inset_y), (even.inset_x, even.inset_y));
        assert_eq!(
            (l.inset_right, l.inset_bottom),
            (even.inset_right + 13, even.inset_bottom + 7)
        );
        // The rows keep their place, and end before the right inset.
        assert_eq!(l.rows_height, even.rows_height);
        let view = l.view(l.height, 0);
        assert_eq!(view.height, l.rows_height, "nothing to scroll");
        let row = l.row_area(0, &view);
        assert_eq!(row.right(), l.width - l.inset_right);
    }

    #[test]
    fn a_submenu_opens_beside_its_row_and_keeps_its_side() {
        let parent = area(100, 100, 200, 300);
        let row = area(105, 200, 190, 32);
        let place =
            |parent, row, to_left| place_submenu(parent, row, (200, 150), 3, to_left, WORK, 96);
        assert_eq!(
            place(parent, row, false),
            (area(296, 197, 200, 150), false),
            "a little over its parent, the first items in line"
        );
        // No room at the right: to the left, and the next one stays there.
        let far = area(700, 100, 200, 300);
        let (sub, left) = place(far, row, false);
        assert_eq!((sub.x, left), (504, true));
        assert_eq!(place(sub, row, left), (area(308, 197, 200, 150), true));
        // Then back to the right where the left ends.
        assert!(!place(area(50, 100, 200, 300), row, true).1);
        // At the bottom it slides up.
        assert_eq!(place(parent, area(105, 700, 190, 32), false).0.y, 650);
    }

    #[test]
    fn the_arrows_pass_over_what_cannot_be_chosen_and_wrap() {
        let l = laid_out(&sample(), 96);
        let go = |from, by| step(&l.rows, from, by);
        assert_eq!(go(None, Move::Next), Some(0));
        assert_eq!(go(Some(0), Move::Next), Some(3));
        assert_eq!(go(Some(4), Move::Next), Some(0));
        assert_eq!(go(Some(0), Move::Previous), Some(4));
        assert_eq!(go(None, Move::Previous), Some(4));
        assert_eq!(go(Some(3), Move::First), Some(0));
        assert_eq!(go(Some(3), Move::Last), Some(4));
        let dead = laid_out(
            &menu(vec![item("A", false), NativeMenuEntry::Separator]),
            96,
        );
        assert_eq!(step(&dead.rows, None, Move::Next), None);
        assert_eq!(step(&[], None, Move::Last), None);
    }

    #[test]
    fn a_letter_chooses_the_only_match_and_goes_through_several() {
        let m = sample();
        let l = laid_out(&m, 96);
        let find = |from, c| typed(&m, &l.rows, from, c);
        assert_eq!(find(None, 'O'), Some((0, true)), "Off is disabled");
        assert_eq!(find(None, 'm'), Some((3, false)));
        assert_eq!(find(Some(3), 'm'), Some((4, false)));
        assert_eq!(find(Some(4), 'M'), Some((3, false)));
        assert_eq!(find(None, 'r'), None, "Rename is disabled");
        assert_eq!(find(None, 'z'), None);
    }

    #[test]
    fn a_menu_too_tall_scrolls_to_every_row_and_no_further() {
        let m = menu((0..50).map(|i| item(&format!("{i}"), true)).collect());
        let l = laid_out(&m, 96);
        let v = l.view(400, 0);
        assert_eq!((v.top, v.height), (3 + 16, 400 - 6 - 32));
        assert_eq!(v.max_scroll, 50 * 32 - v.height);
        assert_eq!(l.spot(&v, 20, 5), Spot::Strip(true));
        assert_eq!(l.spot(&v, 20, 395), Spot::Strip(false));
        assert_eq!(l.spot(&v, 20, 19), Spot::Row(0));
        let scroll = l.reveal(49, &v);
        assert_eq!(scroll, v.max_scroll);
        let end = l.view(400, scroll);
        assert_eq!(l.row_area(49, &end).bottom(), end.top + end.height);
        assert_eq!(l.reveal(49, &end), scroll, "already in view: stays");
        assert_eq!(l.reveal(0, &end), 0);
        assert_eq!(l.view(400, 99_999).scroll, v.max_scroll);
        // One that fits has no strips.
        let v = l.view(l.height, 5);
        assert_eq!((v.scroll, v.max_scroll, v.top), (0, 0, 3));
        assert_eq!(l.spot(&v, 20, 1), Spot::Nothing, "the padding");
        assert_eq!(l.spot(&v, -1, 40), Spot::Nothing);
        assert_eq!(l.spot(&v, 20, 3 + 33), Spot::Row(1));
    }

    #[test]
    fn a_pointer_going_to_the_submenu_keeps_it_open() {
        let right = area(300, 100, 200, 300);
        assert!(heads_for((200, 120), (220, 150), right), "diagonally down");
        assert!(heads_for((200, 120), (210, 121), right));
        assert!(!heads_for((200, 120), (202, 180), right), "past its corner");
        assert!(!heads_for((200, 120), (190, 130), right), "away from it");
        assert!(!heads_for((200, 120), (200, 140), right), "straight down");
        let left = area(0, 100, 200, 300);
        assert!(heads_for((250, 120), (230, 150), left));
        assert!(!heads_for((250, 120), (260, 150), left));
        assert!(!heads_for((250, 120), (248, 180), left));
    }

    /// Opaque inside, clear outside, the corners cut, the shadow below and
    /// never brighter than premultiplied colour allows.
    #[test]
    fn a_menu_is_opaque_with_round_corners_over_its_shadow() {
        let size = (60, 40);
        let mut body = vec![0u8; 60 * 40 * 4];
        let mut canvas = Canvas {
            pixels: &mut body,
            width: 60,
            height: 40,
        };
        canvas.fill(area(0, 0, 60, 40), 0.0, [250, 240, 230], (0, 40));
        canvas.outline(area(0, 0, 60, 40), 8.0, 1, [10, 20, 30]);
        canvas.fill(area(5, 5, 50, 20), 4.0, [1, 2, 3], (0, 40));
        let shadow = Shadow {
            dx: 0,
            dy: 4,
            blur: 8,
            color: [0; 3],
            alpha: 60,
        };
        let [l, t, r, b] = margins(Some(shadow));
        assert_eq!([l, t, r, b], [8, 4, 8, 12]);
        let mask = shadow_mask(size, 8.0, shadow);
        let (w, h) = (60 + l + r, 40 + t + b);
        assert_eq!(mask.len(), (w * h) as usize);
        let mut out = vec![0u8; mask.len() * 4];
        compose(&body, size, 8.0, Some((shadow, &mask)), &mut out);
        let at = |x: i32, y: i32| {
            let i = (((y + t) * w + x + l) * 4) as usize;
            <[u8; 4]>::try_from(&out[i..i + 4]).unwrap()
        };
        assert_eq!(at(30, 35), [230, 240, 250, 255], "blue first");
        assert_eq!(at(30, 0), [30, 20, 10, 255], "the border");
        assert_eq!(at(30, 15), [3, 2, 1, 255], "the highlight");
        assert!(at(0, 0)[3] < 60, "the corner is cut: {:?}", at(0, 0));
        assert!(at(30, 42)[3] > at(30, -2)[3], "the shadow is below");
        assert!(at(30, 51)[3] < 6, "and ends: {:?}", at(30, 51));
        assert!(out
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[..3].iter().all(|c| *c <= p[3])));
        // Without one there is nothing around the menu.
        let mut out = vec![9u8; body.len()];
        compose(&body, size, 8.0, None, &mut out);
        assert_eq!(out[..4], [0, 0, 0, 0]);
    }
}
