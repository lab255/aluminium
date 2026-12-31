// Controlled text on the real core: what the field shows, its caret and focus, a slow worker,
// an input method, and a transition that a newer edit overtakes.
import { assert, labelled, open, queued, sound, test, texts, until } from './kit.mjs';

const type = (text) => ({ cmd: 'type', label: 'Field', text });
const field = (s) => labelled(s, 'Field').text;

for (const [editor, of] of [['', ''], ['&editor=TextArea', ', in a text area']]) {
  for (const [way, want] of Object.entries({ takes: 'two edits', refuses: 'start', upper: 'TWO EDITS', limits: 'two ed', transition: 'two edits' })) {
    for (const asOne of [true, false]) {
      test(`5: two edits before the app answers, ${way}, ${asOne ? 'one batch' : 'two batches'}${of}`, async () => {
        const s = await open(`lab.mjs?scene=field${editor}`);
        await s.app('way', way);
        const mark = await s.app('mark');
        await queued(s, [type('two'), type('two edits')], { asOne });
        await until(s, () => field(s) === want, `${way}: ${field(s)}`);
        assert.equal(await s.app('state'), want);
        if (way !== 'transition') assert.equal((await s.app('since', mark)).length, asOne ? 1 : 2);
        await sound(s);
      });
    }
  }

  test(`5: a slow worker: the user types on while an edit is handled, and nothing typed is lost${of}`, async () => {
    const s = await open(`lab.mjs?scene=field${editor}`);
    await s.app('block', 60);
    s.command(type('a'));
    for (const text of ['ab', 'abc', 'abcd']) {
      await new Promise((r) => setTimeout(r, 25));
      s.command({ cmd: 'flush' }); // the core takes in what the app has sent so far
      assert.equal(field(s).length, text.length - 1, 'the field keeps what was typed');
      s.command(type(text));
    }
    await s.settle();
    assert.deepEqual([field(s), await s.app('state')], ['abcd', 'abcd']);
    assert.deepEqual(await s.app('log'), ['a', 'ab', 'abc', 'abcd']);
    await s.app('way', 'upper');
    s.command(type('x'));
    await new Promise((r) => setTimeout(r, 20));
    s.command(type('xy'));
    await s.settle();
    assert.deepEqual([field(s), await s.app('state')], ['XY', 'XY']);
    await sound(s);
  });

  test(`5: a write of the app that crosses an edit loses to it, and the app hears of the edit${of}`, async () => {
    const s = await open(`lab.mjs?scene=field${editor}`);
    await queued(s, [type('typed'), () => s.app('write', 'by the app')]);
    assert.deepEqual([field(s), await s.app('state')], ['typed', 'typed']);
  });

  test(`focus and caret: an accepted edit leaves them, so does a new order; a ref gives the focus${of}`, async () => {
    const s = await open(`lab.mjs?scene=field${editor}`);
    await s.app('focus');
    assert.equal(s.command({ cmd: 'editing' }).label, 'Field');
    await s.act(type('some words'));
    await s.act({ cmd: 'caret', label: 'Field', start: 4, end: 7 });
    const editing = () => s.command({ cmd: 'editing' });
    const before = editing();
    await s.app('order', ['Other', 'Field']);
    assert.deepEqual(editing(), before, 'moved');
    await s.app('order', ['Field', 'Other']);
    assert.deepEqual(editing(), before, 'moved back');
    await s.app('write', 'some words'); // what it shows already
    assert.deepEqual(editing(), before);
    await s.app('write', 'other');
    console.log('     after a write of another text, the selection is', JSON.stringify(editing().selection));
    assert.equal(editing().label, 'Field', 'the focus stays');
    await s.app('order', ['Other']);
    console.log('     after its removal, the focus is', JSON.stringify(editing()));
    await sound(s);
  });

  const compose = (text) => ({ cmd: 'compose', label: 'Field', text });
  test(`5, IME: composing and committing in a field that takes the text${of}`, async () => {
    const s = await open(`lab.mjs?scene=field${editor}`);
    await s.app('focus');
    await s.act(compose('k'));
    await s.act(compose('か'));
    assert.deepEqual([field(s), s.command({ cmd: 'editing' }).composing], ['か', true], 'the composition goes on');
    await s.act(type('蚊'));
    assert.deepEqual([field(s), await s.app('state'), s.command({ cmd: 'editing' }).composing], ['蚊', '蚊', false]);
    await sound(s);
  });

  for (const [way, held, end] of [['refuses', 'か', 'start'], ['upper', 'ka', 'KA']]) {
    test(`5, IME: a field that ${way}: the write waits for the composition, and its commit is answered${of}`, async () => {
      const s = await open(`lab.mjs?scene=field${editor}`);
      await s.app('focus');
      await s.app('way', way);
      await s.act(compose(held[0]));
      await s.act(compose(held));
      assert.deepEqual([field(s), s.command({ cmd: 'editing' }).composing], [held, true], 'nothing is written into it');
      await s.act(type(held)); // the driver's `type` ends a composition as its commit
      assert.deepEqual([field(s), await s.app('state')], [end, end]);
      await sound(s);
    });
  }

  test(`a transition is overtaken by a newer edit: its result is never shown${of}`, async () => {
    const s = await open(`lab.mjs?scene=search${editor}`);
    const search = (text) => s.act({ cmd: 'type', label: 'Search', text });
    await search('a');
    await until(s, async () => (await s.app('asked')).includes('a'), 'the first question');
    assert.deepEqual([labelled(s, 'Search').text, texts(s).includes('nothing asked')], ['a', true], 'the edit is shown, the old results stay');
    await search('ab');
    await until(s, async () => (await s.app('asked')).includes('ab'), 'the second question');
    await s.app('answer', 'a', 'old');
    await new Promise((r) => setTimeout(r, 400));
    await s.settle();
    assert.ok(!texts(s).includes('found old'), JSON.stringify(texts(s)));
    await s.act({ cmd: 'click', label: 'Other' }); // an urgent update while it waits
    assert.equal(labelled(s, 'Search').text, 'from the app');
    await s.app('answer', 'ab', 'new');
    await until(s, () => texts(s).includes('found new'), 'the newer result');
    await sound(s);
  });
}
