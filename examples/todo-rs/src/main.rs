//! A todo list on the design system's content components:
//!
//! * `TextInput::bind` + `on_submit` — two-way binding with Return-to-add.
//! * `List` — keyed rows with selection, keyboard navigation, a context
//!   menu, and a checkbox accessory per row; Return or a double click
//!   checks the selected todo off.
//! * `EmptyState` — the list's empty slot says what to do first.
//! * `memo` — derived counts that only notify when the result changes.
//! * Clear Completed and Delete are commands with shortcuts, and clearing
//!   offers Undo.
//! * `Button::enabled` — "Add" and "Clear Completed" enable reactively.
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

/// The app's state: plain signals, created once so the window and the
/// menu bar share them.
#[derive(Clone, Copy)]
struct Todos {
    items: Signal<Vec<Todo>>,
    next_id: Signal<u64>,
    selected: Signal<Option<u64>>,
    /// What the last Clear Completed removed, while it can be undone.
    cleared: Signal<Option<Cleared>>,
}

/// A Clear Completed that can be undone: the order of every todo before
/// it, by id, and the todos it removed.
#[derive(Clone, PartialEq)]
struct Cleared {
    order: Vec<u64>,
    removed: Vec<Todo>,
}

impl Todos {
    fn new() -> Self {
        Todos {
            items: signal(Vec::new()),
            next_id: signal(1),
            selected: signal(None),
            cleared: signal(None),
        }
    }

    fn add(self, title: String) {
        let id = self.next_id.get_untracked();
        self.next_id.set(id + 1);
        self.items.update(|items| {
            items.push(Todo {
                id,
                title,
                done: false,
            })
        });
    }

    fn set_done(self, id: u64, done: bool) {
        self.items.update(|items| {
            if let Some(t) = items.iter_mut().find(|t| t.id == id) {
                t.done = done;
            }
        });
    }

    fn toggle(self, ids: &[u64]) {
        self.items.update(|items| {
            for t in items.iter_mut().filter(|t| ids.contains(&t.id)) {
                t.done = !t.done;
            }
        });
    }

    fn delete(self, ids: &[u64]) {
        self.items
            .update(|items| items.retain(|t| !ids.contains(&t.id)));
    }

    fn delete_selected(self) {
        if let Some(id) = self.selected.get_untracked() {
            self.delete(&[id]);
        }
    }

    fn completed(self) -> usize {
        self.items
            .with(|items| items.iter().filter(|t| t.done).count())
    }

    /// Remove every completed todo, remembering them (and the order
    /// around them) for Undo.
    fn clear_completed(self) {
        let order: Vec<u64> = self
            .items
            .with_untracked(|items| items.iter().map(|t| t.id).collect());
        let mut removed = Vec::new();
        self.items.update(|items| {
            items.retain(|t| {
                if t.done {
                    removed.push(t.clone());
                }
                !t.done
            })
        });
        if !removed.is_empty() {
            self.cleared.set(Some(Cleared { order, removed }));
        }
    }

    /// Put the cleared todos back where they were, by id: the todos still
    /// here keep their order around them, ones deleted since stay deleted,
    /// and ones added since stay at the end.
    fn undo_clear(self) {
        let Some(Cleared { order, mut removed }) = self.cleared.get_untracked() else {
            return;
        };
        self.items.update(|items| {
            let mut current = std::mem::take(items);
            for id in order {
                if let Some(i) = current.iter().position(|t| t.id == id) {
                    items.push(current.remove(i));
                } else if let Some(i) = removed.iter().position(|t| t.id == id) {
                    items.push(removed.remove(i));
                }
            }
            items.append(&mut current);
        });
        self.cleared.set(None);
    }
}

fn main() -> Result<(), aluminium::AluError> {
    app().0.run()
}

/// The app, and the state it owns (returned for the tests).
fn app() -> (App, Todos) {
    // The state lives in a scope of its own, which goes when the app and
    // its windows do.
    let (scope, todos) = aluminium::reactive::create_scope(Todos::new);
    let owner = Owner::new(scope);
    let app = App::new()
        // TODO(WS-10B): declare these as `Commands`, so each idiom places
        // them. Until then they extend the menu bar's Edit menu.
        .menu_bar(move || {
            MenuBar::new()
                .menu(Menu::standard_file())
                .menu(
                    Menu::standard_edit()
                        .separator()
                        .item(
                            MenuItem::new("Delete Todo", move || todos.delete_selected())
                                .shortcut(Shortcut::new(Key::Backspace, Modifiers::PRIMARY))
                                .enabled(move || todos.selected.get().is_some()),
                        )
                        .item(
                            MenuItem::new("Clear Completed", move || todos.clear_completed())
                                .shortcut(Shortcut::new(
                                    Key::Character('k'),
                                    Modifiers::PRIMARY | Modifiers::SHIFT,
                                ))
                                .enabled(move || todos.completed() > 0),
                        ),
                )
                .menu(Menu::standard_window())
        })
        .window(
            Window::new("Todos", move || {
                owner.hold();
                ui(todos)
            })
            // Window sizes are the app's choice; no token describes
            // them. The minimum fits the entry row, a few rows and the
            // footer inside the window margin on every platform.
            .size(400.0, 520.0)
            // As above.
            .min_size(320.0, 380.0),
        );
    (app, todos)
}

/// Owns the scope the app's state lives in, and disposes it when its last
/// holder lets go: the window builder (so the state goes with the app)
/// and each window built from it (so no window outlives its state).
#[derive(Clone)]
struct Owner {
    // Held, never read: the last clone dropped disposes the scope.
    _scope: std::rc::Rc<OwnedScope>,
}

struct OwnedScope(aluminium::reactive::Scope);

impl Drop for OwnedScope {
    fn drop(&mut self) {
        aluminium::reactive::dispose_scope(self.0);
    }
}

impl Owner {
    fn new(scope: aluminium::reactive::Scope) -> Self {
        Owner {
            _scope: std::rc::Rc::new(OwnedScope(scope)),
        }
    }

    /// Keep the state alive while the window being built is open.
    fn hold(&self) {
        let held = self.clone();
        on_cleanup(move || drop(held));
    }
}

fn ui(todos: Todos) -> View {
    let draft = signal(String::new());

    // Memos cache their result and only notify dependents when it changes:
    // renaming a todo won't re-render the counts label.
    let remaining = memo(move || {
        todos
            .items
            .with(|items| items.iter().filter(|t| !t.done).count())
    });
    let completed = memo(move || todos.completed());

    // Adding is triggered from two places (the Add button and Return in
    // the input). Closures capturing only `Copy` values are `Copy`
    // themselves, so one closure serves both handlers.
    let add = move || {
        let title = draft.with(|d| d.trim().to_string());
        if title.is_empty() {
            return;
        }
        todos.add(title);
        // Clearing the signal clears the input through its binding.
        draft.set(String::new());
    };

    // The window's title already says "Todos", so the page opens on the
    // entry row. The list takes the height the entry row and the footer
    // leave.
    Page::new()
        // Entry row: input two-way bound to `draft`, button enabled only
        // while there is something to add.
        .child(
            HStack::new()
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
        .child(
            List::new(
                move || todos.items.get(),
                |todo| todo.id,
                move |todo| todo_row(todos, todo),
            )
            .label("Todos")
            .selection(todos.selected)
            // Return or a double click checks the selected todo off (or
            // back on).
            .on_activate(move |ids| todos.toggle(&ids))
            .context_menu(move |ids| {
                let (toggle, delete) = (ids.clone(), ids.clone());
                Menu::new("")
                    .item(MenuItem::new("Mark as Done", move || {
                        for &id in &toggle {
                            todos.set_done(id, true)
                        }
                    }))
                    .separator()
                    .item(MenuItem::new("Delete", move || todos.delete(&delete)))
            })
            .empty(|| {
                EmptyState::new("Nothing to Do")
                    .icon("checklist")
                    .message("Add a task above to get started.")
            }),
        )
        // Undo for Clear Completed, while it can be undone.
        // TODO(WS-10B): a `Toast` with an Undo action, once it lands.
        .child(show(
            move || todos.cleared.with(Option::is_some),
            move || {
                Dyn::new(move || {
                    let n = todos
                        .cleared
                        .with(|c| c.as_ref().map_or(0, |c| c.removed.len()));
                    Banner::new(
                        Severity::Info,
                        format!("Cleared {n} completed {}", plural(n)),
                    )
                    .action("Undo", move || todos.undo_clear())
                    .on_dismiss(move || todos.cleared.set(None))
                    .into()
                })
                .into()
            },
        ))
        // Footer: live counts plus a bulk action that enables itself only
        // when it would do something.
        .child(
            HStack::new()
                .child(
                    Text::dynamic(move || {
                        let n = remaining.get();
                        format!("{n} {} left", plural(n))
                    })
                    .color(ColorToken::SecondaryLabel),
                )
                .child(Spacer::new())
                .child(
                    Button::new("Clear Completed")
                        .on_click(move || todos.clear_completed())
                        .enabled(move || completed.get() > 0),
                ),
        )
        .into()
}

/// "todo" or "todos".
fn plural(n: usize) -> &'static str {
    if n == 1 {
        "todo"
    } else {
        "todos"
    }
}

/// One row of the list: the todo's title, and a Done checkbox that checks
/// it off (named for assistive technology after the todo). The row is rebuilt when its todo changes, so it reads the item's
/// fields directly; only the handler needs the item's `id`.
fn todo_row(todos: Todos, todo: &Todo) -> ListRow {
    let (id, done) = (todo.id, todo.done);
    ListRow::new(todo.title.clone()).accessory(
        Checkbox::new("Done")
            .checked(move || done)
            .on_toggle(move |value| todos.set_done(id, value))
            .a11y_label(format!("{} done", todo.title)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(todos: Todos) -> Vec<String> {
        todos
            .items
            .with_untracked(|items| items.iter().map(|t| t.title.clone()).collect())
    }

    /// Undo restores by id, not by index: deleting a todo before a cleared
    /// one does not shift where the cleared one goes back.
    #[test]
    fn undo_puts_cleared_todos_back_among_the_survivors() {
        let todos = Todos::new();
        for title in ["first", "second", "third"] {
            todos.add(title.into());
        }
        todos.set_done(2, true);
        todos.clear_completed();
        todos.delete(&[1]);
        todos.add("fourth".into());
        todos.undo_clear();
        assert_eq!(titles(todos), ["second", "third", "fourth"]);
    }
}

#[cfg(test)]
mod owner_tests {
    use super::*;

    /// Dropping the app disposes the state it built, so building it again
    /// (as the test kit does, many times) leaves no signals behind.
    #[test]
    fn dropping_the_app_disposes_its_state() {
        let (app, todos) = app();
        assert!(todos.items.try_with(|_| ()).is_ok());
        drop(app);
        assert!(todos.items.try_with(|_| ()).is_err());
    }
}
