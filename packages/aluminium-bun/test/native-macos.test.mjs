// Native runs under Bun on macOS (CI's native macOS job; locally from an
// unsandboxed shell with a display): the shared native suite
// (packages/aluminium-ts/test/native-suite.mjs). Bun's path differs from
// Node's: the C ABI calls a JSCallback re-entrantly from inside the
// blocking AppKit loop.
//
// Run: bun packages/aluminium-bun/test/native-macos.test.mjs

import { fileURLToPath } from 'node:url';
import { join } from 'node:path';
import { runNativeSuite } from '../../aluminium-ts/test/native-suite.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));

runNativeSuite({ host: 'Bun', exec: process.execPath, cli: join(here, '..', 'bin', 'alu-bun.js') });
