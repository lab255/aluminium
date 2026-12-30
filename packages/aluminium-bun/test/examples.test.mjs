// The TypeScript examples' sessions, and the scripted
// ones (alerts), on Bun (the worker model, through the
// C ABI and bun:ffi). Run: bun packages/aluminium-bun/test/examples.test.mjs
import { runExampleSuite } from '../../aluminium-ts/test/example-sessions.mjs';
import { runPersons, runRefusals } from '../../aluminium-ts/test/refusals.mjs';
import { runWhose } from '../../aluminium-ts/test/whose.mjs';
import { runScriptedSessions } from '../../aluminium-ts/test/scripted-sessions.mjs';
import { open } from '../index.js';

await runExampleSuite(open, `bun ${Bun.version}`);
await runScriptedSessions(open, `bun ${Bun.version}`);
await runRefusals(open, `bun ${Bun.version}`);
await runPersons(open, `bun ${Bun.version}`);
await runWhose(open, `bun ${Bun.version}`);
