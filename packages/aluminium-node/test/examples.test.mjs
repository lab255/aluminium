// The TypeScript examples' sessions on Node (the worker model, through the
// aluminium-node addon). Run: node packages/aluminium-node/test/examples.test.mjs
import { runExampleSuite } from '../../aluminium-ts/test/example-sessions.mjs';
import { open } from '../index.js';

await runExampleSuite(open, `node ${process.version}`);
