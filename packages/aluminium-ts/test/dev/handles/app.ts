// What the app's code asks of its windows through every handle it can have:
// as it starts, while it runs, and after it was replaced.
import * as aluminium from 'aluminium';
import { createHandle, invokeCommand, keep, registerFont, run, showAlert, showDialog, showToast, signal, Text, ui, useWindow } from 'aluminium';
import { openFileDialog, saveFileDialog } from 'aluminium';
import type { WindowHandle } from 'aluminium';

const held = (aluminium as unknown as { __coverage: { held(): object } }).__coverage.held;
interface Shared {
  log: string[];
  /** What old code waits for. */
  later: (() => void)[];
}
const shared: Shared = ((globalThis as { shared?: Shared }).shared ??= { log: [], later: [] });
const { log } = shared;
console.warn = (text: string) => log.push(text.replace(/:\d+\)/, ')'));
const version = 'one';
const shown = signal('');
const input = createHandle();
// The same in every version, so old code has the handles of what is shown.
const grid = keep('grid', () => ui.CellGrid.handle());
const table = keep('table', () => ui.Table.handle());

const quietly = (f: () => void) => {
  try {
    f();
  } catch (e) {
    log.push(String(e));
  }
};

/** Everything that something in a window shows. */
function touch(win: WindowHandle) {
  win.setTitle(`${version} was here`);
  win.setAppearance('dark');
  win.focus();
  input.focus();
  grid.focus();
  grid.update((frame) => frame.put(0, 0, `${version} up`));
  grid.requestFrame((frame) => frame.put(1, 0, `${version} fr`));
  table.scrollTo('49', 'end');
  quietly(() => invokeCommand('say'));
  // The core has no such file and says so: nobody hears that of old code.
  if ((version as string) === 'four') registerFont('Nope', '/no/such/font.ttf');
  showToast({ message: `${version} toast`, window: win });
  void showAlert({ title: `${version} alert`, window: win }).then((a) => log.push(`${version} alert ${a}`));
  void openFileDialog({ window: win }).then((a) => log.push(`${version} opens ${a.length}`));
  void saveFileDialog({ window: win }).then((a) => log.push(`${version} saves ${a}`));
  const dialog = showDialog({ title: `${version} dialog`, window: win, content: () => Text(`in the dialog of ${version}`) });
  void dialog.closed.then((a) => log.push(`${version} dialog ${a}`));
}

const goOn = async (win: WindowHandle) => {
  await new Promise<void>((resolve) => shared.later.push(resolve));
  touch(win);
  log.push(`${version} went on`);
};
// A call with no code of the app's in its stack.
const bound = (win: WindowHandle) => {
  const title = win.setTitle.bind(win, `${version} bound`);
  void new Promise<void>((resolve) => shared.later.push(resolve)).then(title as () => void);
};

run({
  title: 'Handles',
  key: 'main',
  commands: { groups: [{ group: { title: 'Things' }, items: [{ id: 'say', title: 'Say', onInvoke: () => log.push(`${version} says`) }] }] },
}, () => {
  const win = useWindow();
  // root
  return ui.VStack(
    {},
    ui.Text({ text: shown }),
    ui.TextInput({ placeholder: 'Input', handle: input }),
    ui.TextInput({ placeholder: 'Other' }),
    ui.CellGrid({ handle: grid, columns: 10, rows: 2, label: 'Grid' }),
    ui.Table({ handle: table, label: 'Rows', items: Array.from({ length: 50 }, (_, i) => ({ id: String(i) })), key: (r) => r.id, columns: [{ id: 'id', title: 'Id', cell: (r) => r.id }], height: 60 }),
    ui.Button({ label: 'Touch', onInvoke: () => touch(win) }),
    ui.Button({ label: 'Wait', onInvoke: () => { void goOn(win); bound(win); } }),
    ui.Button({ label: 'Go on', onInvoke: () => shared.later.splice(0).forEach((f) => f()) }),
    ui.Button({ label: 'Log', onInvoke: () => { shown.set(log.join('; ') || 'nothing'); log.length = 0; } }),
    ui.Button({ label: 'Held', onInvoke: () => shown.set(JSON.stringify(held())) }),
  );
});

run({ title: 'Second', key: 'second' }, () => {
  // second root
  return Text('second');
});
