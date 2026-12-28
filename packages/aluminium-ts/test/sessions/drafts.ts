// What the user began for one account ends there: a command they are asked to
// confirm while the next account comes, and what they type in a row while the
// app draws the same rows again, copied. For drafts.json.
import { batch, Dyn, effect, RowStore, run, signal, Text, TextInput, ui, useWindowSize } from 'aluminium';

const last = signal('nothing');
let count = 0;
const did = (what: string) => last.set(`${++count}: ${what}`);

/** A command that keeps its records to itself: what it runs is one function. */
class Erase {
  id = 'erase';
  title = 'Erase 42';
  confirm = { title: 'Erase 42?', buttons: [{ title: 'Erase', role: 'destructive' as const }, { title: 'Keep', role: 'cancel' as const }] };
  #records: Map<number, string>;
  constructor(records: Map<number, string>) {
    this.#records = records;
  }
  onInvoke() {
    did(`erased ${this.#records.get(42) ?? 'nothing'}`);
    this.#records.delete(42);
  }
}
const accounts = ['Red', 'Blue'].map((name) => ({ name, erase: new Erase(new Map([[42, `${name}/42`]])) }));
const at = signal(0);
const account = () => accounts[at.get()];

const records = [1, 2].map((id) => ({ id, name: `plain ${id}` }));
const [copied, drawn] = [signal(false), signal(0)];
const again = () => drawn.update((n) => n + 1);
/** The rows as an app derives them in a render: a new array of the same, or of copies. */
const rows = () => (copied.get() ? records.map((record) => ({ ...record })) : [...records]);
const stores = [0, 1].map(() => new RowStore(records));
const store = signal(0);

const key = ({ id }: { id: number }) => id;
const listed = () => TextInput().accessibilityLabel('Listed');
const tabled = () => TextInput().accessibilityLabel('Tabled');
const stored = () => TextInput().accessibilityLabel('Stored');
const contextMenu = [{ title: 'Delete it', onInvoke: ([id]: (string | number)[]) => did(`delete ${id}`) }];

const ways: Record<string, () => void> = {
  Again: again,
  'Copy, and again': () => batch(() => (copied.set(true), again())),
  'Another store': () => store.set(1),
};

run(
  {
    title: 'Drafts',
    width: 600,
    height: 900,
    commands: () => ({
      groups: [
        { group: { title: 'Do' }, items: Object.entries(ways).map(([title, onInvoke]) => ({ id: title, title, onInvoke })) },
        { group: { title: account().name }, items: [account().erase] },
      ],
    }),
  },
  () => {
    // Something that goes on while an alert is up: a wide window is Blue's.
    const size = useWindowSize();
    effect(() => at.set(size.get().width > 650 ? 1 : 0));
    return ui.Page(
      {},
      Dyn(() => {
        drawn.get();
        return ui.List({
          label: 'List',
          items: rows(),
          key,
          row: ({ id, name }) => ({ title: name, accessory: id === 1 ? listed : undefined }),
          contextMenu,
        });
      }),
      Dyn(() => {
        drawn.get();
        return ui.Table({
          label: 'Table',
          items: rows(),
          key,
          height: 120,
          columns: [
            { id: 'name', title: 'Name', cell: ({ name }) => name },
            { id: 'draft', title: 'Draft', cell: ({ id }) => (id === 1 ? { view: tabled } : '') },
          ],
          contextMenu,
        });
      }),
      ui.Table({
        label: 'Store',
        items: () => stores[store.get()],
        key,
        height: 120,
        columns: [{ id: 'draft', title: 'Draft', cell: ({ id }) => (id === 1 ? { view: stored } : '') }],
      }),
      Dyn(() => Text(last.get())),
    );
  },
);
