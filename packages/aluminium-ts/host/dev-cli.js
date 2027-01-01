// `alu-node dev` and `alu-bun dev`: run an app, and show what is saved in the
// windows that are open. It has nothing that another program could not do:
// the app has a dev session, and dev-watch.js is a client of it.
//
// Neither runtime can replace its own process, nor end an app's code that is
// in an endless loop. So the app runs in a child process, which ends with the
// code AGAIN when it has to start anew.

import { spawn } from 'node:child_process';
import { realpathSync } from 'node:fs';
import { dirname, relative, resolve, sep } from 'node:path';
import { parseArgs } from 'node:util';
import { Worker } from 'node:worker_threads';
import { winuiArgument } from './winui.js';

const AGAIN = 75;

const options = {
  root: { type: 'string' },
  pin: { type: 'string', multiple: true, default: [] },
  strict: { type: 'boolean', default: false },
  poll: { type: 'string', default: '100' },
  debounce: { type: 'string', default: '30' },
  'load-timeout': { type: 'string', default: '5000' },
  json: { type: 'boolean', default: false },
  headless: { type: 'boolean', default: false },
  bench: { type: 'string', default: '0' },
};

export const devUsage = (name) => `usage: ${name} dev <entry.ts|entry.js> [options]

Run an app and show each save of its files in the windows that are open, with
the state they are in. A version with an error changes nothing, and the error
is printed.

  --root <dir>         the directory of the files that are reloaded (default:
                       the entry file's)
  --pin <glob>         load the modules that match only once; a change to one
                       starts the app again (may be repeated)
  --strict             go back at once from a version that reports an error
                       while it draws
  --poll <ms>          how often to look at the files (default: 100)
  --debounce <ms>      how long nothing may change before a save counts
                       (default: 30)
  --load-timeout <ms>  how long a version may take to load (default: 5000)
  --json               print what happens as JSON, one object for each line
  --headless           run without a window
  --winui[=<folder>]   WinUI on Windows, a preview (docs/WINUI.md)
  --bench <n>          reload the app n times, print how long it took, and quit
`;

function parse(args) {
  const { rest, windows } = winuiArgument(args);
  const { values, positionals } = parseArgs({ args: rest, options, allowPositionals: true });
  if (positionals.length !== 1) throw new Error('one entry file is needed');
  const numbers = Object.fromEntries(
    ['poll', 'debounce', 'load-timeout', 'bench'].map((name) => {
      const n = Number(values[name]);
      if (!Number.isInteger(n) || n < 0) throw new Error(`--${name} needs a whole number, not '${values[name]}'`);
      return [name, n];
    }),
  );
  return { ...values, ...numbers, poll: Math.max(numbers.poll, 1), file: positionals[0], windows };
}

/**
 * Carry out `<name> dev <args>`; resolves to the exit code. `script` is the
 * command's own file, `client` the URL of the host's `dev` module, and `host`
 * its `run`, `open` and `devMode`. The app's process has `env` beside its
 * environment, which counts for more.
 */
export async function runDev(name, args, { script, client, host, env }) {
  const child = args[0] === '--child';
  let given;
  try {
    given = parse(child ? args.slice(1) : args);
  } catch (e) {
    process.stderr.write(`${name} dev: ${e.message}\n\n${devUsage(name)}`);
    return 2;
  }
  return child ? runApp(name, given, client, await host()) : supervise(script, args, env);
}

/** Run the app's process, again whenever it asks for that. */
async function supervise(script, args, env) {
  let child;
  const signals = ['SIGINT', 'SIGTERM', 'SIGHUP'];
  // The terminal sends its own to both; this one ends when the app has.
  const pass = (signal) => child.kill(signal);
  for (const signal of signals) process.on(signal, pass);
  try {
    for (;;) {
      child = spawn(process.execPath, [...process.execArgv, script, 'dev', '--child', ...args], { stdio: 'inherit', env: { ...env, ...process.env } });
      const code = await new Promise((done) => {
        child.on('exit', (code, signal) => done(code ?? 128 + (signal === 'SIGINT' ? 2 : 15)));
        child.on('error', (e) => {
          process.stderr.write(`${e.message}\n`);
          done(1);
        });
      });
      if (code !== AGAIN) return code;
    }
  } finally {
    for (const signal of signals) process.off(signal, pass);
  }
}

async function runApp(name, given, client, { run, open, devMode }) {
  const dev = devMode({
    ...(given.root === undefined ? {} : { root: resolve(given.root) }),
    pinned: given.pin,
    loadTimeoutMs: given['load-timeout'],
  });
  const file = resolve(given.file);
  // The session's own: where the entry file is, not a link to it.
  const real = (path) => {
    try {
      return realpathSync(path);
    } catch {
      return path; // The host says that it is not there.
    }
  };
  const dir = real(given.root === undefined ? dirname(real(file)) : resolve(given.root));
  const entry = relative(dir, real(file)).split(sep).join('/');
  const flags = new Int32Array(new SharedArrayBuffer(4));
  const watch = { name, handle: dev.handle, client, dir, entry, options: given, flags };
  const worker = new Worker(new URL('./dev-watch.js', import.meta.url), { workerData: { devWatch: watch } });
  let failed = false;
  let saved = null;
  await new Promise((ready, reject) => {
    worker.on('error', reject);
    worker.on('message', (message) => {
      if (message === 'ready') ready();
      if (message === 'failed') failed = true;
      if (message === 'saved') saved?.();
    });
  });
  let code;
  for (;;) {
    const save = new Promise((resolve) => (saved = resolve));
    code = given.headless ? await runHeadless(open, file, dev) : await run(file, { dev, windows: given.windows });
    // An app that never started has not ended either: wait for a save.
    if (code !== 1 || !(await dev.failedToStart())) break;
    if (given.bench > 0) break;
    await save;
  }
  // What it still has to print.
  await new Promise((done) => setTimeout(done, 20));
  await worker.terminate();
  dev.close();
  if (Atomics.load(flags, 0) === 1) return AGAIN;
  return failed || code !== 0 ? 1 : 0;
}

/** Run on the headless backend until the app quits. */
async function runHeadless(open, file, dev) {
  let session;
  try {
    session = await open(file, { dev });
  } catch (e) {
    if (!(await dev.failedToStart())) process.stderr.write(`alu: ${e.message}\n`);
    return 1;
  }
  while (!session.command({ cmd: 'quit?' })) await new Promise((done) => setTimeout(done, 5));
  await session.close();
  return 0;
}
