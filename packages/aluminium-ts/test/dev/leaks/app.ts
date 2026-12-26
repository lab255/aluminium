// A little of everything, reloaded many times: nothing of it piles up.
import * as aluminium from 'aluminium';
import { Dyn, effect, List, keep, onReload, run, showAlert, showDialog, showToast, signal, Text, ui } from 'aluminium';

const version = 'one';
const held = (aluminium as unknown as { __coverage: { held(): object } }).__coverage.held;
const shown = signal('');
const items = signal([1, 2, 3]);
const grid = keep('grid', () => ui.CellGrid.handle(), { bind: () => () => {} });
keep(`of ${version}`, () => ({}), { dispose: () => {} });
onReload(() => {});
effect(() => void items.get());
setInterval(() => {}, 5);

run({
  title: 'Leaks',
  commands: { groups: [{ group: { title: 'Things' }, items: [{ id: 'say', title: 'Say', onInvoke: () => {} }] }] },
  toolbar: () => [{ search: shown, prompt: 'Find' }],
}, () =>
  ui.VStack(
    {},
    ui.Text({ text: shown }),
    Dyn(() => Text(`${version} ${items.get().length}`)),
    List(() => items.get(), (i) => Text(`${version} item ${i}`), (i) => i),
    ui.Table({
      items: () => items.get().map((id) => ({ id })),
      key: (r: { id: number }) => r.id,
      columns: [{ id: 'id', title: 'Id', cell: (r: { id: number }) => String(r.id) }],
    }),
    ui.CellGrid({ handle: grid }),
    ui.Button({ label: 'Ask', onInvoke: () => void showAlert({ title: 'Sure?', buttons: ['Yes'] }) }),
    ui.Button({ label: 'Dialog', onInvoke: () => void showDialog({ title: 'Edit', content: () => Text('in it') }) }),
    ui.Button({ label: 'Toast', onInvoke: () => void showToast({ title: 'Done', action: { label: 'Undo', onInvoke: () => {} } }) }),
    ui.Button({ label: 'Held', onInvoke: () => shown.set(JSON.stringify(held())) }),
  ));
