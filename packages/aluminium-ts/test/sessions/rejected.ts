// The core refuses a batch in the middle of a switch to another account, so
// it shows what it had, or a part of what is new. For rejected.json, and for
// unheard.json, where the app goes on before it hears of the refusal.
import * as aluminium from 'aluminium';
import { computed, Dyn, RowStore, run, signal, Text, ui } from 'aluminium';

const { beforeFlush, emit } = (aluminium as any).__internals;

type Row = { id: string; name: string };
/** The keys are those of every account; those after the first share a row's text. */
const rows = (name: string, ...more: string[]): Row[] => [
  { id: '41', name: name === 'A' ? 'A 41' : 'Shared 41' },
  { id: '42', name: `${name} 42` },
  ...more.map((id) => ({ id, name: `${name} ${id}` })),
];
const accounts = [rows('A'), rows('B', '43', '44'), rows('C'), rows('D')].map((all) => ({
  store: new RowStore(all),
  nav: all.map(({ id, name }) => ({ key: id, title: `${name} nav` })),
  size: signal(0),
}));
accounts[0].size.set(1);
const at = signal(0);
const last = signal('nothing');
let count = 0;
const did = (what: string) => last.set(`${++count}: ${what}`);
const menuOf = (what: string) => [{ title: 'Delete', onInvoke: (keys: string[]) => did(`${what} ${'ABCD'[at.peek()]}/${keys.join(' ')}`) }];

/** The foot of a sidebar: a memo, which says nothing where it is the same. */
const feet = ['A', 'Shared'].map((name) => [{ key: '7', title: `${name} foot` }]);
const foot = computed(() => feet[Math.min(at.get(), 1)]);

const refused = { RemoveNode: { id: 987654321 } };
/** To each account, with a batch the core takes, or refuses at its start or its end. */
const ways: Record<string, (go: () => void) => void> = {
  Go: (go) => go(),
  'Refused first': (go) => {
    emit(refused);
    go();
  },
  'Refused last': (go) => {
    go();
    beforeFlush('the test', () => emit(refused));
  },
};

run(
  {
    title: 'Rejected',
    width: 500,
    height: 900,
    commands: {
      groups: [
        ...Object.entries(ways).map(([title, way]) => ({
          group: { title },
          items: accounts.map((_, i) => ({ id: `${title}.${i}`, title: 'ABCD'[i], onInvoke: () => way(() => at.set(i)) })),
        })),
        {
          group: { title: 'Edit' },
          items: [
            {
              id: 'edit',
              title: 'Edit 42',
              onInvoke: () => accounts[at.peek()].store.update(1, ({ id }) => ({ id, name: `${'ABCD'[at.peek()]} 42 edited` })),
            },
          ],
        },
      ],
    },
  },
  () =>
    ui.Page(
      {},
      ui.List({ label: 'List', items: () => accounts[at.get()].store, key: (r) => r.id, row: (r) => `${r.name} listed`, contextMenu: menuOf('listed') }),
      ui.Table({
        label: 'Table',
        items: () => accounts[at.get()].store,
        key: (r) => r.id,
        height: 150,
        columns: [{ id: 'name', title: 'Name', cell: (r) => r.name }],
        contextMenu: menuOf('tabled'),
      }),
      Dyn(() => ui.Sidebar({ height: 150, items: accounts[at.get()].nav, contextMenu: menuOf('nav') })),
      ui.Sidebar({ height: 150, items: () => [{ key: '1', title: `${'ABCD'[at.get()]} top` }], footer: foot, contextMenu: menuOf('foot') }),
      Dyn(() => ui.Select({ a11yLabel: 'Size', items: ['Small', 'Large'], selected: accounts[at.get()].size, controlStyle: 'themed' })),
      Dyn(() => Text(last.get())),
      Dyn(() => Text(accounts.map(({ size }) => size.get()).join(' '))),
    ),
);
