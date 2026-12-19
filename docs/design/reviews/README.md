# Wave-gate design reviews

The scored reviews of `DESIGN_SYSTEM.md` §9.3, one file per wave and
platform: `<wave>-<platform>.md` (`wave5-macos.md`, `wave5-linux.md`,
`wave5-windows.md`). The design lead (Fable) writes them at each wave gate;
the owner signs off on the contact sheets and these reports.

**Wave 5:** [summary](wave5-summary.md) (pass counts, the five worst findings
and the gate verdict) · [macOS](wave5-macos.md) · [Linux](wave5-linux.md) ·
[Windows](wave5-windows.md). Windows was re-scored on 2026-12-19 after its two
fix PRs (round 2); its report keeps the round-1 scores beside the new ones.

## Inputs

- **Fresh captures of every scene on every platform**: the native goldens
  at the commit under review (`tests/visual/baselines/macos-26/`,
  `ubuntu-26.04/`, `windows-2025/`, light and dark) or the `visual-<image>`
  reports of a CI run of that commit (the HTML report has the rubric under
  each scene).
- **Contact sheets** of the gallery and both showcases, three platforms
  side by side: `docs/design/screens/wave5/contact-sheets/`, built by
  `tests/visual/contact-sheets.sh` (docs/TESTING.md, "Contact sheets").
- **The platform's reference apps** (§9.3): macOS System Settings, Notes and
  Finder; GNOME Settings, Text Editor and Files; Windows 11 Settings,
  Notepad and File Explorer.
- **What the captures cannot show** (so it is not scored from them): CI
  runners have no GPU compositor (no Mica, no glass; materials are drawn
  opaque, §9.2), a 1x display, no real GNOME session (Xvfb, no portal
  accent), and Windows Server's default fonts and theme. Real-hardware
  checks are the owner's (§9.3).

## The rubric

Ten criteria, each 0, 1 or 2 per scene (§9.3):

| # | Criterion | 2 | 1 | 0 |
|---|---|---|---|---|
| 1 | Spacing rhythm | every gap from one scale, related things grouped | one or two gaps off the scale | no rhythm |
| 2 | Alignment | edges and baselines line up | one edge or baseline off | ragged |
| 3 | Hierarchy | one clear title; secondary text visibly secondary | competing emphasis | no hierarchy |
| 4 | Grouping | related controls contained, unrelated separated | one grouping unclear | none |
| 5 | Chrome | title bar, toolbar and sidebar as the platform's | one piece foreign | foreign chrome |
| 6 | States | hover, pressed, focused, disabled, selected and error present and distinct | one missing or indistinct | several |
| 7 | Dark mode and contrast | nothing lost or glaring, light, dark and high contrast | one element lost or glaring | unreadable |
| 8 | Resizing | minimum, large and compact sizes hold together | one size breaks | the layout breaks |
| 9 | Empty, loading and error states | designed | present, undesigned | missing |
| 10 | Idiom fidelity | nothing looks foreign beside the reference app | one thing foreign | looks ported |

A criterion a scene cannot show (resizing in a scene of one fixed size) is
scored from the scenes that do (the `compact` and `navigation-inspector`
scenes), and the score is noted as carried over.

**A scene passes at 16 of 20 with no criterion at zero.** Each finding is a
location, the criterion and a concrete fix. A scene that fails gets an open
task (an issue or a backlog line naming the owner workstream), linked from
its row; the wave passes the gate when every scene passes or has its task.

## Writing a report

Copy `TEMPLATE.md` to `<wave>-<platform>.md`, or start from the platform's
skeleton (`wave5-<platform>.md`, every scene listed with empty scores), and
fill in each scene's row, then its findings. One row covers a scene in both
appearances; a difference between them is a finding under criterion 7.
