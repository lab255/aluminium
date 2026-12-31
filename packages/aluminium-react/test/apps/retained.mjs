// The app keeps the root of a window that closes.
import { createElement as h, useEffect, useRef } from 'react';
import { run, Text, TextInput } from '@able.online/aluminium-react';
import { collected, offer } from './tools.mjs';

run({ title: 'first' }, h(Text, null, 'first'));
let model = { name: 'second' };
const weak = new WeakRef(model);
/** Its field has the keyboard, and its handler the model. */
function Leaf({ model }) {
  const ref = useRef(null);
  useEffect(() => ref.current.focus(), []);
  return [h(Text, { key: 'text' }, model.name), h(TextInput, { key: 'field', ref, a11yLabel: 'Field', onInput: () => model.name })];
}
const root = run({ title: 'second' }, h(Leaf, { model }));
model = null;
offer({
  async alive() {
    await new Promise((done) => setTimeout(done, 20));
    collected();
    return { reachable: weak.deref() !== undefined, kept: Object.keys(root).filter((name) => typeof root[name] === 'object' && root[name] !== null) };
  },
  lateRender: () => root.render(h(Leaf, { model: { name: 'late' } })),
});
