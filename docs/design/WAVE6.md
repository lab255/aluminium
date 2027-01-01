# Wave 6 design: new widgets and the TypeScript design system

Date: 2026-12-16 · Written against `main` at `bbd11f16` (#86) and the branch `ws/5b3-alert-behavior` at `0a998c67` (PR #87, protocol version 12).

The owner decided on 2026-12-15 that wave 6 builds:

1. a virtualised table, and a list that can be virtualised (§3);
2. a date picker and a colour picker (§4, §5);
3. a terminal cell grid (§6);
4. icon and subtitle slots on form rows (§7);
5. the design system in TypeScript, WS-8 Phase D, moved here from wave 5 (§8).

§1 holds the rules and findings that apply to all of them, §2 the shared protocol, §9 the phases, §10 the decisions taken on 2026-12-16. To implement a phase, read §1.3, §2, the section of its widget and the phase itself. Appendices A and B hold traces and test vectors for §2.

**How this was done.** By reading: the design documents, `docs/COMPONENTS.md`, `docs/WIDGETS.md`, `docs/BACKEND_CONTRACT.md`, `docs/BINDINGS.md`, `docs/TYPESCRIPT.md`, `docs/TESTING.md`, `protocol.rs` on PR #87's branch, `components/content/**`, `controls/mod.rs`, `tree/composite/**`, the JS package and its schema, and the wave 5 plan. Nothing was built or run.

**What is uncertain.**

- A platform fact recalled from memory is marked *confirm*. Rule 15 of `DESIGN_REVIEW.md` §4.0 applies: the implementer checks it, the checked fact wins, and the PR says which way it went.
- Performance numbers are **targets**, not measurements. Each phase reports its measured number beside the target.
- Phase 5b is still to run. Where this document builds on one of its fixes it says so.

---

## 1. Shared decisions

### 1.1 There is no custom-draw primitive today

The brief asks for the terminal grid "on the custom-draw primitive from WS-2 B". What WS-2 B built (`762c0bd1`) is the themed tier's drawing from general primitives: `Surface`, `Shape` and `Label`. `controls/mod.rs` says a terminal's runs, cursor and selection "can be drawn the same way by app code". That holds for a small static grid. It does not hold for a console:

- a `Shape` is one path with one fill and one stroke, and has no text;
- text is a `Label`, one native widget per run. A coloured 200 × 60 screen has thousands of runs, and on Win32 each is a child window;
- a focusable `Surface` reports `KeyDown` only. It has no committed text, dead keys or input-method composition.

So wave 6 adds a native kind, `CellGrid`, that each backend draws in one custom view (§6). A general canvas (`DrawText`, `DrawPath`, …) was considered and left out: it would need the same three backends' work plus a display-list vocabulary, and would still lack text input, selection and accessibility, which are most of a terminal. The owner agreed (decision W6-1).

### 1.2 Native kinds with one composed fallback

| Widget | AppKit | GTK | Win32 | Without the capability |
|---|---|---|---|---|
| List, Table | `NSTableView` | `GtkListView`, `GtkColumnView` | drawn by the backend in one window | today's composed `List`; a composed, non-virtual table |
| Date picker | `NSDatePicker` | drawn; `GtkCalendar` for a plain calendar in the page | drawn | drawn (core, themed tier) |
| Colour picker | `NSColorWell` with the system panel | `GtkColorDialogButton` | drawn | drawn (core, themed tier) |
| Cell grid | drawn, one `NSView` | drawn, one `GtkWidget` | drawn, one window | read-only text, one label per line |

Why Windows is drawn: `SysListView32`, `SysDateTimePick32`, `SysMonthCal32` and `ChooseColor` keep their pre-Fluent look and have no supported dark mode (*confirm*), so they fail decision D2's test of matching WinUI 3.

### 1.3 Rules for every wave 6 widget

1. **Defaults and overrides.** Each widget's section has a table of both. A behaviour with no override gives its reason there. An override that a native control cannot honour selects the drawn control, and the section lists each case.
2. **Leading and trailing.** APIs and props say leading and trailing. The toolkit has no right-to-left layout yet, so a wave 6 native kind sets its own direction to left to right explicitly (`userInterfaceLayoutDirection`, `gtk_widget_set_direction`) from one constant per backend, `LAYOUT_DIRECTION`. Otherwise a table would mirror inside a form that does not. Text inside a cell still uses the platform's bidirectional text. When the toolkit gains right-to-left layout, that constant is the only thing to change.
3. **Text scaling.** No height or width is a number of points. Row heights, calendar days and grid cells come from measured font metrics and `LayoutMetrics`. Each widget has a headless test at 200% body font asserting `no_clipped_text` (a test `PlatformMetrics` with a 26pt body font, as existing tests do). `Environment::text_scale` is still only reported; wave 6 does not change that.
4. **Colours.** Only tokens. This document gives no colour value: `design-kit/state-contrast` is changing hovered, pressed and selected colours, and wave 6 reads whatever it lands. New styles are listed per widget. `Theme::contrast_issues` must stay empty with them.
5. **Focus ring, disabled, Return and Escape** follow the contract's existing rules. A widget that claims a key says so in its keyboard table.
6. **Capability checks.** A widget falls back without a warning the app must handle, and the fallback is tested headless with the flag off.
7. **Gallery and scenes.** Each widget phase adds its own gallery page or group and its scenes, in light and dark.
8. **Measuring speed.** Deterministic counts gate in CI: widgets, mutations, bytes and closure calls, read from `HeadlessUi` after a scripted run. The other numbers are targets, reported in the PR from a release build on an M-series Mac. The words mean:
   - **core time**: a criterion median (`crates/aluminium-testkit/benches/`). CI gates it only against the base branch, by `bench-compare.sh`'s rule: it fails above +50%;
   - **render duration**: UI-thread CPU time from the start to the end of one frame's work, the core's included. p95 over the run;
   - **presentation interval**: the time between two frames on screen. At 60 Hz a perfect one is 16.7 ms, so it has no target of its own;
   - **dropped frames**: the share of intervals longer than 1.5 refresh periods;
   - **bytes**: the encoded size of one message in the compact wire encoding;
   - **memory**: live heap bytes allocated by the core since before the mount, by a counting allocator.

   Render duration and dropped frames come from the driver's `frame_times()` (§2.6). CI reports them and never gates on them. Each table of targets names its fixture.

---

## 2. Shared protocol (phases W6-A1 and W6-A2)

Everything that crosses a wire lands in one PR (W6-A1) with one version bump: the next free `PROTOCOL_VERSION`, which is 16: phase 5b-5 took 13, phase 5b-7 took 14, and phase 5d-1 took 15, for ScrollBars. W6-A2 and the widget phases implement it and add nothing to the encoding. If a later phase finds a mistake in it, the fix goes to the coordinator, who batches such fixes into one more bump before the backends of that widget merge.

All types are `#[non_exhaustive]`, derive `serde` under `wire`, and are appended after existing variants. Worked traces and test vectors are in appendices A and B. They are part of the contract.

### 2.1 Table

#### Identity and position

```rust
pub struct RowId(pub u64);          // one per key, allocated by the core, never reused
pub struct ColumnId(pub u32);
pub struct RowRange { pub first: u32, pub count: u32 }
pub struct RowRef { pub index: u32, pub id: Option<RowId> }   // id: None only for a row the backend does not hold
pub struct CellKey { pub table: WidgetId, pub row: RowId, pub column: ColumnId, pub mount: u32 }
```

- **An id lasts as long as its key is in the model.** A move, a sort, a filter that keeps the key and a reset that keeps the key all keep the id. A key that is removed and added again later gets a new id. Keys are compared within one update, so the core never sends a kept key as a removal and an insertion.
- **A position means nothing without a revision.** The model starts at revision 0 with no rows. Each `EditRows` raises it by one. Events that carry positions carry the revision the backend had then. A mutation's positions refer to the revision reached at that point of its batch.
- **Late events.** An event may reach the core after more edits. A live id resolves however many edits came in between. An id that is gone makes the event a no-op, but a selection is always answered with the core's `SelectRows`. A position without an id is mapped through the edits made since its revision. The core keeps the last 8, and a `Reset` cannot be mapped through. What cannot be mapped is handled by kind:

| Event | If its positions cannot be mapped |
|---|---|
| Selection of one row whose lead has a live id | that row is selected |
| Any other selection | rejected, and answered with the core's `SelectRows` |
| `RowsVisible`, `RowWanted` | discarded; the backend asks again at the current revision if it still wants the rows |
| `RowsActivated` with ranges | dropped. The core never activates anything else instead. |

#### Messages

```rust
WidgetKind::Table
NativeParent::TableCell(CellKey)

Prop::TableModel(TableModel)        // everything but the rows; resent whole on a change
Prop::TableLook(Option<TableLook>)  // None: the platform's own look
Prop::TableActivates(bool)          // Return would activate something now (see Return, below)

pub struct TableModel {
    pub semantics: TableSemantics,          // List | Table: which control assistive technology sees
    pub columns: Vec<TableColumnSpec>,      // never empty; a list has one
    pub header: bool,
    pub reorderable_columns: bool,          // all or none: GTK has one switch
    pub selection: TableSelection,          // None | Single | Multiple
    pub activation: RowActivation,          // DoubleClick | SingleClick (resolved by the core)
    pub style: TableStyle,                  // Plain | Sidebar | Pane
    pub separators: RowSeparators,          // None | Lines | Alternating (resolved)
    pub row_height: f32,                    // the estimate, for a row whose height is not known
    pub row_gap: f32,
    pub sort: Option<TableSort>,            // { column: ColumnId, direction: Ascending | Descending }
}
pub struct TableColumnSpec {
    pub id: ColumnId, pub title: String,
    pub width: f32, pub min: f32, pub max: Option<f32>,
    pub align: TextAlign, pub resizable: bool, pub sortable: bool,
}
pub struct TableRow {
    pub id: RowId, pub index: u32,
    pub height: f32,                        // exact, from the core
    pub enabled: bool,
    pub cells: Vec<TableCell>,              // one per column, in column order
    pub label: String, pub help: String, pub identifier: String,   // accessibility
}
pub struct TableCell {
    pub text: String, pub detail: String,   // title and second line; empty for none
    pub text_lines: u8, pub detail_lines: u8,   // at least 1
    pub truncation: Truncation, pub detail_truncation: Truncation,  // resolved: None | End | Middle
    pub icon: Option<TableIcon>,            // Icon(Icon) | Symbol(String)
    pub digits: bool,                       // tabular digits
    pub tone: CellTone,                     // Primary | Secondary
    pub hosted: Option<HostedCell>,         // { mount: u32, width, height, placement: Trailing | Fill }
}

Mutation::EditRows { id, revision: u64, edit: RowEdit, anchor: AnchorRule }
pub enum RowEdit {
    Splice { at: u32, removed: u32, inserted: u32 },
    Move { from: u32, count: u32, to: u32 },            // `to` counts after removal
    Reset { count: u32, held: Vec<(RowId, u32)> },      // the new index of every held row that stays
}
pub enum AnchorRule { KeepTop, KeepRow(RowId), KeepOffset, Start, StartIfAtStart }
Mutation::PutRows     { id, rows: Vec<TableRow> }     // supply or replace row content
Mutation::ReleaseRows { id, rows: Vec<RowId> }
Mutation::ForgetRowHeights { id }                     // every height is an estimate again
Mutation::SelectRows  { id, ranges: Vec<RowRange>, lead: Option<u32> }   // never echoed
Mutation::ScrollToRow { id, index: u32, align: RowAlign }     // Nearest | Start | Center | End
Mutation::RowLocated { id, request: u64, revision: u64, row: Option<RowRef> }   // answers LocateRow

Event::RowsVisible  { id, revision: u64, rows: RowRange }
Event::RowWanted    { id, revision: u64, index: u32 }
Event::RowSelectionChanged { id, revision: u64, ranges: Vec<RowRange>, lead: Option<RowRef> }
Event::RowSelectIntent { id, intent: SelectIntent }   // All | Move { step: RowStep, extend: bool } | ToggleLead
                                                      // RowStep: Up | Down | PageUp(u32) | PageDown(u32) | Home | End
Event::RowsActivated { id, revision: u64, targets: ActivationTargets }   // Row(RowRef) | Ranges(Vec<RowRange>)
Event::LocateRow { id, request: u64, query: RowQuery }
pub enum RowQuery {
    Id(RowId),
    Name { text: String, after: Option<RowId> },          // equal to the whole text
    Identifier { text: String, after: Option<RowId> },    // after: None searches from the first row
}
Event::RowMenuRequested { id, revision: u64, row: Option<RowRef>, x: f32, y: f32 }
Event::RowHeld { id, row: RowId, held: bool }         // a native interaction the core cannot see
Event::TableTypeSelect { id, text: String }
Event::ColumnResized { id, column: ColumnId, width: f32 }
Event::ColumnMoved   { id, column: ColumnId, to: u32 }
Event::SortRequested { id, column: ColumnId }         // the core picks the direction
```

`TableLook` carries resolved `ColorValue`s, radii and border widths for: background, header, row, hovered row, selected row, selected row without focus, disabled row, separator, alternate row, and the title and detail colour in each row state. The core sends it whenever the theme in scope is not the platform's own preset, and always on Win32. (Wave 7: a backend on Windows with a look of its own, WinUI's, is sent none while the app keeps the Windows theme's table colours: `PlatformMetrics::own_table_look`.)

The backend holds the row count, the rows it was given, and their heights. A `Splice` or `Move` shifts the positions of what it holds and of its selection; removed rows leave the selection silently. After a `Reset` it keeps exactly the rows in `held`, and the core always sends `SelectRows` and the missing rows of the last reported range in the same batch. The headless reference defines the shifts.

#### Row requests

A native callback cannot ask the core. It may run while a batch is applied, while a borrow is held, or inside a query during which the platform forbids a model change. `handle_event` can also drain work the app posted, so its reply may edit or destroy the table. So a request has two stages.

1. **In the callback** (data source, `bind`, measurement, paint): read the cache. For a row that is not there, show a placeholder and record a miss. Nothing else: no event, no model change, no height change.
2. **In the row step**, run by one outer dispatcher, described next.

**The dispatcher.** One outer dispatcher owns the row step and its budget of three rounds. It starts only while no batch is applied and no core or native-state borrow is held. While it runs, nested apply, layout, bounds and accessibility callbacks record pending work and return cached results; they never start another. For each table with pending work, a round is:

1. Work out the visible range from the current state.
2. Dispatch **one** request, at the current revision: a pending `LocateRow` or `RowWanted`, or `RowsVisible` if the range **or the revision** differs from the last one sent.
3. Apply its entire reply.
4. Look the table up again by id. If it was destroyed, discard its pending work and stop.
5. Refresh the native cells from the **final** cache, by live `RowId` and `CellKey`, and restore the anchor (below). Never reuse an index or a native-cell reference saved before step 2: the reply may have put a row and then moved it.
6. Repeat 2 to 5 until each pending request was sent once. Then recompute the range.

If the revision or the range changed, the next round begins. After the third, the frame is drawn, and what is left waits for the next frame.

A miss outside the visible range is only a placeholder that nobody sees. `RowWanted` is sent for a row out of view that an accessibility client or `ScrollToRow` needs.

The core answers `RowsVisible` with `PutRows` for what is missing and `ReleaseRows` for what it no longer keeps. With an edit, it also fills the holes in the last reported range in the same batch, so the common case needs no extra exchange. It may send rows nobody asked for, up to all of them (`BuildRows::All`).

**What every backend promises for the first frame:** the row step runs after realization and layout and before the first paint, within the budget above. Where the dispatcher runs, and what else can happen:

| | The dispatcher runs | A placeholder can still be painted |
|---|---|---|
| AppKit | in the **outermost** `apply`, once `applying` is false and before it shows new windows (a reply's `apply` is nested: it records its work and leaves new windows to the outermost one); on the clip view's bounds and frame notifications, which come before layout; and in a main run-loop observer (common modes, before waiting) ordered ahead of Core Animation's commit (*confirm* the order) | when something outside forces a synchronous `display`. Views AppKit prepares ahead of the viewport may be placeholders until the observer runs; they are not on screen. |
| GTK | in a handler connected after GTK's own to the frame clock's `layout` signal. A widget has no frame clock before it is realized, so this is after the window is presented and before it is painted. GTK binds rows during layout, so the misses are known by then. Content changes request another layout, which the clock repeats before painting. | when the clock stops repeating layout, after a few rounds (*confirm* 4 in 4.14) |
| Win32 | in `pump`, when its event queue is empty. The pump hands the request to the core and applies the reply itself, because `dispatch_event` would only queue it. `show_created_windows` moves after the step. The control computes its range from its own offset, so it needs no paint. | when another window forces a paint during a batch; the rows are then invalidated |
| Headless | after every batch and input; this is the reference | never |

**A placeholder** has the row's known or estimated height, its background and its selection, and no text, icon or hosted view. To assistive technology it is a row with its position and no name. It is never another row's content.

An accessibility client's call that arrives as its own message, with no dispatcher running, starts the dispatcher itself and answers with the row. One that arrives while the dispatcher runs or a batch is applied gets the cached result.

**Looking a row up.** The backend knows a row out of view only by its `RowId`, or by a name or identifier that a client asks for. `LocateRow` turns that into a position, from the model's metadata (§3.2). The answer holds at the revision it names. `row: None` means that the id has left the model, or that no later row matches. To realise a row, the backend locates it, asks for it with `RowWanted`, and scrolls to it. There are no other queries.

#### Hosted cells

A widget under `TableCell` is an ordinary core widget with a frame relative to the cell's content box. Its native home is a **host**, one per `CellKey`.

- **`mount`** counts up each time the core builds that cell's content anew. A host exists from the first `Create` with its key until the core destroys that content, removes the row or releases it. `Create` comes after the row's `PutRows`. The `Destroy`s come before the `ReleaseRows` or the `EditRows` that ends the row.
- **A `Reset` that keeps a pinned row** keeps its `CellKey`s, so the editor and its composition go on. One that removes it destroys the hosted subtree first, and only then the host.
- **A host is never a child of a recycled native cell.** Moving a view between parents would end its focus and composition. Hosts live in one layer of the table that scrolls with the rows and is clipped to the rows' area:
  - AppKit: subviews of the table view itself, above its row views, placed with `frameOfCellAtColumn:row:` (*confirm* that `NSTableView` leaves them alone);
  - GTK: a layer widget over the list view that takes no pointer input outside its children, placed in the same layout phase from the bound row's bounds;
  - Win32: child windows of a body window that clips them.
- **The core pins** a row that holds focus, marked text, a held pointer or a popover's anchor, and does not release it. What only the backend can see (a native slider being dragged, an open native pop-up) it reports with `RowHeld`. A pinned host whose row is out of view stays mapped and is moved outside the clip. It is not hidden, because hiding a focused control drops its focus.
- **Deletion ends the interaction.** When a pinned row is removed, its composition is cancelled, its pointer released, a popover anchored in it closed, and the table itself takes the focus. No event is sent for the destroyed widget.

#### Scroll anchor and heights

- **The core owns the heights.** It measures text with the measurer and hosted views with its layout, and sends exact heights in `PutRows`. It keeps measured heights by `RowId`, also after release, as exceptions to the estimate.
- **The backend mirrors them.** It keeps the heights it was given through `ReleaseRows`, shifts them with `Splice` and `Move`, and answers `heightOfRow` from that map and the estimate, without touching a view. A `Reset` keeps the heights of `held` rows only. The others return to the estimate until they are put again.
- **What invalidates a height.** New content of that row: its next `PutRows`. A change of a column's width when some cell has more than one line, the font, the scale or the row style: one batch of `TableModel`, `ForgetRowHeights` and `PutRows` for the held rows.
- **The backend owns the anchor**: a row and the distance from the viewport's top edge to that row's top, in `f64`. It is never sent. By default the row is the topmost one in view, even if it is cut. After every edit, height change or width change the backend sets the scroll position so the anchor has not moved. If the anchor's row was removed, the nearest surviving row below becomes the anchor, or else the nearest above, each at the place it had on screen. Across a `Reset` the backend can only look among the rows it held: the old anchor if it is in `held`, else the nearest old successor in `held`, else the nearest predecessor, else the old offset, clamped to the new height.
- **`AnchorRule`** says otherwise for one edit: keep a given row in its place (if it is not held, the topmost one as usual), keep the plain offset, go to the start, or go to the start only if the view was there. It carries the overrides of §3.3.
- **`ScrollToRow`** to a row that is not held scrolls by the estimate, runs the row step, and aligns once more with the real heights.
- **Bound.** Real heights can change the visible range, which is why the row step repeats, at most 3 times a frame. Text on screen never moves because a row above it was measured; only the scroll bar changes.
- Offsets can pass 16 million points, where `f32` loses whole points, so backends compute them in `f64`. The protocol sends indexes, never offsets.

GTK cannot be told the height of a row it has not bound, so there the scroll bar is GTK's own estimate. GTK also keeps its own anchor. The backend compares it with the rule above and corrects it in the same step.

#### Selection, activation and the rest

- **Clicks and drags** are native on AppKit and GTK and reported as `RowSelectionChanged`. The core takes out disabled rows and answers with `SelectRows` if the result differs, in the same step.
- **Keys** that move or extend the selection, and Select All, are `RowSelectIntent`s on every backend. The core's `SelectionModel` decides, since only it knows whether an unbuilt row is enabled, and answers with `SelectRows` and `ScrollToRow`.
- **A click in a table that does not select** is reported too: empty ranges, with the clicked row as `lead`. From it the core knows the row Return would activate.
- **Return.** A focused table claims plain Return only while `TableActivates` is true: there is an `on_activate`, and the selection (or, in a table that does not select, the row last clicked) contains an enabled row. Otherwise the key goes on to the default button. The core updates the prop in the batch that changes any of these, so the backend never has to ask.
- **An activation carries its targets as they were** at the key press or click: one row as a `RowRef`, several rows as ranges at the event's revision. The core activates those rows, less any that are disabled or gone, and not whatever is selected by the time the event arrives. Rows inserted inside a range since then are not part of it. If no target is left, nothing happens.
- **Sorting** happens in the core only. GTK's sorter on each sortable column orders nothing and is there to make the header clickable; the rows are never wrapped in a sort model. The mark follows `TableModel.sort`.
- **A core bug** (an index out of range, an empty column list, a wrong cell count, a revision that skips) panics in the headless reference. Native backends log once and ignore the message.

### 2.2 Date picker

```rust
WidgetKind::DatePicker
pub struct Date { pub year: i32, pub month: u8, pub day: u8 }        // proleptic Gregorian
pub struct Time { pub hour: u8, pub minute: u8, pub second: u8 }     // 24-hour
pub struct DateTime { pub date: Date, pub time: Time }               // wall clock, no zone

Prop::DateValue(DateTime)
Prop::DateLimits { min: Option<DateTime>, max: Option<DateTime> }
Prop::DateParts(DateParts)          // Date | Time | TimeWithSeconds | DateAndTime
Prop::DateStyle(DateStyle)          // Field | Calendar
Event::DateChanged { id, value: DateTime }
```

These carry what a native control can do. Every other option of §4.2 is an operation of the core or selects the drawn picker, which needs no message. §4.3 lists which.

### 2.3 Colour picker

```rust
WidgetKind::ColorWell
Prop::WellColor(Rgba)
Prop::WellAlpha(bool)
Prop::WellUpdate(ColorUpdate)            // Live | OnCommit
Event::ColorChanged { id, color: Rgba, committed: bool }

Prop::Gradient(Option<LinearGradient>)   // on Shape: replaces Fill while set
pub struct LinearGradient { pub from: (f32, f32), pub to: (f32, f32), pub stops: Vec<GradientStop> }
pub struct GradientStop { pub offset: f32, pub color: Rgba }

Prop::AccessibilityRange(Option<AccessibilityRange>)   // on Surface, with a Slider or SpinButton role
pub struct AccessibilityRange { pub value: f64, pub min: f64, pub max: f64, pub step: f64, pub text: String }
Event::AccessibilityAdjusted { id, value: f64 }        // an assistive client set or stepped it
```

Gradient points are fractions of the shape's frame, from 0 to 1. Stops are 2 to 16, ascending, interpolated in sRGB without premultiplied alpha. Gradients do not animate.

A `Surface` can be pressed by assistive technology today, but not adjusted. `AccessibilityRange` adds that, for the colour square, the sliders of the colour panel and the date segments: `accessibilityPerformIncrement` and a settable value on AppKit, UIA `RangeValue` on Win32, `GtkAccessibleRange` on GTK (*confirm* for 4.14). Stepping adds or subtracts `step`; the core clamps.

### 2.4 Cell grid

A patch is the **difference between two viewports**: what the backend shows, and what it should show now. The app's edits are applied in order to the core's own screen (§6.2). When the UI takes the changes, the core compares the result with its copy of the last viewport it delivered. How the app got there is not in the patch.

```rust
WidgetKind::CellGrid
Prop::CellMetrics(CellMetrics)      // { width, height, baseline, font_size }, from the measurer
Prop::CellInput(bool)               // takes text and keys; false: read-only
Prop::OptionAsMeta(bool)

Mutation::UpdateCells { id, patch: CellPatch }
Mutation::PasteCells { id }         // read the clipboard and answer with CellPaste

pub struct CellPatch {
    pub revision: u64,                       // this viewport
    pub base: Option<u64>,                   // the one it changes; None: replaces everything
    pub size: (u16, u16),                    // columns, rows of the viewport
    pub top_line: u64,                       // the line shown in row 0
    pub history: CellHistory,                // { first_line: u64, end_line: u64 }, for the scroller
    pub paints: Vec<(u32, CellPaint)>,       // new or changed entries of the paint table
    pub shift: Option<CellShift>,            // { top: u16, bottom: u16, by: i16 }: reuse rows
    pub runs: Vec<CellRun>,
    pub cursor: CursorPatch,                 // Unchanged | Hidden | At(CellCursor)
    pub selection: Option<Vec<CellSpan>>,    // None: unchanged; empty: no selection
}
pub struct CellRun {
    pub row: u16, pub column: u16, pub columns: u16,   // the cells it replaces
    pub text: String, pub shape: RunShape, pub paint: u32,
}
pub enum RunShape { Single, Wide, Cluster { occupied: u8 } }   // occupied: 1 or 2 cells
pub struct CellCursor { pub row: u16, pub column: u16, pub shape: CursorShape, pub wide: bool, pub blink: bool }
pub struct CellSpan { pub row: u16, pub first: u16, pub count: u16 }
pub struct CellPaint {
    pub foreground: ColorValue, pub background: Option<ColorValue>,
    pub bold: bool, pub italic: bool, pub underline: Underline, pub strikethrough: bool,
}

Event::CellText { id, text: String }                        // committed text
Event::CellComposition { id, text: String, caret: u32 }     // caret in characters; empty text: ended
Event::CellPaste { id, text: String }
Event::CellScrolled { id, line: f64 }                       // the line at the top edge
Event::CellSnapshotRequested { id, have: Option<u64> }       // the base of a patch is missing; have: the revision shown
Event::CellSelectRequested { id, start: TextPoint, end: TextPoint }   // from an assistive client; { line: u64, character: u32 }
Key::Insert
AccessibilityRole::{Table, Row, Cell, ColumnHeader, Terminal, Calendar, ColorWell}
```

**Coordinates.** `row` and `column` count from 0 at the viewport's top left. The viewport is the rows that fit, plus one for scrolling by pixels. Lines are numbered from the start of the session and never renumbered, so dropping old history moves `first_line` and changes no other number.

**Applying a patch** gives the new viewport in this order: (1) with `base: None`, set the size, clear every cell to a blank in paint 0, empty the paint table, hide the cursor and drop the selection; (2) take over `paints`; (3) do `shift`; (4) replace the cells of each run; (5) set the cursor and selection. The order is for the applier only. It does not stand for the order of the app's edits.

- **Revisions.** A revision names one delivered viewport, and `base` is the revision of the patch before. A fresh mount and a new size come as a snapshot.
- **A snapshot** is a patch with `base: None`. It depends on nothing the backend had: it supplies every paint it refers to and the reserved ones, and states the cursor (`Hidden` or `At`) and the selection (`Some`) explicitly. A snapshot of a viewport that was already delivered keeps that viewport's revision.
- **A missing base.** If `base` is not the revision shown, the backend keeps the last valid viewport on screen and sends `CellSnapshotRequested`, once until it is answered. It ignores every other patch until the snapshot comes. Like a row request, it is sent by the outer dispatcher and not from inside the batch. The core answers a live grid at once with a snapshot of its latest viewport, also when no writer ever runs again.
- **Shift** moves the rows from `top` up to but not including `bottom` up by `by` rows, or down if negative, and leaves blanks in paint 0 behind. It is an optimisation the core uses when it makes the patch smaller. There is at most one, and only on a matching base of the same size, so never in a snapshot.
- **A run** replaces exactly `columns` cells in one row. `Single`: one character per cell. `Wide`: one character per two cells. `Cluster`: the whole text is one grapheme, drawn in `occupied` cells. `columns` is the span replaced, not the width of the text: the cells the text does not reach (for a cluster, `columns - occupied`) become blanks in the run's paint. Empty text clears. The core does the grapheme segmentation, so no backend needs a width table.
- **A run never splits a wide character.** If an edit overwrites half of one, the other half becomes a blank, and the run covers both.
- **Paints.** An id belongs to the delivered viewport, not to the history, which keeps styles. Giving an id a new paint changes every cell that has it after the patch. So the core reuses an id only when no cell that keeps it needs the old paint.
- **Reserved paints** always exist, and change with the theme like any other. Every other style gets an id from 4.

| Id | Used for |
|---|---|
| 0 | default text on the default background; blanks |
| 1 | the cursor. Block: the cell's text in its foreground on its background. Bar, underline and the unfocused outline: drawn in its background colour, with the cell's own text. |
| 2 | selected cells while the grid has focus: its foreground and background replace the cell's, and bold, italic, underline and strikethrough stay |
| 3 | the same without focus |

The cursor is drawn over the selection.

- **The viewport moves** when the user scrolls: the backend scrolls to the pixel at once and sends `CellScrolled`. The core answers with a patch for the new `top_line`. The exchange has the two stages and the dispatcher of §2.1. Rows are drawn at the position of their line, so before the answer an uncovered area shows the background, never a wrong line.

Pointer input uses the existing `Prop::PointerEvents` and `Event::Pointer`, which `CellGrid` now also takes. Keys: §6.4.

### 2.5 Tree ops for the bindings

```rust
Op::ShowAlert { id: u64, window: Option<WindowId>, options: AlertOptions }
Op::ShowFileDialog { id: u64, window: WindowId, kind: FileDialogKind, options: FileDialogOptions }
Op::ShowDialog { id: u64, window: WindowId, dialog: DialogSpec, content: NodeId }
Op::CloseDialog { id: u64 }
Op::ShowToast { window: WindowId, toast: ToastSpec }
Op::SetCommands { commands: Vec<CommandSpec>,                // the app's commands and menus, replaced together
                  groups: Vec<(CommandGroup, Vec<MenuEntrySpec>)>,
                  standard: StandardCommandsSpec }           // { edit, window, quit }
Op::SetCommandState { command: String, enabled: bool, checked: Option<bool> }
Op::SetToolbar { window: WindowId, items: Vec<ToolbarItemSpec> }
Op::SetContextMenu { id: NodeId, entries: Vec<MenuEntrySpec> }
Op::SetWindowTitle { window, title } · Op::SetWindowAppearance { window, appearance } · Op::FocusWindow { window }
Op::UpdateCells { id: NodeId, frame: CellFrame }            // ordered edits, as in Rust (§6.2)
Op::AttachCell { cell: CellKey, content: NodeId }

AppEvent::Alert { id: u64, button: Option<usize> }
AppEvent::FileDialog { id: u64, paths: Vec<PathBuf> }
AppEvent::Dialog { id: u64, action: Option<usize> }
AppEvent::Command { id: String, callback: CallbackId, window: Option<WindowId> }
AppEvent::CallbacksRetired { callbacks: Vec<CallbackId> }
AppEvent::ToolbarSearch { window: WindowId, item: String, text: String }
AppEvent::ToastAction { window: WindowId, id: String, callback: CallbackId }
NodeEventKind::{Pointer(..), DateChanged(..), ColorChanged { .. }, SortRequested { .. }, ColumnsChanged(..),
                CellsWanted(Vec<CellRequest>), CellsReleased(Vec<CellKey>), CellInput(..), CellsResized { columns, rows }}
pub struct CellRequest { pub cell: CellKey, pub factory: CallbackId }
NodeKind::CellGrid
```

The `*Spec` types are the component props that exist in `components/shell/**` (`CommandProps`, `ToolbarItemProps`, `DialogProps`, `ToastProps`) as plain data, with commands named by id. `MenuEntrySpec` is `Command(id) | Separator | Submenu { title, entries }`. Ids are allocated by the client.

**The app menu.** `SetCommands` carries what Rust's `Commands` holds: the ordered groups (`App`, `File`, `Edit`, `View`, `Window`, `Help`, `Custom(title)`), their submenus, and which standard commands the platform adds. Entries name registered commands by id. `Separator` is for context menus only, since Rust's groups have none. An unknown id is refused with the op's error.

**Callbacks in a Worker.** `CallbackId(u64)` names one registration of one callback, whatever it is for: a command's handler, a toast's action, or the factory of a hosted cell. The client allocates it, never reuses it, and allocates a new one whenever the callback is replaced. One rule holds for all:

- The client keeps a callback until `CallbacksRetired` names it. Each id is retired once, when nothing can invoke it any more: no registration, no open menu and no live cell. Any event that invokes it comes before that.
- **Commands.** `Command` carries the id of the item **as it was shown**. An open menu is a snapshot in the bindings too ("An open menu is a snapshot" in the contract): replacing or disabling a command while its menu is open changes neither what the item runs nor whether it runs. Closing the menu without a choice, or removing what it belongs to, retires what only it still held. Removal runs nothing. With no menu open, a shortcut uses the registration at the key press; if a replacement is still on its way, the old id arrives and its callback is still there.
- **Hosted cells.** A row's record carries the factory's id in each cell that has a view. `CellsWanted` names the cell **and** the factory to run, so the client never guesses from a row id or a position. `AttachCell` echoes the `cell`. Replacing the factory ends the old mount. If the key is no longer live when `AttachCell` arrives, the core disposes the content. Every `cell` in a `CellsWanted` gets exactly one `CellsReleased`, whether it was attached, came too late or never came, and also when the table or the window is destroyed. On it the client disposes that cell's scope. It comes before the factory's retirement.

`PropType::Records` gains typed fields (`Records(&[FieldSpec { name, ty }])`) so a table column can carry numbers and flags. This changes the schema export, not the encoding.

### 2.6 What is not protocol

| Addition | Where | Default |
|---|---|---|
| `TextMeasurer::cell_metrics(style, scale) -> CellMetrics` | in-process trait | from `font_metrics` and the advance of `0`, width and height rounded up to whole device pixels |
| `PlatformMetrics::calendar_locale() -> CalendarLocale` | in-process trait | English, Monday first, `YYYY-MM-DD`, 24-hour |
| `PlatformMetrics::local_now() -> DateTime` | in-process trait | the host's clock; headless returns 2026-01-15 09:30:00 |
| `UiCore::cell_text(id) -> Arc<CellText>` | core query for a backend's accessibility code; never takes the screen's lock (§6.8) | — |
| `BackendTestDriver::{table_rows, table_selection, scroll_table, cells, cell_text}` | test driver | `None`, reported as a missing readback |
| `BackendTestDriver::presented(id) -> Vec<PresentedFrame>` | test driver: for each drawn frame, each visible row's id or "placeholder", its position and title; for a grid, its revision | `None` |
| `BackendTestDriver::frame_times() -> Vec<FrameTime>` | test driver: render duration and presentation time of each frame (§1.3) | `None` |

### 2.7 Capabilities

| Flag | Covers | AppKit | GTK | Win32 | Headless |
|---|---|---|---|---|---|
| `tables` | `WidgetKind::Table`, its props, mutations and events | on | on | on | on |
| `date_picker` | `DateStyle::Field` | on | off | off | on |
| `calendar` | `DateStyle::Calendar` | on | on | off | on |
| `calendar_limits` | `DateLimits` shown as unavailable days | on | off | off | on |
| `color_well` | `WidgetKind::ColorWell` | on | on | off | on |
| `color_live` | `ColorChanged` while the user drags | on | off | off | on |
| `shape_gradients` | `Prop::Gradient` | on | on | on | on |
| `accessibility_range` | `Prop::AccessibilityRange` and its event | on | on | on | on |
| `cell_grid` | `WidgetKind::CellGrid`, its props, mutations and events | on | on | on | on |

Each flag turns on when its backend phase lands, not in W6-A1 or W6-A2. The iOS scaffold keeps every flag off.

---

## 3. Virtualised list and table

### 3.1 Design

**One native kind.** A list is a table with one column and no header. `List` keeps its API and its behaviour, and gains virtualisation as an option; `Table` is new and virtual by default. Both stand on a new core module, `rows/`, which owns the data, the key index, the diff, the kept range and the selection rules.

**Cells are data; only app views are widgets.** A row's title, subtitle and icon go to the backend as a `TableCell`, so `NSTableCellView`, `GtkLabel` and Win32's DirectWrite draw them natively, with the platform's own selected-text colours. A view the app supplies (an accessory, a `Cell::view`) is a core widget hosted in the cell. A plain row costs no core widget at all, against three today.

**Rows arrive before the frame.** The backend asks for the rows it is about to show between its own callbacks and the drawing of the frame, and the core answers at once (§2.1, "Row requests"). Where a platform cannot promise that, the frame shows an empty row of the right height, never another row. TypeScript apps hand their items to the core as data (§8.3), so they get the same.

**A `List` builds every row unless the app asks otherwise** (decision W6-2). That is today's composed list, unchanged. `.build_rows(BuildRows::Visible)` moves that one list to the native kind, which builds only the rows on screen and a few around them. The two must look the same (§3.9). The composed list is also what `ListSizing::FitContent` uses, which by definition builds every row, and the fallback without `tables`.

### 3.2 Rust API

```rust
// A long list: build only the rows on screen. Without `build_rows`, a list
// builds every row, as today.
List::new(move || vms.get(), |vm| vm.id, |vm| {
    ListRow::new(vm.name.clone()).subtitle(vm.state.clone()).icon(Icon::Terminal)
})
.label("Virtual machines")
.build_rows(BuildRows::Visible)
.row_info(|vm| RowInfo::new(&vm.name).enabled(!vm.locked))   // optional, cheap: see "Rows that are not built"
.selection(selected)

// A table. It builds only the rows on screen unless told otherwise.
Table::new(move || vms.get(), |vm| vm.id)
    .label("Virtual machines")
    .column(TableColumn::new("name", "Name", |vm: &Vm| Cell::text(vm.name.clone()).icon(Icon::Terminal))
        .width(TableColumnWidth::flexible())
        .sort_by(|a, b| natural_cmp(&a.name, &b.name)))
    .column(TableColumn::new("cpu", "CPU", |vm: &Vm| Cell::number(format!("{:.0}%", vm.cpu * 100.0)))
        .sort_by(|a, b| a.cpu.total_cmp(&b.cpu)))
    .column(TableColumn::new("on", "Running", |vm: &Vm| {
        let on = vm.running;
        Cell::view(move || Switch::new().bind(on))
    }).width(TableColumnWidth::Fit))
    .sort(order)                        // Signal<Option<SortOrder>>
    .multi_selection(selected)          // Signal<Vec<u32>>
    .on_activate(|ids| open(ids))
    .context_menu(|ids| vm_menu(ids))
    .empty(|| EmptyState::new("No Virtual Machines"))

// Large data that changes in place: an update costs what changed, not the length.
let store = RowStore::new(load_processes());        // RowStore<Process>: Clone, UI thread
store.update(4, |p| p.cpu = 0.8);
store.splice(10..12, [new_process]);
Table::from_store(&store, |p| p.pid).column(/* … */)

// Scrolling from code.
let handle = RowsHandle::new();
list.handle(&handle);
handle.scroll_to(&id, RowAlign::Nearest);
handle.visible_rows();                              // Memo<Range<usize>>
```

`RowStore<T>` has `new`, `len`, `get`, `push`, `extend`, `insert`, `remove`, `splice`, `update`, `move_row`, `set_all` and `with`. Each edit is recorded as a splice, a move or a changed row. From another thread an app uses `UiHandle::run_on_ui`, as for any signal.

The closure form still works at any size. It compares keys to find a change of order: a common prefix and suffix are trimmed first, then the middle is diffed by key. A sort or a large change becomes one `Reset`.

**Same key, new content.** Keys do not show that a value changed. So when the items closure runs again, the row closure runs again for every **built** row, and the rows whose result differs are sent. Rows that are not built need nothing: they are read when they are built. `RowStore::update` marks one row and skips the rest. A signal read inside a row's closure re-runs that row only.

**Rows that are not built.** Select All, Shift ranges, the arrow keys, type-to-select and an assistive client's search need to know whether a row is enabled and what its title is, also for rows nobody has seen.

```rust
pub struct RowInfo<'a> { pub search: Cow<'a, str>, pub enabled: bool }
```

| | Where it comes from | Cost |
|---|---|---|
| with `.row_info(..)`, on a `List` or a `Table` | that closure. It wins over `ListRow::disabled` and the title, and a built row is drawn disabled by it too. | target: 5 ms for 100,000 rows |
| a `List` without it | the row closure, run in a scope that is thrown away. Any accessory in the result is never mounted. | the app's closure, once per row asked about: about 100 ms for 100,000 rows with three strings. It shows as a pause at the first Select All. |
| a `Table` without it | every row is enabled; the search text is the cell of the first text column | that one closure per row |
| plain data (`from_items`), and TypeScript | the items carry `disabled` and their text | nothing to run |

The answers are worked out when first needed, only as far as needed, and kept by key: one bit for enabled, and no copy of the text. They are dropped when the items closure runs again, when `RowStore` changes that row, or when a signal they read changes. `LocateRow` searches them too. A row's identifier (`ListRow::test_id`) is not in `RowInfo`, so a search by identifier runs the row closure as if there were no `row_info`. The selection that results is the same either way; `row_info` only makes it faster. In debug builds, a `List` that had to run its row closure for more than 5,000 unbuilt rows at once says so and names `.row_info`.

```rust
/// Which rows a list or table builds.
pub enum BuildRows {
    /// Every row, when the list is mounted. State inside a row lasts as long as the row.
    All,
    /// The rows on screen and a few around them, as the user scrolls.
    Visible,
}
```

There is no `Automatic`: each name says what happens, and leaving the option out means `All` for a `List` and `Visible` for a `Table`. The prop is `build_rows: Option<BuildRows>`, so the toolkit can tell "not chosen" from a chosen `All` (§3.3, the warning). The rustdoc carries `#[doc(alias = "virtualization")]` and its other spellings, so a search for the usual word finds it.

The props structs are plain data (rule 10): `TableProps { label, columns: Vec<TableColumnProps>, items: Bound<Vec<TableItem<K>>>, selection, sort, … }`, with `TableItem { key, cells: Vec<CellProps>, disabled, test_id }`. `Table::from_items(columns, items)` takes them; `Table::new` and `from_store` are Rust adapters. Rows sorted by a closure (`sort_by`) exist only on the adapters.

### 3.3 Defaults and overrides

| Behaviour | Default | Override |
|---|---|---|
| Which rows are built | a `List`: every row. A `Table`: the visible rows. | `.build_rows(BuildRows::Visible)` on a `List`, `.build_rows(BuildRows::All)` on a `Table`. The matrix below has every combination. |
| Enabled state and search text of rows not built | from the row closure (§3.2) | `.row_info(..)` |
| Warning about a long list | in debug builds, once per list, when a `List` with no `build_rows` first holds more than 500 rows | `.build_rows(BuildRows::All)`: the author has chosen, so nothing is printed |
| Rows kept beyond the viewport | `Overscan::Automatic`: half a viewport on each side, at least 4 rows | `.overscan(Overscan::Rows(n))` |
| Row height | `RowHeight::Automatic`: the platform's row height or the row's text lines, whichever is taller; a hosted view taller than that grows its row when it is built | `.row_height(Uniform)`: the first row's height for all. `.row_height(Fixed(Length))` |
| Text that does not fit | one line for each of title and subtitle, cut with an end ellipsis; the accessory is always whole (5b's rule) | 5b's `ListRow::subtitle_lines(n)` and its title twin; `Cell::lines(n)`, `Cell::truncation(..)` |
| Activation | `Activation::Automatic`: a double click, and Return | `.activation(SingleClick \| DoubleClick)`. Closes the B3 audit's single-click gap. Return always activates when there is an `on_activate`. |
| Selection | none, single or multiple by which signal is given (as today) | `.selection`, `.multi_selection`, or neither |
| Sidebar lists | today's rules for `ListStyle::Sidebar` | `.style(..)` |
| Separators | `RowSeparators::Automatic`: on a `List`, none, as today, however its rows are built. On a `Table`, none on macOS and Windows and lines on GNOME | `.separators(None \| Lines \| Alternating)` |
| Header | shown on a `Table` | `.header(false)` |
| Column width | `Flexible { min, ideal, max }`, all from content: `min` fits the title and sort mark, flexible columns share the width left | `.width(Fit \| Fixed(Length) \| Flexible { .. })`. `Fit` measures the header and the rows built so far, and only grows. |
| Column resizing and reordering | resizable; order fixed | `.resizable(false)` per column; `.reorderable_columns(true)` for the table. GTK has one switch for the view, so there is no switch per column. |
| Remembering columns | not kept | `.layout(Signal<TableLayout>)`: plain data with widths and order, which the app may store |
| Sorting | a column with `sort_by` sorts the rows when its header is clicked: ascending, then descending. Ties keep their order. | `.sort_mode(SortMode::App)`: only the signal changes and the app sorts. `.unsortable()` per column. |
| After a sort or filter | the selection is kept by key, and the lead row stays where it was on screen if it can | `.after_reorder(KeepLead \| KeepOffset \| ScrollToTop)` |
| Rows added above the viewport | the rows on screen do not move | `.insertion(KeepVisible \| StayAtStart)`. `StayAtStart` follows the top while the list is scrolled to it. |
| Type-to-select | on; matches titles, in a table the first text column | `.type_select(false)`; other text with `.row_info(..)` |
| State of rows scrolled away | with `All`, kept. With `Visible`, dropped, except in a row that holds focus, marked text, a held pointer or an open popover's anchor | `.build_rows(All)`, or keep state outside the row, as the docs already ask |

**What is built, and how.** `TableProps` has no `sizing`; a table fills its place and scrolls.

| Widget | `build_rows` | Sizing | `tables` | Built as | Debug warning, once per list | Budget |
|---|---|---|---|---|---|---|
| `List` | not set | any | any | composed, every row | above 500 rows: names the option | today's: the existing tests |
| `List` | `All` | any | any | composed, every row | none | today's |
| `List` | `Visible` | `Fill`, `MaxVisibleRows` | on | native, visible rows | none | §3.8 |
| `List` | `Visible` | `FitContent` | any | composed, every row | at mount: this size needs every row | today's |
| `List` | `Visible` | `Fill`, `MaxVisibleRows` | off | composed, every row | above 500 rows: this backend has no native table | today's |
| `Table` | not set or `Visible` | — | on | native, visible rows | none | §3.8 |
| `Table` | `All` | — | on | native; the core sends every row and releases none | none | linear in the rows: one `PutRows` at mount, and every `RowsVisible` gets an empty answer |
| `Table` | not set or `Visible` | — | off | composed, every row | above 500 rows: this backend has no native table | linear |
| `Table` | `All` | — | off | composed, every row | none | linear |

**The long-list warning.** It names the list, the count and the option:

```text
aluminium: the list "Virtual machines" builds all of its 2,140 rows, which is slow.
Add `.build_rows(BuildRows::Visible)` to build only the rows on screen, or
`.build_rows(BuildRows::All)` to keep this and silence the warning.
```

For a `FitContent` list, where `Visible` cannot work, it also says to use `ListSizing::Fill` or `MaxVisibleRows(n)`. The number is 500 for two reasons. The documentation promises lists of "up to a few hundred rows", and the existing tests pin the cost at exactly 500, so a list inside the promise never warns. And at 500 rows a release build already takes about 23 ms to mount and 20 ms to update one item (`docs/COMPONENTS.md`), which is longer than a frame at 60 Hz.

**Options that need `Visible`.** `Scroll` does not tell the core where it is scrolled to, so a list or table that is composed, not native, cannot offer `.overscan`, `.after_reorder`, `.insertion`, `RowsHandle::visible_rows`, or `RowsHandle::scroll_to` with any alignment but `Nearest`. There it keeps the scroll offset as it is, `visible_rows` is the whole range, and `scroll_to` brings the row into view. Setting one of these on a `List` that builds every row warns once in debug builds and names `BuildRows::Visible`. Every other option in the table works the same in both. A native `Table` with `BuildRows::All` offers all of them but `.overscan`, which has nothing to do there.

**No override, with the reason.** The order of keys in `on_activate` and the context menu is always list order, because every consumer relies on it. The type-to-select pause is the platform's interval, a system setting.

### 3.4 Platform mapping

| | AppKit | GTK | Win32 |
|---|---|---|---|
| Control | view-based `NSTableView` in an `NSScrollView` | `GtkListView` for one column without a header, else `GtkColumnView`, in a `GtkScrolledWindow` | one child window, class `AluminiumTable`, drawn with Direct2D and DirectWrite |
| Style | `NSTableView.Style`: `.inset` for `Plain`, `.sourceList` for `Sidebar`, `.fullWidth` for `Pane` (*confirm* each against 5b's captures) | `.rich-list` or `.data-table`; `.navigation-sidebar` for `Sidebar` (*confirm*) | `TableLook` from the Fluent theme: rounded row fill and the accent indicator |
| Model | the delegate and data source read the row count and held rows | a `GListModel` subclass that makes a `GObject` per position when asked and gives out the same one while it is referenced. It holds the `RowId` once known. `items_changed` is emitted only when an edit is applied, never from a query; a `Reset` keeps the objects of held rows. | a count and a map of held rows |
| Editing | `beginUpdates`, `insertRows`, `removeRows`, `moveRow`; `reloadData` after a `Reset` | `items_changed` | the map |
| Row height | `tableView:heightOfRow:` reads the height map, and `noteHeightOfRowsWithIndexesChanged:` with animation off | the bound row's widget reports the core's height; GTK estimates the rest (*confirm* the scroll bar stays steady) | a running height index, in `f64` |
| A miss is seen in | `viewForTableColumn:row:` | the factory's `bind`, also for rows just outside the view | the range worked out from the offset |
| Row step and hosted cells | §2.1 | §2.1 | §2.1 |
| Selection by click | native, then reported; `selectionDidChange` | `GtkSingleSelection`, `GtkMultiSelection` or `GtkNoSelection` | the shared `rows::SelectionModel` |
| Header | `NSTableHeaderView`, `indicatorImage` for the sort | `GtkColumnViewColumn` with a sorter that finds all rows equal. A change of the view's sorter is read through `GtkColumnViewSorter`, reported as `SortRequested`, and the mark is set from the core's answer | drawn; resize by dragging the edge, double click fits the column |
| Scrolling | native | native | wheel and touchpad, and a thin Fluent indicator drawn over the rows. **The indicator is new work**: `Scroll` on Win32 uses `WS_VSCROLL`. W6-F builds it as a small module that the cell grid reuses. |
| Kit themes | row and cell drawing overridden from `TableLook` (`NSTableRowView` subclass) | CSS classes generated from `TableLook` | `TableLook` |

`rows::SelectionModel` in the core is a pure state machine: clicks with modifiers, arrows, Home, End, Page Up and Down, Select All, ranges and disabled rows. The headless reference, Win32 and the composed list use all of it. AppKit and GTK keep their native clicks and drags, and take the keys from it (§2.1, "Selection, activation and the rest"). A conformance scenario compares the outcome of each input in §3.5 with the reference.

So Home, End, Page Up and Page Down move the selection on every platform, as `List` documents today, also where the native control would only scroll.

**Fallback without `tables`.** `List` mounts the composed list. `Table` mounts a composed grid in a `Scroll`: header buttons, the same cells as labels, no column resizing or reordering. Both build every row; the matrix in §3.3 says when they warn.

### 3.5 Input

The table in `docs/COMPONENTS.md` ("Selection") stays the rule for lists and now covers tables. Added:

| Input | Effect |
|---|---|
| Tab, Shift-Tab | leaves the list in one stop; a row's hosted controls are reached with Tab **from the lead row**, then Tab leaves |
| Space | taken only while a typed prefix is pending, as part of it |
| Ctrl-Space | toggles the lead row in a multiple selection, on Windows and GNOME |
| Left, Right | scroll sideways when the columns are wider than the view |
| Header: Tab to it, Left and Right between columns, Space or Return to sort | Win32 and the composed fallback; AppKit and GTK use their own header keys |
| Escape | not taken |
| Return | claimed only when it would activate an enabled row (§2.1) |

- **Focus.** One `FocusChanged` for the table's id, whichever row has the focus inside it. Focus moving into a hosted control reports that widget, as anywhere.
- **Editing.** There is no in-place editor for text cells in wave 6. `Cell::view` hosts any control; it keeps its row built while it has focus.
- **Drag.** Dragging in empty space selects a range in a multiple-selection list where the platform does (AppKit, GTK `enable-rubberband`). Column headers drag to resize and reorder. Dragging rows is left out (§3.10).
- **Typing.** The backend collects the typed prefix on the platform's interval and sends `TableTypeSelect`. The core searches from the lead row and answers with `SelectRows` and `ScrollToRow`.

### 3.6 Accessibility

| | Roles | Rows that are not built |
|---|---|---|
| AppKit | `NSTableView`'s own table, row, cell and column. A `List` overrides them with `NSAccessibilityListRole` on the list and the `AXListItem` subrole on its rows, as today's composed list has. | `NSTableView` exposes every row and asks for a view on demand, which becomes `RowWanted` |
| Win32 | `Table`: UIA `DataGrid`, `DataItem`, `HeaderItem`. `List`: `List`, `ListItem`. Patterns: Selection, Scroll, SelectionItem, ScrollItem, ItemContainer, VirtualizedItem; for a `Table` also Grid, Table, GridItem. | `Grid.GetItem(row, column)` for a table, ItemContainer for a list; both lead to `RowWanted`; an item found by id, name or identifier goes through `LocateRow` first |
| GTK | GTK's list, grid, row and cell roles | not in the tree. Built rows carry their position and the total. Nothing realises a row that is out of view. This is GTK's own limit. |
| Headless | `a11y_tree` lists the built rows with ` row=i/n`, then one line `… n more rows` | `HeadlessUi::want_row(id, index)` and `locate_row(id, query)` are the reference |

`TableModel.semantics` decides between the two sets of roles, so a one-column `Table` without a header is still a table.

**One sequence per platform**, as a native test with a real accessibility client, on 10,000 rows:

| Platform | Steps | Expected |
|---|---|---|
| AppKit | read the table's row count; ask for the cell at row 5,000, column 0; read its label | 10,000; the row's title, with no scrolling first |
| Win32, `Table` | `Grid.RowCount`; `Grid.GetItem(5000, 0)`; read Name | 10,000; the cell's text |
| Win32, `List` | `FindItemByProperty(null, Name, "Row 5000")`; `VirtualizedItem.Realize`; read Name, PositionInSet, SizeOfSet | the row, in view, with its position and 10,000 |
| GTK | focus the list; press End, then scroll to row 5,000 through the driver; read the row over AT-SPI | its name, and its position and 10,000 from the row's attributes (*confirm* the attribute names) |

What a screen reader says with this is *confirm* on each platform.

- **ItemContainer** supports Name and AutomationId, through `LocateRow`, and "any property", which is the next item and needs only `RowWanted` for the following index. Other properties are refused. The selected rows come from the Selection pattern.
- **Provider identity** on Win32 is the table, `RowId` and column. A provider outlives its row's release and a `Reset` that does not list it in `held`: its next call finds the row again with `LocateRow { Id }`. Once the key has left the model it answers `UIA_E_ELEMENTNOTAVAILABLE`.
- A row's name is its title, in a table the first text column. Its description is the subtitle and the help. Its hosted views stay accessible on their own, as children of their cell.
- A change of sort is announced: "Sorted by Name, ascending". Filtering announces nothing; the count is in the tree. Both strings come from `TableStrings`, plain data with English defaults, so apps can localise them.
- A row kept only because of `RowWanted` is released after 32 newer such rows, or when it leaves the list.

### 3.7 Theming

Uses the existing `list`, `list_row`, `sidebar_row` and `divider` styles, `TextRole::Body` and `Footnote`, `LayoutMetrics::{row_height_*, row_icon_size, row_inset_*}`, and `SelectedBackground` and `SelectedLabel`. One new component style, `table_header`, built from `SecondaryLabel`, `Separator` and `ControlBackground`. The alternate row uses the `GroupBackground` token. No new colour token.

### 3.8 Performance and memory

These are for tables and lists that build the visible rows (the matrix in §3.3). A composed list keeps the cost its tests pin today. The terms are those of §1.3.

**Fixture**: 4 text columns of 12 ASCII characters, one line each, `u64` keys, all rows enabled, a 600pt viewport.

| Target | Number | How measured |
|---|---|---|
| Rows supported | 1,000,000 | a headless test that mounts, jumps to the last row and selects all |
| Rows built | at most 2 × the visible rows + 8, plus pinned rows | count; gates |
| Mounting 100,000 rows from a closure | 30 ms core time | `rows/mount_100k` |
| Row closure calls on mount | at most the rows built | count; gates |
| One scroll step of 3 rows | 1 ms core time; at most 1 `PutRows` and 1 `ReleaseRows` | `rows/scroll_step`; the count gates |
| A page jump in 1,000,000 rows | 4 ms core time | `rows/page_jump_1m` |
| A fling through 100,000 rows, native | render duration 8 ms on an M-series Mac and 16 ms on the CI runners; dropped frames under 1% on the Mac; no placeholder frame | `frame_times()` and `presented` over a scripted 5-second scroll; reported, but the placeholder count gates where §2.1 guarantees none |
| One changed row in a `RowStore` of 100,000 | 0.1 ms core time; 1 `PutRows` with 1 row, or nothing if it is not built | bench and count; the count gates |
| A closure update of 100,000 items, one changed | 10 ms core time | `rows/closure_update_100k` |
| Select All on 100,000 enabled rows, with `row_info` | 20 ms core time, 1 range | `rows/select_all`; the range count gates |
| Select All with every second row disabled | 40 ms core time, 50,000 ranges | `rows/select_all_holes`; the result gates |
| Memory beyond the app's items | 64 bytes a row | count |

Scroll cost must not depend on the number of rows: `rows/scroll_step` at 1,000 and 1,000,000 rows differs by less than 20%.

### 3.9 Tests and scenes

- **Headless unit** (`rows/tests/`): splice, move and diff against a reference vector for 10,000 random edits; the selection model against the composed list's existing test inputs; height index with changing heights; pinned rows (focus, marked text, held pointer, popover anchor).
- **Headless counts**: the gating rows of §3.8.
- **Existing `List` tests** stay as they are, on the composed list. They look for row widgets and count three widgets a row, which a native row does not have.
- **Shared behaviour**: new cases on selection, activation, keys, disabled rows, type-to-select, menus and the empty slot run on both lists through logical-row operations: `click_row(key)`, `row_state(key)`, `rows_in_view()`. They name rows by key and never a widget. Structural budgets are separate tests for each way of building.
- **The warnings**: each row of the matrix in §3.3, with the long-list one silent at 500 rows, printed once at 501 and not again at 600.
- **Rows that are not built**: Select All, Shift-End and an arrow key over disabled rows that were never built, with and without `row_info`, with the same result; a type-to-select hit far out of view; a visible value that changes while every key stays.
- **The protocol**: every trace of appendix A.
- **The model**: a one-column `Table` without a header has table roles; Return with no enabled row selected reaches the default button.
- **Lookup**: a provider of a released row after a `Reset` that moved the row, and after one that removed it; a name that occurs twice, with `after`; an identifier.
- **The two lists look the same** (`lists-pair`): the gallery's Lists page has a switch, "Build only visible rows", and each of its scenes is captured with it off and on. The pair is compared with the polish gate's tolerance, natively, in light and dark: plain, sidebar and pane styles; one and two lines; icons and accessories; selected with and without focus, hovered and disabled rows. Headless, row frames and text positions are equal. A difference is a bug in the native list, not a baseline to bless.
- **Conformance scenarios**: `table-scroll`, `table-select`, `table-keys`, `table-sort`, `table-columns`, `table-hosted-focus` (scroll a focused editor away and back; its text and focus survive), `table-disabled`, `table-splice-while-scrolled`, `table-anchor`, `table-return`.
- **Accessibility**: the sequence of §3.6 for each backend.
- **Scenes**, light and dark, with headless layout baselines on three platforms: `gallery.tables` (header, sort mark, number column, selection), `gallery.tables-unfocused`, `gallery.tables-scrolled` (row 5,000), `gallery.tables-narrow` (sideways scroll), `gallery.lists-virtual`, `gallery.tables-empty`, `gallery.tables-kit`. The headless layout dump of a table lists its columns, built rows and cell text.

### 3.10 Left out of wave 6

- **Dragging rows**, to reorder them or between views. The protocol has no drag and drop. Reordering through a mechanism of its own would be replaced when general drag and drop arrives, so both wait for it (decision W6-3, the coordinator's). Apps offer Move Up and Move Down as commands.
- Expandable rows (outline views), section headers that stick, grouped tables, multi-column sorting, frozen columns, in-place text editing, cell-level selection, and data loaded page by page from a server (an app can append to a `RowStore`).
- Locale-aware collation. `sort_by` takes the app's comparison; `natural_cmp` ignores case and orders digits by value.

---

## 4. Date picker

### 4.1 Rust API

```rust
DatePicker::new(due)                                  // Signal<Date>
DatePicker::new(due).range(Date::new(2026, 1, 1)?..=Date::new(2026, 12, 31)?)
DatePicker::optional(reminder).empty_label("No date") // Signal<Option<Date>>
DatePicker::new(due).style(DatePickerStyle::Calendar) // a month in the page
TimePicker::new(at)                                   // Signal<Time>
DateTimePicker::new(starts)                           // Signal<DateTime>

Field::new("Due", move || DatePicker::new(due))
```

`Date`, `Time` and `DateTime` are the plain types of §2.2. `Date::new` and `Time::new` return a `Result`. They parse and print ISO 8601, compare, and offer `add_days`, `add_months` (clamping to the month's length) and `weekday`. The crate takes no date library: an app converts with three integers. There is no time zone. The picker edits a wall-clock value, which is what both platforms' controls do when pinned to one zone.

The three builders share `DatePickerProps { value, parts, style, min, max, disabled_days, first_weekday, locale, … }`.

### 4.2 Defaults and overrides

| Behaviour | Default | Override |
|---|---|---|
| Style | `Automatic`: a field that opens a calendar; a time is a field only | `.style(Field \| Calendar)`. `Calendar` with a time shows the calendar above a time field. |
| Seconds | not shown | `.seconds(true)` |
| Range | any year from 1 to 9999 | `.range(a..=b)`, `.from(a)`, `.until(b)` |
| A value outside the range | a typed or stepped value is clamped when the field loses focus or on Return; unavailable days cannot be chosen. A value the **app** sets outside the range is shown as it is. | none: clamping the app's own value would silently change its data |
| Unavailable days | none | `.disabled_days(Weekdays(..) \| Dates(..))`, plain data |
| First day of the week, names, order, 12 or 24 hours | the user's system settings | `.first_weekday(..)`, `.locale(CalendarLocale)` |
| When the signal changes | on every valid change | `.commit(OnEnd)`: when the field loses focus or the calendar closes |
| Choosing a day in the pop-up calendar | closes it; with a time, it stays open | `.closes_on_choice(bool)` |
| Empty value | not allowed | `DatePicker::optional` |
| Week numbers | hidden | `.week_numbers(true)`: drawn and GTK calendars. AppKit shows none, so there it selects the drawn calendar. |
| Today | outlined | none: both platforms mark it, and it carries no state |

### 4.3 Platform mapping

| | AppKit | GTK | Win32 |
|---|---|---|---|
| Field | `NSDatePicker`, text field with stepper, `presentsCalendarOverlay` on (confirmed on macOS 27.3: a click in the field opens it, focus alone does not) | drawn field (§4.4) | drawn field |
| Calendar | `NSDatePicker`, clock-and-calendar style | `GtkCalendar` in the page, unless an option below rules it out: it cannot show a day as unavailable (confirmed: GTK 4.22 has no such API, and 4.14 is older) or start the week on a given day | drawn calendar, `CalendarView` manner |
| Pinned | Gregorian calendar, a zone fixed at the user's offset from UTC (so that AppKit's "today" is theirs), the user's locale for text | — | — |

**Native or drawn** is decided once, when the picker mounts, from the options that were set. `.control_style(Themed)` draws it everywhere, and so does a kit theme unless the app asks for `ControlStyle::Native` on the picker itself: an explicit override wins, as for any control (`ControlKind::DatePicker`).

| Option | AppKit field or calendar | `GtkCalendar` (in the page) | How it works |
|---|---|---|---|
| `.range`, `.from`, `.until` | native: `DateLimits` | drawn | |
| `.disabled_days` | drawn | drawn | `NSDatePicker` has only a minimum and a maximum |
| `.first_weekday`, `.locale` | drawn | drawn | native controls follow the system only |
| `.week_numbers(true)` | drawn | drawn | |
| `.closes_on_choice(..)` | drawn field; native calendar in the page, which never closes | native | the overlay of `NSDatePicker` is AppKit's own |
| `.commit(OnEnd)` with a date | drawn field; native calendar in the page | native | in the drawn field the core sees both the focus and the popup. A native field does not say that its overlay closed. |
| `.commit(OnEnd)`, time only | drawn field | — | a native field reports values only, and not that Return ended the edit |
| `.seconds`, `.style` | native: `DateParts`, `DateStyle`; a date and a time with seconds is drawn, as `DateParts` has no such value | native | |
| `.style(Calendar)` with a time | the calendar above a time field, two widgets | the same, with a drawn time field | core composition |
| `optional` | native, behind the button below | native | core composition |

A field's popup calendar is always the drawn one, except in AppKit's native field. `GtkCalendar` moves its own date as the month changes, without `day-selected` (GTK 4.22), and says nothing when the day of that number is then clicked: the backend takes a press on a day, or Space, as the choice, and draws no day as chosen while the user browses. It also takes a date dropped on it without a word: its drop target is removed.

**Dates a native control does not have** are shown as the nearest it has, and the app keeps its own until the user chooses another. AppKit has them from 15 October 1582: Foundation's calendar is the Julian one before that, with other days under the same names, and has no public way not to be. The last one it shows is 5 February 506713: Foundation goes on for a day or so, depending on the time zone, and that is the last whole day it has right in every one. GTK has the years 1 to 9999. The value in words is the app's in any case.

**Today** follows the clock: at midnight, and on AppKit when the time zone changes or the clock is set (`NSSystemTimeZoneDidChangeNotification`, `NSCalendarDayChangedNotification`, which also report the environment for the drawn calendar). The date shown stays the same. `GtkCalendar` is made to look again at midnight, every ten minutes and as it is shown.

**Changes while it is open.** The app's new value is shown at once and replaces an edit that was not committed yet; the calendar moves to its month and stays open. New limits or unavailable days redraw the days; a focused day that is no longer available keeps the focus and cannot be chosen. Disabling or hiding the picker closes the calendar without a choice. A new system locale changes the texts in place.

**`DatePicker::optional`** uses the same parts on every platform. Win32's native picker has an empty state (`DTS_SHOWNONE`), but it is a check box inside the field, and AppKit and GTK have none. One pattern that says in words what is missing, and that a screen reader reads as a button, serves better. While the value is `None`, it is a bordered button titled with `empty_label`, which sets today (clamped to the range) and focuses the field; while it is `Some`, the picker and a plain `Icon::Close` button named "Clear date" that returns to `None`.

### 4.4 The drawn field and calendar (`controls/date/**`)

**Field.** The `text_field` chrome around one segment per part, in the locale's order, with its separators, then a trailing `Icon::Calendar` button. Each segment is a focusable surface with the `SpinButton` role.

**Calendar.** A header with the month and year and two chevron buttons, a row of weekday names, and a 6 × 7 grid of days. It always has six rows, so it does not change height between months. In a field it opens in a `Popover` anchored to the field's bottom edge.

| Where | Key | Effect |
|---|---|---|
| Field | digits | fill the segment, and move on when no further digit could fit |
| | Up, Down | step the segment, wrapping within it |
| | Left, Right, Tab | move between segments; Tab leaves after the last |
| | Backspace, Delete | empty the segment; leaving the field with one empty restores its old value |
| | Alt-Down, F4 on Windows, Space on the button | open the calendar |
| Calendar | arrows | a day, or a week |
| | Page Up, Page Down; with Shift | a month; a year |
| | Home, End | the first and last day of the week |
| | Return, Space | choose the day |
| | Escape | close without changing the value |

Return in a segment is not taken, so it reaches the default button. Native pickers keep their platform's own keys. The calendar is one Tab stop, then its two chevrons.

### 4.5 Accessibility, theming, right to left, scaling

- The field is a group named by its label, with the whole value as its value ("15 December 2026"). Segments are adjustable through `AccessibilityRange` (§2.3) and named "Day", "Month", "Year", "Hour", "Minute", "Second" and "AM or PM", from `CalendarLocale`, so they are translated.
- The calendar has the `Calendar` role, its days are `Cell`s named with the full date, and it reports selected, unavailable and "today" in the description. A change of month is announced.
- AppKit's and GTK's own controls bring their own accessibility. A native test checks the name from `Field` reaches them.
- Styles: `text_field`, `toolbar_item` for the chevrons, and one new component style, `calendar_day`, with rest, hovered, pressed, selected, focused and disabled states, from `Label`, `TertiaryLabel`, `Accent`, `TextOnAccent` and the same state washes as `list_row`. A day is square: the larger of `min_hit_target` and the widest day number plus `Space::Xs`.
- Chevrons are named by meaning, previous and next, so they swap with right-to-left layout later.

### 4.6 Performance, tests, scenes

- Opening the drawn calendar: at most 110 widgets (two a day, plus the header) and 5 ms in the core (criterion `controls/calendar_open`). Moving one day repaints two days. Changing the month patches text and creates nothing. Counts gate.
- **Tests.** `Date` arithmetic against a table of known dates for 1600 to 2400, including leap years. Every key in §4.4. Clamping. Every `CalendarLocale` order, 12-hour time, and weeks that start on Sunday, Monday and Saturday. The choice between native and drawn for each row of §4.3's table. With `OnEnd`, choosing a day in the popup commits when the popup closes, with the focus back in the field. Each change while open. The accessible tree of the native and the drawn picker name the same control and value.
- **Conformance**: `date-field-step`, `date-limits`, `date-calendar-choose`, `date-optional`.
- **Scenes**: `gallery.pickers`, `gallery.pickers-calendar-open`, `gallery.pickers-disabled`, `gallery.pickers-error` (inside a `Field`), `gallery.pickers-kit`. The headless clock is fixed (§2.6). A native picker's scene fixes the value, and the "today" outline is kept out of the picture by choosing a month that is not the current one.
- **Left out**: date ranges as one value, choosing several days, calendars other than Gregorian, time zones, relative dates ("tomorrow"), and durations.

---

## 5. Colour picker

### 5.1 Rust API

```rust
ColorPicker::new(colour)                                   // Signal<Rgba>
ColorPicker::new(colour).alpha(true).palette(BRAND)        // Vec<Rgba>, shown as swatches
ColorPicker::new(colour).style(ColorPickerStyle::Inline)   // the panel itself, in the page
ColorPicker::new(tag).style(ColorPickerStyle::Swatches).palette(TAGS)

Field::new("Accent", move || ColorPicker::new(accent))
```

### 5.2 Defaults and overrides

| Behaviour | Default | Override |
|---|---|---|
| Style | `Automatic`: a well that opens the platform's panel | `.style(Well \| Inline \| Swatches)` |
| Alpha | not offered; a chosen colour is opaque | `.alpha(true)` |
| When the signal changes | `ColorUpdate::Live`: while the user drags | `.update(OnCommit)`: on release, or when the panel closes |
| Escape in the flyout | `FlyoutEscape::Revert`: closes it and restores the colour from before it opened, as Escape cancels elsewhere | `.escape(FlyoutEscape::Keep)`: closes it and keeps the new colour |
| A click outside the flyout | closes it and keeps the new colour | none: nothing else tells the user's choice from a cancel, and Escape cancels |
| Swatches | none in `Well` and `Inline`; `Swatches` without a palette shows 12 evenly spaced hues, black, white and two greys, computed and not per theme | `.palette(..)` |
| Hex field | shown in the drawn panel | `.hex_field(false)` |
| Colour space | sRGB, 8 bits a channel: the type is `Rgba`. A colour chosen outside it is converted and clamped. | none in wave 6: `Rgba` is what every prop carries |

### 5.3 Platform mapping

| | AppKit | GTK | Win32 |
|---|---|---|---|
| Well | `NSColorWell`, default style, opening the shared `NSColorPanel` | `GtkColorDialogButton` with a `GtkColorDialog` (4.10) | drawn well and flyout |
| Alpha | the panel's `showsAlpha`, set when this well becomes active | `with-alpha` | drawn slider |
| Live updates | `Live`: the panel is `continuous`. `OnCommit`: it is as well, and the backend keeps the colours to itself until the pointer is let go of (on macOS 27.3 a panel that is not continuous reports nothing at all, and a continuous one no end of a drag). See below for the end of a session. | no (`color_live` off): the dialog reports once, on Select. `Live` behaves as `OnCommit`. | yes |
| Palette | swatches drawn by the core beside the well | the same | inside the flyout |
| `Inline`, `Swatches` | drawn | drawn | drawn |

**When an override selects the drawn well:** `.hex_field(..)` and `.escape(..)`, when set, on AppKit and GTK, whose panels are the platform's own. Alpha and the update policy are wire props. The palette is drawn by the core beside any well.

**The shared panel on AppKit.** `NSColorPanel` edits one well at a time. A session starts when a well becomes active and ends when another well becomes active, the panel closes, or the well is disabled or hidden. At its end the backend sends `ColorChanged` with `committed: true` and the last colour, if the colour changed and was not committed yet. When A is active and the user clicks B, A commits first, then B starts with its own colour, so A's colour never reaches B. AppKit can have several wells active at once (`activate:` with `NO`, a Shift click); one of ours always is the only one. A destroyed well sends nothing. A colour still on its way as the well is disabled or hidden, or as an alert blocks its window, is dropped, not committed, and the well shows the app's again.

**An app that answers.** The app may refuse a colour of a drag, or put another in its place. It hears of each colour once with `committed: false`, its answer is shown and not reported back, and as the pointer is let go of it hears of one final colour: the one that stands, its own. That one is no new choice: it keeps the alpha the app gave it, also with `.alpha(false)`, where only a colour the user chose is opaque. The core decides that, by comparing with the app's colour. A move that stays on the same colour, past the edge of the square, says nothing. The drawn picker does the same.

**The dialog on GTK** knows nothing of the app's changes. While the user has not touched it, it takes the app's new colour, so that Select changes nothing. From the first colour they pick in it the choice is theirs until it closes, whatever the app does, and wins on Select. Picking the very colour it shows for the app's counts as not touching it. `.alpha(..)` applies to an open dialog as well.

**Props that change while it is open.** A new colour from the app is shown and becomes what Escape restores. Turning alpha off removes the slider and makes the colour opaque at the next change.

`NSColorPanel` belongs to the app, not to a window. The backend deactivates a well when it is destroyed, disabled or hidden, or its window closes, so the panel never edits a colour that is gone. An app may use the panel itself: it stays open if it was open before our session, and has its `continuous` and `showsAlpha` back when no well of ours is active. `AlertBehavior` blocks it as any window of the app (the event filter from PR #87 did not cover the panel; since W6-K3 it does, and a colour that reaches the well all the same is put back).

### 5.4 The drawn panel (`controls/color/**`)

Top to bottom: a saturation and brightness square, a hue slider, an alpha slider when asked for, then a preview, a hex field and the palette.

- The square is three `Shape`s: the pure hue, a horizontal gradient from white to clear, and a vertical one from clear to black. The hue slider is a seven-stop gradient. This is why `Prop::Gradient` exists (§2.3). It is a general primitive, also open to apps. **Without `shape_gradients`** the square is a 12 × 8 grid of flat swatches and the sliders use the normal slider track.
- The panel keeps hue and saturation itself, so dragging to black and back returns to the same colour.
- The flyout opens in a `Popover`. What Escape and a click outside do is in §5.2.

| Key | Effect |
|---|---|
| Arrows on the square | 1% of saturation or brightness; with Shift, 10% |
| Arrows on a slider | 1 step; Page Up and Down 10; Home and End the ends |
| Arrows in the palette | move between swatches; Return or Space chooses |
| Hex field | `RGB`, `RRGGBB`, and `RRGGBBAA` with alpha, with or without `#`; applied on Return or when it loses focus; anything else restores the old text |

### 5.5 Accessibility, theming, scaling

- The well has the `ColorWell` role, its label as the name, and as its value a spoken colour: a name from a table of 24 hue, lightness and greyness bands ("dark blue") followed by the hex code. The square is a group of two surfaces with the slider role and an `AccessibilityRange` (§2.3), "Saturation" and "Brightness", so a screen reader can set each one. Without `accessibility_range` they are read only, and the hex field sets the colour. Swatches are radio buttons with the same spoken names, or the app's (`.palette_named(..)`). Strings come from `ColorStrings`, plain data.
- Styles: `text_field` for the hex field and `slider_thumb`. One new style, `swatch`: the radius, the border, and the selected ring. A swatch's border uses `Separator`, so a colour like the background still has an edge; the selected ring uses `FocusRing`'s colour outside the swatch, at 3:1 against the window. No new token.
- Sliders and the square run from leading to trailing, so they mirror when the toolkit does (§1.3); hex text always reads left to right.
- The panel is 240pt wide at a 13pt body font and scales with it, from `min_hit_target` multiples.

### 5.6 Performance, tests, scenes

- A drag step costs at most 6 `SetProp`s and no layout outside the panel; 1 ms core time (`controls/color_drag`). The count gates.
- **Tests**: conversion to and from `Rgba` for all 4,096 colours with 4 bits a channel comes back equal; keeping the hue through black and grey; every key; hex parsing; `OnCommit`; both Escape policies; an assistive client that sets saturation and brightness through the platform's interface, on each backend; on AppKit, switching the active well in the middle of a change; the fallback without gradients; `color_live` off.
- **Conformance**: `color-well-set`, `color-well-alpha`, `shape-gradient`. Native panels cannot be driven by the conformance scripts, so each native test sets the panel's colour through the platform's API and asserts the event.
- **Scenes**: in `gallery.pickers`, plus `gallery.pickers-color-open` (drawn), `gallery.pickers-swatches` and `gallery.pickers-color-no-gradient` (headless layout only).
- **Left out**: an eyedropper in the drawn panel (the AppKit and GTK panels have their own), wide gamut, CMYK and other models, gradients as a value, and recent colours.

---

## 6. Terminal cell grid

### 6.1 What it is, and is not

`CellGrid` shows a grid of character cells, keeps a history above it, and reports what the user types. It does not interpret escape sequences and does not run a process: the app's own emulator does (a crate such as `alacritty_terminal` or `vt100`), and writes the resulting cells. Parsing is a large, separately maintained subject with good crates, and an app that shows a log or a hex dump does not need it.

Appliance is the first user, for its console. `LogView` remains the right choice for plain output.

### 6.2 Rust API

```rust
let console = CellGridHandle::new();
let sender = console.sender();                       // CellGridSender: Clone + Send + Sync

CellGrid::new(&console)
    .label("build-01 console")
    .on_input(move |input| pty.write(&encode(input)))
    .on_resize(move |size| pty.resize(size.columns, size.rows));

// On the reader thread, after the emulator has taken a chunk of output:
sender.update(|frame| {
    frame.scroll(0..24, 3);                          // the top 3 lines go to history
    frame.put(23, 0, "$ cargo test", CellStyle::new().foreground(Ansi::Green).bold());
    frame.clear(22, 0..80);
    frame.cursor(Some(CellCursor::new(23, 12)));
});
```

```rust
pub enum CellInput {
    Text(String),                                    // typed or composed text
    Key { key: Key, modifiers: Modifiers },          // arrows, Return, Tab, F-keys, Ctrl-C, …
    Paste(String),
    Pointer(CellPointer),                            // only with CellMouse::Report
    Focus(bool),
}
pub enum CellColor { Default, Ansi(Ansi), Indexed(u8), Rgba(Rgba) }
```

`CellStyle` has a foreground, a background, bold, dim, italic, underline (`None | Single | Double | Curly`), strikethrough, inverse and hidden. The core resolves inverse, dim, hidden and colour indexes into a `CellPaint`, so backends see only final colours.

`CellFrame` also has `echo()` (§6.8), `resize` (which drops lost rows from the top into the history), `clear_all`, `clear_history`, `replace_history(lines)` for an emulator that reflows, and `title`. `CellGridHandle` has `size`, `selected_text`, `select_all`, `clear_selection`, `copy`, `scroll_to_end` and `focus`.

**Threads.** The handle owns a screen behind a mutex. `update` locks it, runs the closure on the calling thread and marks what changed. The UI thread takes the changes at most once per frame and sends one `UpdateCells`. Edits apply in order to the handle's screen, and what is sent is the difference to the viewport last delivered (§2.4). Frames the user could never have seen are merged, so a fast writer is never queued and memory does not grow. This differs from `LogSender`, which must deliver every line. Order within one sender is kept; the screen always shows the latest state. If the lock is held when the UI wants it, the UI does not wait: it leaves a flag and tries again next frame. A writer that sees the flag lets the UI go first before it takes the lock again, so the UI never misses two frames in a row for one `update` that returns.

### 6.3 Defaults and overrides

| Behaviour | Default | Override |
|---|---|---|
| Typing | on when there is an `on_input`; otherwise read-only, and keys go on to the window | `.mode(Interactive \| ReadOnly)` |
| Size | as many whole cells as fit, reported by `on_resize`; the rest is padding | `.size(GridSize::Fixed { columns, rows })`: the widget takes that natural size and does not report one |
| Font | the platform's monospaced font at body size | `.font_size(Length)`, `.font(FontFamily)`; only monospaced families are accepted |
| Line height | the font's natural height, so box drawing joins | `.line_height(1.2)` |
| Colours | the theme's `terminal` style (§6.6) | `.palette(TerminalPalette)`, or `Rgba` per cell |
| Minimum contrast | `AsGiven`: colours the program sends are shown as sent | `.minimum_contrast(AtLeast(4.5))`: the foreground is moved along its lightness until it reads |
| History | 10,000 lines kept by the handle | `.history(Lines(n) \| None)` |
| New output while scrolled up | the view stays on what the user is reading | `.follow(WhenAtEnd \| Always \| Never)` |
| Typing while scrolled up | returns to the end | `.scroll_on_input(false)` |
| Cursor | a block, blinking at the platform's rate; an outline while unfocused; steady under reduced motion | `frame.cursor(..)` sets shape and visibility, `.cursor_blink(Platform \| Always \| Never)` |
| Pointer | `CellMouse::Select`: drag selects | `.mouse(Report)`, a signal, so the app turns it on when its program asks. Shift-drag still selects. |
| Selection | by character; double click a word, triple click a line; Alt-drag a block | `.word_separators(..)`; `.selectable(false)` |
| Copying | trailing blanks removed, wrapped lines joined | `frame.put` marks wrapped lines (`.wrapped(true)`); `.copy_on_select(true)` |
| Ctrl-C on Windows and Linux | copies while there is a selection and clears it, otherwise goes to the program | `.copy_key(CtrlShiftOnly)` |
| Option on macOS | types the layout's characters | `.option_key(Meta)` |
| Tab | goes to the program | `.tab_key(MovesFocus)` |
| Context menu | Copy, Paste, Select All, Clear | `.context_menu(..)`, or `.no_context_menu()` |
| New output for screen readers | `Announce::Output`: new lines read politely, at most 5 lines a second, "and 120 more lines" for the rest. Echo of typing: §6.8 | `.announce(Off)`; `frame.echo()` |

**No override, with the reason.** A wide character always takes two cells: the program and the grid must agree on it, by the width table of `unicode-width`, which emulators also use. Ctrl-Tab always leaves the grid, so a keyboard user is never trapped.

### 6.4 Input

**One table, in order.** The first step that takes a key press ends it. The backend does step 1. For the rest it sends `KeyDown`, as for any focusable surface, and the core's claim (`UiCore::key_consumed`) says whether the key goes on to the window. So steps 2 to 7 exist once, in the core.

| Step | Takes | Result |
|---|---|---|
| 1. Text system: input method, dead keys, layout | **every** key press from the first one on, whether or not there is marked text, except: ⌘ combinations on macOS; Option combinations with `.option_key(Meta)`; Ctrl combinations that the layout gives no text for | composition: `CellComposition`. Committed text: `CellText`, once. **If the input method consumed the press, it ends here, even when it produced neither.** Only a press it did not take goes to step 2. |
| 2. Focus escape | Ctrl-Tab, Ctrl-Shift-Tab; with `.tab_key(MovesFocus)` also Tab and Shift-Tab | moves the focus |
| 3. App's own list | shortcuts in `.pass_through([..])` | goes on to the window |
| 4. Clipboard | macOS: ⌘C, ⌘V, ⌘A. Elsewhere: Ctrl-Shift-C, -V, -A, Ctrl-Insert, Shift-Insert, and Ctrl-C while there is a selection (`.copy_key`) | copy, paste, select all |
| 5. History | Shift-Page Up, Shift-Page Down, Shift-Home, Shift-End, if the grid has a history | scrolls it |
| 6. Window shortcuts | macOS: every other ⌘ combination. Elsewhere: every other Ctrl-Shift-letter, and Alt-F4 | goes on to the window's key equivalents and menus |
| 7. The program | everything else: arrows, Return, Escape, Tab, Backspace, function keys, Ctrl with a letter | `CellInput::Key` |

- **Steps 1 and 7 never report the same press.** Text arrives as `Text` only, any other key as `Key` only.
- **AltGr** is step 1: the layout gives it text, though Windows reports it as Ctrl with Alt.
- **Two shortcuts for one key.** An app menu with Ctrl-Shift-V does not fire while the grid has focus, since step 4 comes first. With the shortcut in `.pass_through` it does, and the grid does not paste. On macOS ⌘C and ⌘V arrive through the Edit menu's standard actions, once.
- **Return, Escape and Tab** belong to the program, so the default and cancel buttons do not fire while the grid has focus.
- **Read-only** (`.mode(ReadOnly)`, or no `on_input`): step 1 is skipped. Steps 2 to 5 hold, without paste. In step 5 the plain arrows, Page Up, Page Down, Home and End scroll too. Every other key goes on to the window.

**Composition.**

| | |
|---|---|
| Marked text | drawn at the cursor, underlined, over the cells and not in them |
| `caret` | the number of characters (Unicode scalar values) before the caret. Backends convert from UTF-16 units or bytes. |
| Candidate window | below the cell the caret is in: the cursor's cell plus the cells of the marked text before the caret, held inside the grid's edge |
| Commit | one `CellText`, then one `CellComposition` with empty text. Return that accepts a candidate does nothing else. |
| Cancel, by Escape or the input method | an empty `CellComposition`. The program does not get the Escape. |
| The grid loses focus, becomes read-only or is destroyed | the input method is reset and the marked text dropped: nothing is sent to a program the user has left |

How a press is known to be consumed, and how a commit arrives once: on AppKit a press that comes back as `doCommandBySelector:` was not consumed and goes on to step 2 with the original event; every other press was, and only `insertText:` commits. On GTK `filter_keypress` returns whether it was consumed, and the `commit` signal is the only source of text, also for plain typing. On Win32 `VK_PROCESSKEY` means consumed. A result string is taken from `WM_IME_COMPOSITION` and that message is not passed on, so it does not come again as `WM_CHAR`; plain typing comes from `WM_CHAR`, and a press taken by steps 2 to 7 is not translated.

**Paste.** The core asks with `PasteCells`, for step 4 and for the context menu's Paste, and the backend answers with `CellPaste`. That is the only time the clipboard is read. An app should wrap a paste for its program itself (bracketed paste).

**Selection** lives in the core, by line number, so it stays on its text as output scrolls. Writing over selected cells clears it. Dragging past an edge scrolls.

### 6.5 Platform mapping

| | AppKit | GTK | Win32 |
|---|---|---|---|
| View | one layer-backed `NSView` in an `NSScrollView`, drawing only changed rows with Core Text | a `GtkWidget` with `GtkScrollable`, one cached render node per row | a child window with Direct2D and DirectWrite; a retained bitmap, changed rows only |
| Scrolling | native, to the pixel; the view draws one extra row | the same | wheel and touchpad to the pixel, with the indicator W6-F built for the table |
| Text and composition | `NSTextInputClient` | `GtkIMMulticontext` with its client widget and cursor location; `filter_keypress` on every press | `WM_CHAR` and `WM_IME_*`, candidate window at the cursor |
| Accessibility | text-area role with "terminal" as its description: value, lines, visible range, selection | `GtkAccessibleText` with the terminal role, both in 4.14 | UIA `TextPattern`, document type (*confirm* what Narrator reads) |

**All three.** Cells are placed on whole device pixels: the width and height from `cell_metrics` are rounded up at the window's scale and sent again when it changes. Glyphs are positioned per cell, never by the run's own advances. Ligatures are off. A missing glyph uses the platform's font fallback, scaled down if it is wider than its cells. Box drawing and block characters (U+2500 to U+259F) are drawn as geometry, from one core function, `cells::box_glyph(char, size) -> Vec<BoxPart>`, so lines join on every platform at every scale. Everything else is text.

**Fallback without `cell_grid`.** A read-only `Scroll` with one monospaced label per visible line, in one colour. Input is not reported and `.on_input` warns once.

### 6.6 Theming

A new component style, `terminal: TerminalStyle { background, foreground, cursor, cursor_text, selection, selected_text, unfocused_selection, unfocused_selected_text, palette: TerminalPalette }`. The backgrounds and text use `ControlBackground`, `Label`, `Accent` and the unfocused and focused selection tokens. They reach the backend as the reserved paints of §2.4. `TerminalPalette` is the 16 ANSI colours. Indexes 16 to 255 are the standard 6 × 6 × 6 cube and grey ramp, computed.

The ANSI colours are given here as a rule, not as values, because the theme's colour method is changing. Each is solved from its hue against the toolkit's default terminal background, in each appearance. Presets and kits use the same solver the kit uses for status colours.

**Contrast.** Every text colour the toolkit supplies is at least 4.5:1: default text and the ANSI colours on the default background, the cursor's text on the cursor, and selected text on the selection, focused or not. The ANSI entries that cannot be, by their nature:

| Index | Where | Why |
|---|---|---|
| 0, black | dark appearance | black text on a dark background. Made light enough to read, it would no longer be black, and programs use it as a background. |
| 15, bright white | light appearance | the same for white on a light background |

These two have no minimum. The greys, 7 and 8, do meet 4.5:1 in both appearances. The other bright colours are lighter than their normal ones in dark and darker in light. `contrast_issues` checks the 15 entries of each appearance that are not listed, and the cursor and selection pairs.

A colour the app or its program supplies is the app's: `Rgba`, `.palette(..)`, the fixed indexes 16 to 255, and any foreground on a background other than the default. It is shown as given, unless `.minimum_contrast` is set.

Changing the theme resends the paint table, the reserved paints included, and no text.

**Text scaling.** The font size is the body size of the platform, so it follows what the backend reports, and the grid offers fewer cells at 200%. **Right to left.** Columns always run left to right, as programs address them by number. Right-to-left text is shown in the order the program wrote its cells, which is what terminals do.

### 6.7 Performance and memory

The terms are those of §1.3. **Fixture**: 200 × 60 cells of ASCII in 16 paints, 2,000 paint changes a screen, a 10,000-line history, one style a word.

| Target | Number | How measured |
|---|---|---|
| A whole new screen | 3 ms core time | `cells/full_frame` |
| The same, drawn natively | render duration 8 ms on an M-series Mac | `frame_times()`; reported |
| Full-screen redraw for 10 seconds | dropped frames under 1% at 60 Hz | native run; reported |
| A writer at 20 million cells a second on another thread | at most one `UpdateCells` a frame, never two frames in a row without one, and a key press handled within 2 frames. The screen shows a frame number the writer puts in the corner: it changes at least 25 times a second. | headless for the patches, gates; native, reported |
| One typed ASCII character | 1 run of 1 cell and 1 cursor; under 64 bytes | count; gates |
| Output that scrolls by one line of 80 ASCII characters in one paint | 1 shift and 1 run; under 160 bytes | count; gates |
| Scrolling the history by one line | 1 shift, and runs for 1 row only | count; gates |
| Memory | 8 bytes a cell, and blank line ends are not stored: under 18 MB for 10,000 lines of 200 columns | counting allocator |

A backend holds only the rows on screen plus one. The history stays in the core.

### 6.8 Accessibility

- The grid has the `Terminal` role, its label, and a value. **On AppKit the value is the whole text** (history and screen), consistent with `AXNumberOfCharacters` and the ranges, as Terminal.app does; the visible part is `AXVisibleCharacterRange` (coordinator's ruling on #141, W6-E). **On GTK it is the whole text too** (the `GtkAccessibleText` contents, consistent with the character count and the line lookups; W6-H). **On Win32 it is the whole text too** (the Value pattern's value, the same text as the Text pattern's document range, read-only; W6-J). The caret follows the cursor. Select All and Copy work from the keyboard and the context menu.
- **The text a client reads is a published snapshot.** Each time the UI takes the writers' changes, it publishes an immutable `CellText`: the history in shared blocks, the screen, the caret and the selection. `UiCore::cell_text` returns the latest one. It never takes the screen's lock, so a client's query does not wait for a writer.
- **Offsets.** The text is the lines joined with `\n`, without trailing blanks; a wide character is one character. On AppKit, GTK and Win32 a line the program wrapped (`Put::wrapped`) has no `\n` after it, as Copy gives it, so the value, the ranges, the selected text and the bounds all count in one text (coordinator's ruling on #141). Offsets count characters, and AppKit's are converted to UTF-16 units. A range remembers line numbers, so it stays on its text as output arrives. When its lines leave the history it moves to the first one left.
- **A client that selects text** sends `CellSelectRequested`. The core owns the selection and answers with a patch.
- History is readable without scrolling on AppKit and UIA, whose text range covers it, and on GTK through `GtkAccessibleText`.
- **GTK 4.14 can read the selection but not set it**: `set_selection` came in 4.22. There a client's request to select does nothing, and users select with the pointer or Select All.

| Platform | Sequence for the native test | Expected |
|---|---|---|
| AppKit | read the value, the line of the insertion point and the string of that line; set the selected range. Also, with the history at its default maximum and 200-column lines: the value, the number of characters and the string for a range | the whole text (its visible character range is the visible text), the cursor's line; the selection changes |
| Win32 | `TextPattern.DocumentRange`, move to the last line, `GetText`; `Select` | the last line; the selection changes |
| GTK | the text, the caret offset and the selection over AT-SPI | the same values as `cell_text` |

Each runs while a writer holds the lock for 200 ms, and must answer within 20 ms.

**Announcements** use `Announce` and follow §6.3. A program usually echoes what the user types, and a screen reader has already spoken the key. An emulator hands over cells, not causes, so the grid cannot know which text is an echo. An app that knows calls `frame.echo()`, and that frame's new text is not announced. Otherwise the grid guesses: text that equals what was typed in the last half second and appears at the cursor is taken as an echo. **This is best effort**: an echo that comes later is read out, and output that happens to match is not.

### 6.9 Tests and scenes

- **Unit**: the vectors of appendix B, through an independent patch applier and through the core's diff; 10,000 random frames, drained at random moments, where applying the patches gives the reference screen's viewport; wide and combining characters at the right edge; every selection mode; copy text; a paint id reused while the history keeps its style; `box_glyph` edges meeting at 1×, 1.25×, 1.5× and 2×.
- **Conformance**: `cells-type`, `cells-keys` (each step of §6.4's table, with a default button and a menu with Ctrl-Shift-V in the window, with and without `pass_through`), `cells-compose`, `cells-select-copy`, `cells-scroll-history`, `cells-resize`, `cells-paste`, `cells-focus-escape`.
- **Keys, native**: text with AltGr; a dead key and its letter; a Chinese or Japanese commit with Return; a composition cancelled with Escape; a composition when the focus leaves; a press the input method takes without any text or composition, which must reach neither the program nor the window. Each asserts the exact events.
- **Threads**: 4 writers and a resizing window for 10 seconds, with no torn line (each writer fills a line with one character).
- **Scenes**: `gallery.terminal` (the 16 colours, styles, a box-drawn table, wide characters, the block cursor), `gallery.terminal-selection`, `gallery.terminal-unfocused`, `gallery.terminal-kit`. The cursor does not blink in a capture. Headless baselines list each row's text and paints.
- **Example**: the gallery page replays a recorded session from a file of frames. No shell is started.

### 6.10 Left out of wave 6

Escape-sequence parsing and a process launcher; an encoder from `CellInput` to bytes; images (Sixel, Kitty); hyperlinks; ligatures; search in the history; reflowing history when the width changes (an emulator that reflows calls `replace_history`); a history owned by the app; split panes and tabs.

---

## 7. Form-row icon and subtitle

### 7.1 API

```rust
Section::new("Network")
    .field(Field::toggle("Wi-Fi", wifi).icon(Icon::Wifi).subtitle(network_name))   // Signal<String>
    .row(NavigableRow::new("Bluetooth", open).icon(Icon::Link).subtitle("2 devices").value("On"))
    .content(LabeledContent::new("Disk", usage).icon(Icon::Folder))
```

`Field`, `LabeledContent` and `NavigableRow` each gain two props:

- `icon: Option<RowIcon>`, the list row's type, so a semantic icon or a platform symbol;
- `subtitle: Option<Bound<String>>`, which is empty when the string is.

**Subtitle or help?** A subtitle says what the row is or its present state ("Connected to Home"). Help says how to use the control ("Turn this off to save power"). A row may have both. `help` does not change.

### 7.2 Where they go

| Presenter | Icon | Subtitle |
|---|---|---|
| Grouped rows | leading edge, centred on the row | under the label, above error and help |
| Stacked labels | before the label, on its first line | under the label, above the control |
| Label column | before the label, inside the label column | under the control, above error and help, so the label keeps its control's baseline |

### 7.3 Defaults and overrides

| Behaviour | Default | Override |
|---|---|---|
| Alignment of rows without an icon | in a grouped section where any row has an icon, the other rows' labels start at the same edge | `Section::icon_column(IconColumn::PerRow)`. `IconColumn::Automatic` is the default. |
| Separators | start at the labels' edge, as today's do | follows `icon_column` |
| Icon size | `LayoutMetrics::row_icon_size` | none: one size per form keeps labels aligned, and the metric is a theme value |
| Icon colour | `SecondaryLabel`; `TertiaryLabel` when the section is disabled | `.icon_color(Color)` |
| Subtitle length | two lines, then an end ellipsis | `.subtitle_lines(n)`, 0 for no limit |

A subtitle wraps to two lines here but one in a `ListRow`, because a form row has no fixed height and the user reads it once.

### 7.4 The rest

- **Platforms.** Composed by `Form` on every backend, with no protocol, capability or native mapping. `icons` off draws the bundled icon, as elsewhere.
- **Keyboard, focus, drag.** No change. Clicking an icon or subtitle does what clicking the label does.
- **Accessibility.** The icon is decorative. The control's description becomes the subtitle, then the error, then the help. A change of the subtitle updates the description and is not announced.
- **Re-presentation.** A change of presenter or window width moves the icon and subtitle without rebuilding the control, as for help. A subtitle that changes sets text only; from empty to not empty also moves frames.
- **Theming.** `Footnote` and `SecondaryLabel`, as help has. Nothing new.
- **Cost.** At most 2 more widgets for a row that uses both, none for a row that uses neither. Existing goldens do not move. Both are asserted.
- **Scaling.** At 200% the icon grows with `row_icon_size` and nothing is clipped, headless.
- **Tests.** Each presenter under each idiom with none, one and both, `leading_edges_align` over the labels of a mixed section, long words in both, the description order, a live subtitle, keyed rows whose icon comes and goes, and the composite kinds' new props.
- **Scenes.** `gallery.forms-rows` in light and dark. The three presenters in the headless baselines.
- **Left out.** Coloured icon tiles in the System Settings manner, which need a badge style and contrast pairs of their own; images as icons; a view in the icon slot.

---

## 8. The design system in TypeScript (WS-8 Phase D)

The specification in `DESIGN_REVIEW.md` §4 (WS-8, Phase D) stays the base. This section brings it up to date and splits it into two phases. Where they differ, this section wins.

### 8.1 What changed since it was written

| The old text | Now |
|---|---|
| "Register the wave 4 shell components as composite kinds" | Partly done. The schema exports 38 composite kinds, with `NavigationSplit`, `Sidebar`, `Tabs` and `StatusBar` among them. Commands, toolbars, alerts, dialogs, toasts and context-menu contents are not views and need ops (§2.5). |
| "Generated typed wrappers for every composite kind" | Still to do. The JS package has wrappers for the primitives only: nothing in `index.js` creates a composite or sends `SetTheme`. |
| `designKit` and `theme` on `App` and `ThemeScope` | Still to do. The op exists. |
| — | `WindowOptions` carries `autosave` (version 10), `activation` (version 12), `controls` and `placement` (version 13), and alerts carry `AlertBehavior` (version 12), `presentation` and `suppression` (version 13). Nor have `Dismissal`, `Slider::step`, `App::standard_menu_bar`, `MenuPresentation` (`App::menu_presentation`, `MenuBar::presentation`, `Menu::presentation`, `Toolbar::overflow_presentation`), or a web view's `on_load_failed`, `max_restarts` and `reload`. None has a TypeScript API. |
| — | Binding gaps from the backlog: `LogView`'s `wrap` and a sender, `ListRow` disabled and test id, `Sidebar` options, `rows_keyed`, `NavigableRow`, `Section.enabled`, `SettingsNavigation`, the `detail` slot. |

### 8.2 API

```ts
import { run, showAlert, signal, ui, designKit, RowStore } from 'aluminium';
const { Form, Section, Field, Switch, Table, Page } = ui;

run({
  title: 'Virtual Machines',
  autosave: 'main',                 // omitted: the frame is not saved
  activation: 'auto',               // 'auto' | 'always' | 'never'
  theme: designKit({ name: 'Tangerine', accent: '#E8590C', radius: 10, density: 'comfortable' }),
  commands: {
    standard: true,                 // or { edit, window, quit }; omitted: none, as Commands::new()
    groups: [
      { group: 'file', items: [{ id: 'vm.new', title: 'New Machine', onInvoke: create }] },
      { group: { title: 'Machine' }, items: [
        { id: 'vm.delete', title: 'Delete…', icon: 'delete', role: 'destructive',
          enabled: () => selected.get().length > 0, onInvoke: remove },
        { submenu: 'Move to', items: moveCommands },
      ] },
    ],
  },
  toolbar: [{ command: 'vm.delete', placement: 'primary' }, { search: filter, prompt: 'Search' }],
}, () => Page({}, Table({
  label: 'Virtual machines',
  items: vms,                       // RowStore, signal, closure or array
  key: vm => vm.id,
  columns: [
    { id: 'name', title: 'Name', cell: vm => ({ text: vm.name, icon: 'terminal' }),
      sortBy: (a, b) => a.name.localeCompare(b.name) },
    { id: 'cpu', title: 'CPU', cell: vm => ({ number: `${vm.cpu}%` }) },
  ],
  multiSelection: selected,
})));

async function remove() {
  const choice = await showAlert({
    title: 'Delete this machine?',
    message: 'You can’t undo this action.',
    style: 'warning',
    buttons: [{ title: 'Delete', role: 'destructive' }, { title: 'Cancel', role: 'cancel' }],
    behavior: 'block',              // 'block' | 'blockApp' | 'nonBlocking'
  });
  if (choice === 0) { /* … */ }     // the index given, or null when closed without a button
}
```

**Rulings.**

1. **Two layers, one namespace each.** The design-system components are in `ui`. The existing top-level primitives keep their names and meaning, since `Button`, `List`, `Switch` and ten more exist in both and changing one under an app's feet would break it. Documentation and examples use `ui`.
2. **Props objects.** A component takes `(props, ...children)`. A prop that changes takes a value, a signal or a closure. A prop marked `bound` in the schema takes a signal for two-way binding. Slots are props that hold a view, or children where the kind has one main slot.
3. **Generated.** `ui.d.ts` and `ui.js` come from the schema (`aluminium_capi::schema`), so a new composite kind appears without hand-written code. Only adapters over closures are written by hand: `List`, `Table`, `CellGrid`, and the functions that are not views. The parity test covers both.
4. **`showAlert` returns a promise** that resolves once, to the index in `buttons`, or `null`. It resolves `null` when the window closes first. Rust drops its callback there, but a promise that never settles would hold the awaiting function for ever. Omitting `window` uses the window whose handler is running, else shows an app alert, as `show_alert` does.
5. **Defaults come from the schema**, as `run`'s do now, so they cannot drift from Rust's. `showAlert` without `behavior` blocks.
6. **Handlers belong to what was shown.** Each registered callback has an id (§2.5). A menu opened for machine A runs A's handler, even if the command was replaced while the menu was open. The package keeps a callback until `CallbacksRetired` names it. Cell views follow the same rule. The app sees none of this.
7. **Handlers cannot veto**, because the app runs in a Worker on Node and Bun. Enabled and checked state is pushed (`SetCommandState`), never asked for.

### 8.3 Lists, tables and the cell grid

- Items stay JavaScript objects. The package builds each row's record and sends the whole set once, then only splices, through a new `stream` prop `rows` on `List` and `Table` (`{ at, remove, insert }`, `{ from, count, to }`, `{ at, set }`, `{ order }`). A stream write is taken in order and never replaced by a later one. The existing `items` prop keeps working.
- `RowStore` in JS has the Rust store's methods. A closure or signal is compared by key, then by object identity: an unchanged object costs no call to `cell`.
- Sorting runs in JavaScript and sends the new order as one `{ order }`, a list of old indexes. The rows keep their keys, so the selection, the ids and a focused editor survive. The core always sees `SortMode::App`.
- **Text is sent for every row; views are built only for rows on screen.** The records cost the same whatever `buildRows` says. What `'visible'` saves is native rows, hosted views and core widgets. The records carry `disabled` and the text, so selection and search need no `row_info`.
- A cell with a view (`{ view: () => … }`) is built when its row is: the core asks with `CellsWanted`, which names the factory that row's record registered, the package runs it and answers with `AttachCell`, and the cell stays empty for the one hop it takes to the Worker. `CellsReleased` disposes the cell's scope, also when the answer came too late (§2.5). Text cells have no such gap. This is the one place where TypeScript differs from Rust, and the docs say so. Replacing a row's object registers its views anew, which rebuilds them; a view whose state must survive that reads a signal instead.
- `CellGrid` takes frames through `Op::UpdateCells`: ordered edits, as in Rust, joined per animation frame in the package.
- **`buildRows: 'all' | 'visible'`** on `ui.List` and `ui.Table`, with Rust's defaults, read from the schema: `'all'` for a list, `'visible'` for a table. `docs/TYPESCRIPT.md` shows it in the first `List` example. The published native library is a release build, where Rust's warning is compiled out, so the package prints the same one itself, with `console.warn` and the TypeScript spelling. It knows the row count and the props. It prints nothing when `NODE_ENV` is `production`.
- **Target**, for three text cells of 12 ASCII characters and numeric keys: 100,000 rows in a `Table` are sent and shown in 250 ms on Node (M-series Mac), and one changed row is one op under 200 bytes. The byte count gates.

### 8.4 Not in TypeScript in wave 6

Status items, the activation **policy**, popovers with app content, the `Settings` window, web view navigation decisions and panic hooks. `docs/TYPESCRIPT.md` "Gaps" lists them. The ported showcase is Notes without its Settings window.

---

## 9. Phases

### 9.1 Order

Two agents at a time. Each row of the table is one slot, and its two phases touch different files. A phase starts when its dependencies are on `main`.

| Slot | Agent 1 | Size | Agent 2 | Size |
|---|---|---|---|---|
| 1 | **W6-A1** Protocol: types and encoding (WS-1 E) | L | **W6-B** Form-row icon and subtitle (WS-10 C) | S |
| 2 | **W6-A2** Protocol: reference, ops, routing, harness (WS-1 E) | L | **W6-K1** Drawn date picker (WS-2 D1) | M |
| 3 | **W6-C** Rows core, `List`, `Table` (WS-10 D) | L | **W6-D** Cell grid core (WS-1 F) | L |
| 4 | **W6-E** Cell grid on AppKit (WS-4 F), the first of the three | L | **W6-F** Table on Win32 (WS-5 F) | L |
| 5 | **W6-G** Table on AppKit (WS-4 G) | L | **W6-H** Cell grid on GTK (WS-6 F) | M |
| 6 | **W6-I** Table on GTK (WS-6 G) | L | **W6-J** Cell grid on Win32 (WS-5 G) | L |
| 7 | **W6-K2** Gradients, adjustable surfaces and the drawn colour picker (WS-2 D2) | L | **W6-L1** TypeScript: components, themes, alerts (WS-8 D1) | L |
| 8 | **W6-K3** Native pickers (WS-2 D3) | M | **W6-L2** TypeScript: commands, new widgets, examples (WS-8 D2) | L |
| 9 | **W6-M** The wave gate (WS-7 F) | S | W6-L2, if it still runs | |

**Why this order.** The protocol is first, so there is one version bump. It is two phases because the reference, the routing and the harness are a session of their own. Appliance waits for the grid on macOS, so W6-E is the first backend phase. Tables come before the native pickers because they are the larger gap (H16) and the riskier work. Each backend crate has one agent at a time.

**What may move.** W6-L1 needs only W6-A2, so it can take any free slot after slot 2. W6-K2 touches all three backends, so it never runs beside a backend phase. If agents are short, drop from the end: W6-K3 (the drawn pickers already work everywhere), then W6-K2. W6-M comes after every widget phase that is not dropped. Its visual checks run beside W6-L2.

**The wave ends** with the owner's sign-off, after W6-M **and** W6-L2, since L2 delivers half of decision W6-4. Only the owner can defer L2 and sign off without it.

**Starts when** wave 5 is signed off (`wave5-done`). W6-A1 and W6-B may start earlier, once PR #87 and 5b's core-layout phase have merged: W6-A1 touches the alert and window types, W6-B touches `form.rs` and shares the row text rules.

### 9.2 Rules for all phases

`DESIGN_REVIEW.md` §4.0 applies, rules 10, 11, 15 and 16 above all. Also:

- The gate, snapshot approval, expected-failure and `native` label rules of wave 5 hold.
- A phase that turns a capability on adds its row to the contract's capability table, deletes its expected-failure lines, and lists every *confirm* item of its section with the result.
- A core phase lands with its capability off on the native backends, its fallback working, and its scenarios listed as expected failures with the backend phase as owner.
- `schema.js`, `wire.d.ts`, the C header and the snapshots are generated. Two phases in one slot may both change them; whoever merges second regenerates them and lists them in the PR.
- **Edits outside a phase's files** are the ones its "By exception" line names. Each is small and listed in the PR.
- **Shared lists.** `lib.rs`, `prelude`, the gallery's page list and `gallery.scenes` get one added line or block per phase; whoever merges second resolves it.
- Each phase updates `docs/WIDGETS.md` or `docs/COMPONENTS.md` and `docs/BACKEND_CONTRACT.md` for what it adds, and reports its §3.8, §4.6, §5.6 or §6.7 numbers.

### 9.3 W6-A1 and W6-A2 — Shared protocol

**W6-A1, types and encoding. Owns** `protocol.rs`, `backend.rs`, `tree/wire.rs`, `tree/wire/**`, the `Op` and `AppEvent` types in `tree/mod.rs`, the schema generator (`aluminium_capi::schema`), `docs/BACKEND_CONTRACT.md`, `docs/BINDINGS.md`. By exception: the regenerated `packages/aluminium-ts/{schema.js,wire.d.ts}` and C header; `metrics.rs` for the trait methods of §2.6; wildcard arms in the backends if the compiler asks; and `theme/components.rs`, where it declares `table_header`, `terminal`, `calendar_day` and `swatch` with plain defaults.

**Does** every type, prop, mutation, event, op and driver signature of §2, their encoding, the one version bump, the capability flags (all off) and the contract text. Nothing handles the new messages yet: the headless backend refuses them by name.

The four styles are declared here so that later phases do not meet in `theme/components.rs`. Each phase fills its own in a new file, `theme/{table,terminal,date,swatch}.rs`.

**Acceptance of W6-A1** is about the wire only.

- `PROTOCOL_VERSION` rises once. Golden bytes exist for each new family, and each vector of appendix B has its patch as golden bytes. A message of the previous version is refused.
- `coverage.rs` passes: each new variant has a line in `uncovered.txt` naming the phase that removes it.
- Every existing golden is unchanged but for the version number.
- `cargo check --target aarch64-apple-ios -p aluminium-mobile` passes.

**W6-A2, reference, ops, routing and harness. Owns** `headless.rs`, `headless/**`, `inspect.rs`, `tree/apply.rs`, `tree/events.rs`, `runtime/events.rs`, `rows/selection.rs` (new), `cells/patch.rs` (new: the patch and its applier), and the testkit's driver, scenario steps and bench wiring. By exception: one call site in each backend's dispatcher (§2.1) that runs an empty dispatcher, and the `bench` job in `ci.yml`, which gets the groups `rows`, `cells` and `controls`.

**Does**

- The headless reference for every new message: row edits and their shifts, the row step, heights and the anchor, hosts and pinning, `SelectionModel`, cell patches, date and colour values, `AccessibilityRange`.
- The routing in the core from the new events to the component that owns the widget, behind a trait that W6-C, D and K implement.
- The ops of §2.5 on the Rust components that exist. `UpdateCells` and `AttachCell` are decoded, checked and routed; they end in a stub that W6-D and W6-C replace.
- The harness: `presented`, `frame_times`, logical rows, the scenario steps for tables and grids.

**Acceptance of W6-A2.**

- The traces of appendix A pass, driven by a scripted stand-in for the rows core. The patch applier reaches "after" for every vector of appendix B.
- Headless tests for each sentence of §2.1 that a trace does not cover, among them: a splice above, inside and below the held rows and the selection; `RowsVisible` is not sent when neither range nor revision changed; a row step whose reply edits the table again stops after 3 rounds; a reply that puts a row and then moves it refreshes the row at its final place.
- The empty dispatcher runs at the named point on each backend: a native test reads that it ran after layout and before the first paint. A request made while it runs is recorded and does not start a second one.
- An ops client shows an alert with each `AlertBehavior` and gets one answer, opens a window with `autosave` and `activation`, and runs a command from a toolbar it set. Replacing and disabling a command while its menu is open still delivers the old callback id, then retires it. Closing the menu without a choice retires it too. The menus of `showcase-notes`, sent as `SetCommands`, give the same menu bar as its Rust `Commands`.
- An ops client with two hosted-cell factories, a sort, and a removed and added key gets each cell's own factory named, one `CellsReleased` per request, and then one retirement per factory.
- It changes no encoding.

**Depend on** PR #87; W6-A2 also on W6-A1.

### 9.4 W6-B — Form-row icon and subtitle

**Owns** `components/content/form.rs` and its tests, the composite kinds for `Field`, `LabeledContent`, `Section` (adding `iconColumn` and `enabled`) and a new `NavigableRow`, `docs/COMPONENTS.md`, `examples/gallery-rs`'s Forms page and `gallery.scenes`.

**Does** §7.

**Acceptance.** Every test in §7.4. Existing form goldens do not move. The regenerated schema lists the new props with no version change. `gallery.forms-rows` is captured on three platforms.

**Depends on** 5b's core-layout phase.

### 9.5 W6-C — Rows core, `List` and `Table`

**Owns** `rows/**` (but for `selection.rs`, which it may extend), `components/content/{list.rs,table.rs}` and tests, `theme/table.rs`, the `List` and `Table` composite kinds, the fallback table, `benches/rows.rs`, the gallery's Lists page and a new Tables page.

**Does** §3 except the backends: `RowStore`, the key index, ids, revisions and diff, row metadata, pinned rows, heights, `LocateRow`, `RowsHandle`, hosted cells, sorting, columns, `BuildRows` and its warning, strings, the `rows` stream prop.

**Acceptance.**

- The gating counts of §3.8, headless, at 1,000, 100,000 and 1,000,000 rows, and the criterion numbers beside their targets.
- Every existing `List` test passes unchanged. The shared behaviour tests of §3.9 pass on both lists.
- The traces of appendix A pass with the real rows core.
- 10,000 random edits to a `RowStore` leave the same headless table as a fresh mount.
- With `tables` off, the Tables page mounts through the fallback and passes the same selection and activation tests.
- Every row of §3.3 has a test of its default and of its override.
- A `List` without `build_rows` mounts what it mounts today, so no existing golden moves.
- Every row of §3.3's matrix has a test, and no example or gallery page prints a warning.
- The option is easy to find: `docs/COMPONENTS.md` shows `.build_rows(BuildRows::Visible)` in the first example of `List` and says when to use it in the paragraph after, before selection. Its "Size" paragraph, the module documentation of `list.rs` and the rustdoc of `List::new` say the same, in place of "not virtualised".
- The Lists page has the switch of §3.9, and the headless half of `lists-pair` passes.

**Depends on** W6-A2, and 5b's `ListRow` truncation.

### 9.6 W6-D — Cell grid core

**Owns** `cells/**` (but for `patch.rs`, which it may extend), `view/cells.rs` (new), `theme/terminal.rs` with the palette solver (by exception, agreed with WS-9), the `CellGrid` composite kind, `benches/cells.rs`, the gallery's Terminal page.

**Does** §6 except the backends: the handle and sender, the screen and history, the viewport diff, paints, selection, copy text, the key table of §6.4 from step 2 on, the published text, `box_glyph`, announcements, the fallback.

**Acceptance.** §6.9's unit and thread tests. The gating counts of §6.7. Every row of §6.3 has a test of its default and override. `contrast_issues` is empty for the terminal colours in every preset and built-in kit, light, dark and high contrast. A key press on a focused grid reaches a Default button only in read-only mode.

**Depends on** W6-A2. It shares no file with W6-C but the lists of §9.2.

### 9.7 W6-E, W6-H, W6-J — Cell grid on AppKit, GTK, Win32

**Own** a new module each: `appkit/cell_grid.rs`, `linux/cell_grid.rs`, `win32/cell_grid.rs`, with the driver hooks and native tests beside them, and the capability flag.

**Do** §6.5 and the platform column of §6.8.

**Acceptance**, each on its platform:

- The `cells-*` scenarios pass natively, with keys, composition and paste delivered through the platform's real event path.
- Box-drawn lines have no gap at 1× and 2× (Win32 also 1.25× and 1.5×): a pixel test along the joins.
- The accessibility sequence of §6.8 and the native key tests of §6.9.
- A window moved and scrolled during output shows no wrong line: each presented row is checked against the line it stands for.
- The frame times of §6.7 are reported. Native captures of the scenes are attached.
- 10 minutes at full redraw leave memory within 5 MB of the first minute.
- W6-E also: Appliance runs its console on it and reports. Its findings are fixed or logged before the phase closes.

**Depend on** W6-D, and W6-J on W6-F's scroll indicator. W6-H also needs the `GtkAccessibleText` floor, GTK 4.14 (decision D9).

### 9.8 W6-F, W6-G, W6-I — Table on Win32, AppKit, GTK

**Own** new modules `win32/table/**`, `appkit/table/**` and `linux/table/**`, with driver hooks, native tests and the flag.

**Do** §3.4 and the platform row of §3.6. W6-F draws the control: text, icons, header, focus ring, row states from `TableLook`, hosted cells as child windows clipped to the cell area, scrolling, the new scroll indicator (§3.4), and the UIA providers.

**Acceptance**, each on its platform:

- The `table-*` scenarios pass natively, and the `lists` scenes with `BuildRows::Visible`.
- `lists-pair` (§3.9) passes natively on this platform.
- The traces of appendix A pass natively. `presented` shows no placeholder where §2.1 guarantees none, over a first mount and a scripted fling through 100,000 rows. GTK reports how many it had. No frame ever shows a wrong row.
- A hosted text field keeps its text, its first responder state and its marked text while its row is out of view and **another row occupies its old cell**. So does a native slider that is being dragged.
- The accessibility sequence of §3.6.
- Frame times reported. Scenes captured in light and dark, focused and unfocused.
- W6-F: a capture of the Win32 table beside the WinUI 3 gallery's list, in light and dark, judged with the rubric of `DESIGN_SYSTEM.md` §9.3, has no zero.
- Windows and GTK evidence comes from CI's native jobs, as usual.

**Depend on** W6-C.

### 9.9 W6-K1, W6-K2, W6-K3 — Pickers

| | **Owns** | **Does** |
|---|---|---|
| **W6-K1** | `controls/date/**`, `theme/date.rs`, the date types' arithmetic, the date composite kind, the gallery's Pickers page (new). By exception: `calendar_locale` and `local_now` in the three backends' metrics | §4 but for the native controls. Every picker is drawn. Segments use `AccessibilityRange`, which has no effect until W6-K2. |
| **W6-K2** | `Prop::Gradient` in the three backends' shape modules and `AccessibilityRange` in their accessibility modules; `controls/color/**`, `theme/swatch.rs`, the colour composite kind | two PRs: first the two primitives, with their native tests and flags; then the drawn colour picker, §5 but for the native wells |
| **W6-K3** | `appkit/pickers.rs`, `linux/pickers.rs` | the native field, calendar and wells, their flags, and the choice between native and drawn |

**Acceptance.**

- K1 and K2: the tests of §4.6 and §5.6 that do not need a native picker, on the drawn controls, on three platforms. Every row of §4.2 and §5.2 has a test of its default and override. The calendar follows a system locale changed in the test (`de_DE`, `en_US`, `ar_EG` for a Saturday start, with Latin digits accepted).
- K2: the `shape-gradient` scenario passes natively. An assistive client sets saturation and brightness on each platform.
- K3: every row of §4.3's table selects the control it names. The `date-*` and `color-*` scenarios pass on the native controls. Native tests set the system panels' colours and receive events; switching the active well commits the first.

**Depend on**: K1 on W6-A1; K2 on W6-A2 and K1 (the gallery page); K1 and K2 on the state colours of `design-kit/state-contrast`; K3 on K1 and K2.

### 9.10 W6-L1 and W6-L2 — TypeScript

Both **own** `packages/**`, `crates/aluminium-js/**`, `crates/alu/**`, `crates/aluminium-capi/**`, `crates/aluminium-node/**`, `examples/*.ts` and `docs/TYPESCRIPT.md`.

**W6-L1 does** the generator for `ui`, every composite kind that exists when it starts, `designKit`, `theme` and `ThemeScope`, `autosave`, `activation`, `showAlert`, window title, appearance and focus, and the binding gaps of §8.1. It rebuilds `counter`, `temperature`, `colors` and `calc`.

**W6-L2 does** commands, toolbar, context menus, file dialogs, dialogs, toasts, the closure adapters for `List` and `Table`, `RowStore`, the pickers, `CellGrid`, pointer events, and the examples `todo`, `tictactoe`, `crud`, `gallery` and `showcase-notes.ts`.

**Acceptance** (the original list, completed):

- The parity test covers composite kinds, props, slots, events, ops and window options, and fails if the package lacks one. L1 may list what L2 adds, by name.
- Each rebuilt example's headless native tree equals its Rust twin's. Where the twin uses something from §8.4, the difference is listed.
- `tsc --noEmit` rejects a `Field` without a `label`, an unknown `behavior`, an unknown `activation`, and a `Table` column without a `cell`.
- `showAlert` resolves with the chosen index, with `null` on Escape without a Cancel button, and with `null` when its window closes, on QuickJS, Node and Bun. With `nonBlocking` the window still takes clicks.
- A window with `autosave` reopens at its frame natively on macOS. Elsewhere the capability is off and the option is accepted.
- Re-theming from one kit to another creates no widget.
- L2: a command replaced and one disabled while their menu is open run the handler that was shown, on Node and Bun; after the menu closes the old handlers are gone (counted in the package). A cell's view attached after its row left is disposed.
- L2: the numbers of §8.3, `buildRows` with both defaults and both values, and the long-list warning: printed once from `console.warn` at 501 rows, silent with `buildRows` set and with `NODE_ENV=production`.
- All examples pass on QuickJS, Node and Bun, on the three CI platforms.

**Depend on** W6-A2. W6-L2 also on W6-L1, W6-C, W6-D, W6-K1 and W6-K2.

### 9.11 W6-M — The wave gate

**Owns** `crates/aluminium-testkit/**`, `tests/visual/**`, `docs/TESTING.md`, `docs/design/reviews/**`.

**Does**

1. Extends the wave 5 polish gate to the new scenes, so a change of their pixels blocks.
2. Adds `lists-pair` (§3.9) to the gate on the three platforms. The backend phases made it pass one by one; here it becomes a check that stays.
3. Makes the new contact sheets and prepares the scored review.

It changes no default and re-blesses no existing baseline: lists build every row, as before (decision W6-2). It is size S because the gate, its scripts and its procedure exist from wave 5. A fault it finds in a widget goes to that widget's owner.

**Acceptance.** `lists-pair` passes on three platforms in light and dark. Scenes from before wave 6 have not moved, except where a wave 6 phase changed them with approval. All conformance lists hold no entry owned by wave 6 without a reason the coordinator accepted. Every new scene scores at least 16 of 20 with no zero, on each platform. Ten runs of `main` in a row have no visual failure. The owner's sign-off (`wave6-done`) also needs W6-L2, unless the owner defers it (§9.1).

**Depends on** W6-B, W6-E to W6-J and W6-K1 to W6-K3, or those of them that are built.

### 9.12 New files and owners

| Area | Owner in wave 6 |
|---|---|
| `rows/**`, `components/content/table.rs`, `theme/table.rs` | WS-10; `rows/selection.rs` starts in W6-A2 |
| `cells/**`, `view/cells.rs`, `theme/terminal.rs` | WS-1; `cells/patch.rs` starts in W6-A2 |
| `controls/date/**`, `controls/color/**`, `theme/{date,swatch}.rs` | WS-2 |
| `theme/components.rs` | WS-2. W6-A1 declares the four new styles; no later phase edits it |
| Event routing, the row step's call sites, the driver's new hooks, the scenario steps, the bench job | W6-A2. A backend phase then owns its own row step |
| The schema generator | W6-A1, then WS-8 |
| `appkit/table/**`, `appkit/cell_grid.rs`, `appkit/pickers.rs` | WS-4 |
| `win32/table/**`, `win32/cell_grid.rs` | WS-5 |
| `linux/table/**`, `linux/cell_grid.rs`, `linux/pickers.rs` | WS-6 |
| `examples/gallery-rs/**`, `tests/visual/scenes/gallery.scenes` | each widget phase, for its own page |

---

## 10. Decisions

Decided on 2026-12-16: W6-1, W6-2 and W6-4 by the owner, W6-3 by the coordinator. The options not taken are kept for the record. Each phase is written for the decision.

### W6-1. The terminal grid is its own widget, without a terminal emulator

**Decided: A** (owner). There is no custom-draw canvas to build it on (§1.1).

| Option | Consequence |
|---|---|
| **A. A `CellGrid` widget that shows cells and reports input; the app brings the emulator (decided)** | Fast, accessible, with an input method, on three platforms. Appliance adds an emulator crate and an encoder for keys. |
| B. A general canvas first, the grid on top | A canvas every app could use. At least one more L phase per backend before the grid, and text input, selection and accessibility still have to be built for the grid. |
| C. A full `Terminal` widget, emulator and process included | Least work for Appliance. Aluminium takes on escape sequences, processes and their security fixes for good. |

### W6-2. Lists build every row unless the app asks

**Decided: B** (owner). This document had recommended A.

| Option | Consequence |
|---|---|
| A. Existing lists become virtualised by default, in the last phase | Every app gets long lists for free. State kept only inside a row is lost when it scrolls far away. |
| **B. Only when the app asks, per list (decided)** | No app changes behaviour, and no baseline moves. A long list stays slow until its author sets `.build_rows(BuildRows::Visible)`, so a debug warning above 500 rows and the first example in the documentation name it (§3.3, §9.5). |

`Table` is new, so no app depends on its behaviour: it builds only the visible rows by default, with `.build_rows(BuildRows::All)` as the override.

### W6-3. Dragging rows waits for general drag and drop

**Decided: A** (the coordinator's decision, not the owner's).

| Option | Consequence |
|---|---|
| **A. Leave it out of wave 6 and plan drag and drop as the next protocol work (decided)** | No phase is added to wave 6 for it. Lists cannot be reordered by dragging until then. |
| B. Add reordering inside one list now | About one M phase more, spread over three backends, and largely rewritten when real drag and drop arrives. |

### W6-4. How much of the app shell TypeScript gets

**Decided: A** (owner), in two phases, W6-L1 and W6-L2.

| Option | Consequence |
|---|---|
| **A. Commands, toolbars, menus, dialogs and alerts (decided)** | A TypeScript app can be a complete app. WS-8 D becomes two L phases. |
| B. Components, themes, window options and alerts only | One L phase. No menus or toolbars in TypeScript, so no showcase can be ported. |

### Decided in this pass

Design choices made here, open to the review.

- One native kind serves lists and tables, and their text cells are data.
- Windows gets a table drawn in the backend, not `SysListView32`.
- GTK uses `GtkCalendar` only where it can show the picker's limits.
- Dates are plain values with no time zone and no date library. Colours stay 8-bit sRGB.
- Sorting is built in for Rust closures and can be handed to the app.
- The grid's history is kept in the core, 10,000 lines by default.
- Form subtitles and help are separate, and labels align when only some rows have icons.
- TypeScript's design system is in `ui`, so today's primitives do not change meaning.
- No wave 6 widget mirrors for right-to-left before the toolkit does.
- From the B3 audit of fixed defaults, wave 6 takes single-click activation only. Window resizing and title-bar buttons, window placement, popover and dialog dismissal, the standard menu bar and `Slider::step` are phase 5b-5's (protocol version 13); their TypeScript builders are wave 6's.
---

## Appendix A. Table traces

`r1` is a `RowId`. "Frame" is what `presented` returns. W6-A2 turns each trace into a headless test; W6-F, G and I run them natively.

**A1. First mount.** 1,000 rows, 10 fit, and the overscan is half a viewport, 5 rows.

1. Batch: `Create` the table, `TableModel`, `EditRows { revision: 1, Splice { at: 0, removed: 0, inserted: 1000 } }`, `SetFrame`. The platform may ask for rows now. It gets placeholders, and misses are recorded.
2. After layout and before the first paint, the dispatcher sends `RowsVisible { revision: 1, rows: 0+10 }`. Reply: `PutRows` for rows 0 to 14.
3. Revision and range are unchanged, so it stops after one round.
4. Frame 1: rows 0 to 9 with content. No placeholder, within the limits of §2.1's table.

**A2. A fling.** The viewport is 240pt and every row is estimated at 24pt. Rows 0 to 9 are shown, rows 0 to 14 are held, and the next frame has row 400 exactly at the top.

1. The offset changes. Callbacks for 400 to 409 find nothing and record misses.
2. Round 1: `RowsVisible { rows: 400+10 }`. Reply: `PutRows` 395 to 414, `ReleaseRows` for 0 to 14.
3. Row 403 turns out to be 54pt. Row 408 now starts at 222 and row 409 at 246, which is out of view. Round 2: `RowsVisible { rows: 400+9 }`. No new visible content is needed; the reply may release excess overscan.
4. Frame: rows 400 to 408, at the heights of the reply. Row 400 is still at the top.

**A3. The reply destroys the table.** While handling `RowsVisible`, the core drains a posted closure that closes the panel with the table in it. The reply contains `PutRows` and then `Destroy`. After applying all of it, the dispatcher looks the table up, finds nothing, discards its pending work and goes on with other tables. It touches no native cell of this one, and the next frame has no table.

**A4. A splice inside the same range.** Rows 10 to 19 are shown at revision 2. The app replaces the keys at 12 and 13.

1. Batch: `EditRows { revision: 3, Splice { at: 12, removed: 2, inserted: 2 } }`, `PutRows` for the new rows 12 and 13.
2. The range is still 10+10, but the revision is not, so the dispatcher sends `RowsVisible { revision: 3, rows: 10+10 }`. The reply is empty.
3. Frame: the new rows 12 and 13. If step 1 had left a hole, the reply in step 2 would fill it; past the budget, the frame would show a placeholder there and not the old row.

**A5. Late events.** Rows A to J are at 0 to 9, with ids `r1` to `r10`, at revision 4. The user double-clicks H. Two events wait in the queue: `RowSelectionChanged { revision: 4, ranges: [7+1], lead: { 7, r8 } }`, then `RowsActivated { revision: 4, targets: Row({ 7, r8 }) }`.

1. Before the core handles them, the app inserts X at 0 (revision 5, H is at 8), moves H to 2 (revision 6), and sorts (revision 7: `Reset { count: 11, held: [.., (r8, 5), ..] }`).
2. The selection crosses a reset. It names one row, and `r8` is live, so H is selected, at index 5.
3. The activation finds `r8` and calls `on_activate([H])`. Row 7, whatever it is now, is untouched.

Variations, each from the start:

- **Only the insertion:** `r8` is live, at 8. H is selected and activated.
- **H was removed:** `r8` is gone. The activation does nothing. The selection is rejected and answered with `SelectRows`.
- **Nine insertions** (revision 13): the core still has the edits that led to revisions 6 to 13, but not the one to 5. `r8` is live, so the click on H works as before. A selection of three rows, `ranges: [2+3]`, cannot be mapped and is answered with `SelectRows`. `RowWanted { revision: 4, index: 7 }` is discarded, and the backend asks again at revision 13 if it still wants a row.
- **Return, then a new selection:** H is selected, and the user presses Return: `RowsActivated { revision: 4, targets: Row({ 7, r8 }) }`. Before it is handled, the app selects J, which changes no revision. H is activated. J stays selected and is not activated.
- **Return on several rows:** C and D are selected: `targets: Ranges([2+2])`. The app inserts Y at 3 (revision 5). The ranges map to 2 and 4. C and D are activated, and Y is not.
- **Return on several rows, then a sort:** the ranges cannot be mapped through the `Reset`, so nothing is activated.

**A6. A focused editor and a recycled cell.** Rows 0 to 9 are shown. Row 3, with id `r4`, hosts a text field in column 2 that has focus and marked text. The user scrolls to row 500.

1. `RowsVisible { rows: 500+10 }`. The reply puts 495 to 514 and releases what was held, except `r4`, which is pinned. The platform recycles row 3's native cell and binds row 503 in it.
2. The field is in the host layer, so the recycled cell takes nothing from it. The host moves outside the clip.
3. Frame: row 503 is drawn in the old cell. The field is still first responder, and its marked text is unchanged.
4. A typed character arrives as `TextEdited` with `composing: true` for the same widget. Scrolling back shows the field in place.
5. A sort moves the row to 40: `Reset { held: [.., (r4, 40), ..] }`. The `CellKey` is the same, so the field, its focus and its marked text stay. The host moves to row 40's place.
6. The app removes the row: `Destroy` for the field, then the `EditRows`. The composition is cancelled, the host goes, and the table has the focus.

**A7. The anchor.** The viewport is 240pt, and rows are 24pt but for row 20, which is 90pt. The viewport's top edge cuts row 20, 30pt below its top. The anchor is row 20 at −30.

1. Three rows are inserted at 5, estimated at 24pt: row 20 becomes 23. The offset grows by 72. Row 23 is still at −30. Rows 23 to 31 are in view, and with the overscan 18 to 36 are held.
2. The user scrolls up until row 19 is the topmost, at −10. That is now the anchor. Rows 19 to 26 are in view, and the overscan of 4 brings in rows 15 to 17. Row 15 turns out to be 60pt and not 24. The offset grows by 36, and row 19 is still at −10.
3. The user scrolls back until row 23 is the topmost again, at −30. It is the anchor once more. The table gets narrower, and row 23 wraps to 108pt. `ForgetRowHeights` and `PutRows` arrive in one batch. The offset is worked out anew, and row 23 is still at −30. Row 24 starts at 78.
4. A filter removes row 23 and others, in a table without a selection (`AnchorRule::KeepTop`): a `Reset`, with the old row 24 in `held`. It is the nearest old successor that survives, so it becomes the anchor at its own place, 78, whatever its new index. Rows before it fill the space above. If `held` is empty, the offset stays as it was, clamped to the new height.

## Appendix B. Cell patch vectors

A viewport is written as its rows, with `·` for a blank; `世` takes two cells. Every cell is in paint 0 unless said otherwise. The extra row for scrolling by pixels is left out. Fields not shown are unchanged or empty, and `history` is left out where nothing depends on it. "Reserved" stands for paints 0 to 3, whose colours do not matter here. The independent patch applier of §6.9 must reach "after" from "before" with the patch alone, and the core's diff must produce a patch that does the same.

**B1. Write, scroll, write.** 4 × 3.

| | |
|---|---|
| Before | revision 7, `top_line` 10: `a···` / `b···` / `c···` |
| The app's frame | `put(2, 0, "A")`, `scroll(0..3, 1)`, `put(2, 0, "B")` |
| Patch | `revision: 8, base: 7, top_line: 11, shift: { top: 0, bottom: 3, by: 1 }`, runs: row 1, column 0, 1 cell, `"A"`; row 2, column 0, 1 cell, `"B"` |
| After | `b···` / `A···` / `B···`; the history has gained `a···` |

**B2. A jump into history.** Continues B1. Lines 3 to 5 are `h3··`, `h4··`, `h5··`.

| | |
|---|---|
| Event | `CellScrolled { line: 3.0 }` |
| Patch | `revision: 9, base: 8, top_line: 3`, runs: rows 0, 1, 2, column 0, 2 cells each, `"h3"`, `"h4"`, `"h5"`; `cursor: Hidden` |
| After | `h3··` / `h4··` / `h5··` |
| Then | the program writes on its screen, below the viewport: the next patch, `revision: 10, base: 9`, has only `history` |

**B3. Resize.** Starts from the end of B1, with the size going from 4 × 3 to 5 × 2.

| | |
|---|---|
| The app's frame | `resize(5, 2)`, `put(1, 4, "x")`, cursor at (1, 4) |
| Patch | `revision: 9, base: None, size: (5, 2), top_line: 12`, `paints`: reserved; runs: row 0, column 0, 1 cell, `"A"`; row 1, column 0, 1 cell, `"B"`; row 1, column 4, 1 cell, `"x"`; `cursor: At(1, 4)`; `selection: []` |
| After | `A····` / `B···x`. Row `b···` went to the history: a grid that loses rows loses them from the top. |

**B4. Narrow over wide.** One row of 4 cells: `世x·`.

| | |
|---|---|
| `put(0, 0, "n")` | run: row 0, column 0, **2** cells, `Single`, `"n"`. After: `n·x·` |
| `put(0, 1, "m")` instead | run: row 0, column 0, 2 cells, `Single`, `" m"`. After: `·mx·` |
| `put(0, 0, "é")` instead, as `e` and a combining accent | run: row 0, column 0, 2 cells, `Cluster { occupied: 1 }`. After: `é·x·`, not a letter two cells wide |
| `put(0, 2, "界")` instead | run: row 0, column 2, 2 cells, `Wide`, `"界"`. After: `世界` |

**B5. Theme change, and a reused paint id.** One row of 4 cells, at revision 20 and `top_line` 50: `ok··`, with `ok` in paint 4, which is green.

| | |
|---|---|
| The theme changes | `revision: 21, base: 20`, `paints`: reserved and 4, with their new colours. No runs. After: the same cells, in the new colours. |
| The row scrolls into history, and `no··` in red replaces it | `revision: 22, base: 21, top_line: 51`, `paints`: (4, red); run: row 0, column 0, 2 cells, `"no"`, paint 4. No cell that stays used the green. After: `no··` |
| The user scrolls back to line 50 | `revision: 23, base: 22, top_line: 50`, `paints`: (4, green); run: row 0, column 0, 2 cells, `"ok"`, paint 4. The history kept the style, not the id. After: `ok··` |
| The grid grows to two rows | a new size, so a snapshot: `revision: 24, base: None, size: (4, 2), top_line: 50`, `paints`: reserved, (4, green), (5, red); runs: row 0, column 0, 2 cells, `"ok"`, paint 4; row 1, column 0, 2 cells, `"no"`, paint 5; `cursor: Hidden`; `selection: []`. After: `ok··` in green / `no··` in red |

**B6. A missing base.** One row of 4 cells. The backend shows revision 7: `a···`. The program puts `b` in column 1 (revision 8), which the test drops on its way, then `c` in column 2 (revision 9). Nothing else is written.

| | |
|---|---|
| `revision: 9, base: 8`, run: row 0, column 2, 1 cell, `"c"` | rejected: the backend shows 7. It still shows `a···`, and sends `CellSnapshotRequested { have: 7 }`. |
| `revision: 9, base: None, size: (4, 1)`, `paints`: reserved; run: row 0, column 0, 3 cells, `"abc"`; `cursor: Hidden`; `selection: []` | accepted. After: `abc·` |
| The program puts `d` in column 3: `revision: 10, base: 9`, run: row 0, column 3, 1 cell, `"d"` | accepted. After: `abcd` |
| Had revision 10 come before the snapshot | ignored, with no second request. The snapshot then is of revision 10, and the next patch has `base: 10`. |
