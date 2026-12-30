// Forms for the current person, each in a widget with a record: an editor in the
// row of a list or a table, or below a sidebar. For refusals.mjs, which has the
// user write while the widget is stale, and the app go on to the next person.
import * as aluminium from 'aluminium';
import { Checkbox, run, signal, TextInput, ui } from 'aluminium';

// The types of Node are not here.
const { process, URL } = globalThis as any;
const { existsSync } = process.getBuiltinModule('node:fs');
const { workerData } = process.getBuiltinModule('node:worker_threads');

type Person = 'A' | 'B';
/** What the editor is: bound to a signal, to nothing, or a component of `ui` that is given a signal. */
const kinds = ['bound', 'free', 'ui'] as const;
const { where, act, gate } = Object.fromEntries(new URL(workerData.entry).searchParams) as unknown as { where: 'sidebar' | 'list' | 'table'; act: 'type' | 'toggle'; gate: string };
/** `goes`: the editor is only there for A. */
const forms = kinds.flatMap((kind) => (where === 'sidebar' ? [false] : [false, true]).map((goes) => ({ kind, goes })));

const current = signal<Person>('A');
const sent: any[] = [];
let broken = false;
const { watchSent } = (aluminium as any).__coverage;
watchSent((json: string) => {
  const ops = JSON.parse(json);
  sent.push(...ops);
  const texts = ops.map((op: object) => JSON.stringify(op));
  // The record of A never arrives.
  return `[${texts.map((op: string) => (broken && op.includes('row of A') ? op.replaceAll('"items",{"List"', '"items",{"Lost"') : op)).join()}]`;
});
const views = forms.map(({ kind, goes }, i) => {
  const text = act === 'type';
  const saved = { A: text ? 'note of A' : false, B: text ? 'note of B' : true } as Record<Person, any>;
  const draft = signal<any>(saved.A);
  const save = (value: any) => void (saved[current.peek()] = value);
  const name = `editor ${i}`;
  const control = (): any => {
    if (kind === 'ui') return text ? ui.TextInput({ a11yLabel: name, text: draft, onInput: save }) : ui.Checkbox({ label: name, a11yLabel: name, checked: draft, onToggle: save });
    if (text) return (kind === 'bound' ? TextInput().bind(draft) : TextInput()).onInput(save).accessibilityLabel(name);
    return (kind === 'bound' ? Checkbox(name).bind(draft) : Checkbox(name)).onToggle(save).accessibilityLabel(name);
  };
  const row = () => `row of ${current.get()}`;
  const label = `form ${i}`;
  const items = [{ key: 'note' }];
  const key = (field: { key: string }) => field.key;
  const view =
    where === 'sidebar' ? ui.Sidebar({ label, items: () => [{ key: 'x', title: row() }], footerAction: control() })
    : where === 'list' ? ui.List({ label, height: 60, buildRows: 'visible', items, key, row: () => ({ title: row(), accessory: goes && current.get() === 'B' ? undefined : control }) })
    : ui.Table({ label, height: 60, items, key, columns: [{ id: 'n', title: 'N', cell: row }, { id: 'v', title: 'V', cell: () => (goes && current.get() === 'B' ? 'none' : { text: '', view: control }) }] });
  return { view, saved, draft };
});

const state = signal('');
const button = (label: string, onInvoke: () => void) => ui.Button({ label, onInvoke });
const { emit, flushOps } = (aluminium as any).__internals;
/** The core refuses a part of each widget's record. */
const refuse = () => {
  for (const [i] of forms.entries()) {
    const { id } = sent.map((op) => op.SetCompositeProp).find((prop) => prop?.name === 'label' && prop.value.Text === `form ${i}`);
    emit({ SetContextMenu: { id, entries: [{ Command: 'nobody has it' }] } });
  }
  flushOps();
};
run({ title: 'Persons', width: 600, height: 3000 }, () =>
  ui.VStack(
    {},
    button('Refuse', () => {
      refuse();
      const end = Date.now() + 20_000;
      while (!existsSync(gate) && Date.now() < end) Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 2);
    }),
    button('Refuse, and the repair too', () => {
      broken = true;
      refuse();
    }),
    button('To B', () => {
      current.set('B');
      for (const { draft, saved } of views) draft.set(saved.B);
    }),
    button('Say', () => state.set(JSON.stringify(views.map(({ saved, draft }, i) => ({ ...forms[i], saved, draft: draft.peek() }))))),
    ui.Text({ text: () => `state ${state.get()}` }),
    ...views.map(({ view }) => view),
  ),
);
