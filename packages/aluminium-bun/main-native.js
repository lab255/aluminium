// The main thread's native adapter for the shared runner
// (packages/aluminium-ts/host/runner.js documents the interface), over the
// C ABI.
//
// The C ABI delivers event batches to a callback on the UI thread, here
// the main thread, which is inside alu_app_run while the app runs: Bun
// calls the JSCallback re-entrantly, and it forwards each batch to the
// worker as a message without waiting for it. The batch's bytes are valid
// only during the call, so they are decoded into a string first.

import { JSCallback } from 'bun:ffi';
import { capi, readUtf8 } from './ffi.js';

const BACKEND_PLATFORM = 0;
const BACKEND_HEADLESS = 1;

const callbacks = new Map();
const delivered = new Map();

export default {
  workerAdapter: new URL('./worker-native.js', import.meta.url).href,
  createApp: () => capi.newApp(),
  applyOps: (app, json) => capi.apply(app, json),
  forward(app, send) {
    delivered.set(app, 0);
    const callback = new JSCallback(
      (_userData, pointer, len) => {
        try {
          delivered.set(app, delivered.get(app) + 1);
          send(readUtf8(pointer, len));
        } catch (e) {
          // Never unwind into the library.
          process.stderr.write(`aluminium: cannot forward an event batch: ${e}\n`);
        }
      },
      { args: ['ptr', 'ptr', 'usize'], returns: 'void' },
    );
    callbacks.set(app, callback);
    capi.setEventCallback(app, callback.ptr);
  },
  run(app, headless) {
    try {
      capi.run(app, headless ? BACKEND_HEADLESS : BACKEND_PLATFORM);
    } finally {
      release(app);
    }
  },
  drive(app) {
    const driver = capi.driveHeadless(app);
    return {
      command: (json) => capi.driverCommand(driver, json),
      free() {
        capi.driverFree(driver);
        release(app);
      },
    };
  },
  delivered: (app) => delivered.get(app) ?? 0,
  free(app) {
    capi.free(app);
    release(app);
  },
};

/** The app is over: its callback is no longer called. */
function release(app) {
  const callback = callbacks.get(app);
  callbacks.delete(app);
  delivered.delete(app);
  if (callback) callback.close();
}
