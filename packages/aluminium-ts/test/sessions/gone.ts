// The user selects a row while the app is busy taking that row away: it is
// for nothing, and the app and the core agree on what the app selected. For
// gone.json.
import { RowStore, run, signal, Text, ui } from 'aluminium';

const all = ['a', 'b', 'c'];
const store = new RowStore(all);
const nav = signal(all.map((key) => ({ key, title: `Nav ${key}` })));
const foot = signal<{ key: string; title: string }[]>([]);

const list = signal<string | null>('a');
const several = signal<string[]>(['a', 'c']);
const table = signal<string | null>('a');
const rows = signal<string[]>(['a', 'c']);
const at = signal<string | null>('a');
const selections = { list, several, table, rows, at };

const heard = signal<string[]>([]);
const onSelect = (what: string) => (keys: unknown) => heard.set([...heard.peek(), `${what} ${JSON.stringify(keys)}`]);

/** The app is busy, and what the user does meanwhile waits for it. */
const busy = (title: string, change: () => void) => ({
  id: `do.${title}`,
  title,
  onInvoke: () => {
    const until = Date.now() + 100;
    while (Date.now() < until);
    change();
  },
});
const have = (keys: string[], selected?: string) => {
  heard.set([]);
  store.setAll(keys);
  nav.set(keys.map((key) => ({ key, title: `Nav ${key}` })));
  if (selected === undefined) return;
  for (const one of [list, table, at]) one.set(selected);
  for (const many of [several, rows]) many.set([selected]);
};

const columns = [{ id: 'name', title: 'Name', cell: (key: string) => ({ text: key }) }];
const key = (it: string) => it;
const count = signal(0);
const chose = signal('');
const contextMenu = [{ title: 'Inspect', onInvoke: (keys: unknown) => chose.set(JSON.stringify(keys)) }];

run(
  {
    title: 'Gone',
    width: 500,
    height: 1400,
    commands: {
      groups: [
        {
          group: { title: 'Rows' },
          items: [
            busy('Reset', () => {
              foot.set([]);
              have(all, 'a');
              for (const many of [several, rows]) many.set(['a', 'c']);
            }),
            busy('Replace', () => have(['c', 'd'], 'd')),
            busy('Drop', () => have(['a', 'c'])),
            busy('Only c', () => have(['c'])),
            busy('Only a', () => have(['a'])),
            // The rows go in two batches, and only the first one selects.
            busy('Replace, then only d', () => {
              have(['c', 'd'], 'd');
              void Promise.resolve().then(() => have(['d']));
            }),
            busy('New', () => have(['x', 'y'], 'y')),
            // The selection goes in a batch before the one that takes rows.
            busy('Select c, then drop', () => {
              have(all, 'c');
              void Promise.resolve().then(() => have(['a', 'c']));
            }),
            busy('Count', () => count.set(count.peek() + 1)),
            busy('Clear', () => {
              for (const one of [list, table]) one.set(null);
            }),
            busy('Foot', () => {
              foot.set([{ key: 'b', title: 'Foot b' }]);
              have(['a', 'c']);
            }),
          ],
        },
      ],
    },
  },
  () =>
    ui.Page(
      {},
      ui.List({ label: 'List', height: 120, items: store, key, row: (it) => ({ title: `Item ${it}` }), buildRows: 'visible', contextMenu, selection: list, onSelect: onSelect('list') }),
      ui.List({ label: 'Several', items: store, key, row: (it) => ({ title: `One ${it}` }), buildRows: 'all', multiSelection: several, onSelect: onSelect('several') }),
      ui.Table({ label: 'Table', height: 120, items: store, key, columns, contextMenu, selection: table, onSelect: onSelect('table') }),
      ui.Table({ label: 'Rows', height: 120, items: store, key, columns, multiSelection: rows, onSelect: onSelect('rows') }),
      ui.Sidebar({ height: 150, items: nav, footer: foot, contextMenu, selected: at, onSelect: onSelect('at') }),
      Text(() => `count ${count.get()}`),
      Text(() => `chose ${chose.get()}`),
      Text(() => `heard ${heard.get().join(', ')}`),
      ...Object.entries(selections).map(([name, selection]) => Text(() => `${name}: ${JSON.stringify(selection.get())}`)),
    ),
);
