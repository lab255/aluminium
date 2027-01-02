# Writing a language binding

Aluminium's core has two client layers over one tree. The Rust builders
(`Column`, `Dyn`, `list_keyed`, signals) are one client. A language binding
is another: it drives the tree with plain-data **ops** and hears back plain-data
**app events**. There are no closures, no thread-locals and no reactive runtime
in that seam, so a binding can live in another thread, or in another process.

This page covers the ops vocabulary, the three ways to connect (in-process,
from another thread, over the wire), and the rules a binding must follow.
The API reference is the rustdoc for `aluminium_core::runtime::tree`.

```
 binding (any thread)            UI thread                         backend
 ─────────────────────           ─────────────────────────         ─────────
  Vec<Op>  ── UiHandle::post_ops ─▶ UiCore ── tree ── Vec<Mutation> ─▶ native
  AppEvent ◀── app-event sink ────  (layout, ids, order)  ◀── Event ──  widgets
```

## Nodes and ids

The binding allocates node ids itself: any `NodeId(u64)` below
`NodeId::RESERVED` (`1 << 63`). The upper half belongs to the Rust builders,
so both kinds of client can share one `UiCore`. An id is retired when its
node is removed and may not be reused (`OpError::DuplicateNode`).

Nodes are created **detached**. A detached node can be fully configured
(props, style, listeners, children) but has no native widget. When a node is
inserted under a node that belongs to a window (or becomes a window's root),
the core creates the widgets of the whole subtree in document order, each
`Create` carrying every prop set so far. Configure first, attach last, and
the backend sees one `Create` per widget with no follow-up `SetProp`s.

Window ids are the binding's too: `WindowId`s it opens with `Op::OpenWindow`.
Builder windows skip ids a client has used.

A binding touches only what it created. An op naming a node at or above
`NodeId::RESERVED` (removing it, setting its props, inserting it or into it,
listening on it) fails with `OpError::ReservedId`, and `CloseWindow` on a
window the binding did not open fails with `OpError::WindowNotOwned`, like
any failing op (below).

## Ops

| Op | Effect |
|---|---|
| `CreateNode { id, kind }` | A detached node of a `NodeKind`. |
| `SetProp { id, prop }` | Set one `Prop`. An unchanged value costs nothing. `Hidden(true)` hides the subtree: no layout space, widgets kept. On a composite, only the props its kind lists (see [Composites](#composites)). |
| `SetStyle { id, style }` | Replace the node's layout `Style`. `flex_grow` is optional: absent or `null`, nothing is said, and a view that fills its space does so; 0 is said, and it does not. |
| `InsertChild { parent, child, before }` | Insert `child` before `before` (last when `None`). A child already under `parent` moves (its widgets get a `Reorder`). |
| `RemoveNode { id }` | Remove the node and its subtree; their widgets are destroyed, leaves first. |
| `RemoveChildren { id, also }` | Remove all that the binding has in the node, which stays, and the nodes `also` that are there then. A view in a row of a list or a table stays until its cell is released (`CellsReleased`), and `also` must not name a node that `id` is in. For content that is made anew where the binding cannot be sure what arrived (see [When an op is refused](#when-an-op-is-refused)). |
| `Listen { id, events }` | Which events the node reports (`EventMask::CLICKED \| EventMask::TEXT`, ...). Replaces the previous mask. On a `Surface`, also turns on its clickability, hover and focus. |
| `OpenWindow { window, options, root }` | A window whose content is the detached node `root`. |
| `CloseWindow { window }` | Close it and destroy its widgets. |
| `StartTimer { id, ms, repeat }` / `StopTimer { id }` | Timers in the binding's own id space. |
| `SetText { id, text, seq }` | A programmatic text write to an input (see below). |
| `Focus { id }` | Move keyboard focus. |
| `SetCompositeProp { id, name, value }` | Set a composite's prop by name (see [Composites](#composites)). |
| `SetRecord { id, subject, maybe, props, menu }` | Give a composite another record to show, whole (see [When an op is refused](#when-an-op-is-refused) and [Composites](#composites)). |
| `InsertSlotChild { parent, slot, child, before }` | Put `child` in a composite's named slot. |
| `SetTheme { target, theme }` | Theme the app, a window or a subtree (see [Themes](#themes)). |

### The shell, cells and rows

The app-level requests a binding needs to match the Rust shell, and the
ops of the cell grid and of hosted table cells. See
[`docs/design/WAVE6.md`](design/WAVE6.md) §2.5.

| Op | Effect |
|---|---|
| `ShowAlert { id, window, options }` | An alert, answered by `AppEvent::Alert` with the same `id`; `window: None` shows it with no parent window. |
| `ShowFileDialog { id, window, kind, options }` | An open or save panel, answered by `AppEvent::FileDialog`. |
| `ShowDialog { id, window, dialog, content }` / `CloseDialog { id }` | A dialog around the detached node `content`, answered by `AppEvent::Dialog`. |
| `ShowToast { window, toast }` | A toast; its action reports `AppEvent::ToastAction`. |
| `SetCommands { commands, groups, standard }` | The app's commands and menus, replaced together: what Rust's `Commands` holds. Entries name commands by id; an unknown id fails with `UnknownCommand`. |
| `SetCommandState { command, enabled, checked }` | Enable, disable or check one command. |
| `SetToolbar { window, items }` | A window's toolbar. |
| `SetContextMenu { id, entries }` | A node's context menu (`Separator` is for context menus only). On the composites `List`, `Table` and `Sidebar` it is the menu of their rows, and `RowMenuShown` names the rows it opens for; on `CellGrid` it replaces the standard menu. Another composite refuses it with `UnknownProp`. |
| `SetWindowTitle`, `SetWindowAppearance`, `FocusWindow` | The same as the Rust `WindowHandle` methods. |
| `Announce { window, message, priority }` | Have a screen reader read `message` out, without moving the focus. `window` is the window it concerns, or `None`; one that is not open fails with `UnknownWindow`. `priority` is `Polite` or `Assertive`. Nothing answers it. An empty message does nothing, and so does any on a backend without the `announcements` capability, which a debug build of the core says once. Version 24. |
| `UpdateCells { id, frame }` | Ordered edits to a `CellGrid` node's screen (`CellFrame` of `CellEdit`s). A node of another kind fails with `WrongKind`. |
| `AttachCell { cell, content }` | Mount the detached node `content` in the hosted table cell a `CellsWanted` asked for. |

**Rows** are data. `List` and `Table` take them once as `items` records, and
then edits through `rows`, a prop each write of which is carried out in order
(`{ at, remove, insert }`, `{ from, count, to }`, `{ at, set }`, `{ order }`),
so that one changed row of 100,000 is one small op. An edit that names a row
that is not there refuses the whole write with `BadPropValue`, and changes
nothing: keep your own order of the rows as the core has it. Sorting is the
binding's: it sends an `order`. Send `items` again only to start afresh.

**A `CellGrid`** made with `NodeKind::CellGrid` has its screen from then on:
frames written before it is shown are there when it is.

Spec types (`tree::*Spec`) are the shell components' props as plain data:
`CommandSpec`, `CommandRoleSpec`, `CommandGroupSpec`, `MenuEntrySpec`,
`StandardCommandsSpec`, `ToolbarItemSpec`, `ToolbarItemRoleSpec`,
`DialogSpec`, `DismissalSpec`, `ToastSpec`, `ToastActionSpec`. The `*Spec`
enums convert to and from the shell's own (`CommandRole`, `CommandGroup`,
`Dismissal`) variant for variant.

**Callbacks.** `CallbackId(u64)` names one registration of one callback: a
command's handler, a toast's action, or a hosted cell's factory. The client
allocates it, never reuses it, and allocates a new one whenever the
callback is replaced. It keeps the callback until `CallbacksRetired` names
it; each id is retired once, after every event that can invoke it. An open
menu is a snapshot: `Command` carries the callback of the item as it was
shown. Every `cell` of a `CellsWanted` gets exactly one `CellsReleased`,
before its factory's retirement.

A batch applies in order. An op that fails changes nothing, and the error says
why (`UnknownNode`,
`CannotInsert`, `IsWindowRoot`, `RootNotDetached`, `ZeroDuration`,
`UnknownComposite`, `UnknownProp`, `BadPropValue`, `UnknownSlot`,
`UnknownCommand`, `DuplicateRequest`, `WrongKind`, `Unsupported`, ...). What
becomes of the rest is [below](#when-an-op-is-refused). Ops never panic,
whatever their input.

### When an op is refused

A refused op is a bug in the binding. Since version 26 a client can name its
batches, and then such a bug costs that op and no more. The first op of a batch
may be `Batch { id: { generation, number } }`. Numbers count up; a client that
takes the place of another on the same core (a reload) takes a greater
`generation`. A batch that comes after a later one is refused whole
(`BadBatch`).

**Only the refused op is skipped.** The rest of the batch and the later batches
are applied, and nothing is sent again. The core says which op it was:
`Rejected { error, batch, op, node, request, lost, stale, name }`. `op` is its place
in the batch, where the `Batch` op is 0 and stands for the whole batch. `node`
and `request` are what it was about, if it was about one, and `name` is what the
op is called (`"SetProp"`; of one that cannot be decoded, what is there).

* Ops that fail only because a node or a window was refused before are counted
  in `lost` and not told one by one. A request among them (an alert, a dialog, a
  file panel) is told by itself, as somebody waits for its answer.
* After a refused `OpenWindow` a later `CloseWindow` in the same batch is refused
  too (`WindowKept`), so that no app is left without a window.
* A refused `CreateNode` or `ShowAlert` whose id is taken changes nothing of the
  one that has it. A client that makes an id twice is broken: its later ops on
  that id go to the node that is there.
* After a refused `ShowDialog` the client removes the content it made for it.
* An id that two requests have at once is the client's fault: a refusal for one
  of them may be taken for the answer to the other.
* In JSON an op that cannot be decoded is one refused op as well (`Unreadable`),
  with the node, if one can be read from it. A binary batch, or JSON whose outer
  form is broken, is refused whole before any change, and the host says so.
* Of a batch that is refused whole, by the host or with `op` 0, nothing arrived.
  Every request in it is over without an answer, and each widget whose record it
  wrote to needs the whole one (below).

**A widget with a record.** What `List`, `Table`, `Sidebar`, `Select`, the date,
time and colour pickers and `WebView` show and act on is their record; the
schema's `record` lists its parts, and the context menu is one of each. One op
brings another one, whole:
`SetRecord { id, subject, maybe, props, menu }`. It is checked first and applied
whole or not at all, so the rows of A never stand under the number of B. Changes
within a record can go as before, prop by prop. (A `CellGrid` has no record. It
takes a plain `subject`, and a lost frame is an error and no more.)

In a `SetRecord`, `Null` is a part that is empty: no rows, nothing selected. It
never means "as before". A part that is left out is refused (`BadRecord`), but
for `selected` or a picker's `value`, which the user may hold. With another
record for sure (`maybe: false`) nothing is selected then. With `maybe` the
selection stays on the rows that are still there, also if `subject` is new:
leave it out if your app does not hold it, and never send `Null` for "I do not
know".

A whole record is all that counts from then on: a selection that was sent before
it, and waits for the end of its batch, is not applied to it.
A `SetRecord` with all rows (`items`) builds the views in them anew, but with
`maybe` for the one that has the focus; send edits where nothing was refused.

Where a part of a record is refused, however it was sent, the widget is
**stale**, and `stale` names it. It stays on the screen as it was, but its open
menu closes, nothing that the user does in it or in its rows is reported, and
writes to its record are passed over. An op that acts on it (`postMessage`,
`scrollTo`, `reload`) is refused, as it is meant for the record that did not
arrive; only a `Focus` still moves the keyboard, as nothing that is typed there
is reported. The next whole record heals it. What the user did in it before that is
never reported, and does not stay on the screen: each control in it that the user
changed shows again what it did before, and so does a picker whose value you leave
out. If you write to such a control before that, your value counts, and a `SetText`
that answers the last edit you heard of is not too old. So a few letters may go;
they never end up in another record.

**What to send at a report.**

1. For each widget in `stale` send the record as your app has it now: all rows as
   `items`, and what is `selected` if your app holds it.
2. `Unreadable` without a `node`, but with the `name` of an op that writes to
   records or one you do not know, may have been a part of any record. Send that of
   every widget that had an op in this batch or a later one. It is enough to keep
   the number of the last batch for each widget. If the record of that batch was
   another one for sure, say so again (`maybe: false`): the core has not heard
   it.
3. If such a repair is refused as well, the widget is shown as disabled. Tell the
   app, and send again when something changes that the record says or names,
   not before. Compare with what you have when the report *arrives*: a command
   that the menu names may have come back between the repair and its report. Then
   the repair goes once more at once.
4. A report about a batch older than the last whole record of that widget needs
   nothing. A widget that is gone needs nothing either, so do not keep it.

**A reload** has nothing to make good. When the first batch of a newer
generation is posted, the core still builds what the older ones hold, and drops
what they would show or start: alerts, panels, dialogs with their content,
toasts, announcements, focus, timers, and messages to a page. A dialog's content
is removed only if it is in no window. An op that is being carried out at that
moment, and a page that is being loaded, are not taken back.

**A batch without a name** has the old rule: the first refusal ends it, and
the next batch is applied to what is there. The two can be mixed. The hosts send
their timers that way, and the npm package its fonts, whose refusal is the app's
to hear of. `UiCore::apply_ops` and `alu_app_apply` return the error of such a
batch, and of one that is refused whole.

## App events

| Event | When |
|---|---|
| `Node { id, seq, subject, kind }` | A node reported an event it listens for: `Clicked`, `TextChanged { text, composing }`, `Submitted`, `Toggled`, `ValueChanged`, `SelectionChanged`, `HoverChanged`, `FocusChanged`, `KeyDown`; and a composite's semantic events: `Invoked`, `Selected(keys)`, `Activated(keys)`, `Dismissed`, `SplitChanged`, `Navigated(url)`, `TitleChanged(title)`, `Message(text)`. |
| `Window { window, kind }` | A window the binding opened: `CloseRequested`, `Resized`, `AppearanceChanged`, `ScaleChanged`. |
| `Timer { id }` | A binding timer fired. A one-shot timer is gone afterwards. |
| `Rejected { error, batch, op, node, request, lost, stale, name }` | An op was refused (see [When an op is refused](#when-an-op-is-refused)). |

The shell's: `Alert { id, button, suppressed }`, `FileDialog { id,
paths }`, `Dialog { id, action }`, `Command { id, callback, window,
row_menu }` (`row_menu` is `{ node, subject, keys }` when it was chosen in the
menu of rows of a list, table or sidebar, as they were when it opened, and
`null` anywhere else),
`CallbacksRetired { callbacks }`, `ToolbarSearch { window, item, text }`,
`ToolbarChoice { window, item, selected }`, `ToastAction { window, id,
callback }` and `Undeliverable { event, error }`.

More node events, with the `EventMask` bit that asks for each:

| Node event | Bit | When |
|---|---|---|
| `Pointer` | `POINTER` (13) | A press, a drag or a release on a surface. |
| `DateChanged`, `ColorChanged { color, committed }` | `VALUE` | The user picked a date or a colour. |
| `AccessibilityAdjusted(value)` | `VALUE` | An assistive technology asked a surface with `Prop::AccessibilityRange` for this value: within the range and on a step. Set the range again if it takes it. |
| `SortRequested { column, direction }` | `ROWS` (14) | The user chose a column's sort. |
| `ColumnsChanged` | `ROWS` | The user resized or moved columns: every column in order, with a width of 0 for one that has its own. |
| `CellInput`, `CellsResized { columns, rows }` | `CELLS` (15) | What the user typed or did in a cell grid, and how many whole cells fit. |
| `CellsCleared` | `CELLS` | The user chose Clear in a cell grid's menu, and its screen and history are empty. Empty yours, and send a whole frame: a partial one that was on its way fills only the cells it names. |
| `CellsWanted(Vec<CellRequest>)`, `CellsReleased` | always sent | Rows with views of the client's came and went. |
| `RowMenuShown(keys)` | always sent | The menu the client gave a list, table or sidebar opened for these rows: the selection, or the one row outside it. It comes before every command of that menu, each of which names them too. |

**Views in rows.** A record of a `Table`'s cell (`view`) or of a `List`'s
row (`accessory`) may name a cell factory, a `CallbackId`. When the row is
built, `CellsWanted` names the cell and that factory; the client builds the
view and answers with `AttachCell`. It is told nothing of the row, neither its
key nor its record: **a factory names one view of one row**. The cell belongs
to the row's record, and sorting keeps it. An edit of `rows` that sets a row
(`set`) to a record with the same key and the same factory keeps the cell too,
and the client is asked nothing: the same key and the same factory mean the
same view, with the controls in it and what is typed there. A client whose view
is to be another one names another factory, and one whose view shows something
of the row brings that up to date itself. Every other new record has a new
cell, also one that is equal: rows sent whole (`items`), a row put in by a
splice, and a record under another `subject`. The view is disposed with its
`CellsReleased`, and at once if it comes after that.

**Paths.** `FileDialog`'s paths cross as `NativePath`, never lossily: a
path that is valid Unicode is `Utf8(string)` on every platform, and one
that is not keeps the host's own units, `Unix(bytes)` or
`Windows(u16 units)`. In JSON that is `{"Utf8": "/tmp/a.txt"}`,
`{"Unix": [47, ..., 255, ...]}` or `{"Windows": [67, 58, ...]}`; on the
wire, tag 0, 1 or 2 and then a postcard string, byte buffer or sequence
of u16. A binding gives its app a string for `Utf8` and a byte or u16
buffer otherwise (a `Uint8Array` or `Uint16Array` in TypeScript); passing
that buffer back to the host's file APIs opens the same file.

**Undeliverable.** No event batch is ever dropped or panics in the
encoder. An event that cannot be encoded is replaced by `Undeliverable {
event, error }`, naming its variant and the error, and the rest of the
batch arrives as usual. It is a bug in the core: log it.

A close request does **not** close the window: the binding decides, and sends
`CloseWindow` if it agrees. When the binding's last window closes and no other
windows are open, the app quits, unless the app turned that off with
`quit_on_last_window_closed(false)`.

### Web downloads

Without a handler, the core asks where to save. To take over that decision
on a `WebView`, add `EventMask::DOWNLOADS` (bit 16) to `Listen`.
`ALL` includes only events that report something, and so not that bit.

**Answer every `DownloadRequested`**, even if the subject changed or
the handler went away before delivery (answer `Refuse` in those cases).
The event gives `download`, `url`, `name`, `mime`, `size`, `origin`, `trusted`
and `user_initiated`. Only save automatically if trusted. C uses the
existing op interface. For node 7 and download 3, this asks the user
with the cleaned suggested name.

```json
{"AnswerDownload":{"id":7,"download":3,"answer":{"Ask":{"name":null}}}}
```

The other answers are `"Refuse"` and `{"Save":{"path":{"Utf8":"…"},"overwrite":false}}`.
Use `CancelDownload { id, download }` to stop a request or transfer. Track
`DownloadChanged { download, state }` by download number across subject
changes. `DownloadsMissed { reason, count, url, origin, trusted }` reports
downloads that never started, with `reason` `Limit` or `Dropped`. Listen for it
with `EventMask::DOWNLOADS_MISSED` (bit 17, in `ALL`); without it the core writes
a line to stderr. Do not log the `url`, which may hold a token. Counts fit in 53 bits. Larger sizes and totals become unknown,
and received bytes saturate. Late answers are ignored.

Removing the bit refuses unanswered requests. A panel or transfer already
started continues without reports. Send `EndDownloads` at a client reload
commit or worker exit to refuse its questions and cancel its transfers.
Rust's navigation policy including `NavigationAnswer::Download` has no C
or TypeScript equivalent. See [web downloads](BACKEND_CONTRACT.md#web-downloads).

## Text inputs: the `seq` rule

A controlled input (one whose text the binding rewrites, upper-casing it say)
races the user: by the time the binding answers one edit, the user may have
typed again. The tree numbers each node's text edits; every
`Node { kind: TextChanged, seq, .. }` carries the count so far. Echo it back:

```text
user types "a"   → Node { seq: 1, TextChanged("a") }
user types "ab"  → Node { seq: 2, TextChanged("ab") }
binding answers  → SetText { text: "A",  seq: 1 }   dropped: seq 2 superseded it
binding answers  → SetText { text: "AB", seq: 2 }   applied
```

A `SetText` whose `seq` is older than the node's latest edit is dropped, so a
slow binding can never overwrite text the user typed after the edit it is
answering. Writing what the input already shows sends nothing. Use `SetProp`
with `Prop::Text` only for inputs the user cannot be typing in.

During an IME composition (`TextChanged { composing: true }`) a write that
differs from what the input shows is held, and how the composition ends
decides it:

* **Committed**: the user's text wins. The commit arrives as an ordinary
  `TextChanged { composing: false }` and the held write is dropped; answer
  it like any edit.
* **Cancelled**: the held write is applied, and the text the input method
  restored is **not** reported, so the binding's value stands. With nothing
  held, the restored text arrives as an ordinary edit.

The Rust builders follow the same rule: a commit reaches `on_input` and the
binding, and the held write is dropped; a cancel over a held write reaches
no handler, and a binding's model gets the held value back.

## Controlled checkboxes, sliders and selects

The tree records the user's `Toggled`, `ValueChanged` and `SelectionChanged`
as the widget's current value, so a binding that refuses a change by writing
the old value back (`SetProp { Checked(false) }` after a `Toggled(true)`) is
heard: the write reaches the widget. Writing the value the user just chose
sends nothing.

## Composites

The node kinds above are primitives: one native widget each, styled by the
binding. The design system's themed controls, layout primitives and semantic
components (`Form`, `Field`, `Button`, `VStack`, `Banner`, `List`, ...) are
**composite kinds**: `NodeKind::Composite(kind)`, where `kind` is the 32-bit
FNV-1a hash of the kind's name (`CompositeKind::named("Form")`). The core
expands each one with the same Rust builder a Rust app calls, so an ops
client gets the same native tree, themed by the same tokens, as the
equivalent Rust code.

The schema export (`aluminium_capi::schema`, and `schema.js` in the JS
package) lists every kind under `composites`: its `name`, `tag`, the Rust
`builder` it exposes, and its `props`, `slots`, `events` and `clientProps`.
A prop says whether the binding must give it (`required`; a record's field
too), and a slot whether it holds one node (`single`). Generate bindings
from it.

* **Props** are set by name with `SetCompositeProp`. A value is a `Value`:
  `Null` (the default), `Bool`, `Int`, `Number`, `Text`, `Color`, `Length`,
  `List` or `Record`, checked against the prop's type (`Enum` props take
  one of their `names` as `Text`; `Record` props take one record, and `Records` props a list of them,
  with those fields, which are text except for a list row's `titleLines`
  and `subtitleLines`, which are `Int`). A shortcut (a button's `shortcut`,
  the entries of a grid's `passThrough`) is modifiers and a key joined with
  `+`; the schema's `shortcuts` has the names, which count without their
  hyphens and in letters of either size. Spaces, tabs and line ends around a
  part do not count; any other white space is a wrong key. A
  character counts in its small form (`i` for `I` and `İ`). The core leaves out
  one that names no key, and says so in the log: refuse it where it was
  written. A `fontFamily` in double quotes (`"Mono"`) is the app's own, also
  when a built-in one has that name. `spacing`, `rowSpacing` and
  `columnSpacing` are other names for `gap`, `rowGap` and `columnGap`: both
  write the same prop, so the last write wins. A prop marked `bound` drives a control in place
  (a switch's `on`, a field's `text`), and the user's changes are kept as
  its value; a prop marked `stream` is a stream of writes into the control
  (a log's `append` and `clear`, a web view's `postMessage` and `reload`):
  each write is taken once, in the order it was made among all the
  composite's stream props, none replaces another, and writes made before
  the composite is shown are kept. No re-render, theme or new widget takes
  one again; any other prop re-renders the composite, and the
  reconciler patches only what changed.
  A node can stay and stand for something else from now on: another account's
  rows, another record's date. For a kind with a `record` in the schema that is
  an op of its own, `SetRecord { id, subject, maybe, props, menu }`, with every
  part of the record: a list's rows, a table's columns too, a select's options,
  the menu. `subject` is a number that the binding chooses, a new one each time.
  `selected` may be left out: then nothing is selected, or with `maybe` or the
  same subject what was, of the rows that are still there. A menu, a calendar or a colour panel the user has open on the node
  was for what it stood for, and closes with nothing chosen; a date or a colour
  typed in a picker and not written yet is dropped. In a table's row a view with
  the focus stays while its record changes, but not under another `subject`:
  the core releases its cell and asks for that of the new record
  (`CellsReleased`, `CellsWanted`). `maybe: true` is for a binding that cannot
  tell whether a list or table shows another record's rows: a menu closes and
  the events name the number, but the views in the rows stay as within one
  record, with the focus and what is being typed or composed. Rows may come as
  edits (`rows`) of those the core has, in place of `items`. A kind without a
  record takes `subject` as a prop, an `Int` that is not negative, or
  `maybeSubject`, which is the same there; the other kinds refuse the two
  (`BadRecord`).

  **Late events.** The core and the app run apart, so what the user did may
  reach the binding after it went on. Each `Node` event has the `subject` the
  core had last been given for the node when it produced the event, 0 before
  the first, and a `Command` chosen in a menu of rows has the one from when
  the menu opened. The binding gives a node a new number each time, keeps the
  last, and drops a choice or a value with another one: it was made for what
  the node stood for before. In doubt it is dropped, as the user can choose
  again and cannot take back what happened to another record. Of a menu of
  rows it checks the keys in `row_menu` as well, against the rows it has now:
  a row that is gone or disabled runs nothing. The npm package does this for
  the menus of rows, `Select` and the date, time and colour pickers. Four
  things follow:
  * The node and the keys may be right and the callback not: `SetCommands`
    can be refused and the rows not. So a binding
    checks a command that has a `row_menu` once more: its callback is the one
    the app has for that command still, or it was made since the node went on
    to what it stands for now. Then a handler that serves every record runs,
    one that was replaced while the menu was open runs, and one that another
    record had does not. What was made in the turn that brings the rows, and
    is there no more at its end, counts as made before them. A new title or
    confirmation makes a new callback, as the user chose by what they read. So
    does another object that declares the command, also with the same function:
    what was chosen before, and waits for its confirmation, runs on the object
    it was chosen for. (The npm package takes two plain objects with the same
    function and signals for one, so an app that makes them anew at each render
    does not have its bars built again.)
    A command that is disabled by now runs nothing, whichever callback was
    chosen. The user chose by the titles of the submenus too, and the event
    names only the command: so the menu is in the `SetRecord`, also if it was
    sent already.
  * Where the app's code fails to give the menu, the commands or their
    `enabled` for the new rows, the binding still has those for the rows
    before. They are not for these: the npm package sends the rows with an
    empty menu until it can be built.
  * The id of a view in a row says what to build, not for whom. Rows whose
    content is the same keep their views, so a binding gives the views of
    another record's rows new ids, also where the app's function is the same.
    Two plain arrays in one place may be of one record, as an app may copy its
    rows at each render: the npm package then sends `maybe: true` and keeps
    the ids. A store, a signal or a key says which it is.
  * A binding that cannot tell whether a new value is another record or the
    next step of a drag sends no new `subject`, and then the event is taken for
    the new one. That is a picker given a plain value in the npm package: it
    needs a key.
* **Widget props**: `SetProp` on a composite sets a prop of the view it
  builds, if the kind takes it: its names are the schema's `clientProps`.
  Every kind with a view of its own takes `Hidden`; one that builds a
  control or a text also takes `Tooltip` and the `Accessibility` props (a
  search field, segmented control, icon or picker fewer). Any other prop
  is an `UnknownProp`, never ignored, and so is every one on a kind its
  owner reads as data (`Section`, `Field`, `LabeledContent`,
  `NavigableRow`, `Pane`). The client's value lies over the composite's own
  on the control the composite builds: setting, changing and clearing it
  go straight to that widget and render nothing. It stays through
  re-renders, themes and new widgets, and one set while no widget is there
  to take it waits for the next. An empty text or `false`
  sets nothing: the composite's own value comes back, or what its owner
  gives it (a field's name, a control size scope's size), or the widget's
  default; a client therefore
  cannot show assistive technology what the kind hides from it. A composite
  whose view is the client's own node (`ControlSizeScope`) hides that node
  where it is; shown again, the node is as the client's own `Hidden` says.
* **What keeps the widgets**: a theme, a style, a widget prop or `Hidden`
  that comes, changes or goes on a composite leaves the native widgets in it
  and in its slots mounted, with their focus and text (a hidden or disabled
  control gives up the focus). So do the kind's own props, except those that
  change what it is made of: a `Page`'s `scroll` (the scroll view is the
  native parent of all in it, and no op moves a widget to another); a `Surface`'s `role` to or from `None`; a split's `autosave`; a
  `Table`'s `columns` and `header`; a `List`'s `buildRows`; a control's
  `controlStyle`; and the `controlSize` of a stack, `Grid` or `Page` that is
  itself in a cell of a `Grid`. A theme that
  changes the tier of a control (native or drawn) gives it a new widget,
  with its value and focus.
* **Slots** are filled with `InsertSlotChild`. A composite in a slot is read
  by its parent as data (a `Section` in a `Form`'s `sections`, a `Field` in
  a `Section`'s `rows`, a `Pane` in a `SplitView`'s `panes`); any other node
  is placed where the component puts the slot and keeps its widgets while
  it stays there, through its owner's re-renders. Such a node gets what the
  component gives a control it builds (a field's accessible name,
  description and required mark; a control size scope's size), unless the
  binding set that prop itself. These follow the component: a cleared
  `help` or `required` turned off clears them, and a node the binding
  inserts later under the slotted node gets them too. A `List`'s `accessory` slot pairs each child
  with a row by `accessoryKeys`. `InsertChild` into a
  composite fills its first slot. `RemoveNode` on a slotted node takes it
  out of the slot. Putting a child into a slot, moving one or removing one
  leaves the other children mounted: each is matched by its node id, a
  composite as well as a primitive, also where the component builds
  something around the child (the rows of a `Form`, the cells of a `Grid`,
  which may move from one row to another). The exception is the panes of a
  `SplitView`, which are fixed for its native widget and matched by position.
* **Events** come back as `AppEvent::Node` for the composite's id, when the
  binding listens for them: `INVOKED`, `SELECTION` (for `Selected`),
  `ACTIVATED`, `DISMISSED`, and `CONTENT` (split, navigation, title and
  page messages), plus the controls' own (`TOGGLED`, `TEXT`, ...). A bound
  prop's change made by the binding is not reported back, nor is a value
  settling at mount. `Selected` follows one rule for `List`, `Table` and
  `Sidebar`: after each batch, also one with a refused op, the keys the list has selected are compared, as
  sets, with those the binding asked for. If they differ there is one
  `Selected` with what the list has, so a key without a row (or with a
  disabled one) is refused once and is not selected when its row comes later.
  A list or table reports a selected row that goes as well; a `Sidebar` keeps
  its destination while only its `items` change, so one that a filter hides
  is still the page shown. Writing the keys that a list or sidebar has already
  is no fresh request: it is accepted and nothing is said, also of a
  destination that a filter hides. A text composite (`TextInput`, `SecureInput`,
  `SearchField`) reports its editor's `seq` and `composing`, and takes
  `SetText` on its own id with the same stale-write rule as a primitive.
  `Focus` on a composite's id focuses its control, wherever its owner
  rendered it; on a composite read as data (a `Field`), the first
  focusable control in its slots.
* **Colours and lengths** in props may be theme tokens, by name:
  `ColorSpec::Token("Accent")`, `LengthSpec::Space("Related", 1.0)`,
  `LengthSpec::Metric("RowInset", 0.5)`. They resolve against the theme in
  scope and follow it. An unknown token name is a `BadPropValue`. A
  `SetStyle` may carry token spacing too (`Style`'s token gap, padding,
  margin and row gap): it is resolved in the core against the node's theme.
* **`SetStyle` on a composite** gives it its outer layout: size, minimum and
  maximum, grow, shrink, basis, margin and self-alignment. The other fields
  are the component's own and are ignored. Each field it sets lies over the
  composite's own, whichever tier it is in, and gives the composite's own
  value back when it is cleared; changing it renders nothing. On a control
  whose tier can follow the theme it is the same layout the Rust builder's
  setters give. A token's margin follows the theme where the composite is
  shown. A percentage minimum replaces the theme's, and counts as none where
  the parent has no fixed height. A composite read as data (`Section`,
  `Field`, `LabeledContent`, `NavigableRow`, `Pane`) and a
  `ControlSizeScope`, which adds no node, have no layout of their own: a
  style that sets any of these fields on one is an `UnknownProp` with the
  field's name. Style what is in the scope, or a stack around it.

`Text` is a composite with a role in the theme's type scale and a token
colour, and `Surface` takes token colours and lengths over its role's look:
both follow the theme, where a `Label` or a raw surface has the values the
binding resolved. A `Surface` with no `role` sent is a `Group`; `None` is
the plain container that `Surface::new()` makes in Rust.

Two kinds are settled by what the binding listens for when the node is first
mounted, and keep that: a `Surface` is a button if it listens for `INVOKED`,
and a `CellGrid` whose `mode` is `auto` takes keys if it listens for `CELLS`.
So send `Listen` before the node is attached, and make a new node to change
it. A pressable `Surface` gets no name from the core: the platform names it by
the text it shows, or give it an `AccessibilityLabel`.

The app shell's views are composites too: `NavigationSplit` (`sidebar`,
`content`, `detail` and `inspector` slots; `detailShown` is bound and
reports `Toggled`), `Sidebar` (destinations as `items`
records, grouped by their `section`; `selected` is bound and reports
`Selected`), `Tabs` (`tabs` records, with the `content` slot child at each
tab's index; `selected` is bound) and `StatusBar`. A `NavigationSplit`'s
pane widths follow the theme unless `sidebarWidth`, `contentWidth` or
`inspectorWidth` give a `min`, `ideal` and `max`. While its collapsed sidebar is shown over
the content, a primitive placed in the `sidebar` slot moves to the overlay
(a node has one place), so put a composite such as `Sidebar` there.

A composite exists only inside a running core (`UiCore::apply_ops` and
`UiHandle`): a standalone `tree::Ui` refuses composite ops with
`OpError::NeedsRuntime`.

## Themes

`SetTheme { target, theme }` themes `ThemeTarget::App`, a `Window` the
binding opened, or a `Node` and its subtree (slots included). `theme` is a
`ThemeSpec`: `Preset(Macos | Fluent | Adwaita | Aluminium)`, `Kit(DesignKit)`
(the same design kit a Rust app builds a theme from), `System`, or
`Inherit` to drop the target's theme. The nearest theme wins (node, then
window, then app). A theme on a composite its owner reads as data applies
to what the owner builds from it: a `Field` or `LabeledContent`'s control
(the row's label follows the form), a `Section`'s rows, a `Pane`'s content.
`System` follows the platform's metrics as they change, as an app with no
theme does.
Re-theming from one kit to another patches props and frames only: no widget
is created or destroyed. Switching between the system theme and a kit can
change a control's tier (the platform's button and a kit's drawn one), which
replaces those widgets, as it does for a Rust app.

## Fonts

`RegisterFont { family, source, figures }` registers a font file under a
family name (`FontSource::Bytes`, or `FontSource::Path`, whose path
crosses the wire as a `NativePath` like a file-dialog path: JSON
`{"Path": {"Utf8": "/fonts/a.ttf"}}`), process-wide and
at any time; `FontFamily::Named(name)` on text selects it, and text already
using the family re-lays out. A family never registered draws in the
system font, without an error. A file the core cannot register is
`OpError::Font { family, reason }`: send each `RegisterFont` in a batch of its
own, so that the answer is for that font. A binding resolves a
relative path itself (the TypeScript hosts resolve it against the entry
module). See [FONTS.md](FONTS.md).

## Connecting

### In-process, single-threaded: `tree::Ui`

`Ui` is the tree with no backend attached: apply ops, feed backend events,
take mutations. It is what tests and out-of-process hosts use.

```rust
use aluminium_core::runtime::tree::*;

let mut ui = Ui::new();
ui.apply(&[/* CreateNode, SetProp, InsertChild, OpenWindow, ... */])?;
send_to_backend(ui.take_mutations());
for event in ui.handle_event(event_from_backend) {
    // AppEvents for the binding
}
```

### Inside a running app, on the UI thread: `UiCore::apply_ops`

An embedded interpreter that runs on the UI thread can apply ops directly and
install a sink for its events:

```rust
core.set_app_event_sink(|events| interpreter.dispatch(events));
core.apply_ops(&ops)?;      // mutations come out of the next flush or event
```

The sink runs after a batch's mutations are computed, on the UI thread. It
must not call back into the core; it may post to a `UiHandle`, or queue the
work for later.

### From another thread: `UiHandle`

`UiHandle` is `Clone + Send + Sync` and the only `Send` type the core hands
out. Get it with `UiCore::handle()` (backend or embedder) or `ui_handle()`
(while a window builds or an event runs).

```rust
let handle = core.handle();
core.set_app_event_sink(move |events| to_binding.send(events).unwrap());
std::thread::spawn(move || {
    handle.post_ops(build_ui()).unwrap();
    for events in from_ui {
        handle.post_ops(respond(events)).unwrap();
    }
});
```

`post_ops(Vec<Op>)` queues a batch; `run_on_ui(closure)` queues a closure
that runs on the UI thread, batched like an event handler, where it may use
signals and every builder API. Both fail with `UiClosed` once the core has
quit or been dropped. Closing is atomic with posting: a post either lands
before the close (and is dropped with the queue) or is refused.

**What the backend can do.** `UiCore::capabilities()` says it once the backend
has started. A binding that builds its first frame before the run asks
`aluminium_capi::platform::capabilities()` (`alu_backend_capabilities` in C),
and `platform::when_started` for what the backend then declared, if that
differs (whether a Linux desktop has a tray, say). The TypeScript hosts do both:
`capabilities` is right from the first render on and follows a change.

**Quitting is terminal.** From the moment the app asks to quit (`quit()`,
or its last window closing under the policy), and through the teardown
that follows, the core refuses new work: `apply_ops` returns
`OpError::Quitting`, `try_open_window` and `UiCore::open_window` return
`OpenWindowError::Quitting`, `spawn_local` returns `SpawnError`,
`try_interval` returns `TimerError::Quitting`, posts return `UiClosed`, and
every `WindowHandle::is_open()` is false. The panicking forms
`open_window` and `interval` do nothing then and return a handle that is
never open or never ticks.

The core tears down once: after the batch that ends with `Quit`, after a
contained panic, or when the last `UiCore` clone drops (a clone's drop does
nothing). In order: every open window's reactive scope is disposed
(cleanups run with their window current), app-level state is shut down,
local tasks and the closures still queued are dropped, then deferred drops
are released. Each step runs outside any borrow of the core, and each
window's cleanups and each dropped task or closure under its own
`catch_unwind`: a panic there never skips the rest, never unwinds out of a
drop, and the first one is kept for `UiCore::take_panic`.

Queued work runs when the core drains its queue, in posting order: in
`UiCore::wake()` and `UiCore::flush()`, and after every event
`UiCore::handle_event` processes (a tick, input, a window event), so a
backend whose waker fires late does not strand posts while it is busy with
other events. Only the outermost entry point drains: when a handler calls
back into the core (a nested `handle_event` or `flush`), the queue waits
until the outer call finishes, which drains it once, with no current
window, and returns the result (or `[Quit]` if posted work panicked) to
the backend. One drain runs at most 64 queued items
(posted batches, closures, task polls) so the event loop keeps turning under
a flood; if work remains it calls the waker again, and the next wake carries
on. `UiCore::has_posted_work()` reports whether anything is waiting. A backend makes that prompt by
installing a waker:

```rust
core.set_waker(move || post_noop_event_to_main_loop()); // any thread
// on the main thread, when that event arrives:
apply(core.wake());
```

The waker is called from the posting thread after every post, by a drain
that leaves work behind, and at once by `set_waker` itself if work is
already waiting. It must only
schedule the wake (`PostMessage`, `g_idle_add`, `CFRunLoopSourceSignal`,
...), never call into the core. Headless tests just call
`HeadlessUi::flush()`.

Rust code that wants async on the UI thread uses `spawn_local(future)`: the
future is polled there, and its waker (which is `Send`) reschedules it
through the same queue.

A `SignalSetter<T>` (`handle.setter(&signal)`, or `signal.setter()` while
building) is a typed shortcut for one kind of closure post: `set(value)`
and `update(f)` write one signal from any thread, and do nothing once the
signal is disposed (see [REACTIVITY.md](REACTIVITY.md#background-data)).

**The same shape in JavaScript** *(a proposal for WS-8, not yet an API)*.
A JS binding has one UI isolate, which
owns the reactive graph, and does background work in a `Worker` (or a Node
`worker_threads` worker), which cannot touch it. The worker → setter → UI
pattern maps onto message passing:

* The UI side creates the signal and hands the worker something it can
  transfer: a raw `MessagePort` whose messages are writes, or a `{ id }`
  token the binding routes. On the worker side, a small binding wrapper
  around that port or token provides `.set()`, `.update()`-style patches
  and `.isAlive()`; a bare `MessagePort` has none of these.
* The worker calls `setJobs.set(value)`, which `postMessage`s the
  structured-cloned value. Like `T: Send`, the value must be cloneable;
  closures cannot cross, so `update(f)` becomes either a whole-value `set`
  or a named patch (`append`, `patch(index, fields)`) applied on the UI
  side.
* The UI isolate's message handler applies the write inside a batch, in
  arrival order per port, which is the same per-sender ordering
  `SignalSetter` gives. A write to a disposed signal is dropped, and
  `isAlive()` turns false so the worker can stop polling.
* Pair it with the binding's `ListKeyedWith(items, key, row => ...)` so a
  poll that changes one record updates one row.

An ops-only binding that keeps its state on its own thread needs none of
this: it posts `SetProp` ops through `post_ops`, and the drain applies them
the same way.

### Over the wire: feature `wire`

With `--features wire`, every type of the vocabulary (`Op`, `AppEvent`,
`OpError`, and the backend protocol's `Prop`, `Mutation`, `Event`, ...)
implements serde, and `tree::wire::{encode, decode}` frame a message as the
`PROTOCOL_VERSION` varint followed by postcard bytes.

```rust
let bytes = wire::encode(&ops)?;               // Vec<Op> → bytes
let ops: Vec<Op> = wire::decode(&bytes)?;      // checks the version
```

Enum variants are encoded as their index in declaration order and struct
fields in declaration order, so **order is the protocol**: variants are only
appended; renaming is free, reordering or removing needs a new
`PROTOCOL_VERSION`. `decode` rejects other versions (`WireError::Version`),
trailing bytes and malformed input, and never panics. Tests pin the bytes
of a sample of every message family and the tag of every variant of every
enum, so a reorder fails the build. CI should build and test with
`--features wire`.

Version 3 added the WS-1 D2 accessibility and presentation vocabulary
(`Mutation::Announce`, `Prop::Modal`, new system colours and roles).
Version 4 added the composite ops, their values and errors, the semantic
node events and their `EventMask` bits (9 to 12), `NodeKind::Shape`, and
`Style`'s font weight, line height, token spacing and grid and alignment
semantics.
Version 16 (wave 6) added the tables, pickers and cell grids of the backend
protocol, the ops and app events above, `NodeKind::CellGrid`, three
`EventMask` bits (13 to 15) and four `OpError`s. A version 15 message is
refused.
Version 20 (W6-L2) added `NodeEventKind::{CellsCleared,
AccessibilityAdjusted, RowMenuShown}`.
Version 21 (W6-Q) let every composite kind take `subject`.
Version 22 (W6-Q2) made that a number, and added `Node`'s `subject` and
`Command`'s `row_menu`.
Version 23 adds [web downloads](#web-downloads), event mask bit 16 and
the optional file dialog message.
Version 24 (W6-AN) adds `Announce`, with an `AnnouncementPriority`.
Version 25 (W7-0) adds the prop `TextTabKey` of a `TextArea`.
Version 26 (RX-1) adds the ops `Batch`, `SetRecord`, `RemoveChildren` and `Unreadable`, four
errors (`BadBatch`, `BadRecord`, `Unreadable`, `WindowKept`), and what `Rejected`
says beside the error. A kind with a record takes no plain `subject` any more.
Version 27 (KB-4) adds the prop `ModalToolbar` of a `Surface`, and `toolbar` at the
end of a dialog's spec: whether the window's toolbar works behind the dialog.
Version 28 makes `flex_grow` of a `Style` optional: a view that fills its space
does so where it is absent, and 0 is said.
Version 31 adds `DownloadsMissed` and event mask bit 17; `ALL` is now 196607.
Version 32 adds the capability `native_controls_preferred`: the automatic control
style gives the platform's own controls. The published backends all say no.
Version 33 (ROW-1) adds the prop `AccessibilityActions` of a `Surface`: what assistive
technology may do with it. The rows of a list have it by themselves.
Version 34 (ROW-2) lets a `Table` take it too, and adds the event `RowPressed`:
assistive technology pressed a row of a native table. The core handles it; an app
hears its `on_activate`.
Version 35 adds the prop `FocusRing` of a `Surface`: whether it has a focus ring
(`Platform`, `Shown`, `Hidden`). The kinds `Surface`, `List` and `Sidebar` take it
as `focusRing`.
Version 36 adds the prop `WebKeys` of a `WebView`, which the kind takes as `keys`: who
gets a key first that is pressed in the page (`AppFirst`, `PageFirst`). It needs the
new capability `web_view_keys`, which iPad does not have.

## Dev mode

A host whose language can load code into a running app can replace the app's
code while it runs ([TYPESCRIPT.md](TYPESCRIPT.md#dev-mode) is the user's
side). The session is `aluminium_capi::dev`, behind the Cargo feature `dev`: it
has the versions, their digests, the results and the errors, and answers its
clients on any thread, whatever the app's code does. The host loads modules and
patches the tree. In C the functions are in `aluminium.h` under `#ifdef
ALUMINIUM_DEV`; the messages are JSON.

**The app's side**, in this order:

1. `alu_dev_new(options)`, then `alu_dev_bind(dev, app, { entry, host,
   headless }, &out)` before the run. `out` is `{ root, entry, loadTimeoutMs }`.
   A session is a number, as is a client: 0 is none, and one that was freed is
   refused on every thread, and never given out again.
2. Load version 0 of the entry module. For each module under the root, ask
   `alu_dev_ask` for `{ type: "resolve", version, from, specifier }` (the
   answer is `{ path }`, `{ file }` for one that is not replaced, or `{ error }`)
   and `{ type: "source", version, path }` (`{ text }`).
3. Say how it went with `alu_dev_reply`: `{ type: "started", runtimeErrors, notes?,
   windows }`, or `{ type: "failed", error }`. Version 0 has `loadTimeoutMs`
   as later ones do; a host whose engine cannot end a loop needs another thread to
   say that it is late.
4. From then on the event callback may get an object where a batch of events is
   an array: `{ "dev": { "cmd": "load", version, timeoutMs, state } }`. Load that
   version, build the new view without sending ops, then send everything as
   one batch; answer `{ type: "result", version, outcome, … }`. A version that
   does not start sends nothing.
5. An error later on is `{ type: "error", error }`. After the run,
   `alu_dev_stopped`, and `alu_dev_free` once.

`packages/aluminium-ts/dev.js` is the host-independent part for JavaScript.

**A client** is `alu_dev_client_new(dev, rights)`. `alu_dev_client_send` takes
`{ id, method, params }` and returns at once; `alu_dev_client_receive` gives the
answers (`{ id, result }`, or `{ id, error: { code, message } }`) and the
events (`{ event, data }`), and can wait for one. The methods are `hello`,
`status`, `errors`, `subscribe` (`{ events }`: only those), `apply`, `revert`
(`{ to }`), `restart` and `stop`. `hello` gives `devProtocol`, which grows by
adding fields and methods.

## Checklist for a binding

* Allocate node ids below `NodeId::RESERVED`; never reuse a removed id.
* Build subtrees detached, attach last.
* `Listen` for exactly the events you handle; nothing else crosses.
* Answer text edits with `SetText` carrying the edit's `seq`.
* Treat `CloseRequested` as a question; answer with `CloseWindow` or nothing.
* Touch only your own nodes and windows (`ReservedId`, `WindowNotOwned`).
* Name your batches. Handle `Rejected`: log it, as it is a bug in the binding,
  settle the request it names, and send the whole record of each widget in
  `stale` ([When an op is refused](#when-an-op-is-refused)).
* From another thread, use only `UiHandle`; install a waker in the backend.
* Pin your encoder to `PROTOCOL_VERSION` if you speak the wire format.
* Prefer composite kinds to hand-styled primitives: they are themed, and
  generate their props, slots and events from the schema's `composites`.
