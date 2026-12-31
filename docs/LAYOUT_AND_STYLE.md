# Layout & Style

Aluminium computes all layout in the core with one flexbox engine
([taffy](https://github.com/DioxusLabs/taffy)), then tells each backend
exactly where every native widget goes. Backends hold **no layout logic**:
the same tree produces the same geometry on macOS, Linux, Windows, and the
headless test backend. Styling follows the same philosophy — layout is
styled richly, text modestly, and everything else stays native.

All lengths are **logical points** (`f32`). Computed frames are rounded to
whole points before they reach a backend.

## Spacing tokens and layout primitives

Write spacing as a token, not a number. `.gap()`, `.padding()` and
`.margin()` accept a `Space`, which the theme in scope resolves:

```rust
use aluminium::prelude::*;

let ui: View = Page::new()                   // fills the window, WindowMargin from its edges
    .child(Text::new("Wi-Fi").text_style(TextRole::Headline))
    .child(
        VStack::new()                        // Space::Control between children
            .child(Checkbox::new("Ask to join networks"))
            .child(
                HStack::new()
                    .spacing(Space::Button)
                    .child(Button::new("Cancel"))
                    .child(Button::new("OK")),
            ),
    )
    .into();
```

| `Space` | Meaning | macOS | Windows | GNOME |
|---|---|---|---|---|
| `WindowMargin` | Content to the leading and trailing window edges | 20 | 24 | 12 |
| `WindowMarginBlock` | Content to the top and bottom window edges | 20 | 24 | 24 |
| `Control` | Between sibling controls | 8 | 8 | 6 |
| `Related` | A label to its control | 6 | 8 | 6 |
| `Group` | Between groups or sections | 20 | 30 | 24 |
| `SectionHeader` | A section header to its body | 6 | 6 | 12 |
| `Button` | Between adjacent push buttons | 12 | 8 | 6 |
| `RowInsetHorizontal` × `RowInsetVertical` | Inside a grouped row (`Insets::ROW`) | 12 × 8 | 16 × 16 | 12 × 8 |
| `Xxs` … `Xxl` | The spacing scale, for bespoke layouts | 2 4 8 12 16 24 32 | | |

The semantic values live in `theme.layout` (`LayoutMetrics`); the
scale steps in `theme.metrics.spacing`. The three tables are the starting
values in `DESIGN_SYSTEM.md` §6.1, **recalled from each platform's
guidance and not yet measured**; the backends' Phase D confirms them.
`Theme::system()` uses the macOS table on every platform until WS-9
Phase C selects the platform preset.

A token is a reactive style value: it is resolved when the view is
mounted, against the nearest `ThemeScope` or the app theme, and resolved
again when that theme changes. A change moves frames (`SetFrame`) and
recreates nothing. Plain numbers still work everywhere and cost nothing
extra; the last spacing call wins, whether it is a number or a token, and
`.style(..)` replaces both.

```rust
Column::new().gap(Space::Control)                 // the theme's control gap
Column::new().padding(Space::WindowMargin)        // all four edges
Column::new().padding((Space::Group, 4.0))        // (horizontal, vertical), mixed
Row::new().padding(Insets::ROW)                   // a grouped row's inset
Column::new().margin(Space::Control.times(-1.0))  // a token times a factor
```

The layout primitives in `aluminium_core::components` use tokens for every
number (`DESIGN_SYSTEM.md` §6.3):

| Primitive | What it does | Defaults |
|---|---|---|
| `VStack`, `HStack` | A `Column` or `Row` with semantic spacing | Gap `Space::Control`; `HStack` aligns its children's first baselines; `.padding(impl Into<Insets>)` takes tokens |
| `Grid` | Rows and columns with shared column widths | A fitted column then a filling one; gaps `Space::Control`; each row aligns first baselines; `.padding(..)` takes tokens; `.collapse(GridCollapse::Stack)` stacks it when too narrow |
| `Inset` | Pads its content by a space | `Space::Md` on every edge |
| `Page` | The content root of a window or pane | Fills, margin `Insets::PAGE` (`WindowMargin` at the sides, `WindowMarginBlock` above and below), children `Space::Control` apart, clamped to `content_max_width` (`PageWidth::Readable`), scrolls on overflow |
| `ControlSizeScope` | A control size for every control inside | — |

Each is plain data: a public props struct (`StackProps`, `GridProps`,
`InsetProps`, `PageProps`) and named slots, so the same component can
later be exposed to the bindings. `Column` and `Row` keep their raw
defaults (no gap, no padding, frames aligned rather than visible edges).

### First baselines

`HStack` lines its children up on their first baselines, so a label, a
text field and a button read as one line of text whatever their fonts and
heights. Any `Row` can ask for it with `.align(Align::Baseline)`, and a
child can opt out with its own `.align_self(..)`.

A control's first baseline is where it draws its first line of text. The
backend reports, per kind, the text inset (frame top to the top of the
first line's text box, at the control's natural height) and how the
control places its content when its frame is taller or shorter
(`ControlMetrics::content_placement`): a push button, pop-up or checkbox
centres it; a label or radio group keeps it at the top; a text field keeps
it near the top until it has 8pt to spare and centres the rest
(`ContentPlacement::CenterPast(8.0)`, which is how Aluminium's AppKit field
cell draws). So an AppKit button stretched from 24pt to 64pt draws its
title 20pt lower and a field 16pt lower (both read back from rendered
pixels), and their neighbours follow the text, not the frame
(`ControlMetrics::first_baseline_in`). The font's ascent comes from
`TextMeasurer::font_metrics`. A container's first baseline is that of its
first child with text taking part in its baseline alignment (so a row led
by a slider reports its label's baseline), or else its first child's; a
container with no text counts as a view without text. A view with no
text (a slider, a switch, an image) is centred on the row's first line
of text: its middle goes to the middle of that
line's glyphs, so a label sits level with its slider. In a row with no
text at all, children align their bottom edges.

A text control whose backend reports no text inset (Win32 and GTK until
their Phase D metrics) is taken to centre its first line in its frame:
its baseline is half the frame's spare height above the line, plus the
font's ascent (for a radio group, centred in its first row, which both
backends keep at the top). That is how push buttons, entries and one-line
labels draw on those platforms, so a label next to a tall button meets its title
rather than its bottom edge.

The core aligns baselines itself: it lays out, gives each child the top
margin that brings its baseline to the lowest in the row, and lays out
again until no margin changes (a fixpoint: each round settles one more
level of nesting, so a deep tree takes a few rounds on its first layout
and a settled one takes none). Frames are snapped to device pixels, so
two baselines meet to within one device pixel. Switching a row between
`Align::Baseline` and another alignment takes effect immediately, in
either direction.

```rust
HStack::new()
    .child(Text::new("Title").text_style(TextRole::Title2))
    .child(TextInput::new())
    .child(Button::new("Search"))
```

### Visible edges (alignment rects)

Stacks, grids and pages align the *visible* edge of each control, not its
frame. A native label draws its text 2pt inside its frame; a bezel can
overhang. The backend reports these as `ControlMetrics::alignment_insets`
(AppKit's alignment-rect insets), and a primitive pushes each control's
frame out by them on its cross axis, so in a `VStack` a label's text, a
field's bezel and a button's bezel share a leading edge, and a page's
margin is measured to the text.

Gaps along a row are measured the same way (Auto Layout's rule, since
phase 5b-7): in an `HStack`, a form row or a grid, the gap runs from one
control's visible edge to the next's, so a label beside a field is exactly
`Space::Control` from its text to the bezel, whichever comes first. This
holds for a gap the app sets too: `.spacing(10.0)` puts 10 points between
the visible edges, not the frames. Gaps in a `VStack` are vertical, where
the insets are zero on every platform today, so nothing changes there.
The raw `Row` and `Column` (not the primitives) keep CSS's frame
semantics: use them where a frame gap is wanted.

### Grid

```rust
use aluminium_core::components::layout::{Grid, GridColumn, GridItem};

Grid::new()
    .columns([GridColumn::fit().align(Align::End), GridColumn::fill()])
    .row([GridItem::new(Text::new("Name:")), GridItem::new(TextInput::new())])
    .row([GridItem::new(Text::new("Email address:")), GridItem::new(TextInput::new())])
    .row([GridItem::new(Checkbox::new("Subscribe")).span(2)])
```

Every cell in a column has the column's width: `GridColumn::fit()` is as
wide as its widest cell (a form's label column), `GridColumn::fill()` takes
the width left over (`ColumnWidth::Fill(share)` splits it),
`ColumnWidth::Points` is fixed. A column's `align` places its cells across
it (`None` stretches them, and a stretched control with a default width,
such as a text field, fills the column instead); `GridItem::justify`
overrides it for one cell, `GridItem::span` spans columns (clamped to the
grid's 16384-track limit), and `GridItem::align` overrides the row's
vertical alignment (`GridProps::align`, `Align::Baseline` by default).
`row_spacing` and `column_spacing` are tokens (`Space::Control`). Rows are
packed at the top at their content's height. It runs on taffy's CSS grid.

`GridItem::row_span` spans rows from the cell's own down (clamped like
`span`). A cell spanning rows belongs to no one row's baseline alignment.
`GridItem::behind` puts a cell behind the cells after it: they start at its
column rather than after it and are drawn above it. Together they give a
block of cells a background, such as a `Form` section's group surface
behind its rows:

```rust
Grid::new()
    .row([
        GridItem::new(Surface::new()).span(2).row_span(2).behind()
            .justify(Align::Stretch).align(Align::Stretch),
        GridItem::new(Text::new("Name:")),
        GridItem::new(TextInput::new()),
    ])
    .row([GridItem::new(Text::new("Email:")), GridItem::new(TextInput::new())])
```

When a grid is built again with other rows, each row that is still there keeps
its cells' widgets. Rows are matched in order, a row by what its cells are;
where several rows are alike and one comes, goes or moves, know them by a
key: `Grid::keyed_row(key, cells)`, and `GridItem::key` for a cell among the
others of its row. See
[What keeps its widget](REACTIVITY.md#what-keeps-its-widget).

`.collapse(GridCollapse::Stack)` makes a grid stack when it is too narrow
for its columns: while the grid's own width is less than its columns'
minimum widths plus the gaps between them, its cells lay out as one
column, in row-major order (a label above its control), and the columns
come back when it is wide enough. The decision uses the grid's width, not
the window's, so a grid beside a sidebar stacks sooner than one that has
the window to itself. Only the layout changes: no widget is created or
destroyed, and a field being edited keeps its edit. A column's minimum is
the widest of its one-column cells at their minimum content width (a fixed
column's is its width). While such a grid keeps its columns, a fill
column is never narrower than that minimum, since the grid has room for it
then. A cell can also ask for a floor relative to the grid's own width (a
form's control column keeps what its label column at 40% and the gap
after it leave): the floor counts in the decision to stack, and while it
holds the fit columns are capped at what the other columns' minimums
leave, rather than the floor becoming the grid's minimum width (which
would hold the grid at its current width). A cell spanning rows (a section background)
spans the stacked rows of the rows it covered. The default, `GridCollapse::Never`,
keeps the columns and lets cells shrink.

### Page

`Page` is the content root of a window or pane. It fills what it is given
and is exactly that tall, keeps its content `Space::WindowMargin` from its
leading and trailing edges and `Space::WindowMarginBlock` from its top and
bottom (`Insets::PAGE`; `.margin(..)` replaces it), and stacks its children
`Space::Control` apart. With `.width(PageWidth::Readable)`, the default, its
content column is clamped to the theme's `content_max_width` (none on
macOS, 1000 on Windows, 600 on GNOME) and centred; `PageWidth::Full` lets
it take the whole width (a table, a canvas). `.title("Appearance")` gives
the page a title the idiom's way (a window has one title): on Windows a
large `TextRole::Title1` heading above the content, `Space::Control` above
the first child; on macOS and GNOME the window's title, with no heading. It
follows an idiom switch. `.test_id("settings")` names the page's scroll view
`"settings"` and its title heading `"settings.title"` for UI tests. Its content is in a scroll view that
scrolls when the content is taller than the page (`PageScroll::Automatic`).
A growing `Scroll` among its own children (a list, also when wrapped in a
`ThemeScope` or `ControlSizeScope`) takes the height the
others leave, so it scrolls itself while they fit; when they do not, it
keeps three regular rows' height and the page scrolls, so everything stays
reachable. The page's structure never depends on its children, so adding
a list does not recreate the rest (a field being edited keeps its edit).
`.scroll(PageScroll::Never)` turns scrolling off. Scrolling or not, the
content column is at least the page's height, so a `Spacer` still pushes a
footer to the bottom. The page also pads by the window's insets,
which are zero until the window reports them (WS-1 Phase D).

### Control size

`ControlSizeScope::new(ControlSize::Small, content)` gives every control
inside that sets no size of its own the small size: it is measured with the
platform's small metrics and drawn small. The nearest scope wins, a
control's own `.control_size(..)` beats any scope, and content built later
(a `Dyn` rebuild, new rows of a keyed list) inherits too. `VStack`,
`HStack`, `Grid` and `Page` take the same as a prop (`.control_size(..)`).
The primitives' `.control_size(..)` prop is what reaches the native
control. A component reads the inherited size with `use_control_size()`
while it is being built: inside a `Dyn`, or in the `build` function of
`ControlSizeScope::new_with(size, || ..)`. Content passed to
`ControlSizeScope::new` was built before the scope, so a component that
reads the size eagerly there sees the enclosing size (its controls still
inherit the scope's).

## The root view fills the window

A window's content root is a virtual column pinned to the window's size.
A column-like root view (`Column`, `Scroll`, `Surface`, and anything a
`Dyn` or `ThemeScope` at the root produces) grows to fill it, unless the
view sets its own height or grow factor. Its `justify`, `Spacer`s and
growing children therefore act on the whole window: a centred column is
centred in the window, a footer after a `Spacer` sits at the bottom, a
growing `Scroll` gets the room that is left. The root is exactly the
window's height: content taller than the window overflows as its
`justify` says (evenly when centred) instead of stretching the root.

A `Row` or a single control at the root keeps its content height, because
a filled row would stretch its children to the window's height and native
bezels do not stretch. Wrap it in a `Column` (or a `Page`) to place it.

---

The rest of this document is the raw layer the primitives are built on:
flexbox containers, explicit sizes and the `Style` struct. Reach for it
for bespoke layouts; prefer the primitives above for anything a platform
has a convention for.

## The flexbox model

Every view node is a flexbox item. `Column` lays children out top-to-bottom
(main axis vertical), `Row` left-to-right (main axis horizontal). The usual
flexbox vocabulary applies, with Aluminium's spellings:

| Flexbox concept   | Aluminium |
|-------------------|-----------|
| `flex-direction`  | `Column` vs `Row` |
| `align-items`     | `.align(Align)` on the container |
| `justify-content` | `.justify(Justify)` on the container |
| `align-self`      | `.align_self(Align)` on the child |
| `flex-grow`       | `.grow()` / `.flex_grow(f32)` |
| `flex-shrink`     | `.flex_shrink(f32)` (default `1.0`) |
| `gap`             | `.gap(f32 or Space)` on the container |

Defaults: `flex_grow` is `0.0` (the views that fill their space do so without
one), `flex_shrink` is `1.0`, and when a container
sets no `.align(...)` its children default to cross-axis **`Stretch`** — a
`Column` stretches children to its full width unless told otherwise.

Leaf widgets get intrinsic sizes from platform text measurement plus
per-kind chrome insets reported by the backend's `PlatformMetrics` (see
[Platform metrics](#platform-metrics) below), so a `Button::new("OK")` is
exactly as big as the native button needs to be (a `RadioGroup` measures the same way — widest
item wide, one row per item tall — and a `Select` is its widest item plus
chevron chrome, one row tall). Widgets that no text measurement can size
get default frame sizes, also from `PlatformMetrics`, when the style
leaves their size auto. With `DefaultMetrics` (the headless backend, and
any backend that reports nothing) they are: `TextInput` 180×24, `Slider`
180×24, `TextArea` 240×96, `ProgressBar` 180×12,
`Switch` 54×24 (44×20 for Small and 64×28 for Large),
`NumberInput` 200×24, and `Image` 100×100. The 24pt input heights are the
natural AppKit control height at its 13pt body font; a `font_size` above
the body size on a `TextInput`/`NumberInput` adds ~1.2pt of height per font
point (an approximation of the growing bezel — set an explicit `height`
when it matters). Images have no intrinsic size at all — the source file's
dimensions never influence layout — so give an `Image` an explicit
`width`/`height` unless the 100×100 default is what you want.

A wrapping label's minimum content width is never narrower than its
longest word, even when the platform measurer would return something
narrower: the core measures the longest whitespace-delimited word itself
and uses it as the floor, so a wrapping label in a `Row` cannot collapse.
The floor only raises that intrinsic minimum. A label with a fixed or
allocated width is measured at that width, so its height covers every
wrapped line (a CJK paragraph with no spaces wraps per character).

### Platform metrics

Control chrome and default sizes come from the backend, not from core
constants. A backend implements `aluminium_core::PlatformMetrics`:

```rust
pub trait PlatformMetrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics;
    fn body_font(&self) -> TextStyle;
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba;
    // Provided:
    fn platform(&self) -> Platform { Platform::current() }
    fn layout_metrics(&self) -> LayoutMetrics { LayoutMetrics::for_platform(self.platform()) }
}
```

and installs it with `UiCore::set_metrics` before `init`. `ControlMetrics`
holds the chrome around measured text, the default width and height, and
how much a text field's default height grows per font point above the body
size. It also carries four newer fields, all "none" (or top) by default:
`min_size` (see below), `text_inset` (from the top of the frame to the
top of the first line's text box, at the natural height),
`content_placement` (whether a taller frame keeps the content at the top,
centres it or puts it at the bottom) and `alignment_insets` (how far the
visible bezel or text is inside the frame); the primitives lay out by the
last three (see [First baselines](#first-baselines) and
[Visible edges](#visible-edges-alignment-rects)). A control's first
baseline at its natural height is its text inset plus the font's ascent,
`ControlMetrics::first_baseline(&FontMetrics)`, and in a frame of any
height `ControlMetrics::first_baseline_in(frame, natural, &FontMetrics)`.
`TextMeasurer::font_metrics(&TextStyle)` gives the ascent, descent and
line gap; the default approximates them (0.95 em and 0.25 em) and scales
both down to fit a line shorter than 1.2 em. `body_font()` is the size
used for text whose style sets none. `platform()` and `layout_metrics()`
say whose design system applies and what its spacing is; `DefaultMetrics`
reports macOS and the macOS table on every host, so headless layout is the
same everywhere.

**Minimum sizes.** Flex shrink never takes a control below its effective
minimum, `ControlMetrics::effective_min_size` (`min_size` capped at the
default size). An explicit `.width(..)`/`.height(..)` in points is the
preferred size, not a licence to shrink to nothing: under overflow the floor
on that axis is the smaller of it and the effective minimum, so a 10pt
slider stays 10pt and a 200pt one shrinks to the platform minimum (24pt),
never to 0. An explicit `.min_width(..)`/`.min_height(..)` wins outright,
0 included, as an opt-out. A percentage size gets no floor. A divider's 1pt thickness is always its minimum along its
stack's axis, whatever the metrics report. `DefaultMetrics` reports
1×1 for a `Divider` (it stays visible in a crowded row), the natural size for
a `Switch` (it does not scale), 24×24 for a `Slider` (one knob), and the
natural bezel height for text fields (24) and progress bars (12).
A control takes the metrics for its `.control_size(..)` (Regular by default).
`DefaultMetrics` uses Regular metrics for every size except on switches.

`Divider` is special-cased on its parent stack's axis: 1 pt thick along
the main axis and stretched across the cross axis, so it is full-width in
a `Column` and full-height in a `Row`. An explicit `width`/`height`/
`align_self` on the divider overrides the special case.

## Virtual containers

`Column`, `Row`, and `Spacer` produce **no native widget on any platform**.
They exist only in the core's layout tree; native widget trees stay flat —
every real control is a direct child of the window (or of a `Scroll`
viewport). Nesting containers deeply costs nothing at the native layer.

```rust
Column::new()
    .padding(16.0)
    .gap(12.0)
    .align(Align::Center)
    .justify(Justify::Center)
    .child(Text::new("Hello"))
    .child(Row::new().gap(8.0)
        .child(Button::new("A").on_click(|| {}))
        .child(Spacer::new())            // pushes B to the right edge
        .child(Button::new("B").on_click(|| {})))
    .into()
```

```ts
Column(
  Text('Hello'),
  Row(
    Button('A').onClick(() => {}),
    Spacer(),                            // pushes B to the right edge
    Button('B').onClick(() => {}),
  ).gap(8),
)
  .padding(16)
  .gap(12)
  .align('center')
  .justify('center')
```

Container methods (on `Column` and `Row` only):

```rust
pub fn child(self, child: impl Into<View>) -> Self
pub fn children(self, children: impl IntoIterator<Item = View>) -> Self
pub fn gap(self, gap: impl Into<Length>) -> Self  // between children: f32 or a Space
pub fn align(self, a: Align) -> Self        // cross axis (align-items)
pub fn justify(self, j: Justify) -> Self    // main axis (justify-content)
```

`child(...)` takes anything `Into<View>` — including plain `&str`/`String`,
which become `Text`. In TypeScript, children are the container function's
arguments (`Column(a, b, c)`), and bare strings become `Text` too.

### Spacer

`Spacer` is flexible empty space. It has exactly two constructors and **no
chainable methods**:

```rust
Spacer::new()          // expands: flex_grow = 1.0
Spacer::fixed(8.0)     // fixed 8×8 pt, flex_shrink = 0.0 (won't collapse)
```

```ts
Spacer()               // expands
FixedSpacer(8)         // fixed size
```

Inside a stack only the main-axis dimension of `Spacer::fixed` matters; use
it for exact gaps between specific children where `.gap()` (which is
uniform) doesn't fit.

## Sizing

Style methods are available on `Column`, `Row`, `Scroll`, `Text`, `Button`,
`TextInput`, `TextArea`, `Checkbox`, `Switch`, `RadioGroup`, `Slider`,
`NumberInput`, `ProgressBar`, `Select`, `Image`, and `Divider` (not
`Spacer` or `Dyn`). All take logical points and are static — set once at
build time:

```rust
pub fn width(self, w: f32) -> Self
pub fn height(self, h: f32) -> Self
pub fn width_percent(self, p: f32) -> Self   // 0–100 of the parent
pub fn min_width(self, w: f32) -> Self
pub fn min_height(self, h: f32) -> Self
pub fn max_width(self, w: f32) -> Self
pub fn max_height(self, h: f32) -> Self
pub fn grow(self) -> Self                    // flex_grow = 1.0
pub fn flex_grow(self, g: f32) -> Self
pub fn flex_shrink(self, s: f32) -> Self
```

TypeScript spellings: `width`, `height`, `minWidth`, `minHeight`,
`maxWidth`, `maxHeight`, `grow`. (`width_percent`, `flex_grow`, and
`flex_shrink` are Rust-only today.)

Notes:

* `.height_percent(p)`, like `.width_percent(p)`, takes 0 to 100, of the
  parent's height.
* Unset dimensions are `Dim::Auto`: content-sized, then grown/shrunk by
  flex. `.grow()` on one child of a `Row` gives it all leftover width; two
  growing children split it.
* `flex_shrink` defaults to `1.0`, so content can compress below its
  intrinsic size when space is tight; `.flex_shrink(0.0)` forbids that.

## Padding, margin, and Edges

```rust
pub fn padding(self, e: impl Into<Insets>) -> Self
pub fn margin(self, e: impl Into<Insets>) -> Self
```

`Insets` holds one `Length` per edge, so each edge can be points or a
theme token (see [Spacing tokens](#spacing-tokens-and-layout-primitives)).
It converts from a `Space`, a `MetricToken`, a `Length`, `Insets::ROW`,
a `(horizontal, vertical)` pair of any of those, and everything `Edges`
converts from:

* `f32` — all four edges: `.padding(16.0)`
* `(f32, f32)` — **(horizontal, vertical)**: `.padding((24.0, 12.0))` is
  24 left/right, 12 top/bottom. Note the order — horizontal first, unlike
  CSS's vertical-first shorthand.
* An explicit `Edges { left, top, right, bottom }`, or the constructors
  `Edges::all(v)` and `Edges::symmetric(horizontal, vertical)`.

TypeScript uses a number or a two-element array with the same order:
`.padding(16)` or `.padding([24, 12])`.

## Alignment enums

```rust
pub enum Align   { Start, Center, End, Stretch, Baseline }           // cross axis
pub enum Justify { Start, Center, End, SpaceBetween, SpaceAround,
                   SpaceEvenly }                                     // main axis
```

`Baseline` aligns first baselines in a `Row` (see
[First baselines](#first-baselines)) and is `Start` in a `Column`; it is
Rust-only for now. TypeScript uses string literals: `'start' | 'center' |
'end' | 'stretch'` for alignment and `'start' | 'center' | 'end' | 'space-between' |
'space-around' | 'space-evenly'` for justification.

`.align_self(Align)` (TS `.alignSelf(...)`) on any styled view overrides
its parent's `.align(...)` for that child alone.

Don't confuse `Align` with text alignment: `.align(Align)` positions
children in a container, `.align_text(TextAlign)` aligns the characters
inside a `Text` label's frame (see below).

## The Style struct

Every style method writes one field of a `Style`. You can also build one
yourself — the only way to reach fields without a builder method, such as
percent heights or `flex_basis`. `Style` is `#[non_exhaustive]` so fields can
be added without breaking apps, which means a struct literal (even with
`..Style::default()`) does not compile outside the crate; start from the
default and assign fields instead:

```rust
use aluminium::style::{Dim, Style};

let mut style = Style::default();
style.height = Dim::Percent(50.0);
Column::new().style(style)
```

`Dim` is `Auto` (default), `Px(f32)`, or `Percent(f32)` (0–100).

**`.style(...)` replaces the entire style**, discarding any earlier chained
style calls on that builder — put it first, or set everything through it.
(Rust only; the TS API has no `style` method.)

## Text styling

Styling stays deliberately modest — native controls don't restyle
arbitrarily. `Text` is the fully styleable widget:

```rust
Text::new("Warning")
    .font_size(15.0)
    .bold()                       // no argument; sets the flag
    .color(Rgba::rgb(200, 60, 40))
    .wrap()                       // allow multi-line word wrap
    .align_text(TextAlign::Center)

Text::new("Settings")
    .text_style(TextRole::Title2) // size, weight and family from the theme
    .color(ColorToken::SecondaryLabel)
```

```ts
Text('Warning')
  .fontSize(15)
  .bold()
  .color('#c83c28')              // TS colors are '#rrggbb' hex strings
  .wrap()
  .textAlign('center')
```

* `font_size(f32)` also exists on `Button`, `TextInput`, `TextArea`,
  `Checkbox`, `RadioGroup`, and `NumberInput` — but **not** on `Slider`,
  `Switch`, `ProgressBar`, `Image`, or `Divider` (they render no text) nor
  on `Select` (the drop-down keeps the platform theme font). Text with no
  font size measures at the platform body size, `PlatformMetrics::body_font()`
  (13pt with `DefaultMetrics`, `aluminium::style::DEFAULT_FONT_SIZE`).
* `bold()`, `color(...)`, `text_style(TextRole)`, `wrap()`, and
  `align_text(TextAlign)` are `Text`-only. `color` takes any colour: an
  `Rgba` (components are `u8`; `Rgba::rgb(r, g, b)` is opaque,
  `Rgba::new(r, g, b, a)` adds alpha), a `SystemColor` the platform
  resolves, a theme `ColorToken`, or `Color::adaptive(light, dark)`. Token
  and adaptive colours follow the theme and the window's appearance; see
  [THEMING.md](THEMING.md). Skip `.color(...)` to keep the platform's
  adaptive label color (dark mode just works).
* Without `.wrap()`, text stays on one line and overflow is clipped or
  truncated per platform. `TextAlign` is `Start`/`Center`/`End` only.
* Text styling is static apart from theme-driven values (token colours,
  text roles), which update when the theme or appearance changes. For text
  whose *content* changes, use `Text::dynamic(move || ...)` — see
  [REACTIVITY.md](REACTIVITY.md).

Platform-specific rendering quirks (e.g. Win32 label alignment) live in
[WIDGETS.md](WIDGETS.md).

## Scroll

`Scroll::new(content)` wraps exactly **one** content view in a vertically
scrolling native viewport (`NSScrollView` / `GtkScrolledWindow` / a Win32
scroll host / `UIScrollView`). To scroll several children, wrap them in a
`Column` first:

```rust
Scroll::new(
    Column::new()
        .padding(12.0)
        .gap(8.0)
        .children((0..100).map(|i| Text::new(format!("Row {i}")).into())),
)
```

```ts
Scroll(Column(...rows).padding(12).gap(8))
```

`Scroll` defaults to `align_self: Stretch`, and fills whatever space its
parent has left over while the app says neither a size nor a grow factor (the
rule is in [WIDGETS.md](WIDGETS.md#shared-chainable-methods)) — the common case
needs no extra styling. It has the shared style methods but no `child`/`gap`/
`align`/`justify`, and scrolling is vertical only. Children inside a scroll
are positioned in the scroll content's own coordinate space; the core also
tells the backend the total content size so the native scrollbar is right.

**Shrinking to a window.** A column or row that holds a scroll view may
shrink below its content's height, so the scroll view inside takes the
height left to it and scrolls. The core sets such a container's minimum
height to 0 (unless the app set one) only where its height is bounded:
under the window, or under a node with a fixed height. Inside another
scroll view's content nothing is bounded, so a column there keeps its
minimum. A fixed-height block in a scrolling page (a 220pt navigation
split, say) then keeps its height, and the content after it starts below
it.

**Content with a height of its own.** A height or a minimum height in points
on the content is kept, however low the scroll view is: `.height(500.0)` in a
200pt scroll view is 500pt high and scrolls. There are two ways to have content
that follows the view instead: a height in percent, which is of the scroll
view (`.height_percent(100.0)`), and `.max_height(..)`, which limits the height
in points. `.flex_shrink(..)` on the content has no effect when the content
has a height in points.

**The scroll gutter.** Where scroll bars are not overlays (Windows, and
macOS or GNOME when the user sets them to always show), a vertical scroll
bar takes width from the viewport. The backend reports it with
`PlatformMetrics::scroll_metrics()` (`ScrollMetrics { gutter, overlay }`;
the default is an overlay, no gutter). When a scroll view's content is
taller than its viewport, the core lays the content out `gutter` narrower,
so nothing ends under the bar; content that fits keeps the full width.
Whether it overflows is decided from a layout at the full width, once the
content has settled there (a collapsing grid has its shape for that
width), so a window resized to a size lays out like one that opened at it.
A gutter once on stays while the content still overflows the narrowed
viewport, unless the viewport changed size or the content got shorter:
then the core lays out once more at the full width to decide again. So an
edit that keeps the content's height lays nothing out at another width.
A backend that reserves its bar's width permanently reports it as the
measurer's `scrollbar_inset()` instead, which applies whether or not the
content overflows.

Layout cost does not grow with nesting or with list length
(`layout_cost_tests.rs`):

- A label in a dozen nested stacks is measured as often as in one.
  aluminium-core depends on taffy 0.12 with a measure-cache fix, packaged as
  `aluminium-taffy` (`vendor/taffy/README.md`), so apps built on the core get
  it too.
- Changing one row of a long list measures that row only, beside an
  overlay scroll bar or a gutter.
- The semantic passes (alignment rects, baselines, gutters, grid collapse),
  the margins they set, the scroll-ancestor relaxation and the frame
  emission visit only the path to what changed. A changed container still
  reads its children's sizes and boxes to see which moved, but restyles and
  emits only those (and a batch that creates widgets emits every frame).
- One layout is enough per update unless a baseline really moves: margins
  that need no layout, and the baselines of rebuilt rows, are placed before
  it.

## Responsive layout

`aluminium-core/src/responsive.rs` exposes two hooks:

```rust
pub fn use_window_size() -> Signal<Size>       // reactive content size
pub fn use_breakpoint() -> Memo<Breakpoint>    // reactive size class

pub enum Breakpoint { Compact, Medium, Expanded }
impl Breakpoint { pub fn from_width(width: f32) -> Self }
```

```ts
useWindowSize(): ReadonlySignal<{ width: number; height: number }>
useBreakpoint(): ReadonlySignal<'compact' | 'medium' | 'expanded'>
```

Thresholds (width only): `Compact` < 600 pt, `Medium` 600–999 pt,
`Expanded` ≥ 1000 pt. `Compact` doubles as the phone size class on mobile.

Both must be called **while building UI** — inside a window's content
builder or a `Dyn` builder. Calling `use_window_size()` from an event
handler panics; call it during building, keep the handle (it's `Copy`), and
read it wherever you like. In Rust, `Size` is `aluminium::Size` (crate
root, not in the prelude).

`use_breakpoint()` is a **memo** with an equality cutoff: a `Dyn` that
reads it rebuilds only when the size class actually changes, never on
individual resize pixels. That makes this the idiomatic responsive pattern:

```rust
Dyn::new(|| match use_breakpoint().get() {
    Breakpoint::Compact => phone_layout(),
    _ => desktop_layout(),
})
```

### Worked example

Condensed from `examples/crud-rs`: a master–detail UI that stacks
vertically on narrow windows and goes side-by-side on wide ones. State
lives *outside* the `Dyn`, so a breakpoint flip rebuilds widgets without
losing data.

```rust
use aluminium::prelude::*;

fn ui() -> View {
    let bp = use_breakpoint();          // grab the handle while building

    // State outside the Dyn survives responsive rebuilds.
    let name = signal(String::new());

    Column::new()
        .padding(16.0)
        .gap(12.0)
        .child(
            Dyn::new(move || {
                if bp.get() == Breakpoint::Compact {
                    // Narrow: list stacked above the form.
                    Column::new()
                        .gap(12.0)
                        .child(list_pane())
                        .child(form_pane(name))
                        .into()
                } else {
                    // Wide: side by side; the list takes leftover width.
                    Row::new()
                        .gap(16.0)
                        .child(list_pane().grow())
                        .child(form_pane(name).width(220.0))
                        .into()
                }
            })
            .grow(),
        )
        .into()
}
```

```ts
import { signal, useBreakpoint, run, Column, Row, Dyn } from '@able.online/aluminium';

run({ title: 'Contacts', width: 560, height: 420 }, () => {
  const bp = useBreakpoint();       // grab the handle while building
  const name = signal('');

  return Column(
    Dyn(() =>
      bp.get() === 'compact'
        ? Column(listPane(), formPane(name)).gap(12)
        : Row(listPane().grow(), formPane(name).width(220)).gap(16),
    ).grow(),
  ).padding(16).gap(12);
});
```

Note `Dyn::new(...).grow()`: on `Dyn` this sets both `flex_grow = 1.0`
*and* `align_self: Stretch`, so the responsive region fills its parent.
For continuous adaptation (not class-based), read `use_window_size()`
instead — but expect a rebuild on every resize tick if you read it in a
`Dyn` builder; prefer the breakpoint memo, or hoist your own `memo` over
the size, for structural switches.

`examples/gallery-rs` (Rust-only) and `examples/crud-rs` (with its
TypeScript twin `crud.ts`) both use this pattern — run them and resize the
window.

## How frames reach backends

The full pipeline lives in [ARCHITECTURE.md](ARCHITECTURE.md); the short
version:

1. The core mirrors the view tree into a taffy tree. Virtual containers
   become plain flexbox nodes; leaf widgets become measured leaves (the
   backend supplies a `TextMeasurer` over the platform's text APIs).
2. After any event whose handlers changed something layout-affecting
   (text, font, structure, a window resize), the core recomputes flexbox
   layout for the whole window.
3. It walks the tree, converts each real widget's layout to an absolute
   `Rect` — logical points, y-down, relative to the window's content area
   (or to the scroll content for children of a `Scroll`) — rounds it to
   whole points, and emits a `SetFrame { id, frame }` mutation **only if
   that widget's frame actually changed**. Scroll viewports additionally
   get `SetScrollContentSize` when their content grows or shrinks.
4. The backend applies the batch by moving native widgets to their new
   frames. It never measures, never re-flows, never guesses.

Because a widget's frame is a pure function of the view tree and the
window size, a small change produces `SetFrame`s only for the widgets that
actually moved — and identical trees produce identical geometry on every
platform. The normative details
(coordinate spaces, batch ordering, invariants) are in
[the backend contract](BACKEND_CONTRACT.md).
# Visual containers and titlebar layout

Surface participates in flex layout like Column and adds paint, borders,
radii, materials, and clipped native children. Alpha is preserved; with a
material present, Background renders as a tint layer above the material and
behind children. Use a Row child for horizontal content.

Transparent titlebars extend content beneath the window chrome. Pad a top row
with the nominal `TRANSPARENT_TITLEBAR_INSET` (28 points) when it must remain
below the traffic lights. It is a portable starting value, not a measurement
of the current platform's titlebar controls.
