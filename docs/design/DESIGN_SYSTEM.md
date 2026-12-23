# Aluminium design system: addendum to the design review

Date: 2026-12-12 · Written against `main` at `4739d43` (tag `wave2-done`).

This addendum answers the owner's requirement of 2026-12-12: examples and test windows look bare because they are unstyled defaults, so Aluminium needs (i) a platform-default design system, (ii) a platform-agnostic, parameterised design kit, and (iii) one information architecture per app that renders in each platform's paradigm. It extends `DESIGN_REVIEW.md` and does not replace it. The wave 3+ plan in that document is amended to match (its §4 and §5 are the plan of record).

**How this was done.**

- All nine Rust examples were run headless (`ALUMINIUM_HEADLESS=1`, all exit 0) and natively on this Mac (Darwin 27.2.0), and each window was captured with `screencapture -l`. The captures are in `docs/design/screens/*-before-macos.png`. The windows were not frontmost when captured, so the traffic lights are grey.
- Read in full: `crates/aluminium-core/src/theme/**`, `metrics.rs`, `app.rs`, the `view/` builders, `tree/mod.rs`, `docs/THEMING.md`, `docs/LAYOUT_AND_STYLE.md`, the capability and Phase C sections of `docs/BACKEND_CONTRACT.md`, the examples, and the wave 2 follow-up list.
- The three backends, the test kit and CI were surveyed by reading code, not by running it, for what they support today (§1.3).
- One throwaway spike was built and deleted: a System Settings-style grouped form made by hand from today's primitives (§1.2). Only its screenshot is kept.

**What was not done.**

- Nothing was run on Windows or Linux in this pass. Statements about how examples look there come from reading the backends.
- Platform guideline numbers in §3 and §6 (HIG, Fluent, GNOME HIG) are quoted from memory of the published guidance. None was measured. Each table says so, and the plan has the backends measure or confirm them before they are relied on.
- No part of the design below is implemented.

---

## 1. What exists, and why it looks bare

### 1.1 Findings from the examples

| ID | Finding | Evidence |
|---|---|---|
| B1 | **Content does not fill the window.** The window root is an implicit `Column` and the app's view is its child with automatic height, so the app's root takes its content height. `justify(Center)`, `Spacer` and a growing `Scroll` at the root do nothing vertically. Every example hugs the top edge above a dead void. The todo footer floats under the header, and the calculator's keypad does not fill the window although its doc comment says it does. | `core/runtime/windows.rs:386-395`; `counter.layout.txt` (label at y=20 at 200×150, 320×220 and 1280×900); `todo.layout.txt` (`Scroll #5 [16,151 348x0]`); `calc-before-macos.png` |
| B2 | **No window chrome beyond a title bar.** There is no toolbar, unified title bar, sidebar or split view in the protocol. `Window` has six options. The gallery uses a transparent title bar and pads by a constant (`TRANSPARENT_TITLEBAR_INSET = 28.0`), so its heading sits a few points under the traffic lights. | `core/app.rs:10`, `15-28`; `gallery-before-macos.png` |
| B3 | **Every number is hand-tuned.** The nine examples contain 89 literal spacing, size and font-size arguments. Gaps use nine different values (2, 4, 6, 8, 10, 12, 14, 16, 20). Window padding is 12, 16 or 20 depending on the example. Nothing reads a platform metric. | `grep` over `examples/*-rs/src/main.rs` |
| B4 | **Typography is ad hoc.** Headings use eight different literal sizes (15 to 30pt) with `.bold()`. Only `theme-rs` uses `TextRole`. Several windows repeat their title as a large in-content heading ("Todos" under a title bar that says "Todos"). | same; `todo-before-macos.png`, `temperature-before-macos.png` |
| B5 | **Colours are literals.** Eight of nine examples use no token or system colour; there are 19 `Rgba` literals. Secondary text is `Rgba::rgb(130, 130, 130)`, which does not adapt to dark mode or increased contrast. | `todo-rs:100`, `crud-rs:218`, `colors-rs` |
| B6 | **Nothing is grouped.** Sections are a bold label followed by loose controls. The gallery's three columns have different widths and no containers or separators. The crud form is bold labels stacked over 180pt fields beside a full-width list. | `gallery-before-macos.png`, `crud-before-macos.png` |
| B7 | **Edges and baselines do not align.** Label text starts 2pt inside its frame (the cell inset), so text sits at x=18 while field and button bezels start at x=16: a ragged leading edge in every window. Rows centre-align a 24pt field against a 27pt button instead of aligning baselines. | `todo.layout.txt` (`TextInput [16,64 293x24]`, `Button [317,62 47x27]`); `core/metrics.rs:117-120` |
| B8 | **Lists are impersonated.** There is no list or selection component, so crud renders rows as full-width push buttons with centred text and marks the selection with a "▸" character. Todo rows are a checkbox and an "✕" button. | `crud-rs:235-262`; `crud-before-macos.png` |
| B9 | **Empty states are one grey sentence** at the top-left, with no icon, title or action. | `todo-before-macos.png` |
| B10 | **Commands are all in-content push buttons.** No example defines a menu item, toolbar item, shortcut or default button. Delete has no destructive role and no confirmation. | `crud-rs:172-192` |
| B11 | **Hacks stand in for missing primitives.** The colour swatch is four lines of "█" characters with visible seams. Tic-tac-toe cells and calculator keys are 24pt push-button bezels floating in larger cells, because an AppKit bezel does not stretch. | `colors-before-macos.png`, `tictactoe-before-macos.png` |
| B12 | **Icons exist on one platform.** `Image::symbol` is an SF Symbol name; Windows and GTK render nothing. | `core/protocol.rs:894` |

Four of the nine captures (all are in `docs/design/screens/`):

| Contacts (crud) | Todos |
|---|---|
| ![crud](screens/crud-before-macos.png) | ![todo](screens/todo-before-macos.png) |
| **Gallery** | **Calculator** |
| ![gallery](screens/gallery-before-macos.png) | ![calc](screens/calc-before-macos.png) |

The examples are not careless. They show that an app author who writes ordinary code gets this result, because the toolkit has controls and a flexbox but nothing between them: no spacing semantics, no containers, no chrome, no components.

### 1.2 What is reachable today

A spike rebuilt a settings pane as a grouped form using only `Surface`, `Row`, `Divider`, text roles and colour tokens:

![Hand-built grouped form on macOS](screens/spike-grouped-form-macos.png)

It took about 50 lines of helper code and more than a dozen hand-tuned numbers (row insets, header indent, group radius, fill alpha). So the target look is reachable on AppKit with what exists. What is missing is the layer that makes it the default: the numbers should come from the platform, the structure from a `Form`, and the same code should produce a Fluent card list on Windows and a boxed list on GNOME.

### 1.3 What the engine and backends provide today

| Piece | State at `wave2-done` |
|---|---|
| Theme engine (`core/theme/**`) | Complete as data: 16 colour tokens, 9 text roles, spacing scale (7 steps), 3 radii, one border width, 3 control heights, focus ring, motion, `Components` tables for 8 controls, `ControlStyle { Auto, Native, Themed }`, `ThemeScope`, reactive resolution. Presets `Theme::system()` and `Theme::aluminium()`. |
| Themed controls | Not built. `ControlStyle`, `Components` and `ThemeMetrics` are data only (WS-2 Phase B). |
| `PlatformMetrics` | Control chrome and default sizes, body font, system colours. **No spacing or margin values.** macOS measures real controls; Win32 measures some; GTK measures at startup. |
| Text | Regular and bold only in the protocol. `FontWeight(u16)` in the theme collapses to bold at 600 and above. No line-height prop. |
| Menus, alerts, pointer, `Shape`, shadow, opacity, transactions, environment (#12) | In the core and headless only. **No native backend implements any of them** or sets any of the 14 capabilities; each hits its `unhandled!` arm. No backend implements the waker. |
| Window chrome | macOS honours all six options. Win32 ignores `titlebar_transparent`, `movable_by_background` and `Solid`; Mica reaches the title bar only, because the client area paints opaque. GTK ignores all three. |
| Windows drawing | GDI only. No Direct2D, DirectComposition, corner radius or alpha. comctl32 v6 is activated; dark title bar and dark common-control themes are in. |
| Linux | GTK 4.10, no libadwaita, no header-bar customisation. System colours come from the GTK theme's named colours (libadwaita names first, then the classic `theme_*` ones), are read for light and dark at startup, and are re-applied when the appearance or theme changes (WS-6 Phase C); `PlatformMetrics::system_color` keeps the startup palette. |
| Widget kinds | 17. No list, table, tabs, split view, toolbar, search field, segmented control or popover. |
| Tests | Headless goldens (layout, mutations, scenarios), 30 native conformance scenarios, accessibility dumps. **No pixel goldens.** CI runs on `-latest` runner images. |

---

## 2. The model: three layers and how they fit

### 2.1 Vocabulary

These six terms are used strictly in the rest of this document and should be used the same way in code and docs.

| Term | Definition | Examples | Lives in |
|---|---|---|---|
| **Token** | A named value with no geometry or behaviour of its own. Themable. | `ColorToken::Accent`, `TextRole::Headline`, `Space::Md`, `Radius::Medium`, `Elevation::Overlay`, motion durations | `Theme` |
| **Platform metric** | A value the platform dictates and the backend reports. Not themable in the native tier. | control chrome and sizes (exists); window margin, control gap, row height, baseline offsets (new) | `PlatformMetrics` |
| **Component style** | A per-state table that maps tokens onto the parts of one themed control or container. | `components.button.prominent`, `components.group`, `components.list_row` | `Theme::components` |
| **Layout primitive** | A view that owns spacing and alignment, paints nothing and means nothing. Its numbers are tokens or metrics, never literals. | `VStack`, `HStack`, `Inset`, `Grid`, `Page` | core, `components/layout` |
| **Control** | Something the user operates. Rendered in the native or themed tier (review §3.1). | `Button`, `TextInput`, `Switch` | core, `view` and `controls` |
| **Semantic component** | A view that states what a piece of UI *is*. An idiom-aware presenter decides its structure on each platform. | `Form`, `Section`, `Field`, `NavigationSplit`, `Toolbar`, `List`, `EmptyState`, `Alert` | core, `components/content` and `components/shell` |

Two further terms name the bundles:

- An **idiom** is a platform's set of conventions: button order, where commands surface, how a form is laid out, how settings are presented. It is data (`Idiom`), carried by the theme.
- A **design system** is a `Theme` whose tokens, component styles, layout metrics and idiom agree with each other. `Theme::system()` is the platform-default design system. A `DesignKit` builds a custom one.

### 2.2 The layers

```
 App code
   │  semantic components   Form · NavigationSplit · Toolbar · List · Alert      what it is
   │  layout primitives     VStack · HStack · Grid · Page                        where it goes
   │  controls              Button · TextInput · Switch      native | themed     what you operate
   ▼
 Theme  =  tokens + component styles + layout metrics + idiom                    how it looks and behaves here
   ├─ Theme::system()        (i)  platform-default design system: macOS, Fluent, Adwaita
   └─ DesignKit{…}.build()   (ii) parameterised kit: same engine, your parameters
   ▼
 PlatformMetrics · Capabilities                                                  what this backend is and can do
   ▼
 Mutations → AppKit · Win32 · GTK · headless
```

1. **The engine (exists).** Tokens, `Theme`, `ThemeScope`, `Color`, `TextRole`, `ControlStyle`, `Components`, `PlatformMetrics`. Nothing in it is replaced. It gains two fields on `Theme` (`layout`, `idiom`), a few token groups (§4.1) and container component styles.
2. **The platform-default design system (new).** `Theme::system()` stops being one macOS-shaped preset scaled to the body font. It becomes the preset for the running platform: system colours, the platform type ramp, the platform's layout metrics, its idiom, and component styles for the pieces the platform has no native widget for. With it, ordinary code looks native without numbers (§3).
3. **The design kit (new).** `DesignKit` is about a dozen parameters. `build()` derives a complete `Theme` from them and selects the themed control tier. An app sets it with the existing `App::theme` or `ThemeScope` (§4).

Semantic components and layout primitives sit above both and read whichever theme is in scope. An app written with them looks native under `Theme::system()` and branded under a kit, with no change to its structure.

### 2.3 How one component reaches three platforms

A semantic component is rendered in one of three ways. The rule for choosing is fixed, so that authors of new components do not re-decide it.

| Mechanism | Used for | How |
|---|---|---|
| **Native peer** | Window chrome and transient system surfaces: toolbar, title bar, split-view divider, menus, alerts, file panels, GNOME toasts. | The core emits a semantic mutation or kind (`SetToolbar`, `SplitView`, `ShowAlert`). A backend that declares the capability renders the platform's own object. |
| **Idiom-driven composition** | Content structure: forms, sections, rows, lists, empty states, banners. | Written once in the core from layout primitives, controls and `Surface`. The presenter reads `theme.idiom` and `theme.layout` to choose structure and spacing. A `SurfaceRole` prop lets the backend paint the platform's own group, sidebar or card background. |
| **Fallback composition** | A native peer the backend lacks (a toolbar on Win32, a split view without libadwaita). | The same generic composition the design kit uses, styled by `theme.components`. Chosen by `Capabilities`. There is no third code path. |

Content is composed rather than delegated to native containers such as `NSGridView` or `AdwActionRow` for three reasons. It must host arbitrary app views. The core already owns layout, and a native container that lays out its own children would fight it (this was C5). And the headless backend must see the same tree as the native ones, or the tests stop meaning anything.

Text editing, scrolling, menus, dialogs, tooltips and the accessibility tree stay native in every case, as review §3.1 decided.

### 2.4 Idiom follows the platform even under a custom kit

A kit changes appearance. It does not change behaviour conventions. Under `DesignKit::aluminium()` on macOS the dialog's default button is still on the right, commands are still in the global menu bar and Settings still opens with ⌘,. `DesignKit::build()` therefore sets `idiom` to `Idiom::platform()`. An app may override presentational fields (form style, label alignment) but the behavioural ones (button order, menu placement, shortcuts) are documented as not to be overridden.

### 2.5 Components must be data-shaped

The review's §3.3 puts the JavaScript reactive graph in JavaScript and sends op batches to the core. The review's WS-2 Phase B then dispatches the control tier inside the Rust builders, above that seam. As planned, a JavaScript app would get no themed controls, and would get none of the components in this document, unless they were written a second time in TypeScript.

This addendum closes that gap with one rule and one phase:

- **Rule (from wave 3):** every themed control, layout primitive and semantic component is defined by a plain-data props struct, named slots for child content, and events. Internally it is an ordinary Rust builder function. It takes no arbitrary closures other than event handlers and slot content.
- **Phase (WS-3 Phase B, wave 4):** the core gains a composite host. Each component is registered as a `NodeKind` on the tree-ops seam and expanded below it, and theme and token resolution move below the seam as well (`Op::SetTheme`, token-valued colours and lengths in ops). The Rust builders become thin typed wrappers over the same kinds, so parity between Rust and TypeScript is structural.

The rule costs nothing now and keeps wave 3 parallel. The phase is what makes the design system available to Node and Bun (decision D7).

---

## 3. The platform-default design system

For each platform this section says what "polished and native by default" means, which pieces are native, themed or composed, and what the backend must report. The spacing numbers are consolidated in §6.1.

### 3.1 macOS

**Target.** An Aluminium app is indistinguishable in structure and rhythm from a current AppKit app: System Settings for forms, Finder and Notes for sidebars and toolbars.

| Area | Default | Mechanism |
|---|---|---|
| Controls | AppKit controls at measured sizes (exists). | native |
| Window | Unified title bar and toolbar; full-size content under it when a sidebar is present; frame autosave. | native peer (`NSToolbar`, `fullSizeContentView`) |
| Sidebar | Full-height vibrant sidebar, source-list rows, collapsible, toggle in the toolbar. | native peer for the split and material; composed rows |
| Inspector | Trailing split item with a toolbar toggle. | native peer |
| Forms | Grouped rows in the System Settings manner for settings and panes; a right-aligned label column for dialogs and narrow inspectors. | composition; `SurfaceRole::Group` |
| Lists | Inset rounded selection, 24/28/32pt rows by control size. | composition in v1; `NSTableView` when the virtualised kind lands |
| Commands | Global menu bar holds every command. The toolbar shows a subset. | native peer |
| Alerts, dialogs | `NSAlert` and custom sheets attached to their window. | native peer |
| Settings | A separate Settings window opened with ⌘, . | native window; composed content |
| Type | The `NSFont.TextStyle` ramp, which `system_type_scale()` already holds. Semibold where AppKit uses it. | needs numeric weights in the protocol |
| Icons | SF Symbols. | native |
| Materials | Sidebar, popover and glass materials (the backend already probes for `NSGlassEffectView`). | native |

**Gaps to close:** `NSToolbar`, split view, sidebar and inspector items, unified title bar, safe-area insets instead of the 28pt constant, numeric font weights, alignment-rect insets and baselines in `ControlMetrics`, layout metrics, and all of #12.

### 3.2 Windows

**Target.** A Windows 11 app in the Fluent 2 / WinUI 3 manner: Mica window, 32px controls with 4px corners, Segoe UI Variable, a left navigation pane, a command bar, Settings-style cards. The window host stays Win32, as the review decided.

What Win32 can reach natively, and what has to be drawn:

| Piece | Reachable from Win32? | Plan |
|---|---|---|
| Window frame, rounded corners, shadow, snap layouts | Yes (DWM). | native |
| Light and dark title bar, caption colour | Yes (`DWMWA_*`). Done in WS-5B. | native |
| Mica backdrop | Yes (`DWMWA_SYSTEMBACKDROP_TYPE`, Windows 11 22H2). Today it shows in the title bar only. | native, once the client area is composited (WS-5C) |
| Title bar with app content (search, back, tabs) | Yes, by hand: extend the frame, handle `WM_NCCALCSIZE` and `WM_NCHITTEST`, return `HTMAXBUTTON` so the snap flyout works. | WS-5 Phase D |
| Segoe UI Variable and Segoe Fluent Icons | Yes, system fonts on Windows 11. Windows 10 has Segoe UI and Segoe MDL2 Assets. | native text |
| Accent colour, light and dark, contrast themes, text scale, animation setting | Yes. | `EnvironmentChanged` (WS-5C) |
| Text editing and the IME | Yes (`EDIT`). | native editor inside themed chrome (review §3.1) |
| File dialogs | Yes (`IFileDialog`), current look. | native |
| Menus and context menus | `HMENU` gives native behaviour and keyboard handling but the Win32 look, not a Fluent flyout. | native `HMENU` now; a themed flyout is a later option (D2) |
| Alerts | `TaskDialog` is native but pre-Fluent. `ContentDialog` exists only in XAML. | themed in-window dialog by default; `TaskDialog` available (D2) |
| Scroll bars | Classic bars only. Fluent's thin overlay bars are XAML. | native scrolling with a themed overlay indicator (WS-5D) |
| Button, checkbox, radio, toggle, slider, progress, combo box, number box | comctl32 v6 look, no toggle switch, patchy dark mode. | **themed tier**, Fluent preset |
| NavigationView, CommandBar, InfoBar, SettingsCard, TabView, TeachingTip | XAML only. | core compositions |

"Platform-default" on Windows therefore means: native window, text, input, menus and file dialogs, with controls and containers drawn by Aluminium from a Fluent preset. That is the same trade Microsoft's own non-XAML apps make. It also means the Windows default leans on the themed tier being very good, which is the largest quality risk in this plan (D2, D4).

**Gaps to close:** a composited `Surface` (radius, alpha, shadow, `Shape`, transitions), the themed controls, the Fluent preset, icons from Segoe Fluent Icons, the custom title bar, Mica under the client area, and all of #12.

### 3.3 Linux

**Target.** A GNOME app as the GNOME HIG describes it: header bar instead of title bar and menu bar, boxed lists, a primary menu, toasts, adaptive layouts. In practice that look *is* libadwaita.

| Area | With libadwaita | Without libadwaita (plain GTK 4) |
|---|---|---|
| Window | `AdwApplicationWindow`, `AdwToolbarView`, `AdwHeaderBar` | `GtkHeaderBar`, older styling |
| Sidebar and split | `AdwNavigationSplitView`, `AdwOverlaySplitView`, adaptive collapse | `GtkPaned`; collapse is fallback composition |
| Forms | Boxed-list look from the stylesheet (`.card`, `.boxed-list`) | fallback composition styled by the kit |
| Alerts, dialogs | `AdwAlertDialog`, `AdwDialog` | `GtkAlertDialog`, `GtkWindow` |
| Settings | `AdwPreferencesDialog` | fallback composition |
| Toast, banner, empty state | `AdwToast`, `AdwBanner`, `AdwStatusPage` | fallback composition |
| Dark mode, accent, contrast | `AdwStyleManager` (accent from 1.6) | read the settings portal by hand |
| Type and spacing | libadwaita style classes and stylesheet | GTK defaults |

Without libadwaita there is no second set of native presenters. The right-hand column is the same fallback composition every platform uses when a native peer is missing (§2.3). It is correct and themable, but it is Aluminium's look, not GNOME's. So "native on Linux" means libadwaita; without it the honest description is "GTK controls in an Aluminium-styled shell" (D1).

**KDE.** A libadwaita app on Plasma looks like a GNOME app, as every libadwaita app does. Aluminium does not imitate Breeze. It follows what the desktop portal reports (light or dark, accent, contrast, reduced motion) and the desktop's window-button layout, so an app is a polite guest. A Qt or Kirigami backend is not planned (D3).

**Gaps to close:** libadwaita adoption, header bar and split views, real system colours and accent, icons from the symbolic icon theme, and all of #12.

### 3.4 What `Theme::system()` becomes

```rust
impl Theme {
    /// The platform-default design system for the running backend.
    pub fn system() -> Theme;                 // picks one of the three below from PlatformMetrics::platform()
    pub fn macos() -> Theme;                  // available everywhere, for tests and previews
    pub fn fluent() -> Theme;
    pub fn adwaita() -> Theme;
}
```

Each preset is data: system-colour palette, the platform type ramp, `LayoutMetrics` marked "ask the platform" where the backend can measure, the platform `Idiom`, and component styles for composed pieces. `ControlStyle::Auto` keeps its meaning and its table from review §3.1. The headless backend defaults to `Theme::macos()` with `DefaultMetrics` so existing goldens do not move, and tests can select the other two to check each idiom on any host.

---

## 4. The design kit

### 4.1 Parameters

A kit is small on purpose. Each parameter drives one token group, and each group already exists in `Theme` or is added here.

| Parameter | Type | Derives | Status of the token group |
|---|---|---|---|
| **Accent** | a seed colour, or `Accent::System` | `accent`, `on_accent`, `focus_ring`, `link`, selected fills, each moved along the seed's OKLCH lightness to its contrast target | exists; add `Link`, `SelectedBackground`, `SelectedLabel` tokens |
| **Neutral ramp** | hue, chroma and contrast | a continuous OKLCH neutral ramp per appearance, sampled for labels, backgrounds, separators and state fills | exists; add `GroupBackground`, `SidebarBackground`, `Placeholder`, `Scrim` |
| **Status colours** | optional seeds | `danger`, `warning`, `success`, `info`, plus a subtle background for each | exists; add `Info` and the subtle variants |
| **Radius scale** | base radius and a style (`Sharp`, `Rounded`, `Pill`) | `none`, `small`, `medium`, `large`, `xl`, `full` | extend `Radii` from 3 steps to 6 |
| **Density** | `Compact`, `Regular`, `Comfortable`, or a factor | the spacing scale, control heights, row heights, `LayoutMetrics` | spacing and heights exist; `LayoutMetrics` is new |
| **Type scale** | family, base size, ratio, weights | the nine `TextRole`s with line heights | exists; the protocol needs numeric weights and line height |
| **Elevation** | `Flat`, `Shadow` or `Tinted` | five levels: none, raised, overlay, dialog, drag | new token group; today a shadow is a literal inside one state style |
| **Stroke** | width and contrast | `hairline`, `regular`, `strong` border widths and colours | extend the single `border_width` |
| **Motion** | speed factor and easing family | `short`, `medium`, `long`, easing; zero under reduced motion | exists |
| **Focus ring** | width, offset, colour, style | focus tokens used by every themed control | exists |
| **Contrast** | `Standard`, `High`, or follow the system | stronger strokes and label colours | new, driven by `EnvironmentChanged` |

Colour ramps are continuous curves in a perceptual space (OKLCH), so that lightness changes evenly and the light and dark ramps mirror each other. There are no fixed reference steps. Each token samples its ramp where its contrast target lands, so every text colour passes by construction. `on_accent` is chosen by contrast, not assumed white.

### 4.2 How a preset is defined

Three forms, from least to most control:

```rust
// 1. Parameters only. This is what most apps and all built-in presets use.
let theme = DesignKit::new("Tangerine")
    .accent(Rgba::rgb(0xE8, 0x59, 0x0C))
    .neutral(Neutral::tinted(40.0, 0.02))
    .radius(RadiusScale::rounded(10.0))
    .density(Density::Comfortable)
    .type_scale(TypeRamp::new(FontFamily::System, 14.0, 1.2))
    .elevation(ElevationStyle::Shadow)
    .build();

// 2. Parameters, then edits to the generated theme (the existing Theme API).
let theme = DesignKit::aluminium().build()
    .with_color(ColorToken::Danger, Color::adaptive(RED_600, RED_300));

// 3. A file with the same fields, for designers and for the TypeScript API.
let theme = DesignKit::from_toml(include_str!("brand.kit.toml"))?.build();
```

`DesignKit` is plain data with `serde` derives behind the existing `wire` feature, so the TypeScript shape is the same object. `DesignKit::validate()` returns warnings rather than failing: label on background below 4.5:1, a focus ring below 3:1 against its surroundings, a hit target below the platform minimum.

Built-in kits: `DesignKit::aluminium()` (the house style; `Theme::aluminium()` becomes `DesignKit::aluminium().build()`), and `DesignKit::fluent()`, which backs `Auto` on Windows and replaces the "Fluent-flavoured preset" in WS-2 Phase B.

### 4.3 How a kit drives the themed controls

```
 DesignKit parameters
   → OKLCH ramps              continuous neutral ramp and accent/status seeds, per appearance
   → semantic tokens          Palette, TypeScale, ThemeMetrics, Elevation, Motion    (Theme)
   → component styles         Components: per control, per variant, per state        (Theme)
   → themed controls          state machines in controls/** read the resolved style
   → Surface, Shape, Label    props and frames, through the existing protocol
```

Three properties already hold and must be kept:

- Component styles are written against tokens, never copied values (`theme/presets.rs`: "never copied values"). A kit therefore only has to produce tokens; the same `Components` table serves every kit.
- Resolution is reactive. Switching a kit patches props and, if metrics changed, frames. Nothing is rebuilt.
- A themed control sits beside a native one without clashing, because under `Theme::system()` its tokens are the platform's own colours and metrics.

`Components` gains container styles so that composed pieces are kit-driven too: `group`, `list_row`, `sidebar_row`, `toolbar`, `toolbar_item`, `tab`, `segmented`, `search_field`, `banner`, `toast`, `badge`, `dialog`.

---

## 5. Semantic information architecture

### 5.1 Principle

An app is described once, in terms of what its parts are: commands, navigation, content, settings. Each platform presents those parts where its users expect them. The description never says "menu bar", "hamburger" or "right-hand button".

Three contracts make this work:

1. **Commands are declared once.** A `Command` has an id, title, icon, shortcut, role, and reactive enabled and checked state. Toolbars, menus, context menus and buttons refer to commands. The idiom decides where each surfaces. A test asserts that every declared command is reachable on every idiom.
2. **Actions have roles, not positions.** Dialog and alert buttons are `Default`, `Cancel`, `Destructive` or `Alternate`. The presenter orders them and binds Return and Escape.
3. **Navigation is a selection plus a destination.** A sidebar, a tab strip and a navigation stack are three presentations of "one of these is current". The app binds one selection signal.

### 5.2 Components and their platform mapping

The first column is the contract, which is identical everywhere. "Composition" means composed in the core under that platform's idiom and component styles.

| Component | Contract | macOS | Windows | Linux (libadwaita) |
|---|---|---|---|---|
| **App** | Name, commands, windows, settings, about. | `NSApplication`; global menu bar; may stay running with no windows. | No menu bar by default; quits with the last window. | `AdwApplication` with an app id; primary menu; quits with the last window. |
| **Window** | Title, subtitle, toolbar, content, minimum size, restored frame. | `NSWindow`, unified toolbar, full-size content with a sidebar. | Win32 frame, Mica, title bar with icon and title; taller title bar when it hosts content. | `AdwApplicationWindow`, `AdwToolbarView`, `AdwHeaderBar`. |
| **NavigationSplit** | Sidebar, content, optional detail. A selection drives the content. Collapsible; widths persist; collapses to a stack at compact width. | Sidebar split item, vibrant and full height; toggle in the toolbar. | Left navigation pane: open, compact (icons) or overlay by width. Composition. | `AdwNavigationSplitView`; `AdwOverlaySplitView` for utility panes. |
| **Sidebar** | Sections of items: icon, title, badge. Single selection. Keyboard navigation. | Source-list rows; row size follows the system sidebar setting. | Navigation items with the accent selection indicator; Settings pinned at the foot. | `.navigation-sidebar` rows. |
| **Tabs** | Peer views, one current. | Segmented control in the toolbar or above the content. | Selector bar above the content, or top navigation. | `AdwViewSwitcher` in the header bar, moving to a bottom bar when narrow. |
| **Toolbar** | Items are commands with a placement: `Navigation`, `Primary`, `Secondary`, `Principal`, `Search`. Overflow is automatic. | `NSToolbar`; overflow chevron. | Command bar in or under the title bar: icon and label for primary commands, "…" overflow. Composition. | Header bar: start and end packing; secondary items in the primary menu. |
| **Commands and menus** | Declared once; reachable everywhere. | Global menu bar holds all of them, grouped App, File, Edit, View, Window, Help. | Command bar, overflow and context menus. An in-window menu bar is opt-in for document apps. | Header-bar buttons, primary menu, context menus, and a shortcuts window. |
| **Inspector** | Trailing pane with a toggle. Hides at compact width. | Inspector split item. | Right pane; overlays the content when narrow. Composition. | `AdwOverlaySplitView` at the end; a sheet when narrow. |
| **Form, Section, Field** | A section has a title and footer. A field has a label, a control, help text, an error and a required flag. | Grouped rows (label leading, control trailing), or a right-aligned label column in dialogs. | Label above control for data entry; settings cards (title and description leading, control trailing) for settings. | Boxed list rows: title and subtitle leading, control trailing. |
| **List, Table** | Keyed rows, single or multiple selection, activation, sort, context menu, empty state. | Inset rounded selection; optional column headers. | 40px rows with hover and selected fills and the accent indicator. | Boxed list for short lists; plain rows with separators for long ones. |
| **EmptyState** | Icon, title, message, primary action. | Centred, secondary colours. | Centred glyph, subtitle, body and button. | `AdwStatusPage` look. |
| **Settings** | Panes, each a title, an icon and a `Form`. Changes apply at once; there is no OK or Cancel. | A separate window, ⌘, ; toolbar tabs for a few panes, a sidebar for many; the window title is the pane's name. | A Settings page inside the app's navigation, or a modal window for apps without navigation. | `AdwPreferencesDialog`, Ctrl+, , listed in the primary menu as Preferences. |
| **Alert** | Title, message, buttons by role, optional suppression checkbox. Return is the default; Escape cancels. A destructive button is never the default. | `NSAlert` as a sheet. Default rightmost, Cancel to its left. | In-window dialog over a dimmed window. Primary leftmost, Cancel rightmost, equal widths. | `AdwAlertDialog`. Cancel first, the suggested or destructive response last. |
| **Dialog** | Title, custom content, actions by role. | Sheet. | In-window dialog, or an owned modal window. | `AdwDialog`; a bottom sheet when narrow. |
| **Banner** | A persistent inline message with a severity, an action and a dismiss button. | Strip under the toolbar. Composition. | Info bar. Composition. | `AdwBanner`. |
| **Toast** | A transient message with at most one action (typically Undo). Queued, announced to assistive technology. | Bottom-centre capsule over the content. Composition; macOS has no native equivalent. | Bottom overlay bar. Composition. | `AdwToast`. |
| **StatusBar** | Leading and trailing status items. | Bottom bar at small control size. Composition. | Status strip. Composition. | Bottom bar of the `AdwToolbarView`; GNOME apps use it sparingly. |
| **Progress** | Determinate or indeterminate; inline, in the toolbar, or blocking with Cancel. | Bar or spinner; a sheet when blocking. | Themed bar or ring; a dialog when blocking. | `GtkProgressBar` or spinner; a dialog when blocking. |

### 5.3 What is identical and what differs

| Aspect | Identical on every platform | Differs by idiom |
|---|---|---|
| Structure | The component tree: which sections, fields, panes, commands and destinations exist. | Nothing. |
| State | Selection, values, enabled and checked state, validation, what is open. | Nothing. |
| Semantics | Roles, labels, keyboard reachability, the accessibility tree's shape. | The platform's own role names. |
| Commands | The set of commands and what each does. | Where each surfaces; the modifier (⌘ or Ctrl); standard items the platform adds. |
| Dialogs | Which buttons exist and their roles. | Order, alignment, width, sheet versus in-window. |
| Forms | Fields, grouping, help and error text. | Label position, row chrome, spacing, whether a group is a card. |
| Navigation | Destinations and the current one. | Sidebar, pane or switcher; how it collapses. |
| Settings | Panes and their forms. | Window, page or dialog; how it is opened. |
| Look | Nothing. | Type, colour, metrics, materials, icons. |

### 5.4 What the IA does not abstract

- **Copy.** macOS uses title case for commands and buttons; Windows and GNOME use sentence case. The toolkit does not rewrite strings. Components would accept a per-platform variant where it matters (a proposed `Text::per_platform`).
- **Platform-only features.** Dock menus, jump lists, system-tray icons and the like get their own APIs later, outside the IA.
- **Bespoke layouts.** A calculator keypad or a game board is built from layout primitives and controls. The IA covers the shell and the common content patterns.

### 5.5 What the IA needs from the protocol

New in WS-1 Phase D, each with a capability flag, a headless reference and a contract paragraph:

- Window style and chrome: unified title bar, full-size content, title and subtitle, `Mutation::SetToolbar` with a toolbar model shaped like the menu model.
- `Event::WindowInsetsChanged`: the area covered by the title bar and window buttons, replacing the 28pt constant.
- `WidgetKind::SplitView` with native dividers, collapse and persisted positions.
- An overlay layer per window for toasts, in-window dialogs and popovers (the review listed overlays as out of plan; they are now needed).
- `Prop::SurfaceRole(Group | Sidebar | Toolbar | Card | Banner | Popover)`, generalising `Material`, so backends paint the platform's own background for each.
- `Icon`: a semantic icon vocabulary (about 80 names such as `Add`, `Delete`, `Search`, `Settings`, `Sidebar`) mapped to SF Symbols, Segoe Fluent Icons and the symbolic icon theme, with a bundled fallback set (D8).
- Numeric font weight and line height.
- Readbacks for the polish checks: a control's first baseline and alignment rect in `WidgetSnapshot`, and window capture in the test driver.

The metric types themselves (`LayoutMetrics`, `ControlMetrics` text inset and alignment-rect insets, `PlatformMetrics::layout_metrics()` and `platform()`) are not protocol. WS-9 Phase A adds them with defaults, and each backend reports real values in its Phase D.

---

## 6. Layout and spacing semantics

The aim is that an app author who never types a number gets correct margins, gaps, alignment and hierarchy.

### 6.1 Layout metrics

`LayoutMetrics` is a new group on `Theme`, filled from `PlatformMetrics::layout_metrics()` under `Theme::system()` and from density under a kit.

| Metric (`Space::…`) | Meaning | macOS | Windows (Fluent) | GNOME (libadwaita) |
|---|---|---|---|---|
| `WindowMargin` | Content to window edge. | 20 | 24 | 12 (24 for preference pages) |
| `Control` | Between sibling controls. | 8 | 8 | 6 |
| `Related` | A label to its control; a control to its help text. | 6 | 4 | 6 |
| `Group` | Between groups or sections. | 20 | 24 | 24 |
| `SectionHeader` | A section header to its body. | 6 | 8 | 12 |
| `Button` | Between adjacent push buttons. | 12 | 8 | 6 |
| `RowInset` | Inside a grouped row, horizontal by vertical. | 12 × 8 | 16 × 12 | 12 × 8 |
| `row_height` | Minimum row height. | 24 / 28 / 32 by size | 40 | 50 |
| `content_max_width` | Readable column for forms. | none (windows are sized to content) | 1000 | 600 |
| `sidebar_width` | Minimum, ideal, maximum. | 180 / 220 / 320 | 48 compact, 320 open | 180 / 240 / 320 |
| `min_hit_target` | Smallest clickable extent. | 20 | 32 | 34 |

**These values are starting points recalled from each platform's published guidance. None was measured in this pass.** WS-4, WS-5 and WS-6 Phase D replace them with measured or confirmed values, and a native test asserts that each backend's reported metric matches what its own containers produce (for example, `NSStackView`'s default spacing equals `Space::Control`).

The existing `Spacing` scale (`xxs` to `xxl`) remains for bespoke layouts. `Space` covers both: semantic names and scale steps.

### 6.2 Lengths accept tokens

`.gap()`, `.padding()` and `.margin()` accept `impl Into<Length>` in place of `f32`. A `Length` is points, a `Space` or a `MetricToken`, and is resolved in the core against the theme in scope. `f32` still converts, so existing code compiles. This reuses `theme::Length`, which component styles already use.

### 6.3 Layout primitives

| Primitive | What it does | Defaults |
|---|---|---|
| `VStack`, `HStack` | A `Column` or `Row` with semantic spacing. | Gap `Space::Control`. `HStack` aligns first baselines. |
| `Page` | The content root of a window or pane. | Fills the window, applies `WindowMargin`, clamps to `content_max_width`, scrolls when content overflows, respects window insets. |
| `Inset` | Padding by a `Space`. | — |
| `Grid` | Rows and columns with shared column widths (taffy's CSS grid). | Gaps `Space::Control`. |
| `Group` | A titled container. | `SurfaceRole::Group`, `Space::SectionHeader` under its title. |

`Column` and `Row` keep their current defaults (no gap, no padding) as the raw flexbox layer, so nothing existing moves.

Two fixes ride with these (WS-9 Phase A and B):

- **The app's root view fills the window** (B1). The layout goldens are re-blessed once; todo's `Scroll` and calc's keypad then behave as their comments say.
- **`ControlMetrics` gains a minimum size** that flex shrink cannot go below (wave 2 follow-up: the GTK divider collapsing to 0 at 320 × 400).

### 6.4 Alignment guides

- **Alignment rects.** Layout primitives align the *visible* edge of each control, not its frame. `ControlMetrics` reports alignment-rect insets (AppKit's term) per kind: a label's 2pt cell inset, a button's bezel overhang. This removes the ragged leading edge in B7.
- **Baselines.** `ControlMetrics::text_inset` reports how far a kind's text box sits below the top of its frame, and `TextMeasurer::font_metrics` gives the font's ascent; a control's first baseline is the two added (`ControlMetrics::first_baseline`), so it holds at any font. `Align::Baseline` on a row shifts children so their baselines meet. `HStack` uses it by default; `Field` uses it between a label and its control.
- **Form label column.** In the column style, a `Form` is a grid whose label column is as wide as the widest label in the form, labels are end-aligned and controls share a leading edge. In the grouped style, labels share the leading row inset and controls the trailing one. In the stacked style, the label sits above the control at `Space::Related`.
- **Leading and trailing.** New APIs never say left or right, which lets right-to-left layout arrive later without an API change (review M7).

### 6.5 Typographic hierarchy

- Components choose text roles. A section header is `Headline` on macOS, body-strong on Windows and `.heading` on GNOME; the app writes `Section::new("Library")`.
- `Text::new` is `Body`. An app's own headings use `TextRole`, never a size.
- A window has one title. `Page::title` goes to the title bar on macOS and GNOME and renders as a large in-content title on Windows. Examples stop repeating the window title as a heading (B4).
- Secondary and help text use `ColorToken::SecondaryLabel` through the component, not a literal grey (B5).

### 6.6 Size and density

`ControlSize` becomes an inherited value set by containers: a sidebar and a status bar use `Small` on macOS; a toolbar uses the platform's toolbar size. Components adapt at the existing breakpoints: a `NavigationSplit` collapses, a `Form` in the column style falls back to stacked labels at compact width.

---

## 7. API sketch

Names are proposals for the implementing phases to refine. The TypeScript shape follows from the data-shaped rule in §2.5: props objects, slots as children, handlers as functions.

### 7.1 Before and after: the contacts example

**Before** (`examples/crud-rs`, abridged). Nine hand-tuned spacing numbers, a literal grey, buttons standing in for list rows, no commands:

```rust
Column::new().padding(16.0).gap(12.0)
    .child(Row::new().gap(8.0).align(Align::Center)
        .child(Text::new("Filter:"))
        .child(TextInput::new().placeholder("Surname prefix").bind(filter).grow()))
    .child(Dyn::new(move || if bp.get() == Breakpoint::Compact { /* stack */ } else { /* row */ }).grow())
    .child(Row::new().gap(8.0)
        .child(Button::new("Create").on_click(create).enabled(drafts_filled))
        .child(Button::new("Update").on_click(update).enabled(/* … */))
        .child(Button::new("Delete").on_click(delete).enabled(/* … */)))

// A row is a push button; the selection is a text marker.
Button::dynamic(move || format!("{}{label}", if selected.get() == Some(id) { "▸ " } else { "   " }))
```

**After.** No numbers, no colours, no breakpoint logic. The same definition yields a sidebar, toolbar and menu items on macOS, a navigation pane and command bar on Windows, and a split view and header bar on GNOME:

```rust
fn main() -> Result<(), AluError> {
    let state = Contacts::new();                       // the same signals as before
    App::new()
        .name("Contacts")
        .commands(move || commands(state))             // declared once
        .window(Window::new("Contacts", move || ui(state)))
        .run()
}

fn commands(state: Contacts) -> Commands {
    Commands::standard()                               // the platform's App, Edit, Window, Help
        .group(CommandGroup::File, [
            Command::new("contact.new", "New Contact")
                .icon(Icon::Add)
                .shortcut(Shortcut::primary('n'))      // ⌘N or Ctrl+N
                .on_invoke(move || state.create()),
            Command::new("contact.delete", "Delete Contact")
                .icon(Icon::Delete)
                .role(CommandRole::Destructive)
                .enabled(move || state.selected.get().is_some())
                .confirm(|| Alert::new("Delete this contact?")
                    .message("You can’t undo this action.")
                    .button(AlertButton::destructive("Delete"))
                    .button(AlertButton::cancel()))
                .on_invoke(move || state.delete_selected()),
        ])
}

fn ui(state: Contacts) -> View {
    NavigationSplit::new()
        .sidebar(
            List::new(move || state.visible.get(), |c| c.id, |c| {
                ListRow::new(c.full_name()).subtitle(c.email.clone())
            })
            .selection(state.selected)
            .searchable(state.filter, "Search")
            .empty(EmptyState::new("No Contacts")
                .icon(Icon::Person)
                .message("Contacts you add appear here.")
                .action("contact.new")),
        )
        .detail(move || match state.selected.get() {
            None => EmptyState::new("No Contact Selected").into(),
            Some(_) => Form::new()
                .section(Section::new("Name")
                    .field(Field::new("First name", TextInput::new().bind(state.draft_name)))
                    .field(Field::new("Surname", TextInput::new().bind(state.draft_surname))
                        .help("Used to sort the list.")))
                .into(),
        })
        .toolbar(Toolbar::new()
            .item(ToolbarItem::command("contact.new").placement(Placement::Primary))
            .item(ToolbarItem::command("contact.delete")))
        .into()
}
```

TypeScript, same shape:

```ts
const ui = () =>
  NavigationSplit({
    sidebar: List({
      items: () => visible(), key: c => c.id,
      row: c => ListRow({ title: fullName(c), subtitle: c.email }),
      selection: selected, search: { text: filter, prompt: 'Search' },
      empty: EmptyState({ title: 'No Contacts', icon: 'person', action: 'contact.new' }),
    }),
    detail: () => selected() == null
      ? EmptyState({ title: 'No Contact Selected' })
      : Form({ sections: [Section({ title: 'Name', fields: [
          Field({ label: 'First name', control: TextInput({ value: draftName }) }),
          Field({ label: 'Surname', control: TextInput({ value: draftSurname }), help: 'Used to sort the list.' }),
        ] })] }),
    toolbar: Toolbar({ items: [{ command: 'contact.new', placement: 'primary' }, { command: 'contact.delete' }] }),
  });
```

### 7.2 One screen in each layer

**Semantic components** (a settings pane, platform default):

```rust
Settings::new()
    .pane(SettingsPane::new("General", Icon::Settings, || {
        Form::new()
            .section(Section::new("Library")
                .field(Field::new("Name", TextInput::new().bind(name)))
                .field(Field::new("Text size", Select::new(SIZES).bind(size))))
            .section(Section::new("Startup")
                .footer("Syncing keeps notes up to date on every device.")
                .field(Field::toggle("Open at login", launch)
                    .help("Start in the background when you sign in."))
                .field(Field::toggle("Sync over mobile data", sync)))
            .into()
    }))
```

This is the spike in §1.2 with every number removed. On macOS it is a Settings window with grouped rows; on Windows a Settings page of cards; on GNOME a preferences dialog with boxed lists.

**Layout primitives and controls** (a bespoke screen, still no numbers):

```rust
Page::new(
    VStack::new()
        .child(HStack::new()                                  // baseline-aligned, Space::Control
            .child(NumberInput::new().bind(celsius))
            .child(Text::new("°C  ="))
            .child(NumberInput::new().bind(fahrenheit))
            .child(Text::new("°F")))
        .child(HStack::new().gap(Space::Button)
            .children(PRESETS.map(|p| Button::new(p.label).on_click(move || celsius.set(p.value))))),
)
```

**The kit** (the same app, branded, one line at the root or on a subtree):

```rust
App::new().theme(DesignKit::from_toml(include_str!("brand.kit.toml"))?.build())
ThemeScope::new(DesignKit::aluminium().density(Density::Compact).build(), inspector())
```

```ts
App({ theme: designKit({ name: 'Tangerine', accent: '#E8590C', radius: 10, density: 'comfortable' }), windows })
```

---

## 8. Examples and test windows

**Moved forward on 2026-12-13.** At the owner's request the gallery, the showcases and the kit playground (step C below) are built in wave 4b, not wave 5, together with a new phase for platform defaults (WS-9 Phase D). A fifth sample, a windowless menu-bar companion, is added. The audit behind this, the per-app wireframes, components, capture scenes and acceptance are in [`WAVE4B.md`](WAVE4B.md) §1 and §3. Gating goldens, contact sheets and the scored review stay in wave 5.

### 8.1 Rebuild plan

Every example is rebuilt in three steps so that improvement is visible after each wave.

| Step | Wave | What changes |
|---|---|---|
| A. Triage | 3 | With today's API only: text roles and colour tokens replace literals, roots fill the window, the swatch becomes a `Surface`, duplicate headings go. No new components. |
| B. Content | 4 | The seven small examples move to `Page`, `VStack`, `Form`, `List` and `EmptyState`. A source lint forbids literal spacing, sizes and colours in them. |
| C. Shell and showcases | 4b (was 5) | The gallery is rebuilt, and two showcase apps and a companion sample are added. Goldens on three platforms become gating in wave 5. |

| Example | Becomes | Exercises |
|---|---|---|
| counter | A centred `Page` with a title-role count and an `HStack` of buttons; Reset is a command with a shortcut. | `Page`, `HStack`, commands |
| temperature | A two-field `Form` in the column style. | `Form`, `Field`, baselines |
| colors | A `Form` of sliders beside a `Surface` swatch; presets as a segmented control. | `Form`, `Grid`, tokens |
| calc | A `Grid` keypad of themed buttons that fills the window. | `Grid`, themed tier, control size |
| tictactoe | A `Grid` of clickable `Surface`s; the result as a `Banner`; New Round as a command. | `Grid`, `Banner`, pointer |
| todo | A `List` with checkbox rows, a `Page` footer, an `EmptyState`, "Clear Completed" as a command with an Undo `Toast`. | `List`, `EmptyState`, `Toast` |
| crud | §7.1. | `NavigationSplit`, `List`, `Form`, `Toolbar`, `Alert` |
| theme | A kit playground: every `DesignKit` parameter live, native and themed side by side. | `DesignKit`, `ThemeScope` |
| gallery | A sidebar app with one page per area: Controls, Text, Forms, Lists, Dialogs, Navigation, Feedback, Layout (with a metrics overlay). Each page shows states: rest, disabled, focused, error. | everything; the main golden target |

### 8.2 Showcase apps

Two realistic apps, each built once and captured on all three platforms.

- **Notes** (`examples/showcase-notes`). Three columns: folders, note list, editor. Toolbar with New, Delete, Share and search. Context menus. Empty states for no notes and no selection. Delete confirms and offers Undo in a toast. A Settings scene. It exercises every row of the mapping table in §5.2 except Table.
- **Settings** (`examples/showcase-settings`). A preferences-only app with five panes covering every field type: toggle, select, radio, slider, text, number, a destructive button with an alert, a table of accounts, a pane with validation errors and a banner. It is the direct comparison against System Settings, Windows Settings and GNOME Settings.

Each has scenario files that drive it through named states (`Step::Capture`), and a three-platform contact sheet committed under `docs/design/screens/`. The sheets are how the owner judges "same IA, different presentation" at a glance.

---

## 9. Verifying polish

Native-widget conformance proves a control exists and reports the right value. It says nothing about whether a window looks right. Three instruments are added, from cheapest and most deterministic to most judgemental.

### 9.1 Metric assertions

Deterministic geometry and colour checks over the widget tree. They run headless on every PR and natively in the conformance job. Components tag their nodes (`form.label`, `form.control`, `page.content`, `dialog.button`), and the test kit gains a `polish` module of assertions over those tags.

| Assertion | Checks |
|---|---|
| `spacing_on_scale` | Every gap between adjacent tagged frames equals a `LayoutMetrics` value for the active theme. No off-scale gaps. |
| `window_margin` | Page content is inset from the window by exactly `Space::WindowMargin`. |
| `form_columns_align` | In a column form, label alignment edges coincide and control leading edges coincide. In a grouped form, row insets are equal. |
| `baselines_align` | A field's label and control share a first baseline, within one device pixel. Needs a baseline readback in `WidgetSnapshot`. |
| `leading_edges_align` | Sibling alignment rects in a `VStack` share a leading edge (the B7 check). |
| `no_clipped_text` | No label's measured text exceeds its frame at the default size or at 200% text scale. |
| `hit_targets` | Every interactive node is at least `min_hit_target` in both dimensions. |
| `pixel_grid` | Every frame edge is on a device pixel at 1×, 1.25×, 1.5× and 2×. |
| `button_order` | Dialog buttons follow the idiom; a default exists; Escape maps to cancel; no destructive default. |
| `contrast` | Resolved label on background is at least 4.5:1 (3:1 for large text) in light, dark and high contrast, for every built-in theme. |
| `command_reachability` | Every declared command is reachable through a toolbar, menu or context menu on each idiom. |
| `no_literals` (source lint) | Example and showcase sources contain no numeric spacing, font-size or `Rgba` literal outside an allow-list. |
| `metric_matches_platform` (native) | The backend's reported layout metric equals what the platform's own container produces. |

These catch most regressions for almost no maintenance, and they are the only instrument that works identically on all three platforms from any host.

### 9.2 Screenshot goldens

- **Capture.** `BackendTestDriver::capture(window)` returns pixels. macOS renders the window's views in process; Windows uses `PrintWindow` with full content; Linux renders through the software renderer under Xvfb, as the native job already does.
- **Scenes.** Named states of the gallery pages and the two showcases, about 30 scenes, in light and dark at 1× and 2× (Windows adds 1.5×), with a high-contrast subset.
- **Determinism.** Fixed window size, reduced motion forced, caret hidden, default accent asserted in a preflight step, and materials replaced by their opaque fallback (`ALUMINIUM_TEST_OPAQUE_MATERIALS=1`). Materials get a small separate set that never gates.
- **Baselines.** Keyed by platform and pinned runner image (`tests/visual/baselines/macos-15-arm64/…`). CI moves from `-latest` to pinned images, and an image bump is its own PR with its own rebaseline.

**Tolerance policy.**

| Rule | Value |
|---|---|
| Layout first | A scene's frame dump must match exactly before pixels are compared. A moved frame is a layout failure, reported as such. |
| Per-pixel difference | Perceptual (ΔE in a uniform colour space). A pixel differs above ΔE 2.0. Anti-aliased edge pixels are ignored. |
| Scene fails when | More than 0.1% of pixels differ, or any connected differing region exceeds 16 px². |
| Text | Glyph rasterisation shifts between OS point releases. That is handled by pinned images, never by widening the threshold. |
| Rebaseline | Only in a PR labelled `rebaseline`, with the HTML diff report attached and approved under §9.3. Never automatic. |
| Flakes | A scene that flakes twice in a week is moved to report-only with an issue. Its threshold is not widened. |
| Gating | Report-only in wave 3. macOS and Linux gate from wave 5. Windows gates from wave 6 (2026-12-23, owner decision). |

The starting thresholds are a judgement, to be tuned once in wave 3 against a seeded one-pixel padding change (must fail) and ten repeat runs of an unchanged build (must pass).

### 9.3 Structured visual review

Pixels tell you something changed. Only a reviewer can say whether it is good. The review is structured so that it is repeatable and so that an agent can do most of it.

**Rubric.** Ten criteria, each scored 0 to 2 per scene, against the platform's reference app:

1. Spacing rhythm: gaps come from one scale and group related things.
2. Alignment: edges and baselines line up.
3. Hierarchy: one clear title; secondary text is visibly secondary.
4. Grouping: related controls are contained; unrelated ones are separated.
5. Chrome: title bar, toolbar and sidebar look and behave like the platform's.
6. States: hover, pressed, focused, disabled, selected and error are all present and distinct.
7. Dark mode and contrast: nothing is lost or glaring.
8. Resizing: minimum size, a large window and compact width all hold together.
9. Empty, loading and error states are designed.
10. Idiom fidelity: placed next to the reference app, nothing looks foreign.

A scene passes at 16 of 20 with no zero. Findings are written as a location, the criterion, and a concrete fix.

**Who does it.**

| When | Reviewer | Input | Output |
|---|---|---|---|
| Every PR that touches components, controls, backend drawing or examples | The reviewing agent already in the loop (GPT-Astra) | The HTML diff report and the rubric | Findings on the PR, in the usual review loop |
| Each wave gate | The design lead (Fable) | Fresh captures of every scene on all three platforms, and the reference apps | A scored report in `docs/design/reviews/<wave>-<platform>.md`; blocking findings become tasks |
| Wave 5 gate and before any release | The owner | The three-platform contact sheets and the lead's report | Sign-off, or a list of what is not yet good enough |

Real hardware matters for the wave-gate review. CI runners have no real GPU compositor, so Mica and ClearType are checked on the owner's Windows 11 machine. There is no real GNOME session available to agents today, which leaves Wayland, fractional scaling and real fonts unchecked on Linux (D6).

---

## 10. Workstreams and waves

The full phase specifications (goal, owned files, tasks, acceptance, dependencies) are in `DESIGN_REVIEW.md` §4, amended in the same commit as this document, because that is the section agents are handed. This section summarises and explains the re-plan.

**Amended 2026-12-13.** Wave 4 is split. Wave 4a is the wave 4 row below plus WS-1 D2, WS-2 C and WS-4 E. Wave 4b is new: WS-9 Phase D (platform defaults), WS-11 Phase C moved forward from wave 5 with four agents, and WS-5 E and WS-6 E. Wave 5 keeps WS-7 E and WS-8 D. The table in §10.2 is the plan as it stood on 2026-12-12; `DESIGN_REVIEW.md` §5 is the plan of record.

### 10.1 What changed and why

- **A short serial wave 3a.** One phase lands the shared types (`Theme.layout`, `Theme.idiom`, `Space`, lengths that accept tokens, the stack primitives, the root-fill fix) and is tagged `ds-base`. It touches no protocol type. This is the wave 0 pattern. It lets content components start in wave 3 instead of wave 4.
- **Three new workstreams.** WS-9 (design-system base, layout semantics, the kit and platform presets), WS-10 (semantic components), WS-11 (examples and showcases).
- **Backends get a Phase D.** Phase C is unchanged in scope but is all still to do: no backend implements #12 or the waker. Chrome (toolbars, split views, icons, libadwaita) is a new Phase D in wave 4.
- **WS-2 Phase B stays in wave 3.** Its Fluent preset moves to WS-9 as a kit.
- **WS-3 gets a Phase B** (composites and theme below the tree-ops seam, §2.5).
- **WS-8 keeps its schedule.** Phase B in wave 3 and Node and Bun in wave 4 as planned. The design system reaches TypeScript in a new Phase D in wave 5.
- **The wave 3 backlog** (`wave2-followups.md`) is folded into the phase that owns each file.

### 10.2 Waves

| Wave | Phase | Goal | Size | Depends on |
|---|---|---|---|---|
| **3a** (serial) | WS-9 A | Design-system base: types, `Space`, token lengths, stacks, root fill. Tag `ds-base`. | M | `wave2-done` |
| **3b** | WS-1 D | Protocol for chrome, icons, overlay, surface roles, weights; WS-1 backlog. | L | WS-9 A |
| | WS-2 B | Themed controls and tier dispatch. | L | WS-9 A |
| | WS-4 C · WS-5 C · WS-6 C | #12 natively, waker, zero-window lifecycle, backend backlog. | L each | `wave2-done` |
| | WS-7 C | Capture, goldens (report-only), `polish` assertions, benchmarks, pinned images. | L | WS-9 A |
| | WS-8 B | C ABI and QuickJS on tree ops. | L | `wave2-done` |
| | WS-9 B | Layout semantics: `Grid`, baselines, alignment rects, `Page`, inherited control size. | M | WS-9 A |
| | WS-9 C | Token groups v2, `DesignKit` generator, platform presets, built-in kits. | L | WS-9 A |
| | WS-10 A | Content components: `Form`, `List`, `EmptyState`, `Banner`, progress. | L | WS-9 A |
| | WS-11 A | Example triage on today's API. | S | WS-9 A |
| **4** | WS-3 B | Composites and theme below the tree-ops seam. | L | WS-2 B, WS-9 C, WS-10 A |
| | WS-4 D · WS-5 D · WS-6 D | Chrome natively; layout metrics measured; libadwaita on GTK. | L each | WS-1 D, own Phase C |
| | WS-7 D | Conformance for Phase D; `polish` in CI; goldens for rebuilt examples. | M | WS-7 C, WS-1 D |
| | WS-8 C | Node and Bun. | L | WS-8 B, WS-4 C |
| | WS-10 B | Shell components: commands, toolbar, navigation, settings, dialogs, toast. | L | WS-1 D, WS-10 A |
| | WS-11 B | Rebuild the seven small examples. | M | WS-10 A, WS-2 B |
| **5** | WS-7 E | Polish gate: goldens gating, review reports, contact sheets. | M | WS-7 D, WS-11 C |
| | WS-8 D | Design system in TypeScript; TS examples rebuilt. | L | WS-3 B, WS-8 C |
| | WS-11 C | Gallery rebuild and the two showcases (up to three agents). | L | WS-10 B, backends D |
| **6** (outline) | WS-1 E and backends | Virtualised list and table as native kinds behind the `List` API. | — | wave 5 |

**Critical paths.** For the default look: WS-9 A → WS-10 A → WS-10 B → WS-11 C. For Windows: WS-5 C → WS-5 D, with WS-2 B beside it; Windows remains the longest chain and should be staffed first. For bindings: WS-8 B → WS-8 C, unchanged.

**What the owner sees.** After wave 3: examples that fill their windows, follow dark mode and use the type ramp; grouped forms and real lists; native menus and alerts; rounded, antialiased themed controls on Windows; a first visual diff report. After wave 4: toolbars, sidebars and unified title bars on all three; libadwaita on Linux; the small examples rebuilt; Node and Bun. After wave 5: the gallery and two showcases on three platforms with gating goldens and a signed-off review; the design system in TypeScript.

---

## 11. Decisions for the owner

**Decided by the owner on 2026-12-12.** These are binding on wave 3 onwards.
- **D1:** A. libadwaita 1.5+ is required by default, behind a default cargo feature.
- **D2:** A, with a firmer brief. The Windows App SDK isn't part of Windows (its runtime has to be installed or bundled), so there's no WinUI 3 or XAML Islands dependency. Aluminium draws the Windows look itself, as close to Win32 and WinUI 3 as possible:
  - real Win32 common controls (v6, dark mode) wherever they already match WinUI 3;
  - a faithful Fluent / WinUI 3 rendering in the themed tier only where Win32 can't match it (corner radii, Segoe UI Variable, Fluent states and colours, Mica).
  - Alerts are themed in-window dialogs. Menus stay native `HMENU` for wave 3.
- **D3:** A, polite guest on KDE.
- **D4:** A, platform-native by default. The house style is one line.
- **D5:** grouped forms for settings and panes, a label column in dialogs and inspectors (`FormStyle::Automatic`).
- **D6:** baselines live in the repository. They're report-only in wave 3 and gating on macOS and Linux in wave 5.
  - Sign-off: the reviewer agent on each PR, the design lead at each wave gate, the owner at the end.
- **D7:** A, composites below the tree-ops seam.
- **D8:** semantic icons with a bundled, permissively licensed fallback, chosen in WS-1 Phase D.
- **D9:** macOS 14, Windows 11 22H2 (Windows 10 degrades to a solid background), libadwaita 1.5 / GTK 4.14.

The options considered follow.


Each has a recommendation. Wave 3a and most of wave 3b do not depend on them; the ones that gate work say which phase.

### D1. libadwaita

| Option | Consequence |
|---|---|
| **A. Required by default (recommended).** `aluminium-gtk` depends on libadwaita 1.5 or later through a default cargo feature. "Native on Linux" means GNOME HIG via libadwaita. | Current GNOME look, native header bars, split views, dialogs, toasts and preferences. Dark mode, accent and contrast through `AdwStyleManager`. Floor is Ubuntu 24.04 (GNOME 46); Debian 12 is out. Apps look like GNOME apps on every desktop. |
| B. Optional, off by default. | No new dependency. Linux apps get GTK controls inside Aluminium's fallback shell. Honest description: not native-looking on GNOME. |
| C. Never. | As B, permanently, and the fallback compositions become a third design system to maintain to GNOME's standard. |

With A, turning the feature off still works and gives the fallback shell; it is not a second native implementation. **Gates WS-6 Phase D.** This restates question 3 of the review, which is still open.

### D2. The Windows look

| Option | Consequence |
|---|---|
| **A. Fluent / WinUI 3 look, drawn by the themed tier over Win32 (recommended; the plan's current course).** Native window, text, input, file dialogs and menus. | No runtime dependency. One themed tier serves Windows and the design kit. The Windows default is only as good as the themed tier: it needs its own review bar and is the largest quality risk. |
| B. A WinUI 3 backend or XAML Islands. | Real Fluent controls. Adds the Windows App SDK runtime, a second Windows backend, and unproven Rust tooling. At least two waves, after a spike. |
| C. comctl32 native look. | No drawing work. Looks like Windows 7. Does not meet the polish goal. |

Two sub-choices under A: **alerts** as a themed in-window dialog (recommended, matches `ContentDialog`) or `TaskDialog`; **menus** as native `HMENU` (recommended for wave 3: correct keyboard and accessibility behaviour, dated look) with a themed flyout later. Target floor: Windows 11 22H2 for Mica, degrading to a solid background on Windows 10. **Gates WS-5 Phase D and the Fluent kit in WS-9 Phase C.**

### D3. KDE

| Option | Consequence |
|---|---|
| **A. Polite guest (recommended).** No Breeze imitation. Follow the portal for light or dark, accent, contrast and reduced motion, and the desktop's window-button layout. | Small, bounded work in WS-6 Phase D. Apps look like GNOME apps on Plasma, as libadwaita apps do. |
| B. A Breeze-flavoured kit for the themed tier, selected on Plasma. | A fourth look to design and review. Still not Qt-native. |
| C. A Qt backend. | Truly native on KDE. A new backend; out of scope for this plan. |

### D4. The default for new apps

| Option | Consequence |
|---|---|
| **A. Platform-native (recommended).** With no theme set, an app gets `Theme::system()`: the platform's design system. The house style is one line, `.theme(DesignKit::aluminium().build())`. | Matches the "native wherever possible" goal. Best accessibility and system integration by default. Apps differ in look across platforms by design. Screenshots in docs need three variants. |
| B. Aluminium house style. | One look everywhere, one set of screenshots, stronger brand. Themed controls become the default on macOS and Linux, where the native ones are better. Contradicts the native-first policy in review §3.1. |
| C. Choose at project creation (`alu new --style`). | Defers the choice to each app. Still needs a default for the examples. |

Recommended A with C as a convenience later. Examples and showcases ship in the platform default, with the kit shown in `theme-rs` and one gallery page. This restates question 2 of the review.

### D5. Default form style on macOS

Grouped rows (System Settings) everywhere, or grouped for settings and panes with the classic right-aligned label column in dialogs and inspectors. **Recommended: the second**, as `FormStyle::Automatic`, because a grouped form inside a small sheet looks heavy. Either is one enum value to change later.

### D6. Where polish is verified

- **Baselines:** in the repository until they pass 50 MB, then Git LFS (about 150 PNGs; today's nine captures are 9 to 76 KB each). This answers question 11 of the review.
- **Gating:** report-only in wave 3, gating on macOS and Linux in wave 5, Windows from wave 6 (2026-12-23).
- **Reviewers:** as in §9.3. Does the owner want the final sign-off, or to delegate it to the design lead with a summary?
- **Hardware:** a real GNOME session (a VM is enough) is needed for honest Linux review. Without one, Linux polish is verified under Xvfb only. This extends question 10 of the review.

### D7. The design system in bindings

| Option | Consequence |
|---|---|
| **A. Composites below the tree-ops seam (recommended).** WS-3 Phase B in wave 4; the design system reaches TypeScript in wave 5. | One implementation for Rust, QuickJS, Node and Bun. One extra L phase. Node and Bun ship in wave 4 with primitives only and gain the design system a wave later. |
| B. Reimplement components in TypeScript. | No core change. Two implementations of every control and component, which will drift. |
| C. Keep the design system Rust-only for now. | Nothing to do. TypeScript apps keep the bare look this addendum exists to fix. |

### D8. Icons

A semantic `Icon` vocabulary mapped to SF Symbols, Segoe Fluent Icons and the symbolic icon theme, with a bundled fallback for names a platform lacks and for the house style. **Recommended.** The bundled set needs a licence the project can ship (candidates are permissively licensed open icon sets; to be chosen in WS-1 Phase D). The alternative, platform names only, leaves Windows and Linux without icons until each app supplies them.

### D9. Minimum OS versions

The components assume: macOS 14 for inspector split items (13 falls back to a plain split), Windows 11 22H2 for Mica, libadwaita 1.5 and GTK 4.14. Question 8 of the review asked for floors and is still open; these are the values the design system would set if the owner has no others.
