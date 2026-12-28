# Polish contract: focus rings, clipping and nested corners

POL-2, 26 December 2026. What the core now decides about the parts drawn
on and round a control, and what the Windows and GTK backends do with it.
It follows the audit [`reviews/polish-non-mac.md`](reviews/polish-non-mac.md);
IDs such as W1 and G5 are its `POL-` findings.

Nothing here is on the wire: `PROTOCOL_VERSION` is unchanged, and an older
backend keeps working, with the old faults. AppKit's own drawing does not
change.

## The five rules

Each rule has one function, in `aluminium_core::theme` unless noted
(`crates/aluminium-core/src/theme/geometry.rs`, `theme/table.rs`). A backend
calls it and scales the result to pixels. It does not write the numbers down
again.

### 1. One focus ring

`FocusRingBands::within(&theme.metrics)` gives the bands the ring is drawn
in, as depths in from the ring's outer edge:

| Preset | Ring | Keyline | `depth()` |
|---|---|---|---|
| Fluent | 0–2 | 2–3 | 3 |
| Adwaita | 0–2 | none | 2 |
| macOS | 0–3 | none | 3 |

* Stroke `band.centreline(frame, radii)` with `band.width()`. The corners
  keep the control's own arc centres.
* Nothing but the ring is painted between the edge and `depth()`: not a
  selection marker, a thumb, a neighbour or a child painted later.
* `authored()` gives the theme's own offsets, which may lie outside the
  frame. No backend paints by them today, so use `within()`.
* On Windows and GNOME the backend draws the whole ring, keyline included,
  and the core draws a focused control no border in the ring's colour. On
  macOS the core still does.

**Where the ring goes** is one question with one answer:
`UiCore::focus_ring(id, &theme.metrics)` returns a `RingPlace`. A backend
paints `within()`'s bands in its `frame` and works out no geometry of its own.

* A checkbox, switch or radio group (`rings_outside(role)`) has its ring
  **outside** what it shows: its marks and labels, not the empty width beside
  them. There are 2 points of air (`RING_AIR`) and then the ring,
  so its outer edge is 4 points out. Fluent's keyline lies in the air.
* **Each side is clamped to the room by itself.** The room is what all the
  clips round the control leave together: every scroll view, split view pane,
  table and table cell, the window, and every surface with an outline of its
  own (inside its border). Of a scroll view it is what the content shows in,
  without the lane of a classic scroll bar (an overlay bar has none); of a
  table the rows' part, without the header. A side without room moves in
  until it fits, the others stay.
* **A side never comes further in than the ring with no room at all**:
  `depth()` outside what is painted, but inside the control's own frame. A
  box or circle starts at its shell's edge, so on that side the ring then
  lies on the control and is painted over it. This is the one exception to
  the rule that nothing else is painted down to `depth()`.
* **A control scrolled half away** has its ring cut with it. The ring does
  not shrink round the rest.
* **Neighbours are not avoided.** The ring is painted above them and takes no
  pointer input: it is no part of any hit area. The kit's stacks, forms,
  sections and lists leave the 4 points on every side of a control in a row.
* The corners keep the centres of what the ring is round (a switch's track, a
  box alone), or are the theme's `RadiusSmall` round a mark and its label.
  They grow by the smaller distance of the two sides that meet. The room is
  that of the straight edges: a card's rounding may cut a corner of a ring.
* Every other control has the ring in its own frame, as before. It follows
  that frame and its corners: borderless buttons, calendar days and lists,
  and whatever paints a background or border of its own, such as a segmented
  control's track or a focused swatch. A tab or other single surface with the
  role of a radio button that paints nothing has it round its label, `depth()`
  outside that and inside the frame. `room`, `clip` and
  `origin` are answered for those as well.

| `RingPlace` | What it is |
|---|---|
| `frame`, `radii` | The ring's outer edge, before it is cut |
| `room` | Cut the ring to this |
| `clip` | The content of the nearest clip, as a `NativeParent`; the window's when there is no other. Put the ring in it, above what else is there |
| `origin` | Where the control's top-left corner is in that content |

**Coordinates.** `frame` and `room` are in the control's own, in logical
points: its top-left corner is (0, 0), and a ring outside it starts at a
negative one. Add `origin` for the place in `clip`'s content. For a scroll
view that is the content, not the viewport, and for a surface its frame, not
the inside of its border: the coordinates its children's frames have.

**When to ask again:** after a batch, when the focus moves, when the theme or
the window's size changes (a batch follows both), and on **each scroll step**
of any scroll view or table the control is in. At a scroll step `origin`
and `clip` stay. `room` changes. `frame` and `radii` change only
while a side is short of room: a clamped side moves against the content, an
unclamped ring goes with the content and need not be moved, only cut anew.
Nothing is laid out and nothing is sent; the core reads its last layout and
`NativeGeometry::scroll_offset`, so do not hold a borrow that needs. For a
table that must answer how far the rows are scrolled **less the height of a
shown header**, as Win32 and AppKit do: with `None` the rows count as
unscrolled. `None`
means the widget is gone, has no frame yet, or the core is in the middle of
something: keep the ring there is until the next batch.

**A surface with a role** (`Prop::SurfaceRole`) is a clip by that alone:
only a backend with `surface_roles` is sent one, and paints it itself.

| Role | A clip, because the backend draws |
|---|---|
| `Group`, `Card` | a filled, rounded box (libadwaita's `card`) |
| `Popover` | a filled, rounded panel with a shadow |
| `Sidebar` | a fill or the sidebar material, square (`sidebar-pane`) |
| `Toolbar` | the header bar's fill, square |
| `Banner` | a fill: square on GNOME, rounded on macOS |

All six count, on every backend alike; what differs is the look. Without the
capability a role is the theme's background, which is a clip as well. Its room
is the surface's whole frame: no GNOME role draws a border inside that. A
backend that does has to be asked for its width first.

**A surface that paints nothing** (no role, background, border, material,
shadow or corners) clips its children, but not the ring: it is there for layout or
input only, and a ring that ended there would end at nothing. `clip` never
names one. A backend that nests its children in it must paint the ring in
`clip` instead.

macOS keeps the system's ring and does not ask. In tests,
`HeadlessUi::focus_ring()` is the reference answer.

Three marks of the focus stay the core's on every platform, because a ring
in the accent cannot be told from the colours under it:

* The **colour picker's square** has a ring on the panel round it, in the
  text's colour. Its two sliders lie on every colour there is, and the
  brightness one is a sliver at the edge. The backend's own ring is inside
  the square, at the slider.
* The **knobs** of the square and the sliders get a thicker outline. A
  rail's border does not change with the focus.
* A **focused style a theme gives** (a swatch, a select, a day in a calendar
  whose theme sets one; the presets do not) is that theme's look. Those
  borders lie at the control's own edge, under the backend's ring. A calendar
  day keeps the outline of today and of the chosen day, focused or not.

A list takes the focus as one control. `focused_row(rows)` says which row
its ring is round: the selected row, if it is the only one, enabled and all
in view. `None` means the ring is round the list itself, with the list's
corners. There is never a second ring. In tests, `HeadlessUi::focus_visual()`
is the reference answer.

### 2. A dialog's focus is on something to operate

Off macOS a dialog no longer focuses its panel (G1). The core chooses, in
this order: whatever asked with `.autofocus()` or a handle; the first control
of the content; the button Return chooses; the first button that destroys
nothing. The panel keeps the focus only if there is nothing else, and is not
focusable otherwise. On macOS the panel keeps it, unless something asked.

This is a state, not something done once at opening:

* While a modal is the topmost one and its focus is empty, on the panel, or
  on something hidden, disabled or gone, the core chooses again. A focus the
  user or the app set stays.
* The panel's `Focusable` can therefore change while the dialog is open.
* Tab stays among the topmost modal's controls.
* Closing gives the focus back to what had it before, through nested dialogs
  too, or to the nearest control that can take it. This and the first point
  hold on macOS as well.
* The core never moves the focus into a window the user has left.

A backend does nothing for this, and must not focus the panel itself.
Return, Escape and key equivalents still go to the modal scope. On an alert
with no default action nothing is chosen as it opens: Return does nothing.
Once the user has moved the focus with the keyboard to a button that is not
destructive, that button takes Return on Windows and GNOME. A dialog whose
only action destroys something opens with the focus on its panel. **Return
never runs a focused destructive button** the author did not make the default,
on Windows and GTK; Space does. On macOS a focused button does not take Return at all.

### 3. Corners come from the box as drawn

* `CornerRadii::fitted(width, height)` is what a box is drawn with, by the
  CSS rule. A pill of radius 999 in a 39-high box has 19.5.
* `CornerRadius` and `CornerRadii` **arrive already fitted**. The core does
  it in one place, before the backend, and sends them again when the box
  changes. A backend that fits once more with the same rule changes nothing;
  one that caps each corner at half a side does, so take that out.
* `radii.fitted(..).inset(by)` is a box `by` inside it with the same centres,
  never below 0. `outset(by)` is the reverse, and a square corner stays
  square.

Use them for whatever follows another outline: a ring, a clip inside a
border, a footer in a dialog. A control that merely sits in a padded card
keeps its own radius.

### 4. Content is clipped, effects are not

A surface clips its children to the inside of its own outline. It does not
clip what is painted for a child outside that child's frame, which today is
its shadow: `Shadow::reach()` gives the distance on each side. The parent
paints the shadow, under the child. Only a scroll view, a surface that clips
its content, or the window cuts it. Hit testing never includes it.

### 5. A scroll thumb covers nothing you read or operate

`ScrollMetrics::clearance` is how far in from the viewport's trailing edge an
overlay thumb reaches at its **widest**, with the space beside it. Report it
with `ScrollMetrics::OVERLAY.with_clearance(..)`; the default is 0. The core
does the rest. When the content overflows, texts and controls that reach
under the thumb move in, or get narrower, by what they lack. Nothing else
does: row fills, backgrounds, pictures and a card round a field keep their
full width and run on under the thumb. A control whose own
box is clear of the thumb does not change. One with a width in percent that
reaches under it takes the percentage of the part that is clear: of what it
is in, or, in a grid, of its own cell. The others in percent in the same row
then do too, so two halves stay equal. The result depends on the content and the
viewport only, never on the layout before.

A changed row costs no second layout of the page: the core lays the row out
alone, with its room, before the page. `cargo bench -p aluminium-testkit
--bench clearance` holds that to 10% on a page of 10,000 rows.

The author's override is `Scroll::clearance(ScrollClearance::Overlay)`, which
gives the content the whole width.

### 6. A press area is one target

What a user can hit may be larger than what is drawn: a segment is pressed in
its track's padding too, a swatch in the gap round its ring. The surface that
takes such presses and its targets share one press area, and the core routes
by it: a press on the surface goes to the nearest target, with the position in
that target's own box, and one that crosses between the two inside the area
still counts, for what it went down on. `UiCore::press_area(id)` tells whose
presses a surface takes, and `hit_targets` lets a small target off for nothing
else. Backends do nothing for it: they report `Up`, then `Clicked` if the
release is inside what was pressed, as before.

### One more shared number: the row inset

`row_inset(theme, sidebar)` is the space between a row's edge and what is in
it: 12 on Windows, 6 on GNOME, 8 on macOS. A theme that gives `list_row` or
`sidebar_row` its own padding wins. List rows, sidebar captions and the
core's table measuring read it. **So must every backend that draws a table
cell or header**, or tables and lists drift apart.

## Already fixed in the core

| Finding | Now | Fixture in `tests/polish_paint.rs` |
|---|---|---|
| G1 | Rule 2 | `a_dialog_…`, `autofocus_in_a_dialog_wins_everywhere`, `tab_in_a_dialog_…` |
| W1, lists and sidebars | Marker starts at the ring's depth (3); row text at 12 on Windows | `a_selected_rows_marker_leaves_the_ring_whole`, `a_rows_text_keeps_clear_of_the_marker`, `a_sidebars_captions_line_up_with_its_rows` |
| W3 | Rule 5; needs the backend's number | `content_that_overflows_by_a_point_…`, `a_grid_that_stacks_when_narrowed_settles` and the others on the thumb |
| W4 | A segment fills its track, radius = the track's less the inset | `segments_fill_their_track_and_follow_its_ends` |
| W2 | Two swatches' rings have 2 points between them, inside the same press area: 1 at each side, and both below, so that the grid starts on the theme's step. A press anywhere in that area is of the colour it went down on, and a palette that changes meanwhile cancels it. The colour keeps the theme's radius (Fluent 2) and the ring is concentric (4). AppKit's are as they were | `a_swatchs_ring_is_clear_of_the_next_one` (core) |
| W5, rails and square | The colours end inside the border with round corners of their own | `the_pickers_colours_follow_their_frames_corners` (core) |
| W6, W7 | On Windows and GNOME the core no longer draws a focused button, checkbox, radio, switch or slider a border in the ring's colour. The backend draws the whole ring, and only while the window shows focus cues | `a_windows_or_gnome_controls_focus_is_drawn_once`, `a_ring_is_round_what_a_control_paints_…` |
| Ring outside checkboxes, switches and radio buttons | Rule 1: `UiCore::focus_ring` | `a_rings_side_without_room_moves_in_alone`, `a_ring_is_cut_with_a_control_scrolled_half_away`, `a_ring_names_the_nearest_clip_…`, `a_ring_stays_in_its_pane_…`, `a_ring_stays_in_a_surface_its_role_paints`, `a_rings_room_ends_before_a_classic_scroll_bar`, `a_rings_room_in_a_cell_…`, `the_kits_forms_and_lists_leave_a_ring_its_room` |
| W8 | Under a contrast theme every outline and divider is the text's colour | `a_contrast_themes_outlines_are_its_texts_colour` (core) |
| Segments' press area | Rule 6. The track takes a press in the 2 points round its painted segments for the segment there, so what is pressed is as high as the control: 32 on Windows, 34 on GNOME, and 24, or what its text needs (27 with Fluent's), for `ControlSize::Small`, which an author has to ask for. No new surface | `a_segments_target_is_as_high_as_its_track` |
| Radii | Rule 3, fitted once | `a_surfaces_radii_arrive_fitted_in_proportion` |
| G3 | A number input is never narrower than the backend's reported minimum, in any layout and even with `.width()`. Only `.min_width()` on the input itself goes below. **Neither backend reports a width yet**, so nothing changes on screen until it does | `a_number_input_…` |
| W5, banner | Radius from the metrics is capped at half a control's height | `a_tall_banner_is_no_rounder_than_a_control` |

G2 is **not a backend fault**. With a real Tab, in the container under X11,
`FOCUS_VISIBLE` was set and a complete ring at least 2 points wide was drawn
round a button, plain button, checkbox, text field, slider and focusable
surface. The scene focuses its control from code, and GTK shows no ring for
that. Wayland was not run.

## Windows

Paths are under `crates/aluminium-windows/src/`. Do the first three before
blessing: the Windows goldens change once, with lists and tables together.

| File | Do | Finding |
|---|---|---|
| `win32/table/paint.rs:160` | `pad: th.space(Space::Sm)` → `theme::row_inset(th, sidebar)`. Cells (`:820`), headers (`:438`) and `table/mod.rs:601` read that field already | W1 |
| `win32/table/paint.rs:754` | The marker is at x 0. Start it at `FocusRingBands::within(..).depth()`, scaled: `rect_f(d, iy, d + iw, iy + ih)` | W1 |
| `win32/table/paint.rs:544–548, 957` | The thumb is painted over the row's ring. End the ring before the thumb, as `list_focus.rs` does for lists, using the hot width | W1 |
| `win32/metrics.rs:110` (`Win32Metrics`) | Implement `scroll_metrics()`: `ScrollMetrics::OVERLAY.with_clearance(9.0)`, which is 6 (hot thumb) + 2 (inset) + 1. Derive it from the constants in `overlay_scroll.rs`. A `Classic` bar keeps its gutter; the core then adds no clearance | W3 |
| `win32/overlay_scroll.rs:120` | `room()` uses the resting width (3). A ring that ends there is crossed when the thumb grows. Use the hot width | W1, W3 |
| `win32/list_focus.rs:142` | Replace the choice in `only_selected_row` with `focused_row`. Same rule, one owner | W1 |
| `win32/metrics.rs:145–153` | The number input reports a minimum width of 0. Report the width its arrows and a short value need; text and password fields stay at 0 | G3 |
| `win32/draw.rs:1045–1092` | Take `focus_strokes` and the two insets from `FocusRingBands`, and the outlines from `centreline`, in `UiCore::focus_ring`'s frame. Paint it in a click-through window of its own in `clip`, above its siblings, cut to `room` | W1, W6 |
| `logic.rs:475` | `fit_radii` → `CornerRadii::fitted`, or nothing: the radii arrive fitted. Keep its tests, pointed at the core's | – |
| `win32/draw.rs:5–8`, `win32/order.rs:376–393` | Children are clipped to rectangles, so they paint over a rounded parent's corners and border. Clip every child to the parent's inner outline (rule 3). An editor, a web view and a number input's arrows are cut with a window region, so a corner that is cut off takes no clicks either, as on the other engines. Nothing else of their input area changes | W5 |

**The ring's window** (`win32/ring_window.rs`). Windows keeps a window from
painting over its children, so a ring outside its control has a window of its
own, at most one, in the window of `clip`'s content. It is shaped to the ring,
cut to `room`, to what lies over the control (a popover, a dialog) and to the
curves round it, takes no input and is no element for UI Automation. It is
there only while the ring shows. An accepted limit: the smoothed pixels at the
ring's edge are blended with what is behind the control, also where a
neighbour is under them.

Left for the Windows agent, with no new rule: W9. W11 (a lighter, secondary
arrow in a select) is a look the core draws on every platform, so it is not
part of this work.

## GTK

Paths are under `crates/aluminium-gtk/src/linux/`.

| File | Do | Finding |
|---|---|---|
| `canvas.rs:396–438` | The child clip cuts a native `card`'s CSS shadow at its frame. Widen it for the `card` class as for popovers, by that shadow's own reach, measured. Only widen the clip: the frame and hit area stay | G5 |
| `canvas.rs:408–425` | Explicit shadows are already painted in the parent. Keep that, and use `Shadow::reach()` for any bounds | G5 |
| `props.rs:625` | `Prop::FieldChrome` is ignored. Where it is set, flatten the entry or spin button inside (`.flat`, or no frame and background) and drop its own focus outline: the themed field draws both. The core sends the marker on every themed field already (`every_themed_field_marks_the_frame_it_draws`) | G4 |
| `metrics.rs:391–411` | Report a minimum for the number input: `.with_min_size(w, height)`, with `w` the measured width of a real spin button with both its buttons (about 143). It reports none today, so the core has no floor to apply. Text and password fields need none | G3 |
| `css.rs:72` | The focus outline is a fixed 2 px at −2, square on a rounded surface that gives no radius. Draw ring and keyline from `FocusRingBands`, in `UiCore::focus_ring`'s frame and radii, in the snapshot of `clip`'s canvas after its children, cut to `room` | G1, G2 |
| `table/cells.rs:69–70` | `lead` and `pad` → `row_inset(th, sidebar)`, with the table's own sidebar flag. No change to the GNOME preset, but a kit's own row padding now reaches the table | W1 |
| `table/look.rs:121–132` | After Home, a selected row shows no separate keyboard lead. Repeat with a real key before changing anything | G6 |

Left for the GTK agent, with no new rule: G7, G12, G14, G18 and G19.

The gallery's focus scenes (`tests/visual/scenes/gallery.scenes:17–25`) have
to press Tab to show a ring. That adds new GNOME pictures, for approval.

## macOS

`crates/aluminium-macos/src/appkit/table/cells.rs:81–83` has the same `pad`
and `lead` as GTK: read `row_inset`. Nothing changes under the macOS preset.

## Examples

Done in the apps' own code. Each has a test in the app's suite that fails
without it.

| Finding | Where | What it does now |
|---|---|---|
| G3 | `examples/showcase-settings` | No number input has a width of the app's: its own decides |
| G9 | `examples/showcase-settings` | The accounts list has no fill, so the group's surface shows. A theme edit round the list (`ThemeScope::modify`): the library has no list style for this yet |
| G11 | `examples/showcase-settings` | The banner's slot is hidden with the banner, and its gap with it |
| W16 | `examples/showcase-settings` | Quiet hours are two `TimePicker`s: two-digit minutes, on the user's 12 or 24 hour clock |
| G20 | `examples/showcase-notes` | Title and body are borderless and share one text edge at both sides. The app makes up for the platforms' different text insets (`editor_text_margins`): 2 and 5 on macOS, 2 and 0 on GNOME, both measured in captures; none on Windows, where a capture shows both at one inset, to a pixel |
| G21, headings over lists on Windows | `examples/showcase-notes` | The heading starts at the rows' text, from `row_inset` (12 on Windows) |
| G22 | `examples/showcase-notes` | Both panes keep room for one empty state of the same height, so icons and titles line up |
| W10 | `examples/theme-rs` | “Platform default” shows the automatic choice; View > Native Controls Only shows “Forced native” |
| W15 | `examples/gallery-rs` | The groups of a page share a label column, by a minimum width in ems |

## Left in the core, not part of this work

G8 (corners of first and last rows, joined selections), G10, G13, G15, G16,
G17, G23, G24, W12, W13, W14 and W17. Each is a look to agree on, not a fault
in the rules above.

## Known gaps

* **Several rows selected.** The ring is round the list, so the row the
  keyboard moves from is not shown. The core does not say which it is.
* **A theme's own ring offset** is not followed. Checkboxes, switches and
  radio buttons have the 2 points of air, every other ring starts at the
  frame.
* **A ring round a neighbour's place.** An author who puts controls closer
  than 4 points gets rings that lie on the next one.
* **`ScrollClearance`** is in Rust only: not in TypeScript, not on the wire.
* **Right-to-left and horizontal scrolling.** The core supports neither in a
  scroll view, so rule 5 covers a vertical thumb at the right edge. Content
  wider than its viewport is tested only for settling.
* **A segment narrower than it is high** (one letter, `Large`) cannot share
  its capsule's arc centres exactly.
* **`row_inset`** takes the leading padding only.
* **A popover** with a focusable panel still focuses the panel, as dialogs
  did before G1.
* **A number input** keeps its floor as a row's accessory, but not inside a
  `Dyn` accessory, nor in a grid column of a fixed width narrower than it.
* **A theme for part of a window.** `UiCore::theme_at(ThemePlace::Widget(..))`
  answers with the window's theme, not that of a `ThemeScope` round the
  widget. A table in a scope with its own row padding or ring width gets the
  window's in the backend and the scope's in the core.
* **A dialog in a window the user has left** chooses its focus when an event
  next arrives there. The core is not told that a window became active.

## How to prove it

* `cargo test -p aluminium-testkit --test polish_paint`. The checks are in
  `aluminium_testkit::polish::paint` and each has a broken variant it
  refuses. They read the headless layout, not a backend's pixels.
* **The headless goldens cannot show a Windows or GNOME change.** On every
  OS they use the macOS preset. Use fixtures that name their preset, and
  native captures.
* Use a real Tab for anything about a focus ring.
