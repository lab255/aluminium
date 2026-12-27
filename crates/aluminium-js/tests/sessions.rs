//! The scripted sessions of `packages/aluminium-ts/test/sessions`, on
//! QuickJS. `scripted-sessions.mjs` there plays the same files on Node and
//! Bun and says what a step is.

use aluminium_capi::driver::command;
use aluminium_js::{load_app, ScriptApp, ScriptUi};
use serde_json::{json, Value};
use std::path::PathBuf;

fn session(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/aluminium-ts/test/sessions")
        .join(file)
}

fn act(ui: &mut ScriptUi, step: &Value) -> Result<Value, String> {
    let result = command(ui.driver(), step);
    if step["queued"] != true {
        ui.settle();
    }
    result
}

fn check(ui: &mut ScriptUi, step: &Value) {
    let texts: Vec<String> = ui.texts();
    match step["check"].as_str().expect("a check") {
        "alerts" => {
            let mut alerts = act(ui, &json!({ "cmd": "alerts" })).expect("alerts");
            for alert in alerts.as_array_mut().expect("a list") {
                alert.as_object_mut().expect("an alert").remove("message");
            }
            assert_eq!(alerts, step["is"]);
        }
        "text" => {
            let text = step["is"].as_str().expect("a text");
            assert!(texts.iter().any(|t| t == text), "no {text:?} in {texts:?}");
        }
        "count" => {
            let of = step["of"].as_str().expect("a text");
            let count = texts.iter().filter(|t| t.contains(of)).count();
            assert_eq!(json!(count), step["is"], "{texts:?}");
        }
        other => panic!("unknown check {other}"),
    }
}

/// `value`, cut down to the fields `is` names.
fn named(value: Value, is: &Value) -> Value {
    match (value, is) {
        (Value::Object(mut fields), Value::Object(is)) => {
            let named = is.iter().map(|(name, is)| {
                let value = fields.remove(name).unwrap_or(Value::Null);
                (name.clone(), named(value, is))
            });
            Value::Object(named.collect())
        }
        (Value::Array(values), Value::Array(is)) => {
            let values = values.into_iter().enumerate();
            values
                .map(|(i, v)| named(v, is.get(i).unwrap_or(&Value::Null)))
                .collect()
        }
        (value, _) => value,
    }
}

fn play(name: &str) {
    let ScriptApp { app, errors, .. } = load_app(&session(&format!("{name}.ts"))).expect("load");
    let mut ui = app.headless();
    let script = std::fs::read_to_string(session(&format!("{name}.json"))).expect("the script");
    let script: Value = serde_json::from_str(&script).expect("JSON");
    for part in script.as_array().expect("parts") {
        println!("{}", part["name"]);
        for step in part["do"].as_array().expect("steps") {
            if step.get("check").is_some() {
                check(&mut ui, step);
                continue;
            }
            let result = act(&mut ui, step);
            assert_eq!(
                result.is_err(),
                step["refused"] == true,
                "{step}: {result:?}, {:?}",
                errors.messages()
            );
            if let (Ok(result), Some(is)) = (result, step.get("is")) {
                assert_eq!(named(result.clone(), is), *is, "{step}: {result}");
            }
        }
    }
    assert!(errors.is_empty(), "{:?}", errors.messages());
}

#[test]
fn alerts() {
    play("alerts");
}

#[test]
fn commands() {
    play("commands");
}

#[test]
fn rows() {
    play("rows");
}

#[test]
fn cells() {
    play("cells");
}

#[test]
fn lists() {
    play("lists");
}

#[test]
fn races() {
    play("races");
}

/// `keep` binds once, at the start, and never lets go.
#[test]
fn kept() {
    play("kept");
}

#[test]
fn inputs() {
    play("inputs");
}

/// What the app did not change keeps its widget.
#[test]
fn stable() {
    play("stable");
}

#[test]
fn an_alert_is_answered_when_the_app_quits() {
    let ScriptApp { app, errors, .. } = load_app(&session("alert-quit.ts")).expect("load");
    let mut ui = app.headless();
    ui.click("Ask");
    assert!(errors.is_empty(), "{:?}", errors.messages());
    ui.request_quit();
    assert!(ui.is_quit());
    let messages = errors.messages();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("answered null"), "{messages:?}");
}
