# Theming

Aluminium is native-first: controls are the platform's own, and the theme
changes only what a platform lets an app change without the control
ceasing to look native — label and surface colours, text roles, accent.
The theme is also the data the themed control tier (design review §3.1,
WS-2 Phase B) is drawn from.

This page covers the theme engine as it stands after WS-2 Phase A: tokens,
how a theme reaches the tree, how colours resolve, and text roles. Try it
live with `cargo run -p theme-rs`.

## Themes are data

A `Theme` (`aluminium::theme::Theme`) is plain data in seven groups, plus
the default control tier:

| Field | Type | Contents |
|---|---|---|
| `colors` | `Palette` | One `Color` per `ColorToken`: `Label`, `SecondaryLabel`, `TertiaryLabel`, `Accent`, `OnAccent`, `WindowBackground`, `ControlBackground`, `ElevatedBackground`, `Separator`, `FillHover`, `FillPressed`, `FillDisabled`, `FocusRing`, `Danger`, `Warning`, `Success`. |
| `type_scale` | `TypeScale` | One `TypeStyle` (family, size, weight, line height) per `TextRole`: `LargeTitle`, `Title1`–`Title3`, `Headline`, `Body`, `Callout`, `Footnote`, `Caption`. |
| `metrics` | `ThemeMetrics` | Spacing scale, corner radii, border width, control heights per `ControlSize`, focus ring width and offset. |
| `motion` | `Motion` | Short, medium and long durations and an easing curve. `motion.effective(reduce_motion)` collapses durations to zero. |
| `components` | `Components` | Per-control style tables for the themed tier: background, foreground, border, radius, padding and shadow for each `ControlState` (rest, hover, pressed, focused, disabled, selected), and each button variant. Non-rest states inherit from rest (`ComponentStyle::resolve`). Colours are usually `ColorToken`s and lengths `MetricToken`s (see below). |
| `control_style` | `ControlStyle` | `Auto`, `Native` or `Themed`: the tier controls use unless a control or a nearer scope chooses. |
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

Two presets:

* **`Theme::system()`** — the default. Every token with a platform system
  colour maps to it (`Label` → `SystemColor::Label`, `Accent` →
  `SystemColor::Accent`, …), so the backend resolves it and it follows
  the system's light/dark, accent and contrast settings. Tokens with no
  system colour in the protocol yet (`OnAccent`, the fills, `Danger`,
  `Warning`, `Success`) are adaptive light/dark pairs. The type scale is
  macOS's, scaled to the backend's body font (see [Text roles](#text-roles)).
* **`Theme::aluminium()`** — the same look on every platform: a light and a
  dark value for every token, and a fixed 14pt-body type scale.

Both presets currently carry `LayoutMetrics::macos()` and `Idiom::macos()`,
so the headless default does not depend on the host. WS-9 Phase C adds the
platform presets (`Theme::macos()`, `::fluent()`, `::adwaita()`) and makes
`Theme::system()` choose one from `PlatformMetrics::platform()`. Until
then, test another platform's spacing or idiom by setting the fields:

```rust
let gnome = Theme::system()
    .with_layout(LayoutMetrics::gnome())
    .with_idiom(Idiom::gnome());
```

A kit may restyle anything, but the idiom's behavioural fields
(`button_order`, `menu_placement`, `settings_presentation`) should follow
the platform: a branded app on macOS still puts its default button on the
right (`DESIGN_SYSTEM.md` §2.4).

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

How each kind reaches the backend:

| Colour | Becomes | Updates |
|---|---|---|
| `Rgba` | a static prop, `ColorValue::Rgba` | never |
| `System` | a static prop, `ColorValue::System` | by the backend, natively (on backends that declare `Capabilities::system_colors`; others use static placeholders) |
| `Token` | a reactive prop resolved by the core | when the theme changes, and on an appearance flip if the token's value is adaptive |
| `Adaptive` | a reactive prop resolved by the core | when the window's appearance flips |

A token may alias another token (`palette.focus_ring = ColorToken::Accent.into()`).
Chains longer than `MAX_TOKEN_ALIASES`, which includes cycles, resolve to
the token's `Theme::system()` colour.

Theme and appearance changes patch widgets with `SetProp` only: no widget
is created or destroyed, and nothing is laid out again unless a font
changes. A reactive colour reads the window's appearance only when its
resolved value depends on it, so a system colour never re-fires on a flip.

To resolve a colour yourself, use a `ThemeHandle` (below) or
`theme.resolve(color, appearance)`.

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
`platform body size / scale body size`. `Theme::system()` sets it, so its
macOS 13pt-based scale starts from whatever `PlatformMetrics::body_font()`
the backend reports; `Theme::aluminium()` does not.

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
  variants yet for fills, status colours or text on accent, so the system
  theme uses adaptive pairs for those.
* **TypeScript.** The TS API has no theming yet.
