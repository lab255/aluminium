// @able.online/aluminium-bun/dev: replace an app's own code while it runs
// (docs/TYPESCRIPT.md, "Dev mode"). A module of its own: a package that
// leaves this file out has no dev mode.
//
//   import { run } from '@able.online/aluminium-bun';
//   import { devMode } from '@able.online/aluminium-bun/dev';
//   const dev = devMode();
//   process.exitCode = await run('app.ts', { dev });
//
// `run` keeps its thread, so what drives the session is on another one: a
// worker, given `dev.handle`, that calls `devClient(handle)`.

import { capi } from './ffi.js';

// The code the hosts share, from the `@able.online/aluminium` package: installed, or the
// sibling directory in the repository.
const shared = await import('@able.online/aluminium/host/dev-mode.js').catch(() => import('../aluminium-ts/host/dev-mode.js'));

/** How often a client looks for answers, in milliseconds. */
const LOOK_MS = 4;

const native = {
  create: (options) => capi.devNew(options),
  bind: (handle, app, link) => capi.devBind(handle, app.pointer, link),
  reply: (handle, json) => capi.devReply(handle, json),
  stopped: (handle) => capi.devStopped(handle),
  free: (handle) => capi.devFree(handle),
  // A callback of another thread's would need this one's event loop, which
  // bun:ffi does not give it: the client keeps what arrives, and is asked.
  client(handle, rights, receive) {
    const client = capi.devClientNew(handle, rights);
    const look = setInterval(() => {
      for (let message; (message = capi.devClientReceive(client)) !== null; ) {
        receive(message);
        if (closed) return;
      }
    }, LOOK_MS);
    look.unref();
    let closed = false;
    return {
      send: (json) => capi.devClientSend(client, json),
      close() {
        closed = true;
        clearInterval(look);
        capi.devClientFree(client);
      },
    };
  },
};

/** Turn dev mode on for one app: pass what it returns to `run` or `open`. */
export const devMode = (options) => shared.createDevMode(native, options);

/** A client of the session with this handle, on any thread. */
export const devClient = (handle, options) => shared.openClient(native, handle, options);

/** The change set that brings files to what they are on the disk. */
export const { changeSetFromFiles, DevRefusal } = shared;
