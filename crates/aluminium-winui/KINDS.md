# What the kinds of the preview need to know about WinUI

Measured with `examples/kinds_probe.rs` on GitHub's `windows-2025` runners,
Windows App SDK 2.7.2.

## 1. `PasswordBox` and input methods

The field has no input method, as on the other platforms, and the backend sees to
that itself (`xaml/keep_out.rs`). It looks at the field's document, and takes its
contexts off it (`ITfDocumentMgr::Pop`), at these moments:

- the thread's text focus moves (`ITfThreadMgrEventSink::OnSetFocus`),
- a context is pushed (`OnPushContext`, inside that call),
- the field's `GotFocus`,
- the field's `PreviewKeyDown`, before the control has the key,
- the field's `PasswordChanging`, also for half a character: what came while there
  was a context is not taken.

An input method may have seen a key before the last two. Only the field with the
keyboard is looked after, and only a document of its window (one that names that
window, or one in it, or none): another window of the thread keeps its contexts. If a
context is there after `Pop`, or Windows does not answer, the field takes no typed
text from then on and says so by name on stderr; what another program sets counts
still. Accents, dead keys, AltGr, characters outside the basic plane and Ctrl+V work
without a context.

UI Automation gets the password's value pattern from our own peer, as a text field's:
it can be set while nothing blocks the field and it is enabled and shows, and never
read.

**Not tried:** no real input method has run against the finished field. The cases use
text contexts of their own (`content_probe secure`, `secure-refused`): the field has
none as it gets the focus, takes nothing that is typed into one, and refuses typed
text if one comes back. The field is not called finished before a real one was tried.

An app's write while the field has the focus puts the caret at the start.

## 2. `Surface`

Measured at 100, 150 and 200 % unless a
line says less. The box was 160 x 100 with radii of 30, 10, 40 and 0.

**Clipping and the pointer.** A child 20 larger than its parent on each side;
where it shows, where `FindElementsInHostCoordinates` finds it, and where real
presses go (100 and 150 %):

| | cuts the picture | cuts the pointer |
| --- | --- | --- |
| `Border` with a `CornerRadius` | yes, four radii | **yes**, along the arc, within half a unit |
| `UIElement.Clip` | a plain rectangle only | yes |
| composition `RectangleClip` | yes, four radii | **no**: presses go to the hidden part, outside the box too |
| composition geometric clip | yes, one radius | no |

So XAML's hit testing does not follow a composition clip, and none is needed:
a `Border` does both. Presses in a cut corner went to what is behind.

**The outline with a border.** `Border` draws the radius along the middle of
its border: the outer one is the given radius and half the border, the inner
one the given radius less half. To have our outer radius `r` with a border
`t`, give it `max(r - t / 2, 0)`. With that no pixel was off by more than 76 of 255
against the outline as computed, for borders of 1, 2, 3 and 12; without it up
to 255. A corner with a radius below `t / 2` cannot be had (read from the
rule, not tried). `BackgroundSizing="OuterBorderEdge"` puts the background
under the border, `InnerBorderEdge` leaves it out.

**The shadow** is a composition `DropShadow` on a visual of ours, in an empty
`Canvas` before the box (`SetElementChildVisual`):

- It is not cut by the box or by a plain `Canvas` around it, and is cut by a
  `Border` with a radius, as the contract wants. Presses on it go to what is
  behind.
- Its curve is a Gauss curve with a sigma of `BlurRadius / 3` (at 24: 8.0; at
  48: 16.0). Ours has a sigma of `blur / 2`, so **`BlurRadius` = 1.5 x
  `blur`**.
- Its shape comes from a mask. A filled visual with a `RectangleClip` of four
  radii, taken as a `CompositionVisualSurface`, has all four corners. Taking
  the box itself as the mask works too, but a box of a quarter's cover then
  casts a quarter of the shadow. Without a mask it is a rectangle.
- A new size has to be told to the shadow's visual and to its mask; the
  composition does not follow XAML's layout. Tried with the box as the mask.
- What it costs, in memory of the process and with one box of 160 x 100 each:
  200 boxes without a shadow 31 MB, with the box as the mask 156 MB, with a
  shape of ours 165 MB, so **about 0.65 MB for each shadow** (50 boxes: 11, 47
  and 49 MB). Making them took no time that could be told from none: under
  30 ms for 200.

**A child in a box with a border.** Put straight into a `Border` with a border
of 12 and an outer radius of 30, a child is cut to the *outer* curve: it paints
over the border in the corners (264, 604 and 1089 pixels at 100, 150 and
200 %) and takes the pointer there, from 7.25 on the diagonal where the inner
curve is at 17.27. In a second `Border` without a border, on the inner
rectangle and with the inner radius, no pixel is outside and the pointer finds
it from 17.25. The structure is therefore a `Canvas` with the shadow's host,
the `Border` that draws, and a second `Border` that cuts the children.

**What the elements cost** (private memory of
the process, on runners without a graphics card, where the pictures of the
composition lie in that memory; with a card it may be elsewhere).

30 cards of 360 x 80 with a line of text, more than an empty page:

| | MB |
| --- | --- |
| text only | 1 |
| square `Border`, fill and border of 1 | 2 |
| a second `Border` that cuts, no fill | 2 |
| rounded fill, children not cut | 12 |
| rounded fill in one `Border`, cut in a second | 13 |
| the same with four different radii | 13 |
| fill, border and children in one rounded `Border` | 19 |

- **It is the radius with a fill that costs, about 0.4 MB a card, and nothing
  else**: 60 x 40 to 360 x 320 and 100 to 200 % gave 11 to 14 MB, four radii
  cost what one does. A square one is all but free.
- The two `Border`s of our structure cost less than one that does both.
- A surface leaves out what it does not need: no shadow, no host; no border,
  one `Border` for fill and cut or, for square corners, a plain `Canvas` or
  `Border`. 200 plain `Canvas`es are 1 MB.
- **Each shadow has a mask of its own**, so about 0.5 to 0.75 MB for each is a
  known cost. Not tried: a nine-grid over a bitmap we draw ourselves, which
  needs a drawing device.

**Fading as one.** The contract wants a surface and what is in it to fade as one
picture. XAML's `Opacity`, and that of the visual, fade each part for itself. So a
surface that is half there shows a live picture of itself
(`CompositionVisualSurface`), and is hidden by its visual, not by XAML's
`Opacity`: that would hide the picture too.

- The pointer still reaches the box and a button in it: XAML's hit testing does not
  ask the visual. One picture in another is right too.
- The picture at full opacity against the element, with text: no pixel off by
  more than 1 of 255, but for a single one by 9, at 150 %.
- 30 cards of 360 x 80 that fade: 8 MB, **about 0.27 MB each**, only as long as
  the opacity is between 0 and 1.
- A `Shape` with a line over its fill fades the same way.
- What this costs a surface that never fades is one `Grid`, as the picture has to
  lie beside what it is of.

**Disabled controls and the pointer.** The contract wants a press on a disabled
control taken, and nothing done. XAML gives it to what is behind, and does not
find such a control at a place. So the content goes by the core's frames
(section 4), not by what XAML finds.

**Moves with a button down.** One counts as part of a press only if that pointer
was seen here before, with a button down, at another time: what comes up under a
held button has not been pressed.

## 3. The measuring sheet

At 100, 150 and 200 %, default and compact density, light, dark,
and an accent of our own. Sizes in logical units, in Segoe UI at 14, whose line
is 18.62 high; WinUI rounds texts up to whole pixels, so 19 at 100 and 200 %.
Theme and accent changed no size.

| | natural size | chrome round the text | least | with a text of 20 |
| --- | --- | --- | --- | --- |
| `Button`, `HyperlinkButton` | 32 high | 24 x 13, text at 12, 6 | none | 40 |
| `CheckBox` | 120 x 32 | 28 before the text, which is at 28, 5 | 120 x 32 | 32 |
| `CheckBox`, `MinWidth` 0, no text | 28 x 32, the box 20 x 20 at 0, 6 | | 0 x 32 | |
| `RadioButton` | 120 x 32 | 28 before the text, which is at 28, 6; ring 20 x 20 at 0, 6 | 120 x 0 | 33 |
| `RadioButtons` of 3 | 120 high: **8 empty above**, rows of 32, 8 between | | none | |
| `ToggleSwitch` | 154 x 40, with "On"/"Off" | | 154 x 0 | |
| `ToggleSwitch`, empty content, `MinWidth` 0 | **52 x 40**, the track 40 x 20 at 0, 10 | | none | |
| `Slider` | 32 high, 18 wide if not told | track 4 high; thumb 18, drawn 22; dot 12 | none | |
| `ProgressBar` | 3 high, 0 wide if not told | track 1 high, bar 3 | 0 x 3 | |
| `ComboBox` | 32 high, 64 wide with nothing chosen | 50 x 12, text at 12, 5.5; chevron 12 wide, ending 14 before the trailing edge | none | 39 |
| `NumberBox` | 64 x 32; with inline buttons 120 x 32, the buttons 72 of it | text at 11, 6 | none | |
| `TextBox` | 32 high | text at 11, 6 | 64 x 32 | 40 |
| `PasswordBox` | 32 high | text at 11, 6 | none | |

- **Compact** changes only `ComboBox` (24; 31 with a text of 20), `NumberBox`,
  `PasswordBox` (24) and `TextBox` (24; 32). Buttons, checkboxes, switches,
  radio buttons and sliders keep their size.
- **At 150 %** edges fall on whole pixels: `TextBox`, `PasswordBox` and
  `NumberBox` want 32.67 (24.67 compact), `ProgressBar` 3.33, `ComboBox` with a
  text of 20 38.67. All the others in the table keep their height.
- **A switch has 12 empty units after the track** even with empty content, and
  the focus ring goes round them too. Its visible edge is 0, 10, 12, 10 (left,
  top, right, bottom) inside its frame: a case for `alignment_insets`.
- A `ComboBox` without a width is as wide as what is chosen and changes when
  the list opens (75 to 64), so ours always gets the core's width. The list's
  rows are 37 high in both densities and the chosen one comes up over the
  control.
- **Overlay scroll bar**, in from the edge: at rest 4 to 6; under the pointer
  1 to 13 (0.67 to 12.67 at 150 %). The clearance has to be 13.

**The focus ring** is two bands, 2 dark outside and 1 light inside, in every
scale, and lies outside the frame by:

| | left and right | top and bottom |
| --- | --- | --- |
| `Button`, `HyperlinkButton` | 3 | 3 |
| `CheckBox`, `RadioButton` | 7 | 3 |
| `ToggleSwitch` | 7 | -2 (it goes round 30 of the 40) |
| `Slider` | 7 | 0 |
| `ComboBox` | 4 | 4, drawn by its own template: 2 dark, 2 light |

Measured in pixels, but for the slider's top, which is read from its margin and
the picture. A slider that gets the focus from the keyboard also shows its
value in a bubble above the thumb.

**Colours**, normal state, light and dark. Read from the parts of the
templates, not from pixels:

| | light | dark |
| --- | --- | --- |
| text | `#E4000000` | `#FFFFFFFF` |
| text, disabled | `#5C000000` | `#5DFFFFFF` |
| accent fill (checked, track's filled part, bar) | `#FF0067C0` | `#FF4CC2FF` |
| accent fill, disabled | `#37000000` | `#28FFFFFF` |
| on the accent (switch's knob, radio's dot) | `#FFFFFFFF` | `#FF000000` |
| outline of an unchecked box, ring or switch; slider's and bar's track | `#72000000` | `#8BFFFFFF` |
| fill of the same, unchecked | `#06000000` | `#19000000` |
| the same under the pointer / pressed | `#0F000000` / `#18000000` | `#0BFFFFFF` / `#12FFFFFF` |
| knob of a switch that is off | `#9E000000` | `#C5FFFFFF` |
| slider's thumb | `#FFFFFFFF` | `#FF454545` |
| `ComboBox`, normal / pointer / pressed | `#B3FFFFFF` / `#80F9F9F9` / `#4DF9F9F9` | `#0FFFFFFF` / `#15FFFFFF` / `#08FFFFFF` |

With another accent exactly the places of `#FF0067C0` and `#FF4CC2FF` changed,
49 of 49 in each theme, and nothing else that is not a state's transition
caught halfway.

The accent's states differ by an opacity of the brush, which the list above
does not show. On the screen (on `#F3F3F3` and `#202020`):

| | normal | pointer | pressed | disabled |
| --- | --- | --- | --- | --- |
| accent fill, light | `#0067C0` | `#1875C5` | `#3183CB` | `#BFBFBF` |
| accent fill, dark | `#4CC2FF` | `#47B2E9` | `#43A1D2` | `#434343` |
| `Button`, `ComboBox`, light | `#FBFBFB` | `#F6F6F6` | `#F5F5F5` | `#F5F5F5` |
| `Button`, `ComboBox`, dark | `#2D2D2D` | `#323232` | `#272727` | `#2A2A2A` |

That is 0.9 of the accent under the pointer and 0.8 pressed. It is the same for
an accent button, a checked box, a switch and a radio button, and of
the slider for the dot and the track's filled part, which lies over the grey
track and lets it through (`#0D6ABA` and `#1B6DB5` in light). Not read: the stops of gradients (borders of `ComboBox` and of
thumbs) and the check mark's colour.

**`Image`** (a picture of 40 x 20 pixels, from a `WriteableBitmap` and from a
file, which did the same in every case):

- Without a frame it takes 40 x 20 **units** at every scale, so at 200 % a pixel
  of the picture is two on the screen and blurred. A picture made for a scale
  needs its size divided by it.
- In a frame of 100 x 100 the element is 100 x 100 and the picture inside is
  centred: `Uniform` 100 x 50 at 0, 25; `UniformToFill` and `Fill` the whole
  frame, nothing outside it. `UniformToFill` cuts on both sides: the middle of the
  picture was well inside the frame (its exact place was not measured). These are our `Contain`, `Cover` and `Stretch`.
- A file that is not there: 0 x 0 without a frame, an empty frame with one.
  `ImageFailed` says `E_NETWORK_ERROR`, and the same for a file that is
  no picture.
- **A file's URI has the plain name in it**, not percent-encoded, also with
  spaces, `#`, `%`, accents and Chinese. A network share is
  `file://server/share/..`.
- **XAML keeps pictures by their URI.** Ours remembers date and size, and hands
  XAML the bytes when they are others.

**What the core's metrics can be set from** (proposal, `ControlSize::Regular`):

| | |
| --- | --- |
| Button | chrome 24 x (32 - line), height 32, text inset 6, centred |
| Checkbox | chrome 28 x (32 - line), `MinWidth` 0 |
| RadioGroup | a row is 32 high or the line and 6, whichever is more (33 with a text of 20): not a constant round the text; 8 between; `RadioButtons` with its margin under the header at 0, see below |
| Switch | 52 x 40, `alignment_insets` 0, 10, 12, 10 |
| Slider | height 32, least width 18 |
| ProgressBar | height 3 |
| Image | the core's frame; the natural size is the picture's pixels |
| Select | chrome 50 x (32 - line), height 32, least width 64 |
| Text, secure and number fields | height 32, least height 32, 1.33 more for each point of font size, text inset 6 |

**`RadioButtons` without the 8 units above.** They are the margin under its
header, which is there without a header too. The resource
`RadioButtonsTopHeaderMargin` set to 0 in the control's own `Resources` takes
them away: 112 high instead of 120, the first ring at 6, at 100, 150 and 200 %. The control stays WinUI's own, with its arrow keys, its one
Tab stop and its position in the set.

**Sizes of controls.** WinUI has two: the default and the compact density. In its
`generic.xaml` nothing with "Large" in its name belongs to a control; there are
only text styles. The compact one changes four kinds and no button. So `Small`
and `Large` have nothing of WinUI's behind them.
What was decided (2026-12-31): `control_sizes` stays unclaimed, the tier gets
`Capabilities::native_controls_preferred`, and an app that asks for `Small` or
`Large` gets WinUI's own size: no refusal, no line in the log.

## 4. The first seven kinds (`src/kinds/`)

Tested on the runner in the proof's own window, with real mouse and keyboard
input: `kinds_probe first`, `second` and `third`.

- None tells the core of a value the core wrote, also where XAML raises its
  event from inside the setter, or shortens a value to a range.
- `Slider`: the steps are the core's (`snap_to_step`, `next_step`), because
  WinUI's differ where the last step is shorter or the value lies between two,
  and WinUI counts them from zero, not from the minimum (its `GetClosestStep`).
  So the control knows no steps: it moves on a grid of about a
  millionth of its range, and what that means is worked out once, by the core's
  rule. The grid is a power of two, so halfway between two steps stays halfway:
  in the middle of 1 to 22 WinUI says 11.5, where a grid of a ten-thousandth of
  the range gives 11.4996 and one of a millionth 11.499999. Only what is nearer
  to halfway than half a millionth, far below a pixel, may go to the other step. An arrow starts
  where the thumb is, also when the app's value is outside of the range. The arrow
  keys never reach it. A value that comes while an arrow is held is taken as it is.
  A drag, arrows, Home, End and a value set by a UI Automation client all come out on
  them, each step reported once. A client's value outside the range is refused:
  no change, no report.
- `Select`: an arrow in the open list is no choice yet, space and
  Enter are, with one report; Escape puts the choice back and reports nothing. The
  window hears neither key from the open list, neither as a key nor as a button's
  accelerator. In the closed one an arrow chooses at once, Escape reaches the
  window, and **Enter opens the list**, so that a default button does not get it.
- `RadioGroup`: for another program it is a group with its own name, and its rows
  have their places in the set (1 to 3 of 3). Tab enters at the choice, chooses
  nothing, and leaves with the next Tab.
- `Label`: `TextBlock` cuts only at the end. For `Truncation::Middle` a second
  `TextBlock`, not in the window, measures parts of the text until the longest
  start and end are found that fit with an ellipsis; again for each new width,
  text or font. Only for one line; of several the last one is cut at its end.
  UI Automation calls the label by its whole text, or by what the app says.
  What is selected of a cut one is copied as the same part of the whole text;
  over the ellipsis, with all that was left out. `TextBlock` has no
  `CopyingToClipboard`, unlike `TextBox`, so Ctrl+C, Ctrl+Insert and the menu
  are ours as long as the label is cut, and the selection's bar for touch is off.
  A selection that another program makes behind a dialog is put back at once.
- `FontFamily` and `Figures` of a control of XAML's (`content_probe kinds-fonts`) are set
  on the control, and its texts have them from there. A kind that draws its own text
  keeps its font (`LogView`: the one with fixed width): no app fails for a font.
  A field of XAML's does not heed the figures. It may keep a font's file open until
  the program ends.
- Fonts of a `Label` (`xaml/fonts.rs`; the measurer uses the same): a face of the
  app's own is asked for by an address among XAML's resources that nobody has. The
  resource manager then asks us, and gets the path of a file with the registered
  bytes, which is there as long as a text or the measurer uses the face. An address
  is not used twice. The text gets the weight of the face, not the one asked for:
  XAML would thicken a lighter face. An address with no such font draws in the system's.
  A face whose file cannot be written (a full disk, say) is drawn in the system's font
  until the program starts again: that is not tried twice.
- `Image` has the role the app gives it for UI Automation, by its annotations; it does
  nothing when it is a button. A file that cannot be opened shows nothing. XAML by
  itself would show it as it remembers it.
- `ProgressBar`: 3 high, in the middle of a higher frame (45 to 47 in a frame of 12
  from 40).
- Only `Checkbox` and `RadioGroup` have a text size in the API.
- A synthetic drag needs `SendInput` with the place in it: XAML does not follow
  `SetCursorPos` while a button is down.

**Behind a dialog** (`content_probe late`, `behind`):

- **What waits in the queue is asked again in its turn.** One input can do two
  things, and the app's answer to the first can be a dialog: the second is not told
  then, and the control shows what the core knows. The dialog counts from when
  the app asks for it, as it comes on the screen only when the queue is empty.
  So it is with an input method's draft, and with its end if the core has heard
  of no draft: that may come of the dialog, and so after it. While it composes,
  nothing is written into the field. A draft that the core has heard of always
  gets its end.
- **A press or a drag ends.** XAML goes on with both when the window is disabled, so
  the content takes the pointer from whatever holds it when another window is
  active.

**Behind a dialog that the core draws** in the window (`Prop::Modal`; `content_probe
modal`, `content/modals.rs`):

- **The window itself has the keyboard** while what had it is behind: XAML keeps its
  focused element, and would give it what an input method or a program types. For the
  core that widget has the focus still, and it has it again afterwards, with its
  selection, if nothing in the dialog had it.
- **Nothing behind it does anything,** by a key, the pointer, a menu or UI Automation:
  the peers say that it is disabled, and it does not turn grey. Tab goes round in
  the dialog.
- **As it comes,** a press and a drag end, an open list closes, and a draft in a
  `TextInput`, a `TextArea` or a `NumberInput` is cancelled. What was typed into a
  `NumberInput` before that draft is taken, as the contract says
  (`content_probe number-dialog`).

**In the shell's windows** (`content_probe kinds`, `drop`, `open`, `rows-change`,
`rows-keys`, `rows-stay`, `close-open`, `kinds-looks`):

- Every kind is one Tab stop, the group of radio buttons too, both ways. Return on
  a checkbox, a switch, a group or a slider is the default button's.
- UI Automation's rectangle of a `ComboBox` is 4 larger on each side than its
  frame: the highlight in WinUI's template, which has a margin of -4.
- WinUI gives a control the focus that another program toggles, sets or selects.
- An open list goes along when the window moves.
- **New items must not lose the focus.** Clearing the items of an open list gives it
  to the window's first control, so `Select` closes the list and takes the focus
  first. `RadioGroup` keeps its rows and changes their texts. When the row with the
  focus goes, the group gives it to its first row; ours lets the group's layout run and then focuses the
  chosen row.

**`Surface` and `Shape`** (`content_probe surface`, `surface-ends`, `surface-off`,
`surface-looks`, `surface-fade`, `surface-gone`, `surface-keys`, `surface-ring`,
`surface-through`, `surface-states`, `surface-told`, `surface-pickers`,
`surface-scroll`, `surface-split`, `shape-looks`, `surface-tree`):

- What they tell of the pointer goes through the content's one queue, as the
  other kinds' events do. A press ends with `Cancel` when another window comes
  or the surface is hidden, and with nothing when it is taken away.
- A move and a press that come in the same moment are told as the press alone:
  Windows makes one event of them, with the button down.
- **Whose a press is, the content says**, by the contract's rule and the core's
  frames (`content/pointer.rs`): the topmost widget that takes one. XAML gives a
  press to the topmost thing it draws and from there to its parents, so it never
  reaches a sibling behind. What takes no press (a label, a picture, a surface
  that only wants the hover or a cursor) lets it through to a surface or shape
  behind it, and so do moves. A control of XAML's behind it does not get it, as on
  Win32: nothing can press it but XAML.
- The hover goes the same way: a surface behind a label hears that the pointer
  came and left, and nothing as it goes from the one to the other.
- **What is hovered, the content says too** (`content/hover.rs`, `content_probe
  hover-still` and the others of that name): what the pointer is over by the core's
  frames, against what was told. What starts together is told from the outside in, as
  by the other backends. A view that goes, comes or moves under a pointer that rests,
  and a sibling, an overlay or a dialog over it, count at once, both ways.
- Of another program's window over a resting pointer, of our window moved from under
  it, of a menu, an open list and the end of an alert, XAML tells with the next move;
  of scrolling, when it has come to rest. So the content looks every 50 ms while the
  mouse hovers something, as the Win32 backend does, and never otherwise: a hover ends
  at once then. It comes back with the next move.
- XAML repeats the last event of the pointer as what it shows changes, also while the
  window is blocked or covered, and the one that the pointer came from may be late
  with its last. So an event of the mouse only says that it is time to look: what is
  hovered is what the cursor is on, in whichever of our windows (`hover-window`), and
  nothing under another program's. A finger is not where the cursor is, and is not
  looked for.
- Nothing behind the topmost dialog that the core draws is hovered, wherever the
  pointer and the dialog are (`hover-modal`): what was ends as the dialog comes, and is
  back as it goes, with no move.
- **Under an open menu the wheel turns nothing** (`content/wheel.rs`, `menu-wheel`).
  XAML's controls get the pointer there too, and a `ScrollViewer`, a number box or a
  closed list acts once the turn has reached it. So the outermost part inside each of
  them takes the turn while a menu is open. They still light up, and a page still scrolls:
  it has no such part.
- **The focus ring** is ours (`content/ring.rs`, `kinds/ring.rs`): where the core
  has it, in the theme's colours, over all else in the surface. XAML's own would go
  round the frame only, and a panel with round corners cuts its shadow. It shows
  while the keyboard is used, which Windows keeps for each window; a press hides
  it, which the content has to say, as the shell never sees a press on the island.
  A focused list shows it on its row.
- For assistive technology a surface that can be clicked is a button, with the
  text in it as its name, unless the app says otherwise. It can be pressed from
  there; a disabled one refuses, as one that is not enabled.
- **A drawn control says its state** as the control its role names
  (`kinds/states.rs`, `xaml/panel/patterns.rs`): `Toggle` for a checkbox and a
  switch, which are not pressed; `SelectionItem` for a row, a radio button and
  whatever was told that it is selected; `RangeValue`, with `Value` for the words;
  `Value`, read only, for a drop-down and for a group's text. The options of a
  drawn radio group are elements of their own in a `Selection`. A value that a
  client sets reaches the core as `AccessibilityAdjusted` where there is an
  `AccessibilityRange`, as of a drawn slider; else it is refused. Not told: which
  list a row belongs to (`SelectionContainer` is empty).
- **A control of XAML's that is one of several** (`AccessibilitySelected`; `content_probe
  kinds-says`) has `SelectionItem` from its peer of ours, and the client hears a change.
  To select a button is to press it; of another control it is refused. What has no
  peer of ours does not say so: a label, an image, a group of radio buttons.
- **What is at a place** (`content_probe at-point`, `at-point-plain` for Win32). WinUI
  looks for the peer under a point among the children of the one above it. So a peer
  of ours names as its children the peers of ours that stand in for a control's, and
  not the control's own: a client gets the same element from a point, from a search,
  with the focus and by its neighbours. `tree-ends`: they end with their controls. `going-buttons`,
  `going-page`, `going-hidden` and `going-scrolled`: controls that come and go while
  another program listens.
- **The name of a `ProgressBar` is the app's.** WinUI puts its word for busy before it
  while the bar has no value. Without a name from the app that word is the name.
- **What the app offers of a surface** (`AccessibilityActions`, `content_probe
  rows-asked`): a press by `Invoke`, and `SelectionItem` with what it selects, adds
  and takes away. What is not offered is refused, as on Win32; nothing but the
  event comes of the rest, and what is late or not offered any more by its turn is
  dropped. A row that is given the focus hands it to its list.
- `Material` has no effect: the background is all there is.

## 5. `TextInput` and `Scroll`

Tested by `content_probe text`, `text-compose`, `text-given-back`, `scroll`, `scroll-start`,
`scroll-focus`, `scroll-field` and `behind`, and by `kinds_probe text`.

- **What gets the focus is scrolled into view**, the least way, from Tab (XAML does it)
  and from the app (the content does it). What is in view already stays where it is,
  and so does what the user holds a press on.
- **Each edit is told in its place.** `TextChanging` comes in the call that
  changes the text, also for a write by UI Automation, so that an edit stands in
  the queue before what the user does next, in this field or another one.
  `TextChanged` comes in a later turn and is not used. Where XAML makes one
  change of several keys, the app hears of one edit.
- **What XAML makes of a write is no edit**: a field with one line cuts a text that
  has more, and the app keeps its own.
- **A write that crosses an edit is not applied**: one that comes while edits
  wait in the queue, while an input method composes, or while the field has half
  a character (an emoji is two units, and may come in two key presses). The last
  edit says so in its turn (`discarded_text`), and the core writes again.
- **The end of a composition has its place in the queue, and its text later.**
  `TextCompositionEnded` comes with the last draft in the field, also when it
  was cancelled or another text was chosen. The next change, or the end's own
  turn, settles it, as one edit: it was cancelled if its last draft is empty, or
  if the text is then the one from before without what was selected. The whole
  text from before, with what was selected, is a choice of the user's that
  happens to be the same. A write by UI Automation and a command of the Edit menu
  settle it before they change anything: they are edits of their own, also back
  to the text from before. A key or a paste into the field is not told apart so,
  but comes in a turn after the end's.
- **A field that loses the focus ends its composition**, whichever comes first,
  that or XAML's event. An end without a start does nothing.
- **`composing` answers for the field with the focus** only.
- **The field's value** is given to UI Automation by our own peer. It refuses a
  write while a dialog blocks the window, holds the field weakly, and refuses
  everything once the field is gone.
- **Wishes to show a widget** are carried out in the order they were made. One
  that waits for its view to be loaded is void in each view that a later one has
  moved.
- **A `TextInput` or `SecureInput` is shown by our rule**, no further than it takes,
  when XAML asks for it (`BringIntoViewRequested`): after the focus, by Tab too, and
  for an edit. In a cell, the table scrolls too: up and down to the whole row, as
  Tab does, and sideways to the field. One that is wider than the table's view fills
  it, with the part that XAML names, about the caret, in view. A `TextArea` and a
  `NumberInput` are left to XAML, and a table does not scroll sideways for them.
- Without its box (`Borderless`) the field keeps the width of its border, so that
  the text stays in its place, and its colours are transparent.
- **In a box that the core draws** (`FieldChrome`) a field has no box either, and no
  room beside its text: the box has that. Above and under the text it has as much as
  ever. WinUI's button for clearing the text is left out there, so a search field has
  one, its own. That of a password, for looking at it, stays.
- `ScrollViewer` puts content that is smaller than the view in its middle; ours is
  at the top left.

## 6. For docs/WINUI.md: restrictions of the preview

- A surface with round corners and a background costs about 0.4 MB while it is
  on screen, a shadow 0.5 to 0.75 MB more; square surfaces cost next to nothing.
  Thirty rounded cards: 13 MB. Measured on machines without a graphics card,
  where that memory is the process's own; with a card, part of it may lie there.
- A surface that fades has a picture of itself for as long as it is half there: about
  0.27 MB for 360 x 80, by its area.
- `ControlSize` has no effect: controls have WinUI's own size.
- Enter on a closed drop-down list opens it, as WinUI has it, and does not reach the
  window's default button.
- A picture's file that is written again shows when `Source` is set again, if its
  date or its size is another. With the same size and the same date the old
  picture stays.
- A label that is cut in the middle has its whole text as its name for UI
  Automation, but the text pattern gives what it shows: a screen reader that
  goes through the pattern reads the shortened text, with the ellipsis.
  `TextBlock` answers for it by itself.
- In a password field an app's write puts the caret at the start (section 1).
- Text services (input methods) are kept out of password fields (section 1).

## 7. `NumberInput`

- **The steps are ours**, as the contract has a step go on from what the app makes of
  a number that was typed. The control's `SmallChange` and `LargeChange` are 0. An
  arrow, a key or the wheel tells what was typed, and queues an
  `AccessibilityAdjusted` with the number of steps, which nobody else hears of: as
  its turn comes `Control::stepped` makes a value of it, from the one the core has
  then. If the app's answer was held back for a later value of the user's, it goes
  on from that answer (`UntoldValues::owed`). It starts inside the range of its turn,
  also if the value was told as it was given before a new range came. If a dialog
  came in between, or the field is hidden or disabled by then, there is no step. UI
  Automation is told the app's step and ten times that.
- **What was typed is told before the focus** (`Control::leaving`): the control's own
  look at its text comes later than ours, and finds nothing to do.
- **A value of another program's** counts at once, also in the text part and while an
  input method composes there; the draft does not then, nor what the app wrote during
  it before that. It is told unless the core takes the field to have it already: the
  control itself says nothing of a number that it still has.
- **The parts have no place without the field**: another program may keep the arrow of
  a field that has left the window. Our peer of a part then answers no question about
  what it is in (`OurPeer::has_left`).
- **What the app writes during a composition** shows after it, if the composition
  changed nothing; otherwise what it left counts as typed.
- Numbers are read and written by a formatter of ours, as plain decimals in every
  country.

## 8. What another program keeps

A program that works a window by UI Automation may keep an action, and use it when
the user could not: the widget, or what it is in, is hidden or gone, it is disabled,
or a dialog blocks its window. All kinds ask the same question then (`Tell::usable`),
from the peer that stands for the control (`xaml/usable.rs`), and refuse. Cases:
`content_probe kept-actions`, `kept-clear`, `fields-kept`, `behind`.

Parts that such a program finds in our kinds, by the raw view of the tree:

| Kind | Parts with an action | Who answers |
| --- | --- | --- |
| `Select` | the rows of its list | our peer; it also asks whether the list is enabled. A row stands for its text: after the app changed the list it refuses, or chooses that text wherever it is now, and never another |
| `RadioGroup` | the rows | our peer. A row stands for its place, and says its new name if the app changes it; one that the app took away refuses |
| `TextInput`, `NumberInput` | the button that clears it, while the user types | our peer |
| `TextArea` | its scrolling | WinUI's, by what is measured: the peer that stands for the control is asked for its tree, and not for this |
| `NumberInput` | the text part, the arrows | our peer |
| `Scroll` | the scroll bar's buttons | WinUI's |
| `Slider`, `Switch` | none: the thumb has no action | |

The scroll bar's buttons, the scrolling of a `TextArea`, and the wish to bring something into view, which every
text has, scroll also behind a dialog. The app hears nothing of that, and nothing but
the place changes.

## 9. `TextArea`

The same kind as `TextInput` (`kinds/text_input.rs`), with what section 5 says of
edits, writes and compositions. Tested by `content_probe area-text`, `area-keys`,
`area-tab`, `area-tab-dialog`, `area-tab-sheet`, `area-tab-popover`,
`area-tab-above`, `area-writes`, `area-dialog`, `area-kept`, `area-scroll` and
`area-looks`, on GitHub's runners with Windows App SDK 2.7.2; an input method there is one of
the tests' own.

- **Ends of lines** (`kinds/lines.rs`). The app has `\n`, the field `\r`. CRLF, a
  lone `\r` and U+2029, written, pasted or set by another program, are one `\n` for
  the app. U+2028 is U+000B in the field and U+2028 again for the app, and so is a
  U+000B of the app's own. XAML makes its own of
  what it is given; only what comes back is changed. Each is one unit on either side, so a caret counts the
  same in both, also after an emoji, which is two.
- **What is typed over a selection that ends with a line's end keeps that end**,
  in the field and for a draft. So a cancelled draft may leave the text with that end
  or without it, and both count as the cancellation.
- **Return** is the field's, alone or with Shift. With Control a shortcut has it
  first; with none, Control, Control+Shift and Alt type a line too.
- **Tab** goes by `TextTabKey::press`: before XAML has the key, and where it leaves
  the field after the shortcuts, by our own step of the focus. A tab that is typed
  can be undone. With a composition open the key is XAML's: if the input method
  leaves it, the draft ends, is told, and the focus moves on.
- **The bar** comes over the text (`Auto` and `Overlay`); `Classic` is `Auto`. A change
  after the field is made is followed and shows the same bar.
- **The wheel** scrolls the field, and once that is at its end the view around it.
- **A write of another text** keeps the caret in its place as far as the text goes,
  and the view goes back to the caret.
- **200,000 characters**, one reading each on a runner: written and settled in about
  1.0 s; ten letters typed at the end in about 0.9 s, 0.15 s of which are the test's
  own pauses; one letter at the start in about 0.45 s. All with the test's reading of
  the whole text by UI Automation in it, so the field alone takes less. There is no
  limit.

## 10. `LogView`

Ours: `kinds/log_view.rs` is the view, `kinds/log_lines.rs` the lines and the rows they
take (plain data, tested on every host), and `kinds/drawn_text.rs` the blocks that draw
text in rows and columns. Tested by `content_probe log`, `log-wrap`, `log-sideways`,
`log-wide`, `log-select`, `log-select-keys`, `log-dialog`, `log-read`, `log-read-wide` and
`log-million`, and by `kinds_probe log-places`, `log-change`, `log` and `log-long`, which measure.

- **Why not a text control.** A log has many lines, and one line in and one out should
  take less than 5 ms of the UI thread with 10,000 of them. That is another task than a
  text control's, which has all its text laid out. Ours takes about 1.5 ms on GitHub's
  runners, wrapped or not, and 1 to 2 ms with 100,000 lines. The probe fails at 5 ms.
- **The rows** are `TextBlock`s in a `Canvas` that does not scroll. Each is placed from
  the top of the view, and one that shows the same row as before only moves.
- **The `ScrollViewer`** lies over them and scrolls nothing but an empty `Canvas` of the
  text's size. It gives the wheel, touch and the bars. The place of the text is the
  model's: what the user scrolls is taken as a distance, and the `ScrollViewer` is put to
  the model's place after each change, but not while the user scrolls.
- **The end** counts as reached also if lines came while the user was on the way down.
- **Heights** are counted in columns. Only a character outside ASCII is measured, once,
  when its line comes into view. As long as one width in a line is a guess, all its rows
  are counted with guesses.
- **A long line** keeps where its rows begin, and places in between if it is one row.
  With one of 1 MB, wrapped or not, a step inside it or a line after it takes 1 to 6 ms.
  The first look at characters that have to be measured goes through the whole line
  once. Text that is added to a line goes on from the last place that it cannot change:
  a hundred pieces of 10 bytes take 0.6 ms in a line of 1 MB, as in a short one.
- **Lines that the cap would take at once** are counted and not laid out.
- **A change shows at the end of its batch** (`Control::settle`), however many lines and
  settings came in it.
- **The selection** (`kinds/log_lines/selecting.rs`) is kept as places in the text, so it
  stays on it while lines come and go. Two clicks take a word, as in a cell grid, three a
  line, and a drag goes on in the same way. Past an edge a drag scrolls, the farther the
  faster. While the button is down the view of a log that follows stands still.
- **What is copied** is the lines as they came, with CRLF, however many rows each has.
  With Ctrl+C, Ctrl+Insert, the Edit menu, or the log's own menu, which has Select All
  too. That menu stays away where the app has one for the log
  (`Prop::ContextMenu`), and while the log is disabled.
- **A dialog** over the window ends a press that is held. A disabled log does nothing for
  the user, has no menu, and ends a press too; no app can disable one yet.
- **The selected part of a row** is a block of its own, as it has another colour. What
  marks it lies under the text.
- **Screen readers** get the `Text`, `Scroll` and `Value` patterns from the panel's peer
  (`xaml/panel/reading.rs`), for the whole log and not only the rows in view. How a range
  moves is `aluminium_windows::text_ranges`, as in a cell grid. A range keeps places in
  the text, so it stays on it. A line is one of the log's, however many rows it has;
  elsewhere in Windows a line is a row and a paragraph the whole line, which is still
  to come here.
  Without a selection the caret is where one would begin: at the end of a log that
  follows, else at the top of the view.
- **New lines are not announced.** One event for each batch tells that the text changed;
  the log is no live region. An app that wants a line to be said announces it.
- **The focus ring** is the one of a `Surface` (`content/ring.rs`): it comes with a key
  and goes with a press.
- **The font** is Cascadia Mono, or Consolas where that is not there. Each row has the
  same height, in whole points, also with characters of another font in it.

## 11. `DatePicker` in the page

`kinds/calendar.rs`, WinUI's `CalendarView` with one day chosen. Tested by
`content_probe calendar`, `calendar-limits`, `calendar-dialog`, `calendar-writes`,
`calendar-told`, `calendar-ends`, `calendar-more` and `calendar-looks`. Beside the
runners' own settings the cases ran in Tokyo's zone and in those of UTC+14 and UTC-12,
with the regions de-DE, en-GB and fr-CA, at 125 % and at 150 %. With ar-SA the days run
from right to left, so there the cases' own arrow keys go the other way.

- **The fields stay drawn** (`Capabilities::date_picker` is off). WinUI's
  `CalendarDatePicker` cannot be typed in, and its `TimePicker` has no seconds. Ours
  has both, so we keep it.
- **The size** is 300 x 352, which shows six weeks whole. It is the least size too, in
  the metrics, also where the app asks for a smaller width. What has less room cuts it.
- **The names of the week's days** wrap in a width that is given. They are told not to,
  once the template is there.
- **The chosen day** gets no click (`IsTapEnabled`), and Return and Space on a day are
  ours: in the control either would take the choice away. So nobody hears that the day
  went off, not by UI Automation either. If a press began on a day before the app chose
  that day, the choice is put back.
- **A press** on a day gives it the focus, not only the click that follows: the core
  hears of the focus before it hears of the choice.
- **Return** chooses the day with the focus if it is another one, tells `Submitted`, and
  goes on to the default button. On the month's name, on the arrows and on a month or a
  year it is the control's.
- **Limits** are blacked-out days, not the control's own limits: it has no days outside
  those, and could not show a chosen one there. The control's own are the years 1 to
  9999. The chosen day is never blacked out.
- **Moments and days.** WinRT has moments, and the control shows them in the user's zone.
  We give it the noon of a day there, and read nothing but the day. The time of day is
  the one the core gave.
- **The language** and the first day of the week are those of the user's region, as for
  the drawn calendar, and change with it. The calendar is always the Gregorian one.
- **UI Automation.** No class of ours can derive from the peers of the calendar and its
  days, so ours ask those for what they are (`OurPeer::through`). Each day has its whole
  date for a name, in the user's language. It can be chosen while nothing blocks the
  calendar, it is enabled and shows, and the limits have the day. The calendar's value is
  the date in words.

**Open:** a real screen reader, touch, a window that is laid out from right to left, and
whether the day that is marked as today changes at midnight or with the zone. Behind a
dialog UI Automation can still open a month or a year in the overview, as those have no
peer of ours. That shows other days and chooses none.

## 12. `WebView`

WinUI's `WebView2` control, in a panel of ours. `kinds/web_view.rs` is where the page is
shown, `content/web.rs` goes between it and the rules, which are
`aluminium_windows::web_view`'s. Tested by `content_probe web`, `web-ask`, `web-fails`,
`web-place`, `web-keys`, `web-keys-page`, `web-close`, `web-close-page`, `web-f6`, `web-f6-alone` and `web-f6-dialog`, with pages in files and no network.

- **One set of rules.** What starts when, who decides about a navigation, which page may
  send messages, how often a page is loaded again: Win32's code does that here too. It
  knows a page's host by two traits, `PageHost` and `Controller`. Win32's own window for
  a page is `web_host.rs`.
- **The rules listen to the page's own object** and not to the control's events: its calls
  come from the message loop, so the core can be asked at once while the page waits.
- **Starting.** The control is in the tree before it is asked for its page. All web
  views of a process share one environment, in the same folder as on Win32.
- **When the browser ends** there is a new control in the panel, as a control goes with
  one page. The panel holds the focus until the new page is there and then gives it
  back, so the next key does not go to another widget, and the app hears of no change.
  `WebPlace` follows `GotFocus` and `LostFocus` for that: the focus can have left before
  the rules hear of the end, but the event comes a turn later.
- **Keys.** The window sees each key before the page does (`offer`). `page_owns` says
  what stays the page's: what a `TextArea` would use, Space and Return. The others go to
  the shortcuts first. No key comes back from a page unused, so F10 and Alt with a
  letter go to the menu bar at once (`MenuKeys::page_key`), and no letter is typed.
  F6 goes to the toolbar, or else where Tab goes from the page (`walk`); the page has
  it if nothing else in the window can have the focus (`Window::has_more_than`).
- **Tab** goes through the page and out at its end, in both directions.
- **Screen readers.** The role is `WebArea`, on the panel. The browser's window is
  beside XAML's in the tree, so the panel says that there is nothing in it
  (`Parts::is_elsewhere`): in both places, a search would not go on after the page,
  and a walk backwards would have no end. `Window::input_first` keeps XAML's window
  before the page's, each time a document begins and ends its loading. `web-tree`
  searches and walks a window with two pages, and `web-tree-plain` Win32's.
- **Hidden** pages rest: the control is told, and not only the panel.
- **The Edit menu's commands** go to the page that has the keyboard as they are
  picked, as on Win32 (`web_view::edit`, `content_probe web-edit`).

## 13. `CellGrid`

Ours: `kinds/cell_grid.rs` is the view, `content/cells.rs` its place in the window, and
`xaml/composing.rs` the text that input methods write into. Tested by `content_probe
cells`, `cells-keys`, `cells-compose`, `cells-read`, `cells-dialog` and `cells-flood`.

- **The rows are Win32's.** `aluminium_windows::cell_rows` draws them, into memory and not
  into a window, so a cell looks the same with both backends. Each row of the screen is an
  `Image` whose picture has a pixel for each pixel. A patch draws and hands over only the
  rows it changed, and a shift moves the pictures of the others.
- **Scrolling** is the one of `LogView` (`kinds/roller.rs`): a `ScrollViewer` over the view
  that scrolls an empty `Canvas`. The place is kept as a line and a part of one. The core's
  first line is obeyed, unless the view is on a part of that line, or the user scrolled and
  the core has not heard of it yet. At most one `CellScrolled` waits in the queue, and says
  where the view is when its turn comes.
- **Typed text** comes from the keyboard layout, asked before XAML sees the key
  (`aluminium_windows::typed`). What is no text goes to the core as a key. An accent that
  waits for its letter is drawn at the cursor.
- **Input methods** write into a document of the Text Services Framework that is the
  grid's own, as XAML has none for a panel. It has the text focus while the grid has the
  keyboard and takes text, and each turn sees to that. What is finished is told as the edit
  ends, so a key that follows comes after it, and is taken out of the document later. What
  is being composed is drawn at the cursor. It is dropped when the focus leaves, a dialog
  comes, or the grid takes no text any more.
- **No focus ring:** the cursor says where the keyboard is, filled or hollow.
- **The pointer** is told from the first line's edge, as the core counts. A finger only
  scrolls. The right button brings the focus, and the menu if there is one.
- **Screen readers** get a `Document` with the patterns of a `LogView`
  (`xaml/panel/reading.rs`). The rows' pictures are not in their tree.
- **The Edit menu's** copy, paste and select all are the grid's keys for them, as on
  Win32 (`Edit::in_cells`, `content_probe cells-edit`).

## 14. `Table` and `List`

Ours: `kinds/table/mod.rs` is the view, `kinds/table/plan.rs` what it shows where (plain
data, tested on every host), `kinds/table/parts.rs` the XAML parts that are used again and
again, `kinds/table/input.rs` what the user does with the rows, `kinds/table/head.rs` what
they do with the header (its sums are in `kinds/table/columns.rs`), `kinds/table/hosts.rs` the controls in cells,
`kinds/table/assist.rs` what assistive technology has of it, and `content/tables.rs` asks
the core for rows. Tested by `content_probe table`, `table-heights`, `table-list`,
`table-fling`, `table-looks`, `table-press`, `table-busy`, `table-keys`, `table-menu`,
`table-touch`, `table-through`, `table-rings`, `table-header`, `table-header-more`, `table-header-keys`,
`table-sideways`, `table-header-looks`, `table-cells`, `table-cells-touch`, `table-cells-tab`,
`table-cells-kept`, `table-cells-slider`, `table-cells-looks`, `table-assist`, `table-assist-cells`,
`table-assist-press`, `table-assist-far`, `table-assist-asks`, `table-assist-list` and `going-table`. Ten of them are there with `-plain` too: the same with
the drawn table of Windows, which has to answer alike.

- **Why not a list control.** The core knows the rows, which are chosen, and how high
  each is; it gives the rows in view and a few around them, and keeps the topmost one in
  place when something above it changes. That is `aluminium_core::rows::TableState`, which
  the drawn table of Windows has too. What both do alike is in
  `aluminium_windows::table_rules`.
- **Parts.** Only rows in view have any. A part that is free is taken for the next row,
  and one is written only where it is another than before. In a trial
  on a runner 28 rows of 4 texts took 0.3 ms in the middle and 3.1 ms at most.
- **Scrolling** is `kinds/roller.rs`, as in the log and the cell grid: WinUI's `ScrollViewer` scrolls
  nothing, and the view is put where the state says.
- **No row without its texts.** When the user scrolls to rows that are not there yet, the
  table shows them in the turn that brings them, which follows at once. `table-fling`
  counts the frames: 50 notches of the wheel at once, a wheel turned fast, a finger that
  flings, and jumps by the app and by another program have no blank row, and are never
  more than one frame behind.
- **A press** is the surfaces' (`kinds/pointer.rs`): one in a window, and the topmost widget's
  alone. Released on the row that was pressed it is a click, which is queued and decided when
  its turn comes: a row that the app took away meanwhile is not clicked, and a dialog that came
  ends it. Until then nothing is selected in the view either, so it and the core never differ.
  The user may click again before that turn, so each click is kept with its own row and keys
  (`TableState::keep_click`).
- **A finger** scrolls. Only its tap is a click, at the end of it (`Tapped` and `DoubleTapped`,
  at the root of the window, as one of them goes to whatever XAML finds there).
- **Keys** go by the core's table of them (`TableState::key`), before XAML has them. One that
  is used ends what the wheel began, or that would take the row out of view again.
- **Controls in cells** are widgets in a `Canvas` for each cell, in one layer over what
  scrolls the rows, cut under the header. Between them nothing is there, so a press finds the
  row. They move with the rows, and one whose row is out of view stays loaded and shown, in
  its place: it keeps the focus and what is typed. The wheel over one goes to the rows. A
  finger that begins on one does not scroll them, as in the drawn table of Windows.
- **Tab** goes from the rows to the controls of the row that the arrow keys move from, and then
  out of the table. If that row is not in view it is the first row in view that has some. If no
  row has the arrow keys, all controls in view get their turn. Tab to one brings its row into view.
- **A slider that is held** in a cell holds its row (`Event::RowHeld`), however far the table
  scrolls. When the app takes a row away whose control has the focus, the table gets it.
- **The focus ring** is round the row that the keyboard moves from (`table_rules::ring_row`), or
  round the table if not all of that row is in view. It moves with the rows between two turns.
  In WinUI's look it is round the row's fill, and clear of the mark of a selected row.
- **The menu** is asked for with the row under the pointer, or by the keyboard with the row that
  it moves from (`RowMenuRequested`); the core says what it acts on.
- **The header** asks, and the core answers with a new model: until then nothing of it is
  another here. A click on a title that sorts is a `SortRequested`. The edge after a column is
  dragged to another width, which the core hears with each move (`ColumnResized`), and two clicks
  on it fit the column to the rows that are there. With `reorderable_columns` a title can be
  dragged, and a line shows where it would go (`ColumnMoved`). Where an edge is, and how far it
  goes, is in `aluminium_windows::table_rules`. A finger does the same there as the mouse.
- **The header's keys** are those of `docs/design/WAVE6.md` 3.5: if a column sorts, Tab comes to
  the header first and then to the rows. Left and Right go from title to title, which are scrolled
  into view, and Space or Return sorts. The ring is round the title then.
- **For assistive technology** it is a data grid with a header, or a list, and the rows in view
  with their cells. What it reads and may do is in `aluminium_windows::table_reading`, which the
  drawn table of Windows has too. None of these parts has an element of XAML's, so each has a peer
  of ours of its own, which stays with its row while others come and go.
- **A row that is not in view** can be found by its number or name, read, selected and scrolled to.
  The core builds it in the middle of the call (`Shell::between_turns`): only between two turns,
  and no handler of the app runs, only what builds its rows. What the app's rows ask for meanwhile,
  a dialog or other rows, comes with the answer, and the call goes on with what is there then. In
  the middle of a turn, or if XAML asks by itself, the row's last words are the answer, and the row
  comes in a turn.
- **The press of a row** is offered if the app opens rows (`AccessibilityActions` with `PRESS`).
  The answer does not wait for the app. The press is queued as a click is, and at its turn the
  core is told (`RowPressed`) of the row where it is then, unless it is gone or disabled, or a
  dialog came. The core does the rest: the focus, the selection, and the app's `on_activate`.
  A control in a cell has its own press, which is none of the row.
- **The controls in a cell** are found in it, by their place, by a search and by the way up from
  them. The cell's `Canvas` is in a panel whose peer hands on to that of the cell, or in a list to
  that of the row.
- **Sideways**, columns that are wider than the view scroll with the wheel, a finger, the bar, and
  Left and Right in the rows. The header goes with them.
- **The look.** With the Windows theme it has WinUI's own colours: the card, and those of
  a `ListView`'s rows, through `{ThemeResource}`, so they change with the system's. The core
  says so by sending no `TableLook`, as `PlatformMetrics::own_table_look` asks for. If the app
  has another theme, changed a table's colours, or asks for `ControlStyle::Themed`, the
  core sends one, and all of it is used.
- **High contrast** has WinUI's colours for it. `HighContrastAdjustment` is off, as in
  WinUI's own rows: with it there would be a plate behind each text.
- **The columns** end 13 before the edge, where the scroll bar begins at its widest, also
  while there is none.
