//! The cell grid as an ops client drives it (W6-D, `WAVE6.md` §6, §2.5):
//! `NodeKind::CellGrid` with its props, `Op::UpdateCells` frames, and the
//! node events `CellInput` and `CellsResized`.

use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::protocol::*;
use aluminium_core::tree::composite::Value;
use aluminium_core::tree::*;
use aluminium_core::{App, UiCore};

const W: WindowId = WindowId(1);
const GRID: NodeId = NodeId(1);

fn prop(name: &str, value: Value) -> Op {
    Op::SetCompositeProp {
        id: GRID,
        name: name.into(),
        value,
    }
}

/// A client whose window is one grid, with `props` and, if `listen`, a
/// listener for its input.
fn client(props: Vec<Op>, listen: bool) -> HeadlessUi {
    let core = UiCore::new(App::new().name("Ops"));
    let mut ops = vec![Op::CreateNode {
        id: GRID,
        kind: NodeKind::CellGrid,
    }];
    ops.extend(props);
    if listen {
        ops.push(Op::Listen {
            id: GRID,
            events: EventMask::CELLS,
        });
    }
    ops.push(Op::OpenWindow {
        window: W,
        options: WindowOptions::new("Ops").size(640.0, 480.0),
        root: GRID,
    });
    core.apply_ops(&ops).expect("the window opens");
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    settle(&mut ui);
    ui
}

fn settle(ui: &mut HeadlessUi) {
    ui.flush();
    for _ in 0..4 {
        ui.advance_timers(16);
    }
    ui.flush();
}

/// The grid's node events since the last call.
fn events(ui: &mut HeadlessUi) -> Vec<NodeEventKind> {
    ui.flush();
    ui.core()
        .take_app_events()
        .into_iter()
        .filter_map(|e| match e {
            AppEvent::Node { id: GRID, kind, .. } => Some(kind),
            _ => None,
        })
        .collect()
}

fn write(ui: &mut HeadlessUi, edits: Vec<CellEdit>) {
    ui.core()
        .apply_ops(&[Op::UpdateCells {
            id: GRID,
            frame: CellFrame::new(edits),
        }])
        .expect("UpdateCells applies");
    settle(ui);
}

fn rows(ui: &HeadlessUi) -> Vec<String> {
    let id = ui.only(WidgetKind::CellGrid);
    ui.grid(id)
        .state
        .viewport
        .rows_text()
        .iter()
        .map(|r| r.trim_end().to_string())
        .collect()
}

fn put(row: u16, text: &str) -> CellEdit {
    CellEdit::Put {
        row,
        column: 0,
        text: text.into(),
        style: CellStyle::new(),
    }
}

#[test]
fn a_clients_frames_reach_the_grid_and_its_typing_comes_back() {
    let mut ui = client(
        vec![
            prop("label", Value::Text("console".into())),
            prop("columns", Value::Number(20.0)),
            prop("rows", Value::Number(3.0)),
        ],
        true,
    );
    let id = ui.only(WidgetKind::CellGrid);
    assert_eq!(ui.grid(id).state.viewport.size, (20, 4), "fixed, and one");
    assert!(ui.grid(id).input, "a listener makes it interactive");
    assert_eq!(events(&mut ui), [], "nothing at mount but its size");

    write(
        &mut ui,
        vec![
            put(0, "$ ls"),
            put(1, "a.txt  b.txt"),
            CellEdit::Cursor(Some(CellCursor::new(2, 2))),
            put(2, "$ "),
        ],
    );
    assert_eq!(rows(&ui)[..3], ["$ ls", "a.txt  b.txt", "$"]);
    assert!(matches!(
        ui.grid(id).state.viewport.cursor,
        Some(c) if (c.row, c.column) == (2, 2)
    ));

    ui.focus(id);
    ui.type_cells(id, "x");
    assert_eq!(
        events(&mut ui),
        [
            NodeEventKind::CellInput(CellInput::Focus(true)),
            NodeEventKind::CellInput(CellInput::Text("x".into())),
        ]
    );
    ui.press_key(W, Key::Enter, Modifiers::NONE);
    assert_eq!(
        events(&mut ui),
        [NodeEventKind::CellInput(CellInput::Key {
            key: Key::Enter,
            modifiers: Modifiers::NONE,
        })]
    );
}

#[test]
fn without_a_listener_the_grid_is_read_only() {
    let mut ui = client(vec![], false);
    let id = ui.only(WidgetKind::CellGrid);
    assert!(!ui.grid(id).input);
    ui.focus(id);
    ui.type_cells(id, "x");
    assert_eq!(events(&mut ui), []);
    // `mode` says otherwise.
    let ui = client(vec![prop("mode", Value::Text("interactive".into()))], false);
    let id = ui.only(WidgetKind::CellGrid);
    assert!(ui.grid(id).input);
}

#[test]
fn a_fitted_grid_reports_its_size_when_the_window_changes() {
    let mut ui = client(vec![], true);
    let id = ui.only(WidgetKind::CellGrid);
    let (columns, rows) = ui.grid(id).state.viewport.size;
    assert!(
        columns > 20 && rows > 5,
        "{columns}×{rows} fills the window"
    );
    events(&mut ui);
    ui.resize(W, 320.0, 240.0);
    settle(&mut ui);
    let (c, r) = ui.grid(id).state.viewport.size;
    assert!(c < columns && r < rows, "{c}×{r}");
    assert_eq!(
        events(&mut ui),
        [NodeEventKind::CellsResized {
            columns: c,
            rows: r - 1,
        }],
        "the screen's size: the viewport's rows less one"
    );
}
