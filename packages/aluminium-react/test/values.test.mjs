// Two-way props: who says what they are, the app or the user, for each of them and
// each change of that.
import { assert, open, sound, test } from './kit.mjs';

const WAYS = ['none', 'first A', 'first B', 'A', 'B'];
const isTheApps = (way) => way === 'A' || way === 'B';

/** The ops that write the prop `name`. */
const writes = (batches, name) =>
  batches.flat().filter((op) => op.SetCompositeProp?.name === name || (name === 'text' && (op.SetText || op.SetProp?.prop.Text !== undefined)) || op.SetRecord?.props.some(([part]) => part === name));

test('each two-way prop, from each way to say it to each other: only the app writes it, and no repair does for the user', async () => {
  const s = await open('parity.mjs');
  let count = 0;
  const wrong = [];
  for (const kind of await s.app('kinds')) {
    const names = await s.app('cases', kind);
    for (const [i, name] of names.entries()) {
      if (!(await s.app('info', i)).twoWay) continue;
      count++;
      let other;
      const step = async (way, second = false) => {
        const mark = await s.app('mark');
        other = await s.app('way', kind, i, way, second);
        return writes(await s.app('since', mark), name);
      };
      for (const from of WAYS) {
        for (const to of WAYS) {
          await s.app('hide');
          const what = `${kind} ${name}, ${from} to ${to}`;
          const [made, changed] = [await step(from), await step(to)];
          // A new sidebar has it in its record too, as in the signals API (parity.test.mjs).
          const once = kind === 'Sidebar' ? made.filter((op) => !op.SetRecord) : made;
          if (once.length !== (from === 'none' ? 0 : 1)) wrong.push(`${what}: made with ${JSON.stringify(made)}`);
          if (changed.length !== (isTheApps(to) && from !== to ? 1 : 0)) wrong.push(`${what}: ${JSON.stringify(changed)}`);
          // Another prop is lost, and all that is not the user's is written again.
          await s.app('lose', other, 'named', 1);
          const again = await step(to, true);
          if (isTheApps(to) ? again.length > 1 : again.length > 0) wrong.push(`${what}, repaired: ${JSON.stringify(again)}`);
        }
      }
    }
  }
  assert.deepEqual(wrong, [], `${wrong.length} wrong`);
  assert.ok(count >= 15, `${count} props`);
  assert.equal((await s.app('refusals')).length, count * WAYS.length ** 2, 'one prop was lost each time');
  console.log(`     ${count} props, ${WAYS.length ** 2} changes of each`);
  await s.app('unmount');
  await sound(s);
});
