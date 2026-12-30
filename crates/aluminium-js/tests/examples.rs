//! The TypeScript examples in `examples/`, loaded as `alu run` loads
//! them and driven through the headless backend: each test plays a short
//! session and checks what the user would see. CI also starts each one
//! with `alu run --headless`; this goes past the first frame.

use aluminium_capi::driver::command;
use aluminium_core::headless::FakeWidget;
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_js::{load_app, ErrorLog, ScriptApp, ScriptUi};
use serde_json::{json, Value};
use std::path::Path;

fn example(name: &str) -> (ScriptUi, ErrorLog) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    let script = load_app(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
    let ScriptApp { app, errors, .. } = script;
    (app.headless(), errors)
}

fn no_errors(errors: &ErrorLog) {
    assert!(errors.is_empty(), "{:?}", errors.messages());
}

/// Widgets of `kind`, in creation order.
fn all(ui: &ScriptUi, kind: WidgetKind) -> Vec<(WidgetId, &FakeWidget)> {
    let mut hits: Vec<(WidgetId, &FakeWidget)> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == kind)
        .map(|(id, w)| (*id, w))
        .collect();
    hits.sort_by_key(|(_, w)| w.order);
    hits
}

fn input(ui: &ScriptUi, placeholder: &str) -> WidgetId {
    all(ui, WidgetKind::TextInput)
        .into_iter()
        .find(|(_, w)| w.placeholder == placeholder)
        .unwrap_or_else(|| panic!("no input with placeholder {placeholder:?}"))
        .0
}

/// The widget with the accessible name `label`.
fn labelled(ui: &ScriptUi, label: &str) -> WidgetId {
    let hit = ui
        .widgets
        .iter()
        .find(|(_, w)| w.a11y_label.as_deref() == Some(label));
    *hit.unwrap_or_else(|| panic!("nothing is named {label:?}"))
        .0
}

/// Click the button with this text, native or drawn.
fn press(ui: &mut ScriptUi, label: &str) {
    drive(ui, json!({ "cmd": "click", "label": label }));
}

/// Carry out one of the driver's commands.
fn drive(ui: &mut ScriptUi, command: Value) {
    aluminium_capi::driver::command(ui.driver(), &command).unwrap_or_else(|e| panic!("{e}"));
    ui.settle();
}

/// Press the primary button on what shows `label`, a list's row say.
fn point_at(ui: &mut ScriptUi, label: &str) {
    for phase in ["down", "up"] {
        drive(
            ui,
            json!({ "cmd": "pointer", "label": label, "phase": phase, "dx": 0, "dy": 0 }),
        );
    }
}

fn menu(ui: &mut ScriptUi, path: &[&str]) {
    drive(ui, json!({ "cmd": "menu", "path": path }));
}

/// Press the row that shows `text`, which another widget may show too.
fn press_row(ui: &mut ScriptUi, text: &str) {
    let labels = all(ui, WidgetKind::Label);
    let row = labels
        .iter()
        .find(|(_, w)| w.text == text)
        .expect("a row")
        .0;
    for phase in ["down", "up"] {
        let press = json!({ "cmd": "pointer", "id": row.0, "phase": phase, "dx": 0, "dy": 0 });
        command(ui.driver(), &press).expect("a press");
    }
}

/// Press the row that shows `row`, and at once type `text` in `field`. This
/// app is told of the press at once, so that field may be gone.
fn press_then_type(ui: &mut ScriptUi, row: &str, field: WidgetId, text: &str) {
    press_row(ui, row);
    let typed = json!({ "cmd": "type", "id": field.0, "text": text });
    if let Err(e) = command(ui.driver(), &typed) {
        assert_eq!(e.to_string(), format!("no widget #{}", field.0));
    }
    ui.settle();
}

/// The accessible name of what has the focus.
fn focused(ui: &mut ScriptUi) -> Option<String> {
    let id = ui.driver().focused()?;
    ui.widget(id).a11y_label.clone()
}

fn answer(ui: &mut ScriptUi, title: &str, button: &str) {
    drive(
        ui,
        json!({ "cmd": "alert", "title": title, "button": button }),
    );
}

#[test]
fn counter() {
    let (mut ui, errors) = example("counter.ts");
    let count = labelled(&ui, "Count");
    assert_eq!(ui.widget(count).text, "0");
    let reset = ui.find_by_text("Reset").expect("Reset");
    assert!(!ui.widget(reset).enabled);
    ui.click("+1");
    ui.click("+1");
    ui.click("−1");
    assert_eq!(ui.widget(count).text, "1");
    assert!(ui.widget(reset).enabled);
    ui.click("Reset");
    assert_eq!(ui.widget(count).text, "0");
    assert!(!ui.widget(reset).enabled);
    no_errors(&errors);
}

#[test]
fn calc() {
    let (mut ui, errors) = example("calc.ts");
    for key in ["7", "×", "6", "="] {
        press(&mut ui, key);
    }
    assert!(ui.has_text("42"), "{:?}", ui.texts());
    // `=` repeats the last operation.
    press(&mut ui, "=");
    assert!(ui.has_text("252"), "{:?}", ui.texts());
    for key in ["C", "1", "÷", "0", "="] {
        press(&mut ui, key);
    }
    assert!(ui.has_text("Error"), "{:?}", ui.texts());
    no_errors(&errors);
}

#[test]
fn temperature() {
    let (mut ui, errors) = example("temperature.ts");
    let inputs = all(&ui, WidgetKind::TextInput);
    let (celsius, fahrenheit) = (inputs[0].0, inputs[1].0);
    ui.type_text(celsius, "100");
    assert_eq!(ui.widget(fahrenheit).text, "212");
    ui.type_text(fahrenheit, "abc");
    let error = "Not a number. Celsius keeps its last value.";
    assert!(ui.has_text(error), "{:?}", ui.texts());
    assert_eq!(ui.widget(celsius).text, "100", "keeps its last value");
    ui.click("−40°");
    assert_eq!(ui.widget(celsius).text, "-40");
    assert_eq!(ui.widget(fahrenheit).text, "-40");
    assert!(!ui.has_text(error), "{:?}", ui.texts());
    no_errors(&errors);
}

#[test]
fn colors() {
    let (mut ui, errors) = example("colors.ts");
    assert!(ui.has_text("#3A7BD5"), "{:?}", ui.texts());
    let preset = labelled(&ui, "Preset");
    assert_eq!(ui.widget(preset).selected, 6, "Custom");
    press(&mut ui, "Sky");
    assert!(ui.has_text("#87CEEB"), "{:?}", ui.texts());
    assert!(ui.has_text("rgb(135, 206, 235)"));
    // The swatch surface's background follows the mix.
    let swatch = ui.widget(labelled(&ui, "Swatch"));
    let fill = swatch.background.expect("swatch colour");
    assert_eq!((fill.r, fill.g, fill.b), (135, 206, 235));
    ui.flip(labelled(&ui, "Web safe"));
    assert!(ui.has_text("#99CCFF"), "{:?}", ui.texts());
    ui.set_slider(labelled(&ui, "Red"), 10.0);
    assert!(ui.has_text("#00CCFF"), "{:?}", ui.texts());
    assert_eq!(ui.widget(preset).selected, 6, "a mix of the user's own");
    // Custom brings the user's mix back after a preset.
    press(&mut ui, "Coral");
    press(&mut ui, "Custom");
    assert!(ui.has_text("#00CCFF"), "{:?}", ui.texts());
    no_errors(&errors);
}

#[test]
fn crud() {
    let (mut ui, errors) = example("crud.ts");
    let filter = |ui: &ScriptUi| labelled(ui, "Filter by surname");
    assert!(ui.has_text("No Contact Selected"), "{:?}", ui.texts());
    ui.type_text(filter(&ui), "must");
    assert!(ui.has_text("Max Mustermann") && ui.has_text("Erika Mustermann"));
    assert!(!ui.has_text("John Doe"), "{:?}", ui.texts());
    point_at(&mut ui, "Erika Mustermann");
    assert_eq!(ui.widget(labelled(&ui, "First name")).text, "Erika");
    // What is typed for one contact is never in the draft of the next.
    let field = labelled(&ui, "First name");
    press_then_type(&mut ui, "Max Mustermann", field, "Erik");
    assert_eq!(ui.widget(labelled(&ui, "First name")).text, "Max");
    point_at(&mut ui, "Erika Mustermann");
    assert_eq!(ui.widget(labelled(&ui, "First name")).text, "Erika");
    // The layout switches at the compact breakpoint; the state survives.
    ui.resize(WindowId(1), 400.0, 500.0);
    assert_eq!(ui.widget(labelled(&ui, "First name")).text, "Erika");
    // Delete asks first.
    menu(&mut ui, &["Edit", "Delete Contact…"]);
    answer(&mut ui, "Delete Erika Mustermann?", "Cancel");
    assert!(ui.has_text("Erika Mustermann"));
    press(&mut ui, "Delete…");
    answer(&mut ui, "Delete Erika Mustermann?", "Delete");
    assert!(!ui.has_text("Erika Mustermann") && ui.has_text("Max Mustermann"));
    ui.type_text(filter(&ui), "zz");
    assert!(ui.has_text("No Results"), "{:?}", ui.texts());
    // A new contact the filter would hide clears it.
    menu(&mut ui, &["File", "New Contact"]);
    assert_eq!(focused(&mut ui).as_deref(), Some("First name"));
    ui.type_text(labelled(&ui, "First name"), "Ada");
    ui.type_text(labelled(&ui, "Surname"), "Lovelace");
    press(&mut ui, "Create");
    assert_eq!(ui.widget(filter(&ui)).text, "");
    assert!(ui.has_text("Ada Lovelace"), "{:?}", ui.texts());
    // From one contact to a new one: its fields are others, and the first has the focus.
    point_at(&mut ui, "Max Mustermann");
    drive(&mut ui, json!({ "cmd": "focus", "label": "Surname" }));
    menu(&mut ui, &["File", "New Contact"]);
    assert_eq!(ui.widget(labelled(&ui, "First name")).text, "");
    assert_eq!(focused(&mut ui).as_deref(), Some("First name"));
    no_errors(&errors);
}

#[test]
fn tictactoe() {
    let (mut ui, errors) = example("tictactoe.ts");
    assert!(ui.has_text("X to move"));
    let name = |i: usize| format!("Row {}, column {}: empty", i / 3 + 1, i % 3 + 1);
    for i in [0, 3, 1, 4] {
        let id = labelled(&ui, &name(i));
        ui.driver().click_id(id);
        ui.settle();
    }
    // The winning move, from the keyboard.
    drive(&mut ui, json!({ "cmd": "focus", "label": name(2) }));
    drive(
        &mut ui,
        json!({ "cmd": "key", "window": 1, "key": "Space", "modifiers": 0 }),
    );
    assert!(ui.has_text("X wins") && ui.has_text("Three in the top row."));
    assert!(ui.has_text("X 1 · O 0 · Draws 0"), "{:?}", ui.texts());
    let last = labelled(&ui, &name(8));
    assert!(!ui.widget(last).clickable, "the round is over");
    press(&mut ui, "Play Again");
    assert!(ui.has_text("O to move"), "the loser opens the next round");
    let last = labelled(&ui, &name(8));
    ui.driver().click_id(last);
    ui.settle();
    assert!(ui.has_text("X to move"));
    menu(&mut ui, &["Game", "New Round"]);
    labelled(&ui, &name(8));
    no_errors(&errors);
}

#[test]
fn todo() {
    let (mut ui, errors) = example("todo.ts");
    assert!(ui.has_text("Nothing to Do"), "{:?}", ui.texts());
    let draft = input(&ui, "What needs doing?");
    for title in ["milk", "eggs", "bread"] {
        ui.type_text(draft, title);
        ui.submit(draft);
    }
    let listed = |ui: &ScriptUi| {
        let all = ["milk", "eggs", "bread"].into_iter();
        all.filter(|t| ui.has_text(t)).collect::<Vec<_>>()
    };
    assert_eq!(ui.widget(draft).text, "", "the binding clears the draft");
    assert!(ui.has_text("3 todos left"), "{:?}", ui.texts());
    drive(&mut ui, json!({ "cmd": "toggle", "label": "eggs done" }));
    assert!(ui.has_text("2 todos left"), "{:?}", ui.texts());
    press(&mut ui, "Clear Completed");
    assert_eq!(listed(&ui), ["milk", "bread"]);
    assert!(ui.has_text("Cleared 1 completed todo"), "{:?}", ui.texts());
    press(&mut ui, "Undo");
    assert_eq!(listed(&ui), ["milk", "eggs", "bread"]);
    point_at(&mut ui, "bread");
    menu(&mut ui, &["Edit", "Delete Todo"]);
    assert_eq!(listed(&ui), ["milk", "eggs"]);
    no_errors(&errors);
}

#[test]
fn notes() {
    let (mut ui, errors) = example("showcase-notes.ts");
    let title = |ui: &ScriptUi| ui.windows[&WindowId(1)].title.clone();
    let selected = |ui: &ScriptUi| ui.widget(labelled(ui, "Title")).text.clone();
    // Set while the window is built.
    assert_eq!(title(&ui), "Notes — Work");
    assert_eq!(selected(&ui), "Design review");
    // A title typed for one note is never the next one's.
    let field = labelled(&ui, "Title");
    press_then_type(&mut ui, "Release notes", field, "Late");
    assert_eq!(selected(&ui), "Release notes");
    assert!(ui.has_text("Design review") && !ui.has_text("Late"));
    press_row(&mut ui, "Design review");
    ui.settle();
    assert_eq!(selected(&ui), "Design review");
    let at = focused(&mut ui);
    assert_ne!(at.as_deref(), Some("Title"), "the user is in the list");
    // An edit reaches the list.
    let field = labelled(&ui, "Title");
    ui.type_text(field, "Design notes");
    assert!(ui.has_text("Design notes") && ui.has_text("Edited just now"));
    // Delete asks; Cancel leaves the note. The next one is selected after.
    menu(&mut ui, &["Note", "Delete"]);
    answer(&mut ui, "Delete “Design notes”?", "Cancel");
    assert!(ui.has_text("Design notes"));
    menu(&mut ui, &["Note", "Delete"]);
    drive(
        &mut ui,
        json!({ "cmd": "alertSuppress", "title": "Delete “Design notes”?" }),
    );
    answer(&mut ui, "Delete “Design notes”?", "Delete");
    assert!(!ui.has_text("Design notes") && ui.has_text("Note moved to Trash"));
    assert_eq!(selected(&ui), "Release notes");
    // Who types goes on typing in the note that is there next.
    drive(&mut ui, json!({ "cmd": "focus", "label": "Note" }));
    press(&mut ui, "Undo");
    assert_eq!(selected(&ui), "Design notes");
    assert_eq!(focused(&mut ui).as_deref(), Some("Note"));
    drive(&mut ui, json!({ "cmd": "focus", "label": "Title" }));
    // Not again: the user said so.
    menu(&mut ui, &["Note", "Delete"]);
    assert!(!ui.has_text("Design notes"), "{:?}", ui.texts());
    assert_eq!(focused(&mut ui).as_deref(), Some("Title"));
    // The dialogs.
    menu(&mut ui, &["Note", "Move to Folder…"]);
    press(&mut ui, "Move");
    assert!(!ui.has_text("Release notes") && ui.has_text("3 notes"));
    menu(&mut ui, &["File", "New Folder"]);
    let name = labelled(&ui, "Folder name");
    ui.type_text(name, "Ideas");
    press(&mut ui, "Create");
    assert_eq!(title(&ui), "Notes — Ideas");
    assert!(ui.has_text("No Notes"), "{:?}", ui.texts());
    // The search looks in every folder.
    drive(
        &mut ui,
        json!({ "cmd": "toolbarSearch", "window": 1, "prompt": "Search", "text": "dal" }),
    );
    assert!(ui.has_text("Weeknight dal") && ui.has_text("1 note"));
    // The compact stack: a note opens, Back returns to the list.
    ui.resize(WindowId(1), 420.0, 600.0);
    point_at(&mut ui, "Weeknight dal");
    assert_eq!(selected(&ui), "Weeknight dal");
    press(&mut ui, "Back");
    assert!(ui.find_by_text("Back").is_none() && ui.has_text("Weeknight dal"));
    no_errors(&errors);
}

#[test]
fn gallery() {
    let (mut ui, errors) = example("gallery.ts");
    // Every page, and what the View menu shows in place of one.
    for (page, shows) in [
        ("Text", "Type ramp"),
        ("Forms", "The address is checked as you type."),
        ("Lists", "Release notes"),
        ("Dialogs", "Dialog with a form"),
        ("Navigation", "The General tab’s content."),
        ("Feedback", "Storage is almost full."),
        ("Layout", "HStack, baseline alignment"),
        ("Design kit", "Sorbet"),
        ("Controls", "Selection and range"),
    ] {
        point_at(&mut ui, page);
        assert!(ui.has_text(shows), "{page}: {:?}", ui.texts());
    }
    for (command, shows) in [
        ("Show Pickers", "Calendar"),
        ("Show Color Pickers", "Wells and swatches"),
        ("Show Terminal", "Terminal"),
        ("Show Form Rows", "Icons and subtitles"),
        ("Show Tables", "Go to Row 5,000"),
    ] {
        drive(&mut ui, json!({ "cmd": "menu", "path": ["View", command] }));
        assert!(ui.has_text(shows), "{command}: {:?}", ui.texts());
    }
    point_at(&mut ui, "Dialogs");
    press(&mut ui, "Show Destructive Alert");
    drive(
        &mut ui,
        json!({ "cmd": "alert", "title": "Delete “Report”?", "button": "Archive" }),
    );
    assert!(ui.has_text("Chose Archive"));
    // The search filters the sidebar; the page stays.
    drive(
        &mut ui,
        json!({ "cmd": "toolbarSearch", "window": 1, "prompt": "Search", "text": "zzz" }),
    );
    assert!(ui.has_text("No Results") && ui.has_text("Chose Archive"));
    no_errors(&errors);
}

#[test]
fn primitives() {
    let (mut ui, errors) = example("primitives.ts");
    for kind in [
        WidgetKind::Label,
        WidgetKind::Button,
        WidgetKind::TextInput,
        WidgetKind::SecureInput,
        WidgetKind::TextArea,
        WidgetKind::Checkbox,
        WidgetKind::Slider,
        WidgetKind::ProgressBar,
        WidgetKind::Select,
        WidgetKind::Switch,
        WidgetKind::RadioGroup,
        WidgetKind::NumberInput,
        WidgetKind::Divider,
        WidgetKind::Image,
        WidgetKind::Surface,
        WidgetKind::Scroll,
    ] {
        assert!(!all(&ui, kind).is_empty(), "it shows a {kind:?}");
    }
    assert!(ui.has_text("760 × 560 pt · Medium"), "{:?}", ui.texts());
    ui.click("Click me");
    assert!(ui.has_text("1 clicks"));
    let next = ui.find_by_text("Continue").expect("Continue");
    assert!(!ui.widget(next).enabled);
    ui.toggle("I have read the fine print");
    assert!(ui.widget(next).enabled);
    let fruit = all(&ui, WidgetKind::Select)[0].0;
    ui.select(fruit, 2);
    assert!(ui.has_text("Picked: Cherry"));
    // Below 600 pt the sections stack; the state survives the rebuild.
    ui.resize(WindowId(1), 400.0, 560.0);
    assert!(ui.has_text("400 × 560 pt · Compact"), "{:?}", ui.texts());
    assert!(ui.has_text("1 clicks") && ui.has_text("Picked: Cherry"));
    // The image strip fits the scroll viewport at every supported width.
    for width in [320.0, 400.0, 599.0, 600.0, 760.0, 999.0, 1000.0, 1400.0] {
        ui.resize(WindowId(1), width, 560.0);
        let viewport = all(&ui, WidgetKind::Scroll)[0].1.frame.width;
        for (_, image) in all(&ui, WidgetKind::Image) {
            let (x, w) = (image.frame.x, image.frame.width);
            assert!(
                x >= 0.0 && x + w <= viewport + 0.5,
                "at {width} pt, an image spans {x}…{} in a {viewport} pt viewport",
                x + w
            );
        }
    }
    no_errors(&errors);
}

/// fonts.ts registers Typable Sans from files beside it (relative to the
/// module) and names it: its sample measures in Typable's own advances,
/// not the system font's, and an unregistered family falls back quietly.
#[test]
fn fonts_registers_typable_sans_and_draws_with_it() {
    use aluminium_core::{Figures, FontFamily};
    let (mut ui, errors) = example("fonts.ts");
    no_errors(&errors);
    let samples: Vec<_> = all(&ui, WidgetKind::Label)
        .into_iter()
        .filter(|(_, w)| w.text.starts_with("Sphinx"))
        .map(|(_, w)| (w.font_family, w.frame.width))
        .collect();
    assert_eq!(samples.len(), 2, "{samples:?}");
    let typable = FontFamily::named(aluminium_core::fonts::fixture::FAMILY);
    assert_eq!(samples[0].0, FontFamily::System);
    assert_eq!(samples[1].0, typable);
    assert!(
        aluminium_core::fonts::is_registered(match typable {
            FontFamily::Named(id) => id,
            _ => unreachable!(),
        }),
        "the module's relative paths reached the files"
    );
    assert!(
        (samples[0].1 - samples[1].1).abs() > 2.0,
        "Typable and the system font measure alike: {samples:?}"
    );
    let count = all(&ui, WidgetKind::Label)
        .into_iter()
        .find(|(_, w)| w.text.ends_with("items"))
        .map(|(id, w)| (id, w.figures))
        .expect("the counter");
    assert_eq!(count.1, Figures::Tabular);
    let width = |ui: &ScriptUi| ui.widgets[&count.0].frame.width;
    let before = width(&ui);
    ui.click("+1111");
    assert!(ui.has_text("2345 items"), "{:?}", ui.texts());
    // Headless measures tabular figures in the Tnum face: every digit one
    // advance, so the label keeps its width.
    assert_eq!(width(&ui), before);
}
