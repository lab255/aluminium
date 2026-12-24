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
| `type_scale` | `TypeScale` | One `TypeStyle` (family, size, weight, line height, figures) per `TextRole`: `LargeTitle`, `Title1`–`Title3`, `Headline`, `Body`, `Callout`, `Footnote`, `Caption`; and the families the roles draw in (`fonts: FontSlots`, the system font by default; [FONTS.md](FONTS.md)). |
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

### Where the preset values come from

The platform presets' values (WS-9 Phase D, `docs/design/WAVE4B.md`
§2.3–2.5) are taken from each platform's published design sources;
`theme/defaults_tests.rs` asserts every one of them.

| Preset | Sources | Notes |
|---|---|---|
| `macos()` | Apple's Human Interface Guidelines (the macOS typography table and layout guidance), AppKit's `NSFont.TextStyle` and `NSColor` semantics | Colours are system colours wherever AppKit has one. Group radius 10, grouped-form rows 36pt and `GroupBorder` at 6% black (6% white in dark) are recalled values still to be confirmed against native captures (WAVE4B marks them *confirm*). |
| `fluent()` | WinUI 3 theme resources (`Common_themeresources_any.xaml`: colour and type ramps), WinUI Gallery's design pages, the Windows Community Toolkit `SettingsCard` for settings geometry | `AccentText` is the system link colour; `OnAccent` is `SystemColor::TextOnAccent` (WinUI's `TextOnAccentFillColorPrimary`). |
| `adwaita()` | The libadwaita 1.5 stylesheet (`_colors.scss`, `_common.scss`, `_lists.scss`; the defaults of `AdwPreferencesPage`, `AdwActionRow`, `AdwNavigationSplitView`), the GNOME HIG | `AccentText` is the desktop's link colour (`accent_color`), not the accent fill. |

### Window backgrounds

`theme.window_background` decides who paints the window. The presets
leave it `None`: the platform paints its own window background. Every
kit sets `Some(Color::Token(WindowBackground))`, so a kit owns the whole
window, not just the widgets in it. The core sends the resolved colour
to each window created with `WindowBackground::Default` and follows
theme and appearance changes with `Mutation::SetWindowBackground`; a
window the app gave its own background keeps it. Backends opt in with
`Capabilities::window_background_updates` (see `BACKEND_CONTRACT.md`,
"Window backgrounds"); without it a kit's window keeps the platform's
background.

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
| Accent | `Accent`, `OnAccent`, `FocusRing`, `AccentText` |
| Selection | `SelectedBackground`, `SelectedLabel` |
| Surfaces | `WindowBackground`, `ControlBackground`, `ElevatedBackground`, `GroupBackground`, `SidebarBackground`, `Scrim` |
| Lines | `Separator`, `Border`, `StrongBorder`, `GroupBorder` |
| Fills | `FillHover`, `FillPressed`, `FillDisabled` |
| Status | `Danger`, `Warning`, `Success`, `Info`, and a tinted surface for each: `DangerBackground`, `WarningBackground`, `SuccessBackground`, `InfoBackground` |

`ColorToken::ALL` lists them in their declaration order, with the WS-9
Phase D additions `AccentText` and `GroupBorder` last. Every token from
before WS-9 Phase C keeps its name and meaning.

**Fill and text are different colours.** `Accent` is a fill and a graphic:
it reaches 3:1 against the window, enough for a button's background, a
slider's track or a selection, not for text. `AccentText` is the accent as
text or a glyph on the window, control and group backgrounds, at 4.5:1:
accent-coloured labels, borderless and link-style buttons, a selected
tab's title. Every platform's design system makes the same split (macOS's
`controlAccentColor` and its text use, WinUI's `AccentTextFillColor`,
libadwaita's `accent_bg_color` and `accent_color`). Use `Accent` for
anything filled and `AccentText` for anything read.

`GroupBorder` is the hairline around a group, card or boxed list, and may
be fully transparent (Adwaita's dark groups have none).
`MetricToken::RadiusGroup` (`theme.metrics.radius_group`) is a group's
corner radius.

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
| `High` | `high_contrast` first, then `colors` (the Windows preset: only while a contrast theme is active, see below) |
| `System` (default) | `High` while the platform's increase-contrast setting (`Environment::increase_contrast`) is on, else `Standard` |

Apps should normally leave contrast at `System`, the default, which
follows the user's platform setting. `Standard` and `High` are typed
overrides. An explicit `Standard` opts out of the platform's contrast
setting: even under a Windows contrast theme the Fluent preset keeps its
standard colours (its tokens that are system colours, such as `Label`,
still take the contrast theme's values).

**The Windows preset and `High`.** The Fluent preset's high-contrast
colours are a Windows contrast theme's system colours (`Window`,
`WindowText`, `Highlight`, `HighlightText`, …). Without a contrast theme
those are the user's ordinary colours: the selection would become the
solid accent shade, 4.53:1 where the standard selection gives 14.48:1. So
for that preset `High` applies its high-contrast colours only while the
platform reports a contrast theme (`Environment::increase_contrast`), and
resolves the standard colours otherwise: an app that asks for more contrast
never gets less. `theme.resolve` (no contrast theme) and `ThemeHandle`
both follow this rule, and so does `theme.resolve_with(color, appearance,
increase_contrast)`. Every other theme, including the design kits on
Windows, applies its `High` overrides unconditionally.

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
| macOS | `OnAccent` on `Accent` | `SystemColor::TextOnAccent` (white) on system blue, 4.0:1 light, 3.65:1 dark |
| macOS | `AccentText` on the window, control and group backgrounds | `controlAccentColor` as text: 3.4, 4.0 and 3.1:1 in light; 3.5 and 3.0:1 in dark |
| Linux | `SecondaryLabel` on the window, control and group backgrounds | `.dim-label`, 3.2:1 in light |
| Linux | `OnAccent` on `Accent` | white on `accent_bg_color` (#3584E4), 3.77:1 |

An exception applies only to that platform's own preset
(`theme.native_palette == Some(platform)`) and only while both colours of
the pair are still the preset's. Edit the pair, check the preset against
another platform, or build a kit (even one with `Accent::System` and the
very same colours) and it is a failure. `theme.contrast_issues(platform)`
returns the failures alone. Every built-in theme has no failures in light,
dark and high contrast; Fluent and the built-in kits need no exceptions.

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
| `accent` | `Accent::System` or `Accent::Seed(Rgba)` | `Accent`, `OnAccent`, `Link`, `AccentText`, `FocusRing`, `SelectedBackground`, `SelectedLabel`. `System` maps them to the platform's accent system colours (`AccentText` to the accent on macOS and to the link colour elsewhere, as the presets do). |
| `neutral` | `Neutral { hue, chroma, contrast }` | Every label, surface, line and fill, from one OKLCH ramp per appearance. `Neutral::gray()` is untinted. `contrast` (0–1) spreads the ramp. |
| `status` | `StatusColors` | `Danger`, `Warning`, `Success`, `Info` and their backgrounds. A `None` uses the kit's default hue. |
| `radius` | `RadiusScale { base, style }` | The radii: `small`, `medium`, `large` and `xl` are ½, 1, 2 and 3 × `base`, and `radius_group` 1½ × `base`, rounded to a half point (`Sharp` makes them 0; `Pill` makes `medium`, the controls' radius, full). |
| `density` | `Compact`, `Regular`, `Comfortable` or `Factor(f)` | Multiplies the spacing scale, `LayoutMetrics` and control heights. |
| `type_scale` | `TypeRamp { family, base, ratio, regular, emphasis, … }` | Every text role: sizes step by `ratio` from `base`; line height is the size plus 40% (between 3 and 6pt). |
| `control_height` | `f32` | Regular control height; small and large are 0.8× and 1.2×. |
| `fit_hit_target` | `bool` | Raise the regular control height to the platform's minimum hit target (off by default). |
| `elevation` | `Flat`, `Shadow` or `Tinted` | `Elevations`. |
| `stroke` | `Stroke { width, contrast }` | Stroke widths, and the opacity of `Separator`, `GroupBorder` and `Border`. |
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
and holds only the tokens that differ. Every label token (the tertiary
label and placeholder included), `Link` and `AccentText` reaches 4.5:1 on
every background a label sits on: window, control, elevated, group and
sidebar. (The [next section](#text-in-every-state) adds hover, press and
selection.) As a result, a kit with parameters in range and a seed accent
builds a theme with no contrast failures, and passes the testkit's layout
`contrast` check, which holds every enabled label to body-text contrast. A kit
with `Accent::System` is checked against the platform's reference accent
with white text on it, and can fail: the protocol has no system colour for
text on the accent yet, so on a platform whose accent is light (Windows'
high-contrast themes, 1.46:1) `validate()` reports the pair. Kits never
claim native exceptions.

### Text in every state

A hovered, pressed or selected part draws a wash over its surface, and text
that passes at rest can fail on it. So a kit solves its text against those
surfaces too. On the five backgrounds and the fills of the raised, overlay
and dialog levels, at rest, under `FillHover` and under `FillPressed`:

| Token | Also solved on | Standard | High |
|---|---|---|---|
| `SecondaryLabel` | the same surfaces under an accent tint (a soft selection); at high contrast in light appearance, under 20% of `Label` (a trough) | 4.5:1 | 7:1 |
| `AccentText`, `Link` | | 4.5:1 | 7:1 |
| `Danger`, `Warning`, `Success`, `Info` | their own `…Background`, in the same three states | 4.5:1 | 7:1 |
| `OnAccent` on `Accent`, `SelectedLabel` on `SelectedBackground` | solid fills, with no wash over them | 4.5:1 | 7:1 |

* `TertiaryLabel` and `Placeholder` are solved at rest only: they are for
  disabled text and for hints in an empty field. Do not put them on a part
  that takes a hover or pressed wash.
* The accent tint is at most 12% of `Accent` in light appearance and 16% in
  dark, and weaker (down to 6%) where the text would otherwise move far from
  its resting colour. There is no token for it. If you draw your own, 6% is
  the strength every kit is tested at. `AccentText` is not solved on a tint.
* The washes have the same strength at both contrasts: `FillHover` 5% (6% in
  dark) and `FillPressed` 8% (10%). A stronger wash at high contrast would
  take back the contrast the person asked for. The empty track of a kit's
  slider, progress bar and switch is therefore filled with `Separator`, which
  does get stronger.
* At high contrast the accent moves and its label stays. The exception is a
  dark label on a light accent in light appearance, where a 7:1 accent would
  fall below 3:1 against the window. There the label turns white and the
  accent darkens.
* An on switch's knob and a selected radio button's dot are white. At high
  contrast, where white would be under 3:1 on the lighter accent (in dark
  appearance), they take `OnAccent` instead.
* **Known limit:** the selected row of a list without focus is drawn with
  `FillPressed`, so at high contrast its fill is visible but well under 3:1
  against the list (1.2:1 to 1.3:1 in the house kit). No fill can do better and
  stay a wash: 3:1 against the surface and 7:1 under the text multiply to
  21:1, the whole range from black to white, and no kit's surfaces span it.
  It would take an edge that only high contrast draws. The row's selected
  state still reaches accessibility, and the row takes the solid accent when
  the list has focus.
* A status colour is text: `Danger` is the colour of an error message or a
  bordered destructive button, not of a solid fill. The one solid status fill
  is a prominent destructive button, and a kit gives it a red of its own in
  `components.button.destructive`, with the text on it: white in light
  appearance, near-black in dark. At high contrast that red moves only until
  the text reaches 7:1. `with_color(ColorToken::Danger, ..)` replaces the fill
  too. A platform preset fills the button with its `Danger`.

All of this applies to themes built from a kit, and to what Aluminium draws:
the themed tier and the composed components. The platform presets are not
changed by it, and a native control draws its own hover, press and selection
in any theme. With `Accent::System` the platform also decides the accent,
its label, `Link` and `AccentText`, at either contrast.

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

Built-in kits (`docs/design/WAVE4B.md` §2.6). Each paints its window
(`window_background`) and lays out on the kit's 4pt grid: margins 24
(block 24), related 4, control 8, group 24, section header 8, inset 12×8,
rows 32/36/44, grouped-form rows 44, sidebar rows 32, all times density.

| Kit | Accent | Neutral (hue, chroma, contrast) | Radius (group) | Density | Type (base, ratio, weights) | Controls | Elevation | Stroke (width, contrast) | Focus ring (width, offset) |
|---|---|---|---|---|---|---|---|---|---|
| `aluminium()` — the house style | `#3A5AD8` cobalt | 250, 0.012, 0.55 | rounded 8 (12) | Regular | 14, 1.2, 400/600 | 30 (fit to hit target) | Shadow | 1, 0.5 | 2, 2 |
| `graphite()` — a dense professional tool | `#1F9E8F` teal | 250, 0.004, 0.8 | rounded 3 (4.5) | Compact | 12, 1.15, 400/600 | 26 | Flat | 1, 0.8 | 2, 0 |
| `sorbet()` — a friendly consumer app | `#E8590C` tangerine | 55, 0.015, 0.4 | pill 12 (18) | Comfortable | 15, 1.25, 400/700 | 34 | Shadow | 1, 0.3 | 3, 2 |
| `paper()` — reading and writing | `#B3261E` ink red | 85, 0.012, 1.0 | sharp (0) | Regular | 14, 1.333, 400/700 | 30 | Tinted | 1, 1.0 | 2, 2 |

`Theme::aluminium()` is `DesignKit::aluminium().build()`; the others are
reached through `DesignKit::graphite().build()` and so on.

* **`DesignKit::fluent()`** — Fluent's shape as a kit: accent `#0078D4`,
  4pt radius, 14pt body at ratio 1.25, 32pt controls, a 2pt focus ring at
  1pt offset, Fluent easing. Use it as a starting point for a branded
  Fluent look. `Theme::fluent()` is the hand-tuned preset that uses system
  colours.

### Kept builds

A build is a pure function of the kit and the platform, so builds are kept
(`BuildCache`). By default every built-in kit is built once per platform
for the life of the process, so `Theme::aluminium()` and a preset switch
cost a lookup and a copy after the first time; any other kit goes into a
most-recently-used list of 8, so a preview, `validate()` and
`Theme::contrast_report` of one kit share a single build. Kits are compared
with `==` (a kit with a NaN parameter is built every time, never kept). The
override, process-wide:

```rust
DesignKit::set_build_cache(BuildCache::Recent(32)); // keep more custom kits
DesignKit::set_build_cache(BuildCache::Recent(0));  // only the built-in kits
DesignKit::set_build_cache(BuildCache::Off);        // build every time, free all
```

A kept build always equals a fresh one; the policy changes only time and
memory (about 35 KB per kept theme).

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
  The table is boxed (`Box<Components>`), so a `Theme` stays under 1 KB
  however it is passed around; reads and edits go through the box
  (`theme.components.switch.rest.background = …`), a whole copy is
  `*theme.components`, and a whole replacement is
  `*theme.components = Components::standard()`.

### The terminal style

`theme.components.terminal` (`TerminalStyle`) gives a `CellGrid` its
colours: the background (the control background), the text (the label
colour), the cursor (the label colour as a block, with the window
background for the character under it), the focused and unfocused
selection (a list's selected row), and the 16 ANSI colours. The standard
style leaves the ANSI colours `None`, and `TerminalColors::terminal_colors`
solves each from its hue against the grid's background: it moves the
colour along its OKLCH lightness until it reads at 4.5:1, or 7:1 at high
contrast (black on a dark background and bright white on a light one keep
their seeds). So the palette reads in every preset, kit and appearance,
which `Theme::contrast_report` checks. A theme or a grid
(`.palette(TerminalPalette)`) that sets a colour gets it as given;
`.minimum_contrast(..)` on the grid then moves what the program sends.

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

Every preset draws its roles in the system font. A `TypeScale`'s `fonts`
(`FontSlots { text, mono }`, default `FontSlots::SYSTEM`) choose the
families its roles use: set `text` to a family the app bundles
(`FontFamily::named("Typable Sans")`, see [FONTS.md](FONTS.md)) to draw
the whole theme's text in it. A role's `TypeStyle` can also ask for
tabular figures (`with_figures(Figures::Tabular)`).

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
