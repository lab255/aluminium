// A version that does not start leaves the one that runs alone.
import { onReload, run, signal, Text, ui } from 'aluminium';
import { label } from './lib.ts';

const log: string[] = ((globalThis as { log?: string[] }).log ??= []);
onReload(() => log.push('cleaned up'));
const count = signal(0);
const shown = signal('');

// top level

run({ title: 'Failures' }, () => {
  // root
  return ui.VStack(
    {},
    Text(() => `${label} ${count.get()}`),
    ui.Text({ text: shown }),
    ui.Button({ label: 'Add', onInvoke: () => count.set(count.get() + 1) }),
    ui.Button({ label: 'Log', onInvoke: () => shown.set(log.join(', ') || 'nothing') }),
  );
});
