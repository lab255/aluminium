//! Event batches always encode: a path that is not valid Unicode crosses
//! as a `NativePath`, and an event that still cannot be encoded arrives as
//! an `Undeliverable` without costing the rest of its batch.

use aluminium_capi::{encode_events, ALU_FORMAT_JSON, ALU_FORMAT_WIRE};
use aluminium_core::tree::{wire, AppEvent, NativePath};
use std::path::PathBuf;

fn odd_path() -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/sample-\xff.txt"))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_wide(&[
            0x43, 0x3a, 0x5c, 0xd800, 0x2e, 0x74,
        ]))
    }
}

fn batch() -> Vec<AppEvent> {
    vec![
        AppEvent::FileDialog {
            id: 7,
            paths: vec![PathBuf::from("/tmp/a.txt"), odd_path()],
        },
        AppEvent::Timer { id: 3 },
    ]
}

#[test]
fn a_path_that_is_not_unicode_encodes_in_json() {
    let json: serde_json::Value =
        serde_json::from_slice(&encode_events(ALU_FORMAT_JSON, &batch())).unwrap();
    let paths = &json[0]["FileDialog"]["paths"];
    assert_eq!(paths[0], serde_json::json!({ "Utf8": "/tmp/a.txt" }));
    #[cfg(unix)]
    assert_eq!(
        paths[1],
        serde_json::json!({ "Unix": b"/tmp/sample-\xff.txt".to_vec() })
    );
    #[cfg(windows)]
    assert_eq!(
        paths[1],
        serde_json::json!({ "Windows": [0x43, 0x3a, 0x5c, 0xd800, 0x2e, 0x74] })
    );
    // The rest of the batch is there.
    assert_eq!(json[1], serde_json::json!({ "Timer": { "id": 3 } }));
}

#[test]
fn a_path_that_is_not_unicode_round_trips_on_the_wire() {
    let bytes = encode_events(ALU_FORMAT_WIRE, &batch());
    let back: Vec<AppEvent> = wire::decode(&bytes).unwrap();
    assert_eq!(back, batch());
}

#[test]
fn native_paths_are_tagged_on_the_wire() {
    // Pinned so a binding's decoder can rely on them: Utf8 = 0, Unix = 1,
    // Windows = 2, each a postcard string, byte buffer or u16 sequence.
    let bytes = wire::encode(&vec![
        NativePath::Utf8("a".into()),
        NativePath::Unix(vec![0x61, 0xff]),
        NativePath::Windows(vec![0x61, 0xd800]),
    ])
    .unwrap();
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, "1f030001610102 61ff02026180b003".replace(' ', ""));
}

/// A client that writes JSON says nothing of the grow factor by leaving it out,
/// or with `null`; 0 is said.
#[test]
fn a_grow_factor_left_out_of_the_json_is_not_0() {
    use aluminium_core::Style;
    use serde_json::{json, Value};
    let unsaid = serde_json::to_value(Style::default()).unwrap();
    assert_eq!(unsaid["flex_grow"], Value::Null);
    let mut style = unsaid.clone();
    style.as_object_mut().unwrap().remove("flex_grow");
    let there: Style = serde_json::from_value(style.clone()).unwrap();
    assert_eq!(serde_json::to_value(there).unwrap(), unsaid);
    style["flex_grow"] = json!(0.0);
    let there: Style = serde_json::from_value(style.clone()).unwrap();
    assert_eq!(serde_json::to_value(there).unwrap(), style);
}
