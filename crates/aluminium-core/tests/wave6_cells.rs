//! Appendix B's cell patch vectors through the headless cell grid (W6-A2):
//! the patches arrive as `UpdateCells`, the grid's requests
//! (`CellSnapshotRequested`, `CellPaste`) go out in the dispatcher, and a
//! scripted stand-in for the grid core answers them. The applier's own
//! unit tests (`cells/patch.rs`) check every vector without a backend.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::protocol::*;
use aluminium_core::runtime::{OwnerReply, WidgetOwner};
use aluminium_core::{App, Column, Window};
use std::cell::RefCell;
use std::rc::Rc;

type Answer = Box<dyn FnMut(&Event) -> Vec<Mutation>>;

struct GridCore {
    received: Rc<RefCell<Vec<Event>>>,
    answer: Rc<RefCell<Option<Answer>>>,
}

impl WidgetOwner for GridCore {
    fn event(&self, event: Event) -> OwnerReply {
        self.reply(event).into()
    }
}

impl GridCore {
    fn reply(&self, event: Event) -> Vec<Mutation> {
        self.received.borrow_mut().push(event.clone());
        match self.answer.borrow_mut().as_mut() {
            Some(answer) => answer(&event),
            None => Vec::new(),
        }
    }
}

struct Grid {
    ui: HeadlessUi,
    id: WidgetId,
    received: Rc<RefCell<Vec<Event>>>,
    answer: Rc<RefCell<Option<Answer>>>,
}

impl Grid {
    fn new() -> Self {
        let mut ui = HeadlessUi::new(App::new().window(Window::new("t", || Column::new().into())));
        let id = ui
            .core()
            .reserve_widget_id(NativeParent::Window(WindowId(1)));
        let received = Rc::new(RefCell::new(Vec::new()));
        let answer: Rc<RefCell<Option<Answer>>> = Rc::new(RefCell::new(None));
        ui.core().set_widget_owner(
            id,
            Some(Rc::new(GridCore {
                received: received.clone(),
                answer: answer.clone(),
            })),
        );
        ui.apply_mutations(vec![
            Mutation::Create {
                id,
                kind: WidgetKind::CellGrid,
                parent: NativeParent::Window(WindowId(1)),
                props: vec![Prop::CellInput(true)],
                before: None,
            },
            Mutation::SetFrame {
                id,
                frame: Rect::new(0.0, 0.0, 200.0, 100.0),
            },
        ]);
        Self {
            ui,
            id,
            received,
            answer,
        }
    }

    fn patch(&mut self, patch: CellPatch) {
        self.ui.apply_mutations(vec![Mutation::UpdateCells {
            id: self.id,
            patch: Box::new(patch),
        }]);
    }

    fn rows(&self) -> Vec<String> {
        self.ui
            .grid(self.id)
            .snapshot()
            .rows
            .into_iter()
            .map(|r| r.replace(' ', "·"))
            .collect()
    }

    fn revisions(&mut self) -> Vec<Option<u64>> {
        self.ui
            .take_presented(self.id)
            .into_iter()
            .map(|f| f.revision)
            .collect()
    }

    fn answer(&self, f: impl FnMut(&Event) -> Vec<Mutation> + 'static) {
        *self.answer.borrow_mut() = Some(Box::new(f));
    }
}

fn paint(r: u8, g: u8, b: u8) -> CellPaint {
    CellPaint::new(Rgba::rgb(r, g, b))
}

fn reserved() -> Vec<(u32, CellPaint)> {
    (0..4).map(|i| (i, paint(i as u8, 0, 0))).collect()
}

fn run(row: u16, column: u16, columns: u16, text: &str) -> CellRun {
    CellRun::new(row, column, columns, text, RunShape::Single, 0)
}

fn snapshot(revision: u64, size: (u16, u16), top_line: u64, runs: Vec<CellRun>) -> CellPatch {
    let mut p = CellPatch::new(revision, None, size, top_line);
    p.paints = reserved();
    p.runs = runs;
    p.cursor = CursorPatch::Hidden;
    p.selection = Some(Vec::new());
    p
}

#[test]
fn b1_write_scroll_write_then_b2_a_jump_into_history() {
    let mut g = Grid::new();
    g.patch(snapshot(
        7,
        (4, 3),
        10,
        vec![run(0, 0, 1, "a"), run(1, 0, 1, "b"), run(2, 0, 1, "c")],
    ));
    assert_eq!(g.rows(), ["a···", "b···", "c···"]);
    let mut p = CellPatch::new(8, Some(7), (4, 3), 11);
    p.shift = Some(CellShift::new(0, 3, 1));
    p.runs = vec![run(1, 0, 1, "A"), run(2, 0, 1, "B")];
    g.patch(p);
    assert_eq!(g.rows(), ["b···", "A···", "B···"]);
    assert_eq!(g.ui.grid(g.id).text(), "b\nA\nB");
    assert_eq!(g.revisions(), [Some(7), Some(8)]);

    // B2: the user scrolls to line 3; the core answers with the history.
    g.answer(|e| match e {
        Event::CellScrolled { id, line } if *line == 3.0 => {
            let mut p = CellPatch::new(9, Some(8), (4, 3), 3);
            p.runs = vec![run(0, 0, 2, "h3"), run(1, 0, 2, "h4"), run(2, 0, 2, "h5")];
            p.cursor = CursorPatch::Hidden;
            vec![Mutation::UpdateCells {
                id: *id,
                patch: Box::new(p),
            }]
        }
        _ => Vec::new(),
    });
    g.ui.scroll_cells(g.id, 3.0);
    assert_eq!(g.rows(), ["h3··", "h4··", "h5··"]);
    assert_eq!(g.ui.grid(g.id).snapshot().cursor, None);
    let mut then = CellPatch::new(10, Some(9), (4, 3), 3);
    then.history = CellHistory::new(0, 14);
    g.patch(then);
    assert_eq!(g.rows(), ["h3··", "h4··", "h5··"]);
    assert_eq!(g.ui.grid(g.id).snapshot().revision, Some(10));
}

#[test]
fn b4_narrow_over_wide() {
    let mut g = Grid::new();
    let mut s = snapshot(1, (4, 1), 0, Vec::new());
    s.runs = vec![
        CellRun::new(0, 0, 2, "世", RunShape::Wide, 0),
        run(0, 2, 1, "x"),
    ];
    g.patch(s);
    assert_eq!(g.rows(), ["世x·"]);
    let mut p = CellPatch::new(2, Some(1), (4, 1), 0);
    p.runs = vec![CellRun::new(0, 2, 2, "界", RunShape::Wide, 0)];
    g.patch(p);
    assert_eq!(g.rows(), ["世界"]);
}

#[test]
fn b5_a_theme_change_keeps_the_cells() {
    let mut g = Grid::new();
    let mut s = snapshot(20, (4, 1), 50, Vec::new());
    s.paints.push((4, paint(0, 200, 0)));
    s.runs = vec![CellRun::new(0, 0, 2, "ok", RunShape::Single, 4)];
    g.patch(s);
    let mut p = CellPatch::new(21, Some(20), (4, 1), 50);
    p.paints = reserved()
        .into_iter()
        .chain([(4, paint(0, 120, 0))])
        .collect();
    g.patch(p);
    assert_eq!(g.rows(), ["ok··"]);
    assert_eq!(g.ui.grid(g.id).snapshot().paints, [[4, 4, 0, 0]]);
    assert_eq!(g.ui.grid(g.id).state.viewport.paints[&4], paint(0, 120, 0));
}

#[test]
fn b6_a_missing_base_asks_for_a_snapshot_once_in_the_dispatcher() {
    let mut g = Grid::new();
    g.patch(snapshot(7, (4, 1), 0, vec![run(0, 0, 1, "a")]));
    g.revisions();
    // The core answers a snapshot request with the snapshot of 9.
    g.answer(|e| match e {
        Event::CellSnapshotRequested { id, have: Some(7) } => vec![Mutation::UpdateCells {
            id: *id,
            patch: Box::new(snapshot(9, (4, 1), 0, vec![run(0, 0, 3, "abc")])),
        }],
        _ => Vec::new(),
    });
    // Revision 8 was lost; 9 is on 8.
    let mut nine = CellPatch::new(9, Some(8), (4, 1), 0);
    nine.runs = vec![run(0, 2, 1, "c")];
    g.patch(nine);
    let requests: Vec<Event> = g.received.borrow().clone();
    assert_eq!(
        requests,
        [Event::CellSnapshotRequested {
            id: g.id,
            have: Some(7)
        }]
    );
    assert_eq!(g.rows(), ["abc·"]);
    // The frame shows 9, never the rejected patch.
    assert_eq!(g.revisions(), [Some(9)]);
    let mut ten = CellPatch::new(10, Some(9), (4, 1), 0);
    ten.runs = vec![run(0, 3, 1, "d")];
    g.patch(ten);
    assert_eq!(g.rows(), ["abcd"]);
}

#[test]
fn b6_a_patch_before_the_snapshot_is_ignored_with_no_second_request() {
    let mut g = Grid::new();
    g.patch(snapshot(7, (4, 1), 0, vec![run(0, 0, 1, "a")]));
    // A core whose snapshot comes later.
    let mut nine = CellPatch::new(9, Some(8), (4, 1), 0);
    nine.runs = vec![run(0, 2, 1, "c")];
    let mut ten = CellPatch::new(10, Some(9), (4, 1), 0);
    ten.runs = vec![run(0, 3, 1, "d")];
    g.patch(nine);
    g.patch(ten);
    assert_eq!(g.rows(), ["a···"]);
    let requests = g
        .received
        .borrow()
        .iter()
        .filter(|e| matches!(e, Event::CellSnapshotRequested { .. }))
        .count();
    assert_eq!(requests, 1, "no second request");
    g.patch(snapshot(10, (4, 1), 0, vec![run(0, 0, 4, "abcd")]));
    let mut eleven = CellPatch::new(11, Some(10), (4, 1), 0);
    eleven.runs = vec![run(0, 0, 1, "z")];
    g.patch(eleven);
    assert_eq!(g.rows(), ["zbcd"]);
}

#[test]
fn b6_a_snapshot_later_in_the_batch_leaves_nothing_to_ask_for() {
    let mut g = Grid::new();
    g.patch(snapshot(7, (4, 1), 0, vec![run(0, 0, 1, "a")]));
    g.revisions();
    let mut eight = CellPatch::new(9, Some(8), (4, 1), 0);
    eight.runs = vec![run(0, 2, 1, "c")];
    let update = |patch| Mutation::UpdateCells {
        id: g.id,
        patch: Box::new(patch),
    };
    let batch = vec![
        update(eight),
        update(snapshot(9, (4, 1), 0, vec![run(0, 0, 3, "abc")])),
    ];
    g.ui.apply_mutations(batch);
    assert_eq!(*g.received.borrow(), []);
    assert_eq!(g.rows(), ["abc·"]);
    assert_eq!(g.revisions(), [Some(9)]);
}

#[test]
fn a_read_only_grid_takes_no_text() {
    let mut g = Grid::new();
    g.ui.type_cells(g.id, "x");
    assert_eq!(g.received.borrow().len(), 1);
    g.ui.apply_mutations(vec![Mutation::SetProp {
        id: g.id,
        prop: Prop::CellInput(false),
    }]);
    g.ui.type_cells(g.id, "y");
    assert_eq!(g.received.borrow().len(), 1, "no CellText");
}

#[test]
fn paste_sends_the_clipboard_in_the_dispatcher() {
    let mut g = Grid::new();
    g.ui.chrome.clipboard = Some("pasted".into());
    g.ui.apply_mutations(vec![Mutation::PasteCells { id: g.id }]);
    assert_eq!(
        g.received.borrow().as_slice(),
        [Event::CellPaste {
            id: g.id,
            text: "pasted".into()
        }]
    );
}

#[test]
fn an_invalid_patch_is_a_core_bug() {
    let mut g = Grid::new();
    g.patch(snapshot(1, (4, 1), 0, vec![run(0, 0, 1, "a")]));
    let mut bad = CellPatch::new(2, Some(1), (4, 1), 0);
    bad.runs = vec![run(0, 3, 2, "zz")];
    let id = g.id;
    let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        g.ui.apply_mutations(vec![Mutation::UpdateCells {
            id,
            patch: Box::new(bad),
        }])
    }))
    .expect_err("refused");
    let message = err.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(message.contains("core bug in cell grid"), "{message}");
}

/// Astra round 2: a disabled control takes no user input.
#[test]
fn a_disabled_picker_or_grid_ignores_the_user() {
    let mut g = Grid::new();
    let mut control = |kind, props: Vec<Prop>| {
        let parent = NativeParent::Window(WindowId(1));
        let id = g.ui.core().reserve_widget_id(parent);
        g.ui.core().set_widget_owner(
            id,
            Some(Rc::new(GridCore {
                received: g.received.clone(),
                answer: g.answer.clone(),
            })),
        );
        g.ui.apply_mutations(vec![
            Mutation::Create {
                id,
                kind,
                parent,
                props,
                before: None,
            },
            Mutation::SetFrame {
                id,
                frame: Rect::new(0.0, 100.0, 100.0, 24.0),
            },
        ]);
        id
    };
    let date = control(WidgetKind::DatePicker, Vec::new());
    let color = control(WidgetKind::ColorWell, Vec::new());
    let grid = g.id;
    let when = DateTime::new(
        Date::new(2026, 12, 21).unwrap(),
        Time::new(9, 30, 0).unwrap(),
    );
    let red = Rgba::rgb(255, 0, 0);
    let use_them = |g: &mut Grid| {
        g.received.borrow_mut().clear();
        g.ui.set_date(date, when);
        g.ui.set_color(color, red, true);
        g.ui.type_cells(grid, "a");
        g.received.borrow().len()
    };
    let enable = |g: &mut Grid, on| {
        let all = [date, color, grid].map(|id| Mutation::SetProp {
            id,
            prop: Prop::Enabled(on),
        });
        g.ui.apply_mutations(all.to_vec());
    };
    enable(&mut g, false);
    assert_eq!(use_them(&mut g), 0);
    assert_eq!(g.ui.widget(date).wave6.date, None);
    assert_eq!(g.ui.widget(color).wave6.color, None);
    enable(&mut g, true);
    assert_eq!(use_them(&mut g), 3);
    assert_eq!(g.ui.widget(date).wave6.date, Some(when));
    assert_eq!(g.ui.widget(color).wave6.color, Some(red));
}
