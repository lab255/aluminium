// Which signals keep their value over a reload.
import { computed, run, signal, Text, ui } from 'aluminium';

class Thing {
  name: string;
  constructor(name: string) {
    this.name = name;
  }
}

const count = signal(0);
const name = signal('');
const items = signal([{ id: 1, at: new Date(0) }]);
const both = signal<unknown>(null);
const chosen = signal<{ id: number } | null>(null);
const thing = signal(new Thing('a'));
const sizes = signal({ a: 1, b: 2 });
const [first, second] = ['1', '2'].map((x) => signal(x));
const doubled = computed(() => count.get() * 2);

// here

const change = () => {
  count.set(7);
  items.set([...items.get(), { id: 2, at: new Date(5) }]);
  both.set(items.get());
  chosen.set(items.get()[1]);
  thing.set(new Thing('b'));
  sizes.set({ a: 3, b: 4 });
  second.set('two');
};

run({ title: 'Signals' }, () => {
  const local = signal(0);
  const seen = signal('');
  return ui.VStack(
    {},
    Text(() => `count ${count.get()} ${doubled.get()}`),
    ui.TextInput({ placeholder: 'Bound', text: name }),
    Text(() => `items ${items.get().map((i) => `${i.id}@${i.at.getTime()}`)} ${chosen.get()?.id} ${chosen.get() === items.get()[1]} ${both.get() === items.get()}`),
    Text(() => `thing ${thing.get().name} ${thing.get() instanceof Thing}`),
    Text(() => `sizes ${JSON.stringify(sizes.get())}`),
    Text(() => `each ${first.get()} ${second.get()}`),
    Text(() => `local ${local.get()}`),
    ui.Button({ label: 'Change', onInvoke: change }),
    Text(() => `seen ${seen.get()}`),
    ui.Button({ label: 'Look', onInvoke: () => seen.set(`${JSON.stringify(sizes.get())} ${items.get()[0].id}@${items.get()[0].at.getTime()}`) }),
    ui.Button({ label: 'Local', onInvoke: () => local.set(5) }),
  );
});
