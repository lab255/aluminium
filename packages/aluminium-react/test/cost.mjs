// What React costs beside signals: node|bun test/cost.mjs [runs]. Figures to
// record, not a test. Each run is a process of its own, the two in turn. Take
// the figures on a quiet machine.
import { execFileSync } from 'node:child_process';
import { loadavg } from 'node:os';
import { fileURLToPath } from 'node:url';
import { click, open } from './kit.mjs';

const median = (xs) => xs.toSorted((a, b) => a - b)[xs.length >> 1];
if (process.argv[2] === 'one') {
  const from = performance.now();
  const s = await open(`cost.mjs?with=${process.argv[3]}`);
  const first = performance.now() - from;
  const [copies, events] = [await s.app('copies'), await s.app('events')];
  await s.app('took');
  for (let i = 0; i < events + 50; i++) await s.act(click('+0'));
  const event = median((await s.app('took')).slice(50));
  await s.app('show', true); // once, for the code
  await s.app('show', false);
  const empty = await s.app('heap');
  await s.app('show', true);
  const heap = ((await s.app('heap')) - empty) / copies;
  await s.app('show', false);
  const kept = ((await s.app('heap')) - empty) / 1024;
  await s.close();
  console.log(JSON.stringify({ event, first, heap, kept }));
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
for (const [what, name, digits] of [['event', 'an event to its batch, ms', 3], ['first', 'open to first frame, ms', 0], ['heap', 'heap per copy (4 views), bytes', 0], ['kept', 'heap kept after, KB', 0]]) {
  const of = (which) => all[which].map((r) => r[what]);
  const say = (xs) => `${median(xs).toFixed(digits)} (${Math.min(...xs).toFixed(digits)} to ${Math.max(...xs).toFixed(digits)})`;
  console.log(`${name}: React ${say(of('react'))}, signals ${say(of('ui'))}, ${(median(of('react')) / median(of('ui'))).toFixed(2)}×`);
}
