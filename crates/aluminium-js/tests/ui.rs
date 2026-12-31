//! The components (`ui`): that every composite kind of the core, with each
//! of its props, slots, events and widget props, has one that sends it;
//! that every op, app event and option has its JavaScript; and how the
//! components behave in a running app: two-way binding, handles, keyed
//! slots, what is released, and changing the theme.

use aluminium_capi::ui::ADAPTERS;
use aluminium_core::tree::{wire, EventMask, Op};
use aluminium_core::{FontFamily, Key, Modifiers, PointerButton, WidgetId, WidgetKind, WindowId};
use aluminium_js::{load_app, ErrorLog, ScriptApp, ScriptRuntime, ScriptUi};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The scratch directories of the test that this thread runs, which go when
/// the thread ends: after what the test loaded from them, and also when the
/// test fails.
struct Scratches(std::cell::RefCell<Vec<PathBuf>>);

impl Drop for Scratches {
    fn drop(&mut self) {
        for dir in self.0.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

thread_local! {
    static SCRATCHES: Scratches = const { Scratches(std::cell::RefCell::new(Vec::new())) };
}

/// Write `source` to a directory of this call's own.
fn script(source: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let call = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("aluminium-js-ui-{}-{call}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    SCRATCHES.with(|s| s.0.borrow_mut().push(dir.clone()));
    let path = dir.join("app.ts");
    std::fs::write(&path, source).expect("write app.ts");
    path
}

/// Run `body` as an app module, with everything imported.
fn start(body: &str) -> (ScriptUi, ErrorLog, ScriptRuntime) {
    let source = format!(
        "import * as alu from 'aluminium';\n\
         import * as shell from 'aluminium/shell.js';\n\
         import {{ ui, run, signal, computed, designKit, createHandle, useWindow, ThemeScope }} from 'aluminium';\n\
         {body}\n"
    );
    let app = load_app(&script(&source)).unwrap_or_else(|e| panic!("{e}\n{source}"));
    let ScriptApp {
        app,
        errors,
        runtime,
        ..
    } = app;
    (app.headless(), errors, runtime)
}

fn no_errors(errors: &ErrorLog) {
    assert!(errors.is_empty(), "{:?}", errors.messages());
}

/// Evaluate `body` (an expression) in the runtime and return its JSON.
fn eval(expression: &str) -> Value {
    let (ui, errors, _) = start(&format!(
        "const report = JSON.stringify({expression});\n\
         run({{ title: 'report' }}, () => alu.Text(report));"
    ));
    no_errors(&errors);
    let text = ui.texts().into_iter().next().expect("the report");
    serde_json::from_str(&text).expect("report JSON")
}

fn package_file(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/aluminium-ts")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn name(v: &Value) -> &str {
    v["name"].as_str().expect("a name")
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).expect("a list")
}

/// The generated declarations of a component's props, and for one written
/// by hand ([`ADAPTERS`]) those of its module as well.
fn declared_props(component: &str) -> String {
    let dts = package_file("ui.d.ts");
    let adapter = ADAPTERS.iter().find(|a| a.name == component);
    let interface = match adapter {
        Some(_) => format!("export interface {component}BaseProps "),
        None => format!("export interface {component}Props "),
    };
    let from = dts.find(&interface).unwrap_or_else(|| {
        panic!("ui.d.ts does not declare `{interface}`");
    });
    let members = &dts[from..from + dts[from..].find("\n}").expect("an end")];
    match adapter {
        Some(a) => members.to_string() + &package_file(&format!("{}.d.ts", a.module)),
        None => members.to_string(),
    }
}

fn camel(name: &str) -> String {
    name[..1].to_lowercase() + &name[1..]
}

/// A value for a prop or field that is not its default, as JS takes it.
fn sample(p: &Value) -> Value {
    if name(p) == "icon" {
        return json!("star");
    }
    match p["type"].as_str().expect("a type") {
        "Bool" => json!(p["default"]["Bool"] != true),
        "Int" => json!(7),
        "Number" => json!(0.5),
        "Text" | "OptText" => json!("sample"),
        "Enum" => {
            let other = list(&p["names"])
                .iter()
                .find(|n| p["default"]["Text"] != **n)
                .expect("a second name");
            json!(camel(other.as_str().expect("a name")))
        }
        "Color" => json!("accent"),
        "Length" => json!(["group", 2]),
        "Insets" => json!({ "top": 4, "left": "control" }),
        "TextList" => json!(["a", "b"]),
        "IntList" => json!([1, 2]),
        "Record" => record(p),
        "Records" => json!([record(p)]),
        other => panic!("no sample for a {other} prop; add one"),
    }
}

fn record(p: &Value) -> Value {
    list(&p["fields"])
        .iter()
        .map(|f| (name(f).to_string(), sample(f)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

#[test]
fn every_composite_kind_has_a_component() {
    let schema = aluminium_capi::schema::schema();
    let exported = eval("Object.keys(ui)");
    let components: BTreeSet<&str> = list(&exported)
        .iter()
        .filter_map(Value::as_str)
        .filter(|n| *n != "ThemeScope")
        .collect();
    let wanted: BTreeSet<&str> = list(&schema["composites"]).iter().map(name).collect();
    assert_eq!(components, wanted);
    let dts = package_file("ui.d.ts");
    for kind in wanted {
        declared_props(kind);
        let (dts, module) = match ADAPTERS.iter().find(|a| a.name == kind) {
            Some(a) => (package_file(&format!("{}.d.ts", a.module)), a.module),
            None => (dts.clone(), "ui"),
        };
        assert!(
            dts.contains(&format!("export function {kind}("))
                || dts.contains(&format!("export function {kind}<")),
            "{module}.d.ts does not declare {kind}"
        );
        assert!(
            dts.contains(&format!("export interface {kind}Props"))
                || dts.contains(&format!("export type {kind}Props")),
            "{module}.d.ts does not declare {kind}Props"
        );
    }
}

/// Each prop, slot, event and widget prop of each kind, given to its
/// component one at a time: what the package sends is that one, the core
/// decodes it, and a window shows it without refusing the batch.
#[test]
fn every_component_sends_each_of_its_props_slots_and_events() {
    let schema = aluminium_capi::schema::schema();
    let dts = package_file("ui.d.ts");
    let mut cases = Vec::new();
    for kind in list(&schema["composites"]) {
        let component = name(kind);
        let members = declared_props(component);
        // What a component written by hand takes in its own way is tried in
        // `components_written_by_hand_send_the_props_they_adapt`.
        let own = ADAPTERS
            .iter()
            .find(|a| a.name == component)
            .map_or(&[][..], |a| a.own);
        let member = |prop: &str| {
            let named = |line: &str| {
                let rest = line.trim_start().strip_prefix(prop);
                rest.is_some_and(|rest| rest.starts_with(": ") || rest.starts_with("?: "))
            };
            assert!(
                members.lines().any(named),
                "ui.d.ts: {component}Props has no {prop}"
            );
        };
        let required: serde_json::Map<String, Value> = list(&kind["props"])
            .iter()
            .filter(|p| p["required"] == true && !own.contains(&name(p)))
            .map(|p| (name(p).to_string(), sample(p)))
            .collect();
        let mut case = |what: &str, with: &str, value: Value, sends: Value| {
            cases.push(json!({
                "component": component, "required": required, "what": what,
                "with": with, "value": value, "sends": sends,
            }));
        };
        for p in list(&kind["props"]) {
            if own.contains(&name(p)) {
                continue;
            }
            // Of a date's text, one that is a date.
            let sample = |p: &Value| match (component, name(p)) {
                ("DatePicker" | "DateTimePicker", "value" | "min" | "max") => json!("2026-03-04"),
                ("TimePicker", "value" | "min" | "max") => json!("09:30"),
                (_, "disabledDates") => json!(["2026-03-04"]),
                (_, "shortcut") => json!("primary+s"),
                _ => sample(p),
            };
            if p["stream"] == true {
                let handle = format!("export interface {component}Handle ");
                let at = dts.find(&handle).expect("a handle");
                assert!(dts[at..].contains(&format!("\n  {}(", name(p))));
                let sample = if p["type"] == "Bool" {
                    json!(true)
                } else {
                    sample(p)
                };
                case("stream", name(p), sample, json!({ "prop": name(p) }));
            } else {
                member(name(p));
                case("prop", name(p), sample(p), json!({ "prop": name(p) }));
            }
        }
        for slot in list(&kind["slots"]) {
            if own.contains(&name(slot)) {
                continue;
            }
            if list(&kind["slots"]).len() > 1 || slot["aside"] == true {
                member(name(slot));
            }
            case(
                "slot",
                name(slot),
                Value::Null,
                json!({ "slot": name(slot) }),
            );
        }
        for event in list(&kind["events"]) {
            let event = event.as_str().expect("an event");
            let handler = &schema["handlers"][event];
            let mask = &schema["eventMask"][handler["mask"].as_str().expect("a mask")];
            // An empty text is a date the user cleared: a change like others.
            let handler = match (component, event) {
                ("DatePicker", "TextChanged") => "onChange",
                _ => handler["handler"].as_str().expect("a handler"),
            };
            member(handler);
            case("event", handler, Value::Null, json!({ "mask": mask }));
        }
        for wire in list(&kind["clientProps"]) {
            let wire = wire.as_str().expect("a prop");
            let api = schema["clientProps"][wire].as_str().expect("a name");
            // A kind's own prop of the name says the same.
            if list(&kind["props"]).iter().any(|p| name(p) == api) {
                continue;
            }
            member(api);
            let value = match wire {
                "Tooltip"
                | "AccessibilityLabel"
                | "AccessibilityHelp"
                | "AccessibilityIdentifier" => {
                    json!("sample")
                }
                _ => json!(true),
            };
            case("client", api, value, json!({ "client": wire }));
        }
    }
    assert!(cases.len() > 350, "only {} cases", cases.len());

    let body = format!(
        r#"
const cases: any[] = {cases};
const coverage = (alu as any).__coverage;
const all: any = ui;
{ROWS}
const build = (c: any) => {{
  const props = {{ ...ROWS[c.component], ...c.required }};
  const make = all[c.component];
  const main = coverage.mainSlotOf(c.component);
  if (c.what === 'stream') {{
    props.handle = make.handle();
    props.handle[c.with](c.value);
  }} else if (c.what === 'event') props[c.with] = () => {{}};
  else if (c.what !== 'slot') props[c.with] = c.value;
  else if (c.with !== main) props[c.with] = 'child';
  else return make(props, 'child');
  return make(props);
}};
const report = cases.map((c) => {{
  try {{ return {{ ops: coverage.render(build(c)) }}; }}
  catch (e: any) {{ return {{ error: String(e.message) }}; }}
}});
run({{ title: 'report' }}, () => alu.Text(JSON.stringify(report)));
run({{ title: 'mounted' }}, () => ui.Page({{}}, ...cases.map(build)));
"#,
        ROWS = ROWS,
        cases = Value::from(cases.clone())
    );
    let (ui, errors, _) = start(&body);
    // What the core refuses arrives as a Rejected event, which is reported.
    no_errors(&errors);
    let text = ui
        .texts()
        .into_iter()
        .find(|t| t.starts_with("[{"))
        .expect("the report");
    let report: Value = serde_json::from_str(&text).expect("report JSON");
    let mut failures = Vec::new();
    for (case, result) in cases.iter().zip(list(&report)) {
        let what = format!("{} {}", case["component"], case["with"]);
        if let Some(error) = result["error"].as_str() {
            failures.push(format!("{what}: {error}"));
            continue;
        }
        let ops = list(&result["ops"]);
        let json = result["ops"].to_string();
        if let Err(e) = aluminium_capi::decode_ops(aluminium_capi::ALU_FORMAT_JSON, json.as_bytes())
        {
            failures.push(format!("{what}: the core cannot decode its ops: {e}"));
        }
        let sends = &case["sends"];
        let root = &ops[0]["CreateNode"]["id"];
        let sent = ops.iter().any(|op| {
            if let Some(prop) = sends.get("prop") {
                let set = &op["SetCompositeProp"];
                return set["id"] == *root && set["name"] == *prop && set["value"] != "Null";
            }
            if let Some(slot) = sends.get("slot") {
                let insert = &op["InsertSlotChild"];
                return insert["parent"] == *root && insert["slot"] == *slot;
            }
            if let Some(mask) = sends.get("mask") {
                let bits = op["Listen"]["events"].as_u64().unwrap_or(0);
                return bits & mask.as_u64().expect("bits") != 0;
            }
            let wire = sends["client"].as_str().expect("a widget prop");
            let set = &op["SetProp"];
            set["id"] == *root && set["prop"].get(wire).is_some()
        });
        if !sent {
            failures.push(format!("{what}: not sent"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// What `ui.List` and `ui.Table` must be given.
const ROWS: &str = "const key = (row: any) => row;
const ROWS: Record<string, any> = {
  List: { items: ['a', 'b'], key, row: key },
  Table: { items: ['a', 'b'], key, columns: [{ id: 'name', title: 'Name', cell: key }] },
};";

/// The props of the core that a component written by hand has another way
/// to: the JavaScript that gives it, and a part of what it must send. An
/// adapter's own prop without a case here fails.
const OWN_PROPS: [(&str, &str, &str, &str); 17] = [
    ("List", "items", "ui.List(ROWS.List)", r#""name":"items","value":{"List":[{"Record":[["key",{"Text":"a"}]"#),
    ("List", "rows", "", "an edit once shown: test/sessions/rows.json"),
    ("List", "selection", "ui.List({ ...ROWS.List, selectionMode: 'multiple' })", r#""name":"selection","value":{"Text":"Multiple"}"#),
    ("List", "selected", "ui.List({ ...ROWS.List, selection: signal('b') })", r#""name":"selected","value":{"List":[{"Text":"b"}]}"#),
    ("List", "accessoryKeys", "", "a row's `accessory`, by its callback"),
    ("List", "accessory", "", "a row's `accessory`: test/sessions/rows.json"),
    ("List", "scrollTo", "(() => { const handle = ui.List.handle(); handle.scrollTo('b', 'center'); return ui.List({ ...ROWS.List, handle }); })()", r#""name":"scrollTo","value":{"Record":[["key",{"Text":"b"}],["align",{"Text":"Center"}]]}"#),
    ("Table", "columns", "ui.Table({ ...ROWS.Table, columns: [{ id: 'n', title: 'N', cell: key, width: 'fit', align: 'end', sortable: true, resizable: false }] })", r#"["key",{"Text":"n"}]"#),
    ("Table", "items", "ui.Table(ROWS.Table)", r#"["cells",{"List":[{"Text":"a"}]}]"#),
    ("Table", "rows", "", "an edit once shown: test/sessions/rows.json"),
    ("Table", "selection", "ui.Table({ ...ROWS.Table, multiSelection: signal([]) })", r#""name":"selection","value":{"Text":"Multiple"}"#),
    ("Table", "selected", "ui.Table({ ...ROWS.Table, multiSelection: signal(['a']) })", r#""name":"selected","value":{"List":[{"Text":"a"}]}"#),
    ("Table", "sortMode", "ui.Table(ROWS.Table)", r#""name":"sortMode","value":{"Text":"App"}"#),
    ("Table", "sort", "ui.Table({ ...ROWS.Table, sort: signal({ column: 'name', direction: 'descending' }) })", r#""name":"sort","value":{"Record":[["column",{"Text":"name"}],["direction",{"Text":"Descending"}]]}"#),
    ("Table", "layout", "ui.Table({ ...ROWS.Table, layout: signal([{ id: 'name', width: 80 }]) })", r#""name":"layout","value":{"List":[{"Record":[["key",{"Text":"name"}],["width",{"Number":80}]]}]}"#),
    ("Table", "scrollTo", "(() => { const handle = ui.Table.handle(); handle.scrollTo('b'); return ui.Table({ ...ROWS.Table, handle }); })()", r#""name":"scrollTo""#),
    ("CellGrid", "contextMenu", "ui.CellGrid({ contextMenu: [{ title: 'Reset', onInvoke: () => {} }] })", r#""SetContextMenu":{"#),
];

#[test]
fn components_written_by_hand_send_the_props_they_adapt() {
    for adapter in ADAPTERS {
        for own in adapter.own {
            let cases = OWN_PROPS
                .iter()
                .filter(|(kind, prop, ..)| *kind == adapter.name && prop == own);
            assert_eq!(cases.count(), 1, "ui.{} {own}", adapter.name);
        }
    }
    let mut failures = Vec::new();
    for (kind, prop, code, sends) in OWN_PROPS {
        let adapter = ADAPTERS
            .iter()
            .find(|a| a.name == kind)
            .expect("an adapter");
        assert!(adapter.own.contains(&prop), "{kind} {prop} is generated");
        if code.is_empty() {
            continue;
        }
        let ops = eval(&format!(
            "(() => {{ {ROWS} return (alu as any).__coverage.render({code}); }})()"
        ));
        // Numbers of any spelling, and the fields of an op in any order.
        let ops = ops.to_string().replace("80.0", "80");
        if !ops.contains(sends) {
            failures.push(format!("{kind} {prop}: no {sends} in {ops}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Window events an app has no use for: the core draws at every scale.
const UNUSED_WINDOW_EVENTS: [&str; 1] = ["ScaleChanged"];

fn variants(schema: &Value, container: &str) -> Vec<String> {
    schema["registry"][container]["ENUM"]
        .as_object()
        .unwrap_or_else(|| panic!("{container} is not an enum"))
        .values()
        .map(|v| v.as_object().and_then(|v| v.keys().next()).expect("a name"))
        .cloned()
        .collect()
}

#[test]
fn every_op_and_event_is_the_runtimes() {
    let schema = aluminium_capi::schema::schema();
    let modules = ["index.js", "reactive.js", "shell.js", "rows.js", "cells.js"];
    let source: String = modules.into_iter().map(package_file).collect();
    let source = source + include_str!("../src/prelude.js");
    let mut wrong = Vec::new();
    let mut check = |what: &str, all: Vec<String>, unused: &[&str], used: &dyn Fn(&str) -> bool| {
        for name in &all {
            let unused = unused.contains(&name.as_str());
            if used(name) == unused {
                wrong.push(match unused {
                    true => format!("{what} {name} is used: drop it from the list"),
                    false => format!("{what} {name}: the package has nothing for it"),
                });
            }
        }
        for name in unused {
            assert!(all.iter().any(|n| n == name), "stale {what} {name}");
        }
    };
    // `Unreadable` stands for an op that the host could not read.
    check("op", variants(&schema, "Op"), &["Unreadable"], &|op| {
        // The timers are the host's ops on QuickJS.
        source.contains(&format!("{{ {op}: "))
            || source.contains(&format!("{{\"{op}\":"))
            || include_str!("../src/engine.rs").contains(&format!("Op::{op} "))
            || include_str!("../../../packages/aluminium-ts/host/worker.js").contains(op)
    });
    check("app event", variants(&schema, "AppEvent"), &[], &|event| {
        source.contains(&format!("event.{event}"))
    });
    check(
        "window event",
        variants(&schema, "WindowEventKind"),
        &UNUSED_WINDOW_EVENTS,
        &|event| source.contains(&format!("'{event}'")),
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Every option of a window, an alert and a design kit can be set: with
/// each given a value of its own, no field has its default.
#[test]
fn every_window_alert_and_kit_option_can_be_set() {
    let report = eval(
        r##"(() => {
  const c = (alu as any).__coverage;
  return {
    window: c.windowOptions({
      title: 't', width: 1, height: 2, minWidth: 3, minHeight: 4, titlebarTransparent: true,
      background: 'glass', movableByBackground: true, appearance: 'dark', style: 'unified',
      subtitle: 's', autosave: 'a', activation: 'never', controls: { zoomable: false },
      placement: { x: 1, y: 2 },
    }),
    alert: c.alertOptions({
      style: 'critical', title: 't', message: 'm', buttons: [{ title: 'b', role: 'cancel' }],
      behavior: 'blockApp', presentation: 'native', suppression: { title: 's', checked: true },
    }),
    kit: c.wireTheme(designKit({
      name: 'n', accent: '#336699', neutral: { hue: 20, chroma: 0.01, contrast: 1.1 },
      status: { danger: '#aa0000', warning: '#aa5500', success: '#00aa00', info: '#0000aa' },
      radius: { base: 3, style: 'pill' }, density: { factor: 1.2 },
      typeScale: { family: 'mono', base: 15, ratio: 1.3, regular: 450, emphasis: 650, relativeToPlatformBody: true },
      controlHeight: 40, fitHitTarget: true, elevation: 'flat', stroke: { width: 2, contrast: 0.3 },
      motion: { speed: 2, easing: { cubicBezier: [0.1, 0.2, 0.3, 0.4] } },
      focusRing: { width: 4, offset: 3, color: '#ff00ff', style: 'twoTone' }, contrast: 'high',
    })).Kit,
  };
})()"##,
    );
    let schema = aluminium_capi::schema::schema();
    for (what, defaults) in [
        ("window", "windowOptions"),
        ("alert", "alertOptions"),
        ("kit", "designKit"),
    ] {
        let defaults = schema["defaults"][defaults].as_object().expect("defaults");
        for (field, default) in defaults {
            // The kit's nested options one by one.
            match default.as_object().filter(|_| what == "kit") {
                Some(inner) => {
                    for (name, default) in inner {
                        let set = &report[what][field][name];
                        assert!(
                            !set.is_null() && set != default,
                            "{what} {field}.{name}: {set}"
                        );
                    }
                }
                None => {
                    let set = &report[what][field];
                    assert!(!set.is_null() && set != default, "{what} {field}: {set}");
                }
            }
        }
    }
    // And the core takes the kit as it is.
    let kit = serde_json::from_value::<aluminium_core::theme::DesignKit>(report["kit"].clone());
    assert_eq!(kit.expect("a kit").name, "n");
}

// ---------------------------------------------------------------------------
// Behaviour.

fn labelled(ui: &ScriptUi, label: &str) -> WidgetId {
    let mut hits: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.a11y_label.as_deref() == Some(label))
        .collect();
    hits.sort_by_key(|(_, w)| w.order);
    *hits
        .first()
        .unwrap_or_else(|| panic!("nothing is named {label:?}"))
        .0
}

fn press(ui: &mut ScriptUi, label: &str) {
    let command = json!({ "cmd": "click", "label": label });
    aluminium_capi::driver::command(ui.driver(), &command).unwrap_or_else(|e| panic!("{e}"));
    ui.settle();
}

fn ids(ui: &ScriptUi) -> BTreeSet<WidgetId> {
    ui.widgets.keys().copied().collect()
}

/// The field called `name` of the date or time picker on screen.
fn part(ui: &ScriptUi, name: &str) -> i64 {
    let tree = ui.a11y_tree();
    let field = format!("{name:?} value=");
    let at = tree
        .find(&field)
        .unwrap_or_else(|| panic!("no {name} in {tree}"))
        + field.len();
    let digits = tree[at..].split(|c: char| !c.is_ascii_digit()).next();
    digits.and_then(|d| d.parse().ok()).expect("a number")
}

/// Presses the up arrow in the field called `name`.
fn step_up(ui: &mut ScriptUi, name: &str) {
    let field = labelled(ui, name);
    ui.driver().focus(field);
    ui.driver()
        .press_key(WindowId(1), Key::ArrowUp, Modifiers::NONE);
    ui.settle();
}

fn shown_day(ui: &ScriptUi) -> String {
    let [year, month, day] = ["Year", "Month", "Day"].map(|name| part(ui, name));
    format!("{year:04}-{month:02}-{day:02}")
}

fn shown_time(ui: &ScriptUi) -> String {
    let (hour, minute) = (part(ui, "Hour"), part(ui, "Minute"));
    format!("{hour:02}:{minute:02}")
}

/// Every two-way prop: a signal's write shows in the control, the user's
/// change is written to the signal first and then reported to the handler,
/// and the next write from the app still arrives.
#[test]
fn every_two_way_prop_follows_its_signal_and_writes_the_users_change_back() {
    struct Case {
        kind: &'static str,
        prop: &'static str,
        props: &'static str,
        handler: &'static str,
        /// First value, the app's write, the user's change, the app's last.
        values: [&'static str; 4],
        /// What the user does, and what the control shows.
        act: fn(&mut ScriptUi, WidgetId),
        shows: fn(&ScriptUi, WidgetId) -> String,
    }
    let text = |ui: &ScriptUi, id: WidgetId| format!("'{}'", ui.widget(id).text);
    let checked = |ui: &ScriptUi, id: WidgetId| ui.widget(id).checked.to_string();
    let selected = |ui: &ScriptUi, id: WidgetId| ui.widget(id).selected.to_string();
    let value = |ui: &ScriptUi, id: WidgetId| ui.widget(id).value.to_string();
    let cases = [
        ("TextInput", "text", "a11yLabel: 'C'", "onInput", ["'a'", "'b'", "'typed'", "'c'"],
            (|ui, id| ui.type_text(id, "typed")) as fn(&mut ScriptUi, WidgetId),
            text as fn(&ScriptUi, WidgetId) -> String),
        ("SecureInput", "text", "a11yLabel: 'C'", "onInput", ["'a'", "'b'", "'typed'", "'c'"],
            |ui, id| ui.type_text(id, "typed"), text),
        ("SearchField", "text", "a11yLabel: 'C'", "onInput", ["'a'", "'b'", "'typed'", "'c'"],
            |ui, id| ui.type_text(id, "typed"), text),
        ("Checkbox", "checked", "label: 'C', a11yLabel: 'C'", "onToggle", ["true", "false", "true", "false"],
            |ui, _| ui.toggle("C"), checked),
        ("Switch", "on", "a11yLabel: 'C'", "onToggle", ["true", "false", "true", "false"],
            |ui, id| ui.flip(id), checked),
        ("Select", "selected", "items: ['a', 'b', 'c'], a11yLabel: 'C'", "onSelect", ["0", "1", "2", "0"],
            |ui, id| ui.select(id, 2), selected),
        ("RadioGroup", "selected", "items: ['a', 'b', 'c'], a11yLabel: 'C'", "onSelect", ["0", "1", "2", "0"],
            |ui, id| ui.select(id, 2), selected),
        ("Segmented", "selected", "items: ['a', 'b', 'c'], a11yLabel: 'C'", "onSelect", ["0", "1", "2", "0"],
            |ui, _| press(ui, "c"), selected),
        ("Slider", "value", "max: 10, a11yLabel: 'C'", "onChange", ["1", "2", "7", "3"],
            |ui, id| ui.set_slider(id, 7.0), value),
        ("NumberInput", "value", "max: 10, a11yLabel: 'C'", "onChange", ["1", "2", "7", "3"],
            |ui, id| ui.commit_number(id, 7.0), value),
        ("Tabs", "selected",
            "tabs: [{ key: 'k0', title: 'a' }, { key: 'k1', title: 'b' }, { key: 'k2', title: 'c' }], label: 'C'",
            "onSelect", ["'k0'", "'k1'", "'k2'", "'k0'"],
            |ui, _| press(ui, "c"), |ui, id| format!("'k{}'", ui.widget(id).selected)),
        ("DatePicker", "value", "a11yLabel: 'P'", "onChange", ["'2026-01-02'", "'2026-03-04'", "'2027-03-04'", "'2026-05-06'"],
            |ui, _| step_up(ui, "Year"), |ui, _| format!("'{}'", shown_day(ui))),
        ("TimePicker", "value", "a11yLabel: 'P'", "onChange", ["'01:02'", "'03:04'", "'03:05'", "'05:06'"],
            |ui, _| step_up(ui, "Minute"), |ui, _| format!("'{}'", shown_time(ui))),
        ("DateTimePicker", "value", "a11yLabel: 'P'", "onChange",
            ["'2026-01-02T01:02'", "'2026-03-04T03:04'", "'2027-03-04T03:04'", "'2026-05-06T05:06'"],
            |ui, _| step_up(ui, "Year"), |ui, _| format!("'{}T{}'", shown_day(ui), shown_time(ui))),
        ("ColorPicker", "value", "pickerStyle: 'inline', a11yLabel: 'C'", "onChange",
            ["'#112233'", "'#445566'", "'#FF0000'", "'#778899'"],
            |ui, _| { let hex = labelled(ui, "Hex"); ui.type_text(hex, "ff0000"); },
            |ui, _| format!("'#{}'", ui.widget(labelled(ui, "Hex")).text.trim_start_matches('#'))),
    ]
    .map(|(kind, prop, props, handler, values, act, shows)| Case {
        kind, prop, props, handler, values, act, shows,
    });
    // Those that are no one control have tests of their own: two below, and
    // the rows' in test/sessions/rows.json.
    let own = [
        ("Sidebar", "selected"),
        ("NavigationSplit", "detailShown"),
        ("List", "selected"),
        ("Table", "selected"),
    ];

    let schema = aluminium_capi::schema::schema();
    let two_way: BTreeSet<(&str, &str)> = list(&schema["composites"])
        .iter()
        .flat_map(|kind| {
            list(&kind["props"])
                .iter()
                .filter(|p| !p["reportedBy"].is_null())
                .map(move |p| (name(kind), name(p)))
        })
        .collect();
    let tested: BTreeSet<_> = cases.iter().map(|c| (c.kind, c.prop)).chain(own).collect();
    assert_eq!(tested, two_way);

    for case in cases {
        let Case {
            kind,
            prop,
            props,
            handler,
            values: [first, app, user, last],
            act,
            shows,
        } = case;
        let (mut ui, errors, _) = start(&format!(
            "const v: any = signal({first});\n\
             const heard = signal('nothing');\n\
             run({{ title: 'T', theme: 'system' }}, () => ui.Page({{}},\n\
               ui.{kind}({{ {props}, {prop}: v, {handler}: (x: any) => heard.set(`${{x}} with ${{v.peek()}}`) }}),\n\
               ui.Button({{ label: 'app', onInvoke: () => v.set({app}) }}),\n\
               ui.Button({{ label: 'last', onInvoke: () => v.set({last}) }}),\n\
               ui.Text({{ text: () => `heard ${{heard.get()}}` }})));"
        ));
        let control = match props.contains("'C'") {
            true => labelled(&ui, "C"),
            false => WidgetId(0), // its fields have names of their own
        };
        assert_eq!(shows(&ui, control), first, "{kind}");
        press(&mut ui, "app");
        assert_eq!(shows(&ui, control), app, "{kind}: the app's write");
        assert!(ui.has_text("heard nothing"), "{kind}: it is not reported");
        act(&mut ui, control);
        assert_eq!(shows(&ui, control), user, "{kind}: the user's change");
        let plain = user.trim_matches('\'');
        assert!(
            ui.has_text(&format!("heard {plain} with {plain}")),
            "{kind}: {:?}",
            ui.texts()
        );
        press(&mut ui, "last");
        assert_eq!(
            shows(&ui, control),
            last,
            "{kind}: a write after the user's"
        );
        no_errors(&errors);
    }
}

#[test]
fn a_sidebar_gives_one_key_and_a_split_its_back_button() {
    let (mut ui, errors, _) = start(
        "const at = signal<string | null>('in');\n\
         const detail = signal(true);\n\
         run({ title: 'T', width: 400, height: 400 }, () => ui.Sidebar({\n\
           items: [{ key: 'in', title: 'Inbox' }, { key: 'out', title: 'Sent' }],\n\
           selected: at, label: 'Places', onSelect: (key) => detail.set(key === 'out') }));\n\
         run({ title: 'S', width: 400, height: 400 }, () => ui.NavigationSplit({\n\
           sidebar: 'side', content: ui.Text({ text: () => `at ${at.get()}` }),\n\
           detail: ui.Text({ text: () => 'the detail' }), detailShown: detail }));\n\
         run({ title: 'R' }, () => ui.Text({ text: () => `${at.get()} ${detail.get()}` }));",
    );
    assert!(ui.has_text("in true"), "{:?}", ui.texts());
    let back = labelled(&ui, "Back");
    ui.driver().click_id(back);
    ui.settle();
    assert!(ui.has_text("in false"), "{:?}", ui.texts());
    // A row takes the mouse, not a button's click.
    let sent = labelled(&ui, "Sent");
    let frame = ui.absolute_frame(sent);
    let (window, x, y) = (ui.window_of(sent), frame.x + 5.0, frame.y + 5.0);
    let (button, none) = (PointerButton::Primary, Modifiers::default());
    ui.driver().pointer_down_with(window, x, y, button, none, 1);
    ui.driver().pointer_up(window, x, y, button);
    ui.settle();
    assert!(ui.has_text("out true"), "{:?}", ui.texts());
    no_errors(&errors);
}

/// What a handle writes waits for its component, keeps its order, and goes
/// to the one shown.
#[test]
fn a_handle_writes_to_its_component_and_focuses_it() {
    let (mut ui, errors, _) = start(
        "const log = ui.LogView.handle();\n\
         log.append('dropped\\n'); log.clear(); log.append('early\\n');\n\
         const field = createHandle();\n\
         const shown = signal(true);\n\
         run({ title: 'T' }, () => ui.Page({}, () => [\n\
           shown.get() && ui.LogView({ handle: log }),\n\
           ui.TextInput({ handle: field, a11yLabel: 'F' }),\n\
           ui.Button({ label: 'focus', onInvoke: () => field.focus() }),\n\
           ui.Button({ label: 'write', onInvoke: () => log.append('late\\n') }),\n\
           ui.Button({ label: 'hide', onInvoke: () => shown.set(false) }),\n\
           ui.Button({ label: 'show', onInvoke: () => shown.set(true) }),\n\
         ]));",
    );
    let text = |ui: &ScriptUi| ui.widget(ui.only(WidgetKind::LogView)).text.clone();
    assert_eq!(text(&ui).trim_end(), "early");
    press(&mut ui, "write");
    assert_eq!(text(&ui).trim_end(), "early\nlate");
    press(&mut ui, "focus");
    assert_eq!(ui.focused(), Some(labelled(&ui, "F")));
    press(&mut ui, "hide");
    press(&mut ui, "write");
    press(&mut ui, "show");
    assert_eq!(
        text(&ui).trim_end(),
        "late",
        "what was written while hidden"
    );
    no_errors(&errors);
}

/// A request for the keyboard made before its component is mounted waits
/// for it: in a window's root, and for a component a closure shows later.
/// One made for a component that went away is not the next one's.
#[test]
fn a_focus_request_waits_for_its_component() {
    let (mut ui, errors, _) = start(
        "const early = createHandle(); const never = createHandle(); const later = createHandle();\n\
         const shown = signal(false);\n\
         const press = (label, onInvoke) => ui.Button({ label, onInvoke });\n\
         early.focus(); never.focus();\n\
         run({ title: 'T' }, () => {\n\
           early.focus();\n\
           return ui.Page({},\n\
             ui.TextInput({ a11yLabel: 'first' }),\n\
             ui.TextInput({ handle: early, a11yLabel: 'early' }),\n\
             ui.VStack({}, () => shown.get() ? [ui.TextInput({ handle: later, a11yLabel: 'later' })] : []),\n\
             press('show and focus', () => { shown.set(true); later.focus(); }),\n\
             press('focus, then show', () => { later.focus(); shown.set(true); }),\n\
             press('ask', () => later.focus()),\n\
             press('focus and hide', () => { later.focus(); shown.set(false); }),\n\
             press('show', () => shown.set(true)),\n\
             press('hide', () => shown.set(false)),\n\
             press('early', () => early.focus()));\n\
         });",
    );
    let on = |ui: &ScriptUi, label: &str| ui.focused() == Some(labelled(ui, label));
    assert!(on(&ui, "early"), "asked for in the root");
    for both in ["show and focus", "focus, then show"] {
        press(&mut ui, both);
        assert!(on(&ui, "later"), "{both}");
        press(&mut ui, "hide");
        press(&mut ui, "early");
        assert!(on(&ui, "early"));
    }
    press(&mut ui, "ask");
    assert!(on(&ui, "early"), "nothing to focus yet");
    press(&mut ui, "show");
    assert!(on(&ui, "later"), "it waited");
    press(&mut ui, "focus and hide");
    press(&mut ui, "early");
    press(&mut ui, "show");
    assert!(on(&ui, "early"), "the old request went with its component");
    no_errors(&errors);
}

/// A window's theme is there from its first frame: the first batch creates
/// each widget once, in the theme's look, and nothing follows it.
#[test]
fn a_window_opens_in_its_theme() {
    use aluminium_core::{Backend, Mutation, UiCore};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// Keeps the first batch, and what the core still had to say after it.
    #[derive(Clone, Default)]
    struct First(Rc<RefCell<Vec<Vec<Mutation>>>>);
    impl Backend for First {
        fn run(self, core: UiCore) -> Result<(), aluminium_core::AluError> {
            core.set_capabilities(aluminium_core::headless::headless_capabilities());
            let mut batches = vec![core.init()];
            while core.has_posted_work() {
                batches.push(core.flush());
            }
            *self.0.borrow_mut() = batches;
            Ok(())
        }
    }
    let open = |options: &str, content: &str| {
        let source = format!(
            "import {{ ui, run, designKit, ThemeScope, signal }} from 'aluminium';\n\
             const kit = designKit({{ name: 'K', accent: '#aa3355', radius: 9, density: 'comfortable' }});\n\
             run({{ title: 'T'{options} }}, () => {content});"
        );
        let app = load_app(&script(&source)).unwrap_or_else(|e| panic!("{e}"));
        let first = First::default();
        app.app.run_with(first.clone()).expect("runs");
        no_errors(&app.errors);
        let batches = first.0.take();
        assert!(
            batches[1..].iter().all(Vec::is_empty),
            "{:?}",
            &batches[1..]
        );
        batches.into_iter().next().expect("a batch")
    };
    let content = "ui.Page({}, ui.Form({}, ui.Section({ title: 'S' },\n\
           ui.Field({ label: 'Name' }, ui.TextInput({})), ui.Field({ label: 'On' }, ui.Switch({ on: true })))),\n\
         ui.Button({ label: 'go', buttonStyle: 'prominent' }), ui.Slider({ value: 0.5 }), ui.Select({ items: ['a'] }),\n\
         ui.Surface({ role: 'card' }, ui.Text({ text: 't', role: 'title1', color: 'accent' })))";
    let plain = format!("{:?}", open("", content));
    for theme in ["kit", "'fluent'"] {
        let batch = open(&format!(", theme: {theme}"), content);
        assert_ne!(format!("{batch:?}"), plain, "{theme} has a look of its own");
        let mut made = BTreeSet::new();
        for mutation in &batch {
            match mutation {
                Mutation::Create { id, .. } => assert!(made.insert(*id), "{id:?} twice"),
                Mutation::Destroy { id } => panic!("{theme}: {id:?} was made for nothing"),
                // Its look is in its `Create`, not put right afterwards.
                Mutation::SetProp { id, prop } => panic!("{theme}: {id:?} got {prop:?} later"),
                _ => {}
            }
        }
        let last = made.iter().next_back().map(|id| id.0);
        assert_eq!(last, Some(made.len() as u64), "{theme}: no id is missing");
    }
}

/// An app knows what its backend can do from the first frame on, and sees
/// it change when the backend declares more once it has started.
#[test]
fn an_app_sees_what_the_backend_can_do() {
    use aluminium_core::headless::{headless_capabilities, HeadlessUi};
    use aluminium_core::{AluError, Backend, Capabilities, UiCore};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// Declares `now`, whatever was known, and keeps the texts it shows.
    struct Declares(Capabilities, Rc<RefCell<Vec<String>>>);
    impl Backend for Declares {
        fn run(self, core: UiCore) -> Result<(), AluError> {
            let mut ui = HeadlessUi::from_core(core, self.0);
            ui.flush();
            *self.1.borrow_mut() = ui.texts();
            Ok(())
        }
    }
    let load = || {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packages/aluminium-ts/test/fixtures/capabilities.mjs");
        load_app(&fixture).unwrap_or_else(|e| panic!("{e}"))
    };
    let mut less = headless_capabilities();
    (less.cell_grid, less.status_items) = (false, false);
    let ScriptApp { app, errors, .. } = load();
    let ui = app.headless_with(less);
    assert_eq!(ui.texts(), ["no grid, no status items", "built once"]);
    no_errors(&errors);

    // Before it has started the backend is taken to be the platform's; what
    // it then declares is the opposite of that.
    let before = aluminium_capi::platform::capabilities();
    let mut now = headless_capabilities();
    now.cell_grid = !before.cell_grid;
    now.status_items = !before.status_items;
    let says = |yes, what: &str, no: &str| format!("{}{what}", if yes { "" } else { no });
    let ScriptApp { app, errors, .. } = load();
    let texts = Rc::default();
    app.run_with(Declares(now, Rc::clone(&texts)))
        .expect("runs");
    let expected = format!(
        "{}, {}",
        if now.cell_grid { "a grid" } else { "no grid" },
        says(now.status_items, "status items", "no ")
    );
    assert_eq!(*texts.borrow(), [expected, "built once".to_string()]);
    no_errors(&errors);
}

/// `cellWidth` gives every character the cells that the core's grid does.
#[test]
fn a_character_takes_the_cells_the_core_gives_it() {
    let widths = eval(
        "(() => {\n\
           const runs = [];\n\
           for (let c = 0; c <= 0x10ffff; c++) {\n\
             if (c === 0xd800) c = 0xe000;\n\
             const w = alu.cellWidth(c);\n\
             if (!runs.length || runs[runs.length - 1][1] !== w) runs.push([c, w]);\n\
           }\n\
           return runs;\n\
         })()",
    );
    let mut runs = list(&widths).iter().map(|r| {
        let n = |i: usize| r[i].as_u64().expect("a number");
        (n(0), n(1))
    });
    let mut next = runs.next();
    let mut width = 0;
    for c in char::MIN..=char::MAX {
        if let Some((from, w)) = next.filter(|(from, _)| *from == u64::from(c)) {
            assert_eq!(from, u64::from(c));
            width = w;
            next = runs.next();
        }
        let core = aluminium_core::cells::screen::grapheme_width(&c.to_string());
        assert_eq!(width, core as u64, "U+{:04X}", u32::from(c));
    }
    assert_eq!(next, None);
}

/// `cellWidth` of a text gives a grapheme the cells that the core's grid does:
/// of every character with what may follow it, and of longer sequences.
#[test]
fn a_grapheme_takes_the_cells_the_core_gives_it() {
    use aluminium_core::cells::screen::grapheme_width;
    use unicode_segmentation::UnicodeSegmentation;
    let mut texts: Vec<String> = Vec::new();
    // Each character alone, and before each selector, a keycap, an accent
    // and a joiner; between them all that stands in `emoji-test.txt`.
    let after = [
        "",
        "\u{fe0e}",
        "\u{fe0f}",
        "\u{fe00}",
        "\u{fe01}",
        "\u{fe02}",
        "\u{fe0f}\u{20e3}",
        "\u{20e3}",
        "\u{301}",
        "\u{200d}",
        "\u{1f3fb}",
        "\u{1f3ff}",
        "\u{1f3fd}\u{fe0f}",
        "\u{fe0f}\u{200d}\u{2764}\u{fe0f}",
        "\u{200d}\u{2640}\u{fe0f}",
        "\u{200d}\u{1f9b0}",
        "\u{1f3fe}\u{200d}\u{2642}\u{fe0f}",
        "\u{200d}\u{1f469}\u{200d}\u{1f467}",
    ];
    for c in (char::MIN..=char::MAX).filter(|c| {
        let c = u32::from(*c);
        // Not the ideographs, the syllables or private use: they are alike.
        !(0x3500..0x4d00).contains(&c)
            && !(0x4f00..0x9f00).contains(&c)
            && !(0xad00..0xd600).contains(&c)
            && !(0xe100..0xf800).contains(&c)
            && (c < 0x1ff00 || (0xe0000..0xe0200).contains(&c))
    }) {
        texts.extend(after.iter().map(|a| format!("{c}{a}")));
    }
    let chars = |from: u32, to: u32| (from..=to).filter_map(char::from_u32);
    // Flags, of regions and of their parts.
    for a in chars(0x1f1e6, 0x1f1ff) {
        texts.extend(chars(0x1f1e6, 0x1f1ff).map(|b| format!("{a}{b}")));
    }
    for tags in ["gbeng", "gbsct", "gbwls", "ustx"] {
        let tags = tags.chars().chain(['\u{7f}']);
        let tags: String = tags
            .filter_map(|c| char::from_u32(0xe0000 + u32::from(c)))
            .collect();
        texts.push(format!("\u{1f3f4}{tags}"));
    }
    // Hangul from its letters.
    for lead in chars(0x1100, 0x115f) {
        for vowel in chars(0x1160, 0x1163) {
            texts.push(format!("{lead}{vowel}"));
            texts.push(format!("{lead}{vowel}\u{11a8}"));
            texts.push(format!("{lead}{lead}{vowel}"));
        }
    }
    // Scripts whose signs join: up to four of each block's characters.
    for (first, last) in [
        (0x1780, 0x17dd),
        (0x16d63, 0x16d6a),
        (0x0e30, 0x0e3a),
        (0x0915, 0x0950),
    ] {
        let block: Vec<char> = chars(first, last).collect();
        for &a in &block {
            for &b in &block {
                texts.push(format!("{a}{b}"));
                for &c in &block {
                    texts.push(format!("{a}{b}{c}"));
                    if block.len() < 20 {
                        texts.extend(block.iter().map(|d| format!("{a}{b}{c}{d}")));
                    }
                }
                for joiner in ["\u{200d}", "\u{34f}", "\u{fe00}"] {
                    texts.push(format!("\u{1780}{a}{joiner}{b}"));
                }
            }
        }
    }
    texts.retain(|t| t.graphemes(true).count() == 1);
    assert!(texts.len() > 300_000, "{}", texts.len());

    let (ui, errors, _) = start(&format!(
        "const texts: string[] = JSON.parse({});\n\
         const widths = texts.map((t) => alu.cellWidth(t)).join('');\n\
         run({{ title: 'widths' }}, () => alu.Text(widths));",
        json!(json!(texts).to_string()),
    ));
    no_errors(&errors);
    let widths = ui.texts().into_iter().next().expect("the widths");
    assert_eq!(widths.len(), texts.len());
    let wrong: Vec<String> = texts
        .iter()
        .zip(widths.bytes())
        .filter(|(t, w)| grapheme_width(t) != usize::from(w - b'0'))
        .map(|(t, w)| {
            let codes: Vec<String> = t.chars().map(|c| format!("{:X}", u32::from(c))).collect();
            format!(
                "{}: {} here, {} in the core",
                codes.join(" "),
                w - b'0',
                grapheme_width(t)
            )
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} of {}: {:#?}",
        wrong.len(),
        texts.len(),
        &wrong[..wrong.len().min(20)]
    );
}

/// A batch that the core refuses does not take the grid's next frames along.
#[test]
fn a_cell_grid_goes_on_after_a_refused_batch() {
    let (mut ui, errors, _) = start(
        "const grid = ui.CellGrid.handle();\n\
         run({ title: 'T' }, () => ui.Page({}, ui.CellGrid({ label: 'G', height: 100, handle: grid }),\n\
           ui.Button({ label: 'bad', onInvoke: () => grid.update((f: any) => f._edits.push('{\"Nonsense\":1}')) }),\n\
           ui.Button({ label: 'good', onInvoke: () => grid.update((f) => f.put(0, 0, 'on')) })));",
    );
    press(&mut ui, "bad");
    assert_eq!(errors.count(), 1, "{:?}", errors.messages());
    press(&mut ui, "good");
    for _ in 0..3 {
        let step = json!({ "cmd": "timers", "ms": 16 });
        aluminium_capi::driver::command(ui.driver(), &step).expect("time passes");
        ui.settle();
    }
    let cells = aluminium_capi::driver::command(ui.driver(), &json!({ "cmd": "cells" }));
    assert_eq!(cells.expect("a grid")["rows"][0], "on");
}

/// Nobody can type in a grid without `onInput`, whether its mode is left out,
/// `'auto'`, or a closure that gives `'auto'`, and whatever else it reports.
#[test]
fn a_cell_grid_takes_input_only_with_a_handler() {
    for mode in ["", "mode: 'auto',", "mode: () => 'auto' as const,"] {
        for (handler, input) in [
            ("onResize: () => {}, handle: ui.CellGrid.handle()", false),
            ("onInput: () => {}", true),
        ] {
            let (mut ui, errors, _) = start(&format!(
                "run({{ title: 'T' }}, () => ui.Page({{}}, ui.CellGrid({{ label: 'G', height: 100, {mode} {handler} }})));"
            ));
            let cells = aluminium_capi::driver::command(ui.driver(), &json!({ "cmd": "cells" }));
            assert_eq!(cells.expect("a grid")["input"], input, "{mode} {handler}");
            no_errors(&errors);
        }
    }
}

/// A date that is none, or has a time zone, is refused by the prop's name:
/// the core would show today.
#[test]
fn a_date_that_does_not_exist_is_refused() {
    let bad = [
        ("DatePicker", "value", "'2026-02-29'"),
        ("DatePicker", "value", "'2026-3-4'"),
        ("DatePicker", "min", "'2026-13-01'"),
        ("DatePicker", "min", "'-2147483649-01-01'"),
        ("DatePicker", "max", "'+2147483648-01-01'"),
        ("DatePicker", "max", "'2026-01-01T10:00'"),
        ("DatePicker", "disabledDates", "['2026-04-31']"),
        ("TimePicker", "value", "'24:00'"),
        ("TimePicker", "value", "'10:00Z'"),
        ("DateTimePicker", "value", "'2026-01-01T10:00Z'"),
        ("DateTimePicker", "value", "'2026-01-01T10:00+08:00'"),
        ("DateTimePicker", "min", "'2026-01-01 10:00'"),
    ];
    let cases: Vec<String> = bad
        .iter()
        .map(|(kind, prop, value)| format!("() => ui.{kind}({{ {prop}: {value} }})"))
        .collect();
    let said = eval(&format!(
        "[{}].map((f) => {{ try {{ f(); return ''; }} catch (e: any) {{ return e.message; }} }})",
        cases.join(", ")
    ));
    for ((kind, prop, value), said) in bad.iter().zip(list(&said)) {
        let said = said.as_str().expect("a message");
        assert!(
            said.starts_with(&format!("ui.{kind} {prop} must be a date")),
            "{value}: {said:?}"
        );
    }
    // A signal's is reported, and those that exist are taken.
    let (mut ui, errors, _) = start(
        "const day = signal('2024-02-29');\n\
         run({ title: 'T' }, () => ui.Page({}, ui.DatePicker({ value: day, min: '-0044-03-15', max: '+12026-01-15', disabledDates: ['2024-02-01'] }),\n\
           ui.DatePicker({ min: '-2147483648-01-01', max: '+2147483647-12-31' }),\n\
           ui.TimePicker({ value: '23:59:59' }), ui.DateTimePicker({ value: '2026-01-15T09:30', max: '2026-01-31' }), ui.DatePicker({ value: '' }),\n\
           ui.Button({ label: 'bad', onInvoke: () => day.set('2023-02-29') })));",
    );
    no_errors(&errors);
    press(&mut ui, "bad");
    assert!(
        errors.messages()[0].contains("ui.DatePicker value must be a date"),
        "{:?}",
        errors.messages()
    );
}

/// A slot given as a closure follows it: children with keys keep their
/// widgets through moves, and those that go are removed.
#[test]
fn a_slot_keeps_the_widgets_of_keyed_children() {
    let (mut ui, errors, _) = start(
        "const names = signal(['a', 'b', 'c']);\n\
         run({ title: 'T' }, () => ui.Page({},\n\
           ui.VStack({}, () => names.get().map((key) => ui.TextInput({ key, a11yLabel: key }))),\n\
           ui.Button({ label: 'turn', onInvoke: () => names.set(['c', 'new', 'a']) })));",
    );
    let [a, b, c] = ["a", "b", "c"].map(|name| labelled(&ui, name));
    ui.type_text(a, "mine");
    press(&mut ui, "turn");
    assert_eq!(labelled(&ui, "a"), a);
    assert_eq!(labelled(&ui, "c"), c);
    assert_eq!(ui.widget(a).text, "mine");
    assert!(!ui.widgets.contains_key(&b));
    let y = |name: &str| ui.widget(labelled(&ui, name)).frame.y;
    assert!(y("c") < y("new") && y("new") < y("a"), "in the new order");
    no_errors(&errors);
}

/// A prop a rebuilt component no longer gives goes back to its default.
#[test]
fn a_rebuilt_component_drops_the_props_it_no_longer_has() {
    let (mut ui, errors, _) = start(
        "const plain = signal(false);\n\
         run({ title: 'T' }, () => ui.Page({}, () => [plain.get()\n\
           ? ui.Button({ label: 'B', onInvoke: () => {} })\n\
           : ui.Button({ label: 'B', enabled: false, tooltip: 'tip', testId: 'id', a11yLabel: 'name', onInvoke: () => {} }),\n\
           ui.Button({ label: 'turn', onInvoke: () => plain.set(true) })]));",
    );
    let button = ui.find_by_text("B").expect("B");
    let before = ui.widget(button);
    assert!(!before.enabled);
    assert_eq!(before.a11y_label.as_deref(), Some("name"));
    press(&mut ui, "turn");
    // The core may mount it again: a widget cannot forget a prop.
    let after = ui.widget(ui.find_by_text("B").expect("B"));
    assert!(after.enabled);
    assert_ne!(after.a11y_label.as_deref(), Some("name"));
    assert_ne!(after.a11y_identifier.as_deref(), Some("id"));
    no_errors(&errors);
}

/// Once a component is gone, nothing keeps what its handlers and closures
/// captured, its nodes, or its scope.
#[test]
fn a_component_that_goes_away_is_released() {
    let (mut ui, errors, runtime) = start(
        "const g: any = globalThis;\n\
         g.__held = (alu as any).__coverage.held;\n\
         const shown = signal(true);\n\
         const ticks = signal(0);\n\
         g.__runs = 0;\n\
         const part = () => {\n\
           const captured = { big: new Array(1000).fill(0) };\n\
           g.__probe = new WeakRef(captured);\n\
           const text = signal('');\n\
           return ThemeScope({ theme: 'fluent' }, ui.Form({}, ui.Field({ label: 'F', error: () => (g.__runs++, ticks.get(), void captured, null) },\n\
             ui.TextInput({ text, handle: createHandle(), onInput: () => void captured }))));\n\
         };\n\
         run({ title: 'T' }, () => ui.Page({}, ui.VStack({}, () => (shown.get() ? [part()] : [])),\n\
           ui.Button({ label: 'hide', onInvoke: () => shown.set(false) }),\n\
           ui.Button({ label: 'show', onInvoke: () => shown.set(true) }),\n\
           ui.Button({ label: 'tick', onInvoke: () => ticks.update((n) => n + 1) })));",
    );
    let eval = |source: &str| runtime.collect_and_eval(source).expect("eval");
    let alive = "String(globalThis.__probe.deref() !== undefined)";
    assert_eq!(eval(alive), "true");
    let field = labelled(&ui, "F");
    ui.type_text(field, "x");
    let nodes = eval("String(__held().nodes)");
    press(&mut ui, "tick");
    assert_eq!(eval("String(__runs)"), "2");
    let (shown, widgets) = (ids(&ui).len(), eval("String(__held().nodes)"));
    for _ in 0..3 {
        press(&mut ui, "hide");
        assert_eq!(eval(alive), "false", "its handlers' captures are free");
        let runs = eval("String(__runs)");
        press(&mut ui, "tick");
        assert_eq!(eval("String(__runs)"), runs, "its closures are not run");
        press(&mut ui, "show");
        assert_eq!(ids(&ui).len(), shown);
        assert_eq!(eval("String(__held().nodes)"), widgets);
    }
    assert_eq!(nodes, widgets);
    ui.request_close(WindowId(1));
    assert_eq!(
        eval("JSON.stringify(__held())"),
        r#"{"nodes":0,"alerts":0,"windows":0,"callbacks":0,"cells":0,"scopes":0}"#
    );
    no_errors(&errors);
}

/// A surface is a button while it has `onInvoke`: one that gets the handler
/// or loses it is mounted anew, so an app need not know that the core
/// settles it once. Another handler in its place mounts nothing.
#[test]
fn a_surface_is_a_button_while_it_has_a_handler() {
    let (mut ui, errors, _) = start(
        "const mode = signal('plain');\n\
         const heard = signal('');\n\
         run({ title: 'T' }, () => ui.Page({},\n\
           ui.VStack({}, () => { const m = mode.get(); return [m === 'plain' ? ui.Surface({ testId: 'card' }, 'Card')\n\
             : ui.Surface({ testId: 'card', onInvoke: () => heard.set(m) }, 'Card')]; }),\n\
           ui.Text({ text: heard, testId: 'heard' }),\n\
           ...['plain', 'one', 'two'].map((m) => ui.Button({ label: m, onInvoke: () => mode.set(m) }))));",
    );
    // The core works out no name for it: its text is inside.
    let button = |ui: &ScriptUi| ui.a11y_tree().contains("button id=\"card\" focusable");
    let click = |ui: &mut ScriptUi| {
        let id = ui.find_by_test_id("card").expect("the card");
        ui.driver().click_id(id);
        ui.settle();
    };
    assert!(!button(&ui));
    press(&mut ui, "one");
    assert!(button(&ui), "{}", ui.a11y_tree());
    let mounted = ids(&ui);
    click(&mut ui);
    assert!(ui.texts().contains(&"one".to_string()));
    press(&mut ui, "two");
    assert_eq!(ids(&ui), mounted, "only the handler is new");
    click(&mut ui);
    assert_eq!(ui.texts().iter().filter(|t| *t == "two").count(), 2);
    press(&mut ui, "plain");
    assert!(!button(&ui), "{}", ui.a11y_tree());
    no_errors(&errors);
}

/// A program may write to its grid before the grid is shown, or built: what
/// it wrote is there when it is.
#[test]
fn a_cell_grid_shows_what_was_written_before_it() {
    let (mut ui, errors, _) = start(
        "const grid = ui.CellGrid.handle();\n\
         grid.update((frame) => frame.put(0, 0, 'early'));\n\
         run({ title: 'T' }, () => ui.Page({}, ui.CellGrid({ label: 'G', height: 100, handle: grid })));",
    );
    let command = json!({ "cmd": "cells" });
    let cells = aluminium_capi::driver::command(ui.driver(), &command);
    let cells = cells.expect("a grid");
    assert_eq!(cells["rows"][0], "early", "{cells}");
    no_errors(&errors);
}

/// A size the program gave its screen holds through Clear, for a frame of
/// JavaScript as for one of Rust: what is written then is cut off by it.
#[test]
fn a_resize_before_clear_cuts_the_frame_as_in_rust() {
    use aluminium_core::prelude::*;
    let clear = |ui: &mut aluminium_core::headless::HeadlessUi| {
        for command in [
            json!({ "cmd": "contextMenu", "label": "G" }),
            json!({ "cmd": "choose", "path": ["Clear"] }),
        ] {
            aluminium_capi::driver::command(ui, &command).expect("Clear");
        }
    };
    let cells = |ui: &mut aluminium_core::headless::HeadlessUi| {
        aluminium_capi::driver::command(ui, &json!({ "cmd": "cells" })).expect("a grid")
    };
    let grid = CellGridHandle::new();
    let redraw = grid.clone();
    let shown = grid.clone();
    let rust = App::new().window(Window::new("T", move || {
        let redraw = redraw.clone();
        CellGrid::new(&shown)
            .label("G")
            .height(100.0)
            .on_clear(move || {
                redraw.update(|frame| {
                    frame.put(0, 0, "fresh", CellStyle::default());
                    frame.put(1, 0, "two", CellStyle::default());
                })
            })
            .into()
    }));
    let mut driver = aluminium_capi::driver::Driver::new(aluminium_core::UiCore::new(rust));
    let rust = driver.ui_mut();
    grid.update(|frame| {
        frame.put(0, 0, "old", CellStyle::default());
    });
    grid.update(|frame| {
        frame.resize(2, 1);
    });
    rust.flush();
    clear(rust);
    rust.flush();
    rust.advance_timers(100);
    let rust = cells(rust);
    assert_eq!(rust["rows"], json!(["fr"]), "{rust}");

    let (mut ui, errors, _) = start(
        "const grid = ui.CellGrid.handle();\n\
         run({ title: 'T' }, () => ui.Page({}, ui.CellGrid({ label: 'G', height: 100, handle: grid,\n\
             onClear: () => grid.update((frame) => frame.put(0, 0, 'fresh').put(1, 0, 'two')) }),\n\
           ui.Button({ label: 'write', onInvoke: () => grid.update((frame) => frame.put(0, 0, 'old')) }),\n\
           ui.Button({ label: 'resize', onInvoke: () => grid.update((frame) => frame.resize(2, 1)) })));",
    );
    press(&mut ui, "write");
    // It waits for the frame before it, and Clear comes first.
    press(&mut ui, "resize");
    clear(ui.driver());
    for _ in 0..3 {
        ui.settle();
        let step = json!({ "cmd": "timers", "ms": 16 });
        aluminium_capi::driver::command(ui.driver(), &step).expect("time passes");
    }
    ui.settle();
    let script = cells(ui.driver());
    assert_eq!(script["rows"], rust["rows"], "{script}");
    no_errors(&errors);
}

/// A command of the driver looks for its label among the widgets it can act
/// on, whatever else has the same one, and never chooses between two.
#[test]
fn a_driver_command_finds_its_widget_by_kind() {
    let run = |ui: &mut ScriptUi, step: Value| aluminium_capi::driver::command(ui.driver(), &step);
    let table = "ui.Table({ label: 'Rows', height: 90, items: ['a'], key: (r: string) => r, columns: [{ id: 'n', title: 'N', cell: (r: string) => r }] })";
    // The widgets are in a map whose order differs from one app to the next.
    for _ in 0..16 {
        let (mut ui, errors, _) = start(&format!(
            "const text = signal('');\n\
             run({{ title: 'T' }}, () => ui.Page({{}}, ui.Button({{ label: 'Go', a11yLabel: 'Rows' }}), {table},\n\
               ui.TextInput({{ text, a11yLabel: 'Rows' }}), ui.Text({{ text }})));"
        ));
        let found = run(&mut ui, json!({ "cmd": "table", "of": "Rows" })).expect("the table");
        assert_eq!(found["count"], 1);
        run(
            &mut ui,
            json!({ "cmd": "type", "label": "Rows", "text": "typed" }),
        )
        .expect("the input");
        ui.settle();
        assert!(ui.texts().iter().any(|t| t == "typed"));
        let several = run(&mut ui, json!({ "cmd": "contextMenu", "label": "Rows" })).unwrap_err();
        for kind in ["Button", "Table", "TextInput"] {
            assert!(several.contains(kind), "{several}");
        }
        let button = ui.find_by_text("Go").expect("the button").0;
        let wrong = run(&mut ui, json!({ "cmd": "table", "id": button })).unwrap_err();
        assert!(wrong.ends_with("is no table"), "{wrong}");
        no_errors(&errors);
    }
    let (mut ui, _, _) = start(&format!(
        "run({{ title: 'T' }}, () => ui.Page({{}}, {table}, {table}));"
    ));
    for step in [
        json!({ "cmd": "table", "of": "Rows" }),
        json!({ "cmd": "table" }),
    ] {
        let two = run(&mut ui, step).unwrap_err();
        assert!(two.starts_with("more than one table"), "{two}");
    }
}

/// One changed row of 100,000 is one op, by a store and by an array with one
/// new object in it: under 200 bytes in the compact wire encoding, which is
/// what WAVE6 §8.3 counts, and under 300 as the JSON that is sent.
#[test]
fn one_changed_row_is_one_small_op() {
    let (mut ui, errors, runtime) = start(
        "const g: any = globalThis;\n\
         g.__sent = [];\n\
         (alu as any).__coverage.watchSent((json: string) => g.__sent.push(json));\n\
         const text = (n: number) => String(n).padStart(12, '0');\n\
         const row = (id: number, n = id) => ({ id, a: text(n), b: text(n + 1), c: text(n + 2) });\n\
         type Row = ReturnType<typeof row>;\n\
         const rows = Array.from({ length: 100_000 }, (_, i) => row(i));\n\
         const store = new alu.RowStore<Row>(rows);\n\
         const array = signal<Row[]>(rows);\n\
         const table = (items: any) => ui.Table({ items, key: (r: Row) => r.id, height: 200,\n\
           columns: (['a', 'b', 'c'] as const).map((id) => ({ id, title: id, cell: (r: Row) => r[id] })) });\n\
         run({ title: 'T' }, () => ui.Page({}, table(store), table(array),\n\
           ui.Button({ label: 'store', onInvoke: () => store.update(70_000, (r) => row(r.id, 555_555)) }),\n\
           ui.Button({ label: 'array', onInvoke: () => array.update((all) => all.with(70_000, row(70_000, 777_777))) })));",
    );
    for button in ["store", "array"] {
        runtime
            .collect_and_eval("(__sent.length = 0, '')")
            .expect("eval");
        press(&mut ui, button);
        let sent = runtime.collect_and_eval("JSON.stringify(__sent)");
        let batches: Vec<String> = serde_json::from_str(&sent.expect("eval")).expect("batches");
        let ops: Vec<Op> = batches
            .iter()
            .flat_map(|b| serde_json::from_str::<Vec<Op>>(b).expect("ops"))
            .collect();
        assert_eq!(ops.len(), 1, "{button}: {ops:?}");
        let bytes = wire::encode(&ops).expect("encodes").len();
        let json = batches.iter().map(String::len).sum::<usize>();
        println!("one changed row by {button}: {bytes} bytes compact wire, {json} bytes JSON");
        assert!(bytes < 200, "{button}: {bytes} bytes compact wire: {ops:?}");
        assert!(json < 300, "{button}: {json} bytes JSON: {batches:?}");
    }
    no_errors(&errors);
}

/// Changing a window's kit, or a `ThemeScope`'s, changes the look of the
/// widgets there are: none is created, none removed. Neither does starting
/// with a theme build anything twice.
#[test]
fn changing_the_theme_creates_no_widget() {
    let content = "ui.Page({}, ui.Form({}, ui.Section({ title: 'S' },\n\
           ui.Field({ label: 'Name', help: 'h', error: 'e' }, ui.TextInput({})),\n\
           ui.Field({ label: 'On' }, ui.Switch({ on: true })))),\n\
         ui.HStack({}, ui.Button({ label: 'go', buttonStyle: 'prominent' }), ui.Checkbox({ label: 'c' }), ui.Slider({ value: 0.5 })),\n\
         ui.Segmented({ items: ['a', 'b'] }), ui.Select({ items: ['a', 'b'] }), ui.RadioGroup({ items: ['a', 'b'] }),\n\
         ui.Surface({ role: 'card' }, ui.Text({ text: 't', role: 'title1', color: 'accent' })), ui.Banner({ title: 'b' }),\n\
         ui.ProgressView({ value: 0.5, label: 'p' }), ui.Tabs({ tabs: [{ title: 'one' }] }, 'content'))";
    let kits = "const kits = [\n\
           designKit({ name: 'a', accent: '#336699', radius: 2, density: 'compact' }),\n\
           designKit({ name: 'b', accent: '#aa3355', radius: { base: 12, style: 'pill' }, density: 'comfortable' })];\n\
         const which = signal(0);\n\
         const theme = () => kits[which.get()];";
    let turn = "run({ title: 'turn' }, () => ui.Button({ label: 'turn', onInvoke: () => which.update((n) => 1 - n) }));";
    for app in [
        format!("run({{ title: 'T', theme }}, () => {content});"),
        format!("run({{ title: 'T' }}, () => ThemeScope({{ theme }}, {content}));"),
    ] {
        let (mut ui, errors, _) = start(&format!("{kits}\n{app}\n{turn}"));
        let before = ids(&ui);
        assert!(before.len() > 40, "{}", before.len());
        // Ids are given in order, so a widget built and dropped leaves a gap.
        assert_eq!(
            before.iter().next_back().map(|id| id.0),
            Some(before.len() as u64),
            "every widget made at the start is still there"
        );
        let accent = |ui: &ScriptUi| ui.widget(ui.find_by_text("t").expect("t")).text_color;
        let look = accent(&ui);
        for _ in 0..3 {
            press(&mut ui, "turn");
            assert_eq!(ids(&ui), before);
        }
        assert_ne!(accent(&ui), look, "it did change");
        no_errors(&errors);
    }
}

/// `run()`'s window options and a window's handle, as the platform gets
/// them.
#[test]
fn window_options_and_handles_reach_the_window() {
    use aluminium_core::{WindowActivation, WindowAppearance};
    let (mut ui, errors, runtime) = start(
        "let win: any;\n\
         (globalThis as any).__open = () => String(win.isOpen);\n\
         run({ title: 'One', autosave: 'main', activation: 'never', controls: { zoomable: false } }, () => {\n\
           win = useWindow();\n\
           return ui.Page({},\n\
             ui.Button({ label: 'title', onInvoke: () => win.setTitle('Renamed') }),\n\
             ui.Button({ label: 'dark', onInvoke: () => win.setAppearance('dark') }),\n\
             ui.Text({ text: 'first' }));\n\
         });\n\
         run({ title: 'Two' }, () => ui.Button({ label: 'after', onInvoke: () => { win.setTitle('x'); win.focus(); } }));",
    );
    let one = &ui.windows[&WindowId(1)];
    assert_eq!(one.autosave, "main");
    assert_eq!(one.activation, WindowActivation::Never);
    assert!(!one.controls.zoomable && one.controls.resizable);
    press(&mut ui, "title");
    press(&mut ui, "dark");
    let one = &ui.windows[&WindowId(1)];
    assert_eq!(one.title, "Renamed");
    assert_eq!(one.appearance, WindowAppearance::Dark);
    let open = || runtime.collect_and_eval("__open()").expect("eval");
    assert_eq!(open(), "true");
    ui.request_close(WindowId(1));
    assert_eq!(open(), "false");
    // On a closed window they do nothing, and nothing is refused.
    press(&mut ui, "after");
    no_errors(&errors);
}

/// `announce()` reaches the platform for the window it is called in, says
/// whether it will be read, and an effect that calls it is not run again by
/// it. On a backend without the capability it sends nothing on.
#[test]
fn an_app_announces_and_learns_whether_it_can() {
    let source = "import { announce, effect, run, signal, ui, useWindow } from 'aluminium';\n\
         const count = signal(0);\n\
         const said = signal('');\n\
         let first: any;\n\
         run({ title: 'One' }, () => {\n\
           first = useWindow();\n\
           effect(() => { if (count.get() > 0) announce(`${count.get()} results`); });\n\
           return ui.Page({},\n\
             ui.Button({ label: 'count', onInvoke: () => count.update((n) => n + 1) }),\n\
             ui.Button({ label: 'save', onInvoke: () => said.set([announce('Saved'), announce(''), announce('Offline', { priority: 'assertive' })].join()) }),\n\
             ui.Text({ text: said }));\n\
         });\n\
         run({ title: 'Two' }, () => ui.Page({},\n\
           ui.Button({ label: 'other', onInvoke: () => { announce('There', { window: first }); } }),\n\
           ui.Button({ label: 'gone', onInvoke: () => said.set(String(announce('Gone', { window: first }))) }),\n\
           ui.Text({ text: () => `two ${said.get()}` })));";
    let load = || load_app(&script(source)).unwrap_or_else(|e| panic!("{e}"));
    let (one, two) = (Some(WindowId(1)), Some(WindowId(2)));

    let ScriptApp { app, errors, .. } = load();
    let mut ui = app.headless();
    press(&mut ui, "count");
    press(&mut ui, "save");
    press(&mut ui, "other");
    assert!(ui.has_text("true,false,true"), "{:?}", ui.texts());
    let said = |window, text: &str| (window, text.to_string());
    let expected = [
        said(one, "1 results"),
        said(one, "Saved"),
        said(one, "Offline"),
        said(one, "There"),
    ];
    assert_eq!(ui.chrome.announcements, expected);
    assert_eq!(ui.chrome.assertive_announcements, [said(one, "Offline")]);
    ui.request_close(WindowId(1));
    press(&mut ui, "gone");
    assert!(ui.has_text("two false"), "{:?}", ui.texts());
    assert_eq!(ui.chrome.announcements, expected);
    assert!(two.is_some_and(|w| ui.windows[&w].open));
    no_errors(&errors);

    let mut less = aluminium_core::headless::headless_capabilities();
    less.announcements = false;
    let ScriptApp { app, errors, .. } = load();
    let mut ui = app.headless_with(less);
    press(&mut ui, "save");
    assert!(ui.has_text("false,false,false"), "{:?}", ui.texts());
    assert!(ui.chrome.announcements.is_empty());
    no_errors(&errors);
}

/// What the types refuse is refused at run time too, in the app's words.
#[test]
fn misuse_says_what_is_wrong() {
    for (call, message) in [
        ("ui.Field({}, 'x')", "ui.Field() needs a 'label'"),
        (
            "ui.Field({ label: 'x' }, 'a', 'b')",
            "ui.Field() shows one view as its control, got 2: put them in a ui.VStack",
        ),
        (
            "ui.VStack(ui.Divider())",
            "ui.VStack() takes its props first: ui.VStack({}, ...)",
        ),
        (
            "ui.Button({ label: 'x' }, 'y')",
            "ui.Button() takes no children",
        ),
        (
            "alu.announce(3 as any)",
            "announce(): message must be a string",
        ),
        (
            "alu.announce('x', { priority: 'rude' as any })",
            "announce(): invalid priority \"rude\"",
        ),
        (
            "alu.announce('x', { urgent: true } as any)",
            "announce(): its options has no",
        ),
        (
            "ui.Button({ label: 'x', colour: 'red' })",
            "ui.Button() has no prop 'colour'",
        ),
        (
            "ui.ControlSizeScope({ margin: 4 }, 'x')",
            "ui.ControlSizeScope() has no prop 'margin'",
        ),
        (
            "ui.Text({ text: 'x', align: 'left' })",
            "invalid ui.Text align \"left\": expected one of 'start', 'center', 'end'",
        ),
        (
            "ui.Icon({ icon: 'unicorn' })",
            "ui.Icon icon: unknown icon \"unicorn\" (the names are ui.IconName)",
        ),
        (
            "ui.Text({ text: 'x', color: 'red' })",
            "unknown colour token 'red'",
        ),
        ("ui.VStack({ gap: 'huge' })", "invalid length \"huge\""),
        (
            "ui.NavigationSplit({}, 'x')",
            "ui.NavigationSplit() takes its views as props: sidebar, content, detail, inspector",
        ),
        (
            "ui.LogView({ append: 'x' })",
            "ui.LogView() has no prop 'append'",
        ),
        (
            "ui.LogView({ handle: ui.WebView.handle() })",
            "ui.LogView handle: make it with ui.LogView.handle()",
        ),
        (
            "ui.Tabs({ tabs: [{ name: 'x' }] })",
            "ui.Tabs tabs has no field 'name'",
        ),
        (
            "designKit({ roundness: 4 })",
            "designKit() has no option 'roundness'",
        ),
        ("designKit({ accent: 'blue' })", "invalid accent \"blue\""),
        (
            "ThemeScope({ theme: 'win95' as any }, 'x')",
            "invalid theme \"win95\"",
        ),
        (
            "alu.showAlert({ title: 'x', behavior: 'never' as any })",
            "",
        ),
    ] {
        let report = eval(&format!(
            "(() => {{ try {{ const r: any = ({call}); return r && r.then ? (r.catch(() => {{}}), '') : 'accepted'; }} catch (e: any) {{ return e.message; }} }})()"
        ));
        let got = report.as_str().expect("a message");
        assert!(
            got.starts_with(message) && got != "accepted",
            "{call}: {got}"
        );
    }
}

/// A shortcut is read by one rule: what a command and a component make of a
/// text is what the core makes of it, and what it refuses they refuse.
#[test]
fn a_shortcut_is_the_keys_the_core_makes_of_it() {
    use aluminium_core::tree::composite::keys;
    let mut names: Vec<String> = ('!'..='~').map(String::from).collect();
    names.extend(["é", "É", "ß", "İ", "日", "😀", " ", "\t", "\r\n"].map(String::from));
    for (name, key) in keys::KEYS {
        // `arrowleft`, `ArrowLeft`, `arrow-left`.
        names.push(name.to_string());
        names.push(name.to_uppercase());
        let variant = match key {
            aluminium_core::Key::Character(_) => "Plus".into(),
            key => format!("{key:?}"),
        };
        let hyphens = variant.chars().enumerate().flat_map(|(i, c)| {
            let hyphen = (i > 0 && c.is_uppercase()).then_some('-');
            hyphen.into_iter().chain(c.to_lowercase())
        });
        names.push(hyphens.collect());
        names.push(variant);
    }
    names.extend((0..=30).flat_map(|n| [format!("F{n}"), format!("f{n}"), format!("F0{n}")]));
    // Only spaces, tabs and line ends count for nothing.
    let others = [
        "\u{feff}", "\u{85}", "\u{a0}", "\u{b}", "\u{2003}", "\u{3000}",
    ];
    names.extend(others.map(String::from));
    names.extend(others.map(|other| format!("{other}s")));
    names.extend(others.map(|other| format!("s{other}")));
    names.extend(["", "nope", "F", "f-5", "F1x", "F999", "constructor", "--"].map(String::from));
    let mut texts = names.clone();
    for (modifier, _) in keys::MODIFIERS {
        texts.extend(names.iter().map(|name| format!("{modifier}+{name}")));
    }
    texts.extend(names.iter().map(|name| format!(" Ctrl + SHIFT+ {name} ")));
    texts.extend(["+k", "hyper+k", "toString+k", "ctrl++k", "+ +", "ctrl+ +"].map(String::from));

    let all = serde_json::to_string(&texts).unwrap();
    // The same text in a command, as a button's prop and in a grid's list.
    let read = eval(&format!(
        "{all}.map((text: string) => {{\n\
           const tried = (f: () => any) => {{ try {{ return f(); }} catch (e: any) {{ return String(e.message); }} }};\n\
           return [\n\
             tried(() => shell.shortcut(text)),\n\
             tried(() => (ui.Button({{ label: 'x', shortcut: text }}), true)),\n\
             tried(() => (ui.CellGrid({{ passThrough: ['ctrl+k', text] }}), true)),\n\
           ];\n\
         }})"
    ));
    // Not only the same: these keys, and none of those.
    let read_as = |text: &str| {
        let at = texts.iter().position(|t| t == text).unwrap();
        list(&read)[at].clone()
    };
    for (text, key) in [
        ("primary+İ", "i"),
        ("primary+É", "é"),
        ("primary+S", "s"),
        ("primary+ß", "ß"),
    ] {
        let read = read_as(text);
        assert_eq!(read[0]["key"], json!({ "Character": key }), "{text}");
        assert_eq!((&read[1], &read[2]), (&json!(true), &json!(true)), "{text}");
    }
    assert_eq!(read_as("primary+\t")[0]["key"], json!("Space"));
    for other in others {
        for text in [format!("primary+{other}"), format!("primary+{other}s")] {
            assert!(read_as(&text)[0].is_string(), "{text:?} is no key");
        }
    }
    let mut refused = 0;
    for (text, read) in texts.iter().zip(list(&read)) {
        let core = keys::shortcut(text).map(|s| serde_json::to_value(s).unwrap());
        match core {
            Some(core) => assert_eq!(*read, json!([core, true, true]), "{text:?}"),
            None => {
                refused += 1;
                for said in list(read) {
                    let said = said.as_str().unwrap_or_else(|| panic!("{text:?}: {said}"));
                    for part in ["invalid shortcut", "primary+shift+k"] {
                        assert!(said.contains(part), "{text:?}: {said}");
                    }
                }
            }
        }
    }
    assert!(refused > 0 && refused < texts.len() / 2, "{refused}");
}

/// What can be unset can be by a signal, and a family of the app's own can
/// have the name of a built-in one.
#[test]
fn a_signal_takes_a_font_away_and_a_family_goes_by_its_own_name() {
    let (mut ui, errors, _runtime) = start(
        "const size = signal<number | null>(31);\n\
         const family = signal<any>({ named: 'Mono' });\n\
         run({ title: 'x' }, () => ui.VStack({},\n\
           ui.Text({ text: 'shown', fontSize: size, fontFamily: () => family.get() }),\n\
           ui.Text({ text: 'plain' }),\n\
           ui.CellGrid({ fontFamily: '' }),\n\
           ui.Button({ label: 'code', onInvoke: () => family.set('mono') }),\n\
           ui.Button({ label: 'none', onInvoke: () => { size.set(null); family.set(null); } })));",
    );
    let font = |ui: &ScriptUi, text| {
        let w = ui.widgets.values().find(|w| w.text == text).unwrap();
        (w.font_size, w.font_family)
    };
    let plain = font(&ui, "plain");
    let given = |family| (Some(31.0), family);
    assert_eq!(font(&ui, "shown"), given(FontFamily::named("Mono")));
    press(&mut ui, "code");
    assert_eq!(font(&ui, "shown"), given(FontFamily::Mono));
    press(&mut ui, "none");
    assert_eq!(font(&ui, "shown"), plain);
    no_errors(&errors);
    let refused = eval(
        "(() => { try { ui.Text({ text: 'x', fontFamily: { named: ' ' } }); return ''; } \
         catch (e: any) { return e.message; } })()",
    );
    assert_eq!(refused, json!("ui.Text fontFamily: a family needs a name"));
}

/// The mask bits the components listen with are the core's.
#[test]
fn the_handler_masks_are_the_cores() {
    let schema = aluminium_capi::schema::schema();
    for (event, bit) in [
        ("Invoked", EventMask::INVOKED),
        ("Selected", EventMask::SELECTION),
        ("TextChanged", EventMask::TEXT),
        ("Dismissed", EventMask::DISMISSED),
        ("Navigated", EventMask::CONTENT),
    ] {
        let mask = schema["handlers"][event]["mask"].as_str().expect("a mask");
        assert_eq!(schema["eventMask"][mask], json!(bit.0), "{event}");
    }
}
