# The Backend Contract

This document is the **normative specification** for Aluminium platform
backends (`aluminium-macos`, `aluminium-gtk`, `aluminium-windows`,
`aluminium-mobile`). The Rust types it refers to live in
`aluminium-core/src/protocol.rs`. The headless backend
(`aluminium-core/src/headless.rs`) enforces the testable parts of this
contract and is the reference implementation of batch application.

A backend is deliberately dumb: it owns native resources and the platform
event loop, and holds **no layout logic and no widget hierarchy** beyond a
flat `WidgetId → native handle` map. The core computes every frame.

## Control flow

```
fn run(self, core: UiCore) -> Result<(), AluError>
```

1. Call `core.set_measurer(...)` with a platform text measurer (see
   [Text measurement](#text-measurement)).
2. Call `core.init()` and apply the returned mutation batch in order.
3. Show the window(s) created by the batch.
4. Run the native event loop. For each user interaction, translate it to an
   `Event`, call `core.handle_event(event)`, and apply the returned batch —
   all on the main thread, one event at a time. Never call `handle_event`
   reentrantly (e.g. from inside applying a batch).
5. When a batch contains `Mutation::Quit` (always last in its batch), exit
   the event loop and return `Ok(())`.

**Lifecycle and quit policy.** The app, not the backend, decides when to
quit:

* **Zero windows is a valid running state.** Closing the last window is just
  a `CloseWindow`; keep the event loop running. The core itself emits `Quit`
  when the app's quit-on-last-window-closed policy (on by default) says so.
  Do not end the loop because the window count reached zero, and do not
  apply platform defaults that do (for example AppKit's
  `applicationShouldTerminateAfterLastWindowClosed` must return false, and
  a GTK `Application` must be held so it does not exit with no windows).
* **Explicit termination still works.** The platform's own quit request
  (Cmd-Q, the app menu's Quit, `WM_ENDSESSION`, a GTK `quit` action) ends
  the loop as before, whether or not windows are open.
* **Timers stop only when the core says so.** Stop a timer for its
  `StopTimer`, or all of them on `Quit`, and never because a window closed:
  the core sends `StopTimer` itself for the timers that die with a window.
  With the quit-on-last-window-closed policy off, app-owned timers
  therefore keep firing while no window is open; with it on, the batch
  that closes the last window ends with `Quit`.
* On `Quit` the core has already disposed every window's reactive state;
  destroy the native windows and widgets and return.
* **Startup runs in `init`, windows or not.** `core.init()` runs the app's
  start hooks (`App::on_start`) first, with the core current and no window
  current, then builds the app's windows, menu bar and status items, all
  with the core current (so `ui_handle()` works in every builder, and in
  the menu-bar and status-item builders' later rebuilds too). A backend
  needs nothing for this beyond the steps above: it must declare its
  capabilities and install its measurer and metrics before `init`, because
  a start hook may already open a window or start a timer, and the batch
  `init` returns may hold no `CreateWindow` at all (a menu-bar app). Keep
  the loop running in that case. Work a start hook's threads post before
  the waker is installed is not lost: `set_waker` calls the new waker at
  once when work is waiting.

`UiCore` is `!Send`; everything happens on the main thread.

## Coordinates and units

* All geometry is in **logical points**, y-down, origin at the top-left.
* The backend handles DPI/scale-factor conversion (AppKit and GTK do this
  natively; Win32 backends must be per-monitor DPI aware and multiply by
  `dpi / 96`).
* `Rect`s in `SetFrame` are relative to the widget's `NativeParent`:
  * `NativeParent::Window(id)` — relative to the window's **content area**
    top-left corner.
  * `NativeParent::ScrollContent(id)` — relative to the scrollable content's
    top-left corner, unaffected by the current scroll position.
  * `NativeParent::SurfaceContent(id)` — relative to the surface's bounds.
* Frames are snapped to **device pixels** by the core, at the window's
  backing scale factor (see [Scale and pixel snapping](#scale-and-pixel-snapping)).
  Apply them as given: do not round them again.
* **Font sizes are in the same logical units as geometry.** A `FontSize`
  of 13 is 13 logical units tall, exactly like a 13-unit frame, on every
  platform. Backends convert: AppKit uses the value as points unchanged;
  Win32 creates the font at `size × dpi / 96` pixels (the same factor as
  geometry, *not* `dpi / 72`); GTK sets an **absolute** size of `size`
  pixels (`pango::FontDescription::set_absolute_size(size × PANGO_SCALE)`),
  not a point size. The measurer must measure with the identical font, so
  layout and rendering agree.
* `CreateWindow.width/height` is the desired **content-area** size (excluding
  title bar / frame). If the OS grants a different size, send
  `Event::WindowResized` with the actual content size after showing.

## Widget kinds → native controls

| Kind          | AppKit                       | GTK 4                          | Win32                          |
|---------------|------------------------------|--------------------------------|--------------------------------|
| `Label`       | `NSTextField` (label style)  | `GtkLabel`                     | `STATIC` (`SS_LEFT`…)          |
| `Button`      | `NSButton` (momentary push)  | `GtkButton`                    | `BUTTON` (`BS_PUSHBUTTON`)     |
| `TextInput`   | `NSTextField` (editable)     | `GtkEntry`                     | `EDIT` (`ES_AUTOHSCROLL`)      |
| `Checkbox`    | `NSButton` (checkbox style)  | `GtkCheckButton`               | `BUTTON` (`BS_AUTOCHECKBOX`)   |
| `Slider`      | `NSSlider` (horizontal)      | `GtkScale` (horizontal)        | `msctls_trackbar32`            |
| `Scroll`      | `NSScrollView` + content view| `GtkScrolledWindow`+`GtkFixed` | child window with `WS_VSCROLL` |
| `TextArea`    | `NSTextView` in `NSScrollView`| `GtkTextView` in `GtkScrolledWindow` | `EDIT` (`ES_MULTILINE`…) |
| `Image`       | layer-backed `NSView`        | `GtkPicture`                   | `STATIC` (`SS_BITMAP`)         |
| `ProgressBar` | `NSProgressIndicator` (bar)  | `GtkProgressBar`               | `msctls_progress32`            |
| `Select`      | `NSPopUpButton`              | `GtkDropDown`+`GtkStringList`  | `COMBOBOX` (`CBS_DROPDOWNLIST`)|
| `Switch`      | `NSSwitch`                   | `GtkSwitch`                    | `BUTTON` (`BS_AUTOCHECKBOX`, empty text) |
| `RadioGroup`  | radio `NSButton`s in a container `NSView` | grouped `GtkCheckButton`s in a `GtkFixed` | owner-managed `BUTTON` (`BS_RADIOBUTTON`) children |
| `NumberInput` | `NSTextField` + `NSStepper`  | `GtkSpinButton`                | `EDIT` + `msctls_updown32` buddy |
| `Divider`     | `NSBox` (separator type)     | `GtkSeparator`                 | `STATIC` (`SS_ETCHEDHORZ`/`SS_ETCHEDVERT`) |
| `Shape`       | layer-backed `NSView` + `CAShapeLayer` | custom widget drawing a `GskPath` | child window drawn with Direct2D |

`Surface` and `SecureInput` are described under
[Visual layer additions](#visual-layer-additions), and `Shape` under
[Presentation primitives](#presentation-primitives).

The Win32 `Switch` mapping is a **documented fallback**: Win32 has no
native switch control, so it renders as an unlabeled checkbox. The headless
`Switch` sizes in logical points are 44×20 (Small), 54×24 (Regular) and
64×28 (Large), as on macOS 26. AppKit's come from the running system: on
macOS 15 a regular switch is 42×25. When the app gives a switch a different frame, the backend
may center the control at its natural size within it. AppKit does this
because stretching `NSSwitch` distorts it.

Positioning model per platform:

* **AppKit** — one flipped (`isFlipped = true`) plain `NSView` as the window
  `contentView`; widgets are subviews positioned with `setFrame:`. Autolayout
  stays off (`translatesAutoresizingMaskIntoConstraints` default is fine
  for frame-based layout; do not add constraints).
* **GTK 4** — a `GtkFixed` as the window child; widgets positioned with
  `fixed.put/move` and sized with `set_size_request`.
* **Win32** — widgets are child HWNDs of the top-level window, positioned
  with `MoveWindow`/`SetWindowPos`.

**Sibling order.** Native sibling order always equals **document order**:
the order of widgets in a depth-first walk of the view tree, restricted to
one native parent. `Create` carries `before: Option<WidgetId>`, an existing
sibling in the same native parent that the new widget goes immediately in
front of (`None` appends it), and `Reorder { id, before }` moves an existing
widget the same way. Keyboard focus order (the key-view loop on AppKit, Tab
order on Win32, focus chain on GTK) and the accessibility tree's child order
follow sibling order, so they follow document order too. Z-order between
siblings follows it as well: later siblings are drawn above earlier ones and
get pointer events first. Widgets can overlap (the overlay layer, absolutely
placed views; see [Z-order](#z-order-and-the-overlay-layer)), so a backend
must keep native z-order equal to sibling order, not just the frames
apart. `UiCore::document_order()` returns the
expected order per native parent, and the headless backend asserts after
every batch that its tracked sibling order equals it.

## Mutations

Apply strictly in batch order. Unknown ids are a contract violation (panic in
debug; ignore in release).

* `CreateWindow` — create the window (initially hidden), honoring `title`,
  content size, and min content size. Show it only after the whole initial
  batch is applied (so the first paint is fully laid out). `autosave`
  names the window's saved frame (see [Window frames](#window-frames)),
  `controls` what the user can do to the window, and `placement` where it
  opens (see [Window controls](#window-controls) and
  [Window placement](#window-placement)).
* `SetWindowTitle`.
* `SetWindowBackground { window, background }` — replace the background
  `CreateWindow` gave the window, as if it had been created with this one
  (see [Window backgrounds](#window-backgrounds)). Only sent to a backend
  that claims `window_background_updates`.
* `ShowFileDialog { id, window, kind, options }` — after the current batch is
  fully applied, present one native open/save panel for `window`, then deliver
  exactly one `FileDialogCompleted { id, path }` or `FileDialogFinished`
  event (see [File dialogs](#file-dialogs)). Cancellation is
  `path: None`. AppKit uses app-modal (`runModal`) `NSOpenPanel`/`NSSavePanel`
  dialogs and uses `window` only as a liveness check. Unsupported backends
  carry explicit TODOs and synthesize the single completion with `None`.
* `Create { id, kind, parent, props, before }` — create the native control,
  attach it to the given parent immediately before the sibling `before`
  (last when `None`), and apply all props. The same batch always contains a
  `SetFrame` for `id` afterward. See [sibling order](#widget-kinds--native-controls).
* `Reorder { id, before }` — move an existing widget within its native
  parent to sit immediately before `before` (last when `None`). Nothing else
  about the widget changes: not its state, its frame or its focus. The core
  emits it when a keyed list reorders, moving as few widgets as it can.
* `SetProp { id, prop }` — apply one property. Ignore props that don't apply
  to the widget's kind. See [Props](#props).
* `SetFrame { id, frame }` — position + size the widget.
* `SetScrollContentSize { id, width, height }` — set the scrollable extent
  of a `Scroll` widget. Content larger than the viewport scrolls (vertical
  scroll bar); the horizontal extent never exceeds the viewport width in
  practice.
* `Destroy { id }` — remove and free the native widget. The core emits
  destroys leaf-first: by the time a `Scroll` is destroyed, everything
  parented to its content area is already gone.
* `CloseWindow` — close/hide the window. Do **not** exit the loop.
* `Focus { id }` — after the batch is fully applied, give `id` keyboard
  focus and make its window key. Ignore a request for a widget that is
  hidden, disabled, or cannot take focus. The core puts focus requests at
  the end of a batch, after the frames. Report the resulting change with
  `FocusChanged`. A backend that scrolls to what gets the focus does not
  where the pointer is held on it, on something in it or on something it is
  in: a drag stays on what it was started on, and a click that a press on a
  row of a radio group began ends on that row.
* `Quit` — exit the loop after this batch.
* `SetMenuBar`, `SetStandardMenuBar`, `SetMenuItemState`, `ShowContextMenu`,
  `CloseContextMenu` — see [Menus](#menus).
* `ReloadWebView` — see [Web views](#web-views).
* `ShowAlert`, `ShowAppAlert` — see [Alerts](#alerts).
* `FocusWindow { window }` — see
  [Window focus and activation](#window-focus-and-activation).
* `Transaction` — see [Transactions](#transactions).

## Props

| Prop            | Applies to                          | Notes |
|-----------------|-------------------------------------|-------|
| `Text`          | Label, Button, Checkbox, TextInput, TextArea, Surface | For `TextInput`/`TextArea` see the controlled-input rule below. On a `Surface` with the `Group` role it is the accessible **value** (the drawn date field's whole date in words), and so on one with the `ColorWell` role (its colour in words); not drawn; an empty text removes it. |
| `Placeholder`   | TextInput                           | |
| `Checked`       | Checkbox, Switch                    | Must not fire `Toggled`. |
| `Value`         | Slider, ProgressBar, NumberInput    | Must not fire `ValueChanged`. ProgressBar: see the indeterminate rule below. NumberInput: see the number-input rules below. |
| `Range`         | Slider, ProgressBar, NumberInput    | Sent at create; may be re-sent. NumberInput: see the number-input rules below. |
| `Enabled`       | Button, TextInput, Checkbox, Slider, TextArea, Select, Switch, RadioGroup, NumberInput | |
| `FontSize`      | Label, Button, Checkbox, TextInput, TextArea, RadioGroup, NumberInput | Logical points. Use the platform's default UI font at that size. |
| `Bold`          | Label                               | |
| `TextColor`     | Label                               | `None` restores the platform default (important for dark mode). A [colour value](#colours). |
| `Wrap`          | Label                               | Multi-line word wrap within the frame. |
| `Align`         | Label                               | Horizontal alignment within the frame. |
| `Source`        | Image                               | File path; see the image rule below. |
| `Symbol`        | Image                               | SF Symbol name on Apple platforms; unsupported backends render empty. |
| `ImageTint`     | Image                               | Caller [colour](#colours) for a symbol; ignored for path images and currently a no-op outside AppKit. |
| `Fit`           | Image                               | See the image rule below. |
| `Indeterminate` | ProgressBar                         | See the indeterminate rule below. |
| `Items`         | Select, RadioGroup                  | Must not fire `SelectionChanged`; see the select rules below. |
| `Selected`      | Select, RadioGroup                  | Must not fire `SelectionChanged`; see the select rules below. |
| `Step`          | NumberInput, Slider                 | NumberInput: arrow-click increment; `1.0` when never applied. Slider: see the slider rules below; `0.0` (every value) when never applied. Must not fire `ValueChanged`. |
| `MaxRestarts`   | WebView                             | How often in a row a page whose process ended is loaded again; `3` when never applied. See [Web views](#web-views). |
| `WebKeys`       | WebView                             | Who gets a key first that is pressed in the page (`WebKeys`): `AppFirst` (also when never applied, and for a value the backend does not know) or `PageFirst`. Takes effect from the next key, and the page stays. Needs `web_view_keys`. See [Web views](#web-views). |
| `ScrollBars`    | Scroll, TextArea                    | `Auto` (the platform's; Fluent's overlay bars on Windows), `Overlay` or `Classic` (a bar in a gutter of its own); `Auto` when never applied, and for a value the backend does not know. A backend that cannot draw both may treat every value as `Auto`. A measurer reports the gutter per value (`TextMeasurer::scrollbar_inset_for`). Win32 decides a text area's at creation. |
| `TextTabKey`    | TextArea                            | What Tab does: `MovesFocus` (also when never applied, and for a value the backend does not know) or `InsertsTab`. The rule is `TextTabKey::press`; see [Focus and keyboard](#focus-and-keyboard). |
| `FocusRing`     | Surface                             | Whether it has a focus ring (`FocusRingVisibility`): `Platform` (also when never applied, and for a value the backend does not know), `Shown` or `Hidden`. See [Focus and keyboard](#focus-and-keyboard). |
| `Hidden`        | every kind                          | See the visibility rule below. |
| `Tooltip`       | every kind                          | Pointer-hover help text; an empty string removes it. |
| `AccessibilityLabel`, `AccessibilityHelp`, `AccessibilityHidden`, `AccessibilityIdentifier` | every kind | See [Accessibility](#accessibility). |
| `AccessibilityRole` | Surface, Image                  | See [Accessibility](#accessibility). |
| `Focusable`     | Surface                             | See [Focus and keyboard](#focus-and-keyboard). A surface with the `Cell` role and `Enabled(false)` is disabled to assistive technology but still takes focus and keys (an unavailable day in the drawn calendar); any other disabled surface takes neither. |
| `KeyEquivalent`, `ButtonRole` | Button (`ButtonRole` also on a clickable Surface, with `surface_button_roles`; `KeyEquivalent` with `surface_key_equivalents`) | See [Focus and keyboard](#focus-and-keyboard). |
| `ButtonStyle`   | Button                              | `Bordered` (default), `Prominent` (accent-filled primary action), `Plain` (borderless), `Link` (hyperlink-styled). AppKit bezel style and tint; GTK CSS classes (`suggested-action`, `flat`, `link`); on Win32 a real `BUTTON` drawn as WinUI's standard, accent, subtle and hyperlink button (`win32/button.rs`), a `Bordered` one with `ButtonRole::Default` as the accent one. |
| `ControlSize`   | Button, TextInput, SecureInput, Checkbox, Slider, Select, Switch, RadioGroup, NumberInput | `Small`, `Regular` (default), `Large`. AppKit `NSControlSize`; GTK CSS classes; may be a no-op on Win32. Intrinsic sizes per control size come from the platform metrics (WS-2), not from the backend resizing frames. |
| `LineLimit`     | Label                               | At most this many lines (`0`: no limit). The core measures at most that many lines; draw at most that many, truncating the last according to `Truncation`. |
| `Truncation`    | Label                               | `None` (clip), `End` or `Middle` ellipsis when the text does not fit its frame. The core measures a truncating single-line label's minimum width as zero, so it can shrink in a row. |
| `Selectable`    | Label                               | The user can select and copy the text (AppKit `selectable`, GTK `selectable`, Win32 a read-only edit or equivalent). |
| `ContextMenu`   | every kind                          | See [Context menus](#context-menus). |
| `PointerEvents` | Surface, Shape                      | See [Pointer events](#pointer-events). |
| `Cursor`        | every kind                          | See [Pointer events](#pointer-events). |
| `Shadow`, `CornerRadii` | Surface                     | See [Surface additions](#surface-additions). |
| `Opacity`       | Surface, Shape                      | See [Surface additions](#surface-additions). |
| `Path`, `Fill`, `Stroke` | Shape                      | See [Shape](#shape). |

**Controlled-input rule (TextInput.Text, TextArea.Text):** programmatic
`SetProp(Text)` must not move the caret or clear the selection when the new
value **equals** the widget's current native text — in that case do nothing.
(The core already suppresses most echoes; this is defense in depth.) When
the value genuinely differs (e.g. the app clears the field), replace the
text; caret-to-end is acceptable.

**Select rules (Select and RadioGroup):** applying `Items` replaces the
option list and **keeps the current selection** when its index is still in
range, otherwise clamps it to the last item (the first if the list is
empty) — silently. Applying `Selected` clamps the index to the current item
count — silently. Neither prop, nor the clamping it causes, ever emits
`SelectionChanged`; only a real user pick does. The core guarantees that
`Items` precedes `Selected` within a single `Create`'s props, so the
initial selection is applied against the initial list. The headless applier
(`headless.rs`) is the reference implementation of the clamping. A
`RadioGroup` inherits these rules **verbatim** — it is one logical widget
with one `WidgetId`, however many native controls the backend composes it
from.

**RadioGroup row placement:** laying out the rows inside the frame is
mechanical, not layout: rows follow the core's measure model — row `i`
starts at `i × (row_h + RADIO_ROW_GAP)` from the frame's top, where `row_h`
is the native control's natural (text-line) height and `RADIO_ROW_GAP`
(8 pt, exported by `aluminium-core`) is the inter-row gap. Each native
control is placed at its natural size, centered in its row on an integer
offset, left-aligned. Rows are top-aligned: a frame taller than the
measured height leaves the slack at the bottom — never distribute it into
the pitch, which lands rows on fractional pixel offsets.

**Slider rules:** with a `Step` above zero, the user can put the slider only
on `min`, `min + step`, `min + 2 * step` and so on, and on `max`, whose last
step may be shorter. A drag goes to the nearest of them
(`protocol::snap_to_step`) and reports `ValueChanged` only when that
changes; an arrow key, the scroll wheel and an assistive app's increment go
to the next (`protocol::next_step`). An applied `Value` is shown as it is,
on a step or not. No tick marks are drawn: the control looks as it does
without a step. Requires `slider_step`. Without it the core drops `Step` and
rounds what is reported, so the app's value is always on a step, but the
thumb may rest between two until the next `Value`.

**NumberInput rules:** an arrow click (up/down) changes the value by `Step`,
clamps it to the range, and emits `ValueChanged`. A number that is typed and
not committed yet is committed first, with a `ValueChanged` of its own, and
the click then steps from the value the app leaves there. Typed edits commit on
**Enter or focus loss**: parse the text; if it parses, clamp to the range
and emit `ValueChanged`; if it does not parse, revert the display to the
last committed value and emit **nothing**. Programmatic `Value`/`Range`/
`Step` application never emits: an applied `Value` is clamped to the range,
and a newly applied `Range` re-clamps the current value — both silently
(`headless.rs` is the reference). Display values as plain decimals without
trailing zeros (`5`, `2.5`).

**Divider rule:** a divider has no props and emits no events. Its
orientation is inferred from the frame at `SetFrame` time:
`width >= height` means **horizontal**, else vertical. A later `SetFrame`
that flips the comparison must update the native orientation (restyling or
recreating the control is fine).

**Image rule:** `Source` is a file path, absolute or relative to the process
working directory. A source that fails to load (missing file, undecodable
data) renders as an **empty** widget — logging (e.g. `eprintln!`) is fine,
panicking is not. `Fit` selects how the image scales into its frame:
`Contain` (default) preserves aspect ratio and letterboxes; `Cover`
preserves aspect ratio and crops — the backend **must clip** the overflow to
the frame; `Stretch` fills both axes independently.

`Symbol` selects an SF Symbol by name on macOS and iOS and replaces any path
source; an unknown name renders empty. Win32 maps the common SF Symbol names
to the core's icon drawings (an unmapped name renders empty) and declares
`symbol_images`. GTK currently renders symbols empty with an explicit TODO. `ImageTint` colors the symbol on AppKit
(hierarchical rendering is acceptable); without it AppKit uses
`secondaryLabelColor`. Tint is currently a no-op on GTK, Win32, and iOS.

**ProgressBar indeterminate rule:** while `Indeterminate(true)` is applied,
show the platform's indeterminate/marquee/pulse animation and **ignore**
`Value` (still record it). When it flips back to `false`, show the most
recently applied `Value` again.

**Visibility rule (`Hidden`):** `Hidden(true)` hides the native widget and
everything parented to it (a surface's or scroll's content) **without
destroying anything**: native state, text, selection and scroll position
survive, and `Hidden(false)` shows the same widget again. A hidden widget
cannot take focus; if it had focus, move focus away (reporting
`FocusChanged`). Layout is the core's job: a hidden view takes no space, and
the core sends no `SetFrame` for widgets inside a hidden subtree (one
created hidden still gets the `SetFrame` every `Create` has). The core also
hides views that have no native widget (a `Column`, say) by sending
`Hidden(true)` to the native widgets they contain; widgets inside a hidden
surface or scroll get no prop of their own, because their native parent
already hides them.

**Props that must not echo events:** applying `Checked`, `Value`, `Text`,
`Items`, `Selected`, `Range`, or `Step` programmatically must never emit
`Toggled`/`ValueChanged`/`TextChanged`/`SelectionChanged` back to the core.
This covers every widget the prop applies to — a `Switch`'s `Checked` and a
`NumberInput`'s `Value` are as silent as a `Checkbox`'s and a `Slider`'s.
If the platform fires its change notification on programmatic sets (GTK
does, Win32 EN_CHANGE does), the backend must guard against it (e.g. a
`suppress_events` flag during batch application).

**A queued value of the user's:** a backend that tells the core of a change
at once needs none of this. One that queues events has a time in which a
control shows a value of the user's that the core has not heard of, and what
the core writes to that control then is older than what the user did. The
user's value wins, in the control as in the app: the core takes the last value
it hears for what the control shows, and sends nothing to correct it. So,
while a `Toggled`, `ValueChanged`, `SelectionChanged`, `DateChanged` or
`ColorChanged` of a widget is queued:

* a `SetProp` of that value (`Checked`, `Value`, `Selected`, `DateValue`,
  `WellColor`) is not applied, whatever the batch comes from: an answer to an
  event, a timer, a posted task;
* everything else is applied at once, `Range`, `Items`, `Step` and
  `DateLimits` too. If one of these came, the control gets the last queued
  value once more, silently, when its turn comes and before the core hears it;
* a queued value may turn out not to be told (its control is behind a dialog
  by then). If it was the last one, the control gets the last write that was
  held back or, if a value of the user's was told since that write, that value;
* `Destroy` ends all of it: a widget that has the id later starts afresh.

Two differences between the app and the control are left, which there are
without a queue too. A value outside the limits: the control shows the nearest
one it can, and the app keeps what the user gave. A queued value that is not
told while the app has written none: the control keeps it, and the app has its
old one.

`aluminium_core::protocol::UntoldValues` keeps this account. The Windows shell
has it for both of its contents, and so does iOS. It does so for text too, which
has a rule of its own: see "A queued edit" under
[Text input and IME composition](#text-input-and-ime-composition).

## Colours

`TextColor`, `Background`, `BorderColor`, `ImageTint` and
`WindowBackground::Solid` carry a `ColorValue`:

* `ColorValue::Rgba` is a concrete 8-bit sRGB colour with alpha. Apply it
  as is.
* `ColorValue::System(SystemColor)` names a platform colour (label,
  secondary label, accent, window background, separator, ...). The backend
  resolves it, ideally to the platform's own dynamic colour so it follows
  light/dark appearance, accent colour and increased contrast without the
  core re-sending anything.

`SystemColor::Link` is the accent used as text: links, and text or
glyphs in the accent hue on the window or a control background. Map it to
the platform's accent-as-text colour (AppKit `linkColor`, WinUI
`AccentTextFillColorPrimary`, libadwaita `accent_color`, which is lighter
than `accent_bg_color` in dark mode), not to the accent fill, so it keeps
text contrast on the window. `SystemColor::Accent` is the fill.

Two system colours name the text that sits on a fill rather than on the
window (WS-1 Phase D2, protocol version 3):

* `SystemColor::TextOnAccent`: text and glyphs on an accent fill, such as
  a prominent button's label (AppKit `alternateSelectedControlTextColor`,
  WinUI `TextOnAccentFillColorPrimary`, libadwaita `accent_fg_color`).
* `SystemColor::SelectedContentText`: text on
  `SelectedContentBackground`, such as a selected row's title (AppKit
  `alternateSelectedControlTextColor`, Win32 `COLOR_HIGHLIGHTTEXT`, GTK
  `theme_selected_fg_color`).

Map each to the platform's own colour for that pairing, so it reads on the
fill it pairs with (`Accent`, `SelectedContentBackground`) in both
appearances and in high contrast. Both are white in the placeholder
tables. Selected text must meet the 4.5:1 text rule. Text on the accent
has one native exception: white on macOS's dark accent is 3.65:1, the
platform's own pairing, so that pair is held to 3:1 instead.

A backend that does not map system colours yet resolves them through
`SystemColor::placeholder_rgba`, a static light-appearance table, and must
leave `Capabilities::system_colors` false. The headless backend does the
same, so its `FakeWidget` colour fields (`text_color`, `background`,
`border_color`, `image_tint`) and a `FakeWindow`'s `Solid` background
always hold the effective concrete `Rgba`.

## Events

* `Clicked` — button activated (mouse or keyboard).
* `TextChanged { text }` — after every user edit of a text input or text
  area, with the full new value.
* `Submitted` — Enter pressed in a text input (in addition to any
  `TextChanged`). Text inputs only: a text area emits no `Submitted`. There
  Enter inserts a newline, unless Control or Command is held and a shortcut
  takes it (step 2 of [Keyboard dispatch](#keyboard-dispatch)).
* `Toggled { value }` — user toggled a checkbox or flipped a switch;
  `value` is the new state.
* `ValueChanged { value }` — user moved a slider (send continuously during
  drag), or committed a number-input change (arrow click, or a typed edit
  committed by Enter/focus loss — see the number-input rules).
* `SelectionChanged { index }` — the **user** picked an option in a select
  or radio group. Never emitted for `Items`/`Selected` prop applications or
  the clamping they cause.
* `TextEdited(TextEdit { id, text, composing, discarded_text, cancelled })` — the IME-aware form of
  `TextChanged`; see [Text input and IME composition](#text-input-and-ime-composition).
* `FocusChanged { id, focused }` and `KeyDown { id, key, modifiers }` — see
  [Focus and keyboard](#focus-and-keyboard).
* `WindowScaleChanged { window, scale }` — see
  [Scale and pixel snapping](#scale-and-pixel-snapping).
* `WindowResized { width, height }` — content-area size changed, logical
  points. Send on every live-resize tick; the core diffs and relayouts.
* `WindowCloseRequested` — the user clicked close. Do **not** close the
  window yourself; the core responds with `CloseWindow` (and `Quit` when it
  was the last window).
* `FileDialogCompleted { id, path }` — result of the corresponding
  `ShowFileDialog`; `None` means cancellation. Deliver it on the main thread
  after the requesting mutation batch has fully applied.
  `FileDialogFinished(FileDialogResult)` is its multi-path form; see
  [File dialogs](#file-dialogs).
* `MenuAction`, `MenuBarShown`, `ContextMenuRequested`, `ContextMenuClosed` —
  see [Menus](#menus).
* `AlertCompleted` — see [Alerts](#alerts).
* `WebViewLoadFailed` — see [Web views](#web-views).
* `Pointer(PointerEvent)` — see [Pointer events](#pointer-events).
* `EnvironmentChanged(Environment)` — see [Environment](#environment).
* `Wake` — the waker installed with `UiCore::set_waker` fired and the
  backend is back on the main thread: the core runs the work posted
  through `UiHandle`s and returns its batch. The same as calling
  `UiCore::wake()`; a backend whose event loop already dispatches
  through `handle_event` can send this instead. See
  [BINDINGS.md](BINDINGS.md).

Every event → `handle_event` → apply returned batch, synchronously, on the
main thread.

## Accessibility

Every widget is exposed to the platform accessibility tree (NSAccessibility,
UI Automation, AT-SPI through GTK's `GtkAccessible`) with a role, a name and
its state, and its children in sibling (document) order.

* **Role.** Each kind has an implicit role, `WidgetKind::accessibility_role()`:
  Label → text, Button → button, TextInput → text field, SecureInput →
  secure text field, TextArea → text area, Checkbox → checkbox, Switch →
  switch, Slider → slider, Select → pop-up button, RadioGroup → radio group,
  NumberInput → spin button, ProgressBar → progress indicator, Image →
  image, Scroll → scroll area, Divider → separator, Surface → group.
  `AccessibilityRole(role)` overrides it on a `Surface` or `Image` (other
  kinds ignore it), so a composite control is exposed as the control it is.
  A `Surface` with `Clickable(true)` and no explicit role is a **button**,
  and must be activatable from the keyboard (plain Space while it has focus;
  see [Keyboard dispatch](#keyboard-dispatch)) and by assistive technology
  (the accessibility "press" action emits `Clicked`). The core therefore
  sends `Focusable(true)` with `Clickable(true)` (and for a surface with a
  key handler) unless the app opted out with `.focusable(false)`, in either
  order.
* **Name.** `AccessibilityLabel(s)` sets the accessible name, replacing the
  visible text. Without one, a label's, button's or checkbox's text is its
  name. A placeholder is not a name. An empty string removes the prop's
  value.
* `AccessibilityHelp(s)` is the longer description (VoiceOver hint, UIA
  `HelpText`, AT-SPI description).
* `AccessibilityHidden(true)` removes the widget and its content from the
  accessibility tree while leaving it on screen.
* **States are live.** Whatever says that a widget is selected, checked or
  disabled must not hide whether it has the keyboard, which can be asked at
  any time, also of a control the core draws. An unavailable widget that
  can have the focus (a calendar's day) says so. (On Win32 an annotated MSAA
  state replaces the whole live one, so a surface answers for itself,
  `win32/surface_acc.rs`, and `selected` on a native control is a server
  that reads the live state when asked, `win32/selected_state.rs`.)
* `AccessibilityIdentifier(s)` is a stable identifier for UI tests
  (`accessibilityIdentifier`, UIA `AutomationId`, the GTK widget name). It is
  never read aloud.

`HeadlessUi::a11y_tree()` is the reference dump: one line per exposed
widget, indented under its native parent, in sibling order, giving the role
name (`AccessibilityRole::name()`), the quoted accessible name and the
widget's state. Native test drivers dump the platform tree in the same form
so the two can be compared.

## Focus and keyboard

* **Focusable widgets.** The interactive controls (Button, TextInput,
  SecureInput, TextArea, Checkbox, Switch, Slider, Select, RadioGroup,
  NumberInput) take keyboard focus when enabled and visible, as the platform
  allows. A `Surface` takes focus only with `Focusable(true)`; it then sits in
  the key-view loop and draws the platform focus ring. A Surface without it
  draws none, even where the platform leaves the focus on it (Win32, when a
  focused control inside it is removed). When it shows is the next
  rule's (`win32/cues.rs`). A focused list shows it round its selected row when that is the
  only one and wholly in view, and else round the list
  (`win32/list_focus.rs`; GTK `linux/ring.rs`, by the core's
  `theme::focused_row`). The ring is as wide as the theme's
  `focus_ring_width` and lies inside the surface's own rounded outline
  (`theme::FocusRingBands`).
* **The ring follows what was used last.** A press of the pointer hides it. A
  key shows it that moves the focus or a list's selection, or that opens a
  surface (a dialog, a popover, a menu, an alert). The key that closes a
  surface, Escape or the one that presses a button in it, does not count,
  either way, though the focus moves back. Nor do its repeats while it is held
  on, whatever has the focus then, unless one opens a surface. The repeats of a
  key that closed nothing count, each of them. Keys and presses inside the
  surface count like any other, in a menu that takes its keys itself too. So
  for a row that was clicked, once what opened over it has closed:

  | Opened with | Inside | Closed with | Ring |
  |---|---|---|---|
  | the pointer | | the pointer | no |
  | the pointer | | Escape, or Return on a button | no |
  | the pointer | Tab or an arrow | Escape | yes |
  | a key | | a key | yes |
  | a key | | the pointer | no |

  A key that takes away what has the focus, and moves the focus to what comes
  in its place (Return on a button that brings the next page), closes no
  surface: it counts.

  `UiCore::surface_counts` tells a backend whether a key opened or closed a
  dialog or a popover. A toolbar's items follow the same rule. Where the
  platform has a rule of its own beside it, that stays. What counts is what the
  window itself saw: another program's input does not, though the platform may
  remember it. Win32, the WinUI preview (`content/ring.rs`; its controls go by
  WinUI's own rule) and GTK (`linux/cues.rs`) do this. GTK's ring also goes by
  itself, 3 seconds after the last key. AppKit has no such rule: a surface has
  its ring for as long as it has the focus. So there only a list's ring follows
  the rule, and one that an app asks for with `Shown` (`appkit/cues.rs`). Known
  gaps: the keys and presses inside a native menu, file dialog or task dialog of
  Win32, those inside a menu, alert or file panel of AppKit, and a press that
  closes a menu of GTK's menu bar, are not seen.
* **Whether a surface has a ring at all** is the app's to say, with
  `Prop::FocusRing` (`FocusRingVisibility::or_platform` has the rule): `Hidden`
  gives it none, `Shown` one also where the platform would have none, and both
  say nothing of when a ring shows. Of a list it goes for the ring of the row
  that shows the focus too. It may change while the surface has the focus, and
  the ring follows with that batch. All four desktop backends do this. On iPad it
  has no effect: no ring is drawn there. A native table has the
  platform's.
* **A list on macOS** (`List`, and each section of a `Sidebar`) has no ring
  while one of its rows is selected: as in a table of AppKit, that row in the
  accent colour says where the focus is. With none selected, or no rows, the
  list has a ring. The core decides it and sends `FocusRing`, unless the app
  said something itself.
* **Focus order** is sibling (document) order: Tab moves to the next
  focusable widget in a depth-first walk of the native tree, Shift-Tab to the
  previous. On Windows only the controls of one row of a table are stops,
  which is the row with the focus or else the lead row; without a lead row in
  view, those of all rows in view, in the order of the rows, whichever was
  built first (Win32: `table_rules::tab_rows`). No control may be lost by it:
  those of a disabled row, which the arrow keys pass by, come with the row
  before it. AppKit must rebuild the key-view loop from sibling order; Win32
  uses `WS_TABSTOP` and `IsDialogMessage` (or equivalent) over z-order; GTK
  follows child order.
* **Tab in a text area** leaves it, though the platforms' own multi-line
  fields keep the key. `TextTabKey::press` holds the whole rule: by default
  shortcuts and menus have their turn and then the focus moves
  (`TextTabPress::Leaves`). With `InsertsTab`, Tab types a tab as an edit
  the user can undo, Shift-Tab is taken and changes nothing, and Ctrl-Tab and
  Ctrl-Shift-Tab leave before any shortcut (`LeavesFirst`). An open
  composition has the key first. A disabled text area and a `LogView` always
  let Tab leave.
  Where it leaves to is where Tab goes from any other control in that place:
  round what is in reach while a modal surface is shown (it, and what is
  above it: a popover opened from a dialog), and from a control in a table's
  cell to the next one of the row, then on from the table. Everywhere else
  the platform's own chain leads, which has more in it than widgets (a
  toolbar's search field). A native date field's parts are its own stops;
  past the last one Tab goes on by the same rule.
* `Focus { id }` requests focus (see [Mutations](#mutations)).
  `FocusChanged { id, focused }` reports every change, whether the user or a
  `Focus` request caused it: `focused: false` for the widget that lost focus,
  then `focused: true` for the one that gained it. A destroyed widget's
  focus loss is not reported.
* **Reports agree with the final state.** At most one widget is focused at
  a time. Every `focused: true` is followed by that widget's `focused: false`
  before another widget's `focused: true`. Never report `focused: true` for
  a widget that is disabled, hidden or destroyed at the time of the report.
  The core's reply to a `focused: false` runs app code that can change the
  move in progress, so apply the reply before completing the move:
  * If the reply contains `Focus` for another widget, that newer request
    wins. Focus it; the original target is not focused.
  * If the reply makes the original target unable to take focus (disabled,
    hidden or destroyed), leave focus cleared and report nothing for the
    target.
  * If the platform has already focused the original target, report it
    gaining focus, then report it losing focus when the reply's `Focus` or
    `Enabled(false)` takes it away.

  The headless reference never focuses the original target in these cases.
* `KeyDown { id, key, modifiers }` is sent for each key pressed while a
  focusable surface has focus (auto-repeat included). Text controls and other
  native controls handle their own keys and do not report them. `Key`
  letters are lower case; Shift is in `modifiers`.
* `KeyEquivalent(shortcut)` on a button and `ButtonRole` (Default, Cancel)
  are resolved by [keyboard dispatch](#keyboard-dispatch). Modifiers are the
  physical flags. `Modifiers::PRIMARY` is resolved at compile time to Command
  on Apple platforms and Control elsewhere. The core sends every shortcut in
  the convention of the backend's keyboard (`UiCore::keyboard_platform`):
  role items get that platform's standard shortcut
  (`MenuRole::shortcut_for`), and an app's shortcut written with `PRIMARY`
  has Command and Control traded where that platform's primary modifier
  differs from the host's (`Modifiers::for_platform`), resolved when the
  menu is sent or the button mounts. The keyboard is not the metrics'
  platform: a native backend's keyboard is the host's (the default), even
  when a test driver lays out with another platform's metrics. Only the
  headless reference backends differ: they set macOS'
  (`UiCore::set_keyboard_platform`), so their goldens are the same on every
  host and their test input (`press_key`, `pointer_down_with`) reads
  `PRIMARY` as macOS'. A backend's dispatch comparison against headless
  sets its own platform there, and the TypeScript hosts' headless drivers
  (`aluminium_capi::driver`, `ScriptCore::headless`) the host's. Backends
  draw the default button
  with the platform's emphasis (AppKit key equivalent `\r`, Win32
  `BS_DEFPUSHBUTTON`, GTK `suggested-action` plus `set_default_widget`).
  `Destructive` uses the platform's destructive style where one exists
  (`hasDestructiveAction`, GTK `destructive-action`). In an alert or a
  modal surface it takes no Return either: see "Who owns Return".

### Keyboard dispatch

A key pressed in a window is resolved in this order. The first step that
consumes it ends dispatch. "Plain" means no modifiers.

1. **Input method.** While the window's focused input has marked text, the
   input method receives every key: Return accepts a candidate, Escape
   cancels the conversion, and nothing below happens. (GTK:
   `gtk_im_context_filter_keypress` returning true; AppKit: the key went to
   `NSTextInputContext`; Win32: the IME consumed it, `VK_PROCESSKEY`.)
2. **The focused widget of that window.** Focus in another window plays no
   part.
   * Text inputs, secure inputs, text areas and number inputs consume typing
     and editing keys:
     * plain or shifted characters, and Space;
     * caret movement and deletion with any modifiers: the arrows, Home,
       End, Page Up/Down, Backspace and Delete (Command/Option-arrow on
       macOS, Control-arrow elsewhere, word and line deletion, Shift to
       extend the selection);
     * the primary-modifier editing shortcuts A, C, V, X and Z (with or
       without Shift), plus Y off Apple platforms;
     * on Linux, Control+Shift+U, which starts GTK's Unicode entry (the
       input method has no marked text yet, so step 1 does not claim it);
     * on Apple platforms, the Control text bindings A, B, D, E, F, H, K, N,
       O, P, T, V and Y.
   * A text area consumes Return, plain or with Shift or Alt: it inserts a
     newline. Return with Control or Command (Super, the Windows key), with
     or without Shift and Alt, goes on to the key equivalents and menu
     shortcuts of step 3 (Ctrl+Enter sends a comment), and is the text
     area's when none of them takes it. A native text area then does what
     its platform does with the combination: on Windows,
     Control-Shift-Return types nothing in an `EDIT` and a newline in
     WinUI's `TextBox`. (Return used to be the text area's always; see
     [MIGRATING.md](MIGRATING.md#return-with-control-or-command-in-a-text-area).)
   * A text input or secure input reports plain Return as `Submitted`. The
     key then **continues** to step 3, so Return in a form field submits it
     and activates the default button, in that order.
   * Plain Space emits `Clicked` for a focused button, or `Toggled` with the
     new value for a focused checkbox or switch, and is consumed.
   * A focused `Focusable(true)` surface reports every key as `KeyDown`.
     The focused widget has the first claim on the key: if the app's
     handler consumed it (`UiCore::key_consumed()` is true right after the
     `KeyDown` is handled), the key is consumed there and goes no further
     (no click, key equivalent, menu shortcut or button role, so Return on
     a focused themed button never also fires the default button).
     Otherwise, if the surface is `Clickable(true)` and the key is plain Space, it then
     emits `Clicked` and the key is consumed, provided the surface still has
     focus and can take it once the core's reply to `KeyDown` is applied.
     (The reply can hide, disable or destroy the surface, or move focus.) Other keys continue, so window
     shortcuts still work while a custom control has focus. Plain Return
     clicks it only where the platform gives Return to the focused
     control: see "Who owns Return" after step 4.
   * Sliders, selects and radio groups consume the arrows, Home, End, Page
     Up/Down and Space for their own adjustment.
   * A web page gets what one types and edits with, Space and Return: see
     "Keys" in [Web views](#web-views).
3. **Key equivalents.** The first visible, enabled button in document order
   whose `KeyEquivalent` matches the key and modifiers exactly emits
   `Clicked`. With `surface_key_equivalents`, a visible, enabled, clickable
   Surface may carry a `KeyEquivalent` too, and counts in the same document
   order (themed buttons carry their shortcut so). Without the capability
   the core sends none on a surface, and under `ControlStyle::Auto` keeps a
   button with a shortcut native.
   Buttons in the cells of a table count too, here and in step 4, where the
   table is, in reading order: those of the rows in view, if only in part.
   Rows kept ready outside the view don't count. (Where a table is composed,
   as on iPad, its rows are in a scroll view, and all of them count.)
   Then **menu shortcuts**: the first enabled menu bar item whose shortcut
   matches is chosen (see
   [Menu shortcuts in keyboard dispatch](#menu-shortcuts-in-keyboard-dispatch)).
4. **Button roles.** Plain Return clicks the window's first visible, enabled
   `Default` button, and plain Escape its `Cancel` button, unless the
   focused widget took the key in step 2 (see "Who owns Return" below).
   Where the platform gives Return to the focused control
   (`ReturnKey::FocusedControl`: Windows, GNOME), a focused push button
   takes plain Return in step 2: it emits `Clicked`, and the default button
   does not fire. On Win32 the focused push button takes the default
   emphasis (`BS_DEFPUSHBUTTON`) while it has focus, which is standard
   dialog behaviour; the accent fill stays on the `Default` button, as in
   WinUI. On macOS (`ReturnKey::DefaultButton`) a focused push
   button does not take Return; Space presses it. The default button fires
   only when focus is on a widget that does not handle Return.
   With `surface_button_roles`, a clickable Surface may carry
   `ButtonRole::Default` or `ButtonRole::Cancel` too; it counts only while
   visible and enabled (`Enabled(false)` takes it out, as for a button).
   Of several with the role the **first in document order** has the key,
   drawn on a surface or native alike, as of several `Default` buttons of an
   alert. Before all of them comes a surface that is no button to a user:
   one with the role and `AccessibilityHidden(true)`, the topmost (last in
   document order) of several first. The core gives a popover's scrim that
   and the Cancel role, so Escape dismisses the popover from any control in it, once, and
   does not also reach the window's Cancel button. Themed buttons
   (`Theme::aluminium`, `ControlStyle::Themed`) are surfaces that carry
   their button's role (`Surface::button_role`), so a themed default
   button follows "Who owns Return" exactly as a native one: on macOS it
   fires when the focused widget does not handle Return (a focused themed
   button does not), and under `ReturnKey::FocusedControl` a focused
   themed button takes Return first. Without the capability the core
   sends no role on a surface, and Return and Escape reach native buttons
   only.

   **Modal surfaces.** With `modal_surfaces`, while a window shows a
   visible `Surface` with `Modal(true)` (an in-window dialog on the overlay
   layer, from `show_modal_overlay`), every step considers only the
   topmost such surface (the last in document order) and every visible
   widget from it on in document order: what is inside it, and what is
   above it. So a popover opened from a dialog closes on the first Escape
   and the dialog on the second. Everything before it, and the window's own
   chrome (a header bar, a toolbar), is behind it:
   the dialog's default and cancel buttons take Return and Escape, and
   the window's buttons, role surfaces and key equivalents beneath it are
   inert until it closes. A control behind the dialog that still has
   focus gets no key at all (step 2 is skipped for it, so Return does not
   press a focused button or submit a field beneath the dialog), and the
   key goes on to the dialog's roles. That is meant for every way the platform
   has to a focused control: its Edit menu, an input method. (AppKit and
   UIKit give those to the first responder, GTK to the focus widget and
   Win32 to the window with the focus, so there a control behind a dialog is
   none until the dialog closes; on GTK and Win32 a context menu it has open
   closes (GTK's emoji chooser too), and what it was composing is cancelled.
   It keeps the focus for the core; on macOS, GTK and Win32 it has its
   selection back where nothing in the dialog took the focus. On iPadOS a web
   page behind a dialog can still take the keyboard back if WebKit itself
   makes it first responder.)
   What had the focus as the dialog opened is what has it again: a click on
   another control behind it changes nothing in that, the app's own request
   for the focus does. A control behind the dialog also refuses what comes
   without the focus: a value or an action from assistive technology, or a
   paste the clipboard answers once the dialog is up. The app's own changes
   go through, and a number typed before the dialog came is taken. (On
   Win32 assistive technology still reaches the content of a web page there.)
   One input can do two things: a step takes the number that was typed first,
   a click selects a row and then activates it, a press takes the focus from a
   field, which commits, and then clicks. Ask again before each event: when
   the app's answer to the first shows a dialog, the second does not come,
   nor when that dialog is gone again by then: ask whether one came since the
   input began, not whether one is there. On Windows an alert or a file dialog
   that blocks the window counts as well, from the moment the app asks for it:
   it comes on the screen only when all that was queued has been told. An
   input begins before the app hears anything of it, the focus it takes
   included, and lasts until the last event it can cause is told, after the
   release too (a row's
   activation, a column's new place, a switch that turns once it has moved
   there, a button that clicks a while after its key went down). What a
   control has still to do by itself ends with the dialog whatever else is
   pressed meanwhile, but another key's press may do the same at once. On GTK
   and macOS a key that is held is one press, its repeats included, until it
   is let go; the repeats that come to another control, once the focus has
   moved there, start afresh on that one. The batch that shows a dialog settles which
   inputs it ends, all of them, before the app is told of the first: that
   answer may take the dialog away. What is over never begins again, only
   another press does. A press or a drag that began before the dialog ends as
   it comes: a surface's and a cell grid's with `Cancel`, a native control's
   (a button, a slider, a split view's divider, a column's edge or place)
   without a further event, showing what the app last heard. On macOS
   a scroll bar that is being dragged follows the pointer to the release:
   AppKit owns that drag, and it changes nothing of the app's. Nothing behind
   the dialog scrolls under the user on Win32: the wheel and assistive
   technology move nothing there.
   The toolbar is behind the dialog too, GTK's primary menu included:
   nothing in it takes a click, a key or an assistive tool's press, on any
   platform, whatever `enabled` the app gives its items meanwhile. macOS and
   GTK show it disabled for as long, as under a dialog of their own. The
   window's own buttons (close, minimise, zoom) and its title bar work, and
   so do the app's menu and its shortcuts.
   A dialog may leave the toolbar alive with `Prop::ModalToolbar` (`Active`)
   on the modal surface: its buttons, toggles and menus then take a click and
   an assistive press, and show as the app has them; one that is held as the
   dialog comes goes on. The keyboard stays in the
   dialog all the same, so a search field takes nothing and is disabled. With
   several modal surfaces shown, each has to say `Active`. A backend without
   native toolbars has nothing to do: the core draws the toolbar in the
   content, under the scrim, where it stays covered.
   Undo and Redo, whoever sends them, change nothing behind the dialog, and
   their menu items are disabled where the dialog has nothing to undo. After it
   closes, what could be undone in a text area still can be. (On macOS each
   text area and each web page has an undo history of its own, not the
   window's; a single-line field's ends when it loses the focus.) A change an
   Undo makes to a text is reported as an edit, focused or not. A text the app
   sets has no earlier edits to undo. Where nothing in the dialog has the
   focus, what the user types goes on macOS to the dialog's first text field,
   after what is there, and Tab to its first control; without a field the key
   does nothing.
   One key has one owner: if a handler
   run for the key (a field's `Submitted`, a surface's `KeyDown`) shows or
   closes a modal surface, or both, dispatch of that key ends there, so it
   neither clicks the surface behind the new dialog nor presses the dialog's
   default button, nor the window's once the dialog has gone. One that came
   and went shows no more by then: note the topmost modal surface after each
   batch (`aluminium_core::modals::ModalChanges`). Menu shortcuts (step 3) still work. Without the
   capability the core sends no `Modal`, and dispatch runs over the whole
   window.

   **Focus in a dialog.** While a modal overlay is open its focus is a
   state the core keeps, not a choice made as it opens:

   * **Tab and Shift-Tab stay in it.** A backend's focus chain visits only
     the widgets inside the topmost modal surface, round and round. Where
     the focus lands behind it all the same (a platform's own Tab, an
     assistive app), the core answers the `FocusChanged` with a `Focus`
     back inside.
   * **It is on something that can take it.** At the end of each batch the
     core looks at what has the focus, or was asked for. A focus the user
     or the app set stays while its widget is shown, enabled and in the
     dialog (or in an overlay shown over it: a menu, a picker's flyout).
     Otherwise the core sends one `Focus`: to the first control of the
     dialog's content, else the button Return chooses, else (but not in
     an alert) the first button that destroys nothing, else the panel: a
     button that destroys never gets the focus by itself, not even as the
     only one. A request for a hidden
     or disabled widget, or for one behind the dialog, is dropped. On macOS
     the panel has the focus until the user or the app moves it, as
     `NSAlert`'s has, and gets it back.
   * **The panel is focusable only while it has to be**: the core switches
     its `Focusable` as the content gains or loses its controls, in the
     batch that moves the focus. Apply props before `Focus`.
   * **Leaving the window is not losing the focus.** A `FocusChanged
     { focused: false }` of a widget that could keep it, with no gain
     after it, tells the core the user is elsewhere: it sends no `Focus`,
     which would bring the window to the front. Give the focus back with
     the window. A backend that takes the focus off a widget it hides or
     disables reports that as before; the core has chosen by then.
   * **Closing it gives the focus back**, on every platform, to what had
     it when the dialog opened, in the dialog beneath too; if that is gone
     or cannot take it, to the nearest widget that can, the next in Tab
     order first. What the app focuses in the same batch wins.
     A field has the focus back **with its selection and caret**, or the
     next letter replaces all the user wrote. Some platforms select all of
     a field that gets the focus: so answer a `Focus` for what a dialog
     took the focus from as if it had never left. After an alert and a
     popover too, which covers nothing but takes the focus. Where the
     user or the app moves the focus, a field selects as on the platform.
     What the app asks for behind an open dialog, or as it opens it, does
     not take the focus from the dialog, but has it when that closes; so
     too a toolbar's search field. The last request counts, whether or not
     the dialog ever had the focus, and waits for every dialog over what it
     is for. If that cannot take the focus by then, what had it does. In a
     window the user has left, nothing is asked for.

**Who owns Return.** Each press of Return has exactly one owner. The
focused widget gets the first claim. If it handles Return, it consumes the
key and the window's default button does not fire. Otherwise the default
button, if any, fires (step 4). Whether a focused clickable surface handles
Return (and so does a focused native push button) follows the platform's idiom, `ReturnKey::for_platform`:

| Platform | Focused push button or clickable surface (and themed buttons built on one) |
|----------|-----------------------------------------------------------------------------|
| Windows, GNOME | Plain Return emits `Clicked` and is consumed (`ReturnKey::FocusedControl`). |
| macOS | Return is not taken; it goes to the default button. Space presses the focused control (`ReturnKey::DefaultButton`). |

* **Return runs no destructive action the author did not make the
  default.** In an alert, and in a modal surface, a focused button (or
  clickable surface) with `ButtonRole::Destructive` takes plain Return
  where a focused button does (Windows, GNOME) and does *nothing* with
  it: no `Clicked`, and no other button fires. Space presses it. The core
  sees to its themed buttons itself; a backend does for native ones and
  for the platform's own alerts, where the user can move the focus to
  such a button with Tab. On macOS no focused button takes Return, so
  there is nothing to do.
* The surface still reports `KeyDown` first. As for Space, it is clicked
  only if it still has focus and can take it once the core's reply is
  applied.
* Plain Space presses a focused clickable surface on every platform.
* A list that activates its selected row on Return handles Return on every
  platform.
* Themed controls read the idiom with `return_key()` while building, and a
  backend's own code reads it with `UiCore::return_key()`. Both derive it
  from `PlatformMetrics::platform`, not from the theme: a kit changes how
  controls look, not how the keyboard behaves.
* The headless reference follows the platform of its metrics
  (`HeadlessUi::with_metrics`). Its default metrics report macOS.

`HeadlessUi::press_key(window, key, modifiers)` is the reference for this
order, and `key_down(id, …)` runs it with `id` focused. `HeadlessUi::tab`
is the reference key-view loop.

## Text input and IME composition

`Event::TextEdited(TextEdit { id, text, composing, discarded_text, cancelled })`
reports every user edit of a text input, secure input or text area. `text`
is the widget's full native text, including any marked (uncommitted)
input-method text, and `composing` is true while marked text exists.
`cancelled` is set only on the edit that ends a composition, when the input
method cancelled it rather than committing. Build it with
`TextEdit::new(id, text).composing(flag).discarded_text(flag).cancelled(flag)`;
the struct is `#[non_exhaustive]` so fields can be added without breaking
backends. The legacy `TextChanged { id, text }` is still accepted and means
`composing: false, discarded_text: false, cancelled: false`.

**A backend must not apply a programmatic `Text` while the input method has
marked text.** Replacing the text mid-composition would cancel or corrupt the
user's input (a Japanese or Chinese conversion in progress, a dead-key
accent).

**Ownership.** The core owns the text the app *wants* the input to show:
the latest value of its `Text` prop, whether that value was sent, held back,
or not sent because the input already showed it. The backend owns only the
native text and the marked-text state. A held `Text` is never applied later
by the backend; the core decides what the input shows once composition ends.
The one exception is an edit that the core is never told of (see "A queued
edit").

1. **While composing**, send `TextEdited` with `composing: true` for each
   change. The core keeps passing the provisional text to the handlers but
   sends no `Text` for that widget.
   A composition started over selected text replaces it. Removing the
   selection is part of the composition, also where the toolkit does it
   before there is marked text (GTK, on `preedit-start`): do not report it
   as an edit of its own.
2. **The marked-text guard.** A `Text` can still arrive while marked text
   exists, because the core sent it before it received the first
   `composing: true` edit. Hold it (the latest replaces an earlier one); do
   not apply it.
3. **When composition ends**, whether committed or cancelled, discard any held
   `Text` and send one `TextEdited` with `composing: false` and the input's
   text after the end: the committed text, or, after a cancel, whatever the
   input method restored. Set `discarded_text: true` if you discarded a held
   `Text`, and `cancelled: true` if the input method cancelled the
   composition (AppKit: `unmarkText` without `insertText`, or the marked text
   removed; GTK: `preedit-end` with no `commit`; Win32/TSF: the composition
   ended with its range emptied or reverted).
4. **The core's reply to a commit** (`cancelled: false`). The user's commit
   wins over any write held on either side: it is delivered to bindings and
   handlers as a user edit, a bound input writes it into the model, and the
   held write is dropped. No `Text` follows unless the commit's own handlers
   write one, which is sent normally.
5. **The core's reply to a cancel** (`cancelled: true`). If a write was held
   back on either side (by the core in step 1, or by the backend as
   `discarded_text` reports), the restored text is **not** delivered to
   bindings or handlers as a user edit: the app's value stands. A binding
   whose model the composition's provisional edits wrote gets the app's
   value back, and the reply contains `Text(wanted)` whenever it differs
   from the restored text. Apply it as usual, so the model and the widget
   both end with the programmatic value. A binding echoing a provisional
   edit is not a programmatic write and never replaces that value. If nothing was held, the restored text is delivered as an ordinary
   edit, exactly as after typing.
6. **Nothing discarded**: when an earlier `Text` was applied and the user
   then composed on top of it, nothing is held anywhere; do not set
   `discarded_text`. The committed (or restored) text stands as in steps 4
   and 5.

**When the app ends the composition**, by disabling or hiding the input or by
moving the focus, the platform decides what becomes of the marked text (AppKit
commits it), and the backend reports that end like any other, once the batch
is applied: the core has no other way to know that the composition is over,
and holds the app's writes until then. The input shows the text it reports. A
`Text` later in the same batch is held like one during the composition. An
input that is destroyed reports nothing.

**Only widgets that take text have an input method**: the text inputs, and a
cell grid and a web view, which look after their own. In every other widget,
and in the window itself, a key is a key: Space presses the button, whatever
input method is on, and no composition can begin there and lose its text when
the focus moves. That includes lists, tables, a read-only log and a drawn
`Select`: typing in a list or a table selects by the key pressed, not by
composed text. (On Windows a native `Select` has one, since its combo box
finds its items by the text typed, and a password field has none, as Windows
itself has it.)

Windows gives every window but its own push buttons an input context, so
whatever makes a window of the Win32 backend that can have the focus calls
`input_method::keep_out` where it makes it, unless that is `create_widget`,
which does so itself.

**A composition is over when its input loses the focus**, whether or not the
input method says so to that input: some tell the end to whatever has the
focus next. The end is reported once, and before the focus is. A number
input, which commits when it loses the focus, commits then once, with the
text the composition left. The app hears of all this when the focus change is
done, not in the middle of it: its handler may move the focus itself. A `Text`
that arrives before the core has heard the end is held (see "A queued edit").
A `Value` that arrives before it has heard a committed number is
held back as for any control (see "A queued value of the user's" under
[Props](#props)).

**A queued edit:** a backend that tells the core of an edit at once needs none
of this. One that queues events can get a `Text` that is older than what the
user typed: the core sent it before it heard of the edit. What the user typed
wins, as in a composition. So, while a `TextEdited` or `TextChanged` of an
input is queued:

* a `Text` for it is not applied, whatever the batch comes from (the latest
  replaces an earlier one). Caret, selection and undo stay the user's;
* the next edit told with `composing: false` says `discarded_text: true`, and
  the `Text` is gone. A committed or typed text is then the app's too; after a
  cancelled composition the core sends the app's text again (steps 4 and 5);
* an edit with `composing: true` says nothing of it. If that was the last one
  queued, the composition is still going on, and the `Text` is held like any
  that comes during it (step 2);
* what the app makes of an edit in its handler (capitals, a mask) is a `Text`
  like any other: it is held while later edits are queued, and the answer to
  the last edit is applied. Applying one keeps the selection by its numbers, so
  a text that got shorter for a moment would leave the caret behind;
* an edit may turn out not to be told (its input is behind a dialog by then). If
  it was the last one, the input gets the last `Text` that was held or, if an
  edit was told since, the text of that edit. Of a composition that the core has
  not heard of, neither the drafts nor the end are told then; the `Text` that
  the input held during it is applied when the end's turn has come. Of one that
  the core has heard of, it always hears the end, and exactly once;
* `Destroy` ends all of it.

The numbers that a client of the ops gives its writes (`Op::SetText`) are not
touched by this: the core counts the edits it has been told of, and drops a
write that answers an older one before it comes to the backend.

*Known limit:* nothing the user typed is lost and both sides agree, but no merge
is attempted. If the app empties the field on Return and the user typed on
meanwhile, "hi", Return, "yo" leaves "hiyo" in the field and in the app: the
edit that is told after Return has the whole text.

The search field of a toolbar has the same rule. Its events have no flags, so
the backend decides itself: `SetToolbarSearchText` waits while a
`ToolbarSearchChanged` of the item is queued. An edit or a commit that is told
drops it. A cancelled composition is not told if a write waits: the write is
applied if nothing else is queued, and otherwise the edits behind it decide.

A backend that cannot observe composition sends `composing: false` (or
`TextChanged`), never holds a `Text`, and leaves
`Capabilities::ime_composition` false. `HeadlessUi::compose_text`,
`commit_text` and `cancel_composition` are the reference (a cancel reports
`cancelled: true`).

## Scale and pixel snapping

The core lays out in unrounded logical units, then snaps every frame
**edge** to the window's device-pixel grid, `round(edge × scale) / scale`;
the width is the difference of the snapped edges (likewise vertically).
Edges are snapped in window coordinates, so a widget inside a surface lands
on the same grid as one directly in the window. At scale 1 this is rounding
to whole points.

Each edge is snapped from its own unrounded window position, except where
it is an edge shared with another box. Layout computes such an edge
separately for each side, in `f32`, through different sums (a leading
margin, end or centre justification, wrapped and reversed lines, a gap
cancelled by a negative margin, absolute insets), so the two values can
differ in the last bits and fall on opposite sides of a rounding tie. The
core finds contacts locally and snaps each one once:

* **Siblings.** Within one parent, one child's far edge and another child's
  near edge on the same axis are one edge when they are within ε of each
  other and the two children overlap on the other axis (they sit side by
  side, in whatever order layout placed them).
* **Parent and child.** A child's edge within ε of its parent's content-box
  edge (inside padding and border) is that edge. Without padding or border
  the content-box edge is the parent's own edge, so an edge shared across
  levels lines up too.
* A shared edge takes the parent's snapped edge when it is one, otherwise
  the snapped position of its lowest unrounded value. A box of no size on an
  axis has a single edge there.
* After snapping, `far ≥ near`: a zero-size box stays zero, never negative.
* Hidden widgets (and hidden virtual containers) are never on screen and
  share no edges.

ε is `max(10⁻³ pt, 4 × f32::EPSILON × |edge|)`. Two computations of one
edge differ by a few `f32` units in the last place: under 10⁻³ pt for
coordinates up to about 4096 pt, and proportionally beyond. Nothing
intentional is that small: 10⁻³ pt is 0.003 device pixels at scale 3, so
treating such a gap as contact changes nothing visible, while a real gap
(0.37 pt, say) stays a gap.
Edges each within ε of the next are one edge, so a run of boxes each
thinner than ε collapses: 1,500 boxes of 0.0008 pt end up zero wide in
total rather than 1.2 pt.

Widgets that touch in the layout therefore touch exactly on screen, with no
gaps or overlaps. A widget's device edges depend only on its own, its
parent's and the touching siblings' unrounded edges, never on unrelated
widgets, so a widget whose layout did not change keeps its device pixels
when an unrelated one changes. A scroll view's content size is computed the
same way: content that ends on the viewport's edge is exactly the
viewport's size, so an empty scroll view never reports a phantom overflow.

The backend reports each window's backing scale factor (device pixels per
logical point) with `WindowScaleChanged { window, scale }`: after creating
the window when its scale is not 1.0, and whenever it changes (moving to a
display with another scale, a resolution or text-scale change). The core
answers with the frames that moved. A scale that is not finite and positive
is ignored. Frames must be applied exactly as sent; Win32 converts with the
window's DPI (`value × dpi / 96`), which lands on whole pixels for frames
snapped at `dpi / 96`.

## Text measurement

Implement `TextMeasurer` with the platform's text APIs so layout matches
rendering:

* **AppKit** — `NSString.sizeWithAttributes:` /
  `boundingRectWithSize:options:attributes:` with
  `NSFont.systemFontOfSize:weight:`.
* **GTK** — a Pango layout with the default font description at the given
  size; set `width` for wrapping measurement.
* **Win32** — `DrawTextW` with `DT_CALCRECT` (and `DT_WORDBREAK` when
  `max_width` is given) using the message-box/system UI font at the scaled
  size.

Contract:

* Sizes are returned in logical points.
* `max_width: Some(w)` means "wrap to fit `w`"; the result height grows.
* Empty text returns `(0, line_height)`.
* Measure **text only** — the core adds per-kind chrome insets itself
  (`layout::chrome_insets`). Do not add control padding.

The measurer is called synchronously during layout; keep it allocation-light
(cache fonts).

`TextMeasurer::scrollbar_inset` (default `0.0`) reports the width a
permanent vertical scrollbar steals from a `Scroll` widget's content area,
and `TextMeasurer::scrollbar_inset_for(ScrollBars)` the same for one
presentation (default: `scrollbar_inset`). Overlay-scroller platforms (macOS,
GTK, iOS) keep the defaults. Win32 draws overlay bars by default (`Auto`,
`Overlay`: no gutter) and returns `SM_CXVSCROLL` in logical points for
`Classic`. The core reserves that gutter during layout, so backends must NOT
shrink content frames themselves.

`TextMeasurer::supports_family` (default `true`) says whether the backend
renders a `FontFamily`. A backend that skips the setter for some families,
as AppKit does for families it does not know, must return `false` for them.
The core then keeps measuring with the family still on screen: the
previous one, or the system font if the widget was created with an
unsupported family. Layout and rendering therefore stay in step. The prop
is still sent, so the backend can report it. Backends that ignore families
altogether keep the default.

## Platform metrics: baselines, placement and alignment

`PlatformMetrics::control_metrics(kind, size)` reports, besides a control's
chrome and sizes, three values that let layout align what the user sees
rather than frames (`Align::Baseline`, `HStack`, form label columns). Each
must describe the native control exactly as the backend draws it; a native
test should measure them on a real control (`WidgetSnapshot::first_baseline`
and `alignment_rect` read them back).

* **`text_inset`**: from the top of the frame to the top of the first
  line's text box, at the control's natural height (the height layout
  gives it when nothing constrains it). The core adds the font's ascent
  (`TextMeasurer::font_metrics`) to get the first baseline, so the inset
  must hold at any font size. `None` for kinds without text.
* **`content_placement`**: how the content moves when the frame is taller
  (or shorter) than its natural height. `Top`: it stays at the top
  (labels, radio groups). `Center`: it is centred, so it moves by half
  the extra height (AppKit push buttons and checkboxes). `CenterPast(p)`:
  it stays at the top until the frame has `p` points to spare, then is
  centred in the rest (AppKit's text field cell, `CenterPast(8.0)`, which
  centres only past its 4pt top and bottom inset).
  `Bottom`: it moves by the whole extra height. The core computes the
  baseline in any frame from these (`ControlMetrics::first_baseline_in`),
  so a backend must not move content in a way its placement does not
  describe; a control whose native placement is something else reports
  the nearest variant and a note in its backend's metrics.
* **`alignment_insets`**: how far the visible edge (bezel, glyph, focus
  ring excluded) lies inside the frame on each side, as AppKit's
  alignment-rect insets. Zero means the frame is the visible edge.

`DefaultMetrics` carries AppKit's values, which GTK and Win32 inherit until
they report their own (WS-5 and WS-6 Phase D). Metrics are not protocol: a
change in them never needs a wire change, only `UiCore::set_metrics` (the
core then re-lays out every window).

## Threading

Everything — `init`, `handle_event`, mutation application, measurement — on
the main thread. Backends must not touch `UiCore` from other threads.

## Protocol evolution and capabilities

These protocol types are `#[non_exhaustive]`, so variants and fields can be
added to them without breaking backends:

* enums: `Mutation`, `Event`, `Prop`, `WidgetKind`, `NativeParent`,
  `ColorValue`, `SystemColor`, `WindowBackground`, `WindowAppearance`,
  `Appearance`, `Material`, `ImageFit`, `FontFamily`, `FileDialogKind`,
  `ControlSize`, `ButtonStyle`, `ButtonRole`, `Truncation`,
  `AccessibilityRole`, `Key`, `MenuRole`, `SubmenuRole`, `NativeMenuEntry`,
  `AlertStyle`, `AlertBehavior`, `DialogPresentation`, `WindowActivation`,
  `PointerPhase`, `PointerButton`,
  `CursorKind`, `PathCommand`, `FillRule`, `LineCap`, `LineJoin` and
  `AnimationCurve`;
* structs: `Capabilities`, `FileDialogOptions`, `TextEdit`, `Shortcut`,
  `NativeMenu`, `NativeMenuItem`, `AlertButton`, `AlertOptions`,
  `FileDialogResult`, `PointerEvent`, `Shadow`, `ShapePath`, `Stroke` and
  `Environment` (and, on the app side, `Style` and `Window`).

The plain value types `WidgetId`, `WindowId`, `Rect`, `Size`, `Rgba`,
`TextAlign`, `TextStyle`, `Modifiers`, `MenuItemId`, `PointerMask` and
`CornerRadii` are not
`#[non_exhaustive]`. Changing them is a breaking change.

Individual enum variants are not `#[non_exhaustive]` either. If a field is
added to a struct variant, a pattern that lists every field without `..`
stops compiling. Destructure `Mutation::Create` and `Mutation::CreateWindow`,
which are expected to grow, with a trailing `..`, for example
`Mutation::Create { id, kind, parent, props, .. }`. All four native backends
do.

Every backend `match` on a non-exhaustive enum needs a wildcard arm. That
arm calls `aluminium_core::unhandled!(backend, category, &value)`, which
prints one line per variant in debug builds and nothing in release, and
otherwise leaves the native tree as it is:

* An unknown `Mutation` or `Prop` is ignored, and an unknown value inside a
  known prop (an `ImageFit`, `Material`, `FontFamily` or `WindowAppearance`,
  say) skips the setter, keeping the current native state rather than
  guessing.
* An unknown `WidgetKind` still gets a native placeholder (an empty view),
  so the `SetFrame`, `SetProp` and `Destroy` that follow for its id stay
  valid.
* An unknown `NativeParent` leaves the widget detached where the platform
  allows it. Where it does not (Win32 child windows need a parent), the
  widget is not created, and the backend drops every later mutation for its
  id, and for widgets created under its content area, until their `Destroy`.

Silently ignoring something is not the same as supporting it. A backend
declares what it supports with `UiCore::set_capabilities(Capabilities)`
before `init`; apps and tests read it back with `UiCore::capabilities()`.
Every capability defaults to `false`, so a backend that declares nothing
claims nothing. The interaction vocabulary has one capability per feature:
`sibling_order`, `hidden`, `accessibility`, `focus`, `key_events`,
`key_equivalents`, `button_roles`, `button_styles`, `control_sizes`,
`tooltips`, `text_truncation`, `selectable_text`, `ime_composition` and
`window_scale`. Menus, dialogs, pointer events and the presentation
primitives have theirs too; see [Phase C capabilities](#phase-c-capabilities).

## Testing backends

`cargo test -p aluminium-core` exercises the protocol against the headless
backend; read `headless.rs` to see batch application done canonically. The
headless backend declares `headless_capabilities()`: everything it models
and validates (`sibling_order`, `hidden`, `accessibility`, `focus`,
`key_events`, `key_equivalents`, `button_roles`, `ime_composition`,
`window_scale`, appearance reports and overrides, `timers`, `file_dialogs`,
`surface_pointer`, and the [Phase C](#phase-c-capabilities) features it
models), but none of the purely visual features, because it draws
nothing. A conformance runner can therefore use a native backend's declared
capabilities to choose which reference scenarios apply. A
native backend can be smoke-tested with the smoke hook: when
`ALUMINIUM_SMOKE_MS=<n>` is set (`n` from 1 to 2147483647, Win32's
`USER_TIMER_MAXIMUM`; other values are ignored with a warning),
`UiCore::init` also emits a `StartTimer` for `n` milliseconds, and that timer's `Tick` closes every window as if the
user had closed each one, ending in `Quit`. A backend that runs timers and
handles `Quit` therefore exits cleanly with no further support, for example
`ALUMINIUM_SMOKE_MS=500 cargo run -p counter-rs`.

**Idle.** The headless reference knows exactly when an app has nothing
left to do: `HeadlessUi::has_posted_work()` (work posted through a
`UiHandle` waiting to run) and `has_timers()` (a timer started and not
stopped). `HeadlessUi::run_until_idle(max)` runs posted work, then jumps
the headless clock to the next timer (`next_timer_due()`), until neither
remains, and returns the clock time that took; an app with a timer that
never stops fails at `max`. Work a thread has not posted yet is invisible
to it, so a test joins its threads first. For example binaries,
`ALUMINIUM_HEADLESS_UNTIL_IDLE_MS=<n>` makes the `aluminium` facade run
this way (`headless::HeadlessUntilIdle`) and print
`ALUMINIUM_HEADLESS_IDLE_AFTER_MS=<ms>` on stderr. An app with a timer
that never stops (the gallery's clock) is never idle; pair the variable
with `ALUMINIUM_SMOKE_MS`, whose tick closes every window and quits.

# Visual layer additions

`Surface` and `SecureInput` are appended widget kinds. SecureInput follows the
TextInput contract using `NSSecureTextField`, a hidden GTK entry, or
`ES_PASSWORD`. Surface accepts `Background`, `BorderColor`, `BorderWidth`,
`CornerRadius`, `Material`, and the shared interaction props. With a material
present, Background renders as a tint layer above the material and behind
children; without one it fills the surface layer directly.

Surface is a real native parent: `NativeParent::SurfaceContent(id)` makes child
frames relative to its bounds. Backends create the parent first, clip children
to rounded bounds, and destroy them leaf-first. This guarantees the surface
paints behind its descendants. Horizontal surface content uses a single `Row`
child; Surface itself has column flex direction.

On AppKit, the Surface container remains the native parent and clipping/border
owner. Its material view is its backmost subview: `Glass` uses a runtime-found
`NSGlassEffectView`, otherwise `NSVisualEffectView` popover material; `Sidebar`
and `Popover` use their corresponding visual-effect material, with Sidebar
using behind-window blending. Replacing a material must preserve this ordering.
`Clickable` and `Hoverable` are backend capability props emitted by the core
only when the corresponding Surface handler exists. They are not application
styling APIs. Tracking geometry must be refreshed after every `SetFrame`.

A hoverable surface is hovered while the pointer is over it or over anything
inside it that is part of its window, however the pointer got there: straight
onto a control inside, enabled or not, counts as much as over the edge. Report
`HoverChanged` only when that changes, so moving between the surface and what is
inside it reports nothing. Of hoverable surfaces inside one another each is
hovered by itself. A hover does not start for a surface that is hidden or is not
`Hoverable` at the moment, also when the pointer gets to a control inside it.

While a modal surface is up, nothing behind the topmost one is hovered, wherever
the pointer is and whether or not the modal surface covers that place. What was
hovered as it came ends with one `false`. As it goes, the hover is there again
with no move of the pointer, if that is still over the surface. Behind is what
comes before it in document order, as for the keyboard; the modal surface, what
is in it and what comes after it are hovered as ever. Never tell the return
inside the app's answer to a hover: it may show a modal surface as a hover
starts and end it with the hover, and the two would be told inside one another
without end. A short pause before the return also leaves the time to draw.

On Win32 the moves over a web page go to the browser's process: a pointer
straight onto a page inside a surface starts no hover before it touches the
surface or another control in it. `HeadlessUi` has no pointer to follow: it
reports the hover that a test says, and remembers it while a modal surface is
up.

`CreateWindow`'s appended fields control transparent/full-size titlebars,
background, background dragging, and initial appearance. Applications use the
cross-platform `TRANSPARENT_TITLEBAR_INSET` constant (28 logical points) when
content should clear traffic lights. `SetWindowAppearance` changes or resets a
window override; the public `set_window_appearance` helper enqueues it for the
window whose event is being handled through the normal mutation batch. The
setter returned by `use_appearance_setter` instead captures its window during
construction, so effects and timers can enqueue the same mutation safely.

`StartTimer` and `StopTimer` manage repeating main-loop timers. `Tick`,
`HoverChanged`, and window-scoped `WindowAppearanceChanged` obey the normal
serialized main-thread
event cycle. IDs are core-owned; a late tick after scope disposal is a no-op.
Starting an existing timer ID replaces it. Stopping an absent ID is a no-op.
Backends stop a timer only for its `StopTimer`, and every remaining timer on
`Quit`; closing the last window does not stop timers (see
[Control flow](#control-flow)). Effective appearance is reported per window after initial native
window creation and thereafter only when the effective Light/Dark value changes;
per-window overrides participate in the same effective-appearance path.

`FontFamily(System|Mono)` applies to text-bearing widgets, and measurement must
use the identical family.

**App fonts (protocol 17).** `FontFamily::Named` names a family registered
with `aluminium_core::fonts` (process-wide; [FONTS.md](FONTS.md)). A
backend that draws registered fonts returns `true` from
`supports_family` for every `Named` family, and draws and measures it in
the face `fonts::select_face` picks (`Instances::Variable` for a text stack
with variable fonts, `Instances::Static` for one with static faces only,
as GDI), registering that face with the platform the first time it is
drawn. It sets the axes `FontFace::variations` gives (weight and optical
size), makes sure the name it draws by can only be that face, and draws
the bytes of `FontFace::data`, which are the ones the core checked. A
family with no registered face is the system font. When a family gains a
face, or one is replaced, the core re-measures the text using it and sends its
`FontFamily` again: the backend resolves the family afresh then, even
though the prop did not change, and its measurer drops what it cached for
the family (`fonts::changed_since`); a face no longer in
`fonts::current_ids` is released from the platform once nothing draws in
it. `Prop::Figures(Tabular)` asks for
tabular digits: OpenType `tnum`, or the family's tabular static where the
text stack cannot turn features on. A `Create` leaves `Figures` out when
it is `Proportional` (the default).

# Menus, dialogs, pointer and presentation

This part of the contract covers the protocol added in WS-1 Phase C. Each
feature has a `Capabilities` flag. A backend that leaves the flag false may
ignore the mutations and props involved (with the `unhandled!` diagnostic),
but must still keep the event promises listed under *If unsupported*, so the
core never waits on an answer that will not come.

Common rules for everything below:

* **Ids.** Every id in this section is allocated by the core: menu item
  ids (`MenuItemId`), alert ids and file dialog ids. Ids are never reused
  within a process. A backend never invents one; it only echoes ids it was
  given.
* **Lifetimes.** The core keeps an app callback (a menu item handler, an
  alert or file dialog completion, a pointer handler) only while what it
  belongs to is live, and drops it outside any core borrow, so its captures
  may touch the UI when dropped. A context menu's handlers go when the menu
  closes (chosen or dismissed), is replaced, or its widget is removed; a
  request's callback goes when it completes or its window closes; the menu
  bar and environment go when the app quits or its `UiCore` is dropped.
* **Late events are safe.** The core ignores an event whose id it no
  longer knows: a `MenuAction` for an item of a replaced menu bar or a closed
  context menu, an `AlertCompleted` or `FileDialogFinished` for a window
  that has closed, a `Pointer` for a destroyed widget. A backend does not
  need to filter these out, and must not panic on their account.
* **Main thread, one event at a time,** as everywhere else. A modal
  dialog's nested run loop must not deliver an event while a batch is being
  applied.

## Menus

`Capabilities::menu_bar` (the app's bar), `Capabilities::context_menus`.

### Model

A menu is plain data: `NativeMenu { title, entries, role, presentation }`, whose entries
are `NativeMenuEntry::Item(NativeMenuItem)`, `Submenu(NativeMenu)` or
`Separator`. An item carries:

| Field      | Meaning |
|------------|---------|
| `id`       | Core-allocated `MenuItemId`, unique across every menu ever sent. |
| `title`    | The visible title. For a role item the core fills in the role's standard English title (`MenuRole::title`); a backend may substitute the platform's localized title. |
| `shortcut` | `Option<Shortcut>`, shown in the menu and matched by [keyboard dispatch](#menu-shortcuts-in-keyboard-dispatch). `Modifiers::PRIMARY` is Command on Apple platforms and Control elsewhere. For a role item the core fills in the role's standard shortcut on the backend's keyboard platform (`UiCore::keyboard_platform`). GTK leaves it out of a context menu's item when it only repeats the title (Delete, Delete); the key still works. |
| `enabled`  | Whether the item can be chosen. A disabled item is drawn disabled and reports nothing. |
| `checked`  | `None`: not a checkable item. `Some(state)`: show a check mark when `true`. |
| `role`     | `Option<MenuRole>`: a standard item. See below. |
| `icon`     | `Option<Icon>`: the icon before the title (protocol version 18). A drawn menu shows it. **Not yet:** native menus (AppKit, GTK, `HMENU`) leave it out. |
| `style`    | `MenuItemStyle` (protocol version 18): `Normal`, or `Destructive` for an item that destroys data, which a drawn menu shows in the theme's destructive colour. Open-ended: a tag this build does not know reads as `Normal` (`MenuItemStyle::known()`). **Not yet:** native menus show every item as `Normal`. |
| `action`   | Whether choosing the item reports `Event::MenuAction`. `false` only for role items the platform performs itself. |

`NativeMenu::role` (`SubmenuRole::Window`, `Help`) marks a submenu the
platform treats specially: AppKit registers it with `setWindowsMenu:` or
`setHelpMenu:`. Other backends may ignore it.

### How a menu is drawn

`NativeMenu::presentation` (`MenuPresentation`, protocol version 13) says
whether the platform draws the menu (`Native`: an `NSMenu`, a Win32
`HMENU`, a GTK `PopoverMenu`) or the backend draws it in the app's theme
(`Drawn`). The core decides, so a backend never receives `Auto`, and a menu
and all its submenus have the same value. It covers the bar's menus,
context menus and status item menus, and `NativeToolbar::overflow` says
the same for a toolbar's menu of items that do not fit.

The app sets it with `App::menu_presentation`, and overrides it with
`MenuBar::presentation`, `Menu::presentation` and
`Toolbar::overflow_presentation`; a menu's own value wins over the bar's,
the bar's over the app's. `Auto`, the default, is `Drawn` on Windows and
`Native` on macOS and GTK. `Drawn` needs `Capabilities::drawn_menus`;
without it the core sends `Native` and warns once if the app asked for
`Drawn`. A drawn menu keeps every rule of this section: items, shortcuts,
roles, state, the snapshot rule and what assistive technology hears.

`MenuPresentation` is open-ended: more ways may come (native menus made dark
through Windows' undocumented calls, say). A tag this build does not know
decodes as `MenuPresentation::Unknown` rather than being refused, and a
backend reads it with `MenuPresentation::known()`, which is `Auto` (warning
once); a backend then treats it as `Native`.

A backend that draws menus follows these rules besides:

* **Colours and measures** come from the theme where the menu was asked for:
  `UiCore::theme_at(ThemePlace::Widget(id))` for a context menu (inside the
  `ThemeScope`s around its widget), `Window(id)` for a toolbar's overflow
  menu, `App` for a status item's menu. The answer is a read-only snapshot,
  resolved for the place's appearance and contrast, whose `menu()` is what a
  menu needs. It may be asked for at any time, also between the batches of an
  event. The items of an open menu are a snapshot; its colours are not: ask
  again after each batch and when the system's settings change, and paint
  anew when the answer differs.
* **It never takes the activation** from the window it belongs to, and the
  focus stays where it was, or goes back there: to the web page, too, if the
  page had it, unless the page or its window went meanwhile.
* **It ends** when the user presses elsewhere, goes to another app or
  window, or its window is moved, resized, disabled (by an alert, say) or
  closed; and by the snapshot rule below no sooner for any change the app
  makes.
* **The keyboard is the menu's** while it is open: the arrows, Home, End,
  Return, Space, Escape, and the first letters of the titles. A key that
  ends it does nothing else, neither by its repeats nor by its release.

**Win32** draws context menus, status item menus and the overflow menu
(`drawn_menu.rs`), as WinUI's `MenuFlyout` with the default theme, and the
menu bar (`drawn_menu_bar.rs`) as WinUI's `MenuBar`. Native ones stay
available by each of the four overrides.

A drawn menu bar follows these rules besides:

* **The bar decides the strip.** The strip of titles is drawn or native by
  the bar's resolved presentation (`MenuBar::presentation`, else the app's),
  which `Mutation::SetMenuBar` carries as `presentation` (protocol version
  19); it is never half of each. In a **native** bar every menu is native, also
  one that asks for `Drawn`: Windows opens them itself. In a **drawn** bar a
  menu that asks for `Native` keeps its drawn title and opens as a native
  popup under it; moving to a neighbouring title, with Left, Right or the
  pointer, ends that popup and opens the neighbour.
* **One row.** The strip is one row high at the top of the client area,
  above the command bar, and never wraps. Titles that do not fit go, in
  order, into a "…" menu at its end, each as a submenu there; Alt and a
  title's letter still opens it. The bar never raises the window's minimum
  width: at the narrowest only "…" is left.
* **The content keeps its size** when the window opens with the bar, and
  when the bar comes, goes, or changes between drawn and native: the window
  grows or shrinks by the bar's height instead, as it does for a native bar.
  A window that cannot grow keeps its frame instead, and its content gives
  up the bar's height. That is a window at the largest size Windows allows
  on its screen (its maximum tracking size), such as one that asked for
  more than the screen holds. A native bar's content gives up the HMENU's
  height the same way.
* **The keyboard.** Alt or F10 alone goes to the bar, with its first title
  highlighted, and again leaves it; Escape leaves it too. Leaving, or a
  click elsewhere, gives the keyboard focus back to the control that had
  it, a web page included. Alt and a letter opens that title's menu; Left
  and Right move between titles, and from an open menu to the neighbour's;
  Down, Return and Space open; Escape in a menu goes back to its title.
  Alt+Space still opens the window's system menu; AltGr and Alt+Tab do
  nothing to the bar.
* **The pointer.** A press on a title opens its menu and a press on the open
  title closes it; press, drag and release on an item chooses it; while a
  menu is open, moving over another title opens that one instead.
* **Changes wait.** A `SetMenuBar` that arrives while one of its menus is
  open is applied once that menu has closed and its choice is reported, as
  for a native bar.
* **Alerts.** While an alert blocks the window, its strip takes no press,
  key or UI Automation action, and opens no menu.
* **Assistive technology** finds a menu bar with one menu item per title
  (its access key, ExpandCollapse), and hears menu mode start and end.

### Roles

A role item behaves like the platform's own standard item:

* **Always native** (`MenuRole::is_always_native`): `Undo`, `Redo`, `Cut`,
  `Copy`, `Paste`, `Delete`, `SelectAll` act on the focused control;
  `CloseWindow`, `Minimize`, `Zoom`, `BringAllToFront` on the key window;
  `Hide`, `HideOthers`, `ShowAll`, `Services` on the app. Their `action` is
  always `false`. AppKit sends the standard selector (`undo:`, `copy:`,
  `performClose:`, `hide:`, ...) to a nil target, so the responder chain
  validates and performs it. GTK and Win32 perform the equivalent on the
  focused widget or key window. On both, `Copy`, `Paste` and `SelectAll`
  reach a cell grid as Ctrl-Shift-C, -V and -A, and a web page with the
  focus has the commands in its own focused element, a frame's too. The page
  sees its own `copy`, `cut` or `paste`, which it may refuse. One that is
  loading, or is not there, has none. They differ in what comes before: on
  Windows one `keydown` with an empty `key` and `code`, and no command if
  the page cancels that; on GTK no key event, but `beforeinput`.
  `CloseWindow` must go through the normal close path, so the core sees `WindowCloseRequested` and decides.
* **About, Settings, Quit** report `MenuAction` when the app gave them a
  handler (`action: true`). Without one:
  * `Quit` performs the standard quit: send `WindowCloseRequested` for every
    open window, in ascending `WindowId` order, stopping once a `Quit`
    mutation has been applied. This is the same path as
    [termination](#termination).
  * `About` shows the platform's standard about panel where one exists
    (`orderFrontStandardAboutPanel:`); elsewhere it does nothing.
  * `Settings` has no standard behaviour, so the core sends it disabled.
* **macOS-only roles** (`MenuRole::is_macos_only`: `Hide`, `HideOthers`,
  `ShowAll`, `Services`, `BringAllToFront`) are omitted by other backends,
  together with any separator left doubled, leading or trailing by the
  omission.

### Menu bar

`Mutation::SetMenuBar { menus }` replaces the whole bar. `menus` holds one
`NativeMenu` per top-level menu, in order.

* **The standard bar.** `menus: None`, or no `SetMenuBar` at all, means the
  platform's standard bar. Without an app bar the core sends nothing, so a
  backend installs its standard bar at startup, before `init`'s batch is
  applied, and keeps it until a `SetMenuBar { menus: Some(..) }` arrives.
  The standard bar is:
  * **AppKit:** the app menu (About *App*, Hide *App*, Hide Others, Show
    All, Quit *App*), Edit (Undo, Redo, Cut, Copy, Paste, Delete, Select
    All, each the standard selector to a nil target), Window (Minimize,
    Zoom, Bring All to Front, registered with `setWindowsMenu:`) and Help.
    Command-W performs `performClose:`; Quit goes through
    [termination](#termination).
  * **GTK and Win32:** no menu bar. Ctrl-Q quits and Ctrl-W closes the key
    window through the same paths as the `Quit` and `CloseWindow` roles,
    and the editing shortcuts are the controls' own.
* **Opting out.** `SetStandardMenuBar { bar: StandardMenuBar::None }`, from
  `App::standard_menu_bar`, comes first in `init`'s batch and leaves out
  what the platform adds of its own, shortcuts included. Without a bar of
  the app's nothing but the system's own ways (the Dock, the taskbar, the
  title bar, Alt-F4) quits the app or closes a window; with one, the bar has
  the app's items and no others. Requires `standard_menu_bar`; the default,
  `Auto`, is never sent.
  * **AppKit** cannot show an empty bar: the app menu stays, with no items,
    or with the app's `About`, `Settings` and `Quit` ones and no
    `Services`, `Hide` or `Quit` added. The editing shortcuts (undo, redo,
    cut, copy, paste, select all) go on working, from a hidden menu: a web
    page and a save panel's name field have them from the Edit menu alone.
  * **GTK and Win32:** Ctrl-Q and Ctrl-W are the app's.
* **App menu assembly on macOS.** AppKit's first menu is always the app
  menu. The backend builds it from the app's `About`, `Settings` and `Quit`
  role items, wherever they appear in `menus`, plus the native `Hide`,
  `Hide Others`, `Show All` and `Services`, in the platform's standard order
  (About, separator, Settings, separator, Services, separator, Hide, Hide
  Others, Show All, separator, Quit). Those three items are moved, not
  copied: the menu they came from no longer shows them, and a top-level
  menu left empty is dropped. When the app supplies no `Quit` item, the
  standard Quit is added anyway. Other backends leave the items where the
  app put them.
* **Replacement.** A `SetMenuBar` replaces the previous bar entirely.
  Every item id in it is new; the previous bar's ids are dead, and a late
  `MenuAction` for one is ignored by the core. Only the bar the user last
  opened keeps its handlers: report `MenuBarShown { item }`, with any item
  of the bar, when the user opens one of its menus, and call
  `UiCore::menu_bar_closed` once no menu of the bar is open and the user's
  choice, if any, was reported; the core keeps that bar's items until then.
  Apply the batch the call returns. Use the platform's real close signal:
  on AppKit once the loop that tracked the menu has returned, on GTK after
  the popover's `closed` and the chosen item's action, on Win32 behind the
  `WM_COMMAND` that follows `WM_EXITMENULOOP`. Report the close of a menu
  whose window was destroyed too.
* **Ordering.** The initial bar comes in `init`'s batch after every
  `CreateWindow`. Later bars come in any batch, when a signal the app's
  menu builder read changes.
* **Windows.** The bar belongs to the app, not to a window. GTK and Win32,
  which draw menus inside windows, show the same bar in every window,
  rebuilding each when it changes. Closing a window does not affect it.
* **The focus.** A menu borrows it. Once a menu has closed, however it
  closed, the focus is where it was as the menu opened, a text's selection
  too, and the next key goes there, without another click. A context menu
  does the same. What the chosen item does comes after that, so a command,
  a role or a dialog that moves the focus has the last word. AppKit's and
  Win32's menus never take it. GTK's do, and leave it in a menu no longer
  on screen or give it to another widget: there the backend gives it back,
  before the next frame.

`Mutation::SetMenuItemState { item, enabled, checked }` updates one item of
the bar, of a status item's menu, or of a context menu not yet on screen,
without rebuilding anything. It carries the item's full state: apply
`enabled` and `checked` as given. An unknown `item` (a menu since replaced
or closed) is ignored. The core sends it when a reactive `enabled` or
`checked` value changes.

### An open menu is a snapshot

From the moment a menu opens until it has closed and its choice, if any,
was delivered, nothing in it changes: structure, titles, enabled and
checked state, key equivalents, handlers. What arrives meanwhile is held,
and the latest of it is applied once the menu has closed, before it can
open again. This holds for status menus, context menus and the menu bar,
submenus included.

* A choice runs the handler the snapshot held if the snapshot showed the
  item enabled, whatever happened since. A disabled item reports nothing.
  (The core drops a report of an item that was never enabled, and a choice
  for rows of which one is gone or disabled by then.)
* With no menu open, a shortcut uses the state at the time of the key press.
* Tie the release to the platform's own end of tracking, and to the
  teardown of what the menu belongs to, so that no update waits for good.
* What the menu was opened on may be built again meanwhile. Where the new
  menu reads the same, the core keeps the open one, with the ids it has, and
  a choice runs the new build's handler: the backend hears nothing. Where it
  reads otherwise (another entry, title or state), or the core cannot tell
  that it acts on the same thing, and as soon as a row it acts on is gone or
  disabled, the core closes it.
* Removing what the menu belongs to is not a change to hold back: a
  context menu whose widget goes and the menu of a removed status item
  close at once, and run nothing. Quitting closes any open menu.

`backend::HeldMenuUpdates` keeps the held mutations. How each backend knows:

* **AppKit** holds every menu update from `NSMenuDidBeginTracking` of any
  menu until `NSMenuDidEndTracking` and the action that follows it: the
  release waits for the next turn of the run loop.
* **Win32** holds the bar's from `WM_ENTERMENULOOP` to `WM_EXITMENULOOP`,
  and applies every change to a bar from a message posted behind the
  commands already in the queue, so a command always meets the bar it was
  chosen from. What changes while that message is on its way goes with it.
  A popup menu, drawn or `TrackPopupMenuEx`'s, is built
  for each opening.
* **GTK** holds the bar's while one of its popovers is on screen or a
  choice from it is yet to be reported. A status
  menu is drawn by the tray's host, in another process: every change is
  published as a new layout with new dbusmenu ids, and a click goes by the
  layout its id came from, however long it takes. A new layout waits
  between the host's `opened` and `closed`. Not every host sends `closed`,
  so a choice from that layout or a later `opened` publishes it too.
  `AboutToShow` does not: GNOME's host sends it right after `opened`, for
  the same opening. The layout opened last keeps its ids until the next
  opening.

### Choosing an item

When the user chooses an enabled item whose `action` is `true`, deliver
`Event::MenuAction { item, window }` after the menu has closed. `window` is
the key window at the time of the choice, or `None` when no window of the
app is key. The core runs the item's handler with `window` as the current
window (for a context menu item, the widget's window when `window` is
`None`), so window-scoped calls such as `show_alert` target it.

### Context menus

`Prop::ContextMenu(true)` marks a widget the app gave a context menu
(sent once, in `Create`'s props; any kind). The menu itself is built only
when asked for:

1. When the user asks for a context menu on such a widget (secondary click,
   Control-click on macOS, the Menu key or Shift-F10 while it has focus,
   a long press), deliver `Event::ContextMenuRequested { id, x, y }`, with
   `(x, y)` relative to the widget's frame (the keyboard form uses the
   widget's centre). Do not show a native menu of your own for a widget with
   this prop. A widget without it gets no context menu from the core; a
   native control keeps its own (a text field's Cut/Copy/Paste).
2. The core's reply contains
   `Mutation::ShowContextMenu { id, menu, x, y, opening }` when the app's
   menu has at least one entry, and nothing otherwise. `opening` names this
   showing of the menu; it increases with every `ShowContextMenu` and is
   never reused, even for the same widget.
   Show `menu` after the batch is fully applied, as a popup at `(x, y)`
   relative to widget `id` (AppKit `popUpMenuPositioningItem:atLocation:inView:`,
   GTK a `GtkPopoverMenu` on the widget, Win32 a popup of its own, or `TrackPopupMenuEx` for a native menu).
3. Each opening ends with exactly one report, once the menu has closed:
   * choosing an app item (`action: true`) reports `MenuAction` as above;
     that also ends the opening for the core, which drops its handlers
     after running the chosen one;
   * any other end reports `Event::ContextMenuClosed { id, opening }`:
     Escape, a click elsewhere, the widget hidden, **and choosing a
     role item the platform performs itself** (`action: false`, such as
     Copy). The backend performs the role natively, then reports the close.

   After the end, the core has dropped the opening's handlers: a later
   `MenuAction` for one of its ids, or a `ContextMenuClosed` for an older
   `opening`, does nothing.

At most one context menu is shown at a time. A new `ShowContextMenu`
replaces the one on screen; the old opening ends with it (the core has
already dropped it, so nothing needs to be reported for it, and a late
`ContextMenuClosed` naming it is ignored). `Mutation::CloseContextMenu
{ id, opening }` asks the backend to take that opening down (the core
retired it, for example because the widget was rebuilt in place and its menu
reads otherwise now); close it
if it is still shown or pending in the batch, and report nothing. If
widget `id` is hidden while its menu is shown, close the menu and deliver
`ContextMenuClosed`. If it is destroyed, close the menu and report nothing:
the core retired the menu with the widget. A `ShowContextMenu` for a widget
that is hidden by the time the batch is applied is not shown and is
reported with `ContextMenuClosed`; one for an unknown widget is ignored.
`SetMenuItemState` applies in batch order, so it can update a menu whose
`ShowContextMenu` came earlier in the same batch, before it is on screen;
once it is, the menu keeps its states.

*If unsupported* (`context_menus: false`): ignore `Prop::ContextMenu` and
never send `ContextMenuRequested`.

### Menu shortcuts in keyboard dispatch

Menu shortcuts are matched between steps 3 and 4 of
[keyboard dispatch](#keyboard-dispatch): after the text-input editing keys
and button key equivalents, and before button roles. The first enabled item
of the bar, searched depth-first in menu order, whose shortcut matches the
key and modifiers exactly is chosen, exactly as if clicked: a `MenuAction`
when its `action` is true, else its role's native behaviour. A disabled
item's shortcut does nothing and does not stop dispatch. AppKit gets this
order from `performKeyEquivalent:` (the key window's controls see the key
before the main menu). `HeadlessUi::press_key` is the reference.

## Termination

A platform request to quit the whole app (AppKit `applicationShouldTerminate:`
from Dock Quit, logout, restart or a quit Apple event; the `Quit` role or
standard shortcut; Win32 `WM_QUERYENDSESSION`; GTK's app `quit` action)
goes through the core, never around it:

1. Unless a `Quit` mutation has already been applied, send
   `WindowCloseRequested` for every open window, in ascending `WindowId`
   order, applying each reply before sending the next. Stop as soon as a
   reply's `Quit` has been applied.
2. If `Quit` was applied, the app agreed: AppKit answers `TerminateNow`
   (AppKit then ends the process, so `Backend::run` does not return); the
   other backends end their loop and return from `run`.
3. If a window is still open, the app refused (the core kept the window, for
   example to ask about unsaved changes). Only then does AppKit answer
   `TerminateCancel`, and Win32 return `FALSE` from `WM_QUERYENDSESSION`.
   Never answer `TerminateCancel` for any other reason: it tells logout and
   restart that the app refused, and cancels them.

## Alerts

`Capabilities::alerts`, and `Capabilities::windowless_alerts` for alerts with
no window. `Capabilities::sheets` says whether a blocking alert is drawn
attached to its window.

`Mutation::ShowAlert { id, window, style, title, message, buttons,
behavior, presentation, suppression }` asks for a standard alert with a title, a message (possibly
empty) and at least one button, in order. Each `AlertButton` has a
`title` and a `role`:

* `ButtonRole::Default` is the button Return chooses, drawn with emphasis.
  On an alert with no Default-role button nothing is chosen as it opens,
  so Return does nothing and the alert stays up, on every backend: the
  platform's own default (the first button on AppKit and Win32, the
  focused one on GTK) must not take it, not even when it is the
  Cancel-role button. Once the user has moved the focus with the keyboard
  to a button that is not `Destructive`, that button takes Return on
  Windows and GNOME, as every button there does: that is a deliberate
  choice, not an accident. On macOS Return is the default button's alone.
  A `Destructive` button never takes Return, wherever the focus is; Space
  presses it.
  A key that is held answers one alert. In one drawn inside its window on
  Win32 the repeats of Return, Escape and Space do nothing, so they do not
  answer an alert that the first answer opened.
* `ButtonRole::Cancel` is the button Escape chooses: Escape on an alert
  with a Cancel-role button completes it with that button's index, on
  every backend (AppKit's `\e` key equivalent, `TaskDialog`'s or the
  in-window dialog's cancel, `AdwAlertDialog`'s close response). An alert
  with no Cancel-role button closes on Escape too, on every backend, and
  completes with `None`; where the platform would ignore the key (an
  `NSAlert`), the backend handles it. Dismissing an alert in a test driver
  (`AlertResponse::Dismiss`) is pressing Escape.
* `ButtonRole::Destructive` is drawn as destructive where the platform has
  a style for it. Return never chooses it, also when Tab put the focus on
  it; Space does ("Who owns Return").

`style` (`Informational`, `Warning`, `Critical`) selects the icon and
emphasis (AppKit `NSAlertStyle`, GTK `AdwAlertDialog` or
`GtkAlertDialog`, Win32 `TaskDialogIndirect` with the matching main icon).
Button order on screen follows the platform's convention; the reported
index is always into `buttons` as sent.

Rules:

* **Ordering.** Present the alert after the batch is fully applied, like
  `ShowFileDialog`. Several alerts may be pending at once: show them one at
  a time per window (and one at a time among those with no window), in the
  order they were sent. An alert that blocks does not wait for a
  `NonBlocking` one. A `NonBlocking` one waits for every earlier alert of
  its window, and until nothing blocks the whole app. (Win32 runs an alert
  that blocks in a modal loop, and shows those one at a time in the whole
  app.)
* **One app-wide block at a time.** Alerts that block the whole app, a
  window's `BlockApp` or any blocking one with no window, show one at a time
  across the app. While one is up nothing else is presented, and it always
  takes input: no other block, and no window opened meanwhile, may disable
  it. It may come up over another window's `Block` alert, or over a
  `NonBlocking` one; those stay on screen and refuse input until it ends.
* **Waiting is not blocking.** An alert that waits for its turn is not on
  screen, blocks nothing and cannot be answered.
* **What it blocks** (`AlertBehavior`). One rule on every backend, for an
  alert with a window (`ShowAlert`) and for one with none (`ShowAppAlert`,
  which `show_alert` sends when no window is current: from a status item's
  menu, `on_start`, or a timer it started).

  | | with a window | with none |
  |---|---|---|
  | `Block`, the default | that window, and no other | every window of the app |
  | `BlockApp` | every window of the app | the same |
  | `NonBlocking` | nothing | nothing |

  * A window opened while something blocks every window is blocked too,
    until the last such block ends. The same holds under an app-modal file
    dialog.
  * **Every input path.** A blocked window refuses the pointer, the
    keyboard and what an assistive app does to it: a press, a value, a
    choice or a text set, its toolbar, its menus and its close button. The
    control keeps the value it had, and the app's handler does not run. The
    backend refuses this without drawing the window disabled, beyond what
    the platform's own alert does. What cannot be refused is listed below.
  * A window that is not blocked works as if there were no alert, by
    keyboard and for assistive apps too.
  * **Status items keep working** under every behaviour, `BlockApp`
    included: their menus open, their items are enabled as the app left
    them, and a choice is reported. They are the app's way out, and drawn by
    the system on every platform.
  * An alert with no window comes to the front, with the app activated as
    far as the platform and the activation policy allow. It is dropped
    without a report only when the app quits.
  * A `NonBlocking` alert stays above its window, or with none above the
    app's windows, until it is answered, and never above another app's
    window the user went to. It takes the keyboard from its own window only:
    if the user is in another window when it opens, they stay there. (GTK
    leaves that to the window manager.) What blocks the whole app blocks it
    too: it stays up and refuses input meanwhile.

  How the backends do it:

  * **AppKit.** `Block` with a window is a sheet
    (`beginSheetModalForWindow:completionHandler:`). The others are a panel
    of their own outside a modal session, because `runModal` stops the
    status bar's menus. For the two that block the app, the backend itself
    refuses what is aimed at the app's windows and their sheets: mouse,
    key, scroll and gesture events, pointer moves, accessibility presses on
    the toolkit's own controls and on the title-bar buttons, and text
    dropped, dictated or set by an assistive app. It also disables the menu
    bar. AppKit keeps the user's own input from a window under a sheet; the
    backend refuses the rest there, in that window only. Its close button is
    disabled by AppKit, which leaves its minimise and zoom buttons working,
    as under every sheet. A surface's hover is reported after the alert, if
    it changed. An accessibility press inside an open or save panel or a web
    page, which other processes draw, does not pass through the app and is
    not refused. A `NonBlocking` alert is a child window of its window, or
    floats.
  * **Win32.** An alert with a window is drawn inside it by default
    (`InWindow`, below): a dialog of the backend's own, owned by the window,
    with no loop of its own. `Block` covers the window's client area and
    disables the window; `BlockApp` disables the app's other windows as
    well, and every other drawn alert, a notice up on the same window
    included. `Native`, and an alert with no window, is a task dialog owned
    by its window, which it disables, with `BlockApp` disabling the others
    too; its loop would not run the contract's key dispatch for the windows
    left usable, so the backend routes their keys itself. Either way
    Windows keeps the pointer, the keyboard and UI Automation from a
    disabled window, but not what arrives by message (MSAA's default
    action, a text set) or through a pattern a client already holds (the
    toolbar's commands, its overflow button): the backend refuses those,
    in the content, the toolbar and its overflow menu, while the window is
    disabled. Scrolling by message is not refused, nor is anything inside
    a web page. A `NonBlocking` alert drawn inside its window is the card
    alone, over the window, which stays enabled, on the app's thread. A
    `NonBlocking` task dialog runs on a thread of its own: owned by its
    window, which stays enabled, or with none topmost while the app is in
    the foreground.
  * **GTK.** With libadwaita a blocking alert with a window is drawn inside
    it, otherwise it is a modal dialog transient for it. `BlockApp` also
    makes the other windows insensitive, or is modal for all of them. The
    grab and the overlay stop the pointer and the keyboard only. The backend
    refuses what comes over AT-SPI: it drops the event, puts the value back,
    stops the edit, and closes a list or a menu that opened. The buttons of
    another alert that is up do nothing until an app-wide one ends. A press
    inside a web page, which WebKit's process draws, is not refused, nor are
    the title bar's minimise and maximise buttons, a moved keyboard focus,
    or scrolling. A `NonBlocking` one is a dialog that is not modal, transient for its
    window or, with none, for whichever of the app's windows is active.
* **How it is drawn** (`AlertPresentation`). The core resolves the app's
  choice and sends `Native`, the platform's alert, or, on a backend with
  `in_window_alerts`, `InWindow`: drawn inside its window in the app's
  theme. `Auto`, the app's default, is `InWindow` on Windows and `Native`
  elsewhere. The choice changes the looks and nothing else: behaviour, keys,
  button order and accessibility are the rules here either way.
  `ShowAppAlert` has no window to be drawn in and is always native.
  **Win32** declares it: an alert with a window is drawn inside it
  (`drawn_alert.rs`), and `Native` is the task dialog. The drawn alert
  takes the window's palette (light, dark or high contrast, with the
  system's colours there) and the system's accent; the app's theme colours
  do not reach `ShowAlert` yet, so it does not follow them. It announces
  itself to UI Automation as a dialog (WindowOpened as it opens). In a
  window too short for it, its buttons stay in view along the window's
  bottom and the rest scrolls, by the keyboard (Page Up, Page Down, Home,
  End), the wheel, and the focus moving to the checkbox. GTK and AppKit do
  not declare it, and `InWindow` is native there.
* **"Don't ask again"** (`suppression: Option<AlertSuppression { title,
  checked }>`). A checkbox of the platform's own in the alert (AppKit's
  `suppressionButton`, a task dialog's verification box, a check button in
  an `AdwAlertDialog`), under every behaviour, checked as it opens when
  `checked`. It chooses nothing: Return and Escape still do, with the
  checkbox focused too. Requires `alert_suppression`, which says exactly
  that: a backend that declares it shows the checkbox for every alert with
  `suppression`, whatever its behaviour, window or size, and never reports
  `suppressed: true` for a checkbox the user could not see. Without it the
  core shows its own in-window dialog with the checkbox instead of the
  native alert (as it did before typed overrides), and records the
  checkbox's state.
  **GTK** declares it with libadwaita only. Where libadwaita's alert cannot
  be drawn inside the window (a notice, an alert with no window, a window
  too small for it), it is libadwaita's alert in a window of its own,
  transient for and blocking what the `GtkAlertDialog` would.
* **Completion.** Deliver exactly one
  `Event::AlertCompleted { id, button, suppressed }`
  per `ShowAlert`. `suppressed` is whether the checkbox was checked as the
  alert closed, whichever way it closed; `false` without one. `button` is `Some(index)` of the chosen button, or `None`
  when the alert closed without one (Escape on an alert with no
  Cancel-role button, or a platform that lets the user dismiss it
  otherwise). The core calls the app's callback once, with the same
  value; an index out of range reads as `None`.
* **Closed window.** When `window` closes (a `CloseWindow` mutation) while
  its alert is pending or on screen, dismiss the alert and report nothing.
  The core has already dropped the callback, and ignores a late
  `AlertCompleted`.
* `window` is always open when the core sends `ShowAlert`; the alert id is
  never reused.

*If unsupported* (`alerts: false`): the core sends no `ShowAlert`. It
completes the request itself with `None`, once the outermost dispatch
that asked is finishing (never inside `show_alert`, and never inside a
nested `handle_event` a handler made), in the same call; the callback runs
once, in the requesting window, and the mutations it causes are part of
that call's batch. Owed completions run in request order, and each checks
its window right before it runs: if an earlier completion closed that
window, the callback is dropped instead. A backend therefore never needs to
answer an alert it cannot show. A backend with `alerts` but without
`windowless_alerts` gets no `ShowAppAlert`: the core completes an alert with
no window in the same way.

## File dialogs

`Capabilities::file_dialogs`, plus `file_dialog_multiple`,
`file_dialog_directories` and `sheets`.

A backend reports the path the platform gave it as it is, never through a
lossy or failing string conversion. GTK's `gio::File::path()` and AppKit's
URL path (always Unicode on macOS) do. Win32 should build the `PathBuf`
from the shell item's wide string with `OsString::from_wide`; it converts
it with `PWSTR::to_string` today, which drops a name with an unpaired
surrogate (WS-5 follow-up). On the wire (version
16) `Event::FileDialogCompleted`'s path and `FileDialogResult`'s paths
cross as `NativePath`, `Utf8` when valid Unicode, else the host's bytes or
UTF-16 units, so a file name like `sample-\xff.txt` arrives intact.

`FileDialogOptions` gained:

* `multiple` — an open panel may return several paths
  (`allowsMultipleSelection`).
* `directories` — an open panel chooses directories instead of files
  (`canChooseDirectories` with `canChooseFiles` off;
  `GTK_FILE_CHOOSER_ACTION_SELECT_FOLDER`; `FOS_PICKFOLDERS`).
  `allowed_extensions` is ignored when it is set.
* `presentation` — `Modal` (the default here) or `Sheet` on `window`, as
  for alerts.

Save panels ignore `multiple` and `directories`.

A backend that supports these options completes a dialog with
`Event::FileDialogFinished(FileDialogResult { id, paths })`: every chosen
path in the platform's order, or an empty list for a cancel. More than one
path for a dialog without `multiple` is a contract violation. The older
`Event::FileDialogCompleted { id, path }` remains valid and means
`paths` of zero or one; the core treats the two identically, and a
backend may keep sending it if it supports neither new option.

Without `file_dialogs`, the core sends no `ShowFileDialog` and completes
the request itself as cancelled (no paths), as for unsupported alerts.
A backend that lacks `file_dialog_multiple` returns at most one path even
when `multiple` is set; one that lacks `file_dialog_directories` shows a
file panel. When a dialog's window closes first, close the panel if the
platform allows, and report nothing; the core drops the callback and
ignores a late completion.

## Pointer events

`Capabilities::pointer_events`; `Capabilities::cursors` for `Prop::Cursor`.

`Prop::PointerEvents(mask)` applies to `Surface` and `Shape`. It is a set
of `PointerMask` flags; the default is none:

* `PRESS` — report `Down` and `Up` of any button, and capture the pointer
  between them.
* `DRAG` — report `Move` while this widget holds the capture.
* `HOVER` — report `Move` while the pointer is over the widget and **no
  button is down**, whatever the press landed on (the core sends
  `Hoverable` for enter and exit; `HOVER` is for position). While any
  button is held, only the capturing widget hears about moves, and only
  with `DRAG`.

`Event::Pointer(PointerEvent { id, phase, x, y, button, modifiers,
click_count })` reports them:

* `(x, y)` is relative to widget `id`'s frame, in logical points, and may
  be outside it (negative, or beyond its size) during a capture.
* `button` is the button that went down or up, and the capturing button
  for `Move` and `Cancel` during a capture; `None` for a hover `Move`.
* `modifiers` are the flags held at the time. `Cancel` has none, whatever
  is held.
* `click_count` is the platform's multi-click count for `Down` and `Up`
  (1 for a single click, 2 for a double click; AppKit `clickCount`, GTK
  `n_press`, Win32 `WM_*DBLCLK` and the double-click time). The `Up` reports
  the same count as its `Down`, `Move` and `Cancel` report 0.

**Hit testing.** A press goes to the topmost visible widget under the
pointer that takes pointer input, and to that one alone: a surface around it
that reports presses, or is clickable too, hears nothing of it. Native controls
take it. A `Surface` or `Shape` takes it when it has a non-empty mask or
`Clickable(true)`.
Labels, images, dividers, progress bars, scroll views (their content
excepted), and surfaces and shapes without either let the press through to
what is beneath. `HeadlessUi::hit_test` is the reference. A disabled widget
takes its press like any other, and nothing comes of it. The core gives the
panel of a popover, a dialog and a compact sidebar a mask with `PRESS`, so
that a press on a label in it ends there, and not in the scrim beneath.
(Known exception:
on Windows a press that a surface lets through reaches the surfaces and
shapes beneath, but not a native control or a table there: it does nothing.
On GTK the same goes for a press let through by a label or an image, or by a
surface that wants the pointer for something else: a hover handler, a
tooltip, a cursor, a context menu, the focus or an accessible name.)

**Capture.** A `Down` on a widget with `PRESS` captures the pointer for
that widget until the `Up` of the same button:

* Every `Move` (with `DRAG`) and the `Up` go to the capturing widget,
  wherever the pointer is, even outside the window. AppKit gets this from
  `mouseDragged:`, GTK from a `GtkGestureDrag` or a grab, Win32 from
  `SetCapture`.
* A press of another button during a capture is not reported and does not
  move the capture.
* If the capturing widget is hidden (itself or an ancestor), or the system
  takes the pointer away (the window loses key status, a system gesture
  begins, `WM_CANCELMODE`, `WM_CAPTURECHANGED`), deliver `Cancel` at the
  last reported position, and end the capture. No `Up` follows. The same if
  it is disabled where the system sends nothing more to what is (GTK), or if
  `PRESS` is taken out of its mask: every `Down` ends once, with an `Up` or a
  `Cancel`. What a batch of the app's ends so is told once the batch is
  applied, also if that batch undoes it again. (`Clickable(false)` leaves a
  press that is reported to its `Up`, and no `Clicked` follows it, whatever
  `Clickable` is by then.)
  (Not yet everywhere: on AppKit and in `HeadlessUi`, `Clicked` still comes
  where `Clickable` is off and on again before the release, and there and on
  Win32 a press whose `PRESS` is taken out ends with its `Up`.)
* If a modal surface (`Prop::Modal`) comes over the capturing widget, its
  capture ends in the same way, in the batch that shows the surface. The
  release reports nothing, not even once the surface has gone. A cell grid's
  drag ends so too. An `Up` that was still to be told as the surface came is
  told as that `Cancel`, if its `Down` was. See "Modal surfaces" for what a native control does.
* If the capturing widget is destroyed, end the capture silently.
* A `Clickable(true)` surface still reports `Clicked` when a primary press
  that started on it ends over it, after the `Up`. A press that was
  cancelled, or whose surface was hidden or destroyed while it was held,
  never reports `Clicked`, even if the surface is shown again before the
  release.

**Touch.** A finger on what the backend takes presses for itself (surfaces,
shapes, cell grids, and with them the lists, tables and sliders the core
composes) follows one rule. A native control handles its own.

* A *tap* is a press and a release of the primary button: `Down`, `Up` and
  `Clicked`, by the same hit testing.
* A *pan* that scrolls what the widget is in scrolls it, and is no press.
  Where something scrolls, a press therefore waits until the finger has shown
  what it does. It is reported, at the point where the finger came down, when
  the finger lifts; when it moves in a direction nothing scrolls in, if the
  widget takes drags (`DRAG`, a cell grid); or when it has been held still
  for the platform's long press time and no context menu is there. Where
  nothing scrolls, `Down` comes at once.
* A *long press* opens the context menu where there is one, and is no press:
  nothing is selected, activated or clicked when the finger lifts.
* A press that was reported before a scroll or a menu takes the finger ends
  with `Cancel`.
* What the press is for may be hidden or disabled, or take no more presses,
  while it waits: then nothing comes of the finger, no menu either, also if
  that is back by the time it lifts.
* There is one press at a time in a window, and the first input to come down
  on such a widget has it: a finger from that moment on, also while its press
  waits. Another that comes down on one meanwhile, a finger or the mouse, does
  nothing for as long as it is down. A finger gives the window back when it
  lifts, when a scroll or a menu takes it, and when its press ends. Each input
  moves, ends and cancels its own press only.
* Of the fingers the first counts until it lifts, also once a scroll has it.
  While it is on such a widget, another on a native control *inside* that
  widget does nothing either, and the platform's gestures hear nothing of it:
  a second finger there would end the first one's long press. On a control
  elsewhere in the window it works as always, its long press too.
* Where the system has several seats, a finger is its seat's: what one seat's
  fingers do ends nothing of another's.
* A window that closes takes its fingers and its press with it.

GTK sends fingers as events of their own, and the backend follows this rule
(`touch.rs`). Windows turns a finger and a pen into mouse messages for a
window that does not ask for them, a long press into a secondary click; the
Win32 backend relies on that. For tables, lists, scroll views, text areas, open menus
and alerts drawn in the window it asks for the
pulls in the directions that there is more in (`fingers.rs`): Windows then sends
either the pull, with its swing, or the mouse messages once the finger has shown
that it is none. So a finger drags the divider of a split view, a surface, also where
the page round it scrolls up and down. A native slider, a log view, a web
view, a cell grid and a scroll indicator keep the finger, and a text area a pull
sideways, which selects. One that shows all its lines leaves a pull up or down to what
is round it. Known limit: where that scrolls, a finger that goes straight down in such a
text area does not select from line to line. A double tap still selects a word, a pull
sideways in its line, and the mouse and Shift with the arrow keys across lines. The open
choices of a native `Select` scroll by a finger too, by whole choices, if there are more
than the list shows; a pull chooses nothing and leaves the list open (`select_list.rs`). Choices that are all in view leave the finger
to Windows, which chooses where it lifts. A finger that lands on what still swings, or on
something inside that, only ends the swing: no `Down` is told of it, nothing is pressed,
chosen or opened, and it may pull on from there. What does not swing takes it as always: a
pane beside, the page round an inner one, a table's header, an alert's buttons under its
text. The mouse and a pen press during a swing as at rest (`pan.rs`). A Mac has no touch
screen.

`Prop::Cursor(CursorKind)` sets the cursor shown while the pointer is over
the widget (any kind), and during a capture by it. `CursorKind::Default`
restores the platform's arrow. The core sends it only when the app set a
cursor. A backend without `cursors` ignores it.

*If unsupported* (`pointer_events: false`): ignore `PointerEvents`; the app
receives no `Pointer` events.

## Presentation primitives

### Surface additions

| Prop | Capability | Applies to | Rules |
|------|------------|------------|-------|
| `Shadow(Option<Shadow>)` | `surface_shadow` | Surface | `Shadow { color, offset_x, offset_y, blur }`: a drop shadow following the surface's rounded shape, offset in logical points (positive y is down), `blur` the blur radius (≥ 0). `None` removes it. The shadow is drawn outside the surface's bounds, so its clipping must not clip the shadow (AppKit: shadow on an unclipped host layer, content clipped on a sublayer). |
| `Opacity(f32)` | `surface_opacity` | Surface, Shape | 0 to 1, default 1. Applies to the widget and everything inside it, composited as a group (`CALayer.opacity`, `gtk_widget_set_opacity`, a layered or `DirectComposition` visual on Win32). Opacity 0 still takes pointer input and focus; use `Hidden` to remove a widget. |
| `CornerRadii(CornerRadii)` | `surface_corner_radii` | Surface | Per-corner radii (`top_left`, `top_right`, `bottom_right`, `bottom_left`), each ≥ 0. Replaces `CornerRadius`; a later `CornerRadius(r)` means `CornerRadii::all(r)`. The radii arrive already fitted to the surface's frame, as `CornerRadius` does: where two on one side add up to more than the side, the core has shrunk all four by one factor (`CornerRadii::fitted`, the CSS rule), and sends them again when the frame changes. Do not cap them once more, corner by corner. Children are clipped to the same shape. AppKit: `maskedCorners` handles only equal radii, so unequal radii need a `CAShapeLayer` mask. |

`Shadow`, `Opacity` and `CornerRadii` are animatable (see
[Transactions](#transactions)). Colours in `Shadow` follow the
[colour rules](#colours). The headless backend rejects a shadow with a
negative or non-finite blur or offset, an opacity outside 0 to 1, a
negative or non-finite radius, and each prop on a kind it does not apply
to.

### Shape

`WidgetKind::Shape` draws a vector path. It has no native child content,
takes no focus, and has accessibility role `Image` when it has an
`AccessibilityLabel`; without one it is decoration and is not exposed.

| Prop | Rules |
|------|-------|
| `Path(ShapePath)` | `ShapePath { view_box, commands, fill_rule }`. The view box is also the shape's natural size: the core measures the shape at it unless the app set a size, and re-measures when a new path changes it. The commands (`MoveTo`, `LineTo`, `QuadTo`, `CubicTo`, `Close`) are in view-box coordinates; the view box is scaled to the widget's frame on each axis independently. The view box is positive and finite, the first command is `MoveTo`, and every coordinate is finite (`ShapePath::validate`). `fill_rule` is `NonZero` (default) or `EvenOdd`. Sent in `Create`'s props, and again whenever it changes. |
| `Fill(Option<ColorValue>)` | The fill colour, or no fill. Default: none. |
| `Stroke(Option<Stroke>)` | `Stroke { color, width, cap, join }`: `width` in logical points (> 0, finite), not scaled by the view box. `cap` is `Butt`, `Round` or `Square`; `join` is `Miter`, `Round` or `Bevel`. Default: none. |
| `Opacity`, `PointerEvents`, `Cursor`, `Hidden`, the accessibility props | As for Surface. |

The fill is drawn first, then the stroke, centred on the path. Content is
clipped to the frame. Mapping: AppKit a `CAShapeLayer`; GTK a custom widget
drawing with `GskPathBuilder` (or cairo); Win32 Direct2D path geometry.

*If unsupported* (`shapes: false`): still create an empty native view for
every `Shape`, so the `SetFrame`, `SetProp` and `Destroy` for its id stay
valid. This is the rule for unknown kinds.

## Transactions

`Capabilities::transactions`.

`Mutation::Transaction { duration_ms, curve }` makes the changes that
follow it in the same batch animate from their current values to the new
ones over `duration_ms` along `curve` (`Linear`, `EaseIn`, `EaseOut`,
`EaseInOut`):

* **Scope.** A transaction is positional. It lasts from its position to the
  next `Transaction`, which replaces it, or to the end of the batch. A
  `Transaction` with `duration_ms: 0` ends animation: what follows applies
  at once. The next batch starts without one.
* **What the core sends.** One animation per batch: when `with_animation`
  ran during an event (or flush), the core sends a single `Transaction`
  first in that batch, and every change in the batch animates with it,
  including writes made before or after the `with_animation` call, the
  effects they ran and the relayout. A batch without `with_animation`
  has no `Transaction`. Backends must still honour the positional rules
  above.
* **What animates.** `SetFrame` of a widget that already had a frame
  before this batch; and the animatable props `Opacity`, `Background`,
  `BorderColor`, `BorderWidth`, `CornerRadius`, `CornerRadii`, `Shadow`,
  `Fill` and `Stroke`. Everything else in the transaction (a `Create`, its
  first `SetFrame`, `Text`, `Hidden`, a `Destroy`) applies at once. A
  widget created in the batch appears at its frame without moving.
* **Interruption.** A change to a value that is still animating starts a
  new animation from the value currently on screen. A `Destroy` removes the
  widget at once, animation or not.
* **Geometry.** The core's layout already holds the final frames, and
  events see final state: a frame mid-animation is presentation only. Hit
  testing may use either the final or the on-screen frame.
* **Mapping.** AppKit `NSAnimationContext` with
  `allowsImplicitAnimation` (frames through the animator proxy, layer
  properties through `CATransaction` with the matching
  `CAMediaTimingFunction`); GTK and Win32 interpolate on a frame clock
  (`gtk_widget_add_tick_callback`; a timer or `DCompositionAnimation`).
* **Reduced motion.** The core never sends `Transaction` while the
  environment reports `reduce_motion` or for a duration of 0. A backend
  does not need to check the setting itself.

*If unsupported* (`transactions: false`): ignore `Transaction` and apply
every change at once.

`HeadlessUi::animations()` records each change applied inside a
transaction, with its previous and new frame or its new prop value, as the
reference for what animates.

## Environment

`Capabilities::environment`.

`Event::EnvironmentChanged(Environment { reduce_motion, increase_contrast,
accent, text_scale })` reports the user's platform settings:

* `reduce_motion` — AppKit `accessibilityDisplayShouldReduceMotion`, GTK
  `gtk-enable-animations` off, Win32 `SPI_GETCLIENTAREAANIMATION` off.
* `increase_contrast` — AppKit `accessibilityDisplayShouldIncreaseContrast`,
  GTK the high-contrast theme, Win32 `SPI_GETHIGHCONTRAST`.
* `accent` — the user's accent colour where the platform has one.
* `text_scale` — the text-size preference as a multiple of the default
  (1.0); reported only for now.

Send it once after `init`'s batch is applied if any value differs from
`Environment::default()`, and again whenever one changes. It carries the
whole environment. It is app-wide and has no window. The core ignores a
report equal to its current environment. Apps read it with
`use_environment()`, which is reactive.

*If unsupported*: send nothing; the core assumes the defaults.

## Phase C capabilities

| Capability | Covers |
|------------|--------|
| `menu_bar` | `SetMenuBar`, `SetMenuItemState`, `MenuAction` from the bar, `MenuBarShown`, menu shortcuts. |
| `context_menus` | `Prop::ContextMenu`, `ContextMenuRequested`, `ShowContextMenu`. |
| `alerts` | `ShowAlert`, `AlertCompleted`. |
| `windowless_alerts` | `ShowAppAlert`. |
| `sheets` | `AlertBehavior::Block` alerts with a window and `DialogPresentation::Sheet` file dialogs are drawn attached to the window. |
| `window_activation` | `CreateWindow`'s `activation`. |
| `file_dialog_multiple`, `file_dialog_directories` | The new `FileDialogOptions` fields and `FileDialogFinished`. |
| `pointer_events` | `Prop::PointerEvents`, `Event::Pointer`, capture. |
| `cursors` | `Prop::Cursor`. |
| `surface_shadow`, `surface_opacity`, `surface_corner_radii` | The Surface props of the same names. |
| `shapes` | `WidgetKind::Shape` and its props. |
| `transactions` | `Mutation::Transaction`. |
| `environment` | `Event::EnvironmentChanged`. |

The headless reference claims `menu_bar`, `context_menus`, `alerts`,
`file_dialog_multiple`, `file_dialog_directories`, `pointer_events`,
`transactions` and `environment`. It validates `sheets`, `cursors`,
`shapes` and the Surface props but does not claim them, because it draws
nothing.

The new events wrap a struct (`FileDialogFinished(FileDialogResult)`,
`Pointer(PointerEvent)`, `EnvironmentChanged(Environment)`) instead of
being struct variants, so fields can be added to them without breaking a
backend's patterns (see [Protocol evolution](#protocol-evolution-and-capabilities)).

# Chrome, icons and overlays (WS-1 Phase D)

Every addition here has a `Capabilities` flag that defaults to `false`. The
core never sends a mutation or prop for a capability the backend does not
declare. It falls back where it can (listed per feature) and otherwise
leaves the feature out. In debug builds it prints one warning per missing
capability, the first time an app asks for it. `ScrollToVisible` and the
accessibility states need no capability.

## Window styles and insets

`CreateWindow` carries `style: WindowStyle` and `subtitle`.
`SetWindowSubtitle` changes the subtitle.

* `Plain` is an ordinary title bar.
* Without `window_styles` the core sends `Plain` and an empty subtitle,
  whatever the app asked for.
* `Unified` merges the title bar and the toolbar into one band (AppKit
  `NSWindowToolbarStyleUnified`). Elsewhere it is the platform's default
  title bar and toolbar.
* `FullSizeContent` extends the content under the title bar (AppKit
  `NSWindowStyleMaskFullSizeContentView` with a transparent title bar).
  The backend must report the area the title bar and window buttons cover
  as `WindowInsetsChanged { window, insets }`. The insets cover the
  content area only: `top` is the title bar's (and toolbar's) height, and
  `leading` and `trailing` are what a control beside the content would
  hide, not the window buttons inside the title bar band. `SafeArea` pads
  content by all three, so on macOS, where the traffic lights sit in the
  title bar above the content, `leading` is 0 and content is not pushed
  right of them. (Custom content placed in the title bar band itself
  would need a separate title-bar leading inset, which is not in the
  protocol yet.) It sends one report after
  creating the window, and another whenever the area changes (a toolbar is
  set or removed, full screen, a scale change). It sends nothing while the
  area is unchanged.

The core keeps content where the backend puts it. Apps pad by the insets
with `use_window_insets()` or `SafeArea`. Requires `window_styles`;
reporting insets requires `window_insets`. Without `window_insets` a backend
sends no `WindowInsetsChanged`, keeps the content below its title bar, and
the core ignores any report, so the insets an app pads by stay zero. `TRANSPARENT_TITLEBAR_INSET` is
deprecated in favour of the reported insets.

## Window controls

`CreateWindow`'s `controls: WindowControls { resizable, minimizable,
zoomable, closable }`, from `Window::resizable(…)` and its siblings, is what
the user can do to the window. Everything is on by default. Requires
`window_controls`.

* **Every input path.** What is off is off in the title bar (its buttons
  and its double-click), at the window's edges, in the menus (the system's
  and the app's own `Zoom` and `Minimize` role items), for shortcuts (the
  roles' included) and for assistive technology. Its button is disabled,
  or absent where the platform does that.
* **The app is not bound.** `CloseWindow` closes a window that is not
  `closable`, and a quit asks it as any other. (`WindowCloseRequested` is
  not sent for a user's close that is off: the backend refuses it. A driver
  that ends a test closes such a window through the core,
  `UiCore::take_down_window`.)
* **Not resizable:** the window opens at exactly `width` by `height` (its
  minimum does not apply) and keeps that size. The core never sends
  `zoomable` with it. Tiling and snapping are resizes; maximising and full
  screen go with `zoomable`. A frame restored under an `autosave` name gives
  the window its place only.
* **AppKit** leaves the style mask's bits out. macOS tiles with "Fill" as a
  resize, so it goes with `resizable`.
* **Win32** leaves `WS_THICKFRAME`, `WS_MINIMIZEBOX` and `WS_MAXIMIZEBOX`
  out, greys the system menu's Close, refuses the matching `WM_SYSCOMMAND`s
  (the title bar, the system menu, Alt+F4, Win+arrow), and draws only the
  buttons that remain in a custom title band. The app's `Zoom` and
  `Minimize` role items send the same `WM_SYSCOMMAND`s, so they are refused
  the same way.
* **GTK** makes the window not resizable or not deletable, and leaves the
  buttons that are off out of the header bar's decoration layout. It
  disables GTK's `window.toggle-maximized` and `window.minimize` actions
  (the title bar's window menu), claims a title-bar double-click before
  the header bar's window handle sees it, and does nothing for the `Zoom`
  and `Minimize` role items. A window manager's own route (a shortcut, a
  compositor's gesture) is undone: a maximise or full screen is taken
  back, a minimised window is presented again.

## Window placement

`CreateWindow`'s `placement: WindowPlacement`, from `Window::placement(…)`,
is where the window opens. Requires `window_placement`.

* `Auto`, the default, is the platform's choice.
* `Centered` is the middle of the work area: the display less its menu bar,
  Dock or taskbar.
* `At { x, y }` puts the frame's top-left corner, title bar included, that
  far from the work area's. A window that would leave the work area, even
  in part, is moved back just inside it.
* `StatusItem { id }` hangs the window from a status item, as its popover:
  see [Status item popovers](#status-item-popovers). It needs
  `status_items`, not `window_placement`.
* **Which display**, for `Centered` and `At`, on every backend: the one
  holding the app's key window as the window opens; with none, the primary
  display (on macOS the one with the menu bar).

A frame restored under the window's `autosave` name wins: the user put the
window there.

* **Win32** places the frame (DWM's extended frame bounds) in the work area
  of the active window's monitor, at that monitor's DPI.
* **GTK** cannot place a window (Wayland leaves it to the compositor, and
  GTK 4 has no call for it on X11 either), so it declares
  `window_placement` off and the core sends `Auto`.

## Toolbars

`SetToolbar { window, toolbar }` replaces the window's toolbar, or removes it
with `None`. A `NativeToolbar` is plain data, shaped like the menu model.
Each `NativeToolbarItem` has an id, a title, an optional `Icon`, a
`ToolbarPlacement`, a kind (`Button`, `Search { placeholder }`,
`FlexibleSpace`, `Separator`), an enabled flag and an optional checked
state. `SetToolbarItemState` updates one item's enabled and checked state in
place.

**An item may stay (since version 20).** A `SetToolbar` may repeat the id of
an item that is on that window's current toolbar, for an item of the same
kind in the same placement. A plain button and a toggle are different kinds
here: `checked` is `None` in both items or `Some` in both. The backend then
keeps the native item it has:

* It takes the new title, icon, state and tooltip, and its new order among the
  items of its placement.
* A search field keeps its text, selection and focus, and an unfinished input
  method composition in it goes on, whatever comes and goes before or after
  it. The core does not send its text again (`SetToolbarSearchText`), and text
  that the user typed and the core has not heard of yet stays.
* A backend that lays the bar out itself (Win32's command bar) collapses the
  search field with the focus last, on every layout: the other fields collapse
  and the buttons go to the overflow first, and then the field shrinks. It
  collapses only where the buttons that are left do not fit beside it at its
  least width (96 points), and its button then has the focus.
* An id that is left out is gone, as before; `None` removes every item.
* A toolbar whose items are all repeated makes no new native item.

Every other id is new. An item that changes its kind or its placement is a new
item with a new id. The core never sends an id twice in one `SetToolbar`, one
of another window or of an earlier toolbar, or one for an item of another kind
or in another placement, and the headless reference refuses each. Today only
the Show Sidebar button, which comes and goes with a collapsed sidebar, makes
the core repeat ids; a toolbar that the app builds again has new ones
throughout. A backend that makes every item again on each `SetToolbar` loses
what the user typed.

* Clicking an enabled button item reports `ToolbarAction { window, item }`.
  A disabled item reports nothing, and a test driver's action on it does
  nothing.
* A toolbar's overflow menu is [a snapshot](#an-open-menu-is-a-snapshot):
  a choice from it reports the item the menu showed, enabled when it
  opened, whatever `SetToolbarItemState` or `SetToolbar` arrived since.
  A backend that draws the menu itself (Win32's command bar) reports
  `ToolbarOverflowShown { window, open: true }` as it opens and
  `open: false` once it has closed, after the `ToolbarAction` of the item
  chosen. Until then the core keeps the toolbar the menu showed (its
  items' handlers and the reactive state its builder made) however often
  the app replaces it, and runs a choice of an item the menu showed
  enabled. Toolbars replaced while it is open were never shown in it:
  their ids run nothing, nor does any once the menu or the window has
  closed. AppKit's overflow menu is built from the live toolbar, and it
  reports only the current toolbar's enabled items, so it sends neither.
* Editing a search item reports `ToolbarSearchChanged { window, item, text }`.
  A disabled item takes no new input, but what it took is reported, once: an
  input method's result that came before the item was disabled, or as the
  keyboard left it, is not kept back. An item that is gone reports nothing.
* With `toolbar_search_control`, the core also writes and focuses search
  items. `SetToolbarSearchText { window, item, text }` replaces the field's
  text, as the app wrote it. It comes right after `SetToolbar` for a field
  that starts with text. It is not reported back with `ToolbarSearchChanged`,
  and the insertion point goes to the end. `FocusToolbarItem { window, item }`
  gives the field keyboard focus without activating the window, revealing it
  first if it is collapsed or in the overflow. For a disabled item it does
  nothing: the focus stays where it is:
  * AppKit: the `NSSearchToolbarItem`'s field becomes first responder.
  * Win32: the edit control takes focus.
  * GTK: the entry grabs focus, opening its search bar.

  Both ignore an id that is not a search item of the current toolbar. A
  window has one focus owner: the field takes focus from the window's
  focused widget, which reports `FocusChanged { focused: false }`, and keys
  (Return included) go to the field until a widget takes focus again, when
  the field loses it as usual. The core sends `FocusToolbarItem` only after
  the `SetToolbar` that shows the field: a request made earlier waits. In one
  batch a window gets this or `Focus`, whichever was asked for last, also
  before the window opened. The core sends neither without the capability:
  the field's text is then only reported, and the app's attempt to write or
  focus it warns once.
* Placements map to the platform's regions: AppKit's navigation, principal
  and trailing areas, GTK's `AdwHeaderBar` start, title and end. Win32 has
  no native toolbar worth using: its backend draws a command bar of its own
  below the title bar, and declares the capability.

Without `toolbars`, the core composes the toolbar of a window built in Rust
from ordinary widgets (buttons, a text input for search items, spacers and
dividers) in a row above the window's content. An ops client's window has no
toolbar then: `SetToolbar` shows nothing, and a collapsed sidebar has its
Show Sidebar button in the content.

## Split views

`WidgetKind::SplitView` holds two or three panes. Its children use the
native parent `NativeParent::SplitPane { split, pane }`, one container per
pane, and their frames are relative to that pane.

* `Prop::SplitPanes(Vec<SplitPane>)` gives each pane's size, minimum,
  maximum, whether it can collapse, and whether it is collapsed. The core
  owns the sizes, which are the panes' *preferred* sizes. Each pane but
  the last is shown at its size, the last takes the rest, and dividers are
  `SPLIT_DIVIDER_THICKNESS` wide. When the split view is too short for
  every pane at its size (the window shrank), the backend shows the panes
  shrunk as flexbox shrinks them, in proportion to their sizes and never
  below their minimums, so the last pane keeps its minimum inside the
  split view. That clamp is display only: the backend does not report it,
  and the preferred sizes return when the split view grows again.
  `split_shown_sizes(panes, extent)` and `split_pane_offsets_in(panes,
  extent)` compute the shown sizes and pane origins; the core lays the
  panes' content out the same way.
* The backend draws the dividers. When the user drags one, the backend
  clamps the new size to the pane's limits and to the room the later panes
  leave (each later fixed pane at its laid-out size, the last at its
  minimum), so no pane leaves the split view; it collapses a collapsible
  pane dragged below half its minimum, and reports
  `SplitChanged(SplitChange { id, sizes, collapsed })`. It does not move
  the panes itself: the core answers with `SplitPanes` and new frames.
* A collapsed pane takes no space, and its container is hidden. Its
  widgets are hidden with it, not destroyed, and its size is kept, so
  expanding it restores the same divider position.
* `Prop::SplitAutosave(name)` names the divider state for the platform to
  persist where it does so (AppKit `autosaveName`). It may be empty.

Requires `split_views`. Without it the core lays the panes out as an
ordinary row (the same sizes, collapsing and `collapse_below`) with no
`SplitView` widget and no `SplitPane` parents. With `pointer_events` it makes
the dividers itself: over each line lies a `Surface` without paint, 7 points
wide, that takes the pointer, the focus and the keys and has an
`AccessibilityRange` on the role `Separator`. `split_dragged(panes, extent,
divider, position)` is what a drag does, here and in the headless backend.
With `SplitDividers::Fixed` a native split view gets each pane but the last with
its size as both limits, and not collapsible; `collapse_below` still collapses it,
and then the user cannot drag it out. A
split view's pane count is fixed for its widget: a rebuild with another
count mounts a new `SplitView`. The headless backend is the reference for
clamping and collapse.

## Z-order and the overlay layer

Native z-order is sibling order. A later sibling is drawn above an earlier
one, and the topmost widget under the pointer gets the pointer event. This
holds everywhere, because frames can overlap.

Each window has an overlay layer: a virtual container mounted after the
window's content and absolutely positioned over the whole window. Overlays
(popovers, toasts, in-window dialogs) are laid out against the window and
take no space in the content's layout. Each overlay is built once, in its
own scope: showing or closing another never rebuilds it. The layer exists
before the window's content is built, so an app may show an overlay from
its window builder. Their widgets are created after
the content's widgets in the same native parent, so they are drawn above
the content and hit first. Where an overlay has no widget, the pointer
reaches the content beneath it. The overlay layer needs nothing new from a
backend: only correct z-order, which the headless backend checks with
`hit_test`.

**Backdrops.** `Prop::Backdrop(true)` marks a `Surface` that lies behind
the later siblings overlapping it, such as a form section's background
behind its rows. It is never focusable and is hidden from accessibility.
AppKit and GTK need nothing for it: their z-order is sibling order, so the
earlier backdrop is already drawn below. Win32 keeps every backdrop at the
bottom of its siblings' z-order and never places another sibling below
one, because there the first sibling is topmost (for Tab and UI Automation
order); as backdrops are neither tab stops nor in the UIA tree, neither
order changes.

**Field chrome.** `Prop::FieldChrome(true)` marks a `Surface` that is a
themed text field's chrome: the box the core draws around a native editor
(its child, under `NativeParent::SurfaceContent`) for a themed
`TextInput`, `SecureInput`, `NumberInput` or search field. The chrome is
the field's frame, so the editor inside it draws no bezel, border or
background of its own (Win32: no `WS_BORDER` or client edge; AppKit: not
bezelled, no background; GTK: no frame, as `.flat`). Go by the marker,
never by the chrome's paint: a theme may leave the chrome transparent at
rest and paint only a focus border. The core sets it once, when the
chrome is built, and before the editor is created, so a backend that
decides the frame at creation (Win32) can read it from its own record
of the parent. The chrome is presentational (an unnamed group with no
behaviour or accessible action). A native editor in any other surface (a dialog panel, a
card, a group) keeps its frame.

**Borderless text.** `Prop::Borderless(true)` on a `TextInput`,
`SecureInput` or `TextArea` asks for a plain editor: no field box, with
the text on the content behind it (a note's title or body). AppKit
clears `bordered` and `bezeled` (in that order: clearing `bordered`
clears `bezeled`), draws no background and sets no focus ring, so the
caret alone shows focus; a text area's scroll view has no border and
neither it nor the text view draws a background. GTK gives an entry the
theme's `.flat` class (which keeps the focus outline) and a text area's
scrolled window no frame, its view no background. Win32 creates the
`EDIT` without `WS_BORDER`; it reads the prop from `Create`, since an
`EDIT` cannot change its border later (the core sets the prop once,
when the editor is built). Needs `borderless_text`; a backend without it
ignores the prop and the editor keeps its frame. In the themed tier the
editor carries the prop too, inside plain chrome
(`components.plain_text_field`).

A popover is a full-window overlay holding two widgets. The first is a
transparent, clickable scrim, hidden from accessibility, which dismisses
the popover when clicked; with `surface_button_roles` it carries
`ButtonRole::Cancel`, so Escape dismisses the popover wherever focus is in
it (without the capability, Escape dismisses it only while the panel has
focus). The second is a focused `SurfaceRole::Popover` surface placed on
the anchor's preferred edge. It opens on the opposite edge when that side
has less than a third of the window and the opposite side has more, or when
its content fits only there. With room on neither side it takes the larger
one. It is always inside the window (less an 8-point margin), over its
anchor if it must. While it is open it follows its anchor when the window
resizes, without rebuilding its content: it stays on the edge it opened on
while it fits there, and goes by the same rule while it does not.

## Surface roles

`Prop::SurfaceRole(Option<SurfaceRole>)` takes one of `Group`, `Sidebar`,
`Toolbar`, `Card`, `Banner` or `Popover`. A backend with `surface_roles`
paints the platform's own background, border and corner radius for the
role (AppKit `NSVisualEffectView` materials and box styles, libadwaita
style classes, Fluent layers). Without the capability, the core sends the
theme's background, border and radius for the role as ordinary Surface
props instead: `GroupBackground` for `Group`, `SidebarBackground` for
`Sidebar`, read from the surface's own theme scope.

## Icons

`Prop::Icon(Option<Icon>)` sets an image widget's content to a semantic
icon. There are about 80 names (`Add`, `Search`, `Sidebar`, `ChevronLeft`
and so on). Each backend maps the names to its platform's symbols (SF
Symbols, the Adwaita icon theme, Segoe Fluent Icons), tinted by
`ImageTint`. Without `icons`, the core draws the bundled fallback path
(`fallback_path(icon)`, from Lucide, ISC licence) as a `Shape` with a
stroke 2/24 of the icon's size wide.

## Text weight and line height

`TextStyle` has a numeric weight (`FontWeight`, 1 to 1000 as in CSS). `is_bold()`
(600 and above) keeps working for backends that only know bold.

* `Prop::FontWeight(FontWeight)` requires `font_weights`. Without it, the
  core sends `Bold(weight.is_bold())`.
* `Prop::LineHeight(Option<f32>)` is a multiple of the font's natural line
  height (`None` restores it). It requires `line_height`, and without it
  the core sends nothing.
* Measurement must use the same weight and line height that the label
  draws with.

An ops client sends `FontWeight` and `LineHeight` whatever the backend, and
its ops may run before the backend declares its capabilities. The core
lowers them as each batch's mutations leave it (and measures accordingly),
as it does a window's style and subtitle without `window_styles`, so a
backend never receives a prop it did not declare.

## Web views

`WidgetKind::WebView` shows the page at `Prop::Url`. Requires `web_view`.
Without it, the core shows the URL as a label.

* **Navigation policy.** When the page would go somewhere the app did not
  set with `Url` (a link, a form, a redirect, a script, back or forward),
  the backend holds the navigation and sends
  `NavigationRequested(NavigationRequest { id, navigation, url, kind, new_window })`.
  The core answers in the batch for that event with exactly one
  `DecideNavigation { id, navigation, allow }` or, with
  `web_navigation_downloads`, `DownloadNavigation { id, navigation }`. A request for a new window
  (`target="_blank"`, `window.open`) is denied unless the app allows it.
  If allowed, the page loads in the same web view: a web view never opens
  windows itself.
* A committed navigation reports `WebViewNavigated { id, url }`. A title
  change reports `WebViewTitleChanged { id, title }`.
  In `on_navigated` (TypeScript `onNavigate`), keep the displayed address
  separate from the app's `Url`. Writing a changed address back to `Url`
  starts an app load and resets the [download](#web-downloads) panel
  counts, grants and refusals. Each new `WebView` starts with its own
  counts and decisions. To preserve them, let approved new-window
  requests load in the current view.
* **Messages.** The backend injects `window.aluminium` into every page,
  before the page's scripts run. `window.aluminium.postMessage(string)`
  reports `WebViewMessage { id, message }`. `PostWebMessage { id, message }`
  calls `window.aluminium.onmessage(message)` if the page has set it.
  Both directions require the main frame and a trusted document. The
  HTTP(S) origin (scheme, host and effective port) of the app's latest
  `Url` stays trusted, including on return from another site. A redirect
  of that load also establishes the landing origin if both addresses use
  their default ports, the hosts match with or without a leading `www.`,
  and the scheme is unchanged or goes from HTTP to HTTPS. Both origins
  last until the next `Url`. Navigation policy alone grants no access.
  For `about:blank`, `data:`, local files and custom schemes only the
  app-loaded document counts. A page-initiated reload that loads ends that
  grant, even if the app then calls `reload()`. One the engine refuses
  changes nothing.
  The document-start script announces itself with an empty transport
  message. The backend repeats the committed document's binding in reply
  and again at load completion. The announcement grants no access.
  A bound document can send while subresources are loading and through
  `pagehide` until the next commit. Delivery to the page requires a match
  with the latest declaration, effective immediately. If a load fails or
  stops, messages for the new site can wait or be dropped with a log
  entry. They never go to a previous site still on screen.
  A message is for the `Url` in force when the app posted it: whatever it
  waited for, it is dropped once the app declares another `Url`. A `Url` on
  the same HTTP(S) origin may keep it, and so may one that differs only in
  its fragment or, for a local file, its query.
  Messages waiting for the app across a redirect to a separate sign-in
  site stay queued, in order, for the next trusted document. Messages to
  or from an already loaded untrusted page are dropped, with one log line
  per document.
  Each view can hold up to 1,024 outgoing app messages and 16 MiB of
  UTF-8 text in total across sign-in and ordinary loading, including
  pages that never finish loading. Drop the newest message if it would
  exceed either limit. Log `web message dropped (waiting queue full)`
  once until the queue is delivered or the app declares a new URL.
  `post_message` still returns `true`. Smaller messages can fit later,
  so gaps are possible. Before sending large data, wait for a "ready"
  message from the page after it loads.
  A page that hangs for good holds the messages waiting for it, without a
  report to the app, until it answers, its process ends or another page
  replaces it.
  On Windows a loaded page takes messages one at a time. If it stops
  answering, up to 65,536 messages and 64 MiB wait for it, and the newest
  is dropped with a log entry. What a page had not taken when its process
  ended waits for the page to come back, so there **delivery can repeat**:
  a message can reach the page before and after the end, twice at most.
* **Failures.** A main-frame load that fails reports
  `WebViewLoadFailed(WebViewFailure { id, url, reason, detail })`, once, and
  the page before it stays. `reason` is a `WebViewFailureReason`; `detail` is
  the engine's own words, for a log. A load that was stopped has not failed:
  one the app's policy refused, one a newer load replaced, a download.
  Neither has a page the server answered for, whatever its status.
* **The page's process.** When the process showing the page ends (a crash,
  or the system taking its memory back), the backend loads the page again
  without a word to the app, at most `Prop::MaxRestarts` times in a row.
  One rule on every backend: the count starts again only after a page has
  loaded and stayed up a minute (a restart that never loads does not
  count as one), after a new `Url`, or after a reload. After the last it leaves the view blank and reports
  `WebViewLoadFailed` with `ProcessEnded`. An engine that cannot start at all
  is `EngineUnavailable`.
* `ReloadWebView { id }` loads again what the view is for: the page shown,
  or, after a failure (an address that is no URL included), the address
  that failed.
* A new `Url` replaces a load that has not committed, also when it only
  changes the fragment of the page shown: that page stays, and is sent the
  messages that wait.
* A `javascript:` address is no page. macOS and iOS refuse it as they do an
  address that is no URL: a log line (`not a URL`) and `WebViewLoadFailed`
  with `Other`. GTK and Win32 do not check, and hand it to their engine as
  it is.
* **Not the app's policy.** A reload and an automatic restart are the
  app's and the toolkit's own loads, as a `Url` is: they are never sent as
  `NavigationRequested`, whatever the app's `on_navigation` would answer.
* **macOS** presents file inputs and script dialogs as window sheets.
  The sheet and the file panel identify the requesting frame's origin,
  whole, on up to six lines, which begin at a dot or colon where they can.
  A host that takes more loses whole labels at its beginning, with "…" in
  their place, but never its last three; an IP address stays whole.
  What always stays takes as many lines as it needs. A web view in a
  child window can use a tracked parent. Without a tracked window or
  parent the request is cancelled. File inputs can request several files
  or a directory. WebKit does not expose `accept` to the panel, so apps
  must check the types of selected files themselves.
  Tall messages scroll within the sheet. The sheet shows at most 2,048
  characters each of the message and prompt default and reports how many
  more were omitted. A shortened default is read-only.
  Accepting an unchanged default returns the full original value. An edited
  answer uses the single-line text as displayed, with literal ⏎ characters
  for line breaks, spaces for other controls and bidi controls omitted.
  The message also omits bidi controls. Of the combining marks on one
  character, message and default show at most four, those that are part of
  the character included: a taller pile would cover the line above it.
  From the third script dialog the user can silence further dialogs.
  The view also mutes them automatically after three script dialogs that
  page navigations cancel within three seconds of presentation. Both counts
  and the mute cross sites until the app's own `Url` or `reload()` commits.
  A change of fragment alone has no document commit and does not reset
  them. Every document commit and closing the view cancel open requests.
  So does the app's own `Url` or `reload()`, at once: WebKit begins the load
  in the page's process, where an open dialog would hold it up until the
  user answers. While that load is on its way the page's script dialogs are
  cancelled unseen. This removes that one delay and no others: a page whose
  script never ends can still hold up a load of its own site. A page's own
  navigation cancels its requests only when it commits.
  Web Inspector requires macOS 13.3 or later, the `web-inspector` feature
  of `aluminium-macos` (off by default) and debug assertions.
* **GTK** shows WebKit's error page after a failure, for which nothing is
  reported; a TLS failure is `Certificate`. WebKitGTK says why the web
  process ended (`detail`).
* **iOS** reports a docked on-screen keyboard as a shorter window
  (`WindowResized`), but not while the focus is in a page: WebKit moves its
  page for the keyboard itself, and doing both would move it twice. A page
  with the focus gets every hardware key but the window's Command
  shortcuts; keys it leaves unhandled do not come back to the window.
  Script dialogs come over the view's window, under macOS's rules above,
  except that the offer to silence them is a button, which also cancels the
  dialog, and the origin has up to four lines. At most 40 of the page's lines
  are shown, and a last one says how many characters are not. An `alert` and a
  `confirm` are UIKit's; in a window less than 600 points high their text is of
  the default size at most. A `prompt` is a view of the backend's own that looks
  the same. It lies over all of its window, which gets no touch, key or
  accessibility focus until the user has answered; then the focus goes back to
  where it was, or to the control the app has given it to meanwhile, once
  nothing covers the window. As with an `alert`, the app hears nothing of the
  focus the `prompt` takes and gives back. In a window behind, it takes the
  focus, and gives it back, only when that window becomes the key one, so the
  keyboard stays with what the user types in, and so does the focus for the app.
  Nothing typed or pressed counts, and nothing gets into
  the field, until the `prompt` has been on screen for half a second and the
  keys have been quiet for as long. That begins again when its window becomes
  the key one, when the app comes back to the front, and when something
  presented over the `prompt`, which has the keyboard meanwhile, goes. Someone
  who pauses for longer than that and types on without looking still types into
  the `prompt`. The field changes, checks and suggests nothing. The dialog uses
  what the keyboard leaves of the window, also a floating one. Where that is too
  little, the text gets smaller, down to the default size, and the message is
  cut, which then scrolls, but has a line at least. Next the origin loses labels
  as above, and then lines from its beginning, so its end is always in sight,
  though three very long labels or an address may not all be. Last, the field
  and the buttons scroll with the message. Dialogs are cancelled as well when
  the scene disconnects, and an `alert` or a `confirm` when UIKit takes it down
  with whatever it was presented over. File inputs are left to
  WebKit's own menu and pickers. The menu can offer the camera, so any app
  whose pages can have a file input needs `NSCameraUsageDescription` in its
  `Info.plist`; iOS ends an app that opens the camera without it. Hiding a
  web view takes the focus away from its page. Web Inspector
  requires iOS 16.4 or later, the `web-inspector` feature of
  `aluminium-mobile` (off by default) and debug assertions.
* **Keys.** While a page has the focus, a key that edits is the page's:
  what a text area consumes in step 2 of
  [keyboard dispatch](#keyboard-dispatch), and Space and Return, plain or with
  Shift. Any other key is the app's if steps 3 and 4 find an enabled button or
  menu item for it, in reach of a modal surface if one is shown, and the page
  hears nothing of its press. What nobody in the window uses is the page's.
  The page is not asked whether it has a use for a key that the app has.
  WebView2 documents no way to hear of that
  ([`AcceleratorKeyPressed`](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2controller#add_acceleratorkeypressed)).
  WebKitGTK sends a key again that the page left unused (measured with
  2.52.6), which this rule does not need.
  * Where the window has a menu bar of its own (Windows), F10 and Alt with the
    first letter of a title are the bar's. While a modal surface is shown, and
    without a bar, they are the page's.
  * **F6** always leads out of a page. It is not the page's on any desktop
    backend, whatever the page would do with it. An enabled button or menu item
    of the app with that shortcut has it first. On Windows it goes to the
    toolbar next, if something there can have the focus. Everywhere else, also
    while a modal surface is shown, F6 goes to the stop that Tab goes to from
    the web view, and Shift+F6 to the one before it. Only if nothing else in
    reach can have the focus does the page get the key. Many Mac keyboards
    send F6 only together with Fn. In other widgets F6 is
    no key of the backend's, except to and from the toolbar on Windows.
  * On Win32 the browser waits for the answer, so the command runs in a turn
    after it. It does nothing if it, the window or the web view is gone or
    cannot be used by then. Keys that are held repeat as in a text input. Alt
    alone stays the page's: a mouse press in the page meanwhile, which makes
    it no menu key, is not heard of.
  * macOS differs, as WebKit gives back what a page leaves unused. Only F6 and
    Command shortcuts that do not edit come before the page there. The page
    gets all else first, Escape, Return and Control shortcuts too, and if it
    does not cancel the key or use it in a field, steps 3 and 4 follow.
  * The rules so far are `WebKeys::AppFirst`. With `Prop::WebKeys` as
    `PageFirst` the page has every key before the app, but for F6, which leaves
    it by the rule above; an app's shortcut with F6 still comes first. What a
    page leaves unused goes on to steps 3 and 4, once, where the engine gives it
    back: on macOS, and on GTK, where the same event comes again. It is nobody's
    if the page has lost the focus by then, or a modal surface has come or gone.
    WebView2 gives back none of the app's keys, so on Windows its shortcuts,
    button roles and the letters of the menu bar do nothing while such a page has
    the focus. F10 alone reaches the menu bar of a Win32 window if the page leaves
    it unused, as the browser's own window passes it on; in a WinUI window it
    does not.
    The system's own keys are not the app's and not meant here.
  * Alt+F4 is never the page's on Windows, whoever has its keys first: the window
    is asked to close, once, also if the page cancels every key. Only an enabled
    command of the app's with that shortcut has it first, and not under
    `PageFirst`.
* Failures, `MaxRestarts` and `ReloadWebView` require `web_view_failures`.
  Without it the core sends neither, and `WebViewHandle::reload` returns
  `false`.
* The accessibility role is `WebArea`. The page's own accessibility tree
  belongs to the engine.

### Web downloads

With `web_downloads` the backend handles links marked for download (including
blob and data URLs), attachments and responses the engine cannot display.
Check the download flag before bypassing policy for subframes. Respect the
engine's sandbox restrictions. Decide in the same turn on WebKit, since a
page may revoke its blob URL immediately. A plain blob or data URL still
navigates normally. An app can also return `NavigationAnswer::Download`
from `on_navigation`. Without `web_navigation_downloads` this denies the
navigation. A download leaves the page in place and causes no load failure.
Before macOS 27, if a page starts several downloads in one turn of the event
loop, WebKit begins only the last one (measured on macOS 15 and 26).

Any frame may ask. No path or result goes back to the page. Set `trusted`
only for a main frame entitled to exchange messages with the app, and
only if the final response after redirects comes from that same origin.
Check the initiating frame against the current declaration both at the
start and when requesting the destination. A blob or data URL created
by that trusted main frame keeps its trust. A `file:` response is never
trusted.
Use the final network response origin when naming the source of a file.
Never substitute the embedding page for an unknown child frame.

A trusted page can link to another site's files. Check `trusted` before
saving automatically and restrict automatic writes to the expected exports.
For example, to save the app's own PDF reports to a dedicated directory,

```rust
WebView::new(url).on_download(move |request| {
    if request.trusted() && request.mime() == "application/pdf"
        && request.name().ends_with(".pdf")
    {
        let path = folder.join(request.name());
        request.save_to(path);
    } else {
        request.ask();
    }
})
```

* Once the response is known, send `WebDownloadRequested` with the widget
  id, a download number unique within the view, URL, suggested name, MIME
  type, optional size and origin, trust and optional user gesture. Unknown
  trust is false. The core gives the app a separate number, cleans the
  name to one component of at most 200 UTF-8 bytes and limits the URL to
  2048 characters (only the header for data URLs) and the MIME type to
  255 characters.
* Keep the destination decision until `AnswerWebDownload` arrives, possibly
  in a later batch. Without a handler the core asks the user. A Rust handler
  can hold its request, call `ask`, `ask_as`, `save_to`, `save_over` or
  `refuse`. Dropping an unanswered request refuses. Each answer returns a
  `Download` with `cancel` and `on_change`. An end already received while
  waiting is delivered synchronously when the listener is set.
* If a transfer fails while the destination question is open, hold the
  failure until the question is answered. A backend that withdraws the
  question instead must count that withdrawal as a refusal of the
  request for more files.
* The core queues save sheets with the window's other file dialogs, with
  the extension visible and a source message for untrusted requests.
  `FileDialogOptions.message` is optional. Withdraw a queued or visible
  sheet when `file_dialog_pending` or `window_alert_pending` becomes false.
  Without file dialogs the core can request `Export` if supported, otherwise
  it refuses. Ask before the fourth panel per origin or seventh across
  origins in 60 seconds by default. The total threshold is twice the
  origin threshold. Trusted main-frame exports have their own counts
  and decisions. Allow lasts one interval for that origin. Refusing
  an untrusted source silences all untrusted sources in the view.
  An app load or reload resets the counts, grants and refusals.
* Limit live transfers to eight per view and 32 app-wide by default,
  reserving a quarter of each limit (rounded down) for the trusted
  main frame. Count transfers waiting for response headers too. On WebKit,
  reserve a slot before answering either an action or response policy
  with `Download`. Refuse excess downloads with `Cancel` at that point.
  Only an action from the trusted main frame for a local export or a
  same-origin URL can use the reserved capacity. A navigation response
  identifies the target frame only, so it uses ordinary capacity even
  when the initiator later proves trusted. For example, setting
  `location.href` to a URL that returns an attachment uses an ordinary
  slot. To use reserved capacity for an export, link to a same-origin
  URL or a blob URL with the `download` attribute, or return
  `NavigationAnswer::Download` from `on_navigation` for a same-origin URL.
  WebKit may already have sent the request before identifying a download
  by its response.
  Before macOS 27 a new download click from the main frame targeting itself
  replaces the previous unconverted click's reservation: of a turn's clicks
  WebKit starts only the last, and refusing that one would lose them all.
  Check the new click against its own limits. Keep separate reservations for
  subframes, new windows and responses.
  macOS 14 is not measured. If WebKit starts only the last click there too,
  that one gets its slot, as on 15 and 26. If it starts each click, those
  that find no free slot when they start are cancelled then, not refused
  before. In either case downloads start, and no more than the limit run.
  Exchange each reservation for its transfer when it starts. Release
  abandoned reservations after a short grace period and on page changes,
  process exit or shutdown. Check capacity again for a late conversion
  and refuse it after quit. An app load or reload also cancels transfers
  still waiting for headers. If the backend allowed a click before the
  app load but WebKit has yet to convert it to a download, the transfer
  can still start afterward if a slot is available. Configure limits and
  prompts with `DownloadLimits` and `DownloadStrings`.
* Report every download that a page asked for and that never starts with
  `WebDownloadsMissed`: reason `Limit` for what the backend refuses because
  `can_begin_download` says no, also when WebKit converts it, and `Dropped` for
  what it allowed and the engine has not started within the grace period above
  (2 s, and one more turn). A page change ends the reservation, not this wait,
  since the transfer can still start. One that starts later than the grace
  period is a download like any other, although it was reported. Collect them: one report for each reason
  at most every 100 ms, with the count and the last one's URL, origin and
  trust. Send nothing more once the view is destroyed or the app quits: the
  app has ended these downloads itself, and nobody is left to hear of it.
  If the app does not listen, the core writes a line with the count, reason
  and origin, and not the URL, which may hold a token.
* For `Save`, stage in a private replacement directory on the destination
  volume. On macOS verify quarantine before installing, adding it if
  necessary and failing if that fails. Move only the completed file.
  Without overwrite, an existing name, even a dangling link or a racing
  file, means `Exists`. With overwrite, replace a link itself. Remove the
  temporary directory on every end, before reporting it. The engine may be
  another process that is still making the file, which keeps the directory:
  try again until it is gone. On panel acceptance, use
  `symlink_metadata` and call `confirm_download_replacement` only if the
  chosen path exists at that instant. A later file must survive. On volumes
  without exclusive rename, a crash between reserving the new name and
  installing the file can leave an empty file at that name.
* On macOS check available space on the staging volume before writing.
  Include space macOS can reclaim for important usage. If that figure
  is unknown or zero, fall back to the 64-bit block counts from `statfs`.
  Leave a 4 MiB margin. On local volumes check again every 100 ms
  during the transfer, even without a length. Once the engine reports
  success, install the finished file regardless of the margin.
  These checks are best effort.
  Concurrent or fast writes can fill the disk between checks. On network
  volumes or when capacity is unavailable, an unknown-length transfer
  can run until a write fails.
* Report `WebDownloadChanged` for the same widget and number. The core
  forwards `Running { received, total }` at most every 100 ms. Send one
  `Finished { path }`, `Failed { reason, detail }` or `Cancelled`, even if
  refusal or `CancelWebDownload` produces no engine callback. After the
  request a page change or renderer exit leaves the transfer alive.
  On macOS, if the renderer exits mid-transfer during a page-initiated
  navigation, the view restores the last page shown.
  A lost network process interrupts it. Destroying the view, closing
  its window or quitting cancels all outstanding work silently, without
  waiting.

macOS implements this on WebKit from 11.3. Until the other hosts implement
it, GTK refuses downloads and logs, Windows keeps WebView2's UI and iOS
has no export flow. An installed handler on an unsupported backend warns
once.

## Log views

`WidgetKind::LogView` is a read-only, scrolling, monospaced text view for
output that only grows. Requires `log_view`. Without it, the core uses a
scroll view holding a label.

* `AppendText { id, text }` appends text. Text already shown never crosses
  the protocol again.
* `Prop::MaxLines(n)` keeps only the last `n` lines after each append
  (`0`: no limit). The view must stay responsive at 10,000 lines.
* `Prop::FollowTail(true)` scrolls to the end after an append, unless the
  user has scrolled up. Scrolling back to the end resumes following.
  Following moves the view down only: it keeps the user's horizontal
  scroll position. `AppendText` can arrive before the widget's first
  `SetFrame`; a log not laid out yet counts as at its end.
* `Prop::Wrap(true)` (the core's default) wraps long lines at the view's
  width, with no horizontal scrolling. `Prop::Wrap(false)` keeps each
  line on one line: the view is as wide as its longest line and scrolls
  sideways, with a horizontal scroller (AppKit: a text container that
  does not track the view's width; Win32: an `EDIT` without word wrap,
  `ES_AUTOHSCROLL` and `WS_HSCROLL`; GTK: `GTK_WRAP_NONE` in a scrolled
  window with an automatic horizontal policy). The core sends it with
  `Create`, and a later change applies too (AppKit and GTK rewrap the
  same view; Win32 cannot change an `EDIT`'s wrapping once it exists, so
  it puts a new one in its place, keeping the text, the selection and the
  line and character the reader was at; WinUI draws the lines itself and
  lays them out again, with the text at the top of the view kept there).
* `Prop::Text(text)` replaces everything the log shows (an empty text
  clears it: `LogHandle::clear`, `LogSender::clear`).
* The accessibility role is `Log`.

**Appending from other threads.** A `LogSender` (`LogHandle::sender`) is
the `Send + Sync + Clone` way to append from a worker thread. A backend
sees ordinary `AppendText`s (and `SetProp` of `Text("")` for a clear);
nothing changes below the seam, but the waker must work (see
[Threading](#threading)).

* *Order.* A log's senders share one queue. Text from one sender arrives
  in the order it was sent; text from different senders interleaves in the
  order the appends were made, and `append_many` lands its lines together.
  `LogHandle::append` on the UI thread goes out at once, ahead of queued
  sender text.
* *Batching.* The first append into an idle queue posts one drain through
  the core's `UiHandle`, so many sends before a drain cause one wake and
  one `AppendText`. A log takes at most 256 KiB at a time, split after a
  line where there is one. The rest of a backlog follows at one batch per
  frame on a timer (`StartTimer`, one per log, stopped when the backlog is
  gone or the widget is), so input and redraw run in between; text sent
  meanwhile joins the end. Without `timers` it is all applied at once.
* *The cap* applies to the queue too. When it drops queued text, what is
  left starts a new line, and never continues the log's unfinished one.
* *Lifetime.* The mounted widget owns the receiving end. Before the first
  mount, sent text is held for it in at most 1 MiB of memory; past that
  the oldest goes, down to the newest 512 KiB. Once
  the widget is destroyed, queued text is dropped and later text ignored,
  even if the app keeps the `LogHandle`; nothing is replayed. Mounting the
  same handle in a new view makes its existing senders deliver again, from
  that point on. A core that ends with a drain queued, or refuses one,
  counts as the widget's destruction. (`LogHandle::append` is different:
  text it appends with no view mounted is kept for the next one.)
* *`is_alive()`* says whether text sent now has somewhere to go: true
  before the first mount and while mounted in a running app, false after
  the view is destroyed, true again once remounted.

## Status items, activation policy and Reopen

* `SetStatusItem { id, item }` shows, updates or removes (`None`) an item
  in the menu bar (macOS) or the system tray (Windows, and Linux through
  StatusNotifierItem). A `NativeStatusItem` has a title, a tooltip, an
  optional `Icon` and an optional `NativeMenu`. An item with a menu opens
  it on click and reports choices as `MenuAction`. An item without a menu
  reports `StatusItemClicked { id, button }`. Requires `status_items`.
* **A status menu that changes while it is open** is
  [a snapshot](#an-open-menu-is-a-snapshot), like any other. Every rebuild
  sends a whole new `NativeMenu`, whose items have new ids:
  * A backend reports the menu it puts on screen with
    `StatusMenuShown { id, item }`, where `item` is any item of that menu.
    The core keeps that menu's items until another menu of the status item
    is reported, however many rebuilds arrive meanwhile. Send any choice
    made in the menu before a later menu's report.
  * The core also keeps the items of the last 32 other menus, for a click
    on its way from a tray host in another process. `MenuAction` with an id
    from a kept menu runs that menu's handler; older ids are ignored.
  * A choice made in the menu of a status item that was removed meanwhile
    does nothing.
* `SetActivationPolicy { policy }` is sent in `init`'s batch when the
  policy is not `Regular`. `Accessory`: no Dock icon and no taskbar
  presence; its windows still open and take focus. `Prohibited`: the same,
  for an app that is never activated (see
  [Window focus and activation](#window-focus-and-activation)); macOS keeps
  the windows of such an app off screen. Requires `activation_policy`,
  which GTK does not have.
* `Reopen { has_visible_windows }` reports a click on the Dock icon, or the
  app being launched again while it runs (AppKit
  `applicationShouldHandleReopen:hasVisibleWindows:`). Requires `reopen`.

## Status item popovers

A `Popover` shown from a status item's click handler, which has no window,
is the item's popover: a window of its own. The core sends `CreateWindow`
with `placement: WindowPlacement::StatusItem { id }`, the popover's size
(`Popover::size`, 320 by 240 by default), no resize, minimise or zoom, the
item's tooltip (else its title) as the title, `activation: Always`, and
`closable` only when a click outside dismisses it (`Dismissal::OutsideOrEscape`,
the default). The core fills the window with the content, in a
`SurfaceRole::Popover` surface when the backend has `status_item_popover`.
The placement needs `status_items`, not `window_placement`: GTK, which
places no other window, places this one.

Every backend, with or without `status_item_popover`:

* **Where.** Below the item in a menu bar or a tray at the top of the
  display, above it in a taskbar or panel at the bottom, its leading edge at
  the item's, kept inside the work area. Where the item cannot be found (it
  is hidden, never placed for want of room, or the platform does not say),
  `Centered`.
* **Losing key.** When the window stops being the key (active) window, the
  backend sends `WindowCloseRequested` once the current work is done, even
  though the window may not be closable. The core closes it if the
  popover's dismissal takes a click outside, and otherwise refuses, as for
  any window that is not closable. Escape is the core's, through the
  surfaces' Cancel role or the panel's key handler, as for an in-window
  popover; `Dismissal::Explicit` leaves only the app to close it.
* **The item moves or goes away while it is open** (a display change, the
  item removed, the menu bar hidden in full screen): the window stays where
  it opened, open and dismissed as before. It is placed once.
* **Quitting.** Closing it is not the app's last window closing, and it
  does not keep the app running: the core counts it out of
  `quit_on_last_window_closed`.

With `status_item_popover` (AppKit):

* **The panel.** Borderless, a clear background and the window's shadow,
  at the pop-up menu level, joining the active space and full-screen
  spaces, out of the Window menu and the Cmd-` cycle. It can become key but
  not main.
* **The keyboard.** Showing it activates the app. The app that was
  frontmost before is remembered and activated again when the panel closes
  while it still has key (Escape, the app closing it), as a menu-bar
  popover gives the keyboard back. A panel closed because it lost key
  leaves the keyboard where the user put it.
* **Accessibility.** The panel is a dialog (`AXDialog`) named with its
  title, and the item's button lists it in `AXLinkedUIElements`, so
  VoiceOver reaches it from the item; the link goes when the panel closes.

Without it:

* **GTK** opens a small ordinary window (a close button when `closable`).
  On X11 the tray host says where the user clicked (`Activate`'s `x, y`):
  the window's top-left corner goes there, its bottom-left for a click in
  the lower half of the monitor, kept inside the work area; a host that
  gives 0, 0 leaves it centred in the work area. On Wayland a client cannot
  place a window: it is `Centered`, which is where the compositor puts it.
  Losing key is the window's `is-active` going false.
* **Win32** opens a small ordinary window at the icon's rectangle
  (`Shell_NotifyIconGetRect`): above the icon when it is in the monitor's
  lower half, below it otherwise, its left edge at the icon's, kept inside
  the monitor's work area (a taskbar at the left or right puts it beside
  the taskbar). An icon the shell gives no rectangle for (hidden in the
  overflow flyout of an older shell, or no notification area) leaves it
  `Centered` on the primary display. Losing key is `WM_ACTIVATE` with
  `WA_INACTIVE`; the close request is posted, and goes if the window is
  not active again by then.

## Window focus and activation

`FocusWindow { window }`, from `WindowHandle::focus()`, brings a window to
the front, restored if it is minimised, makes it the key window and
activates the app. Apply it after the batch, once the windows the batch
created are shown, and before its `Focus` requests; ignore an unknown
window. Requires `window_focus`: without it the core sends nothing and
warns once.

Opening a window activates the app according to its policy:

* `Regular`: the windows opened as part of the launch (the app's initial
  windows and those opened from `on_start`) activate it. A window opened
  later does not: it may come from background work, and opens in front of
  the app's other windows without taking the foreground from another app.
  An app that wants to come forward calls `focus()`.
* `Accessory`: showing a window activates the app, once per batch. The app
  is usually not the active one then: its user clicked in the menu bar or
  the tray.
* `Prohibited`: nothing activates the app, neither a window nor
  `FocusWindow`, which only orders the window above the app's others.

A `FocusWindow` applies after every window of its batch is shown: with A and
B opened together and A focused, A ends up the key window.

`CreateWindow`'s `activation`, from `Window::activation(…)`, overrides the
rule for one window. Requires `window_activation`: without it the core sends
`Auto` for every window.

* `Auto`, the default, is the rule above.
* `Always`: opening the window activates the app, as `FocusWindow` would.
* `Never`: opening it does not activate the app, at launch or in an
  `Accessory` app either. It still opens in front and focused when the app
  is the active one already.

Nothing overrides `Prohibited`. A backend without `activation_policy` (GTK)
never hears of it, so the core keeps the promise there: it sends `Never` for
every window, and no `FocusWindow`. When one batch opens several windows, one
that activates the app is enough.

What the platforms allow:

* AppKit activates with `activateIgnoringOtherApps:`. The cooperative
  `activate` of macOS 14 is declined while another app is active and has
  not yielded, which is the case of a click on a status item.
* Win32 shows a window with `SW_SHOW` whenever it opens, in a `Regular` app
  too: the system's foreground rules already keep an app the user is not
  working in from taking the foreground, so the backend adds no rule of its
  own. For `FocusWindow`, and for an `Accessory` app's windows, it calls
  `SetForegroundWindow`. Windows grants it to an app the user is
  interacting with (a click on its tray icon, or in one of its windows) and
  otherwise flashes the window's taskbar button. While an alert has the
  window disabled, the alert comes to the front instead. `Always` calls it
  too; `Never` shows the window with `SW_SHOWNA` while the app is not in
  the foreground.
* GTK presents the window, on X11 dated with the server's current time: GTK
  would date it with the last input it saw, and a choice from the status
  menu, which comes over D-Bus, is not one. The desktop may decline to
  raise the window and mark it as wanting attention instead. There is no
  activation policy to apply. On X11, `Always` asks for the focus in the
  same way, and `Never`, in an app that is not the active one, opens the
  window with a user time of 0, which tells the window manager not to focus
  it. On Wayland the compositor decides alone: `window_activation` is off.

## Window frames

`CreateWindow`'s `autosave`, from `Window::autosave(name)`, names the saved
frame (size and position) of the window. Requires `window_frame_autosave`.

* With a name, restore the frame saved under it when the window is created,
  in place of `width` and `height`, and save the frame when the user moves
  or resizes the window. A restored frame is never smaller than the
  window's minimum content size. Two open windows should not share a name:
  the second one is neither restored nor saved.
* With an empty name, the default, neither save nor restore anything: the
  window opens at its requested size. Never derive a name from a
  `WindowId`: ids follow the order windows open in, so one window would
  open with the frame of another.
* AppKit saves with `setFrameAutosaveName:` in the app's user defaults, when
  it runs the app for real (a test driver must ask for it). Win32 and GTK
  persist no frames, named or not, and leave the capability off.

## Quit requests

`QuitRequested` reports a platform request to quit: the Quit command,
logout, restart or shutdown. Requires `quit_requests`. The core asks every
open window to close in ascending id order, as `WindowCloseRequested`
would, and stops at the first refusal. If no window refuses, the batch ends
with `Quit`, even for an app that keeps running without windows. A batch
without `Quit` means the app refused. This is the batched form of the
[Termination](#termination) sequence: a backend sends either
`QuitRequested` or the per-window sequence, never both.

`request_quit()` and `UiHandle::request_quit()` let the app start the same
sequence itself.

The builder layer's windows answer at once. Then each open window of the
ops client gets `CloseRequested`, as for a user's close, and the quit
waits for its answers: it happens in the batch where the last of them
closes (`Op::CloseWindow`), and is refused if one is still open once the
client's answers to those events have run (the next drain of posted work:
a client answers from its app-event sink, or before the next event).

## Clipboard and URLs

* `SetClipboardText { text }` replaces the system clipboard's contents.
  Requires `clipboard_write`.
* `OpenUrl { url }` opens a URL in the default browser, or in the app
  registered for its scheme. Requires `open_url`.
* Neither reports anything back. `set_clipboard_text` and `open_url`
  return `false` when the backend lacks the capability.

## Scroll to visible

`ScrollToVisible { id }` scrolls every scroll view that contains `id` by the
least distance that brings the widget's frame into view, after the whole
batch is applied. It does nothing if the widget is already in view or in
no scroll view. It needs no capability; `FocusHandle::scroll_to_visible()`
sends it.

## Accessibility states

* `Prop::AccessibilitySelected(bool)` marks a widget as selected: a list
  row or a tab (AppKit `accessibilitySelected`, UIA `SelectionItem`, AT-SPI
  `SELECTED`).
* `Prop::AccessibilityRequired(bool)` marks a form field as required
  (AppKit `accessibilityRequired`, UIA `IsRequiredForForm`, AT-SPI
  `REQUIRED`).
* Both appear in `a11y_tree` dumps as ` selected` and ` required`.
* A `Tooltip` is the accessibility help when no `AccessibilityHelp` is set.
  AppKit and GTK do this themselves; Win32 sets UIA `HelpText` from it. An
  explicit `AccessibilityHelp` wins.
* Polish tags (`.polish_tag(...)`) are core-only metadata and never reach a
  backend (see `inspect.rs`).

## Accessibility actions

`Prop::AccessibilityActions(AccessibilityActions)` on a `Surface` says what
assistive technology may do with it as with a row of a native table: `PRESS`,
`SELECT` (it alone) and `EXTEND` (add it to a selection, and take it away).
The rows of a drawn list have it by themselves, and an app's own surface with
`Surface::a11y_actions`. When a client asks, the backend sends
`Event::AccessibilityAction { id, action }` and changes nothing itself: what is
selected is the app's next `AccessibilitySelected`. It needs the
`accessibility_actions` capability; without it the core sends no such prop.

* **What is offered is what the prop says now.** It changes with the list: no
  `on_activate`, no press; no selection, no select. A disabled row has none.
  Bits and actions a peer does not know are ignored, and never read as a press.
* **A press runs as a click does**, the focus included, since it may open
  something. As a click has a press and a release, it has two turns: the first
  asks for the focus; the row is selected and activated in a later one, once
  what lost the focus has told what it had not told yet (a field commits its
  value) and the app has answered that. Then all is asked again, and a dialog
  that came in between ends the press, gone again or not. What is asked for
  in that window meanwhile comes after it, if the surface could do it as it was
  asked for; another window does not wait. With the focus in the list already there is one
  turn. The core does this for its drawn lists; the backend sends the event at
  once. Where the surface is clickable too, an offered press is the action
  and not `Clicked`; where it is not offered, a press is `Clicked` as before.
* **Selecting leaves the keyboard focus where it is**, as the native table of
  each system does. In UI Automation, `SetFocus` is a call of its own, which
  the client's side makes before each action unless its `AutoSetFocus` is off.
  A row of a list that is given the focus so hands it to the list.
* **While the pointer holds a press in the window, a press does nothing:** the
  first input has it, as with two pointers. The core knows of the presses that
  are reported to it. Selecting still works.
* **Refused, with no event:** a disabled surface, one that does not show, and
  one behind a dialog or a blocking alert.
* **A late action** is checked by the core again: what the surface offers no
  more, or what does not show any more, does nothing. A row's widget id is never
  used for another row, and the list's handler is told the key of the row that
  was asked.
* **A backend that does not send it at once** (Win32 posts it to the surface's
  window) keeps what it accepted, for which widget, and when: the action or the
  plain click. A press withdrawn meanwhile is nothing, never a click; another
  widget with the same window gets nothing; and a dialog that came since ends
  it, gone again or not. What is offered is always sent, whatever the surface
  shows: an earlier request may be on its way still.
* **It is interaction:** an unnamed group that offers something is not
  presentational, and stays in the accessibility tree.
* **AppKit:** `accessibilityPerformPress`, and `AXSelected`, which can be set
  while a selection is offered. The attribute is of that row alone: with
  `EXTEND` setting it adds the row and clearing it takes the row away; without,
  setting it selects and clearing it does nothing. So a client cannot select
  one alone in a list of several in one step.
* **Win32:** `Invoke` and `SelectionItem`. `AddToSelection` and
  `RemoveFromSelection` without `EXTEND` are `UIA_E_INVALIDOPERATION`, unless
  the row is so already, and so is `Invoke` where there is nothing to press any
  more; what is refused is `UIA_E_ELEMENTNOTENABLED`, at the call. Whatever a
  client kept is of the widget it was made for, and is asked again at each use:
  with the widget gone, though another has its window, or with a role this does
  not serve, it is `UIA_E_ELEMENTNOTAVAILABLE`. A
  changed `AccessibilitySelected` raises the `SelectionItem` events. This holds
  for the roles `Group`, `Button` and `ListItem`, and none; another role keeps
  its control's own patterns, and its press is the MSAA default action. A row
  that offers nothing keeps the system's proxy, which has `SelectionItem` for
  every list item: it tells whether the row is selected, and selects nothing.
* **GTK:** the actions `surface.press`, `surface.select`,
  `surface.add-to-selection` and `surface.remove-from-selection` of AT-SPI's
  Action interface, enabled while offered. GTK lets no widget of ours have the
  Selection interface.
* **WinUI (preview):** as Win32, by the peer of the surface's panel. The press of
  a role that has a control's own patterns (a check box) is that pattern's.
* **UIKit:** no surface is an accessibility element there yet.

### Rows of a native table

A native `Table` widget (a `Table`, or a `List` of visible rows) takes the same
prop, and of it only `PRESS`: its rows may be pressed, since the list activates
them. (`Prop::TableActivates` is another thing: whether Return would activate
a row now.) Selecting is the native table's own, and not in the prop. When a
client presses a row, the backend sends `Event::RowPressed { id, revision, row }`
once and changes nothing itself.

* **What the core does** is what it does for a drawn row: the focus to the
  table first, if it has it not, and in a later turn that row is selected
  alone and activated. A table that selects nothing activates it. What is
  said above on dialogs, on a press the pointer holds and on late actions
  holds here too. The row is found by its id, or as it stood at `revision`.
* **Offered** while the prop has `PRESS`, and the table and the row are enabled.
  Otherwise no client may be told of a press.
* **A control in a cell keeps its own press**: pressing it is not a press of
  the row.
* **AppKit: the press is on the texts of the cells, not on the row.** `AXRow`
  and `AXCell` are AppKit's own stand-ins: the row passes no press on, and the
  cell answers each one with an error (-25205), also one that was done, after
  which a client may press again. So the title and the detail of a text cell,
  which are static texts, have `AXPress`, and each activates the row once. A row
  whose cells are all built views has no press on macOS: its controls have
  theirs. Selecting is `AXSelected` of the `AXRow`, as AppKit gives it.
* **Win32:** `Invoke` on the row's `DataItem` or `ListItem`. It is posted to the
  table's window, and asked again there by the row's id.
* **GTK:** the action `row.press` on GTK's row widget, in a list and in a column
  view. GTK uses those widgets again for other rows, so the row is looked up
  when the action comes.

## Announcements

`Capabilities::announcements`. `Mutation::Announce { window, message,
priority }` asks assistive technology to read `message` out without moving
focus or activating anything. `window`, when set, is open when the core
sends it; a backend for which it is gone or hidden by then must not fail.
Nothing is reported back, and with no screen reader running it does
nothing. The core sends it for `announce(..)` (`Polite`),
`announce_with(.., priority)` and `Op::Announce`: a toast or a finished
task a screen reader would not otherwise notice. Without the capability the
core sends nothing; the headless reference records each message in
`AppChrome::announcements`, and the assertive ones in
`AppChrome::assertive_announcements` too.

| | `Polite`, the default: after what is being read | `Assertive`: before what waits | Posted for |
|---|---|---|---|
| AppKit: `NSAccessibilityAnnouncementRequestedNotification` | `NSAccessibilityPriorityMedium` | `NSAccessibilityPriorityHigh` | the application element, as `NSAccessibilityConstants.h` asks, whatever the window |
| Win32: `UiaRaiseNotificationEvent` | `NotificationProcessing_All` | `NotificationProcessing_ImportantAll` | the window's provider, or its focused cell grid's |
| GTK 4.14: `gtk_accessible_announce` | medium | high | the window |

UIKit (`aluminium-mobile`) does not have it yet and does not declare it.

**One message is announced once.** A view that shows such a message has
`AccessibilityRole::Status`, and the app also calls `announce`. The role
only says what the view is: a backend sends one announcement for each
`Announce`, and no live region event when a status changes. That is what
Aluminium sends; what is spoken, and when, is up to the screen reader.

| | `Status` is | Never sent for its changes |
|---|---|---|
| AppKit | a group with the subrole `AXApplicationStatus`, WebKit's for ARIA `status` | `AXLiveRegionChanged` |
| Win32 | a group with the localized control type "status" and UIA `LiveSetting` polite, as browsers expose ARIA `status` | `LiveRegionChanged` |
| GTK | `GTK_ACCESSIBLE_ROLE_STATUS` | GTK has no live region events; the backend adds none |

## Phase D capabilities

| Capability | Covers |
|------------|--------|
| `window_styles` | `WindowStyle` other than `Plain`, `SetWindowSubtitle`. |
| `window_insets` | `WindowInsetsChanged`. |
| `toolbars` | `SetToolbar`, `SetToolbarItemState`, `ToolbarAction`, `ToolbarSearchChanged`. |
| `toolbar_search_control` | `SetToolbarSearchText`, `FocusToolbarItem` on a native toolbar's search item. |
| `split_views` | `WidgetKind::SplitView`, `SplitPanes`, `SplitAutosave`, `SplitChanged`. |
| `surface_roles` | `Prop::SurfaceRole`. |
| `icons` | `Prop::Icon`. |
| `font_weights`, `line_height` | `Prop::FontWeight`, `Prop::LineHeight`. |
| `web_view` | `WidgetKind::WebView` and its props, mutations and events. |
| `log_view` | `WidgetKind::LogView`, `AppendText`, `MaxLines`, `FollowTail`. |
| `status_items` | `SetStatusItem`, `StatusItemClicked`, `StatusMenuShown`. |
| `activation_policy` | `SetActivationPolicy`. |
| `window_focus` | `FocusWindow`. |
| `window_frame_autosave` | `CreateWindow`'s `autosave`. |
| `reopen` | `Event::Reopen`. |
| `quit_requests` | `Event::QuitRequested`. |
| `clipboard_write`, `open_url` | `SetClipboardText`, `OpenUrl`. |
| `surface_button_roles` | `ButtonRole` on a clickable Surface (keyboard dispatch step 4). Without it, a default or cancel button stays native, even under an explicit `Themed`. |
| `surface_key_equivalents` | `KeyEquivalent` on a clickable Surface (keyboard dispatch step 3). Without it, a button with a shortcut stays native. |
| `surface_accessibility_state` | A Surface with a control's role reports that control's state from `Checked`/`Indeterminate`, `Value`/`Range`, `Items`/`Selected` and `Enabled`, as its native twin. Without it, `Auto` keeps the checkbox, switch, radio group, slider, progress bar and select native. |
| `native_controls_preferred` | `ControlStyle::Auto` means the platform's own controls, also where they do not follow the theme's variants or sizes (`button_styles`, `control_sizes`). `Themed` is still drawn. WinUI. |
| `announcements` | Reads `Mutation::Announce` out ([Announcements](#announcements)). AppKit, Win32 and GTK have it. |
| `window_controls` | `CreateWindow`'s `controls`. Without it every window has everything on. |
| `window_placement` | `CreateWindow`'s `placement`. |
| `in_window_alerts` | `AlertPresentation::InWindow`. |
| `alert_suppression` | `ShowAlert`'s and `ShowAppAlert`'s `suppression`, `AlertCompleted`'s `suppressed`. |
| `web_downloads` | Download requests, answers, changes and cancellation. |
| `web_navigation_downloads` | Convert a navigation to a download. |
| `web_download_export` | Present a platform export flow for a download. |
| `web_view_failures` | `WebViewLoadFailed`, `Prop::MaxRestarts`, `ReloadWebView`. |
| `web_view_keys` | `Prop::WebKeys`. Off on iPad, where the core warns once and sends nothing. |
| `standard_menu_bar` | `SetStandardMenuBar`. |
| `slider_step` | `Prop::Step` on a `Slider`. |
| `status_item_popover` | A window placed at `WindowPlacement::StatusItem` is shown as the item's popover panel ([Status item popovers](#status-item-popovers)). Without it, a small ordinary window near the item. |
| `overlay_scroll_bars` | `ScrollBars::Overlay`: a bar over the content's edge that takes no room. Without it `Overlay` shows as `Auto`. |
| `classic_scroll_bars` | `ScrollBars::Classic`: a bar in a gutter the layout reserves (`scrollbar_inset_for`). Without it `Classic` shows as `Auto`. |
| `text_area_scroll_bars_after_creation` | A `TextArea`'s `ScrollBars` changed after it is created takes effect. Without it (Win32) a text area keeps the presentation it was created with. `Capabilities::honours_scroll_bars` answers for one presentation. |
| `drawn_menus` | `MenuPresentation::Drawn` on menus, the menu bar and a toolbar's `overflow` ([How a menu is drawn](#how-a-menu-is-drawn)). Win32 has it. |
| `modal_surfaces` | `Prop::Modal`: key equivalents and button roles stay inside the topmost modal surface (keyboard dispatch). |
| `borderless_text` | `Prop::Borderless` on `TextInput`, `SecureInput` and `TextArea` (see **Borderless text** above). Without it the editor keeps its frame. |

The headless reference claims all of these except `surface_roles`,
`icons` and `drawn_menus`. It validates all three, but does not claim them, because it draws
nothing. The wire format is `PROTOCOL_VERSION` 31: version 2 added
`style` and `subtitle` to `CreateWindow` and `WindowOptions`,
version 3 (WS-1 Phase D2) added the text-on-accent and selected-text
colours, the `RadioButton` and `Status` roles, `Prop::Modal` and
`Mutation::Announce`, version 4 (WS-3 Phase B) added composites below
the tree-ops seam, version 5 (WS-2 Phase C) added the
`surface_key_equivalents` and `surface_accessibility_state`
capabilities, version 6 (WS-4D2) added `SplitPane.role` and its
`PaneRole` (content, sidebar or inspector), version 7 (WS-9 Phase D)
added `Mutation::SetWindowBackground` (see [Window backgrounds](#window-backgrounds)),
the grid's collapse and behind cells, and `MetricToken::RadiusGroup`,
version 8 (WS-2 Phase C2) added `Prop::FieldChrome`,
`Prop::Borderless` and the `borderless_text` capability, version 9
(WS-10B2) added `Mutation::SetToolbarSearchText`,
`Mutation::FocusToolbarItem`, the `toolbar_search_control` capability
and a style's grid floor (`GridFloor`, a form's control column as a
share of its grid's width), version 10 added `CreateWindow`'s and
`WindowOptions`' `autosave`, `Mutation::FocusWindow`,
`Mutation::ShowAppAlert`, `Event::StatusMenuShown`,
`ActivationPolicy::Prohibited` and the
`window_focus`, `window_frame_autosave` and `windowless_alerts`
capabilities, version 11 added `Event::MenuBarShown`, version 12 replaced
the `presentation` of `ShowAlert` with `AlertBehavior`, which `ShowAppAlert`
has too, and added `CreateWindow`'s and `WindowOptions`' `activation` and the
`window_activation` capability, and version 13 (wave 5, phase 5b-5) added
the typed overrides of fixed behaviours: `CreateWindow`'s and
`WindowOptions`' `controls` and `placement`, the alerts' `presentation` and
`suppression`, `AlertCompleted`'s `suppressed`,
`Mutation::SetStandardMenuBar`, `Mutation::ReloadWebView`,
`Event::WebViewLoadFailed`, `Prop::MaxRestarts`, `NativeMenu`'s
`presentation` and `NativeToolbar`'s `overflow`, and a capability for each
(the eight before `modal_surfaces` above), and version 14 (wave 5, phase
5b-7) added `WindowPlacement::StatusItem` and the `status_item_popover`
capability, and version 15 (wave 5, phase 5d-1) added `Prop::ScrollBars`. Version 18
(W6-M1) added `NativeMenuItem`'s `icon` and `style`; versions 16 and 17 are
described with [tables](#tables-pickers-and-cell-grids-wave-6) and fonts.
Version 20 (W6-L2) lets a `SetToolbar` repeat the ids of items that stay, which
the backend must then keep ([Toolbars](#toolbars)): the encoding of
`SetToolbar` is as it was, so **a backend outside this repository has to be
changed by hand**. Version 21 (W6-Q) changes nothing for a backend: every
composite kind takes `subject` in the ops ([BINDINGS.md](BINDINGS.md)). Nor
does version 22 (W6-Q2): that `subject` is a number, that there is
`maybeSubject`, and that the app events `Node` and `Command` say what they
were produced for. Version 23 adds [web downloads](#web-downloads) and
appends `message` to `FileDialogOptions`. In bindings, `EventMask::ALL`
covers reports only. Listening for downloads requires a separate bit
because the listener owes an answer. Version 24 (W6-AN) adds `Op::Announce`
and ends `Mutation::Announce` with an `AnnouncementPriority`. Version 25
(W7-0) adds `Prop::TextTabKey`. Version 26 (RX-1) adds `Op::Batch`,
`Op::SetRecord`, `Op::Unreadable` and four errors, and has `AppEvent::Rejected`
say more; backends see none of it. Version 27 (KB-4) adds
`Prop::ModalToolbar`, and `toolbar` at the end of a dialog's spec. Version 28
(WS-7M) makes the `flex_grow` of a `Style` optional; backends see none of it.
Version 31 (WS-7M) adds `Event::WebDownloadsMissed`.
Version 32 adds the capability `native_controls_preferred`.
Version 33 (ROW-1) adds `Prop::AccessibilityActions` and
`Event::AccessibilityAction`, and version 34 (ROW-2) `Event::RowPressed`.
Version 35 adds `Prop::FocusRing`, and version 36 `Prop::WebKeys` and the
capability `web_view_keys`.
A message with any other version is refused
with a version error.

## Window backgrounds

A theme can paint its own windows (WS-9 Phase D): built-in kits set
`Theme::window_background` to their `WindowBackground` token, platform
presets leave it `None`. When a window was created with
`WindowBackground::Default`, the core follows the theme with
`SetWindowBackground`: `Solid(colour)` resolved in the window's effective
appearance, sent again when the theme or the window's appearance changes the
colour, and `Default` when the theme goes back to one that leaves the window
to the platform. It is ordered after the window's `CreateWindow` in the same
batch. A window the app gave an explicit background keeps it; nothing is
sent for it.

The backend applies the background as it would `CreateWindow`'s:
`Default` restores the platform's own window background, `Solid` fills the
content area behind every widget, `Glass` uses the platform material. The
change must not resize the window, move its content or change its
appearance.

| Capability | Covers |
|------------|--------|
| `window_background_updates` | `Mutation::SetWindowBackground`. |

The headless reference claims it and records the result in
`FakeWindow::background` (counted in `FakeWindow::background_updates`).
Native backends leave it off until they implement it (WS-4D, WS-5D, WS-6D);
without it, a kit's window keeps the platform background and only the
widgets take the theme's colours. Wire: `PROTOCOL_VERSION` 7.

# Tables, pickers and cell grids (wave 6)

Protocol version 16 (W6-A1) carries four new widget kinds and the messages
they need. The design and its reasons are in
[`docs/design/WAVE6.md`](design/WAVE6.md) §2; its appendices A (traces) and
B (cell patch vectors) are part of this contract, and the wire tests pin
each vector's bytes (`crates/aluminium-core/src/tree/wire/wave6.rs`).

**Status.** Every capability below is off on every backend, the headless
reference included. Nothing handles these messages yet: the headless
reference refuses each new kind, prop and mutation by name, and the core's
tree refuses each new op with `OpError::Unsupported`. W6-A2 writes the
headless reference; each widget's backend phase turns its flag on and adds
its row to this part. A native backend meets them in its wildcard arms
([Protocol evolution and capabilities](#protocol-evolution-and-capabilities)).

New `#[non_exhaustive]` enums: `TableSemantics`, `TableSelection`,
`RowActivation`, `TableStyle`, `RowSeparators`, `SortDirection`,
`TableIcon`, `CellTone`, `HostedPlacement`, `RowEdit`, `AnchorRule`,
`RowAlign`, `RowStep`, `SelectIntent`, `ActivationTargets`, `RowQuery`,
`DateParts`, `DateStyle`, `ColorUpdate`, `RunShape`, `CursorShape`,
`CursorPatch`, `Underline`. New `#[non_exhaustive]` structs: `TableModel`,
`TableColumnSpec`, `TableSort`, `TableRow`, `TableCell`, `HostedCell`,
`TableLook`, `RowLook`, `LinearGradient`, `GradientStop`,
`AccessibilityRange`, `CellMetrics`, `CellPatch`, `CellHistory`,
`CellShift`, `CellRun`, `CellCursor`, `CellSpan`, `CellPaint`. Plain value
types (changing them is breaking): `RowId`, `ColumnId`, `RowRange`,
`RowRef`, `CellKey`, `Date`, `Time`, `DateTime`, `TextPoint`.

Large payloads are boxed so `Prop` and `Mutation` stay their size:
`Prop::TableModel(Box<TableModel>)`, `Prop::TableLook(Option<Box<TableLook>>)`,
`Prop::AccessibilityRange(Option<Box<AccessibilityRange>>)` and
`Mutation::UpdateCells { patch: Box<CellPatch> }`. A box encodes as its
content.

## Tables

`WidgetKind::Table` is a list or table whose rows are data. Its native
children are hosted cells, under `NativeParent::TableCell(CellKey)`. Its
accessibility roles follow `TableModel.semantics`, whatever the number of
columns: `List` exposes a list of list items (the platform's list and
list-item roles), and `Table` a table (`AccessibilityRole::Table`) of rows
(`Row`) and cells (`Cell`) under column headers (`ColumnHeader`).

| Message | Meaning |
|---|---|
| `Prop::TableModel` | everything but the rows: semantics (`List` or `Table`), columns (never empty), header, reorderable columns, selection mode, activation, style, separators, the estimated row height, the row gap, the sort mark. Sent whole on a change. |
| `Prop::TableLook` | resolved colours, widths and radii for the table's own look: a `RowLook` (background, title and detail colour) for the header, rows, hovered, selected, selected without focus, disabled and alternating rows, plus separators, border and radii. `None` keeps the platform's. Sent whenever the theme in scope is not the platform's preset. On Windows always sent, unless the backend says `PlatformMetrics::own_table_look`: then only if the app has another theme, `ControlStyle::Themed`, or changed a colour, line or corner that a table is drawn with. |
| `Prop::TableActivates` | whether plain Return would activate a row now (below). |
| `Mutation::EditRows { id, revision, edit, anchor }` | one model edit: `Splice`, `Move` (`to` counts after removal) or `Reset` (the new index of every held row that stays). Raises the revision by one. |
| `Mutation::PutRows` / `ReleaseRows` | supply or replace row content, with exact heights / drop rows the core no longer keeps |
| `Mutation::ForgetRowHeights` | every height is an estimate again |
| `Mutation::SelectRows { ranges, lead }` | the selection; never echoed |
| `Mutation::ScrollToRow { index, align }` | `Nearest`, `Start`, `Center` or `End` |
| `Mutation::RowLocated` | the answer to `LocateRow`, at the revision it names; `row: None` when the id left the model or nothing later matches |
| `Event::RowsVisible` / `RowWanted` | the visible range at a revision / one row the backend needs out of view (for an accessibility client or `ScrollToRow`) |
| `Event::RowSelectionChanged` | a native click or drag selected rows; a click in a table that does not select sends empty ranges with the clicked row as `lead` |
| `Event::RowSelectIntent` | a key that moves or extends the selection, or Select All; the core decides and answers with `SelectRows` and `ScrollToRow` |
| `Event::RowPressed` | assistive technology pressed a row, which `Prop::AccessibilityActions` offers; the core focuses, selects and activates ([Rows of a native table](#rows-of-a-native-table)) |
| `Event::RowsActivated` | the activation's targets as they were at the key press or click: one `RowRef`, or ranges at the event's revision |
| `Event::LocateRow` | turn an id, a name or an identifier into a position |
| `Event::RowMenuRequested`, `RowHeld`, `TableTypeSelect`, `ColumnResized`, `ColumnMoved`, `SortRequested` | a context menu, a native interaction the core cannot see, type-select text, column changes, a header click (the core picks the direction) |

Every column's width in `TableModel` is the width to draw it at: the core
shares the table's width among the flexible columns, so a backend adds
nothing and stretches no column (GTK's `expand` stays off). It tells the
core what the columns cannot have with
`PlatformMetrics::table_inset(style, look)`: its own style's padding, its
border, a scroll bar that takes room beside the rows. While the user
drags a border it sends `ColumnResized`; the core answers with the widths of the
other columns. The header is `theme::table_header_height` tall.

The core asks for the inset when a table mounts or is resized, when its look
changes, and when the backend sets its metrics again. So a backend calls
`UiCore::set_metrics` again, and applies the batch, when the inset becomes
another one for a reason of the platform's (GTK: the scroll bar setting or
the theme); an open table then takes its new widths. A window's live resize
asks at each step: keep what is slow to measure until then.

The widths may be fractions. A backend with whole pixels rounds the columns'
edges and not each width, so that the last edge is still the table's.

When a column gets another width, the core forgets the heights of the rows it
does not hold, if a view in one of them made its row taller
(`ForgetRowHeights`, then `PutRows` for the held rows). The backend keeps the
topmost row where it is on screen.

A platform that draws a selection in a state the core does not hear of
(AppKit's grey one, in a window that is not the key one) asks
`UiCore::row_text(id)` which labels in a hosted view are drawn as the row's
own title or detail, and recolours those only. Any other label has a colour
of the app's.

**Identity and revisions.** A model holds at most `u32::MAX` rows, so a
`RowRange` ends at or before `u32::MAX` (`RowRange::new` refuses one that
would not; a decoded one that does is a core bug). A `RowId` lasts as long as its key is in the
model; a key removed and added again gets a new id. The model starts at
revision 0 with no rows. A position means nothing without a revision:
events carry the revision the backend had, and a mutation's positions refer
to the revision reached at that point of its batch. A late event resolves a
live id across any number of edits, is a no-op for an id that is gone, and
maps an id-less position through the last 8 edits (not through a `Reset`).
What cannot be mapped follows WAVE6.md §2.1's table; a selection is always
answered with the core's `SelectRows`.

**What the backend holds.** The row count, the rows it was given and their
heights. A `Splice` or `Move` shifts what it holds and its selection;
removed rows leave the selection silently. After a `Reset` it keeps exactly
the rows in `held`, and the core sends `SelectRows` and the missing rows of
the last reported range in the same batch. The headless reference defines
the shifts.

**Row requests have two stages.** In a native callback (data source, bind,
measurement, paint) the backend reads its cache and, for a missing row,
shows a placeholder and records a miss: no event, no model change, no
height change. One outer dispatcher, started only while no batch is applied
and no borrow is held, runs the row step, with a budget of three rounds a
frame. In a round, for each table with pending work, it works out the
visible range and then repeats, **within the round**, until every request
that was pending has been sent once:

1. send **one** request at the current revision: a pending `LocateRow` or
   `RowWanted`, or `RowsVisible` if the range or the revision differs from
   the last one sent;
2. apply its entire reply;
3. look the table up again by id, and stop if it was destroyed;
4. refresh the native cells from the final cache, by live `RowId` and
   `CellKey`, and restore the anchor (never by an index or a native cell
   saved before step 1: the reply may have put a row and then moved it).

So four pending requests at a stable revision are four exchanges in one
round. If the revision or the range changed, the next round begins; after
the third, the frame is drawn, and what is left waits for the next frame.
Where each backend runs the dispatcher is in WAVE6.md §2.1's table; on
every backend it runs after realization and layout and before the first
paint. A placeholder has the
row's height, background and selection, and no text, icon or hosted view;
it is never another row's content.

**Hosted cells.** A widget under `TableCell` is an ordinary core widget
framed relative to the cell's content box, living in a host per `CellKey`.
`mount` counts up each time the core rebuilds that cell. `Create` comes
after the row's `PutRows`, and the `Destroy`s before the `ReleaseRows` or
`EditRows` that ends the row. A host is never a child of a recycled native
cell: hosts live in one layer that scrolls with the rows and is clipped to
them. The core pins a row that holds focus, marked text, a held pointer or
a popover's anchor; a pinned host out of view stays mapped, moved outside
the clip, never hidden. Removing a pinned row cancels its composition,
releases its pointer, closes its popover and focuses the table, with no
event for the destroyed widget.

**Heights and the anchor.** The core owns heights and sends exact ones in
`PutRows`; the backend mirrors them through `ReleaseRows`, shifts them with
`Splice` and `Move`, and answers height queries from that map and the
estimate. The backend owns the scroll anchor (a row and its distance from
the viewport's top, in `f64`, never sent) and restores it after every edit
or height change; `AnchorRule` overrides it for one edit. Offsets are
computed in `f64`; the protocol sends indexes, never offsets. A released row
keeps the height it was given until `ForgetRowHeights`, or until a new
estimate equals it: from then on it follows the estimate.

**Clicks.** A double click is two clicks of one row, whatever the platform
counts by place and time: a first press on blank space, or on a row that its
handlers moved or removed, does not count for the row that is there next.
A click ends with the release, and only there does it activate a row: on the
row that was pressed, if that one is still there under the same id. A release
on another row, or on none, activates nothing; back on the row that was
pressed it is a click, as with a button. The selection may come before the
release: AppKit selects at the press, the others at the release. A list the
core composes of surfaces keeps the same rule by itself, from the row's
`Down` and `Up` ([Pointer events](#pointer-events)): it selects at the press,
and activates at the `Up` whose place is on the row, in view and not on a
control in it. After a `Cancel` there is no `Up`, and so no click.

**Return.** A focused table claims plain Return only while `TableActivates`
is true; otherwise the key goes on to the default button. The core updates
the prop in the batch that changes it, so the backend never asks.

**Sorting** is the core's. A native sorter only makes the header clickable;
the mark follows `TableModel.sort`.

**Typing.** The backend collects the typed prefix itself, resetting it
after the platform's interval (`TYPEAHEAD_TIMEOUT_MS` in the headless
reference), and sends the whole prefix in each `TableTypeSelect`. The core
searches from the lead row (one letter repeated steps on from the row after
it) and answers with `SelectRows` and `ScrollToRow`.

**Geometry** (W6-C). `NativeGeometry::scroll_offset` answers for a table
with its rows' scroll offset, so the core frames a hosted cell's window
rectangle (a popover anchored in it, the accessibility frame) as the
table's rectangle plus the cell's origin minus that offset. A table fills
the place it is given; with no height from its parent, its natural height
is its rows' height, which the core sets through its layout (a list in a
page that sizes to its content). The core insets a `List`'s rows inside
the list's box by `Space::Xxs` itself; the backend adds no content inset of
its own.

**A core bug** (an index out of range, an empty column list, a wrong cell
count, a revision that skips) panics in the headless reference. Native
backends log once and ignore the message: an `EditRows` or a `PutRows` is
checked whole first, and applied whole or not at all. After a refused
`EditRows` the backend is out of step: it keeps the rows it shows and logs no
more, keeps for later what the core holds of each `PutRows`, and any later `Reset` that is
valid but for the revisions it skips brings it back.

## Date and colour pickers

`WidgetKind::DatePicker` takes `Prop::DateValue(DateTime)`,
`Prop::DateLimits { min, max }`, `Prop::DateParts` (`Date`, `Time`,
`TimeWithSeconds`, `DateAndTime`) and `Prop::DateStyle` (`Field`,
`Calendar`), and reports `Event::DateChanged { id, value }`. `Date` is
proleptic Gregorian (`Date::new` refuses a day that does not exist), `Time`
is 24-hour, and `DateTime` is a wall-clock time with no zone; `Date::new`
and `Time::new` return a `Result` with a `DateError`. Its
accessibility role is `Calendar`. Every other date option is the core's or
selects the drawn picker, which needs no message.

**A native date picker** (W6-K3: `NSDatePicker`, `GtkCalendar`). The core
decides once, as the picker mounts, whether it is one (WAVE6.md §4.3), and
sends one only with the capability for its style. From the backend:

* `DateChanged` once for each value the user chooses, with the time of day
  as it was where the control has none. Nothing for a value the app set,
  for a click on the day that is chosen already, or for looking at another
  month. A control that moves its own value as the user browses (GTK's)
  does not show a day as chosen meanwhile.
* The app's `DateValue` is shown as it is, also outside `DateLimits`; a
  choice of the user's is kept within them. The protocol's calendar is
  Gregorian in every year. A date the control does not have is shown as the
  nearest it has, never as another, and not reported: 15 October 1582 is
  AppKit's first, GTK has the years 1 to 9999. Another time chosen on such a
  day comes with the date the app gave.
* Any way of changing the date that the control does not report is off
  (GTK's drop target).
* A new time zone, another day or a clock that was set changes which day is
  today, not the date shown. AppKit reports the environment then, for the
  drawn calendar's today.
* `Submitted` for Return in a calendar in the page, which ends the choice
  (`DateCommit::OnEnd`). The key then goes on to the default button, unless
  the app opened or closed a dialog in answer to it.
* `Text` is the value in words, as on the drawn field, and is exposed the
  same way.
* A calendar the control opens closes without a choice as the picker is
  disabled, hidden (itself or around it) or destroyed. While it is open the
  picker has the focus.
* The size, `PlatformMetrics::date_picker_size(parts, style, size)`: enough
  for any date in the user's language. It is asked for again after
  `Event::EnvironmentChanged`.

**The drawn picker** (W6-K1) is surfaces and labels, and needs none of the
capabilities above. From a backend it takes:

* The user's region, `PlatformMetrics::calendar_locale()`, and the time,
  `local_now()` (below, "Not protocol"). When the region changes the
  backend sends `Event::EnvironmentChanged`, with the same environment if
  nothing else changed: the core reads the locale again with each report,
  and a picker on screen changes its texts in place. AppKit observes
  `NSCurrentLocaleDidChangeNotification`, Win32 `WM_SETTINGCHANGE`. Linux
  has no such signal: GTK reads `LC_TIME` again with every report.
* Two roles on a `Surface`, `Calendar` (the month) and `Cell` (a day). The
  shipped backends expose them as a group and a button: a platform's own
  cells belong to a table's rows, and a day is pressed as a button is. The
  conformance comparison reads them so (`aluminium_testkit::a11y::PLATFORM_ROLES`).
* `AccessibilityRange` on each part of the date, a surface with the
  `SpinButton` role. While `accessibility_range` is off, `Value` and
  `Range` as a themed number field has them.
* `Text` on the field's `Group` surface, its whole date in words, exposed
  as the group's value (`accessibilityValue`, UIA `LegacyIAccessible`
  value, the AT-SPI value text), not as help.
* `Enabled(false)` on a `Cell` surface, a day the limits or `unavailable`
  rule out: the platform reports it disabled (`isAccessibilityEnabled`,
  UIA `IsEnabled`, the AT-SPI disabled state) and, while it is the
  focusable day, it still takes focus, so the arrow keys pass through it.
  Every other disabled surface is disabled natively and takes no focus.
* The locale's whole short date and time patterns, as the user set them:
  any order of day, month and year, the separators, and where the day
  period and the time separator go. A backend translates its own pattern
  language into Unicode's (`CalendarLocale::with_short_date`, `with_time`,
  `with_time_and_seconds`); a pattern the core cannot read leaves the
  locale's default in place. A backend reads the locale only when the core
  asks, which it does only while a picker that uses it is mounted.

`WidgetKind::ColorWell` takes `Prop::WellColor(Rgba)`, `Prop::WellAlpha`
and `Prop::WellUpdate` (`Live`, `OnCommit`), and reports
`Event::ColorChanged { id, color, committed }`. Its role is `ColorWell`.

**A native colour well** (W6-K3: `NSColorWell`, `GtkColorDialogButton`)
opens the platform's own panel. From the backend:

* `ColorChanged` with `committed: true` once for each choice that is over.
  With `color_live` and `WellUpdate(Live)`, each colour on the way as well,
  with `committed: false`, and the last one again as the pointer is let go
  of. With `OnCommit`, or without `color_live`, the last one only.
* While `WellAlpha` is off, an alpha of 255, whatever the panel says.
* The app may answer a colour with another `WellColor`, from inside the
  event. That is shown and never reported back. The choice still ends with
  one `committed: true`, with the app's colour. Whether the well had its
  alpha does not matter: the core takes a colour that is the app's as the
  well shows it for the app's own, and leaves the model as it is.
* A panel that several wells share writes to one at a time, always. As
  another takes it, or it closes, the first commits a colour still on its
  way, before the second reports any.
* Disabling, hiding or destroying the well, or closing its window, takes the
  panel down, and what was still on its way with it; nothing is reported
  for it afterwards.
* An alert that blocks the window blocks the panel as well: a colour chosen
  in it, or on its way as the alert came, is put back.
* A panel that is the app's too (`NSColorPanel`) is left as it was found:
  open, and with its settings.
* A dialog that reports on Select only (GTK's) follows `WellColor` until the
  user picks a colour in it. From then on the choice is theirs until the
  dialog closes. `WellAlpha` reaches an open dialog in either case.

**The drawn colour picker** (W6-K2) is surfaces, shapes and labels, and
sends no `ColorWell` widget. From a backend it takes:

* The `ColorWell` role on a clickable `Surface`, with `Text` as its value:
  the colour in words and its hex code ("dark blue, #1A2B3C"), exposed as a
  group's `Text` is. AppKit has the role; UI Automation and GTK have no
  such element, their own colour buttons are buttons, and so are these (the
  conformance comparison reads it so, `PLATFORM_ROLES`).
* `Gradient` for the square and the sliders. While `shape_gradients` is
  off, the square is 12 by 8 flat shapes and the sliders have the theme's
  own rail.
* `AccessibilityRange` on the surfaces with the `Slider` role: saturation,
  brightness, hue and opacity, each with its unit in the words. The two of
  the square lie over each other; both are elements. While
  `accessibility_range` is off they are read only, and the hex field sets
  the colour.
* `Event::Pointer` with capture: a drag that leaves the square goes on. When
  the backend takes the capture away it sends `Cancel`, and the colour stays
  where the drag got to.

`Prop::Gradient(Option<LinearGradient>)` on a `Shape` replaces its fill
while set, and the shape's stroke is drawn over it. The rules, which
`tests/native/gradients.rs` checks by pixel on each backend:

* `from` and `to` are fractions of the shape's frame, each coordinate 0
  to 1, and there are 2 to 16 ascending stops
  (`LinearGradient::is_valid`). They follow the frame when it is resized.
* Colours are interpolated in sRGB with straight (not premultiplied)
  alpha: opaque red to transparent red stays red all the way.
* Before the first stop and after the last, the end colours run on.
* A band of one colour lies at right angles to the line from `from`
  to `to` **as drawn, in points**, not in fractions: a corner-to-corner
  gradient on a wide frame is not a stretched square one.
* With `from` equal to `to` the shape is filled with the last stop's
  colour (`LinearGradient::solid`).
* The path clips it, as it clips a fill. Gradients do not animate:
  `None` puts the fill back at once.

Without `shape_gradients` the core sends a `Fill` of the middle colour
in its place, so a backend never sees the prop.

`Prop::AccessibilityRange(Option<Box<AccessibilityRange>>)` on a `Surface`
with a `Slider` or `SpinButton` role gives assistive technology its value,
limits, step and spoken text, and makes it adjustable. A client that sets or steps one sends
`Event::AccessibilityAdjusted { id, value }`; stepping adds or subtracts
`step`, and the core clamps. The backend changes nothing itself: the value
read back is the app's next `AccessibilityRange`.

* A disabled surface, and one behind a blocking alert, refuses: no event.
* The core's drawn sliders have one, in place of `Value` and `Range`. A surface
  with the `Slider` role that has only those two can be read, and not set: a
  backend makes no press of a value it is asked for.
* Where the backend has no `split_views`, also on a surface with the
  `Separator` role: the divider of a split view that the core composes. UI
  Automation has one with a range as a `Thumb` with `RangeValue`, as W3C maps a
  separator that takes the focus; without one it is a `Separator`.
* The words are the value's description, never its name or its help:
  AppKit's `accessibilityValueDescription`, UIA's `Value` pattern (there
  only when there are words), the AT-SPI value text.
* AppKit: `setAccessibilityValue:`, `accessibilityPerformIncrement` and
  `-Decrement`, allowed only while adjustable.
* Win32: the `RangeValue` pattern, `SmallChange` being the step. A
  `SetValue` outside the limits is `E_INVALIDARG`, as UIA documents. A
  change raises the property-changed events.
* GTK: `GtkAccessibleRange`. `set_current_value` returns `true` even for a
  value it refuses: GTK 4.22 reports `false` to GIO without an error, and
  GIO aborts the process. AT-SPI has no step and does not say that a value
  is read only.

`tests/native/adjustable.rs` drives all of this through each platform's own
assistive interface, on a surface and on a `DatePicker`'s parts.

## Cell grids

`WidgetKind::CellGrid` shows a grid of character cells (a terminal's
screen, without an emulator). It takes `Prop::CellMetrics` (cell width,
height, baseline and font size, from `TextMeasurer::cell_metrics`),
`Prop::CellInput` (false: read-only) and `Prop::OptionAsMeta`, and also the
existing `Prop::PointerEvents`, `Prop::FontFamily` (the family the core
measured the cells in: draw in it) and `Event::Pointer`. Its role is
`Terminal`. `Key::Insert` is new for it. Fill the grid, and every cell
whose paint has no background, with paint 0's background: the terminal
background the colours were solved against.

`Mutation::UpdateCells { id, patch }` carries a **patch**: the difference
between the viewport the backend shows (`base`) and the one it should show
(`revision`). Applying one, in this order: with `base: None` (a snapshot),
set the size, blank every cell in paint 0, empty the paint table, hide the
cursor and drop the selection; take over `paints`; do `shift`; replace each
run's cells; set the cursor and selection. A snapshot supplies every paint
it uses and the reserved ones and states the cursor and selection. A run
replaces exactly `columns` cells of one row (`Single`, `Wide` or
`Cluster { occupied }`), blanking what its text does not reach, and never
splits a wide character. The core segments graphemes, so no backend needs
a width table. Lines are numbered from the start of the session; a number
never goes down, and changes only when an emulator replaces the history
with more lines than fit below the screen, which moves every number up
(the patch then rewrites the viewport and gives the new top line).

| Paint | Used for |
|---|---|
| `PAINT_DEFAULT` (0) | default text on the terminal background, which it carries; blanks |
| `PAINT_CURSOR` (1) | the cursor |
| `PAINT_SELECTION` (2) | selected cells while the grid has focus |
| `PAINT_SELECTION_UNFOCUSED` (3) | the same without focus |
| from `PAINT_FIRST_FREE` (4) | every other style |

If `base` is not the revision shown, the backend keeps the last valid
viewport, sends `Event::CellSnapshotRequested { have }` once from the outer
dispatcher, and ignores other patches until the snapshot comes.
`Mutation::PasteCells` asks it to read the clipboard and answer with
`Event::CellPaste`. It reports committed text (`CellText`), composition
(`CellComposition`, caret in characters, empty text when it ends), scrolling
(`CellScrolled`: it scrolls to the pixel at once, and the core answers with
a patch for the new top line) and an assistive client's selection
(`CellSelectRequested`, in `TextPoint`s).

**Keys** (WAVE6.md §6.4). The backend does only step 1, the text system:
what it composes or commits it reports as `CellComposition` and
`CellText`, and a press the input method consumed ends there. Every other
press it sends as `KeyDown`, as for any focusable surface, and
`UiCore::key_consumed` says whether the key goes on to the window's key
equivalents, menus and default or cancel button. The core does the rest of
the table once: Ctrl-Tab and Ctrl-Shift-Tab (and Tab with
`TabKey::MovesFocus`) **move the focus itself**, to the next or previous
control in the window in document order, and consume the key, so a
platform's own traversal must not also act on them; `.pass_through`
shortcuts, the clipboard and history keys, the window's shortcuts, and
everything else to the program.

**The pointer.** The grid takes one press at a time, from its `Down` to one
`Up` or one `Cancel`, as "Capture" has it: another button that is
pressed meanwhile reports nothing. End the press with `Cancel` when a dialog
comes over the grid, the grid is hidden or disabled, or the system takes the
pointer away. A program that takes the mouse (`CellMouse::Report`) hears no
`Cancel`: a program that heard a press and no release would stay in its drag.
The core reports each press it was told of as released, once: where the
pointer was let go, or at the last cell the program heard of if the press was
cancelled. A press it did not hear of (a drag that selects) has no release.
Nor has one whose grid is removed from the view before it ends, as the press
belongs to the widget: an app that puts another grid under the same handle
ends the program's drag itself.

**The fallback.** Without `cell_grid` the core mounts a `Scroll` of one
monospaced `Label` per row, in one colour, carrying the grid's label,
test id, help and tooltip. It reports no input. The backend needs nothing
for it.

**Headless** declares `cell_grid` and is the reference: it applies patches
to a `CellViewport` (`cells/patch.rs`), answers a missing base with one
`CellSnapshotRequested`, routes typed text (`NativeAction::SetText`) and
composition to `CellText` and `CellComposition`, reads the clipboard for
`PasteCells`, and gives `BackendTestDriver::cells` (with the paints on
screen) and `cell_text`. The recorder mirrors the same model, so the
`cells-*` scenarios run on both.

**AppKit** (W6-E, `appkit/cell_grid.rs`). One layer-backed, flipped
`NSView` per grid inside an `NSScrollView`, whose document is as tall as
the history; the view sits at the viewport's top line and is one row
taller than the screen, so scrolling is native and to the pixel, and a
clip-view move (`NSViewBoundsDidChangeNotification`: the wheel's scrolling
does not call `setBoundsOrigin:`) reports `CellScrolled` with the
fractional line at the top edge. Only changed rows are invalidated. Runs of plain glyphs in one colour
and face are drawn with one `CTFontDrawGlyphs`, each glyph placed on its
cell (never by the run's advances; centred, and scaled down when wider
than its cells); box drawing and blocks come from `box_glyph` as geometry;
a character the font lacks uses Core Text's fallback, and an emoji's image
is clipped to its cells; a cluster is one `CTLine` on the cell's baseline,
centred, scaled down to fit and clipped to its cells, in the width the
program gave it (`GridFrame::put_cluster`) or `put`'s. The text matrix is
set back after each line (it is not part of the graphics state, and a
line's text position would move every glyph drawn after it). The
accessible value is the whole text, as the number of characters and the
ranges count it, with no `\n` after a line the program wrapped (as Copy
joins it); the visible character range is the part on screen, and an
accessibility line is a row. The cursor blinks at
`NSTextInsertionPointBlinkPeriodOn` (0.5 s by default) while the grid has
the focus, is an outline without it, and is steady in captures.

Keys: the window's `sendEvent:` and `performKeyEquivalent:` hand a press
to the grid when it is the first responder. ⌘ combinations, Option
combinations under `OptionAsMeta`, and Ctrl combinations that give no text
skip the text system; every other press goes to `interpretKeyEvents:`. A
press that comes back as `doCommandBySelector:` was not consumed and is
sent as `KeyDown` with the original event; any other press was, and only
`insertText:` commits (a control or function character inserted during a
press counts as a command). `setMarkedText:` reports `CellComposition`,
its caret converted from UTF-16 units to characters; a commit is one
`CellText` and then an empty `CellComposition`. Losing the first
responder, turning read-only or being destroyed discards the input
method's marked text (`discardMarkedText`) and reports the empty
composition. A press the core does not consume goes on to AppKit
(`keyDown:` forwards it up the responder chain), so key equivalents,
menus and default and cancel buttons see it. The Edit menu's `copy:`,
`paste:` and `selectAll:` arrive as ⌘C, ⌘V and ⌘A presses, once.
The candidate window is placed below the caret's cell
(`firstRectForCharacterRange:`).

Accessibility: role `AXTextArea`, role description "terminal", value the
published `CellText::visible_text`; lines, ranges and the selection are
over the whole text (history and screen) in UTF-16 units, converted from
the core's character offsets. Setting the selected text range sends
`CellSelectRequested`. Every answer reads the published snapshot
(`UiCore::cell_text`), never the screen's lock.

Test driver: `cells`, `cell_text`, `presented` (a grid's `PresentedRow`
has the line number as its `index` and the row's text as its `title`, `y`
from the clip view's top edge) and `frame_times` (render = the UI-thread
time taking the patches since the last frame plus drawing it).

**GTK** (W6-H, `linux/cell_grid.rs`). A `GtkOverlay` holding a
`GtkScrolledWindow` (vertical policy `External`, so it scrolls with the
wheel, the touchpad and kinetic deceleration but never lays a scroll bar
beside the content) around one custom `GtkScrollable` view, and an overlay
`GtkScrollbar` on the same adjustment over the last column. The
adjustment is as tall as the history; whatever moves it (wheel, kinetic
touchpad, a drag of the bar, an AT-SPI client setting the bar's value)
reports `CellScrolled` with the line at the top edge, unless the move was
the view's own. Rows are drawn at their line's position, so before the
core answers a scroll the uncovered area shows paint 0, never a wrong
line. With overlay scrolling off (`gtk-overlay-scrolling`,
`GTK_OVERLAY_SCROLLING=0`) no column is lost: the bar still overlays.
Each row is one cached render node, rebuilt when a patch changes it or the
focus changes its look. Plain glyphs of one font and colour go into one
`GskTextNode`, each placed on its cell (centred, never the font's
advances); a run of blank cells widens the glyph before it (GSK drops a
text node's empty glyphs together with their advance). Box drawing and
blocks come from `box_glyph` as geometry; a cluster is shaped as one run,
centred, scaled down to fit and clipped to its cells, and a node's
transform and clip end with it, so nothing a cluster does moves the glyphs
after it. The cursor blinks at `gtk-cursor-blink-time` while the grid has
the focus, is an outline without it, and is steady in captures.

Keys: the window's capture-phase key controller hands a press in a focused
grid to the grid first. Step 1 is the grid's `GtkIMMulticontext`
(`filter_keypress`), skipped for Alt under `OptionAsMeta` and in a
read-only grid: a press it consumed ends there, and its `commit` is the
only source of `CellText` (a control character committed during a press
is not text, and the press goes on). Preedit changes report
`CellComposition` (an empty one after a commit, from a high-priority
idle). A press it did not take goes to the core as `KeyDown`, and on to the
window's key equivalents, menus and default and cancel buttons when the
core did not consume it. Losing the focus, turning read-only or being
destroyed resets the input method and reports the empty composition. The
candidate window follows the cursor's cell (`set_cursor_location`). When
the grid's context menu closes, the focus comes back to the grid (GTK
would give it to the window's first focusable widget).

Accessibility: role `Terminal`, a `GtkAccessibleText` (GTK 4.14). Its text
is the whole text, history and screen, as on AppKit: the published lines
(`UiCore::cell_text`, never the screen's lock), each followed by `\n`
unless the program wrapped it, as Copy joins it; contents, character
count, caret, selection and line lookups all count characters in that one
text. GTK 4.14 cannot set a selection from a client. The core's output
announcements go through the backend's `announce`
(`gtk_accessible_announce` on the window), which reaches AT-SPI clients
as `object:announcement`.

Test driver: `cells`, `cell_text`, `presented` (as on AppKit, `y` from the
view's top edge) and `frame_times`, plus `GtkTestDriver::cells_*` helpers
for scripted input methods, AT-SPI queries and paints.

**Win32** (W6-J, `win32/cell_grid/`). One child window
(`AluminiumCellGrid`) drawn with GDI, the theme's terminal font (Cascadia
Mono, else Consolas, unless the grid names one); Direct2D only for box
drawing's arcs and diagonals. Every viewport row is kept in a retained
row buffer, redrawn only when a patch changes it, the cursor blinks on it
or the focus changes its look; a patch's shift moves the buffer's rows
with one `BitBlt`. Each frame is composed off screen (paint 0, the rows at
their line's position, the marked text, the scroll indicator) and copied
at once, so neither scrolling nor resizing flickers. Plain characters of
one face and colour go out in one `ExtTextOutW`, each centred in its
cells; a character the face lacks or a cluster of several scalars is
drawn with `DrawTextW` (Uniscribe's font fallback), centred, scaled down
to fit and clipped to the cells the core gives it. GDI has no colour
emoji: an emoji draws as its monochrome glyph, in its cells. Box drawing
and blocks come from `box_glyph` as geometry, so they join at every
scale. The scroll indicator is `crate::scroll_indicator`, drawn over the
last column (no column is lost). The window is as tall as its viewport;
its scroll position is the grid's own (a value over the history's lines),
and every move of it (the wheel and a precision touchpad's small deltas,
routed to the grid under the pointer; a drag of the indicator; UI
Automation's Scroll pattern and `ScrollIntoView`) reports `CellScrolled`
with the line at the top edge. The cursor blinks at the system's caret
blink time while the grid has the focus, is an outline without it, and is
steady in captures.

Keys: the message loop hands a focused grid's `WM_KEYDOWN` to the grid
first. Step 1 is the keyboard layout and the IME: a press the layout turns
into text (`ToUnicodeEx` without changing the keyboard's state, so dead
keys are kept: plain, Shift or AltGr) or a dead key goes on to
`TranslateMessage`, and the grid's `WM_CHAR` is the only source of
`CellText`; `WM_DEADCHAR` marks the accent (`CellComposition`) until the
next character commits it. The IME (IMM32) takes `VK_PROCESSKEY` and,
while it composes, every key; its composition string is drawn by the grid
at the cursor (`CellComposition`), its result is one `CellText` and the
end one empty `CellComposition`; the candidate window goes at the cursor's
cell. Anything else goes to the core as `KeyDown`, and on to the window's
key equivalents, menus and default and cancel buttons when the core did
not consume it. Losing the focus, turning read-only or disabled, or being
destroyed cancels the composition (`CPS_CANCEL`) and reports the empty
composition. A read-only grid has no input context.

Accessibility: a UI Automation provider of control type `Document`
(localized "terminal") with the Text, Value and Scroll patterns. Its text
is the whole text, history and screen, as on AppKit and GTK: the published
lines (never the screen's lock), each followed by `\n` unless the program
wrapped it; the value, the document range, ranges' text, lines, bounding
rectangles and the selection all count in that one text. `Select` asks the
core (`CellSelectRequested`). Announcements (`Mutation::Announce`, for
any window) are raised as `UiaRaiseNotificationEvent` on the focused
grid, else on the window.

Test driver: `cells`, `cell_text`, `presented` (`y` from the window's top
edge) and `frame_times`, plus `Win32TestDriver::cells_*` helpers for key
presses through real layouts, the IME's messages, the wheel, the
indicator and paints.

## Wave 6 capabilities

| Capability | Covers | Headless | Native |
|------------|--------|----------|--------|
| `tables` | `WidgetKind::Table`, its props, mutations and events | off (W6-A2) | Win32 on (W6-F), AppKit on (W6-G), GTK on (W6-I) |
| `date_picker` | `DateStyle::Field` | off (W6-A2) | AppKit on (W6-K3) |
| `calendar` | `DateStyle::Calendar` | off (W6-A2) | AppKit on, GTK on (W6-K3), the WinUI preview on |
| `calendar_limits` | `DateLimits` shown as unavailable days | off (W6-A2) | AppKit on (W6-K3), the WinUI preview on |
| `color_well` | `WidgetKind::ColorWell` | off (W6-A2) | AppKit on, GTK on (W6-K3) |
| `color_live` | `ColorChanged` while the user drags | off (W6-A2) | AppKit on (W6-K3) |
| `shape_gradients` | `Prop::Gradient` | **on** (W6-K2) | **on** on all three (W6-K2) |
| `accessibility_range` | `Prop::AccessibilityRange` and its event | **on** (W6-K2) | **on** on all three (W6-K2) |
| `accessibility_actions` | `Prop::AccessibilityActions` and its events (wire 33, and 34 for the rows of a `Table`; [Accessibility actions](#accessibility-actions)) | **on** | **on** on all three |
| `cell_grid` | `WidgetKind::CellGrid`, its props, mutations and events | **on** (W6-D) | **AppKit on** (W6-E), **GTK on** (W6-H), **Win32 on** (W6-J) |

Each flag turns on when its phase lands; WAVE6.md §2.7 gives the target
per backend. The iOS scaffold keeps every flag off.

## Not protocol

In-process additions a backend may override, with their defaults:

| Addition | Default |
|---|---|
| `TextMeasurer::cell_metrics(style, scale) -> CellMetrics` | the glyph advance of `0` (measured over a run of 1000 zeros, so a measurer that rounds boxes to whole points is not rounded twice) and `font_metrics`' line height, each rounded up once to whole device pixels, with the baseline on a device pixel |
| `PlatformMetrics::own_table_look() -> bool` | `false`. Asked on Windows only: whether the backend's tables have a look of the platform's own, for a table that is sent no `TableLook`. The same for as long as the backend runs |
| `PlatformMetrics::table_inset(TableStyle, Option<&TableLook>) -> f32` | the scroll bar's reserved width. AppKit adds its style's padding, GTK its look's border, Windows the room of the scroll indicator over the rows. When it changes, set the metrics again |
| `PlatformMetrics::calendar_locale() -> CalendarLocale` | English, Monday first, year-month-day with `-`, 24-hour. AppKit (`NSLocale`, `NSDateFormatter`), Win32 (`GetLocaleInfoEx`) and GTK (`LC_TIME`) give the user's |
| `PlatformMetrics::local_now() -> DateTime` | the host clock in UTC; `DefaultMetrics` (headless) returns 2026-01-15 09:30:00. The three desktop backends give the user's local time |
| `BackendTestDriver::{table_rows, table_selection, scroll_table, cells, cell_text, presented, frame_times}` | a missing readback |

Wire: `PROTOCOL_VERSION` 16.
