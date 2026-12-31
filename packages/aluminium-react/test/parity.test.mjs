// The catalogue: React sends for each kind and prop what the `aluminium`
// package sends for the same, and for a change only what changed.
import { assert, open, sound, test } from './kit.mjs';

test('every kind is there, but those whose rows come later', async () => {
  const s = await open('parity.mjs');
  assert.deepEqual((await s.app('missing')).sort(), ['CellGrid', 'Table']);
});

/** The ops for the thing itself: without its insertion where the test puts it. */
const own = (ops) => ops.filter((op) => !/^\{"Insert(Slot)?Child":\{.*"child":0/.test(op) && !/^\{"SetStyle":\{"id":99/.test(op));

/** An op, or the props that a record is made of. */
const parts = (op) => {
  const record = JSON.parse(op).SetRecord;
  return record ? record.props.map(([name, value]) => JSON.stringify({ SetCompositeProp: { id: record.id, name, value } })) : [op];
};

test('each prop of each kind: the same ops as its twin, one op for a change, one when it goes', async () => {
  const s = await open('parity.mjs');
  let count = 0;
  const wrong = [];
  const check = (what, f) => {
    try {
      f();
    } catch (e) {
      wrong.push(`${what}: ${e.message.slice(0, 1500)}`);
    }
  };
  const ops = async (f) => {
    const mark = await s.app('mark');
    await f();
    return s.app('plain', (await s.app('since', mark)).flat());
  };
  for (const kind of await s.app('kinds')) {
    const cases = await s.app('cases', kind);
    const alone = await s.app('twin', kind, 0);
    for (const i of cases.keys()) {
      const { name, twoWay, required, handler, anew, pairs, same } = await s.app('info', i);
      const what = `${kind} ${name ?? 'alone'}`;
      count++;
      const made = own(await ops(() => s.app('show', kind, i)));
      const twin = await s.app('twin', kind, i, { followed: twoWay });
      // The menu comes before the children in one and after them in the other.
      const inOrder = (all) => (name === 'contextMenu' ? all.toSorted() : all);
      check(what, () => assert.deepEqual(inOrder(made), inOrder(twin)));
      if (pairs > 1 && !same) {
        const second = await s.app('twin', kind, i, { followed: twoWay, second: true });
        // A select of other items and a web view of another page go as one op, the record.
        const sent = await ops(() => s.app('change', kind, i));
        const changed = sent.flatMap(parts);
        check(`${what}, changed`, () => {
          assert.equal(sent.length, 1, sent.join('\n'));
          // A sidebar's record is its rows and its footer, whichever changed.
          assert.equal(changed.length, sent[0].startsWith('{"SetRecord"') && kind === 'Sidebar' ? 2 : 1, changed.join('\n'));
          for (const one of changed) {
            // An editor's text is written with the edit that it answers.
            const op = one.replace(/^\{"SetText":.*$/, '');
            if (op === '' || (changed.length > 1 && op.endsWith('"value":"Null"}}'))) continue;
            assert.ok(second.includes(op), `${op} is not in\n${second.join('\n')}`);
          }
        });
        if (!required) {
          const gone = await ops(() => s.app('change', kind, i, 'none'));
          // What the core cannot take back is made anew.
          if (anew) check(`${what}, gone`, () => assert.deepEqual(own(gone), alone));
          else check(`${what}, gone`, () => twoWay ? assert.deepEqual(gone.filter((op) => !op.startsWith('{"Listen"')), [], 'it is the user\'s now') : assert.equal(gone.length, 1, gone.join('\n')));
        }
      }
      await s.app('hide');
      if (twoWay) {
        const first = own(await ops(() => s.app('show', kind, i, 'default')));
        const plain = await s.app('twin', kind, i);
        check(`${what}, as a first value`, () => assert.deepEqual(first, plain));
        await s.app('hide');
      }
      if (handler) check(what, () => assert.ok(made.some((op) => op.includes('"Listen"')), 'nobody listens'));
    }
  }
  assert.deepEqual(wrong.slice(0, 20), [], `${wrong.length} of ${count}`);
  assert.ok(count > 500, `${count} props`);
  console.log(`     ${count} props`);
  await sound(s);
});
