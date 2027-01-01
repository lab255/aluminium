//! The gallery as its user starts it, on the AppKit backend.
//!
//! In a file of its own, as it opens a window: cargo runs one test program
//! after the other. The `native` job runs the gallery on every system.

#![cfg(target_os = "macos")]

use std::process::Command;
use std::time::{Duration, Instant};

/// The design review's acceptance check, `ALUMINIUM_SMOKE_MS=1500 cargo
/// run -p gallery-rs` exits 0: the gallery builds every widget kind
/// natively, and the smoke hook closes its windows. It starts the program
/// that cargo built for this test, not cargo, which would build it again.
#[test]
fn the_gallery_runs_natively_and_exits_through_its_smoke_hook() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_gallery-rs"))
        .env("ALUMINIUM_SMOKE_MS", "1500")
        .env_remove("ALUMINIUM_HEADLESS")
        .spawn()
        .expect("the gallery starts");
    // Generous: a busy machine may take long to open the first window.
    let deadline = Instant::now() + Duration::from_secs(120);
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait for the gallery") {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the gallery did not exit");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(status.success(), "the gallery exited with {status}");
}
