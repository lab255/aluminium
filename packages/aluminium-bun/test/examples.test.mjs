// The TypeScript examples' sessions on Bun (the worker model, through the
// C ABI and bun:ffi). Run: bun packages/aluminium-bun/test/examples.test.mjs
import { runExampleSuite } from '../../aluminium-ts/test/example-sessions.mjs';
import { open } from '../index.js';

await runExampleSuite(open, `bun ${Bun.version}`);
