// The WinUI setting of Node and Bun (host/winui.js) with a stand-in for the
// native library and for Windows: when it is WinUI's run, where its runtime is
// looked for, what is checked before anything is loaded, and that it is ended
// once, when the process exits. The real thing is CI's "WinUI in Node and Bun".
// Run: node|bun packages/aluminium-ts/test/winui.test.mjs
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { runEntry } from '../host/runner.js';
import { startWinUi, winuiArgument } from '../host/winui.js';

const dir = mkdtempSync(join(tmpdir(), 'alu-winui-'));
const folder = (...parts) => {
  const path = join(dir, ...parts);
  mkdirSync(path, { recursive: true });
  return path;
};
folder('app', 'src', 'deep');
writeFileSync(join(dir, 'app', 'package.json'), '{}');
const entry = pathToFileURL(join(dir, 'app', 'src', 'deep', 'main.ts')).href;
const beside = join(dir, 'app', 'winui', 'win32-x64');
const program = join(dir, 'packed', 'My App.exe');
const besideProgram = join(dir, 'packed', 'winui', 'win32-x64');

/** A process on Windows, and an adapter that notes what is asked of it. */
function stage({ wrong = null, fails, ...process_ } = {}) {
  const calls = [];
  const exits = [];
  const native = {
    winui: {
      check: (path) => (calls.push(['check', path]), wrong),
      prepare(path) {
        calls.push(['prepare', path]);
        if (fails) throw new Error(fails);
      },
      end: (code) => calls.push(['end', code]),
    },
  };
  const windows = { platform: 'win32', arch: 'x64', bun: undefined, execPath: join(dir, 'node.exe'), headless: false, onExit: (then) => exits.push(then), ...process_ };
  const start = (winui = true, headless = false) => startWinUi(native, entry, { windows: { winui }, headless }, windows);
  return { calls, exits, native, start };
}

let failed = 0;
async function test(name, body) {
  try {
    await body();
    console.log(`ok   ${name}`);
  } catch (e) {
    failed++;
    console.log(`FAIL ${name}\n${e.stack || e}`);
  }
}

await test('a run that does not ask for it, has no windows or is not on Windows has none', () => {
  const none = (s, ...args) => {
    assert.equal(s.start(...args), false);
    assert.deepEqual([s.calls, s.exits], [[], []]);
  };
  none(stage(), false);
  none(stage(), true, true);
  none(stage({ headless: true }));
  none(stage({ platform: 'darwin' }));
  none(stage({ platform: 'linux', bun: '1.2.0' }));
  const s = stage();
  assert.equal(startWinUi(s.native, entry, { windows: undefined, headless: false }, { platform: 'win32' }), false);
});

await test('a folder that is not there is named, with every place that was looked in', () => {
  const s = stage();
  assert.throws(() => s.start(), (e) => e.message.includes(`its runtime is not in ${beside}.`) && e.message.includes('docs/WINUI.md'));
  const packed = stage({ execPath: program });
  assert.throws(() => packed.start(), (e) => e.message.includes(`not in ${besideProgram} or ${beside}.`));
  assert.deepEqual([s.calls, packed.calls, s.exits], [[], [], []]);
});

await test('it is beside the package.json above the entry, or first beside the packed program', () => {
  folder('app', 'winui', 'win32-x64');
  const s = stage({ execPath: program });
  assert.equal(s.start(), true);
  assert.deepEqual(s.calls, [['check', beside], ['prepare', beside]]);
  folder('packed', 'winui', 'win32-x64');
  const packed = stage({ execPath: program });
  packed.start();
  assert.deepEqual(packed.calls[1], ['prepare', besideProgram]);
  // Beside Node or Bun themselves it is nobody's.
  folder('winui', 'win32-x64');
  for (const execPath of [join(dir, 'node.exe'), join(dir, 'bun.exe'), join(dir, 'Node.EXE')]) {
    const host = stage({ execPath });
    host.start();
    assert.deepEqual(host.calls[1], ['prepare', beside]);
  }
  const arm = stage({ arch: 'arm64' });
  assert.throws(() => arm.start(), /win32-arm64/);
});

await test('a folder that the app names is the only one, by path or file URL', () => {
  const own = folder('own');
  for (const runtime of [own, pathToFileURL(own), pathToFileURL(own).href]) {
    const s = stage();
    s.start({ runtime });
    assert.deepEqual(s.calls[1], ['prepare', own]);
  }
  const s = stage();
  assert.throws(() => s.start({ runtime: 'not/there' }), (e) => e.message.includes(`not in ${resolve('not/there')}.`));
});

await test('what is no folder is refused, on every system', () => {
  for (const platform of ['win32', 'darwin']) {
    const s = stage({ platform });
    for (const runtime of ['https://example.com/winui.zip', new URL('https://example.com/')]) {
      assert.throws(() => s.start({ runtime }), /a folder on this computer.*not https:\/\/example.com/);
    }
    for (const wrong of ['winui', 1, null, {}, { runtime: '' }, { runtime: 1 }]) assert.throws(() => s.start(wrong), /windows\.winui is true/);
    assert.deepEqual(s.calls, []);
  }
});

await test('a runtime that is not whole is not loaded, and the error says what is missing', () => {
  const s = stage({ wrong: 'x.dll is missing' });
  assert.throws(() => s.start(), /asks for WinUI \(windows\.winui\), but x\.dll is missing\./);
  assert.deepEqual([s.calls, s.exits], [[['check', beside]], []]);
});

await test('Bun before 1.4 is refused before anything else, with both versions', () => {
  for (const bun of ['1.3.14', '1.2.0', '0.9.9']) {
    const s = stage({ bun });
    assert.throws(() => s.start(), (e) => e.message.includes('needs Bun 1.4 or later') && e.message.includes(`this is Bun ${bun}`));
    assert.deepEqual([s.calls, s.exits], [[], []]);
  }
  for (const bun of ['1.4.0', '1.10.2', '2.0.0', '1.4.0-canary.1']) assert.equal(stage({ bun }).start(), true);
});

await test('it is ended once, at the exit, with the exit code, however many runs there were', () => {
  const s = stage();
  s.start();
  s.start();
  assert.equal(s.exits.length, 1);
  assert.equal(s.calls.filter(([call]) => call === 'end').length, 0);
  s.exits[0](7);
  assert.deepEqual(s.calls.at(-1), ['end', 7]);
  s.native.winui.end = () => {
    throw new Error('an app still runs');
  };
  s.exits[0](7); // Said on stderr, and the process goes on to its end.
});

await test('if it does not start, there is nothing to end', () => {
  const s = stage({ fails: 'no class' });
  assert.throws(() => s.start(), /no class/);
  assert.deepEqual(s.exits, []);
});

await test('a run that is refused has made no app, and its exit code is 1', async () => {
  const created = [];
  const native = { createApp: () => created.push(1) };
  assert.equal(await runEntry(native, 'app.ts', { windows: { winui: 'yes' } }), 1);
  assert.deepEqual(created, []);
});

await test('--winui and --winui=<folder> are taken out of the arguments', () => {
  assert.deepEqual(winuiArgument(['a.ts', '--json']), { rest: ['a.ts', '--json'], windows: undefined });
  assert.deepEqual(winuiArgument(['--winui', 'a.ts']), { rest: ['a.ts'], windows: { winui: true } });
  assert.deepEqual(winuiArgument(['a.ts', '--winui=C:\\x=y']), { rest: ['a.ts'], windows: { winui: { runtime: 'C:\\x=y' } } });
  assert.deepEqual(winuiArgument(['--winui=', '--winuix']).rest, ['--winui=', '--winuix']);
});

rmSync(dir, { recursive: true, force: true });
if (failed) {
  console.error(`${failed} WinUI setting tests failed`);
  process.exit(1);
}
