// The worker-model runner's lifecycle on a host (Node, Bun), through the
// host's real native adapter wrapped to watch it:
//
// - a closed session never reaches its freed native driver, even from a
//   settle that resumes after the close;
// - sessions open at the same time keep their own event delivery (Bun's
//   AluApp addresses are reused while an earlier app still runs);
// - every app handle is released, on success and on failure;
// - a worker that dies after startup fails the session instead of hanging;
// - `act({cmd:'quit'})` reports the settled quit state.
//
// Usage, from a host's test: `await runLifecycleSuite(mainNative, host)`.

import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';
import { openEntry, runEntry } from '../host/runner.js';

const here = fileURLToPath(new URL('.', import.meta.url));
const examples = join(here, '..', '..', '..', 'examples');
const COUNTER = join(examples, 'counter.ts');
const EXIT_ON_CLICK = join(here, 'fixtures', 'exit-on-click.mjs');
const THROWS = join(here, 'fixtures', 'throws-on-import.mjs');

/** The host's adapter, counting handles and catching use of freed drivers. */
function watched(native) {
  const stats = { created: 0, closed: 0, afterFree: 0 };
  const adapter = {
    ...native,
    createApp() {
      const parts = native.createApp();
      stats.created++;
      return parts;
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

function label(session) {
  const dump = session.command({ cmd: 'dump' });
  return dump.widgets.find((w) => typeof w.text === 'string' && w.text.startsWith('Count:')).text;
}

export async function runLifecycleSuite(native, host) {
  const tests = [];
  const test = (name, body) => tests.push({ name, body });

  test('a closed session refuses commands without reaching its driver', async () => {
    const { adapter, stats } = watched(native);
    const session = await openEntry(adapter, COUNTER);
    // A settle in flight when the session closes: the click's answer is
    // still pending, so it awaits at least once.
    const pending = assert.rejects(session.act({ cmd: 'click', label: '+1' }), /session is closed/);
    await session.close();
    await pending;
    assert.throws(() => session.command({ cmd: 'dump' }), /session is closed/);
    await assert.rejects(session.act({ cmd: 'dump' }), /session is closed/);
    await assert.rejects(session.settle(), /session is closed/);
    await session.close();
    assert.equal(stats.afterFree, 0);
  });

  test('sessions open together keep their own events after an earlier one closes', async () => {
    const { adapter, stats } = watched(native);
    const sessions = [];
    for (let i = 0; i < 4; i++) sessions.push(await openEntry(adapter, COUNTER));
    for (const s of sessions.slice(0, 3)) await s.close();
    const last = sessions[3];
    await last.act({ cmd: 'click', label: '+1' });
    await last.act({ cmd: 'click', label: '+1' });
    assert.equal(label(last), 'Count: 2');
    await last.close();
    assert.equal(stats.afterFree, 0);
  });

  test('every app handle is released, after a run, a failed start and a session', async () => {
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
  });

  test('a worker that dies after startup fails the session, and its handle is released', async () => {
    const { adapter, stats } = watched(native);
    const session = await openEntry(adapter, EXIT_ON_CLICK);
    await assert.rejects(session.act({ cmd: 'click', label: 'Exit' }), /worker exited with code 7/);
    await session.close();
    assert.equal(stats.closed, stats.created);
  });

  test("act({cmd:'quit'}) returns whether the app quit once it settled", async () => {
    const session = await openEntry(native, COUNTER);
    assert.equal(await session.act({ cmd: 'quit' }), true);
    await session.close();
  });

  let failed = 0;
  for (const { name, body } of tests) {
    try {
      await body();
      console.log(`ok   ${host} ${name}`);
    } catch (e) {
      failed++;
      console.log(`FAIL ${host} ${name}\n${e && e.stack ? e.stack : e}`);
    }
  }
  console.log(`${tests.length - failed} passed, ${failed} failed`);
  if (failed) process.exitCode = 1;
}
