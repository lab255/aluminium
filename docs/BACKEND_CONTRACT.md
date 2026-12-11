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
* Frames are pre-rounded to whole points by the core.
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

The Win32 `Switch` mapping is a **documented fallback**: Win32 has no
native switch control, so it renders as an unlabeled checkbox. A `Switch`
frame is a fixed 54×24 logical points (the natural `NSSwitch` footprint);
when the native control's own size differs, the backend may center it at
its natural size within the frame rather than stretch it — the AppKit
backend does this for `NSSwitch`, which draws distorted when stretched.

Positioning model per platform:

* **AppKit** — one flipped (`isFlipped = true`) plain `NSView` as the window
  `contentView`; widgets are subviews positioned with `setFrame:`. Autolayout
  stays off (`translatesAutoresizingMaskIntoConstraints` default is fine
  for frame-based layout; do not add constraints).
* **GTK 4** — a `GtkFixed` as the window child; widgets positioned with
  `fixed.put/move` and sized with `set_size_request`.
* **Win32** — widgets are child HWNDs of the top-level window, positioned
  with `MoveWindow`/`SetWindowPos`.

Z-order/overlap between siblings is unspecified; the core's layouts don't
overlap widgets.

## Mutations

Apply strictly in batch order. Unknown ids are a contract violation (panic in
debug; ignore in release).

* `CreateWindow` — create the window (initially hidden), honoring `title`,
  content size, and min content size. Show it only after the whole initial
  batch is applied (so the first paint is fully laid out).
* `SetWindowTitle`.
* `ShowFileDialog { id, window, kind, options }` — after the current batch is
  fully applied, present one native open/save panel for `window`, then deliver
  exactly one `FileDialogCompleted { id, path }` event. Cancellation is
  `path: None`. AppKit uses app-modal (`runModal`) `NSOpenPanel`/`NSSavePanel`
  dialogs and uses `window` only as a liveness check. Unsupported backends
  carry explicit TODOs and synthesize the single completion with `None`.
* `Create { id, kind, parent, props }` — create the native control, attach to
  the given parent, apply all props. The same batch always contains a
  `SetFrame` for `id` afterward. Siblings arrive in document order.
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
* `Quit` — exit the loop after this batch.

## Props

| Prop            | Applies to                          | Notes |
|-----------------|-------------------------------------|-------|
| `Text`          | Label, Button, Checkbox, TextInput, TextArea | For `TextInput`/`TextArea` see the controlled-input rule below. |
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
| `Step`          | NumberInput                         | Arrow-click increment; `1.0` when never applied. Must not fire `ValueChanged`. |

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

**NumberInput rules:** an arrow click (up/down) changes the value by `Step`,
clamps it to the range, and emits `ValueChanged`. Typed edits commit on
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
source; an unknown name renders empty. GTK and Win32 currently render symbols
empty with explicit TODOs. `ImageTint` colors the symbol on AppKit
(hierarchical rendering is acceptable); without it AppKit uses
`secondaryLabelColor`. Tint is currently a no-op on GTK, Win32, and iOS.

**ProgressBar indeterminate rule:** while `Indeterminate(true)` is applied,
show the platform's indeterminate/marquee/pulse animation and **ignore**
`Value` (still record it). When it flips back to `false`, show the most
recently applied `Value` again.

**Props that must not echo events:** applying `Checked`, `Value`, `Text`,
`Items`, `Selected`, `Range`, or `Step` programmatically must never emit
`Toggled`/`ValueChanged`/`TextChanged`/`SelectionChanged` back to the core.
This covers every widget the prop applies to — a `Switch`'s `Checked` and a
`NumberInput`'s `Value` are as silent as a `Checkbox`'s and a `Slider`'s.
If the platform fires its change notification on programmatic sets (GTK
does, Win32 EN_CHANGE does), the backend must guard against it (e.g. a
`suppress_events` flag during batch application).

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
  `TextChanged`). Text inputs only: in a text area Enter inserts a newline
  and emits no `Submitted`.
* `Toggled { value }` — user toggled a checkbox or flipped a switch;
  `value` is the new state.
* `ValueChanged { value }` — user moved a slider (send continuously during
  drag), or committed a number-input change (arrow click, or a typed edit
  committed by Enter/focus loss — see the number-input rules).
* `SelectionChanged { index }` — the **user** picked an option in a select
  or radio group. Never emitted for `Items`/`Selected` prop applications or
  the clamping they cause.
* `WindowResized { width, height }` — content-area size changed, logical
  points. Send on every live-resize tick; the core diffs and relayouts.
* `WindowCloseRequested` — the user clicked close. Do **not** close the
  window yourself; the core responds with `CloseWindow` (and `Quit` when it
  was the last window).
* `FileDialogCompleted { id, path }` — result of the corresponding
  `ShowFileDialog`; `None` means cancellation. Deliver it on the main thread
  after the requesting mutation batch has fully applied.

Every event → `handle_event` → apply returned batch, synchronously, on the
main thread.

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
permanent vertical scrollbar steals from a `Scroll` widget's content area.
Overlay-scroller platforms (macOS, GTK, iOS) keep the default; Win32 returns
`SM_CXVSCROLL` converted to logical points. The core reserves that gutter
during layout, so backends must NOT shrink content frames themselves.

`TextMeasurer::supports_family` (default `true`) says whether the backend
renders a `FontFamily`. A backend that skips the setter for some families,
as AppKit does for families it does not know, must return `false` for them.
The core then keeps measuring with the family still on screen: the
previous one, or the system font if the widget was created with an
unsupported family. Layout and rendering therefore stay in step. The prop
is still sent, so the backend can report it. Backends that ignore families
altogether keep the default.

## Threading

Everything — `init`, `handle_event`, mutation application, measurement — on
the main thread. Backends must not touch `UiCore` from other threads.

## Protocol evolution and capabilities

These protocol types are `#[non_exhaustive]`, so variants and fields can be
added to them without breaking backends:

* enums: `Mutation`, `Event`, `Prop`, `WidgetKind`, `NativeParent`,
  `ColorValue`, `SystemColor`, `WindowBackground`, `WindowAppearance`,
  `Appearance`, `Material`, `ImageFit`, `FontFamily`, `FileDialogKind` and
  `ControlSize`;
* structs: `Capabilities` and `FileDialogOptions` (and, on the app side,
  `Style` and `Window`).

The plain value types `WidgetId`, `WindowId`, `Rect`, `Size`, `Rgba`,
`TextAlign` and `TextStyle` are not `#[non_exhaustive]`. Changing them is a
breaking change.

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
claims nothing.

## Testing backends

`cargo test -p aluminium-core` exercises the protocol against the headless
backend; read `headless.rs` to see batch application done canonically. A
native backend can be smoke-tested with the smoke hook: when
`ALUMINIUM_SMOKE_MS=<n>` is set (`n` from 1 to 2147483647, Win32's
`USER_TIMER_MAXIMUM`; other values are ignored with a warning),
`UiCore::init` also emits a `StartTimer` for `n` milliseconds, and that timer's `Tick` closes every window as if the
user had closed each one, ending in `Quit`. A backend that runs timers and
handles `Quit` therefore exits cleanly with no further support, for example
`ALUMINIUM_SMOKE_MS=500 cargo run -p counter-rs`.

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
Backends invalidate every remaining timer when their last window is torn down
and on `Quit`. Effective appearance is reported per window after initial native
window creation and thereafter only when the effective Light/Dark value changes;
per-window overrides participate in the same effective-appearance path.

`FontFamily(System|Mono)` applies to text-bearing widgets, and measurement must
use the identical family.
