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
//     createApp(): { app, handle };   // app: opaque, one per launch;
//                                     // handle: a number any thread can use
//     capabilities(headless, winui): string; // what the run's backend will
//                                     // declare, as JSON
//     applyOps(app, json): void;      // before the run; throws on failure
//     forward?(app, send): void;      // deliver event batches by calling
//                                     // send(json) on this thread (Bun);
//                                     // without it the worker listens
//                                     // natively (Node)
//     run(app, headless, winui): void; // blocks; throws on failure
//     winui: {                        // WinUI on Windows (winui.js):
//       check(folder): string | null, // what is wrong with its runtime
//       stage(options): void,         // fill a folder with it; throws
//       prepare(folder): void,        // before the first run; throws
//       end(code): void,              // as the last thing of the process
//     };
//     drive(app): { command(json): string, free(): void };
//     delivered(app): number;         // event batches handed out so far
//     free(app): void;                // an app that never ran
//     closeHandle(handle): void;      // once the worker can no longer post
//     host: string;                   // 'node' or 'bun', for dev mode
//     stopped?(held): void;           // how much of the app its runtime still
//                                     // held once stopped (tests)
//   }
//
// The worker may die while the app runs (process.exit in app code). It then
// ends the app natively (worker.js), the run returns, and the runner fails
// the run: a worker that exits without being asked is a failure.

import { Worker } from 'node:worker_threads';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { resolve } from 'node:path';
import { startWinUi } from './winui.js';

const WORKER = new URL('./worker.js', import.meta.url).href;
const ALUMINIUM = new URL('../index.js', import.meta.url).href;

/** How long a stopping worker gets to run its cleanups. */
const STOP_MS = 2000;

/** How much longer than its first version may take a worker gets to say so. */
const GRACE_MS = 1000;

/**
 * The file URL of an app's entry module: a path (relative to the working
 * directory), or anything with a string `href` (a URL). Throws for
 * anything else, before any native resource is allocated.
 */
export function entryUrl(entry) {
  if (typeof entry === 'string') return pathToFileURL(resolve(entry)).href;
  if (entry !== null && typeof entry === 'object' && typeof entry.href === 'string') {
    return new URL(entry.href).href;
  }
  throw new TypeError(`aluminium: an app's entry is a path or a URL, not ${typeof entry === 'object' ? JSON.stringify(entry) : String(entry)}`);
}

/** The family of a batch that is one `RegisterFont` op, else null. */
function fontOf(batch) {
  // Cheap first: a font batch starts with its op.
  if (!batch.startsWith('[{"RegisterFont"')) return null;
  try {
    const ops = JSON.parse(batch);
    return ops.length === 1 && ops[0].RegisterFont ? ops[0].RegisterFont.family : null;
  } catch {
    return null;
  }
}

function startWorker(native, entryUrl, handle, state, { headless, winui, dev }) {
  const worker = new Worker(new URL(WORKER), {
    workerData: { entry: entryUrl, aluminium: ALUMINIUM, adapter: native.workerAdapter, handle, state, capabilities: native.capabilities(headless, winui), dev },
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
    /** End the worker. Bun never settles `terminate()` for one that has exited. */
    async end() {
      if (exited !== null) return;
      await Promise.race([worker.terminate(), new Promise((done) => worker.once('exit', done))]);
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
          // Where this thread was held up, the message may be there already, but
          // the timer comes first: what is there is read before it counts.
          timer = setTimeout(() => setImmediate(() => {
            const i = waiters.indexOf(waiter);
            if (i < 0) return;
            waiters.splice(i, 1);
            done({ type: 'timeout' });
          }), ms);
        }
      });
    },
  };
}

/**
 * Tell the adapter's observer what the stopped app's runtime still holds. It
 * hears nothing of an app that ends its worker, or is busy for too long,
 * after the stop; and what it throws is reported and stops nothing.
 */
async function observeHeld(native, channel) {
  const message = await channel.next(STOP_MS);
  if (message.type !== 'held') return;
  try {
    native.stopped(message.held);
  } catch (e) {
    process.stderr.write(`aluminium: error in the adapter's stopped(): ${e && e.stack ? e.stack : e}\n`);
  }
}

/**
 * Stop the worker: ask it to close the app's windows, wait, then end it.
 * Resolves to `null` when it stopped as asked, or to why it did not (it
 * had exited on its own, or did not answer in time).
 */
async function stopWorker(native, channel) {
  let problem = null;
  if (channel.exited !== null) {
    problem = `the app's worker exited with code ${channel.exited} while the app was running`;
    await channel.end();
    return problem;
  }
  try {
    channel.worker.postMessage({ type: 'stop' });
  } catch {
    // Bun throws for a worker that has exited; its exit message follows.
  }
  for (;;) {
    const message = await channel.next(STOP_MS);
    if (message.type === 'stopped') {
      if (native.stopped) await observeHeld(native, channel);
      break;
    }
    if (message.type === 'exit') {
      problem = `the app's worker exited with code ${message.code} while the app was running`;
      break;
    }
    if (message.type === 'timeout') {
      problem = `the app's worker did not stop within ${STOP_MS} ms`;
      break;
    }
  }
  await channel.end();
  return problem;
}

/**
 * Start the app in `entry` and apply its first frame. Resolves to the
 * running parts, or throws with the reason the app cannot start.
 */
async function prepare(native, entry, { headless, windows, dev }) {
  if (dev) dev.waiting = false;
  const url = entryUrl(entry);
  const winui = startWinUi(native, url, { windows, headless });
  const state = new Int32Array(new SharedArrayBuffer(8));
  const { app, handle } = native.createApp();
  let channel;
  let link;
  try {
    link = dev && { handle: dev.handle, ...dev.bind(app, { entry: fileURLToPath(url), host: native.host, headless }) };
    channel = startWorker(native, url, handle, state, { headless, winui, dev: link });
    if (dev) channel.worker.on('exit', () => dev.stopped());
  } catch (e) {
    native.free(app);
    native.closeHandle(handle);
    throw e;
  }
  let ready = await channel.next();
  if (ready.type === 'loading') {
    // Code that never ends its first turn cannot say that it is late.
    const { loadTimeoutMs } = link;
    const started = performance.now();
    ready = await channel.next(loadTimeoutMs + GRACE_MS);
    if (ready.type === 'timeout') {
      await channel.end();
      const seconds = ((performance.now() - started) / 1000).toFixed(1);
      ready.message = `the app's code does not answer: is it in an endless loop? (waited ${seconds} s)`;
      dev.failed({ kind: 'timeout', message: ready.message, version: 0, at: { path: link.entry, line: 1, column: 1 } });
    }
  }
  if (ready.type !== 'ready') {
    native.free(app);
    await channel.end();
    native.closeHandle(handle);
    if (dev) dev.waiting = await dev.failedToStart();
    const why = ready.type === 'exit' ? `the app's worker exited with code ${ready.code}` : ready.message;
    throw new Error(why);
  }
  try {
    for (const batch of ready.batches) {
      try {
        native.applyOps(app, batch);
      } catch (e) {
        // `registerFont` sends its op as a batch of its own: a font the
        // core refuses (an unreadable file) is the app's error, reported,
        // not a broken first frame.
        const font = fontOf(batch);
        if (!font) throw e;
        // The core's message names the family.
        process.stderr.write(`aluminium: registerFont(): ${e.message.replace(/^aluminium: /, '')}\n`);
        Atomics.add(state, 0, 1);
      }
    }
  } catch (e) {
    native.free(app);
    await stopWorker(native, channel);
    native.closeHandle(handle);
    throw new Error(`the core rejected the first frame (a bug in aluminium): ${e.message}`);
  }
  if (native.forward) {
    native.forward(app, (batch) => channel.worker.postMessage({ type: 'events', batch }));
  }
  return { app, handle, channel, state, winui };
}

/**
 * Run the app in `entry` until it quits: natively, or on the headless
 * backend with `headless` (build and validate the first frame, then
 * return). Resolves to the process exit code: 0, or 1 when the app could
 * not start, the backend failed, or the app reported uncaught errors
 * (printed to stderr as they happened).
 *
 * `windows.winui` asks for WinUI on Windows (winui.js).
 *
 * `dev` is a dev session (devMode() of the host's `dev` module): the app's
 * code can then be replaced while it runs.
 */
export async function runEntry(native, entry, { headless = false, windows, dev } = {}) {
  let parts;
  try {
    parts = await prepare(native, entry, { headless, windows, dev });
  } catch (e) {
    // In dev mode the session says it, to whoever drives it, if it can.
    if (!dev?.waiting) process.stderr.write(`alu: ${e.message}\n`);
    return 1;
  }
  const { app, handle, channel, state, winui } = parts;
  let failed = false;
  try {
    native.run(app, headless, winui);
  } catch (e) {
    process.stderr.write(`alu: ${e.message}\n`);
    failed = true;
  }
  dev?.stopped();
  const problem = await stopWorker(native, channel);
  native.closeHandle(handle);
  if (problem) {
    process.stderr.write(`alu: ${problem}\n`);
    failed = true;
  }
  const errors = Atomics.load(state, 0);
  // An app that is being worked on has errors; the session told them.
  if (errors > 0 && !dev) {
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
 * app's answers. Once `close()` is called every other method throws.
 */
export async function openEntry(native, entry, { dev } = {}) {
  const { app, handle, channel, state } = await prepare(native, entry, { headless: true, dev });
  let driver;
  try {
    driver = native.drive(app);
  } catch (e) {
    // Driving consumes the app even when it fails.
    await stopWorker(native, channel);
    native.closeHandle(handle);
    throw e;
  }
  let closed = false;
  let closing = null;
  // What the session sends waits for the UI thread, like all posted work;
  // nobody else runs it here.
  const pump = dev && setInterval(() => {
    if (command({ cmd: 'posted' })) command({ cmd: 'flush' });
  }, 2);
  const open = () => {
    if (closed) throw new Error('aluminium: this session is closed');
  };
  const command = (c) => {
    open();
    // Serializing runs the caller's code (toJSON, getters), which may close
    // the session: check again right before the native call.
    const json = JSON.stringify(c);
    open();
    return JSON.parse(driver.command(json));
  };
  const session = {
    /** Errors the app reported so far. */
    get errors() {
      return Atomics.load(state, 0);
    },
    /** Run a driver command and return its result. */
    command,
    /**
     * Wait until the app has handled every event batch it was sent and
     * the core has applied every op batch it posted. Throws if the app's
     * worker exited, or the session was closed meanwhile.
     */
    async settle({ timeout = 5000 } = {}) {
      const deadline = Date.now() + timeout;
      for (;;) {
        open();
        if (channel.exited !== null) {
          throw new Error(`the app's worker exited with code ${channel.exited}`);
        }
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
    /**
     * Run a driver command, then settle. Returns the command's result,
     * except for `quit`, which returns whether the app had quit once it
     * settled (the app's own answer to the Quit comes after the command).
     */
    async act(c) {
      const result = command(c);
      await session.settle();
      return c && c.cmd === 'quit' ? command({ cmd: 'quit?' }) : result;
    },
    /**
     * End the session: the app stops and its worker exits. Every call
     * resolves once that has finished.
     */
    close() {
      if (closing) return closing;
      closed = true;
      clearInterval(pump);
      dev?.stopped();
      closing = (async () => {
        try {
          driver.free();
        } finally {
          await stopWorker(native, channel);
          native.closeHandle(handle);
        }
      })();
      return closing;
    },
  };
  await session.settle();
  return session;
}
