// For whose.mjs: three accounts whose rows have the same keys, in every kind
// that shows some. The query says which part of the record of which widget does
// not arrive, and how: `?widget=List&part=rows&how=refused`. `often` is `once`,
// or `always` for the repair as well.
// @ts-ignore: the types of Node are not here
import { workerData } from 'node:worker_threads';
import * as aluminium from 'aluminium';
import { batch, Dyn, RowStore, run, signal, ui } from 'aluminium';

const query = new (globalThis as any).URL(workerData.entry).searchParams;
const [widget, part, how, often] = ['widget', 'part', 'how', 'often'].map((name) => query.get(name)!);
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
const named: Record<string, string[]> = { rows: ['items', 'rows'], selected: ['selected'], other: ['columns', 'footer', 'accessoryKeys'] };
let failing = false;
/** The rows of each widget, as they were sent at first. */
const lists: { id: number; items: unknown }[] = [];
(aluminium as any).__coverage.watchSent((json: string) => {
  for (const { SetRecord: whole, SetCompositeProp: one } of JSON.parse(json)) {
    const items = one?.name === 'items' ? one.value : whole?.props.find(([name]: [string]) => name === 'items')?.[1];
    if (items && !lists.some((l) => l.id === (one ?? whole).id)) lists.push({ id: (one ?? whole).id, items });
  }
  return watch(json);
});
/** A value that the core refuses, or that no host can read. */
const spoilt = () => (how === 'refused' ? { Number: -0.5 } : { InvalidVariant: 1 });
function spoil({ SetRecord: whole, SetCompositeProp: one }: any): boolean {
  if (one) {
    if (!named[part]?.includes(one.name)) return false;
    one.value = spoilt();
    return true;
  }
  if (part === 'menu') whole.menu = how === 'refused' ? [{ Command: 'no such command' }] : [{ InvalidVariant: 1 }];
  // Another record's number without all that it stands for.
  else if (part === 'subject') how === 'refused' ? (whole.props = []) : (whole.subject = 'B');
  else {
    const prop = whole.props.find(([name]: [string]) => named[part].includes(name));
    if (!prop) return false;
    prop[1] = spoilt();
  }
  return true;
}
/** Before the core has it. */
function watch(json: string): string | undefined {
  if (!failing) return undefined;
  const id = idOf(widget);
  const ops = JSON.parse(json);
  const spoiled = ops.filter((op: any) => (op.SetRecord ?? op.SetCompositeProp)?.id === id && spoil(op));
  if (spoiled.length === 0) return undefined;
  if (often === 'once') failing = false;
  return JSON.stringify(ops);
}

const edits = signal(0);
const go = (to: number, fails = false) => {
  failing = fails;
  at.set(to);
};
const edit = (fails = false) => {
  failing = fails;
  edits.set(edits.peek() + 1);
  here().store.update(1, ({ id }) => ({ id, name: `${here().name} 42 edited ${edits.peek()}` }));
};
/** The rows as plain data, in a view that is built again for each edit. */
const plain = () => (edits.get(), here().store.toArray());
const button = (label: string, onInvoke: () => void) => ui.Button({ label, onInvoke });
run({ title: 'Whose', width: 500, height: 900 }, () =>
  ui.Page(
    {},
    button('Fails at B', () => go(1, true)),
    button('Works', () => (failing = false)),
    button('Go to B', () => go(1)),
    button('Go to C', () => go(2)),
    button('Edit 42', () => edit()),
    button('Edit 42, fails', () => edit(true)),
    // The fault that the test has to find: B's number and handlers, with the
    // rows that the core has.
    button('Vouch', () => {
      go(1);
      const id = idOf(widget);
      (aluminium as any).__coverage.watchSent((json: string) => {
        const ops = JSON.parse(json);
        for (const { SetRecord: whole } of ops) {
          if (whole?.id === id) whole.props.find(([name]: [string]) => name === 'items')[1] = lists.find((l) => l.id === id)!.items;
        }
        return JSON.stringify(ops);
      });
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
      ui.Sidebar({ height: 150, items: plain().map(({ id, name }) => ({ key: id, title: `${name} nav` })), selected: here().chosen, onSelect: (key) => does(`select ${key} of`), contextMenu: menu }),
    ),
    Dyn(() => ui.Select({ a11yLabel: 'Size', items: ['small', 'large'].map((s) => `${here().name} ${s} ${edits.get()}`), selected: here().size, onSelect: (i) => does(`size ${i} of`) })),
  ),
);
