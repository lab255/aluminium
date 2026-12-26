// The worker-model runner's lifecycle on Bun (see
// packages/aluminium-ts/test/host-lifecycle.mjs).
// Run: bun packages/aluminium-bun/test/lifecycle.test.mjs
import { runLifecycleSuite } from '../../aluminium-ts/test/host-lifecycle.mjs';
import mainNative from '../main-native.js';
import { capi } from '../ffi.js';

// Count handles at the FFI boundary: acquired by alu_app_handle (inside
// newApp), released by alu_handle_free.
let live = 0;
const { newApp, handleFree } = capi;
capi.newApp = () => {
  const parts = newApp();
  live++;
  return parts;
};
capi.handleFree = (handle) => {
  handleFree(handle);
  live--;
};
// How each app's worker is sent to.
const senders = new WeakMap();
const native = {
  ...mainNative,
  forward(app, send) {
    senders.set(app, send);
    mainNative.forward(app, send);
  },
};
await runLifecycleSuite(native, `bun ${Bun.version}`, {
  liveHandles: () => live,
  sendTo(app, batch) {
    app.delivered += 1;
    senders.get(app)(batch);
  },
});
