// `alu-node dev` and `alu-bun dev` end to end, on the headless backend: files
// are saved, and what they print is read. As crates/alu/tests/dev.rs does for
// `alu dev`.

import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const APP = `import { run, ui } from 'aluminium';
import { label } from './label.ts';
run({ title: 'Dev' }, () => ui.Text({ text: label }));
`;

/** Says that it started, and then never hands its first frame over. */
const STUCK = `const { stringify } = JSON;
const { splice } = Array.prototype;
let told = false;
JSON.stringify = (value, ...rest) => {
  told ||= value?.type === 'started';
  return stringify(value, ...rest);
};
Array.prototype.splice = function (...args) {
  while (told);
  return splice.apply(this, args);
};
export const label = 'stuck';
`;

/** The environment as a user has it: Bun's suite runs with this set. */
const { BUN_JSC_useTailCalls: _, ...PLAIN } = process.env;

class Dev {
  constructor(cli, label, args, { linked = false, mode = ['--headless'] } = {}) {
    this.dir = mkdtempSync(join(tmpdir(), 'alu dev cli '));
    mkdirSync(join(this.dir, 'pinned'));
    this.save('app.ts', APP);
    this.save('label.ts', label);
    this.save('pinned/p.ts', 'export const p = 1;');
    let entry = join(this.dir, 'app.ts');
    if (linked) {
      mkdirSync(join(this.dir, 'links'));
      symlinkSync(entry, (entry = join(this.dir, 'links', 'start.ts')));
    }
    this.child = spawn(process.execPath, [cli, 'dev', ...mode, '--poll', '20', ...args, entry], {
      stdio: ['ignore', 'pipe', 'pipe'],
      env: PLAIN,
    });
    this.lines = [];
    this.read = [];
    this.wake = () => {};
    this.ended = new Promise((done) => this.child.on('exit', done));
    for (const from of [this.child.stdout, this.child.stderr]) {
      createInterface({ input: from }).on('line', (line) => {
        this.lines.push(line);
        this.wake();
      });
    }
  }

  save(path, text) {
    writeFileSync(join(this.dir, path), text);
  }

  async line() {
    for (const deadline = Date.now() + 20_000; this.lines.length === 0; ) {
      assert.ok(Date.now() < deadline, `no line in time, after:\n${this.read.join('\n')}`);
      await new Promise((done) => {
        this.wake = done;
        setTimeout(done, 100);
      });
    }
    this.read.push(this.lines[0]);
    return this.lines.shift();
  }

  /** Read until a line has `text`; all of them. */
  async until(text) {
    let all = '';
    while (!all.includes(text)) all += `${await this.line()}\n`;
    return all;
  }

  /** The next event of this name (`--json`). */
  async event(name) {
    for (;;) {
      const line = await this.line();
      // With `--json`, a line that is none is a fault of `dev`.
      assert.ok(line.startsWith('{'), `not an event: ${this.read.join('\n')}`);
      const { event, data } = JSON.parse(line);
      if (event === name) return data;
    }
  }

  async runs() {
    while ((await this.event('status')).state !== 'running');
  }

  async close() {
    this.child.kill();
    await this.ended;
    rmSync(this.dir, { recursive: true, force: true });
  }
}

export function devCliTests(test, cli) {
  const withDev = (label, args, use, options) => async () => {
    const dev = new Dev(cli, label, args, options);
    try {
      await use(dev);
    } finally {
      await dev.close();
    }
  };
  const crlf = (word) => "import { signal } from 'aluminium';\r\nconst n = signal(0);\r\nexport const label = '" + word + "' + n.get();\r\n";
  // Isolate the fake hosts and their changes to globals.
  const simulated = (name, file, ...args) => typeof Bun === 'undefined' && test(name, () => {
    const script = fileURLToPath(new URL(file, import.meta.url));
    const result = spawnSync(process.execPath, [script, ...args], { encoding: 'utf8' });
    assert.equal(result.status, 0, result.error?.message ?? result.stderr);
  });
  return [
    ...['drive', 'UNC'].map((kind) => simulated(
      'a Windows ' + kind + ' stack names the source file', '../../aluminium-node/test/dev-stack.mjs', kind,
    )),
    simulated('Bun gets importable Windows paths for pins and packages', './dev-paths.mjs'),
    ...['drive', 'UNC'].map((kind) => simulated('the places in a .tsx file under a Windows ' + kind, './dev-jsx-paths.mjs', kind)),
    test('dev keeps signals across a CRLF save', withDev(
      crlf('one'),
      ['--json'],
      async (dev) => {
        await dev.runs();
        dev.save('label.ts', crlf('two'));
        const result = await dev.event('result');
        assert.deepEqual([result.outcome, result.kept.signals, result.lost.signals], ['applied', 1, []], JSON.stringify(result));
      },
    )),
    test('dev shows a save, and a broken one changes nothing', withDev("export const label = 'one';", [], async (dev) => {
      await dev.until('what you save shows at once');
      dev.save('label.ts', "export const label = 'two';");
      await dev.until('version 1 in ');
      dev.save('label.ts', '// here\nexport const label = ;\n// there');
      const text = await dev.until('   3 | // there');
      assert.match(text, /not applied; the version before runs on\nlabel\.ts:2:\d+: /);
      assert.ok(text.includes('\n     1 | // here\n>    2 | export const label = ;\n'), text);
      dev.save('label.ts', "export const label = 'two';");
      await dev.until('version 3 in ');
    })),
    test('dev has whole stacks, and run is left as it is', withDev("export const label = 'one'; console.error(`tail calls: ${process.env.BUN_JSC_useTailCalls}`);", [], async (dev) => {
      const text = await dev.until('what you save shows at once');
      assert.ok(text.includes(`tail calls: ${typeof Bun === 'undefined' ? undefined : 0}\n`), text);
      assert.ok(!text.includes('BUN_JSC_useTailCalls=0'), text);
      mkdirSync(join(dev.dir, 'node_modules'));
      symlinkSync(fileURLToPath(new URL('../', import.meta.url)), join(dev.dir, 'node_modules', 'aluminium'), 'junction');
      const { stdout, stderr } = spawnSync(process.execPath, [cli, 'run', '--headless', join(dev.dir, 'app.ts')], { encoding: 'utf8', env: PLAIN });
      assert.ok((stdout + stderr).includes('tail calls: undefined\n'), stdout + stderr);
    })),
    test('dev waits for a file that is missing', withDev("export * from './more.ts';", ['--json'], async (dev) => {
      const error = await dev.event('error');
      assert.deepEqual([error.kind, error.at.path], ['resolve', 'label.ts'], JSON.stringify(error));
      dev.save('more.ts', "export const label = 'more';");
      await dev.runs();
      dev.save('more.ts', "export * from './deep.ts';");
      assert.equal((await dev.event('result')).reason, 'load');
      dev.save('deep.ts', "export const label = 'deep';");
      assert.equal((await dev.event('result')).outcome, 'applied');
    })),
    // To make a link takes a right of its own on Windows.
    process.platform !== 'win32' && test('dev finds the files of an entry that is a link', withDev("export const label = 'one';", [], async (dev) => {
      await dev.until('what you save shows at once');
      dev.save('label.ts', 'export const label = ;');
      assert.ok((await dev.until('>    1 | ')).includes('>    1 | export const label = ;'));
      dev.save('label.ts', "export const label = 'two';");
      await dev.until('version 2 in ');
    }, { linked: true })),
    test('dev ends when there is no app to wait for, and says why', withDev("export const label = 'one';", [], async (dev) => {
      // Nothing that is saved could start these: no version of them is known.
      const none = join(dev.dir, 'none.ts');
      dev.save('app.cts', APP);
      for (const [entry, why] of [[none, 'none.ts'], [join(dev.dir, 'app.cts'), 'dev mode replaces .ts, .mts, .tsx, .js, .mjs and .jsx files']]) {
        for (const mode of [['--headless'], []]) {
          const { status, stdout, stderr } = spawnSync(process.execPath, [cli, 'dev', ...mode, entry], { encoding: 'utf8', env: PLAIN, timeout: 20_000 });
          assert.deepEqual([status, stdout], [1, ''], stderr);
          assert.ok(stderr.includes(why), stderr);
          assert.equal(stderr.trimEnd().split('\n').length, 1, stderr);
        }
      }
    })),
    test('dev waits for a first version that never ends to be repaired', withDev(
      'export const label = await new Promise(() => {});',
      ['--json', '--load-timeout', '300'],
      async (dev) => {
        const error = await dev.event('error');
        assert.deepEqual([error.kind, error.version], ['timeout', 0], JSON.stringify(error));
        dev.save('label.ts', 'while (true) {} export const label = 1;');
        assert.equal((await dev.event('error')).kind, 'timeout');
        dev.save('label.ts', "export const label = 'one';");
        await dev.runs();
        dev.save('label.ts', "export const label = 'two';");
        assert.equal((await dev.event('result')).version, 1);
      },
    )),
    ...[['--headless'], []].map((mode) => test(`dev waits for a first version that started and gave no frame ${mode}`.trimEnd(), withDev(
      STUCK,
      ['--json', '--load-timeout', '300'],
      async (dev) => {
        await dev.runs();
        const error = await dev.event('error');
        assert.deepEqual([error.kind, error.version], ['timeout', 0], JSON.stringify(error));
        // No window opens: this one does not start either.
        dev.save('label.ts', "throw new Error('the second'); export const label = 1;");
        assert.match((await dev.event('error')).message, /the second/);
        if (mode.length === 0) return;
        dev.save('label.ts', "export const label = 'one';");
        await dev.runs();
        dev.save('label.ts', "export const label = 'two';");
        assert.equal((await dev.event('result')).version, 1);
      },
      { mode },
    ))),
    test('dev takes a repair that was saved before it gave up on the first version', withDev(
      STUCK,
      ['--json', '--load-timeout', '1000'],
      async (dev) => {
        await dev.runs();
        dev.save('label.ts', "export const label = 'one';");
        assert.equal((await dev.event('error')).kind, 'timeout');
        await dev.runs();
        dev.save('label.ts', "export const label = 'two';");
        for (;;) if ((await dev.event('result')).outcome === 'applied') break;
      },
    )),
    test('dev ends when the worker of a repaired version does', withDev(
      'export const label = ;',
      ['--json'],
      async (dev) => {
        await dev.event('error');
        dev.save('label.ts', 'process.exit(3); export const label = 1;');
        await dev.until("alu: the app's worker exited with code 3");
        assert.equal(await dev.ended, 1);
      },
    )),
    test('dev starts again for a pinned file, and for an endless loop', withDev(
      "export const label = 'one'; import './pinned/p.ts';",
      ['--json', '--pin', 'pinned/**', '--load-timeout', '1000'],
      async (dev) => {
        await dev.runs();
        dev.save('pinned/p.ts', 'export const p = 2;');
        assert.equal((await dev.event('restart')).reason, 'pinned');
        await dev.runs();
        dev.save('label.ts', "export const label = 'one'; import './pinned/p.ts'; while (true) {}");
        assert.equal((await dev.event('restart')).reason, 'unresponsive');
        // It does not start either, and is waited for.
        dev.save('label.ts', "export const label = 'two';");
        await dev.runs();
        dev.save('label.ts', "export const label = 'three';");
        assert.equal((await dev.event('result')).version, 1);
      },
    )),
    test('dev --strict goes back from a version with errors', withDev("export const label = 'one';", ['--strict'], async (dev) => {
      await dev.until('what you save shows at once');
      dev.save('label.ts', "export const label = () => { throw new Error('no such label'); };");
      assert.match(await dev.until('no such label'), /went back to the version before/);
    })),
    test('dev --bench prints its table and ends', withDev("export const label = 'one';", ['--bench', '3'], async (dev) => {
      const text = await dev.until('save to ops in the core ');
      assert.ok(text.includes('(3 reloads, ms)'), text);
      assert.equal(await dev.ended, 0);
    })),
  ];
}
