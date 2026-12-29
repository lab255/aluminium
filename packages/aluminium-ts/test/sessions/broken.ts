// The app fails while it shows rows, right after it went on to another
// account or in the one it is at: a row is never what another account's was.
// For broken.json.
import { Dyn, RowStore, run, signal, Text, ui } from 'aluminium';

type Row = { id: string; details?: { name: string }; keyless?: boolean };
const row = (at: number, id: string, name = `${'AB'[at]} ${id}`): Row => ({ id, details: { name } });
/** The rows of both have the same keys; one of the second is not loaded yet. */
const accounts = [new RowStore([row(0, '41'), row(0, '42')]), new RowStore<Row>([row(1, '41'), { id: '42' }])];
const at = signal(0);
const fails = signal('nothing');
const last = signal('nothing');
let count = 0;

const name = ({ details }: Row) => details!.name;
const key = ({ id, keyless }: Row) => {
  if (keyless) throw new Error('no key');
  return id;
};
const items = () => {
  if (fails.get() === 'items') throw new Error('no items');
  return accounts[at.get()];
};
const sortBy = (a: Row, b: Row) => {
  if (fails.get() === 'sort') throw new Error('no order');
  return a.id < b.id ? -1 : 1;
};
const erase = (what: string) => ({ title: 'Erase', onInvoke: (keys: string[]) => last.set(`${++count}: ${what} ${at.peek()}/${keys.join(' ')}`) });
/** The same for every row, so it says whose it is by being there. */
const dot = () => Text('dot');
/** A view in a row, which tells of its row too. */
const view = (r: Row) => () => Text(`view of ${r.details?.name}`);
const command = (title: string, onInvoke: () => void) => ({ id: `do.${title}`, title, onInvoke });
const swap = (failing: string) => () => {
  fails.set(failing);
  at.set(1 - at.peek());
};

run(
  {
    title: 'Broken',
    width: 500,
    height: 900,
    commands: {
      groups: [
        {
          group: { title: 'Do' },
          items: [
            command('Switch', swap('nothing')),
            command('Switch without items', swap('items')),
            command('Switch without order', swap('sort')),
            command('Switch without keys', () => {
              accounts[1 - at.peek()].update(0, (r) => ({ ...r, keyless: true }));
              swap('nothing')();
            }),
            command('Keys again', () => accounts[at.peek()].update(0, (r) => ({ ...r, keyless: false }))),
            command('Mend', () => fails.set('nothing')),
            command('Lose details', () => accounts[at.peek()].update(1, ({ id }) => ({ id }))),
            command('Load details', () => accounts[at.peek()].update(1, ({ id }) => row(at.peek(), id))),
          ],
        },
      ],
    },
  },
  () =>
    ui.Page(
      {},
      ui.List({ label: 'List', items, key, row: (r) => ({ title: `${name(r)} listed`, accessory: view(r) }), contextMenu: [erase('listed')] }),
      ui.Table({
        label: 'Table',
        items,
        key,
        height: 150,
        sort: signal<any>({ column: 'name', direction: 'ascending' }),
        columns: [
          { id: 'name', title: 'Name', sortBy, cell: (r) => name(r) },
          { id: 'view', title: 'View', cell: (r) => ({ view: view(r) }) },
        ],
        contextMenu: [erase('tabled')],
      }),
      // Without a menu nothing is done in the rows, and they go all the same.
      ui.List({ label: 'Plain', items, key, row: (r) => ({ title: `${name(r)} plain`, accessory: dot }) }),
      Dyn(() => Text(last.get())),
    ),
);
