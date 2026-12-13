// The worker-model runner's lifecycle on Node (see
// packages/aluminium-ts/test/host-lifecycle.mjs).
// Run: node packages/aluminium-node/test/lifecycle.test.mjs
import { runLifecycleSuite } from '../../aluminium-ts/test/host-lifecycle.mjs';
import mainNative from '../main-native.js';

await runLifecycleSuite(mainNative, `node ${process.version}`);
