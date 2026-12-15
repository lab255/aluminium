# Wave 6 design: new widgets and the TypeScript design system

Date: 2026-12-16 · Written against `main` at `bbd11f16` (#86) and the branch `ws/5b3-alert-behavior` at `0a998c67` (PR #87, protocol version 12).

The owner decided on 2026-12-15 that wave 6 builds:

1. a virtualised table, and a list that can be virtualised (§3);
2. a date picker and a colour picker (§4, §5);
3. a terminal cell grid (§6);
4. icon and subtitle slots on form rows (§7);
5. the design system in TypeScript, WS-8 Phase D, moved here from wave 5 (§8).

§1 holds the rules and findings that apply to all of them, §2 the shared protocol, §9 the phases, §10 the decisions taken on 2026-12-16.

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
| Date picker | `NSDatePicker` | drawn field, `GtkCalendar` in a popover | drawn | drawn (core, themed tier) |
| Colour picker | `NSColorWell` with the system panel | `GtkColorDialogButton` | drawn | drawn (core, themed tier) |
| Cell grid | drawn, one `NSView` | drawn, one `GtkWidget` | drawn, one window | read-only text, one label per line |

Why Windows is drawn: `SysListView32`, `SysDateTimePick32`, `SysMonthCal32` and `ChooseColor` keep their pre-Fluent look and have no supported dark mode (*confirm*), so they fail decision D2's test of matching WinUI 3.

### 1.3 Rules for every wave 6 widget

1. **Defaults and overrides.** Each widget's section has a table of both. A behaviour with no override gives its reason there.
2. **Leading and trailing.** APIs and props say leading and trailing. The toolkit has no right-to-left layout yet, so a wave 6 native kind sets its own direction to left to right explicitly (`userInterfaceLayoutDirection`, `gtk_widget_set_direction`) from one constant per backend, `LAYOUT_DIRECTION`. Otherwise a table would mirror inside a form that does not. Text inside a cell still uses the platform's bidirectional text. When the toolkit gains right-to-left layout, that constant is the only thing to change.
3. **Text scaling.** No height or width is a number of points. Row heights, calendar days and grid cells come from measured font metrics and `LayoutMetrics`. Each widget has a headless test at 200% body font asserting `no_clipped_text` (a test `PlatformMetrics` with a 26pt body font, as existing tests do). `Environment::text_scale` is still only reported; wave 6 does not change that.
4. **Colours.** Only tokens. This document gives no colour value: `design-kit/state-contrast` is changing hovered, pressed and selected colours, and wave 6 reads whatever it lands. New styles are listed per widget. `Theme::contrast_issues` must stay empty with them.
5. **Focus ring, disabled, Return and Escape** follow the contract's existing rules. A widget that claims a key says so in its keyboard table.
6. **Capability checks.** A widget falls back without a warning the app must handle, and the fallback is tested headless with the flag off.
7. **Gallery and scenes.** Each widget phase adds its own gallery page or group and its scenes, in light and dark.
8. **Measuring speed.** Deterministic counts gate in CI: widgets, mutations, bytes and closure calls, read from `HeadlessUi` after a scripted run. Times are measured with criterion (`crates/aluminium-testkit/benches/`), compared by the existing `bench-check.sh` rule, and reported in the PR from a release build on an M-series Mac. Native frame times come from a new driver hook, `frame_times()` (§2.6); they are reported in CI and never gate there.

---

## 2. Shared protocol (phase W6-A)

Everything that crosses a wire lands in one PR with one version bump: the next free `PROTOCOL_VERSION`, which is 13 if nothing in 5b takes it. Later phases implement it and add nothing to the encoding. If a later phase finds a mistake in it, the fix goes to the coordinator, who batches such fixes into one more bump before the backends of that widget merge.

All types are `#[non_exhaustive]`, derive `serde` under `wire`, and are appended after existing variants.

### 2.1 Table

```rust
pub struct RowId(pub u64);          // allocated by the core per key, never reused
pub struct ColumnId(pub u32);
pub struct RowRange { pub first: u32, pub count: u32 }

WidgetKind::Table
NativeParent::TableCell { table: WidgetId, row: RowId, column: ColumnId }

Prop::TableModel(TableModel)        // everything but the rows; resent whole on a change
Prop::TableLook(Option<TableLook>)  // None: the platform's own look

pub struct TableModel {
    pub columns: Vec<TableColumnSpec>,      // never empty; a list has one
    pub header: bool,
    pub selection: TableSelection,          // None | Single | Multiple
    pub activation: RowActivation,          // DoubleClick | SingleClick (resolved by the core)
    pub style: TableStyle,                  // Plain | Sidebar | Pane
    pub separators: RowSeparators,          // None | Lines | Alternating (resolved)
    pub row_height: f32,                    // the height of a row with no height of its own
    pub row_gap: f32,
    pub sort: Option<TableSort>,            // { column: ColumnId, direction: Ascending | Descending }
}
pub struct TableColumnSpec {
    pub id: ColumnId, pub title: String,
    pub width: f32, pub min: f32, pub max: Option<f32>,
    pub align: TextAlign, pub resizable: bool, pub reorderable: bool, pub sortable: bool,
}
pub struct TableRow {
    pub id: RowId, pub index: u32,
    pub height: Option<f32>, pub enabled: bool,
    pub cells: Vec<TableCell>,              // one per column, in column order
    pub label: String, pub help: String, pub identifier: String,   // accessibility
}
pub struct TableCell {
    pub text: String, pub detail: String,   // title and second line; empty for none
    pub text_lines: u8, pub detail_lines: u8,   // at least 1; cut with an end ellipsis
    pub icon: Option<TableIcon>,            // Icon(Icon) | Symbol(String)
    pub digits: bool,                       // tabular digits
    pub tone: CellTone,                     // Primary | Secondary
    pub hosted: Option<HostedCell>,         // { width, height, placement: Trailing | Fill }
}

Mutation::SpliceRows { id, at: u32, removed: u32, inserted: u32 }
Mutation::MoveRows   { id, from: u32, count: u32, to: u32 }   // `to` counts after removal
Mutation::PutRows    { id, rows: Vec<TableRow> }              // supply or replace row content
Mutation::ReleaseRows { id, rows: Vec<RowId> }
Mutation::SelectRows { id, ranges: Vec<RowRange>, lead: Option<u32> }   // never echoed
Mutation::ScrollToRow { id, index: u32, align: RowAlign }     // Nearest | Start | Center | End

Event::RowsVisible  { id, first: u32, count: u32 }
Event::RowWanted    { id, index: u32 }
Event::RowSelectionChanged { id, ranges: Vec<RowRange>, lead: Option<u32> }
Event::RowsActivated { id, index: u32 }
Event::RowMenuRequested { id, index: Option<u32>, x: f32, y: f32 }
Event::TableTypeSelect { id, text: String }
Event::ColumnResized { id, column: ColumnId, width: f32 }
Event::ColumnMoved   { id, column: ColumnId, to: u32 }
Event::SortRequested { id, column: ColumnId }
```

`TableLook` carries resolved `ColorValue`s, radii and border widths for: background, header, row, hovered row, selected row, selected row without focus, disabled row, separator, alternate row, and the title and detail colour in each row state. The core sends it whenever the theme in scope is not the platform's own preset, and always on Win32.

**Contract.**

- A table starts with no rows. `SpliceRows` tells it how many there are. The backend never holds more than the count, and the content of rows it has been given.
- After the first `SetFrame`, a scroll, a resize or a change of the row count, the backend sends `RowsVisible` with the rows in its viewport, **before it draws the next frame**. The core answers in the same call with `PutRows` for what is missing and `ReleaseRows` for what is no longer kept. `RowsVisible` is not sent when the range is unchanged.
- Events are never sent while a batch is being applied (the existing rule). A request the platform makes at that moment is answered with an empty row and asked for again when the batch ends, still before drawing.
- When the platform needs a row outside the last range (an accessibility client, a fast fling), the backend sends `RowWanted` and uses the answer.
- The core may send `PutRows` for rows the backend did not ask for, up to every row of the table (`BuildRows::All`, §3.3). The backend holds them until `ReleaseRows`.
- Row indexes in later messages count after earlier splices and moves in the same batch. The backend shifts the indexes of rows it holds and its selection by the same rule; the headless reference defines it. Removed rows leave the selection silently.
- Widgets under `TableCell` are ordinary core widgets with frames relative to the cell's content box. `ReleaseRows` follows their `Destroy`. `Create` for a cell comes after the row's `PutRows` in the batch.
- Row offsets can pass 16 million points, where `f32` loses whole points. Backends compute them in `f64`. The protocol sends indexes, never offsets.
- An out-of-range index, an empty column list, or a cell count that differs from the column count is a core bug: the headless reference panics; native backends log once and ignore it.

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

### 2.3 Colour picker

```rust
WidgetKind::ColorWell
Prop::WellColor(Rgba)
Prop::WellAlpha(bool)
Event::ColorChanged { id, color: Rgba, committed: bool }

Prop::Gradient(Option<LinearGradient>)   // on Shape: replaces Fill while set
pub struct LinearGradient { pub from: (f32, f32), pub to: (f32, f32), pub stops: Vec<GradientStop> }
pub struct GradientStop { pub offset: f32, pub color: Rgba }
```

Gradient points are fractions of the shape's frame, from 0 to 1. Stops are 2 to 16, ascending, interpolated in sRGB without premultiplied alpha. Gradients do not animate.

### 2.4 Cell grid

```rust
WidgetKind::CellGrid
Prop::CellMetrics(CellMetrics)      // { width, height, baseline, font_size }, from the measurer
Prop::CellInput(bool)               // takes text and keys; false: read-only
Prop::OptionAsMeta(bool)

Mutation::UpdateCells { id, patch: CellPatch }
pub struct CellPatch {
    pub size: Option<(u16, u16)>,            // columns, rows
    pub paints: Vec<(u16, CellPaint)>,       // new or changed entries of the paint table
    pub scrolls: Vec<CellScroll>,            // { top, bottom, by }, applied first, in order
    pub runs: Vec<CellRun>,                  // { row: i16, column, columns, text, paint }
    pub cursor: Option<CellCursor>,          // { row, column, shape, width, blink, visible }
    pub selection: Option<Vec<CellSpan>>,    // { row, first, count }
    pub history: Option<CellHistory>,        // { lines: u32, first: f64 } for the scroller
}
pub struct CellPaint {
    pub foreground: ColorValue, pub background: Option<ColorValue>,
    pub bold: bool, pub italic: bool, pub underline: Underline, pub strikethrough: bool,
}

Event::CellText { id, text: String }                        // committed text
Event::CellComposition { id, text: String, caret: u32 }     // empty text: composition ended
Event::CellPaste { id, text: String }
Event::CellScrolled { id, first: f64 }                      // in lines from the top of history
Key::Insert
AccessibilityRole::{Table, Row, Cell, ColumnHeader, Terminal, Calendar, ColorWell}
```

Pointer input uses the existing `Prop::PointerEvents` and `Event::Pointer`, which `CellGrid` now also takes. `KeyDown` is sent as for a focusable surface.

### 2.5 Tree ops for the bindings

```rust
Op::ShowAlert { id: u64, window: Option<WindowId>, options: AlertOptions }
Op::ShowFileDialog { id: u64, window: WindowId, kind: FileDialogKind, options: FileDialogOptions }
Op::ShowDialog { id: u64, window: WindowId, dialog: DialogSpec, content: NodeId }
Op::CloseDialog { id: u64 }
Op::ShowToast { window: WindowId, toast: ToastSpec }
Op::SetCommands { commands: Vec<CommandSpec> }              // the app's, replaced whole
Op::SetCommandState { command: String, enabled: bool, checked: Option<bool> }
Op::SetToolbar { window: WindowId, items: Vec<ToolbarItemSpec> }
Op::SetContextMenu { id: NodeId, entries: Vec<MenuEntrySpec> }
Op::SetWindowTitle { window, title } · Op::SetWindowAppearance { window, appearance } · Op::FocusWindow { window }
Op::UpdateCells { id: NodeId, frame: CellFrame }

AppEvent::Alert { id: u64, button: Option<usize> }
AppEvent::FileDialog { id: u64, paths: Vec<PathBuf> }
AppEvent::Dialog { id: u64, action: Option<usize> }
AppEvent::Command { id: String, window: Option<WindowId> }
AppEvent::ToolbarSearch { window: WindowId, item: String, text: String }
AppEvent::ToastAction { window: WindowId, id: String }
NodeEventKind::{Pointer(..), DateChanged(..), ColorChanged { .. }, SortRequested { .. },
                ColumnsChanged(..), RowsBuilt(..), CellInput(..), CellsResized { columns, rows }}
NodeKind::CellGrid
```

The `*Spec` types are the component props that exist in `components/shell/**` (`CommandProps`, `ToolbarItemProps`, `DialogProps`, `ToastProps`) as plain data, with commands named by id. `MenuEntrySpec` is `Command(id) | Separator | Submenu { title, entries }`. Ids are allocated by the client.

`PropType::Records` gains typed fields (`Records(&[FieldSpec { name, ty }])`) so a table column can carry numbers and flags. This changes the schema export, not the encoding.

### 2.6 What is not protocol

| Addition | Where | Default |
|---|---|---|
| `TextMeasurer::cell_metrics(style, scale) -> CellMetrics` | in-process trait | from `font_metrics` and the advance of `0`, width and height rounded up to whole device pixels |
| `PlatformMetrics::calendar_locale() -> CalendarLocale` | in-process trait | English, Monday first, `YYYY-MM-DD`, 24-hour |
| `PlatformMetrics::local_now() -> DateTime` | in-process trait | the host's clock; headless returns 2026-01-15 09:30:00 |
| `UiCore::cell_text(id, lines) -> Vec<String>` | core query for a backend's accessibility code | — |
| `BackendTestDriver::{table_rows, table_selection, scroll_table, cells, cell_text, frame_times}` | test driver | `None`, reported as a missing readback |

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
| `cell_grid` | `WidgetKind::CellGrid`, its props, mutations and events | on | on | on | on |

Each flag turns on when its backend phase lands, not in W6-A. The iOS scaffold keeps every flag off.

---

## 3. Virtualised list and table

### 3.1 Design

**One native kind.** A list is a table with one column and no header. `List` keeps its API and its behaviour, and gains virtualisation as an option; `Table` is new and virtual by default. Both stand on a new core module, `rows/`, which owns the data, the key index, the diff, the kept range and the selection rules.

**Cells are data; only app views are widgets.** A row's title, subtitle and icon go to the backend as a `TableCell`, so `NSTableCellView`, `GtkLabel` and Win32's DirectWrite draw them natively, with the platform's own selected-text colours. A view the app supplies (an accessory, a `Cell::view`) is a core widget hosted in the cell. A plain row costs no core widget at all, against three today.

**The core answers synchronously.** `RowsVisible` is handled like any event and its batch is applied before the frame is drawn, so rows never appear blank while scrolling. TypeScript apps hand their items to the core as data (§8.3), so they get the same.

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

The closure form still works at any size. It compares keys to find the change: a common prefix and suffix are trimmed first, then the middle is diffed by key.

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
| Which rows are built | a `List`: every row. A `Table`: the visible rows. | `.build_rows(BuildRows::Visible)` on a `List`, `.build_rows(BuildRows::All)` on a `Table`. `Visible` with `ListSizing::FitContent` builds every row and warns in debug builds: that size needs them all. |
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
| Column resizing and reordering | resizable; order fixed | `.resizable(false)`, `.reorderable(true)` |
| Remembering columns | not kept | `.layout(Signal<TableLayout>)`: plain data with widths and order, which the app may store |
| Sorting | a column with `sort_by` sorts the rows when its header is clicked: ascending, then descending. Ties keep their order. | `.sort_mode(SortMode::App)`: only the signal changes and the app sorts. `.unsortable()` per column. |
| After a sort or filter | the selection is kept by key, and the lead row stays where it was on screen if it can | `.after_reorder(KeepLead \| KeepOffset \| ScrollToTop)` |
| Rows added above the viewport | the rows on screen do not move | `.insertion(KeepVisible \| StayAtStart)`. `StayAtStart` follows the top while the list is scrolled to it. |
| Type-to-select | on; matches titles, in a table the first text column | `.type_select(false)`, `.type_select_text(\|item\| …)` |
| State of rows scrolled away | with `All`, kept. With `Visible`, dropped, except in a row that holds focus, marked text, a held pointer or an open popover's anchor | `.build_rows(All)`, or keep state outside the row, as the docs already ask |

**The warning.** It names the list, the count and the option:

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
| Model | the delegate and data source read the row count and held rows | a `GListModel` subclass that reports only its count and item positions | a count and a map of held rows |
| Row height | `tableView:heightOfRow:`, and `noteHeightOfRowsWithIndexesChanged:` with animation off | the row widget's measured height; GTK estimates the rest (*confirm* the scroll bar stays steady) | a running height index in the backend, in `f64` |
| When rows are needed | the clip view's bounds change, and `viewForTableColumn:row:` | the factory's `bind`, gathered to one range, and the adjustment's `value-changed` | before painting, after scroll or size |
| Selection | native, then reported; `selectionDidChange` | `GtkSingleSelection`, `GtkMultiSelection` or `GtkNoSelection` | the shared `rows::SelectionModel` |
| Header | `NSTableHeaderView`, `indicatorImage` for the sort | `GtkColumnViewColumn` with a custom sorter that only reports | drawn; resize by dragging the edge, double click fits the column |
| Scrolling | native | native | wheel, touchpad and the overlay indicator, as `Scroll` on Win32 has them |
| Kit themes | row and cell drawing overridden from `TableLook` (`NSTableRowView` subclass) | CSS classes generated from `TableLook` | `TableLook` |

`rows::SelectionModel` in the core is a pure state machine: clicks with modifiers, arrows, Home, End, Page Up and Down, Select All, ranges and disabled rows. The headless reference, Win32 and the composed list all use it. AppKit and GTK keep their native handling, and a conformance scenario compares the outcome of each input in §3.5 with the reference.

**Where the platform's own keys differ** from §3.5 (AppKit scrolls on Home, End, Page Up and Page Down without moving the selection, *confirm*), the backend follows §3.5, because `List` already documents it and its users' tests rely on it.

**Fallback without `tables`.** `List` mounts the composed list. `Table` mounts a composed grid in a `Scroll`: header buttons, the same cells as labels, no column resizing or reordering. Both build every row, whatever `build_rows` says. Above 500 rows they warn once in debug builds that this backend has no native table, and do not suggest an option that would change nothing.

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

- **Focus.** One `FocusChanged` for the table's id, whichever row has the focus inside it. Focus moving into a hosted control reports that widget, as anywhere.
- **Editing.** There is no in-place editor for text cells in wave 6. `Cell::view` hosts any control; it keeps its row built while it has focus.
- **Drag.** Dragging in empty space selects a range in a multiple-selection list where the platform does (AppKit, GTK `enable-rubberband`). Column headers drag to resize and reorder. Dragging rows is left out (§3.10).
- **Typing.** The backend collects the typed prefix on the platform's interval and sends `TableTypeSelect`. The core searches from the lead row and answers with `SelectRows` and `ScrollToRow`.

### 3.6 Accessibility

| | Roles | Rows that are not built |
|---|---|---|
| AppKit | `NSTableView`'s own table, row, cell and column; `List` sets the list subrole it has today | `NSTableView` exposes every row and asks for a view on demand, which becomes `RowWanted` (*confirm* VoiceOver's row count and "row 5,000 of 100,000") |
| Win32 | UIA `DataGrid` (`List` for a list), `DataItem` or `ListItem`, `HeaderItem`; Grid, Table, Selection, Scroll, SelectionItem, ScrollItem | `ItemContainerPattern` finds a row by name or index and `VirtualizedItemPattern.Realize` builds it, through `RowWanted` |
| GTK | GTK's list, grid, row and cell roles | not in the tree. Built rows carry `POS_IN_SET` and `SET_SIZE`, and tables `ROW_INDEX` and `ROW_COUNT`, so a reader says the position and total (*confirm* Orca reads them). This is GTK's own limit. |
| Headless | `a11y_tree` lists the built rows with ` row=i/n`, then one line `… n more rows` | `HeadlessUi::want_row(id, index)` is the reference for `RowWanted` |

- A row's name is its title, in a table the first text column. Its description is the subtitle and the help. Its hosted views stay accessible on their own.
- A change of sort is announced: "Sorted by Name, ascending". Filtering announces nothing; the count is in the tree. Both strings come from `TableStrings`, plain data with English defaults, so apps can localise them.
- A row kept only because of `RowWanted` is released after 32 newer such rows, or when it leaves the list.

### 3.7 Theming

Uses the existing `list`, `list_row`, `sidebar_row` and `divider` styles, `TextRole::Body` and `Footnote`, `LayoutMetrics::{row_height_*, row_icon_size, row_inset_*}`, and `SelectedBackground` and `SelectedLabel`. One new component style, `table_header`, built from `SecondaryLabel`, `Separator` and `ControlBackground`. The alternate row uses the `GroupBackground` token. No new colour token.

### 3.8 Performance and memory

These are for a `Table`, and for a `List` with `BuildRows::Visible`. A list that builds every row keeps the cost its tests pin today.

| Target | Number | How measured |
|---|---|---|
| Rows supported | 1,000,000 | a headless test that mounts, jumps to the last row and selects all |
| Rows built | at most 2 × the visible rows + 8, plus kept rows | count; gates |
| Mounting 100,000 rows from a closure, 600pt viewport | 30 ms | criterion `rows/mount_100k` |
| Row closure calls on mount | at most the rows built | count; gates |
| One scroll step of 3 rows, core | 1 ms, p95 | criterion `rows/scroll_step`; mutations at most 1 `PutRows` and 1 `ReleaseRows`, gates |
| A page jump in 1,000,000 rows, core | 4 ms, p95 | criterion `rows/page_jump_1m` |
| Frame time while flinging, native, plain rows | 8 ms p95 on an M-series Mac; 16 ms p95 on the CI runners | `frame_times()` over a scripted 5-second scroll; reported |
| One changed row in a `RowStore` of 100,000 | 0.1 ms; 1 `PutRows` with 1 row, or nothing if it is not built | criterion and count; the count gates |
| A closure update of 100,000 items, one changed | 10 ms | criterion `rows/closure_update_100k` |
| Select All on 100,000 rows | 20 ms, 1 range on the wire | criterion and count |
| Memory beyond the app's items, `u64` keys | 64 bytes a row | a counting allocator in the bench |

Scroll cost must not depend on the number of rows: `rows/scroll_step` at 1,000 and 1,000,000 rows differs by less than 20%.

### 3.9 Tests and scenes

- **Headless unit** (`rows/tests/`): splice, move and diff against a reference vector for 10,000 random edits; the selection model against the composed list's existing test inputs; height index with changing heights; kept rows (focus, marked text, held pointer, popover anchor).
- **Headless counts**: the gating rows of §3.8.
- **Component tests**: every existing `List` test runs twice, as it is and with `BuildRows::Visible`, with no assertion weakened. A test that counts widgets per row states both numbers. The warning: silent at 500 rows, printed once at 501 and not again at 600, silent with either option set, and its `FitContent` wording.
- **The two lists look the same** (`lists-pair`): the gallery's Lists page has a switch, "Build only visible rows", and each of its scenes is captured with it off and on. The pair is compared with the polish gate's tolerance, natively, in light and dark: plain, sidebar and pane styles; one and two lines; icons and accessories; selected with and without focus, hovered and disabled rows. Headless, row frames and text positions are equal. A difference is a bug in the native list, not a baseline to bless.
- **Conformance scenarios**: `table-scroll`, `table-select`, `table-keys`, `table-sort`, `table-columns`, `table-hosted-focus` (scroll a focused editor away and back; its text and focus survive), `table-disabled`, `table-splice-while-scrolled`.
- **Accessibility**: a native test per backend that reaches row 5,000 of 10,000 as §3.6 says for it.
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
| Field | `NSDatePicker`, text field with stepper, `presentsCalendarOverlay` on (*confirm*: it opens from the field on macOS 14 and later) | drawn field (§4.4) | drawn field |
| Calendar | `NSDatePicker`, clock-and-calendar style | `GtkCalendar` when the picker has no range and no unavailable days; the drawn calendar otherwise, because `GtkCalendar` cannot show a day as unavailable (*confirm* for 4.14) | drawn calendar, `CalendarView` manner |
| Pinned | Gregorian calendar, UTC, the user's locale for text | — | — |
| `disabled_days` | drawn field and calendar: `NSDatePicker` has only a minimum and a maximum | drawn | drawn |

The choice is made when the picker mounts, in the core: native where the flag is on and no prop needs what the control lacks, drawn otherwise. `.control_style(Themed)` and a kit theme draw it everywhere, like any control (`ControlKind::DatePicker`).

**`DatePicker::optional`** uses the same parts on every platform, since no native field can be empty: while the value is `None`, a bordered button titled with `empty_label`, which sets today (clamped to the range) and focuses the field; while it is `Some`, the picker and a plain `Icon::Close` button named "Clear date" that returns to `None`.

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

- The field is a group named by its label, with the whole value as its value ("15 December 2026"). Segments are named "Day", "Month", "Year", "Hour", "Minute", "Second" and "AM or PM", from `CalendarLocale`, so they are translated.
- The calendar has the `Calendar` role, its days are `Cell`s named with the full date, and it reports selected, unavailable and "today" in the description. A change of month is announced.
- AppKit's and GTK's own controls bring their own accessibility. A native test checks the name from `Field` reaches them.
- Styles: `text_field`, `toolbar_item` for the chevrons, and one new component style, `calendar_day`, with rest, hovered, pressed, selected, focused and disabled states, from `Label`, `TertiaryLabel`, `Accent`, `TextOnAccent` and the same state washes as `list_row`. A day is square: the larger of `min_hit_target` and the widest day number plus `Space::Xs`.
- Chevrons are named by meaning, previous and next, so they swap with right-to-left layout later.

### 4.6 Performance, tests, scenes

- Opening the drawn calendar: at most 110 widgets (two a day, plus the header) and 5 ms in the core (criterion `controls/calendar_open`). Moving one day repaints two days. Changing the month patches text and creates nothing. Counts gate.
- **Tests.** `Date` arithmetic against a table of known dates for 1600 to 2400, including leap years. Every key in §4.4. Clamping. Every `CalendarLocale` order, 12-hour time, and weeks that start on Sunday, Monday and Saturday. Fallback choice for each capability set. The accessible tree of the native and the drawn picker name the same control and value.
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
| Swatches | none in `Well` and `Inline`; `Swatches` without a palette shows 12 evenly spaced hues, black, white and two greys, computed and not per theme | `.palette(..)` |
| Hex field | shown in the drawn panel | `.hex_field(false)` |
| Colour space | sRGB, 8 bits a channel: the type is `Rgba`. A colour chosen outside it is converted and clamped. | none in wave 6: `Rgba` is what every prop carries |

### 5.3 Platform mapping

| | AppKit | GTK | Win32 |
|---|---|---|---|
| Well | `NSColorWell`, default style, opening the shared `NSColorPanel` | `GtkColorDialogButton` with a `GtkColorDialog` (4.10) | drawn well and flyout |
| Alpha | the panel's `showsAlpha`, set when this well becomes active | `with-alpha` | drawn slider |
| Live updates | yes; `committed` on mouse up (*confirm* how to detect it: the panel has no end event) | no (`color_live` off): the dialog reports once, on Select. `Live` behaves as `OnCommit`. | yes |
| Palette | swatches drawn by the core beside the well | the same | inside the flyout |
| `Inline`, `Swatches` | drawn | drawn | drawn |

`NSColorPanel` belongs to the app, not to a window. The backend deactivates a well when it is destroyed, disabled or hidden, or its window closes, so the panel never edits a colour that is gone. `AlertBehavior` blocks it as any window of the app (*confirm*: the event filter from PR #87 covers the panel).

### 5.4 The drawn panel (`controls/color/**`)

Top to bottom: a saturation and brightness square, a hue slider, an alpha slider when asked for, then a preview, a hex field and the palette.

- The square is three `Shape`s: the pure hue, a horizontal gradient from white to clear, and a vertical one from clear to black. The hue slider is a seven-stop gradient. This is why `Prop::Gradient` exists (§2.3). It is a general primitive, also open to apps. **Without `shape_gradients`** the square is a 12 × 8 grid of flat swatches and the sliders use the normal slider track.
- The panel keeps hue and saturation itself, so dragging to black and back returns to the same colour.
- The flyout opens in a `Popover`. Escape closes it and restores the colour from before it opened; a click outside keeps the new one.

| Key | Effect |
|---|---|
| Arrows on the square | 1% of saturation or brightness; with Shift, 10% |
| Arrows on a slider | 1 step; Page Up and Down 10; Home and End the ends |
| Arrows in the palette | move between swatches; Return or Space chooses |
| Hex field | `RGB`, `RRGGBB`, and `RRGGBBAA` with alpha, with or without `#`; applied on Return or when it loses focus; anything else restores the old text |

### 5.5 Accessibility, theming, scaling

- The well has the `ColorWell` role, its label as the name, and as its value a spoken colour: a name from a table of 24 hue, lightness and greyness bands ("dark blue") followed by the hex code. The square is a group of two sliders, "Saturation" and "Brightness", so every screen reader can set it. Swatches are radio buttons with the same spoken names, or the app's (`.palette_named(..)`). Strings come from `ColorStrings`, plain data.
- Styles: `text_field` for the hex field and `slider_thumb`. One new style, `swatch`: the radius, the border, and the selected ring. A swatch's border uses `Separator`, so a colour like the background still has an edge; the selected ring uses `FocusRing`'s colour outside the swatch, at 3:1 against the window. No new token.
- Sliders and the square run from leading to trailing, so they mirror when the toolkit does (§1.3); hex text always reads left to right.
- The panel is 240pt wide at a 13pt body font and scales with it, from `min_hit_target` multiples.

### 5.6 Performance, tests, scenes

- A drag step costs at most 6 `SetProp`s and no layout outside the panel; 1 ms p95 in the core (criterion `controls/color_drag`). The count gates.
- **Tests**: conversion to and from `Rgba` for all 4,096 colours with 4 bits a channel comes back equal; keeping the hue through black and grey; every key; hex parsing; `OnCommit`; Escape; the fallback without gradients; `color_live` off.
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

`CellFrame` also has `resize`, `clear_all`, `clear_history`, `replace_history(lines)` for an emulator that reflows, and `title`. `CellGridHandle` has `size`, `selected_text`, `select_all`, `clear_selection`, `copy`, `scroll_to_end` and `focus`.

**Threads.** The handle owns a screen behind a mutex. `update` locks it, runs the closure on the calling thread and marks what changed. The UI thread takes the changes at most once per frame and sends one `UpdateCells`. Frames the user could never have seen are merged, so a fast writer is never queued and memory does not grow. This differs from `LogSender`, which must deliver every line. Order within one sender is kept; the screen always shows the latest state. If the lock is held when the UI wants it, the UI tries again next frame and never waits.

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
| New output for screen readers | `Announce::Output`: new lines read politely, at most 5 lines a second, "and 120 more lines" for the rest | `.announce(Off)` |

**No override, with the reason.** A wide character always takes two cells: the program and the grid must agree on it, by the width table of `unicode-width`, which emulators also use. Ctrl-Tab always leaves the grid, so a keyboard user is never trapped.

### 6.4 Input

1. While the input method has marked text it gets every key. The marked text is drawn at the cursor, underlined; committed text arrives as `CellInput::Text`.
2. An interactive, focused grid then takes every key **except** these, which go on to the window's key equivalents and menus ("Keyboard dispatch" in the contract):
   - shortcuts with Command on macOS;
   - elsewhere Ctrl-Shift with a letter, and Alt-F4. Ctrl with a letter goes to the program even when a menu command uses it;
   - the shortcuts the app lists in `.pass_through([..])`;
   - Ctrl-Tab and Ctrl-Shift-Tab, which move focus;
   - Shift-Page Up, Shift-Page Down, Shift-Home and Shift-End, which scroll the history.
3. Return, Escape and Tab belong to the grid. The default and cancel buttons do not fire while it has focus.
4. A key that produces text arrives as `Text` only. Everything else, and any character with Control, arrives as `Key` only. No press is reported twice.

Copy is ⌘C, or Ctrl-Shift-C. Paste is ⌘V, or Ctrl-Shift-V and Shift-Insert. The backend reads the clipboard only for a paste the user asked for (`CellPaste`); the core has no other way to read it. An app should wrap a paste for its program itself (bracketed paste).

Read-only grids take focus for scrolling and copying: the arrows, Page Up, Page Down, Home and End scroll, and other keys go on.

Selection lives in the core, in history coordinates, so it stays on its text as output scrolls. Writing over selected cells clears it. Dragging past an edge scrolls.

### 6.5 Platform mapping

| | AppKit | GTK | Win32 |
|---|---|---|---|
| View | one layer-backed `NSView` in an `NSScrollView`, drawing only changed rows with Core Text | a `GtkWidget` with `GtkScrollable`, one cached render node per row | a child window with Direct2D and DirectWrite; a retained bitmap, changed rows only |
| Scrolling | native, to the pixel; the view draws one extra row | the same | wheel and touchpad to the pixel, overlay indicator |
| Text and composition | `NSTextInputClient` | `GtkIMMulticontext` with its client window and cursor location | `WM_CHAR` and `WM_IME_*`, candidate window at the cursor |
| Accessibility | text-area role with "terminal" as its description: value, lines, visible range, selection | `GtkAccessibleText` (4.14) with the terminal role (*confirm*) | UIA `TextPattern`, document type (*confirm* what Narrator reads) |

**All three.** Cells are placed on whole device pixels: the width and height from `cell_metrics` are rounded up at the window's scale and sent again when it changes. Glyphs are positioned per cell, never by the run's own advances. Ligatures are off. A missing glyph uses the platform's font fallback, scaled down if it is wider than its cells. Box drawing and block characters (U+2500 to U+259F) are drawn as geometry, from one core function, `cells::box_glyph(char, size) -> Vec<BoxPart>`, so lines join on every platform at every scale. Everything else is text.

**Fallback without `cell_grid`.** A read-only `Scroll` with one monospaced label per visible line, in one colour. Input is not reported and `.on_input` warns once.

### 6.6 Theming

A new component style, `terminal: TerminalStyle { background, foreground, cursor, cursor_text, selection, palette: TerminalPalette }`. The backgrounds and text use `ControlBackground`, `Label`, `Accent` and the unfocused and focused selection tokens. `TerminalPalette` is the 16 ANSI colours. Indexes 16 to 255 are the standard 6 × 6 × 6 cube and grey ramp, computed.

The ANSI colours are given here as a rule, not as values, because the theme's colour method is changing. Each is solved from its hue against the terminal background in each appearance: at least 4.5:1 for the eight normal colours except the one nearest the background, which is at least 3:1, and the bright ones lighter in dark and darker in light. Presets and kits use the same solver the kit uses for status colours. `contrast_issues` checks the 15.

Changing the theme resends the paint table and no text.

**Text scaling.** The font size is the body size of the platform, so it follows what the backend reports, and the grid offers fewer cells at 200%. **Right to left.** Columns always run left to right, as programs address them by number. Right-to-left text is shown in the order the program wrote its cells, which is what terminals do.

### 6.7 Performance and memory

| Target | Number | How measured |
|---|---|---|
| A whole new screen, 200 × 60 with 2,000 paint changes: core | 3 ms, p95 | criterion `cells/full_frame` |
| The same, drawn natively | 8 ms p95 on an M-series Mac | `frame_times()`, reported |
| Sustained full-screen redraw | 60 frames a second, 720,000 cells a second | 10-second native run; reported |
| A writer at 20 million cells a second from another thread | no queue, at most one `UpdateCells` a frame, and a key press handled within 2 frames | headless count for the patches, gates; native time, reported |
| One typed character | 1 run of 1 cell and 1 cursor; under 40 bytes on the wire | count; gates |
| A scroll of one line | 1 `CellScroll` and 1 run | count; gates |
| Scrolling the history one line | at most 1 new row sent | count; gates |
| Memory | 8 bytes a cell, and blank line ends are not stored; 10,000 lines of 200 columns stay under 18 MB | counting allocator |

A backend holds only the rows on screen plus one. The history stays in the core.

### 6.8 Accessibility

- The grid has the `Terminal` role, its label, and as its value the visible lines. Caret position follows the cursor. Select, copy and read-by-line work through the platform's text interface.
- History is readable by scrolling. On AppKit and UIA the text range covers it, with lines fetched when asked for. That uses a synchronous core query, `UiCore::cell_text(id, lines)`, in the style of `UiCore::return_key()`.
- Announcements use `Announce` and follow §6.3. Text the user just typed and the program echoed is not announced.

### 6.9 Tests and scenes

- **Unit**: damage merging against a reference screen for 10,000 random frames, where applying the patches gives the same cells; wide and combining characters at the right edge; every selection mode; copy text; `box_glyph` edges meeting at 1×, 1.25×, 1.5× and 2×.
- **Conformance**: `cells-type`, `cells-keys` (the claims of §6.4, with a default button and a menu shortcut in the window), `cells-compose`, `cells-select-copy`, `cells-scroll-history`, `cells-resize`, `cells-paste`, `cells-focus-escape`.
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
| — | `WindowOptions` carries `autosave` (version 10) and `activation` (version 12), and alerts carry `AlertBehavior` (version 12). None has a TypeScript API. |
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
  commands: [
    { id: 'vm.delete', title: 'Delete…', icon: 'delete', role: 'destructive',
      enabled: () => selected.get().length > 0, onInvoke: remove },
  ],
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
6. **Handlers cannot veto**, because the app runs in a Worker on Node and Bun. Enabled and checked state is pushed (`SetCommandState`), never asked for.

### 8.3 Lists, tables and the cell grid

- Items stay JavaScript objects. The package builds each row's record and sends the whole set once, then only splices, through a new `stream` prop `rows` on `List` and `Table` (`{ at, remove, insert }`, `{ from, count, to }`, `{ at, set }`). A stream write is taken in order and never replaced by a later one. The existing `items` prop keeps working.
- `RowStore` in JS has the Rust store's methods. A closure or signal is compared by key, then by object identity: an unchanged object costs no call to `cell`.
- Sorting runs in JavaScript and sends a permutation as moves, or a reset when more than half the rows move. The core always sees `SortMode::App`.
- A cell with a view (`{ view: () => … }`) is built when its row is: the core asks with a `RowsBuilt` node event, and the cell stays empty for the one hop it takes to the Worker. Text cells have no such gap. This is the one place where TypeScript differs from Rust, and the docs say so.
- `CellGrid` takes frames through `Op::UpdateCells`, merged per animation frame in the package.
- **`buildRows: 'all' | 'visible'`** on `ui.List` and `ui.Table`, with Rust's defaults, read from the schema: `'all'` for a list, `'visible'` for a table. `docs/TYPESCRIPT.md` shows it in the first `List` example. The published native library is a release build, where Rust's warning is compiled out, so the package prints the same one itself, with `console.warn` and the TypeScript spelling. It knows the row count and the props. It prints nothing when `NODE_ENV` is `production`.
- **Target**: 100,000 rows of three text cells in a `Table` are sent and shown in 250 ms on Node (M-series Mac), and one changed row is one op under 200 bytes. The byte count gates.

### 8.4 Not in TypeScript in wave 6

Status items, the activation **policy**, popovers with app content, the `Settings` window, web view navigation decisions and panic hooks. `docs/TYPESCRIPT.md` "Gaps" lists them. The ported showcase is Notes without its Settings window.

---

## 9. Phases

### 9.1 Order

Two agents at a time. Each row of the table is one slot, and its two phases touch different files. A phase starts when its dependencies are on `main`.

| Slot | Agent 1 | Size | Agent 2 | Size |
|---|---|---|---|---|
| 1 | **W6-A** Shared protocol (WS-1 E) | L | **W6-B** Form-row icon and subtitle (WS-10 C) | S |
| 2 | **W6-C** Rows core, `List`, `Table` (WS-10 D) | L | **W6-D** Cell grid core (WS-1 F) | L |
| 3 | **W6-E** Cell grid on AppKit (WS-4 F), the first of the three | L | **W6-F** Table on Win32 (WS-5 F) | L |
| 4 | **W6-G** Table on AppKit (WS-4 G) | L | **W6-H** Cell grid on GTK (WS-6 F) | M |
| 5 | **W6-I** Table on GTK (WS-6 G) | L | **W6-J** Cell grid on Win32 (WS-5 G) | L |
| 6 | **W6-K** Pickers, core and native (WS-2 D) | L | **W6-L1** TypeScript: components, themes, alerts (WS-8 D1) | L |
| 7 | **W6-M** The wave gate (WS-7 F) | S | **W6-L2** TypeScript: commands, new widgets, examples (WS-8 D2) | L |

**Why this order.** The protocol is first, so there is one version bump. Appliance waits for the grid on macOS, so W6-E is the first backend phase. Tables come before pickers because they are the larger gap (H16) and the riskier work. Each backend crate has one agent at a time.

**What may move.** W6-L1 needs only W6-A, so it can take any free slot after slot 1. W6-K needs only W6-A too. If agents are short, drop from the end: W6-L2, then W6-K. W6-M comes last: it needs every widget phase that is not dropped, but not W6-L2.

**Starts when** wave 5 is signed off (`wave5-done`). W6-A and W6-B may start earlier, once PR #87 and 5b's core-layout phase have merged: W6-A touches the alert and window types, W6-B touches `form.rs` and shares the row text rules.

### 9.2 Rules for all phases

`DESIGN_REVIEW.md` §4.0 applies, rules 10, 11, 15 and 16 above all. Also:

- The gate, snapshot approval, expected-failure and `native` label rules of wave 5 hold.
- A phase that turns a capability on adds its row to the contract's capability table, deletes its expected-failure lines, and lists every *confirm* item of its section with the result.
- A core phase lands with its capability off on the native backends, its fallback working, and its scenarios listed as expected failures with the backend phase as owner.
- `schema.js`, `wire.d.ts`, the C header and the snapshots are generated. Two phases in one slot may both change them; whoever merges second regenerates them and lists them in the PR.
- Each phase updates `docs/WIDGETS.md` or `docs/COMPONENTS.md` and `docs/BACKEND_CONTRACT.md` for what it adds, and reports its §3.8, §4.6, §5.6 or §6.7 numbers.

### 9.3 W6-A — Shared protocol

**Owns** `protocol.rs`, `backend.rs`, `headless.rs`, `headless/**`, `inspect.rs`, `tree/mod.rs`, `tree/wire.rs`, `tree/wire/**`, `tree/apply.rs`, `tree/events.rs`, `docs/BACKEND_CONTRACT.md`, `docs/BINDINGS.md`. By exception: the regenerated `packages/aluminium-ts/{schema.js,wire.d.ts}` and C header, `metrics.rs` for the two trait methods, and wildcard arms in the backends if the compiler asks.

**Does** all of §2: types, encoding, one version bump, capabilities, validation, contract text. The headless reference handles every new message: rows and their index shifts, `SelectionModel` (in `rows/selection.rs`, created here), the row request order, cell patches, date and colour values. It applies the tree ops of §2.5 to the existing Rust components.

**Acceptance.**

- `PROTOCOL_VERSION` rises once. Golden bytes exist for each new family. A message of the previous version is refused.
- `coverage.rs` passes: each new variant has a scenario, or a line in `uncovered.txt` naming the phase that removes it.
- Headless tests for each sentence of §2.1's contract, among them: a splice above, inside and below the held rows and the selection; `RowsVisible` unchanged is not sent; a request during a batch is answered after it.
- An ops client shows an alert with each `AlertBehavior` and gets one answer, opens a window with `autosave` and `activation`, and runs a command from a toolbar it set.
- With every new flag off, every existing golden is unchanged but for the version number.
- `cargo check --target aarch64-apple-ios -p aluminium-mobile` passes.

**Depends on** PR #87.

### 9.4 W6-B — Form-row icon and subtitle

**Owns** `components/content/form.rs` and its tests, the composite kinds for `Field`, `LabeledContent`, `Section` (adding `iconColumn` and `enabled`) and a new `NavigableRow`, `docs/COMPONENTS.md`, `examples/gallery-rs`'s Forms page and `gallery.scenes`.

**Does** §7.

**Acceptance.** Every test in §7.4. Existing form goldens do not move. The regenerated schema lists the new props with no version change. `gallery.forms-rows` is captured on three platforms.

**Depends on** 5b's core-layout phase.

### 9.5 W6-C — Rows core, `List` and `Table`

**Owns** `rows/**` (new), `components/content/{list.rs,table.rs}` and tests, the `table_header` style in `theme/components.rs`, the `List` and `Table` composite kinds, the fallback table, `benches/rows.rs`, the gallery's Lists page and a new Tables page.

**Does** §3 except the backends: `RowStore`, the key index and diff, kept rows, heights, `RowsHandle`, hosted cells, sorting, columns, `BuildRows` and its warning, strings, the `rows` stream prop.

**Acceptance.**

- The gating counts of §3.8, headless, at 1,000, 100,000 and 1,000,000 rows, and the criterion numbers beside their targets.
- Every existing `List` test passes unchanged, and passes with `BuildRows::Visible`. Differences in counts are listed.
- 10,000 random edits to a `RowStore` leave the same headless table as a fresh mount.
- With `tables` off, the Tables page mounts through the fallback and passes the same selection and activation tests.
- Every row of §3.3 has a test of its default and of its override.
- A `List` without `build_rows` mounts what it mounts today, so no existing golden moves.
- The warning's tests of §3.9 pass, and no example or gallery page prints it.
- The option is easy to find: `docs/COMPONENTS.md` shows `.build_rows(BuildRows::Visible)` in the first example of `List` and says when to use it in the paragraph after, before selection. Its "Size" paragraph, the module documentation of `list.rs` and the rustdoc of `List::new` say the same, in place of "not virtualised".
- The Lists page has the switch of §3.9, and the headless half of `lists-pair` passes.

**Depends on** W6-A, and 5b's `ListRow` truncation.

### 9.6 W6-D — Cell grid core

**Owns** `cells/**` (new), `view/cells.rs` (new), the `terminal` style and its solver in `theme/**` (by exception, agreed with WS-9), the `CellGrid` composite kind, `benches/cells.rs`, the gallery's Terminal page.

**Does** §6 except the backends: the handle and sender, the screen and history, merging, paints, selection, copy text, the key claims, `box_glyph`, announcements, the fallback.

**Acceptance.** §6.9's unit and thread tests. The gating counts of §6.7. Every row of §6.3 has a test of its default and override. `contrast_issues` is empty for the terminal colours in every preset and built-in kit, light, dark and high contrast. A key press on a focused grid reaches a Default button only in read-only mode.

**Depends on** W6-A. It and W6-C each add one line to `lib.rs`, `prelude` and the gallery's page list; whoever merges second resolves it.

### 9.7 W6-E, W6-H, W6-J — Cell grid on AppKit, GTK, Win32

**Own** a new module each: `appkit/cell_grid.rs`, `linux/cell_grid.rs`, `win32/cell_grid.rs`, with the driver hooks and native tests beside them, and the capability flag.

**Do** §6.5 and the platform column of §6.8.

**Acceptance**, each on its platform:

- The `cells-*` scenarios pass natively, with keys, composition and paste delivered through the platform's real event path.
- Box-drawn lines have no gap at 1× and 2× (Win32 also 1.25× and 1.5×): a pixel test along the joins.
- Native test of the accessible text: the visible lines, the caret, and the selection read back through the platform's interface.
- The frame times of §6.7 are reported. Native captures of the scenes are attached.
- 10 minutes at full redraw leave memory within 5 MB of the first minute.
- W6-E also: Appliance runs its console on it and reports. Its findings are fixed or logged before the phase closes.

**Depend on** W6-D. W6-H also needs the `GtkAccessibleText` floor, GTK 4.14 (decision D9).

### 9.8 W6-F, W6-G, W6-I — Table on Win32, AppKit, GTK

**Own** new modules `win32/table/**`, `appkit/table/**` and `linux/table/**`, with driver hooks, native tests and the flag.

**Do** §3.4 and the platform row of §3.6. W6-F draws the control: text, icons, header, focus ring, row states from `TableLook`, hosted cells as child windows clipped to the cell area, scrolling, the overlay indicator, and the UIA providers.

**Acceptance**, each on its platform:

- The `table-*` scenarios pass natively, and the `lists` scenes with `BuildRows::Visible`.
- `lists-pair` (§3.9) passes natively on this platform.
- No blank row: a scripted fling through 100,000 rows reads every drawn frame's visible rows, and each has content.
- A hosted text field keeps its text, focus and marked text while its row is scrolled out and back.
- The accessibility test of §3.6 at row 5,000 of 10,000.
- Frame times reported. Scenes captured in light and dark, focused and unfocused.
- W6-F: a capture of the Win32 table beside the WinUI 3 gallery's list, in light and dark, judged with the rubric of `DESIGN_SYSTEM.md` §9.3, has no zero.
- Windows and GTK evidence comes from CI's native jobs, as usual.

**Depend on** W6-C.

### 9.9 W6-K — Pickers

**Owns** `controls/date/**`, `controls/color/**`, the `calendar_day` and `swatch` styles, the two composite kinds, `appkit/pickers.rs`, `linux/pickers.rs`, `Prop::Gradient` in the three backends' shape modules, `calendar_locale` and `local_now` in the three backends' metrics, and the gallery's Pickers page. No other phase works in the backend crates in this slot.

**Does** §4 and §5.

**Acceptance.** The tests of §4.6 and §5.6. Every row of §4.2 and §5.2 has a test of its default and override. The `date-*`, `color-*` and `shape-gradient` scenarios pass natively on three platforms. Native tests set the system panels' colours and receive events. The calendar follows a system locale changed in the test (`de_DE`, `en_US`, `ar_EG` for a Saturday start, with Latin digits accepted).

**Depends on** W6-A, and the state colours of `design-kit/state-contrast` on `main`. If it runs long, split off the native pickers as a second PR: the drawn ones work everywhere first.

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
- L2: the numbers of §8.3, `buildRows` with both defaults and both values, and the long-list warning: printed once from `console.warn` at 501 rows, silent with `buildRows` set and with `NODE_ENV=production`.
- All examples pass on QuickJS, Node and Bun, on the three CI platforms.

**Depend on** W6-A. W6-L2 also on W6-L1, W6-C, W6-D and W6-K.

### 9.11 W6-M — The wave gate

**Owns** `crates/aluminium-testkit/**`, `tests/visual/**`, `docs/TESTING.md`, `docs/design/reviews/**`.

**Does**

1. Extends the wave 5 polish gate to the new scenes, so a change of their pixels blocks.
2. Adds `lists-pair` (§3.9) to the gate on the three platforms. The backend phases made it pass one by one; here it becomes a check that stays.
3. Makes the new contact sheets and prepares the scored review.

It changes no default and re-blesses no existing baseline: lists build every row, as before (decision W6-2). It is size S because the gate, its scripts and its procedure exist from wave 5. A fault it finds in a widget goes to that widget's owner.

**Acceptance.** `lists-pair` passes on three platforms in light and dark. Scenes from before wave 6 have not moved, except where a wave 6 phase changed them with approval. All conformance lists hold no entry owned by wave 6 without a reason the coordinator accepted. Every new scene scores at least 16 of 20 with no zero, on each platform. Ten runs of `main` in a row have no visual failure. Owner sign-off ends the wave (`wave6-done`).

**Depends on** W6-B, W6-E to W6-K, or those of them that are built.

### 9.12 New files and owners

| Area | Owner in wave 6 |
|---|---|
| `rows/**`, `components/content/table.rs` | WS-10 |
| `cells/**`, `view/cells.rs` | WS-1 |
| `controls/date/**`, `controls/color/**` | WS-2 |
| `theme/components.rs` | WS-2. W6-C, D and K each add their own style, one at a time by slot |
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
| **A. Leave it out of wave 6 and plan drag and drop as the next protocol work (decided)** | Wave 6 stays at 14 phases. Lists cannot be reordered by dragging until then. |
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
- From the B3 audit of fixed defaults, wave 6 takes single-click activation only. Window resizing and title-bar buttons, window placement, popover and dialog dismissal, the standard menu bar and `Slider::step` stay with 5b or a later phase.
