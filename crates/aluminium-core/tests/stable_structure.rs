//! What the app did not change keeps its widget (W6-Q).
//!
//! Each case changes something next to a text field that holds a draft, the
//! keyboard focus and a composition in progress, and changes it back. The
//! field must stay the same widget, through every batch: not made again, not
//! destroyed, not written to.

mod common;
use aluminium_core::components::content::{
    Cell, Field, Form, Group, LabeledContent, NavigableRow, Section, Table, TableColumn,
};
use aluminium_core::components::layout::{Grid, HStack};
use aluminium_core::components::shell::{Sidebar, SidebarItem, SidebarSection};
use aluminium_core::headless::headless_capabilities;
use aluminium_core::theme::FormStyle;
use aluminium_core::{Capabilities, Prop, WidgetId};
use common::*;

const DRAFT: &str = "draft";
const COMPOSED: &str = "draft\u{3042}";
/// The caret, in the middle of the text.
const CARET: std::ops::Range<usize> = 2..4;

/// A text field, found by `id`.
fn input(id: &str) -> TextInput {
    TextInput::new().test_id(id)
}

/// The app of a case, and the field in it the user is in.
struct Held {
    ui: HeadlessUi,
    step: Signal<usize>,
    input: WidgetId,
}

impl Held {
    /// `build` with step 0, and the user composing in the field `kept`.
    fn new(build: impl Fn(usize) -> View + 'static) -> Self {
        Self::on(headless_capabilities(), build)
    }

    /// The same on a backend that can do `caps`.
    fn on(caps: Capabilities, build: impl Fn(usize) -> View + 'static) -> Self {
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let (to, build) = (slot.clone(), std::rc::Rc::new(build));
        let content = move || {
            let step = signal(0);
            to.set(Some(step));
            let build = build.clone();
            Dyn::new(move || build(step.get())).into()
        };
        let window = Window::new("Test", content).size(400.0, 300.0);
        let mut ui = HeadlessUi::with_capabilities(App::new().window(window), caps);
        ui.flush();
        let input = ui.find_by_test_id("kept").expect("the field");
        ui.focus(input);
        ui.type_text(input, DRAFT);
        ui.compose_text(input, COMPOSED);
        ui.select_text(input, CARET);
        Held {
            ui,
            step: slot.get().expect("built"),
            input,
        }
    }

    /// Go to `step`; what is wrong with the field afterwards.
    fn go(&mut self, step: usize) -> Result<(), String> {
        self.step.set(step);
        let batch = self.ui.core().flush();
        let id = self.input;
        let touched: Vec<String> = batch
            .iter()
            .filter(|m| match m {
                Mutation::Destroy { id: gone } => *gone == id,
                Mutation::SetProp {
                    id: to,
                    prop: Prop::Text(_),
                } => *to == id,
                Mutation::Create { props, .. } => props
                    .iter()
                    .any(|p| matches!(p, Prop::AccessibilityIdentifier(t) if t == "kept")),
                _ => false,
            })
            .map(|m| format!("{m:?}"))
            .collect();
        self.ui.apply_mutations(batch);
        if !touched.is_empty() {
            return Err(format!("sent {touched:?}"));
        }
        if self.ui.find_by_test_id("kept") != Some(id) {
            return Err("another widget".into());
        }
        if self.ui.focused() != Some(id) {
            return Err(format!("the focus is on {:?}", self.ui.focused()));
        }
        let w = self.ui.widget(id);
        if w.text != COMPOSED || !w.composing || w.text_selection != CARET {
            let (text, composing, at) = (&w.text, w.composing, &w.text_selection);
            return Err(format!(
                "text {text:?}, composing {composing}, selected {at:?}"
            ));
        }
        Ok(())
    }
}

/// The field stays through steps 1, 0, 1 and 0 of `build`.
fn keeps(what: &str, build: impl Fn(usize) -> View + 'static) {
    keeps_in(what, Held::new(build));
}

fn keeps_in(what: &str, mut held: Held) {
    for step in [1, 0, 1, 0] {
        if let Err(wrong) = held.go(step) {
            panic!("{what}, at step {step}: {wrong}");
        }
    }
}

const STYLES: [FormStyle; 3] = [FormStyle::Grouped, FormStyle::Columns, FormStyle::Stacked];

/// A field labelled `label` with an input of its own.
fn other(label: &str) -> Field {
    let id = format!("other.{label}");
    Field::new(label, move || TextInput::new().test_id(id.clone()))
}

/// The field the user is in.
fn kept(label: &str) -> Field {
    Field::new(label, || input("kept"))
}

/// A form of one section of `rows`, in every style.
fn keeps_in_a_form(what: &str, rows: impl Fn(usize) -> Section + Clone + 'static) {
    for style in STYLES {
        let rows = rows.clone();
        keeps(&format!("{what}, {style:?}"), move |step| {
            Form::new().style(style).section(rows(step)).into()
        });
    }
}

#[test]
fn a_form_row_that_comes_or_goes_leaves_the_others() {
    keeps_in_a_form("a row before", |step| {
        let mut section = Section::new("Account");
        if step == 1 {
            section = section.field(other("New"));
        }
        section.field(kept("Name")).field(other("Email"))
    });
    keeps_in_a_form("the row before", |step| {
        let mut section = Section::new("Account");
        if step == 0 {
            section = section.field(other("Old"));
        }
        section.field(kept("Name"))
    });
    keeps_in_a_form("another kind of row before", |step| {
        let mut section = Section::untitled();
        if step == 1 {
            section = section.row(NavigableRow::new("More", || {}));
            section = section.content(LabeledContent::new("Version", || Text::new("1")));
        }
        section.field(kept("Name"))
    });
}

#[test]
fn form_rows_change_places() {
    keeps_in_a_form("the first becomes the last", |step| {
        let section = Section::untitled();
        match step {
            0 => section
                .field(kept("Name"))
                .field(other("Email"))
                .field(other("Phone")),
            _ => section
                .field(other("Email"))
                .field(other("Phone"))
                .field(kept("Name")),
        }
    });
}

#[test]
fn a_label_that_changed_keeps_its_place_between_its_neighbours() {
    keeps_in_a_form("a count", |step| {
        Section::untitled()
            .field(other("Name"))
            .field(kept(&format!("Items ({step})")))
            .field(other("Email"))
    });
    keeps_in_a_form("another language", |step| {
        let names = [["Name", "Address", "City"], ["Nom", "Adresse", "Ville"]][step];
        Section::new(["Account", "Compte"][step])
            .field(other(names[0]))
            .field(kept(names[1]))
            .field(other(names[2]))
    });
    keeps_in_a_form("two of one label", |step| {
        let mut section = Section::untitled();
        if step == 1 {
            section = section.field(other("New"));
        }
        section
            .field(other("Name"))
            .field(other("Address"))
            .field(kept("Address"))
            .field(other("City"))
    });
    keeps_in_a_form("two of one label and no other", |step| {
        let mut section = Section::untitled();
        if step == 1 {
            section = section.field(other("New"));
        }
        section.field(other("Address")).field(kept("Address"))
    });
}

#[test]
fn a_form_row_gains_and_loses_what_is_around_its_control() {
    keeps_in_a_form("help and an error", |step| {
        let mut field = kept("Name");
        if step == 1 {
            field = field
                .help("As on your card.")
                .error("Too short")
                .required(true);
        }
        Section::untitled().field(other("Email")).field(field)
    });
    keeps_in_a_form("a subtitle and an icon", |step| {
        let mut field = kept("Name");
        if step == 1 {
            field = field.subtitle("Shown to others").icon("person");
        }
        Section::untitled().field(field).field(other("Email"))
    });
}

#[test]
fn a_section_gains_and_loses_its_title_and_footer() {
    keeps_in_a_form("a title", |step| {
        let section = match step {
            0 => Section::untitled(),
            _ => Section::new("Account"),
        };
        section.field(kept("Name"))
    });
    keeps_in_a_form("a footer", |step| {
        let section = Section::new("Account").field(kept("Name"));
        match step {
            0 => section,
            _ => section.footer("Only you see this."),
        }
    });
}

#[test]
fn a_section_that_comes_or_goes_leaves_the_others() {
    for style in STYLES {
        keeps(&format!("a section before, {style:?}"), move |step| {
            let mut form = Form::new().style(style);
            if step == 1 {
                form = form.section(Section::new("New").field(other("Email")));
            }
            form.section(Section::new("Account").field(kept("Name")))
                .section(Section::new("Last").field(other("Phone")))
                .into()
        });
        keeps(&format!("sections change places, {style:?}"), move |step| {
            let mut sections = vec![
                Section::new("Account").field(kept("Name")),
                Section::new("Last").field(other("Phone")),
            ];
            if step == 1 {
                sections.reverse();
            }
            let form = Form::new().style(style);
            sections.into_iter().fold(form, Form::section).into()
        });
    }
}

#[test]
fn a_grid_row_of_other_cells_comes_and_goes() {
    keeps("a heading before", |step| {
        let mut grid = Grid::new();
        if step == 1 {
            grid = grid.row([Text::new("Account")]);
        }
        let cells: [View; 2] = [Text::new("Name").into(), input("kept").into()];
        grid.row(cells).into()
    });
    keeps("a cell before", |step| {
        let mut cells: Vec<View> = Vec::new();
        if step == 1 {
            cells.push(Text::new("Name").into());
        }
        cells.push(input("kept").into());
        Grid::new().row([Text::new("Account")]).row(cells).into()
    });
}

#[test]
fn a_plain_list_keeps_what_is_around_a_change() {
    keeps("a banner before", |step| {
        let mut column = Column::new();
        if step == 1 {
            column = column.child(Text::new("Offline"));
        }
        column
            .child(input("kept"))
            .child(Button::new("Save"))
            .into()
    });
    keeps("another kind before", |step| {
        let column = match step {
            0 => Column::new().child(Text::new("Offline")),
            _ => Column::new().child(Button::new("Reconnect")),
        };
        column.child(input("kept")).into()
    });
    // A button whose look follows the theme is no field.
    keeps("a button that leaves and a keyed box that moves", |step| {
        let field = || View::from(Column::new().child(TextInput::new())).key("box");
        let column = match step {
            0 => Column::new().child(Button::new("Save")),
            _ => Column::new().child(field()),
        };
        let column = column.child(input("kept"));
        match step {
            0 => column.child(field()).into(),
            _ => column.into(),
        }
    });
    // Nor is a box one that has another look.
    keeps("one of two boxes before", |step| {
        let field = || Column::new().child(TextInput::new());
        let mut column = Column::new().child(field());
        if step == 0 {
            column = column.child(field());
        }
        column.child(input("kept")).child(TextInput::new()).into()
    });
    keeps("a wrapper before", |step| {
        let mut column = Column::new();
        if step == 1 {
            column = column.child(Surface::new().child(Text::new("Offline")));
        }
        column.child(Row::new().child(input("kept"))).into()
    });
}

#[test]
fn a_sidebar_keeps_its_parts_while_the_others_come_and_go() {
    let sidebar = || Sidebar::new(signal(Some("inbox"))).footer_action(input("kept"));
    let inbox = || SidebarSection::untitled().item(SidebarItem::new("inbox", "Inbox"));
    keeps("a pinned destination", move |step| {
        let sidebar = sidebar().section(inbox());
        match step {
            0 => sidebar.into(),
            _ => sidebar.footer(SidebarItem::new("trash", "Trash")).into(),
        }
    });
    keeps("a name and a section", move |step| {
        let sidebar = sidebar().section(inbox());
        match step {
            0 => sidebar.into(),
            _ => sidebar
                .label("Mail")
                .section(SidebarSection::new("Tags").item(SidebarItem::new("home", "Home")))
                .into(),
        }
    });
}

#[test]
fn a_group_gains_and_loses_its_title() {
    let group = |step| match step {
        0 => Group::untitled(),
        _ => Group::new("Account"),
    };
    keeps("a title", move |step| {
        group(step).child(input("kept")).into()
    });
    // Also where the stack around it styles it.
    keeps("in a stack", move |step| {
        let group = group(step).child(input("kept"));
        HStack::new().child(group).child(Text::new("beside")).into()
    });
    keeps("in a grid", move |step| {
        let group: View = group(step).child(input("kept")).into();
        Grid::new().row([Text::new("Name").into(), group]).into()
    });
}

#[test]
fn a_form_row_gains_and_loses_its_label() {
    for (what, label) in [("a label", ["", "Name"]), ("none", ["Name", ""])] {
        keeps_in_a_form(what, move |step| {
            Section::untitled()
                .field(other("Email"))
                .field(kept(label[step]))
        });
        keeps_in_a_form(&format!("{what} of content"), move |step| {
            let content = LabeledContent::new(label[step], || input("kept"));
            Section::untitled().field(other("Email")).content(content)
        });
        keeps_in_a_form(&format!("{what} of a field with a width"), move |step| {
            let field = Field::new(label[step], || input("kept").width(120.0));
            Section::untitled().field(field)
        });
    }
}

/// The composed table: a native one makes its cells anew with it.
#[test]
fn a_composed_table_gains_and_loses_its_label() {
    let mut composed = headless_capabilities();
    composed.tables = false;
    for named in [1, 0] {
        let build =
            move |step| {
                let mut table = Table::new(|| vec!["one", "two"], |row| *row).column(
                    TableColumn::new("name", "Name", |row: &&str| match *row {
                        "one" => Cell::view(|| input("kept")),
                        _ => Cell::view(|| input("other")),
                    }),
                );
                if step == named {
                    table = table.label("Machines");
                }
                table.into()
            };
        keeps_in("a composed table", Held::on(composed, build));
    }
}
