//! Parity between the core's vocabulary and the JavaScript package.
//!
//! The core exports its schema (`aluminium_capi::schema`): every node
//! kind, prop and node event an ops client can use. These tests enumerate
//! it and fail when the `aluminium` package has no builder, method or
//! handler for one, when the package's own runtime does not export it, or
//! when `index.d.ts` does not declare it, so the JS API cannot silently
//! fall behind the Rust one.

use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn package_file(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/aluminium-ts")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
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
    let schema = aluminium_capi::schema::schema();
    let dir: PathBuf =
        std::env::temp_dir().join(format!("aluminium-js-parity-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let path = dir.join("parity.ts");
    let source = format!(
        r#"
import * as alu from 'aluminium';
import {{ Text, run }} from 'aluminium';

// Exported by the core for this test run, not taken from the package.
const schema: any = {schema};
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
methods(coverage.props, 'prop', schema.props);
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
"#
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
    let schema = aluminium_capi::schema::schema();
    let builders = report["covered"]["builders"].as_array().expect("builders");
    let methods = report["covered"]["methods"].as_array().expect("methods");
    assert_eq!(builders.len(), names(&schema, "nodeKinds").len());
    assert_eq!(
        methods.len(),
        names(&schema, "props").len() + names(&schema, "nodeEvents").len()
    );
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
