//! Contacts — the classic 7GUIs CRUD example:
//!
//! * A filterable list: a `memo` derives the visible contacts from a
//!   case-insensitive surname-prefix filter, so the list only re-renders
//!   when the visible set actually changes.
//! * Selection via list-row buttons; the selected row carries a "▸ " marker
//!   (buttons have no color styling), patched in place via `Button::dynamic`.
//! * Create / Update / Delete actions with reactive `enabled` bindings.
//! * A responsive body: a `Dyn` over `use_breakpoint` stacks the list above
//!   the form at Compact width and puts them side by side at Medium+. All
//!   state lives outside the `Dyn`, so resizing loses nothing.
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

fn main() -> Result<(), aluminium::AluError> {
    App::new()
        .window(
            Window::new("Contacts", ui)
                .size(560.0, 420.0)
                .min_size(340.0, 380.0),
        )
        .run()
}

fn ui() -> View {
    let bp = use_breakpoint();

    // ---- State --------------------------------------------------------
    // Everything lives in the window scope, OUTSIDE the responsive `Dyn`
    // below: a breakpoint flip rebuilds the widgets but loses no data.
    let contacts = signal(seed());
    let next_id = signal(6u64);
    let filter = signal(String::new());
    let selected = signal(None::<u64>);
    let draft_name = signal(String::new());
    let draft_surname = signal(String::new());

    // ---- Derived values -----------------------------------------------
    // The visible slice of the list: case-insensitive surname-prefix match.
    // If the filter hides the selected contact it stays selected — it just
    // isn't visible.
    let visible = memo(move || {
        let prefix = filter.with(|f| f.to_lowercase());
        contacts.with(|cs| {
            cs.iter()
                .filter(|c| c.surname.to_lowercase().starts_with(&prefix))
                .cloned()
                .collect::<Vec<_>>()
        })
    });

    // Blank-draft check shared by the Create and Update `enabled` bindings.
    // Capturing only `Copy` signals makes the closure `Copy` too.
    let drafts_filled = move || {
        draft_name.with(|n| !n.trim().is_empty()) && draft_surname.with(|s| !s.trim().is_empty())
    };

    // ---- Actions ------------------------------------------------------
    let create = move || {
        let name = draft_name.with(|s| s.trim().to_string());
        let surname = draft_surname.with(|s| s.trim().to_string());
        if name.is_empty() || surname.is_empty() {
            return;
        }
        let id = next_id.get_untracked();
        next_id.set(id + 1);
        contacts.update(|cs| cs.push(Contact { id, name, surname }));
        selected.set(Some(id));
    };
    let update = move || {
        let Some(id) = selected.get_untracked() else {
            return;
        };
        let name = draft_name.with(|s| s.trim().to_string());
        let surname = draft_surname.with(|s| s.trim().to_string());
        if name.is_empty() || surname.is_empty() {
            return;
        }
        contacts.update(|cs| {
            if let Some(c) = cs.iter_mut().find(|c| c.id == id) {
                c.name = name;
                c.surname = surname;
            }
        });
    };
    let delete = move || {
        let Some(id) = selected.get_untracked() else {
            return;
        };
        contacts.update(|cs| cs.retain(|c| c.id != id));
        selected.set(None);
        draft_name.set(String::new());
        draft_surname.set(String::new());
    };

    Page::new()
        // Filter row: the prefix applies live through the two-way binding.
        .child(
            HStack::new().child(Text::new("Filter:")).child(
                TextInput::new()
                    .placeholder("Surname prefix")
                    .bind(filter)
                    .grow(),
            ),
        )
        // Responsive body: only the arrangement lives inside the `Dyn`.
        .child(
            Dyn::new(move || {
                if bp.get() == Breakpoint::Compact {
                    VStack::new()
                        .spacing(Space::Group)
                        .child(contact_list(
                            contacts,
                            visible,
                            selected,
                            draft_name,
                            draft_surname,
                        ))
                        .child(form(draft_name, draft_surname))
                        .into()
                } else {
                    HStack::new()
                        .spacing(Space::Group)
                        .align(Align::Stretch)
                        .child(
                            contact_list(contacts, visible, selected, draft_name, draft_surname)
                                .grow(),
                        )
                        .child(form(draft_name, draft_surname).width(FORM_WIDTH))
                        .into()
                }
            })
            .grow(),
        )
        // Action row: each button enables itself only when it would do
        // something.
        .child(
            HStack::new()
                .spacing(Space::Button)
                .child(
                    Button::new("Create")
                        .on_click(create)
                        .enabled(drafts_filled),
                )
                .child(
                    Button::new("Update")
                        .on_click(update)
                        .enabled(move || selected.get().is_some() && drafts_filled()),
                )
                .child(
                    Button::new("Delete")
                        .on_click(delete)
                        .enabled(move || selected.get().is_some()),
                ),
        )
        .into()
}

/// The form's width beside the list. A fixed column for two short name
/// fields; no layout metric describes a form column yet.
const FORM_WIDTH: f32 = 220.0;

/// The scrolling contact list, with an empty state that says *why* it is
/// empty: no contacts at all, or a filter that matches none of them.
fn contact_list(
    contacts: Signal<Vec<Contact>>,
    visible: Memo<Vec<Contact>>,
    selected: Signal<Option<u64>>,
    draft_name: Signal<String>,
    draft_surname: Signal<String>,
) -> Scroll {
    Scroll::new(
        VStack::new()
            .spacing(Space::Xs)
            .child(show(
                move || visible.with(Vec::is_empty),
                move || {
                    Text::dynamic(move || {
                        if contacts.with(Vec::is_empty) {
                            "No contacts yet — use the form to add one.".into()
                        } else {
                            "No contacts match the filter.".into()
                        }
                    })
                    .color(ColorToken::SecondaryLabel)
                    .into()
                },
            ))
            .child(list(
                move || visible.get(),
                move |_, contact| contact_row(contact, selected, draft_name, draft_surname),
            )),
    )
}

/// One list row: a button that selects the contact and copies its fields
/// into the drafts (here, in the handler — not in an effect — so editing the
/// drafts never feeds back into the list). The label closure reads
/// `selected`, so a selection change patches just the affected buttons
/// instead of rebuilding the list; the unselected rows indent with spaces to
/// keep the labels aligned.
fn contact_row(
    contact: &Contact,
    selected: Signal<Option<u64>>,
    draft_name: Signal<String>,
    draft_surname: Signal<String>,
) -> View {
    let id = contact.id;
    let label = format!("{}, {}", contact.surname, contact.name);
    let (name, surname) = (contact.name.clone(), contact.surname.clone());
    Button::dynamic(move || {
        let marker = if selected.get() == Some(id) {
            "▸ "
        } else {
            "   "
        };
        format!("{marker}{label}")
    })
    .on_click(move || {
        selected.set(Some(id));
        draft_name.set(name.clone());
        draft_surname.set(surname.clone());
    })
    .into()
}

/// The name form: labeled inputs two-way bound to the draft signals. Each
/// label sits `Space::Related` above its field; the fields are
/// `Space::Control` apart.
fn form(draft_name: Signal<String>, draft_surname: Signal<String>) -> Column {
    Column::new()
        .gap(Space::Control)
        .child(field("Name", draft_name))
        .child(field("Surname", draft_surname))
}

/// One labeled text field of the form.
fn field(label: &'static str, draft: Signal<String>) -> VStack {
    VStack::new()
        .spacing(Space::Related)
        .child(Text::new(label))
        .child(TextInput::new().placeholder(label).bind(draft))
}
