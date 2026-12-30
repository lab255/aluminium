// The cases of the review of the experiment (RX-0), on the package.
import { assert, click, labelled, open, queued, sound, test, texts, type, widgets } from './kit.mjs';

const enter = (query) => open(`review.mjs?${query}`);
const order = (s) => widgets(s).filter((w) => w.kind === 'Button' && w.parent.window === 1).sort((a, b) => a.frame[1] - b.frame[1]);
const refusals = async (s) => (await s.app('refusals')).length;

test('a removal, a creation, two moves, a label and a focus in one turn, refused at each op', async () => {
  let size = 0;
  for (let at = -1; at <= size; at++) {
    const s = await enter('focus');
    const before = new Map(order(s).map((w) => [w.text, w.id]));
    if (at >= 0) await s.app('inject', 0, at);
    const mark = await s.app('mark');
    await s.app('turn');
    const ops = at < 0 ? (await s.app('since', mark))[0] : await s.app('injected');
    size = ops.length;
    const named = ops.map((op) => Object.keys(op)[0]);
    assert.deepEqual([named[0], named.at(-1)], ['RemoveNode', 'Focus'], String(named));
    assert.ok(size >= 8, String(named));
    assert.equal(await refusals(s), at < 0 ? 0 : 1);
    assert.deepEqual(order(s).map((w) => w.text), ['d0', 'x0', 'a0', 'b0']);
    for (const w of order(s)) if (w.text !== 'x0') assert.equal(w.id, before.get(w.text));
    assert.ok(texts(s).includes('epoch-1'));
    assert.equal(s.command({ cmd: 'editing' })?.label, 'draft', `the focus, refused at ${at}`);
    await s.act(click('x0'));
    await s.act(click('d0'));
    assert.deepEqual((await s.app('state')).counts, { x: 1, d: 1 });
    assert.deepEqual(order(s).map((w) => w.text), ['d1', 'x1', 'a0', 'b0']);
    await sound(s);
    await s.close();
  }
});

test('an op is refused in each of three turns', async () => {
  const s = await enter('');
  await s.app('inject', 0, 0, 3);
  await s.app('turn');
  await s.act(click('b0'));
  await s.act(click('a0'));
  assert.equal(await refusals(s), 3);
  assert.ok(texts(s).includes('epoch-1'));
  assert.deepEqual((await s.app('state')).counts, { a: 1, b: 1 });
  assert.deepEqual(order(s).map((w) => w.text), ['d0', 'x0', 'a1', 'b1']);
  await sound(s);
});

for (const asOne of [true, false]) {
  test(`two windows: events before the app hears of the refusal, ${asOne ? 'in one batch' : 'as they come'}`, async () => {
    const s = await enter('two');
    assert.deepEqual((await s.app('log')).sort(), ['+leaf', '+leaf', '+window', '+window', '-leaf', '-window'].sort());
    await s.app('clearLog');
    await s.app('inject', 0, 0);
    await queued(s, [() => s.app('turn'), click('b0'), click('dismiss'), click('dismiss'), { cmd: 'close', window: 2 }, click('dismiss'), click('a0')], { asOne });
    assert.deepEqual(await s.app('log'), ['b', 'dismiss', '-leaf', '-window', 'a']);
    assert.deepEqual((await s.app('state')).counts, { a: 1, b: 1 });
    assert.deepEqual(s.command({ cmd: 'dump' }).windows.map((w) => w.id), [1]);
    assert.deepEqual(order(s).map((w) => w.text), ['d0', 'x0', 'a1', 'b1']);
    await sound(s);
    await s.app('unmount');
    assert.deepEqual(widgets(s), []);
    await sound(s);
  });
}

test('the user types on while a component renders', async () => {
  const s = await enter('slow');
  await s.act({ cmd: 'focus', label: 'slow' });
  s.command(type('slow', 'a'));
  await new Promise((r) => setTimeout(r, 100));
  for (const text of ['ab', 'abc', 'abcd']) s.command(type('slow', text));
  assert.equal(labelled(s, 'slow').text, 'abcd');
  await s.settle();
  assert.deepEqual(await s.app('log'), ['a', 'ab', 'abc', 'abcd']);
  assert.deepEqual([labelled(s, 'slow').text, await s.app('state'), s.command({ cmd: 'editing' }).label], ['ABCD', 'ABCD', 'slow']);
  await sound(s);
});

test('a controlled field shows the state, with a refused op beside its answer', async () => {
  const s = await open('lab.mjs?scene=field');
  await s.app('way', 'upper');
  await s.app('inject', 0, 0);
  await s.act(type('Field', 'test'));
  assert.equal(await refusals(s), 1);
  assert.deepEqual([labelled(s, 'Field').text, await s.app('state')], ['TEST', 'TEST']);
  await sound(s);
});

test('the root of a window that is closed stays closed', async () => {
  const s = await enter('two');
  await s.act({ cmd: 'close', window: 2 });
  await s.app('clearLog');
  const [held, mark] = [await s.app('held'), await s.app('mark')];
  await assert.rejects(s.app('lateRender'), /the window of this root is closed/);
  assert.deepEqual([await s.app('held'), await s.app('mark'), await s.app('log')], [held, mark, []]);
});

test('a refusal after a long life: a node that was replaced a thousand times', async () => {
  for (const at of [0, 1]) {
    const s = await enter('churn');
    await s.app('churn', 1000);
    await s.app('inject', 0, at);
    await s.app('churn', 1);
    await s.act(click('live 0'));
    assert.deepEqual(texts(s).sort(), ['generation 1001', 'live 1']);
    assert.equal(await refusals(s), 1);
    await sound(s);
    // And an ordinary click is one batch.
    const mark = await s.app('mark');
    await s.act(click('generation 1001'));
    assert.equal((await s.app('since', mark)).length, 1);
    await s.close();
  }
});
