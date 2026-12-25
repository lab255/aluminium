# TypeScript

TypeScript is a first-tier app language in Aluminium, not a binding
afterthought. `alu run app.ts` executes your file on an embedded QuickJS
engine and drives the exact same core as a Rust app: same node tree, same
flexbox layout, same [backend protocol](BACKEND_CONTRACT.md), same native
widgets. Signals, views and the reconciler are JavaScript; the UI they
build lives in the core (see [Architecture](#architecture-tree-ops)). The
same app, unchanged, also runs on [Node and Bun](#node-and-bun). This
document covers the TS runtime, the `alu` CLI and the Node and Bun hosts;
for signals
and dynamic views see [REACTIVITY.md](REACTIVITY.md), for layout and styling
see [LAYOUT_AND_STYLE.md](LAYOUT_AND_STYLE.md), and for the per-widget
reference see [WIDGETS.md](WIDGETS.md).

```ts
import { run, signal, ui } from 'aluminium';

run({ title: 'Counter', width: 320, height: 220 }, () => {
  const count = signal(0);
  return ui.Page({},
    ui.Text({ text: () => `Count: ${count.get()}`, role: 'largeTitle' }),
    ui.Button({ label: '+1', onInvoke: () => count.update((c) => c + 1) }),
  );
});
```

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

## The `aluminium` module

The one import every app uses. The module is **embedded in the `alu`
binary** — there is no npm package to install and nothing resolves from disk
at runtime. Its complete typed surface lives in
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
Surface(...children)  SecureInput()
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
`cornerRadii`, `material`, and `clickable`, `hoverable`, `onClick`), what
every drawn view has (`tooltip`, `opacity`, `shadow`, `cursor`, `focusable`,
`pointerEvents`, `contextMenu`, `accessibilityLabel`/`Help`/`Role`/`Hidden`,
`testId`), `hidden` on every view, and handlers (`onClick`, `onInput`,
`onSubmit`, `onToggle`, `onChange`, `onSelect`, `onHover`, `onFocus`,
`onKeyDown`) all chain and return `this`. `Column`, `Row` and `Dyn` are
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
import { run, signal, ui } from 'aluminium';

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
| Controls | `Button`, `TextInput`, `SecureInput`, `SearchField`, `Checkbox`, `Switch`, `Select`, `RadioGroup`, `Segmented`, `Slider`, `NumberInput`, `ProgressBar` |
| Layout | `Page`, `VStack`, `HStack`, `Grid`, `Inset`, `Divider`, `Surface`, `ControlSizeScope`, `ThemeScope` |
| Content | `Text`, `Icon`, `Form`, `Section`, `Field`, `LabeledContent`, `NavigableRow`, `Group`, `EmptyState`, `Banner`, `ProgressView` |
| Panes and views | `NavigationSplit`, `Sidebar`, `Tabs`, `SplitView`, `Pane`, `StatusBar`, `WebView`, `LogView` |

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
its props type lists exactly those.
In a form with its labels above the controls, a text field you give no
`width` is as wide as the form. A field that had a `width` when it was
created does not widen when you take it away.

**Slots.** The main slot is the children after the props. Any other slot is
a prop holding a view: `ui.Banner({ …, action: ui.Button(…) })`. `null`,
`undefined` and `false` children are left out, and a string is a `ui.Text`.

**Children that change.** Give the children as one closure, and each a
`key`:

```ts
import { run, signal, ui } from 'aluminium';

run({ title: 'Names' }, () => {
  const names = signal(['Ada', 'Grace']);
  return ui.Page({},
    ui.VStack({}, () => names.get().map((name) =>
      ui.TextInput({ key: name, text: name, a11yLabel: name }))),
    ui.Button({ label: 'Turn round', onInvoke: () => names.update((n) => [...n].reverse()) }),
  );
});
```

A child whose key survives keeps its native widget, with its focus and
typed text, wherever it moves; one whose key goes is removed, and its
signals and handlers with it. Children without keys are rebuilt when the
closure runs again.

**Handles** act on a component from outside its props:
`handle: createHandle()` for any, with `focus()`; `ui.LogView.handle()`
adds `append` and `clear`, and `ui.WebView.handle()` adds `postMessage`
and `reload`.

### Themes

`run({ theme })` themes a window and `ThemeScope({ theme }, view)` (also
`ui.ThemeScope`) one part of it. A theme is `'system'` (the platform's own
look, the default), a preset (`'macos'`, `'fluent'`, `'adwaita'`,
`'aluminium'`) or a design kit; [THEMING.md](THEMING.md) says what a kit
derives from its few choices.

```ts
import { designKit, run, signal, ui } from 'aluminium';
import type { Theme } from 'aluminium';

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
import { run, showAlert, signal, ui } from 'aluminium';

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
import { run, showAlert, ui, useWindow } from 'aluminium';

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
  import { signal, Column, Text, Button, run } from 'aluminium';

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
'aluminium' and relative './…' or '../…' imports are supported`:

* `'aluminium'` — the embedded built-in module. The only bare specifier.
  (Its own relative imports, `./ui.js`, `./reactive.js` and `./schema.js`,
  resolve to embedded modules too.)
* `./x`, `../x` — resolved against the **importing module's** directory.
* Absolute paths.

Extension handling: the path is tried as written; only when it has *no
extension at all* are `.ts` then `.js` appended. So `import './math'` and
`import './math.ts'` both work, but `./math.txt` will not try `.ts`. There is
no `node_modules`, no `package.json`, and no `index.*` directory resolution.
Imported `.ts`/`.tsx`/`.mts`/`.cts` files are type-stripped on load; `.js`
files load raw.

**JSX is unsupported.** `.tsx` files parse and `alu build` succeeds, but JSX
compiles to `import { jsx } from "react/jsx-runtime"`, which fails at runtime
under the bare-specifier rule.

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
      "aluminium": ["../packages/aluminium-ts/index.d.ts"]
    }
  },
  "include": ["*.ts", "../packages/aluminium-ts/globals.d.ts"]
}
```

The load-bearing entries:

* `paths` maps the `aluminium` import to the type definitions in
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

## Node and Bun

The same app file runs on Node.js and Bun, through the same `aluminium`
package and the same core:

```sh
node packages/aluminium-node/bin/alu-node.js run app.ts [--headless]
bun  packages/aluminium-bun/bin/alu-bun.js  run app.ts [--headless]
```

or from code, `import { run } from '@aluminium/node'` (or
`'@aluminium/bun'`) and `process.exitCode = await run('app.ts')`. Exit
codes are those of `alu run`. Node strips the types itself (Node 22.18 or
later; CI runs the current LTS); Bun runs TypeScript natively (1.2 or
later). Under these hosts the app has the runtime's whole standard library
(`fetch`, `fs`, npm packages), unlike under `alu run`.

| Host | Engine | Reaches the core through |
|---|---|---|
| `alu run` | QuickJS, embedded | `aluminium-js`, in-process |
| `@aluminium/node` | Node | `aluminium-node`, a Node-API addon (napi-rs) |
| `@aluminium/bun` | Bun | `aluminium-capi`'s C ABI over `bun:ffi` |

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
and makes the exit code 1. A worker that exits while the app runs (app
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

`@aluminium/node` and `@aluminium/bun` are pure JavaScript. Each depends
on `aluminium` and, optionally, on one package per platform holding its
prebuilt library: `@aluminium/node-<key>` ships `aluminium.node`,
`@aluminium/bun-<key>` ships the `aluminium_capi` shared library, for the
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

On Windows, `alu.exe` embeds an application manifest declaring Windows 8
and later (`crates/alu/alu.manifest`). An app with its own executable should
do the same; see `crates/aluminium-windows/README.md`.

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
* **No npm under `alu run`.** Only the built-in `aluminium` module and relative file imports
  resolve. Vendored single-file libraries imported relatively work; packages
  do not.
* **No JSX.** Builder calls only.
* **Rebuilds patch, keys move.** A `Dyn` re-run patches the existing
  widgets where the new view has the same kind and props (so focus and
  typed text survive) and rebuilds the rest. `List(items, render)` matches
  rows by position; give it `key(item, index)` and a row whose key survives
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
* a web view's navigation decisions: it opens links in place and denies new
  windows;
* panic hooks and the panic policy;
* a node kind that draws shapes on its own: the `path`, `fill` and `stroke`
  props exist and are accepted, but nothing draws them.

These have ops, and no TypeScript yet (W6-L2): commands and keyboard
shortcuts, the toolbar, context-menu contents, file dialogs, `Dialog`,
toasts, `List` and `Table` with their row stores, the date, time and colour
pickers, `CellGrid`, `Shape`, and pointer events. A parity test holds that
list and fails when it is wrong either way.

Within `ui`:

* A widget prop cannot undo what its component sets: an empty `a11yLabel`
  or `tooltip`, or `a11yHidden: false`, means "not given".
* The rows of a `ui.Form` or `ui.Section`, the cells of a `ui.Grid`, the
  panes of a `ui.SplitView` and other children a component builds something
  around are matched by position, keys or not. Adding, removing or moving
  one gives the controls after it to their neighbours or mounts them again.
  In a form, a removed field can move the focus to its neighbour, and so
  put typing into the wrong field. A
  `Field`'s `error`, `help` and `subtitle` can come and go freely if they
  are given from the start (as a closure that returns `''`).
* Some layout props do nothing yet: all of them on `ui.ControlSizeScope`
  (put them on the stack around it or in it), and a `minHeight` above the
  control's own height on `ui.SearchField` and `ui.Segmented`, where
  `height` works.
* A prop that changes what a component is made of mounts its content again:
  `title` of `ui.Group` and `ui.Section` and `label` of `ui.Field`, when it
  becomes empty or stops being; `scroll` of `ui.Page`; `role` of
  `ui.Surface` to or from `'None'` (`'Group'` is the default, unlike
  Rust's `Surface::new()`); `autosave` of a split; `label` of `ui.Sidebar`,
  and of a `ui.Table` the platform does not draw, when it comes or goes;
  `controlSize` of a stack, grid or page that is itself in a cell of a
  `ui.Grid`.
* `ui.WebView`, `ui.LogView` and the pure containers take only `hidden` of
  the widget props.
* The parts of `ui.Select`'s and the pickers' popups have no `testId`.
* `ui.TextInput` has no `borderless`, and `ui.Button` no shortcut.
