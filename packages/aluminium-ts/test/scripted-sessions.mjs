// Sessions written as data (test/sessions/<name>.json), so that one script
// plays on every host: here for the worker-model ones, and in
// crates/aluminium-js/tests/sessions.rs for QuickJS. A step is a driver
// command (crates/aluminium-capi/src/driver.rs), `refused` when the user
// could not do it, or a check of what they would see.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';

const sessions = fileURLToPath(new URL('./sessions/', import.meta.url));

const texts = (session) => session.command({ cmd: 'dump' }).widgets.map((w) => w.text);

async function step(session, s) {
  switch (s.check) {
    case undefined:
      if (s.refused) await assert.rejects(session.act(s), undefined, `${JSON.stringify(s)} was not refused`);
      else await session.act(s);
      return;
    case 'alerts': {
      const alerts = session.command({ cmd: 'alerts' }).map(({ message, ...a }) => a);
      assert.deepEqual(alerts, s.is);
      return;
    }
    case 'text':
      assert.ok(texts(session).includes(s.is), `no ${JSON.stringify(s.is)} in ${JSON.stringify(texts(session))}`);
      return;
    case 'count':
      assert.equal(texts(session).filter((t) => t.includes(s.of)).length, s.is, JSON.stringify(texts(session)));
      return;
    default:
      throw new Error(`unknown check ${s.check}`);
  }
}

/** Play test/sessions/<name>.json against <name>.ts, opened with `open`. */
export async function playSession(open, name) {
  const session = await open(join(sessions, `${name}.ts`));
  try {
    for (const part of JSON.parse(readFileSync(join(sessions, `${name}.json`), 'utf8'))) {
      try {
        for (const s of part.do) await step(session, s);
      } catch (e) {
        throw new Error(`${name}, ${part.name}: ${e.message}`);
      }
    }
    assert.equal(session.errors, 0, 'the app reported errors (see above)');
  } finally {
    await session.close();
  }
}

/** The scripted sessions of a host, and the alert an app quits under. */
export async function runScriptedSessions(open, host) {
  await playSession(open, 'alerts');
  console.log(`ok   ${host} alerts`);

  const session = await open(join(sessions, 'alert-quit.ts'));
  await session.act({ cmd: 'click', label: 'Ask' });
  assert.equal(session.errors, 0);
  assert.equal(await session.act({ cmd: 'quit' }), true);
  await session.close();
  assert.equal(session.errors, 1, 'the alert is answered when the app quits');
  console.log(`ok   ${host} alert-quit`);
}
