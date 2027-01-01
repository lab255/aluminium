// The main thread's native adapter for the shared runner
// (packages/aluminium-ts/host/runner.js documents the interface), over the
// C ABI.
//
// The C ABI delivers event batches to a callback on the UI thread, here
// the main thread, which is inside alu_app_run while the app runs: Bun
// calls the JSCallback re-entrantly, and it forwards each batch to the
// worker as a message without waiting for it. The batch's bytes are valid
// only during the call, so they are decoded into a string first.
//
// The runner's `app` is an object of this adapter's own, one per launch:
// it carries the AluApp pointer, the callback and the delivery count. They
// cannot be keyed by the pointer, because alu_app_run and
// alu_app_drive_headless free the AluApp at once and the allocator hands
// the same address to the next app while the first still runs.

import { JSCallback } from 'bun:ffi';
import { capi as realCapi, readUtf8 } from './ffi.js';

const BACKEND_PLATFORM = 0;
const BACKEND_HEADLESS = 1;
const BACKEND_WINUI = 2;

const backendOf = (headless, winui) => (headless ? BACKEND_HEADLESS : winui ? BACKEND_WINUI : BACKEND_PLATFORM);

/** A timer of this adapter's own, whose event is the first of a run: above
 *  the ids an app uses. */
const STARTED_TIMER = 2 ** 41;

/**
 * The adapter over `capi` (ffi.js's bindings; a test passes a stand-in,
 * for instance one that hands every app the same address).
 */
export function createMainNative(capi) {
  return {
    host: 'bun',
    workerAdapter: new URL('./worker-native.js', import.meta.url).href,
    createApp() {
      const { app, handle } = capi.newApp();
      return { app: { pointer: app, handle, callback: null, delivered: 0, known: null }, handle };
    },
    capabilities: (headless, winui) => capi.backendCapabilities(backendOf(headless, winui)),
    applyOps: (app, json) => capi.apply(app.pointer, json),
    forward(app, send) {
      const callback = new JSCallback(
        (_userData, pointer, len) => {
          try {
            app.delivered += 1;
            if (app.known !== null) {
              // The run has started: what the backend declared by now.
              const now = capi.handleCapabilities(app.handle);
              if (now !== app.known) {
                app.delivered += 1;
                send(`{"capabilities":${now}}`);
              }
              app.known = null;
            }
            send(readUtf8(pointer, len));
          } catch (e) {
            // Never unwind into the library.
            process.stderr.write(`aluminium: cannot forward an event batch: ${e}\n`);
          }
        },
        { args: ['ptr', 'ptr', 'usize'], returns: 'void' },
      );
      app.callback = callback;
      capi.setEventCallback(app.pointer, callback.ptr);
    },
    run(app, headless, winui) {
      const backend = backendOf(headless, winui);
      try {
        if (!headless) {
          app.known = capi.backendCapabilities(backend);
          capi.apply(app.pointer, JSON.stringify([{ StartTimer: { id: STARTED_TIMER, ms: 1, repeat: false } }]));
        }
        capi.run(app.pointer, backend);
      } finally {
        release(app);
      }
    },
    winui: {
      check: (folder) => capi.winuiCheck(folder),
      stage: (options) => capi.winuiStage(JSON.stringify(options)),
      prepare: (folder) => capi.winuiPrepare(folder),
      end: (code) => capi.winuiEnd(code),
    },
    drive(app) {
      let driver;
      try {
        driver = capi.driveHeadless(app.pointer);
      } catch (e) {
        // The C ABI consumed the app even so.
        release(app);
        throw e;
      }
      return {
        command: (json) => capi.driverCommand(driver, json),
        free() {
          try {
            capi.driverFree(driver);
          } finally {
            release(app);
          }
        },
      };
    },
    delivered: (app) => app.delivered,
    free(app) {
      try {
        capi.free(app.pointer);
      } finally {
        release(app);
      }
    },
    closeHandle: (handle) => capi.handleFree(handle),
  };
}

export default createMainNative(realCapi);

/** The app is over: its callback is no longer called. */
function release(app) {
  app.pointer = 0;
  const callback = app.callback;
  app.callback = null;
  if (callback) callback.close();
}
