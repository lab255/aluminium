//! What the user moves a divider with where the core composes the split view
//! (no `Capabilities::split_views`): a surface without paint over the line,
//! with the keys, and a value that assistive technology reads and sets.

use super::split::{native_panes, write_back, PaneState, Specs, SplitStrings};
use super::{Divider, Element, ElementBuilder, FocusHandle, Row, Surface, View};
use crate::protocol::{
    split_dragged, split_pane_offsets_in, split_pane_room, split_shown_sizes, AccessibilityRange,
    AccessibilityRole, CursorKind, Key, Modifiers, PointerButton, PointerEvent, PointerPhase,
    SplitChange, SplitPane, WidgetId, SPLIT_DIVIDER_THICKNESS,
};
use crate::reactive::{effect, signal, untrack, Signal};
use crate::style::{Align, Dim};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// How wide the surface is, as GTK's handle: three points on each side of the
/// line.
const WIDTH: f32 = 7.0;
const BESIDE: f32 = (WIDTH - SPLIT_DIVIDER_THICKNESS) / 2.0;

/// How wide it is where a pane is collapsed: the least that has room for a whole
/// focus ring, which lies inside it, two points on each side and one between them.
/// The dividers that meet there are side by side, as one over another would cut the
/// other's ring and take its presses. Beside a shown pane the first of them has the
/// line in its middle, which some systems paint over a ring, and the next one begins
/// `AFTER_LINE` after the line.
const AT_EDGE: f32 = 5.0;
const AFTER_LINE: f32 = (AT_EDGE - SPLIT_DIVIDER_THICKNESS) / 2.0;

/// How far an arrow key moves a divider, and with Shift.
const STEP: f32 = 10.0;
const SMALL_STEP: f32 = 1.0;

/// A composed split view, for its dividers.
#[derive(Clone)]
pub(super) struct Composed {
    pub specs: Rc<Specs>,
    pub state: Signal<Vec<PaneState>>,
    /// How wide the split view is.
    pub total: Signal<f32>,
    pub on_change: Option<Rc<dyn Fn(SplitChange)>>,
    /// Whether Tab reaches the dividers, and the keys move them.
    pub keys: bool,
    pub strings: Rc<SplitStrings>,
    pub test_id: Option<String>,
}

/// The divider after pane `pane`.
#[derive(Clone)]
struct Handle {
    split: Composed,
    pane: usize,
    /// The surfaces that it is: beside the shown pane, and at the edge where a
    /// collapsed one was. Only one is there. The second lies over the next pane,
    /// whose content would cover the first.
    surfaces: [FocusHandle; 2],
    /// Which of them the user drags, if any: it stays until the button is up.
    dragging: Signal<Option<usize>>,
    /// The value told before a drag, which is told again after it.
    told: Rc<RefCell<Option<AccessibilityRange>>>,
}

/// A drag: where in the surface it began, and the panes as they were.
struct Drag {
    grab: f32,
    before: Vec<PaneState>,
}

impl Composed {
    fn panes(&self) -> Vec<SplitPane> {
        self.state.with(|state| native_panes(&self.specs, state))
    }

    /// The divider after pane `pane`: the line with its surface over it, which
    /// go between the panes, and the surface for the collapsed pane, which goes
    /// after the next one. `line` is whether the line is hidden.
    pub(super) fn divider(
        &self,
        pane: usize,
        label: Option<&str>,
        line: impl Fn() -> bool + 'static,
    ) -> (View, View) {
        let handle = Handle {
            split: self.clone(),
            pane,
            surfaces: [FocusHandle::new(), FocusHandle::new()],
            dragging: signal(None),
            told: Rc::default(),
        };
        handle.hand_the_focus_on();
        let strings = &self.strings;
        let name = match label {
            Some(label) => strings.resize_pane.replace("{pane}", label),
            None => strings.resize.clone(),
        };
        let mut between = handle.surface(0, &name);
        let el: &mut Element = between.el_mut();
        el.style.absolute = Some([Some(-BESIDE), Some(0.0), None, Some(0.0)]);
        let state = self.state;
        el.interaction.restyle = Some(Rc::new(move |style| {
            // It makes room for the divider of the collapsed pane there.
            let meets = state.with(|state| state.get(pane + 1).is_some_and(|next| next.collapsed));
            let (left, width) = match meets {
                true => (-AFTER_LINE, AT_EDGE),
                false => (-BESIDE, WIDTH),
            };
            style.absolute = Some([Some(left), Some(0.0), None, Some(0.0)]);
            style.width = Dim::Px(width);
        }));
        let mut row = Row::new().child(Divider::new().hidden(line)).child(between);
        row.el_mut().style.align_self = Some(Align::Stretch);

        let mut edge = handle.surface(1, &name);
        let el: &mut Element = edge.el_mut();
        el.style.absolute = Some([Some(0.0), Some(0.0), None, Some(0.0)]);
        el.style.width = Dim::Px(AT_EDGE);
        el.interaction.restyle = Some(Rc::new(move |style| {
            let panes = handle.split.panes();
            let at = split_pane_offsets_in(&panes, handle.split.total.get())[pane];
            // After those of the collapsed panes before it.
            let before = panes[..pane].iter().rev().take_while(|pane| pane.collapsed);
            let before = before.count();
            let line = if before < pane { AFTER_LINE } else { 0.0 };
            let left = at + line + before as f32 * AT_EDGE;
            style.absolute = Some([Some(left), Some(0.0), None, Some(0.0)]);
        }));
        (row.into(), edge.into())
    }
}

impl Handle {
    /// Which of the two surfaces is there: `None`, as no pane after it is shown.
    fn which(&self) -> Option<usize> {
        if let Some(dragged) = self.dragging.get() {
            return Some(dragged);
        }
        self.split.state.with(|state| {
            let beside = state[self.pane + 1..].iter().any(|pane| !pane.collapsed);
            beside.then(|| usize::from(state[self.pane].collapsed))
        })
    }

    fn surface(&self, which: usize, name: &str) -> Surface {
        let [hides, tells, drags, keys, sets] = std::array::from_fn(|_| self.clone());
        let drag: RefCell<Option<Drag>> = RefCell::new(None);
        let drag = Rc::new(drag);
        let escaped = drag.clone();
        let mut surface = Surface::new()
            .width(WIDTH)
            .cursor(CursorKind::ResizeHorizontal)
            .hidden(move || hides.which() != Some(which))
            .a11y_role(AccessibilityRole::Separator)
            .a11y_label(name.to_string())
            .a11y_range(move || tells.range(), move |value| sets.set(value as f32))
            .on_pointer(move |event| drags.drag(which, &drag, &event))
            .focus_handle(&self.surfaces[which]);
        surface = match self.split.keys {
            true => surface
                .focusable(true)
                .on_key_press(move |key, modifiers| keys.key(&escaped, key, modifiers)),
            false => surface.focusable(false),
        };
        if let Some(id) = &self.split.test_id {
            surface = surface.test_id(format!("{id}-divider-{}", self.pane));
        }
        surface
    }

    /// The focus goes from one surface to the other, as the pane collapses or is
    /// shown again.
    fn hand_the_focus_on(&self) {
        let me = self.clone();
        let last = Cell::new(None);
        effect(move || {
            let now = me.which();
            if let (Some(before), Some(now)) = (last.replace(now), now) {
                if before != now && me.surfaces[before].is_focused() {
                    me.surfaces[now].focus();
                }
            }
        });
    }

    /// The least and the greatest size of the pane in the room there is, and where
    /// it begins.
    fn room(&self, panes: &[SplitPane]) -> (f32, f32, f32) {
        let (pane, total) = (&panes[self.pane], self.split.total.get());
        let start = split_pane_offsets_in(panes, total)[self.pane];
        let room = split_pane_room(panes, total, self.pane);
        (pane.min, pane.max.min(room).max(pane.min), start)
    }

    fn shown(&self, panes: &[SplitPane]) -> f32 {
        split_shown_sizes(panes, self.split.total.get())[self.pane]
    }

    /// What assistive technology reads: the size that the pane shows. During a
    /// drag what it was, so that not each of its steps is told.
    fn range(&self) -> AccessibilityRange {
        if self.dragging.get().is_some() {
            if let Some(told) = self.told.borrow().clone() {
                return told;
            }
        }
        let panes = self.split.panes();
        let (least, greatest, _) = self.room(&panes);
        let pane = &panes[self.pane];
        let shown = self.shown(&panes).round();
        // Less than half the least size is collapsed, as in a drag.
        let min = if pane.collapsible { 0.0 } else { least };
        let text = match pane.collapsed {
            true => self.split.strings.collapsed.clone(),
            false => {
                let size = &self.split.strings.size;
                size.replace("{size}", &shown.to_string())
            }
        };
        let (shown, min, max) = (shown.into(), min.into(), greatest.round().into());
        let range = AccessibilityRange::new(shown, min, max, STEP.into()).text(text);
        *self.told.borrow_mut() = Some(range.clone());
        range
    }

    /// Show the panes as `panes`, and tell the app.
    fn show(&self, panes: &[SplitPane]) {
        let id = self.surfaces.iter().find_map(FocusHandle::widget);
        let change = SplitChange::new(
            id.unwrap_or(WidgetId(0)),
            panes.iter().map(|pane| pane.size).collect(),
            panes.iter().map(|pane| pane.collapsed).collect(),
        );
        write_back(&self.split.specs, self.split.state, &change);
        if let Some(on_change) = &self.split.on_change {
            on_change(change);
        }
    }

    /// Move the divider to `position`, as in a drag.
    fn move_to(&self, position: f32) {
        let total = self.split.total.get_untracked();
        let panes = untrack(|| self.split.panes());
        if let Some(panes) = split_dragged(&panes, total, self.pane, position) {
            self.show(&panes);
        }
    }

    /// Assistive technology asks for a size.
    fn set(&self, size: f32) {
        let start = untrack(|| self.room(&self.split.panes()).2);
        self.move_to(start + size);
    }

    fn collapse(&self, collapsed: bool) {
        let mut panes = untrack(|| self.split.panes());
        let pane = &mut panes[self.pane];
        if pane.collapsible && pane.collapsed != collapsed {
            pane.collapsed = collapsed;
            pane.size = self
                .split
                .state
                .with_untracked(|state| state[self.pane].size);
            self.show(&panes);
        }
    }

    fn drag(&self, which: usize, drag: &RefCell<Option<Drag>>, event: &PointerEvent) {
        match event.phase {
            PointerPhase::Down if event.button == Some(PointerButton::Primary) => {
                *drag.borrow_mut() = Some(Drag {
                    grab: event.x,
                    before: self.split.state.get_untracked(),
                });
                self.dragging.set(Some(which));
            }
            PointerPhase::Move => {
                let Some(grab) = drag.borrow().as_ref().map(|drag| drag.grab) else {
                    return;
                };
                // The surface goes with the divider, or stands at the edge.
                let edge = untrack(|| {
                    let panes = self.split.panes();
                    let start = self.room(&panes).2;
                    start + if which == 0 { self.shown(&panes) } else { 0.0 }
                });
                self.move_to(edge + event.x - grab);
            }
            PointerPhase::Up => {
                if drag.take().is_some() {
                    self.dragging.set(None);
                }
            }
            PointerPhase::Cancel => self.cancel(drag),
            _ => {}
        }
    }

    /// The panes are as before the drag.
    fn cancel(&self, drag: &RefCell<Option<Drag>>) {
        let Some(drag) = drag.take() else {
            return;
        };
        if self.split.state.get_untracked() != drag.before {
            self.show(&native_panes(&self.split.specs, &drag.before));
            self.split.state.set(drag.before);
        }
        self.dragging.set(None);
    }

    fn key(&self, drag: &RefCell<Option<Drag>>, key: Key, modifiers: Modifiers) -> bool {
        if drag.borrow().is_some() {
            if key == Key::Escape {
                self.cancel(drag);
            }
            return true;
        }
        let panes = untrack(|| self.split.panes());
        let (least, greatest, start) = untrack(|| self.room(&panes));
        let collapsed = panes[self.pane].collapsed;
        let step = match modifiers {
            Modifiers::NONE => STEP,
            Modifiers::SHIFT => SMALL_STEP,
            _ => return false,
        };
        let plain = modifiers.is_empty();
        let to = match key {
            Key::ArrowLeft | Key::Home if collapsed => return true,
            Key::ArrowRight if collapsed => {
                self.collapse(false);
                return true;
            }
            // An arrow key never collapses the pane.
            Key::ArrowLeft => (untrack(|| self.shown(&panes)) - step).max(least),
            Key::ArrowRight => untrack(|| self.shown(&panes)) + step,
            Key::Home if plain => least,
            Key::End if plain => greatest,
            Key::Enter | Key::Space if plain && panes[self.pane].collapsible => {
                self.collapse(!collapsed);
                return true;
            }
            _ => return false,
        };
        self.move_to(start + to);
        true
    }
}
