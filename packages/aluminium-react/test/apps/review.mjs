// The apps of the review of the experiment (RX-0).
import { createElement as h, StrictMode, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Button, flushSync, run, Text, TextInput, VStack } from '@able.online/aluminium-react';
import { log, offer, params } from './tools.mjs';

const api = {};
function Rows() {
  const [epoch, setEpoch] = useState(0);
  const [counts, setCounts] = useState({});
  const ref = useRef(null);
  const order = epoch ? ['d', 'x', 'a', 'b'] : ['a', 'b', 'c', 'd'];
  api.turn = () => setEpoch(1);
  api.state = () => ({ epoch, counts, order });
  useLayoutEffect(() => {
    if (epoch && params.has('focus')) ref.current.focus();
  }, [epoch]);
  return h(VStack, null,
    order.map((k) => h(Button, {
      key: k,
      label: k + (counts[k] || 0),
      onInvoke() {
        log.push(k);
        setCounts((old) => ({ ...old, [k]: (old[k] || 0) + 1 }));
      },
    })),
    h(Text, { text: `epoch-${epoch}` }),
    h(TextInput, { a11yLabel: 'draft', defaultText: 'mine', ref }));
}
/** Its render of the first letter takes a while, and the user types on. */
function Slow() {
  const [s, set] = useState('');
  const blocks = useRef(false);
  api.state = () => s;
  if (blocks.current) {
    blocks.current = false;
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 300);
  }
  return h(TextInput, {
    a11yLabel: 'slow',
    text: s,
    onInput(v) {
      log.push(v);
      if (v === 'a') blocks.current = true;
      set(v.toUpperCase());
    },
  });
}
function Second() {
  const [on, setOn] = useState(true);
  useEffect(() => {
    log.push('+window');
    return () => log.push('-window');
  }, []);
  return on ? h(Leaf, { off: () => setOn(false) }) : null;
}
function Leaf({ off }) {
  useEffect(() => {
    log.push('+leaf');
    return () => log.push('-leaf');
  }, []);
  return h(Button, { label: 'dismiss', onInvoke() {
    log.push('dismiss');
    off();
  } });
}
function Late() {
  useEffect(() => {
    log.push('+late');
    return () => log.push('-late');
  }, []);
  return null;
}
/** A node that is replaced a thousand times beside one that lives on. */
function Churn() {
  const [n, set] = useState(0);
  const [calls, count] = useState(0);
  api.churn = (times) => {
    for (let i = 0; i < times; i++) flushSync(() => set((n) => n + 1));
  };
  return [h(Button, { key: n, label: `generation ${n}`, onInvoke: () => set(n + 1) }), h(Button, { key: 'live', label: `live ${calls}`, onInvoke: () => count(calls + 1) })];
}

const what = params.has('slow') ? Slow : params.has('churn') ? Churn : Rows;
const root = run({ title: 'first', width: 400, height: 600 }, h(StrictMode, null, h(what)));
const second = params.has('two') ? run({ title: 'second', width: 300, height: 200 }, h(StrictMode, null, h(Second))) : null;
offer({
  unmount: () => root.render(null),
  lateRender: () => second.render(h(StrictMode, null, h(Late))),
  turn: () => api.turn(),
  state: () => api.state(),
  churn: (n) => api.churn(n),
});
