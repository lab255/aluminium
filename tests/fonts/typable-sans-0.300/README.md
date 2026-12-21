# Typable Sans 0.300 alpha

Typable Sans by Lab255, the public 0.300 alpha release: repository
[lab255/typable](https://github.com/lab255/typable), commit
`6413a6323b351b70aa7c3eb2080f7c1277f9f712` (6413a63). Licensed under the
SIL Open Font License 1.1, with no Reserved Font Name: see
[`OFL.txt`](OFL.txt), copied from the repository's root, which ships beside
these files wherever they go.

| File | From | What |
|---|---|---|
| `TypableSans-{Regular,Medium,SemiBold,Bold}.ttf` | `fonts/static/` | Hinted static instances |
| `TypableSansTnum-{Regular,Medium,SemiBold,Bold}.ttf` | `fonts/static/` | The same weights with tabular digits by default, family *Typable Sans Tnum*, for GDI, which cannot turn on `tnum` |
| `TypableSans[wght,opsz,GRAD].ttf` | `fonts/variable/` | The variable font (weight 100–900, optical size 8–96, grade) |

Every file is byte for byte the release's (SHA-256 in the commit that added
them). The release has nine weights of each static, WOFF2 and CFF2 print
builds, and Typable Luxe Sans and Typable Technical Sans; nothing here uses
those, so they are left out.

* Every face has GSUB (`tnum` among its features) and GPOS (`kern`).
* Line metrics: typographic 975/-275/0 (1.25 em, `USE_TYPO_METRICS` set),
  Windows 1150/450 (1.6 em). GDI uses the Windows ones, so lines are taller
  on Windows: pending with Typable (docs/FONTS.md).
* Alpha: drawings, spacing and line metrics may change in later releases,
  and text set in Typable may reflow when these files are updated.

Used by the core's font tests (`crates/aluminium-core/src/fonts/tests.rs`),
each backend's native font tests, `examples/fonts-rs` and
`examples/fonts.ts`. See `docs/FONTS.md`.
