// Fonts — app-bundled fonts in TypeScript: register a family's files once,
// then name the family wherever text should use it. A twin of the Rust
// gallery's Fonts page.
//
// Run natively:            cargo run -p alu -- run examples/fonts.ts
// Validate without a GUI:  cargo run -p alu -- run examples/fonts.ts --headless
//
// The faces are Typable Sans 0.301 alpha (OFL, see
// tests/fonts/typable-sans-0.301/README.md). A relative path is relative
// to this file, wherever `alu` is run from.

import { signal, Column, Row, Text, Button, registerFont, run } from '@able.online/aluminium';

// The family, its files' directory and their names' stems
// (`TypableSans-Bold.ttf`): a release that renames the family or its files
// changes these four lines.
const FAMILY = 'Typable Sans';
const DIR = '../tests/fonts/typable-sans-0.301/';
const STEM = 'TypableSans';
const TNUM_STEM = 'TypableSansTnum';

for (const face of ['Regular', 'Medium', 'SemiBold', 'Bold']) {
  registerFont(FAMILY, `${DIR}${STEM}-${face}.ttf`);
  // The same weight with tabular digits. GDI (Windows) draws it for tabular
  // figures; Core Text and Pango ask the ordinary face for `tnum`.
  registerFont(FAMILY, `${DIR}${TNUM_STEM}-${face}.ttf`);
}

const SAMPLE = 'Sphinx of black quartz, judge my vow 0123456789';

run({ title: 'Fonts', width: 560, height: 360 }, () => {
  const count = signal(1234);
  return Column(
    Text('The system font').fontSize(13).fontFamily('system'),
    Row(Text(SAMPLE).fontSize(15)),
    Text(`${FAMILY}, bundled with the app`).fontSize(13),
    Row(Text(SAMPLE).fontSize(15).fontFamily(FAMILY)),
    Text('Medium, semibold and bold').fontFamily(FAMILY).fontWeight(500),
    Text('Semibold 600').fontFamily(FAMILY).fontWeight(600),
    Text('Bold 700').fontFamily(FAMILY).bold(),
    // Tabular figures keep a changing number's width.
    Row(
      Text(() => `${count.get()} items`).fontFamily(FAMILY).figures('tabular'),
      Button('+1111').onClick(() => count.set(count.get() + 1111)),
    ).gap(12).align('center'),
    // A family nobody registered draws in the system font.
    Text('An unregistered family falls back').fontFamily('Not Installed Sans'),
  )
    .padding(20)
    .gap(8);
});
