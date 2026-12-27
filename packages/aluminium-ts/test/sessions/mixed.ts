// Random forms and lists, each change of which keeps the same fields here as
// in Rust, for mixed.json. The test that plays it on QuickJS
// (crates/aluminium-js/tests/sessions.rs) makes that file, from what the
// core's builders keep. A step types what to show into the field "State".
import { Column, Dyn, List, run, signal, ui } from 'aluminium';
import type { Signal, View } from 'aluminium';

interface Row {
  kind: 'field' | 'content' | 'navigable' | 'input' | 'box' | 'text' | 'button';
  id: string;
  label: string;
  key?: string;
}
interface Part {
  title: string;
  key?: string;
  rows: Row[];
}
interface State {
  seed: number;
  list: 'form' | 'stack';
  /** Only labels changed: they change by themselves, and nothing is built. */
  relabel: boolean;
  parts: Part[];
}

const state = signal<State | null>(null);
let labels = new Map<string, Signal<string>>();

function row({ kind, id, label: text, key }: Row): View {
  const input = () => ui.TextInput({ a11yLabel: id });
  const own = signal(text);
  labels.set(id, own);
  const label = () => own.get();
  switch (kind) {
    case 'field':
      return ui.Field({ label, key }, input());
    case 'content':
      return ui.LabeledContent({ label, key }, input());
    case 'navigable':
      return ui.NavigableRow({ label, key });
    case 'input':
      return ui.TextInput({ a11yLabel: id, key });
    case 'box':
      return ui.VStack({ key }, input());
    case 'text':
      return ui.Text({ text: 'text', key });
    case 'button':
      return ui.Button({ label: 'button', key });
  }
}

function shown({ list, parts }: State): View {
  labels = new Map();
  if (list === 'stack') return ui.VStack({}, ...parts.flatMap((part) => part.rows.map(row)));
  return ui.Form({}, ...parts.map(({ title, key, rows }) => ui.Section({ title, key }, ...rows.map(row))));
}

function show(text: string) {
  const next: State = JSON.parse(text);
  if (!next.relabel) state.set(next);
  else for (const { id, label } of next.parts.flatMap((part) => part.rows)) labels.get(id)?.set(label);
}

run({ title: 'Mixed', width: 700, height: 900 }, () =>
  Column(
    ui.TextInput({ a11yLabel: 'State', onInput: show }),
    // Another seed is another view.
    List(
      () => (state.get() ? [state.get()!.seed] : []),
      () => Dyn(() => shown(state.get()!)),
      (seed) => seed,
    ),
  ),
);
