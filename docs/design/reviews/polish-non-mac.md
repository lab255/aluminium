# POL-1 · Windows and GNOME widget polish

26 December 2026 · visual review of `168e6dac` · implementation proposals only

**Fix the ownership of focus first.** GTK draws a square around a rounded dialog that takes focus for key routing. Windows can put the right ring on the right row and then cover it with the selection marker. Merely increasing the corner token would leave both bugs in place. Next, give paint effects and foreground content separate space, then derive nested corners from the fitted outer curve.

## Evidence and conventions

- W and G refer to `tests/visual/baselines/windows-2025/` and `tests/visual/baselines/ubuntu-26.04/`. A is `thr_cfri8r5cs2/captures/gtk/after/`. P is `thr_wgvxw2eqx7/playground-windows2.png`. These thread paths and the crops below are under `/Users/user/.bb-machines/eliotlim.getbb.app/thread-storage/`.
- Decoded all 205 W, 199 G and 14 A PNGs at source resolution for duplicate and edge checks. Inspected individual full-size scenes across the Windows set, GNOME families, GTK picker follow-ups and P, then magnified specific details without smoothing. Related variants also use pixel comparisons and layout dumps. Some light/dark variants were checked by pixel scan only.
- Coordinates are **x y width height** from the PNG's top left, including any captured chrome. Boxes locate the evidence, occasionally with context. Node numbers refer to that scene's layout dump, whose frames are often parent-relative. **Visible** describes pixels. **Read** gives the likely explanation at this revision. **Check** marks an inference requiring a native run or a person. Visibility means salience at normal size. Rank also weights repetition, interaction cost and the owner's priorities.
- Targets use [the project design system](../DESIGN_SYSTEM.md#33-linux), especially sections 3.2–3.3 and the kit parameters at lines 246–255, plus the [Windows](wave5-windows.md) and [GNOME](wave5-linux.md) reviews. WinUI 3 and libadwaita below are reference behaviours for this project. No live reference app was run. The precise layout proposals below are suggested defaults for Aluminium.
- Source shorthand is `C/` = `crates/aluminium-core/src/`, `W/` = `crates/aluminium-windows/src/win32/`, `G/` = `crates/aluminium-gtk/src/linux/`, `T/` = `crates/aluminium-testkit/src/`. `E/name:line` means `examples/name/src/main.rs`. Shared defects have one ID under the clearest example.

## Ten to fix or verify first

Each crop is `thr_5kaeekpiin/<ID>.png`. Dimensions below refer to the original scene before enlargement.

### 1 · POL-G1 · The focus ring surrounds the frame · high

G `showcase-notes.settings.light.png` · `343 143 138 76` · 5×. **Visible** — a square orange outline cuts across all four corners of the rounded Preferences panel (#65, `356 156 289 328`). In G `showcase-notes.delete-toast.dark.png` (`4 29 232 148`) the same shape encloses the folder group instead of indicating All Notes. **Target** — Adwaita preferences have a header and a focusable action or field. A composite list should identify its active row. If the panel itself is the only target, trace its actual outline.

**Read** — `C/components/shell/dialog.rs:682–695,719,775` gives the panel focus to handle keys, and `C/components/content/list.rs:2107–2118` focuses the list. `G/props.rs:219–227` attaches `alu-focusable`. `G/css.rs:65–67` draws a 2 px CSS outline at −2, unaware of the rounded GSK clip in `G/canvas.rs:380–385`. Preserve Escape, default action and focus return. **Check** — G `gallery.dialogs-dialog.light.png` has a focused panel without the square. Reproduce both entry modalities.

### 2 · POL-W1 · Selection cuts through keyboard focus · high

W `gallery.forms-error-high-contrast.light.png` · `0 181 83 50` · 9×. **Visible** — the white 3 × 16 selection bar at `6 198` erases the left side of the two-colour ring around Forms. Also W `gallery.lists.dark.png` (`6 224 308 36`). **Target** — the Fluent outer stroke and contrasting inner keyline stay continuous, with the selection marker wholly inside.

**Read** — `C/components/content/list.rs:2583–2601,2793` puts a child at the leading edge. `W/procs.rs:676–681,731–736` paints the row before that child and `W/list_focus.rs:35–40` protects the trailing strip. The table illustrates the reverse order in W `gallery.tables-focused.light.png` (`345 338 591 40`). Only a trace of the leading accent survives, and the thumb at `931 340 3 24` crosses the inner keyline. `W/table/paint.rs:750–755,793–796,544–548,957` stacks marker at zero, full-width focus, then indicators. Give these three marks disjoint space in both paths.

### 3 · POL-W3 · Scroll thumb crosses the playground controls · high

P · `1163 394 91 109` · 6×. **Visible** — the thin grey bar at x 1235–1237 runs straight down the face of Save (`1186 440 54 32`), through the card edge and over the slider. In W `theme.light.png` it crosses Save again at x 999–1001, y 409–440. W `theme.contrast-warning.light.png` (`970 154 34 468`) loses the end of Min under the same strip. **Target** — Fluent overlay indicators can float over background, with readable values, controls and their focus edges clear even at full thumb width.

**Read** — `W/overlay_scroll.rs:63–68,118–122,342–350` has a 3 px resting and 6 px hot thumb with a 2 px inset. `E/theme-rs:1126–1159` lets content reach the scroll edge inside the page padding. Space outside that viewport cannot help. **Check** expanded hover, drag and horizontal intersections.

### 4 · POL-G3 · Increment action disappears · high

G `showcase-settings.notifications.light.png` · `598 300 221 192` · 3×. **Visible** — four quiet-hours fields show a minus and lose their plus, including in the disabled variant. Also G `showcase-settings.accounts.dark.png` (`667 561 72 34`, #115). Compare the intact #143 in G `gallery.controls-focus-text.light.png` (`344 460 143 34`). **Target** — retain both GtkSpinButton actions and the editable value, wrapping the trailing group if necessary.

**Read** — `E/showcase-settings:710,861–865,882–894` explicitly requests 72. `G/metrics.rs:382–391` measures the spin control, `G/number.rs:52` builds it and `G/canvas.rs:423–440,579` clips it to the allocation. Start by removing the example's hard width. Wave 5 attributed this to core shrinking. These images alone cannot establish that an unconstrained trailing slot also shrinks.

### 5 · POL-G2 · A focus test with no visible change · high for keyboard use

G `gallery.controls-focus-buttons.light.png` · `318 96 261 85` · 3×. **Visible** — Bordered #46 (`493 135 65 34`) is focused in the dump yet the entire decoded frame equals `gallery.controls.light.png`, with the same result for the dark pair. **Target** — a test of keyboard traversal should display GTK's focus-visible cue. Pointer focus need not display it.

**Read** — `tests/visual/scenes/gallery.scenes:17–25` requests direct focus. `G/driver.rs:761–765` requests and syncs it like a click, a different path from Tab at line 226. **Check first** with real Tab and a focus-visible diagnostic. If set, inspect the child clip in `G/canvas.rs:423–439,579`. The missing pixels are proven. A missing ring during real traversal is unproven.

### 6 · POL-W2 · Focus and selection merge between swatches · medium

W `gallery.pickers-swatches.light.png` · `390 519 138 78` · 6×. **Visible** — focus on blue #405 and selection on green #402 form a shared dark seam at x 456–458, y 551–582, with tiny light pinholes at the turns. A `gallery.pickers-swatches.light.png` (`335 383 68 34`) separates the colours better but also packs the outlines together. **Target** — the kit should preserve a visual gap between independent states, an inset chip concentric with its own frame, the selection tick and contiguous hit targets.

**Read** — `C/controls/color/swatches.rs:20–32,120–124,158–170,294–300` tiles the cells and spends the focus width on internal padding. `C/theme/swatch.rs:16–19` repeats RadiusSmall on both shapes. At radius 2 and inset 2 the inner radius should be zero. Reserve clearance inside each cell before fitting the two outlines.

### 7 · POL-W4 · Selected segment does not fit the capsule · medium

W `theme.sorbet.light.png` · `866 572 150 70` · 5×. **Visible** — the selected A is a squat rounded rectangle about 40 × 24 at `885 592` inside the 121 × 39 pill at `883 584`, leaving roughly 2 px to the left and 8 above. See also G `theme.sorbet.dark.png` (`956 446 132 39`). **Target** — fit a uniform inset first. The outer end of the selection then shares the track's arc centre, with independent interior ends.

**Read** — `C/theme/components.rs:872–894` pairs a medium track with a small segment. For Pill these resolve to full and half the base respectively in `C/theme/kit/build.rs:824–829`. `C/controls/segmented.rs:205–213,243–249,260–277` sets the track height but leaves segment height to content and layout. Subtracting two from an unbounded pill token would still leave the height error.

### 8 · POL-G4 · Two skins on one field · medium

G `theme.paper.light.png` · `894 92 198 69` · 4×. **Visible** — inside the square kit field (`912 109 164 42`) sits a second grey rounded entry (`920 113 148 34`). Compare G `theme.light.png` searches at `720 279 216 42` and `333 277 228 42`. **Target** — one visible field frame, with GTK retaining text, selection, caret and input method handling.

**Read** — `C/controls/field.rs:112–115,133–149` marks the themed owner. `G/props.rs:622–638` ignores FieldChrome and only flattens an explicitly borderless child. **Check** for a second focus cue while editing. Two resting surfaces are already visible.

### 9 · POL-W5 · Rectangular children erase curved edges · medium

W `gallery.pickers-swatches.light.png` · `788 561 145 74` · 5×. **Visible** — the hue strip ends in a red rectangle and the alpha rail has square paint behind a round knob (`898 603 20 20`), losing the intended rail edge. Compare rounded rails in A `gallery.pickers-color.light.png` (`629 408 234 54`). W `theme.custom.light.png` (`695 602 309 69`) shows the same failure pattern at two breaks in the blue Banner outline near `705 615` and `705 659` where label boxes meet the curve. **Target** — clip the wash to the rail's inner shape and keep content inside the banner's safe area, preserving a continuous hairline.

**Read** — `C/controls/color/panel.rs:375–378,836–853` places rectangular paint in a rounded parent. `W/draw.rs:5–8` documents rectangular child clipping and `W/order.rs:376–393` subtracts rectangular regions. `C/components/content/feedback.rs:354–385` uses row padding while `C/theme/components.rs:916–917` can make the banner a pill. **Check** the precise HWND responsible for each break before introducing regions. Inset text even if the clip is fixed.

### 10 · POL-G5 · Card shadows end in ticks · medium

G `gallery.controls.light.png` · `866 257 90 52` · 8×. **Visible** — two short dark ticks remain inside the lower corners at y 297 with no shadow continuing below the straight edge. Repeated on light grouped cards, including the group inside Preferences. **Target** — allow the Adwaita card shadow to extend softly beyond its allocation. Retain the flat dark treatment.

**Read** — `G/adw.rs:49–53` applies the native card class. `G/canvas.rs:396–438` draws explicit surface shadows in the parent but gives only popovers extra room for native CSS ink. The normal child clip cuts the CSS shadow exactly at the frame.

## Other visible faults and checks

The first column gives human visibility. The middle columns report the pixels and the intended behaviour. The last column is inference from the code. **Check** means that even the product diagnosis depends on reproducing the state.

### Focus and outlines

| ID | Scene and visible area | Target | Read |
|---|---|---|---|
| POL-W6 · medium · check | W `calc.sum.light.png`, equals `219 346 57 50` has a black edge with no clear white keyline. Preset in `theme.aluminium.light.png` (`166 130 114 32`) has a thin blue edge, while Bordered in `gallery.controls-focus-buttons.light.png` (`562 247 68 32`) has a heavier black one. All three are focused in their dumps. | Same keyboard modality should give Fluent buttons and combo faces a legible 2 + 1 cue, respecting an explicit kit style. Keep the intentional text-field underline separate. | `C/controls/state.rs:248–270,312–326` substitutes border width unless a focused border wins, as on selects in `C/theme/components.rs:555–564,752–761`. `W/procs.rs:731–736` gates a second drawing path on keyboard cues, `W/draw.rs:1044–1089`. Compare like-for-like Tab and click before calling this a double ring. |
| POL-W7 · medium · check | W `gallery.dialogs-alert.dark.png`, Show Alert `361 220 92 32` still has the conspicuous outline under the scrim while neither action at `332 401 295 32` has one. See Duplicate in `gallery.navigation-menu-high-contrast.light.png` (`361 616 83 32`). | Keyboard focus should identify the active modal action or menu item, restoring the opener on exit. A pointer-opened menu may keep a pressed anchor. | `W/drawn_alert.rs:1356–1359` gates action cues separately from the underlying `C/controls/state.rs:312–326` and `W/cues.rs:30–43`. Check activation, stale paint and focus return. |
| POL-G6 · medium · check | G `gallery.tables-focused.light.png`, #211 first row `301 211 600 54` shows peach selection with no independent keyboard lead after Home. | Adwaita keyboard lead stays locatable when it diverges from selection, including multi-select. | `tests/visual/scenes/gallery.scenes:162–169`, `G/table/look.rs:121–132`. Styled rows suppress outline colour and use focus-within to change the selected fill. Check which style branch is active and repeat with a real key event, as for G2. |
| POL-G7 · low | G `gallery.tables-kit.light.png`, `301 347 600 45`. Fine separators curl upward at the ends of rounded rows. | Kit separators are straight and inset clear of the arc, except for a true perimeter border. | `G/table/look.rs:121–124,153–160` uses an inset bottom shadow on a radiused row. |
| POL-G8 · medium | G `gallery.lists-high-contrast.light.png` (`301 105 288 220`) has a pinched gap at the selected top corners and white notches between adjoining selections at `615 161`. W same file (`656 204 280 164`) has tiny cusps at y 246 and a marker flush with the edge. | Fit the exposed GNOME corners to 12 − 2 = 10 instead of 4. Merge touching interior corners or provide deliberate spacing. Windows 4 − 2 = 2 is already concentric. Give the Fluent marker breathing room inside the row. | `C/theme/components.rs:591–604,807–818` resolves list and row independently. `C/components/content/list.rs:1932,2107,2401–2404,2780` applies a common inset and a fixed radius regardless of position. Include virtual rows. |
| POL-W8 · medium | W `gallery.forms-error-high-contrast.light.png` (`645 222 275 32`) loses the darker bottom stroke. W `gallery.dialogs-dialog-high-contrast.light.png` (`352 278 256 260`) has a grey edge against black-edged cards. Also weak editor and status edges in `showcase-notes.high-contrast.light.png` (`666 184 310 544`). | Use the Fluent contrast-theme foreground for required outlines and dividers, preserving the stronger focus cue. | `C/theme/presets.rs:330–356` maps Border and Separator to system separator while GroupBorder gets Label. `W/field_frame.rs:92,123–137` treats an opaque border differently. Check a real OS contrast theme separately from the forced palette. |
| POL-W9 · medium | W `gallery.dialogs-dialog-high-contrast.light.png` (`322 278 316 322`) has visibly stepped shadow bands at the sides and under the footer. | Smooth Fluent dialog elevation in normal mode, rely on the outline in contrast mode. | `C/theme/presets.rs:427` specifies y offset 32 and blur 64. `W/draw.rs:535–542` and `crates/aluminium-windows/src/logic.rs:497–508` approximate it in at most 16 layers. |

### Surfaces, sizing and spacing

| ID | Scene and visible area | Target | Read |
|---|---|---|---|
| POL-G9 · medium | G `showcase-settings.accounts.dark.png` (`267 134 527 166`) has a black slab inside the card, W same file (`361 300 419 181`) a lighter one. G `gallery.navigation-menu.dark.png` (`267 480 667 40`) shows the same dark patch. | A list embedded in a group inherits its surface to the group's padding. A stand-alone boxed list owns a card. | `E/showcase-settings:814,831` uses Pane, which drops the border but keeps the list fill in `C/components/content/list.rs:2186–2192`. `C/theme/components.rs:807–812` uses ControlBackground. |
| POL-G10 · medium | G `gallery.lists-high-contrast.light.png` (`301 161 288 163`) has no separators between unselected rows. | Adwaita boxed lists have the same quiet inset lines as grouped forms. | `C/components/content/list.rs:2086–2108` inserts gaps and rows without divider nodes. |
| POL-G11 · low | G `showcase-settings.accounts-banner-dismissed.light.png` (`253 0 300 75`) leaves the heading at y 48 instead of 24 after dismissal. | Remove the slot and its group gap together. | `E/showcase-settings:757,827–831` leaves the conditional wrapper in a spaced stack. |
| POL-G12 · medium | G `gallery.controls.light.png` (`791 143 65 18`) compresses Small buttons into 18 px pills beside 34 px controls. | Meet the project's GNOME 24 px small-control minimum and retain the label's vertical clearance. | `G/css.rs:35–36` sets 16 plus 1 per side for button and dropdown, while entries already use 24. |
| POL-G13 · medium | G `gallery.forms-error-high-contrast.light.png` (`603 382 284 34`) shows an ordinary entry with the error at x 315. Also `showcase-settings.advanced-errors.light.png` (`533 60 261 100`). | Apply Adwaita's error state to the entry and associate the message, preserving a distinct focus cue. | `C/controls/field.rs:79–87` layers the themed error, `C/theme/components.rs:446,473` lacks the equivalent native handoff and `C/components/content/form.rs:1681` returns a plain message off Windows. |
| POL-G14 · medium · check | G `gallery.forms-error-high-contrast.light.png` (`827 211 64 98`) retains the ordinary orange and pale switch styling despite stronger labels. | A GNOME high-contrast test should exercise native controls, cards and composed content together. | `G/appearance.rs:253–262` and `G/adw.rs:243–255` forward colour scheme. Compare with the desktop contrast setting active. This is evidence about the simulated scene. |
| POL-G15 · medium | G `gallery.navigation.light.png` (`253 105 77 24`) barely distinguishes General. On white in `showcase-notes.settings.light.png` (`380 220 190 24`) the selection disappears. | A libadwaita-style switcher keeps a visible selected fill on both surfaces. | `C/theme/components.rs:856–866` uses ControlBackground against the page or dialog with no contrasting edge. |
| POL-G16 · medium | G `gallery.feedback-toast.light.png` (`392 571 175 49`) presents a white card with a plain Undo. | AdwToastOverlay's contrasting rounded toast with a distinct action and dismissal. | `C/components/shell/toast.rs:192–218` builds the generic surface and action. |
| POL-G17 · low · check | G `gallery.feedback-toast.light.png` (`301 105 600 218`) shows inset tinted banners with separate dismiss text. | Use AdwBanner for a window-wide message. Keep intentional inline kit examples independently styleable. | `C/components/content/feedback.rs:354–385` composes inline content. Confirm intended placement before changing examples. |
| POL-G18 · medium · capture | G `gallery.navigation-menu.dark.png` (`601 501 218 59`) ends partway through Rename. `gallery.search.light.png` (`0 0 960 40`) starts below the header, losing the active search control. | Capture the whole header, menu, shadow and relevant window edge so libadwaita placement and clipping can be judged. | `T/native/gtk.rs:853–875,892–907` paints visible content and overlays a popup onto that finite image. Verify native menu corners separately. |
| POL-G19 · low | G `showcase-notes.context-menu.light.png` (`361 133 154 123`) repeats Delete as both command and shortcut. | Keep the command once in the GNOME context menu. Keep keyboard binding. | `G/menu.rs:239,838` reuses accelerator decoration from the general menu model. |
| POL-G20 · medium | G `showcase-notes.light.png` (`494 43 494 573`) puts body text at x 495 against a square frame at 494 under a rounded title at x 503. W same file (`666 136 310 100`) starts title and body at x 679 and 674. | One document text edge with equal margins and comfortable inset, using an unframed Adwaita body. | `E/showcase-notes:1447–1471` leaves independent editor frames. `G/native.rs:402–409`, `G/props.rs:634–638` and `W/field_frame.rs:53–60,203` supply different insets. |
| POL-G21 · low | G `showcase-notes.light.png` (`243 7 220 75`) starts the heading at x 255 and row text at 251. G `gallery.controls.light.png` (`0 0 170 55`) starts Components at 6 and icons at 12. | Derive header insets from the first row's visible leading edge. | `E/showcase-notes:1347–1356` and `C/components/shell/navigation.rs:294–309` adjust for Windows separately. |
| POL-G22 · low | G `showcase-notes.empty-folder.light.png` (`241 260 759 140`) centres the two empty states at different heights, around y 330 and 313. | Align corresponding empty-state groups across panes. | `E/showcase-notes:1310–1316,1356–1365,1381,1480` centres one within the list below a header and the other in the full pane. |
| POL-G23 · medium | G `showcase-notes.light.png` (`206 41 22 178`) has five accent badges including a zero competing with the selected row. | Wave 5's GNOME target is dim counts, hiding zero. | `C/components/shell/navigation.rs:410–412,449` intentionally uses a pill off macOS and hides only empty strings. Treat as a preset decision. |

### Remaining Fluent and shared details

| ID | Scene and visible area | Target | Read |
|---|---|---|---|
| POL-W10 · medium | P (`509 186 336 407`) calls a square combo at `762 346 83 32` and classic trackbar at `644 571 209 30` “Platform default”. | Under `Theme::system()` show the actual automatic choice or label the sample “Forced native”. Preserve the explicit native option. | `E/theme-rs:1126–1135` forces `ControlStyle::Native` on each sample. The default in [section 3.2](../DESIGN_SYSTEM.md#32-windows) uses the drawn Fluent tier for these controls. Do not chase their corners in the Fluent painter. |
| POL-W11 · low | W `gallery.controls-focus-text.light.png` (`490 405 23 28`) shows a heavy black drop arrow beside the fine spin arrows at `528 524 18 30`. | WinUI-style secondary, light chevron with the existing hit area. | `C/controls/select.rs:71` sizes the glyph as body text and uses the face painter. |
| POL-W12 · medium | W `gallery.controls-focus-text.light.png` (`478 489 20 20`) leaves a near-white blank knob barely distinguishable from the card. | Fluent's accent centre with a distinct outer disc and quiet edge. | `C/controls/slider.rs:135–137` builds one surface with the control background and weak border in `C/theme/components.rs:723–735`. |
| POL-W13 · medium | W `gallery.feedback.light.png` (`345 204 591 64`) has Update centred at y 236 below the title, icon and close glyph around y 230. | Centre the single-line InfoBar contents together, keeping a separate multiline layout. | `C/components/content/feedback.rs:417,429–477` top-aligns differently sized children. |
| POL-W14 · low | W `gallery.feedback.light.png` (`361 557 558 34`) puts 60% near x 891 for a bar ending at 541. G same file (`315 390 572 32`) puts it at 857 for a bar ending at 495. | Kit progress value ends at the bar's trailing edge. | `C/components/content/feedback.rs:633–655` grows the heading's label while the bar keeps its natural width. |
| POL-W15 · low | W `gallery.controls.light.png` Rest headings start at x 440 and 450 across groups (y 230–496), G at 344 and 356 (y 121–359). In `gallery.layout-metrics.light.png` the Name and Email inputs start at W 431 and 427 (y 273–345), G 372 and 369 (y 157–231). | Each demonstration needs one shared label track. | `E/gallery-rs:677–706,2779–2791` sizes the independent groups and rows from local labels. |
| POL-W16 · low | W `showcase-settings.notifications.light.png` (`615 637 165 32`) reads “22 : 0”. | Two-digit minutes in both appearances, including midnight. | `E/showcase-settings:877–896` joins ordinary numeric inputs and literal punctuation without a clock format. |
| POL-W17 · medium | W `gallery.dialogs-dialog-high-contrast.light.png` (`382 309 197 24`) gives New Project much less prominence than the alert title in `gallery.dialogs-alert-destructive.light.png` (`279 271 401 186`). | Use the Fluent dialog subtitle size (20) for both. | `C/components/shell/dialog.rs:719` hardcodes Headline, versus the type ramp in `C/theme/presets.rs:360–375`. |
| POL-G24 · low | G `showcase-notes.settings.light.png` (`392 309 215 34`) leaves only 6 px between Sort notes by and its dropdown. G `gallery.dialogs-dialog.light.png` (`369 222 222 196`) still fits to a narrow button pair, though Untitled now fits. | Provide a usable preferences width and adaptive label clearance. Wave 5 proposed a 360 pt GNOME dialog floor where the viewport permits. | `C/components/shell/dialog.rs:687–695,715–724` caps width and sizes to children. `C/components/content/form.rs:787–805,2304` sets the grouped gap. |

### Boundaries that look risky but are not established defects

- W `gallery.controls-focus-text.light.png` (`562 696 114 32`) and G same file (`495 606 143 34`) retain the entire final stroke on rows 727 and 639. G `theme.custom.light.png` (`95 686 199 34`) is flush too. `W/frames.rs:450–492` explicitly includes field chrome. `G/focus.rs:152–166` relies on GTK reveal and avoids moves during press. Neither picture proves room for an exterior ring, clipping during scroll or a stale ring after scroll.
- W `gallery.pickers-calendar-open.light.png` (`469 271 32 32`) shows a heavy chosen-day outline. Compare A same file (`416 404 34 34`). `C/controls/date/calendar.rs:659–678,769–777` deliberately adds weight when chosen and focused coincide. Separate segment and validation marks in `gallery.pickers-error.light.png` also carry different meanings. No proven duplicate focus here.
- W `gallery.pickers-color-open.light.png` (`373 147 256 172`) has a complete gradient focus perimeter at this size. Neither the W dialog footer nor the centred first calendar date gives evidence of corner bleed by itself. A free-standing field or footer action well away from the enclosing corner should keep its own radius.
- No matched 125%, 150% or 200% device-scale sequence, stationary pointer sequence, or moving-window recording establishes blurry borders, one-pixel drift or a ring left behind. The mismatches in this report are capture pixels at the supplied sizes. Never infer device scale from PNG dimensions alone.

## Which Wave 5 findings survive?

**Clear** means the reported symptom is absent in the comparable captures. It does not certify every state. **Partial** distinguishes the resolved and remaining parts. References below omit the POL- prefix.

| Windows item | Current disposition |
|---|---|
| R5-W1 | Clear for cutoff. Whole field, zero margin as above. |
| R5-W2, R5-W3 | Clear for arrow space and regular heights. Weight survives separately as W11. |
| R5-W4 | Clear. `showcase-notes.context-menu.dark.png` now has a dark drawn menu. |
| R5-W5, R5-W6 | Clear for selection pill, pane heading, disabled-on switch and dependent rows. W1 concerns the intersection with focus. |
| R5-W7, R5-W8, R5-W9 | Clear for empty art, critical mark and InfoBar anatomy. W13 remains. |
| R5-W10 | Partial. Prominent text, selected pane, badges and alert outline improved. Resting fields, dialog and Notes edges remain weak (W8). |
| R5-W11, R5-W12 | Clear in ordinary mode for field strokes, spin arrows, classic editor frame, gutter and status treatment. W3 and G20 are separate. |
| R5-W13, R5-W14, R5-W15 | Clear. Inspector fits at the pictured width, page titles, tabs and Settings selection are present, delete toast appears over Notes. |
| R5-W16 | Partial. Section gaps, Lists grid, two-line rows, kit heading, third progress label, Accounts footer and dark swatches improved. Matrix and form offsets, editor edge, nested fill and minutes remain (W15, G20, G9, W16). See also W14. |
| R5-W17 | Partial. Scrim, footer, radius, primary and destructive actions and toast Undo improved. Dialog halo and title remain (W9, W17). |
| R5-W18, R5-W19, R5-W20 | Clear. Divider recedes, dark placeholders read and disabled Prominent retains a silhouette. |
| R5-W21 | Both remain (W11, W12). |
| R5-W22 | Partial. Slight rounding now, still tight with a flush indicator and pinched joins (G8, W1). |
| R5-W23 | Visible (W13). |

| GNOME item | Current disposition |
|---|---|
| R5-L1 | Partial. Full Untitled, still only 222 px panel width (G24). |
| R5-L2 / F20 | Visible. Composed panel, Close instead of preferences header, square outline and 6 px gap (G1, G24). |
| R5-L3 | Partial. Core labels and some edges respond, native high contrast unverified (G14). |
| R5-L4 | Partial. Header, text starts, body frame and empty-state centring remain (G20–22). The pictured editor has similar outer margins on both sides. |
| R5-L5, R5-L6 | Visible. Badge zero persists (G23). The missing plus persists with a width explicitly set by the example (G3). |
| R5-L7 | Partial. Inner border removed, inset fill, missing separators and dismissed gap remain (G9–11). |
| R5-L8 / F2 | Visible in both capture pairs (G2). Native keyboard behaviour open. |
| R5-L9 | Partial. Group spacing, Lists grid, third progress label and heading hierarchy improved. Matrix, demo columns and detached percentage remain (W14–15). |
| R5-L10 | Toast visible as a light card (G16). Banners still inline (G17), no conclusive window-level scene. |
| R5-L11 / F3 | Visible on light cards (G5). |
| R5-L12 | Partial. Disabled dependent labels now dim. Error entry and light tab remain (G13, G15). |
| R5-L13, R5-L14 | Visible. Header excluded, shortcut repeated (G18, G19). |
| R5-L15, R5-L16 | Visible. Small is 18 high and headings miss the icon edge (G12, G21). |

## The changes with the most leverage, in order

These are proposed typed defaults. Reuse the existing focus metrics (`C/theme/tokens.rs:142–168`), `CornerRadii` (`C/protocol.rs:3954`), role and field markers. Keep resolution internal unless an author needs to choose. Expose authored overrides through the same kit and wire types with defaults for old data. Preserve AppKit's native drawing and automatic native roles. Exercise the shared kit on all three platforms.

### 1. Resolve a single visible focus target and geometry

**G1, G2, G6, W1, W2, W6, W7** · core, kit, Win32 and GTK · **high cost**. Distinguish key routing, selection and focus-visible. A modal scope routes keys but delegates the visible cue to its initial actionable child. A list identifies its keyboard lead, with a container fallback when no lead is visible. A direct focus request cannot stand in for a Tab test. Use one owner for the entire visual, including both strokes of TwoTone. Let native controls keep native cues. Where a native editor lives in a painted shell, the shell owns the visible field treatment. Suppress duplicate backend decoration only after the replacement is guaranteed.

Proposed `FocusTarget::{Auto, SelfOnly, ActiveDescendant, Delegate(FocusHandle)}` at the component level and `FocusVisual::{Auto, Native, Themed(FocusRingStyle)}` with optional typed width, signed offset and colour. Keep runtime handles out of serialized theme data. Compute the occupied stroke bands from the fitted control contour, offset and keyline. For a rounded edge at radius r the centreline at signed outward distance d has radius max(0, r + d). Use the same result for paint, reveal, invalidation and collision checks. Reserve outer reach in layout even at rest. Put the marker inside the inner stroke and paint the cue above normal content, below any newer modal. Respect pointer modality and explicit field or calendar styles.

**Headless gate.** Tab and Shift-Tab through a dialog in a card, list with zero, one and multiple selections, a table, nested field and selected swatch. Assert exactly one visible target in the active scope, zero behind the modal and restoration on dismissal. Inspect both bands separately. Intersect them with later opaque children, the selector bar and the expanded thumb. Require an empty intersection and a full perimeter. A 3 × 16 marker at the row origin must fail even if the reported focus ID is correct. Check that an invalid border survives focus. Include a paired pointer path.

### 2. Separate content clipping, effect bounds and scroll clearance

**W1, W3, W5, G2, G5, G18** · both backends and the shared viewport contract · **high cost**, particularly child-window z-order, redraw and native popups. A surface clips backgrounds and descendants to its inner curve. Focus and elevation have explicit paint bounds outside the content frame. Let a parent paint the effect or grant bounded extra reach, once. Keep hit testing unchanged. True scroll and window clips still apply. A popup belongs to its own overlay root. GTK should admit native card shadow extents alongside the existing popover exception. Win32 should precompose decorative washes into the curved layer or mask only the intersecting child paint. Do not cut input regions out of editors casually. `C/protocol.rs:1175–1176` promises rounded clipping and `crates/aluminium-windows/src/capabilities.rs:49` advertises it.

Proposed `SurfaceClip::{Auto, Bounds, RoundedContent}`, `EffectInsets::{Auto, Exact(Insets)}` and `ScrollClearance::{Auto, Overlay, Inset(Insets)}`. Auto reserves max expanded thumb + inset + separation **inside** the viewport for controls, text and ring edges. At 1× start with 6 + 2 + 1 = 9 px on the Win32 trailing side, credit existing inner padding. Backgrounds may extend behind it. Reveal the union of the control and cue through each scroller from inside out, adding end padding where scrolling would otherwise clamp. For a target taller than the viewport reveal its active subpart. Preserve the press-under-pointer exception.

**Headless gate.** Mount first and last controls in a scrolled card inside another scroll view. Reveal each, then change both offsets and resize. Compare observed ring and absolute control displacement against the sum of actual scroll deltas. Require full containment after reveal and precisely the clipped portion during deliberate manual scroll, with no orphan at the old position. Test both scroll axes and RTL. Fail if any critical foreground overlaps the hot thumb. With injected CSS outsets verify continuous bottom shadow reach at left, centre and right and zero hit-area growth. Sample the outside of rail arcs to ensure a rectangular wash cannot escape the parent. Capture extent must include the menu even when it exceeds the owner.

### 3. Derive coupled corners from the actual box

**W2, W4, W5, G7, G8** · core shapes, all kits and backend painters · **medium cost**. Resolve the parent radius against final snapped size first, including pills and per-side constraints. For each child corner tracking that perimeter use **inner = max(0, fitted outer − inset)**, measuring between corresponding outer edges including any border already traversed. Fit once more to the child. Use `CornerPolicy::{Auto, Concentric, Independent, Explicit(CornerRadii)}`. Auto couples a track and end segment, swatch frame and chip, first or last row and box, footer band and dialog. Square adjoining ends in a continuous selected run. For unequal adjacent insets a circular arc cannot share both centres. Equalise the insets for attached shapes or use the independent policy and enough clearance for the child to miss the curve. Never collapse every padded field, calendar day, menu action or dialog button to radius zero. Keep separators out of arcs.

**Headless gate.** Test Sharp, Rounded, Pill, mixed corners, small sizes, row insertion, virtual list recycling and RTL. Given 12 and 2 expect 10. Given 2 and 2 expect 0. Given a 40-high pill and 2 uniform inset expect height 36 and radius 18. Compare measured arc centres from both boxes and verify the mid-arc gap. For independent controls test containment of the visible corners and text. Assert no shared painted pixel between adjacent swatch outlines, with no loss of hit area. Check first, middle and last selected segments and a menu hover at both ends.

### 4. Choose one owner for each surface and state

**G4, G9, G10, G13–17, W8, W10–12** · kit and native adapters · **medium cost** for existing markers, **higher** for native overlays. Resolve `ChromeOwner::{Auto, Native, Surface, Inherit}` once from existing ControlStyle, FieldChrome and SurfaceRole. A framed kit editor gets a flat, background-free inner peer. A list inside a group inherits its parent's fill and requests platform separators. An independent pane can keep a fill. Map invalid, selected, disabled, active-window and contrast states to that owner. Use semantic contrast colours and preserve error indicators. Keep explicit Native in reach. Distinguish the display label in the playground from the override. Prefer native GNOME transient peers when available, keeping the composed fallback.

**Headless gate.** Mount Paper, Sorbet and system fields and cards on deliberately different backgrounds. Count one opaque frame, test that the inner editor occupies the content rect, and that only the owner emits invalid and focus strokes. For an embedded list assert no opaque inset rectangle, n − 1 inset separators and a single perimeter. Check selected-tab and slider marks against the resolved parent with the existing contrast tests. Inject a contrast palette whose separator and text differ. Verify the actual outline token chosen, then check native CSS and system colours on hardware.

### 5. Honour measured minima, shared edges and device pixels

**G3, G11–12, G20–22, G24, W13–16** · core layout, presets and examples · **medium cost**. Use `ControlFit::{Intrinsic, AtLeast(Length), Exact(Length)}` and a typed trailing-slot overflow policy such as `RowOverflow::{Stack, Wrap, Clip}`. Default to measured minima and stack before clipping. Leave explicit hard sizes possible and diagnose conflicts. Replace the Settings 72 with intrinsic width, use a time-specific format, remove dismissed items from spacing, and align related text to a shared measured column. A single-line banner uses a common centre. Resolve `StrokeWidth::{Hairline, Points(f32)}` separately from the size of a layout gap. Snap shared endpoints once, then subtract for widths. Split odd remainders deterministically. Snap stroke centrelines for the parity of their device width.

**Headless gate.** Supply a 143 × 34 spin prototype, two 72-wide requests and a narrow form. Test the corrected default preserves both action rectangles, the value and label gap after reflow. Explicit Exact stays exact and produces a diagnostic if impossible. Toggle the banner with a 24-unit gap. Compare header and subsequent row edges before and after. Run odd and even widths at 1×, 1.25×, 1.5× and 2×, separately with 200% text. Assert adjacent endpoints agree, a hairline occupies one physical pixel, opposite insets differ by at most one device pixel after rounding, and the last snapped edge equals the container edge. This cannot establish antialiasing quality.

### What to record for the tests

Extend `C/headless.rs:75,115–119,1920,2050–2063,3167–3204` and `T/polish/model.rs:816`. Existing frames, radii, borders, shadows, focus, Tab, scroll offsets and `absolute_frame` are useful. The static polish layout assumes scroll at the top. Snapshot **after** input and layout, with clip ancestors, actual offset, effective focus owner and modality, stroke paths, paint order, effect bounds, thumb exclusions and native peer metrics. Record the resolved drawing instructions the backends consume. Feed deterministic native metrics where headless lacks GTK or HWND data. Use independent containment, distance and intersection assertions in `T/polish/mod.rs:217` and deliberately broken fixtures for each rule. A test that regenerates both expected and actual corners with the same helper will miss the regression. Native CSS application, HWND occlusion, antialiasing and perceived contrast still require pixels.


## Missing evidence and native sign-off

G lacks both appearances of `gallery.pickers-color`, `gallery.pickers-swatches` and `gallery.pickers-color-open`. A supplies the first two plus five date/picker pairs. **The open colour flyout remains unpictured on GTK.** `gallery.pickers-color-no-gradient` is intentionally headless-only (`tests/visual/scenes/gallery.scenes:96–99`). Retain the existing focused field, swatch-arrow, calendar-open, table-focused and table-scrolled scenes as controls. Add the following deltas before blessing changes.

| Proposed scene family | States currently missing together | Confirmation |
|---|---|---|
| `focus-card` | Every control as first, middle and last in nested scrolled cards, with a touching opaque neighbour. Tab forward/back, click, disable, re-enable, wheel half out and back, resize, switch windows. Capture before reveal, after and after manual scroll. | Native keyboard on both, including GTK Tab versus direct request (G1, G2, G6), Win32 keyboard indicators on and off (W1, W6). A person should always be able to point to the active target. |
| `focus-popup` | Open dialog, alert, context menu, submenu, combo and picker from each window corner by pointer and keyboard. Traverse first and last items and footer actions. Include Escape, focus return and a second popup. | W7, G1, G18. Capture full window plus transient bounds with the OS compositor for comparison. Distinguish clipping by the harness from clipping on screen. |
| `coupled-corners` | First/last hovered, pressed and selected in boxed and virtual lists, adjacent selections, selection separate from lead, recycled row at the scroll seam. First/middle/last segments, first and last swatches across a wrap, calendar corner days with today, chosen and focus independent. | W1, W2, W4, G6–8. A person should distinguish selection from focus at normal size in both appearances. Check kit and platform, including RTL. |
| `picker-edges` | GTK open colour flyout, short viewport, maximum saturation/value corners, hue and alpha at both ends, focus into hex editor and back, keyboard and drag. | Verify actual HWND masks over contrasting backgrounds (W5), GTK input method, caret and single frame (G4), and overlay shadow on light cards (G5). |
| `playground-edges` | Reproduce P wide and just either side of stacking. For Preview, Tokens and Contrast include resting, hot and dragged thumbs, both axes, last control focused. Auto, explicit Native and themed side by side, Sharp, Rounded, Pill and custom compact. | W3, W10, G3. Native pointer to check reachability of Save, Min, both spin actions and the last slider position. |
| `scale-and-contrast` | Same geometry on odd widths at 100%, 125%, 150% and 200%, then move between monitors. Separate 200% text and desktop high contrast from simulated contrast. Include dark mode, a custom light accent and inactive windows. | W8–9, G13–15. Inspect unresampled pixels for broken curves, doubled or soft borders and banding. Judge legibility, hit comfort, hierarchy, icon weight and shadow intensity at normal size. Check GTK with libadwaita and plain GTK fallback. |

## Suggested coding phases and exclusive file ownership

1. **Evidence and contract.** The test owner takes `tests/visual/scenes/{gallery,theme,showcase-notes,showcase-settings}.scenes`, `T/polish/{model,mod,scenes}.rs`, `T/native/{gtk,windows}.rs` and baseline updates. Capture actual keyboard modality and full native bounds. The core owner takes `C/{protocol,headless,layout}.rs`, `C/protocol/`, `C/theme/{tokens,layout}.rs` and wire counterparts. Agree on one geometry record, unit convention and negative fixtures before adapters depend on it.
2. **Shared behaviour.** The controls owner takes `C/controls/`, `C/theme/{components,presets,swatch,table}.rs` and `C/theme/kit/`. The composition owner takes `C/components/content/{list,form,feedback}.rs` and `C/components/shell/{dialog,navigation,toast}.rs`. Implement focus delegation, fitted corners, selection spacing, inherited fills and adaptive rows. Each adds its own small component fixtures. Keep the phase 1 owner for changes to the shared contract.
3. **Native rendering in parallel after the contract.** Windows owns `W/{draw,procs,order,behind,frames,cues,list_focus,overlay_scroll,field_frame,drawn_alert,drawn_menu}.rs`, `W/table/` and `crates/aluminium-windows/src/{logic,capabilities}.rs`. GTK owns `G/{canvas,css,props,focus,driver,adw,appearance,metrics,native,number,menu}.rs` and `G/table/`. Finish focus, reveal, child masking, effects, native states and peer handling. Test fallback paths explicitly.
4. **Examples and acceptance.** One examples owner takes `E/theme-rs`, `E/gallery-rs`, `E/showcase-settings` and `E/showcase-notes`. Remove the hard stepper width, label the native sample accurately, align text and repair the remaining demonstrations. The phase 1 test owner collects native evidence and updates only reviewed goldens. Gate first on geometry, then on the keyboard and scale checks above. Keep unrelated taste changes in a separate pass.
