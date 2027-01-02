# Components

Semantic components say what a piece of UI *is*: a form, a list, an empty state. The theme in scope decides how it looks and how it is laid out on each platform, from its idiom (`theme.idiom`) and layout metrics (`theme.layout`). An app that builds from them gets grouped settings rows on macOS, Windows settings cards and GNOME boxed lists from one definition, with no numbers in its code.

This page covers the **content components** (WS-10 Phase A) and the **shell components** (WS-10 Phase B: commands, toolbars, navigation, settings, alerts, dialogs, toasts and the status bar). The layout primitives they are built on (`Page`, `VStack`, `HStack`, `Inset`) are in [`LAYOUT_AND_STYLE.md`](LAYOUT_AND_STYLE.md); the design behind all of them is in [`design/DESIGN_SYSTEM.md`](design/DESIGN_SYSTEM.md) §5 and §6.

```rust
use aluminium_core::prelude::*;
use aluminium_core::components::content::*;
use aluminium_core::components::shell::*;
```

| Component | What it is |
|---|---|
| [`Form`](#form-section-field), `Section`, `Field`, `LabeledContent` | Labelled controls in titled sections, presented by the idiom |
| [`Group`](#group) | A titled container on the theme's group surface |
| [`List`](#list), `ListRow` | Keyed rows with selection, keyboard navigation, activation and a context menu |
| [`EmptyState`](#emptystate) | Icon, title, message and action, centred |
| [`Banner`](#banner) | An inline message with a severity, an action and a dismiss button |
| [`ProgressView`](#progressview) | A progress bar, inline or labelled |
| [`Commands`](#commands), `Command`, `CommandGroup` | The app's actions, from which the menu bar, toolbar items, context menus and `Button::command` derive |
| [`Toolbar`](#toolbar), `ToolbarItem` | A window's toolbar of commands, search and spaces, native or composed |
| [`NavigationSplit`](#navigationsplit-sidebar-inspector-tabs), `Sidebar`, `Inspector`, `Tabs` | Sidebar, content and inspector panes that collapse at compact width; tabs |
| [`Settings`](#settings), `SettingsPane` | The app's settings: a window, page or dialog by idiom |
| [`Alert`](#alert-and-dialog), `Dialog` | Alerts with actions by role; dialogs with custom content |
| [`Toast`](#toast) | A transient message on the overlay layer, queued per window |
| [`StatusBar`](#statusbar) | A strip of small text and controls at a window's foot |

## How components are shaped

Every component follows the design review's rules 10 and 11 (§4.0):

- **Data-shaped.** A component is a public props struct (`FormProps`, `FieldProps`, `ListProps`, …), named **slots** for child content, and **events**. Builders are sugar over those fields. Props hold plain data only, never closures: a prop that changes is a `Bound<T>`, either a value or a `Signal<T>` the app writes (see [Plain-data shapes](#plain-data-shapes)). Closures that derive a prop from app state (`Field::error_with`, `ProgressView::tracking`, `List::new`) are Rust adapters kept beside the props. This is what lets WS-3 Phase B expose the same components to the TypeScript bindings below the tree-ops seam.
- **Slots are builders.** A slot (a field's control, a list's empty state) is a function that builds a view. A form builds each control once; a list builds a row again when its item changes. Slot builders run untracked: create state outside and bind it inside, `move || TextInput::new().bind(name)`. Use `Dyn` inside a slot for structure that follows a signal.
- **No literals.** Spacing, sizes, fonts and colours come from tokens (`Space`, `MetricToken`, `TextRole`, `ColorToken`) and metrics. A test (`tests/literals.rs`) fails on a numeric or `Rgba` literal in `components/content/**` or `components/shell/**` without a comment saying why no token fits.
- **Tagged.** Components put a polish tag (`.polish_tag`) on each widget they create (`form.label`, `form.control`, `list.row`, `empty.action`, `banner.action`, `progress.bar`, … in `content::tags`), so the `polish` assertions of `DESIGN_SYSTEM.md` §9.1 can find them. Polish tags are core-only: never sent to a backend nor read aloud, so the test identifier (`test_id`) stays the app's. A tag the app set itself wins.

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

**Accessibility.** The first control in a field's slot gets the field's label as its accessible name, and the subtitle, then the error (while there is one), then the help text as its description. A row's icon and a navigable row's chevron are decoration, hidden from assistive technology. An `a11y_label` or `a11y_help` the app set on the control is kept. A `Dyn` or scoped view in the slot does not count as the control before it builds: in `[Dyn(status), TextInput]` the text field is labelled, and a control that only a deferred view builds is labelled when it does, unless a control known earlier already has the label. A deferred view that is disposed (hidden by `show`, rebuilt by `Dyn`) gives the label back to whatever replaces it. The label and help widgets are still in the tree, so screen readers that read in order find them. A required field marks its label with an asterisk and its control as required (`a11y_required`); the accessible name stays the label. The core sends `AccessibilityRequired`, but the native backends do not handle it yet (wave 4), so until then only the asterisk tells a user the field is required.

**`LabeledContent`** is a row that is not a field: a label beside a value, a status or a button. Its content is not labelled for assistive technology.

**Icons and subtitles.** `Field`, `LabeledContent` and `NavigableRow` take an `icon` and a `subtitle`:

```rust
Section::new("Network")
    .field(Field::toggle("Wi-Fi", wifi).icon(Icon::Globe).subtitle(network_name)) // Signal<String>
    .row(NavigableRow::new("Bluetooth", open).icon(Icon::Link).subtitle("2 devices").value("On"))
```

A *subtitle* says what the row is, or its state now ("Connected to Home"); *help* says how to use the control ("Turn this off to save power"). A row may have both. The subtitle is a string or a signal, not shown while it is empty; the icon is a semantic `Icon`, its name, or a platform symbol, as a list row's.

| Presenter | Icon | Subtitle |
|---|---|---|
| Grouped rows | At the leading inset, centred on the row | Under the label, above error and help |
| Stacked labels | Before the label, on its first line | Under the label, above the control |
| Label column | Before the label, inside the label column | Under the control, above error and help, so the label keeps its control's baseline |

| Behaviour | Default | Override |
|---|---|---|
| Rows without an icon, in a grouped section where another row has one | Labels (and the separators) start after the icons, at one edge | `Section::icon_column(IconColumn::PerRow)`: each row on its own |
| Icon colour | `SecondaryLabel` | `.icon_color(..)`, while the section is enabled; a disabled section draws every icon in `TertiaryLabel` |
| Icon size | `LayoutMetrics::row_icon_size` | None: one size keeps the labels aligned |
| Subtitle length | Two lines, then an ellipsis | `.subtitle_lines(n)`, `0` for every line |

A checkbox row (`Field::checkbox`), whose control shows its own label, has its icon in the label's place and its subtitle under the control. The icon is decoration, hidden from assistive technology. A new subtitle updates the control's description and is not announced. A row using both costs two more widgets, and one using neither costs none; a change of presenter moves both without rebuilding the control.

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
| Label column | One label column through the whole form, as wide as its widest label up to `LABEL_COLUMN_SHARE` (40%) of the form's width; longer labels wrap, and a label word wider than that stacks the form rather than being clipped (see Narrow windows). Labels sit at the column edge the idiom's `label_alignment` gives (trailing on macOS), on their control's first baseline. Every control in every section starts at one edge, text entries spanning the rest; help and error sit under the control in a row of their own, so they never move the label. | `Space::Control` from the label column to the controls; `Space::Related` from control to help; `Space::Control` between fields. |

**Structure.** A form is one `Grid` of two columns. Each row is a grid row of its label-column cell and its line (the control, with the label beside or above it where the presenter puts it), then a row for its help and error, then one for the divider or space before the next row. A section's header, footer and the space between sections are rows across both columns, and its group surface is a cell behind its rows (`GridItem::row_span` and `GridItem::behind`), painted only while grouped. Under grouped rows the footer starts at the row inset, with the rows' text, and wraps inside the trailing inset. Because the surface lies behind its rows rather than holding them, every section's rows share the label column; the surface is hidden from assistive technology, and the section header names the section.

**Narrow windows.** A label column needs room for a control at least `MIN_CONTROL_WIDTH` (200 points, about 25 characters) beside the column at its widest. While the form's window (less its margins) is narrower than that, a label-column form presents its labels stacked instead (`DESIGN_SYSTEM.md` §6.6), and goes back when the window widens. The form's grid also collapses on its own width (`Grid::collapse(GridCollapse::Stack)`): its control column keeps a floor of what the 40% label column and its gap leave of the form (of the form's own width, so forms side by side each keep their label column), so a label whose widest word does not fit the label column (a long German compound, "Fahrenheit" at 200% text) stacks every label above its control instead of being clipped, and the same goes for a form in a pane narrower than its window. Labels stacked by the grid look as the stacked presenter's do: at their control's leading edge, `Space::Related` above it. (A stacked label long enough to wrap keeps the idiom's text alignment between its lines.) In a grouped row a text entry shares its line with its label, and never gets less than four body line heights of it (64 points on macOS at the standard text size, room for about eight characters, and twice that at 200% text). Where the label's widest word leaves less, because of a long word, large text, an icon column or a narrow pane, that row alone puts its label above the entry, `Space::Related` apart. A date or time picker shares the line as an entry does, and the least it gets is all of its parts, so its label goes above it sooner; a date and time then break onto two lines if they must. A control with a width of its own (a switch, a button, a slider) stays beside its label. A form that sizes itself to its content (one placed in a `Row` without growing) stays stacked once it has stacked, so give such a form a width or let it fill its container if its window can widen again.

**Re-presentation.** A form is built once. What differs between presenters (the label beside or above the control, the row insets and dividers, the group surface's chrome) is shown, hidden or restyled reactively, so when the idiom changes (a theme switch, a `ThemeScope`) or the window crosses the width a label column needs, no control is rebuilt: each keeps its native widget, its value (bound to a signal or not, so an unsaved edit survives) and its keyboard focus. Each label, help text and error has a place in every presenter (the label column's cell, the grouped row's leading column, the line above the control); all but one are hidden. The label column's cells sit in a grid column that is empty, and so takes no width, in the other presenters; being only text, they are rebuilt when the idiom's label alignment changes. A theme change that keeps the presenter only moves frames.

A `Field`, `LabeledContent` or `NavigableRow` used on its own presents as a one-row form.

**Edges and baselines.** Controls line up by their visible edges: a trailing value's text, or the unit after a number, ends at the row inset where a field's bezel does, and a stacked label's text and the help under a control start at the control's edge. A row's label meets the first line of text in its control, also when that is a baseline-aligned row of several (a number with its unit); a row that centres its contents, like a slider with its value, is centred with its label.

**Rows that come and go.** When a form is built again (in a `Dyn`), a row keeps its control, with its focus and typed text, wherever it is among the rows now, and so does a section. A section goes by its title and a row by its label: the label wins, so two rows whose labels swap are taken for rows that changed places. `Field::key`, `LabeledContent::key`, `NavigableRow::key` and `Section::key` settle it: rows with keys go by those alone. A label that changed (a count, another language) goes by its place between its neighbours, and rows of one label by their order. A title, a label, help, an error, a subtitle and an icon may come and go without the control being built again. See [What keeps its widget](REACTIVITY.md#what-keeps-its-widget).

**Keyed rows.** `Section::rows_keyed(items, key, row)` adds a row for each item of a reactive list (`items` is a closure, as for `list_keyed`), and `row` builds that item's `FormRow`. A row whose key stays keeps its controls (their widgets, values and focus) when the list changes. Keyed rows are grouped, separated and labelled like the section's other rows: the separator after a row shows only while a row follows it. A section of keyed rows only, all of them empty, draws no group. Under a label column, each keyed row aligns its own label and control, and the column through the form's other rows does not run through them.

**Navigable rows.** `NavigableRow::new(label, on_activate)`, with an optional `.value(..)` (a string or a signal) and `.test_id(..)`, is a row that opens something: the label, the value in the secondary colour, and the disclosure chevron (`Icon::ChevronRight`, decorative) at the trailing edge. The whole row is one button named by its label. A click, or pressing it from the keyboard the way the platform presses a focused button, runs `on_activate`, and it takes the list row's hover style.

**A section's enabled state.** `Section::enabled(bool or signal)` disables every control in the section's rows while it is `false`, its keyed and navigable rows included. This applies on top of each control's own `enabled`, so a control the app disabled stays disabled when the section is enabled again. While the section is disabled its rows' text is drawn in `TertiaryLabel`: labels, subtitles, help and values (text in a `LabeledContent` too, whatever colour the app gave it), so nothing reads stronger than its label. That includes a client's own label in a composite `LabeledContent`, which gets the client's colour back, or the one set meanwhile, when the section is enabled. An error keeps its colour, and a control draws its own disabled title. A form nested in a row's content is disabled with the row, but its text follows its own sections. A disabled navigable row does nothing when clicked. **Not yet:** a client's own control (a primitive node) inside a composite row is not disabled.

**Grouped rows, cards and checkboxes.** A grouped row is at least the idiom's form row height (36 on macOS, 68 on Windows, 50 on GNOME), and rows are `row_gap` apart (0 on macOS and GNOME: rows join in one group with separators; 4 on Windows: each row is its own settings card). Both are local values from `docs/design/WAVE4B.md` until WS-9D's `LayoutMetrics::form_row_min_height` and `row_gap` land. Where the backend paints surface roles and the theme's control style is not `Themed`, a group or card is the platform's own (`SurfaceRole::Group`); otherwise it is the theme's `components.group`. `Field::checkbox(title, on)` is a checkbox row: the title is the checkbox's own, and it sits in the control column under the controls above it (at the leading edge when labels stack or rows are grouped).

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
    .build_rows(BuildRows::Visible)           // build only the rows on screen
    .multi_selection(selected)                // Signal<Vec<Id>>, kept in list order
    .on_activate(|ids| open(ids))             // Return, or a double click
    .context_menu(|ids| Menu::new("")
        .item(MenuItem::new(format!("Stop {}", ids.len()), move || stop(&ids))))
    .empty(|| EmptyState::new("No Virtual Machines"))
    .into();
```

**Which rows it builds.** `.build_rows(BuildRows::Visible)` builds only the rows on screen and a few around them, as the user scrolls, so a list of a million rows costs what a screenful does. Use it for any list that can grow past a few hundred rows (files, messages, log lines, search results), and keep state that must outlive scrolling (a text being typed, an expanded disclosure) outside the row: a row scrolled far away is dropped and built again. Without `build_rows` a list builds every row when it is mounted, as `BuildRows::All` does; that is right for a short list whose rows hold their own state, and it is what `ListSizing::FitContent` always does, since a list as tall as its rows needs every row. Virtualisation is opt-in, so an existing list mounts exactly what it did. The two look and behave the same: the same row heights, insets, selection rules and keys. `.row_info(|t| RowInfo::new(&t.name).enabled(..))` tells a `Visible` list each row's type-to-select text and whether it is enabled without building it; without it the row closure runs for the rows asked about. A `Visible` list needs the backend's `tables` capability; without it (the AppKit backend until W6-G) it mounts the composed list and warns once in debug builds if it holds more than 500 rows.

**Data.** The list's props are plain data: `List::from_items(items)` takes `ListItem { key, row: ListRowProps }`s, a `Vec` or a `Signal<Vec<..>>`, with accessories by key from `.accessory(|key| ..)`. `List::new(items, key, row)` is the Rust adapter that derives the rows from app values; its rows can carry their own accessory.

**Rows.** Items are keyed: a row whose key survives an update keeps its widgets, and a reorder moves widgets rather than recreating them. A `ListRow` has a title (its accessible name), an optional subtitle (read with the title, see Accessibility), an optional icon and an optional trailing accessory, which stays accessible on its own. Rows are at least the idiom's row height.

**Long text.** The title and the subtitle each keep to one line and end in an ellipsis; a line break in either does not add a line. To show more, `ListRow::title_lines(n)` and `subtitle_lines(n)` allow up to `n` lines, or every line with `0`; the row grows to fit. In the composite schema, `titleLines` and `subtitleLines` are whole numbers on one row's record, or on the list for all its rows. The text is cut at its end only.

**A row too narrow for both.** The text gives up its width first, down to nothing, and then the gap before the accessory. Until then the accessory keeps its whole width. An accessory wider than the row's content is limited to that width, so it never passes the row's edge. An app that sets a larger `min_width` on its accessory gets that width, and the row clips what does not fit.

**Selection.** `.selection(Signal<Option<K>>)` for single selection, `.multi_selection(Signal<Vec<K>>)` for multiple, or neither. The list reads and writes the signal, so the app can set the selection too. Rows that leave the list leave the selection; a key that was never in the list (a selection restored before its items load) is kept.

| Input | Single | Multiple |
|---|---|---|
| Click | select the row | select only the row |
| ⌘-click (Ctrl-click on Windows and Linux) | select the row | add or remove the row |
| Shift-click | select the row | select from the anchor (the last row clicked) to the row |
| ↑ ↓, Home, End | move the selection | move the selection |
| Page Up, Page Down | move by the rows the list shows | move by the rows the list shows |
| Typing | select the first row from the current one whose title starts with what was typed (ignoring case; a pause of `TYPEAHEAD_TIMEOUT_MS` starts over; a repeated letter steps through the rows starting with it) | the same |
| Shift-↑ ↓, Shift-Home, Shift-End | | extend from the anchor |
| ⌘A (Ctrl+A) | | select every row |
| Return, double click | activate | activate the selection |

The keyboard starts from the row last clicked or moved to while it is still selected, and otherwise from the selection the app set. A click activates as it is released, on the row that was pressed: dragged away and back it still does, and released on another row, on a control in the row or outside the list it does not, nor if the row has gone meanwhile. It activates that row alone. A modified double click edits the selection and activates nothing. In a list that does not select, Return and a double click activate the row last clicked. The row last clicked and the range anchor survive an ancestor rebuilding the list in place: the list keeps its widget, and leaves them on its focus handle for the next build of that widget, which takes them (so nothing holds a removed row's key). A build that starts with no rows does not take them: when rows come back, Return needs a fresh click.

Actions only ever receive keys whose rows are in the list: a key the app put in the selection before its row arrived stays selected but is not passed to `on_activate` or the context menu.

Return has one owner per press. A focused list claims it (with `Surface::on_key_press`) only when it activates rows; then the window's default button does not fire. With nothing to activate (no selection, no `on_activate`, or no row clicked in a list that does not select), Return goes on to the default button. The list also claims the arrow keys, Home, End, Page Up and Page Down it moves by, the characters it types to select with, and ⌘A (Ctrl+A) in a multiple-selection list.

**Native pointer input.** A row selects on a primary press, and activates on its release, delivered as pointer events, which the AppKit, Win32 and GTK backends deliver since WS-4C, WS-5C and WS-6C.

A click focuses the list. On macOS a Control-click is left to the context menu, as AppKit does. The list itself takes keyboard focus, not each row, so Tab moves past it in one stop. The focused list draws its selection in the selected-content colours (`ColorToken::SelectedBackground`, `SelectedLabel`); a list without focus draws it in the list row style's pressed fill. Every text the row draws itself (title, subtitle, detail, a sidebar's badge) takes a colour that reads on that fill, at 4.5:1 or more; a view the app puts in a row keeps the colours the app gives it.

**Context menu.** The hook is called with the keys the menu acts on:

- on a selected row, every selected row;
- on a row outside the selection, that row, which becomes the selection (in a `ListStyle::Sidebar` list it acts on that row and leaves the selection, as a source list does);
- on the list itself (the Menu key, or below the rows), the selection, possibly empty.

Return an empty menu to show none. The empty slot, while shown, fills the list's frame, so an `EmptyState` centres in the list.

**Size.** A `Visible` list's cost does not depend on its length. Its benchmark (`crates/aluminium-testkit/benches/rows.rs`, criterion, optimised, on an M-series Mac) mounts 100,000 rows in about 0.15 ms, scrolls one step in about 3.6 µs at a thousand rows and at a million, jumps a page of a million rows in about 20 µs, selects all of 100,000 rows, none of them known yet, in about 1.4 ms (2.2 ms with every other row disabled), and holds about 38 bytes a row. Editing one row of a `RowStore` (`List::from_store`) costs what it changed and reads only that row's key (about 1.2 µs at 100,000 rows); a closure of items (`List::new`) is read whole and diffed by key, about 0.25 ms at 100,000 rows when one changes. A list that builds every row is meant for up to a few hundred rows; every row is a widget. Its tests pin the cost: a 500-row list mounts with three widgets and a fixed number of mutations a row; moving the selection repaints only the two rows involved (and scrolls one into view); appending, editing or removing a row creates or destroys only that row's widgets. Moving a row reuses every widget with one `Reorder`, but every row it passes moves, so moving the last of 500 rows to the top also sends a frame update for each (about 500 mutations, no widget created or destroyed). In a release build on an M-series Mac, mounting 500 rows takes about 23 ms and an item update about 20 ms, which is the cost of laying out the scroll view's content. Without `build_rows`, such a list warns once in debug builds when it passes 500 rows and names `BuildRows::Visible`; `.build_rows(BuildRows::All)` keeps every row and silences it. A `Visible` list with `ListSizing::FitContent` builds every row and warns at mount that the size needs them, naming `ListSizing::Fill` and `MaxVisibleRows(n)`. `.overscan`, `.after_reorder`, `.insertion`, `RowsHandle::visible_rows` and an aligned `RowsHandle::scroll_to` need the rows built natively, and warn once on a list that builds every row.

**Without native tables.** Where the backend has no `tables` capability (none of AppKit, Win32 and GTK since wave 6: W6-G, W6-F, W6-I; a backend of its own may still lack it), a `Visible` list and a `Table` compose every row as native widgets, however long they are. Mounting costs time for each row, about 0.45 ms with one column and about 1 ms with four (CPU time, release build, AppKit on an M-series Mac, measured on a loaded machine). The time on screen is longer: 1.5 to 6 times as long under load. A debug build spends about 3.5 times the CPU time. A mount takes about a second at 1,000 to 2,000 rows, and 10,000 rows take tens of seconds or minutes, which looks like a hang. The debug warning fires past 500 rows (`LONG_LIST`), before a mount reaches a second. On such a backend keep a list or table to a few thousand rows, or page or filter its items.

**Disabled rows and test ids.** `ListRow::disabled(true)` shows a row that is there but unavailable: drawn in the style's `disabled` foreground (the tertiary label colour by default), reported disabled, and never selected or activated. Clicks, the arrow keys (which step over it), Home and End, Select All, Shift ranges, type-to-select and Return all pass it by; a context click on it shows no menu. `ListRow::test_id(id)` gives a row an identifier for UI tests.

**Accessibility.** The list has the list role and its `label` as its name. Each row has the list-item role and its title as name, and reports whether it is selected (`a11y_selected`); the row's own texts are hidden from assistive technology so they are not read twice. The subtitle is read with the title, the platform's way (`SubtitleAccessibility::Auto`, since phase 5b-7): in the name, `"Title, subtitle"`, on macOS and Windows, as VoiceOver reads a table row's texts and Narrator a list item's (a VoiceOver hint or UI Automation help text is read after a pause, or only on request); the description on Linux, as libadwaita's action rows give theirs and Orca reads right after the name. `ListRow::subtitle_accessibility` picks `Name`, `Description` (the accessibility help) or `Hidden` instead. A keyboard move scrolls the row it moves to into view (`FocusHandle::scroll_to_visible`). Assistive technology can select a row, and press it where the list has an `on_activate`, which selects and activates that row as Return does; where several can be selected it can add and remove rows. Selecting leaves the keyboard focus where it is, a press gives it to the list. Disabled rows, and all rows behind a dialog, offer or do nothing. A list with `ListRow` content of an app's own needs nothing for this; a surface of your own offers the same with `Surface::a11y_actions`.

**Style, size, gap, icons.** `.style(ListStyle::Sidebar)` draws rows in the theme's `sidebar_row` style on a clear background (a `Sidebar` uses it). `.style(ListStyle::Pane)` is for a list that fills a split pane edge to edge (a mail or notes app's middle column): the `list` style's background without its box (no border, no rounded corners), with `list_row` rows. `.sizing(..)` sets how tall the list is: `ListSizing::Fill` (the default: it fills the height it is given and scrolls), `FitContent` (as tall as its rows, no scroll view: a short list in a page), or `MaxVisibleRows(n)` (as tall as its rows up to `n` rows, then it scrolls). `MaxVisibleRows(n)` is as tall as the first `n` rows as they are: a row with a subtitle or a second title line counts at its own height, not the platform's row height. A list with fewer rows is as tall as they are, an empty one keeps room for one row, and a change to one of the first `n` rows resizes the list. That is the same on every platform, with or without native tables. `.gap(space)` separates rows. (`gap` is the name of this setter on every container; `spacing` is the same setter under its older name.) `ListRow::icon` takes a semantic `Icon` (or its name; an unknown name warns in debug builds and draws `FALLBACK_ICON`), drawn at the theme's row icon size (`LayoutMetrics::row_icon_size`, 16 points); `ListRow::symbol` is the escape hatch for a platform symbol name.

**Not yet:** sorting a list (a `Table` sorts), and dragging rows (it waits for general drag and drop).

## Table

```rust
let table: View = Table::new(move || vms.get(), |vm| vm.id)
    .label("Virtual machines")
    .column(TableColumn::new("name", "Name", |vm: &Vm| Cell::text(vm.name.clone()).icon(Icon::Terminal))
        .width(TableColumnWidth::flexible())
        .sort_by(|a, b| natural_cmp(&a.name, &b.name)))
    .column(TableColumn::new("cpu", "CPU", |vm: &Vm| Cell::number(format!("{:.0}%", vm.cpu * 100.0)))
        .sort_by(|a, b| a.cpu.total_cmp(&b.cpu)))
    .sort(sort)                                // Signal<Option<SortOrder>>
    .multi_selection(selected)
    .on_activate(|ids| open(ids))
    .empty(|| EmptyState::new("No Virtual Machines"))
    .into();
```

Keyed rows of cells under column headers, on the same rows core as a `Visible` list: the selection table above, type-to-select, Return and the context menu work the same, and a table builds only the rows on screen unless `.build_rows(BuildRows::All)` says otherwise. Text cells (`Cell::text`, `Cell::number`, with `detail`, `icon`, `lines`, `secondary`) are data the backend draws natively; `Cell::view` hosts any view in the cell, a real widget that stays built while it has focus. Clicking a sortable header sets `sort` (ascending, then descending); `.sort_mode(SortMode::App)` leaves the order to the app's items. `RowsHandle` scrolls to a key (`.handle(&h)`, `h.scroll_to(&key, RowAlign::Center)`) and reports the rows in view. Every behaviour has a typed default and an override: `row_height`, `activation`, `separators`, `header`, `reorderable_columns`, `layout`, `after_reorder`, `insertion`, `type_select`, `overscan`, `style`, `strings`.

**Column widths.** `TableColumnWidth::Flexible` columns (the default) share the width the others leave, to the fraction, each at least its `min` and at most its `max` from the start (a width kept in a `layout` stays within a `min` and `max` the app gives, too; a `min` above the `max` wins). Without a `min`, the width its title needs is the default and no bound: the app's `ideal` and `max`, and a width kept in a `layout`, win over it. So the columns end at the table's edge, in a wider or narrower window too. Under their least widths together, the table scrolls sideways. The width shared is the frame less what the platform keeps (`PlatformMetrics::table_inset`: the padding of AppKit's inset style, a scroll bar beside the rows, the room of Windows' scroll indicator, a look's border). A column the user resized keeps that width: the flexible columns after it take the difference, those before it stay where they are unless the last column would end up outside the table. A new `layout` from the app starts again from its widths. The core shares the width; a backend draws the columns as wide as it is told. A backend without native tables does not share: its composed table keeps each column at its ideal width. When a column gets wider or narrower, the measured heights of the rows not on screen are estimates again, and the topmost row stays where it is.

**The header's height** is `theme::table_header_height`: AppKit's own 28 points on macOS, under every theme, since AppKit draws the header's line and starts the rows for that height only; elsewhere one line of the body font with room above and below, at least 32. AppKit's inset style starts the first row a few points under the header, as in any `NSTableView` of that style.

**A selection set with new rows.** A handler may replace the rows and set the selection together, in either order: the selection the app set wins, less any key the new rows do not have. Without a new selection from the app, the selection follows the rows by key and `after_reorder`/removal rules as before.

**The header by the keyboard.** On Windows, drawn and in the WinUI preview, the header of a table with a column that sorts is a stop of its own before the rows: Left and Right go from title to title, beginning with the sorted one, and Space or Return sort by it as a click does. Tab goes on to the rows, and Shift+Tab from the rows to the header. Only Tab goes to the header first: a press, a focus by the app, F6 from the toolbar and a focus that comes back with its window have the keys at the rows. A table without such a column has no stop there.

**Tab and the controls in cells.** On Windows, drawn and in the WinUI preview, Tab goes from the table or list to the controls of the row that has the arrow keys (the lead row), and then on to what is after the table: so a hundred rows with three controls each are not three hundred stops. An arrow key moves to another row, also where rows cannot be selected, and Tab then goes to that one's controls. While no row has the arrow keys, or that row is scrolled out of view, Tab goes through the controls of all rows in view, row by row. From a control that was clicked in another row it goes through those of that row. Shift+Tab goes the same way back, and from outside always to the row that has the arrow keys. In the drawn table the controls of a disabled row, which the arrow keys pass by, come with those of the enabled row before it (or after it, if none is before); in the WinUI preview these are reached only while no row has the arrow keys.

**Accessibility.** A table or list with an `on_activate` lets assistive technology press its enabled rows, which focuses the table, selects that row alone and activates it. On macOS the press is on the row's texts, as AppKit gives a row none that works, so a row of `Cell::view`s alone has no press there. A control in a cell keeps its own. On Windows each cell has the title of its column for a screen reader, and a title that sorts can be pressed. In the WinUI preview a program gets the titles from the cells and from the header, but not by asking the table for all of them.

Without the backend's `tables` capability a table mounts a composed grid in a scroll view: header buttons that sort, the same cells as labels, no column resizing or reordering. It builds every row and warns once in debug builds past 500. Every row costs mount time, about 1 ms of CPU for four columns in a release build, so a 10,000-row table takes tens of seconds to appear. The List section's "Without native tables" paragraph has the measurements. Win32 (W6-F), AppKit (W6-G) and GTK (W6-I) have native tables. On AppKit the table is a view-based `NSTableView` with AppKit's own look (`.inset`, `.sourceList` for a sidebar, `.fullWidth` for a pane) under the platform's theme, and a `List` keeps the composed list's look so the two match. On GTK a table is a `GtkColumnView` (a `List`, one column without a header, is a `GtkListView`) in libadwaita's styles under the platform's theme: `.data-table` for a table, `.rich-list` for a list, `.navigation-sidebar` for a sidebar; its header is as tall as the composed table's (`theme::table_header_height`) and its titles are as faint as libadwaita draws them (40 % of the text colour, below 4.5:1; a theme of its own gives a table its own header colour), and a `List` keeps the composed list's look so the two match. Where a theme is not the platform's own, the core sends the table its `TableLook` (`Components::table_header` and the list row style's paints) and the backend draws the header and rows in it.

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

A persistent inline message on the banner surface, filled with its severity's subtle background (`InfoBackground`, `SuccessBackground`, `WarningBackground`, `DangerBackground`) and bordered and iconed in its colour (`Info`, `Success`, `Warning`, `Danger`). It has an optional icon, an optional action button, and a dismiss button when there is an `on_dismiss` handler. The app owns the banner's visibility. The dismiss button's title is "Dismiss" unless set with `.dismiss_title(..)`, so apps can localise it.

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

## Commands

```rust
App::new()
    .name("Contacts")
    .commands(move || Commands::standard()
        .command(CommandGroup::File, Command::new("contact.new", "New Contact")
            .icon(Icon::Add)
            .shortcut(Shortcut::new(Key::Character('n'), Modifiers::PRIMARY))
            .on_invoke(move || add()))
        .command(CommandGroup::Custom("Contact".into()), Command::new("contact.delete", "Delete Contact")
            .role(CommandRole::Destructive)
            .enabled(selected)
            .confirm(Alert::new("Delete the contact?")
                .action(AlertAction::destructive("Delete"))
                .action(AlertAction::cancel()))
            .on_invoke(move || delete())))
    .settings(settings)
```

A command is declared once, with an id, a title, an icon, a shortcut, a role, whether it is enabled and whether it is checked (`Bound<bool>`s, or `enabled_with` / `checked_with` closures), and its handler. Every surface reads the same command: the menu bar, toolbar items (`ToolbarItem::command(id)`), context menus (`CommandMenu`), buttons (`Button::command(id)`) and the primary menu. A disabled command does nothing from any of them, and a command with `confirm` asks first and runs only when the user confirms. `confirm_with(|| -> Option<Alert>)` builds the alert each time the command is invoked, so it can name what it acts on ("Delete “Groceries”?"); `None` runs it without asking.

**Submenus.** `Commands::submenu(group, "Move to Folder", [commands])` puts a submenu in the group's menu, after the group's commands declared so far. Its commands are declared like any other: they are found by id, their shortcuts work, and reachability counts them. GNOME's primary menu and a toolbar's overflow have no submenus, so they list those commands in the submenu's place. `CommandMenu::submenu(title, CommandMenu)` does the same in a context menu. For items that are not commands (one per folder), convert the `CommandMenu` into a `Menu` and add a `Menu::submenu` of your own. **Breaking:** `CommandMenu::entries` is now a `Vec<CommandMenuEntry>` (`Command(id)`, `Separator`, `Submenu(title, menu)`); it was `Vec<Option<String>>`.

**Menu bar by idiom.** The behavioural idiom follows the platform the app runs on. On macOS: an app menu titled with `App::name` (About, Settings… ⌘,, the app's own App commands, Quit), File (with Close Window), Edit, View, the app's own menus, Window (Minimize, Zoom, Bring All to Front) and Help. On Windows: File ends with Settings and Exit, Help has About. On GNOME: File ends with Preferences and Quit, and the App and Help groups are also in the toolbar's primary menu. `Commands::standard()` adds the standard Edit, Window and Quit items. Settings gets its command (⌘, / Ctrl+,) when the app declares settings and no Settings-role command.

**Reachability.** `command_reachability(ui, window, &declared_commands())` lists the declared commands no surface shows (menu bar, native or composed toolbar, buttons, primary menu). The shell tests assert it is empty for every idiom and for four capability sets (everything; no toolbars; no toolbars nor split views; no modal surfaces), and on a backend without a menu bar.

**Without a menu bar.** Every native backend has one, but a backend that does not (a future mobile or web backend) would lose what the menu bar carries, so a shell app's windows make up for it: a window without a toolbar gets one holding just the primary menu (which then holds every command), and each command's shortcut (Ctrl+, / ⌘, for Settings among them) is the key equivalent of a button that takes no space, takes no focus and is hidden from assistive technology.

## Toolbar

`Window::toolbar(|| Toolbar::new().item(ToolbarItem::command("contact.new")).item(ToolbarItem::flexible_space()).item(ToolbarItem::search("Search").bind(query)).into())`. Items have a placement (`ToolbarPlacement`, including `Principal` and `Search`). `ToolbarItem::choice(id, ["Grid", "List"], mode).icons([..])` is a choice like a segmented control: a toolbar toggle per option, the one at `mode` pressed, and picking one writes its index. It is composed from toolbar buttons, so it is native wherever the toolbar is, and it goes in the centre unless placed. `ToolbarItem::search(..).bind(query)` is bound both ways: edits write `query`, and writing `query` (clearing the search) changes the field. `.focus_handle(&find)` lets a Find command focus it. On a native toolbar both need `Capabilities::toolbar_search_control` (the core warns once without it, and the field then only reports its text). The composed toolbar always has both. The toolbar is the backend's own (`SetToolbar`) where it has toolbars and a composed row where it does not; both carry the same commands and states. In the composed row an item with an icon is its icon alone (Show Sidebar's sidebar symbol, a choice's icons), named and tooltipped with its title, its checked state drawn selected, as native unified toolbars show icons; an item without one is a titled button. On the Windows idiom every composed item is drawn subtle, like a Fluent command bar: the theme's `toolbar_item` style, with no border or fill at rest, the subtle fill under the pointer, the pressed fill while pressed, a checked item selected and a disabled title dimmed. macOS and GNOME draw titled items as bordered push buttons. A native Win32 command bar is wave 5. Commands not in the toolbar are in a primary menu ("Main Menu") when the app has no menu bar, and the App and Help groups are on GNOME.

## NavigationSplit, Sidebar, Inspector, Tabs

```rust
NavigationSplit::new(
    move || Sidebar::new(current)
        .section(SidebarSection::new("Mail")
            .item(SidebarItem::new("inbox", "Inbox").icon(Icon::Download).badge(unread)))
        .footer(SidebarItem::new("trash", "Trash")),
    move || Dyn::new(move || mailbox(current.get())),
)
.inspector(Inspector::new(|| details()))
```

A `NavigationSplit` is a `SplitView` of the sidebar and content (and an inspector), or a composed row where the backend has no split views. Below `COMPACT_WIDTH` (600 points) the sidebar collapses, and "Show Sidebar" shows it over the content until a destination is chosen. "Show Sidebar" is the window toolbar's leading item with the sidebar symbol (`Icon::Sidebar`, `ToolbarPlacement::Navigation`, which AppKit puts before the sidebar's tracking separator) when the window has a shell `Toolbar`, native or composed. In a window without one, it is the same symbol as a button above the content. (On AppKit it becomes `toggleSidebar:` once WS-4D2 maps it.) The selection is kept, and widening restores the divider where the user left it. An inspector hides below `INSPECTOR_WIDTH` (1000). Sidebar sections share one selection. A badge (a count) hides while empty and follows the idiom: plain secondary text on macOS, as source lists show counts (a filled pill there means unread or attention); a pill on the theme's badge style on GNOME and Windows (an InfoBadge). `Sidebar::context_menu(|key| menu)` gives each item a menu; as in a source list, the context click leaves the selection (the destination shown) where it was. `Sidebar::footer_action(view)` adds a control at the sidebar's very foot, after the footer items ("New Folder"). A sidebar row's test id is `SidebarItem::test_id`, or `nav.<key>` for a string or integer key (`nav.inbox`, `nav.3`); other keys need one set to be found. `Tabs` keep each tab's content (built once, hidden when not selected): a segmented control on macOS, a tab bar elsewhere. Either is one choice of several to assistive technology: a radio group named by `Tabs::label` ("Tabs" unless set), a tab bar's tabs its radio buttons (the protocol has no tab roles).

**Tab strip.** A `Tabs` strip is a radio group named by `Tabs::label`, and each tab a radio button with its selected state, on every platform (the segmented control on macOS is the native equivalent).

**Pane width.** `use_pane_width()` gives the width of the pane a view is built in (the sidebar, the content, the detail or the inspector; the window outside a split) as a `Memo<f32>`. It is the width layout gave the pane, so it counts a minimum width that its content holds it to, and it follows the divider, the window, collapsing panes and a sidebar shown over the content. A page can use it to choose how many columns fit beside the sidebar. A change to the width and the layout that follows from it belong to one update, so no frame shows the old choice at the new width. While a pane is first being built it is an estimate, corrected before the pane is shown. Content that changes the pane's width by reading it is laid out a few times and then left as it is.

**Detail.** `NavigationSplit::detail(|| note())` adds a third pane after the content (a notes app's folders, notes and note). The content keeps `NavigationSplitProps::content_width` (the theme's sidebar width by default) and the detail takes the rest. Below `collapse_below`, the content and the detail stack:
- The app's `detail_shown(signal)` picks which one shows. The app sets it when the user opens an item.
- A Back button (`tags::DETAIL_BACK`, the back chevron, or the back arrow on Windows) sits above the detail and clears the signal.
- The sidebar is shown from the stack's root only. While the detail is stacked, the window's Show Sidebar item goes away.

Both panes stay built while hidden, so neither loses its state, and widening shows all three again. **Not yet:** the divider between the content and the detail is fixed (wave 5, like the inspector's). **Not yet** (wave 5): a sidebar or inspector toggle in a wide window, which needs controlled `SplitView` collapse.

## Settings

`App::settings(|| Settings::new().pane(SettingsPane::new("General", Icon::Settings, general)))`. The Settings command and shortcut (⌘, / Ctrl+,) open them as the idiom presents settings: a window on macOS (toolbar tabs for up to seven panes, a sidebar for more, titled with the current pane), a page in place of the content on Windows (in a `NavigationSplit`; a window when there is none), a dialog on GNOME. `Settings::presentation` overrides it. They open once: the shortcut again shows the same window, page or dialog. `Settings::navigation(SettingsNavigation::Sidebar)` lists the panes in a sidebar for any count above one, in the window (no toolbar tabs) and on the page (beside the panes, as the Windows Settings app does). Choosing a pane there does not leave the page. GNOME's preferences dialog keeps its view switcher. `SettingsNavigation::Tabs` keeps toolbar tabs however many panes there are. A pane's sidebar row has the test id `settings.pane.<index>`. `Settings::size(w, h)` and `min_size(w, h)` size the settings window; the default is `SETTINGS_WINDOW_SIZE` (600 × 480). `App::settings_scene(build)` makes settings the app's only scene: the settings window opens at launch. `open_settings()` opens them from app code. On Windows the page titles itself ("Settings", or the pane's name beside a sidebar of panes), the navigation pane shows Settings as its selected destination while the page shows, and `use_settings_page_shown()` tells a view beside the split (a status bar) whether the page shows.

## Alert and Dialog

`Alert::new(title).message(..).action(AlertAction::default("Save")).action(AlertAction::cancel()).action(AlertAction::destructive("Don't Save")).on_choose(|i| ..).show()`. Actions have roles (`Default`, `Cancel`, `Destructive`, `Alternate`); the idiom orders them (`alert_order`: macOS others, cancel, default; Windows default, others, cancel; GNOME cancel, others, default). Return chooses the default action and Escape the cancel action; a destructive action is never the default. With no default action Return chooses nothing and the alert stays up: a native alert button has one role, and the cancel button keeps Escape. A second default or cancel becomes an alternate. The alert blocks its window and is drawn as a sheet on macOS; `.behavior(AlertBehavior::BlockApp | NonBlocking)` makes it block every window of the app, or nothing. `Alert::suppression(title, signal)` adds the platform's own "Don't ask again" checkbox, under every behaviour: it shows the signal's value as the alert opens, and the signal has the user's choice by the time `on_choose` runs, whichever way the alert closed. Where the backend has no such checkbox (`Capabilities::alert_suppression`) the alert shows without it and the signal keeps its value. `.presentation(AlertPresentation::Native | InWindow)` chooses how it is drawn (see [Alerts](WIDGETS.md#alerts)).

`Dialog::new(title, content)` shows custom content above a scrim with actions ordered the same way; a click outside cancels, as Escape does: `.dismissal(Dismissal::EscapeOnly | Explicit)` turns the first, or both, off, and then only the dialog's buttons (and Return) close it. With no default action, Return chooses the cancel action, which keeps Escape too. Nothing in the window's toolbar reacts meanwhile; `.toolbar(ModalToolbar::Active)` leaves its buttons and menus working. On a backend with modal surfaces (`Capabilities::modal_surfaces`) the dialog is one: Return, Escape and key equivalents reach only its buttons, never the default button of the content beneath. AppKit and Win32 have modal surfaces. **Not yet** on GTK, which does not declare them: there the dialog answers Return and Escape while it has focus, but Return from a field inside it still reaches the window's default button (WS-6D).

## Toast

`let toasts = use_toasts();` while building a window, then `toasts.show(Toast::new("Message archived").action("Undo", undo))`. A toast shows at the window's foot on the overlay layer, one at a time, and is dismissed after its timeout (`DEFAULT_TOAST_TIMEOUT_MS`, 5 s), by its action, or by `Toasts::dismiss`; the next follows. It never takes focus. It has the status role in the accessibility tree and is announced as it is shown (`announce`), so a screen reader reads it without focus moving.

## StatusBar

`StatusBar::new().text("12 items").trailing_text("Synced")`: small text in the secondary colour on the toolbar surface, with leading and trailing slots. GNOME's apps have no status bar, so under the GNOME idiom it is hidden (no space, not in the accessibility tree). `StatusBar::shown()` says whether the idiom in scope shows one; where it is false, put what it says in the content, such as a count in the list's header.

## Plain-data shapes

What WS-3 Phase B encodes for the bindings. `Bound<T>` is a value, or a signal the client writes; slots are child views; events are callbacks the client registers.

| Component | Props | Slots | Events |
|---|---|---|---|
| `Form` | `style: FormStyle`, `context: FormContext` | `sections` | |
| `Section` | `title: Option<String>`, `footer: Option<String>`, `icon_column: IconColumn`, `enabled: bool` | `rows` | |
| `Field` | `label: String`, `help: Option<String>`, `error: Bound<Option<String>>`, `required: bool`, and the row props: `icon: Option<RowIcon>`, `icon_color: Option<Color>`, `subtitle: Option<Bound<String>>`, `subtitle_lines: u32` | `control` | |
| `LabeledContent` | `label: String`, and the row props | `content` | |
| `NavigableRow` | `label: String`, `value: Option<Bound<String>>`, and the row props | | `invoke` |
| `Group` | `title: Option<String>`, `padding: Insets`, `spacing: Space` | `children` | |
| `List<K>` | `label: Option<String>`, `focus_ring`, `items: Bound<Vec<ListItem<K>>>` (`key: K`, `row: { title, subtitle, icon, disabled, test_id }`), `selection: None \| Single(Signal<Option<K>>) \| Multiple(Signal<Vec<K>>)` | `empty`, `accessory` (per key) | `activate(keys)`, `context_menu(keys) -> Menu` |
| `EmptyState` | `title`, `message`, `icon`, `action: Option<String>` | | `action` |
| `Banner` | `severity`, `title`, `message`, `icon`, `action`, `dismiss_title` | | `action`, `dismiss` |
| `ProgressView` | `label`, `min`, `max`, `value: Option<Bound<f64>>` (`None`: indeterminate), `value_label: Option<Bound<String>>` | | |
| `Command` | `id`, `title`, `icon`, `shortcut`, `role: CommandRole`, `enabled: Bound<bool>`, `checked: Option<Bound<bool>>`, `help`, `confirm: Option<AlertProps>` | | `invoke` |
| `ToolbarItem` | `role: Command(id) \| Search { placeholder, text } \| FlexibleSpace \| Separator \| Choice { id, options: Vec<(title, icon)>, selected: Signal<usize> }`, `placement` | | `search(text)` |
| `Sidebar<K>` | `selection`, `label`, `focus_ring` | `sections`, `footer`, `actions` | `context_menu(key) -> Menu` |
| `SidebarItem<K>` | `key`, `title`, `icon`, `badge: Option<Bound<String>>`, `test_id: Option<String>` | | |
| `NavigationSplit` | `sidebar_width`, `collapse_below`, `autosave`, `sidebar_title`, `dividers`, `split_strings` | `sidebar`, `content`, `inspector` | |
| `Tab<K>` | `key`, `title`, `icon` | `content` | |
| `SettingsPane` | `title`, `icon` | `content` | |
| `Alert` | `title`, `message`, `style`, `actions: Vec<{ title, role }>`, `suppression: Option<String>` | | `choose(index)` |
| `Dialog` | `title`, `actions` | `content` | `action(index)` |
| `Toast` | `message`, `action: Option<String>`, `timeout_ms` | | `action` |
| `StatusBar` | | `leading`, `trailing` | |

## Container styles

The composed surfaces (a grouped section, a group, a list, its rows, a banner) take their background, border and radius from the theme's component table (`theme.components.group`, `list`, `list_row`, `banner`), so every theme and design kit restyles them through its tokens. A list row draws every part of `list_row` in each of its states: `rest`; `selected` (selected, list focused); `pressed` (selected, list unfocused); and `focused` (the row last clicked or moved to, unselected, list focused): background, foreground, border colour and width, and radius. The content components only override a focused selection's colours and a banner's severity colours. A grouped section or card, and a sidebar, use the platform's surface role (`SurfaceRole::Group`, `Sidebar`) where the backend paints surface roles; the theme's style is the fallback, and what a `Themed` control style uses.
