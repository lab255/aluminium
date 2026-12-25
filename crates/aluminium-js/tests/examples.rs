//! The TypeScript examples in `examples/`, loaded as `alu run` loads
//! them and driven through the headless backend: each test plays a short
//! session and checks what the user would see. CI also starts each one
//! with `alu run --headless`; this goes past the first frame.

use aluminium_core::headless::FakeWidget;
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_js::{load_app, ErrorLog, ScriptApp, ScriptUi};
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
    let command = serde_json::json!({ "cmd": "click", "label": label });
    aluminium_capi::driver::command(ui.driver(), &command).expect("a button");
    ui.settle();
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
    let filter = input(&ui, "Surname prefix");
    ui.type_text(filter, "must");
    let rows: Vec<String> = all(&ui, WidgetKind::Button)
        .iter()
        .map(|(_, w)| w.text.clone())
        .filter(|t| t.contains(", "))
        .collect();
    assert_eq!(
        rows,
        ["   Mustermann, Max", "   Mustermann, Erika"],
        "{:?}",
        ui.texts()
    );
    ui.click("   Mustermann, Erika");
    assert!(ui.has_text("▸ Mustermann, Erika"), "{:?}", ui.texts());
    assert_eq!(ui.widget(input(&ui, "Name")).text, "Erika");
    // The layout switches at the compact breakpoint; the state survives.
    ui.resize(WindowId(1), 400.0, 500.0);
    assert!(ui.has_text("▸ Mustermann, Erika"), "{:?}", ui.texts());
    assert_eq!(ui.widget(input(&ui, "Name")).text, "Erika");
    ui.click("Delete");
    assert!(
        !ui.texts().iter().any(|t| t.contains("Erika")),
        "{:?}",
        ui.texts()
    );
    ui.type_text(filter, "zz");
    assert!(ui.has_text("No contacts match the filter."));
    no_errors(&errors);
}

#[test]
fn tictactoe() {
    let (mut ui, errors) = example("tictactoe.ts");
    assert!(ui.has_text("X to move"));
    let cells: Vec<WidgetId> = all(&ui, WidgetKind::Button)
        .iter()
        .filter(|(_, w)| w.text.is_empty())
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(cells.len(), 9);
    for i in [0, 3, 1, 4, 2] {
        ui.driver().click_id(cells[i]);
        ui.settle();
    }
    assert!(
        ui.texts().iter().any(|t| t.starts_with("X wins")),
        "{:?}",
        ui.texts()
    );
    assert!(ui.has_text("X 1 · O 0 · draws 0"));
    assert!(!ui.widget(cells[8]).enabled, "the round is over");
    ui.click("New round");
    assert!(ui.has_text("O to move"), "the loser opens the next round");
    assert!(ui.widget(cells[8]).enabled);
    no_errors(&errors);
}

#[test]
fn todo() {
    let (mut ui, errors) = example("todo.ts");
    let draft = input(&ui, "What needs doing?");
    for title in ["milk", "eggs", "bread"] {
        ui.type_text(draft, title);
        ui.submit(draft);
    }
    assert_eq!(ui.widget(draft).text, "", "the binding clears the draft");
    assert!(ui.has_text("3 left · 0 done"), "{:?}", ui.texts());
    let eggs = ui.find_by_text("eggs").expect("eggs");
    ui.toggle("eggs");
    assert!(ui.has_text("2 left · 1 done"));
    ui.click("Clear completed");
    assert!(ui.find_by_text("eggs").is_none());
    assert!(!ui.widgets.contains_key(&eggs), "its row was removed");
    let titles: Vec<String> = all(&ui, WidgetKind::Checkbox)
        .iter()
        .map(|(_, w)| w.text.clone())
        .collect();
    assert_eq!(titles, ["milk", "bread"]);
    assert!(ui.has_text("2 left · 0 done"));
    no_errors(&errors);
}

#[test]
fn gallery() {
    let (mut ui, errors) = example("gallery.ts");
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
        assert!(!all(&ui, kind).is_empty(), "the gallery shows a {kind:?}");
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
