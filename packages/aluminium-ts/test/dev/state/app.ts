// What the widgets hold themselves, which no signal has.
import { effect, keep, run, Scroll, signal, Text, ui } from 'aluminium';
import { label } from './label.ts';

const count = signal(0);
const said = signal('');
const size = signal('');
const processes = signal(Array.from({ length: 200 }, (_, i) => ({ id: i, name: `process ${i}` })));
const picked = signal<number | null>(null);
const columns = [{ id: 'name', title: 'Name', cell: (p: { name: string }) => p.name }];
const grid = keep('grid', () => ui.CellGrid.handle());

const print = () =>
  grid.update((frame) => {
    for (let i = 0; i < 12; i++) frame.put(0, 0, `old ${i}`).scroll(0, 2, 1);
    frame.put(1, 0, '$');
  });

run({ title: 'State', width: 600, height: 948 }, () => {
  effect(() => size.get());
  return ui.Page(
    {},
    Text(() => `${label} ${count.get()}`),
    ui.Text({ text: said }),
    ui.Text({ text: size }),
    ui.HStack({},
      ui.Button({ label: 'Add', onInvoke: () => count.set(count.get() + 1) }),
      ui.Button({ label: 'Print', onInvoke: print })),
    ui.TextInput({ placeholder: 'Unbound' }),
    Scroll(ui.VStack({}, ...Array.from({ length: 80 }, (_, i) => ui.Text({ text: `line ${i}` })))).height(100).grow(0),
    ui.Table({ label: 'Own', height: 160, items: processes, key: (p) => p.id, columns, selectionMode: 'single' }),
    ui.Table({ label: 'Bound', height: 160, items: processes, key: (p) => p.id, columns, selection: picked }),
    ui.CellGrid({
      label: 'Terminal',
      height: 100,
      handle: grid,
      onInput: (input) => input.type === 'text' && said.set(`typed ${input.text}`),
      onResize: (s) => size.set(`size ${s.columns} by ${s.rows}`),
    }),
    ui.WebView({ url: 'https://example.com/', height: 40 }),
    ui.Text({ text: 'end' }),
  );
});
