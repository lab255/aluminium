# Aluminium

**Real native widgets, one reactive core.** Aluminium is a cross-platform UI
library: a Rust runtime hosts your app and drives whatever native toolkit the
OS provides — AppKit on macOS, GTK 4 on Linux, Win32 common controls on
Windows. No web view, no custom renderer, no pixel-painted lookalikes: your
buttons are the platform's buttons.

Think of it as **a JVM for UIs**. The runtime owns reactivity (SolidJS-style
signals), the view tree, and layout (one flexbox engine, identical geometry on
every platform); each platform backend is a thin translation layer — a flat
`WidgetId → native handle` map plus an event loop. Apps are written in **Rust**
or **TypeScript**, both first-class: `alu run app.ts` type-strips your file,
runs it on an embedded QuickJS, and drives the exact same core.

## A counter, twice

<table>
<tr>
<th>Rust — <code>cargo run -p counter-rs</code></th>
<th>TypeScript — <code>alu run examples/counter.ts</code></th>
</tr>
<tr>
<td valign="top">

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
        .padding(20.0).gap(12.0)
        .align(Align::Center).justify(Justify::Center)
        .child(Text::dynamic(move || format!("Count: {}", count.get()))
            .font_size(28.0).bold())
        .child(Row::new().gap(8.0)
            .child(Button::new("−1").on_click(move || count.update(|c| *c -= 1)))
            .child(Button::new("+1").on_click(move || count.update(|c| *c += 1))))
        .child(Button::new("Reset")
            .on_click(move || count.set(0))
            .enabled(move || count.get() != 0))
        .into()
}
```

</td>
<td valign="top">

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

</td>
</tr>
</table>

Reading a signal inside a closure subscribes it; writes patch the one native
widget that depends on them. Structural changes (lists, conditionals,
responsive layout switches) go through `Dyn`/`show`/`list`, which rebuild
exactly the affected subtree.

## Quick start

```sh
# Rust examples, on native widgets
cargo run -p counter-rs      # the classic
cargo run -p todo-rs         # inputs, lists, memos, empty states
cargo run -p gallery-rs      # all sixteen widget kinds — text, inputs, toggles,
                             # progress, pickers, image fits — + responsive demo
                             # (resize it!)
cargo run -p calc-rs         # calculator: a state machine behind a button grid
cargo run -p temperature-rs  # 7GUIs bidirectional converter, no update loops
cargo run -p colors-rs       # RGB sliders, derived hex, presets via batch()
cargo run -p tictactoe-rs    # game state in one signal, dynamic button props
cargo run -p crud-rs         # 7GUIs CRUD: filter, selection, responsive body

# TypeScript examples, same runtime — every Rust example above except the
# gallery has a TS twin
cargo run -p alu -- run examples/counter.ts
cargo run -p alu -- run examples/todo.ts
cargo run -p alu -- run examples/calc.ts        # …temperature/colors/tictactoe/crud.ts too

# No display? (CI, containers) — build & validate the UI headlessly
ALUMINIUM_HEADLESS=1 cargo run -p counter-rs
cargo run -p alu -- run examples/counter.ts --headless

# Tests
cargo test --workspace
```

On Linux you need GTK 4 development headers: `sudo apt-get install
libgtk-4-dev libadwaita-1-dev libwebkitgtk-6.0-dev` (or your distro's
equivalent). libadwaita and WebKitGTK serve aluminium-gtk's default
`libadwaita` and `webkit` features; build with `--no-default-features` to
do without them.

## Architecture

```
┌────────────────────────────────────────────────────────────┐
│  Your app        Rust (aluminium)  ·  TypeScript (alu run) │
├────────────────────────────────────────────────────────────┤
│  aluminium-core     signals · views · flexbox layout       │
└──────────────────────────────┬─────────────────────────────┘
                               │  Mutation / Event protocol
        ┌──────────────┬───────┴──────┬──────────────┐
     AppKit          GTK 4          Win32         headless
    (macOS)         (Linux)       (Windows)      (tests/CI)
```

The core owns everything platform-agnostic; backends speak a small protocol
(32 mutations and 36 events, most of the newer ones behind `Capabilities`
flags) and hold no layout logic at all. Containers are
virtual — only leaf controls and scroll viewports exist natively — so native
trees stay flat and cheap. The whole UI is testable without a display: the
headless backend applies the same protocol to an in-memory tree and validates
the contract's invariants on every batch.

* [docs/GETTING_STARTED.md](docs/GETTING_STARTED.md) — install, build, first
  app in Rust and TypeScript.
* [docs/REACTIVITY.md](docs/REACTIVITY.md) — signals, memos, effects, batch,
  `Dyn`/`show`/`list`.
* [docs/LAYOUT_AND_STYLE.md](docs/LAYOUT_AND_STYLE.md) — flexbox layout, text
  styling, responsive breakpoints.
* [docs/WIDGETS.md](docs/WIDGETS.md) — the widget reference, with per-platform
  mappings.
* [docs/TYPESCRIPT.md](docs/TYPESCRIPT.md) — the TS runtime, `alu` CLI, and
  editor setup.
* [docs/REACT.md](docs/REACT.md) — React components on native widgets, on Node
  and Bun.
* [docs/WINUI.md](docs/WINUI.md) — packaging WinUI's runtime beside an app
  (the backend that will use it is not released).
* [docs/NOTICES.md](docs/NOTICES.md) — the licences an app has to pass on when
  you ship it.
* [docs/EXAMPLES.md](docs/EXAMPLES.md) — a guided tour of the examples.
* [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — the full tour.
* [docs/BACKEND_CONTRACT.md](docs/BACKEND_CONTRACT.md) — the normative spec a
  backend implements (a new platform is 20 widget kinds, several of them optional, and an
  event loop).
* [docs/MIGRATING.md](docs/MIGRATING.md) — source changes needed when
  upgrading across breaking releases.

## Platform support

| Platform | Backend                    | Status |
|----------|----------------------------|--------|
| macOS    | AppKit (`aluminium-macos`) | Native widgets — macOS 14 or later; the full suites run on 26, the conformance scenarios on 15 too |
| Linux    | GTK 4 (`aluminium-gtk`)    | Native widgets — compile-checked in CI (not yet executed); manual QA pending |
| Windows  | Win32 (`aluminium-windows`)| Native widgets — compile-checked in CI (not yet executed); manual QA pending |
| iOS      | UIKit (`aluminium-mobile`) | Early — runs in the iPad simulator (`examples/ipad-rs`), never on a device; compile-checked in CI; visual layer and timers not implemented |
| Android  | `android.widget` via JNI   | Design stage |
| Any      | Headless (in core)         | Tests and CI smoke runs |

## Project layout

```
crates/
  aluminium-core/     reactivity · views · layout · protocol · headless backend
  aluminium/          umbrella crate: re-exports core, picks the platform backend
  aluminium-macos/    AppKit backend
  aluminium-apple-web/ WebKit code shared by the macOS and iOS backends (internal)
  aluminium-gtk/      GTK 4 backend
  aluminium-windows/  Win32 backend
  aluminium-mobile/   UIKit backend (iOS, early) · Android design
  aluminium-js/       QuickJS host · oxc TS stripping · JS↔core bridge
  alu/                CLI: alu run app.ts [--headless]
packages/
  aluminium-ts/       TypeScript type definitions for the `aluminium` module
examples/
  counter-rs/ todo-rs/ gallery-rs/           Rust examples (workspace members)
  calc-rs/ temperature-rs/ colors-rs/
  tictactoe-rs/ crud-rs/
  counter.ts todo.ts calc.ts temperature.ts  TypeScript twins (run with `alu`)
  colors.ts tictactoe.ts crud.ts
docs/                 guides · architecture · backend contract
```

## Status & roadmap

Aluminium is **v0.1** — young, honest about it, and moving:

* The reactive core, layout engine, protocol, and headless backend are done
  and tested.
* macOS (AppKit) is the most exercised native backend.
* The Windows and GTK backends are compile-checked in CI but not yet executed
  there — CI's runtime suite exercises the headless backend only. Treat them
  as beta until they've had real manual QA (that's what `gallery-rs` is for).
* iOS runs in the simulator only: `examples/ipad-rs` draws and reacts on an
  iPad simulator, and it has never run on a device. CI compile-checks it for
  `aarch64-apple-ios`. `Surface` and `SecureInput` render as empty placeholder
  views, timers and window appearance overrides are no-ops, and the rest of
  what is missing is listed in `crates/aluminium-mobile/README.md`. Android exists as a
  design.
* Recently landed: images, text areas, progress bars, and selects, then
  switches, radio groups, spin-box number inputs, and dividers — a
  fourteen-kind catalog, on every backend. `Surface` and `SecureInput`
  later brought the catalog to sixteen kinds.
* The core and headless backend now model menus (an app menu bar and context
  menus), alerts, multi-selection and folder file dialogs, pointer capture,
  cursors, shapes, surface shadows, opacity and per-corner radii, animation
  transactions and the user's environment settings. The native backends
  implement them next.
* Roadmap: keyboard focus control, accessibility passthrough, packaged app
  bundles, published crates and an npm package for the TS types.

## License

MIT. An app also has code of other projects in it: [docs/NOTICES.md](docs/NOTICES.md).
# Visual layer roadmap

The Rust API includes renderable Surface containers (RGBA paint, borders,
radii, and glass/sidebar/popover materials), SecureInput, per-window appearance
and transparent chrome, reactive effective-appearance reads, monospace text,
and scope-cleaned repeating timers. Call `IntervalHandle::detach()` when a
timer should live until scope cleanup instead of being cancelled when its
handle goes out of scope. TypeScript descriptors do not yet expose
this new visual layer and remain on the roadmap.
