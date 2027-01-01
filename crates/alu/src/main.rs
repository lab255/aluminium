//! `alu` — run and build Aluminium TypeScript/JavaScript apps.
//!
//! * `alu run app.ts` — type-strip, execute on QuickJS, and drive the
//!   platform's native widgets. `--headless` builds and validates the UI
//!   against the in-memory backend instead (CI smoke tests).
//! * `alu dev app.ts` — run it, and show each save of its files in the
//!   windows that are open.
//! * `alu build app.ts` — just transpile to JavaScript (debugging aid).
//! * `alu winui stage dir` — Microsoft's WinUI 3 runtime beside a program
//!   (docs/WINUI.md).
//!
//! Exit codes: 0 success, 1 script error (details on stderr), 2 usage.
//! `alu run` also exits 1 when the app reported any uncaught JavaScript
//! error while it ran — a throwing root or `Dyn` builder, an unknown view
//! kind, a failing handler or timer, an unhandled promise rejection — even
//! though the app itself kept going. Under `--headless` the run is startup
//! only, so any startup error fails the run. `alu dev` exits 0 whatever errors
//! the app had while it was worked on.

#[cfg(feature = "dev")]
mod dev;
#[cfg(feature = "dev")]
mod watch;
mod winui;

use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "alu",
    version,
    about = "Aluminium CLI: run TypeScript/JavaScript UI apps on real native widgets",
    long_about = "Aluminium CLI. TypeScript apps import '@able.online/aluminium', which is \
                  built in (the npm package of that name has its types), and call run(...), or \
                  import 'react' and '@able.online/aluminium-react', which are built in too; `alu run` \
                  type-strips them with oxc, executes them on QuickJS, and maps the UI onto \
                  the platform's native widgets."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run an Aluminium app written in TypeScript or JavaScript.
    Run {
        /// The app's entry file (.ts, .js, .tsx or .jsx). Relative imports ('./x.ts')
        /// resolve from the entry file's directory.
        file: PathBuf,
        /// Build the UI against the in-memory headless backend and exit
        /// without showing a window. Validates the full backend protocol —
        /// useful as a CI smoke test on any platform.
        #[arg(long)]
        headless: bool,
        /// With --headless: print the first frame's windows and widgets as
        /// JSON on stdout (the headless driver's dump, which the Node and
        /// Bun test suites compare their own first frame with).
        #[arg(long, requires = "headless")]
        dump: bool,
    },
    /// Run an app and show each save of its files in the windows that are
    /// open, with the state they are in. A version with an error changes
    /// nothing, and the error is printed.
    #[cfg(feature = "dev")]
    Dev(dev::DevArgs),
    /// Type-strip a TypeScript file to plain JavaScript (debugging aid).
    Build {
        /// The .ts file to transpile.
        file: PathBuf,
        /// Where to write the generated JavaScript; stdout when omitted.
        #[arg(short, long, value_name = "OUT_JS")]
        output: Option<PathBuf>,
    },
    /// Microsoft's WinUI 3 runtime, for an app that ships with it.
    Winui {
        #[command(subcommand)]
        command: winui::WinUi,
    },
}

fn main() -> ExitCode {
    // clap exits with status 2 (and prints usage) on argument errors.
    let cli = Cli::parse();
    match execute(cli) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("alu: {error}");
            ExitCode::from(1)
        }
    }
}

fn execute(cli: Cli) -> Result<ExitCode, aluminium::AluError> {
    match cli.command {
        Command::Run {
            file,
            headless,
            dump,
        } => {
            let script = aluminium_js::load_app(&file)?;
            let errors = script.errors.clone();
            if dump {
                let ui = script.app.headless();
                println!("{}", aluminium_capi::driver::dump(&ui));
            } else if headless {
                script.app.run_with(aluminium::headless::HeadlessBackend)?;
            } else {
                script.app.run()?;
            }
            match errors.count() {
                0 => Ok(ExitCode::SUCCESS),
                1 => Err(aluminium::AluError::Script(
                    "the app reported an uncaught error (see above)".into(),
                )),
                n => Err(aluminium::AluError::Script(format!(
                    "the app reported {n} uncaught errors (see above)"
                ))),
            }
        }
        Command::Build { file, output } => {
            let js = aluminium_js::transpile_path(&file)?;
            match output {
                Some(path) => std::fs::write(&path, js)?,
                None => {
                    print!("{js}");
                    if !js.ends_with('\n') {
                        println!();
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Winui { command } => winui::run(command).map(|()| ExitCode::SUCCESS),
        #[cfg(feature = "dev")]
        Command::Dev(args) => dev::run(args),
    }
}
