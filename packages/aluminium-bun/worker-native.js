// The worker's native adapter (packages/aluminium-ts/host/worker.js): op
// batches go straight to the UI thread through the C ABI's handle, which
// any thread may use. Event batches arrive as messages from the main
// thread (main-native.js), so there is no `listen`.

import { capi } from './ffi.js';

export default {
  post: (handle, json) => capi.post(handle, json),
  quit: (handle) => capi.quit(handle),
  devAsk: (dev, json) => capi.devAsk(dev, json),
  devReply: (dev, json) => capi.devReply(dev, json),
};
