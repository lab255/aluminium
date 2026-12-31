//! Contacts — the classic 7GUIs CRUD example, on the design system:
//!
//! * A filterable `List` beside a `Form`: a `memo` derives the visible
//!   contacts from a case-insensitive surname-prefix filter, sorted by
//!   surname; the list's selection is a signal the form follows.
//! * The editor is in one of three states, kept apart from the list's
//!   selection: no contact (an `EmptyState` offering New Contact), a
//!   contact (its id, whatever the filter shows), or a new contact. The
//!   form edits a draft; Create, Save and Delete enable themselves only
//!   when they would do something, and Delete asks first, in a native alert whose buttons have
//!   roles (Escape cancels; the destructive button is never the default).
//! * `EmptyState`s say why the list is empty and what the form is for.
//! * A responsive body: below the compact breakpoint the list sits above
//!   the form. All state lives outside the `Dyn`, so resizing loses
//!   nothing.
//! * New Contact is also a command (⌘N, Ctrl+N).
//!
//! Run natively:            cargo run -p crud-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p crud-rs

use aluminium::components::shell::{Command, CommandGroup, CommandRole, Commands};
use aluminium::prelude::*;

/// One contact. Plain data — the UI re-renders from the `Vec<Contact>` held
/// in a single signal; handlers address an item by `id` after the list
/// around it changes.
#[derive(Clone, PartialEq)]
struct Contact {
    id: u64,
    name: String,
    surname: String,
}

/// The classic seed data. Ids 1–5; the id counter signal starts after them.
fn seed() -> Vec<Contact> {
    [
        ("Emil", "Hans"),
        ("Max", "Mustermann"),
        ("Roman", "Tisch"),
        ("Erika", "Mustermann"),
        ("John", "Doe"),
    ]
    .into_iter()
    .zip(1u64..)
    .map(|((name, surname), id)| Contact {
        id,
        name: name.into(),
        surname: surname.into(),
    })
    .collect()
}

/// What the editor shows. The list's selection drives it, but it is a
/// state of its own: a filter that hides the selected row clears the
/// selection, and the editor then shows no contact rather than turning
/// the contact's draft into a new one.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Editing {
    Nothing,
    Contact(u64),
    New,
}

impl Contact {
    fn full_name(&self) -> String {
        format!("{} {}", self.name, self.surname)
    }
}

/// The app's state: plain signals, created once so the window and the
/// menu bar share them.
#[derive(Clone, Copy)]
pub struct Contacts {
    all: Signal<Vec<Contact>>,
    next_id: Signal<u64>,
    filter: Signal<String>,
    selected: Signal<Option<u64>>,
    editing: Signal<Editing>,
    draft_name: Signal<String>,
    draft_surname: Signal<String>,
    /// The first field of the form.
    first_name: Signal<FocusHandle>,
    /// A delete confirmation is on screen: Delete… waits for its answer,
    /// so a second one never stacks.
    confirming: Signal<bool>,
}

impl Contacts {
    fn new() -> Self {
        Contacts {
            all: signal(seed()),
            next_id: signal(6),
            filter: signal(String::new()),
            selected: signal(None),
            editing: signal(Editing::Nothing),
            draft_name: signal(String::new()),
            draft_surname: signal(String::new()),
            first_name: signal(FocusHandle::new()),
            confirming: signal(false),
        }
    }

    /// The drafts, trimmed, if both are filled in.
    fn draft(self) -> Option<(String, String)> {
        let name = self.draft_name.with(|s| s.trim().to_string());
        let surname = self.draft_surname.with(|s| s.trim().to_string());
        (!name.is_empty() && !surname.is_empty()).then_some((name, surname))
    }

    /// The contact being edited, if any.
    fn editing_id(self) -> Option<u64> {
        match self.editing.get() {
            Editing::Contact(id) => Some(id),
            _ => None,
        }
    }

    /// Whether the drafts differ from the contact being edited.
    fn edited(self) -> bool {
        let Some(id) = self.editing_id() else {
            return false;
        };
        let draft = (self.draft_name.get(), self.draft_surname.get());
        self.all.with(|cs| {
            cs.iter()
                .find(|c| c.id == id)
                .is_some_and(|c| (c.name.clone(), c.surname.clone()) != draft)
        })
    }

    /// Start a new contact: nothing selected, empty drafts. In place of
    /// another contact, the user goes on in the first field.
    fn start_new(self) {
        let of_another = matches!(self.editing.get_untracked(), Editing::Contact(_));
        batch(|| {
            self.editing.set(Editing::New);
            self.selected.set(None);
            self.draft_name.set(String::new());
            self.draft_surname.set(String::new());
        });
        if of_another {
            self.first_name.with_untracked(FocusHandle::focus);
        }
    }

    /// Follow the list's selection: edit the selected contact, or, when
    /// nothing is selected (deselected, or hidden by the filter), edit
    /// nothing. A new contact being written stays.
    fn follow_selection(self, selected: Option<u64>) {
        let found = selected.and_then(|id| {
            self.all
                .with_untracked(|cs| cs.iter().find(|c| c.id == id).cloned())
        });
        batch(|| match found {
            Some(c) => {
                self.editing.set(Editing::Contact(c.id));
                self.draft_name.set(c.name);
                self.draft_surname.set(c.surname);
            }
            None if self.editing.get_untracked() != Editing::New => {
                self.editing.set(Editing::Nothing);
                self.draft_name.set(String::new());
                self.draft_surname.set(String::new());
            }
            None => {}
        });
    }

    fn create(self) {
        if self.editing.get_untracked() != Editing::New {
            return;
        }
        let Some((name, surname)) = self.draft() else {
            return;
        };
        let id = self.next_id.get_untracked();
        batch(|| {
            // Reveal the new contact: a filter it does not match is
            // cleared, so the list never selects a row it hides.
            let shown = self
                .filter
                .with_untracked(|f| surname.to_lowercase().starts_with(&f.to_lowercase()));
            if !shown {
                self.filter.set(String::new());
            }
            self.next_id.set(id + 1);
            self.all.update(|cs| cs.push(Contact { id, name, surname }));
            self.selected.set(Some(id));
        });
    }

    fn save(self) {
        let (Some(id), Some((name, surname))) = (untrack(|| self.editing_id()), self.draft())
        else {
            return;
        };
        self.all.update(|cs| {
            if let Some(c) = cs.iter_mut().find(|c| c.id == id) {
                c.name = name;
                c.surname = surname;
            }
        });
    }

    fn delete(self, id: u64) {
        batch(|| {
            self.all.update(|cs| cs.retain(|c| c.id != id));
            self.selected.set(None);
            self.editing.set(Editing::Nothing);
            self.draft_name.set(String::new());
            self.draft_surname.set(String::new());
        });
    }

    /// Ask before deleting the contact being edited.
    fn confirm_delete(self) {
        let Some(id) = untrack(|| self.editing_id()) else {
            return;
        };
        let Some(name) = self
            .all
            .with_untracked(|cs| cs.iter().find(|c| c.id == id).map(Contact::full_name))
        else {
            return;
        };
        if self.confirming.get_untracked() {
            return;
        }
        self.confirming.set(true);
        show_alert(
            AlertOptions::new(format!("Delete {name}?"))
                .message("You can’t undo this action.")
                .style(AlertStyle::Warning)
                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
            move |choice| {
                self.confirming.set(false);
                if choice == Some(0) {
                    self.delete(id);
                }
            },
        );
    }
}

fn main() -> Result<(), aluminium::AluError> {
    app().0.run()
}

/// The app, and the state it owns (returned for the tests).
pub fn app() -> (App, Contacts) {
    // The state lives in a scope of its own, which goes when the app and
    // its windows do.
    let (scope, contacts) = aluminium::reactive::create_scope(Contacts::new);
    let owner = Owner::new(scope);
    let app = App::new()
        // New Contact and Delete Contact, declared once: each idiom places
        // them. The form's buttons do the same.
        // TODO(WS-11): a `Toolbar` and a `NavigationSplit` (DESIGN_SYSTEM
        // §7.1), now on main, in place of the list-and-form stack.
        .commands(move || {
            Commands::standard()
                .command(
                    CommandGroup::File,
                    Command::new("contact.new", "New Contact")
                        .shortcut(Shortcut::primary('n'))
                        .on_invoke(move || contacts.start_new()),
                )
                .command(
                    CommandGroup::Edit,
                    Command::new("contact.delete", "Delete Contact…")
                        .role(CommandRole::Destructive)
                        .enabled_with(move || {
                            contacts.editing_id().is_some() && !contacts.confirming.get()
                        })
                        .on_invoke(move || contacts.confirm_delete()),
                )
        })
        .window(
            Window::new("Contacts", move || {
                owner.hold();
                ui(contacts)
            })
            // Window sizes are the app's choice; no token describes
            // them. The minimum holds the list above the form at the
            // compact breakpoint inside the window margin.
            .size(640.0, 440.0)
            // As above.
            .min_size(360.0, 440.0),
        );
    (app, contacts)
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

fn ui(contacts: Contacts) -> View {
    let bp = use_breakpoint();

    // The visible slice of the list: case-insensitive surname-prefix match,
    // sorted by surname. A filter that hides the selected contact clears
    // the list's selection, and the editor then shows no contact.
    let visible = memo(move || {
        let prefix = contacts.filter.with(|f| f.to_lowercase());
        let mut shown: Vec<Contact> = contacts.all.with(|cs| {
            cs.iter()
                .filter(|c| c.surname.to_lowercase().starts_with(&prefix))
                .cloned()
                .collect()
        });
        shown.sort_by(|a, b| (&a.surname, &a.name).cmp(&(&b.surname, &b.name)));
        shown
    });

    // The editor follows the selection. Only the selection is tracked, so
    // editing the drafts never feeds back into the list.
    effect(move || {
        let selected = contacts.selected.get();
        untrack(|| contacts.follow_selection(selected));
    });

    // The sidebar's width is the theme's: read once, as this window never
    // switches themes.
    let sidebar = use_theme().with(|t| t.layout.sidebar_width.ideal);

    // Only the arrangement lives inside the `Dyn`.
    Page::new()
        .child(
            Dyn::new(move || {
                if bp.get() == Breakpoint::Compact {
                    VStack::new()
                        .grow()
                        .spacing(Space::Group)
                        .child(contact_list(contacts, visible).grow())
                        .child(editor(contacts))
                        .into()
                } else {
                    HStack::new()
                        .grow()
                        .spacing(Space::Group)
                        .align(Align::Stretch)
                        .child(
                            Column::new()
                                .width(sidebar)
                                .child(contact_list(contacts, visible).grow()),
                        )
                        .child(editor(contacts).grow())
                        .into()
                }
            })
            .grow(),
        )
        .into()
}

/// The filter field above the contact list, with an empty state that says
/// *why* the list is empty: no contacts at all, or a filter that matches
/// none of them.
fn contact_list(contacts: Contacts, visible: Memo<Vec<Contact>>) -> VStack {
    VStack::new()
        .child(
            HStack::new().child(
                TextInput::new()
                    .placeholder("Filter by surname")
                    .bind(contacts.filter)
                    .a11y_label("Filter by surname")
                    .grow(),
            ),
        )
        .child(
            List::new(
                move || visible.get(),
                |c| c.id,
                |c| ListRow::new(c.full_name()),
            )
            .label("Contacts")
            .selection(contacts.selected)
            .empty(move || {
                if contacts.all.with(Vec::is_empty) {
                    EmptyState::new("No Contacts").message("Contacts you add appear here.")
                } else {
                    EmptyState::new("No Results").message("No surname starts with that.")
                }
            }),
        )
}

/// The editor: an empty state while no contact is being edited, else the
/// form and its actions. Only switching between the two rebuilds it.
fn editor(contacts: Contacts) -> Dyn {
    let nothing = memo(move || contacts.editing.get() == Editing::Nothing);
    Dyn::new(move || {
        if nothing.get() {
            EmptyState::new("No Contact Selected")
                .message("Select a contact to edit it.")
                .action("New Contact", move || contacts.start_new())
                .into()
        } else {
            // The form fills the pane, so its actions sit at the bottom.
            form(contacts).grow().into()
        }
    })
}

/// The form for the contact being edited, or for a new one, and its
/// actions.
fn form(contacts: Contacts) -> VStack {
    let editing_contact = move || contacts.editing_id().is_some();
    let new = move || contacts.editing.get() == Editing::New;
    VStack::new()
        .spacing(Space::Group)
        .child(
            Form::new().section(
                Section::new("Name")
                    .field(Field::new("First name", move || {
                        TextInput::new()
                            .placeholder("Name")
                            .bind(contacts.draft_name)
                            .focus_handle(&contacts.first_name.get_untracked())
                    }))
                    .field(
                        Field::new("Surname", move || {
                            TextInput::new()
                                .placeholder("Surname")
                                .bind(contacts.draft_surname)
                        })
                        .help("Used to sort and filter the list."),
                    ),
            ),
        )
        .child(Spacer::new())
        // Actions: each enables itself only when it would do something.
        .child(
            HStack::new()
                .spacing(Space::Button)
                .child(
                    Button::new("Delete…")
                        .on_click(move || contacts.confirm_delete())
                        .enabled(move || editing_contact() && !contacts.confirming.get()),
                )
                .child(Spacer::new())
                .child(
                    Button::new("New")
                        .on_click(move || contacts.start_new())
                        .enabled(move || {
                            editing_contact()
                                || contacts.draft_name.with(|s| !s.is_empty())
                                || contacts.draft_surname.with(|s| !s.is_empty())
                        }),
                )
                .child(
                    Button::new("Save")
                        .on_click(move || contacts.save())
                        .enabled(move || contacts.draft().is_some() && contacts.edited()),
                )
                .child(
                    Button::new("Create")
                        .on_click(move || contacts.create())
                        .enabled(move || new() && contacts.draft().is_some()),
                ),
        )
}

#[cfg(test)]
mod owner_tests {
    use super::*;

    /// Dropping the app disposes the state it built, so building it again
    /// (as the test kit does, many times) leaves no signals behind.
    #[test]
    fn dropping_the_app_disposes_its_state() {
        let (app, contacts) = app();
        assert!(contacts.all.try_with(|_| ()).is_ok());
        drop(app);
        assert!(contacts.all.try_with(|_| ()).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A contact created under a filter it does not match is revealed:
    /// the filter clears, so the selected row is one the list shows.
    #[test]
    fn creating_a_contact_the_filter_hides_clears_the_filter() {
        let (scope, contacts) = aluminium::reactive::create_scope(Contacts::new);
        contacts.filter.set("Muster".into());
        contacts.start_new();
        contacts.draft_name.set("Ada".into());
        contacts.draft_surname.set("Lovelace".into());
        contacts.create();
        assert_eq!(contacts.filter.get(), "");
        let selected = contacts
            .selected
            .get()
            .expect("the new contact is selected");
        assert!(contacts.all.with(|cs| cs
            .iter()
            .any(|c| c.id == selected && c.surname == "Lovelace")));

        // One the filter matches keeps it.
        contacts.filter.set("Muster".into());
        contacts.start_new();
        contacts.draft_name.set("Anna".into());
        contacts.draft_surname.set("Mustermann".into());
        contacts.create();
        assert_eq!(contacts.filter.get(), "Muster");
        aluminium::reactive::dispose_scope(scope);
    }
}
