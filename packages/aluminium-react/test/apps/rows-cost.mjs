// What the cells on screen cost, and scrolling: the same list with React and
// with signals, `rows-cost.mjs?with=react` or `ui`. For test/rows-cost.mjs.
import { __coverage, run, signal, ui } from '@able.online/aluminium';
import { offer, params } from './tools.mjs';

const items = Array.from({ length: 10_000 }, (_, id) => ({ id, name: `Row ${id}` }));
let heard = 0;
let spent = 0;
__coverage.watchEvents((events) => {
  if (events.length > 0 && heard === 0) heard = performance.now();
  return events;
});
// A step may take several batches: it ends with the last of them.
__coverage.watchSent(() => {
  if (heard > 0) spent = performance.now() - heard;
  return undefined;
});
let again;
if (params.get('with') === 'react') {
  const { createElement: h, useState } = await import('react');
  const { Button, HStack, List, Page, run, Text } = await import('@able.online/aluminium-react');
  function Actions({ item }) {
    const [n, setN] = useState(0);
    return h(HStack, null, h(Text, null, `${n} of ${item.id}`), h(Button, { label: `+${item.id}`, onInvoke: () => setN(n + 1) }));
  }
  const rowKey = (it) => it.id;
  const row = (it) => ({ title: it.name });
  const accessory = (it) => h(Actions, { item: it });
  function App() {
    const [n, setN] = useState(0);
    again = () => setN((n) => n + 1);
    return h(Page, null, h(Text, null, `render ${n}`), h(List, { label: 'Rows', height: 840, items, rowKey, row, accessory, buildRows: 'visible' }));
  }
  run({ title: 'Rows', height: 1000 }, h(App));
} else {
  const n = signal(0);
  again = () => n.set(n.get() + 1);
  const Actions = (item) => {
    const n = signal(0);
    return ui.HStack({}, ui.Text({ text: () => `${n.get()} of ${item.id}` }), ui.Button({ label: `+${item.id}`, onInvoke: () => n.set(n.get() + 1) }));
  };
  run({ title: 'Rows', height: 1000 }, () =>
    ui.Page({}, ui.Text({ text: () => `render ${n.get()}` }), ui.List({ label: 'Rows', height: 840, items, key: (it) => it.id, row: (it) => ({ title: it.name, accessory: () => Actions(it) }), buildRows: 'visible' })));
}
offer({
  again: () => void again(),
  took: () => {
    const was = spent;
    heard = spent = 0;
    return was;
  },
});
