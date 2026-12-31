# Reactivity

Aluminium's core is a fine-grained reactive runtime in the SolidJS family:
**signals** hold state, **memos** derive values, **effects** run side effects,
and dependency tracking is automatic — reading a signal inside a reactive
closure subscribes that closure. The widget layer is built on exactly these
primitives: every dynamic label, enabled-state, and `Dyn` subtree is an effect
under the hood.

The one distinction to internalize early: a signal read inside a **dynamic
prop closure** patches a single native widget in place, while a read inside a
**`Dyn` builder** re-runs the whole builder and *reconciles* its subtree —
the reactive state inside it is rebuilt from scratch, and native widgets are
reused wherever the new structure still matches the old one. Where you read
decides which happens. This doc covers the primitives first, then that
distinction, then the rules that keep updates loop-free.

TypeScript apps use the same runtime through the `aluminium` module (typed by
`packages/aluminium-ts/index.d.ts`); spelling differences are noted inline.
See [TYPESCRIPT.md](TYPESCRIPT.md) for the TS runtime itself.

## Signals

`signal(value)` creates a reactive cell owned by the current scope and returns
a handle:

```rust
let count = signal(0);

count.get();                 // read; subscribes the current reactive closure
count.set(5);                // replace the value and notify subscribers
count.update(|c| *c += 1);   // mutate in place and notify
```

```ts
const count = signal(0);

count.get();                 // read; subscribes the current reactive closure
count.set(5);                // replace and notify
count.update(c => c + 1);    // TS update's closure returns the new value
```

Rust handles are `Copy` — no clone-dance before every `move` closure. (Their
`PartialEq` compares handle identity, not the stored values.)

The Rust `Signal<T>` has a few more tools:

```rust
count.with(|c| *c * 2);      // read by reference (subscribes) — for big values
count.get_untracked();       // read WITHOUT subscribing
count.with_untracked(|c| c.len());
count.try_get();             // Option<T>: None if the owning scope is gone (untracked)
count.try_with(|c| c.len()); // Result: tracked read, Err(SignalError) instead of a panic
count.try_set(v);            // Result: Err(Disposed) or Err(Borrowed) instead of a panic
count.try_update(|c| *c += 1);
count.set_untracked(v);      // write without notifying anyone (rare)
```

The `try_` forms never panic. `try_get` does not subscribe (it doubles as a
"still alive?" check anywhere); `try_with` subscribes like `with`. `Memo` has
`try_get` and `try_with` with the same meaning.

TypeScript signals expose only `get` / `set` / `update`, and their values must
be JSON-serializable (plain objects, arrays, strings, numbers, booleans) —
they cross the JS ↔ native boundary as JSON.

Note that `set` and `update` always notify, even when the new value equals the
old one. Signals have no equality cutoff — that job belongs to memos.

## Memos

A memo is a derived value with an **equality cutoff**: it recomputes when its
inputs change, but notifies its own dependents only when the result actually
differs from the previous one.

```rust
let remaining = memo(move || todos.with(|t| t.iter().filter(|t| !t.done).count()));
// remaining.get() inside an effect subscribes to the *result*
```

```ts
const remaining = computed(() => todos.get().filter(t => !t.done).length);
```

In Rust it's `memo(f) -> Memo<T>` and requires `T: PartialEq`; in TypeScript
it's `computed(f) => ReadonlySignal<T>`. Both compute immediately at creation
and are read-only — there is no `set`.

The cutoff is what makes memos the right tool in front of anything expensive.
`use_breakpoint()` is the canonical case: it's a memo over the window width,
so a `Dyn` that switches layouts on it rebuilds only when the size *class*
changes, never per resize pixel. The same trick applies to your own state —
see "Keeping rebuilds small" below.

## Effects

`effect(f)` runs `f` once immediately, tracking every signal it reads, and
re-runs it whenever one of them changes:

```rust
effect(move || {
    println!("count is now {}", count.get());
});
```

```ts
effect(() => {
  console.log(`count is now ${count.get()}`);
});
```

`effect` returns nothing — there is no dispose handle. An effect belongs to
the scope that was current when it was created and dies only when that scope
is disposed (see "Scopes and ownership"). In TypeScript, exceptions thrown by
an effect are printed to stderr and do not stop the app.

You will write far fewer bare effects than in most reactive frameworks: the
widget builders (`Text::dynamic`, `.enabled(...)`, `.bind(...)`, `Dyn`) create
the effects for you. Reach for `effect` directly for things outside the view
tree — logging, persistence, driving non-UI state.

## What subscribes, and what doesn't

Reads track only while a reactive closure is running:

| Context                                                | Reads subscribe? |
|--------------------------------------------------------|------------------|
| `effect` / `memo` (`computed`) closure                 | yes              |
| Dynamic prop closure (`Text::dynamic`, `.enabled`, …)  | yes              |
| `Dyn` builder body (incl. `show` / `list`)             | yes              |
| Event handler (`on_click`, `on_input`, …)              | no               |
| `untrack(...)` (Rust only)                             | no               |
| The window content builder                             | no — runs once   |

Two of those rows carry most of the mental model:

* **Event handlers never subscribe.** Reading a signal in `on_click` just
  reads it; the handler runs when the user acts, not when data changes. This
  is a feature — it's what makes the temperature converter below loop-free.
* **The window content builder is not reactive.** The closure you pass to
  `Window::new(title, content)` (or the root of `run(...)` in TS) executes
  once at startup. Reading a signal there does nothing reactive; top-level
  structural reactivity always goes through `Dyn` / `show` / `list`.

Dependency tracking is *dynamic*: each run of a closure re-collects its
dependencies from scratch. A branch not taken this run unsubscribes its
signals:

```rust
effect(move || {
    if detailed.get() {
        println!("{}", long_report.get());  // tracked only while detailed
    } else {
        println!("{}", summary.get());      // tracked only while summarized
    }
});
```

Rust code can opt out of tracking mid-closure with `untrack`:

```rust
effect(move || {
    let c = count.get();                     // tracked
    let label = untrack(|| prefix.get());    // read, but not a dependency
    println!("{label}{c}");
});
```

## Batching

Writes flush synchronously: when the outermost write completes, every
subscribed effect runs once, in creation order. `batch` groups several writes
into one flush, so subscribers see a single consistent update instead of one
per write:

```rust
batch(|| {
    celsius.set(format_temp(c));
    fahrenheit.set(format_temp(c_to_f(c)));
    invalid.set(None);
});
```

```ts
batch(() => {
  celsius.set(formatTemp(c));
  fahrenheit.set(formatTemp(cToF(c)));
  invalid.set(null);
});
```

An effect that depends on all three signals runs once, after the closure
returns — not three times. Batches nest; the flush happens when the outermost
one exits.

Event handlers are batched automatically: everything a `on_click` /
`on_input` / `on_toggle` handler writes flushes as one unit when the handler
returns. Explicit `batch` is for handlers that call helper functions doing
multiple writes (like the preset buttons above), or for effects writing
several signals.

One exception keeps program order: a handle that sends to its widget
directly (`WebViewHandle::post_message`, `LogHandle::append`) first runs the
effects queued by the writes before it. `url.set(next); web.post_message(m)`
sets the page's address before posting the message, as written; a write
after the call is still batched. In the builder of a scope
(`ThemeScope::new_with`, a component given a function) a command waits, as
[below](#the-order-of-a-rebuild).

## Scopes and ownership

Every signal and effect is owned by the **scope** that was current when it was
created. Disposing a scope runs its `on_cleanup` callbacks (children first,
while the subtree's signals are still readable), then removes its effects and
signals recursively.

You rarely manage scopes yourself — the widget runtime does. Each window's
content builds inside a scope; each `Dyn` builds its subtree inside a child
scope and disposes it on every rebuild. That is why `Dyn` rebuilds are
leak-free: signals and effects created inside the builder die with the old
subtree, automatically.

```rust
Dyn::new(move || {
    let draft = signal(String::new());          // owned by this Dyn's scope
    on_cleanup(move || {
        println!("subtree going away; draft was {:?}", draft.get());
    });
    // ... build the view ...
})
```

`on_cleanup` runs untracked, and after the subtree's effects are already dead
— so cleanup-time reads and writes are safe and cannot re-trigger anything
that's being torn down.

Consequences of disposal, in Rust:

* `get` / `with` / `set` / `update` on a signal whose scope was disposed
  **panic** ("signal read/written after its scope was disposed"). This bites
  when you stash a handle created *inside* a `Dyn` builder somewhere
  long-lived and the `Dyn` rebuilds. Keep long-lived state *outside* the
  builder.
* `try_get()` is the safe read — it returns `None` instead of panicking;
  `try_set` / `try_update` / `try_with` return `Err(SignalError::Disposed)`.
* `set_untracked` on a disposed signal is a silent no-op.

For advanced embedding, Rust exposes the scope machinery directly — `Scope`,
`create_scope`, `run_in_scope`, `dispose_scope`, `is_quiescent` — under the
`aluminium::reactive` module path (not the prelude). App code should not need
it. TypeScript has no scope or cleanup API; the same ownership rules apply
under the hood, so the "keep long-lived state outside `Dyn`" advice is
identical.

## Patch vs rebuild: the two granularities

Everything dynamic in a view is one of two things.

**1. Dynamic props — patch in place.** `Text::dynamic`, `Button::dynamic`,
and the closure props `.enabled(...)`, `.checked(...)`, `.value(...)`,
`.text(...)`, plus `.bind(...)`: each becomes one effect that patches one
prop of one native widget (a `SetProp` mutation over
[the backend contract](BACKEND_CONTRACT.md)). No teardown, widget identity
preserved, focus and caret intact.

```rust
Text::dynamic(move || format!("Count: {}", count.get()))
Button::new("Reset")
    .on_click(move || count.set(0))
    .enabled(move || count.get() != 0)
```

```ts
Text(() => `Count: ${count.get()}`)
Button('Reset')
  .onClick(() => count.set(0))
  .enabled(() => count.get() !== 0)
```

Note that these props take **closures, never plain values** — `.enabled(true)`
does not compile in Rust. Static text goes in the constructor
(`Text::new("…")`, `Button::new("…")`).

**2. `Dyn` views — rebuild and reconcile.** The builder re-runs when a
signal read *in its body* changes. The previous subtree's *reactive* state —
effects, signals, `on_cleanup`s created inside the builder — is disposed via
its scope and built anew, exactly as if the subtree had been unmounted. The
*native* side is cheaper: the runtime diffs the freshly built views against
the existing widget tree and reuses whatever still matches.

### What keeps its widget

**What the app did not change keeps its widget**, and with it the focus, the
caret, the undo history, a composition in progress and the scroll position.
Each view of a new build looks for the child it takes over among the old
children of the same parent:

1. **By key.** `View::key` in Rust, the `key` prop in TypeScript. What counts
   is the *path*: every key from the outermost scope around the view to the
   view's own, in order. A path matches an equal whole path and nothing else,
   wherever the child is now.
2. **By name**, without a key: a form row goes by its label and a section by
   its title, where as many of the old ones have it as of the new. A name
   counts among one kind: a section, a `Field` and a `NavigableRow` that are
   all called "Address" are three things, and none takes over another. The
   name is the one shown, also of a label that changed by itself.
3. **By order**, the rest: between the neighbours that did match, a view takes
   over a child of the same element kind (`Text` onto `Text`, `Row` onto
   `Row`, a nested `Dyn` onto a nested `Dyn`). Where not all can, those the
   user may have something in (a field, a scroll view, a box) go before
   texts, dividers and images.

What finds no child is mounted, by itself: the ones after it are not touched.
A child no view takes is unmounted.

So a banner that comes, a row that goes and a heading that becomes a button
leave the fields around them alone, with no key. What order cannot tell is
which of several alike left: of three text fields in a `Column`, two remain,
and they are taken for the first two. Give such children a key:

```rust
let field = |name: &str| View::from(TextInput::new().placeholder(name)).key(name);
```

About keys:

* A key belongs to its list of siblings: the children of one container, the
  rows of one section, the cells of one grid row. It is unique there; one in
  another list is another key, so a view never moves to another parent.
* Of two siblings with one path the first takes over the first and the second
  the second, and a debug build says so once.
* Keyed and unkeyed siblings mix: a view without a key never takes over the
  widget of one with a key.
* Keys of another type match nothing: a `list_keyed` whose keys were numbers
  and are now texts mounts all its rows new.
* What passes a view through (a `ThemeScope`, a `ControlSizeScope`) has a key
  of its own beside the view's, and neither replaces the other. A path of
  which any part changes, or that gains or loses a key, is another one, and
  mounts new. While the path is the same it does not matter which of them has
  the key, nor whether a scope is given its view or a function that builds
  it. A scope without a key adds nothing to the path. (In TypeScript a
  `ControlSizeScope` that comes or goes mounts its content again all the same:
  see "What is still mounted again".)
* The rows of a list go by the list's key and then by the keys of the view in
  the row, as one path. So rows of one list key are told apart by the keys in
  them, and by their order where the whole path is the same. (The rows of a
  `list_keyed_with` have signals of their own before they have a view: there
  the n-th row of a key is the n-th one before.)
* Each way to make a list has keys of its own kind: the rows of a
  `list_keyed` never match those of a `list_keyed_with`, nor the children of
  a stack with the same keys.
* On an only child, and on the view a `Dyn` builds, another key means another
  view. Give a page a key where one `Dyn` shows different pages, or the editor
  of a record the record's id: otherwise controls that are alike keep what the
  user typed, and the page its scroll position, from one to the next.
* The label wins in a form. Two rows whose labels swap are taken for two rows
  that changed places, and their fields go along. If only the labels changed,
  a key on each row settles it. A label with a count in it, or one in another
  language, goes by its order. The rows of a `Grid` have no name: they go by
  their key and then their order.

What is open over a view goes with it. The calendar or colour panel of a
picker stays open, with what the user has done in it, where the view that takes
over the widget edits the same signal (in TypeScript also where it is given a
plain value; give it another `key` where it is for something else). The menu of a row or of a
drawn select stays open while it reads the same, that of a row only in a list of
the same collection ([Menus](WIDGETS.md#menus)). To close one with the change,
give the view another key.

A view whose child was found is patched onto it, unless the old node has a
prop applied that the new build does not give and that has no default (a
conditional `.bold()` behind an `if`): reuse would freeze the stale value, so
the node is replaced. A tooltip, an accessibility prop, a control size, a
context menu or what Tab does in a text area that is not given any more is
reset. A plain TypeScript view
(`Text()`, `TextInput()`) resets the same, but for `ControlSize` and
`AccessibilityRequired`: a component around it may give it those as well, and
the protocol cannot say that the view has none of its own. Without one of
these it is replaced. A
patched node keeps its native widget and layout node; its style is re-set
only if changed, each prop goes through an equality cutoff (identical values
emit nothing), event handlers are rebound to the new closures, its dynamic
props get fresh effects, and its children reconcile recursively. Nested
`Dyn`s reuse their host and reconcile on their next run, so reuse cascades.

#### Late events: which record they are for

This is about TypeScript, where the app runs on a thread of its own and hears of
what the user did a little later. If it goes on to another record in between, the
event was made on the old one and finds the handlers of the new one.

**Give the view of one record that record's key**:
`ui.Page({ key: note.id }, …)` in the `Dyn` that shows it. The next record then has
views of its own, and a click, an edit or a drag of the one before finds nothing. The
rows of a list go by their keys already, and selects, pickers and the menus of rows
tell for themselves when they go on to something else.

The menu of such a view goes with it: an entry of its own that is chosen after that, or
whose `confirm` is answered then, does nothing. A command of the menu bar's in that menu
still runs, and acts on what is open now.

Without a key such an event changes the wrong record: a title that is typed for one
note is saved for the next. With one, this is still left to the app:

* What follows an `await` should name the record it began with, not read which one is
  selected by then.
* The new views are other widgets, so the focus does not go along. Where the user is to
  type on, give the new field a `createHandle()` made in the same builder and call its
  `focus()` there. A request made with the old field's handle goes with that field. The
  `showcase-notes.ts` example does this.

#### The order of a rebuild

A `Dyn` that runs again goes through these steps:

1. the `on_cleanup`s of its last build run;
2. its builder runs, and then the builders of all the scopes among the
   views it gave, since what they build has part in the matching;
3. the views are matched, and the widgets that no view takes are unmounted;
4. the views are patched or mounted, in order.

So in step 2 the widgets of before are still there, and nothing new is. What
the builder of a scope asks of a handle then (`focus`, `post_message`,
`append`, `scroll_to` and all others that act on a widget) is held, and done
at the scope's turn in step 4, when the views in front of it are mounted:

* The widget is looked up then, so the command reaches the new one. The
  commands go out in the order they were given, also from scopes in scopes.
* A `bool` that tells whether a command was sent is `true` for "taken". If
  there is no widget at the scope's turn, or the scope is never mounted, the
  command is dropped.
* What is read through a handle (`is_focused`, a position) is as it was
  before the rebuild. Read it in a handler or an effect instead.
* A builder that fails asks for nothing: a scope whose function throws (in
  TypeScript), or a build that panics, takes its commands with it.

The rows of every kind of list go through the same steps, so a row that stays
finds the new row in front of it mounted.

A command from anywhere else, an event handler or an effect that runs after
the mount, is sent at once.

#### What is still mounted again

Some things still mount their content again, or close:

* the panes of a `SplitView`, which are fixed for its native widget and go by
  position (one with another key is replaced, by itself);
* the cells with a view in a native `Table`, and the rows of a `List` that
  builds only the visible ones, whenever a `Dyn` around them builds the table
  or the list again: they belong to the native widget. Keep it outside, or
  give it signals to read. A composed table or list keeps them;
* `Page::scroll` when it changes: the scroll view is the native parent of all
  that is in it, and the protocol has no way to give a widget another parent;
* a text input that loses its accessible name: it is taken for another input;
* the open context menu of a plain widget, which closes when a `Dyn` builds the
  widget again: nothing tells whether it still acts on the same thing;
* in TypeScript, all that is in a `ControlSizeScope` where that scope comes or
  goes: it is a node there, and the protocol cannot move what is mounted into
  one or out of it. In Rust it adds no node, and its content stays;
* in both languages, the control of a `Field` or `LabeledContent` where a
  `ControlSizeScope` around that control comes or goes: a text field that is
  the row's control itself is laid out in another way than one in a scope.

For the last two, keep the scope in every layout and change only its size.
The editor in it keeps its text, caret and composition:

```rust
// Not `if compact { ControlSizeScope::new(..) } else { editor }`.
let size = if compact { ControlSize::Small } else { ControlSize::Regular };
ControlSizeScope::new(size, editor)
```

```ts
ui.ControlSizeScope({ controlSize: compact ? 'small' : 'regular' }, editor);
```

Two consequences worth internalizing:

* A `Dyn` re-fire that produces an identical structure costs **nothing**:
  no mutations reach the backend, no text is re-measured, no layout runs.
* Reuse preserves *widget* identity, not *state* identity. Signals created
  inside the builder still die on every rebuild — keep long-lived state
  outside (see "Scopes and ownership"). Native-local state (an input's
  caret, focus) survives only because the widget survives; among rows alike
  and without keys it goes by their *order*, not the row's data. If rows
  carry native-local state and the list reorders or filters, use
  `list_keyed`.

Which of the two granularities fires is decided purely by **where the read
happens**:

```rust
let count = signal(0);

// Patches: the read is inside Text::dynamic's closure. One label updates.
Dyn::new(move || {
    Text::dynamic(move || format!("{}", count.get())).into()
})

// Rebuilds: the read is in the Dyn builder's own body. The builder re-runs
// on every change — but reconciliation reuses the one Text widget and
// reduces the update to a single SetProp (or nothing, if the text is equal).
Dyn::new(move || {
    Text::new(format!("{}", count.get())).into()
})
```

While the builder runs, it is the tracking observer, so its body's reads
subscribe the rebuild effect. When a nested `Text::dynamic` closure runs, the
observer switches to that prop's effect, so its reads subscribe only the
patch. Same signal, different subscriber, different blast radius.

Use `Dyn` for *structural* change — different widgets, different counts of
widgets — and dynamic props for everything else.

### Keeping rebuilds small

A `Dyn` re-runs whenever any signal it read changes, even if the resulting
structure would be identical. Reconciliation makes the identical case cheap
(no mutations, no re-measure), but the builder itself still runs, its inner
reactive state is still recreated, and its cleanups still fire. Hoist a memo
above it so it only sees the value that actually decides the structure:

```rust
let parity = memo(move || count.get() % 2 == 0);
Dyn::new(move || {
    if parity.get() {
        even_view()
    } else {
        odd_view()
    }
})
```

```ts
const parity = computed(() => count.get() % 2 === 0);
Dyn(() => (parity.get() ? evenView() : oddView()));
```

Now the subtree rebuilds when parity flips, not on every increment. This is
exactly how `use_breakpoint()` avoids per-pixel rebuilds on resize.

## Conditionals and collections: `show` and `list`

Both are sugar over `Dyn`, with the same rebuild semantics.

```rust
show(move || invalid.get().is_some(), move || error_banner())

list(
    move || todos.get(),
    |i, todo| todo_row(i, todo),   // render(index, &item)
)
```

```ts
Show(() => invalid.get() !== null, () => errorBanner())

List(
  () => todos.get(),
  (todo, i) => todoRow(i, todo),   // TS render(item, index) — item first
)
```

* `show(cond, then)`: when `cond()` is false it renders an empty (virtual)
  `Column` placeholder. The subtree is **destroyed, not hidden** — signals
  created inside it are disposed on hide and recreated fresh on re-show,
  and because the placeholder is a different element kind, the native
  widgets are rebuilt on every flip too. If you need state to survive, own
  it outside the `show`.
* `list(items, render)`: one view per item, stacked in a `Column`. Its rows
  are **matched in order**: when `items()` changes, rows of one kind are
  patched onto the old ones under the reuse rule above. Filtering a
  list down to a subset therefore destroys only the rows past the new
  length and creates nothing; a keystroke that filters 300 visually
  identical rows emits a handful of `SetProp`s instead of 300 destroys and
  300 creates. Rows are *not* tracked by identity: inserting at the head
  shifts every row's content down by one patch. Note the argument-order
  difference: Rust `render` is `(usize, &T)`, TypeScript is
  `(item, index)`.
* `list_keyed(items, key, render)` (Rust only for now): like `list`, but
  each row is tracked by `key(item)` — a stable, per-item-unique value.
  Across re-runs a row whose key survives keeps its widgets (and their
  native-local state: input text, focus) through filters, insertions,
  removals, and reorders; a pure reorder emits only `SetFrame`s. Reordering
  is expressed entirely through layout — the protocol has no move/reorder
  mutation and doesn't need one, since frames determine visual order.
  That holds when an *outer* `Dyn` builds the list again, too, with other
  items at the same time. Duplicate keys pair up in order (surplus rows mount
  fresh) but defeat identity tracking.
* `list_keyed_with(items, key, |row: Memo<T>| view)` (Rust only for now):
  keyed like `list_keyed`, but each row gets its item as a `Memo<T>`, in
  the style of Solid's `<For>`. When an item's value changes and its key
  does not, only that row's memo updates, so only what reads it
  re-renders. Each row is its own `Dyn`: a row that reads the memo while it
  builds (`Text::new(row.get().name)`) is rebuilt alone, and a reactive
  prop (`Text::dynamic(move || row.get().name)`) just updates. That `Dyn`
  is layout-transparent: a row's size, percentages, margins and flex
  fields resolve against the list exactly as under `list_keyed`. Changing one
  field of one item in a 500-row list costs a single `SetProp` either way,
  where `list_keyed` re-renders all 500 rows to find it. Keys arriving,
  leaving or moving behave as in `list_keyed`: new keys always mount fresh
  rows, and `render` runs again for the rows that stay, so keep state that
  must survive that outside `render`. A removed row's memo lives until its
  views are torn down, so its cleanups, and the destructors of whatever its
  handlers captured, may still read it. Needs
  `T: Clone + PartialEq`.

`Dyn` itself takes no style methods except `container_style(Style)` and
`grow()` (which sets both `flex_grow = 1.0` and `align_self: Stretch` on the
hosting container).

## Avoiding update loops

Two facts combine into the loop rules:

1. `set` always notifies — signals have no equality cutoff.
2. The flush keeps running effects until nothing is pending. An effect that
   keeps writing a signal it depends on never settles; after 100,000 effect
   runs in one flush the runtime panics with *"reactive flush exceeded 100000
   effect runs — an effect is writing to a signal it depends on"*.

The **temperature converter** (7GUIs, `examples/temperature-rs` and
`examples/temperature.ts`) is the canonical case. The tempting design is two
effects that mirror each other:

```rust
// DON'T. Each write notifies the other effect unconditionally (no equality
// cutoff), so they ping-pong forever — even after the values stabilize.
effect(move || fahrenheit.set(c_to_f(celsius.get())));
effect(move || celsius.set(f_to_c(fahrenheit.get())));
```

The fix is to move the conversion out of effects and into **event handlers**,
which never subscribe:

```rust
TextInput::new()
    .bind(celsius)
    .on_input(move |text| {
        if let Some(v) = parse_temp(&text) {
            fahrenheit.set(format_temp(c_to_f(v)));   // write the OTHER field
        }
    })
```

```ts
TextInput()
  .bind(celsius)
  .onInput(text => {
    const v = parseTemp(text);
    if (v !== null) fahrenheit.set(formatTemp(cToF(v)));
  })
```

`on_input` fires only for user edits — a programmatic `set` on the bound
signal updates the input but never re-fires its handler. So editing Celsius
converts once, writes Fahrenheit, and stops. No update loop *by construction*,
not by a cutoff heuristic. (With `bind` plus a handler, the write-back to the
bound signal always runs first, then your handler, in one batch — in either
call order.)

A self-write that **converges** is legal — the effect re-runs once via the
queue and settles:

```rust
// Fine: after the clamp, the re-run reads 100.0, writes nothing, and stops.
effect(move || {
    if value.get() > 100.0 {
        value.set(100.0);
    }
});
```

Rules of thumb:

* Derive, don't mirror: if B is a function of A, make B a `memo`, not a
  second signal kept in sync by an effect.
* When two pieces of state genuinely edit each other (bidirectional forms),
  do the writing in event handlers, not effects.
* If an effect must write something it reads, make sure a re-run with the new
  value writes nothing (the clamp shape), or read it with `get_untracked`.

## Threading

The entire reactive graph is **thread-local**: signals, memos, effects, and
scopes live on the thread that created them — in an app, the main thread,
where every platform's UI toolkit lives anyway. All your closures (event
handlers, effects, `Dyn` builders, dynamic props) are invoked by the runtime
on the main thread, so there is never a lock to take or a race to fear.

The flip side: handles are `Copy`/`'static` for closure ergonomics, **not**
for crossing threads, and the compiler enforces it: `Signal<T>` and `Memo<T>`
are neither `Send` nor `Sync`, so moving one into `std::thread::spawn` does
not compile.

Work from other threads reaches the UI thread through a `UiHandle`, the one
`Send + Sync` type: get it with `ui_handle()` while building (or
`UiCore::handle()` in a backend), and post closures that run on the UI
thread, batched like an event handler:

```rust
let handle = ui_handle().unwrap();
std::thread::spawn(move || {
    let result = expensive_work();
    // Runs on the UI thread, where it may use any signal and builder API.
    let _ = handle.run_on_ui(move || println!("done: {result}"));
});
```

To write one signal from a worker, which is the common case, use a
`SignalSetter` (next section). For async work that stays on the UI thread,
`spawn_local(future)` polls a `!Send` future there, woken from any thread.
See [BINDINGS.md](BINDINGS.md) for the queue, the waker a backend installs,
and ops clients.

## Background data

Data from the outside world (an API you poll, a log you tail, a file
watcher) arrives on a worker thread, and the UI that shows it lives in
signals on the UI thread. The pattern is **worker → setter → UI**:

1. While building, make the signal and a `SignalSetter` for it:
   `signal.setter()` (or `ui_handle().unwrap().setter(&signal)`). Setters
   are made on the UI thread only; `UiHandle::setter` panics anywhere
   else, since a signal from another thread could never be written.
2. Move the setter into the worker. It is `Send + Sync + Clone` whenever
   `T: Send`; the signal itself stays behind (it cannot cross, and the
   compiler says so).
3. The worker calls `setter.set(value)` or `setter.update(|v| ...)`. Each
   call posts the write to the UI thread, where it runs batched like an
   event handler, and everything that reads the signal updates.

```rust
#[derive(Clone, PartialEq)]
struct Service { name: String, healthy: bool }

fn status_page() -> View {
    let services = signal(Vec::<Service>::new());
    let set_services = services.setter();
    std::thread::spawn(move || {
        // Stops when the window (and with it the signal) is gone.
        while set_services.is_alive() {
            set_services.set(fetch_services()); // blocking HTTP, say
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
    });
    list_keyed_with(
        move || services.get(),
        |s: &Service| s.name.clone(),
        |s: Memo<Service>| {
            Text::dynamic(move || s.with(|s| {
                format!("{} {}", if s.healthy { "●" } else { "○" }, s.name)
            }))
            .into()
        },
    )
}
```

A log stream appends instead of replacing, so it sends only the new lines:

```rust
let lines = signal(Vec::<String>::new());
let append = lines.setter();
std::thread::spawn(move || {
    for line in BufReader::new(child_stdout).lines().map_while(Result::ok) {
        append.update(move |all| all.push(line));
    }
});
```

The rules:

* **Order.** Writes from one thread apply in the order that thread made
  them. Writes from different threads interleave in the order they reached
  the queue.
* **When.** Writes apply the next time the core drains its queue: when the
  backend's waker fires, and also after every other event the core handles
  (a timer tick, input, a resize), once that event's handlers have
  finished. A burst is applied in chunks of 64 so the event loop keeps
  turning; the rest follows on the next turn.
* **Lifetime.** A setter does not keep its signal alive. Once the signal's
  scope is disposed (its window closed, an enclosing `Dyn` rebuilt), writes
  do nothing. `try_set` and `try_update` say why a write cannot happen:
  `SetterError::Disposed`, or `SetterError::Closed` once the app has quit.
  `is_alive()` is the cheap check for a worker loop.
* **Granularity.** Pair a list-valued signal with `list_keyed_with`: a poll
  that changes one row's fields updates that row's labels and nothing
  else, even when the worker sends the whole list each time.
* **Bursts.** Each write is one post. For a very chatty source (thousands
  of lines a second), batch on the worker (collect for 16 ms, then one
  `update` that appends the lot) rather than posting every line.

## Panics

A panic in app code (a handler, effect, builder, timer callback or cleanup)
is contained by default (`PanicPolicy::Quit`): the `UiCore` entry point that
called it catches the panic, tears the core down as at quit (every window's
cleanups run), ends the batch with `Quit`, and keeps the message for
`UiCore::take_panic`. A native event loop is never unwound through, which
on most platforms would abort. Panics in cleanups and destructors during
teardown are always contained, one window or task at a time, so none skips
another's.

The reactive runtime restores its own state as the panic leaves app code
(batch depth, the running observer and scope, the flush flag, the current
window and core). A cleanup that panics while a scope is disposed does not
skip the scope's other cleanups or leave the scope half-disposed: the rest
run, the scope and its signals go, and then the first panic continues. An
embedder or test harness that would rather catch the
panic itself opts in with `core.set_panic_policy(PanicPolicy::Unwind)`; the
panic then unwinds out of the entry point, and later writes update the UI as
usual. Effects that were queued behind an effect that panicked run when the
core is next entered (`handle_event` or `flush`), so a label waiting on the
same write is not left stale. `HeadlessUi` selects `Unwind`, so a test's
panic fails the test.

## Where to next

* [WIDGETS.md](WIDGETS.md) — the full reference for `bind`, closure props,
  and per-widget handlers.
* [LAYOUT_AND_STYLE.md](LAYOUT_AND_STYLE.md) — `use_breakpoint()` /
  `use_window_size()` and responsive `Dyn` patterns.
* [EXAMPLES.md](EXAMPLES.md) — `temperature`, `colors` (presets via `batch`),
  and `todo` (memos over a list) exercise everything above.
* [ARCHITECTURE.md](ARCHITECTURE.md) — how effects become `SetProp` mutations
  over the protocol.
