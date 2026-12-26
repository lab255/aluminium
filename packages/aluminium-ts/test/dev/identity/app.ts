// Which signal of a new version is which of the one before.
import { run, signal, Text, ui } from 'aluminium';
import type { Signal } from 'aluminium';

const drafts: Record<string, Signal<string>> = {};
/** A helper: its line is that of every field it makes. */
function field(name: string, first = '') {
  const draft = signal(first);
  drafts[name] = draft;
  return ui.TextInput({ placeholder: name, text: draft });
}
const deep = (n: number, name: string): unknown => (n > 0 ? [deep(n - 1, name)] : field(name));

const [left, right] = [signal('l'), signal('r')];
// Not just `=> signal(…)`: Bun leaves a function that ends in a call out of the stack.
const keyed = (id: string) => (drafts[id] = signal('', { reload: { key: `draft/${id}` } }));
const people = ['Cid', 'Dee'].map((id) => ({ id, draft: keyed(id) }));
const always = signal(1, { reload: 'reset' });
const plain = signal(1, { reload: 'auto' });
const counted = signal(1, { reload: { key: 'counted' } });
const loop: Signal<string>[] = [];
for (const x of ['x', 'y', 'z']) loop.push(signal(x));
// module

run({ title: 'Identity' }, () => {
  const rows = [
    field('Ada'),
    field('Bob'),
  ];
  // root
  return ui.VStack(
    {},
    ...rows,
    ...people.map(({ id, draft }) => ui.TextInput({ placeholder: id, text: draft })),
    Text(() => `sides ${left.get()} ${right.get()}`),
    Text(() => `loop ${loop.map((s) => s.get()).join('')}`),
    Text(() => `numbers ${always.get()} ${plain.get()} ${counted.get()}`),
    ui.Button({ label: 'Change', onInvoke: () => { left.set('L'); right.set('R'); always.set(2); plain.set(2); counted.set(2); } }),
    ui.Button({ label: 'Loop', onInvoke: () => loop[1].set('Y') }),
  );
});
