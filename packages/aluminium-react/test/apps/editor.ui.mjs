import { List, run, signal, ui } from 'aluminium';
import { offer } from './tools.mjs';

const make = (id, text = `text ${id}`) => ({ id, name: `Name ${id}`, text: signal(text) });
const rows = signal(['a', 'b', 'c', 'd'].map((id) => make(id)));
run({ title: 'Editor', width: 400, height: 400 }, () =>
  ui.Page({}, ui.VStack({ gap: 0 }, List(() => rows.get(), (r) => ui.TextInput({ a11yLabel: r.name, text: r.text }), (r) => r.id))));
offer({
  state: () => rows.peek().map(({ id, name, text }) => ({ id, name, text: text.peek() })),
  show: (next) => rows.set(next.map(([id, text]) => {
    const old = rows.peek().find((r) => r.id === id) ?? make(id);
    if (text !== undefined) old.text.set(text);
    return old;
  })),
});
