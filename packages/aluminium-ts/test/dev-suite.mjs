// The dev-mode tests of a worker-model host: the sessions that every host
// plays (dev-sessions.mjs), and what only these hosts do.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { Worker } from 'node:worker_threads';
import { Watcher } from '../host/dev-watch.js';
import { devCliTests } from './dev-cli.mjs';
import { openEntry } from '../host/runner.js';
import { DEV_SESSIONS, DevApp, playDevSession } from './dev-sessions.mjs';

export async function runDevSuite(host) {
  const only = process.argv[2];
  let failed = 0;
  let passed = 0;
  const test = async (name, run) => {
    if (only && !name.includes(only)) return;
    try {
      await run();
      passed++;
      console.log(`ok   ${host.name} ${name}`);
    } catch (e) {
      failed++;
      console.log(`FAIL ${host.name} ${name}\n${String(e?.stack ?? e).replace(/^/gm, '     ')}`);
    }
  };
  for (const name of DEV_SESSIONS) await test(`session ${name}`, () => playDevSession(host, name));

  /** Run `use` with an app of test/dev that is closed in any case. */
  const withApp = (options, use) => async () => {
    const app = await DevApp.open(host, 'failures', options);
    try {
      await use(app);
    } finally {
      await app.close();
    }
  };
  const LOOP = 'while (true) {}';
  // The time to load where code loops for ever. The sound code of the same
  // tests has to load in it too, also on a busy machine.
  const LOAD = 3000;
  // By then it is given up, on such a machine as well.
  const GIVEN_UP = 60_000;
  const loops = {
    'at the top level': { edit: { 'app.ts': [['// top level', LOOP]] } },
    'in a root': { edit: { 'app.ts': [['// root', LOOP]] } },
  };
  for (const [where, change] of Object.entries(loops)) {
    await test(`an endless loop ${where} is told of, and asks for a restart`, withApp({ loadTimeoutMs: LOAD }, async (app) => {
      const started = performance.now();
      const { digest } = await app.client.status();
      const result = await app.client.apply({ id: 'loop', base: digest, files: app.files(change) });
      const took = performance.now() - started;
      assert.deepEqual([result.outcome, result.reason, result.version, result.digest], ['needsRestart', 'unresponsive', 0, digest]);
      assert.deepEqual([result.errors[0].kind, result.errors[0].at.path], ['timeout', 'app.ts']);
      assert.ok(took < GIVEN_UP, `after ${took} ms`);
      // It still answers, and changes nothing.
      const again = await app.client.apply({ id: 'more', base: digest, files: {} });
      assert.deepEqual([again.outcome, again.reason], ['needsRestart', 'unresponsive']);
      assert.equal((await app.client.status()).state, 'unresponsive');
      assert.equal(app.events.get('restart').reason, 'unresponsive');
    }));
  }
  await test('a worker that ends is told of', withApp({ loadTimeoutMs: 1000 }, async (app) => {
    const { digest } = await app.client.status();
    const files = app.files({ edit: { 'app.ts': [['// top level', 'process.exit(3);']] } });
    const result = await app.client.apply({ id: 'exit', base: digest, files });
    assert.deepEqual([result.outcome, result.reason], ['failed', 'stopped']);
    assert.equal((await app.client.status()).state, 'stopped');
  }));

  // -- The first version ------------------------------------------------------

  const never = {
    'awaits what never comes': ['// top level', 'await new Promise(() => {});'],
    'loops at the top level': ['// top level', LOOP],
    'loops in a root': ['// root', LOOP],
  };
  for (const [what, [from, to]] of Object.entries(never)) {
    await test(`a first version that ${what} is given up, and a repaired one starts`, withApp({}, async ({ root }) => {
      const entry = join(root, 'app.ts');
      const whole = readFileSync(entry, 'utf8');
      writeFileSync(entry, whole.replace(from, to));
      const dev = host.devMode({ loadTimeoutMs: LOAD });
      const client = dev.client();
      let session;
      try {
        const started = performance.now();
        await assert.rejects(host.open(entry, { dev }));
        const took = performance.now() - started;
        assert.ok(took > LOAD - 10 && took < GIVEN_UP, `after ${took} ms`);
        const { digest, failed, errors } = await client.status();
        assert.deepEqual([digest, failed.modules[0].path], [null, 'app.ts']);
        assert.deepEqual(errors.map((e) => [e.kind, e.version, e.at.path]), [['timeout', 0, 'app.ts']]);
        writeFileSync(entry, whole);
        session = await host.open(entry, { dev });
        const status = await client.status();
        assert.deepEqual([status.state, status.errors], ['running', []]);
        const result = await client.apply({ id: 'x', base: status.digest, files: { 'lib.ts': "export const label = 'm';" } });
        assert.deepEqual([result.outcome, result.version], ['applied', 1]);
      } finally {
        await session?.close();
        client.close();
        dev.close();
      }
    }));
  }

  // -- Timers that are due while a version loads --------------------------------

  // Wait independently of the app's timers, which cannot fire until the
  // module finishes loading. Bun's node:timers/promises can use the wrapped
  // global setTimeout if it was first imported after dev mode started.
  const sleep = typeof Bun === 'undefined' ? "import { setTimeout as sleep } from 'node:timers/promises';" : 'const sleep = Bun.sleep;';
  const EARLY = [
    ["from './lib.ts';", `from './lib.ts';\n${sleep}`],
    ['// top level', "setTimeout(() => { throw new Error('too early'); }, 0); setTimeout(() => log.push('the next one'), 1); await sleep(40);"],
  ];
  await test('a timer that throws as a version goes live is told of with it', withApp({ loadTimeoutMs: 1000 }, async (app) => {
    const result = await app.apply({ edit: { 'app.ts': EARLY } });
    assert.deepEqual([result.outcome, result.runtimeErrors.map((e) => [e.message, e.at.path])], ['applied', [['too early', 'app.ts']]]);
    assert.equal(app.events.has('error'), false, 'it is told twice');
    await app.session.act({ cmd: 'click', label: 'Log' });
    assert.ok(app.session.command({ cmd: 'dump' }).widgets.some((w) => w.text === 'cleaned up, the next one'));
    const more = await app.apply({ files: { 'lib.ts': "export const label = 'm';" } });
    assert.equal(more.outcome, 'applied');
  }));
  await test('a timer that throws as the first version starts is an error of it', withApp({}, async ({ root, files }) => {
    const entry = join(root, 'app.ts');
    writeFileSync(entry, files.call({ root }, { edit: { 'app.ts': EARLY } })['app.ts']);
    const dev = host.devMode({ loadTimeoutMs: 1000 });
    const client = dev.client();
    const session = await host.open(entry, { dev });
    try {
      await session.settle();
      const { state, errors } = await client.status();
      assert.deepEqual([state, errors.map((e) => e.message)], ['error', ['too early']]);
      await session.act({ cmd: 'click', label: 'Log' });
      assert.ok(session.command({ cmd: 'dump' }).widgets.some((w) => w.text === 'the next one'));
    } finally {
      await session.close();
      client.close();
      dev.close();
    }
  }));

  // -- Which text is an import ----------------------------------------------------

  await test('only the names of imports are read as such', withApp({ loadTimeoutMs: 1000 }, async (app) => {
    const strings = String.raw`['./lib', "./lib.ts", "from './lib'", "import('./one.ts')", './lib', ${'`./lib ${"./one.ts"}`'}, 'aluminium', /'.\/lib'/.source]`;
    const shown = ['./lib', './lib.ts', "from './lib'", "import('./one.ts')", './lib', './lib ./one.ts', 'aluminium', "'.\\/lib'"];
    const text = `// import { label } from './gone';
import { run, ui } from 'aluminium';
import { label } from './lib.ts'; import { label as again } from "./lib.ts"; // './lib'
import type { Nothing } from './types-only';
/* import './gone.ts'; */
export { label as other } from './lib.ts';
export * from './one.ts';
const strings = ${strings};
const either = await import(label ? './one.ts' : './two.ts');
const plain = await import(${'`./two.ts`'});
const inside = ${'`${(await import("./one.ts")).name}`'};
const lazy = () => import('./lib.ts' /* './lib' */);
run({ title: 'Imports' }, () => ui.VStack({}, ...[...strings, label, again, either.name, plain.name, inside, (lazy.toString().includes('./lib'), 'end')].map((text) => ui.Text({ text }))));
`;
    const files = { 'app.ts': text, 'one.ts': "export const name = 'one';", 'two.ts': "export const name = 'two';" };
    const result = await app.apply({ files });
    assert.equal(result.outcome, 'applied', JSON.stringify(result.errors));
    const texts = app.session.command({ cmd: 'dump' }).widgets.map((w) => w.text).filter((t) => t !== undefined && t !== null && t !== '');
    assert.deepEqual(texts.sort(), [...shown, 'n', 'n', 'one', 'two', 'one', 'end'].sort());
    const { modules } = await app.client.status();
    assert.deepEqual(modules.map((m) => m.path).sort(), ['app.ts', 'lib.ts', 'one.ts', 'two.ts']);
  }));

  if (host.name.startsWith('bun')) {
    await test('a name with escapes in it is refused, also beside one without', withApp({ loadTimeoutMs: 1000 }, async (app) => {
      const text = String.raw`import { run, Text } from 'aluminium';
import { label } from './lib.ts'; import { label as again } from './l\u0069b.ts';
run({ title: 'Escapes' }, () => Text(label + again));
`;
      const result = await app.apply({ files: { 'app.ts': text } });
      assert.deepEqual([result.outcome, result.errors[0].message], ['failed', "the name of the import of './lib.ts' has escapes in it: write it out"]);
    }));
  }

  // To make a link takes a right of its own on Windows.
  if (process.platform !== 'win32') await test('a file that has two names is one module', withApp({ loadTimeoutMs: 1000 }, async (app) => {
    writeFileSync(join(app.root, 'real.ts'), "import { signal } from 'aluminium';\nexport const n = signal(1);");
    symlinkSync(join(app.root, 'real.ts'), join(app.root, 'alias.ts'));
    const text = `import { run, Text } from 'aluminium';
import { n } from './real.ts';
import { n as m } from './alias.ts';
run({ title: 'Two' }, () => Text(() => (n === m ? 'one' : 'two')));
`;
    const result = await app.apply({ files: { 'app.ts': text } });
    assert.equal(result.outcome, 'applied', JSON.stringify(result.errors));
    await app.step({ check: 'text', is: 'one' });
    // By either name, a change is one to that file.
    const change = "export const n = 3;";
    assert.equal((await app.apply({ files: { 'alias.ts': change } })).outcome, 'applied');
    const { modules } = await app.client.status();
    assert.deepEqual(modules.map((m) => m.path).sort(), ['app.ts', 'real.ts']);
  }));

  // -- Handles ----------------------------------------------------------------------

  await test('a session that is closed is closed, on any thread', async () => {
    const dev = host.devMode({ loadTimeoutMs: 1000 });
    const client = dev.client();
    assert.equal((await client.status()).state, 'starting');
    /** What another worker finds of the session. */
    const elsewhere = (handle) => new Promise((resolve, reject) => {
      const code = `const { parentPort, workerData: { url, handle } } = require('node:worker_threads');
        import(url).then(async ({ devClient }) => {
          let client;
          try { client = devClient(handle); } catch (e) { return 'refused'; }
          const { state } = await client.status();
          client.close();
          client.close();
          return state;
        }).then((said) => parentPort.postMessage(said), (e) => parentPort.postMessage(String(e)));`;
      const worker = new Worker(code, { eval: true, workerData: { url: new URL('../dev.js', pathToFileURL(host.cli)).href, handle } });
      worker.on('message', (said) => {
        resolve(said);
        worker.terminate();
      });
      worker.on('error', reject);
    });
    assert.equal(await elsewhere(dev.handle), 'starting');
    dev.close();
    dev.close();
    assert.throws(() => dev.client());
    assert.equal(await elsewhere(dev.handle), 'refused');
    assert.equal(await elsewhere(dev.handle + 1000), 'refused');
    client.close();
    client.close();
    await assert.rejects(client.status(), (e) => e.code === 'notRunning');
    // Another one is not mistaken for it.
    const other = host.devMode();
    assert.notEqual(other.handle, dev.handle);
    dev.close();
    assert.throws(() => dev.client());
    other.client().close();
    other.close();
  });

  await test('a file that is saved while it is read is read again', () => {
    const dir = mkdtempSync(join(tmpdir(), 'alu watch '));
    try {
      const save = (text) => writeFileSync(join(dir, 'a'), text);
      const paths = new Set(['a']);
      const watcher = new Watcher(dir, { poll: 100, debounce: 30 });
      save('1');
      assert.equal(watcher.look(paths, 0), null);
      assert.deepEqual(watcher.look(paths, 30), paths);
      assert.equal(watcher.unchanged(paths), true);
      // The next save begins, by emptying the file, as it is read.
      save('');
      assert.equal(watcher.unchanged(paths), false);
      save('333');
      assert.equal(watcher.look(paths, 130), null);
      assert.deepEqual(watcher.look(paths, 160), paths);
      assert.equal(watcher.unchanged(paths), true);
    } finally {
      rmSync(dir, { recursive: true });
    }
  });

  await test('a file that is empty for a moment is being saved', () => {
    const dir = mkdtempSync(join(tmpdir(), 'alu watch '));
    try {
      const save = (text) => writeFileSync(join(dir, 'a'), text);
      const paths = new Set(['a']);
      const watcher = new Watcher(dir, { poll: 100, debounce: 30 });
      save('1');
      watcher.look(paths, 0);
      assert.deepEqual(watcher.look(paths, 30), paths);
      save('');
      assert.equal(watcher.look(paths, 1000), null);
      assert.equal(watcher.look(paths, 1400), null);
      save('22');
      assert.equal(watcher.look(paths, 1420), null);
      assert.deepEqual(watcher.look(paths, 1450), paths);
      // One that stays empty was emptied.
      save('');
      assert.equal(watcher.look(paths, 2000), null);
      assert.deepEqual(watcher.look(paths, 2500), paths);
    } finally {
      rmSync(dir, { recursive: true });
    }
  });

  await test('a file that takes the place of another is seen, whatever its size and time', () => {
    const dir = mkdtempSync(join(tmpdir(), 'alu watch '));
    try {
      const file = (name) => join(dir, name);
      const time = new Date(1_700_000_000_000);
      const save = (name, text) => {
        writeFileSync(file(name), text);
        utimesSync(file(name), time, time);
      };
      const paths = new Set(['a']);
      const watcher = new Watcher(dir, { poll: 100, debounce: 30 });
      save('a', 'one');
      watcher.look(paths, 0);
      assert.deepEqual(watcher.look(paths, 30), paths);
      assert.equal(watcher.look(paths, 130), null);
      save('new', 'two');
      renameSync(file('new'), file('a'));
      assert.equal(statSync(file('a')).mtimeMs, time.getTime());
      assert.equal(watcher.look(paths, 230), null);
      assert.deepEqual(watcher.look(paths, 260), paths);
    } finally {
      rmSync(dir, { recursive: true });
    }
  });

  // Bun 1.3.14 crashes when a worker is ended while it reads a stack, and the
  // worker is ended right after its last turn.
  await test('a turn of the worker reads no stack', withApp({ loadTimeoutMs: 1000 }, async (app) => {
    const text = `import { run, signal, Text, ui } from 'aluminium';
let stacks = 0;
Error.prepareStackTrace = (e, frames) => { stacks++; return String(e) + frames.map((f) => '\\n    at ' + f).join(''); };
const shown = signal('');
run({ title: 'Stacks' }, () => ui.VStack({}, ui.Text({ text: shown }), ui.Button({ label: 'Count', onInvoke: () => { shown.set(String(stacks)); stacks = 0; } })));
`;
    assert.equal((await app.apply({ files: { 'app.ts': text } })).outcome, 'applied');
    for (let i = 0; i < 3; i++) await app.step({ cmd: 'click', label: 'Count' });
    await app.step({ check: 'text', is: '0' });
  }));

  // -- What the running version does while another loads -------------------------------

  /** An app that lives while a version of it waits, at its top level, for `Open`. */
  const GATE = `import { keep, run, signal, Text, ui } from 'aluminium';
interface Kept { status: () => string; open?: () => void; wait?: Promise<void> }
const kept = keep('kept', (): Kept => ({ status: () => 'opening' }));
const shown = signal('');
const row = signal({ id: 1, text: 'old' }, { equals: (a, b) => a.id === b.id });
// module
run({ title: 'Gate' }, () => ui.VStack({}, ui.Text({ text: shown }),
  ui.Button({ label: 'Arm', onInvoke: () => { kept.wait = new Promise((open) => { kept.open = open; }); } }),
  ui.Button({ label: 'Open', onInvoke: () => { kept.status = () => 'connected'; shown.set(keep('both', () => 'made by what runs', { dispose: () => { kept.status = () => 'disposed'; } })); kept.open?.(); } }),
  ui.Button({ label: 'Edit', onInvoke: () => { row.set({ id: 2, text: '' }); row.set({ id: 1, text: 'new' }); } }),
  ui.Button({ label: 'Row', onInvoke: () => shown.set(row.peek().text) }),
  ui.Button({ label: 'Show', onInvoke: () => shown.set(kept.status()) })));
`;
  /** Have a version load that has `code`, and click `meanwhile` before it goes on. */
  const whileItWaits = async (app, code, meanwhile, from = GATE, to = from) => {
    const click = (label) => app.step({ cmd: 'click', label });
    assert.equal((await app.apply({ files: { 'app.ts': from } })).outcome, 'applied');
    await click('Arm');
    const { digest } = await app.client.status();
    const change = app.client.apply({ id: 'waits', base: digest, files: { 'app.ts': to.replace('// module', code) } });
    await new Promise((r) => setTimeout(r, 100));
    // To settle would wait for the load.
    for (const label of [...meanwhile, 'Open']) app.session.command({ cmd: 'click', label });
    const result = await change;
    await app.session.settle();
    return { click, result };
  };
  await test('what changes while a version loads is in it, whatever the signal calls equal', withApp({ loadTimeoutMs: 5000 }, async (app) => {
    const { click, result } = await whileItWaits(app, 'await kept.wait;', ['Edit']);
    assert.equal(result.outcome, 'applied', JSON.stringify(result));
    await click('Row');
    await app.step({ check: 'text', is: 'new' });
  }));
  await test('a version that fails takes nothing back that is not its own', withApp({ loadTimeoutMs: 5000 }, async (app) => {
    const code = "keep('both', () => 'made by what fails'); await kept.wait; throw new Error('no');";
    const { click, result } = await whileItWaits(app, code, []);
    assert.deepEqual([result.outcome, result.errors[0].message], ['failed', 'no']);
    assert.deepEqual(result.warnings, ["keep('kept').status was set while the code loaded, when the version before still ran: if the new code did it, that belongs in keep's `bind`"]);
    await click('Show');
    await app.step({ check: 'text', is: 'connected' });
  }));

  // What one makes under a key as it loads is its own until it runs. The one
  // that runs makes the same meanwhile, and keeps it.
  const MADE = "log.push(keep('both', () => 'made by what loads', { dispose: (s) => log.push(`${s}, disposed`) }));";
  const LOG = "const log: string[] = ((globalThis as { log?: string[] }).log ??= []);";
  const logOf = async (app) => {
    // The next version shows it, and is asked for nothing else.
    const text = GATE.replace('// module', `${LOG}\nshown.set(log.splice(0).join('; '));`).replace("signal('')", "signal('', { reload: 'reset' })");
    assert.equal((await app.apply({ files: { 'app.ts': text } })).outcome, 'applied');
    return app.session.command({ cmd: 'dump' }).widgets.map((w) => JSON.stringify(w)).join();
  };
  await test('what a version keeps as it loads is its own until it runs', withApp({ loadTimeoutMs: 5000 }, async (app) => {
    const { click, result } = await whileItWaits(app, `${LOG} ${MADE} await kept.wait; throw new Error('no');`, []);
    assert.deepEqual([result.outcome, result.errors[0].message], ['failed', 'no']);
    await app.step({ check: 'text', is: 'made by what runs' });
    await click('Show');
    await app.step({ check: 'text', is: 'connected' });
    assert.match(await logOf(app), /made by what loads; made by what loads, disposed"/);
  }));
  await test('one that runs and made the same key keeps it, and the other loads again', withApp({ loadTimeoutMs: 5000 }, async (app) => {
    const { result } = await whileItWaits(app, `${LOG} ${MADE} await kept.wait;`, []);
    assert.equal(result.outcome, 'applied', JSON.stringify(result));
    assert.match(await logOf(app), /made by what loads; made by what loads, disposed; made by what runs"/);
  }));
  await test('also when it had to load again before, for its signals', withApp({ loadTimeoutMs: 5000 }, async (app) => {
    const from = `${GATE}\nconst names = ['a'];\nfor (const name of names) signal(name);`;
    const code = `${LOG} const g = globalThis as { loads?: number }; g.loads = (g.loads ?? 0) + 1;
if (g.loads > 1) ${MADE}\nif (g.loads === 2) await kept.wait;`;
    const { result } = await whileItWaits(app, code, [], from, from.replace("['a']", "['a', 'b']"));
    assert.equal(result.outcome, 'applied', JSON.stringify(result));
    assert.match(await logOf(app), /made by what loads; made by what loads, disposed; made by what runs"/);
  }));

  // -- Whose is what the app asks for ---------------------------------------------------

  await test('a package goes on asking after a reload', withApp({ loadTimeoutMs: 5000 }, async (app) => {
    const lib = join(app.root, 'node_modules', 'lib');
    mkdirSync(lib);
    writeFileSync(join(lib, 'package.json'), '{ "name": "lib", "type": "module", "main": "index.js" }');
    writeFileSync(join(lib, 'index.js'), "import { invokeCommand } from 'aluminium';\nsetInterval(() => invokeCommand('say'), 5);\n");
    const text = `import 'lib';\nimport { run, signal, Text } from 'aluminium';
const says = signal('', { reload: 'reset' });
run({ title: 'Lib', commands: { groups: [{ group: { title: 'Things' }, items: [{ id: 'say', title: 'Say', onInvoke: () => says.set('one says') }] }] } }, () => Text(() => says.get()));`;
    for (const version of ['one', 'two', 'three']) {
      assert.equal((await app.apply({ files: { 'app.ts': text.replace('one', version) } })).outcome, 'applied');
      await new Promise((done) => setTimeout(done, 60));
      await app.step({ check: 'text', is: `${version} says` });
    }
  }));

  // Bun leaves out of its stacks what ends in a call, unless it is told not to.
  const whole = process.env.BUN_JSC_useTailCalls !== '1';
  await test('what dev mode knows less exactly is in its status', withApp({}, async (app) => {
    const { notes } = await app.client.status();
    assert.equal(notes.length, whole ? 0 : 1);
    if (!whole) assert.match(notes[0], /BUN_JSC_useTailCalls=0/);
  }));
  if (typeof Bun !== 'undefined' && whole) {
    await test('and is said once', async () => {
      const { stdout, stderr, status } = spawnSync(process.execPath, [process.argv[1], 'what dev mode knows less exactly'], {
        encoding: 'utf8',
        env: { ...process.env, BUN_JSC_useTailCalls: '1' },
      });
      assert.equal(status, 0, stdout + stderr);
      assert.equal((stdout + stderr).split('BUN_JSC_useTailCalls=0').length, 2, stdout + stderr);
    });
  }


  await test('every function has its owner in the design, and those that show something a test', () => {
    const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
    const design = read('../../../docs/design/DEV_MODE.md');
    const part = design.slice(design.indexOf('### 3.7'), design.indexOf('\n## 4.'));
    const rows = part.split('\n').filter((line) => line.startsWith('| `'));
    /** By name; `Class.*` in the first column is every method of it. */
    const table = new Map(rows.flatMap((row) => {
      const [, names, ...rest] = row.split('|').map((cell) => cell.trim());
      return [...names.matchAll(/`([^`]+)`/g)].map(([, name]) => [name, rest]);
    }));
    const there = new Set();
    for (const [file, prefix] of [['index', ''], ['shell', 'shell.'], ['reactive', 'reactive.']]) {
      const text = read(`../${file}.js`);
      for (const [, name] of text.matchAll(/^export (?:async )?(?:function\*?|const|let|class) (\w+)/gm)) there.add(prefix + name);
      for (const [, names] of text.matchAll(/^export \{([^}]*)\}/gm)) for (const name of names.split(',')) there.add(prefix + name.trim().replace(/.* as /, ''));
    }
    // The methods of what the app is given to act with.
    for (const [file, name] of [['index', 'WindowHandle'], ['index', 'Handle'], ['index', 'Signal'], ['shell', 'DialogHandle']]) {
      const from = read(`../${file}.js`).split(`\nclass ${name} {`)[1];
      const body = from.slice(0, from.indexOf('\n}'));
      for (const [, method] of body.matchAll(/^  (?:async )?(?!constructor|get |set |_)(\w+)\(.*\{$/gm)) there.add(`${name}.${method}()`);
    }
    // What asks in fact, by the name it gives itself.
    const asks = new Set();
    for (const file of ['index', 'shell', 'cells', 'rows', 'dev']) {
      const text = read(`../${file}.js`);
      assert.equal([...text.matchAll(/\bact(?:On)?\((?!what, by|['`])/g)].length, 0, `${file}.js: an act() without a name`);
      for (const [, name] of text.matchAll(/\b(?:act|actOn|ask|asker|send)\(\s*'([^']+\(\))'/g)) asks.add(name);
    }
    for (const [, name] of read('../index.js').matchAll(/this\._send\('(\w+)'/g)) asks.add(`WindowHandle.${name}()`);
    for (const name of ['openFileDialog', 'saveFileDialog']) asks.add(`${name}()`);
    const tried = new Set([...read('./dev/owners/app.ts').matchAll(/^    ?'([^']+\(\))': /gm), ...read('./dev/owners/app.ts').matchAll(/^  '([^']+\(\))': /gm)].map(([, name]) => name));
    const plain = (name) => name.replace(/\(\)$/, '');
    const inTable = (name) => table.has(name) || table.has(plain(name)) || table.has(`${plain(name)}()`);
    assert.deepEqual([...there].filter((name) => !inTable(name)), [], 'functions without a row in DEV_MODE.md, 3.7');
    const known = new Set([...there, ...asks].flatMap((name) => [plain(name), `${plain(name)}()`]));
    assert.deepEqual([...table.keys()].filter((name) => !known.has(name) && !/^(set|clear)\w+\(\)$/.test(name)), [], 'rows without a function');
    const shows = [...table].filter(([, [reaches]]) => !reaches.startsWith('nothing')).map(([name]) => name);
    assert.deepEqual(shows.filter((name) => !tried.has(`${plain(name).replace('shell.', '')}()`) && !/^(set|clear)\w+\(\)$|^run\(\)$/.test(name)), [], 'rows that test/dev/owners does not try');
    assert.deepEqual([...asks].filter((name) => !shows.includes(name)), [], 'what asks, and is said to reach nothing');
  });

  // -- Every example ----------------------------------------------------------

  const examples = fileURLToPath(new URL('../../../examples/', import.meta.url));
  for (const entry of readdirSync(examples).filter((name) => name.endsWith('.ts'))) {
    await test(`${entry} is reloaded in place`, async () => {
      const dev = host.devMode({ loadTimeoutMs: 5000 });
      const client = dev.client();
      const session = await host.open(join(examples, entry), { dev });
      try {
        await session.settle();
        assert.equal((await client.status()).state, 'running');
        const before = session.command({ cmd: 'dump' });
        const text = readFileSync(join(examples, entry), 'utf8');
        for (const added of ['// more\n', '// yet more\n']) {
          const { digest } = await client.status();
          const result = await client.apply({ id: 'more', base: digest, files: { [entry]: added + text } });
          assert.deepEqual([result.outcome, result.runtimeErrors, result.lost.remounted, result.lost.signals], ['applied', [], [], []], JSON.stringify(result));
          await session.settle();
          assert.deepEqual(session.command({ cmd: 'dump' }), before);
        }
      } finally {
        await session.close();
        client.close();
        dev.close();
      }
    });
  }

  // -- What a client may do ---------------------------------------------------

  await test('each request needs its right, for each set of rights', withApp({ loadTimeoutMs: 1000 }, async (app) => {
    const needs = { hello: null, status: 'read', errors: 'read', apply: 'replace', revert: 'replace', restart: 'replace', stop: 'replace' };
    const { digest } = await app.client.status();
    for (const rights of [[], ['read'], ['replace'], ['input'], ['read', 'input'], ['replace', 'input']]) {
      const client = app.dev.client({ rights });
      const events = [];
      for (const event of ['result', 'error', 'status', 'restart']) client.on(event, () => events.push(event));
      assert.deepEqual((await client.hello()).rights, rights.filter((r) => r !== 'input'), 'the session allows no input');
      for (const [method, right] of Object.entries(needs)) {
        if (right === null || rights.includes(right)) continue;
        const params = { apply: { id: 'x', base: digest, files: {} }, revert: { to: 'original' } }[method] ?? {};
        await assert.rejects(client.request(method, params), (e) => e.code === 'rights' && e.message.includes(right), `${method} with ${rights}`);
      }
      await app.apply({ files: { 'lib.ts': `export const label = '${rights.length}';` } });
      await new Promise((r) => setTimeout(r, 20));
      assert.equal(events.length > 0, rights.includes('read'), `events with ${rights}: ${events}`);
      client.close();
    }
    await assert.rejects(app.client.request('no such'), (e) => e.code === 'unknownMethod');
    await assert.rejects(app.client.request('apply', { files: 3 }), (e) => e.code === 'badRequest');
    // The session itself was made with fewer.
    const less = host.devMode({ rights: ['read'] });
    const client = less.client();
    assert.deepEqual((await client.hello()).rights, ['read']);
    client.close();
    less.close();
  }));

  await test('without a session there is none, whatever the process was given', async () => {
    const left = [];
    const native = { ...host.native, stopped: (held) => left.push(held) };
    const session = await openEntry(native, join(examples, 'counter.ts'));
    assert.equal(session.command({ cmd: 'dump' }).windows[0].title.includes('dev'), false);
    await session.close();
    // Nothing in the code of dev mode looks at what the process was given.
    const root = fileURLToPath(new URL('../../../', import.meta.url));
    const files = [
      ...['dev.js', 'host/dev.js', 'host/dev-mode.js'].map((f) => `packages/aluminium-ts/${f}`),
      'packages/aluminium-node/dev.js',
      'packages/aluminium-bun/dev.js',
      'crates/aluminium-js/src/dev.rs',
      'crates/aluminium-js/src/dev-host.js',
      'crates/aluminium-node/src/dev.rs',
      ...readdirSync(join(root, 'crates/aluminium-capi/src/dev')).map((f) => `crates/aluminium-capi/src/dev/${f}`),
    ];
    for (const file of files) {
      const text = readFileSync(join(root, file), 'utf8');
      const found = /process\.(env|argv|execArgv)|Bun\.(env|argv)|import\.meta\.env|env::(var|args)|std::env|getenv|option_env/.exec(text);
      assert.equal(found, null, `${file}: ${found?.[0]}`);
      assert.equal(/TcpListener|UnixListener|createServer|Bun\.(listen|serve)/.test(text), false, `${file} listens`);
    }
  });
  await test('a first frame that is there counts, also if the main thread was too busy to see it', async () => {
    const root = mkdtempSync(join(tmpdir(), 'alu dev busy '));
    const loads = join(root, 'loads');
    writeFileSync(join(root, 'app.ts'), `import { writeFileSync } from 'node:fs';
import { run, ui } from 'aluminium';
writeFileSync(${JSON.stringify(loads)}, '');
Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 400);
run({ title: 'Busy' }, () => ui.Text({ text: 'x' }));
`);
    const dev = host.devMode({ loadTimeoutMs: 1000 });
    // Once the time of the load counts, keep this thread until that is over.
    // Not in a timer: after one, messages are read before the next.
    const look = setInterval(() => {
      if (!existsSync(loads)) return;
      clearInterval(look);
      setTimeout(() => setImmediate(() => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 2500)), 50);
    }, 1);
    try {
      const session = await host.open(join(root, 'app.ts'), { dev });
      assert.equal(session.command({ cmd: 'dump' }).windows.length, 1);
      await session.close();
    } finally {
      clearInterval(look);
      dev.close();
      rmSync(root, { recursive: true, force: true });
    }
  });
  // Each waits most of its time for another process.
  await Promise.all(devCliTests(test, host.cli));
  console.log(`${passed} passed, ${failed} failed`);
  if (failed > 0) process.exitCode = 1;
}
