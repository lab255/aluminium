// What a sidebar shows that changed while it was closed, for closed.json.
import { Column, run, signal, ui } from 'aluminium';

const folders = signal(['Inbox', 'Drafts']);
const search = signal('');
const count = signal(0);
const chosen = signal<string | null>('Inbox');

run({ title: 'Closed', width: 480, height: 400, toolbar: () => [{ search, prompt: 'Find' }] }, () =>
  ui.NavigationSplit({
    collapseBelow: 700,
    // A plain container: it is moved into the sidebar that opens, where a
    // `ui.Surface` is built anew.
    sidebar: Column(
      ui.Text({ text: () => `${count.get()} new` }),
      ui.Sidebar({
        items: () => folders.get().map((title) => ({ key: title, title })),
        selected: chosen,
      }),
      ui.List({
        items: () => folders.get(),
        key: (title) => title,
        row: (title) => ({ title: `in ${title}` }),
        buildRows: 'visible',
        label: 'Folders',
      })),
    content: ui.VStack({ align: 'end' },
      ui.Text({ text: 'Beside' }),
      ui.Button({ label: 'More', onInvoke: () => { count.update((n) => n + 1); folders.set([...folders.get(), `Folder ${count.get()}`]); } })),
  }));
