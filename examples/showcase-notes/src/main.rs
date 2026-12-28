//! Notes — the showcase document app (`docs/design/WAVE4B.md` §3.3).
//!
//! Folders in a sidebar, the folder's notes in a list and the selected
//! note in an editor: one definition that becomes Notes on a Mac, a
//! Fluent app on Windows and a GNOME app on Linux. Everything here is the
//! same on every platform (the component tree, the commands, the
//! destinations, the sample data and the state); what differs comes from
//! the idiom, the preset and the backend's capabilities, never from this
//! file.
//!
//! * **Commands, declared once** (`App::commands`): New Note, New Folder,
//!   Delete (confirmed with an `Alert` that has a "Don't ask again"
//!   checkbox, then undoable from a `Toast`), Move to Folder, Share (copies
//!   the note to the clipboard), Find, Toggle Sidebar, Settings, and the
//!   platform's standard Edit, Window and Help commands. The menu bar, the
//!   toolbar, the note list's context menu and the buttons all derive
//!   from them.
//! * **Navigation**: a `NavigationSplit` whose sidebar lists the folders
//!   with counts, and whose content is the note list beside the editor.
//!   Below the compact width the sidebar collapses and the list and the
//!   editor become a stack: choosing a note shows the editor, Back returns
//!   to the list with the selection kept.
//! * **Empty states**: no note selected, an empty folder, and a search
//!   with no results.
//! * **Settings** (`App::settings`): General and Editor panes, presented
//!   as a window, a page or a dialog by the idiom.
//!
//! Sample data is fixed in the source and "today" is a constant, so every
//! scene is deterministic.
//!
//! Run natively:            cargo run -p showcase-notes
//! Validate without a GUI:  ALUMINIUM_HEADLESS=1 cargo run -p showcase-notes
//!
//! For screenshots, `NOTES_SCENE=<scene>` opens the app in one of the
//! scenes of `scenes/notes.scenes` (`search`, `delete-alert`, …) and
//! `NOTES_APPEARANCE=dark` forces dark mode. Only `main` reads them.

use aluminium::components::shell::{
    invoke_command, use_toasts, Alert, AlertAction, Command, CommandButton, CommandGroup,
    CommandMenu, Commands, Dialog, NavigationSplit, Settings, SettingsPane, Sidebar, SidebarItem,
    SidebarSection, StatusBar, Toast, Toasts, Toolbar as ShellToolbar, ToolbarItem as ShellItem,
};
use aluminium::prelude::*;
use aluminium::reactive::{create_scope, dispose_scope, run_in_scope, Scope};
use aluminium::theme::{row_inset, Platform};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

// ---------------------------------------------------------------------------
// Dates

/// A calendar day. Notes carry fixed dates, and "today" is [`TODAY`], so
/// no scene depends on the clock.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Day {
    year: i32,
    month: u32,
    day: u32,
}

/// The day the sample data treats as today: Sunday 13 December 2026.
pub const TODAY: Day = Day::new(2026, 12, 13);

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

impl Day {
    pub const fn new(year: i32, month: u32, day: u32) -> Self {
        Day { year, month, day }
    }

    /// Days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
    fn number(self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let m = i64::from(self.month);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// 0 is Monday.
    fn weekday(self) -> usize {
        // 1970-01-01 was a Thursday.
        (self.number() + 3).rem_euclid(7) as usize
    }

    fn month_name(self) -> &'static str {
        MONTHS[(self.month - 1) as usize]
    }

    /// The short label a note list shows: "Today", "Yesterday", a weekday
    /// within the last week, else the day and month (and the year when it
    /// is not this year's).
    pub fn short_label(self) -> String {
        let ago = TODAY.number() - self.number();
        match ago {
            0 => "Today".into(),
            1 => "Yesterday".into(),
            2..=6 => WEEKDAYS[self.weekday()].into(),
            _ if self.year == TODAY.year => format!("{} {}", self.day, &self.month_name()[..3]),
            _ => format!("{} {} {}", self.day, &self.month_name()[..3], self.year),
        }
    }

    /// The long label the editor shows: "12 December 2026".
    pub fn long_label(self) -> String {
        format!("{} {} {}", self.day, self.month_name(), self.year)
    }
}

// ---------------------------------------------------------------------------
// Data

/// A folder's id. [`TRASH`] is the Trash.
pub type FolderId = u32;

/// The Trash: where deleted notes go, and where they can be restored from.
pub const TRASH: FolderId = 0;

/// A sidebar destination: every note, or one folder.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Place {
    All,
    Folder(FolderId),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Folder {
    pub id: FolderId,
    pub name: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Note {
    pub id: u64,
    pub folder: FolderId,
    pub title: String,
    pub body: String,
    pub created: Day,
    pub edited: Day,
    /// Edit order within a day: higher is more recent.
    pub seq: u64,
    /// The folder a note in the Trash came from.
    pub was_in: Option<FolderId>,
}

impl Note {
    /// The title, or "New Note" while it has none.
    pub fn display_title(&self) -> String {
        let t = self.title.trim();
        if t.is_empty() {
            "New Note".into()
        } else {
            t.to_string()
        }
    }

    /// The first line of the body, for the list's subtitle.
    fn snippet(&self) -> String {
        let line = self
            .body
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("No additional text");
        line.trim_start_matches("- ").to_string()
    }

    fn matches(&self, query: &str) -> bool {
        self.title.to_lowercase().contains(query) || self.body.to_lowercase().contains(query)
    }

    /// The note as plain text, for Share.
    fn plain_text(&self) -> String {
        format!("{}\n\n{}", self.display_title(), self.body)
    }
}

/// The four sample folders.
pub fn seed_folders() -> Vec<Folder> {
    [
        (TRASH, "Trash"),
        (1, "Work"),
        (2, "Personal"),
        (3, "Recipes"),
    ]
    .into_iter()
    .map(|(id, name)| Folder {
        id,
        name: name.into(),
    })
    .collect()
}

/// The eleven sample notes, with fixed dates.
pub fn seed_notes() -> Vec<Note> {
    let notes: [(FolderId, &str, &str, Day); 11] = [
        (
            1,
            "Design review",
            "Agenda for Thursday\n- Wave 4 captures\n- Fluent flip\n- Open questions",
            Day::new(2026, 12, 12),
        ),
        (
            1,
            "Release notes",
            "Draft of the 0.4 notes: shell components, platform defaults, the gallery.",
            Day::new(2026, 12, 7),
        ),
        (
            1,
            "Offsite ideas",
            "A boat. No laptops. Someone else cooks.",
            Day::new(2026, 12, 3),
        ),
        (
            1,
            "Hiring loop",
            "Two design engineers, one Windows specialist.",
            Day::new(2026, 11, 26),
        ),
        (
            1,
            "Quarterly goals",
            "Ship wave 4. Bindings for Node and Bun. Fewer flaky tests.",
            Day::new(2026, 11, 2),
        ),
        (
            2,
            "Groceries",
            "Oats, lemons, coffee, parmesan, basil",
            Day::new(2026, 12, 11),
        ),
        (
            2,
            "Books to read",
            "The Design of Everyday Things\nThinking with Type",
            Day::new(2026, 12, 1),
        ),
        (
            2,
            "Garden plan",
            "Tulips by the fence in October; move the rosemary.",
            Day::new(2026, 10, 18),
        ),
        (
            2,
            "Trip to Lisbon",
            "Tram 28 early, pastéis in Belém, the tile museum.",
            Day::new(2026, 9, 5),
        ),
        (
            3,
            "Sourdough",
            "500 g flour, 350 g water, 100 g starter, 10 g salt. Fold every 30 minutes.",
            Day::new(2026, 12, 9),
        ),
        (
            3,
            "Weeknight dal",
            "Red lentils, turmeric, cumin, a tin of tomatoes, lemon at the end.",
            Day::new(2026, 11, 20),
        ),
    ];
    notes
        .into_iter()
        .zip(1u64..)
        .map(|((folder, title, body, day), id)| Note {
            id,
            folder,
            title: title.into(),
            body: body.into(),
            created: day,
            edited: day,
            seq: 0,
            was_in: None,
        })
        .collect()
}

/// How the note list is sorted, in the order the setting offers them.
pub const SORT_OPTIONS: [&str; 3] = ["Date Edited", "Date Created", "Title"];

/// The editor's text sizes, in points: a user setting, not a theme value.
pub const TEXT_SIZE_MIN: f64 = 10.0;
/// See [`TEXT_SIZE_MIN`].
pub const TEXT_SIZE_MAX: f64 = 24.0;
/// See [`TEXT_SIZE_MIN`].
pub const TEXT_SIZE_DEFAULT: f64 = 14.0;

// ---------------------------------------------------------------------------
// Command ids (rule 4 of WAVE4B §3.1: every command surface has its id)

pub const NEW_NOTE: &str = "note.new";
pub const NEW_FOLDER: &str = "folder.new";
pub const DELETE: &str = "note.delete";
pub const MOVE: &str = "note.move";
pub const SHARE: &str = "note.share";
pub const FIND: &str = "edit.find";
pub const TOGGLE_SIDEBAR: &str = "view.sidebar";

// ---------------------------------------------------------------------------
// State

/// The app's state: signals created once, shared by the window, the
/// commands and the settings. Cheap to clone.
#[derive(Clone)]
pub struct Notes {
    pub folders: Signal<Vec<Folder>>,
    pub notes: Signal<Vec<Note>>,
    pub place: Signal<Option<Place>>,
    pub selected: Signal<Option<u64>>,
    pub search: Signal<String>,
    /// The search bar Find reveals above the list.
    pub search_bar: Signal<bool>,
    /// The note edited in this session ("Edited just now").
    pub edited_now: Signal<Option<u64>>,
    /// Toggle Sidebar's state: `true` hides the sidebar.
    pub sidebar_hidden: Signal<bool>,
    /// At compact width: the editor is shown instead of the list.
    pub detail_shown: Signal<bool>,
    // Settings.
    pub default_folder: Signal<usize>,
    pub sort_by: Signal<usize>,
    pub confirm_delete: Signal<bool>,
    pub text_size: Signal<f64>,
    /// Whether copying to the clipboard has worked: Share turns itself off
    /// after the system refuses a copy.
    pub clipboard_works: Signal<bool>,
    /// How many dialogs (alerts included) are open, each with its own
    /// reactive scope for its draft state: the count goes down when a
    /// dialog's scope is disposed, so a test can see that none outlives its
    /// dialog.
    pub dialogs_open: Rc<Cell<usize>>,
    /// Whether each dialog's draft signal is still alive, in the order the
    /// dialogs opened: a test checks that none outlives its dialog.
    pub dialog_drafts: Rc<RefCell<Vec<DraftAlive>>>,
    /// A scope owned by the window, set when the window is built: dialog
    /// scopes are its children, so closing the window disposes them.
    window_scope: Rc<Cell<Option<Scope>>>,
    next_id: Signal<u64>,
    next_folder: Signal<FolderId>,
    next_seq: Signal<u64>,
    /// The window's toast queue, set when the window is built: commands run
    /// outside the window's scope.
    toasts: Rc<RefCell<Option<Toasts>>>,
    search_field: FocusHandle,
}

impl Default for Notes {
    fn default() -> Self {
        Self::new()
    }
}

impl Notes {
    pub fn new() -> Self {
        let notes = seed_notes();
        let next_id = notes.len() as u64 + 1;
        Notes {
            folders: signal(seed_folders()),
            notes: signal(notes),
            place: signal(Some(Place::Folder(1))),
            selected: signal(Some(1)),
            search: signal(String::new()),
            search_bar: signal(false),
            edited_now: signal(None),
            sidebar_hidden: signal(false),
            detail_shown: signal(false),
            default_folder: signal(0),
            sort_by: signal(0),
            confirm_delete: signal(true),
            text_size: signal(TEXT_SIZE_DEFAULT),
            clipboard_works: signal(true),
            dialogs_open: Rc::default(),
            dialog_drafts: Rc::default(),
            window_scope: Rc::default(),
            next_id: signal(next_id),
            next_folder: signal(4),
            next_seq: signal(1),
            toasts: Rc::default(),
            search_field: FocusHandle::new(),
        }
    }

    /// Run `f` in a reactive scope of its own, for a dialog's draft state
    /// (a text field's contents, a checkbox), and return the handle that
    /// disposes it when the dialog closes.
    fn dialog_scope<T: Clone + 'static>(
        &self,
        f: impl FnOnce() -> Signal<T>,
    ) -> (DialogScope, Signal<T>) {
        let open = self.dialogs_open.clone();
        let make = move || {
            create_scope(move || {
                open.set(open.get() + 1);
                on_cleanup(move || open.set(open.get() - 1));
                f()
            })
        };
        // Commands run outside the window's scope: put the dialog's under
        // it, so closing the window disposes an open dialog's state.
        let (scope, draft) = match self.window_scope.get() {
            Some(window) => run_in_scope(window, make),
            None => make(),
        };
        self.dialog_drafts
            .borrow_mut()
            .push(Rc::new(move || draft.try_get().is_some()));
        (DialogScope(Rc::new(Cell::new(Some(scope)))), draft)
    }

    /// The folders a note can be in (all but the Trash), in order.
    pub fn user_folders(&self) -> Vec<Folder> {
        self.folders
            .with(|fs| fs.iter().filter(|f| f.id != TRASH).cloned().collect())
    }

    pub fn folder_name(&self, id: FolderId) -> String {
        self.folders.with(|fs| {
            fs.iter()
                .find(|f| f.id == id)
                .map(|f| f.name.clone())
                .unwrap_or_default()
        })
    }

    /// The title of a destination.
    pub fn place_title(&self, place: Option<Place>) -> String {
        match place {
            Some(Place::All) | None => "All Notes".into(),
            Some(Place::Folder(id)) => self.folder_name(id),
        }
    }

    /// The number of notes a destination shows (before searching).
    pub fn count(&self, place: Place) -> usize {
        self.notes
            .with(|ns| ns.iter().filter(|n| in_place(n, place)).count())
    }

    /// The notes the list shows: the destination's, or every note matching
    /// the search, sorted by the setting. Tracked.
    pub fn visible(&self) -> Vec<Note> {
        let query = self.search.with(|s| s.trim().to_lowercase());
        let place = self.place.get().unwrap_or(Place::All);
        let mut shown: Vec<Note> = self.notes.with(|ns| {
            ns.iter()
                .filter(|n| {
                    if query.is_empty() {
                        in_place(n, place)
                    } else {
                        n.folder != TRASH && n.matches(&query)
                    }
                })
                .cloned()
                .collect()
        });
        match self.sort_by.get() {
            1 => shown.sort_by_key(|n| std::cmp::Reverse((n.created, n.id))),
            2 => shown.sort_by_key(|n| n.display_title().to_lowercase()),
            _ => shown.sort_by_key(|n| std::cmp::Reverse((n.edited, n.seq))),
        }
        shown
    }

    pub fn note(&self, id: u64) -> Option<Note> {
        self.notes
            .with_untracked(|ns| ns.iter().find(|n| n.id == id).cloned())
    }

    /// The selected note, if it still exists. Tracked.
    pub fn selected_note(&self) -> Option<Note> {
        let id = self.selected.get()?;
        self.notes
            .with(|ns| ns.iter().find(|n| n.id == id).cloned())
    }

    fn has_selection(&self) -> bool {
        self.selected_note().is_some()
    }

    /// Edit the note `id`, marking it edited now.
    fn edit(&self, id: u64, f: impl FnOnce(&mut Note)) {
        let seq = self.next_seq.get_untracked();
        self.next_seq.set(seq + 1);
        self.notes.update(|ns| {
            if let Some(n) = ns.iter_mut().find(|n| n.id == id) {
                f(n);
                n.edited = TODAY;
                n.seq = seq;
            }
        });
        if self.edited_now.get_untracked() != Some(id) {
            self.edited_now.set(Some(id));
        }
    }

    /// The folder new notes go to: the destination's, or the default
    /// folder setting's under All Notes and the Trash.
    fn target_folder(&self) -> FolderId {
        match self.place.get_untracked() {
            Some(Place::Folder(id)) if id != TRASH => id,
            _ => {
                let folders = self.folders.with_untracked(|fs| {
                    fs.iter()
                        .filter(|f| f.id != TRASH)
                        .map(|f| f.id)
                        .collect::<Vec<_>>()
                });
                folders
                    .get(self.default_folder.get_untracked())
                    .or(folders.first())
                    .copied()
                    .unwrap_or(1)
            }
        }
    }

    /// New Note: an empty note at the top of the current folder, selected,
    /// with the search cleared so it is visible.
    pub fn new_note(&self) {
        batch(|| {
            let id = self.next_id.get_untracked();
            self.next_id.set(id + 1);
            let seq = self.next_seq.get_untracked();
            self.next_seq.set(seq + 1);
            let folder = self.target_folder();
            self.notes.update(|ns| {
                ns.push(Note {
                    id,
                    folder,
                    title: String::new(),
                    body: String::new(),
                    created: TODAY,
                    edited: TODAY,
                    seq,
                    was_in: None,
                })
            });
            if self.place.get_untracked() == Some(Place::Folder(TRASH)) {
                self.place.set(Some(Place::Folder(folder)));
            }
            if !self.search.get_untracked().is_empty() {
                self.search.set(String::new());
            }
            self.selected.set(Some(id));
            self.edited_now.set(Some(id));
            self.detail_shown.set(true);
        });
    }

    /// Add a folder and show it.
    pub fn add_folder(&self, name: &str) {
        let name = match name.trim() {
            "" => "Untitled Folder",
            n => n,
        }
        .to_string();
        batch(|| {
            let id = self.next_folder.get_untracked();
            self.next_folder.set(id + 1);
            self.folders.update(|fs| fs.push(Folder { id, name }));
            self.place.set(Some(Place::Folder(id)));
        });
    }

    /// The note the selection moves to when `id` leaves the list: the next
    /// one, else the previous one.
    fn neighbour(&self, id: u64) -> Option<u64> {
        let shown = untrack(|| self.visible());
        let i = shown.iter().position(|n| n.id == id)?;
        shown
            .get(i + 1)
            .or_else(|| i.checked_sub(1).and_then(|j| shown.get(j)))
            .map(|n| n.id)
    }

    /// Move the selected note to the Trash (or, in the Trash, delete it for
    /// good), select its neighbour, and offer Undo.
    pub fn delete_selected(&self) {
        if let Some(note) = self.selected.get_untracked().and_then(|id| self.note(id)) {
            self.delete_note(note.id, note.folder);
        }
    }

    /// Delete the note `id`, provided it is still in `folder` (where it was
    /// when the user asked): from a folder it goes to the Trash, with Undo;
    /// from the Trash it is deleted for good. If it was selected, its
    /// neighbour is.
    pub fn delete_note(&self, id: u64, folder: FolderId) {
        let Some(note) = self.note(id).filter(|n| n.folder == folder) else {
            return;
        };
        let was_selected = self.selected.get_untracked() == Some(id);
        let next = self.neighbour(id);
        let permanent = note.folder == TRASH;
        batch(|| {
            if permanent {
                self.notes.update(|ns| ns.retain(|n| n.id != id));
            } else {
                self.notes.update(|ns| {
                    if let Some(n) = ns.iter_mut().find(|n| n.id == id) {
                        n.was_in = Some(n.folder);
                        n.folder = TRASH;
                    }
                });
            }
            if was_selected {
                self.selected.set(next);
            }
        });
        if permanent {
            // The alert said this cannot be undone, so nothing offers to.
            self.toast(Toast::new("Note deleted"));
        } else {
            let me = self.clone();
            self.toast(
                Toast::new("Note moved to Trash").action("Undo", move || me.restore(note.clone())),
            );
        }
    }

    /// Undo a move to the Trash: put `note` back in its folder and select
    /// it, showing that folder if the list does not show the note.
    /// Only a note still in the Trash comes back: one deleted for good
    /// since (from the Trash, while this Undo was still offered) stays gone.
    pub fn restore(&self, note: Note) {
        if !untrack(|| self.note(note.id)).is_some_and(|n| n.folder == TRASH) {
            return;
        }
        batch(|| {
            self.notes.update(|ns| {
                if let Some(n) = ns.iter_mut().find(|n| n.id == note.id) {
                    n.folder = note.folder;
                    n.was_in = note.was_in;
                }
            });
            let shown = |s: &Self| untrack(|| s.visible()).iter().any(|n| n.id == note.id);
            if !shown(self) && !self.search.get_untracked().is_empty() {
                self.search.set(String::new());
            }
            if !shown(self) {
                self.place.set(Some(Place::Folder(note.folder)));
            }
            self.selected.set(Some(note.id));
        });
    }

    /// Delete, asking first unless the user said not to.
    pub fn confirm_and_delete(&self) {
        let Some(note) = self.selected.get_untracked().and_then(|id| self.note(id)) else {
            return;
        };
        if !self.confirm_delete.get_untracked() {
            self.delete_note(note.id, note.folder);
            return;
        }
        let permanent = note.folder == TRASH;
        let me = self.clone();
        // The checkbox is the alert's own state: it changes the setting only
        // when the user confirms the delete.
        let (scope, dont_ask) = self.dialog_scope(|| signal(false));
        // TODO(WS-10B2): `Command::confirm(Alert)` fixes the alert when the
        // commands are declared; this one names the note and differs in the
        // Trash, so Delete builds it per invocation (`confirm_with`).
        Alert::new(format!("Delete “{}”?", note.display_title()))
            .message(if permanent {
                "You can’t undo this action."
            } else {
                "You can restore it from Trash."
            })
            .style(AlertStyle::Warning)
            .action(AlertAction::destructive("Delete"))
            .action(AlertAction::cancel())
            .suppression("Don’t ask again", dont_ask)
            .on_choose(move |chosen| {
                // The note named in the alert, whatever is selected now.
                if chosen == Some(0) {
                    if dont_ask.get_untracked() {
                        me.confirm_delete.set(false);
                    }
                    me.delete_note(note.id, note.folder);
                }
                scope.close();
            })
            .show();
    }

    /// Move to Folder: a dialog with the folders the note is not in.
    pub fn ask_move(&self) {
        let Some(note) = self.selected.get_untracked().and_then(|id| self.note(id)) else {
            return;
        };
        let targets: Vec<Folder> = untrack(|| self.user_folders())
            .into_iter()
            .filter(|f| f.id != note.folder)
            .collect();
        if targets.is_empty() {
            return;
        }
        let names: Vec<String> = targets.iter().map(|f| f.name.clone()).collect();
        let (scope, choice) = self.dialog_scope(|| signal(0usize));
        let me = self.clone();
        Dialog::new("Move to Folder", move || {
            Field::new("Folder", {
                let names = names.clone();
                move || {
                    Select::new(names.clone())
                        .bind(choice)
                        .test_id("move.folder")
                }
            })
            .into_view()
        })
        .action(AlertAction::default("Move"))
        .action(AlertAction::cancel())
        .on_action(move |chosen| {
            if chosen == Some(0) {
                if let Some(f) = targets.get(choice.get_untracked()) {
                    me.move_note(note.id, f.id);
                }
            }
            scope.close();
        })
        .show();
    }

    pub fn move_note(&self, id: u64, folder: FolderId) {
        let next = self.neighbour(id);
        batch(|| {
            self.notes.update(|ns| {
                if let Some(n) = ns.iter_mut().find(|n| n.id == id) {
                    n.folder = folder;
                    n.was_in = None;
                }
            });
            if !untrack(|| self.visible()).iter().any(|n| n.id == id) {
                self.selected.set(next);
            }
        });
        let name = self.folder_name(folder);
        self.toast(Toast::new(format!("Moved to {name}")));
    }

    /// New Folder: a dialog asking for its name.
    pub fn ask_new_folder(&self) {
        let (scope, name) = self.dialog_scope(|| signal(String::new()));
        let me = self.clone();
        Dialog::new("New Folder", move || {
            TextInput::new()
                .bind(name)
                .placeholder("Name")
                .a11y_label("Folder name")
                .test_id("folder.name")
                .autofocus()
                .into_view()
        })
        .action(AlertAction::default("Create"))
        .action(AlertAction::cancel())
        .on_action(move |chosen| {
            if chosen == Some(0) {
                me.add_folder(&name.get_untracked());
            }
            scope.close();
        })
        .show();
    }

    /// Share: there is no share-sheet API, so the note's text goes to the
    /// clipboard.
    pub fn share(&self) {
        let Some(note) = self.selected.get_untracked().and_then(|id| self.note(id)) else {
            return;
        };
        // TODO(WS-1): disable Share from the start when the backend lacks
        // `clipboard_write` (`use_capabilities`); apps cannot read the
        // capabilities yet, so the first refused copy says so and turns
        // Share off.
        if set_clipboard_text(note.plain_text()) {
            self.toast(Toast::new("Copied to Clipboard"));
        } else {
            self.clipboard_works.set(false);
            self.toast(Toast::new("This system can’t copy to the clipboard"));
        }
    }

    /// Find: reveal the search bar above the list and focus it.
    // TODO(WS-10B2): focus the toolbar's search field once a toolbar search
    // item takes a `FocusHandle`.
    pub fn find(&self) {
        if !self.search_bar.get_untracked() {
            self.search_bar.set(true);
        }
        self.detail_shown.set(false);
        self.search_field.focus();
    }

    /// Select the note `id` and, at compact width, show it in place of the
    /// list.
    pub fn open_note(&self, id: u64) {
        batch(|| {
            self.selected.set(Some(id));
            self.detail_shown.set(true);
        });
    }

    fn toast(&self, toast: Toast) {
        let toasts = self.toasts.borrow().clone();
        if let Some(t) = toasts {
            t.show(toast);
        }
    }
}

fn in_place(note: &Note, place: Place) -> bool {
    match place {
        Place::All => note.folder != TRASH,
        Place::Folder(id) => note.folder == id,
    }
}

// ---------------------------------------------------------------------------
// Commands

/// Every command, declared once (WAVE4B §3.1 rule 3).
pub fn commands(state: &Notes) -> Commands {
    let s = state.clone();
    let new_note = Command::new(NEW_NOTE, "New Note")
        .icon(Icon::Edit)
        .shortcut(Shortcut::primary('n'))
        .help("Create a note in this folder")
        .on_invoke(move || s.new_note());
    let s = state.clone();
    let new_folder = Command::new(NEW_FOLDER, "New Folder")
        .icon(Icon::Folder)
        .shortcut(Shortcut::new(
            Key::Character('n'),
            Modifiers::PRIMARY | Modifiers::SHIFT,
        ))
        .on_invoke(move || s.ask_new_folder());
    let (s, e) = (state.clone(), state.clone());
    let delete = Command::new(DELETE, "Delete")
        .icon(Icon::Delete)
        .shortcut(Shortcut::new(Key::Delete, Modifiers::NONE))
        .role(aluminium::components::shell::CommandRole::Destructive)
        .help("Move the note to the Trash")
        .enabled_with(move || e.has_selection())
        .on_invoke(move || s.confirm_and_delete());
    let (s, e) = (state.clone(), state.clone());
    let move_to = Command::new(MOVE, "Move to Folder…")
        .icon(Icon::FolderOpen)
        .enabled_with(move || e.has_selection())
        .on_invoke(move || s.ask_move());
    let (s, e) = (state.clone(), state.clone());
    let share = Command::new(SHARE, "Share")
        .icon(Icon::Share)
        .help("Copy the note’s text to the clipboard")
        .enabled_with(move || e.clipboard_works.get() && e.has_selection())
        .on_invoke(move || s.share());
    let s = state.clone();
    let find = Command::new(FIND, "Find")
        .icon(Icon::Search)
        .shortcut(Shortcut::primary('f'))
        .on_invoke(move || s.find());
    let (s, hidden) = (state.clone(), state.sidebar_hidden);
    let toggle_sidebar = Command::new(TOGGLE_SIDEBAR, "Toggle Sidebar")
        .icon(Icon::Sidebar)
        .checked_with(move || !hidden.get())
        .on_invoke(move || s.sidebar_hidden.update(|h| *h = !*h));
    Commands::standard()
        .group(CommandGroup::File, [new_note, new_folder])
        .group(CommandGroup::Edit, [find])
        .group(
            CommandGroup::Custom("Note".into()),
            [delete, move_to, share],
        )
        .group(CommandGroup::View, [toggle_sidebar])
}

/// The note list's context menu: the same commands.
fn note_menu() -> Menu {
    CommandMenu::new()
        .command(SHARE)
        .command(MOVE)
        .separator()
        .command(DELETE)
        .into()
}

// ---------------------------------------------------------------------------
// Settings

/// The two settings panes (WAVE4B §3.3).
pub fn settings(state: &Notes) -> Settings {
    let general = {
        let s = state.clone();
        move || {
            let names: Vec<String> = s.user_folders().into_iter().map(|f| f.name).collect();
            let (default_folder, sort_by) = (s.default_folder, s.sort_by);
            Form::new()
                .section(
                    Section::untitled()
                        .field(Field::new("Default folder", move || {
                            Select::new(names.clone())
                                .bind(default_folder)
                                .test_id("settings.default-folder")
                        }))
                        .field(Field::new("Sort notes by", move || {
                            Select::new(SORT_OPTIONS)
                                .bind(sort_by)
                                .test_id("settings.sort")
                        }))
                        .field(Field::toggle("Confirm before deleting", s.confirm_delete)),
                )
                .into_view()
        }
    };
    let editor = {
        let s = state.clone();
        move || {
            let size = s.text_size;
            Form::new()
                .section(Section::untitled().field(Field::new("Text size", move || {
                    HStack::new()
                        .spacing(Space::Control)
                        .child(
                            Slider::new(TEXT_SIZE_MIN, TEXT_SIZE_MAX)
                                .bind(size)
                                .a11y_label("Text size")
                                .test_id("settings.text-size")
                                .grow(),
                        )
                        .child(
                            Text::dynamic(move || format!("{:.0} pt", size.get()))
                                .text_style(TextRole::Body)
                                .color(ColorToken::SecondaryLabel),
                        )
                })))
                .into_view()
        }
    };
    Settings::new()
        .pane(SettingsPane::new("General", Icon::Settings, general))
        .pane(SettingsPane::new("Editor", Icon::Edit, editor))
}

trait IntoViewExt: Sized + Into<View> {
    fn into_view(self) -> View {
        self.into()
    }
}
impl<T: Into<View>> IntoViewExt for T {}

/// Whether one dialog's draft signal is still alive.
pub type DraftAlive = Rc<dyn Fn() -> bool>;

/// The reactive scope of an open dialog's draft state (see
/// [`Notes::dialog_scope`]); closing the dialog disposes it, once.
#[derive(Clone)]
struct DialogScope(Rc<Cell<Option<Scope>>>);

impl DialogScope {
    fn close(&self) {
        if let Some(scope) = self.0.take() {
            dispose_scope(scope);
        }
    }
}

// ---------------------------------------------------------------------------
// The window

/// The window's default size (WAVE4B §3.3): the app's choice, no token.
pub const DEFAULT_SIZE: (f32, f32) = (1000.0, 640.0);
/// The window's minimum size: one column at compact width.
pub const MIN_SIZE: (f32, f32) = (400.0, 480.0);
/// The window width below which the sidebar collapses and the list and
/// editor stack: the end of `Breakpoint::Compact`, as `NavigationSplit`
/// uses.
pub const COMPACT_WIDTH: f32 = Breakpoint::COMPACT_MAX;

/// The app, as `main` runs it.
pub fn app() -> App {
    app_in(Notes::new(), None)
}

/// The app with `state`, opened in `scene` (see `scenes/notes.scenes`).
pub fn app_in(state: Notes, scene: Option<String>) -> App {
    let (c, s, w) = (state.clone(), state.clone(), state);
    let (width, height) = match scene.as_deref() {
        Some("compact") => MIN_SIZE,
        _ => DEFAULT_SIZE,
    };
    App::new()
        .name("Notes")
        .commands(move || commands(&c))
        .settings(move || settings(&s))
        .window(
            Window::new("Notes", {
                let w = w.clone();
                move || window(w.clone(), scene.clone())
            })
            .size(width, height)
            .min_size(MIN_SIZE.0, MIN_SIZE.1)
            .toolbar(move || toolbar(&w)),
        )
}

fn toolbar(state: &Notes) -> aluminium::Toolbar {
    let search = state.search;
    ShellToolbar::new()
        .item(ShellItem::command(NEW_NOTE).placement(ToolbarPlacement::Primary))
        .item(ShellItem::command(DELETE).placement(ToolbarPlacement::Primary))
        .item(ShellItem::command(SHARE).placement(ToolbarPlacement::Secondary))
        .item(ShellItem::search("Search").bind(search))
        .into()
}

pub fn window(state: Notes, scene: Option<String>) -> View {
    *state.toasts.borrow_mut() = Some(use_toasts());
    state.window_scope.set(Some(create_scope(|| ()).0));

    // The window title names the destination: "Notes — Work".
    if let Some(handle) = WindowHandle::current() {
        let s = state.clone();
        effect(move || {
            let title = format!("Notes — {}", s.place_title(s.place.get()));
            handle.set_title(title);
        });
    }

    // Choosing another destination clears a selection it does not show.
    {
        let s = state.clone();
        let previous = std::cell::Cell::new(s.place.get_untracked());
        effect(move || {
            let now = s.place.get();
            if previous.replace(now) != now {
                untrack(|| {
                    let id = s.selected.get();
                    if id.is_some() && !s.visible().iter().any(|n| Some(n.id) == id) {
                        s.selected.set(None);
                    }
                });
            }
        });
    }

    let body = {
        let s = state.clone();
        Dyn::new(move || {
            // Toggle Sidebar collapses the split as compact width does.
            // TODO(WS-10B2): `NavigationSplit::sidebar_visible` keeps the
            // split and its divider instead of rebuilding.
            let collapse = if s.sidebar_hidden.get() {
                f32::INFINITY
            } else {
                COMPACT_WIDTH
            };
            let (sb, ct) = (s.clone(), s.clone());
            NavigationSplit::new(move || sidebar(&sb), move || content(&ct))
                .collapse_below(collapse)
                .into()
        })
        .grow()
    };

    let mut root = Column::new().grow().child(body);
    if shows_status_bar() {
        root = root.child(status_bar(&state));
    }
    if let Some(scene) = scene {
        enter_scene(&state, &scene);
    }
    root.into()
}

/// GNOME apps rarely have a status bar (WAVE4B §3.3); the note count is
/// in the list's header there instead.
// TODO(WS-10B2): an idiom field for the status bar, so this is not a
// platform test in app code.
fn shows_status_bar() -> bool {
    use_theme().with(|t| t.idiom.platform != Platform::Linux)
}

fn count_label(n: usize) -> String {
    match n {
        1 => "1 note".into(),
        n => format!("{n} notes"),
    }
}

fn status_bar(state: &Notes) -> View {
    let (s, t) = (state.clone(), state.clone());
    // The settings page (Windows) has nothing to count (R5-W14).
    let settings = aluminium::components::shell::use_settings_page_shown();
    let in_settings = settings.clone();
    StatusBar::new()
        .leading(
            Text::dynamic(move || match settings() {
                true => String::new(),
                false => count_label(s.visible().len()),
            })
            .test_id("status.count"),
        )
        .trailing(
            Text::dynamic(move || match t.selected_note() {
                _ if in_settings() => String::new(),
                Some(n) if t.edited_now.get() == Some(n.id) => "Edited just now".into(),
                Some(n) => format!("Edited {}", n.edited.long_label()),
                None => String::new(),
            })
            .test_id("status.edited"),
        )
        .into()
}

fn sidebar(state: &Notes) -> View {
    let s = state.clone();
    let folders = Dyn::new(move || {
        let s = s.clone();
        let badge = |place: Place| {
            let (s, count) = (s.clone(), signal(String::new()));
            effect(move || {
                let n = s.count(place).to_string();
                untrack(|| count.set(n));
            });
            count
        };
        let mut library = SidebarSection::new("Library").item(
            SidebarItem::new(Place::All, "All Notes")
                .icon(Icon::Document)
                .badge(badge(Place::All)),
        );
        for folder in s.user_folders() {
            library = library.item(
                SidebarItem::new(Place::Folder(folder.id), folder.name.clone())
                    .icon(Icon::Folder)
                    .badge(badge(Place::Folder(folder.id))),
            );
        }
        let trash = SidebarSection::untitled().item(
            SidebarItem::new(Place::Folder(TRASH), "Trash")
                .icon(Icon::Delete)
                .badge(badge(Place::Folder(TRASH))),
        );
        Sidebar::new(s.place)
            .label("Folders")
            .section(library)
            .section(trash)
            .into()
    })
    .grow();
    // The footer action sits on the sidebar's material with the folders.
    // TODO(WS-10B2): a footer action slot on `Sidebar` (its `footer` takes
    // destinations only).
    Surface::new()
        .role(SurfaceRole::Sidebar)
        .grow()
        .child(folders)
        .child(
            Row::new()
                .padding(Space::Xs)
                .child(Button::command(NEW_FOLDER).button_style(ButtonStyle::Plain)),
        )
        .into()
}

fn content(state: &Notes) -> View {
    let s = state.clone();
    let size = use_window_size();
    let compact = memo(move || size.get().width < COMPACT_WIDTH);
    let list_width = use_theme().with(|t| t.layout.sidebar_width);
    Dyn::new(move || {
        if compact.get() {
            if s.detail_shown.get() && s.selected.get().is_some() {
                let back = s.detail_shown;
                // Back leads the editor's page, inside its margins.
                editor(
                    &s,
                    Some(move || {
                        Button::new("Back")
                            .button_style(ButtonStyle::Plain)
                            .test_id("nav.back")
                            .on_click(move || back.set(false))
                            .into()
                    }),
                )
            } else {
                // A click on a row opens its note, the selected one too (it
                // stays selected after Back): the list picks into a signal
                // of its own, empty each time the list is shown, rather
                // than navigating when the app's selection changes. Without
                // a context menu here, a secondary click does not pick (and
                // so open) a row; the note's commands stay in the toolbar
                // and the menus.
                // TODO(WS-10B2): a List activation on a single click, for
                // push navigation, in place of the pick signal.
                let pick = signal(None::<u64>);
                let open = s.clone();
                effect(move || {
                    if let Some(id) = pick.get() {
                        untrack(|| open.open_note(id));
                    }
                });
                note_list(&s, pick, false)
            }
        } else {
            SplitView::new()
                .pane(
                    Pane::new(note_list(&s, s.selected, true))
                        .size(list_width.ideal)
                        .limits(list_width.min, list_width.max),
                )
                .pane(
                    Pane::new(editor(&s, None::<fn() -> View>))
                        .limits(list_width.min, f32::INFINITY),
                )
                .into()
        }
    })
    .grow()
    .into()
}

/// The note list, selecting into `selection`: the app's selection beside
/// the editor, or the compact list's pick (see [`content`]), with the
/// note context menu if `menu`.
fn note_list(state: &Notes, selection: Signal<Option<u64>>, menu: bool) -> View {
    let s = state.clone();
    let visible = memo(move || s.visible());
    let header = {
        let s = state.clone();
        Text::dynamic(move || {
            if s.search.with(|q| q.trim().is_empty()) {
                s.place_title(s.place.get())
            } else {
                "Search Results".into()
            }
        })
        .text_style(TextRole::Headline)
        // Large text wraps in the narrow pane rather than clipping.
        .wrap()
        // The pane's title, as a group's: so the polish assertions measure
        // the gaps around it rather than across it.
        .polish_tag("group.title")
    };
    // Without a status bar (GNOME) the count goes under the title.
    // Columns, not `VStack`s, which move a label out by the room its
    // platform has round the text: a row's labels stay at its inset.
    let mut head = Column::new().gap(Space::Xs).child(header);
    if !shows_status_bar() {
        let v = visible;
        head = head.child(
            Text::dynamic(move || count_label(v.get().len()))
                .text_style(TextRole::Footnote)
                .color(ColorToken::SecondaryLabel)
                .test_id("list.count"),
        );
    }
    let search_bar = {
        let s = state.clone();
        let (shown, search) = (state.search_bar, state.search);
        show(
            move || shown.get(),
            move || {
                let s = s.clone();
                HStack::new()
                    .spacing(Space::Control)
                    .align(Align::Center)
                    .child(
                        TextInput::new()
                            .bind(search)
                            .placeholder("Search all notes")
                            .a11y_label("Search")
                            .test_id("list.search")
                            .focus_handle(&s.search_field)
                            .grow(),
                    )
                    .child(
                        Button::new("Done")
                            .button_style(ButtonStyle::Plain)
                            .test_id("list.search.done")
                            .on_click(move || {
                                batch(|| {
                                    s.search.set(String::new());
                                    s.search_bar.set(false);
                                })
                            }),
                    )
                    .into()
            },
        )
    };
    // The list builds its empty slot once, so the slot follows the search
    // itself.
    let empty = {
        let s = state.clone();
        move || {
            let s = s.clone();
            Dyn::new(move || empty_state(&s)).grow()
        }
    };
    // TODO(WS-10B2): `ListStyle::Pane` (#57), so the list runs edge to edge
    // beside the editor; the default boxed style draws its own border next
    // to the split divider.
    let mut list = List::new(
        move || visible.get(),
        |n: &Note| n.id,
        |n: &Note| {
            ListRow::new(n.display_title()).subtitle(format!(
                "{} · {}",
                n.edited.short_label(),
                n.snippet()
            ))
        },
    )
    .label("Notes")
    .selection(selection)
    .on_activate({
        let s = state.clone();
        move |ids| {
            if let Some(id) = ids.first() {
                s.open_note(*id);
            }
        }
    })
    .empty(empty);
    if menu {
        list = list.context_menu(|_| note_menu());
    }
    let (text_edge, height) = (row_text_edge(), list_head_height(false));
    Column::new()
        .grow()
        .child(
            Column::new()
                .min_height(height)
                // A small top inset: at compact width the split's Show
                // Sidebar row above brings its own.
                .padding(Insets {
                    top: Space::Xs.into(),
                    left: aluminium::theme::Length::Points(text_edge),
                    ..Insets::from((Space::RowInsetHorizontal, Space::Control))
                })
                .child(
                    Column::new()
                        .gap(Space::Control)
                        .child(head)
                        .child(search_bar),
                ),
        )
        .child(Column::new().grow().child(list))
        .into()
}

/// Where the text of the note list's rows starts, from the pane's edge: past
/// the list's inset and a row's own. The heading over the list starts there
/// too, on every platform (POL-G21).
fn row_text_edge() -> f32 {
    use_theme().with(|t| t.space(Space::Xxs) + row_inset(t, false))
}

/// How tall the heading over the note list is, on one line; `searching`:
/// with the search bar under it. What is centred beside the list, not under
/// the heading, starts as far down (see [`in_pane`]).
fn list_head_height(searching: bool) -> f32 {
    let theme = use_theme();
    let line = |role| theme.type_style(role).line_height;
    let mut height = line(TextRole::Headline);
    if !shows_status_bar() {
        height += theme.with(|t| t.space(Space::Xs)) + line(TextRole::Footnote);
    }
    theme.with(|t| {
        if searching {
            height += t.metrics.control_height(ControlSize::Regular);
        }
        // The inset at the top, the gap before the search bar's slot, which
        // is there without it too, and the inset at the bottom.
        t.space(Space::Xs) + height + 2.0 * t.space(Space::Control)
    })
}

/// `empty` in the middle of a pane, below its first `top` points. The room
/// is an empty state's with a message of up to three lines and a button,
/// whatever this one has: the icons and titles of two panes beside each other then
/// start at one height, though a message wraps in the narrow one (POL-G22).
fn in_pane(empty: EmptyState, top: f32) -> View {
    let theme = use_theme();
    let style = |role| theme.type_style(role);
    let text = 2.0 * style(TextRole::LargeTitle).size // the icon, as `EmptyState` draws it
        + style(TextRole::Title2).line_height
        + 3.0 * style(TextRole::Body).line_height;
    let room = theme.with(|t| {
        let around = 3.0 * t.space(Space::Related) + 2.0 * t.space(Space::Group);
        text + t.metrics.control_height(ControlSize::Regular) + around
    });
    Column::new()
        .grow()
        .padding(Insets {
            top: aluminium::theme::Length::Points(top),
            // The empty state has a margin of its own at the other sides.
            ..Insets::from(0.0)
        })
        .justify(Justify::Center)
        .child(Row::new().align(Align::Start).min_height(room).child(empty))
        .into()
}

/// What the note list shows while it has no rows: no search results, or
/// an empty folder.
fn empty_state(s: &Notes) -> View {
    let query = s.search.get();
    let query = query.trim();
    // Under the heading already.
    let top = 0.0;
    let empty = if !query.is_empty() {
        EmptyState::new(format!("No Results for “{query}”"))
            .icon("magnifyingglass")
            .message("Check the spelling or try another search.")
    } else {
        EmptyState::new("No Notes")
            .icon("folder")
            .message("Notes in this folder appear here.")
            .action("New Note", move || {
                invoke_command(NEW_NOTE);
            })
    };
    in_pane(empty, top)
}

/// How far in from its frame each platform's own controls draw their text
/// without a frame: a text field's, and a text area's. Measured in captures.
/// Windows' two are the same, to a pixel: there is nothing to make up for.
fn plain_text_insets(platform: Platform) -> (f32, f32) {
    match platform {
        // The field's cell; the text view's line fragment padding.
        Platform::MacOS => (2.0, 5.0),
        // The padding of Adwaita's flat entry; a text view has none.
        Platform::Linux => (2.0, 0.0),
        _ => (0.0, 0.0),
    }
}

/// The room the editor adds at both sides of a note's title and of its
/// body, so their text has one edge (POL-G20): what each lacks of the
/// wider inset of the two.
pub fn editor_text_margins(platform: Platform) -> (f32, f32) {
    let (title, body) = plain_text_insets(platform);
    let edge = title.max(body);
    (edge - title, edge - body)
}

/// `editor` with `side` more room at its left and right.
fn with_margins(side: f32, editor: impl Into<View>) -> Column {
    Column::new()
        .padding(Insets {
            left: side.into(),
            right: side.into(),
            ..Insets::from(0.0)
        })
        .child(editor)
}

/// The editor of the selected note; `leading` (Back at compact width) leads
/// its page.
fn editor(state: &Notes, leading: Option<impl Fn() -> View + 'static>) -> View {
    let s = state.clone();
    Dyn::new(move || {
        let Some(id) = s.selected.get() else {
            return no_selection(&s);
        };
        if untrack(|| s.note(id)).is_none() {
            return no_selection(&s);
        }
        let text_size = s.text_size.get() as f32;
        let (title, body, date) = (s.clone(), s.clone(), s.clone());
        let (et, eb) = (s.clone(), s.clone());
        let theme = use_theme();
        let title_size = theme.type_style(TextRole::Title2).size;
        let (title_margin, body_margin) = theme.with(|t| editor_text_margins(t.idiom.platform));
        // The editor is a full-width page: a readable column would leave
        // the pane's sides empty. It does not scroll; its text area does.
        let mut page = Page::new()
            .width(aluminium::components::PageWidth::Full)
            .scroll(aluminium::components::PageScroll::Never)
            .spacing(Space::Related);
        if let Some(leading) = &leading {
            // Back sits just under the split's Show Sidebar row, which
            // brings its own padding: the page's top margin would double it.
            page = page
                .margin(Insets {
                    top: Space::Xs.into(),
                    ..Insets::PAGE
                })
                .child(leading());
        }
        page.child(
            Text::dynamic(move || {
                date.note(id)
                    .map(|n| {
                        date.notes.with(|_| ());
                        n.edited.long_label()
                    })
                    .unwrap_or_default()
            })
            .text_style(TextRole::Footnote)
            .color(ColorToken::SecondaryLabel)
            .align_text(TextAlign::Center)
            .test_id("editor.date"),
        )
        .child(with_margins(
            title_margin,
            TextInput::new()
                .text(move || title.note(id).map(|n| n.title).unwrap_or_default())
                .on_input(move |t| et.edit(id, |n| n.title = t))
                .placeholder("Title")
                .a11y_label("Title")
                .test_id("editor.title")
                // On the page, as the body is: one document, not two
                // fields (POL-G20).
                .borderless()
                // Fill the pane: a text control has a default width.
                .width_percent(100.0)
                // The title takes the Title 2 role's size; text inputs
                // have no text-role setter.
                .font_size(title_size),
        ))
        .child(
            with_margins(
                body_margin,
                TextArea::new()
                    .text(move || body.note(id).map(|n| n.body).unwrap_or_default())
                    .on_input(move |t| eb.edit(id, |n| n.body = t))
                    .a11y_label("Note")
                    .test_id("editor.body")
                    .borderless()
                    // Fill the pane, as the title does.
                    .width_percent(100.0)
                    // The user's text size setting, not a theme value.
                    .font_size(text_size)
                    .grow(),
            )
            .grow(),
        )
        .into()
    })
    .grow()
    .into()
}

fn no_selection(state: &Notes) -> View {
    let empty = EmptyState::new("No Note Selected")
        .icon("square.and.pencil")
        .message("Select a note, or create a new one.")
        .action("New Note", || {
            invoke_command(NEW_NOTE);
        });
    // As far down as the list's own, which is under its heading.
    in_pane(empty, list_head_height(state.search_bar.get()))
}

// ---------------------------------------------------------------------------
// Scenes

/// The scenes of `scenes/notes.scenes`, by name. `main` (the default
/// window) is not listed.
pub const SCENES: [&str; 10] = [
    "no-selection",
    "empty-folder",
    "search",
    "search-empty",
    "context-menu",
    "delete-alert",
    "delete-toast",
    "settings",
    "compact",
    "sidebar-collapsed",
];

/// Put a freshly built window in `scene`, for screenshots
/// (`NOTES_SCENE`). The headless tests drive the same states through
/// input instead.
fn enter_scene(state: &Notes, scene: &str) {
    match scene {
        "no-selection" => state.selected.set(None),
        "empty-folder" => batch(|| {
            state.place.set(Some(Place::Folder(TRASH)));
            state.selected.set(None);
        }),
        "search" => state.search.set("release".into()),
        "search-empty" => batch(|| {
            state.search.set("zzz".into());
            state.selected.set(None);
        }),
        "delete-alert" => state.confirm_and_delete(),
        "delete-toast" => {
            state.confirm_delete.set(false);
            state.confirm_and_delete();
        }
        "settings" => {
            aluminium::components::shell::open_settings();
        }
        "sidebar-collapsed" => state.sidebar_hidden.set(true),
        // `compact` is the window size; `context-menu` needs a real
        // secondary click.
        _ => {}
    }
}

fn main() -> Result<(), aluminium::AluError> {
    let scene = std::env::var("NOTES_SCENE").ok();
    let mut app = app_in(Notes::new(), scene);
    if std::env::var("NOTES_APPEARANCE").as_deref() == Ok("dark") {
        app.windows[0].appearance = WindowAppearance::Dark;
    }
    app.run()
}
