//! What the kinds of the preview need to know about WinUI, one question a
//! case: `kinds_probe <case> ...` prints `RESULT <name>: <value>` lines. Runs
//! on a test machine: it moves the pointer and types.

#[cfg(not(target_os = "windows"))]
fn main() {}

#[cfg(target_os = "windows")]
fn main() {
    probe::main();
}

#[cfg(target_os = "windows")]
#[path = "support/desk.rs"]
mod desk;
#[cfg(target_os = "windows")]
#[path = "support/kinds_first.rs"]
mod kinds_first;
#[cfg(target_os = "windows")]
#[path = "support/kinds_log.rs"]
mod kinds_log;
#[cfg(target_os = "windows")]
#[path = "support/kinds_sizes.rs"]
mod kinds_sizes;
#[cfg(target_os = "windows")]
#[path = "support/kinds_surface.rs"]
mod kinds_surface;
#[cfg(target_os = "windows")]
#[path = "support/kinds_text.rs"]
mod kinds_text;
#[cfg(target_os = "windows")]
#[path = "support/stage.rs"]
mod stage;
#[allow(dead_code)]
#[cfg(target_os = "windows")]
#[path = "support/surface.rs"]
mod surface;

#[cfg(target_os = "windows")]
mod probe {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;

    use aluminium_winui::bindings::*;
    use aluminium_winui::xaml::host::Runtime;
    use windows_core::Interface;

    use super::stage::*;
    use super::{kinds_first, kinds_log, kinds_sizes, kinds_surface, kinds_text};

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let case = args.first().cloned().unwrap_or_default();
        let rest = args.get(1..).unwrap_or_default();
        watchdog();
        let done = start_process(None)
            .map_err(Into::into)
            .and_then(|_| match case.as_str() {
                "first" => kinds_first::all(),
                "second" => kinds_first::second(),
                "third" => kinds_first::third(),
                "text" => kinds_text::text(),
                "number" => kinds_text::number(),
                "log" => kinds_log::log(rest),
                "log-long" => kinds_log::long(rest),
                "text-size" => kinds_log::text_size(rest),
                "log-places" => kinds_log::places(rest),
                "log-change" => kinds_log::change(rest),
                "sizes" => kinds_sizes::sizes(rest),
                "colours" => kinds_sizes::colours(rest),
                "images" => kinds_sizes::images(rest),
                "surface-clips" => kinds_surface::clips(rest),
                "surface-outline" => kinds_surface::outline(rest),
                "surface-fit" => kinds_surface::fit(rest),
                "surface-inner" => kinds_surface::inner(rest),
                "surface-shadows" => kinds_surface::shadows(rest),
                "surface-sharing" => kinds_surface::sharing(rest),
                "surface-structure" => kinds_surface::structure(rest),
                "surface-group" => kinds_surface::group(rest),
                "cards" => kinds_surface::cards(rest),
                "surface-cost" => kinds_surface::cost(rest),
                _ => Err("no such case".into()),
            })
            // Before the program does: see `WinUiBackend`.
            .and_then(|()| Ok(Runtime::end()?));
        match done {
            Ok(()) => result("case", format!("{case} finished")),
            Err(error) => {
                result("error", error);
                std::process::exit(1);
            }
        }
    }

    static BEAT: AtomicU64 = AtomicU64::new(0);
    static STEP: Mutex<String> = Mutex::new(String::new());

    /// The thread lives, and is about to do `step`.
    pub fn beat(step: &str) {
        BEAT.fetch_add(1, Ordering::Relaxed);
        *STEP.lock().unwrap() = step.into();
    }

    /// Ends the program with 3 when the thread has not said a word for 12 s.
    fn watchdog() {
        std::thread::spawn(|| {
            let mut last = 0;
            loop {
                std::thread::sleep(Duration::from_secs(12));
                let now = BEAT.load(Ordering::Relaxed);
                if now == last {
                    result("HANG in", STEP.lock().unwrap());
                    std::process::exit(3);
                }
                last = now;
            }
        });
    }

    pub fn wait(ms: u64) {
        let step = STEP.lock().unwrap().clone();
        beat(&step);
        pump_for(ms);
    }

    const NAMES: &str = "xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' \
                         xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'";

    /// A tree from XAML's text; `@` stands for the names' declarations.
    pub fn load(xaml: &str) -> windows_core::Result<FrameworkElement> {
        XamlReader::Load(&xaml.replace('@', NAMES))?.cast()
    }

    pub fn named<T: Interface>(root: &FrameworkElement, name: &str) -> windows_core::Result<T> {
        root.FindName(name)?.cast()
    }

    pub fn tree_stage(xaml: &str) -> Result<(Stage, FrameworkElement), Box<dyn std::error::Error>> {
        let stage = stage(rect(0, 0, 620, 440))?;
        let root = load(xaml)?;
        stage.island.set_content(&root.cast()?)?;
        Ok((stage, root))
    }
}
