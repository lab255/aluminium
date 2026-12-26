// A version that starts only once: `strict` cannot go back to it.
import { run, signal, Text, ui } from 'aluminium';

const world = globalThis as { starts?: number };
const text = signal('v0');

run({ title: 'Restore' }, () => {
  world.starts = (world.starts ?? 0) + 1;
  if (world.starts === 3) throw new Error('only once');
  return ui.VStack({}, Text(() => text.get()));
});
