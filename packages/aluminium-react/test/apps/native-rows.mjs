// A list in a real window, or with `?table` a table, for test/native.mjs: a button in a row changes the
// row's text, so that the core asks for the button again, and counts for itself.
// Another hides the list, with something in its place, and shows it again.
import { Activity, createElement as h, useState } from 'react';
import { Button, List, run, Table, Text, VStack } from '@able.online/aluminium-react';

function Add({ item, add }) {
  const [own, setOwn] = useState(0);
  return h(Button, { label: `${item.id} ${item.count} ${own}`, onInvoke: () => (add(item.id), setOwn(own + 1)) });
}
function App() {
  const [items, setItems] = useState(['a', 'b', 'c'].map((id) => ({ id, count: 0 })));
  const add = (id) => setItems((now) => now.map((it) => (it.id === id ? { ...it, count: it.count + 1 } : it)));
  const [hides, setHides] = useState(false);
  const props = { label: 'Rows', buildRows: 'visible', grow: true, items, rowKey: (it) => it.id };
  const row = (it) => `row ${it.id}: ${it.count}`;
  const view = (item) => h(Add, { item, add });
  const list = new URL(import.meta.url).search.includes('table')
    ? h(Table, { ...props, columns: [{ id: 'row', title: 'Row', cell: row }, { id: 'add', title: 'Add', view }] })
    : h(List, { ...props, row, accessory: view });
  return h(
    VStack,
    { grow: true },
    h(Button, { label: hides ? 'show' : 'hide', onInvoke: () => setHides(!hides) }),
    hides && h(Text, null, 'in its place'),
    h(Activity, { mode: hides ? 'hidden' : 'visible' }, list),
  );
}
run({ title: 'Rows', width: 400, height: 300 }, h(App));
