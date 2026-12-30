//! One WinUI window from the runtime beside this program: it shows itself,
//! types a character into its text field, sees it arrive and closes. For the
//! CI job that shows that a staged runtime is all a program needs.
//!
//! Exit codes: 0 all of that happened, and every module that is not
//! Windows' came from this program's folder; 3 the runtime is not there,
//! said by `aluminium_winui_setup::check`; 1 anything else.

#[cfg(target_os = "windows")]
#[allow(warnings, clippy::all)]
mod bindings;
#[cfg(target_os = "windows")]
mod window;

use std::process::ExitCode;

fn main() -> ExitCode {
    if let Err(error) = aluminium_winui_setup::check() {
        eprintln!("aluminium-winui-launch: {error}");
        return ExitCode::from(3);
    }
    println!("the runtime is there");
    #[cfg(target_os = "windows")]
    if let Err(error) = window::run() {
        eprintln!("aluminium-winui-launch: {error}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
