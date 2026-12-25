//! The TypeScript examples written on `ui` build the same native tree as
//! their Rust twins: the same widgets, in the same places, with the same
//! text, state, looks and accessibility, at every window size, and after
//! the same clicks.

use aluminium::headless::HeadlessUi;
use aluminium::{App, WidgetKind, WindowId};
use aluminium_capi::driver::dump;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

#[allow(dead_code)]
#[path = "../../../examples/calc-rs/src/main.rs"]
mod calc;
#[allow(dead_code)]
#[path = "../../../examples/colors-rs/src/main.rs"]
mod colors;
#[allow(dead_code)]
#[path = "../../../examples/counter-rs/src/main.rs"]
mod counter;
#[allow(dead_code)]
#[path = "../../../examples/temperature-rs/src/main.rs"]
mod temperature;

const WINDOW: WindowId = WindowId(1);

/// Everything the headless backend shows, with widgets numbered in
/// creation order (their ids are each core's own).
fn shown(ui: &HeadlessUi) -> String {
    let mut dump = dump(ui);
    let widgets = dump["widgets"].as_array().expect("widgets");
    let number: BTreeMap<u64, usize> = widgets
        .iter()
        .enumerate()
        .map(|(i, w)| (w["id"].as_u64().expect("id"), i))
        .collect();
    for w in dump["widgets"].as_array_mut().expect("widgets") {
        w["id"] = number[&w["id"].as_u64().expect("id")].into();
        for holder in ["scroll", "surface", "split"] {
            if let Some(id) = w["parent"].get(holder).and_then(Value::as_u64) {
                w["parent"][holder] = number[&id].into();
            }
        }
    }
    let mut out = String::new();
    for part in ["windows", "widgets"] {
        for one in dump[part].as_array().expect("a list") {
            out.push_str(&one.to_string());
            out.push('\n');
        }
    }
    out + &ui.a11y_tree()
}

fn assert_same(what: &str, rust: &HeadlessUi, ts: &HeadlessUi) {
    let (rust, ts) = (shown(rust), shown(ts));
    if rust == ts {
        return;
    }
    let (a, b): (Vec<_>, Vec<_>) = (rust.lines().collect(), ts.lines().collect());
    let at = (0..a.len().max(b.len()))
        .find(|&i| a.get(i) != b.get(i))
        .expect("a difference");
    panic!(
        "{what}: the trees differ at line {at} (Rust has {}, TypeScript {}):\n  Rust: {:?}\n  TS:   {:?}",
        a.len(),
        b.len(),
        a.get(at),
        b.get(at)
    );
}

/// What a user does, by the text or the kind of the widget.
enum Step {
    Click(&'static str),
    /// The widget with this test id (a themed button is a surface).
    Press(&'static str),
    Type(usize, &'static str),
    Slide(usize, f64),
}

fn play(ui: &mut HeadlessUi, step: &Step) {
    let nth = |ui: &HeadlessUi, kind: WidgetKind, n: usize| {
        let mut all: Vec<_> = ui.widgets.iter().filter(|(_, w)| w.kind == kind).collect();
        all.sort_by_key(|(_, w)| w.order);
        *all[n].0
    };
    match step {
        Step::Click(label) => ui.click(label),
        Step::Press(test_id) => {
            let hit = |w: &&aluminium::headless::FakeWidget| {
                w.a11y_identifier.as_deref() == Some(*test_id)
            };
            let id = ui.widgets.iter().find(|(_, w)| hit(w));
            let id = *id.unwrap_or_else(|| panic!("no {test_id}")).0;
            ui.click_id(id);
        }
        Step::Type(n, text) => {
            let id = nth(ui, WidgetKind::TextInput, *n);
            ui.type_text(id, text);
        }
        Step::Slide(n, value) => {
            let id = nth(ui, WidgetKind::Slider, *n);
            ui.set_slider(id, *value);
        }
    }
}

fn compare(name: &str, rust: App, steps: &[Step]) {
    let spec = &rust.windows[0];
    let sizes = [
        (spec.min_width, spec.min_height),
        (1280.0, 900.0),
        (spec.width, spec.height),
    ];
    let mut rust = HeadlessUi::new(rust);
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    let script = aluminium_js::load_app(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
    let errors = script.errors.clone();
    let mut ts = script.app.headless();

    assert_same(&format!("{name}, first frame"), &rust, &ts);
    for (w, h) in sizes {
        rust.resize(WINDOW, w, h);
        ts.resize(WINDOW, w, h);
        assert_same(&format!("{name} at {w}x{h}"), &rust, &ts);
    }
    for (i, step) in steps.iter().enumerate() {
        play(&mut rust, step);
        play(ts.driver(), step);
        ts.settle();
        assert_same(&format!("{name} after step {i}"), &rust, &ts);
    }
    assert!(errors.is_empty(), "{:?}", errors.messages());
}

/// The Rust twin's `Commands` (its "Count" menu) are not in this tree;
/// TypeScript gets commands in W6-L2.
#[test]
fn counter_is_its_twin() {
    use Step::Click;
    compare(
        "counter.ts",
        counter::app().0,
        &[Click("+1"), Click("+1"), Click("−1"), Click("Reset")],
    );
}

#[test]
fn temperature_is_its_twin() {
    use Step::{Click, Type};
    compare(
        "temperature.ts",
        temperature::app(),
        &[
            Type(0, "100"),
            Type(1, "abc"),
            Type(1, ""),
            Click("−40°"),
            Click("98.6 °F"),
        ],
    );
}

#[test]
fn colors_is_its_twin() {
    use Step::Slide;
    compare(
        "colors.ts",
        colors::app(),
        &[Slide(0, 10.4), Slide(1, 200.0), Slide(2, 0.0)],
    );
}

#[test]
fn calc_is_its_twin() {
    let keys = [
        "key-7", "key-×", "key-6", "key-=", "key-=", "key-C", "key-1", "key-÷", "key-0", "key-=",
        "key-8", "key-.", "key-5", "key-%", "key-±", "key-⌫",
    ];
    compare("calc.ts", calc::app(), &keys.map(Step::Press));
}
