// The scenes of the traces and lifetimes: `lab.mjs?scene=<name>`.
import * as React from 'react';
import * as ui from '@aluminium/react';
import { collected, log, offer, params } from './tools.mjs';

const { createElement: h, Component, StrictMode, Suspense, startTransition, use, useEffect, useRef, useState } = React;
const { flushSync, run, showAlert } = ui;
const keyed = params.has('keyed');
const api = {};
const later = () => {
  const made = Promise.withResolvers();
  made.promise.catch(() => {});
  return made;
};
/** An effect that says when it starts and ends. */
const useLog = (name) => useEffect(() => {
  log.push(`+${name}`);
  return () => log.push(`-${name}`);
}, [name]);

class Boundary extends Component {
  state = { error: null };
  static getDerivedStateFromError = (error) => ({ error });
  render() {
    return this.state.error ? h(ui.Text, null, `caught: ${this.state.error.message}`) : this.props.children;
  }
}

const scenes = {
  // R1: React's keys are text.
  key() {
    const [record, setRecord] = useState(42);
    api.show = (next) => setRecord(next);
    return h(React.Fragment, null, [h(ui.Button, { key: record, label: 'Do', onInvoke: () => log.push(`${typeof record} ${record}`) })]);
  },
  // R2: another record in the same component, with and without a key.
  reuse() {
    const [models, setModels] = useState({ a: 'text a', b: 'text b' });
    const [id, setId] = useState('a');
    api.show = setId;
    api.state = () => models;
    return h(Record, { key: keyed ? id : undefined, id, text: models[id], save: (text) => {
      log.push(`save ${id}: ${text}`);
      setModels((m) => ({ ...m, [id]: text }));
    } });
  },
  // Each record has choices of its own.
  choices() {
    const [id, setId] = useState('a');
    const [chosen, setChosen] = useState({ a: 0, b: 0, c: 0 });
    api.show = setId;
    return h(ui.Page, null, h(ui.Text, null, `record ${id}`),
      h(ui.Select, { key: keyed ? id : undefined, a11yLabel: 'Choice', items: ['one', 'two', 'three'].map((n) => `${id} ${n}`), selected: chosen[id], onSelect(i) {
        log.push(`${id} ${i}`);
        setChosen((all) => ({ ...all, [id]: i }));
      } }));
  },
  // R4: the answer to a question comes back when another record is shown.
  confirm() {
    const [id, setId] = useState('a');
    api.show = setId;
    return h(Asks, { key: keyed ? id : undefined, id });
  },
  // R3: work of an older edit ends after a later edit was taken.
  stale() {
    const [text, setText] = useState('');
    api.finish = (t) => setText(t);
    return h(ui.TextInput, { a11yLabel: 'Field', text, onInput: setText });
  },
  // R5: two records in one window, all kinds of change in one turn.
  mixed() {
    const [s, set] = useState({ a: 0, b: 0, size: 0, extra: true, order: ['x', 'y', 'z'] });
    api.state = () => s;
    api.turns = async (n) => {
      for (let i = 0; i < n; i++) {
        api.turn();
        await null; // a batch of its own
        await null;
        await null;
      }
    };
    api.turn = (more) => set((s) => ({ ...s, a: s.a + 1, b: s.b + 1, size: (s.size + 1) % 3, extra: !s.extra, order: [s.order[2], `n${s.a}`, s.order[0]], ...more }));
    return h(ui.Page, null,
      h(ui.Text, { role: s.a % 2 ? 'title2' : undefined }, 'a is ', s.a),
      h(ui.Select, { a11yLabel: 'Size', items: ['S', 'M', 'L'], selected: s.size, onSelect: (size) => set((s) => ({ ...s, size })) }),
      s.extra ? h(ui.VStack, { key: 'extra' }, h(ui.Text, null, 'extra'), h(ui.Checkbox, { label: 'free', defaultChecked: true })) : h(ui.Text, { key: 'none' }, 'none'),
      h(ui.VStack, null, s.order.map((id) => h(ui.TextInput, { key: id, a11yLabel: id, defaultText: `of ${id}` }))),
      h(ui.Button, { label: '+a', onInvoke: () => set((s) => ({ ...s, a: s.a + 1 })) }),
      h(ui.Button, { label: '+b', onInvoke: () => set((s) => ({ ...s, b: s.b + 1 })), buttonStyle: s.a % 2 ? 'prominent' : undefined }),
      h(ui.Text, null, 'b is ', s.b));
  },
  // R7: a button that takes itself away.
  self() {
    const [there, setThere] = useState(true);
    return there ? h(ui.Button, { label: 'Once', onInvoke: () => (log.push('call'), setThere(false)) }) : null;
  },
  // R8: renders that only make new closures.
  closures() {
    const [n, setN] = useState(0);
    api.renders = (count) => {
      for (let i = 0; i < count; i++) step(setN);
    };
    return h(ui.Button, { label: 'Which', onInvoke: () => log.push(`render ${n}`) });
  },
  // A window whose effects are to end when it does.
  effects() {
    useLog('app');
    return h(Pane, { name: 'inner' });
  },
  // What is shown is hidden while something in it waits, bare text too.
  suspense() {
    const [wait, setWait] = useState(null);
    const [on, setOn] = useState(true);
    const waiting = useRef(null);
    api.suspend = () => ((waiting.current = later()), setWait(waiting.current.promise));
    api.resolve = (text) => waiting.current.resolve(text);
    api.leave = () => setOn(false);
    return on && h(ui.Page, null, h(ui.Text, null, 'outside'),
      h(Suspense, { fallback: h(ui.Text, null, 'waiting…') },
        'bare',
        h(ui.Text, null, 'words ', h(Words, { of: wait })),
        h(ui.Field, { label: 'Named' }, h(ui.TextInput, { a11yLabel: 'Draft', defaultText: 'draft' }))));
  },
  boundary() {
    const [bad, setBad] = useState(false);
    api.fail = () => setBad(true);
    return h(ui.Page, null, h(ui.Text, null, 'outside'), h(Boundary, null, h(Pane, { name: 'in' }), h(Fails, { bad })));
  },
  // A child or prop that the core would not take.
  invalid() {
    const [what, setWhat] = useState(null);
    api.show = setWhat;
    return h(ui.Page, null, h(ui.Text, null, 'outside'), h(Boundary, null, h(ui.Inset, null, h(ui.Text, null, 'one'), what === 'second' && h(ui.Text, null, 'two')),
      h(ui.Select, { a11yLabel: 'Size', items: ['S'], selected: what === 'fraction' ? 0.5 : 0 }),
      what === 'child' && h(ui.Button, { label: 'x' }, h(ui.Text, null, 'in a button')),
      what === 'prop' && h(ui.Button, { label: 'x', onClick: () => {} }),
      what === 'text' && h(ui.Slider, null, 'text'),
      what === 'slot' && h(ui.StatusBar, { middle: 'x' }),
      what === 'commit' && h(ui.VStack, null, h(ui.Text, null, 'made'), h(ui.VStack, null, h(ui.Text, null, 'made too')), h(ui.Button, { label: turnsBad() }))));
  },
  // The slots of a kind with several, by name.
  slots() {
    const [n, setN] = useState(0);
    api.next = () => setN(n + 1);
    return h(ui.StatusBar, {
      leading: h(React.Fragment, null, h(ui.Text, null, `left ${n}`), n === 1 && h(ui.Text, null, 'more')),
      trailing: n !== 2 && h(ui.Text, null, `right ${n}`),
    });
  },
  // Results by a transition, which a newer edit overtakes.
  search() {
    const [text, setText] = useState('');
    const [query, setQuery] = useState('');
    api.answer = (q, found) => answers.get(q).resolve(found);
    api.asked = () => [...answers.keys()];
    return h(ui.Page, null,
      h(ui.TextInput, { a11yLabel: 'Search', text, onInput: (t) => (setText(t), startTransition(() => setQuery(t))) }),
      h(ui.Button, { label: 'Other', onInvoke: () => setText('from the app') }),
      h(Suspense, { fallback: 'first' }, h(Results, { query })));
  },
  // Text that is taken, refused, or made another while it is typed.
  field() {
    const [text, setText] = useState('start');
    const [way, setWay] = useState('takes');
    const [order, setOrder] = useState(['Field', 'Other']);
    const ref = useRef(null);
    api.way = setWay;
    api.write = setText;
    api.state = () => text;
    api.order = setOrder;
    api.focus = () => ref.current.focus();
    api.block = (ms) => (blocks = ms);
    const change = { takes: (t) => t, refuses: () => text, upper: (t) => t.toUpperCase(), limits: (t) => t.slice(0, 6) }[way];
    return h(ui.Page, null, order.map((name) => name === 'Field'
      ? h(ui.TextInput, { key: name, ref, a11yLabel: name, text, onInput(t) {
        log.push(t);
        if (blocks) Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, blocks);
        if (way === 'transition') startTransition(() => setText(t));
        else setText(change(t));
      } })
      : h(ui.TextInput, { key: name, a11yLabel: name, defaultText: name })), h(ui.Text, null, 'state: ', text));
  },
  // What React 19.3 has besides: `Activity`, `ViewTransition`, a ref of a fragment.
  newer() {
    const [n, setN] = useState(0);
    const ref = useRef(null);
    api.next = () => startTransition(() => setN((n) => n + 1));
    const what = params.get('what');
    const inside = h(ui.Text, { key: params.has('swap') ? n : 'one' }, `inside ${n}`);
    return h(ui.Page, null, h(ui.Text, null, 'outside'),
      what === 'activity' && h(React.Activity, { mode: n % 2 ? 'hidden' : 'visible' }, inside, h(Pane, { name: 'in' })),
      what === 'view' && h(React.ViewTransition, null, inside),
      what === 'fragment' && h(React.Fragment, { ref }, inside));
  },
  // Nothing says what it is for: the user's part of it is left alone.
  many() {
    const [n, setN] = useState(0);
    api.next = () => setN((n) => n + 1);
    return h(ui.VStack, null, Array.from({ length: +(params.get('rows') ?? 400) }, (_, i) => h(ui.Text, { key: `${n} ${i}` }, `${n} ${i}`)));
  },
};
let blocks = 0;

/** Each is a render of its own. */
const step = (setN) => flushSync(() => setN((n) => n + 1));

function Record({ id, text, save }) {
  const [draft, setDraft] = useState(text);
  const shown = params.has('draft') ? draft : text;
  return h(ui.Page, null, h(ui.Text, null, `record ${id}`),
    h(ui.TextInput, { a11yLabel: 'Field', text: shown, onInput: params.has('draft') ? setDraft : save }),
    h(ui.Button, { label: 'Save', onInvoke: () => save(shown) }));
}
function Asks({ id }) {
  const [gone, setGone] = useState(false);
  return h(ui.Page, null, h(ui.Text, null, `record ${id}${gone ? ' deleted' : ''}`),
    h(ui.Button, { label: 'Delete', async onInvoke() {
      if ((await showAlert({ title: 'Sure?', behavior: 'nonBlocking', buttons: [{ title: 'Yes' }] })) !== 0) return;
      log.push(`delete ${id}`);
      setGone(true);
    } }));
}
function Words({ of }) {
  return of === null ? 'now' : use(of);
}
function Pane({ name }) {
  useLog(name);
  return h(ui.Text, null, `pane ${name}`);
}
function Fails({ bad }) {
  if (bad) throw new Error('from render');
  return null;
}
/** A label that converts while React renders, and not when it is written. */
const turnsBad = () => {
  let n = 0;
  return { toString() {
    if (n++ > 0) throw new Error('at the commit');
    return 'fine';
  } };
};
const answers = new Map();
function Results({ query }) {
  if (query === '') return h(ui.Text, null, 'nothing asked');
  if (!answers.has(query)) answers.set(query, later());
  return h(ui.Text, null, `found ${use(answers.get(query).promise)}`);
}

const scene = params.get('scene');
const root = run({ title: scene, width: 500, height: 600 }, h(StrictMode, null, h(scenes[scene])));
if (params.has('second')) {
  // R6: a second window, declared at the start as the binding asks.
  function Second() {
    const [n, setN] = useState(0);
    useLog('second');
    api.late = () => setN((n) => n + 1);
    return h(ui.Page, null, h(Pane, { name: 'in second' }), h(ui.Button, { label: 'In second', onInvoke: () => (log.push('call'), setN(n + 1)) }));
  }
  run({ title: 'Second', width: 200, height: 200 }, h(StrictMode, null, h(Second)));
}
offer({
  unmount: () => root.render(null),
  heap: collected,
  ...Object.fromEntries(['show', 'state', 'finish', 'turn', 'turns', 'renders', 'suspend', 'resolve', 'leave', 'fail', 'next', 'answer', 'asked', 'way', 'write', 'order', 'focus', 'block', 'late'].map((name) => [name, (...args) => api[name](...args)])),
});
