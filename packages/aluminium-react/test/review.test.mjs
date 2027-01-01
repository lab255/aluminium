// The cases of the review of the experiment (RX-0), on the package.
import { assert, click, labelled, open, queued, sound, test, texts, TWICE, type, until, widgets } from './kit.mjs';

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
    assert.deepEqual((await s.app('log')).sort(), ['+leaf', '+window', ...(TWICE === 2 ? ['+leaf', '+window', '-leaf', '-window'] : [])].sort());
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

// The cases of the review of the package (RX-1).

test('a first value that is changed or taken away leaves the user\'s, and sends nothing', async () => {
  const s = await open('lab.mjs?scene=first');
  await s.act(type('Entry', 'mine'));
  await s.act({ cmd: 'toggle', label: 'Check' });
  const now = () => [labelled(s, 'Entry').text, widgets(s).find((w) => w.text === 'Check').checked];
  const mark = await s.app('mark');
  await s.app('show', { text: { defaultText: 'other' }, check: { defaultChecked: true } });
  await s.app('show', {});
  await s.app('show', { text: { defaultText: 'third' }, check: { defaultChecked: true } });
  await s.app('show', {});
  assert.deepEqual(now(), ['mine', false]);
  assert.deepEqual((await s.app('since', mark)).flat(), []);
  // The app takes over, also with what it was at first; and leaves it to the user again.
  await s.app('show', { text: { text: 'seed' }, check: { checked: true } });
  assert.deepEqual(now(), ['seed', true]);
  await s.app('show', { text: { text: 'the app\'s' }, check: { checked: false } });
  await s.app('show', { text: { defaultText: 'later' }, check: { defaultChecked: true } });
  assert.deepEqual(now(), ['the app\'s', false]);
  await sound(s);
});

for (const where of ['', '&named']) {
  test(`Suspense in a slot for one view shows its fallback, and what waits comes back as it was${where && ', a slot that is a prop'}`, async () => {
    const s = await open(`lab.mjs?scene=slot&what=suspense${where}`);
    await s.act(type('Draft', 'typed'));
    await s.act({ cmd: 'toggle', label: 'Tick' });
    const mark = await s.app('mark');
    for (const answer of ['one', 'two']) {
      await s.app('suspend');
      assert.deepEqual(texts(s).filter((t) => !t.startsWith('pulse')), ['waiting']);
      await sound(s);
      await s.app('resolve', answer);
      await until(s, () => texts(s).includes(answer), 'it comes back');
      assert.deepEqual(texts(s).filter((t) => !t.startsWith('pulse')), ['typed', 'Tick', answer]);
      assert.equal(widgets(s).find((w) => w.text === 'Tick').checked, true);
    }
    // Its nodes stay: all that is made and removed is the fallback, once for each time.
    const ops = (await s.app('since', mark)).flat();
    assert.equal(ops.filter((op) => op.CreateNode).length, 2);
    const made = ops.filter((op) => op.CreateNode).map((op) => op.CreateNode.id);
    assert.deepEqual(ops.filter((op) => op.RemoveNode).map((op) => op.RemoveNode.id), made);
    await sound(s);
  });

  test(`what waits from the start in a slot for one view${where && ' that is a prop'}`, async () => {
    const s = await open(`lab.mjs?scene=slot&what=first${where}`);
    assert.ok(texts(s).includes('waiting'));
    await s.app('resolve', 'there');
    await until(s, () => texts(s).includes('there'), 'it comes');
    assert.ok(!texts(s).includes('waiting'));
    await sound(s);
  });

  for (const what of ['activity', 'before']) test(`Activity in a slot for one view${where && ' that is a prop'}, ${what}: what is put away keeps its state, and what is beside it shows`, async () => {
    const s = await open(`lab.mjs?scene=slot&what=${what}${where}`);
    await s.act(type('Draft', 'typed'));
    await s.app('show', false);
    assert.deepEqual(texts(s).filter((t) => !t.startsWith('pulse')), ['instead']);
    await s.app('show', true);
    assert.deepEqual(texts(s).filter((t) => !t.startsWith('pulse')), ['typed', 'Tick', 'now']);
    await sound(s);
  });
}

for (const where of ['', '&named']) for (const place of ['', '&first']) {
  test(`a slot for one view that has a portal${place && ' given before it'}${where && ', a slot that is a prop'}: hidden, waiting and shown again in one flush, from each to each`, async () => {
    const s = await open(`lab.mjs?scene=flush${where}${place}`);
    const states = [0, 1, 2, 3].map((n) => ({ hidden: !!(n & 1), waits: !!(n & 2) }));
    const seen = () => texts(s).filter((t) => !t.startsWith('pulse'));
    const wants = ({ hidden, waits }) => (hidden ? ['portal'] : waits ? ['waiting'] : ['there']);
    for (const from of states) {
      for (const to of states) {
        for (const state of [from, to]) {
          await s.app('show', state);
          await until(s, () => String(seen()) === String(wants(state)), `${JSON.stringify([from, to])}: ${JSON.stringify(seen())}`);
        }
      }
    }
    assert.deepEqual(await s.app('reported'), []);
    await s.app('unmount');
    assert.deepEqual(texts(s), []);
    await sound(s);
  });
}

test('what waits in a VStack in such a slot keeps its native controls too', async () => {
  const s = await open('lab.mjs?scene=slot&what=suspense&stacked');
  await s.act(type('Draft', 'typed'));
  const { id } = labelled(s, 'Draft');
  await s.app('suspend');
  assert.ok(texts(s).includes('waiting'));
  await s.app('resolve', 'one');
  await until(s, () => texts(s).includes('one'), 'it comes back');
  assert.deepEqual([labelled(s, 'Draft').id, labelled(s, 'Draft').text], [id, 'typed']);
  await sound(s);
});

test('of several Activities in a slot for one view the one that is not hidden shows', async () => {
  const s = await open('lab.mjs?scene=slot&what=two');
  for (const i of [2, 1, 0, 2, 0, 1]) {
    await s.app('show', i);
    assert.deepEqual(texts(s).filter((t) => !t.startsWith('pulse')), [`${i}`]);
  }
  await sound(s);
});

test('several that are not hidden in a slot for one view: the app is told, and one shows', async () => {
  const s = await open('lab.mjs?scene=slot&what=two');
  await s.app('show', 'all');
  assert.equal(texts(s).filter((t) => !t.startsWith('pulse')).length, 1);
  const reported = await s.app('reported');
  assert.equal(reported.length, 1);
  assert.match(reported[0], /<Inset> shows one view as its content, got 3: put them in a VStack/);
  await s.app('show', 1);
  assert.deepEqual(texts(s).filter((t) => !t.startsWith('pulse')), ['1']);
});

test('one that fails in a slot for one view: what comes beside it in that commit is put in at once', async () => {
  const s = await open('lab.mjs?scene=slot&what=bad');
  await s.app('show', false);
  assert.deepEqual(texts(s).filter((t) => !t.startsWith('pulse')), ['beside it']);
  assert.deepEqual(await s.app('refusals'), []);
  await sound(s, await s.app('told'));
});

test('a root that is closed keeps nothing of what it showed', async () => {
  const s = await open('retained.mjs');
  assert.equal(s.command({ cmd: 'editing' })?.label, 'Field');
  await s.act({ cmd: 'close', window: 2 });
  assert.deepEqual(await s.app('alive'), { reachable: false, kept: [] });
  await assert.rejects(s.app('lateRender'), /the window of this root is closed/);
  await sound(s);
});

test('a late call on the handle of what is gone does nothing and keeps nothing: a window, and a hundred dialogs', async () => {
  const s = await open('handles.mjs');
  await s.act({ cmd: 'close', window: 2 });
  const mark = await s.app('mark');
  assert.equal(await s.app('late'), 0, 'what waits');
  assert.deepEqual(await s.app('since', mark), []);
  await s.app('dropRoot');
  // The app has the handles still.
  assert.deepEqual(await s.app('alive', { models: 0, handles: 1 }), { models: 0, handles: 1, root: false });
  // As in the DOM: what is put into a component that is gone is not shown, and is no error.
  await s.app('portal');
  await s.act(click('n 0'));
  assert.ok(texts(s).includes('n 1') && !texts(s).some((t) => t.startsWith('put there')));
  await s.app('drop');
  // React may keep the last one that was there.
  const counts = [];
  for (const late of [false, true, true]) {
    await s.app('dialogs', late ? 50 : 10, late);
    const { models, handles } = await s.app('alive', { models: 1, handles: 1 });
    counts.push([models, handles]);
  }
  assert.ok(counts.flat().every((n) => n <= 1), JSON.stringify(counts));
  await sound(s);
});

for (const what of ['', '&announce']) test(`a commit that fails half-way, and has ${what ? 'something announced' : 'a toast shown'} at once: one batch, which takes back what it queued`, async () => {
  const s = await open(`lab.mjs?scene=half${what}`);
  const mark = await s.app('mark');
  await s.app('next');
  assert.deepEqual(texts(s), ['tells 1', 'caught: <Inset> shows one view as its content, got 2: put them in a VStack', ...(what ? [] : ['at once'])]);
  const batches = await s.app('since', mark);
  const withNodes = batches.filter((ops) => ops.some((op) => op.CreateNode || op.RemoveNode));
  assert.equal(withNodes.length, 1, JSON.stringify(batches.map((ops) => ops.map((op) => Object.keys(op)[0]))));
  // Where it is queued at all it goes again in that very batch.
  const [ops] = withNodes;
  const made = ops.find((op) => op.SetCompositeProp?.value.Text === 'never seen')?.SetCompositeProp.id;
  const inIt = ops.find((op) => op.InsertSlotChild?.child === made)?.InsertSlotChild.parent;
  if (made !== undefined) assert.ok(ops.some((op) => [made, inIt].includes(op.RemoveNode?.id)));
  await sound(s, await s.app('told'));
});

test('an element in a Text is refused: it has one style', async () => {
  const s = await open('lab.mjs?scene=invalid');
  await s.app('show', 'nested');
  assert.deepEqual(texts(s), ['outside', 'caught: <Text> takes no children but text']);
});
