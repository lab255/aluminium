import { run, signal, ui } from 'aluminium';
import { offer } from './tools.mjs';

const CONTROLS = {
  Checkbox: { value: 'checked', on: 'onToggle', first: true, more: (name) => ({ label: name }), change: () => true },
  Switch: { value: 'on', on: 'onToggle', first: true, more: () => ({}), change: () => true },
  Select: { value: 'selected', on: 'onSelect', first: 1, more: () => ({ items: ['one', 'two', 'three'] }), change: () => 0 },
  Slider: { value: 'value', on: 'onChange', first: 30, more: () => ({ min: 0, max: 100 }), change: (v) => Math.min(v, 50) },
};
const state = {};
const turn = signal(0);
run({ title: 'Form', width: 500, height: 900 }, () =>
  ui.Page({}, ui.Text({ text: () => `Turn ${turn.get()}` }), ...Object.entries(CONTROLS).flatMap(([kind, c]) =>
    ['takes', 'refuses', 'changes', 'fixed', 'free'].map((way) => {
      const name = `${kind} ${way}`;
      const now = (state[name] = signal(c.first));
      // The binding writes the user's value into the signal; the handler puts right what is not taken.
      const answer = { refuses: () => now.set(c.first), fixed: () => now.set(c.first), changes: (v) => now.set(c.change(v)) }[way];
      return ui[kind]({ a11yLabel: name, ...c.more(name), [c.value]: now, ...(answer && { [c.on]: answer }) });
    }))));
offer({
  state: () => Object.fromEntries(Object.entries(state).map(([name, s]) => [name, s.peek()])),
  again: () => turn.set(turn.peek() + 1),
});
