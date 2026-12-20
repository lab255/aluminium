# Aluminium design review

Date: 2026-12-10 · Reviewed at commit `0e449cc` on `main`.

**Amended 2026-12-12** at `4739d43` (tag `wave2-done`), after waves 0 to 2 merged. The owner added a requirement for a platform-default design system, a parameterised design kit and a platform-neutral information architecture. The design is in [`DESIGN_SYSTEM.md`](DESIGN_SYSTEM.md). This document's wave 3+ plan is re-planned to match: the ownership map, the phases marked *(amended)* or *(new)* in section 4, and section 5. Sections 1 to 3 and the specifications of phases already merged are unchanged and describe the code as it was reviewed.

**Amended 2026-12-13** at `3fb05a7` (tag `wave3-done`), after wave 3 merged. The owner asked for wave 4 to include widget galleries, sample applications and the design-system defaults that make them look good. Wave 4 is split in two. Wave 4a is the wave 4 already planned, plus five phases the coordinator wrote when it started (WS-1 D2, WS-2 C, WS-4 E, and WS-5 E and WS-6 E for wave 4b). Wave 4b adds WS-9 Phase D and pulls WS-11 Phase C forward from wave 5. The audit, token tables and app specifications behind the two new specs are in [`WAVE4B.md`](WAVE4B.md).

When the review started, `0e449cc` did not exist: its content was about 2.3k lines of uncommitted work on top of `2aef678`. Another session committed that work, unchanged, while the review ran. Every `file:line` reference below is valid against `0e449cc`.

**How this was reviewed.** All of `crates/`, `docs/`, `README.md`, `packages/` and the examples were read. `cargo test --workspace` passes (102 tests: 13 reactive unit tests, 70 core runtime tests, 15 JS end-to-end, 4 transpile). `cargo clippy` and `cargo fmt --check` are clean on macOS. `ALUMINIUM_HEADLESS=1 cargo run -p gallery-rs` exits 0. Two small probes were run outside the repo: a compile check that `Signal<T>` is `Send + Sync`, and a headless Swift script comparing the AppKit text measurer with `NSTextFieldCell`.

**What was not done.** No native GUI was launched. The Win32 and GTK backends were not compiled or executed (this is a macOS host), so every finding about them comes from reading the code. Where a claim rests on documented toolkit behaviour rather than a trace through this code, it is marked *(not executed)*.

**Path shorthand used in evidence.**

| Short | Full path |
|---|---|
| `core/` | `crates/aluminium-core/src/` |
| `appkit.rs`, `measure.rs` | `crates/aluminium-macos/src/` |
| `win32.rs` | `crates/aluminium-windows/src/win32.rs` |
| `linux.rs` | `crates/aluminium-gtk/src/linux.rs` |
| `ios.rs` | `crates/aluminium-mobile/src/ios.rs` |
| `engine.rs`, `descriptor.rs` | `crates/aluminium-js/src/` |
| `index.js`, `index.d.ts` | `packages/aluminium-ts/` |

---

## 1. Executive summary

Aluminium has a good core and one usable backend. The reactive runtime, reconciler, layout bridge and headless contract validator are careful, well tested and small enough to change safely. Everything outside that core is much earlier than the README suggests.

| Goal | Where it stands | Biggest gap |
|---|---|---|
| **1. First-class macOS, Windows, Linux** | macOS is a working beta for simple form UIs. Windows and GTK are unexecuted prototypes: CI compiles them and never runs them, and reading them turns up bugs that any first run would expose. | Windows: controls placed inside a `Surface` never deliver events, and `SecureInput` emits nothing. GTK: frames are applied as minimum sizes, not allocations. Both: font sizes are in different units from geometry. |
| **2. Apple-level polish; native widgets plus a theming engine** | Native widgets: yes, 16 kinds. Polish: no. The protocol has no accessibility, focus, keyboard, menu, tooltip, animation or pointer vocabulary, so no backend has those features. The macOS menu bar contains only Quit, so Cmd+C/V/X/A do nothing in text fields. Theming: there is none. Colours are raw 8-bit sRGB; "appearance" is a Light/Dark flag that only macOS reports. | A theming engine has to be designed from scratch, and intrinsic control sizes are AppKit constants baked into the core. |
| **3. Rust first; Node and Bun later** | The Rust builder API is pleasant but not stable: every public enum and struct is exhaustively matchable, so the last feature commit had to edit all five backends. The API is main-thread only, with no way to update UI from a background thread or a future. The TypeScript path works by walking live QuickJS objects into Rust builders, and keeps signal values in Rust as JSON strings. | There is no handle-based, closure-free surface a napi-rs or Bun FFI binding could wrap, and `Backend::run` takes over the calling thread with no wake mechanism. |

**The three decisions this review recommends** (detail in section 3):

1. **Native-first, with a themed tier chosen per subtree.** A control is native unless the app, a subtree scope, or the widget itself asks for the themed version. Themed controls are compositions of a few native primitives, written once in the core. Text editing, scrolling, menus, dialogs and window chrome are always native.
2. **On Windows, default most controls to the themed tier.** Win32 common controls cannot be made to look current, and the themed tier is needed anyway for goal 2. This avoids taking on WinUI 3 now.
3. **Add a second protocol seam on the app side.** A handle-based "tree ops" API (create node, set prop, insert child, events as data) sits between app code and the core, mirroring the existing `Mutation`/`Event` seam between core and backends. The Rust builders are reimplemented on it. JavaScript runs its own reactive graph and sends op batches, which is what makes Node, Bun and QuickJS all sit on one layer.

**What is good and should be preserved**

- Reactive runtime with scope ownership, ordered flush and re-entrancy guards (`core/reactive.rs:384-460`, `549-616`).
- Reconciler with positional and keyed reuse that refuses stale reuse when a prop disappears (`core/runtime.rs:861-953`, `1008-1064`).
- Unchanged-prop cutoff and controlled-input echo suppression (`core/runtime.rs:1286-1356`).
- The headless backend validates contract invariants on every batch: frames after creates, leaf-first destroys, no unknown ids (`core/headless.rs:113-329`).
- Backends keep borrows short and never re-enter `handle_event` (`appkit.rs:272-281`, `win32.rs:706-738`, `linux.rs:265-281`).
- AppKit text measurement matches `NSTextFieldCell` at normal widths (Swift probe).
- Win32 per-monitor DPI handling is mostly right (`win32.rs:362-367`, `3145-3210`).
- GTK close and quit semantics follow the contract (`linux.rs:553-565`).

---

## 2. Findings, ranked by severity

Severity: **Critical** blocks a stated goal or breaks basic function. **High** is a serious defect or a missing capability users will hit quickly. **Medium** is real but bounded. **Low** is listed briefly at the end.

### Critical

| ID | Finding | Evidence |
|---|---|---|
| C1 | **Windows and GTK backends have never been executed, and no backend crate has a single test.** CI builds the workspace, runs headless tests, and runs examples only with `ALUMINIUM_HEADLESS=1`. | `README.md:160-161`, `196-198`; `.github/workflows/ci.yml:39-71`; `grep -c '#\[test\]'` is 0 for every file under `aluminium-macos`, `-gtk`, `-windows`, `-mobile` |
| C2 | **Win32: a control whose parent is a `Surface` never delivers events.** `surface_proc` sends everything except `WM_PAINT` and `WM_CTLCOLORSTATIC` to `DefWindowProcW`. `WM_COMMAND`, `WM_NOTIFY` and `WM_HSCROLL` go to the immediate parent, and only the top-level and scroll-content procs call `control_message`. Buttons, checkboxes, selects, sliders and text inputs inside a Surface are dead. | `win32.rs:2741-2764`, `2902`, `2957`, `993` |
| C3 | **Win32: `SecureInput` emits neither `TextChanged` nor `Submitted`.** The `EN_CHANGE` arm matches only `TextInput \| TextArea`, and the Enter subclass is installed only for `TextInput`. | `win32.rs:3001-3002`, `1189` |
| C4 | **Win32: no comctl32 v6 activation.** There is no manifest, `build.rs` or activation context anywhere in the repo, so common controls load in the classic (pre-XP) style. Cue banners (placeholders) and marquee progress require v6 *(not executed)*. | no `*.manifest`, `*.rc` or `build.rs` outside `target/`; `win32.rs:1324-1337`, `1806-1832` |
| C5 | **GTK: frames are lower bounds, not allocations.** Widgets are placed with `GtkFixed.move_` plus `set_size_request`. GtkFixed gives each child the larger of the request and the widget's own minimum *(not executed)*. The core sizes controls from AppKit constants (24pt fields, text + 8pt buttons), which are below Adwaita minimums, so controls will overflow their frames and overlap. There is no path for GTK to tell the core. | `linux.rs:326-335`; `core/layout.rs:28-59`, `94-113` |
| C6 | **Font sizes are in different units from geometry on Windows and GTK.** Win32 creates fonts at `size × dpi / 72` while geometry uses `dpi / 96`. GTK passes the size as Pango points. Text renders about 33% larger relative to its frame than on macOS. On GTK, default-size text is also measured at 13 but drawn at the theme size, because no font attribute is applied unless the app sets one. | `win32.rs:540-542` vs `181-183`; `linux.rs:1383-1393`, `1463-1466`; `core/style.rs:143` |
| C7 | **The protocol has no vocabulary for accessibility, focus, keyboard, menus, alerts, tooltips, pointer input, animation, clipboard or drag and drop.** `Prop`, `Mutation` and `Event` contain none of these, so no backend can implement them. Consequences already visible: the macOS menu bar is the App menu with Quit only, so standard edit shortcuts do not reach text fields; on Windows there is no `IsDialogMessage`, so Tab does not move focus *(not executed)*. | `core/protocol.rs:235-293`, `344-418`, `424-485`; `appkit.rs:2055-2078`; `win32.rs:440-464` |
| C8 | **No binding surface, and the backend owns the thread.** The only app-side entry points are generic Rust builders with `impl Fn` closures. The element model is `pub(crate)` and the mount/patch functions are private. `Backend::run` blocks the calling thread until quit. There is no cross-thread wake in the core or any backend, so background threads and futures cannot update the UI even from Rust. | `core/view.rs:24`, `35`, `63`, `81`; `core/runtime.rs:682`, `1066`, `1195`, `1286`; `core/backend.rs:8-19`; `core/app.rs:94-99`; `docs/REACTIVITY.md:480-491` |

### High

| ID | Finding | Evidence |
|---|---|---|
| H1 | **No theming.** Colours are 8-bit sRGB values with no semantic or system colours, so nothing adapts to dark mode, accent colour or increased contrast. The gallery hard-codes grey for secondary text. AppKit detects dark mode by checking whether the appearance name contains "Dark". | `core/protocol.rs:197-213`; `appkit.rs:1927-1934`, `1947-1953`; `examples/gallery-rs/src/main.rs:114`, `123` |
| H2 | **Appearance is reported only on macOS.** Win32 and GTK never send `WindowAppearanceChanged` and treat `SetWindowAppearance` as a no-op. The core signal starts as `Light`, so `use_appearance()` is permanently Light there. Windows has no dark mode support at all. | `win32.rs:799-801`; `linux.rs:456-458`; `core/runtime.rs:341-346` |
| H3 | **The visual layer is macOS-only in practice.** Win32 `Surface`: corner radius and material are no-ops, alpha is discarded (a 5% black tint paints opaque black), click and hover are no-ops. GTK `Surface`: click, hover and material are no-ops. Both drop the window chrome options and stub file dialogs to "cancelled". SF Symbols render empty off Apple platforms, with no cross-platform icon story. | `win32.rs:190-192`, `1649-1659`, `746-756`, `817-826`; `linux.rs:1214-1225`, `284-292`, `478-482`; `core/protocol.rs:261-264` |
| H4 | **Intrinsic control metrics are AppKit constants in the core.** Button, field, select and checkbox insets and default sizes are hard-coded "by contract" for all platforms. This is the root cause of C5, and it drifts even on macOS: on the current OS `NSPopUpButton` fits at text + 48, against the core's + 32 (Swift probe). | `core/layout.rs:28-59`, `94-113` |
| H5 | **Text measurement violates its own contract for wrapping labels.** For min-content the core passes a 1pt wrap width and relies on the measurer to floor it at the longest word. The AppKit measurer passes the width straight through (probe: a three-word label measured at width 1 returns 1 × 400). The GTK measurer uses `WordChar` wrapping, which breaks words. Wrapping labels in rows get a near-zero minimum width and a huge minimum height. | `core/layout.rs:269-283`; `core/protocol.rs:510-514`; `measure.rs:122-143`; `linux.rs:1452`, `1475-1477` |
| H6 | **Frames are rounded per component to whole logical points.** `x`, `y`, `width` and `height` are rounded independently, which opens 1pt gaps or overlaps between siblings, and snaps to whole points even at 125–200% scale where device pixels are finer. The protocol carries no scale factor. Win32 then rounds each component again. | `core/runtime.rs:1403-1406`; `win32.rs:2147-2154` |
| H7 | **Native sibling order is not document order.** `Create` carries no position, and a keyed reorder emits no mutations. A row inserted mid-list is the last native sibling. Tab order on Win32 follows sibling order, and assistive technology order partly does everywhere. There is also no overlay or z-order concept: the contract says layouts never overlap. | `core/protocol.rs:369-374`; `core/runtime.rs:1003-1007`; `docs/BACKEND_CONTRACT.md:86-87` |
| H8 | **Window lifecycle is fixed at startup and cannot be vetoed.** Windows exist only if listed before `run`. A close request tears the window down unconditionally, so "unsaved changes?" is impossible. The app always quits when the last window closes. AppKit answers every terminate request with `TerminateCancel`, which tells logout and restart that the app refused. | `core/runtime.rs:302-308`, `582-604`; `appkit.rs:2743-2761` |
| H9 | **The public API cannot evolve without breaking.** `WidgetKind`, `Prop`, `Mutation`, `Event` and `Style` are exhaustively matchable with public fields; none is `#[non_exhaustive]`. `CreateWindow` is a ten-field struct variant. Commit `0e449cc` had to touch all five backends to add variants. | `core/protocol.rs:38`, `235`, `344`, `424`; `core/style.rs:85-110`; `core/app.rs:14-28`, `78-80` |
| H10 | **Panics are the error channel, and nothing contains them.** Public functions panic when called outside a build context; signal reads after scope disposal panic; taffy calls use `expect`. `batch` and `flush` do not restore their counters on unwind, so a caught panic leaves the reactive graph wedged. No backend callback uses `catch_unwind`, so a panicking handler unwinds into an `extern` frame and aborts. | `core/lib.rs:55-56`, `65-66`; `core/responsive.rs:45-48`; `core/reactive.rs:182`, `212`, `327-338`, `579-616`; no `catch_unwind` in any crate |
| H11 | **`Signal<T>` is `Send + Sync` but only works on its creating thread.** The marker is `PhantomData<fn() -> T>`. Moving a signal to another thread compiles, then indexes that thread's separate runtime: it panics with "signal read after its scope was disposed", or silently reads an unrelated signal if a key happens to collide. Confirmed with a compile-and-run probe. | `core/reactive.rs:97-110` |
| H12 | **The TypeScript bridge keeps the reactive graph in Rust and crosses the boundary on every read.** A JS signal is a handle to a Rust `Signal<String>` holding JSON; every `get()` is a `JSON.parse`, every `set()` a `JSON.stringify`. Reactive props and `Dyn` builders are JS closures the core calls synchronously. The descriptor walker is written against `rquickjs` types with no intermediate representation, so none of it is reusable for napi or Bun. | `engine.rs:89`, `385-416`; `index.js:11-28`; `descriptor.rs:20-56`, `137-141`, `379-396` |
| H13 | **The TypeScript path cannot fail CI and has no event loop.** A root builder that throws produces an empty `Column` and exit code 0, and the headless backend only applies the first batch. There is no `setTimeout`, `fetch` or `console`. `index.d.ts` is never type-checked against the examples. The whole visual layer (Surface, materials, SecureInput, appearance, timers, file dialogs, symbols, window chrome) is missing from TypeScript. | `descriptor.rs:22-33`; `core/headless.rs:621-639`; `.github/workflows/ci.yml:62-71`; `engine.rs:180-195`; `docs/TYPESCRIPT.md:158-165` |
| H14 | **The iOS backend no longer compiles against the protocol** (by inspection; the iOS target is not installed here). Its `match mutation` lacks `SetWindowAppearance`, `StartTimer` and `StopTimer`; its `match kind` lacks `Surface` and `SecureInput`; neither has a wildcard arm. The CI step that checks it should be failing. | `ios.rs:498-561`, `613-859`; `core/protocol.rs:399-409`; `.github/workflows/ci.yml:76-82` |
| H15 | **macOS input and timing defects.** Timers are scheduled in the default run-loop mode only, so ticks stop during live resize, menu tracking and modal panels. Programmatic `SetProp(Text)` has no marked-text guard, so a controlled input that transforms its value can clobber an in-progress IME composition. Text fields replace their cell without `setScrollable`, and the replaced cell reports `isScrollable = false` (probe), so long text will not scroll with the caret *(effect not observed in a running app)*. A clickable `Surface` is mouse-only with no accessibility role. | `appkit.rs:513-531`, `1421-1430`, `2142-2161`, `2277-2302` |
| H16 | **The widget catalog is too small for real applications.** There are 16 kinds and no virtualized list or table, tabs, split view, toolbar, popover, menu, search field, segmented control, date or colour picker. `Scroll` is vertical only. Images load from a path relative to the working directory, which cannot survive packaging. | `core/protocol.rs:38-95`, `257-260`; `core/layout.rs:203-207`; `examples/gallery-rs/src/main.rs:45-48` |

### Medium

| ID | Finding | Evidence |
|---|---|---|
| M1 | **CI lints only on Linux**, where the AppKit and Win32 backends compile as stubs, so that code is never linted in CI. There is no MSRV job despite `rust-version = "1.95"`, no doc build, and two unused workspace dependencies warn on every build. | `.github/workflows/ci.yml:84-105`; `Cargo.toml:11`, `19`, `27` |
| M2 | **Radio rows are placed against the contract on Win32 and GTK.** Both divide the frame height evenly; the contract requires natural-height rows at a fixed pitch, top-aligned. | `win32.rs:1955-1986`; `linux.rs:1309-1317`; `docs/BACKEND_CONTRACT.md:164-172` |
| M3 | **`NumberInput` formatting and parsing.** AppKit parses with Rust `f64::parse`, so a locale decimal comma silently reverts. AppKit and Win32 print the raw double, so stepping by 0.1 shows `0.30000000000000004`. GTK never sets the spin button's update policy and fixes digits at 0 or 2 *(not executed)*. | `appkit.rs:1270-1272`, `2629`; `win32.rs:2037`, `2098`; `linux.rs:826-833`, `1187` |
| M4 | **Performance traps.** AppKit: the measure cache keys on every distinct wrap width, so live resize fills it until a wholesale clear, and a `String` is allocated per lookup. GTK: one display-wide `CssProvider` per Surface, reloaded on every prop change. Win32: images are re-decoded from disk on every size change. All backends decode images synchronously on the main thread. The core walks the whole tree twice per relayout. | `measure.rs:98-118`; `linux.rs:726-730`, `1243-1247`; `win32.rs:2159-2163`; `core/runtime.rs:1488-1520`, `1533-1578` |
| M5 | **Win32 flicker and input details.** The top-level window lacks `WS_CLIPCHILDREN`, every frame change is an individual repainting `MoveWindow`, programmatic text resets the caret to 0, and small precision-touchpad wheel deltas are dropped by integer division. | `win32.rs:870`, `2147-2154`, `1664-1674`, `3262` |
| M6 | **GTK desktop integration.** The application has no id and is `NON_UNIQUE`, so there is no `.desktop` match for icon, dock grouping or portal identity. libadwaita is not used, so apps get the legacy GTK look on GNOME. `SecureInput` is a `GtkEntry` with visibility off rather than `GtkPasswordEntry`. | `linux.rs:212-220`, `646-648`; `crates/aluminium-gtk/Cargo.toml` |
| M7 | **Rust API inconsistencies.** Reactive variants are named three ways (`Text::dynamic`, `dynamic_color`, `background_dynamic`). `enabled` only accepts a closure. `children` requires `Item = View` rather than `impl Into<View>`. There is `width_percent` but no `height_percent`. Weight is a `bold` flag. `Select` binds by index. `Dim::Px` means logical points. Event handlers receive no modifiers or click count. Edges are left/right with no leading/trailing, and `TextAlign::End` is hard-coded to right on AppKit, so right-to-left layouts are not expressible. | `core/view.rs:145`, `212`, `305`, `403`, `434`, `506`; `core/style.rs:14-29`; `appkit.rs:1582` |
| M8 | **Timer ticks have no window context.** `set_window_appearance()` and the file dialog functions panic if called from a tick, and the workaround is a second API. | `core/runtime.rs:407`, `169-185`; `core/lib.rs:60-76` |
| M9 | **Docs have drifted.** The README and architecture doc still say "~10 mutations, ~8 events" and "fourteen kinds" (actual: 13, 13 and 16). The prop table that is "the source of truth" omits `Surface` and `SecureInput`. New material is appended as trailing sections rather than integrated. | `README.md:134`, `153`, `212-220`; `docs/ARCHITECTURE.md:44`; `core/protocol.rs:217-232`; `docs/BACKEND_CONTRACT.md:288` |
| M10 | **The iOS scaffold duplicates the AppKit backend's structure with no shared code** and has never rendered a frame. Every protocol change must be ported to it blind. | `ios.rs` (2013 lines); `crates/aluminium-mobile/README.md:10` |

### Low

- `s.with(|_| s.set(..))` on the same signal panics with a `RefCell` borrow error (`core/reactive.rs:177-222`; confirmed by probe).
- A missing `set_measurer` call silently falls back to the heuristic measurer (`core/runtime.rs:280`).
- AppKit: `Surface` clips its children only after a `CornerRadius` prop arrives (`appkit.rs:1781-1787`); every window is centred with no frame autosave (`appkit.rs:664`); `app.activate()` is macOS 14+ with no availability guard (`appkit.rs:128`); the `appearances` map is never pruned on close; `block2` is an unused dependency.
- Win32: `WM_QUIT` is left in the queue (`win32.rs:441`, `797`); font caches are unbounded per distinct size; per-window timer cleanup is dead code (`win32.rs:2258`).
- GTK: `check_button_label` walks private children of `GtkCheckButton` (`linux.rs:1419-1428`); `run` always returns `Ok` (`linux.rs:258-259`).
- JS: effects created outside a build scope are never disposed (`index.js:44-46`); stack traces have no source maps (`crates/aluminium-js/src/transpile.rs:74`); only `aluminium`, relative and absolute imports resolve (`engine.rs:545-566`).

---

## 3. Target architecture

### 3.1 Native versus themed: the policy

**Recommendation: native-first, with a themed tier selected per subtree and resolved per widget.**

Every control has two possible renderings:

- **Native tier.** The platform's own control, as today. Theme tokens affect only what the platform lets an app change without ceasing to look native: accent colour, control size, light/dark, button role, and the fonts and colours of labels.
- **Themed tier.** A composition of a few native primitives (`Surface`, `Label`, `Image`, a vector `Shape`) driven by pointer, focus and key events, styled entirely by theme tokens, and identical on every platform. Each themed control is written once, in the core.

The tier for a given widget resolves in this order:

1. An explicit setting on the widget (`.control_style(ControlStyle::Themed)`).
2. The nearest enclosing `ThemeScope`.
3. The app's theme.
4. `ControlStyle::Auto`.

`Auto` picks per platform and per kind, according to whether the native control meets the quality bar:

| Kind | macOS (AppKit) | Linux (GTK 4) | Windows (Win32) |
|---|---|---|---|
| Label, Image, Divider | native | native | native |
| TextInput, SecureInput, TextArea | native | native | native editor inside themed chrome |
| Button, Checkbox, Switch, RadioGroup, Slider, ProgressBar, NumberInput | native | native | **themed** |
| Select | native | native | themed face, native popup menu |
| Scroll, menus, dialogs, tooltips, window chrome | native | native | native |

**Always native, in both tiers:** text editing and the IME, scroll physics, menus and context menus, alerts and file panels, tooltips, window chrome, drag and drop, and the accessibility tree. These are where a drawn imitation is most noticeable and most expensive to get right.

**Why this shape.**

- *Per-app only* forces all-or-nothing. A branded app still wants native text fields and menus, and a mostly native app may want one branded pane.
- *Per-widget only* gives no coherent default and makes every call site carry the decision.
- *Subtree scope with per-widget override* is how design systems are actually applied, and it matches how SwiftUI treats button style and control size as environment values. An app can set one line at the root, carve out a subtree, or override a single control.
- *Composing themed controls from native primitives rather than adding a custom renderer* keeps the project's premise intact. Text is still platform text, layers are still the platform compositor, and accessibility is still the platform tree. A themed button is exposed as a button to VoiceOver, UI Automation and AT-SPI because its `Surface` carries a role, label and actions.
- *Windows defaults to themed* because comctl32 v6 gives Windows 7-era visuals with no toggle switch, no supported dark mode for common controls, and opaque rectangular child windows that cannot be rounded or blended (C4, H3). Microsoft's own current apps draw their controls. The themed tier with a Fluent-flavoured token preset is the shortest route to a current-looking Windows app, and it is work goal 2 requires anyway.

**What the themed tier requires from each backend** (the "primitive contract", added by WS-1 Phase C):

- `Surface`: background, border, per-corner radius, shadow, opacity, clipping.
- `Shape`: a small vector path with fill and stroke (checkmark, chevron, radio dot, slider thumb).
- Pointer events on a `Surface`: down, move, up, cancel, with capture during a drag.
- Focusable `Surface` with key events.
- Accessibility role, label, value and actions on a `Surface`.
- Implicit transitions on frame and prop changes, honouring reduced motion.

### 3.2 Theming engine

**Tokens.** A `Theme` is plain data in five groups:

| Group | Contents |
|---|---|
| Colour | Semantic roles: `label`, `secondary_label`, `tertiary_label`, `accent`, `on_accent`, `window_background`, `control_background`, `elevated_background`, `separator`, `fill_hover`, `fill_pressed`, `fill_disabled`, `focus_ring`, `danger`, `warning`, `success`. |
| Type | Named text roles (`LargeTitle`, `Title1`–`3`, `Headline`, `Body`, `Callout`, `Footnote`, `Caption`), each a family, size, weight and line height. |
| Metrics | Spacing scale, corner radii, border widths, control heights per `ControlSize`, focus ring width and offset. |
| Motion | Durations and easing curves; collapsed to zero under reduced motion. |
| Components | Per-control style tables for the themed tier: background, foreground, border, radius, padding and shadow for each state (rest, hover, pressed, focused, disabled, selected) and each variant. |

**Colour values.** User-facing code takes `impl Into<Color>`:

```rust
pub enum Color {
    Rgba(Rgba),
    Token(ColorToken),               // resolved through the current theme
    System(SystemColor),             // the platform's own dynamic colour
    Adaptive { light: Rgba, dark: Rgba },
}
```

The backend protocol carries a narrower `ColorValue { Rgba(Rgba), System(SystemColor) }`. System colours pass through to the backend unresolved, so on macOS a label on a glass material stays vibrancy-aware and follows increased contrast and accent changes. Tokens and adaptive pairs resolve to `Rgba` in the core, reactively, and re-resolve when the theme or the window's appearance changes. Existing `Rgba` call sites keep compiling through `From<Rgba>`.

**Platform-adaptive defaults.** The default theme is `Theme::system()`: every token maps to a system colour, the type scale starts from the platform body font, and metrics come from the platform. A themed control beside a native one therefore matches by default. `Theme::aluminium()` is the consistent cross-platform look, with light and dark variants. A Fluent-flavoured preset backs `Auto` on Windows.

**Metrics come from the backend, not from core constants.** A `PlatformMetrics` trait replaces the hard-coded tables in `layout.rs`:

```rust
pub trait PlatformMetrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics;
    fn body_font(&self) -> TextStyle;
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba;
}
```

Native-tier controls are sized from what the platform reports (`fittingSize` on AppKit, `measure()` on GTK, DPI-scaled system metrics on Win32). Themed-tier controls are sized from theme metrics. The current constants become `DefaultMetrics`, used by the headless backend so existing tests do not move. This fixes H4 and removes the cause of C5.

**Font units.** The contract states that font sizes are in the same logical units as geometry. Backends convert: AppKit points as is, Win32 `size × dpi / 96` pixels, GTK absolute size in pixels. An unset size means the platform body size from `PlatformMetrics`, and the backend always applies the font the core measured with.

**Per-widget styling.** Variants are expressed semantically and mapped per tier:

| API | Native tier | Themed tier |
|---|---|---|
| `Button::role(Default \| Cancel \| Destructive)` | AppKit key equivalent and `hasDestructiveAction`; GTK `suggested-action` / `destructive-action`; Win32 `BS_DEFPUSHBUTTON` | component style variant |
| `.button_style(Bordered \| Prominent \| Plain \| Link)` | AppKit bezel style and tint; GTK CSS classes | component style variant |
| `.control_size(Small \| Regular \| Large)` | `NSControlSize`; GTK CSS classes; no-op on Win32 | metrics lookup |
| `Text::style(TextRole::Title2)` | platform font for the role | type scale lookup |

**How it reaches the tree without changing the runtime.** Theme and control style are reactive context values stored on reactive scopes and found through the parent chain (`provide_context` / `use_context`). Because a `Dyn` rebuild runs inside a scope parented to its owner (`core/runtime.rs:767-771`), context survives rebuilds without the thread-local juggling the window and appearance signals need today. A builder method that takes a token pushes a reactive prop closure that reads the theme. Tier dispatch happens in `impl From<Button> for View`, which runs at build time where the context is available: it returns either the native element or the themed composite.

### 3.3 The binding and FFI boundary

**Today** there is one seam, between the core and backends: `UiCore::init` and `handle_event(Event) -> Vec<Mutation>`. It is plain data and non-blocking, and it is the best-designed part of the system. The app side has no equivalent.

**Target: a second seam of the same kind on the app side.**

```
 Rust app                     JS app (Node / Bun / QuickJS)
   │ builders + signals         │ JS signals + builders + reconciler
   ▼                            ▼
 ┌──────────────────────────────────────────────┐
 │ Tree ops: Op batches in, AppEvents out       │  new seam, plain data, NodeId handles
 ├──────────────────────────────────────────────┤
 │ aluminium-core: tree, layout, theme, runtime │
 ├──────────────────────────────────────────────┤
 │ Mutation batches out, Events in              │  existing seam, WidgetId handles
 └──────────────────────────────────────────────┘
   AppKit      GTK 4      Win32      headless
```

**The tree-ops API** (`aluminium_core::tree`):

```rust
pub struct NodeId(pub u64);            // allocated by the client, never reused

#[non_exhaustive]
pub enum Op {
    CreateNode  { id: NodeId, kind: NodeKind },
    SetProp     { id: NodeId, prop: Prop },
    SetStyle    { id: NodeId, style: Style },
    InsertChild { parent: NodeId, child: NodeId, before: Option<NodeId> },
    RemoveNode  { id: NodeId },
    Listen      { id: NodeId, events: EventMask },
    OpenWindow  { window: WindowId, options: WindowOptions, root: NodeId },
    CloseWindow { window: WindowId },
    StartTimer  { id: u64, ms: u64, repeat: bool },
    StopTimer   { id: u64 },
    // dialogs, menus, focus requests ...
}

#[non_exhaustive]
pub enum AppEvent {
    Node   { id: NodeId, seq: u64, kind: NodeEventKind },   // Clicked, TextChanged(String), ...
    Window { window: WindowId, kind: WindowEventKind },
    Timer  { id: u64 },
    // dialog results, menu actions ...
}
```

Properties that matter:

- **Client-allocated ids.** A client can build a whole batch without a round trip, which is what makes an asynchronous or off-thread client possible.
- **No closures and no thread-locals.** Handlers are an event mask; events come back as data. The ambient "current window" state stays in the Rust sugar layer.
- **Errors, not panics.** `apply(&[Op]) -> Result<(), OpError>`.
- **Serializable.** `serde` derives behind a feature, stable numeric tags, a compact binary encoding, and a `PROTOCOL_VERSION` constant. The same encoding serves the C ABI, record and replay in tests, and future devtools.
- **The Rust builders, `Dyn`, `list` and `list_keyed` are reimplemented as a client of this API.** Parity between languages becomes structural rather than hand-copied.

**Where the reactive graph lives.** In the app's own language. Rust apps keep the Rust signals. JavaScript apps get a small signals runtime in the JS package, with real object identity and no JSON, whose effects emit ops. This removes the synchronous Rust-to-JS calls that H12 describes, and it is the prerequisite for everything below.

**Threading and the event loop.** AppKit requires the process main thread. Node and Bun also run JavaScript on the main thread. Two models were considered:

| Model | How it works | Assessment |
|---|---|---|
| **Worker (recommended)** | The main thread calls a blocking `run()` and becomes the UI thread. App code runs in a Worker with a full event loop. Ops are posted through a thread-safe queue that wakes the native loop; events return through a thread-safe callback. | Works on stock Node and Bun with no loop integration. The UI stays responsive when JavaScript is busy. Costs one hop of latency, and handlers cannot synchronously veto. This is React Native's architecture. |
| Same-thread pump | The native loop runs on the main thread and pumps libuv from it. | Node-only, platform-specific, fragile. Keep as a possible later optimisation. |

The worker model needs three things from the core, all of which Rust apps need too:

1. **A wake.** `UiCore::set_waker(Arc<dyn Fn() + Send + Sync>)` supplied by the backend, and an `Event::Wake` that makes the core drain its queue.
2. **`UiHandle: Clone + Send + Sync`** with `post_ops` and `run_on_ui`. This also gives Rust background threads and futures a way to update the UI (C8).
3. **Sequenced text input.** Text events carry a sequence number and text writes echo the last one seen; the core drops stale writes. This extends the echo suppression already at `core/runtime.rs:1298-1306`.

**Packaging.**

| Layer | Crate or package | Role |
|---|---|---|
| C ABI | `aluminium-capi` (new) | About ten `extern "C"` functions over opaque handles and byte buffers: create, run, post ops, wake, version, capabilities. Panics become error codes. |
| Node | `aluminium-node` (new, napi-rs) | Thin adapter: `run`, `postOps(Buffer)`, thread-safe event callback. |
| Bun | `packages/aluminium-bun` (new) | `bun:ffi` over the C ABI. |
| QuickJS | `aluminium-js` (existing, reworked) | Same JS package with an in-process host. Keeps `alu run` as a zero-install runner and a deterministic CI target. |
| JS | `packages/aluminium-ts` | Signals, builders and reconciler shared by all three hosts behind one `Host` interface. Types generated from a schema the core exports, so the JS surface cannot drift from the Rust one. |

### 3.4 Protocol evolution rules

1. Every protocol enum and struct is `#[non_exhaustive]`. Backends have a wildcard arm that logs once in debug builds.
2. A backend declares what it supports through `Capabilities`. The core and apps can query it, and tests assert it. "Unsupported" becomes visible, replacing the silent no-op arms that hide H2 and H3 today.
3. Native sibling order equals document order. `Create` carries `before: Option<WidgetId>` and a `Reorder` mutation exists.
4. Frames are snapped to device pixels by rounding edges, at the window's scale factor, which the backend reports.
5. Nothing lands in the protocol without a headless reference implementation, a contract paragraph and a test.

### 3.5 Testing strategy

| Tier | What it checks | Runs on |
|---|---|---|
| 0. Headless (exists) | Runtime logic and contract invariants | every OS, every PR |
| 0+. Headless, extended | Golden mutation streams per example; layout snapshots; property tests where a random sequence of rebuilds must leave the same native tree as a fresh mount | every OS, every PR |
| 1. Native conformance | The same scripted scenarios run against a real backend through a test driver that pumps the loop, performs native actions and reads native state back; results compared with headless | macOS runner; Linux under Xvfb; Windows runner |
| 2. Accessibility snapshots | A text dump of the platform accessibility tree for the gallery, compared with the headless tree | same |
| 3. Visual snapshots | Window captures of the gallery in light and dark, at 1× and 2×, against per-OS-version baselines with a perceptual threshold. Report-only at first, then gating | pinned runner images |

Supporting CI changes: clippy and fmt on all three operating systems, an MSRV job, a doc build, a TypeScript type-check job, and native smoke runs using a self-quit hook.

---

## 4. Workstream plan

Eleven workstreams: the original eight, plus WS-9, WS-10 and WS-11 added by the 2026-12-12 amendment. Several have phases; **each phase is one hand-off unit sized for one agent session**. Sizes: **S** under half a session, **M** one focused session, **L** a full session at the limit of what one strong agent can finish.

### 4.0 Rules for every workstream

Give these to every agent along with its section.

1. **Base.** Branch from the commit that contains WS-1 Phase A (tag `ws-base`). Use a separate worktree and a branch named `ws/<id>-<slug>`.
2. **Ownership.** Edit only the files your section lists as owned. If you need a change in a file you do not own, do not make it: code against a local shim and list the request under "Cross-workstream requests" in your PR description.
3. **Gate.** Before claiming done, all of these pass: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`; every Rust example under `ALUMINIUM_HEADLESS=1`.
4. **Evidence.** Each acceptance criterion is demonstrated by a test or a CI job. Windows and GTK code must have been executed, in CI or on a native machine, before it is reported as working. If you could not run something, say so.
5. **Protocol variants.** Handle every variant your phase covers explicitly. Anything you do not support must be reported through `Capabilities`, never silently ignored.
6. **Do not weaken, skip or delete existing tests** to make a change pass.
7. **Read first:** this document's sections 2 and 3, `docs/BACKEND_CONTRACT.md`, and `crates/aluminium-core/src/protocol.rs`.

Added for wave 3 onwards:

8. **Base for wave 3.** WS-9 Phase A is branched from `wave2-done`. Every other wave 3 phase is branched from the commit that contains it (tag `ds-base`). The three backend Phase Cs and WS-8 Phase B do not depend on it: they may start from `wave2-done` and rebase onto `ds-base` when it exists.
9. **Also read** `docs/design/DESIGN_SYSTEM.md`: sections 2 and 6 for everyone, section 5 for WS-1, WS-10 and the backends, section 9 for WS-7 and WS-11.
10. **Components are data-shaped.** A themed control, layout primitive or semantic component is defined by a plain-data props struct, named slots and events. Its constructor takes no closures other than event handlers and slot content. This is what lets WS-3 Phase B expose it to bindings without a rewrite (`DESIGN_SYSTEM.md` §2.5).
11. **No literals above the primitives.** Code under `components/**`, `controls/**` and, from wave 4, `examples/**` takes spacing, sizes, fonts and colours from tokens and metrics. A numeric or `Rgba` literal there needs a comment saying why no token fits.
12. **Follow-ups.** Tasks marked *(backlog)* come from the coordinator's `wave2-followups.md`. Confirm each is still open before starting it, and say in the PR which were already done.

Added for wave 4b:

13. **Base for wave 4b.** Branch from `main` once it contains WS-10 Phase B's public API. WS-9 Phase D and the WS-11 Phase C agents run in parallel: the apps code against the values on `main` and pick up WS-9 Phase D's tokens when it merges, with no source change beyond the token names listed in `WAVE4B.md` §2.2.
14. **Also read** `docs/design/WAVE4B.md`: §1 and §2 for WS-9 Phase D, §3 for WS-11 Phase C, §4 for anyone in wave 4a.
15. **Recalled values are confirmed, not trusted.** A platform value in `WAVE4B.md` §2 marked *confirm* is implemented as written and listed in the PR with what it was checked against (a backend metric test, a measurement, or a side-by-side capture). If the check disagrees, the measured value wins and the PR says so.

Added for wave 5 (owner's decision, 2026-12-15):

16. **Sane defaults, with an explicit typed override.** Every behaviour the toolkit chooses for the app has a default that is right for most apps, and a typed way for the app to choose otherwise (an enum or a builder method, not a string or an environment variable). A default holds fully: in every window, by mouse, keyboard and accessibility, on every backend. A platform that cannot honour an override says so through `Capabilities`, with a documented fallback. A phase that adds or changes a behaviour without an override adds one, or lists the gap in its PR. `AlertBehavior` and `WindowActivation` are the pattern.

### Ownership map

| Area | Wave 0 | Wave 1 | Wave 2 | Wave 3+ |
|---|---|---|---|---|
| `core/protocol.rs`, `backend.rs`, `headless.rs`, `inspect.rs`, `app.rs`, `lib.rs`, `view/**` | WS-1 | WS-1 | WS-1 | WS-1 |
| `core/runtime/**` | WS-1 | WS-1 | **WS-3** | WS-3 |
| `core/reactive.rs` | WS-1 | **WS-2** | **WS-3** | WS-3 |
| `core/theme/**`, `style.rs`, `layout.rs`, `metrics.rs`, `controls/**` | — | WS-2 | WS-2 | WS-2 |
| `core/tree/**`, `handle.rs`, `timer.rs` | — | — | WS-3 | WS-3 |
| `crates/aluminium-macos/**` | WS-1 (arms only) | WS-4 | WS-4 | WS-4 |
| `crates/aluminium-windows/**` | WS-1 (arms only) | WS-5 | WS-5 | WS-5 |
| `crates/aluminium-gtk/**` | WS-1 (arms only) | WS-6 | WS-6 | WS-6 |
| `.github/**`, `crates/aluminium-testkit/**`, `docs/TESTING.md` | — | WS-7 | WS-7 | WS-7 |
| `crates/aluminium-js/**`, `crates/alu/**`, `packages/**`, `examples/*.ts`, `crates/aluminium-capi/**`, `crates/aluminium-node/**` | — | WS-8 | — | WS-8 |

**Ownership from wave 3 (amended 2026-12-12).** Paths are under `crates/aluminium-core/src/` unless they start with a crate or top-level directory. Rows not listed here keep the owner in the table above.

| Area | Wave 3a | Wave 3b | Wave 4a | Wave 4b | Wave 5 |
|---|---|---|---|---|---|
| `theme/**` except `theme/components.rs`; `docs/THEMING.md` | WS-9 A | WS-9 C | — | WS-9 D | WS-9 |
| `theme/components.rs` (new, split out in 3a); `controls/**` | WS-9 A (the split only) | WS-2 B | WS-2 C | WS-2 (WS-9 D: token swaps in `group` and `list` only, by exception) | WS-2 |
| `style.rs`, `layout.rs`, `metrics.rs`, `responsive.rs`, `components/layout/**` (new), `docs/LAYOUT_AND_STYLE.md` | WS-9 A | WS-9 B | — | WS-9 D | WS-9 |
| `protocol.rs`, `backend.rs`, `headless.rs`, `inspect.rs`, `app.rs`, `view/**`, `crates/aluminium/**` | WS-1 | WS-1 D | WS-1 D2 | WS-1 | WS-1 |
| `components/content/**` (new), `docs/COMPONENTS.md` (new) | — | WS-10 A | WS-10 B | WS-10 | WS-10 |
| `components/shell/**` (new) | — | — | WS-10 B | WS-10 | WS-10 |
| `components/mod.rs`, `tree/composite/**` (new) | WS-9 A (`mod.rs`) | — | WS-3 B | WS-3 | WS-3 |
| `examples/{counter,temperature,colors,calc,tictactoe,todo,crud}-rs/**`, `docs/EXAMPLES.md` | — | WS-11 A | WS-11 B | WS-11 C (`docs/EXAMPLES.md`: one section per agent) | WS-11 |
| `examples/gallery-rs/**` | — | WS-11 A | — | WS-11 C1 | WS-11 |
| `examples/showcase-notes/**` (new) | — | — | — | WS-11 C2 | WS-11 |
| `examples/showcase-settings/**`, `examples/showcase-companion/**` (both new) | — | — | — | WS-11 C3 | WS-11 |
| `examples/theme-rs/**` | — | WS-11 A | — | WS-11 C4 | WS-11 |
| `crates/aluminium-macos/**`: new modules for the Appliance kinds | — | — | WS-4 E | WS-4 | WS-4 |
| `crates/aluminium-windows/**`, `crates/aluminium-gtk/**`: new modules for the Appliance kinds | — | — | — | WS-5 E, WS-6 E | WS-5, WS-6 |
| `tests/visual/**`, `docs/design/screens/**`, `docs/design/reviews/**` | — | WS-7 C | WS-7 D | WS-7 D continues; WS-11 C adds one scene file per app | WS-7 E |
| `docs/design/*.md`, `docs/design/screens/wave3/**` | design lead | design lead | design lead | design lead | design lead |
| `crates/aluminium-testkit/tests/snapshots/**` | generated | generated | generated | generated | generated |

Snapshot files are generated (`ALUMINIUM_BLESS=1`). Whoever merges second re-blesses and lists the changed files in the PR.

| Files | Who | Rule |
|---|---|---|
| `theme/components.rs` | WS-9 C and WS-10 A need new container styles (`group`, `list_row`, `banner`, …); WS-2 B owns the file | They request them from WS-2 B and code against a local default until it merges. |
| `view/**` | WS-1 D adds builders for the new protocol; WS-2 B adds tier dispatch | Different files (`view/chrome.rs` is new); WS-1 D lands first if both touch `view/mod.rs`. |
| `tree/**`, `runtime/**` | WS-9 A makes the app's root view fill the window (two lines in `runtime/windows.rs`) | One-off exception in the serial wave, as in wave 0. |
| `components/content/**` | WS-10 B replaces WS-10 A's styled group background with `SurfaceRole` | WS-10 owns both; done in wave 4. |
| `.github/workflows/ci.yml` | WS-11 needs the `no_literals` lint and new example crates in the smoke list | WS-11 supplies a test in the test kit and a list; WS-7 wires them. |
| `crates/aluminium-macos/**` | WS-4 D and WS-4 E work in the crate at the same time (wave 4a) | WS-4 E keeps to new modules; both keep shared dispatch arms minimal and merge `main` often. |
| `runtime/**` | WS-1 D2 adds `App::on_start`; WS-9 D needs a window's background applied from the theme | WS-1 D2's edit is approved and flagged to WS-3 B. For WS-9 D, WS-3 B applies `Theme::window_background`, or the coordinator grants a one-off exception as in wave 3a. |
| `view/containers.rs` | WS-9 D needs `Surface::corner_radius` and `border_width` to take a `Length` | WS-1 D2 makes the two-signature change, or WS-9 D does by exception. |
| `theme/components.rs` | WS-9 D adds `GroupBorder` and `RadiusGroup`; the `group` and `list` styles must use them | WS-2 C switches `group` to `GroupBackground` now; WS-9 D makes the token swap after WS-2 C merges. |
| `Cargo.toml` (workspace members), `docs/EXAMPLES.md` | Four WS-11 C agents each add a crate and a section | Each adds one line and one section; whoever merges second resolves the trivial conflict. |

**Known overlaps and who lands first** (waves 0 to 2)

| Files | Who | Rule |
|---|---|---|
| `core/view/**` | WS-1 Phase B adds builder methods; WS-2 Phase A widens colour parameters to `impl Into<Color>` | WS-1 Phase B lands first; WS-2 Phase A rebases. Edits are in different lines. |
| `core/runtime/mod.rs` | WS-2 Phase A adds one field and one setter for `PlatformMetrics` | WS-1 Phase B lands first; WS-2 Phase A rebases. |
| `core/runtime/events.rs` | WS-3 Phase A restructures dispatch; WS-1 Phase C adds event arms | WS-3 Phase A lands first; WS-1 Phase C rebases. |
| `core/view/**` | WS-2 Phase B adds tier dispatch in `From<…> for View` | Lands after WS-1 Phase C. |
| `.github/workflows/ci.yml` | WS-8 Phase A needs a type-check job | WS-8 delivers an `npm run typecheck` script; WS-7 wires it. |

---

### WS-1 — Protocol and interaction contract

**Goal.** Give the protocol the vocabulary that polish requires, make it evolvable, and keep the headless backend as its reference implementation.

**Owns.** `crates/aluminium-core/src/{protocol.rs, backend.rs, headless.rs, inspect.rs, app.rs, lib.rs, error.rs}`, `src/view/**`, `tests/**`, `docs/BACKEND_CONTRACT.md`, `docs/WIDGETS.md`, `docs/ARCHITECTURE.md`, `README.md`, `crates/aluminium/**`. Also `src/runtime/**` in waves 0 and 1 (WS-3 takes it from wave 2) and `src/reactive.rs` in wave 0 only.

#### Phase A — Foundation (wave 0, alone, size M)

Mechanical changes that let everything else run in parallel. **No behaviour change.**

Tasks:

1. Add `#[non_exhaustive]` to `WidgetKind`, `Prop`, `Mutation`, `Event`, `Material`, `WindowBackground`, `WindowAppearance`, `Appearance`, `FontFamily`, `ImageFit`, `FileDialogKind`, `NativeParent`, `AluError`, and to the structs `Style`, `Window` and `FileDialogOptions`. Add a wildcard arm to every `match` on them in all four backend crates. The arm logs once in debug builds and otherwise does nothing.
2. Make `aluminium-mobile` compile again by adding the missing arms as no-ops (H14). Verify with `cargo check --target aarch64-apple-ios -p aluminium-mobile`.
3. Add type definitions only, with no emitters: `ColorValue { Rgba, System(SystemColor) }`, `SystemColor`, `ControlSize`, and `Capabilities` (a `#[non_exhaustive]` struct of booleans, all false by default) with `UiCore::set_capabilities` and a public getter.
4. Change the colour-carrying props (`TextColor`, `Background`, `BorderColor`, `ImageTint`, and `WindowBackground::Solid`) to carry `ColorValue`, with `impl From<Rgba> for ColorValue`. In each backend, map `System(_)` through a placeholder table of static values marked for replacement.
5. Split `runtime.rs` into `runtime/{mod, context, events, mount, reconcile, props, layout_pass}.rs`, `view.rs` into `view/{mod, element, containers, text, inputs, choice, media, dynamic}.rs`, and `tests/runtime.rs` into files by topic. Pure moves.
6. Expose the builders' element accessor as a `pub(crate) trait ElementBuilder` so other core modules can add builder methods.
7. Add `core/inspect.rs` with types only: `WidgetSnapshot { kind, frame, text, enabled, checked, value, selected, hidden, focused, a11y_role, a11y_label }`, `NativeAction`, and `trait BackendTestDriver { fn pump(&mut self, max: Duration); fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot>; fn perform(&mut self, id: WidgetId, action: NativeAction); }`.
8. Add a smoke hook: when `ALUMINIUM_SMOKE_MS=<n>` is set, the core arms a timer after `init` whose tick requests close of every window, producing a clean `Quit`.
9. Remove the two unused workspace dependencies. Correct the counts in `README.md` and `docs/ARCHITECTURE.md` (M9).

Acceptance:

- The gate passes. The 102 existing tests pass with no assertion changes.
- `cargo check --target aarch64-apple-ios -p aluminium-mobile` succeeds.
- Adding a throwaway variant to `Prop` and to `Mutation` compiles every crate without touching a backend (demonstrate on a scratch branch and record the result in the PR).
- `ALUMINIUM_SMOKE_MS=500 cargo run -p counter-rs` opens a window and exits 0 on macOS.

Dependencies: none. **Starts immediately; everything else branches from its result.**

#### Phase B — Interaction vocabulary (wave 1, size L)

Tasks, each with protocol types, builder methods, runtime emission, headless reference behaviour, tests and a contract paragraph:

1. **Accessibility.** Props `AccessibilityLabel`, `AccessibilityHelp`, `AccessibilityRole` (for `Surface` and `Image`), `AccessibilityHidden`, `AccessibilityIdentifier`. Builders `.a11y_label()`, `.a11y_help()`, `.a11y_role()`, `.a11y_hidden()`, `.test_id()`. Headless gains `a11y_tree()`, a stable text dump.
2. **Focus and keyboard.** `Prop::Focusable`; `Mutation::Focus { id }`; `Event::FocusChanged { id, focused }`; `Event::KeyDown { id, key, modifiers }` for focusable surfaces; `Prop::KeyEquivalent(Shortcut)`; `Prop::ButtonRole(Normal | Default | Cancel | Destructive)`. Builders `.on_focus()`, `.autofocus()`, `Button::role()`, `.shortcut()`, and a `FocusHandle`.
3. **Document order.** `Mutation::Create` gains `before: Option<WidgetId>`; add `Mutation::Reorder { id, before }`. The runtime emits them for mid-list inserts and keyed reorders. Headless tracks sibling order and asserts it equals document order after every batch.
4. **Visibility.** `Prop::Hidden(bool)`: hidden nodes take no layout space and stay alive. Builder `.hidden(f)`.
5. **Variants and text.** `Prop::ControlSize`, `Prop::ButtonStyle(Bordered | Prominent | Plain | Link)`, `Prop::Tooltip(String)`, `Prop::LineLimit(u32)`, `Prop::Truncation(None | End | Middle)`, `Prop::Selectable(bool)`.
6. **Text input.** `Event::TextChanged` gains `composing: bool`. Contract: a backend must not apply a programmatic `Text` while the IME has marked text; it defers until composition ends.
7. **Scale and pixel snapping.** `Event::WindowScaleChanged { window, scale }`. Replace per-component rounding (`core/runtime.rs:1403-1406`) with edge snapping to device pixels at the window's scale. Update the contract sentence "pre-rounded to whole points".
8. **Font units.** State in the contract that font sizes are logical units equal to geometry units, with the per-platform conversion.
9. **API consistency (M7).** Accept `impl Into<View>` in `children`; add `height_percent`; add static-or-reactive forms for `enabled`; settle one naming scheme for reactive variants and deprecate the others.

Acceptance (all as headless tests):

- A keyed list reorder emits `Reorder` and no `Create` or `Destroy`; native sibling order equals document order afterwards.
- A widget inserted mid-list is created with `before` set to its next sibling.
- `Hidden(true)` removes the widget from layout without a `Destroy`; `Hidden(false)` restores the same `WidgetId`.
- `a11y_tree()` for the gallery is snapshotted, and every interactive widget has a label or the test names it as an intentional exception.
- At scale 1.5, adjacent frames in a row share an edge exactly and every edge is a multiple of 1/1.5.
- At scale 1.0, all frame assertions in the existing tests are unchanged.
- Focus round trip: `Mutation::Focus` is emitted on `.autofocus()`; `FocusChanged` drives `on_focus`.

Dependencies: Phase A. Starts as soon as Phase A merges.

#### Phase C — Menus, dialogs, pointer and presentation primitives (wave 2, size L)

Tasks:

1. **Menus.** A `MenuModel` (items, submenus, separators, shortcuts, reactive enabled and checked state, standard role items such as Copy, Paste, Undo, Quit, About, Settings). `Mutation::SetMenuBar`, `Mutation::ShowContextMenu { id, menu }`, `Event::MenuAction`. Contract: when the app supplies no menu bar, a backend installs the platform's standard one.
2. **Alerts and dialogs.** `Mutation::ShowAlert { id, window, style, title, message, buttons }` with `Event::AlertCompleted`. Extend the file dialog with multiple selection, directory choice and sheet presentation.
3. **Pointer.** `Prop::PointerEvents(mask)`; `Event::Pointer { id, phase, x, y, button, modifiers, click_count }` with capture between down and up; `Prop::Cursor(CursorKind)`.
4. **Presentation primitives.** `Surface` gains `Shadow`, `Opacity` and per-corner radius. Add `WidgetKind::Shape` with a path, fill and stroke. Add `Mutation::Transaction { duration_ms, curve }`: frame and prop mutations after it in the same batch animate.
5. **Environment.** `Event::EnvironmentChanged { reduce_motion, increase_contrast, accent, text_scale }`, with a reactive `use_environment()`.
6. Stretch, only if time remains: clipboard read and write; file drop targets.

Acceptance (headless tests):

- A menu bar model round-trips; a `MenuAction` invokes the item's handler; a disabled item does not.
- An alert's completion reaches its callback exactly once, and closing its window first drops the callback without a panic.
- Pointer capture: a move outside the surface after a down is still delivered to it until up.
- A `Transaction` followed by a `SetFrame` is recorded by headless as an animated frame change; with `reduce_motion` set, the core emits no `Transaction`.
- `Shape` and the new `Surface` props are accepted and validated by headless.

Dependencies: Phase B, and WS-3 Phase A for the overlap in `runtime/events.rs`.

#### Phase D — Chrome, icons and overlay vocabulary (wave 3b, size L) *(new)*

The protocol the information architecture needs (`DESIGN_SYSTEM.md` §5.5). Each item gets protocol types, a `Capabilities` flag, builder methods, headless reference behaviour, tests and a contract paragraph.

Tasks:

1. **Window chrome.** `WindowStyle { Plain, Unified, FullSizeContent }`, title and subtitle, `Mutation::SetToolbar` with a toolbar model shaped like the menu model (items with id, title, icon, placement, enabled and checked state; a search item), and `Event::ToolbarAction`. `Event::WindowInsetsChanged { top, leading, trailing }` reports the area the title bar and window buttons cover. Deprecate `TRANSPARENT_TITLEBAR_INSET`.
2. **Split view.** `WidgetKind::SplitView` with two or three panes, per-pane minimum, ideal and maximum widths, collapse, and a persisted divider position. `Event::SplitChanged`.
3. **Overlay layer.** A per-window overlay parent above the content, laid out against the window and excluded from the content's flex layout, for toasts, in-window dialogs and popovers. Contract wording for z-order replaces "layouts never overlap".
4. **Surface roles.** `Prop::SurfaceRole(Group | Sidebar | Toolbar | Card | Banner | Popover)`. A backend with the capability paints the platform's own background for the role; otherwise the core resolves the theme's component style to ordinary Surface props.
5. **Icons.** `Icon`, a semantic vocabulary of about 80 names, and `Prop::Icon`. `PlatformMetrics`-style mapping lives in each backend; the core carries a bundled fallback set as `Shape` paths. `Image::symbol` stays for platform-specific names.
6. **Text.** `TextStyle` gains a numeric `weight` (regular and bold keep working through `is_bold()`), and `Prop::LineHeight`. Arms-only edits in the four backend crates, as in Phase A.
7. **Readbacks for polish checks.** `WidgetSnapshot` gains `first_baseline` and `alignment_rect`. `BackendTestDriver` gains `capture(window) -> Option<Image>` and absorbs WS-7B's hooks (`a11y_tree`, `key_press`, composition, `simulate_scale`, `simulate_system_appearance`, file-dialog responses, window resize, close and readback) *(backlog)*. Frame comparison stops assuming scale 1.0 *(backlog)*.
8. **Smaller items** *(backlog)*: `HeadlessUi::with_measurer`; a focus model in `HeadlessUi`; `Event::Wake` and `App::quit_on_last_window_closed` as proper API in place of WS-3A's shims; contract paragraphs for `TerminateNow`, the standard menu, Return on a focused clickable surface, tooltip as accessibility help, and z-order versus paint order; the unused `aluminium-core` dependency in `aluminium-mobile`.
9. **Appliance needs** *(added in wave 3b for the dogfood consumer)*: `WidgetKind::WebView` (URL, a navigation policy the app decides, new windows denied by default, page title, `post_message` both ways); `WidgetKind::LogView` (`AppendText`, a line cap, follow-tail, 10,000+ lines); popovers on the overlay layer (dismissal, a widget anchor, a preferred edge); a status or tray item with a menu and click, the accessory activation policy and `Event::Reopen`; clipboard write and open-URL ops; `request_quit` and `Event::QuitRequested`. Also, for WS-10A: accessibility selected and required states, `ScrollToVisible`, and core-only polish tags.

Acceptance (headless tests):

- A toolbar model round-trips; a `ToolbarAction` invokes its item's handler; a disabled item does not.
- A window with `FullSizeContent` reports insets, and a view that pads by them sits clear of the title bar at two different inset values.
- A split view collapses its sidebar at a set width and restores the same divider position; the collapsed pane's widgets are hidden, not destroyed.
- An overlay child is laid out against the window, receives pointer events before the content beneath it, and takes no space in the content layout.
- With the `surface_roles` capability off, a `SurfaceRole::Group` surface receives the theme's background, border and radius as ordinary props; with it on, it receives only the role.
- Every `Icon` name has a fallback path, checked by a test that enumerates the names.
- A label at weight 600 is measured with the semibold font by a measurer that distinguishes weights.
- `tests/coverage.rs` lists every new `Prop`, `Mutation` and `Event` variant as covered or names it in `uncovered.txt` for WS-7 Phase D.

Dependencies: WS-9 Phase A (`ds-base`).

#### Phase D2 — App lifecycle, button roles and contract follow-ups (wave 4a, size M) *(new, written by the coordinator)*

The Appliance client is a windowless menu-bar app and cannot reach the core before `run`. Task 1 lands first, as its own commits.

Tasks:

1. **Windowless entry.** `App::on_start(|cx| …)` runs once with the core current, after the backend is up and before or without any window. `ui_handle()` works inside the menu-bar and status-item builders. It goes through the core, so headless and all three backends get it. The small edit in `runtime/**` is approved and flagged to WS-3 B.
2. **Escape on alerts.** Contract: Escape on an alert with a Cancel-role button returns that button. Fix the headless reference and delete the expected-fail lines it makes pass.
3. **Default and cancel roles beyond native buttons.** The dispatcher honours `ButtonRole::Default` and `ButtonRole::Cancel` on clickable Surfaces under both `ReturnKey` modes, topmost overlay first, with `Capabilities::surface_button_roles`. WS-2 C sets the roles on themed buttons.
4. **Exact idle.** `HeadlessUi::has_posted_work()` and `has_timers()`; an `ALUMINIUM_HEADLESS_UNTIL_IDLE_MS` mode in the facade for example binaries.
5. **Colours.** Semantic colours for text on the accent and text on a selection, with headless values; backends map them in their next phase. `SystemColor::Link` is documented as the accent as text where the platform's links follow the accent (`WAVE4B.md` §4, item 5).
6. **Contract paragraphs** *(backlog)*: `content_placement`, `Prop::Backdrop`, and any other open WS-1 item.

Acceptance (headless):

- A zero-window app with only a status item gets a `UiHandle` in `on_start`; a background thread posts through it and the handler runs; the same through the menu-bar builder. Appliance's pattern runs with no `RefCell` slot.
- Escape on a Cancel/OK alert returns Cancel; with no Cancel role it returns `None`.
- Under `Theme::aluminium`, Return presses the themed default button when nothing focused claims it (and, under `FocusedControl`, only when the focused control does not handle Return); Escape presses the cancel-role button; a disabled default does nothing.
- `run_until_idle` ends exactly when no work, posts or timers remain.
- `tests/coverage.rs` passes; new variants are covered or listed for WS-7 D.

Dependencies: `wave3-done`. WS-2 C, WS-4 E and WS-7 D build on it.

---

### WS-2 — Theme engine and platform metrics

**Goal.** Build the theming engine in section 3.2, and move intrinsic control sizing out of core constants.

**Owns.** `crates/aluminium-core/src/theme/**` (new), `src/controls/**` (new, Phase B), `src/metrics.rs` (new), `src/style.rs`, `src/layout.rs`, `src/responsive.rs`, `src/reactive.rs` in wave 1 only, `docs/THEMING.md` (new), `docs/LAYOUT_AND_STYLE.md`, `examples/theme-rs/**` (new).

#### Phase A — Tokens, context and metrics (wave 1, size L)

Tasks:

1. **Context.** Add `provide_context<T>` and `use_context<T>` to `reactive.rs`, stored on scopes and resolved through the parent chain.
2. **Theme data.** `Theme`, the token groups in section 3.2, `Color`, `ControlStyle { Auto, Native, Themed }`. Presets `Theme::system()` and `Theme::aluminium()` with light and dark values.
3. **API.** `App::theme(...)`, `ThemeScope::new(theme, child)`, `use_theme()`. Colour-taking builder methods accept `impl Into<Color>`; token and adaptive colours become reactive props that re-resolve on theme or appearance change. `Text::style(TextRole)`.
4. **Metrics.** The `PlatformMetrics` trait, `DefaultMetrics` holding today's constants, and `UiCore::set_metrics`. `layout.rs` consults it in place of `chrome_insets` and `default_size`.
5. **Measurement robustness.** In `layout::measure`, for min-content of a wrapping label, measure the longest whitespace-delimited word and use it as the floor, so a non-conforming measurer cannot collapse a label (H5).
6. **Font size.** `TextStyle.size` becomes optional; unset resolves to `PlatformMetrics::body_font()`.
7. `docs/THEMING.md`, and an example with a live theme switcher.

Acceptance (headless tests):

- Switching the app theme changes token-coloured widgets through `SetProp` only: no `Create`, `Destroy` or `SetFrame` when metrics are unchanged.
- Flipping a window's appearance re-resolves `Color::Adaptive` and token colours.
- A `ThemeScope` overrides tokens in its subtree, including inside a `Dyn` after a rebuild.
- With a test `PlatformMetrics` that reports larger button insets, button frames grow accordingly.
- With `DefaultMetrics`, every existing frame assertion is unchanged.
- With a deliberately non-conforming measurer that returns width 1 for any wrap width, a wrapping label in a row is never narrower than its longest word.

Dependencies: WS-1 Phase A. Rebases on WS-1 Phase B for the two overlaps listed in the ownership table.

#### Phase B — Themed controls (wave 3b, size L) *(amended)*

From wave 3, WS-2 owns `src/controls/**` and `src/theme/components.rs`. The rest of `theme/**`, and `style.rs`, `layout.rs` and `metrics.rs`, pass to WS-9. Task 4 below (the Fluent preset) moves to WS-9 Phase C as `DesignKit::fluent()`. Two tasks are added: container component styles requested by WS-9 C and WS-10 A (`group`, `list_row`, `sidebar_row`, `toolbar`, `toolbar_item`, `tab`, `segmented`, `search_field`, `banner`, `toast`, `badge`, `dialog`), and two themed controls with no native kind yet, `Segmented` and `SearchField` (themed chrome around a native `TextInput`). Rule 10 in section 4.0 applies: each control is a props struct, slots and events.

Tasks:

1. `controls/**`: themed Button, Checkbox, Switch, RadioGroup, Slider, ProgressBar, Divider, the Select face (opening a native menu), and themed chrome around native TextInput, SecureInput and NumberInput editors. Each is a state machine over rest, hover, pressed, focused and disabled, reading component styles from the theme.
2. Tier dispatch in `impl From<Button> for View` and its siblings, following the resolution order in section 3.1, with the `Auto` table driven by `Capabilities`.
3. Accessibility parity: each themed control exposes the same role, label, value and actions as its native twin.
4. A Fluent-flavoured preset used by `Auto` on Windows.
5. Extend `examples/theme-rs` to show native and themed panes side by side.

Acceptance:

- Headless: under `ControlStyle::Themed`, a `Button` mounts as a `Surface` plus `Label` with role Button, is focusable, fires its handler on a pointer click and on Space or Enter, and does neither when disabled.
- Headless: the `a11y_tree()` of a form built with native controls equals that of the same form built themed.
- Headless: `Auto` resolves according to the section 3.1 table for three synthetic capability sets.
- Native, on at least macOS: the conformance suite passes with the gallery forced to `Themed`.

Dependencies: WS-9 Phase A (`ds-base`). The native acceptance line is met jointly with WS-4 Phase C, which runs in the same wave: whichever merges second demonstrates it.

#### Phase C — Themed controls round two and the Windows flip (wave 4a, size M) *(new, written by the coordinator)*

Owns `theme/components.rs` and `controls/**`.

Tasks:

1. **Roles on themed buttons.** Default and Cancel on the themed `Button`, wired to WS-1 D2's dispatcher support.
2. **Container styles** for the tokens WS-9 C added and for WS-10 B's shell components (sidebar, fallback toolbar, inspector, status bar, toast, dialog). The `group` style paints `GroupBackground` (`WAVE4B.md` §1.2, X3).
3. **The Windows flip.** Themed becomes the resolution of `ControlStyle::Auto` on Windows (`controls::AUTO_RESOLVES_THEMED`). It must not merge before WS-5 D's pins of `ControlStyle::Native` in the Win32 tests that test native widgets.
4. **Tier swap on theme change.** When a theme change alters how `Auto` resolves, the control is remounted at the new tier, keeping its value, selection and focus.
5. **Accessibility.** A themed radio group exposes one element per option. Every themed control's state (checked, value and range, selected, expanded, disabled) is in the headless accessibility tree with the role a native control would have.
6. **Polish of the themed tier.** Rest, hover, pressed, focused and disabled states of each themed control checked against the Fluent and Aluminium-kit references at 100% and 150%. Geometry, radii, strokes and focus-ring placement are fixed here; token values are requested from WS-9.
7. *(added by the design pass)* A kit with `RadiusStyle::Pill` makes the themed `Select` disappear. Fix it, with a test that mounts every themed control under a pill kit and a sharp kit and asserts a non-empty frame.

Acceptance:

- Headless tests for each task; under `Theme::aluminium`, Return and Escape reach the default and cancel buttons per `ReturnKey`.
- With the flip on, the gallery on Win32 shows themed controls by default, and the native-widget tests still test native widgets (CI's Windows job).
- A switch between a native-resolving and a themed-resolving theme swaps the tier of a text field, a checkbox and a slider and keeps their values and focus.
- The themed gallery capture in light and dark on macOS and Windows is attached, before and after.

Dependencies: WS-2 B; WS-1 D2 for task 1; WS-5 D's pins for task 3.

---

### WS-3 — Tree-ops layer, threading and window lifecycle

**Goal.** Add the app-side seam in section 3.3, make the core usable from other threads, and make windows dynamic.

**Owns (from wave 2).** `crates/aluminium-core/src/runtime/**`, `src/tree/**` (new), `src/handle.rs` (new), `src/timer.rs`, `src/reactive.rs`, `docs/REACTIVITY.md`, `docs/BINDINGS.md` (new).

#### Phase A (wave 2, size L)

Tasks:

1. **Tree API.** `tree::Ui` with the `Op` and `AppEvent` types from section 3.3: client-allocated `NodeId`s, detached creation, `InsertChild` with `before`, `RemoveNode`, `Listen`. It returns `Result`, never panics on bad input, and uses no thread-locals.
2. **Rebase the builder layer.** Reimplement mount, patch, positional and keyed reconciliation as a client of `tree::Ui`. All existing tests pass unchanged.
3. **Wire format.** `serde` derives behind a `wire` feature for `Op`, `AppEvent`, `Prop`, `Style`, `Mutation` and `Event`, with stable numeric tags, a compact binary encoding and `PROTOCOL_VERSION`.
4. **Threading.** `UiCore::set_waker`, `Event::Wake`, and `UiHandle: Clone + Send + Sync` with `post_ops` and `run_on_ui(impl FnOnce() + Send)`. A minimal `spawn_local` executor woken through the same path.
5. **Reactive safety.** Make `Signal` and `Memo` `!Send` and `!Sync` (H11). Add `try_get`, `try_set` and `try_update`. Restore `batch_depth` and `flushing` with drop guards on unwind (H10).
6. **Panic containment.** `handle_event` catches unwinds and returns an error batch so the backend can stop cleanly. Replace the `expect` calls on public entry points with `Result` or documented `try_` variants.
7. **Windows.** `open_window(Window) -> WindowHandle`, `WindowHandle::close()`, `on_close_requested(|| CloseDecision)`, `App::quit_on_last_window_closed(bool)`. Timer ticks carry the window that registered them (M8).
8. **Sequenced text input.** `seq` on text events, and stale-write rejection.
9. `docs/BINDINGS.md`: the op and event reference that WS-8 builds against.

Acceptance (headless tests unless noted):

- An ops-only client with no closures builds the counter UI, receives `AppEvent::Node { Clicked }` and updates the label with `SetProp`.
- A property test encodes and decodes random `Op` and `AppEvent` batches without loss.
- A `std::thread` posts ops through `UiHandle`; after a `Wake` event the headless tree reflects them.
- A static assertion that `Signal<i32>` and `Memo<i32>` are not `Send`.
- A handler that panics leaves the reactive runtime usable: a later signal write still runs effects.
- A window opened from a click handler mounts and lays out; a close request returning `Cancel` leaves it open; the app does not quit on last close when the policy is off.
- A text write carrying a stale `seq` is dropped.
- The 102 pre-existing tests pass without edits.

Dependencies: WS-1 Phase B merged (it shares `runtime/**`). Each backend implements the waker in its own Phase C.

#### Phase A2 — Async data ergonomics (wave 3b, size S) *(new)*

Added by the coordinator from the downstream Appliance spike (report of 2026-12-12): background data (API polling, log streams) reached the UI only through `run_on_ui` closures that looked signals up in thread-locals, posts waited for a native waker that the backends only implement in their Phase Cs, and a keyed list re-rendered every row to change one.

Owns `handle.rs`, `reactive.rs`, `runtime/events.rs`, `runtime/client.rs`, with coordinator exceptions for `view/dynamic.rs` and the export lines of `lib.rs` (and the one `pub use dynamic::…` line in `view/mod.rs` that `lib.rs` needs).

Tasks:

1. **Drain on every dispatch.** After any backend event, not only `Event::Wake`, drain the `UiHandle` queue within the same 64-item budget, and rewake for the rest. Defence in depth for a backend whose waker is late or missing. Only the outermost dispatch drains (one budget per backend turn, no current window, a panicking post's `Quit` returned to the backend-facing caller).
2. **`SignalSetter<T>`.** `UiHandle::setter(&Signal<T>)` (panics off the UI thread) and `signal.setter()` / `try_setter()`. `Send + Sync + Clone` when `T: Send`; `set`, `update(FnOnce(&mut T) + Send)`, and `try_set` / `try_update` returning `SetterError::{Disposed, Closed}`. The signal is resolved by id inside the drain; a disposed signal is ignored.
3. **`list_keyed_with(items, key, |row: Memo<T>| View)`.** A row with a stable key gets its memo updated in place. Each row is its own rebuild boundary; a removed row's memo outlives its views' cleanups; a driver with key history never reuses widgets by position (this also applies to `list_keyed`, whose API is otherwise unchanged).
4. **Prelude.** `UiHandle`, `ui_handle`, `SignalSetter`, `spawn_local`, `list_keyed_with`.
5. **Docs.** "Background data" in `docs/REACTIVITY.md`; the JS-worker mapping in `docs/BINDINGS.md`.

Acceptance (headless):

- With no waker set, posts are applied by a `Tick`, by an input event, and by an event the core otherwise ignores; one event runs at most 64 items and rewakes for the rest.
- A worker updates a label through a setter; four workers' writes keep their per-thread order; a disposed signal's setter reports `Disposed` and a write that raced the disposal does nothing; a compile-fail doctest shows `Signal` is still not `Send`.
- Changing a field of a stably keyed item updates only that row's label, with no `Create`, `Destroy` or re-render; in a 500-row list the batch is exactly one `SetProp`, whether rows read their memo lazily or eagerly.
- Review reproductions (Astra, on `23714d8`): a removed row's cleanup reads its memo; replacing every key (including mid-composition) mounts fresh widgets; an eager read rebuilds one row and keeps another row's draft; nested dispatches neither drain, nor spend a second budget, nor hide a panicking post or lose a setter write; a setter made off the UI thread panics.

#### Phase B — Composites and theme below the seam (wave 4, size L) *(new)*

Tier dispatch (WS-2 Phase B) and every component in the design system are composed in the Rust builder layer, above the tree-ops seam. A JavaScript client sends ops, so as things stand it would get none of them. This phase moves expansion below the seam (`DESIGN_SYSTEM.md` §2.5).

Owns `src/tree/composite/**` (new) and `src/components/mod.rs` in addition to the files above.

Tasks:

1. **Composite host.** A registry from a composite kind to a Rust builder function. A composite node owns the subtree its function builds, exposes its props as signals set by `Op::SetProp`, has named slots that `Op::InsertChild { slot }` fills with client nodes, and reports semantic events (`Selected`, `Invoked`, `Dismissed`) as `AppEvent::Node`.
2. **Kinds.** Register every themed control, layout primitive and semantic component that exists at the start of the wave as a `NodeKind`. The public Rust builders become typed wrappers that create the same kinds.
3. **Theme ops.** `Op::SetTheme { scope, theme }` for the app, a window or a node, carrying a serialisable theme or `DesignKit`. Colours and lengths in ops may be tokens, resolved in the core.
4. **Wire.** Tags and encodings for the new kinds, props and ops; bump `PROTOCOL_VERSION`; extend `docs/BINDINGS.md`.
5. **Runtime follow-ups** *(backlog)*: invalidate a window's intrinsic measurements on `WindowScaleChanged` and lay it out at its own DPI; relay out when `PlatformMetrics` change, with an accessor for them; clamp a rebuilt `Select`'s selection to its new items (oracle seed 26); finish drop-guard recovery after a panic unwinds through the core (H10).

Acceptance (headless):

- An ops-only client with no closures builds a `Form` with two fields and a themed `Button` under a `DesignKit` theme, receives the button's `Invoked` event, and sees the same native tree as the equivalent Rust builder code.
- A property test round-trips random batches containing composite kinds and token-valued props through the wire encoding.
- A parity test enumerates the public component builders and fails if one has no registered kind.
- `Op::SetTheme` on a node re-themes its subtree through `SetProp` and, where metrics differ, `SetFrame`; nothing is created or destroyed.
- The existing tests pass unchanged, and the strict oracle covers seed 26.

Dependencies: WS-2 Phase B, WS-9 Phase C, WS-10 Phase A.

---

### WS-4 — macOS backend to reference quality

**Goal.** Make AppKit the reference backend: correct, tested natively, and first to implement each protocol addition.

**Owns.** `crates/aluminium-macos/**`.

#### Phase A — Debt on the current protocol (wave 1, size L)

Tasks:

1. Split `appkit.rs` into modules: app, window, delegate, menu, surface, text, and one per widget family.
2. **Standard menu bar.** App menu (About, Hide, Hide Others, Show All, Quit), Edit (Undo, Redo, Cut, Copy, Paste, Delete, Select All, using the standard selectors with a nil target), Window (Minimize, Zoom, Bring All to Front, registered with `setWindowsMenu`), Help. Cmd+W performs close.
3. **Text fields.** Make the custom cells scrollable. Defer programmatic `Text` while `hasMarkedText` is true.
4. **Timers** in the common run-loop modes.
5. **Measurer.** Floor wrap width at the longest word. Key the cache so the stored value is computed at the key's width. Return the unconstrained size without a new cache entry when it already fits. Avoid allocating on cache hits.
6. **Termination.** Reply `TerminateNow` once the core has closed its windows; never leave `TerminateCancel` as the answer to a real quit.
7. **Appearance.** Detect dark with `bestMatchFromAppearancesWithNames`. Rebuild untinted symbol images when the effective appearance changes.
8. **System colours.** Map `ColorValue::System` to the real dynamic `NSColor`s, re-resolving layer colours in `viewDidChangeEffectiveAppearance`.
9. **Surface.** Clip from creation. Host content inside the effect view's own content hierarchy so materials apply to it. Give a clickable Surface the Button accessibility role and Space/Return activation.
10. **Windows.** Cascade additional windows; set a frame autosave name; guard `activate` by availability.
11. **Native tests** (`harness = false`, on the main thread): implement `BackendTestDriver`; assert native frames, values and enabled state for a scripted UI; assert measured sizes against `fittingSize` and `cellSize`.

Acceptance (on a macOS CI runner):

- `ALUMINIUM_SMOKE_MS=1500 cargo run -p gallery-rs` exits 0.
- A test asserts the main menu has App, Edit, Window and Help, with the standard edit actions present.
- A test asserts the text field cell reports `isScrollable`.
- A test runs the loop in event-tracking mode and observes a timer tick.
- A test measures a three-word wrapping label at width 1 and gets at least its longest word's width.
- Driver snapshots for a scripted form equal the headless snapshots: frames within 0.5pt; text, checked, value and enabled equal.

Dependencies: WS-1 Phase A. Starts immediately after it.

#### Phase B — Interaction vocabulary (wave 2, size L)

Implement WS-1 Phase B:

- Accessibility props.
- Focus requests and `FocusChanged`.
- Key-view loop in document order, using `before` and `Reorder` to position subviews.
- `Hidden`, `ControlSize`, `ButtonStyle`, `ButtonRole` (key equivalents, destructive action), `Tooltip`, `LineLimit`, `Truncation`, `Selectable`.
- The `composing` flag on text events.
- `WindowScaleChanged`, with frames aligned via the backing store.
- `PlatformMetrics` from real controls' fitting sizes per kind and control size, cached and invalidated on system font change.
- Extend the test driver to the new snapshot fields.

Acceptance:

- The WS-7 conformance suite passes on macOS.
- A test dumps the AX tree of the gallery and it equals the headless `a11y_tree()`.
- A test tabs through a form whose rows were reordered and visits controls in document order.
- A `Select` with a long item is sized by `fittingSize`, with no truncation.

Dependencies: WS-1 Phase B, WS-2 Phase A.

#### Phase C — Menus, dialogs, primitives, threading (wave 3b, size L) *(amended)*

Scope is unchanged. At `wave2-done` none of it exists: every #12 mutation and prop reaches the `unhandled!` arm, and the backend sets none of the 14 Phase C capabilities. Added *(backlog)*: with `quit_on_last_window_closed(false)`, never answer termination with `TerminateCancel` when no window vetoes, and keep app-owned timers firing with no windows; return `core.take_panic()` as the error from `Backend::run`; finish the move to `TextEdit { discarded_text }` and composition-end reports; exercise the macOS 13 fallbacks; bound the cost of measuring very long text (cache per string and width, or cap).

Implement WS-1 Phase C and the backend side of WS-3 Phase A:

- The menu model and context menus.
- `NSAlert` and file panels as sheets, with multiple selection.
- Pointer events with capture, and cursors.
- `Shape` on `CAShapeLayer`; shadow, opacity and per-corner radius.
- `Transaction` on Core Animation, honouring reduced motion.
- `EnvironmentChanged`.
- The waker.
- Dynamic windows, the close veto, and staying alive with no windows when the app's policy says so.

Acceptance:

- The conformance suite's Phase C scenarios pass.
- A test posts ops from a background thread and observes the native change after the run loop wakes.
- The themed gallery from WS-2 Phase B renders and passes conformance.

Dependencies: WS-1 Phase C, WS-3 Phase A.

#### Phase D — Native chrome and the macOS design system (wave 4, size L) *(new)*

Implement WS-1 Phase D and report the metrics the platform-default design system reads (`DESIGN_SYSTEM.md` §3.1).

- `NSToolbar` from the toolbar model, unified style, with a search item and overflow.
- Window styles, title and subtitle, `WindowInsetsChanged` from the content layout rect.
- `SplitView` on `NSSplitView` with sidebar and inspector behaviours, collapse and autosaved positions.
- The overlay layer; `SurfaceRole` backgrounds and materials for group, sidebar, toolbar, card and popover.
- `Icon` mapped to SF Symbols; numeric font weights; line height.
- `layout_metrics()` measured from AppKit's own containers where one exists (stack view spacing, grid spacing, the standard window margin), and baseline offsets and alignment-rect insets per control kind.
- Driver readbacks `first_baseline` and `alignment_rect`, and `capture`.

Acceptance:

- The Phase D conformance scenarios pass.
- A test asserts each reported layout metric against the AppKit container it was taken from, and each control's reported alignment rect against `alignmentRectInsets`.
- A window with a sidebar and toolbar has the toolbar's tracking separator aligned with the split divider, checked by frames.
- The form and list scenes from WS-10 Phase A pass the `polish` assertions natively.

Dependencies: WS-1 Phase D, WS-4 Phase C.

#### Phase E — Appliance kinds on AppKit (wave 4a, size M) *(new, written by the coordinator)*

WS-1 D added the protocol, contract text, capabilities and headless support for the kinds the Appliance client was promised. This phase implements them on AppKit, in new modules, beside WS-4 D.

Tasks (each with a native test through real AppKit delivery where possible, and its capability turned on):

1. **WebView** on `WKWebView`: the URL prop; a navigation policy the app decides through the core; new windows denied by default; `WebViewTitleChanged`; `post_message` in both directions. Tests use a local `data:` or file URL.
2. **LogView**: a read-only monospace `NSTextView` with `AppendText`, a line cap that drops the oldest lines, and follow-tail that stops when the user scrolls up. 10,000 lines without re-sending the text.
3. **Status item** on `NSStatusItem`: icon (a semantic `Icon` as a template image), title, tooltip, the menu from the menu model, and the click event; the accessory activation policy; `Event::Reopen`.
4. **Popover** on `NSPopover`, anchored to a widget with a preferred edge, with the contract's dismissal rules.
5. **Clipboard write** on `NSPasteboard` and **open URL** through `NSWorkspace`, stubbed at the boundary in tests.
6. **`request_quit` and `QuitRequested`** natively, with windows' close vetoes honoured.

Acceptance:

- The conformance scenarios for these kinds pass on macOS in CI, and their expected-fail entries are deleted.
- A windowless test app with only a status item stays running, opens its menu, and quits through `request_quit`.
- Screenshots or a recording of the status menu, a popover and a WebView are attached.

Dependencies: WS-1 D; WS-1 D2 task 1 for the windowless test. `showcase-companion` (WS-11 Phase C) is its first in-tree consumer.

---

### WS-5 — Windows backend

**Goal.** Take Win32 from unexecuted to correct, then make it the host for the themed tier. This is the workstream with the most debt and the longest critical path.

**Owns.** `crates/aluminium-windows/**`.

**Environment.** Needs a Windows machine or the Windows CI runner. Nothing in this workstream counts as done on the strength of a macOS cross-check.

#### Phase A — Correctness, executed (wave 1, size L)

Tasks:

1. Split `win32.rs` into modules.
2. **Visual styles.** Activate comctl32 v6 from inside the library (an activation context at startup), so apps need no build script. Document an optional embedded manifest for apps.
3. **Surface routing (C2).** Forward `WM_COMMAND`, `WM_NOTIFY`, `WM_HSCROLL` and the `WM_CTLCOLOR*` messages from `surface_proc` to `control_message`. Set the label text colour inside a Surface.
4. **SecureInput (C3).** Emit `TextChanged` and `Submitted`.
5. **Font units (C6).** Pixel height is `size × dpi / 96`. Measure at the window's DPI and convert, so measurement and rendering agree off 100%.
6. **Keyboard.** `IsDialogMessageW` in the loop, `WS_EX_CONTROLPARENT` on containers, focus restore on activation.
7. **Painting.** `WS_CLIPCHILDREN` on the top level, batched moves with `BeginDeferWindowPos`, `WM_ERASEBKGND` handling, no redraw-on-size class styles.
8. **Contract fixes.** Radio row placement (M2), number formatting rounded to step precision (M3), caret preserved on programmatic text, wheel delta accumulation (M5), a decoded-image cache (M4).
9. `catch_unwind` in every window procedure; a caught panic stops the loop and returns an error.
10. Implement `BackendTestDriver` and native tests.
11. **Timer intervals.** WS-5 owns clamping `StartTimer` intervals. `StartTimer` still casts `ms` to `u32`, so an app interval of 2³² ms or more wraps, and 2³² itself becomes zero. Saturate it instead, since `SetTimer` clamps at `USER_TIMER_MAXIMUM`. WS-1 Phase A only bounds `ALUMINIUM_SMOKE_MS`.

Acceptance (on the Windows CI runner):

- `ALUMINIUM_SMOKE_MS=1500 cargo run -p gallery-rs` exits 0.
- A button inside a `Surface`, sent `BM_CLICK`, produces `Clicked`.
- A `SecureInput` produces `TextChanged` on edit and `Submitted` on Enter.
- comctl32 reports version 6 or later, and the cue banner text reads back.
- A Tab key message moves focus to the next control.
- A font created for size 13 at 144 DPI has a pixel height of 20, within 1.
- Driver snapshots for the scripted form equal headless (frames within 0.5 logical units).

Dependencies: WS-1 Phase A. Starts immediately after it.

#### Phase B — Appearance and interaction vocabulary (wave 2, size L)

May be split between two agents along the module boundary noted below.

- *Part i (appearance, window, dialogs).* Dark title bar through DWM. Detect the system theme and emit `WindowAppearanceChanged` at creation and on setting changes. Honour `SetWindowAppearance`. Dark-aware `WM_CTLCOLOR*` brushes and system colours for `ColorValue::System`. High-contrast respect. `WindowBackground::Glass` as Mica on Windows 11. Report unsupported window options through `Capabilities`. `IFileOpenDialog` and `IFileSaveDialog`. Surface alpha, click and hover.
- *Part ii (WS-1 Phase B features).* Accessible names for controls and custom classes. Focus requests and `FocusChanged`. Sibling z-order equal to document order. `Hidden`, `Tooltip`, `ButtonRole`, truncation. The `composing` flag. `WindowScaleChanged`. `PlatformMetrics` from DPI-scaled system metrics.

Acceptance:

- The conformance suite passes on Windows.
- A test sets the system-theme override and observes `WindowAppearanceChanged`.
- A UI Automation dump of the gallery equals the headless `a11y_tree()`.
- A file dialog scenario completes through the driver with a real path.

Dependencies: WS-5 Phase A, WS-1 Phase B, WS-2 Phase A.

#### Phase C — Composition primitives, menus, threading (wave 3b, size L) *(amended)*

Scope is unchanged and all of it is still to do: drawing is GDI only, with no corner radius, alpha or shadow. This phase carries the Windows default look, because the themed tier draws on what it builds. Added: Mica under the client area once surfaces are composited; accent colour, contrast themes, text scale and the animation setting through `EnvironmentChanged`; system colours that follow contrast themes. *(backlog)*: remove the `core_shim.rs` scale workaround once WS-3 Phase B lands the core fix.

- Reimplement `Surface` on a compositor-backed path (DirectComposition or Windows.UI.Composition with Direct2D) so radius, alpha, shadow, `Shape` and `Transaction` are real.
- Pointer events with capture.
- `HMENU` menu bar and context menus.
- Task-dialog alerts.
- The waker, through a posted message to the existing message-only window.
- Dynamic windows.
- `EnvironmentChanged`.

Acceptance:

- The Phase C conformance scenarios pass.
- The themed gallery renders with antialiased rounded surfaces (a visual snapshot is committed as the baseline).
- A background-thread op post is observed natively.

Dependencies: WS-1 Phase C, WS-3 Phase A.

#### Phase D — Fluent chrome over Win32 (wave 4, size L) *(new)*

Implement WS-1 Phase D for a Windows 11 look (`DESIGN_SYSTEM.md` §3.2). Win32 has no native toolbar or navigation pane worth using, so this backend declares those capabilities off and the core's fallback compositions draw them; the work here is the window and the primitives they sit on.

- Custom title bar: extend the frame, handle `WM_NCCALCSIZE` and `WM_NCHITTEST`, keep the snap-layout flyout on the maximise button, and report `WindowInsetsChanged`. The title bar can host content.
- `SplitView` with a themed splitter, keyboard resizing and persisted positions.
- The overlay layer, with a dimming scrim for in-window dialogs.
- `Icon` mapped to Segoe Fluent Icons, falling back to Segoe MDL2 Assets and then the bundled set.
- Numeric weights on Segoe UI Variable; line height.
- A themed overlay scroll indicator over native scrolling.
- `layout_metrics()` from the Fluent values in `DESIGN_SYSTEM.md` §6.1, confirmed against WinUI Gallery, scaled per monitor.
- `capture` through `PrintWindow` with full content.
- Menu-bar policy: no menu bar unless the app opts in; when it does, a themed bar whose items open native `HMENU` popups.

Acceptance (on the Windows runner; Mica and text rendering checked on real hardware and recorded in the PR):

- The Phase D conformance scenarios pass.
- Hit tests over the custom title bar return caption, the three caption buttons and resize borders at the expected points, at 100% and 150%.
- The form and list scenes from WS-10 Phase A pass the `polish` assertions natively at 100%, 125% and 150%.
- A capture of the themed gallery shows antialiased 4px corners and Mica behind the navigation pane.

Dependencies: WS-1 Phase D, WS-5 Phase C, WS-2 Phase B. Owner decision D2 in `DESIGN_SYSTEM.md` §11.

#### Phase E — Appliance kinds on Win32 (wave 4b, size M) *(new, written by the coordinator)*

The Windows counterpart of WS-4 Phase E, in new modules of `crates/aluminium-windows`. Validated on CI's Windows job, as WS-5 D is.

Tasks (each with a native test and its capability turned on):

1. **WebView** on WebView2, with the same contract as WS-4 E: URL, app-decided navigation policy, new windows denied, title changes, `post_message` both ways. WebView2's Evergreen runtime is part of Windows 11, the D9 floor. Where it is absent the capability stays off; nothing is bundled (decision D2 rules out added runtimes).
2. **LogView**: a read-only monospace view with `AppendText`, the line cap and follow-tail, 10,000 lines without re-sending the text.
3. **Tray icon** through `Shell_NotifyIcon`: icon, tooltip, the menu from the menu model as its context menu, and the click event.
4. **Popover**: a borderless, themed flyout window anchored to a widget or to the tray icon, light-dismissed, with the contract's dismissal rules.
5. **Clipboard write** and **open URL** (`ShellExecute`), stubbed at the boundary in tests.
6. **`request_quit` and `QuitRequested`**, with close vetoes honoured.

Acceptance: the conformance scenarios for these kinds pass on Windows in CI and their expected-fail entries are deleted; a windowless app with only a tray icon stays running and quits through `request_quit`; `showcase-companion`'s scenes are captured on Windows.

Dependencies: WS-5 D, WS-1 D2. Uses WS-4 E's tests as the reference for behaviour.

---

### WS-6 — GTK backend

**Goal.** Take GTK from unexecuted to correct, then to full protocol coverage.

**Owns.** `crates/aluminium-gtk/**`.

**Environment.** Needs Linux: a native machine, a container with Xvfb, or the CI runner.

#### Phase A — Correctness, executed (wave 1, size L)

Tasks:

1. Split `linux.rs` into modules.
2. **Exact allocation (C5).** Replace `GtkFixed` with a canvas widget whose layout allocates each child exactly the core's frame and clips overflow. Use it for the window root, scroll content, surfaces and radio groups.
3. **Font units (C6).** Absolute pixel sizes in both the widget attributes and the measurer. Always apply the font the core measured with, including at the default size.
4. **Measurer (H5).** Word wrapping with a longest-word floor; cache results; refresh the base font when font settings change.
5. **Labels.** Ellipsize non-wrapping labels at the end.
6. **Surface.** Draw the border without shifting children. Click and hover through gesture and motion controllers. One application-level CSS provider updated once per batch.
7. **Appearance (H2).** Read the system colour scheme, emit `WindowAppearanceChanged` at creation and on change, and apply overrides, reporting per-window override as unsupported if GTK cannot do it.
8. **File dialogs.**
9. **Application id** configurable on `GtkBackend`.
10. **Contract fixes.** Radio row placement (M2); spin button update policy and digits derived from the step (M3); `GtkSwitch` centred at natural size; `GtkPasswordEntry`; monospace families.
11. Implement `BackendTestDriver` and native tests under Xvfb.

Acceptance (in CI under `xvfb-run`):

- `ALUMINIUM_SMOKE_MS=1500 cargo run -p gallery-rs` exits 0.
- For every widget in the gallery, the GTK allocation equals the last `SetFrame`. This is the key invariant.
- A label at size 13 has a 13-pixel font.
- A click on a clickable Surface produces `Clicked`.
- `WindowAppearanceChanged` is emitted at startup.
- Driver snapshots for the scripted form equal headless.

Dependencies: WS-1 Phase A. Starts immediately after it.

#### Phase B — Interaction vocabulary (wave 2, size L)

Implement WS-1 Phase B:

- Accessible labels and roles.
- Focus requests and focus controllers.
- Child order equal to document order.
- `Hidden`, `ControlSize` and `ButtonStyle` as CSS classes, default widget, tooltips, truncation.
- Scale change.
- `PlatformMetrics` from real minimum and natural sizes of prototype widgets, so the core never allocates below a GTK minimum.
- Integrate libadwaita if the owner approves (section 6, question 3).

Acceptance:

- The conformance suite passes under Xvfb.
- The accessible tree dump equals headless.
- No GTK allocation warning is logged while running the gallery at 320 × 400.

Dependencies: WS-6 Phase A, WS-1 Phase B, WS-2 Phase A.

#### Phase C — Menus, dialogs, primitives, threading (wave 3b, size L) *(amended)*

Scope is unchanged and all of it is still to do. Added *(backlog)*: hold the application with no windows when the app's policy says so, and keep app-owned timers firing; return `core.take_panic()` from `Backend::run`; real system colours through `PlatformMetrics::system_color` (today they are static placeholders); re-measure control metrics when the theme changes; confirm no control is allocated below its GTK minimum; the transient AT-SPI add for an accessibility-hidden widget on remap.

- `GMenu` menu bar and popover context menus.
- Alert dialogs.
- Pointer events.
- `Shape` through snapshot drawing; shadow and opacity.
- `Transaction` through CSS transitions and tick callbacks.
- The waker through the main context.
- Dynamic windows.
- `EnvironmentChanged`.

Acceptance: Phase C conformance scenarios pass; themed gallery renders; a background-thread op post is observed natively.

Dependencies: WS-1 Phase C, WS-3 Phase A.

#### Phase D — libadwaita and GNOME chrome (wave 4, size L) *(new)*

Implement WS-1 Phase D as a GNOME app (`DESIGN_SYSTEM.md` §3.3). Assumes owner decision D1 is "required by default"; if it is not, the libadwaita items become capabilities left off and the core's fallback compositions are used.

- Adopt libadwaita 1.5 or later behind a default cargo feature: `AdwApplication`, `AdwApplicationWindow`, `AdwStyleManager` for appearance, accent and contrast.
- The toolbar model on `AdwHeaderBar` inside `AdwToolbarView`, with a primary menu for secondary and app-level commands. No menu bar.
- `SplitView` on `AdwNavigationSplitView` and `AdwOverlaySplitView`, with their adaptive collapse.
- Alerts on `AdwAlertDialog`; the overlay layer; toasts through `AdwToastOverlay`.
- `SurfaceRole` as style classes (`card`, `boxed-list`, `navigation-sidebar`, `toolbar`).
- `Icon` mapped to symbolic icon names; numeric weights; line height.
- `layout_metrics()` read from the libadwaita stylesheet's own widgets (a preferences group, a boxed-list row, a header bar).
- With the feature off: header bar on `GtkHeaderBar`, split on `GtkPaned`, settings from the portal, everything else declared unsupported.
- KDE, per decision D3: follow the portal for colour scheme, accent, contrast and reduced motion, and the desktop's window-button layout. No Breeze imitation.
- `capture` through the widget paintable. *(backlog)*: Wayland, fractional scaling and a real desktop session, as far as the available machines allow; say what could not be run.

Acceptance (under Xvfb, with the libadwaita feature on and off):

- The Phase D conformance scenarios pass in both configurations, each against its own capability set.
- A test asserts each reported layout metric against the libadwaita widget it was taken from.
- The form and list scenes from WS-10 Phase A pass the `polish` assertions natively.
- No GTK or Adwaita warning is logged while running the gallery at 360 × 400.

Dependencies: WS-1 Phase D, WS-6 Phase C. Owner decisions D1 and D3.

#### Phase E — Appliance kinds on GTK (wave 4b, size M) *(new, written by the coordinator)*

The Linux counterpart of WS-4 Phase E, in new modules of `crates/aluminium-gtk`.

Tasks (each with a native test and its capability turned on):

1. **WebView** on WebKitGTK 6 behind a cargo feature that is on by default, with the same contract as WS-4 E. Without the feature the capability is off.
2. **LogView**: a read-only monospace `GtkTextView` with `AppendText`, the line cap and follow-tail, 10,000 lines without re-sending the text.
3. **Status item** as a StatusNotifierItem over D-Bus, with the menu from the menu model. Stock GNOME has no host for it: where none is registered the capability is off and the app is told so, which is the polite-guest rule of decision D3.
4. **Popover**, anchored to a widget with a preferred edge. Planned on `GtkPopover`; decided in wave 5 to stay on the core's overlay, painted with libadwaita's popover look (see "The GTK popover" below).
5. **Clipboard write** on `GdkClipboard` and **open URL** through the portal (`GtkUriLauncher`), stubbed in tests.
6. **`request_quit` and `QuitRequested`**, with close vetoes honoured.

Acceptance: the conformance scenarios for these kinds pass on Linux in CI and their expected-fail entries are deleted; `showcase-companion`'s scenes are captured on Linux for the capabilities that are on, and its fallback (the popover's content as a small window when there is no status-item host) is exercised by a test.

Dependencies: WS-6 D, WS-1 D2. Uses WS-4 E's tests as the reference for behaviour.

---

### WS-7 — Test infrastructure and CI

**Goal.** Build the test pyramid in section 3.5 so that every other workstream's acceptance criteria can be checked by a machine.

**Owns.** `.github/**`, `crates/aluminium-testkit/**` (new), `tests/conformance/**` (new), `tests/visual/**` (new), `docs/TESTING.md` (new), `deny.toml` (new).

#### Phase A — CI hardening and headless depth (wave 1, size M)

Tasks:

1. **CI.**
   - fmt and clippy on macOS, Linux and Windows.
   - An MSRV job at the declared version.
   - `cargo doc` with warnings denied.
   - `cargo deny`.
   - Native smoke jobs using `ALUMINIUM_SMOKE_MS` on all three operating systems (Linux under `xvfb-run`). The Windows and Linux jobs are non-blocking until WS-5 and WS-6 Phase A merge.
   - A slot for the TypeScript type-check that WS-8 supplies.
2. **Testkit crate.**
   - A scenario format (build an app; steps such as click, type, toggle, select, resize; snapshot assertions) with a runner for `HeadlessUi` and a generic runner over `BackendTestDriver`.
   - Golden mutation-stream snapshots for each of the eight Rust examples.
   - Layout snapshots at three window sizes.
3. **Reconciler oracle.** A property test generating random view trees and random sequences of rebuilds. After each step the headless native tree must equal the tree produced by mounting the final view fresh.
4. `docs/TESTING.md`.

Acceptance:

- CI is green with the new required jobs.
- The oracle runs 1,000 cases in under a minute.
- A deliberately injected bug (emitting a parent `Destroy` before its children) is caught, shown in the PR and then reverted.

Dependencies: WS-1 Phase A for the smoke hook and `inspect.rs`. Starts immediately after it.

#### Phase B — Native conformance and accessibility snapshots (wave 2, size M)

- Run the scenarios against each backend's driver and compare with headless.
- Add accessibility-tree dumps per platform.
- Make the native jobs required as each backend's Phase A lands.
- Add scenarios for every WS-1 Phase B feature.

Acceptance: the conformance job is required and green on each platform whose backend has merged Phase A; the scenario set covers every `Prop` and `Event` variant in WS-1 Phase B, checked by a test that enumerates the variants.

Dependencies: WS-4, WS-5 and WS-6 Phase A (drivers); WS-1 Phase B.

#### Phase C — Visual snapshots, polish assertions and benchmarks (wave 3b, size L) *(amended)*

Scope grows from the original (kept below) to cover the first two instruments in `DESIGN_SYSTEM.md` §9. Added:

- A `polish` module in the test kit: the metric assertions of §9.1 over tagged nodes (`spacing_on_scale`, `window_margin`, `form_columns_align`, `leading_edges_align`, `no_clipped_text`, `hit_targets`, `pixel_grid`, `button_order`, `contrast`), run headless against each of the three platform presets. `baselines_align` and `metric_matches_platform` wait for Phase D readbacks.
- `Step::Capture { name }` in scenarios, and the tolerance policy of §9.2: layout must match before pixels are compared; a perceptual per-pixel threshold; fail on area or connected-region size. Tune the starting thresholds against a seeded one-pixel padding change (must fail) and ten runs of an unchanged build (must pass), and record the result.
- Determinism: forced reduced motion, hidden caret, asserted default accent, `ALUMINIUM_TEST_OPAQUE_MATERIALS=1`.
- Baselines in `tests/visual/baselines/<runner-image>/`, and CI moved from `-latest` to pinned runner images.
- Capture uses each backend's existing in-process rendering until `BackendTestDriver::capture` lands in Phase D (macOS layer rendering and the GTK widget paintable exist in the native tests today; Windows has none, so Windows captures start in Phase D).
- *(backlog)*: scenarios for #12's 9 props and 8 events, removing them from `uncovered.txt` as each backend's Phase C lands; make the strict-layout oracle blocking; a retry or dedicated-runner strategy for macOS native tests that fail to take key focus on a machine in interactive use.

Original scope:

- Add window capture to the drivers.
- Per-OS-version baselines for the gallery and theme example in light and dark at 1× and 2×.
- A perceptual diff with an HTML report as a CI artifact, report-only until baselines are stable.
- Pinned runner images.
- Criterion benchmarks for reconcile and layout of a 1,000-row list, with a regression threshold.

Acceptance: the visual job uploads a diff report on every PR; an intentional one-pixel padding change is flagged; the benchmark job fails on a seeded 2× slowdown.

Dependencies: WS-7 Phase B; backends at Phase B; WS-9 Phase A for the layout metrics the assertions read.

#### Phase D — Conformance and polish checks for the design system (wave 4, size M) *(new)*

- Conformance scenarios for every WS-1 Phase D `Prop`, `Mutation` and `Event`, enforced by the coverage test.
- `baselines_align`, `metric_matches_platform` and `command_reachability` assertions; `polish` runs in the native conformance job on all three platforms.
- Wire the `no_literals` source lint and the rebuilt examples' scenes (supplied by WS-11 Phase B).
- Windows capture through the driver; goldens for the seven rebuilt examples in light and dark, at 1× and 2× (Windows also 1.5×). Still report-only.
- The HTML diff report gains the rubric of `DESIGN_SYSTEM.md` §9.3 as a checklist per scene, so the reviewing agent's findings are structured.

Acceptance: the coverage test passes with no Phase D entry in `uncovered.txt`; an injected 2pt misalignment of one form label fails `form_columns_align` headless and natively; an injected off-scale gap fails `spacing_on_scale`; the visual job uploads a report for all three platforms on every PR that touches a backend, a component or an example.

Dependencies: WS-7 Phase C, WS-1 Phase D; backends at Phase D for the native assertions.

#### Phase E — The polish gate (wave 5, size M) *(new)*

- Scenes for the gallery pages and both showcase apps (about 30), with a high-contrast subset.
- Visual goldens become blocking on macOS and Linux; on Windows once its captures have been stable for the wave. The rebaseline procedure (`rebaseline` label, report attached, reviewed) is documented and enforced by CI.
- A script that builds the three-platform contact sheets into `docs/design/screens/`.
- Support the wave-gate review: fresh captures for every scene on every platform, handed to the design lead; the scored reports are committed under `docs/design/reviews/`.

Acceptance: a PR that changes one scene's pixels without the `rebaseline` label fails; ten consecutive runs of `main` produce no visual failure; contact sheets for both showcases exist for all three platforms; each platform has a review report with every scene at 16 of 20 or better and no criterion at zero, or an open task per shortfall.

Dependencies: WS-7 Phase D, WS-11 Phase C.

---

### WS-8 — JavaScript and TypeScript bindings

**Goal.** Make the current TypeScript path trustworthy, then move it and the new Node and Bun bindings onto the tree-ops layer.

**Owns.** `crates/aluminium-js/**`, `crates/alu/**`, `packages/**`, `examples/*.ts`, `examples/tsconfig.json`, `docs/TYPESCRIPT.md`, and the new `crates/aluminium-capi/**`, `crates/aluminium-node/**`, `packages/aluminium-bun/**`.

#### Phase A — Harden the current path (wave 1, size M)

Only work that survives the Phase B rewrite.

Tasks:

1. **Fail loudly.** A root builder that throws, an unknown view kind, or an unhandled rejection during startup exits non-zero under `--headless`.
2. **Types.** Add `package.json` with a `typecheck` script. Replace the single untyped `V` in `index.d.ts` with per-widget builder types, so a method that a widget ignores is a compile error.
3. **Runtime basics.** `setTimeout`, `setInterval`, their clear functions and `console`, with the timers backed by core timers.
4. **Source maps** so stack traces point at the TypeScript source line.
5. **JS reactive runtime**, written but not yet wired in: signals with object identity, computed, effect with a disposer, batch, untrack, scopes and cleanup, with unit tests that run under Node and Bun.
6. Extend the end-to-end tests to the API that has no coverage today (`effect`, `batch`, `Scroll`, spacers, style props, window close, error paths).

Do **not** port the visual layer to `descriptor.rs`. That file is deleted in Phase B. Record the gap in `docs/TYPESCRIPT.md`.

Acceptance:

- A script whose root throws makes `alu run --headless` exit non-zero (test).
- `tsc --noEmit` passes on every example, and a `// @ts-expect-error` test proves `Button('x').placeholder('y')` is rejected.
- A `setTimeout` test passes in the end-to-end suite.
- A thrown error reports the correct TypeScript line.
- The reactive runtime's unit tests pass under Node and Bun.

Dependencies: WS-1 Phase A. Starts immediately after it.

#### Phase B — C ABI and QuickJS on tree ops (wave 3b, size L)

*(Amended note.)* Scope is unchanged: parity here means the primitive kinds and props that exist at `ds-base`. Themed controls and design-system components reach JavaScript in Phase D, after WS-3 Phase B. Do not port them by hand.

Tasks:

1. `aluminium-capi`: the C ABI in section 3.3, with a generated header and panics mapped to error codes.
2. A schema export from the core (kinds, props, events) and generated `index.d.ts`.
3. JS builders and reconciler (`Dyn`, `Show`, `List`, keyed lists) that emit op buffers through a `Host` interface, using the Phase A reactive runtime.
4. A QuickJS `Host`.
5. Delete `descriptor.rs`.
6. Full parity with the Rust API, including the visual layer.

Acceptance:

- All seven TypeScript examples pass the existing end-to-end suite on the new path.
- A test proves a signal holding an object returns the same object identity on two reads.
- A parity test enumerates the core's widget kinds and props and fails if the JS package lacks one.
- `descriptor.rs` no longer exists.

Dependencies: WS-3 Phase A.

#### Phase C — Node and Bun (wave 4, size L)

- `aluminium-node` on napi-rs and `packages/aluminium-bun` on `bun:ffi`, both using the worker model.
- An npm package layout with prebuilt binaries per platform.
- The example suite in CI on Node LTS and Bun, headless on all three operating systems and natively on macOS.

Acceptance: the seven examples pass on QuickJS, Node and Bun from one shared JS package; a native macOS run under Node opens the gallery and exits through the smoke hook; a test shows a 200ms busy loop in app code does not block a native window resize.

Dependencies: WS-8 Phase B; a waker in at least the macOS backend (WS-4 Phase C).

#### Phase D — The design system in TypeScript (wave 5, size L) *(new)*

- Generated typed wrappers for every composite kind WS-3 Phase B registers, from the schema export: props objects, slots as children, handlers as functions.
- `designKit({...})` and `theme` on `App` and `ThemeScope`, sent as `Op::SetTheme`. The kit object has the same fields as the Rust `DesignKit`.
- Register the wave 4 shell components as composite kinds (they were written after WS-3 Phase B's registration pass).
- Rebuild the seven TypeScript examples on the design system, mirroring WS-11 Phase B, and port one showcase.

Acceptance: the parity test covers composite kinds and fails if the JS package lacks one; each TypeScript example's headless native tree equals its Rust twin's; `tsc --noEmit` rejects a `Field` without a label; the examples pass on QuickJS, Node and Bun.

Dependencies: WS-3 Phase B, WS-8 Phase C, WS-10 Phase B.

---

### WS-9 — Design system: layout semantics, the kit and platform presets *(new)*

**Goal.** Give the theme the two things it lacks, spacing semantics and an idiom, make `Theme::system()` a real per-platform design system, and add the parameterised kit (`DESIGN_SYSTEM.md` §2 to §4 and §6).

**Owns (from wave 3).** `crates/aluminium-core/src/theme/**` except `theme/components.rs`; `src/style.rs`, `src/layout.rs`, `src/metrics.rs`, `src/responsive.rs`; `src/components/layout/**` (new); `docs/THEMING.md`, `docs/LAYOUT_AND_STYLE.md`.

#### Phase A — Design-system base (wave 3a, serial, size M)

Shared types and the layout floor, so that wave 3b can run in parallel. It touches no protocol type and no backend. No frame moves except through task 5.

Tasks:

1. Pure move: `Components`, `ButtonStyles`, `ComponentStyle`, `StateStyle` and `ControlState` from `theme/tokens.rs` to `theme/components.rs`.
2. `theme/layout.rs`: `LayoutMetrics` and `Space` (the semantic names in `DESIGN_SYSTEM.md` §6.1 plus the existing scale steps). `theme/idiom.rs`: `Idiom`, `Platform`, `ButtonOrder`, `FormStyle`, `LabelAlignment`, `MenuPlacement`, `SettingsPresentation`, with `Idiom::macos()`, `Idiom::windows()` and `Idiom::gnome()`, and the three starting `LayoutMetrics` tables from `DESIGN_SYSTEM.md` §6.1, so wave 3b can test under each idiom before the full presets exist. `Theme` gains `layout` and `idiom`.
3. `PlatformMetrics` gains `layout_metrics()` and `platform()` with default implementations; `DefaultMetrics` returns the macOS starting values. `ControlMetrics` gains `min_size`, `baseline` and `alignment_insets`, all defaulting to "none".
4. `Length` gains a `Space` case. `.gap()`, `.padding()` and `.margin()` accept `impl Into<Length>`; `f32` and `Edges` still convert. A token length is a reactive style value resolved against the theme in scope.
5. The app's root view fills the window. Re-bless the layout goldens and list every changed file in the PR.
6. `components/mod.rs` and `components/layout/`: `VStack`, `HStack`, `Inset`, and `Page` (fills, applies `Space::WindowMargin`).
7. Layout honours `ControlMetrics::min_size`, so flex shrink cannot take a control below it *(backlog)*.

Acceptance (headless):

- The gate passes. Apart from the goldens re-blessed for task 5, no existing frame assertion changes.
- In `counter.layout.txt` the label is vertically centred at all three window sizes; in `todo.layout.txt` the `Scroll` has a positive height and the footer sits at the bottom.
- `.gap(Space::Control)` resolves to the theme's value, and a theme switch that changes it emits `SetFrame` only.
- A `ThemeScope` with different layout metrics changes gaps inside its subtree and not outside.
- At 320 × 400 no control in the gallery has a frame below its `min_size`.

Dependencies: `wave2-done`. **Wave 3b branches from its merge commit, tagged `ds-base`.**

#### Phase B — Layout semantics (wave 3b, size M)

Owns `style.rs`, `layout.rs`, `metrics.rs`, `responsive.rs`, `components/layout/**`, `docs/LAYOUT_AND_STYLE.md`.

Tasks:

1. `Grid`, on taffy's grid support: shared column widths, token gaps, per-cell alignment.
2. `Align::Baseline`: rows align children's first baselines from `ControlMetrics::baseline`. `HStack` uses it by default.
3. Alignment rects: stacks align the visible edge of each control using `alignment_insets`. `DefaultMetrics` reports AppKit's values, so headless reproduces the fix for the ragged leading edge.
4. `Page`: clamp to `content_max_width`, scroll on overflow, pad by window insets (a constant until WS-1 Phase D's event exists).
5. Inherited `ControlSize`: a context value containers can set for their subtree.
6. Replace the two wall-clock layout tests with operation counts *(backlog)*.
7. `docs/LAYOUT_AND_STYLE.md`: lead with the primitives and tokens; the raw flexbox becomes the second half.

Acceptance (headless): a label, a text field and a button in an `HStack` share a first baseline; a label, a field and a button in a `VStack` share an alignment-rect leading edge; in a two-column `Grid` the first column is as wide as its widest label; a `Page` wider than `content_max_width` centres its content at that width and scrolls when shorter than its content; a control inside a small-size scope is measured at `ControlSize::Small`.

Dependencies: WS-9 Phase A.

#### Phase C — Design kit and platform presets (wave 3b, size L)

Owns `theme/**` except `theme/components.rs`, and `docs/THEMING.md`.

Tasks:

1. Token groups, second version: the added colour tokens, a six-step radius scale, `Elevation` levels, stroke widths, a contrast mode (`DESIGN_SYSTEM.md` §4.1). Existing field names keep working.
2. `theme/kit/`: perceptual colour ramps, `DesignKit`, `build()`, `validate()`, `serde` behind `wire`, TOML loading.
3. Presets `Theme::macos()`, `Theme::fluent()`, `Theme::adwaita()`: palette, type ramp, layout metrics, idiom, and which container styles each uses. `Theme::system()` selects by `PlatformMetrics::platform()`. The headless default stays the macOS preset with `DefaultMetrics`.
4. Built-in kits `DesignKit::aluminium()` and `DesignKit::fluent()`. `Theme::aluminium()` becomes the former's `build()`; list any token whose value changes.
5. `docs/THEMING.md`: the kit, presets, and how tokens flow to component styles.

Acceptance (headless):

- For 1,000 random kits, `build()` never panics and `validate()` either passes or names the failing pair.
- Every built-in theme passes the contrast assertion in light, dark and high contrast.
- A kit round-trips through TOML and through the wire encoding.
- Switching kits in `theme-rs` emits `SetProp`, plus `SetFrame` where metrics differ, and no `Create` or `Destroy`.
- With a test `PlatformMetrics` reporting each platform in turn, `Theme::system()` returns the matching preset; existing goldens are unchanged under the headless default.

Dependencies: WS-9 Phase A. Requests container styles from WS-2 Phase B.

#### Phase D — Platform defaults (wave 4b, size L) *(new)*

Make the default look polished and native on each platform, and make the house kit look designed. The audit this answers and every value below are in [`WAVE4B.md`](WAVE4B.md) §1 and §2. This phase adds tokens, metrics, preset values and layout rules. It adds no component and no control: the Windows flip, libadwaita, native chrome and the example rebuilds are other phases' work and must not be duplicated here.

Owns `theme/**` except `theme/components.rs`; `style.rs`, `layout.rs`, `metrics.rs`, `responsive.rs`, `components/layout/**`; `docs/THEMING.md`, `docs/LAYOUT_AND_STYLE.md`. Exceptions it relies on are in the overlap table: the token swap in `theme/components.rs`, the two `Surface` signatures, and applying a theme's window background in the runtime.

Tasks:

1. **Tokens and metrics** (`WAVE4B.md` §2.2), all additive: `ColorToken::AccentText` and `ColorToken::GroupBorder`, appended in that order at the end of `ColorToken::ALL` (they reach the wire with whoever next bumps `PROTOCOL_VERSION`; tell the coordinator); `ThemeMetrics::radius_group` with `MetricToken::RadiusGroup`; `LayoutMetrics::{window_margin_block, form_row_min_height, sidebar_row_height, row_gap}` with `Space::WindowMarginBlock`; `Theme::window_background: Option<Color>`; `ScrollMetrics { gutter, overlay }` from `PlatformMetrics::scroll_metrics()`, defaulting to `{ 0.0, true }`. Add `AccentText` on `WindowBackground`, `ControlBackground` and `GroupBackground` to `CONTRAST_PAIRS` as text.
2. **Preset values.** Change `Theme::macos()`, `Theme::fluent()` and `Theme::adwaita()` to the "Becomes" column of `WAVE4B.md` §2.3, §2.4 and §2.5, including the high-contrast overrides. Each changed line carries a comment naming its source. Rows marked "unchanged" are not touched. Where a row waits on WS-1 D2's text-on-accent colour, use it if it is on `main` and keep white with a `TODO(WS-1D2)` if not.
3. **Accent as text.** `AccentText` is `SystemColor::Accent` on macOS (with a native exception added to the exception table for light mode) and `SystemColor::Link` on Windows and Linux. In a kit it is the accent seed moved to 4.5:1 against the window, control, elevated and group backgrounds (the computation `Link` uses today); with `Accent::System` it is the platform preset's mapping. This closes the backlog item "Linux dark accent text variant".
4. **The kit builder** (`theme/kit/build.rs`, `WAVE4B.md` §2.6): `radius_group` is one and a half times the base radius, rounded to a half point (zero for `Sharp`); `GroupBorder` is the kit's `Separator` value; `window_background` is `Some(Color::Token(WindowBackground))`; the layout table becomes the 4pt grid in §2.6, times density. `DesignKit::aluminium()` takes the retuned neutral. Add `DesignKit::graphite()`, `DesignKit::sorbet()` and `DesignKit::paper()` with exactly the parameters in §2.6. Re-export the kit parameter types (`Neutral`, `RadiusScale`, `Density`, `TypeRamp`, `ElevationStyle`, `MotionStyle`, `FocusRing`, and the kit's `Stroke` as `KitStroke`) from `theme`. List every token of `Theme::aluminium()` whose value changes.
5. **Page width and margins** (`components/layout/page.rs`). `Page::width(PageWidth)`: `Readable` (the default; clamps to `content_max_width`, as today) and `Full` (no clamp). `Page` pads top and bottom by `Space::WindowMarginBlock` and the sides by `Space::WindowMargin`. Document that a page holding a split view, an editor or a multi-column layout uses `Full`.
6. **Token-taking API** *(backlog)*. `VStack`, `HStack` and `Grid` gain `.padding(impl Into<Insets>)` (`Page::margin` and the raw containers already take tokens; confirm). `Surface::corner_radius` and `border_width` take `impl Into<Length>` and resolve reactively, so a theme switch emits `SetProp` (the signatures are in `view/containers.rs`; see the overlap table).
7. **A kit owns its window.** Supply `Theme::window_background` and a headless test that a window whose root theme has one receives that background, and receives the platform default again when the theme changes to a preset. The runtime line that applies it is WS-3 B's, or this phase's by exception.
8. **Scroll gutter** *(backlog: "gallery right column clipped at 760pt")*. In `layout.rs`, when a `Scroll`'s content overflows on an axis and `scroll_metrics().gutter` is positive and not overlay, lay the content out with the cross-axis viewport reduced by the gutter. No change when the content fits or the gutter is zero. The backends report the metric (WS-4 D, WS-5 D, WS-6 D; `WAVE4B.md` §4).
9. **Scroll layout cost** *(backlog)*. A 500-row list in a `Scroll` costs about 20 ms per update in release builds, five times a plain column. Profile `layout.rs` and the layout pass, find why a one-row change re-measures or re-lays-out the rest, and fix it. Record the cause in the PR. The target is in the acceptance.
10. **`Grid` collapse** *(backlog: "stack when narrower")*. `Grid::collapse(GridCollapse::Stack)`: when the grid's own available width is less than the sum of its columns' minimum widths plus gaps, it lays its cells out as one column in row-major order. The decision uses the grid node's width, not the window's. Tell WS-10 so `Form` can drop its window-width fallback.
11. **Font-metric estimates** *(backlog)*. The item "default `font_metrics` can exceed the measured line height" appears fixed (`metrics.rs` has the short-line test from the WS-9 A review). Confirm, and close it in the PR with the test's name; fix it if not.
12. **Docs.** `docs/THEMING.md`: the fill-versus-text rule, the new tokens, the four built-in kits with their parameter table, and a "sources" table per preset. `docs/LAYOUT_AND_STYLE.md`: `PageWidth`, the block margin, the scroll gutter, `Grid` collapse.

Acceptance (headless unless stated):

- **Values.** A table-driven test asserts every "Becomes" value of `WAVE4B.md` §2.3 to §2.5 against the three presets, and the §2.6 parameters against the four kits. The test file is the single place those numbers are repeated.
- **Contrast.** `Theme::contrast_issues` is empty for the three presets and the four kits in light, dark and high contrast, apart from native exceptions, each of which is listed in the PR with its ratio. `AccentText` on the window is at least 4.5:1 for every kit and, using the reference colours, for Fluent and Adwaita in both appearances (the macOS light exception is the only one).
- **On the grid.** For each kit at each density, every `LayoutMetrics` spacing value is a whole number of points, and at `Regular` a multiple of 4.
- **Kits.** For 1,000 random kits `build()` still never panics; `radius_group` is never below the control radius; each new kit round-trips through TOML.
- **Window.** The task 7 test. On macOS (native, attached capture) the Aluminium kit's window, title bar and sidebar are one colour family in light and dark.
- **Page.** A `Readable` page wider than `content_max_width` centres its content; a `Full` page does not clamp; top and bottom padding equal `window_margin_block` under each preset. Existing goldens move only where `window_margin_block` differs from `window_margin` (Adwaita); list them.
- **Gutter.** With a test `PlatformMetrics` reporting a 17pt non-overlay gutter, the gallery at 760 × 560 has no frame whose right edge passes the scroll viewport's inner width; with a zero gutter every frame is unchanged from `main`.
- **Scroll cost.** An operation-count test: changing one row's text in a 500-row list inside a `Scroll` measures at most 3 leaves and visits at most 2 × the tree depth in layout nodes. The release benchmark in `bench_list.rs` reports no more than 2× the plain-column time; state both numbers, before and after.
- **Grid.** A two-column grid narrower than its columns' minimums stacks; widening it restores two columns with no `Create` or `Destroy`.
- **Tokens in props.** Switching between two themes with different `RadiusGroup` and stroke values emits `SetProp` for a `Surface` built with token radius and border, and nothing else.
- **Before and after captures on all three platforms**, attached to the PR and committed by WS-7: the gallery, the settings scene and the theme example under `Theme::system()` and under `Theme::aluminium()`, in light and dark. macOS from this Mac; Windows and Linux from the PR's CI artifacts (add the `native` label).
- The gate passes. Every changed snapshot is listed with a one-line reason.

Dependencies: `main` with WS-2 C merged (for the `components.rs` exception) and WS-10 B's API pushed. Better with, but not blocked by, WS-1 D2's colours and the backends' `ScrollMetrics`. The WS-11 Phase C apps consume its tokens.

---

### WS-10 — Semantic components *(new)*

**Goal.** The components apps are built from, so that one definition renders in each platform's paradigm (`DESIGN_SYSTEM.md` §5).

**Owns.** `crates/aluminium-core/src/components/content/**` and `src/components/shell/**` (both new), `docs/COMPONENTS.md` (new).

#### Phase A — Content components (wave 3b, size L)

Built on the protocol as it stands at `ds-base`, so it needs nothing from WS-1 Phase D.

Tasks:

1. `Form`, `Section`, `Field` (label, control, help, error, required), `Field::toggle`, `LabeledContent`. Three presenters selected by `theme.idiom.form_style`: grouped rows, label column (stacked labels until WS-9 Phase B's `Grid` merges), and label above control. `FormStyle::Automatic` follows the idiom.
2. `Group`: a titled container with the theme's group style.
3. `List` and `ListRow`, first version: keyed rows in a `Scroll`, single and multiple selection, arrow-key navigation, Return to activate, a context-menu hook, list and list-item accessibility roles. Not virtualised; documented as suitable for hundreds of rows. `Table` with column headers if time remains.
4. `EmptyState` (icon, title, message, action), `Banner` (severity, action, dismiss), `ProgressView` (inline and labelled).
5. Every component tags its nodes for the `polish` assertions and follows rule 10.
6. `docs/COMPONENTS.md`.

Acceptance (headless, each under the three idioms and layout-metric tables from `ds-base`; the full presets arrive with WS-9 Phase C):

- A reference form passes `form_columns_align`, `spacing_on_scale` and `no_clipped_text` (assertions from WS-7 Phase C; use local copies until it merges).
- In the accessibility tree every control in a `Field` is labelled by its field's label, and help text is its description.
- Switching idiom re-presents a form without losing field values or focus.
- In a `List`, arrow keys move the selection, Return fires activation, and a 500-row list mounts within a fixed operation budget.
- An `EmptyState` is centred in its container at three window sizes.
- No numeric or colour literal in `components/content/**` without a justifying comment (rule 11).

Dependencies: WS-9 Phase A.

#### Phase B — Shell components (wave 4, size L)

Tasks:

1. `Command`, `Commands`, `CommandGroup`. The menu bar (#12's `MenuBar`), toolbar items, context menus and `Button::command` all derive from commands. Standard groups per idiom.
2. `Toolbar` and `ToolbarItem` with placements, on `SetToolbar` where the backend has it and on a composed bar where it does not.
3. `NavigationSplit`, `Sidebar` (sections, items, badges), `Tabs`, `Inspector`, on `SplitView`, with collapse at compact width.
4. `Settings` and `SettingsPane`, presented as a window, a page or a dialog by idiom, with the platform's shortcut and menu entry.
5. `Alert` buttons by role on #12's alerts, with order, Return and Escape from the idiom; `Dialog` for custom content; `Toast` and its queue on the overlay layer; `StatusBar`.
6. `Window::toolbar`, `Page::title`, and `App::name`.
7. Replace Phase A's styled group background with `SurfaceRole`.

Acceptance (headless, per idiom and for three synthetic capability sets):

- Every declared command is reachable (`command_reachability`).
- An alert with default, cancel and destructive buttons is ordered per idiom, Return and Escape map correctly, and the destructive button is never the default.
- A `NavigationSplit` collapses at compact width and keeps its selection; expanding restores the divider position.
- `Settings` opens as a window, a page or a dialog according to the idiom, from the platform's shortcut.
- With toolbar and split-view capabilities off, the same app definition mounts through the fallback compositions and passes the same assertions.
- A toast is announced in the accessibility tree and dismissed after its timeout without stealing focus.

Dependencies: WS-1 Phase D, WS-10 Phase A, WS-2 Phase B. Native verification happens in WS-11 Phase C against backends at Phase D.

---

### WS-11 — Examples and showcase apps *(new)*

**Goal.** Make every example and test window look like a finished app on each platform, and add two showcases that exercise the whole information architecture (`DESIGN_SYSTEM.md` §8).

**Owns.** `examples/*-rs/**`, `examples/showcase-*/**` (new), `docs/EXAMPLES.md`. Regenerates the example goldens it changes.

#### Phase A — Triage (wave 3b, size S)

With the API at `ds-base` only: replace literal colours with tokens and literal font sizes with text roles; use `Page` and `VStack` where they fit; drop headings that repeat the window title; replace the colour swatch's block characters with a `Surface`; correct doc comments that describe layout the old root sizing never produced.

Acceptance: no example contains an `Rgba` literal for text or a `font_size` call; every example passes its scenario; before-and-after captures on macOS are attached to the PR and added to `docs/design/screens/`.

Dependencies: WS-9 Phase A.

#### Phase B — Rebuild the small examples (wave 4, size M)

Rebuild counter, temperature, colors, calc, tictactoe, todo and crud as the table in `DESIGN_SYSTEM.md` §8.1 describes, on WS-10 Phase A's components and the themed tier. Supply the `no_literals` lint as a test and each example's capture scenes for WS-7 Phase D to wire.

Acceptance: the lint passes for all seven; each passes the `polish` assertions headless under all three presets; captures on macOS, and on Windows and Linux from CI, are attached to the PR.

Dependencies: WS-10 Phase A, WS-2 Phase B, WS-9 Phases B and C.

#### Phase C — Gallery and sample apps (wave 4b, size L; four agents, one per crate) *(moved forward from wave 5 and specified)*

Each agent's buildable specification is a subsection of [`WAVE4B.md`](WAVE4B.md) §3: wireframes for every page, the components used with the phase each comes from, the named capture scenes, what differs per platform, and acceptance. §3.1's rules apply to all of them.

| Agent | Crate | Size | Spec | Scenes | Needs from WS-10 Phase B |
|---|---|---|---|---|---|
| C1 | `examples/gallery-rs` (rebuilt): a sidebar app, nine pages, a state matrix per page, a metrics overlay | L | §3.2 | 19 | `NavigationSplit`, `Sidebar`, `Tabs`, `Inspector`, `Toolbar` and placements, `Commands`, `Alert` roles, `Dialog`, `Toast`, `StatusBar`, `Page::title`, `App::name`, `ListRow::icon(Icon)` |
| C2 | `examples/showcase-notes` (new): folders, note list, editor | L | §3.3 | 11 | three-pane `NavigationSplit`, `Sidebar` badges and footer, `Toolbar` with search, `Commands::standard()` with shortcuts and `confirm`, `Alert` with suppression, `Toast` with Undo, `StatusBar`, `Settings`, the `List` keyboard additions |
| C3 | `examples/showcase-settings` (new): five panes, every field type; then `examples/showcase-companion` (new): a windowless menu-bar app | M, then M | §3.4, §3.6 | 10, 6 | `Settings` and `SettingsPane`, `Section::rows_keyed`, `Alert` roles; for the companion also `Commands`, `Toolbar`, `Toast` |
| C4 | `examples/theme-rs` (rebuilt): the kit playground | M | §3.5 | 9 | `Toolbar` with a principal item, `Tabs`, `StatusBar`, `Toast` |

The companion is the one addition to `DESIGN_SYSTEM.md` §8.2. It is justified in `WAVE4B.md` §3.6: it is the only in-tree consumer of the windowless start, status item, popover, `LogView` and `WebView`. It starts on macOS when WS-4 Phase E merges and gains Windows and Linux as WS-5 E and WS-6 E land. If those slip it moves to wave 5 and blocks nothing.

Each agent also supplies its scene file for WS-7 D, its section of `docs/EXAMPLES.md` (which rows of `DESIGN_SYSTEM.md` §5.2 its scenes cover), and its line in the workspace manifest and the CI smoke list.

Acceptance (per app in `WAVE4B.md` §3; in common):

- Runs natively on the three platforms. Every scene is captured in light and dark at 1× and attached to the PR. Windows and Linux captures come from CI.
- Headless, under each of the three presets: the app's scenario passes, `polish` passes on every scene, `command_reachability` passes, and `no_literals` passes.
- The accessibility tree of each scene is snapshotted and every interactive node has a label.
- Together the apps exercise every row of the mapping table in `DESIGN_SYSTEM.md` §5.2 except Table, checked by the list in `docs/EXAMPLES.md` (`WAVE4B.md` §3.7).
- A shell component that has no native peer yet on a platform is shown through its fallback composition and the PR says which.

The three-platform contact sheets, gating goldens and the scored design review (§9.3, 16 of 20 per scene) stay with WS-7 Phase E in wave 5.

Dependencies: WS-10 Phase B's API on `main` to start, and its implementation to finish. WS-9 Phase D for the tokens marked 9D. Backends at Phase D for native chrome; each app must also pass through the fallback compositions. WS-4 E, WS-5 E and WS-6 E for the companion only.

---

## 5. Sequencing

| Wave | Runs in parallel | Unblocks |
|---|---|---|
| **0** (serial, about one session) | WS-1 Phase A | everything |
| **1** | WS-1 Phase B · WS-2 Phase A · WS-4 Phase A · WS-5 Phase A · WS-6 Phase A · WS-7 Phase A · WS-8 Phase A | backends on the new vocabulary; native conformance |
| **2** | WS-3 Phase A · WS-1 Phase C (rebases on WS-3) · WS-4 Phase B · WS-5 Phase B (optionally two agents) · WS-6 Phase B · WS-7 Phase B | themed controls; bindings |
| **3a** (serial, about one session) | WS-9 Phase A, tagged `ds-base` | the design-system types every wave 3b phase shares |
| **3b** | WS-1 Phase D · WS-2 Phase B · WS-4 Phase C · WS-5 Phase C · WS-6 Phase C · WS-7 Phase C · WS-8 Phase B · WS-9 Phase B · WS-9 Phase C · WS-10 Phase A · WS-11 Phase A | native chrome; shell components; composites below the seam; Node and Bun |
| **4a** | WS-1 Phase D2 · WS-2 Phase C · WS-3 Phase B · WS-4 Phase D · WS-4 Phase E · WS-5 Phase D · WS-6 Phase D · WS-7 Phase D · WS-8 Phase C · WS-10 Phase B · WS-11 Phase B | the gallery and sample apps; the Windows themed default; Appliance on macOS |
| **4b** (starts when WS-10 Phase B's API is on `main`) | WS-9 Phase D · WS-11 Phase C (four agents) · WS-5 Phase E · WS-6 Phase E | the polish gate; the design system in TypeScript |
| **5-0** (first) | W5-B1 (`LogSender`, log wrapping) · W5-B2 (window autosave, focus and activation; an open menu is a snapshot) · W5-B3 (`AlertBehavior`, `WindowActivation`) | Appliance, the first app built on the toolkit |
| **5a** and **5b** (side by side) | 5a: a trustworthy test harness (WS-7, with driver hooks from WS-4, WS-5 and WS-6) · 5b: widget fixes on AppKit, Win32, GTK and in the core layout, and WS-2 Phase C2 | the polish gate; wave 6 builds on 5b's list and form fixes |
| **5c** | WS-7 Phase E, the polish gate | wave 6 |
| **6** | Seventeen phases, two at a time: the virtualised list and table, the date and colour pickers, the terminal cell grid, form-row icon and subtitle, and WS-8 Phase D. See [`WAVE6.md`](WAVE6.md) §9. | — |

Rows for waves 3 onwards were re-planned on 2026-12-12 (`DESIGN_SYSTEM.md` §10 explains the changes), and waves 5 and 6 on 2026-12-15 by the owner (see "Wave 5" and "Wave 6" below). The original plan had WS-2 B, the three backend Phase Cs, WS-7 C and WS-8 B in wave 3, and WS-8 C alone in wave 4.

Merge order inside wave 1: WS-1 Phase B first among the core workstreams, then WS-2 Phase A. The three backend phases, WS-7 and WS-8 are file-disjoint and merge in any order.

Merge order inside wave 2: WS-3 Phase A before WS-1 Phase C.

Merge order inside wave 3b: WS-2 Phase B before WS-9 Phase C and WS-10 Phase A wherever they requested container styles; WS-9 Phase B before WS-10 Phase A's label-column form switches to `Grid`. Everything else is file-disjoint. Eleven phases run at once, so the coordinator should stagger them: the three backend Phase Cs and WS-8 Phase B can start from `wave2-done` while wave 3a is in review.

Merge order inside wave 4a: WS-1 Phase D2's task 1 first, since WS-4 Phase E and the Appliance client wait on it. WS-5 Phase D's native pins before WS-2 Phase C's flip. WS-3 Phase B publishes its one-line registration early, so WS-10 Phase B registers its own kinds; whatever is left is registered by WS-8 Phase D.

Merge order inside wave 4b: WS-2 Phase C before WS-9 Phase D (the `components.rs` token swap). WS-9 Phase D before the WS-11 Phase C agents finish, so their captures show the new defaults; they start without it. WS-4 Phase E before the companion starts. The four WS-11 C agents are file-disjoint except for one line each in the workspace manifest and `docs/EXAMPLES.md`. Wave 4b was planned on 2026-12-13; the original plan had WS-11 Phase C in wave 5 and no WS-9 Phase D.

**Wave 5** (the owner's order, 2026-12-15). It starts from `wave4-done` and has three steps. Its phases were written by the coordinator; agents run two at a time.

- **5-0, blockers.** What Appliance, a windowless macOS menu-bar app, could not work without. B1: text can be appended to a log from any thread, and a log can leave long lines unwrapped. B2: a window's saved frame is named by the app and is opt-in, windows can be focused, and a menu that is open is a snapshot that runs what it showed. B3: what an alert blocks, and whether opening a window activates the app, are typed choices with defaults that hold fully (rule 16 in §4.0).
- **5a, a trustworthy harness.** The production-driver reference uses the driver's platform metrics. Drivers hold alerts open and type into toolbar search. The parked scenes are back. Expected failures are a checked list with owners. The headless baselines block merges on all three platforms.
- **5b, widget fixes.** Per backend: macOS 26 button styles and text measurement; a drawn Fluent command bar, segmented-control accessibility and alert keys on Win32; popovers (see "The GTK popover" below) and split-view accessibility on GTK. In the core: list rows that cut their text with an ellipsis and keep the accessory whole, nested split views, baselines and alignment, `.grow()` on log and web views. WS-2 Phase C2 makes containers use elevations.
- **5c, the polish gate.** WS-7 Phase E as specified in §4, once 5a is done. It ends with the owner's sign-off and the tag `wave5-done`.

WS-8 Phase D was in wave 5 and is now in wave 6.

**The GTK popover** (decided 2026-12-16, phase 5b-4). A popover on GTK is a surface in the window's overlay layer, not a `GtkPopover`.

- *Why.* A `GtkPopover` is a popup surface, which the window system stacks above everything drawn in its window, and `AdwAlertDialog` is drawn in the window. An alert asked for while a popover is open would be under it. Tested with GTK 4.22.4 and libadwaita 1.9.1: the alert is hidden on X11 and on Wayland, and on X11 a real click on the part that is covered does nothing. (Whether the click is lost on Wayland too is not known: none could be injected there.) An alert has to be readable and answerable whatever is open, and hiding the popover while one is up would lose what the user was doing.
- *What it looks like.* The `Popover` surface role paints libadwaita's own popover: background, 15-point corners, hairline and shadow. A test compares it with a real `GtkPopover` in light and dark. It has no arrow.
- *The cost.* A popover cannot reach past its window's edge, so one larger than a small window is cut off. The popup of a drop-down inside it is GTK's own and can.
- *When to look again.* When GTK or libadwaita lets an alert stack above an open popover.

**Wave 6.** The design is in [`WAVE6.md`](WAVE6.md): the widgets in §3 to §7, the phases with their order, owned files and acceptance in §9. The shared protocol phase comes first, so the wire version rises once. WS-8 Phase D keeps the specification in §4; `WAVE6.md` §8 brings it up to date, splits it in two, and wins where they differ.

**Critical path.** WS-1 A → WS-1 B → WS-3 A → WS-8 B → WS-8 C for bindings, unchanged. WS-9 A → WS-10 A → WS-10 B → WS-11 C for the default look, with WS-9 D beside WS-11 C from wave 4b. WS-5 C → WS-5 D, with WS-2 B beside it, for Windows. Windows is still the longest and riskiest chain, and now also carries the platform-default look there; if agent capacity is limited, staff it first.

**What a user can see after each wave.**

- After wave 1: all three backends run in CI; Windows and GTK pass a basic form scenario; macOS has a real menu bar and working edit shortcuts; themes and semantic colours exist in Rust.
- After wave 2: accessibility, focus, tab order, tooltips and control variants on all three platforms; dark mode on Windows and GTK; platform-accurate control sizing; background threads can update UI.
- After wave 3: menus, alerts, animation and the themed tier on all three platforms, with rounded, antialiased Fluent controls on Windows; examples that fill their windows, follow dark mode and use the type ramp; grouped forms, real lists and empty states; the design kit; a first visual diff report; TypeScript at parity on QuickJS for primitives.
- After wave 4a: toolbars, sidebars, split views and unified title bars on all three platforms; Fluent themed controls as the Windows default; libadwaita on Linux; the seven small examples rebuilt with no hand-tuned numbers; a windowless menu-bar app with a web view, a log view and a popover on macOS; Node and Bun.
- After wave 4b: a gallery with a page per area and every control state; a Notes app and a Settings app that look like each platform's own; the kit playground with four built-in kits; a menu-bar companion on all three platforms; group, card and accent colours, form rows and margins tuned per platform; captures of about 55 scenes in light and dark on three platforms, report-only.
- After wave 5: logs, windows, menus and alerts that a background app can rely on; the widget faults found in wave 4 fixed; the same scenes as blocking visual goldens, with three-platform contact sheets and a scored design review.
- After wave 6: tables of a million rows, and lists too where the app asks for it; date and colour pickers; a terminal grid; icons and subtitles on form rows; the design system, with commands, toolbars and alerts, in TypeScript.

**Not in this plan** (each is a later workstream once the above lands): drag and drop, and with it dragging rows to reorder them; right-to-left layout (new APIs already use leading and trailing); bundled-resource images; iOS and Android; a WinUI 3 backend; a Qt backend for KDE. Moved into the plan by the 2026-12-12 amendment: tabs, split view and toolbar (WS-1 D, WS-10 B), overlay layout (WS-1 D), and a cross-platform icon set (WS-1 D). Moved into the plan on 2026-12-15: the virtualised list and table, and the date and colour pickers (wave 6); popovers arrived in waves 3 and 4.

**Not Aluminium's job:** packaging, signing, distributing and updating apps. Appliance does that: it is the runtime, packaging and distribution layer on top of Aluminium, for apps in general. Aluminium builds no packaging tool. Appliance may later ask for the hooks it needs from the toolkit, such as the bundle id, the manifest and resource paths.

---

## 6. Open questions for the owner

**2026-12-12.** `DESIGN_SYSTEM.md` §11 restates questions 1, 2, 3, 8, 10 and 11 below as decisions D2, D4, D1, D9 and D6, each with options, a recommendation and consequences, and adds D3 (KDE), D5 (form style on macOS), D7 (the design system in bindings) and D8 (icons). Answer them there. Questions 4 to 7, 9 and 12 to 14 are unchanged.

1. **Windows strategy.** The plan keeps a Win32 window host and defaults most controls to the themed tier, with comctl32 v6 as the opt-in native tier. The alternative is a WinUI 3 backend, which would give real Fluent controls but adds a Windows App SDK runtime dependency and relies on Rust support for XAML that would need a spike to verify. Is the themed-by-default approach acceptable for Windows, or do you want a time-boxed WinUI 3 spike before WS-5 Phase C?
2. **What `Auto` means.** The proposed default is native on macOS and Linux, themed on Windows for the kinds in the section 3.1 table. Would you rather the out-of-the-box default be native everywhere, with themed strictly opt-in?
3. **libadwaita.** Adopting it gives the current GNOME look, a proper style manager for dark mode and accent colour, and better defaults. It adds a dependency and makes apps look GNOME-specific on KDE. Recommended: on by default behind a cargo feature. Agree?
4. **Node and Bun threading model.** The plan runs app JavaScript in a Worker and the UI on the main thread, with asynchronous ops. Handlers cannot synchronously veto, and the entry point is `run('./app.ts')` rather than inline code. Is that developer experience acceptable?
5. **The reactive graph for JavaScript moves into JavaScript.** The TS and Rust signal implementations then share semantics by test suite, not by code. Agree?
6. **QuickJS and `alu`.** Keep as a zero-install runner and CI target after Node and Bun land, or retire it?
7. **The iOS scaffold.** It is currently broken against the protocol and has never run. Recommended: keep it compiling through wildcard arms, freeze it, and exempt it from new protocol work until desktop is solid. Or remove it from the workspace?
8. **Minimum OS versions.** The code already calls a macOS 14 API and looks up a glass view class by name at runtime. What are the floors for macOS, Windows (Mica needs Windows 11) and GTK (the plan assumes 4.10 or later for file dialogs)?
9. **MSRV.** The workspace declares 1.95 because of the TypeScript transpiler dependency. Should `aluminium-core` and the backends carry a lower, separately tested MSRV?
10. **Where Windows and Linux agents run.** WS-5 and WS-6 cannot be verified on this Mac. Is there a Windows machine or VM and a Linux container available to agents, or should they rely on CI round trips (slower, but workable once WS-7 Phase A lands)?
11. **Visual baselines.** Store in the repository, in Git LFS, or as CI artifacts? And when should a visual diff start blocking merges?
12. **Quit policy.** Today the app always quits when the last window closes. The plan makes this configurable. Should the macOS default follow the platform convention (stay running) or stay as it is?
13. **Stability promise.** Once the foundation phase lands, should the Rust API follow semver with `cargo-semver-checks` in CI, and when do you intend to publish the crates?
14. **Next widgets.** After this plan, which of the missing kinds in H16 matter most to you? A virtualized list or table is the usual first need and the largest piece of work.
