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

/// A scratch directory of its own for each call. Tests run in parallel in
/// one process, so a directory named only by the process id would be shared:
/// one test could load a script another is still writing.
fn scratch_dir(what: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let call = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("aluminium-js-{what}-{}-{call}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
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
    // WS-2C2: set by `controls::field` on a themed text field's chrome, a
    // builder-layer composite, until the controls move below the seam.
    ("FieldChrome", "only the builder-layer field chrome sets it"),
    // Wave 6 (W6-A1, wire 16): the vocabulary lands before the TypeScript
    // builders, which W6-L2 adds; nothing carries these out until W6-A2.
    (
        "TableModel",
        "WS-8D2 (W6-L2): the Table builder (WAVE6.md §2.1, wire 16)",
    ),
    (
        "TableLook",
        "WS-8D2 (W6-L2): the Table builder (WAVE6.md §2.1, wire 16)",
    ),
    (
        "TableActivates",
        "WS-8D2 (W6-L2): the Table builder (WAVE6.md §2.1, wire 16)",
    ),
    (
        "DateValue",
        "WS-8D2 (W6-L2): the date picker builder (WAVE6.md §2.2, wire 16)",
    ),
    (
        "DateLimits",
        "WS-8D2 (W6-L2): the date picker builder (WAVE6.md §2.2, wire 16)",
    ),
    (
        "DateParts",
        "WS-8D2 (W6-L2): the date picker builder (WAVE6.md §2.2, wire 16)",
    ),
    (
        "DateStyle",
        "WS-8D2 (W6-L2): the date picker builder (WAVE6.md §2.2, wire 16)",
    ),
    (
        "WellColor",
        "WS-8D2 (W6-L2): the colour well builder (WAVE6.md §2.3, wire 16)",
    ),
    (
        "WellAlpha",
        "WS-8D2 (W6-L2): the colour well builder (WAVE6.md §2.3, wire 16)",
    ),
    (
        "WellUpdate",
        "WS-8D2 (W6-L2): the colour well builder (WAVE6.md §2.3, wire 16)",
    ),
    (
        "Gradient",
        "WS-8D2 (W6-L2): a shape gradient, with the Shape builder (WAVE6.md §2.3, wire 16)",
    ),
    (
        "AccessibilityRange",
        "WS-8D2 (W6-L2): adjustable surfaces (WAVE6.md §2.3, wire 16)",
    ),
    (
        "CellMetrics",
        "WS-8D2 (W6-L2): the CellGrid builder (WAVE6.md §2.4, wire 16)",
    ),
    (
        "CellInput",
        "WS-8D2 (W6-L2): the CellGrid builder (WAVE6.md §2.4, wire 16)",
    ),
    (
        "OptionAsMeta",
        "WS-8D2 (W6-L2): the CellGrid builder (WAVE6.md §2.4, wire 16)",
    ),
];

/// Props the package has a method for whose sample cannot be mounted,
/// because no ops node kind takes them: each is an expected failure with
/// an owner. The behaviour check still runs them through the core's
/// decoder; the mount is skipped.
const UNMOUNTABLE_PROPS: &[(&str, &str)] = &[
    // Shapes are not an ops node kind, and headless refuses these on a
    // Surface. Owner: WS-8 (a Shape node, or defer the methods).
    ("Path", "WS-8: no ops node kind takes a shape path"),
    ("Fill", "WS-8: no ops node kind takes a shape fill"),
    ("Stroke", "WS-8: no ops node kind takes a shape stroke"),
];

/// Node kinds and node events of the core that the package has no builder
/// or handler for yet: expected failures, each with an owner. The JS-side
/// checks run against the schema without them ([`js_schema`]), and the
/// coverage check fails when the package gains one (drop the entry) or the
/// core loses one (a stale entry).
const EXEMPT_KINDS: &[(&str, &str)] = &[
    (
        "Shape",
        "WS-8D2 (W6-L2): a Shape() builder (also unblocks Path, Fill, Stroke)",
    ),
    (
        "Composite",
        "ui: a component for each composite kind (tests/ui.rs)",
    ),
    // Wave 6 (W6-A1, wire 16): the vocabulary lands before the TypeScript
    // builders, which W6-L2 adds; nothing carries these out until W6-A2.
    (
        "CellGrid",
        "WS-8D2 (W6-L2): the CellGrid builder (WAVE6.md §2.5, wire 16)",
    ),
];
const EXEMPT_EVENTS: &[(&str, &str)] = &[
    ("Invoked", "ui: a handler of the components (tests/ui.rs)"),
    ("Selected", "ui: a handler of the components (tests/ui.rs)"),
    ("Activated", "ui: a handler of the components (tests/ui.rs)"),
    ("Dismissed", "ui: a handler of the components (tests/ui.rs)"),
    (
        "SplitChanged",
        "ui: a handler of the components (tests/ui.rs)",
    ),
    ("Navigated", "ui: a handler of the components (tests/ui.rs)"),
    (
        "TitleChanged",
        "ui: a handler of the components (tests/ui.rs)",
    ),
    ("Message", "ui: a handler of the components (tests/ui.rs)"),
    (
        "LoadFailed",
        "ui: a handler of the components (tests/ui.rs)",
    ),
    // Wave 6 (W6-A1, wire 16): the vocabulary lands before the TypeScript
    // builders, which W6-L2 adds; nothing carries these out until W6-A2.
    (
        "Pointer",
        "WS-8D2 (W6-L2): onPointer (WAVE6.md §2.5, wire 16)",
    ),
    (
        "DateChanged",
        "WS-8D2 (W6-L2): the date picker's handler (WAVE6.md §2.5, wire 16)",
    ),
    (
        "ColorChanged",
        "WS-8D2 (W6-L2): the colour well's handler (WAVE6.md §2.5, wire 16)",
    ),
    (
        "SortRequested",
        "WS-8D2 (W6-L2): the Table's handlers (WAVE6.md §2.5, wire 16)",
    ),
    (
        "ColumnsChanged",
        "WS-8D2 (W6-L2): the Table's handlers (WAVE6.md §2.5, wire 16)",
    ),
    (
        "CellsWanted",
        "WS-8D2 (W6-L2): hosted table cells (WAVE6.md §2.5, wire 16)",
    ),
    (
        "CellsReleased",
        "WS-8D2 (W6-L2): hosted table cells (WAVE6.md §2.5, wire 16)",
    ),
    (
        "CellInput",
        "WS-8D2 (W6-L2): the CellGrid's handlers (WAVE6.md §2.5, wire 16)",
    ),
    (
        "CellsResized",
        "WS-8D2 (W6-L2): the CellGrid's handlers (WAVE6.md §2.5, wire 16)",
    ),
    (
        "CellsCleared",
        "WS-8D2 (W6-L2): the CellGrid's handlers (wire 20)",
    ),
    (
        "AccessibilityAdjusted",
        "WS-8D2 (W6-L2): adjustable surfaces (wire 20)",
    ),
    ("RowMenuShown", "WS-8D2 (W6-L2): menus of rows (wire 20)"),
];

/// The JavaScript names each wave 6 exemption would get, by what it is:
/// the builder of a node kind, a view's prop method, or a view's event
/// handler (with the names a handler is likely to take). The exemptions
/// above expire by these, not by the package's `__coverage` table: the
/// test below fails as soon as the package exports, implements or
/// declares one, whether or not `__coverage` lists it.
const WAVE6_PENDING: &[(&str, &str, &[&str])] = &[
    ("kind", "Shape", &["Shape"]),
    ("kind", "CellGrid", &["CellGrid"]),
    ("prop", "TableModel", &["tableModel"]),
    ("prop", "TableLook", &["tableLook"]),
    ("prop", "TableActivates", &["tableActivates"]),
    ("prop", "DateValue", &["dateValue"]),
    ("prop", "DateLimits", &["dateLimits"]),
    ("prop", "DateParts", &["dateParts"]),
    ("prop", "DateStyle", &["dateStyle"]),
    ("prop", "WellColor", &["wellColor"]),
    ("prop", "WellAlpha", &["wellAlpha"]),
    ("prop", "WellUpdate", &["wellUpdate"]),
    ("prop", "Gradient", &["gradient"]),
    ("prop", "AccessibilityRange", &["accessibilityRange"]),
    ("prop", "CellMetrics", &["cellMetrics"]),
    ("prop", "CellInput", &["cellInput"]),
    ("prop", "OptionAsMeta", &["optionAsMeta"]),
    ("event", "Pointer", &["onPointer"]),
    ("event", "DateChanged", &["onDateChange", "onDateChanged"]),
    (
        "event",
        "ColorChanged",
        &["onColorChange", "onColorChanged"],
    ),
    ("event", "SortRequested", &["onSort", "onSortRequested"]),
    (
        "event",
        "ColumnsChanged",
        &["onColumnsChange", "onColumnsChanged"],
    ),
    ("event", "CellsWanted", &["onCellsWanted"]),
    ("event", "CellsReleased", &["onCellsReleased"]),
    ("event", "CellInput", &["onCellInput"]),
    (
        "event",
        "CellsResized",
        &["onCellsResize", "onCellsResized"],
    ),
    ("event", "CellsCleared", &["onCellsClear", "onCellsCleared"]),
    ("event", "AccessibilityAdjusted", &["onAdjust"]),
    ("event", "RowMenuShown", &["onRowMenu"]),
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

/// The unmountable prop names, as a JS array literal.
fn unmountable_js() -> String {
    serde_json::to_string(
        &UNMOUNTABLE_PROPS
            .iter()
            .map(|(p, _)| *p)
            .collect::<Vec<_>>(),
    )
    .expect("names")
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
    for (prop, reason) in UNMOUNTABLE_PROPS {
        assert!(
            props.iter().any(|p| p == prop),
            "stale unmountable entry {prop}"
        );
        assert!(reason.starts_with("WS-"), "{prop} needs an owner");
    }
    let schema = aluminium_capi::schema::schema();
    for (key, exempt) in [("nodeKinds", EXEMPT_KINDS), ("nodeEvents", EXEMPT_EVENTS)] {
        let present = names(&schema, key);
        for (name, reason) in exempt {
            assert!(present.iter().any(|p| p == name), "stale exemption {name}");
            assert!(
                reason.starts_with("WS-") || reason.starts_with("ui"),
                "{name} needs an owner"
            );
        }
    }
}

/// Every wave 6 exemption has its JavaScript names above, and none of them
/// exists in the package yet: not exported, not a view method, not a
/// component of `ui` or a prop or handler of one, not declared in
/// `index.d.ts` or `ui.d.ts`. When W6-L2 adds one, this fails and names the
/// exemption to drop, with or without a `__coverage` entry.
#[test]
fn a_wave6_exemption_expires_when_the_package_gains_its_name() {
    let wave6 = |reason: &str| reason.starts_with("WS-8D2 (W6-L2)");
    for (what, table) in [
        ("kind", EXEMPT_KINDS),
        ("prop", EXEMPT_PROPS),
        ("event", EXEMPT_EVENTS),
    ] {
        for (name, reason) in table.iter().filter(|(_, r)| wave6(r)) {
            assert!(
                WAVE6_PENDING.iter().any(|(w, n, _)| *w == what && n == name),
                "{what} {name}: a wave 6 exemption needs its JavaScript names in WAVE6_PENDING ({reason})"
            );
        }
    }
    let candidates: Vec<&str> = WAVE6_PENDING
        .iter()
        .flat_map(|(_, _, names)| names.iter().copied())
        .collect();
    let dir = scratch_dir("pending");
    let path = dir.join("pending.ts");
    let source = format!(
        r#"
import * as alu from 'aluminium';
import {{ Text, run }} from 'aluminium';
const names: string[] = {names};
const proto: any = (alu as any).__coverage.viewPrototype;
const ui = (alu as any).ui;
const props = new Set((alu as any).__coverage.componentNames());
const present = names.filter(n =>
  (alu as any)[n] !== undefined || proto[n] !== undefined || ui[n] !== undefined || props.has(n));
run({{ title: 'pending' }}, () => Text(JSON.stringify(present)));
"#,
        names = serde_json::to_string(&candidates).expect("names")
    );
    std::fs::write(&path, source).expect("write pending.ts");
    let script = aluminium_js::load_app(&path).expect("load pending.ts");
    let aluminium_js::ScriptApp { app, errors, .. } = script;
    let ui = app.headless();
    assert!(errors.is_empty(), "{:?}", errors.messages());
    let text = ui
        .texts()
        .into_iter()
        .find(|t| t.starts_with('['))
        .expect("the report");
    let present: Vec<String> = serde_json::from_str(&text).expect("report JSON");
    // The components' declarations too: a prop or handler there is a member.
    let dts = package_file("index.d.ts") + &package_file("ui.d.ts");
    let declared = |js: &str| {
        dts.contains(&format!("  {js}?: "))
            || dts.contains(&format!("  {js}: "))
            || dts.contains(&format!("export function {js}("))
            || dts.contains(&format!("export function {js}<"))
            || dts.lines().any(|line| {
                let line = line.trim_start();
                line.starts_with(&format!("{js}(")) || line.starts_with(&format!("{js}<"))
            })
    };
    let mut gained = Vec::new();
    for (what, name, names) in WAVE6_PENDING {
        for js in *names {
            if present.iter().any(|p| p == js) {
                gained.push(format!(
                    "{what} {name}: the package has {js}; drop the exemption"
                ));
            } else if declared(js) {
                gained.push(format!(
                    "{what} {name}: index.d.ts declares {js}; drop the exemption"
                ));
            }
        }
    }
    assert!(gained.is_empty(), "{}", gained.join("\n"));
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
const unmountable: string[] = UNMOUNTABLE;

// Builder arguments by builder name (none when absent).
const ARGS: Record<string, unknown[]> = {
  Text: ['a'], Button: ['b'], Checkbox: ['c'], Slider: [0, 10], Image: ['a.png'],
  Select: [['a', 'b']], RadioGroup: [['a', 'b']], NumberInput: [0, 10],
  Scroll: [alu.Column()],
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
  Path: ['Surface', [{ view_box: { width: 1, height: 1 }, commands: [{ MoveTo: { x: 0, y: 0 } }], fill_rule: 'NonZero' }]],
  Fill: ['Surface', ['#ff0000']],
  Stroke: ['Surface', [{ color: '#000000', width: 1 }]],
  FontWeight: ['Text', [600]],
  LineHeight: ['Text', [1.5]],
  AccessibilitySelected: ['Button', [true]],
  AccessibilityRequired: ['TextInput', [true]],
  Borderless: ['TextInput', [true]],
  ScrollBars: ['Scroll', ['classic']],
  Figures: ['Text', ['tabular']],
};
// Handler hosts by node event.
const EVENTS: Record<string, string> = {
  Clicked: 'Button', TextChanged: 'TextInput', Submitted: 'TextInput', Toggled: 'Checkbox',
  ValueChanged: 'Slider', SelectionChanged: 'Select', HoverChanged: 'Surface',
  FocusChanged: 'TextInput', KeyDown: 'Surface',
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
  if (!unmountable.includes(prop)) {
    mounts.push([`prop ${prop}`, () => build(sample[0])[method](...sample[1])]);
  }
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
            .replace("EXEMPT", &exempt_js())
            .replace("UNMOUNTABLE", &unmountable_js()),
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
