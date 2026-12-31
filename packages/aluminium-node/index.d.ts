// @able.online/aluminium-node: run Aluminium apps on Node.js, the UI on the main
// thread and the app's JavaScript in a worker (docs/TYPESCRIPT.md).

import type { Entry, OpenOptions, RunOptions, Session } from '@able.online/aluminium/host/runner.js';

export type { DriverCommand, Entry, OpenOptions, RunOptions, Session } from '@able.online/aluminium/host/runner.js';

/**
 * Run the app whose entry module is `entry` (a path or file URL) until it
 * quits, natively or with `{ headless: true }` on the headless backend.
 * Resolves to an exit code: 0, or 1 when the app could not start, the
 * backend failed, the app's worker died or the app reported uncaught
 * errors.
 */
export function run(entry: Entry, options?: RunOptions): Promise<number>;

/** Open the app on the headless backend for a test session. */
export function open(entry: Entry, options?: OpenOptions): Promise<Session>;

/** The op and event vocabulary's version (`PROTOCOL_VERSION`). */
export function protocolVersion(): number;
