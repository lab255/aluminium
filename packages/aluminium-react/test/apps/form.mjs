// The form: four controls, each once taking what the user does, once refusing it,
// once changing it, once controlled with no handler, and once left to itself.
import { createElement as h, StrictMode, useState } from 'react';
import * as ui from '@able.online/aluminium-react';
import { offer } from './tools.mjs';

const CONTROLS = {
  Checkbox: { value: 'checked', on: 'onToggle', first: true, more: (name) => ({ label: name }), change: () => true },
  Switch: { value: 'on', on: 'onToggle', first: true, more: () => ({}), change: () => true },
  Select: { value: 'selected', on: 'onSelect', first: 1, more: () => ({ items: ['one', 'two', 'three'] }), change: () => 0 },
  Slider: { value: 'value', on: 'onChange', first: 30, more: () => ({ min: 0, max: 100 }), change: (v) => Math.min(v, 50) },
};
const WAYS = ['takes', 'refuses', 'changes', 'fixed', 'free'];
const state = {};
let again;

function Control({ kind, way }) {
  const c = CONTROLS[kind];
  const name = `${kind} ${way}`;
  const [value, setValue] = useState(c.first);
  state[name] = value;
  const props = { a11yLabel: name, ...c.more(name) };
  if (way === 'free') return h(ui[kind], { ...props, [`default${c.value[0].toUpperCase()}${c.value.slice(1)}`]: c.first, [c.on]: (v) => (state[name] = v) });
  if (way !== 'fixed') props[c.on] = (v) => way !== 'refuses' && setValue(way === 'takes' ? v : c.change(v));
  return h(ui[kind], { ...props, [c.value]: value });
}
function Form() {
  const [turn, setTurn] = useState(0);
  again = () => setTurn((n) => n + 1);
  return h(ui.Page, null, h(ui.Text, null, 'Turn ', turn), Object.keys(CONTROLS).map((kind) => WAYS.map((way) => h(Control, { key: `${kind} ${way}`, kind, way }))));
}
const root = ui.run({ title: 'Form', width: 500, height: 900 }, h(StrictMode, null, h(Form)));
offer({ unmount: () => root.render(null), state: () => ({ ...state }), again: () => again() });
