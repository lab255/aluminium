# Typable Sans, interim build (for wiring only)

Typable Sans by Lab255, studio commit `15dab21` (2026-12-19), licensed under
the SIL Open Font License 1.1: see [`OFL.txt`](OFL.txt), which ships beside
these files wherever they go. Aluminium uses this build to test the font
loading path (W6-F1). **It is not for visual sign-off**: it has no accented
letters, no currency signs and no GSUB features, so `tnum`, `case` and the
stylistic sets do not switch yet. Phase F2 replaces it with Typable's M3
release (due 2027-01-04) and signs the result off visually.

| File | What |
|---|---|
| `TypableSans-{Regular,Medium,SemiBold,Bold}.ttf` | Static instances from the build's `static/` folder, unmodified |
| `TypableSans[wght,opsz,GRAD].ttf` | The variable font from the build's `variable/` folder, unmodified |
| `TypableSansTnum-Regular.ttf` | **Test fixture, not a Typable release.** The interim build has no tabular-figures static, so this is the Regular static with its digits mapped to the tabular glyphs it already draws (`zero.tf` …) and renamed *Typable Sans Tnum*, built by [`make_tnum_fixture.py`](make_tnum_fixture.py) with fontTools. It is a Modified Version under the OFL. M3 ships a real Tnum static. |

Used by the core's font tests (`crates/aluminium-core/src/fonts/tests.rs`),
each backend's native font tests, the gallery's Fonts page and
`examples/fonts.ts`. See `docs/FONTS.md`.
