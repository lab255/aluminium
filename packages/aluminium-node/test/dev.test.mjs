// Dev mode on Node (packages/aluminium-ts/test/dev-suite.mjs).
// Run: node packages/aluminium-node/test/dev.test.mjs [name of a test]
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { open, run } from '../index.js';
import * as dev from '../dev.js';
import native from '../main-native.js';
import { runDevSuite } from '../../aluminium-ts/test/dev-suite.mjs';

const cli = fileURLToPath(new URL('../bin/alu-node.js', import.meta.url));
// Isolate the test host because dev mode replaces Promise.prototype.then.
execFileSync(process.execPath, [fileURLToPath(new URL('./dev-stack.mjs', import.meta.url))], { stdio: 'inherit' });
await runDevSuite({ ...dev, open, run, native, cli, name: `node ${process.version}` });
