# Components

Semantic components say what a piece of UI *is*: a form, a list, an empty state. The theme in scope decides how it looks and how it is laid out on each platform, from its idiom (`theme.idiom`) and layout metrics (`theme.layout`). An app that builds from them gets grouped settings rows on macOS, Windows settings cards and GNOME boxed lists from one definition, with no numbers in its code.

This page covers the **content components** (WS-10 Phase A). The shell components (commands, toolbars, navigation, settings, dialogs, toasts) arrive in WS-10 Phase B. The layout primitives they are built on (`Page`, `VStack`, `HStack`, `Inset`) are in [`LAYOUT_AND_STYLE.md`](LAYOUT_AND_STYLE.md); the design behind all of them is in [`design/DESIGN_SYSTEM.md`](design/DESIGN_SYSTEM.md) §5 and §6.

```rust
use aluminium_core::prelude::*;
use aluminium_core::components::content::*;
```

| Component | What it is |
|---|---|
| [`Form`](#form-section-field), `Section`, `Field`, `LabeledContent` | Labelled controls in titled sections, presented by the idiom |
| [`Group`](#group) | A titled container on the theme's group surface |
| [`List`](#list), `ListRow` | Keyed rows with selection, keyboard navigation, activation and a context menu |
| [`EmptyState`](#emptystate) | Icon, title, message and action, centred |
| [`Banner`](#banner) | An inline message with a severity, an action and a dismiss button |
| [`ProgressView`](#progressview) | A progress bar, inline or labelled |

## How components are shaped

Every component follows the design review's rules 10 and 11 (§4.0):

- **Data-shaped.** A component is a public props struct (`FormProps`, `FieldProps`, `ListProps`, …), named **slots** for child content, and **events**. Builders are sugar over those fields. Props hold plain data only, never closures: a prop that changes is a `Bound<T>`, either a value or a `Signal<T>` the app writes (see [Plain-data shapes](#plain-data-shapes)). Closures that derive a prop from app state (`Field::error_with`, `ProgressView::tracking`, `List::new`) are Rust adapters kept beside the props. This is what lets WS-3 Phase B expose the same components to the TypeScript bindings below the tree-ops seam.
- **Slots are builders.** A slot (a field's control, a list's empty state) is a function that builds a view. A form builds each control once; a list builds a row again when its item changes. Slot builders run untracked: create state outside and bind it inside, `move || TextInput::new().bind(name)`. Use `Dyn` inside a slot for structure that follows a signal.
- **No literals.** Spacing, sizes, fonts and colours come from tokens (`Space`, `MetricToken`, `TextRole`, `ColorToken`) and metrics. A test (`tests/literals.rs`) fails on a numeric or `Rgba` literal in `components/content/**` without a comment saying why no token fits.
- **Tagged.** Components put a test identifier on each widget they create (`form.label`, `form.control`, `list.row`, `empty.action`, `banner.action`, `progress.bar`, … in `content::tags`), so the `polish` assertions of `DESIGN_SYSTEM.md` §9.1 can find them in any backend's tree. An identifier the app set itself wins.

## Form, Section, Field

```rust
let form: View = Form::new()
    .section(
        Section::new("Library")
            .field(Field::new("Name", move || TextInput::new().bind(name)))
            .field(Field::new("Text size", move || Select::new(SIZES).bind(size))),
    )
    .section(
        Section::new("Startup")
            .footer("Syncing keeps notes up to date on every device.")
            .field(Field::toggle("Open at login", launch).help("Start in the background when you sign in."))
            .field(Field::toggle("Sync over mobile data", sync)),
    )
    .into();
```

A **field** is a label, a control, optional help text, an optional error, and a required flag. `Field::toggle(label, signal)` is a field whose control is a switch. `.error(..)` takes a string, an `Option<String>` or a `Signal<Option<String>>` that the app's validation writes; `.error_with(|| ..)` derives it from a closure instead. The error shows in the danger colour while it is `Some` and not empty. `.required(true)` adds an asterisk to the visible label.

**Accessibility.** The first control in a field's slot gets the field's label as its accessible name, and the error (while there is one) followed by the help text as its description. An `a11y_label` or `a11y_help` the app set on the control is kept. A `Dyn` or scoped view in the slot does not count as the control before it builds: in `[Dyn(status), TextInput]` the text field is labelled, and a control that only a deferred view builds is labelled when it does, unless a control known earlier already has the label. A deferred view that is disposed (hidden by `show`, rebuilt by `Dyn`) gives the label back to whatever replaces it. The label and help widgets are still in the tree, so screen readers that read in order find them. The required mark is visual only until the protocol has an accessibility property for it.

**`LabeledContent`** is a row that is not a field: a label beside a value, a status or a button. Its content is not labelled for assistive technology.

**Presentation.** The form's style comes from `FormProps::style`, which is `Automatic` by default. `Automatic` asks the idiom, for the form's context (`FormContext::Page` by default, or `Dialog`), as the owner's decision D5 sets out:

| Platform | Page | Dialog |
|---|---|---|
| macOS | grouped rows | label column |
| Windows | grouped rows (settings cards) | stacked labels |
| GNOME | grouped rows (boxed lists) | grouped rows |

| Presenter | Structure | Spacing |
|---|---|---|
| Grouped rows | Each section's rows share one group surface, with dividers between rows inset at the leading edge. The label (and help and error under it) sits at the leading row inset; a control keeps its own size at the trailing one, and a text field shares the row evenly with its label. Labels wrap, so a long label takes more lines rather than the control's width. Content is centred in rows taller than it. | `Space::RowInsetHorizontal` × `Space::RowInsetVertical` inside each row; rows at least `layout.row_height`; `Space::Control` between label and control; `Space::SectionHeader` under the header; `Space::Group` between sections. |
| Stacked labels | Each label above its control; help and error under the control. Text fields, secure fields and text areas span the form; other controls keep their own width. | `Space::Related` from label to control and control to help; `Space::Control` between fields. |

`FormStyle::Columns`, the label column, presents as stacked labels until WS-9 Phase B's `Grid` lands; then it becomes a grid whose first column is as wide as the widest label.

**Re-presentation.** A form is built once. What differs between presenters (the label beside or above the control, the row insets and dividers, the group surface's chrome) is shown, hidden or restyled reactively, so when the idiom changes (a theme switch, a `ThemeScope`) no control is rebuilt: each keeps its native widget, its value (bound to a signal or not, so an unsaved edit survives) and its keyboard focus. Each label, help text and error has a place in both presenters; one of the two is hidden. A theme change that keeps the presenter only moves frames.

A `Field` or `LabeledContent` used on its own presents as a one-row form.

## Group

```rust
Group::new("Network").child(Text::new("Connected")).child(Button::new("Details…"))
```

The content sits on the theme's group surface (the same background, border and radius as a grouped form section), padded by the row insets and spaced by `Space::Control`, with the title `Space::SectionHeader` above it. The surface's accessible name is the title.

## List

```rust
let list: View = List::new(move || vms.get(), |vm| vm.id, |vm| {
        ListRow::new(vm.name.clone()).subtitle(vm.state.clone())
    })
    .label("Virtual machines")
    .multi_selection(selected)                // Signal<Vec<Id>>, kept in list order
    .on_activate(|ids| open(ids))             // Return, or a double click
    .context_menu(|ids| Menu::new("")
        .item(MenuItem::new(format!("Stop {}", ids.len()), move || stop(&ids))))
    .empty(|| EmptyState::new("No Virtual Machines"))
    .into();
```

**Data.** The list's props are plain data: `List::from_items(items)` takes `ListItem { key, row: ListRowProps }`s, a `Vec` or a `Signal<Vec<..>>`, with accessories by key from `.accessory(|key| ..)`. `List::new(items, key, row)` is the Rust adapter that derives the rows from app values; its rows can carry their own accessory.

**Rows.** Items are keyed: a row whose key survives an update keeps its widgets, and a reorder moves widgets rather than recreating them. A `ListRow` has a title (its accessible name), an optional subtitle (its accessible description), an optional icon and an optional trailing accessory, which stays accessible on its own. Rows are at least the idiom's row height.

**Selection.** `.selection(Signal<Option<K>>)` for single selection, `.multi_selection(Signal<Vec<K>>)` for multiple, or neither. The list reads and writes the signal, so the app can set the selection too. Rows that leave the list leave the selection; a key that was never in the list (a selection restored before its items load) is kept.

| Input | Single | Multiple |
|---|---|---|
| Click | select the row | select only the row |
| ⌘-click (Ctrl-click on Windows and Linux) | select the row | add or remove the row |
| Shift-click | select the row | select from the anchor (the last row clicked) to the row |
| ↑ ↓, Home, End | move the selection | move the selection |
| Shift-↑ ↓, Shift-Home, Shift-End | | extend from the anchor |
| ⌘A (Ctrl+A) | | select every row |
| Return, double click | activate | activate the selection |

The keyboard starts from the row last clicked or moved to while it is still selected, and otherwise from the selection the app set. A modified double click (⌘ or Shift) edits the selection and activates nothing. In a list that does not select, Return and a double click activate the row last clicked. The row last clicked and the range anchor survive an ancestor rebuilding the list in place (the list keeps its widget, so it keeps its place).

Actions only ever receive keys whose rows are in the list: a key the app put in the selection before its row arrived stays selected but is not passed to `on_activate` or the context menu.

Return in a focused list is the list's: it activates and does not also press the window's default button. The headless reference implements this (a focused surface with the `List` role consumes plain Return); the AppKit, GTK and Win32 keyboard dispatch must follow (WS-4C, WS-5C and WS-6C).

**Native pointer input.** A row selects on a primary press delivered as a pointer event, which the native backends turn on in WS-4C, WS-5C and WS-6C. Until those land, clicking a row on a native backend does not select it (the headless backend and the keyboard work today).

A click focuses the list. On macOS a Control-click is left to the context menu, as AppKit does. The list itself takes keyboard focus, not each row, so Tab moves past it in one stop. The focused list draws its selection in the accent colour; a list without focus draws it in the pressed fill.

**Context menu.** The hook is called with the keys the menu acts on:

- on a selected row, every selected row;
- on a row outside the selection, that row, which becomes the selection;
- on the list itself (the Menu key, or below the rows), the selection, possibly empty.

Return an empty menu to show none. The empty slot, while shown, fills the list's frame, so an `EmptyState` centres in the list.

**Size.** The list is not virtualised: every row is a widget. It is meant for up to a few hundred rows. Its tests pin the cost: a 500-row list mounts with three widgets and six mutations a row; moving the selection repaints only the two rows involved; appending, editing or removing a row creates or destroys only that row's widgets. Moving a row reuses every widget with one `Reorder`, but every row it passes moves, so moving the last of 500 rows to the top also sends a frame update for each (about 500 mutations, no widget created or destroyed). In a release build on an M-series Mac, mounting 500 rows takes about 23 ms and an item update about 20 ms, which is the cost of laying out the scroll view's content. A virtualised list and a table arrive as native kinds behind the same API in a later wave.

**Accessibility.** The list has the list role and its `label` as its name. Each row has the list-item role, its title as name and its subtitle as description; the row's own texts are hidden from assistive technology so they are not read twice.

**Not yet:** scrolling the selection into view and an accessibility "selected" state on rows (they wait on WS-1 Phase D's protocol additions), Page Up and Page Down, type-to-select, sorting, drag and drop, and `Table` with column headers.

## EmptyState

```rust
EmptyState::new("No Contacts")
    .icon("person.crop.circle")
    .message("Contacts you add appear here.")
    .action("New Contact", move || create())
```

Centred in the space it is given, at any size: an icon twice the large title's size in the tertiary colour, the title in `TextRole::Title2`, the message in the secondary colour, and the action's button, `Space::Related` apart. The icon is a platform symbol name (an SF Symbol on macOS) until WS-1 Phase D's semantic icons; other platforms draw nothing for it.

## Banner

```rust
show(move || offline.get(), move || {
    Banner::new(Severity::Warning, "You're offline")
        .message("Changes are saved on this Mac until you reconnect.")
        .action("Retry", retry)
        .on_dismiss(move || offline.set(false))
        .into()
})
```

A persistent inline message on the banner surface, bordered in its severity's colour (`Info` uses the accent until the token groups gain an info colour). It has an optional icon, an optional action button, and a dismiss button when there is an `on_dismiss` handler. The app owns the banner's visibility. The dismiss button's title is "Dismiss" unless set with `.dismiss_title(..)`, so apps can localise it.

## ProgressView

```rust
ProgressView::new(done)                               // a Signal<f64>; an inline bar, 0.0 to 1.0
ProgressView::new(done)
    .label("Downloading")
    .value_label_with(move || format!("{:.0}%", done.get() * 100.0))
ProgressView::tracking(move || job.get().fraction())  // the adapter: a closure of app state
ProgressView::indeterminate().label("Connecting")
```

Without a label it is just the bar. With a label or a value label, the label sits above the bar at `Space::Related`, with the value at its trailing end in the secondary colour. The label is the bar's accessible name.

## Plain-data shapes

What WS-3 Phase B encodes for the bindings. `Bound<T>` is a value, or a signal the client writes; slots are child views; events are callbacks the client registers.

| Component | Props | Slots | Events |
|---|---|---|---|
| `Form` | `style: FormStyle`, `context: FormContext` | `sections` | |
| `Section` | `title: Option<String>`, `footer: Option<String>` | `rows` | |
| `Field` | `label: String`, `help: Option<String>`, `error: Bound<Option<String>>`, `required: bool` | `control` | |
| `LabeledContent` | `label: String` | `content` | |
| `Group` | `title: Option<String>`, `padding: Insets`, `spacing: Space` | `children` | |
| `List<K>` | `label: Option<String>`, `items: Bound<Vec<ListItem<K>>>` (`key: K`, `row: { title, subtitle, icon }`), `selection: None \| Single(Signal<Option<K>>) \| Multiple(Signal<Vec<K>>)` | `empty`, `accessory` (per key) | `activate(keys)`, `context_menu(keys) -> Menu` |
| `EmptyState` | `title`, `message`, `icon`, `action: Option<String>` | | `action` |
| `Banner` | `severity`, `title`, `message`, `icon`, `action`, `dismiss_title` | | `action`, `dismiss` |
| `ProgressView` | `label`, `min`, `max`, `value: Option<Bound<f64>>` (`None`: indeterminate), `value_label: Option<Bound<String>>` | | |

## Container styles

The composed surfaces (a grouped section, a group, a list, its rows, a banner) take their background, border and radius from `ContentStyles`: per-state `ComponentStyle`s written against tokens. They are local defaults until WS-2 Phase B adds container styles to `Theme::components`, and they are replaced by `SurfaceRole` backgrounds, which backends paint natively, in WS-10 Phase B.
