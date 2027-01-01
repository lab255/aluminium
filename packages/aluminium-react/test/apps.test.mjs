// Three apps against their `ui.*` twins, on the real core: the first frame and
// each turn show the same widgets; a turn is one batch.
import { assert, click, labelled, open, queued, shown, sound, test, TWICE, type, widgets } from './kit.mjs';

const pair = async (name) => [await open(`${name}.mjs`), await open(`${name}.ui.mjs`)];

/** `f` on both, and they show the same; React's took one batch. */
async function both([a, b], f) {
  const mark = await a.app('mark');
  await f(a);
  const sent = await a.app('since', mark);
  await f(b);
  assert.deepEqual(shown(a), shown(b));
  return sent;
}

for (const name of ['counter', 'editor', 'form']) {
  test(`7: ${name}: the first frame is whole, in one batch, and is its twin's`, async () => {
    const [a, b] = await pair(name);
    assert.equal(await a.app('mark'), 1);
    assert.deepEqual(shown(a), shown(b));
    await sound(a);
  });
}

test('2, 7: counter: queued clicks each count once, in one batch', async () => {
  const s = await pair('counter');
  assert.equal((await both(s, (x) => x.act(click('+1')))).length, 1);
  const plus = click('+1');
  assert.equal((await both(s, (x) => queued(x, [plus, plus, plus]))).length, 1);
  assert.equal((await both(s, (x) => queued(x, [plus, plus], { asOne: false }))).length, 2, 'one per batch of events');
  assert.ok(widgets(s[0]).some((w) => w.text === 'Count: 6'));
  assert.equal((await s[0].app('log')).filter((l) => l === 'call').length, 6);
  await sound(s[0]);
});

test('1, 2, 7: editor: typing, order, replacement; what is typed is of the record it was typed for', async () => {
  const s = await pair('editor');
  assert.equal((await both(s, (x) => x.act(type('Name b', 'B')))).length, 1);
  assert.equal((await both(s, (x) => queued(x, [type('Name a', 'A'), type('Name a', 'AA'), type('Name c', 'C')]))).length, 1);
  const ids = widgets(s[0]).filter((w) => w.kind === 'TextInput').map((w) => [w.a11yLabel, w.id]);
  // Reordered with an edit on its way: the widget is the record's, and so is the text.
  assert.equal((await both(s, (x) => queued(x, [type('Name d', 'D'), () => x.app('show', [['d'], ['c'], ['b'], ['a']])]))).length, 2);
  for (const [label, id] of ids) assert.equal(labelled(s[0], label).id, id, 'a widget goes with its key');
  // c is replaced by x while the user types in c: that is for nothing.
  await both(s, (x) => queued(x, [type('Name c', 'late'), () => x.app('show', [['d'], ['x'], ['b'], ['a']])]));
  const state = [['d', 'D'], ['x', 'text x'], ['b', 'B'], ['a', 'AA']];
  for (const x of s) assert.deepEqual((await x.app('state')).map((r) => [r.id, r.text]), state);
  assert.deepEqual((await s[0].app('log')).slice(-2 * TWICE), ['-c', '+x', '-x', '+x'].slice(0, 2 * TWICE), 'StrictMode sets up twice');
  await sound(s[0]);
});

const USER = {
  Checkbox: (id, label) => ({ cmd: 'toggle', label }),
  Switch: (id) => ({ cmd: 'flip', id }),
  Select: (id) => ({ cmd: 'select', id, index: 2 }),
  Slider: (id) => ({ cmd: 'slide', id, value: 80 }),
};
const READ = { Checkbox: 'checked', Switch: 'checked', Select: 'selected', Slider: 'value' };
const AFTER = { Checkbox: [false, true], Switch: [false, true], Select: [2, 0], Slider: [80, 50] };
const FIRST = { Checkbox: true, Switch: true, Select: 1, Slider: 30 };

for (const kind of Object.keys(USER)) {
  test(`5, 7: form: ${kind} shows what the state says`, async () => {
    const s = await pair('form');
    for (const way of ['takes', 'refuses', 'changes', 'fixed', 'free']) {
      const label = `${kind} ${way}`;
      const act = (x) => x.act(USER[kind](labelled(x, label).id, label));
      const [took, changed] = AFTER[kind];
      const want = { takes: took, refuses: FIRST[kind], changes: changed, fixed: FIRST[kind], free: took }[way];
      const sent = await both(s, act);
      assert.equal(sent.length, way === 'free' ? 0 : 1, label); // nothing answers what is left to itself
      assert.equal(labelled(s[0], label)[READ[kind]], want, label);
      assert.equal((await s[0].app('state'))[label], want, label);
      // Another render, for another reason, changes none of it.
      await both(s, (x) => x.app('again'));
      assert.equal(labelled(s[0], label)[READ[kind]], want, label);
      // And twice before the app answers: the last counts.
      await both(s, (x) => queued(x, [USER[kind](labelled(x, label).id, label), USER[kind](labelled(x, label).id, label)]));
      assert.equal(labelled(s[0], label)[READ[kind]], (await s[0].app('state'))[label], label);
    }
    await sound(s[0]);
  });
}
