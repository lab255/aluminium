//! Native tests of the cell grid on Win32 (W6-J, WAVE6.md §6.5, §6.7,
//! §6.8, §6.9, §9.7).
//!
//! Input goes through the platform's message delivery: key presses are
//! `WM_KEYDOWN`s posted to the grid with the held keys in the thread's key
//! state, so the message loop's dispatch, the keyboard layout (a real one,
//! loaded for the test: US International for dead keys, German for AltGr)
//! and `TranslateMessage` do the rest; the IME's messages are posted as an
//! IME posts them, its strings read from the driver's script where
//! `ImmGetCompositionStringW` would read the IME's; the wheel is a
//! `WM_MOUSEWHEEL` posted to the window under the pointer; the scroll
//! indicator and selections are dragged with the mouse's messages; UI
//! Automation is a client's (`IUIAutomation`), as Narrator reads it.
//!
//! Each test that drives input first proves the input reached the grid (a
//! key or wheel message counted by the grid's window, an event recorded,
//! the view moved), so a path that silently goes nowhere fails rather than
//! passing on nothing.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use aluminium_core::cells::CellWidth;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, PresentedFrame};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{CursorShape, Event, Underline, WidgetId, WidgetKind, WindowId};

use super::super::driver::Win32TestDriver;
use super::super::tests::{nth, serial, start, SETTLE};
use super::driver::VkPress;

use windows::core::{BSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationScrollPattern,
    IUIAutomationTextPattern, IUIAutomationTextRange, IUIAutomationValuePattern,
    TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start, TextUnit_Line,
    UIA_DocumentControlTypeId, UIA_ScrollPatternId, UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::Ime::ImmGetContext;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ActivateKeyboardLayout, GetKeyboardLayout, LoadKeyboardLayoutW, UnloadKeyboardLayout,
    ACTIVATE_KEYBOARD_LAYOUT_FLAGS, HKL, KLF_ACTIVATE, VK_DOWN, VK_ESCAPE, VK_OEM_7, VK_RETURN,
    VK_TAB, VK_UP,
};

const W: WindowId = WindowId(1);
const SHORT: Duration = Duration::from_millis(150);

// ---------------------------------------------------------------------------
// Helpers

fn only_grid(driver: &Win32TestDriver) -> WidgetId {
    let id = nth(driver, WidgetKind::CellGrid, 0);
    assert!(driver.is_native_cells(id), "the grid is the native one");
    id
}

fn pump_until(
    driver: &mut Win32TestDriver,
    max: Duration,
    mut done: impl FnMut(&mut Win32TestDriver) -> bool,
) -> bool {
    let deadline = Instant::now() + max;
    loop {
        if done(driver) {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        driver.pump(Duration::from_millis(20));
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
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
) -> (Win32TestDriver, WidgetId) {
    let mut driver = start(console_app(heard, grid));
    let id = only_grid(&driver);
    driver.focus_cells(id).expect("the grid takes the focus");
    driver.pump(SHORT);
    assert_eq!(driver.focused(), Some(id), "the grid has the focus");
    driver.record_cells_events(id).unwrap();
    assert_eq!(heard.program(), ["focus:true"]);
    (driver, id)
}

/// Press `press` in grid `id`, first proving the press reached the grid's
/// window.
fn press(driver: &mut Win32TestDriver, id: WidgetId, press: VkPress) {
    let before = driver.cells_keys_seen(id).unwrap();
    driver.press_cells_vk(id, press).unwrap();
    driver.pump(SHORT);
    assert_eq!(
        driver.cells_keys_seen(id).unwrap(),
        before + 1,
        "the press {press:?} reached the grid's window"
    );
}

fn vk(vk: u16) -> VkPress {
    VkPress::plain(vk)
}

fn with_mods(vk: u16, shift: bool, ctrl: bool, alt: bool) -> VkPress {
    VkPress {
        vk,
        shift,
        ctrl,
        alt,
        altgr: false,
    }
}

/// The events the grid sent since the last call, as short strings.
fn sent(driver: &mut Win32TestDriver, id: WidgetId) -> Vec<String> {
    driver
        .take_cells_events(id)
        .unwrap()
        .into_iter()
        .filter_map(|event| {
            Some(match event {
                Event::CellText { text, .. } => format!("text {text:?}"),
                Event::CellComposition { text, caret, .. } => format!("compose {text:?} {caret}"),
                Event::KeyDown { key, modifiers, .. } if modifiers.is_empty() => {
                    format!("key {key:?}")
                }
                Event::KeyDown { key, modifiers, .. } => format!("key {modifiers:?}+{key:?}"),
                Event::CellScrolled { .. } => "scrolled".to_string(),
                // The pointer's own events are not what these tests count.
                Event::Pointer(_) => return None,
                other => format!("{other:?}"),
            })
        })
        .collect()
}

/// A keyboard layout loaded and made this thread's for the test, the old
/// one put back after.
struct Layout {
    old: HKL,
    new: HKL,
}

impl Layout {
    /// `klid`: the layout's identifier ("00020409" US International,
    /// "00000407" German).
    fn load(klid: &str) -> Layout {
        let wide: Vec<u16> = klid.encode_utf16().chain([0]).collect();
        // SAFETY: a valid NUL-terminated layout id; the layout is unloaded
        // in the drop.
        unsafe {
            let old = GetKeyboardLayout(0);
            let new = LoadKeyboardLayoutW(PCWSTR(wide.as_ptr()), KLF_ACTIVATE)
                .unwrap_or_else(|e| panic!("the keyboard layout {klid} loads: {e}"));
            assert_eq!(GetKeyboardLayout(0), new, "the layout {klid} is active");
            Layout { old, new }
        }
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        // SAFETY: layouts of this thread.
        unsafe {
            let _ = ActivateKeyboardLayout(self.old, ACTIVATE_KEYBOARD_LAYOUT_FLAGS(0));
            if self.new != self.old {
                let _ = UnloadKeyboardLayout(self.new);
            }
        }
    }
}

/// A console of 40 columns with a history of 10,000 lines.
struct Writer {
    driver: Win32TestDriver,
    id: WidgetId,
    sender: CellGridSender,
    handle: CellGridHandle,
}

fn writer_with(rows: u16, columns: u16, grid: impl Fn(CellGrid) -> CellGrid + 'static) -> Writer {
    let out: Rc<RefCell<Option<CellGridHandle>>> = Rc::default();
    let handle_out = out.clone();
    let width = (f32::from(columns) * 9.0 + 60.0).max(420.0);
    let height = (f32::from(rows) * 20.0 + 60.0).max(320.0);
    let driver = start(
        App::new().window(
            Window::new("Writer", move || {
                let handle = CellGridHandle::new();
                *handle_out.borrow_mut() = Some(handle.clone());
                Column::new()
                    .padding(8.0)
                    .child(
                        grid(
                            CellGrid::new(&handle)
                                .label("output")
                                .size(GridSize::Fixed { columns, rows })
                                .history(History::Lines(10_000))
                                .cursor_blink(CursorBlink::Always),
                        )
                        .on_input(|_| {}),
                    )
                    .into()
            })
            .size(width, height),
        ),
    );
    let id = only_grid(&driver);
    let handle = out.borrow().clone().expect("the grid's handle");
    Writer {
        driver,
        id,
        sender: handle.sender(),
        handle,
    }
}

fn writer(rows: u16) -> Writer {
    writer_with(rows, 40, |g| g)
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

/// Every row of every frame shows its line, `Ln` on line `n`, the rows
/// one line apart top to bottom.
fn assert_frames_show_their_lines(frames: &[PresentedFrame]) -> usize {
    let mut rows = 0;
    for (n, frame) in frames.iter().enumerate() {
        for pair in frame.rows.windows(2) {
            assert_eq!(pair[1].index, pair[0].index + 1, "frame {n}: rows in order");
            assert!(
                (pair[1].y - pair[0].y - f64::from(pair[0].height)).abs() < 0.01,
                "frame {n}: rows one height apart: {:?}",
                frame.rows
            );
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
    rows
}

// ---------------------------------------------------------------------------
// UI Automation, as a client

struct Client {
    /// Kept alive while its elements are used.
    _automation: IUIAutomation,
    element: IUIAutomationElement,
    text: IUIAutomationTextPattern,
}

fn client(driver: &mut Win32TestDriver, id: WidgetId) -> Client {
    driver.a11y_tree().expect("UI Automation dump");
    let hwnd = driver.cells_hwnd(id).unwrap();
    // SAFETY: COM on this thread (the driver initialized it); calls on
    // live objects.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let element = automation.ElementFromHandle(hwnd).unwrap();
        let text: IUIAutomationTextPattern =
            element.GetCurrentPatternAs(UIA_TextPatternId).unwrap();
        Client {
            _automation: automation,
            element,
            text,
        }
    }
}

impl Client {
    fn document(&self) -> IUIAutomationTextRange {
        // SAFETY: a call on a live pattern.
        unsafe { self.text.DocumentRange().unwrap() }
    }

    fn whole(&self) -> String {
        // SAFETY: a call on a live range.
        unsafe { self.document().GetText(-1).unwrap().to_string() }
    }

    fn value(&self) -> String {
        // SAFETY: calls on a live element.
        unsafe {
            let value: IUIAutomationValuePattern = self
                .element
                .GetCurrentPatternAs(UIA_ValuePatternId)
                .unwrap();
            value.CurrentValue().unwrap().to_string()
        }
    }

    /// The selection's ranges' text (the caret's empty range when nothing
    /// is selected).
    fn selection(&self) -> Vec<String> {
        // SAFETY: calls on live objects.
        unsafe {
            let ranges = self.text.GetSelection().unwrap();
            (0..ranges.Length().unwrap())
                .map(|i| {
                    ranges
                        .GetElement(i)
                        .unwrap()
                        .GetText(-1)
                        .unwrap()
                        .to_string()
                })
                .collect()
        }
    }

    /// The last line, as §6.8's sequence finds it: the document range, an
    /// empty range at its end, expanded to its line.
    fn last_line(&self) -> IUIAutomationTextRange {
        // SAFETY: calls on live ranges.
        unsafe {
            let document = self.document();
            let range = document.Clone().unwrap();
            range
                .MoveEndpointByRange(
                    TextPatternRangeEndpoint_Start,
                    &document,
                    TextPatternRangeEndpoint_End,
                )
                .unwrap();
            range.ExpandToEnclosingUnit(TextUnit_Line).unwrap();
            range
        }
    }
}

fn range_text(range: &IUIAutomationTextRange) -> String {
    // SAFETY: a call on a live range.
    unsafe { range.GetText(-1).unwrap().to_string() }
}

/// The rectangles of a range (screen pixels).
fn rectangles(range: &IUIAutomationTextRange) -> Vec<[f64; 4]> {
    use windows::Win32::System::Ole::{SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetUBound};
    // SAFETY: the array UI Automation returned, read in bounds and freed.
    unsafe {
        let array = range.GetBoundingRectangles().unwrap();
        if array.is_null() {
            return Vec::new();
        }
        let upper = SafeArrayGetUBound(array, 1).unwrap_or(-1);
        let mut values = Vec::new();
        for i in 0..=upper {
            let mut v = 0f64;
            SafeArrayGetElement(array, &i, (&mut v as *mut f64).cast()).unwrap();
            values.push(v);
        }
        let _ = SafeArrayDestroy(array);
        values.chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect()
    }
}

fn screen_rect(hwnd: HWND) -> RECT {
    super::super::tests::screen_rect(hwnd)
}

// ---------------------------------------------------------------------------
// Keys (§6.4, §6.9)

/// Real key presses through the layout and `TranslateMessage`: letters
/// are `WM_CHAR` text (one `CellText` each); Return, Escape, an arrow and
/// Tab are no text, so they go on to the core, which gives them to the
/// program (step 7); the default and cancel buttons do not fire.
#[test]
fn keys_plain_typing_is_text_and_return_is_the_programs() {
    let _serial = serial();
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    press(&mut driver, id, vk(u16::from(b'L')));
    // The press reached the grid before anything else is asserted.
    assert_eq!(sent(&mut driver, id), ["text \"l\""], "a press reached it");
    press(
        &mut driver,
        id,
        with_mods(u16::from(b'S'), true, false, false),
    );
    press(&mut driver, id, vk(VK_RETURN.0));
    press(&mut driver, id, vk(VK_ESCAPE.0));
    press(&mut driver, id, vk(VK_UP.0));
    press(&mut driver, id, vk(VK_TAB.0));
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
    assert_eq!(driver.focused(), Some(id), "Tab is the program's");
    assert!(driver.take_error().is_none());
}

/// AltGr on the German layout: AltGr-Q is @. It is the layout's text
/// (step 1), one `CellText`; the program hears no key, and the window's
/// Ctrl-Alt equivalents nothing.
#[test]
fn keys_altgr_text_is_the_layouts() {
    let _serial = serial();
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    let _layout = Layout::load("00000407");
    press(
        &mut driver,
        id,
        VkPress {
            altgr: true,
            ..vk(u16::from(b'Q'))
        },
    );
    assert_eq!(sent(&mut driver, id), ["text \"@\""]);
    assert_eq!(heard.program(), ["text:@"]);
    assert_eq!(heard.window(), "");
    // The same key with Control alone is the program's key.
    press(
        &mut driver,
        id,
        with_mods(u16::from(b'Q'), false, true, false),
    );
    let keys = sent(&mut driver, id);
    assert_eq!(keys.len(), 1, "{keys:?}");
    assert!(
        keys[0].starts_with("key ") && keys[0].contains("'q'"),
        "{keys:?}"
    );
}

/// The US International layout's dead key: the apostrophe marks its accent
/// (`WM_DEADCHAR`, the marked text drawn at the cursor), then e commits é
/// (`WM_CHAR`). One `CellText`, the composition before it and its end
/// after it; the program hears é once and no key.
#[test]
fn keys_a_dead_key_and_its_letter_are_one_text() {
    let _serial = serial();
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    let _layout = Layout::load("00020409");
    press(&mut driver, id, vk(VK_OEM_7.0));
    let marked = driver.cells_marked_text(id).unwrap();
    let accent = marked.clone().expect("the dead key's accent is marked");
    assert_eq!(accent.chars().count(), 1, "{accent:?}");
    press(&mut driver, id, vk(u16::from(b'E')));
    assert_eq!(
        sent(&mut driver, id),
        [
            format!("compose {accent:?} 1"),
            "text \"é\"".to_string(),
            "compose \"\" 0".to_string()
        ]
    );
    assert_eq!(heard.program(), ["text:é"]);
    assert_eq!(heard.window(), "");
    assert_eq!(driver.cells_marked_text(id).unwrap(), None);
    // A dead key and then a key that is no text: the accent goes, and the
    // key goes on to the program.
    press(&mut driver, id, vk(VK_OEM_7.0));
    press(&mut driver, id, vk(VK_DOWN.0));
    assert_eq!(
        sent(&mut driver, id),
        [
            format!("compose {accent:?} 1"),
            "compose \"\" 0".to_string(),
            "key ArrowDown".to_string()
        ]
    );
    assert_eq!(heard.program(), ["ArrowDown"]);
    // The layout holds no accent any more: e is e.
    press(&mut driver, id, vk(u16::from(b'E')));
    assert_eq!(sent(&mut driver, id), ["text \"e\""]);
}

/// A Japanese IME: the composition starts and marks かな, the user's Return
/// goes to the IME (as every key does while it composes), which commits
/// 仮名. One `CellText`, then the composition's end; the program hears the
/// text and no Return, the default button does not fire, and the candidate
/// window was put at the cursor's cell. Return after it is the program's.
#[test]
fn keys_a_japanese_commit_with_return_is_one_text_and_no_return() {
    let _serial = serial();
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    driver.script_cells_ime(id, true).unwrap();
    driver.press_cells_ime_key(id).unwrap();
    driver.compose_cells(id, "かな").unwrap();
    assert_eq!(sent(&mut driver, id), ["compose \"かな\" 2"]);
    assert_eq!(
        driver.cells_marked_text(id).unwrap().as_deref(),
        Some("かな")
    );
    // The candidate window is below the cursor's cell, after the marked
    // text (two wide characters: four cells after column 2).
    let (cw, ch, _) = driver.cells_cell_px(id).unwrap();
    let cell = driver.cells_candidates(id).unwrap().expect("placed");
    assert_eq!((cell.left, cell.right - cell.left), ((2 + 4) * cw, cw));
    assert_eq!(cell.bottom - cell.top, ch);
    press(&mut driver, id, vk(VK_RETURN.0));
    assert_eq!(
        sent(&mut driver, id),
        Vec::<String>::new(),
        "Return was the IME's"
    );
    driver.commit_cells(id, "仮名").unwrap();
    assert_eq!(sent(&mut driver, id), ["text \"仮名\"", "compose \"\" 0"]);
    assert_eq!(heard.program(), ["text:仮名"]);
    assert_eq!(heard.window(), "", "the default button did not fire");
    press(&mut driver, id, vk(VK_RETURN.0));
    assert_eq!(sent(&mut driver, id), ["key Enter"]);
    assert_eq!(heard.program(), ["Enter"]);
    assert_eq!(heard.window(), "");
}

/// Escape that cancels a composition: it goes to the IME, which empties
/// the composition: one empty `CellComposition`; the program does not get
/// the Escape and the cancel button does not fire.
#[test]
fn keys_escape_that_cancels_a_composition_reaches_no_one() {
    let _serial = serial();
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    driver.script_cells_ime(id, true).unwrap();
    driver.compose_cells(id, "k").unwrap();
    press(&mut driver, id, vk(VK_ESCAPE.0));
    driver.cancel_cells(id).unwrap();
    assert_eq!(sent(&mut driver, id), ["compose \"k\" 1", "compose \"\" 0"]);
    assert_eq!(heard.program(), Vec::<String>::new());
    assert_eq!(heard.window(), "", "the cancel button did not fire");
    assert_eq!(driver.cells_marked_text(id).unwrap(), None);
}

/// The focus leaves during a composition: the grid cancels the IME's
/// composition (`CPS_CANCEL`), drops the marked text with one empty
/// `CellComposition`, and nothing is committed to the program.
#[test]
fn keys_a_composition_when_the_focus_leaves_is_dropped() {
    let _serial = serial();
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    driver.script_cells_ime(id, true).unwrap();
    driver.compose_cells(id, "k").unwrap();
    assert_eq!(sent(&mut driver, id), ["compose \"k\" 1"]);
    let resets = driver.cells_ime_resets(id).unwrap();
    let other = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(other, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(other));
    assert_eq!(sent(&mut driver, id), ["compose \"\" 0"]);
    assert_eq!(heard.program(), ["focus:false"], "nothing committed");
    assert!(driver.cells_ime_resets(id).unwrap() > resets, "reset");
    let script = driver.cells_ime_script(id).unwrap().unwrap();
    assert_eq!(script.cancels, 1, "the IME was told to cancel");
    assert_eq!(driver.cells_marked_text(id).unwrap(), None);
    assert_eq!(heard.window(), "");
}

/// A press the IME takes without any text or composition (`VK_PROCESSKEY`,
/// an IME's own shortcut): it ends at step 1. Nothing goes to the core,
/// the program, or the window's default button. The same key, not taken,
/// is the program's.
#[test]
fn keys_a_press_the_input_method_takes_reaches_no_one() {
    let _serial = serial();
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    let before = driver.cells_keys_seen(id).unwrap();
    driver.press_cells_ime_key(id).unwrap();
    driver.pump(SHORT);
    assert_eq!(
        driver.cells_keys_seen(id).unwrap(),
        before + 1,
        "it arrived"
    );
    assert_eq!(sent(&mut driver, id), Vec::<String>::new());
    assert_eq!(heard.program(), Vec::<String>::new());
    assert_eq!(heard.window(), "", "the default button did not fire");
    press(&mut driver, id, vk(VK_RETURN.0));
    assert_eq!(sent(&mut driver, id), ["key Enter"]);
    assert_eq!(heard.program(), ["Enter"]);
}

/// Step 4 on Windows: Ctrl-Shift-A selects all and Ctrl-Shift-C copies,
/// both the grid's; Ctrl-Shift-V pastes what was copied (the core asks
/// with `PasteCells`, the backend answers with the clipboard), so the
/// window's Ctrl-Shift-V button does not fire. Ctrl with a letter is the
/// program's (step 7).
#[test]
fn keys_ctrl_shift_keys_are_the_grids_and_ctrl_letters_the_programs() {
    let _serial = serial();
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    let both = |c: u8| with_mods(u16::from(c), true, true, false);
    press(&mut driver, id, both(b'A'));
    assert!(
        !driver.cells(id).unwrap().selection.is_empty(),
        "Ctrl-Shift-A selected all"
    );
    press(&mut driver, id, both(b'C'));
    assert_eq!(
        driver.clipboard_text().unwrap().as_deref(),
        Some("$"),
        "Ctrl-Shift-C copied"
    );
    press(&mut driver, id, both(b'V'));
    driver.pump(SHORT);
    assert_eq!(heard.program(), ["paste:$"], "the grid pasted");
    assert_eq!(heard.window(), "", "the window's shortcut did not fire");
    press(
        &mut driver,
        id,
        with_mods(u16::from(b'D'), false, true, false),
    );
    assert_eq!(
        heard.program(),
        [format!("{:?}+Character('d')", Modifiers::CONTROL)]
    );
}

/// A read-only grid has no IME (no input context) and takes no text: a
/// letter goes to the core as a key (nothing to the program), nothing is
/// composed, and the driver refuses to compose in it.
#[test]
fn keys_a_read_only_grid_skips_the_input_method() {
    let _serial = serial();
    let handle = CellGridHandle::new();
    let grid = handle.clone();
    let mut driver = start(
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
    let id = only_grid(&driver);
    handle.update(|f| {
        f.put(0, 0, "read only", CellStyle::new());
    });
    let hwnd = driver
        .focus_cells(id)
        .expect("a read-only grid takes focus");
    // SAFETY: a plain query of a live window's input context.
    let context = unsafe { ImmGetContext(hwnd) };
    assert!(context.0.is_null(), "a read-only grid has no input context");
    driver.record_cells_events(id).unwrap();
    press(&mut driver, id, vk(u16::from(b'Q')));
    let events = sent(&mut driver, id);
    assert!(
        events
            .iter()
            .all(|e| !e.starts_with("text") && !e.starts_with("compose")),
        "no text: {events:?}"
    );
    assert!(!events.is_empty(), "the press reached the grid as a key");
    assert!(driver.compose_cells(id, "x").is_err(), "no composition");
    assert_eq!(
        driver.cells(id).unwrap().cursor,
        None,
        "a read-only grid shows no cursor"
    );
}

/// A real primary click in the grid gives it the focus, and the core hears
/// it (the program gets `Focus(true)`); a drag selects, and the selection
/// is the core's.
#[test]
fn a_click_focuses_the_grid_and_a_drag_selects() {
    let _serial = serial();
    let heard = Heard::default();
    let mut driver = start(console_app(&heard, |g| g));
    let id = only_grid(&driver);
    let other = nth(&driver, WidgetKind::TextInput, 0);
    driver.perform(other, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(other));
    heard.program();
    driver
        .drag_cells(id, (5, 2), None, Modifiers::NONE)
        .unwrap();
    driver.pump(SHORT);
    assert_eq!(driver.focused(), Some(id), "the click focused the grid");
    assert_eq!(heard.program(), ["focus:true"]);
    driver
        .drag_cells(id, (0, 0), Some((1, 0)), Modifiers::NONE)
        .unwrap();
    driver.pump(SHORT);
    let selection = driver.cells(id).unwrap().selection;
    assert!(!selection.is_empty(), "the drag selected");
    assert_eq!(selection[0].row, 0);
    assert!(driver.take_error().is_none());
}

/// The owner's ruling: an interactive grid shows a block cursor that
/// blinks (`CursorBlink::Platform`, the system's caret blink time) while
/// it has the focus; a read-only grid shows none.
#[test]
fn an_interactive_grid_blinks_a_block_and_a_read_only_one_shows_none() {
    let _serial = serial();
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    // The runner turns animations off (Reduce Motion), which stops the
    // blink as it should: the default environment has them on.
    driver.simulate_environment(Some(aluminium_core::Environment::default()));
    driver.pump(SETTLE);
    let cursor = driver.cells(id).unwrap().cursor.expect("a cursor");
    assert!(cursor.blink, "a focused interactive grid's cursor blinks");
    assert_eq!(cursor.shape, CursorShape::Block);
    let (cw, ch, _) = driver.cells_cell_px(id).unwrap();
    let (x, y) = (2 * cw + cw / 2, ch / 2);
    let mut seen = Vec::new();
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(1600) {
        let (w, _, pixels) = driver.cells_paint(id).unwrap();
        let top = super::read(&driver.session().shared, id, |g| g.row_y(0, ch)).unwrap() as i32;
        let i = (((top + y) as u32 * w + x as u32) * 4) as usize;
        seen.push([pixels[i], pixels[i + 1], pixels[i + 2]]);
        driver.pump(Duration::from_millis(150));
    }
    let changed = seen.windows(2).any(|p| {
        p[0].iter()
            .zip(p[1])
            .any(|(a, b)| (i32::from(*a) - i32::from(b)).abs() > 60)
    });
    assert!(changed, "the cursor blinked: {seen:?}");
}

// ---------------------------------------------------------------------------
// Accessibility (§6.8)

/// §6.8's Win32 row: over UI Automation the grid is a document (a
/// "terminal") whose text pattern's document range, value, lines,
/// selection and bounds are one text: the published text (`cell_text`
/// gives its visible part), history too, lines joined with `\n`. The
/// sequence: the document range, a range moved to the last line and its
/// text, `Select` on it, and the selection changes to it.
#[test]
fn a11y_is_a_terminal_whose_text_lines_selection_and_bounds_agree() {
    let _serial = serial();
    let mut w = writer(4);
    let mut line = 0;
    w.handle.update(|f| write_lines(f, &mut line, 10));
    w.driver.pump(SETTLE);
    let c = client(&mut w.driver, w.id);
    // SAFETY: calls on a live element.
    let (kind, localized) = unsafe {
        (
            c.element.CurrentControlType().unwrap(),
            c.element.CurrentLocalizedControlType().unwrap().to_string(),
        )
    };
    assert_eq!(kind, UIA_DocumentControlTypeId);
    assert_eq!(localized, "terminal");
    let expected: Vec<String> = (0..10).map(|n| format!("L{n}")).collect();
    let whole = c.whole();
    assert_eq!(whole, expected.join("\n"), "the whole text, history too");
    assert_eq!(c.value(), whole, "the value is the whole text");
    let visible = w.driver.cell_text(w.id).unwrap();
    assert!(whole.ends_with(&visible), "{visible:?} ends {whole:?}");
    let last = c.last_line();
    assert_eq!(range_text(&last), "L9");
    // Its bounds are the grid's last row.
    let hwnd = w.driver.cells_hwnd(w.id).unwrap();
    let grid = screen_rect(hwnd);
    let rects = rectangles(&last);
    assert_eq!(rects.len(), 1, "{rects:?}");
    let [x, y, width, height] = rects[0];
    let (cw, ch, _) = w.driver.cells_cell_px(w.id).unwrap();
    assert_eq!((x as i32, width as i32), (grid.left, 2 * cw), "{rects:?}");
    assert_eq!(height as i32, ch);
    assert!(y as i32 + ch <= grid.bottom && y as i32 >= grid.bottom - 2 * ch);
    // No selection: the selection is the caret's empty range.
    assert_eq!(c.selection(), [""]);
    // SAFETY: a call on a live range.
    unsafe { last.Select().unwrap() };
    assert!(pump_until(&mut w.driver, Duration::from_secs(2), |_| c
        .selection()
        == ["L9"]));
    assert_eq!(
        w.handle.selected_text().as_deref(),
        Some("L9"),
        "the core's"
    );
    let spans = w.driver.cells(w.id).unwrap().selection;
    assert_eq!(spans.len(), 1);
    assert_eq!((spans[0].row, spans[0].first, spans[0].count), (3, 0, 2));
}

/// The text (`\n` only at hard line ends) for Appliance's soft-wrap repro
/// (#141): an 84-column grid, a 100-digit number the program wrapped after
/// 84 characters. The document range, the value, the line ranges and a
/// selection of both rows all hold the 100 digits with no `\n`, as Copy
/// gives them.
#[test]
fn a11y_a_soft_wrap_has_no_line_break_anywhere_in_the_text() {
    let _serial = serial();
    let mut w = writer_with(4, 84, |g| g);
    let digits: String = (0..100)
        .map(|i| char::from(b'0' + (i % 10) as u8))
        .collect();
    w.handle.update(|f| {
        f.put(0, 0, &digits[..84], CellStyle::new());
        f.wrapped(0, true);
        f.put(1, 0, &digits[84..], CellStyle::new());
        f.put(2, 0, "$", CellStyle::new());
        f.cursor(Some(CellCursor::new(2, 1)));
    });
    w.driver.pump(SETTLE);
    let c = client(&mut w.driver, w.id);
    let whole = c.whole();
    assert_eq!(
        whole,
        format!("{digits}\n$\n"),
        "the empty fourth row is a line"
    );
    assert_eq!(c.value(), whole);
    // SAFETY: calls on live ranges.
    unsafe {
        let range = c.document();
        range
            .MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                &range,
                TextPatternRangeEndpoint_Start,
            )
            .unwrap();
        range.ExpandToEnclosingUnit(TextUnit_Line).unwrap();
        let first = range_text(&range);
        assert!(!first.contains('\n') || first.trim_end_matches('\n') == digits);
        // Both rows: a range of the 100 digits, selected.
        range
            .MoveEndpointByUnit(
                TextPatternRangeEndpoint_End,
                windows::Win32::UI::Accessibility::TextUnit_Character,
                100 - first.chars().count() as i32,
            )
            .unwrap();
        let both = range.Clone().unwrap();
        both.MoveEndpointByRange(
            TextPatternRangeEndpoint_Start,
            &c.document(),
            TextPatternRangeEndpoint_Start,
        )
        .unwrap();
        let text = range_text(&both);
        assert_eq!(text, digits, "no \\n at the soft wrap");
        // Two rows: two rectangles.
        assert_eq!(rectangles(&both).len(), 2);
        both.Select().unwrap();
    }
    assert!(pump_until(&mut w.driver, Duration::from_secs(2), |_| c
        .selection()
        == [digits.clone()]));
    assert_eq!(
        w.handle.selected_text(),
        Some(digits.clone()),
        "Copy gives the same text"
    );
}

/// Ask `query` and time it.
fn timed<T>(query: impl FnOnce() -> T) -> (T, Duration) {
    let started = Instant::now();
    let out = query();
    (out, started.elapsed())
}

/// The median and the worst of `times`.
fn median_worst(times: &mut [Duration]) -> (Duration, Duration) {
    times.sort();
    (times[times.len() / 2], *times.last().unwrap())
}

/// §6.8's sequence at the history's default maximum (10,000 lines) under a
/// 24-row screen of 200-column lines, while a writer on another thread
/// holds the grid's lock for 200 ms: the document range, a range moved to
/// the last line and its text, the length of the whole text, `Select` and
/// the selection it makes. Five rounds, each the first queries of a newly
/// published text: each query's median under 20 ms and worst under 60 ms.
#[test]
fn a11y_of_a_full_history_answers_quickly_while_a_writer_holds_the_lock() {
    let _serial = serial();
    let handle = CellGridHandle::new();
    let grid = handle.clone();
    let mut driver = start(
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
            .size(900.0, 600.0),
        ),
    );
    let id = only_grid(&driver);
    let line_text = |n: u64| {
        let head = format!("L{n} ");
        let fill: String = (0..200 - head.len())
            .map(|i| (b'a' + ((n as usize + i) % 26) as u8) as char)
            .collect();
        head + &fill
    };
    let mut written = 0u64;
    let write = |f: &mut GridFrame<'_>, written: &mut u64, count: u64| {
        let rows = f.size().rows;
        for _ in 0..count {
            let row = if *written < u64::from(rows) {
                *written as u16
            } else {
                f.scroll(0..rows, 1);
                rows - 1
            };
            f.put(row, 0, &line_text(*written), CellStyle::new());
            *written += 1;
        }
    };
    handle.update(|f| write(f, &mut written, 10_000 + 24 + 50));
    driver.pump(SETTLE);
    let c = client(&mut driver, id);
    let (whole, first) = timed(|| c.whole());
    println!(
        "a11y, full history, first query ever (makes the history's text): {:.1} ms",
        ms(first)
    );
    let lines = 10_024usize;
    assert_eq!(whole.chars().count(), lines * 201 - 1, "the whole text");
    drop(whole);
    let sender = handle.sender();
    let mut times: std::collections::BTreeMap<&str, Vec<Duration>> = Default::default();
    let mut report: Vec<(&str, Duration)> = Vec::new();
    for round in 0..5 {
        handle.update(|f| write(f, &mut written, 1));
        driver.pump(SETTLE);
        let last_text = line_text(written - 1);
        let s = sender.clone();
        let (locked, wait) = mpsc::channel();
        let writer = std::thread::spawn(move || {
            s.update(|f| {
                locked.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(200));
                f.put(0, 0, "late", CellStyle::new());
            });
        });
        wait.recv().unwrap();
        let held = Instant::now();
        let mut keep = |what: &'static str, took: Duration| {
            times.entry(what).or_default().push(took);
        };
        let (document, took) = timed(|| c.document());
        keep("DocumentRange", took);
        let (last, took) = timed(|| {
            // SAFETY: calls on live ranges.
            unsafe {
                let range = document.Clone().unwrap();
                range
                    .MoveEndpointByRange(
                        TextPatternRangeEndpoint_Start,
                        &document,
                        TextPatternRangeEndpoint_End,
                    )
                    .unwrap();
                range.ExpandToEnclosingUnit(TextUnit_Line).unwrap();
                range
            }
        });
        keep("move to the last line", took);
        let (text, took) = timed(|| range_text(&last));
        keep("GetText of the last line", took);
        assert_eq!(text, last_text);
        // SAFETY: a call on a live range.
        let (_, took) = timed(|| unsafe { last.Select().unwrap() });
        keep("Select", took);
        let (rects, took) = timed(|| rectangles(&last));
        keep("GetBoundingRectangles", took);
        assert_eq!(rects.len(), 1);
        assert!(
            held.elapsed() < Duration::from_millis(200),
            "round {round} ran while the lock was held ({:?})",
            held.elapsed()
        );
        writer.join().unwrap();
        // The whole text (2 MB) is a copy as long as the history:
        // reported, not held to the budget (as GTK reports its 2 MB over
        // D-Bus).
        let (count, took) = timed(|| c.whole().len());
        report.push(("GetText of the document (2 MB), reported", took));
        assert!(count > 2_000_000);
        let (count, took) = timed(|| c.value().len());
        report.push(("Value (2 MB), reported", took));
        assert!(count > 2_000_000);
        // The selection the core made from `Select`.
        driver.pump(SHORT);
        let (selection, took) = timed(|| c.selection());
        keep("GetSelection", took);
        assert_eq!(
            selection,
            std::slice::from_ref(&last_text),
            "the selection changed"
        );
    }
    for (what, took) in &report {
        println!("a11y, full history, {what}: {:.2} ms", ms(*took));
    }
    let mut failures = Vec::new();
    for (what, times) in &mut times {
        let (median, worst) = median_worst(times);
        println!(
            "a11y, full history, {what}: median {:.2} ms, worst {:.2} ms of 5 rounds",
            ms(median),
            ms(worst)
        );
        if median >= Duration::from_millis(20) || worst >= Duration::from_millis(60) {
            failures.push(format!("{what}: median {median:?}, worst {worst:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    drop(c);
}

#[windows::core::implement(
    windows::Win32::UI::Accessibility::IUIAutomationNotificationEventHandler
)]
struct Heard5;

/// A notification's text, activity and `NotificationProcessing`.
type Notification = (String, String, i32);

/// What a listener process prints before each notification it hears.
const HEARD: &str = "@heard";

impl windows::Win32::UI::Accessibility::IUIAutomationNotificationEventHandler_Impl for Heard5_Impl {
    fn HandleNotificationEvent(
        &self,
        _sender: windows::core::Ref<IUIAutomationElement>,
        _kind: windows::Win32::UI::Accessibility::NotificationKind,
        processing: windows::Win32::UI::Accessibility::NotificationProcessing,
        display: &BSTR,
        activity: &BSTR,
    ) -> windows::core::Result<()> {
        println!(
            "\n{HEARD}\t{}\t{activity}\t{}",
            processing.0,
            display.to_string().escape_debug()
        );
        Ok(())
    }
}

/// End to end (§6.8): a grid with `Announce::Output` announces new output,
/// and the announcement reaches UI Automation clients as a notification
/// event (`UiaRaiseNotificationEvent`), which Narrator speaks. An
/// `Assertive` message goes before what waits
/// (`NotificationProcessing_ImportantAll`). Each is heard once.
///
/// The listener is another process, as a screen reader is, subscribed
/// before the output: UIA delivers each event twice to a client in the
/// process that raised it. The app runs in a child copy of the test program
/// too, so that what UIA keeps for its clients (a USER object) is not
/// counted by the leak tests of other suites.
#[test]
fn announcements_of_output_reach_ui_automation() {
    match std::env::var(ANNOUNCE_CHILD).as_deref() {
        Ok("app") => return announcements_of_output_reach_ui_automation_here(),
        Ok(_) => return listen_for_notifications(),
        Err(_) => {}
    }
    let _serial = serial();
    let out = announce_child("app").output().expect("the child test runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    println!("{stdout}");
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "the child test failed: {stdout}\n{stderr}"
    );
}

const ANNOUNCE_CHILD: &str = "ALU_CELLS_ANNOUNCE_CHILD";

/// This test alone in a copy of the test program, as `part` of it.
fn announce_child(part: &str) -> std::process::Command {
    let name = "win32::cell_grid::tests::announcements_of_output_reach_ui_automation";
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child
        .args([name, "--exact", "--nocapture", "--test-threads=1"])
        .env(ANNOUNCE_CHILD, part);
    child
}

/// The listener process: prints every notification on the desktop until its
/// standard input closes.
fn listen_for_notifications() {
    use windows::core::Interface;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation8, IUIAutomation5, IUIAutomationNotificationEventHandler, TreeScope_Subtree,
    };
    // SAFETY: COM on this thread, which has no windows; in-process
    // activation and calls on live objects, released before the end.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
        {
            // IUIAutomation5 (notifications) comes from the Windows 8 class.
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap();
            let automation: IUIAutomation5 = automation.cast().unwrap();
            let root = automation.GetRootElement().unwrap();
            let handler: IUIAutomationNotificationEventHandler = Heard5.into();
            automation
                .AddNotificationEventHandler(&root, TreeScope_Subtree, None, &handler)
                .unwrap();
            println!("\n{HEARD}\tready");
            let _ = std::io::stdin().read_line(&mut String::new());
            let _ = automation.RemoveAllEventHandlers();
        }
        CoUninitialize();
    }
}

fn announcements_of_output_reach_ui_automation_here() {
    use std::io::BufRead;
    use std::process::Stdio;
    use windows::Win32::UI::Accessibility::{
        NotificationProcessing_All, NotificationProcessing_ImportantAll,
    };
    let _serial = serial();
    let mut w = writer_with(6, 40, |g| g.announce(Announce::Output));
    let heard = Arc::new(Mutex::new(Vec::<Notification>::new()));
    let (ready_tx, ready) = mpsc::channel();
    let mut listener = announce_child("listener")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the listener runs");
    let lines = std::io::BufReader::new(listener.stdout.take().unwrap()).lines();
    let reader = {
        let heard = heard.clone();
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                let fields: Vec<&str> = line.split('\t').collect();
                match fields[..] {
                    [HEARD, "ready"] => ready_tx.send(()).unwrap(),
                    [HEARD, how, activity, text] => heard.lock().unwrap().push((
                        text.to_string(),
                        activity.to_string(),
                        how.parse().unwrap(),
                    )),
                    _ => {}
                }
            }
        })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while ready.try_recv().is_err() {
        assert!(Instant::now() < deadline, "the listener subscribed");
        w.driver.pump(Duration::from_millis(20));
    }
    w.handle.update(|f| {
        f.put(0, 0, "build finished", CellStyle::new());
    });
    let shared = w.driver.session().shared.clone();
    super::uia::announce(
        &shared,
        Some(WindowId(1)),
        "connection lost",
        AnnouncementPriority::Assertive,
    );
    let said = |heard: &Mutex<Vec<Notification>>| {
        let heard = heard.lock().unwrap();
        ["build finished", "connection lost"]
            .iter()
            .all(|say| heard.iter().any(|(text, ..)| text.contains(say)))
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !said(&heard) && Instant::now() < deadline {
        w.driver.pump(Duration::from_millis(20));
    }
    // Time for a second delivery, if there were one.
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        w.driver.pump(Duration::from_millis(20));
    }
    drop(listener.stdin.take());
    while listener.try_wait().unwrap().is_none() {
        w.driver.pump(Duration::from_millis(20));
    }
    reader.join().unwrap();
    let heard = heard.lock().unwrap().clone();
    println!("UI Automation notifications heard: {heard:?}");
    for (say, processing) in [
        ("build finished", NotificationProcessing_All),
        ("connection lost", NotificationProcessing_ImportantAll),
    ] {
        let times = heard
            .iter()
            .filter(|(text, activity, how)| {
                text.contains(say) && activity == "aluminium.announce" && *how == processing.0
            })
            .count();
        assert_eq!(times, 1, "{say:?} reached UI Automation; heard {heard:?}");
    }
}

// ---------------------------------------------------------------------------
// Scrolling: every path reaches the core (§6.5)

/// 300 lines, written so that line `n` holds `Ln`, followed (at the end).
fn three_hundred_lines() -> Writer {
    let mut w = writer(10);
    let mut line = 0;
    w.handle.update(|f| write_lines(f, &mut line, 300));
    w.driver.pump(SETTLE);
    assert_eq!(w.handle.top_line(), None, "following the output");
    assert_eq!(w.driver.cells(w.id).unwrap().top_line, 290, "at the end");
    let _ = w.driver.presented(w.id).unwrap();
    w.driver.record_cells_events(w.id).unwrap();
    w
}

/// After a scroll by `how`: the grid sent `CellScrolled`, the core's top
/// line is the line at the view's top edge, and the rows drawn are the
/// history's lines.
fn assert_scrolled(w: &mut Writer, how: &str) -> u64 {
    w.driver.pump(SHORT);
    let events = sent(&mut w.driver, w.id);
    assert!(
        events.iter().any(|e| e == "scrolled"),
        "{how}: the core heard the scroll: {events:?}"
    );
    let top = w.driver.cells_scrolled_line(w.id).unwrap();
    assert!(
        pump_until(&mut w.driver, Duration::from_secs(2), |_| w
            .handle
            .top_line()
            == Some(top.floor() as u64)),
        "{how}: the core's top line {:?} is the view's {top}",
        w.handle.top_line()
    );
    let frames = w.driver.presented(w.id).unwrap();
    assert!(!frames.is_empty(), "{how}: drawn");
    assert_frames_show_their_lines(&frames);
    top.floor() as u64
}

/// The wheel, a notch at a time, as Windows delivers it: to the window
/// under the pointer (the top-level window, which hands it to the grid
/// under the point) and to the focused grid itself. Every message reaches
/// the grid and the core.
#[test]
fn the_wheel_scrolls_the_history_and_the_core_hears_it() {
    let _serial = serial();
    let mut w = three_hundred_lines();
    for to_grid in [false, true] {
        let seen = w.driver.cells_wheels_seen(w.id).unwrap();
        let before = w.driver.cells(w.id).unwrap().top_line;
        w.driver.wheel_cells(w.id, 120, to_grid).unwrap();
        assert_eq!(
            w.driver.cells_wheels_seen(w.id).unwrap(),
            seen + 1,
            "the wheel reached the grid (to_grid {to_grid})"
        );
        let top = assert_scrolled(&mut w, "a notch");
        assert!(top < before, "a notch up scrolled up: {top} from {before}");
    }
}

/// A precision touchpad's two-finger swipe: many `WM_MOUSEWHEEL`s with
/// small deltas (a tenth of a notch). Each reaches the grid; together they
/// scroll by what their sum is worth, smoothly, and the core hears it.
#[test]
fn a_touchpad_scroll_of_small_deltas_reaches_the_core() {
    let _serial = serial();
    let mut w = three_hundred_lines();
    let seen = w.driver.cells_wheels_seen(w.id).unwrap();
    let before = w.driver.cells_scrolled_line(w.id).unwrap();
    for _ in 0..30 {
        w.driver.wheel_cells(w.id, 12, false).unwrap();
    }
    assert_eq!(w.driver.cells_wheels_seen(w.id).unwrap(), seen + 30);
    let top = assert_scrolled(&mut w, "small deltas");
    let after = w.driver.cells_scrolled_line(w.id).unwrap();
    // Thirty tenths of a notch: three notches' worth of lines.
    let lines = before - after;
    assert!(
        lines > 3.0 && lines < 20.0,
        "small deltas scrolled {lines} lines (to {top})"
    );
}

/// The scroll indicator dragged with the mouse: the core hears the scroll.
#[test]
fn dragging_the_scroll_indicator_reaches_the_core() {
    let _serial = serial();
    let mut w = three_hundred_lines();
    let before = w.driver.cells(w.id).unwrap().top_line;
    w.driver.drag_cells_indicator(w.id, -60).unwrap();
    let top = assert_scrolled(&mut w, "the indicator");
    assert!(top + 10 < before, "dragged up: {top} from {before}");
}

/// An assistive client scrolls with the Scroll pattern (`SetScrollPercent`)
/// and with a text range (`ScrollIntoView`): the core hears both.
#[test]
fn ui_automation_scrolling_reaches_the_core() {
    let _serial = serial();
    let mut w = three_hundred_lines();
    let c = client(&mut w.driver, w.id);
    // SAFETY: calls on live objects.
    unsafe {
        let scroll: IUIAutomationScrollPattern =
            c.element.GetCurrentPatternAs(UIA_ScrollPatternId).unwrap();
        scroll.SetScrollPercent(-1.0, 50.0).unwrap();
    }
    let top = assert_scrolled(&mut w, "SetScrollPercent");
    assert!((140..=150).contains(&top), "the middle: {top}");
    // SAFETY: calls on live ranges.
    unsafe {
        let document = c.document();
        let start = document.Clone().unwrap();
        start
            .MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                &document,
                TextPatternRangeEndpoint_Start,
            )
            .unwrap();
        start.ExpandToEnclosingUnit(TextUnit_Line).unwrap();
        assert_eq!(range_text(&start).trim_end(), "L0");
        start.ScrollIntoView(true).unwrap();
    }
    let top = assert_scrolled(&mut w, "ScrollIntoView");
    assert_eq!(top, 0);
}

/// Appliance's scenario (#141 repro app): 300 lines of output, then the
/// wheel, the indicator and the accessible text: after the wheel the core
/// hears the scroll; the accessible text holds every line, history too,
/// and the visible text is the lines drawn.
#[test]
fn appliance_scroll_history_of_300_lines() {
    let _serial = serial();
    let mut w = three_hundred_lines();
    for _ in 0..3 {
        w.driver.wheel_cells(w.id, 120, false).unwrap();
    }
    let top = assert_scrolled(&mut w, "the wheel");
    let c = client(&mut w.driver, w.id);
    let whole = c.whole();
    let expected: Vec<String> = (0..300).map(|n| format!("L{n}")).collect();
    assert_eq!(whole, expected.join("\n"));
    let visible = w.driver.cell_text(w.id).unwrap();
    let lines: Vec<&str> = visible.lines().map(str::trim_end).collect();
    assert_eq!(lines.first().copied(), Some(format!("L{top}").as_str()));
}

/// The indicator overlays the cells: a 40-column grid's window is exactly
/// 40 cells wide, and its last column is drawn (no column lost to a scroll
/// bar), with history and without.
#[test]
fn keeps_every_column_with_a_scroll_indicator() {
    let _serial = serial();
    let mut w = three_hundred_lines();
    let (cw, _, _) = w.driver.cells_cell_px(w.id).unwrap();
    let hwnd = w.driver.cells_hwnd(w.id).unwrap();
    let mut client = RECT::default();
    // SAFETY: a plain query of a live window.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client).unwrap();
    }
    assert_eq!(client.right, 40 * cw, "the window is the grid's 40 columns");
    assert_eq!(w.driver.cells(w.id).unwrap().size.0, 40, "40 columns");
    // Something in column 39 is drawn there.
    w.handle.update(|f| {
        let rows = f.size().rows;
        f.put(rows - 1, 39, "X", CellStyle::new());
    });
    w.driver.pump(SETTLE);
    let (cw, ch, width, height, pixels) = w.driver.cells_rows_at(w.id, 96).unwrap();
    assert_eq!(width, 40 * cw);
    let background = [pixels[0], pixels[1], pixels[2]];
    // The viewport's row holding the program's last row (the viewport
    // can be a row taller than the program's grid).
    let row = w
        .driver
        .cells(w.id)
        .unwrap()
        .rows
        .iter()
        .position(|r| r.trim_end().ends_with('X'))
        .expect("the X is in the viewport") as i32;
    assert!(row < height / ch);
    let ink_in = |from: i32, to: i32| {
        (row * ch..(row + 1) * ch)
            .flat_map(|y| (from * cw..to * cw).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let i = ((y * width + x) * 4) as usize;
                pixels[i..i + 3] != background
            })
            .count()
    };
    let cells = w.driver.cells(w.id).unwrap();
    assert!(
        ink_in(39, 40) > 0,
        "column 39 is drawn: row {row} of {height} px is {:?} (ink in columns 0..4: {}), \
         cells {cw} x {ch}, background {background:?}",
        cells.rows.last(),
        ink_in(0, 4)
    );
}

/// A writer thread puts out `Ln` on line `n` without pause while the
/// window moves and the wheel scrolls the history: every row of every
/// frame drawn shows the line it stands for (no row may be empty), the
/// rows of a frame are one line apart, and the settled frame's top row is
/// the line at the view's top edge, which is the core's top line.
#[test]
fn every_presented_row_shows_its_line_while_the_window_moves_and_scrolls() {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    };
    let _serial = serial();
    let mut w = writer(10);
    let mut line = 0;
    w.handle.update(|f| write_lines(f, &mut line, 20));
    w.driver.pump(SETTLE);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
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
    let root = w.driver.window_hwnd(W).expect("the window");
    let _ = w.driver.presented(w.id).unwrap();
    w.driver.record_cells_events(w.id).unwrap();
    let mut frames = Vec::new();
    let started = Instant::now();
    let mut step = 0;
    let mut scrolls = 0;
    while started.elapsed() < Duration::from_secs(4) {
        step += 1;
        let (x, y) = (100 + (step % 2) * 7, 80 + (step % 3) * 5);
        // SAFETY: moving a live window of this thread.
        unsafe {
            SetWindowPos(
                root,
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
        }
        let delta = if step % 4 < 2 { 240 } else { -240 };
        w.driver.wheel_cells(w.id, delta, false).unwrap();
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
    w.driver.wheel_cells(w.id, 360, false).unwrap();
    w.driver.pump(SETTLE);
    frames.extend(w.driver.presented(w.id).unwrap());
    assert!(scrolls > 0, "the wheel reached the grid");
    assert!(frames.len() > 20, "only {} frames drawn", frames.len());
    let rows = assert_frames_show_their_lines(&frames);
    let last = frames.last().unwrap();
    let top = w.driver.cells_scrolled_line(w.id).unwrap();
    let first = last
        .rows
        .iter()
        .find(|r| r.y > -f64::from(r.height))
        .unwrap();
    assert_eq!(u64::from(first.index), top.floor() as u64, "the top row");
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
    assert_eq!(w.handle.top_line(), Some(top.floor() as u64), "the core's");
    println!(
        "presented: {} frames, {rows} rows checked, {written} lines written, {step} moves and scrolls",
        frames.len()
    );
}

// ---------------------------------------------------------------------------
// Drawing (§6.5): the rows as drawn, at each scale

/// The scales the drawing tests draw at: 1×, 1.25×, 1.5× and 2×.
const DPIS: [u32; 4] = [96, 120, 144, 192];

/// Rows drawn at a DPI.
struct Shot {
    cw: i64,
    ch: i64,
    width: i64,
    height: i64,
    pixels: Vec<u8>,
    dpi: u32,
}

impl Shot {
    fn take(w: &mut Writer, dpi: u32, name: &str) -> Shot {
        let (cw, ch, width, height, pixels) = w.driver.cells_rows_at(w.id, dpi).unwrap();
        let shot = Shot {
            cw: i64::from(cw),
            ch: i64::from(ch),
            width: i64::from(width),
            height: i64::from(height),
            pixels,
            dpi,
        };
        shot.save(name);
        shot
    }

    fn scale(&self) -> f64 {
        f64::from(self.dpi) / 96.0
    }

    fn pixel(&self, x: i64, y: i64) -> [f64; 3] {
        let i = ((y * self.width + x) * 4) as usize;
        let p = &self.pixels[i..i + 3];
        [
            f64::from(p[2]) / 255.0,
            f64::from(p[1]) / 255.0,
            f64::from(p[0]) / 255.0,
        ]
    }

    fn background(&self) -> [f64; 3] {
        self.pixel(self.width - 1, self.height - 1)
    }

    /// Whether each pixel of cells `from..to` of `row` has ink.
    fn ink(&self, row: u16, from: u16, to: u16) -> Vec<bool> {
        let background = self.background();
        let (y0, y1) = (i64::from(row) * self.ch, i64::from(row + 1) * self.ch);
        let (x0, x1) = (i64::from(from) * self.cw, i64::from(to) * self.cw);
        assert!(
            x1 <= self.width && y1 <= self.height,
            "cells {from}..{to} of row {row} are outside the grid"
        );
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| distance(self.pixel(x, y), background) > 0.2)
            .collect()
    }

    /// Written to `target/cells-native/<name>-<scale>x.bmp`, for the PR.
    fn save(&self, name: &str) {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/cells-native");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("{name}-{}x.bmp", self.scale()));
        let mut out = Vec::new();
        let size = (self.width * self.height * 4) as u32;
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&(54 + size).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&(self.width as i32).to_le_bytes());
        out.extend_from_slice(&(-(self.height as i32)).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&[0; 16]);
        out.extend_from_slice(&self.pixels);
        if std::fs::write(&path, out).is_ok() {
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

/// Box-drawn boxes at 1×, 1.25×, 1.5× and 2×: every pixel row that is a
/// horizontal line and every pixel column that is a vertical one is one
/// unbroken run of ink across the box, so cells join without gaps.
#[test]
fn box_drawn_lines_join_without_gaps_at_every_scale() {
    let _serial = serial();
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
    for dpi in DPIS {
        let shot = Shot::take(&mut w, dpi, "box");
        let scale = shot.scale();
        let background = shot.background();
        let ink = |x: i64, y: i64| distance(shot.pixel(x, y), background) > 0.35;
        for b in 0..3 {
            let x0 = b * 8 * shot.cw;
            let x1 = (b * 8 + 7) * shot.cw;
            let y1 = 5 * shot.ch;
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
                    "box {b} at {scale}×: a gap at x {gap:?}, y {y}"
                );
            }
            for &x in &columns {
                let first = (0..y1).find(|&y| ink(x, y)).unwrap();
                let last = (0..y1).rev().find(|&y| ink(x, y)).unwrap();
                let gap = (first..=last).find(|&y| !ink(x, y));
                assert!(
                    gap.is_none(),
                    "box {b} at {scale}×: a gap at y {gap:?}, x {x}"
                );
            }
        }
        // The full block fills its cell to the edges: blocks join too.
        let full = shot.ink(5, 2, 3);
        assert!(full.iter().all(|i| *i), "█ fills its cell at {scale}×");
        println!("box joins at {scale}×: no gaps");
    }
}

/// Blank cells between glyphs keep their width: a `b` after them is drawn
/// in its own column exactly as a `b` that starts a row.
#[test]
fn blank_cells_keep_the_glyphs_after_them_in_their_columns() {
    let _serial = serial();
    let mut w = writer(4);
    w.handle.update(|f| {
        f.put(0, 0, "a b", CellStyle::new());
        f.put(1, 0, "a", CellStyle::new());
        f.put(1, 3, "b", CellStyle::new());
        f.put(2, 0, "b", CellStyle::new());
        f.cursor(None);
    });
    w.driver.pump(SETTLE);
    for dpi in DPIS {
        let shot = Shot::take(&mut w, dpi, "blanks");
        let b = shot.ink(2, 0, 1);
        assert!(b.iter().any(|i| *i), "a `b` is drawn");
        for (what, row, column) in [("after a space", 0, 2), ("after unwritten cells", 1, 3)] {
            let wrong = shot
                .ink(row, column, column + 1)
                .iter()
                .zip(&b)
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(
                wrong,
                0,
                "at {}×, `b` {what} differs in {wrong} pixels from a `b` in column 0",
                shot.scale()
            );
        }
    }
}

/// A strike line and an underline are drawn across their cells, inside
/// their own row, at every scale (the strike line was put a third of the
/// em *below* the baseline, from GDI's negative font height, where the
/// next row painted over it).
#[test]
fn lines_through_and_under_text_are_drawn_in_their_row_at_every_scale() {
    let _serial = serial();
    let mut w = writer(6);
    w.handle.update(|f| {
        f.put(1, 0, "strike", CellStyle::new().strikethrough());
        f.put(3, 0, "under", CellStyle::new().underline(Underline::Single));
        f.cursor(None);
    });
    w.driver.pump(SETTLE);
    for dpi in DPIS {
        let shot = Shot::take(&mut w, dpi, "lines");
        let background = shot.background();
        // A pixel row of the cell row inked across (nearly) every column
        // of the text: a line, not the glyphs.
        let line_in = |row: i64, cells: i64| {
            (row * shot.ch..(row + 1) * shot.ch).find(|&y| {
                let inked = (0..cells * shot.cw)
                    .filter(|&x| distance(shot.pixel(x, y), background) > 0.2)
                    .count() as i64;
                inked * 10 >= cells * shot.cw * 9
            })
        };
        let scale = shot.scale();
        let strike = line_in(1, 6).unwrap_or_else(|| panic!("no strike line at {scale}×"));
        // Through the text: in the row's upper three quarters, above
        // where an underline goes.
        assert!(
            strike > shot.ch && strike < shot.ch + shot.ch * 3 / 4,
            "the strike line at y {strike} is through row 1 at {scale}×"
        );
        assert!(line_in(3, 5).is_some(), "no underline at {scale}×");
        // Nothing in the rows around them.
        for row in [0, 2, 4] {
            assert!(line_in(row, 6).is_none(), "a line in row {row} at {scale}×");
        }
    }
}

/// A cluster wider than the cells the program gives it is drawn smaller
/// to fit, at a size that still shows it (it was drawn one pixel tall,
/// from GDI's negative font height).
#[test]
fn a_cluster_too_wide_for_its_cell_is_drawn_smaller_but_seen() {
    let _serial = serial();
    let mut w = writer(4);
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
    w.handle.update(|f| {
        f.put_cluster(1, 1, family, CellWidth::One, CellStyle::new());
        f.put_cluster(1, 4, "WW", CellWidth::One, CellStyle::new());
        f.cursor(None);
    });
    w.driver.pump(SETTLE);
    for dpi in DPIS {
        let shot = Shot::take(&mut w, dpi, "narrow-cluster");
        for (what, column) in [("the family", 1), ("WW", 4)] {
            let ink = shot.ink(1, column, column + 1);
            let inked = ink.iter().filter(|i| **i).count() as i64;
            assert!(
                inked * 12 >= shot.cw * shot.ch,
                "{what} at {}× inks {inked} of {} pixels",
                shot.scale(),
                shot.cw * shot.ch
            );
            // In its cell: nothing beside it.
            let beside = shot.ink(1, column + 1, column + 2);
            assert!(
                beside.iter().all(|i| !*i),
                "{what} spills at {}×",
                shot.scale()
            );
        }
    }
}

const CLUSTERS_A_BAND: usize = 4;
const BAND: u16 = 20;

/// Where `put_clusters` puts cluster `i`: its row and its band's first
/// column. Two bands side by side.
fn cluster_place(i: usize) -> (u16, u16) {
    let band = (i / CLUSTERS_A_BAND) as u16;
    (1 + 3 * (i % CLUSTERS_A_BAND) as u16, band * BAND)
}

/// Write `clusters` (each a name, the cluster and the width the program
/// gives, if any) between `a` and `b`, each followed by a reference row
/// and a ruler; returns each cluster's `b` column.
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

/// Check rows of clusters drawn as `put_clusters` wrote them: each
/// cluster's ink stays in its cells, `a` and `b` beside it are drawn as in
/// the first reference row, nothing is drawn after `b` up to the band's
/// end, and every ruler is drawn as the first one, so nothing drawn before
/// it moved it or left state behind.
fn check_clusters(shot: &Shot, clusters: &[(&str, u16)], ruler_len: u16) -> Vec<String> {
    let scale = shot.scale();
    let differ = |a: &[bool], b: &[bool]| a.iter().zip(b).filter(|(a, b)| a != b).count();
    let count = |a: &[bool]| a.iter().filter(|i| **i).count();
    let ruler_ink = shot.ink(0, 0, ruler_len);
    assert!(count(&ruler_ink) > 0, "the ruler is drawn");
    let a_ink = shot.ink(2, 0, 1);
    let b_ink = shot.ink(2, clusters[0].1, clusters[0].1 + 1);
    assert!(count(&a_ink) > 0 && count(&b_ink) > 0);
    let mut failures = Vec::new();
    for (i, (what, end)) in clusters.iter().enumerate() {
        let (row, left) = cluster_place(i);
        let end = *end;
        if left > 0 && i % CLUSTERS_A_BAND == 0 {
            let r = differ(&shot.ink(0, left, left + ruler_len), &ruler_ink);
            if r > 0 {
                failures.push(format!(
                    "{scale}×: the second band's first ruler differs in {r} pixels"
                ));
            }
        }
        for (which, row) in [("", row), (" (reference row)", row + 1)] {
            let a = differ(&shot.ink(row, left, left + 1), &a_ink);
            if a > 0 {
                failures.push(format!(
                    "{scale}×, {what}{which}: `a` differs in {a} pixels"
                ));
            }
            let b = differ(&shot.ink(row, end, end + 1), &b_ink);
            if b > 0 {
                failures.push(format!(
                    "{scale}×, {what}{which}: `b` differs in {b} pixels"
                ));
            }
        }
        if count(&shot.ink(row, left + 1, end)) == 0 {
            failures.push(format!("{scale}×, {what}: nothing drawn in its cells"));
        }
        let after = count(&shot.ink(row, end + 1, left + BAND));
        if after > 0 {
            failures.push(format!("{scale}×, {what}: {after} pixels of ink after `b`"));
        }
        let r = differ(&shot.ink(row + 2, left, left + ruler_len), &ruler_ink);
        if r > 0 {
            failures.push(format!(
                "{scale}×: the ruler under {what} differs in {r} pixels"
            ));
        }
    }
    failures
}

/// Multi-scalar clusters of each kind (bug 2 of W6-E) at 1×, 1.25×, 1.5×
/// and 2×: each in its own cells, clipped, and nothing after them moved.
/// GDI has no colour emoji: an emoji draws as its monochrome glyph, in the
/// cells the core gives it.
#[test]
fn clusters_stay_in_their_cells_and_move_nothing_after_them() {
    let _serial = serial();
    let mut w = writer_with(13, 40, |g| g);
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
    let mut failures = Vec::new();
    for dpi in DPIS {
        let shot = Shot::take(&mut w, dpi, "clusters");
        println!("cells at {}×: {} × {} px", shot.scale(), shot.cw, shot.ch);
        failures.extend(check_clusters(&shot, &ends, ruler.len() as u16));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Appliance's rows file (`coord/wave6/appliance-141-repro/rows.txt`, the
/// repro app's `REPRO_FILE`), as a pixel test at each scale: its lines,
/// each cluster between `a` and `b` followed by a ruler, written as the
/// repro app writes them (`a<cluster>b <name>`).
#[test]
fn appliance_rows_file_clusters_stay_in_their_cells() {
    let _serial = serial();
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
    let mut w = writer_with(20, 40, |g| g);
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
    let mut failures = Vec::new();
    for dpi in DPIS {
        let shot = Shot::take(&mut w, dpi, "appliance-rows");
        let scale = shot.scale();
        let differ = |a: &[bool], b: &[bool]| a.iter().zip(b).filter(|(a, b)| a != b).count();
        let ruler_ink = shot.ink(0, 0, 12);
        for (i, (name, end)) in ends.iter().enumerate() {
            let row = 1 + 3 * i as u16;
            for (what, a, b) in [
                ("a", shot.ink(row, 0, 1), shot.ink(row + 1, 0, 1)),
                (
                    "b",
                    shot.ink(row, *end, end + 1),
                    shot.ink(row + 1, *end, end + 1),
                ),
            ] {
                let d = differ(&a, &b);
                if d > 0 {
                    failures.push(format!("{scale}×, {name}: `{what}` differs in {d} pixels"));
                }
            }
            if !shot.ink(row, 1, *end).iter().any(|i| *i) {
                failures.push(format!("{scale}×, {name}: nothing drawn in its cells"));
            }
            let r = differ(&shot.ink(row + 2, 0, 12), &ruler_ink);
            if r > 0 {
                failures.push(format!(
                    "{scale}×: the ruler under {name} differs in {r} pixels"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// ---------------------------------------------------------------------------
// Performance (§6.7)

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
    Arc<std::sync::atomic::AtomicBool>,
    std::thread::JoinHandle<u64>,
) {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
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

fn big() -> Writer {
    let out: Rc<RefCell<Option<CellGridHandle>>> = Rc::default();
    let handle_out = out.clone();
    let driver = start(
        App::new().window(
            Window::new("Redraw", move || {
                let handle = CellGridHandle::new();
                *handle_out.borrow_mut() = Some(handle.clone());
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
        ),
    );
    let id = only_grid(&driver);
    let handle = out.borrow().clone().expect("the grid's handle");
    Writer {
        driver,
        id,
        sender: handle.sender(),
        handle,
    }
}

/// Full-screen redraw for 10 seconds (`ALU_CELLS_REDRAW_SECONDS`), a frame
/// a vsync: the render times (patch taken plus drawn, UI thread) and the
/// dropped frames at 60 Hz. Reported (§6.7).
#[test]
fn frame_times_of_a_full_redraw_are_reported() {
    let _serial = serial();
    let mut w = big();
    let seconds = std::env::var("ALU_CELLS_REDRAW_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10u64);
    let _ = w.driver.frame_times().unwrap();
    let (stop, writer) = paced_writer(w.sender.clone());
    let started = Instant::now();
    let mut times = Vec::new();
    while started.elapsed() < Duration::from_secs(seconds) {
        w.driver.pump(Duration::from_millis(500));
        times.extend(w.driver.frame_times().unwrap());
        let _ = w.driver.presented(w.id);
        w.driver.take_events();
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
        "full redraw 200x60: {} frames drawn of {frame} written in {:?}; render median {:.2} ms, p95 {:.2} ms, max {:.2} ms; dropped {dropped} of {expected} vsyncs ({:.2}%)",
        times.len(),
        started.elapsed(),
        ms(at(0.5)),
        ms(at(0.95)),
        ms(*render.last().unwrap()),
        dropped as f64 * 100.0 / expected.max(1) as f64,
    );
}

/// A writer on another thread as fast as it can go, each frame numbered in
/// the corner: how often the number on screen changes (reported, §6.7).
#[test]
fn a_fast_writer_shows_its_frame_number_often() {
    let _serial = serial();
    let mut w = big();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let stop = stop.clone();
        let sender = w.sender.clone();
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
    let _ = w.driver.presented(w.id).unwrap();
    let started = Instant::now();
    let mut frames = Vec::new();
    while started.elapsed() < Duration::from_secs(5) {
        w.driver.pump(Duration::from_millis(100));
        frames.extend(w.driver.presented(w.id).unwrap());
        let _ = w.driver.frame_times();
        w.driver.take_events();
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
        "fast writer: {written} frames written ({:.1} M cells/s); {} frames drawn; the corner changed {changes} times, {rate:.1} a second",
        cells / 1e6,
        frames.len(),
    );
    assert!(changes > 0, "the screen followed the writer");
}

/// This process's private bytes (`PrivateUsage`): what it holds, freed
/// heap the allocator keeps included.
fn private_bytes() -> u64 {
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the counters are the size given; the pseudo handle needs no
    // closing.
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            counters.cb,
        )
        .unwrap();
    }
    counters.PrivateUsage as u64
}

/// GDI and USER objects this process holds: a leak of either grows them.
fn gdi_user_objects() -> (u32, u32) {
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS, GR_USEROBJECTS,
    };
    // SAFETY: plain queries of this process.
    unsafe {
        (
            GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
            GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS),
        )
    }
}

/// Ten minutes of full redraw (`ALU_CELLS_SOAK_SECONDS`, default 600; set
/// `ALU_CELLS_SOAK=1` to run it): the private bytes after the first minute
/// and at the end must not grow by 5 MB, and the GDI objects must not
/// grow.
#[test]
fn memory_soak_of_full_redraw() {
    if std::env::var_os("ALU_CELLS_SOAK").is_none() {
        println!("memory soak: skipped (set ALU_CELLS_SOAK=1)");
        return;
    }
    let _serial = serial();
    let seconds = std::env::var("ALU_CELLS_SOAK_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(600u64);
    let mut w = big();
    let (stop, writer) = paced_writer(w.sender.clone());
    let started = Instant::now();
    let mut first_minute = None;
    let minute = Duration::from_secs(seconds.min(60));
    let mut samples = Vec::new();
    while started.elapsed() < Duration::from_secs(seconds) {
        w.driver.pump(Duration::from_millis(500));
        // The driver's own records grow with every frame until read: the
        // presented frames, the frame times and the events it delivered.
        // They are the test's, not the grid's.
        let _ = w.driver.presented(w.id).unwrap();
        let _ = w.driver.frame_times().unwrap();
        w.driver.take_events();
        if first_minute.is_none() && started.elapsed() >= minute {
            first_minute = Some((private_bytes(), gdi_user_objects()));
        }
        if samples.len() < (started.elapsed().as_secs() / 60) as usize + 1 {
            samples.push((private_bytes(), gdi_user_objects()));
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let frame = writer.join().unwrap();
    let (first, first_objects) =
        first_minute.unwrap_or_else(|| (private_bytes(), gdi_user_objects()));
    let (end, end_objects) = (private_bytes(), gdi_user_objects());
    let grown = end.saturating_sub(first);
    println!(
        "memory soak: {seconds} s, {frame} frames; private bytes after the first minute {:.1} MB, at the end {:.1} MB, grown {:.2} MB; GDI/USER objects {first_objects:?} -> {end_objects:?}; a minute apart (MB, GDI, USER): {:?}",
        first as f64 / 1e6,
        end as f64 / 1e6,
        grown as f64 / 1e6,
        samples
            .iter()
            .map(|(b, (g, u))| format!("{:.1}/{g}/{u}", *b as f64 / 1e6))
            .collect::<Vec<_>>(),
    );
    assert!(grown < 5_000_000, "memory grew {grown} bytes");
    assert!(
        end_objects.0 <= first_objects.0 + 8,
        "GDI objects grew: {first_objects:?} -> {end_objects:?}"
    );
}
