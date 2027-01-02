# Widget reference

Every widget Aluminium can put on screen, with its constructor, chainable
props, events, and what it becomes on each platform. For signals and dynamic
views see [REACTIVITY.md](REACTIVITY.md); for the layout system and style
methods see [LAYOUT_AND_STYLE.md](LAYOUT_AND_STYLE.md); for the protocol a
backend implements see [the backend contract](BACKEND_CONTRACT.md).

Views are cheap descriptions, not live widgets. A builder becomes a `View`
via `.into()`, or implicitly when passed to `.child(...)`. Plain strings
convert too: `From<&str>` and `From<String>` turn a string into a `Text`
(in TypeScript, bare strings anywhere a child is expected become `Text`).

Only twenty widget kinds exist natively: **Label, Button, TextInput,
SecureInput, TextArea, Checkbox, Switch, RadioGroup, Slider, NumberInput,
ProgressBar, Select, Image, Divider, Scroll, Surface, Shape, SplitView,
WebView, LogView** (the last four only on backends that declare them; the
core falls back otherwise). Everything else —
`Column`, `Row`, `Spacer`, and the container hosting a `Dyn` subtree — is
*virtual*: it participates in layout but creates no native widget on any
platform. Native trees stay flat.

The headless backend supports every widget and prop; it is what
`ALUMINIUM_HEADLESS=1` and `alu run --headless` use, and what the test
driver `HeadlessUi` operates on.

## Window appearance

`Window::appearance(WindowAppearance::System | Light | Dark)` chooses a
window's initial native appearance. To change that override later, call
`set_window_appearance(...)` from a direct event handler. It targets the window
whose event is being handled and panics if there is no current window. From an
effect or timer callback, capture `use_appearance_setter()` while building the
window and call that setter later; it always targets the window that captured
it. Both APIs send the existing `SetWindowAppearance` mutation in the event's
normal batch.
Passing `System` removes the override. `use_appearance()` reactively returns
the resulting effective `Appearance::Light` or `Appearance::Dark` reported by
the backend, which may differ from the requested override when it is `System`.

## Native file dialogs

Open/save panels use the normal main-thread mutation/event cycle. Call them
from a direct event handler; completion runs once on the UI thread and
receives `None` when the user cancels:

```rust
open_file_dialog(
    FileDialogOptions::new("Import vault").allowed_extensions(["kse", "json"]),
    |path: Option<std::path::PathBuf>| { /* import when Some */ },
);

save_file_dialog(
    FileDialogOptions::new("Export vault")
        .allowed_extensions(["kse"])
        .default_filename("vault.kse"),
    |path: Option<std::path::PathBuf>| { /* export when Some */ },
);
```

These helpers panic when called outside a window build or event-handler
context. macOS uses `NSOpenPanel`/`NSSavePanel`. GTK, Win32, and iOS currently
carry explicit implementation TODOs and immediately complete with `None`
(cancelled), so every request still invokes its callback exactly once.
Extensions may be passed with or without a leading dot; `default_filename` is
ignored by open panels.

## Multiple selection, folders and sheets

`choose_files` is the general form of `open_file_dialog`: it reports every
chosen path, or none when the user cancels.

```rust
choose_files(
    FileDialogOptions::new("Add photos")
        .allowed_extensions(["jpg", "png"])
        .multiple(true),
    |paths: Vec<std::path::PathBuf>| { /* empty on cancel */ },
);
choose_files(
    FileDialogOptions::new("Choose a project folder")
        .directories(true)
        .presentation(DialogPresentation::Sheet),
    |paths| { /* at most one folder */ },
);
```

`directories(true)` chooses folders instead of files and ignores
`allowed_extensions`. `presentation(DialogPresentation::Sheet)` attaches the
panel to the window where the platform has sheets, and is modal elsewhere.
When the window closes before the user answers, the callback is dropped
without running.

## Alerts

```rust
show_alert(
    AlertOptions::new("Delete “Notes.txt”?")
        .message("This cannot be undone.")
        .style(AlertStyle::Warning)
        .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
        .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
    |button: Option<usize>| {
        if button == Some(0) { /* delete */ }
    },
);
```

The callback runs exactly once, with the index of the chosen button in the
order given, or `None` if the alert closed without one (also on a backend
that cannot show alerts, after the current handler returns). An alert with
no buttons gets a single default "OK". Several alerts in a window are shown
one at a time, in order. `show_alert` must be called while the app
runs (from a window's content, a handler, an effect, a timer or `on_start`) and
panics otherwise. While a window is being built, or
handles one of its events (a menu item's handler counts: it runs in the key
window), the alert belongs to that window; from a status item's menu,
`on_start` or a timer it started it belongs to none. If its window closes
first, the callback is dropped without running.

By default an alert blocks what it is about: its window, or, when it was
asked for with no window current (from a status item's menu, say), all of
the app's windows. `.behavior(…)` chooses otherwise:

| `AlertBehavior` | The user cannot use |
|---|---|
| `Block` (default) | the alert's window; with no window, every window |
| `BlockApp` | every window of the app |
| `NonBlocking` | nothing is blocked; the alert stays above its window, or above the app's windows, until it is answered |

Status item menus keep working under all three.

`.suppression(AlertSuppression::new("Don't ask again"))` adds the platform's
own checkbox, under any behaviour. `show_alert_with_answer` reports it: its
callback gets an `AlertAnswer { button, suppressed }`. Where the backend has
no such checkbox (`Capabilities::alert_suppression`) the alert shows without
it, and `suppressed` is what `checked` was.

`.presentation(…)` chooses how the alert is drawn, and nothing else about
it: `AlertPresentation::Auto`, the default, is the platform's own alert on
macOS and GTK and one drawn inside the window on Windows; `Native` and
`InWindow` ask for either. Only the Windows backend draws alerts in the
window (`Capabilities::in_window_alerts`), as WinUI's `ContentDialog` in the
window's light or dark look; elsewhere all three are the native alert.

## Menus

`App::menu_bar` gives the app its menu bar. Without one, the platform's
standard bar is used (on macOS: the app menu with Quit, Edit, Window and
Help). `App::standard_menu_bar(StandardMenuBar::None)` leaves that out, with
its shortcuts (Command-Q and Command-W; Ctrl+Q and Ctrl+W elsewhere), and
adds nothing to a bar of the app's own: then give the user another way to
quit. Editing shortcuts in text fields always work.

`App::menu_presentation(…)` chooses how the app's menus are drawn: the menu
bar, context menus, status item menus and a toolbar's overflow menu.
`MenuPresentation::Auto`, the default, is the platform's own menus on macOS
and GTK and menus drawn in the app's theme on Windows; `Native` and `Drawn`
ask for either. `MenuBar::presentation`, `Menu::presentation` and
`Toolbar::overflow_presentation` override it for one bar, one menu (with its
submenus) or one toolbar. Only the looks change: items, shortcuts and what
assistive technology hears stay the same. A drawn menu also shows each
item's icon (`MenuItem::icon`) and its `MenuItemStyle::Destructive`, which a
command's menu items take from the command; native menus show neither yet.
`Drawn` is for Windows (`Capabilities::drawn_menus`): on macOS and GTK every
menu is native. **Not yet:** the menu bar's menus stay native on Windows too.

```rust
App::new()
    .window(Window::new("Editor", editor))
    .menu_bar(move || {
        MenuBar::new()
            .menu(
                Menu::new("File")
                    .item(MenuItem::new("Save", save).shortcut(Shortcut::primary('s'))
                        .enabled(move || dirty.get()))
                    .separator()
                    .submenu(Menu::new("Export").item(MenuItem::new("PDF…", export_pdf)))
                    .item(MenuItem::role(MenuRole::Quit)),
            )
            .menu(Menu::standard_edit())
            .menu(Menu::new("View").item(
                MenuItem::new("Sidebar", move || sidebar.set(!sidebar.get()))
                    .checked(move || sidebar.get()),
            ))
            .menu(Menu::standard_window())
    })
```

* `enabled` and `checked` take a value or a closure. A closure is reactive:
  when it changes, just that item updates. A disabled item's handler never
  runs.
* The builder itself is reactive too: if it reads a signal (a list of recent
  files, say), the bar is rebuilt when the signal changes.
* `MenuItem::role(MenuRole::...)` is a standard item with the platform's
  title and shortcut. Editing roles (Undo, Redo, Cut, Copy, Paste, Delete,
  Select All) act on the focused control and window roles (Close Window,
  Minimize, Zoom) on the key window; they ignore `on_select`. About,
  Settings and Quit run their `on_select` handler when they have one.
  Without one, Quit closes every window (each window's close handling still
  applies) and About shows the platform's about panel; Settings without a
  handler is disabled. On macOS, About, Settings and Quit move into the app
  menu wherever you put them.
* `MenuBar::standard()` is File (Close Window, Quit), Edit and Window;
  `Menu::standard_edit()`, `standard_window()` and `standard_file()` are its
  parts.
* Handlers run in the key window, so `show_alert` and the file dialogs work
  in them.
* A shortcut works while the window has focus, unless a focused text field
  uses the key itself (Cmd/Ctrl-A, C, V, X, Z) or a button has the same key
  equivalent. Return in a text area is a newline, but with Control or
  Command held (Shift or Alt too, or not) a shortcut on that combination
  takes it; without one it stays a newline.

Any widget can have a context menu, built when the user asks for it
(secondary click, Control-click, a finger's long press, the Menu key):

```rust
Surface::new()
    .child(Text::new(name.clone()))
    .context_menu(move || {
        Menu::new("")
            .item(MenuItem::new("Rename", rename.clone()))
            .item(MenuItem::new("Delete", delete.clone()).enabled(can_delete))
            .separator()
            .item(MenuItem::role(MenuRole::Copy))
    })
```

An empty menu shows nothing. The menu's handlers (and anything the builder
created) are dropped when it closes, whether an item was chosen or not, and
when the widget is removed, so an item's `enabled` closure may read the
widget's own signals.

An open menu is a snapshot. When a `Dyn` around it builds its view again:

* the menu of rows (`List`, `Table`, `Sidebar`) stays open where the list is
  certainly of the same collection, and the new menu for the rows it was opened
  on reads the same: entries, titles, enabled and checked. A choice runs the
  new handler, for those rows, wherever they are now and whatever is selected
  by then;
* the menu of a drawn `Select` stays open for the same signal (`bind`), with
  the same items and choice;
* any other closes, and so does one of a row that is gone or disabled. A menu
  on a plain widget is among them: only the app knows what it acts on, and the
  widget may show something else now. Keep it outside the `Dyn`, or use a list.

The keys of rows say which row only within one collection: two accounts may
both have a record 7. So a list goes on with an open menu only if it reads the
same store or signal (`from_store`, `from_items` with a signal), or if you gave
the list itself a key and it is the same. A list from a closure without a key
closes its menu when it is built again; so does a `Sidebar`, whose items are
always plain values. **Give a list that switches its source another key for
each** (`.key(account_id)`), also where the switch is inside the closure and
builds nothing again: then nothing at all is carried from one to the other.
The list cannot see such a switch by itself: rows from a closure that reads
another array now, or a store that was emptied and filled with another
account's, look like rows that were edited.

The menu closes as soon as one of the rows it acts on goes or is disabled,
wherever it was opened: on a row, with the Menu key or below the rows. In doubt
it closes, since that costs a click and a wrong choice may cost more. The rows
are looked at once more when an item was chosen: with one of them gone or
disabled by then, nothing runs.

The builder runs when the user asks for the menu, and again when a rebuild
takes over the open one, at most once in a batch. Let it only build the menu:
where running it changes what the view around it is built from, the menu
closes.

## Kind → native control

| Kind | AppKit (macOS) | GTK 4 (Linux) | Win32 (Windows) | UIKit (iOS) |
|---|---|---|---|---|
| Label | `NSTextField` (label config) | `GtkLabel` | `STATIC` | `UILabel` |
| Button | `NSButton` (momentary push) | `GtkButton` + child `GtkLabel` | `BUTTON` (`BS_PUSHBUTTON`) | `UIButton` (System) |
| TextInput | `NSTextField` (editable) | `GtkEntry` | `EDIT` (`ES_AUTOHSCROLL`, `WS_BORDER`) | `UITextField` (RoundedRect) |
| TextArea | `NSTextView` in `NSScrollView` | `GtkTextView` in `GtkScrolledWindow` | `EDIT` (`ES_MULTILINE`, `WS_VSCROLL`) | `UITextView` |
| Checkbox | `NSButton` (checkbox style) | `GtkCheckButton` | `BUTTON` (`BS_AUTOCHECKBOX`) | composed `UIControl` + `UISwitch` + `UILabel` |
| Switch | `NSSwitch` | `GtkSwitch` | `BUTTON` (`BS_AUTOCHECKBOX`, empty text) | `UISwitch` |
| RadioGroup | radio `NSButton`s in a container `NSView` | grouped `GtkCheckButton`s in a `GtkFixed` | owner-managed `BUTTON` (`BS_RADIOBUTTON`) children | vertical `UIButton`s with SF Symbol glyphs |
| Slider | `NSSlider` (horizontal) | `GtkScale` (horizontal) | `msctls_trackbar32` (`TBS_HORZ`) | `UISlider` |
| NumberInput | `NSTextField` + `NSStepper` composite | `GtkSpinButton` | `EDIT` + `msctls_updown32` buddy | composed `UITextField` + `UIStepper` |
| ProgressBar | `NSProgressIndicator` (bar style) | `GtkProgressBar` | `msctls_progress32` | composed `UIProgressView` + `UIActivityIndicatorView` |
| Select | `NSPopUpButton` | `GtkDropDown` + `GtkStringList` | `COMBOBOX` (`CBS_DROPDOWNLIST`) | pop-up `UIButton` + `UIMenu` |
| Image | layer-backed `NSView` (`contentsGravity`) | `GtkPicture` | `STATIC` (`SS_BITMAP`, WIC-rendered) | `UIImageView` |
| Divider | `NSBox` (separator type) | `GtkSeparator` | `STATIC` (`SS_ETCHEDHORZ`/`SS_ETCHEDVERT`) | hairline `UIView` (separator color) |
| Scroll | `NSScrollView` | `GtkScrolledWindow` | custom class `"AluminiumScroll"` (`WS_VSCROLL`) | `UIScrollView` |
| Shape | `NSView` + `CAShapeLayer` | custom widget drawing a `GskPath` | Direct2D path geometry | empty placeholder (frozen) |
| Table (with `tables`) | view-based `NSTableView` in `NSScrollView`, `NSTableHeaderView` (W6-G) | `GtkColumnView` (`GtkListView` for a list) in `GtkScrolledWindow`, libadwaita `.data-table` / `.rich-list` / `.navigation-sidebar` (W6-I) | drawn in one window (W6-F) | composed |
| Column / Row / Spacer / Dyn host | — | — | — | — |

The last row is the point: virtual containers exist nowhere natively. The
headless backend supports all fourteen kinds.

## Static vs reactive props

Reactivity is per-method, not per-widget:

* **Static or reactive (`impl IntoReactive<T>`):** `.enabled(...)`,
  `.hidden(...)`, `.a11y_label(...)`, `.a11y_help(...)`,
  `.a11y_hidden(...)` and `.tooltip(...)` take a plain value
  (`.enabled(false)`), a closure (`.enabled(move || !busy.get())`) or a
  signal or memo (`.hidden(collapsed)`).
* **Reactive (closure-taking):** `Text::dynamic`, `Button::dynamic`,
  `Image::dynamic`, `Select::dynamic`, `RadioGroup::dynamic`,
  `.dynamic_color(...)`, `.dynamic_font_size(...)`, `.dynamic_bold(...)`,
  `.dynamic_background(...)`, `.text(...)`, `.checked(...)`, `.value(...)`,
  `.selected(...)`, `.indeterminate(...)`, and every `.bind(...)`. The
  closure re-runs when signals it reads change, and the one native widget
  is patched in place — no rebuild.
* **Static (applied once at creation):** `font_size`, `bold`, `color`,
  `wrap`, `align_text`, `placeholder`, `fit`, `range`, `step`, `role`,
  `button_style`, `shortcut`, `control_size`, `line_limit`, `truncation`,
  `selectable`, `test_id`, `a11y_role`, and all layout/style methods.

**Naming.** A setter that accepts either form has one name and takes
`impl IntoReactive<T>`. Where a setter takes only a static value, its
reactive twin is `dynamic_<setter>` (`color` / `dynamic_color`). A builder
with reactive content is constructed with `Builder::dynamic(f)`. The old
`Surface::background_dynamic` is deprecated in favour of
`dynamic_background`.

**Override order: the last call wins.** When several setters set the same
property, the last call in the chain decides, whether each call is static or
reactive. `.enabled(permitted).enabled(false)` is disabled for good;
`.enabled(false).enabled(permitted)` follows the signal; of two reactive
setters only the later one is bound. A reactive setter that is overridden
never runs. This holds for every setter on this page, including
`text`/`bind`, `font_size`/`dynamic_font_size` and
`background`/`dynamic_background`. The one exception is `font_family`:
repeated calls form a fallback list, and the last family the platform
supports is shown.

`bind(signal)` is two-way: the widget shows the signal's value and user
edits write back. It composes with the matching `on_input`/`on_toggle`/
`on_change`/`on_select` handler in either call order — the signal
write-back always runs first, then your handler, in one batch.

For structural change (adding/removing widgets), use `Dyn`/`show`/`list`
— see below and [REACTIVITY.md](REACTIVITY.md).

## Shared chainable methods

All widgets except `Spacer` and `Dyn` have the style methods (`width`,
`height`, `width_percent`, `height_percent`, `min_width`/`min_height`/
`max_width`/`max_height`, `grow`, `flex_grow`, `flex_shrink`, `padding`,
`margin`, `align_self`, `style`). All are static. Details in
[LAYOUT_AND_STYLE.md](LAYOUT_AND_STYLE.md).

**Views that fill their space.** `Scroll`, `List`, `Table`, `WebView`,
`LogView`, `SplitView`, `NavigationSplit` and `CellGrid` take the space left
along their column or row, by one rule, in Rust, TypeScript and React:

1. a grow factor that the app says wins: `.grow()`, and `.flex_grow(0.0)` or
   `grow: 0`, with which the view does not fill;
2. otherwise a size along the column (`height`) or the row (`width`) that the
   app says wins;
3. otherwise the view fills. What the app takes back (a prop or a signal that is
   `undefined` again) is not said.

A list with another `sizing` and a grid with fixed `columns` and `rows` have
their own size. In Rust `List`, `Table`, `SplitView` and `NavigationSplit` have
no size of their own to say: put one in a `Column` that has it. The one exception
is a view that is all of a window's content: it has the window's height, also
where it says a height. Put it in a `Column` to give it another.

`Column`, `Row` and `Surface` additionally have the container methods:
`child`, `children` (any iterator of things that convert into a `View`:
builders, strings or views), `gap`, `align` (cross-axis), `justify`
(main-axis). In Rust, `spacing` is another name for `gap`, on these and on
every component that has either; the last one called wins. `Scroll` does **not** — it takes exactly one content view in
its constructor.

Every builder, virtual containers and `Spacer` included, has
`.hidden(...)`: a hidden view takes no layout space and its native widgets
are hidden, **not destroyed**, so they keep their state and come back as the
same widgets. Use `show(...)` instead when the subtree should really go
away.

Every native widget builder has the accessibility methods `.a11y_label(s)`
(the name assistive technology reads, replacing the visible text),
`.a11y_help(s)` (a longer hint), `.a11y_hidden(b)` (decoration that
assistive technology skips), `.test_id(s)` (a stable identifier for UI
tests), and `.tooltip(s)`. Every interactive control needs a name: buttons
and checkboxes have their text, but sliders, inputs, selects, switches,
radio groups and number inputs need `.a11y_label(...)`
(`HeadlessUi::unlabeled_interactive()` lists the ones that lack one).

The focusable widgets (Button, TextInput, SecureInput, TextArea, Checkbox,
Switch, Slider, Select, RadioGroup, NumberInput, and Surface) have
`.on_focus(|focused| ...)`, `.autofocus()` and `.focus_handle(&handle)`. A
`FocusHandle` lets code elsewhere move focus to the widget:

```rust
let field = FocusHandle::new();
Column::new()
    .child(TextInput::new().a11y_label("Search").focus_handle(&field))
    .child(Button::new("Clear").on_click({
        let field = field.clone();
        move || field.focus()
    }))
```

Tab order is document order. The controls also have
`.control_size(ControlSize::Small | Regular | Large)`.
`Small` is for dense places a pointer is used in: 24 points high on Windows
and GNOME, or as high as its text needs, below their usual minimum target of
32 and 34.

**What a click gives the focus.** A control does as the system's own like it does,
drawn by the kit or not:

| | Takes the focus from a click |
|---|---|
| macOS, iPad | fields and text areas only |
| Windows | every control |
| GNOME | every control but a switch |

Lists, tables and cell grids take it on every platform. Nothing scrolls under the
pointer then, and a click shows no focus ring. On GNOME a `Surface` of the
app's own takes none, also with `.on_click(..)` and `.focusable(true)`: focus it
from its `.on_pointer_events(..)`.

## Virtual containers

### Column

`Column::new()` — a vertical stack. Style + container methods; no props,
no events, no native widget.

```rust
Column::new()
    .padding(16.0)
    .gap(8.0)
    .child(Text::new("Settings").bold())
    .child(Checkbox::new("Dark mode").bind(dark))
```

TypeScript uses variadic factories instead of `.child(...)`:

```ts
Column(
  Text('Settings').bold(),
  Checkbox('Dark mode').bind(dark),
).padding(16).gap(8)
```

### Row

`Row::new()` — a horizontal stack. Same API as `Column`.

```rust
Row::new().gap(8.0)
    .child(Button::new("Cancel"))
    .child(Button::new("OK"))
```

### Spacer

`Spacer::new()` — flexible empty space (`flex_grow = 1.0`), pushing
siblings apart along the parent's main axis. `Spacer::fixed(size)` — fixed
gap; sets both width and height to `size` with `flex_shrink = 0.0` (only
the main axis matters inside a stack).

`Spacer` has **no chainable methods at all** — no style methods, no props,
no events.

```rust
Row::new()
    .child(Text::new("Title"))
    .child(Spacer::new())            // pushes the button to the far edge
    .child(Button::new("Edit"))
```

```ts
Row(Text('Title'), Spacer(), Button('Edit'))
// fixed variant: FixedSpacer(8), not Spacer.fixed(8)
```

### Dyn

`Dyn::new(builder)` — a reactive subtree. The builder re-runs when signals
it reads change; the previous subtree (native widgets, effects, nested
signals) is torn down via its scope and rebuilt. Hosted in a virtual
container: no native widget of its own.

Methods: `container_style(style)` styles the hosting container;
`grow()` sets `flex_grow = 1.0` **and** `align_self = Align::Stretch`
(unlike the shared `grow()` on other builders, which sets only
`flex_grow`). No other style or container methods.

```rust
Dyn::new(move || match use_breakpoint().get() {
    Breakpoint::Compact => phone_layout(),
    _ => desktop_layout(),
})
```

Two free functions are sugar over `Dyn`:

* `show(cond, then)` — builds the subtree when `cond()` is true; renders an
  empty `Column` placeholder when false (the subtree is destroyed, not
  hidden). TS: `Show(cond, view)`.
* `list(items, render)` — one view per item inside a `Column`; `render`
  receives `(index, &item)`. The whole list rebuilds whenever `items()`
  changes — there is no keyed diffing. TS: `List(items, render)`, with the
  arguments to `render` flipped: `(item, index)`.

```rust
list(move || todos.get(), |i, todo: &Todo| {
    Text::new(format!("{}. {}", i + 1, todo.title)).into()
})
```

```ts
List(() => todos.get(), (todo, i) => Text(`${i + 1}. ${todo.title}`))
```

The rebuild-vs-patch rule: signals read in the `Dyn` builder body trigger a
full rebuild; signals read only inside nested dynamic-prop closures (like
`Text::dynamic`) patch that one prop in place. See
[REACTIVITY.md](REACTIVITY.md).

## Text — native Label

```rust
Text::new(text: impl Into<String>)             // static
Text::dynamic(f: impl Fn() -> String + 'static) // reactive, patches in place
```

TS: one overloaded factory — `Text('static')` or `Text(() => dynamic)`.

| Prop | Reactive? | Notes |
|---|---|---|
| `font_size(f32)` | no | default 13.0 on every platform |
| `bold()` | no | no argument |
| `reserve_bold()` | no | measure with bold metrics; render at the live weight |
| `min_lines(n)` | no | reserve at least `n` text line boxes |
| `color(Rgba)` | no | TS `color('#rrggbb')` — 6-digit hex only, no alpha |
| `wrap()` | no | allow multi-line word wrap |
| `padding(p)` | no | space around the text; the label itself keeps its size inside it, and its baseline is still its text's. Earlier versions ignored it, so remove any inset you added to make up for that |
| `align_text(TextAlign)` | no | `Start`/`Center`/`End`; TS `textAlign('start' \| 'center' \| 'end')` |

Events: none.

```rust
Text::dynamic(move || format!("Count: {}", count.get()))
    .font_size(24.0)
    .bold()
    .color(Rgba::rgb(200, 60, 60))
```

Backends: AppKit `NSTextField` via `labelWithString:`; GTK `GtkLabel` with
font/bold/color applied as Pango attributes so theme defaults survive;
Win32 `STATIC` (`SS_NOPREFIX`, text color painted in `WM_CTLCOLORSTATIC`);
iOS `UILabel`.

Quirks:

* Non-wrapping overflow differs: AppKit clips, iOS truncates with an
  ellipsis.
* Win32 has no no-wrap style for center/right alignment
  (`SS_LEFTNOWORDWRAP` exists only for left) — center- or right-aligned
  labels always word-wrap on Windows.
* Unset text color adapts to the platform theme (AppKit/iOS `labelColor`,
  GTK theme default) — set `color(...)` only when you mean it, or dark
  mode suffers.

## Button

```rust
Button::new(label: impl Into<String>)
Button::dynamic(f: impl Fn() -> String + 'static)  // reactive label
```

TS: `Button('label')` or `Button(() => label)`.

| Prop | Reactive? | Notes |
|---|---|---|
| `on_click(f)` | — | handler, `Fn()` |
| `enabled(v)` | either | `bool`, closure or signal |
| `font_size(f32)` | no | |
| `role(ButtonRole)` | no | `Normal`, `Default` (Return activates it), `Cancel` (Escape activates it), `Destructive` |
| `button_style(ButtonStyle)` | no | `Bordered` (default), `Prominent`, `Plain`, `Link` |
| `shortcut(Shortcut)` | no | key equivalent, e.g. `Shortcut::primary('s')` (Cmd-S on macOS, Ctrl-S elsewhere) |

Events: `Clicked` → `on_click`, also sent for Space while the button has
focus, for the button's shortcut and, for `Default`/`Cancel` roles,
Return/Escape. A focused text field takes typing keys first, so a
plain-letter shortcut only fires while nothing that types has focus; Return
in a text input submits it and then activates the default button.

```rust
Button::new("Reset")
    .on_click(move || count.set(0))
    .enabled(move || count.get() != 0)
```

Backends: AppKit `NSButton` (momentary push); GTK `GtkButton` holding an
explicit `GtkLabel` child so font props apply; Win32 `BUTTON`
(`BS_PUSHBUTTON`, drawn to WinUI 3's metrics and colours); iOS `UIButton`
(System type, `TouchUpInside`).

Button labels are centered horizontally and vertically inside their assigned
layout frame, including when flex layout stretches a button beyond its
intrinsic size.

Quirk: on Win32 the BUTTON class treats `&` as a mnemonic prefix, so the
backend doubles it (`&` → `&&`) — labels with ampersands render correctly
everywhere.

## TextInput

```rust
TextInput::new()   // no arguments; single-line
```

| Prop | Reactive? | Notes |
|---|---|---|
| `bind(Signal<String>)` | yes | two-way |
| `text(f)` | yes | one-way `Fn() -> String`; pair with `on_input`. TS: `value(() => string)` |
| `placeholder(str)` | no | |
| `on_input(f)` | — | `Fn(String)`, full new value after every edit. TS: `onInput` |
| `on_submit(f)` | — | Enter pressed. TS: `onSubmit` |
| `enabled(v)` | either | `bool`, closure or signal |
| `font_size(f32)` | no | |

Events: `TextChanged { text }` → `on_input`; `Submitted` → `on_submit`.

```rust
let name = signal(String::new());
TextInput::new()
    .placeholder("Your name")
    .bind(name)
    .on_submit(move || save(name.get()))
```

Controlled-input rule (all backends): a programmatic text update equal to
the widget's current native value is a no-op, so the caret and selection
are never disturbed while you type into a bound input.

Backends: AppKit editable `NSTextField` — action fires on Enter only
(`setSendsActionOnEndEditing(false)`); GTK `GtkEntry`; Win32 `EDIT` with a
comctl32 subclass catching `VK_RETURN` for Enter-submit (if subclassing
fails, Enter-submit is silently unavailable but the control still works);
iOS `UITextField` (`EditingDidEndOnExit` → submit).

Single-line content and placeholder text stay vertically centered when the
field is taller than its intrinsic height. AppKit uses a vertically-centering
`NSTextFieldCell`; `SecureInput` follows the same rule with an
`NSSecureTextFieldCell` subclass. The other native controls center
single-line text by default.

## TextArea

```rust
TextArea::new()   // no arguments; multi-line
```

| Prop | Reactive? | Notes |
|---|---|---|
| `bind(Signal<String>)` | yes | two-way |
| `text(f)` | yes | one-way `Fn() -> String`; pair with `on_input`. TS: `text(() => string)` — not `value` as on TextInput |
| `on_input(f)` | — | `Fn(String)`, full new value after every edit. TS: `onInput` |
| `enabled(v)` | either | `bool`, closure or signal; disables editing only — see quirks |
| `font_size(f32)` | no | |
| `tab_key(v)` | either | `TextTabKey::MovesFocus` (default) or `InsertsTab`; see below. TS: `tabKey('movesFocus' \| 'insertsTab')` |

Events: `TextChanged { text }` → `on_input`. There is **no `Submitted`
event and no `on_submit`** — Enter inserts a newline (with Control or
Command held, only if no shortcut takes it). No `placeholder`
either; that is TextInput-only.

```rust
let notes = signal(String::new());
TextArea::new().bind(notes)
```

**Tab** leaves a text area, as every other field, on every platform. An
editor of code or tables asks for the key:

| | `MovesFocus` (default) | `InsertsTab` |
|---|---|---|
| Tab | Moves the focus on | Types a tab |
| Shift-Tab | Moves the focus back | Changes nothing |
| Ctrl-Tab, Ctrl-Shift-Tab | Leave, unless a shortcut takes them | Leave, before any shortcut |

An input method that is composing has the key first, and a disabled text
area always lets Tab leave. A [LogView](#logview) always does too. A cell
grid has a choice of its own, `TabKey`, and the opposite default: a
terminal's program needs Tab.

Unconstrained, a text area is 240×96. Lines word-wrap to the frame width,
and content scrolls vertically once it outgrows the height — there is
never a horizontal scrollbar.

The controlled-input rule applies exactly as for `TextInput`: a
programmatic text update equal to the widget's current native value is a
no-op, so the caret and selection survive typing into a bound area.

Backends: AppKit `NSTextView` as the document view of a bezel-bordered
`NSScrollView` (plain text, undo enabled); GTK `GtkTextView` in a framed
`GtkScrolledWindow`; Win32 `EDIT` with `ES_MULTILINE`, `ES_AUTOVSCROLL`,
`ES_WANTRETURN`, and a vertical scrollbar, or in the WinUI preview a
`TextBox`; iOS `UITextView`.

Quirks:

* Line breaks are always `\n` in the API. Win32 multi-line `EDIT`s store
  CRLF internally; the backend converts in both directions (including in
  the controlled-input equality guard), so `bind`/`on_input` never see a
  `\r`. The WinUI preview's `TextBox` ends a line with one `\r`; its
  backend converts too.
* `enabled(|| false)` disables *editing*, not the widget: on AppKit the
  text stays selectable and copyable, on GTK it stays scrollable — the
  backends deliberately avoid the platform's fully-insensitive state so
  long content remains readable. On Windows, with either content, the
  whole area is disabled, as its other controls are: its text can be
  neither scrolled nor selected.
* GTK: `GtkTextView` has no Pango attribute API, so `font_size` is applied
  through a per-widget CSS provider (CSS `pt` and Pango points are the
  same unit, so text measurement still agrees).

## Checkbox

```rust
Checkbox::new(label: impl Into<String>)   // built-in label; no dynamic variant
```

| Prop | Reactive? | Notes |
|---|---|---|
| `bind(Signal<bool>)` | yes | two-way |
| `checked(f)` | yes | `Fn() -> bool` |
| `on_toggle(f)` | — | `Fn(bool)`, new state. TS: `onToggle` |
| `enabled(v)` | either | `bool`, closure or signal |
| `font_size(f32)` | no | |

Events: `Toggled { value }` → `on_toggle`. Programmatic check state never
echoes an event.

```rust
let dark = signal(false);
Checkbox::new("Dark mode").bind(dark)
```

Backends: AppKit `NSButton` (checkbox style); GTK `GtkCheckButton`; Win32
`BUTTON` (`BS_AUTOCHECKBOX`, `&` doubled as with Button); iOS has no
native checkbox, so it is composed: a `UIControl` container holding a
`UISwitch` (scaled to fit a 24-pt leading column) plus a `UILabel`. The
whole frame is tappable, and the label text is mirrored into the switch's
`accessibilityLabel` for VoiceOver.

Quirk: GTK 4 exposes no accessor for a check button's internal label, so
the backend finds it by walking children to apply font props; a checkbox
with an empty label silently skips font styling on GTK.

## Switch

```rust
Switch::new()   // no arguments — and no built-in label
```

TS: `Switch()`.

| Prop | Reactive? | Notes |
|---|---|---|
| `bind(Signal<bool>)` | yes | two-way |
| `checked(f)` | yes | `Fn() -> bool` |
| `on_toggle(f)` | — | `Fn(bool)`, new state. TS: `onToggle` |
| `enabled(v)` | either | `bool`, closure or signal |

Events: `Toggled { value }` → `on_toggle`. As with `Checkbox`,
programmatic check state never echoes an event.

A switch is a **bare** toggle: no label, no `font_size`, no text at all.
Where a `Checkbox` carries its own caption, a `Switch` gets one from a
sibling `Text` — the settings-row idiom:

```rust
let advanced = signal(false);
Row::new()
    .gap(8.0)
    .align(Align::Center)
    .child(Text::new("Advanced options"))
    .child(Spacer::new())
    .child(Switch::new().bind(advanced))
```

```ts
const advanced = signal(false);
Row(Text('Advanced options'), Spacer(), Switch().bind(advanced))
  .gap(8).align('center')
```

AppKit measures the switch after applying its control size. The headless
reference uses macOS 26's footprints: 44×20 for Small, 54×24 for Regular
and 64×28 for Large. On macOS 15 a regular switch is 42×25. If the app gives it a different frame, AppKit centers
the switch at its natural size because stretching it distorts the drawing.
A themed switch is as wide as the track its design kit draws, at least 24 tall.

Backends: AppKit `NSSwitch`; GTK `GtkSwitch`; Win32 `BUTTON`
(`BS_AUTOCHECKBOX` with empty text) — a documented fallback, since Win32
has no native switch control, so on Windows a switch renders as an
unlabeled checkbox; iOS `UISwitch`.

## Slider

```rust
Slider::new(min: f64, max: f64)   // horizontal, continuous; note f64
```

| Prop | Reactive? | Notes |
|---|---|---|
| `bind(Signal<f64>)` | yes | two-way |
| `value(f)` | yes | `Fn() -> f64`. TS: `value(() => number)` |
| `step(f64)` | no | the user can choose only `min`, every `step` from it, and `max`. Default `0.0`: every value. No TS builder yet |
| `on_change(f)` | — | `Fn(f64)`, fires continuously during drag; with a step, once for each step. TS: `onChange` |
| `enabled(v)` | either | `bool`, closure or signal |

With a `step`, a drag goes to the nearest step, and an arrow key or an
assistive app's increment to the next, on a native and on a themed slider
alike; no tick marks are drawn. A value the app sets is shown as it is. Where
the backend has no stepped slider (`Capabilities::slider_step`) the values
are the same, but the thumb may rest between two steps.

A themed slider tells assistive technology its value, limits and step (without
a `step`, a hundredth of the range). What is set from there comes as by a key:
`on_change` is called once, and not at all if the value stays. A value one step
away goes to the next one there is, any other to the nearest. While the user
holds the thumb the value is set too, and the drag goes on from the pointer.

No `font_size` — a slider renders no text. Values are `f64`, unlike the
`f32` used for all layout lengths.

Events: `ValueChanged { value }` → `on_change`, continuous on every
platform.

```rust
let volume = signal(0.5);
Slider::new(0.0, 1.0).bind(volume)
```

```ts
const volume = signal(0.5);
Slider(0, 1).bind(volume)
```

Backends: AppKit `NSSlider` (continuous); GTK `GtkScale` with the value
readout hidden and keyboard increments scaled to the range (arrows =
span/100, Page = span/10); Win32 `msctls_trackbar32`; iOS `UISlider`.

Quirks: Win32 maps values onto a fixed 0..=1000 tick range, quantizing to
1000 steps; iOS values round-trip through `c_float`, so f32 precision.

## NumberInput

```rust
NumberInput::new(min: f64, max: f64)   // a spin box; arrows step by 1.0
```

TS: `NumberInput(min, max)`.

| Prop | Reactive? | Notes |
|---|---|---|
| `step(f64)` | no | arrow-click increment; the default is `1.0`. Fractional steps work everywhere |
| `bind(Signal<f64>)` | yes | two-way |
| `value(f)` | yes | `Fn() -> f64`. TS: `value(() => number)` |
| `on_change(f)` | — | `Fn(f64)`, the committed value, already clamped. TS: `onChange` |
| `enabled(v)` | either | `bool`, closure or signal |
| `font_size(f32)` | no | |

Events: `ValueChanged { value }` → `on_change`, for **committed** changes
only:

* An arrow click steps the value by `step`, clamped to the range, and
  emits.
* A typed edit commits on **Enter or focus loss**: text that parses is
  clamped to the range and emitted; text that doesn't parse reverts the
  display to the last committed value and emits nothing.

Programmatic changes never emit — an applied value is silently clamped to
the range, and narrowing the range silently re-clamps the current value.
The display always shows plain decimals without trailing zeros (`5`,
`2.5`).

```rust
let qty = signal(1.0f64);
NumberInput::new(0.0, 10.0).step(0.5).bind(qty)
```

```ts
const qty = signal(1);
NumberInput(0, 10).step(0.5).bind(qty)
```

Unconstrained, a number input is 200×24 — `TextInput`'s 180 plus 20 for
the arrow controls, at the natural single-line field height (a larger
`font_size` grows the height with it).

Backends: AppKit an `NSTextField` + `NSStepper` composite in a container
view, kept in sync both ways; GTK `GtkSpinButton`; Win32 `EDIT` with an
`msctls_updown32` buddy (`UDS_ALIGNRIGHT`, `UDS_ARROWKEYS`); iOS a
`UITextField` + `UIStepper` composite.

Quirks:

* GTK shows 0 decimal digits when the step is integral and 2 otherwise
  (`GtkSpinButton` needs a fixed digit count); the other platforms format
  minimally per the display rule above.
* Win32 deliberately avoids `UDS_SETBUDDYINT` (integer-only) — the backend
  handles `UDN_DELTAPOS` and formats the EDIT text itself, so fractional
  steps work.

## DatePicker, TimePicker, DateTimePicker

```rust
DatePicker::new(due)                                  // Signal<Date>
DatePicker::optional(reminder).empty_label("No date") // Signal<Option<Date>>
TimePicker::new(at)                                   // Signal<Time>
DateTimePicker::new(starts)                           // Signal<DateTime>

Field::new("Due", move || DatePicker::new(due))
```

Three pickers for plain dates (`Date`, `Time`, `DateTime`: a wall clock's,
with no time zone): a field of parts to type or step, and a month to choose
a day from. macOS and Linux have controls of their own, used where they can
do what is asked ("The platform's own control" below); the rest is drawn, in
the theme's colours.

`Date::new(2026, 12, 15)` and `Time::new(9, 30, 0)` return a `Result`: a
day that does not exist is an error. All three types compare, print and
parse as ISO 8601 (`"2026-12-15T09:30".parse::<DateTime>()`), and `Date`
has `add_days`, `add_months` (31 January and a month is 28 February) and
`weekday`. To use a date library, convert with the three integers.

| Behaviour | Default | Override |
|---|---|---|
| Style | A field that opens a calendar; a time is a field only | `.style(DatePickerStyle::Calendar)`: the month in the page, above a time's field |
| Seconds | Not shown; the value's are kept | `.seconds(true)` |
| Range | Any day from year 1 to 9999 | `.range(a..=b)`, `.from(a)`, `.until(b)`, each a value, closure or signal |
| A typed or stepped value outside the range | Put back within it when the focus leaves the field, or on Return | None. A value the **app** sets outside the range is shown as it is: the picker never changes the app's data |
| Days that cannot be chosen | None | `.disabled_days(DisabledDays::Weekdays(..))` or `Dates(..)`; reactive |
| Order, separators, names, first day of the week, 12 or 24 hours | The user's region settings, followed while the app runs | `.locale(CalendarLocale)`, `.first_weekday(..)` |
| When the signal changes | On every valid change | `.commit(DateCommit::OnEnd)`: when the focus leaves the field, or the calendar closes |
| Choosing a day in the pop-up calendar | Closes it; with a time to set too, it stays open | `.closes_on_choice(bool)` |
| Empty value | Not allowed | `DatePicker::optional`: a button while it is empty, which sets today; then a field with a button that clears it |
| Week numbers | Hidden | `.week_numbers(true)`: ISO 8601's |
| Today | Outlined | None |

`.on_change(f)` runs after the user changed the value. Setting the signal
from the app shows the new value at once, also in an open calendar, and
runs no `on_change`. `.enabled(..)`, `.control_size(..)`, `.focus_handle(..)`,
`.autofocus()`, `.a11y_label(..)`, `.width(..)` and `.grow()` are as for
other controls. A disabled picker takes no input and closes its calendar.

A `Dyn` that rebuilds around a picker and keeps the part with the keyboard
focus keeps what the user is doing there: the digits typed so far, a value
not written yet, and the day the calendar's keyboard focus is on, with its
month. It goes on only in a picker of the same signal. Where the value, the
limits, or the parts shown or their order changed in that rebuild, the app's
value stands. A day that new limits rule out gives way to the chosen one.
A picker of one signal that can show another record needs a key for each
(`.key(record_id)`): the same signal says that it is the same, and a value the
two records share does not even drop what was half typed.

An open calendar stays open through such a rebuild, with its month, its
focus and its place, for the picker of the same signal that takes over the
widget ([What keeps its widget](REACTIVITY.md#what-keeps-its-widget)). It
closes, without a choice, where there is none: the picker is gone, is of
another signal, is disabled or hidden, or has no pop-up calendar any more. In
TypeScript a picker is of the same value while its component keeps its
widget. To have it close, give the picker another `key`.

**Keys.**

| Where | Key | Effect |
|---|---|---|
| Field | digits | fill the part, and go on to the next when no further digit fits |
| | Up, Down | step the part, wrapping within it |
| | Left, Right, Tab | move between parts; Tab leaves after the last |
| | Backspace, Delete | empty the part; leaving it empty puts its old value back |
| | A, P | morning or afternoon, on a 12-hour clock |
| | Alt-Down, F4 on Windows, Space on the button | open the calendar |
| Calendar | arrows | a day, or a week |
| | Page Up, Page Down; with Shift | a month; a year |
| | Home, End | the first and last day of the week |
| | Return, Space | choose the day |
| | Escape | close without changing the value |

Return in the field is not the picker's: it puts a typed value in place and
goes on to the window's default button. The calendar is one Tab stop, then
its two arrows. Digits of the locale's own script are taken as well as 0
to 9; the field shows 0 to 9.

**Accessibility.** The field is a group named by its label (a `Field`'s,
or `.a11y_label`) and described by the whole value in words. Each part is a
spin button named "Day", "Month" and so on, in the user's language where the
backend knows the words. Each day in the calendar is a button named by its
full date, which says when it is chosen, today's or unavailable, and a
change of month is announced.

**Test ids.** The parts get theirs from `.test_id("due")`: `due.day`,
`due.month`, `due.year`, `due.hour`, `due.minute`, `due.second`,
`due.period`, `due.open`, `due.clear`, `due.empty`, `due.calendar`,
`due.previous`, `due.next`, and a day by its date, `due.2026-12-15`.

**The platform's own control.** Aluminium uses `NSDatePicker` on macOS, for
the field and for the calendar in the page, and `GtkCalendar` on Linux for
the calendar in the page. Everything else is drawn in the platform's
manner: every picker on Windows, fields on Linux, and any picker in a kit
theme that does not ask for `ControlStyle::Native` itself. It is drawn as
well where the control cannot do what is asked:

| Option | macOS | Linux, calendar in the page |
|---|---|---|
| `.range`, `.from`, `.until` | native | drawn |
| `.disabled_days`, `.first_weekday`, `.locale`, `.week_numbers(true)` | drawn | drawn |
| `.closes_on_choice(..)` | a field is drawn, a calendar in the page native | native |
| `.commit(DateCommit::OnEnd)` | a field is drawn, a calendar in the page native | native |
| A date and a time with seconds | drawn | |
| `.control_style(ControlStyle::Themed)` | drawn | drawn |

That is decided once, as the picker mounts, and events are the same either
way. A native field looks like the system's: it does not show a form
field's error on itself (the message below it shows), and its calendar
opens as the field is clicked and closes on Escape, Return or a click
elsewhere. Its parts are AppKit's, so the test ids below, but the picker's
own, are the drawn one's. A date the platform's control does not have is
shown as the nearest it has, and your value stays as it is until the user
chooses another: macOS has dates from 15 October 1582, GTK's calendar the
years 1 to 9999. Use `ControlStyle::Themed` for older dates.

**From TypeScript.** `ui.DatePicker`, `ui.TimePicker` and
`ui.DateTimePicker` take and report ISO 8601 text, as their composite kinds
do; see [TYPESCRIPT.md](TYPESCRIPT.md#pickers-pointers-and-shapes).

**Changes on a live app.** AppKit reports a change of region at once, and
so does Windows. Linux has no signal for one: the locale is `LC_TIME`'s,
read when the app starts and again whenever the desktop reports another
setting (dark mode, text size, motion).

## ColorPicker

```rust
ColorPicker::new(accent)                                   // Signal<Rgba>
ColorPicker::new(accent).alpha(true).palette(BRAND.to_vec())
ColorPicker::new(accent).style(ColorPickerStyle::Inline)
ColorPicker::new(tag).style(ColorPickerStyle::Swatches)
    .palette_named([(RED, "Urgent"), (GREEN, "Done")])

Field::new("Accent", move || ColorPicker::new(accent))
```

A colour, chosen from a panel: a square for the saturation and the
brightness, a slider for the hue and, when asked for, one for the opacity,
then the colour itself, its hex code and a palette.

A well is the platform's own on macOS (`NSColorWell`, with the system's
colour panel) and on Linux (`GtkColorDialogButton`, with GTK's dialog). It
is drawn, with the panel above, on Windows, in a kit theme, with
`.control_style(ControlStyle::Themed)`, and where `.hex_field(..)` or
`.escape(..)` is set, which the platforms' panels have nothing for.
`Inline` and `Swatches` are always drawn, and so is a well's palette, beside
a native one. That is decided once, as the picker mounts. What follows about
the panel is about the drawn one; the platforms' differ in this:

* macOS has one colour panel for the app, which stays open and belongs to
  the well clicked last. Clicking another commits the first one's colour.
  Disabling, hiding or removing the well closes it.
* Linux reports a colour on Select, so `ColorUpdate::Live` is as
  `OnCommit`, and Cancel or Escape keeps the old one.

| Behaviour | Default | Override |
|---|---|---|
| Style | `Automatic`: a well that opens the panel | `.style(ColorPickerStyle::Well)`; `Inline`: the panel in the page; `Swatches`: the palette alone |
| Alpha | Not offered: a colour the user chooses is opaque. One the app sets is shown as it is | `.alpha(true)`, a value, closure or signal |
| When the signal changes | `ColorUpdate::Live`: while the user drags | `.update(ColorUpdate::OnCommit)`: on release, when the focus leaves what the arrow keys changed, or when the panel closes |
| Escape in the panel | `FlyoutEscape::Revert`: closes it and restores the colour from before it opened | `.escape(FlyoutEscape::Keep)`: closes it and keeps the new one |
| A click outside the panel, or Return in it | Closes it and keeps the colour | None: Escape is the cancel |
| Swatches | None under the panel; `Swatches` alone has twelve hues, black, white and two greys | `.palette(..)`, `.palette_named(..)`; `.palette` takes a closure or signal too |
| Hex field | Shown | `.hex_field(false)` |
| Names | English | `.strings(ColorStrings { .. })`: the parts' names and the 24 colour names |
| Colour space | sRGB, 8 bits a channel, as `Rgba` is | None |

`.on_change(f)` runs after the user changed the colour. A colour the app
sets shows at once, also in an open panel, where it becomes what Escape
restores; it runs no `on_change`. An app may correct a colour in
`on_change`: the corrected one is shown. `.enabled(..)`, `.hidden(..)`,
`.control_size(..)`, `.focus_handle(..)`, `.autofocus()`, `.a11y_label(..)`,
`.width(..)` and `.grow()` are as for other controls. The app's focus
handle goes to the well, to the part of the square the arrow keys left it
on, or to the swatch that is the Tab stop.

A drag cut short (the window loses the keyboard, the system takes the
pointer) keeps the colour it got to, and counts as let go. Disabling or
hiding the picker closes its panel; with `OnCommit`, a colour not let go of
yet is dropped.

A `Dyn` that rebuilds around the picker and keeps the part with the
keyboard focus, or the one dragged, keeps what the user is changing: a
colour not committed yet and a hex code half typed. It goes on only in a
picker of the same signal. Where the app's colour or `.alpha(..)` changed in
that rebuild, the app's colour stands.

An open panel stays open through such a rebuild, in the middle of a drag too,
for the picker of the same signal that takes over the widget; Escape still
goes back to the colour from before it opened. It closes where there is none,
as an open calendar does, and needs a key for each record as that does. So with
`ColorUpdate::Live` the `Dyn` around the picker may read its colour. Each change
then builds all that is in it, so where that is much, keep the picker outside.

**Answering a colour.** `on_change` may set the signal to another colour, or
to the one it had. The picker shows the answer and does not report it back.
An answer keeps its alpha, also where none is offered. On Linux the system's
dialog may be open as your app changes the colour: it follows until the user
picks one in it. From then on their choice stays until the dialog closes.

Dragging to black or grey and back returns to the same hue: the picker
remembers what `Rgba` cannot say.

**Keys.**

| Where | Key | Effect |
|---|---|---|
| Well | Space; Return on Windows and Linux | open the panel |
| Square | arrows; with Shift | 1% of saturation or brightness; 10% |
| Slider | arrows | 1 degree, or 1% |
| | Page Up, Page Down | 10 |
| | Home, End | the ends |
| Hex field | Return, or leaving it | apply `RGB`, `RRGGBB` or, with alpha, `RRGGBBAA`, with or without `#`; anything else puts the old text back. A code without an alpha is of an opaque colour, also where the colour it replaces was not |
| Palette | arrows, Home, End | move between the swatches |
| | Return, Space | choose; Return on the swatch chosen already closes the panel of a well |
| Panel of a well | Escape | close, taking the change back |
| | Return, where nothing above takes it | close, keeping the colour |

**Accessibility.** The well has the colour well role (a button on Windows
and Linux, which have none), named by its label, with the colour in words
as its value: "dark blue, #1A2B6C". The square is two sliders, Saturation
and Brightness, one Tab stop; each slider can be read and set by assistive
technology. Swatches are radio buttons named by the app or by their colour.

**Size.** 240 points wide at a 13-point body font, wider with larger text,
and no wider than its place. A well's panel opens below it, above it or
beside it, where there is room, and never runs past the window: one that is
higher than the room there is scrolls, to each part the keyboard focus goes
to, and not under a pointer that is dragging. (A date picker's calendar
does the same.)

**Without `shape_gradients`** the square is 12 by 8 flat colours, and the
sliders have the theme's own rail. It works the same. A step of a drag
costs more there: moving the hue repaints every sample that has one, up to
96 `SetProp`s (12 by 8) and no layout but the knob's, where the budget is 6
with gradients. A step on the square or the opacity keeps to 6.

**Test ids.** The parts get theirs from `.test_id("accent")`:
`accent.panel`, `accent.square`, `accent.saturation`, `accent.brightness`,
`accent.hue`, `accent.opacity`, `accent.preview`, `accent.hex`,
`accent.swatches`, and a swatch by its place, `accent.swatch.0`.

**Theming.** The well is a `text_field`, the knobs are the `slider_thumb`
and the swatches have a style of their own, `swatch`: its `rest` border is
the edge of the colour, its `selected` and `focused` borders are the rings
around it. The edge is the theme's hairline, `Separator`, which is not held
to 3:1: a colour like the window's is told from it by its place and its
ring. The rings are held to 3:1. Where the user or the theme asks for more
contrast the edge is `StrongBorder` instead, at 3:1 or more; so are those of
the square, the sliders and the preview.

The focused square has a ring around it, on the panel: AppKit's own on
macOS, and that of a focused swatch elsewhere. A knob's outline is always in
the text's colour, and thicker while its part has the focus: an outline in
the accent would be lost on a colour like it.

**From TypeScript.** `ui.ColorPicker` takes a hex code and reports one,
and whether the change is final; its composite kind, `ColorPicker`, reports
that as `ColorChanged`.
Its props but `pickerStyle` and `controlStyle` change the picker there is:
an open panel, a drag and the focus stay. Its accessible name is the widget
prop `AccessibilityLabel`, which can come and go in the same way.

## ProgressBar

```rust
ProgressBar::new()   // determinate; range 0..=1
```

TS: `ProgressBar()`.

| Prop | Reactive? | Notes |
|---|---|---|
| `range(min, max)` | no | static `f64` pair; the default is `0..=1` |
| `value(f)` | yes | `Fn() -> f64`, in the bar's range. TS: `value(() => number)` |
| `indeterminate(f)` | yes | `Fn() -> bool`; while true, the platform's marquee/pulse animation shows and the value is ignored |

Events: none. No `bind`, no `enabled`, no `font_size` — a progress bar is
output only. Unconstrained, it is 180×12.

When `indeterminate` flips back to `false`, the most recent `value`
reappears on every platform — no need to re-set it.

```rust
let progress = signal(0.4);
let busy = signal(false);
ProgressBar::new()
    .value(move || progress.get())
    .indeterminate(move || busy.get())
```

Backends: AppKit `NSProgressIndicator` (bar style); GTK `GtkProgressBar`;
Win32 `msctls_progress32`; iOS `UIProgressView` composed with a centered
`UIActivityIndicatorView` overlay.

Quirks:

* GTK has no self-running marquee: the backend pulses the bar from a
  100 ms timer while indeterminate, then restores the last determinate
  fraction on the way out (GTK forgets it while pulsing).
* Win32 maps the `f64` range onto a fixed 0..=10 000 integer tick range,
  and indeterminate toggles the `PBS_MARQUEE` style plus `PBM_SETMARQUEE`.
* iOS `UIProgressView` has no indeterminate mode at all, so indeterminate
  is a spinner: the track empties and a `UIActivityIndicatorView` centered
  on the bar animates until the value comes back.
* A degenerate range (`max <= min`) shows an empty bar rather than
  dividing by zero.

## Select

```rust
Select::new(items: impl IntoIterator<Item = impl Into<String>>)
Select::dynamic(f: impl Fn() -> Vec<String> + 'static)   // reactive list
```

TS: one overloaded factory — `Select(['A', 'B'])` or `Select(() => items)`.

| Prop | Reactive? | Notes |
|---|---|---|
| `bind(Signal<usize>)` | yes | two-way selected index |
| `selected(f)` | yes | one-way `Fn() -> usize`; pair with `on_select`. TS: `selected(() => number)` |
| `on_select(f)` | — | `Fn(usize)`, the picked index. TS: `onSelect` |
| `enabled(v)` | either | `bool`, closure or signal |

No `font_size` — the drop-down renders in the platform theme font.
Unconstrained, a select is text-measured: its width is the widest item
title plus a 32-pt chrome inset (bezel, chevron, and cell margins), and
its height is one line plus 8 pt of bezel — 24 pt at the default font. A
long option list therefore never truncates to an arbitrary default width.

Events: `SelectionChanged { index }` → `on_select`, emitted **only for
real user picks**. Programmatic changes — `selected` closures re-running,
`bind` echoes, and every clamp below — never emit it.

A select always has a selection: index 0 unless `selected`/`bind` says
otherwise. Two silent clamping rules keep it valid:

* Applying a new item list keeps the current selection while its index is
  still in range, otherwise clamps to the last item (the first, if the
  new list is empty).
* Applying an out-of-range selected index clamps to the item count.

```rust
let fruit = signal(0usize);
Select::new(["Apple", "Banana", "Cherry"]).bind(fruit)
```

```ts
const fruit = signal(0);
Select(['Apple', 'Banana', 'Cherry']).bind(fruit)
```

Backends: AppKit `NSPopUpButton`; GTK `GtkDropDown` over a `GtkStringList`
spliced in place; Win32 `COMBOBOX` (`CBS_DROPDOWNLIST` — list picks only,
no free text); iOS a pop-up `UIButton` (`showsMenuAsPrimaryAction` +
`changesSelectionAsPrimaryAction`) whose `UIMenu` of `UIAction`s is
rebuilt on every `Items`/`Selected` application.

Quirks:

* Duplicate option titles work everywhere: the AppKit backend appends
  plain `NSMenuItem`s instead of using `addItemWithTitle:`, which
  silently removes an existing item with an equal title and would corrupt
  the indices.
* Win32 sizes the combobox window 200 pt taller than its layout frame —
  the surplus is where the drop-down list opens; the closed control keeps
  its own font-derived height.
* An empty item list shows no selection (AppKit `-1`, GTK
  `INVALID_LIST_POSITION`); the first item is selected as soon as items
  arrive.

## RadioGroup

```rust
RadioGroup::new(items: impl IntoIterator<Item = impl Into<String>>)
RadioGroup::dynamic(f: impl Fn() -> Vec<String> + 'static)   // reactive list
```

TS: one overloaded factory — `RadioGroup(['A', 'B'])` or
`RadioGroup(() => items)`.

| Prop | Reactive? | Notes |
|---|---|---|
| `bind(Signal<usize>)` | yes | two-way selected index |
| `selected(f)` | yes | one-way `Fn() -> usize`; pair with `on_select`. TS: `selected(() => number)` |
| `on_select(f)` | — | `Fn(usize)`, the picked index. TS: `onSelect` |
| `enabled(v)` | either | `bool`, closure or signal; enables/disables the whole group |
| `font_size(f32)` | no | |

A vertical stack of mutually exclusive radio buttons that is **one logical
widget** — one id, one prop set, one event stream — however many native
controls a backend composes it from. It is a `Select` with every option
visible: the semantics are identical, including the events and both silent
clamping rules (see [Select](#select)) — `SelectionChanged { index }` →
`on_select` fires only for real user picks, a group always has a selection
(index 0 initially), a new item list keeps an in-range selection and clamps
an out-of-range one, and an out-of-range selected index clamps to the item
count.

```rust
let size = signal(0usize);
RadioGroup::new(["Small", "Medium", "Large"]).bind(size)
```

```ts
const size = signal(0);
RadioGroup(['Small', 'Medium', 'Large']).bind(size)
```

Like `Select`, a radio group is text-measured: its intrinsic width is the
widest item plus a 22-pt glyph inset, and its height stacks one row per
item — a row is exactly one item line tall (the radio glyph rides within
the line box), rows 8 pt apart. Items never wrap. `font_size` works, since
the group renders its own item labels (a difference from `Select`).

Backends: AppKit radio-style `NSButton`s inside a dedicated plain
container `NSView` sized to the frame — the backend manages the exclusive
selection explicitly rather than relying on AppKit's same-superview
auto-grouping (the shared content view hosts unrelated widgets); GTK
`GtkCheckButton` rows joined with `set_group` (which is what makes them
radios in GTK 4) inside a `GtkFixed`; Win32 owner-managed `BS_RADIOBUTTON`
child HWNDs — not `BS_AUTORADIOBUTTON`, whose `WS_GROUP` tab-order
grouping is unreliable with interleaved siblings — with the backend
setting `BM_SETCHECK` states itself; iOS vertical `UIButton`s with SF
Symbol `circle` / `inset.filled.circle` glyphs and managed selection.

## Image

```rust
Image::new(source: impl Into<String>)              // static path
Image::dynamic(f: impl Fn() -> String + 'static)   // reactive path
Image::symbol(name: impl Into<String>)             // static SF Symbol
```

TS: one overloaded factory — `Image('logo.png')` or `Image(() => path)`.

| Prop | Reactive? | Notes |
|---|---|---|
| `fit(ImageFit)` | no | `Contain` (default) / `Cover` / `Stretch`; TS `fit('contain' \| 'cover' \| 'stretch')` |
| `tint(Rgba)` | no | SF Symbols only; currently applied by AppKit only (a no-op on GTK, Win32, and UIKit); defaults to the adaptive secondary-label color on AppKit |

Events: none. No `enabled`, no `font_size`.

The source is a file path — absolute, or relative to the process working
directory. A path that fails to load renders as **empty** (a line on
stderr at most, never a panic), so a missing asset cannot take the app
down.

`Image::symbol("key.fill")` requests an SF Symbol on macOS (and a native
system image on UIKit). macOS applies `.tint(color)` as a hierarchical symbol
color; without an explicit tint it uses the adaptive secondary-label color.
Unsupported backends render an empty image while preserving its layout frame.

Fit modes: `Contain` scales aspect-preserving so the whole image fits
(letterboxed); `Cover` scales aspect-preserving so the frame is covered,
with the overshoot **clipped to the frame** on every platform; `Stretch`
fills both axes independently (distorts).

Images have **no intrinsic size** — nothing measures them — so an
unstyled `Image` is exactly the 100×100 default. Give it an explicit
`width`/`height`:

```rust
Image::new("assets/photo.png")
    .fit(ImageFit::Cover)
    .width(120.0)
    .height(80.0)
```

```ts
Image('assets/photo.png').fit('cover').width(120).height(80)
```

Backends: AppKit a plain layer-backed `NSView` — the backing layer's
`contentsGravity` implements all three fits (`NSImageView` has no
aspect-fill), with `masksToBounds` always on; GTK `GtkPicture` with the
content-fit API (the reason the crate requires GTK ≥ 4.8) and
`Overflow::Hidden`; Win32 `STATIC` (`SS_BITMAP`) showing a WIC-decoded
bitmap; iOS `UIImageView` (`ScaleAspectFit`/`ScaleAspectFill`/
`ScaleToFill`, `clipsToBounds`).

Quirks:

* Win32 pre-renders the image on the CPU at the frame's size in device
  pixels and re-renders when that pixel size changes (resize, DPI
  change). Because `SS_BITMAP` blits without alpha blending, letterbox
  bars and source transparency are pre-composited over the standard
  button-face background color.
* On macOS the layer holds the `NSImage` itself and AppKit picks the best
  representation for the backing store's scale — Retina assets stay sharp
  without any code.

## Divider

```rust
Divider::new()   // a thin separator line
```

TS: `Divider()`.

No props, no events, no arguments — just the shared style methods
(`margin` is the useful one).

Layout special-cases a divider on its parent stack's axis: 1 pt thick
along the parent's main axis and stretched across the cross axis. In a
`Column` it is full-width and 1 pt tall; in a `Row`, 1 pt wide and
full-height. An explicit `width`/`height`/`align_self` overrides the
special case.

```rust
Column::new()
    .gap(10.0)
    .child(general_section())
    .child(Divider::new())
    .child(advanced_section())
```

```ts
Column(generalSection(), Divider(), advancedSection()).gap(10)
```

Backends infer orientation from the frame (width ≥ height is horizontal)
and update it if a resize flips the comparison: AppKit `NSBox` with the
separator box type; GTK `GtkSeparator` (`set_orientation`); Win32 `STATIC`
with `SS_ETCHEDHORZ`/`SS_ETCHEDVERT`; iOS a hairline `UIView` in the
platform separator color.

## Scroll

```rust
Scroll::new(content: impl Into<View>)   // exactly one content view
```

Vertical scrolling only. Wrap multiple children in a `Column` first.
Fills the space left in its column or row out of the box, unless the app says
a size or a grow factor
([Views that fill their space](#shared-chainable-methods)), with
`align_self = Align::Stretch`. Style methods only — no
`child`/`children`/`gap`/`align`/`justify`, no props, no events.

```rust
Scroll::new(
    Column::new().gap(4.0).padding(8.0)
        .children(items.iter().map(row_view)),
)
```

```ts
Scroll(Column(...items.map(rowView)).gap(4).padding(8))
```

Backends: AppKit `NSScrollView` (borderless, auto-hiding vertical
scroller, flipped document view); GTK `GtkScrolledWindow` (horizontal
policy `Never`); Win32 a custom `"AluminiumScroll"` window class with
`WS_VSCROLL`, wheel events routed by cursor hit-testing (innermost scroll
wins); iOS `UIScrollView`.

Quirk: classic Win32 scrollbars consume client width; the core pre-reserves
that inset during layout, so content width is consistent with the
overlay-scroller platforms (which reserve zero).

## Prop applicability

The protocol's source of truth for which props each kind accepts; backends
ignore anything else:

| Kind | Props |
|---|---|
| Label | `Text`, `FontSize`, `Bold`, `TextColor`, `Align`, `Wrap`, `LineLimit`, `Truncation`, `Selectable` |
| Button | `Text`, `FontSize`, `Enabled`, `ButtonRole`, `ButtonStyle`, `KeyEquivalent`, `ControlSize` |
| TextInput | `Text`, `Placeholder`, `FontSize`, `Enabled` |
| TextArea | `Text`, `FontSize`, `Enabled` |
| Checkbox | `Text`, `Checked`, `FontSize`, `Enabled` |
| Switch | `Checked`, `Enabled` |
| RadioGroup | `Items`, `Selected`, `Enabled`, `FontSize` |
| Slider | `Value`, `Range`, `Enabled` |
| NumberInput | `Value`, `Range`, `Step`, `Enabled`, `FontSize` |
| ProgressBar | `Value`, `Range`, `Indeterminate` |
| Select | `Items`, `Selected`, `Enabled` |
| Image | `Source` or `Symbol`, optional `ImageTint`, `Fit`, `AccessibilityRole` |
| Divider | none |
| Scroll | none |
| Surface | `Background`, `BorderColor`, `BorderWidth`, `CornerRadius`, `Material`, `Clickable`, `Hoverable`, `Focusable`, `AccessibilityRole` |
| SecureInput | as TextInput, plus `FontFamily` |

Every kind also takes `Hidden`, `Tooltip`, `AccessibilityLabel`,
`AccessibilityHelp`, `AccessibilityHidden` and `AccessibilityIdentifier`,
and the controls (TextInput, SecureInput, Checkbox, Slider, Select, Switch,
RadioGroup, NumberInput, as well as Button) take `ControlSize`.

`Bold`/`TextColor`/`Wrap`/`Align`/`LineLimit`/`Truncation`/`Selectable` are
Label-only, matching the builder API (`Text` is the only builder exposing
them).

## iOS-specific notes

The UIKit backend runs in the iPad simulator (`examples/ipad-rs`) but has not
been tried on a device; `crates/aluminium-mobile/README.md` lists what it
lacks. Beyond the per-widget notes above:

* Requested window size and min-size are ignored — windows fill their scene
  with safe-area-pinned content; the real size arrives via resize events.
* The on-screen keyboard shortens the window's content, which also arrives as
  a resize event.
* Setting a window title only sets the `UIViewController` title; closing a
  window hides it; app quit is a deliberate no-op (iOS apps must not
  self-terminate).
* The default 13-pt font is applied explicitly (overriding UIKit's 17-pt
  label default) so rendering matches the core's text measurement.
# Visual and security widgets

`Surface::new()` is a renderable column container with full layout style. It
supports alpha-preserving backgrounds, borders, corner radii, optional Glass,
Sidebar, or Popover material, clicks, and hover reporting. Its children are
native descendants clipped to the surface. Put a `Row` inside for horizontal
flow.

`SecureInput::new()` mirrors TextInput's `bind`, `text`, `placeholder`,
`enabled`, `on_input`, and `on_submit` API with a native password field and the
same caret-safe controlled-input rule.

Text supports `FontFamily::System`, `FontFamily::Mono`,
`FontFamily::MonoDigits` (the system UI face with tabular figures; currently
an explicit System fallback outside macOS), and `FontFamily::named(..)`, a
family the app bundles ([FONTS.md](FONTS.md)). `figures(Figures::Tabular)`
gives every digit one advance. It also supports dynamic color,
font-size, and bold setters that patch in place without rebuilding focus.
Use `reserve_bold()` with `dynamic_bold(...)` when weight changes must not
change intrinsic width, and `min_lines(n)` to keep a dynamic text slot at least
`n` line boxes tall. `line_limit(n)` caps a wrapping label at `n` lines (the
layout measures no more), `truncation(Truncation::End | Middle)` cuts text
that does not fit with an ellipsis and lets the label shrink in a row, and
`selectable(true)` lets the user select and copy the text.

A `Surface` can stand in for a control: `.a11y_role(AccessibilityRole::...)`
gives it the role assistive technology reports (a clickable surface with no
role is a button), `.focusable(true)` puts it in the Tab order, and
`.on_key_down(|key, modifiers| ...)` receives keys while it has focus. A
surface with `on_click` (assistive technology announces it as a button) or
`on_key_down` is focusable by default; opt out with `.focusable(false)`,
which wins wherever it appears in the chain. Its focus ring is the platform's;
`.focus_ring(FocusRingVisibility::Hidden)` takes it away, and then show in
another way where the focus is, or people who use the keyboard cannot tell.
`Shown` gives it one also where the platform would have none. Either way a ring
shows after the keyboard was used, not after a press of the pointer (but on
macOS a surface that says nothing has AppKit's, which shows for as long as the
surface has the focus). A list on macOS has one while none of its rows is
selected: a selected row shows the focus itself. `List` and `Sidebar` have the
same method (not a list of `BuildRows::Visible`, which is the
platform's own table); in TypeScript it is `focusRing`. It does nothing on iPad.
`.a11y_range(..)` on a slider or
spin button gives its value, limits, step and spoken text, and is called with
the value an assistive client sets. `.a11y_actions(..)` lets assistive
technology press or select a row you draw yourself. While focused it is clicked by Space, like a button. `Image` also takes `.a11y_role(...)`.

## Presentation primitives

A `Surface` also takes a drop shadow, an opacity and per-corner radii:

```rust
Surface::new()
    .background(Rgba::rgb(255, 255, 255))
    .shadow(Shadow::new(Rgba::new(0, 0, 0, 60), 0.0, 2.0, 8.0))
    .corner_radii(CornerRadii::new(12.0, 12.0, 0.0, 0.0))
    .opacity(move || if enabled.get() { 1.0 } else { 0.5 })
```

`corner_radius(r)` and `corner_radii(..)` replace each other; the last one
wins. `opacity` (0 to 1, clamped) applies to the surface and its content as a
group; a transparent widget still takes clicks, so use `hidden` to remove it.

`Shape` draws a vector path, scaled from its view box to its frame (by
default the frame is the view box's size):

```rust
let check = PathBuilder::new(16.0, 16.0)
    .move_to(3.0, 8.5)
    .line_to(6.5, 12.0)
    .line_to(13.0, 4.0)
    .build();
Shape::new(check).stroke(Stroke::new(SystemColor::Accent, 2.0).cap(LineCap::Round));
Shape::new(PathBuilder::ellipse(8.0, 8.0))
    .fill(Rgba::rgb(52, 199, 89))
    .a11y_label("Online");
```

A linear gradient takes the fill's place, its points given as fractions of
the shape's frame:

```rust
Shape::new(PathBuilder::rect(200.0, 12.0)).gradient(LinearGradient::new(
    (0.0, 0.0),
    (1.0, 0.0),
    vec![
        GradientStop::new(0.0, Rgba::rgb(255, 0, 0)),
        GradientStop::new(1.0, Rgba::rgb(0, 0, 255)),
    ],
));
```

`fill`, `gradient`, `stroke` and the path have dynamic forms (`dynamic_fill`,
`dynamic_gradient`, `dynamic_stroke`, `Shape::dynamic`). A shape without an accessibility label is
decoration and is hidden from assistive technology.

### Pointer input

`Surface` and `Shape` can report the pointer directly:

```rust
Surface::new()
    .cursor(CursorKind::Crosshair)
    .on_pointer(move |e: PointerEvent| match e.phase {
        PointerPhase::Down => start.set(Some((e.x, e.y))),
        PointerPhase::Move => current.set((e.x, e.y)),
        PointerPhase::Up | PointerPhase::Cancel => start.set(None),
        _ => {}
    })
```

`on_pointer` reports presses and drags; `on_pointer_events(mask, f)` picks
them (`PointerMask::PRESS`, `DRAG`, `HOVER`). Positions are relative to the
widget. After a `Down`, the widget keeps receiving the pointer, even outside
itself, until the `Up` of that button, or a `Cancel` if the widget is hidden
or the system takes the pointer away. `cursor` works on any widget.

### Animation

`with_animation` animates the changes it makes:

```rust
Button::new("Details").on_click(move || {
    with_animation(Animation::default(), || expanded.set(!expanded.get()));
})
```

Frames that change as a result (widgets moving to make room) and the
animatable props (opacity, colours, border, corner radii, shadow, shape fill
and stroke) move to their new values over the animation; new widgets simply
appear. An animation covers the whole update it is part of (the event
handler, or the effect, that called it): every change in that update
animates with it, including changes made before or after the
`with_animation` call. The next update is immediate unless it asks again.
Use one animation per update; nesting calls with the same animation is
fine, but a second, different animation in the same update is a bug
(debug builds panic; release builds keep the first). `Animation::default()`
is 250 ms ease-in-out; `Animation::linear(ms)`,
`ease_in`, `ease_out` and `ease_in_out` choose the curve. When the user has
asked for reduced motion, nothing animates and every change is immediate.

### Environment

`use_environment()` returns a reactive reader of the user's settings:
`reduce_motion`, `increase_contrast`, the `accent` colour, and `text_scale`.

```rust
let env = use_environment();
Text::dynamic(move || if env().increase_contrast { "High contrast" } else { "" }.into())
```

# Chrome, overlays and app-level views

WS-1 Phase D. Each feature uses the platform's own control when the backend
declares the capability (see "Chrome, icons and overlays" in the
[backend contract](BACKEND_CONTRACT.md)). Otherwise the core composes a
fallback from ordinary widgets. A debug build warns once per missing
capability.

## Window chrome

```rust
Window::new("Library", || SafeArea::new(content()).into())
    .style(WindowStyle::FullSizeContent)
    .subtitle("12 items")
    .toolbar(|| {
        Toolbar::new()
            .item(ToolbarItem::button("Add").icon(Icon::Add).on_action(add))
            .item(ToolbarItem::flexible_space())
            .item(ToolbarItem::search("Search").on_change(search))
    })
```

* `WindowStyle::Plain | Unified | FullSizeContent`. A full-size-content
  window extends the content under the title bar.
* `.activation(…)` chooses whether opening the window brings the app to the
  front. `WindowActivation::Auto`, the default, does for the windows the app
  launches with and for every window of an `Accessory` app (a menu-bar app),
  but not for a window a regular app opens later, which may be in the
  background. `Always` and `Never` override that for one window. Backends
  without `Capabilities::window_activation` use `Auto`.
* `.resizable(…)`, `.minimizable(…)`, `.zoomable(…)` and `.closable(…)`, all
  `true` by default, say what the user can do to the window, by any means:
  its edges and buttons, the menus, the keyboard, assistive technology. A
  window that is not resizable opens at exactly its `size`, and cannot be
  zoomed either. The app can always close a window itself. They are fixed
  when the window opens: to keep a window open while it saves, answer
  `on_close_requested` with `CloseDecision::Cancel` until it is done,
  rather than making it not closable. Backends without `Capabilities::window_controls`
  leave all four on.
* `.placement(…)` chooses where the window opens: `WindowPlacement::Auto`,
  the default, is the platform's choice; `Centered` and `At { x, y }` are
  measured in the work area of the display holding the app's key window, or
  of the primary display when there is none. A place partly off it is moved
  back just inside. A frame saved under the window's
  `.autosave(…)` name comes first. Backends without
  `Capabilities::window_placement` use `Auto`.
* `use_window_insets()` returns a reactive reader of the area the title bar
  covers. `SafeArea::new(child)` pads its child by those insets.
* A toolbar item's `enabled` can be a signal. Disabled items do nothing.
  Without native toolbars, the toolbar is drawn as a row of widgets above
  the content.

## SplitView

```rust
SplitView::new()
    .pane(Pane::new(sidebar()).size(220.0).limits(150.0, 400.0).collapsible())
    .pane(Pane::new(content()).limits(300.0, f32::INFINITY))
    .collapse_below(600.0)
    .autosave("main")
```

Two or three panes with native dividers (AppKit `NSSplitView`, GTK
`GtkPaned`). Each pane but the last keeps its size; the last takes the
rest. `collapse_below(width)` collapses the first collapsible pane while
the window is narrower than `width`, and restores it afterwards. A
collapsed pane's widgets are hidden, not destroyed, so their state
survives. `on_change` reports drags and collapses.

`.dividers(..)` says how the user moves the dividers: `SplitDividers::Adjustable`
(the default), `PointerOnly` (Tab passes them) or `Fixed` (a line).

On Windows, with either content, the core makes the divider: the line, and seven
points over it that take the pointer. Two of them are before the line, so a scroll
indicator, which stands two points from the edge, is whole, and a scroll bar that
touches the line has two points less. After the line, what the next pane draws or has
for the pointer comes first. Tab reaches the divider. Left and
Right move it by 10 points, with Shift by 1, Home and End as far as it goes, and
Return or Space collapses a collapsible pane and shows it again. Escape takes a drag
back. A screen reader reads the pane's width and can set it. The divider of a
collapsed pane stays at the edge, over the next pane, five points wide so that its focus
ring is whole, and the user can drag the pane out there.
`Pane::label("Sidebar")` names it "Resize Sidebar", and `.strings(..)` has the words
in the app's language.

On macOS the divider is AppKit's and on GNOME the backend's own. Both take the pointer
and neither takes the keys yet: Tab passes them and no arrow key moves them, also with
`Adjustable`. VoiceOver can set the size of AppKit's, but the app does not hear of it
and lays the panes out as before. On iPad it is a line that the user cannot move yet.

`autosave` is stored on macOS only. On Windows, Linux and iPad nothing is stored: keep
what `on_change` reports and give it to `Pane::size`.

## Overlays and popovers

```rust
let anchor = FocusHandle::new();
let a = anchor.clone();
Button::new("Info").focus_handle(&anchor).on_click(move || {
    Popover::new(|| Text::new("Details").into())
        .anchor(&a)
        .edge(Edge::Bottom)
        .on_dismiss(|| {})
        .show();
})
```

* `show_overlay(placement, content)` shows a view on the window's overlay
  layer and returns an `OverlayHandle` (`close()`, `is_open()`).
  `OverlayPlacement` is one of `Center`, `Top`, `Bottom`, `Fill` or
  `Anchored { anchor, edge }`.
* Overlays are laid out against the whole window and take no space in the
  content's layout. They sit above the content and get pointer events
  first.
* A `Popover` shows its content in a popover surface next to its anchor,
  flipping to the other side when there is no room, also where the window
  gets smaller while it is open. A click outside it,
  Escape or `close()` dismisses it, and `on_dismiss` runs once. Its anchor
  is placed where it is on screen, inside any scroll view. An anchor
  scrolled out of view gets no popover: `show()` returns a closed handle,
  nothing covers the window and `on_dismiss` does not run.
* A popover closes when its anchor is removed, hidden (itself or with what it
  is in) or disabled while it is open, as if dismissed: `on_dismiss` runs. An
  anchor that is built again, or only scrolls out of view, keeps it open.
  `.anchor_lost(AnchorLost::Keep)` leaves it open where it is.
* `.dismissal(…)`, on a `Popover` and a `Dialog`, chooses which of these the
  user has. `Dismissal::OutsideOrEscape`, the default, is both;
  `EscapeOnly` keeps it open under a click outside, for one with work in it;
  `Explicit` leaves neither, so its own buttons, or `close()`, are the only
  way out: give it one. A `Dialog` with `Explicit` and no action traps the
  user, and debug builds say so once. The core cannot see what a popover's
  content does, so for a popover with `Explicit` it says nothing: a button
  in it that calls `close()` is yours to add. What does not dismiss a
  panel does not reach the content beneath it either.
* While a dialog is shown nothing in the window's toolbar reacts, as behind
  a dialog of the system's own. `Dialog::toolbar(ModalToolbar::Active)`, or
  the same on a `ModalOverlay`, leaves its buttons, toggles and menus
  working; its search fields do not, as the keyboard stays in the dialog. TS:
  `showDialog({ …, toolbar: 'active' })`.
* Call both while building a window or handling one of its events.

## Surface roles and icons

* `Surface::new().role(SurfaceRole::Sidebar)` paints the platform's own
  background for a group, sidebar, toolbar, card, banner or popover.
  Without the capability, it uses the theme's colours, border and radius.
* `icon(Icon::Search).size(16.0).color(...)` shows a semantic icon from the
  platform's set (SF Symbols, Adwaita, Segoe Fluent Icons). Without the
  capability, it draws the bundled Lucide drawing as a `Shape`. There are
  about 80 names.

## Text weight and line height

`Text::new("Title").weight(FontWeight::SEMIBOLD)` sets a numeric weight; a
backend without weights renders 600 and above bold.
`.line_height(1.4)` sets a multiple of the natural line height.
Measurement uses both.

## WebView

```rust
let page = WebViewHandle::new();
WebView::new("https://example.com")
    .handle(&page)
    .on_navigation(|request| request.url.starts_with("https://example.com"))
    .on_title_changed(|title| println!("{title}"))
    .on_message(|message| println!("{message}"))
```

* The app decides ordinary page navigations it did not start itself.
  Requests for a new window are denied unless `on_navigation` allows them,
  and then the page loads in the same view. On macOS 11.3 and later,
  links marked for download bypass `on_navigation`. An ordinary navigation
  can also become a download when the app returns `NavigationAnswer::Download`,
  the response is an attachment or WebKit cannot display it.
* Downloads open a save panel by default. Use `on_download` to decide
  for each request. Call `ask` or `ask_as` to show the panel, `refuse` to
  decline, or `save_to` or `save_over` to choose a destination. Only
  `save_over` permits replacing an existing file without asking.
  Any frame can request a download. Check `request.trusted()` before
  saving automatically. Follow progress with `on_change` on the returned
  handle, or call `cancel`. Closing the view or quitting stops transfers.
  See [web downloads](BACKEND_CONTRACT.md#web-downloads) for the trust rules,
  limits and platform support.
* Some downloads never start: more at once than `download_limits` allows, or
  dropped by the web engine (before macOS 27 WebKit starts only the last that
  a page begins in one turn). `on_download` hears nothing of them.

  | | |
  |---|---|
  | By default | A line on stderr with their count, reason and origin. The user sees nothing. |
  | `on_downloads_missed(\|missed\| …)`, `onDownloadsMissed` | Called instead, with the last one's address as well, so that the app can offer that file again. |

  They are collected into at most one report for each reason every 100 ms. What
  the engine dropped is reported about two seconds after the click, also if the
  page has changed since. Rarely, a file reported as dropped still comes, if the
  engine starts it later than that; `on_download` then hears of it as of any
  other. Once the app removes the view or quits, nothing more
  of it is reported.
* `page.post_message(text)` calls `window.aluminium.onmessage` in the
  page. The page calls `window.aluminium.postMessage(text)` to send back.
  Only the main frame of a [trusted document](MIGRATING.md#web-view-messages)
  can exchange messages. A separate sign-in page gets no messages. The
  app's page receives the waiting messages when it returns.
* `.on_load_failed(|failure| …)` hears of a page that could not be loaded,
  with a typed `failure.reason` (`HostNotFound`, `Unreachable`, `TimedOut`,
  `Certificate`, `ProcessEnded`, `EngineUnavailable`, `Other`), its `url`
  and the engine's own words in `detail`. The page before it stays.
  `page.reload()` tries again.
* A page whose process ends (a crash) is loaded again by itself, up to three
  times in a row; `.max_restarts(n)` chooses how often, `0` never. After that
  the view is blank and `on_load_failed` runs with `ProcessEnded`.
* It fills the space it is given, as a `Scroll` does: the width of its
  column, and the height left to it. Where nothing gives it a height (a page
  that scrolls) it has its default one. `.width(..)`, `.height(..)` and the
  minimums override either
  ([Views that fill their space](#shared-chainable-methods)).
* While the page has the keyboard, what one types and edits with is the
  page's, and so are Space and Return. Other keys are first your app's enabled
  shortcuts, its `Cancel` button's Escape and the menu bar's. The page gets
  those that your app has no use for. On macOS the page comes first, except for
  shortcuts with Command, and your app gets what the page leaves
  ([Keys](BACKEND_CONTRACT.md#web-views)).
* F6 leaves the page for the next control, and Shift+F6 for the one before. On
  Windows both go to the toolbar if the window has one. A page cannot use F6
  itself, unless it is all there is in the window. In a dialog F6 stays in the
  dialog. On a Mac many keyboards send F6 only together with Fn.
* `.keys(WebKeys::PageFirst)` gives the page its keys before the app, for a page
  that is an app itself, such as an editor or a terminal with shortcuts of its own.
  F6 still leaves it. While such a page has the keyboard:
  * On **Windows** none of your app's shortcuts work, whether the page has a use
    for them or not: those of menus and buttons, a `Cancel` button's Escape,
    Ctrl+W and Ctrl+Q, and Alt and Alt with a letter for the menu bar. WebView2
    does not say whether the page used a key. F10 reaches the menu bar if the page
    leaves it unused, but not in the WinUI preview. Once F6 has led out of the page
    all of them work again. Alt+F4 closes the window from any page. Put what must
    work in the page into the page too, and have it tell your app with a message.
  * On **macOS and Linux** only those stop working that the page uses: it cancels
    the key (`preventDefault`) or edits with it. Your app gets the others after the
    page.
  * On **iPad** the option does nothing, and the core warns once.
* Without the capability, the URL is shown as text.

## LogView

```rust
let log = LogHandle::new();
LogView::new(&log).max_lines(10_000).follow_tail(true);
log.append("server started\n");
```

* Appends cross the protocol once. Text already shown is never resent.
* The oldest lines beyond `max_lines` are dropped.
* `follow_tail` keeps the end in view unless the user has scrolled up.
* It fills the space it is given, as a `WebView` does, whatever is
  appended to it; `.width(..)` and `.height(..)` override that.
* Lines wrap at its width. `.wrap(false)` (`wrap: false` in the TypeScript
  schema) keeps each on one line and scrolls sideways, for columns of
  output. Set it when building the view: Win32 ignores a later change.
* `log.sender()` is a `LogSender`, which is `Send` and `Clone`: append from
  any thread, and the lines reach the view on the UI thread.

```rust
let sender = log.sender();
std::thread::spawn(move || sender.append("from a worker\n"));
```

## CellGrid

```rust
let screen = CellGridHandle::new();
CellGrid::new(&screen)
    .label("Console")
    .on_input(move |input| pty.write(input))     // typing is on with an on_input
    .on_resize(move |size| pty.resize(size.columns, size.rows));

let sender = screen.sender();                    // Send + Clone: write from any thread
std::thread::spawn(move || {
    sender.update(|f| {
        f.put(0, 0, "$ ls", CellStyle::new().foreground(Ansi::Green));
        f.cursor(Some(CellCursor::new(0, 4)));
    });
});
```

A grid of character cells: a terminal's screen, a console, a log with
colours. It is not an emulator. The app (or a crate such as `vte`) turns a
program's output into `put`, `clear`, `scroll`, `cursor` and `title` calls
on a `GridFrame`, and turns `CellInput` (text, keys, pastes, pointer
reports) into bytes for the program. Each `update` is one atomic change;
the grid takes what writers changed at most once a frame and sends only
the difference, so a program that writes as fast as it can costs one small
update a frame. The handle keeps the history (10,000 lines by default),
the selection and the text a screen reader reads.

| Behaviour | Default | Override |
|---|---|---|
| Typing | On when there is an `on_input`; otherwise read-only, and keys go on to the window (Return to the default button, Escape to the cancel button) | `.mode(GridMode::Interactive \| ReadOnly)` |
| Size | As many whole cells as fit, reported by `on_resize`; the rest is padding | `.size(GridSize::Fixed { columns, rows })`: the widget takes that natural size and reports none |
| Room | Fills the direction for which it has no size ([Views that fill their space](#shared-chainable-methods)) | `.width(..)`, `.height(..)`; `.grow()` fills with a size too, `.flex_grow(0.0)` never |
| Font | The platform's monospaced font at body size | `.font_size(..)`, `.font(FontFamily)`: monospaced families only |
| Line height | The font's own, so box drawing joins | `.line_height(1.2)` |
| Colours | The theme's `terminal` style: 16 colours solved for contrast in every preset, kit and mode | `.palette(TerminalPalette)`, or an `Rgba` per cell |
| Minimum contrast | `AsGiven`: the program's colours are shown as sent | `.minimum_contrast(MinimumContrast::AtLeast(4.5))` |
| History | 10,000 lines | `.history(History::Lines(n) \| History::None)` |
| New output while scrolled up | The view stays on what the user is reading | `.follow(Follow::Always \| Never)` |
| Typing while scrolled up | Returns to the end | `.scroll_on_input(false)` |
| Cursor | A block, blinking at the platform's rate; an outline while unfocused; steady under reduced motion | `frame.cursor(..)`, `.cursor_blink(..)` |
| Pointer | Drag selects | `.mouse(CellMouse::Report)`, reactive; Shift-drag still selects. Each press the program hears of ends with one release, also when a dialog or the system takes the pointer away. Only a grid that is removed from the view during a press hears none: an app that puts another grid under the same handle ends the program's drag itself |
| Selection | By character; double click a word, triple click a line; Alt-drag a block | `.word_separators(..)`, `.selectable(false)` |
| Copying | Trailing blanks removed, wrapped lines joined | mark wrapped lines with `f.put(..).wrapped(true)`; `.copy_on_select(true)` |
| Ctrl-C on Windows and Linux | Copies while there is a selection, else goes to the program | `.copy_key(CopyKey::CtrlShiftOnly)` |
| Option on macOS | Types the layout's characters | `.option_key(OptionKey::Meta)` |
| Tab | Goes to the program | `.tab_key(TabKey::MovesFocus)` |
| Context menu | Copy, Paste, Select All, Clear | `.context_menu(..)`, `.no_context_menu()` |
| New output for screen readers | Read politely, at most 5 lines a second, then "and N more lines" | `.announce(Announce::Off)`; `f.echo()` marks an echo of typing |
| Shortcuts the app keeps | None: the grid's keys are the program's | `.pass_through([shortcut, ..])` |

Ctrl-Tab and Ctrl-Shift-Tab always move the focus out of the grid, so a
keyboard user is never trapped, and a wide character always takes two
cells (the width table of `unicode-width`, as emulators use). The handle
also has `select_all`, `copy`, `selected_text`, `scroll_to_end`, `focus`
and `text()` (the screen and history as plain text).

Natively the grid needs `Capabilities::cell_grid`, which AppKit (W6-E),
GTK (W6-H) and Win32 (W6-J) have. Without it the core
shows a read-only scroll view of monospaced labels in one colour, with the
grid's label, test id and tooltip; input is not reported, and `on_input`
warns once in a debug build.

A handle has one live view. A second `CellGrid` of the same handle,
mounted while the first is shown, waits: it takes no room whatever its
style (only its test id is kept), has no focus or input, and says nothing
to assistive clients. The live view keeps its callbacks, output and focus,
and removing a waiting view does not touch it. When the live view is
removed, the oldest waiting view still mounted takes over in the same
update, with its own size, the screen as it was and its own callbacks;
one removed first never does. If the live view had the keyboard focus,
the view taking over takes it once the update has settled: only in the
same window, only if nothing that can move the focus happened meanwhile
(a control or window focused, an alert, file dialog, context menu,
popover or modal opened), and only if the window is not behind an alert
or modal then. It never moves the focus to another window. So switching between two `show` branches with the same handle
works whichever branch is mounted first, and a view rebuilt by a `Dyn`
replaces the old one. A view still waiting once the update has settled
(two views really shown at once) prints a warning once per handle, in any
build; a handoff within one update prints nothing.

## App-level operations

* `App::status_item(|| StatusItem::new(..))` puts an item in the menu bar
  or system tray, with a menu or a click handler. `App::activation_policy(ActivationPolicy::Accessory)`
  hides the Dock icon, and `App::on_reopen(f)` handles Dock-icon clicks.
* `set_clipboard_text(text)` and `open_url(url)` return `false` when the
  backend cannot do them.
* `request_quit()` asks every window to close, as the platform's Quit
  command does, and quits if none refuses.
* `FocusHandle::scroll_to_visible()` scrolls a widget into view.
  `.a11y_selected(..)` and `.a11y_required(..)` set the accessibility
  states. `.polish_tag("form.label")` tags a widget for polish checks; the
  tag is core-only metadata and never reaches the platform.
