//! WH-1: does an ordinary `node.exe` or `bun.exe` show a WinUI window from a
//! library of ours? The library finds Microsoft's runtime in a folder that is
//! not the program's, through an activation context made at run time, and
//! gives the process back as it was. A probe: see `README.md`.

#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(target_os = "windows")]
#[allow(warnings, clippy::all)]
#[rustfmt::skip] // as the generator wrote it
mod bindings;
#[cfg(target_os = "windows")]
#[allow(dead_code)]
mod desk;
#[cfg(target_os = "windows")]
#[allow(dead_code)]
mod host;
#[cfg(target_os = "windows")]
#[allow(dead_code)]
mod local;
#[cfg(target_os = "windows")]
mod probe;
#[cfg(target_os = "windows")]
mod stage;

#[cfg(target_os = "windows")]
fn run_probe(runtime: &str, route: &str, sessions: u32) -> i32 {
    probe::run(runtime, route, sessions)
}

#[cfg(target_os = "windows")]
fn end_probe(runtime: &str, route: &str) -> i32 {
    probe::end(runtime, route)
}

#[cfg(not(target_os = "windows"))]
fn run_probe(_: &str, _: &str, _: u32) -> i32 {
    -1
}

#[cfg(not(target_os = "windows"))]
fn end_probe(_: &str, _: &str) -> i32 {
    -1
}

/// For Node. Blocks the main thread for as long as the windows are open, as
/// Aluminium's own `run` does. 0: all of it worked.
#[napi_derive::napi]
pub fn run(runtime: String, route: String, session: u32) -> i32 {
    run_probe(&runtime, &route, session)
}

/// For Node: the end of WinUI, where the sessions kept it.
#[napi_derive::napi]
pub fn end(runtime: String, route: String) -> i32 {
    end_probe(&runtime, &route)
}

/// For Bun: the same, with two texts in UTF-8 that end in a zero.
///
/// # Safety
///
/// Both pointers are such texts.
#[no_mangle]
pub unsafe extern "C" fn wh1_run(
    runtime: *const std::ffi::c_char,
    route: *const std::ffi::c_char,
    session: u32,
) -> i32 {
    // SAFETY: the caller's promise.
    let text = |p| {
        unsafe { std::ffi::CStr::from_ptr(p) }
            .to_string_lossy()
            .into_owned()
    };
    run_probe(&text(runtime), &text(route), session)
}

/// For Bun: [`end`].
///
/// # Safety
///
/// As [`wh1_run`].
#[no_mangle]
pub unsafe extern "C" fn wh1_end(
    runtime: *const std::ffi::c_char,
    route: *const std::ffi::c_char,
) -> i32 {
    // SAFETY: the caller's promise.
    let text = |p| {
        unsafe { std::ffi::CStr::from_ptr(p) }
            .to_string_lossy()
            .into_owned()
    };
    end_probe(&text(runtime), &text(route))
}
