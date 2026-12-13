# Kit playground captures (WS-11 C4)

`examples/theme-rs` on macOS 27 (AppKit backend, debug build, 1100×720 at
1×), one capture per scene of `tests/visual/scenes/theme.scenes`, each in
light and dark: the five built-in kits, `custom` (rose accent, pill corners,
compact density), the Tokens and Type tabs under Aluminium, and
`contrast-warning` (the system accent, with the Contrast tab open).

Windows and Linux captures come from the CI artefacts of the PR.

Known issue: `sorbet-*` and `custom-*` show the kit column's text fields,
pop-up, buttons, segments, banner and list blank or missing. Pill corners
send `CornerRadius(999)`, which the AppKit backend applies to a masked layer
without clamping it to half the shorter side, so Core Animation draws
nothing. The fix is routed to WS-4D (AppKit), WS-2C (core clamp) and
WS-5D/WS-6D; these captures are retaken once it lands.
