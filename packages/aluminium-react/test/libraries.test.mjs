// Libraries that import `react`, unchanged: changed by the user, from outside, and unmounted.
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { assert, bundled, HOST, open, queued, sound, test, texts, until, widgets } from './kit.mjs';

/** What QuickJS does not have and TanStack Query needs. */
const ABORT = `globalThis.AbortController ??= class {
  signal = { aborted: false, addEventListener() {}, removeEventListener() {} };
  abort() { this.signal.aborted = true; }
};
`;
/** `alu` finds no packages of npm: there an app has them in files of its own, bundled. */
async function bundles() {
  if (HOST !== 'quickjs') return '';
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'react-libraries-')));
  process.on('exit', () => rmSync(dir, { recursive: true, force: true }));
  for (const name of ['jotai', 'zustand', '@tanstack/react-query']) writeFileSync(join(dir, `${name.split('/').at(-1)}.js`), ABORT + (await bundled(name)));
  return `&bundles=${encodeURIComponent(dir)}`;
}

for (const name of ['jotai', 'zustand', 'query']) {
  test(`library: ${name}`, async () => {
    const s = await open(`libraries.mjs?with=${name}${await bundles()}`);
    const shows = (n) => until(s, () => texts(s).includes(`is ${n}, twice ${n * 2}`), `is ${n}: ${JSON.stringify(texts(s))}`);
    await shows(0);
    await s.act({ cmd: 'click', label: '+1' });
    await shows(1);
    await queued(s, [{ cmd: 'click', label: '+1' }, { cmd: 'click', label: '+1' }]);
    await shows(3);
    await s.app('outside');
    await shows(13);
    await s.app('leave');
    if (name === 'query') assert.equal(await s.app('observers'), 0);
    if (name === 'jotai') assert.equal((await s.app('log')).at(-1), 'unmounted');
    await s.app('clearLog');
    const mark = await s.app('mark');
    await s.app('outside');
    await new Promise((r) => setTimeout(r, 50));
    assert.equal(await s.app('mark'), mark, 'a change after it has gone sends nothing');
    assert.deepEqual(await s.app('log'), [], 'and nobody hears of it');
    assert.equal(await s.app('state'), 23);
    assert.deepEqual(widgets(s).map((w) => w.text), ['gone']);
    await sound(s);
  });
}
