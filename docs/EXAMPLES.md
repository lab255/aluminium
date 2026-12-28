# A tour of the examples

The `examples/` directory is a learning path: eight small apps, ordered
roughly by how much of the library each one exercises, plus `theme-rs`, a
tour of the theme engine. All eight exist twice — once in Rust (a
workspace crate, `examples/<name>-rs/`) and once in TypeScript
(`examples/<name>.ts`, run with the `alu` CLI) — and so does the Notes
showcase (`examples/showcase-notes`, `examples/showcase-notes.ts`). Twins
build the same native tree, before and after the same clicks:
`crates/alu/tests/twins.rs` compares them and lists what differs, all of it
under "Gaps" in [TYPESCRIPT.md](TYPESCRIPT.md). The gallery doubles as the
manual QA app for backends. `examples/primitives.ts`, in TypeScript only, is
the layer below: every widget kind without the design system.
`examples/ipad-rs` shows a first window on iPad. Run it in the iOS simulator
with `examples/ipad-rs/run-simulator.sh` or on the desktop with `cargo run -p ipad-rs`.

**Layout and type come from the theme.** The Rust examples are built from
the design system's components — `Page`, `VStack`/`HStack`, `Grid`,
`Form`, `List`, `EmptyState`, `Banner`, the themed button tier — and take
their spacing, text sizes and colours from tokens rather than numbers.
Every window's content root is a `Page` (it fills the window and applies
the platform's window margin), stacks space their children by
`Space::Control` unless told otherwise, headings use a `TextRole`, and
secondary text uses `ColorToken::SecondaryLabel`. A number left in an
example carries a comment saying why no token fits, and
`crates/aluminium-testkit/tests/no_literals.rs` enforces that for the
seven small apps. Menu-bar commands are declared with the shell's
`Commands` (`App::commands`), which derives each platform's menu bar,
and transient confirmations are `Toast`s.

The seven small apps are checked against the polish assertions
(`crates/aluminium-testkit/tests/example_polish.rs`) headlessly under the
macOS, Windows and GNOME presets, light and dark, at their default and
minimum window sizes: clipped text (also at 200% text), hit targets, the
pixel grid, button order, contrast, the window margin and form columns.
The margin and form checks read the components' polish tags back from the
core; stack spacing and leading edges are not checked yet (the core sets
no stack tags). Failures that belong to another workstream are listed
there, each with its owner. A contrast waiver names the exact preset,
appearance, colour pair and text, so any other low-contrast text fails.
Each app also has capture scenes
(`aluminium_testkit::examples::capture_scenes`) for the visual harness.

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

## 1. counter — signals, dynamic props and a command

```sh
cargo run -p counter-rs
cargo run -p alu -- run examples/counter.ts
```

The canonical first app: one signal, a large-title count that re-renders
from it, and a row of −1 / Reset / +1 buttons, centred on the page. Reset
is also a command: the Count menu has Increment (⌘=), Decrement (⌘−) and
Reset (⌘R), and Reset greys itself out at zero in both places. (Not a
"Counter" menu: on macOS that is the app menu, titled with the app's
name.)

Worth stealing:

* **`Text::dynamic` / `Text(() => …)`** for reactive labels — one effect,
  one native label patched in place, no rebuild.
* **`enabled` takes a closure**, not a bool — the disabled state is a live
  binding, on a button or a command (`enabled_with`), so there is no
  "remember to re-enable" bookkeeping anywhere.
* **State the commands share is app state.** The signal is created
  before the app, in a scope the app owns, and moved into both the window
  and `App::commands`.

```rust
Command::new("count.reset", "Reset")
    .shortcut(Shortcut::primary('r'))
    .enabled_with(move || count.get() != 0)
    .on_invoke(move || count.set(0))
```

## 2. temperature — two-way bindings in a form

```sh
cargo run -p temperature-rs
cargo run -p alu -- run examples/temperature.ts
```

The 7GUIs bidirectional converter as a two-field `Form` in the column
style: each `TextInput` is bound to its own string signal, and editing
either one converts and writes the *other*. A field holding unparseable
text shows a field error ("Not a number. Fahrenheit keeps its last
value."), and preset buttons set both fields inside `batch`.

Worth stealing:

* **`bind` + `on_input` for bidirectional editing.** `bind` writes the
  edited field's signal first, then `on_input` runs with the new text and
  writes the other signal. Since `on_input` fires only for user edits —
  never for programmatic sets — there is no feedback loop *by construction*.
* **`Field::error_with`** takes a closure, so the error appears and clears
  with the text, laid out by the form under its control.

```rust
Field::new(Scale::Celsius.label(), move || {
    TextInput::new()
        .placeholder("°C")
        .bind(celsius)
        .on_input(move |text| edit(Scale::Celsius, text))
})
.error_with(error(Scale::Celsius))
```

## 3. todo — lists, empty states and undo

```sh
cargo run -p todo-rs
cargo run -p alu -- run examples/todo.ts
```

A todo list on the `List` component: Enter-to-add, checkbox rows,
double-click (or Return) to toggle, a context menu, an `EmptyState` while
there is nothing to do, and a footer pinned to the bottom of the page with
the count left and Clear Completed. Clear Completed (⇧⌘K) and Delete Todo
(⌘⌫) are also commands, and clearing offers Undo in a `Toast`.

Worth stealing:

* **Plain data in one signal.** Items are a `Vec<Todo>` with stable `id`s;
  `List` keys rows by id, so items need no reactive machinery of their own
  — handlers address an item by id.
* **A row is a `ListRow`** with the checkbox as its accessory; the list
  owns selection, keyboard navigation and the empty state.
* **Undo is just kept state**: Clear Completed stashes the removed items
  with their positions, and the toast's Undo action puts them back.

```rust
ListRow::new(todo.title.clone()).accessory(
    Checkbox::new("Done")
        .checked(move || done)
        .on_toggle(move |value| todos.set_done(id, value))
        .a11y_label(format!("{} done", todo.title)),
)
```

## 4. colors — derived state and a dynamic surface

```sh
cargo run -p colors-rs
cargo run -p alu -- run examples/colors.ts
```

An RGB mixer: a `Form` of three sliders and a "web safe" switch beside a
`Surface` swatch with hex and rgb readouts, and the presets as a
segmented control that also shows "Custom" when the mix matches none.

Worth stealing:

* **Derive, don't write back.** The web-safe snap happens in a memo, never
  by writing the channel signals: switch it on and the swatch snaps while
  the sliders keep their exact positions; switch it off and the original
  mix returns.
* **The segmented control's selection is a memo too**: it reads which
  preset (if any) matches the mix, so dragging a slider moves it to
  Custom, and choosing Custom restores the last hand-made mix.
* **A swatch is a `Surface`.** Its fill is a dynamic prop that reads the
  memo, so a slider drag patches one native view's background. It grows
  with the window. (The TypeScript port still draws the swatch with block
  characters in a `Dyn`.)

```rust
Surface::new()
    .dynamic_background(move || {
        let (r, g, b) = channels.get();
        Rgba::rgb(r, g, b)
    })
    .align_self(Align::Stretch)
    .grow()
```

## 5. calc — a state machine behind a keypad that fills the window

```sh
cargo run -p calc-rs
cargo run -p alu -- run examples/calc.ts
```

A four-function immediate-execution calculator. The entire calculator —
entry, accumulator, pending operator, repeat-`=` memory, error flag — is one
plain struct in one signal; every key press is a state transition
implemented by plain functions, and the UI only dispatches key labels.

Worth stealing:

* **One signal, pure transitions.** The view is a display (the pending
  operation above a large-title readout) and a keypad; everything else is
  testable logic with no UI types in sight.
* **Themed buttons fill the space.** The keypad sits in a
  `ThemeScope::control_style(ControlStyle::Themed, …)`, whose buttons are
  drawn by the toolkit and so stretch in both directions: rows share the
  window's height and keys share each row's width, with the operators
  `Prominent`. `tests/layout.rs` checks the gaps and margins at several
  sizes.

```rust
Button::new(key)
    .button_style(style)
    .on_click(move || calc.update(|c| press(c, key)))
    .width(0.0) // share the row equally, whatever the label
    .grow()
```

## 6. tictactoe — a grid of surfaces and dynamic props

```sh
cargo run -p tictactoe-rs
cargo run -p alu -- run examples/tictactoe.ts
```

Two-player tic-tac-toe with a running score. The board is one signal, and
the 3×3 `Grid` of clickable `Surface`s is built *once*: each cell's mark,
fill (hovered, or the winning line) and accessibility label are dynamic
props, so a move patches props and never tears anything down. The result
is a `Banner` with Play Again, and New Round (⌘N) is a command.

Worth stealing:

* **Reach for dynamic props before `Dyn`.** Because the board is never
  rebuilt, the scores and the round in progress survive by construction.
* **A surface can be a button.** `on_click`, `on_hover`, an
  `a11y_role(Button)` and a dynamic `a11y_label` ("Row 1, column 2: X")
  make a cell that reads and behaves like a control.
* **One memo shared by many bindings**: `evaluate` scans for a win once per
  move; the banner and all nine cells read it.

```rust
Surface::new()
    .dynamic_background(move || {
        if winning() {
            ColorToken::SuccessBackground
        } else if hovered.get() && playable() {
            ColorToken::FillHover
        } else {
            ColorToken::ControlBackground
        }
    })
```

## 7. crud — filtering, selection, a form and a confirmation

```sh
cargo run -p crud-rs
cargo run -p alu -- run examples/crud.ts
```

The 7GUIs CRUD app as a list–detail window: a sidebar `List` of contacts
with a surname filter, a `Form` editing the selected contact, and
Delete…, New, Save and Create with reactive `enabled`. Deleting asks
first in a warning `Alert` (Delete… is disabled while it is up); New
Contact (⌘N) and Delete Contact… are commands. Creating a contact the
filter would hide clears the filter, so the new contact is shown. At `Compact`
width the list stacks above the form; wider, the list is a sidebar of the
theme's sidebar width.

Worth stealing:

* **State outside the responsive `Dyn`.** All signals live in one `Copy`
  struct; only the *arrangement* lives inside a `Dyn` reading
  `use_breakpoint()`. A breakpoint flip rebuilds widgets but loses no
  data, and resizing within a breakpoint rebuilds nothing.
* **One derived list.** The `visible` memo filters and sorts; the list and
  its empty state ("No Contacts" or "No Results") both hang off it.
* **Destructive actions confirm.** `show_alert` with a `Destructive` and a
  `Cancel` button; only the first deletes. Escape answers Cancel; with no
  `Default` button, Return chooses nothing.

```rust
show_alert(
    AlertOptions::new(format!("Delete {name}?"))
        .message("You can’t undo this action.")
        .style(AlertStyle::Warning)
        .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
        .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
    move |choice| { /* Some(0) deletes */ },
);
```

## 8. gallery — every component in every state

```sh
cargo run -p gallery-rs
ALUMINIUM_HEADLESS=1 cargo run -p gallery-rs   # CI validation
cargo run -p alu -- run examples/gallery.ts    # the TypeScript twin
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
small) and one row per variant; it shows as many states side by side as
the detail pane has room for (all four at the default size, else two, else
one), from the window's width less the sidebar beside it. Every cell has `test_id("<page>.<control>.<state>")` and every page
heading `nav.<page>`. Everything runs under `Theme::system()`; only the
Design kit page shows a kit (Aluminium, Graphite, Sorbet, Paper), each in a
`ThemeScope` beside the platform's own controls. The Layout page's metrics
overlay tints bands exactly as large as the window margin, control,
group and row-inset spacing, with a legend of token names and values. The
View menu's Show Form Rows swaps the Forms page to rows with icons and
subtitles in each form style, and Show Pickers swaps the Controls page to
the date and time pickers: in a form (one of them with an error), as a
month in the page, enabled or not, and in each built-in design.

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
selects on a press rather than a click. Native captures (the window's
content, from the visual harness) are in
[`docs/design/screens/wave4/gallery/`](design/screens/wave4/gallery/):
macOS (local, macOS 27) at the top level, and GNOME (`ubuntu-26.04`) in
`gnome/` and Windows (`windows-2025`) in `windows/` from CI's native
visual report, as `<scene>.light.png` and `<scene>.dark.png`, with
`initial.*` the initial window. Two kinds of scene are parked (commented
out in `tests/visual/scenes/gallery.scenes` with their owners) until they
can be captured natively: `search` (no native test driver can type into
the toolbar's search field; WS-7D) and the alerts (no native driver can
hold an alert up for the capture; WS-7). `tests/shell.rs` covers both
headless. The
`DESIGN_SYSTEM.md` §5.2 rows the gallery covers:

| §5.2 row | Scene |
|---|---|
| App, Window | `gallery`, `gallery.compact` |
| NavigationSplit, Sidebar | `gallery`, `gallery.compact`, `gallery.navigation` (nested); search in `tests/shell.rs` (no native capture yet, WS-7D) |
| Tabs | `gallery.navigation` |
| Toolbar | every scene (the window toolbar); toolbar search in `tests/shell.rs` |
| Commands and menus | `gallery.navigation` (context menu, command button); the View menu |
| Inspector | `gallery.navigation-inspector` |
| Form, Section, Field | `gallery.forms`, `gallery.forms-rows` (icons and subtitles), `gallery.forms-error`, `gallery.dialogs-dialog` |
| Date and time pickers | `gallery.pickers`, `gallery.pickers-calendar-open`, `gallery.pickers-disabled`, `gallery.pickers-error`, `gallery.pickers-kit` |
| List | `gallery.lists` |
| EmptyState | `gallery.lists`, `gallery.feedback` |
| Alert | `tests/shell.rs` (`dont_ask_again_does_not_ask_again`; no native capture yet, WS-7) |
| Dialog | `gallery.dialogs-dialog` |
| Banner | `gallery.feedback` |
| Toast | `gallery.feedback-toast` |
| StatusBar | `gallery.feedback` |
| Progress | `gallery.controls`, `gallery.feedback` |

Not covered here: Settings (the Notes and Settings showcases) and Table
(not built yet).

## 9. theme — the kit playground (Rust only)

`examples/theme-rs` puts every `DesignKit` parameter on screen, live, with
the platform's own controls beside the kit's (`WAVE4B.md` §3.5). The window
runs under `Theme::system()`, so the parameter form on the leading side is
the platform's; the kit applies inside a `ThemeScope` over the preview.

* **Presets.** Aluminium, Graphite, Sorbet, Paper and Fluent load a
  built-in kit into every control; moving any control makes the kit
  *Custom* (a name you gave it stays), and **Reset** returns to the preset
  it started from. Erasing an optional colour (Danger, the focus ring)
  removes its override; a colour field that cannot parse its text says so
  until the text parses or a preset loads. The
  presets are also checkable commands in the Kit menu. (The spec puts the
  picker in the toolbar's `Principal` placement; it heads the parameter
  pane until WS-10B2 adds `ToolbarItem::choice`.)
* **Preview.** The same sample (a form, buttons, choices, progress, a
  banner, a list) under `Theme::system()` with the controls the platform
  gets by default, and under the kit with themed controls. View > Native
  Controls Only forces native ones on the platform's column, which then
  says so. Neither column's tier depends on the kit, so a kit-to-kit switch
  patches props and frames only: nothing in the preview is created or
  destroyed. Below 1000 pt (the expanded breakpoint) the kit
  column stacks under the platform's, so nothing clips at the 720×520
  minimum.
* **Tokens, Type, Contrast.** Every colour token as a swatch in an
  equal-column grid, the spacing steps drawn with the kit's own metric
  tokens, the metrics, the type ramp, and every pair of `CONTRAST_PAIRS`
  in light, dark and high contrast, with the cells `Theme::contrast_issues`
  reports marked ✗. The swatch grid takes two to four columns, as the pane
  fits whole token names, and a narrow Contrast table puts each pair's
  name on its own row. The View menu opens each tab (⌘1 to ⌘4, Ctrl
  elsewhere).
* **Status bar.** `DesignKit::validate()`, live: contrast issues leading,
  the other warnings (hit target, out-of-range parameters) trailing.
* **Copy TOML.** Writes `DesignKit::to_toml()` to the clipboard with a
  toast, or shows it in a dialog where the backend cannot write the
  clipboard. The TOML loads back to an equal kit.

Its tests (`examples/theme-rs/tests/playground.rs`) check that every
serialised key of the kit has a `kit.<key>` control, that moving any
control creates and destroys nothing, that presets and the TOML round trip
are exact, that the status bar and the Contrast tab agree with
`validate()` and `contrast_issues`, that the kit column passes `polish`
under every built-in kit, and that at the minimum window, under every
platform preset, no control on any tab is cut off or drawn over another
and no text is clipped. `tests/a11y.rs` replays every capture scene under
each preset: every interactive widget has an accessible name, and each
scene's accessibility tree matches `tests/a11y/<scene>.txt`. The capture
scenes are in `tests/visual/scenes/theme.scenes`: `aluminium`,
`graphite`, `sorbet`, `paper`, `fluent`, `custom`, `tokens`, `type` and
`contrast-warning`.

Rows of `DESIGN_SYSTEM.md` §5.2 it covers: App and Window, Tabs, Toolbar,
Form, Section and Field, Banner, Toast, StatusBar, Progress, and Dialog
(the fallback for Copy TOML).

## 10. showcase-settings — a preferences app with every field type (Rust only)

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
captured by CI. Two scenes are commented out until the native drivers
can capture them (each with a TODO and owner in the scenes file): the
Reset alert (WS-7, WS-5) and the toolbar search (WS-5, WS-6). Both are
covered headless by `behaviour.rs`.

`DESIGN_SYSTEM.md` §5.2 rows it covers: App and Window, NavigationSplit and
Sidebar, Toolbar (search), Form, Section and Field (every field type), List
(keyed rows), Settings, Alert, Banner, Progress.

## showcase-notes — a three-column document app (Rust only)

`examples/showcase-notes` is the sample app of `docs/design/WAVE4B.md` §3.3:
folders in a sidebar, the folder's notes in a list, the selected note in an
editor. One definition, with no platform test for presentation in app
code: the idiom, the preset and the backend's capabilities decide how it
looks.

```sh
cargo run -p showcase-notes                      # natively
ALUMINIUM_HEADLESS=1 cargo run -p showcase-notes # without a display
cargo test -p showcase-notes                     # the headless scenario, polish, reachability, a11y
NOTES_SCENE=delete-alert NOTES_APPEARANCE=dark cargo run -p showcase-notes  # open in a scene
```

- **Commands, declared once** (`App::commands`): New Note (primary+N), New
  Folder (primary+shift+N), Delete (the Delete key; asks with an `Alert`
  that names the note and deletes that note whatever is selected by then,
  and whose "Don't ask again" counts only when Delete is confirmed; then
  offers Undo in a `Toast`, except for a permanent delete from the Trash),
  Move to Folder…, Share (copies the note to the clipboard; it turns itself
  off once the system refuses a copy), Find (primary+F),
  Toggle Sidebar, Settings (from `App::settings`), and the standard Edit,
  Window and Help commands. The menu bar, the toolbar, the note list's
  context menu and the buttons are derived from them; `tests/notes.rs`
  checks with `command_reachability` that every command is reachable under
  each idiom.
- **State** is plain signals in one `Notes` value shared by the window, the
  commands and the settings. Sample data and "today" are fixed, so every
  scene is deterministic. A dialog's draft state (a folder name, a choice,
  the "Don't ask again" box) lives in a reactive scope of its own, disposed
  when the dialog closes.
- **Compact width** (below `Breakpoint::COMPACT_MAX`): the sidebar
  collapses, and the list and the editor become a stack; a click on a row
  opens its note (the selected one too), and Back returns to the list with
  the selection kept.

Scenes (`tests/visual/scenes/showcase-notes.scenes`, where the scenes
every native backend can capture run, and the file names the owner each
of the others waits for; all eleven are also reached through input under the three
presets in `tests/notes.rs`, and `tests/polish.rs` checks each of them and
the settings panes) and the
`DESIGN_SYSTEM.md` §5.2 rows each covers:

| §5.2 row | Scene |
|---|---|
| App, Window | `notes.main` (name, commands, settings; the title follows the folder) |
| NavigationSplit, Sidebar | `notes.main` (badges, footer action), `notes.compact`, `notes.sidebar-collapsed` |
| Toolbar | `notes.main` (New Note, Delete, Share, search) |
| Commands and menus | `notes.context-menu` (and the menu bar in every scene) |
| Form, Section, Field | `notes.settings` |
| List | `notes.main`, `notes.search` |
| EmptyState | `notes.no-selection`, `notes.empty-folder`, `notes.search-empty` |
| Settings | `notes.settings` |
| Alert | `notes.delete-alert` |
| Dialog | `notes.delete-alert` (with "Don't ask again" the alert is a `Dialog`); New Folder and Move to Folder |
| Toast | `notes.delete-toast` |
| StatusBar | `notes.main` (macOS and Windows; on GNOME the count moves to the list header) |

Not covered here, by design (WAVE4B §3.7): Table, Tabs, Inspector, Banner
and Progress.

## Shipping on Windows: the application manifest

A Windows executable without an application manifest is run as if it were
written for Windows Vista or 7: compatibility shims stay on, and layered
child windows — which Aluminium uses for surface opacity — fail. The seven
small examples each embed one, and your app should too. Copy two files
next to your crate's `Cargo.toml`:

`app.manifest` declares the Windows versions the app supports:

```xml
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}"/> <!-- Windows 8 -->
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/> <!-- Windows 8.1 -->
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/> <!-- Windows 10 and 11 -->
    </application>
  </compatibility>
</assembly>
```

`build.rs` asks the MSVC linker to embed it in your binaries, and does
nothing on other targets:

```rust
fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windows && msvc {
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo");
        let manifest = std::path::Path::new(&dir).join("app.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    }
}
```

You don't need to declare Common Controls v6 or per-monitor DPI awareness:
the Windows backend turns both on at run time. Each example's
`tests/windows_manifest.rs` checks, on Windows, that its executable
carries the manifest.

## Running everything in CI

All nine Rust examples and the TypeScript ones smoke-test without a
display; the whole set is a few lines of shell:

```sh
for ex in counter todo calc temperature colors tictactoe crud gallery theme; do
  ALUMINIUM_HEADLESS=1 cargo run -p "$ex-rs"
done
ALUMINIUM_HEADLESS=1 cargo run -p showcase-settings
for ex in examples/*.ts; do
  cargo run -p alu -- run "$ex" --headless
done
```

For interaction tests — clicking buttons, typing text, asserting on labels —
use `HeadlessUi` from `aluminium_core::headless` directly; see the runtime
tests in `crates/aluminium-core/tests/` for the pattern.
