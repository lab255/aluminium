// The main thread's side of the worker model, shared by the Node and Bun
// hosts (worker.js is the app's side).
//
// The main thread is the UI thread: it creates the app, starts the app's
// JavaScript in a Worker, applies the first op batch the worker builds,
// and then blocks in the native loop until the app quits. A host supplies
// a native adapter for its runtime:
//
//   interface MainNative {
//     workerAdapter: string;          // file URL of the worker-side module
//     createApp(): { app, handle };   // handle: a number any thread can use
//     applyOps(app, json): void;      // before the run; throws on failure
//     forward?(app, send): void;      // deliver event batches by calling
//                                     // send(json) on this thread (Bun);
//                                     // without it the worker listens
//                                     // natively (Node)
//     run(app, headless): void;       // blocks; throws on failure
//     drive(app): { command(json): string, free(): void };
//     delivered(app): number;         // event batches handed out so far
//     free(app): void;                // an app that never ran
//   }

import { Worker } from 'node:worker_threads';
import { pathToFileURL } from 'node:url';
import { resolve } from 'node:path';

const WORKER = new URL('./worker.js', import.meta.url).href;
const ALUMINIUM = new URL('../index.js', import.meta.url).href;

/** How long a stopping worker gets to run its cleanups. */
const STOP_MS = 2000;

function startWorker(native, entry, handle, state) {
  const entryUrl = entry instanceof URL ? entry.href : pathToFileURL(resolve(entry)).href;
  const worker = new Worker(new URL(WORKER), {
    workerData: { entry: entryUrl, aluminium: ALUMINIUM, adapter: native.workerAdapter, handle, state },
  });
  // Messages that arrive while the main thread is blocked in the native
  // loop are read when it returns.
  const inbox = [];
  const waiters = [];
  let exited = null;
  const push = (message) => {
    const waiter = waiters.shift();
    if (waiter) waiter(message);
    else inbox.push(message);
  };
  worker.on('message', push);
  worker.on('error', (e) => push({ type: 'failed', message: e && e.stack ? e.stack : String(e) }));
  worker.on('exit', (code) => {
    exited = code;
    push({ type: 'exit', code });
  });
  return {
    worker,
    get exited() {
      return exited;
    },
    next(ms) {
      if (inbox.length) return Promise.resolve(inbox.shift());
      return new Promise((done) => {
        let timer = null;
        const waiter = (message) => {
          if (timer) clearTimeout(timer);
          done(message);
        };
        waiters.push(waiter);
        if (ms !== undefined) {
          timer = setTimeout(() => {
            const i = waiters.indexOf(waiter);
            if (i >= 0) waiters.splice(i, 1);
            done({ type: 'timeout' });
          }, ms);
        }
      });
    },
  };
}

async function stopWorker(channel) {
  if (channel.exited === null) {
    channel.worker.postMessage({ type: 'stop' });
    for (;;) {
      const message = await channel.next(STOP_MS);
      if (message.type === 'stopped' || message.type === 'exit' || message.type === 'timeout') break;
    }
  }
  await channel.worker.terminate();
}

/**
 * Start the app in `entry` and apply its first frame. Resolves to the
 * running parts, or throws with the reason the app cannot start.
 */
async function prepare(native, entry) {
  const state = new Int32Array(new SharedArrayBuffer(8));
  const { app, handle } = native.createApp();
  const channel = startWorker(native, entry, handle, state);
  const ready = await channel.next();
  if (ready.type !== 'ready') {
    native.free(app);
    await channel.worker.terminate();
    const why = ready.type === 'exit' ? `the app's worker exited with code ${ready.code}` : ready.message;
    throw new Error(why);
  }
  try {
    for (const batch of ready.batches) native.applyOps(app, batch);
  } catch (e) {
    native.free(app);
    await stopWorker(channel);
    throw new Error(`the core rejected the first frame (a bug in aluminium): ${e.message}`);
  }
  if (native.forward) {
    native.forward(app, (batch) => channel.worker.postMessage({ type: 'events', batch }));
  }
  return { app, handle, channel, state };
}

/**
 * Run the app in `entry` until it quits: natively, or on the headless
 * backend with `headless` (build and validate the first frame, then
 * return). Resolves to the process exit code: 0, or 1 when the app could
 * not start, the backend failed, or the app reported uncaught errors
 * (printed to stderr as they happened).
 */
export async function runEntry(native, entry, { headless = false } = {}) {
  let parts;
  try {
    parts = await prepare(native, entry);
  } catch (e) {
    process.stderr.write(`alu: ${e.message}\n`);
    return 1;
  }
  const { app, channel, state } = parts;
  let failed = false;
  try {
    native.run(app, headless);
  } catch (e) {
    process.stderr.write(`alu: ${e.message}\n`);
    failed = true;
  }
  await stopWorker(channel);
  const errors = Atomics.load(state, 0);
  if (errors > 0) {
    process.stderr.write(
      `alu: ${errors === 1 ? 'the app reported an uncaught error' : `the app reported ${errors} uncaught errors`} (see above)\n`,
    );
    failed = true;
  }
  return failed ? 1 : 0;
}

/**
 * Open the app in `entry` on the headless backend for a test session: its
 * first frame is applied, and the returned session performs driver
 * commands (aluminium-capi's `driver` module lists them) and settles the
 * app's answers.
 */
export async function openEntry(native, entry) {
  const { app, channel, state } = await prepare(native, entry);
  const driver = native.drive(app);
  const command = (c) => JSON.parse(driver.command(JSON.stringify(c)));
  let closed = false;
  const session = {
    /** Errors the app reported so far. */
    get errors() {
      return Atomics.load(state, 0);
    },
    /** Run a driver command and return its result. */
    command,
    /**
     * Wait until the app has handled every event batch it was sent and
     * the core has applied every op batch it posted.
     */
    async settle({ timeout = 5000 } = {}) {
      const deadline = Date.now() + timeout;
      for (;;) {
        if (Atomics.load(state, 1) < native.delivered(app)) {
          if (Date.now() > deadline) throw new Error('the app did not answer its events in time');
          await new Promise((done) => setTimeout(done, 1));
          continue;
        }
        if (command({ cmd: 'posted' })) {
          command({ cmd: 'flush' });
          continue;
        }
        return;
      }
    },
    /** Run a driver command, then settle. */
    async act(c) {
      const result = command(c);
      await session.settle();
      return result;
    },
    /** End the session: the app stops and its worker exits. */
    async close() {
      if (closed) return;
      closed = true;
      driver.free();
      await stopWorker(channel);
    },
  };
  await session.settle();
  return session;
}
