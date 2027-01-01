// An app that is busy for as long as scripted-sessions.mjs says, so that what the
// user does meanwhile is in before the app hears of it, on a slow machine too.

// The types of Node are not here.
const { process, URL } = globalThis as any;
const { existsSync } = process.getBuiltinModule('node:fs');
const { workerData } = process.getBuiltinModule('node:worker_threads');

/** While this file is there, the app is busy. */
const hold = new URL(workerData.entry).searchParams.get('hold');

/** The app is busy, and what the user does meanwhile waits for it. */
export const busy = (change: () => void) => () => {
  const end = Date.now() + 20_000;
  while (existsSync(hold) && Date.now() < end) Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 2);
  change();
};
