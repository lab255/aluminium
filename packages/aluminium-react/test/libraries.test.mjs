// Libraries that import `react`, unchanged: changed by the user, from outside, and unmounted.
import { assert, open, queued, sound, test, texts, until, widgets } from './kit.mjs';

for (const name of ['jotai', 'zustand', 'query']) {
  test(`library: ${name}`, async () => {
    const s = await open(`libraries.mjs?with=${name}`);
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
