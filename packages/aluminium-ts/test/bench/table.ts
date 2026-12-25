// 100,000 rows of three texts in a `ui.Table`: the app of table.mjs.
import { RowStore, run, signal, ui } from 'aluminium';

const COUNT = 100_000;
const text = (n: number) => String(n).padStart(12, '0');
const row = (id: number, n = id) => ({ id, a: text(n), b: text(n + 1), c: text(n + 2) });
type Row = ReturnType<typeof row>;

const loaded = Array.from({ length: COUNT }, (_, i) => row(i));
const store = new RowStore<Row>();
const array = signal<Row[]>([]);
const spent = signal('');

/** Run `f`, and show how long it took here, without the UI's part. */
const timed = (f: () => void) => () => {
  const start = performance.now();
  f();
  queueMicrotask(() => spent.set(String(performance.now() - start)));
};
const table = (items: RowStore<Row> | (() => Row[])) =>
  ui.Table({
    items,
    key: (r) => r.id,
    height: 300,
    columns: (['a', 'b', 'c'] as const).map((id) => ({ id, title: id, cell: (r: Row) => r[id] })),
  });

run({ title: 'Rows', width: 800, height: 800 }, () =>
  ui.Page(
    {},
    ui.Text({ text: spent, testId: 'spent' }),
    table(store),
    table(() => array.get()),
    ui.Button({ label: 'load store', onInvoke: timed(() => store.setAll(loaded)) }),
    ui.Button({ label: 'change store', onInvoke: timed(() => store.update(5, (r) => row(r.id, 1))) }),
    ui.Button({ label: 'empty store', onInvoke: timed(() => store.setAll([])) }),
    ui.Button({ label: 'load array', onInvoke: timed(() => array.set(loaded)) }),
    ui.Button({ label: 'change array', onInvoke: timed(() => array.update((all) => all.with(5, row(5, 1)))) }),
    ui.Button({ label: 'empty array', onInvoke: timed(() => array.set([])) }),
  ),
);
