// What the user did before the core heard that the app went on to another
// record: it is for the one they saw, or for nothing. For late.json, and for
// rejected.json, where a batch of the app's is refused.
import * as aluminium from 'aluminium';
import { Dyn, RowStore, run, signal, Text, ui } from 'aluminium';

const { emit } = (aluminium as any).__internals;

/** Two accounts whose records have the same keys. */
const accounts = [0, 1].map(() => ({
  store: new RowStore(['41', '42']),
  nav: ['41', '42'].map((key) => ({ key, title: `Nav ${key}` })),
  foot: [{ key: '7', title: 'Foot 7' }],
  rgb: signal('#336699'),
  day: signal('2026-12-15'),
  size: signal(0),
  until: signal<string | null>('2027-03-20'),
  time: signal('18:30'),
}));
const at = signal(0);
const count = signal(0);
const last = signal('nothing');
const did = (what: string) => {
  count.set(count.peek() + 1);
  last.set(what);
};

const foot = signal(true);
const destinations = signal<{ key?: string; title: string }[]>([{ title: 'All' }, { key: '42', title: 'Own 42' }]);
const again = signal(0);

/** The app is busy, and what the user does meanwhile waits for it. */
const busy = (change: () => void) => () => {
  const until = Date.now() + 100;
  while (Date.now() < until);
  change();
};
const other = () => at.set(1 - at.peek());
const erase = { title: 'Erase', onInvoke: (keys: string[]) => did(`erase ${at.peek()}/${keys.join(' ')}`) };
/** One of its own, and one that is in the menu bar too. */
const contextMenu = [erase, 'delete'];
const item = (title: string, change: () => void) => ({ id: `do.${title}`, title, onInvoke: busy(change) });

run(
  {
    title: 'Late',
    width: 500,
    height: 1400,
    commands: {
      groups: [
        {
          group: { title: 'Account' },
          items: [
            { id: 'delete', title: 'Delete', shortcut: 'control+d', onInvoke: () => did(`delete in ${at.peek()}`) },
            item('Switch', other),
            item('Again', () => again.set(again.peek() + 1)),
            item('Drop', () => destinations.set([{ title: 'All' }])),
            item('Unfoot', () => foot.set(false)),
            item('Other foot', () => {
              other();
              foot.set(true);
            }),
            item('Broken switch', () => {
              // The core refuses this, and with it the rest of the batch.
              emit({ RemoveNode: { id: 987654321 } });
              other();
            }),
          ],
        },
      ],
    },
  },
  () =>
    ui.Page(
      {},
      ui.List({ label: 'List', items: () => accounts[at.get()].store, key: (key) => key, row: (key) => ({ title: `Item ${key}` }), contextMenu }),
      ui.Table({
        label: 'Table',
        items: () => accounts[at.get()].store,
        key: (key) => key,
        height: 100,
        columns: [{ id: 'name', title: 'Name', cell: (key) => ({ text: key }) }],
        contextMenu,
      }),
      Dyn(() => {
        again.get();
        const { nav, foot: rows, rgb, day, size, until, time } = accounts[at.get()];
        const now = at.get();
        return ui.VStack(
          {},
          ui.Sidebar({ height: 150, items: nav, contextMenu }),
          ui.Sidebar({ height: 150, items: destinations, ...(foot.get() ? { footer: rows } : {}), contextMenu }),
          ui.ColorPicker({ a11yLabel: 'Colour', value: rgb, onChange: (hex) => did(`${now} is ${hex}`) }),
          ui.DatePicker({ a11yLabel: 'Day', value: day, onChange: (date) => did(`${now} on ${date}`) }),
          ui.DatePicker({ a11yLabel: 'Until', value: until, optional: true, onChange: (date) => did(`${now} until ${date}`) }),
          ui.TimePicker({ a11yLabel: 'Time', value: time, onChange: (date) => did(`${now} from ${date}`) }),
          ui.Select({ a11yLabel: 'Size', items: ['Small', 'Large'], selected: size, controlStyle: 'themed', onSelect: (i) => did(`${now} at ${i}`) }),
        );
      }),
      Dyn(() => Text(`${count.get()}: ${last.get()}`)),
      ...accounts.map(({ until, time }, i) => Dyn(() => Text(`${i}: until ${until.get()} from ${time.get()}`))),
      ...accounts.map(({ rgb, day, size }, i) => Dyn(() => Text(`${i}: ${rgb.get()} ${day.get()} ${size.get()}`))),
    ),
);
