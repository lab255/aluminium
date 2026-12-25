// The TypeScript examples' sessions, and the scripted
// ones (alerts), on Node (the worker model, through the
// aluminium-node addon). Run: node packages/aluminium-node/test/examples.test.mjs
import { runExampleSuite } from '../../aluminium-ts/test/example-sessions.mjs';
import { runScriptedSessions } from '../../aluminium-ts/test/scripted-sessions.mjs';
import { open } from '../index.js';

await runExampleSuite(open, `node ${process.version}`);
await runScriptedSessions(open, `node ${process.version}`);
