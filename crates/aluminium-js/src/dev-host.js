// The QuickJS host's side of dev mode, between dev.js and dev.rs, which
// evaluates this module when the app has a dev session, and only then.

import { install } from './dev.js';

const { root, entry, ask, reply, now, mapStack, failure, attach } = globalThis.__alu_dev;
delete globalThis.__alu_dev;

const asked = (message) => JSON.parse(ask(JSON.stringify(message)));

const dev = install({
  root,
  entry,
  load: (mark) => import(`${root}${entry}#g${mark}`),
  source: (version, path) => asked({ type: 'source', version, path }).text ?? null,
  importOf: (version, name) => asked({ type: 'importOf', version, name }).at ?? null,
  mapStack,
  // What the module loader found wrong, if it was that.
  failure: () => JSON.parse(failure()),
  reply,
  now,
  // Where React is (react.rs).
  engines: ['/alu:react/'],
  timers: [
    ['setTimeout', 'clearTimeout'],
    ['setInterval', 'clearInterval'],
  ],
});
dev.watch();

attach(
  () => dev.first(),
  (message) => dev.command(JSON.parse(message)),
  () => dev.idle(),
  (stack, ms) => JSON.stringify(dev.interrupted(stack, ms)),
  (context, error) => dev.reported(context, error),
);
