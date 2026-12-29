// Everything an app can ask of its windows, asked by a call that has no code
// of the app's in its stack: `promise.then(showToast.bind(…))`. The names are
// those of the table in docs/design/DEV_MODE.md, §3.7; dev-suite.mjs compares.
import {
  announce, createHandle, invokeCommand, keep, onReload, openFileDialog, registerFont, run, saveFileDialog, showAlert, showDialog, showToast, signal, Text, ui, useWindow,
} from 'aluminium';
import type { WindowHandle } from 'aluminium';

const version = 'one';
interface Shared {
  log: string[];
  later: (() => void)[];
  /** The first one's, or what the version before left. */
  win?: WindowHandle;
}
const shared: Shared = ((globalThis as { shared?: Shared }).shared ??= { log: [], later: [] });
const { log } = shared;
console.warn = (text: string) => log.push(text.replace(/:\d+\)/, ')'));
const shown = signal('');
const input = createHandle();
const grid = ui.CellGrid.handle();
const table = ui.Table.handle();
const keptTable = keep('table', () => ui.Table.handle());

type Calls = Record<string, () => unknown>;
const text = (s: string) => ({ put: (f: { put(r: number, c: number, t: string): unknown }) => void f.put(0, 0, `${version} ${s}`) });

/** With a handle that this version has. */
const withHandle = (window: WindowHandle): Calls => {
  const open = showDialog({ title: `${version} open`, window, content: () => Text('open') });
  return {
    'WindowHandle.setTitle()': window.setTitle.bind(window, `${version} bound`),
    'WindowHandle.setAppearance()': window.setAppearance.bind(window, 'dark'),
    'WindowHandle.focus()': window.focus.bind(window),
    'Handle.focus()': input.focus.bind(input),
    'Handle.write()': table.scrollTo.bind(table, '49', 'end'),
    'CellGridHandle.update()': grid.update.bind(grid, text('up').put),
    'CellGridHandle.requestFrame()': grid.requestFrame.bind(grid, text('fr').put),
    'DialogHandle.close()': open.close.bind(open),
    'showAlert()': showAlert.bind(null, { title: `${version} alert`, window }),
    'openFileDialog()': openFileDialog.bind(null, { window }),
    'saveFileDialog()': saveFileDialog.bind(null, { window }),
    'showDialog()': showDialog.bind(null, { title: `${version} dialog`, window, content: () => Text(`in the dialog of ${version}`) }),
    'showToast()': showToast.bind(null, { message: `${version} toast`, window }),
    'announce()': announce.bind(null, `${version} news`, { window }),
  };
};

/** Bound by nobody that anything knows of: `f.bind` remembers who calls it. */
const plain = <A extends unknown[]>(f: (...args: A) => unknown, ...args: A) => Function.prototype.bind.call(f, null, ...args) as () => unknown;

/** With none, and nothing else that says whose it is. */
const withNone: Calls = {
  'invokeCommand()': plain(invokeCommand, 'say'),
  'registerFont()': plain(registerFont, 'Nope', '/no/such/font.ttf'),
  'showToast()': plain(showToast, 'whose?'),
  'keep()': plain(keep, 'whose', () => log.push('made')),
  'onReload()': plain(onReload, () => log.push('ended')),
};

/** The engine calls each itself: nobody asked for it that anything could tell. */
const byEngine = (calls: Calls) => {
  for (const call of Object.values(calls)) void Promise.resolve({ then: call as () => void });
};
const wait = (calls: Calls) => {
  for (const call of Object.values(calls)) {
    void new Promise<void>((resolve) => shared.later.push(resolve)).then(call as () => void);
  }
};

// module

run({
  title: 'Owners',
  commands: { groups: [{ group: { title: 'Things' }, items: [{ id: 'say', title: 'Say', onInvoke: () => log.push(`${version} says`) }] }] },
}, () => {
  const win = useWindow();
  shared.win ??= win;
  return ui.VStack(
    {},
    ui.Text({ text: shown }),
    ui.TextInput({ placeholder: 'Input', handle: input }),
    ui.TextInput({ placeholder: 'Other' }),
    ui.CellGrid({ handle: grid, columns: 10, rows: 2, label: 'Grid' }),
    ...[table, keptTable].map((handle, n) =>
      ui.Table({ handle, label: `Rows ${n}`, items: Array.from({ length: 50 }, (_, i) => ({ id: String(i) })), key: (r) => r.id, columns: [{ id: 'id', title: 'Id', cell: (r) => r.id }], height: 60 })),
    ui.Button({ label: 'Wait', onInvoke: () => wait(withHandle(win)) }),
    ui.Button({ label: 'Wait with none', onInvoke: () => wait(withNone) }),
    ui.Button({ label: 'Wait with a kept one', onInvoke: () => wait({ kept: plain(keptTable.scrollTo, '49', 'end') }) }),
    ui.Button({ label: 'Wait with a bound one', onInvoke: () => wait({ kept: keptTable.scrollTo.bind(keptTable, '49', 'end') }) }),
    ui.Button({ label: 'By the first', onInvoke: () => { shared.win?.setTitle(`by ${version}`); } }),
    ui.Button({ label: 'By nobody', onInvoke: () => byEngine(withNone) }),
    // Bun leaves a function that ends in a call out of the stack.
    ui.Button({ label: 'Say later', onInvoke: () => { void Promise.resolve().then(() => invokeCommand('say')); } }),
    // The package calls it, for the code that runs.
    ui.Button({ label: 'Say', onInvoke: invokeCommand.bind(null, 'say') }),
    ui.Button({ label: 'Go on', onInvoke: () => shared.later.splice(0).forEach((f) => f()) }),
    ui.Button({ label: 'Log', onInvoke: () => { shown.set(log.join('; ') || 'nothing'); log.length = 0; } }),
  );
});
