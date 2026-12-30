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

fn handle_of(app: *mut AluApp) -> *mut AluHandle {
    let mut handle = std::ptr::null_mut();
    // SAFETY: a live app; a valid out pointer.
    assert_eq!(unsafe { alu_app_handle(app, &mut handle) }, AluStatus::Ok);
    handle
}

fn handle_apply(handle: *const AluHandle, bytes: &[u8]) -> AluStatus {
    // SAFETY: a live handle; `bytes` is a valid slice.
    unsafe { alu_handle_apply(handle, bytes.as_ptr(), bytes.len()) }
}

/// An event callback that records events and answers a click on the
/// button with a label update, through the app's handle (the callback
/// contract: inside it the batch is deferred to the next drain).
unsafe extern "C" fn on_events(user_data: *mut c_void, bytes: *const u8, len: usize) {
    let handle = user_data.cast::<AluHandle>();
    let events: Vec<serde_json::Value> =
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(bytes, len) }).unwrap();
    for event in &events {
        if event["Node"]["kind"] == "Clicked" {
            let answer = r#"[{"SetProp":{"id":2,"prop":{"Text":"count 1"}}}]"#;
            assert_eq!(handle_apply(handle, answer.as_bytes()), AluStatus::Ok);
        }
    }
    HEARD.lock().unwrap().extend(events);
}

#[test]
fn a_json_client_builds_the_counter_and_answers_its_click() {
    let app = new_app(ALU_FORMAT_JSON);
    let handle = handle_of(app);
    // SAFETY: a live app; the callback and user data outlive it.
    let status = unsafe { alu_app_set_event_callback(app, Some(on_events), handle.cast()) };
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
    unsafe { alu_handle_free(handle) };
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

/// Of a batch with a name only the op is lost that is refused, or that nobody
/// can decode, and the client hears which it was. One whose outer form is
/// broken changes nothing.
#[test]
fn a_named_batch_loses_only_the_refused_op() {
    static HEARD: Mutex<Vec<serde_json::Value>> = Mutex::new(Vec::new());
    unsafe extern "C" fn record(_: *mut c_void, bytes: *const u8, len: usize) {
        let bytes = unsafe { std::slice::from_raw_parts(bytes, len) };
        let events: Vec<serde_json::Value> = serde_json::from_slice(bytes).unwrap();
        HEARD.lock().unwrap().extend(events);
    }
    fn named(number: u64, ops: &str) -> Vec<u8> {
        let head = serde_json::json!({ "Batch": { "id": { "generation": 1, "number": number } } });
        format!("[{head},{}", ops.trim_start().strip_prefix('[').unwrap()).into_bytes()
    }
    let app = new_app(ALU_FORMAT_JSON);
    // SAFETY: a live app.
    unsafe { alu_app_set_event_callback(app, Some(record), std::ptr::null_mut()) };
    assert_eq!(apply(app, &named(1, COUNTER)), AluStatus::Ok);
    let core = unsafe { &*app }.core().clone();
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);

    let text = |n: u32| format!(r#"{{"SetProp":{{"id":2,"prop":{{"Text":"count {n}"}}}}}}"#);
    let wrong = [
        r#"{"RemoveNode":{"id":9}}"#,
        r#"{"SetProp":{"id":2,"prop":{"Text":7}}}"#,
        r#"{"Nope":{}}"#,
    ];
    let [refused, unreadable, unknown] = wrong;
    let batch = format!("[{refused},{unreadable},{unknown},{}]", text(2));
    assert_eq!(apply(app, &named(2, &batch)), AluStatus::Ok);
    ui.flush();
    assert!(ui.has_text("count 2"), "texts: {:?}", ui.texts());
    // Broken outside, after an op that is good.
    let broken = format!("[{},", text(3));
    assert_eq!(apply(app, &named(3, &broken)), AluStatus::Decode);
    ui.flush();
    assert!(ui.has_text("count 2"), "texts: {:?}", ui.texts());
    // A batch that is refused whole is an error of the call too.
    let old = format!("[{}]", text(4));
    assert_eq!(apply(app, &named(2, &old)), AluStatus::Op);
    ui.flush();
    assert!(ui.has_text("count 2"), "texts: {:?}", ui.texts());

    let heard = HEARD.lock().unwrap();
    let refusals: Vec<_> = heard.iter().filter_map(|e| e.get("Rejected")).collect();
    let about: Vec<_> = refusals
        .iter()
        .map(|r| {
            (
                r["batch"]["number"].as_u64(),
                r["op"].as_u64(),
                r["node"].as_u64(),
            )
        })
        .collect();
    let want = [
        (Some(2), Some(1), Some(9)),
        (Some(2), Some(2), Some(2)),
        (Some(2), Some(3), None),
        (Some(2), Some(0), None),
    ];
    assert_eq!(about, want);
    assert_eq!(
        refusals[0]["error"],
        serde_json::json!({ "UnknownNode": 9 })
    );
    assert!(refusals[1]["error"].get("Unreadable").is_some());
    drop(heard);
    drop(ui);
    // SAFETY: a live app, freed once.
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

/// What a callback saw while its app ran on a backend.
#[derive(Default, Debug)]
struct RunProbe {
    handle: usize,
    other_app: usize,
    other_handle: usize,
    calls: usize,
    statuses: Vec<(&'static str, AluStatus)>,
    capabilities: Option<serde_json::Value>,
}

static RUN_PROBE: Mutex<Option<RunProbe>> = Mutex::new(None);

/// Exercises the handle-only contract from inside a callback delivered by
/// `alu_app_run`, and checks that the callback deferral belongs to the
/// delivering app alone.
unsafe extern "C" fn probe_callback(_: *mut c_void, _: *const u8, _: usize) {
    let mut guard = RUN_PROBE.lock().unwrap();
    let probe = guard.as_mut().unwrap();
    probe.calls += 1;
    let handle = probe.handle as *const AluHandle;
    let label = br#"[{"SetProp":{"id":2,"prop":{"Text":"answered"}}}]"#;
    let missing = br#"[{"RemoveNode":{"id":99}}]"#;
    let mut statuses = vec![
        ("own handle, valid batch", handle_apply(handle, label)),
        ("own handle, malformed", handle_apply(handle, b"not json")),
        // Deferred: a bad op is only found in the drain, as a Rejected event.
        ("own handle, bad op", handle_apply(handle, missing)),
        // Another app that is not running: no deferral, the error is here.
        (
            "other app pointer, bad op",
            apply(probe.other_app as *mut AluApp, missing),
        ),
        (
            "other handle, bad op",
            handle_apply(probe.other_handle as *const AluHandle, missing),
        ),
    ];
    let mut caps = [0u8; 4096];
    let mut len = 0;
    // SAFETY: a live handle; a valid buffer.
    let status =
        unsafe { alu_handle_capabilities(handle, caps.as_mut_ptr().cast(), caps.len(), &mut len) };
    statuses.push(("own handle, capabilities", status));
    probe.capabilities = serde_json::from_slice(&caps[..len.min(caps.len())]).ok();
    probe.statuses.extend(statuses);
}

#[test]
fn a_callback_during_a_run_answers_through_the_handle_and_defers_only_its_own_app() {
    let app = new_app(ALU_FORMAT_JSON);
    assert_eq!(apply(app, COUNTER.as_bytes()), AluStatus::Ok);
    let handle = handle_of(app);
    let other = new_app(ALU_FORMAT_JSON);
    let other_handle = handle_of(other);
    *RUN_PROBE.lock().unwrap() = Some(RunProbe {
        handle: handle as usize,
        other_app: other as usize,
        other_handle: other_handle as usize,
        ..RunProbe::default()
    });
    // SAFETY: a live app; the callback is a static function.
    unsafe { alu_app_set_event_callback(app, Some(probe_callback), std::ptr::null_mut()) };
    // SAFETY: a live app, consumed by the run.
    assert_eq!(
        unsafe { alu_app_run(app, ALU_BACKEND_HEADLESS) },
        AluStatus::Ok
    );

    let probe = RUN_PROBE.lock().unwrap().take().unwrap();
    assert!(probe.calls > 0, "the run delivered an event batch");
    let expected = [
        ("own handle, valid batch", AluStatus::Ok),
        ("own handle, malformed", AluStatus::Decode),
        ("own handle, bad op", AluStatus::Ok),
        ("other app pointer, bad op", AluStatus::Op),
        ("other handle, bad op", AluStatus::Op),
        ("own handle, capabilities", AluStatus::Ok),
    ];
    assert_eq!(&probe.statuses[..expected.len()], &expected[..]);
    let caps = probe.capabilities.expect("capabilities JSON");
    assert_eq!(
        caps["focus"], true,
        "the headless backend's live capabilities"
    );

    // The run is over: the handle reaches nothing, from any call.
    assert_eq!(handle_apply(handle, b"[]"), AluStatus::Closed);
    assert!(!unsafe { alu_handle_is_open(handle) });
    let mut len = 0;
    assert_eq!(
        unsafe { alu_handle_capabilities(handle, std::ptr::null_mut(), 0, &mut len) },
        AluStatus::Closed
    );
    // The other app was never touched by the deferral.
    assert_eq!(apply(other, b"[]"), AluStatus::Ok);
    unsafe {
        alu_app_free(other);
        alu_handle_free(handle);
        alu_handle_free(other_handle);
    }
}

#[test]
fn a_handle_applies_at_once_before_the_run_and_only_on_its_thread() {
    let app = new_app(ALU_FORMAT_JSON);
    let handle = handle_of(app);
    assert_eq!(
        handle_apply(handle, br#"[{"RemoveNode":{"id":5}}]"#),
        AluStatus::Op
    );
    assert_eq!(last_error(), "no node NodeId(5)");
    let address = handle as usize;
    let (status, message) = std::thread::spawn(move || {
        (
            handle_apply(address as *const AluHandle, b"[]"),
            last_error(),
        )
    })
    .join()
    .unwrap();
    assert_eq!(status, AluStatus::WrongThread);
    assert!(message.contains("alu_handle_post"), "{message}");
    unsafe { alu_app_free(app) };
    assert_eq!(handle_apply(handle, b"[]"), AluStatus::Closed);
    unsafe { alu_handle_free(handle) };
}

/// Run a driver command; the result as JSON, or the status and message.
fn drive(driver: *mut AluDriver, command: &str) -> Result<serde_json::Value, (AluStatus, String)> {
    let (mut out, mut out_len) = (std::ptr::null(), 0usize);
    // SAFETY: a live driver; valid slice and out pointers.
    let status = unsafe {
        alu_driver_command(
            driver,
            command.as_ptr(),
            command.len(),
            &mut out,
            &mut out_len,
        )
    };
    if status != AluStatus::Ok {
        return Err((status, last_error()));
    }
    // SAFETY: the driver owns the result until its next command.
    let bytes = unsafe { std::slice::from_raw_parts(out, out_len) };
    Ok(serde_json::from_slice(bytes).unwrap())
}

fn texts(dump: &serde_json::Value) -> Vec<String> {
    dump["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w["text"].as_str().map(str::to_owned))
        .collect()
}

/// Counts the batches it hears and answers a click through the handle.
static DRIVEN_EVENTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

unsafe extern "C" fn on_driven_events(user_data: *mut c_void, bytes: *const u8, len: usize) {
    DRIVEN_EVENTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let events: Vec<serde_json::Value> =
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(bytes, len) }).unwrap();
    if events.iter().any(|e| e["Node"]["kind"] == "Clicked") {
        let answer = r#"[{"SetProp":{"id":2,"prop":{"Text":"count 1"}}}]"#;
        assert_eq!(
            handle_apply(user_data.cast(), answer.as_bytes()),
            AluStatus::Ok
        );
    }
}

#[test]
fn a_host_drives_a_headless_run_through_json_commands() {
    let app = new_app(ALU_FORMAT_JSON);
    let handle = handle_of(app);
    // SAFETY: a live app; the handle outlives the run.
    let status = unsafe { alu_app_set_event_callback(app, Some(on_driven_events), handle.cast()) };
    assert_eq!(status, AluStatus::Ok);
    assert_eq!(apply(app, COUNTER.as_bytes()), AluStatus::Ok);

    let mut driver = std::ptr::null_mut();
    // SAFETY: a live app, consumed; a valid out pointer.
    assert_eq!(
        unsafe { alu_app_drive_headless(app, &mut driver) },
        AluStatus::Ok
    );
    // The first frame, read back.
    let dump = drive(driver, r#"{"cmd":"dump"}"#).unwrap();
    assert_eq!(dump["windows"][0]["title"], "Counter");
    assert_eq!(texts(&dump), ["count 0", "+1"]);

    // A click reaches the callback, whose answer is deferred to a flush.
    drive(driver, r#"{"cmd":"click","label":"+1"}"#).unwrap();
    assert!(DRIVEN_EVENTS.load(std::sync::atomic::Ordering::SeqCst) >= 1);
    assert_eq!(drive(driver, r#"{"cmd":"posted"}"#).unwrap(), true);
    drive(driver, r#"{"cmd":"flush"}"#).unwrap();
    assert_eq!(drive(driver, r#"{"cmd":"posted"}"#).unwrap(), false);
    assert_eq!(
        texts(&drive(driver, r#"{"cmd":"dump"}"#).unwrap()),
        ["count 1", "+1"]
    );

    // A batch posted from another thread lands on the next flush.
    let sendable = handle as usize;
    std::thread::spawn(move || {
        let batch = br#"[{"SetProp":{"id":2,"prop":{"Text":"from afar"}}}]"#;
        // SAFETY: the handle lives until freed below.
        let status =
            unsafe { alu_handle_post(sendable as *const AluHandle, batch.as_ptr(), batch.len()) };
        assert_eq!(status, AluStatus::Ok);
    })
    .join()
    .unwrap();
    drive(driver, r#"{"cmd":"flush"}"#).unwrap();
    assert_eq!(
        texts(&drive(driver, r#"{"cmd":"dump"}"#).unwrap())[0],
        "from afar"
    );

    // Refused commands are errors with a message, not panics.
    let (status, message) = drive(driver, r#"{"cmd":"click","label":"nope"}"#).unwrap_err();
    assert_eq!(status, AluStatus::InvalidArgument);
    assert!(message.contains("nope"), "{message}");
    let (status, _) = drive(driver, r#"{"cmd":"warp"}"#).unwrap_err();
    assert_eq!(status, AluStatus::InvalidArgument);
    let (status, _) = drive(driver, "\u{0}not json").unwrap_err();
    assert_eq!(status, AluStatus::InvalidArgument);

    // Only on the app's thread.
    let sendable = driver as usize;
    std::thread::spawn(move || {
        let driver = sendable as *mut AluDriver;
        let (status, _) = drive(driver, r#"{"cmd":"dump"}"#).unwrap_err();
        assert_eq!(status, AluStatus::WrongThread);
        // SAFETY: a live driver; refused from this thread, so not freed.
        assert_eq!(unsafe { alu_driver_free(driver) }, AluStatus::WrongThread);
    })
    .join()
    .unwrap();

    // Freeing the driver ends the app: its handle is closed.
    assert!(unsafe { alu_handle_is_open(handle) });
    // SAFETY: a live driver, freed once.
    assert_eq!(unsafe { alu_driver_free(driver) }, AluStatus::Ok);
    assert!(!unsafe { alu_handle_is_open(handle) });
    let batch = br#"[]"#;
    assert_eq!(
        unsafe { alu_handle_post(handle, batch.as_ptr(), batch.len()) },
        AluStatus::Closed
    );
    // SAFETY: null does nothing; the handle is freed once.
    assert_eq!(
        unsafe { alu_driver_free(std::ptr::null_mut()) },
        AluStatus::Ok
    );
    unsafe { alu_handle_free(handle) };
}

#[test]
fn driving_headless_needs_an_out_pointer_and_still_consumes_the_app() {
    let app = new_app(ALU_FORMAT_JSON);
    let handle = handle_of(app);
    // SAFETY: a live app, consumed even though `out` is null.
    let status = unsafe { alu_app_drive_headless(app, std::ptr::null_mut()) };
    assert_eq!(status, AluStatus::NullPointer);
    assert!(!unsafe { alu_handle_is_open(handle) });
    unsafe { alu_handle_free(handle) };
}

#[test]
fn a_handle_quits_the_app_from_another_thread_without_asking_its_windows() {
    let app = new_app(ALU_FORMAT_JSON);
    let handle = handle_of(app);
    assert_eq!(apply(app, COUNTER.as_bytes()), AluStatus::Ok);
    let mut driver = std::ptr::null_mut();
    // SAFETY: a live app, consumed; a valid out pointer.
    assert_eq!(
        unsafe { alu_app_drive_headless(app, &mut driver) },
        AluStatus::Ok
    );
    assert_eq!(drive(driver, r#"{"cmd":"quit?"}"#).unwrap(), false);
    let sendable = handle as usize;
    std::thread::spawn(move || {
        // SAFETY: the handle lives until freed below.
        let status = unsafe { alu_handle_quit(sendable as *const AluHandle) };
        assert_eq!(status, AluStatus::Ok);
    })
    .join()
    .unwrap();
    // The quit lands on the core's next drain.
    drive(driver, r#"{"cmd":"flush"}"#).unwrap();
    assert_eq!(drive(driver, r#"{"cmd":"quit?"}"#).unwrap(), true);
    // SAFETY: a live driver, freed once.
    assert_eq!(unsafe { alu_driver_free(driver) }, AluStatus::Ok);
    assert_eq!(unsafe { alu_handle_quit(handle) }, AluStatus::Closed);
    assert_eq!(
        unsafe { alu_handle_quit(std::ptr::null()) },
        AluStatus::NullPointer
    );
    unsafe { alu_handle_free(handle) };
}

#[test]
fn a_driver_refuses_impossible_window_sizes_and_keeps_the_window() {
    let app = new_app(ALU_FORMAT_JSON);
    assert_eq!(apply(app, COUNTER.as_bytes()), AluStatus::Ok);
    let mut driver = std::ptr::null_mut();
    // SAFETY: a live app, consumed; a valid out pointer.
    assert_eq!(
        unsafe { alu_app_drive_headless(app, &mut driver) },
        AluStatus::Ok
    );
    let size = |driver| {
        let dump = drive(driver, r#"{"cmd":"dump"}"#).unwrap();
        (
            dump["windows"][0]["width"].clone(),
            dump["windows"][0]["height"].clone(),
        )
    };
    let before = size(driver);
    for bad in [
        r#"{"cmd":"resize","window":1,"width":-1,"height":200}"#,
        r#"{"cmd":"resize","window":1,"width":300,"height":-0.5}"#,
        r#"{"cmd":"resize","window":1,"width":1e40,"height":200}"#,
        r#"{"cmd":"resize","window":1,"width":300,"height":"tall"}"#,
    ] {
        let (status, message) = drive(driver, bad).unwrap_err();
        assert_eq!(status, AluStatus::InvalidArgument, "{bad}");
        assert!(message.contains("must be"), "{bad}: {message}");
        assert_eq!(size(driver), before, "{bad} changed the window");
    }
    drive(
        driver,
        r#"{"cmd":"resize","window":1,"width":500,"height":400}"#,
    )
    .unwrap();
    assert_eq!(
        size(driver),
        (serde_json::json!(500.0), serde_json::json!(400.0))
    );
    // SAFETY: a live driver, freed once.
    assert_eq!(unsafe { alu_driver_free(driver) }, AluStatus::Ok);
}

/// A C client bundles a font: `RegisterFont` by path in JSON (and by
/// bytes in the binary encoding) registers the family process-wide, and a
/// file that cannot be read is an op error naming the family.
#[test]
fn a_c_client_registers_fonts_by_path_and_by_bytes() {
    use aluminium_core::fonts::fixture;
    use aluminium_core::fonts::{is_registered, FamilyId, FontSource};
    let font = fixture::path(&fixture::file("Regular"))
        .canonicalize()
        .expect("the Typable font");
    let app = new_app(ALU_FORMAT_JSON);
    let batch = serde_json::json!([
        {"RegisterFont": {"family": "C Typable", "source": {"Path": {"Utf8": font}}, "figures": null}}
    ]);
    assert_eq!(apply(app, batch.to_string().as_bytes()), AluStatus::Ok);
    assert!(is_registered(FamilyId::new("C Typable")));
    let missing = serde_json::json!([
        {"RegisterFont": {"family": "C Missing", "source": {"Path": {"Utf8": "/nowhere/x.ttf"}}, "figures": null}}
    ]);
    assert_eq!(apply(app, missing.to_string().as_bytes()), AluStatus::Op);
    assert!(
        last_error().contains("C Missing") && last_error().contains("/nowhere/x.ttf"),
        "{}",
        last_error()
    );
    assert!(!is_registered(FamilyId::new("C Missing")));
    unsafe { alu_app_free(app) };

    let app = new_app(ALU_FORMAT_WIRE);
    let bytes = std::fs::read(&font).unwrap();
    let ops = vec![Op::RegisterFont {
        family: "C Typable Bytes".into(),
        source: FontSource::bytes(&bytes),
        figures: None,
    }];
    assert_eq!(apply(app, &wire::encode(&ops).unwrap()), AluStatus::Ok);
    assert!(is_registered(FamilyId::new("C Typable Bytes")));
    unsafe { alu_app_free(app) };
}

#[test]
fn a_json_client_takes_a_download_and_answers_through_its_handle() {
    use aluminium_core::headless::DownloadStart;
    use aluminium_core::protocol::WidgetKind;
    use aluminium_core::tree::composite::CompositeKind;

    unsafe extern "C" fn answer(data: *mut c_void, bytes: *const u8, len: usize) {
        // SAFETY: the event bytes are valid during this call.
        let batch = unsafe { std::slice::from_raw_parts(bytes, len) };
        let events: Vec<serde_json::Value> = serde_json::from_slice(batch).unwrap();
        for event in events {
            let question = &event["Node"]["kind"]["DownloadRequested"];
            if question["name"] == "survey.pdf" && question["download"] == 1 {
                let ops = br#"[{"AnswerDownload":{"id":1,"download":1,"answer":{"Ask":{"name":"edited.pdf"}}}}]"#;
                handle_apply(data.cast(), ops);
            }
        }
    }
    let app = new_app(ALU_FORMAT_JSON);
    let handle = handle_of(app);
    // SAFETY: the callback and handle outlive the app.
    assert_eq!(
        unsafe { alu_app_set_event_callback(app, Some(answer), handle.cast()) },
        AluStatus::Ok
    );
    let mut ops: Vec<serde_json::Value> = serde_json::from_str(COUNTER).unwrap();
    let open = ops.pop().unwrap();
    let ops = serde_json::json!([
        {"CreateNode":{"id":1,"kind":{"Composite":CompositeKind::named("WebView").0}}},
        {"SetCompositeProp":{"id":1,"name":"url","value":{"Text":"https://example.org"}}},
        {"Listen":{"id":1,"events":65536}},open
    ]);
    assert_eq!(apply(app, ops.to_string().as_bytes()), AluStatus::Ok);
    // SAFETY: a live app with no concurrent users.
    let core = unsafe { &*app }.core().clone();
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    ui.apply_mutations(ui.core().init());
    ui.start_download(
        ui.only(WidgetKind::WebView),
        DownloadStart::new("blob:report")
            .name("survey")
            .mime("application/pdf"),
    );
    ui.flush();
    assert_eq!(
        ui.file_dialogs
            .values()
            .next()
            .unwrap()
            .options
            .default_filename
            .as_deref(),
        Some("edited.pdf")
    );
    drop(ui);
    // SAFETY: each handle is released once, after the last use.
    unsafe {
        alu_app_free(app);
        alu_handle_free(handle);
    }
}
