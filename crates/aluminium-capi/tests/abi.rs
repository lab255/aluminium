//! The C ABI end to end, called the way a foreign host calls it: apps,
//! op batches in both formats, the event callback, handles from other
//! threads, the thread rule, errors and the headless run.

use aluminium_capi::*;
use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::tree::{wire, AppEvent, NodeEventKind, NodeId, Op};
use std::ffi::{c_void, CStr};
use std::sync::Mutex;

fn last_error() -> String {
    // SAFETY: sizing call, then a buffer of that size plus the NUL.
    let len = unsafe { alu_last_error(std::ptr::null_mut(), 0) };
    let mut buf = vec![0u8; len + 1];
    unsafe { alu_last_error(buf.as_mut_ptr().cast(), buf.len()) };
    String::from_utf8(buf[..len].to_vec()).unwrap()
}

fn new_app(format: u32) -> *mut AluApp {
    let mut app = std::ptr::null_mut();
    // SAFETY: `app` is a valid out pointer.
    assert_eq!(unsafe { alu_app_new(format, &mut app) }, AluStatus::Ok);
    assert!(!app.is_null());
    app
}

fn apply(app: *mut AluApp, bytes: &[u8]) -> AluStatus {
    // SAFETY: a live app; `bytes` is a valid slice.
    unsafe { alu_app_apply(app, bytes.as_ptr(), bytes.len()) }
}

const COUNTER: &str = r#"[
  {"CreateNode":{"id":1,"kind":"Column"}},
  {"CreateNode":{"id":2,"kind":"Label"}},
  {"SetProp":{"id":2,"prop":{"Text":"count 0"}}},
  {"CreateNode":{"id":3,"kind":"Button"}},
  {"SetProp":{"id":3,"prop":{"Text":"+1"}}},
  {"Listen":{"id":3,"events":1}},
  {"InsertChild":{"parent":1,"child":2,"before":null}},
  {"InsertChild":{"parent":1,"child":3,"before":null}},
  {"OpenWindow":{"window":1,"options":{"title":"Counter","width":320.0,"height":200.0,
    "min_width":100.0,"min_height":100.0,"titlebar_transparent":false,
    "background":"Default","movable_by_background":false,"appearance":"System"},"root":1}}
]"#;

#[test]
fn version_protocol_and_schema() {
    assert_eq!(
        alu_protocol_version(),
        aluminium_core::tree::PROTOCOL_VERSION
    );
    // SAFETY: a static NUL-terminated string.
    let version = unsafe { CStr::from_ptr(alu_version()) };
    assert_eq!(version.to_str().unwrap(), env!("CARGO_PKG_VERSION"));

    let (mut ptr, mut len) = (std::ptr::null(), 0usize);
    // SAFETY: valid out pointers.
    assert_eq!(unsafe { alu_schema(&mut ptr, &mut len) }, AluStatus::Ok);
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    let schema: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    assert_eq!(schema["protocolVersion"], alu_protocol_version());
    assert_eq!(schema["nodeKinds"][3], "Label");
    // The same buffer every time: it lives for the process.
    let (mut again, mut again_len) = (std::ptr::null(), 0usize);
    unsafe { alu_schema(&mut again, &mut again_len) };
    assert_eq!((again, again_len), (ptr, len));
}

/// What the event callback heard, decoded from JSON.
static HEARD: Mutex<Vec<serde_json::Value>> = Mutex::new(Vec::new());

/// An event callback that records events and answers a click on the
/// button with a label update, through `alu_app_apply` (which, inside the
/// callback, posts instead of re-entering the core).
unsafe extern "C" fn on_events(user_data: *mut c_void, bytes: *const u8, len: usize) {
    let app = user_data.cast::<AluApp>();
    let events: Vec<serde_json::Value> =
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(bytes, len) }).unwrap();
    for event in &events {
        if event["Node"]["kind"] == "Clicked" {
            let answer = r#"[{"SetProp":{"id":2,"prop":{"Text":"count 1"}}}]"#;
            assert_eq!(apply(app, answer.as_bytes()), AluStatus::Ok);
        }
    }
    HEARD.lock().unwrap().extend(events);
}

#[test]
fn a_json_client_builds_the_counter_and_answers_its_click() {
    let app = new_app(ALU_FORMAT_JSON);
    // SAFETY: a live app; the callback and user data outlive it.
    let status = unsafe { alu_app_set_event_callback(app, Some(on_events), app.cast()) };
    assert_eq!(status, AluStatus::Ok);
    assert_eq!(apply(app, COUNTER.as_bytes()), AluStatus::Ok);

    // Drive the prepared core with the headless reference backend.
    // SAFETY: a live app.
    let core = unsafe { &*app }.core().clone();
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    assert!(ui.has_text("count 0"));
    ui.click("+1");
    // The answer was posted from the callback; the next drain applies it.
    assert!(ui.core().has_posted_work());
    ui.flush();
    assert!(ui.has_text("count 1"), "texts: {:?}", ui.texts());
    let heard = HEARD.lock().unwrap();
    assert!(heard
        .iter()
        .any(|e| e["Node"]["id"] == 3 && e["Node"]["kind"] == "Clicked"));
    drop(heard);
    drop(ui);
    // SAFETY: a live app, freed once.
    assert_eq!(unsafe { alu_app_free(app) }, AluStatus::Ok);
}

#[test]
fn a_wire_client_speaks_the_binary_encoding() {
    let app = new_app(ALU_FORMAT_WIRE);
    let ops: Vec<Op> = serde_json::from_str(COUNTER).unwrap();
    assert_eq!(apply(app, &wire::encode(&ops).unwrap()), AluStatus::Ok);
    static WIRE_HEARD: Mutex<Vec<AppEvent>> = Mutex::new(Vec::new());
    unsafe extern "C" fn record(_: *mut c_void, bytes: *const u8, len: usize) {
        let bytes = unsafe { std::slice::from_raw_parts(bytes, len) };
        let events: Vec<AppEvent> = wire::decode(bytes).unwrap();
        WIRE_HEARD.lock().unwrap().extend(events);
    }
    // SAFETY: a live app.
    unsafe { alu_app_set_event_callback(app, Some(record), std::ptr::null_mut()) };
    let core = unsafe { &*app }.core().clone();
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    ui.click("+1");
    assert!(WIRE_HEARD.lock().unwrap().iter().any(|e| matches!(
        e,
        AppEvent::Node {
            id: NodeId(3),
            kind: NodeEventKind::Clicked,
            ..
        }
    )));
    drop(ui);
    unsafe { alu_app_free(app) };
}

#[test]
fn bad_batches_are_reported_not_applied() {
    let app = new_app(ALU_FORMAT_JSON);
    assert_eq!(apply(app, b"[{\"Nope\":{}}]"), AluStatus::Decode);
    assert!(
        last_error().starts_with("invalid op batch JSON"),
        "{}",
        last_error()
    );
    // An op error stops the batch at the failing op.
    let batch = r#"[{"CreateNode":{"id":1,"kind":"Label"}},{"RemoveNode":{"id":9}},
                    {"CreateNode":{"id":2,"kind":"Label"}}]"#;
    assert_eq!(apply(app, batch.as_bytes()), AluStatus::Op);
    assert_eq!(last_error(), "no node NodeId(9)");
    assert_eq!(
        apply(app, br#"[{"RemoveNode":{"id":2}}]"#),
        AluStatus::Op,
        "ops after the failing one were not applied"
    );
    unsafe { alu_app_free(app) };

    // Wire bytes of another protocol version.
    let app = new_app(ALU_FORMAT_WIRE);
    assert_eq!(apply(app, &[99, 0]), AluStatus::Decode);
    assert!(
        last_error().contains("protocol version 99"),
        "{}",
        last_error()
    );
    unsafe { alu_app_free(app) };
}

#[test]
fn bad_arguments_are_reported() {
    let mut app = std::ptr::null_mut();
    // SAFETY: valid out pointer.
    assert_eq!(
        unsafe { alu_app_new(7, &mut app) },
        AluStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { alu_app_new(0, std::ptr::null_mut()) },
        AluStatus::NullPointer
    );
    assert_eq!(apply(std::ptr::null_mut(), b"[]"), AluStatus::NullPointer);
    let app = new_app(ALU_FORMAT_JSON);
    assert_eq!(
        unsafe { alu_app_apply(app, std::ptr::null(), 3) },
        AluStatus::NullPointer
    );
    assert_eq!(
        unsafe { alu_app_apply(app, std::ptr::null(), 0) },
        AluStatus::Decode
    );
    assert_eq!(unsafe { alu_app_run(app, 42) }, AluStatus::InvalidArgument);
    // The app was taken (and freed) by the failed run.
    assert_eq!(unsafe { alu_app_free(std::ptr::null_mut()) }, AluStatus::Ok);
    assert_eq!(
        unsafe { alu_handle_free(std::ptr::null_mut()) },
        AluStatus::Ok
    );
    assert!(!unsafe { alu_handle_is_open(std::ptr::null()) });
}

#[test]
fn an_app_is_used_only_on_its_own_thread() {
    let app = new_app(ALU_FORMAT_JSON);
    let address = app as usize;
    let status = std::thread::spawn(move || {
        let status = apply(address as *mut AluApp, b"[]");
        (status, last_error())
    })
    .join()
    .unwrap();
    assert_eq!(status.0, AluStatus::WrongThread);
    assert!(status.1.contains("AluHandle"), "{}", status.1);
    unsafe { alu_app_free(app) };
}

#[test]
fn a_handle_posts_from_another_thread_until_the_app_is_gone() {
    let app = new_app(ALU_FORMAT_JSON);
    assert_eq!(apply(app, COUNTER.as_bytes()), AluStatus::Ok);
    let mut handle = std::ptr::null_mut();
    // SAFETY: a live app; valid out pointer.
    assert_eq!(unsafe { alu_app_handle(app, &mut handle) }, AluStatus::Ok);
    let core = unsafe { &*app }.core().clone();
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);

    let address = handle as usize;
    std::thread::spawn(move || {
        let handle = address as *const AluHandle;
        let batch = br#"[{"SetProp":{"id":2,"prop":{"Text":"from a worker"}}}]"#;
        // SAFETY: the handle is live and thread-safe.
        assert!(unsafe { alu_handle_is_open(handle) });
        assert_eq!(
            unsafe { alu_handle_post(handle, batch.as_ptr(), batch.len()) },
            AluStatus::Ok
        );
        assert_eq!(
            unsafe { alu_handle_post(handle, b"x".as_ptr(), 1) },
            AluStatus::Decode
        );
    })
    .join()
    .unwrap();
    ui.flush();
    assert!(ui.has_text("from a worker"));

    drop(ui);
    unsafe { alu_app_free(app) };
    // The handle outlives the app: posts are refused.
    assert!(!unsafe { alu_handle_is_open(handle) });
    assert_eq!(
        unsafe { alu_handle_post(handle, b"[]".as_ptr(), 2) },
        AluStatus::Closed
    );
    unsafe { alu_handle_free(handle) };
}

#[test]
fn a_headless_run_shows_the_first_batch_and_returns() {
    let app = new_app(ALU_FORMAT_JSON);
    assert_eq!(apply(app, COUNTER.as_bytes()), AluStatus::Ok);
    let mut caps = [0u8; 4096];
    let mut len = 0;
    // SAFETY: a live app; a valid buffer.
    let status =
        unsafe { alu_app_capabilities(app, caps.as_mut_ptr().cast(), caps.len(), &mut len) };
    assert_eq!(status, AluStatus::Ok);
    let caps: serde_json::Value = serde_json::from_slice(&caps[..len]).unwrap();
    assert_eq!(
        caps["menu_bar"], false,
        "nothing is claimed before a backend runs"
    );
    // SAFETY: a live app, taken by the run.
    assert_eq!(
        unsafe { alu_app_run(app, ALU_BACKEND_HEADLESS) },
        AluStatus::Ok
    );
}

#[test]
fn a_windowless_app_runs_headless() {
    let app = new_app(ALU_FORMAT_JSON);
    // SAFETY: a live app, taken by the run.
    assert_eq!(
        unsafe { alu_app_run(app, ALU_BACKEND_HEADLESS) },
        AluStatus::Ok
    );
}
