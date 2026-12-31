// @able.online/aluminium-node/dev: replace an app's own code while it runs
// (docs/TYPESCRIPT.md, "Dev mode"). A module of its own: a package that
// leaves this file out has no dev mode.
//
//   import { run } from '@able.online/aluminium-node';
//   import { devMode } from '@able.online/aluminium-node/dev';
//   const dev = devMode();
//   process.exitCode = await run('app.ts', { dev });
//
// `run` keeps its thread, so what drives the session is on another one: a
// worker, given `dev.handle`, that calls `devClient(handle)`.

import { loadNative } from './native.js';

// The code the hosts share, from the `@able.online/aluminium` package: installed, or the
// sibling directory in the repository.
const shared = await import('@able.online/aluminium/host/dev-mode.js').catch(() => import('../aluminium-ts/host/dev-mode.js'));

const native = {
  create(options) {
    const addon = loadNative();
    if (!addon.devNew) throw new Error('this build of the native library has no dev mode (the Cargo feature `dev`)');
    return addon.devNew(options);
  },
  bind: (handle, app, link) => loadNative().devBind(handle, app, link),
  reply: (handle, json) => loadNative().devReply(handle, json),
  stopped: (handle) => loadNative().devStopped(handle),
  free: (handle) => loadNative().devFree(handle),
  client(handle, rights, receive) {
    const addon = loadNative();
    const client = addon.devClient(handle, rights, receive);
    return { send: (json) => addon.devClientSend(client, json), close: () => addon.devClientFree(client) };
  },
};

/** Turn dev mode on for one app: pass what it returns to `run` or `open`. */
export const devMode = (options) => shared.createDevMode(native, options);

/** A client of the session with this handle, on any thread. */
export const devClient = (handle, options) => shared.openClient(native, handle, options);

/** The change set that brings files to what they are on the disk. */
export const { changeSetFromFiles, DevRefusal } = shared;
