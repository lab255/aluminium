// What the package has beside its components: hooks, dialogs, portals, themes, refs, `run`.
import { execFile } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { assert, click, labelled, open, queued, shown, sound, test, texts, TWICE, type, until, widgets } from './kit.mjs';

const scene = (name) => open(`package.mjs?scene=${name}`);
const told = (session) => session.app('log');

test('useSignal follows a signal and a computed, and renders only when the value changes', async () => {
  const s = await scene('signals');
  await s.app('clearLog');
  await s.app('set', 1);
  assert.deepEqual(texts(s).slice(0, 2), ['half is 0', 'count is 1']);
  assert.deepEqual(await told(s), [], 'half of 1 is still 0');
  await s.app('set', 4);
  assert.deepEqual(texts(s).slice(0, 2), ['half is 2', 'count is 4']);
  const scopes = async () => (await s.app('held')).scopes;
  const before = await scopes();
  await s.app('leave');
  assert.ok((await scopes()) < before, 'what followed the signal has ended');
  await s.app('set', 6);
  assert.deepEqual(texts(s)[0], 'half is 3');
  // A signal given as a prop is two-way.
  await s.act(type('Signal', 'typed'));
  assert.equal(await s.app('text'), 'typed');
  await s.app('text', 'written');
  assert.equal(labelled(s, 'Signal').text, 'written');
  await sound(s);
  await s.app('unmount');
  assert.equal((await s.app('held')).scopes, 1);
});

test('an app may import the package by its short name beside this one', async () => {
  const s = await scene('names');
  assert.deepEqual(texts(s).slice(0, 2), ['the same: true', 'count is 0']);
  await s.act(click('More'));
  assert.deepEqual(texts(s)[1], 'count is 1');
  await sound(s);
});

test('the window: its size, its breakpoint and its look are followed, its handle acts', async () => {
  const s = await scene('window');
  assert.deepEqual(texts(s), ['700 by 600, light', 'medium']);
  await s.app('clearLog');
  await s.act({ cmd: 'resize', window: 1, width: 720, height: 500 });
  assert.deepEqual(texts(s), ['720 by 500, light', 'medium']);
  assert.deepEqual(await told(s), [], 'the breakpoint is the same: nothing to render for it');
  await s.act({ cmd: 'resize', window: 1, width: 1200, height: 500 });
  assert.deepEqual(texts(s), ['1200 by 500, light', 'expanded']);
  await s.app('title', 'Another');
  assert.equal(s.command({ cmd: 'dump' }).windows[0].title, 'Another');
  await sound(s);
});

for (const query of ['', '&actions']) {
  test(`a dialog is open while it is shown${query && ', with buttons'}`, async () => {
    const s = await scene(`dialogs${query}`);
    const { nodes } = await s.app('held');
    for (const way of query ? ['Done', 'Cancel'] : ['Escape', 'Close it']) {
      await s.app('clearLog');
      const mark = await s.app('mark');
      await s.act(click('Ask'));
      const shows = (await s.app('since', mark)).flat().filter((op) => op.ShowDialog);
      assert.equal(shows.length, 1, 'StrictMode shows it once');
      assert.ok(texts(s).includes('Details'), texts(s).join());
      const n = +texts(s).find((t) => t.startsWith('in it')).slice(6);
      await s.act(click('More'));
      assert.ok(texts(s).includes(`in it ${n + 1}`) && texts(s).includes(`n is ${n + 1}`));
      await s.app('clearLog');
      if (way === 'Escape') await s.act({ cmd: 'key', window: 1, key: 'Escape', modifiers: 0 });
      else await s.act(click(way));
      await until(s, () => !texts(s).includes('Details'), 'it closes');
      const action = { Done: 0, Cancel: 1, Escape: null }[way];
      const log = await told(s);
      // Closed by the app it does not say so.
      assert.deepEqual(log.filter((l) => l.startsWith('closed')), way === 'Close it' ? [] : [`closed with ${action}, n is ${n + 1}`]);
      assert.equal(log.filter((l) => l === '-in it').length, 1);
      assert.equal((await s.app('held')).nodes, nodes, 'nothing of it is left');
      await sound(s);
    }
  });
}

test('a dialog says what the toolbar does as it opens, and not again', async () => {
  const opened = async (s) => {
    const mark = await s.app('mark');
    await s.act(click('Ask'));
    return (await s.app('since', mark)).flat().filter((op) => op.ShowDialog).map(({ ShowDialog }) => ShowDialog.dialog.toolbar);
  };
  const s = await scene('dialogs&toolbar=active');
  assert.deepEqual(await opened(s), ['Active']);
  const mark = await s.app('mark');
  await s.app('toolbar', 'blocked');
  assert.deepEqual((await s.app('since', mark)).flat(), []);
  await s.act(click('Close it'));
  await until(s, () => !texts(s).includes('Details'), 'it closes');
  assert.deepEqual(await opened(s), ['Blocked']);
  await sound(s);
  assert.deepEqual(await opened(await scene('dialogs')), ['Blocked'], 'unless it is said');
});

test('a dialog goes with the component that shows it, and is there from the first frame', async () => {
  const s = await scene('dialogs&open');
  assert.ok(texts(s).includes('Details'));
  await s.app('clearLog');
  await s.app('leave');
  assert.deepEqual(texts(s), ['gone']);
  assert.deepEqual((await told(s)).filter((l) => l.startsWith('closed')), []);
  await sound(s);
  // The window closes under one.
  const t = await scene('dialogs&open');
  const { held, log } = await t.close();
  assert.equal(held.nodes, 0);
  assert.equal(log.filter((l) => l === '-in it').length, TWICE, 'once by StrictMode, once for good');
});

test('a portal: into the children of a component, into a slot, from one to the other', async () => {
  const s = await scene('portals');
  const middle = (w) => w.frame[1] + w.frame[3] / 2;
  const where = () => {
    const all = new Map(widgets(s).map((w) => [w.id, w]));
    const w = [...all.values()].find((w) => w.text.startsWith('carried'));
    return w && (Math.abs(middle(w) - middle([...all.values()].find((w) => w.text === 'left'))) < 5 ? 'bar' : 'box');
  };
  await s.app('to', 'box');
  assert.equal(where(), 'box');
  await s.act(click('carried 0'));
  assert.ok(texts(s).includes('carried 1'), 'its events are as anywhere');
  await s.app('to', 'bar');
  assert.equal(where(), 'bar');
  await s.app('next');
  assert.ok(texts(s).includes('carried 2'));
  await sound(s);
  await s.app('to', null);
  assert.equal(where(), undefined);
  await s.app('to', 'box');
  await sound(s);
  await s.app('unmount');
  assert.equal((await s.app('held')).nodes, 1);
  await sound(s);
});

test('a portal to no place says so', async () => {
  for (const [to, message] of [['wrong', /<StatusBar> has no slot 'middle'/], ['none', /its place is a component's ref/]]) {
    const s = await scene('portals');
    await s.app('to', to).catch(() => {});
    assert.ok(s.errors > 0);
    assert.deepEqual(widgets(s), []);
    assert.match((await s.app('reported')).join(), message);
    await s.close();
  }
});

test('ThemeScope: a theme for each thing directly in it, and none when it goes', async () => {
  const s = await scene('themes');
  const themes = async (mark) => (await s.app('since', mark)).flat().filter((op) => op.SetTheme).map((op) => JSON.stringify(op.SetTheme.theme));
  const first = await themes(0);
  assert.equal(first.length, 3, first.join('\n'));
  assert.equal(new Set(first).size, 1);
  let mark = await s.app('mark');
  await s.app('theme', 'adwaita');
  assert.equal((await themes(mark)).length, 3);
  const ids = () => widgets(s).map((w) => w.id);
  const before = ids();
  mark = await s.app('mark');
  await s.app('theme', 'adwaita');
  assert.deepEqual(await themes(mark), []);
  assert.deepEqual(ids(), before);
  await sound(s);
});

test('refs and autoFocus: a handle while it is shown, and what is written before the core has it', async () => {
  const s = await scene('refs');
  assert.deepEqual(await s.app('refs'), [false, false]);
  await s.app('open', true);
  assert.equal(s.command({ cmd: 'editing' }).label, 'Second');
  assert.deepEqual(await s.app('refs'), [true, true]);
  await s.app('focus');
  assert.equal(s.command({ cmd: 'editing' }).label, 'Third');
  const mark = await s.app('mark');
  await s.app('write', 'later\n');
  assert.match(JSON.stringify(await s.app('since', mark)), /append.*later/);
  assert.match(JSON.stringify(await s.app('since', 1)), /append.*from an effect/);
  await s.app('open', false);
  assert.deepEqual(await s.app('refs'), [false, false]);
  await sound(s);
});

test('an alert and a toast from a handler: each once, and what follows is rendered', async () => {
  const s = await scene('actions');
  await s.act(click('Alert'));
  assert.ok(texts(s).includes('said asked'));
  await s.act({ cmd: 'alert', title: 'Sure?', button: 1 });
  await until(s, () => texts(s).includes('said 1'), 'the answer');
  await s.act(click('Toast'));
  assert.ok(texts(s).includes('said toasted') && texts(s).includes('Saved'), texts(s).join());
  await s.act(click('Undo'));
  assert.ok(texts(s).includes('said undone'));
  assert.deepEqual(await s.app('flush'), ['undone', 7, 'flushed']);
  await sound(s);
});

test("updates: 'sync' renders in the turn, 'react' when React has time; a handler's in both before the next event", async () => {
  for (const [updates, order] of [['sync', ['shows 1', 'turn over']], ['react', ['turn over', 'shows 1']]]) {
    const s = await scene(`later&updates=${updates}`);
    await s.app('clearLog');
    await s.app('next');
    await until(s, () => texts(s).includes('n is 1'), updates);
    assert.deepEqual(await told(s), order, updates);
    const mark = await s.app('mark');
    await queued(s, [click('+1'), click('+1')]);
    assert.ok(texts(s).includes('n is 3'));
    assert.equal((await s.app('since', mark)).length, 1);
    await sound(s);
    await s.close();
  }
  await assert.rejects(scene('later&updates=never'), /invalid updates "never"/);
});

test('render() on the root shows another element', async () => {
  const s = await scene('window');
  await s.app('render', 'instead');
  assert.deepEqual(texts(s), ['instead']);
  await sound(s);
});

test('what is wrong is said in words', async () => {
  for (const [what, message] of [['div', /<div> is nothing that Aluminium shows/], ['theme', /windows95/], ['signal', /expected a signal or a computed/]]) {
    const s = await scene(`wrong&what=${what}`);
    assert.ok(s.errors > 0, what);
    assert.match((await s.app('reported')).join(), message);
    await s.close();
  }
});

test('the first frame of two alike is the same', async () => {
  const [a, b] = [await scene('themes'), await scene('themes')];
  assert.deepEqual(shown(a), shown(b));
});

test('a `default…` prop counts once: another one later changes nothing', async () => {
  const s = await open('package.mjs?scene=brief');
  const mark = await s.app('mark');
  await s.app('next');
  assert.equal(labelled(s, 'Draft').text, 'first 1');
  assert.equal(await s.app('mark'), mark, 'nothing is sent');
  await sound(s);
});

test('a signal given as a prop is followed for as long as its component is there', async () => {
  const s = await open('package.mjs?scene=brief');
  const { scopes } = await s.app('held');
  await s.app('set', 1);
  assert.equal(widgets(s).find((w) => w.text === 'Follows').enabled, false);
  await s.app('leave');
  assert.equal((await s.app('held')).scopes, scopes - 1);
  const mark = await s.app('mark');
  await s.app('set', 2);
  assert.equal(await s.app('mark'), mark, 'nothing is sent');
  await sound(s);
});

test('a dialog that goes in the turn it came in is never shown', async () => {
  const s = await open('package.mjs?scene=brief');
  const mark = await s.app('mark');
  await s.app('blink');
  assert.deepEqual((await s.app('since', mark)).flat().filter((op) => /Dialog|Window/.test(JSON.stringify(op))), []);
  assert.ok(!texts(s).includes('in it'));
  await sound(s);
});

for (const name of ['aluminium-react', 'aluminium-ts']) {
  test(`the project's licence is in the package ${name}`, async () => {
    const dir = new URL(`../../${name}/`, import.meta.url);
    const text = (url) => readFileSync(url, 'utf8').replaceAll('\r\n', '\n');
    assert.equal(text(new URL('LICENSE', dir)), text(new URL('../../LICENSE', dir)));
    const [command, first] = process.platform === 'win32' ? ['cmd.exe', ['/c', 'npm']] : ['npm', []];
    const cache = mkdtempSync(join(tmpdir(), 'npm-pack-'));
    const env = { ...process.env, npm_config_cache: cache, npm_config_update_notifier: 'false' };
    const { stdout } = await promisify(execFile)(command, [...first, 'pack', '--dry-run', '--json', '--ignore-scripts'], { cwd: fileURLToPath(dir), env })
      .finally(() => rmSync(cache, { recursive: true, force: true }));
    assert.ok(JSON.parse(stdout)[0].files.some((file) => file.path === 'LICENSE'));
  });
}
