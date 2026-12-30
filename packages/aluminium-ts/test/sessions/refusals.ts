// The core refuses an op at a chosen place of a turn that changes a bit of
// everything, for refusals.mjs and refusals.json. What it lost comes with the
// next batch: the screen is what the app's state says, and what the app asked
// for once (an alert, a toast, the keyboard) happens once.
import * as aluminium from 'aluminium';
import { batch, createHandle, Dyn, RowStore, run, showAlert, showToast, signal, ui, useWindow, type WindowHandle } from 'aluminium';

const refused = { RemoveNode: { id: 987654321 } };
/** Where the next batches have an op that the core refuses, or none. */
const places: number[] = [];
(aluminium as any).__coverage.watchSent((json: string) => {
  if (places.length === 0) return undefined;
  const ops = JSON.parse(json);
  ops.splice(places.shift()!, 0, refused);
  return JSON.stringify(ops);
});

let turn = 0;
const n = signal(0);
const names = signal(['ada', 'bea', 'cyd']);
const store = new RowStore([{ id: 'one' }, { id: 'two' }]);
const chosen = signal<string[]>(['one']);
const on = signal(false);
const size = signal(0);
const text = signal('typed');
const answers = signal('');
const fields = [createHandle(), createHandle()];
let window: WindowHandle;

function change(): void {
  turn++;
  batch(() => {
    n.set(turn);
    // Moved, one gone and one new.
    names.update(([first, , ...rest]) => [...rest, first, `new ${turn}`]);
    store.push({ id: `row ${turn}` });
    store.update(0, ({ id }) => ({ id }));
    if (turn % 2 === 0) store.remove(1);
    chosen.set([`row ${turn}`]);
    on.set(turn % 2 === 1);
    size.set(turn % 3);
    text.set(`text ${turn}`);
  });
  fields[turn % 2].focus();
}

/** A turn whose batch is refused at `place`, and as many repairs as `again` says. */
const go = (place: number, again: number[] = []) => {
  places.push(place, ...again);
  change();
};
(globalThis as any).refusals = go;

let place = 0;
run({ title: 'Refusals', width: 500, height: 900 }, () => {
  window = useWindow();
  const button = (label: string, onInvoke: () => void) => ui.Button({ label, onInvoke });
  return ui.Page(
    {},
    button('Accepted', change),
    button('Next place', () => go(place++)),
    button('Same place', () => go(place)),
    button('Its repair too', () => go(place, [place++])),
    button('With an alert', () => {
      go(2);
      const number = turn;
      void showAlert({ title: `Alert ${number}`, window, buttons: [{ title: 'Yes' }, { title: 'No' }] }).then((a) => answers.update((all) => `${all} ${number}:${a}`));
      showToast({ window, message: `Toast ${number}` });
    }),
    button('No alert', () => {
      // The alert is refused itself: nobody can answer it.
      (aluminium as any).__coverage.watchSent((json: string) => json.replace(/"window":\d+,"options"/, '"window":77,"options"'));
      void showAlert({ title: 'Never', window }).then((a) => answers.update((all) => `${all} never:${a}`));
    }),
    ui.Text({ text: () => `turn ${n.get()}` }),
    ui.Text({ text: () => `answers${answers.get()}` }),
    Dyn(() => ui.VStack({}, ...names.get().map((name) => ui.TextInput({ key: name, a11yLabel: name, text: name })))),
    ui.List({ label: 'Rows', items: store, key: (r) => r.id, row: (r) => `${r.id}/${turn}`, multiSelection: chosen, height: 200 }),
    ui.Checkbox({ label: 'On', checked: on }),
    ui.Select({ a11yLabel: 'Size', items: ['S', 'M', 'L'], selected: size }),
    ui.TextInput({ a11yLabel: 'Even', text, handle: fields[0] }),
    ui.TextInput({ a11yLabel: 'Odd', handle: fields[1] }),
    ui.Text({ text: () => `state ${on.get()} ${size.get()} ${text.get()} ${chosen.get().join(' ')}` }),
  );
});
