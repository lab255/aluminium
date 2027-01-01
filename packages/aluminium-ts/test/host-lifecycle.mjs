// The worker-model runner's lifecycle on a host (Node, Bun), through the
// host's real native adapter wrapped to watch it:
//
// - a closed session never reaches its freed native driver, even from a
//   settle that resumes after the close, or a command whose serialization
//   closes it;
// - an entry given as `{ href }` runs, and one that is neither a path nor
//   a URL is refused before anything native is allocated; a worker that
//   cannot be constructed releases its app and handle;
// - sessions open at the same time keep their own event delivery (Bun's
//   AluApp addresses are reused while an earlier app still runs);
// - every app handle is released, on success and on failure, counted at
//   the native boundary (`liveHandles`, from the host's test);
// - an app that has stopped has left nothing in its JavaScript runtime: no
//   node, callback or scope, after every test and every scripted session;
// - a worker that dies after startup fails the session instead of hanging;
// - an app knows what its backend can do from its first frame on, and sees
//   it change when the backend declares more once it has started;
// - a clock that an app left running may find its signal gone once the app has
//   ended: that, and nothing else, is not the app's error;
// - `act({cmd:'quit'})` reports the settled quit state.
//
// Usage, from a host's test:
//   await runLifecycleSuite(mainNative, host, { liveHandles, sendTo })
// where `liveHandles()` counts the handles the native side still holds and
// `sendTo(app, batch)` hands the app's worker a batch, as a run does.
// (That Bun keeps each launch's callback apart even when every app gets
// the same address is tested deterministically in
// packages/aluminium-bun/test/adapter.test.mjs.)

import assert from 'node:assert/strict';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { copyFileSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { openEntry, runEntry } from '../host/runner.js';
import { playAlertQuit, playSession, SCRIPTED } from './scripted-sessions.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));
const examples = join(here, '..', '..', '..', 'examples');
const COUNTER = join(examples, 'counter.ts');
const EXIT_ON_CLICK = join(here, 'fixtures', 'exit-on-click.mjs');
const CAPABILITIES = join(here, 'fixtures', 'capabilities.mjs');
const LATE_CLOCK = pathToFileURL(join(here, 'fixtures', 'late-clock.mjs')).href;
const LEAKS = join(here, 'fixtures', 'leaks-scope.mjs');
const PENDING = join(here, 'fixtures', 'pending-alert.mjs');
const THROWS = join(here, 'fixtures', 'throws-on-import.mjs');
// The vendored Typable Sans fixtures (docs/FONTS.md), from the repository's
// root: a release that renames the family's files changes these two lines.
const FIXTURE_DIR = join('tests', 'fonts', 'typable-sans-0.301');
const FIXTURE_REGULAR = 'TypableSans-Regular.ttf';

/** What each app of the test left in its runtime when it had stopped. */
let left = [];

/** The host's adapter, counting handles and catching use of freed drivers. */
function watched(native) {
  const stats = { created: 0, freed: 0, closed: 0, afterFree: 0 };
  const adapter = {
    ...native,
    free(app) {
      stats.freed++;
      native.free(app);
    },
    createApp() {
      const parts = native.createApp();
      stats.created++;
      return parts;
    },
    stopped(held) {
      left.push(held);
    },
    closeHandle(handle) {
      stats.closed++;
      native.closeHandle(handle);
    },
    drive(app) {
      const driver = native.drive(app);
      let freed = false;
      return {
        command(json) {
          if (freed) {
            stats.afterFree++;
            throw new Error('the freed driver was called');
          }
          return driver.command(json);
        },
        free() {
          freed = true;
          driver.free();
        },
      };
    },
  };
  return { adapter, stats };
}

function count(session) {
  const dump = session.command({ cmd: 'dump' });
  return dump.widgets.find((w) => w.a11yLabel === 'Count').text;
}

export async function runLifecycleSuite(native, host, { liveHandles, sendTo }) {
  const tests = [];
  const test = (name, body) => tests.push({ name, body });
  // Every test ends with as many native handles as it started with.
  const balanced = (body) => async () => {
    const before = liveHandles();
    await body();
    assert.equal(liveHandles(), before, 'native handles left behind');
  };

  test('a closed session refuses commands without reaching its driver', async () => {
    const { adapter, stats } = watched(native);
    // One more batch than the app was sent, once set: its answer never comes.
    let unanswered = 0;
    const delivered = (app) => native.delivered(app) + unanswered;
    const session = await openEntry({ ...adapter, delivered }, COUNTER);
    // A settle in flight when the session closes. The click's own answer is
    // no use for that: the app's worker may have given it before the settle
    // looks for the first time, and then there is nothing to wait for.
    unanswered = 1;
    const pending = assert.rejects(session.act({ cmd: 'click', label: '+1' }), /session is closed/);
    await session.close();
    await pending;
    assert.throws(() => session.command({ cmd: 'dump' }), /session is closed/);
    await assert.rejects(session.act({ cmd: 'dump' }), /session is closed/);
    await assert.rejects(session.settle(), /session is closed/);
    await session.close();
    assert.equal(stats.afterFree, 0);
  });

  test('a command whose serialization closes the session never reaches the freed driver', balanced(async () => {
    const { adapter, stats } = watched(native);
    const session = await openEntry(adapter, COUNTER);
    const sneaky = {
      cmd: 'dump',
      toJSON() {
        void session.close();
        return { cmd: 'dump' };
      },
    };
    assert.throws(() => session.command(sneaky), /session is closed/);
    await session.close();
    assert.equal(stats.afterFree, 0);
  }));

  test('an entry given as { href } runs, on both run and open', balanced(async () => {
    const { adapter, stats } = watched(native);
    const href = pathToFileURL(COUNTER).href;
    assert.equal(await runEntry(adapter, { href }, { headless: true }), 0);
    const session = await openEntry(adapter, { href });
    assert.equal(count(session), '0');
    await session.close();
    assert.equal(stats.closed, stats.created);
  }));

  test('font paths beside the entry are file names, not URLs', balanced(async () => {
    const font = join(here, '..', '..', '..', FIXTURE_DIR, FIXTURE_REGULAR);
    const dir = mkdtempSync(join(here, 'fixtures', 'fonts '));
    try {
      const files = ['Acme#2.ttf', 'Acme 50%25.ttf', './Acme%.ttf'];
      for (const file of files) copyFileSync(font, join(dir, file));
      const entry = join(dir, 'app.mjs');
      writeFileSync(entry, `
        import { registerFont, run, Row, Text } from 'aluminium';
        const files = ${JSON.stringify(files)};
        files.forEach((file, i) => registerFont('Acme ' + i, file));
        const text = (family) => Text('WAVE 6 BUNDLES').fontFamily(family);
        run({ title: 'Fonts', width: 900, height: 200 }, () => Row(text('system'), ...files.map((_, i) => text({ named: 'Acme ' + i }))));
      `);
      const session = await openEntry(watched(native).adapter, entry);
      const [system, ...named] = session.command({ cmd: 'dump' }).widgets
        .filter((w) => w.text === 'WAVE 6 BUNDLES')
        .map((w) => w.frame[2]);
      await session.close();
      assert.equal(named.length, files.length);
      named.forEach((width, i) => assert.notEqual(width, system, `${files[i]} was not found`));
      assert.equal(new Set(named).size, 1);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }));

  test('an entry that is neither a path nor a URL is refused before anything is allocated', balanced(async () => {
    const { adapter, stats } = watched(native);
    for (const bad of [42, null, {}, { href: 7 }]) {
      await assert.rejects(openEntry(adapter, bad), TypeError);
    }
    assert.equal(stats.created, 0);
  }));

  test('a worker that cannot be constructed releases its app and handle', balanced(async () => {
    const { adapter, stats } = watched(native);
    // A function cannot be cloned into workerData: new Worker throws.
    const broken = { ...adapter, workerAdapter: () => {} };
    await assert.rejects(openEntry(broken, COUNTER), /clone|could not be cloned|DataCloneError/i);
    assert.deepEqual([stats.created, stats.freed, stats.closed], [1, 1, 1]);
  }));

  test('sessions open together keep their own events after an earlier one closes', async () => {
    const { adapter, stats } = watched(native);
    const sessions = [];
    for (let i = 0; i < 4; i++) sessions.push(await openEntry(adapter, COUNTER));
    for (const s of sessions.slice(0, 3)) await s.close();
    const last = sessions[3];
    await last.act({ cmd: 'click', label: '+1' });
    await last.act({ cmd: 'click', label: '+1' });
    assert.equal(count(last), '2');
    await last.close();
    assert.equal(stats.afterFree, 0);
  });

  test('every app handle is released, after a run, a failed start and a session', balanced(async () => {
    const { adapter, stats } = watched(native);
    assert.equal(await runEntry(adapter, COUNTER, { headless: true }), 0);
    const quiet = process.stderr.write;
    process.stderr.write = () => true;
    try {
      assert.equal(await runEntry(adapter, THROWS, { headless: true }), 1);
    } finally {
      process.stderr.write = quiet;
    }
    await assert.rejects(openEntry(adapter, THROWS), /fails on import/);
    const session = await openEntry(adapter, COUNTER);
    await session.close();
    assert.equal(stats.created, 4);
    assert.equal(stats.closed, stats.created);
  }));

  test('a worker that dies after startup fails the session, and its handle is released', balanced(async () => {
    const { adapter, stats } = watched(native);
    const session = await openEntry(adapter, EXIT_ON_CLICK);
    await assert.rejects(session.act({ cmd: 'click', label: 'Exit' }), /worker exited with code 7/);
    await session.close();
    assert.equal(stats.closed, stats.created);
  }));

  test('an app sees what the backend can do from its first frame, and when that changes', balanced(async () => {
    const { adapter, stats } = watched(native);
    const declared = JSON.parse(native.capabilities(true));
    let app;
    const session = await openEntry({
      ...adapter,
      capabilities: () => JSON.stringify({ ...declared, cell_grid: false, status_items: false }),
      drive(of) {
        app = of;
        return adapter.drive(of);
      },
    }, CAPABILITIES);
    const texts = () => session.command({ cmd: 'dump' }).widgets.map((w) => w.text);
    assert.deepEqual(texts(), ['no grid, no status items', 'built once']);
    sendTo(app, JSON.stringify({ capabilities: { ...declared, cell_grid: false, status_items: true } }));
    await session.settle();
    assert.deepEqual(texts(), ['no grid, status items', 'built once']);
    await session.close();
    assert.equal(stats.closed, stats.created);
  }));

  test("act({cmd:'quit'}) returns whether the app quit once it settled", async () => {
    const session = await openEntry(watched(native).adapter, COUNTER);
    assert.equal(await session.act({ cmd: 'quit' }), true);
    await session.close();
  });

  for (const name of SCRIPTED) {
    test(`the ${name} session leaves nothing in the runtime`, balanced(async () => {
      await playSession((entry) => openEntry(watched(native).adapter, entry), name);
      assert.equal(left.length, 1);
    }));
  }

  test('an app that quits under an alert leaves nothing in the runtime', balanced(async () => {
    await playAlertQuit((entry) => openEntry(watched(native).adapter, entry));
    assert.equal(left.length, 1);
  }));

  /** Stop the app while the alert that the button `label` asks for is pending. */
  const stopPending = async (label, over = {}) => {
    const { adapter, stats } = watched(native);
    const session = await openEntry({ ...adapter, ...over }, PENDING);
    await session.act({ cmd: 'click', label });
    assert.equal(session.command({ cmd: 'alerts' }).length, 1);
    await session.close();
    assert.equal(stats.closed, 1);
  };

  test('what a handler releases once the stop has answered its alert is released', balanced(async () => {
    await stopPending('Dispose');
    assert.equal(left.length, 1);
  }));

  test('what a handler leaves behind once the stop has answered its alert is seen', balanced(async () => {
    await stopPending('Leak');
    assert.equal(left.length, 1);
    assert.equal(left[0].scopes, 1);
    left[0].scopes = 0;
  }));

  test('a handler that never ends, or ends the worker, does not hold up the stop', balanced(async () => {
    await stopPending('Hang');
    assert.equal(left.length, 1);
    await stopPending('Spin');
    await stopPending('Exit');
    assert.equal(left.length, 1, 'nobody is left to count');
  }));

  test('an observer that throws is reported, and the app is still released', balanced(async () => {
    const write = process.stderr.write;
    let said = '';
    process.stderr.write = (text) => ((said += text), true);
    try {
      await stopPending('Dispose', { stopped: () => { throw new Error('observer'); } });
    } finally {
      process.stderr.write = write;
    }
    assert.match(said, /error in the adapter's stopped\(\): .*observer/);
  }));

  test('a scope that an app leaves behind is seen', balanced(async () => {
    const session = await openEntry(watched(native).adapter, LEAKS);
    await session.close();
    assert.equal(left.length, 1);
    assert.equal(left[0].scopes, 1);
    left[0].scopes = 0;
  }));

  /** Holds this thread up, so that the worker is not ended yet: its clock ticks on. */
  const holdUp = () => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 50);
  const lateClock = (clock) => [{ ...watched(native).adapter, stopped: holdUp }, { href: `${LATE_CLOCK}?clock=${clock}` }];
  /** How many errors the session says of the app: after `act` and a while, and after its end. */
  const errorsOf = async (clock, act) => {
    const session = await openEntry(...lateClock(clock));
    const errors = [];
    try {
      if (act) await session.act(act);
      await new Promise((done) => setTimeout(done, 50));
      errors.push(session.errors);
    } finally {
      await session.close();
    }
    return [...errors, session.errors];
  };

  test('a clock that finds its signal gone after the end is not an error', balanced(async () => {
    assert.equal(await runEntry(...lateClock('signal'), { headless: true }), 0);
    assert.deepEqual(await errorsOf('signal'), [0, 0]);
  }));

  test('nor is it once the app has closed its last window', balanced(async () => {
    assert.deepEqual(await errorsOf('signal', { cmd: 'quit' }), [0, 0]);
  }));

  test('a signal that is gone while the app runs is an error', balanced(async () => {
    assert.deepEqual(await errorsOf('none', { cmd: 'click', label: 'Use a dead one' }), [1, 1]);
  }));

  test('what else a clock throws after the end is an error', balanced(async () => {
    assert.equal(await runEntry(...lateClock('other'), { headless: true }), 1);
  }));

  test('a signal that is gone in a clean-up at the end is an error', balanced(async () => {
    assert.equal(await runEntry(...lateClock('cleanup'), { headless: true }), 1);
  }));

  let failed = 0;
  for (const { name, body } of tests) {
    try {
      left = [];
      await body();
      for (const held of left) {
        assert.ok('scopes' in held && 'callbacks' in held);
        for (const [what, n] of Object.entries(held)) assert.equal(n, 0, `${what} left in the runtime`);
      }
      console.log(`ok   ${host} ${name}`);
    } catch (e) {
      failed++;
      console.log(`FAIL ${host} ${name}\n${e && e.stack ? e.stack : e}`);
    }
  }
  console.log(`${tests.length - failed} passed, ${failed} failed`);
  if (failed) process.exitCode = 1;
}
