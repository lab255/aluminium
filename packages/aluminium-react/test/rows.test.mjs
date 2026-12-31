// `List`: rows from data, with React for the views in those on screen.
import { assert, click, open, queued, shown, sound, test, texts, until, widgets } from './kit.mjs';

const some = (n, from = 1) => Array.from({ length: n }, (_, i) => ({ id: i + from, name: `n${i + from}` }));
const FOUR = some(4);
const renamed = (items, id, name) => items.map((it) => (it.id === id ? { ...it, name } : it));
const rows = (props = {}, more = '') => open(`rows.mjs?props=${encodeURIComponent(JSON.stringify({ items: FOUR, ...props }))}${more}`);
/** What the cells show, by their words. */
const cells = (s) => texts(s).filter((t) => /: \d+$/.test(t)).sort();
/** What is on screen, whichever native cell of a row it is in. */
const seen = (s) => {
  const { widgets } = s.command({ cmd: 'dump' });
  const native = new Map(widgets.map((w) => [w.id, typeof w.parent === 'string']));
  return native.size === 0 || ![...native.values()].includes(true) ? shown(s) : widgets.map(({ id, parent, ...w }) => JSON.stringify({ ...w, in: typeof parent === 'string' ? /row: \w+\((\d+)\)/.exec(parent)[1] : Object.keys(parent) })).sort();
};
/** Whether `text` is on screen: neither it nor what it is in is hidden. */
const shows = (s, text) => {
  const all = new Map(widgets(s).map((w) => [w.id, w]));
  const hidden = (w) => w !== undefined && (w.hidden || Object.values(w.parent).some((id) => hidden(all.get(id))));
  return [...all.values()].some((w) => w.text === text && !hidden(w));
};
/** The timer with which a list hears that the core has asked for all that it wants:
 *  what is in the rows that left the screen goes then. */
const timer = (s) => s.act({ cmd: 'timers', ms: 1 });
const table = (s) => s.command({ cmd: 'table' });
const select = (s, index, modifiers) => s.act({ cmd: 'row', index, do: 'click', ...(modifiers && { modifiers }) });
/** The app's log since the last call, but for the renders and effects of cells unless they are asked for. */
const did = async (s, all = false) => {
  const log = await s.app('log');
  await s.app('clearLog');
  return all ? log : log.filter((l) => !/^(render|in|out) /.test(l));
};
/** The batches that `f` makes the app send. */
const sent = async (s, f) => {
  const mark = await s.app('mark');
  await f();
  return s.app('since', mark);
};
/** The edits of the rows in `batches`. */
const edits = (batches) => batches.flat().flatMap(({ SetRecord: r, SetCompositeProp: p }) => (r ? r.props.filter(([name]) => name === 'rows') : p?.name === 'rows' ? [['rows', p.value]] : [])).flatMap(([, v]) => v.List.map((e) => JSON.stringify(e)));

const STEPS = {
  'one item is another object': (s, now) => s.app('set', { items: renamed(now, 2, 'X') }),
  'all are, and say the same': (s, now) => s.app('set', { items: now.map((it) => ({ ...it })) }),
  'the last goes first': (s, now) => s.app('set', { items: [now.at(-1), ...now.slice(0, -1)] }),
  'one goes, two come': (s, now) => s.app('set', { items: [...now.slice(1), ...some(2, 20)] }),
  'the other way round': (s, now) => s.app('set', { items: now.toReversed() }),
  'rows with and without an accessory': (s) => s.app('set', { accessory: 'some' }),
  'which change places': (s, now) => s.app('set', { items: now.map((it) => ({ ...it, id: it.id + 1 })) }),
  'a row says more': (s) => s.app('set', { row: 'detail' }),
  'no row has an accessory': (s) => s.app('set', { accessory: 'none' }),
  'all have one': (s) => s.app('set', { accessory: 'count' }),
  'no rows': (s) => s.app('set', { items: [] }),
  'rows again': (s) => s.app('set', { items: FOUR }),
};
for (const buildRows of ['all', 'visible']) {
  test(`it shows what its twin does after every change of the data, rows ${buildRows}`, async () => {
    const [react, twin] = [await rows({ buildRows }), await rows({ buildRows }, '&with=ui')];
    assert.deepEqual(seen(react), seen(twin), 'at first');
    let now = FOUR;
    for (const [name, step] of Object.entries(STEPS)) {
      for (const s of [react, twin]) {
        const { app } = s;
        s.app = (what, ...args) => ((s.now = what === 'set' && args[0].items ? args[0].items : s.now), app.call(s, what, ...args));
        await step(s, now);
        s.app = app;
      }
      now = react.now ?? now;
      assert.deepEqual(seen(react), seen(twin), name);
      if (buildRows === 'visible') assert.deepEqual(table(react), table(twin), name);
    }
    await sound(react);
    await sound(twin);
  });
}

test('a row without an accessory has the place of one only where its twin has it', async () => {
  for (const [accessory, buildRows] of [['some', 'all'], ['some', 'visible'], ['none', 'all'], ['none', 'visible']]) {
    const [react, twin] = [await rows({ accessory, buildRows, row: 'detail' }), await rows({ accessory, buildRows, row: 'detail' }, '&with=ui')];
    const at = (s) => widgets(s).filter((w) => /^d\d/.test(w.text ?? '')).map((w) => w.frame);
    assert.equal(at(react).length, 4);
    assert.deepEqual(at(react), at(twin));
  }
  // `false` and `undefined` are no accessory either.
  const [yes, none] = [await rows({ accessory: 'yes' }), await rows({ accessory: 'nothing' })];
  assert.deepEqual(texts(yes).filter((t) => t === 'yes').length, 2);
  assert.deepEqual(widgets(none).filter((w) => w.kind === 'Label').map((w) => w.text).filter((t) => t === 'yes'), []);
  assert.equal((await sent(none, () => none.app('again'))).length, 0);
});

test('a component in a row keeps its state while the row is on screen: sorted, edited, with new functions', async () => {
  for (const buildRows of ['all', 'visible']) {
    const s = await rows({ buildRows, inline: true });
    await s.act(click('+2'));
    await s.act(click('+2'));
    await s.app('set', { items: FOUR.toReversed() });
    assert.deepEqual(cells(s), ['n1: 0', 'n2: 2', 'n3: 0', 'n4: 0']);
    await did(s);
    await s.app('set', { items: renamed(FOUR, 2, 'X') });
    assert.deepEqual(cells(s), ['X: 2', 'n1: 0', 'n3: 0', 'n4: 0'], 'the row says something else');
    await s.app('set', { row: 'other' });
    assert.deepEqual(cells(s), ['X: 2', 'n1: 0', 'n3: 0', 'n4: 0']);
    await timer(s);
    assert.deepEqual((await did(s, true)).filter((l) => !l.startsWith('render')), [], 'no effect ended');
    await s.act(click('+2'));
    assert.deepEqual(cells(s), ['X: 3', 'n1: 0', 'n3: 0', 'n4: 0'], 'its button is the new one');
    await s.app('set', { items: FOUR.slice(2) });
    assert.deepEqual((await did(s, true)).filter((l) => l.startsWith('out')), ['out 1', 'out 2']);
    await sound(s);
  }
});

test('a field in a row keeps the keyboard and what is typed while its row changes', async () => {
  const s = await rows({ accessory: 'field' });
  await s.act({ cmd: 'focus', label: 'field 2' });
  await s.act({ cmd: 'type', label: 'field 2', text: 'typed' });
  const before = s.command({ cmd: 'editing' });
  await s.app('set', { items: renamed(FOUR, 2, 'X') });
  await s.app('set', { items: renamed(FOUR, 2, 'Y').toReversed() });
  assert.deepEqual(s.command({ cmd: 'editing' }), before);
  assert.equal(before.text, 'typed');
  await sound(s);
});

test('a row that changes keeps its native controls, and what is typed there without the keyboard', async () => {
  for (const buildRows of ['all', 'visible']) {
    const s = await rows({ accessory: 'field', buildRows });
    await s.act({ cmd: 'type', label: 'field 2', text: 'typed' });
    await s.act({ cmd: 'focus', label: 'field 4' });
    const fields = () => widgets(s).filter((w) => w.kind === 'TextInput').map((w) => `${w.id} ${w.text}`).sort();
    const before = fields();
    assert.ok(before.some((f) => f.endsWith(' typed')), before.join());
    await s.app('set', { items: renamed(FOUR, 2, 'X') });
    assert.ok(texts(s).includes('X') || JSON.stringify(table(s)).includes('X'), 'the row says something else');
    assert.deepEqual(fields(), before, buildRows);
    await s.app('set', { items: renamed(FOUR, 2, 'Y').toReversed() });
    assert.deepEqual(fields(), before, `${buildRows}, sorted`);
    await sound(s);
  }
});

test('what a component in a row keeps goes when the row scrolls away, and its effects end', async () => {
  const s = await rows({ items: some(200) });
  await s.act(click('+2'));
  assert.ok(cells(s).includes('n2: 1'));
  await did(s);
  await s.act({ cmd: 'scrollRows', top: 100 });
  await timer(s);
  assert.ok((await did(s, true)).includes('out 2'));
  assert.ok(cells(s).length < 60 && cells(s).includes('n101: 0'), cells(s).join());
  await s.act({ cmd: 'scrollRows', top: 0 });
  assert.ok(cells(s).includes('n2: 0'));
  await sound(s);
});

test('a render of the parent with new functions sends nothing, one item one record, for 10,000 rows', async () => {
  const items = some(10_000);
  const s = await rows({ items, inline: true, row: 'detail' });
  assert.equal((await sent(s, () => s.app('again'))).flat().length, 0);
  assert.equal((await s.app('log')).filter((l) => l === 'render 1').length, 2, 'the cells on screen have the new function');
  const batches = await sent(s, () => s.app('set', { items: renamed(items, 2, 'X') }));
  assert.equal(edits(batches).length, 1, edits(batches).join('\n').slice(0, 500));
  assert.match(edits(batches)[0], /^.{0,60}"set".*"X"/);
  assert.ok(JSON.stringify(batches[0]).length < 1000);
  await sound(s);
});

test('an edit of a RowStore renders the cells of the rows it changed, and nothing else', async () => {
  const s = await rows({ items: 'store' }, `&store=${encodeURIComponent(JSON.stringify(FOUR))}`);
  await s.act(click('+2'));
  await did(s);
  const before = await s.app('rendered');
  await s.app('rename', 1, 'X');
  assert.deepEqual(cells(s), ['X: 1', 'n1: 0', 'n3: 0', 'n4: 0']);
  assert.deepEqual(await did(s, true), ['render 2']);
  await s.app('store', 'moveRow', 1, 1, 0);
  assert.deepEqual(await did(s, true), []);
  await s.app('store', 'push', { id: 9, name: 'n9' });
  assert.deepEqual(await did(s, true), ['render 9', 'in 9']);
  // At once, and not when the core has answered: what is in it could no longer read its item.
  await s.app('hold');
  await s.app('store', 'remove', 0);
  assert.deepEqual(await did(s, true), ['out 2']);
  await s.app('release', true);
  assert.equal(await s.app('rendered'), before, 'the parent has not');
  await sound(s);
});

test('a signal that `accessory` reads is followed, and one that `row` reads or a component in it', async () => {
  const alone = await rows({ accessory: 'follows' });
  await alone.app('word', 'z');
  assert.deepEqual(texts(alone).filter((t) => / is /.test(t)), ['n1 is z', 'n2 is z', 'n3 is z', 'n4 is z']);
  assert.equal(await alone.app('rendered'), 1);
  await sound(alone);
  const s = await rows({ row: 'follows', accessory: 'reads', around: 'context', buildRows: 'all' });
  assert.ok(texts(s).includes('n1 w') && texts(s).includes('context w n1'), texts(s).join());
  await s.app('word', 'z');
  assert.ok(texts(s).includes('n1 z') && texts(s).includes('context z n1'), texts(s).join());
  await s.app('set', { around: 'other' });
  assert.ok(texts(s).includes('other z n4'), 'the context around the list');
  await sound(s);
});

for (const strict of ['', '&strict']) {
  test(`rows of a RowStore go on following their signals once the parent has rendered with the same functions${strict}`, async () => {
    const s = await rows({ items: 'store', row: 'follows', accessory: 'follows', buildRows: 'all' }, `&store=${encodeURIComponent(JSON.stringify(FOUR))}${strict}`);
    const follow = async (word, ids, what) => {
      await s.app('word', word);
      const all = texts(s);
      for (const id of ids) for (const text of [`n${id} ${word}`, `n${id} is ${word}`]) assert.equal(all.filter((t) => t === text).length, 1, `${what}: ${text} in ${all.join()}`);
      assert.equal(all.filter((t) => / (is )?[wxyz]$/.test(t)).length, 2 * ids.length, `${what}: ${all.join()}`);
    };
    await follow('x', [1, 2, 3, 4], 'at first');
    await s.app('again');
    await follow('y', [1, 2, 3, 4], 'after a render');
    // Edits come with the next render, or on their own.
    await s.app('again');
    await s.app('store', 'remove', 0);
    await s.app('store', 'moveRow', 0, 1, 2);
    await s.app('store', 'push', { id: 9, name: 'n9' });
    await s.app('again');
    await follow('z', [2, 3, 4, 9], 'after edits');
    await sound(s);
  });
}

test('so does a row of a RowStore whose `accessory` alone reads the signal', async () => {
  const s = await rows({ items: 'store', accessory: 'follows' }, `&store=${encodeURIComponent(JSON.stringify(FOUR))}`);
  await s.app('again');
  await s.app('word', 'z');
  assert.deepEqual(texts(s).filter((t) => / is /.test(t)), ['n1 is z', 'n2 is z', 'n3 is z', 'n4 is z']);
  await sound(s);
});

test('a render of the parent makes only those of 10,000 rows of a RowStore again that read a signal, and sends nothing', async () => {
  const s = await rows({ items: 'store', row: 'counted' }, `&store=${encodeURIComponent(JSON.stringify(FOUR))}`);
  await s.app('store', 'setAll', some(10_000));
  await s.app('calls');
  assert.equal((await sent(s, () => s.app('again'))).flat().length, 0);
  assert.equal(await s.app('calls'), 4, 'two rows, each looked at for signals first');
  const batches = await sent(s, () => s.app('word', 'z'));
  assert.equal(await s.app('calls'), 2);
  assert.equal(edits(batches).length, 1, edits(batches).join('\n').slice(0, 500));
  assert.ok(texts(s).length < 100 && table(s).rows.slice(0, 3).map((r) => r.title ?? r.cells?.[0]).join() === 'n1 z,n2 z,n3', JSON.stringify(table(s).rows.slice(0, 3)));
  await sound(s);
});

// ---------------------------------------------------------------------------
// The selection.

const selected = (s) => table(s).selected;

test('a selection that the app says is what is shown, whatever the user does', async () => {
  const s = await rows({ selection: 1 });
  assert.deepEqual(selected(s), [0]);
  await select(s, 2);
  assert.deepEqual(selected(s), [0], 'nobody took it');
  await s.app('set', { onSelect: 'refuses' });
  await select(s, 2);
  assert.deepEqual([selected(s), await did(s)], [[0], ['select 3 in render 0']]);
  await s.app('set', { onSelect: 'takes' });
  await select(s, 3);
  assert.deepEqual([selected(s), await did(s)], [[3], ['select 4 in render 0']]);
  await s.app('set', { selection: null });
  assert.deepEqual(selected(s), []);
  await s.app('again');
  await select(s, 1);
  assert.deepEqual([selected(s), await did(s)], [[1], ['select 2 in render 1']], 'the newest handler');
  // Taken away: it stays, and is the user's.
  await s.app('set', { selection: undefined, onSelect: undefined });
  await select(s, 0);
  assert.deepEqual(selected(s), [0]);
  await sound(s);
});

test('a first selection is the user\'s from then on; none at all is the user\'s too with a handler', async () => {
  const s = await rows({ defaultSelection: 2 });
  assert.deepEqual(selected(s), [1]);
  await select(s, 2);
  await s.app('set', { defaultSelection: 1 });
  assert.deepEqual(selected(s), [2]);
  await s.app('set', { items: FOUR.toReversed() });
  assert.deepEqual(selected(s), [1], 'the row, not the place');
  await sound(s);
  const free = await rows({ onSelect: 'hears' });
  await select(free, 1);
  assert.deepEqual([selected(free), await did(free)], [[1], ['select 2 in render 0']]);
  const none = await rows();
  await select(none, 1);
  assert.deepEqual(selected(none), [], 'nothing can be selected');
});

test('several can be selected: said by the app, by a first value, by the mode', async () => {
  const s = await rows({ multiSelection: [1], onSelect: 'takes' });
  await select(s, 2, 'primary');
  assert.deepEqual([selected(s), await did(s)], [[0, 2], ['select [1,3] in render 0']]);
  await s.app('set', { onSelect: 'refuses' });
  await select(s, 1);
  assert.deepEqual(selected(s), [0, 2]);
  await sound(s);
  const free = await rows({ defaultMultiSelection: [1, 2] });
  await select(free, 3, 'primary');
  assert.deepEqual(selected(free), [0, 1, 3]);
  const mode = await rows({ selectionMode: 'multiple', onSelect: 'hears' });
  await select(mode, 0);
  await select(mode, 3, 'primary');
  assert.deepEqual([selected(mode), (await did(mode)).at(-1)], [[0, 3], 'select [1,4] in render 0']);
  // From one to several, in the same list.
  const both = await rows({ selection: 1, onSelect: 'takes' });
  await both.app('set', { selection: undefined, multiSelection: [2, 3] });
  assert.deepEqual(selected(both), [1, 2]);
  await both.app('set', { selection: 4, multiSelection: undefined });
  assert.deepEqual(selected(both), [3]);
  await sound(both);
});

test('from any way to say the selection to any other', async () => {
  const none = { selection: undefined, multiSelection: undefined, defaultSelection: undefined, defaultMultiSelection: undefined };
  // What each shows, and what the user's row 1 makes of it.
  const WAYS = {
    nothing: [{}],
    value: [{ selection: 3 }, [2]],
    'no row': [{ selection: null }, []],
    'a first value': [{ defaultSelection: 3 }],
    several: [{ multiSelection: [3, 4] }, [2, 3]],
    'none of several': [{ multiSelection: [] }, []],
    'first values': [{ defaultMultiSelection: [3, 4] }],
  };
  const firsts = { 'a first value': [2], 'first values': [2, 3] };
  for (const [from, [before, was]] of Object.entries(WAYS)) {
    for (const [to, [after, is]] of Object.entries(WAYS)) {
      if (from === to) continue;
      const what = `${from}, then ${to}`;
      const s = await rows(before);
      const first = was ?? firsts[from] ?? [];
      assert.deepEqual(selected(s), first, what);
      await s.app('set', { ...none, ...after });
      assert.ok(!texts(s).some((t) => t.startsWith('caught')), `${what}: ${texts(s)}`);
      // A first value that comes later counts for nothing.
      const kept = to === 'a first value' || (to === 'nothing' && first.length < 2) ? first.slice(0, 1) : first;
      assert.deepEqual(selected(s), is ?? kept, what);
      await select(s, 1);
      if (to !== 'nothing') assert.deepEqual(selected(s), is ?? [1], `${what}, and the user`);
      await s.app('set', { ...none, ...before });
      if (was) assert.deepEqual(selected(s), was, `${what}, and back`);
      await sound(s);
      await s.close();
    }
  }
});

test('a signal as the selection is written to, and followed', async () => {
  const s = await rows({ selection: 'signal', onSelect: 'hears' });
  await select(s, 2);
  assert.deepEqual([await s.app('chosen'), await did(s)], [3, ['select 3 in render 0']]);
  await s.app('chosen', 1);
  assert.deepEqual(selected(s), [0]);
  const several = await rows({ multiSelection: 'signal' });
  await select(several, 0);
  await select(several, 1, 'primary');
  assert.deepEqual(await several.app('severalChosen'), [1, 2]);
  await sound(s);
});

// ---------------------------------------------------------------------------
// Late events.

test('late: a row that went before the app could answer leaves nothing in the core', async () => {
  const s = await rows({ items: some(60) });
  await s.app('set', { items: some(60).toReversed() });
  await sound(s);
  await s.app('set', { items: some(60).map((it) => ({ ...it, name: `m${it.id}` })) });
  await sound(s);
  for (const perAnswer of [1, 2, 4]) {
    const fast = await rows({ items: some(1000) });
    for (let i = 0; i < 24; i++) {
      for (let k = 0; k < perAnswer; k++) fast.command({ cmd: 'scrollRows', top: ((i * perAnswer + k) * 37) % 900 });
      await fast.settle();
      await sound(fast);
    }
    // And with rows that say something else, so that their cells are taken over.
    for (let i = 0; i < 6; i++) {
      await queued(fast, [{ cmd: 'scrollRows', top: i * 12 }, () => fast.app('set', { items: some(1000).map((it) => ({ ...it, name: `${it.name}.${i}` })) }), { cmd: 'scrollRows', top: i * 12 + 30 }]);
      await sound(fast);
    }
    await fast.app('set', { shown: false });
    await sound(fast);
    assert.equal((await fast.app('held')).cells, 0);
  }
});

test('late: what the user pressed in a row that is gone is for nothing, in one that is there for its item', async () => {
  for (const asOne of [true, false]) {
    const s = await rows({ accessory: 'late' });
    // The first takes its row away; the app hears of the second click on it after.
    await queued(s, [click('late 2'), click('late 2'), click('late 3')], { asOne });
    assert.deepEqual(await did(s), ['late 2', 'late 3']);
    assert.equal(table(s).count, 2);
    await sound(s);
  }
});

test('late: a selection is of the rows it was made among', async () => {
  // Two in a row, each taken: the last counts.
  const s = await rows({ selection: 1, onSelect: 'takes' });
  await queued(s, [{ cmd: 'row', index: 1, do: 'click' }, { cmd: 'row', index: 2, do: 'click' }]);
  assert.deepEqual([selected(s), await did(s)], [[2], ['select 2 in render 0', 'select 3 in render 0']]);
  // The app shows the rows of another record, in another list.
  await queued(s, [{ cmd: 'row', index: 3, do: 'click' }, () => s.app('set', { listKey: 'b', items: some(4, 11), selection: 11 })]);
  assert.deepEqual([selected(s), await did(s)], [[0], []], 'the key drops it');
  await sound(s);
});

// ---------------------------------------------------------------------------
// What React does.

test('StrictMode: the cells are there once, and so are their effects at the end', async () => {
  const s = await rows({ selection: 1, onSelect: 'takes' }, '&strict');
  await s.act(click('+2'));
  assert.deepEqual(await did(s), ['+2']);
  await select(s, 2);
  assert.deepEqual(selected(s), [2]);
  await s.app('set', { items: renamed(FOUR, 2, 'X') });
  assert.deepEqual(cells(s), ['X: 1', 'n1: 0', 'n3: 0', 'n4: 0']);
  await sound(s);
  await s.app('unmount');
  assert.deepEqual(widgets(s), []);
  await s.close();
});

test('Suspense in a row: the row waits by itself', async () => {
  const s = await rows({ accessory: 'waits', items: FOUR.map((it) => ({ ...it, waits: it.id === 2 })) });
  const seen = () => texts(s).filter((t) => /now|waiting|done/.test(t)).sort();
  assert.deepEqual(seen(), ['n1 now', 'n3 now', 'n4 now', 'waiting']);
  await s.app('answer', 'done');
  await until(s, () => seen().includes('n2 done'), 'what it waited for');
  assert.deepEqual(seen(), ['n1 now', 'n2 done', 'n3 now', 'n4 now']);
  await sound(s);
});

test('a row that waits has an empty cell: the list stays, and the Suspense around it hears nothing', async () => {
  for (const buildRows of ['all', 'visible']) {
    const s = await rows({ buildRows, accessory: 'asks', beside: false });
    await s.act(click('+3'));
    await did(s);
    const titles = () => (buildRows === 'visible' ? table(s).rows.map((r) => [r.cells].flat().join()) : texts(s).filter((t) => /^(n\d|X)$/.test(t)));
    // The place of each button, by its row.
    const at = () => widgets(s).filter((w) => /^\+[134]$/.test(w.text ?? w.label ?? '')).map((w) => w.frame);
    const before = at();
    assert.equal(before.length, 3);
    const waits = renamed(FOUR, 2, 'X').map((it) => ({ ...it, waits: it.id === 2 }));
    const mark = await s.app('mark');
    await s.app('set', { items: waits });
    for (let i = 0; i < 20; i++) await s.settle();
    assert.ok((await s.app('since', mark)).length <= 3, 'it goes round');
    assert.deepEqual(cells(s), ['n1: 0', 'n3: 1', 'n4: 0']);
    assert.equal(titles().length, 4);
    assert.ok(titles()[1].includes('X') && texts(s).includes('beside now'), `${titles()} and ${texts(s)}`);
    assert.deepEqual(at(), before, 'the others are where they were');
    await sound(s);
    await s.app('answer', 'done');
    await until(s, () => cells(s).includes('X: 0'), 'what it waited for');
    assert.deepEqual(cells(s), ['X: 0', 'n1: 0', 'n3: 1', 'n4: 0']);
    assert.deepEqual(await did(s), [], 'nothing was loading');
    await sound(s);
  }
});

test('what is in the rows keeps its state while a Suspense around the list hides it', async () => {
  for (const buildRows of ['all', 'visible']) {
    const s = await rows({ buildRows, items: some(200), beside: false });
    for (const label of ['+2', '+3', '+4']) await s.act(click(label));
    await did(s);
    const start = await s.app('held');
    await s.app('set', { beside: true });
    assert.ok(texts(s).includes('loading') && !shows(s, 'n1'), 'the list is hidden');
    await sound(s);
    // Behind it one goes and one says something else: React shows that with the list.
    await s.app('set', { items: renamed(some(200), 4, 'X').filter((it) => it.id !== 3) });
    await s.app('answer', 'done');
    await until(s, () => texts(s).includes('beside done') && cells(s).length > 0, 'what was beside it');
    await timer(s);
    assert.ok(!texts(s).includes('loading'));
    assert.deepEqual((await did(s, true)).filter((l) => /^(in|out) [1-4]$/.test(l)), ['out 3']);
    for (const cell of ['n1: 0', 'n2: 1', 'X: 1']) assert.ok(cells(s).includes(cell), `${cell} in ${cells(s)}`);
    assert.ok(!cells(s).some((c) => c.startsWith('n3:')));
    await s.act(click('+2'));
    assert.ok(cells(s).includes('n2: 2'));
    await sound(s);
    if (buildRows === 'all') continue;
    // Only for that: afterwards what scrolls away goes, as before.
    await s.act({ cmd: 'scrollRows', top: 100 });
    await timer(s);
    assert.ok((await did(s, true)).includes('out 2'));
    await s.act({ cmd: 'scrollRows', top: 0 });
    assert.ok(cells(s).includes('n2: 0'), cells(s).join());
    // One that is hidden again before the core has asked.
    await s.act(click('+2'));
    await s.app('set', { hides: true });
    await s.app('hold');
    for (const hides of [false, true, false]) await s.app('set', { hides });
    await s.act({ cmd: 'timers', ms: 1 });
    await s.app('release', false);
    await timer(s);
    assert.ok(cells(s).includes('n2: 1'), cells(s).join());
    assert.equal((await s.app('held')).cells, start.cells);
    await sound(s);
  }
});

test('rows that are elsewhere when a Suspense around the list shows it again are not kept', async () => {
  const s = await rows({ buildRows: 'visible', items: some(200), beside: false });
  await s.app('set', { beside: true });
  await did(s);
  // What was at the top is at the end now, far from the screen.
  await s.app('set', { items: some(200).toReversed() });
  await s.app('answer', 'done');
  await until(s, () => cells(s).includes('n200: 0'), 'the list');
  await timer(s);
  assert.ok((await did(s, true)).includes('out 2'));
  assert.equal((await s.app('held')).cells, cells(s).length);
  await sound(s);
});

test('what is released while the list is hidden is looked at when it is shown: rows that are back keep their state', async () => {
  const s = await rows({ buildRows: 'visible', items: some(200) });
  await s.act(click('+2'));
  const scroll = async (top) => {
    await s.act({ cmd: 'scrollRows', top });
    await timer(s);
  };
  await s.app('set', { hides: true });
  await scroll(100);
  await scroll(0);
  await s.app('set', { hides: false });
  await timer(s);
  assert.ok(cells(s).includes('n2: 1'), cells(s).join());
  // And those that are not back go.
  await s.app('set', { hides: true });
  await scroll(100);
  await s.app('set', { hides: false });
  await timer(s);
  assert.ok(cells(s).includes('n101: 0') && !cells(s).includes('n2: 1'), cells(s).join());
  const log = await did(s, true);
  assert.equal(log.filter((l) => l.startsWith('in ')).length - log.filter((l) => l.startsWith('out ')).length, cells(s).length, 'effects');
  assert.equal((await s.app('held')).cells, cells(s).length);
  await sound(s);
});

test('an answer from before the core released a cell says nothing of it', async () => {
  const s = await rows({ items: some(200) });
  await s.act({ cmd: 'scrollRows', top: 100 });
  await did(s);
  // What was at the top was asked about. The app hears of the answer after the rows
  // from 100 on are released as well.
  await queued(s, [{ cmd: 'scrollRows', top: 0 }, () => s.settle(), { cmd: 'timers', ms: 1 }], { asOne: false });
  assert.ok(!(await did(s, true)).includes('out 101'));
  await timer(s);
  assert.ok((await did(s, true)).includes('out 101'));
  assert.equal((await s.app('held')).cells, cells(s).length);
  await sound(s);
});

test('what was on its way to a row as it left the screen is no fault of the app', async () => {
  // It writes to what is in the row, or puts something in its cell.
  for (const [name, change] of [['SetCompositeProp', { items: renamed(some(200), 1, 'X') }], ['InsertChild', { accessory: 'two' }]]) {
    const s = await rows({ items: some(200) });
    // The core has released the rows. The app has not heard of it.
    await s.app('hold');
    await s.act({ cmd: 'scrollRows', top: 100 });
    const [ops] = await sent(s, () => s.app('set', change));
    assert.ok(ops.some((op) => name in op), JSON.stringify(ops));
    const words = ops.find((op) => name in op)[name];
    await s.app('release', false);
    await s.settle();
    assert.ok((await s.app('refusals')).some((e) => e.UnknownNode), 'nothing was refused');
    const said = async () => [...(await s.app('told')), ...(await s.app('reported'))];
    assert.deepEqual(await said(), [], name);
    assert.ok((await s.app('taken')) > 0);
    if (name === 'InsertChild') {
      await s.app('set', { shown: false });
      assert.equal(await s.app('taken'), 0, 'the list went');
      continue;
    }
    // What is sent to it from now on is a fault, whether the core has answered or not.
    for (const n of [1, 2]) {
      await s.app('inject', 0, 1, 1, null, { SetCompositeProp: { id: words.id, name: 'text', value: { Text: 'late' } } });
      await s.app('set', { items: some(200 + n) });
      assert.equal((await said()).length, n, 'a fault');
      await timer(s);
    }
  }
});

test('a refusal that comes before the word that the row left is none either, and one for a row that is there is told', async () => {
  for (const change of [{ items: renamed(some(200), 1, 'X') }, { accessory: 'two' }]) {
    const s = await rows({ items: some(200) });
    await s.app('hold');
    await s.act({ cmd: 'scrollRows', top: 100 });
    await s.app('set', change);
    await s.app('release', false, 'Rejected');
    await s.settle();
    await timer(s);
    await timer(s);
    assert.ok((await s.app('refusals')).some((e) => e.UnknownNode), 'nothing was refused');
    assert.deepEqual([await s.app('told'), await s.app('reported')], [[], []]);
  }
  const s = await rows({ items: some(200) });
  const [[{ SetCompositeProp: words }]] = await sent(s, () => s.act(click('+1')));
  assert.deepEqual(words.value, { Text: 'n1: 1' });
  await s.app('inject', 0, 0, 1, null, { RemoveNode: { id: words.id } });
  await s.act(click('+1'));
  await timer(s);
  assert.equal((await s.app('reported')).filter((m) => m.includes(`{"UnknownNode":${words.id}}`)).length, 1);
  assert.ok(cells(s).includes('n1: 2'), 'made good');
});

test('all that is in the rows comes back when one went before, and two hide the list in turn', async () => {
  const s = await rows({ buildRows: 'visible', beside: false });
  await s.act(click('+2'));
  await s.app('set', { items: some(3) });
  await timer(s);
  await s.app('set', { beside: true });
  await s.app('set', { hides: true });
  await s.app('set', { beside: false });
  await s.app('set', { hides: false });
  await timer(s);
  await until(s, () => cells(s).length === 3, 'the three');
  assert.deepEqual(cells(s), ['n1: 0', 'n2: 1', 'n3: 0']);
  const log = await did(s, true);
  for (const id of [1, 2, 3]) assert.equal(log.filter((l) => l === `in ${id}`).length - log.filter((l) => l === `out ${id}`).length, 1, log.join());
  await s.app('unmount');
  assert.equal((await did(s, true)).filter((l) => l.startsWith('out ')).length, 3);
  await sound(s);
});

test('a component in a row that throws is for the boundary around it: in the row, or around the list', async () => {
  const items = FOUR.map((it) => ({ ...it, bad: it.id === 2 }));
  const inside = await rows({ accessory: 'kept', items });
  assert.deepEqual(texts(inside).filter((t) => /good|caught/.test(t)).sort(), ['caught: cell n2', 'good n1', 'good n3', 'good n4']);
  await sound(inside, [['error', 'cell n2']]);
  const around = await rows({ accessory: 'bad', items: FOUR });
  await around.app('set', { items });
  assert.deepEqual(texts(around), ['caught: cell n2']);
  await sound(around, [['error', 'cell n2']]);
});

test('`row` or `accessory` that throws is reported: its row is empty, and the others are as they are', async () => {
  const bad = renamed(FOUR, 2, 'X').map((it) => ({ ...it, bad: it.id === 2 }));
  for (const props of [{ row: 'throws', accessory: 'count' }, { accessory: 'throws' }]) {
    const s = await rows({ ...props, buildRows: 'all' });
    const all = texts(s).sort();
    await s.app('set', { items: bad });
    assert.deepEqual(texts(s).sort(), all.filter((t) => !/n2|\+2/.test(t)));
    const said = await s.app('reported');
    assert.equal(said.length, 1, said.join('\n'));
    assert.match(said[0], /no (row|accessory) for X/);
    await s.app('set', { items: FOUR });
    assert.deepEqual(texts(s).sort(), all, 'and it comes back');
    await sound(s);
  }
  // Rows of a store are the same data still: there it stays as it was.
  const s = await rows({ items: 'store', row: 'throws', buildRows: 'all' }, `&store=${encodeURIComponent(JSON.stringify(FOUR))}`);
  const before = texts(s);
  await s.app('rename', 1, 'X', { bad: true });
  assert.deepEqual(texts(s), before);
  await sound(s);
});

test('a theme, several views and bare words in a row', async () => {
  const s = await rows({ accessory: 'two' });
  assert.deepEqual(texts(s).filter((t) => / 1$/.test(t)), ['one 1', 'two 1']);
  await s.app('set', { accessory: 'words' });
  assert.deepEqual(texts(s).filter((t) => /^w/.test(t)), ['w1', 'w2', 'w3', 'w4']);
  await s.app('set', { accessory: 'themed' });
  assert.ok(texts(s).includes('t3'));
  await sound(s);
});

// ---------------------------------------------------------------------------
// The rest of its props.

test('a ref scrolls, `empty` shows, a menu and an activation get the keys', async () => {
  const s = await rows({ items: some(200), empty: true, menu: 'one', selectionMode: 'single' });
  await s.app('scrollTo', 150);
  assert.ok(table(s).top > 0 && cells(s).includes('n150: 0'), String(table(s).top));
  await s.app('scrollTo', 1);
  await s.act({ cmd: 'row', index: 1, do: 'doubleClick' });
  assert.deepEqual(await did(s), ['open 2']);
  s.command({ cmd: 'row', index: 2, do: 'menu' });
  await s.act({ cmd: 'choose', path: ['Say'] });
  assert.deepEqual(await did(s), ['menu 3']);
  await s.app('set', { items: [] });
  assert.ok(texts(s).includes('Nothing here'));
  await s.app('set', { items: FOUR });
  assert.ok(!texts(s).includes('Nothing here'));
  await sound(s);
});

test('what is wrong with its props throws while React renders', async () => {
  const s = await rows();
  for (const [props, said] of [
    [{ selection: 1, multiSelection: [1] }, /not both/],
    [{ defaultSelection: 1, defaultMultiSelection: [1] }, /not both/],
    [{ sort: 1 }, /has no prop 'sort'/],
    [{ children: 'x' }, /takes its views as props/],
  ]) {
    const at = await rows({ ...props, listKey: 'x' });
    assert.match(texts(at).join(), said);
    assert.deepEqual(widgets(at).filter((w) => w.kind === 'Table' || w.kind === 'Scroll'), []);
  }
  await sound(s);
});

// ---------------------------------------------------------------------------
// Lifetimes and repairs.

test('4: nothing is held after 10,000 rows have scrolled by, nor when the list goes', async () => {
  const s = await rows({ items: some(1000), accessory: 'one', shown: true, height: 280 });
  const start = await s.app('held');
  const nodes = (await s.app('audit')).here;
  // The same thousand ten times over: a step takes the core longer for each row that it has measured.
  for (let step = 0; step < 500; step++) {
    s.command({ cmd: 'scrollRows', top: (step * 22) % 990 });
    await timer(s);
  }
  s.command({ cmd: 'scrollRows', top: 0 });
  await timer(s);
  assert.deepEqual(await s.app('held'), start);
  assert.equal((await s.app('audit')).here, nodes);
  await timer(s); // the app heard of the last scroll with the one before
  assert.equal(await s.app('taken'), 0);
  // Each row was asked for its accessory once for its record, and each time that it came on screen.
  const { of, kept } = await s.app('kept', 100);
  console.log(`     of ${of} elements ${kept} are in use`);
  assert.ok(of >= 11_000, String(of));
  assert.ok(kept <= 100, `${kept} of ${of} are kept`);
  await sound(s);
  await s.app('set', { shown: false });
  assert.deepEqual(widgets(s), []);
  assert.equal((await s.app('held')).cells, 0);
  await sound(s);
  const { held } = await s.close();
  assert.ok(Object.values(held).every((n) => n === 0), JSON.stringify(held));
});

const TURNS = {
  'an item changes, with its text': (s) => s.app('set', { items: renamed(FOUR, 2, 'X') }),
  'rows come, go and move': (s) => s.app('set', { items: [...some(2, 20), ...FOUR.slice(1).toReversed()] }),
  'other accessories': (s) => s.app('set', { accessory: 'some' }),
};
for (const [name, turn] of Object.entries(TURNS)) {
  test(`6: ${name}: an op refused at any place of any batch of it leaves the same on screen`, async () => {
    const play = async (batch, at) => {
      const s = await rows({ buildRows: 'all' });
      await s.act(click('+3'));
      const mark = await s.app('mark');
      if (batch !== null) await s.app('inject', batch, at);
      await turn(s);
      const seen = { after: shown(s), sizes: (await s.app('since', mark)).map((b) => b.length) };
      await s.app('set', { items: renamed(FOUR, 3, 'Z') });
      seen.next = shown(s);
      await sound(s);
      await s.close();
      return seen;
    };
    const good = await play(null);
    const wrong = [];
    for (const [batch, size] of good.sizes.entries()) {
      for (let at = 0; at <= size; at++) {
        const bad = await play(batch, at);
        for (const what of ['after', 'next']) {
          try {
            assert.deepEqual(bad[what], good[what]);
          } catch (e) {
            wrong.push(`op ${at} of ${size} in batch ${batch}, ${what}: ${e.message.slice(0, 600)}`);
          }
        }
      }
    }
    assert.ok(good.sizes.length > 1 || name !== 'rows come, go and move', String(good.sizes));
    assert.deepEqual(wrong, []);
  });
}
