# TypeScript

TypeScript is a first-tier app language in Aluminium, not a binding
afterthought. `alu run app.ts` executes your file on an embedded QuickJS
engine and drives the exact same core as a Rust app: same signals, same
flexbox layout, same [backend protocol](BACKEND_CONTRACT.md), same native
widgets. This document covers the TS runtime and the `alu` CLI; for signals
and dynamic views see [REACTIVITY.md](REACTIVITY.md), for layout and styling
see [LAYOUT_AND_STYLE.md](LAYOUT_AND_STYLE.md), and for the per-widget
reference see [WIDGETS.md](WIDGETS.md).

```ts
import { signal, Column, Text, Button, run } from 'aluminium';

run({ title: 'Counter', width: 320, height: 220 }, () => {
  const count = signal(0);
  return Column(
    Text(() => `Count: ${count.get()}`).fontSize(28).bold(),
    Button('+1').onClick(() => count.update(c => c + 1)),
  ).padding(20).gap(12).align('center').justify('center');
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
   pending microtasks are drained. Each top-level `run(...)` call records a
   window.
3. **Drive the core.** The recorded windows become an ordinary
   `aluminium_core` app, mapped onto the platform's native widgets (AppKit,
   GTK 4, Win32) — or the in-memory headless backend with `--headless`. Your
   closures (handlers, dynamic props, `Dyn` builders) are held as persistent
   QuickJS references and invoked by the core's effects for the app's whole
   life.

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
returns the `App` together with an `ErrorLog` to check after it runs.

## The `aluminium` module

The one import every app uses. The module is **embedded in the `alu`
binary** — there is no npm package to install and nothing resolves from disk
at runtime. Its complete typed surface lives in
[`packages/aluminium-ts/index.d.ts`](../packages/aluminium-ts/index.d.ts);
that file is the reference. A summary:

**Reactivity** — see [REACTIVITY.md](REACTIVITY.md) for the model:

```ts
function signal<T>(initial: T): Signal<T>;        // .get() .set(v) .update(f)
function computed<T>(f: () => T): ReadonlySignal<T>;  // derived, equality cutoff
function effect(f: () => void): void;             // runs now + on dependency change
function batch(f: () => void): void;              // group writes; one flush
```

Signals live on the Rust side as real core signals holding JSON-encoded
values. Consequences worth knowing:

* Values must be JSON-serializable. `undefined` becomes `null`; `NaN` and
  `Infinity` become `null`; `Date` becomes an ISO string; `Map`, `Set`, and
  functions are lost.
* Every `get()` returns a fresh parse: no object identity across reads, and
  mutating a returned object does **not** write back — use `set` or `update`.
* `signal.update(f)` takes a function that **returns the new value**
  (`count.update(c => c + 1)`), unlike Rust's in-place mutation.
* `computed`'s equality cutoff compares the JSON encoding, so object key
  order affects whether dependents re-run.

**Widgets** — see [WIDGETS.md](WIDGETS.md) for each widget's behavior:

```ts
Column(...children)   Row(...children)      Scroll(content)
Text(s | () => s)     Button(s | () => s)
TextInput()           TextArea()            Checkbox(label)
Switch()              Slider(min, max)      NumberInput(min, max)
ProgressBar()         Select(items | () => items)
RadioGroup(items | () => items)             Image(src | () => src)
Divider()             Spacer()              FixedSpacer(size)
Dyn(builder)          Show(cond, view)      List(items, render)
```

Every factory returns a chainable builder typed for that widget — layout
(`padding`, `margin`, `width`, `grow`, `alignSelf`, …), stack layout for
`Column`/`Row` (`gap`, `align`, `justify`), text styling (`fontSize` on the
widgets that have text, plus `bold`, `color`, `wrap`, `textAlign` on
`Text`), widget props (`placeholder`, `checked`, `value`, `text`, `fit`,
`range`, `step`, `indeterminate`, `selected`, `enabled`, …), and handlers
(`onClick`, `onInput`, `onSubmit`, `onToggle`, `onChange`, `onSelect`) all
chain and return `this`. Each builder type (`TextBuilder`, `ButtonBuilder`,
`TextInputBuilder`, …) has exactly the methods its widget honours, so
`Button('x').placeholder('y')` or `Spacer().padding(4)` is a compile error
rather than a silently ignored call. `Spacer()` and `FixedSpacer(n)` have no
methods at all. Bare strings anywhere a child is expected become `Text`.

Two rules that trip up newcomers:

* **Dynamic props are closures, not values**: `Text(() => …)`,
  `.enabled(() => count.get() !== 0)`, `.checked(() => t.done)`,
  `.value(() => s.get())`, `.selected(() => i.get())`,
  `.indeterminate(() => busy.get())`. Passing a plain value where a closure
  is expected is a type error in TS and breaks view building at runtime.
* **Two-way binding** is `.bind(sig)` — `TextInput.bind(Signal<string>)`,
  `TextArea.bind(Signal<string>)`, `Checkbox.bind(Signal<boolean>)`,
  `Switch.bind(Signal<boolean>)`, `Slider.bind(Signal<number>)`,
  `NumberInput.bind(Signal<number>)`, `Select.bind(Signal<number>)` and
  `RadioGroup.bind(Signal<number>)` (the selected index); any other widget
  throws a `TypeError`. It composes with `onInput`/`onToggle`/`onChange`/
  `onSelect` in either call order: the signal is written first, then your
  handler runs and sees the new value.

**Window hooks** — call while building UI (inside the `run` root or a `Dyn`
builder), keep the handle, and `get()` inside any reactive closure:

```ts
function useWindowSize(): ReadonlySignal<{ width: number; height: number }>;
function useBreakpoint(): ReadonlySignal<'compact' | 'medium' | 'expanded'>;
```

Breakpoints: compact < 600 pt ≤ medium < 1000 pt ≤ expanded, with a change
cutoff — dependents re-run on breakpoint changes, not every resize pixel.

**App entry:**

```ts
run({ title, width?, height?, minWidth?, minHeight? }, root);
```

`title` is required; sizes are content-area logical points, defaulting to
480 × 360 with a 200 × 150 minimum (identical to Rust's `Window` defaults).
`root` runs **once** at startup inside the window's reactive scope — state
created there lives for the window's life, and reactivity afterwards comes
from closures and `Dyn`, not from re-running `root`. `run` must be called at
module top level; calling it later (from a handler or effect) throws. Each
top-level `run(...)` call declares one window, so several calls open several
windows. A script that never calls `run` is an error (`alu run` exits 1;
`alu build` does not catch it).

## The execution environment

QuickJS with the full ES standard library, plus `console` and timers — and
nothing else. There is **no Node, no DOM, no networking and no
filesystem**.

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
  first window opens. A top-level `await` on a timer therefore never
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
closure falls back to a default (`""`, `true` for enabled, `false` for
checked, `0.0` for slider value), a failing handler, effect or timer
callback just stops at the throw, and errors thrown inside `async` handlers
surface through the unhandled-rejection channel
(`aluminium: uncaught error in promise (async handler?): …`).

The `__alu_*` functions on `globalThis` are private plumbing between the
module and the Rust host — not public API.

## Module resolution

Three kinds of specifier resolve; everything else fails with `only
'aluminium' and relative './…' or '../…' imports are supported`:

* `'aluminium'` — the embedded built-in module. The only bare specifier.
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

## Differences from the Rust API

Both languages drive the same core — same reactive runtime, same flexbox
engine, same protocol — so the differences are surface spelling, plus the
JSON boundary. Rust first:

| Aspect | Rust | TypeScript |
|---|---|---|
| App entry | `App::new().window(Window::new("T", ui)).run()` | `run({ title: 'T' }, root)` — one call per window |
| Builders | `Column::new().child(a).child(b)` | `Column(a, b)` — variadic; bare strings become `Text` |
| Naming | `font_size`, `on_click`, `align_text` | `fontSize`, `onClick`, `textAlign` |
| Enums | `Align::Center`, `Justify::SpaceBetween`, `Rgba` | `'center'`, `'space-between'`, `'#rrggbb'` |
| Dynamic content | `Text::new(s)` vs `Text::dynamic(f)` (same for `Button`, `Image`, `Select`, `RadioGroup`) | one overloaded factory: `Text(string \| () => string)`, `Image(string \| () => string)`, `Select(string[] \| () => string[])`, `RadioGroup(string[] \| () => string[])` |
| Fixed spacer | `Spacer::fixed(8.0)` | `FixedSpacer(8)` |
| `update` | `count.update(\|c\| *c += 1)` mutates in place | `count.update(c => c + 1)` returns the new value |
| Signal values | any Rust type, statically typed | JSON-serializable only; round-trip through JSON |
| Structural views | `Dyn` / `show` / `list` | `Dyn` / `Show` / `List` |
| Style access | full `Style` struct via `.style(...)` | the chainable methods of each widget's builder type |
| Headless in code | `app.run_with(HeadlessBackend)` | `--headless` flag or env var only |

Rust-only surface with no TS equivalent: `memo`'s typed `PartialEq` cutoff
(TS `computed` compares JSON), `untrack`, `on_cleanup`, the scope API,
`width_percent`, `flex_grow`/`flex_shrink` with explicit factors, and
per-edge `Edges` values.

## Limitations

* **JSON signal boundary.** Signal values must survive
  `JSON.stringify`/`parse`; no object identity across reads; mutating a read
  value does not write back.
* **No host I/O.** No `fetch`, no filesystem, no networking — the
  environment is the UI runtime, the ES standard library, `console` and
  timers.
* **No npm.** Only the built-in `aluminium` module and relative file imports
  resolve. Vendored single-file libraries imported relatively work; packages
  do not.
* **No JSX.** Builder calls only.
* **No keyed lists.** `List(items, render)` re-renders the whole list when
  `items()` changes, and `Show`'s false branch mounts an empty `Column` —
  both are sugar over `Dyn`.
* **Builder-scoped state dies on rebuild.** Signals and effects created
  inside a `Dyn`/`Show`/`List` builder are torn down on every rebuild; a
  stale handle throws `aluminium signal #N is no longer alive …`. Create app
  state outside builders — see [REACTIVITY.md](REACTIVITY.md).
* **`color()` is strict**: `'#rrggbb'` only — no `#rgb` shorthand, no alpha.
  `padding`/`margin` take a number or `[horizontal, vertical]`; there is no
  per-edge form in TS.

## Not yet in TypeScript: the visual layer

The Rust API has a visual layer that TypeScript does not expose yet:
`Surface` (backgrounds, borders, corner radius, materials, hover and click),
`SecureInput`, window appearance (`use_appearance`,
`set_window_appearance`, per-window appearance options), window chrome
(transparent titlebar, background, movable-by-background), native file
dialogs, SF Symbol images and image tints, font families and system
colours. A TypeScript app cannot express any of these today.

This gap is deliberate. The current bridge walks JS descriptor objects into
Rust builders (`crates/aluminium-js/src/descriptor.rs`), and that file is
deleted when the bindings move onto the core's tree-ops layer (WS-8 Phase
B, see [the design review](design/DESIGN_REVIEW.md)). The visual layer will
be added there, with the TypeScript types generated from a schema the core
exports so the two APIs cannot drift apart again, rather than hand-ported to
a walker that is about to be removed.

## The JS reactive runtime (not yet wired in)

[`packages/aluminium-ts/reactive.js`](../packages/aluminium-ts/reactive.js)
is a complete reactive runtime written in JavaScript, typed by
`reactive.d.ts`: `signal` (values keep their object identity; equality is
`Object.is` unless you pass `{ equals }`), `computed` (lazy, cached, with an
equality cutoff), `effect` (returns a disposer; may return a cleanup),
`batch`, `untrack`, `createScope` and `onCleanup`. It is glitch-free: a
diamond of computed values updates each node once, and no effect ever sees
a half-updated graph.

It is **not** what `import … from 'aluminium'` gives you under `alu run`
today — those signals still live on the Rust side as JSON, with the
limitations described above. The JS runtime is the foundation for WS-8
Phase B, where the builders and reconciler move into JavaScript and emit
tree ops, and the same package runs on QuickJS, Node and Bun. Its unit tests
(`npm test`, `npm run test:bun` in `packages/aluminium-ts`) run on both Node
and Bun.
