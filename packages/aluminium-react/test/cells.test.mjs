// `CellGrid`: a program writes in it through its ref, so a frame costs no render.
import { isDeepStrictEqual } from 'node:util';
import { assert, growth, HOST, open, queued, sound, test, texts, TWICE, until, widgets } from './kit.mjs';

const at = (props = {}, more = '') => open(`cells.mjs?props=${encodeURIComponent(JSON.stringify(props))}${more}`);
const cells = (s) => s.command({ cmd: 'cells' });
const rows = (s) => cells(s).rows;
/** What is in it, and how much above that. */
const screen = (s) => ({ rows: rows(s), top: cells(s).top });
/** The UI has drawn a frame. */
const drawn = (s, times = 1) => (times === 0 ? undefined : s.act({ cmd: 'timers', ms: 16 }).then(() => drawn(s, times - 1)));
const typed = (text) => ({ cmd: 'typeCells', text });
const node = (s) => widgets(s).find((w) => w.a11yLabel === 'Terminal')?.id;
const did = async (s) => {
  const log = await s.app('log');
  await s.app('clearLog');
  // What it says of its focus and its size, only where a test asks for it.
  return log.filter((l, i) => !/^(in|out|input .*"focus".*|size .*)$/.test(l) && !(/^on/.test(l) && /^(input .*"focus"|size )/.test(log[i + 1] ?? '')));
};
const sent = async (s, f) => {
  const mark = await s.app('mark');
  await f();
  return s.app('since', mark);
};
const names = (batches) => batches.map((ops) => ops.map((op) => Object.keys(op)[0]));
/** The batches without the numbers of the nodes. */
const plain = (batches) => batches.map((ops) => ops.map((op) => JSON.stringify(op).replace(/"(id|child|parent)":\d+/g, '"$1":0')));
const clear = async (s) => {
  await s.act({ cmd: 'contextMenu', label: 'Terminal' });
  return { cmd: 'choose', path: ['Clear'] };
};

const STEPS = {
  'the user types': (s) => s.act(typed('ls')),
  'its echo is drawn': (s) => drawn(s),
  'the program prints': (s) => s.app('print', 'one', 'two'),
  'and that is drawn': (s) => drawn(s),
  'it prints faster than the screen shows': (s) => s.app('flood', 1000),
  'one frame of it is drawn': (s) => drawn(s, 2),
  'the user clears it': async (s) => s.act(await clear(s)),
  'its whole screen comes': (s) => drawn(s, 2),
  // Not two steps: it is written again by itself, with the frame or before it.
  'the text is larger, and it is written again': (s) => s.app('set', { fontSize: 20 }).then(() => drawn(s, 2)),
  'another name': (s) => s.app('set', { label: 'Terminal 2' }),
  'and back': (s) => s.app('set', { label: 'Terminal' }),
  'the window is another size': (s) => s.act({ cmd: 'resize', window: 1, width: 250, height: 200 }),
  'the program answers that': (s) => drawn(s, 2),
  'it goes': (s) => s.app('set', { shown: false }),
  'the program prints to nobody': (s) => s.app('print', 'three'),
  'it is back': (s) => s.app('set', { shown: true }),
  'and has what the program has': (s) => drawn(s, 2),
};
/** Whether both have the same `what` at a step, and if not, all that each has: it may
 *  not happen again. (The steps are always the same ones: there is no seed.) */
function both(step, what, react, twin) {
  if (isDeepStrictEqual(react, twin)) return;
  const n = Object.keys(STEPS).indexOf(step) + 1;
  assert.fail(`${HOST}, step ${n} of ${Object.keys(STEPS).length}, '${step}': ${what}\n  React: ${JSON.stringify(react)}\n  twin:  ${JSON.stringify(twin)}`);
}
test('it shows what its twin does, and sends the same, at every step', async () => {
  const [react, twin] = [await at({ fontSize: 13 }), await at({ fontSize: 13 }, '&with=ui')];
  const seen = (s) => (node(s) === undefined ? null : cells(s));
  const first = async (s) => plain([(await s.app('since', 0)).flat().filter((op, _, ops) => Object.values(op)[0].id === ops.find((o) => o.CreateNode?.kind === 'CellGrid').CreateNode.id)])[0].sort();
  both('at first', 'what is sent', await first(react), await first(twin));
  assert.ok((await first(react)).length >= 5);
  both('at first', 'what is shown', seen(react), seen(twin));
  for (const [name, step] of Object.entries(STEPS)) {
    const [mine, its] = [await sent(react, () => step(react)), await sent(twin, () => step(twin))];
    // One makes a node before it writes to it, the other puts it in first: the order is each one's own.
    const same = (batches) => {
      if (['it goes', 'it is back'].includes(name)) return names(batches).flat().filter((n) => n !== 'Batch').sort();
      const ops = plain(batches).map((ops) => ops.slice(1));
      return name.startsWith('the text is larger') ? ops.flat() : ops;
    };
    both(name, 'what is sent', same(mine), same(its));
    both(name, 'what is shown', seen(react), seen(twin));
    both(name, 'what the app heard', await did(react), await did(twin));
  }
  assert.deepEqual(rows(react).filter(Boolean), await react.app('screen'));
  await sound(react);
  await sound(twin);
});

// ---------------------------------------------------------------------------
// Frames.

test('a frame costs no render: 10,000 writes are one op for each frame that is drawn', async () => {
  const s = await at();
  await drawn(s, 2);
  const renders = await s.app('rendered');
  const batches = await sent(s, async () => {
    for (let i = 0; i < 10; i++) {
      await s.app('write', 1000);
      await drawn(s);
    }
  });
  assert.equal(batches.flat().filter((op) => op.UpdateCells).length, 10);
  assert.equal(await s.app('rendered'), renders);
  assert.equal(rows(s)[2], '999');
  await sound(s);
});

test('a drawing that asks for the next one has one at each frame, and ends with the grid', async () => {
  const s = await at();
  await drawn(s, 2);
  await s.app('loop');
  const from = await s.app('drawn');
  await drawn(s, 5);
  assert.equal(await s.app('drawn'), from + 5);
  await s.app('set', { shown: false });
  const last = await s.app('drawn');
  await drawn(s, 3);
  assert.equal(await s.app('drawn'), last);
  await s.app('set', { shown: true });
  await drawn(s, 3);
  assert.equal(await s.app('drawn'), last, 'another grid is not asked of');
  await sound(s);
});

for (const strict of ['', '&strict']) {
  test(`what an effect writes is in the first frame${strict && ', in StrictMode of both'}`, async () => {
    const s = await at({ columns: 20, rows: 3, effect: 'fixed', sizes: false }, strict);
    assert.ok(names(await s.app('since', 0))[0].includes('UpdateCells'));
    assert.deepEqual(rows(s).filter(Boolean), [`mount ${strict ? TWICE : 1}`]);
    // And in one that comes later.
    await s.app('set', { shown: false });
    await s.app('set', { shown: true });
    assert.deepEqual(rows(s).filter(Boolean), [`mount ${strict ? 2 * TWICE : 2}`]);
    await sound(s);
  });
}

test('in a dialog, whose nodes come later than the ref: what is written waits for it', async () => {
  const s = await at({ dialog: true, columns: 20, rows: 3, effect: 'fixed', sizes: false });
  await until(s, () => node(s) !== undefined, 'the dialog');
  await drawn(s, 2);
  assert.deepEqual(rows(s).filter(Boolean), ['mount 1']);
  await sound(s);
});

test('StrictMode: one grid, whose program is that of its twin', async () => {
  const s = await at({}, '&strict');
  await drawn(s, 2);
  assert.deepEqual((await s.app('since', 0)).flat().filter((op) => op.CreateNode?.kind === 'CellGrid').length, 1);
  assert.deepEqual(rows(s).filter(Boolean), ['$ make', 'ok']);
  await s.act(typed('x'));
  await s.app('print', 'one');
  await drawn(s, 2);
  assert.deepEqual(rows(s).filter(Boolean), ['$ make', 'ok', 'one', 'x']);
  await sound(s);
});

// ---------------------------------------------------------------------------
// Props.

test('a render that changes nothing sends nothing, and the newest handlers run', async () => {
  const s = await at();
  await drawn(s, 2);
  await did(s);
  assert.deepEqual(await sent(s, () => s.app('again')), []);
  assert.deepEqual(await sent(s, () => s.app('again')), []);
  await s.act(typed('x'));
  assert.deepEqual(await did(s), ['onInput of render 2', 'input {"type":"text","text":"x"}']);
  await sound(s);
});

for (const ref of ['none', 'given']) {
  test(`it takes keys while it has an onInput, from whenever on: ref ${ref}`, async () => {
    const s = await at({ type: false, ref });
    await drawn(s, 2);
    if (ref === 'given') await s.app('roll', 30);
    await drawn(s, 2);
    const [shown, mark] = [screen(s), await s.app('mark')];
    assert.equal(shown.top, ref === 'given' ? 30 : 0);
    assert.equal(cells(s).input, false);
    await did(s);
    await s.app('set', { type: true });
    assert.equal(cells(s).input, true);
    await s.act(typed('x'));
    assert.deepEqual(await did(s), ['input {"type":"text","text":"x"}']);
    await s.app('set', { type: false });
    assert.equal(cells(s).input, false);
    await s.app('set', { type: true });
    assert.equal(cells(s).input, true);
    await s.app('set', { mode: 'readOnly' });
    assert.equal(cells(s).input, false);
    // The same grid, with what is in it.
    assert.ok(!names(await s.app('since', mark)).flat().includes('CreateNode'));
    assert.deepEqual(screen(s), shown);
    await sound(s);
  });
}

test('the menu: the grid\'s own, none, the app\'s', async () => {
  const s = await at();
  const menu = async () => (await s.act({ cmd: 'contextMenu', label: 'Terminal' }))?.items.map((i) => i?.title);
  const own = await menu();
  assert.ok(own.includes('Clear'));
  await s.act({ cmd: 'dismiss' });
  await s.app('set', { menu: false });
  assert.equal(await menu(), undefined);
  await s.app('set', { menu: true });
  assert.deepEqual(await menu(), ['Mine']);
  await did(s);
  await s.act({ cmd: 'choose', path: ['Mine'] });
  assert.deepEqual(await did(s), ['mine']);
  await s.app('set', { menu: undefined });
  assert.deepEqual(await menu(), own);
  await sound(s);
});

test('a wrong prop throws while React renders, and nothing is sent of it', async () => {
  const s = await at({ shown: false });
  for (const [wrong, says] of [[{ history: 'x' }, /history/], [{ colums: 80 }, /no prop 'colums'/], [{ mode: 'raw' }, /mode/], [{ children: 'x' }, /takes no children/]]) {
    await s.app('set', { shown: true, gridKey: JSON.stringify(wrong), ...wrong });
    assert.match(texts(s).find((t) => t.startsWith('caught')) ?? 'nothing was caught', says);
    await s.app('set', { shown: false, ...Object.fromEntries(Object.keys(wrong).map((name) => [name, undefined])) });
  }
});

// ---------------------------------------------------------------------------
// Late events, and what is hidden or gone.

test('what is typed before the app hears of a render goes to the newest handler; to none, once that or the grid is gone', async () => {
  const s = await at();
  await drawn(s, 2);
  await did(s);
  await queued(s, [typed('a'), () => s.app('again')]);
  assert.deepEqual(await did(s), ['onInput of render 1', 'input {"type":"text","text":"a"}']);
  await queued(s, [typed('b'), () => s.app('set', { type: false })]);
  assert.deepEqual(await did(s), []);
  await s.app('set', { type: true });
  await queued(s, [typed('c'), () => s.app('set', { gridKey: 'other' })]);
  assert.deepEqual(await did(s), [], 'the other grid has had no input');
  await drawn(s, 2);
  assert.deepEqual(rows(s).filter(Boolean), ['$ make', 'ok']);
  await sound(s);
});

test('Clear while a part of a frame is on its way: both screens are the same after the program\'s whole one', async () => {
  const s = await at();
  await drawn(s, 2);
  const chosen = await clear(s);
  await queued(s, [chosen, () => s.app('print', 'late')]);
  await drawn(s, 2);
  assert.deepEqual(rows(s).filter(Boolean), await s.app('screen'));
  assert.equal(rows(s).filter(Boolean).length, 1);
  await sound(s);
});

test('Clear where the app has no onClear: what waited for the screen before it does not come', async () => {
  const s = await at({ clears: false, sizes: false });
  await s.app('write', 1);
  await drawn(s, 2);
  await s.app('write', 1); // on its way
  await s.app('write', 2); // waits
  const chosen = await clear(s);
  await s.act(chosen);
  await drawn(s, 3);
  assert.deepEqual(rows(s).filter(Boolean), []);
  await sound(s);
});

test('hidden by Activity it keeps its screen and its history', async () => {
  const s = await at();
  await drawn(s, 2);
  await s.app('print', 'one');
  await s.app('roll', 30);
  await drawn(s, 2);
  const [id, before] = [node(s), cells(s)];
  assert.equal(before.top, 30);
  await s.app('set', { visible: false });
  assert.ok(widgets(s).find((w) => w.id === id).hidden);
  assert.equal(await s.app('has'), false, 'React takes the ref back');
  await s.app('set', { visible: true });
  assert.equal(await s.app('has'), true);
  await drawn(s, 2);
  assert.deepEqual([node(s), cells(s)], [id, before]);
  await s.app('print', 'two');
  await drawn(s, 2);
  assert.match(rows(s)[3], /^two/);
  await sound(s);
});

test('a late write through the handle of a grid that is gone does nothing and keeps nothing', async () => {
  const s = await at();
  await s.app('set', { gridKey: 'other' });
  await s.app('goWaiting');
  await s.app('again');
  const mark = await s.app('mark');
  assert.deepEqual(await s.app('late'), [2, 0], 'handles, and the frames that they keep');
  assert.deepEqual(await s.app('since', mark), []);
  await sound(s);
});

// ---------------------------------------------------------------------------
// Refused ops.

for (const how of ['named', 'strange', 'nameless']) {
  test(`each op of a grid that comes is lost, ${how}: it is there, with the program's screen, and draws on`, async () => {
    const play = async (index) => {
      const s = await at({ shown: false });
      const mark = await s.app('mark');
      if (index !== null) await s.app('inject', 0, index, 1, how);
      await s.app('set', { shown: true });
      const count = (await s.app('since', mark))[0].length;
      await drawn(s, 3);
      await s.app('print', 'one');
      await drawn(s, 3);
      const seen = [cells(s), widgets(s).map(({ id, parent, ...w }) => w)];
      await s.act(typed('ls'));
      await drawn(s, 2);
      seen.push(rows(s));
      await sound(s);
      await s.close();
      return { count, seen };
    };
    const good = await play(null);
    assert.deepEqual(good.seen[0].rows.filter(Boolean), ['$ make', 'ok', 'one']);
    for (let i = 1; i < good.count; i++) assert.deepEqual((await play(i)).seen, good.seen, `op ${i} of ${good.count}`);
    console.log(`     ${good.count} ops`);
  });
}

test('a frame is lost: the app hears of it, and the next ones are drawn in the same grid', async () => {
  const s = await at();
  await drawn(s, 2);
  const id = node(s);
  await s.app('lose', '"UpdateCells"', 'named', 1);
  await s.app('print', 'lost');
  assert.equal((await s.app('reported')).length, 1);
  await drawn(s, 2);
  await s.app('print', 'one');
  await drawn(s, 2);
  assert.deepEqual([node(s), rows(s).slice(0, 4)], [id, ['$ make', 'ok', '', 'one']]);
  await sound(s);
});

test('a grid that is made anew: a drawing that asks for each next frame goes on', async () => {
  const s = await at();
  await drawn(s, 2);
  await s.app('loop');
  await drawn(s, 2);
  const id = node(s);
  await s.app('lose', '"label"', 'nameless', 1);
  await s.app('set', { label: 'Terminal 2' });
  assert.notEqual(widgets(s).find((w) => w.a11yLabel === 'Terminal 2').id, id);
  await drawn(s, 2);
  const from = await s.app('drawn');
  await drawn(s, 4);
  assert.equal(await s.app('drawn'), from + 4);
  await s.app('stop');
  await drawn(s, 3);
  assert.deepEqual(rows(s).filter(Boolean), ['$ make', 'ok', `frame ${await s.app('drawn')}`]);
  await sound(s);
});

for (const how of ['named', 'nameless']) {
  test(`a grid of a fixed size that is made anew tells the app its size, once, ${how}`, async () => {
    const s = await at({ columns: 20, rows: 3 });
    await s.app('print', 'one');
    await drawn(s, 2);
    assert.deepEqual((await s.app('log')).filter((l) => l.startsWith('size')), [], 'not at first');
    // By name it is the very op that makes it.
    await s.app('set', { shown: false });
    await s.app('lose', how === 'named' ? '"CreateNode"' : '"SetStyle"', how, 1);
    await s.app('set', { shown: true });
    await drawn(s, 2);
    assert.deepEqual((await s.app('log')).filter((l) => l.startsWith('size')), ['size 20 by 3']);
    assert.deepEqual(rows(s).filter(Boolean), ['$ make', 'ok', 'one']);
    await s.app('again');
    await s.app('set', { label: 'Terminal 2' });
    assert.equal((await s.app('log')).filter((l) => l.startsWith('size')).length, 1);
    await sound(s);
  });
}

// ---------------------------------------------------------------------------
// The soak.

test('4,800 grids that come and go, and 160,000 writes in 1,600 frames, keep nothing', async () => {
  const [ROUNDS, GRIDS] = [8, 300];
  const s = await at();
  await drawn(s, 2);
  const round = async () => {
    for (let i = 0; i < 100; i++) {
      await s.app('write', 100);
      await drawn(s);
    }
    await s.app('comeAndGo', GRIDS);
    await s.app('set', { shown: true });
    await drawn(s, 2);
    await s.app('clearLog');
    await s.app('forgetSent');
    s.command({ cmd: 'flush' });
    return s.app('heap');
  };
  // The engine has its own to settle first.
  for (let i = 0; i < ROUNDS; i++) await round();
  const [held, count] = [await s.app('held'), widgets(s).length];
  const heaps = [];
  for (let i = 0; i < ROUNDS; i++) heaps.push(await round());
  assert.deepEqual(await s.app('held'), held);
  assert.equal(widgets(s).length, count);
  // JavaScriptCore's goes up and down by a megabyte, in one round or another.
  const grown = growth(heaps) / GRIDS;
  console.log(`     the heap grew by ${grown.toFixed(0)} bytes for a grid in the median round (${heaps.map((h) => (h / 1e6).toFixed(1)).join(', ')} MB)`);
  assert.ok(grown < 500, `${grown} bytes`);
  await sound(s);
});
