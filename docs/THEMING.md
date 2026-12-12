# Theming

Aluminium is native-first: controls are the platform's own, and the theme
changes only what a platform lets an app change without the control
ceasing to look native — label and surface colours, text roles, accent.
The theme is also the data the themed control tier (design review §3.1,
WS-2 Phase B) is drawn from.

This page covers the theme engine as it stands after WS-9 Phase C: tokens,
the platform presets, design kits, contrast, how a theme reaches the tree,
how colours resolve, text roles, and how tokens flow into component
styles. Try it live with `cargo run -p theme-rs`.

## Themes are data

A `Theme` (`aluminium::theme::Theme`) is plain data: these groups, plus
the default control tier and a contrast mode:

| Field | Type | Contents |
|---|---|---|
| `colors` | `Palette` | One `Color` per `ColorToken` (30, listed in [Colour tokens](#colour-tokens)). |
| `high_contrast` | `PaletteOverrides` | A sparse layer of colours used instead of `colors` at high contrast (see [Contrast](#contrast)). |
| `type_scale` | `TypeScale` | One `TypeStyle` (family, size, weight, line height) per `TextRole`: `LargeTitle`, `Title1`–`Title3`, `Headline`, `Body`, `Callout`, `Footnote`, `Caption`. |
| `metrics` | `ThemeMetrics` | Spacing scale; six-step corner radii (`none`, `small`, `medium`, `large`, `xl`, `full`; `theme.radius(Radius::Large)`); stroke widths (`hairline`, `regular`, `strong`) and the older `border_width`; control heights per `ControlSize`; focus ring width and offset. |
| `elevation` | `Elevations` | One `ElevationLevel` (an optional `Shadow` and an optional surface colour) for each `Elevation`: `Raised`, `Overlay`, `Dialog`, `Drag`. `Elevation::None` is always flat. `theme.elevation.get(level)`. |
| `motion` | `Motion` | Short, medium and long durations and an easing curve. `motion.effective(reduce_motion)` collapses durations to zero. |
| `components` | `Components` | Per-control style tables for the themed tier: background, foreground, border, radius, padding and shadow for each `ControlState` (rest, hover, pressed, focused, disabled, selected), and each button variant. Non-rest states inherit from rest (`ComponentStyle::resolve`). Colours are usually `ColorToken`s and lengths `MetricToken`s (see below). |
| `control_style` | `ControlStyle` | `Auto`, `Native` or `Themed`: the tier controls use unless a control or a nearer scope chooses. |
| `contrast` | `Contrast` | `Standard`, `High`, or `System` (the default: follow the platform's increase-contrast setting). |
| `layout` | `LayoutMetrics` | The design system's spacing: what each semantic `Space` (`WindowMargin`, `Control`, `Related`, `Group`, `SectionHeader`, `Button`, the row insets) resolves to, plus row heights per `ControlSize`, `content_max_width`, the sidebar width range and the minimum hit target. Starting tables: `LayoutMetrics::macos()`, `::windows()`, `::gnome()`. See [Spacing tokens](LAYOUT_AND_STYLE.md#spacing-tokens-and-layout-primitives). |
| `idiom` | `Idiom` | The platform's conventions, which semantic components follow: `platform`, `button_order` (`DefaultTrailing` on macOS and GNOME, `DefaultLeading` on Windows), `form_style` (`Automatic` resolves per platform and context with `form_style_for`), `label_alignment`, `menu_placement`, `settings_presentation`. `Idiom::macos()`, `::windows()`, `::gnome()`. |

`ThemeMetrics` and `Components` describe the themed tier. Native controls
are sized by the backend's [`PlatformMetrics`](LAYOUT_AND_STYLE.md#platform-metrics),
not by the theme.

Component styles refer to the palette and the metrics instead of copying
them. A `StateStyle`'s radius and border width are `Length`s and its
padding is `Insets`: plain points, or a `MetricToken` (`RadiusMedium`,
`SpacingMd`, `BorderWidth`, `ControlHeightSmall.times(0.5)`, …) or a
`Space` (`Space::RowInsetHorizontal`, `Space::Md`), read when the style is
resolved with `Length::resolve(&theme)` / `Insets::resolve(&theme)`, just
as colour tokens resolve against `theme.colors`. `theme.space(space)`
gives one space's value.
So editing a metric restyles every component that uses it:

```rust
let mut theme = Theme::aluminium();
theme.metrics.radius.medium = 12.0;   // every button and field: 12pt corners
```

## Presets

Every preset is platform-native by default (design decision D4): the
system theme uses each platform's own palette, metrics and type ramp.

| Preset | Name | Follows |
|---|---|---|
| `Theme::system()` | `"System"` | The preset for the platform the app runs on (below). **The default** for an app with no theme. |
| `Theme::macos()` | `"macOS"` | AppKit: system colours for every token that has one, the NSFont type ramp at a 13pt body (scaled to the backend's body font), radii 4/6/10/16, control heights 19/24/30, `ControlStyle::Auto`. |
| `Theme::fluent()` | `"Fluent"` | Win32 / WinUI 3 (decision D2): Segoe UI Variable ramp (body 14/20, subtitle 20/28, title 28/36, display 40/52), Fluent neutrals with the system accent, radii 2/4/8/12, control heights 24/32/40, a 2pt focus ring at 1pt offset, Fluent motion (83/167/250 ms, `(0, 0, 0, 1)`), and the contrast-theme system colours at high contrast. |
| `Theme::adwaita()` | `"Adwaita"` | libadwaita 1.5 (decision D1): its light and dark palette, with the accent, link and focus ring following the desktop's accent (`SystemColor::Accent` and `Link`, which GTK resolves from the theme and repaints when the theme or appearance changes; a portal-only accent change is not repainted yet, a WS-6 follow-up; libadwaita's #3584E4 is only the reference value), its type ramp (11pt body, scaled to the backend's; titles at weight 800, headings 700, the large title 300), radii 4/6/12/18, control heights 24/34/42 and GNOME's spacing. |
| `Theme::aluminium()` | `"Aluminium"` | Aluminium's own look on every platform: `DesignKit::aluminium().build()`. |

`Theme::system()` asks the running core's `PlatformMetrics::platform()`
which preset to use (`MacOS` → `macos()`, `Windows` → `fluent()`, `Linux`
→ `adwaita()`) and takes the backend's `layout_metrics()` when it reports
some. Inside a computed theme (`ThemeSource::computed`) it uses the
backend of the window the theme was put in place for, even when a signal
written outside the core re-evaluates it. Outside a running core (in a
unit test, say) it falls back to the compile target. The headless backend's `DefaultMetrics` reports macOS, so
every headless golden sees `Theme::macos()` on every host. To test another
platform, use its preset directly, or a `PlatformMetrics` that reports it:

```rust
let gnome = Theme::adwaita();
let windows = Theme::for_platform(Platform::Windows);   // same as Theme::fluent()
```

Each preset's `layout` and `idiom` are its platform's
(`LayoutMetrics::macos()`/`::windows()`/`::gnome()`, `Idiom::…`), and both
can still be replaced:

```rust
let theme = Theme::macos()
    .with_layout(LayoutMetrics::gnome())
    .with_idiom(Idiom::gnome());
```

A kit may restyle anything, but the idiom's behavioural fields
(`button_order`, `menu_placement`, `settings_presentation`) should follow
the platform: a branded app on macOS still puts its default button on the
right (`DESIGN_SYSTEM.md` §2.4).

A kit-built theme (`Theme::aluminium()`, any `DesignKit::build()`) takes
its idiom from the platform it runs on, for the same reason.

Edit a theme by changing its public fields, or with the helpers:

```rust
use aluminium::theme::{ColorToken, ControlStyle, Theme};

let brand = Theme::aluminium()
    .with_name("Brand")
    .with_color(ColorToken::Accent, Color::adaptive(Rgba::rgb(214, 51, 108), Rgba::rgb(255, 120, 160)))
    .with_control_style(ControlStyle::Auto);
```

## Colours

Every builder method that takes a colour accepts `impl Into<Color>`:
`Text::color` and `dynamic_color`, `Surface::background`,
`dynamic_background` and `border_color`, and `Image::tint`.

```rust
pub enum Color {
    Rgba(Rgba),                      // a fixed sRGB colour
    Token(ColorToken),               // resolved through the current theme
    System(SystemColor),             // the platform's own dynamic colour
    Adaptive { light: Rgba, dark: Rgba },
}
```

`Rgba`, `SystemColor` and `ColorToken` convert into `Color`, so existing
`Rgba` call sites compile unchanged.

### Colour tokens

| Group | Tokens |
|---|---|
| Text | `Label`, `SecondaryLabel`, `TertiaryLabel`, `Placeholder`, `Link` |
| Accent | `Accent`, `OnAccent`, `FocusRing` |
| Selection | `SelectedBackground`, `SelectedLabel` |
| Surfaces | `WindowBackground`, `ControlBackground`, `ElevatedBackground`, `GroupBackground`, `SidebarBackground`, `Scrim` |
| Lines | `Separator`, `Border`, `StrongBorder` |
| Fills | `FillHover`, `FillPressed`, `FillDisabled` |
| Status | `Danger`, `Warning`, `Success`, `Info`, and a tinted surface for each: `DangerBackground`, `WarningBackground`, `SuccessBackground`, `InfoBackground` |

`ColorToken::ALL` lists them in this order. Every token from before
WS-9 Phase C keeps its name and meaning.

How each kind reaches the backend:

| Colour | Becomes | Updates |
|---|---|---|
| `Rgba` | a static prop, `ColorValue::Rgba` | never |
| `System` | a static prop, `ColorValue::System` | by the backend, natively (on backends that declare `Capabilities::system_colors`; others use static placeholders) |
| `Token` | a reactive prop resolved by the core | when the theme changes, and on an appearance flip if the token's value is adaptive |
| `Adaptive` | a reactive prop resolved by the core | when the window's appearance flips |

A token may alias another token (`palette.focus_ring = ColorToken::Accent.into()`).
Chains longer than `MAX_TOKEN_ALIASES`, which includes cycles, resolve to
the token's `Theme::macos()` colour.

Theme and appearance changes patch widgets with `SetProp` only: no widget
is created or destroyed, and nothing is laid out again unless a font
changes. A reactive colour reads the window's appearance only when its
resolved value depends on it, so a system colour never re-fires on a flip.

To resolve a colour yourself, use a `ThemeHandle` (below),
`theme.resolve(color, appearance)` (standard contrast), or
`theme.resolve_with(color, appearance, increase_contrast)`.

## Contrast

`theme.contrast` chooses which palette a token resolves through:

| `Contrast` | Resolves through |
|---|---|
| `Standard` | `colors` only |
| `High` | `high_contrast` first, then `colors` |
| `System` (default) | `High` while the platform's increase-contrast setting (`Environment::increase_contrast`) is on, else `Standard` |

`high_contrast` is sparse: a token with no override uses its standard
colour. `theme.with_high_contrast_color(token, color)` sets one;
`theme.with_color(token, color)` replaces the standard colour and drops
that token's override, so an app that sets a colour sees it at every
contrast. Switching contrast patches `SetProp` only, and a token whose
value is the same at both contrasts does not re-fire.

### Checking a theme

`theme.contrast_report(platform)` checks every foreground/background pair
in `CONTRAST_PAIRS` (label on window, on-accent on accent, focus ring on
window, …) in light and dark, at standard and high contrast. System
colours are measured with the platform's reference values
(`reference_system_color`). The thresholds follow `DESIGN_SYSTEM.md` §9.1,
by the pair's `ContrastClass`: 4.5:1 for text at body size, 3:1 only for
large text and non-text UI.

| Class | Standard | High |
|---|---|---|
| `Text` | 4.5:1 | 7:1 |
| `SecondaryText` (secondary labels, links) | 4.5:1 | 4.5:1 |
| `TextOnFill` (text on accent and selection) | 4.5:1 | 4.5:1 |
| `LargeText` (18pt, or 14pt bold, and up) | 3:1 | 4.5:1 |
| `Graphic` (focus ring, strong border, status glyphs) | 3:1 | 3:1 |

`Warning` is exempt as a foreground (every platform's own warning colour
is below 3:1 on white), but text on `WarningBackground` is checked.

The report has two lists. `issues` are failures. `native_exceptions` are
pairs below their minimum that a platform preset keeps on purpose, because
it mirrors the platform's own colours, so an app that looks native has
exactly the native contrast. Each is a documented `NativeException`
(`kit::NATIVE_EXCEPTIONS`) with its reason:

| Platform | Pair | Native value |
|---|---|---|
| macOS | `SecondaryLabel` on the window, control and group backgrounds | `secondaryLabelColor`, 3.8–4.0:1 in light |
| macOS | `Link` on `WindowBackground` | `linkColor`, 4.45:1 in light |
| macOS | `OnAccent` on `Accent` | white on system blue, 4.0:1 light, 3.65:1 dark |
| Linux | `SecondaryLabel` on the window, control and group backgrounds | `.dim-label`, 3.2:1 in light |
| Linux | `OnAccent` on `Accent` | white on `accent_bg_color` (#3584E4), 3.77:1 |

An exception applies only to that platform's own preset
(`theme.native_palette == Some(platform)`) and only while both colours of
the pair are still the preset's. Edit the pair, check the preset against
another platform, or build a kit (even one with `Accent::System` and the
very same colours) and it is a failure. `theme.contrast_issues(platform)`
returns the failures alone. Every built-in theme has no failures in light,
dark and high contrast; Fluent and both built-in kits need no exceptions.

## Design kits

A `DesignKit` describes a look in a dozen parameters instead of 30 colours
and a hundred metrics, and `build()` turns it into a full `Theme`:

```rust
use aluminium::theme::kit::{DesignKit, Neutral, RadiusScale, TypeRamp};

let brand = DesignKit::new("Brand")
    .accent(Rgba::rgb(214, 51, 108))
    .neutral(Neutral::tinted(350.0, 0.01))
    .radius(RadiusScale::rounded(6.0))
    .control_height(28.0)
    .build();
```

| Parameter | Type | Drives |
|---|---|---|
| `accent` | `Accent::System` or `Accent::Seed(Rgba)` | `Accent`, `OnAccent`, `Link`, `FocusRing`, `SelectedBackground`, `SelectedLabel`. `System` maps them to the platform's accent system colours. |
| `neutral` | `Neutral { hue, chroma, contrast }` | Every label, surface, line and fill, from one OKLCH ramp per appearance. `Neutral::gray()` is untinted. `contrast` (0–1) spreads the ramp. |
| `status` | `StatusColors` | `Danger`, `Warning`, `Success`, `Info` and their backgrounds. A `None` uses the kit's default hue. |
| `radius` | `RadiusScale { base, style }` | The six radii: `small`, `medium`, `large` and `xl` are ½, 1, 2 and 3 × `base` (`Sharp` makes them 0; `Pill` makes `medium`, the controls' radius, full). |
| `density` | `Compact`, `Regular`, `Comfortable` or `Factor(f)` | Multiplies the spacing scale, `LayoutMetrics` and control heights. |
| `type_scale` | `TypeRamp { family, base, ratio, regular, emphasis, … }` | Every text role: sizes step by `ratio` from `base`; line height is the size plus 40% (between 3 and 6pt). |
| `control_height` | `f32` | Regular control height; small and large are 0.8× and 1.2×. |
| `fit_hit_target` | `bool` | Raise the regular control height to the platform's minimum hit target (off by default). |
| `elevation` | `Flat`, `Shadow` or `Tinted` | `Elevations`. |
| `stroke` | `Stroke { width, contrast }` | Stroke widths, and the opacity of `Separator` and `Border`. |
| `motion` | `MotionStyle { speed, easing }` | Durations (divided by `speed`) and easing. |
| `focus_ring` | `FocusRing { width, offset, color, style }` | Focus ring metrics and `FocusRingStyle` (`Outline`, Fluent's `TwoTone`, `Inset`), and its colour when set (else the accent). |
| `contrast` | `Contrast` | The built theme's `contrast`. |

The kit works in OKLCH, so lightness steps look even across hues. It
samples continuous ramps rather than fixed reference steps: each token
sits where its contrast target lands on the ramp. Colours
are chosen by contrast rather than copied: `OnAccent` is white or near
black, whichever reads better on the accent, and each label is pushed away
from every surface it sits on until it passes its contrast class. The
high-contrast layer is generated the same way at the stricter thresholds,
and holds only the tokens that differ. As a result, a kit with parameters
in range and a seed accent builds a theme with no contrast failures. A kit
with `Accent::System` is checked against the platform's reference accent
with white text on it, and can fail: the protocol has no system colour for
text on the accent yet, so on a platform whose accent is light (Windows'
high-contrast themes, 1.46:1) `validate()` reports the pair. Kits never
claim native exceptions.

The built theme's `layout.min_hit_target` is the platform's minimum
(20pt on macOS, 32 on Windows, 34 on GNOME), never the kit's own smallest
control.

`build()` never panics. A parameter out of range (a negative radius, a NaN
ratio, a font weight outside 1–1000) is clamped. `validate()` reports what
`build()` would do, for the platform the app runs on
(`validate_for(platform)` names one):

```rust
for warning in kit.validate() {
    match warning {
        KitWarning::Parameter { name, value, used } => { /* clamped */ }
        KitWarning::HitTarget { control_height, minimum, .. } => { /* controls too short */ }
        KitWarning::Contrast(issue) => eprintln!("{issue}"),   // "Label on WindowBackground (Dark) is 3.90:1, below 4.5:1"
        _ => {}
    }
}
```

A kit with `fit_hit_target` raises its regular control to the minimum of
the platform it is built for instead. `DesignKit::aluminium()` sets it: its
controls are 30pt on macOS, 32 on Windows and 34 on GNOME, so it validates
everywhere. `build()` builds for the platform the app runs on;
`build_for(platform)` names one.

Built-in kits:

* **`DesignKit::aluminium()`** — accent `#3A5AD8`, a cool neutral
  (hue 275, chroma 0.008), 8pt radius, 14pt body at ratio 1.2, 30pt
  controls (raised to Windows' 32 and GNOME's 34 hit targets). `Theme::aluminium()` is its `build()`.
* **`DesignKit::fluent()`** — Fluent's shape as a kit: accent `#0078D4`,
  4pt radius, 14pt body at ratio 1.25, 32pt controls, a 2pt focus ring at
  1pt offset, Fluent easing. Use it as a starting point for a branded
  Fluent look. `Theme::fluent()` is the hand-tuned preset that uses system
  colours.

### Kits as files

With the `wire` feature, a kit loads from and saves to TOML. Every field is
optional; missing ones take `DesignKit::new`'s defaults:

```toml
name = "Brand"
accent = "#D6336C"        # or "system"
contrast = "system"       # "standard" | "high" | "system"
density = "regular"

[neutral]
hue = 350.0
chroma = 0.01

[radius]
base = 6.0
style = "rounded"         # "sharp" | "rounded" | "pill"

[type_scale]
base = 15.0
ratio = 1.25
```

```rust
let kit = DesignKit::from_toml(&std::fs::read_to_string("brand.toml")?)?;
let text = kit.to_toml()?;
```

A kit is also `serde`-serialisable for the wire protocol (colours are hex
strings, so the binary encoding round-trips).

### Switching kits

A theme switch, including from one kit to another, patches the existing
widgets: colours and fonts with `SetProp`, and geometry with `SetFrame`
where the new metrics change a size. No widget is created or destroyed.

## From tokens to component styles

A widget never stores a colour or a length copied from a theme. It stores
a token, and the token is resolved against the nearest theme when it is
mounted and whenever that theme changes:

```
DesignKit ──build()──▶ Theme ──────────────▶ ThemeScope / App::theme
                        │ colors / high_contrast   (ColorToken)
                        │ metrics / layout         (MetricToken, Space)
                        │ type_scale               (TextRole)
                        └ components ──▶ StateStyle { background: ColorToken::Accent,
                                                      radius: MetricToken::RadiusMedium, … }
                                              │
                          resolve(theme, appearance, contrast)
                                              ▼
                                   ColorValue / f32 ──▶ SetProp / SetFrame
```

* **Colours.** `Color::Token(t)` looks `t` up in `high_contrast` (when
  contrast is high), then in `colors`. The result may itself be a token
  (an alias), a system colour (passed to the backend, which tracks the
  platform), an adaptive pair (picked by the window's appearance) or a
  fixed colour.
* **Lengths.** `Length::Metric(MetricToken::RadiusMedium)` reads
  `theme.metrics.radius.medium`; `Space::Control` reads
  `theme.layout.control`. Editing the metric moves every component and
  layout that refers to it.
* **Text.** `TextRole::Body` reads `theme.type_scale.body`, scaled to the
  platform body font when the scale is `relative_to_platform_body`.
* **Component styles.** `theme.components` holds a `ComponentStyle` per
  control, written in those tokens, with a style per `ControlState`. The
  themed control tier (WS-2 Phase B) resolves the state's style and sends
  the result. Because the table refers to tokens, a kit never touches it:
  changing the kit's accent restyles every prominent button, and changing
  its radius restyles every field.

## Giving an app a theme

```rust
let theme = signal(Theme::aluminium());

App::new()
    .window(Window::new("Main", move || ui(theme)))
    .theme(theme)          // before or after the windows
    .run()
```

`App::theme` accepts a `Theme`, a `Signal<Theme>`, a `Memo<Theme>`, or
`ThemeSource::computed(|| …)` (evaluated where the theme is read; wrap it
in a `Memo` to share one evaluation). Inside a computed theme, `use_theme()`
is the theme *around* it, so it can derive from it:
`ThemeSource::computed(|| use_theme().get().with_name("Mine"))`. With a signal,
`theme.set(Theme::system())` re-themes every window. An app with no theme
uses `Theme::system()`. The theme belongs to the app, so every window
reads it whether it was added before or after `.theme(..)`; if `App::theme`
is called more than once, the last call wins.

## Theming a subtree

`ThemeScope` gives part of the tree a different theme:

```rust
// Replace the theme for a pane.
ThemeScope::new(Theme::aluminium(), inspector())

// Change part of the enclosing theme. `f` re-runs when the enclosing
// theme changes, so the pane keeps following the app for everything else.
ThemeScope::modify(|t| t.colors.accent = Rgba::rgb(0, 128, 96).into(), sidebar())

// Change the default control tier for a subtree.
ThemeScope::control_style(ControlStyle::Themed, toolbar())
```

The scope applies to everything inside it, including views a `Dyn` inside
it rebuilds later, and a scope that is itself rebuilt by an outer `Dyn`.

A scope adds no node to the tree: the child is laid out exactly as it
would be without the scope (percentage sizes, a divider's stretch, flex
growth and alignment all resolve against the real parent). When it is
mounted, the scope opens a reactive scope of its own under the part of the
tree mounting it, provides its theme there and mounts the child inside it,
so everything the child sets up at mount (reactive props, `Dyn` and keyed
rebuilds, reactive `hidden`) resolves through the scope's theme and is
disposed with that part of the tree.

### Build-time reads

The child of `ThemeScope::new(theme, child)` is built *before* the scope
exists. That is fine for colours, text roles and everything else that is
a reactive prop: those look the theme up when they are mounted, inside the
scope. Code that reads the theme *while building* — calling `use_theme()`
or `use_control_style()` directly — sees the theme where it runs. Build
such a child inside the scope with a closure:

```rust
ThemeScope::new_with(Theme::aluminium(), || {
    let theme = use_theme();          // the scope's theme
    Text::new(theme.get().name.to_string())
})
ThemeScope::modify_with(|t| t.control_style = ControlStyle::Themed, || toolbar())
```

A `_with` closure runs when the scope is mounted, inside it: effects it
creates belong to the scope (they resolve its theme on every run and are
disposed with the part of the tree the scope is mounted in), and inside a
`Dyn` it runs as part of that `Dyn`'s rebuild. A scope finds the theme
around it (what `modify` edits) at the same moment, so nested scopes follow
each other however they are built.

## Reading the theme

`use_theme()` returns a `ThemeHandle` for the nearest theme: the innermost
`ThemeScope`, else the app's theme, else `Theme::system()`. Call it while
building and keep the handle; reads through it are reactive inside effects
and dynamic props:

```rust
let theme = use_theme();
Text::dynamic(move || format!("Theme: {}", theme.with(|t| t.name.clone())))
```

| Method | Returns |
|---|---|
| `with(|t| …)` / `get()` | the theme, tracked |
| `resolve(color)` | the protocol `ColorValue`, tracked (appearance only when needed) |
| `appearance()` | the window's effective appearance, tracked |
| `type_style(role)` | the role's font, scaled to the platform body when the scale asks |

`use_control_style()` is shorthand for the nearest theme's `control_style`.

Context, more generally, is available to any code through
`aluminium::reactive::{provide_context, use_context}`: values are stored on
reactive scopes and found through the parent chain, and an effect resolves
context from the scope that owns it on every run.

## Text roles

```rust
Text::new("Settings").text_style(TextRole::Title2)
```

`text_style` takes the role's size, weight and family from the theme. It is
reactive: switching to a theme with a different type scale re-measures and
re-lays out the label in place. It is named `text_style` because every
builder's `style` already replaces the whole layout `Style`.

The protocol has only regular and bold, so semibold and heavier weights
render bold. A `TypeStyle`'s line height is carried for the themed tier;
native labels use the platform line height.

`TypeScale::relative_to_platform_body` scales every role by
`platform body size / scale body size`. The platform presets set it, so
`Theme::macos()`'s 13pt-based scale starts from whatever
`PlatformMetrics::body_font()` the backend reports; kit-built themes
(including `Theme::aluminium()`) do not unless the kit's `TypeRamp` asks.

## Override order

Every builder setter follows one rule: **the last call wins**. A later
setter of the same property overrides an earlier one whether either is
static, a theme token or dynamic, and the earlier one stays overridden when
the theme or appearance changes:

```rust
Text::new("a").color(ColorToken::Accent).color(Rgba::rgb(200, 0, 0))   // red
Text::new("b").color(Rgba::rgb(200, 0, 0)).color(ColorToken::Accent)   // accent
Text::new("c").text_style(TextRole::Title1).font_size(30.0)            // 30pt, Title1 weight
Text::new("d").font_size(9.0).text_style(TextRole::Body)               // Body size
Surface::new().dynamic_background(f).background(ColorToken::ControlBackground)
```

`text_style` sets size, weight and family, so a later `font_size`
overrides only the size; the role's weight still follows the theme.

Spacing follows the same rule: `.gap(Space::Control).gap(8.0)` is 8pt,
`.gap(8.0).gap(Space::Control)` follows the theme, and `.style(..)`
replaces both.

## Not yet

* **Themed controls.** `ControlStyle`, `Components` and `ThemeMetrics` are
  data only until WS-2 Phase B adds the themed tier and tier dispatch.
* **System colours for every token.** The protocol's `SystemColor` has no
  variants yet for fills, status colours, selection text or text on
  accent, so the presets use adaptive pairs for those.
* **Contrast from every backend.** `Contrast::System` follows
  `Environment::increase_contrast`; a backend that never reports it stays
  at standard contrast.
* **TypeScript.** The TS API has no theming yet.
