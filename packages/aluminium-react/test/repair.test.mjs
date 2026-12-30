// An op of the renderer's own that does not arrive, whichever it is. What it was
// about is made good once: the screen, the core's nodes and the next actions are
// those of a session that lost nothing. If that is refused as well the app is told.
import { assert, click, labelled, open, queued, shown, sound, test, texts, type, until, widgets } from './kit.mjs';

const audited = async (s) => {
  const { here, lost, leaked } = await s.app('audit');
  assert.deepEqual([lost, leaked], [[], []], 'the nodes that the core has');
  return here;
};
const select = (s, label, index) => s.act({ cmd: 'select', id: labelled(s, label).id, index });

const SCENES = {
  'props, creates, inserts, moves and removes': { app: 'lab.mjs?scene=mixed', turn: (s) => s.app('turn'), next: (s) => s.act(click('+b')), state: true },
  'the same back': { app: 'lab.mjs?scene=mixed', before: (s) => s.app('turn'), turn: (s) => s.app('turn'), next: (s) => s.act(click('+a')), state: true },
  'a removal, a creation, two moves, a label and a focus': { app: 'review.mjs?focus', turn: (s) => s.app('turn'), next: (s) => s.act(click('x0')), state: true },
  'an edit, a new order and a replacement': { app: 'editor.mjs', turn: (s) => s.app('show', [['d'], ['x'], ['b', 'B'], ['a']]), next: (s) => s.act(type('Name x', 'typed after')), state: true },
  'props given and taken back, and a container that goes': { app: 'lab.mjs?scene=label', turn: (s) => s.app('next'), next: (s) => s.act(click('pulse 0')) },
  'the same back, a container that comes': { app: 'lab.mjs?scene=label', before: (s) => s.app('next'), turn: (s) => s.app('next'), next: (s) => s.act(click('in it')).catch(() => s.act({ cmd: 'toggle', label: 'in it' })) },
  'slots by name': { app: 'lab.mjs?scene=slots', turn: (s) => s.app('next'), next: (s) => s.app('next') },
  'the fallback in a slot for one view': { app: 'lab.mjs?scene=slot&what=suspense', turn: (s) => s.app('suspend'), next: async (s) => (await s.app('resolve', 'done'), await until(s, () => texts(s).includes('done'), 'it comes back')) },
  'and what comes back there': { app: 'lab.mjs?scene=slot&what=activity', before: (s) => s.app('show', false), turn: (s) => s.app('show', true), next: (s) => s.act(click('pulse 0')) },
};

async function play(scene, at, how) {
  const s = await open(scene.app);
  await scene.before?.(s);
  const focus = () => s.command({ cmd: 'editing' })?.label;
  const mark = await s.app('mark');
  if (at !== null) await s.app('inject', 0, at, 1, how);
  await scene.turn(s);
  const size = at === null ? (await s.app('since', mark))[0].length : 0;
  const after = [shown(s), focus()];
  const here = await audited(s);
  if (at !== null) assert.ok((await s.app('reported')).length >= 1, 'the app hears of it');
  await scene.next(s);
  const next = [shown(s), focus(), scene.state ? await s.app('state') : null];
  await sound(s);
  await s.app('unmount').catch(() => {});
  const end = [texts(s), await audited(s)];
  await s.close();
  return { size, seen: { after, here, next, end } };
}

for (const [name, scene] of Object.entries(SCENES)) {
  for (const how of ['named', 'nameless']) {
    test(`${name}: each op is lost, ${how}`, async () => {
      const good = await play(scene, null);
      const wrong = [];
      // In parts of four: each has a session of its own.
      const places = Array.from({ length: good.size }, (_, i) => i);
      while (places.length > 0) {
        await Promise.all(places.splice(0, 4).map(async (at) => {
          try {
            assert.deepEqual((await play(scene, at, how)).seen, good.seen);
          } catch (e) {
            wrong.push(`op ${at} of ${good.size}: ${e.message}`);
          }
        }));
      }
      assert.deepEqual(wrong, []);
      console.log(`     ${good.size} ops`);
    });
  }
}

for (const how of ['named', 'nameless']) {
  test(`the app goes on for three turns before it hears of the loss, ${how}`, async () => {
    const run = async (at) => {
      const s = await open('lab.mjs?scene=mixed');
      if (at !== null) await s.app('inject', 0, at, 1, how);
      await s.app('turns', 3);
      const seen = [shown(s), await s.app('state'), await audited(s)];
      await s.app('unmount');
      seen.push(await audited(s));
      await s.close();
      return seen;
    };
    const good = await run(null);
    for (let at = 0; at < 16; at++) assert.deepEqual(await run(at), good, `op ${at}`);
  });
}

test('a prop is lost: the same widget gets it, with the draft and the caret in it', async () => {
  const s = await open('lab.mjs?scene=label');
  await s.act({ cmd: 'focus', label: 'Field' });
  await s.act(type('Field', 'typed by the user'));
  await s.act({ cmd: 'caret', label: 'Field', start: 5 });
  const [before, { id }] = [s.command({ cmd: 'editing' }), labelled(s, 'Field')];
  await s.app('lose', '"placeholder"', 'named', 1);
  await s.app('next');
  const field = labelled(s, 'Field');
  assert.deepEqual([field.id, field.text, field.placeholder], [id, 'typed by the user', 'odd']);
  assert.deepEqual(s.command({ cmd: 'editing' }), before);
  // And one that is taken back.
  await s.app('lose', '"placeholder"', 'nameless', 1);
  await s.app('next');
  assert.equal(labelled(s, 'Field').placeholder ?? '', '');
  assert.equal(labelled(s, 'Field').id, id);
  await sound(s);
});

for (const how of ['named', 'nameless']) {
  test(`a text is lost twice, ${how}: the app is told once, which component and op; the next change of it tries again`, async () => {
    const s = await open('lab.mjs?scene=label');
    await s.app('lose', '"step ', how);
    await s.app('next');
    const said = async () => (await s.app('reported')).filter((t) => t.startsWith('<Text> does not show'));
    assert.equal((await said()).length, 1);
    assert.match((await said())[0], /SetCompositeProp text/);
    const mark = await s.app('mark');
    // What changes elsewhere does not try again, and no boundary runs.
    await s.act(click('pulse 0'));
    assert.ok(texts(s).includes('step 0') && texts(s).includes('pulse 1'));
    assert.ok(!JSON.stringify(await s.app('since', mark)).includes('"step '));
    // Again, for the same reason: it was said.
    await s.app('next');
    assert.equal((await said()).length, 1);
    await s.app('lose', null);
    await s.app('next');
    assert.ok(texts(s).includes('step 3'));
    await sound(s);
  });

  test(`a new component is lost twice, ${how}: it goes, and another comes`, async () => {
    const s = await open('lab.mjs?scene=label');
    await s.app('next');
    // Whatever makes a container: the one that comes, and the one made for it.
    const container = '"CreateNode"';
    await s.app('lose', container, how, 2);
    await s.app('next');
    assert.ok(!texts(s).includes('even 2'));
    // Of what was there and only stands beside it nothing is said.
    const said = (await s.app('reported')).filter((t) => / does not show/.test(t)).map((t) => t.split(' ')[0]);
    assert.deepEqual(said.toSorted(), ['<Checkbox>', '<Text>', '<VStack>']);
    await s.app('next');
    await s.app('next');
    assert.ok(texts(s).includes('even 4'));
    await sound(s);
    await s.app('unmount');
    assert.deepEqual(texts(s), []);
    await audited(s);
  });

  test(`one that stays is lost twice, ${how}: it comes whole with the next change of what is in it`, async () => {
    const s = await open('lab.mjs?scene=label&stays');
    await s.app('next');
    await s.app('lose', '"CreateNode"', how, 2);
    await s.app('next');
    assert.ok(!texts(s).includes('even 2'));
    const mark = await s.app('mark');
    await s.act(click('pulse 0')); // another one's change does not try it again
    assert.ok(!JSON.stringify(await s.app('since', mark)).includes('CreateNode'));
    await s.app('next');
    assert.ok(texts(s).includes('even 3') && texts(s).includes('in it'));
    await audited(s);
    await s.app('unmount');
    assert.deepEqual(texts(s), []);
    await audited(s);
  });

  test(`a removal is lost, ${how}: it is taken out again; and lost twice, with the next one`, async () => {
    const s = await open('review.mjs?churn');
    await s.app('lose', '"RemoveNode"', how, 1);
    await s.app('churn', 1);
    assert.deepEqual(texts(s).sort(), ['generation 1', 'live 0']);
    await audited(s);
    await s.app('lose', '"RemoveNode"', how, 2);
    await s.app('churn', 1);
    assert.ok(texts(s).includes('generation 1'), 'the core did not take it out');
    assert.equal((await s.app('reported')).filter((t) => t.includes('still shown')).length, how === 'named' ? 1 : 2, 'nameless: what came with it was made anew');
    await s.app('unmount');
    assert.deepEqual(texts(s), []);
    await sound(s);
  });
}

test('the items of a select are lost twice: those of the record before stay, disabled, and the next change heals it', async () => {
  const s = await open('lab.mjs?scene=choices');
  await s.app('spoil', 'items', 'refused', 2);
  await s.app('show', 'b');
  const { items, enabled } = labelled(s, 'Choice');
  assert.deepEqual([items, enabled], [['a one', 'a two', 'a three'], false]);
  assert.ok((await s.app('reported')).some((t) => t.includes('ui.Select')));
  await s.app('show', 'c');
  assert.deepEqual([labelled(s, 'Choice').items, labelled(s, 'Choice').enabled], [['c one', 'c two', 'c three'], true]);
  await select(s, 'Choice', 2);
  assert.deepEqual(await s.app('log'), ['c 2']);
  await sound(s);
});

test('what the user does before the app hears of a loss counts once', async () => {
  const s = await open('review.mjs?churn');
  await s.app('inject', 0, 0, 1, 'nameless');
  await queued(s, [click('live 0'), () => s.app('churn', 1), click('live 0')]);
  assert.deepEqual(texts(s).sort(), ['generation 1', 'live 2']);
  await sound(s);
});

test('ids of what was taken out are not kept for a long life', async () => {
  const s = await open('lab.mjs?scene=churn');
  await s.app('renders', 2500);
  for (let i = 0; i < 2; i++) await s.act({ cmd: 'timers', ms: 5 });
  assert.ok((await s.app('leaving')) < 1100, String(await s.app('leaving')));
  await s.app('renders', 1200);
  await s.act({ cmd: 'timers', ms: 5 });
  assert.ok((await s.app('leaving')) < 1100, String(await s.app('leaving')));
  await sound(s);
});
