// Counter — the canonical Aluminium example, in TypeScript.
// A direct port of examples/counter-rs: reactive text, spacing, and a
// disabled-state binding, on real native widgets.
//
// Run natively:            cargo run -p alu -- run examples/counter.ts
// Validate without a GUI:  cargo run -p alu -- run examples/counter.ts --headless

// Layout values are the default macOS theme's, as the Rust twin gets them
// from tokens (window margin 20, control spacing 8, button spacing 12; text
// roles as point sizes) until the design kit reaches TypeScript (WS-8
// Phase D).

import { signal, Column, Row, Text, Button, run } from 'aluminium';

run({ title: 'Counter', width: 320, height: 220 }, () => {
  // A signal is a reactive value: reading it inside a closure subscribes
  // that closure, so the label below re-renders on every change.
  const count = signal(0);

  return Column(
    Column(
      // The large title role: 26 pt.
      Text(() => `Count: ${count.get()}`).fontSize(26),
      Row(
        Button('−1').onClick(() => count.set(count.get() - 1)),
        Button('+1').onClick(() => count.set(count.get() + 1)),
      ).gap(12),
      // enabled() takes a closure too: the button greys out at zero.
      Button('Reset')
        .onClick(() => count.set(0))
        .enabled(() => count.get() !== 0),
    )
      .grow()
      .gap(8)
      .align('center')
      .justify('center'),
  )
    .padding(20)
    .gap(8);
});
