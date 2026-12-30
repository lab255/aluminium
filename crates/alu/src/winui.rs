//! `alu winui`: Microsoft's WinUI 3 runtime beside a program
//! (docs/WINUI.md). The work is `aluminium-winui-setup`'s, which a Rust app
//! calls from its `build.rs`.

use std::path::PathBuf;

use aluminium::AluError;
use clap::{Args, Subcommand};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::run;

#[derive(Subcommand)]
pub enum WinUi {
    /// Fill a folder with a program and the WinUI runtime it needs beside
    /// it, fetched from nuget.org. On Windows only.
    Stage(StageArgs),
    /// Say whether the WinUI runtime is beside this alu.exe and Windows
    /// finds it. For the alu.exe that `stage` put into a folder.
    Check,
}

#[derive(Args)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct StageArgs {
    /// The folder. What an earlier `stage` put there is replaced.
    dir: PathBuf,
    /// You have read Microsoft's licence and your app keeps its terms.
    #[arg(long)]
    accept_microsoft_licence: bool,
    /// The program to put into the folder: this alu.exe when omitted. The
    /// copy gets WinUI's classes in its manifest; sign it afterwards.
    #[arg(long, value_name = "EXE")]
    program: Option<PathBuf>,
    /// x64 or arm64: this alu's when omitted.
    #[arg(long)]
    arch: Option<String>,
    /// Languages of WinUI's own texts, such as de-DE,fr-FR; English is
    /// always there. All when omitted.
    #[arg(long, value_delimiter = ',')]
    languages: Option<Vec<String>>,
}

fn failed(error: impl std::fmt::Display) -> AluError {
    AluError::Backend(error.to_string())
}

#[cfg(not(windows))]
pub fn run(command: WinUi) -> Result<(), AluError> {
    Err(failed(match command {
        WinUi::Stage(_) => {
            "winui stage runs on Windows only: Windows' own tools make a part of the runtime"
        }
        WinUi::Check => "WinUI runs on Windows only",
    }))
}
