// What is one record's and could pass for another's: a view made by the same
// function, a method of another object, rows that cannot be read, a key of
// another type, a submenu. And what the user types in a row, which stays while
// the row does. For mixups.json.
import { batch, Dyn, RowStore, run, showToast, signal, Text, TextInput, ui, useWindow, type WindowHandle } from 'aluminium';

const last = signal('nothing');
let count = 0;
const did = (what: string) => last.set(`${++count}: ${what}`);

/** A menu item whose handler is a method: the same function for each account. */
class Erase {
  title = 'Erase';
  #name: string;
  constructor(name: string) {
    this.#name = name;
  }
  onInvoke(keys: string[]) {
    did(`erase ${this.#name}/${keys.join(' ')}`);
  }
}

const accounts = ['Red', 'Blue'].map((name) => ({
  name,
  store: new RowStore(['42']),
  description: signal(`${name} words`),
  erase: new Erase(name),
}));
const at = signal(0);
const account = () => accounts[at.get()];
const extended = signal(false);
const lost = signal('nothing');
const switchTo = () => at.set(1 - at.peek());

/** One for every account: it reads the one that is shown as it is built. */
const editor = () => TextInput().bind(accounts[at.peek()].description).accessibilityLabel('Description');
const remove = (keys: string[]) => did(`delete ${accounts[at.peek()].name}/${keys.join(' ')}`);

const drafts = new RowStore([1, 2].map((id) => ({ id, name: `plain ${id}` })));
const docs = new RowStore<{ id: number | string; name: string }>([{ id: 42, name: 'Local' }]);

let window: WindowHandle;
const ways: Record<string, () => unknown> = {
  Go: switchTo,
  // Outside an event the toast sends what is queued, in the middle of the turn.
  'Go, a toast, and the core has no such command': async () => {
    await null;
    batch(() => {
      extended.set(true);
      switchTo();
    });
    showToast({ window, message: 'At another account' });
  },
  'The core has no such command': () => extended.set(true),
  'The command is there': () => extended.set(false),
  'Edit the other row': () => drafts.update(1, ({ id, name }) => ({ id, name: `${name} edited` })),
  Upload: () => docs.update(0, () => ({ id: '42', name: 'Remote' })),
  'Go, the items are not loaded': () => (lost.set('items'), switchTo()),
  'Go, the footer is not loaded': () => (lost.set('footer'), switchTo()),
  Loaded: () => lost.set('nothing'),
};

run(
  {
    title: 'Mixups',
    width: 600,
    height: 1100,
    commands: () => ({
      groups: [
        { group: { title: 'Do' }, items: Object.entries(ways).map(([title, onInvoke]) => ({ id: title, title, onInvoke: () => void onInvoke() })) },
        { group: { title: 'More' }, items: extended.get() ? ['extension'] : [] },
      ],
    }),
  },
  () => {
    window = useWindow();
    /** `rows` where they can be read. */
    const read = <T,>(part: string, rows: T) => () => {
      if (lost.get() === part) throw new Error(`the ${part} are not loaded`);
      return rows;
    };
    return ui.Page(
      {},
      ui.List({
        label: 'List',
        items: () => account().store,
        key: (key) => key,
        row: () => ({ title: 'Listed', accessory: editor }),
        contextMenu: () => [account().erase, { submenu: `Delete from ${account().name}`, items: [{ title: 'Delete it', onInvoke: remove }] }],
      }),
      ui.Table({
        label: 'Table',
        items: drafts,
        key: ({ id }) => id,
        height: 120,
        columns: [
          { id: 'name', title: 'Name', cell: ({ name }) => name },
          { id: 'draft', title: 'Draft', cell: ({ id }) => ({ view: () => TextInput().accessibilityLabel(`Draft ${id}`) }) },
        ],
      }),
      ui.List({
        label: 'Documents',
        items: docs,
        key: ({ id }) => id,
        row: ({ name }) => ({ title: name }),
        contextMenu: [{ title: 'Delete it', onInvoke: ([key]) => did(`delete the ${typeof key} ${key}`) }],
      }),
      Dyn(() => {
        const { name } = account();
        const rows = (part: string, key: string) => read(part, [{ key, title: `${name} ${part}` }]);
        return ui.Sidebar({ height: 150, items: rows('items', '42'), footer: rows('footer', '99'), contextMenu: [{ title: 'Delete it', onInvoke: remove }] });
      }),
      ...accounts.map(({ name, description }) => Dyn(() => Text(`${name}: ${description.get()}`))),
      Dyn(() => Text(last.get())),
    );
  },
);
