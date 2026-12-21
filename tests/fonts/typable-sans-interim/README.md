# Typable Sans, second interim build (for wiring only)

Typable Sans by Lab255, studio commit `0a3323c` (2026-12-21), licensed under
the SIL Open Font License 1.1: see [`OFL.txt`](OFL.txt), which ships beside
these files wherever they go. Aluminium uses this build to test the font
loading path (W6-F1). **It is not for visual sign-off**: phase F2 replaces it
with Typable's M3 release (due 2027-01-04) and signs the result off visually.

| File | What |
|---|---|
| `TypableSans-{Regular,Medium,SemiBold,Bold}.ttf` | Static instances from the build's `static/` folder |
| `TypableSansTnum-{Regular,Medium,SemiBold,Bold}.ttf` | The same weights with tabular digits by default, family *Typable Sans Tnum*, for GDI, which cannot turn on `tnum` |
| `TypableSans[wght,opsz,GRAD].ttf` | The variable font from the build's `variable/` folder |

Every file is unmodified. The build has nine weights of each static; the
other five are left out here because nothing uses them. All faces have the
M3 character set (accents and currency included), kerning and the `tnum`
feature.

* Line metrics: typographic 975/-275/0 (1.25 em), Windows 1150/450 (1.6 em).
* Known fault: ĺ at Black (900) rises above the 975 line box, to about 1010.
  Nothing here draws it.

Used by the core's font tests (`crates/aluminium-core/src/fonts/tests.rs`),
each backend's native font tests, `examples/fonts-rs` and
`examples/fonts.ts`. See `docs/FONTS.md`.
