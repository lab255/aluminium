// Contacts, the classic 7GUIs CRUD example: the twin of examples/crud-rs. A
// filtered list beside a form that edits a draft of the selected contact, an
// alert before a contact goes, and a layout that stacks in a narrow window.
//
// Run natively:            cargo run -p alu -- run examples/crud.ts
// Validate without a GUI:  cargo run -p alu -- run examples/crud.ts --headless

import {
  batch, computed, createHandle, Dyn, effect, run, showAlert, signal, Spacer, ui, untrack, useBreakpoint,
} from '@able.online/aluminium';

interface Contact {
  id: number;
  name: string;
  surname: string;
}

const contacts = signal<Contact[]>([
  { id: 1, name: 'Emil', surname: 'Hans' },
  { id: 2, name: 'Max', surname: 'Mustermann' },
  { id: 3, name: 'Roman', surname: 'Tisch' },
  { id: 4, name: 'Erika', surname: 'Mustermann' },
  { id: 5, name: 'John', surname: 'Doe' },
]);
let nextId = 6;

const filter = signal('');
const selected = signal<number | null>(null);
/**
 * What the form edits: a contact by its id, a new one, or nothing. The
 * selection drives it, but it is a state of its own: a filter that hides the
 * selected row leaves no contact, not a new one with the old one's name.
 */
const editing = signal<number | 'new' | null>(null);
const draftName = signal('');
const draftSurname = signal('');
/** A new contact's form comes next in place of another's, whose fields take the
 *  keyboard with them: the user starts in it. */
let starts = false;
/** Which form it is. A contact that was just created goes on in the form of the new one. */
let forms = 0;
let created: number | null = null;
/** Delete… waits for the answer it asked for, so there is never a second alert. */
const confirming = signal(false);

const editedContact = () => contacts.get().find((c) => c.id === editing.get());
const isContact = () => typeof editing.get() === 'number';

/** The drafts, trimmed, if both are filled in. */
function draft() {
  const [name, surname] = [draftName.get().trim(), draftSurname.get().trim()];
  return name && surname ? { name, surname } : null;
}

function edit(what: number | 'new' | null, name = '', surname = '') {
  if (what !== created) forms++;
  created = null;
  batch(() => {
    editing.set(what);
    draftName.set(name);
    draftSurname.set(surname);
  });
}

function startNew() {
  starts = typeof editing.peek() === 'number';
  batch(() => {
    edit('new');
    selected.set(null);
  });
}

function create() {
  const filled = untrack(draft);
  if (editing.peek() !== 'new' || !filled) return;
  batch(() => {
    // A filter that would hide the new contact goes, so the selection shows.
    if (!filled.surname.toLowerCase().startsWith(filter.peek().toLowerCase())) filter.set('');
    const id = nextId++;
    contacts.update((all) => [...all, { id, ...filled }]);
    created = id;
    selected.set(id);
  });
}

function save() {
  const filled = untrack(draft);
  const id = editing.peek();
  if (filled) contacts.update((all) => all.map((c) => (c.id === id ? { id, ...filled } : c)));
}

async function confirmDelete() {
  const contact = untrack(editedContact);
  if (!contact || confirming.peek()) return;
  confirming.set(true);
  const answer = await showAlert({
    title: `Delete ${contact.name} ${contact.surname}?`,
    message: 'You can’t undo this action.',
    style: 'warning',
    buttons: [{ title: 'Delete', role: 'destructive' }, { title: 'Cancel', role: 'cancel' }],
  });
  batch(() => {
    confirming.set(false);
    if (answer !== 0) return;
    contacts.update((all) => all.filter((c) => c.id !== contact.id));
    selected.set(null);
    edit(null);
  });
}

/** By surname, then by name: those whose surname starts with the filter. */
const visible = computed(() => {
  const prefix = filter.get().toLowerCase();
  const order = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);
  return contacts.get()
    .filter((c) => c.surname.toLowerCase().startsWith(prefix))
    .sort((a, b) => order(a.surname, b.surname) || order(a.name, b.name));
});

const none = () => contacts.get().length === 0;

function contactList(grow?: boolean) {
  return ui.VStack({ grow },
    ui.HStack({},
      ui.TextInput({
        placeholder: 'Filter by surname',
        text: filter,
        a11yLabel: 'Filter by surname',
        grow: true,
      }),
    ),
    ui.List({
      label: 'Contacts',
      items: visible,
      key: (c) => c.id,
      row: (c) => `${c.name} ${c.surname}`,
      selection: selected,
      empty: ui.EmptyState({
        title: () => (none() ? 'No Contacts' : 'No Results'),
        message: () => (none() ? 'Contacts you add appear here.' : 'No surname starts with that.'),
      }),
    }),
  );
}

/** `key`: each contact has a form with fields of its own, so what was typed for the
 *  one before is never in its draft. */
function form(key: number) {
  const firstName = createHandle();
  if (starts) firstName.focus();
  starts = false;
  return ui.VStack({ key, grow: true, gap: 'group' },
    ui.Form({},
      ui.Section({ title: 'Name' },
        ui.Field({ label: 'First name' }, ui.TextInput({ placeholder: 'Name', text: draftName, handle: firstName })),
        ui.Field({ label: 'Surname', help: 'Used to sort and filter the list.' },
          ui.TextInput({ placeholder: 'Surname', text: draftSurname })),
      ),
    ),
    Spacer(),
    // Each is enabled only while it would do something.
    ui.HStack({ gap: 'button' },
      ui.Button({
        label: 'Delete…',
        onInvoke: confirmDelete,
        enabled: () => isContact() && !confirming.get(),
      }),
      Spacer(),
      ui.Button({
        label: 'New',
        onInvoke: startNew,
        enabled: () => isContact() || draftName.get() !== '' || draftSurname.get() !== '',
      }),
      ui.Button({
        label: 'Save',
        onInvoke: save,
        enabled: () => {
          const c = editedContact();
          return !!c && !!draft() && (c.name !== draftName.get() || c.surname !== draftSurname.get());
        },
      }),
      ui.Button({
        label: 'Create',
        onInvoke: create,
        enabled: () => editing.get() === 'new' && !!draft(),
      }),
    ),
  );
}

/** The form, or a word on what it is for. */
function editor() {
  return Dyn(() => {
    const what = editing.get();
    return what === null
      ? ui.EmptyState({
          title: 'No Contact Selected',
          message: 'Select a contact to edit it.',
          action: 'New Contact',
          onInvoke: startNew,
        })
      : form(forms);
  });
}

run({
  title: 'Contacts',
  width: 640,
  height: 440,
  minWidth: 360,
  minHeight: 440,
  commands: {
    standard: true,
    groups: [
      {
        group: 'file',
        items: [{ id: 'contact.new', title: 'New Contact', shortcut: 'primary+n', onInvoke: startNew }],
      },
      {
        group: 'edit',
        items: [{
          id: 'contact.delete',
          title: 'Delete Contact…',
          role: 'destructive',
          enabled: () => isContact() && !confirming.get(),
          onInvoke: confirmDelete,
        }],
      },
    ],
  },
}, () => {
  // The form follows the selection. Only that is tracked, so typing in the
  // form never comes back through the list. A new contact being written stays.
  effect(() => {
    const id = selected.get();
    untrack(() => {
      const contact = contacts.get().find((c) => c.id === id);
      if (contact) edit(contact.id, contact.name, contact.surname);
      else if (editing.get() !== 'new') edit(null);
    });
  });

  const breakpoint = useBreakpoint();
  return ui.Page({},
    Dyn(() => (breakpoint.get() === 'compact'
      ? ui.VStack({ grow: true, gap: 'group' }, contactList(true), editor())
      : ui.HStack({ grow: true, gap: 'group', align: 'stretch' },
          ui.VStack({ width: 220 }, contactList(true)),
          editor().grow(),
        ))).grow(),
  );
});
