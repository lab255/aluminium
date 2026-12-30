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
| `SetStyle { id, style }` | Replace the node's layout `Style`. |
| `InsertChild { parent, child, before }` | Insert `child` before `before` (last when `None`). A child already under `parent` moves (its widgets get a `Reorder`). |
| `RemoveNode { id }` | Remove the node and its subtree; their widgets are destroyed, leaves first. |
| `Listen { id, events }` | Which events the node reports (`EventMask::CLICKED \| EventMask::TEXT`, ...). Replaces the previous mask. On a `Surface`, also turns on its clickability, hover and focus. |
| `OpenWindow { window, options, root }` | A window whose content is the detached node `root`. |
| `CloseWindow { window }` | Close it and destroy its widgets. |
| `StartTimer { id, ms, repeat }` / `StopTimer { id }` | Timers in the binding's own id space. |
| `SetText { id, text, seq }` | A programmatic text write to an input (see below). |
| `Focus { id }` | Move keyboard focus. |
| `SetCompositeProp { id, name, value }` | Set a composite's prop by name (see [Composites](#composites)). |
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

A batch applies in order and stops at the first failing op: that op and the
rest are not applied, and the error says why (`UnknownNode`,
`CannotInsert`, `IsWindowRoot`, `RootNotDetached`, `ZeroDuration`,
`UnknownComposite`, `UnknownProp`, `BadPropValue`, `UnknownSlot`,
`UnknownCommand`, `DuplicateRequest`, `WrongKind`, `Unsupported`, ...). Ops
never panic, whatever their input.

### The outcome of a batch

Since version 26 a client can name its batches and learn what became of each.
The first op of a batch may be

```json
{"Batch":{"id":{"generation":1,"number":42},"resumes":null,"confirm":false}}
```

`number` counts up, and gaps are allowed. `generation` is the client's own: one
that takes the place of another on the same core takes a greater one, and what
the earlier client still has on its way is refused (`BadBatch`).

**A refusal** arrives as `Rejected { error, batch, op }`. `op` is the place of
the refused op in the batch as it was sent, from 0; the `Batch` op is op 0.
What is before it was applied, a selection that waited for its rows too.
It and all after it were not. At op 0 the batch was refused as a whole, as
the app is quitting (`Quitting`) or the header is wrong (`BadBatch`): then there
is nothing to resume, and to send it again is of no use.

**The batches on their way** when an op is refused were made for a tree that is
not there. The core skips each of them whole, and says nothing more of them,
until one comes with `resumes` set to the number of the refused batch. So after
a `Rejected` the client knows what the core has: everything up to the refused
op, and nothing after it. It sends the rest in order, in a batch that resumes:
the ops after the refused one, then those of each later batch, then what is
new. Each is carried out once, a toast or a `Focus` as well as a prop. If that
batch is refused as well, the same holds again, with its number.

**The journal.** To do that, a client keeps what it sent until the core has
answered for it. `confirm: true` asks for `Accepted { batch }`: every batch up
to that one was applied, or its `Rejected` came before. Then those can be
dropped. A batch of the `Batch` op alone can ask too. Asking costs one
event, so ask when there is something worth dropping, not each time.

**The refused op** itself is a bug in the client, and is not sent again. What
counts on it has to be made good by hand: the npm package drops the ops on a
node whose `CreateNode` was refused, sends all rows of a list again after an
edit that was refused, and settles the promise of an alert or a dialog that was
refused.

**What the core has for a widget names no other record than the one whose rows
it shows.** So where the rows of a new record did not arrive, nothing goes out
that vouches for them: not the `subject`, and not the new selection. The
selection the core has is cleared and the menu taken off, as its commands are
the new record's by then. A choice in the rows that stayed is dropped by its
number, `Selected` and `Activated` as well as a command of the menu. All of it
comes with the next thing that brings all rows. A menu or a selection that is
refused itself leaves none.

An op that the host cannot read (`send` says `false`) is the same: the ops
before it are sent, each by itself, and it counts as refused, also where it was
alone in its batch.

**A client that does not name its batches**, as those before version 26, has
the old rule. `batch` is `null`, and the core goes on with the next batch, which
may then meet a tree that lacks something. (Over the wire a client of another
version is refused as a whole.) The two can be mixed: a refused batch without a
name holds up nothing, and none is skipped. The hosts send their timers that
way, and the npm package its fonts, whose refusal is the app's to hear of.

`UiCore::apply_ops` and `alu_app_apply` return the error as before; for a
named batch the event comes too. A batch that cannot be decoded never reaches the
core and has no outcome: `alu_handle_post` says so at once.

## App events

| Event | When |
|---|---|
| `Node { id, seq, subject, kind }` | A node reported an event it listens for: `Clicked`, `TextChanged { text, composing }`, `Submitted`, `Toggled`, `ValueChanged`, `SelectionChanged`, `HoverChanged`, `FocusChanged`, `KeyDown`; and a composite's semantic events: `Invoked`, `Selected(keys)`, `Activated(keys)`, `Dismissed`, `SplitChanged`, `Navigated(url)`, `TitleChanged(title)`, `Message(text)`. |
| `Window { window, kind }` | A window the binding opened: `CloseRequested`, `Resized`, `AppearanceChanged`, `ScaleChanged`. |
| `Timer { id }` | A binding timer fired. A one-shot timer is gone afterwards. |
| `Rejected { error, batch, op }` | A batch failed: which one, and at which op (see [The outcome of a batch](#the-outcome-of-a-batch)). |
| `Accepted { batch }` | The core has answered for every batch up to this one, which asked for it. |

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
view and answers with `AttachCell`. The cell belongs to the record: sorting
keeps it, and a new record, also one that is equal, has a new one. The view
is disposed with its `CellsReleased`, and at once if it comes after that.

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
`ALL` remains 65535 and includes only events that report something.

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
changes. Counts fit in 53 bits. Larger sizes and totals become unknown,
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
  and `subtitleLines`, which are `Int`). `spacing`, `rowSpacing` and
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
  Every kind takes one more name, `subject`, with a number that the binding
  chooses, an `Int` that is not negative (since `PROTOCOL_VERSION` 22, the
  current one; anything else is a `BadPropValue`): the node stays and stands
  for something else from now on (another account's rows, another record's
  date). A menu, a calendar or a colour panel the user has open on it was for
  what it stood for, and closes with nothing chosen; a date or a colour typed
  in a picker and not written yet is dropped. In a table's row a view with
  the focus stays while its record changes, but not under another `subject`:
  the core releases its cell and asks for that of the new record
  (`CellsReleased`, `CellsWanted`). `maybeSubject`, with a number of the same
  kind, is for a binding that cannot tell whether a list or table shows another
  record's rows: a menu closes and the events name the number as with
  `subject`, but the views in the rows stay as within one record, with the
  focus and what is being typed or composed. On any other kind the two are the
  same, and what is said of `subject` below goes for both.
  A binding that hands a node on sends it in the batch with the new props, unless it knows that both are of
  the same thing. The core takes it anywhere in the batch: nothing that a
  rebuild in front of it keeps for the control goes to the node. What it is
  sent with does matter: **a `subject` goes only in a batch that holds all that
  changes in what the node shows under it, and last in there.** The core stops
  at the op it refuses and goes on with the next batch, so with the rows in one
  batch and their `subject` in a later one, a refusal of the first would leave
  the old rows under the new number, and a choice in them would reach the new
  ones. Every one means something else, also with the number the node had; what
  that is for is below.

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
  the menus of rows, `Select` and the date, time and colour pickers. Five
  things follow:
  * The node and the keys may be right and the callback not: `SetCommands`
    and the rows can be in two batches, and one of them refused. So a binding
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
    names only the command: so the menu (`SetContextMenu`) goes in the batch
    of the `subject`, before it, also if it was sent already.
  * Where the app's code fails to give the menu, the commands or their
    `enabled` for the new rows, the binding still has those for the rows
    before. They are not for these: the npm package takes the menu off the
    node (`SetContextMenu` without entries) until it can be built.
  * If the core refuses a batch, the `subject` at its end does not arrive. One
    with a name is [made good](#the-outcome-of-a-batch) at once. What follows is
    for one without. The binding's number is ahead, and those events of the node
    are dropped until the next `subject` that arrives. A refused batch is a bug in the binding.
    From then on the core may show what the node was before, or a part of
    both, so an edit of what the binding believes is there is not enough: the
    next thing it sends for the node has to be all of it (`items`, not
    `rows`). It comes with a new `subject` unless the core has named the last
    one in an event: then the node is what it was. That one is a `subject` if
    any since the last one named was, as it may be lost, else a `maybeSubject`.
    A `subject` that was on its way at the refusal may have arrived without
    what was sent before it, another `subject` or edits of the rows. If the
    node has not named it yet, it proves nothing, and its events are dropped
    too.
  * The id of a view in a row says what to build, not for whom. Rows whose
    content is the same keep their views, so a binding gives the views of
    another record's rows new ids, also where the app's function is the same.
    Two plain arrays in one place may be of one record, as an app may copy its
    rows at each render: the npm package then sends `maybeSubject` and keeps
    the ids. A store, a signal or a key says which it is.
  * A binding that cannot tell whether a new value is another record or the
    next step of a drag sends no `subject`, and then the event is taken for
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
  `Sidebar`: after each batch the keys the list has selected are compared, as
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
`OpError::Font { family, reason }`, which ends its batch like any op error:
send each `RegisterFont` in a batch of its own. A binding resolves a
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
Version 26 (RX-1) adds the op `Batch`, the event `Accepted`, the error `BadBatch`,
and `batch` and `op` to `Rejected`.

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
* Handle `Rejected`: log it, as it is a bug in the binding, and make good what was
  lost ([The outcome of a batch](#the-outcome-of-a-batch)).
* From another thread, use only `UiHandle`; install a waker in the backend.
* Pin your encoder to `PROTOCOL_VERSION` if you speak the wire format.
* Prefer composite kinds to hand-styled primitives: they are themed, and
  generate their props, slots and events from the schema's `composites`.
