// A version that draws whole only once: `strict` cannot go back to it.
import { run, Text, ui } from 'aluminium';

const world = globalThis as { starts?: number };

run({ title: 'Mixed' }, () => {
  const starts = (world.starts = (world.starts ?? 0) + 1);
  return ui.VStack(
    {},
    Text(() => {
      if (starts > 1) throw new Error('only once');
      return 'original title';
    }),
    Text(() => 'original body'),
  );
});
