// The host's side of dev mode, shared by Node and Bun: what `devMode()` and
// `devClient()` of `@able.online/aluminium-node/dev` and `@able.online/aluminium-bun/dev` return. The
// session itself is native (crates/aluminium-capi/src/dev), so it answers on
// any thread, whatever the app's code does.
//
//   interface DevNative {
//     create(optionsJson): number;   // the session's handle: a number that is
//                                    // never used again, and no address
//     bind(handle, app, linkJson): string;
//     reply(handle, json): void;     // as the script (dev.js) does
//     stopped(handle): void;
//     free(handle): void;
//     // Answers and events, as JSON, go to `receive` on this thread.
//     client(handle, rights, receive): { send(json): void, close(): void };
//   }

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const RIGHTS = { read: 1, replace: 2, input: 4 };

function bits(names) {
  return names.reduce((all, name) => {
    if (!(name in RIGHTS)) throw new TypeError(`aluminium: no right is called '${name}': there are 'read', 'replace' and 'input'`);
    return all | RIGHTS[name];
  }, 0);
}

/** A request the session refused: `code` says why. */
export class DevRefusal extends Error {
  constructor({ code, message }) {
    super(message);
    this.name = 'DevRefusal';
    this.code = code;
  }
}

class DevClient {
  constructor(native, handle, rights) {
    this._waiting = new Map();
    this._listeners = new Map();
    this._next = 1;
    this._awake = null;
    this._closed = false;
    this._native = native.client(handle, bits(rights), (json) => this._receive(JSON.parse(json)));
  }

  /** Carry out one request; the answer, or a `DevRefusal`. */
  request(method, params = {}) {
    if (this._closed) return Promise.reject(new DevRefusal({ code: 'notRunning', message: 'the client is closed' }));
    return new Promise((resolve, reject) => {
      const id = this._next++;
      this._waiting.set(id, { resolve, reject });
      // The native side does not keep the process alive; who waits does.
      this._awake ??= setInterval(() => {}, 2 ** 30);
      this._native.send(JSON.stringify({ id, method, params }));
    });
  }

  _receive(message) {
    if ('event' in message) {
      for (const listener of [...(this._listeners.get(message.event) ?? [])]) listener(message.data);
      return;
    }
    const waiting = this._waiting.get(message.id);
    if (!waiting) return;
    this._waiting.delete(message.id);
    this._rest();
    if (message.error) waiting.reject(new DevRefusal(message.error));
    else waiting.resolve(message.result);
  }

  _rest() {
    if (this._waiting.size > 0) return;
    clearInterval(this._awake);
    this._awake = null;
  }

  hello() {
    return this.request('hello');
  }
  status() {
    return this.request('status');
  }
  errors() {
    return this.request('errors');
  }
  apply(change) {
    return this.request('apply', change);
  }
  revert(to, { id } = {}) {
    return this.request('revert', { to, id });
  }
  restart() {
    return this.request('restart');
  }
  stop() {
    return this.request('stop');
  }

  /** Call `listener` for each `event`; returns what stops that. */
  on(event, listener) {
    const all = this._listeners.get(event) ?? new Set();
    this._listeners.set(event, all.add(listener));
    return () => all.delete(listener);
  }

  /** Let go of the session. What it still has to answer is refused. */
  close() {
    if (this._closed) return;
    this._closed = true;
    this._native.close();
    for (const { reject } of this._waiting.values()) reject(new DevRefusal({ code: 'notRunning', message: 'the client was closed' }));
    this._waiting.clear();
    this._listeners.clear();
    this._rest();
  }
}

/** The client of the session `handle`, on any thread of its process. */
export function openClient(native, handle, { rights = ['read', 'replace', 'input'] } = {}) {
  return new DevClient(native, handle, rights);
}

/** Turn dev mode on for one app: pass what it returns to `run` or `open`. */
export function createDevMode(native, options = {}) {
  const handle = native.create(JSON.stringify(options));
  return {
    handle,
    client: (clientOptions) => openClient(native, handle, clientOptions),
    /**
     * For the runner, which sets it once for each start: the first version did
     * not start, and another one of its files may. So it is for the session to
     * say why, and for whoever drives the app to wait for a save.
     */
    waiting: false,
    bind: (app, link) => JSON.parse(native.bind(handle, app, JSON.stringify(link))),
    failed: (error) => native.reply(handle, JSON.stringify({ type: 'failed', error })),
    stopped: () => native.stopped(handle),
    /**
     * Whether there is a first version, and it did not start: the session has
     * told why, and another version of its files may. There is none if the app's
     * file is not there, or is not one that dev mode takes.
     */
    async failedToStart() {
      const client = openClient(native, handle, { rights: ['read'] });
      try {
        const { digest, failed } = await client.status();
        return digest === null && !!failed;
      } finally {
        client.close();
      }
    },
    /** Free the session, when its app is over. */
    close: () => native.free(handle),
  };
}

/**
 * The change set that brings `paths` (relative to `root`, with `/`) to what
 * they are on the disk now. A file that is not there is removed.
 */
export function changeSetFromFiles(root, paths, { id = 'files', base, strict = false }) {
  const files = {};
  for (const path of paths) {
    try {
      files[path] = readFileSync(join(root, path), 'utf8');
    } catch (e) {
      if (e.code !== 'ENOENT' && e.code !== 'ENOTDIR') throw e;
      files[path] = null;
    }
  }
  return { id, base, files, strict };
}
