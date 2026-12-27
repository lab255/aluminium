// What the app did not change keeps its widget: a field someone is composing
// in, while what is around it changes and changes back, for stable.json.
import { Column, Dyn, List, run, signal, Text, TextInput, ui } from 'aluminium';

const warnings = signal<string[]>([]);
const warn = console.warn;
console.warn = (...args: unknown[]) => {
  const message = args.join(' ');
  if (message.includes('a key must be unique')) warnings.set([...warnings.peek(), message]);
  else warn(...args);
};

const input = (name: string) => ui.TextInput({ a11yLabel: name });
const kept = () => input('Kept');
const field = (label: string, key?: string) => ui.Field({ label, key }, input(label));
const form = (...rows: ReturnType<typeof ui.Field>[]) => ui.Form({}, ui.Section({ title: 'Account' }, ...rows));
const place = signal<string | null>('inbox');
const some = <T>(when: boolean, ...what: T[]): T[] => (when ? what : []);

/** Each: what is shown while its change is not there, and while it is. */
const cases: Record<string, (changed: boolean) => ReturnType<typeof ui.Form>> = {
  'a row before': (changed) => form(...some(changed, field('New')), ui.Field({ label: 'Name' }, kept()), field('Email')),
  'a row before leaves': (changed) => form(...some(!changed, field('Old')), ui.Field({ label: 'Name' }, kept())),
  'rows change places': (changed) => {
    const own = ui.Field({ label: 'Name' }, kept());
    return changed ? form(field('Email'), field('Phone'), own) : form(own, field('Email'), field('Phone'));
  },
  'a label with a count': (changed) => form(field('Name'), ui.Field({ label: `Items (${changed ? 1 : 2})` }, kept()), field('Email')),
  'another language': (changed) => {
    const [a, b, c] = changed ? ['Nom', 'Adresse', 'Ville'] : ['Name', 'Address', 'City'];
    return form(field(a), ui.Field({ label: b }, kept()), field(c));
  },
  'two of one label': (changed) => form(...some(changed, field('New')), field('Name'), ui.Field({ label: 'Name' }, kept())),
  // The label would say it is the other field.
  'labels that swap, with keys': (changed) => {
    const labels = changed ? ['Work', 'Home'] : ['Home', 'Work'];
    return form(ui.Field({ label: labels[0], key: 'a' }, kept()), field(labels[1], 'b'));
  },
  'a section before': (changed) =>
    ui.Form(
      {},
      ...some(changed, ui.Section({ title: 'New' }, field('Email'))),
      ui.Section({ title: 'Account' }, ui.Field({ label: 'Name' }, kept())),
    ),
  'a title for the section': (changed) =>
    ui.Form({}, ui.Section({ title: changed ? 'Account' : null }, ui.Field({ label: 'Name' }, kept()))),
  // One of each called "Account": each is its own.
  'a section and a field of one name': (changed) => {
    const both = [ui.Section({ title: 'Account' }, ui.Field({ label: 'Name' }, kept())), ui.Field({ label: 'Account' }, input('Own'))];
    return ui.Form({}, ...(changed ? both.reverse() : both));
  },
  'a label for the content': (changed) => form(ui.LabeledContent({ label: changed ? 'Name' : '' }, kept())),
  'a footer for the sidebar': (changed) =>
    ui.Sidebar({
      selected: place,
      items: [{ key: 'inbox', title: 'Inbox' }],
      footer: changed ? [{ key: 'trash', title: 'Trash' }] : [],
      footerAction: kept(),
    }),
  // Every prop of a plain view that can be taken back.
  'props of a plain view': (changed) => {
    const field = TextInput().accessibilityLabel('Kept');
    if (!changed) return field;
    return field
      .tooltip('As on your card')
      .prop('AccessibilityHelp', 'As on your card')
      .prop('AccessibilityIdentifier', 'card')
      .prop('AccessibilityHidden', true)
      .prop('AccessibilitySelected', true);
  },
  'a label for the field': (changed) => form(ui.Field({ label: changed ? 'Name' : '' }, kept())),
  'a title for the group': (changed) => ui.Group({ title: changed ? 'Account' : null }, kept()),
  'a banner': (changed) => ui.VStack({}, ...some(changed, ui.Text({ text: 'Offline' })), kept(), ui.Button({ label: 'Save' })),
  'a banner of plain views': (changed) => Column(...some(changed, Text('Offline')), Column(kept()), Text('Below')),
  'keys on some': (changed) =>
    ui.VStack({}, ...some(changed, input('New')), ui.TextInput({ a11yLabel: 'Kept', key: 'kept' }), input('Other')),
  'a cell of a grid': (changed) =>
    ui.Grid(
      { columns: ['fit', 'fill'] },
      ...some(changed, ui.Text({ text: 'New', key: 'new.label' }), ui.TextInput({ a11yLabel: 'New', key: 'new' })),
      ui.Text({ text: 'Name', key: 'name.label' }),
      ui.TextInput({ a11yLabel: 'Kept', key: 'name' }),
    ),
  'a list without keys': (changed) =>
    List(
      () => [...some(changed, 'heading'), 'Kept', 'After'],
      (row) => (row === 'heading' ? Text(row) : input(row)),
    ),
  'a list with keys': (changed) =>
    List(
      () => (changed ? ['New', 'After', 'Kept'] : ['Kept', 'Gone', 'After']),
      (row) => input(row),
      (row) => row,
    ),
  // The first of the two is the first again.
  'a key twice': (changed) =>
    List(
      () => (changed ? ['New', 'Kept', 'Second'] : ['Kept', 'Second']),
      (row) => input(row),
      (row) => (row === 'New' ? 'new' : 'same'),
    ),
};

const names = Object.keys(cases);
const at = signal(0);
const changed = signal(false);

/** The same, with only the children a function: they change as a list. */
const rows = signal(false);
const slots = ui.Form(
  {},
  ui.Section({ title: 'Slot' }, () => [
    ...some(rows.get(), field('Before')),
    ui.Field({ label: 'Own' }, input('In a slot')),
  ]),
);

/** A field whose label changes by itself, and is then found by the new one. */
const own = signal('First');
const moved = signal(false);
const renamed = Dyn(() => {
  const field = ui.Field({ label: () => own.get() }, input('Renamed'));
  const second = ui.Field({ label: 'Second' }, input('Second field'));
  if (!moved.get()) return ui.Form({}, ui.Section({ title: 'Renamed' }, field, second));
  const first = ui.Field({ label: 'First' }, input('New first'));
  return ui.Form({}, ui.Section({ title: 'Renamed' }, first, second, field));
});

run({ title: 'Stable', width: 700, height: 900 }, () =>
  ui.Page(
    {},
    Dyn(() => Text(`case ${names[at.get()]}`)),
    Dyn(() => Text(`${warnings.get().length} warnings`)),
    ui.Button({ label: 'Change', onInvoke: () => changed.set(!changed.peek()) }),
    ui.Button({
      label: 'Next',
      onInvoke: () => {
        changed.set(false);
        at.set(at.peek() + 1);
      },
    }),
    ui.Button({ label: 'Rows', onInvoke: () => rows.set(!rows.peek()) }),
    slots,
    ui.Button({ label: 'Rename', onInvoke: () => own.set('Third') }),
    ui.Button({ label: 'Move', onInvoke: () => moved.set(!moved.peek()) }),
    renamed,
    // Another case is another view: one of these for each.
    List(
      () => [names[at.get()]],
      (name) => Dyn(() => cases[name](changed.get())),
      (name) => name,
    ),
  ),
);
