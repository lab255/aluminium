# Wave 5 design review: Windows 11 (Fluent)

- **Reviewer:** Fable (design lead) — _to be written_
- **Commit:** `<sha>` · **Captures:** <CI run link>, or `tests/visual/baselines/windows-2025/` at the commit
- **Contact sheets:** [docs/design/screens/wave5/contact-sheets/](../screens/wave5/contact-sheets/README.md)
- **Reference apps:** Windows 11 Settings, Notepad, File Explorer
- **Rubric:** [README.md](README.md#the-rubric) (`DESIGN_SYSTEM.md` §9.3). Passes at 16 of 20 with no zero.

## Summary

- Scenes: 51 · passing: _ · failing: _ (each with an open task below)
- Blocking findings: _

## Scores

Criteria: 1 spacing · 2 alignment · 3 hierarchy · 4 grouping · 5 chrome · 6 states · 7 dark and contrast · 8 resizing · 9 empty/loading/error · 10 idiom.

| Scene | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | Total | Pass | Task |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| `gallery` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.controls` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.controls-focus-buttons` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.controls-focus-text` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.text` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.forms` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.forms-error` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.lists` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.dialogs-dialog` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.navigation` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.navigation-inspector` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.feedback` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.feedback-toast` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.layout` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.layout-metrics` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.kit` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.compact` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.dialogs-alert` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.dialogs-alert-destructive` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.search` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.controls-high-contrast` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.forms-error-high-contrast` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.lists-high-contrast` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.dialogs-dialog-high-contrast` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `gallery.feedback-high-contrast` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes.compact` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes.delete-alert` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes.empty-folder` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes.sidebar-collapsed` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes.delete-toast` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes.search` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes.search-empty` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes.no-selection` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes.context-menu` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes.settings` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes.high-contrast` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-notes.delete-alert-high-contrast` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings.general` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings.appearance` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings.accounts` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings.accounts-banner-dismissed` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings.notifications` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings.notifications-disabled` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings.advanced-errors` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings.advanced-reset-alert` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings.search` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings.compact` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings.general-high-contrast` |  |  |  |  |  |  |  |  |  |  |  |  |  |
| `showcase-settings.advanced-errors-high-contrast` |  |  |  |  |  |  |  |  |  |  |  |  |  |

## Findings

One per line: location (scene, region) · criterion · concrete fix · owner.

| Scene | Location | Criterion | Fix | Owner | Task |
|---|---|---|---|---|---|

## Not scored from captures

What this platform's captures cannot show, and who checks it on real hardware.
