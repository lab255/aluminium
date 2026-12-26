// How long 100,000 rows take from the click that loads them until the UI
// shows them, headless (docs/design/WAVE6.md §8.3: 250 ms on Node). Run it
// with a release build of the host's library:
//
//   cargo build --release -p aluminium-node
//   ALUMINIUM_NODE_ADDON=<the library> node packages/aluminium-ts/test/bench/table.mjs

import { loadavg } from 'node:os';
import { fileURLToPath } from 'node:url';

const { open } = await import(process.versions.bun ? '../../../aluminium-bun/index.js' : '../../../aluminium-node/index.js');
const session = await open(fileURLToPath(new URL('./table.ts', import.meta.url)));
const widgets = () => session.command({ cmd: 'dump' }).widgets;

const all = new Map();
for (let round = 0; round < 7; round++) {
  for (const from of ['store', 'array']) {
    for (const what of ['load', 'change', 'empty']) {
      const label = `${what} ${from}`;
      const start = performance.now();
      await session.act({ cmd: 'click', label });
      const total = performance.now() - start;
      const here = Number(widgets().find((w) => /^[0-9.]+$/.test(w.text ?? ''))?.text);
      all.set(label, [...(all.get(label) ?? []), { total, here }]);
    }
  }
}
const median = (numbers) => numbers.sort((a, b) => a - b)[numbers.length >> 1].toFixed(1);
console.log(`load ${loadavg()[0].toFixed(1)}`);
for (const [name, times] of all) {
  // The first round compiles the code: it is shown, and left out.
  const [first, ...rest] = times;
  console.log(
    `${name}: ${median(rest.map((t) => t.total))} ms until shown, ${median(rest.map((t) => t.here))} ms of it in the app's code` +
      ` (first ${first.total.toFixed(1)} ms)`,
  );
}
await session.close();
