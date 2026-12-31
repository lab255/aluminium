// What a change and a node cost: the same small app with React and with
// signals, `cost.mjs?with=react` or `ui`. For test/cost.mjs.
import { __coverage, run, signal, Show, ui } from 'aluminium';
import { collected, offer, params } from './tools.mjs';

const COPIES = 200;
const EVENTS = 150;
let heard = 0;
const took = [];
__coverage.watchEvents((events) => {
  if (events.length > 0) heard = performance.now();
  return events;
});
__coverage.watchSent(() => {
  if (heard > 0) took.push(performance.now() - heard);
  heard = 0;
  return undefined;
});

let show;
if (params.get('with') === 'react') {
  const { createElement: h, useState } = await import('react');
  const { Button, Page, run, Text, TextInput, VStack } = await import('@able.online/aluminium-react');
  function One({ at }) {
    const [n, setN] = useState(0);
    const [text, setText] = useState('text');
    return h(VStack, null, h(Text, null, `${at}: ${n}`), h(Button, { label: `+${at}`, onInvoke: () => setN(n + 1) }), h(TextInput, { text, onInput: setText }));
  }
  function App() {
    const [there, setThere] = useState(false);
    show = setThere;
    return h(Page, null, h(One, { at: 0 }), there && h(VStack, null, Array.from({ length: COPIES }, (_, i) => h(One, { key: i, at: i + 1 }))));
  }
  run({ title: 'Cost' }, h(App));
} else {
  const One = (at) => {
    const n = signal(0);
    return ui.VStack({}, ui.Text({ text: () => `${at}: ${n.get()}` }), ui.Button({ label: `+${at}`, onInvoke: () => n.set(n.get() + 1) }), ui.TextInput({ text: signal('text') }));
  };
  const there = signal(false);
  show = (v) => there.set(v);
  run({ title: 'Cost' }, () => ui.Page({}, One(0), Show(() => there.get(), () => ui.VStack({}, ...Array.from({ length: COPIES }, (_, i) => One(i + 1))))));
}
offer({
  show: (v) => void show(v),
  copies: () => COPIES,
  events: () => EVENTS,
  took: () => took.splice(0),
  heap: () => collected(),
});
