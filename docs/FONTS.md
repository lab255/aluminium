# Fonts bundled with the app

An app can ship its own fonts and draw text in them on every backend. The
fonts are registered with the core by family name, and text names the
family. The system font stays the default everywhere: no preset, theme or
widget changes font unless the app asks for one.

The repository bundles the **interim** build of Typable Sans
(`tests/fonts/typable-sans-interim/`) for tests and examples. It is not
the release build: see that directory's README.

## Registering a family

A family is a name and one or more files: its static weights, a variable
font, and (for Windows, see [below](#windows-static-faces-only)) a tabular
static. Register each file once, under the family's name:

```rust
use aluminium::fonts::FontSource;
use aluminium::prelude::*;

App::new()
    .font("Typable Sans", FontSource::bytes(include_bytes!("fonts/TypableSans-Regular.ttf")))
    .font("Typable Sans", FontSource::bytes(include_bytes!("fonts/TypableSans-Bold.ttf")))
    .font("Typable Sans", FontSource::path("/usr/share/myapp/TypableSans[wght].ttf"))
    .window(Window::new("App", || {
        Text::new("Hello").font_family(FontFamily::named("Typable Sans")).into()
    }));
```

* `FontSource::bytes` takes the file's contents (compile it in with
  `include_bytes!` and the app needs nothing installed). `FontSource::path`
  reads a file when it is registered.
* `App::font` reports a file it cannot register on standard error and goes
  on: the family draws in the system font. To handle the error yourself,
  call `aluminium::fonts::register_font(family, source)`, which returns a
  `FontError` (`EmptyFamily`, `Io`, `Unsupported`, `Malformed`).
* Registration is process-wide and can happen at any time, before or after
  windows open. Text already using the family is measured and laid out
  again, and its widgets switch font, at the next update.
* Registering the same file twice under the same family does nothing the
  second time.
* The family's name is matched without regard to case or surrounding
  spaces. It is the app's own name for the family, not necessarily the
  name inside the file.
* Files are TrueType or OpenType (`.ttf`, `.otf`); of a collection
  (`.ttc`) the first face is read. WOFF and WOFF2 are refused with
  `FontError::Unsupported`.

`FontRegistration` sets the rest: `FontRegistration::new(family,
source).figures(Figures::Tabular)` marks a face as having tabular digits
(by default a face whose name contains the word "Tnum" does).

### Choosing the family

* On text: `Text::font_family(FontFamily::named("Typable Sans"))`.
* For a whole theme: a `TypeScale` has `fonts: FontSlots`, the families
  its roles use (`text` for every role, `mono` for monospaced text).
  `FontSlots::SYSTEM` is the default of every preset; set
  `FontSlots::new(FontFamily::named("Typable Sans"), FontFamily::Mono)` on a
  theme's type scale to draw all its text in the family (see
  [THEMING.md](THEMING.md#text-roles)).
* On the wire, `FontFamily::Named` carries the family's name, so ops clients
  and bindings name it the same way.

### Weights

A text style's weight picks a face by CSS's rules: the exact weight if a
face has it, else the nearest in the direction CSS prescribes (lighter
below 400, heavier above 500, 400 and 500 trying each other first). On
Core Text and Pango a variable face whose `wght` axis spans the weight is
used first, at exactly that weight.

### Tabular figures

`Text::figures(Figures::Tabular)` (and `TypeStyle::with_figures`) gives
every digit the same advance, so a changing number keeps its width.
`Figures::Proportional` is the default. On the system font, Core Text and
Pango turn on OpenType `tnum`; on a registered family they ask the face for
`tnum` too. GDI cannot turn features on, so Windows draws a registered
family's **tabular static** instead (see below).

The interim Typable build has no `tnum` feature and no Tnum static yet, so
on macOS and GTK its digits stay proportional when tabular figures are
asked for. The tests use a fixture, `TypableSansTnum-Regular.ttf`, the
Regular with its digits swapped for the tabular ones (a Modified Version
under the OFL, named "Typable Sans Tnum"), to test the Windows path.

## Fallback

A family that was never registered, or whose files were all refused,
draws and measures in the system font. That is not an error: nothing is
returned or thrown, and a debug build prints one line on standard error the
first time each such family is used. When the family is registered later,
its text switches.

There is no fallback chain beyond that: a character the face lacks is
whatever the platform's own font fallback draws (Core Text and Pango find
one; GDI may draw a missing glyph), and the headless measurer measures it
at a fixed fallback advance.

## Measuring

Layout measures text with the backend's measurer, in the same face the
widget draws, so frames hold their text exactly. The headless measurer
reads the face's own advances and GPOS pair kerning, and its line height
from its metrics (`hhea`, or `OS/2` typographic metrics when the face
asks for them), so headless layout follows the font too. Natively the two
agree within about a point (macOS and GTK: 1 pt or 1%, tested at 11, 13,
17 and 28 pt).

## Backends

| Backend | Registration | Drawing |
|---|---|---|
| macOS (AppKit) | Core Text, process scope (`CTFontManagerRegisterFontDescriptors`), the first time the family is drawn. | `NSFont` from the face's descriptor, with the `wght` variation and the `tnum` feature setting. |
| GTK | fontconfig application fonts (`FcConfigAppFontAddFile`); a face from bytes is written once to a file named by its contents under `$XDG_RUNTIME_DIR/aluminium-fonts` (else the temporary directory). | Pango attributes (family, `wght` variation, `tnum`) and CSS. |
| Windows (Win32) | GDI, private to the process (`AddFontMemResourceEx`), the first time the family is drawn. | GDI, by the face's legacy family name and weight. |
| Headless | Nothing to register. | Measures with the face's own metrics (static faces, as GDI). |

### Windows: static faces only

Every Win32 control draws its text with GDI, which knows static faces
only. So on Windows:

* A registered family is drawn in its **static** face nearest the weight
  asked for. Register the static instances you want drawn; a family that
  has only a variable font is drawn at the variable font's default
  instance.
* Tabular figures select the family's tabular static (a face whose name has
  the word "Tnum", or one registered with `figures(Figures::Tabular)`).
  Without one, digits stay proportional.
* GDI names a face by its legacy family name (nameID 1, such as "Typable
  Sans SemiBold"), at most 31 characters.
* GDI's line height comes from the face's Windows metrics
  (`usWinAscent + usWinDescent`), not its typographic ones. The interim
  Typable build's Windows metrics are taller than its typographic line
  (1.6 em against 1.25 em), so its lines are taller on Windows than on
  macOS, GTK or the headless measurer. Layout uses the Windows measurer,
  so nothing is clipped.

DirectWrite (variable instances, features, colour fonts) is not used yet.

## TypeScript

```ts
import { Text, registerFont, run } from 'aluminium';

registerFont('Typable Sans', './fonts/TypableSans-Regular.ttf');
registerFont('Typable Sans', './fonts/TypableSans-Bold.ttf');

run({ title: 'App' }, () => Text('Hello').fontFamily('Typable Sans').figures('tabular'));
```

* `registerFont(family, source, { figures })`: `source` is a path or the
  file's bytes (`Uint8Array`, `ArrayBuffer`). A relative path is relative
  to the app's entry module, under `alu run`, Node and Bun alike.
* `fontFamily(name)` takes `'system'`, `'mono'`, `'monoDigits'`, or any
  other name, a registered family (`{ named: 'Mono' }` for a family whose
  name a built-in one would shadow).
* A file that cannot be registered is reported as the app's error (`alu`
  exits with status 1); the rest of the app runs.

`examples/fonts.ts` and `examples/fonts-rs` show the interim Typable Sans.

## Wire protocol

Added in protocol version 17:

* `Op::RegisterFont { family, source, figures }`, with `FontSource::Bytes`
  or `FontSource::Path`. A file the core cannot register is
  `OpError::Font { family, reason }`, which ends the batch like any op
  error, so clients send it in a batch of its own.
* `FontFamily::Named(name)` and `Prop::Figures`.

## Licensing

Bundling a font means redistributing it: the app must follow the font's
licence. Typable Sans is under the SIL Open Font License 1.1, which allows
bundling with any app (commercial included) provided that:

* the licence text goes with the font (in the app's notices, or beside the
  files: `tests/fonts/typable-sans-interim/OFL.txt` here);
* the font is not sold on its own;
* a modified version is not given a Reserved Font Name.

Check each other font's licence before bundling it. Many system fonts
(San Francisco, Segoe UI) may not be redistributed.
