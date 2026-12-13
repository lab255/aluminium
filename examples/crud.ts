// Contacts — the classic 7GUIs CRUD example, in TypeScript. A direct port of
// examples/crud-rs: a filterable contact list with selection, Create/Update/
// Delete actions with reactive enabled() bindings, and a responsive body
// that stacks the list above the form at compact width and puts them side by
// side at medium+. All state lives outside the Dyn, so resizing loses
// nothing.
//
// Run natively:            cargo run -p alu -- run examples/crud.ts
// Validate without a GUI:  cargo run -p alu -- run examples/crud.ts --headless

// Layout values are the default macOS theme's, as the Rust twin gets them
// from tokens (window margin 20, group spacing 20, control spacing 8, button
// spacing 12) until the design kit reaches TypeScript (WS-8 Phase D).

import {
  signal,
  computed,
  Column,
  Row,
  Text,
  Button,
  TextInput,
  Scroll,
  Dyn,
  Show,
  List,
  useBreakpoint,
  run,
} from 'aluminium';

/** One contact. Plain data — the UI re-renders from the array signal. */
interface Contact {
  id: number;
  name: string;
  surname: string;
}

run({ title: 'Contacts', width: 560, height: 420, minWidth: 340, minHeight: 380 }, () => {
  const bp = useBreakpoint();

  // ---- State ----------------------------------------------------------
  // Everything lives here, OUTSIDE the responsive Dyn below: a breakpoint
  // flip rebuilds the widgets but loses no data.
  const contacts = signal<Contact[]>([
    { id: 1, name: 'Emil', surname: 'Hans' },
    { id: 2, name: 'Max', surname: 'Mustermann' },
    { id: 3, name: 'Roman', surname: 'Tisch' },
    { id: 4, name: 'Erika', surname: 'Mustermann' },
    { id: 5, name: 'John', surname: 'Doe' },
  ]);
  const nextId = signal(6);
  const filter = signal('');
  const selected = signal<number | null>(null);
  const draftName = signal('');
  const draftSurname = signal('');

  // ---- Derived values -------------------------------------------------
  // The visible slice of the list: case-insensitive surname-prefix match,
  // with computed()'s equality cutoff so the list only re-renders when the
  // visible set actually changes. If the filter hides the selected contact
  // it stays selected — it just isn't visible.
  const visible = computed(() => {
    const prefix = filter.get().toLowerCase();
    return contacts.get().filter((c: Contact) => c.surname.toLowerCase().startsWith(prefix));
  });

  // Blank-draft check shared by the Create and Update enabled() bindings.
  const draftsFilled = () => draftName.get().trim() !== '' && draftSurname.get().trim() !== '';

  // ---- Actions --------------------------------------------------------
  const create = () => {
    const name = draftName.get().trim();
    const surname = draftSurname.get().trim();
    if (name === '' || surname === '') return;
    const id = nextId.get();
    nextId.set(id + 1);
    contacts.set([...contacts.get(), { id, name, surname }]);
    selected.set(id);
  };
  const update = () => {
    const id = selected.get();
    const name = draftName.get().trim();
    const surname = draftSurname.get().trim();
    if (id === null || name === '' || surname === '') return;
    contacts.set(contacts.get().map((c: Contact) => (c.id === id ? { ...c, name, surname } : c)));
  };
  const remove = () => {
    const id = selected.get();
    if (id === null) return;
    contacts.set(contacts.get().filter((c: Contact) => c.id !== id));
    selected.set(null);
    draftName.set('');
    draftSurname.set('');
  };

  // ---- Panes (rebuilt whenever the Dyn below re-runs) ------------------
  // One list row: a button that selects the contact and copies its fields
  // into the drafts (here, in the handler — not in an effect — so editing
  // the drafts never feeds back into the list). The label closure reads
  // `selected`, so a selection change patches just the affected buttons
  // instead of rebuilding the list; the unselected rows indent with spaces
  // to keep the labels aligned.
  const contactRow = (c: Contact) =>
    Button(() => `${selected.get() === c.id ? '▸ ' : '   '}${c.surname}, ${c.name}`).onClick(() => {
      selected.set(c.id);
      draftName.set(c.name);
      draftSurname.set(c.surname);
    });

  // The scrolling contact list, with an empty state that says *why* it is
  // empty: no contacts at all, or a filter that matches none of them.
  const contactList = () =>
    Scroll(
      Column(
        Show(
          () => visible.get().length === 0,
          () =>
            Text(() =>
              contacts.get().length === 0
                ? 'No contacts yet — use the form to add one.'
                : 'No contacts match the filter.',
            ).color({ system: 'secondaryLabel' }),
        ),
        List(
          () => visible.get(),
          (c: Contact) => contactRow(c),
        ),
      ).gap(4),
    );

  // The name form: labeled inputs two-way bound to the draft signals.
  const form = () =>
    Column(
      Column(Text('Name'), TextInput().placeholder('Name').bind(draftName)).gap(6),
      Column(Text('Surname'), TextInput().placeholder('Surname').bind(draftSurname)).gap(6),
    ).gap(8);

  return Column(
    // Filter row: the prefix applies live through the two-way binding.
    Row(Text('Filter:'), TextInput().placeholder('Surname prefix').bind(filter).grow())
      .gap(8)
      .align('center'),

    // Responsive body: only the arrangement lives inside the Dyn.
    Dyn(() =>
      bp.get() === 'compact'
        ? Column(contactList(), form()).gap(20)
        : Row(contactList().grow(), form().width(220))
            .gap(20)
            .align('stretch'),
    ).grow(),

    // Action row: each button enables itself only when it would do something.
    Row(
      Button('Create').onClick(create).enabled(draftsFilled),
      Button('Update')
        .onClick(update)
        .enabled(() => selected.get() !== null && draftsFilled()),
      Button('Delete')
        .onClick(remove)
        .enabled(() => selected.get() !== null),
    ).gap(12),
  )
    .padding(20)
    .gap(8);
});
