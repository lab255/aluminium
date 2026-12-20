# Wave 5 design review: macOS 26

- **Reviewer:** Fable (design lead), 2026-12-17
- **Commit:** `c5c169ed` · **Captures:** `tests/visual/baselines/macos-26/` at the commit (blessed from CI run [49861631334](https://github.com/lab255/aluminium/actions/runs/49861631334)); all 102 goldens of the 51 scenes were opened, light and dark
- **Contact sheets:** [docs/design/screens/wave5/contact-sheets/](../screens/wave5/contact-sheets/README.md)
- **Reference apps:** macOS System Settings, Notes, Finder. The reviewer cannot open them; idiom fidelity (criterion 10) is scored from knowledge of those apps on macOS 26, not from a side-by-side comparison.
- **Rubric:** [README.md](README.md#the-rubric) (`DESIGN_SYSTEM.md` §9.3). Passes at 16 of 20 with no zero.

## Summary

- Scenes: 51 · passing: 35 · failing: 16 (each with an open task below)
- By example: gallery 20 of 25 pass, Notes 3 of 13, Settings 12 of 13.
- Blocking findings: 5
  1. Alerts and the context menu are captured as a bare rectangle with no frame, corner radius, shadow or dimming; in one appearance the rectangle has the window's own colour and no visible edge. Six scenes score zero on chrome ([R5-M1](#r5-m1)).
  2. The Notes showcase does not read as a macOS notes app: two-line rows 34 pt high with no padding, the note list drawn as a bordered card inside its pane, a boxed title field and a boxed body, and a status bar at body size ([R5-M4](#r5-m4), [R5-M5](#r5-m5)).
  3. A sidebar focused from the keyboard draws a 3 pt focus ring round the list, and each sidebar section is a list of its own, so the ring encloses one section only ([R5-M2](#r5-m2)).
  4. High contrast changes list cards and the error colour, but not group cards, dividers, the dialog panel, the editor or any native control ([R5-M6](#r5-m6)).
  5. The captures hold the client area only: no title bar and no `NSToolbar`, so the three toolbar-search scenes cannot show the search field they exist to show ([R5-M8](#r5-m8)).

## How the scores were made

- A 2 means no finding against that criterion in that scene; any finding caps it at 1; a 0 is given only where the rubric's zero column applies.
- One defect lowers one criterion per scene. A finding lists several criteria only when it names several separate visible defects (the sidebar focus ring counts under chrome, not also under idiom).
- A criterion a scene cannot show is carried over from the scenes that can, and written with an asterisk (the sources are listed under "Scores").
- Chrome is scored on what the capture holds: the sidebar, split dividers, in-window bars, sheets and menus. The title bar and toolbar are not in the captures.
- **Frameless alert and menu captures score 0 on chrome.** The six scenes show the alert or menu as a bare rectangle. That is a capture defect and may not be the product's, but the golden is what gates, and it cannot vouch for the alert's look; the scenes fail with a WS-7 task rather than pass unseen.
- Hover and pressed are in no scene and are not scored.
- High contrast is scored under criterion 7; a high-contrast scene that looks like the normal one is a finding.
- Text contrast the contrast ruling exempts (the platform's own preset, colours unchanged) is noted but not scored.

## Scores

Criteria: 1 spacing · 2 alignment · 3 hierarchy · 4 grouping · 5 chrome · 6 states · 7 dark and contrast · 8 resizing · 9 empty/loading/error · 10 idiom.

A score with an asterisk is carried over from the scenes that can show the criterion:

- criterion 6 from `gallery.controls` and the two `controls-focus-*` scenes (2);
- criterion 8 from the same example's `compact` scene, and for the gallery also `navigation-inspector` (2 for all three examples);
- criterion 9 from the same example's empty and error scenes (gallery: `forms-error`, `feedback`, `feedback-toast`, `lists`; Notes: `empty-folder`, `search-empty`, `no-selection`; Settings: `advanced-errors`, `accounts`; 2 for all three).

Hover and pressed are in no scene and are not scored (see "Not scored from captures").

| Scene | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | Total | Pass | Task |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| `gallery` | 1 | 1 | 2 | 2 | 2 | 2 | 2 | 2* | 2* | 2 | 18 | pass | [R5-M3](#r5-m3), [R5-M10](#r5-m10) |
| `gallery.controls` | 1 | 1 | 2 | 2 | 2 | 2 | 2 | 2* | 2* | 2 | 18 | pass | [R5-M3](#r5-m3), [R5-M10](#r5-m10) |
| `gallery.controls-focus-buttons` | 1 | 1 | 2 | 2 | 2 | 2 | 2 | 2* | 2* | 2 | 18 | pass | [R5-M3](#r5-m3), [R5-M10](#r5-m10) |
| `gallery.controls-focus-text` | 1 | 1 | 2 | 2 | 2 | 2 | 2 | 2* | 2* | 2 | 18 | pass | [R5-M3](#r5-m3), [R5-M10](#r5-m10) |
| `gallery.text` | 1 | 1 | 2 | 2 | 1 | 2* | 2 | 2* | 2* | 2 | 17 | pass | [R5-M2](#r5-m2), [R5-M3](#r5-m3), [R5-M10](#r5-m10) |
| `gallery.forms` | 1 | 1 | 2 | 2 | 1 | 2 | 2 | 2* | 2* | 2 | 17 | pass | [R5-M2](#r5-m2), [R5-M3](#r5-m3), [R5-M10](#r5-m10) |
| `gallery.forms-error` | 1 | 1 | 2 | 2 | 2 | 1 | 2 | 2* | 2 | 2 | 17 | pass | [R5-M9](#r5-m9), [R5-M10](#r5-m10) |
| `gallery.lists` | 1 | 1 | 2 | 2 | 1 | 1 | 2 | 2* | 2 | 2 | 16 | pass | [R5-M4](#r5-m4) |
| `gallery.dialogs-dialog` | 1 | 1 | 2 | 2 | 2 | 2* | 2 | 2* | 2* | 2 | 18 | pass | [R5-M9](#r5-m9) |
| `gallery.navigation` | 1 | 1 | 2 | 1 | 1 | 2 | 2 | 2* | 2* | 2 | 16 | pass | [R5-M10](#r5-m10), [R5-M11](#r5-m11) |
| `gallery.navigation-inspector` | 1 | 1 | 2 | 1 | 1 | 2 | 2 | 2 | 2* | 2 | 16 | pass | [R5-M10](#r5-m10), [R5-M11](#r5-m11) |
| `gallery.feedback` | 1 | 1 | 2 | 1 | 1 | 2* | 2 | 2* | 2 | 2 | 16 | pass | [R5-M10](#r5-m10) |
| `gallery.feedback-toast` | 1 | 1 | 1 | 1 | 1 | 2* | 2 | 2* | 2 | 2 | 15 | FAIL | [R5-M7](#r5-m7), [R5-M10](#r5-m10) |
| `gallery.layout` | 1 | 1 | 2 | 2 | 1 | 2* | 2 | 2* | 2* | 2 | 17 | pass | [R5-M10](#r5-m10) |
| `gallery.layout-metrics` | 1 | 1 | 2 | 2 | 1 | 2* | 2 | 2* | 2* | 2 | 17 | pass | [R5-M10](#r5-m10) |
| `gallery.kit` | 1 | 1 | 1 | 2 | 1 | 2 | 2 | 2* | 2* | 2 | 16 | pass | [R5-M10](#r5-m10) |
| `gallery.compact` | 1 | 2 | 2 | 2 | 2 | 1 | 2 | 2 | 2* | 2 | 18 | pass | [R5-M4](#r5-m4), [R5-M10](#r5-m10) |
| `gallery.dialogs-alert` | 1 | 1 | 2 | 1 | 0 | 2* | 1 | 2* | 2* | 2 | 14 | FAIL | [R5-M1](#r5-m1), [R5-M10](#r5-m10) |
| `gallery.dialogs-alert-destructive` | 1 | 1 | 2 | 1 | 0 | 2* | 1 | 2* | 2* | 2 | 14 | FAIL | [R5-M1](#r5-m1), [R5-M10](#r5-m10) |
| `gallery.search` | 1 | 1 | 2 | 2 | 1 | 1 | 2 | 2* | 2* | 2 | 16 | pass | [R5-M8](#r5-m8), [R5-M10](#r5-m10) |
| `gallery.controls-high-contrast` | 1 | 1 | 2 | 2 | 2 | 2 | 1 | 2* | 2* | 2 | 17 | pass | [R5-M6](#r5-m6), [R5-M10](#r5-m10) |
| `gallery.forms-error-high-contrast` | 1 | 1 | 2 | 2 | 2 | 1 | 1 | 2* | 2 | 2 | 16 | pass | [R5-M6](#r5-m6), [R5-M10](#r5-m10) |
| `gallery.lists-high-contrast` | 1 | 1 | 2 | 2 | 1 | 1 | 1 | 2* | 2 | 2 | 15 | FAIL | [R5-M4](#r5-m4), [R5-M6](#r5-m6) |
| `gallery.dialogs-dialog-high-contrast` | 1 | 1 | 2 | 2 | 2 | 2* | 1 | 2* | 2* | 2 | 17 | pass | [R5-M6](#r5-m6) |
| `gallery.feedback-high-contrast` | 1 | 1 | 2 | 1 | 1 | 2* | 1 | 2* | 2 | 2 | 15 | FAIL | [R5-M6](#r5-m6), [R5-M10](#r5-m10) |
| `showcase-notes` | 1 | 1 | 1 | 1 | 2 | 2 | 2 | 2* | 2* | 1 | 15 | FAIL | [R5-M4](#r5-m4), [R5-M5](#r5-m5) |
| `showcase-notes.compact` | 1 | 2 | 1 | 1 | 2 | 2* | 2 | 2 | 2* | 2 | 17 | pass | [R5-M5](#r5-m5) |
| `showcase-notes.delete-alert` | 1 | 1 | 1 | 1 | 0 | 2 | 1 | 2* | 2* | 1 | 12 | FAIL | [R5-M1](#r5-m1), [R5-M5](#r5-m5) |
| `showcase-notes.empty-folder` | 2 | 1 | 1 | 1 | 1 | 2 | 2 | 2* | 2 | 1 | 15 | FAIL | [R5-M2](#r5-m2), [R5-M5](#r5-m5) |
| `showcase-notes.sidebar-collapsed` | 1 | 2 | 1 | 1 | 2 | 2 | 2 | 2* | 2* | 1 | 16 | pass | [R5-M5](#r5-m5) |
| `showcase-notes.delete-toast` | 1 | 1 | 1 | 1 | 2 | 2 | 2 | 2* | 2* | 1 | 15 | FAIL | [R5-M5](#r5-m5), [R5-M7](#r5-m7) |
| `showcase-notes.search` | 1 | 1 | 1 | 1 | 1 | 1 | 2 | 2* | 2 | 2 | 14 | FAIL | [R5-M5](#r5-m5), [R5-M8](#r5-m8) |
| `showcase-notes.search-empty` | 2 | 1 | 1 | 1 | 1 | 1 | 2 | 2* | 2 | 2 | 15 | FAIL | [R5-M5](#r5-m5), [R5-M8](#r5-m8) |
| `showcase-notes.no-selection` | 1 | 1 | 1 | 1 | 1 | 2 | 2 | 2* | 2 | 2 | 15 | FAIL | [R5-M2](#r5-m2), [R5-M5](#r5-m5) |
| `showcase-notes.context-menu` | 1 | 1 | 1 | 1 | 0 | 2 | 1 | 2* | 2* | 1 | 12 | FAIL | [R5-M1](#r5-m1), [R5-M5](#r5-m5) |
| `showcase-notes.settings` | 2 | 2 | 2 | 2 | 2 | 2* | 2 | 2* | 2* | 1 | 19 | pass | [R5-M12](#r5-m12) |
| `showcase-notes.high-contrast` | 1 | 1 | 1 | 1 | 2 | 2 | 1 | 2* | 2* | 1 | 14 | FAIL | [R5-M5](#r5-m5), [R5-M6](#r5-m6) |
| `showcase-notes.delete-alert-high-contrast` | 1 | 1 | 1 | 1 | 0 | 2 | 1 | 2* | 2* | 1 | 12 | FAIL | [R5-M1](#r5-m1), [R5-M6](#r5-m6) |
| `showcase-settings` | 2 | 2 | 2 | 2 | 2 | 2 | 2 | 2* | 2* | 1 | 19 | pass | [R5-M12](#r5-m12) |
| `showcase-settings.general` | 2 | 2 | 2 | 2 | 2 | 2 | 2 | 2* | 2* | 1 | 19 | pass | [R5-M12](#r5-m12) |
| `showcase-settings.appearance` | 2 | 2 | 2 | 2 | 2 | 2 | 2 | 2* | 2* | 1 | 19 | pass | [R5-M12](#r5-m12) |
| `showcase-settings.accounts` | 1 | 2 | 2 | 1 | 2 | 2 | 1 | 2* | 2 | 1 | 16 | pass | [R5-M4](#r5-m4), [R5-M12](#r5-m12) |
| `showcase-settings.accounts-banner-dismissed` | 1 | 2 | 2 | 1 | 2 | 2 | 1 | 2* | 2* | 1 | 16 | pass | [R5-M9](#r5-m9), [R5-M12](#r5-m12) |
| `showcase-settings.notifications` | 2 | 2 | 2 | 2 | 2 | 2 | 2 | 2* | 2* | 1 | 19 | pass | [R5-M12](#r5-m12) |
| `showcase-settings.notifications-disabled` | 2 | 2 | 2 | 2 | 2 | 1 | 2 | 2* | 2* | 1 | 18 | pass | [R5-M9](#r5-m9) |
| `showcase-settings.advanced-errors` | 2 | 2 | 2 | 2 | 2 | 1 | 2 | 2* | 2 | 1 | 18 | pass | [R5-M9](#r5-m9) |
| `showcase-settings.advanced-reset-alert` | 2 | 2 | 2 | 1 | 0 | 1 | 1 | 2* | 2 | 1 | 14 | FAIL | [R5-M1](#r5-m1) |
| `showcase-settings.search` | 2 | 2 | 2 | 2 | 1 | 1 | 2 | 2* | 2* | 1 | 17 | pass | [R5-M8](#r5-m8) |
| `showcase-settings.compact` | 2 | 2 | 2 | 2 | 2 | 2 | 2 | 2 | 2* | 2 | 20 | pass |  |
| `showcase-settings.general-high-contrast` | 2 | 2 | 2 | 2 | 2 | 2 | 1 | 2* | 2* | 1 | 18 | pass | [R5-M6](#r5-m6) |
| `showcase-settings.advanced-errors-high-contrast` | 2 | 2 | 2 | 2 | 2 | 1 | 1 | 2* | 2 | 1 | 17 | pass | [R5-M6](#r5-m6) |

## Findings

One per line: location (scene, region) · criterion · concrete fix · owner. Coordinates are points in the capture; ids and frames are from the `.layout.txt` beside each golden.

| Scene | Location | Criterion | Fix | Owner | Task |
|---|---|---|---|---|---|
| `gallery.dialogs-alert`, `gallery.dialogs-alert-destructive`, `showcase-notes.delete-alert`, `showcase-notes.delete-alert-high-contrast`, `showcase-settings.advanced-reset-alert` | The alert, e.g. gallery x 350–610, y 210–350: a square-cornered rectangle with no border, shadow or dimmed window behind it, cutting through the cards under it. In Notes light it is white on the white editor and has no visible edge; in dark it has the window's colour in every scene. | 5 (0), 4, 7 | Capture the sheet as the window server shows it: render the sheet window with its frame, corner radius and shadow, and the parent window dimmed, then composite. Until then the golden does not show what a user sees and cannot gate the alert's look. | WS-7 visual/test (capture), with the AppKit driver hook from WS-5 AppKit | [R5-M1](#r5-m1) |
| `showcase-notes.context-menu` | The menu, x 223–396, y 72–165: a flat rectangle with no radius, border or shadow; the rows under it show to its right ("ell c…", "neo…") and the row below is cut at y 165. | 5 (0), 7 | As above for the menu window: capture `NSMenu`'s own window with its frame. | WS-7 visual/test, WS-5 AppKit | [R5-M1](#r5-m1) |
| `gallery.text`, `.forms`, `.lists`, `.navigation`, `.navigation-inspector`, `.feedback`, `.feedback-toast`, `.layout`, `.layout-metrics`, `.kit`, `.lists-high-contrast`, `.feedback-high-contrast`; `showcase-notes.empty-folder`, `.no-selection` | Sidebar, x 3–218: a 3 pt accent focus ring round the focused list. Each section is its own list, so the ring wraps "Components" (y 22–224) or "System" (y 246–309) alone, and in Notes wraps the single Trash row (y 143–179). | 5 | A sidebar list draws no focus ring (`focusRingType = .none`, as a source list); focus shows as the accent selection, which is already there. Make the sidebar one list across its sections so arrow keys cross them. | WS-5 AppKit (ring); WS-10 (one list per sidebar) | [R5-M2](#r5-m2) |
| every gallery scene but `compact`; every Notes main-window scene but `compact` and `sidebar-collapsed` | Sidebar section header ("Components" `#4` at [4,4], "Library"): its text starts at x 6, 8 pt left of the row icons (x 14) and 32 pt left of the row titles (x 38), and sits 4 pt from the top of the pane. | 2 | Inset the header to the rows' icon edge and give it the section-header top inset; take the top inset from the window insets so it clears the title bar under full-size content. | WS-10 (Sidebar component) | [R5-M3](#r5-m3) |
| every gallery scene (`gallery`, `.controls*`, `.text`, `.forms*`, `.lists*`, `.dialogs-*`, `.navigation*`, `.feedback*`, `.layout*`, `.search`; in part `.kit` and `.compact`) | Page sections are stacked at `Space::Control`, not `Space::Group`: in `gallery.controls` card `#38` ends at y 236, the next header "Toggles" `#64` is at 244 (8 pt above it) and its card `#65` at 266 (6 pt below it), where the macOS Group metric is 20. A header sits almost midway between two cards. The same 8 and 6 hold in every page's dump; `.kit` and `.compact` mix 20 and 8 (`.compact`: 20 before "Multiple selection", 8 before "Rows with detail"). The Settings showcase has 20 between groups and is not affected. | 1 | Stack sections at `Space::Group`, or build the pages from `Section`. | WS-10 (gallery example content) | [R5-M10](#r5-m10) |
| `gallery`, `gallery.controls`, `.controls-focus-buttons`, `.controls-focus-text`, `.controls-high-contrast`, `.search`, `.kit` | Controls matrix: the column headers start at x 88 in Buttons and Selection, 99 in Toggles and 91 in Text entry (labels `#40`, `#67`, `#99`, `#155`), so the four groups' columns do not line up. | 2 | Give the four groups one shared label-column width (the widest label, "Checkbox off"). | WS-10 (gallery example content) | [R5-M10](#r5-m10) |
| `gallery.lists`, `.lists-high-contrast` | The 2×2 grid: "Multiple selection" header at x 372 and its card at 374, "Empty" header at 378 and its card at 380; left cards end at 354 and 360. | 2 | Put the four lists in one `Grid` with two equal columns. | WS-10 (gallery example content) | [R5-M4](#r5-m4) |
| `gallery.lists`, `.lists-high-contrast`, `.compact`; every Notes scene with note rows; `showcase-settings.accounts`, `.accounts-banner-dismissed` | Two-line rows are 34 pt high with the title and subtitle touching the row edges and no gap between rows (Notes list, "Rows with detail", Accounts list). | 1 | Give a two-line row the row inset above and below (8 pt each: 46–48 pt rows) and a hairline or gap between rows. | WS-10 (List row) | [R5-M4](#r5-m4) |
| `gallery.lists`, `.lists-high-contrast`, `.compact` | "Multiple selection": two adjacent selected rows meet in a visible seam at y 106, with corner notches at x 597 and 938 that show most in high contrast. | 6 | Draw adjacent selected rows as one shape: round only the outer corners of a run. | WS-10 (List selection) | [R5-M4](#r5-m4) |
| every Notes main-window scene | Note list pane, x 221–441: the list is a bordered, rounded card filling the pane (outline x 222–441, y 37–615), doubling the split dividers. High contrast turns it into a heavy rounded box. Its selection is inset 2 pt from the pane; the sidebar's is inset 6 pt. | 4 | In a split pane a list has no card: plain rows on the pane's background, selection inset as in the sidebar. | WS-10 (List in a pane; Notes example content) | [R5-M5](#r5-m5) |
| `showcase-notes`, `.delete-alert`, `.sidebar-collapsed`, `.delete-toast`, `.context-menu`, `.high-contrast`, `.delete-alert-high-contrast` | Editor, x 462–980: the title is a bordered text field (rounded) and the body a bordered box (square corners), 6 pt apart. Notes has neither border. | 10 | Borderless title and body on the pane background; the title as Title 2 text. Needs a borderless option on `TextInput` and the text area if there is none. | WS-10 (Notes example content; control option from WS-5 AppKit if missing) | [R5-M5](#r5-m5) |
| every Notes main-window scene | Status bar, y 616–640: "5 notes" and "Edited 12 December 2026" are body size (labels `#61`, `#62`, 16 pt high) in the primary colour, as heavy as the content above. | 3 | `DESIGN_SYSTEM.md` §5.2: the macOS status bar is at small control size; use the small size and the secondary label colour. | WS-10 (StatusBar component) | [R5-M5](#r5-m5) |
| `showcase-notes.empty-folder` | Both panes show an empty state with a "New Note" button side by side; the folder is Trash, where a new note makes no sense. "Notes in this folder appear here." wraps to leave "here." alone on a line in a 220 pt pane (the centred-label early wrap from #41 may still be open). | 3, 10 | One call to action (the editor pane's); no button in Trash and a Trash message ("Deleted notes appear here."). Check the centred label's wrap width against the pane. | WS-10 (Notes example content); WS-4 core layout for the wrap | [R5-M5](#r5-m5) |
| `showcase-notes.search`, `.search-empty` | Sidebar: "Work" stays selected while the list shows "Search Results" from every folder. | 6 | Clear or dim the sidebar selection while a search is active. | WS-10 (Notes example content) | [R5-M5](#r5-m5) |
| `gallery.search`, `showcase-notes.search`, `.search-empty`, `showcase-settings.search` | The search field is in the `NSToolbar`, which the capture does not hold; the scene shows only the filtered result. In the gallery and Settings the sidebar shows one row and no selection while the page is still Controls or General. | 5, 6 | Capture the window with its title bar and toolbar (see "Not scored"). In the examples, keep the current page's row selected when it survives the filter, or show the first match. | WS-7 visual/test (capture); WS-10 (example content) | [R5-M8](#r5-m8) |
| all nine high-contrast scenes | Group cards, row dividers, the dialog panel, the banners' fills, the empty-state icons and the Notes editor look as they do without high contrast, while list cards gain a dark 1 pt border and error text darkens. No native control changes: the setting is simulated and AppKit does not read it. | 7 | Give every bordered surface role (Group, Card, Dialog, Popover, Banner) and the divider the high-contrast border the list card has; raise the empty-state icon to the secondary label colour. For native controls, either have the test hook set the appearance AppKit reads or say in the scene that natives are out of scope. | WS-10 design kit (tokens); WS-7 visual/test (native controls under the simulated setting) | [R5-M6](#r5-m6) |
| `gallery.feedback-toast`, `showcase-notes.delete-toast` | Toast, x 394–566, y 572–612: "Undo" is a plain button in the label colour, the same as the message, in the gallery; in Notes it is greyer than the message. | 3 | The toast's action takes the accent colour (or a bordered small button) in every window state. | WS-10 design kit (Toast style) | [R5-M7](#r5-m7) |
| `gallery.forms-error`, `.forms-error-high-contrast`, `showcase-settings.advanced-errors`, `.advanced-errors-high-contrast`, `.advanced-reset-alert` | The field in error looks like any field: "not a url" (Settings, x 523–789, y 50–74) has no mark at all, and the focused one shows only the blue focus ring. The message sits under the label, 270–340 pt from the field. | 6 | Mark the control itself (a danger-coloured border or ring that stays when focus leaves) and tie the message to it. | WS-10 (Field); WS-5 AppKit if the border needs a native hook | [R5-M9](#r5-m9) |
| `showcase-settings.notifications-disabled` | "Notify me about" and "Quiet hours": the switches and number fields dim, the row labels stay at full strength, and the hour steppers (x 677–695) keep their enabled look. | 6 | A disabled row dims its label to the disabled label colour; the stepper follows its field's enabled state. | WS-10 (`Section::enabled`); WS-5 AppKit (stepper) | [R5-M9](#r5-m9) |
| `showcase-settings.accounts-banner-dismissed` | The "Accounts" header is at y 40 (label `#74` [18,40]); a pane's first header is at y 20 (`showcase-settings` `#21` [18,20]). The dismissed banner leaves 20 pt of space. | 1 | A dismissed banner leaves the layout with its gap. | WS-10 (Banner); WS-4 core layout if the gap belongs to the stack | [R5-M9](#r5-m9) |
| `gallery.dialogs-dialog`, `.dialogs-dialog-high-contrast` | Dialog panel `#219`, 183 × 144: the name field is 99 pt wide and the two buttons fill the width. A macOS sheet is at least about 260 pt wide with its buttons trailing. | 1 | Give `Dialog` a minimum width from the theme (260 pt on macOS) and trail the buttons. | WS-10 (Dialog) | [R5-M9](#r5-m9) |
| `gallery.navigation`, `.navigation-inspector` | "The General tab's content." starts at x 243; every other text on the page starts at 241. The nested split (y 152–372) has no frame and runs into the page; at 1200 pt its two dividers differ (1 px dark at x 461, 2 px grey at x 959). | 2, 4 | The 2 pt is the label inset already logged for the core layout. Put the nested split in a bordered group and draw both dividers the same. | WS-4 core layout (inset); WS-10 (gallery example content); WS-5 AppKit (inspector divider) | [R5-M11](#r5-m11), [R5-M10](#r5-m10) |
| `gallery.feedback`, `.feedback-toast`, `.feedback-high-contrast` | Progress group: a third bar at y 408 has no label; "60%" is at the far right (x 901) while its bar ends at x 433. | 2, 4 | Label the third bar; put the value at the end of its bar or make the bar fill the row. | WS-10 (gallery example content) | [R5-M10](#r5-m10) |
| `gallery.layout`, `.layout-metrics` | Metrics overlay: the Name field starts at x 78 and the Email field at x 75 (`#209`, `#212`); the checkbox is at 44. | 2 | Build the sample from a column `Form`, so the fields share a leading edge. | WS-10 (gallery example content) | [R5-M10](#r5-m10) |
| `gallery.kit` | "Platform" and "Buttons" are two headers of the same size and weight on consecutive lines (y 62 and 84); the gap after the Buttons card is 29 pt and after the Toggles card 17 pt. | 3, 1 | Make the kit's name a Title 3 heading over its groups; use `Space::Group` between all groups. | WS-10 (gallery example content) | [R5-M10](#r5-m10) |
| `showcase-settings.accounts`, `.accounts-banner-dismissed` | Accounts: the list (white, x 254–787) sits inside a group card with 12 pt of padding, a card in a card. The warning icon on the selected row (x 770, y 173) is orange on grey, under 3:1 in light. | 4, 7 | Let the list be the group (no inner box). Use the label colour for the icon on a selected row, or the darker warning tone. | WS-10 (Settings example content; List in a Group) | [R5-M12](#r5-m12) |
| every Settings scene with the sidebar | Sidebar icons: the Accounts and Advanced symbols are lighter and thinner than General and Appearance. The same shows in the gallery lists (people and folder icons). | 10 | Render every sidebar symbol in one rendering mode and weight (monochrome, the label colour). | WS-5 AppKit (Image symbols) | [R5-M12](#r5-m12) |
| `showcase-notes.settings` | The Settings window is 600 × 480 for three rows; 340 pt below the group is empty. | 10 | Size a Settings window to its pane's content on macOS (§6.1: windows are sized to content). | WS-10 (Settings component) | [R5-M12](#r5-m12) |
| `showcase-settings.notifications`, `.appearance` | Quiet hours reads "22 : 0" and "7 : 0"; the first two accent swatches are the same blue. | 10 | Pad minutes to two digits; make the first swatch the multicolour one. | WS-10 (Settings example content) | [R5-M12](#r5-m12) |
| `gallery.forms-error`, `showcase-settings.advanced-errors` (noted, not scored) | Error text is system red at footnote size on the group fill, about 3.5:1 in light. The contrast ruling exempts the platform's own preset; high contrast darkens it. | 7 | None required. Consider the darker red at footnote size. | WS-10 design kit | — |

Earlier backlog items checked against these captures:

- Prominent buttons drawing a light tint with dark text (#54): fixed. They are accent-filled with white text in every scene.
- The switch caught mid-animation in `layout-metrics` (#54 round 2): fixed. It is fully on in light and dark.
- Alert scenes captured after the driver answered (#54): the alert is now up in the capture, but without its frame ([R5-M1](#r5-m1)).
- Toolbar search capture (#54): still not shown ([R5-M8](#r5-m8)).
- The centred wrapping label wrapping early (#41): possibly still open, see `showcase-notes.empty-folder`.

## Not scored from captures

What this platform's captures cannot show, and who checks it on real hardware (the owner, on a Mac running macOS 26, unless noted):

- **Title bar and toolbar.** The captures hold the client area only. The unified title bar, the traffic lights, the window title and subtitle, the `NSToolbar` with its sidebar toggle, appearance commands and search field, and whether the sidebar's first header clears the title bar under full-size content were not scored. Criterion 5 was scored on the sidebar, the split dividers, in-window bars, sheets and menus.
- **Materials.** Sidebar vibrancy, glass and popover materials are drawn opaque (§9.2).
- **Hover and pressed states**, and every transition: no scene holds them. A scene with a held press would let criterion 6 cover them (WS-7).
- **Native controls under Increase Contrast.** The setting is simulated; AppKit's own high-contrast drawing was not seen.
- **Alerts and menus as the window server draws them:** sheet frame, shadow, dimming, the app icon in an alert, menu corner radius ([R5-M1](#r5-m1)).
- **The menu bar**, which holds every command on macOS.
- **2x rendering and real font rasterisation;** the captures are 1x.
- **Window frame autosave, live resizing and split-divider dragging.**
- **The theme example's window** is 1024 × 661 on the CI runner, whose 1024 × 768 screen caps the 1100 × 720 window (PR #99, "Rebaseline"; routed to WS-7). It is not one of these 51 scenes.

## Wave-6 tasks

One line per task. A failing scene links here from its row.

- <a id="r5-m1"></a>**R5-M1** · WS-7 visual/test, with WS-5 AppKit for the driver hook · `gallery.dialogs-alert`, `gallery.dialogs-alert-destructive`, `showcase-notes.delete-alert`, `showcase-notes.delete-alert-high-contrast`, `showcase-notes.context-menu`, `showcase-settings.advanced-reset-alert` · Capture a sheet and a context menu as the window server shows them (own window frame, radius, shadow, parent dimmed), then re-bless and re-score the six scenes.
- <a id="r5-m2"></a>**R5-M2** · WS-5 AppKit; WS-10 for the component · gallery pages reached from the keyboard, `showcase-notes.empty-folder`, `showcase-notes.no-selection` · No focus ring round a sidebar list; one list per sidebar across its sections.
- <a id="r5-m3"></a>**R5-M3** · WS-10 · every scene with a sidebar section header · Align the header with the rows' icon edge and give it a top inset that follows the window insets.
- <a id="r5-m4"></a>**R5-M4** · WS-10 (List) · `gallery.lists`, `gallery.lists-high-contrast`, `gallery.compact`, `showcase-notes` and its row scenes, `showcase-settings.accounts` · Two-line rows get the row inset and a separator; adjacent selected rows draw as one shape; the gallery's four lists share a two-column grid.
- <a id="r5-m5"></a>**R5-M5** · WS-10 (Notes example content, List and StatusBar components) · `showcase-notes`, `.delete-alert`, `.empty-folder`, `.delete-toast`, `.search`, `.search-empty`, `.no-selection`, `.context-menu`, `.high-contrast`, `.delete-alert-high-contrast` · No card round a list in a split pane; borderless title and body in the editor; status bar at small size in the secondary colour; one call to action in the empty states and none in Trash; no sidebar selection during a search; "New Folder" as a button with its icon.
- <a id="r5-m6"></a>**R5-M6** · WS-10 design kit; WS-7 visual/test for native controls · the nine high-contrast scenes (`gallery.lists-high-contrast`, `gallery.feedback-high-contrast`, `showcase-notes.high-contrast` and `showcase-notes.delete-alert-high-contrast` fail) · High-contrast borders for every surface role and the divider; a stronger empty-state icon; decide how native controls take part in the simulated setting.
- <a id="r5-m7"></a>**R5-M7** · WS-10 design kit · `gallery.feedback-toast`, `showcase-notes.delete-toast` · The toast's action in the accent colour, the same in a key and a non-key window.
- <a id="r5-m8"></a>**R5-M8** · WS-7 visual/test; WS-10 for the examples · `gallery.search`, `showcase-notes.search`, `showcase-notes.search-empty`, `showcase-settings.search` · Capture the macOS window with its title bar and toolbar; keep a selection in a filtered sidebar.
- <a id="r5-m9"></a>**R5-M9** · WS-10 (Form, Field, Banner, Dialog); WS-5 AppKit for the stepper and any border hook · `gallery.forms-error`, `showcase-settings.advanced-errors`, `.notifications-disabled`, `.accounts-banner-dismissed`, `gallery.dialogs-dialog` · An error state on the control; disabled rows dim their labels and steppers; a dismissed banner takes its gap with it; a minimum dialog width with trailing buttons.
- <a id="r5-m10"></a>**R5-M10** · WS-10 (gallery example content) · every gallery scene (`gallery.feedback-toast` and `gallery.feedback-high-contrast` fail) · Sections stacked at `Space::Group` (or pages built from `Section`); one label column across the controls matrix; frame the nested split; label the third progress bar and attach "60%" to its bar; build the metrics sample from a `Form`; one heading level for a kit's name.
- <a id="r5-m11"></a>**R5-M11** · WS-4 core layout · `gallery.navigation`, `gallery.navigation-inspector` · The 2 pt label inset that puts a plain label 2 pt right of its neighbours (already in the backlog under "Core layout (from WS-7D 3c)"; linked, not new).
- <a id="r5-m12"></a>**R5-M12** · WS-10 (Settings component and example content); WS-5 AppKit for symbol rendering · the Settings scenes, `showcase-notes.settings` · Size a macOS Settings window to its content; one rendering mode for sidebar symbols; the accounts list as the group itself with a readable warning icon; two-digit minutes and a distinct first accent swatch.
