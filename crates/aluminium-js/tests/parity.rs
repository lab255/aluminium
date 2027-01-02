//! Parity between the core's vocabulary and the JavaScript package.
//!
//! The core exports its schema (`aluminium_capi::schema`): every node
//! kind, prop and node event an ops client can use. These tests enumerate
//! it and fail when the `aluminium` package has no builder, method or
//! handler for one, when the package's own runtime does not export it, or
//! when `index.d.ts` does not declare it, so the JS API cannot silently
//! fall behind the Rust one. The behaviour tests below go further: each
//! builder must create its own node kind, each prop method send its own
//! prop and each handler listen for its own event, in the op batch the
//! package really sends.

use serde_json::Value;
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

/// A scratch directory of its own for each call. Tests run in parallel in
/// one process, so a directory named only by the process id would be shared:
/// one test could load a script another is still writing.
fn scratch_dir(what: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let call = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("aluminium-js-{what}-{}-{call}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    SCRATCHES.with(|s| s.0.borrow_mut().push(dir.clone()));
    dir
}

#[test]
fn each_report_writes_its_script_to_a_directory_of_its_own() {
    assert_ne!(scratch_dir("behaviour"), scratch_dir("behaviour"));
}

fn package_file(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/aluminium-ts")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Props of the core's vocabulary that the package deliberately has no
/// method for yet, each with the reason. They stay in the generated wire
/// vocabulary (`wire.d.ts`, `schema.js`, and `View.prop` as the escape
/// hatch); the parity checks skip them, and fail if one gains a method
/// (move it out of this list) or leaves the schema (a stale entry).
const EXEMPT_PROPS: &[(&str, &str)] = &[
    // No primitive takes these: the components do (tests/ui.rs).
    ("SplitPanes", "ui.SplitView has it (a composite)"),
    ("SplitAutosave", "ui.SplitView has it (a composite)"),
    ("Url", "ui.WebView has it (a composite)"),
    ("MaxRestarts", "ui.WebView has it (a composite)"),
    ("WebKeys", "ui.WebView has it (a composite)"),
    ("MaxLines", "ui.LogView has it (a composite)"),
    ("FollowTail", "ui.LogView has it (a composite)"),
    // The fallback for a backend without the capability is builder-layer
    // (a bundled Lucide shape; the theme's role look, which follows theme
    // changes), so an ops client could not get it: deferred until the
    // components move below the seam (WS-3 Phase B).
    ("Icon", "ui.Icon has it, with the bundled-shape fallback"),
    (
        "SurfaceRole",
        "ui.Surface has it, with the theme-look fallback",
    ),
    // Set by the grid layout (`GridItem::behind`) on a form section's
    // background, a builder-layer component: crate-private in the core
    // until the components move below the seam (WS-3 Phase B).
    (
        "Backdrop",
        "only the builder-layer grid sets it (Surface::backdrop is crate-private)",
    ),
    // WS-1D2: set by `show_modal_overlay`, a builder-layer overlay, until
    // overlays move below the seam (WS-3 Phase B).
    (
        "Modal",
        "only show_modal_overlay sets it (builder-layer overlays)",
    ),
    ("ModalToolbar", "showDialog has it (`toolbar`)"),
    (
        "AccessibilityActions",
        "the rows of ui.List and ui.Table have it by themselves",
    ),
    // WS-2C2: set by `controls::field` on a themed text field's chrome, a
    // builder-layer composite, until the controls move below the seam.
    ("FieldChrome", "only the builder-layer field chrome sets it"),
    ("TableModel", "ui.Table and ui.List have it (composites)"),
    ("TableLook", "ui.Table and ui.List have it (composites)"),
    (
        "TableActivates",
        "ui.Table and ui.List have it (composites)",
    ),
    ("DateValue", "ui.DatePicker has it (a composite)"),
    ("DateLimits", "ui.DatePicker has it (a composite)"),
    ("DateParts", "ui.DatePicker has it (a composite)"),
    ("DateStyle", "ui.DatePicker has it (a composite)"),
    ("WellColor", "ui.ColorPicker has it (a composite)"),
    ("WellAlpha", "ui.ColorPicker has it (a composite)"),
    ("WellUpdate", "ui.ColorPicker has it (a composite)"),
    ("CellMetrics", "ui.CellGrid has it (a composite)"),
    ("CellInput", "ui.CellGrid has it (a composite)"),
    ("OptionAsMeta", "ui.CellGrid has it (a composite)"),
];

/// Node kinds and node events of the core that are not a primitive's: the
/// components of `ui` have them, which tests/ui.rs checks one by one. The
/// JS-side checks here run against the schema without them ([`js_schema`]),
/// and the coverage check fails when a primitive gains one (drop the entry)
/// or the core loses one (a stale entry).
const EXEMPT_KINDS: &[(&str, &str)] = &[
    ("Composite", "a component for each composite kind"),
    ("CellGrid", "ui.CellGrid"),
];
const EXEMPT_EVENTS: &[(&str, &str)] = &[
    ("Invoked", "onInvoke"),
    ("Selected", "onSelect"),
    ("Activated", "onActivate"),
    ("Dismissed", "onDismiss"),
    ("SplitChanged", "onSplitChange"),
    ("Navigated", "onNavigate"),
    ("TitleChanged", "onTitleChange"),
    ("Message", "onMessage"),
    ("LoadFailed", "onLoadFailed"),
    ("DownloadRequested", "ui.WebView onDownload"),
    ("DownloadChanged", "DownloadRequest.onChange"),
    ("DownloadsMissed", "onDownloadsMissed"),
    ("DateChanged", "onChange of ui.DatePicker"),
    ("ColorChanged", "onChange of ui.ColorPicker"),
    ("SortRequested", "onSort of ui.Table"),
    ("ColumnsChanged", "onColumnsChange of ui.Table"),
    ("CellInput", "onInput of ui.CellGrid"),
    ("CellsResized", "onResize of ui.CellGrid"),
    ("CellsCleared", "onClear of ui.CellGrid"),
    (
        "CellsWanted",
        "no handler: ui.List and ui.Table build the view of a cell",
    ),
    (
        "CellsReleased",
        "no handler: ui.List and ui.Table drop the view of a cell",
    ),
    (
        "RowMenuShown",
        "no handler: the keys a row menu's handlers get",
    ),
];

/// The core's schema without the exempt node kinds and events: what the
/// package is checked against.
fn js_schema() -> Value {
    let mut schema = aluminium_capi::schema::schema();
    for (key, exempt) in [("nodeKinds", EXEMPT_KINDS), ("nodeEvents", EXEMPT_EVENTS)] {
        schema[key]
            .as_array_mut()
            .unwrap_or_else(|| panic!("schema.{key} is not an array"))
            .retain(|v| !exempt.iter().any(|(name, _)| v.as_str() == Some(*name)));
    }
    schema
}

/// The exempt kind and event names, as a JS array literal.
fn exempt_vocabulary_js() -> String {
    serde_json::to_string(
        &EXEMPT_KINDS
            .iter()
            .chain(EXEMPT_EVENTS)
            .map(|(p, _)| *p)
            .collect::<Vec<_>>(),
    )
    .expect("names")
}

/// The exempt prop names, as a JS array literal.
fn exempt_js() -> String {
    serde_json::to_string(&EXEMPT_PROPS.iter().map(|(p, _)| *p).collect::<Vec<_>>()).expect("names")
}

fn names(schema: &Value, key: &str) -> Vec<String> {
    schema[key]
        .as_array()
        .unwrap_or_else(|| panic!("schema.{key} is not an array"))
        .iter()
        .map(|v| v.as_str().expect("a name").to_string())
        .collect()
}

/// Run a script that checks the core's schema against the package's
/// coverage table *inside the JS runtime*, and return its report.
fn coverage_report() -> Value {
    let schema = js_schema();
    let dir = scratch_dir("parity");
    let path = dir.join("parity.ts");
    let source = format!(
        r#"
import * as alu from 'aluminium';
import {{ Text, run }} from 'aluminium';

// Exported by the core for this test run, not taken from the package.
const schema: any = {schema};
const exempt: string[] = {exempt};
const exemptVocabulary: string[] = {exempt_vocabulary};
const coverage: any = (alu as any).__coverage;
const missing: string[] = [];
const covered = {{ builders: [] as string[], methods: [] as string[] }};

for (const kind of schema.nodeKinds) {{
  const builder = coverage.kinds[kind];
  if (!builder) {{ missing.push(`node kind ${{kind}}: no builder`); continue; }}
  if (typeof (alu as any)[builder] !== 'function') {{
    missing.push(`node kind ${{kind}}: builder ${{builder}} is not exported`);
    continue;
  }}
  covered.builders.push(builder);
}}
const methods = (table: any, what: string, list: string[]) => {{
  for (const name of list) {{
    const method = table[name];
    if (!method) {{ missing.push(`${{what}} ${{name}}: no method`); continue; }}
    if (typeof coverage.viewPrototype[method] !== 'function') {{
      missing.push(`${{what}} ${{name}}: views have no method ${{method}}`);
      continue;
    }}
    covered.methods.push(method);
  }}
}};
methods(coverage.props, 'prop', schema.props.filter((p: string) => !exempt.includes(p)));
for (const prop of exempt) {{
  if (coverage.props[prop]) missing.push(`exempt prop ${{prop}} has a method: drop the exemption`);
}}
for (const name of exemptVocabulary) {{
  if (coverage.kinds[name] || coverage.events[name]) {{
    missing.push(`exempt ${{name}} is covered: drop the exemption`);
  }}
}}
methods(coverage.events, 'node event', schema.nodeEvents);
// Nothing stale either: every table entry names something the core has.
for (const kind of Object.keys(coverage.kinds)) {{
  if (!schema.nodeKinds.includes(kind)) missing.push(`stale node kind ${{kind}}`);
}}
for (const prop of Object.keys(coverage.props)) {{
  if (!schema.props.includes(prop)) missing.push(`stale prop ${{prop}}`);
}}
for (const event of Object.keys(coverage.events)) {{
  if (!schema.nodeEvents.includes(event)) missing.push(`stale node event ${{event}}`);
}}

run({{ title: 'parity' }}, () => Text(JSON.stringify({{ missing, covered }})));
"#,
        exempt = exempt_js(),
        exempt_vocabulary = exempt_vocabulary_js()
    );
    std::fs::write(&path, source).expect("write parity.ts");
    let script = aluminium_js::load_app(&path).expect("load parity.ts");
    let aluminium_js::ScriptApp { app, errors, .. } = script;
    let ui = app.headless();
    assert!(errors.is_empty(), "{:?}", errors.messages());
    let text = ui
        .texts()
        .into_iter()
        .find(|t| t.starts_with('{'))
        .expect("the report");
    serde_json::from_str(&text).expect("report JSON")
}

#[test]
fn the_package_covers_every_node_kind_prop_and_event_of_the_core() {
    let report = coverage_report();
    let missing = report["missing"].as_array().expect("missing");
    assert!(
        missing.is_empty(),
        "the JS package is missing parts of the core's vocabulary:\n{}",
        missing
            .iter()
            .map(|m| format!("  {}", m.as_str().unwrap_or_default()))
            .collect::<Vec<_>>()
            .join("\n")
    );
    // Sanity: the check really enumerated the schema.
    let schema = js_schema();
    let builders = report["covered"]["builders"].as_array().expect("builders");
    let methods = report["covered"]["methods"].as_array().expect("methods");
    assert_eq!(builders.len(), names(&schema, "nodeKinds").len());
    assert_eq!(
        methods.len(),
        names(&schema, "props").len() - EXEMPT_PROPS.len() + names(&schema, "nodeEvents").len()
    );
}

#[test]
fn every_exempt_prop_is_in_the_schema_with_a_reason() {
    let props = names(&aluminium_capi::schema::schema(), "props");
    for (prop, reason) in EXEMPT_PROPS {
        assert!(props.iter().any(|p| p == prop), "stale exemption {prop}");
        assert!(!reason.is_empty(), "{prop} needs a reason");
    }
    let schema = aluminium_capi::schema::schema();
    for (key, exempt) in [("nodeKinds", EXEMPT_KINDS), ("nodeEvents", EXEMPT_EVENTS)] {
        let present = names(&schema, key);
        for (name, reason) in exempt {
            assert!(present.iter().any(|p| p == name), "stale exemption {name}");
            assert!(!reason.is_empty(), "{name} needs a reason");
        }
    }
}

/// No exemption is work left to do: each says where the package has it, or
/// why an app has no use for it. One that waits for a phase has its name
/// (`W6-L2`, `WS-8`) at the start.
#[test]
fn no_exemption_waits_for_a_phase() {
    for (name, reason) in EXEMPT_PROPS.iter().chain(EXEMPT_KINDS).chain(EXEMPT_EVENTS) {
        assert!(
            !reason.starts_with("WS-") && !reason.contains("W6-"),
            "{name} is still to be done: {reason}"
        );
    }
}

#[test]
fn index_d_ts_declares_every_builder_and_method() {
    let report = coverage_report();
    let dts = package_file("index.d.ts");
    let mut undeclared = BTreeSet::new();
    for builder in report["covered"]["builders"].as_array().expect("builders") {
        let builder = builder.as_str().expect("name");
        if !dts.contains(&format!("export function {builder}(")) {
            undeclared.insert(format!("builder {builder}"));
        }
    }
    for method in report["covered"]["methods"].as_array().expect("methods") {
        let method = method.as_str().expect("name");
        // Declared as an interface member: `  name(` or `  name<T>(`.
        let declared = dts.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with(&format!("{method}(")) || line.starts_with(&format!("{method}<"))
        });
        if !declared {
            undeclared.insert(format!("method {method}"));
        }
    }
    assert!(
        undeclared.is_empty(),
        "index.d.ts does not declare: {undeclared:?}"
    );
}

#[test]
fn the_schema_module_is_the_cores() {
    // The package's schema.js is generated from the core (the capi crate
    // bless-checks it); make sure the copy the runtime embeds agrees, so
    // the coverage check above and the runtime see the same vocabulary.
    // A Windows checkout may have turned the committed LFs into CRLFs.
    let embedded = package_file("schema.js").replace("\r\n", "\n");
    assert_eq!(
        embedded,
        aluminium_capi::schema::schema_module(),
        "packages/aluminium-ts/schema.js is stale; run ALUMINIUM_BLESS=1 cargo test -p aluminium-capi"
    );
}

// ---------------------------------------------------------------------------
// Behaviour: names are not enough. Each builder must create its own node
// kind, each prop method must send its own prop, and each handler must
// listen for its own event, in the op batch the package really sends
// (captured by `__coverage.render`, decoded by the core's wire decoder).

/// The views the behaviour check mounts. A schema entry with no sample here
/// fails the check, so a new kind, prop or event must come with one.
const BEHAVIOUR_SCRIPT: &str = r#"
import * as alu from 'aluminium';
import { Text, run } from 'aluminium';

const A: any = alu;
const coverage: any = A.__coverage;
const schema: any = SCHEMA;
const exempt: string[] = EXEMPT;

// Builder arguments by builder name (none when absent).
const ARGS: Record<string, unknown[]> = {
  Text: ['a'], Button: ['b'], Checkbox: ['c'], Slider: [0, 10], Image: ['a.png'],
  Select: [['a', 'b']], RadioGroup: [['a', 'b']], NumberInput: [0, 10],
  Scroll: [alu.Column()], Shape: [{ viewBox: [8, 8], d: 'M 0 0 L 8 8' }],
};
// Prop samples: [builder, method arguments]. The method is the coverage
// table's, so a wrong table entry fails as surely as a no-op method.
const PROPS: Record<string, [string, unknown[]]> = {
  Text: ['Text', ['other']],
  Placeholder: ['TextInput', ['hint']],
  Checked: ['Checkbox', [true]],
  Value: ['Slider', [5]],
  Range: ['Slider', [1, 2]],
  Enabled: ['Button', [false]],
  FontSize: ['Text', [20]],
  Bold: ['Text', [true]],
  TextColor: ['Text', ['#ff0000']],
  Wrap: ['Text', [true]],
  Align: ['Text', ['center']],
  Source: ['Image', ['b.png']],
  Symbol: ['Image', ['star']],
  ImageTint: ['Image', ['#ff0000']],
  Fit: ['Image', ['cover']],
  Indeterminate: ['ProgressBar', [true]],
  Items: ['Select', [['x', 'y', 'z']]],
  Selected: ['Select', [1]],
  Step: ['NumberInput', [2]],
  Background: ['Surface', ['#ff0000']],
  BorderColor: ['Surface', ['#ff0000']],
  BorderWidth: ['Surface', [2]],
  CornerRadius: ['Surface', [4]],
  Material: ['Surface', ['glass']],
  FontFamily: ['Text', ['mono']],
  Clickable: ['Surface', [true]],
  Hoverable: ['Surface', [true]],
  AccessibilityLabel: ['Button', ['label']],
  AccessibilityHelp: ['Button', ['help']],
  AccessibilityRole: ['Surface', ['button']],
  AccessibilityHidden: ['Button', [true]],
  AccessibilityIdentifier: ['Button', ['id']],
  Hidden: ['Button', [true]],
  Focusable: ['Surface', [true]],
  KeyEquivalent: ['Button', ['s', { meta: true }]],
  ButtonRole: ['Button', ['default']],
  ButtonStyle: ['Button', ['prominent']],
  ControlSize: ['Button', ['large']],
  Tooltip: ['Button', ['tip']],
  LineLimit: ['Text', [2]],
  Truncation: ['Text', ['middle']],
  Selectable: ['Text', [true]],
  ContextMenu: ['Button', [true]],
  PointerEvents: ['Surface', [{ press: true }]],
  Cursor: ['Surface', ['pointingHand']],
  Shadow: ['Surface', [{ color: '#000000', y: 2, blur: 4 }]],
  Opacity: ['Surface', [0.5]],
  CornerRadii: ['Surface', [{ topLeft: 4 }]],
  Path: ['Shape', [{ viewBox: [4, 4], d: 'M 0 0 H 4 V 4 Q 2 2 0 4 C 1 1 2 2 0 0 Z', fillRule: 'evenOdd' }]],
  Fill: ['Shape', ['#ff0000']],
  Stroke: ['Shape', [{ color: '#000000', width: 1 }]],
  Gradient: ['Shape', [{ from: [0, 0], to: [1, 0], stops: [[0, '#000000'], [1, '#ffffff']] }]],
  AccessibilityRange: ['Surface', [{ value: 1, min: 0, max: 2, step: 1, text: 'one' }]],
  FontWeight: ['Text', [600]],
  LineHeight: ['Text', [1.5]],
  AccessibilitySelected: ['Button', [true]],
  AccessibilityRequired: ['TextInput', [true]],
  Borderless: ['TextInput', [true]],
  ScrollBars: ['Scroll', ['classic']],
  Figures: ['Text', ['tabular']],
  TextTabKey: ['TextArea', ['insertsTab']],
  FocusRing: ['Surface', ['hidden']],
};
// Handler hosts by node event.
const EVENTS: Record<string, string> = {
  Clicked: 'Button', TextChanged: 'TextInput', Submitted: 'TextInput', Toggled: 'Checkbox',
  ValueChanged: 'Slider', SelectionChanged: 'Select', HoverChanged: 'Surface',
  FocusChanged: 'TextInput', KeyDown: 'Surface', Pointer: 'Surface',
  AccessibilityAdjusted: 'Surface',
};

const build = (name: string) => A[name](...(ARGS[name] || []));
const render = (f: () => any) => {
  try {
    return { ops: coverage.render(f()) };
  } catch (e: any) {
    return { error: String(e && e.message ? e.message : e) };
  }
};
const report: any = { kinds: {}, props: {}, events: {}, missing: [], stacks: [] };
for (const kind of schema.nodeKinds) {
  const builder = coverage.kinds[kind];
  report.kinds[kind] = render(() => build(builder));
}
// Every sample counted as supported is also mounted in a real window, so
// the headless backend validates it: a prop sent to a node kind that does
// not take it panics there and fails the test.
const mounts: [string, () => any][] = [];
for (const prop of schema.props) {
  if (exempt.includes(prop)) continue;
  const sample = PROPS[prop];
  if (!sample) { report.missing.push(`prop ${prop}: no sample`); continue; }
  const method = coverage.props[prop];
  report.props[prop] = {
    base: render(() => build(sample[0])),
    with: render(() => build(sample[0])[method](...sample[1])),
  };
  mounts.push([`prop ${prop}`, () => build(sample[0])[method](...sample[1])]);
}
for (const kind of schema.nodeKinds) {
  mounts.push([`kind ${kind}`, () => build(coverage.kinds[kind])]);
}
for (const event of schema.nodeEvents) {
  const host = EVENTS[event];
  if (!host) { report.missing.push(`node event ${event}: no host`); continue; }
  const method = coverage.events[event];
  report.events[event] = render(() => build(host)[method](() => {}));
}
// Layout-only views refuse what they cannot honour.
for (const [what, f] of [
  ['Column().onClick', () => alu.Column().onClick(() => {})],
  ['Row().clickable', () => (alu.Row() as any).clickable()],
  ['Column().tooltip', () => (alu.Column() as any).tooltip('t')],
  ['Dyn().onHover', () => (alu.Dyn(() => alu.Column()) as any).onHover(() => {})],
] as [string, () => unknown][]) {
  try { f(); report.stacks.push(`${what} was accepted`); } catch { /* refused */ }
}

run({ title: 'behaviour' }, () => Text(JSON.stringify(report)));
for (const [title, f] of mounts) run({ title }, () => alu.Column(f()));
"#;

fn behaviour_report() -> Value {
    let schema = js_schema();
    let dir = scratch_dir("behaviour");
    let path = dir.join("behaviour.ts");
    std::fs::write(
        &path,
        BEHAVIOUR_SCRIPT
            .replace("SCHEMA", &schema.to_string())
            .replace("EXEMPT", &exempt_js()),
    )
    .expect("write behaviour.ts");
    let script = aluminium_js::load_app(&path).expect("load behaviour.ts");
    let aluminium_js::ScriptApp { app, errors, .. } = script;
    let ui = app.headless();
    assert!(errors.is_empty(), "{:?}", errors.messages());
    let text = ui
        .texts()
        .into_iter()
        .find(|t| t.starts_with('{'))
        .expect("the report");
    serde_json::from_str(&text).expect("report JSON")
}

/// The ops of one rendered sample, checked to be a batch the core decodes.
fn ops<'a>(what: &str, rendered: &'a Value, failures: &mut Vec<String>) -> &'a [Value] {
    if let Some(error) = rendered["error"].as_str() {
        failures.push(format!("{what}: threw {error}"));
        return &[];
    }
    let ops = rendered["ops"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let json = serde_json::to_string(ops).expect("encode");
    if let Err(error) = aluminium_capi::decode_ops(aluminium_capi::ALU_FORMAT_JSON, json.as_bytes())
    {
        failures.push(format!("{what}: the core cannot decode its ops: {error}"));
    }
    ops
}

fn fail_on(failures: Vec<String>, what: &str) {
    assert!(
        failures.is_empty(),
        "{what}:\n{}",
        failures
            .iter()
            .map(|f| format!("  {f}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn each_builder_creates_its_own_node_kind() {
    let report = behaviour_report();
    let schema = js_schema();
    let mut failures = Vec::new();
    for kind in names(&schema, "nodeKinds") {
        let ops = ops(&kind, &report["kinds"][&kind], &mut failures);
        let created = ops.iter().find_map(|op| op["CreateNode"]["kind"].as_str());
        if created != Some(kind.as_str()) {
            failures.push(format!("{kind}: the builder created {created:?}"));
        }
    }
    fail_on(failures, "builders that do not create their node kind");
}

#[test]
fn each_prop_method_sends_its_own_prop() {
    let report = behaviour_report();
    let schema = js_schema();
    let mut failures: Vec<String> = report["missing"]
        .as_array()
        .expect("missing")
        .iter()
        .map(|m| m.as_str().unwrap_or_default().to_string())
        .filter(|m| m.starts_with("prop "))
        .collect();
    for prop in names(&schema, "props") {
        let Some(sample) = report["props"].get(&prop) else {
            continue;
        };
        let set_props = |ops: &[Value]| -> Vec<String> {
            ops.iter()
                .filter(|op| op["SetProp"]["prop"].get(&prop).is_some())
                .map(|op| op["SetProp"]["prop"].to_string())
                .collect()
        };
        let base = set_props(ops(
            &format!("{prop} (base)"),
            &sample["base"],
            &mut failures,
        ));
        let with = set_props(ops(&prop, &sample["with"], &mut failures));
        if !with.iter().any(|p| !base.contains(p)) {
            failures.push(format!("{prop}: the method sent no new {prop} prop"));
        }
    }
    fail_on(failures, "prop methods that do not send their prop");
}

#[test]
fn each_handler_listens_for_its_own_event() {
    use aluminium_core::tree::EventMask;
    let report = behaviour_report();
    let schema = js_schema();
    let mut failures: Vec<String> = report["missing"]
        .as_array()
        .expect("missing")
        .iter()
        .map(|m| m.as_str().unwrap_or_default().to_string())
        .filter(|m| m.starts_with("node event "))
        .collect();
    for event in names(&schema, "nodeEvents") {
        let mask = match event.as_str() {
            "Clicked" => EventMask::CLICKED,
            "TextChanged" => EventMask::TEXT,
            "Submitted" => EventMask::SUBMITTED,
            "Toggled" => EventMask::TOGGLED,
            "ValueChanged" => EventMask::VALUE,
            "SelectionChanged" => EventMask::SELECTION,
            "HoverChanged" => EventMask::HOVER,
            "FocusChanged" => EventMask::FOCUS,
            "KeyDown" => EventMask::KEY_DOWN,
            "Pointer" => EventMask::POINTER,
            "AccessibilityAdjusted" => EventMask::VALUE,
            other => panic!("node event {other} has no mask here; add it"),
        };
        let Some(rendered) = report["events"].get(&event) else {
            continue;
        };
        let ops = ops(&event, rendered, &mut failures);
        let listens = ops
            .iter()
            .filter_map(|op| op["Listen"]["events"].as_u64())
            .any(|bits| bits as u32 & mask.0 != 0);
        if !listens {
            failures.push(format!("{event}: the handler does not listen for it"));
        }
    }
    fail_on(failures, "handlers that do not listen for their event");
}

#[test]
fn layout_only_views_refuse_handlers_and_visual_props() {
    let report = behaviour_report();
    let accepted = report["stacks"].as_array().expect("stacks");
    assert!(
        accepted.is_empty(),
        "accepted on a layout-only view: {accepted:?}"
    );
}
