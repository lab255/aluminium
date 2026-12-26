// The app's side of the worker model, shared by the Node and Bun hosts.
//
// The main thread runs the native UI loop (runner.js); this Worker runs the
// app's JavaScript with an event loop of its own. It installs the host the
// `aluminium` module talks to (index.js documents the interface), imports
// the module and the app's entry, builds the first op batch and hands it to
// the main thread, which applies it and starts the backend. From then on op
// batches go straight to the native side (`native.post`, from this thread)
// and event batches come back either through the native side's thread-safe
// callback (`native.listen`, Node) or as messages the main thread forwards
// (Bun). Either way the UI thread never waits for this one.
//
// workerData:
//   entry      file URL of the app's entry module
//   aluminium  file URL of the `aluminium` module (index.js)
//   adapter    file URL of the host's worker-side native module; its
//              default export is `{ post(handle, json): boolean,
//              quit(handle): boolean, listen?(handle, cb),
//              unlisten?(handle) }`
//   handle     the app's handle (a number), valid on any thread
//   state      Int32Array on a SharedArrayBuffer: [0] errors reported,
//              [1] event batches handled (for a test driver's settle)
//   capabilities  what the backend will declare, as JSON
//
// Messages to the main thread: { type: 'ready', batches } once the first
// frame's ops are built; { type: 'failed', message } if the app cannot
// start; { type: 'stopped' } after a stop, and a turn later { type: 'held',
// held } with how much of the app the runtime still holds (all zero, or
// something leaked). From it: { type: 'events',
// batch } and { type: 'stop' }. A batch is an array of events; an object is
// the host's own: { capabilities } when the backend, once started, declared
// others.

import { parentPort, workerData } from 'node:worker_threads';
import { writeSync } from 'node:fs';
import { format } from 'node:util';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const { entry, aluminium, adapter, handle, state, capabilities } = workerData;
const ERRORS = 0;
const HANDLED = 1;

// ---------------------------------------------------------------------------
// Output. A Node worker's process.stdout is piped through the main thread,
// which is blocked in the native loop while the app runs, so console output
// would wait for the app to quit. Write synchronously to the file
// descriptors instead, as the QuickJS host does.

function print(fd, args) {
  const text = format(...args);
  try {
    writeSync(fd, text.endsWith('\n') ? text : `${text}\n`);
  } catch {
    // A closed pipe must not take the app down.
  }
}

let indent = '';
const out = (...args) => print(1, indent ? [format(...args).replace(/^/gm, indent)] : args);
const err = (...args) => print(2, indent ? [format(...args).replace(/^/gm, indent)] : args);
const counts = new Map();
const timers = new Map();
const label = (l) => (l === undefined ? 'default' : String(l));
Object.assign(console, {
  log: out,
  info: out,
  debug: out,
  dir: (value) => out(value),
  table: out,
  warn: err,
  error: err,
  trace: (...args) => {
    const stack = (new Error().stack || '').split('\n').slice(2).join('\n');
    err(`Trace${args.length ? `: ${format(...args)}` : ''}\n${stack}`);
  },
  assert: (condition, ...args) => {
    if (!condition) err(args.length ? `Assertion failed: ${format(...args)}` : 'Assertion failed');
  },
  count: (l) => {
    const name = label(l);
    const n = (counts.get(name) || 0) + 1;
    counts.set(name, n);
    out(`${name}: ${n}`);
  },
  countReset: (l) => counts.delete(label(l)),
  time: (l) => timers.set(label(l), performance.now()),
  timeLog: (l, ...args) => {
    const name = label(l);
    if (!timers.has(name)) return err(`Timer '${name}' does not exist`);
    out(`${name}: ${(performance.now() - timers.get(name)).toFixed(3)}ms`, ...args);
  },
  timeEnd: (l) => {
    const name = label(l);
    if (!timers.has(name)) return err(`Timer '${name}' does not exist`);
    out(`${name}: ${(performance.now() - timers.get(name)).toFixed(3)}ms`);
    timers.delete(name);
  },
  group: (...args) => {
    if (args.length) out(...args);
    indent += '  ';
  },
  groupCollapsed: (...args) => console.group(...args),
  groupEnd: () => {
    indent = indent.slice(2);
  },
});

// ---------------------------------------------------------------------------
// Errors: printed with the `aluminium:` prefix and counted, so the runner
// exits non-zero (the QuickJS host does the same).

function describe(error) {
  if (error instanceof Error) return error.stack || String(error);
  if (typeof error === 'string') return error;
  try {
    return format(error);
  } catch {
    return String(error);
  }
}

function report(context, error) {
  print(2, [`aluminium: ${context}: ${describe(error)}`]);
  Atomics.add(state, ERRORS, 1);
}

process.on('uncaughtException', (error) => report('uncaught error', error));

// A worker that exits while the app runs (the app called process.exit, say)
// can no longer answer its windows, and the main thread is blocked in the
// native loop, where it cannot see the exit. End the app natively, so the
// run returns and the runner reports the exit.
process.on('exit', () => {
  if (native && (phase === 'start' || phase === 'run')) {
    try {
      native.quit(handle);
    } catch {
      // The app is over either way.
    }
  }
});
process.on('unhandledRejection', (reason) => report('uncaught error in promise (async handler?)', reason));

function fail(message) {
  parentPort.postMessage({ type: 'failed', message });
}

// ---------------------------------------------------------------------------
// Module resolution: the app imports the bare specifier 'aluminium', which
// must be the very module this worker loaded (it holds the runtime), even
// when the app's directory has no node_modules (the examples in the repo).

const packageDir = new URL('.', aluminium);

function resolveAluminium(specifier) {
  if (specifier === 'aluminium') return aluminium;
  if (specifier.startsWith('aluminium/')) return new URL(specifier.slice('aluminium/'.length), packageDir).href;
  return null;
}

async function installResolver() {
  if (typeof Bun !== 'undefined') {
    const { fileURLToPath } = await import('node:url');
    Bun.plugin({
      name: 'aluminium',
      setup(build) {
        build.onResolve({ filter: /^aluminium(\/.*)?$/ }, (args) => ({
          path: fileURLToPath(resolveAluminium(args.path)),
        }));
      },
    });
    return;
  }
  const module = await import('node:module');
  if (typeof module.registerHooks !== 'function') {
    throw new Error(`Node ${process.versions.node} lacks module.registerHooks; Aluminium needs Node 22.15 or later`);
  }
  module.registerHooks({
    resolve(specifier, context, nextResolve) {
      const url = resolveAluminium(specifier);
      return url ? { url, shortCircuit: true } : nextResolve(specifier, context);
    },
  });
}

// ---------------------------------------------------------------------------
// The host.

let runtime = null;
let phase = 'load';
const startBatches = [];
let native = null;

Object.defineProperty(globalThis, Symbol.for('aluminium.host'), {
  value: Object.freeze({
    send(batch) {
      if (phase === 'load' || phase === 'start') {
        // The first frame: the main thread applies these before the run.
        startBatches.push(String(batch));
        return;
      }
      if (phase === 'stopped') return;
      try {
        // false: the app is over; its last ops have nowhere to go.
        native.post(handle, String(batch));
      } catch (e) {
        report('the core rejected an op batch (a bug in aluminium)', e);
      }
    },
    report,
    // A font registered by a relative path is found beside the entry
    // module, as under `alu run`. Resolved as a path, not as a URL: `#`,
    // `?` and `%` are ordinary characters in a file's name.
    resolvePath(path) {
      return resolve(dirname(fileURLToPath(entry)), path);
    },
    attach(r) {
      runtime = r;
    },
    platform: { darwin: 'macos', win32: 'windows' }[process.platform] ?? 'linux',
    teardown() {
      // The last window closed: the core quits, and the runner stops this
      // worker once the backend returns.
    },
  }),
  writable: false,
  configurable: false,
  enumerable: false,
});

/** Count an event batch as handled once its follow-up work has run. */
function handled() {
  setImmediate(() => {
    Atomics.add(state, HANDLED, 1);
    Atomics.notify(state, HANDLED);
  });
}

function dispatch(batch) {
  if (phase !== 'run') return;
  if (batch.startsWith('{')) {
    runtime.capabilities(JSON.stringify(JSON.parse(batch).capabilities));
    handled();
    return;
  }
  try {
    runtime.dispatch(batch);
  } catch (e) {
    report('uncaught error while dispatching events', e);
  }
  handled();
}

function stop() {
  if (phase === 'stopped') return;
  phase = 'stopped';
  try {
    if (native.unlisten) native.unlisten(handle);
  } catch {
    // The app is over either way.
  }
  try {
    if (runtime) runtime.stop();
  } catch (e) {
    report('error while closing the windows', e);
  }
  parentPort.postMessage({ type: 'stopped' });
  // Handlers that waited for an answer (an alert's, a dialog's) got it from
  // the stop and go on in microtasks: count when those have run. One turn, so
  // that a handler which never ends holds up nothing.
  setImmediate(() => parentPort.postMessage({ type: 'held', held: runtime?.held() }));
}

parentPort.on('message', (message) => {
  if (message.type === 'events') dispatch(message.batch);
  else if (message.type === 'stop') stop();
});

async function main() {
  native = (await import(adapter)).default;
  await installResolver();
  try {
    await import(aluminium);
  } catch (e) {
    return fail(`cannot load the aluminium module: ${describe(e)}`);
  }
  try {
    await import(entry);
  } catch (e) {
    return fail(describe(e));
  }
  const windows = runtime ? runtime.loaded() : 0;
  if (windows === 0) {
    return fail(`${new URL(entry).pathname}: the script never called run(...) from the 'aluminium' module`);
  }
  if (native.listen) native.listen(handle, dispatch);
  phase = 'start';
  try {
    runtime.capabilities(capabilities);
    runtime.start();
  } catch (e) {
    report('error while opening the windows', e);
  }
  phase = 'run';
  parentPort.postMessage({ type: 'ready', batches: startBatches.splice(0) });
}

main().catch((e) => fail(describe(e)));
