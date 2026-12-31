//! `WidgetKind::SplitView` ("Split views" in the contract).
//!
//! The core owns the pane sizes, so the split view is the backend's own: a
//! canvas holding one canvas per pane (the `SplitPane` parents) and a
//! draggable divider after every pane but the last, drawn as GNOME's
//! `paned` separator line in a wider hit area with the column-resize
//! cursor. `AdwNavigationSplitView`, `AdwOverlaySplitView` and `GtkPaned`
//! own the layout themselves (an adaptive collapse, a position the user
//! drags), which the contract leaves to the core; the same split view
//! serves both configurations.
//!
//! Panes show [`split_shown_sizes`] at [`split_pane_offsets_in`], a
//! collapsed pane is hidden with its widgets (not destroyed), and a drag
//! clamps as the headless reference does (each pane's limits, the room the
//! later panes leave, collapse below half the minimum) and reports
//! `SplitChanged` without moving anything: the core answers with
//! `SplitPanes`.

use super::canvas::Canvas;
use super::{dispatch, Shared};
use aluminium_core::protocol::{
    split_pane_offsets_in, split_shown_sizes, Event, Rect, SplitChange, SplitPane, WidgetId,
    SPLIT_DIVIDER_THICKNESS,
};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

/// The width of a divider's hit area, in points (the line is 1 wide).
const HIT_WIDTH: f32 = 7.0;

/// A split view's native parts and the core's last panes.
pub(crate) struct Split {
    pub(crate) canvas: Canvas,
    state: Rc<RefCell<State>>,
}

#[derive(Default)]
struct State {
    panes: Vec<SplitPane>,
    containers: Vec<Canvas>,
    dividers: Vec<Canvas>,
    /// The split view's size.
    size: (f32, f32),
    /// The divider being dragged and where it started, in the split
    /// view's coordinates.
    drag: Option<(usize, f32)>,
}

impl Split {
    pub(crate) fn new() -> Self {
        let canvas = Canvas::with_role(gtk4::AccessibleRole::Group);
        Split {
            canvas,
            state: Rc::default(),
        }
    }

    /// Whether `widget` is one of the dividers' hit areas, which take the
    /// presses there.
    pub(crate) fn is_divider(&self, widget: &gtk4::Widget) -> bool {
        let state = self.state.borrow();
        state
            .dividers
            .iter()
            .any(|hit| hit.upcast_ref::<gtk4::Widget>() == widget)
    }

    /// The container of pane `pane`.
    pub(crate) fn pane(&self, pane: usize) -> Option<Canvas> {
        self.state.borrow().containers.get(pane).cloned()
    }

    /// The panes that are shown, and how many dividers are.
    pub(crate) fn shown(&self) -> (Vec<Canvas>, usize) {
        let state = self.state.borrow();
        let shown = |canvas: &&Canvas| canvas.is_visible();
        (
            state.containers.iter().filter(shown).cloned().collect(),
            state.dividers.iter().filter(shown).count(),
        )
    }

    /// The core's panes, as last applied.
    pub(crate) fn panes(&self) -> Vec<SplitPane> {
        self.state.borrow().panes.clone()
    }

    /// Divider `divider`'s hit area, in the split view's coordinates.
    pub(crate) fn divider_frame(&self, divider: usize) -> Option<Rect> {
        let state = self.state.borrow();
        let canvas = state.dividers.get(divider)?;
        self.canvas.frame_of(canvas).filter(|_| canvas.is_visible())
    }

    /// `Prop::SplitPanes`: the first one creates the panes and dividers
    /// (the count is fixed for the widget).
    pub(crate) fn set_panes(&self, shared: &Rc<Shared>, id: WidgetId, panes: Vec<SplitPane>) {
        {
            let mut state = self.state.borrow_mut();
            if state.containers.is_empty() {
                for _ in 0..panes.len() {
                    let pane = Canvas::new();
                    self.canvas.put(&pane, Rect::default());
                    state.containers.push(pane);
                }
                for _ in 0..panes.len().saturating_sub(1) {
                    let hit = divider_widget();
                    self.canvas.put(&hit, Rect::default());
                    state.dividers.push(hit);
                }
                attach_drag(&self.canvas, shared, id, &self.state);
            } else if panes.len() != state.containers.len() {
                debug_assert!(false, "split view {id} changed its pane count");
                return;
            }
            state.panes = panes;
        }
        self.layout();
    }

    /// The split view's frame changed.
    pub(crate) fn resized(&self, width: f32, height: f32) {
        self.state.borrow_mut().size = (width, height);
        self.layout();
    }

    fn layout(&self) {
        let state = self.state.borrow();
        let (width, height) = state.size;
        if state.panes.is_empty() {
            return;
        }
        let offsets = split_pane_offsets_in(&state.panes, width);
        let shown = split_shown_sizes(&state.panes, width);
        for (i, container) in state.containers.iter().enumerate() {
            let pane = state.panes[i];
            container.set_visible(!pane.collapsed);
            if !pane.collapsed {
                self.canvas
                    .set_frame(container, Rect::new(offsets[i], 0.0, shown[i], height));
            }
        }
        for (i, hit) in state.dividers.iter().enumerate() {
            let pane = state.panes[i];
            let line = offsets[i] + if pane.collapsed { 0.0 } else { shown[i] };
            let centre = line + SPLIT_DIVIDER_THICKNESS / 2.0;
            self.canvas.set_frame(
                hit,
                Rect::new(centre - HIT_WIDTH / 2.0, 0.0, HIT_WIDTH, height),
            );
            // A divider before a collapsed last pane would hang off the
            // edge: none is drawn there.
            let last_visible = state.panes[i + 1..].iter().all(|p| p.collapsed);
            hit.set_visible(!last_visible || pane.collapsed);
        }
    }
}

/// A divider: a hit area with the separator line at its centre.
fn divider_widget() -> Canvas {
    let hit = Canvas::new();
    let line = gtk4::Separator::new(gtk4::Orientation::Vertical);
    hit.put(
        &line,
        Rect::new(
            (HIT_WIDTH - SPLIT_DIVIDER_THICKNESS) / 2.0,
            0.0,
            SPLIT_DIVIDER_THICKNESS,
            0.0,
        ),
    );
    let line_ref = line.clone();
    let hit_ref = hit.downgrade();
    hit.connect_resized(move |_, h| {
        if let Some(hit) = hit_ref.upgrade() {
            hit.set_frame(
                &line_ref,
                Rect::new(
                    (HIT_WIDTH - SPLIT_DIVIDER_THICKNESS) / 2.0,
                    0.0,
                    SPLIT_DIVIDER_THICKNESS,
                    h as f32,
                ),
            );
        }
    });
    hit.set_cursor_from_name(Some("col-resize"));
    hit
}

/// The drag that moves dividers, on the split view's own canvas: a
/// divider's hit area moves under the pointer as the core answers, so
/// offsets measured on it would shrink. It starts only on a divider.
fn attach_drag(canvas: &Canvas, shared: &Rc<Shared>, id: WidgetId, state: &Rc<RefCell<State>>) {
    let drag = gtk4::GestureDrag::new();
    drag.set_button(gtk4::gdk::BUTTON_PRIMARY);
    let begin_state = state.clone();
    let split_canvas = canvas.downgrade();
    drag.connect_drag_begin(move |gesture, x, y| {
        let Some(canvas) = split_canvas.upgrade() else {
            return;
        };
        let mut state = begin_state.borrow_mut();
        let hit = state.dividers.iter().position(|divider| {
            divider.is_visible()
                && canvas.frame_of(divider).is_some_and(|f| {
                    let (x, y) = (x as f32, y as f32);
                    x >= f.x && x < f.x + f.width && y >= f.y && y < f.y + f.height
                })
        });
        let Some(divider) = hit else {
            // GTK ends the drag within the call, and the end reads the state.
            drop(state);
            gesture.set_state(gtk4::EventSequenceState::Denied);
            return;
        };
        let width = state.size.0;
        let offsets = split_pane_offsets_in(&state.panes, width);
        let shown = split_shown_sizes(&state.panes, width);
        let pane = state.panes[divider];
        let start = offsets[divider] + if pane.collapsed { 0.0 } else { shown[divider] };
        state.drag = Some((divider, start));
        drop(state);
        gesture.set_state(gtk4::EventSequenceState::Claimed);
    });
    // Every motion, and the release (whose offset may carry the last
    // motion, when GTK compresses them).
    let follow = {
        let weak = Rc::downgrade(shared);
        let state = state.clone();
        move |dx: f64| {
            let change = {
                let state = state.borrow();
                let Some((divider, start)) = state.drag else {
                    return;
                };
                dragged(&state.panes, state.size.0, divider, start + dx as f32)
            };
            if let (Some(panes), Some(shared)) = (change, weak.upgrade()) {
                report(&shared, id, &panes);
            }
        }
    };
    let on_update = follow.clone();
    drag.connect_drag_update(move |_, dx, _| on_update(dx));
    let end_state = state.clone();
    let weak = Rc::downgrade(shared);
    drag.connect_drag_end(move |drag, dx, _| {
        // Not when a modal surface ended it.
        let there = weak.upgrade().zip(drag.widget());
        if there.is_some_and(|(shared, on)| !shared.held.is_over(&on)) {
            follow(dx);
        }
        end_state.borrow_mut().drag = None;
    });
    canvas.add_controller(drag);
}

fn report(shared: &Rc<Shared>, id: WidgetId, panes: &[SplitPane]) {
    let change = SplitChange::new(
        id,
        panes.iter().map(|p| p.size).collect(),
        panes.iter().map(|p| p.collapsed).collect(),
    );
    dispatch(shared, Event::SplitChanged(change));
}

/// The panes after divider `divider` is dragged to `position` points from
/// the split view's leading edge, `total` long; `None` when nothing
/// changes. The headless reference's clamping and collapse.
pub(crate) fn dragged(
    panes: &[SplitPane],
    total: f32,
    divider: usize,
    position: f32,
) -> Option<Vec<SplitPane>> {
    if divider + 1 >= panes.len() {
        return None;
    }
    let mut panes_after = panes.to_vec();
    let offsets = split_pane_offsets_in(panes, total);
    let shown = split_shown_sizes(panes, total);
    let start = offsets[divider];
    let wanted = (position - start).max(0.0);
    let last = panes.len() - 1;
    let pane = &mut panes_after[divider];
    if pane.collapsible && wanted < pane.min / 2.0 {
        pane.collapsed = true;
    } else {
        pane.collapsed = false;
        let after: f32 = panes[divider + 1..]
            .iter()
            .enumerate()
            .map(|(k, p)| {
                if p.collapsed {
                    0.0
                } else if divider + 1 + k == last {
                    p.min + SPLIT_DIVIDER_THICKNESS
                } else {
                    shown[divider + 1 + k] + SPLIT_DIVIDER_THICKNESS
                }
            })
            .sum();
        let room = (total - start - after).max(pane.min);
        pane.size = wanted.clamp(pane.min, pane.max.min(room)).round();
    }
    (panes_after != panes).then_some(panes_after)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drags_clamp_to_limits_and_the_room_left() {
        let panes = vec![
            SplitPane::new(200.0).limits(100.0, 300.0).collapsible(true),
            SplitPane::new(0.0).limits(150.0, f32::INFINITY),
        ];
        // Within limits.
        let moved = dragged(&panes, 600.0, 0, 250.0).unwrap();
        assert_eq!(moved[0].size, 250.0);
        // Past the maximum.
        assert_eq!(dragged(&panes, 600.0, 0, 500.0).unwrap()[0].size, 300.0);
        // The last pane keeps its minimum: 400 - 150 - 1.
        assert_eq!(dragged(&panes, 400.0, 0, 390.0).unwrap()[0].size, 249.0);
        // Below half the minimum: collapsed, size kept.
        let collapsed = dragged(&panes, 600.0, 0, 40.0).unwrap();
        assert!(collapsed[0].collapsed);
        assert_eq!(collapsed[0].size, 200.0);
        // Between half the minimum and the minimum: the minimum.
        assert_eq!(dragged(&panes, 600.0, 0, 70.0).unwrap()[0].size, 100.0);
        // Unchanged: nothing.
        assert_eq!(dragged(&panes, 600.0, 0, 200.0), None);
        // No such divider.
        assert_eq!(dragged(&panes, 600.0, 1, 10.0), None);
    }
}
