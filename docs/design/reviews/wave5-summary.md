# Wave 5 design review: summary

- **Reviewer:** Fable (design lead), 2026-12-17
- **Commit:** `c5c169ed` (the polish gate, #99). Scored from the native goldens at that commit, light and dark, all 306 images of the 51 scenes on three platforms.
- **Reports:** [macOS](wave5-macos.md) · [Linux](wave5-linux.md) · [Windows](wave5-windows.md)
- **Rubric and pass rule:** [README.md](README.md#the-rubric). A scene passes at 16 of 20 with no criterion at zero.

## Result

| Platform | Scenes | Pass | Fail | Criterion at zero | Tasks |
|---|---|---|---|---|---|
| macOS 26 | 51 | 35 | 16 | 6 scenes (chrome; a capture defect, [R5-M1](wave5-macos.md#r5-m1)) | R5-M1 to R5-M12 |
| Linux (GNOME) | 51 | 33 | 18 | none | R5-L1 to R5-L16 |
| Windows 11 | 51 | 12 | 39 | 1 scene (resizing, [R5-W13](wave5-windows.md#r5-w13)) | R5-W1 to R5-W17 |
| **All** | **153** | **80** | **73** | | |

**Gate verdict: the wave passes the gate as the rule is written, and only that way.** The rule is that every scene passes or has its task. Every one of the 73 failing rows links to at least one task in its report's "Wave-6 tasks" section, so the condition holds. It does not hold the stronger way: barely half the scenes reach 16, and Windows is at 12 of 51.

What that means for sign-off:

- **macOS and Linux are close.** Most failures are one point short, and a few shared fixes move many scenes (see "Fixes that move the most scenes").
- **Windows is not at the bar.** The drawn Fluent tier is where D2 put the largest quality risk, and the scores show it: 27 of the 39 failures are at 14 or 15, from the same few defects in every scene. The Windows goldens are report-only (D6), so nothing blocks on them, but I would not call the Windows look finished.
- **The Notes showcase is the weakest example on every platform:** 3 of 13 pass on macOS, 6 of 13 on Linux, 5 of 13 on Windows. The gallery passes 20, 16 and 1 of 25; Settings 12, 11 and 6 of 13.

## The five worst findings

1. **Windows: a split's content pane collapses to 24 pt and its text is cut** (`gallery.navigation-inspector`; "All Notes" reads "All"). The only zero that is a product defect. Owner: WS-4 core layout, [R5-W13](wave5-windows.md#r5-w13).
2. **Windows: drawn states are wrong or invisible.** A selected list row is 1.05:1 against its list with no accent indicator; a disabled switch that is on draws as an empty track and reads as off; the empty-state glyph does not draw. These cost a point in almost every Windows scene. Owner: WS-5 Win32 and WS-10 (Fluent preset), [R5-W5](wave5-windows.md#r5-w5), [R5-W6](wave5-windows.md#r5-w6), [R5-W7](wave5-windows.md#r5-w7).
3. **High contrast is partial everywhere and harmful on Windows.** On Windows it lowers contrast (prominent button label 3.2:1 in dark, selected pane row 3.1:1) and drops the red from error text, so an error looks like help text. On macOS and GNOME only what Aluminium draws changes; native controls, cards and alerts do not. Owner: WS-10 with WS-5 and WS-7, [R5-W10](wave5-windows.md#r5-w10), [R5-M6](wave5-macos.md#r5-m6), [R5-L3](wave5-linux.md#r5-l3).
4. **The Notes editor and list do not look native on any platform.** Windows shows a raw multi-line edit control with a black border and a classic scroll bar; GNOME a square 1 pt box with text touching the border; macOS a boxed title and body, a card round the list, and two-line rows with no padding. Owner: WS-10 (components and example content) with WS-5 per backend, [R5-W12](wave5-windows.md#r5-w12), [R5-L4](wave5-linux.md#r5-l4), [R5-M4](wave5-macos.md#r5-m4), [R5-M5](wave5-macos.md#r5-m5).
5. **GNOME: composed dialogs and trailing controls shrink below their content.** The New Project dialog is 187 pt wide and cuts its placeholder to "Unti…"; Preferences has a square focus rectangle round a rounded panel and no header bar; number fields in Settings rows are 72 pt of the 143 they need and lose their + button. Owner: WS-10, WS-5 GTK and WS-4, [R5-L1](wave5-linux.md#r5-l1), [R5-L2](wave5-linux.md#r5-l2), [R5-L6](wave5-linux.md#r5-l6).

## Fixes that move the most scenes

The same defect is visible on all three platforms in each of these, and is scored the same way in all three reports.

| Defect | Where | Owner | Tasks |
|---|---|---|---|
| Gallery sections are stacked at `Space::Control`, not `Space::Group`, so a header sits midway between two cards | most gallery pages | WS-10 (gallery example content) | [R5-M10](wave5-macos.md#r5-m10), [R5-L9](wave5-linux.md#r5-l9), [R5-W16](wave5-windows.md#r5-w16) |
| The sidebar section header lines up with neither the rows' icons nor their titles | every gallery and Notes scene with a sidebar | WS-10 (Sidebar) | [R5-M3](wave5-macos.md#r5-m3), [R5-L16](wave5-linux.md#r5-l16), [R5-W5](wave5-windows.md#r5-w5) |
| A field in error is unmarked; only red text under the label says so | the error scenes | WS-10 (Field) with WS-5 | [R5-M9](wave5-macos.md#r5-m9), [R5-L12](wave5-linux.md#r5-l12), [R5-W8](wave5-windows.md#r5-w8) |
| The controls matrix's columns shift between its groups | the controls scenes | WS-10 (gallery example content) | [R5-M10](wave5-macos.md#r5-m10), [R5-L9](wave5-linux.md#r5-l9), [R5-W16](wave5-windows.md#r5-w16) |

On Windows, [R5-W3](wave5-windows.md#r5-w3) (control heights to Fluent's 32, already routed from #99) and [R5-W14](wave5-windows.md#r5-w14) (no page title on a Settings pane) each cost a point on most Settings scenes.

## What this review could not judge

- **macOS alerts, sheets and context menus.** The capture draws their content without the frame, radius, shadow or dimming. Those six scenes score zero on chrome because the golden as committed cannot gate how an alert looks; the product may be fine. [R5-M1](wave5-macos.md#r5-m1) (WS-7) fixes the capture, and the scenes are re-scored after.
- **Title bars, toolbars and header bars on macOS and GNOME.** The captures hold the client area only, so the four toolbar-search scenes show a filtered sidebar and no search field. [R5-M8](wave5-macos.md#r5-m8), [R5-L13](wave5-linux.md#r5-l13).
- **GNOME focus rings on buttons.** The focused-button capture is identical to the resting one, which lowers criterion 6 across the Linux report. It may be the test driver not setting focus-visible rather than the product. [R5-L8](wave5-linux.md#r5-l8).
- **Hover and pressed states** appear in no scene.
- **The reference apps.** Idiom fidelity is scored from knowledge of them, not side by side.
- **Owner checks on real hardware** (each report's last section): materials and Mica, 2x and fractional scaling, ClearType and Segoe UI Variable on Windows 11, a real GNOME session with the portal accent.

## How the three reports were kept comparable

- A 2 means no finding against that criterion in that scene; any finding caps it at 1; a 0 only where the rubric's zero column applies.
- One defect lowers one criterion per scene. A finding lists several criteria only when it names several separate visible defects.
- A criterion a scene cannot show is carried from the same example's scenes that can, and marked `*`.
- One difference by design: the Windows zero for resizing in `gallery.navigation-inspector` is not carried to the other gallery scenes, because the shell holds and only the nested demo split breaks.
- After the first pass I compared the three tables and had each report re-scored where the same defect was scored on one platform and not on another (section spacing, sidebar header, error state). Totals, the pass rule and every task link were then checked by script.
