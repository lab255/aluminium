// A `Sidebar` with the props that the test gives it. `?signals`: its items and
// footer are signals.
import { createElement as h, StrictMode, useState } from 'react';
import { signal } from '@able.online/aluminium';
import { flushSync, run, Sidebar } from '@able.online/aluminium-react';
import { log, offer, params } from './tools.mjs';

let given = JSON.parse(params.get('props'));
const lists = { items: signal(given.items), footer: signal(given.footer ?? []) };
let rendered = 0;
let set;
function App() {
  const [p, setP] = useState(given);
  set = (change) => flushSync(() => setP((given = { ...given, ...change })));
  rendered++;
  const { handler, ...props } = p;
  if (params.has('signals')) Object.assign(props, lists);
  if (handler) {
    props.onSelect = (key) => {
      log.push(`select ${key}`);
      if (handler === 'takes') set({ selected: key });
    };
  }
  return h(Sidebar, props);
}
offer({ set: (change) => void set(change), list: (name, value) => void lists[name].set(value), rendered: () => rendered });
run({ title: 'Sidebar', width: 300, height: 500 }, params.has('strict') ? h(StrictMode, null, h(App)) : h(App));
