# Wave 5 design review: Linux (GNOME, libadwaita)

- **Reviewer:** Fable (design lead), 2026-12-17
- **Commit:** `c5c169ed` · **Captures:** the goldens in `tests/visual/baselines/ubuntu-26.04/` at that commit (blessed from CI run [49861631334](https://github.com/lab255/aluminium/actions/runs/49861631334)); all 102 PNGs opened, light and dark, with the `.layout.txt` beside a golden used for every measurement quoted below
- **Contact sheets:** [docs/design/screens/wave5/contact-sheets/](../screens/wave5/contact-sheets/README.md)
- **Reference apps:** GNOME Settings, Text Editor, Files. I could not open them. Criterion 10 is scored against what I know of them and of the libadwaita 1.5+ HIG (boxed lists with separators, 50 pt rows, header bars, `AdwStatusPage`, `AdwToast`, `AdwBanner`, `AdwAlertDialog` button order). Where I am unsure the finding says so.
- **Rubric:** [README.md](README.md#the-rubric) (`DESIGN_SYSTEM.md` §9.3). Passes at 16 of 20 with no zero.

## Summary

- Scenes: 51 · passing: 33 · failing: 18 (each with an open task below)
- Blocking findings: 20 lower a score in a failing scene (F1, F2, F3, F6, F8 to F13, F16 to F21, F23 to F25, F27). The ones that decide the result: F9 and F20 (composed dialogs), F16 to F18 (Notes main window), F21 and F24 (Settings Accounts), F25 (high contrast), and the three systemic ones that take a point from most gallery scenes: F1 (section gaps), F2 (no focus ring in captures) and F27 (sidebar section header).
- No criterion is at zero in any scene. No scene is unreadable in light, dark or high contrast.
- The failures are in four places: the composed dialogs (the gallery's New Project dialog and the Notes Preferences dialog), the Notes main window (editor and list alignment, badges), the Settings Accounts pane (clipped number field, nested list box), and the gallery's Navigation and Feedback pages, where four systemic one-point findings (F1, F2, F3, F27) meet one page-specific one. High contrast costs every scene of the subset a point and pushes five more under the line.
- The native pieces are right: `AdwAlertDialog` (button order, vertical layout for three responses, the suppression check box), the sidebar rows, switches, check boxes, radios, drop-downs and the grouped forms with their separators. Captures now render Adwaita Sans, not DejaVu.

## How the scores were made

- A 2 means no finding against that criterion in that scene. Any finding caps it at 1. Nothing was rounded up.
- Every scene is scored on everything visible in it, the dimmed window behind an alert or dialog included.
- One defect lowers one criterion per scene. A finding lists several criteria only when it names several separate visible defects, and then says which defect goes with which criterion.
- `*` marks a score carried over from the scenes that can show the criterion: criterion 6 from `gallery.controls`, `gallery.controls-focus-buttons`, `gallery.controls-focus-text` and `gallery.lists` (1: a focused button shows no ring, F2); criterion 8 from the same app's `compact` scene, and `gallery.navigation-inspector` for the gallery (2 in all three apps); criterion 9 from `gallery.forms-error`, `gallery.feedback`, `gallery.feedback-toast`; `showcase-notes.empty-folder`, `.search-empty`, `.no-selection`; `showcase-settings.advanced-errors`, `.accounts` (2 in all three apps).
- Criterion 5: the captures hold the client area only. No header bar, window buttons, primary menu or toolbar search field is in any of the 102 images. Chrome is scored on what is there (sidebar, split, alert and dialog surfaces, banners); the rest is an owner check (last section).
- `showcase-settings` and `showcase-settings.general`, and `gallery`, `gallery.controls` and `gallery.controls-focus-buttons`, are byte-identical captures (`cmp`), so they share scores.

## Scores

Criteria: 1 spacing · 2 alignment · 3 hierarchy · 4 grouping · 5 chrome · 6 states · 7 dark and contrast · 8 resizing · 9 empty/loading/error · 10 idiom.

| Scene | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | Total | Pass | Task |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| `gallery` | 1 | 1 | 2 | 2 | 2 | 1 | 2 | 2* | 2* | 1 | 16 | pass | [R5-L8](#r5-l8) [R5-L9](#r5-l9) [R5-L16](#r5-l16) |
| `gallery.controls` | 1 | 1 | 2 | 2 | 2 | 1 | 2 | 2* | 2* | 1 | 16 | pass | [R5-L8](#r5-l8) [R5-L9](#r5-l9) [R5-L16](#r5-l16) |
| `gallery.controls-focus-buttons` | 1 | 1 | 2 | 2 | 2 | 1 | 2 | 2* | 2* | 1 | 16 | pass | [R5-L8](#r5-l8) [R5-L16](#r5-l16) |
| `gallery.controls-focus-text` | 1 | 1 | 2 | 2 | 2 | 2 | 2 | 2* | 2* | 1 | 17 | pass | [R5-L9](#r5-l9) [R5-L16](#r5-l16) |
| `gallery.text` | 1 | 1 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 16 | pass | [R5-L9](#r5-l9) [R5-L16](#r5-l16) |
| `gallery.forms` | 1 | 1 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 16 | pass | [R5-L9](#r5-l9) [R5-L16](#r5-l16) |
| `gallery.forms-error` | 1 | 1 | 2 | 2 | 2 | 1 | 2 | 2* | 2 | 1 | 16 | pass | [R5-L12](#r5-l12) [R5-L16](#r5-l16) |
| `gallery.lists` | 1 | 1 | 2 | 2 | 2 | 2 | 1 | 2* | 2 | 1 | 16 | pass | [R5-L9](#r5-l9) [R5-L7](#r5-l7) [R5-L16](#r5-l16) |
| `gallery.dialogs-dialog` | 1 | 1 | 2 | 2 | 1 | 1* | 2 | 1 | 2* | 1 | 14 | **FAIL** | [R5-L1](#r5-l1) [R5-L2](#r5-l2) [R5-L16](#r5-l16) |
| `gallery.navigation` | 1 | 1 | 2 | 2 | 2 | 1 | 1 | 2* | 2* | 1 | 15 | **FAIL** | [R5-L12](#r5-l12) [R5-L7](#r5-l7) [R5-L16](#r5-l16) |
| `gallery.navigation-inspector` | 1 | 1 | 2 | 2 | 2 | 1 | 1 | 2 | 2* | 1 | 15 | **FAIL** | [R5-L12](#r5-l12) [R5-L7](#r5-l7) [R5-L16](#r5-l16) |
| `gallery.feedback` | 1 | 1 | 2 | 1 | 2 | 1* | 2 | 2* | 2 | 1 | 15 | **FAIL** | [R5-L9](#r5-l9) [R5-L10](#r5-l10) [R5-L16](#r5-l16) |
| `gallery.feedback-toast` | 1 | 1 | 2 | 1 | 2 | 1* | 2 | 2* | 2 | 1 | 15 | **FAIL** | [R5-L9](#r5-l9) [R5-L10](#r5-l10) [R5-L16](#r5-l16) |
| `gallery.layout` | 1 | 1 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 16 | pass | [R5-L9](#r5-l9) [R5-L16](#r5-l16) |
| `gallery.layout-metrics` | 1 | 1 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 16 | pass | [R5-L9](#r5-l9) [R5-L16](#r5-l16) |
| `gallery.kit` | 2 | 1 | 1 | 2 | 2 | 1 | 2 | 2* | 2* | 1 | 16 | pass | [R5-L9](#r5-l9) [R5-L16](#r5-l16) |
| `gallery.compact` | 2 | 2 | 2 | 2 | 2 | 2 | 2 | 2 | 2 | 1 | 19 | pass |  |
| `gallery.dialogs-alert` | 1 | 1 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 16 | pass | [R5-L16](#r5-l16) |
| `gallery.dialogs-alert-destructive` | 1 | 1 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 16 | pass | [R5-L16](#r5-l16) |
| `gallery.search` | 1 | 1 | 2 | 2 | 2 | 1 | 2 | 2* | 2* | 1 | 16 | pass | [R5-L13](#r5-l13) [R5-L16](#r5-l16) |
| `gallery.controls-high-contrast` | 1 | 1 | 2 | 2 | 2 | 1 | 1 | 2* | 2* | 1 | 15 | **FAIL** | [R5-L3](#r5-l3) [R5-L16](#r5-l16) |
| `gallery.forms-error-high-contrast` | 1 | 1 | 2 | 2 | 2 | 1 | 1 | 2* | 2 | 1 | 15 | **FAIL** | [R5-L3](#r5-l3) [R5-L16](#r5-l16) |
| `gallery.lists-high-contrast` | 1 | 1 | 2 | 2 | 2 | 2 | 1 | 2* | 2 | 1 | 16 | pass | [R5-L3](#r5-l3) [R5-L16](#r5-l16) |
| `gallery.dialogs-dialog-high-contrast` | 1 | 1 | 2 | 2 | 1 | 1* | 1 | 1 | 2* | 1 | 13 | **FAIL** | [R5-L1](#r5-l1) [R5-L2](#r5-l2) [R5-L3](#r5-l3) [R5-L16](#r5-l16) |
| `gallery.feedback-high-contrast` | 1 | 1 | 2 | 1 | 2 | 1* | 1 | 2* | 2 | 1 | 14 | **FAIL** | [R5-L3](#r5-l3) [R5-L9](#r5-l9) [R5-L10](#r5-l10) [R5-L16](#r5-l16) |
| `showcase-notes` | 1 | 1 | 1 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 15 | **FAIL** | [R5-L4](#r5-l4) [R5-L5](#r5-l5) [R5-L16](#r5-l16) |
| `showcase-notes.compact` | 2 | 1 | 2 | 2 | 2 | 1* | 2 | 2 | 2* | 2 | 18 | pass | [R5-L4](#r5-l4) |
| `showcase-notes.delete-alert` | 1 | 1 | 1 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 15 | **FAIL** | [R5-L4](#r5-l4) [R5-L5](#r5-l5) [R5-L16](#r5-l16) |
| `showcase-notes.empty-folder` | 2 | 1 | 1 | 2 | 2 | 1* | 2 | 2* | 2 | 2 | 17 | pass | [R5-L4](#r5-l4) [R5-L5](#r5-l5) [R5-L16](#r5-l16) |
| `showcase-notes.sidebar-collapsed` | 1 | 1 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 16 | pass | [R5-L4](#r5-l4) |
| `showcase-notes.delete-toast` | 1 | 1 | 1 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 15 | **FAIL** | [R5-L4](#r5-l4) [R5-L5](#r5-l5) [R5-L10](#r5-l10) [R5-L16](#r5-l16) |
| `showcase-notes.search` | 2 | 1 | 1 | 2 | 2 | 1* | 2 | 2* | 2* | 2 | 17 | pass | [R5-L5](#r5-l5) [R5-L13](#r5-l13) [R5-L16](#r5-l16) |
| `showcase-notes.search-empty` | 2 | 1 | 1 | 2 | 2 | 1* | 2 | 2* | 2 | 2 | 17 | pass | [R5-L5](#r5-l5) [R5-L13](#r5-l13) [R5-L16](#r5-l16) |
| `showcase-notes.no-selection` | 2 | 1 | 1 | 2 | 2 | 1* | 2 | 2* | 2 | 2 | 17 | pass | [R5-L5](#r5-l5) [R5-L16](#r5-l16) |
| `showcase-notes.context-menu` | 1 | 1 | 1 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 15 | **FAIL** | [R5-L4](#r5-l4) [R5-L5](#r5-l5) [R5-L14](#r5-l14) [R5-L16](#r5-l16) |
| `showcase-notes.settings` | 1 | 1 | 1 | 2 | 1 | 1 | 2 | 2* | 2* | 1 | 14 | **FAIL** | [R5-L2](#r5-l2) [R5-L4](#r5-l4) [R5-L5](#r5-l5) [R5-L16](#r5-l16) |
| `showcase-notes.high-contrast` | 1 | 1 | 1 | 2 | 2 | 1* | 1 | 2* | 2* | 1 | 14 | **FAIL** | [R5-L3](#r5-l3) [R5-L4](#r5-l4) [R5-L5](#r5-l5) [R5-L16](#r5-l16) |
| `showcase-notes.delete-alert-high-contrast` | 1 | 1 | 1 | 2 | 2 | 1* | 1 | 2* | 2* | 1 | 14 | **FAIL** | [R5-L3](#r5-l3) [R5-L4](#r5-l4) [R5-L5](#r5-l5) [R5-L16](#r5-l16) |
| `showcase-settings` | 2 | 2 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 18 | pass |  |
| `showcase-settings.general` | 2 | 2 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 18 | pass |  |
| `showcase-settings.appearance` | 2 | 2 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 18 | pass |  |
| `showcase-settings.accounts` | 1 | 2 | 2 | 1 | 2 | 1* | 1 | 2* | 2 | 1 | 15 | **FAIL** | [R5-L6](#r5-l6) [R5-L7](#r5-l7) |
| `showcase-settings.accounts-banner-dismissed` | 1 | 2 | 2 | 1 | 2 | 1* | 1 | 2* | 2* | 1 | 15 | **FAIL** | [R5-L6](#r5-l6) [R5-L7](#r5-l7) |
| `showcase-settings.notifications` | 1 | 2 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 17 | pass | [R5-L6](#r5-l6) |
| `showcase-settings.notifications-disabled` | 1 | 2 | 2 | 2 | 2 | 1 | 2 | 2* | 2* | 1 | 17 | pass | [R5-L6](#r5-l6) [R5-L12](#r5-l12) |
| `showcase-settings.advanced-errors` | 2 | 2 | 2 | 2 | 2 | 1 | 2 | 2* | 2 | 1 | 18 | pass | [R5-L12](#r5-l12) |
| `showcase-settings.advanced-reset-alert` | 2 | 2 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 18 | pass |  |
| `showcase-settings.search` | 2 | 2 | 2 | 2 | 2 | 1* | 2 | 2* | 2* | 1 | 18 | pass | [R5-L13](#r5-l13) |
| `showcase-settings.compact` | 2 | 2 | 2 | 2 | 2 | 1* | 2 | 2 | 2* | 1 | 18 | pass |  |
| `showcase-settings.general-high-contrast` | 2 | 2 | 2 | 2 | 2 | 1* | 1 | 2* | 2* | 1 | 17 | pass | [R5-L3](#r5-l3) |
| `showcase-settings.advanced-errors-high-contrast` | 2 | 2 | 2 | 2 | 2 | 1 | 1 | 2* | 2 | 1 | 17 | pass | [R5-L3](#r5-l3) [R5-L12](#r5-l12) |

## Findings

One per line: location (scene, region) · criterion · concrete fix · owner. Coordinates are window points; `#n` is a widget id in the scene's `.light.layout.txt`. "Gallery pages" means every gallery scene that shows the page named.

| # | Scene | Location | Criterion | Fix | Owner | Task |
|---|---|---|---|---|---|---|
| F1 | gallery: `controls` and its focus, search and high-contrast scenes, `text`, `forms`, `forms-error`, `lists`, `dialogs-*`, `navigation*`, `feedback*`, `layout*` | A group card ends 6 to 8 pt above the next section header (`controls`: card #38 ends at y 279, "Toggles" #64 starts at 285), while the header sits 12 pt above its own card. The GNOME `Group` metric is 24. A header reads as belonging to the card above it. `gallery.kit` and the Settings showcase have the 24. | 1 | Stack the gallery's sections at `Space::Group`, not `Space::Control`; better, build each page from `Section` so the page cannot get it wrong. | WS-10 (gallery example content) | [R5-L9](#r5-l9) |
| F2 | `gallery.controls-focus-buttons` (carried to every scene as criterion 6) | The focused Bordered button (#46, `focused` in the layout dump) draws no focus ring: the capture is byte-identical to `gallery.controls`. The focused text field in `controls-focus-text` does draw one. GTK shows a button's ring only when focus is visible (keyboard), and the driver's focus does not set that. | 6 | The GTK test driver's `focus` sets `gtk_window_set_focus_visible(true)` (as a Tab press would), so the focused scenes show the ring. Check on a real session that Tab shows the ring on every control kind. | WS-5 (GTK) with WS-7 | [R5-L8](#r5-l8) |
| F3 | every light scene with a group card (gallery pages, Settings panes) | A card's shadow shows only as a short tick at its two bottom corners (`gallery.controls.light`, x 940–948, y 270–279); the bottom edge between them and the other three sides have none. Dark cards have no shadow at all, which is right. | 10 | Give the card surface room for its shadow (the fix the popover got in #93), or drop the shadow and use libadwaita's `.card` border. | WS-5 (GTK) | [R5-L11](#r5-l11) |
| F4 | `gallery.controls*`, `gallery`, `gallery.search`, `gallery.kit` | The Small column: buttons and the drop-down are 18 pt high (#48 `65x18`) and so fully round, beside 34 pt controls. libadwaita has no such size, and the wave's own hit-target ruling holds GNOME buttons to 34. | 10 | On the GNOME preset map `ControlSize::Small` to libadwaita's smallest real size (24 pt, the preset's own "24 small"), keeping the 6 pt radius. | WS-10 (design kit, GNOME preset) | [R5-L15](#r5-l15) |
| F5 | `gallery.lists`, `gallery.lists-high-contrast` | The two rows of the two-column grid do not share column edges: "Single selection" #204 is 285 wide and "Multiple selection" #220 starts at x 363; "Rows with detail" #234 is 292 wide and "Empty" #251 starts at x 370. The right-hand lists' leading edges are 7 pt apart (606 and 613 on screen). | 2 | One `Grid` with two equal columns for the four lists, not two independent rows. | WS-10 (gallery example content) | [R5-L9](#r5-l9) |
| F6 | `gallery.lists*`, `gallery.navigation*` (Context menu card), `showcase-settings.accounts*`, dark only | A `List` paints a near-black box (about #1e1e1e) that is darker than the page, while group cards are lighter than the page. In `gallery.navigation.dark` the row "Secondary-click Report.pdf…" is a square black slab inside a rounded card (x 267–934, y 515–555); in `accounts.dark` the list is a black box inside its card. In light both are white, so the difference is dark-only. | 7 | A list inside a card takes the card's background (transparent rows); a list on the page takes the card colour, as libadwaita's boxed lists do in dark. | WS-10 (list style, GNOME preset) | [R5-L7](#r5-l7) |
| F7 | `gallery.lists*`, `gallery.compact`, `showcase-settings.accounts*` | List rows have no separators. The grouped forms on the same pages have them, and libadwaita's boxed lists always do. | 10 | Draw the row separator on the GNOME preset's list, inset like the form's. | WS-10 (list style, GNOME preset) | [R5-L7](#r5-l7) |
| F8 | `gallery.forms-error*`, `showcase-settings.advanced-errors*` | The field in error looks like any other field: no outline, no tint. Only the red message under the label says so, and it sits at the leading edge, 290 pt from the field it is about. | 6 | Put GTK's `.error` class on the entry (red outline), and keep the message. | WS-5 (GTK) | [R5-L12](#r5-l12) |
| F9 | `gallery.dialogs-dialog`, `gallery.dialogs-dialog-high-contrast` | The New Project dialog shrinks to its two buttons: 187 pt wide, content 139 (#221). The name field #226 is 54 pt wide and its placeholder is cut to "Unti…". That is one defect, scored under 8 (the dialog's own size breaks its content). Separately, the title is a small left-aligned label with no header bar and no close button, so it does not read as an `AdwDialog`: scored under 5. (Criteria 1 and 10 are at 1 in these scenes from F1 and F3 on the page behind, not from this.) | 8, 5 | A dialog has a minimum content width (360 pt on GNOME, `AdwDialog`'s own) and a text field a minimum of its placeholder or 120 pt. Present it through `AdwDialog` with its header bar and centred title. | WS-10 (dialog minimum width), WS-5 (GTK, `AdwDialog`) | [R5-L1](#r5-l1), [R5-L2](#r5-l2) |
| F10 | `gallery.navigation`, `gallery.navigation-inspector`, `showcase-notes.settings` | The selected tab is a white pill on a #fafafa page (about 1.04:1) and on the white Preferences dialog it cannot be seen at all: General and Editor look the same in light. In dark the pill is clear. One defect, scored under 6. | 6 | The selected tab takes the view-switcher look: the neutral selected fill (the sidebar row's grey) in both appearances. | WS-10 (tabs style, GNOME preset) | [R5-L12](#r5-l12) |
| F11 | `gallery.feedback*` | Progress card: "60%" #220 sits at the card's trailing edge, 360 pt from the end of its 180 pt bar; under "Syncing…" there are two bars (#223 value 0, #224 value 0.25) and the second has no label. | 4 | Put the value beside its bar (or make the bar fill the row), and label or remove the third bar. | WS-10 (gallery example content) | [R5-L9](#r5-l9) |
| F12 | `gallery.feedback*`, `showcase-settings.accounts` | Banners are rounded, bordered boxes tinted by severity, inset in the page. `AdwBanner` is a full-width strip under the header bar with one neutral style and one button. | 10 | Present a window-level `Banner` through `AdwBanner`; keep the composed box only for banners placed inside page content, and say which is which in the component docs. | WS-5 (GTK), WS-10 | [R5-L10](#r5-l10) |
| F13 | `gallery.feedback-toast`, `showcase-notes.delete-toast` | The toast is a light, bordered card (x 393–567, y 571–619) with a text-only Undo. `AdwToast` is a dark rounded pill in both appearances, with a button and a close button. | 10 | Present `Toast` through `AdwToastOverlay`/`AdwToast` (the §5.2 mapping). | WS-5 (GTK) | [R5-L10](#r5-l10) |
| F14 | `gallery.layout`, `gallery.layout-metrics` | Metrics overlay card: the Name field #209 starts at x 71 and the Email field #212 at x 68, because each label is its own width; "Show metrics", "Name" and the check box start at three different edges (12, 26, 40). | 2 | Build the demo from a `Form` in the column style so the fields share a leading edge. | WS-10 (gallery example content) | [R5-L9](#r5-l9) |
| F15 | `gallery.kit` | "Platform" and "Buttons" are two headings of the same style on consecutive lines (y 67 and 95) with nothing between them. | 3 | Make "Platform" the kit picker's label or a title one step up, or drop it. | WS-10 (gallery example content) | [R5-L9](#r5-l9) |
| F16 | `showcase-notes` and every Notes scene that shows the list or the editor | The list header ("Work", "5 notes", #35/#36 at x 12 in the pane) and the row text (#40 at x 6 in a row inset 4) are 4 pt apart on screen (255 and 251). In the editor the title's text starts at 503 and the body's at 495. In `empty-folder` and `search-empty` the two empty states sit 23 to 30 pt apart vertically. | 2 | One leading inset for the list header and its rows; one for the title field's text and the body's; centre both empty states on the same line. | WS-10 (Notes example content; list header inset) | [R5-L4](#r5-l4) |
| F17 | `showcase-notes`, `.delete-alert*`, `.sidebar-collapsed`, `.delete-toast`, `.context-menu`, `.settings`, `.high-contrast` | The note body is a `TextArea` (#60) drawn as a square 1 pt box with its text touching the border (text at x 495, border at 494), under a rounded grey title field. Margins around it are 12, 12 and 24. GNOME Text Editor's page has no frame and a generous inset. | 1, 10 | `TextArea` on GNOME: no frame by default inside an editor pane (or the entry's rounded fill), with a 12 pt text inset; equal pane margins. | WS-5 (GTK, text view chrome), WS-10 (Notes layout) | [R5-L4](#r5-l4) |
| F18 | every Notes scene with the sidebar | Each folder's count is a filled accent pill, five in a column, and Trash shows a filled "0". They outweigh the selection (a grey row). GNOME sidebars show counts as dim numerals, and not at zero. | 3 | On the GNOME preset the sidebar badge is dim text (or a neutral pill); hide a zero count unless the app asks for it. | WS-10 (sidebar badge style) | [R5-L5](#r5-l5) |
| F19 | `showcase-notes.context-menu` | The last item reads "Delete   Delete": the label, then the Delete key as its accelerator in grey. | 3 | Leave accelerators out of context menus on GTK (GNOME apps do), or do not attach the key to the context-menu item. | WS-5 (GTK) | [R5-L14](#r5-l14) |
| F20 | `showcase-notes.settings` | Preferences is a composed panel 287 pt wide: a square 1 pt orange focus rectangle is drawn around the rounded dialog (x 357–644, y 157–483); scored under 10. There is no header bar and a Close button instead: 5. "Sort notes by" sits 6 pt from its drop-down (#84 ends at 122, #85 starts at 128): 1. The invisible selected tab is F10 and is not counted again here. | 10, 5, 1 | Present Settings through `AdwPreferencesDialog` (the §5.2 mapping): header bar, no Close button, its own width. Until then: no focus ring on the dialog container, and the dialog minimum width of F9. | WS-5 (GTK) | [R5-L2](#r5-l2) |
| F21 | `showcase-settings.accounts*`, `.notifications`, `.notifications-disabled` | Number fields are 72 pt wide (#106, #108, #114, #116; #115 in Accounts) where the control needs 143 (`gallery.controls` #143): the + button is cut off, only "−" shows. The preset's own chrome width for it is 106. | 1 | A control in a grouped row's trailing slot never shrinks below its `ControlMetrics` minimum; the label gives way first. | WS-4 (core layout) | [R5-L6](#r5-l6) |
| F22 | `showcase-settings.notifications-disabled` | With notifications off, the dependent rows' switches and fields are dimmed but their labels ("Mentions", "Replies", "From", "To") stay at full strength. | 6 | A disabled row dims its title too (libadwaita's insensitive row). | WS-10 (form row), WS-5 (GTK) | [R5-L12](#r5-l12) |
| F23 | `showcase-settings.accounts-banner-dismissed` | After Dismiss the banner's slot still takes its gap: the first header "Accounts" #74 is at y 48, against y 24 for the first header of every other pane. | 1 | A dismissed banner leaves the layout (no child, no gap). | WS-10 (banner component) | [R5-L7](#r5-l7) |
| F24 | `showcase-settings.accounts*` | The accounts list is a bordered box (x 268–793) inside the group card (x 253–808): two containers for one group. In dark the inner box is black (F6). | 4 | The list is the card: rows edge to edge in the group, no inner border. | WS-10 (Settings example content; list in a group) | [R5-L7](#r5-l7) |
| F25 | all nine high-contrast scenes | High contrast changes only what Aluminium draws: secondary text goes to full strength and lists and the dialog gain a 1 pt border. The native controls do not change (unchecked check boxes, radios and the off switch keep a pale edge on white), group cards and banners gain no border, and the native alert is identical to the normal one. | 7 | When the environment asks for more contrast, turn on libadwaita's high-contrast style (`AdwStyleManager` follows the system; the test's simulated setting must reach it), and give cards and banners the border lists already get. | WS-5 (GTK) with WS-7 | [R5-L3](#r5-l3) |
| F26 | `gallery.search`, `showcase-notes.search`, `.search-empty`, `showcase-settings.search` | Not scored: the search field these scenes type into is in the header bar, which the capture leaves out. Only the filtered sidebar or list shows. | 5 (not scored) | Capture the whole toplevel, header bar included, on GTK. | WS-7 | [R5-L13](#r5-l13) |
| F27 | every gallery scene but `compact`; every Notes scene but `compact` and `sidebar-collapsed` (the header is hidden there; Settings has none) | The sidebar section header lines up with nothing below it: "Components" #4 and "System" #27 are at `[4,…]` with their text at x 6, the row icons are at x 12 (4 + 2 + 6) and the row titles at x 34. Notes' "Library" #5 is the same (`[4,4]`, icons at 12, titles at 34), and so is the "Library" header #217 of the gallery's Navigation demo. | 2 | Inset the sidebar section header to the rows' icon edge (x 12). | WS-10 (Sidebar component) | [R5-L16](#r5-l16) |
| F28 | `gallery`, `gallery.controls*`, `gallery.search`, `gallery.kit` | The four groups of the controls matrix do not share columns: the "Rest" header is at x 89 in Buttons (#40), 101 in Toggles (#67), 89 in Selection and range (#99) and 92 in Text entry (#155), because each group sizes its label column to its own longest label. The other three columns shift with it. In these scenes criterion 2 is already at 1 from F27. | 2 | One label-column width for the whole matrix (the widest label on the page), so Rest, Focused, Disabled and Small line up down the page. | WS-10 (gallery example content) | [R5-L9](#r5-l9) |

## Older backlog items, checked against these captures

- **GTK captures render DejaVu** (#54): fixed. Every capture is in Adwaita Sans.
- **GNOME centred readable pages / `content_max_width` 600** (#54): fixed. Text, Forms, Lists, Dialogs, Feedback and Layout are 600 pt wide and centred (x 301–901). Controls, Design kit and Navigation are full width by design.
- **Sidebar row height** (#74): fixed. Rows are 36 pt (`Surface 228x36`).
- **Nested `NavigationSplit` overflow** (#74): fixed. `gallery.navigation` and `-inspector` hold their panes.
- **Card shadow clipped** (follow-up of #93): still open, F3.
- **Tabs built from role-less surfaces** (#74): still open in effect, F10.
- **Popover as a CSS overlay** (#58, ruled on in 5b-4): cannot be judged; no scene opens the popover.
- **A menu bar inside a GTK window widens it**: not seen. Every capture is the size its scene asked for; the header bar and any menu bar are outside the capture.
- **Disabled prominent buttons in dark** (#54): fine now (`gallery.controls.dark`).

## Not scored from captures

What these captures cannot show. Each is an owner check on a real GNOME session.

- **The header bar**: title, window buttons, the primary menu, toolbar items, the toolbar search field, the sidebar toggle at compact width. None is in any capture (F26). This is most of criterion 5.
- **Wayland**, fractional scaling and 2x: the captures are X11 under Xvfb at 1x.
- **The accent**: there is no portal. The orange is Ubuntu's default and is not a finding.
- **Fonts and text size in a real session.** In the captures the native menu, the native alert's text and the note body look about 15 px, and Aluminium's labels and buttons about 13 px (16 pt line boxes). I could not tell whether that is the capture environment's font setting or a real mismatch with the GNOME default (11 pt, 14.67 px). Check an Aluminium window beside GNOME Settings: the body text should be the same size.
- **Hover and pressed** states, and anything animated: the toast's entrance, the switch, the indeterminate progress bar (drawn as a fixed block).
- **Keyboard focus**: that Tab shows a ring on every control (F2 is about the capture; the real behaviour needs a keyboard).
- **Popover and menu shape**: without a compositor the context menu has square outer corners and no shadow.
- **File dialogs** (the portal), and KDE as a guest desktop (D3).

## Wave-6 tasks

One backlog line per task. Every failing scene links to at least one.

- <a id="r5-l1"></a>**R5-L1 · WS-10 (design kit and components).** A `Dialog` has a minimum content width (360 pt on GNOME) and a `TextInput` a minimum width, so the gallery's New Project dialog no longer cuts its placeholder to "Unti…" (F9). Scenes: `gallery.dialogs-dialog`, `gallery.dialogs-dialog-high-contrast`.
- <a id="r5-l2"></a>**R5-L2 · WS-5 (GTK).** Present `Dialog` through `AdwDialog` and `Settings` through `AdwPreferencesDialog`, with their header bars; remove the square focus rectangle around the composed dialog (F9, F20). Scenes: `gallery.dialogs-dialog`, `gallery.dialogs-dialog-high-contrast`, `showcase-notes.settings`.
- <a id="r5-l3"></a>**R5-L3 · WS-5 (GTK), with WS-7 for the simulated setting.** High contrast reaches the native controls, cards, banners and the alert (F25). Scenes: all nine high-contrast scenes; failing: `gallery.controls-high-contrast`, `gallery.forms-error-high-contrast`, `gallery.dialogs-dialog-high-contrast`, `gallery.feedback-high-contrast`, `showcase-notes.high-contrast`, `showcase-notes.delete-alert-high-contrast`.
- <a id="r5-l4"></a>**R5-L4 · WS-10 (Notes example content and the list header), with WS-5 (GTK) for the text view's chrome.** Notes: one leading inset for the list header and rows, and for the editor's title and body; an unframed, inset note body; equal editor margins; empty states on one line (F16, F17). Scenes: `showcase-notes`, `.delete-alert`, `.delete-alert-high-contrast`, `.delete-toast`, `.context-menu`, `.settings`, `.high-contrast`, `.sidebar-collapsed`, `.compact`, `.empty-folder`.
- <a id="r5-l5"></a>**R5-L5 · WS-10 (design kit, GNOME preset).** Sidebar badges are dim on GNOME and hidden at zero (F18). Scenes: every Notes scene with the sidebar.
- <a id="r5-l6"></a>**R5-L6 · WS-4 (core layout).** A control in a grouped row's trailing slot keeps its minimum width: the number field is 72 pt of the 143 it needs and loses its + button (F21). Scenes: `showcase-settings.accounts`, `.accounts-banner-dismissed`, `.notifications`, `.notifications-disabled`.
- <a id="r5-l7"></a>**R5-L7 · WS-10 (design kit and components; Settings example content).** Lists: card-coloured in dark, separators between rows, no second border inside a group; a dismissed banner leaves no gap (F6, F7, F23, F24). Scenes: `showcase-settings.accounts`, `.accounts-banner-dismissed`, `gallery.lists*`, `gallery.navigation*`.
- <a id="r5-l8"></a>**R5-L8 · WS-5 (GTK), with WS-7.** The driver's focus shows GTK's focus ring, so the focused-button scene differs from the resting one (F2). Scenes: `gallery.controls-focus-buttons`; lifts criterion 6 everywhere.
- <a id="r5-l9"></a>**R5-L9 · WS-10 (gallery example content).** Gallery pages: sections at `Space::Group`; the Lists page on one grid; the Layout demo on a `Form`; the Progress demo's value and third bar; the Design kit page's two headings; one label column for the whole controls matrix (F1, F5, F11, F14, F15, F28). Scenes: most gallery scenes; failing: `gallery.feedback`, `gallery.feedback-toast`, `gallery.feedback-high-contrast`.
- <a id="r5-l10"></a>**R5-L10 · WS-5 (GTK).** `Toast` through `AdwToast`, window-level `Banner` through `AdwBanner` (F12, F13). Scenes: `gallery.feedback*`, `gallery.feedback-toast`, `showcase-notes.delete-toast`, `showcase-settings.accounts`.
- <a id="r5-l11"></a>**R5-L11 · WS-5 (GTK).** The group card's shadow is clipped to two corner ticks (F3). Scenes: every light scene with a card.
- <a id="r5-l12"></a>**R5-L12 · WS-5 (GTK) and WS-10 (GNOME preset).** States that do not show: the error outline on a field, the selected tab in light, the labels of disabled rows (F8, F10, F22). Scenes: `gallery.forms-error*`, `showcase-settings.advanced-errors*`, `gallery.navigation*`, `showcase-notes.settings`, `showcase-settings.notifications-disabled`.
- <a id="r5-l13"></a>**R5-L13 · WS-7 (visual/test).** GTK captures include the header bar, so chrome and the toolbar search scenes can be scored (F26). Scenes: all; the four search scenes most.
- <a id="r5-l14"></a>**R5-L14 · WS-5 (GTK).** No accelerator text in context menus ("Delete   Delete", F19). Scene: `showcase-notes.context-menu`.
- <a id="r5-l15"></a>**R5-L15 · WS-10 (design kit, GNOME preset).** `ControlSize::Small` is 24 pt on GNOME, not 18 (F4). Scenes: `gallery.controls*`, `gallery.kit`.
- <a id="r5-l16"></a>**R5-L16 · WS-10 (design kit and components: Sidebar).** The sidebar section header is inset to the rows' icon edge (x 12, not 6) (F27). Scenes: every gallery and Notes scene that shows a section header; failing: `gallery.navigation`, `gallery.navigation-inspector`, `gallery.feedback`, `gallery.feedback-toast`, and the gallery high-contrast and dialog scenes.
