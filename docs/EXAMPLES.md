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

## 8. gallery — every component in every state (Rust only)

```sh
cargo run -p gallery-rs
ALUMINIUM_HEADLESS=1 cargo run -p gallery-rs   # CI validation
```

A sidebar app (`docs/design/WAVE4B.md` §3.2), and the place to see every
state of every component on each platform. A `NavigationSplit` holds a
`Sidebar` of nine destinations in two sections (Components: Controls,
Text, Forms, Lists, Dialogs, Navigation, Feedback; System: Layout, Design
kit) and a `Page` per destination. The toolbar has the three appearance
commands (Automatic, Light, Dark) and a search field that filters the
sidebar. Default 960 × 640, minimum 480 × 400, where the sidebar collapses
and keeps its selection.

Each page is a set of groups. The Controls page's groups are state
matrices: a `Grid` with one column per state (rest, focused, disabled,
small) and one row per variant; at compact width it shows two states at a
time. Every cell has `test_id("<page>.<control>.<state>")` and every page
heading `nav.<page>`. Everything runs under `Theme::system()`; only the
Design kit page shows a kit (Aluminium, Graphite, Sorbet, Paper), each in a
`ThemeScope` beside the platform's own controls. The Layout page's metrics
overlay tints bands exactly as large as the window margin, control,
group and row-inset spacing, with a legend of token names and values.

Worth stealing:

* **Declare commands once.** The View menu, the toolbar, the GNOME primary
  menu and the context menu specimen all come from `App::commands`;
  `Command::checked_with` keeps the appearance commands' checkmarks right
  everywhere.
* **State outside the views.** `Gallery` is a `Copy` struct of signals made
  before the app starts, so a page rebuilt by a `Dyn` (selection,
  breakpoint) keeps every value.
* **A filtered sidebar** is a `Dyn` that rebuilds the `Sidebar` from the
  search text; the selection signal is shared, so it survives filtering.

**Scenes and coverage.** The capture scenes are in
`tests/visual/scenes/gallery.scenes` (each captured as
`gallery.<scene>.light` and `.dark`; `gallery.light`/`.dark` is the
initial window). A scene picks a page from the keyboard (it focuses a
sidebar section and types the page's first letter), since a sidebar row
selects on a press rather than a click. The macOS captures are in
[`docs/design/screens/wave4/gallery/`](design/screens/wave4/gallery/)
(`<scene>.light.png`, `<scene>.dark.png`; `initial.*` is the initial
window); the Windows and GNOME captures are CI artifacts. The
`DESIGN_SYSTEM.md` §5.2 rows the gallery covers:

| §5.2 row | Scene |
|---|---|
| App, Window | `gallery`, `gallery.compact` |
| NavigationSplit, Sidebar | `gallery`, `gallery.compact`, `gallery.search`, `gallery.navigation` (nested) |
| Tabs | `gallery.navigation` |
| Toolbar | every scene (the window toolbar); `gallery.search` |
| Commands and menus | `gallery.navigation` (context menu, command button); the View menu |
| Inspector | `gallery.navigation-inspector` |
| Form, Section, Field | `gallery.forms`, `gallery.forms-error`, `gallery.dialogs-dialog` |
| List | `gallery.lists` |
| EmptyState | `gallery.lists`, `gallery.feedback` |
| Alert | `gallery.dialogs-alert`, `gallery.dialogs-alert-destructive` |
| Dialog | `gallery.dialogs-dialog` |
| Banner | `gallery.feedback` |
| Toast | `gallery.feedback-toast` |
| StatusBar | `gallery.feedback` |
| Progress | `gallery.controls`, `gallery.feedback` |

Not covered here: Settings (the Notes and Settings showcases) and Table
(not built yet).

## Running everything in CI

All nine Rust examples and the seven TypeScript ones smoke-test without a
display; the whole set is a few lines of shell:

```sh
for ex in counter todo calc temperature colors tictactoe crud gallery theme; do
  ALUMINIUM_HEADLESS=1 cargo run -p "$ex-rs"
done
for ex in counter todo calc temperature colors tictactoe crud; do
  cargo run -p alu -- run "examples/$ex.ts" --headless
done
```

For interaction tests — clicking buttons, typing text, asserting on labels —
use `HeadlessUi` from `aluminium_core::headless` directly; see the runtime
tests in `crates/aluminium-core/tests/` for the pattern.
