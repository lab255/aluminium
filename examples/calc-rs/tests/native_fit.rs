//! calc fits its minimum window with GTK's real control metrics: the
//! keypad's last row keeps the page's bottom margin (see
//! `support/native_fit.rs`).

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod calc;
mod support {
    pub mod native_fit;
}

fn main() {
    support::native_fit::run("calc-rs", calc::app());
}
