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
    ui.settle();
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

#[test]
fn alerts() {
    let ScriptApp { app, errors, .. } = load_app(&session("alerts.ts")).expect("load");
    let mut ui = app.headless();
    let script = std::fs::read_to_string(session("alerts.json")).expect("the script");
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
                "{step}: {result:?}"
            );
        }
    }
    assert!(errors.is_empty(), "{:?}", errors.messages());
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
