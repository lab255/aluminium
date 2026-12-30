//! `alu winui` where it works.

use aluminium::AluError;
use aluminium_winui_setup::{check, version, Arch, Languages, Setup};

use super::{failed, StageArgs, WinUi};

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
