// What reaches which component, and when: late events, closes, renders in a row.
import { assert, click, labelled, open, queued, sound, test, texts, widgets } from './kit.mjs';

const type = (text, label = 'Field') => ({ cmd: 'type', label, text });

test('R1: React takes the keys 42 and "42" for one: a late click runs the other record\'s handler', async () => {
  const s = await open('lab.mjs?scene=key');
  const { id } = widgets(s).find((w) => w.text === 'Do');
  await queued(s, [click('Do'), () => s.app('show', '42')]);
  assert.equal(widgets(s).find((w) => w.text === 'Do').id, id, 'the same button');
  assert.deepEqual(await s.app('log'), ['string 42'], 'NOT GUARDED: React\'s own rule');
  // Another text is another key: the late click is for nothing.
  await s.app('clearLog');
  await queued(s, [click('Do'), () => s.app('show', 43)]);
  assert.deepEqual(await s.app('log'), []);
  await sound(s);
});

const saved = async (s) => ({ state: await s.app('state'), log: await s.app('log'), field: labelled(s, 'Field').text });

test('1, R2: with a key for the record, a late edit and a late Save change nothing of it', async () => {
  for (const draft of ['', '&draft']) {
    const s = await open(`lab.mjs?scene=reuse&keyed${draft}`);
    await queued(s, [type('typed for a'), click('Save'), () => s.app('show', 'b')]);
    assert.deepEqual(await saved(s), { state: { a: 'text a', b: 'text b' }, log: [], field: 'text b' });
    await s.act(type('for b'));
    await s.act(click('Save'));
    assert.deepEqual((await s.app('state')), { a: 'text a', b: 'for b' });
    await sound(s);
    await s.close();
  }
});

test('1, R2: with no key, a late edit of a is written to b: NOT GUARDED', async () => {
  const s = await open('lab.mjs?scene=reuse');
  await queued(s, [type('typed for a'), click('Save'), () => s.app('show', 'b')]);
  assert.deepEqual(await saved(s), { state: { a: 'text a', b: 'typed for a' }, log: ['save b: typed for a', 'save b: typed for a'], field: 'typed for a' });
  await sound(s);
});

test('1, R2: the signals API with no key does the same', async () => {
  const s = await open('reuse.ui.mjs');
  await queued(s, [type('typed for a'), click('Save'), () => s.app('show', 'b')]);
  assert.deepEqual(await s.app('state'), { a: 'text a', b: 'typed for a' });
});

test('R3: work of an older edit that ends late is the app\'s newest state, and is shown', async () => {
  const s = await open('lab.mjs?scene=stale');
  await s.act(type('a'));
  await s.act(type('ab'));
  const mark = await s.app('mark');
  await s.app('finish', 'A');
  const [op, ...more] = (await s.app('since', mark)).flat();
  assert.deepEqual([op.SetText.text, op.SetText.seq, more], ['A', 2, []], 'it carries the newest edit\'s number');
  assert.equal(labelled(s, 'Field').text, 'A');
});

for (const key of ['', '&keyed']) {
  test(`1, R4: a confirmation that returns after a switch is for the record it was asked for${key ? '' : '; its setState, with no key, is the other\'s'}`, async () => {
    const s = await open(`lab.mjs?scene=confirm${key}`);
    await s.act(click('Delete'));
    await s.app('show', 'b');
    await s.act({ cmd: 'alert', title: 'Sure?', button: 0 });
    await s.app('log'); // a turn for what follows the `await`
    assert.deepEqual(await s.app('log'), ['delete a']);
    assert.ok(texts(s).includes(key ? 'record b' : 'record b deleted'), JSON.stringify(texts(s)));
    await sound(s);
  });
}

for (const [how, asOne, order] of [['in one batch', true, 0], ['in two', false, 0], ['the click first, in one batch', true, 1], ['the click first, in two', false, 1]]) {
  test(`3, 4, R6: a window closes with a click on its button on the way, ${how}`, async () => {
    const s = await open('lab.mjs?scene=effects&second');
    const before = await s.app('held');
    await s.app('clearLog');
    const events = [{ cmd: 'close', window: 2 }, click('In second')];
    await queued(s, order ? events.reverse() : events, { asOne });
    // The click runs only if it came first; each effect ends once.
    assert.deepEqual((await s.app('log')).sort(), [...(order ? ['call'] : []), '-in second', '-second'].sort());
    await s.app('late'); // a state change from outside, after the close
    const after = await s.app('held');
    assert.equal(after.windows, before.windows - 1);
    assert.deepEqual(widgets(s).map((w) => w.text), ['pane inner']);
    await sound(s);
    assert.equal((await s.app('audit')).here, 2, 'the first window, and its text');
    assert.equal(s.errors, 0);
  });
}

for (const asOne of [true, false]) {
  test(`2, 3, R7: a button that removes itself, clicked twice ${asOne ? 'in one batch' : 'in two'}: one call`, async () => {
    const s = await open('lab.mjs?scene=self');
    const mark = await s.app('mark');
    await queued(s, [click('Once'), click('Once')], { asOne });
    assert.deepEqual(await s.app('log'), ['call']);
    assert.deepEqual((await s.app('since', mark)).flat().map((op) => Object.keys(op)[0]), ['RemoveNode']);
    await sound(s);
  });
}

test('R8: 70,000 renders that only make new closures send nothing and keep nothing; the newest runs', async () => {
  const s = await open('lab.mjs?scene=closures');
  const used = async () => {
    await s.app('renders', 10_000);
    return s.app('heap');
  };
  const heaps = [await used()];
  const [mark, held] = [await s.app('mark'), await s.app('held')];
  for (let i = 0; i < 6; i++) heaps.push(await used());
  assert.equal(await s.app('mark'), mark, 'batches');
  assert.deepEqual(await s.app('held'), held);
  // V8 frees code and makes it again, so one round says little: all of them together.
  const grown = (heaps.at(-1) - heaps[0]) / 60_000;
  // JavaScriptCore keeps more between two collections.
  console.log(`     the heap grew by ${grown.toFixed(1)} bytes per render (${heaps.map((h) => (h / 1e6).toFixed(1)).join(', ')} MB)`);
  assert.ok(grown < 20, `${grown} bytes per render`);
  await s.act(click('Which'));
  assert.deepEqual(await s.app('log'), ['render 70000']);
  await sound(s);
});
