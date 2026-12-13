// Native runs under Node on macOS (CI's native macOS job; locally from an
// unsandboxed shell with a display): the shared native suite
// (packages/aluminium-ts/test/native-suite.mjs), plus a 200 ms busy loop in
// the app's code that must not block a native window resize
// (fixtures/busy-resize.ts, through the addon's resize probe).
//
// Run: node packages/aluminium-node/test/native-macos.test.mjs

import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';
import { runNativeSuite } from '../../aluminium-ts/test/native-suite.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));

runNativeSuite({
  host: 'Node',
  exec: process.execPath,
  cli: join(here, '..', 'bin', 'alu-node.js'),
  extra: [
    {
      name: 'a 200 ms busy loop in app code does not block a native window resize',
      body(run) {
        const result = run(join(here, 'fixtures', 'busy-resize.ts'), 4000);
        assert.equal(result.status, 0, `exit ${result.status}\n${result.stdout}\n${result.stderr}`);
        const line = result.stdout.split('\n').find((l) => l.startsWith('busy-resize: ok'));
        assert.ok(line, result.stdout + result.stderr);
        console.log(`     ${line}`);
      },
    },
  ],
});
