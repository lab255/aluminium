//! Cell grids on GTK (W6-H, WAVE6.md §6.5, §6.7, §6.8, §6.9, §9.7).
//!
//! Input is real wherever the display allows it: key presses and the wheel
//! are XTEST events the X server delivers to the window, so each press
//! takes the window's key controller, the grid's `GtkIMMulticontext` and
//! the core's key table; the pointer drags the scroll bar and selects. The
//! touchpad's kinetic scroll is GTK's own deceleration, started through the
//! scrolled window's scroll controller as a touchpad's events start it.
//! Accessibility is read over AT-SPI, as Orca reads it. Where a key test
//! needs an input method the display does not have (a dead key, AltGr, a
//! Japanese input method), the driver's input method runs a script that
//! acts as one would (`script_cells_input_method`); everything around it is
//! GTK's.
//!
//! Each test that drives input first proves the input reached the grid
//! (an event recorded, or the adjustment moved), so a path that silently
//! goes nowhere fails rather than passing on nothing.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use aluminium_core::cells::CellWidth;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::CursorShape;
use aluminium_core::{Event, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::{CellsAtspiClient, GtkTestDriver};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;

use crate::harness::Case;

#[allow(dead_code)]
pub const CASES: &[Case] = &[
    (
        "cell_grid_keys_plain_typing_is_text_and_return_is_the_programs",
        keys_plain_typing_is_text_and_return_is_the_programs,
    ),
    (
        "cell_grid_keys_altgr_text_is_the_layouts",
        keys_altgr_text_is_the_layouts,
    ),
    (
        "cell_grid_keys_a_dead_key_and_its_letter_are_one_text",
        keys_a_dead_key_and_its_letter_are_one_text,
    ),
    (
        "cell_grid_keys_unicode_entry_of_gtks_own_input_method_is_one_text",
        keys_unicode_entry_of_gtks_own_input_method_is_one_text,
    ),
    (
        "cell_grid_keys_a_japanese_commit_with_return_is_one_text_and_no_return",
        keys_a_japanese_commit_with_return_is_one_text_and_no_return,
    ),
    (
        "cell_grid_keys_escape_that_cancels_a_composition_reaches_no_one",
        keys_escape_that_cancels_a_composition_reaches_no_one,
    ),
    (
        "cell_grid_keys_a_composition_when_the_focus_leaves_is_dropped",
        keys_a_composition_when_the_focus_leaves_is_dropped,
    ),
    (
        "cell_grid_keys_a_press_the_input_method_takes_reaches_no_one",
        keys_a_press_the_input_method_takes_reaches_no_one,
    ),
    (
        "cell_grid_keys_ctrl_shift_keys_are_the_grids_and_ctrl_letters_the_programs",
        keys_ctrl_shift_keys_are_the_grids_and_ctrl_letters_the_programs,
    ),
    (
        "cell_grid_keys_a_read_only_grid_skips_the_input_method",
        keys_a_read_only_grid_skips_the_input_method,
    ),
    (
        "cell_grid_a_click_focuses_the_grid_and_reports_the_focus",
        a_click_focuses_the_grid_and_reports_the_focus,
    ),
    (
        "cell_grid_its_context_menu_gives_the_focus_back_to_the_grid",
        its_context_menu_gives_the_focus_back_to_the_grid,
    ),
    (
        "cell_grid_a11y_is_a_terminal_whose_text_caret_and_selection_agree_with_cell_text",
        a11y_is_a_terminal_whose_text_caret_and_selection_agree_with_cell_text,
    ),
    (
        "cell_grid_a11y_sequence_answers_quickly_while_a_writer_holds_the_lock",
        a11y_sequence_answers_quickly_while_a_writer_holds_the_lock,
    ),
    (
        "cell_grid_a11y_of_a_full_history_answers_quickly_while_a_writer_holds_the_lock",
        a11y_of_a_full_history_answers_quickly_while_a_writer_holds_the_lock,
    ),
    (
        "cell_grid_a11y_a_soft_wrap_has_no_line_break_anywhere_in_the_text",
        a11y_a_soft_wrap_has_no_line_break_anywhere_in_the_text,
    ),
    (
        "cell_grid_announcements_of_output_reach_atspi",
        announcements_of_output_reach_atspi,
    ),
    (
        "cell_grid_the_wheel_scrolls_the_history_and_the_core_hears_it",
        the_wheel_scrolls_the_history_and_the_core_hears_it,
    ),
    (
        "cell_grid_a_kinetic_touchpad_scroll_reaches_the_core_as_it_decelerates",
        a_kinetic_touchpad_scroll_reaches_the_core_as_it_decelerates,
    ),
    (
        "cell_grid_dragging_the_scroll_bar_reaches_the_core",
        dragging_the_scroll_bar_reaches_the_core,
    ),
    (
        "cell_grid_an_atspi_client_scrolling_the_bar_reaches_the_core",
        an_atspi_client_scrolling_the_bar_reaches_the_core,
    ),
    (
        "cell_grid_appliance_scroll_history_of_300_lines",
        appliance_scroll_history_of_300_lines,
    ),
    (
        "cell_grid_keeps_every_column_with_overlay_scrolling_off",
        keeps_every_column_with_overlay_scrolling_off,
    ),
    (
        "cell_grid_every_presented_row_shows_its_line_while_the_window_moves_and_scrolls",
        every_presented_row_shows_its_line_while_the_window_moves_and_scrolls,
    ),
    (
        "cell_grid_box_drawn_lines_join_without_gaps",
        box_drawn_lines_join_without_gaps,
    ),
    (
        "cell_grid_blank_cells_keep_the_glyphs_after_them_in_their_columns",
        blank_cells_keep_the_glyphs_after_them_in_their_columns,
    ),
    (
        "cell_grid_clusters_stay_in_their_cells_and_move_nothing_after_them",
        clusters_stay_in_their_cells_and_move_nothing_after_them,
    ),
    (
        "cell_grid_appliance_rows_file_clusters_stay_in_their_cells",
        appliance_rows_file_clusters_stay_in_their_cells,
    ),
    (
        "cell_grid_a_wide_emoji_stays_in_its_cells_at_every_size",
        a_wide_emoji_stays_in_its_cells_at_every_size,
    ),
    (
        "cell_grid_an_interactive_grid_blinks_a_block_and_a_read_only_one_shows_none",
        an_interactive_grid_blinks_a_block_and_a_read_only_one_shows_none,
    ),
    (
        "cell_grid_frame_times_of_a_full_redraw_are_reported",
        frame_times_of_a_full_redraw_are_reported,
    ),
    (
        "cell_grid_a_fast_writer_shows_its_frame_number_often",
        a_fast_writer_shows_its_frame_number_often,
    ),
    (
        "cell_grid_memory_soak_of_full_redraw",
        memory_soak_of_full_redraw,
    ),
];

/// The cases that draw, for the HiDPI binary (`GDK_SCALE=2`), where the
/// surface really renders at 2×.
#[allow(dead_code)]
pub const HIDPI_CASES: &[Case] = &[
    (
        "cell_grid_box_drawn_lines_join_without_gaps",
        box_drawn_lines_join_without_gaps,
    ),
    (
        "cell_grid_clusters_stay_in_their_cells_and_move_nothing_after_them",
        clusters_stay_in_their_cells_and_move_nothing_after_them,
    ),
    (
        "cell_grid_appliance_rows_file_clusters_stay_in_their_cells",
        appliance_rows_file_clusters_stay_in_their_cells,
    ),
    (
        "cell_grid_a_wide_emoji_stays_in_its_cells_at_every_size",
        a_wide_emoji_stays_in_its_cells_at_every_size,
    ),
];

const W: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);

// ---------------------------------------------------------------------------
// Helpers

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    driver
}

fn only(driver: &GtkTestDriver, kind: WidgetKind) -> WidgetId {
    let found: Vec<WidgetId> = driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == kind)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(found.len(), 1, "one {kind:?}: {found:?}");
    found[0]
}

fn pump_until(
    driver: &mut GtkTestDriver,
    max: Duration,
    mut done: impl FnMut(&mut GtkTestDriver) -> bool,
) -> bool {
    let start = Instant::now();
    loop {
        if done(driver) {
            return true;
        }
        if start.elapsed() > max {
            return false;
        }
        driver.pump(Duration::from_millis(20));
    }
}

/// What the program heard and what reached the window.
#[derive(Clone, Default)]
struct Heard {
    program: Rc<RefCell<Vec<String>>>,
    window: Rc<RefCell<String>>,
}

impl Heard {
    fn program(&self) -> Vec<String> {
        std::mem::take(&mut *self.program.borrow_mut())
    }

    fn window(&self) -> String {
        std::mem::take(&mut *self.window.borrow_mut())
    }
}

/// A 40 × 6 console whose program logs its input into `heard`, a text
/// input to move the focus to, and buttons that log into `heard.window`:
/// Cancel (C), OK, the default (O), and Special with Ctrl-Shift-V (V).
fn console_app(heard: &Heard, grid: impl Fn(CellGrid) -> CellGrid + 'static) -> App {
    let heard = heard.clone();
    App::new().window(
        Window::new("Console", move || {
            let handle = CellGridHandle::new();
            handle.update(|f| {
                f.put(0, 0, "$ ", CellStyle::new());
                f.cursor(Some(CellCursor::new(0, 2)));
            });
            let program = heard.program.clone();
            let pressed = |c: char| {
                let window = heard.window.clone();
                move || window.borrow_mut().push(c)
            };
            Column::new()
                .padding(16.0)
                .gap(8.0)
                .child(
                    grid(
                        CellGrid::new(&handle)
                            .label("console")
                            .size(GridSize::Fixed {
                                columns: 40,
                                rows: 6,
                            })
                            .history(History::Lines(100)),
                    )
                    .on_input(move |input| {
                        let entry = match input {
                            CellInput::Text(t) => format!("text:{t}"),
                            CellInput::Paste(t) => format!("paste:{t}"),
                            CellInput::Key { key, modifiers } if modifiers.is_empty() => {
                                format!("{key:?}")
                            }
                            CellInput::Key { key, modifiers } => format!("{modifiers:?}+{key:?}"),
                            CellInput::Focus(on) => format!("focus:{on}"),
                            _ => return,
                        };
                        program.borrow_mut().push(entry);
                    }),
                )
                .child(TextInput::new().placeholder("other"))
                .child(
                    Row::new()
                        .gap(8.0)
                        .child(
                            Button::new("Cancel")
                                .role(ButtonRole::Cancel)
                                .on_click(pressed('C')),
                        )
                        .child(
                            Button::new("OK")
                                .role(ButtonRole::Default)
                                .on_click(pressed('O')),
                        )
                        .child(
                            Button::new("Special")
                                .shortcut(Shortcut::new(
                                    Key::Character('v'),
                                    Modifiers::PRIMARY | Modifiers::SHIFT,
                                ))
                                .on_click(pressed('V')),
                        ),
                )
                .into()
        })
        .size(420.0, 320.0),
    )
}

/// The console, focused, recording the events it sends; the program's
/// focus report is checked and dropped.
fn focused_console(
    heard: &Heard,
    grid: impl Fn(CellGrid) -> CellGrid + 'static,
) -> (GtkTestDriver, WidgetId) {
    let mut driver = boot(console_app(heard, grid));
    let id = only(&driver, WidgetKind::CellGrid);
    driver.perform(id, NativeAction::Focus);
    driver.pump(SETTLE);
    assert!(driver.cells_focused(id).unwrap(), "the grid has the focus");
    driver.record_cells_events(id).unwrap();
    assert_eq!(heard.program(), ["focus:true"]);
    (driver, id)
}

fn press(driver: &mut GtkTestDriver, key: Key, modifiers: Modifiers) {
    driver.key_press(W, key, modifiers);
    driver.pump(SETTLE);
}

/// The events the grid sent since the last call, as short strings.
fn sent(driver: &mut GtkTestDriver, id: WidgetId) -> Vec<String> {
    driver
        .take_cells_events(id)
        .unwrap()
        .into_iter()
        .map(|event| match event {
            Event::CellText { text, .. } => format!("text {text:?}"),
            Event::CellComposition { text, caret, .. } => format!("compose {text:?} {caret}"),
            Event::KeyDown { key, modifiers, .. } if modifiers.is_empty() => {
                format!("key {key:?}")
            }
            Event::KeyDown { key, modifiers, .. } => format!("key {modifiers:?}+{key:?}"),
            Event::CellScrolled { .. } => "scrolled".to_string(),
            other => format!("{other:?}"),
        })
        .collect()
}

/// A console of 40 columns with a history of 10,000 lines; the sender is
/// for a writer thread.
fn writer_app(
    rows: u16,
    sender: Rc<RefCell<Option<CellGridSender>>>,
    handle_out: Rc<RefCell<Option<CellGridHandle>>>,
) -> App {
    App::new().window(
        Window::new("Writer", move || {
            let handle = CellGridHandle::new();
            *sender.borrow_mut() = Some(handle.sender());
            *handle_out.borrow_mut() = Some(handle.clone());
            Column::new()
                .padding(8.0)
                .child(
                    CellGrid::new(&handle)
                        .label("output")
                        .size(GridSize::Fixed { columns: 40, rows })
                        .history(History::Lines(10_000))
                        .on_input(|_| {}),
                )
                .into()
        })
        .size(420.0, (f32::from(rows) * 20.0 + 60.0).max(320.0)),
    )
}

struct Writer {
    driver: GtkTestDriver,
    id: WidgetId,
    sender: CellGridSender,
    handle: CellGridHandle,
}

fn writer(rows: u16) -> Writer {
    let sender = Rc::new(RefCell::new(None));
    let handle = Rc::new(RefCell::new(None));
    let driver = boot(writer_app(rows, sender.clone(), handle.clone()));
    let id = only(&driver, WidgetKind::CellGrid);
    let sender = sender.borrow().clone().expect("the grid's sender");
    let handle = handle.borrow().clone().expect("the grid's handle");
    Writer {
        driver,
        id,
        sender,
        handle,
    }
}

/// Write lines `L0`, `L1`, ... from line `from` on: the screen's rows
/// first, then one new line a step, scrolling the oldest into the history,
/// so line `n` always holds `Ln`.
fn write_lines(f: &mut GridFrame<'_>, from: &mut u64, count: u64) {
    let rows = f.size().rows;
    for _ in 0..count {
        let row = if *from < u64::from(rows) {
            *from as u16
        } else {
            f.scroll(0..rows, 1);
            rows - 1
        };
        f.clear(row, 0..f.size().columns);
        f.put(row, 0, &format!("L{from}"), CellStyle::new());
        f.cursor(Some(CellCursor::new(row, 0)));
        *from += 1;
    }
}

/// Every row of the last frame drawn shows its line, `Ln` on line `n`;
/// returns the frame's first row's line.
fn last_frame_shows_its_lines(driver: &mut GtkTestDriver, id: WidgetId) -> u64 {
    let frames = driver.presented(id).unwrap();
    let last = frames.last().expect("a frame drawn");
    assert!(!last.rows.is_empty(), "rows drawn");
    for row in &last.rows {
        assert_eq!(
            row.title.trim_end(),
            format!("L{}", row.index),
            "{:?}",
            last.rows
        );
    }
    u64::from(last.rows[0].index)
}

// ---------------------------------------------------------------------------
// Keys (§6.4, §6.9)

/// Real key presses: letters come back from the input method's `commit`
/// (step 1, one `CellText` each), Return, Escape and an arrow are not taken
/// by it, so they go on to the core, which gives them to the program
/// (step 7); the default and cancel buttons do not fire.
fn keys_plain_typing_is_text_and_return_is_the_programs() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    press(&mut driver, Key::Character('l'), Modifiers::NONE);
    // The press reached the grid before anything else is asserted.
    assert_eq!(
        sent(&mut driver, id),
        ["text \"l\""],
        "a press reached the grid"
    );
    press(&mut driver, Key::Character('s'), Modifiers::SHIFT);
    press(&mut driver, Key::Enter, Modifiers::NONE);
    press(&mut driver, Key::Escape, Modifiers::NONE);
    press(&mut driver, Key::ArrowUp, Modifiers::NONE);
    press(&mut driver, Key::Tab, Modifiers::NONE);
    assert_eq!(
        sent(&mut driver, id),
        [
            "text \"S\"",
            "key Enter",
            "key Escape",
            "key ArrowUp",
            "key Tab"
        ]
    );
    assert_eq!(
        heard.program(),
        ["text:l", "text:S", "Enter", "Escape", "ArrowUp", "Tab"]
    );
    assert_eq!(heard.window(), "", "neither OK nor Cancel fired");
    assert!(driver.cells_focused(id).unwrap(), "Tab is the program's");
}

/// AltGr: the layout gives Alt-2 the text ™ (here a script plays the
/// layout); it is step 1's, text only, and the program hears no key.
fn keys_altgr_text_is_the_layouts() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    driver
        .script_cells_input_method(
            id,
            Some(Box::new(|im, key, state| {
                if key == gdk::Key::_2 && state.contains(gdk::ModifierType::ALT_MASK) {
                    im.commit("\u{2122}");
                    return true;
                }
                false
            })),
        )
        .unwrap();
    press(&mut driver, Key::Character('2'), Modifiers::ALT);
    assert_eq!(sent(&mut driver, id), ["text \"™\""]);
    assert_eq!(heard.program(), ["text:™"]);
    assert_eq!(heard.window(), "");
}

/// A dead-key layout: the apostrophe marks ´, then e commits é. One
/// `CellText`, the composition before it and its end after it; the program
/// hears é once and no key.
fn keys_a_dead_key_and_its_letter_are_one_text() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    driver
        .script_cells_input_method(
            id,
            Some(Box::new(|im, key, _| {
                match (key, im.marked()) {
                    (gdk::Key::apostrophe, false) => im.mark("\u{b4}"),
                    (gdk::Key::e, true) => im.commit("\u{e9}"),
                    _ => return false,
                }
                true
            })),
        )
        .unwrap();
    press(&mut driver, Key::Character('\''), Modifiers::NONE);
    assert_eq!(
        driver.cells_marked_text(id).unwrap().as_deref(),
        Some("\u{b4}")
    );
    press(&mut driver, Key::Character('e'), Modifiers::NONE);
    assert_eq!(
        sent(&mut driver, id),
        ["compose \"´\" 1", "text \"é\"", "compose \"\" 0"]
    );
    assert_eq!(heard.program(), ["text:é"]);
    assert_eq!(heard.window(), "");
    assert_eq!(driver.cells_marked_text(id).unwrap(), None);
}

/// GTK's own input method (`GtkIMContextSimple`, no script): Ctrl-Shift-U,
/// e, 9, Space types é. The Control press goes to the input method (step 1
/// takes Control combinations the layout gives text for), which composes;
/// the commit is one `CellText`, then the end of the composition; the
/// program hears é and no key, and the window's Ctrl-Shift-V button is
/// untouched.
fn keys_unicode_entry_of_gtks_own_input_method_is_one_text() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    press(
        &mut driver,
        Key::Character('u'),
        Modifiers::CONTROL | Modifiers::SHIFT,
    );
    assert!(
        driver.cells_marked_text(id).unwrap().is_some(),
        "the input method composes: {:?}",
        sent(&mut driver, id)
    );
    press(&mut driver, Key::Character('e'), Modifiers::NONE);
    press(&mut driver, Key::Character('9'), Modifiers::NONE);
    press(&mut driver, Key::Space, Modifiers::NONE);
    let events = sent(&mut driver, id);
    let tail: Vec<&str> = events
        .iter()
        .rev()
        .take(2)
        .rev()
        .map(String::as_str)
        .collect();
    assert_eq!(tail, ["text \"é\"", "compose \"\" 0"], "{events:?}");
    assert!(
        events[..events.len() - 2]
            .iter()
            .all(|e| e.starts_with("compose ")),
        "only the composition before the commit: {events:?}"
    );
    assert_eq!(heard.program(), ["text:é"]);
    assert_eq!(heard.window(), "");
}

/// A Japanese input method: k marks k, a marks か; Return accepts it. The
/// program hears か once and no Return, and the default button does not
/// fire. Then Return with nothing marked is the program's.
fn keys_a_japanese_commit_with_return_is_one_text_and_no_return() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    driver
        .script_cells_input_method(
            id,
            Some(Box::new(|im, key, _| {
                match key {
                    gdk::Key::k => im.mark("k"),
                    gdk::Key::a => im.mark("\u{304b}"),
                    gdk::Key::Return if im.marked() => im.commit("\u{304b}"),
                    _ => return false,
                }
                true
            })),
        )
        .unwrap();
    press(&mut driver, Key::Character('k'), Modifiers::NONE);
    press(&mut driver, Key::Character('a'), Modifiers::NONE);
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(
        sent(&mut driver, id),
        [
            "compose \"k\" 1",
            "compose \"か\" 1",
            "text \"か\"",
            "compose \"\" 0"
        ]
    );
    assert_eq!(heard.program(), ["text:か"]);
    assert_eq!(heard.window(), "", "the default button did not fire");
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(sent(&mut driver, id), ["key Enter"]);
    assert_eq!(heard.program(), ["Enter"]);
    assert_eq!(heard.window(), "");
}

/// Escape that cancels a composition: one empty `CellComposition`; the
/// program does not get the Escape and the cancel button does not fire.
fn keys_escape_that_cancels_a_composition_reaches_no_one() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    driver
        .script_cells_input_method(
            id,
            Some(Box::new(|im, key, _| {
                match key {
                    gdk::Key::k => im.mark("k"),
                    gdk::Key::Escape if im.marked() => im.mark(""),
                    _ => return false,
                }
                true
            })),
        )
        .unwrap();
    press(&mut driver, Key::Character('k'), Modifiers::NONE);
    press(&mut driver, Key::Escape, Modifiers::NONE);
    assert_eq!(sent(&mut driver, id), ["compose \"k\" 1", "compose \"\" 0"]);
    assert_eq!(heard.program(), Vec::<String>::new());
    assert_eq!(heard.window(), "", "the cancel button did not fire");
    assert_eq!(driver.cells_marked_text(id).unwrap(), None);
}

/// The focus leaves during a composition: the input method is reset, the
/// marked text dropped with one empty `CellComposition`, and nothing is
/// committed to the program.
fn keys_a_composition_when_the_focus_leaves_is_dropped() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    driver
        .script_cells_input_method(
            id,
            Some(Box::new(|im, key, _| {
                if key == gdk::Key::k {
                    im.mark("k");
                    return true;
                }
                false
            })),
        )
        .unwrap();
    press(&mut driver, Key::Character('k'), Modifiers::NONE);
    assert_eq!(sent(&mut driver, id), ["compose \"k\" 1"]);
    let resets = driver.cells_input_method_resets(id).unwrap();
    let other = only(&driver, WidgetKind::TextInput);
    driver.perform(other, NativeAction::Focus);
    driver.pump(SETTLE);
    assert!(!driver.cells_focused(id).unwrap());
    assert_eq!(sent(&mut driver, id), ["compose \"\" 0"]);
    assert_eq!(heard.program(), ["focus:false"], "nothing committed");
    assert!(
        driver.cells_input_method_resets(id).unwrap() > resets,
        "the input method was reset"
    );
    assert_eq!(driver.cells_marked_text(id).unwrap(), None);
    assert_eq!(heard.window(), "");
}

/// A press the input method takes without any text or composition (an
/// input method's own shortcut, here Return): it ends at step 1. Nothing
/// goes to the core, the program, or the window's default button. The same
/// press, not taken, is the program's.
fn keys_a_press_the_input_method_takes_reaches_no_one() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    driver
        .script_cells_input_method(id, Some(Box::new(|_, key, _| key == gdk::Key::Return)))
        .unwrap();
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(sent(&mut driver, id), Vec::<String>::new());
    assert_eq!(heard.program(), Vec::<String>::new());
    assert_eq!(heard.window(), "", "the default button did not fire");
    driver
        .script_cells_input_method(id, Some(Box::new(|_, _, _| false)))
        .unwrap();
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(sent(&mut driver, id), ["key Enter"]);
    assert_eq!(heard.program(), ["Enter"]);
}

/// Step 4 on GTK: Ctrl-Shift-A selects all and Ctrl-Shift-C copies, both
/// the grid's; Ctrl-Shift-V pastes what was copied (the core asks with
/// `PasteCells`, the backend answers with the clipboard), so the window's
/// Ctrl-Shift-V button does not fire. Ctrl-C with no selection is the
/// program's (step 7).
fn keys_ctrl_shift_keys_are_the_grids_and_ctrl_letters_the_programs() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    let both = Modifiers::CONTROL | Modifiers::SHIFT;
    press(&mut driver, Key::Character('a'), both);
    assert!(
        !driver.cells(id).unwrap().selection.is_empty(),
        "Ctrl-Shift-A selected all"
    );
    press(&mut driver, Key::Character('c'), both);
    assert_eq!(
        driver.clipboard_text().unwrap().as_deref(),
        Some("$"),
        "Ctrl-Shift-C copied"
    );
    press(&mut driver, Key::Character('v'), both);
    assert_eq!(heard.program(), ["paste:$"], "the grid pasted");
    assert_eq!(heard.window(), "", "the window's shortcut did not fire");
    // Ctrl with a letter is the program's (step 7).
    press(&mut driver, Key::Character('d'), Modifiers::CONTROL);
    assert_eq!(
        heard.program(),
        [format!("{:?}+Character('d')", Modifiers::CONTROL)]
    );
}

/// A read-only grid takes no text: step 1 is skipped, so a letter goes on
/// to the window (nothing to the program) and nothing is composed.
fn keys_a_read_only_grid_skips_the_input_method() {
    let handle = CellGridHandle::new();
    let grid = handle.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("Viewer", move || {
                Column::new()
                    .padding(8.0)
                    .child(CellGrid::new(&grid).label("viewer").size(GridSize::Fixed {
                        columns: 20,
                        rows: 3,
                    }))
                    .into()
            })
            .size(300.0, 160.0),
        ),
    );
    let id = only(&driver, WidgetKind::CellGrid);
    handle.update(|f| {
        f.put(0, 0, "read only", CellStyle::new());
    });
    driver.perform(id, NativeAction::Focus);
    driver.pump(SETTLE);
    assert!(
        driver.cells_focused(id).unwrap(),
        "a read-only grid takes focus"
    );
    driver.record_cells_events(id).unwrap();
    press(&mut driver, Key::Character('q'), Modifiers::NONE);
    let events = sent(&mut driver, id);
    assert!(
        events
            .iter()
            .all(|e| !e.starts_with("text") && !e.starts_with("compose")),
        "no text: {events:?}"
    );
    assert!(!events.is_empty(), "the press reached the grid as a key");
    assert_eq!(
        driver.cells(id).unwrap().cursor,
        None,
        "a read-only grid shows no cursor"
    );
}

/// A real primary click in the grid gives it GTK's focus, and the core
/// hears it (the program gets `Focus(true)`).
fn a_click_focuses_the_grid_and_reports_the_focus() {
    let heard = Heard::default();
    let mut driver = boot(console_app(&heard, |g| g));
    let id = only(&driver, WidgetKind::CellGrid);
    let other = only(&driver, WidgetKind::TextInput);
    driver.perform(other, NativeAction::Focus);
    driver.pump(SETTLE);
    let _ = heard.program();
    let frame = driver.snapshot(id).unwrap().frame;
    driver
        .pointer_move(id, frame.width / 2.0, frame.height / 2.0)
        .unwrap();
    driver.pointer_button(1, true).unwrap();
    driver.pointer_button(1, false).unwrap();
    driver.pump(SETTLE);
    assert!(
        driver.cells_focused(id).unwrap(),
        "the click focused the grid"
    );
    assert_eq!(heard.program(), ["focus:true"]);
}

/// The grid's context menu takes the keyboard while it is open; when it
/// closes (Select All chosen) the grid has it again, even where GTK's own
/// fallback would give it to the first text field of the window (which
/// comes before the grid here), so the cursor is drawn focused again.
fn its_context_menu_gives_the_focus_back_to_the_grid() {
    let handle = CellGridHandle::new();
    let grid = handle.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("Menu", move || {
                Column::new()
                    .padding(8.0)
                    .gap(8.0)
                    .child(TextInput::new().placeholder("first"))
                    .child(
                        CellGrid::new(&grid)
                            .label("menu")
                            .size(GridSize::Fixed {
                                columns: 20,
                                rows: 3,
                            })
                            .on_input(|_| {}),
                    )
                    .into()
            })
            .size(300.0, 200.0),
        ),
    );
    let id = only(&driver, WidgetKind::CellGrid);
    handle.update(|f| {
        f.put(0, 0, "$ ls", CellStyle::new());
        f.cursor(Some(CellCursor::new(0, 4)));
    });
    driver.perform(id, NativeAction::Focus);
    driver.pump(SETTLE);
    assert!(driver.cells_focused(id).unwrap(), "the grid has the focus");
    driver.secondary_click(id).unwrap();
    driver.pump(SETTLE);
    assert!(driver.context_menu().is_some(), "the context menu is open");
    driver.choose_context_menu_item(&["Select All"]).unwrap();
    driver.pump(SETTLE);
    let (_, _, _, selection) = driver.cells_accessible_text(id).unwrap();
    assert!(selection.is_some_and(|(a, b)| b > a), "Select All ran");
    assert!(driver.context_menu().is_none(), "the menu closed");
    assert!(
        driver.cells_focused(id).unwrap(),
        "the grid has the focus again, not {:?}",
        driver.focused()
    );
}

// ---------------------------------------------------------------------------
// Accessibility (§6.8)

/// AT-SPI `Text.GetText` of the whole text.
fn atspi_text(driver: &GtkTestDriver, id: WidgetId) -> String {
    driver
        .cells_atspi_text(id, "GetText", Some(&(0i32, -1i32).to_variant()))
        .unwrap()
        .child_value(0)
        .get::<String>()
        .unwrap()
}

fn atspi_int(driver: &GtkTestDriver, id: WidgetId, name: &str) -> i32 {
    driver
        .cells_atspi_property(id, "org.a11y.atspi.Text", name)
        .unwrap()
        .get::<i32>()
        .unwrap()
}

fn client_text(client: &CellsAtspiClient) -> String {
    client
        .text("GetText", Some(&(0i32, -1i32).to_variant()))
        .unwrap()
        .child_value(0)
        .get::<String>()
        .unwrap()
}

fn client_int(client: &CellsAtspiClient, name: &str) -> i32 {
    client.text_property(name).unwrap().get::<i32>().unwrap()
}

fn client_selection(client: &CellsAtspiClient) -> Option<(i32, i32)> {
    let n = client
        .text("GetNSelections", None)
        .unwrap()
        .child_value(0)
        .get::<i32>()
        .unwrap();
    if n == 0 {
        return None;
    }
    let reply = client
        .text("GetSelection", Some(&(0i32,).to_variant()))
        .unwrap();
    Some((
        reply.child_value(0).get::<i32>().unwrap(),
        reply.child_value(1).get::<i32>().unwrap(),
    ))
}

/// `Text.GetSelection(0)`: the first selection's start and end.
fn atspi_selection(driver: &GtkTestDriver, id: WidgetId) -> Option<(i32, i32)> {
    let n = driver
        .cells_atspi_text(id, "GetNSelections", None)
        .unwrap()
        .child_value(0)
        .get::<i32>()
        .unwrap();
    if n == 0 {
        return None;
    }
    let reply = driver
        .cells_atspi_text(id, "GetSelection", Some(&(0i32,).to_variant()))
        .unwrap();
    Some((
        reply.child_value(0).get::<i32>().unwrap(),
        reply.child_value(1).get::<i32>().unwrap(),
    ))
}

/// `Text.GetStringAtOffset(offset, LINE)`: the row's text, start and end.
fn atspi_line_at(driver: &GtkTestDriver, id: WidgetId, offset: i32) -> (String, i32, i32) {
    const LINE: u32 = 3;
    let reply = driver
        .cells_atspi_text(id, "GetStringAtOffset", Some(&(offset, LINE).to_variant()))
        .unwrap();
    (
        reply.child_value(0).get::<String>().unwrap(),
        reply.child_value(1).get::<i32>().unwrap(),
        reply.child_value(2).get::<i32>().unwrap(),
    )
}

/// §6.8's GTK row: over AT-SPI the grid is a terminal whose text, caret
/// offset and selection are the published text's (`cell_text` gives its
/// visible part): the whole text, history too, lines joined with `\n`.
fn a11y_is_a_terminal_whose_text_caret_and_selection_agree_with_cell_text() {
    let mut w = writer(6);
    let mut line = 0;
    w.handle.update(|f| write_lines(f, &mut line, 20));
    w.driver.pump(SETTLE);
    assert_eq!(w.driver.cells_atspi_role(w.id).unwrap(), "terminal");
    let text = atspi_text(&w.driver, w.id);
    let whole: Vec<String> = (0..20).map(|n| format!("L{n}")).collect();
    assert_eq!(text, whole.join("\n"), "the text is the whole text");
    let visible = w.driver.cell_text(w.id).unwrap();
    assert!(
        text.ends_with(&visible),
        "the visible text {visible:?} is the end of the whole text"
    );
    assert_eq!(
        atspi_int(&w.driver, w.id, "CharacterCount") as usize,
        text.chars().count(),
        "the number of characters"
    );
    // The caret is on the cursor's cell: line 19, column 0.
    let caret = atspi_int(&w.driver, w.id, "CaretOffset");
    let (row, start, _) = atspi_line_at(&w.driver, w.id, caret);
    assert_eq!(row.trim_end(), "L19", "the caret's line");
    assert_eq!(caret, start, "the caret at the start of its line");
    assert_eq!(atspi_selection(&w.driver, w.id), None, "nothing selected");
    // Select all from the keyboard: the selection is the whole text.
    w.driver.perform(w.id, NativeAction::Focus);
    w.driver.pump(SETTLE);
    press(
        &mut w.driver,
        Key::Character('a'),
        Modifiers::CONTROL | Modifiers::SHIFT,
    );
    let selected = w.handle.selected_text().expect("selected all");
    let (a, b) = atspi_selection(&w.driver, w.id).expect("a selection over AT-SPI");
    let chars: Vec<char> = text.chars().collect();
    let over: String = chars[a as usize..b as usize].iter().collect();
    assert_eq!(over, selected, "the selection is what Copy gives");
}

/// The GTK sequence of §6.8 — the text, the caret offset and the
/// selection over AT-SPI — while a writer on another thread holds the
/// grid's lock for 200 ms: each answer comes within 20 ms, from the
/// published text.
fn a11y_sequence_answers_quickly_while_a_writer_holds_the_lock() {
    let mut w = writer(6);
    let mut line = 0;
    w.handle.update(|f| write_lines(f, &mut line, 20));
    w.driver.pump(SETTLE);
    // A screen reader's client: connected to the bus, the terminal's
    // object found, once and outside the timing.
    let client = w.driver.cells_atspi_client(w.id).unwrap();
    let (locked, wait) = mpsc::channel();
    let sender = w.sender.clone();
    let writer = std::thread::spawn(move || {
        sender.update(|f| {
            locked.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(200));
            f.put(0, 30, "late", CellStyle::new());
        });
    });
    wait.recv().unwrap();
    let held = Instant::now();
    let timed = |what: &str, f: &mut dyn FnMut()| {
        let start = Instant::now();
        f();
        let took = start.elapsed();
        println!("a11y {what}: {took:?}");
        took
    };
    let mut text = String::new();
    let mut caret = 0;
    let mut selection = None;
    let took = [
        timed("text", &mut || text = client_text(&client)),
        timed("caret offset", &mut || {
            caret = client_int(&client, "CaretOffset")
        }),
        timed("selection", &mut || selection = client_selection(&client)),
    ];
    assert!(
        held.elapsed() < Duration::from_millis(200),
        "the sequence ran while the lock was held ({:?})",
        held.elapsed()
    );
    writer.join().unwrap();
    // Each number is the client's whole query: two D-Bus hops (through the
    // accessibility bus) and GTK's answer, while the writer holds the lock.
    for (what, took) in ["text", "caret offset", "selection"].iter().zip(took) {
        assert!(
            took < Duration::from_millis(20),
            "{what} took {took:?} while the writer held the lock"
        );
    }
    let whole: Vec<String> = (0..20).map(|n| format!("L{n}")).collect();
    assert_eq!(text, whole.join("\n"));
    assert_eq!(caret as usize, text.len() - "L19".len());
    assert_eq!(selection, None);
}

/// The history at its default maximum (10,000 lines) under a 24-row screen
/// of 200-column lines: the text's length, a 200-character range from the
/// middle of the history, the caret and the whole text answer within
/// §6.8's 20 ms while a writer holds the lock, each the first query of a
/// newly published text (which builds the accessibility text): in the
/// backend (the `GtkAccessibleText` answers), and over AT-SPI for all but
/// the whole text (2 MB over D-Bus, reported).
fn a11y_of_a_full_history_answers_quickly_while_a_writer_holds_the_lock() {
    let handle = CellGridHandle::new();
    let grid = handle.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("History", move || {
                CellGrid::new(&grid)
                    .label("history")
                    .size(GridSize::Fixed {
                        columns: 200,
                        rows: 24,
                    })
                    .history(History::default())
                    .into()
            })
            .size(600.0, 400.0),
        ),
    );
    let id = only(&driver, WidgetKind::CellGrid);
    let line_text = |n: u64| {
        let head = format!("L{n} ");
        let fill: String = (0..200 - head.len())
            .map(|i| (b'a' + ((n as usize + i) % 26) as u8) as char)
            .collect();
        head + &fill
    };
    let mut written = 0u64;
    let mut write = |f: &mut GridFrame<'_>, count: u64| {
        let rows = f.size().rows;
        for _ in 0..count {
            let row = if written < u64::from(rows) {
                written as u16
            } else {
                f.scroll(0..rows, 1);
                rows - 1
            };
            f.put(row, 0, &line_text(written), CellStyle::new());
            written += 1;
        }
    };
    handle.update(|f| write(f, 10_000 + 24 + 50));
    driver.pump(SETTLE);
    let sender = handle.sender();
    // The first query of a history nobody has read makes its lines' text
    // (the core makes each block of 256 lines once): reported.
    let start = Instant::now();
    let (whole, count, _, _) = driver.cells_accessible_text(id).unwrap();
    println!(
        "a11y, full history, first query ever (makes the history's text): {:?}",
        start.elapsed()
    );
    assert_eq!(count, 10_024 * 201 - 1, "the whole text's length");
    assert_eq!(whole.chars().count(), count);
    drop(whole);
    let client = driver.cells_atspi_client(id).unwrap();
    let mut worst: std::collections::BTreeMap<&str, Duration> = Default::default();
    for round in 0..3 {
        handle.update(|f| write(f, 1));
        driver.pump(SETTLE);
        let s = sender.clone();
        let (locked, wait) = mpsc::channel();
        let writer = std::thread::spawn(move || {
            s.update(|f| {
                locked.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(400));
                f.put(0, 0, "late", CellStyle::new());
            });
        });
        wait.recv().unwrap();
        let held = Instant::now();
        // `tries` asks a query that many times and keeps the quickest: an
        // AT-SPI query is a D-Bus round trip through two processes, and on
        // a loaded host one of them is sometimes not scheduled for a few
        // milliseconds. The quickest of three is what the query costs; a
        // query that is slow (one that read the history) is slow every time.
        let mut time = |what: &'static str, tries: u32, f: &mut dyn FnMut()| {
            let mut took = Duration::MAX;
            for _ in 0..tries {
                let start = Instant::now();
                f();
                took = took.min(start.elapsed());
            }
            let w = worst.entry(what).or_default();
            *w = (*w).max(took);
        };
        // In the backend: the first query builds the text, so it is asked
        // once.
        time(
            "backend: whole text, length, caret, selection",
            1,
            &mut || {
                let (text, count, _, _) = driver.cells_accessible_text(id).unwrap();
                assert_eq!(text.len(), count);
            },
        );
        time("AT-SPI: number of characters", 3, &mut || {
            assert_eq!(client_int(&client, "CharacterCount"), 10_024 * 201 - 1);
        });
        time("AT-SPI: string for a range", 3, &mut || {
            let middle: i32 = 10_024 * 201 / 2;
            let reply = client
                .text("GetText", Some(&(middle, middle + 200).to_variant()))
                .unwrap();
            assert_eq!(reply.child_value(0).get::<String>().unwrap().len(), 200);
        });
        time("AT-SPI: caret offset", 3, &mut || {
            let _ = client_int(&client, "CaretOffset");
        });
        let start = Instant::now();
        let text = client_text(&client);
        println!(
            "a11y, full history, round {round}: AT-SPI whole text ({} MB over D-Bus) {:?}",
            text.len() / 1_000_000,
            start.elapsed()
        );
        assert!(
            held.elapsed() < Duration::from_millis(400),
            "round {round} ran while the lock was held ({:?})",
            held.elapsed()
        );
        writer.join().unwrap();
    }
    println!("a11y, full history, worst of 3 rounds: {worst:?}");
    for (what, took) in &worst {
        assert!(
            *took < Duration::from_millis(20),
            "{what} took {took:?} while the writer held the lock"
        );
    }
}

/// Appliance's repro (#141) over AT-SPI: an 84-column grid, a 100-digit
/// number wrapped by the program after 84 characters, both rows selected
/// by a real drag. The text has no `\n` at the soft wrap anywhere: the
/// selection is the 100 characters, as Copy gives them; the text, the
/// count and the line lookup agree, and every offset's line holds it.
fn a11y_a_soft_wrap_has_no_line_break_anywhere_in_the_text() {
    let handle = CellGridHandle::new();
    let grid = handle.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("Wrap", move || {
                Column::new()
                    .padding(8.0)
                    .child(
                        CellGrid::new(&grid)
                            .label("wrap")
                            .size(GridSize::Fixed {
                                columns: 84,
                                rows: 4,
                            })
                            .on_input(|_| {}),
                    )
                    .into()
            })
            .size(800.0, 160.0),
        ),
    );
    let id = only(&driver, WidgetKind::CellGrid);
    let number = format!("{:0100}", 7);
    handle.update(|f| {
        f.put(0, 0, &number[..84], CellStyle::new()).wrapped(true);
        f.put(1, 0, &number[84..], CellStyle::new());
        f.put(2, 0, "$", CellStyle::new());
        f.cursor(Some(CellCursor::new(2, 2)));
    });
    driver.pump(SETTLE);
    let (cw, ch) = driver.cells_cell_size(id).unwrap();
    let (cw, ch) = (cw as f32, ch as f32);
    driver.record_cells_events(id).unwrap();
    driver.pointer_move(id, cw / 4.0, ch / 2.0).unwrap();
    driver.pointer_button(1, true).unwrap();
    driver.pump(Duration::from_millis(50));
    driver.pointer_move(id, 30.0 * cw, 1.5 * ch).unwrap();
    driver.pump(Duration::from_millis(50));
    driver.pointer_button(1, false).unwrap();
    driver.pump(SETTLE);
    let events = sent(&mut driver, id);
    assert!(
        events.iter().any(|e| e.contains("Pointer")),
        "the drag reached the grid: {events:?}"
    );
    let copied = handle.selected_text().expect("a selection");
    assert_eq!(copied, number, "what Copy gives");

    let text = atspi_text(&driver, id);
    assert_eq!(
        text,
        format!("{number}\n$\n"),
        "the text: the empty fourth row is a line"
    );
    assert_eq!(
        atspi_int(&driver, id, "CharacterCount") as usize,
        text.chars().count(),
        "the number of characters"
    );
    let (a, b) = atspi_selection(&driver, id).expect("a selection over AT-SPI");
    assert_eq!(b - a, 100, "the selected range");
    let reply = driver
        .cells_atspi_text(id, "GetText", Some(&(a, b).to_variant()))
        .unwrap();
    assert_eq!(
        reply.child_value(0).get::<String>().unwrap(),
        number,
        "the text of the selected range is the copy"
    );
    // Rows are lines: the wrapped row is 0..84, the rest 84..101 with its
    // `\n`, the prompt 101..103 with its own, the empty row 103..103.
    assert_eq!(
        atspi_line_at(&driver, id, 10),
        (number[..84].to_string(), 0, 84)
    );
    assert_eq!(
        atspi_line_at(&driver, id, 90),
        (format!("{}\n", &number[84..]), 84, 101)
    );
    assert_eq!(
        atspi_line_at(&driver, id, 101),
        ("$\n".to_string(), 101, 103)
    );
    assert_eq!(atspi_line_at(&driver, id, 103), (String::new(), 103, 103));
    for offset in 0..text.chars().count() as i32 {
        let (_, start, end) = atspi_line_at(&driver, id, offset);
        assert!(
            start <= offset && offset < end.max(start + 1),
            "offset {offset} is on the line {start}..{end}"
        );
    }
}

/// End to end (§6.8): a grid with `Announce::Output` announces new output,
/// and the announcement reaches the accessibility bus as AT-SPI's
/// `Announcement` event, which Orca speaks; the recorder registers for it
/// with the registry as Orca does.
fn announcements_of_output_reach_atspi() {
    let handle = CellGridHandle::new();
    let grid = handle.clone();
    let mut driver = boot(
        App::new().window(
            Window::new("Announce", move || {
                CellGrid::new(&grid)
                    .label("announce")
                    .announce(Announce::Output)
                    .size(GridSize::Fixed {
                        columns: 40,
                        rows: 4,
                    })
                    .on_input(|_| {})
                    .into()
            })
            .size(420.0, 160.0),
        ),
    );
    let _ = only(&driver, WidgetKind::CellGrid);
    driver
        .a11y_record_tree_changes()
        .expect("the accessibility bus");
    driver.pump(SETTLE);
    handle.update(|f| {
        f.put(0, 0, "build finished", CellStyle::new());
    });
    let heard = pump_until(&mut driver, Duration::from_secs(5), |d| {
        d.a11y_tree_changes()
            .iter()
            .any(|(what, text)| what == "announcement" && text.contains("build finished"))
    });
    assert!(
        heard,
        "no announcement on the bus: {:?}",
        driver.a11y_tree_changes()
    );
}

// ---------------------------------------------------------------------------
// Scrolling: every path reaches the core (bug 1 of W6-E)

/// 300 lines, written so that line `n` holds `Ln`, followed (at the end).
fn three_hundred_lines() -> Writer {
    let mut w = writer(10);
    let mut line = 0;
    w.handle.update(|f| write_lines(f, &mut line, 300));
    w.driver.pump(SETTLE);
    assert_eq!(w.handle.top_line(), None, "following the output");
    let _ = w.driver.presented(w.id).unwrap();
    w.driver.record_cells_events(w.id).unwrap();
    w
}

/// After a scroll by `how`: the grid sent `CellScrolled`, the core's top
/// line is the line at the view's top edge, and the rows drawn are the
/// history's lines.
fn assert_scrolled(w: &mut Writer, how: &str) -> u64 {
    w.driver.pump(SETTLE);
    let events = sent(&mut w.driver, w.id);
    assert!(
        events.iter().any(|e| e == "scrolled"),
        "{how}: the grid sent no CellScrolled: {events:?}"
    );
    let scrolled = w.driver.cells_scrolled_line(w.id).unwrap();
    let top = w
        .handle
        .top_line()
        .unwrap_or_else(|| panic!("{how}: the core did not hear the scroll"));
    assert_eq!(top, scrolled.floor() as u64, "{how}: the core's top line");
    assert_eq!(
        w.driver.cells(w.id).unwrap().top_line,
        top,
        "{how}: the viewport shows the core's top line"
    );
    assert!(top < 290, "{how}: scrolled up into the history ({top})");
    let first = last_frame_shows_its_lines(&mut w.driver, w.id);
    assert!(
        first <= top && top <= first + 1,
        "{how}: {first} drawn at the top for {top}"
    );
    top
}

/// The real wheel (XTEST buttons 4 and 5 over the grid): the scrolled
/// window scrolls, the core hears it, the rows drawn are the history's.
fn the_wheel_scrolls_the_history_and_the_core_hears_it() {
    let mut w = three_hundred_lines();
    let frame = w.driver.snapshot(w.id).unwrap().frame;
    w.driver
        .wheel(
            W,
            (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0),
            true,
            5,
        )
        .unwrap();
    let top = assert_scrolled(&mut w, "wheel up");
    w.driver
        .wheel(
            W,
            (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0),
            false,
            2,
        )
        .unwrap();
    let down = assert_scrolled(&mut w, "wheel down");
    assert!(down > top, "down moves down: {top} then {down}");
}

/// A touchpad's two-finger swipe ends with GTK's kinetic deceleration,
/// which moves the adjustment on the frame clock after the fingers have
/// left: the core hears those moves too, and the view settles on the line
/// the core shows.
///
/// Xvfb has no touchpad, so the scrolled window's two scroll controllers
/// get the signals a touchpad's events give them, in the order GTK emits
/// them: the bubble controller's `scroll-begin` and smooth `scroll`s, then
/// at the end of the swipe the capture controller's `decelerate` (it sees
/// the stop event first) and the bubble controller's `scroll-end`. From
/// there GTK animates the deceleration itself.
fn a_kinetic_touchpad_scroll_reaches_the_core_as_it_decelerates() {
    let mut w = three_hundred_lines();
    let (_, scrolled_window, _) = w.driver.cells_widgets(w.id).unwrap();
    assert!(
        scrolled_window.is_kinetic_scrolling(),
        "kinetic scrolling is on"
    );
    let kinetic = |phase: gtk4::PropagationPhase| {
        scrolled_window
            .observe_controllers()
            .into_iter()
            .filter_map(|c| c.ok())
            .filter_map(|c| c.downcast::<gtk4::EventControllerScroll>().ok())
            .find(|c| {
                c.flags()
                    .contains(gtk4::EventControllerScrollFlags::KINETIC)
                    && c.propagation_phase() == phase
            })
            .expect("the scrolled window's kinetic scroll controllers")
    };
    let scroll = kinetic(gtk4::PropagationPhase::Bubble);
    let capture = kinetic(gtk4::PropagationPhase::Capture);
    let adjustment = w.driver.cells_adjustment(w.id).unwrap();
    let before = adjustment.value();
    scroll.emit_by_name::<()>("scroll-begin", &[]);
    for _ in 0..3 {
        let _: bool = scroll.emit_by_name("scroll", &[&0.0f64, &-1.0f64]);
        w.driver.pump(Duration::from_millis(16));
    }
    let after_swipe = adjustment.value();
    capture.emit_by_name::<()>("decelerate", &[&0.0f64, &-600.0f64]);
    scroll.emit_by_name::<()>("scroll-end", &[]);
    let mut values = vec![adjustment.value()];
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(2000) {
        w.driver.pump(Duration::from_millis(50));
        values.push(adjustment.value());
    }
    let after = adjustment.value();
    let moves = values.windows(2).filter(|p| p[1] < p[0] - 0.01).count();
    println!(
        "kinetic: adjustment {before} → {after_swipe} (swipe) → {after} (deceleration, {moves} frames of motion)"
    );
    assert!(after_swipe < before, "the swipe scrolled");
    assert!(after < after_swipe - 1.0, "the deceleration scrolled on");
    assert!(moves >= 3, "the deceleration ran over frames: {values:?}");
    assert_scrolled(&mut w, "kinetic");
}

/// The overlay scroll bar dragged with the real pointer: the core hears
/// the scroll.
fn dragging_the_scroll_bar_reaches_the_core() {
    let mut w = three_hundred_lines();
    let (_, _, bar) = w.driver.cells_widgets(w.id).unwrap();
    assert!(
        bar.is_visible(),
        "a history to scroll puts the bar in the tree"
    );
    let (bw, bh) = (bar.width() as f32, bar.height() as f32);
    let adjustment = w.driver.cells_adjustment(w.id).unwrap();
    // The slider is at the bottom (following): press on it and drag up.
    let x = bw / 2.0;
    let y = bh - 6.0;
    w.driver.pointer_move_over(bar.upcast_ref(), x, y).unwrap();
    w.driver.pump(Duration::from_millis(100));
    let before = adjustment.value();
    w.driver.pointer_button(1, true).unwrap();
    w.driver.pump(Duration::from_millis(50));
    for step in 1..=5 {
        w.driver
            .pointer_move_over(bar.upcast_ref(), x, y - step as f32 * 20.0)
            .unwrap();
        w.driver.pump(Duration::from_millis(30));
    }
    w.driver.pointer_button(1, false).unwrap();
    w.driver.pump(SETTLE);
    let after = adjustment.value();
    println!("scroll bar drag: adjustment {before} → {after}");
    assert!(after < before - 1.0, "the drag moved the adjustment");
    assert_scrolled(&mut w, "scroll bar drag");
}

/// An assistive client sets the scroll bar's value over AT-SPI (as Orca's
/// flat review may): the core hears the scroll.
fn an_atspi_client_scrolling_the_bar_reaches_the_core() {
    let mut w = three_hundred_lines();
    let adjustment = w.driver.cells_adjustment(w.id).unwrap();
    let half = (adjustment.upper() - adjustment.page_size()) / 2.0;
    w.driver.cells_atspi_scroll(w.id, half).unwrap();
    assert!(
        (adjustment.value() - half).abs() < 1.0,
        "the client moved the adjustment: {}",
        adjustment.value()
    );
    let top = assert_scrolled(&mut w, "AT-SPI");
    assert!((100..200).contains(&top), "half way: {top}");
}

/// Appliance's scenario (#141 repro app): 300 lines of output, then the
/// wheel, the scroll bar and the accessible text. After the wheel the core
/// hears the scroll; the scroll bar's value is where the view is; the
/// accessible text holds every line, history too, and the visible text is
/// the lines drawn.
fn appliance_scroll_history_of_300_lines() {
    let mut w = three_hundred_lines();
    let frame = w.driver.snapshot(w.id).unwrap().frame;
    w.driver
        .wheel(
            W,
            (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0),
            true,
            3,
        )
        .unwrap();
    let top = assert_scrolled(&mut w, "wheel");
    let adjustment = w.driver.cells_adjustment(w.id).unwrap();
    let (cw, ch) = w.driver.cells_cell_size(w.id).unwrap();
    let _ = cw;
    let bar_line = adjustment.value() / ch;
    assert_eq!(
        bar_line.floor() as u64,
        top,
        "the scroll bar is where the view is"
    );
    let text = atspi_text(&w.driver, w.id);
    assert_eq!(
        text.lines().count(),
        300,
        "every line in the accessible text"
    );
    assert!(text.starts_with("L0\n") && text.ends_with("L299"));
    let visible = w.driver.cell_text(w.id).unwrap();
    assert!(
        visible.starts_with(&format!("L{top}")),
        "the visible text starts at the top line: {visible:?}"
    );
}

/// With overlay scrolling off (`gtk-overlay-scrolling`, what
/// `GTK_OVERLAY_SCROLLING=0` sets), GTK puts a scrolled window's bars
/// beside its content; the grid's bar overlays its cells whatever the
/// setting, so a 40-column grid shows all 40 columns, and the view is as
/// wide as the grid's frame.
fn keeps_every_column_with_overlay_scrolling_off() {
    let settings = gtk4::Settings::default().expect("GTK settings");
    let was: bool = settings.property("gtk-overlay-scrolling");
    settings.set_property("gtk-overlay-scrolling", false);
    let mut w = writer(10);
    let mut line = 0;
    w.handle.update(|f| write_lines(f, &mut line, 50));
    w.driver.pump(SETTLE);
    let (view, scrolled, bar) = w.driver.cells_widgets(w.id).unwrap();
    let (cw, _) = w.driver.cells_cell_size(w.id).unwrap();
    let columns = 40.0 * cw;
    let frame = w.driver.snapshot(w.id).unwrap().frame;
    println!(
        "overlay scrolling off: frame {} px, view {} px, 40 columns {columns} px, bar {} px",
        frame.width,
        view.width(),
        bar.width()
    );
    settings.set_property("gtk-overlay-scrolling", was);
    assert!(bar.is_visible(), "the history has a scroll bar");
    assert_eq!(
        scrolled.vscrollbar_policy(),
        gtk4::PolicyType::External,
        "the scrolled window shows no bar of its own"
    );
    assert!(
        f64::from(view.width()) >= columns - 0.01,
        "40 columns are {columns} px; the view is {} px",
        view.width()
    );
    assert_eq!(w.driver.cells(w.id).unwrap().size.0, 40);
}

// ---------------------------------------------------------------------------
// Presented rows (§9.7)

/// A writer thread puts out `Ln` on line `n` without pause while the
/// window moves and the user scrolls the history with the wheel: every row
/// of every frame drawn shows the line it stands for (a line not written
/// yet is never presented, so no row may be empty), the rows of a frame
/// are one line apart top to bottom, and the settled frame's top row is
/// the line at the view's top edge.
fn every_presented_row_shows_its_line_while_the_window_moves_and_scrolls() {
    let mut w = writer(10);
    let mut line = 0;
    w.handle.update(|f| write_lines(f, &mut line, 20));
    w.driver.pump(SETTLE);
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let stop = stop.clone();
        let sender = w.sender.clone();
        std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                sender.update(|f| write_lines(f, &mut line, 3));
                std::thread::sleep(Duration::from_millis(2));
            }
            line
        })
    };
    let window = w.driver.window(W).expect("the window");
    let _ = w.driver.presented(w.id).unwrap();
    w.driver.record_cells_events(w.id).unwrap();
    let mut frames = Vec::new();
    let started = Instant::now();
    let mut step = 0;
    let frame = w.driver.snapshot(w.id).unwrap().frame;
    let middle = (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
    let mut scrolls = 0;
    while started.elapsed() < Duration::from_secs(4) {
        step += 1;
        let (x, y) = (100 + (step % 2) * 7, 80 + (step % 3) * 5);
        w.driver
            .place_native_window(window.upcast_ref(), x, y)
            .unwrap();
        w.driver.wheel(W, middle, step % 4 < 2, 2).unwrap();
        w.driver.pump(Duration::from_millis(30));
        scrolls += sent(&mut w.driver, w.id)
            .iter()
            .filter(|e| *e == "scrolled")
            .count();
        frames.extend(w.driver.presented(w.id).unwrap());
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let written = writer.join().unwrap();
    // End scrolled up, settled.
    w.driver.wheel(W, middle, true, 3).unwrap();
    w.driver.pump(SETTLE);
    frames.extend(w.driver.presented(w.id).unwrap());
    assert!(scrolls > 0, "the wheel reached the grid");
    assert!(frames.len() > 20, "only {} frames drawn", frames.len());
    let mut rows = 0;
    for (n, frame) in frames.iter().enumerate() {
        for pair in frame.rows.windows(2) {
            assert_eq!(pair[1].index, pair[0].index + 1, "frame {n}: rows in order");
            assert!((pair[1].y - pair[0].y - f64::from(pair[0].height)).abs() < 0.01);
        }
        for row in &frame.rows {
            rows += 1;
            assert_eq!(
                row.title.trim_end(),
                format!("L{}", row.index),
                "frame {n}: the row for line {}: {:?}",
                row.index,
                frame.rows
            );
        }
    }
    let last = frames.last().unwrap();
    let top = w.driver.cells_scrolled_line(w.id).unwrap();
    let first = last
        .rows
        .iter()
        .find(|r| r.y > -f64::from(r.height))
        .unwrap();
    assert_eq!(
        u64::from(first.index),
        top.floor() as u64,
        "the top row is the scrolled line"
    );
    let shown = last
        .rows
        .iter()
        .filter(|r| r.y > -f64::from(r.height) && r.y < 10.0 * f64::from(r.height) - 0.5)
        .count();
    assert!(
        shown >= 10,
        "the settled frame covers the screen: {:?}",
        last.rows
    );
    assert_eq!(
        w.handle.top_line(),
        Some(top.floor() as u64),
        "the core's top line"
    );
    println!(
        "presented: {} frames, {rows} rows checked, {written} lines written, {step} moves and scrolls",
        frames.len()
    );
}

// ---------------------------------------------------------------------------
// Drawing (§6.5): pixels from the grid's own render nodes

struct Shot {
    width: u32,
    height: u32,
    data: Vec<u8>,
    scale: f64,
}

impl Shot {
    fn take(driver: &mut GtkTestDriver, id: WidgetId, name: &str) -> Shot {
        let (width, height, data, scale) = driver.cells_paint(id).unwrap();
        let shot = Shot {
            width,
            height,
            data,
            scale: f64::from(scale),
        };
        shot.save(name);
        shot
    }

    fn pixel(&self, x: i64, y: i64) -> [f64; 3] {
        let i = ((y as usize) * self.width as usize + x as usize) * 4;
        let p = &self.data[i..i + 3];
        [
            f64::from(p[0]) / 255.0,
            f64::from(p[1]) / 255.0,
            f64::from(p[2]) / 255.0,
        ]
    }

    /// Written to `target/cells-native/<name>-<scale>x.png`, for the PR.
    fn save(&self, name: &str) {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/cells-native");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("{name}-{}x.png", self.scale));
        let bytes = glib::Bytes::from(&self.data);
        let texture = gdk::MemoryTexture::new(
            self.width as i32,
            self.height as i32,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &bytes,
            self.width as usize * 4,
        );
        if texture.save_to_png(&path).is_ok() {
            println!("saved {}", path.display());
        }
    }
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max)
}

/// A box drawn grid at the surface's scale (1× here, 2× in the HiDPI
/// binary): every pixel row that is a horizontal line and every pixel
/// column that is a vertical one is one unbroken run of ink across the
/// box, so cells join without gaps.
fn box_drawn_lines_join_without_gaps() {
    let mut w = writer(10);
    let lines = [
        "┌──┬──┐ ╔══╦══╗ ┏━━┳━━┓",
        "│  │  │ ║  ║  ║ ┃  ┃  ┃",
        "├──┼──┤ ╠══╬══╣ ┣━━╋━━┫",
        "│  │  │ ║  ║  ║ ┃  ┃  ┃",
        "└──┴──┘ ╚══╩══╝ ┗━━┻━━┛",
        "▀▄█▌▐░▒▓",
    ];
    w.handle.update(|f| {
        for (row, line) in lines.iter().enumerate() {
            f.put(row as u16, 0, line, CellStyle::new());
        }
        f.cursor(None);
    });
    w.driver.pump(SETTLE);
    let cells = w.driver.cells(w.id).unwrap();
    assert!(cells.rows[0].starts_with("┌──┬──┐"), "{:?}", cells.rows);
    let shot = Shot::take(&mut w.driver, w.id, "box");
    let scale = shot.scale;
    let background = shot.pixel(i64::from(shot.width) - 2, i64::from(shot.height) - 2);
    let ink = |x: i64, y: i64| distance(shot.pixel(x, y), background) > 0.35;
    let (cell_w, cell_h) = w.driver.cells_cell_size(w.id).unwrap();
    for b in 0..3 {
        let x0 = ((f64::from(b) * 8.0) * cell_w * scale).round() as i64;
        let x1 = (((f64::from(b) * 8.0) + 7.0) * cell_w * scale).round() as i64;
        let y1 = (5.0 * cell_h * scale).round() as i64;
        let across: Vec<i64> = (0..y1)
            .filter(|&y| (x0..x1).filter(|&x| ink(x, y)).count() as i64 * 10 >= (x1 - x0) * 7)
            .collect();
        let down: Vec<i64> = (x0..x1)
            .filter(|&x| (0..y1).filter(|&y| ink(x, y)).count() as i64 * 10 >= y1 * 7)
            .collect();
        let want = if b == 1 { 6 } else { 3 };
        assert!(
            across.len() >= want && down.len() >= want,
            "box {b} at {scale}×: found {} and {} line pixels, want {want} each way",
            across.len(),
            down.len()
        );
        // A double line's inner stroke breaks where another crosses it.
        let (rows, columns) = if b == 1 {
            (
                vec![across[0], *across.last().unwrap()],
                vec![down[0], *down.last().unwrap()],
            )
        } else {
            (across.clone(), down.clone())
        };
        for &y in &rows {
            let first = (x0..x1).find(|&x| ink(x, y)).unwrap();
            let last = (x0..x1).rev().find(|&x| ink(x, y)).unwrap();
            let gap = (first..=last).find(|&x| !ink(x, y));
            assert!(
                gap.is_none(),
                "box {b} at {scale}×: a gap at x {gap:?} in the line at y {y}"
            );
        }
        for &x in &columns {
            let first = (0..y1).find(|&y| ink(x, y)).unwrap();
            let last = (0..y1).rev().find(|&y| ink(x, y)).unwrap();
            let gap = (first..=last).find(|&y| !ink(x, y));
            assert!(
                gap.is_none(),
                "box {b} at {scale}×: a gap at y {gap:?} in the line at x {x}"
            );
        }
    }
    println!("box joins at {scale}×: no gaps");
}

/// Plain glyphs of one paint go into one text node, each on its cell.
/// Blank cells between them (a space, or cells never written) keep their
/// width there: a `b` after them is drawn in its own column exactly as a
/// `b` that starts a row, not up against the `a` before it (GSK drops a
/// text node's empty glyphs, and their width with them).
fn blank_cells_keep_the_glyphs_after_them_in_their_columns() {
    let mut w = writer(4);
    w.handle.update(|f| {
        f.put(0, 0, "a b", CellStyle::new());
        f.put(1, 0, "a", CellStyle::new());
        f.put(1, 3, "b", CellStyle::new());
        f.put(2, 0, "b", CellStyle::new());
        f.cursor(None);
    });
    w.driver.pump(SETTLE);
    let shot = Shot::take(&mut w.driver, w.id, "blanks");
    let scale = shot.scale;
    let (cell_w, cell_h) = w.driver.cells_cell_size(w.id).unwrap();
    let background = shot.pixel(i64::from(shot.width) - 2, i64::from(shot.height) - 2);
    let px = |c: f64| (c * scale).round() as i64;
    let ink = |row: u16, column: u16| -> Vec<bool> {
        let (y0, y1) = (px(f64::from(row) * cell_h), px(f64::from(row + 1) * cell_h));
        let (x0, x1) = (
            px(f64::from(column) * cell_w),
            px(f64::from(column + 1) * cell_w),
        );
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| distance(shot.pixel(x, y), background) > 0.2)
            .collect()
    };
    let b = ink(2, 0);
    assert!(b.iter().any(|i| *i), "a `b` is drawn");
    for (what, row, column) in [("after a space", 0, 2), ("after unwritten cells", 1, 3)] {
        let wrong = ink(row, column)
            .iter()
            .zip(&b)
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(
            wrong, 0,
            "`b` {what} differs in {wrong} pixels from a `b` in column 0"
        );
    }
}

/// Check rows of clusters drawn as `put_clusters` wrote them: each
/// cluster's ink stays in its cells, `a` and `b` beside it are drawn as in
/// the first reference row, nothing is drawn after `b` up to the band's
/// end, and every ruler is drawn as the first one, so nothing drawn before
/// it (above it, or to its left in the same row) moved it or left state
/// behind.
fn check_clusters(
    driver: &mut GtkTestDriver,
    id: WidgetId,
    name: &str,
    clusters: &[(&str, u16)],
    ruler_len: u16,
) {
    let shot = Shot::take(driver, id, name);
    let scale = shot.scale;
    let (cell_w, cell_h) = driver.cells_cell_size(id).unwrap();
    println!("cells at {scale}×: {cell_w} × {cell_h}");
    let background = shot.pixel(i64::from(shot.width) - 2, i64::from(shot.height) - 2);
    let px = |c: f64| (c * scale).round() as i64;
    let ink = |row: u16, from: u16, to: u16| -> Vec<bool> {
        let (y0, y1) = (px(f64::from(row) * cell_h), px(f64::from(row + 1) * cell_h));
        let (x0, x1) = (px(f64::from(from) * cell_w), px(f64::from(to) * cell_w));
        assert!(
            x1 <= i64::from(shot.width) && y1 <= i64::from(shot.height),
            "cells {from}..{to} of row {row} are outside the grid"
        );
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| distance(shot.pixel(x, y), background) > 0.2)
            .collect()
    };
    let differ = |a: &[bool], b: &[bool]| a.iter().zip(b).filter(|(a, b)| a != b).count();
    let count = |a: &[bool]| a.iter().filter(|i| **i).count();
    let ruler_ink = ink(0, 0, ruler_len);
    assert!(count(&ruler_ink) > 0, "the ruler is drawn");
    let a_ink = ink(2, 0, 1);
    let b_ink = ink(2, clusters[0].1, clusters[0].1 + 1);
    assert!(count(&a_ink) > 0 && count(&b_ink) > 0);
    let mut failures = Vec::new();
    for (i, (what, end)) in clusters.iter().enumerate() {
        let (row, left) = cluster_place(i);
        let end = *end;
        if left > 0 {
            let r = differ(&ink(0, left, left + ruler_len), &ruler_ink);
            if r > 0 && i % CLUSTERS_A_BAND == 0 {
                failures.push(format!(
                    "{scale}×: the second band's first ruler differs in {r} pixels"
                ));
            }
        }
        for (which, row) in [("", row), (" (reference row)", row + 1)] {
            let a = differ(&ink(row, left, left + 1), &a_ink);
            if a > 0 {
                failures.push(format!(
                    "{scale}×, {what}{which}: `a` differs in {a} pixels"
                ));
            }
            let b = differ(&ink(row, end, end + 1), &b_ink);
            if b > 0 {
                failures.push(format!(
                    "{scale}×, {what}{which}: `b` differs in {b} pixels"
                ));
            }
        }
        if count(&ink(row, left + 1, end)) == 0 {
            failures.push(format!("{scale}×, {what}: nothing drawn in its cells"));
        }
        let after = count(&ink(row, end + 1, left + BAND));
        if after > 0 {
            failures.push(format!("{scale}×, {what}: {after} pixels of ink after `b`"));
        }
        let r = differ(&ink(row + 2, left, left + ruler_len), &ruler_ink);
        if r > 0 {
            failures.push(format!(
                "{scale}×: the ruler under {what} differs in {r} pixels"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    println!("{name}: each cluster in its cells, nothing after them moved");
}

/// Write `clusters` (each a name, the cluster and the width the program
/// gives, if any) between `a` and `b`, each followed by a reference row
/// and a ruler; returns each cluster's `b` column.
/// Clusters in a band of `put_clusters`, and a band's width in columns.
const CLUSTERS_A_BAND: usize = 4;
const BAND: u16 = 20;

/// Where `put_clusters` puts cluster `i`: its row and its band's first
/// column. Two bands side by side, so 8 clusters take 13 rows (the private
/// Xvfb is 400 points tall at 2×).
fn cluster_place(i: usize) -> (u16, u16) {
    let band = (i / CLUSTERS_A_BAND) as u16;
    (1 + 3 * (i % CLUSTERS_A_BAND) as u16, band * BAND)
}

fn put_clusters(
    handle: &CellGridHandle,
    ruler: &str,
    clusters: &[(&str, &str, Option<CellWidth>)],
) -> Vec<(String, u16)> {
    let mut ends = Vec::new();
    handle.update(|f| {
        f.put(0, 0, ruler, CellStyle::new());
        if clusters.len() > CLUSTERS_A_BAND {
            f.put(0, BAND, ruler, CellStyle::new());
        }
        for (i, (name, cluster, width)) in clusters.iter().enumerate() {
            let (row, left) = cluster_place(i);
            f.put(row, left, "a", CellStyle::new());
            let end = match width {
                None => f.put(row, left + 1, cluster, CellStyle::new()).end(),
                Some(width) => f
                    .put_cluster(row, left + 1, cluster, *width, CellStyle::new())
                    .end(),
            };
            f.put(row, end, "b", CellStyle::new());
            f.put(row + 1, left, "a", CellStyle::new());
            f.put(row + 1, end, "b", CellStyle::new());
            f.put(row + 2, left, ruler, CellStyle::new());
            ends.push((name.to_string(), end));
        }
        f.cursor(None);
    });
    ends
}

/// Multi-scalar clusters of each kind (bug 2 of W6-E), at the surface's
/// scale: each in its own cells, clipped, and nothing after them moved.
fn clusters_stay_in_their_cells_and_move_nothing_after_them() {
    let mut w = writer(13);
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
    let clusters: [(&str, &str, Option<CellWidth>); 8] = [
        ("single emoji", "\u{1F389}", None),
        ("skin tone", "\u{1F44D}\u{1F3FD}", None),
        ("combining acute", "e\u{301}", None),
        ("flag", "\u{1F1F8}\u{1F1EC}", None),
        ("VS16", "\u{2764}\u{FE0F}", None),
        ("ZWJ family", family, None),
        ("ZWJ family in one cell", family, Some(CellWidth::One)),
        ("plain heart in two cells", "\u{2764}", Some(CellWidth::Two)),
    ];
    let ruler = "|1234567890|";
    let ends = put_clusters(&w.handle, ruler, &clusters);
    w.driver.pump(SETTLE);
    let ends: Vec<(&str, u16)> = ends.iter().map(|(n, e)| (n.as_str(), *e)).collect();
    check_clusters(&mut w.driver, w.id, "clusters", &ends, ruler.len() as u16);
}

/// Appliance's rows file (`coord/wave6/appliance-141-repro/rows.txt`, the
/// repro app's `REPRO_FILE`): its lines, each cluster between `a` and `b`
/// followed by a ruler, drawn as the repro app draws them.
fn appliance_rows_file_clusters_stay_in_their_cells() {
    // The file's lines, kept here: a test may not read another project's
    // files, and these are exactly its clusters.
    let rows = [
        ("single emoji", "\u{1F389}"),
        ("skin tone", "\u{1F44D}\u{1F3FD}"),
        ("combining acute", "e\u{301}"),
        ("flag", "\u{1F1F8}\u{1F1EC}"),
        ("VS16", "\u{2764}\u{FE0F}"),
        ("ZWJ family", "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"),
    ];
    let mut w = writer(20);
    // The repro app writes each line as text: `a<cluster>b <name>`.
    let ruler = "|1234567890|";
    let mut ends = Vec::new();
    w.handle.update(|f| {
        f.put(0, 0, &format!("{ruler} baseline"), CellStyle::new());
        for (i, (name, cluster)) in rows.iter().enumerate() {
            let row = 1 + 3 * i as u16;
            let end = f
                .put(row, 0, &format!("a{cluster}"), CellStyle::new())
                .end();
            f.put(row, end, &format!("b {name}"), CellStyle::new());
            f.put(row + 1, 0, "a", CellStyle::new());
            f.put(row + 1, end, "b", CellStyle::new());
            f.put(row + 2, 0, ruler, CellStyle::new());
            ends.push((*name, end));
        }
        f.cursor(None);
    });
    w.driver.pump(SETTLE);
    // Only the cells up to `b` are compared: the names after it differ.
    let shot = Shot::take(&mut w.driver, w.id, "appliance-rows");
    let scale = shot.scale;
    let (cell_w, cell_h) = w.driver.cells_cell_size(w.id).unwrap();
    let background = shot.pixel(i64::from(shot.width) - 2, i64::from(shot.height) - 2);
    let px = |c: f64| (c * scale).round() as i64;
    let ink = |row: u16, from: u16, to: u16| -> Vec<bool> {
        let (y0, y1) = (px(f64::from(row) * cell_h), px(f64::from(row + 1) * cell_h));
        let (x0, x1) = (px(f64::from(from) * cell_w), px(f64::from(to) * cell_w));
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| distance(shot.pixel(x, y), background) > 0.2)
            .collect()
    };
    let differ = |a: &[bool], b: &[bool]| a.iter().zip(b).filter(|(a, b)| a != b).count();
    let ruler_ink = ink(0, 0, 12);
    let mut failures = Vec::new();
    for (i, (name, end)) in ends.iter().enumerate() {
        let row = 1 + 3 * i as u16;
        for (what, a, b) in [
            ("a", ink(row, 0, 1), ink(row + 1, 0, 1)),
            ("b", ink(row, *end, end + 1), ink(row + 1, *end, end + 1)),
        ] {
            let d = differ(&a, &b);
            if d > 0 {
                failures.push(format!("{scale}×, {name}: `{what}` differs in {d} pixels"));
            }
        }
        if !ink(row, 1, *end).iter().any(|i| *i) {
            failures.push(format!("{scale}×, {name}: nothing drawn in its cells"));
        }
        let r = differ(&ink(row + 2, 0, 12), &ruler_ink);
        if r > 0 {
            failures.push(format!(
                "{scale}×: the ruler under {name} differs in {r} pixels"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A single-scalar emoji at font sizes from 9 to 24 points: its image,
/// which can be wider than its advance, stays in its two cells, so `a` and
/// `b` beside it are drawn as they are with nothing between them.
fn a_wide_emoji_stays_in_its_cells_at_every_size() {
    let mut failures = Vec::new();
    for size in [9.0, 11.0, 13.0, 15.0, 18.0, 24.0] {
        let handle = CellGridHandle::new();
        let grid = handle.clone();
        let mut driver = boot(
            App::new().window(
                Window::new("Emoji", move || {
                    CellGrid::new(&grid)
                        .label("emoji")
                        .font_size(size)
                        .size(GridSize::Fixed {
                            columns: 8,
                            rows: 2,
                        })
                        .into()
                })
                .size(300.0, 160.0),
            ),
        );
        let id = only(&driver, WidgetKind::CellGrid);
        handle.update(|f| {
            f.put(0, 0, "a\u{1F389}b", CellStyle::new());
            f.put(1, 0, "a", CellStyle::new());
            f.put(1, 3, "b", CellStyle::new());
            f.cursor(None);
        });
        driver.pump(SETTLE);
        let (cell_w, cell_h) = driver.cells_cell_size(id).unwrap();
        let shot = Shot::take(&mut driver, id, &format!("emoji-{size}pt"));
        let scale = shot.scale;
        let background = shot.pixel(i64::from(shot.width) - 2, i64::from(shot.height) - 2);
        let px = |c: f64| (c * scale).round() as i64;
        let ink = |row: u16, from: u16, to: u16| -> Vec<bool> {
            let (y0, y1) = (px(f64::from(row) * cell_h), px(f64::from(row + 1) * cell_h));
            let (x0, x1) = (px(f64::from(from) * cell_w), px(f64::from(to) * cell_w));
            (y0..y1)
                .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                .map(|(x, y)| distance(shot.pixel(x, y), background) > 0.2)
                .collect()
        };
        for (what, column) in [("a", 0), ("b", 3)] {
            let wrong = ink(0, column, column + 1)
                .iter()
                .zip(ink(1, column, column + 1))
                .filter(|(a, b)| **a != *b)
                .count();
            if wrong > 0 {
                failures.push(format!(
                    "{size} pt at {scale}×: `{what}` differs in {wrong} pixels"
                ));
            }
        }
        if !ink(0, 1, 3).iter().any(|i| *i) {
            failures.push(format!("{size} pt at {scale}×: no emoji drawn"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The owner's ruling: an interactive grid shows a block cursor that
/// blinks (`CursorBlink::Platform`, GTK's `gtk-cursor-blink-time`) while
/// it has the focus; a read-only grid shows none.
fn an_interactive_grid_blinks_a_block_and_a_read_only_one_shows_none() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    driver
        .simulate_environment(Some(aluminium_core::Environment::default()))
        .unwrap();
    driver.pump(SETTLE);
    let cursor = driver.cells(id).unwrap().cursor.expect("a cursor");
    assert!(cursor.blink, "a focused interactive grid's cursor blinks");
    assert_eq!(cursor.shape, CursorShape::Block);
    // The cursor cell's pixels change over a blink period.
    let (cw, ch) = driver.cells_cell_size(id).unwrap();
    let cell = |shot: &Shot| {
        let (x, y) = (
            ((2.0 + 0.5) * cw * shot.scale) as i64,
            (0.5 * ch * shot.scale) as i64,
        );
        shot.pixel(x, y)
    };
    let mut seen = Vec::new();
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(1600) {
        let shot = Shot::take(&mut driver, id, "blink");
        seen.push(cell(&shot));
        driver.pump(Duration::from_millis(150));
    }
    let changed = seen.windows(2).any(|p| distance(p[0], p[1]) > 0.3);
    assert!(changed, "the cursor blinked: {seen:?}");
}

// ---------------------------------------------------------------------------
// Performance (§6.7), reported

/// 200 × 60 cells of ASCII in 16 paints, a new screen each frame.
fn full_screen(f: &mut GridFrame<'_>, frame: u64) {
    let size = f.size();
    for row in 0..size.rows {
        let mut column = 0;
        let mut word = 0u64;
        while column < size.columns {
            let n = (frame + u64::from(row) + word) % 16;
            let text = format!("w{:02}{} ", n, (b'a' + (frame % 26) as u8) as char);
            let style = CellStyle::new().foreground(CellColor::Ansi(Ansi::ALL[n as usize]));
            column = f.put(row, column, &text, style).end();
            word += 1;
        }
    }
    f.put(0, 0, &format!("#{frame:06}"), CellStyle::new());
}

/// A writer thread that puts out a new full screen every 1/60 s until
/// `stop` is set; it returns how many it wrote.
fn paced_writer(
    sender: CellGridSender,
) -> (
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    std::thread::JoinHandle<u64>,
) {
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let mut frame = 0;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                frame += 1;
                sender.update(|f| full_screen(f, frame));
                let next = Duration::from_secs_f64(frame as f64 / 60.0);
                if let Some(wait) = next.checked_sub(started.elapsed()) {
                    std::thread::sleep(wait);
                }
            }
            frame
        })
    };
    (stop, writer)
}

fn big_app(sender: Rc<RefCell<Option<CellGridSender>>>) -> App {
    App::new().window(
        Window::new("Redraw", move || {
            let handle = CellGridHandle::new();
            *sender.borrow_mut() = Some(handle.sender());
            Column::new()
                .child(
                    CellGrid::new(&handle)
                        .label("redraw")
                        .size(GridSize::Fixed {
                            columns: 200,
                            rows: 60,
                        })
                        .history(History::Lines(10_000))
                        .on_input(|_| {}),
                )
                .into()
        })
        .size(1500.0, 950.0),
    )
}

/// Full-screen redraw for 10 seconds (`ALU_CELLS_REDRAW_SECONDS`), a frame
/// a vsync: the render times (patch taken plus drawn, UI thread) and the
/// dropped frames at 60 Hz. Reported (§6.7).
fn frame_times_of_a_full_redraw_are_reported() {
    let sender = Rc::new(RefCell::new(None));
    let mut driver = boot(big_app(sender.clone()));
    only(&driver, WidgetKind::CellGrid);
    let sender = sender.borrow().clone().expect("the grid's sender");
    let seconds = std::env::var("ALU_CELLS_REDRAW_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10u64);
    let _ = driver.frame_times().unwrap();
    let (stop, writer) = paced_writer(sender);
    let started = Instant::now();
    let mut times = Vec::new();
    while started.elapsed() < Duration::from_secs(seconds) {
        driver.pump(Duration::from_millis(500));
        times.extend(driver.frame_times().unwrap());
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let frame = writer.join().unwrap();
    assert!(times.len() > 10, "frames were drawn");
    let mut render: Vec<Duration> = times.iter().map(|t| t.render).collect();
    render.sort();
    let at = |p: f64| render[((render.len() - 1) as f64 * p) as usize];
    let mut dropped = 0;
    for pair in times.windows(2) {
        let gap = pair[1].presented.saturating_sub(pair[0].presented);
        dropped += (gap.as_secs_f64() / (1.0 / 60.0)).round().max(1.0) as u64 - 1;
    }
    let expected = (started.elapsed().as_secs_f64() * 60.0) as u64;
    println!(
        "full redraw 200x60: {} frames drawn of {frame} written in {:?}; render median {:?}, p95 {:?}, max {:?}; dropped {dropped} of {expected} vsyncs ({:.2}%); load {}",
        times.len(),
        started.elapsed(),
        at(0.5),
        at(0.95),
        render.last().unwrap(),
        dropped as f64 * 100.0 / expected.max(1) as f64,
        load()
    );
}

/// A writer on another thread as fast as it can go, each frame numbered in
/// the corner: how often the number on screen changes (reported, §6.7).
fn a_fast_writer_shows_its_frame_number_often() {
    let sender = Rc::new(RefCell::new(None));
    let mut driver = boot(big_app(sender.clone()));
    let id = only(&driver, WidgetKind::CellGrid);
    let sender = sender.borrow().clone().expect("the grid's sender");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut frame = 0;
            let started = Instant::now();
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                frame += 1;
                sender.update(|f| full_screen(f, frame));
            }
            (frame, started.elapsed())
        })
    };
    let _ = driver.presented(id).unwrap();
    let started = Instant::now();
    let mut frames = Vec::new();
    while started.elapsed() < Duration::from_secs(5) {
        driver.pump(Duration::from_millis(100));
        frames.extend(driver.presented(id).unwrap());
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let (written, took) = writer.join().unwrap();
    let numbers: Vec<String> = frames
        .iter()
        .filter_map(|f| f.rows.first())
        .map(|r| r.title.chars().take(7).collect())
        .collect();
    let changes = numbers.windows(2).filter(|w| w[0] != w[1]).count();
    let rate = changes as f64 / started.elapsed().as_secs_f64();
    let cells = written as f64 * 200.0 * 60.0 / took.as_secs_f64();
    println!(
        "fast writer: {written} frames written ({:.1} M cells/s); {} frames drawn; the corner changed {changes} times, {rate:.1} a second; load {}",
        cells / 1e6,
        frames.len(),
        load()
    );
    assert!(changes > 0, "the screen followed the writer");
}

/// Ten minutes of full redraw (`ALU_CELLS_SOAK_SECONDS`, default 600; set
/// `ALU_CELLS_SOAK=1` to run it): the resident set after the first minute
/// and at the end must not grow by 5 MB.
fn memory_soak_of_full_redraw() {
    if std::env::var_os("ALU_CELLS_SOAK").is_none() {
        println!("memory soak: skipped (set ALU_CELLS_SOAK=1)");
        return;
    }
    let seconds = std::env::var("ALU_CELLS_SOAK_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(600u64);
    let sender = Rc::new(RefCell::new(None));
    let mut driver = boot(big_app(sender.clone()));
    let id = only(&driver, WidgetKind::CellGrid);
    let sender = sender.borrow().clone().expect("the grid's sender");
    let (stop, writer) = paced_writer(sender);
    let started = Instant::now();
    let mut first_minute = None;
    let minute = Duration::from_secs(seconds.min(60));
    let mut samples = Vec::new();
    while started.elapsed() < Duration::from_secs(seconds) {
        driver.pump(Duration::from_millis(500));
        // The driver's own records grow with every frame until read: the
        // presented frames, the frame times and the log of every event it
        // delivered (the core's frame timer ticks 60 times a second).
        // They are the test's, not the grid's.
        let _ = driver.presented(id).unwrap();
        let _ = driver.frame_times().unwrap();
        driver.clear_events();
        if first_minute.is_none() && started.elapsed() >= minute {
            first_minute = Some(resident());
        }
        if samples.len() < (started.elapsed().as_secs() / 60) as usize + 1 {
            samples.push((resident(), live_heap()));
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let frame = writer.join().unwrap();
    let first = first_minute.unwrap_or_else(resident);
    let end = resident();
    let grown = end.saturating_sub(first);
    println!(
        "memory soak: {seconds} s, {frame} frames; resident after the first minute {:.1} MB, at the end {:.1} MB, grown {:.2} MB; a minute apart (resident, malloc'd and in use) MB: {:?}; load {}",
        first as f64 / 1e6,
        end as f64 / 1e6,
        grown as f64 / 1e6,
        samples
            .iter()
            .map(|(r, h)| (*r / 1_000_000, *h as f64 / 1e6))
            .map(|(r, h)| format!("{r}/{h:.1}"))
            .collect::<Vec<_>>(),
        load()
    );
    assert!(grown < 5_000_000, "memory grew {grown} bytes");
}

/// The machine's load averages, which the reported numbers depend on.
fn load() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .map(|s| s.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

/// This process's resident set in bytes (`VmRSS`).
/// The bytes malloc has handed out and not had back (glibc's `mallinfo2`):
/// what the program holds, without the freed memory malloc keeps.
fn live_heap() -> usize {
    // SAFETY: `mallinfo2` only reads the allocator's counters.
    let info = unsafe { libc::mallinfo2() };
    info.uordblks + info.hblkhd
}

fn resident() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|kb| kb.parse::<u64>().ok())
        })
        .map_or(0, |kb| kb * 1024)
}
