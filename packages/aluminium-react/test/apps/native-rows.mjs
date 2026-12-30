// A list in a real window, for test/native.mjs: a button in a row changes the
// row's text, so that the core asks for the button again, and counts for itself.
import { createElement as h, useState } from 'react';
import { Button, List, run } from '@aluminium/react';

function Add({ item, add }) {
  const [own, setOwn] = useState(0);
  return h(Button, { label: `${item.id} ${item.count} ${own}`, onInvoke: () => (add(item.id), setOwn(own + 1)) });
}
function App() {
  const [items, setItems] = useState(['a', 'b', 'c'].map((id) => ({ id, count: 0 })));
  const add = (id) => setItems((now) => now.map((it) => (it.id === id ? { ...it, count: it.count + 1 } : it)));
  return h(List, { label: 'Rows', buildRows: 'visible', grow: true, items, rowKey: (it) => it.id, row: (it) => `row ${it.id}: ${it.count}`, accessory: (item) => h(Add, { item, add }) });
}
run({ title: 'Rows', width: 400, height: 300 }, h(App));
