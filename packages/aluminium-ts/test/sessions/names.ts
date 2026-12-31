// One package, two names: `@able.online/aluminium` and `aluminium` are the
// same modules on every host, for names.json. A signal of one is followed by a
// view of the other, and `run` of the one shows both.
import * as long from '@able.online/aluminium';
import { signal } from '@able.online/aluminium';
import { untrack } from '@able.online/aluminium/reactive.js';
import * as short from 'aluminium';
import { Column, run, ui } from 'aluminium';
import { untrack as same } from 'aluminium/reactive.js';

const count = signal(0);
const names = [long.signal === short.signal && long.ui === short.ui && long.run === short.run, untrack === same];

run({ title: 'Names' }, () =>
  Column(
    ui.Text({ text: `the same: ${names.join(', ')}` }),
    ui.Text({ text: () => `count is ${count.get()}` }),
    long.ui.Button({ label: 'More', onInvoke: () => count.update((n) => n + 1) }),
  ));
