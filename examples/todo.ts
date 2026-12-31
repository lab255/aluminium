// Todos: the twin of examples/todo-rs. A list with a selection, a context
// menu, a checkbox in each row and an empty state; commands with shortcuts;
// and a toast that offers Undo.
//
// Run natively:            cargo run -p alu -- run examples/todo.ts
// Validate without a GUI:  cargo run -p alu -- run examples/todo.ts --headless

import { computed, effect, run, showToast, signal, Spacer, ui, untrack } from '@able.online/aluminium';

/** One todo. A changed one is a new object: that is how its row is found. */
interface Todo {
  id: number;
  title: string;
  done: boolean;
}

/** The state is made once, so the window and the menu bar share it. */
const todos = signal<Todo[]>([]);
const selected = signal<number | null>(null);
/** What the last Clear Completed removed, and the order there was before it. */
const cleared = signal<{ order: number[]; removed: Todo[] } | null>(null);
let nextId = 1;

const remaining = computed(() => todos.get().filter((t) => !t.done).length);
const completed = computed(() => todos.get().filter((t) => t.done).length);

const plural = (n: number) => (n === 1 ? 'todo' : 'todos');

function setDone(id: number, done: boolean) {
  todos.update((all) => all.map((t) => (t.id === id ? { ...t, done } : t)));
}

function toggle(ids: number[]) {
  todos.update((all) => all.map((t) => (ids.includes(t.id) ? { ...t, done: !t.done } : t)));
}

function remove(ids: number[]) {
  todos.update((all) => all.filter((t) => !ids.includes(t.id)));
}

function clearCompleted() {
  const before = todos.peek();
  const removed = before.filter((t) => t.done);
  if (removed.length === 0) return;
  todos.set(before.filter((t) => !t.done));
  cleared.set({ order: before.map((t) => t.id), removed });
}

/** Put the cleared todos back where they were; ones added since stay last. */
function undoClear() {
  const last = cleared.peek();
  if (!last) return;
  todos.update((now) => {
    const known = [...now, ...last.removed];
    const back = last.order.flatMap((id) => known.find((t) => t.id === id) ?? []);
    return [...back, ...now.filter((t) => !last.order.includes(t.id))];
  });
  cleared.set(null);
}

run({
  title: 'Todos',
  width: 400,
  height: 520,
  minWidth: 320,
  minHeight: 380,
  // Declared once: each platform puts them where its menus have them.
  commands: {
    standard: true,
    groups: [{
      group: 'edit',
      items: [
        {
          id: 'todo.delete',
          title: 'Delete Todo',
          shortcut: 'primary+backspace',
          role: 'destructive',
          enabled: () => selected.get() !== null,
          onInvoke: () => remove([selected.peek()!]),
        },
        {
          id: 'todo.clear_completed',
          title: 'Clear Completed',
          shortcut: 'primary+shift+k',
          enabled: () => completed.get() > 0,
          onInvoke: clearCompleted,
        },
      ],
    }],
  },
}, () => {
  // Undo, each time todos are cleared, by the button or the command.
  effect(() => {
    const n = cleared.get()?.removed.length;
    if (n === undefined) return;
    untrack(() => showToast({
      message: `Cleared ${n} completed ${plural(n)}`,
      action: { title: 'Undo', onInvoke: undoClear },
    }));
  });

  const draft = signal('');
  const add = () => {
    const title = draft.peek().trim();
    if (!title) return;
    todos.update((all) => [...all, { id: nextId++, title, done: false }]);
    draft.set(''); // the field follows the signal
  };

  return ui.Page({},
    ui.HStack({},
      ui.TextInput({ placeholder: 'What needs doing?', text: draft, onSubmit: add, grow: true }),
      ui.Button({ label: 'Add', onInvoke: add, enabled: () => draft.get().trim() !== '' }),
    ),
    ui.List({
      label: 'Todos',
      items: todos,
      key: (todo) => todo.id,
      row: (todo) => ({
        title: todo.title,
        accessory: () => ui.Checkbox({
          label: 'Done',
          checked: todo.done,
          onToggle: (on) => setDone(todo.id, on),
          a11yLabel: `${todo.title} done`,
        }),
      }),
      selection: selected,
      // Return or a double click checks the todo off, or back on.
      onActivate: toggle,
      contextMenu: [
        { title: 'Mark as Done', onInvoke: (ids) => ids.forEach((id) => setDone(id, true)) },
        { separator: true },
        { title: 'Delete', onInvoke: remove },
      ],
      empty: ui.EmptyState({
        title: 'Nothing to Do',
        icon: 'checklist',
        message: 'Add a task above to get started.',
      }),
    }),
    ui.HStack({},
      ui.Text({ text: () => `${remaining.get()} ${plural(remaining.get())} left`, color: 'secondaryLabel' }),
      Spacer(),
      ui.Button({ label: 'Clear Completed', onInvoke: clearCompleted, enabled: () => completed.get() > 0 }),
    ),
  );
});
