// The worker of `alu-node dev` and `alu-bun dev`, a client of the app's dev
// session beside the app's own two threads. It sends the files that were
// saved, prints what becomes of them, and does `--bench`. The same as
// crates/alu/src/{dev,watch}.rs do for `alu dev`.
//
// workerData: { handle, client, dir, entry, options, flags }: `client` is the
// URL of the module with `devClient`; `flags[0]` is set to 1 when the process
// is to start again.

import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync, writeSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { performance } from 'node:perf_hooks';
import { isMainThread, parentPort, workerData } from 'node:worker_threads';

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const digest = (text) => createHash('sha256').update(text).digest('hex');

/** How long a file has to be gone to count as removed, or empty to count as
 *  emptied: a save may do either first, and write only then. */
const MISSING_MS = 500;

/** Which files changed since they were last handed out: by size, time and
 *  inode, as a file that takes the place of another may have the same of both. */
export class Watcher {
  constructor(dir, { poll, debounce }) {
    Object.assign(this, { dir, poll, quiet: debounce, seen: new Map(), changed: new Set(), last: 0 });
  }

  /** How long to wait before the next look. */
  pause() {
    return this.changed.size === 0 ? this.poll : Math.min(this.quiet, this.poll);
  }

  stamp(path) {
    // Windows has files with numbers that are too big for a `number`.
    try {
      const found = statSync(join(this.dir, path), { throwIfNoEntry: false, bigint: true });
      return found?.isFile() ? `${found.size} ${found.mtimeNs} ${found.ino}` : null;
    } catch (e) {
      if (isNoFile(e)) return null;
      throw e;
    }
  }

  /**
   * Look at `paths`, at the time `now`. Once a save is over, the files that
   * may have changed: also those that it sees for the first time, as they may
   * have changed since the app read them.
   */
  look(paths, now) {
    for (const path of [...this.seen.keys()]) {
      if (paths.has(path)) continue;
      this.seen.delete(path);
      this.changed.delete(path);
    }
    for (const path of paths) {
      const stamp = this.stamp(path);
      if (this.seen.has(path) && this.seen.get(path) === stamp) continue;
      this.seen.set(path, stamp);
      this.changed.add(path);
      this.last = now;
    }
    // Gone or empty: most likely in the middle of a save.
    const begun = [...this.changed].some((path) => this.seen.get(path)?.startsWith('0 ') ?? true);
    if (this.changed.size === 0 || now - this.last < (begun ? MISSING_MS : this.quiet)) return null;
    const changed = this.changed;
    this.changed = new Set();
    return changed;
  }

  /**
   * Whether `paths`, which were read after `look` handed them out, are still
   * as it saw them. If not, what was read may be half of a save: the next
   * look sees that one.
   */
  unchanged(paths) {
    return [...paths].every((path) => !this.seen.has(path) || this.seen.get(path) === this.stamp(path));
  }
}

/** `row/index.ts`, which Bun looks for, is in no directory where `row` is a file. */
const isNoFile = ({ code }) => code === 'ENOENT' || code === 'ENOTDIR';

/** The text of a file, or `null` when it is not there. */
function read(dir, path) {
  try {
    return readFileSync(join(dir, path), 'utf8');
  } catch (e) {
    if (isNoFile(e)) return null;
    throw e;
  }
}

/** Send each save of a file of the app, for as long as the worker lives. */
async function follow(client, dir, options) {
  let watcher = new Watcher(dir, options);
  let started = false;
  const saved = new Set(); // since the version that runs was made
  let failed = null; // the change that failed, if the last one did
  for (;;) {
    await sleep(watcher.pause());
    const status = await client.status();
    if (started && !status.digest) {
      // It had, but it did not come up. What was saved since may be the repair.
      watcher = new Watcher(dir, options);
      saved.clear();
      failed = null;
    }
    started = !!status.digest;
    const changed = watcher.look(new Set(status.watched), performance.now());
    if (!changed) continue;
    if (!status.digest) {
      // The first version did not start. Once one of its files is another
      // than the one that failed, the app can try again.
      const was = new Map((status.failed?.modules ?? []).map((m) => [m.path, m.digest]));
      if (!status.failed) continue;
      const news = [...changed].some((path) => {
        const text = read(dir, path);
        return (text === null ? undefined : digest(text)) !== was.get(path);
      });
      if (news && watcher.unchanged(changed)) parentPort.postMessage('saved');
      continue;
    }
    for (const path of changed) saved.add(path);
    const runs = new Map(status.modules.map((m) => [m.path, m.digest]));
    const files = {};
    for (const path of [...saved].sort()) {
      const text = read(dir, path);
      if ((text === null ? undefined : digest(text)) !== runs.get(path)) files[path] = text;
    }
    if (!watcher.unchanged(saved)) continue;
    const change = JSON.stringify(files);
    if (change === (failed ?? '{}')) continue;
    try {
      const result = await client.apply({ id: 'save', base: status.digest, files, strict: options.strict });
      failed = result.outcome === 'applied' ? null : change;
      if (failed === null) saved.clear();
    } catch {
      // It started, but not whole: an error in its first version. Unless it
      // did not come up after all: then the app's process waits for a save.
      if ((await client.status()).digest) await client.restart();
    }
  }
}

// ---------------------------------------------------------------------------
// The printer.

const RESTART = {
  pinned: 'a pinned file changed',
  commitFailed: 'the change was applied only in part',
  unresponsive: 'the app does not answer',
};

const RESET = {
  shape: 'its first value is of another kind now',
  notPlainData: 'it holds more than plain data',
  tooLarge: 'it holds too much',
  version: 'its key has another version now, and no `migrate`',
  ambiguous: 'it is one of several',
};

/**
 * Write to a file descriptor itself: in a Node worker `process.stdout` goes
 * through the main thread, which runs the app's native loop.
 */
function write(fd, text) {
  let rest = Buffer.from(text);
  while (rest.length > 0) {
    try {
      rest = rest.subarray(writeSync(fd, rest));
    } catch (e) {
      if (e.code === 'EPIPE') return; // Nobody reads any more.
      if (e.code !== 'EAGAIN') throw e;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5);
    }
  }
}

const say = (line) => write(2, `${line}\n`);

function print(name, client, dir) {
  let started = false;
  client.on('status', ({ state, digest }) => {
    if (!digest) started = false;
    if (started || (state !== 'running' && state !== 'error')) return;
    started = true;
    say(`${name} dev: running; what you save shows at once`);
  });
  client.on('error', (error) => say(errorText(error, dir)));
  client.on('restart', ({ reason }) => say(`${name} dev: starting again (${RESTART[reason] ?? 'asked to'})`));
  client.on('result', (result) => {
    const { load, build, commit, applied = load + build + commit } = result.ms;
    if (result.outcome === 'applied') say(`${name} dev: version ${result.version} in ${Math.round(applied)} ms`);
    else if (result.reason === 'revertedAfterErrors') {
      say(`${name} dev: went back to the version before, as the new one reported errors`);
    } else if (result.reason === 'restoreFailed') {
      say(`${name} dev: the new version reported errors, and the one before did not come back whole`);
    } else if (result.outcome === 'failed') say(`${name} dev: not applied; the version before runs on`);
    for (const error of [...result.errors, ...result.runtimeErrors]) say(errorText(error, dir));
    for (const note of notes(result)) say(`  ${note}`);
  });
}

/** What a reload did not keep, or worked around. */
function notes({ lost, ignored, warnings }) {
  return [
    ...lost.signals.filter((s) => s.reason in RESET).map(({ at, reason, count, advice = RESET[reason] }) =>
      count ? `the ${count} signals of ${at} start anew: ${advice}` : `the signal of ${at} starts anew: ${advice}`),
    ...lost.remounted.map((what) => `${what} was made anew`),
    ...ignored.map((what) => `${what}: an open window does not follow this`),
    ...warnings,
  ];
}

/** `path:line:column: message`, and the lines around it. */
export function errorText({ at, message, context }, dir) {
  if (!at) return message;
  const lines = [`${at.path}:${at.line}:${at.column}: ${message}${context ? ` (in: ${context})` : ''}`];
  const source = (read(dir, at.path) ?? '').split(/\r?\n/);
  if (source.at(-1) === '') source.pop();
  for (let n = Math.max(at.line - 1, 1); n <= Math.min(at.line + 1, source.length); n++) {
    lines.push(`${n === at.line ? '>' : ' '} ${String(n).padStart(4)} | ${source[n - 1]}`);
  }
  return lines.join('\n');
}

// ---------------------------------------------------------------------------
// `--bench`.

/** Save the entry file `n` times, in a copy that the watcher looks at. */
async function bench(name, client, dir, entry, options) {
  let status;
  do {
    await sleep(10);
    status = await client.status();
    if (status.failed) throw new Error(errorText(status.errors[0], dir));
  } while (!status.digest);
  const copy = mkdtempSync(join(tmpdir(), 'alu-dev-bench-'));
  const spans = { 'save to apply': [], load: [], build: [], commit: [], 'apply to ops in the core': [], 'save to ops in the core': [] };
  try {
    for (const { path } of status.modules) {
      mkdirSync(dirname(join(copy, path)), { recursive: true });
      writeFileSync(join(copy, path), read(dir, path));
    }
    const text = read(dir, entry);
    let answered;
    client.on('result', (result) => answered(result));
    follow(client, copy, options);
    await sleep(3 * options.poll);
    for (let i = 0; i < options.bench; i++) {
      await sleep((options.poll * ((i * 37) % 100)) / 100); // not in step with the poll
      const answer = new Promise((resolve) => (answered = resolve));
      const saved = performance.now();
      writeFileSync(join(copy, entry), `${text}\n// ${i}\n`);
      const result = await answer;
      const total = performance.now() - saved;
      if (result.outcome !== 'applied') throw new Error(JSON.stringify(result));
      const { load, build, commit, applied = 0 } = result.ms;
      Object.values(spans).forEach((span, at) => span.push([total - applied, load, build, commit, applied, total][at]));
    }
  } finally {
    rmSync(copy, { recursive: true, force: true });
  }
  const row = (what, a, b, more = '') => write(1, `${what.padEnd(26)} ${a.padStart(8)} ${b.padStart(8)}${more}\n`);
  row('', 'p50', 'p95', `   (${options.bench} reloads, ms)`);
  for (const [what, span] of Object.entries(spans)) {
    span.sort((a, b) => a - b);
    const at = (p) => span[Math.max(Math.ceil(span.length * p), 1) - 1].toFixed(1);
    row(what, at(0.5), at(0.95));
  }
}

async function main({ name, handle, client: url, dir, entry, options, flags }) {
  const { devClient } = await import(url);
  const client = devClient(handle);
  client.on('restart', () => {
    Atomics.store(flags, 0, 1);
    client.stop().catch(() => {});
  });
  if (options.json) {
    for (const event of ['result', 'error', 'status', 'restart']) {
      client.on(event, (data) => write(1, `${JSON.stringify({ event, data })}\n`));
    }
  } else if (!options.bench) print(name, client, dir);
  // The app starts once it is known who listens.
  await client.hello();
  parentPort.postMessage('ready');
  if (!options.bench) return follow(client, dir, options);
  try {
    await bench(name, client, dir, entry, options);
  } catch (e) {
    say(`${name} dev: --bench: ${e.message}`);
    parentPort.postMessage('failed');
  }
  return client.stop();
}

if (!isMainThread && workerData?.devWatch) await main(workerData.devWatch);
