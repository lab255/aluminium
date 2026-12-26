// How a version ends and the next one begins, when some of that throws.
import * as aluminium from 'aluminium';
import { keep, onReload, run, showDialog, signal, Text, ui, useWindow, useWindowSize } from 'aluminium';

const held = (aluminium as unknown as { __coverage: { held(): object } }).__coverage.held;
const log: string[] = ((globalThis as { log?: string[] }).log ??= []);
const version = 'one';
const shown = signal('');
keep('resource', () => 1, { dispose: () => { throw new Error(`${version} cannot let go`); } });
onReload(() => log.push(`${version} ends`));

// top level

run({ title: 'Ends', width: 300, height: 200 }, () => {
  const win = useWindow();
  const size = useWindowSize();
  log.push(`${version} root`);
  onReload(() => log.push(`${version} root ends`));
  // root
  const view = [
    ui.Text({ text: shown }),
    Text(() => `size ${size.get().width}`),
    ui.Button({ label: 'Title', onInvoke: () => win.setTitle(`${version} title`) }),
    ui.Button({ label: 'Log', onInvoke: () => { shown.set(log.join(', ') || 'nothing'); log.length = 0; } }),
    ui.Button({ label: 'Held', onInvoke: () => shown.set(JSON.stringify(held())) }),
  ];
  return ui.VStack({}, ...view);
});
