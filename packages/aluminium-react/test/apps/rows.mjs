// One `List` with the props that the test gives it: `rows.mjs?strict` in
// StrictMode, `rows.mjs?with=ui` its twin with signals.
import { computed, run, RowStore, signal, ui } from '@able.online/aluminium';
import { log, offer, params, untilCollected } from './tools.mjs';

const store = new RowStore();
const chosen = signal(null);
const severalChosen = signal([]);
const word = signal('w');
const api = {};
/** How often `counted` was called. */
let calls = 0;
/** The props, as JSON can say them. */
let given = { items: [], row: 'name', accessory: 'count', buildRows: 'visible', height: 200, ...JSON.parse(params.get('props') ?? '{}') };
if (given.items === 'store') store.setAll(JSON.parse(params.get('store') ?? '[]'));

const KEY = (it) => it.id;
/** What is shown of an item, by name. */
const ROWS = {
  name: (it) => it.name,
  detail: (it) => ({ title: it.name, detail: `d${it.id}` }),
  other: (it) => ({ title: `${it.name}!`, detail: `d${it.id}` }),
  follows: (it) => `${it.name} ${word.get()}`,
  // Of the first rows only: the others read no signal.
  counted: (it) => (calls++, it.id > 2 ? it.name : `${it.name} ${word.get()}`),
  throws: (it) => {
    if (it.bad) throw new Error(`no row for ${it.name}`);
    return it.name;
  },
};
const MENUS = { one: [{ title: 'Say', onInvoke: (keys) => log.push(`menu ${keys}`) }] };

if (params.get('with') === 'ui') {
  // A cell keeps its count in a signal of its own.
  const ACCESSORIES = {
    count: (it) => () => {
      const n = signal(0);
      return ui.HStack({}, ui.Text({ text: () => `${it.name}: ${n.get()}` }), ui.Button({ label: `+${it.id}`, onInvoke: () => (log.push(`+${it.id}`), n.set(n.get() + 1)) }));
    },
    some: (it) => (it.id % 2 ? () => ui.Text({ text: `odd ${it.id}` }) : null),
    none: () => undefined,
  };
  const props = signal(given);
  const items = computed(() => props.get().items);
  api.set = (change) => props.set((given = { ...given, ...change }));
  run({ title: 'Rows', width: 400, height: 300 }, () => {
    const { buildRows, height, label } = given;
    return ui.List({
      label, height, buildRows, items: given.items === 'store' ? store : items, key: (it) => it.id, contextMenu: MENUS[given.menu],
      row(it) {
        const { row, accessory } = props.get();
        const shown = ROWS[row](it);
        return { ...(typeof shown === 'string' ? { title: shown } : shown), accessory: ACCESSORIES[accessory]?.(it) };
      },
    });
  });
} else {
  const React = await import('react');
  const kit = await import('@able.online/aluminium-react');
  offer({ taken: (await import('../../renderer.js')).takenNodes });
  const { Activity, createElement: h, Component, createContext, StrictMode, Suspense, use, useEffect, useRef, useState } = React;
  const { Button, EmptyState, flushSync, HStack, List, Text, TextInput, ThemeScope, useSignal, VStack } = kit;
  const Around = createContext('nothing');
  const answer = Promise.withResolvers();

  /** What is still in use of all that the cells were given: the element, and a handler in it. */
  let refs = [];
  const remember = () => {
    const mark = {};
    refs.push(new WeakRef(mark));
    return mark;
  };
  function Count({ item, mark }) {
    const [n, setN] = useState(0);
    log.push(`render ${item.id}`);
    useEffect(() => {
      log.push(`in ${item.id}`);
      return () => log.push(`out ${item.id}`);
    }, [item.id]);
    return h(HStack, null, h(Text, null, `${item.name}: ${n}`), h(Button, { label: `+${item.id}`, onInvoke: () => mark && (log.push(`+${item.id}`), setN(n + 1)) }));
  }
  /** It makes its row no taller: the core takes longer for each row that is. */
  function One({ item, mark }) {
    const [kept] = useState(() => ({ mark, text: `one ${item.id}` }));
    return h(Text, null, kept.text);
  }
  function Bad({ item }) {
    if (item.bad) throw new Error(`cell ${item.name}`);
    return `good ${item.name}`;
  }
  function Waits({ item }) {
    return `${item.name} ${item.waits ? use(answer.promise) : 'now'}`;
  }
  /** The same without a boundary of its own, and with a count. */
  function Asks({ item, mark }) {
    if (item.waits) use(answer.promise);
    return h(Count, { item, mark });
  }
  function Loading() {
    log.push('loading');
    return h(Text, null, 'loading');
  }
  const Reads = ({ item }) => `${use(Around)} ${useSignal(word)} ${item.name}`;
  class Boundary extends Component {
    state = { error: null };
    static getDerivedStateFromError = (error) => ({ error });
    render() {
      return this.state.error ? h(Text, null, `caught: ${this.state.error.message}`) : this.props.children;
    }
  }
  const ACCESSORIES = {
    count: (item) => h(Count, { item, mark: remember() }),
    one: (item) => h(One, { item, mark: remember() }),
    some: (it) => (it.id % 2 ? h(Text, null, `odd ${it.id}`) : null),
    none: () => null,
    nothing: undefined,
    words: (it) => `w${it.id}`,
    yes: (it) => it.id % 2 === 1 && 'yes',
    two: (it) => [h(Text, { key: 1 }, `one ${it.id}`), h(Text, { key: 2 }, `two ${it.id}`)],
    field: (it) => h(TextInput, { width: 60, a11yLabel: `field ${it.id}`, defaultText: it.name }),
    reads: (item) => h(Reads, { item }),
    follows: (it) => h(Text, null, `${it.name} is ${word.get()}`),
    themed: (it) => h(ThemeScope, { theme: 'fluent' }, h(Button, { label: `t${it.id}` })),
    bad: (item) => h(Bad, { item }),
    kept: (item) => h(Boundary, null, h(Bad, { item })),
    asks: (item) => h(Asks, { item, mark: remember() }),
    waits: (item) => h(Suspense, { fallback: 'waiting' }, h(Waits, { item })),
    throws(it) {
      if (it.bad) throw new Error(`no accessory for ${it.name}`);
      return h(Text, null, `for ${it.name}`);
    },
    late: (it) => h(Button, { label: `late ${it.id}`, onInvoke: () => (log.push(`late ${it.id}`), api.set({ items: given.items.filter((o) => o.id !== it.id) })) }),
  };
  let rendered = 0;
  function App() {
    const [p, setP] = useState(given);
    const [n, again] = useState(0);
    const ref = useRef(null);
    api.set = (change) => flushSync(() => setP((given = { ...given, ...change })));
    api.again = () => flushSync(() => again((n) => n + 1));
    api.scrollTo = (key) => ref.current.scrollTo(key, 'start');
    api.handle = () => ref.current;
    const { row, accessory, inline, selection, multiSelection, items, onSelect, menu, empty, around, listKey, shown = true, beside, hides = false, ...others } = p;
    const props = { ...others, ref, rowKey: inline ? (it) => it.id : KEY, items: items === 'store' ? store : items, row: inline ? (it) => ROWS[row](it) : ROWS[row], contextMenu: MENUS[menu] };
    props.accessory = inline ? (it) => ACCESSORIES[accessory](it) : ACCESSORIES[accessory];
    if (selection !== undefined) props.selection = selection === 'signal' ? chosen : selection;
    if (multiSelection !== undefined) props.multiSelection = multiSelection === 'signal' ? severalChosen : multiSelection;
    if (onSelect) {
      props.onSelect = (keys) => {
        log.push(`select ${JSON.stringify(keys)} in render ${n}`);
        if (onSelect === 'takes') api.set({ [Array.isArray(keys) ? 'multiSelection' : 'selection']: keys });
      };
    }
    props.onActivate = (keys) => log.push(`open ${keys}`);
    if (empty) props.empty = h(EmptyState, { title: 'Nothing here' });
    rendered++;
    const list = shown && h(Activity, { mode: hides ? 'hidden' : 'visible' }, h(Boundary, null, h(List, { key: listKey, ...props })));
    // `beside`: under a <Suspense> with something else, which may wait.
    const under = beside === undefined ? list : h(VStack, null, h(Suspense, { fallback: h(Loading) }, list, h(Waits, { item: { name: 'beside', waits: beside } })));
    return h(Around, { value: around ?? 'nothing' }, under);
  }
  const root = kit.run({ title: 'Rows', width: 400, height: 300 }, params.has('strict') ? h(StrictMode, null, h(App)) : h(App));
  Object.assign(api, {
    unmount: () => root.render(null),
    answer: (text) => void answer.resolve(text),
    rendered: () => rendered,
    /** How many there were, and what there is still once at most `most` are left. */
    async kept(most) {
      const { length } = refs;
      await untilCollected(() => (refs = refs.filter((r) => r.deref() !== undefined)).length <= most);
      return { of: length, kept: refs.length };
    },
  });
}
offer({
  set: (change) => void api.set(change),
  again: () => void api.again(),
  rendered: () => api.rendered(),
  scrollTo: (key) => void api.scrollTo(key),
  unmount: () => void api.unmount(),
  answer: (text) => void api.answer(text),
  word: (text) => void word.set(text),
  calls: () => [calls, (calls = 0)][0],
  chosen: (key) => (key === undefined ? chosen.peek() : void chosen.set(key)),
  severalChosen: () => severalChosen.peek(),
  store: (how, ...args) => void store[how](...args),
  rename: (index, name, more) => void store.update(index, (it) => ({ ...it, name, ...more })),
  kept: (most) => api.kept(most),
});
