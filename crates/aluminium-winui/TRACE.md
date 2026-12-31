# The trace: shell and content, as the proof used them

For the author of the split (P2). The proof has no trait between shell and
content: `Session` in `src/xaml/app.rs` is both. This is the line as it runs
through that code, with what each call needs. "Shell" is what a window has
without XAML; "content" is what is in the island. What the proof does not do is
listed at the end, so nobody takes silence for "not needed".

## 1. The turns

There are three places where code runs, and all rules below name one of them.

| Turn | What it is | What may run there |
| --- | --- | --- |
| **loop** | the shell's `GetMessageW` loop, or our window procedure for the message `LATER` | the core, a batch, a change of XAML's tree |
| **procedure** | our window procedure inside a call of ours or of Windows' (`WM_SIZE`, `WM_ACTIVATE`, `WM_DPICHANGED`) | plain reads, the island's rectangle, the system's focus; for the core only `emit` |
| **handler** | a handler of XAML's | `emit` and `later`, nothing else |

- `emit(event)` puts an event into one queue and asks for a turn; `later()`
  only asks. A turn is one posted message (`LATER`) to a window of ours without
  a face; a second request before it arrives posts nothing.
- It is a posted message, not "the top of our loop", because a foreign loop
  (a task dialog, a menu, moving a window) dispatches it too. In a task dialog
  opened from the loop, edits in the other window reached the core while it was
  open.
- When `LATER` arrives while a handler of XAML's is on the stack
  (`local::in_handler`), it is posted again and nothing runs.
- `pump` is not re-entrant: a `LATER` that arrives while a batch is applied (a
  foreign loop in the app's own handler) returns at once. Such edits arrive
  after the dialog closes. Today's backend does the same.

## 2. The calls

### Shell to content

| Call in the proof | Turn | Re-entry to expect | What it carries |
| --- | --- | --- | --- |
| `Runtime::of_thread`, `Measurer::new` | before the core's `init`, no window yet | none | nothing; can fail, and then another backend is taken |
| `Island::new(hwnd)`, `set_content` | loop (batch) | `Loaded` comes later, as a handler | the parent's `HWND` |
| `Island::place(rect)` | loop and procedure | none seen | pixels in the parent's client area |
| canvas size (`Window::fit`) | loop and procedure | none seen | the content's size in units, without the shell's strips |
| `set_appearance` | loop (batch) | `ActualThemeChanged`, a handler | light, dark or the system's |
| `apply_one` for each widget mutation, in the batch's order | loop | `TextChanged`, `Checked` and others as handlers, some at once and some a frame later; a control's own setter can call back into a handler, so no `RefCell` is borrowed over a setter | the core's mutation |
| end of the batch: was the focused widget taken away? | loop | the system's focus messages, at once | which widget had the focus before the batch |
| `settle` (compositions that ended), `report_visible` (rows) | loop, before `pump` | none | nothing |
| `pre_translate(message)` | loop, for each message before `TranslateMessage` | handlers of XAML's, any number | the whole `MSG` |
| `focused()` | loop, when the queue is empty | none | nothing; the answer is a widget or none |
| `Focus(widget)` (`move_focus`) | loop, when the queue is empty | focus messages at once, handlers later | a widget; the answer is "not now" for a window that is not loaded |
| `navigate(First / Last)` | loop | as above | an end |
| `navigate(Restore)` | procedure (`WM_SETFOCUS`) | as above | nothing |
| `Island::drop`, elements dropped | loop, at `CloseWindow` and at the end | none seen | the island goes before its window |

### Content to shell

| Call in the proof | Turn | What the shell does |
| --- | --- | --- |
| `emit(event)` | handler, procedure or loop | queues it |
| `later()` | handler: `Loaded`, focus got or lost, a dialog closed | asks for a turn, to read the focus again |
| `leave(window, backwards)` (`TakeFocusRequested`) | handler | gives the focus to the strip or to the content's other end; `SetFocus` here worked |
| `fail(error)` | any | ends the session with the error |
| `retire(dialog)` | handler | drops the object on the next turn, not under its own handler |

### Focus: two questions in one order

`focused()` first asks Windows (`GetFocus`, and which of our windows it is in),
then XAML (`FocusManager` for that window's `XamlRoot`), then goes up from the
element to the nearest widget. Without the first question a window in the back
would report its last element. One difference is told at a time, the loss
first, and after each reply the question is asked again.

`WM_ACTIVATE` needs the shell to remember which child window had the keyboard
and to give it back: Windows gives it to the top-level window, and WinUI does
not take it from there.

## 3. Win32 types that go through the line

- `HWND`: the parent for an island; the answer of "who has the keyboard" (the
  island's own child window, `InputSiteWindowClass`, not ours).
- `MSG`, whole and unchanged, before `TranslateMessage`. Neither side may keep
  it and send it again later: a held key that is translated later got the text
  of another key (`VK_PACKET`).
- `RECT` in pixels, client area of the parent.
- The scale comes from the shell (`GetDpiForWindow`), never from XAML.
- No `HWND` of a widget: there is none. Everything in today's backend that
  looks a widget up by its window has to ask the content instead.
- Popups of XAML's are top-level windows of the process and not children of the
  shell's window: "is this window ours" cannot be answered with `IsChild`.

## 4. The order at the start

1. Per-monitor scaling for the process; the thread becomes an STA.
2. The thread's dispatcher queue; the application object;
   `WindowsXamlManager`; the styles.
3. An island in a window that is never shown, with an empty canvas, closed
   again: much of XAML fails only here.
4. Only now the app. A failure in 1 to 3 is the only moment another backend can
   take over; the start hooks then ran once, on the backend that was chosen.
5. Message window, measurer, capabilities, metrics, waker, `init`, first batch.
6. A new window is shown after the batch, when the queue is empty; the core
   hears its scale before that. Its content loads later, and a wanted focus
   waits for that.

## 5. The order at the end

1. The loop ends; `quit` is set, so late handlers find nothing to do; the waker
   is taken out.
2. Widgets, then for each window: island, then `HWND`; then the message window.
3. `Runtime::end`: the XAML manager, the application object, the thread's
   dispatcher queue. It must be the last thing the thread does with WinUI, and
   it must happen before the process ends.
4. Between two sessions on a thread the runtime may stay, or end and start
   again. Both ran three sessions without growing.

## 6. What to do otherwise

- **Keys need an answer, not a Boolean.** `pre_translate` only says "WinUI took
  it". The core's shortcuts (before the control, or after it) are not built in
  the proof; the line needs "offer, then tell whether the control used it".
- **Make "the queue is empty" a place in the line.** Focus reports, moving the
  focus, showing windows and row work all hang on it. In the proof it is an arm
  of `pump`; a renderer needs it as a call of its own.
- **`settle` belongs to the content.** The shell calls it before it takes an
  event, because the order of edits depends on it.
- **The batch needs a begin and an end** for the question "did it take the
  focused widget away". The proof asks around `apply`.
- **Reorder must be a move**, not out and in: that lost the focus of the moved
  control (`IUIElementCollection::Move` keeps it).
- **Text focus is a third focus**, beside the window's and XAML's. A field has
  its input context about one frame after it has the focus (17 ms in a probe).
  A password field must not have one.
- **The scale and the rectangle in one call**, before the core lays out. The
  proof reads the scale in several places.
- **Errors by name for the whole batch**: collecting them and failing once was
  more useful than stopping at the first.

## 7. What the proof does not say anything about

Pointer events and drag for custom surfaces, tooltips, toolbars, context menus,
file dialogs, the tray, cell grids, sheets, `SecureInput`, web views as
widgets, the test driver, two windows with different scales, moving a window
between screens, backdrops, right to left. Our painter, a web view and classes
of our own were shown in XAML's tree by probes, not through this line.
