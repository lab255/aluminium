// Todos — a full-API Aluminium example in TypeScript. A direct port of
// examples/todo-rs: two-way input binding, reactive list rendering, derived
// counts, an empty-state message, a scrolling list, and enabled() bindings.
//
// Run natively:            cargo run -p alu -- run examples/todo.ts
// Validate without a GUI:  cargo run -p alu -- run examples/todo.ts --headless

// Layout values are the default macOS theme's, as the Rust twin gets them
// from tokens (window margin 20, control spacing 8, button spacing 12; text
// roles as point sizes) until the design kit reaches TypeScript (WS-8
// Phase D).

import {
  signal,
  computed,
  Column,
  Row,
  Text,
  Button,
  TextInput,
  Checkbox,
  Scroll,
  Spacer,
  Show,
  List,
  run,
} from 'aluminium';

/** One todo item. Plain data — the UI re-renders from the array signal. */
interface Todo {
  id: number;
  title: string;
  done: boolean;
}

run({ title: 'Todos', width: 380, height: 520, minWidth: 300, minHeight: 360 }, () => {
  // ---- State ----------------------------------------------------------
  const todos = signal<Todo[]>([]);
  const draft = signal('');
  let nextId = 1;

  // ---- Derived values (recompute only when their inputs change) -------
  const remaining = computed(() => todos.get().filter((t: Todo) => !t.done).length);
  const completed = computed(() => todos.get().filter((t: Todo) => t.done).length);

  // ---- Actions --------------------------------------------------------
  // Shared by the Add button and Enter-in-the-input.
  const add = () => {
    const title = draft.get().trim();
    if (title === '') return;
    todos.set([...todos.get(), { id: nextId++, title, done: false }]);
    draft.set(''); // clears the input through the binding
  };
  const setDone = (id: number, done: boolean) =>
    todos.set(todos.get().map((t: Todo) => (t.id === id ? { ...t, done } : t)));
  const remove = (id: number) => todos.set(todos.get().filter((t: Todo) => t.id !== id));

  return Column(
    // Entry row: input two-way bound to `draft`, button enabled only while
    // there is something to add.
    Row(
      TextInput().placeholder('What needs doing?').bind(draft).onSubmit(add).grow(),
      Button('Add')
        .onClick(add)
        .enabled(() => draft.get().trim() !== ''),
    )
      .gap(8)
      .align('center'),

    // Empty state: mounted while the list is empty, torn down otherwise.
    Show(
      () => todos.get().length === 0,
      () =>
        Text('Nothing to do yet — type above and press Enter.')
          .color({ system: 'secondaryLabel' })
          .wrap(),
    ),

    // The list lives in a scroll viewport and re-renders when `todos`
    // changes. Each row: a checkbox carrying the title plus a delete button.
    Scroll(
      List(
        () => todos.get(),
        (todo: Todo) =>
          Row(
            Checkbox(todo.title)
              .checked(() => todo.done)
              .onToggle((done: boolean) => setDone(todo.id, done)),
            Spacer(),
            Button('✕').onClick(() => remove(todo.id)),
          )
            .gap(8)
            // 2 pt above and below each row space the rows of the list.
            .padding([0, 2])
            .align('center'),
        // Keyed by id: a row keeps its widgets when others come and go.
        (todo: Todo) => todo.id,
      ),
    ),

    // Footer: live counts plus a bulk action that enables itself only when
    // it would do something.
    Row(
      Text(() => `${remaining.get()} left · ${completed.get()} done`),
      Spacer(),
      Button('Clear completed')
        .onClick(() => todos.set(todos.get().filter((t: Todo) => !t.done)))
        .enabled(() => completed.get() > 0),
    )
      .gap(8)
      .align('center'),
  )
    // The page margin is the large spacing step (16 pt) here, as in Rust.
    .padding(16)
    .gap(8);
});
