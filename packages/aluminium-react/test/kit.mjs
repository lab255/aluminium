// What the tests share: they run on Node, on Bun and on QuickJS (quickjs.mjs), against the real core.
//   node test/<name>.test.mjs [words of a test's name]
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { setFlagsFromString } from 'node:v8';

export { assert };
const onBun = typeof Bun !== 'undefined';
export const HOST = process.env.ALUMINIUM_QUICKJS_HOST ? 'quickjs' : onBun ? 'bun' : 'node';
// Node may never end at `process.exit()`: that waits for V8's threads, and one that
// compiles in the background may be waiting for this thread to collect garbage.
if (!onBun) setFlagsFromString('--no-concurrent-sparkplug');
const quickjs = HOST === 'quickjs' && (await import('./quickjs.mjs'));
const ours = (file) => quickjs || import(`../../aluminium-${HOST}/${file}`);
/** The host's own: an app by its file, and dev mode. */
export const { open: openFile } = await ours('index.js');
export const { devMode } = await ours('dev.js');

/** The program that runs an app by its file, with the arguments before those of its own. */
export const ALU = quickjs ? [quickjs.ALU] : [process.execPath, fileURLToPath(new URL(`../../aluminium-${HOST}/bin/alu-${HOST}.js`, import.meta.url))];

/** A package of npm as one file, which imports the host's own React: for an app of `alu`. */
export async function bundled(name) {
  const { build } = await import('esbuild');
  const { outputFiles } = await build({
    stdin: { contents: `export * from '${name}';`, resolveDir: fileURLToPath(new URL('.', import.meta.url)) },
    bundle: true,
    format: 'esm',
    external: ['react', 'react/*'],
    define: { 'process.env.NODE_ENV': '"production"', 'import.meta.env': 'undefined' },
    write: false,
  });
  return outputFiles[0].text;
}

const opened = [];
let channels = 0;

/** Open the test app `name` (test/apps), with what it offers as `app(name, ...args)`. */
export async function open(name) {
  const url = new URL(`./apps/${name}`, import.meta.url);
  const session = quickjs ? await onQuickJs(url) : await inWorker(url);
  opened.push(session);
  return session;
}

async function onQuickJs(url) {
  const session = await quickjs.open(url, { query: url.searchParams });
  return Object.assign(session, { app: (name, ...args) => quickjs.call(session, name, args) });
}

const { openEntry } = quickjs || (await ours('host.js'));
const { default: native } = quickjs || (await ours('main-native.js'));

async function inWorker(url) {
  const id = `react-${process.pid}-${++channels}`;
  url.searchParams.set('channel', id);
  const channel = new BroadcastChannel(id);
  const waiting = new Map();
  let calls = 0;
  let log;
  let held;
  channel.onmessage = ({ data }) => {
    if (data.ended !== undefined) log = data.ended;
    if (data.call !== undefined || data.id === undefined) return;
    waiting.get(data.id)?.(data);
    waiting.delete(data.id);
  };
  const session = await openEntry({ ...native, stopped: (counts) => (held = counts) }, url);
  const end = session.close;
  let closing = null;
  Object.assign(session, {
    /** Call `name` in the app's worker, and settle. */
    async app(name, ...args) {
      const answered = new Promise((done) => {
        waiting.set(++calls, done);
        channel.postMessage({ call: name, args, id: calls });
      });
      // What it waits for may be the core's answer: that takes ops in meanwhile.
      const pump = setInterval(() => session.command({ cmd: 'posted' }) && session.command({ cmd: 'flush' }), 1);
      const answer = await answered.finally(() => clearInterval(pump));
      if (answer.error) throw new Error(answer.error);
      await session.settle();
      return answer.value;
    },
    /** End it: resolves to the app's log and what the package still held then. */
    close: () =>
      (closing ??= (async () => {
        await end();
        for (let i = 0; log === undefined && i < 100; i++) await new Promise((r) => setTimeout(r, 5));
        channel.close();
        return { log, held };
      })()),
  });
  return session;
}

const [, , ...wanted] = process.argv;
const tests = [];
/** How often StrictMode does what it does twice: that is of React's development build. */
export const TWICE = process.env.NODE_ENV === 'production' ? 1 : 2;
/** A test that ends what it opened, also when it fails. `except`: why there is no such thing on a host, by its name. */
export function test(name, f, { except = {} } = {}) {
  const why = except[HOST];
  if (tests.push([name, f, why]) === 1) setImmediate(runAll);
}
async function runAll() {
  let failed = 0;
  let ran = 0;
  for (const [name, f, why] of tests) {
    if (wanted.length > 0 && !name.includes(wanted.join(' '))) continue;
    if (why !== undefined) {
      console.log(`skip ${name}: ${why}`);
      continue;
    }
    ran++;
    let late;
    try {
      await Promise.race([f(), new Promise((_, no) => (late = setTimeout(() => no(new Error('not done in 60 s')), 60_000)))]);
      console.log(`ok   ${name}`);
    } catch (e) {
      failed++;
      console.log(`FAIL ${name}\n${e?.stack ?? e}`);
    } finally {
      clearTimeout(late);
      for (const s of opened.splice(0)) await s.close().catch(() => {});
    }
  }
  console.log(`${HOST}: ${ran - failed} passed, ${failed} failed`);
  process.exit(failed > 0 || (ran === 0 && wanted.length > 0) ? 1 : 0);
}

export const click = (label) => ({ cmd: 'click', label });
export const type = (label, text) => ({ cmd: 'type', label, text });

/** The widgets as the user sees them: without ids, by place. */
export function shown(session) {
  const { widgets } = session.command({ cmd: 'dump' });
  const kinds = new Map(widgets.map((w) => [w.id, w.kind]));
  return widgets
    .map(({ id, parent, ...w }) => JSON.stringify({ ...w, in: Object.entries(parent).map(([k, v]) => (kinds.has(v) && k !== 'pane' && k !== 'window' ? `${k} ${kinds.get(v)}` : k === 'window' ? k : `${k} ${v}`)).join(', ') }))
    .sort();
}
export const widgets = (session) => session.command({ cmd: 'dump' }).widgets;
export const labelled = (session, label) => {
  const w = widgets(session).find((x) => x.a11yLabel === label);
  assert.ok(w, `nothing is named ${label}`);
  return w;
};
export const texts = (session) => widgets(session).filter((w) => !w.hidden).map((w) => w.text).filter(Boolean);

/** Do `commands` before the app hears of any, then give it the events: in one batch, or as they came. */
export async function queued(session, commands, { asOne = true } = {}) {
  await session.app('hold');
  for (const c of commands) typeof c === 'function' ? await c() : session.command(c);
  await session.settle(); // all have come
  await session.app('release', asOne);
}

/**
 * How much the heap grows in a round, from what was in use after each: the median
 * round. A leak is in every one. Where the engine keeps or frees something of its
 * own that is a step in one round, whichever it is.
 */
export function growth(heaps) {
  const rounds = heaps.slice(1).map((h, i) => h - heaps[i]).sort((a, b) => a - b);
  const middle = rounds.length >> 1;
  return rounds.length % 2 === 1 ? rounds[middle] : (rounds[middle - 1] + rounds[middle]) / 2;
}

export async function until(session, f, what, ms = 3000) {
  const end = Date.now() + ms;
  for (;;) {
    await session.settle();
    if (await f()) return;
    if (Date.now() > end) assert.fail(`not in ${ms} ms: ${what}`);
    await new Promise((r) => setTimeout(r, 5));
  }
}

/** The core has exactly the nodes that the binding has, and nothing was said to be wrong. */
export async function sound(session, toldAs = []) {
  const { lost, leaked } = await session.app('audit');
  assert.deepEqual({ lost, leaked }, { lost: [], leaked: [] }, 'the nodes that the core has');
  assert.deepEqual(await session.app('told'), toldAs);
}
