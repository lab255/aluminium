// Native runs under Node on macOS (CI's native macOS job; locally from an
// unsandboxed shell with a display):
//
// - every TypeScript example, the gallery included, opens its window on
//   AppKit and exits 0 through the ALUMINIUM_SMOKE_MS hook;
// - a 200 ms busy loop in the app's code does not block a native window
//   resize (fixtures/busy-resize.ts).
//
// Run: node packages/aluminium-node/test/native-macos.test.mjs

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';

if (process.platform !== 'darwin') {
  console.log('skipped: the native Node tests run on macOS');
  process.exit(0);
}

const here = fileURLToPath(new URL('.', import.meta.url));
const cli = join(here, '..', 'bin', 'alu-node.js');
const examples = join(here, '..', '..', '..', 'examples');

function run(file, smokeMs) {
  const env = { ...process.env, ALUMINIUM_SMOKE_MS: String(smokeMs) };
  delete env.ALUMINIUM_HEADLESS;
  return spawnSync(process.execPath, [cli, 'run', file], { env, encoding: 'utf8', timeout: 120_000 });
}

let failures = 0;
function test(name, body) {
  try {
    body();
    console.log(`ok   ${name}`);
  } catch (e) {
    failures++;
    console.log(`FAIL ${name}\n${e.stack || e}`);
  }
}

for (const name of readdirSync(examples).filter((f) => f.endsWith('.ts')).sort()) {
  test(`${name} runs natively under Node and exits through its smoke hook`, () => {
    const result = run(join(examples, name), 1500);
    assert.equal(result.status, 0, `exit ${result.status} ${result.signal ?? ''}\n${result.stderr}`);
    assert.match(result.stderr, /ALUMINIUM_SMOKE_ELAPSED_MS=\d+/, 'the smoke hook fired');
  });
}

test('a 200 ms busy loop in app code does not block a native window resize', () => {
  const result = run(join(here, 'fixtures', 'busy-resize.ts'), 4000);
  assert.equal(result.status, 0, `exit ${result.status}\n${result.stdout}\n${result.stderr}`);
  const line = result.stdout.split('\n').find((l) => l.startsWith('busy-resize: ok'));
  assert.ok(line, result.stdout + result.stderr);
  console.log(`     ${line}`);
});

const total = readdirSync(examples).filter((f) => f.endsWith('.ts')).length + 1;
console.log(`${total - failures} passed, ${failures} failed`);
process.exitCode = failures ? 1 : 0;
