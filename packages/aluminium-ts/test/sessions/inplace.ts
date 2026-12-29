// An app that changes what it declared in place: what runs and what is shown is
// what is there then. And one of a document that is closed since. For inplace.json.
import { Dyn, effect, RowStore, run, signal, Text, ui, useWindowSize } from 'aluminium';

const last = signal('nothing');
let count = 0;
const did = (what: string) => last.set(`${++count}: ${what}`);

const documents = new Map(['Red', 'Blue'].map((name) => [name, { write: true }]));
const active = signal('Red');
/** What is on show; the commands do not follow it. */
const title = signal('Red');
const erase = { id: 'erase', title: 'Delete', onInvoke: () => did('delete Red') };
const saveActive = () => did(`save ${active.peek()}`);
const save = (name: string) => ({
  id: 'save',
  title: 'Save',
  get enabled() {
    return documents.get(name)!.write;
  },
  onInvoke: saveActive,
});

const nav = [
  { key: 'r', title: 'File r' },
  { key: 'b', title: 'File b' },
];

type Person = { name: string; rank: number };
const people = [0, 1].map(() => new RowStore<Person>([{ name: 'Bea', rank: 2 }, { name: 'Amy', rank: 3 }]));
const column = {
  id: 'name',
  title: 'Name',
  cell: ({ name }: Person) => `old ${name}`,
  sortBy: (a: Person, b: Person) => a.name.localeCompare(b.name),
};
const long = signal(false);
const formatted = {
  id: 'name',
  title: 'Name',
  get cell() {
    return long.get() ? ({ name, rank }: Person) => `${name} of rank ${rank}` : ({ name }: Person) => name;
  },
};

const ways: Record<string, () => void> = {
  'Show Blue': () => {
    erase.onInvoke = () => did('delete Blue');
    title.set('Blue');
  },
  'Close Red': () => {
    documents.delete('Red');
    active.set('Blue');
  },
  'Change the column': () => {
    column.cell = ({ name }) => `new ${name}`;
    column.sortBy = (a, b) => a.rank - b.rank;
  },
  'Change the format': () => long.set(true),
  'Add Cy': () => people.forEach((store) => store.push({ name: 'Cy', rank: 1 })),
};

run(
  {
    title: 'In place',
    width: 600,
    height: 900,
    commands: () => ({
      groups: [
        { group: { title: 'Do' }, items: Object.entries(ways).map(([title, onInvoke]) => ({ id: title, title, onInvoke })) },
        { group: { title: 'Document' }, items: [erase, save(active.get())] },
      ],
    }),
  },
  () => {
    // Something that goes on while a menu is open: File r goes from a wide window.
    const size = useWindowSize();
    effect(() => void (size.get().width > 650 && nav.length > 1 && nav.splice(0, 1)));
    const key = ({ name }: Person) => name;
    return ui.VStack(
      {},
      Dyn(() => Text(`Document ${title.get()}, ${active.get()} is active`)),
      Dyn(() => Text(last.get())),
      ui.Sidebar({ height: 150, items: nav, contextMenu: [{ title: 'Delete the file', onInvoke: ([file]: (string | number)[]) => did(`delete file ${file}`) }] }),
      ui.Table({ label: 'Changed', items: people[0], key, height: 150, columns: [column] }),
      ui.Table({ label: 'Formatted', items: people[1], key, height: 150, columns: [formatted] }),
    );
  },
);
