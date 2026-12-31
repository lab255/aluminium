// Notes: the twin of examples/showcase-notes, a document app. Folders in a
// sidebar, the folder's notes in a list and the selected note in an editor.
//
// * The commands are declared once: the menu bar, the toolbar, the list's
//   context menu and the buttons all name them by their ids.
// * Delete asks first, in an alert with a "Don't ask again" checkbox, and a
//   toast then offers Undo. New Folder and Move to Folder are dialogs.
// * Below the compact width the sidebar collapses, and the list and the
//   editor become a stack: choosing a note shows it, Back returns.
//
// The Rust app has a Settings window and a Share command, which copies the
// note to the clipboard. TypeScript has neither yet (docs/TYPESCRIPT.md,
// "Gaps"), nor the theme's values: the lengths that the Rust app takes from
// the theme are in points here.
//
// The sample data is fixed and "today" is a constant, so that every run
// shows the same.
//
// Run natively:            cargo run -p alu -- run examples/showcase-notes.ts
// Validate without a GUI:  cargo run -p alu -- run examples/showcase-notes.ts --headless

import {
  batch, Column, computed, createHandle, Dyn, effect, invokeCommand, onCleanup, Row, run, Show, showAlert, showDialog, showToast,
  signal, TextArea, TextInput, ui, untrack, useWindow, useWindowSize,
} from '@able.online/aluminium';
import type { View } from '@able.online/aluminium';

// --- Dates -------------------------------------------------------------------

/** A day, as `2026-12-13`: the order of the text is the order of the days. */
type Day = string;

const TODAY: Day = '2026-12-13';
const MONTHS = [
  'January', 'February', 'March', 'April', 'May', 'June', 'July',
  'August', 'September', 'October', 'November', 'December',
];
const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];

const parts = (day: Day) => day.split('-').map(Number) as [number, number, number];

function daysAgo(day: Day): number {
  return Math.round((Date.parse(`${TODAY}T00:00:00Z`) - Date.parse(`${day}T00:00:00Z`)) / 86_400_000);
}

/** "Today", "Yesterday", a weekday in the last week, else the day and month. */
function shortDay(day: Day): string {
  const ago = daysAgo(day);
  if (ago === 0) return 'Today';
  if (ago === 1) return 'Yesterday';
  if (ago >= 2 && ago <= 6) return WEEKDAYS[new Date(`${day}T00:00:00Z`).getUTCDay()]!;
  const [year, month, date] = parts(day);
  const short = `${date} ${MONTHS[month - 1]!.slice(0, 3)}`;
  return year === parts(TODAY)[0] ? short : `${short} ${year}`;
}

/** "12 December 2026". */
function longDay(day: Day): string {
  const [year, month, date] = parts(day);
  return `${date} ${MONTHS[month - 1]} ${year}`;
}

// --- Data --------------------------------------------------------------------

interface Folder {
  id: number;
  name: string;
}

/** Where deleted notes go, and can be restored from. */
const TRASH = 0;

interface Note {
  id: number;
  folder: number;
  title: string;
  body: string;
  created: Day;
  edited: Day;
  /** The order of edits within a day: higher is more recent. */
  seq: number;
}

/** A sidebar destination: every note, or one folder's. */
type Place = 'all' | `folder.${number}`;
const inFolder = (id: number): Place => `folder.${id}`;

const displayTitle = (note: Note) => note.title.trim() || 'New Note';

/** The first line of the body, for the list. */
function snippet(note: Note): string {
  const line = note.body.split('\n').map((l) => l.trim()).find((l) => l !== '') ?? 'No additional text';
  return line.replace(/^(- )+/, '');
}

const matches = (note: Note, query: string) =>
  note.title.toLowerCase().includes(query) || note.body.toLowerCase().includes(query);

const folders = signal<Folder[]>([
  { id: TRASH, name: 'Trash' },
  { id: 1, name: 'Work' },
  { id: 2, name: 'Personal' },
  { id: 3, name: 'Recipes' },
]);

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

const notes = signal<Note[]>(
  SAMPLE.map(([folder, title, body, day], i) => ({ id: i + 1, folder, title, body, created: day, edited: day, seq: 0 })),
);

// --- State -------------------------------------------------------------------

const place = signal<Place | null>(inFolder(1));
const selected = signal<number | null>(1);
const search = signal('');
/** The search bar that Find reveals above the list. */
const searchBar = signal(false);
/** The note edited in this session ("Edited just now"). */
const editedNow = signal<number | null>(null);
const sidebarHidden = signal(false);
/** At the compact width: the editor is shown, not the list. */
const detailShown = signal(false);
const confirmDelete = signal(true);
const searchField = createHandle();
let nextNote = SAMPLE.length + 1;
let nextFolder = 4;
let nextSeq = 1;

const userFolders = () => folders.get().filter((f) => f.id !== TRASH);
const noteById = (id: number | null) => notes.get().find((n) => n.id === id);
const selectedNote = computed(() => noteById(selected.get()));
const hasSelection = () => selectedNote.get() !== undefined;

const inPlace = (note: Note, where: Place) =>
  (where === 'all' ? note.folder !== TRASH : inFolder(note.folder) === where);

const count = (where: Place) => String(notes.get().filter((n) => inPlace(n, where)).length);

function placeTitle(): string {
  const where = place.get();
  return folders.get().find((f) => inFolder(f.id) === where)?.name ?? 'All Notes';
}

/** What the list shows: the folder's notes, or those that match the search. */
const visible = computed(() => {
  const query = search.get().trim().toLowerCase();
  const where = place.get() ?? 'all';
  return notes.get()
    .filter((n) => (query ? n.folder !== TRASH && matches(n, query) : inPlace(n, where)))
    .sort((a, b) => (a.edited === b.edited ? b.seq - a.seq : a.edited < b.edited ? 1 : -1));
});
const isVisible = (id: number | null) => visible.peek().some((n) => n.id === id);

const change = (id: number, how: Partial<Note>) =>
  notes.update((all) => all.map((n) => (n.id === id ? { ...n, ...how } : n)));

/** The user edited the note. */
function edit(id: number, how: Partial<Note>) {
  batch(() => {
    change(id, { ...how, edited: TODAY, seq: nextSeq++ });
    editedNow.set(id);
  });
}

/** An empty note at the top of the folder, selected, with the search cleared. */
function newNote() {
  const where = place.peek();
  const folder = untrack(userFolders).find((f) => inFolder(f.id) === where) ?? untrack(userFolders)[0]!;
  const id = nextNote++;
  batch(() => {
    const day = { created: TODAY, edited: TODAY, seq: nextSeq++ };
    notes.update((all) => [...all, { id, folder: folder.id, title: '', body: '', ...day }]);
    if (where === inFolder(TRASH)) place.set(inFolder(folder.id));
    search.set('');
    selected.set(id);
    editedNow.set(id);
    detailShown.set(true);
  });
}

/** The note the selection goes to when `id` leaves the list. */
function neighbour(id: number): number | null {
  const shown = visible.peek();
  const at = shown.findIndex((n) => n.id === id);
  return at < 0 ? null : (shown[at + 1] ?? shown[at - 1])?.id ?? null;
}

/**
 * Delete the note, if it is still in `folder`, where it was when the user
 * asked: it goes to the Trash, with Undo, and from there for good.
 */
function deleteNote(id: number, folder: number) {
  if (untrack(() => noteById(id))?.folder !== folder) return;
  const next = neighbour(id);
  batch(() => {
    if (folder === TRASH) notes.update((all) => all.filter((n) => n.id !== id));
    else change(id, { folder: TRASH });
    if (selected.peek() === id) selected.set(next);
  });
  // The alert said that this cannot be undone, so nothing offers to.
  if (folder === TRASH) showToast('Note deleted');
  else showToast({ message: 'Note moved to Trash', action: { title: 'Undo', onInvoke: () => restore(id, folder) } });
}

/** Undo: back into its folder, and shown. Only if it is still in the Trash. */
function restore(id: number, folder: number) {
  if (untrack(() => noteById(id))?.folder !== TRASH) return;
  batch(() => {
    change(id, { folder });
    if (!isVisible(id)) search.set('');
    if (!isVisible(id)) place.set(inFolder(folder));
    selected.set(id);
  });
}

async function confirmAndDelete() {
  const note = selectedNote.peek();
  if (!note) return;
  if (confirmDelete.peek()) {
    // The checkbox counts only if the user confirms.
    const dontAsk = signal(false);
    const answer = await showAlert({
      title: `Delete “${displayTitle(note)}”?`,
      message: note.folder === TRASH ? 'You can’t undo this action.' : 'You can restore it from Trash.',
      style: 'warning',
      buttons: [{ title: 'Delete', role: 'destructive' }, { title: 'Cancel', role: 'cancel' }],
      suppression: { title: 'Don’t ask again', checked: dontAsk },
    });
    if (answer !== 0) return;
    if (dontAsk.peek()) confirmDelete.set(false);
  }
  // The note that the alert named, whatever is selected now.
  deleteNote(note.id, note.folder);
}

async function askMove() {
  const note = selectedNote.peek();
  if (!note) return;
  const targets = untrack(userFolders).filter((f) => f.id !== note.folder);
  if (targets.length === 0) return;
  const choice = signal(0);
  const dialog = showDialog({
    title: 'Move to Folder',
    content: () => ui.Field({ label: 'Folder' },
      ui.Select({ items: targets.map((f) => f.name), selected: choice, testId: 'move.folder' })),
    actions: [{ title: 'Move', role: 'default' }, { title: 'Cancel', role: 'cancel' }],
  });
  if ((await dialog.closed) !== 0) return;
  const folder = targets[choice.peek()]!;
  const next = neighbour(note.id);
  batch(() => {
    change(note.id, { folder: folder.id });
    if (!isVisible(note.id)) selected.set(next);
  });
  showToast(`Moved to ${folder.name}`);
}

async function askNewFolder() {
  const name = signal('');
  const field = createHandle();
  const dialog = showDialog({
    title: 'New Folder',
    content: () =>
      ui.TextInput({ text: name, placeholder: 'Name', a11yLabel: 'Folder name', testId: 'folder.name', handle: field }),
    actions: [{ title: 'Create', role: 'default' }, { title: 'Cancel', role: 'cancel' }],
  });
  field.focus();
  if ((await dialog.closed) !== 0) return;
  const id = nextFolder++;
  batch(() => {
    folders.update((all) => [...all, { id, name: name.peek().trim() || 'Untitled Folder' }]);
    place.set(inFolder(id));
  });
}

/** Reveal the search bar above the list, with the focus. */
function find() {
  batch(() => {
    searchBar.set(true);
    detailShown.set(false);
  });
  searchField.focus();
}

function openNote(id: number) {
  batch(() => {
    selected.set(id);
    detailShown.set(true);
  });
}

// --- The window --------------------------------------------------------------

/** Where the sidebar collapses, and the list and the editor stack. */
const COMPACT_WIDTH = 600;
/** The width of a sidebar in the Mac theme, which the list has too. */
const LIST = { min: 180, ideal: 220, max: 320 };

function sidebar(): View {
  // The action is on the sidebar's material, with the folders.
  return ui.Surface({ role: 'sidebar', grow: true },
    ui.Sidebar({
      label: 'Folders',
      selected: place as typeof place & { set(key: string | null): void },
      items: () => [
        { key: 'all', title: 'All Notes', icon: 'document', section: 'Library', badge: count('all') },
        ...userFolders().map((f) => ({
          key: inFolder(f.id),
          title: f.name,
          icon: 'folder' as const,
          section: 'Library',
          badge: count(inFolder(f.id)),
        })),
        { key: inFolder(TRASH), title: 'Trash', icon: 'delete', badge: count(inFolder(TRASH)) },
      ],
      grow: true,
    }),
    Row(
      ui.Button({ label: 'New Folder', buttonStyle: 'plain', onInvoke: () => invokeCommand('folder.new') }),
    ).padding(4),
  );
}

/**
 * The Mac's text field starts its text 2 points in, its text area 5: what the
 * title lacks, so a note's title and body have one text edge. (An app here is
 * not told its platform; showcase-notes in Rust has each one's.)
 */
const TITLE_MARGIN = 3;

/** `editor` with `side` more room at its left and right. */
function withMargins(side: number, editor: View) {
  return Column(editor).padding({ left: side, right: side });
}

/**
 * How tall the heading over the notes is, in the Mac theme: its insets, a line
 * of the headline and the gap before the search bar, then that field too.
 */
const HEAD = 36;
const SEARCH_BAR = 24;

/**
 * An empty state in the middle of a pane, below its first `top` points. The
 * room is one's with a message of three lines and a button, whatever this one
 * has: the icons and titles of two panes beside each other then start at one
 * height, though a message wraps in the narrow one.
 */
function inPane(top: number, empty: View): View {
  return Column(Row(empty).align('start').minHeight(EMPTY_STATE)).justify('center').padding({ top }).grow();
}
const EMPTY_STATE = 204;

/** The notes, selecting into `selection`; `menu` gives them a context menu. */
function noteList(selection: typeof selected, menu: boolean): View {
  const searching = () => search.get().trim() !== '';
  return ui.VStack({ grow: true, gap: 0 },
    // A small top inset: at the compact width the split's Show Sidebar row
    // above brings its own.
    Column(
      // Columns, not stacks, which move a label out by the room that a Mac has
      // round its text: a row's labels stay at its inset.
      Column(
        ui.Text({ text: () => (searching() ? 'Search Results' : placeTitle()), role: 'headline', wrap: true }),
        Show(() => searchBar.get(), () =>
          ui.HStack({ gap: 'control', align: 'center' },
            ui.TextInput({
              text: search,
              placeholder: 'Search all notes',
              a11yLabel: 'Search',
              testId: 'list.search',
              handle: searchField,
              grow: true,
            }),
            ui.Button({
              label: 'Done',
              buttonStyle: 'plain',
              testId: 'list.search.done',
              onInvoke: () => batch(() => {
                search.set('');
                searchBar.set(false);
              }),
            }),
          )),
      ).gap(8),
    // The heading starts where the rows' text does: 2 and 8 in.
    ).padding({ top: 4, left: 10, right: 12, bottom: 8 }).minHeight(HEAD),
    ui.List({
      label: 'Notes',
      items: visible,
      key: (n) => n.id,
      row: (n) => ({ title: displayTitle(n), subtitle: `${shortDay(n.edited)} · ${snippet(n)}` }),
      selection,
      onActivate: (ids) => {
        if (ids[0] !== undefined) openNote(ids[0]);
      },
      contextMenu: menu ? ['note.move', { separator: true }, 'note.delete'] : undefined,
      empty: inPane(0, ui.EmptyState({
        title: () => (searching() ? `No Results for “${search.get().trim()}”` : 'No Notes'),
        icon: () => (searching() ? 'magnifyingglass' : 'folder'),
        message: () => (searching() ? 'Check the spelling or try another search.' : 'Notes in this folder appear here.'),
        action: () => (searching() ? null : 'New Note'),
        onInvoke: () => invokeCommand('note.new'),
      })),
      grow: true,
    }),
  );
}

/** Which field of the editor the user types in. */
type Field = 'title' | 'body';
let typing: Field | null = null;
const follows = (field: Field) => (focused: boolean) => {
  if (focused) typing = field;
  else if (typing === field) typing = null;
};

/** The selected note; `back` leads its page at the compact width. */
function editor(back: boolean): View {
  onCleanup(() => (typing = null));
  return Dyn(() => {
    const id = selected.get();
    if (untrack(() => noteById(id)) === undefined) {
      typing = null;
      // As far down as the list's own, which is under its heading.
      return inPane(searchBar.get() ? HEAD + SEARCH_BAR : HEAD, ui.EmptyState({
        title: 'No Note Selected',
        icon: 'square.and.pencil',
        message: 'Select a note, or create a new one.',
        action: 'New Note',
        onInvoke: () => invokeCommand('note.new'),
      }));
    }
    const note = () => noteById(id);
    // Each note has fields of its own (the key), so what was typed for the one before
    // is never in it. The user types on in the same place all the same.
    const fields = { title: createHandle(), body: createHandle() };
    if (typing) fields[typing].focus();
    // A full-width page: a readable column would leave the pane's sides
    // empty. It does not scroll; its text area does.
    const page = ui.Page({ key: id!, contentWidth: 'full', scroll: 'never', gap: 'related', margin: back ? 0 : undefined },
      back && ui.Button({
        label: 'Back',
        buttonStyle: 'plain',
        testId: 'nav.back',
        onInvoke: () => detailShown.set(false),
      }),
      ui.Text({
        text: () => longDay(note()?.edited ?? TODAY),
        role: 'footnote',
        color: 'secondaryLabel',
        align: 'center',
        testId: 'editor.date',
      }),
      // The builders, for a text size of the app's own. A text control has a
      // width of its own, so these ask for the page's.
      ui.VStack({ handle: fields.title }, withMargins(TITLE_MARGIN,
        TextInput()
          .value(() => note()?.title ?? '')
          .onInput((title) => edit(id!, { title }))
          .placeholder('Title')
          .accessibilityLabel('Title')
          // On the page, as the body is: one document, not two fields.
          .borderless()
          .testId('editor.title')
          .width('100%')
          .onFocus(follows('title'))
          .fontSize(17),
      )),
      ui.VStack({ handle: fields.body, grow: true }, withMargins(0,
        TextArea()
          .text(() => note()?.body ?? '')
          .onInput((body) => edit(id!, { body }))
          .accessibilityLabel('Note')
          .borderless()
          .testId('editor.body')
          .width('100%')
          .onFocus(follows('body'))
          .fontSize(14)
          .grow(),
      ).grow()),
    );
    // Back sits just under the split's Show Sidebar row, which brings its own
    // padding: the page's top margin would double it.
    return back ? Column(page).padding({ top: 4, left: 20, right: 20, bottom: 20 }).grow() : page;
  }).grow();
}

function content(): View {
  const size = useWindowSize();
  const compact = computed(() => size.get().width < COMPACT_WIDTH);
  return Dyn(() => {
    if (!compact.get()) {
      return ui.SplitView({ grow: true },
        ui.Pane({ size: LIST.ideal, min: LIST.min, max: LIST.max }, noteList(selected, true)),
        ui.Pane({ min: LIST.min }, editor(false)),
      );
    }
    if (detailShown.get() && selected.get() !== null) return editor(true);
    // A click opens a note, the selected one too, which stays selected
    // after Back: so the list picks into a signal of its own.
    const pick = signal<number | null>(null);
    effect(() => {
      const id = pick.get();
      if (id !== null) untrack(() => openNote(id));
    });
    return noteList(pick, false);
  }).grow();
}

function edited(): string {
  const note = selectedNote.get();
  if (!note) return '';
  return editedNow.get() === note.id ? 'Edited just now' : `Edited ${longDay(note.edited)}`;
}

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
          {
            id: 'note.new',
            title: 'New Note',
            icon: 'edit',
            shortcut: 'primary+n',
            help: 'Create a note in this folder',
            onInvoke: newNote,
          },
          { id: 'folder.new', title: 'New Folder', icon: 'folder', shortcut: 'primary+shift+n', onInvoke: askNewFolder },
        ],
      },
      { group: 'edit', items: [{ id: 'edit.find', title: 'Find', icon: 'search', shortcut: 'primary+f', onInvoke: find }] },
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
            enabled: hasSelection,
            onInvoke: confirmAndDelete,
          },
          { id: 'note.move', title: 'Move to Folder…', icon: 'folder-open', enabled: hasSelection, onInvoke: askMove },
        ],
      },
      {
        group: 'view',
        items: [{
          id: 'view.sidebar',
          title: 'Toggle Sidebar',
          icon: 'sidebar',
          checked: () => !sidebarHidden.get(),
          onInvoke: () => sidebarHidden.update((hidden) => !hidden),
        }],
      },
    ],
  },
  toolbar: [
    { command: 'note.new', placement: 'primary' },
    { command: 'note.delete', placement: 'primary' },
    { search, prompt: 'Search' },
  ],
}, () => {
  // The window's title names the folder: "Notes — Work".
  const window = useWindow();
  effect(() => window.setTitle(`Notes — ${placeTitle()}`));

  // Another folder clears a selection that it does not show.
  let previous = place.peek();
  effect(() => {
    const now = place.get();
    if (now === previous) return;
    previous = now;
    untrack(() => {
      if (!isVisible(selected.peek())) selected.set(null);
    });
  });

  return ui.VStack({ grow: true, gap: 0 },
    ui.NavigationSplit({
      sidebar: sidebar(),
      content: content(),
      // Toggle Sidebar collapses the split as the compact width does.
      collapseBelow: () => (sidebarHidden.get() ? 1e6 : COMPACT_WIDTH),
      grow: true,
    }),
    ui.StatusBar({
      leading: ui.Text({
        text: () => (visible.get().length === 1 ? '1 note' : `${visible.get().length} notes`),
        testId: 'status.count',
      }),
      trailing: ui.Text({ text: edited, testId: 'status.edited' }),
    }),
  );
});
