// Fonts — app-bundled fonts in TypeScript: register a family's files once,
// then name the family wherever text should use it. A twin of the Rust
// gallery's Fonts page.
//
// Run natively:            cargo run -p alu -- run examples/fonts.ts
// Validate without a GUI:  cargo run -p alu -- run examples/fonts.ts --headless
//
// The faces are the interim Typable Sans build (OFL, see
// tests/fonts/typable-sans-interim/README.md). A relative path is relative
// to this file, wherever `alu` is run from.

import { signal, Column, Row, Text, Button, registerFont, run } from 'aluminium';

const DIR = '../tests/fonts/typable-sans-interim/';
for (const face of ['Regular', 'Medium', 'SemiBold', 'Bold']) {
  registerFont('Typable Sans', `${DIR}TypableSans-${face}.ttf`);
  // The same weight with tabular digits. GDI (Windows) draws it for tabular
  // figures; Core Text and Pango ask the ordinary face for `tnum`.
  registerFont('Typable Sans', `${DIR}TypableSansTnum-${face}.ttf`);
}

const SAMPLE = 'Sphinx of black quartz, judge my vow 0123456789';

run({ title: 'Fonts', width: 560, height: 360 }, () => {
  const count = signal(1234);
  return Column(
    Text('The system font').fontSize(13).fontFamily('system'),
    Row(Text(SAMPLE).fontSize(15)),
    Text('Typable Sans, bundled with the app').fontSize(13),
    Row(Text(SAMPLE).fontSize(15).fontFamily('Typable Sans')),
    Text('Medium, semibold and bold').fontFamily('Typable Sans').fontWeight(500),
    Text('Semibold 600').fontFamily('Typable Sans').fontWeight(600),
    Text('Bold 700').fontFamily('Typable Sans').bold(),
    // Tabular figures keep a changing number's width.
    Row(
      Text(() => `${count.get()} items`).fontFamily('Typable Sans').figures('tabular'),
      Button('+1111').onClick(() => count.set(count.get() + 1111)),
    ).gap(12).align('center'),
    // A family nobody registered draws in the system font.
    Text('An unregistered family falls back').fontFamily('Not Installed Sans'),
  )
    .padding(20)
    .gap(8);
});
