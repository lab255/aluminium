// @able.online/aluminium-node: run Aluminium apps on Node.js, with the UI on the main
// thread and the app's JavaScript in a worker (the worker model,
// docs/TYPESCRIPT.md).
//
//   import { run } from '@able.online/aluminium-node';
//   process.exitCode = await run('app.ts');
//
// The app itself imports the `@able.online/aluminium` package, as it would under
// `alu run` (QuickJS) or Bun.

import { runEntry, openEntry } from './host.js';
import mainNative from './main-native.js';
import { loadNative } from './native.js';

/**
 * Run the app whose entry module is `entry` (a path or file URL) until it
 * quits, natively, or with `{ headless: true }` on the headless backend
 * (build and validate the first frame, then return). Resolves to an exit
 * code: 1 when the app could not start, the backend failed or the app
 * reported uncaught errors.
 */
export function run(entry, options) {
  return runEntry(mainNative, entry, options);
}

/**
 * Open the app on the headless backend for a test session (see
 * `openEntry` in aluminium's host/runner.js): `command`, `act`, `settle`,
 * `close`.
 */
export function open(entry, options) {
  return openEntry(mainNative, entry, options);
}

/** The op and event vocabulary's version (`PROTOCOL_VERSION`). */
export function protocolVersion() {
  return loadNative().protocolVersion();
}
