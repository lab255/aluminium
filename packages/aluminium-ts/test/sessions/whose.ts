// For whose.mjs: three accounts whose rows have the same keys, in every kind
// that shows rows. The query says which op of which widget does not arrive on
// the way to account B, and how: `?widget=List&op=rows&how=refused`.
// @ts-ignore: the types of Node are not here
import { workerData } from 'node:worker_threads';
import * as aluminium from 'aluminium';
import { batch, Dyn, RowStore, run, signal, ui } from 'aluminium';

const query = new (globalThis as any).URL(workerData.entry).searchParams;
const [widget, op, how] = ['widget', 'op', 'how'].map((name) => query.get(name));
const { nodes, host } = (aluminium as any).__internals;

const accounts = ['A', 'B', 'C'].map((name) => ({
  name,
  store: new RowStore(['41', '42'].map((id) => ({ id, name: `${name} ${id}` }))),
  /** B's is the other one, for the core to tell apart. */
  chosen: signal<string | null>(name === 'B' ? '42' : '41'),
  size: signal(0),
}));
const at = signal(0);
const here = () => accounts[at.get()];
const did = signal('');
const does = (what: string) => did.update((all) => `${all}${what} ${accounts[at.peek()].name};`);
const menu = () => [{ title: `Delete of ${here().name}`, onInvoke: (keys: string[]) => does(`delete ${keys.join(' ')} of`) }];

const idOf = (kind: string) => [...nodes.values()].find((m: any) => m.view.spec?.name === kind)?.id;
const named = { rows: ['items', 'rows'], items: ['items'], selected: ['selected'], subject: ['subject', 'maybeSubject'] } as Record<string, string[]>;
let failing = false;
/** Before the core has it: an op that it refuses, or that no host can read. */
(aluminium as any).__coverage.watchSent((json: string) => {
  if (!failing) return undefined;
  const id = idOf(widget!);
  const ops = JSON.parse(json);
  let changed = false;
  for (const { SetCompositeProp: p, SetContextMenu: m } of ops) {
    if (op === 'menu' ? m?.id === id && m.entries.length > 0 : p?.id === id && named[op!].includes(p.name) && !empty(p.value)) {
      if (how === 'unreadable') (m ?? p)[m ? 'entries' : 'value'] = { InvalidVariant: 1 };
      else if (m) m.entries = [{ Command: 'no such command' }];
      else p.value = { Number: -0.5 };
      changed = true;
    }
  }
  return changed ? JSON.stringify(ops) : undefined;
});
/** What takes something away always arrives. */
const empty = (value: any) => value === 'Null' || value.List?.length === 0;

let edits = 0;
const go = (to: number, fails = false) => {
  failing = fails;
  at.set(to);
};
const button = (label: string, onInvoke: () => void) => ui.Button({ label, onInvoke });
run({ title: 'Whose', width: 500, height: 900 }, () =>
  ui.Page(
    {},
    button('Fails at B', () => go(1, true)),
    button('Works', () => (failing = false)),
    button('Go to C', () => go(2)),
    button('Edit 42', () => here().store.update(1, ({ id }) => ({ id, name: `${here().name} 42 edited ${++edits}` }))),
    button('Edit 42, fails', () => {
      failing = true;
      here().store.update(1, ({ id }) => ({ id, name: `${here().name} 42 edited ${++edits}` }));
    }),
    // The fault that the test has to find: the core is told that the rows it has are B's.
    button('Vouch', () => {
      const id = idOf(widget!);
      host().send(JSON.stringify([{ SetCompositeProp: { id, name: 'subject', value: { Int: nodes.get(id).subject } } }]));
    }),
    ui.Text({ text: () => `did ${did.get()}` }),
    ui.Text({ text: () => `at ${here().name}` }),
    Dyn(() =>
      ui.List({ label: 'List', items: here().store, key: (r) => r.id, row: (r) => `${r.name} listed`, height: 150, selection: here().chosen, onSelect: (key) => does(`select ${key} of`), onActivate: (keys) => does(`open ${keys.join(' ')} of`), contextMenu: menu }),
    ),
    Dyn(() =>
      ui.Table({ label: 'Table', items: here().store, key: (r) => r.id, height: 150, columns: [{ id: 'name', title: 'Name', cell: (r) => `${r.name} tabled` }], selection: here().chosen, onSelect: (key) => does(`select ${key} of`), onActivate: (keys) => does(`open ${keys.join(' ')} of`), contextMenu: menu }),
    ),
    Dyn(() =>
      ui.Sidebar({ height: 150, items: here().store.toArray().map(({ id, name }) => ({ key: id, title: `${name} nav` })), selected: here().chosen, onSelect: (key) => does(`select ${key} of`), contextMenu: menu }),
    ),
    Dyn(() => ui.Select({ a11yLabel: 'Size', items: ['small', 'large'].map((s) => `${here().name} ${s}`), selected: here().size, onSelect: (i) => does(`size ${i} of`) })),
  ),
);
