//! Press areas (POL-2): one press target made of what is drawn and the
//! room round it. A segment is pressed in its track's padding too, a swatch
//! in the gap that keeps its focus ring from the next one's.
//!
//! The area's surface and its targets share one [`PressArea`], and this is
//! what makes the area larger than they are: a press on the surface is
//! given to the target it is nearest to, and a press may cross between the
//! two. So [`UiCore::press_area`] says of a widget that a press there is
//! its own because it is, and nothing else is taken for one.

use super::events::Flow;
use super::UiCore;
use crate::protocol::{PointerButton, PointerEvent, PointerPhase, Rect, WidgetId};
use crate::view::PressArea;
use std::rc::Rc;

/// The primary press going on in a press area.
#[derive(Clone, Copy)]
pub(super) struct Held {
    /// What the backend reports it for: the area's surface or a target.
    source: WidgetId,
    /// Whose press it is.
    target: WidgetId,
}

impl UiCore {
    /// The surface that takes presses for widget `id` in all of its own
    /// frame, if `id` is a target of one: its hit target is that surface,
    /// or its share of it. For the polish assertions, on any backend.
    pub fn press_area(&self, id: WidgetId) -> Option<WidgetId> {
        let area = self
            .inner
            .borrow()
            .handlers
            .get(&id)?
            .press_area()
            .cloned()?;
        let surface = area.surface.widget()?;
        let shared = {
            let inner = self.inner.borrow();
            let own = inner.handlers.get(&surface)?.press_area();
            own.is_some_and(|own| Rc::ptr_eq(own, &area))
        };
        (shared && area.targets().contains(&id)).then_some(surface)
    }

    /// Route a pointer event to its widget's handler and, in a press area,
    /// to the target whose press it is.
    pub(super) fn pointer(&self, event: PointerEvent) -> Flow {
        let source = event.id;
        let area = {
            let inner = self.inner.borrow();
            inner
                .handlers
                .get(&source)
                .and_then(|h| h.press_area().cloned())
        };
        let Some(area) = area else {
            return self.call(source, |h| h.on_pointer.clone(), |f| f(event));
        };
        let primary = event.button == Some(PointerButton::Primary);
        let under = self.target_under(&area, source, (event.x, event.y));
        let held = match event.phase {
            PointerPhase::Down if primary => {
                let held = under.map(|target| Held { source, target });
                self.inner.borrow_mut().press = held;
                held
            }
            PointerPhase::Move => self.inner.borrow().press,
            PointerPhase::Cancel => self.inner.borrow_mut().press.take(),
            _ if primary => self.inner.borrow_mut().press.take(),
            _ => None,
        };
        let held = held.filter(|held| held.source == source);
        // Where it is in the target, before a handler moves anything.
        let there = held.filter(|held| held.target != source).and_then(|held| {
            let (from, to) = (self.rect_of(source)?, self.rect_of(held.target)?);
            Some(PointerEvent {
                id: held.target,
                x: event.x + from.x - to.x,
                y: event.y + from.y - to.y,
                ..event
            })
        });
        // Released where the backend sees no click on what was pressed.
        let click = held.filter(|held| {
            let inside = held.target == source
                && self.rect_of(source).is_some_and(|r| {
                    (0.0..r.width).contains(&event.x) && (0.0..r.height).contains(&event.y)
                });
            event.phase == PointerPhase::Up && under == Some(held.target) && !inside
        });
        let _ = self.call(source, |h| h.on_pointer.clone(), |f| f(event));
        if let Some(event) = there {
            let _ = self.call(event.id, |h| h.on_pointer.clone(), |f| f(event));
        }
        if let Some(held) = click {
            let _ = self.call(held.target, |h| h.on_click.clone(), |f| f());
        }
        Flow::Finish
    }

    fn rect_of(&self, id: WidgetId) -> Option<Rect> {
        let mut inner = self.inner.borrow_mut();
        inner.tree.relayout_if_dirty();
        inner.tree.window_rect(id)
    }

    /// The target of `area` at `at` in widget `source`: the nearest one, in
    /// the area's own frame.
    fn target_under(&self, area: &PressArea, source: WidgetId, at: (f32, f32)) -> Option<WidgetId> {
        let origin = self.rect_of(source)?;
        let (x, y) = (origin.x + at.0, origin.y + at.1);
        let all = self.rect_of(area.surface.widget()?)?;
        let inside =
            (all.x..all.x + all.width).contains(&x) && (all.y..all.y + all.height).contains(&y);
        if !inside {
            return None;
        }
        let mut nearest: Option<(f32, WidgetId)> = None;
        for id in area.targets() {
            let Some(r) = self.rect_of(id) else { continue };
            let (dx, dy) = (
                x - x.clamp(r.x, r.x + r.width.max(0.0)),
                y - y.clamp(r.y, r.y + r.height.max(0.0)),
            );
            let far = dx.hypot(dy);
            // Where two meet, the later one starts.
            if nearest.is_none_or(|(least, _)| far <= least) {
                nearest = Some((far, id));
            }
        }
        nearest.map(|(_, id)| id)
    }
}
