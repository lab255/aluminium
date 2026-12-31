// Counter: the canonical Aluminium example, in TypeScript. The twin of
// examples/counter-rs: reactive text, spacing from the theme, and a
// disabled-state binding, on real native widgets.
//
// `ui.Page` is the window's content root: it fills the window and keeps the
// platform's window margin. The `ui.VStack` in it grows to fill the page and
// centres the counter both ways, at any window size. There are no numbers:
// the count is in the large-title role, and the gaps are the theme's.
//
// Run natively:            cargo run -p alu -- run examples/counter.ts
// Validate without a GUI:  cargo run -p alu -- run examples/counter.ts --headless

import { run, signal, ui } from '@able.online/aluminium';

// The count is the app's: the window and the menu bar both use it. A signal
// is a reactive value: reading it inside a closure subscribes that closure,
// so the text below follows every change.
const count = signal(0);
const add = (n: number) => () => count.update((c) => c + n);
const reset = () => count.set(0);
const canReset = () => count.get() !== 0;

run({
  title: 'Counter',
  width: 360,
  height: 220,
  minWidth: 340,
  minHeight: 200,
  // What the counter can do, declared once: each platform places the
  // commands (the menu bar on macOS, the app menu elsewhere).
  commands: {
    standard: true,
    groups: [{
      // Not "Counter": that is the app menu on macOS.
      group: { title: 'Count' },
      items: [
        { id: 'count.increment', title: 'Increment', shortcut: 'primary+=', onInvoke: add(1) },
        { id: 'count.decrement', title: 'Decrement', shortcut: 'primary+-', onInvoke: add(-1) },
        { id: 'count.reset', title: 'Reset', shortcut: 'primary+r', enabled: canReset, onInvoke: reset },
      ],
    }],
  },
}, () =>
  ui.Page({},
    ui.VStack({ grow: true, align: 'center', justify: 'center', gap: 'group' },
      ui.Text({ text: () => String(count.get()), role: 'largeTitle', a11yLabel: 'Count' }),
      ui.HStack({ gap: 'button' },
        ui.Button({ label: '−1', onInvoke: add(-1) }),
        // Any prop takes a closure too: the button greys out at zero.
        ui.Button({ label: 'Reset', onInvoke: reset, enabled: canReset }),
        ui.Button({ label: '+1', onInvoke: add(1) }),
      ),
    ),
  ));
