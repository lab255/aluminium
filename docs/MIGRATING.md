# Migrating

Source changes needed when upgrading Aluminium across a breaking change.

## A page in a `WebView` hears no shortcuts of the app's on Windows, and no F6

With the drawn Windows backend a page with the focus got every key, and the app's
shortcuts did nothing there. Now a key that is an enabled shortcut of the app's (of a menu
item or a button) is the app's, and the page does not hear it. What one types and edits
with stays the page's. A page that used such a key itself needs another one, or the app
disables its command meanwhile.

On every desktop backend F6 leads out of a page now, to the toolbar or to the next stop,
and Shift+F6 to the one before. The page hears it only if nothing else in the window, or
in the dialog it is in, can have the focus.

## A finger scrolls tables, lists and scroll views on Windows

With the drawn Windows backend a finger that pulled a table, a list or a scroll view
pressed what was under it and scrolled nothing. Now it scrolls them, as on GNOME, and
presses nothing. So a surface with an `on_pointer` in something that scrolls hears of a
finger only once that has shown what it does: of a tap as the finger lifts, of a pull in
a direction that nothing scrolls in as it moves, and of a pull that scrolls not at all.
Nothing changes for the mouse.

A page also scrolls from a text area in it that shows all its lines. So a finger that goes
straight down there does not select from line to line any more. A double tap, a pull
sideways, the mouse and the keys select as before.

The open choices of a `Select` scroll by a finger too. A tap chooses as before.

A tap on something that still swings only stops it, and is told to nobody.

## Only `Down` and `Up` have a click count

`click_count` of a pointer event is 0 for `Move` and `Cancel` now, on every backend. On
macOS the moves of a drag had the count of its press, and a cancelled press had it too.
An app that selects by words after a double click takes the count from `Down` and keeps
it for the drag. `CellGrid` and the library's own controls do that already. `Cancel` has
no modifiers either, whatever keys are held: the WinUI preview gave them.

## On GNOME a click gives a drawn control the focus

A click on a button, a checkbox, a slider, a drop-down or a tab that the kit draws now
gives it the focus, as GTK's own controls take it. (A switch still takes none.) So
a button beside a text field or an editor, such as Bold or Insert, takes the focus
from it, as it does on Windows, and what the user types next does not go into the
text. Give the focus back in the click:

```rust
let editor = FocusHandle::new();
let back = editor.clone();
Row::new()
    .child(Button::new("Bold").on_click(move || {
        make_bold();
        back.focus();
    }))
    .child(TextArea::new().bind(text).focus_handle(&editor))
```

In TypeScript it is the handle's `focus()` (`handle: createHandle()`), in React the
ref's. The text keeps its caret and its selection. On macOS the click does not
take the focus, and the same code does no harm.

Return goes with the focus, as on Windows: after a click on the `7` of a calculator it
presses `7` again, and not the window's default button, `=`. Shortcuts such as a
digit's are the window's and work as before.

`docs/WIDGETS.md` says what a click gives the focus on each system.

## Tab goes through one row of a table on Windows

With the drawn Windows backend Tab went from a table through the controls in the cells
of every row that was built: 38 stops for a table that shows eight rows with three
controls each. Now it goes through those of the row that has the arrow keys, and then on
from the table, as in the WinUI preview. Every control is still reached: by the arrow
keys to its row, and then Tab. Without such a row in view Tab goes through the controls
of all rows in view. Nothing in the source changes. A test that counts Tab presses
through a table may need an arrow key first. `docs/COMPONENTS.md` has the whole rule
("Tab and the controls in cells").

The header is a stop of its own before the rows now, if a column sorts: Left and Right go
from title to title, and Space or Return sort. So a test that goes into such a table by
Tab and then presses an arrow key needs one Tab more. A table that takes the focus from
the app or by a click has the keys at its rows, as before.

## Dev mode takes the imports that `run` takes

Dev mode found files that the same app without it did not. Now it looks for what
the host itself does (`alu-node dev`, `alu-bun dev`, `alu dev`, and sessions of
`devMode()`):

| Import, with a `row.ts` there | Node | `alu` | Bun |
|---|---|---|---|
| `./row.ts` | yes | yes | yes |
| `./row` | **no longer** | yes | yes |
| `./row.js` | **no longer** | **no longer** | yes |

The error names the file: `cannot find './row', but './row.ts' is there: import it
by that name`. Write the whole name, which every host and `tsc` take (with
`allowImportingTsExtensions`).

On Bun, `./row` is now `row.tsx` if both that and `row.ts` are there, and
`./row/index.ts` is found as well: so Bun does it in `run`. In `alu` a name with a dot in
it (`./row.test`) has its ending, so nothing is added to it.

## Every view that fills its space keeps the size it is given

What the next section says of `CellGrid` now goes for `Scroll`, `List`, `Table`,
`WebView`, `LogView`, `SplitView` and `NavigationSplit` too, in Rust, TypeScript and React: a grow
factor that the app says wins, then a size, and only without either does the
view fill the space left in its column or row. A `ui.List` with `height: 100` in
a column with 700 points was 700 high, and is 100. If it is to fill, take the
size away, make it a minimum, or say `grow`:

```ts
ui.List({ ...props, height: 100, grow: 1 })
```

`grow: 0` now keeps such a view from filling in TypeScript and React, as
`.flex_grow(0.0)` does in Rust. A view that is all of a window's content still
has the window's height, whatever height it says, and so has a `CellGrid`.

With wire 28 the grow factor of a `Style` is optional. A client in another
language says nothing of it by leaving `flex_grow` out or with `null`; 0, which
said nothing before, now means that the view does not fill. A `Scroll` node of
which the client says nothing fills too: `flex_grow: 1` is no longer needed. In
Rust `Style::default()` says nothing.

## A `CellGrid` keeps the size it is given

A grid without a fixed number of `columns` and `rows` fills its column or row.
It did so even with a size of its own: with `height: 100` in a column that had
400 points left, it was 400 high. Now the size that the app says wins, in Rust,
TypeScript and React, and the grid fills only the direction for which the app
said none. `grow` still wins over a size.

A grid that has a size and got more than that is now smaller. To have it fill as
before, take the size away, or make it a minimum:

```rust
CellGrid::new(&screen).min_height(100.0)
```

In TypeScript that is `minHeight: 100`.

## TypeScript builders have only the methods their widget honours

The types of the builders offered some methods on every view that all backends
ignore on most of them. They are now where they do something, and a call
elsewhere is a type error; what the program does is the same:

| Method | Now on |
|---|---|
| `onKeyDown`, `onHover`, `focusable`, `shadow` | `Surface` |
| `opacity`, `pointerEvents` | `Surface`, `Shape` |
| `onFocus` | `Surface` and the controls that take the keyboard |

Take the call away, or wrap the view in a `Surface` that has it.

## A themed control keeps the theme's font beside the app's

`Button::font_size` on a control drawn by the theme changed the weight to
regular as well, and a `font_family` counted only together with a size. Each
now changes what it names, and the theme's rest stays. An app that wants the
old look sets `font_weight: Some(FontWeight::REGULAR)` in the control's `Style`.

## Rows of a `RowStore` that read a signal

In TypeScript, when a list or table is made anew round the same `RowStore` with
the same `row`, `cell` and `disabled` functions, these run again for the rows in
which they read a signal, as they did for an array. Before, those rows stopped
following it.

## A press on a clickable surface is that surface's alone (GNOME)

On GNOME, the mouse pressing a `Surface` with only an `on_click`, and not
`focusable`, inside one with `on_pointer`, was reported to the outer one as
well: it heard `Down` and `Up`, and the inner one was clicked. Now only the
inner one is, as with a finger and where the inner one can have the focus. An
app that needs the press in the outer one too gives the inner one an
`on_pointer` of its own, and does there what the outer one did.

## The npm packages have new names

None of them was ever on npm, so this concerns only projects that use a
checkout by its path. They get a "not found" until they take the new names.

| Old name | New name |
| --- | --- |
| `aluminium` | `@able.online/aluminium` |
| `@aluminium/react` | `@able.online/aluminium-react` |
| `@aluminium/node`, `@aluminium/node/dev` | `@able.online/aluminium-node`, `@able.online/aluminium-node/dev` |
| `@aluminium/bun`, `@aluminium/bun/dev` | `@able.online/aluminium-bun`, `@able.online/aluminium-bun/dev` |
| `@aluminium/node-<platform>`, `@aluminium/bun-<platform>` | `@able.online/aluminium-node-<platform>`, `@able.online/aluminium-bun-<platform>` |

Change the dependencies in `package.json`, the `paths` of the tsconfig and the
imports. An app's own `import … from 'aluminium'` still runs under `alu`, Node
and Bun, but its types are found only under a name that `paths` maps. The
`@aluminium/*` names are gone. Do not install `aluminium` from npm: it is a
package of somebody else.

## The toolbar is behind a dialog

While an in-window dialog (`Dialog`, `show_modal_overlay`) is shown, nothing
in the window's toolbar reacts, on every platform. Before, macOS and GNOME let
a click on a toolbar button through. A dialog that goes with the toolbar says
so:

```rust
Dialog::new("Edit", content).toolbar(ModalToolbar::Active)
```

In TypeScript that is `showDialog({ title, content, toolbar: 'active' })`.
`ModalOverlay::new(placement, content)` takes the same choice, and is
otherwise what `show_modal_overlay` shows. Its buttons and menus then work;
its search fields do not, as the keyboard stays in the dialog.

With wire 27, `Prop::ModalToolbar` carries the choice. A backend outside this
repository with native toolbars applies it to `Surface`, and blocks the
toolbar where it was never applied
([BACKEND_CONTRACT.md](BACKEND_CONTRACT.md#focus-and-keyboard)).

## Tab leaves a text area

Tab and Shift-Tab now move the focus out of a `TextArea` on every platform.
Before, macOS and GNOME typed a tab, and on Windows Tab could not leave at
all. An editor of code or tables asks for the old behaviour:

```rust
TextArea::new().bind(source).tab_key(TextTabKey::InsertsTab)
```

In TypeScript that is `TextArea().bind(source).tabKey('insertsTab')`. Tab
then types a tab, and Ctrl-Tab and Ctrl-Shift-Tab leave, so the keyboard is
never trapped. A window shortcut on those two keys gets no turn while such an
editor has the focus. A `LogView` always lets Tab leave.

On Windows, Tab no longer selects all the text of the `TextArea` it comes
to: the caret stays where it was, as on macOS and GNOME.

With wire 25, `Prop::TextTabKey` carries the choice. A backend outside this
repository applies it to `TextArea` and moves the focus on Tab when it was
never applied ([BACKEND_CONTRACT.md](BACKEND_CONTRACT.md#focus-and-keyboard)).

## Web view downloads on macOS

Starting with wire 23, macOS 11.3 and later offer a save panel by default.
This includes attachments that WebKit previously displayed, responses it
cannot show and links marked for download. A marked download link bypasses
`on_navigation`. Apps that restrict what users can save need a separate
download policy. To refuse all files, use
`.on_download(|request| { request.refuse(); })` in Rust or
`onDownload: () => 'refuse'` in TypeScript.

See [WebView](WIDGETS.md#webview) for automatic saves, trust and cancellation.

## Announcements have a priority

With wire 24, `Mutation::Announce` ends with `priority`, an
`AnnouncementPriority`. A backend or test outside this repository that
matches or builds the mutation needs the new field; `Polite` is what every
announcement was before. Apps change nothing: `announce(..)` stays polite,
and `announce_with(.., AnnouncementPriority::Assertive)` is new.

## Web view messages

Web view messages use the origin of the URL the app declares. The main
frame can leave that origin and return. If the app's own load redirects,
the landing origin is trusted too only when both URLs use their default
ports, the hosts match with or without a leading `www.`, and the scheme
stays the same or changes from HTTP to HTTPS.

**If your URL lands permanently on any other site, declare that site's
address.** If your app uses sign-in, declare its final HTTPS address,
including the final host name. For example, use `https://www.example.com`
if that is where the user returns after signing in. The return trip
cannot add a trusted origin.

A separate sign-in site can neither send nor receive messages. Messages
already waiting for the app stay queued for a trusted document. Once the
app declares a different site, the previous site cannot receive messages
even if the new load fails or stops.

Each view can queue up to 1,024 messages or 16 MiB of UTF-8 text, whichever
comes first. This covers sign-in and ordinary loading, even when the page
never finishes loading. If the newest message would exceed either limit,
the backend drops it and logs once. `post_message` still returns `true`.
A smaller message may fit later, so gaps are possible. Before sending
large data, wait for a "ready" message from the page after it loads.

For local files, `data:`, `about:blank` and custom schemes, access belongs
to the document the app loaded. A page-initiated reload ends that access
once it loads.
Calling the app's `reload()` afterward does not restore it. Set a new
`Url` to load a document with access again.

## Non-exhaustive types and `ColorValue`

Several public types are now `#[non_exhaustive]`, so new fields and variants
can be added in minor releases. The full list is in
[the backend contract](BACKEND_CONTRACT.md#protocol-evolution-and-capabilities).
For applications this changes three things.

### Struct literals for `Style`, `Window` and `FileDialogOptions`

A non-exhaustive struct cannot be built with a literal outside the crate,
including the `..Default::default()` form. That is error E0639: "cannot
create non-exhaustive struct using struct expression".

Use the constructors and builder methods instead, or start from the default
and assign fields:

```rust
// Before
let style = Style { height: Dim::Percent(50.0), ..Style::default() };
let window = Window { width: 800.0, height: 600.0, ..Window::new("App", content) };
let options = FileDialogOptions {
    title: "Export".into(),
    allowed_extensions: vec!["csv".into()],
    ..Default::default()
};

// After
let mut style = Style::default();
style.height = Dim::Percent(50.0);
let window = Window::new("App", content).size(800.0, 600.0);
let options = FileDialogOptions::new("Export").allowed_extensions(["csv"]);
```

Reading and assigning public fields still works: `style.height = …`,
`window.title`, and so on.

### Colours are `ColorValue`

`WindowBackground::Solid` and the colour props (`TextColor`, `Background`,
`BorderColor`, `ImageTint`) now hold a `ColorValue`: either a concrete `Rgba`
or a named platform `SystemColor` such as `Label` or `WindowBackground`.
Passing an `Rgba` directly is a type mismatch (error E0308); convert it with
`.into()`:

```rust
// Before
let window = Window::new("App", content).background(WindowBackground::Solid(rgba));

// After
let window = Window::new("App", content).background(WindowBackground::Solid(rgba.into()));
```

Or name a system colour instead:

```rust
let window = Window::new("App", content)
    .background(WindowBackground::Solid(SystemColor::WindowBackground.into()));
```

System colours do not follow light and dark mode yet. Every backend
currently resolves them through a static light-appearance table
(`SystemColor::placeholder_rgba`), so for now they are fixed sRGB values.
Mapping them to the platforms' dynamic colours is planned; a backend
that does so declares `Capabilities::system_colors`.

View builders that take a colour, such as `Text::color` and
`Surface::background`, still accept `Rgba`.

### Matching on protocol enums

Code outside the crate that matches on a non-exhaustive enum, such as
`Appearance`, `WindowAppearance` or `ImageFit`, needs a wildcard arm:
`_ => …`.

## Return with Control or Command in a text area

A focused text area used to take Return whatever modifiers were held, and
insert a newline. It still takes Return, Shift-Return and Alt-Return. With
Control or Command (Super, the Windows key) held, whatever else is held too,
Return now goes to the window's shortcuts first: a button's or a menu item's
shortcut on exactly that combination fires, and nothing is typed. When no
enabled, visible one matches, the text area inserts its newline as before.
A native text area then does what its platform does with the combination:
Ctrl-Shift-Return types nothing on Windows, as before.

This holds on every platform. An app is affected if it has a shortcut on
such a combination (Ctrl-Return, Cmd-Return, Ctrl-Shift-Return, …) that must
not fire while the user writes in a text area: disable it while the text
area has focus, or give it another key.

On Linux, a shortcut on Ctrl-Shift-U no longer fires while a text control
has focus: the combination starts GTK's Unicode entry there.
