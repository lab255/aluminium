// A list that is made anew round the same store, with the same functions: its
// rows go on following the signals that they read. For followed.json.
import { batch, Dyn, RowStore, run, signal, Text, ui } from 'aluminium';

const people = new RowStore(['Ada', 'Bea', 'Cy', 'Plain'].map((name) => ({ name })));
const word = signal('hi');
const turn = signal(0);
const said = signal('');
let calls = 0;
// Not in the list: with new functions every row is made again.
const key = ({ name }: { name: string }) => name;
const row = ({ name }: { name: string }) => {
  calls++;
  if (name === 'Plain') return { title: name };
  const now = word.get();
  return { title: `${now} ${name}`, accessory: () => ui.Button({ label: `${now} to ${name}`, onInvoke: () => said.set(`${now} to ${name}`) }) };
};

run({ title: 'Followed', width: 500, height: 700 }, () =>
  ui.VStack(
    {},
    Text(() => `said ${said.get()}`),
    ...Object.entries({
      'Make it anew': () => turn.set(turn.peek() + 1),
      'Next word': () => word.set(`${word.peek()}!`),
      // Its edits and the rows that follow go in one turn.
      'Make it anew and edit': () =>
        batch(() => {
          turn.set(turn.peek() + 1);
          people.remove(0);
          people.push({ name: 'Dan' });
          people.moveRow(1, 1, 0);
        }),
      Calls: () => {
        said.set(`${calls} calls`);
        calls = 0;
      },
    }).map(([label, onInvoke]) => ui.Button({ label, onInvoke })),
    Dyn(() => {
      turn.get();
      return ui.List({ label: 'People', height: 300, items: people, key, row });
    }),
  ),
);
