//! Actual WebKit downloads. Every destination is inside this test's pages.
use super::*;
use aluminium_core::{WebDownloadFailure as Failure, WebDownloadState as State};
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

const BLOB: &str = r#"(()=>{const a=document.createElement('a');
a.href=URL.createObjectURL(new Blob(['abc'],{type:'text/plain'}));
a.download='report.exe'; a.click(); setTimeout(()=>URL.revokeObjectURL(a.href),0);})()"#;

struct Server {
    base: String,
    stop: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.release.store(true, Ordering::Release);
    }
}
fn server() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let stop = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let (done, gate) = (stop.clone(), release.clone());
    std::thread::spawn(move || {
        while !done.load(Ordering::Acquire) {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            let release = gate.clone();
            std::thread::spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                let mut request = [0; 4096];
                let Ok(len) = stream.read(&mut request) else {
                    return;
                };
                let s = String::from_utf8_lossy(&request[..len]);
                let path = s.split_whitespace().nth(1).unwrap_or("");
                if let Some(port) = path
                    .strip_prefix("/redirect/")
                    .and_then(|s| s.parse::<u16>().ok())
                {
                    let _ = write!(stream, "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/attachment\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    return;
                }
                if path == "/stream" {
                    // No Content-Length. Hold the connection open until
                    // the test has made the staging volume run low.
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=stream.bin\r\nConnection: close\r\n\r\n");
                    let _ = stream.write_all(&[1; 32768]);
                    while !release.load(Ordering::Acquire) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    return;
                }
                if path.starts_with("/pending/") {
                    eprintln!("[HTTP] holding {path}");
                    while !release.load(Ordering::Acquire) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                let (mime, extra, body) = match path {
                    "/page" => (
                        "text/html",
                        "",
                        "<title>here</title><p contenteditable>edited</p>",
                    ),
                    "/attachment" => (
                        "text/plain",
                        "Content-Disposition: attachment; filename=test.txt\r\n",
                        "abc",
                    ),
                    "/slow" => (
                        "application/octet-stream",
                        "Content-Disposition: attachment; filename=test.bin\r\n",
                        "",
                    ),
                    "/unknown" => ("application/x-aluminium-test", "", "abc"),
                    _ => ("text/plain", "", "abc"),
                };
                let len = if path == "/slow" { 65536 } else { body.len() };
                let _=write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\n{extra}Content-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",len);
                if path == "/slow" {
                    let _ = stream.write_all(&[1; 32768]);
                    for _ in 0..2000 {
                        if release.load(Ordering::Acquire) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    let _ = stream.write_all(&[2; 32768]);
                } else {
                    let _ = stream.write_all(body.as_bytes());
                }
            });
        }
    });
    Server {
        base,
        stop,
        release,
    }
}

#[derive(Default)]
struct Log {
    ask: std::cell::Cell<bool>,
    running: std::cell::Cell<bool>,
    loaded: RefCell<Vec<String>>,
    questions: RefCell<Vec<(String, bool)>>,
    origins: RefCell<Vec<Option<String>>>,
    ends: RefCell<Vec<State>>,
    handle: RefCell<Option<Download>>,
    navigations: RefCell<Vec<String>>,
    failures: RefCell<Vec<String>>,
}
struct Browser {
    driver: MacosTestDriver,
    id: WidgetId,
    log: Rc<Log>,
    target: PathBuf,
    server: Server,
    _dir: Pages,
}
fn browser(overwrite: bool) -> Browser {
    browser_with_visibility(overwrite, signal(true))
}

fn browser_with_visibility(overwrite: bool, visible: Signal<bool>) -> Browser {
    browser_in(overwrite, visible, pages())
}

fn browser_in(overwrite: bool, visible: Signal<bool>, dir: Pages) -> Browser {
    let target = dir.join("result.txt");
    let server = server();
    let url = format!("{}/page", server.base);
    let log = Rc::new(Log::default());
    let (l, file) = (log.clone(), target.clone());
    let app = App::new().window(
        Window::new("Download", move || {
            let url = url.clone();
            let l = l.clone();
            let file = file.clone();
            Column::new()
                .child(Text::new("Files"))
                .child(show(
                    move || visible.get(),
                    move || {
                        let loaded = l.clone();
                        let (policy, events, errors) = (l.clone(), l.clone(), l.clone());
                        let file = file.clone();
                        WebView::new(url.clone())
                            .on_navigated(move |u| loaded.loaded.borrow_mut().push(u))
                            .on_navigation(move |req| {
                                policy.navigations.borrow_mut().push(req.url.clone());
                                if req.url.ends_with("/forced") {
                                    NavigationAnswer::Download
                                } else {
                                    NavigationAnswer::Allow
                                }
                            })
                            .on_load_failed(move |f| {
                                errors.failures.borrow_mut().push(format!("{f:?}"))
                            })
                            .on_download(move |request| {
                                events
                                    .questions
                                    .borrow_mut()
                                    .push((request.name().to_owned(), request.trusted()));
                                events
                                    .origins
                                    .borrow_mut()
                                    .push(request.origin().map(str::to_owned));
                                let l = events.clone();
                                let d = if events.ask.get() {
                                    request.ask()
                                } else if overwrite {
                                    request.save_over(&file)
                                } else {
                                    request.save_to(&file)
                                };
                                let weak = Rc::downgrade(&l);
                                *events.handle.borrow_mut() = Some(d.on_change(move |s| {
                                    if let Some(l) = weak.upgrade() {
                                        if matches!(s, State::Running { .. }) {
                                            l.running.set(true);
                                        } else {
                                            l.ends.borrow_mut().push(s)
                                        }
                                    }
                                }));
                            })
                            .into()
                    },
                ))
                .into()
        })
        .size(440.0, 300.0),
    );
    let mut driver = driver(app);
    let id = only(&driver, WidgetKind::WebView);
    assert!(driver.pump_until(WAIT, |d| d
        .web_view_url(id)
        .is_some_and(|u| u.ends_with("/page"))
        && d.web_view_loading(id) == Some(false)));
    assert!(driver.pump_until(WAIT, |_| !log.loaded.borrow().is_empty()));
    Browser {
        driver,
        id,
        log,
        target,
        server,
        _dir: dir,
    }
}
impl Browser {
    fn js(&mut self, js: &str) -> String {
        self.driver
            .evaluate_js(self.id, js, WAIT)
            .unwrap_or_else(|e| panic!("{js}: {e}"))
    }
    fn wait(&mut self) {
        assert!(
            self.driver
                .pump_until(WAIT, |_| !self.log.ends.borrow().is_empty()),
            "no end for {:?}, nav {:?}, failures {:?}",
            self.log.questions,
            self.log.navigations,
            self.log.failures
        );
    }
    fn finish(&mut self) {
        self.wait();
        assert!(
            matches!(self.log.ends.take().as_slice(), [State::Finished { .. }]),
            "download failed"
        );
        assert!(!self.driver.last_download_stage().unwrap().exists());
        assert_eq!(fs::read(&self.target).unwrap(), b"abc");
        let result = std::process::Command::new("/usr/bin/xattr")
            .args(["-p", "com.apple.quarantine"])
            .arg(&self.target)
            .output()
            .unwrap();
        assert!(result.status.success() && !result.stdout.is_empty());
        assert_eq!(self.js("document.body.innerText.trim()"), "edited");
        assert!(self.log.failures.borrow().is_empty());
    }
    fn stage(&mut self) -> PathBuf {
        assert!(self.driver.pump_until(WAIT, |d| d
            .last_download_stage()
            .is_some_and(|p| p.is_dir())));
        self.driver.last_download_stage().unwrap()
    }
    fn slow(&mut self) {
        self.js("location.href='/slow'");
        assert!(self
            .driver
            .pump_until(WAIT, |_| self.log.handle.borrow().is_some()));
    }
}

pub(super) fn starts() {
    let mut b = browser(true);
    b.js(BLOB);
    b.finish();
    assert_eq!(
        b.log.questions.take(),
        [("report.exe.txt".to_owned(), true)]
    );
    for url in ["data:text/plain,abc", "/link"] {
        b.js(&format!("(()=>{{const a=document.createElement('a');a.download='x';a.href='{url}';a.click()}})()"));
        b.finish();
    }
    assert!(b.log.navigations.borrow().is_empty());
    for path in ["attachment", "unknown", "forced"] {
        b.js(&format!("location.href='/{path}'"));
        b.finish();
        assert!(b.log.navigations.take().iter().any(|s| s.ends_with(path)));
    }
    let other = server();
    b.js(&format!(
        "(()=>{{let f=document.createElement('iframe');f.src='{}/attachment';document.body.append(f);}})()", other.base,
    ));
    b.finish();
    assert!(!b.log.questions.take().last().unwrap().1);
    assert_eq!(b.log.origins.take().last(), Some(&Some(other.base.clone())));
    let port = other.base.rsplit_once(':').unwrap().1;
    b.js(&format!("location.href='/redirect/{port}'"));
    b.finish();
    assert!(!b.log.questions.take().last().unwrap().1);
    assert_eq!(b.log.origins.take(), [Some(other.base.clone())]);
    b.js("(()=>{let s=document.createElement('iframe');s.sandbox='allow-scripts';s.srcdoc=`<script>let a=document.createElement('a');a.download='x';a.href='data:text/plain,abc';a.click()</script>`;document.body.append(s);})()");
    b.driver.pump(Duration::from_millis(400));
    assert!(b.log.questions.borrow().is_empty());
}

pub(super) fn destinations() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    {
        let temp = pages();
        let folder = temp.join("gone");
        fs::create_dir(&folder).unwrap();
        let mut b = browser_in(false, signal(true), Pages(folder.clone()));
        fs::remove_dir(&folder).unwrap();
        b.js(BLOB);
        b.wait();
        assert!(matches!(
            b.log.ends.take().as_slice(),
            [State::Failed {
                reason: Failure::NotWritable,
                ..
            }]
        ));
        assert!(!folder.exists());
    }
    {
        let mut b = browser(false);
        let parent = b.target.parent().unwrap().to_owned();
        let permissions = fs::metadata(&parent).unwrap().permissions();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o555)).unwrap();
        b.js(BLOB);
        b.wait();
        fs::set_permissions(&parent, permissions).unwrap();
        assert!(matches!(
            b.log.ends.take().as_slice(),
            [State::Failed {
                reason: Failure::NotWritable,
                ..
            }]
        ));
        assert!(!b.target.exists());
    }
    for overwrite in [false, true] {
        let mut b = browser(overwrite);
        let other = b.target.with_file_name("other");
        for link in [None, Some(false), Some(true)] {
            if let Some(live) = link {
                if live {
                    fs::write(&other, "original").unwrap();
                }
                symlink(&other, &b.target).unwrap();
            } else {
                fs::write(&b.target, "original").unwrap();
            }
            b.js(BLOB);
            if overwrite {
                b.finish();
                assert!(!b.target.is_symlink());
            } else {
                b.wait();
                assert!(matches!(
                    b.log.ends.take().as_slice(),
                    [State::Failed {
                        reason: Failure::Exists,
                        ..
                    }]
                ));
                assert_eq!(b.target.is_symlink(), link.is_some());
                if link.is_none() {
                    assert_eq!(fs::read(&b.target).unwrap(), b"original")
                }
            }
            if link == Some(true) {
                assert_eq!(fs::read(&other).unwrap(), b"original");
            } else {
                assert!(!other.exists());
            }
            fs::remove_file(&b.target).unwrap();
        }
    }
    let mut b = browser(false);
    b.slow();
    let stage = b.stage();
    fs::write(&b.target, b"raced").unwrap();
    b.server.release.store(true, Ordering::Release);
    b.wait();
    assert!(matches!(
        b.log.ends.take().as_slice(),
        [State::Failed {
            reason: Failure::Exists,
            ..
        }]
    ));
    assert_eq!(fs::read(&b.target).unwrap(), b"raced");
    assert!(!stage.exists());
}
pub(super) fn panel_replace() {
    let mut b = browser(false);
    fs::write(&b.target, "old").unwrap();
    b.log.ask.set(true);
    b.driver
        .respond_to_next_file_dialog(Some(vec![b.target.clone()]))
        .unwrap();
    b.js(BLOB);
    b.finish();
}

pub(super) fn full_disk() {
    use std::process::Command;
    struct Image(PathBuf);
    impl Drop for Image {
        fn drop(&mut self) {
            let result = Command::new("hdiutil").arg("detach").arg(&self.0).status();
            if !std::thread::panicking() {
                assert!(result.unwrap().success());
            }
        }
    }

    let temp = pages();
    let disk = temp.join("small.dmg");
    let mount = temp.join("volume");
    fs::create_dir(&mount).unwrap();
    assert!(Command::new("hdiutil")
        .args([
            "create",
            "-quiet",
            "-size",
            "16m",
            "-layout",
            "NONE",
            "-fs",
            "HFS+",
            "-volname",
            "DownloadTest"
        ])
        .arg(&disk)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-noautoopen", "-mountpoint"])
        .arg(&mount)
        .arg(&disk)
        .status()
        .unwrap()
        .success());
    let image = Image(mount);
    let folder = image.0.join("test");
    fs::create_dir(&folder).unwrap();
    let mut b = browser_in(true, signal(true), Pages(folder));
    fs::write(&b.target, "original").unwrap();

    // WebKit can report a cancelled blob with no underlying error.
    b.js(&BLOB.replace("['abc']", "[new Uint8Array(32 * 1024 * 1024)]"));
    b.wait();
    assert!(matches!(
        b.log.ends.take().as_slice(),
        [State::Failed {
            reason: Failure::NoSpace,
            ..
        }]
    ));
    assert_eq!(fs::read(&b.target).unwrap(), b"original");

    // Fill only this small image, after the transfer has started.
    b.js("location.href='/stream'");
    let stage = b.stage();
    let filler = image.0.join("filler");
    fs::write(&filler, vec![1; 13 * 1024 * 1024]).unwrap();
    b.wait();
    assert!(matches!(
        b.log.ends.take().as_slice(),
        [State::Failed {
            reason: Failure::NoSpace,
            ..
        }]
    ));
    assert_eq!(fs::read(&b.target).unwrap(), b"original");
    assert!(!stage.exists());
    fs::remove_file(filler).unwrap();
    b.server.release.store(true, Ordering::Release);
    b.js(BLOB);
    b.finish();
}

pub(super) fn panel_races() {
    for second_panel in [false, true] {
        let mut b = browser(false);
        b.log.ask.set(true);
        let choose = |b: &mut Browser| {
            b.driver
                .respond_to_next_file_dialog(Some(vec![b.target.clone()]))
                .unwrap()
        };
        choose(&mut b);
        b.slow();
        assert!(b.driver.pump_until(WAIT, |_| b.log.running.get()));
        if second_panel {
            choose(&mut b);
            b.js(BLOB);
            b.finish();
        } else {
            fs::write(&b.target, b"abc").unwrap();
        }
        b.server.release.store(true, Ordering::Release);
        b.wait();
        assert!(matches!(
            b.log.ends.take().as_slice(),
            [State::Failed {
                reason: Failure::Exists,
                ..
            }]
        ));
        assert_eq!(fs::read(&b.target).unwrap(), b"abc");
    }
}

pub(super) fn panel() {
    let mut p = open(None);
    let target = p.dir.join("file.txt");
    p.driver
        .respond_to_next_file_dialog(Some(vec![target.clone()]))
        .unwrap();
    p.js(BLOB);
    assert!(p.driver.pump_until(WAIT, |_| target.exists()));
    assert_eq!(fs::read(&target).unwrap(), b"abc");
    p.driver.respond_to_next_file_dialog(None).unwrap();
    p.js(BLOB);
    p.driver.pump(Duration::from_millis(500));
    assert_eq!(fs::read(&target).unwrap(), b"abc");
    assert!(p.seen.requests.borrow().is_empty());
}
pub(super) fn cancel() {
    let mut b = browser(false);
    b.slow();
    let stage = b.stage();
    b.log.handle.borrow().as_ref().unwrap().cancel();
    b.driver.apply(b.driver.core().flush());
    b.server.release.store(true, Ordering::Release);
    b.wait();
    assert_eq!(b.log.ends.take(), [State::Cancelled]);
    assert!(!stage.exists());
    assert!(!b.target.exists());
}

pub(super) fn withdraw() {
    for confirmation in [false, true] {
        let visible = signal(true);
        let answered = signal(false);
        let mut driver = driver(App::new().window(Window::new("Files", move || {
            Column::new()
                .child(show(
                    move || !visible.get(),
                    move || {
                        aluminium_core::save_file_dialog(
                            aluminium_core::FileDialogOptions::new("Next")
                                .presentation(DialogPresentation::Sheet),
                            move |_| answered.set(true),
                        );
                        Text::new("Stays").into()
                    },
                ))
                .child(show(
                    move || visible.get(),
                    move || {
                        WebView::new("about:blank")
                            .download_limits(aluminium_core::DownloadLimits {
                                panels: confirmation.then_some(0),
                                ..Default::default()
                            })
                            .into()
                    },
                ))
                .into()
        })));
        let id = only(&driver, WidgetKind::WebView);
        let window = driver.window(WindowId(1)).unwrap();
        assert!(driver.pump_until(WAIT, |d| d.web_view_url(id).as_deref()
            == Some("about:blank")
            && d.web_view_loading(id) == Some(false)));
        if confirmation {
            driver.hold_next_alert();
        } else {
            driver.hold_next_file_dialog();
        }
        driver.evaluate_js(id, BLOB, WAIT).unwrap();
        assert!(driver.pump_until(WAIT, |_| window.attachedSheet().is_some()));
        assert_eq!(driver.last_alert().is_some(), confirmation);
        driver.respond_to_next_file_dialog(None).unwrap();
        visible.set(false);
        driver.apply(driver.core().flush());
        assert!(driver.pump_until(WAIT, |d| d.view(id).is_none()
            && window.attachedSheet().is_none()
            && answered.get()));
        let shown = driver.presented_dialogs();
        assert_eq!(shown.len(), 2);
        assert!(!shown[1].1, "panels overlapped: {shown:?}");
        assert!(window.isVisible());
    }
}

fn close(driver: &mut MacosTestDriver, quit: bool) {
    let core = driver.core();
    let batch = if quit {
        assert!(core
            .handle()
            .run_on_ui(aluminium_core::prelude::quit)
            .is_ok());
        core.wake()
    } else {
        core.handle_event(aluminium_core::Event::WindowCloseRequested {
            window: WindowId(1),
        })
    };
    driver.apply(batch);
}

pub(super) fn teardown() {
    for quit in [false, true] {
        let mut p = open(None);
        let window = p.driver.window(WindowId(1)).unwrap();
        p.driver.hold_next_file_dialog();
        p.js(BLOB);
        assert!(p
            .driver
            .pump_until(WAIT, |_| window.attachedSheet().is_some()));
        close(&mut p.driver, quit);
        assert!(p
            .driver
            .pump_until(WAIT, |_| window.attachedSheet().is_none()));
    }
    for action in [None, Some(false), Some(true)] {
        let visible = signal(true);
        let mut b = browser_with_visibility(false, visible);
        b.slow();
        let stage = b.stage();
        if let Some(quit) = action {
            close(&mut b.driver, quit);
        } else {
            visible.set(false);
            b.driver.apply(b.driver.core().flush());
            assert!(b.driver.view(b.id).is_none());
        }
        b.server.release.store(true, Ordering::Release);
        b.driver.pump(Duration::from_millis(500));
        assert!(!b.target.exists());
        assert!(!stage.exists());
        assert!(b.log.ends.borrow().is_empty());
    }
}

pub(super) fn panic_cleanup() {
    let mut b = browser(false);
    b.slow();
    let stage = b.stage();
    let core = b.driver.core();
    assert!(core
        .handle()
        .run_on_ui(|| panic!("transfer interrupted"))
        .is_ok());
    let batch = core.wake();
    assert_eq!(core.take_panic().as_deref(), Some("transfer interrupted"));
    b.driver.apply(batch);
    assert!(!stage.exists());
    assert!(!b.target.exists());
}

pub(super) fn page_changes() {
    for restart in [false, true] {
        let mut b = browser(false);
        // Restoring the original app URL instead of the current history
        // item would also lose the page the user was actually on.
        b.js("history.pushState(null,'','/page?edited')");
        b.slow();
        let stage = b.stage();
        b.log.loaded.take();
        if restart {
            let view = b.driver.view(b.id).unwrap();
            super::super::typed_overrides::end_web_process(&view);
        } else {
            b.js("location.href='/page?new'");
        }
        assert!(b
            .driver
            .pump_until(WAIT, |_| !b.log.loaded.borrow().is_empty()));
        let expected = if restart { "edited" } else { "new" };
        assert_eq!(
            *b.log.loaded.borrow(),
            [format!("{}/page?{expected}", b.server.base)]
        );
        assert_eq!(b.log.questions.borrow().len(), 1);
        assert!(stage.exists() && b.log.ends.borrow().is_empty());
        b.server.release.store(true, Ordering::Release);
        b.wait();
        assert!(matches!(
            b.log.ends.take().as_slice(),
            [State::Finished { .. }]
        ));
        let bytes = fs::read(&b.target).unwrap();
        assert_eq!(bytes.len(), 65536);
        assert!(bytes[..32768].iter().all(|v| *v == 1));
        assert!(bytes[32768..].iter().all(|v| *v == 2));
        assert!(!stage.exists());
    }
}

fn alternative(driver: &mut MacosTestDriver, id: WidgetId, frame: bool) -> bool {
    let mode = std::env::var("DOWNLOAD_PROBE").unwrap_or_default();
    eprintln!("[probe] mode={mode} subframe={frame}");
    if mode == "original" || mode.is_empty() {
        return false;
    }
    let mut script = String::from("window.sent = []; window.sendFile = i => {const a=document.createElement('a'); a.download='file';a.href='/pending/'+i; a.click(); sent.push(i);};");
    if mode == "timers" {
        script.push_str("for(let i=0;i<20;i++)setTimeout(()=>sendFile(i),100*i);");
    }
    let target = if frame { "frames[0]" } else { "window" };
    let setup = if frame {
        format!("(()=>{{const f=document.createElement('iframe'); f.srcdoc=`<script>{script}</script>`;document.body.append(f);}})()")
    } else {
        format!("(()=>{{{script}}})()")
    };
    driver.evaluate_js(id, &setup, WAIT).unwrap();
    if mode == "separate" {
        for i in 0..20 {
            driver.pump(Duration::from_millis(150));
            let result = driver.evaluate_js(id, &format!("{target}.sendFile({i})"), WAIT);
            eprintln!(
                "[probe] click {i} result={result:?} live={:?}",
                driver.web_view_downloads_live(id)
            );
        }
    } else {
        driver.pump(Duration::from_secs(3));
    }
    eprintln!(
        "[probe] clicks {:?}",
        driver.evaluate_js(id, &format!("JSON.stringify({target}.sent)"), WAIT)
    );
    true
}

fn wait_pending(driver: &mut MacosTestDriver, id: WidgetId, expected: usize) {
    let mut counts = Vec::new();
    let ok = driver.pump_until(WAIT, |d| {
        let count = d.web_view_downloads_live(id);
        if counts.last() != Some(&count) {
            counts.push(count);
        }
        count == Some(expected)
    });
    eprintln!("[probe] expected={expected} counts={counts:?} ended={:?} failures={:?} url={:?} loading={:?}", driver.web_view_downloads_ended(id),driver.web_view_failures_reported(id),driver.web_view_url(id),driver.web_view_loading(id));
    assert!(ok, "expected {expected} live, got {counts:?}, WebKit URL {:?}, loading {:?}, load failures {:?}, ended {:?}",driver.web_view_url(id),driver.web_view_loading(id),driver.web_view_failures_reported(id),driver.web_view_downloads_ended(id));
}

pub(super) fn pending_limit() {
    let server = server();
    let url = format!("{}/page", server.base);
    let mut driver = driver(App::new().window(Window::new("Pending", move || {
        WebView::new(url.clone())
            .download_limits(DownloadLimits {
                live: 2,
                ..Default::default()
            })
            .into()
    })));
    let id = only(&driver, WidgetKind::WebView);
    assert!(driver.pump_until(WAIT, |d| d
        .web_view_url(id)
        .is_some_and(|s| s.ends_with("/page"))
        && d.web_view_loading(id) == Some(false)));
    if !alternative(&mut driver, id, false) {
        driver.evaluate_js(id, "(()=>{for(let i=0;i<20;i++){let a=document.createElement('a');a.download='file';a.href='/pending/'+i;a.click();}})()", WAIT).unwrap();
    }
    wait_pending(&mut driver, id, 2);
    driver.pump(Duration::from_millis(500));
    assert_eq!(driver.web_view_downloads_live(id), Some(2));
    close(&mut driver, true);
    assert_eq!(driver.web_view_downloads_live(id), Some(0));
}

pub(super) fn pending_trust() {
    let mut b = browser(false);
    b.js("(()=>{let a=document.createElement('a');a.download='held.txt';a.href='/pending/file';a.click()})()");
    assert!(b
        .driver
        .pump_until(WAIT, |d| d.web_view_downloads_live(b.id) == Some(1)));
    assert!(b.log.questions.borrow().is_empty());
    // Navigation by the page leaves the transfer alive but the site
    // entitled to receive app messages is no longer the one on screen.
    let next = server();
    let url = format!("{}/page", next.base);
    b.js(&format!("location.href='{url}'"));
    assert!(b
        .driver
        .pump_until(WAIT, |d| d.web_view_url(b.id).as_deref()
            == Some(url.as_str())
            && d.web_view_loading(b.id) == Some(false)));
    b.server.release.store(true, Ordering::Release);
    b.finish();
    assert_eq!(b.log.questions.take(), [("held.txt".into(), false)]);
    assert_eq!(b.log.origins.take(), [Some(b.server.base.clone())]);
}

pub(super) fn pending_frame() {
    let server = server();
    let url = signal(format!("{}/page", server.base));
    let export = Rc::new(std::cell::Cell::new(None));
    let flag = export.clone();
    let mut driver = driver(App::new().window(Window::new("Frame", move || {
        let flag = flag.clone();
        WebView::new(move || url.get())
            .on_download(move |request| {
                flag.set(Some(request.trusted()));
                request.refuse();
            })
            .into()
    })));
    let id = only(&driver, WidgetKind::WebView);
    assert!(driver.pump_until(WAIT, |d| d
        .web_view_url(id)
        .is_some_and(|s| s.ends_with("/page"))
        && d.web_view_loading(id) == Some(false)));
    if !alternative(&mut driver, id, true) {
        driver
            .evaluate_js(
                id,
                r#"(()=>{
        const frame=document.createElement('iframe');
        frame.srcdoc=`<script>for(let i=0;i<20;i++){
            let a=document.createElement('a');a.download='file';a.href='/pending/'+i;a.click();
        }</script>`;
        document.body.append(frame);
    })()"#,
                WAIT,
            )
            .unwrap();
    }
    wait_pending(&mut driver, id, 6);
    driver.pump(Duration::from_millis(300));
    assert_eq!(driver.web_view_downloads_live(id), Some(6));
    driver.evaluate_js(id, BLOB, WAIT).unwrap();
    assert!(driver.pump_until(WAIT, |_| export.get().is_some()));
    assert_eq!(export.get(), Some(true));
    assert!(driver.pump_until(WAIT, |d| d.web_view_downloads_live(id) == Some(6)));
    url.set("about:blank".into());
    driver.apply(driver.core().flush());
    assert_eq!(driver.web_view_downloads_live(id), Some(0));
}

pub(super) fn burst() {
    // Keep the first panel up. The others must neither stack sheets
    // nor ask about additional files while it is unanswered.
    let mut p = open(None);
    let window = p.driver.window(WindowId(1)).unwrap();
    p.driver.hold_next_file_dialog();
    p.js(&format!("(()=>{{for(let i=0;i<50;i++){{{BLOB};}}}})()"));
    assert!(p
        .driver
        .pump_until(WAIT, |_| window.attachedSheet().is_some()));
    p.driver.pump(Duration::from_millis(500));
    assert_eq!(p.driver.presented_dialogs().len(), 1);
    assert!(p.driver.last_file_panel().is_some());
    close(&mut p.driver, true);
    assert!(p
        .driver
        .pump_until(WAIT, |_| window.attachedSheet().is_none()));
}
