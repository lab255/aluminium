//! Cell grids on AppKit (W6-E, WAVE6.md §6.5, §6.8, §6.9, §9.7).
//!
//! The key tests press keys through `-[NSApplication sendEvent:]`, so each
//! press takes the real path: the window's key handling, the grid's
//! `interpretKeyEvents:`, its input context, and the core's key table.
//! Where a test needs an input method that the machine may not have (a
//! Japanese one, a dead-key layout), it installs a scripted input context
//! that calls the grid as such an input method does (`setMarkedText:`,
//! `insertText:`, nothing at all); everything around it is AppKit's.
//!
//! Each key test asserts the exact events the grid sent to the core, what
//! the program heard (`on_input`), and what reached the window (a default
//! and a cancel button, and a button with a ⌘⇧V shortcut).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{Environment, Event, WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBitmapImageRep, NSDeviceRGBColorSpace, NSEvent, NSEventModifierFlags, NSTextInputContext,
    NSView,
};
use objc2_foundation::{NSRange, NSSize, NSString};

use super::common::{driver, make_key, only, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "cell_grid::keys_plain_typing_is_text_and_return_is_the_programs",
        keys_plain_typing_is_text_and_return_is_the_programs,
    ),
    (
        "cell_grid::keys_a_dead_key_and_its_letter_are_one_text",
        keys_a_dead_key_and_its_letter_are_one_text,
    ),
    (
        "cell_grid::keys_a_japanese_commit_with_return_is_one_text_and_no_return",
        keys_a_japanese_commit_with_return_is_one_text_and_no_return,
    ),
    (
        "cell_grid::keys_escape_that_cancels_a_composition_reaches_no_one",
        keys_escape_that_cancels_a_composition_reaches_no_one,
    ),
    (
        "cell_grid::keys_a_composition_when_the_focus_leaves_is_dropped",
        keys_a_composition_when_the_focus_leaves_is_dropped,
    ),
    (
        "cell_grid::keys_a_press_the_input_method_takes_reaches_no_one",
        keys_a_press_the_input_method_takes_reaches_no_one,
    ),
    (
        "cell_grid::keys_option_text_is_the_layouts_and_meta_is_a_key",
        keys_option_text_is_the_layouts_and_meta_is_a_key,
    ),
    (
        "cell_grid::keys_command_shortcuts_go_to_the_window_and_copy_is_the_grids",
        keys_command_shortcuts_go_to_the_window_and_copy_is_the_grids,
    ),
    (
        "cell_grid::focusing_a_grid_in_a_window_that_is_not_key_reports_the_focus",
        focusing_a_grid_in_a_window_that_is_not_key_reports_the_focus,
    ),
    (
        "cell_grid::a11y_sequence_answers_quickly_while_a_writer_holds_the_lock",
        a11y_sequence_answers_quickly_while_a_writer_holds_the_lock,
    ),
    (
        "cell_grid::box_drawn_lines_join_without_gaps_at_1x_and_2x",
        box_drawn_lines_join_without_gaps_at_1x_and_2x,
    ),
    (
        "cell_grid::every_presented_row_shows_its_line_while_the_window_moves_and_scrolls",
        every_presented_row_shows_its_line_while_the_window_moves_and_scrolls,
    ),
    (
        "cell_grid::frame_times_of_a_full_redraw_are_reported",
        frame_times_of_a_full_redraw_are_reported,
    ),
    (
        "cell_grid::a_fast_writer_shows_its_frame_number_often",
        a_fast_writer_shows_its_frame_number_often,
    ),
    (
        "cell_grid::memory_soak_of_full_redraw",
        memory_soak_of_full_redraw,
    ),
];

// ---------------------------------------------------------------------------
// The window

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
/// Cancel (C), OK, the default (O), and Special with ⌘⇧V (V).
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

/// The console, key and focused, recording the events it sends; the
/// program's focus report is dropped.
fn focused_console(
    heard: &Heard,
    grid: impl Fn(CellGrid) -> CellGrid + 'static,
) -> (MacosTestDriver, WidgetId) {
    let mut driver = driver(console_app(heard, grid));
    let id = only(&driver, WidgetKind::CellGrid);
    make_key(&mut driver, WindowId(1));
    driver.perform(id, NativeAction::Focus);
    driver.pump(SETTLE);
    assert!(driver.cells_focused(id).unwrap(), "the grid has the focus");
    driver.record_cells_events(id).unwrap();
    assert_eq!(heard.program(), ["focus:true"]);
    (driver, id)
}

fn press(driver: &mut MacosTestDriver, key: Key, modifiers: Modifiers) {
    driver.key_press(WindowId(1), key, modifiers).unwrap();
    driver.pump(SETTLE);
}

/// The events the grid sent since the last call, as short strings.
fn sent(driver: &mut MacosTestDriver, id: WidgetId) -> Vec<String> {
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
            other => format!("{other:?}"),
        })
        .collect()
}

// ---------------------------------------------------------------------------
// A scripted input method

/// What the scripted input method does with a press: `true` if it took it.
type Script = Box<dyn FnMut(&NSEvent, &AnyObject) -> bool>;

struct ImeIvars {
    script: RefCell<Option<Script>>,
    discarded: Cell<u32>,
}

define_class!(
    /// An input context whose `handleEvent:` runs a script, standing in
    /// for an input method; a press the script does not take goes to
    /// AppKit's own handling (the layout and the key bindings).
    #[unsafe(super(NSTextInputContext))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluTestScriptedInputMethod"]
    #[ivars = ImeIvars]
    struct ScriptedIme;

    impl ScriptedIme {
        #[unsafe(method(handleEvent:))]
        fn handle_event(&self, event: &NSEvent) -> Bool {
            let client: Retained<AnyObject> = unsafe { msg_send![self, client] };
            let script = self.ivars().script.borrow_mut().take();
            let Some(mut script) = script else {
                return unsafe { msg_send![super(self), handleEvent: event] };
            };
            let took = script(event, &client);
            self.ivars().script.borrow_mut().replace(script);
            if took {
                return Bool::YES;
            }
            unsafe { msg_send![super(self), handleEvent: event] }
        }

        #[unsafe(method(discardMarkedText))]
        fn discard_marked_text(&self) {
            self.ivars().discarded.set(self.ivars().discarded.get() + 1);
            unsafe { msg_send![super(self), discardMarkedText] }
        }
    }
);

impl ScriptedIme {
    /// Install a scripted input method on grid `id`.
    fn install(
        driver: &mut MacosTestDriver,
        id: WidgetId,
        script: impl FnMut(&NSEvent, &AnyObject) -> bool + 'static,
    ) -> Retained<Self> {
        let view = driver.input_view(id).expect("the grid's view");
        let mtm = MainThreadMarker::new().expect("the main thread");
        let this = Self::alloc(mtm).set_ivars(ImeIvars {
            script: RefCell::new(Some(Box::new(script))),
            discarded: Cell::new(0),
        });
        // SAFETY: `initWithClient:` takes an NSTextInputClient; the grid's
        // view is one.
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithClient: &*view] };
        driver
            .set_cells_input_context(id, Some(Retained::into_super(this.clone())))
            .unwrap();
        this
    }
}

fn mark(client: &AnyObject, text: &str) {
    let text = NSString::from_str(text);
    // SAFETY: the client is an NSTextInputClient.
    unsafe {
        let _: () = msg_send![
            client,
            setMarkedText: &*text,
            selectedRange: NSRange::new(text.length(), 0),
            replacementRange: NSRange::new(usize::MAX >> 1, 0)
        ];
    }
}

fn insert(client: &AnyObject, text: &str) {
    let text = NSString::from_str(text);
    // SAFETY: as in `mark`.
    unsafe {
        let _: () = msg_send![
            client,
            insertText: &*text,
            replacementRange: NSRange::new(usize::MAX >> 1, 0)
        ];
    }
}

fn has_marked(client: &AnyObject) -> bool {
    // SAFETY: as in `mark`.
    unsafe { msg_send![client, hasMarkedText] }
}

/// The base character of a press, and whether Option was held.
fn base(event: &NSEvent) -> (String, bool) {
    let text = event
        .charactersIgnoringModifiers()
        .map(|s| s.to_string())
        .unwrap_or_default();
    (
        text,
        event.modifierFlags().contains(NSEventModifierFlags::Option),
    )
}

// ---------------------------------------------------------------------------
// Keys (§6.4, §6.9)

/// AppKit's own text system, no script: letters come back as
/// `insertText:` (step 1, one `CellText` each), Return as
/// `doCommandBySelector:`, so it goes on to the core, which gives it to the
/// program (step 7); the default button does not fire.
fn keys_plain_typing_is_text_and_return_is_the_programs() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    press(&mut driver, Key::Character('l'), Modifiers::NONE);
    press(&mut driver, Key::Character('s'), Modifiers::SHIFT);
    press(&mut driver, Key::Enter, Modifiers::NONE);
    press(&mut driver, Key::Escape, Modifiers::NONE);
    press(&mut driver, Key::ArrowUp, Modifiers::NONE);
    assert_eq!(
        sent(&mut driver, id),
        [
            "text \"l\"",
            "text \"S\"",
            "key Enter",
            "key Escape",
            "key ArrowUp"
        ]
    );
    assert_eq!(
        heard.program(),
        ["text:l", "text:S", "Enter", "Escape", "ArrowUp"]
    );
    assert_eq!(heard.window(), "", "neither OK nor Cancel fired");
}

/// A dead-key layout: Option-e marks ´, then e commits é. One `CellText`,
/// the composition before it and its end after it; the program hears é
/// once and no key.
fn keys_a_dead_key_and_its_letter_are_one_text() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    ScriptedIme::install(&mut driver, id, |event, client| {
        let (base, option) = base(event);
        match (base.as_str(), option, has_marked(client)) {
            ("e", true, false) => mark(client, "\u{b4}"),
            ("e", false, true) => insert(client, "\u{e9}"),
            _ => return false,
        }
        true
    });
    press(&mut driver, Key::Character('e'), Modifiers::ALT);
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

/// A Japanese input method: k, a mark か; Return accepts it. The program
/// hears か once and no Return, and the default button does not fire.
fn keys_a_japanese_commit_with_return_is_one_text_and_no_return() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    ScriptedIme::install(&mut driver, id, |event, client| {
        match base(event).0.as_str() {
            "k" => mark(client, "k"),
            "a" => mark(client, "\u{304b}"),
            "\r" if has_marked(client) => insert(client, "\u{304b}"),
            _ => return false,
        }
        true
    });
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
    // Return with nothing marked is the program's again.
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
    ScriptedIme::install(&mut driver, id, |event, client| {
        match base(event).0.as_str() {
            "k" => mark(client, "k"),
            "\u{1b}" if has_marked(client) => mark(client, ""),
            _ => return false,
        }
        true
    });
    press(&mut driver, Key::Character('k'), Modifiers::NONE);
    press(&mut driver, Key::Escape, Modifiers::NONE);
    assert_eq!(sent(&mut driver, id), ["compose \"k\" 1", "compose \"\" 0"]);
    assert_eq!(heard.program(), Vec::<String>::new());
    assert_eq!(heard.window(), "", "the cancel button did not fire");
    assert_eq!(driver.cells_marked_text(id).unwrap(), None);
}

/// The focus leaves during a composition: the input method is reset
/// (`discardMarkedText`), the marked text dropped with one empty
/// `CellComposition`, and nothing is committed to the program.
fn keys_a_composition_when_the_focus_leaves_is_dropped() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    let ime = ScriptedIme::install(&mut driver, id, |event, client| {
        if base(event).0 == "k" {
            mark(client, "k");
            return true;
        }
        false
    });
    press(&mut driver, Key::Character('k'), Modifiers::NONE);
    assert_eq!(sent(&mut driver, id), ["compose \"k\" 1"]);
    let other = only(&driver, WidgetKind::TextInput);
    driver.perform(other, NativeAction::Focus);
    driver.pump(SETTLE);
    assert!(!driver.cells_focused(id).unwrap());
    assert_eq!(sent(&mut driver, id), ["compose \"\" 0"]);
    assert_eq!(heard.program(), ["focus:false"], "nothing committed");
    assert!(
        ime.ivars().discarded.get() >= 1,
        "the input method was reset"
    );
    assert_eq!(driver.cells_marked_text(id).unwrap(), None);
    assert_eq!(heard.window(), "");
}

/// A press the input method takes without any text or composition (an
/// input method's own shortcut, here Return): it ends at step 1. Nothing
/// goes to the core, the program, or the window's default button.
fn keys_a_press_the_input_method_takes_reaches_no_one() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    ScriptedIme::install(&mut driver, id, |event, _| base(event).0 == "\r");
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(sent(&mut driver, id), Vec::<String>::new());
    assert_eq!(heard.program(), Vec::<String>::new());
    assert_eq!(heard.window(), "", "the default button did not fire");
    // The same key, not taken, is the program's.
    ScriptedIme::install(&mut driver, id, |_, _| false);
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(sent(&mut driver, id), ["key Enter"]);
    assert_eq!(heard.program(), ["Enter"]);
}

/// macOS's AltGr: Option with a letter types the layout's character (the
/// layout says which: here ™ for Option-2, as on U.S.); it is step 1's,
/// text only. With `.option_key(Meta)` the press skips the text system and
/// the program gets the key with Alt.
fn keys_option_text_is_the_layouts_and_meta_is_a_key() {
    let layout = |event: &NSEvent, client: &AnyObject| {
        if base(event) == ("2".to_string(), true) {
            insert(client, "\u{2122}");
            return true;
        }
        false
    };
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    ScriptedIme::install(&mut driver, id, layout);
    press(&mut driver, Key::Character('2'), Modifiers::ALT);
    assert_eq!(sent(&mut driver, id), ["text \"™\""]);
    assert_eq!(heard.program(), ["text:™"]);
    drop(driver);

    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g.option_key(OptionKey::Meta));
    let ime = ScriptedIme::install(&mut driver, id, layout);
    press(&mut driver, Key::Character('2'), Modifiers::ALT);
    let alt = format!("{:?}+Character('2')", Modifiers::ALT);
    assert_eq!(sent(&mut driver, id), [format!("key {alt}")]);
    assert_eq!(heard.program(), [alt]);
    let _ = ime;
}

/// ⌘ combinations skip the text system: ⌘⇧V goes on to the window's
/// shortcut (step 6), ⌘A is the grid's Select All (step 4); neither
/// reaches the program.
fn keys_command_shortcuts_go_to_the_window_and_copy_is_the_grids() {
    let heard = Heard::default();
    let (mut driver, id) = focused_console(&heard, |g| g);
    let ime = ScriptedIme::install(&mut driver, id, |_, _| {
        panic!("a ⌘ press must not reach the input method")
    });
    press(
        &mut driver,
        Key::Character('v'),
        Modifiers::META | Modifiers::SHIFT,
    );
    assert_eq!(heard.window(), "V", "the window's shortcut fired");
    press(&mut driver, Key::Character('a'), Modifiers::META);
    let events = sent(&mut driver, id);
    assert!(
        events.iter().all(|e| e.starts_with("key ")),
        "keys only: {events:?}"
    );
    assert_eq!(heard.program(), Vec::<String>::new());
    let cells = driver.cells(id).unwrap();
    assert!(!cells.selection.is_empty(), "⌘A selected all");
    let _ = ime;
}

/// The driver focuses a grid as a click does: its window becomes key and
/// the grid first responder, so the core hears the focus (the program gets
/// `Focus(true)` and the cursor blinks). Another window of the app is key
/// first, so the driver has to make the grid's window key.
fn focusing_a_grid_in_a_window_that_is_not_key_reports_the_focus() {
    let heard = Heard::default();
    let app = console_app(&heard, |g| g)
        .window(Window::new("Other", || Text::new("other window").into()));
    let mut driver = driver(app);
    // The platform's blink is steady under reduced motion, which a desktop
    // may have on (CI's runner): hold the default environment.
    let platform = driver.platform_environment();
    eprintln!("platform reduce_motion: {}", platform.reduce_motion);
    driver.simulate_environment(Some(Environment::default()));
    driver.pump(SETTLE);
    let id = only(&driver, WidgetKind::CellGrid);
    make_key(&mut driver, WindowId(2));
    assert!(!driver.window(WindowId(1)).unwrap().isKeyWindow());
    driver.perform(id, NativeAction::Focus);
    driver.pump(SETTLE);
    assert!(
        driver.cells_focused(id).unwrap(),
        "the grid is first responder"
    );
    assert!(
        driver.window(WindowId(1)).unwrap().isKeyWindow(),
        "its window became key"
    );
    assert_eq!(heard.program(), ["focus:true"], "the core heard the focus");
    let cursor = driver.cells(id).unwrap().cursor.expect("a cursor");
    assert!(cursor.blink, "a focused grid's cursor blinks");
}

// ---------------------------------------------------------------------------
// Accessibility (§6.8)

/// A console of 40 × 6 with a history; the sender is for a writer thread.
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
        .size(420.0, 320.0),
    )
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

/// The AppKit sequence of §6.8 — the value, the insertion point's line,
/// the string of that line, then setting the selected range — while a
/// writer on another thread holds the grid's lock for 200 ms: each answer
/// comes within 20 ms, from the published text, and setting the range
/// changes the core's selection.
fn a11y_sequence_answers_quickly_while_a_writer_holds_the_lock() {
    let sender = Rc::new(RefCell::new(None));
    let handle = Rc::new(RefCell::new(None));
    let mut driver = driver(writer_app(6, sender.clone(), handle.clone()));
    let id = only(&driver, WidgetKind::CellGrid);
    let sender = sender.borrow().clone().expect("the grid's sender");
    let handle = handle.borrow().clone().expect("the grid's handle");
    let mut line = 0;
    handle.update(|f| write_lines(f, &mut line, 20));
    driver.run_for(SETTLE);
    let view = driver.input_view(id).expect("the grid's view");

    let (locked, wait) = mpsc::channel();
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
        assert!(
            took < Duration::from_millis(20),
            "{what} took {took:?} while the writer held the lock"
        );
    };
    let mut value = String::new();
    timed("value", &mut || {
        let v: Option<Retained<AnyObject>> = unsafe { msg_send![&*view, accessibilityValue] };
        value = v
            .and_then(|v| v.downcast::<NSString>().ok())
            .map(|s| s.to_string())
            .unwrap_or_default();
    });
    let visible: Vec<String> = (14..20).map(|n| format!("L{n}")).collect();
    assert_eq!(value, visible.join("\n"), "the value is the visible text");
    let mut caret_line = 0isize;
    timed("insertion point line", &mut || {
        caret_line = unsafe { msg_send![&*view, accessibilityInsertionPointLineNumber] };
    });
    let mut text = String::new();
    timed("string for the line", &mut || {
        let range: NSRange = unsafe { msg_send![&*view, accessibilityRangeForLine: caret_line] };
        let s: Option<Retained<NSString>> =
            unsafe { msg_send![&*view, accessibilityStringForRange: range] };
        text = s.map(|s| s.to_string()).unwrap_or_default();
    });
    assert_eq!(text.trim_end(), "L19", "the cursor's line");
    timed("set the selected range", &mut || {
        let range: NSRange =
            unsafe { msg_send![&*view, accessibilityRangeForLine: caret_line - 1] };
        let range = NSRange::new(range.location, 3);
        let _: () = unsafe { msg_send![&*view, setAccessibilitySelectedTextRange: range] };
    });
    assert!(
        held.elapsed() < Duration::from_millis(200),
        "the sequence ran while the lock was held"
    );
    writer.join().unwrap();
    driver.run_for(SETTLE);
    assert_eq!(handle.selected_text().as_deref(), Some("L18"));
    let selected: NSRange = unsafe { msg_send![&*view, accessibilitySelectedTextRange] };
    assert_eq!(selected.length, 3, "the selection changed");
}

// ---------------------------------------------------------------------------
// Box drawing (§6.5)

/// A box drawn grid at `scale`: every pixel row that is a horizontal line
/// and every pixel column that is a vertical one is one unbroken run of
/// ink across the box, so cells join without gaps.
fn box_drawn_lines_join_without_gaps_at_1x_and_2x() {
    let sender = Rc::new(RefCell::new(None));
    let handle = Rc::new(RefCell::new(None));
    let mut driver = driver(writer_app(10, sender, handle.clone()));
    let id = only(&driver, WidgetKind::CellGrid);
    let handle = handle.borrow().clone().expect("the grid's handle");
    let lines = [
        "┌──┬──┐ ╔══╦══╗ ┏━━┳━━┓",
        "│  │  │ ║  ║  ║ ┃  ┃  ┃",
        "├──┼──┤ ╠══╬══╣ ┣━━╋━━┫",
        "│  │  │ ║  ║  ║ ┃  ┃  ┃",
        "└──┴──┘ ╚══╩══╝ ┗━━┻━━┛",
        "▀▄█▌▐░▒▓",
    ];
    handle.update(|f| {
        for (row, line) in lines.iter().enumerate() {
            f.put(row as u16, 0, line, CellStyle::new());
        }
        f.cursor(None);
    });
    let view = driver.input_view(id).expect("the grid's view");
    for scale in [1.0, 2.0] {
        driver.simulate_scale(WindowId(1), scale as f32).unwrap();
        driver.run_for(SETTLE);
        let cells = driver.cells(id).unwrap();
        assert!(cells.rows[0].starts_with("┌──┬──┐"), "{:?}", cells.rows);
        let rep = render_at(&view, scale);
        let shot = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/cells-native")
            .join(format!("box-{scale}x.png"));
        save_png(&rep, &shot);
        let (w, h) = (rep.pixelsWide(), rep.pixelsHigh());
        let background = pixel(&rep, w - 2, h - 2);
        let ink = |x: isize, y: isize| distance(pixel(&rep, x, y), background) > 0.35;
        // The three boxes, each 7 cells wide and 5 high, from the left.
        let (cell_w, cell_h) = driver.cells_cell_size(id).unwrap();
        for b in 0..3 {
            let x0 = ((f64::from(b) * 8.0) * cell_w * scale).round() as isize;
            let x1 = (((f64::from(b) * 8.0) + 7.0) * cell_w * scale).round() as isize;
            let y1 = (5.0 * cell_h * scale).round() as isize;
            // The pixel rows that are horizontal lines and the pixel
            // columns that are vertical ones: mostly ink across the box.
            let across: Vec<isize> = (0..y1)
                .filter(|&y| (x0..x1).filter(|&x| ink(x, y)).count() as isize * 10 >= (x1 - x0) * 7)
                .collect();
            let down: Vec<isize> = (x0..x1)
                .filter(|&x| (0..y1).filter(|&y| ink(x, y)).count() as isize * 10 >= y1 * 7)
                .collect();
            // Light and heavy lines: every line is one unbroken run. A
            // double line's inner stroke is meant to break where another
            // double line crosses or meets it (╦, ╬), so there only the
            // outer strokes, the box's edges, are whole.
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
                    "box {b} at {scale}×: a gap at x {} in the line at y {y}",
                    gap.unwrap()
                );
            }
            for &x in &columns {
                let first = (0..y1).find(|&y| ink(x, y)).unwrap();
                let last = (0..y1).rev().find(|&y| ink(x, y)).unwrap();
                let gap = (first..=last).find(|&y| !ink(x, y));
                assert!(
                    gap.is_none(),
                    "box {b} at {scale}×: a gap at y {} in the line at x {x}",
                    gap.unwrap()
                );
            }
            // Light and heavy boxes have 3 lines each way, the double one
            // 6; each at least a device pixel thick.
            let want = if b == 1 { 6 } else { 3 };
            assert!(
                across.len() >= want && down.len() >= want,
                "box {b} at {scale}×: found {} and {} line pixels, want {want} each way",
                across.len(),
                down.len()
            );
        }
        println!("box joins at {scale}×: no gaps");
    }
}

/// `view` drawn into a bitmap of `scale` pixels a point.
fn render_at(view: &NSView, scale: f64) -> Retained<NSBitmapImageRep> {
    let bounds = view.bounds();
    let (w, h) = (
        (bounds.size.width * scale).round() as isize,
        (bounds.size.height * scale).round() as isize,
    );
    // SAFETY: a fresh RGBA bitmap that allocates its own planes.
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            <NSBitmapImageRep as objc2::AllocAnyThread>::alloc(),
            std::ptr::null_mut(),
            w,
            h,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }
    .expect("a bitmap");
    rep.setSize(NSSize::new(bounds.size.width, bounds.size.height));
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
    rep
}

/// Write `rep` to `path` as a PNG, for the PR's evidence.
fn save_png(rep: &NSBitmapImageRep, path: &std::path::Path) {
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    // SAFETY: a bitmap rep encodes itself; no properties.
    let data = unsafe {
        rep.representationUsingType_properties(
            objc2_app_kit::NSBitmapImageFileType::PNG,
            &objc2_foundation::NSDictionary::new(),
        )
    };
    if let Some(data) = data {
        let _ = std::fs::write(path, data.to_vec());
        println!("saved {}", path.display());
    }
}

fn pixel(rep: &NSBitmapImageRep, x: isize, y: isize) -> [f64; 3] {
    let c = rep.colorAtX_y(x, y).expect("a pixel");
    [c.redComponent(), c.greenComponent(), c.blueComponent()]
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max)
}

// ---------------------------------------------------------------------------
// Presented rows (§9.7)

/// A writer thread puts out `Ln` on line `n` without pause while the
/// window moves and the user scrolls the history: every row of every
/// frame drawn shows the line it stands for, the rows of a frame are one
/// line apart, top to bottom, and the frame's top row is where the
/// scroll view says.
fn every_presented_row_shows_its_line_while_the_window_moves_and_scrolls() {
    let sender = Rc::new(RefCell::new(None));
    let handle = Rc::new(RefCell::new(None));
    let mut driver = driver(writer_app(10, sender.clone(), handle));
    let id = only(&driver, WidgetKind::CellGrid);
    let sender = sender.borrow().clone().expect("the grid's sender");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut line = 0;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                sender.update(|f| write_lines(f, &mut line, 3));
                std::thread::sleep(Duration::from_millis(2));
            }
            line
        })
    };
    let window = driver.window(WindowId(1)).expect("the window");
    let _ = driver.presented(id).unwrap();
    let mut frames = Vec::new();
    let started = Instant::now();
    let mut step = 0;
    while started.elapsed() < Duration::from_secs(4) {
        step += 1;
        let mut origin = window.frame().origin;
        origin.x += if step % 2 == 0 { 7.0 } else { -7.0 };
        origin.y += if step % 3 == 0 { 5.0 } else { -2.0 };
        window.setFrameOrigin(origin);
        let by = if step % 4 < 2 { -90.0 } else { 60.0 };
        driver.scroll_cells_by(id, by).unwrap();
        driver.run_for(Duration::from_millis(30));
        frames.extend(driver.presented(id).unwrap());
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let written = writer.join().unwrap();
    driver.run_for(SETTLE);
    frames.extend(driver.presented(id).unwrap());
    assert!(frames.len() > 20, "only {} frames drawn", frames.len());
    let mut rows = 0;
    for (n, frame) in frames.iter().enumerate() {
        for pair in frame.rows.windows(2) {
            assert_eq!(pair[1].index, pair[0].index + 1, "frame {n}: rows in order");
            assert!((pair[1].y - pair[0].y - f64::from(pair[0].height)).abs() < 0.01);
        }
        for row in &frame.rows {
            rows += 1;
            let shown = row.title.trim_end();
            let want = format!("L{}", row.index);
            assert!(
                shown.is_empty() || shown == want,
                "frame {n}: the row for line {} shows {shown:?}",
                row.index
            );
        }
    }
    // Settled: the top row drawn is the line at the clip's top edge.
    let last = frames.last().unwrap();
    let top = driver.cells_scrolled_line(id).unwrap();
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
    println!(
        "presented: {} frames, {rows} rows checked, {written} lines written, {step} moves and scrolls",
        frames.len()
    );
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

/// Full-screen redraw for 10 seconds, a frame a vsync: the render times
/// (patch taken plus drawn, UI thread) and the dropped frames at 60 Hz.
fn frame_times_of_a_full_redraw_are_reported() {
    let sender = Rc::new(RefCell::new(None));
    let mut driver = driver(big_app(sender.clone()));
    only(&driver, WidgetKind::CellGrid);
    let sender = sender.borrow().clone().expect("the grid's sender");
    let seconds = std::env::var("ALU_CELLS_REDRAW_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10u64);
    make_key(&mut driver, WindowId(1));
    let _activity = objc2_foundation::NSProcessInfo::processInfo().beginActivityWithOptions_reason(
        objc2_foundation::NSActivityOptions::UserInitiated
            | objc2_foundation::NSActivityOptions::LatencyCritical,
        &NSString::from_str("frame times"),
    );
    let _ = driver.frame_times().unwrap();
    let (stop, writer) = paced_writer(sender);
    let started = Instant::now();
    let mut times = Vec::new();
    while started.elapsed() < Duration::from_secs(seconds) {
        driver.run_for(Duration::from_millis(500));
        times.extend(driver.frame_times().unwrap());
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let frame = writer.join().unwrap();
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
    assert!(times.len() > 10, "frames were drawn");
}

/// A writer on another thread as fast as it can go, each frame numbered in
/// the corner: how often the number on screen changes, and how many
/// patches a frame took (reported; the patch rules gate headless).
fn a_fast_writer_shows_its_frame_number_often() {
    let sender = Rc::new(RefCell::new(None));
    let mut driver = driver(big_app(sender.clone()));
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
        driver.run_for(Duration::from_millis(100));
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
/// `ALU_CELLS_SOAK=1` to run it, as it is too long for every run): the
/// physical footprint after the first minute and at the end.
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
    let mut driver = driver(big_app(sender.clone()));
    let id = only(&driver, WidgetKind::CellGrid);
    let sender = sender.borrow().clone().expect("the grid's sender");
    let (stop, writer) = paced_writer(sender);
    let started = Instant::now();
    let mut first_minute = None;
    let minute = Duration::from_secs(seconds.min(60));
    while started.elapsed() < Duration::from_secs(seconds) {
        driver.run_for(Duration::from_millis(500));
        let _ = driver.presented(id).unwrap();
        let _ = driver.frame_times().unwrap();
        if first_minute.is_none() && started.elapsed() >= minute {
            first_minute = Some(footprint());
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let frame = writer.join().unwrap();
    let first = first_minute.unwrap_or_else(footprint);
    let end = footprint();
    let grown = end.saturating_sub(first);
    println!(
        "memory soak: {seconds} s, {frame} frames; footprint after the first minute {:.1} MB, at the end {:.1} MB, grown {:.2} MB; load {}",
        first as f64 / 1e6,
        end as f64 / 1e6,
        grown as f64 / 1e6,
        load()
    );
    assert!(grown < 5_000_000, "memory grew {grown} bytes");
}

/// The machine's load averages, which the reported numbers depend on.
fn load() -> String {
    std::process::Command::new("sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

/// This process's physical footprint, in bytes: what Activity Monitor
/// shows as its memory, compressed pages included, so memory pressure on
/// the machine does not make it look smaller.
fn footprint() -> u64 {
    #[repr(C)]
    struct RusageInfoV0 {
        uuid: [u8; 16],
        user_time: u64,
        system_time: u64,
        pkg_idle_wkups: u64,
        interrupt_wkups: u64,
        pageins: u64,
        wired_size: u64,
        resident_size: u64,
        phys_footprint: u64,
        proc_start_abstime: u64,
        proc_exit_abstime: u64,
    }
    extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut RusageInfoV0) -> i32;
    }
    let mut info = std::mem::MaybeUninit::<RusageInfoV0>::zeroed();
    // SAFETY: RUSAGE_INFO_V0 (0) fills a `rusage_info_v0`, which this
    // struct lays out.
    let ok = unsafe { proc_pid_rusage(std::process::id() as i32, 0, info.as_mut_ptr()) };
    assert_eq!(ok, 0, "proc_pid_rusage");
    // SAFETY: filled above.
    unsafe { info.assume_init() }.phys_footprint
}
