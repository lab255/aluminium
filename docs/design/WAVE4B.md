# Wave 4b design pass: platform defaults, galleries and sample apps

Date: 2026-12-13 · Written against `main` at `3fb05a7` (tag `wave3-done`) plus #35.

The owner asked on 2026-12-13 for wave 4 to "include some widget galleries / sample applications + the design system defaults that make it look good". This document is the design for that. It has four parts:

1. a visual audit of what ships at `wave3-done`, per platform;
2. the values and rules behind **WS-9 Phase D, "Platform defaults"**;
3. buildable specs for **WS-11 Phase C**: the gallery, two showcases, the kit playground and one companion sample;
4. changes recommended to the phases already running in wave 4a.

The phase specifications themselves (goal, owned files, tasks, acceptance, dependencies) are in `DESIGN_REVIEW.md` §4, as always. They refer to the tables here by section number.

**How this was done.**

- All nine Rust examples were built once in debug and run natively on this Mac (Darwin 27.2.0), in light and dark. `theme-rs` was also run with each theme it offers, plus the Fluent and Adwaita presets and four kit variants. Each window was captured with `screencapture -l`. Windows were not key when captured, so traffic lights are grey.
- Dark mode and the theme choice were forced with a throwaway patch (an environment variable read in `Window::new` and in `theme-rs`), which was reverted. Nothing from it is committed.
- Windows and Linux captures are the `visual-windows-2025` and `visual-ubuntu-26.04` artifacts of the latest `main` CI run (48999531020): the gallery, the theme example and the settings scene. They show the client area only.
- Read: `theme/presets.rs`, `theme/layout.rs`, `theme/idiom.rs`, `theme/kit/**`, `theme/components.rs` (the container styles), the layout primitives' APIs, the headless gallery layout dump, the eleven wave 4a assignment files and the backlog.

**What was not done, and what is uncertain.**

- Nothing was run on a real Windows or GNOME desktop. Windows and Linux findings come from the CI captures: no window frame, no Mica, no libadwaita (WS-6D adds it), and DejaVu Sans in place of GNOME's font.
- Platform numbers in §2 are **recalled from each platform's published sources** (the HIG, the WinUI 3 theme resources and WinUI Gallery, the libadwaita 1.5 stylesheet). None was measured in this pass. Each table names its source. The values marked *confirm* are the ones I am least sure of; WS-9D's acceptance makes the backend metric tests and a side-by-side review confirm them.
- WS-10B had pushed no API when this was written (`ws/10b-shell` was still at its base commit). §3 is written against `DESIGN_REVIEW.md`'s WS-10 Phase B. Names will need a pass once the API is pushed.
- The four kit variants in §2.6 were spiked in `theme-rs` only, which still has literal radii and spacing, so the captures show colour and type but under-state radius and density.

---

## 1. Visual audit at `wave3-done`

### 1.1 Captures

All files are in `docs/design/screens/wave3/`.

| Subject | macOS (native, this Mac) | Windows (CI) | Linux (CI) |
|---|---|---|---|
| Gallery | [light](screens/wave3/gallery-light-macos.png) · [dark](screens/wave3/gallery-dark-macos.png) · [dark, Glass uncomposited](screens/wave3/gallery-dark-glass-macos.png) | [light](screens/wave3/gallery-light-windows.png) · [dark](screens/wave3/gallery-dark-windows.png) | [light](screens/wave3/gallery-light-linux.png) · [dark](screens/wave3/gallery-dark-linux.png) |
| Settings scene (testkit) | `tests/visual/baselines/macos-26/settings.light.png` | [light](screens/wave3/settings-light-windows.png) | [light](screens/wave3/settings-light-linux.png) |
| Theme, Aluminium kit | [light](screens/wave3/theme-aluminium-light-macos.png) · [dark](screens/wave3/theme-aluminium-dark-macos.png) | [light](screens/wave3/theme-light-windows.png) · [dark](screens/wave3/theme-dark-windows.png) | [light](screens/wave3/theme-light-linux.png) · [dark](screens/wave3/theme-dark-linux.png) |
| Theme, System | [light](screens/wave3/theme-system-light-macos.png) · [dark](screens/wave3/theme-system-dark-macos.png) | not captured in CI | not captured in CI |
| Theme, rose accent | [light](screens/wave3/theme-rose-light-macos.png) · [dark](screens/wave3/theme-rose-dark-macos.png) | | |
| Theme, Fluent preset on macOS | [light](screens/wave3/theme-fluent-preset-light-macos.png) · [dark](screens/wave3/theme-fluent-preset-dark-macos.png) | | |
| Theme, Adwaita preset on macOS | [light](screens/wave3/theme-adwaita-preset-light-macos.png) · [dark](screens/wave3/theme-adwaita-preset-dark-macos.png) | | |
| Theme, Fluent kit on macOS | [light](screens/wave3/theme-fluent-kit-light-macos.png) · [dark](screens/wave3/theme-fluent-kit-dark-macos.png) | | |
| Counter | [light](screens/wave3/counter-light-macos.png) · [dark](screens/wave3/counter-dark-macos.png) | | |
| Temperature | [light](screens/wave3/temperature-light-macos.png) · [dark](screens/wave3/temperature-dark-macos.png) | | |
| Colors | [light](screens/wave3/colors-light-macos.png) · [dark](screens/wave3/colors-dark-macos.png) | | |
| Calc | [light](screens/wave3/calc-light-macos.png) · [dark](screens/wave3/calc-dark-macos.png) | | |
| Tic-tac-toe | [light](screens/wave3/tictactoe-light-macos.png) · [dark](screens/wave3/tictactoe-dark-macos.png) | | |
| Todo | [light](screens/wave3/todo-light-macos.png) · [dark](screens/wave3/todo-dark-macos.png) | | |
| Crud | [light](screens/wave3/crud-light-macos.png) · [dark](screens/wave3/crud-dark-macos.png) | | |
| Kit spike (§2.6) | `kit-spike-{aluminium-proposed,graphite,sorbet,paper}-{light,dark}-macos.png` | | |

In the Fluent, Adwaita and kit-spike captures the theme picker's label reads "Aluminium, rose" because the spike selected themes outside the picker's list. The swatches and type are the named theme's.

CI captures only three scenes per platform, and the seven small examples are not among them. WS-11B and WS-7D add those scenes in wave 4a, so this audit judges Windows and Linux from the gallery, the settings scene and the theme example.

### 1.2 Across all three platforms

| ID | Finding | Evidence | Owner |
|---|---|---|---|
| X1 | **Nothing is grouped yet.** The gallery is still bold labels over loose controls in three ragged columns. `Form`, `Group`, `List` and `EmptyState` exist on `main` but no shipped example uses them. | every gallery capture; `crud-light-macos.png` (rows are still push buttons); `todo-dark-macos.png` (the empty state is one grey sentence at the top left) | WS-11B (small examples), WS-11C (gallery) |
| X2 | **No chrome.** Every window is a plain title bar over content. No toolbar, sidebar, split view, header bar or navigation pane is on screen anywhere. | all captures | WS-4D, WS-5D, WS-6D, WS-10B, then WS-11C |
| X3 | **The group style uses the wrong tokens.** `components.group` paints `ElevatedBackground` with a `Separator` border at `RadiusLarge`. `GroupBackground` exists in every preset and is not used. On Fluent `RadiusLarge` is 8, and a settings card is 4. | `theme/components.rs:394` | WS-9D (tokens), WS-2 (style) |
| X4 | **Accent as text fails contrast in several presets.** `ColorToken::Accent` is tuned as a fill. Used as text it is 4.02:1 on macOS light (#007AFF on white), 3.61:1 on Adwaita light, and 1.6:1 to 2.0:1 on Linux dark in CI. | §1.5 L2; computed with the WCAG formula | WS-9D (`AccentText`, §2.2) |
| X5 | **A design kit does not paint its window.** Under `Theme::aluminium()` the content area keeps the system window colour while the sidebar paints the kit's `WindowBackground`. In dark mode the two differ visibly (warm system grey beside #111111), and the title bar is a third colour. | `theme-aluminium-dark-macos.png` | WS-9D task 7, with a small runtime request |
| X6 | **Fixed widths leave ragged right edges.** Sliders are 180pt in a 219pt column; the crud fields are 180pt under a full-width list; buttons stretch to the column while fields do not. | `gallery-light-macos.png`, `crud-light-macos.png` | WS-11B, WS-11C |
| X7 | **`RadiusStyle::Pill` breaks the themed `Select`.** With a pill kit both pickers in `theme-rs` disappear; only their labels remain. | `kit-spike-sorbet-light-macos.png` against `kit-spike-paper-light-macos.png` | WS-2C (bug) |
| X8 | **The swatch grid in `theme-rs` is ragged and clips.** Rows of four growing cards get unequal widths, and at 720pt the fourth card of the second row is cut off under the System theme. | `theme-system-light-macos.png` | WS-11C (`theme-rs` rebuild uses `Grid`) |

### 1.3 macOS

The native controls are right, dark mode works through system colours in every example, and the type ramp matches AppKit. What is missing is structure and chrome.

| ID | Area | Finding | Evidence | Owner |
|---|---|---|---|---|
| M1 | Window chrome | The gallery uses a transparent title bar and pads by a constant, so its title sits in the strip under the traffic lights with no toolbar. The other examples use the plain title bar. None has a unified toolbar or a sidebar. | `gallery-light-macos.png` | WS-4D, WS-11C |
| M2 | Window chrome, dark mode | The gallery's whole window is `WindowBackground::Glass`. Captured without the desktop behind it, the dark gallery is white text on a clear background: glass gives the content no legibility floor of its own. Glass belongs on a sidebar or toolbar, not under body text. | `gallery-dark-glass-macos.png` (the opaque-material capture `gallery-dark-macos.png` is fine) | WS-11C (the rebuilt gallery uses the standard window background and a sidebar material) |
| M3 | Grouping | No `SurfaceRole::Group` container anywhere. The settings scene's label column is correct, but its checkbox and help text hang at the window margin (x=20) instead of the control column (x=128), and its title is Title 3 regular where a section header is Headline. | `tests/visual/baselines/macos-26/settings.light.png` | WS-10B (checkbox rows align to the control column), WS-11C |
| M4 | Type | The ramp is AppKit's, with one gap: help text and footers use `Footnote`, which is 10pt here. AppKit's help text is the 11pt small system font. | `theme-system-light-macos.png`, type ramp | WS-9D (§2.3) |
| M5 | Control sizing | Buttons stretch to their column ("Continue", "Clear"), which AppKit buttons never do. Tic-tac-toe cells and calculator keys are capsule push buttons floating in larger cells. | `gallery-light-macos.png`, `tictactoe-dark-macos.png`, `calc-light-macos.png` | WS-11B |
| M6 | Spacing | Examples still hand-tune gaps. In crud the list rows touch each other and the form floats in the middle of the window. | `crud-light-macos.png` | WS-11B |
| M7 | Empty states | Todo's empty state is a sentence at the top left; crud has none for "no selection". | `todo-dark-macos.png` | WS-11B |
| M8 | Colour | `group_background` and the fills are approximations (the preset says so). There is no hairline on a group, which System Settings has. | `theme/presets.rs:89` | WS-9D (§2.3) |
| M9 | Dark mode | Correct in all nine examples. Two exceptions: M2, and X5 under a kit. | the nine `*-dark-macos.png` | — |

### 1.4 Windows

The CI captures show the native tier, because `Auto` still resolves to native on Windows until WS-2C and WS-5D flip it. That is the single largest gap: today the default Windows look is comctl32, not Fluent.

| ID | Area | Finding | Evidence | Owner |
|---|---|---|---|---|
| W1 | Controls | comctl32 controls: square 1px-bordered edit fields about 21px tall, a 23px button, a classic checkbox, a trackbar with tick marks, and a green progress bar. Fluent is 32px controls with 4px corners and an accent progress bar. | `gallery-light-windows.png` | WS-2C and WS-5D (the flip) |
| W2 | Type | Body text renders at about 12px Segoe UI where Fluent's body is 14px Segoe UI Variable. The title is bold (700); Fluent titles are semibold (600). | `gallery-light-windows.png`, `settings-light-windows.png` | WS-5D (report the 14px body font, already assigned); WS-9D confirms the ramp |
| W3 | Dark mode | The two trackbars sit on white rectangles, the text area's scroll bar stays light, and edit borders nearly vanish. | `gallery-dark-windows.png` | WS-5D (already assigned) |
| W4 | Colour | The light window is about #F0F0F0 (the classic face colour), not the preset's #F3F3F3. Under the Aluminium kit the sidebar's `Separator` border is drawn as an opaque black line (white in dark): the border's alpha is lost. | `gallery-light-windows.png`; `theme-light-windows.png`, `theme-dark-windows.png` (right edge of the sidebar) | WS-5D |
| W5 | Layout | The right column is clipped. The scroll view lays its content out 720px wide while the classic 17px scroll bar leaves a 703px viewport. Two nested scroll bars are visible. | `gallery-light-windows.png` (the "Input" and "Select" columns end under the scroll bar); the headless dump has `Scroll #5 [20,130 720x410]` with content to x=720 | WS-9D task 8 (gutter in layout), WS-5D (thin overlay scroll bars) |
| W6 | Forms | The settings scene is a left-aligned label column with 20px fields: neither of the two Windows form idioms (label above control for data entry, settings cards for settings). | `settings-light-windows.png` | the scene pins `Columns`; WS-11C's settings showcase replaces it |
| W7 | Window chrome | Not captured (client area only). On `main` the frame is a standard Win32 title bar with Mica in the title bar only. | — | WS-5D |
| W8 | Themed tier | Under the Aluminium kit the themed controls and cards render cleanly, rounded and antialiased. This is the evidence that the flip will land well. | `theme-light-windows.png` | — |

### 1.5 Linux

The CI captures are plain GTK 4 without libadwaita, under Xvfb, with no GNOME font installed. WS-6D changes the first of those.

| ID | Area | Finding | Evidence | Owner |
|---|---|---|---|---|
| L1 | Colour | The window is the old Adwaita grey (about #F6F5F4 light, #353535 dark), not libadwaita's #FAFAFA and #242424. | `gallery-light-linux.png`, `gallery-dark-linux.png` | WS-6D (libadwaita) |
| L2 | Dark mode, contrast | In dark mode the accent resolves to GTK's dark selection colour (about #15539E). The "Accent colour" label is about 1.6:1 on the window, and the slider and progress fills are dim. libadwaita uses #3584E4 for fills in both appearances and #78AEED for accent text in dark (6.7:1). | `gallery-dark-linux.png` | WS-6D (report `accent_bg_color` and `accent_color`), WS-9D (`AccentText`) |
| L3 | Type | CI has no Cantarell or Adwaita Sans, so text is DejaVu Sans: wider glyphs and different wrapping from a real GNOME desktop ("Resize the window…" wraps to two lines). Baselines taken this way do not represent GNOME. | `gallery-light-linux.png` | WS-7D (install the font in the runner image, then re-bless) |
| L4 | Layout | `Page` clamps every page to 600px. That is right for a preferences page and wrong for the gallery's three columns, which are squeezed into the middle of a 760px window. | `gallery-light-linux.png` (content from x=82 to x=680) | WS-9D task 5 (`PageWidth`) |
| L5 | Spacing | The settings scene starts 14px from the top and left. A libadwaita preferences page has 24px above and below and 12px at the sides. | `settings-light-linux.png` | WS-9D (§2.5, `window_margin_block`) |
| L6 | Controls | The checkbox has almost no visible box in light mode, and the text area has square corners beside rounded entries. Heights (34px) are right. | `gallery-light-linux.png` | WS-6D |
| L7 | Window chrome | Not captured. On `main` there is no header bar. | — | WS-6D |
| L8 | Themed tier | The Aluminium kit renders cleanly here as well. | `theme-light-linux.png` | — |

### 1.6 What the audit means for wave 4b

1. The default look improves most from work that is already assigned: the Windows flip, libadwaita, native chrome, and the example rebuilds. WS-9D should not duplicate any of it.
2. WS-9D's own contribution is narrower and concrete: the tokens the containers need (group background, border and radius; accent as text), the metrics that are missing (form rows, sidebar rows, vertical page margin, scroll gutter), a page-width rule, a kit that owns its window, and the house kit's identity.
3. The gallery has to be rebuilt before the default look can be judged at all. Until then every capture shows loose controls.

---

## 2. Platform defaults (the design behind WS-9 Phase D)

### 2.1 Principles

1. **Native tier: the platform decides.** Under `Theme::system()` a native control's size, font and colour come from the backend. The preset supplies only what the platform has no object for: container backgrounds, group geometry, spacing, and the themed tier's styling on Windows.
2. **One name per decision.** A component style names a semantic token (`GroupBackground`, `RadiusGroup`, `AccentText`), never a scale step whose meaning differs by platform. X3 is what happens otherwise.
3. **Fill and text are different colours.** `Accent` is a fill and a graphic (3:1 against the window). `AccentText` is text (4.5:1). Every platform's own design system makes the same split.
4. **A kit owns the whole window.** A preset leaves the window to the platform; a kit paints it.

### 2.2 New tokens and metrics

All additive. Existing field names and values keep working.

| Addition | Type | Meaning | Consumed by |
|---|---|---|---|
| `ColorToken::AccentText` | colour token, appended last in `ColorToken::ALL` | The accent as text or a glyph on window, control and group backgrounds. 4.5:1. | accent-coloured labels, borderless and link-style buttons, selected tab titles |
| `ColorToken::GroupBorder` | colour token, appended after `AccentText` | The hairline around a group or card. May be fully transparent. | `components.group` |
| `ThemeMetrics::radius_group`, `MetricToken::RadiusGroup` | points | Corner radius of a group, card or boxed list. | `components.group`, `components.list` |
| `LayoutMetrics::window_margin_block` | points | Page content to the top and bottom window edge. `window_margin` becomes the leading and trailing value. `Space::WindowMarginBlock`. | `Page` |
| `LayoutMetrics::form_row_min_height` | points | Minimum height of a row in a grouped form. | `Form` (grouped presenter) |
| `LayoutMetrics::sidebar_row_height` | points | Height of a sidebar row. | `Sidebar` |
| `LayoutMetrics::row_gap` | points | Gap between rows of a grouped form. Zero means rows join inside one group with separators; non-zero means each row is its own card. | `Form` (grouped presenter) |
| `Theme::window_background` | `Option<Color>` | `None`: the platform paints the window. `Some`: the core paints the window and title bar with it. | the runtime, per window |
| `ScrollMetrics { gutter, overlay }` on `PlatformMetrics` | points, bool | Width a non-overlay scroll bar takes from the viewport. Default `{ 0, true }`. | `layout.rs` |

Contrast pairs added to `CONTRAST_PAIRS`: `AccentText` on `WindowBackground`, `ControlBackground` and `GroupBackground` as text; `Label` and `SecondaryLabel` on `GroupBackground` already exist.

### 2.3 macOS preset

Source: Apple's Human Interface Guidelines (macOS typography table, layout guidance) and AppKit's `NSFont.TextStyle` and `NSColor` semantics. Values recalled.

| Item | Now | Becomes | Source and note |
|---|---|---|---|
| Type: `footnote` | 10 / 13 regular | **11 / 14 regular** | HIG macOS text styles: Subheadline is 11/14. AppKit help text and form footers use the 11pt small system font. `Footnote` is the role components use for help text, so it takes that step. |
| Type: all other roles | 26/32, 22/26, 17/22, 15/20, 13/16 bold, 13/16, 12/15, caption 10/13 | unchanged | HIG macOS text styles. Verified against the capture. |
| `window_margin` / `window_margin_block` | 20 / — | 20 / **20** | HIG: 20pt window margins. |
| `control`, `related`, `group`, `section_header`, `button` | 8, 6, 20, 6, 12 | unchanged | HIG and Interface Builder guides. |
| `row_inset_horizontal` × `vertical` | 12 × 8 | unchanged | |
| `row_height` small / regular / large | 24 / 28 / 32 | unchanged | `NSTableView` row sizes. |
| `form_row_min_height` | — | **36** | System Settings rows. *Confirm* side by side. |
| `sidebar_row_height` | — | **28** | Source-list medium rows. WS-4D reports the user's sidebar size (24, 28 or 32) through `layout_metrics()`. |
| `row_gap` | — | **0** | Rows join inside one group. |
| Control heights small / regular / large | 19 / 24 / 30 | unchanged | Only the opt-in themed tier reads these on macOS. |
| `radius_group` | (large = 10) | **10** | Grouped box in System Settings. *Confirm*: macOS 26 and later use larger, concentric radii; compare against System Settings on this Mac at the wave gate. |
| `group_background` | black 4% / white 5% | unchanged | Approximates the grouped-form fill. |
| `GroupBorder` | — | **black 6% / white 6%** (`rgba(0,0,0,15)`, `rgba(255,255,255,15)`) | Hairline on a grouped box. *Confirm* side by side. |
| `Accent` (fill) | `SystemColor::Accent` | unchanged | `controlAccentColor`. |
| `on_accent` | white | unchanged; `SystemColor` text-on-accent once WS-1D2 lands it | `alternateSelectedControlTextColor`. |
| `AccentText` | — | **`SystemColor::Accent`**, with a native exception recorded for light mode | AppKit draws accent-coloured text with `controlAccentColor` itself. #007AFF on white is 4.02:1; the exception is the existing "platform's own preset, colours unchanged" rule. |
| Focus ring | 3pt, offset 0, outline, accent | unchanged | AppKit's focus ring. |
| High contrast | fills, borders and status colours strengthened | add **`GroupBorder` → black 40% / white 40%** | "Increase contrast" draws visible borders on grouped boxes. |
| `window_background` | — | `None` | The platform paints the window. |

### 2.4 Windows preset (Fluent)

Source: WinUI 3 theme resources (`Common_themeresources_any.xaml`, the colour and type ramps), WinUI Gallery's design pages, and the Windows Community Toolkit `SettingsCard` for settings geometry. Values recalled.

| Item | Now | Becomes | Source and note |
|---|---|---|---|
| Type ramp | Caption 12/16, Body 14/20, Body Strong 14/20 semibold, Body Large 18/24, Subtitle 20/28 semibold, Title 28/36 semibold, Title Large 40/52 semibold | unchanged | WinUI type ramp. The values are right; W2 is the backend reporting a 12px body font. |
| `window_margin` / `window_margin_block` | 24 / — | 24 / **24** | WinUI layout guidance. |
| `related` | 4 | **8** | `TextBoxTopHeaderMargin` is `0,0,0,8` in the Windows 11 styles: a label sits 8px above its control. *Confirm* in WinUI Gallery. |
| `group` | 24 | **30** | Settings section header top margin (`SettingsPageStyles`: `1,30,0,6`). |
| `section_header` | 8 | **6** | Same style, bottom margin. |
| `control`, `button` | 8, 8 | unchanged | |
| `row_inset_horizontal` × `vertical` | 16 × 12 | **16 × 16** | `SettingsCard` padding is 16 on all sides. |
| `row_height` (lists) | 40 | unchanged | `ListViewItemMinHeight`. |
| `form_row_min_height` | — | **68** | `SettingsCard` minimum height. |
| `sidebar_row_height` | — | **36** | `NavigationViewItem` height (40 pitch with its 4px margin). |
| `row_gap` | — | **4** | Settings cards are separate cards 4px apart, not rows inside one box. |
| `content_max_width` | 1000 | unchanged | Windows Settings content width. |
| `sidebar_width` | 48 / 320 / 320 | unchanged | `CompactPaneLength`, `OpenPaneLength`. |
| Control heights | 24 / 32 / 40 | unchanged | WinUI compact and standard sizing. |
| Radii small / medium / large / xl | 2 / 4 / 8 / 12 | unchanged | `ControlCornerRadius` 4, `OverlayCornerRadius` 8. |
| `radius_group` | (large = 8) | **4** | A settings card uses `ControlCornerRadius`. This is X3. |
| `group_background` | white 70% / white 5% | unchanged | `CardBackgroundFillColorDefault`. |
| `GroupBorder` | — | **`rgba(0,0,0,15)` / `rgba(0,0,0,25)`** | `CardStrokeColorDefault` (#0F000000 light, #19000000 dark). |
| `elevated_background` | #FCFCFC / #2C2C2C | **#F9F9F9** / #2C2C2C | Acrylic in-app fallback colours. |
| `separator`, `border`, `strong_border`, fills, status colours | as in `presets.rs` | unchanged | `DividerStrokeColorDefault`, `ControlStrokeColorDefault`, `ControlStrongStrokeColorDefault`, `SubtleFillColor*`, `SystemFillColor*`. |
| `Accent` (fill) | `SystemColor::Accent` | unchanged in the preset. **Request to WS-5:** resolve it to `AccentFillColorDefault`, which is the accent's Dark 1 shade in light mode and Light 2 in dark (#005FB8 and #60CDFF for the default blue). | WinUI accent brushes. |
| `on_accent`, `selected_label` | white | **`SystemColor` text-on-accent** once WS-1D2 lands it; white until then | `TextOnAccentFillColorPrimary` is white in light and **black in dark**. White on #60CDFF is 1.8:1, so the WS-5 change above must not land before this one. |
| `AccentText` | — | **`SystemColor::Link`** | `AccentTextFillColorPrimary`: Dark 2 in light, Light 3 in dark (#003E92, 9.0:1; #99EBFF, 12.2:1). **Request to WS-5:** resolve `Link` to those shades. |
| Focus ring | 2px outer, 1px inner, offset 1, two-tone, black 89% / white | unchanged | `FocusStrokeColorOuter` and `Inner`, `FocusVisualMargin` −3. |
| High contrast | every colour from the contrast theme | add **`GroupBorder` → `SystemColor::Label`**, **`AccentText` → `SystemColor::Link`** | WinUI draws a 1px `WindowText` border on cards under a contrast theme; `Link` is the theme's Hotlight. |
| `window_background` | — | `None` | Mica or the solid fallback, painted by the backend. |

### 2.5 Linux preset (Adwaita)

Source: the libadwaita 1.5 stylesheet (`_colors.scss`, `_common.scss`, `_lists.scss`, the widget defaults of `AdwPreferencesPage`, `AdwActionRow` and `AdwNavigationSplitView`) and the GNOME HIG. Values recalled.

| Item | Now | Becomes | Source and note |
|---|---|---|---|
| Type: `large_title` | 26 / 32, weight 300 | **24 / 30, weight 300** | `.large-title` is 24pt light. |
| Type: other roles | `.title-1` 20 extra-bold, `.title-2` 15 extra-bold, `.title-3` 15 bold, `.heading` 11 bold, body 11, `.caption` 9 | unchanged | libadwaita style classes at an 11pt body. |
| `window_margin` / `window_margin_block` | 12 / — | 12 / **24** | `AdwPreferencesPage`: 12 at the sides, 24 above and below. This is L5. |
| `control`, `related`, `group`, `section_header`, `button` | 6, 6, 24, 12, 6 | unchanged | Stylesheet spacing; preferences-group spacing 24, header 12. |
| `row_inset_horizontal` × `vertical` | 12 × 8 | unchanged | `AdwActionRow` padding. |
| `row_height` (lists) | 50 | unchanged | Boxed-list rows. |
| `form_row_min_height` | — | **50** | `AdwActionRow` minimum height. |
| `sidebar_row_height` | — | **36** | `.navigation-sidebar` rows. |
| `row_gap` | — | **0** | Boxed list: rows join with separators. |
| `content_max_width` | 600 | unchanged | `AdwClamp` maximum size in preference pages. See `PageWidth` in the phase spec: it no longer applies to every page. |
| `sidebar_width` | 180 / 240 / 320 | 180 / 240 / **280** | `AdwNavigationSplitView` `min-sidebar-width` 180, `max-sidebar-width` 280. |
| Control heights | 24 / 34 / 42 | unchanged | Button and entry `min-height` 34. |
| Radii | 4 / 6 / 12 / 18 | unchanged | Buttons and entries 6, cards and popovers 12. |
| `radius_group` | (large = 12) | **12** | `.card`, `.boxed-list`. |
| `group_background` | white / white 8% | unchanged | `card_bg_color`. |
| `GroupBorder` | — | **`rgba(0,0,6,8)` / transparent** | A card has no border; its edge is the 1px, 3% ring of its shadow. The `raised` elevation already carries the rest of the shadow. |
| `separator` (light) | black 12% | **black 15%** (`rgba(0,0,0,38)`) | Borders are the foreground at 15%. |
| `Accent` (fill) | `SystemColor::Accent` | unchanged | `accent_bg_color`, #3584E4 in both appearances. WS-6D makes the backend report it (L2). |
| `AccentText` | — | **`SystemColor::Link`** | `accent_color`: #1C71D8 light (4.57:1 on the window), #78AEED dark (6.71:1). The GTK backend already resolves `Link` to `accent_color` first. |
| `on_accent` | white | unchanged; the existing native exception stays | White on #3584E4 is 3.77:1. It is libadwaita's own pairing. |
| Focus ring | 2px, offset 0, outline, accent at full strength | 2px, **offset −2**, outline, accent at full strength | libadwaita draws the ring inside the control (`outline-offset: -2px`). Full strength instead of 50% stays, for 3:1. |
| High contrast | text, borders and fills strengthened | add **`GroupBorder` → black 50% / white 50%** | The high-contrast stylesheet gives cards a border in the border colour. |
| `window_background` | — | `None` | |

### 2.6 The house kit and the kit range

**What `DesignKit::aluminium()` is for.** It is the look an app gets when it wants to be the same on every platform. It has to read as designed, not as a fourth platform default. Five traits make it so, and each is a rule the kit builder applies, not a hand-placed value:

1. **One surface.** The kit paints the window and the title bar with its own `WindowBackground` (`Theme::window_background`), so chrome and content are the same material in both appearances. Today the content floats on the system's colour (X5).
2. **Paper on metal.** Groups are `ControlBackground` (white in light, one step up in dark) on a cool-tinted window, with a hairline `GroupBorder`, the `raised` shadow, and a radius of one and a half times the control radius (12 for the house kit's 8). Controls and their container never share a radius.
3. **A strict 4pt grid.** Every layout metric is a multiple of 4: window margins 24, control gap 8, related 4, group 24, section header 8, buttons 8, row inset 12 × 8, list rows 32 / 36 / 44, form rows 44, sidebar rows 32. The kit builder's table today has 20 and 6 in it.
4. **A cool neutral with a quiet accent.** Neutral hue 250 (steel blue-grey), chroma 0.012, contrast 0.55; accent #3A5AD8 (5.4:1 as text on the window, white on it 5.8:1). The accent appears only on the prominent button, selection, focus and links.
5. **A visible, offset focus ring.** 2pt wide, 2pt clear of the control, in the accent. It reads on any background and never touches the control's own border.

The type ramp stays the kit's modular scale at 14pt with ratio 1.2 and semibold emphasis.

| Parameter | `aluminium()` now | `aluminium()` becomes |
|---|---|---|
| `neutral` | `tinted(275, 0.008)`, contrast 0.5 | `tinted(250, 0.012).with_contrast(0.55)` |
| `accent` | #3A5AD8 | unchanged |
| `radius` | `rounded(8)` | unchanged; `radius_group` derives as 12 |
| `type_scale` | System, 14, ratio 1.2, 400 / 600 | unchanged |
| `control_height` | 30, `fit_hit_target` | unchanged |
| `elevation`, `stroke`, `motion`, `focus_ring` | Shadow; 1 at 0.5; 1.0; 2 / 2 | unchanged |
| layout table (in `kit/build.rs`, for every kit) | 20, 8, 6, 24, 8, 8, 12 × 8, rows 28 / 32 / 40 | 24, 8, 4, 24, 8, 8, 12 × 8, rows 32 / 36 / 44, form rows 44, sidebar rows 32, `row_gap` 0, block margin 24, all times density |

Captures of the retuned neutral: [light](screens/wave3/kit-spike-aluminium-proposed-light-macos.png), [dark](screens/wave3/kit-spike-aluminium-proposed-dark-macos.png). The tint is deliberately slight; traits 1 to 3 carry more of the identity than the colour does, and they are not visible until the window is painted and the gallery uses groups.

**Three more built-in kits**, chosen to sit at the corners of the parameter space. Each is one constructor on `DesignKit`.

| | `graphite()` | `sorbet()` | `paper()` |
|---|---|---|---|
| Intent | A dense professional tool | A friendly consumer app | A reading and writing app |
| `accent` | #1F9E8F (teal) | #E8590C (tangerine) | #B3261E (ink red) |
| `neutral` | `tinted(250, 0.004)`, contrast 0.8 | `tinted(55, 0.015)`, contrast 0.4 | `tinted(85, 0.012)`, contrast 1.0 |
| `radius` | `rounded(3)` | `pill(12)` | `sharp()` |
| `density` | `Compact` | `Comfortable` | `Regular` |
| `type_scale` | System, 12, ratio 1.15, 400 / 600 | System, 15, ratio 1.25, 400 / 700 | System, 14, ratio 1.333, 400 / 700 |
| `control_height` | 26 | 34 | 30 |
| `elevation` | `Flat` | `Shadow` | `Tinted` |
| `stroke` | 1 at 0.8 | 1 at 0.3 | 1 at 1.0 |
| `focus_ring` | 2 / 0 | 3 / 2 | 2 / 2 |
| Capture | [light](screens/wave3/kit-spike-graphite-light-macos.png) · [dark](screens/wave3/kit-spike-graphite-dark-macos.png) | [light](screens/wave3/kit-spike-sorbet-light-macos.png) · [dark](screens/wave3/kit-spike-sorbet-dark-macos.png) | [light](screens/wave3/kit-spike-paper-light-macos.png) · [dark](screens/wave3/kit-spike-paper-dark-macos.png) |

Between them they exercise every enum value of `RadiusStyle`, `Density` and `ElevationStyle`, both ends of neutral contrast and stroke contrast, and a dark-on-accent pairing (teal in dark mode takes dark text). `sorbet()` depends on X7 being fixed.

---

## 3. Galleries and sample apps (the design behind WS-11 Phase C)

### 3.1 Rules for all of them

1. **Platform default.** Every app runs under `Theme::system()` (decision D4). The kit appears in `theme-rs` and on the gallery's Design kit page only.
2. **No literals.** The `no_literals` lint from WS-11B applies. A number or colour needs a comment saying why no token fits.
3. **Declared once.** Every command is a `Command`. Toolbars, menus, context menus and buttons refer to commands by id. No app builds a menu bar by hand.
4. **Stable test ids.** Every navigation destination has `test_id("nav.<destination>")`, every command surface its command id, and every state-matrix cell `test_id("<page>.<control>.<state>")`. Scenario files select by these, never by position.
5. **Deterministic scenes.** Sample data is fixed in the source. Timers are frozen by the harness. No scene depends on the clock, the network or the user's files.
6. **Scenes.** A scene is `<app>.<scene>`; the harness appends `.light` and `.dark`. Every scene is captured in both at 1× on all three platforms (2× and 1.5× are wave 5). Scene files follow whatever one-file format WS-7D documents in `docs/TESTING.md`.
7. **Sizes.** Each app declares a default size, a minimum size, and is captured at the default. One scene per app is captured at compact width (the minimum) to show the collapse.
8. **Dependency marks** in the component tables: **main** is on `main` at `wave3-done`; **10B** is WS-10 Phase B; **9D** is WS-9 Phase D; **native D** means the backend's Phase D gives the native presentation and the fallback composition works without it; **4E/5E/6E** are the Appliance kinds.

**What is the same on every platform, for every app below:** the component tree, the commands, the destinations, the sample data, the state, and the accessibility tree's shape. **What differs** is listed per app, and is never written in app code: it comes from the idiom, the preset and the capabilities.

### 3.2 Gallery (`examples/gallery-rs`, rebuilt) — agent C1, size L

The main golden target and the place a reviewer goes to see every state of every component.

**Shell.** A `NavigationSplit` with a `Sidebar` of nine destinations in two sections, and a detail `Page` per destination. The window has a toolbar with an appearance control and a search field that filters the sidebar. Default 960 × 640, minimum 480 × 400.

```
┌──────────────────────────────────────────────────────────────────────────┐
│ ● ● ●  [⌷]        Controls                    ( Auto │ Light │ Dark ) 🔍 │  toolbar: sidebar toggle, page title,
├───────────────┬──────────────────────────────────────────────────────────┤           appearance (Segmented), search
│ COMPONENTS    │  Buttons                                                 │
│ ▣ Controls  ◀ │  ┌────────────────────────────────────────────────────┐  │  one Group per control family
│ ¶ Text        │  │            Rest      Focused   Disabled   Small    │  │  header row = states (columns)
│ ☰ Forms       │  │ Bordered  [Button]  [Button]  [Button]   [Button]  │  │  one row per variant
│ ≡ Lists       │  │ Prominent [Button]  [Button]  [Button]   [Button]  │  │
│ ◫ Dialogs     │  │ Plain      Button    Button    Button     Button   │  │
│ ◧ Navigation  │  │ Destruct. [Delete]  [Delete]  [Delete]   [Delete]  │  │
│ ◔ Feedback    │  └────────────────────────────────────────────────────┘  │
│ SYSTEM        │  Toggles                                                 │
│ ▦ Layout      │  ┌────────────────────────────────────────────────────┐  │
│ ◐ Design kit  │  │ Checkbox  ☐ Off   ☑ On   ▣ Mixed   ☐ Disabled      │  │
│               │  │ Switch    ○─ Off  ─● On   ○─ Disabled              │  │
│               │  │ Radio     ◉ One ○ Two ○ Three      (disabled row)  │  │
│               │  └────────────────────────────────────────────────────┘  │
│               │  Selection and range                                     │
│               │  ┌────────────────────────────────────────────────────┐  │
│               │  │ Select [Apple ⌄]  Segmented (A│B│C)  Slider ──●──  │  │
│               │  │ Number [ 1 ⌃⌄]    Progress ▓▓▓░░░   ◌ spinner      │  │
│               │  └────────────────────────────────────────────────────┘  │
└───────────────┴──────────────────────────────────────────────────────────┘
```

**The state matrix.** Each page is a `Page` of `Group`s. Inside a group, a `Grid` has one column per state and one row per variant. The columns are fixed per page so captures are comparable:

| Page | Groups | States (columns) |
|---|---|---|
| Controls | Buttons; Toggles; Selection and range; Text entry | rest, focused, disabled, small size (and error for text entry) |
| Text | Type ramp (all nine roles); Colour roles (label, secondary, tertiary, accent text, link, status); Wrapping and truncation; Selectable text | — (a specimen sheet) |
| Forms | Grouped form; Column form; Stacked form; Validation | rest, with help, with error, disabled, required |
| Lists | Single selection; Multiple selection; With icons, subtitles and accessories; Empty | rest, selected, selected and unfocused, disabled row |
| Dialogs | Alert (two buttons; three with destructive; with suppression); Dialog with a form; File dialogs; Popover | each opened by a button; the result is shown beside it |
| Navigation | Tabs; nested `NavigationSplit` in a frame; Inspector; Toolbar placements; Context menu | selected, collapsed, compact |
| Feedback | Banners (four severities); Toast (plain, with Undo); Progress (determinate, indeterminate, labelled); Empty states (with and without action); Status bar | one per severity or variant |
| Layout | `VStack`, `HStack` baseline alignment, `Grid`, `Page` widths, `Inset`; **metrics overlay** | overlay off, overlay on |
| Design kit | The Controls page's first two groups inside a `ThemeScope` per built-in kit: Aluminium, Graphite, Sorbet, Paper | native tier beside each kit |

The **focused** column cannot be four focused controls at once. Each cell in it is rendered with a forced state through a testkit hook where the themed tier allows it, and for native controls the scenario focuses each in turn and captures the group (one scene per focused control family, listed below). The page says so in a footnote, so a human reader does not think focus is broken.

The **metrics overlay** on the Layout page draws, over a reference form, the active `LayoutMetrics` as tinted bands with their token names (`WindowMargin`, `Control`, `Group`, `RowInset…`). It is how a reviewer checks spacing without a ruler. It is built from `Surface`s in the overlay layer with literal tint colours (an allowed exception; the comment says why).

Three more page wireframes; the remaining pages follow the same pattern.

```
 Forms                                                          Lists
┌──────────────────────────────────────────────────────┐      ┌───────────────────────────────────────────────┐
│ Grouped                                              │      │ Single selection        Multiple selection    │
│ ┌──────────────────────────────────────────────────┐ │      │ ┌────────────────────┐  ┌────────────────────┐│
│ │ Name                               [Ada Lovelace]│ │      │ │ ◉ Inbox         12 │  │ ☑ Report.pdf       ││
│ │ Text size                             [Medium ⌄] │ │      │ │ ○ Drafts         3 │  │ ☑ Notes.txt        ││
│ │ Open at login                                ─●  │ │      │ │ ○ Sent             │  │ ☐ Photo.png        ││
│ │   Start in the background when you sign in.      │ │      │ │ ○ Archive  (disabled)│ │ ☐ Budget.xlsx     ││
│ └──────────────────────────────────────────────────┘ │      │ └────────────────────┘  └────────────────────┘│
│ Columns                    Stacked                   │      │ Rows with detail          Empty               │
│      Name [Ada        ]    Name                      │      │ ┌────────────────────┐  ┌────────────────────┐│
│     Email [ada@…      ]    [Ada              ]       │      │ │ ▸ Design review    │  │        ☐           ││
│   Website [https://…  ]    Email                     │      │ │   Tomorrow, 10:00 ›│  │     No Items       ││
│           ☐ Send me news   [ada@…            ]       │      │ │ ▸ Release notes    │  │ Items you add      ││
│ Validation                                           │      │ │   Draft          ›│  │ appear here.       ││
│ ┌──────────────────────────────────────────────────┐ │      │ └────────────────────┘  │   [ Add Item ]     ││
│ │ Email *                              [not-an-email]│      │                          └────────────────────┘│
│ │   ⚠ Enter a valid email address.                 │ │      └───────────────────────────────────────────────┘
│ └──────────────────────────────────────────────────┘ │
└──────────────────────────────────────────────────────┘

 Feedback
┌───────────────────────────────────────────────────────────────────────┐
│ Banners                                                               │
│ ┌ ⓘ  A new version is available.                    [ Update ]   ✕ ┐  │
│ ┌ ✓  Your changes were saved.                                    ✕ ┐  │
│ ┌ ⚠  Storage is almost full.                        [ Manage ]   ✕ ┐  │
│ ┌ ⛔ Couldn’t connect to the server.                 [ Retry ]    ✕ ┐  │
│ Progress                                   Toasts                     │
│ ┌─────────────────────────────────────┐    [ Show Toast ] [ Show Undo Toast ]
│ │ Exporting…  ▓▓▓▓▓▓░░░░  60%         │    Status bar                 │
│ │ Syncing…    ◌                       │    ┌──────────────────────────┐
│ └─────────────────────────────────────┘    │ 12 items      Synced ✓   │
│                                            └──────────────────────────┘
│                         ┌──────────── toast, overlay layer ──────────┐│
│                         │  Note deleted                    [ Undo ]  ││
│                         └────────────────────────────────────────────┘│
└───────────────────────────────────────────────────────────────────────┘
```

**Components.**

| Component | Status |
|---|---|
| `NavigationSplit`, `Sidebar` (sections, items, icons), `Tabs`, `Inspector` | 10B; native D |
| `Toolbar`, `ToolbarItem`, placements, `Window::toolbar`, `Page::title`, `App::name` | 10B; native D |
| `Command`, `Commands`, standard groups, `Button::command` | 10B |
| `Alert` with roles, `Dialog`, `Toast`, `StatusBar` | 10B |
| `Form`, `Section`, `Field`, `LabeledContent`, `Group`, `List`, `ListRow`, `EmptyState`, `Banner`, `ProgressView` | main |
| `ListRow::icon(Icon)`, `Section::rows_keyed`, short lists (`max_visible_rows`) | 10B (wave 4 additions) |
| `Page`, `VStack`, `HStack`, `Grid`, `Inset`, `ControlSizeScope` | main |
| `Page::width(PageWidth::Full)`, `Grid::collapse`, stack `.padding()`, token radius on `Surface` | 9D |
| `AccentText`, `GroupBorder`, `RadiusGroup`, the three extra kits | 9D |
| All controls, `Segmented`, `SearchField`, `Popover`, context menus, file dialogs | main (native popover: 4E/5E/6E) |
| `Icon` (semantic) | main (protocol), native D |

**Scenes** (19): `gallery.controls`, `gallery.controls.focus-buttons`, `gallery.controls.focus-text`, `gallery.text`, `gallery.forms`, `gallery.forms.error`, `gallery.lists`, `gallery.dialogs.alert`, `gallery.dialogs.alert-destructive`, `gallery.dialogs.dialog`, `gallery.navigation`, `gallery.navigation.inspector`, `gallery.feedback`, `gallery.feedback.toast`, `gallery.layout`, `gallery.layout.metrics`, `gallery.kit`, `gallery.compact` (minimum size, sidebar collapsed), `gallery.search` (sidebar filtered to "li").

**Per platform, same IA.**

| | macOS | Windows | Linux |
|---|---|---|---|
| Shell | Full-height sidebar with the sidebar material; unified toolbar; page title in the toolbar | Navigation pane with the accent indicator; title bar with the search box; large in-content page title | `AdwNavigationSplitView`; header bar per pane; title in the header bar |
| Appearance control | Segmented control in the toolbar | Same command in the command bar's overflow | In the primary menu |
| Forms page | Grouped is the System Settings look; Columns right-aligns labels | Grouped is separate settings cards; Stacked is the default data-entry look | Grouped is a boxed list |
| Dialogs page | Alerts are sheets; default button trailing | In-window dialogs; primary button leading | `AdwAlertDialog`; cancel first |
| Controls | Native AppKit beside the kits | Themed Fluent by default (after the flip) | Native GTK beside the kits |

**Acceptance.**

- Runs natively on the three platforms; all 19 scenes are captured in light and dark and attached to the PR.
- Headless, under each of the three presets: `polish` passes on every page (`spacing_on_scale`, `window_margin`, `form_columns_align`, `baselines_align`, `no_clipped_text`, `hit_targets`, `contrast`); `command_reachability` passes.
- At the minimum size no control is clipped and the sidebar is collapsed with its selection kept.
- `no_literals` passes; the metrics overlay's tints are the only allow-listed literals.
- The accessibility tree is snapshotted per page; every interactive node has a label.
- `docs/EXAMPLES.md` lists, for each row of `DESIGN_SYSTEM.md` §5.2 the gallery covers, the scene that shows it.

### 3.3 Notes (`examples/showcase-notes`, new) — agent C2, size L

A realistic three-column document app. It is the proof that one definition becomes Notes on a Mac, a Fluent app on Windows and a GNOME app on Linux.

Default 1000 × 640, minimum 400 × 480. Sample data: four folders, eleven notes, fixed dates.

```
┌───────────────────────────────────────────────────────────────────────────────────────┐
│ ● ● ●  [⌷]   Notes — Work                          [✎ New] [🗑] [⇪ Share]   🔍 Search │
├──────────────┬───────────────────────────┬────────────────────────────────────────────┤
│ LIBRARY      │ Design review             │ Design review                              │
│ ▤ All Notes 11│ Tomorrow · Agenda for…   │ 12 December 2026                           │
│ ▤ Work     5 ◀│───────────────────────────│                                            │
│ ▤ Personal 4 │ Release notes           ◀ │ Agenda for Thursday                        │
│ ▤ Recipes  2 │ Mon · Draft of the 0.4…   │ - Wave 4 captures                          │
│ ───────────  │───────────────────────────│ - Fluent flip                              │
│ 🗑 Trash    0 │ Offsite ideas             │ - Open questions                           │
│              │ 3 Dec · A boat. No…       │                                            │
│              │                           │                                            │
│ [＋ New Folder]│                          │                                            │
├──────────────┴───────────────────────────┴────────────────────────────────────────────┤
│ 5 notes                                                               Edited just now │
└───────────────────────────────────────────────────────────────────────────────────────┘

 No selection                         Empty folder                        Search with no results
┌───────────────────────────┐        ┌───────────────────────────┐       ┌───────────────────────────┐
│            ✎              │        │            ▤              │       │            🔍             │
│     No Note Selected      │        │         No Notes          │       │   No Results for “zzz”    │
│ Select a note, or create  │        │ Notes in this folder      │       │ Check the spelling or     │
│ a new one.                │        │ appear here.              │       │ try another search.       │
│      [ New Note ]         │        │      [ New Note ]         │       │                           │
└───────────────────────────┘        └───────────────────────────┘       └───────────────────────────┘

 Delete confirmation (Alert, destructive)                 After delete (Toast, overlay)
┌────────────────────────────────────────────┐           ┌──────────────────────────────────────┐
│ Delete “Release notes”?                    │           │ Note moved to Trash        [ Undo ]  │
│ You can restore it from Trash.             │           └──────────────────────────────────────┘
│ ☐ Don’t ask again                          │
│                      [ Cancel ] [ Delete ] │   (order and alignment by idiom)
└────────────────────────────────────────────┘

 Settings (two panes: General, Editor)
┌────────────────────────────────────────────┐
│ General                                    │
│ ┌────────────────────────────────────────┐ │
│ │ Default folder               [ Work ⌄] │ │
│ │ Sort notes by         [ Date edited ⌄] │ │
│ │ Confirm before deleting            ─●  │ │
│ └────────────────────────────────────────┘ │
│ Editor                                     │
│ ┌────────────────────────────────────────┐ │
│ │ Text size              ──●────  14 pt  │ │
│ │ Check spelling                     ─●  │ │
│ └────────────────────────────────────────┘ │
└────────────────────────────────────────────┘
```

**Commands** (declared once): New Note (primary+N), New Folder (primary+shift+N), Delete (delete key, destructive, confirms with an `Alert` unless suppressed), Move to Folder (a submenu), Share (copies the note's text to the clipboard and shows a toast: there is no share-sheet API), Find (primary+F, focuses search), Toggle Sidebar, Settings, and the standard Edit, Window and Help groups. The note list and the folder list each have a context menu built from the same commands.

**Components.**

| Component | Status |
|---|---|
| Three-pane `NavigationSplit` (sidebar, content, detail), `Sidebar` with badges and a footer action | 10B; native D |
| `Toolbar` with `Primary`, `Secondary` and `Search` placements; `Window` subtitle | 10B; native D |
| `Commands::standard()`, custom groups, shortcuts, `confirm` with `Alert`, suppression checkbox | 10B |
| `Toast` with Undo; `StatusBar` | 10B |
| `Settings` with two `SettingsPane`s | 10B |
| `List` with subtitle rows, single selection, context menu, `EmptyState` | main |
| List keyboard: Page Up and Down, type-to-select, scroll selected into view | 10B (wave 4 additions) |
| `TextArea` editor, `TextInput` title | main |
| Clipboard write | main (protocol); native 4E/5E/6E. With the capability off, Share is disabled with a tooltip. |
| `PageWidth::Full` for the editor pane | 9D |

**Scenes** (11): `notes.main`, `notes.no-selection`, `notes.empty-folder`, `notes.search`, `notes.search-empty`, `notes.context-menu`, `notes.delete-alert`, `notes.delete-toast`, `notes.settings`, `notes.compact` (minimum size: one column, navigation stack), `notes.sidebar-collapsed`.

**Per platform, same IA.**

| | macOS | Windows | Linux |
|---|---|---|---|
| Columns | Sidebar, list and editor in one unified window; full-height sidebar | Navigation pane, list, editor; the pane goes compact (icons) before the list collapses | Sidebar and list in an `AdwNavigationSplitView`; three panes collapse to a stack |
| Commands | All in the global menu bar; New, Delete and Share in the toolbar | Command bar with labels for New, overflow for the rest; no menu bar | New in the header bar start; the rest in the primary menu and context menus |
| Search | Toolbar search field | Search box in the title bar | Search toggle button revealing a search bar |
| Delete | Sheet on the window; Delete on the right | In-window dialog; Delete on the left, equal widths | `AdwAlertDialog`; Delete last, destructive style |
| Undo toast | Bottom-centre capsule | Bottom bar | `AdwToast` |
| Settings | Separate window, ⌘, , toolbar tabs | A Settings page in the navigation pane's footer | Preferences dialog, Ctrl+, |
| Status bar | Small-size bottom bar | Status strip | Omitted when the idiom says so (GNOME apps rarely have one); the count moves to the list header |

**Acceptance.**

- Runs natively on the three platforms; the 11 scenes are captured in light and dark and attached.
- A headless scenario drives: create a note, type a title, search for it, delete it, confirm, undo. It asserts the list contents and the selection after each step, under each of the three idioms.
- `command_reachability` passes on each idiom: every command is reachable from a toolbar, a menu or a context menu.
- Delete is never the default button; Escape cancels; with "Don't ask again" set, Delete skips the alert and still offers Undo.
- At compact width the app is a single-column stack and Back returns to the list with the selection kept.
- `polish` and `no_literals` pass.
- This app covers every row of `DESIGN_SYSTEM.md` §5.2 except Table, Tabs, Inspector, Banner and Progress; `docs/EXAMPLES.md` records the scene for each row it does cover.

### 3.4 Settings (`examples/showcase-settings`, new) — agent C3, size M

A preferences-only app: the direct comparison against System Settings, Windows Settings and GNOME Settings. It is where grouped forms, validation and the settings presentation are judged.

Default 820 × 600, minimum 420 × 480. Five panes.

```
┌────────────────────────────────────────────────────────────────────────────┐
│ ● ● ●  [⌷]              General                                  🔍 Search │
├────────────────┬───────────────────────────────────────────────────────────┤
│ ⚙ General    ◀ │  Appearance                                               │
│ ◐ Appearance   │  ┌─────────────────────────────────────────────────────┐  │
│ 👤 Accounts    │  │ Language                              [ English ⌄ ] │  │
│ 🔔 Notifications│ │ Start page                   ( Home │ Recent │ New ) │  │
│ ⚠ Advanced     │  │ Open at login                                  ─●   │  │
│                │  │   Start in the background when you sign in.         │  │
│                │  └─────────────────────────────────────────────────────┘  │
│                │  Updates                                                  │
│                │  ┌─────────────────────────────────────────────────────┐  │
│                │  │ Check automatically                            ─●   │  │
│                │  │ Channel               ◉ Stable ○ Beta ○ Nightly     │  │
│                │  │ Last checked                   Today, 09:41  [Check]│  │
│                │  └─────────────────────────────────────────────────────┘  │
│                │  Updates are downloaded in the background.                │
└────────────────┴───────────────────────────────────────────────────────────┘

 Appearance                                   Accounts
┌──────────────────────────────────────────┐ ┌──────────────────────────────────────────────┐
│ Theme        ( System │ Light │ Dark )   │ │ ⓘ Sign in again to keep “Work” in sync. [Sign In] ✕│  Banner
│ Accent       ● ● ● ● ● ●  (swatch row)   │ │ ┌──────────────────────────────────────────┐ │
│ Text size    A ──●────── A     14 pt     │ │ │ 👤 Ada Lovelace     ada@example.com    › │ │  keyed rows
│ Sidebar icon size        [ Medium ⌄ ]    │ │ │ 👤 Work             ada@work.example ⚠ › │ │  (Section::rows_keyed)
│ Reduce motion                       ─●   │ │ │ 👤 Family           fam@example.com    › │ │
│ Preview                                  │ │ └──────────────────────────────────────────┘ │
│ ┌──────────────────────────────────────┐ │ │ [ Add Account… ]                             │
│ │ The quick brown fox…   [ Button ]    │ │ │ Selected account                             │
│ └──────────────────────────────────────┘ │ │ ┌──────────────────────────────────────────┐ │
└──────────────────────────────────────────┘ │ │ Display name                [ Work      ]│ │
                                             │ │ Email                 [ ada@work.example]│ │
 Notifications                               │ │ Password                    [ •••••••• ] │ │
┌──────────────────────────────────────────┐ │ │ Sync every            [ 15 ⌃⌄] minutes   │ │
│ Allow notifications                 ─●   │ │ └──────────────────────────────────────────┘ │
│ ┌──────────────────────────────────────┐ │ │                         [ Remove Account… ]  │  destructive
│ │ Mentions                        ─●   │ │ └──────────────────────────────────────────────┘
│ │ Replies                         ─●   │ │
│ │ Weekly summary                  ○─   │ │   Advanced
│ └──────────────────────────────────────┘ │ ┌──────────────────────────────────────────────┐
│ Quiet hours                              │ │ Server URL *            [ not a url        ] │
│ ┌──────────────────────────────────────┐ │ │   ⚠ Enter a URL that starts with https://    │
│ │ Enabled                         ─●   │ │ │ Port *                           [ 99999  ] │
│ │ From  [ 22 ⌃⌄] : [ 00 ⌃⌄]           │ │ │   ⚠ Enter a port between 1 and 65535.        │
│ │ To    [ 07 ⌃⌄] : [ 00 ⌃⌄]           │ │ │ Cache size             ──●─────   2 GB       │
│ └──────────────────────────────────────┘ │ │ Clear cache                      [ Clear ]  │
│   (rows disabled when "Allow" is off)    │ │ Export diagnostics  ▓▓▓▓░░░ 55%   [ Cancel ] │
└──────────────────────────────────────────┘ │ Reset all settings…      [ Reset… ] (destructive, Alert)
                                             └──────────────────────────────────────────────┘
```

Every field type appears at least once: toggle, select, segmented, radio, slider, text, secure text, number, a button row, a read-only value (`LabeledContent`), a destructive button with an `Alert`, a keyed list of accounts, two validation errors, a banner, and inline progress. Changes apply at once; there is no OK or Cancel. The Appearance pane's Theme and Accent rows are live: they set the window appearance and a `ThemeScope` over the preview group only.

**Components.**

| Component | Status |
|---|---|
| `Settings`, `SettingsPane` (five panes, icons), presented by idiom | 10B |
| `Form`, `Section` (title, footer), `Field` (help, error, required), `Field::toggle`, `LabeledContent`, `Banner`, `ProgressView` | main |
| `Section::rows_keyed` for accounts; `ListRow::icon(Icon)` | 10B (wave 4 additions) |
| `Alert` with a destructive role, for Remove Account and Reset | 10B |
| `Segmented`, `SecureInput`, `NumberInput`, `Slider`, `RadioGroup`, `Select`, `Switch` | main |
| `form_row_min_height`, `row_gap`, `GroupBorder`, `RadiusGroup`, `window_margin_block`, `AccentText` | 9D |
| Disabled-section propagation (rows under a master toggle) | main (`enabled` on each field); if WS-10B adds `Section::enabled`, use it |

**Scenes** (10): `settings.general`, `settings.appearance`, `settings.accounts`, `settings.accounts.banner-dismissed`, `settings.notifications`, `settings.notifications.disabled`, `settings.advanced.errors`, `settings.advanced.reset-alert`, `settings.compact` (minimum size), `settings.search` (pane list filtered).

**Per platform, same IA.**

| | macOS | Windows | Linux |
|---|---|---|---|
| Presentation | This app *is* its settings window: sidebar of panes, the pane's name as the window title | A navigation pane of panes with a large in-content title; content clamped to 1000px | A preferences window with a view switcher or sidebar; content clamped to 600px |
| Rows | Grouped box, rows joined with separators, 36pt minimum | Separate cards 4px apart, 68px minimum, description under the title | Boxed list, 50px rows, subtitle under the title |
| Labels | Sentence-case titles leading, controls trailing | Same, with the description as secondary text | Same |
| Section header | Headline above the box | Body-strong, 30px above and 6px below | `.heading`, 12px below |
| Validation | Red help text under the row | The same, with the Fluent critical colour | The same, with the row's `.error` look |
| Destructive | Alert as a sheet | In-window dialog | `AdwAlertDialog` |

**Acceptance.**

- Runs natively on the three platforms; the 10 scenes are captured in light and dark and attached.
- Headless, per preset: row heights are at least `form_row_min_height`; the gap between groups is `Space::Group`; on the Windows preset adjacent rows are `row_gap` apart and each has its own background; on the other two they share one.
- `form_columns_align`, `baselines_align`, `spacing_on_scale`, `window_margin`, `no_clipped_text` (also at 200% text scale), `hit_targets` and `contrast` pass on every pane.
- Every control's accessible name is its field's label, and help and error text are its description.
- With "Allow notifications" off, every dependent row is disabled and skipped by Tab.
- Reset's alert: the destructive button is not the default; Escape cancels.
- A three-platform contact sheet of `settings.general` beside a capture of the platform's own settings app is committed for the wave-gate review (the owner supplies the Windows and GNOME reference captures, or the review notes their absence).

### 3.5 Kit playground (`examples/theme-rs`, rebuilt) — agent C4, size M

Every `DesignKit` parameter live, with the native tier and the themed tier side by side. It is the demonstration of the second half of the owner's design-system goal.

Default 1100 × 720, minimum 720 × 520.

```
┌─────────────────────────────────────────────────────────────────────────────────────────────┐
│ ● ● ●   Kit Playground          ( Aluminium │ Graphite │ Sorbet │ Paper │ Fluent │ Custom )  │  toolbar: preset (Segmented),
│                                              ( Auto │ Light │ Dark )   [ Copy TOML ] [Reset] │  appearance, export
├──────────────────────────┬──────────────────────────────────────────────────────────────────┤
│ Colour                   │  ( Preview │ Tokens │ Type │ Contrast )                    Tabs    │
│ ┌──────────────────────┐ │ ┌─────────────────────────────┬────────────────────────────────┐ │
│ │ Accent     ● #3A5AD8 │ │ │ Platform default            │ This kit                       │ │
│ │ Neutral hue ───●──   │ │ │ (Theme::system)             │ (ThemeScope)                   │ │
│ │ Neutral chroma ●──   │ │ │ ┌─────────────────────────┐ │ ┌────────────────────────────┐ │ │
│ │ Contrast    ──●───   │ │ │ │ Name      [Ada        ] │ │ │ Name      [Ada           ] │ │ │
│ └──────────────────────┘ │ │ │ Size        [Medium ⌄]  │ │ │ Size        [Medium ⌄]     │ │ │
│ Shape                    │ │ │ Sync                ─●  │ │ │ Sync                ─●     │ │ │
│ ┌──────────────────────┐ │ │ └─────────────────────────┘ │ └────────────────────────────┘ │ │
│ │ Radius   ──●──  8 pt │ │ │ [ Cancel ]  [ Save ]        │ [ Cancel ]  [ Save ]           │ │
│ │ Style (Sharp│Round│Pill)│ │ ☐ Check  ◉ Radio  ──●──    │ ☐ Check  ◉ Radio  ──●──        │ │
│ │ Stroke   ●───   1 pt │ │ │ ▓▓▓▓░░░  ( A │ B │ C )      │ ▓▓▓▓░░░  ( A │ B │ C )        │ │
│ │ Elevation (Flat│Shadow│Tinted)│ ┌ ⓘ Banner         ✕ ┐  │ ┌ ⓘ Banner            ✕ ┐     │ │
│ └──────────────────────┘ │ │ │ ▤ List row  selected   │ │ │ ▤ List row  selected      │ │ │
│ Size                     │ │ └─────────────────────────────┴────────────────────────────────┘ │
│ ┌──────────────────────┐ │                                                                  │
│ │ Density (Compact│Regular│Comfortable)                                                     │
│ │ Control height ─●─ 30│ │                                                                  │
│ │ Type base   ─●─  14  │ │                                                                  │
│ │ Type ratio  ─●─ 1.20 │ │                                                                  │
│ └──────────────────────┘ │                                                                  │
│ Focus and motion         │                                                                  │
│ ┌──────────────────────┐ │                                                                  │
│ │ Ring width ●── 2     │ │                                                                  │
│ │ Ring offset ●── 2    │ │                                                                  │
│ │ Speed      ─●── 1.0× │ │                                                                  │
│ └──────────────────────┘ │                                                                  │
├──────────────────────────┴──────────────────────────────────────────────────────────────────┤
│ ✓ No contrast issues                                     2 warnings: hit target, focus ring  │  StatusBar from validate()
└─────────────────────────────────────────────────────────────────────────────────────────────┘

 Tokens tab                                   Type tab                         Contrast tab
┌──────────────────────────────────────┐     ┌──────────────────────────┐     ┌────────────────────────────────────┐
│ Grid of swatches, 4 equal columns:   │     │ LargeTitle  29 / 35  600 │     │ Pair                  Ratio   Min   │
│ [■ Label    #1B1B1B] [■ Secondary …] │     │ Title1      24 / 30  600 │     │ Label / Window        15.8    4.5 ✓ │
│ [■ Accent   #3A5AD8] [■ AccentText…] │     │ Title2      20 / 26  600 │     │ AccentText / Window    5.4    4.5 ✓ │
│ … every ColorToken, then metrics:    │     │ …each role rendered in   │     │ OnAccent / Accent      5.8    4.5 ✓ │
│ radii (drawn), spacing (bars),       │     │ its own style            │     │ FocusRing / Window     5.4    3.0 ✓ │
│ elevation (four raised cards)        │     └──────────────────────────┘     │ … light, dark and high contrast    │
└──────────────────────────────────────┘                                      └────────────────────────────────────┘
```

**Structure.** A two-pane split: a parameter `Form` on the leading side (four sections, every `DesignKit` field) and a tabbed preview on the trailing side. The window itself runs under `Theme::system()`, so the form's controls are the platform's own. The kit applies inside a `ThemeScope` over the "This kit" column and the three other tabs. The toolbar's preset control loads a built-in kit into the form; moving any control switches it to Custom. "Copy TOML" writes the kit's TOML to the clipboard and shows a toast. The status bar shows `DesignKit::validate()` live.

**Components.**

| Component | Status |
|---|---|
| `SplitView` (two panes, low-level) or `NavigationSplit` with an `Inspector`-style leading pane | main (`SplitView`) / 10B |
| `Toolbar` with `Principal` and `Primary` placements; `Tabs`; `StatusBar`; `Toast` | 10B; native D |
| `Form` in the grouped style for parameters | main |
| `ThemeScope`, `DesignKit`, `validate()`, TOML round trip, `Theme::contrast_issues` | main |
| `DesignKit::graphite()`, `sorbet()`, `paper()`; the retuned `aluminium()`; `Theme::window_background` | 9D |
| `Grid` with equal columns for swatches (fixes X8) | main |
| `Surface` radius and border from tokens | 9D |
| Tier swap when a theme changes how `Auto` resolves | WS-2C. Until it lands, the two columns are mounted with fixed tiers (`ControlStyle::Native` and `Themed`), which needs no swap. |
| Clipboard write | main (protocol); native 4E/5E/6E. With the capability off, "Copy TOML" opens a dialog with selectable text. |

**Scenes** (9): `theme.aluminium`, `theme.graphite`, `theme.sorbet`, `theme.paper`, `theme.fluent`, `theme.custom` (rose accent, pill radius, compact: a fixed custom kit), `theme.tokens`, `theme.type`, `theme.contrast-warning` (a kit with a deliberately weak accent, showing the warning in the status bar and the failing row).

**Per platform, same IA.** The leading column of the Preview tab is the point: it is AppKit on macOS, Fluent themed on Windows and GTK on Linux, beside a kit column that is the same on all three. Presets are a segmented control in the macOS toolbar, a combo box in the Windows command bar and a dropdown in the GNOME header bar (the idiom's choice for a six-way `Principal` item). The inspector-like parameter pane is a sidebar-material pane on macOS and a plain pane elsewhere.

**Acceptance.**

- Runs natively on the three platforms; the 9 scenes are captured in light and dark and attached.
- Every public field of `DesignKit` has a control; a test enumerates the kit's serialised keys and fails if one has no `test_id("kit.<key>")`.
- Moving any control emits `SetProp`, and `SetFrame` where metrics change, and no `Create` or `Destroy` in the preview (headless mutation count).
- Selecting a preset sets every control to that preset's values; "Copy TOML" output loads back to an equal kit.
- The status bar's issue count equals `validate()`'s, and the Contrast tab's failing rows equal `Theme::contrast_issues`.
- Under each built-in kit the kit column passes `polish` (`contrast`, `hit_targets`, `spacing_on_scale`).
- The swatch grid has equal column widths and no clipped card at the minimum window size.

### 3.6 One more sample: a menu-bar companion (`examples/showcase-companion`, new) — recommended, size M

**Why add it.** The four apps above are all one-main-window apps. None starts without a window, lives in the menu bar or tray, shows a popover, tails a log or embeds web content. Those are exactly the pieces wave 3b added to the protocol for the Appliance client (the owner's dogfood consumer), and after WS-4E, WS-5E and WS-6E nothing in the repository would exercise them together except Appliance itself, which is out of tree. A dashboard was considered and rejected: its distinguishing parts are a table and charts, and neither exists yet, so it would add no coverage the gallery lacks.

**Scope and staffing.** It is the smallest of the five. It depends on WS-4E for macOS and on WS-5E and WS-6E for the other two, so it is the only one that cannot start when wave 4b starts. Recommendation: agent C3 takes it after the settings showcase, starting on macOS when WS-4E merges, and enabling the Windows and Linux scenes as WS-5E and WS-6E land. If those slip, the companion slips to wave 5 with them and blocks nothing.

"Tide" monitors a fictional local service. It has no main window.

```
 Menu bar / tray                      Status menu (from the menu model)
 … ◉ Tide  🔋 Wed 13 Dec              ┌───────────────────────────────┐
     │                                │ ● Running — 3 services        │  disabled title row
     └── click: popover               │───────────────────────────────│
         secondary click: menu        │ Start All                     │
                                      │ Stop All                      │
 Popover (anchored to the item)       │───────────────────────────────│
┌─────────────────────────────────┐   │ Show Log              ⌘L      │
│ Tide                 ● Running  │   │ Open Dashboard                │
│ ┌─────────────────────────────┐ │   │ Copy Address                  │
│ │ ▣ api       running    [■]  │ │   │───────────────────────────────│
│ │ ▣ worker    running    [■]  │ │   │ Settings…             ⌘,      │
│ │ ▣ db        stopped    [▶]  │ │   │ Quit Tide             ⌘Q      │
│ └─────────────────────────────┘ │   └───────────────────────────────┘
│ Last event: worker restarted    │
│ [ Show Log ]      [ Dashboard ] │
└─────────────────────────────────┘

 Log window (opened on demand)                          Dashboard window (WebView, bundled HTML)
┌──────────────────────────────────────────────────┐   ┌──────────────────────────────────────────┐
│ ● ● ●  Log — Tide    (All│api│worker│db)  [Copy] [Clear]│ ● ● ●  Dashboard        [⟳] [Open in Browser]│
├──────────────────────────────────────────────────┤   ├──────────────────────────────────────────┤
│ 09:41:02 api     listening on :8080              │   │  (local page: three status tiles and     │
│ 09:41:02 worker  started 4 threads               │   │   a button that posts a message to the   │
│ 09:41:05 db      connection refused              │   │   host; the host answers with a toast)   │
│ … 10,000 lines, monospace, follow-tail …         │   │                                          │
├──────────────────────────────────────────────────┤   └──────────────────────────────────────────┘
│ 10,000 lines                        ● Following  │
└──────────────────────────────────────────────────┘
```

**Components.** `App::on_start` and the windowless start (WS-1D2); `StatusItem` with an icon, a menu and a click (main protocol; 4E/5E/6E); `Popover` anchored to the item (4E/5E/6E); `LogView` with follow-tail and a line cap (4E/5E/6E); `WebView` with a navigation policy and `post_message` both ways (4E/5E/6E); clipboard write and open-URL (4E/5E/6E); `request_quit` (4E/5E/6E); `Commands`, `Toolbar`, `Segmented`, `Toast`, `Settings` with one pane (10B); `List` with accessories (main).

**Scenes** (6): `companion.popover`, `companion.menu`, `companion.log`, `companion.log.paused` (scrolled up, follow-tail off), `companion.dashboard`, `companion.settings`.

**Per platform, same IA.** macOS: a status item in the menu bar, no Dock icon (accessory activation policy), an `NSPopover`. Windows: a notification-area icon; the popover is a borderless flyout above the taskbar; the menu is the tray context menu. Linux: a status notifier item where the desktop has one; where it has none (stock GNOME), the app opens the popover's content as a small ordinary window at launch and says so in `docs/EXAMPLES.md`. Quit is in the status menu everywhere.

**Acceptance.** The app starts with zero windows and stays running; the status item's click opens the popover and Escape or an outside click dismisses it; the log window appends 10,000 lines within the operation budget WS-4E's test sets and follow-tail pauses on scroll-up; the dashboard's page-to-host message produces the toast; "Open in Browser" and "Copy Address" go through the open-URL and clipboard ops (stubbed in tests); Quit goes through `request_quit`. Each scene is captured on every platform whose backend declares the capabilities, and `docs/EXAMPLES.md` records which platforms those are.

### 3.7 Coverage of the IA table

| `DESIGN_SYSTEM.md` §5.2 row | Gallery | Notes | Settings | Kit playground | Companion |
|---|---|---|---|---|---|
| App, Window | ● | ● | ● | ● | ● (windowless) |
| NavigationSplit, Sidebar | ● | ● (three panes) | ● | | |
| Tabs | ● | | | ● | |
| Toolbar | ● | ● | ● | ● | ● |
| Commands and menus | ● | ● (context menus) | | | ● (status menu) |
| Inspector | ● | | | | |
| Form, Section, Field | ● | ● (settings) | ● (every field type) | ● | |
| List | ● | ● | ● (keyed rows) | | ● |
| Table | — not built (WS-10, later) | | | | |
| EmptyState | ● | ● (three kinds) | | | |
| Settings | | ● | ● | | ● |
| Alert | ● | ● | ● | | |
| Dialog | ● | | | (fallback for Copy) | |
| Banner | ● | | ● | ● | |
| Toast | ● | ● | | ● | ● |
| StatusBar | ● | ● | | ● | ● |
| Progress | ● | | ● | ● | |
| Status item, popover, log, web view | | | | | ● |

---

## 4. Recommended changes to the running wave 4a phases

None of these changes a phase's scope by much. They are ordered by how much wave 4b depends on them.

| # | Phase | Change | Why |
|---|---|---|---|
| 1 | **WS-10B** | Push the API skeleton now, and include in it: `Sidebar` item badges and a footer slot; `Toolbar` `Principal` and `Search` placements; `Settings` usable as the app's only scene; `Alert` suppression checkbox; `Toast` with one action; `StatusBar`. | All four WS-11C specs are written against the review's WS-10 Phase B and name these. They are the items most likely to differ. |
| 2 | **WS-10B** | The grouped `Form` presenter reads three metrics WS-9D adds: `form_row_min_height`, `row_gap` (rows as separate cards when non-zero) and `sidebar_row_height` for `Sidebar`. Until WS-9D merges, read them through a local helper that returns today's values. In a label-column form, a checkbox row and help text align to the control column, not the window margin. | X3, W6, M3. Without `row_gap` the Windows settings look cannot be right. |
| 3 | **WS-2C** | Fix: a `RadiusStyle::Pill` kit makes the themed `Select` disappear (X7). Add a test that mounts every themed control under a pill kit and a sharp kit and asserts a non-empty frame. | Found in the kit spike. It blocks `DesignKit::sorbet()`. |
| 4 | **WS-2C** | In `theme/components.rs`: `group` paints `GroupBackground`, not `ElevatedBackground`. When WS-9D lands, `group` and `list` take `GroupBorder` and `RadiusGroup`. Ruling requested from the coordinator: WS-9D may make that second, token-swap-only edit in `components.rs` if WS-2C has merged by then. | X3. |
| 5 | **WS-1D2** | Task 5 (colours): alongside text-on-accent and text-on-selection, say in the contract that `SystemColor::Link` is "the accent as text" on platforms whose links follow the accent (Windows, GNOME) and tell the coordinator the final names, because the Fluent preset switches `on_accent` to the new colour. | §2.4. On Windows dark, text on the accent fill is black. |
| 6 | **WS-1D2 or coordinator ruling** | `Surface::corner_radius` and `border_width` in `view/containers.rs` take `impl Into<Length>` (they take `f32` today). It is a two-signature change in a WS-1 file that WS-9D needs. Either WS-1D2 makes it, or WS-9D is granted the exception. | Backlog: Surface radius and border tokens. |
| 7 | **WS-5D** | Four additions: (a) resolve `SystemColor::Accent` to WinUI's accent fill shades and `Link` to its accent text shades (§2.4), landing after WS-1D2's text-on-accent colour; (b) honour alpha in border colours (W4); (c) paint the client area with the preset's window colour, not the classic face colour (W4); (d) report `ScrollMetrics { gutter: SM_CXVSCROLL, overlay: false }` until thin overlay scroll bars exist (W5). The "gallery right column clipped" item already assigned to it is caused by (d) and is fixed in layout by WS-9D. | §1.4. |
| 8 | **WS-6D** | Tell the coordinator the exact palette it exposes after libadwaita: `Accent` → `accent_bg_color`, `Link` → `accent_color`. WS-9D's `AccentText` maps to `Link`. Also report the scroll gutter (zero, overlay). | L2. Already assigned in substance; this pins the mapping. |
| 9 | **WS-4D** | Report `layout_metrics().sidebar_row_height` from the user's sidebar icon size, and `ScrollMetrics` from `NSScroller.preferredScrollerStyle` (a legacy scroller takes a gutter). | §2.3; the macOS half of W5. |
| 10 | **WS-7D** | (a) Install Cantarell or Adwaita Sans in the Linux runner image before blessing wave 4 baselines (L3). (b) Capture the theme example under `Theme::system()` as well as the kit on every platform. (c) Expect about 55 new scene names from WS-11C (§3) and the retirement of today's `gallery`, `theme` and `settings` scenes. | §1.5; today no Windows or Linux capture shows the platform preset's tokens. |
| 11 | **WS-11B** | No change in scope. Use `AccentText` for accent-coloured labels once WS-9D lands (a follow-up for whoever merges second), and do not stretch push buttons to their column on macOS (M5). | X4, M5. |
| 12 | **WS-3B** | Apply `Theme::window_background` when the theme in scope at a window's root has one: emit the window's background as that colour and re-emit on theme or appearance change. About ten lines in `runtime/windows.rs`; WS-9D supplies the field and a headless test. Alternatively grant WS-9D the same one-off exception WS-9A had. | X5. |
