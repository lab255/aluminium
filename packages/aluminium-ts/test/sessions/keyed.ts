// A key on the only view in something: it is another view with another key,
// whatever that something is, and the same with the same, for keyed.json.
// The core's own list is in crates/aluminium-core/tests/stable_keys.rs.
import { Column, Dyn, List, run, Scroll, signal, Surface, Text, ui } from 'aluminium';
import type { View } from 'aluminium';

const theme = 'aluminium' as const;

const cases: Record<string, (only: () => View) => View> = {
  nothing: (only) => only(),
  'a theme': (only) => ui.ThemeScope({ theme }, only()),
  'a control size': (only) => ui.ControlSizeScope({ controlSize: 'small' }, only()),
  'scopes in each other': (only) => ui.ControlSizeScope({ controlSize: 'small' }, ui.ThemeScope({ theme }, only())),
  'a column': (only) => Column(only()),
  'a surface': (only) => Surface(only()),
  'a scroll view': (only) => Scroll(only()),
  'a pane': (only) => ui.SplitView({}, ui.Pane({}, Text('beside')), ui.Pane({}, only())),
  'a page': (only) => ui.Page({}, only()),
  'an inset': (only) => ui.Inset({}, only()),
  'a stack': (only) => ui.HStack({}, only()),
  'a grid cell': (only) => ui.Grid({ columns: ['fill'] }, only()),
  'a group': (only) => ui.Group({}, only()),
  'a group with a title': (only) => ui.Group({ title: 'Account' }, only()),
  'a field': (only) => ui.Form({}, ui.Section({}, ui.Field({ label: 'Name' }, only()))),
  content: (only) => ui.Form({}, ui.Section({}, ui.LabeledContent({ label: 'Name' }, only()))),
  'a list': (only) => List(() => [0], () => Column(only()), (row) => row),
  'children that are built': (only) => ui.VStack({}, () => [only()]),
};

const names = Object.keys(cases);
const at = signal(0);
const shown = signal<{ key?: string }>({ key: 'a' });

run({ title: 'Keyed', width: 700, height: 700 }, () =>
  Column(
    Dyn(() => Text(`case ${names[at.get()]}`)),
    ui.Button({ label: 'Again', onInvoke: () => shown.set({ ...shown.peek() }) }),
    ui.Button({ label: 'Another', onInvoke: () => shown.set({ key: `${shown.peek().key}x` }) }),
    ui.Button({ label: 'None', onInvoke: () => shown.set({}) }),
    ui.Button({
      label: 'Next',
      onInvoke: () => {
        shown.set({ key: 'a' });
        at.set(at.peek() + 1);
      },
    }),
    List(
      () => [names[at.get()]],
      (name) =>
        Dyn(() => {
          const { key } = shown.get();
          return cases[name](() => ui.TextInput({ a11yLabel: 'Only', key }));
        }),
      (name) => name,
    ),
  ),
);
