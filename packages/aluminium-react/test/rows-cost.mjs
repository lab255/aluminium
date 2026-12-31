// What scrolling a list costs with React beside signals:
// node|bun test/rows-cost.mjs [runs]. 10,000 rows, 30 of them in the window, and a
// text and a button in each. Figures to record, not a test: see cost.mjs.
import { execFileSync } from 'node:child_process';
import { loadavg } from 'node:os';
import { fileURLToPath } from 'node:url';
import { open } from './kit.mjs';

const at = (xs, part) => xs.toSorted((a, b) => a - b)[Math.min(xs.length - 1, Math.floor(xs.length * part))];
const median = (xs) => at(xs, 0.5);
if (process.argv[2] === 'one') {
  const s = await open(`rows-cost.mjs?with=${process.argv[3]}`);
  const first = await s.app('took');
  const said = { first };
  let top = 100;
  // Rows per step: a notch of the wheel, a window, and one with nothing kept.
  for (const [name, rows] of [['notch', 3], ['page', 30], ['jump', 300]]) {
    const app = [];
    const all = [];
    for (let i = 0; i < 80; i++) {
      top = (top + rows) % 9000;
      const from = performance.now();
      s.command({ cmd: 'scrollRows', top });
      await s.settle();
      all.push(performance.now() - from);
      app.push(await s.app('took'));
    }
    said[name] = median(app.slice(20));
    said[`${name}95`] = at(app.slice(20), 0.95);
    said[`${name}All`] = median(all.slice(20));
  }
  const again = [];
  for (let i = 0; i < 60; i++) {
    const from = performance.now();
    await s.app('again');
    again.push(performance.now() - from);
  }
  said.again = median(again.slice(20));
  await s.close();
  console.log(JSON.stringify(said));
  process.exit(0);
}
const runs = +(process.argv[2] ?? 3);
const all = { react: [], ui: [] };
const load = () => loadavg()[0].toFixed(1);
const before = load();
for (let i = 0; i < runs; i++) {
  for (const which of i % 2 ? ['ui', 'react'] : ['react', 'ui']) {
    const said = execFileSync(process.execPath, [fileURLToPath(import.meta.url), 'one', which], { env: { ...process.env, NODE_ENV: 'production' }, encoding: 'utf8' });
    all[which].push(JSON.parse(said.trim().split('\n').at(-1)));
  }
}
console.log(`${typeof Bun === 'undefined' ? `Node ${process.version}` : `Bun ${Bun.version}`}, ${runs} runs, load ${before} to ${load()}; median (least to most)`);
const names = {
  first: 'the first cells, ms',
  notch: 'a step of 3 rows, ms',
  notch95: '  one in 20 takes longer than, ms',
  notchAll: '  with the core and back, ms',
  page: 'a step of 30 rows, ms',
  page95: '  one in 20 takes longer than, ms',
  pageAll: '  with the core and back, ms',
  jump: 'all rows new, ms',
  jump95: '  one in 20 takes longer than, ms',
  jumpAll: '  with the core and back, ms',
  again: 'the parent again, there and back, ms',
};
for (const [what, name] of Object.entries(names)) {
  const of = (which) => all[which].map((r) => r[what]);
  const say = (xs) => `${median(xs).toFixed(2)} (${Math.min(...xs).toFixed(2)} to ${Math.max(...xs).toFixed(2)})`;
  console.log(`${name}: React ${say(of('react'))}, signals ${say(of('ui'))}`);
}
