# Getting Started

Aluminium apps run on real native widgets — AppKit on macOS, GTK 4 on Linux,
Win32 on Windows — driven by one reactive Rust core. You write apps in Rust or
TypeScript; both drive the exact same runtime. This guide takes you from a
fresh clone to a working counter app in both languages, plus headless runs
for CI.

## Prerequisites

* **Rust 1.95 or newer** (the workspace's `rust-version`; the floor is set by
  the oxc toolchain used for TypeScript stripping). Install via
  [rustup](https://rustup.rs) if you don't have it.
* **Linux only:** GTK 4 development headers:

  ```sh
  sudo apt-get install libgtk-4-dev
  ```

  (or your distro's equivalent).
* **macOS and Windows:** nothing beyond the Rust toolchain — AppKit and Win32
  ship with the OS. macOS 14 is the oldest supported; 15 is the oldest tested,
  and the full suites run on 26 ([Oldest macOS](TESTING.md#oldest-macos)).

## Clone and build

The crates are not on crates.io yet (that's on the roadmap), so you work from
a clone:

```sh
git clone https://github.com/eliotlim/aluminium
cd aluminium
cargo build --workspace
cargo test --workspace   # the full suite runs without a display
```

## Run the examples

Every example is a workspace member; run any of them directly:

```sh
cargo run -p counter-rs      # the classic
cargo run -p todo-rs         # inputs, lists, memos, empty states
cargo run -p gallery-rs      # every widget + responsive demo (resize it!)
```

The Rust examples up to the gallery, and the Notes showcase, have a TypeScript
twin, run through the `alu` CLI:

```sh
cargo run -p alu -- run examples/counter.ts
cargo run -p alu -- run examples/todo.ts
```

See [the examples tour](EXAMPLES.md) for what each one demonstrates.

## A counter from scratch, in Rust

Create a new crate anywhere *outside* the aluminium workspace:

```sh
cargo new my-counter
cd my-counter
```

Add a path dependency on the `aluminium` umbrella crate (adjust the path to
wherever you cloned the repo — here it's a sibling directory):

```toml
[dependencies]
aluminium = { path = "../aluminium/crates/aluminium" }
```

The umbrella crate re-exports the core API and picks the right platform
backend at compile time; your `Cargo.toml` never names AppKit or GTK.

Replace `src/main.rs`:

```rust
use aluminium::prelude::*;

fn main() -> Result<(), aluminium::AluError> {
    App::new()
        .window(Window::new("Counter", ui).size(320.0, 220.0))
        .run()
}

fn ui() -> View {
    let count = signal(0i64);

    Column::new()
        .padding(20.0)
        .gap(12.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .child(
            Text::dynamic(move || format!("Count: {}", count.get()))
                .font_size(28.0)
                .bold(),
        )
        .child(
            Row::new()
                .gap(8.0)
                .child(Button::new("−1").on_click(move || count.update(|c| *c -= 1)))
                .child(Button::new("+1").on_click(move || count.update(|c| *c += 1))),
        )
        .child(
            Button::new("Reset")
                .on_click(move || count.set(0))
                .enabled(move || count.get() != 0),
        )
        .into()
}
```

```sh
cargo run
```

A native window opens with a live counter. What's going on:

* `signal(0i64)` creates a reactive value. `Signal` handles are `Copy`, so
  they move into closures without ceremony.
* Reading a signal inside a reactive closure subscribes it:
  `Text::dynamic(move || …)` re-renders the one native label whenever
  `count` changes — the widget is patched in place, nothing is rebuilt.
* `.enabled(move || …)` takes a closure too: the Reset button greys out at
  zero, reactively.
* `.on_click(…)` handlers are plain callbacks; signal reads inside them do
  *not* subscribe.
* `App::run()` comes from the `AppExt` trait (included in the prelude) and
  selects the native backend for your platform.

The window's content builder runs once at startup — it is not itself
reactive. Structural changes (conditionals, lists) go through `Dyn`, `show`,
and `list`; see [reactivity](REACTIVITY.md) for the full model.

## The same counter in TypeScript

No Node, no npm, no bundler: the `@able.online/aluminium` module is embedded in the `alu`
binary, and `alu run` type-strips your file and executes it on QuickJS
against the same core. Create `app.ts`:

```ts
import { signal, Column, Row, Text, Button, run } from '@able.online/aluminium';

run({ title: 'Counter', width: 320, height: 220 }, () => {
  const count = signal(0);

  return Column(
    Text(() => `Count: ${count.get()}`).fontSize(28).bold(),
    Row(
      Button('−1').onClick(() => count.set(count.get() - 1)),
      Button('+1').onClick(() => count.set(count.get() + 1)),
    ).gap(8),
    Button('Reset')
      .onClick(() => count.set(0))
      .enabled(() => count.get() !== 0),
  )
    .padding(20)
    .gap(12)
    .align('center')
    .justify('center');
});
```

Run it from your aluminium clone (the app file can live anywhere):

```sh
cargo run -p alu -- run ../my-counter/app.ts
```

Or install the CLI onto your `PATH` once and use it directly:

```sh
cargo install --path crates/alu   # from the aluminium clone
alu run app.ts
```

The API mirrors Rust with TypeScript idioms: variadic factories
(`Column(a, b)`) instead of `.child()` chains, camelCase methods, string
enums (`'center'`, `'space-between'`), and one overloaded `Text(string |
() => string)` instead of `Text::new`/`Text::dynamic`. `run(…)` must be
called at module top level.

For editor type-checking, add a `tsconfig.json` next to your app that maps
the `aluminium` import to the type definitions in the clone (the runtime
never reads this file — it's for your editor and `tsc --noEmit` only):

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
    "paths": { "@able.online/aluminium": ["../aluminium/packages/aluminium-ts/index.d.ts"] }
  },
  "include": ["*.ts"]
}
```

One warning up front: the runtime is not Node and not a browser — there is no
`console`, no `setTimeout`, no `fetch`, no DOM. See
[the TypeScript guide](TYPESCRIPT.md) for the runtime's exact surface, module
resolution rules, and the `alu` CLI reference.

## Headless mode (CI)

Both languages can build and validate the full UI without a display. The
headless backend applies the same mutation protocol to an in-memory widget
tree, checks the backend contract's invariants, and exits — no window, no
event loop.

```sh
# Rust: any app using App::run() — the env var forces the headless backend
ALUMINIUM_HEADLESS=1 cargo run -p counter-rs
ALUMINIUM_HEADLESS=1 cargo run          # your own crate

# TypeScript: the --headless flag (or the same env var)
cargo run -p alu -- run examples/counter.ts --headless
```

`alu` exits 0 on success, 1 on a script error (details on stderr), 2 on a
usage error — so a headless run is a ready-made CI smoke test that your app
starts, builds its whole view tree, and speaks the protocol correctly.

For real interaction tests in Rust, drive the app through
`aluminium::headless::HeadlessUi` — click buttons, type text, and assert on
the resulting widget state, all in-process:

```rust
use aluminium::headless::HeadlessUi;

let mut ui = HeadlessUi::new(
    App::new().window(Window::new("Test", ui_fn).size(400.0, 300.0)),
);
ui.click("+1");
assert!(ui.has_text("Count: 1"));
```

## Where next

* [Reactivity](REACTIVITY.md) — signals, memos, effects, and the
  patch-vs-rebuild model behind `Dyn`/`show`/`list`.
* [Layout and style](LAYOUT_AND_STYLE.md) — flexbox, spacing, and responsive
  breakpoints.
* [Widgets](WIDGETS.md) — the full widget reference.
* [TypeScript](TYPESCRIPT.md) — the TS runtime, module resolution, and the
  `alu` CLI in depth.
* [Examples](EXAMPLES.md) — a guided tour of everything under `examples/`.
* [Architecture](ARCHITECTURE.md) — how the core, protocol, and backends fit
  together.
* [Backend contract](BACKEND_CONTRACT.md) — the normative spec for porting
  Aluminium to a new platform.
