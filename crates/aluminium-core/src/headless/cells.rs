//! The headless reference for `WidgetKind::CellGrid` (`WAVE6.md` §2.4,
//! W6-A2) and the other wave 6 widgets' props: a grid applies each
//! `CellPatch` with the reference applier ([`crate::cells::patch`]), asks
//! for a snapshot once when a patch's base is missing, and pastes the
//! clipboard; a date picker, colour well, gradient shape and accessible
//! range keep what they were sent and report what the user does.

use super::table::RowStepReport;
use super::{FakeWidget, HeadlessUi};
use crate::cells::patch::{CellGridState, PatchError, Received};
use crate::inspect::{CellsSnapshot, PresentedFrame};
use crate::protocol::*;
use std::collections::VecDeque;

/// What a headless cell grid holds.
#[derive(Clone, Debug, Default)]
pub struct HeadlessGrid {
    /// The viewport, and whether a snapshot was asked for.
    pub state: CellGridState,
    /// A `CellSnapshotRequested` to send: the revision held.
    snapshot: Option<Option<u64>>,
    /// Pastes to send, in order.
    pastes: VecDeque<String>,
    pub(super) frames: Vec<PresentedFrame>,
    dirty: bool,
    /// Requests the dispatcher sent, for tests.
    pub sent: Vec<Event>,
    pub metrics: Option<CellMetrics>,
    pub input: bool,
    pub option_as_meta: bool,
    /// The input method's marked text, while composing
    /// ([`HeadlessUi::compose_cells`]).
    pub composing: Option<String>,
    /// Every patch received since [`HeadlessUi::log_cell_patches`], for
    /// the counts of `WAVE6.md` §6.7; `None` when not logging.
    pub patches: Option<Vec<CellPatch>>,
}

impl HeadlessGrid {
    /// Readback for [`crate::inspect::BackendTestDriver::cells`].
    pub fn snapshot(&self) -> CellsSnapshot {
        let v = &self.state.viewport;
        CellsSnapshot {
            revision: v.revision,
            size: v.size,
            top_line: v.top_line,
            rows: v.rows_text(),
            paints: v.rows_paints(),
            paint_table: v.paints_in_use(),
            cursor: v.cursor,
            selection: v.selection.clone(),
        }
    }

    /// Readback for [`crate::inspect::BackendTestDriver::cell_text`]: the
    /// lines without trailing blanks, joined with `\n`, without the blank
    /// lines at the end (`WAVE6.md` §6.8; the viewport's extra row is not
    /// on screen).
    pub fn text(&self) -> String {
        let lines: Vec<String> = self
            .state
            .viewport
            .rows_text()
            .iter()
            .map(|l| l.trim_end_matches(' ').to_string())
            .collect();
        lines.join("\n").trim_end_matches('\n').to_string()
    }
}

/// The wave 6 props of a widget that is not a table or a grid.
#[derive(Clone, Debug, Default)]
pub struct Wave6Props {
    pub date: Option<DateTime>,
    pub date_limits: (Option<DateTime>, Option<DateTime>),
    pub date_parts: Option<DateParts>,
    pub date_style: Option<DateStyle>,
    pub color: Option<Rgba>,
    pub alpha: bool,
    pub color_update: Option<ColorUpdate>,
    pub gradient: Option<LinearGradient>,
    pub range: Option<AccessibilityRange>,
    /// `Prop::AccessibilityActions`.
    pub actions: AccessibilityActions,
}

/// Apply a wave 6 prop to a widget that is not a table or a grid; false if
/// `prop` is not one.
pub(super) fn wave6_prop(w: &mut FakeWidget, prop: &Prop) -> bool {
    match prop {
        Prop::DateValue(v) => {
            super::expect_kind(w, "DateValue", &[WidgetKind::DatePicker]);
            w.wave6.date = Some(*v);
        }
        Prop::DateLimits { min, max } => {
            super::expect_kind(w, "DateLimits", &[WidgetKind::DatePicker]);
            w.wave6.date_limits = (*min, *max);
        }
        Prop::DateParts(parts) => {
            super::expect_kind(w, "DateParts", &[WidgetKind::DatePicker]);
            w.wave6.date_parts = Some(*parts);
        }
        Prop::DateStyle(style) => {
            super::expect_kind(w, "DateStyle", &[WidgetKind::DatePicker]);
            w.wave6.date_style = Some(*style);
        }
        Prop::WellColor(c) => {
            super::expect_kind(w, "WellColor", &[WidgetKind::ColorWell]);
            w.wave6.color = Some(*c);
        }
        Prop::WellAlpha(a) => {
            super::expect_kind(w, "WellAlpha", &[WidgetKind::ColorWell]);
            w.wave6.alpha = *a;
        }
        Prop::WellUpdate(u) => {
            super::expect_kind(w, "WellUpdate", &[WidgetKind::ColorWell]);
            w.wave6.color_update = Some(*u);
        }
        Prop::Gradient(g) => {
            super::expect_kind(w, "Gradient", &[WidgetKind::Shape]);
            if let Some(g) = g {
                assert!(g.is_valid(), "invalid gradient {g:?}");
            }
            w.wave6.gradient = g.clone();
        }
        Prop::AccessibilityRange(r) => {
            super::expect_kind(w, "AccessibilityRange", &[WidgetKind::Surface]);
            w.wave6.range = r.as_deref().cloned();
            // A drawn control's numbers, as where it has no such range.
            if let Some(r) = r {
                (w.min, w.max, w.value) = (r.min, r.max, r.value);
            }
        }
        Prop::AccessibilityActions(actions) => {
            let kinds = [WidgetKind::Surface, WidgetKind::Table];
            super::expect_kind(w, "AccessibilityActions", &kinds);
            w.wave6.actions = *actions;
        }
        _ => return false,
    }
    true
}

impl HeadlessUi {
    /// Cell grid `id`'s state.
    ///
    /// # Panics
    ///
    /// If `id` is not a cell grid.
    pub fn grid(&self, id: WidgetId) -> &HeadlessGrid {
        self.grids
            .get(&id)
            .unwrap_or_else(|| panic!("{id} is not a cell grid"))
    }

    /// Keep every `CellPatch` cell grid `id` receives from now on; take
    /// them with [`HeadlessUi::take_cell_patches`].
    ///
    /// # Panics
    ///
    /// If `id` is not a cell grid.
    pub fn log_cell_patches(&mut self, id: WidgetId) {
        let grid = self
            .grids
            .get_mut(&id)
            .unwrap_or_else(|| panic!("{id} is not a cell grid"));
        grid.patches = Some(Vec::new());
    }

    /// The patches cell grid `id` received since the last call, in order;
    /// empty when not logging.
    ///
    /// # Panics
    ///
    /// If `id` is not a cell grid.
    pub fn take_cell_patches(&mut self, id: WidgetId) -> Vec<CellPatch> {
        let grid = self
            .grids
            .get_mut(&id)
            .unwrap_or_else(|| panic!("{id} is not a cell grid"));
        grid.patches
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    pub(super) fn grid_created(&mut self, id: WidgetId, kind: WidgetKind) {
        if kind == WidgetKind::CellGrid {
            self.grids.insert(id, HeadlessGrid::default());
        }
    }

    /// A cell grid prop: true if `prop` was one.
    pub(super) fn grid_prop(&mut self, id: WidgetId, prop: &Prop) -> bool {
        let Some(grid) = self.grids.get_mut(&id) else {
            return false;
        };
        match prop {
            Prop::CellMetrics(m) => grid.metrics = Some(*m),
            Prop::CellInput(on) => grid.input = *on,
            Prop::OptionAsMeta(on) => grid.option_as_meta = *on,
            _ => return false,
        }
        true
    }

    /// Apply a cell grid mutation; false if `m` is not one.
    pub(super) fn apply_grid(&mut self, m: &Mutation) -> bool {
        match m {
            Mutation::UpdateCells { id, patch } => {
                let grid = self
                    .grids
                    .get_mut(id)
                    .unwrap_or_else(|| panic!("UpdateCells for {id}, which is not a cell grid"));
                if let Some(log) = grid.patches.as_mut() {
                    log.push(patch.as_ref().clone());
                }
                match grid.state.receive(patch) {
                    // What an earlier patch of the batch lacked, this one
                    // made up for: nothing is missing any more.
                    Ok(Received::Applied) => {
                        grid.dirty = true;
                        grid.snapshot = None;
                    }
                    Ok(Received::RequestSnapshot { have }) => grid.snapshot = Some(have),
                    Ok(Received::Ignored) => {}
                    Err(PatchError::Invalid(why)) => {
                        panic!("core bug in cell grid {id}: {why}")
                    }
                    Err(PatchError::MissingBase { have }) => grid.snapshot = Some(have),
                }
            }
            Mutation::PasteCells { id } => {
                let text = self.chrome.clipboard.clone().unwrap_or_default();
                let grid = self
                    .grids
                    .get_mut(id)
                    .unwrap_or_else(|| panic!("PasteCells for {id}, which is not a cell grid"));
                grid.pastes.push_back(text);
            }
            _ => return false,
        }
        true
    }

    /// The grids' requests for this round of the dispatcher. Returns
    /// whether any was sent.
    pub(super) fn grid_requests(&mut self, report: &mut RowStepReport) -> bool {
        let mut sent = false;
        let grids: Vec<WidgetId> = self.grids.keys().copied().collect();
        for id in grids {
            // Looked up again after each reply, which may destroy it.
            while let Some(grid) = self.grids.get_mut(&id) {
                let request = if let Some(have) = grid.snapshot.take() {
                    Event::CellSnapshotRequested { id, have }
                } else if let Some(text) = grid.pastes.pop_front() {
                    Event::CellPaste { id, text }
                } else {
                    break;
                };
                grid.sent.push(request.clone());
                sent = true;
                report.requests += 1;
                let batch = self.core.handle_event(request);
                self.apply(batch);
            }
        }
        sent
    }

    /// A frame for each grid that changed. Returns whether one was drawn.
    pub(super) fn present_grids(&mut self) -> bool {
        let mut drew = false;
        for grid in self.grids.values_mut() {
            if grid.dirty {
                grid.frames.push(PresentedFrame {
                    revision: grid.state.viewport.revision,
                    ..PresentedFrame::default()
                });
                grid.dirty = false;
                drew = true;
            }
        }
        drew
    }

    /// The user scrolls cell grid `id` to line `line` (fractional while
    /// the scroll is under way).
    pub fn scroll_cells(&mut self, id: WidgetId, line: f64) {
        assert!(self.grids.contains_key(&id), "{id} is not a cell grid");
        self.event(Event::CellScrolled { id, line });
    }

    /// The user types `text` into cell grid `id`. A read-only grid
    /// (`CellInput(false)`) takes no text, and neither does a disabled one.
    pub fn type_cells(&mut self, id: WidgetId, text: &str) {
        if !self.grid(id).input || !self.widgets[&id].enabled {
            return;
        }
        self.event(Event::CellText {
            id,
            text: text.into(),
        });
    }

    /// The input method marks `text` in cell grid `id` (`WAVE6.md` §6.4,
    /// step 1): the core hears `CellComposition` with the caret at its end;
    /// the program hears nothing yet. A read-only or disabled grid takes no
    /// text.
    pub fn compose_cells(&mut self, id: WidgetId, text: &str) {
        if !self.grid(id).input || !self.widgets[&id].enabled {
            return;
        }
        self.grids.get_mut(&id).expect("a grid").composing = Some(text.to_string());
        self.event(Event::CellComposition {
            id,
            text: text.into(),
            caret: text.chars().count() as u32,
        });
    }

    /// The input method commits `text` in cell grid `id`: one `CellText`,
    /// then an empty `CellComposition` (§6.4, "Commit").
    ///
    /// # Panics
    ///
    /// If nothing is being composed there.
    pub fn commit_cells(&mut self, id: WidgetId, text: &str) {
        let grid = self.grids.get_mut(&id).expect("a grid");
        assert!(grid.composing.take().is_some(), "no composition in {id}");
        self.event(Event::CellText {
            id,
            text: text.into(),
        });
        self.end_cells_composition(id);
    }

    /// The composition in cell grid `id` is cancelled (Escape, or the input
    /// method): an empty `CellComposition`, and the program gets nothing.
    ///
    /// # Panics
    ///
    /// If nothing is being composed there.
    pub fn cancel_cells_composition(&mut self, id: WidgetId) {
        let grid = self.grids.get_mut(&id).expect("a grid");
        assert!(grid.composing.take().is_some(), "no composition in {id}");
        self.end_cells_composition(id);
    }

    fn end_cells_composition(&mut self, id: WidgetId) {
        self.event(Event::CellComposition {
            id,
            text: String::new(),
            caret: 0,
        });
    }

    /// The user picks date `value` in date picker `id`. A disabled one
    /// takes no input.
    pub fn set_date(&mut self, id: WidgetId, value: DateTime) {
        super::expect_kind(&self.widgets[&id], "set_date", &[WidgetKind::DatePicker]);
        let picker = self.widgets.get_mut(&id).expect("live");
        if !picker.enabled {
            return;
        }
        picker.wave6.date = Some(value);
        self.event(Event::DateChanged { id, value });
    }

    /// The user picks colour `color` in colour well `id`; `committed` once
    /// the pick ends. A disabled one takes no input.
    pub fn set_color(&mut self, id: WidgetId, color: Rgba, committed: bool) {
        super::expect_kind(&self.widgets[&id], "set_color", &[WidgetKind::ColorWell]);
        let well = self.widgets.get_mut(&id).expect("live");
        if !well.enabled {
            return;
        }
        well.wave6.color = Some(color);
        self.event(Event::ColorChanged {
            id,
            color,
            committed,
        });
    }

    /// An assistive technology sets surface `id`'s accessible range to
    /// `value`. A disabled one takes no input.
    pub fn adjust_accessibility(&mut self, id: WidgetId, value: f64) {
        assert!(
            self.widgets[&id].wave6.range.is_some(),
            "{id} has no AccessibilityRange"
        );
        if !self.widgets[&id].enabled {
            return;
        }
        self.event(Event::AccessibilityAdjusted { id, value });
    }

    /// An assistive technology asks surface `id` for `action`
    /// (`Prop::AccessibilityActions`), or presses one that is only
    /// clickable. `Err` where it is not offered, or may not be done now: the
    /// surface is disabled, hidden, or behind a modal one.
    pub fn perform_accessibility(
        &mut self,
        id: WidgetId,
        action: AccessibilityAction,
    ) -> Result<(), String> {
        let w = self.widgets.get(&id).ok_or(format!("{id} is gone"))?;
        let offered = w.wave6.actions.offers(action);
        let clicked = action == AccessibilityAction::Press && w.clickable;
        if !offered && !clicked {
            return Err(format!("{id} does not offer {action:?}"));
        }
        if !w.enabled {
            return Err(format!("{id} is disabled"));
        }
        if self.is_out_of_reach(id) {
            return Err(format!("{id} is hidden, or behind a modal surface"));
        }
        self.event(match offered {
            true => Event::AccessibilityAction { id, action },
            false => Event::Clicked { id },
        });
        Ok(())
    }
}
