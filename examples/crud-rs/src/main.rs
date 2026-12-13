//! Contacts — the classic 7GUIs CRUD example, on the design system:
//!
//! * A filterable `List` beside a `Form`: a `memo` derives the visible
//!   contacts from a case-insensitive surname-prefix filter, sorted by
//!   surname; the list's selection is a signal the form follows.
//! * The form edits a draft of the selected contact (or of a new one);
//!   Create, Save and Delete enable themselves only when they would do
//!   something, and Delete asks first, in a native alert whose buttons have
//!   roles (Escape cancels; the destructive button is never the default).
//! * `EmptyState`s say why the list is empty and what the form is for.
//! * A responsive body: below the compact breakpoint the list sits above
//!   the form. All state lives outside the `Dyn`, so resizing loses
//!   nothing.
//! * New Contact is also a command (⌘N, Ctrl+N).
//!
//! Run natively:            cargo run -p crud-rs
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p crud-rs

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

impl Contact {
    fn full_name(&self) -> String {
        format!("{} {}", self.name, self.surname)
    }
}

/// The app's state: plain signals, created once so the window and the
/// menu bar share them.
#[derive(Clone, Copy)]
struct Contacts {
    all: Signal<Vec<Contact>>,
    next_id: Signal<u64>,
    filter: Signal<String>,
    selected: Signal<Option<u64>>,
    draft_name: Signal<String>,
    draft_surname: Signal<String>,
}

impl Contacts {
    fn new() -> Self {
        Contacts {
            all: signal(seed()),
            next_id: signal(6),
            filter: signal(String::new()),
            selected: signal(None),
            draft_name: signal(String::new()),
            draft_surname: signal(String::new()),
        }
    }

    /// The drafts, trimmed, if both are filled in.
    fn draft(self) -> Option<(String, String)> {
        let name = self.draft_name.with(|s| s.trim().to_string());
        let surname = self.draft_surname.with(|s| s.trim().to_string());
        (!name.is_empty() && !surname.is_empty()).then_some((name, surname))
    }

    /// Whether the drafts differ from the selected contact.
    fn edited(self) -> bool {
        let Some(id) = self.selected.get() else {
            return false;
        };
        let draft = (self.draft_name.get(), self.draft_surname.get());
        self.all.with(|cs| {
            cs.iter()
                .find(|c| c.id == id)
                .is_some_and(|c| (c.name.clone(), c.surname.clone()) != draft)
        })
    }

    /// Start a new contact: nothing selected, empty drafts.
    fn start_new(self) {
        batch(|| {
            self.selected.set(None);
            self.draft_name.set(String::new());
            self.draft_surname.set(String::new());
        });
    }

    fn create(self) {
        let Some((name, surname)) = self.draft() else {
            return;
        };
        let id = self.next_id.get_untracked();
        self.next_id.set(id + 1);
        self.all.update(|cs| cs.push(Contact { id, name, surname }));
        self.selected.set(Some(id));
    }

    fn save(self) {
        let (Some(id), Some((name, surname))) = (self.selected.get_untracked(), self.draft())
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

    fn delete_selected(self) {
        let Some(id) = self.selected.get_untracked() else {
            return;
        };
        self.all.update(|cs| cs.retain(|c| c.id != id));
        self.start_new();
    }

    /// Ask before deleting the selected contact.
    fn confirm_delete(self) {
        let Some(name) = self.selected.get_untracked().and_then(|id| {
            self.all
                .with_untracked(|cs| cs.iter().find(|c| c.id == id).map(Contact::full_name))
        }) else {
            return;
        };
        show_alert(
            AlertOptions::new(format!("Delete {name}?"))
                .message("You can’t undo this action.")
                .style(AlertStyle::Warning)
                .button(AlertButton::new("Delete").role(ButtonRole::Destructive))
                .button(AlertButton::new("Cancel").role(ButtonRole::Cancel)),
            move |choice| {
                if choice == Some(0) {
                    self.delete_selected();
                }
            },
        );
    }
}

fn main() -> Result<(), aluminium::AluError> {
    let contacts = Contacts::new();
    App::new()
        // TODO(WS-10B): declare New Contact and Delete Contact as
        // `Commands` with a `Toolbar` and a `NavigationSplit` (DESIGN_SYSTEM
        // §7.1). Until then New Contact is an item of the menu bar and the
        // actions are buttons under the form.
        .menu_bar(move || {
            MenuBar::new()
                .menu(
                    Menu::new("File")
                        .item(
                            MenuItem::new("New Contact", move || contacts.start_new())
                                .shortcut(Shortcut::primary('n')),
                        )
                        .separator()
                        .item(MenuItem::role(MenuRole::CloseWindow))
                        .item(MenuItem::role(MenuRole::Quit)),
                )
                .menu(Menu::standard_edit())
                .menu(Menu::standard_window())
        })
        .window(
            Window::new("Contacts", move || ui(contacts))
                // Window sizes are the app's choice; no token describes
                // them. The minimum holds the list above the form at the
                // compact breakpoint inside the window margin.
                .size(640.0, 440.0)
                // As above.
                .min_size(360.0, 440.0),
        )
        .run()
}

fn ui(contacts: Contacts) -> View {
    let bp = use_breakpoint();

    // The visible slice of the list: case-insensitive surname-prefix match,
    // sorted by surname. If the filter hides the selected contact it stays
    // selected — it just isn't visible.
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

    // Selecting a contact copies it into the drafts. Only the selection is
    // tracked, so editing the drafts never feeds back into the list.
    effect(move || {
        if let Some(id) = contacts.selected.get() {
            let found = contacts
                .all
                .with_untracked(|cs| cs.iter().find(|c| c.id == id).cloned());
            if let Some(c) = found {
                contacts.draft_name.set(c.name);
                contacts.draft_surname.set(c.surname);
            }
        }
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

/// The form for the selected contact, or for a new one, and its actions.
fn editor(contacts: Contacts) -> VStack {
    let selected = move || contacts.selected.get().is_some();
    VStack::new()
        .spacing(Space::Group)
        .child(
            Form::new().section(
                Section::new("Name")
                    .field(Field::new("First name", move || {
                        TextInput::new()
                            .placeholder("Name")
                            .bind(contacts.draft_name)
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
                        .enabled(selected),
                )
                .child(Spacer::new())
                .child(
                    Button::new("New")
                        .on_click(move || contacts.start_new())
                        .enabled(move || {
                            selected()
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
                        .enabled(move || !selected() && contacts.draft().is_some()),
                ),
        )
}
