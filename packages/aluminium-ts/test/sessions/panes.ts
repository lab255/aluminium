// One pane for whichever note is open, by the note's key, for panes.json: what
// the user did on a note before the app went on to the next is for no note.
import { Dyn, invokeCommand, run, signal, Text, TextInput, ui } from 'aluminium';

const at = signal('a');
const title = { a: signal('Alpha'), b: signal('Beta') } as Record<string, ReturnType<typeof signal<string>>>;
const log = signal('nothing');
const count = signal(0);
const say = (text: string) => {
  count.set(count.peek() + 1);
  log.set(`${count.peek()}: ${text}`);
};
const again = signal(0);
const menu = signal(true);
const confirm = { title: 'Erase it?', buttons: [{ title: 'Erase', role: 'destructive' as const }, { title: 'Keep', role: 'cancel' as const }] };
/** The app is busy, and what the user does meanwhile waits for it. */
const busy = (change: () => void) => () => {
  const until = Date.now() + 100;
  while (Date.now() < until);
  change();
};

run(
  {
    title: 'Panes',
    width: 500,
    height: 700,
    commands: {
      groups: [
        {
          group: { title: 'Note' },
          items: [
            { id: 'note.print', title: 'Print', onInvoke: () => say(`print ${at.peek()}`) },
            { id: 'note.next', title: 'Next', onInvoke: busy(() => at.set(at.peek() === 'a' ? 'b' : 'a')) },
            { id: 'note.again', title: 'Again', onInvoke: busy(() => again.set(again.peek() + 1)) },
            { id: 'note.menu', title: 'Menu', onInvoke: () => menu.set(!menu.peek()) },
          ],
        },
      ],
    },
  },
  () =>
    ui.Page(
      {},
      Text(() => log.get()),
      Text(() => `${title.a.get()}, ${title.b.get()}`),
      Dyn(() => {
        const key = at.get();
        again.get();
        const own = [
          { title: 'Copy', onInvoke: () => say(`copy ${key}`) },
          { title: 'Erase', confirm, onInvoke: () => say(`erase ${key}`) },
          { submenu: 'More', items: [{ title: 'Deep', onInvoke: () => say(`deep ${key}`) }] },
          'note.print',
        ];
        return ui.VStack(
          { key },
          menu.get() ? Text('Pane').contextMenu(own) : Text('Pane'),
          ui.TextInput({ a11yLabel: 'Title', text: title[key] }),
          TextInput().placeholder('Name').onInput((text) => say(`name ${key} ${text}`)),
          ui.Button({ label: 'Mark', onInvoke: () => say(`mark ${key}`) }),
          ui.Button({ label: 'Print it', onInvoke: () => invokeCommand('note.print') }),
        );
      }),
    ),
);
