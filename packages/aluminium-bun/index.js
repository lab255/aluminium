// @able.online/aluminium-bun: run Aluminium apps on Bun, with the UI on the main thread
// and the app's JavaScript in a worker (the worker model,
// docs/TYPESCRIPT.md), over the C ABI through bun:ffi.
//
//   import { run } from '@able.online/aluminium-bun';
//   process.exitCode = await run('app.ts');

import { runEntry, openEntry } from './host.js';
import mainNative from './main-native.js';
import { capi } from './ffi.js';

/**
 * Run the app whose entry module is `entry` until it quits, natively, or
 * with `{ headless: true }` on the headless backend. Resolves to an exit
 * code, as `alu run` would exit.
 */
export function run(entry, options) {
  return runEntry(mainNative, entry, options);
}

/** Open the app on the headless backend for a test session. */
export function open(entry, options) {
  return openEntry(mainNative, entry, options);
}

/** The op and event vocabulary's version (`PROTOCOL_VERSION`). */
export function protocolVersion() {
  return capi.protocolVersion();
}
