// Compiled with `--module nodenext` (tsconfig.nodenext.json): the
// declarations resolve under Node's ESM rules, as a published package's do.
import { Column, Surface, Text, signal, run, type Cleanup, type Scope } from '../index.js';
import type { Op } from '../wire.js';

const count = signal(0);
const cleanup: Cleanup = () => {};
declare const scope: Scope;
declare const op: Op;
void cleanup;
void scope;
void op;
run({ title: 'nodenext' }, () =>
  Column(Surface(Text(() => `${count.get()}`)).onClick(() => count.set(count.get() + 1))),
);
