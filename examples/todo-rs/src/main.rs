//! A todo list that exercises the whole Aluminium API surface:
//!
//! * `TextInput::bind` + `on_submit` — two-way binding with Enter-to-add.
//! * `list(...)` — reactive list rendering with per-item checkbox + delete.
//! * `memo` — derived counts that only notify when the result changes.
//! * `show(...)` — an empty-state message that mounts/unmounts itself.
//! * `Scroll` — the list scrolls once it outgrows the window.
//! * `Button::enabled` — "Add" and "Clear completed" enable reactively.
//!
//! Run natively:            cargo run -p todo-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p todo-rs

use aluminium::prelude::*;

/// One todo item. Plain data — the UI re-renders from the `Vec<Todo>` held
/// in a signal, so items don't need any reactive machinery of their own.
#[derive(Clone, PartialEq)]
struct Todo {
    /// Stable identity, so handlers can address an item after the list
    /// around it changes.
    id: u64,
    title: String,
    done: bool,
}

fn main() -> Result<(), aluminium::AluError> {
    App::new()
        .window(
            Window::new("Todos", ui)
                .size(380.0, 520.0)
                .min_size(300.0, 360.0),
        )
        .run()
}

fn ui() -> View {
    // ---- State --------------------------------------------------------
    // Signals are `Copy` handles: closures can capture them freely without
    // clone dances. The window's reactive scope owns them.
    let todos = signal(Vec::<Todo>::new());
    let draft = signal(String::new());
    let next_id = signal(1u64);

    // ---- Derived values -----------------------------------------------
    // Memos cache their result and only notify dependents when it changes:
    // renaming a todo won't re-render the counts label.
    let remaining = memo(move || todos.with(|items| items.iter().filter(|t| !t.done).count()));
    let completed = memo(move || todos.with(|items| items.iter().filter(|t| t.done).count()));

    // Adding is triggered from two places (the Add button and Enter in the
    // input). Closures capturing only `Copy` signals are `Copy` themselves,
    // so one closure serves both handlers.
    let add = move || {
        let title = draft.with(|d| d.trim().to_string());
        if title.is_empty() {
            return;
        }
        let id = next_id.get_untracked();
        next_id.set(id + 1);
        todos.update(|items| {
            items.push(Todo {
                id,
                title,
                done: false,
            })
        });
        // Clearing the signal clears the input through its binding.
        draft.set(String::new());
    };

    Column::new()
        .padding(16.0)
        .gap(12.0)
        .child(Text::new("Todos").font_size(24.0).bold())
        // Entry row: input two-way bound to `draft`, button enabled only
        // while there is something to add.
        .child(
            Row::new()
                .gap(8.0)
                .align(Align::Center)
                .child(
                    TextInput::new()
                        .placeholder("What needs doing?")
                        .bind(draft)
                        .on_submit(add)
                        .grow(),
                )
                .child(
                    Button::new("Add")
                        .on_click(add)
                        .enabled(move || draft.with(|d| !d.trim().is_empty())),
                ),
        )
        // Empty state: `show` mounts the message while the condition holds
        // and tears it down (widgets and all) when it stops holding.
        .child(show(
            move || todos.with(Vec::is_empty),
            || {
                Text::new("Nothing to do yet — type above and press Enter.")
                    .color(Rgba::rgb(130, 130, 130))
                    .wrap()
                    .into()
            },
        ))
        // The list lives in a scroll viewport (`Scroll` grows to fill the
        // window by default). `list` re-renders whenever `todos` changes.
        .child(Scroll::new(list(
            move || todos.get(),
            move |_, todo| todo_row(todos, todo),
        )))
        // Footer: live counts plus a bulk action that enables itself only
        // when it would do something.
        .child(
            Row::new()
                .gap(8.0)
                .align(Align::Center)
                .child(Text::dynamic(move || {
                    format!("{} left · {} done", remaining.get(), completed.get())
                }))
                .child(Spacer::new())
                .child(
                    Button::new("Clear completed")
                        .on_click(move || todos.update(|items| items.retain(|t| !t.done)))
                        .enabled(move || completed.get() > 0),
                ),
        )
        .into()
}

/// One row of the list: a checkbox carrying the title plus a delete button.
/// The row is rebuilt whenever the list changes, so it can read the item's
/// fields directly; only the handlers need the item's `id`.
fn todo_row(todos: Signal<Vec<Todo>>, todo: &Todo) -> View {
    let id = todo.id;
    let done = todo.done;
    Row::new()
        .gap(8.0)
        .padding((0.0, 2.0))
        .align(Align::Center)
        .child(
            Checkbox::new(todo.title.clone())
                .checked(move || done)
                .on_toggle(move |value| {
                    todos.update(|items| {
                        if let Some(t) = items.iter_mut().find(|t| t.id == id) {
                            t.done = value;
                        }
                    });
                }),
        )
        .child(Spacer::new())
        .child(
            Button::new("✕").on_click(move || todos.update(|items| items.retain(|t| t.id != id))),
        )
        .into()
}
