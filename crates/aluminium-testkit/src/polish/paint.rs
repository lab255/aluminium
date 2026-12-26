//! What is painted over what (POL-2, `docs/design/POLISH_CONTRACT.md`):
//! one visible focus target, a focus ring nothing cuts, corners that share
//! a centre with the outline they follow, controls clear of the scroll
//! thumb and as wide as they need.
//!
//! These checks read a [`HeadlessUi`] after input and layout. Their
//! arithmetic is their own and the numbers they hold a scene to (a ring's
//! depth, a thumb's room, a minimum) are given by the caller: a check that
//! asked the core's own geometry for them would agree with any mistake in
//! it.

use super::{violation, Violation, EPSILON};
use aluminium_core::headless::{FakeWidget, HeadlessUi};
use aluminium_core::protocol::NativeParent;
use aluminium_core::{AccessibilityRole, ButtonRole, Rect, WidgetId, WidgetKind, WindowId};

/// The visible widgets of `window`, in the order they are painted.
fn painted(ui: &HeadlessUi, window: WindowId) -> Vec<WidgetId> {
    fn walk(ui: &HeadlessUi, parent: NativeParent, out: &mut Vec<WidgetId>) {
        for id in ui.native_children(parent) {
            if ui.widget(id).hidden {
                continue;
            }
            out.push(id);
            walk(ui, NativeParent::SurfaceContent(id), out);
            walk(ui, NativeParent::ScrollContent(id), out);
            if ui.widget(id).kind == WidgetKind::SplitView {
                for pane in 0..3 {
                    walk(ui, NativeParent::SplitPane { split: id, pane }, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(ui, NativeParent::Window(window), &mut out);
    out
}

fn ancestors(ui: &HeadlessUi, id: WidgetId) -> Vec<WidgetId> {
    let mut out = Vec::new();
    let mut parent = ui.widget(id).parent.container();
    while let Some(id) = parent {
        out.push(id);
        parent = ui.widget(id).parent.container();
    }
    out
}

fn describe(ui: &HeadlessUi, id: WidgetId) -> String {
    let w = ui.widget(id);
    let name = w.a11y_label.clone().unwrap_or_else(|| w.text.clone());
    format!("{:?} {id} {name:?} {:?}", w.kind, ui.absolute_frame(id))
}

/// Whether `w` puts ink on what is under it.
fn has_ink(w: &FakeWidget) -> bool {
    match w.kind {
        WidgetKind::Surface => {
            w.background.is_some_and(|c| c.a > 0)
                || (w.border_width > 0.0 && w.border_color.is_some_and(|c| c.a > 0))
        }
        WidgetKind::Scroll => false,
        WidgetKind::Label => !w.text.is_empty(),
        _ => true,
    }
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.x + a.width > b.x + EPSILON
        && b.x + b.width > a.x + EPSILON
        && a.y + a.height > b.y + EPSILON
        && b.y + b.height > a.y + EPSILON
}

fn within(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x - EPSILON
        && inner.y >= outer.y - EPSILON
        && inner.x + inner.width <= outer.x + outer.width + EPSILON
        && inner.y + inner.height <= outer.y + outer.height + EPSILON
}

/// Whether `w` is something the user operates by keyboard.
fn operable(w: &FakeWidget) -> bool {
    w.enabled
        && match w.kind {
            WidgetKind::Surface => w.focusable,
            WidgetKind::Button
            | WidgetKind::TextInput
            | WidgetKind::SecureInput
            | WidgetKind::TextArea
            | WidgetKind::Checkbox
            | WidgetKind::Switch
            | WidgetKind::Slider
            | WidgetKind::Select
            | WidgetKind::RadioGroup
            | WidgetKind::NumberInput
            | WidgetKind::Table
            | WidgetKind::DatePicker
            | WidgetKind::ColorWell => true,
            _ => false,
        }
}

/// The focus is on one thing the user can act on: on something, and not on
/// a container of controls (a dialog's panel), whose ring would point at
/// all of them. Where all of them destroy something the container has it: a
/// dialog leaves that to the user. While a modal surface is shown, the
/// focus is in the topmost one.
pub fn focus_is_on_a_control(ui: &HeadlessUi, window: WindowId) -> Vec<Violation> {
    let assertion = "focus_is_on_a_control";
    let Some(focused) = ui.focused() else {
        return vec![violation(assertion, "nothing has the focus".into())];
    };
    let order = painted(ui, window);
    let modal = order.iter().rev().find(|id| ui.widget(**id).chrome.modal);
    if let Some(modal) = modal.filter(|modal| !ancestors(ui, focused).contains(modal)) {
        return vec![violation(
            assertion,
            format!(
                "the focus is on {}, behind {}",
                describe(ui, focused),
                describe(ui, *modal)
            ),
        )];
    }
    let destroys = |id: WidgetId| ui.widget(id).button_role == ButtonRole::Destructive;
    let inside = order.into_iter().find(|id| {
        operable(ui.widget(*id)) && !destroys(*id) && ancestors(ui, *id).contains(&focused)
    });
    match inside {
        Some(control) => vec![violation(
            assertion,
            format!(
                "the focus is on {}, a container of {}",
                describe(ui, focused),
                describe(ui, control)
            ),
        )],
        None => Vec::new(),
    }
}

/// The focus ring drawn `depth` points deep inside `target`'s edge is all
/// there: inside every scroll view and window around it, with nothing
/// painted later, and not `thumb`, over any part of it.
pub fn focus_ring_is_whole(
    ui: &HeadlessUi,
    window: WindowId,
    target: WidgetId,
    depth: f32,
    thumb: Option<Rect>,
) -> Vec<Violation> {
    let assertion = "focus_ring_is_whole";
    let f = ui.absolute_frame(target);
    let sides = [
        ("top", Rect::new(f.x, f.y, f.width, depth)),
        (
            "bottom",
            Rect::new(f.x, f.y + f.height - depth, f.width, depth),
        ),
        ("left", Rect::new(f.x, f.y, depth, f.height)),
        (
            "right",
            Rect::new(f.x + f.width - depth, f.y, depth, f.height),
        ),
    ];
    let mut out = Vec::new();
    let mut hit = |what: String, frame: Rect| {
        for (side, strip) in sides {
            if overlap(strip, frame) {
                out.push(violation(
                    assertion,
                    format!(
                        "{what} covers the {side} of the ring round {}",
                        describe(ui, target)
                    ),
                ));
            }
        }
    };
    let order = painted(ui, window);
    let at = order.iter().position(|id| *id == target);
    for id in &order[at.map_or(0, |i| i + 1)..] {
        if has_ink(ui.widget(*id)) {
            hit(describe(ui, *id), ui.absolute_frame(*id));
        }
    }
    if let Some(thumb) = thumb {
        hit("the scroll thumb".into(), thumb);
    }
    for id in ancestors(ui, target) {
        if ui.widget(id).kind == WidgetKind::Scroll && !within(ui.absolute_frame(id), f) {
            out.push(violation(
                assertion,
                format!("{} cuts the ring", describe(ui, id)),
            ));
        }
    }
    out
}

/// A corner of a widget's box.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomRight,
    BottomLeft,
}

impl Corner {
    pub const ALL: [Corner; 4] = [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomRight,
        Corner::BottomLeft,
    ];
    pub const LEFT: [Corner; 2] = [Corner::TopLeft, Corner::BottomLeft];
    pub const RIGHT: [Corner; 2] = [Corner::TopRight, Corner::BottomRight];
}

/// Where the arc of `id`'s `corner` has its centre, and its radius: as the
/// backend gets it, which draws what it is given ([`radii_fit`]).
fn arc(ui: &HeadlessUi, id: WidgetId, corner: Corner) -> ((f32, f32), f32) {
    let f = ui.absolute_frame(id);
    let r = ui.widget(id).corner_radii;
    let r = match corner {
        Corner::TopLeft => r.top_left,
        Corner::TopRight => r.top_right,
        Corner::BottomRight => r.bottom_right,
        Corner::BottomLeft => r.bottom_left,
    };
    let x = match corner {
        Corner::TopLeft | Corner::BottomLeft => f.x + r,
        _ => f.x + f.width - r,
    };
    let y = match corner {
        Corner::TopLeft | Corner::TopRight => f.y + r,
        _ => f.y + f.height - r,
    };
    ((x, y), r)
}

/// The shadow of `id` is painted whole: all of [`Shadow::reach`] round it is
/// inside the window and every scroll view and clipping surface it is in.
/// What a backend gives it to paint on is that much larger than the
/// surface; what takes the pointer is not.
///
/// [`Shadow::reach`]: aluminium_core::protocol::Shadow::reach
pub fn shadow_is_whole(ui: &HeadlessUi, window: WindowId, id: WidgetId) -> Vec<Violation> {
    let assertion = "shadow_is_whole";
    let Some(shadow) = ui.widget(id).shadow else {
        return vec![violation(
            assertion,
            format!("{} has no shadow", describe(ui, id)),
        )];
    };
    let (f, reach) = (ui.absolute_frame(id), shadow.reach());
    let painted = Rect::new(
        f.x - reach.left,
        f.y - reach.top,
        f.width + reach.left + reach.right,
        f.height + reach.top + reach.bottom,
    );
    let w = &ui.windows[&window];
    let content = Rect::new(0.0, 0.0, w.width, w.height);
    let around = ancestors(ui, id)
        .into_iter()
        .filter(|a| ui.widget(*a).kind == WidgetKind::Scroll)
        .map(|a| (describe(ui, a), ui.absolute_frame(a)));
    around
        .chain([("the window".to_string(), content)])
        .filter(|(_, clip)| !within(*clip, painted))
        .map(|(what, _)| {
            violation(
                assertion,
                format!("{what} cuts the shadow of {}", describe(ui, id)),
            )
        })
        .collect()
}

/// Two corners of every box fit beside each other on each of its sides
/// (CSS's rule), so that a backend draws the radii it is given and cuts
/// none.
pub fn radii_fit(ui: &HeadlessUi, window: WindowId) -> Vec<Violation> {
    painted(ui, window)
        .into_iter()
        .filter(|id| {
            let (f, r) = (ui.absolute_frame(*id), ui.widget(*id).corner_radii);
            r.top_left + r.top_right > f.width + EPSILON
                || r.bottom_left + r.bottom_right > f.width + EPSILON
                || r.top_left + r.bottom_left > f.height + EPSILON
                || r.top_right + r.bottom_right > f.height + EPSILON
        })
        .map(|id| {
            let r = ui.widget(id).corner_radii;
            violation(
                "radii_fit",
                format!(
                    "{} has corners larger than its box: {r:?}",
                    describe(ui, id)
                ),
            )
        })
        .collect()
}

/// `inner`, a box attached to `outer`'s outline, follows it at `corners`:
/// their arcs share a centre, so the band between them is as wide round
/// the corner as beside it. Where the outer radius is no more than the
/// inset, the inner corner is square.
pub fn corners_follow(
    ui: &HeadlessUi,
    outer: WidgetId,
    inner: WidgetId,
    corners: &[Corner],
) -> Vec<Violation> {
    let assertion = "corners_follow";
    let mut out = Vec::new();
    let (o, i) = (ui.absolute_frame(outer), ui.absolute_frame(inner));
    for &corner in corners {
        let inset_x = match corner {
            Corner::TopLeft | Corner::BottomLeft => i.x - o.x,
            _ => o.x + o.width - i.x - i.width,
        };
        let ((ox, oy), or) = arc(ui, outer, corner);
        let ((ix, iy), ir) = arc(ui, inner, corner);
        let square = or <= inset_x + EPSILON && ir <= EPSILON;
        // Half a point: frames are on the pixel grid, radii are not.
        let same = (ox - ix).abs() <= 0.5 && (oy - iy).abs() <= 0.5;
        if !(square || same) {
            out.push(violation(
                assertion,
                format!(
                    "{corner:?}: {} has radius {ir} about ({ix}, {iy}), \
                     {} has {or} about ({ox}, {oy})",
                    describe(ui, inner),
                    describe(ui, outer),
                ),
            ));
        }
    }
    out
}

/// Nothing the user reads or operates in `scroll` lies in the strip
/// `room` points wide at its trailing edge, where the thumb runs when it
/// is widest. A list's rows may: a row's fill lies under the thumb, and
/// its texts are checked by themselves.
pub fn thumb_is_clear(ui: &HeadlessUi, scroll: WidgetId, room: f32) -> Vec<Violation> {
    let view = ui.absolute_frame(scroll);
    let edge = view.x + view.width - room;
    painted(ui, ui.window_of(scroll))
        .into_iter()
        .filter(|id| ancestors(ui, *id).contains(&scroll))
        .filter(|id| {
            let w = ui.widget(*id);
            let row = matches!(
                w.a11y_role,
                Some(AccessibilityRole::List | AccessibilityRole::ListItem)
            );
            !row && (operable(w) || (w.kind == WidgetKind::Label && !w.text.is_empty()))
        })
        .filter(|id| {
            let f = ui.absolute_frame(*id);
            f.width > 0.0 && f.x + f.width > edge + EPSILON
        })
        .map(|id| {
            violation(
                "thumb_is_clear",
                format!("{} reaches past x {edge}", describe(ui, id)),
            )
        })
        .collect()
}

/// Every visible number input is at least `min` wide: its value and both
/// its buttons are there, and in the frame of the themed field it is in.
pub fn number_inputs_are_whole(ui: &HeadlessUi, window: WindowId, min: f32) -> Vec<Violation> {
    painted(ui, window)
        .into_iter()
        .filter(|id| ui.widget(*id).kind == WidgetKind::NumberInput)
        .filter(|id| {
            let field = ui.widget(*id).parent.container();
            let field = field.filter(|f| ui.widget(*f).chrome.field_chrome);
            ui.widget(*id).frame.width < min - EPSILON
                || field.is_some_and(|f| !within(ui.absolute_frame(f), ui.absolute_frame(*id)))
        })
        .map(|id| {
            violation(
                "number_inputs_are_whole",
                format!("{} is narrower than {min} or its field", describe(ui, id)),
            )
        })
        .collect()
}

/// Every text editor in `window` has one frame: its own, or a themed
/// field's, whose surface says so (`Prop::FieldChrome`), so the backend
/// draws none in it. An editor whose nearest surface has a border and no
/// such mark has two.
pub fn editors_have_one_frame(ui: &HeadlessUi, window: WindowId) -> Vec<Violation> {
    painted(ui, window)
        .into_iter()
        .filter(|id| {
            matches!(
                ui.widget(*id).kind,
                WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::NumberInput
            )
        })
        .filter(|id| {
            let around = ui.widget(*id).parent.container().map(|p| ui.widget(p));
            around.is_some_and(|s| {
                s.kind == WidgetKind::Surface && s.border_width > 0.0 && !s.chrome.field_chrome
            })
        })
        .map(|id| {
            violation(
                "editors_have_one_frame",
                format!("{} has a frame in a frame", describe(ui, id)),
            )
        })
        .collect()
}
