# A tour of the examples

The `examples/` directory is a learning path: eight small apps, ordered
roughly by how much of the library each one exercises, plus `theme-rs`, a
tour of the theme engine. Seven of the eight exist twice — once in Rust (a
workspace crate, `examples/<name>-rs/`) and once in TypeScript
(`examples/<name>.ts`, run with the `alu` CLI) — with the same state,
behaviour and handlers. They are no longer line-for-line ports: the Rust
versions have moved to the design system (below) and differ in structure
where it gives them better primitives, such as the colour swatch and
calc's keypad. The eighth, the gallery, is Rust-only and doubles as the
manual QA app for backends.

**Layout and type come from the theme.** The Rust examples take their
spacing, text sizes and colours from the design system rather than from
numbers. Most windows use `Page` as their content root (it fills the window
and applies the platform's window margin); todo narrows its margin to the
16pt `Space::Lg` step, and `theme-rs` keeps a raw `Row` of sidebar and
scroll view, which a page does not fit. `VStack` and `HStack` space their
children by `Space::Control` unless told otherwise, headings use a
`TextRole`, and secondary text uses `ColorToken::SecondaryLabel`. A
number left in an example carries a comment saying why no token fits. The
TypeScript ports still use the literal values; they follow when the design
system reaches the bindings.

Every example runs on real native widgets, and every one also runs
headlessly for CI: set `ALUMINIUM_HEADLESS=1` for Rust, or pass `--headless`
to `alu run` for TypeScript. Headless runs build the UI against the
in-memory backend, validate the [backend contract](BACKEND_CONTRACT.md)'s
invariants, and exit — no display needed.

```sh
# Rust                                  # TypeScript
cargo run -p counter-rs                 cargo run -p alu -- run examples/counter.ts
ALUMINIUM_HEADLESS=1 cargo run -p counter-rs
                                        cargo run -p alu -- run examples/counter.ts --headless
```

The same two commands work for every example below — substitute the name.
New here? Start with [getting started](GETTING_STARTED.md); the concepts the
examples lean on are covered in [reactivity](REACTIVITY.md),
[layout and style](LAYOUT_AND_STYLE.md), and the
[widget reference](WIDGETS.md).

## 1. counter — signals and dynamic props

```sh
cargo run -p counter-rs
cargo run -p alu -- run examples/counter.ts
```

The canonical first app: one signal, a label that re-renders from it, and a
Reset button that greys itself out at zero. Demonstrates the core loop —
reading a signal inside a closure subscribes it; writing the signal patches
exactly the native widgets that depend on it.

Worth stealing:

* **`Text::dynamic` / `Text(() => …)`** for reactive labels — one effect,
  one native label patched in place, no rebuild.
* **`enabled` takes a closure**, not a bool — the disabled state is a live
  binding, so there is no "remember to re-enable" bookkeeping anywhere.

```rust
Button::new("Reset")
    .on_click(move || count.set(0))
    .enabled(move || count.get() != 0)
```

The count is centred in the window by a `VStack` that grows to fill the
`Page` and centres its children on both axes.

## 2. temperature — two-way bindings without update loops

```sh
cargo run -p temperature-rs
cargo run -p alu -- run examples/temperature.ts
```

The 7GUIs bidirectional converter: two `TextInput`s, each bound to its own
string signal; editing either one converts and writes the *other*. A `show`
hint mounts while a field holds unparseable text, and preset buttons set
both fields inside `batch`.

Worth stealing:

* **`bind` + `on_input` for bidirectional editing.** `bind` writes the
  edited field's signal first, then `on_input` runs with the new text and
  writes the other signal. Since `on_input` fires only for user edits —
  never for programmatic sets — there is no feedback loop *by construction*,
  with no effect watching both fields to chase its own tail.
* **`batch` for multi-signal writes**: presets set Celsius, Fahrenheit, and
  the hint in one notification pass, so subscribers see a single consistent
  update.

```rust
TextInput::new()
    .bind(celsius)
    .on_input(move |text| edit(Field::Celsius, text))
    .grow()
```

## 3. todo — lists, memos, and empty states

```sh
cargo run -p todo-rs
cargo run -p alu -- run examples/todo.ts
```

A todo list that touches most of the API in ~150 lines: Enter-to-add via
`bind` + `on_submit`, a scrolling `list(...)` of checkbox rows, `memo`-derived
counts, a `show(...)` empty state, and two buttons with reactive `enabled`.

Worth stealing:

* **Plain data in one signal.** Items are a `Vec<Todo>` (a plain array in
  TS) with stable `id`s; rows are rebuilt from it by `list`, so items need
  no reactive machinery of their own — handlers address an item by id.
* **Memos as change filters**: `remaining`/`completed` only notify the
  footer when the *count* changes, so renaming a todo never re-renders it.
* **`Copy` handler closures** (Rust): a closure capturing only `Copy` signal
  handles is `Copy` itself, so one `add` closure serves both the Add button
  and the input's `on_submit`.

```rust
.child(Scroll::new(list(
    move || todos.get(),
    move |_, todo| todo_row(todos, todo),
)))
```

Note the argument orders differ across languages: Rust's `list` render
closure receives `(index, &item)`; the TS `List` render receives
`(item, index)`. And TS `Signal.update(f)` takes a function returning the
*new* value, where Rust's `update` mutates in place.

## 4. colors — derived state and a dynamic surface

```sh
cargo run -p colors-rs
cargo run -p alu -- run examples/colors.ts
```

An RGB mixer: three `Slider::bind` channels, a memoized `(r, g, b)` tuple, a
hex readout, preset buttons via `batch`, and a "web safe" checkbox that
snaps the mix to multiples of 51.

Worth stealing:

* **Derive, don't write back.** The web-safe snap happens in the memo, never
  by writing the channel signals: check the box and the swatch snaps while
  the sliders keep their exact positions; uncheck and the original mix
  returns. Snapping the signals themselves would destroy that information.
* **A swatch is a `Surface`.** Its fill is a dynamic prop that reads the
  memo, so a slider drag patches one native view's background — and the
  hex and rgb labels under it are dynamic-prop `Text`s that just patch
  too. Nothing is rebuilt. (The TypeScript port still draws the swatch with
  block characters in a `Dyn`, rebuilt on every change.)

```rust
Surface::new()
    .dynamic_background(move || {
        let (r, g, b) = channels.get();
        Rgba::rgb(r, g, b)
    })
    .align_self(Align::Stretch)
    .height(SWATCH_HEIGHT)
```

## 5. calc — a state machine behind a button grid

```sh
cargo run -p calc-rs
cargo run -p alu -- run examples/calc.ts
```

A four-function immediate-execution calculator. The entire calculator —
entry, accumulator, pending operator, repeat-`=` memory, error flag — is one
plain struct in one signal; every key press is a state transition
implemented by plain functions, and the UI only dispatches button labels.

Worth stealing:

* **One signal, pure transitions.** The view layer is ~30 lines; everything
  else is testable logic with no UI types in sight. The display is a single
  `Text::dynamic` reading the state (right-aligned with
  `align_text(TextAlign::End)` / `.textAlign('end')`).
* **A keypad that stays a keypad**: every button grows to share its row's
  width, but the rows keep their natural height, because a native push
  button's bezel does not stretch vertically. The keys stay one compact
  group, and the display's area takes the window's free height, holding
  the readout just above the keys. Data-driven construction — a `KEYS`
  array mapped to rows of buttons — keeps it to a dozen lines.

```rust
Button::new(key)
    .control_size(ControlSize::Large)
    .on_click(move || calc.update(|c| press(c, key)))
    .grow()
```

## 6. tictactoe — dynamic props instead of rebuilds

```sh
cargo run -p tictactoe-rs
cargo run -p alu -- run examples/tictactoe.ts
```

Two-player tic-tac-toe with a running score. The board is one signal
(`[Option<Player>; 9]`), and the 3×3 grid is built *once*: cell labels use
`Button::dynamic` and disabled states use `enabled`, so a move patches the
nine cells' props and never tears anything down.

Worth stealing:

* **Reach for dynamic props before `Dyn`.** Because nothing is ever rebuilt,
  the scores and the round in progress survive by construction — there is no
  state to hoist and no subtree to dispose. A grid of `Dyn` cells would work
  too, but would recreate native buttons on every move.
* **One memo shared by many bindings**: `evaluate` scans for a win once per
  move via a memo; the status line and all nine `enabled` closures read it.
  The equality cutoff means nothing re-runs while it stays `Playing`.

```rust
Button::dynamic(move || board.with(|b| b[i].map_or(String::new(), |p| p.mark().to_string())))
    .on_click(move || play(i))
    .enabled(move || outcome.get() == Outcome::Playing && board.with(|b| b[i].is_none()))
```

## 7. crud — filtering, selection, responsive structure

```sh
cargo run -p crud-rs
cargo run -p alu -- run examples/crud.ts
```

The 7GUIs CRUD app: a surname-prefix filter over a contact list, selection
via list-row buttons, Create/Update/Delete with reactive `enabled`, and a
body that stacks list-above-form at `Compact` width and puts them side by
side at `Medium` and up.

Worth stealing:

* **State outside the responsive `Dyn`.** All signals live in the window
  scope; only the *arrangement* lives inside `Dyn::new(move || …)` reading
  `use_breakpoint()` (`useBreakpoint()` in TS). A breakpoint flip rebuilds
  widgets but loses no data — and because the breakpoint is a memo, resizing
  within a breakpoint rebuilds nothing.
* **Selection as patched props.** Each row's label closure reads `selected`,
  so choosing a row patches the two affected buttons in place instead of
  re-rendering the list. Copying the contact into the form drafts happens in
  the click *handler*, not an effect — so editing the drafts never feeds
  back into the list.

```rust
Dyn::new(move || {
    if bp.get() == Breakpoint::Compact {
        VStack::new()
            .spacing(Space::Group)
            .child(contact_list(contacts, visible, selected, draft_name, draft_surname))
            .child(form(draft_name, draft_surname))
            .into()
    } else {
        HStack::new()
            .spacing(Space::Group)
            .align(Align::Stretch)
            .child(contact_list(contacts, visible, selected, draft_name, draft_surname).grow())
            .child(form(draft_name, draft_surname).width(FORM_WIDTH))
            .into()
    }
})
.grow()
```

Also note the `memo`-derived `visible` list: the filter, the list, and the
empty state (which distinguishes "no contacts" from "no matches") all hang
off one derived value.

## 8. gallery — every widget, plus the responsive demo (Rust only)

```sh
cargo run -p gallery-rs
ALUMINIUM_HEADLESS=1 cargo run -p gallery-rs   # CI validation
```

Every widget kind in one window: text styling (a text role, a colour
token, wrap, alignment), buttons, checkbox-gated enabling, a slider with a live label,
a text input with placeholder, submit counter, and clear button, a text
area with a live character/line count (Enter inserts a newline — no
submit), a progress bar mirroring a slider with an "Indeterminate"
checkbox for the platform's marquee animation, a drop-down with a
"Picked: …" label, a form-controls section — a labeled switch that
`show`-mounts a hint, a radio group driving a size label, and a
half-step number input, with 1-pt dividers between the three — and the
same image three times at a non-square frame — Contain letterboxed, Cover
cropped, Stretch distorted. Resize it — below 600 pt all eight sections
stack; wider, two rows of three with the form controls beside the image
strip along the bottom — and note that every control keeps its value
across the switch. This is also the manual QA app: if a backend renders
the gallery correctly and every control responds, the backend works.

Worth stealing:

* **A live window readout** from `use_window_size()` + `use_breakpoint()` —
  handy debug chrome while developing responsive layouts. (`Size` is at the
  crate root, not the prelude: `aluminium::Size`.)
* **Section helpers returning `Column`**: `section(title)` returns the
  builder, not a `View`, so callers keep chaining `.child(...)` — a cheap
  way to share structure without a component abstraction.
* **One signal, several widgets**: the progress section's `Slider` and
  `ProgressBar` share a signal, and the select and radio sections' labels
  index the same `FRUITS`/`SIZES` arrays their widgets were built from —
  the widgets can never disagree.
* **The settings-row idiom**: `Switch` has no built-in label, so the form
  section pairs it with a `Text` and a `Spacer` in an `HStack` — and gates a
  hint with `show(...)`, mounting and destroying the subtree rather than
  hiding it.

```rust
Text::dynamic(move || {
    let s = size.get();
    format!("{:.0} × {:.0} pt · {:?}", s.width, s.height, bp.get())
})
```

## 9. showcase-settings — a preferences app with every field type (Rust only)

`examples/showcase-settings` (spec: `docs/design/WAVE4B.md` §3.4) is the
direct comparison against System Settings, Windows Settings and GNOME
Settings: five panes (General, Appearance, Accounts, Notifications,
Advanced) in a sidebar, a search field that filters the pane list, and the
window titled with the current pane. Default 820 × 600, minimum 420 × 480.
Below 680 points wide the sidebar collapses behind a button (wider than
the platforms' 600-point compact width, so the Windows cards fit beside
it).

* **Every field type**: toggle, select, segmented, radio group, slider,
  text, secure text, number, a button row, read-only values
  (`LabeledContent`), a destructive command behind an `Alert`, a keyed
  list of accounts, two validation errors (`Field::error_with`, required
  marks), a `Banner` and inline `ProgressView`. Changes apply at once.
* **Live appearance**: Theme sets the window's appearance; Accent and
  Text size restyle the preview group through a `ThemeScope`, whose
  controls are the themed tier so they draw with the chosen accent.
* **Disabled propagation**: with "Allow notifications" off, every
  dependent row is disabled and Tab skips it.
* **Commands, declared once**: Add and Remove Account, Check Now, Clear
  Cache, Export and Cancel Export, Reset All Settings (with its `confirm`
  alert) and View ▸ General…Advanced (⌘1–⌘5). The buttons in the panes
  are `Button::command`, and the menus derive from the same declarations.
* **Nothing differs in code by platform**: the presets give grouped boxes
  joined by separators on macOS (36pt rows), separate 68pt cards 4pt apart
  on Windows, and 50pt boxed-list rows on GNOME; the idioms order and
  present the alerts.

Until WS-10B2's `Section::rows_keyed`, `Section::enabled` and the sidebar
form of `App::settings_scene` land, the window composes the same
`Settings` panes in a `NavigationSplit`, the accounts are a `List` in a
`Group`, and each dependent control is disabled on its own (each marked
`TODO(WS-10B2)` in the source).

Headless tests in `examples/showcase-settings/tests/`: `behaviour.rs`
(reset and remove alerts by role, disabled propagation and Tab, accessible
names and descriptions, validation, search, the window title, every
interactive widget labelled) and `polish.rs` (every pane under the three
presets through `polish::check_scene`, and the row metrics above). Capture
scenes are in `tests/visual/scenes/showcase-settings.scenes`. Manual macOS
and Linux captures are in `docs/design/screens/wave4/settings/`; Windows is
captured by CI. Natively, two scenes are expected to fail until their
driver hooks exist: `advanced-reset-alert` needs `hold_next_alert` (owner
WS-7) and `search` needs `type_in_toolbar_search` (WS-4, WS-6) on AppKit
and GTK. Both pass headless.

`DESIGN_SYSTEM.md` §5.2 rows it covers: App and Window, NavigationSplit and
Sidebar, Toolbar (search), Form, Section and Field (every field type), List
(keyed rows), Settings, Alert, Banner, Progress.

## Running everything in CI

All nine Rust examples and the seven TypeScript ones smoke-test without a
display; the whole set is a few lines of shell:

```sh
for ex in counter todo calc temperature colors tictactoe crud gallery theme; do
  ALUMINIUM_HEADLESS=1 cargo run -p "$ex-rs"
done
ALUMINIUM_HEADLESS=1 cargo run -p showcase-settings
for ex in counter todo calc temperature colors tictactoe crud; do
  cargo run -p alu -- run "examples/$ex.ts" --headless
done
```

For interaction tests — clicking buttons, typing text, asserting on labels —
use `HeadlessUi` from `aluminium_core::headless` directly; see the runtime
tests in `crates/aluminium-core/tests/` for the pattern.
