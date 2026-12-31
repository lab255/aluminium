// A selection whose row is not there: it waits for its row, and is no reason for
// the app and the core to answer each other.
import { assert, open, sound, test } from './kit.mjs';

const some = (...ids) => ids.map((id) => ({ id, name: `n${id}` }));
const table = (s) => s.command({ cmd: 'table' });
const pick = (s, index, modifiers) => s.act({ cmd: 'row', index, do: 'click', ...(modifiers && { modifiers }) });

/** The rounds that go on by themselves: what is sent, rendered and heard once all is quiet. */
async function quiet(s, what) {
  for (let i = 0; i < 3; i++) await s.act({ cmd: 'timers', ms: 1 });
  const [mark, renders, heard] = [await s.app('mark'), await s.app('rendered'), (await s.app('log')).length];
  for (let i = 0; i < 5; i++) {
    await new Promise((r) => setTimeout(r, 2));
    await s.act({ cmd: 'timers', ms: 1 });
  }
  assert.deepEqual([await s.app('since', mark), (await s.app('rendered')) - renders, (await s.app('log')).length - heard], [[], 0, 0], `${what}: it goes on`);
}
/** What `onSelect` was told since the last call. */
const told = async (s) => {
  const log = (await s.app('log')).filter((l) => l.startsWith('select ')).map((l) => l.replace(/ in render .*/, '').slice(7));
  await s.app('clearLog');
  return log;
};

for (const source of ['an array', 'a RowStore']) {
  for (const several of [false, true]) {
    test(`a selection waits for its row, ${several ? 'several' : 'one'} of ${source}: the app hears once that it went, and nothing goes on`, async () => {
      for (const onSelect of [undefined, 'hears', 'takes']) {
        for (const strict of ['', '&strict']) {
          const items = some(1, 2);
          const store = source === 'a RowStore';
          const wish = several ? { multiSelection: [1, 3] } : { selection: 3 };
          const props = encodeURIComponent(JSON.stringify({ ...wish, onSelect, items: store ? 'store' : items }));
          const s = await open(`rows.mjs?props=${props}&store=${encodeURIComponent(JSON.stringify(items))}${strict}`);
          const show = (...ids) => (store ? s.app('store', 'setAll', some(...ids)) : s.app('set', { items: some(...ids) }));
          const selected = () => table(s).selected.map((i) => ids[i]);
          let ids = [1, 2];
          const rows = async (...next) => {
            await show(...next);
            ids = next;
          };
          const at = `${onSelect}${strict}`;
          const rest = several ? [1] : [];
          assert.deepEqual([selected(), await told(s)], [rest, []], `${at}: not there yet`);
          await quiet(s, `${at}: not there yet`);
          await rows(1, 2, 3);
          assert.deepEqual([selected(), await told(s)], [[...rest, 3], []], `${at}: it came`);
          await quiet(s, `${at}: it came`);
          await rows(2, 1);
          assert.deepEqual(selected(), rest, `${at}: it went`);
          await quiet(s, `${at}: it went`);
          assert.deepEqual(await told(s), onSelect ? [several ? '[1]' : 'null'] : [], `${at}: once`);
          await rows(3, 1, 2);
          const back = onSelect === 'takes' ? rest : [3, ...rest];
          assert.deepEqual([selected(), await told(s)], [back, []], `${at}: it is back`);
          await quiet(s, `${at}: it is back`);
          await sound(s);
          await s.close();
        }
      }
    });
  }
}

test('while its row is missing, the user selects another: the app takes it, or none stays and it still waits', async () => {
  for (const [onSelect, after] of [['hears', [[], [2]]], ['takes', [[1], [1]]]]) {
    const s = await open(`rows.mjs?props=${encodeURIComponent(JSON.stringify({ selection: 3, onSelect, items: some(1, 2) }))}`);
    await pick(s, 1);
    await quiet(s, onSelect);
    assert.deepEqual([table(s).selected, await told(s)], [after[0], ['2']], onSelect);
    await s.app('set', { items: some(1, 2, 3) });
    assert.deepEqual([table(s).selected, await told(s)], [after[1], []], onSelect);
    // One that is never there, given later, in place of one that is.
    await s.app('set', { selection: 9 });
    await quiet(s, onSelect);
    assert.deepEqual([table(s).selected, await told(s)], [[], []], onSelect);
    await sound(s);
  }
});

test('a first selection waits for its row until the user selects something', async () => {
  for (const [props, there] of [[{ defaultSelection: 3 }, [2]], [{ defaultMultiSelection: [1, 3] }, [0, 2]]]) {
    const start = async (items) => open(`rows.mjs?props=${encodeURIComponent(JSON.stringify({ ...props, items }))}`);
    const s = await start([]);
    await quiet(s, 'no rows');
    await s.app('set', { items: some(1, 2, 3) });
    assert.deepEqual(table(s).selected, there, 'they came');
    // From then on it is the user's: what went does not come back.
    await s.app('set', { items: some(1, 2) });
    await quiet(s, 'it went');
    await s.app('set', { items: some(1, 2, 3) });
    assert.deepEqual(table(s).selected, there.slice(0, -1));
    const user = await start(some(1, 2));
    await pick(user, 1);
    await user.app('set', { items: some(1, 2, 3) });
    assert.deepEqual(table(user).selected, [1], 'the user was first');
    await quiet(user, 'the user was first');
    await sound(user);
  }
  // One of two went, which is nothing that the user did: the other is waited for.
  const s = await open(`rows.mjs?props=${encodeURIComponent(JSON.stringify({ defaultMultiSelection: [1, 2, 3], items: some(1, 2) }))}`);
  await s.app('set', { items: some(2) });
  await s.app('set', { items: some(2, 3) });
  assert.deepEqual(table(s).selected, [0, 1]);
});

test('a selection that the mode does not allow, and a signal without its row, end too', async () => {
  for (const [props, is] of [
    [{ selection: 1, selectionMode: 'none' }, []],
    [{ multiSelection: [1, 2], selectionMode: 'none' }, []],
    [{ multiSelection: [2, 1], selectionMode: 'single' }, [1]],
    [{ multiSelection: [9, 2, 1], selectionMode: 'single' }, [1]],
  ]) {
    const s = await open(`rows.mjs?props=${encodeURIComponent(JSON.stringify({ ...props, onSelect: 'hears', items: some(1, 2) }))}`);
    await quiet(s, JSON.stringify(props));
    assert.deepEqual([table(s).selected, await told(s)], [is, []], JSON.stringify(props));
  }
  const s = await open(`rows.mjs?props=${encodeURIComponent(JSON.stringify({ selection: 'signal', onSelect: 'hears', items: some(1, 2) }))}`);
  await s.app('chosen', 3);
  await quiet(s, 'a signal');
  assert.deepEqual([table(s).selected, await s.app('chosen'), await told(s)], [[], null, ['null']], 'as in the signals API');
});

// ---------------------------------------------------------------------------
// A disabled row of a table: the core refuses its key though the row is there.

/** `onSelect` in table.mjs, since the last call. */
const heardByTable = async (s) => {
  const log = (await s.app('log')).filter((l) => l.startsWith('onSelect ')).map((l) => l.replace(/ in render .*/, '').slice(9));
  await s.app('clearLog');
  return log;
};
for (const how of ['a disabled row of an array', 'a signal that disables']) {
  test(`${how} is as one that is not there: the app hears once, and it is selected again once enabled`, async () => {
    for (const several of [false, true]) {
      for (const onSelect of [undefined, 'hears', 'takes']) {
        for (const strict of ['', '&strict']) {
          const bySignal = how !== 'a disabled row of an array';
          const at = `${several ? 'several' : 'one'}, ${onSelect}${strict}`;
          const items = (off) => some(1, 2, 3).map((it) => ({ ...it, off: off && it.id === 2 }));
          const props = { columns: ['name'], items: items(!bySignal), ...(bySignal && { disabled: 'signal' }), ...(several ? { multiSelection: [1, 2] } : { selection: 2 }), onSelect };
          const s = await open(`table.mjs?props=${encodeURIComponent(JSON.stringify(props))}${strict}`);
          const disable = (off) => (bySignal ? s.app('lock', off ? 2 : null) : s.app('set', { items: items(off) }));
          const rest = several ? [0] : [];
          const see = async (selected, heard, what) => {
            await quiet(s, `${at}: ${what}`);
            assert.deepEqual([table(s).selected, await heardByTable(s)], [selected, heard], `${at}: ${what}`);
          };
          if (!bySignal) await see(rest, [], 'disabled from the start');
          await disable(false);
          await see([...rest, 1], [], 'enabled');
          await disable(true);
          await see(rest, onSelect ? [several ? '[1]' : 'null'] : [], 'disabled while selected');
          await disable(false);
          await see(onSelect === 'takes' ? rest : [...rest, 1], [], 'enabled again');
          await sound(s);
          await s.close();
        }
      }
    }
  });
}

test('a first selection waits for its disabled row, and a table selects as a list where a row goes', async () => {
  const items = (off) => some(1, 2).map((it) => ({ ...it, off: off && it.id === 2 }));
  const first = await open(`table.mjs?props=${encodeURIComponent(JSON.stringify({ columns: ['name'], items: items(true), defaultSelection: 2 }))}`);
  await quiet(first, 'disabled');
  assert.deepEqual(table(first).selected, []);
  await first.app('set', { items: items(false) });
  assert.deepEqual(table(first).selected, [1]);
  const s = await open(`table.mjs?props=${encodeURIComponent(JSON.stringify({ columns: ['name'], items: some(1, 2), selection: 2, onSelect: 'hears' }))}`);
  await s.app('set', { items: some(1) });
  await quiet(s, 'it went');
  assert.deepEqual([table(s).selected, await heardByTable(s)], [[], ['null']]);
  await s.app('set', { items: some(1, 2) });
  assert.deepEqual([table(s).selected, await heardByTable(s)], [[1], []]);
  await sound(s);
});

// ---------------------------------------------------------------------------
// Sidebar.

const ALL = [{ key: 'a', title: 'A' }, { key: 'b', title: 'B', section: 'S' }, { key: 'c', title: 'C', section: 'S' }];
const without = (key) => ALL.filter((d) => d.key !== key);
const press = async (s, label) => {
  for (const phase of ['down', 'up']) await s.act({ cmd: 'pointer', label, phase });
};
const chosen = (s) => s.command({ cmd: 'a11y' }).split('\n').filter((l) => /\bselected\b/.test(l)).map((l) => /"(\w)/.exec(l)?.[1]);

test('Sidebar: a destination waits for its row, in a section or the footer, and nothing goes on', async () => {
  for (const where of ['items', 'footer']) {
    for (const signals of ['', '&signals']) {
      for (const [says, handler] of [['selected', undefined], ['selected', 'hears'], ['selected', 'takes'], ['defaultSelected', undefined], ['defaultSelected', 'hears']]) {
        const at = `${where}${signals} ${says} ${handler}`;
        const lists = where === 'items' ? { items: without('c') } : { items: [{ key: 'x', title: 'X' }], footer: without('c') };
        const s = await open(`sidebar.mjs?props=${encodeURIComponent(JSON.stringify({ ...lists, [says]: 'c', handler }))}${signals}`);
        const show = (list) => (signals ? s.app('list', where, list) : s.app('set', { [where]: list }));
        assert.deepEqual(chosen(s), [], at);
        await quiet(s, at);
        await show(ALL);
        assert.deepEqual(chosen(s), ['C'], `${at}: it came`);
        await quiet(s, `${at}: it came`);
        // A filter hides it: the core says nothing of that.
        await show(without('c'));
        assert.deepEqual(chosen(s), [], `${at}: it went`);
        await quiet(s, `${at}: it went`);
        await show(ALL);
        assert.deepEqual([chosen(s), await told(s)], [['C'], []], `${at}: it is back`);
        await press(s, 'A');
        assert.deepEqual(chosen(s), [says === 'selected' && handler !== 'takes' ? 'C' : 'A'], `${at}: the user`);
        assert.deepEqual(await told(s), handler ? ['a'] : []);
        await quiet(s, `${at}: the user`);
        await sound(s);
        await s.close();
      }
    }
  }
  // The user was first: a first value waits no longer.
  const s = await open(`sidebar.mjs?props=${encodeURIComponent(JSON.stringify({ items: without('c'), defaultSelected: 'c' }))}`);
  await press(s, 'A');
  await s.app('set', { items: ALL });
  assert.deepEqual(chosen(s), ['A']);
});
