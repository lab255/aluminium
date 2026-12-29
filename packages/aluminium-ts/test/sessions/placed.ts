// Every kind as the root of a window, in a scope there and as a child, each in
// the place of a plain view and the other way round: the core takes all of it.
// For placed.json.
import { Column, Dyn, Row, run, Scroll, signal, Surface, Text, ui } from 'aluminium';

const text = () => ui.Text({ text: 'inside' });
const items = ['One', 'Two'];
const day = { value: '2026-12-15' };
/** One of each kind. */
const kinds: Record<string, () => any> = {
  Button: () => ui.Button({ label: 'Go' }),
  TextInput: () => ui.TextInput({}),
  SecureInput: () => ui.SecureInput({}),
  SearchField: () => ui.SearchField({}),
  Checkbox: () => ui.Checkbox({ label: 'On' }),
  Switch: () => ui.Switch({}),
  Select: () => ui.Select({ items }),
  RadioGroup: () => ui.RadioGroup({ items }),
  Segmented: () => ui.Segmented({ items }),
  Slider: () => ui.Slider({}),
  NumberInput: () => ui.NumberInput({}),
  ProgressBar: () => ui.ProgressBar({}),
  Divider: () => ui.Divider({}),
  DatePicker: () => ui.DatePicker(day),
  TimePicker: () => ui.TimePicker({ value: '18:30' }),
  DateTimePicker: () => ui.DateTimePicker({ value: '2026-12-15T18:30' }),
  ColorPicker: () => ui.ColorPicker({ value: '#336699' }),
  VStack: () => ui.VStack({}, text()),
  HStack: () => ui.HStack({}, text()),
  Grid: () => ui.Grid({}, text()),
  Inset: () => ui.Inset({}, text()),
  Page: () => ui.Page({}, text()),
  ControlSizeScope: () => ui.ControlSizeScope({ controlSize: 'small' }, text()),
  ThemeScope: () => ui.ThemeScope({ theme: 'fluent' }, text()),
  Form: () => ui.Form({}, ui.Section({}, text())),
  Section: () => ui.Section({}, text()),
  Field: () => ui.Field({ label: 'Name' }, ui.TextInput({})),
  LabeledContent: () => ui.LabeledContent({ label: 'Name' }, text()),
  NavigableRow: () => ui.NavigableRow({ label: 'Name' }),
  Group: () => ui.Group({}, text()),
  EmptyState: () => ui.EmptyState({ title: 'None' }),
  Banner: () => ui.Banner({ title: 'News' }),
  ProgressView: () => ui.ProgressView({}),
  SplitView: () => ui.SplitView({}, ui.Pane({}, text()), ui.Pane({}, text())),
  Pane: () => ui.Pane({}, text()),
  WebView: () => ui.WebView({ url: 'https://example.com/' }),
  LogView: () => ui.LogView({}),
  Icon: () => ui.Icon({ icon: 'search' }),
  Surface: () => ui.Surface({}, text()),
  Text: text,
  NavigationSplit: () => ui.NavigationSplit({ sidebar: text(), content: text() }),
  Sidebar: () => ui.Sidebar({ items: [{ key: '1', title: 'One' }] }),
  Tabs: () => ui.Tabs({ tabs: [{ key: '1', title: 'One' }] } as any, text()),
  StatusBar: () => ui.StatusBar({ leading: text() }),
  List: () => ui.List({ items, key: (i) => i, row: (i) => i }),
  Table: () => ui.Table({ items, key: (i) => i, columns: [{ id: 'a', title: 'A', cell: (i) => i }] }),
  CellGrid: () => ui.CellGrid({ label: 'Cells' }),
};
const plain = [() => Text('y'), () => Column(Text('y')), () => Row(Text('y')), () => Scroll(Text('y')), () => Surface(Text('y'))];

const missing = Object.keys(ui).filter((name) => !(name in kinds));
const now = signal<() => any>(plain[0]);
const made = signal(0);
const all = Object.values(kinds);

async function every() {
  for (const kind of all) {
    for (const other of plain) {
      now.set(kind);
      await null;
      await null;
      now.set(other);
      await null;
      await null;
    }
  }
  made.set(all.length);
}

const small = { controlSize: 'small' as const };
const window = (title: string) => ({ title, width: 400, height: 300 });
run(
  { ...window('Child'), commands: { groups: [{ group: { title: 'Do' }, items: [{ id: 'all', title: 'All', onInvoke: () => void every() }] }] } },
  () =>
    Column(
      Dyn(() => now.get()()),
      ui.VStack({}, () => [now.get()()]),
      Dyn(() => Text(`${made.get()} kinds, without ${missing.join(' ') || 'none'}`)),
    ),
);
run(window('Root'), () => Dyn(() => now.get()()));
run(window('Scope'), () => ui.ControlSizeScope(small, (() => now.get()()) as any));
run(window('Both'), () => Dyn(() => ui.ControlSizeScope(small, now.get()())));
for (const [name, kind] of Object.entries(kinds)) {
  run(window(name), kind);
  run(window(`${name} in a scope`), () => ui.ControlSizeScope(small, kind()));
}
