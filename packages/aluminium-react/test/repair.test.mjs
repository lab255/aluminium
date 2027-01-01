// An op of the renderer's own that does not arrive, whichever it is. What it was
// about is made good once: the screen, the core's nodes and the next actions are
// those of a session that lost nothing. Where the core cannot say which node it
// was for, all in that window is made anew, and only the caret goes. If that is
// refused as well the app is told.
import { assert, click, labelled, open, queued, shown, sound, test, texts, type, until, widgets } from './kit.mjs';

const audited = async (s) => {
  const { here, lost, leaked } = await s.app('audit');
  assert.deepEqual([lost, leaked], [[], []], 'the nodes that the core has');
  return here;
};
const select = (s, label, index) => s.act({ cmd: 'select', id: labelled(s, label).id, index });

const SCENES = {
  'props, creates, inserts, moves and removes': { app: 'lab.mjs?scene=mixed', turn: (s) => s.app('turn'), next: (s) => s.act(click('+b')), state: true },
  'the same with text areas': { app: 'lab.mjs?scene=mixed&editor=TextArea', turn: (s) => s.app('turn'), next: (s) => s.act(click('+b')), state: true },
  'a text area, an image and shapes that change': { app: 'views.mjs?scene=all', turn: (s) => s.app('next'), next: (s) => s.act(type('Field', 'typed after')), state: true },
  'and some of them made anew': { app: 'views.mjs?scene=all', before: (s) => s.app('next'), turn: (s) => s.app('next'), next: (s) => s.act(type('Field', 'typed after')), state: true },
  'boxes in each other, with what is in them': { app: 'views.mjs?scene=boxes', turn: (s) => s.app('next'), next: (s) => s.act(type('Field', 'typed after')), state: true },
  'and those back': { app: 'views.mjs?scene=boxes', before: (s) => s.app('next'), turn: (s) => s.app('next'), next: (s) => s.act(type('Field', 'typed after')), state: true },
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
  const ops = at === null ? (await s.app('since', mark))[0].map((op) => Object.keys(op)[0]) : null;
  const [after, carets] = [shown(s), [focus()]];
  const here = await audited(s);
  if (at !== null) assert.ok((await s.app('reported')).length >= 1, 'the app hears of it');
  await scene.next(s);
  const next = [shown(s), scene.state ? await s.app('state') : null];
  carets.push(focus());
  await sound(s);
  await s.app('unmount').catch(() => {});
  const end = [texts(s), await audited(s)];
  await s.close();
  return { ops, carets, seen: { after, here, next, end } };
}

for (const [name, scene] of Object.entries(SCENES)) {
  for (const how of ['named', 'strange', 'nameless']) {
    test(`${name}: each op is lost, ${how}`, async () => {
      const good = await play(scene, null, how);
      // The caret goes with a window that is made anew: so it is where no node is
      // known here, or none any more.
      const blind = (at) => how === 'nameless' || ['RemoveNode', 'Focus'].includes(good.ops[at]);
      const wrong = [];
      // In parts of four: each has a session of its own.
      const places = Array.from({ length: good.ops.length }, (_, i) => i);
      while (places.length > 0) {
        await Promise.all(places.splice(0, 4).map(async (at) => {
          try {
            const { seen, carets } = await play(scene, at, how);
            assert.deepEqual(seen, good.seen);
            if (!blind(at)) assert.deepEqual(carets, good.carets);
          } catch (e) {
            wrong.push(`op ${at} of ${good.ops.length}: ${e.message}`);
          }
        }));
      }
      assert.deepEqual(wrong, []);
      console.log(`     ${good.ops.length} ops`);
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
  await s.app('lose', '"placeholder"', 'named', 1);
  await s.app('next');
  assert.equal(labelled(s, 'Field').placeholder ?? '', '');
  assert.equal(labelled(s, 'Field').id, id);
  assert.equal(labelled(s, 'Field').text, 'typed by the user');
  await sound(s);
});

const ANEW = 'all that a window or a dialog shows is made anew';
const BROKEN = 'a window or a dialog does not show what it should';
const count = async (s, what) => (await s.app('reported')).filter((t) => t.startsWith(what)).length;

test('nobody can say what was lost: that window is made anew once, and React goes on', async () => {
  const s = await open('lab.mjs?scene=label');
  await s.act(click('pulse 0'));
  await s.act(type('Field', 'typed by the user'));
  const { id } = labelled(s, 'Field');
  const mark = await s.app('mark');
  await s.app('lose', '"placeholder"', 'nameless', 1);
  await s.app('next');
  const field = labelled(s, 'Field');
  // State stays; what the user typed there was the control's own.
  assert.ok(texts(s).includes('pulse 1') && texts(s).includes('step 1'));
  assert.deepEqual([field.id === id, field.text, field.placeholder], [false, 'mine', 'odd']);
  assert.deepEqual([await count(s, ANEW), await count(s, BROKEN), (await s.app('since', mark)).length], [1, 0, 2]);
  await s.act(click('pulse 1'));
  assert.ok(texts(s).includes('pulse 2'));
  await sound(s);
});

test('and is lost again: it waits for the next change in that window', async () => {
  const s = await open('lab.mjs?scene=label');
  await s.app('lose', '"step ', 'nameless');
  const mark = await s.app('mark');
  await s.app('next');
  assert.deepEqual([await count(s, ANEW), await count(s, BROKEN), (await s.app('since', mark)).length], [1, 1, 2]);
  for (let i = 0; i < 3; i++) await s.act({ cmd: 'timers', ms: 5 });
  assert.equal((await s.app('since', mark)).length, 2, 'and nothing is sent until then');
  await s.app('lose', null);
  await s.act(click('pulse 0'));
  assert.ok(texts(s).includes('step 1') && texts(s).includes('pulse 1'));
  await sound(s);
  await s.app('unmount');
  assert.deepEqual(texts(s), []);
  await audited(s);
});

test('a loss that is heard of late, when the same component had other ops since', async () => {
  const s = await open('lab.mjs?scene=label');
  await s.app('hold');
  await s.app('lose', '"placeholder"', 'nameless', 1);
  await s.app('next');
  await s.act(click('pulse 0'));
  await s.app('release', true);
  assert.equal(labelled(s, 'Field').placeholder, 'odd');
  assert.equal(await count(s, ANEW), 1);
  await sound(s);
});

test('a window that had no op in that batch is left alone', async () => {
  const s = await open('lab.mjs?scene=label&second');
  const { id } = widgets(s).find((w) => w.text === 'In second');
  await s.app('lose', '"step ', 'nameless', 1);
  await s.app('next');
  assert.equal(await count(s, ANEW), 1);
  assert.equal(widgets(s).find((w) => w.text === 'In second').id, id);
  await sound(s);
});

test('a whole batch that no host can read: the same', async () => {
  const s = await open('lab.mjs?scene=mixed');
  const good = await open('lab.mjs?scene=mixed');
  await s.app('garble');
  for (const one of [s, good]) await one.app('turn');
  assert.deepEqual(shown(s), shown(good));
  for (const one of [s, good]) await one.act(click('+b'));
  assert.deepEqual([shown(s), await s.app('state')], [shown(good), await good.app('state')]);
  assert.equal(await count(s, ANEW), 1);
  await sound(s);
});

for (const how of ['named']) {
  test(`a text is lost twice, ${how}: the app is told once, which component and op; the next change of it tries again`, async () => {
    const s = await open('lab.mjs?scene=label');
    await s.app('lose', '"step ', how);
    await s.app('next');
    const said = async () => (await s.app('reported')).filter((t) => t.startsWith('<Text> does not show'));
    assert.equal((await said()).length, 1);
    assert.match((await said())[0], /the core refused \w+ twice/);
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
    // It is said once, of the outermost; and nothing of what only stands beside it.
    const said = (await s.app('reported')).filter((t) => / does not show/.test(t)).map((t) => t.split(' ')[0]);
    assert.deepEqual(said.toSorted(), ['<VStack>']);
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

}

for (const change of ['append', 'prepend', 'take']) {
  test(`what is lost twice is tried again with the next change beside it: ${change}`, async () => {
    // Nobody can say what it was: the text is missing from the window that was made anew.
    const s = await open('lab.mjs?scene=adds');
    await s.app('lose', '"name 1"', 'nameless', 2);
    await s.app('next');
    assert.deepEqual([texts(s).includes('name 1'), await count(s, BROKEN)], [false, 1]);
    await s.app(change);
    const rows = { append: ['row 0', 'row 1'], prepend: ['row first', 'row 0'], take: [] }[change];
    assert.deepEqual(texts(s).filter((t) => /^(name|row)/.test(t)), ['name 1', ...rows]);
    await sound(s);
    // The core names it: it is what the change is in.
    await s.app('lose', '"box 2"', 'named', 2);
    await s.app('next');
    assert.ok((await s.app('reported')).at(-1).startsWith('<Group> does not show'));
    const mark = await s.app('mark');
    await s.app({ append: 'append', prepend: 'take', take: 'append' }[change]);
    assert.ok(JSON.stringify(await s.app('since', mark)).includes('"box 2"'), 'it is written again');
    await sound(s);
  });
}

test('the core names the node of an op whose name it does not know: only that node is written again', async () => {
  const s = await open('lab.mjs?scene=adds');
  await s.act(type('draft', 'half a word'));
  const { id } = labelled(s, 'draft');
  for (const what of ['"hint 1"', '"name 2"', '"box 3"']) {
    await s.app('lose', what, 'strange', 1);
    await s.app('next');
  }
  const draft = labelled(s, 'draft');
  assert.deepEqual([draft.id, draft.text], [id, 'half a word']);
  assert.ok(texts(s).includes('name 3'));
  assert.equal(await count(s, ANEW), 0);
  assert.equal((await s.app('reported')).length, 3, 'the app hears of each');
  await sound(s);
});

test('so it is where that may have been of a record: the record and the rest', async () => {
  const s = await open('lab.mjs?scene=choices');
  await s.app('lose', '"AccessibilityRequired"', 'strange', 1);
  const mark = await s.app('mark');
  await s.app('show', 'b');
  assert.ok(JSON.stringify((await s.app('since', mark)).slice(1)).includes('{"AccessibilityRequired":true}'));
  assert.deepEqual([labelled(s, 'Choice').items, labelled(s, 'Choice').enabled], [['b one', 'b two', 'b three'], true]);
  assert.equal(await count(s, ANEW), 0);
  await select(s, 'Choice', 1);
  assert.deepEqual(await s.app('log'), ['b 1']);
  await sound(s);
});

for (const how of ['named', 'nameless', 'strange']) {
  test(`a removal is lost, ${how}: all is made anew without it; and lost twice, with the next change`, async () => {
    const s = await open('review.mjs?churn');
    await s.app('lose', '"RemoveNode"', how, 1);
    await s.app('churn', 1);
    assert.deepEqual(texts(s).sort(), ['generation 1', 'live 0']);
    assert.equal(await count(s, ANEW), 1);
    await audited(s);
    await s.app('lose', '"Remove', how, 2);
    await s.app('churn', 1);
    assert.ok(texts(s).includes('generation 1'), 'the core did not take it out');
    assert.deepEqual([await count(s, ANEW), await count(s, BROKEN)], [2, 1]);
    await s.app('unmount');
    assert.deepEqual(texts(s), []);
    await sound(s);
  });
}

test('a node that was put nowhere, and what was to take it out is lost as well: nothing is left', async () => {
  // Then the next change, or all of it goes.
  for (const next of [(s) => s.app('next'), async () => {}]) {
    for (const [first, second] of [['"InsertSlotChild"', '"RemoveNode"'], ['"InsertSlotChild"', '"RemoveChildren"'], ['"placeholder"', '"InsertSlotChild"'], ['"placeholder"', '"RemoveChildren"']]) {
      for (const how of ['named', 'nameless']) {
        const s = await open('lab.mjs?scene=label');
        await s.app('next');
        await s.app('lose', first, how, 1, second); // in the batch that repairs it, too
        await s.app('next');
        await next(s);
        await s.app('unmount');
        assert.deepEqual(texts(s), [], `${first}, ${second}, ${how}`);
        await audited(s);
        await s.close();
      }
    }
  }
});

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
