// Sessions of dev mode written as data (test/dev/<name>.json), for the app in
// test/dev/<name>/: the same ones play here, on Node and Bun, and in
// crates/aluminium-js/tests/dev.rs, on QuickJS. Beside the steps of
// scripted-sessions.mjs there are:
//
//   { apply: { files, edit, base, strict }, is }   a change set: `files` by
//       their text, and `edit` by what to replace in the text the test's
//       directory has. `is` checks the result.
//   { revert, is }, { request, is }                the client's other methods
//   { event, is } or { event, none }               the last event of that name
//       since the last step that looked, or that there was none
//   { remember, of } and { check: 'same', as }     the results of commands,
//       before and after
//   { check: 'windows', is }                       id, title, width and height of each
//   { check: 'titles', is }                        only their titles
//   { repeat: n, do }                              steps, over again
//   { until: text, click }                         until a widget shows that; with
//       `click` that button is clicked before each look
//   { log: text }                                  the same for what the app's
//       button `Log` shows, which may come in pieces ("a", then "b" for "a; b")
//   { wait: ms }                                   only before a check that something
//       did not come: what is to come is waited for with `until` and `log`, as
//       nobody knows how long a busy machine takes
//
// Further commands: `ids` (each widget's id, kind and parent), `widgets` (all
// of the dump but the windows), `texts` (theirs), `value` (an input's text); and `scroll` takes
// a `kind`. What a result says beside `is` is not looked at, but every error
// has a place in a file.

import assert from 'node:assert/strict';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const dir = fileURLToPath(new URL('./dev/', import.meta.url));

/** `value`, cut down to what `is` names; what is not there is `null`. */
function named(value, is) {
  if (Array.isArray(value) && Array.isArray(is)) return value.map((v, i) => (i < is.length ? named(v, is[i]) : v));
  if (value && is && typeof value === 'object' && typeof is === 'object' && !Array.isArray(value)) {
    return Object.fromEntries(Object.keys(is).map((name) => [name, named(value[name], is[name])]));
  }
  return value ?? null;
}

function checked(what, value, is) {
  for (const error of [...(value?.errors ?? []), ...(value?.runtimeErrors ?? [])]) placed(error);
  if (is === undefined) return;
  // A list of rows is checked as far as `is` goes.
  const cut = is?.rows && value?.rows ? { ...value, rows: value.rows.slice(0, is.rows.length) } : value;
  assert.deepEqual(named(cut, is), is, `${what}: ${JSON.stringify(value)}`);
}

function placed(error) {
  assert.ok(error.at && error.at.line >= 1 && error.at.column >= 1, `an error without a place: ${JSON.stringify(error)}`);
  assert.ok(!/alu-g|#g\d/.test(JSON.stringify(error)), `a mark in ${JSON.stringify(error)}`);
}

/** A copy of an app of test/dev, with a dev session, on the headless backend. */
export class DevApp {
  static async open(host, name, options) {
    const root = realpathSync(mkdtempSync(join(tmpdir(), 'alu dev '))); // spaces, as in many a path
    cpSync(join(dir, name), root, { recursive: true });
    // As in a project: pinned modules import `aluminium` by themselves.
    mkdirSync(join(root, 'node_modules'));
    symlinkSync(fileURLToPath(new URL('../', import.meta.url)), join(root, 'node_modules/aluminium'), 'junction');
    const dev = host.devMode(options);
    const app = new DevApp(root, dev, dev.client());
    try {
      app.session = await host.open(join(root, 'app.ts'), { dev });
    } catch (e) {
      await app.close();
      throw e;
    }
    return app;
  }

  constructor(root, dev, client) {
    Object.assign(this, { root, dev, client, events: new Map(), memory: new Map(), session: null });
    for (const event of ['result', 'error', 'status', 'restart']) client.on(event, (data) => this.events.set(event, data));
  }

  /** The files of a change set: see `apply` above. */
  files({ files = {}, edit = {} }) {
    const all = { ...files };
    for (const [path, changes] of Object.entries(edit)) {
      let text = readFileSync(join(this.root, path), 'utf8');
      for (const [from, to] of changes) {
        assert.ok(text.includes(from), `no ${JSON.stringify(from)} in ${path}`);
        text = text.replace(from, () => to);
      }
      all[path] = text;
    }
    return all;
  }

  async apply(change) {
    this.events.clear();
    const { digest } = await this.client.status();
    const { strict, base = digest } = change;
    const result = await this.client.apply({ id: 'change', base, files: this.files(change), strict });
    await this.session.settle();
    return result;
  }

  async revert(to) {
    this.events.clear();
    const result = await this.client.revert(to);
    await this.session.settle();
    return result;
  }

  widget(kind) {
    return this.session.command({ cmd: 'dump' }).widgets.find((w) => w.kind === kind).id;
  }

  async command(c) {
    const { widgets } = this.session.command({ cmd: 'dump' });
    if (c.cmd === 'ids') return widgets.map((w) => [w.id, w.kind, w.parent]);
    if (c.cmd === 'widgets') return widgets;
    if (c.cmd === 'texts') return widgets.map((w) => w.text);
    if (c.cmd === 'value') return widgets.find((w) => w.placeholder === c.label).text;
    return this.session.act(c.kind ? { ...c, id: this.widget(c.kind) } : c);
  }

  async step(s) {
    if (s.apply) return checked('apply', await this.apply(s.apply), s.is);
    if (s.revert) return checked('revert', await this.revert(s.revert), s.is);
    if (s.repeat) {
      for (let i = 0; i < s.repeat; i++) for (const inner of s.do) await this.step(inner);
      return undefined;
    }
    if (s.until || s.log) {
      const texts = () => this.session.command({ cmd: 'dump' }).widgets.map((w) => w.text);
      let said = [];
      const there = async () => {
        const label = s.log ? 'Log' : s.click;
        if (label) await this.command({ cmd: 'click', label });
        if (s.until) return texts().includes(s.until);
        if (texts()[0] !== 'nothing') said = [...said, texts()[0]];
        // What is there is not what comes first: more will not help.
        const now = said.join('; ');
        assert.ok(now === s.log || now === '' || s.log.startsWith(`${now}; `), `the log is ${JSON.stringify(now)}`);
        return now === s.log;
      };
      for (const end = performance.now() + 10_000; !(await there()); ) {
        assert.ok(performance.now() < end, `not after 10 seconds: ${JSON.stringify(said.length > 0 ? said : texts())}`);
        await new Promise((r) => setTimeout(r, 5));
        await this.session.settle();
      }
      return undefined;
    }
    if (s.wait) {
      await new Promise((r) => setTimeout(r, s.wait));
      return this.session.settle();
    }
    if (s.request) return checked(s.request, await this.client.request(s.request), s.is);
    if (s.event) {
      // It comes over the event loop.
      for (let i = 0; i < 100 && !s.none && !this.events.has(s.event); i++) await new Promise((r) => setTimeout(r, 5));
      const event = this.events.get(s.event);
      this.events.delete(s.event);
      if (s.none) return assert.equal(event, undefined, JSON.stringify(event));
      if (s.event === 'error') placed(event);
      return checked(s.event, event, s.is);
    }
    if (s.remember) {
      const results = [];
      for (const c of s.of) results.push(await this.command(c));
      this.memory.set(s.remember, { of: s.of, results });
      return undefined;
    }
    const texts = () => this.session.command({ cmd: 'dump' }).widgets.map((w) => w.text);
    switch (s.check) {
      case 'same': {
        const { of, results } = this.memory.get(s.as);
        for (const [i, c] of of.entries()) assert.deepEqual(await this.command(c), results[i], `${c.cmd} is not as it was`);
        return undefined;
      }
      case 'windows': {
        const { windows } = this.session.command({ cmd: 'dump' });
        return assert.deepEqual(windows.map((w) => [w.id, w.title, w.width, w.height]), s.is);
      }
      case 'titles': {
        const { windows } = this.session.command({ cmd: 'dump' });
        return assert.deepEqual(windows.map((w) => w.title), s.is);
      }
      case 'text':
        return assert.ok(texts().includes(s.is), `no ${JSON.stringify(s.is)} in ${JSON.stringify(texts())}`);
      case 'noText':
        return assert.ok(!texts().includes(s.is), `${JSON.stringify(s.is)} is there`);
      case undefined: {
        if (s.refused) return assert.rejects(this.command(s));
        return checked(s.cmd, await this.command(s), s.is);
      }
      default:
        throw new Error(`unknown check ${s.check}`);
    }
  }

  async close() {
    await this.session?.close();
    this.client.close();
    this.dev.close();
    rmSync(this.root, { recursive: true });
  }
}

// Node needs a compiler for `.tsx`: test/jsx.test.mjs of the React package has it.
export const DEV_SESSIONS = ['state', 'failures', 'signals', 'keep', 'requests', 'windows', 'session', 'handles', 'identity', 'ends', 'restore', 'mixed', 'ambiguous', 'columns', 'owners', 'claims', 'pinned', 'rights', 'leaks', 'names', 'outside', 'handover', ...(typeof Bun === 'undefined' ? [] : ['tsx'])];

/** Play test/dev/<name>.json. */
export async function playDevSession(host, name) {
  const { options, parts } = readParts(name);
  const app = await DevApp.open(host, name, options);
  try {
    for (const part of parts) {
      for (const s of part.do) {
        try {
          await app.step(s);
        } catch (e) {
          throw new Error(`${name}, ${part.name}: ${JSON.stringify(s).slice(0, 200)}\n${e.message}`);
        }
      }
    }
  } finally {
    await app.close();
  }
}

function readParts(name) {
  const read = JSON.parse(readFileSync(join(dir, `${name}.json`), 'utf8'));
  return Array.isArray(read) ? { options: { loadTimeoutMs: 1000 }, parts: read } : { options: { loadTimeoutMs: 1000, ...read.options }, parts: read.parts };
}
