# Kit playground captures (WS-11 C4)

`examples/theme-rs` on macOS 27 (AppKit backend, debug build, 1×), one capture per scene of `tests/visual/scenes/theme.scenes`, each in
light and dark: the five built-in kits, `custom` (rose accent, pill corners,
compact density), the Tokens and Type tabs under Aluminium, and
`contrast-warning` (the system accent, with the Contrast tab open), and
`compact-*` and `compact-tokens-*`, the Preview and Tokens tabs at the
720×520 minimum (#53 round 1: the kit column stacks, the swatches take
two columns), taken with a local `resize 720 520` scene that is not in
the registry: on GTK and Win32 the preview's rebuild on resize leaves
destroyed widgets behind (reported to the coordinator).

Windows and Linux captures come from the CI artefacts of the PR.

The window is 1100×720 of content plus the native toolbar (#40). The
`sorbet-*` and `custom-*` captures were retaken after #40's AppKit fix
(6b46ded) that limits a pill radius to half the surface's shorter side;
before it, pill corners blanked the kit column's controls.
