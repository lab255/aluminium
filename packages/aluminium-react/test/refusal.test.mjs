// An op that the core refuses, at every place of a batch. The core
// shows what React committed, has the nodes that the renderer has, and the next event
// acts on that. Compared with a session where nothing was refused.
import { assert, labelled, open, queued, shown, sound, test, widgets } from './kit.mjs';

const SCENES = {
  'counter, a click': { app: 'counter.mjs', turn: (s) => s.act({ cmd: 'click', label: '+1' }), next: (s) => s.act({ cmd: 'click', label: '+1' }) },
  'editor, an edit, a new order and a replacement': {
    app: 'editor.mjs',
    turn: (s) => s.app('show', [['d'], ['x'], ['b', 'B'], ['a']]),
    next: (s) => s.act({ cmd: 'type', label: 'Name x', text: 'typed after' }),
    state: true,
  },
  'form, a value that the app changes': {
    app: 'form.mjs',
    turn: (s) => queued(s, [{ cmd: 'slide', id: labelled(s, 'Slider changes').id, value: 80 }, { cmd: 'select', id: labelled(s, 'Select refuses').id, index: 2 }, { cmd: 'toggle', label: 'Checkbox fixed' }, { cmd: 'flip', id: labelled(s, 'Switch free').id }]),
    next: (s) => s.act({ cmd: 'slide', id: labelled(s, 'Slider takes').id, value: 70 }),
    state: true,
  },
  'two records, creates, inserts, moves, removes, props set and unset': {
    app: 'lab.mjs?scene=mixed',
    turn: (s) => s.app('turn'),
    next: (s) => s.act({ cmd: 'click', label: '+b' }),
    state: true,
  },
  'the same back': {
    app: 'lab.mjs?scene=mixed',
    before: (s) => s.app('turn'),
    turn: (s) => s.app('turn'),
    next: (s) => s.act({ cmd: 'click', label: '+a' }),
    state: true,
  },
};

async function play(scene, at) {
  const s = await open(scene.app);
  await scene.before?.(s);
  const mark = await s.app('mark');
  if (at !== null) await s.app('inject', 0, at);
  await scene.turn(s);
  const after = shown(s);
  const refused = await s.app('injected');
  const size = at === null ? (await s.app('since', mark))[0].length : refused?.length;
  assert.equal((await s.app('refusals')).length, at === null ? 0 : 1);
  const nodes = await s.app('audit');
  await scene.next(s);
  const result = { size, after, nodes, next: shown(s), state: scene.state ? await s.app('state') : null, told: await s.app('told') };
  await sound(s);
  await s.close();
  return result;
}

for (const [name, scene] of Object.entries(SCENES)) {
  test(`6, R5: ${name}: refused at every position`, async () => {
    const good = await play(scene, null);
    console.log(`     ${name}: ${good.size} ops, refused at ${good.size + 1} places`);
    const wrong = [];
    for (let at = 0; at <= good.size; at++) {
      const bad = await play(scene, at);
      for (const what of ['after', 'nodes', 'next', 'state', 'told']) {
        try {
          assert.deepEqual(bad[what], good[what]);
        } catch (e) {
          wrong.push(`refused at ${at} of ${good.size}, ${what}: ${e.message}`);
        }
      }
    }
    assert.deepEqual(wrong, []);
  });
}

test('6: the app goes on before it hears of the refusal: the batches after it arrive', async () => {
  const run = async (at) => {
    const s = await open('lab.mjs?scene=mixed');
    if (at !== null) await s.app('inject', 0, at);
    await s.app('turns', 3);
    const seen = [shown(s), await s.app('state')];
    const refusals = (await s.app('refusals')).length;
    await sound(s);
    await s.close();
    return { seen, refusals };
  };
  const good = await run(null);
  for (let at = 0; at < 24; at += 2) {
    const bad = await run(at);
    assert.deepEqual(bad.seen, good.seen, `refused at ${at}`);
    assert.equal(bad.refusals, 1, 'no later one is refused for it');
  }
});

test('6: an op of a turn does not arrive, whichever it is: the app goes on, and what it shows goes with it', async () => {
  const clean = await open('lab.mjs?scene=mixed');
  const mark = await clean.app('mark');
  await clean.app('turn');
  const size = (await clean.app('since', mark))[0].length;
  await clean.app('unmount');
  const empty = (await clean.app('audit')).here; // what the window itself has
  await clean.close();
  assert.ok(size >= 16, String(size));
  for (let at = 0; at < size; at++) {
    const s = await open('lab.mjs?scene=mixed');
    await s.app('inject', 0, at, 1, true);
    await s.app('turn');
    assert.ok((await s.app('refusals')).length >= 1, `the app hears of ${at}`);
    await s.app('turns', 2);
    const { a, b, order } = await s.app('state');
    assert.deepEqual([a, b, order.length], [3, 3, 3]);
    await s.app('unmount');
    assert.deepEqual(widgets(s), [], `after ${at} was lost`);
    const { here, lost, leaked } = await s.app('audit');
    assert.deepEqual([here, lost, leaked], [empty, [], []], `after ${at} was lost`);
    await s.close();
  }
});

test('6: what the user has typed, the caret and the focus stay at a refusal', async () => {
  const s = await open('lab.mjs?scene=mixed');
  await s.act({ cmd: 'focus', label: 'x' });
  await s.act({ cmd: 'type', label: 'x', text: 'typed by the user' });
  await s.act({ cmd: 'caret', label: 'x', start: 5 });
  await s.act({ cmd: 'toggle', label: 'free' });
  const before = s.command({ cmd: 'editing' });
  const id = labelled(s, 'x').id;
  await s.app('inject', 0, 0);
  await s.act({ cmd: 'click', label: '+a' });
  assert.equal((await s.app('refusals')).length, 1);
  assert.deepEqual(s.command({ cmd: 'editing' }), before);
  assert.equal(labelled(s, 'x').id, id, 'the same widget');
  assert.equal(widgets(s).find((w) => w.text === 'free').checked, false, 'left to itself, and off');
  await sound(s);
});

test('6: a close beside a refused op still closes the window', async () => {
  const s = await open('lab.mjs?scene=mixed&second');
  await s.app('inject', 0, 0);
  await s.act({ cmd: 'close', window: 2 });
  assert.deepEqual(s.command({ cmd: 'dump' }).windows.map((w) => w.id), [1]);
  await sound(s);
});

for (const how of ['refused', 'unreadable']) {
  for (const key of ['', '&keyed']) {
    test(`choices that do not arrive (${how}${key && ', with a key'}): no choice is made in them, and the next record is right`, async () => {
      const s = await open(`lab.mjs?scene=choices${key}`);
      const select = () => labelled(s, 'Choice');
      const choose = (index) => s.act({ cmd: 'select', id: select().id, index });
      await choose(1);
      await s.app('spoil', 'items', how);
      await s.app('show', 'b');
      assert.ok((await s.app('refusals')).length > 0, 'the app hears of it');
      const { items, enabled } = select();
      assert.deepEqual(items ?? [], key ? [] : ['a one', 'a two', 'a three'], 'as it was');
      assert.equal(enabled, false);
      if (!key) await choose(2);
      assert.deepEqual(await s.app('log'), ['a 1'], 'b was not on the screen');
      await s.app('spoil', null);
      await s.app('show', 'c');
      assert.deepEqual([select().items, select().selected, select().enabled], [['c one', 'c two', 'c three'], 0, true]);
      await choose(2);
      assert.deepEqual(await s.app('log'), ['a 1', 'c 2']);
      const { lost, leaked } = await s.app('audit');
      assert.deepEqual([lost, leaked], [[], []]);
    });

    test(`choices that do not arrive once (${how}${key && ', with a key'}): they are sent again at once`, async () => {
      const s = await open(`lab.mjs?scene=choices${key}`);
      await s.app('spoil', 'items', how, 1);
      await s.app('show', 'b');
      assert.equal((await s.app('refusals')).length, 1);
      const { id, items, selected, enabled } = labelled(s, 'Choice');
      assert.deepEqual([items, selected, enabled], [['b one', 'b two', 'b three'], 0, true]);
      await s.act({ cmd: 'select', id, index: 2 });
      assert.deepEqual(await s.app('log'), ['b 2']);
      const { lost, leaked } = await s.app('audit');
      assert.deepEqual([lost, leaked], [[], []]);
    });
  }
}

test('a choice on its way among other items is for nothing', async () => {
  const s = await open('lab.mjs?scene=choices');
  await queued(s, [{ cmd: 'select', id: labelled(s, 'Choice').id, index: 2 }, () => s.app('show', 'b')]);
  assert.deepEqual(await s.app('log'), []);
  assert.equal(labelled(s, 'Choice').selected, 0);
  await sound(s);
});
