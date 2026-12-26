//! Where a focused surface's focus ring goes, and how it looks
//! (`docs/design/POLISH_CONTRACT.md`, rule 1).
//!
//! The backend draws the whole ring, keyline included, and the core draws a
//! focused control no border of its own. It is drawn by the surface's canvas
//! as it paints itself ([`RingPaint`]), not by a CSS `outline`: an outline
//! is one band and cannot have the keyline, follows the CSS box and not
//! what the control paints, and needs a rule in the stylesheet for every
//! width, colour and corner there is, each of which GTK matches again
//! against every widget. It shows while the focused surface has
//! `:focus-visible`: GTK's own answer to whether the keyboard or the pointer
//! moved the focus.
//!
//! This module says:
//!
//! * **how wide** the ring is: the theme's, moved inside the control
//!   ([`FocusRingBands::within`]);
//! * **what it is round**: the surface, or what a stretched checkbox paints
//!   in it ([`ring_frame`]);
//! * **its colours**: the platform's under the platform's own theme, else
//!   the theme's ([`color`]);
//! * **on which row** a list shows it ([`focused_row`]): a list takes the
//!   focus as one control, and its rows never do.
//!
//! One widget at a time has a ring, so [`sync`] looks at the focused one
//! only: after a focus change and after a batch. As a scroll view moves, a
//! row's ring goes to the list once the row is cut ([`scrolled`]): which row
//! that is cannot have changed, so only that one is looked at.

use super::canvas::{Canvas, RingPaint};
use super::native::Native;
use super::{Shared, State};
use aluminium_core::protocol::{
    AccessibilityRole, Appearance, NativeParent, Rect, Rgba, SystemColor, WidgetId,
};
use aluminium_core::theme::{
    ensure_contrast, focused_row, ring_frame, rings_its_parts, ColorToken, FocusRingBands,
    FocusRow, MetricToken, Platform, ThemePlace, ThemeSnapshot,
};
use gtk4::prelude::*;

/// The least contrast between a ring and what it is drawn on, for a theme
/// that is not the platform's own.
const LEAST_CONTRAST: f64 = 3.0;

/// The ring on screen (or that would be, were the focus the keyboard's).
#[derive(Clone)]
pub(crate) struct Ring {
    /// The focused surface.
    focused: (WidgetId, Canvas),
    /// The row of it that has the ring while all of it can be seen.
    row: Option<WidgetId>,
    /// What the ring is round: the focused surface, or that row.
    round: (WidgetId, Canvas),
    paint: RingPaint,
}

impl Ring {
    pub(super) fn round(&self) -> WidgetId {
        self.round.0
    }
}

/// Put the ring where it goes now.
pub(super) fn sync(shared: &Shared) {
    let focused = || {
        let state = shared.state.borrow();
        let id = shared.focus_reported.get()?;
        let list = state.widgets.get(&id)?.state.a11y_role == Some(AccessibilityRole::List);
        Some((id, list.then(|| row(shared, &state, id)).flatten()))
    };
    let ring = focused().and_then(|(id, row)| ring(shared, id, row));
    place(shared, ring);
}

/// A scroll view moved: the ring's row may have come into view, or been cut.
pub(super) fn scrolled(shared: &Shared) {
    // During a batch, its end looks again.
    if shared.suppress.get() {
        return;
    }
    let of = |r: &Ring| Some((r.focused.0, r.row?, r.round.0));
    let Some((focused, row, round)) = shared.ring.borrow().as_ref().and_then(of) else {
        return;
    };
    let whole = is_whole(&shared.state.borrow(), row);
    if whole != (round == row) {
        place(shared, ring(shared, focused, Some(row)));
    }
}

fn place(shared: &Shared, ring: Option<Ring>) {
    let mut slot = shared.ring.borrow_mut();
    if let (Some(old), Some(new)) = (&mut *slot, &ring) {
        if (old.focused.0, old.round.0, &old.paint) == (new.focused.0, new.round.0, &new.paint) {
            old.row = new.row;
            return;
        }
    }
    if let Some(old) = slot.take() {
        old.round.1.take_ring_off(&old.focused.1);
    }
    if let Some(new) = &ring {
        new.round.1.put_ring(new.paint.clone(), &new.focused.1);
    }
    *slot = ring;
}

/// The ring of the focused widget `id`, on its `row` if all of that shows.
fn ring(shared: &Shared, id: WidgetId, row: Option<WidgetId>) -> Option<Ring> {
    // Not while the state is borrowed: a computed theme is the app's code.
    let theme = shared
        .core
        .theme_at(ThemePlace::Widget(id))
        .or_else(|| shared.core.theme_at(ThemePlace::App));
    let Some(theme) = theme else {
        // The core is busy, and what it does now ends in a batch: until
        // then the widget keeps the ring it has.
        let has = shared.ring.borrow().clone();
        return has.filter(|ring| ring.focused.0 == id);
    };
    let metrics = &theme.theme().metrics;
    let bands = FocusRingBands::within(metrics);
    let state = shared.state.borrow();
    let canvas = |id: WidgetId| match &state.widgets.get(&id)?.native {
        Native::Surface { canvas, .. } => Some((id, canvas.clone())),
        _ => None,
    };
    let focused = canvas(id)?;
    let round = row
        .filter(|row| is_whole(&state, *row))
        .and_then(canvas)
        .unwrap_or_else(|| focused.clone());
    let entry = state.widgets.get(&round.0)?;
    let Native::Surface { style, .. } = &entry.native else {
        return None;
    };
    let frame = entry.frame.unwrap_or_default();
    let whole = Rect::new(0.0, 0.0, frame.width, frame.height);
    let part = (rings_its_parts(entry.state.a11y_role) && !paints(style)).then(|| {
        let mut parts = Vec::new();
        painted(&state, round.0, (0.0, 0.0), &mut parts);
        ring_frame(whole, false, parts, bands.depth())
    });
    let part = part.filter(|part| *part != whole);
    let fill = style.background.map(super::driver_c::rgba);
    let strokes = [
        Some((bands.ring, color(&theme, fill))),
        bands.keyline.map(|band| (band, keyline(&theme))),
    ];
    let gdk = super::props::gdk_rgba;
    let strokes = strokes.into_iter().flatten();
    Some(Ring {
        focused,
        row,
        round,
        paint: RingPaint {
            round: part.map(|part| (part, metrics.get(MetricToken::RadiusSmall))),
            strokes: strokes.map(|(band, c)| (band, gdk(c))).collect(),
        },
    })
}

/// Whether a surface shows a background or a border.
fn paints(style: &super::canvas::SurfaceStyle) -> bool {
    let seen = |c: Option<gtk4::gdk::RGBA>| c.is_some_and(|c| c.alpha() > 0.0);
    seen(style.background) || (style.border_width > 0.0 && seen(style.border))
}

/// The frames of what shows in surface `id`: its labels, shapes and painting
/// surfaces, `at` being the surface's place.
fn painted(state: &State, id: WidgetId, at: (f32, f32), parts: &mut Vec<Rect>) {
    let content = NativeParent::SurfaceContent(id);
    let canvas = state.widgets.get(&id);
    let Some(canvas) = canvas.and_then(|e| e.native.child_canvas(content)) else {
        return;
    };
    for child in canvas.children() {
        let entry = state
            .roots
            .get(&child)
            .and_then(|id| Some((*id, state.widgets.get(id)?)));
        let Some((id, entry)) = entry.filter(|(_, e)| !e.state.hidden) else {
            continue;
        };
        let mut frame = entry.frame.unwrap_or_default();
        (frame.x, frame.y) = (frame.x + at.0, frame.y + at.1);
        match &entry.native {
            Native::Surface { style, .. } if !paints(style) => {}
            _ => parts.push(frame),
        }
        painted(state, id, (frame.x, frame.y), parts);
    }
}

/// The ring's colour on `fill`. The platform's own theme has the platform's
/// ring: the accent, as GTK draws it on its controls. Another theme has its
/// own; where no keyline keeps that apart from what it lies on, it is the
/// nearest colour that can be told from it.
pub(super) fn color(theme: &ThemeSnapshot, fill: Option<Rgba>) -> Rgba {
    if theme.theme().native_palette == Some(Platform::Linux) {
        let accent = super::palette::resolve(SystemColor::Accent);
        return Rgba { a: 153, ..accent }; // Adwaita's 0.6
    }
    let resolve = |token: ColorToken| super::props::resolve_color(theme.resolve(token));
    let own = resolve(ColorToken::FocusRing);
    if FocusRingBands::within(&theme.theme().metrics)
        .keyline
        .is_some()
    {
        return own;
    }
    let on = fill.filter(|c| c.a == 255);
    let on = on.unwrap_or_else(|| resolve(ColorToken::WindowBackground));
    ensure_contrast(own, on, LEAST_CONTRAST)
}

/// The colour of the line inside a ring of two tones: Fluent's
/// `FocusStrokeColorInner`.
pub(super) fn keyline(theme: &ThemeSnapshot) -> Rgba {
    match theme.appearance() {
        Appearance::Dark => Rgba::new(0, 0, 0, 179),
        _ => Rgba::new(255, 255, 255, 179),
    }
}

/// The row of the focused `list` that shows its ring, by the core's rule,
/// if all of it can be seen.
fn row(shared: &Shared, state: &State, list: WidgetId) -> Option<WidgetId> {
    shared.ring_searches.set(shared.ring_searches.get() + 1);
    let mut rows = Vec::new();
    let mut inside = vec![list];
    while let Some(id) = inside.pop() {
        let Some(entry) = state.widgets.get(&id) else {
            continue;
        };
        for parent in [
            NativeParent::SurfaceContent(id),
            NativeParent::ScrollContent(id),
        ] {
            let Some(canvas) = entry.native.child_canvas(parent) else {
                continue;
            };
            for child in canvas.children() {
                let Some(id) = state.roots.get(&child).copied() else {
                    continue;
                };
                let Some(entry) = state.widgets.get(&id).filter(|e| !e.state.hidden) else {
                    continue;
                };
                match entry.state.a11y_role {
                    Some(AccessibilityRole::ListItem) => rows.push(FocusRow {
                        row: id,
                        selected: entry.state.a11y_selected,
                        enabled: !entry.state.disabled,
                        // Asked of the one row that is chosen, in `ring`.
                        whole: true,
                    }),
                    // A list inside this one has a selection of its own.
                    Some(AccessibilityRole::List) => {}
                    _ => inside.push(id),
                }
            }
        }
    }
    focused_row(rows)
}

/// Whether no scroll view, nor the window, cuts any of `id`.
fn is_whole(state: &State, id: WidgetId) -> bool {
    let Some(entry) = state.widgets.get(&id) else {
        return false;
    };
    let mut rect = entry.frame.unwrap_or_default();
    let mut container = entry.container.clone();
    loop {
        // What `container` is the inside of: itself for a surface, an
        // ancestor for a scroll view's content or a split view's pane. Its
        // frame is the core's: GTK has not laid a batch out as it ends.
        let up = std::iter::successors(Some(container.clone().upcast()), |w: &gtk4::Widget| {
            w.parent()
        });
        let owner = up
            .into_iter()
            .find_map(|w| state.roots.get(&w))
            .and_then(|id| state.widgets.get(id));
        let Some(owner) = owner else {
            let (width, height) = (container.width() as f32, container.height() as f32);
            return width <= 0.0 || inside(rect, width, height);
        };
        let frame = owner.frame.unwrap_or_default();
        if let Native::Scroll { scrolled, .. } = &owner.native {
            rect.y -= scrolled.vadjustment().value() as f32;
            if !inside(rect, frame.width, frame.height) {
                return false;
            }
        }
        if let Native::Split(split) = &owner.native {
            if let Some(pane) = split.canvas.frame_of(&container) {
                (rect.x, rect.y) = (rect.x + pane.x, rect.y + pane.y);
            }
        }
        (rect.x, rect.y) = (rect.x + frame.x, rect.y + frame.y);
        container = owner.container.clone();
    }
}

fn inside(rect: Rect, width: f32, height: f32) -> bool {
    let slack = 0.01; // rounding
    rect.x >= -slack
        && rect.y >= -slack
        && rect.x + rect.width <= width + slack
        && rect.y + rect.height <= height + slack
}
