// Sessions written as data (test/sessions/<name>.json), so that one script
// plays on every host: here for the worker-model ones, and in
// crates/aluminium-js/tests/sessions.rs for QuickJS. A step is a driver
// command (crates/aluminium-capi/src/driver.rs), `refused` when the user
// could not do it, or a check of what they would see. A command with `is`
// checks its result: of an object, the fields that `is` names.

import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { join } from 'node:path';

const sessions = fileURLToPath(new URL('./sessions/', import.meta.url));

const texts = (session) => session.command({ cmd: 'dump' }).widgets.map((w) => w.text);

/** `value`, cut down to the fields `is` names. */
function named(value, is) {
  if (Array.isArray(value) && Array.isArray(is)) return value.map((v, i) => (i < is.length ? named(v, is[i]) : v));
  if (value && is && typeof value === 'object' && typeof is === 'object' && !Array.isArray(value)) {
    return Object.fromEntries(Object.keys(is).map((name) => [name, named(value[name], is[name])]));
  }
  return value;
}

async function step(session, s) {
  switch (s.check) {
    case undefined: {
      if (s.refused) {
        await assert.rejects(session.act(s), undefined, `${JSON.stringify(s)} was not refused`);
        return;
      }
      // `queued`: the next command comes before the app has heard of it.
      const result = s.queued ? session.command(s) : await session.act(s);
      if (s.is !== undefined) assert.deepEqual(named(result, s.is), s.is, `${s.cmd}: ${JSON.stringify(result)}`);
      return;
    }
    case 'alerts': {
      const alerts = session.command({ cmd: 'alerts' }).map(({ message, ...a }) => a);
      assert.deepEqual(alerts, s.is);
      return;
    }
    case 'text':
      assert.ok(texts(session).includes(s.is), `no ${JSON.stringify(s.is)} in ${JSON.stringify(texts(session))}`);
      return;
    // The text in each field of an accessible name, and nothing in those
    // that are new, which are then given one: `mark`, with the name.
    case 'fields': {
      const { widgets } = session.command({ cmd: 'dump' });
      const fields = widgets.filter((w) => w.kind === 'TextInput' && w.a11yLabel !== 'State');
      assert.deepEqual(Object.fromEntries(fields.map((w) => [w.a11yLabel, w.text])), s.is);
      for (const { a11yLabel: label, text } of fields) {
        if (text === '') await session.act({ cmd: 'type', label, text: `${s.mark}.${label}` });
      }
      return;
    }
    case 'count':
      assert.equal(texts(session).filter((t) => t.includes(s.of)).length, s.is, JSON.stringify(texts(session)));
      return;
    default:
      throw new Error(`unknown check ${s.check}`);
  }
}

/** Play test/sessions/<name>.json against <app>.ts, opened with `open`: it reports `errors`. */
export async function playSession(open, name, app = name, errors = 0) {
  const folder = mkdtempSync(join(tmpdir(), 'aluminium-session-'));
  // While this file is there, a busy app stays busy (sessions/held.ts): from the
  // first `queued` command to the next that is not.
  const hold = join(folder, 'hold');
  const entry = pathToFileURL(join(sessions, `${app}.ts`));
  entry.searchParams.set('hold', hold);
  let session;
  try {
    session = await open(entry);
    for (const part of JSON.parse(readFileSync(join(sessions, `${name}.json`), 'utf8'))) {
      try {
        for (const s of part.do) {
          if (s.queued) writeFileSync(hold, '');
          else rmSync(hold, { force: true });
          await step(session, s);
        }
      } catch (e) {
        throw new Error(`${name}, ${part.name}: ${e.message}`);
      }
    }
    assert.equal(session.errors, errors, 'the errors that the app reported (see above)');
  } finally {
    rmSync(folder, { recursive: true, force: true });
    await session?.close();
  }
}

export const SCRIPTED = ['alerts', 'commands', 'rows', 'lists', 'cells', 'inputs', 'races', 'kept', 'stable', 'late', 'panes', 'gone', 'keyed', 'mixed', 'placed', 'drafts', 'inplace', 'followed', 'closed', 'names'];

/** Sessions of an app that fails, or whose ops do: `[name, app, errors reported]`. */
export const FAILING = [
  ['broken', 'broken', 22],
  ['rejected', 'rejected', 3],
  ['unheard', 'rejected', 1],
  ['turned', 'rejected', 9],
  ['refusals', 'refusals', 18],
  ['owned', 'owned', 7],
  ['mixups', 'mixups', 4],
];

/** The scripted sessions of a host, and the alert an app quits under. */
export async function runScriptedSessions(open, host) {
  for (const name of SCRIPTED) {
    await playSession(open, name);
    console.log(`ok   ${host} ${name}`);
  }

  for (const [name, app, errors] of FAILING) {
    await playSession(open, name, app, errors);
    console.log(`ok   ${host} ${name}`);
  }
  await playAlertQuit(open);
  console.log(`ok   ${host} alert-quit`);
}

/** An app quits with an alert on show. */
export async function playAlertQuit(open) {
  const session = await open(join(sessions, 'alert-quit.ts'));
  await session.act({ cmd: 'click', label: 'Ask' });
  assert.equal(session.errors, 0);
  assert.equal(await session.act({ cmd: 'quit' }), true);
  await session.close();
  assert.equal(session.errors, 1, 'the alert is answered when the app quits');
}
