//! The scripted sessions of `packages/aluminium-ts/test/sessions`, on
//! QuickJS. `scripted-sessions.mjs` there plays the same files on Node and
//! Bun and says what a step is.

use aluminium_capi::driver::command;
use aluminium_js::{load_app, ScriptApp, ScriptUi};
use serde_json::{json, Value};
use std::path::PathBuf;

#[path = "sessions/mixed.rs"]
mod mixed;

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
        "fields" => {
            let dump = act(ui, &json!({ "cmd": "dump" })).expect("a dump");
            let widgets = dump["widgets"].as_array().expect("widgets").iter();
            let fields = widgets.filter(|w| w["kind"] == "TextInput" && w["a11yLabel"] != "State");
            let fields: Vec<(String, Value)> = fields
                .map(|w| {
                    let name = w["a11yLabel"].as_str().expect("a name");
                    (name.to_string(), w["text"].clone())
                })
                .collect();
            let shown: serde_json::Map<_, _> = fields.iter().cloned().collect();
            assert_eq!(Value::Object(shown), step["is"]);
            for (label, _) in fields.iter().filter(|(_, text)| text == "") {
                let mark = format!("{}.{label}", step["mark"].as_str().expect("a mark"));
                let step = json!({ "cmd": "type", "label": label, "text": mark });
                act(ui, &step).expect("typed");
            }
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
    assert!(play_with(name, name).is_empty());
}

/// Play `name`.json against `app`.ts: the errors that the app reported.
fn play_with(name: &str, app: &str) -> Vec<String> {
    let ScriptApp { app, errors, .. } = load_app(&session(&format!("{app}.ts"))).expect("load");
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
    let reported = errors.messages();
    println!("{reported:?}");
    reported
}

/// The same random changes of a form or a list, made with the core's own
/// builders and with the package, keep the same fields: the script has what
/// is in each field of the builders' app.
#[test]
fn mixed() {
    let script = mixed::script();
    let path = session("mixed.json");
    if std::env::var_os("ALUMINIUM_BLESS").is_some() {
        std::fs::write(&path, &script).expect("write the script");
    }
    let committed = std::fs::read_to_string(&path).expect("the script");
    // As values: the order of an object's fields goes by serde_json's features.
    let value = |script: &str| serde_json::from_str::<Value>(script).expect("JSON");
    assert!(
        value(&committed) == value(&script),
        "mixed.json is not what the core's builders do: look at what changed, then run \
         ALUMINIUM_BLESS=1 cargo test -p aluminium-js --test sessions mixed"
    );
    play("mixed");
}

// `late.json` is not here: this engine runs on the UI thread and hears of what
// the user did before they can do more, so no event of its is late.

/// The core refuses a batch in the middle of a switch: what it still shows is
/// for nothing, and the next one shows and reaches the same rows.
#[test]
fn rejected() {
    let reported = play_with("rejected", "rejected");
    assert_eq!(reported.len(), 3, "{reported:?}");
}

/// The core refuses an op at every place of a batch, and in every other turn
/// one of the repair as well: the turn is shown whole, at once.
#[test]
fn refusals() {
    let reported = play_with("refusals", "refusals");
    assert_eq!(reported.len(), 18, "{reported:?}");
}

/// Each refusal comes with a toast or a font in the turn, which the core has in
/// a batch of its own; it cannot read the font either.
#[test]
fn turned() {
    let reported = play_with("turned", "rejected");
    assert_eq!(reported.len(), 9, "{reported:?}");
}

/// A menu's commands and an editor in a row are of the account they were made
/// for, also where the core or the app fails in the middle of a switch.
#[test]
fn owned() {
    let reported = play_with("owned", "owned");
    assert_eq!(reported.len(), 7, "{reported:?}");
}

/// What is one record's and could pass for another's.
#[test]
fn mixups() {
    let reported = play_with("mixups", "mixups");
    assert_eq!(reported.len(), 4, "{reported:?}");
}

/// Rows that cannot be shown are never the ones of another account.
#[test]
fn broken() {
    let reported = play_with("broken", "broken");
    assert_eq!(reported.len(), 22, "{reported:?}");
}

/// The core takes every kind wherever a view may be.
#[test]
fn placed() {
    play("placed");
}

/// What the user began for one account ends there, and what they type stays
/// where the app only draws the same rows again.
#[test]
fn drafts() {
    play("drafts");
}

/// What changed while the sidebar was closed is there when it opens again.
#[test]
fn closed() {
    play("closed");
}

/// The package's name on npm and the short one are the same modules.
#[test]
fn names() {
    play("names");
}

/// What the app changes in what it declared is what runs and is shown.
#[test]
fn inplace() {
    play("inplace");
}

/// Rows follow their signals after their list was made anew.
#[test]
fn followed() {
    play("followed");
}

#[test]
fn keyed() {
    play("keyed");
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
