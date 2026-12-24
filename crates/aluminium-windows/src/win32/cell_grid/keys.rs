//! A cell grid's keys: step 1 of §6.4's table (the keyboard layout's
//! text, dead keys and the IME), then the core.
//!
//! The message loop's keyboard dispatch (`keyboard.rs`) hands each
//! `WM_KEYDOWN`/`WM_SYSKEYDOWN` of a focused grid to [`step_one`]:
//!
//! * **Text.** A press the keyboard layout turns into text (`ToUnicodeEx`
//!   asked without changing the keyboard's state, so dead keys are kept),
//!   plain, with Shift or with AltGr, goes on to `TranslateMessage` and
//!   the grid: its `WM_CHAR` is the only source of typed text
//!   (`CellText`). A dead key's `WM_DEADCHAR` marks the accent
//!   (`CellComposition`) until the next character commits.
//! * **The IME.** A press the IME takes arrives as `VK_PROCESSKEY` and
//!   goes to it; while it composes (between `WM_IME_STARTCOMPOSITION` and
//!   `WM_IME_ENDCOMPOSITION`) every key does, so nothing reaches the core
//!   or the window's buttons. Its marked text (`GCS_COMPSTR`) is drawn by
//!   the grid at the cursor, and its result (`GCS_RESULTSTR`) is one
//!   `CellText`, then the composition's end is one empty
//!   `CellComposition`. Its candidate window goes below the cursor's cell.
//! * **Keys.** Anything else (Control or Alt combinations without AltGr,
//!   control characters such as Return, Tab, Escape and Backspace, every
//!   key of a read-only grid) goes to the core as `KeyDown`; whether the
//!   core took it (`key_consumed`) decides whether it goes on to the
//!   window's key equivalents, menus and default and cancel buttons.
//!
//! Focus leaving the grid, the grid going read-only or disabled, and its
//! destruction cancel the IME's composition (`CPS_CANCEL`) and drop the
//! marked text (§6.4): nothing composed reaches a program the user left.

use std::rc::Rc;

use aluminium_core::protocol::{Event, Key, Modifiers, WidgetId};

use super::super::keyboard::KeyRoute;
use super::super::state::Shared;
use super::{read, send, with};

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::Ime::{
    ImmAssociateContextEx, ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME,
    ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow, CANDIDATEFORM, CFS_EXCLUDE,
    CFS_POINT, COMPOSITIONFORM, CPS_CANCEL, GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, HIMC,
    IACE_DEFAULT, IME_COMPOSITION_STRING, NI_COMPOSITIONSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, GetKeyboardState, ToUnicodeEx, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::MSG;

/// `ToUnicodeEx`'s flag: do not change the keyboard's state (a pending
/// dead key stays pending for `TranslateMessage`).
const NO_STATE_CHANGE: u32 = 0x4;

/// A grid's input method state.
#[derive(Default)]
pub(in super::super) struct ImeState {
    /// The marked text and the caret in it (characters).
    pub(in super::super) marked: Option<(String, usize)>,
    /// The marked text is a dead key's accent.
    pub(super) dead: bool,
    /// Between `WM_IME_STARTCOMPOSITION` and its end.
    pub(super) composing: bool,
    /// The first half of a character `WM_CHAR` delivers in two.
    high_surrogate: Option<u16>,
    /// The driver's stand-in for the IME's strings (key tests).
    pub(super) script: Option<ScriptedIme>,
    /// How many times the composition was cancelled from the grid.
    pub(super) resets: u32,
    /// Where the candidate window was put: the cell's rectangle, client
    /// pixels.
    pub(super) candidates: Option<RECT>,
}

/// What the driver's scripted IME holds, read as the IME's strings are
/// (`ImmGetCompositionStringW`) when the grid gets the IME's messages.
#[derive(Clone, Default, Debug)]
pub struct ScriptedIme {
    pub composition: String,
    /// The caret in the composition, characters.
    pub cursor: usize,
    pub result: String,
    /// `CPS_CANCEL`s the grid sent it.
    pub cancels: u32,
}

/// Turn the grid window's IME on (an interactive grid) or off.
pub(super) fn enable_ime(hwnd: HWND, on: bool) {
    // SAFETY: a live window of this thread; null context with flags 0
    // disassociates, IACE_DEFAULT restores the default context.
    unsafe {
        let _ = ImmAssociateContextEx(hwnd, HIMC::default(), if on { IACE_DEFAULT } else { 0 });
    }
}

/// How many cells a character of marked text takes: two for the wide
/// ranges of East Asian scripts and emoji, one otherwise. Only for placing
/// marked text and the candidate window; the grid's own cells come from
/// the core.
pub(super) fn char_cells(c: char) -> u16 {
    let code = c as u32;
    let wide = matches!(code,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD);
    if wide {
        2
    } else {
        1
    }
}

/// What the keyboard layout makes of a key message.
enum LayoutText {
    None,
    Text(String),
    Dead,
}

fn layout_text(msg: &MSG) -> LayoutText {
    let vk = msg.wParam.0 as u32;
    let scan = ((msg.lParam.0 >> 16) & 0xFF) as u32;
    let mut state = [0u8; 256];
    let mut buf = [0u16; 8];
    // SAFETY: plain queries with valid buffers; the call does not change
    // the keyboard's state (NO_STATE_CHANGE).
    let n = unsafe {
        if GetKeyboardState(&mut state).is_err() {
            return LayoutText::None;
        }
        ToUnicodeEx(
            vk,
            scan,
            &state,
            &mut buf,
            NO_STATE_CHANGE,
            Some(GetKeyboardLayout(0)),
        )
    };
    match n {
        n if n < 0 => LayoutText::Dead,
        0 => LayoutText::None,
        n => LayoutText::Text(String::from_utf16_lossy(
            &buf[..(n as usize).min(buf.len())],
        )),
    }
}

/// Clear a dead key the layout holds, as a key that is no text does.
fn forget_dead_key() {
    let state = [0u8; 256];
    let mut buf = [0u16; 8];
    // SAFETY: a destructive translation of Space with nothing held, which
    // consumes the pending dead key; the output is dropped.
    unsafe {
        // SAFETY: valid buffers; the layout is this thread's.
        let _ = ToUnicodeEx(
            u32::from(VK_SPACE.0),
            0x39,
            &state,
            &mut buf,
            0,
            Some(GetKeyboardLayout(0)),
        );
    }
}

/// Step 1 for a key press in grid `id`: `Some` when the layout or the IME
/// takes it (it goes on to `TranslateMessage` and the grid, never to the
/// core), `None` when it goes to the core as `KeyDown` ([`to_core`]).
pub(in super::super) fn step_one(
    shared: &Rc<Shared>,
    id: WidgetId,
    msg: &MSG,
    modifiers: Modifiers,
) -> Option<KeyRoute> {
    let (input, composing, dead) = read(shared, id, |g| {
        (
            g.input && g.enabled,
            g.ime.composing,
            g.ime.dead && g.ime.marked.is_some(),
        )
    })?;
    if composing {
        return Some(KeyRoute::ToInputMethod);
    }
    // Control or Alt alone is a key; both together are AltGr, which
    // gives text on the layouts that have it.
    let ctrl = modifiers.contains(Modifiers::CONTROL);
    let alt = modifiers.contains(Modifiers::ALT);
    if input && ctrl == alt {
        match layout_text(msg) {
            LayoutText::Dead => return Some(KeyRoute::ToInputMethod),
            LayoutText::Text(text) if !text.chars().any(char::is_control) => {
                return Some(KeyRoute::ToInputMethod);
            }
            _ => {}
        }
    }
    if dead {
        // A dead key followed by a key that is no text: the accent goes,
        // and the key goes on.
        forget_dead_key();
        end_marked(shared, id);
    }
    None
}

/// Step 2: the press goes to the core as `KeyDown`.
pub(in super::super) fn to_core(shared: &Rc<Shared>, id: WidgetId, key: Key, modifiers: Modifiers) {
    send(shared, id, Event::KeyDown { id, key, modifiers });
}

/// Drop the marked text and tell the core the composition ended.
fn end_marked(shared: &Rc<Shared>, id: WidgetId) {
    let had = with(shared, id, |g| {
        g.ime.dead = false;
        g.ime.marked.take().is_some()
    })
    .unwrap_or(false);
    if had {
        send(
            shared,
            id,
            Event::CellComposition {
                id,
                text: String::new(),
                caret: 0,
            },
        );
        super::invalidate_all(shared, id);
    }
}

/// `WM_CHAR` (or `WM_DEADCHAR`, `dead`) with UTF-16 unit `unit`.
pub(super) fn character(shared: &Rc<Shared>, id: WidgetId, dead: bool, unit: u16) {
    let text = with(shared, id, |g| {
        if !(g.input && g.enabled) {
            return None;
        }
        if (0xD800..0xDC00).contains(&unit) {
            g.ime.high_surrogate = Some(unit);
            return None;
        }
        let units: Vec<u16> = match g.ime.high_surrogate.take() {
            Some(high) if (0xDC00..0xE000).contains(&unit) => vec![high, unit],
            _ => vec![unit],
        };
        Some(String::from_utf16_lossy(&units))
    })
    .flatten();
    let Some(text) = text else {
        return;
    };
    if text.chars().any(char::is_control) {
        // Return, Tab and the like came to the core as keys.
        return;
    }
    if dead {
        let _ = with(shared, id, |g| {
            g.ime.dead = true;
            g.ime.marked = Some((text.clone(), text.chars().count()));
        });
        let caret = text.chars().count() as u32;
        send(shared, id, Event::CellComposition { id, text, caret });
        super::invalidate_all(shared, id);
        return;
    }
    let ends = read(shared, id, |g| g.ime.dead && g.ime.marked.is_some()).unwrap_or(false);
    send(shared, id, Event::CellText { id, text });
    if ends {
        end_marked(shared, id);
    }
}

/// Commit `text` as an input method commits (the driver's `SetText`): one
/// `CellText`, after the end of any composition.
pub(in super::super) fn commit_text(shared: &Rc<Shared>, id: WidgetId, text: &str) {
    if !read(shared, id, |g| g.input && g.enabled).unwrap_or(false) || text.is_empty() {
        return;
    }
    send(
        shared,
        id,
        Event::CellText {
            id,
            text: text.to_string(),
        },
    );
}

fn set_composing(shared: &Shared, id: WidgetId, on: bool) {
    let _ = with(shared, id, |g| g.ime.composing = on);
    if let Ok(mut st) = shared.state.try_borrow_mut() {
        if let Some(w) = st.widgets.get_mut(&id.0) {
            w.composing = on;
        }
    }
}

/// `WM_IME_STARTCOMPOSITION`.
pub(super) fn ime_started(shared: &Rc<Shared>, id: WidgetId) {
    if !read(shared, id, |g| g.input && g.enabled).unwrap_or(false) {
        return;
    }
    set_composing(shared, id, true);
    place_candidates(shared, id);
}

/// One of the IME's strings, `kind` (`GCS_COMPSTR` or `GCS_RESULTSTR`).
fn ime_string(shared: &Shared, id: WidgetId, hwnd: HWND, kind: IME_COMPOSITION_STRING) -> String {
    if let Some(Some(script)) = read(shared, id, |g| g.ime.script.clone()) {
        return if kind == GCS_RESULTSTR {
            script.result
        } else {
            script.composition
        };
    }
    // SAFETY: the window's own input context, released below; the buffer
    // is as long as the IME said.
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.0.is_null() {
            return String::new();
        }
        let bytes = ImmGetCompositionStringW(himc, kind, None, 0);
        let mut out = String::new();
        if bytes > 0 {
            let mut buf = vec![0u16; bytes as usize / 2];
            let got =
                ImmGetCompositionStringW(himc, kind, Some(buf.as_mut_ptr().cast()), bytes as u32);
            if got > 0 {
                buf.truncate(got as usize / 2);
                out = String::from_utf16_lossy(&buf);
            }
        }
        let _ = ImmReleaseContext(hwnd, himc);
        out
    }
}

/// The caret in the IME's composition, characters.
fn ime_cursor(shared: &Shared, id: WidgetId, hwnd: HWND, composition: &str) -> usize {
    if let Some(Some(script)) = read(shared, id, |g| g.ime.script.clone()) {
        return script.cursor.min(composition.chars().count());
    }
    // SAFETY: the window's own input context, released below.
    let units = unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.0.is_null() {
            return composition.chars().count();
        }
        let at = ImmGetCompositionStringW(himc, GCS_CURSORPOS, None, 0);
        let _ = ImmReleaseContext(hwnd, himc);
        at.max(0) as usize
    };
    // UTF-16 units to characters.
    let mut seen = 0;
    composition
        .chars()
        .take_while(|c| {
            seen += c.len_utf16();
            seen <= units
        })
        .count()
}

/// `WM_IME_COMPOSITION` with `flags`: the result is committed first, then
/// the marked text changes (an empty one ends the composition: a commit is
/// one `CellText` and then one empty `CellComposition`).
pub(super) fn ime_composition(shared: &Rc<Shared>, id: WidgetId, flags: u32) {
    let Some((hwnd, input)) = read(shared, id, |g| (g.hwnd, g.input && g.enabled)) else {
        return;
    };
    if !input {
        return;
    }
    if flags & GCS_RESULTSTR.0 != 0 {
        let result = ime_string(shared, id, hwnd, GCS_RESULTSTR);
        if !result.is_empty() {
            send(shared, id, Event::CellText { id, text: result });
        }
    }
    if flags & GCS_COMPSTR.0 != 0 {
        let text = ime_string(shared, id, hwnd, GCS_COMPSTR);
        if text.is_empty() {
            end_marked(shared, id);
        } else {
            let caret = ime_cursor(shared, id, hwnd, &text);
            let _ = with(shared, id, |g| {
                g.ime.dead = false;
                g.ime.marked = Some((text.clone(), caret));
            });
            send(
                shared,
                id,
                Event::CellComposition {
                    id,
                    text,
                    caret: caret as u32,
                },
            );
        }
    }
    place_candidates(shared, id);
    super::invalidate_all(shared, id);
}

/// `WM_IME_ENDCOMPOSITION`.
pub(super) fn ime_ended(shared: &Rc<Shared>, id: WidgetId) {
    set_composing(shared, id, false);
    end_marked(shared, id);
}

/// Cancel grid `id`'s composition and drop its marked text; with
/// `report`, tell the core the composition ended (§6.4).
pub(super) fn reset_ime(shared: &Rc<Shared>, id: WidgetId, report: bool) {
    let Some((hwnd, had, composing)) = with(shared, id, |g| {
        let had = g.ime.marked.take().is_some();
        let composing = std::mem::take(&mut g.ime.composing);
        g.ime.dead = false;
        g.ime.high_surrogate = None;
        if had || composing {
            g.ime.resets += 1;
            if let Some(script) = g.ime.script.as_mut() {
                script.cancels += 1;
                script.composition.clear();
            }
        }
        (g.hwnd, had, composing)
    }) else {
        return;
    };
    if composing {
        set_composing(shared, id, false);
        // SAFETY: the window's own input context, released below.
        unsafe {
            let himc = ImmGetContext(hwnd);
            if !himc.0.is_null() {
                let _ = ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                let _ = ImmReleaseContext(hwnd, himc);
            }
        }
    }
    if had && !composing {
        // A dead key's accent: the layout's pending key goes too.
        forget_dead_key();
    }
    if had {
        if report {
            send(
                shared,
                id,
                Event::CellComposition {
                    id,
                    text: String::new(),
                    caret: 0,
                },
            );
        }
        super::invalidate_all(shared, id);
    }
}

/// Put the IME's candidate and composition windows at the cursor's cell
/// (after the marked text before the caret), held inside the grid (§6.4).
pub(super) fn place_candidates(shared: &Shared, id: WidgetId) {
    let dpi = super::dpi(shared, id);
    let placed = with(shared, id, |g| {
        let (cw, ch, _) = g.cell_px(dpi)?;
        let v = &g.grid.viewport;
        let (row, column) = v.cursor.map_or((0, 0), |c| (c.row, c.column));
        let before: u16 = g.ime.marked.as_ref().map_or(0, |(text, caret)| {
            text.chars().take(*caret).map(char_cells).sum::<u16>()
        });
        let columns = v.size.0.max(1);
        let column = (column + before).min(columns - 1);
        let x = i32::from(column) * cw;
        let y = g.row_y(row, ch).round() as i32;
        let cell = RECT {
            left: x,
            top: y,
            right: x + cw,
            bottom: y + ch,
        };
        g.ime.candidates = Some(cell);
        Some((g.hwnd, cell))
    })
    .flatten();
    let Some((hwnd, cell)) = placed else {
        return;
    };
    // SAFETY: the window's own input context, released below.
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.0.is_null() {
            return;
        }
        let candidate = CANDIDATEFORM {
            dwIndex: 0,
            dwStyle: CFS_EXCLUDE,
            ptCurrentPos: POINT {
                x: cell.left,
                y: cell.bottom,
            },
            rcArea: cell,
        };
        let _ = ImmSetCandidateWindow(himc, &candidate);
        let composition = COMPOSITIONFORM {
            dwStyle: CFS_POINT,
            ptCurrentPos: POINT {
                x: cell.left,
                y: cell.top,
            },
            rcArea: cell,
        };
        let _ = ImmSetCompositionWindow(himc, &composition);
        let _ = ImmReleaseContext(hwnd, himc);
    }
}
