//! cargo's `RUSTC_WORKSPACE_WRAPPER` in CI's `test` job: a test program is built
//! without the `opt-level` that `optimised-tests.toml` gives its package. The
//! libraries do the work and keep theirs. cargo has no such setting. Compiled with
//! plain `rustc`.
//!
//! cargo calls `<this> <rustc> <rustc's arguments>`. Everything else goes on to
//! rustc as it is, and so does what rustc ends with.

use std::process::{exit, Command};

/// Libraries whose unit tests keep the `opt-level` too: that program holds the
/// library itself and computes for longer than it takes to build. (The programs
/// in `tests/` have names of their own.)
const KEEP: &[&str] = &["aluminium_core"];

fn main() {
    let mut args = std::env::args_os().skip(1);
    let Some(rustc) = args.next() else {
        refuse("no rustc is named");
    };
    let args: Vec<_> = args.collect();
    let text: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
    let pair =
        |flag: &str, value: &str| text.windows(2).any(|two| two[0] == flag && two[1] == value);
    // With `harness = false` cargo says only `--cfg test`.
    let test = text.iter().any(|arg| arg == "--test") || pair("--cfg", "test");
    let plain = test && !KEEP.iter().any(|name| pair("--crate-name", name));

    let mut left_out = vec![false; args.len()];
    for (i, arg) in text.iter().enumerate() {
        if arg.starts_with('@') {
            refuse("arguments in a file, which may say that this is a test");
        }
        if !plain {
            continue;
        }
        let value = arg.strip_prefix("opt-level=");
        let known = i > 0 && text[i - 1] == "-C";
        if value.is_some_and(|level| level == "1") && known {
            left_out[i - 1] = true;
            left_out[i] = true;
        } else if arg.contains("opt-level") || arg == "-O" {
            refuse(&format!("an opt-level in another form: {arg:?}"));
        }
    }
    let kept = args.iter().zip(&left_out).filter(|(_, out)| !**out);
    match Command::new(&rustc).args(kept.map(|(arg, _)| arg)).status() {
        // No code: a signal ended it, and has been its own message.
        Ok(status) => exit(status.code().unwrap_or(101)),
        Err(e) => refuse(&format!("cannot run {rustc:?}: {e}")),
    }
}

fn refuse(why: &str) -> ! {
    eprintln!("error: rustc-plain-tests: {why}");
    exit(101)
}
