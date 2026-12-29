# Aluminium Architecture

Aluminium is a cross-platform UI library that maps a platform-agnostic,
reactive view tree onto **real native widgets** — AppKit on macOS, GTK 4 on
Linux, Win32 common controls on Windows, with a UIKit scaffold for mobile.
Think "a JVM for UIs": a Rust runtime hosts your app (written in Rust or
TypeScript) and drives whatever native toolkit the OS provides.

```
┌────────────────────────────────────────────────────────────┐
│  Your app                                                  │
│    Rust (aluminium crate)         TypeScript (alu run …)   │
└──────────────┬──────────────────────────────┬──────────────┘
               │ view builders                │ QuickJS bridge
┌──────────────▼──────────────────────────────▼──────────────┐
│  aluminium-core                                            │
│    reactivity   signals · memos · effects · scopes         │
│    views        Column/Row/Text/Button/… · Dyn · show/list │
│    layout       flexbox (taffy), computed centrally        │
│    runtime      view tree → Mutation batches; Event → app  │
└──────────────────────────────┬─────────────────────────────┘
                               │ Mutation / Event protocol
        ┌──────────────┬───────┴──────┬──────────────┐
┌───────▼──────┐┌──────▼───────┐┌─────▼────────┐┌────▼───────┐
│ aluminium-   ││ aluminium-   ││ aluminium-   ││ headless   │
│ macos        ││ gtk          ││ windows      ││ (in core)  │
│ AppKit       ││ GTK 4        ││ Win32        ││ tests / CI │
└──────────────┘└──────────────┘└──────────────┘└────────────┘
```

## The one big idea

**Backends are thin.** The core owns the widget tree, all reactivity, and all
layout; a backend is a flat `WidgetId → native handle` map plus an event
loop. Communication is a small serializable-in-spirit protocol:

* `Mutation` (core → backend): create/destroy widgets, set props, set frames.
* `Event` (backend → core): clicked, text changed, resized, …

Consequences:

* Every platform lays out identically (same flexbox engine, same
  device-pixel edge snapping at each window's scale).
* A new backend is a bounded job, not a re-architecture: 20 widget kinds
  and a short list of mutations and events (see `docs/BACKEND_CONTRACT.md`),
  with `Capabilities` flags so features can land one at a time.
* The whole UI logic is testable without a display — the headless backend
  applies the same protocol to an in-memory tree and validates contract
  invariants on every batch.
* Containers are *virtual*: `Column`/`Row`/`Spacer` produce no native widget
  at all. Only leaf controls and `Scroll` viewports exist natively, so native
  trees stay flat and cheap.

## Reactivity (aluminium-core/src/reactive.rs)

SolidJS-style fine-grained signals, single-threaded (UI toolkits are
main-thread anyway):

* `signal(v) -> Signal<T>` — `Copy` handles; reads inside effects subscribe
  automatically.
* `memo(f)` — derived value with equality cutoff.
* `effect(f)` — side effect, re-runs on dependency change.
* Scopes own signals/effects created within them; disposing a scope tears
  everything down. The runtime uses scopes to make `Dyn` rebuilds leak-free.

Two granularities of dynamism:

* **Dynamic props** (`Text::dynamic(move || …)`) — one effect per prop,
  patches the native widget in place. No rebuild.
* **`Dyn` views** — the builder closure re-runs when its dependencies change;
  the old subtree (widgets, effects, nested signals) is disposed and rebuilt.
  `show(cond, view)` and `list(items, render)` are sugar over `Dyn`.

## Menus, dialogs and presentation (aluminium-core/src/view/presentation.rs)

App-level UI that is not a widget lives in `view/presentation.rs` and
`view/menu.rs`, behind a narrow `PresentationHost` trait the runtime
implements (emit a mutation, find a widget's window, check that a window is
open):

* **Menus** are lowered from the `MenuBar`/`Menu` builders to plain
  `NativeMenu` data with core-allocated item ids. The bar builder runs in an
  effect, so a signal it reads rebuilds the bar (with new ids); a reactive
  `enabled`/`checked` gets its own effect and sends `SetMenuItemState`
  instead. Each item's handler is kept by id, so `MenuAction` runs it only
  while the item is live and enabled.
* **Alerts and file dialogs** keep their one-shot callbacks by request id
  and drop them when the window closes, so a late completion finds nothing.
* **Animation** is one per batch: `with_animation` marks the batch it runs
  in, and `finish` puts one `Transaction` at the front of that batch, so
  every change in it animates. It does not flush or split the batch, so
  batching stays atomic. A second call with other parameters in the same
  batch is a bug (debug-asserted; the first is kept). A panic inside the
  closure takes the mark back. Reduced motion suppresses it in the core.
* **Teardown.** App closures removed or replaced while the core is
  borrowed (widget handlers on removal or reuse, timers, menu items, alert
  and dialog callbacks, context menus) are parked in one bin
  (`PresentationState::park`) and dropped as soon as the borrow is
  released, so their captures' `Drop` can touch the UI. A context menu's
  scope lives inside the scope that built its widget, so removing the
  widget disposes the menu's reactive state; each showing has an
  `opening` id so stale reports cannot reach a newer one. The app scope
  (menu bar, environment, pending alerts and owed completions) is torn
  down by `presentation::shutdown`, called from the runtime's teardown
  (`shutdown_app_state`, step 2): at quit, after a contained panic, or
  when the last `UiCore` clone drops, never on a clone. The bin is
  drained last (`release_deferred_drops`).
* **Requests a backend cannot answer** (alerts, file dialogs without the
  capability) are completed by the core itself when the outermost
  dispatch finishes, each in its window if that window is still open, so
  a callback runs at most once and never inside a handler.
* **Environment** is one app-wide signal, set from `EnvironmentChanged` and
  read with `use_environment()`.

## Layout (aluminium-core/src/layout.rs)

Flexbox via taffy, computed in the core:

* Leaf widgets get intrinsic sizes from a `TextMeasurer` the backend provides
  (platform text APIs), plus per-kind chrome insets.
* After each event, if anything layout-affecting changed, the core recomputes
  layout and emits `SetFrame` diffs (only frames that changed).
* Responsive design: `use_window_size()` (signal) and `use_breakpoint()`
  (memo over Compact/Medium/Expanded) — pair with `Dyn` to restructure UI on
  resize. Because breakpoints are memos, pixel-by-pixel resizes don't rebuild
  anything.

## TypeScript (aluminium-js, crates/alu)

TypeScript is a first-tier app language, not a binding afterthought:

* `alu run app.ts` type-strips with oxc, runs on
  QuickJS (`rquickjs`), and drives the same core as Rust apps.
* The `aluminium` TS module (embedded in the binary, typed by
  `packages/aluminium-ts/index.d.ts`) mirrors the Rust builder API:
  `signal`, `computed`, `effect`, `Column`, `Text(() => …)`, ….
* JS closures are held as persistent QuickJS references and invoked by the
  core's effects/handlers; the bridge lives entirely on the main thread.
* `alu run --headless app.ts` builds the app against the headless backend —
  TS apps get CI smoke tests on any platform.

## Mobile (aluminium-mobile)

The same protocol targets UIKit: `UILabel`/`UIButton`/`UITextField`/
`UISwitch`/`UISlider`/`UIStepper`/`UIScrollView`/`UITextView`/
`UIImageView`/`UIProgressView`/pop-up-`UIButton` controls under a
`UIViewController` whose view is the frame container. Reactive compute, responsive breakpoints, and the
touch-friendly control set carry over unchanged; `Breakpoint::Compact` is the
phone size class. Building requires an iOS toolchain (`aarch64-apple-ios`);
Android (JNI → `android.widget`) is scaffolded as a design doc. See
`crates/aluminium-mobile/README.md` for status.

## Crate map

| Crate                | Role |
|----------------------|------|
| `aluminium-core`     | Reactivity, views, layout, protocol, headless backend |
| `aluminium`          | Umbrella: re-exports core, picks the platform backend (`App::run()`) |
| `aluminium-macos`    | AppKit backend |
| `aluminium-apple-web` | Internal: the WebKit code the AppKit backend uses and the UIKit one will share |
| `aluminium-gtk`      | GTK 4 backend |
| `aluminium-windows`  | Win32 backend |
| `aluminium-mobile`   | UIKit backend scaffold (iOS), Android design |
| `aluminium-js`       | QuickJS host + oxc TS stripping + JS↔core bridge |
| `alu`                | CLI: `alu run app.ts [--headless]` |

## Design rules of thumb

* Anything platform-specific lives behind the protocol; if a feature can't be
  expressed as mutations + events, it doesn't go in core.
* Native look beats pixel-perfect consistency: we standardize *geometry* and
  *behavior*, and let each platform draw its own controls.
* Prefer widening the protocol (a new `Prop`, a new `WidgetKind`) over
  platform escape hatches.
