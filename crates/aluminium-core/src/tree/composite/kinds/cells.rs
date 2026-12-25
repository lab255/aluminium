//! The cell grid's kind (W6-D, `WAVE6.md` §6): what an ops client gets
//! for `NodeKind::CellGrid`, written with `Op::UpdateCells`.

use crate::cells::{
    CellGridHandle, CellMouse, CopyKey, CursorBlink, Follow, GridMode, GridSize, History,
    MinimumContrast, OptionKey, TabKey, TerminalPalette,
};
use crate::protocol::{CellFrame, FontFamily, Key, Modifiers, Rgba, Shortcut};
use crate::runtime::shell_ops::{register_cell_grid, CellGridOps};
use crate::tree::composite::{CompositeSpec, PropDefault, PropSpec, PropType, Value};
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

/// The shortcut `text` names: modifiers and one key joined with `+`, as
/// `primary+shift+k` or `ctrl+F5`. A key is a character or a [`Key`]'s name;
/// `Plus` is the character `+`. `None` for anything else.
fn shortcut(text: &str) -> Option<Shortcut> {
    let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
    let name = parts.pop()?;
    let mut modifiers = Modifiers::NONE;
    for part in parts {
        modifiers |= match part.to_ascii_lowercase().as_str() {
            "primary" => Modifiers::PRIMARY,
            "shift" => Modifiers::SHIFT,
            "ctrl" | "control" => Modifiers::CONTROL,
            "alt" | "option" => Modifiers::ALT,
            "meta" | "cmd" | "command" => Modifiers::META,
            _ => return None,
        };
    }
    const NAMED: &[(&str, Key)] = &[
        ("plus", Key::Character('+')),
        ("enter", Key::Enter),
        ("tab", Key::Tab),
        ("space", Key::Space),
        ("escape", Key::Escape),
        ("backspace", Key::Backspace),
        ("delete", Key::Delete),
        ("arrowleft", Key::ArrowLeft),
        ("arrowright", Key::ArrowRight),
        ("arrowup", Key::ArrowUp),
        ("arrowdown", Key::ArrowDown),
        ("home", Key::Home),
        ("end", Key::End),
        ("pageup", Key::PageUp),
        ("pagedown", Key::PageDown),
        ("insert", Key::Insert),
    ];
    let lower = name.to_lowercase();
    let mut chars = lower.chars();
    let key = match (chars.next(), chars.as_str()) {
        (Some(c), "") => Key::Character(c),
        (Some('f'), n) if n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) => {
            Key::F(n.parse().ok()?)
        }
        _ => NAMED.iter().find(|(n, _)| *n == lower)?.1,
    };
    Some(Shortcut::new(key, modifiers))
}

/// The 16 colours of a palette, if there are 16 and each is one.
fn palette(codes: &[String]) -> Option<TerminalPalette> {
    let colors: Option<Vec<Rgba>> = codes
        .iter()
        .map(|code| crate::controls::color::parse(code))
        .collect();
    colors?.try_into().ok().map(TerminalPalette)
}

pub(crate) static CELL_GRID: CompositeSpec =
    CompositeSpec::new("CellGrid", "view::CellGrid", |c| {
        // Kept across renders: it holds the screen and its history.
        let handle = c.keep(CellGridHandle::new);
        register_cell_grid(c.id(), Rc::new(OpsGrid(handle.clone())));
        let mut grid = CellGrid::new(&handle);
        let mode = c.choice("mode");
        // Without a listener the grid is read-only, unless `mode` says. What
        // was there when it was shown counts whenever `mode` is `auto`.
        let listened = c.mounted_listening(
            crate::runtime::tree::EventMask::CELLS,
            mode == "auto",
            "listen before the grid is shown, or set `mode` to `interactive`",
        );
        let takes_keys = match mode.as_str() {
            "interactive" => true,
            "readOnly" => false,
            _ => listened,
        };
        if takes_keys {
            grid = grid.on_input(c.emitter_with(NodeEventKind::CellInput));
        }
        let mut grid = grid
            .on_resize(c.emitter_with(|size: crate::cells::GridDimensions| {
                NodeEventKind::CellsResized {
                    columns: size.columns,
                    rows: size.rows,
                }
            }))
            .on_clear(c.emitter(NodeEventKind::CellsCleared))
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
        grid = match mode.as_str() {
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
        let report = c.live("mouseReport", |v| v == Value::Bool(true));
        grid = grid.mouse(move || match report() {
            true => CellMouse::Report,
            false => CellMouse::Select,
        });
        if let Some(family) = c.opt_text("fontFamily") {
            grid = grid.font(FontFamily::named(&family));
        }
        if c.number("lineHeight") > 0.0 {
            grid = grid.line_height(c.number("lineHeight") as f32);
        }
        if let Some(palette) = palette(&c.texts("palette")) {
            grid = grid.palette(palette);
        }
        if c.number("minimumContrast") > 0.0 {
            grid = grid.minimum_contrast(MinimumContrast::AtLeast(c.number("minimumContrast")));
        }
        grid = grid.cursor_blink(match c.choice("cursorBlink").as_str() {
            "always" => CursorBlink::Always,
            "never" => CursorBlink::Never,
            _ => CursorBlink::Platform,
        });
        if let Some(separators) = c.opt_text("wordSeparators") {
            grid = grid.word_separators(separators);
        }
        if c.choice("copyKey") == "ctrlShiftOnly" {
            grid = grid.copy_key(CopyKey::CtrlShiftOnly);
        }
        let kept = c.texts("passThrough");
        grid = grid.pass_through(kept.iter().filter_map(|text| shortcut(text)));
        if let Some(menu) = c.client_menu() {
            grid = grid.context_menu(move || menu());
        } else if !c.flag("contextMenu") {
            grid = grid.no_context_menu();
        }
        if !c.flag("announce") {
            grid = grid.announce(crate::cells::Announce::Off);
        }
        grid.into()
    })
    .doc(
        "A terminal's grid of character cells with a history, written with \
         `Op::UpdateCells` (the app's emulator decides what goes in each cell). \
         Reports `CellInput` (what the user typed, pasted or did with the pointer), \
         `CellsResized` (how many whole cells fit) and `CellsCleared` (the user chose \
         Clear: empty your own screen and send a whole frame).",
    )
    .props(&[
        PropSpec::opt_text("label", "The accessible name."),
        PropSpec::choice(
            "mode",
            &["auto", "interactive", "readOnly"],
            "auto",
            "Whether the grid takes keys: `auto` does if the client listens for \
             `CellInput` when the grid is first shown, and `interactive` also for \
             a client that listens later.",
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
        )
        .live(),
        PropSpec::opt_text(
            "fontFamily",
            "A registered monospaced family; the platform's when unset.",
        ),
        PropSpec::number(
            "lineHeight",
            0.0,
            "Line height as a multiple of the font's own; 0 for that, so box drawing joins.",
        ),
        PropSpec::new(
            "palette",
            PropType::TextList,
            PropDefault::Null,
            "The 16 ANSI colours as `#RRGGBB`, instead of the theme's.",
        ),
        PropSpec::number(
            "minimumContrast",
            0.0,
            "The contrast each foreground is moved to on its background (4.5, say); 0 shows \
             colours as sent.",
        ),
        PropSpec::choice(
            "cursorBlink",
            &["platform", "always", "never"],
            "platform",
            "Whether the cursor blinks: `platform` is steady under reduced motion.",
        ),
        PropSpec::opt_text(
            "wordSeparators",
            "The characters that end a word for a double click.",
        ),
        PropSpec::choice(
            "copyKey",
            &["ctrlCWithSelection", "ctrlShiftOnly"],
            "ctrlCWithSelection",
            "Who gets Ctrl-C on Windows and Linux while there is a selection.",
        ),
        PropSpec::new(
            "passThrough",
            PropType::TextList,
            PropDefault::Null,
            "Shortcuts the window keeps while the grid has focus, as `primary+shift+k`.",
        ),
        PropSpec::flag(
            "contextMenu",
            true,
            "Copy, Paste, Select All and Clear on a context click. A menu of the client's \
             own (`Op::SetContextMenu`) replaces it.",
        ),
        PropSpec::flag("announce", true, "Read new output to screen readers."),
    ])
    .events(&["CellInput", "CellsResized", "CellsCleared"])
    .takes_context_menu();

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_is_modifiers_and_one_key() {
        let is = |text, key, modifiers| {
            assert_eq!(
                shortcut(text),
                Some(Shortcut::new(key, modifiers)),
                "{text}"
            )
        };
        is("primary+K", Key::Character('k'), Modifiers::PRIMARY);
        is(
            "ctrl+shift+F5",
            Key::F(5),
            Modifiers::CONTROL | Modifiers::SHIFT,
        );
        is("f", Key::Character('f'), Modifiers::NONE);
        is("alt+Plus", Key::Character('+'), Modifiers::ALT);
        is("meta+ArrowLeft", Key::ArrowLeft, Modifiers::META);
        for none in ["", "ctrl+", "hyper+k", "ctrl+F25", "ctrl+nope"] {
            assert_eq!(shortcut(none), None, "{none:?}");
        }
    }

    #[test]
    fn a_palette_is_16_colours() {
        let codes = vec!["#112233".to_string(); 16];
        assert_eq!(
            palette(&codes),
            Some(TerminalPalette([Rgba::rgb(0x11, 0x22, 0x33); 16]))
        );
        assert_eq!(palette(&codes[1..]), None);
        assert_eq!(palette(&[]), None);
    }
}
