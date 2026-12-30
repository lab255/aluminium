//! `alu winui`: Microsoft's WinUI 3 runtime beside a program
//! (docs/WINUI.md). The work is `aluminium-winui-setup`'s, which a Rust app
//! calls from its `build.rs`.

use std::path::PathBuf;

use aluminium::AluError;
use aluminium_winui_setup::{check, version, Arch, Languages, Setup};
use clap::{Args, Subcommand};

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

pub fn run(command: WinUi) -> Result<(), AluError> {
    match command {
        WinUi::Stage(args) => stage(args),
        WinUi::Check => {
            check().map_err(failed)?;
            activate().map_err(failed)?;
            println!(
                "the WinUI runtime ({}) is there and Windows finds it",
                version()
            );
            Ok(())
        }
    }
}

fn stage(args: StageArgs) -> Result<(), AluError> {
    if cfg!(not(windows)) {
        return Err(failed(
            "winui stage runs on Windows only: Windows' own tools make a part of the runtime",
        ));
    }
    let name = args.arch.as_deref().unwrap_or(std::env::consts::ARCH);
    let arch = Arch::named(name)
        .ok_or_else(|| failed(format!("no WinUI runtime for {name}: x64 or arm64")))?;
    let mut setup = Setup::new();
    if args.accept_microsoft_licence {
        setup = setup.accept_microsoft_licence();
    }
    if let Some(languages) = args.languages {
        setup = setup.languages(Languages::Only(languages));
    }
    let program = match args.program {
        Some(program) => program,
        None => std::env::current_exe()?,
    };
    let mut staged = setup.stage(&args.dir, arch).map_err(failed)?;
    let program = setup
        .add_program(&mut staged, &program, arch)
        .map_err(failed)?;
    println!(
        "{}: Windows App SDK {}, {}, {} files, {} bytes, and {}",
        staged.folder.display(),
        version(),
        arch.name(),
        staged.files,
        staged.bytes,
        program.display()
    );
    for note in &staged.notes {
        eprintln!("alu: note: {note}");
    }
    Ok(())
}

/// Ask Windows for one of the runtime's classes, which loads its DLL. It
/// starts nothing of WinUI.
#[cfg(windows)]
fn activate() -> Result<(), String> {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    #[link(name = "runtimeobject")]
    extern "system" {
        fn RoInitialize(kind: u32) -> i32;
        fn RoGetActivationFactory(
            class: *mut c_void,
            interface: *const [u8; 16],
            factory: *mut *mut c_void,
        ) -> i32;
        fn WindowsCreateString(text: *const u16, length: u32, string: *mut *mut c_void) -> i32;
        fn WindowsDeleteString(string: *mut c_void) -> i32;
    }

    /// `IActivationFactory`, 00000035-0000-0000-c000-000000000046.
    const FACTORY: [u8; 16] = [0x35, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];
    const CLASS: &str = "Microsoft.UI.Xaml.Application";
    let name: Vec<u16> = CLASS.encode_utf16().collect();
    let (mut class, mut factory) = (null_mut(), null_mut());
    // SAFETY: the name's length is its own, the string is released once, and
    // the factory is left to the process, which ends after this.
    let result = unsafe {
        RoInitialize(0);
        let mut result = WindowsCreateString(name.as_ptr(), name.len() as u32, &mut class);
        if result >= 0 {
            result = RoGetActivationFactory(class, &FACTORY, &mut factory);
            WindowsDeleteString(class);
        }
        result
    };
    if result < 0 {
        return Err(format!("Windows does not find {CLASS} (0x{result:08x})"));
    }
    Ok(())
}

#[cfg(not(windows))]
fn activate() -> Result<(), String> {
    Ok(())
}
