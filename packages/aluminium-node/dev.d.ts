// @able.online/aluminium-node/dev: replace an app's own code while it runs
// (docs/TYPESCRIPT.md, "Dev mode").

import type { DevClient, DevClientOptions, DevMode, DevOptions } from '@able.online/aluminium/host/dev-mode.js';

export * from '@able.online/aluminium/host/dev-mode.js';

/** Turn dev mode on for one app: pass what it returns to `run` or `open`. */
export function devMode(options?: DevOptions): DevMode;

/** A client of the session with this handle (`DevMode.handle`), on any thread of its process. */
export function devClient(handle: number, options?: DevClientOptions): DevClient;
