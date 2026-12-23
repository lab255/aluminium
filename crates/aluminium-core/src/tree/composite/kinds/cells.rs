//! The cell grid's kind (W6-D, `WAVE6.md` §6): what an ops client gets
//! for `NodeKind::CellGrid`, written with `Op::UpdateCells`.

use crate::cells::{CellGridHandle, Follow, GridMode, GridSize, History, OptionKey, TabKey};
use crate::protocol::CellFrame;
use crate::runtime::shell_ops::{register_cell_grid, CellGridOps};
use crate::tree::composite::{CompositeSpec, PropSpec};
use crate::tree::{NodeEventKind, OpError};
use crate::view::CellGrid;
use std::rc::Rc;

/// `Op::UpdateCells` for a grid of this kind: the frame's edits, in order,
/// in one update of the handle's screen.
struct OpsGrid(CellGridHandle);

impl CellGridOps for OpsGrid {
    fn update(&self, frame: CellFrame) -> Result<(), OpError> {
        self.0.update(|f| {
            for edit in frame.edits {
                f.apply(edit);
            }
        });
        Ok(())
    }
}

pub(crate) static CELL_GRID: CompositeSpec =
    CompositeSpec::new("CellGrid", "view::CellGrid", |c| {
        // Kept across renders: it holds the screen and its history.
        let handle = c.keep(CellGridHandle::new);
        register_cell_grid(c.id(), Rc::new(OpsGrid(handle.clone())));
        let mut grid = CellGrid::new(&handle);
        // Without a listener the grid is read-only, unless `mode` says.
        if c.listens(crate::runtime::tree::EventMask::CELLS) {
            grid = grid.on_input(c.emitter_with(NodeEventKind::CellInput));
        }
        let mut grid = grid
            .on_resize(c.emitter_with(|size: crate::cells::GridDimensions| {
                NodeEventKind::CellsResized {
                    columns: size.columns,
                    rows: size.rows,
                }
            }))
            .history(match c.number("history") {
                n if n > 0.0 => History::Lines(n as usize),
                _ => History::None,
            })
            .scroll_on_input(c.flag("scrollOnInput"))
            .copy_on_select(c.flag("copyOnSelect"))
            .selectable(c.flag("selectable"));
        if let Some(label) = c.opt_text("label") {
            grid = grid.label(label);
        }
        grid = match c.choice("mode").as_str() {
            "interactive" => grid.mode(GridMode::Interactive),
            "readOnly" => grid.mode(GridMode::ReadOnly),
            _ => grid,
        };
        grid = grid.follow(match c.choice("follow").as_str() {
            "always" => Follow::Always,
            "never" => Follow::Never,
            _ => Follow::WhenAtEnd,
        });
        let (columns, rows) = (c.number("columns"), c.number("rows"));
        if columns >= 1.0 && rows >= 1.0 {
            grid = grid.size(GridSize::Fixed {
                columns: columns.min(u16::MAX as f64) as u16,
                rows: rows.min(u16::MAX as f64) as u16,
            });
        }
        if c.number("fontSize") > 0.0 {
            grid = grid.font_size(c.number("fontSize") as f32);
        }
        if c.flag("tabMovesFocus") {
            grid = grid.tab_key(TabKey::MovesFocus);
        }
        if c.flag("optionAsMeta") {
            grid = grid.option_key(OptionKey::Meta);
        }
        if c.flag("mouseReport") {
            grid = grid.mouse(crate::cells::CellMouse::Report);
        }
        if !c.flag("announce") {
            grid = grid.announce(crate::cells::Announce::Off);
        }
        grid.into()
    })
    .doc(
        "A terminal's grid of character cells with a history, written with \
         `Op::UpdateCells` (the app's emulator decides what goes in each cell). \
         Reports `CellInput` (what the user typed, pasted or did with the pointer) \
         and `CellsResized` (how many whole cells fit).",
    )
    .props(&[
        PropSpec::opt_text("label", "The accessible name."),
        PropSpec::choice(
            "mode",
            &["auto", "interactive", "readOnly"],
            "auto",
            "Whether the grid takes keys: `auto` does when the client listens for \
             `CellInput`.",
        ),
        PropSpec::number(
            "columns",
            0.0,
            "With `rows`, a fixed size in cells; 0 fits the cells to the frame.",
        ),
        PropSpec::number("rows", 0.0, "See `columns`."),
        PropSpec::number("history", 10_000.0, "Lines the history keeps (0 for none)."),
        PropSpec::choice(
            "follow",
            &["whenAtEnd", "always", "never"],
            "whenAtEnd",
            "Where the view goes when output arrives while scrolled up.",
        ),
        PropSpec::flag(
            "scrollOnInput",
            true,
            "Typing while scrolled up returns to the end.",
        ),
        PropSpec::number("fontSize", 0.0, "Text size in points; 0 for the body size."),
        PropSpec::flag("selectable", true, "The user can select text."),
        PropSpec::flag("copyOnSelect", false, "Copy what is selected as it is."),
        PropSpec::flag(
            "tabMovesFocus",
            false,
            "Tab moves the focus instead of going to the program.",
        ),
        PropSpec::flag("optionAsMeta", false, "Option on macOS is Meta."),
        PropSpec::flag(
            "mouseReport",
            false,
            "Report the pointer as `CellInput` instead of selecting (Shift-drag still selects).",
        ),
        PropSpec::flag("announce", true, "Read new output to screen readers."),
    ])
    .events(&["CellInput", "CellsResized"]);

/// Give a new `NodeKind::CellGrid` node its handle and register its
/// writer, before it first renders.
pub(crate) fn prepare(
    rc: &Rc<std::cell::RefCell<crate::runtime::CoreInner>>,
    state: &crate::tree::composite::build::CompositeState,
) {
    let handle = CellGridHandle::new();
    state.kept.borrow_mut().insert(
        std::any::TypeId::of::<CellGridHandle>(),
        Rc::new(handle.clone()),
    );
    let replaced = rc
        .borrow_mut()
        .shell_ops
        .cell_grids
        .insert(state.id, Rc::new(OpsGrid(handle)));
    drop(replaced);
}
