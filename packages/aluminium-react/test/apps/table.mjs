// One `Table` with the props that the test gives it: `table.mjs?strict` in
// StrictMode, `table.mjs?with=ui` its twin with signals. The cells with a view
// are those of rows.mjs: what is only a table's is here.
import { __coverage, computed, RowStore, run, signal, ui } from 'aluminium';
import { log, offer, params } from './tools.mjs';

const sorted = signal(null);
const placed = signal([]);
const store = new RowStore();
const word = signal('w');
const api = {};
/** The props, as JSON can say them. `columns` are names of those below. */
let given = { items: [], columns: ['name', 'n', 'count'], height: 200, width: 380, ...JSON.parse(params.get('props') ?? '{}') };
if (given.items === 'store') store.setAll(JSON.parse(params.get('store')));

const byName = (a, b) => a.name.localeCompare(b.name);
const named = (it) => it.name;
/** The columns, by name: `view` names what is in the cells. */
const COLUMNS = {
  name: { title: 'Name', cell: (it) => it.name, sortBy: byName },
  shout: { id: 'name', title: 'Name', cell: (it) => `${it.name}!`, sortBy: byName },
  n: { title: 'N', cell: (it) => it.id, sortBy: (a, b) => a.id - b.id, width: 60 },
  plain: { title: 'Plain', cell: (it) => `p${it.id}` },
  fixed: { title: 'Fixed', cell: (it) => `f${it.id}`, sortBy: byName, sortable: false },
  count: { title: 'Count', cell: (it) => ({ text: `c${it.id}`, secondary: true }), view: 'count' },
  second: { title: 'Second', cell: named, view: 'count' },
  same: { title: 'Same', cell: named },
  only: { title: 'Only', view: 'say' },
  some: { title: 'Some', cell: (it) => `s${it.id}`, view: 'some' },
  field: { title: 'Field', view: 'field' },
  late: { title: 'Late', view: 'late' },
  throws: {
    title: 'Throws',
    cell(it) {
      if (it.bad) throw new Error(`no cell for ${it.name}`);
      return it.name;
    },
  },
  badView: { title: 'Bad', cell: () => 'b', view: 'throws' },
  follows: { title: 'Follows', cell: (it) => `${it.name} ${word.get()}`, view: 'follows' },
  inCell: { title: 'In', cell: () => ({ text: 'x', view: () => 'y' }) },
  noFunction: { title: 'No', cell: () => 'x', view: 1 },
  nothing: { title: 'Nothing' },
};
const columnsOf = (names, views, { inline = false } = {}) =>
  names.map((name) => {
    const { view, cell, ...column } = COLUMNS[name];
    const out = { id: name, ...column };
    if (cell) out.cell = inline ? (it) => cell(it) : cell;
    if (view) views(out, view);
    return out;
  });
const disabled = (it) => !!it.off;
const locked = signal(null);
/** The row `locked` alone, which a signal says. */
const disabledBySignal = (it) => it.id === locked.get();
const idOf = (it) => it.id;

if (params.get('with') === 'ui') {
  // A cell keeps its count in a signal of its own.
  const VIEWS = {
    count: (it, column) => () => {
      const n = signal(0);
      const label = `+${it.id} ${column}`;
      return ui.HStack({}, ui.Text({ text: () => `${it.name}: ${n.get()}` }), ui.Button({ label, onInvoke: () => (log.push(label), n.set(n.get() + 1)) }));
    },
    say: (it) => () => ui.Text({ text: `only ${it.id}` }),
    some: (it) => (it.id % 2 ? () => ui.Text({ text: `odd ${it.id}` }) : null),
  };
  const props = signal(given);
  const items = computed(() => props.get().items);
  api.set = (change) => props.set((given = { ...given, ...change }));
  run({ title: 'Table', width: 400, height: 300 }, () => ui.VStack({}, () => {
    const { columns: names, height, width, buildRows, label } = props.get();
    const columns = columnsOf(names, (column, view) => {
      const { cell } = column;
      column.cell = (it) => {
        const shown = cell?.(it) ?? '';
        return { ...(typeof shown === 'object' ? shown : typeof shown === 'number' ? { number: shown } : { text: shown }), view: VIEWS[view](it, column.id) };
      };
    });
    return ui.Table({ label, height, width, buildRows, items, key: (it) => it.id, columns, disabled, sort: sorted });
  }));
} else {
  const React = await import('react');
  const kit = await import('@able.online/aluminium-react');
  const { createElement: h, Component, StrictMode, useEffect, useRef, useState } = React;
  const { Button, EmptyState, flushSync, HStack, Table, Text, TextInput, VStack } = kit;

  function Count({ item, column }) {
    const [n, setN] = useState(0);
    const label = `+${item.id} ${column}`;
    log.push(`render ${item.id} ${column}`);
    useEffect(() => {
      log.push(`in ${item.id} ${column}`);
      return () => log.push(`out ${item.id} ${column}`);
    }, [item.id, column]);
    return h(HStack, null, h(Text, null, `${item.name}: ${n}`), h(Button, { label, onInvoke: () => (log.push(label), setN(n + 1)) }));
  }
  class Boundary extends Component {
    state = { error: null };
    static getDerivedStateFromError = (error) => ({ error });
    render() {
      return this.state.error ? h(Text, null, `caught: ${this.state.error.message}`) : this.props.children;
    }
  }
  const VIEWS = {
    count: (item, column) => h(Count, { item, column }),
    say: (it) => h(Text, null, `only ${it.id}`),
    some: (it) => (it.id % 2 ? h(Text, null, `odd ${it.id}`) : null),
    field: (it) => h(TextInput, { width: 60, a11yLabel: `field ${it.id}`, defaultText: it.name }),
    follows: (it) => h(Text, null, `${it.name} is ${word.get()}`),
    late: (it) => h(Button, { label: `late ${it.id}`, onInvoke: () => (log.push(`late ${it.id}`), api.set({ items: given.items.filter((o) => o.id !== it.id) })) }),
    throws(it) {
      if (it.bad) throw new Error(`no view for ${it.name}`);
      return h(Text, null, `for ${it.name}`);
    },
  };
  // One function for a column, for the table's life, unless `inline`.
  const kept = new Map();
  const viewOf = (id, view, inline) => {
    if (typeof VIEWS[view] !== 'function') return view;
    if (inline) return (it) => VIEWS[view](it, id);
    if (!kept.has(id)) kept.set(id, (it) => VIEWS[view](it, id));
    return kept.get(id);
  };
  let rendered = 0;
  const SIGNALS = { sort: sorted, layout: placed };
  /** `takes`: the app does as the user says; `refuses` and `hears`: it only says so. */
  const HEARS = { onSort: 'sort', onColumnsChange: 'layout', onSelect: 'selection' };
  function App() {
    const [p, setP] = useState(given);
    const [n, again] = useState(0);
    const ref = useRef(null);
    api.set = (change) => flushSync(() => setP((given = { ...given, ...change })));
    api.again = () => flushSync(() => again((n) => n + 1));
    api.scrollTo = (key) => ref.current.scrollTo(key, 'start');
    const { columns, inline, empty, shown = true, tableKey, ...props } = p;
    for (const [name, value] of Object.entries(SIGNALS)) if (props[name] === 'signal') props[name] = value;
    for (const [on, prop] of Object.entries(HEARS)) {
      const how = props[on];
      if (how === undefined) continue;
      props[on] = (value) => {
        log.push(`${on} ${JSON.stringify(value)} in render ${n}`);
        if (how === 'takes') api.set({ [on === 'onSelect' && p.multiSelection ? 'multiSelection' : prop]: value });
      };
    }
    if (props.disabled === 'signal') props.disabled = disabledBySignal;
    if (props.items === 'store') props.items = store;
    if (empty) props.empty = h(EmptyState, { title: 'Nothing here' });
    if (columns !== 'none') props.columns = Array.isArray(columns) ? columnsOf(columns, (column, view) => (column.view = viewOf(column.id, view, inline)), p) : columns;
    rendered++;
    return h(VStack, null, shown && h(Boundary, { key: tableKey }, h(Table, { ref, rowKey: p.inline ? (it) => it.id : idOf, disabled, onActivate: (keys) => log.push(`open ${keys}`), ...props })));
  }
  const root = kit.run({ title: 'Table', width: 400, height: 300 }, params.has('strict') ? h(StrictMode, null, h(App)) : h(App));
  Object.assign(api, { unmount: () => root.render(null), rendered: () => rendered });
}
offer({
  set: (change) => void api.set(change),
  again: () => void api.again(),
  rendered: () => api.rendered(),
  scrollTo: (key) => void api.scrollTo(key),
  unmount: () => void api.unmount(),
  word: (text) => void word.set(text),
  sorted: (sort) => (sort === undefined ? sorted.peek() : void sorted.set(sort)),
  placed: () => placed.peek(),
  lock: (id) => void locked.set(id),
  /** The user moved a column of the table `id` or changed its width, once for each of `layouts`:
   *  the headless driver has no hand for that. */
  layOut: (id, ...layouts) => __coverage.dispatch(layouts.map((columns) => ({ Node: { id, seq: 0, kind: { ColumnsChanged: columns } } }))),
});
