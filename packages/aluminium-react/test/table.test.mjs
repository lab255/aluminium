// `Table`: what it adds to the rows and cells of `List` (rows.test.mjs): columns,
// a view in some of them, the sort and the layout.
import { assert, click, open, queued, sound, test, texts, widgets } from './kit.mjs';

const some = (n, from = 1) => Array.from({ length: n }, (_, i) => ({ id: i + from, name: `n${i + from}` }));
const FOUR = [{ id: 1, name: 'd' }, { id: 2, name: 'b' }, { id: 3, name: 'c' }, { id: 4, name: 'a' }];
const renamed = (items, id, name, more) => items.map((it) => (it.id === id ? { ...it, name, ...more } : it));
const at = (props = {}, more = '') => open(`table.mjs?props=${encodeURIComponent(JSON.stringify({ items: FOUR, ...props }))}${more}`);
/** What the cells show, by their words. */
const cells = (s) => texts(s).filter((t) => /: \d+$/.test(t)).sort();
const table = (s) => s.command({ cmd: 'table' });
/** The first cell of each row, from the top. */
const names = (s) => table(s).rows.map((r) => r.cells[0]).join('');
const header = (s, column) => s.act({ cmd: 'header', column });
const timer = (s) => s.act({ cmd: 'timers', ms: 1 });
/** The app's log since the last call, but for the renders and effects of cells unless they are asked for. */
const did = async (s, all = false) => {
  const log = await s.app('log');
  await s.app('clearLog');
  return all ? log : log.filter((l) => !/^(render|in|out) /.test(l));
};
const sent = async (s, f) => {
  const mark = await s.app('mark');
  await f();
  return s.app('since', mark);
};
/** The values that `batches` write to the table's prop `name`, as JSON. */
const written = (batches, name) =>
  batches.flat().flatMap(({ SetRecord: r, SetCompositeProp: p }) => (r ? r.props.filter(([n]) => n === name).map(([, v]) => v) : p?.name === name ? [p.value] : [])).map((v) => JSON.stringify(v));
/** What the table has as the prop `name`. */
const has = async (s, name) => written(await s.app('since', 0), name).at(-1);
/** What is on screen, whichever native cell of a row and column it is in. */
const shown = (s) =>
  widgets(s)
    .map(({ id, parent, ...w }) => JSON.stringify({ ...w, in: typeof parent === 'string' ? /row: \w+\(\d+\), column: \w+\(\d+\)/.exec(parent)[0] : Object.keys(parent) }))
    .sort();
const seen = (s) => ({ table: table(s), shown: shown(s) });

const STEPS = {
  'one item is another object': (now) => ({ items: renamed(now, 2, 'x') }),
  'one goes, two come': (now) => ({ items: [...now.slice(1), ...some(2, 20)] }),
  'the other way round': (now) => ({ items: now.toReversed() }),
  'one is disabled': (now) => ({ items: renamed(now, 3, 'c', { off: true }) }),
  'the columns change places': () => ({ columns: ['count', 'n', 'name'] }),
  'one more with a view': () => ({ columns: ['count', 'n', 'name', 'only'] }),
  'views in some rows only': () => ({ columns: ['some', 'n', 'name', 'only'] }),
  'no views': () => ({ columns: ['n', 'name'] }),
  'a column shows something else': () => ({ columns: ['n', 'shout'] }),
  'views again': () => ({ columns: ['name', 'count', 'n'] }),
  'no rows': () => ({ items: [] }),
  'rows again': () => ({ items: FOUR }),
};
for (const buildRows of ['all', 'visible']) {
  test(`it shows what its twin does after every change of rows and columns, rows ${buildRows}`, async () => {
    const [react, twin] = [await at({ buildRows }), await at({ buildRows }, '&with=ui')];
    assert.deepEqual(seen(react), seen(twin), 'at first');
    let now = FOUR;
    for (const [name, step] of Object.entries(STEPS)) {
      const change = step(now);
      now = change.items ?? now;
      for (const s of [react, twin]) await s.app('set', change);
      assert.deepEqual(seen(react), seen(twin), name);
      await sound(react);
    }
    for (const s of [react, twin]) await header(s, 0);
    assert.deepEqual(seen(react), seen(twin), 'sorted');
    await sound(twin);
  });
}

// ---------------------------------------------------------------------------
// Views in cells.

test('each cell with a view keeps its own state: sorted, edited, and with the columns in another order', async () => {
  const s = await at({ columns: ['name', 'count', 'second'], inline: true });
  await s.act(click('+2 count'));
  await s.act(click('+2 second'));
  await s.act(click('+2 second'));
  assert.deepEqual(cells(s).filter((t) => t.startsWith('b')), ['b: 1', 'b: 2']);
  await did(s);
  await header(s, 0);
  assert.equal(names(s), 'abcd');
  await s.app('set', { items: renamed(FOUR, 2, 'x') });
  assert.equal(names(s), 'acdx');
  await s.app('set', { columns: ['second', 'name', 'count'] });
  await timer(s);
  assert.deepEqual(cells(s).filter((t) => t.startsWith('x')), ['x: 1', 'x: 2']);
  assert.deepEqual((await did(s, true)).filter((l) => !l.startsWith('render')), [], 'no effect ended');
  await s.act(click('+2 count'));
  assert.deepEqual(cells(s).filter((t) => t.startsWith('x')), ['x: 2', 'x: 2'], 'of the right column');
  assert.deepEqual(await did(s), ['+2 count']);
  await sound(s);
});

test('a column that goes ends what is in its cells, and one that loses its view keeps its text', async () => {
  const s = await at({ columns: ['name', 'count', 'second'] });
  await s.act(click('+2 count'));
  await did(s);
  await s.app('set', { columns: ['name', 'count'] });
  assert.deepEqual((await did(s, true)).filter((l) => !l.startsWith('render')).sort(), FOUR.map((it) => `out ${it.id} second`));
  assert.deepEqual(cells(s), ['a: 0', 'b: 1', 'c: 0', 'd: 0']);
  await s.app('set', { columns: ['name', 'plain'] });
  assert.deepEqual((await did(s, true)).sort(), FOUR.map((it) => `out ${it.id} count`));
  assert.deepEqual(table(s).rows.map((r) => r.cells[1]), ['p1', 'p2', 'p3', 'p4']);
  assert.equal((await s.app('held')).cells, 0);
  await sound(s);
});

test('a cell without a view for its item has its text, and a column of views needs none', async () => {
  const s = await at({ columns: ['some', 'only'] });
  assert.deepEqual(table(s).rows.map((r) => r.cells), [['s1', ''], ['s2', ''], ['s3', ''], ['s4', '']]);
  assert.deepEqual(texts(s).filter((t) => /^(odd|only) /.test(t)).sort(), ['odd 1', 'odd 3', 'only 1', 'only 2', 'only 3', 'only 4']);
  assert.equal((await s.app('held')).cells, 6);
  await sound(s);
});

test('a field in a cell keeps the keyboard and what is typed while its row changes and moves', async () => {
  const s = await at({ columns: ['name', 'field'] });
  await s.act({ cmd: 'focus', label: 'field 2' });
  await s.act({ cmd: 'type', label: 'field 2', text: 'typed' });
  const before = s.command({ cmd: 'editing' });
  assert.equal(before.text, 'typed');
  await s.app('set', { items: renamed(FOUR, 2, 'x') });
  await header(s, 0);
  assert.equal(names(s), 'acdx');
  assert.deepEqual(s.command({ cmd: 'editing' }), before);
  await sound(s);
});

test('a render of the parent with everything written in place sends nothing, one item one record, for 10,000 rows', async () => {
  const items = some(10_000);
  const s = await at({ items, inline: true, sort: { column: 'n', direction: 'ascending' }, layout: [{ id: 'name', width: 90 }], onSort: 'takes' });
  assert.equal((await sent(s, () => s.app('again'))).flat().length, 0);
  assert.equal((await s.app('log')).filter((l) => l === 'render 1 count').length, 2, 'the cells on screen have the new function');
  const batches = await sent(s, () => s.app('set', { items: renamed(items, 2, 'X') }));
  assert.equal(written(batches, 'rows').length, 1);
  assert.ok(JSON.stringify(batches[0]).length < 1500, JSON.stringify(batches[0]).slice(0, 2000));
  await sound(s);
});

test('a signal that `cell` or `view` reads is followed', async () => {
  const s = await at({ columns: ['follows'] });
  await s.app('word', 'z');
  assert.deepEqual(table(s).rows.map((r) => r.cells[0]), ['d z', 'b z', 'c z', 'a z']);
  assert.deepEqual(texts(s).filter((t) => / is /.test(t)).sort(), ['a is z', 'b is z', 'c is z', 'd is z']);
  assert.equal(await s.app('rendered'), 1);
  await sound(s);
});

test('`cell` or `view` that throws is reported: its row is empty, and the others are as they are', async () => {
  for (const [columns, message] of [[['name', 'throws'], /no cell for x/], [['name', 'badView'], /no view for x/]]) {
    const s = await at({ columns });
    const before = seen(s);
    await s.app('set', { items: renamed(FOUR, 2, 'x', { bad: true }) });
    assert.equal(names(s), 'dca');
    const said = await s.app('reported');
    assert.equal(said.length, 1, said.join('\n'));
    assert.match(said[0], message);
    await s.app('set', { items: FOUR });
    assert.deepEqual(seen(s), before, 'and it comes back');
    await sound(s);
  }
});

// ---------------------------------------------------------------------------
// The sort.

const UP = { column: 'name', direction: 'ascending' };
const DOWN = { column: 'name', direction: 'descending' };

test('without a word of the app a click on a header sorts, and back', async () => {
  const s = await at();
  assert.equal(names(s), 'dbca');
  await header(s, 0);
  assert.equal(names(s), 'abcd');
  await header(s, 0);
  assert.equal(names(s), 'dcba');
  await s.app('set', { items: [...FOUR, { id: 5, name: 'bb' }] });
  assert.equal(names(s), 'dcbbba', 'a new row goes where it belongs');
  // A first value that comes later counts for nothing.
  await s.app('set', { defaultSort: UP });
  assert.equal(names(s), 'dcbbba');
  await sound(s);
});

test('a first sort is the user\'s from then on', async () => {
  const s = await at({ defaultSort: DOWN, onSort: 'hears' });
  assert.equal(names(s), 'dcba');
  await header(s, 1);
  assert.deepEqual([names(s), await did(s)], ['dbca', ['onSort {"column":"n","direction":"ascending"} in render 0']]);
  await s.app('set', { defaultSort: UP });
  assert.equal(names(s), 'dbca');
  await sound(s);
});

test('a sort that the app says is what is shown, whatever the user does', async () => {
  const s = await at({ sort: UP });
  assert.equal(names(s), 'abcd');
  await header(s, 1);
  assert.equal(names(s), 'abcd', 'nobody took it');
  assert.equal(await has(s, 'sort'), written([[{ SetCompositeProp: { name: 'sort', value: { Record: [['column', { Text: 'name' }], ['direction', { Text: 'Ascending' }]] } } }]], 'sort')[0], 'the arrow too');
  await s.app('set', { onSort: 'refuses' });
  await header(s, 0);
  assert.deepEqual([names(s), await did(s)], ['abcd', [`onSort ${JSON.stringify(DOWN)} in render 0`]]);
  await s.app('set', { onSort: 'takes' });
  await s.app('again');
  await header(s, 0);
  assert.deepEqual([names(s), await did(s)], ['dcba', [`onSort ${JSON.stringify(DOWN)} in render 1`]], 'the newest handler');
  await s.app('set', { sort: null });
  assert.equal(names(s), 'dbca', 'as the items are');
  await s.app('set', { sort: undefined, onSort: undefined });
  await header(s, 0);
  assert.equal(names(s), 'abcd', "taken away, it is the user's");
  await sound(s);
});

test('a sort in a signal is written to, and followed', async () => {
  const s = await at({ sort: 'signal' });
  await header(s, 0);
  assert.deepEqual([names(s), await s.app('sorted')], ['abcd', UP]);
  await s.app('sorted', DOWN);
  assert.equal(names(s), 'dcba');
  assert.equal(await s.app('rendered'), 1);
  await sound(s);
});

test('a header sorts with a `sortBy` or an `onSort`, unless its column says otherwise', async () => {
  const s = await at({ columns: ['plain', 'fixed', 'name'] });
  for (const column of [0, 1]) await header(s, column);
  assert.equal(table(s).rows.map((r) => r.cells[2]).join(''), 'dbca');
  // The app sorts what it gives itself: the table shows the arrow.
  await s.app('set', { onSort: 'takes' });
  for (const column of [1, 0]) await header(s, column);
  assert.deepEqual(await did(s), ['onSort {"column":"plain","direction":"ascending"} in render 0']);
  assert.equal(table(s).rows.map((r) => r.cells[2]).join(''), 'dbca');
  const batches = await sent(s, () => s.app('set', { sort: { column: 'plain', direction: 'descending' } }));
  assert.match(written(batches, 'sort').join(), /"plain".*"Descending"/);
  await sound(s);
});

// ---------------------------------------------------------------------------
// The columns' order and widths.

/** The user leaves the columns as `columns`. */
const layOut = async (s, ...layouts) => {
  const { SetCompositeProp } = (await s.app('since', 0)).flat().find((op) => op.SetCompositeProp?.name === 'columns');
  await s.app('layOut', SetCompositeProp.id, ...layouts);
};
const lay = (...columns) => JSON.stringify({ List: columns.map(([id, width]) => ({ Record: [['key', { Text: id }], ['width', { Number: width }]] })) });

test('a layout that the app says is what is shown; a first one is the user\'s from then on', async () => {
  const now = [{ id: 'n', width: 50 }, { id: 'name', width: 0 }, { id: 'count', width: 0 }];
  const user = [{ id: 'name', width: 80 }, { id: 'n', width: 50 }, { id: 'count', width: 0 }];
  const s = await at({ layout: now, onColumnsChange: 'refuses' });
  assert.equal(await has(s, 'layout'), lay(['n', 50], ['name', 0], ['count', 0]));
  let batches = await sent(s, () => layOut(s, user));
  assert.deepEqual(await did(s), [`onColumnsChange ${JSON.stringify(user)} in render 0`]);
  assert.deepEqual(written(batches, 'layout'), [lay(['n', 50], ['name', 0], ['count', 0])], 'put back');
  await s.app('set', { onColumnsChange: 'takes' });
  batches = await sent(s, () => layOut(s, user));
  assert.deepEqual(written(batches, 'layout'), [], 'the table has it');
  batches = await sent(s, () => s.app('set', { layout: now }));
  assert.equal(written(batches, 'layout').length, 1);
  await sound(s);
  const free = await at({ defaultLayout: now });
  assert.equal(await has(free, 'layout'), lay(['n', 50], ['name', 0], ['count', 0]));
  batches = await sent(free, async () => {
    await layOut(free, user);
    await free.app('set', { defaultLayout: user.toReversed() });
    await free.app('again');
  });
  assert.deepEqual(written(batches, 'layout'), []);
  await sound(free);
  const none = await at({ onColumnsChange: 'hears' });
  batches = await sent(none, () => layOut(none, user));
  assert.deepEqual([await did(none), written(batches, 'layout')], [[`onColumnsChange ${JSON.stringify(user)} in render 0`], []]);
  const own = await at({ layout: 'signal' });
  await layOut(own, user);
  assert.deepEqual(await own.app('placed'), user);
  await sound(own);
});

test('a layout that comes later: a first one changes nothing, one that the app says is shown', async () => {
  const saved = [{ id: 'n', width: 50 }, { id: 'name', width: 0 }];
  const s = await at();
  assert.deepEqual(table(s).columns, ['Name', 'N', 'Count']);
  const batches = await sent(s, () => s.app('set', { defaultLayout: saved }));
  assert.deepEqual([written(batches, 'layout'), table(s).columns], [[], ['Name', 'N', 'Count']]);
  assert.deepEqual(await s.app('reported'), []);
  await s.app('set', { layout: saved });
  assert.deepEqual(table(s).columns, ['N', 'Name', 'Count']);
  await sound(s);
});

test('changes that come before the app\'s first answer: the last of them stays', async () => {
  const wide = (width) => [{ id: 'name', width }, { id: 'n', width: 50 }, { id: 'count', width: 0 }];
  const s = await at({ onColumnsChange: 'takes' });
  const batches = await sent(s, () => layOut(s, wide(80), wide(90), wide(100)));
  assert.equal((await did(s)).length, 3);
  // The user's own is not written; if anything is, it is the last.
  assert.deepEqual(written(batches, 'layout').filter((v) => v !== lay(['name', 100], ['n', 50], ['count', 0])), []);
  await s.app('again');
  assert.deepEqual(table(s).columns, ['Name', 'N', 'Count']);
  await sound(s);
});

test('two columns with one `cell` change places: the view goes with its own', async () => {
  const s = await at({ columns: ['same', 'second'] });
  const inColumn = () => widgets(s).filter((w) => /: \d+$/.test(w.text ?? '')).map((w) => w.parent?.match?.(/column: \w+\(\d+\)/)?.[0]);
  const before = inColumn();
  await s.app('set', { columns: ['second', 'same'] });
  await timer(s);
  assert.deepEqual([before.length, new Set(before).size, inColumn().length, new Set(inColumn()).size], [4, 1, 4, 1]);
  assert.notEqual(inColumn()[0], before[0]);
  await sound(s);
});

// ---------------------------------------------------------------------------
// Late events, StrictMode, and the rest of its props.

test('late: a press in a row that is gone is for nothing; one after a sort is for its item', async () => {
  for (const asOne of [true, false]) {
    const s = await at({ columns: ['name', 'late'], selection: 1, onSelect: 'takes' });
    await queued(s, [click('late 2'), click('late 2'), { cmd: 'header', column: 0 }, click('late 3')], { asOne });
    assert.deepEqual(await did(s), ['late 2', 'late 3']);
    assert.equal(names(s), 'ad');
    // The row that was at the top when the user chose it, not the one that is.
    await queued(s, [{ cmd: 'row', index: 0, do: 'click' }, { cmd: 'header', column: 0 }], { asOne });
    assert.deepEqual([await did(s), names(s), table(s).selected], [['onSelect 4 in render 0'], 'da', [1]]);
    await sound(s);
  }
});

test('StrictMode: the cells are there once, and the sort is taken once', async () => {
  const s = await at({ sort: null, onSort: 'takes' }, '&strict');
  await s.act(click('+2 count'));
  await header(s, 0);
  assert.deepEqual(await did(s), ['+2 count', `onSort ${JSON.stringify(UP)} in render 0`]);
  assert.deepEqual([names(s), cells(s)], ['abcd', ['a: 0', 'b: 1', 'c: 0', 'd: 0']]);
  await s.app('unmount');
  assert.deepEqual(widgets(s), []);
  await sound(s);
});

test('a ref scrolls, `empty` shows, an activation gets the keys, a disabled row does nothing', async () => {
  const s = await at({ items: some(200), empty: true, selectionMode: 'single' });
  await s.app('scrollTo', 150);
  assert.ok(table(s).top > 0 && cells(s).includes('n150: 0'), String(table(s).top));
  await s.app('set', { items: renamed(FOUR, 3, 'c', { off: true }) });
  await s.act({ cmd: 'row', index: 1, do: 'doubleClick' });
  await s.act({ cmd: 'row', index: 2, do: 'doubleClick' });
  assert.deepEqual(await did(s), ['open 2']);
  await s.app('set', { items: [] });
  assert.ok(texts(s).includes('Nothing here'));
  await sound(s);
});

test('what is wrong with its props throws while React renders', async () => {
  for (const [props, said] of [
    [{ columns: 'none' }, /needs 'columns'/],
    [{ columns: 1 }, /columns must be an array/],
    [{ columns: ['nothing'] }, /needs a 'cell' function/],
    [{ columns: ['noFunction'] }, /'view' of the column 'noFunction' must be a function/],
    [{ columns: ['name', 'shout'] }, /two columns have the id 'name'/],
    [{ selection: 1, multiSelection: [1] }, /not both/],
    [{ sort: 'name' }, /<Table> sort must be null/],
    [{ defaultSort: { column: 'name', direction: 'up' } }, /<Table> defaultSort must be null/],
    [{ layout: 'name' }, /<Table> layout must be an array/],
    [{ accessory: 'x' }, /has no prop 'accessory'/],
    [{ children: 'x' }, /takes its views as props/],
  ]) {
    const s = await at(props);
    assert.match(texts(s).join(), said);
    assert.deepEqual(widgets(s).filter((w) => w.kind === 'Table'), []);
  }
  // Of the data, when React commits: the cell says which prop to use.
  const s = await at({ columns: ['inCell'], items: FOUR.slice(1, 2) });
  assert.match((await s.app('reported')).join(), /a cell has no 'view' here: it is a prop of the column/);
});

test('4: nothing is held after 250 pages have scrolled by, nor when the table goes', async () => {
  const s = await at({ items: some(1000), columns: ['name', 'only', 'some'], rowHeight: 32 });
  const start = await s.app('held');
  const nodes = (await s.app('audit')).here;
  for (let step = 0; step < 250; step++) {
    s.command({ cmd: 'scrollRows', top: (step * 44) % 980 });
    await timer(s);
  }
  s.command({ cmd: 'scrollRows', top: 0 });
  await timer(s);
  assert.deepEqual(await s.app('held'), start);
  assert.equal((await s.app('audit')).here, nodes);
  await s.app('set', { shown: false });
  assert.deepEqual([texts(s), (await s.app('held')).cells], [[], 0]);
  await sound(s);
  const { held } = await s.close();
  assert.ok(Object.values(held).every((n) => n === 0), JSON.stringify(held));
});

// ---------------------------------------------------------------------------
// The rows of a `RowStore`.

// The app's functions are the same at each render: with new ones, as when they are
// written in place, every row is made again anyway, and this would show nothing.
const ofStore = (props, more = '') => at({ items: 'store', ...props }, `&store=${encodeURIComponent(JSON.stringify(FOUR))}${more}`);
for (const strict of ['', '&strict']) {
  test(`a row of a RowStore goes on following the signal that \`disabled\` reads once the parent has rendered${strict}`, async () => {
    const s = await ofStore({ columns: ['name'], disabled: 'signal', defaultSelection: 2 }, strict);
    const disabled = () => FOUR.filter((_, i) => !table(s).rows[i].enabled).map((it) => it.id);
    for (const [id, selected] of [[3, [1]], [2, []], [null, []]]) {
      await s.app('again');
      await s.app('lock', id);
      assert.deepEqual([disabled(), table(s).selected], [id === null ? [] : [id], selected], `row ${id}`);
    }
    await sound(s);
  });

  test(`so do the text and the view of its cells${strict}`, async () => {
    const s = await ofStore({ columns: ['follows', 'n'] }, strict);
    for (const word of ['x', 'y']) {
      await s.app('again');
      await s.app('word', word);
      assert.equal(names(s), FOUR.map((it) => `${it.name} ${word}`).join(''));
      assert.deepEqual(texts(s).filter((t) => / is /.test(t)).sort(), FOUR.map((it) => `${it.name} is ${word}`).sort());
    }
    await sound(s);
  });
}

const TURNS = {
  'an item changes, with its text': { items: renamed(FOUR, 2, 'x') },
  'the columns change places': { columns: ['count', 'name', 'n'] },
  'it is sorted, and one comes': { sort: UP, items: [...FOUR, { id: 5, name: 'bb' }] },
};
for (const [name, change] of Object.entries(TURNS)) {
  test(`6: ${name}: an op refused at any place of any batch of it leaves the same on screen`, async () => {
    const play = async (batch, place) => {
      const s = await at({ sort: null });
      await s.act(click('+3 count'));
      const mark = await s.app('mark');
      if (batch !== null) await s.app('inject', batch, place);
      await s.app('set', change);
      const saw = { after: seen(s), sizes: (await s.app('since', mark)).map((b) => b.length) };
      await s.app('set', { items: renamed(FOUR, 3, 'z') });
      saw.next = seen(s);
      await sound(s);
      await s.close();
      return saw;
    };
    const good = await play(null);
    const wrong = [];
    for (const [batch, size] of good.sizes.entries()) {
      for (let place = 0; place <= size; place++) {
        const bad = await play(batch, place);
        for (const what of ['after', 'next']) {
          try {
            assert.deepEqual(bad[what], good[what]);
          } catch (e) {
            wrong.push(`op ${place} of ${size} in batch ${batch}, ${what}: ${e.message.slice(0, 600)}`);
          }
        }
      }
    }
    assert.ok(good.sizes.length > 0);
    assert.deepEqual(wrong, []);
  });
}
