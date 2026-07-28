// Counter — the canonical Aluminium example, in TypeScript.
// A direct port of examples/counter-rs: reactive text, spacing, and a
// disabled-state binding, on real native widgets.
//
// Run natively:            cargo run -p alu -- run examples/counter.ts
// Validate without a GUI:  cargo run -p alu -- run examples/counter.ts --headless

import { signal, Column, Row, Text, Button, run } from 'aluminium';

run({ title: 'Counter', width: 320, height: 220 }, () => {
  // A signal is a reactive value: reading it inside a closure subscribes
  // that closure, so the label below re-renders on every change.
  const count = signal(0);

  return Column(
    Text(() => `Count: ${count.get()}`).fontSize(28).bold(),
    Row(
      Button('−1').onClick(() => count.set(count.get() - 1)),
      Button('+1').onClick(() => count.set(count.get() + 1)),
    ).gap(8),
    // enabled() takes a closure too: the button greys out at zero.
    Button('Reset')
      .onClick(() => count.set(0))
      .enabled(() => count.get() !== 0),
  )
    .padding(20)
    .gap(12)
    .align('center')
    .justify('center');
});
