# Wave 5 design review: summary

- **Reviewer:** Fable (design lead).
- **Round 1, 2026-12-17:** commit `c5c169ed` (the polish gate, #99). Scored from the native goldens at that commit, light and dark, all 306 images of the 51 scenes on three platforms.
- **Round 2, 2026-12-19, Windows only:** commit `77a87af6`, after the two Windows fix PRs ([#102](https://github.com/lab255/aluminium/pull/102), [#103](https://github.com/lab255/aluminium/pull/103)). All 102 Windows images re-scored. macOS and GNOME were spot-checked, not re-scored ([below](#macos-and-gnome-spot-check-round-2)).
- **Reports:** [macOS](wave5-macos.md) · [Linux](wave5-linux.md) · [Windows](wave5-windows.md) (round 2, with round 1 kept inside it)
- **Rubric and pass rule:** [README.md](README.md#the-rubric). A scene passes at 16 of 20 with no criterion at zero.

## Result

| Platform | Scenes | Pass | Fail | Criterion at zero | Tasks |
|---|---|---|---|---|---|
| macOS 26 (round 1) | 51 | 35 | 16 | 6 scenes (chrome; a capture defect, [R5-M1](wave5-macos.md#r5-m1)) | R5-M1 to R5-M12 |
| Linux (GNOME) (round 1) | 51 | 33 | 18 | none | R5-L1 to R5-L16, and [R5-L17](#r5-l17) from the spot check |
| Windows 11 (**round 2**) | 51 | **51** | 0 | none | 10 open: R5-W4, R5-W10, R5-W16, R5-W17 (the last three partly fixed), R5-W18 to R5-W23 (new) |
| *Windows 11 (round 1)* | *51* | *12* | *39* | *1 scene (resizing, R5-W13)* | *R5-W1 to R5-W17* |
| **All (current)** | **153** | **119** | **34** | | |

**Gate verdict: the wave passes the gate, and Windows is no longer the reason to doubt it.** Every scene passes or has its task: all 51 Windows scenes pass, and the 34 failing macOS and GNOME rows keep their round-1 tasks. Round 1 passed the rule only on paper, with Windows at 12 of 51 and a criterion at zero; that objection is gone.

What that means for sign-off:

- **Windows is at the bar, without margin.** 26 of its 51 scenes pass at exactly 16, 17 at 17, and none is above 19 (mean 16.7; round 1: 14.5). The drawn Fluent tier now has the right anatomy everywhere I looked: selection, switches, fields, banners, dialogs, empty states, scroll bars. What holds the totals down is three small defects that each take a point in almost every scene (the first three findings below).
- **I recommend fixing [R5-W18](wave5-windows.md#r5-w18) before the tag if it is cheap.** It is a regression the fix PRs brought in (a pane divider of `#A0A0A0` in light and dark, in 48 scenes), it is the most visible thing left in dark mode, and it is one colour. The tag does not depend on it by the rule: the scenes pass with it.
- **With R5-W18, R5-W19 and R5-W20 fixed, 48 Windows scenes would score 18 or more.** They are the first three items for wave 6 on Windows, ahead of the drawn menus if those take long.
- **macOS and Linux stand as in round 1:** close, with most failures one point short. The example changes in #103 improved several of their scenes and lowered one on each (below).
- **The Notes showcase** was the weakest example on every platform in round 1 (3, 6 and 5 of 13). On Windows it is now 13 of 13; on macOS and GNOME it is unchanged.

## Windows: the five worst remaining findings (round 2)

1. **The pane divider is `#A0A0A0` in both appearances** (2.4:1 on the light page, 6.2:1 on the dark one, where it is the brightest line in the window). New since round 1; it came with the drawn split's divider. 48 scenes, criterion 5. Owner: WS-10 (Fluent preset) with WS-5 Win32, [R5-W18](wave5-windows.md#r5-w18).
2. **Placeholder text is unreadable in dark: `#575757`, 1.6:1 to 1.9:1**, the same colour as in light, and high contrast does not change it. The command bar's "Search" shows it in 46 scenes, criterion 7. It was there in round 1 and I missed it. Owner: WS-5 Win32 with WS-10, [R5-W19](wave5-windows.md#r5-w19).
3. **A disabled Prominent button has no shape in light** (`#FAFAFA` on `#FBFBFB`), so it is drawn like a disabled Plain button; dark has a visible fill. In view in six scenes and the carried states score of 19 more. Owner: WS-10 (Fluent preset), [R5-W20](wave5-windows.md#r5-w20).
4. **High contrast still lowers contrast on fields.** A text field at rest is 1.6:1 under high contrast where the normal scene has a 3.6:1 bottom stroke; the composed dialog's edge and the Notes editor do not change. The rest of R5-W10 is fixed. Four scenes, criterion 7. Owner: WS-10 with WS-5 Win32, [R5-W10](wave5-windows.md#r5-w10).
5. **Lists and composed dialogs are not yet the Fluent ones.** A selected list row is a square fill from edge to edge where the pane's rows are inset and rounded, and Accounts draws its list as a card inside a card; the composed dialog's title is 14 px bold and its shadow a wide stepped halo where the alert's title is 20 px and its shadow tight. Owner: WS-10 with WS-5 Win32, [R5-W22](wave5-windows.md#r5-w22), [R5-W16](wave5-windows.md#r5-w16), [R5-W17](wave5-windows.md#r5-w17).

Also open on Windows: the native light context menu in a dark app ([R5-W4](wave5-windows.md#r5-w4), the owner's for wave 6; `showcase-notes.context-menu` passes at 16 with two of its lost points owed to it), the heavy select chevron and the slider thumb without its accent dot ([R5-W21](wave5-windows.md#r5-w21)), the banner's off-centre title ([R5-W23](wave5-windows.md#r5-w23)), and the example-content leftovers of [R5-W16](wave5-windows.md#r5-w16).

## macOS and GNOME spot check (round 2)

Not a re-score. I opened the current goldens of the scenes #102 and #103 changed most and compared them with my round-1 rows: on macOS `gallery.controls`, `gallery.lists`, `gallery.navigation-inspector` (dark), `gallery.feedback`, `showcase-notes`, `showcase-notes.delete-toast`, `showcase-settings.accounts`, `showcase-settings.notifications-disabled`; on GNOME `gallery.controls`, `gallery.lists` (dark), `gallery.navigation-inspector`, `gallery.feedback`, `showcase-notes.delete-toast`, `showcase-settings.accounts`, `showcase-settings.notifications-disabled`. For `delete-toast`, `gallery.lists` and `gallery.navigation-inspector` I also opened the round-1 goldens beside them.

**One drop on each platform, the same scene, and no pass count changes:**

| Platform | Scene | Round 1 | Now | Why |
|---|---|---|---|---|
| macOS | `showcase-notes.delete-toast` | 15, FAIL (chrome 2) | 14, FAIL (chrome 1) | The scene now selects All Notes after the delete (R5-W15's fix), which gives the sidebar keyboard focus, so the 3 pt focus ring round the first sidebar section (x 3–218, y 22–142) is in the capture. A known defect, [R5-M2](wave5-macos.md#r5-m2), newly in view; this scene joins its list |
| GNOME | `showcase-notes.delete-toast` | 15, FAIL (chrome 2) | 14, FAIL (chrome 1) | The same step draws a square 1 pt orange focus rectangle round the sidebar's first section (x 5–235, y 30–176). New task [R5-L17](#r5-l17) |

- <a id="r5-l17"></a>**R5-L17 · WS-5 (GTK), WS-10 for the Sidebar component.** A focused sidebar list draws no focus rectangle round the list; focus shows on the selected row. The GNOME counterpart of R5-M2. Scene: `showcase-notes.delete-toast`.

Neither drop is a regression in the toolkit: the scene changed and shows a defect that was already there. Either fix the ring, or have the scene end with focus where round 1 had it.

**Nothing else got worse.** What I saw that is better than round 1, on both platforms (not re-scored, so the pass counts above do not include it):

- Gallery sections are stacked at the group gap (round-1 [R5-M10](wave5-macos.md#r5-m10), [R5-L9](wave5-linux.md#r5-l9): the spacing point of most gallery rows).
- The Lists page's two rows share their columns, and the Progress demo's third bar has a label.
- The nested split in `gallery.navigation*` has a divider between sidebar and content, and `navigation-inspector` is captured at 1024 on every platform with the content and inspector whole.
- `showcase-settings.notifications-disabled`: the disabled rows' labels dim ([R5-M9](wave5-macos.md#r5-m9), [R5-L12](wave5-linux.md#r5-l12) in part).
- `showcase-settings.accounts`: "Add Account…" sits inside the Accounts group.
- macOS Notes: the status bar is a hairline, not a box.

A full round 2 of macOS and GNOME would move several of their gallery rows up by a point. It is not needed for the gate.

## The five worst findings of round 1, and where they stand

1. **Windows: a split's content pane collapses to 24 pt and its text is cut.** **Fixed** in #103 ([R5-W13](wave5-windows.md#r5-w13)); there is no criterion at zero on Windows.
2. **Windows: drawn states are wrong or invisible** (selected row at 1.05:1 with no indicator, disabled-on switch reading as off, empty-state glyph not drawn). **Fixed** in #102 and #103 ([R5-W5](wave5-windows.md#r5-w5), [R5-W6](wave5-windows.md#r5-w6), [R5-W7](wave5-windows.md#r5-w7)).
3. **High contrast is partial everywhere and harmful on Windows.** Windows: **partly fixed**; the accent pairs and the error state are right, a field at rest is still lower than in the normal scene ([R5-W10](wave5-windows.md#r5-w10)). macOS and GNOME: open ([R5-M6](wave5-macos.md#r5-m6), [R5-L3](wave5-linux.md#r5-l3)).
4. **The Notes editor and list do not look native on any platform.** Windows: **fixed** but for a 5 px inset difference ([R5-W12](wave5-windows.md#r5-w12), [R5-W16](wave5-windows.md#r5-w16)). macOS and GNOME: open ([R5-M4](wave5-macos.md#r5-m4), [R5-M5](wave5-macos.md#r5-m5), [R5-L4](wave5-linux.md#r5-l4)).
5. **GNOME: composed dialogs and trailing controls shrink below their content.** Open ([R5-L1](wave5-linux.md#r5-l1), [R5-L2](wave5-linux.md#r5-l2), [R5-L6](wave5-linux.md#r5-l6)).

## Fixes that move the most scenes

The same defect was visible on all three platforms in each of these in round 1, and was scored the same way in all three reports.

| Defect | Where | Owner | Tasks | After #102 and #103 |
|---|---|---|---|---|
| Gallery sections are stacked at `Space::Control`, not `Space::Group`, so a header sits midway between two cards | most gallery pages | WS-10 (gallery example content) | [R5-M10](wave5-macos.md#r5-m10), [R5-L9](wave5-linux.md#r5-l9), [R5-W16](wave5-windows.md#r5-w16) | Fixed on all three (example content) |
| The sidebar section header lines up with neither the rows' icons nor their titles | every gallery and Notes scene with a sidebar | WS-10 (Sidebar) | [R5-M3](wave5-macos.md#r5-m3), [R5-L16](wave5-linux.md#r5-l16), [R5-W5](wave5-windows.md#r5-w5) | Fixed on Windows; open on macOS and GNOME |
| A field in error is unmarked; only red text under the label says so | the error scenes | WS-10 (Field) with WS-5 | [R5-M9](wave5-macos.md#r5-m9), [R5-L12](wave5-linux.md#r5-l12), [R5-W8](wave5-windows.md#r5-w8) | Fixed on Windows; open on macOS and GNOME |
| The controls matrix's columns shift between its groups | the controls scenes | WS-10 (gallery example content) | [R5-M10](wave5-macos.md#r5-m10), [R5-L9](wave5-linux.md#r5-l9), [R5-W16](wave5-windows.md#r5-w16) | Open on all three (needs a content-sized grid column) |

On Windows the equivalents for wave 6 are [R5-W18](wave5-windows.md#r5-w18) (48 scenes), [R5-W19](wave5-windows.md#r5-w19) (46) and [R5-W20](wave5-windows.md#r5-w20) (25).

## What this review could not judge

- **macOS alerts, sheets and context menus.** The capture draws their content without the frame, radius, shadow or dimming. Those six scenes score zero on chrome because the golden as committed cannot gate how an alert looks; the product may be fine. [R5-M1](wave5-macos.md#r5-m1) (WS-7) fixes the capture, and the scenes are re-scored after.
- **Title bars, toolbars and header bars on macOS and GNOME.** The captures hold the client area only, so the four toolbar-search scenes show a filtered sidebar and no search field. [R5-M8](wave5-macos.md#r5-m8), [R5-L13](wave5-linux.md#r5-l13).
- **GNOME focus rings on buttons.** The focused-button capture is identical to the resting one, which lowers criterion 6 across the Linux report. It may be the test driver not setting focus-visible rather than the product. [R5-L8](wave5-linux.md#r5-l8).
- **Hover and pressed states** appear in no scene. On Windows this now includes the overlay scroll bar's wider hover state and the pressed row.
- **The reference apps.** Idiom fidelity is scored from knowledge of them, not side by side, in both rounds.
- **Owner checks on real hardware** (each report's last section): materials and Mica, 2x and fractional scaling, ClearType and Segoe UI Variable on Windows 11, a real Windows contrast theme, a real GNOME session with the portal accent.

## How the reports were kept comparable

- A 2 means no finding against that criterion in that scene; any finding caps it at 1; a 0 only where the rubric's zero column applies.
- One defect lowers one criterion per scene. A finding lists several criteria only when it names several separate visible defects.
- A criterion a scene cannot show is carried from the same example's scenes that can, and marked `*`.
- Round 1, one difference by design: the Windows zero for resizing in `gallery.navigation-inspector` was not carried to the other gallery scenes, because the shell held and only the nested demo split broke.
- Round 1: after the first pass I compared the three tables and had each report re-scored where the same defect was scored on one platform and not on another (section spacing, sidebar header, error state). Totals, the pass rule and every task link were then checked by script.
- Round 2 used the same method on Windows, with the same cells carried. Its scores come from the images, not from the two PRs' self-scores: #103 scored itself 51 of 51 with a lowest total of 18; I find 51 of 51 with a lowest total of 16, and lower totals in 50 of the 51 scenes (by 3 points in 32 of them; mean 16.7 against the PR's 19.5). Two round-2 findings ([R5-W19](wave5-windows.md#r5-w19), and the list row's shape in [R5-W22](wave5-windows.md#r5-w22)) describe pixels that were already there in round 1; the round-1 scores are left as they were, so the round-1 to round-2 change slightly understates the improvement.
