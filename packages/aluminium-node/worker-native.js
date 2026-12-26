// The worker's native adapter (packages/aluminium-ts/host/worker.js): op
// batches go straight to the UI thread through the addon, and event
// batches arrive on this worker's event loop through a thread-safe
// function, without the main thread's JavaScript.

import { loadNative } from './native.js';

const native = loadNative();

export default {
  post: (handle, json) => native.post(handle, json),
  listen: (handle, callback) => native.listen(handle, callback),
  unlisten: (handle) => native.unlisten(handle),
  quit: (handle) => native.quit(handle),
  devAsk: (dev, json) => native.devAsk(dev, json),
  devReply: (dev, json) => native.devReply(dev, json),
};
