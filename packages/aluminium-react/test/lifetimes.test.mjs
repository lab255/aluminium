// Suspense, errors, what is refused before the core hears of it, and what is held after teardown.
import { assert, labelled, open, shown, sound, test, texts, TWICE, until, widgets } from './kit.mjs';

test('4: nothing is held after teardown, in the binding or in the core', async () => {
  for (const app of ['counter.mjs', 'editor.mjs', 'form.mjs', 'lab.mjs?scene=mixed']) {
    const s = await open(app);
    if (app.startsWith('lab')) for (let i = 0; i < 5; i++) await s.app('turn');
    await s.app('unmount');
    assert.deepEqual(widgets(s), []);
    assert.deepEqual(await s.app('audit'), { here: 1, lost: [], leaked: [] }, 'what the window itself has');
    const held = await s.app('held');
    assert.deepEqual([held.nodes, held.scopes, held.callbacks], [1, 1, 0]);
    assert.deepEqual((await s.close()).held, { nodes: 0, alerts: 0, windows: 0, callbacks: 0, cells: 0, scopes: 0 });
  }
});

test('4: an effect\'s clean-up runs when the app ends', async () => {
  const s = await open('lab.mjs?scene=effects');
  const twice = ['+inner', '+app', '-app', '-inner', '+inner', '+app'].slice(0, TWICE === 2 ? 6 : 2); // StrictMode
  assert.deepEqual((await s.app('log')).sort(), [...twice].sort());
  await s.app('clearLog');
  const { held, log } = await s.close();
  assert.equal(held.nodes, 0);
  assert.deepEqual(log.sort(), ['-app', '-inner']);
});

test('a clock that nobody stopped ticks on after the end, and that is not an error', async () => {
  const s = await open('late-clock.mjs');
  await until(s, () => !texts(s).includes('at 0'), 'the clock to tick');
  assert.equal(await s.act({ cmd: 'quit' }), true);
  await new Promise((done) => setTimeout(done, 50));
  assert.equal(s.errors, 0);
  await s.close();
  assert.equal(s.errors, 0);
});

test('Suspense hides what is shown, a bare text too, and shows it again with the user\'s part of it', async () => {
  const s = await open('lab.mjs?scene=suspense');
  await s.act({ cmd: 'type', label: 'Draft', text: 'the user\'s' });
  const before = shown(s);
  const { id } = labelled(s, 'Draft');
  await s.app('suspend');
  const visible = widgets(s).filter((w) => !w.hidden).map((w) => w.text).filter(Boolean);
  // A Field has no `hidden`: its label stays.
  assert.deepEqual(visible.sort(), ['Named', 'outside', 'waiting…']);
  await s.app('resolve', 'then');
  await until(s, () => texts(s).includes('words then'), 'the text it waited for');
  assert.equal(labelled(s, 'Draft').id, id);
  assert.deepEqual(shown(s), before.map((w) => w.replace('words now', 'words then')).sort());
  await sound(s, [['warn', '<Field> cannot be hidden: Suspense and Activity hide what is in it, and what it shows itself stays']]);
});

test('3, 4: what it waited for comes after it has gone: nothing happens', async () => {
  const s = await open('lab.mjs?scene=suspense');
  await s.app('suspend');
  await s.app('leave');
  const mark = await s.app('mark');
  await s.app('resolve', 'late');
  await new Promise((r) => setTimeout(r, 400)); // React holds a reveal for up to 300 ms
  assert.equal(await s.app('mark'), mark);
  assert.deepEqual(widgets(s), []);
  assert.equal((await s.app('audit')).here, 1);
});

test('an error while rendering shows the boundary, and what was in it has ended', async () => {
  const s = await open('lab.mjs?scene=boundary');
  await s.app('clearLog');
  await s.app('fail');
  assert.deepEqual(texts(s), ['outside', 'caught: from render']);
  assert.deepEqual(await s.app('log'), ['-in']);
  await sound(s, [['error', 'from render']]);
});

const REFUSED = {
  child: '<Button> takes no children',
  prop: "<Button> has no prop 'onClick': did you mean 'onInvoke'?",
  text: '<Slider> takes no children',
  slot: "<StatusBar> has no prop 'middle'",
  fraction: '<Select> selected must be a whole number, got 0.5',
  second: '<Inset> shows one view as its content, got 2: put them in a VStack',
  commit: 'at the commit',
};
for (const [what, message] of Object.entries(REFUSED)) {
  test(`5, 4: ${what}: refused before the core hears of it; the boundary shows it and no node is left`, async () => {
    const s = await open('lab.mjs?scene=invalid');
    await s.app('show', what);
    assert.deepEqual(texts(s), ['outside', `caught: ${message}`]);
    assert.equal((await s.app('refusals')).length, 0);
    await sound(s, (await s.app('told')).filter(([kind, m]) => kind === 'error' && m === message));
    assert.equal((await s.app('audit')).here, 1 + 3);
  });
}

test('the slots of a kind with several', async () => {
  const s = await open('lab.mjs?scene=slots');
  const row = () => widgets(s).filter((w) => w.text).sort((a, b) => a.frame[0] - b.frame[0]).map((w) => w.text);
  assert.deepEqual(row(), ['left 0', 'right 0']);
  await s.app('next');
  assert.deepEqual(row(), ['left 1', 'more', 'right 1']);
  await s.app('next');
  assert.deepEqual(row(), ['left 2']);
  await s.app('next');
  assert.deepEqual(row(), ['left 3', 'right 3']);
  await sound(s);
});

test('Activity hides and shows with its effects ended and started; a ViewTransition changes what is shown', async () => {
  for (const what of ['activity', 'view', 'view&swap']) {
    const s = await open(`lab.mjs?scene=newer&what=${what}`);
    await s.app('clearLog');
    for (const n of [1, 2, 3]) {
      await s.app('next');
      const hidden = what === 'activity' && n % 2 === 1;
      const say = `${what} ${n}`;
      await until(s, () => widgets(s).some((w) => w.text === `inside ${n}` && w.hidden === hidden), say);
      if (what === 'activity') assert.equal((await s.app('log')).at(-1), hidden ? '-in' : '+in', say);
    }
    await sound(s);
    await s.close();
  }
});

test('a ref of a fragment is refused in words', async () => {
  const s = await open('lab.mjs?scene=newer&what=fragment');
  assert.equal(s.errors, TWICE); // StrictMode sets refs twice
  assert.deepEqual(widgets(s), [], 'as React does with an error that no boundary takes');
});
