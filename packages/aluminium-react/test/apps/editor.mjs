// The keyed editor: text fields in a keyed stack, each of a record.
import { createElement as h, memo, StrictMode, useEffect, useState } from 'react';
import { Page, run, TextInput, VStack } from '@able.online/aluminium-react';
import { log, offer } from './tools.mjs';

let state;
let set;
const Row = memo(({ record }) => {
  useEffect(() => {
    log.push(`+${record.id}`);
    return () => log.push(`-${record.id}`);
  }, [record.id]);
  return h(TextInput, {
    a11yLabel: record.name,
    text: record.text,
    onInput: (text) => set((all) => all.map((r) => (r.id === record.id ? { ...r, text } : r))),
  });
});
function Editor() {
  [state, set] = useState(() => ['a', 'b', 'c', 'd'].map((id) => ({ id, name: `Name ${id}`, text: `text ${id}` })));
  return h(Page, null, h(VStack, { gap: 0 }, state.map((r) => h(Row, { key: r.id, record: r }))));
}
const root = run({ title: 'Editor', width: 400, height: 400 }, h(StrictMode, null, h(Editor)));
offer({
  unmount: () => root.render(null),
  state: () => state,
  /** Show these records, in this order: `[id, text?]`, the text as it is if left out. */
  show: (next) => set((all) => next.map(([id, text]) => ({ id, name: `Name ${id}`, text: text ?? all.find((r) => r.id === id)?.text ?? `text ${id}` }))),
});
