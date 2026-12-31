//! The TypeScript examples written on `ui` build the same native tree as
//! their Rust twins: the same widgets, in the same places, with the same
//! text, state, looks and accessibility, the same menu bar, toolbar and
//! alerts, at every window size, and after the same clicks.

use aluminium::headless::{headless_capabilities, HeadlessUi};
use aluminium::{App, HeuristicMeasurer, Platform, UiCore, WidgetKind, WindowId};
use aluminium_capi::driver::{command, dump};
use serde_json::{json, Value};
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
#[path = "../../../examples/crud-rs/src/main.rs"]
mod crud;
#[allow(dead_code)]
#[path = "../../../examples/gallery-rs/src/main.rs"]
mod gallery;
#[allow(dead_code)]
#[path = "../../../examples/showcase-notes/src/main.rs"]
mod notes;
#[allow(dead_code)]
#[path = "../../../examples/temperature-rs/src/main.rs"]
mod temperature;
#[allow(dead_code)]
#[path = "../../../examples/tictactoe-rs/src/main.rs"]
mod tictactoe;
#[allow(dead_code)]
#[path = "../../../examples/todo-rs/src/main.rs"]
mod todo;

const WINDOW: WindowId = WindowId(1);

/// Everything the headless backend shows. Widgets are nested in what holds
/// them, siblings by place: their ids and the order they were made in say
/// which one was kept through a change, not what is shown.
fn shown(ui: &mut HeadlessUi) -> String {
    let mut dump = dump(ui);
    let mut out = String::new();
    for window in dump["windows"].as_array().expect("windows") {
        out.push_str(&format!("{window}\n"));
    }
    let mut held: BTreeMap<Option<u64>, Vec<(u64, Value)>> = BTreeMap::new();
    for w in dump["widgets"].as_array_mut().expect("widgets") {
        let id = w["id"].take().as_u64().expect("id");
        let mut holder = None;
        // A view in a cell: the ids say which row, the dump of the table and
        // the accessibility tree what is in it.
        if let Some(cell) = w["parent"].as_str().and_then(|p| p.split_once("WidgetId(")) {
            holder = cell.1.split(')').next().and_then(|id| id.parse().ok());
            w["parent"] = "a cell".into();
        }
        for kind in ["scroll", "surface", "split"] {
            if let Some(id) = w["parent"].get(kind).and_then(Value::as_u64) {
                w["parent"][kind] = Value::Null;
                holder = Some(id);
            }
        }
        held.entry(holder).or_default().push((id, w.take()));
    }
    nest(&held, None, 0, &mut out);
    out.push_str(&grids(ui));
    for part in ["menus", "toolbar", "alerts"] {
        let asked = json!({ "cmd": part, "window": WINDOW.0 });
        let mut answer = command(ui, &asked).unwrap_or_else(|e| panic!("{part}: {e}"));
        for item in answer.as_array_mut().into_iter().flatten() {
            // A search field that nobody typed in, or that was emptied.
            if part == "toolbar" && item["kind"] == "Search" && item["text"].is_null() {
                item["text"] = "".into();
            }
            let items = item.get_mut("items").map(Value::take);
            out.push_str(&format!("{part}: {}\n", item.take()));
            for item in items.iter().filter_map(Value::as_array).flatten() {
                out.push_str(&format!("  {part}: {item}\n"));
            }
        }
    }
    out + &ui.a11y_tree()
}

/// What the cell grids have painted: each row's text, and its runs of cells
/// that look alike with their look, colours included.
fn grids(ui: &HeadlessUi) -> String {
    let grids = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::CellGrid);
    let mut out = String::new();
    for (id, _) in grids {
        let cells = ui.grid(*id).snapshot();
        out.push_str(&format!(
            "grid: {:?} from {}, cursor {:?}\n",
            cells.size, cells.top_line, cells.cursor
        ));
        // The ids of the looks tell the order they were made in.
        let looks: BTreeMap<u32, String> = cells
            .paint_table
            .iter()
            .map(|(id, paint)| (*id, format!("{paint:?}")))
            .collect();
        for (text, paints) in cells.rows.iter().zip(&cells.paints) {
            out.push_str(&format!("  grid: {text:?}\n"));
            for run in paints.chunk_by(|a, b| a == b) {
                out.push_str(&format!("    grid: {} of {}\n", run.len(), looks[&run[0]]));
            }
        }
    }
    out
}

fn nest(
    held: &BTreeMap<Option<u64>, Vec<(u64, Value)>>,
    holder: Option<u64>,
    depth: usize,
    out: &mut String,
) {
    let mut children: Vec<String> = held
        .get(&holder)
        .into_iter()
        .flatten()
        // A form hides what its style has no use for, where it last was.
        .filter(|(_, w)| w["hidden"] != true)
        .map(|(id, w)| {
            let at = |i: usize| w["frame"][i].as_f64().unwrap_or(0.0);
            let mut one = format!("{:indent$}{w}\n", "", indent = 2 * depth);
            nest(held, Some(*id), depth + 1, &mut one);
            // By row, then by column: what the lines are sorted by.
            format!("{:012.2} {:012.2}|{one}", at(1), at(0))
        })
        .collect();
    children.sort();
    for child in children {
        out.push_str(child.split_once('|').expect("a place").1);
    }
}

/// The legend of the gallery's metrics overlay without the size of each
/// metric, which TypeScript cannot read (`docs/TYPESCRIPT.md`, "Gaps"), nor
/// the width that the longer text takes: all else of the overlay is compared.
fn legend_names(shown: &str) -> String {
    let mut out = String::new();
    for line in shown.split_inclusive('\n') {
        let mut line = line.to_string();
        for name in ["WindowMargin", "Control", "Group", "RowInsetHorizontal"] {
            let sized = format!("\"{name}: ");
            if let Some(at) = line.find(&sized) {
                let from = at + sized.len() - 2;
                let to = from + line[from..].find('"').expect("a closing quote");
                assert!(line[..to].ends_with(" pt"), "{line}");
                line.replace_range(from..to, "");
            }
            if line.contains("\"kind\":\"Label\"") && line.contains(&format!("\"text\":\"{name}\""))
            {
                let frame = line.find("\"frame\":[").expect("a frame");
                let commas: Vec<usize> = line[frame..]
                    .match_indices(',')
                    .map(|c| frame + c.0)
                    .collect();
                line.replace_range(commas[1] + 1..commas[2], "its own");
            }
        }
        out.push_str(&line);
    }
    out
}

fn assert_same(
    what: &str,
    rust: &mut HeadlessUi,
    ts: &mut HeadlessUi,
    differs: fn(String) -> String,
) {
    let (rust, ts) = (
        legend_names(&differs(shown(rust))),
        legend_names(&shown(ts)),
    );
    if rust == ts {
        return;
    }
    let (a, b): (Vec<_>, Vec<_>) = (rust.lines().collect(), ts.lines().collect());
    let differ: String = (0..a.len().max(b.len()))
        .filter(|&i| a.get(i) != b.get(i))
        .take(4)
        .map(|i| {
            let line = |of: &[&str]| of.get(i).copied().unwrap_or("nothing").to_string();
            format!("\nline {i}\n  Rust: {}\n  TS:   {}", line(&a), line(&b))
        })
        .collect();
    panic!(
        "{what}: the trees differ (Rust has {} lines, TypeScript {}):{differ}",
        a.len(),
        b.len()
    );
}

/// What a user does, by the text or the kind of the widget.
enum Step {
    Click(&'static str),
    /// The widget with this test id (a themed button is a surface).
    Press(&'static str),
    Type(usize, &'static str),
    Slide(usize, f64),
    Choose(usize, usize),
    /// Press and let go over what has this name, as on a row.
    Point(&'static str),
    /// Any other of the driver's commands, as its JSON.
    Do(&'static str),
    /// The same, compared only after the next step.
    First(&'static str),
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
        Step::Choose(n, index) => {
            let id = nth(ui, WidgetKind::Select, *n);
            ui.select(id, *index);
        }
        Step::Point(label) => {
            for phase in ["down", "up"] {
                let step =
                    json!({ "cmd": "pointer", "label": label, "phase": phase, "dx": 0, "dy": 0 });
                command(ui, &step).unwrap_or_else(|e| panic!("{step}: {e}"));
            }
        }
        Step::Do(step) | Step::First(step) => {
            let step = serde_json::from_str(step).unwrap_or_else(|e| panic!("{step}: {e}"));
            command(ui, &step).unwrap_or_else(|e| panic!("{step}: {e}"));
        }
    }
}

fn compare(name: &str, rust: App, steps: &[Step]) {
    compare_but(name, rust, steps, |rust| rust);
}

/// `app` on the headless backend with this host's keyboard, which the
/// script's side has: the reference backend's own is macOS' everywhere.
fn headless(app: App) -> HeadlessUi {
    let core = UiCore::new(app);
    core.set_measurer(HeuristicMeasurer);
    core.set_keyboard_platform(Platform::current());
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui
}

/// As [`compare`], with the listed difference made to what Rust shows.
fn compare_but(name: &str, rust: App, steps: &[Step], differs: fn(String) -> String) {
    let spec = &rust.windows[0];
    let sizes = [
        (spec.min_width, spec.min_height),
        (1280.0, 900.0),
        (spec.width, spec.height),
    ];
    let mut rust = headless(rust);
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    let script = aluminium_js::load_app(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
    let errors = script.errors.clone();
    let mut ts = script.app.headless();

    assert_same(
        &format!("{name}, first frame"),
        &mut rust,
        ts.driver(),
        differs,
    );
    for (w, h) in sizes {
        rust.resize(WINDOW, w, h);
        ts.resize(WINDOW, w, h);
        assert_same(
            &format!("{name} at {w}x{h}"),
            &mut rust,
            ts.driver(),
            differs,
        );
    }
    for (i, step) in steps.iter().enumerate() {
        play(&mut rust, step);
        play(ts.driver(), step);
        ts.settle();
        if matches!(step, Step::First(_)) {
            continue;
        }
        assert_same(
            &format!("{name} after step {i}"),
            &mut rust,
            ts.driver(),
            differs,
        );
    }
    assert!(errors.is_empty(), "{:?}", errors.messages());
}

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

#[test]
fn todo_is_its_twin() {
    use Step::{Click, Do};
    let add = |title: &'static str| {
        [
            Do(title),
            Do(r#"{"cmd":"submit","label":"What needs doing?"}"#),
        ]
    };
    let steps: Vec<Step> = [
        r#"{"cmd":"type","label":"What needs doing?","text":"milk"}"#,
        r#"{"cmd":"type","label":"What needs doing?","text":"eggs"}"#,
        r#"{"cmd":"type","label":"What needs doing?","text":"bread"}"#,
    ]
    .into_iter()
    .flat_map(add)
    .chain([
        Do(r#"{"cmd":"toggle","label":"eggs done"}"#),
        Do(r#"{"cmd":"pointer","label":"bread","phase":"down","dx":0,"dy":0}"#),
        Do(r#"{"cmd":"pointer","label":"bread","phase":"up","dx":0,"dy":0}"#),
        Click("Clear Completed"),
        Click("Undo"),
        Do(r#"{"cmd":"menu","path":["Edit","Delete Todo"]}"#),
        Do(r#"{"cmd":"menu","path":["Edit","Clear Completed"]}"#),
    ])
    .collect();
    compare("todo.ts", todo::app().0, &steps);
}

#[test]
fn crud_is_its_twin() {
    use Step::{Click, Do, Point};
    compare(
        "crud.ts",
        crud::app().0,
        &[
            Do(r#"{"cmd":"type","label":"Filter by surname","text":"must"}"#),
            Do(r#"{"cmd":"type","label":"Filter by surname","text":"zz"}"#),
            Do(r#"{"cmd":"type","label":"Filter by surname","text":""}"#),
            Click("New Contact"),
            Do(r#"{"cmd":"type","label":"Name","text":"Ada"}"#),
            Do(r#"{"cmd":"type","label":"Surname","text":"Lovelace"}"#),
            // Who creates it from a field goes on in that field.
            Do(r#"{"cmd":"focus","label":"Surname"}"#),
            Click("Create"),
            Do(r#"{"cmd":"type","label":"Surname","text":"Byron"}"#),
            Click("Save"),
            // From one contact to a new one, and back.
            Do(r#"{"cmd":"menu","path":["File","New Contact"]}"#),
            Do(r#"{"cmd":"type","label":"Name","text":"Zoe"}"#),
            Point("Ada Byron"),
            Do(r#"{"cmd":"menu","path":["Edit","Delete Contact…"]}"#),
            Do(r#"{"cmd":"alert","title":"Delete Ada Byron?","button":"Cancel"}"#),
            Click("Delete…"),
            Do(r#"{"cmd":"alert","title":"Delete Ada Byron?","button":"Delete"}"#),
            Do(r#"{"cmd":"menu","path":["File","New Contact"]}"#),
        ],
    );
}

/// One difference, in the listing alone: the Rust twin names the role of its
/// cells, and a surface with a named control's role is not listed as
/// `focusable`. Both take the focus: a round is played from the keyboard.
#[test]
fn tictactoe_is_its_twin() {
    use Step::{Click, Do, Press};
    compare_but(
        "tictactoe.ts",
        tictactoe::app().0,
        &[
            Press("cell-0"),
            Press("cell-3"),
            Press("cell-1"),
            Press("cell-4"),
            Press("cell-2"),
            Click("Play Again"),
            Press("cell-8"),
            Do(r#"{"cmd":"focus","label":"Row 2, column 2: empty"}"#),
            Do(r#"{"cmd":"key","window":1,"key":"Space","modifiers":0}"#),
            Do(r#"{"cmd":"focus","label":"Row 1, column 3: empty"}"#),
            Do(r#"{"cmd":"key","window":1,"key":"Space","modifiers":0}"#),
            Do(r#"{"cmd":"menu","path":["Game","New Round"]}"#),
        ],
        |rust| {
            let cell = |line: &str| line.trim_start().starts_with("button \"Row ");
            rust.split_inclusive('\n')
                .map(|line| match cell(line) {
                    true => match line.trim_end().strip_suffix(" focused") {
                        Some(line) => format!("{line} focusable focused\n"),
                        None => format!("{} focusable\n", line.trim_end()),
                    },
                    false => line.into(),
                })
                .collect()
        },
    );
}

/// The Rust app has two things that TypeScript has not (`docs/TYPESCRIPT.md`,
/// "Gaps"): a Settings window and the clipboard, which Share needs. Their
/// commands are left out of what Rust shows.
#[test]
fn notes_is_its_twin() {
    use Step::{Click, Do, First, Press};
    compare_but(
        "showcase-notes.ts",
        notes::app(),
        &[
            // Notes by their second line: a chosen one's title is in the editor too.
            Do(
                r#"{"cmd":"pointer","label":"26 Nov · Two design engineers, one Windows specialist.","phase":"down","dx":0,"dy":0}"#,
            ),
            Do(
                r#"{"cmd":"pointer","label":"26 Nov · Two design engineers, one Windows specialist.","phase":"up","dx":0,"dy":0}"#,
            ),
            Do(r#"{"cmd":"type","label":"Title","text":"Hiring"}"#),
            Do(r#"{"cmd":"menu","path":["Edit","Find"]}"#),
            Do(r#"{"cmd":"type","label":"Search","text":"dal"}"#),
            Do(r#"{"cmd":"type","label":"Search","text":"nothing like it"}"#),
            Click("Done"),
            // Delete asks; Cancel and "Don't ask again" are heard; Undo.
            Do(
                r#"{"cmd":"pointer","label":"Mon · Draft of the 0.4 notes: shell components, platform defaults, the gallery.","phase":"down","dx":0,"dy":0}"#,
            ),
            Do(
                r#"{"cmd":"pointer","label":"Mon · Draft of the 0.4 notes: shell components, platform defaults, the gallery.","phase":"up","dx":0,"dy":0}"#,
            ),
            Do(r#"{"cmd":"menu","path":["Note","Delete"]}"#),
            Do(r#"{"cmd":"alert","title":"Delete “Release notes”?","button":"Cancel"}"#),
            Do(r#"{"cmd":"toolbarClick","window":1,"title":"Delete"}"#),
            Do(r#"{"cmd":"alertSuppress","title":"Delete “Release notes”?"}"#),
            Do(r#"{"cmd":"alert","title":"Delete “Release notes”?","button":"Delete"}"#),
            Click("Undo"),
            Do(r#"{"cmd":"menu","path":["Note","Delete"]}"#),
            // The dialogs.
            Do(r#"{"cmd":"menu","path":["Note","Move to Folder…"]}"#),
            Click("Move"),
            // A Rust `Dialog` takes the focus from its field's `.autofocus()`.
            First(r#"{"cmd":"menu","path":["File","New Folder"]}"#),
            Do(r#"{"cmd":"focus","label":"Folder name"}"#),
            Do(r#"{"cmd":"type","label":"Folder name","text":"Ideas"}"#),
            Click("Create"),
            Click("New Note"),
            Do(r#"{"cmd":"type","label":"Title","text":"First"}"#),
            // The sidebar, away and back.
            Do(r#"{"cmd":"menu","path":["View","Toggle Sidebar"]}"#),
            Do(r#"{"cmd":"menu","path":["View","Toggle Sidebar"]}"#),
            // The compact stack.
            Do(r#"{"cmd":"resize","window":1,"width":420,"height":600}"#),
            Press("nav.back"),
            Do(r#"{"cmd":"pointer","label":"First","phase":"down","dx":0,"dy":0}"#),
            Do(r#"{"cmd":"pointer","label":"First","phase":"up","dx":0,"dy":0}"#),
            Do(r#"{"cmd":"resize","window":1,"width":1000,"height":640}"#),
        ],
        |rust| {
            let ours = |line: &&str| {
                !line.contains("\"title\":\"Settings…\"") && !line.contains("\"title\":\"Share\"")
            };
            let mut rust: String = rust.split_inclusive('\n').filter(ours).collect();
            // `Alert` puts its buttons in the platform's order, `showAlert`
            // hands them over as the app gave them.
            rust = rust.replace(r#"["Cancel","Delete"]"#, r#"["Delete","Cancel"]"#);
            // A destination without a test id gets one from its key here.
            for (title, key) in [
                ("All Notes", "all"),
                ("Work", "folder.1"),
                ("Personal", "folder.2"),
                ("Recipes", "folder.3"),
                ("Trash", "folder.0"),
                ("Ideas", "folder.4"),
            ] {
                let item = format!("list-item \"{title}\"");
                rust = rust.replace(&item, &format!("{item} id=\"nav.{key}\""));
            }
            rust
        },
    );
}

/// The gallery, page by page.
#[test]
fn gallery_is_its_twin() {
    use Step::{Choose, Click, Do, Point, Press};
    fn differs(rust: String) -> String {
        // The app is named after its first window.
        let mut rust = rust.replace("Aluminium Gallery", "Controls");
        for (title, id) in [
            ("Controls", "controls"),
            ("Text", "text"),
            ("Forms", "forms"),
            ("Lists", "lists"),
            ("Dialogs", "dialogs"),
            ("Navigation", "navigation"),
            ("Feedback", "feedback"),
            ("Layout", "layout"),
            ("Design kit", "kit"),
        ] {
            let item = format!("list-item \"{title}\"");
            rust = rust.replace(&item, &format!("{item} id=\"sidebar.{id}\""));
        }
        // `showAlert` hands the buttons over as the app gave them.
        for (platform, given) in [
            (r#"["Cancel","Save"]"#, r#"["Save","Cancel"]"#),
            (
                r#"["Delete","Cancel","Archive"]"#,
                r#"["Archive","Delete","Cancel"]"#,
            ),
            (r#"["Cancel","Empty Trash"]"#, r#"["Empty Trash","Cancel"]"#),
        ] {
            rust = rust.replace(platform, given);
        }
        // Pickers and the cell grid take no test id.
        for of in [
            "pickers.date",
            "pickers.delivery",
            "pickers.time",
            "pickers.starts",
            "pickers.reminder",
            "pickers.month",
            "colors.",
            "terminal.grid",
        ] {
            let start = format!(" id=\"{of}");
            while let Some(at) = rust.find(&start) {
                let end = at + 5 + rust[at + 5..].find('"').expect("a closing quote");
                rust.replace_range(at..=end, "");
            }
        }
        rust
    }
    compare_but(
        "gallery.ts",
        gallery::app(),
        &[
            Do(r#"{"cmd":"menu","path":["View","Show Pickers"]}"#),
            Choose(0, 2),
            Choose(0, 0),
            Press("pickers.enabled"),
            Press("pickers.enabled"),
            Do(r#"{"cmd":"menu","path":["View","Show Color Pickers"]}"#),
            Do(r#"{"cmd":"menu","path":["View","Show Color Pickers"]}"#),
            Do(r#"{"cmd":"resize","window":1,"width":480,"height":4000}"#),
            Do(r#"{"cmd":"resize","window":1,"width":700,"height":4000}"#),
            Do(r#"{"cmd":"resize","window":1,"width":960,"height":4000}"#),
            Point("Text"),
            Do(r#"{"cmd":"menu","path":["View","Show Terminal"]}"#),
            Point("Forms"),
            Do(r#"{"cmd":"menu","path":["View","Show Form Rows"]}"#),
            Point("Lists"),
            Do(r#"{"cmd":"menu","path":["View","Build Only Visible Rows"]}"#),
            Click("Add Item"),
            Do(r#"{"cmd":"menu","path":["View","Show Tables"]}"#),
            Click("Go to Row 5,000"),
            Choose(0, 3),
            Point("Dialogs"),
            Click("Show Alert"),
            Do(r#"{"cmd":"alert","title":"Save changes to “Report”?","button":"Cancel"}"#),
            Click("Show Destructive Alert"),
            Do(r#"{"cmd":"alert","title":"Delete “Report”?","button":"Delete"}"#),
            Click("Show Alert with Suppression"),
            Do(r#"{"cmd":"alertSuppress","title":"Empty the Trash?"}"#),
            Do(r#"{"cmd":"alert","title":"Empty the Trash?","button":"Empty Trash"}"#),
            Click("Show Alert with Suppression"),
            Click("Show Dialog"),
            Click("Create"),
            Point("Navigation"),
            Point("Shared"),
            Point("Advanced"),
            Click("Duplicate"),
            Do(r#"{"cmd":"resize","window":1,"width":1100,"height":2000}"#),
            Point("Feedback"),
            Click("Show Undo Toast"),
            Click("Undo"),
            Point("Layout"),
            Do(r#"{"cmd":"menu","path":["View","Show Metrics Overlay"]}"#),
            Do(r#"{"cmd":"menu","path":["View","Show Metrics Overlay"]}"#),
            Point("Design kit"),
            Do(r#"{"cmd":"toolbarSearch","window":1,"prompt":"Search","text":"la"}"#),
            Do(r#"{"cmd":"toolbarSearch","window":1,"prompt":"Search","text":"nothing"}"#),
            Do(r#"{"cmd":"toolbarSearch","window":1,"prompt":"Search","text":""}"#),
            Do(r#"{"cmd":"menu","path":["View","Dark"]}"#),
        ],
        differs,
    );
}
