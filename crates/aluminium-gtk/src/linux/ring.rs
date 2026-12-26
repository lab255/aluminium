//! Where a focused surface's focus ring goes, and its shape
//! (`docs/design/POLISH_CONTRACT.md`, rule 1).
//!
//! GTK draws the ring: the `outline` of `css`'s rule for a focusable
//! surface, while the surface has `:focus-visible` (GTK's own answer to
//! whether the keyboard or the pointer moved the focus). This module says
//! what GTK cannot know:
//!
//! * **how wide** the ring is: the theme's, moved inside the control
//!   ([`FocusRingBands::within`]);
//! * **its corners**: a surface is painted by its canvas, so its CSS box is
//!   square. The box is given the surface's own radii, fitted to its frame.
//!   One that libadwaita paints (`card`) has its radius from there;
//! * **its colour**, where a kit's fill would hide the platform's;
//! * **on which row** a list shows it ([`focused_row`]): a list takes the
//!   focus as one control, and its rows never do.
//!
//! One widget at a time has a ring, so [`sync`] looks at the focused one
//! only: after a focus change, after a batch, and as a scroll view moves
//! (a row's ring goes to the list once the row is cut).

use super::canvas::Canvas;
use super::native::Native;
use super::{Shared, State};
use aluminium_core::protocol::{
    AccessibilityRole, CornerRadii, NativeParent, Rect, Rgba, WidgetId,
};
use aluminium_core::theme::{
    ensure_contrast, focused_row, FocusRingBands, FocusRow, Platform, ThemePlace, ThemeSnapshot,
};
use gtk4::prelude::*;

/// On a list whose ring is round one of its rows.
const ON_A_ROW: &str = "alu-ring-on-row";
/// On that row.
const ROW: &str = "alu-ring-row";

/// The least contrast between a ring and what it is drawn on, for a theme
/// that is not the platform's own.
const LEAST_CONTRAST: f64 = 3.0;

/// The ring on screen (or that would be, were the focus the keyboard's).
pub(crate) struct Ring {
    /// The focused surface.
    focused: (WidgetId, Canvas),
    /// What the ring is round: the same, or a row in it.
    round: (WidgetId, Canvas),
    /// The class of `round` with the ring's shape.
    class: String,
}

impl Ring {
    pub(super) fn round(&self) -> WidgetId {
        self.round.0
    }

    fn take_off(&self) {
        self.focused.1.remove_css_class(ON_A_ROW);
        self.round.1.remove_css_class(ROW);
        self.round.1.remove_css_class(&self.class);
    }
}

/// Put the ring where it goes now.
pub(super) fn sync(shared: &Shared) {
    let ring = ring(shared);
    let mut slot = shared.ring.borrow_mut();
    let place = |r: &Ring| (r.focused.0, r.round.0, r.class.clone());
    if slot.as_ref().map(place) == ring.as_ref().map(place) {
        return;
    }
    if let Some(old) = slot.take() {
        old.take_off();
    }
    if let Some(new) = &ring {
        new.round.1.add_css_class(&new.class);
        if new.focused.0 != new.round.0 {
            new.focused.1.add_css_class(ON_A_ROW);
            new.round.1.add_css_class(ROW);
        }
    }
    *slot = ring;
    drop(slot);
    shared.css.flush();
}

/// A scroll view moved: a row may have come into view, or been cut.
pub(super) fn scrolled(shared: &Shared) {
    // During a batch, its end looks again.
    if shared.ring.borrow().is_some() && !shared.suppress.get() {
        sync(shared);
    }
}

fn ring(shared: &Shared) -> Option<Ring> {
    let (focused, round, radii, size, fill) = {
        let state = shared.state.borrow();
        let id = shared.focus_reported.get()?;
        let entry = state.widgets.get(&id)?;
        let canvas = |id: WidgetId| match &state.widgets.get(&id)?.native {
            Native::Surface { canvas, .. } => Some((id, canvas.clone())),
            _ => None,
        };
        let focused = canvas(id)?;
        let round = match entry.state.a11y_role {
            Some(AccessibilityRole::List) => row(&state, id).and_then(canvas),
            _ => None,
        }
        .unwrap_or_else(|| focused.clone());
        let entry = state.widgets.get(&round.0)?;
        let Native::Surface { style, .. } = &entry.native else {
            return None;
        };
        let [top_left, top_right, bottom_right, bottom_left] = style.radii;
        let radii = CornerRadii::new(top_left, top_right, bottom_right, bottom_left);
        let frame = entry.frame.unwrap_or_default();
        let size = (frame.width, frame.height);
        (focused, round, radii, size, style.background)
    };
    let theme = shared
        .core
        .theme_at(ThemePlace::Widget(focused.0))
        .or_else(|| shared.core.theme_at(ThemePlace::App))?;
    let bands = FocusRingBands::within(&theme.theme().metrics);
    let (width, depth) = (bands.ring.width(), bands.ring.outer);
    let radii = radii.fitted(size.0, size.1);
    let color = fill.and_then(|fill| color_over(&theme, super::driver_c::rgba(fill)));
    let hundredths = |v: f32| (v * 100.0).round() as i32;
    let mut class = format!(
        "alu-ring-{}-{}-{}-{}-{}-{}",
        hundredths(width),
        hundredths(depth),
        hundredths(radii.top_left),
        hundredths(radii.top_right),
        hundredths(radii.bottom_right),
        hundredths(radii.bottom_left),
    );
    if let Some(c) = color {
        class += &format!("-{:02x}{:02x}{:02x}", c.r, c.g, c.b);
    }
    shared.css.ensure_rule(&class, || {
        let mut rule = format!(
            "alu-canvas.{class}:focus-visible, \
             alu-canvas.{ON_A_ROW}:focus-visible alu-canvas.{class} {{ \
             outline-width: {width}px; outline-offset: {}px;",
            -(depth + width),
        );
        if let Some(c) = color {
            rule += &format!(" outline-color: rgb({}, {}, {});", c.r, c.g, c.b);
        }
        rule += " }\n";
        if radii != CornerRadii::default() {
            rule += &format!(
                "alu-canvas.{class} {{ border-radius: {}px {}px {}px {}px; }}\n",
                radii.top_left, radii.top_right, radii.bottom_right, radii.bottom_left,
            );
        }
        rule
    });
    Some(Ring {
        focused,
        round,
        class,
    })
}

/// The ring's colour on `fill`, where it is not the platform's: a kit may
/// fill a selected row with the accent, on which GTK's ring, the accent
/// too, cannot be seen.
fn color_over(theme: &ThemeSnapshot, fill: Rgba) -> Option<Rgba> {
    if theme.theme().native_palette == Some(Platform::Linux) || fill.a < 255 {
        return None;
    }
    let color = color_on(fill);
    (color.a == 255).then_some(color)
}

/// The platform's ring, or, where that is too faint on `fill`, the nearest
/// colour that is not.
pub(super) fn color_on(fill: Rgba) -> Rgba {
    let accent = super::palette::resolve(aluminium_core::protocol::SystemColor::Accent);
    let ring = Rgba { a: 153, ..accent }; // `css`'s 0.6
    ensure_contrast(ring, fill, LEAST_CONTRAST)
}

/// The row of the focused `list` that shows its ring, by the core's rule.
fn row(state: &State, list: WidgetId) -> Option<WidgetId> {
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
                        // Asked of the one row that is chosen, below.
                        whole: true,
                    }),
                    // A list inside this one has a selection of its own.
                    Some(AccessibilityRole::List) => {}
                    _ => inside.push(id),
                }
            }
        }
    }
    focused_row(rows).filter(|row| is_whole(state, *row))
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
