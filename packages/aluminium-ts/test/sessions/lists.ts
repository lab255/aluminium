// Which rows `ui.List` and `ui.Table` build, and the warning about a long
// list, for lists.json.
import { batch, Dyn, run, signal, Text, ui } from 'aluminium';

const warnings: string[] = [];
const warned = signal('');
console.warn = (...parts: unknown[]) => {
  warnings.push(parts.join(' '));
  warned.set(`${warnings.length} warnings, the last: ${warnings[warnings.length - 1]!.split('\n')[0]}`);
};
declare const process: { env: Record<string, string | undefined> } | undefined;

const count = signal(500);
const shown = signal<'list' | 'table'>('list');
const buildRows = signal<'all' | 'visible' | undefined>(undefined);
const show = (what: 'list' | 'table', rows?: 'all' | 'visible') =>
  batch(() => {
    shown.set(what);
    buildRows.set(rows);
  });

run({ title: 'Lists', height: 600 }, () =>
  ui.VStack({ grow: true },
    ui.Text({ text: warned }),
    Dyn(() => {
      const rows = {
        label: 'Rows',
        height: 300,
        items: () => Array.from({ length: count.get() }, (_, i) => i),
        key: (i: number) => i,
        // Left out, not `undefined`: the default is what an app gets.
        ...(buildRows.get() && { buildRows: buildRows.get() }),
      };
      return shown.get() === 'list'
        ? ui.List({ ...rows, row: (i) => `row ${i}` })
        : ui.Table({ ...rows, columns: [{ id: 'name', title: 'Name', cell: (i) => `row ${i}` }] });
    }),
    ui.Button({ label: 'One more', onInvoke: () => count.update((n) => n + 1) }),
    ui.Button({ label: 'List', onInvoke: () => show('list') }),
    ui.Button({ label: 'List, all', onInvoke: () => show('list', 'all') }),
    ui.Button({ label: 'List, visible', onInvoke: () => show('list', 'visible') }),
    ui.Button({ label: 'Table', onInvoke: () => show('table') }),
    ui.Button({ label: 'Table, all', onInvoke: () => show('table', 'all') }),
    ui.Button({ label: 'Table, visible', onInvoke: () => show('table', 'visible') }),
    ui.Button({
      label: 'In production',
      onInvoke: () => {
        // QuickJS has no `process`, but a bundler may have written it in.
        ((globalThis as { process?: typeof process }).process ??= { env: {} }).env.NODE_ENV = 'production';
      },
    }),
    Text(() => `${count.get()} rows`),
  ));
