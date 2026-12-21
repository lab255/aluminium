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

Every file is byte for byte the release's. SHA-256 (`shasum -a 256 *.ttf
OFL.txt` here, or the same paths in Typable at 6413a63):

```
e436904dabc48257f818c74244377318d14eaa12d53b688f7229bbb1357e287a  TypableSans-Regular.ttf
0c8e5f6e9b1132fffc519e17404466e23a95eaa98aadd23a234213c40ffa3ff8  TypableSans-Medium.ttf
846600521f31c4109a22097e363cadc1cb8b728d63cb4df261e646a6c7a9b861  TypableSans-SemiBold.ttf
69fb875da95d4e9b3495f40a45b4f57d78cd3c960d309cc326c5fc5be51e4c0d  TypableSans-Bold.ttf
5d8bfbfd3987c5d1ea9d7e207e775a4245c152e60a602300ecee37e233b08785  TypableSansTnum-Regular.ttf
c19ab99b1d6e2caafcdc71e2eb9b5610b4d542fdc678e8180d0a7890e0995f6a  TypableSansTnum-Medium.ttf
f21f287accfc8226b628ff016ae6a8951621e46f3d2c0624e3f4365b4424ceee  TypableSansTnum-SemiBold.ttf
91acbd2db24d7bd43a8c56ad8726013be34172d5d1697464b8fe1afb85948aa9  TypableSansTnum-Bold.ttf
db3f1c95419b4d259992d54003b186b10a92cfa67412bf10b24c97608f944ce9  TypableSans[wght,opsz,GRAD].ttf
6971e656b79c5baa44a401f8747164865fafb9d3981255befad1a4421dae8229  OFL.txt
```

The release has nine weights of each static, WOFF2 and CFF2 print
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
