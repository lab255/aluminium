// The text area, images, shapes, boxes, scroll views and spacers, which are builders in the `@able.online/aluminium` package.
// What each prop sends is in parity.test.mjs, their first values in values.test.mjs,
// typing in inputs.test.mjs, lost ops in repair.test.mjs.
import { assert, labelled, open, queued, sound, test, texts, TWICE, type, until, widgets } from './kit.mjs';

const idOf = (batches, wire) => batches.flat().find((op) => op.SetProp?.prop.AccessibilityLabel === wire).SetProp.id;

test('a text area tells of the keyboard and writes to its signal; a ref gives it the keyboard', async () => {
  const s = await open('views.mjs?scene=events');
  assert.equal(s.command({ cmd: 'editing' }).label, 'Before');
  await s.app('next'); // the handler is that of the last render
  await s.app('focus');
  assert.equal(s.command({ cmd: 'editing' }).label, 'Area');
  assert.deepEqual(await s.app('log'), ['focus true 1']);
  await s.act({ cmd: 'focus', id: labelled(s, 'Before').id });
  assert.deepEqual(await s.app('log'), ['focus true 1', 'focus false 1']);
  await s.act(type('Area', 'typed'));
  assert.equal(await s.app('text'), 'typed');
  await s.app('text', 'written');
  assert.equal(labelled(s, 'Area').text, 'written');
  await sound(s);
});

test('a shape tells of presses and drags as the builder does, unless it asks for others', async () => {
  for (const [query, mask] of [['', 3], ['&hover', 4]]) {
    const s = await open(`views.mjs?scene=events${query}`);
    const first = await s.app('since', 0);
    const id = idOf(first, 'Pad');
    assert.deepEqual(first.flat().filter((op) => op.SetProp?.prop.PointerEvents !== undefined).map((op) => op.SetProp), [{ id, prop: { PointerEvents: mask } }]);
    await s.app('tell', id, { Pointer: { phase: 'Down', x: 1, y: 2, button: 'Primary', modifiers: 1, click_count: 2 } });
    assert.deepEqual(await s.app('log'), [{ phase: 'down', x: 1, y: 2, button: 'primary', modifiers: 1, clickCount: 2, n: 0 }]);
    await s.close();
  }
});

test('a theme around a text area is given to it', async () => {
  const s = await open('views.mjs?scene=events');
  const ops = await s.app('since', 0);
  assert.deepEqual(ops.flat().filter((op) => op.SetTheme?.target.Node === idOf(ops, 'Themed')).length, 1);
});

test('new objects that say the same send nothing', async () => {
  const s = await open('views.mjs?scene=same');
  const mark = await s.app('mark');
  await s.app('next');
  assert.deepEqual(await s.app('since', mark), []);
});

test('a control that has to be made anew: the other nodes stay', async () => {
  const s = await open('views.mjs?scene=all');
  await s.app('next');
  const ids = () => Object.fromEntries(widgets(s).filter((w) => w.a11yLabel).map((w) => [w.a11yLabel, w.id]));
  await s.act(type('Free', 'typed'));
  const before = ids();
  await s.app('next'); // its font size goes, and the image is of a file again
  const after = ids();
  assert.deepEqual(Object.keys(before).filter((name) => before[name] !== after[name]).sort(), ['Free', 'Picture']);
  await sound(s);
});

test('what they do not take is refused while React renders, in words', async () => {
  const s = await open('views.mjs?scene=same');
  const path = { viewBox: [8, 8], d: 'M 0 0' };
  for (const [kind, props, words, ...children] of [
    ['Image', {}, "needs a 'src' or a 'symbol'"],
    ['Image', { src: 'a', symbol: 'b' }, 'not both'],
    ['Image', { src: null }, 'must not be null'],
    ['Image', { src: 'a', fit: 'wide' }, 'image fit'],
    ['Shape', {}, "needs a 'path'"],
    ['Shape', { path: { ...path, d: 'X' } }, 'invalid path'],
    ['Shape', { path, opacity: 'half' }, 'opacity'],
    ['TextArea', { placeholder: 'x' }, "has no prop 'placeholder'"],
    ['TextArea', { opacity: 1 }, "has no prop 'opacity'"],
    ['TextArea', { fontSize: null }, 'must not be null'],
    ['TextArea', { onInput: 1 }, 'must be a function'],
    ['TextArea', {}, 'takes no children', 'text'],
    ['TextArea', { onKeyDown: true }, "has no prop 'onKeyDown'"],
    ['Box', { background: 'red' }, 'invalid color'],
    ['Box', { background: null }, 'must not be null'],
    ['Box', { align: 'left' }, 'alignment'],
    ['Box', { padding: 'x' }, 'invalid edges'],
    ['Box', { cornerRadius: 'x' }, 'cornerRadius'],
    ['Box', { cornerRadius: null }, 'must not be null'],
    ['Box', { onClick: true }, "has no prop 'onClick'"],
    ['Scroll', { gap: 4 }, "has no prop 'gap'"],
    ['Scroll', {}, 'shows one view as its content, got 2', 'one', 'two'],
    ['Spacer', { width: 4 }, "has no prop 'width'"],
    ['Spacer', { size: 'x' }, 'invalid length'],
    ['Spacer', { tooltip: 'x' }, "has no prop 'tooltip'"],
    ['Spacer', {}, 'takes no children', 'text'],
  ]) {
    const said = await s.app('refusal', kind, props, ...children);
    assert.ok(said?.startsWith('TypeError: ') && said.includes(words), `${kind} ${JSON.stringify(props)}: ${said}`);
  }
  for (const [kind, props] of [['Shape', { path, fill: null, stroke: null, gradient: null }], ['TextArea', { text: null }], ['TextArea', { contextMenu: true }], ['Image', { symbol: 'star' }], ['Box', { material: null, shadow: null, a11yRange: null }], ['Scroll', {}], ['Spacer', { size: 0 }]]) {
    assert.equal(await s.app('refusal', kind, props), null, `${kind} ${JSON.stringify(props)}`);
  }
  await s.app('unmount');
  assert.deepEqual(await s.app('reported'), []);
  const { here, leaked } = await s.app('audit');
  assert.deepEqual([here, leaked], [1, []]);
});

test('a late edit of a text area that has gone is for nobody', async () => {
  const s = await open('views.mjs?scene=events');
  await queued(s, [type('Area', 'late'), () => s.app('unmount')]);
  assert.equal(await s.app('text'), 'of a signal');
  assert.deepEqual(await s.app('reported'), []);
  await sound(s);
});

test('a box tells of all that happens to it, to the handlers of the last render', async () => {
  const s = await open('views.mjs?scene=box');
  await s.app('next');
  const { id } = labelled(s, 'Box');
  await s.act({ cmd: 'clickId', id });
  await s.app('focus');
  assert.equal(s.command({ cmd: 'editing' }).label, 'Box');
  await s.act({ cmd: 'key', window: 1, key: { Character: 'x' }, modifiers: 1 });
  const node = idOf(await s.app('since', 0), 'Box');
  await s.app('tell', node, { HoverChanged: true });
  await s.app('tell', node, { AccessibilityAdjusted: 3 });
  await s.app('tell', node, { Pointer: { phase: 'Up', x: 1, y: 2, button: 'Primary', modifiers: 0, click_count: 1 } });
  const said = await s.app('log');
  assert.deepEqual(said, [
    ['invoke', 1], ['focus', true, 1], ['key', { key: { Character: 'x' }, modifiers: 1 }, 1], ['hover', true, 1], ['adjust', 3, 1],
    ['pointer', { phase: 'up', x: 1, y: 2, button: 'primary', modifiers: 0, clickCount: 1 }, 1],
  ]);
  await queued(s, [{ cmd: 'clickId', id }, () => s.app('unmount')]);
  assert.deepEqual((await s.app('log')).length, said.length, 'a late click is for nobody');
  await sound(s);
});

test('a box takes the keyboard while it is clicked or takes keys, whatever `focusable` was', async () => {
  const s = await open('views.mjs?scene=box&bare');
  const takes = async () => {
    await s.act({ cmd: 'focus', id: labelled(s, 'Before').id });
    await s.app('focus');
    return s.command({ cmd: 'editing' })?.label === 'Box';
  };
  for (const [props, wanted] of [[{}, false], [{ focusable: true }, true], [{}, false], [{ onInvoke: true }, true], [{ onInvoke: true, focusable: false }, false], [{ onInvoke: true }, true], [{}, false]]) {
    await s.app('give', props);
    assert.equal(await takes(), wanted, JSON.stringify(props));
  }
  await sound(s);
});

test('however a box changes, what is in it stays; only its role cannot be taken back', async () => {
  const s = await open('views.mjs?scene=box&bare');
  await s.act(type('Inside', 'typed'));
  const inside = () => widgets(s).find((w) => w.a11yLabel === 'Inside');
  const { id } = inside();
  const all = {
    background: '#112233', borderColor: '#112233', borderWidth: 2, cornerRadius: 4, material: 'sidebar', shadow: { color: '#000000', blur: 2 }, opacity: 0.5, focusable: true, focusRing: 'hidden', onInvoke: true,
    pointerEvents: { hover: true }, padding: 8, gap: 4, align: 'center', justify: 'end', cursor: 'grab', tooltip: 'tip', hidden: true, width: 100, contextMenu: true,
  };
  for (const props of [all, {}, { cornerRadius: { topLeft: 8 } }, { cornerRadius: 3 }, {}]) {
    await s.app('give', props);
    assert.deepEqual([inside().id, inside().text], [id, 'typed'], JSON.stringify(props));
  }
  const { background, frame } = labelled(s, 'Box');
  await s.app('give', { a11yRole: undefined });
  assert.notEqual(inside().id, id);
  // And it looks as one that never had any of these.
  assert.deepEqual({ background, frame }, { background: [0, 0, 0, 0], frame: labelled(s, 'Box').frame });
  await sound(s);
});

test('a scroll view shows one view, whatever that waits for', async () => {
  let s = await open('views.mjs?scene=scroll');
  await s.app('next');
  assert.deepEqual(texts(s), ['own', 'through 1', 'left', 'right', 'at 1']); // in the order they were made
  await sound(s);

  s = await open('views.mjs?scene=scroll&what=suspense');
  await s.act(type('Kept', 'typed'));
  const { id } = labelled(s, 'Kept');
  await s.app('suspend');
  assert.ok(texts(s).includes('waits') && labelled(s, 'Kept').hidden);
  await s.app('resolve');
  await until(s, () => !texts(s).includes('waits'), 'it is back');
  assert.deepEqual([labelled(s, 'Kept').id, labelled(s, 'Kept').text], [id, 'typed']);
  await sound(s);

  s = await open('views.mjs?scene=scroll&what=activity');
  const x = (word) => widgets(s).find((w) => w.text === word).frame[0];
  const apart = x('right') - x('left');
  await s.app('show', false);
  assert.ok(labelled(s, 'In it').hidden && x('right') - x('left') < apart - 100, 'a hidden spacer takes no space');
  await s.app('show', true);
  assert.ok(!labelled(s, 'In it').hidden && x('right') - x('left') === apart);
  await sound(s);
});

test('a scroll view takes the space there is, or its size; a box fills its window', async () => {
  const height = async (query, label) => labelled(await open(`views.mjs?scene=${query}`), label).frame[3];
  assert.ok((await height('scroll', 'View')) > 400);
  assert.equal(await height('scroll&sized', 'View'), 100);
  assert.equal(await height('none', 'Fills'), 600);
});

test('nothing is held of those that went', async () => {
  const s = await open('views.mjs?scene=churn');
  const before = await s.app('held');
  await s.app('renders', 300);
  assert.deepEqual(await s.app('held'), before);
  const { of, left } = await s.app('kept', 100);
  console.log(`     ${left} of ${of} are still there`);
  assert.ok(of > 1250 * TWICE && left <= 100, `${left} of ${of}`);
  await s.app('unmount');
  assert.equal((await s.app('held')).nodes, 1);
  await sound(s);
});
