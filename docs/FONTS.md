# Fonts bundled with the app

An app can ship its own fonts and draw text in them on every backend. The
fonts are registered with the core by family name, and text names the
family. The system font stays the default everywhere: no preset, theme or
widget changes font unless the app asks for one.

The repository bundles **Typable Sans 0.301** for tests and examples
(`tests/fonts/typable-sans-0.301/`, see [below](#typable-sans-in-this-repository)).
No preset uses it: it is there to test the font path and to show it.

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
  reads a file when it is registered; what becomes of the file later makes
  no difference.
* `App::font` reports a file it cannot register on standard error and goes
  on: the family draws in the system font. To handle the error yourself,
  call `aluminium::fonts::register_font(family, source)`, which returns a
  `FontError` (`EmptyFamily`, `Io`, `Unsupported`, `Malformed`).
* Registration is process-wide and can happen at any time, before or after
  windows open. Text already using the family is measured and laid out
  again, and its widgets switch font, at the next update.
* The whole file is checked before anything is registered. A damaged one
  (tables cut short, counts that do not fit, axis bounds out of order) is
  `FontError::Malformed` and changes nothing. So is a face whose tables
  overlap each other in the file (the faces of a collection may share theirs).
* **The last registration wins.** A family has one face for each slot: a
  weight (of a variable font, its weight range), upright or italic, and
  proportional or tabular figures. Another file for the same slot replaces
  the face there: its bytes are freed, and text drawn in it is drawn and
  laid out again in the new one. Registering the same file again does
  nothing.
* The family's name is matched without regard to case or surrounding
  spaces. It is the app's own name for the family, not necessarily the
  name inside the file.
* Files are TrueType or OpenType (`.ttf`, `.otf`); of a collection
  (`.ttc`) the first face is read. WOFF and WOFF2 are refused with
  `FontError::Unsupported`, and so are bitmap-only fonts (Apple's, with a
  `bhed` table and no outlines, such as NISC18030), which nothing here can
  measure.
* The character map read is the one the platforms read: of the `cmap`
  records, the first in the order HarfBuzz, Core Text and FreeType share
  (full Unicode first: (3, 10), (0, 6), (0, 4); then the BMP: (3, 1),
  (0, 3), (0, 2), (0, 1), (0, 0)), and never another in its place. It must
  be format 12 or format 4; another format (LastResort's format 13) is
  `FontError::Unsupported`. Two records of that platform and encoding
  naming different subtables are `FontError::Malformed` (OpenType allows
  each once, and the platforms would each read another).
* A format 4 `cmap` whose segments overlap (a segment beginning inside the
  one before, as some real fonts have) is `FontError::Unsupported`, naming
  the first code point two segments cover: the platforms read overlaps
  differently (Core Text and FreeType take the first segment, HarfBuzz
  another; Druk Wide Medium Italic's U+0394 is a different glyph on each),
  so text in it would lay out differently on each. Segments out of order by
  their ends, or reaching outside their subtable, are `Malformed`.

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

A text style's weight picks a face by CSS's font-matching rule, on every
backend and headless alike:

1. the exact weight, if a face has it;
2. for 400 to 500: the next heavier up to 500, then lighter ones, nearest
   first, then heavier than 500;
3. below 400: lighter, nearest first, then heavier;
4. above 500: heavier, nearest first, then lighter.

So 600 in a family of 400, 500 and 700 is Bold, though 500 is as near. A
face is drawn as it is: no backend thickens it to make up for a missing
weight.

On Core Text and Pango a variable face matches every weight its `wght`
axis spans, is drawn at exactly that weight, and comes before a static
face that matches as well. Its optical size axis (`opsz`), if it has one,
follows the text size in points, as in CSS (`font-optical-sizing: auto`);
its other axes stay at their defaults.

### Italic

Text has no italic style yet, so an italic file can be registered but is
never drawn: upright text must not come out slanted. A family whose only
faces are italic draws in the system font, and a debug build says so once.

### Tabular figures

`Text::figures(Figures::Tabular)` (and `TypeStyle::with_figures`) gives
every digit the same advance, so a changing number keeps its width.
`Figures::Proportional` is the default. On the system font, Core Text and
Pango turn on OpenType `tnum`; on a registered family they ask the face for
`tnum` too. GDI cannot turn features on, so Windows draws a registered
family's **tabular static** instead (see below).

Typable Sans has both: the `tnum` feature in every face, and a tabular
static for each weight (`TypableSansTnum-*.ttf`, family "Typable Sans Tnum").
Register both kinds under one family name and `Figures::Tabular` works on
every platform.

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
widget draws, so frames hold their text exactly. The headless measurers
read the same file, and add up what the platform's text stack does:

| Measurer | Stands in for | Advances | Kerning | Line height |
|---|---|---|---|---|
| `HeuristicMeasurer` | Core Text, Pango | the instance's own, at the text's weight and optical size (`HVAR`, else `gvar`); `tnum` for tabular figures | GPOS pairs, with their variations | `hhea`, or `OS/2` typographic metrics when the face asks for them |
| `GdiHeuristicMeasurer` | GDI at 100% scale | a static face's, each rounded to whole pixels; the tabular static for tabular figures | GPOS pairs, each rounded to whole pixels; none for a font without a `GSUB` table, which GDI does not shape | `OS/2` Windows metrics, ascent and descent each rounded |

Everything headless that is laid out for a platform (`HeadlessUi::with_metrics`,
the test kit's drivers, references and polish layouts) takes its measurer
from `HeuristicMeasurer::for_platform`: the second on Windows, the first
elsewhere. `HeadlessUi::new` and the default metrics use the first on every
host. The first agrees with Core Text and Pango within 1 pt or 1% in width and
1 pt in height; the second with GDI within 1 pt in width, and exactly in
height (tested at 11, 13, 17 and 28 pt, static weights, and the variable
font at 100, 400, 600 and 900).

## Backends

| Backend | Registration | Drawing |
|---|---|---|
| macOS (AppKit) | Core Text, process scope (`CTFontManagerRegisterFontDescriptors`), the first time the face is drawn; unregistered when it is replaced. | `NSFont` from the face's own descriptor, with the `wght` and `opsz` variations and the `tnum` feature setting. |
| GTK | fontconfig application fonts (`FcConfigAppFontAddFile`), under a family name of the face's own, the first time the face is drawn. Fontconfig can only take out every application font at once, the app's own among them, so a replaced face is not taken out: until the process exits it keeps its fontconfig entry, its file copy and whatever Pango has read of it, and nothing draws with it. Registering the same bytes again uses that entry again. An app that clears fontconfig's application fonts itself (`FcConfigAppFontClear`, or a new configuration) takes these with them; they are put back when Pango reports the change, before the next frame, and in any case before a font is next resolved. Fontconfig itself reports nothing: after clearing its fonts the app must tell Pango (`pango_fc_font_map_config_changed`), as it must for its own to be drawn, and until then text on screen may lose its face. Pango's default font map is the one listened to; one the app puts in its place (`pango_cairo_font_map_set_default`) is from the next time a font is resolved. Fontconfig reads files, so the registered bytes are copied to a directory only the user can use, one per process, in `$XDG_RUNTIME_DIR/aluminium-fonts` (else `aluminium-fonts` in the user's cache directory), and compared with them before use. A clean exit removes the process's copies, unless a forked child that still runs has them too; those, and the copies of a process that was killed, go when the next Aluminium app starts. It removes only what is recognizably its own: anything else in that directory stays. On a file system without file locks, copies are never removed. | Pango attributes (family, the face's weight, `wght` and `opsz` variations, `tnum`) and CSS. |
| Windows (Win32) | GDI, private to the process (`AddFontMemResourceEx`), under a family name of the face's own, the first time the face is drawn: once for all UI threads, and removed (`RemoveFontMemResourceEx`) when it is replaced or no UI uses it. | GDI, by that name. |
| Windows (WinUI, a [preview](WINUI.md)) | XAML reads an app's fonts from files only, so the registered bytes are written to one in the user's temporary folder the first time the face is drawn. It is open as long as a text uses the face: nobody else can write to it, and Windows deletes it when it is closed, also when the process is killed. | XAML, from that file: static faces, and variable ones with their weight; `tnum` for tabular figures. |
| Headless | Nothing to register. | Measures with the face's own metrics ([above](#measuring)). |

### Windows: static faces only

Every Win32 control draws its text with GDI, which knows static faces
only. So on the Win32 backend:

* A registered family is drawn in the **static** face the
  [weight rule](#weights) picks. Register the static instances you want drawn; a family that
  has only a variable font is drawn at the variable font's default
  instance.
* Tabular figures select the family's tabular static (a face whose name has
  the word "Tnum", or one registered with `figures(Figures::Tabular)`).
  Without one, digits stay proportional.
* Advances and kerning are whole pixels, as in all text GDI draws, and a
  font needs a `GSUB` table to be kerned at all.
* GDI's line height comes from the face's Windows metrics
  (`usWinAscent + usWinDescent`, each scaled and rounded), not its
  typographic ones. A font whose Windows metrics are taller than its
  typographic line has taller lines on Windows than on macOS and GTK;
  layout uses the Windows measurer, so nothing is clipped, and headless
  layout with Windows metrics is as tall. Aluminium does not work around
  it: it is the font's to fix. Typable 0.301's Windows metrics are its
  typographic ones (975/275), so its lines are 1.25 em on every backend
  (see [the table](#typable-sans-in-this-repository)); 0.300's were
  1150/450, 1.6 em on Windows.

DirectWrite (variable instances, features, colour fonts) is not used yet.

### The WinUI preview

`Text` takes fonts and figures; controls keep WinUI's font. A variable font's
optical size is chosen by XAML's rule, not by the text size in points as on the
other backends: text in a font with an `opsz` axis is some percent wider or
narrower there (1 to 4 % wider with Typable Sans, from 14 to 40 pt). Layout
measures with XAML too, so the text has its room. A font whose family name has
a comma or `#` in it cannot be addressed, and draws in the system font, with a
line on standard error.

## Typable Sans in this repository

`tests/fonts/typable-sans-0.301/` holds files of the public **Typable Sans
0.301 alpha**, byte for byte as released in
[lab255/typable](https://github.com/lab255/typable) at commit `644a7e8`
(tag `v0.3.1`):

* `TypableSans-{Regular,Medium,SemiBold,Bold}.ttf` from `fonts/static/`;
* `TypableSansTnum-{Regular,Medium,SemiBold,Bold}.ttf` from `fonts/static/`,
  the same weights with tabular digits by default (family "Typable Sans
  Tnum"), which Windows draws for `Figures::Tabular`;
* `TypableSans[wght,opsz,GRAD].ttf` from `fonts/variable/`;
* `OFL.txt`, the repository's licence.

The release's other weights, its WOFF2 and print builds, and Typable Luxe
Sans and Typable Technical Sans are not copied: nothing uses them.

The family name, the file names and this directory are written once per
language, so a release that renames them (or a new directory) is a
one-line change in each: `font_fixture!` in
`crates/aluminium-core/src/fonts/fixture.rs` for every Rust test (hidden
from the API docs, not for apps; `aluminium_core::fonts::fixture` has the
names as constants), the constants at the top of `examples/fonts-rs`,
`examples/fonts.ts` and `packages/aluminium-ts/test/host-lifecycle.mjs`.
This document, the README beside the files, the rustdoc examples (which
use "Typable Sans" only as a sample family name) and sample strings in the
tests keep the literal name. An app
that wants Typable takes the files from Typable's own repository, not from
here. Typable is an alpha: its drawings, spacing and line metrics may change
between releases, and text set in it may reflow when the files are updated.

Every face has the `tnum` feature and GPOS kerning, so on every backend
tabular digits share one advance, a kerned pair measures narrower than its
two glyphs, and Bold measures wider than Regular; each backend's native font
tests check all three.

Line heights for one line of Typable Sans 0.301, in points (pixels on
Windows at 96 dpi), from the measurers, Core Text on macOS 27 and GDI on
the `windows-2025` CI runner:

| Size | Core Text, Pango, headless | GDI, headless for Windows | 0.300 on GDI |
|---|---|---|---|
| 11 | 14 | 14 | 18 |
| 13 | 17 | 17 | 21 |
| 14 | 18 | 18 | 22 |
| 17 | 22 | 22 | 28 |
| 28 | 35 | 35 | 45 |

Core Text's are measured; Pango's agree with headless within a point, and
GDI's exactly (each backend's native tests; on Windows
`gdi_lines_are_as_tall_as_on_the_other_platforms`). The first column is
`ceil(1.25 × size)`, the second `round(0.975 × size) + round(0.275 × size)`,
which is the same at these sizes; 0.300's was `round(1.15 × size) +
round(0.45 × size)`.

Typable's variable font installed for the current user, with no statics
beside it (the file in `%LOCALAPPDATA%\Microsoft\Windows\Fonts`, its
`HKCU` registry value and `AddFontResourceExW`, as Settings installs a
font), as GDI sees it on the `windows-2025` runner (the Win32 test
`a_variable_font_installed_for_the_user_as_gdi_sees_it`):

* `EnumFontFamiliesExW` lists every named instance of the weight axis as a
  face: Regular and Bold are the two styles of the family "Typable Sans"
  (GDI's four-style family), and each other weight is a family of its own,
  "Typable Sans Thin", "… ExtraLight", "… Light", "… Medium", "…
  SemiBold", "… ExtraBold" and "… Black", each with its weight (100 to
  900). There is no "Typable Sans Bold" family: bold is "Typable Sans" at
  weight 700. Optical size and grade have no instances of their own.
* `CreateFontW` with each of those names draws that face (`GetTextFaceW`
  names it, no substitute), and its line (`tmHeight + tmExternalLeading`)
  at an 11 px em is 14 px, the same as the statics'.

Aluminium installs an app's fonts privately and draws static faces on
Windows (see [above](#windows-static-faces-only)); this records what a
user's own install of the variable font gives GDI.

## TypeScript

```ts
import { Text, registerFont, run } from '@able.online/aluminium';

registerFont('Typable Sans', './fonts/TypableSans-Regular.ttf');
registerFont('Typable Sans', './fonts/TypableSans-Bold.ttf');

run({ title: 'App' }, () => Text('Hello').fontFamily('Typable Sans').figures('tabular'));
```

* `registerFont(family, source, { figures })`: `source` is a path or the
  file's bytes (`Uint8Array`, `ArrayBuffer`). A relative path is relative
  to the app's entry module, under `alu run`, Node and Bun alike. It is a
  file path, not a URL: `./Acme#2.ttf` is a file of that name.
* `fontFamily(name)` takes `'system'`, `'mono'`, `'monoDigits'`, or any
  other name, a registered family (`{ named: 'Mono' }` for a family whose
  name a built-in one would shadow).
* A file that cannot be registered is reported as the app's error (`alu`
  exits with status 1); the rest of the app runs.

`examples/fonts.ts` and `examples/fonts-rs` show Typable Sans 0.301.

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
bundling with any app (commercial included) provided that ([NOTICES.md](NOTICES.md)
has what else an app passes on):

* the licence text goes with the font (in the app's notices, or beside the
  files: `tests/fonts/typable-sans-0.301/OFL.txt` here);
* the font is not sold on its own;
* a modified version is not given a Reserved Font Name.

Typable is licensed with no Reserved Font Name. Check each other font's
licence before bundling it. Many system fonts
(San Francisco, Segoe UI) may not be redistributed.
