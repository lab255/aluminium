// Dev mode on Bun (packages/aluminium-ts/test/dev-suite.mjs).
// Run: bun packages/aluminium-bun/test/dev.test.mjs [name of a test]
//
// It runs as `alu-bun dev` runs an app: with whole stacks, which Bun has to be
// told before it starts.
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { open, run } from '../index.js';
import * as dev from '../dev.js';
import native from '../main-native.js';
import { runDevSuite } from '../../aluminium-ts/test/dev-suite.mjs';

if (process.env.BUN_JSC_useTailCalls === undefined) {
  const env = { ...process.env, BUN_JSC_useTailCalls: '0' };
  process.exit(spawnSync(process.execPath, process.argv.slice(1), { stdio: 'inherit', env }).status ?? 1);
}

const cli = fileURLToPath(new URL('../bin/alu-bun.js', import.meta.url));
await runDevSuite({ ...dev, open, run, native, cli, name: `bun ${Bun.version}` });
