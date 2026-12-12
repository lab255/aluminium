//! The colour mixer fits its minimum window with GTK's real control
//! metrics, keeping the page's margin on every side (the check lives with
//! calc: `examples/calc-rs/tests/support/native_fit.rs`).

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod colors;
#[path = "../../calc-rs/tests/support/native_fit.rs"]
mod native_fit;

fn main() {
    native_fit::run("colors-rs", colors::app());
}
