// What stands on the line of an import is where it is on disk.
import { run, signal, Text, ui } from 'aluminium';
import { b } from './b.ts'; import { a } from './a.ts'; const near = signal('n'); const far = () => { throw Error('far'); };

run({ title: 'Columns' }, () =>
  ui.VStack({}, Text(() => `near ${near.get()} ${a}${b}`), ui.Button({ label: 'Type', onInvoke: () => near.set('typed') }), ui.Button({ label: 'Throw', onInvoke: far })));
