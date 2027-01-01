# TypeScript

TypeScript is a first-tier app language in Aluminium, not a binding
afterthought. `alu run app.ts` executes your file on an embedded QuickJS
engine and drives the exact same core as a Rust app: same node tree, same
flexbox layout, same [backend protocol](BACKEND_CONTRACT.md), same native
widgets. Signals, views and the reconciler are JavaScript; the UI they
build lives in the core (see [Architecture](#architecture-tree-ops)). The
same app, unchanged, also runs on [Node and Bun](#node-and-bun), where an app may also be
written [with React](REACT.md). This
document covers the TS runtime, the `alu` CLI and the Node and Bun hosts;
for signals
and dynamic views see [REACTIVITY.md](REACTIVITY.md), for layout and styling
see [LAYOUT_AND_STYLE.md](LAYOUT_AND_STYLE.md), and for the per-widget
reference see [WIDGETS.md](WIDGETS.md).

```ts
import { run, signal, ui } from '@able.online/aluminium';

run({ title: 'Counter', width: 320, height: 220 }, () => {
  const count = signal(0);
  return ui.Page({},
    ui.Text({ text: () => `Count: ${count.get()}`, role: 'largeTitle' }),
    ui.Button({ label: '+1', onInvoke: () => count.update((c) => c + 1) }),
  );
});
```

## Install

> **Not published yet.** These commands do not work before the first release.
> Until then use [this repository](#node-and-bun).

On Node 22.18 or later, or on Bun 1.3.4 or later:

```sh
npm install @able.online/aluminium @able.online/aluminium-node
npx --no-install alu-node run app.ts
```

```sh
bun add @able.online/aluminium @able.online/aluminium-bun
bunx --no-install alu-bun run app.ts
```

The name is `@able.online/aluminium`: `aluminium` on npm is a package of
somebody else. For React see [REACT.md](REACT.md#getting-started). `alu` has the
module built in and needs no package.

| System | Processors | The oldest it is for |
|---|---|---|
| macOS | arm64, x64 | macOS 14, or what your Node or Bun needs; tested on 15 and 26 |
| Linux with glibc | x64, arm64 | Ubuntu 24.04, Debian 13, Fedora 40: GTK 4.14, libadwaita 1.5, WebKitGTK 6.0 and glibc 2.35 |
| Windows | x64, arm64 | what your Node or Bun needs; on arm64 Bun 1.4 or later, as older ones cannot load a library there |

On Linux the system has to have those libraries: `apt install libgtk-4-1
libadwaita-1-0 libwebkitgtk-6.0-4` on Debian and Ubuntu, `dnf install gtk4
libadwaita webkitgtk6.0` on Fedora. There is no library for musl, as in Alpine. The library is an optional dependency of the host's
package: with `--omit=optional` it is missing, and the host says so.

## What `alu run app.ts` does

Three steps, all in-process and on the main thread:

1. **Type-strip with oxc.** Types are *erased, not checked*: interfaces,
   `type` aliases, generics, annotations, and `as` casts are removed; enums
   are lowered to runtime objects. There is no ES down-leveling — QuickJS
   executes modern JavaScript natively (optional chaining, async/await,
   classes with private fields, `Object.groupBy`, … all work). Type *checking*
   is your editor's job; see [Editor setup](#editor-setup).
2. **Execute on QuickJS.** The entry module is evaluated to completion, and
   pending microtasks are drained. Each top-level `run(...)` call declares a
   window.
3. **Drive the core.** When the app starts, each window's root runs and the
   `aluminium` module builds its view into nodes of the core's tree, sent
   as op batches; the core maps them onto the platform's native widgets
   (AppKit, GTK 4, Win32) — or the in-memory headless backend with
   `--headless`. User input comes back to JavaScript as event batches; your
   handlers run, signals change, effects re-run, and the resulting ops go
   back to the core.

Transpile errors are reported as `file:line:col: message` against your
original source (character columns). Runtime stack traces are mapped back
to the TypeScript too: every module is transpiled with a source map, and
each `at fn (file:line:col)` frame in a reported error (or in an `Error`
passed to `console`) names the original `.ts` line and column, even though
erased types shift the generated code. Plain `.js` modules run verbatim, so
their frames are already exact. Reading `error.stack` yourself gives the
unmapped generated positions.

The CLI:

```sh
alu run app.ts                 # run on native widgets
alu run app.ts --headless      # build + validate the UI, exit; no window
alu build app.ts               # type-strip to JavaScript, print to stdout
alu build app.ts -o out.js     # ... or write to a file (debugging aid)
```

Exit codes: `0` success, `1` script error (details on stderr, prefixed
`alu: `), `2` usage error. `alu run` also accepts `.js` files, which are
executed as-is.

`alu run` **fails loudly**: besides errors that stop the script from loading
(a transpile error, a throwing module body, no `run` call), it exits `1` if
the app reported *any* uncaught error while it ran — a throwing root or
`Dyn` builder, an unknown view kind, a failing handler, effect, prop closure
or timer callback, or an unhandled promise rejection. The app itself keeps
going after such an error (see [the execution environment](#the-execution-environment)),
so a native run still exits normally when you close it, just with status 1.
Under `--headless` the whole run is startup, so any startup error fails it:

```text
$ alu run broken.ts --headless
aluminium: error while building the UI root: root builder failed
    at <anonymous> (/path/to/broken.ts:12:11)
alu: script error: the app reported an uncaught error (see above)
$ echo $?
1
```

Embedders get the same information from `aluminium_js::load_app`, which
returns the app (`ScriptApp::app`: run it with `run()`, `run_with(backend)`
or drive it with `headless()`) together with an `ErrorLog` to check after
it runs.

On Windows a program's main thread has 1 MiB of stack, no more than a script
may use: link an embedding program with more (`alu.exe` has 8 MiB, see
`crates/alu/build.rs`), or endless recursion in a script ends the process
instead of being reported.

## The `aluminium` module

The one import every app uses: `@able.online/aluminium`. Install and import it
by that name only: `aluminium` on npm is a package of somebody else. The hosts
also read `aluminium` as this module, as a convenience for existing sources
and for `alu`, so an app under one name may use a library that imports the
other.

Under `alu` the module is **embedded in the binary** — there is no npm package
to install and nothing resolves from disk at runtime. Its complete typed surface lives in
[`packages/aluminium-ts/index.d.ts`](../packages/aluminium-ts/index.d.ts);
that file is the reference. A summary:

**Reactivity** — see [REACTIVITY.md](REACTIVITY.md) for the model:

```ts
function signal<T>(initial: T, options?): Signal<T>;  // .get() .peek() .set(v) .update(f)
function computed<T>(f: (prev?: T) => T, options?): ReadonlySignal<T>; // lazy, cached, cutoff
function effect(f: () => void | Cleanup): () => void; // runs now + on change; returns a disposer
function batch<T>(f: () => T): T;                     // group writes; one flush
function untrack<T>(f: () => T): T;                   // read without subscribing
function onCleanup(f: Cleanup): void;                 // when the owner is disposed or re-runs
function createScope(): Scope;                        // .run(f) .dispose()
```

Signals are the JavaScript reactive runtime's (`reactive.js`): values are
stored as-is, nothing is serialized, and no read crosses into native code.
Consequences worth knowing:

* A signal holding an object returns **that same object** on every read;
  `Map`s, `Date`s, class instances and functions survive unchanged.
* Equality is `Object.is` (pass `{ equals }` to change it), so mutating a
  held object and setting it again notifies nobody — replace objects
  instead of mutating them, as in any signal library.
* `signal.update(f)` takes a function that **returns the new value**
  (`count.update(c => c + 1)`), unlike Rust's in-place mutation.
* The graph is glitch-free: a diamond of computed values updates each node
  once, and no effect sees a half-updated graph.

**Components** — `ui.<Name>(props, ...children)`: the design system's
controls, forms, pages and panes. Start here; the next section is about
them.

**Widgets** — the layer below: the bare native widgets and stacks, for
what no component covers. See [WIDGETS.md](WIDGETS.md) for each widget's
behavior:

```ts
Column(...children)   Row(...children)      Scroll(content)
Text(s | () => s)     Button(s | () => s)
TextInput()           TextArea()            Checkbox(label)
Switch()              Slider(min, max)      NumberInput(min, max)
ProgressBar()         Select(items | () => items)
RadioGroup(items | () => items)             Image(src | () => src)
Divider()             Spacer()              FixedSpacer(size)
Surface(...children)  SecureInput()         Shape(outline)
Dyn(builder)          Show(cond, view)      List(items, render, key?)
```

Every factory returns a chainable builder typed for that widget — layout
(`padding`, `margin`, `width`, `grow`, `alignSelf`, …), stack layout for
`Column`/`Row` (`gap`, `align`, `justify`), text styling (`fontSize` on the
widgets that have text, plus `bold`, `color`, `wrap`, `textAlign` on
`Text`), widget props (`placeholder`, `checked`, `value`, `text`, `fit`,
`range`, `step`, `indeterminate`, `selected`, `enabled`, `items`, `src`,
`symbol`, `tint`, `role`, `buttonStyle`, `controlSize`, `keyEquivalent`,
`fontFamily`, `figures`, `lineLimit`, `truncation`, `selectable`, …), the visual layer
on `Surface` (`background`, `borderColor`, `borderWidth`, `cornerRadius`,
`cornerRadii`, `material`, `shadow`, and `clickable`, `hoverable`,
`focusable`, `onClick`, `onHover`, `onKeyDown`), `opacity` and
`pointerEvents` on a `Surface` and a `Shape`, what every drawn view has
(`tooltip`, `cursor`, `accessibilityLabel`/`Help`/`Role`/`Hidden`,
`testId`, `contextMenu`), `hidden` on every view, and handlers
(`onClick`, `onInput`, `onSubmit`, `onToggle`, `onChange`, `onSelect`, and
`onFocus` on what takes the keyboard) all chain and return `this`. `Column`, `Row` and `Dyn` are
layout only, as in the Rust API: the platform draws nothing for them, so
they take layout methods and `hidden` but no handlers or visual props (the
runtime throws); wrap one in a `Surface` to make it clickable or styled. Colours are `'#rrggbb'`, `'#rrggbbaa'` or a semantic
platform colour, `{ system: 'accent' }`. `prop(name, payload)` sets any
prop of the core by its wire name (`wire.d.ts`), for one that has no method
yet. The method types are hand-written in `index.d.ts`; the wire types
(`Op`, `Prop`, `AppEvent`, …) are generated from the core into `wire.d.ts`.
A parity test fails the build when the core gains a node kind, prop or node
event that the package does not cover, and checks behaviour, not names: each
builder must create its node kind, each prop method must send its prop and
each handler must listen for its event, in the ops the package really sends. Each builder type (`TextBuilder`, `ButtonBuilder`,
`TextInputBuilder`, …) has exactly the methods its widget honours, so
`Button('x').placeholder('y')` or `Spacer().padding(4)` is a compile error
rather than a silently ignored call. `Spacer()` and `FixedSpacer(n)` have no
methods at all. Bare strings anywhere a child is expected become `Text`.

`Scroll` and `TextArea` take `scrollBars`: `'auto'`, `'overlay'` or
`'classic'`. Only Windows can draw both of the last two. On macOS and GNOME
the user's system setting decides, and the bars are the same whichever you
give. A line in the log there, "unhandled Prop `ScrollBars` ignored", says
that and is no fault.

Two rules that trip up newcomers:

* **Dynamic props are closures, not values**: `Text(() => …)`,
  `.enabled(() => count.get() !== 0)`, `.checked(() => t.done)`,
  `.value(() => s.get())`, `.selected(() => i.get())`,
  `.indeterminate(() => busy.get())`. Passing a plain value where the types
  ask for a closure is a type error in TS. (Most other props take either a
  value or a closure.)
* **Two-way binding** is `.bind(sig)` — `TextInput.bind(Signal<string>)`,
  `TextArea.bind(Signal<string>)`, `Checkbox.bind(Signal<boolean>)`,
  `Switch.bind(Signal<boolean>)`, `Slider.bind(Signal<number>)`,
  `NumberInput.bind(Signal<number>)`, `Select.bind(Signal<number>)` and
  `RadioGroup.bind(Signal<number>)` (the selected index); any other widget
  throws a `TypeError`. It composes with `onInput`/`onToggle`/`onChange`/
  `onSelect` in either call order: the signal is written first, then your
  handler runs and sees the new value.
* **Tab in a `TextArea`** moves the focus. `.tabKey('insertsTab')` makes it
  type a tab, and Ctrl-Tab leaves ([WIDGETS.md](WIDGETS.md#textarea)).

**Window hooks** — call while building UI (inside the `run` root or a `Dyn`
builder), keep the result, and `get()` a signal inside any reactive closure:

```ts
function useWindowSize(): ReadonlySignal<{ width: number; height: number }>;
function useBreakpoint(): ReadonlySignal<'compact' | 'medium' | 'expanded'>;
function useAppearance(): ReadonlySignal<'light' | 'dark'>;
function useWindow(): WindowHandle; // .setTitle(t) .setAppearance(a) .focus() .isOpen
```

Breakpoints: compact < 600 pt ≤ medium < 1000 pt ≤ expanded, with a change
cutoff — dependents re-run on breakpoint changes, not every resize pixel.

**App entry:**

```ts
run({ title, width?, height?, minWidth?, minHeight?,
      theme?, autosave?, placement?, activation?, controls?, style?, subtitle?,
      titlebarTransparent?, movableByBackground?, appearance?, background?,
      onCloseRequested? }, root);
```

`title` is required; sizes are content-area logical points, defaulting to
480 × 360 with a 200 × 150 minimum (identical to Rust's `Window` defaults).
`appearance` forces `'light'` or `'dark'` (default `'system'`);
`background` is `'default'`, `'glass'` or `{ solid: colour }`;
`theme` is the window's [theme](#themes); `autosave` names the place and
size to save and open at next time (each window its own name; a platform
that does not place windows ignores it); `activation` is whether opening
the window brings the app forward (`'auto'`: at launch, yes);
`onCloseRequested` may return `false` to keep the window open. The
defaults come from the core's exported schema, so they cannot drift from
Rust's. `root` runs **once**, when the app starts, inside the window's
reactive scope — state
created there lives for the window's life, and reactivity afterwards comes
from closures and `Dyn`, not from re-running `root`. `run` must be called at
module top level; calling it later (from a handler or effect) throws. Each
top-level `run(...)` call declares one window, so several calls open several
windows. A script that never calls `run` is an error (`alu run` exits 1;
`alu build` does not catch it).

**Fonts:** `registerFont(family, source, { figures? })` bundles a font
file (a path, relative to the entry module, or its bytes) under a family
name, at any time; `fontFamily('Typable Sans')` then draws text in it, and
`figures('tabular')` gives digits one advance. A family never registered
is the system font. See [FONTS.md](FONTS.md) and `examples/fonts.ts`.

## Components: `ui`

`ui` has the design-system components of the Rust API, drawn by the same
code: the platform's look by default, or [a theme](#themes). Its functions
and types ([`ui.js`](../packages/aluminium-ts/ui.js),
[`ui.d.ts`](../packages/aluminium-ts/ui.d.ts)) are generated from the
core's schema, so their names, defaults and documentation are the core's.

```ts
import { run, signal, ui } from '@able.online/aluminium';

run({ title: 'Profile', autosave: 'profile' }, () => {
  const name = signal('');
  const wantsNews = signal(true);
  const missing = () => (name.get() === '' ? 'Enter a name.' : '');
  return ui.Page({},
    ui.Form({},
      ui.Field({ label: 'Name', error: missing, required: true },
        ui.TextInput({ text: name, placeholder: 'Ada Lovelace' })),
      ui.Field({ label: 'Newsletter' }, ui.Switch({ on: wantsNews })),
    ),
    ui.HStack({ justify: 'end' },
      ui.Button({ label: 'Save', buttonStyle: 'prominent', enabled: () => missing() === '', onInvoke: () => console.log(name.peek()) })),
  );
});
```

| Kind | Components |
|---|---|
| Controls | `Button`, `TextInput`, `SecureInput`, `SearchField`, `Checkbox`, `Switch`, `Select`, `RadioGroup`, `Segmented`, `Slider`, `NumberInput`, `ProgressBar`, `DatePicker`, `TimePicker`, `DateTimePicker`, `ColorPicker` |
| Layout | `Page`, `VStack`, `HStack`, `Grid`, `Inset`, `Divider`, `Surface`, `ControlSizeScope`, `ThemeScope` |
| Content | `Text`, `Icon`, `Form`, `Section`, `Field`, `LabeledContent`, `NavigableRow`, `Group`, `EmptyState`, `Banner`, `ProgressView`, `List`, `Table` |
| Panes and views | `NavigationSplit`, `Sidebar`, `Tabs`, `SplitView`, `Pane`, `StatusBar`, `WebView`, `LogView`, `CellGrid` |

**Props.** One object, first; `{}` when there is nothing to say. Any prop
takes a value, a signal, or a closure to follow. A prop documented as
*two-way* (`text`, `on`, `checked`, `value`, `selected`, …) given a signal
also writes the user's change back to it, before its handler (`onInput`,
`onChange`, …) runs; given a closure or a value, it only shows it. Unknown
props throw, and are type errors. What the types require (`Field`'s
`label`) has no sensible default.

**Every component** also takes the outer layout (`width`, `height`, their
`min` and `max`, `grow`, `margin`, `alignSelf`), `hidden`, `tooltip`,
`testId` and the `a11y…` props where the component has a view for them;
its props type lists exactly those. A `ControlSizeScope` takes no layout:
give it to the content, or to a stack around it. One that comes or goes
mounts its content again, and an editor in it starts anew: keep the scope and
change its `controlSize` (`REACTIVITY.md`, "What is still mounted again").
In a form with its labels above the controls, a text field you give no
`width` is as wide as the form.

**The font, the pointer, the space.** The components that show text take
`fontSize`, `fontFamily` (`'system'`, `'mono'`, `'monoDigits'` or a family the
app registered, as `{ named: 'Mono' }` when a built-in one has its name) and
`figures` (`'monoDigits'` has tabular ones whatever `figures` says); a `ui.Text` also `lineHeight`, a multiple. Each
wins over the theme, the role and the control's size, whatever the order, and
the others stay the theme's: a size alone keeps the theme's family and weight.
Without the prop the theme's is back. `cursor` is the pointer over a control.
The space inside a stack or a grid is its `padding`: a length for every edge,
`[horizontal, vertical]`, or `{ left, top, right, bottom }`.

```ts
import { run, signal, ui } from '@able.online/aluminium';

run({ title: 'Snippet' }, () => {
  const code = signal('let x = 1');
  return ui.VStack({ padding: ['windowMargin', 12] },
    ui.TextInput({ text: code, borderless: true, fontFamily: 'mono', onFocus: (on) => console.log(on) }),
    ui.Button({ label: 'Save', shortcut: 'primary+s', onInvoke: () => console.log(code.peek()) }));
});
```

`shortcut` is written as for a [command](#commands-menus-and-dialogs), and
presses the button while its window is active; a text that names no key is an
error. `borderless` takes the frame
and the background off a `ui.TextInput` or `ui.SecureInput`.

**The keyboard and the menu.** `ui.Button`, `ui.Checkbox`, `ui.Switch`,
`ui.Slider`, `ui.NumberInput`, `ui.Select`, `ui.RadioGroup`, `ui.TextInput`,
`ui.SecureInput`, `ui.SearchField` and `ui.Surface` have `onFocus(on)`. The
other components the user can tab to do not have it: `ui.Segmented`, the date,
time and colour pickers, the lists, the tables and `ui.CellGrid`, whose
`onInput` tells of the focus. What
does not have an editing menu of the platform's own takes a `contextMenu`:
`ui.Text`, `ui.Button`, the toggles, the choices, `ui.Slider`,
`ui.ProgressBar`, `ui.Divider`, `ui.Surface`, the lists and the grid.

**Slots.** The main slot is the children after the props. Any other slot is
a prop holding a view: `ui.Banner({ …, action: ui.Button(…) })`. `null`,
`undefined` and `false` children are left out, and a string is a `ui.Text`.

**Children that change.** Give the children as one closure, and each a
`key`:

```ts
import { run, signal, ui } from '@able.online/aluminium';

run({ title: 'Names' }, () => {
  const names = signal(['Ada', 'Grace']);
  return ui.Page({},
    ui.VStack({}, () => names.get().map((name) =>
      ui.TextInput({ key: name, text: name, a11yLabel: name }))),
    ui.Button({ label: 'Turn round', onInvoke: () => names.update((n) => [...n].reverse()) }),
  );
});
```

A child whose key survives keeps its native widget, with its focus, typed
text and a composition in progress, wherever it moves; one whose key goes is
removed, and its signals and handlers with it. The children of a `Dyn`'s view
are matched in the same way, and the rows of a form, the cells of a grid and
the rows of a `List`: see [What keeps its widget](REACTIVITY.md#what-keeps-its-widget).

Without keys, a row of a form goes by its `label` and a section by its
`title`, and everything else by its order and kind. So one that comes or goes
leaves the others alone, but of several of one kind in a row (three text
fields) only a key tells which one left. Three things to know:

* A `key` belongs to its list of siblings. It is unique there, may be on some
  of them only, and never matches a key in another list. Of two children with
  one key the first is the first and the second the second, and the console
  says so once.
* In a form the label wins: where two rows swap their labels, their fields
  swap places too. Give the rows a `key` if the fields are to stay and only
  the labels to change.
* On an only child, another `key` makes another view. Use it where one `Dyn`
  shows different pages or records: `ui.Page({ key: page.get() }, …)`.
  Always give the view of one record that record's key. Without it, a title
  typed just before the app goes on to the next note is saved in that one: see
  [Late events](REACTIVITY.md#late-events-which-record-they-are-for).

**Handles** act on a component from outside its props:
`handle: createHandle()` for any, with `focus()`; `ui.LogView.handle()`
adds `append` and `clear`, and `ui.WebView.handle()` adds `postMessage`
and `reload`.

**Web downloads.** A `ui.WebView` on macOS asks where to save by default.
An `onDownload(request)` handler returns `'ask'`, `'refuse'` or
`{ path, overwrite?: boolean }`, directly or as a promise. Check
`request.trusted` before saving automatically. Any frame can ask.
`request.onChange(f)` reports progress and the end, and `request.cancel()`
stops the transfer. Configure panel frequency, limits and wording with
`downloadLimits` and `downloadStrings`. Check `webDownloads` for support.
`onDownloadsMissed({ reason, count, url, origin, trusted })` hears of downloads
that never started, above the limit or dropped by the web engine; without it
they are a line on stderr.
See [web downloads](BACKEND_CONTRACT.md#web-downloads).

**A surface that can be pressed** is a `ui.Surface` with `onInvoke`. It is
a button if it has that handler when it is first shown, and stays what it
was then; `enabled` turns pressing off and on. Assistive technology names
the button from its visible text, or from `a11yLabel` where that is given.

### Lists and tables

```ts
import { RowStore, run, signal, ui } from '@able.online/aluminium';

interface Song { id: number; title: string; artist: string }

run({ title: 'Songs' }, () => {
  const songs = new RowStore<Song>([
    { id: 1, title: 'So What', artist: 'Miles Davis' },
    { id: 2, title: 'Naima', artist: 'John Coltrane' },
  ]);
  const selected = signal<number | null>(null);
  return ui.List({
    items: songs,
    key: (song) => song.id,
    row: (song) => ({ title: song.title, subtitle: song.artist }),
    buildRows: 'visible', // a long list builds only the rows on screen
    selection: selected,
    label: 'Songs',
    grow: 1,
  });
});
```

`items` is an array, a signal or closure of one, or a `RowStore`. `key`
names a row: the selection holds keys, and a row that keeps its key keeps
its place in the selection when it moves. A key made from the index names
the place and not the row: use one of the item's own. Over a `RowStore` a
`key` that does take the index says so by a plain second parameter:
JavaScript does not count one with a default (`(_, index = 0) => index`),
so it never gets the index, and the console reports two rows with one key.
`onSelect` gets the
key or `null`, and with `multiSelection` or `selectionMode: 'multiple'` the
keys. A selection the user made just before the app took one of its rows away
does nothing: neither the signal nor `onSelect` hears of it, and what the app
has selected stays. If the app changes the rows or the selection of that list again
before the UI has answered, it may hear instead what the UI has left selected.

A pane that shows the selected row takes the row's key as its own:
`Dyn(() => ui.Page({ key: selected.get() ?? 'none' }, …))`. What the user did in it
[before the selection changed](REACTIVITY.md#late-events-which-record-they-are-for)
is then never taken for the next row's.

**Change a row by replacing its object.** `row` and `cell` are called again
only for an object that is new, or when a signal they read changes. A
`RowStore` also knows which rows an edit touched (`update`, `splice`,
`moveRow`, …), so an edit costs what it changed and not what the store
holds; an array is compared as a whole, by key and by object. One changed
row of three text cells is one op: 89 bytes in the compact wire encoding and
248 as the JSON that the package sends.

**A store may change while it is shown**, by a `cell` closure for example:
the rows are shown as they were, and the change follows, once, in every view
of the store. In `store.update(index, f)`, a row that `f` moves is replaced
where it is then, and one that `f` removes stays gone.

**`buildRows`** is which rows exist as widgets: `'all'`, the default of a
list, or `'visible'`, the default of a table. A list that builds more than
500 rows says so once in the console, unless `buildRows` is set or
`NODE_ENV` is `production`. The text of every row is sent either way, so
selecting and type-to-select reach the rows that are not built.

```ts
import { run, signal, ui } from '@able.online/aluminium';
import type { TableSort } from '@able.online/aluminium';

interface Machine { name: string; cpu: number; running: boolean }

run({ title: 'Machines', width: 640 }, () => {
  const machines = signal<Machine[]>([
    { name: 'build-1', cpu: 82, running: true },
    { name: 'build-2', cpu: 7, running: false },
  ]);
  const chosen = signal<string[]>([]);
  const sort = signal<TableSort | null>({ column: 'name', direction: 'ascending' });
  const remove = (names: string[]) =>
    machines.update((all) => all.filter((m) => !names.includes(m.name)));
  return ui.Table({
    items: machines,
    key: (m) => m.name,
    label: 'Machines',
    multiSelection: chosen,
    sort,
    columns: [
      { id: 'name', title: 'Name', cell: (m) => m.name, sortBy: (a, b) => (a.name < b.name ? -1 : 1) },
      { id: 'cpu', title: 'CPU', cell: (m) => ({ number: `${m.cpu}%` }), sortBy: (a, b) => a.cpu - b.cpu },
      { id: 'on', title: 'Running', width: 'fit', cell: (m) => ({ view: () => ui.Switch({ on: m.running, a11yLabel: m.name }) }) },
    ],
    contextMenu: [{ title: 'Remove', role: 'destructive', onInvoke: remove }],
    empty: ui.EmptyState({ title: 'No machines' }),
    grow: 1,
  });
});
```

A column needs a `cell`: text, a number (which trails, in tabular digits),
or a record of either with an icon, a second text or a `view`. A column with
`sortBy` is sorted by the table, in JavaScript; one that is only `sortable`
reports `onSort`, and the app orders its items. `layout` is a signal of the
columns' order and widths, to save. A handle (`ui.Table.handle()`) scrolls
to a key.

**Views in rows** (a cell's `view`, a list row's `accessory`) are built when
the row comes on screen and disposed when it leaves. The core asks the app's
JavaScript for each, so a view can appear a moment after its row's text;
in Rust it comes with it. Replacing a row's object builds its views again:
where one holds state that must survive (a focused editor), let it read a
signal and leave the object as it is. An editor that has the focus stays in
a table until the focus leaves it, also if its row's object is replaced, but
not when the table shows another collection: it goes with what was typed in it
and not reported. Every view is built again then, also by a function that is
the same one, as it may have read what belongs to the other collection.
What makes it certain that a collection is another one, or the same, is a
`RowStore`, a signal or a key (below). Of two plain arrays without a key nobody
knows, as `[...records]` in a render is a new one each time: there an open menu
closes and a late choice runs nothing, but the views stay, with what the user
is typing in them, and those of rows with the same key and function too.

The handlers of a row menu get the keys of the rows it was opened for: the
selection when the row is in it, and otherwise that row. The menu stays open
while the rows change around those, and closes when one of them goes or is
disabled. A choice made just before that runs nothing, and neither does one
made just before the list shows another collection: the user may choose while
the app is busy, and what they chose was for the rows they saw. That goes for
a command of the window that is in the menu by its id, too. From the menu bar,
a toolbar or a shortcut the same command always runs.

What runs is the handler that the menu had when it opened, also if it was
replaced since for the same collection. One that was made while the list
showed another collection runs only if it is still what the command has, as a
handler does that serves every collection, with the title and confirmation
that it had. A handler that is a method runs on the object that the menu has
now. If the function that gives `contextMenu` throws, the menu stays as it
was; once the list shows another collection it has none, until the function
gives one. In a menu of rows a command also runs nothing where it is disabled
by the time the app hears of the choice, also if its handler was replaced
since, or where the window's `commands` or its own `enabled` threw for the
collection shown now.

The keys 42 and '42' are two rows: where one takes the other's place, the menu
closes, and a choice made for the first runs nothing.

Row keys tell rows apart only within one collection, so the menu closes when
the list shows another one. What counts is what `items` gives now: a closure
or signal that gives another `RowStore` shows other rows, and one that is new
at each render and gives the same store shows the same. Without a store, the
same signal, closure or array is the same collection, and another array may
be. So the list cannot tell an edit from a switch where a closure or signal
gives another array (`() => people[account.get()]`), or where one store is
emptied and filled with other rows. **Such a list needs a key for each
source**: put it in a scope that has one
(`ui.ControlSizeScope({ key: accountId }, list)`); `ui.Sidebar` takes the
`key` itself.

**A row that throws** (`row`, `cell`, `disabled` or `rowTestId`) is reported,
and stays as it was shown last. In another collection there is no last one:
the row is blank until it can be shown. If `items`, `key` or `sortBy` throws,
the rows stay as they are, and all of them go if they are another
collection's. A closure that throws and gave a `RowStore` before counts as
another, as nobody knows which store it would have given. The same goes for the
`items` and the `footer` of `ui.Sidebar`, each by itself.

A picker or `ui.Select` that is open closes, and what is half typed is dropped,
where its value is another `signal`, `computed` or `memo`. A value the user
settled just before that, while the app was busy, is dropped too: neither the
new signal nor `onChange` hears of it. Make a `computed` once
for each record: one made in the render is another at each.

### Cell grids

`ui.CellGrid` is the screen of a terminal: cells of text, a history above
them, a cursor, selection and copying. The app writes frames through a
handle, and gets what the user typed as `onInput`.

```ts
import { capabilities, cellStyle, run, ui } from '@able.online/aluminium';

const grid = ui.CellGrid.handle();
const prompt = cellStyle({ foreground: 'green', bold: true });
let typed = '';

/** Write the program's whole screen. */
const redraw = () =>
  grid.update((frame) => {
    frame.clearAll().put(0, 0, '$ ', prompt).put(0, 2, typed);
    frame.cursor({ row: 0, column: 2 + typed.length });
  });

run({ title: 'Terminal' }, () =>
  capabilities.cellGrid
    ? ui.CellGrid({
        label: 'Terminal',
        handle: grid,
        grow: 1,
        onResize: redraw,
        onClear: redraw,
        onInput: (input) => {
          if (input.type === 'text') typed += input.text;
          redraw();
        },
      })
    : ui.EmptyState({ title: 'No terminal on this platform' }),
);
```

* **A grid takes keys if it has `onInput` when it is first shown**, and
  stays what it was then; `mode: 'interactive'` makes it take them for a
  handler that comes later, and `'readOnly'` never.
* **Write the screen again in `onResize`.** It says how many cells fit: once
  when the grid has its place, and at each change.
* **Write the screen again in `onClear`.** The user chose Clear, and the
  grid is empty. What was written or asked for before that, and is not drawn
  yet, is dropped, so a program that writes only what changed must send a
  whole frame. What `onClear` writes or asks for is drawn. A `resize` or a
  `title` that waits is not drawing but the app's own state, and stays, as
  in Rust: a frame that `onClear` writes is cut off at the new size.
* `update` writes now; while the UI still draws the last frame, what is
  written goes with the next one. A program that prints faster than the
  screen shows keeps its own screen and uses `requestFrame`, which calls it
  when the UI is ready, for the last request only. A callback that asks
  again is called for the next frame, at the display's pace, also when it
  wrote nothing. A callback never runs in the flush it was asked for in,
  whichever grid's callback asked.
* `cellWidth(text)` is how many cells the grid gives one grapheme (`'é'`,
  `'❤️'`, a flag), by the grid's own rule. Lay out with it, and the columns
  agree. A number is a code point.
* `contextMenu` replaces the standard menu; `false` shows none.
* What is written before the grid is on screen waits for it. Whether the
  platform has a grid at all is `capabilities.cellGrid`.

### Pickers, pointers and shapes

`ui.DatePicker`, `ui.TimePicker` and `ui.DateTimePicker` take and report
text: `'2026-12-24'`, `'18:30'`, `'2026-12-24T18:30'`. A date that does not
exist, or has a time zone, is an error that names the prop. `ui.ColorPicker`
reports the hex code, and whether the change is final: a drag reports each
step before the user lets go.

A picker given a plain value (`value: colour.get()`) keeps an open panel and
what is half typed when its component renders again, as each step of a drag may
render it. Another value drops what was half typed, and the same one does not.
So one that can show another record needs a `key` for each
(`ui.ColorPicker({ key: record.id, value: record.colour })`), or a signal of the
record's own. Without either, what the user settled for one record while the app
was busy goes to `onChange` of the next.

```ts
import { run, Shape, signal, Surface, Text, ui } from '@able.online/aluminium';

run({ title: 'Pick' }, () => {
  const day = signal<string | null>('2026-12-24');
  const colour = signal('#3366CC');
  const at = signal('');
  return ui.Page({},
    ui.DatePicker({ value: day, optional: true, min: '2026-01-01', a11yLabel: 'Day' }),
    ui.ColorPicker({
      value: colour,
      a11yLabel: 'Colour',
      onChange: (hex, final) => { if (final) console.log(`chose ${hex}`); },
    }),
    Shape({ viewBox: [8, 8], d: 'M 0 0 L 8 8' }).stroke({ color: '#336699', width: 1 }),
    Surface(Text(() => at.get()))
      .width(200)
      .height(80)
      .pointerEvents({ press: true, drag: true })
      .onPointer((e) => at.set(`${e.phase} ${Math.round(e.x)}, ${Math.round(e.y)}`)),
  );
});
```

A view that is dragged like a slider gives assistive technology its value
and takes its changes with `accessibilityRange` and `onAdjust`.

### Commands, menus and dialogs

```ts
import { invokeCommand, run, saveFileDialog, showDialog, showToast, signal, TextArea, ui } from '@able.online/aluminium';

const text = signal('');
const query = signal('');
const wide = signal(false);

const save = async () => {
  const path = await saveFileDialog({ defaultFilename: 'note.txt' });
  if (path !== null) showToast('Saved');
};
const rename = () => {
  const name = signal('Note');
  showDialog({
    title: 'Rename',
    content: () => ui.TextInput({ text: name, a11yLabel: 'Name' }),
    actions: [{ title: 'Cancel', role: 'cancel' }, { title: 'Rename', role: 'default' }],
  });
};

run({
  title: 'Note',
  commands: {
    standard: true,
    groups: [
      { group: 'file', items: [
        { id: 'save', title: 'Save', icon: 'save', shortcut: 'primary+s', enabled: () => text.get() !== '', onInvoke: save },
        { id: 'rename', title: 'Rename…', onInvoke: rename },
      ] },
      { group: 'view', items: [
        { id: 'wide', title: 'Wide', checked: wide, onInvoke: () => wide.update((w) => !w) },
      ] },
    ],
  },
  toolbar: [{ command: 'save' }, { flexibleSpace: true }, { search: query, prompt: 'Find' }],
}, () =>
  ui.Page({},
    TextArea().bind(text).accessibilityLabel('Text'),
    ui.Surface({ contextMenu: ['save', { separator: true }, { title: 'Clear', onInvoke: () => text.set('') }] },
      'Note'),
    ui.Button({ label: 'Save', onInvoke: () => invokeCommand('save') })));
```

* A **command** is written once, in the menu bar, and named by its `id`
  elsewhere: in the toolbar, in a context menu, or by `invokeCommand`. Its
  `title`, `enabled`, `checked` and `icon` may follow signals. `confirm`
  asks first, wherever it was chosen.
* `standard` adds the platform's Edit and Window menus and Quit.
* **What the user types in a toolbar, or chooses in it, goes to the item that
  was shown.** An item stays the same while it has the same `id` and writes
  the same signal, and shows the same prompt or options or has the same
  handler. Input for an item that has been replaced meanwhile is dropped.
  A field of which only `onSearch` or `onChoose` is another one is the same
  field, and its latest handler runs: an inline closure is a new one at each
  render, and the user keeps what they typed. An app that means another
  field gives it another `id`.
  Two fields without signals that look alike are told apart by `id`.
* **A menu that is open is a snapshot.** Choosing an item runs the handler
  it was shown with, even if the app has replaced or disabled it since. A
  handler that is a method runs on the object it was shown with, also if the
  app gives another one while the user answers its confirmation. (In a menu of
  rows one that is disabled by then runs nothing. Where the core
  builds the rows of a list again, the open menu goes on with the newest
  handlers, or closes if its entries are others by then; and a choice for rows
  that are gone, disabled or of another collection by then runs nothing,
  whether it is the menu's own or a command of the window's.) The
  package lets go of old handlers when no menu can call them any more.
* A handler cannot refuse what caused it, as the UI thread does not wait for
  it. What the UI thread must know before it acts is a prop: `enabled`,
  `confirm`.
* `showDialog` builds `content` in a scope of its own, disposed when the
  dialog goes; `closed` resolves once, to the action's index or `null`. A
  dialog, file dialog or toast belongs to a window by the same rule as an
  alert, below.

### Announcements

A screen reader reads what has the focus. What changes elsewhere, such as a
finished task or the number of results, it reads when the app says so:

```ts
import { announce, run, signal, Surface, Text, ui } from '@able.online/aluminium';

const status = signal('');

run({ title: 'Export' }, () =>
  ui.Page({},
    ui.Button({
      label: 'Export',
      onInvoke: () => {
        status.set('Exported 12 notes');
        announce('Exported 12 notes');
      },
    }),
    Surface(Text(() => status.get())).accessibilityRole('status')));
```

* `announce(message)` moves no focus, and an empty message does nothing.
* It waits its turn. `announce(message, { priority: 'assertive' })` goes
  before what waits; keep it for what the user has to hear now.
* The role `status` tells what the view is. When its text changes, Aluminium
  sends no event that asks for it to be read, so the message above is asked
  for once. What is spoken is up to the screen reader. A toast announces
  itself.
* It returns `false` when nothing is sent: for an empty message or a closed
  window, before the app runs (at the top of a module on its initial load)
  and after it has ended, and on a platform without
  `capabilities.announcements`. `true` does not say that a screen reader is
  running.
* In dev mode, a hot reload sends the calls at the top of a module once, when
  the reload commits; going back to the earlier version sends that version's
  again.

### What the platform can do

`capabilities` says it by name, and is right from the first render on:
`capabilities.cellGrid`, `capabilities.toolbars`. Everything works without
asking wherever Aluminium has a fallback of its own; ask where the app
wants to show something else. A few (`statusItems`) are only known once the
app has started, so read them in a closure, which follows the change.

### Themes

`run({ theme })` themes a window and `ThemeScope({ theme }, view)` (also
`ui.ThemeScope`) one part of it. A theme is `'system'` (the platform's own
look, the default), a preset (`'macos'`, `'fluent'`, `'adwaita'`,
`'aluminium'`) or a design kit; [THEMING.md](THEMING.md) says what a kit
derives from its few choices.

```ts
import { designKit, run, signal, ui } from '@able.online/aluminium';
import type { Theme } from '@able.online/aluminium';

const calm = designKit({ accent: '#0F766E', radius: 10 });
const theme = signal<Theme>(calm);

run({ title: 'Themed', theme }, () =>
  ui.Page({},
    ui.Button({ label: 'Rounder', onInvoke: () => theme.set(designKit({ accent: '#0F766E', radius: 18 })) })));
```

Changing from one kit to another recolours and resizes the widgets there
are; none is created. To and from `'system'`, controls change between the
platform's and the drawn ones. Colour and length props take the theme's
tokens by name (`color: 'secondaryLabel'`, `gap: 'group'`), or
`['group', 2]` for a multiple.

### Alerts

```ts
import { run, showAlert, signal, ui } from '@able.online/aluminium';

run({ title: 'List' }, () => {
  const items = signal(['One', 'Two']);
  const clear = async () => {
    const answer = await showAlert({
      title: 'Delete the list?',
      message: 'This cannot be undone.',
      style: 'warning',
      buttons: [{ title: 'Delete', role: 'destructive' }, { title: 'Cancel', role: 'cancel' }],
    });
    if (answer === 0) items.set([]);
  };
  return ui.Page({},
    ui.Text({ text: () => items.get().join(', ') }),
    ui.Button({ label: 'Delete all…', onInvoke: clear }),
  );
});
```

The promise resolves once: to the index of the button chosen, or to `null`
when the alert went away without one (Escape when no button has the
`cancel` role, its window closed, the app quit). It blocks its window until
it is answered, unless `behavior` says otherwise: `'blockApp'` blocks every
window, `'nonBlocking'` none.

The alert belongs to the window whose handler is running. After an `await`
or in a timer no handler is: it belongs to the app's window if exactly one
is open, and with several open it is the app's own, tied to no window. Pass
`window` to choose one, or `window: null` for the app's own on purpose:

```ts
import { run, showAlert, ui, useWindow } from '@able.online/aluminium';

run({ title: 'Export' }, () => {
  const window = useWindow();
  const save = async () => {
    await new Promise<void>((done) => setTimeout(done, 500));
    await showAlert({ title: 'Exported', window });
  };
  return ui.Page({}, ui.Button({ label: 'Export', onInvoke: save }));
});
```

## The execution environment

Under `alu run`: QuickJS with the full ES standard library, plus `console`
and timers — and nothing else. There is **no Node, no DOM, no networking
and no filesystem**. (On [Node and Bun](#node-and-bun) the app gets that
runtime's environment; an app meant for all three keeps to this one.)

| | Globals |
|---|---|
| Present | `console`, `setTimeout`, `setInterval`, `clearTimeout`, `clearInterval`, `queueMicrotask`, `performance`, `atob`, `btoa`, and the ES built-ins: `JSON`, `Math`, `Date`, `Promise`, `Symbol`, `Proxy`, `Reflect`, `Map`, `Set`, `WeakRef`, `BigInt`, `RegExp`, `ArrayBuffer`, typed arrays, … |
| Absent | `fetch`, `URL`, `TextEncoder`, `structuredClone`, `crypto`, `Intl`, `localStorage`, `process`, `require`, `window`, `document`, `alert` |

Their types live in
[`packages/aluminium-ts/globals.d.ts`](../packages/aluminium-ts/globals.d.ts),
separate from `index.d.ts` so they never clash with DOM or Node typings; see
[Editor setup](#editor-setup).

**`console`** formats its arguments like Node: a leading string may use
`%s %d %i %f %j %o %O %c %%`, other values are inspected (`[ 1, 'two' ]`,
`{ a: { b: [Object] } }`, `Map(1) { 1 => 2 }`), and an `Error` prints with
its source-mapped stack. `log`, `info`, `debug`, `dir`, `table`, `count` and
the `time*` family write to stdout; `warn`, `error`, `trace` and failed
`assert`s write to stderr. `group`/`groupEnd` indent. Console output never
affects the exit status.

**Timers** run on the core's main-loop timers — the same ones Rust's
`interval` uses, so on native backends they tick between UI events and on
the headless test driver they follow its deterministic clock. Each callback
runs in its own reactive batch. Semantics follow the web platform with
these specifics:

* Delays below 1 ms (including `0`, negative and `NaN`) become 1 ms; delays
  above 2³¹−1 ms are clamped to that (the Win32 timer limit).
* Extra arguments are passed to the callback:
  `setTimeout(f, 10, a, b)` calls `f(a, b)`. A string callback is a
  `TypeError`; there is no `eval` form.
* Timers created while the module evaluates (top-level code) start when the
  app starts running. A top-level `await` on a timer therefore never
  settles. Await in an `async` event handler instead — the `run` root and
  `Dyn` builders must return their view synchronously, so they cannot be
  `async`:

  ```ts
  import { signal, Column, Text, Button, run } from '@able.online/aluminium';

  const status = signal('idle');

  run({ title: 'Save' }, () =>
    Column(
      Text(() => status.get()),
      Button('Save').onClick(async () => {
        status.set('saving…');
        await new Promise<void>((resolve) => setTimeout(resolve, 500));
        status.set('saved');
      }),
    ),
  );
  ```
* A timer's lifetime follows `setTimeout`/`clearTimeout`, not reactive
  scopes: one created inside a `Dyn` builder keeps running across rebuilds
  until it fires (one-shot) or is cleared. Closing a window does not touch
  timers; when the app ends — the last window closes, or the backend
  returns with windows still open — every outstanding timer is stopped and
  its callback (with whatever it captured) is released.
* `alu run --headless` builds the UI and exits, so timers never fire there.

`async`/`await` and promises work; microtasks queued during an event handler
run before control returns to the event loop. Uncaught errors go to stderr
with an `aluminium:` prefix and are counted toward `alu run`'s exit status
(see [the CLI](#what-alu-run-appts-does)), but the app keeps running: a
broken root or `Dyn` builder renders an empty `Column`, a failing prop
closure leaves the prop as it was (the widget's default if it never had a
value), a failing handler, effect or timer callback just stops at the
throw, and errors thrown inside `async` handlers
surface through the unhandled-rejection channel
(`aluminium: uncaught error in promise (async handler?): …`).

`globalThis[Symbol.for('aluminium.host')]` (the host the module sends op
batches to) and `globalThis[Symbol.for('aluminium.timers')]` are plumbing
between the module and the QuickJS host — not public API.

## Module resolution

Three kinds of specifier resolve; everything else fails with `only
'@able.online/aluminium', 'react' and '@able.online/aluminium-react' and
relative './…' or '../…' imports are supported`:

* `'@able.online/aluminium'` — the embedded built-in module, with its short name
  `'aluminium'`. `'react'`, its JSX runtimes and `'@able.online/aluminium-react'` are
  built in as well ([REACT.md](REACT.md#with-alu-without-node-or-bun)). There are no
  other bare specifiers.
  (Its own relative imports, `./ui.js`, `./reactive.js` and `./schema.js`,
  resolve to embedded modules too.)
* `./x`, `../x` — resolved against the **importing module's** directory.
* Absolute paths.

Extension handling: the path is tried as written; only when it has *no
extension at all* are `.ts`, `.js`, `.tsx` and `.jsx` appended, in this order. So `import './math'` and
`import './math.ts'` both work, but `./math.txt` will not try `.ts`, and for
`./math.js` beside a `math.ts` the error names the file that is there. There is
no `node_modules`, no `package.json`, and no `index.*` directory resolution.
Imported `.ts`/`.tsx`/`.mts`/`.cts` files are type-stripped on load, and the JSX of
`.tsx` and `.jsx` is compiled; `.js` files load raw.

**JSX is React's.** `.tsx` and `.jsx` files are compiled with React's automatic
runtime, so an element in them is one for [`@able.online/aluminium-react`](REACT.md).
The signals API has builder calls only.

## Editor setup

The runtime never reads `tsconfig.json` — it exists purely for your editor
and `tsc --noEmit`. The examples' config
([`examples/tsconfig.json`](../examples/tsconfig.json)) is the template, and
CI type-checks every example with it:

```jsonc
{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "strict": true,
    "noEmit": true,
    "lib": ["ES2022"],
    "types": [],
    "paths": {
      "@able.online/aluminium": ["../packages/aluminium-ts/index.d.ts"]
    }
  },
  "include": ["*.ts", "../packages/aluminium-ts/globals.d.ts"]
}
```

The load-bearing entries:

* `paths` maps the `@able.online/aluminium` import to the type definitions in
  `packages/aluminium-ts/index.d.ts` (adjust the relative path for your
  project's location).
* `types: []` — no Node globals, matching the actual runtime.
* `lib: ["ES2022"]` — no DOM lib, matching the actual runtime. ES2022 is a
  safe ceiling for what QuickJS executes.
* `include` adds `globals.d.ts`, which declares `console` and the timer
  functions the runtime provides. Leave it out if your project also uses
  the DOM lib or `@types/node`, which declare the same names.

With this in place your editor type-checks against the real API, and DOM or
Node APIs that `alu run` does not have are flagged before you ever run.

### Type-checking in this repository

[`packages/aluminium-ts/package.json`](../packages/aluminium-ts/package.json)
pins the TypeScript compiler and runs the checks:

```sh
cd packages/aluminium-ts
npm ci                  # once
npm run typecheck       # tsc on examples/, test/types.test.ts and the doc programs
npm test                # JS reactive runtime unit tests on Node
npm run test:bun        # ... and on Bun
```

`test/types.test.ts` is a type-level test suite: it compiles every builder
with the methods its widget honours, and each `// @ts-expect-error` line
there (`Button('x').placeholder('y')`, `TextInput().bind(numberSignal)`, …)
must fail to compile, so a declaration that loosens fails the check.
`test/doc-snippets.mjs` compiles every ` ```ts ` block in this document and
the package README that starts with an `import`, so complete examples here
must stay valid programs; keep signature listings and fragments
import-free.

## Headless mode

```sh
alu run app.ts --headless
ALUMINIUM_HEADLESS=1 alu run app.ts   # same effect, via the environment
```

`--headless` builds the UI against the in-memory headless backend — the same
one the core's test suite uses — validates the full backend protocol, and
exits without showing a window. It is the documented CI smoke test: it runs
on any platform, display or not. The `ALUMINIUM_HEADLESS` environment
variable (any value) forces the same backend for both `alu run` and Rust
examples.

## Dev mode

```sh
alu dev app.ts          # on QuickJS
alu-node dev app.ts     # on Node.js
alu-bun dev app.ts      # on Bun
```

runs the app and watches the files it is made of. Save one, and the open
windows show it, with their size, the keyboard focus, scroll positions, typed
text, selections and the state in signals. A version that does not start
changes nothing: the one before runs on, and the error is printed with its
place and the lines around it. The title says ` — dev`, and ` — error` while
there is one to look at.

**An import means what it means without dev mode.** What `run` takes on a host,
`dev` takes there, and no more. So on Node an import names the whole file
(`./row.ts`), in `alu` the ending may be left out, and Bun also finds
`./row.js` for a `row.ts`, and `./row/index.ts` for `./row`. The one form that
all three and `tsc` take is the whole name.

What is run again is all of the app's own code: every module under the
entry file's directory (`--root` for another one). The window's nodes are then
patched with what the new code draws, as a `Dyn` does.

| Option | Default | |
|---|---|---|
| `--root <dir>` | the entry's directory | the files that are reloaded |
| `--pin <glob>` | none | modules that are loaded once ("What is kept", below); repeat it for more |
| `--strict` | off | go back at once from a version that reports an error while it draws; without it, that version stays |
| `--poll <ms>`, `--debounce <ms>` | 100, 30 | how often to look, and how long nothing may change before a save counts, so that "save all" is one change |
| `--load-timeout <ms>` | 5000 | how long a version may take to load |
| `--turn-timeout <ms>` | 10000 | `alu dev` only: how long one event may keep the code busy; 0 for no limit |
| `--json` | off | one JSON object for each event, on stdout |
| `--headless` | off | run without a window |
| `--bench <n>` | | reload `n` times, print how long each part took, and quit |

Three things end the process and start it again with the same arguments: a
change to a pinned module; a version that runs only in part, or that `--strict`
was to go back from when the one before did not come back whole; and, on Node and
Bun, a reload whose code is in an endless loop, which nothing else can end.
QuickJS ends the loop itself and goes on. A first version that does not start in
time is given up on every host; `dev` then waits for the next save.

### What is kept

- **A signal keeps its value while the lines that lead to it are unchanged**:
  the one with `signal(…)`, the one that calls the function which that is in,
  and so on. Edit `signal(0)` to `signal(10)`, and it starts at 10; edit the
  line that calls `field('Ada')`, and the signals `field` makes for it start
  anew. Lines may move. This is for signals made at the top level of a module or in a window's root; those made later (in
  a `Dyn`, a handler) go, as they do at every rebuild. The value has to be
  plain data (primitives, arrays, plain objects, `Date`, `Map`, `Set`; up to
  10,000 values) and of the shape the new code starts with; if it is not, the
  signal starts anew and the result says so.
- **Signals that nothing tells apart start anew**, all of them: those made in
  a loop or a `map`, or by two equal lines. The result calls them `ambiguous`.
  Give each a key, and they keep their values:

  ```ts
  const drafts = people.map(({ id }) => signal('', { reload: { key: `draft/${id}` } }));
  ```

  A key is a name of the whole app; two signals with one key are ambiguous too.
  When a new version turns out to make several where the one before made one,
  it is loaded once more, so that none of them ever has the value of another:
  its modules run twice for that change.
  `{ key, version: 2, migrate: (old, oldVersion) => … }` makes the new value from
  that of another version, `reload: 'reset'` always starts anew, and
  `devMode({ state: 'reset' })` does that for every signal that says nothing.
- **Widgets** stay by their place in the tree, or by their `key`. One that was
  put before them makes those after it anew.
- **Windows** are told apart by `run({ key })`, or else by the order of the
  `run` calls. An open window follows its title, appearance, theme, commands
  and toolbar, not its size and place: those are the user's.
- **Timers, pending alerts, open dialogs, and callbacks** of the old code end.
  A promise of a pending alert or file dialog gives `null`.
- **A React app** keeps the state of its components, and its open `<Dialog>`s:
  see [REACT.md](REACT.md#dev-mode).
- **Code of a version that was replaced, or never started, does nothing to the
  windows.** After an `await` it may go on, but its titles, dialogs, commands,
  focus moves and grid updates are left out, and one line on the console says
  so. What a version asks for while it starts (an alert, a title) is done once it
  is live, and so is stopping a timer that is not its own. Signals and row stores
  are data: they are not held back.
- **A handle belongs to the version that got it** (`useWindow()`,
  `createHandle()`, `ui.<Kind>.handle()`): get it anew in each version, or make
  it in `keep`.
- **What a pinned module or an npm package asks for by itself** is done after a
  reload too. What it calls for the app belongs to the version that gave it the
  function: `() => showToast('New')` and `showToast.bind(null, 'New')` do
  nothing once that version is over. Only the bare function
  (`c.onMessage = showToast`) tells nobody whose it is, and goes on until it is
  taken away: give and take it in `bind`, below.
- **What a version writes by itself into something that outlives it is not taken
  back**, not even if the version then fails to start: a field of a kept object,
  a signal, a row store or a variable of a pinned module. Write it in `bind`.

What has to live longer than the code goes into `keep`:

```ts
import { type CellFrame, type CellInput, keep, run, ui } from '@able.online/aluminium';

/** Of './terminal/session', which is pinned: --pin 'terminal/**'. */
declare class Session {
  onOutput: ((draw: (frame: CellFrame) => void) => void) | null;
  write(input: CellInput): void;
  kill(): void;
}

const grid = keep('term:1:grid', () => ui.CellGrid.handle());
const session = keep('term:1', () => new Session(), {
  dispose: (s) => s.kill(),
  // Connect it to this version's code. What this returns is how this
  // version lets go.
  bind: (s) => {
    s.onOutput = (draw) => grid.update(draw);
    return () => {
      s.onOutput = null;
    };
  },
});

run({ title: 'Terminal' }, () => ui.CellGrid({ handle: grid, onInput: (input) => session.write(input) }));
```

- `create` runs once for each key; every later version gets the same object.
  Its own code is not replaced, so it belongs in a pinned module.
- `bind` runs when a version goes live, last of all, and what it returned
  runs before the next version binds. A version that fails to start never
  binds, so the one that runs keeps its handlers. If a field that
  holds a function changes on a kept object while a version loads, dev mode says
  so once; other writes it does not see.
- `dispose` runs when a version no longer asks for the key.
- `onReload(cleanup)` runs `cleanup` before the next version goes live, for
  what is not kept: a listener on something of the runtime's own.

In an app that is not in dev mode `keep` makes the value and binds it when the
app starts, and `onReload` does nothing.

### Driving it from a program

Watching is one client of the app's **dev session**; there is nothing in
`alu dev` that a program could not do. On Node and Bun:

```js
import { run } from '@able.online/aluminium-node'; // or '@able.online/aluminium-bun'
import { devMode } from '@able.online/aluminium-node/dev';
import { Worker } from 'node:worker_threads';

const dev = devMode({ pinned: ['src/terminal/**'] });
// `run` keeps this thread for the native event loop: drive it from another.
new Worker(new URL('./driver.js', import.meta.url), { workerData: dev.handle });
process.exitCode = await run('app.ts', { dev });
```

```js
// driver.js
import { devClient } from '@able.online/aluminium-node/dev';
import { workerData } from 'node:worker_threads';

const client = devClient(workerData);
client.on('error', (e) => console.error(e.at, e.message));
const { digest } = await client.status(); // once `state` is 'running'
const result = await client.apply({ id: 'c1', base: digest, files: { 'app.ts': text, 'old.ts': null } });
if (result.outcome === 'failed') show(result.errors);
await client.revert('lastGood'); // or 'previous', 'original', a version's number
```

- **`apply`** takes files as text, all of them or none. `base` is the digest
  of the version they were made from: if another one runs by now, the answer is
  `staleBase` and nothing changed. The engine reads no file of a version but
  to load it the first time, and writes none.
- A **result** is `applied` (with `runtimeErrors`, what was `kept` and
  `lost`, and the times in `ms`), `failed` (with `errors`; nothing changed) or
  `needsRestart`. `strict` gives `failed` with `revertedAfterErrors` once the
  version before runs again, or `needsRestart` with `restoreFailed` and both
  errors when it did not start, or reported an error as it drew. What the version before throws as it is cleaned
  up, or a kept value as it is disposed of, is in `errors` of a change that is
  `applied`. An **error** has its `kind`, `message` and place `at` in the
  original source.
- **Paths** are relative to the root, and each file has one: links are followed,
  and letters are in the case that the disk has. A link that leads out of the root
  is loaded once, as a pinned module is.
- A client has **rights**: `read` and `replace` (`devMode({ rights })` for the
  most any client gets, `client({ rights })` for one).
- Until the app runs, `apply` is refused with the code `notRunning`.
- A client hears `restart` when the app has to start again. Doing that is up to
  the program.
- `open(entry, { dev })` does the same on the headless backend, for tests.

In Rust it is `aluminium_capi::dev` with `aluminium_js::load_app_dev`; for
other languages see [BINDINGS.md](BINDINGS.md#dev-mode).

**It is off unless the app's own process turns it on**, by one of these calls or
commands. No environment variable, argument of `run` or file does. It is also a
Cargo feature, `dev`, on by default.

### Shipping without dev mode

A build without the feature `dev` has none of the code. That makes `alu` 1.3 MB
smaller (0.3 MB of it is React's development build), and the C library 0.5 MB (release builds on macOS). Nothing runs faster:
dev mode costs nothing where it is not turned on. React is a feature of its own,
`react`, also on by default: without `dev` it is 0.2 MB of `alu`, and an app that does
not import it pays nothing. `--features react` keeps it in the build below.

```sh
cargo build --release -p alu --no-default-features              # or aluminium-capi, aluminium-node
```

```toml
aluminium-js = { version = "0.1", default-features = false }    # in a program of your own
```

`--no-default-features` switches off every default feature of the package it
names. For `alu`, `aluminium-js`, `aluminium-capi` and `aluminium-node` that is
`dev` and nothing else, so these commands drop only dev mode: `alu dev`, `load_app_dev`,
the `alu_dev_*` functions and `devMode()` of the Node or Bun package that loads
the library. Cargo has no way to switch off one feature by name; should one of these
packages get a second default feature, name that one again with `--features`.

Always name the package with `-p`. `libadwaita` and `webkit`, which `aluminium`
and `aluminium-gtk` have on by default for Linux, stay on in the commands above. With
`--workspace --no-default-features` those would go too, and with them the GNOME
look and web views.

### Limits

- TypeScript whose types cannot be erased (`enum`, parameter properties) runs
  on QuickJS only, as ever.
- On Bun a program that calls `devMode()` itself has to be started with
  `BUN_JSC_useTailCalls=0` in its environment, as `alu-bun dev` starts yours.
  Without it Bun leaves a function that ends in a call out of the stack, and dev
  mode knows less exactly whose code asks for something: after a reload it may
  leave out what a pinned module asks for, or do what replaced code does. It says
  so once on the console and in `status`, as `notes`. No app needs this outside
  dev mode.
- On Bun a computed `import(expression)` loads from the disk, and not from the
  change set, and `require()` is left alone. The name of an import has to be written
  without escapes.
- The code of old versions stays in memory until the app ends, as no engine can
  unload a module: about 0.6 MB for each save of a file of 1,400 lines.
- After an endless loop QuickJS names the last call before the loop, or one in
  it, not always the line of the loop.
- A window whose root is of another kind than before (a `ui.Page` that
  became a `ui.NavigationSplit`) is closed and opened anew, with the same state.

## Node and Bun

The same app file runs on Node.js and Bun, through the same
`@able.online/aluminium` package and the same core:

```sh
node packages/aluminium-node/bin/alu-node.js run app.ts [--headless]
bun  packages/aluminium-bun/bin/alu-bun.js  run app.ts [--headless]
```

or from code, `import { run } from '@able.online/aluminium-node'` (or
`'@able.online/aluminium-bun'`) and `process.exitCode = await run('app.ts')`. Exit
codes are those of `alu run`. Node strips the types itself (Node 22.18 or
later; CI runs the current LTS); Bun runs TypeScript natively (1.3.4 or
later, and 1.4 or later with WinUI; an older one is refused, with what it needs). Under these hosts the app has the runtime's whole standard library
(`fetch`, `fs`, npm packages), unlike under `alu run`.

On Windows, `{ windows: { winui: true } }` or `--winui` asks for Microsoft's
WinUI controls, a preview for which your app ships Microsoft's runtime:
[WinUI's runtime beside your app](WINUI.md#turn-it-on).

| Host | Engine | Reaches the core through |
|---|---|---|
| `alu run` | QuickJS, embedded | `aluminium-js`, in-process |
| `@able.online/aluminium-node` | Node | `aluminium-node`, a Node-API addon (napi-rs) |
| `@able.online/aluminium-bun` | Bun | `aluminium-capi`'s C ABI over `bun:ffi` |

### The worker model

A native UI needs the main thread (AppKit insists), and a busy app must not
freeze its windows. So on Node and Bun:

* The **main thread is the UI thread.** It creates the app, applies the
  first batch and hands the thread to the backend's blocking run loop.
  Nothing else runs there.
* **The app's JavaScript runs in a worker** (`node:worker_threads`, which
  Bun implements too). The worker imports the entry file; `aluminium`
  resolves to the shared package. Its op batches before `run()` returns
  go to the main thread as the first frame; later ones are *posted*
  straight from the worker thread into the core (`UiHandle::post_ops`),
  which applies them on its next drain, woken by the backend's waker.
* **Events go back to the worker**: on Node through a thread-safe function
  the addon calls from the UI thread; on Bun the C ABI's event callback
  runs on the main thread inside the run loop and forwards the batch with
  `postMessage`.

The consequence: a long computation in an event handler delays the app's
*answer*, not the window. Resizing, moving and redrawing go on, and the
answer lands when the handler returns. A test
(`packages/aluminium-node/test/fixtures/busy-resize.ts`, run on CI's native
macOS job) resizes the native window from inside a 200 ms busy loop in app
code and checks that the resize took effect before the loop ended.

The worker writes `console` output synchronously (a worker's own stdout
goes through the main thread, which is in the run loop). An uncaught error
in the app is reported with the `aluminium:` prefix, as under `alu run`,
and makes the exit code 1. Once the app has ended (its last window closed,
or the backend returned), its timers run on until the worker is gone, a
moment later; under `alu run` they stop with the app. A timer that then uses
a signal of a window that is closed is not reported and leaves the exit code
as it is. Anything else it throws is, and so is a promise that fails: clear a
timer of a window in `onCleanup`. A worker that exits while the app runs (app
code calling `process.exit`, say) can no longer answer its windows: its
exit hook ends the app natively (`alu_handle_quit`), the run returns at
once, and the exit code is 1.

### Testing on Node and Bun

`open(entry)` (from either package) starts the app on the headless
backend and returns a session: `command(cmd)` sends one of the headless
driver's commands (`click`, `type`, `resize`, `dump`, …; see
`aluminium_capi::driver`), `settle()` waits until the worker has handled
every event batch and the core has drained its posted ops, `act(cmd)` is
both (for `quit` it resolves to whether the app had quit once it
settled), and `close()` ends the app; after it, every other method
throws. Both packages ship TypeScript declarations for `run`, `open` and
the session (`aluminium/host/runner.d.ts`). The example suite
(`packages/aluminium-ts/test/example-sessions.mjs`) plays the same
session for each example on every host and compares each first frame with
QuickJS's, widget for widget (`alu run --headless --dump`):

```sh
cargo build -p alu -p aluminium-node -p aluminium-capi
node packages/aluminium-node/test/examples.test.mjs
bun  packages/aluminium-bun/test/examples.test.mjs
node packages/aluminium-node/test/native-macos.test.mjs   # macOS, needs a display
```

### Packaging

`@able.online/aluminium-node` and `@able.online/aluminium-bun` are pure JavaScript. Each depends
on `@able.online/aluminium` and, optionally, on one package per platform holding its
prebuilt library: `@able.online/aluminium-node-<key>` ships `aluminium.node`,
`@able.online/aluminium-bun-<key>` ships the `aluminium_capi` shared library, for the
keys `darwin-arm64`, `darwin-x64`, `linux-x64-gnu`, `linux-arm64-gnu`,
`win32-x64-msvc` and `win32-arm64-msvc`. npm installs only the package
whose `os`, `cpu` and `libc` match. The table lives in
`packages/aluminium-ts/host/platform.js`; the platform packages'
`package.json` files are generated from it:

```sh
node packages/scripts/stage.mjs manifests [--check]  # npm/<key>/package.json
node packages/scripts/stage.mjs binaries             # copy Cargo's build in, npm pack --dry-run
```

A host finds its library in this order: the environment variable
(`ALUMINIUM_NODE_ADDON`, `ALUMINIUM_CAPI_LIB`), the installed platform
package, then, in a checkout of this repository, the newest of a staged
copy in `npm/<key>/` and Cargo's `target/{debug,release}` build. CI builds
and stages the libraries on macOS, Linux and Windows and uploads them as
`prebuilt-<os>`; the packages are not published yet.

`node packages/scripts/stage.mjs pack <dir>` writes the tarballs, and
`packages/scripts/test/install.test.mjs` installs them with npm and Bun into an
empty project and uses them there. The workflow "npm release"
(`.github/workflows/npm-release.yml`), started by hand with a version and a
tag, builds all six platforms, does the same with the tarballs on each, and
leaves them as an artifact. There the test runs with `--windows`: a signals
and a React app, on Node and on Bun, open a real window from the installed
packages, the system lists it by its title, and the app ends with 0. The
workflow has no step that publishes.

On Windows, `alu.exe` embeds an application manifest declaring Windows 8
and later (`crates/alu/alu.manifest`). An app with its own executable should
do the same; see `crates/aluminium-windows/README.md`.

`alu winui stage <dir>` puts Microsoft's WinUI runtime and a copy of
`alu.exe` that can load it into a folder; [WINUI.md](WINUI.md) says what that
is for, and that no backend uses it yet.

## Differences from the Rust API

Both languages drive the same core — same reactive runtime, same flexbox
engine, same protocol — so the differences are surface spelling, plus the
JavaScript reactive runtime. Rust first:

| Aspect | Rust | TypeScript |
|---|---|---|
| App entry | `App::new().window(Window::new("T", ui)).run()` | `run({ title: 'T' }, root)` — one call per window |
| Builders | `Column::new().child(a).child(b)` | `Column(a, b)` — variadic; bare strings become `Text` |
| Naming | `font_size`, `on_click`, `align_text` | `fontSize`, `onClick`, `textAlign` |
| Enums | `Align::Center`, `Justify::SpaceBetween`, `Rgba` | `'center'`, `'space-between'`, `'#rrggbb'` |
| Dynamic content | `Text::new(s)` vs `Text::dynamic(f)` (same for `Button`, `Image`, `Select`, `RadioGroup`) | one overloaded factory: `Text(string \| () => string)`, `Image(string \| () => string)`, `Select(string[] \| () => string[])`, `RadioGroup(string[] \| () => string[])` |
| Fixed spacer | `Spacer::fixed(8.0)` | `FixedSpacer(8)` |
| `update` | `count.update(\|c\| *c += 1)` mutates in place | `count.update(c => c + 1)` returns the new value |
| Signal values | any Rust type, statically typed | any JS value, stored as-is (same object on every read) |
| Structural views | `Dyn` / `show` / `list` | `Dyn` / `Show` / `List` |
| Components | `Field::new("Name", TextInput::new().bind(name))` | `ui.Field({ label: 'Name' }, ui.TextInput({ text: name }))` |
| Style access | full `Style` struct via `.style(...)` | the chainable methods of each widget's builder type |
| Headless in code | `app.run_with(HeadlessBackend)` | `--headless` flag or env var; `open(entry)` on Node and Bun |

Rust-only surface with no TS equivalent: `width_percent`, and what the tree-ops vocabulary does not carry yet (see
[Gaps](#gaps-what-the-ops-vocabulary-does-not-carry-yet)).

## Limitations

* **No host I/O under `alu run`.** No `fetch`, no filesystem, no
  networking — the environment is the UI runtime, the ES standard library,
  `console` and timers. On [Node and Bun](#node-and-bun) the app has the
  runtime's own APIs.
* **No npm under `alu run`.** Only the built-in modules (`@able.online/aluminium`, and
  [React](REACT.md#with-alu-without-node-or-bun)) and relative file imports
  resolve. Vendored single-file libraries imported relatively work; packages
  do not.
* **No JSX without React.** Builder calls only.
* **Rebuilds patch, keys move.** A `Dyn` re-run patches the existing
  widgets where the new view has the same kind and props (so focus and
  typed text survive) and mounts the rest. `List(items, render)` matches
  rows in order; give it `key(item, index)` and a row whose key survives
  keeps its widgets through insertions, removals and reorders. `Show`'s
  false branch mounts an empty `Column`.
* **Builder-scoped state dies on rebuild.** Signals and effects created
  inside a `Dyn`/`Show`/`List` builder are torn down on every rebuild; a
  stale handle throws `this aluminium signal is no longer alive …`. Create
  app state outside builders — see [REACTIVITY.md](REACTIVITY.md).
* **`color()` is strict**: `'#rrggbb'`, `'#rrggbbaa'` or
  `{ system: name }` — no `#rgb` shorthand, no CSS names.
  `padding`/`margin` take a number, `[horizontal, vertical]` or
  `{ left, top, right, bottom }` (missing edges are 0).

## Architecture: tree ops

The `aluminium` module is plain JavaScript, written once for every host:
QuickJS under `alu run`, Node and Bun. It talks to the core
through the tree-ops seam ([BINDINGS.md](BINDINGS.md)):

* **Out:** op batches (`Op[]`, typed in
  [`wire.d.ts`](../packages/aluminium-ts/wire.d.ts)) — create a node, set a
  prop or style, attach it, open a window, start a timer. Ops collect during
  a turn (a startup, an event batch, a microtask) and go out as one batch.
* **Back:** event batches (`AppEvent[]`) — a click, an edit (with the
  sequence number a controlled input echoes), a resize, a timer tick.
* **The vocabulary** — node kinds, props, events, enum variants, the
  default style and window options — is exported by the core as a schema
  (`aluminium_capi::schema`, generated into
  [`schema.js`](../packages/aluminium-ts/schema.js) and `wire.d.ts`). The
  module validates against it and a parity test checks the package covers
  all of it.

Hosts implement a four-function interface (`send`, `report`, `attach`,
`teardown`, documented at the top of `index.js`). The QuickJS host decodes
the batches with `aluminium-capi`, the same code behind its C ABI
(`crates/aluminium-capi/include/aluminium.h`), which is what Bun's FFI
calls; the Node addon links the same crate. No host reimplements tree
logic.

### Native backends need a waker

The JavaScript answers an event batch from inside the core's event sink,
where it may not call into the core, so its ops are *posted* and applied in
the core's next drain. A backend asks for that drain from its **waker**.
The headless driver drains after every action, and every native backend
(AppKit, GTK, Win32) installs a waker, so a native `alu run` updates after
each click or keystroke. A backend without a waker would show the first
frame and then not update after input until something else made it drain.

## Gaps: what the ops vocabulary does not carry yet

The core has these, and its ops do not, so TypeScript cannot reach them:

* status items (`StatusItem`), and windows placed at one;
* the app's activation *policy* (an app without a Dock icon). Each window's
  `activation` is there;
* popovers holding an app's own content;
* the Settings window (`App::settings`), and so a standard Settings command
  that opens it;
* `quit_on_last_window_closed`: an app quits with its last window;
* `standard_menu_bar(false)` and `App::menu_presentation`: a script gets
  the standard menu bar, presented as the platform does;
* a web view's navigation decisions: it opens links in place, denies new
  windows and cannot turn a navigation into a download;
* panic hooks and the panic policy;
* the clipboard: there is no writing to it, nor a Share menu;
* what a theme or a split works out: the theme's own values as numbers, and
  a pane's width, as Rust reads with `use_theme` and `use_pane`;
* an app's name of its own: it is that of its first window's title;
* closing a toast before its time, and the rows a list shows now
  (`RowsHandle::visible_rows`).

What that means where an example is a port of a Rust one:

* `gallery.ts` opens a dialog where the Rust gallery has a popover, and
  gives fixed sizes where that one reads the theme's.
* `showcase-notes.ts` has no Settings window and no Share command.

In lists, tables and grids:

* A row menu has the same entries for every row. The handlers know the rows;
  the entries cannot differ by them.
* A view in a row comes one step after the row's text, and is built again
  when the row's object is replaced (see
  [Lists and tables](#lists-and-tables)).
* The pickers and `ui.CellGrid` take no `testId`; find them by their name.

Within `ui`:

* A widget prop cannot undo what its component sets: an empty `a11yLabel`
  or `tooltip`, or `a11yHidden: false`, means "not given".
* The panes of a `ui.SplitView` are matched by position, keys or not: they
  are fixed for its native widget. Another number of panes mounts it again.
* A percentage `minHeight` does nothing yet, on any component; `height`
  takes one, and so do the widths.
* A prop that changes what a component is made of mounts its content again:
  `scroll` of `ui.Page` (the scroll view is the native parent of all in it,
  and a widget cannot change its native parent); `role` of
  `ui.Surface` to or from `'None'` (`'Group'` is the default, unlike
  Rust's `Surface::new()`); `autosave` of a split;
  `controlSize` of a stack, grid or page that is itself in a cell of a
  `ui.Grid`.
* `ui.WebView`, `ui.LogView` and the pure containers take only `hidden` of
  the widget props.
* The parts of `ui.Select`'s and the pickers' popups have no `testId`.
* A given `fontSize`, `fontFamily`, `figures`, `cursor` or `shortcut` that is
  taken away again, and a change of `borderless`, mount the control's native
  widget anew, as those have no value that means "the platform's". A field that
  the user is in loses the keyboard then: change the value, do not take it away.
* A button for a command is a `ui.Button` that calls `invokeCommand`: its title, icon
  and `enabled` are the app's to keep the same.
