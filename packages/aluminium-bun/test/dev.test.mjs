// Dev mode on Bun (packages/aluminium-ts/test/dev-suite.mjs).
// Run: bun packages/aluminium-bun/test/dev.test.mjs [name of a test]
import { fileURLToPath } from 'node:url';
import { open, run } from '../index.js';
import * as dev from '../dev.js';
import native from '../main-native.js';
import { runDevSuite } from '../../aluminium-ts/test/dev-suite.mjs';

const cli = fileURLToPath(new URL('../bin/alu-bun.js', import.meta.url));
await runDevSuite({ ...dev, open, run, native, cli, name: `bun ${Bun.version}` });
