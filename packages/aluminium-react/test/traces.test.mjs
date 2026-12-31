// What reaches which component, and when: late events, closes, renders in a row.
import { assert, click, growth, labelled, open, queued, sound, test, texts, widgets } from './kit.mjs';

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
  for (const draft of ['', '&draft', '&editor=TextArea', '&draft&editor=TextArea']) {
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

for (const [editor, of] of [['', ''], ['&editor=TextArea', ', in a text area']]) {
  test(`R3: work of an older edit that ends late is the app's newest state, and is shown${of}`, async () => {
    const s = await open(`lab.mjs?scene=stale${editor}`);
    await s.act(type('a'));
    await s.act(type('ab'));
    const mark = await s.app('mark');
    await s.app('finish', 'A');
    const [op, ...more] = (await s.app('since', mark)).flat();
    assert.deepEqual([op.SetText?.text, op.SetText?.seq, more], ['A', 2, []], 'it carries the newest edit\'s number');
    assert.equal(labelled(s, 'Field').text, 'A');
  });
}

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

/** Bytes that a render may leave behind. */
const LIMIT = 20;

test('R8: a step of the engine\'s own is no leak, and a small leak in every round is one', () => {
  const MB = 1e6;
  // From a run in CI that kept nothing: from the first to the last it is 21.7 bytes per render.
  const flat = [13.3, 13.5, 13.5, 13.5, 13.6, 13.6, 14.6].map((h) => h * MB);
  assert.ok(growth(flat) / 10_000 < LIMIT, `${growth(flat) / 10_000}`);
  for (const step of [-1, 1]) {
    for (let at = 0; at <= 7; at++) {
      const heaps = Array.from({ length: 7 }, (_, i) => 13 * MB + (i >= at ? step * MB : 0));
      assert.equal(growth(heaps), 0, `one step at ${at}`);
      const leaking = heaps.map((h, i) => h + i * 10_000 * 2 * LIMIT);
      assert.ok(growth(leaking) / 10_000 >= LIMIT, `a leak with one step at ${at}`);
    }
  }
});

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
  const grown = growth(heaps) / 10_000;
  console.log(`     the heap grew by ${grown.toFixed(1)} bytes per render (${heaps.map((h) => (h / 1e6).toFixed(1)).join(', ')} MB)`);
  assert.ok(grown < LIMIT, `${grown} bytes per render`);
  await s.act(click('Which'));
  assert.deepEqual(await s.app('log'), ['render 70000']);
  await sound(s);
});
