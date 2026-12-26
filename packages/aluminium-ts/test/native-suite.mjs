// Native runs of a worker-model host on macOS, shared by the Node and Bun
// test files (CI's native macOS job; locally from an unsandboxed shell with
// a display):
//
// - every TypeScript example, the gallery included, opens its window on
//   AppKit and exits 0 through the ALUMINIUM_SMOKE_MS hook;
// - a worker that dies after startup ends the native run at once, and the
//   run fails (fixtures/exit-after-start.mjs);
// - the editor keeps the keyboard while the gallery is reloaded in dev mode
//   (dev-native-macos.mjs);
// - whatever the host adds (Node: the busy-loop resize test).
//
// Usage: runNativeSuite({ host: 'Node', exec: process.execPath, cli, extra })
// where `cli` is the host's `alu-*` script and `extra` is a list of
// `{ name, body(run) }`.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';

const here = fileURLToPath(new URL('.', import.meta.url));
const examples = join(here, '..', '..', '..', 'examples');

export function runNativeSuite({ host, exec, cli, extra = [] }) {
  if (process.platform !== 'darwin') {
    console.log(`skipped: the native ${host} tests run on macOS`);
    return;
  }
  const run = (file, smokeMs) => {
    const env = { ...process.env, ALUMINIUM_SMOKE_MS: String(smokeMs) };
    delete env.ALUMINIUM_HEADLESS;
    const started = Date.now();
    const result = spawnSync(exec, [cli, 'run', file], { env, encoding: 'utf8', timeout: 120_000 });
    return { ...result, elapsed: Date.now() - started };
  };
  const tests = [];
  for (const name of readdirSync(examples).filter((f) => f.endsWith('.ts')).sort()) {
    tests.push({
      name: `${name} runs natively under ${host} and exits through its smoke hook`,
      body: () => {
        const result = run(join(examples, name), 1500);
        assert.equal(result.status, 0, `exit ${result.status} ${result.signal ?? ''}\n${result.stderr}`);
        assert.match(result.stderr, /ALUMINIUM_SMOKE_ELAPSED_MS=\d+/, 'the smoke hook fired');
      },
    });
  }
  tests.push({
    name: `a worker that dies after startup ends the native run under ${host}, and it fails`,
    body: () => {
      // The smoke hook is far away: only the worker's exit can end the run
      // in time.
      const result = run(join(here, 'fixtures', 'exit-after-start.mjs'), 30_000);
      assert.equal(result.status, 1, `exit ${result.status} ${result.signal ?? ''}\n${result.stderr}`);
      assert.match(result.stderr, /worker exited with code 7/);
      assert.doesNotMatch(result.stderr, /ALUMINIUM_SMOKE_ELAPSED_MS/, 'the smoke hook ended the run');
      assert.ok(result.elapsed < 15_000, `the run took ${result.elapsed} ms`);
    },
  });
  tests.push({
    name: `the editor keeps the keyboard while an app is reloaded under ${host}`,
    body: () => {
      const result = spawnSync(process.execPath, [join(here, 'dev-native-macos.mjs'), exec, cli], { encoding: 'utf8', timeout: 180_000 });
      assert.equal(result.status, 0, `exit ${result.status} ${result.signal ?? ''}\n${result.stdout}\n${result.stderr}`);
      console.log(`     ${result.stdout.trim()}`);
    },
  });
  for (const t of extra) tests.push({ name: t.name, body: () => t.body(run) });

  let failures = 0;
  for (const { name, body } of tests) {
    try {
      body();
      console.log(`ok   ${name}`);
    } catch (e) {
      failures++;
      console.log(`FAIL ${name}\n${e.stack || e}`);
    }
  }
  console.log(`${tests.length - failures} passed, ${failures} failed`);
  process.exitCode = failures ? 1 : 0;
}
