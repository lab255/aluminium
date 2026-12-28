// Native runs under Node on macOS (CI's native macOS job; locally from an
// unsandboxed shell with a display): the shared native suite
// (packages/aluminium-ts/test/native-suite.mjs), plus a 200 ms busy loop in
// the app's code that must not block a native window resize
// (fixtures/busy-resize.ts, through the addon's resize probe), and a window
// with `autosave` reopening as the last run left it (fixtures/autosave.ts).
//
// Run: node packages/aluminium-node/test/native-macos.test.mjs

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { basename, join } from 'node:path';
import { runNativeSuite } from '../../aluminium-ts/test/native-suite.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));

/** Forget the frame fixtures/autosave.ts saved in Node's user defaults. */
const forgetFrame = () =>
  spawnSync('defaults', ['delete', basename(process.execPath), 'NSWindow Frame aluminium-test-autosave']);

runNativeSuite({
  host: 'Node',
  exec: process.execPath,
  cli: join(here, '..', 'bin', 'alu-node.js'),
  extra: [
    {
      name: 'a 200 ms busy loop in app code does not block a native window resize',
      body(run) {
        const result = run(join(here, 'fixtures', 'busy-resize.ts'), 10_000);
        assert.equal(result.status, 0, `exit ${result.status}\n${result.stdout}\n${result.stderr}`);
        const line = result.stdout.split('\n').find((l) => l.startsWith('busy-resize: ok'));
        assert.ok(line, result.stdout + result.stderr);
        console.log(`     ${line}`);
      },
    },
    {
      name: 'a window with autosave reopens as the last run left it',
      body(run) {
        const opened = () => {
          const result = run(join(here, 'fixtures', 'autosave.ts'), 6000);
          assert.equal(result.status, 0, `exit ${result.status}\n${result.stdout}\n${result.stderr}`);
          return result.stdout.split('\n').filter((l) => l.startsWith('autosave: '));
        };
        forgetFrame();
        try {
          assert.deepEqual(opened(), ['autosave: opened 360x240', 'autosave: resized 500x300']);
          assert.deepEqual(opened(), ['autosave: opened 500x300']);
        } finally {
          forgetFrame();
        }
      },
    },
  ],
});
