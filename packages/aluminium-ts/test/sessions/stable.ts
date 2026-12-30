// What the app did not change keeps its widget: a field someone is composing
// in, while what is around it changes and changes back, for stable.json.
import { Column, computed, Dyn, List, RowStore, run, signal, Text, TextArea, TextInput, ui, createHandle } from 'aluminium';
import type { View } from 'aluminium';

const warnings = signal<string[]>([]);
const warn = console.warn;
console.warn = (...args: unknown[]) => {
  const message = args.join(' ');
  if (message.includes('a key must be unique')) warnings.set([...warnings.peek(), message]);
  else warn(...args);
};

/** Content that is built with the scope: JavaScript may give a function here, which the types do not offer. */
const built = (view: () => View) => view as unknown as View;
const input = (name: string) => ui.TextInput({ a11yLabel: name });
const kept = () => input('Kept');
const other = () => input('Other');
const field = (label: string, key?: string) => ui.Field({ label, key }, input(label));
const form = (...rows: ReturnType<typeof ui.Field>[]) => ui.Form({}, ui.Section({ title: 'Account' }, ...rows));
const place = signal<string | null>('inbox');
const late = (name: string, outer: string | undefined, key: string) =>
  ui.ControlSizeScope({ controlSize: 'small', key: outer }, built(() => ui.TextInput({ a11yLabel: name, key })));
const small = (view: View, key?: string) => ui.ControlSizeScope({ controlSize: 'small', key }, view);
const sized = (changed: boolean, view: View) => ui.ControlSizeScope({ controlSize: changed ? 'small' : 'regular' }, view);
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
  'what Tab does in an editor': (changed) => {
    const editor = TextArea().accessibilityLabel('Kept');
    return changed ? editor.tabKey('insertsTab') : editor;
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
  // The key is in what the scope builds, or half of it is.
  'a scope that is built before another': (changed) =>
    ui.VStack({}, ...some(changed, late('New', undefined, 'new')), late('Kept', undefined, 'kept')),
  'a scope of the same key before another': (changed) =>
    ui.VStack({}, ...some(changed, late('New', 'one', 'new')), late('Kept', 'one', 'kept')),
  // Composed: a native one makes its cells anew with it. A cell's view goes by its function.
  'a label for the table': (changed) =>
    ui.Table({
      label: changed ? 'Machines' : undefined,
      items: ['one', 'two'],
      key: (row) => row,
      height: 120,
      columns: [{ id: 'name', title: 'Name', cell: (row) => ({ view: row === 'one' ? kept : other }) }],
    }),
  // The path is the same, whichever of them has the key.
  'a key that moves to the scope': (changed) =>
    small(ui.TextInput({ a11yLabel: 'Kept', key: changed ? undefined : 'a' }), changed ? 'a' : undefined),
  'a key that moves between two scopes and the field': (changed) =>
    Column(
      Text('above'),
      small(small(ui.TextInput({ a11yLabel: 'Kept', key: changed ? undefined : 'b' }), changed ? 'b' : 'a'), changed ? 'a' : undefined),
    ),
  // Not kept: a scope of a control size is a node here, and the protocol has
  // no way to move what is mounted into one or out of it.
  'mounted again: a scope that comes and goes': (changed) => {
    const kept = ui.TextInput({ a11yLabel: 'Kept', key: 'a' });
    return Column(changed ? small(kept) : kept, other());
  },
  'mounted again: a scope around a row that comes and goes': (changed) =>
    List(
      () => ['Kept', 'Other'],
      (row) => (changed && row === 'Kept' ? small(input(row)) : input(row)),
      (row) => row,
    ),
  // Nor in Rust: a field alone is laid out in another way than one in a scope.
  'mounted again: a scope around the control of a field comes and goes': (changed) =>
    form(ui.Field({ label: 'Name', key: 'name' }, changed ? small(kept()) : kept()), field('Other')),
  'mounted again: a scope around the control of a row comes and goes': (changed) =>
    form(ui.LabeledContent({ label: 'Name', key: 'name' }, changed ? small(kept()) : kept()), field('Other')),
  // The way round it: the scope is always there, and only its size changes.
  'a scope that stays': (changed) => Column(sized(changed, ui.TextInput({ a11yLabel: 'Kept', key: 'a' })), other()),
  'a scope that stays, around a field without a key': (changed) => ui.VStack({}, Text('above'), sized(changed, kept()), other()),
  'a scope that stays, and builds what is in it': (changed) =>
    ui.VStack({}, sized(changed, built(() => sized(!changed, kept()))), Text('below')),
  'a scope that stays around a form': (changed) =>
    sized(changed, form(ui.Field({ label: 'Name' }, kept()), field('Other'))),
  'a scope that stays around a row': (changed) =>
    List(
      () => (changed ? ['New', 'Kept'] : ['Kept', 'Gone']),
      (row) => sized(changed, input(row)),
      (row) => row,
    ),
  'a scope that stays around the control of a field': (changed) =>
    form(...some(changed, field('New')), ui.Field({ label: 'Name' }, sized(changed, kept())), field('Other')),
  'a scope that stays around the control of a row': (changed) =>
    form(...some(changed, field('New')), ui.LabeledContent({ label: 'Name' }, sized(changed, kept())), field('Other')),
  'rows of one list key': (changed) =>
    List(
      () => (changed ? ['New', 'After', 'Kept'] : ['Kept', 'After']),
      (row) => ui.TextInput({ a11yLabel: row, key: row }),
      () => 7,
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

/** A scope that is built before what is in front of it is mounted asks for the focus there. */
const turn = signal(0);
const asked = createHandle();
const asks = Dyn(() => {
  const now = turn.get();
  const content = built(() => {
    if (now > 0) asked.focus();
    return Text('asks');
  });
  const scope = ui.ControlSizeScope({ controlSize: 'small' }, content);
  return ui.VStack({}, ui.TextInput({ a11yLabel: `Turn ${now}`, key: now, handle: asked }), scope);
});

/** What is in a scope changes by itself: then the scope goes by the key there now. */
const inner = signal('first');
const scopes = signal(false);
const byItself = Dyn(() => {
  const own = ui.ControlSizeScope({ controlSize: 'small' }, built(() => ui.TextInput({ a11yLabel: 'By itself', key: inner.get() })));
  return ui.VStack({}, ...some(scopes.get(), late('Another', undefined, 'first')), own);
});

/** Pickers, whose popups stay open while what is around them changes. */
const around = signal(0);
const day = signal('2026-12-15');
const colour = signal('#336699');
const second = signal('#336699');
const pickers = Dyn(() => {
  const now = around.get();
  return ui.VStack(
    {},
    ...some(now % 2 === 1, ui.Text({ text: 'A banner' })),
    ui.Field({ label: 'Due' }, ui.DatePicker({ value: day })),
    now < 4
      ? ui.ColorPicker({ a11yLabel: 'Paint', key: 'first', value: colour })
      : ui.ColorPicker({ a11yLabel: 'Paint', key: 'second', value: second }),
  );
});

/** Rows, and a select, whose menus stay open while what they read stays. */
const people = signal(['ada', 'bea', 'cyd']);
const verb = signal('Remove');
const turned = signal(0);
const did = signal('nothing');
const size = signal(0);
const menus = Dyn(() => {
  const now = turned.get();
  const rows = {
    items: people,
    key: (name: string) => name,
    contextMenu: [{ title: verb.get(), onInvoke: (names: string[]) => did.set(`${now}: ${names.join(' ')}`) }],
  };
  return ui.VStack(
    {},
    ...some(now % 2 === 1, ui.Text({ text: 'Another banner' })),
    ui.List({ ...rows, label: 'People', row: (name) => ({ title: `Person ${name}` }) }),
    ui.Table({
      ...rows,
      label: 'Native',
      height: 120,
      columns: [{ id: 'name', title: 'Name', cell: (name) => ({ text: name }) }],
    }),
    ui.Select({ a11yLabel: 'Size', items: ['Small', 'Large'], selected: size, controlStyle: 'themed' }),
  );
});

/** Two teams whose rows have the same keys, in each form that rows come in. */
const pair = () => ['ann', 'bob'];
const teams = [0, 1].map(() => ({
  signal: signal(pair()),
  store: new RowStore(pair()),
  array: pair(),
  closure: () => pair(),
  size: signal(0),
  colour: signal('#336699'),
}));
const nav = () => pair().map((key) => ({ key, title: `Nav ${key}` }));
const navs = [0, 1].map(() => ({ signal: signal(nav()), store: undefined, array: nav(), closure: nav }));
const forms = ['signal', 'store', 'array', 'closure'] as const;
const formAt = signal(0);
const team = signal(0);
const again = signal(0);
const keyed = signal(false);
/** What is open here is of one team: a rebuild leaves it, the other team closes it. */
const mates = Dyn(() => {
  const now = team.get() % 2;
  const form = forms[formAt.get() % forms.length];
  again.get();
  const rows = {
    items: form === 'closure' ? () => pair() : teams[now][form],
    key: (name: string) => name,
    contextMenu: [{ title: 'Remove', onInvoke: (gone: string[]) => did.set(`team ${now}: ${gone.join(' ')}`) }],
  };
  const key = (name: string) => (keyed.get() ? name : undefined);
  return ui.VStack(
    {},
    // The key of a list is its rows', so its own goes round it.
    small(ui.List({ ...rows, label: 'Mates', row: (name) => ({ title: `Mate ${name}` }) }), key('mates')),
    ui.Table({
      ...rows,
      label: 'Team',
      height: 120,
      columns: [{ id: 'name', title: 'Name', cell: (name) => ({ text: name }) }],
    }),
    ui.Sidebar({
      key: key('nav'),
      height: 120,
      items: form === 'closure' ? () => nav() : (navs[now][form] ?? navs[now].signal),
      contextMenu: rows.contextMenu,
    }),
    ui.Select({ a11yLabel: 'Team size', items: ['Few', 'Many'], selected: teams[now].size, controlStyle: 'themed' }),
    ui.ColorPicker({ a11yLabel: 'Team colour', value: teams[now].colour }),
  );
});

/** An app that switches between accounts whose records have the same keys. */
const account = signal(0);
const accounts = [0, 1].map(() => {
  const rgb = signal('#336699');
  return { store: new RowStore(pair()), rgb, shown: computed(() => rgb.get()) };
});
/** What gives the rows stays, and gives another store then. */
const stock = () => accounts[account.get()].store;
const plain = pair();
const held = signal(accounts[0].store);
const removes = [{ title: 'Remove', onInvoke: (gone: string[]) => did.set(`account ${account.peek()}: ${gone.join(' ')}`) }];
const listed = (label: string, items: Parameters<typeof ui.List<string>>[0]['items']) =>
  ui.List({ items, key: (name) => name, label, row: (name) => ({ title: `${label} ${name}` }), contextMenu: removes });
const tabled = (label: string, items: typeof stock) =>
  ui.Table({
    items,
    key: (name) => name,
    label,
    height: 120,
    columns: [{ id: 'name', title: 'Name', cell: (name) => ({ text: name }) }],
    contextMenu: removes,
  });
/** In the menu bar: a click would take the focus from a half typed code, which is then done. */
const commands = {
  groups: [
    {
      group: { title: 'Account' },
      items: [
        {
          id: 'account.switch',
          title: 'Switch',
          onInvoke: () => {
            account.set(1 - account.peek());
            held.set(accounts[account.peek()].store);
          },
        },
      ],
    },
  ],
};
const switched = () =>
  ui.VStack(
    {},
    listed('Stock', stock),
    listed('Held', held),
    tabled('Stocked', stock),
    // A new closure each time, of the store or array there was.
    Dyn(() => {
      again.get();
      return ui.VStack({}, listed('Fresh', () => accounts[0].store), listed('Plain', () => plain));
    }),
    // The layout changes with the account, so what is around the picker is
    // built again in the same batch.
    Dyn(() => {
      const now = account.get();
      const { rgb } = accounts[now];
      const picker = ui.ColorPicker({ a11yLabel: 'Account colour', value: rgb, onChange: (hex) => did.set(`${now} is ${hex}`) });
      return sized(now === 1, picker);
    }),
    Dyn(() => {
      const now = account.get();
      return ui.ColorPicker({ a11yLabel: 'Shown colour', value: accounts[now].shown, onChange: (hex) => did.set(`${now} shows ${hex}`) });
    }),
  );

run({ title: 'Stable', width: 700, height: 3400, commands }, () =>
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
    ui.Button({ label: 'Turn', onInvoke: () => turn.set(turn.peek() + 1) }),
    asks,
    ui.Button({ label: 'Inner', onInvoke: () => inner.set('second') }),
    ui.Button({ label: 'Scopes', onInvoke: () => scopes.set(!scopes.peek()) }),
    byItself,
    ui.Button({ label: 'Around', onInvoke: () => around.set(around.peek() + 1) }),
    pickers,
    ui.Button({ label: 'Again', onInvoke: () => turned.set(turned.peek() + 1) }),
    ui.Button({ label: 'Insert', onInvoke: () => people.set([`new ${people.peek().length}`, ...people.peek()]) }),
    ui.Button({ label: 'Drop ada', onInvoke: () => people.set(people.peek().filter((name) => name !== 'ada')) }),
    ui.Button({ label: 'Form', onInvoke: () => formAt.set(formAt.peek() + 1) }),
    ui.Button({ label: 'Other team', onInvoke: () => team.set(team.peek() + 1) }),
    ui.Button({ label: 'Same team', onInvoke: () => again.set(again.peek() + 1) }),
    ui.Button({ label: 'Keys', onInvoke: () => keyed.set(!keyed.peek()) }),
    ui.Button({ label: 'Another verb', onInvoke: () => verb.set('Delete') }),
    menus,
    mates,
    switched(),
    Dyn(() => Text(`did ${did.get()}, size ${size.get()}`)),
    Dyn(() => Text(`${day.get()} ${colour.get()} ${second.get()}`)),
    // Another case is another view: one of these for each.
    List(
      () => [names[at.get()]],
      (name) => Dyn(() => cases[name](changed.get())),
      (name) => name,
    ),
  ),
);
