// The dev-mode tests of a worker-model host: the sessions that every host
// plays (dev-sessions.mjs), and what only these hosts do.

import assert from 'node:assert/strict';
import { mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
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
  const loops = {
    'at the top level': { edit: { 'app.ts': [['// top level', LOOP]] } },
    'in a root': { edit: { 'app.ts': [['// root', LOOP]] } },
  };
  for (const [where, change] of Object.entries(loops)) {
    await test(`an endless loop ${where} is told of, and asks for a restart`, withApp({ loadTimeoutMs: 300 }, async (app) => {
      const started = performance.now();
      const { digest } = await app.client.status();
      const result = await app.client.apply({ id: 'loop', base: digest, files: app.files(change) });
      const took = performance.now() - started;
      assert.deepEqual([result.outcome, result.reason, result.version, result.digest], ['needsRestart', 'unresponsive', 0, digest]);
      assert.deepEqual([result.errors[0].kind, result.errors[0].at.path], ['timeout', 'app.ts']);
      assert.ok(took < 3000, `after ${took} ms`);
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
      const dev = host.devMode({ loadTimeoutMs: 300 });
      const client = dev.client();
      let session;
      try {
        const started = performance.now();
        await assert.rejects(host.open(entry, { dev }));
        const took = performance.now() - started;
        assert.ok(took > 290 && took < 4000, `after ${took} ms`);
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

  // `sleep` is not the app's timer, and so the module waits for real.
  const EARLY = [
    ["from './lib';", "from './lib';\nimport { setTimeout as sleep } from 'node:timers/promises';"],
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
import { label } from './lib'; import { label as again } from "./lib.ts"; // './lib'
import type { Nothing } from './types-only';
/* import './gone.ts'; */
export { label as other } from './lib';
export * from './one.ts';
const strings = ${strings};
const either = await import(label ? './one.ts' : './two.ts');
const plain = await import(${'`./two.ts`'});
const inside = ${'`${(await import("./one.ts")).name}`'};
const lazy = () => import('./lib' /* './lib' */);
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

  // To make a link takes a right of its own on Windows.
  if (process.platform !== 'win32') await test('a file that has two names is one module', withApp({ loadTimeoutMs: 1000 }, async (app) => {
    writeFileSync(join(app.root, 'real.ts'), "import { signal } from 'aluminium';\nexport const n = signal(1);");
    symlinkSync(join(app.root, 'real.ts'), join(app.root, 'alias.ts'));
    const text = `import { run, Text } from 'aluminium';
import { n } from './real';
import { n as m } from './alias';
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
  // Each waits most of its time for another process.
  await Promise.all(devCliTests(test, host.cli));
  console.log(`${passed} passed, ${failed} failed`);
  if (failed > 0) process.exitCode = 1;
}
