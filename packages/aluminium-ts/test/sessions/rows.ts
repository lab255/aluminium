// `ui.Table` and `ui.List` over a `RowStore`, a signal and views in cells,
// for rows.json.
import * as aluminium from 'aluminium';
import { effect, onCleanup, RowStore, run, signal, Text, ui } from 'aluminium';

interface Vm {
  id: number;
  name: string;
  cpu: number;
}

const log = signal('');
const say = (text: string) => log.set(text);
const held = signal('');
const calls = signal('');
let cells = 0;
let disposed = 0;

const store = new RowStore<Vm>([
  { id: 1, name: 'delta', cpu: 30 },
  { id: 2, name: 'alpha', cpu: 9 },
  { id: 3, name: 'charlie', cpu: 100 },
]);
const selected = signal<number[]>([]);
const words = signal(['one', 'two']);
const picked = signal<string | null>(null);
const table = ui.Table.handle<number>();
const suffix = signal('');

/** A view in a cell, which counts its lives. */
const live = (vm: Vm) => () => {
  onCleanup(() => disposed++);
  // Its row goes while the view is built: the core has released the cell.
  if (vm.name === 'late') store.remove(store.length - 1);
  return ui.Button({ label: `Stop ${vm.name}`, onInvoke: () => say(`stopped ${vm.name}`) });
};

run({ title: 'Rows', height: 740 }, () => {
  effect(() => say(`selected ${JSON.stringify(selected.get())}`));
  return ui.Page(
    {},
    ui.Text({ text: log }),
    ui.Text({ text: held }),
    ui.Text({ text: calls }),
    ui.Table({
      label: 'Machines',
      height: 200,
      items: store,
      key: (vm) => vm.id,
      columns: [
        { id: 'name', title: 'Name', cell: (vm) => (cells++, { text: vm.name + suffix.get(), icon: 'home' }), sortBy: (a, b) => a.name.localeCompare(b.name) },
        { id: 'cpu', title: 'CPU', cell: (vm) => vm.cpu, sortBy: (a, b) => a.cpu - b.cpu },
        { id: 'stop', cell: (vm) => ({ view: live(vm) }) },
      ],
      multiSelection: selected,
      onActivate: (keys) => say(`activated ${JSON.stringify(keys)}`),
      contextMenu: [{ title: 'Delete', role: 'destructive', onInvoke: (keys) => say(`delete ${JSON.stringify(keys)}`) }],
      disabled: (vm) => vm.name === 'off',
      handle: table,
    }),
    ui.List({
      label: 'Words',
      items: () => words.get(),
      key: (word) => word,
      row: (word) => ({ title: word, subtitle: `${word.length} letters`, accessory: () => ui.Button({ label: `Drop ${word}`, onInvoke: () => words.update((w) => w.filter((x) => x !== word)) }) }),
      selection: picked,
    }),
    Text(() => `picked ${picked.get()}`),
    ui.Button({ label: 'Push', onInvoke: () => store.push({ id: store.length + 1, name: 'bravo', cpu: 50 }) }),
    ui.Button({ label: 'Push late', onInvoke: () => store.push({ id: 99, name: 'late', cpu: 1 }) }),
    ui.Button({ label: 'Rename', onInvoke: () => store.update(0, (vm) => ({ ...vm, name: 'zulu' })) }),
    ui.Button({ label: 'Switch off', onInvoke: () => store.update(0, (vm) => void (vm.name = 'off')) }),
    ui.Button({ label: 'Remove', onInvoke: () => store.remove(0) }),
    ui.Button({ label: 'Move', onInvoke: () => store.moveRow(0, 1, 2) }),
    ui.Button({ label: 'Same again', onInvoke: () => store.setAll(store.toArray()) }),
    ui.Button({ label: 'Suffix', onInvoke: () => suffix.set('!') }),
    ui.Button({ label: 'Empty', onInvoke: () => store.setAll([]) }),
    ui.Button({ label: 'More words', onInvoke: () => words.set(['zero', ...words.peek(), 'three']) }),
    ui.Button({
      label: 'Next word',
      onInvoke: () => {
        // Without `batch`, and the row first: the order of the writes is the app's own business.
        const all = words.peek();
        const at = all.indexOf(picked.peek()!);
        words.set(all.filter((_, i) => i !== at));
        picked.set(all[at + 1] ?? null);
      },
    }),
    ui.Button({ label: 'Many', onInvoke: () => store.setAll(Array.from({ length: 1000 }, (_, i) => ({ id: i, name: `vm ${i}`, cpu: i }))) }),
    ui.Button({ label: 'To 900', onInvoke: () => table.scrollTo(900, 'start') }),
    ui.Button({
      label: 'Held',
      onInvoke: () => {
        const { nodes, callbacks, cells, scopes } = (aluminium as any).__coverage.held();
        held.set(`${nodes} nodes, ${callbacks} callbacks, ${cells} cells, ${scopes} scopes`);
      },
    }),
    ui.Button({
      label: 'Calls',
      onInvoke: () => {
        calls.set(`${cells} calls, ${disposed} disposed`);
        cells = 0;
      },
    }),
  );
});
