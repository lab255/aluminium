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

/// Clear in the standard menu empties the core's screen, which a client
/// with an emulator of its own would otherwise not learn of. Its partial
/// frame is on its way while the user picks Clear: after the whole frame it
/// sends when it hears `CellsCleared`, both screens are the same.
#[test]
fn a_clear_is_told_and_a_whole_frame_brings_both_screens_together() {
    let mut ui = client(
        vec![
            prop("columns", Value::Number(10.0)),
            prop("rows", Value::Number(3.0)),
        ],
        true,
    );
    let id = ui.only(WidgetKind::CellGrid);
    let mut mine = vec!["one", "two", "three"];
    let whole = |screen: &[&str]| {
        let mut edits = vec![CellEdit::ClearAll, CellEdit::ClearHistory];
        edits.extend(screen.iter().enumerate().map(|(i, t)| put(i as u16, t)));
        edits
    };
    write(&mut ui, whole(&mine));
    assert_eq!(rows(&ui)[..3], mine);
    events(&mut ui);

    // What changed on its screen, sent before it hears of the click.
    mine[1] = "TWO";
    assert!(ui.request_context_menu(id, 4.0, 4.0));
    ui.choose_context_menu_item(&["Clear"]).unwrap();
    write(&mut ui, vec![put(1, "TWO")]);
    assert_eq!(rows(&ui)[..3], ["", "TWO", ""], "the rest was cleared");

    assert_eq!(events(&mut ui), [NodeEventKind::CellsCleared]);
    mine = vec!["", "", "$"];
    write(&mut ui, whole(&mine));
    assert_eq!(rows(&ui)[..3], mine);
    assert_eq!(events(&mut ui), [], "a client's own clear is no news");
}

/// Each setting of a Rust grid that shows in what the platform gets, from
/// the client's props.
#[test]
fn a_clients_settings_reach_the_grid() {
    let text = |s: &str| Value::Text(s.into());
    let list = |items: Vec<String>| Value::List(items.into_iter().map(Value::Text).collect());
    let grid = |props: Vec<Op>| {
        let ui = client(props, true);
        let id = ui.only(WidgetKind::CellGrid);
        (ui, id)
    };
    let line_of = |ui: &HeadlessUi, id| ui.grid(id).metrics.as_ref().unwrap().height;

    // The line's height.
    let (ui, id) = grid(vec![]);
    let natural = line_of(&ui, id);
    let (ui, id) = grid(vec![prop("lineHeight", Value::Number(2.0))]);
    assert!(line_of(&ui, id) > natural * 1.5);

    // Its colours: the palette's red, and moved to be read.
    let foreground = |ui: &mut HeadlessUi, id, color: CellColor| {
        let edit = CellEdit::Put {
            row: 0,
            column: 0,
            text: "x".into(),
            style: CellStyle::new().foreground(color),
        };
        write(ui, vec![edit]);
        let seen = ui.grid(id).snapshot();
        let paint = seen.paints[0][0];
        let (_, paint) = seen.paint_table.iter().find(|(i, _)| *i == paint).unwrap();
        paint.foreground
    };
    let mut colours = vec!["#000000".to_string(); 16];
    colours[1] = "#010203".into();
    let (mut ui, id) = grid(vec![prop("palette", list(colours))]);
    let red = foreground(&mut ui, id, Ansi::Red.into());
    assert_eq!(red, ColorValue::Rgba(Rgba::rgb(1, 2, 3)));
    let pale = Rgba::rgb(250, 250, 250);
    for (least, same) in [(0.0, true), (4.5, false)] {
        let (mut ui, id) = grid(vec![prop("minimumContrast", Value::Number(least))]);
        let shown = foreground(&mut ui, id, pale.into());
        assert_eq!(shown == ColorValue::Rgba(pale), same, "{least}");
    }

    // The keys the window keeps. (One without Control, which means Command
    // to a test backend that is a Mac on another host.)
    let k = (Key::F(5), Modifiers::NONE);
    for (kept, heard) in [(vec![], 1), (vec!["f5".to_string()], 0)] {
        let (mut ui, id) = grid(vec![prop("passThrough", list(kept.clone()))]);
        ui.focus(id);
        events(&mut ui);
        ui.press_key(W, k.0, k.1);
        assert_eq!(events(&mut ui).len(), heard, "{kept:?}");
    }

    // Its menu: the standard one, none, or the client's.
    let (mut ui, id) = grid(vec![]);
    assert!(ui.request_context_menu(id, 4.0, 4.0));
    let (mut ui, id) = grid(vec![prop("contextMenu", Value::Bool(false))]);
    assert!(!ui.request_context_menu(id, 4.0, 4.0));
    let menu = [
        Op::SetCommands {
            commands: vec![CommandSpec::new("stop", "Stop", CallbackId(5))],
            groups: vec![],
            standard: StandardCommandsSpec::default(),
        },
        Op::SetContextMenu {
            id: GRID,
            entries: vec![MenuEntrySpec::Command("stop".into())],
        },
    ];
    ui.core().apply_ops(&menu).unwrap();
    ui.flush();
    assert!(ui.request_context_menu(id, 4.0, 4.0));
    assert!(ui.context_menu_item(&["Stop"]).is_some());
    assert!(ui.context_menu_item(&["Copy"]).is_none());

    // The pointer goes to the program once the client says so, without a
    // new widget.
    let (mut ui, id) = grid(vec![prop("cursorBlink", text("never"))]);
    ui.core()
        .apply_ops(&[prop("mouseReport", Value::Bool(true))])
        .unwrap();
    ui.flush();
    assert_eq!(ui.only(WidgetKind::CellGrid), id);
}
