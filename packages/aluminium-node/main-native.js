// The main thread's native adapter for the shared runner
// (packages/aluminium-ts/host/runner.js documents the interface).

import { loadNative } from './native.js';

const native = loadNative();

export default {
  host: 'node',
  workerAdapter: new URL('./worker-native.js', import.meta.url).href,
  createApp() {
    const app = native.createApp();
    // The app id doubles as its handle, which any thread may use.
    return { app, handle: app };
  },
  capabilities: (headless, winui) => native.capabilities(headless, winui),
  applyOps: (app, json) => native.applyOps(app, json),
  run: (app, headless, winui) => native.run(app, headless, winui),
  winui: {
    check: (folder) => native.winuiCheck(folder),
    stage: (options) => native.winuiStage(JSON.stringify(options)),
    prepare: (folder) => native.winuiPrepare(folder),
    end: (code) => native.winuiEnd(code),
  },
  drive(app) {
    const driver = native.driveHeadless(app);
    return {
      command: (json) => native.driverCommand(driver, json),
      free: () => native.freeDriver(driver),
    };
  },
  delivered: (app) => native.delivered(app),
  free: (app) => native.freeApp(app),
  // The handle is the app's id; the addon forgets it when the app ends.
  closeHandle() {},
};
