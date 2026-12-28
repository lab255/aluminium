// What a menu of rows does belongs to the account it was made for, and so does
// an editor in a row: each account has its own handlers here. The core refuses
// the commands of the next account, their menu cannot be built, or an editor of
// the last one has the focus. For owned.json.
import { batch, Dyn, RowStore, run, showToast, signal, Text, TextInput, ui, useWindow, type WindowHandle } from 'aluminium';

type Row = { id: string; name: string };
const last = signal('nothing');
let count = 0;
const did = (what: string) => last.set(`${++count}: ${what}`);
/** The keys are those of every account. */
const accounts = ['Red', 'Green'].map((name) => ({
  name,
  store: new RowStore<Row>(['41', '42'].map((id) => ({ id, name: `${name} ${id}` }))),
  nav: ['41', '42'].map((key) => ({ key, title: `${name} ${key} nav` })),
  /** What it may do; not there until it is loaded. */
  may: signal<{ remove: boolean } | undefined>({ remove: true }),
}));
const at = signal(0);
const account = () => accounts[at.get()];
/** The menu bar names a command of a part of the app that is not there. */
const extended = signal(false);
/** What is in the menu, made again for each account. */
const menuOf = (what: string) => () => {
  const { name, may } = account();
  return [
    { title: 'Delete', enabled: may.get()!.remove, onInvoke: (keys: string[]) => did(`${what} ${name}/${keys.join(' ')}`) },
    'archive',
  ];
};

let window: WindowHandle;
const go = (before: () => void) => () => {
  before();
  at.set(1 - at.peek());
};
const ways: Record<string, () => unknown> = {
  Go: go(() => {}),
  // Outside an event the toast sends what is queued, in the middle of the turn.
  'Go, a toast, and the core has no such command': async () => {
    await null;
    batch(() => {
      extended.set(true);
      at.set(1 - at.peek());
    });
    showToast({ window, message: 'At another account' });
  },
  'The command is there': () => extended.set(false),
  'Go, it is not loaded': go(() => accounts[1 - at.peek()].may.set(undefined)),
  Loaded: () => account().may.set({ remove: true }),
  'Unloaded, go': () => {
    account().may.set(undefined);
    at.set(1 - at.peek());
  },
  Edit: () => account().store.update(0, ({ id, name }) => ({ id, name: `${name} edited` })),
};

run(
  {
    title: 'Owned',
    width: 600,
    height: 1000,
    commands: () => {
      const { name } = account();
      return {
        groups: [
          { group: { title: 'Do' }, items: Object.entries(ways).map(([title, onInvoke]) => ({ id: title, title, onInvoke: () => void onInvoke() })) },
          {
            group: { title: 'Rows' },
            items: [{ id: 'archive', title: 'Archive', onInvoke: () => did(`archive ${name}`) }, ...(extended.get() ? ['extension'] : [])],
          },
        ],
      };
    },
  },
  () => {
    window = useWindow();
    const editor = (what: string) => (r: Row) => () => {
      const draft = signal(r.name);
      return TextInput().bind(draft).accessibilityLabel(`${r.id} ${what}`);
    };
    return ui.Page(
      {},
      ui.List({
        label: 'List',
        items: () => account().store,
        key: (r) => r.id,
        row: (r) => ({ title: `${r.name} listed`, accessory: editor('listed')(r) }),
        contextMenu: menuOf('listed'),
      }),
      ui.Table({
        label: 'Table',
        items: () => account().store,
        key: (r) => r.id,
        height: 150,
        columns: [{ id: 'name', title: 'Name', cell: (r) => ({ view: editor('tabled')(r) }) }],
        contextMenu: menuOf('tabled'),
      }),
      Dyn(() => ui.Sidebar({ height: 150, items: account().nav, contextMenu: menuOf('nav') })),
      Dyn(() => Text(last.get())),
    );
  },
);
