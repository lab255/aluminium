// The tests' third host: an app on QuickJS, as `alu` runs it, in a process of its
// own (crates/aluminium-js/examples/test_host.rs), and the tests in this one:
//
//   cargo build -p aluminium-js --example test_host
//   ALUMINIUM_QUICKJS_HOST=target/debug/examples/test_host node test/all.mjs
//
// It offers what `@able.online/aluminium-node` and its `dev` module do. For macOS and
// Linux: a session's `command` answers at once, which takes named pipes.
import { execFileSync, spawn } from 'node:child_process';
import { closeSync, constants, mkdtempSync, openSync, readSync, realpathSync, rmSync, writeFileSync, writeSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createDevMode } from '../../aluminium-ts/host/dev-mode.js';

const PROGRAM = resolve(process.env.ALUMINIUM_QUICKJS_HOST);
/** `alu`, which `cargo build -p alu` puts beside it. */
export const ALU = join(dirname(PROGRAM), '../alu');
/** With React's development build, as on Node and Bun; `NODE_ENV` says, and `alu run` has the other. */
const DEVELOPMENT = process.env.NODE_ENV !== 'production';

/** The program with its app: `ask` waits for the answer. */
class Process {
  constructor(entry, options) {
    const dir = mkdtempSync(join(tmpdir(), 'react-quickjs-'));
    const [to, from] = ['to', 'from'].map((name) => join(dir, name));
    execFileSync('mkfifo', [to, from]);
    // Opened for both, a pipe waits for nobody. Then each side has its end of
    // each and no other, so that it hears when the other side has gone.
    const both = [to, from].map((pipe) => openSync(pipe, constants.O_RDWR));
    const theirs = [openSync(to, constants.O_RDONLY), openSync(from, constants.O_WRONLY)];
    this._to = openSync(to, constants.O_WRONLY);
    this._from = openSync(from, constants.O_RDONLY);
    both.forEach((fd) => closeSync(fd));
    this.child = spawn(PROGRAM, [entry, ...(options === undefined ? [] : [options])], { stdio: ['ignore', 'pipe', 'pipe', ...theirs] });
    theirs.forEach((fd) => closeSync(fd));
    rmSync(dir, { recursive: true });
    this.exited = new Promise((done) => this.child.on('close', done).on('error', done));
    /** What the app printed. */
    this.printed = '';
    this.lines = [];
    this.listeners = [];
    for (const out of [this.child.stdout, this.child.stderr]) {
      let line = '';
      out.setEncoding('utf8').on('data', (text) => {
        this.printed += text;
        const lines = (line + text).split('\n');
        line = lines.pop();
        for (const whole of lines) {
          this.lines.push(whole);
          for (const f of this.listeners) f(whole);
        }
      });
    }
    this._rest = Buffer.alloc(0);
    this.errors = 0;
    this.said = () => {};
    this._read();
  }

  _read() {
    const chunk = Buffer.alloc(1 << 16);
    const parts = [this._rest];
    let end = this._rest.indexOf(10);
    while (end < 0) {
      const n = readSync(this._from, chunk);
      if (n === 0) throw new Error(`the app's process has gone: ${this.printed}`);
      const part = Buffer.from(chunk.subarray(0, n));
      const at = part.indexOf(10);
      if (at >= 0) end = parts.reduce((sum, p) => sum + p.length, 0) + at;
      parts.push(part);
    }
    const all = Buffer.concat(parts);
    this._rest = all.subarray(end + 1);
    return JSON.parse(all.toString('utf8', 0, end));
  }

  ask(what, more) {
    const line = Buffer.from(`${JSON.stringify({ do: what, ...more })}\n`);
    for (let at = 0; at < line.length; ) at += writeSync(this._to, line, at);
    const { ok, error, errors, said } = this._read();
    this.errors = errors;
    for (const [client, json] of said) this.said(client, json);
    if (error !== null) throw new Error(error);
    return ok;
  }

  async end() {
    closeSync(this._to);
    await this.exited;
    closeSync(this._from);
  }
}

/** Dev sessions, by handle: what `createDevMode` asks of a host. */
const sessions = new Map();
let handles = 0;
const native = {
  create(options) {
    sessions.set(++handles, { options, clients: new Map(), process: null, early: [], next: 0 });
    return handles;
  },
  client(handle, bits, receive) {
    const session = sessions.get(handle);
    const id = ++session.next;
    session.clients.set(id, receive);
    const tell = (what, more) => {
      const request = [what, { client: id, ...more }];
      if (session.process) session.process.ask(...request);
      else session.early.push(request);
    };
    tell('client', { rights: ['read', 'replace', 'input'].filter((_, i) => bits & (1 << i)) });
    return {
      send: (message) => tell('send', { message }),
      close() {
        session.clients.delete(id);
        if (session.process) tell('leave');
      },
    };
  },
  stopped() {},
  free: (handle) => sessions.delete(handle),
};
export const devMode = (options) => createDevMode(native, options);

/**
 * Open the app in `entry` (a path or a URL), as `open` of the other hosts does. `query`:
 * what `apps/tools.mjs` gives the app as `params`.
 */
export async function open(entry, { dev, query } = {}) {
  const file = entry instanceof URL ? fileURLToPath(entry) : resolve(entry);
  let start = file;
  let dir = null;
  if (query) {
    dir = realpathSync(mkdtempSync(join(tmpdir(), 'react-quickjs-')));
    start = join(dir, 'start.js');
    writeFileSync(join(dir, 'query.js'), `globalThis.testQuery = ${JSON.stringify([...query])};\n(${ownTimers})();\n`);
    // By a relative path: dev mode takes no other for a file of the app.
    writeFileSync(start, `import './query.js';\nimport ${JSON.stringify(relative(dirname(start), file))};\n`);
  }
  const devSession = dev && sessions.get(dev.handle);
  const options = devSession?.options ?? (DEVELOPMENT ? 'development' : undefined);
  const app = new Process(start, options);
  let pump = null;
  let closing = null;
  const end = async () => {
    clearInterval(pump);
    if (devSession) devSession.process = null;
    await app.end();
    if (dir) rmSync(dir, { recursive: true, force: true });
  };
  const running = () => {
    if (closing) throw new Error('aluminium: this session is closed');
  };
  try {
    if (devSession) {
      devSession.process = app;
      // Never in the middle of what asked: a listener may ask again.
      app.said = (client, json) => setImmediate(() => devSession.clients.get(client)?.(json));
      for (const request of devSession.early.splice(0)) app.ask(...request);
    }
    app.ask('load');
  } catch (e) {
    await end();
    throw e;
  }
  const session = {
    get errors() {
      return app.errors;
    },
    get printed() {
      return app.printed;
    },
    /** Hear every line that the app prints, and has printed. */
    onLine(f) {
      app.lines.forEach(f);
      app.listeners.push(f);
    },
    ask: (what, more) => (running(), app.ask(what, more)),
    /** The time since the last one passes for the app's own timers. */
    tick() {
      if (query) while (session.ask('eval', { source: `testTick(${performance.now()})` }) === 'true');
      else session.ask('settle');
    },
    command: (command) => session.ask('command', { command }),
    /** It answers in the thread that asks: there is nothing to wait for. */
    async settle() {
      session.tick();
      session.ask('drain');
      // What it prints and what a dev session says come through this loop.
      await new Promise((done) => setImmediate(done));
    },
    async act(command) {
      const result = session.command(command);
      await session.settle();
      return command?.cmd === 'quit' ? session.command({ cmd: 'quit?' }) : result;
    },
    close: () =>
      (closing ??= (async () => {
        clearInterval(pump);
        let ended;
        try {
          app.ask('stop');
          if (query) ended = JSON.parse(app.ask('eval', { source: 'testEnd()' }));
        } finally {
          await end();
        }
        return ended;
      })()),
  };
  // Its timers run while the test waits for something else.
  pump = setInterval(() => session.tick(), 2);
  await session.settle();
  return session;
}

/**
 * `setTimeout` and `setInterval` for a test app, which go on when `testTick` is called.
 * Those of `alu` are timers of the core: with them no time could pass for the app and
 * none for the core, where the tests say when a frame is drawn. (The examples and
 * the apps of refresh.test.mjs have those of `alu`.) Written into the app.
 */
function ownTimers() {
  const timers = new Map();
  let ids = 1 << 20;
  let now = 0;
  const start = (every) => (f, ms = 0, ...args) => {
    const wait = Math.max(1, Number(ms) || 0);
    timers.set(++ids, { f, args, at: now + wait, every: every ? wait : 0 });
    return ids;
  };
  globalThis.setTimeout = start(false);
  globalThis.setInterval = start(true);
  globalThis.clearTimeout = globalThis.clearInterval = (id) => void timers.delete(id);
  /** Run the first timer that is due at `to`: whether there was one. */
  globalThis.testTick = (to) => {
    now = Math.max(now, to);
    const [due] = [...timers].filter(([, t]) => t.at <= now).sort(([, a], [, b]) => a.at - b.at);
    if (due === undefined) return false;
    const [id, timer] = due;
    if (timer.every > 0) timer.at = now + timer.every;
    else timers.delete(id);
    timer.f(...timer.args);
    return true;
  };
}

/** `value` as JavaScript: JSON has no `undefined`. */
function literal(value) {
  if (Array.isArray(value)) return `[${value.map(literal).join()}]`;
  if (value === null || typeof value !== 'object') return typeof value === 'string' ? JSON.stringify(value) : String(value);
  return `{${Object.entries(value).map(([k, v]) => `[${JSON.stringify(k)}]:${literal(v)}`).join()}}`;
}

let calls = 0;
/** Call `name` of what the app offers (`apps/tools.mjs`), and settle. */
export async function call(session, name, args) {
  const id = ++calls;
  const collect = () => session.ask('eval', { source: `globalThis.testBytes = ${session.ask('collect')}` });
  collect();
  session.ask('eval', { source: `void testCall(...${literal([id, name, args])})` });
  for (let i = 0; ; i++) {
    session.tick();
    session.ask('drain');
    const [answer] = JSON.parse(session.ask('eval', { source: 'testAnswers()' })).filter((a) => a.id === id);
    if (answer?.error) throw new Error(answer.error);
    if (answer) {
      await session.settle();
      return answer.value;
    }
    // It may wait for something to be collected.
    if (i > 5) collect();
    await new Promise((done) => setTimeout(done, 1));
  }
}
