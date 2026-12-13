// The worker-model runner's lifecycle on Bun (see
// packages/aluminium-ts/test/host-lifecycle.mjs).
// Run: bun packages/aluminium-bun/test/lifecycle.test.mjs
import { runLifecycleSuite } from '../../aluminium-ts/test/host-lifecycle.mjs';
import mainNative from '../main-native.js';

await runLifecycleSuite(mainNative, `bun ${Bun.version}`);
