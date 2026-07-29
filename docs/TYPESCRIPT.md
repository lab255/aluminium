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
original source (character columns). Runtime stack traces reference the
generated JavaScript; line numbers track the source closely but are not
guaranteed identical.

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

Every factory returns a chainable builder `V` — layout (`padding`, `gap`,
`grow`, `align`, …), text styling (`fontSize`, `bold`, `color`, `wrap`,
`textAlign`), widget props (`placeholder`, `checked`, `value`, `text`,
`fit`, `range`, `step`, `indeterminate`, `selected`, `enabled`, …), and
handlers (`onClick`, `onInput`, `onSubmit`, `onToggle`, `onChange`,
`onSelect`) all chain and return `this`. Bare strings anywhere a child is
expected become `Text`.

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

QuickJS with the full ES standard library — and almost nothing else. There
is **no Node, no DOM, no timers, no networking, no filesystem, and no
console**.

| | Globals |
|---|---|
| Present | `queueMicrotask`, `performance`, `atob`, `btoa`, and the ES built-ins: `JSON`, `Math`, `Date`, `Promise`, `Symbol`, `Proxy`, `Reflect`, `Map`, `Set`, `WeakRef`, `BigInt`, `RegExp`, `ArrayBuffer`, typed arrays, … |
| Absent | `console`, `setTimeout`/`setInterval`, `fetch`, `URL`, `TextEncoder`, `structuredClone`, `crypto`, `Intl`, `localStorage`, `process`, `require`, `window`, `document`, `alert` |

Notably, **`console.log` throws a `ReferenceError`**. To inspect state while
developing, render it — a `Text(() => JSON.stringify(state.get()))` in a
debug corner of the UI is the idiom.

`async`/`await` and promises work; microtasks queued during an event handler
run before control returns to the event loop. Errors are fail-soft and go to
stderr with an `aluminium:` prefix: a broken root or `Dyn` builder renders an
empty `Column`, a failing prop closure falls back to a default (`""`, `true`
for enabled, `false` for checked, `0.0` for slider value), and errors thrown
inside `async` handlers surface only through the unhandled-rejection channel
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
([`examples/tsconfig.json`](../examples/tsconfig.json)) is the template:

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
  "include": ["*.ts"]
}
```

The load-bearing entries:

* `paths` maps the `aluminium` import to the type definitions in
  `packages/aluminium-ts/index.d.ts` (adjust the relative path for your
  project's location).
* `types: []` — no Node globals, matching the actual runtime.
* `lib: ["ES2022"]` — no DOM lib, matching the actual runtime. ES2022 is a
  safe ceiling for what QuickJS executes.

With this in place your editor type-checks against the real API, and
`console.log` or `setTimeout` are flagged before you ever run.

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
| Style access | full `Style` struct via `.style(...)` | chainable `V` methods only |
| Headless in code | `app.run_with(HeadlessBackend)` | `--headless` flag or env var only |

Rust-only surface with no TS equivalent: `memo`'s typed `PartialEq` cutoff
(TS `computed` compares JSON), `untrack`, `on_cleanup`, the scope API,
`width_percent`, `flex_grow`/`flex_shrink` with explicit factors, and
per-edge `Edges` values.

## Limitations

* **JSON signal boundary.** Signal values must survive
  `JSON.stringify`/`parse`; no object identity across reads; mutating a read
  value does not write back.
* **No host I/O.** No timers, no `fetch`, no filesystem, no `console` — the
  environment is the UI runtime and the ES standard library, nothing more.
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
