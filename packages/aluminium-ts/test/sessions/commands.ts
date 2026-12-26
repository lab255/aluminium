// Commands, menus, toolbars, dialogs and toasts, one of each kind of
// question, for commands.json.
import * as aluminium from 'aluminium';
import { invokeCommand, openFileDialog, run, saveFileDialog, showDialog, showToast, signal, Text, ui } from 'aluminium';

const log = signal('');
const say = (text: string) => log.set(text);
const canSave = signal(true);
const wide = signal(false);
const search = signal('');
const view = signal(0);
/** Which of two handlers `file.save` has. */
const second = signal(false);
const items = signal(2);
const held = signal('');
const extra = signal(false);

run(
  {
    title: 'Commands',
    commands: () => ({
      standard: { edit: true, quit: true },
      groups: [
        {
          group: 'file',
          items: [
            {
              id: 'file.save',
              title: 'Save',
              shortcut: 'control+s',
              icon: 'check',
              enabled: canSave,
              onInvoke: second.get() ? () => say('saved by the second') : () => say('saved'),
            },
            { id: 'file.erase', title: 'Erase', role: 'destructive', confirm: { title: 'Erase it?', buttons: [{ title: 'Erase', role: 'destructive' }, { title: 'Keep', role: 'cancel' }] }, onInvoke: () => say('erased') },
            { submenu: 'Export', items: [{ id: 'export.png', title: 'PNG', onInvoke: () => say('png') }] },
          ],
        },
        { group: { title: 'Look' }, items: [{ id: 'look.wide', title: 'Wide', checked: wide, onInvoke: () => wide.update((w) => !w) }] },
      ],
    }),
    toolbar: () => [
      { command: 'file.save' },
      { flexibleSpace: true },
      extra.get() && { command: 'export.png' },
      { choice: view, options: ['List', 'Grid'], onChoose: (i) => say(`view ${i}`) },
      { search, prompt: 'Find', onSearch: (text) => say(`search ${text}`) },
    ],
  },
  () =>
    ui.Page(
      {},
      ui.Text({ text: log }),
      ui.Text({ text: () => `wide ${wide.get()}, search ${search.get()}` }),
      ui.Text({ text: held }),
      ui.Button({ label: 'Disable save', onInvoke: () => canSave.update((c) => !c) }),
      ui.Button({ label: 'Second save', onInvoke: () => second.set(true) }),
      ui.Button({ label: 'More tools', onInvoke: () => extra.set(true) }),
      ui.Button({ label: 'Clear search', onInvoke: () => search.set('') }),
      ui.Button({ label: 'Invoke save', onInvoke: () => invokeCommand('file.save') }),
      ui.Button({ label: 'Invoke erase', onInvoke: () => invokeCommand('file.erase') }),
      ui.Button({ label: 'Two items', onInvoke: () => items.set(2) }),
      ui.Button({ label: 'No items', onInvoke: () => items.set(0) }),
      ui.Button({ label: 'Held', onInvoke: () => {
        const { nodes, alerts, callbacks, scopes } = (aluminium as any).__coverage.held();
        held.set(`${nodes} nodes, ${alerts} requests, ${callbacks} callbacks, ${scopes} scopes`);
      } }),
      Text('Menu here').contextMenu(() =>
          items.get() === 0
            ? []
            : ['file.save', { separator: true }, { title: `Item ${items.get()}`, onInvoke: () => { say(`item ${items.peek()}`); items.set(3); } }, { submenu: 'More', items: [{ title: 'Deep', onInvoke: () => say('deep') }] }],
        ),
      ui.Button({ label: 'Open', onInvoke: async () => say(`open ${JSON.stringify(await openFileDialog({ title: 'Pick', multiple: true, allowedExtensions: ['txt'] }))}`) }),
      ui.Button({ label: 'Save as', onInvoke: async () => say(`save ${JSON.stringify(await saveFileDialog({ defaultFilename: 'a.txt' }))}`) }),
      ui.Button({
        label: 'Dialog',
        onInvoke: async () => {
          const name = signal('');
          const dialog = showDialog({
            title: 'Another name',
            content: (d) => ui.VStack({}, ui.TextInput({ placeholder: 'New name', text: name }), ui.Button({ label: 'Close it', onInvoke: () => d.close() })),
            actions: [{ title: 'Rename', role: 'default' }, { title: 'Cancel', role: 'cancel' }],
          });
          say(`dialog ${await dialog.closed} ${name.peek()}`);
        },
      }),
      ui.Button({ label: 'Toast', onInvoke: () => showToast({ message: 'Deleted', action: { title: 'Undo', onInvoke: () => say('undone') } }) }),
    ),
);
