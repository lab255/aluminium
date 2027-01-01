// Both names of the package, in the modules of a version.
import * as short from 'aluminium';
import { run, ui } from 'aluminium';
import { count, long } from './lib.ts';

run({ title: 'Names' }, () =>
  ui.VStack(
    {},
    ui.Text({ text: `the same: ${long.signal === short.signal && long.ui === short.ui}` }),
    ui.Text({ text: () => `count is ${count.get()}` }),
    ui.Button({ label: 'More', onInvoke: () => count.update((n) => n + 1) }),
  ));
