//! The panel: a square for the saturation and the brightness, a slider for
//! the hue and one for the alpha, then the colour itself, its hex code and
//! the palette.

use super::super::dispatch::{current_capabilities, Common};
use super::super::flyout;
use super::super::frame_of;
use super::super::shell::when_focus_kept;
use super::super::state::{Flags, Painter};
use super::model::{opaque, Hsva, TURN};
use super::names::ColorStrings;
use super::state::{Change, Part, Picker};
use super::swatches;
use crate::protocol::{
    AccessibilityRange, AccessibilityRole, ButtonRole, ControlSize, CornerRadii, GradientStop, Key,
    LinearGradient, Modifiers, PointerButton, PointerEvent, PointerMask, PointerPhase, Prop, Rgba,
    ShapePath,
};
use crate::reactive::{memo, on_cleanup, signal, untrack, Memo, Signal};
use crate::style::{Align, Dim, Edges, Justify, Style};
use crate::theme::{push_dynamic_color_prop, ColorToken, Length, MetricToken, Space, Theme};
use crate::view::overlay::key_surface;
use crate::view::{
    push_a11y_range, Column, Dyn, Element, ElementBuilder, ElementKind, FocusHandle, PathBuilder,
    Row, Shape, Surface, TextInput, View,
};
use std::rc::Rc;

/// The flat colours the square is without gradients, across and down.
const CELLS: (usize, usize) = (12, 8);
const WHITE: Rgba = Rgba::rgb(255, 255, 255);
const BLACK: Rgba = Rgba::rgb(0, 0, 0);

fn clear(color: Rgba) -> Rgba {
    Rgba { a: 0, ..color }
}

/// The panel in the page.
pub(super) fn in_page(p: &Rc<Picker>, common: Common) -> View {
    let first = p.handle.clone();
    let mut surface = root(p, common, AccessibilityRole::Group).child(contents(p, &first, false));
    let spoken = p.spoken();
    let el = surface.el_mut();
    el.push_dynamic(Prop::Text, move || spoken.get());
    let q = p.clone();
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        if style.width == Dim::Auto {
            style.width = Dim::Px(q.panel_width());
        }
        style.max_width = Dim::Percent(100.0);
    }));
    surface.into()
}

/// The outer surface of a picker in the page: the one group assistive
/// technology finds, named by the app or by a
/// [`Field`](crate::components::content::Field) around it. A click on it
/// that is not on one of its parts focuses the first.
pub(super) fn root(p: &Rc<Picker>, mut common: Common, role: AccessibilityRole) -> Surface {
    // The app's handle is one of the parts'.
    common.interaction.focus_handle = None;
    if std::mem::take(&mut common.interaction.autofocus) {
        // Once the part is there to take it.
        let handle = p.handle.clone();
        crate::runtime::after_batch(move || handle.focus_if_mounted());
    }
    let q = p.clone();
    let mut surface = Surface::new()
        .a11y_role(role)
        .focusable(false)
        .on_click(move || {
            if q.is_enabled() && q.focus.get_untracked().is_none() {
                q.handle.focus_if_mounted();
            }
        });
    let el = surface.el_mut();
    el.style = std::mem::take(&mut common.style);
    el.style.align_items = Some(Align::Stretch);
    let q = p.clone();
    el.push_dynamic(Prop::Enabled, move || q.machine.is_enabled());
    if let Some(label) = common.a11y_label.take() {
        el.push_reactive(label, Prop::AccessibilityLabel);
    }
    common.apply_props(el);
    el.interaction.shown_width = Some(p.width);
    surface
}

/// How a flyout's panel comes to be built.
#[derive(Clone, Copy)]
pub(super) enum Shown {
    /// The flyout opens with it.
    Opened,
    /// Over the panel of the picker before this one, which had the keyboard
    /// focus or not.
    GoesOn { focused: bool },
}

/// The panel in a flyout.
pub(super) fn popped_up(p: &Rc<Picker>, shown: Shown) -> View {
    let first = FocusHandle::new();
    let mut surface = Surface::new()
        .a11y_role(AccessibilityRole::Group)
        .align(Align::Stretch)
        .child(contents(p, &first, true));
    if flyout::takes_return() {
        let q = p.clone();
        surface = surface.child(key_surface(ButtonRole::Default, move || q.accept()));
    }
    let el = surface.el_mut();
    el.push_static_prop(Prop::AccessibilityLabel(p.strings.panel.clone()));
    if let Some(id) = p.id("panel") {
        el.push_static_prop(Prop::AccessibilityIdentifier(id));
    }
    // After the flyout's own request for the focus, so that it wins.
    let q = p.clone();
    crate::runtime::after_batch(move || {
        let focuses = match shown {
            Shown::Opened => true,
            Shown::GoesOn { focused } => focused && q.lost_focus(),
        };
        if focuses {
            first.focus_if_mounted();
        }
    });
    surface.into()
}

/// The space above the panel's parts. A slider is higher than its bar, and
/// a swatch than its colour, for the pointer; what is seen lies at even
/// distances all the same, as near as the theme's steps of spacing allow
/// ([`Spacing::step`]). The panel's surface clips what is in it, so the
/// parts keep a ring's width from its edges: a native field's border and
/// focus ring lie a little outside its frame.
struct Spacing {
    /// Between two parts, as they are seen.
    gap: f32,
    /// What a slider has above its bar, and below it.
    slider: f32,
    /// What a ring takes, which the parts keep from the panel's edges.
    ring: f32,
    /// What a swatch has at each side of its colour: its ring, and what
    /// keeps that from the next one's. Above it there is the ring alone.
    beside: f32,
    /// The theme's steps.
    steps: [f32; Space::ALL.len()],
}

fn spacing(p: &Picker) -> Spacing {
    let bar = knob_side(p);
    let slider = (p.unit().max(bar) - bar) / 2.0;
    let (related, ring, steps) = p.theme.with(|t| {
        (
            Length::Space(Space::Related, 1.0).resolve(t),
            t.metrics.get(MetricToken::FocusRingWidth),
            Space::ALL.map(|space| t.space(space)),
        )
    });
    Spacing {
        // Two sliders are never nearer than their boxes allow.
        gap: (related + slider).max(2.0 * slider),
        slider,
        ring,
        beside: ring + swatches::gap(p),
        steps,
    }
}

/// `part` with the room above it that `room` says, and the ring's at its
/// sides: its own, so that a part that is not there leaves none.
fn inset(p: &Rc<Picker>, part: View, room: fn(&Spacing) -> Edges) -> View {
    let mut column = Column::new().align(Align::Stretch).child(part);
    let q = p.clone();
    column.el_mut().interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        style.padding = room(&spacing(&q));
    }));
    column.into()
}

impl Spacing {
    /// The step nearest to `space`, the higher of two as near.
    fn step(&self, space: f32) -> f32 {
        let far = |step: f32| (step - space).abs();
        let nearer = |a: f32, b: f32| match far(b) < far(a) || (far(b) == far(a) && b > a) {
            true => b,
            false => a,
        };
        self.steps.iter().copied().fold(0.0, nearer)
    }

    /// Room for a ring at the trailing side, on a step; the leading side is
    /// where the swatches' colours start.
    fn trailing(&self) -> f32 {
        let steps = self.steps.iter().copied();
        let room = steps.filter(|step| *step >= self.ring);
        room.fold(f32::INFINITY, f32::min).min(2.0 * self.ring)
    }

    /// Above a slider, or below one, next to what fills its box.
    fn by_slider(&self) -> f32 {
        self.step(self.gap - self.slider)
    }

    fn between_sliders(&self) -> f32 {
        self.step(self.gap - 2.0 * self.slider)
    }

    /// Above the swatches: the field keeps a ring's room below it.
    fn above_swatches(&self) -> f32 {
        (self.step(self.gap - self.ring) - self.ring).max(0.0)
    }

    fn under(&self, above: f32) -> Edges {
        Edges {
            top: above,
            left: self.beside,
            right: self.trailing(),
            bottom: 0.0,
        }
    }
}

/// The width and height of the panel in a flyout, near enough to choose
/// where it opens.
pub(super) fn popup_size(p: &Picker) -> (f32, f32) {
    let s = spacing(p);
    let (unit, across) = (p.unit(), p.units());
    let width = across as f32 * unit;
    let slider = knob_side(p) + 2.0 * s.slider;
    let sliders = match p.alpha.get_untracked() {
        true => 2.0 * slider + s.between_sliders(),
        false => slider,
    };
    let field = p
        .theme
        .with(|t| t.metrics.control_height(p.size.get_untracked()));
    let swatches = match p.palette.get_untracked().len().div_ceil(across) {
        0 => 0.0,
        rows => rows as f32 * unit + s.above_swatches(),
    };
    let square = square_height(width - s.beside - s.trailing());
    let height = square + sliders + 2.0 * s.by_slider() + field + 2.0 * s.ring + swatches;
    (width, height)
}

fn contents(p: &Rc<Picker>, first: &FocusHandle, popup: bool) -> View {
    let mut column = Column::new()
        .align(Align::Stretch)
        .child(inset(p, ringed(p, square(p, first, popup)), |s| {
            s.under(s.ring)
        }))
        .child(inset(p, track(p, hue(), popup), |s| s.under(s.by_slider())));
    let (q, to) = (p.clone(), first.clone());
    column = column.child(Dyn::new(move || {
        let shown = q.alpha.get();
        q.keep_focus(&to);
        match shown {
            true => inset(&q, track(&q, alpha(), popup), |s| {
                s.under(s.between_sliders())
            }),
            false => Column::new().into(),
        }
    }));
    let (q, to) = (p.clone(), first.clone());
    let row = Dyn::new(move || {
        let (shown, size) = (q.hex_field.get(), q.size.get());
        q.keep_focus(&to);
        let mut row = Row::new()
            .gap(Space::Related)
            .align(Align::Stretch)
            .child(preview(&q));
        match shown {
            true => row = row.child(hex_field(&q, size)),
            false => q.drop_typed(),
        }
        row.into()
    });
    column = column.child(inset(p, row.into(), |s| Edges {
        bottom: s.ring,
        ..s.under(s.by_slider())
    }));
    let (q, to) = (p.clone(), first.clone());
    column
        .child(Dyn::new(move || {
            let none = q.palette.with(Vec::is_empty);
            q.keep_focus(&to);
            match none {
                true => Column::new().into(),
                false => inset(&q, swatches::palette(&q, popup), |s| Edges {
                    top: s.above_swatches(),
                    ..Edges::all(0.0)
                }),
            }
        }))
        .into()
}

/// The keys every part of a flyout takes: Escape, where the backend does
/// not give it to the flyout itself.
pub(super) fn closes(p: &Picker, key: Key, modifiers: Modifiers, popup: bool) -> bool {
    let closes = popup && key == Key::Escape && modifiers.is_empty();
    if closes {
        p.escape();
    }
    closes
}

// ---------------------------------------------------------------------------
// Knobs and their places

/// The width and height of a knob.
fn knob_side(p: &Picker) -> f32 {
    p.theme.with(|t| {
        let (w, h) = t.components.slider_thumb.rest.resolved_size(t);
        w.or(h).unwrap_or(0.0)
    })
}

/// A slider's thumb, outlined in the text's colour: it lies on colours of
/// every kind, and one of its fill and its outline reads on each. The focus
/// makes the outline thicker and leaves its colour: the accent, which rings
/// other controls, may be the very colour under the knob.
fn knob(p: &Rc<Picker>, focused: impl Fn() -> bool + 'static) -> Surface {
    let q = p.clone();
    let painter = Painter {
        theme: p.theme.clone(),
        pick: Rc::new(|t: &Theme| t.components.slider_thumb),
        flags: Rc::new(move || Flags {
            focused: focused(),
            enabled: q.machine.is_enabled(),
            ..Flags::default()
        }),
        cap: None,
    };
    let mut surface = Surface::new().focusable(false).a11y_hidden(true);
    let el = surface.el_mut();
    super::super::shell::part(el, |t| t.components.slider_thumb);
    painter.paint(el, true);
    let paint = painter.clone();
    push_dynamic_color_prop(
        el,
        move || match (paint.flags)().enabled {
            true => ColorToken::Label,
            false => ColorToken::TertiaryLabel,
        },
        Prop::BorderColor,
    );
    let paint = painter;
    el.push_dynamic(Prop::BorderWidth, move || {
        let ring = (paint.flags)().focused;
        paint.theme.with(|t| {
            let width = t.metrics.get(MetricToken::FocusRingWidth);
            // Half the ring at rest: this is what the focus changes.
            width * if ring { 1.0 } else { 0.5 }
        })
    });
    surface
}

/// Room that takes `share` of what is left beside a knob.
fn room(share: impl Fn() -> f64 + 'static) -> Column {
    let mut room = Column::new();
    room.el_mut().interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        style.flex_grow = share() as f32;
    }));
    room
}

/// `el` over all of its parent's box.
pub(super) fn over(el: &mut Element) {
    el.style.absolute = Some([Some(0.0); 4]);
}

/// Where in its area the pointer puts a knob, from 0 to 1 across and down:
/// under the pointer, and never past the edges.
fn place(p: &Picker, area: &FocusHandle, event: &PointerEvent) -> Option<(f64, f64)> {
    let frame = area.widget().and_then(frame_of)?;
    let side = knob_side(p);
    let at = |at: f32, length: f32| {
        let free = (length - side).max(1.0);
        f64::from(((at - side / 2.0) / free).clamp(0.0, 1.0))
    };
    Some((at(event.x, frame.width), at(event.y, frame.height)))
}

/// The ends of a gradient along `length`, as shares of it: the middles of
/// the knob at either end, `middle` from the gradient's, so that it lies on
/// the colour it stands for.
fn ends(middle: f32, length: f32) -> (f32, f32) {
    let inset = match length > 0.0 {
        true => (middle.max(0.0) / length).min(0.5),
        false => 0.0,
    };
    (inset, 1.0 - inset)
}

/// The inside of a [`framed`] surface, for its colours to fill: all of it
/// where the platform clips them to the corners, and elsewhere what is
/// within the border, with corners of its own.
#[derive(Clone)]
struct Inside {
    p: Rc<Picker>,
    size: Rc<dyn Fn() -> (f32, f32)>,
    radius: fn(&Theme) -> f32,
    clipped: bool,
}

impl Inside {
    fn new(
        p: &Rc<Picker>,
        size: impl Fn() -> (f32, f32) + 'static,
        radius: fn(&Theme) -> f32,
    ) -> Self {
        Self {
            p: p.clone(),
            size: Rc::new(size),
            radius,
            clipped: p.appkit,
        }
    }

    /// The border's width, where the colours keep clear of it (tracked).
    fn border(&self) -> f32 {
        match self.clipped {
            true => 0.0,
            false => (self.p.theme).with(|t| t.metrics.get(MetricToken::BorderWidth)),
        }
    }

    /// The width and height the colours fill (tracked).
    fn room(&self) -> (f32, f32) {
        let ((width, height), border) = ((self.size)(), self.border());
        let within = |side: f32| (side - 2.0 * border).max(0.0);
        (within(width), within(height))
    }

    /// The ends of a gradient along a side of this length: see [`ends`].
    fn ends(&self, length: f32) -> (f32, f32) {
        ends(knob_side(&self.p) / 2.0 - self.border(), length)
    }

    fn shape(&self) -> Shape {
        if self.clipped {
            let mut shape = Shape::new(PathBuilder::rect(1.0, 1.0));
            over(shape.el_mut());
            return shape;
        }
        let q = self.clone();
        let path = memo(move || {
            let (width, height) = q.room();
            let outer = CornerRadii::all(q.p.theme.with(q.radius));
            let (w, h) = (q.size)();
            rounded(width, height, outer.fitted(w, h).inset(q.border()).top_left)
        });
        let mut shape = Shape::dynamic(move || path.get());
        let q = self.clone();
        shape.el_mut().interaction.restyle = Some(Rc::new(move |style: &mut Style| {
            style.absolute = Some([Some(q.border()); 4]);
        }));
        shape
    }

    /// A gradient over all of it.
    fn wash(&self, gradient: impl Fn() -> LinearGradient + 'static) -> Shape {
        self.shape().dynamic_gradient(move || Some(gradient()))
    }
}

/// A rectangle with round corners, filling its view box.
fn rounded(width: f32, height: f32, radius: f32) -> ShapePath {
    let (w, h) = (width.max(1.0), height.max(1.0));
    let r = radius.clamp(0.0, w.min(h) / 2.0);
    if r == 0.0 {
        return PathBuilder::rect(w, h);
    }
    // Where a quarter circle's control points are, from its corner.
    let c = r * (1.0 - 0.552_284_8);
    PathBuilder::new(w, h)
        .move_to(r, 0.0)
        .line_to(w - r, 0.0)
        .cubic_to(w - c, 0.0, w, c, w, r)
        .line_to(w, h - r)
        .cubic_to(w, h - c, w - c, h, w - r, h)
        .line_to(r, h)
        .cubic_to(c, h, 0.0, h - c, 0.0, h - r)
        .line_to(0.0, r)
        .cubic_to(0.0, c, c, 0.0, r, 0.0)
        .close()
        .build()
}

/// Tell the picker when `part`, being built, is taken away.
fn when_gone(p: &Rc<Picker>, part: Part) {
    let lost = Rc::downgrade(p);
    on_cleanup(move || {
        let lost = lost.clone();
        crate::runtime::after_batch(move || {
            if let Some(p) = lost.upgrade() {
                p.part_gone(part);
            }
        });
    });
}

/// Follow a press and the drag after it on `area`, which is `part`'s.
fn draggable(
    p: &Rc<Picker>,
    surface: Surface,
    part: Part,
    area: &FocusHandle,
    focus: impl Fn() + 'static,
    set: impl Fn(&mut Hsva, (f64, f64)) + 'static,
) -> Surface {
    when_gone(p, part);
    let (p, area) = (p.clone(), area.clone());
    surface.on_pointer_events(PointerMask::PRESS | PointerMask::DRAG, move |event| {
        if event.button != Some(PointerButton::Primary) {
            return;
        }
        match event.phase {
            PointerPhase::Down => {
                p.grab(part);
                if p.drags(part) {
                    focus();
                }
            }
            PointerPhase::Move => {}
            _ => return p.release(part),
        }
        if !p.drags(part) {
            return;
        }
        if let Some(at) = place(&p, &area, &event) {
            p.edit(Change::Going, |color| set(color, at));
        }
    })
}

/// The next whole number `by` from `value`, within `0..=max`.
fn step(value: f64, by: f64, max: f64) -> f64 {
    (value.round() + by).clamp(0.0, max)
}

fn percent(share: f64) -> f64 {
    (share * 100.0).round()
}

// ---------------------------------------------------------------------------
// The square

/// The square: the saturation across, the brightness up. To the keyboard
/// it is one stop. To assistive technology it is two sliders, so that each
/// can be set; the focus is on the one last changed, whose value is then
/// read.
fn square(p: &Rc<Picker>, first: &FocusHandle, popup: bool) -> View {
    let area = FocusHandle::new();
    let width = signal(untrack(|| p.panel_width()));
    let stop = signal(Part::Saturation);
    let handles = Rc::new([FocusHandle::new(), FocusHandle::new()]);
    // Whoever focuses the square focuses the one that is the Tab stop.
    let to = handles.clone();
    first.set_action(Some(Rc::new(move || {
        let part = stop.try_get().unwrap_or(Part::Saturation);
        to[usize::from(part == Part::Brightness)].focus_if_mounted();
    })));
    let bound = first.clone();
    on_cleanup(move || bound.set_action(None));
    let shown = Rc::new([area.clone(), FocusHandle::new()]);
    let focus: Rc<dyn Fn(Part)> = {
        let (p, handles) = (p.clone(), handles.clone());
        Rc::new(move |part| {
            stop.set(part);
            // Known at once, so that leaving the other is no leaving.
            p.focus.set(Some(part));
            handles[usize::from(part == Part::Brightness)].focus();
        })
    };

    let axis = |part, handle| axis(p, part, stop, handle, &shown, &focus, popup);
    let mut saturation = axis(Part::Saturation, &handles[0])
        .child(field(p, width))
        .child(place_knob(p, &shown[1]));
    over(saturation.el_mut());
    // A sliver at the trailing edge, so that neither covers the other.
    let mut brightness = axis(Part::Brightness, &handles[1]);
    let q = p.clone();
    brightness.el_mut().interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        let sliver = q.theme.with(|t| t.metrics.get(MetricToken::FocusRingWidth));
        style.absolute = Some([None, Some(0.0), Some(0.0), Some(0.0)]);
        style.width = Dim::Px(sliver);
    }));

    let mut surface = Surface::new()
        .a11y_role(AccessibilityRole::Group)
        .a11y_label(p.strings.square.clone())
        .focusable(false)
        .focus_handle(&area)
        .child(saturation)
        .child(brightness);
    surface = draggable(
        p,
        surface,
        Part::Saturation,
        &area,
        {
            let focus = focus.clone();
            move || focus(stop.get_untracked())
        },
        |color, (x, y)| {
            color.s = x;
            color.v = 1.0 - y;
        },
    );
    let el = surface.el_mut();
    framed(p, el, square_radius);
    if let Some(id) = p.id("square") {
        el.push_static_prop(Prop::AccessibilityIdentifier(id));
    }
    el.interaction.shown_width = Some(width);
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        style.height = Dim::Px(square_height(width.get()));
    }));
    surface.into()
}

/// The square with a ring around it while it has the focus. The ring lies on
/// the panel, in the room the parts keep from its edges, and is a focused
/// swatch's: in the square, or in the accent, it would lie on a colour like
/// its own. AppKit rings a focused view outside its frame itself. GTK and
/// Windows draw their focus visual inside it, where the square's colours are.
fn ringed(p: &Rc<Picker>, square: View) -> View {
    if p.appkit {
        return square;
    }
    let mut ring = Surface::new().focusable(false).a11y_hidden(true);
    let el = ring.el_mut();
    let width = |t: &Theme| t.metrics.get(MetricToken::FocusRingWidth);
    let theme = p.theme.clone();
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        style.absolute = Some([Some(-theme.with(width)); 4]);
    }));
    let q = p.clone();
    push_dynamic_color_prop(
        el,
        move || {
            let focused = q.theme.with(|t| t.components.swatch.focused.border);
            focused.unwrap_or(ColorToken::Label.into())
        },
        Prop::BorderColor,
    );
    let (theme, focus) = (p.theme.clone(), p.focus);
    el.push_dynamic(Prop::BorderWidth, move || match focus.get() {
        Some(Part::Saturation | Part::Brightness) => theme.with(width),
        _ => 0.0,
    });
    let theme = p.theme.clone();
    el.push_dynamic(Prop::CornerRadius, move || {
        theme.with(|t| t.metrics.get(MetricToken::RadiusSmall) + width(t))
    });
    Column::new()
        .align(Align::Stretch)
        .child(ring)
        .child(square)
        .into()
}

fn square_radius(t: &Theme) -> f32 {
    t.metrics.get(MetricToken::RadiusSmall)
}

/// How high a square of `width` is.
fn square_height(width: f32) -> f32 {
    let (across, down) = CELLS;
    (width * down as f32 / across as f32).round()
}

/// An edge for a colour like the window's, and corners its content is
/// clipped to.
fn framed(p: &Rc<Picker>, el: &mut Element, radius: fn(&Theme) -> f32) {
    let q = p.clone();
    push_dynamic_color_prop(el, move || q.edge(), Prop::BorderColor);
    let theme = p.theme.clone();
    el.push_dynamic(Prop::BorderWidth, move || {
        theme.with(|t| t.metrics.get(MetricToken::BorderWidth))
    });
    let theme = p.theme.clone();
    el.push_dynamic(Prop::CornerRadius, move || theme.with(radius));
}

/// One of the square's two sliders. `shown` are the square and its knob: in
/// a flyout lower than the square, the knob is what the keyboard moves.
fn axis(
    p: &Rc<Picker>,
    part: Part,
    stop: Signal<Part>,
    handle: &FocusHandle,
    shown: &Rc<[FocusHandle; 2]>,
    focus: &Rc<dyn Fn(Part)>,
    popup: bool,
) -> Surface {
    when_gone(p, part);
    p.follow_kept_focus(handle, Some(part));
    when_focus_kept(handle, move || {
        let _ = stop.try_set(part);
    });
    let (focused, keys, go) = (p.clone(), p.clone(), focus.clone());
    let (show, moved) = (shown.clone(), shown.clone());
    let mut surface = Surface::new()
        .a11y_role(AccessibilityRole::Slider)
        .focus_handle(handle)
        .on_focus(move |on| {
            if on {
                stop.set(part);
                show.iter().for_each(|shown| focused.reveal(shown));
            }
            focused.focus_moved(part, on);
        })
        .on_key_press(move |key, modifiers| {
            if closes(&keys, key, modifiers, popup) {
                return true;
            }
            let by = match modifiers {
                Modifiers::NONE => 1.0,
                Modifiers::SHIFT => 10.0,
                _ => return false,
            };
            let (changed, by) = match key {
                Key::ArrowRight => (Part::Saturation, by),
                Key::ArrowLeft => (Part::Saturation, -by),
                Key::ArrowUp => (Part::Brightness, by),
                Key::ArrowDown => (Part::Brightness, -by),
                _ => return false,
            };
            if !keys.is_enabled() {
                return false;
            }
            keys.edit(Change::Going, |color| {
                let share = match changed {
                    Part::Brightness => &mut color.v,
                    _ => &mut color.s,
                };
                *share = step(*share * 100.0, by, 100.0) / 100.0;
            });
            moved.iter().for_each(|shown| keys.reveal(shown));
            if changed != part {
                go(changed);
            }
            true
        });
    let el = surface.el_mut();
    let (name, id) = match part {
        Part::Brightness => (&p.strings.brightness, "brightness"),
        _ => (&p.strings.saturation, "saturation"),
    };
    el.push_static_prop(Prop::AccessibilityLabel(name.clone()));
    if let Some(id) = p.id(id) {
        el.push_static_prop(Prop::AccessibilityIdentifier(id));
    }
    let q = p.clone();
    el.push_dynamic(Prop::Enabled, move || q.machine.is_enabled());
    // One of the two is a Tab stop.
    let q = p.clone();
    el.push_dynamic(Prop::Focusable, move || {
        q.machine.is_enabled() && stop.get() == part
    });
    let share = move |color: Hsva| match part {
        Part::Brightness => color.v,
        _ => color.s,
    };
    let color = p.color;
    let value = memo(move || percent(share(color.get())));
    let set = p.clone();
    push_a11y_range(
        el,
        Rc::new(move || {
            AccessibilityRange::new(value.get(), 0.0, 100.0, 1.0).text(format!("{}%", value.get()))
        }),
        Rc::new(move |value| {
            let value = value.clamp(0.0, 100.0) / 100.0;
            set.edit(Change::Chosen, |color| match part {
                Part::Brightness => color.v = value,
                _ => color.s = value,
            });
        }),
    );
    surface
}

/// The square's colours: its hue, white from the leading edge over it, and
/// black from the bottom over both. Without gradients, flat samples of them.
fn field(p: &Rc<Picker>, width: Signal<f32>) -> View {
    let color = p.color;
    let pure = memo(move || color.get().pure());
    if !current_capabilities().shape_gradients {
        return samples(p, pure);
    }
    let size = move || {
        let (across, down) = CELLS;
        (width.get(), width.get() * down as f32 / across as f32)
    };
    let inside = Inside::new(p, size, square_radius);
    let q = p.clone();
    let hue = inside.shape().dynamic_fill(move || q.tint(pure.get()));
    let (q, room) = (p.clone(), inside.clone());
    let white = inside.wash(move || {
        let (from, to) = room.ends(room.room().0);
        let white = q.tint(WHITE);
        LinearGradient::new((from, 0.0), (to, 0.0), fade(white, clear(white)))
    });
    let (q, room) = (p.clone(), inside.clone());
    let black = inside.wash(move || {
        let (from, to) = room.ends(room.room().1);
        let black = q.tint(BLACK);
        LinearGradient::new((0.0, from), (0.0, to), fade(clear(black), black))
    });
    let mut all = Column::new().child(hue).child(white).child(black);
    over(all.el_mut());
    all.into()
}

fn fade(from: Rgba, to: Rgba) -> Vec<GradientStop> {
    vec![GradientStop::new(0.0, from), GradientStop::new(1.0, to)]
}

fn samples(p: &Rc<Picker>, pure: Memo<Rgba>) -> View {
    let (across, down) = CELLS;
    let mut column = Column::new().align(Align::Stretch);
    for y in 0..down {
        let mut row = Row::new().align(Align::Stretch).grow();
        for x in 0..across {
            let share = |at: usize, of: usize| at as f64 / (of - 1) as f64;
            let (s, v) = (share(x, across), 1.0 - share(y, down));
            let q = p.clone();
            let sample = Shape::new(PathBuilder::rect(1.0, 1.0)).dynamic_fill(move || {
                let sample = Hsva {
                    s,
                    v,
                    ..Hsva::of(pure.get(), None)
                };
                q.tint(sample.rgba())
            });
            let mut sample = sample.width(0.0).grow();
            sample.el_mut().style.height = Dim::Auto;
            row = row.child(sample);
        }
        column = column.child(row);
    }
    over(column.el_mut());
    column.into()
}

/// The square's knob, where the colour is.
fn place_knob(p: &Rc<Picker>, handle: &FocusHandle) -> View {
    let (color, focus) = (p.color, p.focus);
    let knob = knob(p, move || {
        matches!(focus.get(), Some(Part::Saturation | Part::Brightness))
    })
    .focus_handle(handle);
    let across = Row::new()
        .child(room(move || color.get().s))
        .child(knob)
        .child(room(move || 1.0 - color.get().s));
    let mut down = Column::new()
        .align(Align::Stretch)
        .child(room(move || 1.0 - color.get().v))
        .child(across)
        .child(room(move || color.get().v));
    over(down.el_mut());
    down.into()
}

// ---------------------------------------------------------------------------
// The sliders

/// One of the panel's sliders.
struct Track {
    part: Part,
    id: &'static str,
    name: fn(&ColorStrings) -> &String,
    /// Its greatest number; the least is 0.
    max: f64,
    /// Its number in a colour, as a share of `max`.
    share: fn(Hsva) -> f64,
    set: fn(&mut Hsva, f64),
    unit: &'static str,
    /// The colours along it, for a colour.
    stops: fn(Hsva) -> Vec<Rgba>,
}

fn hue() -> Track {
    Track {
        part: Part::Hue,
        id: "hue",
        name: |s| &s.hue,
        max: TURN,
        share: |color| color.h / TURN,
        set: |color, share| color.h = share * TURN,
        unit: "°",
        stops: |_| {
            // Red to red, by way of each primary and what is between two.
            const SIXTHS: u32 = 6;
            (0..=SIXTHS)
                .map(|i| {
                    let h = f64::from(i) * TURN / f64::from(SIXTHS);
                    Hsva::pure(Hsva {
                        h,
                        s: 1.0,
                        v: 1.0,
                        a: 1.0,
                    })
                })
                .collect()
        },
    }
}

fn alpha() -> Track {
    Track {
        part: Part::Alpha,
        id: "opacity",
        name: |s| &s.opacity,
        max: 100.0,
        share: |color| color.a,
        set: |color, share| color.a = share,
        unit: "%",
        stops: |color| {
            let full = opaque(color.rgba());
            vec![clear(full), full]
        },
    }
}

fn rail_radius(t: &Theme) -> f32 {
    let (_, height) = t.components.slider_thumb.rest.resolved_size(t);
    height.unwrap_or(0.0) / 2.0
}

fn track(p: &Rc<Picker>, track: Track, popup: bool) -> View {
    let Track {
        part,
        id,
        name,
        max,
        share,
        set,
        unit,
        stops,
    } = track;
    let handle = FocusHandle::new();
    let width = signal(untrack(|| p.panel_width()));
    let color = p.color;

    let mut bar = Surface::new().focusable(false).a11y_hidden(true);
    let q = p.clone();
    if current_capabilities().shape_gradients {
        let stops = memo(move || stops(color.get()));
        let (r, high) = (p.clone(), p.clone());
        let size = move || (width.get(), knob_side(&high));
        let inside = Inside::new(p, size, rail_radius);
        let room = inside.clone();
        bar = bar.child(inside.wash(move || {
            let (from, to) = room.ends(room.room().0);
            let stops = stops.get();
            let last = (stops.len() - 1) as f32;
            let stops = stops.iter().enumerate();
            let stops = stops.map(|(i, c)| GradientStop::new(i as f32 / last, r.tint(*c)));
            LinearGradient::new((from, 0.0), (to, 0.0), stops.collect())
        }));
        framed(p, bar.el_mut(), rail_radius);
        bar.el_mut().interaction.restyle = Some(Rc::new(move |style: &mut Style| {
            style.height = Dim::Px(knob_side(&q));
        }));
    } else {
        // A slider's own rail.
        super::super::shell::part(bar.el_mut(), |t| t.components.slider);
        let painter = Painter {
            theme: p.theme.clone(),
            pick: Rc::new(|t: &Theme| t.components.slider),
            flags: Rc::new(move || Flags {
                enabled: q.machine.is_enabled(),
                ..Flags::default()
            }),
            cap: None,
        };
        painter.paint(bar.el_mut(), false);
    }
    let mut under = Column::new()
        .align(Align::Stretch)
        .justify(Justify::Center)
        .child(bar);
    over(under.el_mut());
    let focus = p.focus;
    let mut knobs = Row::new()
        .align(Align::Center)
        .child(room(move || share(color.get())))
        .child(knob(p, move || focus.get() == Some(part)))
        .child(room(move || 1.0 - share(color.get())));
    over(knobs.el_mut());

    p.follow_kept_focus(&handle, Some(part));
    let (focused, keys, shown) = (p.clone(), p.clone(), handle.clone());
    let surface = Surface::new()
        .a11y_role(AccessibilityRole::Slider)
        .focus_handle(&handle)
        .on_focus(move |on| {
            if on {
                focused.reveal(&shown);
            }
            focused.focus_moved(part, on);
        })
        .on_key_press(move |key, modifiers| {
            if closes(&keys, key, modifiers, popup) {
                return true;
            }
            if !modifiers.is_empty() || !keys.is_enabled() {
                return false;
            }
            let by = match key {
                Key::ArrowRight | Key::ArrowUp => 1.0,
                Key::ArrowLeft | Key::ArrowDown => -1.0,
                Key::PageUp => 10.0,
                Key::PageDown => -10.0,
                Key::Home => -max,
                Key::End => max,
                _ => return false,
            };
            keys.edit(Change::Going, |color| {
                set(color, step(share(*color) * max, by, max) / max);
            });
            true
        })
        .child(under)
        .child(knobs);
    let to_focus = handle.clone();
    let mut surface = draggable(
        p,
        surface,
        part,
        &handle,
        move || to_focus.focus(),
        move |color, (x, _)| set(color, x),
    );
    let el = surface.el_mut();
    el.push_static_prop(Prop::AccessibilityLabel(name(&p.strings).clone()));
    if let Some(id) = p.id(id) {
        el.push_static_prop(Prop::AccessibilityIdentifier(id));
    }
    for prop in [Prop::Enabled as fn(bool) -> Prop, Prop::Focusable] {
        let q = p.clone();
        el.push_dynamic(prop, move || q.machine.is_enabled());
    }
    let value = memo(move || (share(color.get()) * max).round());
    let to = p.clone();
    push_a11y_range(
        el,
        Rc::new(move || {
            AccessibilityRange::new(value.get(), 0.0, max, 1.0)
                .text(format!("{}{unit}", value.get()))
        }),
        Rc::new(move |value| {
            to.edit(Change::Chosen, |color| {
                set(color, value.clamp(0.0, max) / max);
            });
        }),
    );
    el.interaction.shown_width = Some(width);
    let q = p.clone();
    el.interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        style.height = Dim::Px(q.unit().max(knob_side(&q)));
    }));
    surface.into()
}

// ---------------------------------------------------------------------------
// The colour itself

/// The colour as it stands.
fn preview(p: &Rc<Picker>) -> View {
    let mut chip = swatches::chip(p, p.rgba);
    let q = p.clone();
    chip.el_mut().interaction.restyle = Some(Rc::new(move |style: &mut Style| {
        let height = q.theme.with(|t| t.metrics.control_height(q.size.get()));
        style.width = Dim::Px(2.0 * q.unit());
        // As high as the field beside it, which a theme may make higher.
        style.min_height = Dim::Px(height);
    }));
    if let Some(id) = p.id("preview") {
        chip = chip.test_id(id);
    }
    chip.into()
}

fn hex_field(p: &Rc<Picker>, size: ControlSize) -> View {
    let (shown, input, submit, leave) = (p.clone(), p.clone(), p.clone(), p.clone());
    let enabled = p.clone();
    p.follow_kept_focus(&p.hex, None);
    // An editor a rebuild keeps goes on showing its text until it is known
    // whether that is a draft that stays: to set it twice would move the
    // caret.
    let deciding = signal(true);
    crate::runtime::after_batch(move || {
        let _ = deciding.try_set(false);
    });
    let mut field = TextInput::new()
        .text(move || {
            let text = shown.hex_text();
            match crate::runtime::reused_editor_text() {
                Some(kept) if deciding.get() => kept,
                _ => text,
            }
        })
        .on_input(move |text| input.typed(text))
        .on_submit(move || submit.submit_typed())
        .on_focus(move |focused| match focused {
            true => leave.reveal(&leave.hex),
            false => {
                leave.apply_typed();
            }
        })
        .enabled(move || enabled.machine.is_enabled())
        .control_size(size)
        .focus_handle(&p.hex)
        .a11y_label(p.strings.hex.clone())
        .grow();
    if let Some(id) = p.id("hex") {
        field = field.test_id(id);
    }
    field.into()
}

/// An element to carry a part's own identifier and handle into its shell.
pub(super) fn carrier(id: Option<String>, handle: FocusHandle) -> Element {
    let mut carrier = Element::new(ElementKind::Surface);
    if let Some(id) = id {
        carrier.push_static_prop(Prop::AccessibilityIdentifier(id));
    }
    carrier.interaction.focus_handle = Some(handle);
    carrier
}
