// The worker-model runner's lifecycle on Node (see
// packages/aluminium-ts/test/host-lifecycle.mjs).
// Run: node packages/aluminium-node/test/lifecycle.test.mjs
import { runLifecycleSuite } from '../../aluminium-ts/test/host-lifecycle.mjs';
import mainNative from '../main-native.js';
import { loadNative } from '../native.js';

// The addon's own count: its handle is the app, held until the app ends.
const addon = loadNative();
await runLifecycleSuite(mainNative, `node ${process.version}`, {
  liveHandles: () => addon.__liveApps(),
  sendTo: (app, batch) => addon.__send(app, batch),
});
