// Notes, in React: the twin of examples/showcase-notes.ts. One set of commands
// for the menu bar, the toolbar, the rows' menus and the buttons; lists whose
// selection the state holds; an editor; an alert that can be told not to ask
// again; a toast with Undo; two dialogs; a search; and a narrow window that
// shows either the notes or the note.
//
// The state is one value in a signal, and a function for each thing that can
// be done to it, because the commands are not in a component and need it too.
// (Zustand, Jotai and other such libraries do as well.)
//
// On Bun:   bun ../aluminium-bun/bin/alu-bun.js run examples/showcase-notes.tsx
// On Node:  npm run build:examples
//           node ../aluminium-node/bin/alu-node.js run dist/showcase-notes.js
// Without a window: the same, with --headless.

import { StrictMode, useEffect, useRef, useState, type RefObject } from 'react';
import {
  Button, computed, Dialog, EmptyState, Field, invokeCommand, List, NavigationSplit, Page, Pane, run, Select, showAlert,
  showToast, Sidebar, signal, SplitView, StatusBar, Surface, Text, TextArea, TextInput, useSignal, useWindow, useWindowSize, VStack,
} from '@able.online/aluminium-react';

// --- Dates -------------------------------------------------------------------

/** A day, as `2026-12-13`: the order of the text is the order of the days. */
type Day = string;

/** Fixed, as the sample data is: every run shows the same. */
const TODAY: Day = '2026-12-13';
const MONTHS = [
  'January', 'February', 'March', 'April', 'May', 'June', 'July',
  'August', 'September', 'October', 'November', 'December',
];

/** "12 Dec". */
function shortDay(day: Day): string {
  const [, month, date] = day.split('-').map(Number) as [number, number, number];
  return `${date} ${MONTHS[month - 1]!.slice(0, 3)}`;
}

/** "12 December 2026". */
function longDay(day: Day): string {
  const [year, month, date] = day.split('-').map(Number) as [number, number, number];
  return `${date} ${MONTHS[month - 1]} ${year}`;
}

// --- State -------------------------------------------------------------------

interface Folder {
  id: number;
  name: string;
}

interface Note {
  id: number;
  folder: number;
  title: string;
  body: string;
  edited: Day;
  /** The order of edits within a day: higher is more recent. */
  seq: number;
}

/** Where deleted notes go, and can be restored from. */
const TRASH = 0;

const SAMPLE: [folder: number, title: string, body: string, day: Day][] = [
  [1, 'Design review', 'Agenda for Thursday\n- Wave 4 captures\n- Fluent flip\n- Open questions', '2026-12-12'],
  [1, 'Release notes', 'Draft of the 0.4 notes: shell components, platform defaults, the gallery.', '2026-12-07'],
  [1, 'Offsite ideas', 'A boat. No laptops. Someone else cooks.', '2026-12-03'],
  [1, 'Hiring loop', 'Two design engineers, one Windows specialist.', '2026-11-26'],
  [1, 'Quarterly goals', 'Ship wave 4. Bindings for Node and Bun. Fewer flaky tests.', '2026-11-02'],
  [2, 'Groceries', 'Oats, lemons, coffee, parmesan, basil', '2026-12-11'],
  [2, 'Books to read', 'The Design of Everyday Things\nThinking with Type', '2026-12-01'],
  [2, 'Garden plan', 'Tulips by the fence in October; move the rosemary.', '2026-10-18'],
  [2, 'Trip to Lisbon', 'Tram 28 early, pastéis in Belém, the tile museum.', '2026-09-05'],
  [3, 'Sourdough', '500 g flour, 350 g water, 100 g starter, 10 g salt. Fold every 30 minutes.', '2026-12-09'],
  [3, 'Weeknight dal', 'Red lentils, turmeric, cumin, a tin of tomatoes, lemon at the end.', '2026-11-20'],
];

const FIRST = {
  folders: [{ id: 1, name: 'Work' }, { id: 2, name: 'Personal' }, { id: 3, name: 'Recipes' }] as readonly Folder[],
  notes: SAMPLE.map(([folder, title, body, edited], i) => ({ id: i + 1, folder, title, body, edited, seq: 0 })) as readonly Note[],
  /** The folder shown; null is all notes. */
  place: 1 as number | null,
  selected: 1 as number | null,
  search: '',
  /** The note edited in this session ("Edited just now"). */
  editedNow: null as number | null,
  /** In a narrow window: the note is shown, not the notes. */
  detailShown: false,
  sidebarHidden: false,
  confirmDelete: true,
  dialog: null as { kind: 'folder' } | { kind: 'move'; note: Note } | null,
};
type State = typeof FIRST;

const state = signal(FIRST);
const set = (change: Partial<State>) => state.update((now) => ({ ...now, ...change }));
let last = SAMPLE.length;
const next = () => ++last;

const displayTitle = (note: Note) => note.title.trim() || 'New Note';
const noteOf = ({ notes }: State, id: number | null) => notes.find((n) => n.id === id);
const inPlace = (note: Note, place: number | null) => (place === null ? note.folder !== TRASH : note.folder === place);

/** What is listed: the folder's notes, or those of every folder that match the search. */
function listed({ notes, place, search }: State): Note[] {
  const query = search.trim().toLowerCase();
  const matches = (n: Note) => n.folder !== TRASH && `${n.title}\n${n.body}`.toLowerCase().includes(query);
  return notes
    .filter((n) => (query ? matches(n) : inPlace(n, place)))
    .sort((a, b) => (a.edited === b.edited ? b.seq - a.seq : a.edited < b.edited ? 1 : -1));
}

/** `now` with other notes. If the selected one leaves the list, its neighbour is selected. */
function withNotes(now: State, notes: readonly Note[]): State {
  const after = { ...now, notes };
  const shown = listed(after);
  if (now.selected === null || shown.some((n) => n.id === now.selected)) return after;
  const before = listed(now);
  const at = before.findIndex((n) => n.id === now.selected);
  const near = [...before.slice(at + 1), ...before.slice(0, Math.max(at, 0)).reverse()].find((n) => shown.some((s) => s.id === n.id));
  return { ...after, selected: near?.id ?? null };
}

const change = (id: number, how: Partial<Note>) =>
  state.update((now) => withNotes(now, now.notes.map((n) => (n.id === id ? { ...n, ...how } : n))));

/** The user edited the note. */
function edit(id: number, how: Partial<Note>) {
  change(id, { ...how, edited: TODAY, seq: next() });
  set({ editedNow: id });
}

function goTo(place: number | null) {
  state.update((now) => {
    const there = { ...now, place };
    return listed(there).some((n) => n.id === now.selected) ? there : { ...there, selected: null };
  });
}

const openNote = (id: number) => set({ selected: id, detailShown: true });

function newNote() {
  const { folders, place, notes } = state.peek();
  const folder = folders.some((f) => f.id === place) ? place! : folders[0]!.id;
  const id = next();
  set({
    notes: [...notes, { id, folder, title: '', body: '', edited: TODAY, seq: next() }],
    place: place === null ? null : folder,
    search: '',
    selected: id,
    editedNow: id,
    detailShown: true,
  });
}

/** To the Trash, with Undo, and from there for good. */
function deleteNote({ id, folder }: Note) {
  // Not if it was moved or deleted since the user was asked.
  if (noteOf(state.peek(), id)?.folder !== folder) return;
  if (folder === TRASH) {
    state.update((now) => withNotes(now, now.notes.filter((n) => n.id !== id)));
    showToast('Note deleted');
    return;
  }
  change(id, { folder: TRASH });
  showToast({ message: 'Note moved to Trash', action: { title: 'Undo', onInvoke: () => restore(id, folder) } });
}

/** Undo: back into its folder, and shown. */
function restore(id: number, folder: number) {
  if (noteOf(state.peek(), id)?.folder !== TRASH) return;
  change(id, { folder });
  if (!listed(state.peek()).some((n) => n.id === id)) set({ search: '', place: folder });
  set({ selected: id });
}

async function confirmAndDelete() {
  const now = state.peek();
  const note = noteOf(now, now.selected);
  if (!note) return;
  if (now.confirmDelete) {
    const dontAsk = signal(false);
    const answer = await showAlert({
      title: `Delete “${displayTitle(note)}”?`,
      message: note.folder === TRASH ? 'You can’t undo this action.' : 'You can restore it from Trash.',
      style: 'warning',
      buttons: [{ title: 'Delete', role: 'destructive' }, { title: 'Cancel', role: 'cancel' }],
      suppression: { title: 'Don’t ask again', checked: dontAsk },
    });
    if (answer !== 0) return;
    if (dontAsk.peek()) set({ confirmDelete: false });
  }
  // The note that the alert named, whatever is selected now.
  deleteNote(note);
}

function askMove() {
  const now = state.peek();
  const note = noteOf(now, now.selected);
  if (note) set({ dialog: { kind: 'move', note } });
}

// --- Components --------------------------------------------------------------

/** Where the sidebar collapses, and the notes and the note take turns. */
const COMPACT_WIDTH = 600;

const ALL = 'all';
const inFolder = (id: number | '') => `folder-${id}`;

function Folders() {
  const { folders, notes, place } = useSignal(state);
  const badge = (at: number | null) => `${notes.filter((n) => inPlace(n, at)).length}`;
  return (
    <Surface role="sidebar" grow>
      <Sidebar
        label="Folders"
        grow
        items={[
          { key: ALL, title: 'All Notes', icon: 'document', section: 'Library', badge: badge(null) },
          ...folders.map((f) => ({ key: inFolder(f.id), title: f.name, icon: 'folder' as const, section: 'Library', badge: badge(f.id) })),
          { key: inFolder(TRASH), title: 'Trash', icon: 'delete', badge: badge(TRASH) },
        ]}
        selected={place === null ? ALL : inFolder(place)}
        onSelect={(key) => key !== null && goTo(key === ALL ? null : Number(key.slice(inFolder('').length)))}
        footerAction={<Button label="New Folder" buttonStyle="plain" onInvoke={() => invokeCommand('folder.new')} />}
      />
    </Surface>
  );
}

const noteId = (note: Note) => note.id;
const noteRow = (note: Note) => ({
  title: displayTitle(note),
  subtitle: `${shortDay(note.edited)} · ${note.body.split('\n')[0] || 'No additional text'}`,
});

/** The notes of the folder. `compact`: a click opens one, and none stays selected. */
function NoteList({ compact }: { compact: boolean }) {
  const now = useSignal(state);
  const query = now.search.trim();
  return (
    <VStack grow gap={0}>
      <Page contentWidth="full" scroll="never" grow={false}>
        <Text role="headline">
          {query ? 'Search Results' : now.place === TRASH ? 'Trash' : now.folders.find((f) => f.id === now.place)?.name ?? 'All Notes'}
        </Text>
      </Page>
      <List
        // Another folder is another list: a click on its way was for the one before.
        key={query ? 'search' : now.place}
        label="Notes"
        grow
        items={listed(now)}
        rowKey={noteId}
        row={noteRow}
        selection={compact ? null : now.selected}
        onSelect={(id) => (compact ? id !== null && openNote(id) : set({ selected: id }))}
        onActivate={([id]) => id !== undefined && openNote(id)}
        contextMenu={compact ? undefined : ['note.move', { separator: true }, 'note.delete']}
        empty={
          <EmptyState
            icon={query ? 'magnifyingglass' : 'folder'}
            title={query ? `No Results for “${query}”` : 'No Notes'}
            message={query ? 'Check the spelling or try another search.' : 'Notes in this folder appear here.'}
          />
        }
      />
    </VStack>
  );
}

/**
 * One note. It is shown with the note's id as its key, so what was typed for
 * the one before is never in it. Who writes goes on writing in the note that
 * is there next: `writing` outlives the editor.
 */
function Editor({ note, back, writing }: { note: Note; back: boolean; writing: RefObject<boolean> }) {
  return (
    <Page contentWidth="full" scroll="never" gap="related">
      {back && <Button label="Back" buttonStyle="plain" testId="nav.back" onInvoke={() => set({ detailShown: false })} />}
      <Text role="footnote" color="secondaryLabel" align="center" testId="editor.date">{longDay(note.edited)}</Text>
      <TextInput
        width="100%"
        a11yLabel="Title"
        placeholder="Title"
        testId="editor.title"
        text={note.title}
        onInput={(title) => edit(note.id, { title })}
      />
      <TextArea
        grow
        width="100%"
        borderless
        fontSize={14}
        a11yLabel="Note"
        testId="editor.body"
        autoFocus={writing.current}
        text={note.body}
        onInput={(body) => edit(note.id, { body })}
        onFocus={(focused) => (writing.current = focused)}
      />
    </Page>
  );
}

function Detail({ back }: { back: boolean }) {
  const now = useSignal(state);
  const note = noteOf(now, now.selected);
  const writing = useRef(false);
  if (note) return <Editor key={note.id} note={note} back={back} writing={writing} />;
  return (
    <EmptyState
      icon="square.and.pencil"
      title="No Note Selected"
      message="Select a note, or create a new one."
      action="New Note"
      onInvoke={() => invokeCommand('note.new')}
    />
  );
}

function Content() {
  const { detailShown, selected } = useSignal(state);
  const compact = useWindowSize().width < COMPACT_WIDTH;
  if (compact) return detailShown && selected !== null ? <Detail back /> : <NoteList compact />;
  return (
    <SplitView grow>
      <Pane size={220} min={180} max={320}><NoteList compact={false} /></Pane>
      <Pane min={180}><Detail back={false} /></Pane>
    </SplitView>
  );
}

function NewFolder() {
  const [name, setName] = useState('');
  const close = (action: number | null) => {
    set({ dialog: null });
    if (action !== 0) return;
    const id = next();
    state.update((now) => ({ ...now, folders: [...now.folders, { id, name: name.trim() || 'Untitled Folder' }] }));
    goTo(id);
  };
  return (
    <Dialog title="New Folder" actions={[{ title: 'Create', role: 'default' }, { title: 'Cancel', role: 'cancel' }]} onClose={close}>
      <TextInput autoFocus a11yLabel="Folder name" placeholder="Name" text={name} onInput={setName} />
    </Dialog>
  );
}

function MoveNote({ note }: { note: Note }) {
  const targets = useSignal(state).folders.filter((f) => f.id !== note.folder);
  const [choice, setChoice] = useState(0);
  const close = (action: number | null) => {
    set({ dialog: null });
    if (action !== 0) return;
    const folder = targets[choice]!;
    change(note.id, { folder: folder.id });
    showToast(`Moved to ${folder.name}`);
  };
  return (
    <Dialog title="Move to Folder" actions={[{ title: 'Move', role: 'default' }, { title: 'Cancel', role: 'cancel' }]} onClose={close}>
      <Field label="Folder">
        <Select items={targets.map((f) => f.name)} selected={choice} onSelect={setChoice} />
      </Field>
    </Dialog>
  );
}

function Notes() {
  const now = useSignal(state);
  const window = useWindow();
  const place = now.place === TRASH ? 'Trash' : now.folders.find((f) => f.id === now.place)?.name ?? 'All Notes';
  useEffect(() => window.setTitle(`Notes — ${place}`), [window, place]);

  const note = noteOf(now, now.selected);
  const count = listed(now).length;
  return (
    <VStack grow gap={0}>
      <NavigationSplit
        grow
        // Toggle Sidebar collapses the split as a narrow window does.
        collapseBelow={now.sidebarHidden ? 1e6 : COMPACT_WIDTH}
        sidebar={<Folders />}
        content={<Content />}
      />
      <StatusBar
        leading={<Text testId="status.count">{count === 1 ? '1 note' : `${count} notes`}</Text>}
        trailing={
          <Text testId="status.edited">
            {note ? (now.editedNow === note.id ? 'Edited just now' : `Edited ${longDay(note.edited)}`) : ''}
          </Text>
        }
      />
      {now.dialog?.kind === 'folder' && <NewFolder />}
      {now.dialog?.kind === 'move' && <MoveNote note={now.dialog.note} />}
    </VStack>
  );
}

// --- The window --------------------------------------------------------------

const hasSelection = computed(() => noteOf(state.get(), state.get().selected) !== undefined);
/** The toolbar's search field writes its text here. */
const search = Object.assign(computed(() => state.get().search), { set: (text: string) => set({ search: text }) });

run({
  title: 'Notes',
  width: 1000,
  height: 640,
  minWidth: 400,
  minHeight: 480,
  commands: {
    standard: true,
    groups: [
      {
        group: 'file',
        items: [
          { id: 'note.new', title: 'New Note', icon: 'edit', shortcut: 'primary+n', help: 'Create a note in this folder', onInvoke: newNote },
          { id: 'folder.new', title: 'New Folder', icon: 'folder', shortcut: 'primary+shift+n', onInvoke: () => set({ dialog: { kind: 'folder' } }) },
        ],
      },
      {
        group: { title: 'Note' },
        items: [
          {
            id: 'note.delete',
            title: 'Delete',
            icon: 'delete',
            shortcut: 'delete',
            role: 'destructive',
            help: 'Move the note to the Trash',
            enabled: () => hasSelection.get(),
            onInvoke: confirmAndDelete,
          },
          { id: 'note.move', title: 'Move to Folder…', icon: 'folder-open', enabled: () => hasSelection.get(), onInvoke: askMove },
        ],
      },
      {
        group: 'view',
        items: [{
          id: 'view.sidebar',
          title: 'Toggle Sidebar',
          icon: 'sidebar',
          checked: () => !state.get().sidebarHidden,
          onInvoke: () => set({ sidebarHidden: !state.peek().sidebarHidden }),
        }],
      },
    ],
  },
  toolbar: [
    { command: 'note.new', placement: 'primary' },
    { command: 'note.delete', placement: 'primary' },
    { search, prompt: 'Search' },
  ],
}, <StrictMode><Notes /></StrictMode>);
