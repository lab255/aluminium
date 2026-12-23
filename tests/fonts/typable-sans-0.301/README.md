# Typable Sans 0.301 alpha

Typable Sans by Lab255, the public 0.301 alpha release: repository
[lab255/typable](https://github.com/lab255/typable), commit
`644a7e863e55d5d3018ae414488012319962ac1e` (644a7e8, tag `v0.3.1`; npm
`@able.online/type` 0.3.1). Licensed under the
SIL Open Font License 1.1, with no Reserved Font Name: see
[`OFL.txt`](OFL.txt), copied from the repository's root, which ships beside
these files wherever they go.

| File | From | What |
|---|---|---|
| `TypableSans-{Regular,Medium,SemiBold,Bold}.ttf` | `fonts/static/` | Hinted static instances |
| `TypableSansTnum-{Regular,Medium,SemiBold,Bold}.ttf` | `fonts/static/` | The same weights with tabular digits by default, family *Typable Sans Tnum*, for GDI, which cannot turn on `tnum` |
| `TypableSans[wght,opsz,GRAD].ttf` | `fonts/variable/` | The variable font (weight 100–900, optical size 8–96, grade) |

Every file is byte for byte the release's. SHA-256 (`shasum -a 256 *.ttf
OFL.txt` here, or the same paths in Typable at 644a7e8):

```
1d0ba53010bd73d846f4ad1b1acdfed874fa471898bba438ab23aa0ec5704b9d  TypableSans-Regular.ttf
fe03578cb981c85bba8a19a14c11f1ee1a99abdb2b1921e349d8c66c16858437  TypableSans-Medium.ttf
de80ec0ecc780a469a45a020b4574cf7063bb648d5e4d2cb13c3b7eacfc75616  TypableSans-SemiBold.ttf
a49f4180bb841d48dc170ca10bda25f8312268b383811390b97927c8baa1746c  TypableSans-Bold.ttf
26ca2d81d3fc2c4c04c272c7fe1f82371030acd2e3b62223727bd71e63130ae9  TypableSansTnum-Regular.ttf
6320629910b56fb245991847eab0f972ee923ad3cd084b063b952759934ae3de  TypableSansTnum-Medium.ttf
86e77f52a872c02d6ddc78c97dd0c15e272932383d6aa5fe44d923520c7372c2  TypableSansTnum-SemiBold.ttf
c572b6631394996e4d212b5a6a27bb56c48f3861e8bf01452b527c303d7d5b65  TypableSansTnum-Bold.ttf
c54100034c33acd35edc510b908a7cd76f3dca9242d186acf3d6ad278f452284  TypableSans[wght,opsz,GRAD].ttf
6971e656b79c5baa44a401f8747164865fafb9d3981255befad1a4421dae8229  OFL.txt
```

The release has nine weights of each static, WOFF2 and CFF2 print
builds, and Typable Luxe Sans and Typable Technical Sans; nothing here uses
those, so they are left out.

* Every face has GSUB (`tnum` among its features) and GPOS (`kern`).
* Line metrics: typographic 975/-275/0 (1.25 em, `USE_TYPO_METRICS` set),
  and Windows 975/275 too, so GDI's lines are 1.25 em like Core Text's and
  Pango's (docs/FONTS.md). 0.301 changes only these metrics (and the
  version in `head`, `name` and `STAT`) from 0.300, whose Windows metrics
  were 1150/450 (1.6 em); outlines, advances and kerning are 0.300's.
* Alpha: drawings, spacing and line metrics may change in later releases,
  and text set in Typable may reflow when these files are updated.

Used by the core's font tests (`crates/aluminium-core/src/fonts/tests.rs`),
each backend's native font tests, `examples/fonts-rs` and
`examples/fonts.ts`. See `docs/FONTS.md`.
