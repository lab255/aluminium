//! Starts a Node or Bun program many times and uses it as a person does, from
//! another process: `host_drive <folder> <program> <times> <case>...`, where the
//! folder is the one that .github/scripts/run-winui-hosts.sh makes. It moves the
//! pointer and types.

#[cfg(not(target_os = "windows"))]
fn main() {}

#[cfg(target_os = "windows")]
#[path = "support/desk.rs"]
mod desk;

#[cfg(target_os = "windows")]
fn main() {
    drive::main();
}

#[cfg(target_os = "windows")]
mod drive {
    use super::desk;
    use std::io::BufRead;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{channel, Receiver};
    use std::time::{Duration, Instant};
    use windows::core::BOOL;
    use windows::Win32::Foundation::{CloseHandle, HMODULE, HWND, LPARAM, POINT};
    use windows::Win32::System::ProcessStatus::{EnumProcessModules, GetModuleFileNameExW};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
    };
    use windows::Win32::UI::Accessibility::{TreeScope_Descendants, UIA_NamePropertyId};
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_F4, VK_MENU};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
        IsWindowVisible, WindowFromPoint,
    };

    type Outcome<T = ()> = Result<T, String>;
    const PATIENCE: Duration = Duration::from_secs(20);

    pub fn main() {
        // SAFETY: before any window or query.
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).unwrap();
        }
        let args: Vec<String> = std::env::args().skip(1).collect();
        let [folder, program, times, cases @ ..] = &args[..] else {
            panic!("host_drive <folder> <program> <times> <case>...");
        };
        let times: u32 = times.parse().unwrap();
        let bad = cases
            .iter()
            .filter(|case| !drive(case, times, folder, program));
        std::process::exit(i32::from(bad.count() > 0 || cases.is_empty()));
    }

    fn drive(case: &str, times: u32, folder: &str, program: &str) -> bool {
        let mut good = 0;
        for n in 1..=times {
            let began = Instant::now();
            let done = start(case, folder, program);
            let took = began.elapsed().as_secs_f32();
            match done {
                Ok(what) => {
                    good += 1;
                    println!("{case} {n}: good, {took:.1} s, {what}");
                }
                Err(why) => println!("{case} {n}: FAILED, {took:.1} s: {why}"),
            }
        }
        println!("RESULT {case}: {good} of {times}");
        good == times
    }

    struct Host {
        child: Child,
        lines: Receiver<String>,
    }

    impl Drop for Host {
        fn drop(&mut self) {
            // Ours, and over already unless something failed.
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn start(case: &str, folder: &str, program: &str) -> Outcome<String> {
        let bun = program.ends_with("bun.exe");
        let folder = Path::new(folder);
        let mut command = Command::new(program);
        if case == "cli" {
            let name = if bun { "bun" } else { "node" };
            let bin = format!("node_modules/@able.online/aluminium-{name}/bin/alu-{name}.js");
            command.arg(folder.join(bin)).arg("run");
            command.arg(folder.join("app.mjs")).arg("--winui");
        } else {
            command.arg(folder.join("main.mjs")).arg(case);
        }
        command.stdout(Stdio::piped());
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        let out = child.stdout.take().unwrap();
        let (send, lines) = channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                let _ = send.send(line);
            }
        });
        let mut host = Host { child, lines };
        host.window("Probe One")?;
        let modules = host.modules(&folder.join("winui"), case != "plain")?;
        host.use_it()?;
        // What the program ends with, and what each app gave it.
        let code = match case {
            "plain" | "two" | "cli" => 0,
            "main-exit" => 5,
            _ => 1,
        };
        match case {
            "fails" => {
                host.click("Fail")?;
                host.hear("fails")?;
                // It goes on after the error.
                host.click("Press")?;
                host.hear("pressed")?;
                host.close()?;
                host.hear("Probe One returned 1")?;
            }
            "leaves" => {
                host.click("Leave")?;
                host.hear("leaves")?;
                host.hear("Probe One returned 1")?;
            }
            "dialog" => {
                host.click("Ask and leave")?;
                host.place("Is it still there?")?;
                host.hear("leaves")?;
                host.hear("Probe One returned 1")?;
            }
            "cli" => host.close()?,
            _ => {
                host.close()?;
                host.hear("Probe One returned 0")?;
            }
        }
        if case == "two" {
            host.window("Probe Two")?;
            host.use_it()?;
            host.close()?;
            host.hear("Probe Two returned 0")?;
        }
        if case == "broken" {
            host.hear("Probe Broken returned 1")?;
        }
        let until = Instant::now() + PATIENCE;
        let status = loop {
            if let Some(status) = host.child.try_wait().map_err(|e| e.to_string())? {
                break status.code().unwrap_or(-1);
            }
            if Instant::now() > until {
                return Err("the process does not end".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        // The control: a run whose end our listener did not see to.
        let right = match case {
            "no-listener" => status != 0,
            _ => status == code,
        };
        match right {
            true => Ok(format!("ended with {status:#x}, {modules}")),
            false => Err(format!("ended with {status:#x}, not {code}")),
        }
    }

    impl Host {
        /// The next thing it says has to be this.
        fn hear(&mut self, what: &str) -> Outcome {
            let wanted = format!("SAY {what}");
            let until = Instant::now() + PATIENCE;
            loop {
                let left = until.saturating_duration_since(Instant::now());
                match self.lines.recv_timeout(left) {
                    Ok(line) if line == wanted => return Ok(()),
                    Ok(line) if line.starts_with("SAY ") => {
                        return Err(format!("{line:?}, not {wanted:?}"))
                    }
                    Ok(line) => println!("  | {line}"),
                    Err(e) => {
                        let status = self.child.try_wait();
                        return Err(format!("no {wanted:?} ({e}); the process: {status:?}"));
                    }
                }
            }
        }

        fn windows(&self) -> Vec<(HWND, String)> {
            unsafe extern "system" fn collect(hwnd: HWND, to: LPARAM) -> BOOL {
                // SAFETY: the vector of the call below.
                unsafe { (*(to.0 as *mut Vec<HWND>)).push(hwnd) };
                true.into()
            }
            let mut all: Vec<HWND> = Vec::new();
            // SAFETY: the callback runs before the call returns.
            unsafe {
                let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
            }
            all.into_iter()
                .filter_map(|hwnd| {
                    let (mut pid, mut text) = (0, [0u16; 256]);
                    // SAFETY: plain queries.
                    let (n, seen) = unsafe {
                        GetWindowThreadProcessId(hwnd, Some(&mut pid));
                        (GetWindowTextW(hwnd, &mut text), IsWindowVisible(hwnd))
                    };
                    (pid == self.child.id() && seen.as_bool())
                        .then(|| (hwnd, String::from_utf16_lossy(&text[..n as usize])))
                })
                .collect()
        }

        fn window(&mut self, title: &str) -> Outcome {
            let until = Instant::now() + PATIENCE;
            loop {
                if let Some((hwnd, _)) = self.windows().iter().find(|(_, t)| t == title) {
                    desk::keys_to(*hwnd);
                    return Ok(());
                }
                let status = self.child.try_wait();
                if !matches!(status, Ok(None)) || Instant::now() > until {
                    return Err(format!("no window {title:?}; the process: {status:?}"));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// The middle of what has this name, once it stands still.
        fn place(&self, name: &str) -> Outcome<POINT> {
            let automation = desk::automation().map_err(|e| e.to_string())?;
            let until = Instant::now() + PATIENCE;
            let mut last = None;
            loop {
                let found = self.windows().into_iter().find_map(|(hwnd, _)| {
                    // SAFETY: a UI Automation client reading another process.
                    unsafe {
                        let root = automation.ElementFromHandle(hwnd).ok()?;
                        let value = windows::Win32::System::Variant::VARIANT::from(name);
                        let named = automation
                            .CreatePropertyCondition(UIA_NamePropertyId, &value)
                            .ok()?;
                        let r = root
                            .FindFirst(TreeScope_Descendants, &named)
                            .ok()?
                            .CurrentBoundingRectangle()
                            .ok()?;
                        (r.right > r.left && r.bottom > r.top)
                            .then_some(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
                    }
                });
                if let (Some((x, y)), true) = (found, found == last) {
                    return Ok(POINT { x, y });
                }
                last = found;
                if Instant::now() > until {
                    for (hwnd, title) in self.windows() {
                        println!("  window {title:?}");
                        let _ = desk::print_tree(hwnd, &[]);
                    }
                    return Err(format!("nothing is named {name:?}"));
                }
                std::thread::sleep(Duration::from_millis(60));
            }
        }

        fn click(&self, name: &str) -> Outcome {
            desk::click(self.place(name)?);
            Ok(())
        }

        /// XAML moves the focus later than the click is sent.
        fn focused(&self, name: &str) -> Outcome {
            let automation = desk::automation().map_err(|e| e.to_string())?;
            let until = Instant::now() + PATIENCE;
            loop {
                // SAFETY: a UI Automation client reading another process.
                let now = unsafe {
                    let now = automation.GetFocusedElement();
                    now.and_then(|element| element.CurrentName())
                };
                match now {
                    Ok(now) if now == *name => return Ok(()),
                    _ if Instant::now() > until => {
                        return Err(format!("{name:?} has no focus, but {now:?}"))
                    }
                    _ => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        }

        /// Move the pointer over the app until it says so. A window is on the
        /// screen for a moment before its content hears of the pointer, and
        /// this driver is faster than that: about 0.15 s.
        fn hover(&mut self) -> Outcome {
            let POINT { x, y } = self.place("Come here")?;
            let until = Instant::now() + PATIENCE;
            for n in 0.. {
                desk::move_to(POINT { x: x + n % 2, y });
                match self.lines.recv_timeout(Duration::from_millis(20)) {
                    Ok(line) if line == "SAY over" => return Ok(()),
                    Ok(line) if line.starts_with("SAY ") => return Err(format!("{line:?}")),
                    Ok(line) => println!("  | {line}"),
                    Err(_) if Instant::now() > until => break,
                    Err(_) => {}
                }
            }
            Err("the app does not hear of the pointer".into())
        }

        fn use_it(&mut self) -> Outcome {
            self.hover()?;
            let at = self.place("Press")?;
            // SAFETY: plain queries.
            let around = || unsafe {
                let (front, under) = (GetForegroundWindow(), WindowFromPoint(at));
                [desk::describe(front), desk::describe(under)]
            };
            let before = around();
            desk::click(at);
            if let Err(why) = self.hear("pressed") {
                // Whether it is this click or every one.
                println!(
                    "  in front, and under the pointer: {before:?}, now {:?}",
                    around()
                );
                desk::click(at);
                println!("  a second click: {:?}", self.hear("pressed"));
                return Err(why);
            }
            self.click("Type here")?;
            self.focused("Type here")?;
            for (key, all) in [("h", "h"), ("é", "hé"), ("y", "héy")] {
                desk::type_text(key);
                if let Err(why) = self.hear(&format!("typed {all}")) {
                    for (hwnd, title) in self.windows() {
                        println!("  window {title:?} {hwnd:?}");
                        let _ = desk::print_tree(hwnd, &[]);
                    }
                    return Err(why);
                }
            }
            self.click("Ask")?;
            self.click("Go on")?;
            self.hear("answer 0")
        }

        fn close(&self) -> Outcome {
            desk::key_with(VK_F4, Some(VK_MENU));
            Ok(())
        }

        /// WinUI's files are in the process from the folder, and from no other
        /// place; or, for a program that did not ask, not at all.
        fn modules(&self, folder: &Path, asked: bool) -> Outcome<String> {
            let mut found = vec![HMODULE::default(); 2048];
            let mut paths = Vec::new();
            // SAFETY: the buffers say their sizes; the handle is closed.
            unsafe {
                let access = PROCESS_QUERY_INFORMATION | PROCESS_VM_READ;
                let process =
                    OpenProcess(access, false, self.child.id()).map_err(|e| e.to_string())?;
                let bytes = (found.len() * size_of::<HMODULE>()) as u32;
                let mut size = 0;
                let read = EnumProcessModules(process, found.as_mut_ptr(), bytes, &mut size);
                found.truncate(size as usize / size_of::<HMODULE>());
                for module in found {
                    let mut path = [0u16; 1024];
                    let n = GetModuleFileNameExW(Some(process), Some(module), &mut path) as usize;
                    paths.push(String::from_utf16_lossy(&path[..n]).to_lowercase());
                }
                let _ = CloseHandle(process);
                read.map_err(|e| e.to_string())?;
            }
            let folder = folder.to_string_lossy().to_lowercase();
            let ours = paths.iter().filter(|p| p.starts_with(&folder)).count();
            let others: Vec<_> = paths
                .iter()
                .filter(|p| !p.starts_with(&folder))
                .filter(|p| p.contains("windowsapp") || p.contains("microsoft.ui."))
                .collect();
            let right = if asked { ours >= 5 } else { ours == 0 };
            if !right || !others.is_empty() {
                return Err(format!("{ours} modules of the folder, others {others:?}"));
            }
            Ok(format!("{ours} modules of the folder"))
        }
    }
}
