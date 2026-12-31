// Type-level tests: this file is only compiled (`npm run typecheck`), never
// run. Lines after `// @ts-expect-error` must be rejected by the compiler.

import {
  keep,
  onReload,
  signal,
  computed,
  Column,
  Row,
  Text,
  Button,
  TextInput,
  TextArea,
  Checkbox,
  Switch,
  Slider,
  NumberInput,
  Select,
  RadioGroup,
  Image,
  ProgressBar,
  Divider,
  Scroll,
  Spacer,
  FixedSpacer,
  Dyn,
  Show,
  List,
  Surface,
  Shape,
  SecureInput,
  useAppearance,
  useWindow,
  capabilities,
  cellStyle,
  RowStore,
  showDialog,
  createHandle,
  designKit,
  showAlert,
  ThemeScope,
  ui,
  run,
} from 'aluminium';
import type { Child, ListRow, Theme, View } from 'aluminium';
import * as reactive from '../reactive.js';

const text = signal('');
const flag = signal(false);
const num = signal(0);

// ---------------------------------------------------------------------------
// The acceptance case: a method the widget ignores does not compile.

// @ts-expect-error — buttons have no placeholder.
Button('x').placeholder('y');

// ---------------------------------------------------------------------------
// Every builder accepts what its widget honours.

const views: View[] = [
  Column('a', Text('b')).padding(8).gap(4).align('center').justify('space-between'),
  Row().margin([4, 2]).grow().alignSelf('stretch').minWidth(10).maxHeight(20),
  Text(() => text.get()).fontSize(14).bold().color('#336699').wrap().textAlign('end'),
  Button(() => 'go').fontSize(12).enabled(() => flag.get()).onClick(() => {}).width(80),
  TextInput().placeholder('name').value(() => text.get()).bind(text).onInput((t: string) => t)
    .onSubmit(() => {}).fontSize(13).enabled(() => true),
  TextArea().text(() => text.get()).bind(text).onInput(() => {}).fontSize(13).height(60),
  Checkbox('on').checked(() => flag.get()).bind(flag).onToggle((v: boolean) => v).fontSize(12),
  Switch().checked(() => flag.get()).bind(flag).onToggle(() => {}).enabled(() => true),
  Slider(0, 10).value(() => num.get()).bind(num).onChange((v: number) => v),
  NumberInput(0, 10).step(0.5).value(() => num.get()).bind(num).onChange(() => {}).fontSize(12),
  Select(['a', 'b']).selected(() => num.get()).bind(num).onSelect((i: number) => i),
  RadioGroup(() => ['a']).selected(() => 0).bind(num).onSelect(() => {}).fontSize(12),
  Image('icon.png').fit('cover').width(32).height(32),
  ProgressBar().range(0, 100).value(() => 50).indeterminate(() => false),
  Divider().margin(4),
  Scroll(Column()).grow(),
  ui.LogView({ height: () => (on.get() ? 100 : undefined), grow: () => (on.get() ? undefined : 0) }),
  Spacer(),
  FixedSpacer(8),
  Dyn(() => 'child').grow(),
  Show(() => true, () => Text('shown')).padding(2),
  List(() => [1, 2], (n: number, i: number) => Text(`${n}:${i}`)).minHeight(10),
];
const children: Child[] = [...views, 'bare string'];
run({ title: 'types', width: 100 }, () => Column(...children));

// ---------------------------------------------------------------------------
// Methods a widget ignores are rejected.

// @ts-expect-error — text labels are not clickable.
Text('x').onClick(() => {});
// @ts-expect-error — only Text honours bold().
Button('x').bold();
// @ts-expect-error — only Text honours color().
TextInput().color('#000000');
// @ts-expect-error — gap() is for stacks.
Button('x').gap(4);
// @ts-expect-error — align() is for stacks.
Scroll(Column()).align('center');
// @ts-expect-error — justify() is for stacks.
Dyn(() => 'x').justify('center');
// @ts-expect-error — spacers have no builder methods.
Spacer().padding(4);
// @ts-expect-error — spacers have no builder methods.
FixedSpacer(4).grow();
// @ts-expect-error — sliders have no font.
Slider(0, 1).fontSize(12);
// @ts-expect-error — selects have no font.
Select([]).fontSize(12);
// @ts-expect-error — switches have no font.
Switch().fontSize(12);
// @ts-expect-error — text areas have no placeholder.
TextArea().placeholder('x');
// @ts-expect-error — text areas use text(), not value().
TextArea().value(() => '');
// @ts-expect-error — buttons cannot be bound.
Button('x').bind(text);
// @ts-expect-error — images cannot be disabled.
Image('x').enabled(() => false);
// @ts-expect-error — progress bars are not interactive.
ProgressBar().onChange(() => {});
// @ts-expect-error — dividers have no value.
Divider().value(() => 1);
// @ts-expect-error — range() is ProgressBar's.
Slider(0, 1).range(0, 2);
// @ts-expect-error — step() is NumberInput's.
Slider(0, 1).step(1);
// @ts-expect-error — fit() is Image's.
Text('x').fit('cover');
// @ts-expect-error — indeterminate() is ProgressBar's.
Slider(0, 1).indeterminate(() => true);
// @ts-expect-error — checked() is for checkboxes and switches.
Button('x').checked(() => true);
// @ts-expect-error — selected() is for selects and radio groups.
Checkbox('x').selected(() => 0);
// @ts-expect-error — onSubmit is TextInput's.
TextArea().onSubmit(() => {});

// ---------------------------------------------------------------------------
// Argument types are checked per widget.

// @ts-expect-error — a TextInput binds a string signal.
TextInput().bind(num);
// @ts-expect-error — a Checkbox binds a boolean signal.
Checkbox('x').bind(text);
// @ts-expect-error — a Slider binds a number signal.
Slider(0, 1).bind(flag);
// @ts-expect-error — a Select binds the selected index.
Select([]).bind(text);
// @ts-expect-error — a read-only computed cannot be bound.
TextInput().bind(computed(() => ''));
// @ts-expect-error — a Slider value is a number closure.
Slider(0, 1).value(() => 'x');
// @ts-expect-error — dynamic props are closures, not values.
Button('x').enabled(true);
// @ts-expect-error — colours are '#rrggbb' strings.
Text('x').color('red');
// @ts-expect-error — not an alignment.
Column().align('middle');
// @ts-expect-error — padding is a number or [h, v].
Column().padding([1, 2, 3, 4]);
// @ts-expect-error — onToggle receives a boolean.
Checkbox('x').onToggle((v: string) => v);
// @ts-expect-error — a number is not a view.
Column(42);
// @ts-expect-error — run requires a title.
run({ width: 100 }, () => Column());

// ---------------------------------------------------------------------------
// Runtime globals (globals.d.ts).

const timeout: number = setTimeout((a: number, b: string) => console.log(a, b), 10, 1, 'x');
clearTimeout(timeout);
const interval = setInterval(() => {}, 100);
clearInterval(interval);
console.error('%s', 'formatted');
// @ts-expect-error — extra timer arguments must match the callback.
setTimeout((a: number) => a, 10, 'not a number');
// @ts-expect-error — string callbacks (eval) are not supported.
setTimeout('alert(1)', 10);

// ---------------------------------------------------------------------------
// The JS reactive runtime (reactive.d.ts).

const obj = { n: 1 };
const held: reactive.Signal<{ n: number }> = reactive.signal(obj);
const sameObject: { n: number } = held.get();
const doubled: reactive.ReadonlySignal<number> = reactive.computed((prev?: number) => (prev ?? 0) + held.get().n);
const stop: () => void = reactive.effect(() => {
  doubled.get();
  return () => {};
});
stop();
const batched: string = reactive.batch(() => 'result');
const untracked: number = reactive.untrack(() => doubled.peek());
const scope = reactive.createScope();
scope.run(() => reactive.onCleanup(() => {}));
scope.dispose();
const disposed: boolean = scope.disposed;
reactive.signal(0, { equals: false });
reactive.signal('a', { equals: (a: string, b: string) => a.length === b.length });
void [sameObject, batched, untracked, disposed];
// @ts-expect-error — computed values are read-only.
doubled.set(1);
// @ts-expect-error — the signal holds objects of this shape.
held.set({ n: 'one' });
// @ts-expect-error — an effect returns nothing or a cleanup function.
reactive.effect(() => 42);

// ---------------------------------------------------------------------------
// The visual layer, interaction and accessibility (parity with the core's
// props).

Surface(Text('card'))
  .background({ system: 'controlBackground' })
  .borderColor('#00000020')
  .borderWidth(1)
  .cornerRadii({ topLeft: 8, topRight: 8 })
  .material('glass')
  .shadow({ color: '#00000040', y: 2, blur: 6 })
  .clickable()
  .onClick(() => {});
Text('t').fontFamily('mono').lineLimit(2).truncation('middle').selectable().color(null);
Button('Save').role('default').buttonStyle('prominent').controlSize('large').keyEquivalent('s', { meta: true });
Image('a.png').symbol('star').tint({ system: 'accent' });
SecureInput().placeholder('password').bind(text);
Surface(Column()).tooltip('tip').accessibilityRole('group').testId('col').onHover((h: boolean) => h).cursor('pointingHand');
Scroll(Column()).tooltip('tip').testId('scroll');
Column().hidden(() => false).prop('Tooltip', 'escape hatch').gap(4);
Row(Text('a'), Text('b').fontSize(20)).align('baseline').alignSelf('baseline');
// @ts-expect-error — a stack draws nothing, so it takes no clicks: use a Surface.
Column().onClick(() => {});
// @ts-expect-error — a stack takes no visual props.
Row().tooltip('tip');
// @ts-expect-error — clickable belongs to Surface.
Row().clickable();
// @ts-expect-error — a Dyn host is a stack.
Dyn(() => Text('x')).onHover(() => {});
Surface(Column()).focusable().onKeyDown((e) => e.modifiers & 8).opacity(0.5);
Shape({ viewBox: [1, 1], d: 'M 0 0' }).opacity(0.5).pointerEvents({ hover: true }).contextMenu([]);
for (const view of [TextInput(), SecureInput(), TextArea(), Checkbox('x'), Slider(0, 1), NumberInput(0, 1), Switch(), Select([]), RadioGroup([]), Button('x')]) {
  view.onFocus((focused: boolean) => focused).cursor('text');
}
for (const view of [Text('x'), Button('x'), Checkbox('x'), Slider(0, 1), Switch(), Select([]), RadioGroup([]), Image('x'), ProgressBar(), Divider(), Scroll(Column()), TextInput(), SecureInput(), TextArea(), NumberInput(0, 1)]) {
  view.contextMenu([{ title: 'One', onInvoke() {} }]);
}
// What does nothing on anything but a surface: put the control in one.
// @ts-expect-error — a field gets no keys.
TextInput().onKeyDown(() => {});
// @ts-expect-error — a control tells nothing of the pointer over it.
Button('x').onHover(() => {});
// @ts-expect-error — whether a control takes the keyboard is the platform's.
Button('x').focusable(false);
// @ts-expect-error — a label is not translucent.
Text('x').opacity(0.5);
// @ts-expect-error — nor has it a shadow.
Text('x').shadow(null);
// @ts-expect-error — nor pointer events.
Text('x').pointerEvents({ press: true });
// @ts-expect-error — nor the keyboard.
Text('x').onFocus(() => {});
// @ts-expect-error — a shape takes no keyboard.
Shape({ viewBox: [1, 1], d: 'M 0 0' }).focusable();
List(
  () => [{ id: 1 }],
  (item) => Text(String(item.id)),
  (item) => item.id,
);
const appearance: 'light' | 'dark' = useAppearance().get();
void appearance;
run({ title: 'w', appearance: 'dark', background: { solid: '#202020' }, onCloseRequested: () => false }, () => Column());
// @ts-expect-error — backgrounds belong to Surface.
Button('x').background('#fff');
// @ts-expect-error — not a material.
Surface().material('wood');
// @ts-expect-error — not a system colour.
Text('x').color({ system: 'fuchsia' });
// @ts-expect-error — a key function returns a string or number.
List(() => [1], (n) => Text(String(n)), () => ({}));
// Scroll-bar presentation: a value, or a function a signal is read in.
const bars = signal<'auto' | 'overlay' | 'classic'>('classic');
Scroll(Column()).scrollBars('overlay').scrollBars(() => bars.get());
TextArea().scrollBars('classic').scrollBars(() => bars.get());
// @ts-expect-error — not a presentation.
Scroll(Column()).scrollBars('thin');
// @ts-expect-error — a function returns a presentation.
TextArea().scrollBars(() => 'thin');

// ---------------------------------------------------------------------------
// Components (`ui`): what each takes, and what it refuses.

const name = signal('');
const on = signal(false);
const amount = signal(0);
const tab = signal('one');
const place = signal<string | null>(null);
const log = ui.LogView.handle();
const page = ui.WebView.handle();
const field = createHandle();
log.append('a line\n');
log.clear();
page.postMessage('hi');
page.reload();
field.focus();

const components: View[] = [
  ui.Page({ margin: 'windowMargin', gap: ['group', 2], scroll: 'never' }, 'text', null, on.get() && ui.Divider()),
  ui.VStack({ gap: 8, align: 'center', grow: true, hidden: () => on.get() }, () => [ui.Text({ key: 1, text: 'a' })]),
  ui.Form({ style: 'grouped' }, ui.Section({ title: 'S' }, ui.Field({ label: 'Name', error: () => null, icon: 'user' }, ui.TextInput({ text: name, handle: field, onSubmit: () => {} })))),
  ui.Switch({ on, onToggle: (v: boolean) => v }),
  ui.Slider({ min: 0, max: 10, step: 1, value: amount, onChange: (v: number) => v }),
  ui.Checkbox({ label: 'c', checked: computed(() => on.get()) }),
  ui.Tabs({ tabs: [{ key: 'one', title: 'One', icon: 'home' }], selected: tab }, ui.Text({ text: 'one' })),
  ui.Sidebar({ items: [{ title: 'Inbox' }], selected: place, onSelect: (key) => place.set(key) }),
  ui.NavigationSplit({ sidebar: 'side', content: ui.Page({}), sidebarWidth: { ideal: 200 }, detailShown: on }),
  ui.StatusBar({ text: 'ok', leading: ['a', ui.Divider()], trailing: () => 'b' }),
  ui.Surface({ role: 'none', background: '#336699', borderColor: { light: '#000000', dark: '#ffffff' }, cornerRadius: 'radiusLarge', width: '50%', margin: [4, 2] }),
  ui.Text({ text: 't', role: 'largeTitle', color: 'accent', testId: 'id', a11yLabel: 'l', tooltip: 'tip' }),
  ui.LogView({ handle: log, wrap: false }),
  ui.WebView({
    url: 'https://example.com', downloadLive: 2, downloadLiveInApp: 8,
    downloadPanels: 3, downloadWithinMs: 60000,
    downloadTitle: 'Save', downloadMessage: 'From {host}', downloadMore: 'Allow more?',
    downloadPageTitle: 'Save', downloadPageMessage: 'From a page', downloadPageMore: 'More?',
    downloadFileTitle: 'Save', downloadFileMessage: 'From a file', downloadFileMore: 'More?',
    downloadAllow: 'Allow', downloadRefuse: 'Refuse',
  }),
  ui.WebView({
    url: 'https://example.com', downloadLimits: { panels: null }, downloadStrings: { more: 'More from {host}?' },
    async onDownload(q) {
      q.onChange((change) => { if (change.state === 'running' && change.received > 100) q.cancel(); });
      return q.trusted ? { path: 'report' } : 'ask';
    },
  }),
  ui.WebView({ url: 'https://example.com', onDownloadsMissed: (m) => m.reason === 'dropped' && m.count > 1 }),
  ui.WebView({ url: 'https://example.com', handle: page, onLoadFailed: (f) => f.reason === 'timedOut' }),
  ui.SplitView({ onSplitChange: ({ sizes }) => sizes.length }, ui.Pane({ size: 100 }, 'left'), 'right'),
  ThemeScope({ theme: 'fluent' }, ui.Button({ label: 'b', onInvoke: () => {} })),
  ui.ThemeScope({ theme: () => designKit({ name: 'k', accent: '#336699', radius: 8, density: 'compact' }) }, 'x'),
];
const theme = signal<Theme>('system');
run(
  { title: 'types', theme, autosave: 'main', activation: 'never', placement: { x: 0, y: 0 }, controls: { zoomable: false } },
  () => {
    const win = useWindow();
    win.setTitle('t');
    win.setAppearance('dark');
    win.focus();
    void showAlert({
      title: 'Sure?',
      window: win,
      behavior: 'nonBlocking',
      buttons: [{ title: 'Yes', role: 'default' }, { title: 'No' }],
      suppression: { title: "Don't ask again", checked: on },
    }).then((answer: number | null) => answer);
    return ui.Page({}, ...components);
  },
);

// @ts-expect-error — a field needs its label.
ui.Field({}, ui.TextInput());
// @ts-expect-error — a field holds one control.
ui.Field({ label: 'x' }, ui.TextInput(), ui.TextInput());
ui.Text({ text: 'x', role: 'headline', fontSize: 20, fontFamily: 'Inter', figures: 'tabular', lineHeight: 1.5, cursor: 'text', contextMenu: [] });
ui.Button({ label: 'x', shortcut: 'primary+s', fontFamily: 'mono', onFocus: (focused: boolean) => focused, contextMenu: [{ title: 'One', onInvoke() {} }] });
ui.TextInput({ borderless: () => on.get(), fontSize: undefined, figures: null, cursor: null });
// What can be unset can be by a signal or a closure too.
ui.Text({ text: 'x', fontSize: signal<number | null>(24), lineHeight: () => null, fontFamily: { named: 'Mono' }, figures: signal<'tabular' | null>(null) });
ui.TextInput({ fontSize: null, fontFamily: () => ({ named: 'Mono' }) });
ui.DatePicker({ disabledDates: signal<string[] | null>(null) });
// @ts-expect-error — a prop with a default of its own has no "none".
ui.NumberInput({ step: signal<number | null>(1) });
// @ts-expect-error — a family's name is a text.
ui.Text({ text: 'x', fontFamily: { named: 4 } });
ui.SearchField({ cursor: 'default', onFocus() {} });
ui.VStack({ padding: 8 });
ui.HStack({ padding: ['control', 4] });
ui.VStack({ padding: [['control', 2], 0] });
ui.Grid({ padding: { left: 'control', top: ['control', 0.5] } });
// @ts-expect-error — a pair is of two.
ui.VStack({ padding: [1, 2, 3] });
// @ts-expect-error — not an edge.
ui.VStack({ padding: { start: 1 } });
// @ts-expect-error — not figures.
ui.Text({ text: 'x', figures: 'old' });
// @ts-expect-error — a field keeps the platform's editing menu.
ui.TextInput({ contextMenu: [] });
// @ts-expect-error — a switch has no text.
ui.Switch({ fontSize: 12 });
// @ts-expect-error — a control size scope has no layout: its content does.
ui.ControlSizeScope({ controlSize: 'small', margin: 4 }, ui.TextInput());
// @ts-expect-error — props come first.
ui.VStack(ui.TextInput());
// @ts-expect-error — a button has no children.
ui.Button({ label: 'x' }, 'y');
// @ts-expect-error — a button needs a label.
ui.Button({});
// @ts-expect-error — a text input has no label.
ui.TextInput({ label: 'x' });
// @ts-expect-error — a text input's text is a string signal.
ui.TextInput({ text: on });
// @ts-expect-error — a slider's value is a number.
ui.Slider({ value: name });
// @ts-expect-error — not a text role.
ui.Text({ text: 'x', role: 'huge' });
// @ts-expect-error — not a colour token.
ui.Text({ text: 'x', color: 'red' });
// @ts-expect-error — not a length token.
ui.VStack({ gap: 'huge' });
// @ts-expect-error — not an icon.
ui.Icon({ icon: 'unicorn' });
// @ts-expect-error — a stack does not report presses.
ui.VStack({ onInvoke: () => {} });
// @ts-expect-error — a log takes a log's handle.
ui.LogView({ handle: page });
// @ts-expect-error — a log is written through its handle.
ui.LogView({ append: 'x' });
// @ts-expect-error — a text's handle has no append().
field.append('x');
// @ts-expect-error — a tab needs a title.
ui.Tabs({ tabs: [{ key: 'one' }] });
// @ts-expect-error — not a theme.
run({ title: 'x', theme: 'windows95' }, () => 'x');
// @ts-expect-error — not an activation.
run({ title: 'x', activation: 'sometimes' }, () => 'x');
// @ts-expect-error — not a control of a window.
run({ title: 'x', controls: { rollable: true } }, () => 'x');
// @ts-expect-error — not a behavior.
void showAlert({ title: 'x', behavior: 'blockEverything' });
void showAlert({ title: 'x', window: null });
// @ts-expect-error — a window comes from useWindow().
void showAlert({ title: 'x', window: 1 });
// @ts-expect-error — an alert needs a title.
void showAlert({ message: 'x' });
// @ts-expect-error — a kit has no such option.
designKit({ roundness: 4 });
// @ts-expect-error — a kit is made by designKit().
run({ title: 'x', theme: { accent: '#336699' } }, () => 'x');

// ---------------------------------------------------------------------------
// Rows, menus, commands, pickers and cell grids (W6-L2).

interface Vm {
  id: number;
  name: string;
}
const machines = new RowStore<Vm>([{ id: 1, name: 'one' }]);
const chosen = signal<number[]>([]);
const vmTable = ui.Table.handle<number>();
ui.Table({
  items: machines,
  key: (vm) => vm.id,
  columns: [{ id: 'name', title: 'Name', cell: (vm) => vm.name, sortBy: (a, b) => a.id - b.id }],
  multiSelection: chosen,
  onActivate: (ids: number[]) => ids,
  // A row's menu gets the keys, as the app knows them.
  contextMenu: ['a.command', { title: 'Stop', onInvoke: (ids: number[]) => ids }, { separator: true }],
  handle: vmTable,
});
vmTable.scrollTo(1, 'center');
// @ts-expect-error — a column needs its `cell`.
ui.Table({ items: machines, key: (vm) => vm.id, columns: [{ id: 'name', title: 'Name' }] });
// @ts-expect-error — a table needs a key.
ui.Table({ items: machines, columns: [] });
// @ts-expect-error — a cell gets the item.
ui.Table({ items: machines, key: (vm) => vm.id, columns: [{ id: 'x', cell: (vm) => vm.size }] });
// @ts-expect-error — the selection holds this table's keys.
ui.Table({ items: machines, key: (vm) => vm.id, columns: [], multiSelection: signal(['a']) });
// @ts-expect-error — a list says which rows it builds with a word.
ui.List({ items: ['a'], key: (s) => s, row: (s) => s, buildRows: true });
// @ts-expect-error — a row has no `caption`.
ui.List({ items: ['a'], key: (s) => s, row: (s): ListRow => ({ title: s, caption: s }) });
// @ts-expect-error — not an alignment.
vmTable.scrollTo(1, 'middle');

ui.EmptyState({ title: 'None', icon: 'checklist' }); // any of the platform's symbols
// A menu of one view, not of rows, has no keys to give.
ui.Surface({ contextMenu: ['a.command', { title: 'Copy', onInvoke: () => {} }] }, 'x');
// @ts-expect-error — no keys here.
ui.Surface({ contextMenu: [{ title: 'Copy', onInvoke: (keys: string[]) => keys }] }, 'x');
// @ts-expect-error — nor here.
ui.CellGrid({ contextMenu: [{ title: 'Copy', onInvoke: (keys: string[]) => keys }] });
// @ts-expect-error — a menu item does something.
Surface().contextMenu([{ title: 'Copy' }]);

// @ts-expect-error — a command needs an id.
run({ title: 'x', commands: { groups: [{ group: 'file', items: [{ title: 'New', onInvoke() {} }] }] } }, () => 'x');
// @ts-expect-error — not a menu.
run({ title: 'x', commands: { groups: [{ group: 'tools', items: [] }] } }, () => 'x');
// @ts-expect-error — not a placement.
run({ title: 'x', toolbar: [{ command: 'a', placement: 'left' }] }, () => 'x');
// @ts-expect-error — a dialog needs its content.
showDialog({ title: 'x' });
// @ts-expect-error — not a dismissal.
showDialog({ title: 'x', content: () => 'x', dismissal: 'never' });
showDialog({ title: 'x', content: () => 'x', toolbar: 'active' });
// @ts-expect-error — not a choice for the toolbar.
showDialog({ title: 'x', content: () => 'x', toolbar: true });

ui.ColorPicker({ value: name, onChange: (hex: string, final: boolean) => [hex, final] });
// @ts-expect-error — a picker's value is text.
ui.DatePicker({ value: signal(new Date()) });

// What a selection reports is typed by the key, one or several.
ui.Table({ items: machines, key: (vm) => vm.id, columns: [], onSelect: (id: number | null) => id });
ui.Table({ items: machines, key: (vm) => vm.id, columns: [], selection: signal<number | null>(null), onSelect: (id) => id?.toFixed() });
ui.Table({ items: machines, key: (vm) => vm.id, columns: [], multiSelection: signal<number[]>([]), onSelect: (ids) => ids.map((id) => id.toFixed()) });
ui.List({ items: machines, key: (vm) => vm.id, row: (vm) => vm.name, selectionMode: 'multiple', onSelect: (ids) => ids.length });
// @ts-expect-error — the keys are numbers.
ui.Table({ items: machines, key: (vm) => vm.id, columns: [], onSelect: (id: string) => id });
// @ts-expect-error — several rows can be selected: their keys.
ui.Table({ items: machines, key: (vm) => vm.id, columns: [], multiSelection: signal<number[]>([]), onSelect: (id: number | null) => id });
// @ts-expect-error — several rows can be selected: numbers.
ui.List({ items: machines, key: (vm) => vm.id, row: (vm) => vm.name, selectionMode: 'multiple', onSelect: (ids: string[]) => ids });
// @ts-expect-error — one selection or the other.
ui.List({ items: machines, key: (vm) => vm.id, row: (vm) => vm.name, selection: signal<number | null>(null), multiSelection: signal<number[]>([]) });

ui.CellGrid({ contextMenu: false, mode: 'auto' });
// @ts-expect-error — a menu, or none.
ui.CellGrid({ contextMenu: true });
const grid = ui.CellGrid.handle();
grid.update((f) => f.put(0, 0, 'x', cellStyle({ foreground: 'brightRed', bold: true })).cursor({ row: 0, column: 1 }));
ui.CellGrid({ handle: grid, onInput: (input) => (input.type === 'key' ? input.key : null) });
// @ts-expect-error — not a colour of a cell.
cellStyle({ foreground: 'fuchsia' });
// @ts-expect-error — a grid is written through a grid's handle.
ui.CellGrid({ handle: vmTable });
const canDraw: boolean = capabilities.cellGrid;
// @ts-expect-error — not a capability.
capabilities.teleport;
// @ts-expect-error — the backend says what it can do.
capabilities.cellGrid = canDraw;

// What is kept over a reload has the type it was made with.
const connection = keep('connection', () => ({ onData: null as null | ((text: string) => void), close() {} }), {
  bind: (c) => {
    c.onData = (text) => text.length;
    return () => {
      c.onData = null;
    };
  },
  dispose: (c) => c.close(),
});
connection.close();
// @ts-expect-error — what `bind` returns lets go of the value.
keep('n', () => 1, { bind: (n) => n + 1 });
onReload(() => connection.close());
signal(0, { reload: 'auto' });
// That of 'aluminium' has it, and not the runtime's own.
// @ts-expect-error — it is carried nowhere.
reactive.signal(0, { reload: 'auto' });
signal(0, { reload: 'reset', equals: false });
signal('', { reload: { key: 'draft/1', version: 2, migrate: (old, version) => `${old}${version}` } });
// @ts-expect-error — no guess by place.
signal(0, { reload: 'keep' });
// @ts-expect-error — it makes a value of the signal's type.
signal(0, { reload: { key: 'n', migrate: () => 'one' } });
// @ts-expect-error — a derived value has nothing to keep.
computed(() => 1, { reload: 'reset' });
run({ title: 'Keyed', key: 'main' }, () => Text('x'));
