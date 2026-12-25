// What happens at once: rows changed while they are shown, input for what
// was replaced, and frames around a Clear. For races.json.
import * as aluminium from 'aluminium';
import { cellWidth, RowStore, run, showToast, signal, ui } from 'aluminium';

interface Item {
  id: string;
  name: string;
}
const coverage = (aluminium as any).__coverage;

// Rows.
const store = new RowStore<Item>([
  { id: 'a', name: 'A' },
  { id: 'b', name: 'B' },
]);
let pushed = false;
const table = (label: string, items: RowStore<Item> | (() => RowStore<Item>), name: (item: Item) => string) =>
  ui.Table({ label, items, key: (item: Item) => item.id, height: 90, buildRows: 'all', columns: [{ id: 'name', title: 'Name', cell: name }] });
const byPlace = ui.Table({ label: 'By place', items: store, key: (_: Item, index) => index, height: 90, buildRows: 'all', columns: [{ id: 'name', title: 'Name', cell: (item) => item.name }] });

// The toolbar.
const said = signal('');
const say = (text: string) => said.set(text);
const first = signal('');
const second = signal('');
const size = signal(0);
const swapped = signal(false);
let bars = 0;
const order: string[] = [];
coverage.watchSent((json: string) => {
  if (order.at(-1) !== '|') order.push('|');
  if (json.includes('"SetToolbar"')) bars++;
});

// The grid.
const grid = ui.CellGrid.handle();
let frames = 0;
let spinning = false;
const spin = () => {
  frames++;
  if (spinning) grid.requestFrame(spin);
};
// Grids that ask for each other's frames.
const others = { A: ui.CellGrid.handle(), B: ui.CellGrid.handle() };
/** Ask for a frame of the first of `path`, whose callback asks for the next. */
const chain = (path: string, paint: boolean) => {
  const [at, ...rest] = path;
  others[at as 'A' | 'B'].requestFrame((frame) => {
    order.push(at);
    if (paint) frame.put(0, 0, `${at}${rest.length}`);
    if (rest.length > 0) chain(rest.join(''), paint);
  });
};
const time = signal<string>('15:26');
const held = signal('');

run(
  {
    title: 'Races',
    width: 500,
    height: 1200,
    commands: () => ({
      groups: [{ group: 'file', items: [{ id: 'go', title: 'Go', onInvoke: swapped.get() ? () => say('new go') : () => say('old go') }] }],
    }),
    toolbar: () => [
      { command: 'go' },
      swapped.get() ? { search: second, prompt: 'Second' } : { search: first, prompt: 'First' },
      { choice: size, options: swapped.get() ? ['Tall', 'Wide'] : ['Small', 'Large'] },
    ],
  },
  () =>
    ui.Page(
      {},
      table('Store', store, (item) => {
        if (!pushed) {
          pushed = true;
          store.push({ id: 'c', name: 'C' });
        }
        return item.name;
      }),
      table('Closure', () => store, (item) => item.name),
      byPlace,
      ui.CellGrid({
        label: 'Screen',
        height: 100,
        handle: grid,
        onInput: () => {},
        onClear: () => grid.update((frame) => frame.clearAll().put(0, 0, 'fresh')),
      }),
      ui.CellGrid({ label: 'A', height: 40, handle: others.A }),
      ui.CellGrid({ label: 'B', height: 40, handle: others.B }),
      ui.TimePicker({ value: time, seconds: signal(false), a11yLabel: 'Time' }),
      ui.Text({ text: () => `time ${time.get()}` }),
      ui.Text({ text: said }),
      ui.Text({ text: held }),
      ui.Text({ text: () => `first "${first.get()}", second "${second.get()}", size ${size.get()}` }),
      ui.Text({ text: `widths ${['❤️', '1️⃣', '🇸🇬', '👩‍👩‍👧', 'é', '✔', '⌚\ufe0e'].map(cellWidth).join(' ')}` }),
      ...Object.entries<() => void>({
        'Edit in place': () => store.update(0, (item) => void (item.name = 'after')),
        'Remove inside': () =>
          store.update(1, () => {
            store.splice(1, 1);
            return { id: 'x', name: 'lost' };
          }),
        'Move inside': () =>
          store.update(0, (item) => {
            store.moveRow(0, 1, 1);
            return { ...item, name: 'moved' };
          }),
        'Insert first': () => store.splice(0, 0, [{ id: 'z', name: 'Z' }]),
        Swap: () => swapped.update((s) => !s),
        Bars: () => say(`${bars} toolbars`),
        Write: () => grid.update((frame) => frame.put(0, 0, 'written')),
        'Ask old': () => grid.requestFrame((frame) => frame.put(1, 0, 'old')),
        Spin: () => {
          spinning = true;
          grid.requestFrame(spin);
        },
        Frames: () => say(`${frames} frames`),
        'Stop spinning': () => {
          spinning = false;
        },
        ...Object.fromEntries(
          ['AB', 'ABA'].flatMap((path) =>
            [false, true].map((paint) => [
              `${path}${paint ? ' painted' : ''}`,
              () => {
                order.length = 0;
                chain(path, paint);
              },
            ]),
          ),
        ),
        Order: () => say(order.join('')),
        'Throw and write': () => {
          for (const by of [32768, -32769, 0.5]) {
            try {
              grid.update((frame) => frame.put(1, 0, 'half').scroll(0, 2, by));
            } catch (e) {
              say((e as Error).message);
            }
          }
          grid.update((frame) => frame.put(1, 0, 'still here'));
        },
        'Bad toast': () => {
          const before = coverage.held();
          try {
            showToast({ message: 'never', timeout: -1, action: { title: 'Act', onInvoke: () => {} } });
          } catch (e) {
            say((e as Error).message);
          }
          const after = coverage.held();
          held.set(`kept ${after.callbacks - before.callbacks} callbacks, ${after.scopes - before.scopes} scopes`);
        },
      }).map(([label, onInvoke]) => ui.Button({ label, onInvoke })),
    ),
);
